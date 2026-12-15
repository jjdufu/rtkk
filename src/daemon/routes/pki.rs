//! Cluster-scoped diskless X.509 PKI certificate management and `AES-256-GCM` encrypted backup
//! export routes (`/api/v1/clusters/{cid}/pki/*` and `/api/v1/clusters/{cid}/backups/*`).

use crate::cert::{
    generate_certificate_in_memory, parse_duration_hours, parse_x509_metadata_pem,
    verify_certificate_pem,
};
use crate::connector::{TargetConfig, create_connector};
use crate::daemon::auth::RequireAuth;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::AssetStore as _;
use crate::db::models::{BackupCategory, UpsertCertificateInput};
use crate::inventory::load_inventory_from_cluster_store;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

/// Public metadata for a single X.509 certificate stored in `SQLite` (private keys are never queried).
#[derive(Debug, Serialize)]
pub struct CertificateMetadataItem {
    /// Logical certificate path (e.g. `"custom/demo-ca.crt"` or `"etcd/ca.crt"`).
    pub rel_path: String,
    /// Subject Common Name (`CN`).
    pub cn: String,
    /// Issuer Common Name (`CN`).
    pub issuer: String,
    /// Whether `BasicConstraints` marks `CA:TRUE`.
    pub is_ca: bool,
    /// Parsed DNS and IP Subject Alternative Names.
    pub sans: Vec<String>,
    /// RFC 3339 / epoch validity start string.
    pub not_before: String,
    /// RFC 3339 / epoch validity end string.
    pub not_after: String,
    /// Whole days remaining from current wall clock (negative if expired).
    pub days_remaining: i64,
    /// Whether an encrypted private key is stored alongside this certificate.
    pub has_matching_key: bool,
}

/// Response returned by `GET /api/v1/clusters/{cid}/pki/certificates`.
#[derive(Debug, Serialize)]
pub struct ListCertificatesResponse {
    /// Discovered public certificates sorted by `rel_path`.
    pub items: Vec<CertificateMetadataItem>,
}

/// Live certificate entry parsed directly from a target cluster node over SSH.
#[derive(Debug, Clone, Serialize)]
pub struct LiveClusterCertItem {
    /// Target inventory hostname.
    pub host: String,
    /// Target node IP address.
    pub ip: String,
    /// Certificate component group (`"k8s"`, `"etcd"`, or `"cilium"`).
    pub group: String,
    /// Logical component name (e.g. `"apiserver"`, `"etcd-server"`, `"admin.conf"`).
    pub component: String,
    /// On-disk certificate or kubeconfig path.
    pub path: String,
    /// Whether `BasicConstraints` marks `CA:TRUE`.
    pub is_ca: bool,
    /// Subject Common Name (`CN`).
    pub cn: String,
    /// Issuer Common Name (`CN`).
    pub issuer: String,
    /// RFC 3339 / UTC expiry timestamp.
    pub not_after: String,
    /// Whole days remaining from current wall clock (negative if expired).
    pub days_remaining: i64,
    /// Health tier (`"ok"`, `"warn"`, `"critical"`, or `"expired"`).
    pub status: String,
}

/// Per-host diagnostic error encountered while scanning live cluster certificates.
#[derive(Debug, Clone, Serialize)]
pub struct LiveCertHostError {
    /// Target inventory hostname.
    pub host: String,
    /// Target node IP address.
    pub ip: String,
    /// Failure diagnostic message.
    pub error: String,
}

/// Aggregate summary returned by `GET /api/v1/clusters/{cid}/pki/live`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct LiveClusterCertSummary {
    /// Total live certificates parsed across reachable control-plane and etcd nodes.
    pub total: usize,
    /// Certificates with `>= 90` days remaining.
    pub ok: usize,
    /// Certificates with `30..90` days remaining.
    pub warn: usize,
    /// Certificates with `0..30` days remaining.
    pub critical: usize,
    /// Already expired certificates (`< 0` days remaining).
    pub expired: usize,
    /// Minimum remaining days among non-CA leaf certificates, if any.
    pub min_leaf_days_remaining: Option<i64>,
    /// Minimum remaining days among CA certificates, if any.
    pub min_ca_days_remaining: Option<i64>,
    /// Number of cluster nodes successfully scanned.
    pub scanned_hosts: usize,
    /// Number of cluster nodes unreachable during scan.
    pub unreachable_hosts: usize,
}

/// Response returned by `GET /api/v1/clusters/{cid}/pki/live`.
#[derive(Debug, Serialize)]
pub struct LiveClusterCertsResponse {
    /// Aggregate certificate health summary.
    pub summary: LiveClusterCertSummary,
    /// Parsed live certificates sorted by remaining validity ascending.
    pub items: Vec<LiveClusterCertItem>,
    /// Unreachable or errored hosts, if any.
    pub host_errors: Vec<LiveCertHostError>,
}

/// Request body for `POST /api/v1/clusters/{cid}/pki/generate`.
#[derive(Debug, Deserialize)]
pub struct GenerateCertificateRequest {
    /// Certificate stem stored under logical path `custom/<name>`.
    pub name: String,
    /// Subject Common Name (`CN`).
    pub cn: String,
    /// Issue a `CA:TRUE` certificate when `true`.
    #[serde(default)]
    pub is_ca: bool,
    /// Optional issuer CA stem (`custom/<ca_name>` or `<ca_name>`).
    pub ca_name: Option<String>,
    /// Subject Alternative Names (DNS names or IP addresses).
    #[serde(default)]
    pub sans: Vec<String>,
    /// Duration string (`"867240h"`, `"99y"`, `"1y"`, `"10y"`).
    #[serde(default = "default_validity_99y")]
    pub validity: String,
}

fn default_validity_99y() -> String {
    "867240h".to_owned()
}

/// Response returned by `POST /api/v1/clusters/{cid}/pki/generate`.
#[derive(Debug, Serialize)]
pub struct GenerateCertificateResponse {
    /// Logical `.crt` path stored in `SQLite`.
    pub cert_rel_path: String,
    /// Logical `.key` path encrypted in `SQLite`.
    pub key_rel_path: String,
    /// Parsed validity duration in hours.
    pub validity_hours: u64,
}

/// Request body for `POST /api/v1/clusters/{cid}/pki/verify`.
#[derive(Debug, Deserialize)]
pub struct VerifyCertificateRequest {
    /// Logical certificate path (e.g. `"custom/apiserver.crt"` or `"custom/apiserver"`).
    pub cert_rel_path: String,
    /// Optional logical key path to verify keypair match.
    pub key_rel_path: Option<String>,
    /// Optional logical issuer CA path to verify signature chain.
    pub ca_rel_path: Option<String>,
}

/// Response returned by `POST /api/v1/clusters/{cid}/pki/verify`.
#[derive(Debug, Serialize)]
pub struct VerifyCertificateResponse {
    /// Whether certificate, keypair, and CA signature checks passed.
    pub valid: bool,
    /// Diagnostic verification summary.
    pub report: String,
}

/// Single encrypted backup snapshot metadata entry stored in `SQLite` `backups`.
#[derive(Debug, Serialize)]
pub struct BackupFileItem {
    /// Target node IP or identifier.
    pub node_ip: String,
    /// Backup category (`kubeconfig`, `pki`, `systemd`, `containerd`, `manifest`).
    pub category: BackupCategory,
    /// Relative backup path (e.g. `"nodes/10.0.0.11/kubeconfig/admin.conf"`).
    pub rel_path: String,
    /// Plaintext byte length.
    pub size_bytes: u64,
    /// Plaintext `SHA-256` digest.
    pub sha256: String,
    /// Last updated epoch timestamp in milliseconds.
    pub modified_ms: u64,
}

/// Response returned by `GET /api/v1/clusters/{cid}/backups`.
#[derive(Debug, Serialize)]
pub struct ListBackupsResponse {
    /// Sorted list of collected cluster backup snapshots.
    pub items: Vec<BackupFileItem>,
}

fn normalize_logical_cert_path(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim().trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains("..") || trimmed.contains('\\') {
        return Err(ApiError::invalid_argument(format!(
            "Unsafe logical certificate path '{raw}'"
        )));
    }
    let stripped = trimmed
        .strip_suffix(".crt")
        .or_else(|| trimmed.strip_suffix(".key"))
        .or_else(|| trimmed.strip_suffix(".pem"))
        .unwrap_or(trimmed);
    Ok(stripped.to_owned())
}

fn format_epoch_ms(ms: i64) -> String {
    let secs = ms / 1_000;
    time::OffsetDateTime::from_unix_timestamp(secs)
        .map_or_else(|_| ms.to_string(), |dt| dt.to_string())
}

fn is_x509_certificate_record(row: &crate::db::models::CertificateRecord) -> bool {
    row.not_after_ms > 0 && row.cert_pem.contains("-----BEGIN CERTIFICATE-----")
}

/// Lists public X.509 certificate metadata for a cluster without ever selecting private keys
/// (`GET /api/v1/clusters/{cid}/pki/certificates`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster does not exist or querying `SQLite` fails.
pub async fn list_certificates(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<ListCertificatesResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let rows = state
        .store()
        .list_certificates(Some(&cid))
        .await
        .map_err(|e| ApiError::internal(format!("failed to list certificates: {e}")))?;

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));

    let items = rows
        .into_iter()
        .filter(is_x509_certificate_record)
        .map(|row| {
            let not_after_secs = row.not_after_ms / 1_000;
            let days_remaining = (not_after_secs - now_secs) / 86_400;
            let rel_path = if std::path::Path::new(&row.logical_path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("crt"))
            {
                row.logical_path
            } else {
                format!("{}.crt", row.logical_path)
            };
            CertificateMetadataItem {
                rel_path,
                cn: row.cn,
                issuer: row.issuer,
                is_ca: row.is_ca,
                sans: row.sans,
                not_before: format_epoch_ms(row.not_before_ms),
                not_after: format_epoch_ms(row.not_after_ms),
                days_remaining,
                has_matching_key: row.has_private_key,
            }
        })
        .collect();

    Ok(Json(ListCertificatesResponse { items }))
}

const LIVE_CERT_SCAN_SCRIPT: &str = r#"set -u
emit_pem() {
  grp="$1"; comp="$2"; fpath="$3"
  if [ -r "$fpath" ] && [ -s "$fpath" ]; then
    printf '===RTKK_CERT|%s|%s|%s===\n' "$grp" "$comp" "$fpath"
    cat "$fpath"
    printf '\n'
  fi
}
emit_kubeconf() {
  comp="$1"; fpath="$2"
  if [ -r "$fpath" ] && [ -s "$fpath" ]; then
    b64="$(awk '/client-certificate-data:/ { print $2; exit }' "$fpath" 2>/dev/null || true)"
    if [ -n "$b64" ]; then
      printf '===RTKK_CERT|k8s|%s|%s===\n' "$comp" "$fpath"
      printf '%s' "$b64" | base64 -d 2>/dev/null || true
      printf '\n'
    fi
  fi
}
emit_pem k8s kubernetes-ca /etc/kubernetes/pki/ca.crt
emit_pem k8s front-proxy-ca /etc/kubernetes/pki/front-proxy-ca.crt
emit_pem k8s apiserver /etc/kubernetes/pki/apiserver.crt
emit_pem k8s apiserver-kubelet-client /etc/kubernetes/pki/apiserver-kubelet-client.crt
emit_pem k8s front-proxy-client /etc/kubernetes/pki/front-proxy-client.crt
emit_kubeconf admin.conf /etc/kubernetes/admin.conf
emit_kubeconf controller-manager.conf /etc/kubernetes/controller-manager.conf
emit_kubeconf scheduler.conf /etc/kubernetes/scheduler.conf
emit_pem etcd etcd-ca /etc/ssl/etcd/ssl/ca.pem
emit_pem etcd etcd-server /etc/ssl/etcd/ssl/etcd.pem
emit_pem etcd etcd-peer /etc/ssl/etcd/ssl/peer.pem
emit_pem etcd apiserver-etcd-client /etc/ssl/etcd/ssl/apiserver-etcd-client.pem
emit_pem cilium cilium-ca /etc/kubernetes/pki/cilium/ca.crt
emit_pem cilium hubble-server /etc/kubernetes/pki/cilium/hubble-server.crt
exit 0"#;

fn classify_cert_status(days_remaining: i64) -> &'static str {
    if days_remaining < 0 {
        "expired"
    } else if days_remaining < 30 {
        "critical"
    } else if days_remaining < 90 {
        "warn"
    } else {
        "ok"
    }
}

fn parse_live_cert_blocks(
    host: &str,
    ip: &str,
    stdout: &str,
    now_secs: i64,
) -> Vec<LiveClusterCertItem> {
    let mut items = Vec::new();
    let mut cur_meta: Option<(String, String, String)> = None;
    let mut cur_pem = String::new();

    let flush = |meta: Option<(String, String, String)>,
                 pem: &mut String,
                 out: &mut Vec<LiveClusterCertItem>| {
        let Some((group, component, path)) = meta else {
            pem.clear();
            return;
        };
        if let Ok(parsed) = parse_x509_metadata_pem(pem) {
            let not_after_secs = parsed.not_after_ms / 1_000;
            let days_remaining = (not_after_secs - now_secs) / 86_400;
            out.push(LiveClusterCertItem {
                host: host.to_owned(),
                ip: ip.to_owned(),
                group,
                component,
                path,
                is_ca: parsed.is_ca,
                cn: parsed.cn,
                issuer: parsed.issuer,
                not_after: format_epoch_ms(parsed.not_after_ms),
                days_remaining,
                status: classify_cert_status(days_remaining).to_owned(),
            });
        }
        pem.clear();
    };

    for line in stdout.lines() {
        if let Some(rest) = line
            .strip_prefix("===RTKK_CERT|")
            .and_then(|s| s.strip_suffix("==="))
        {
            flush(cur_meta.take(), &mut cur_pem, &mut items);
            let mut parts = rest.splitn(3, '|');
            if let (Some(g), Some(c), Some(p)) = (parts.next(), parts.next(), parts.next()) {
                cur_meta = Some((g.to_owned(), c.to_owned(), p.to_owned()));
            }
        } else if cur_meta.is_some() {
            cur_pem.push_str(line);
            cur_pem.push('\n');
        }
    }
    flush(cur_meta.take(), &mut cur_pem, &mut items);
    items
}

async fn scan_single_host_live_certs(
    host: String,
    ip: String,
    tc: TargetConfig,
    sem: Arc<Semaphore>,
    now_secs: i64,
) -> Result<Vec<LiveClusterCertItem>, LiveCertHostError> {
    let _permit = sem.acquire_owned().await.map_err(|_| LiveCertHostError {
        host: host.clone(),
        ip: ip.clone(),
        error: "certificate scanner semaphore closed".to_owned(),
    })?;
    let fut = async move {
        let conn = create_connector(&tc).await.map_err(|e| e.to_string())?;
        let res = conn
            .execute_shell(LIVE_CERT_SCAN_SCRIPT)
            .await
            .map_err(|e| e.to_string())?;
        let _ = conn.close().await;
        Ok::<_, String>(res)
    };
    match tokio::time::timeout(Duration::from_secs(10), fut).await {
        Ok(Ok(res)) if res.exit_code == 0 => {
            let stdout_text = String::from_utf8_lossy(&res.stdout);
            Ok(parse_live_cert_blocks(&host, &ip, &stdout_text, now_secs))
        }
        Ok(Ok(res)) => Err(LiveCertHostError {
            host,
            ip,
            error: format!(
                "remote cert scan failed (exit {}): {}",
                res.exit_code,
                String::from_utf8_lossy(&res.stderr).trim()
            ),
        }),
        Ok(Err(err)) => Err(LiveCertHostError {
            host,
            ip,
            error: err,
        }),
        Err(_) => Err(LiveCertHostError {
            host,
            ip,
            error: "SSH certificate scan timed out (10s)".to_owned(),
        }),
    }
}

fn summarize_live_certs(
    items: &[LiveClusterCertItem],
    scanned_hosts: usize,
    unreachable_hosts: usize,
) -> LiveClusterCertSummary {
    let mut summary = LiveClusterCertSummary {
        total: items.len(),
        scanned_hosts,
        unreachable_hosts,
        ..LiveClusterCertSummary::default()
    };
    for item in items {
        match item.status.as_str() {
            "expired" => summary.expired += 1,
            "critical" => summary.critical += 1,
            "warn" => summary.warn += 1,
            _ => summary.ok += 1,
        }
        let slot = if item.is_ca {
            &mut summary.min_ca_days_remaining
        } else {
            &mut summary.min_leaf_days_remaining
        };
        *slot = Some(slot.map_or(item.days_remaining, |cur| cur.min(item.days_remaining)));
    }
    summary
}

/// Scans real on-disk Kubernetes, External Etcd, and Cilium public certificates across
/// control-plane and etcd nodes over read-only SSH (`GET /api/v1/clusters/{cid}/pki/live`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `500`) if the cluster is missing or inventory fails to load.
pub async fn inspect_live_cluster_certificates(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<LiveClusterCertsResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let loaded = load_inventory_from_cluster_store(state.store(), &cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let mut target_hosts = BTreeSet::new();
    for group in ["kube_control_plane", "etcd"] {
        if let Some(members) = loaded.flat.groups.get(group) {
            for h in members {
                if h != "localhost" {
                    target_hosts.insert(h.clone());
                }
            }
        }
    }

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let sem = Arc::new(Semaphore::new(6));
    let mut handles = Vec::new();
    let mut seen_ips = HashSet::new();

    for host in target_hosts {
        let Some(tc) = loaded.target_configs.get(&host).cloned() else {
            continue;
        };
        let ip = loaded
            .flat
            .host_vars
            .get(&host)
            .and_then(|v| v.get("ip"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&host)
            .to_owned();
        if !seen_ips.insert(format!("{host}:{ip}")) {
            continue;
        }
        handles.push(tokio::spawn(scan_single_host_live_certs(
            host,
            ip,
            tc,
            Arc::clone(&sem),
            now_secs,
        )));
    }

    let mut items = Vec::new();
    let mut host_errors = Vec::new();
    let mut scanned_hosts = 0_usize;
    for handle in handles {
        match handle.await {
            Ok(Ok(host_items)) => {
                scanned_hosts += 1;
                items.extend(host_items);
            }
            Ok(Err(host_err)) => host_errors.push(host_err),
            Err(join_err) => host_errors.push(LiveCertHostError {
                host: "unknown".to_owned(),
                ip: String::new(),
                error: format!("scan task join error: {join_err}"),
            }),
        }
    }

    items.sort_by(|a, b| {
        a.days_remaining
            .cmp(&b.days_remaining)
            .then_with(|| a.host.cmp(&b.host))
            .then_with(|| a.component.cmp(&b.component))
    });
    let summary = summarize_live_certs(&items, scanned_hosts, host_errors.len());

    Ok(Json(LiveClusterCertsResponse {
        summary,
        items,
        host_errors,
    }))
}

/// Generates a new ECDSA P-256 CA or leaf certificate in memory and persists it encrypted in `SQLite`
/// (`POST /api/v1/clusters/{cid}/pki/generate`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) on invalid inputs, missing issuer CA, or active lock conflict.
pub async fn post_generate_certificate(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<GenerateCertificateRequest>,
) -> Result<Json<GenerateCertificateResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "pki_generate")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;

    if !crate::utils::is_safe_module_name(&req.name) {
        return Err(ApiError::invalid_argument(format!(
            "Invalid certificate name '{}'",
            req.name
        )));
    }
    if req.cn.trim().is_empty() {
        return Err(ApiError::invalid_argument("Common Name (cn) is required"));
    }
    let validity_hours = parse_duration_hours(&req.validity).map_err(ApiError::invalid_argument)?;

    let (ca_key_pem, ca_cert_pem) = if let Some(ref ca_raw) = req.ca_name
        && !ca_raw.trim().is_empty()
    {
        let ca_stem = normalize_logical_cert_path(ca_raw)?;
        let custom_candidate = format!("custom/{ca_stem}");
        let pair = match state
            .store()
            .get_certificate_pair(Some(&cid), &custom_candidate)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
        {
            Some(found) => Some(found),
            None => state
                .store()
                .get_certificate_pair(Some(&cid), &ca_stem)
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?,
        };
        let Some(found_ca) = pair else {
            return Err(ApiError::not_found(format!(
                "Issuer CA '{ca_raw}' not found in cluster PKI store"
            )));
        };
        let Some(key_str) = found_ca.key_pem else {
            return Err(ApiError::invalid_argument(format!(
                "Issuer CA '{ca_raw}' has no stored private key"
            )));
        };
        (Some(key_str), Some(found_ca.record.cert_pem))
    } else {
        (None, None)
    };

    let cn = req.cn.trim().to_owned();
    let sans = req.sans;
    let is_ca = req.is_ca;
    let generated = tokio::task::spawn_blocking(move || {
        let root_ca = match (ca_cert_pem.as_deref(), ca_key_pem.as_deref()) {
            (Some(c), Some(k)) => Some((c, k)),
            _ => None,
        };
        generate_certificate_in_memory(&cn, &sans, is_ca, validity_hours, root_ca)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Certificate generation join error: {e}")))?
    .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let logical = format!("custom/{}", req.name);
    let _ = state
        .store()
        .upsert_certificate_pair(UpsertCertificateInput {
            cluster_id: Some(cid),
            logical_path: logical.clone(),
            cn: generated.metadata.cn,
            issuer: generated.metadata.issuer,
            is_ca: generated.metadata.is_ca,
            sans: generated.metadata.sans,
            not_before_ms: generated.metadata.not_before_ms,
            not_after_ms: generated.metadata.not_after_ms,
            cert_pem: generated.cert_pem,
            key_pem: Some(generated.key_pem),
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to persist certificate: {e}")))?;

    Ok(Json(GenerateCertificateResponse {
        cert_rel_path: format!("{logical}.crt"),
        key_rel_path: format!("{logical}.key"),
        validity_hours,
    }))
}

/// Verifies a stored certificate, optional private key match, and optional CA chain in memory
/// (`POST /api/v1/clusters/{cid}/pki/verify`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `500`) if paths are unsafe or referenced certificates are missing.
pub async fn post_verify_certificate(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<VerifyCertificateRequest>,
) -> Result<Json<VerifyCertificateResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let cert_logical = normalize_logical_cert_path(&req.cert_rel_path)?;
    let cert_pair = state
        .store()
        .get_certificate_pair(Some(&cid), &cert_logical)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .filter(|pair| is_x509_certificate_record(&pair.record))
        .ok_or_else(|| {
            ApiError::not_found(format!("Certificate '{}' not found", req.cert_rel_path))
        })?;

    let key_pem = if let Some(ref key_rel) = req.key_rel_path
        && !key_rel.trim().is_empty()
    {
        let key_logical = normalize_logical_cert_path(key_rel)?;
        let kp = state
            .store()
            .get_certificate_pair(Some(&cid), &key_logical)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found(format!("Private key '{key_rel}' not found")))?;
        let key_str = kp
            .key_pem
            .ok_or_else(|| ApiError::not_found(format!("No private key stored for '{key_rel}'")))?;
        Some(key_str)
    } else {
        None
    };

    let ca_pem = if let Some(ref ca_rel) = req.ca_rel_path
        && !ca_rel.trim().is_empty()
    {
        let ca_logical = normalize_logical_cert_path(ca_rel)?;
        let cp = state
            .store()
            .get_certificate_pair(Some(&cid), &ca_logical)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .filter(|pair| is_x509_certificate_record(&pair.record))
            .ok_or_else(|| ApiError::not_found(format!("CA certificate '{ca_rel}' not found")))?;
        Some(cp.record.cert_pem)
    } else {
        None
    };

    let cert_pem = cert_pair.record.cert_pem;
    let outcome = tokio::task::spawn_blocking(move || {
        verify_certificate_pem(&cert_pem, key_pem.as_deref(), ca_pem.as_deref())
    })
    .await
    .map_err(|e| ApiError::internal(format!("Verify join error: {e}")))?;

    match outcome {
        Ok(report) => Ok(Json(VerifyCertificateResponse {
            valid: true,
            report: report.to_string(),
        })),
        Err(err) => Ok(Json(VerifyCertificateResponse {
            valid: false,
            report: err.to_string(),
        })),
    }
}

/// Lists encrypted cluster backup snapshot metadata (`GET /api/v1/clusters/{cid}/backups`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster does not exist or querying `SQLite` fails.
pub async fn list_backups(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<ListBackupsResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let rows = state
        .store()
        .list_backups(&cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to list backups: {e}")))?;
    let items = rows
        .into_iter()
        .map(|row| BackupFileItem {
            node_ip: row.node_ip,
            category: row.category,
            rel_path: row.rel_path,
            size_bytes: u64::try_from(row.size_bytes.max(0)).unwrap_or(0),
            sha256: row.sha256,
            modified_ms: u64::try_from(row.collected_at_ms.max(0)).unwrap_or(0),
        })
        .collect();
    Ok(Json(ListBackupsResponse { items }))
}

fn build_in_memory_tar_gz(
    entries: &[crate::db::models::BackupWithContent],
) -> Result<Vec<u8>, String> {
    let enc = GzEncoder::new(Vec::new(), Compression::default());
    let mut tar_builder = tar::Builder::new(enc);
    for entry in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(u64::try_from(entry.plaintext.len()).unwrap_or(0));
        header.set_mode(0o600);
        header.set_cksum();
        let clean_rel = entry.record.rel_path.trim_start_matches('/');
        tar_builder
            .append_data(&mut header, clean_rel, entry.plaintext.as_slice())
            .map_err(|e| format!("failed to archive {clean_rel}: {e}"))?;
    }
    let gz_enc = tar_builder
        .into_inner()
        .map_err(|e| format!("failed to finalize tar archive: {e}"))?;
    gz_enc
        .finish()
        .map_err(|e| format!("failed to finalize gzip archive: {e}"))
}

/// Audits, decrypts in memory, and streams all cluster backups as a `.tar.gz` archive
/// (`GET /api/v1/clusters/{cid}/backups/archive`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster does not exist or decryption/archiving fails.
pub async fn download_backups_archive(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Response, ApiError> {
    let cluster = ensure_cluster_exists(state.store(), &cid).await?;
    let decrypted = state
        .store()
        .decrypt_all_backups(&cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to decrypt cluster backups: {e}")))?;

    tracing::info!(
        cluster_id = %cid,
        cluster_name = %cluster.name,
        backup_count = decrypted.len(),
        "audit: exporting decrypted cluster backups archive"
    );

    let archive_bytes = tokio::task::spawn_blocking(move || build_in_memory_tar_gz(&decrypted))
        .await
        .map_err(|e| ApiError::internal(format!("Archive task join error: {e}")))?
        .map_err(ApiError::internal)?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let disp = format!(
        "attachment; filename=\"rtkk-{}-backups-{ts}.tar.gz\"",
        cluster.name
    );
    let mut res = Response::new(Body::from(archive_bytes));
    *res.status_mut() = StatusCode::OK;
    res.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/gzip"));
    if let Ok(hv) = HeaderValue::from_str(&disp) {
        res.headers_mut().insert(CONTENT_DISPOSITION, hv);
    }
    Ok(res)
}

/// Audits, decrypts in memory, and returns the first control-plane `admin.conf` kubeconfig
/// (`GET /api/v1/clusters/{cid}/backups/kubeconfig`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if no `admin.conf` backup exists or decryption fails.
pub async fn download_backup_kubeconfig(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Response, ApiError> {
    let cluster = ensure_cluster_exists(state.store(), &cid).await?;
    let decrypted = state
        .store()
        .decrypt_all_backups(&cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to decrypt cluster backups: {e}")))?;

    let first_cp_ip = load_inventory_from_cluster_store(state.store(), &cid, &[])
        .await
        .ok()
        .and_then(|loaded| {
            let cp = loaded
                .flat
                .groups
                .get("kube_control_plane")
                .and_then(|v| v.first())?;
            loaded
                .flat
                .host_vars
                .get(cp)
                .and_then(|m| m.get("ip"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });

    let preferred = first_cp_ip.as_deref().and_then(|cp_ip| {
        decrypted.iter().find(|entry| {
            (entry.record.category == BackupCategory::Kubeconfig
                || entry.record.rel_path.ends_with("admin.conf"))
                && entry.record.node_ip == cp_ip
        })
    });
    let chosen = preferred.or_else(|| {
        decrypted.iter().find(|entry| {
            entry.record.category == BackupCategory::Kubeconfig
                || entry.record.rel_path.ends_with("admin.conf")
        })
    });
    let Some(kube_entry) = chosen else {
        return Err(ApiError::not_found(
            "No encrypted admin.conf kubeconfig snapshot found for this cluster",
        ));
    };

    tracing::info!(
        cluster_id = %cid,
        cluster_name = %cluster.name,
        node_ip = %kube_entry.record.node_ip,
        rel_path = %kube_entry.record.rel_path,
        "audit: exporting decrypted cluster kubeconfig"
    );

    let mut res = Response::new(Body::from(kube_entry.plaintext.clone()));
    *res.status_mut() = StatusCode::OK;
    res.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/x-yaml"));
    Ok(res)
}
