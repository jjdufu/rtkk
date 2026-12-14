//! Inventory studio API routes (`GET/PUT/PATCH/DELETE /api/v1/inventory`, `ssh-key`, `validate`, and SSH/`become` `probe`).

use crate::cli::build_target_configs_for_flat;
use crate::connector::{TargetConfig, create_connector};
use crate::daemon::auth::RequireAuth;
use crate::daemon::mask::{
    contains_mask_placeholder, mask_inventory_value, restore_masked_secrets,
};
use crate::daemon::state::{ApiError, DaemonState};
use crate::inventory::{FlatInventory, Inventory, resolve_inventory};
use crate::workspace::Workspace;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

/// Dynamically derived cluster variables exposed to the Inventory Studio UI.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DerivedInventoryVars {
    /// First control-plane hostname.
    pub first_control_plane: Option<String>,
    /// Comma-separated `https://ip:2379` etcd endpoints.
    pub etcd_endpoints_str: String,
    /// Comma-separated `name=https://ip:2380` etcd initial cluster string.
    pub etcd_initial_cluster: String,
}

/// Response returned by `GET /api/v1/inventory`.
#[derive(Debug, Serialize)]
pub struct GetInventoryResponse {
    /// Whether minimum cluster topology, control-plane endpoint, and private registry URL are configured.
    pub configured: bool,
    /// Count of resolved cluster hosts excluding `localhost`.
    pub hosts_count: usize,
    /// Masked structured inventory object.
    pub inventory: Value,
    /// Resolved deterministic group -> hostnames map.
    pub groups: HashMap<String, Vec<String>>,
    /// Derived topology variables.
    pub derived: DerivedInventoryVars,
    /// Masked YAML representation for the source editor tab.
    pub masked_yaml: String,
}

/// Payload accepted by `PUT /api/v1/inventory` and `POST /api/v1/inventory/validate`.
#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum InventoryWritePayload {
    /// Structured JSON inventory object from form tabs.
    Structured {
        /// Candidate inventory object (may contain `"********"` placeholders).
        inventory: Value,
    },
    /// Raw YAML text from the YAML source tab.
    Yaml {
        /// Candidate YAML text (may contain `"********"` placeholders).
        raw_yaml: String,
    },
}

/// Response returned by `PUT /api/v1/inventory` and `PATCH /api/v1/inventory`.
#[derive(Debug, Serialize)]
pub struct PutInventoryResponse {
    /// Always `true` when persisted.
    pub saved: bool,
    /// Workspace-relative `.bak` snapshot path.
    pub backup_path: &'static str,
    /// Whether the saved inventory satisfies cluster readiness requirements.
    pub configured: bool,
    /// Count of resolved cluster hosts excluding `localhost`.
    pub hosts_count: usize,
    /// Resolved deterministic group -> hostnames map.
    pub groups: HashMap<String, Vec<String>>,
    /// Recomputed derived cluster variables.
    pub derived: DerivedInventoryVars,
    /// Non-blocking configuration advisories.
    pub warnings: Vec<String>,
}

/// Response returned by `DELETE /api/v1/inventory`.
#[derive(Debug, Serialize)]
pub struct DeleteInventoryResponse {
    /// Always `true` when reset to clean-slate skeleton.
    pub reset: bool,
    /// Always `false` after resetting to clean-slate skeleton.
    pub configured: bool,
    /// Always `0` after resetting to clean-slate skeleton.
    pub hosts_count: usize,
}

#[derive(Debug, Deserialize)]
struct PutSshKeyJsonPayload {
    private_key_pem: String,
}

/// Response returned by `PUT /api/v1/inventory/ssh-key`.
#[derive(Debug, Serialize)]
pub struct PutSshKeyResponse {
    /// Always `true` when persisted with `0600` permissions.
    pub saved: bool,
    /// Workspace-relative path to the managed SSH private key (`"pki/ssh/id_ssh"`).
    pub key_rel_path: &'static str,
}

/// Response returned by `POST /api/v1/inventory/validate`.
#[derive(Debug, Serialize)]
pub struct ValidateInventoryResponse {
    /// Always `true` when valid (`400` returned on hard errors).
    pub valid: bool,
    /// Count of resolved cluster hosts excluding `localhost`.
    pub hosts_count: usize,
    /// Resolved group memberships.
    pub groups: HashMap<String, Vec<String>>,
    /// Derived cluster variables.
    pub derived: DerivedInventoryVars,
    /// Non-blocking configuration advisories.
    pub warnings: Vec<String>,
}

/// Request body for `POST /api/v1/inventory/probe`.
#[derive(Debug, Default, Deserialize)]
pub struct ProbeHostsRequest {
    /// Hostnames to probe (empty means probe all inventory hosts).
    #[serde(default)]
    pub hosts: Vec<String>,
}

/// Per-host read-only connectivity and privilege probe result.
#[derive(Debug, Serialize)]
pub struct HostProbeResult {
    /// Inventory hostname alias.
    pub host: String,
    /// Target IP or address.
    pub ip: String,
    /// Whether connection and privilege escalation succeeded.
    pub reachable: bool,
    /// Effective numeric user ID (`0` when `root` / `sudo` / `su` succeeded).
    pub uid: Option<u32>,
    /// Operating system `PRETTY_NAME`.
    pub os_pretty: String,
    /// Machine architecture (`uname -m`).
    pub arch: String,
    /// Detected network interface names.
    pub nics: Vec<String>,
    /// Round-trip probe latency in milliseconds.
    pub latency_ms: u64,
    /// Missing required Debian 13 packages if detected.
    pub missing_packages: Vec<String>,
    /// Diagnostic error if unreachable.
    pub error: Option<String>,
}

/// Response returned by `POST /api/v1/inventory/probe`.
#[derive(Debug, Serialize)]
pub struct ProbeHostsResponse {
    /// Ordered probe results matching requested hosts.
    pub results: Vec<HostProbeResult>,
}

/// Evaluates the unified 4-condition cluster readiness predicate for an inventory.
#[must_use]
pub(crate) fn is_inventory_configured(raw_doc: &Value, flat: &FlatInventory) -> bool {
    let has_hosts = flat
        .groups
        .get("all")
        .is_some_and(|hosts| hosts.iter().any(|h| h != "localhost"));
    let Some(first_cp) = flat
        .groups
        .get("kube_control_plane")
        .and_then(|hosts| hosts.first())
    else {
        return false;
    };
    if !has_hosts {
        return false;
    }

    let cp_vars = flat.host_vars.get(first_cp);
    let cp_endpoint = cp_vars
        .and_then(|m| m.get("control_plane_endpoint"))
        .or_else(|| {
            raw_doc
                .get("vars")
                .and_then(|v| v.get("control_plane_endpoint"))
        })
        .or_else(|| {
            raw_doc
                .get("all")
                .and_then(|a| a.get("vars"))
                .and_then(|v| v.get("control_plane_endpoint"))
        })
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());

    let reg_url = cp_vars
        .and_then(|m| m.get("registry"))
        .and_then(|r| r.get("url"))
        .or_else(|| {
            raw_doc
                .get("vars")
                .and_then(|v| v.get("registry"))
                .and_then(|r| r.get("url"))
        })
        .or_else(|| {
            raw_doc
                .get("all")
                .and_then(|a| a.get("vars"))
                .and_then(|v| v.get("registry"))
                .and_then(|r| r.get("url"))
        })
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());

    cp_endpoint && reg_url
}

/// Checks whether the workspace's on-disk `configs/inventory.yaml` satisfies [`is_inventory_configured`].
#[must_use]
pub(crate) fn is_workspace_configured(ws: &Workspace) -> bool {
    let Ok(raw_text) = std::fs::read_to_string(ws.inventory_path()) else {
        return false;
    };
    let Ok(raw_doc) = serde_yml::from_str::<Value>(&raw_text) else {
        return false;
    };
    let Ok(inv) = serde_yml::from_str::<Inventory>(&raw_text) else {
        return false;
    };
    let Ok(flat) = resolve_inventory(&inv) else {
        return false;
    };
    is_inventory_configured(&raw_doc, &flat)
}

/// Resolves relative `ssh.private_key` paths against `work_dir` when the workspace file exists.
pub(crate) fn resolve_workspace_ssh_key_path(work_dir: &Path, tc: &mut TargetConfig) {
    if let Some(ref mut ssh) = tc.ssh
        && let Some(ref pk) = ssh.private_key
    {
        let p = Path::new(pk);
        if p.is_relative() {
            let candidate = work_dir.join(p);
            if candidate.is_file() {
                ssh.private_key = Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
}

fn json_merge_patch(target: &mut Value, patch: &Value) {
    if let Value::Object(patch_map) = patch {
        if !target.is_object() {
            *target = Value::Object(serde_json::Map::new());
        }
        if let Some(target_map) = target.as_object_mut() {
            for (k, v) in patch_map {
                if v.is_null() {
                    target_map.remove(k);
                } else if let Some(existing) = target_map.get_mut(k) {
                    json_merge_patch(existing, v);
                } else {
                    let mut fresh = Value::Null;
                    json_merge_patch(&mut fresh, v);
                    target_map.insert(k.clone(), fresh);
                }
            }
        }
    } else {
        *target = patch.clone();
    }
}

fn count_cluster_hosts(flat: &FlatInventory) -> usize {
    flat.groups.get("all").map_or(0, |hosts| {
        hosts.iter().filter(|h| *h != "localhost").count()
    })
}

fn extract_derived(flat: &FlatInventory) -> DerivedInventoryVars {
    let ref_host = flat
        .groups
        .get("kube_control_plane")
        .and_then(|v| v.first())
        .or_else(|| flat.groups.get("all").and_then(|v| v.first()));
    let Some(h) = ref_host else {
        return DerivedInventoryVars::default();
    };
    let Some(vars) = flat.host_vars.get(h) else {
        return DerivedInventoryVars::default();
    };
    DerivedInventoryVars {
        first_control_plane: vars
            .get("first_control_plane")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        etcd_endpoints_str: vars
            .get("etcd_endpoints_str")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        etcd_initial_cluster: vars
            .get("etcd_initial_cluster")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    }
}

fn parse_and_resolve_candidate(
    payload: InventoryWritePayload,
    work_dir: &Path,
    inv_path: &Path,
) -> Result<(Value, FlatInventory, Vec<String>), ApiError> {
    let mut candidate_val: Value = match payload {
        InventoryWritePayload::Structured { inventory } => inventory,
        InventoryWritePayload::Yaml { raw_yaml } => serde_yml::from_str(&raw_yaml)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid YAML syntax: {e}")))?,
    };

    if inv_path.is_file() {
        let disk_raw = std::fs::read_to_string(inv_path)
            .map_err(|e| ApiError::internal(format!("Failed to read existing inventory: {e}")))?;
        if let Ok(disk_val) = serde_yml::from_str::<Value>(&disk_raw) {
            restore_masked_secrets(&mut candidate_val, &disk_val);
        }
    }

    if contains_mask_placeholder(&candidate_val) {
        return Err(ApiError::invalid_argument(
            "Cannot save masked secret placeholder '********' without an existing secret on disk",
        ));
    }

    let yaml_str = serde_yml::to_string(&candidate_val).map_err(|e| {
        ApiError::invalid_argument(format!("Failed to serialize inventory YAML: {e}"))
    })?;
    let parsed_inv: Inventory = serde_yml::from_str(&yaml_str)
        .map_err(|e| ApiError::invalid_argument(format!("Invalid inventory schema: {e}")))?;
    let mut flat = resolve_inventory(&parsed_inv).map_err(ApiError::invalid_argument)?;
    crate::playbook::inject_dynamic_inventory_vars(&flat.groups, &mut flat.host_vars);
    crate::playbook::inject_runtime_vars(&mut flat.host_vars, &inv_path.to_string_lossy());
    let _ = build_target_configs_for_flat(&flat)
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let mut warnings = Vec::new();
    for (hname, hvars) in &flat.host_vars {
        if let Some(cv) = hvars.get("cert_validity")
            && !cv.is_null()
            && cv.as_str().is_none_or(|s| !s.trim().is_empty())
        {
            crate::cert::parse_duration_value(cv).map_err(|e| {
                ApiError::invalid_argument(format!("Invalid cert_validity on host '{hname}': {e}"))
            })?;
        }
        if let Some(pk_raw) = hvars
            .get("ansible_ssh_private_key_file")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let resolved = crate::utils::expand_tilde_path(pk_raw);
            let exists_in_ws = resolved.is_relative() && work_dir.join(&resolved).exists();
            if !resolved.exists() && !exists_in_ws {
                warnings.push(format!(
                    "Host '{hname}' SSH private key file not found on Daemon host: {} (from '{pk_raw}')",
                    resolved.display()
                ));
            }
        }
    }
    if flat
        .groups
        .get("kube_control_plane")
        .is_none_or(Vec::is_empty)
    {
        warnings.push("kube_control_plane group has 0 hosts".to_string());
    }
    Ok((candidate_val, flat, warnings))
}

fn write_raw_inventory_with_backup(inv_path: &Path, yaml_out: &str) -> Result<(), ApiError> {
    let bak_path = inv_path.with_extension("yaml.bak");
    if inv_path.is_file() {
        std::fs::copy(inv_path, &bak_path).map_err(|e| {
            ApiError::internal(format!(
                "Failed to write backup {}: {e}",
                bak_path.display()
            ))
        })?;
        #[cfg(unix)]
        {
            let _ = std::fs::set_permissions(&bak_path, std::fs::Permissions::from_mode(0o600));
        }
    }
    let pid = std::process::id();
    let nonce: u64 = rand::random();
    let tmp_path = inv_path.with_file_name(format!(".inventory.yaml.tmp.{pid}.{nonce:016x}"));
    std::fs::write(&tmp_path, yaml_out.as_bytes())
        .map_err(|e| ApiError::internal(format!("Failed to write temp inventory: {e}")))?;
    #[cfg(unix)]
    {
        let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp_path, inv_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        ApiError::internal(format!("Failed to atomically replace inventory.yaml: {e}"))
    })
}

fn write_inventory_with_backup(inv_path: &Path, val: &Value) -> Result<(), ApiError> {
    let yaml_out = serde_yml::to_string(val)
        .map_err(|e| ApiError::internal(format!("YAML serialization error: {e}")))?;
    write_raw_inventory_with_backup(inv_path, &yaml_out)
}

/// Reads and masks `configs/inventory.yaml` (`GET /api/v1/inventory`).
///
/// # Errors
///
/// Returns [`ApiError`] if reading or parsing `configs/inventory.yaml` fails.
pub async fn get_inventory(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<GetInventoryResponse>, ApiError> {
    let inv_path = state.workspace().inventory_path();
    let raw_text = tokio::fs::read_to_string(&inv_path)
        .await
        .map_err(|e| ApiError::not_found(format!("Failed to read inventory.yaml: {e}")))?;
    let raw_val: Value = serde_yml::from_str(&raw_text)
        .map_err(|e| ApiError::invalid_argument(format!("Malformed inventory.yaml: {e}")))?;
    let parsed_inv: Inventory = serde_yml::from_str(&raw_text)
        .map_err(|e| ApiError::invalid_argument(format!("Invalid inventory structure: {e}")))?;
    let mut flat = resolve_inventory(&parsed_inv).map_err(ApiError::invalid_argument)?;
    crate::playbook::inject_dynamic_inventory_vars(&flat.groups, &mut flat.host_vars);
    crate::playbook::inject_runtime_vars(&mut flat.host_vars, &inv_path.to_string_lossy());

    let configured = is_inventory_configured(&raw_val, &flat);
    let hosts_count = count_cluster_hosts(&flat);
    let derived = extract_derived(&flat);
    let masked_val = mask_inventory_value(&raw_val);
    let masked_yaml = serde_yml::to_string(&masked_val)
        .map_err(|e| ApiError::internal(format!("Failed to render masked YAML: {e}")))?;

    Ok(Json(GetInventoryResponse {
        configured,
        hosts_count,
        inventory: masked_val,
        groups: flat.groups,
        derived,
        masked_yaml,
    }))
}

fn is_yaml_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            let lower = ct.to_ascii_lowercase();
            lower.contains("application/x-yaml") || lower.contains("text/yaml")
        })
}

/// Validates, restores unmodified masked secrets, backs up, and saves `configs/inventory.yaml`.
///
/// Accepts both structured JSON payloads (`{"mode":"structured"|"yaml", ...}`) and raw YAML bodies
/// when `Content-Type` is `application/x-yaml` or `text/yaml`.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) on validation failure, active job lock, or I/O error.
pub async fn put_inventory(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PutInventoryResponse>, ApiError> {
    if let Some(active_id) = state.jobs().active_mutating_job_id() {
        return Err(ApiError::conflict_active_job(&active_id));
    }
    let payload = if is_yaml_content_type(&headers) {
        let raw_yaml = String::from_utf8(body.to_vec()).map_err(|e| {
            ApiError::invalid_argument(format!("YAML body must be valid UTF-8: {e}"))
        })?;
        InventoryWritePayload::Yaml { raw_yaml }
    } else {
        serde_json::from_slice::<InventoryWritePayload>(&body).map_err(|e| {
            ApiError::invalid_argument(format!("Invalid inventory JSON payload: {e}"))
        })?
    };

    let work_dir = state.workspace().root().to_path_buf();
    let inv_path = state.workspace().inventory_path();
    let (merged_val, flat, warnings) =
        tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
            let (val, flat, warnings) = parse_and_resolve_candidate(payload, &work_dir, &inv_path)?;
            write_inventory_with_backup(&inv_path, &val)?;
            Ok((val, flat, warnings))
        })
        .await
        .map_err(|e| ApiError::internal(format!("Inventory write join error: {e}")))??;

    let configured = is_inventory_configured(&merged_val, &flat);
    let hosts_count = count_cluster_hosts(&flat);
    let derived = extract_derived(&flat);
    Ok(Json(PutInventoryResponse {
        saved: true,
        backup_path: "configs/inventory.yaml.bak",
        configured,
        hosts_count,
        groups: flat.groups,
        derived,
        warnings,
    }))
}

/// Applies an RFC 7396 JSON Merge Patch onto `configs/inventory.yaml` (`PATCH /api/v1/inventory`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) if the patch is not a JSON object, another
/// mutating job is active, or schema validation fails.
pub async fn patch_inventory(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Json(patch_val): Json<Value>,
) -> Result<Json<PutInventoryResponse>, ApiError> {
    if let Some(active_id) = state.jobs().active_mutating_job_id() {
        return Err(ApiError::conflict_active_job(&active_id));
    }
    if !patch_val.is_object() {
        return Err(ApiError::invalid_argument(
            "PATCH /api/v1/inventory body must be a JSON object",
        ));
    }
    let work_dir = state.workspace().root().to_path_buf();
    let inv_path = state.workspace().inventory_path();
    let (merged_val, flat, warnings) =
        tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
            let mut base_val = if inv_path.is_file() {
                let disk_raw = std::fs::read_to_string(&inv_path).map_err(|e| {
                    ApiError::internal(format!("Failed to read existing inventory: {e}"))
                })?;
                serde_yml::from_str::<Value>(&disk_raw).map_err(|e| {
                    ApiError::invalid_argument(format!("Existing inventory.yaml malformed: {e}"))
                })?
            } else {
                Value::Object(serde_json::Map::new())
            };
            json_merge_patch(&mut base_val, &patch_val);
            let payload = InventoryWritePayload::Structured {
                inventory: base_val,
            };
            let (val, flat, warnings) = parse_and_resolve_candidate(payload, &work_dir, &inv_path)?;
            write_inventory_with_backup(&inv_path, &val)?;
            Ok((val, flat, warnings))
        })
        .await
        .map_err(|e| ApiError::internal(format!("Inventory patch join error: {e}")))??;

    let configured = is_inventory_configured(&merged_val, &flat);
    let hosts_count = count_cluster_hosts(&flat);
    let derived = extract_derived(&flat);
    Ok(Json(PutInventoryResponse {
        saved: true,
        backup_path: "configs/inventory.yaml.bak",
        configured,
        hosts_count,
        groups: flat.groups,
        derived,
        warnings,
    }))
}

/// Resets `configs/inventory.yaml` to the embedded clean-slate skeleton (`DELETE /api/v1/inventory`).
///
/// # Errors
///
/// Returns [`ApiError`] (`409` or `500`) if a mutating job is active or disk persistence fails.
pub async fn delete_inventory(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<DeleteInventoryResponse>, ApiError> {
    if let Some(active_id) = state.jobs().active_mutating_job_id() {
        return Err(ApiError::conflict_active_job(&active_id));
    }
    let inv_path = state.workspace().inventory_path();
    tokio::task::spawn_blocking(move || {
        write_raw_inventory_with_backup(&inv_path, Workspace::default_inventory_yaml())
    })
    .await
    .map_err(|e| ApiError::internal(format!("Inventory reset join error: {e}")))??;

    Ok(Json(DeleteInventoryResponse {
        reset: true,
        configured: false,
        hosts_count: 0,
    }))
}

fn validate_private_key_pem(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::invalid_argument(
            "SSH private key PEM body cannot be empty",
        ));
    }
    let has_begin = trimmed
        .lines()
        .next()
        .is_some_and(|l| l.starts_with("-----BEGIN ") && l.ends_with("PRIVATE KEY-----"));
    let has_end = trimmed
        .lines()
        .last()
        .is_some_and(|l| l.starts_with("-----END ") && l.ends_with("PRIVATE KEY-----"));
    if !has_begin || !has_end {
        return Err(ApiError::invalid_argument(
            "Invalid SSH private key PEM: missing BEGIN/END PRIVATE KEY header or footer",
        ));
    }
    Ok(format!("{trimmed}\n"))
}

/// Persists an SSH private key under `<work_dir>/pki/ssh/id_ssh` (`0600`) and updates
/// `vars.ansible_ssh_private_key_file` (`PUT /api/v1/inventory/ssh-key`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) on invalid PEM, active mutating job, or I/O error.
pub async fn put_inventory_ssh_key(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PutSshKeyResponse>, ApiError> {
    if let Some(active_id) = state.jobs().active_mutating_job_id() {
        return Err(ApiError::conflict_active_job(&active_id));
    }
    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"));
    let raw_pem = if is_json {
        let parsed: PutSshKeyJsonPayload = serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid JSON payload: {e}")))?;
        parsed.private_key_pem
    } else {
        String::from_utf8(body.to_vec())
            .map_err(|e| ApiError::invalid_argument(format!("SSH key must be valid UTF-8: {e}")))?
    };
    let normalized_pem = validate_private_key_pem(&raw_pem)?;

    let ws = state.workspace().clone();
    tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let ssh_dir = ws.pki_dir().join("ssh");
        std::fs::create_dir_all(&ssh_dir).map_err(|e| {
            ApiError::internal(format!(
                "Failed to create SSH key directory {}: {e}",
                ssh_dir.display()
            ))
        })?;
        #[cfg(unix)]
        {
            std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o700)).map_err(
                |e| {
                    ApiError::internal(format!(
                        "Failed to harden directory mode 0700 on {}: {e}",
                        ssh_dir.display()
                    ))
                },
            )?;
        }

        let key_path = ssh_dir.join("id_ssh");
        let pid = std::process::id();
        let nonce: u64 = rand::random();
        let tmp_key = ssh_dir.join(format!(".id_ssh.tmp.{pid}.{nonce:016x}"));
        std::fs::write(&tmp_key, normalized_pem.as_bytes()).map_err(|e| {
            ApiError::internal(format!("Failed to write temp SSH private key: {e}"))
        })?;
        #[cfg(unix)]
        {
            std::fs::set_permissions(&tmp_key, std::fs::Permissions::from_mode(0o600)).map_err(
                |e| ApiError::internal(format!("Failed to set 0600 on SSH private key: {e}")),
            )?;
        }
        std::fs::rename(&tmp_key, &key_path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_key);
            ApiError::internal(format!("Failed to atomically install SSH private key: {e}"))
        })?;

        let inv_path = ws.inventory_path();
        if inv_path.is_file() {
            let disk_raw = std::fs::read_to_string(&inv_path)
                .map_err(|e| ApiError::internal(format!("Failed to read inventory.yaml: {e}")))?;
            let mut inv_val: Value = serde_yml::from_str(&disk_raw)
                .map_err(|e| ApiError::invalid_argument(format!("Invalid inventory.yaml: {e}")))?;
            json_merge_patch(
                &mut inv_val,
                &serde_json::json!({
                    "vars": {
                        "ansible_ssh_private_key_file": "pki/ssh/id_ssh"
                    }
                }),
            );
            write_inventory_with_backup(&inv_path, &inv_val)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| ApiError::internal(format!("SSH key write join error: {e}")))??;

    Ok(Json(PutSshKeyResponse {
        saved: true,
        key_rel_path: "pki/ssh/id_ssh",
    }))
}

/// Validates a candidate inventory without modifying disk (`POST /api/v1/inventory/validate`).
///
/// # Errors
///
/// Returns [`ApiError::invalid_argument`] if schema or group DAG validation fails.
pub async fn validate_inventory(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Json(payload): Json<InventoryWritePayload>,
) -> Result<Json<ValidateInventoryResponse>, ApiError> {
    let work_dir = state.workspace().root().to_path_buf();
    let inv_path = state.workspace().inventory_path();
    let (_val, flat, warnings) = tokio::task::spawn_blocking(move || {
        parse_and_resolve_candidate(payload, &work_dir, &inv_path)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Validate join error: {e}")))??;
    let hosts_count = count_cluster_hosts(&flat);
    let derived = extract_derived(&flat);
    Ok(Json(ValidateInventoryResponse {
        valid: true,
        hosts_count,
        groups: flat.groups,
        derived,
        warnings,
    }))
}

async fn probe_single_host(host: String, tc: crate::connector::TargetConfig) -> HostProbeResult {
    let started = Instant::now();
    let ip = tc.host.clone();
    let script = concat!(
        "id -u; ",
        "if [ -f /etc/os-release ]; then . /etc/os-release; printf '%s\\n' \"${PRETTY_NAME:-Linux}\"; else uname -s; fi; ",
        "uname -m; ",
        "if command -v ip >/dev/null 2>&1; then ip -o link show | awk -F': ' '{print $2}' | cut -d'@' -f1 | grep -v '^lo$' | paste -sd, -; else printf 'lo\\n'; fi"
    );
    let probe_fut = async {
        let conn = create_connector(&tc).await.map_err(|e| e.to_string())?;
        let out = conn.execute_shell(script).await.map_err(|e| e.to_string());
        let _ = conn.close().await;
        out
    };
    let latency_ms =
        |s: Instant| -> u64 { u64::try_from(s.elapsed().as_millis()).unwrap_or(u64::MAX) };

    match tokio::time::timeout(Duration::from_secs(8), probe_fut).await {
        Ok(Ok(cmd_res)) if cmd_res.exit_code == 0 => {
            let stdout = String::from_utf8_lossy(&cmd_res.stdout);
            let mut lines = stdout.lines().map(str::trim);
            let uid = lines.next().and_then(|s| s.parse::<u32>().ok());
            let os_pretty = lines.next().unwrap_or("Unknown").to_string();
            let arch = lines.next().unwrap_or("unknown").to_string();
            let nics: Vec<String> = lines
                .next()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            HostProbeResult {
                host,
                ip,
                reachable: true,
                uid,
                os_pretty,
                arch,
                nics,
                latency_ms: latency_ms(started),
                missing_packages: Vec::new(),
                error: None,
            }
        }
        Ok(Ok(cmd_res)) => {
            let stderr = String::from_utf8_lossy(&cmd_res.stderr);
            HostProbeResult {
                host,
                ip,
                reachable: false,
                uid: None,
                os_pretty: String::new(),
                arch: String::new(),
                nics: Vec::new(),
                latency_ms: latency_ms(started),
                missing_packages: Vec::new(),
                error: Some(format!(
                    "Probe exited with {}: {}",
                    cmd_res.exit_code,
                    stderr.trim()
                )),
            }
        }
        Ok(Err(err)) => HostProbeResult {
            host,
            ip,
            reachable: false,
            uid: None,
            os_pretty: String::new(),
            arch: String::new(),
            nics: Vec::new(),
            latency_ms: latency_ms(started),
            missing_packages: Vec::new(),
            error: Some(err),
        },
        Err(_) => HostProbeResult {
            host,
            ip,
            reachable: false,
            uid: None,
            os_pretty: String::new(),
            arch: String::new(),
            nics: Vec::new(),
            latency_ms: latency_ms(started),
            missing_packages: Vec::new(),
            error: Some("Connection timed out after 8s".to_string()),
        },
    }
}

/// Probes SSH / `sudo` / `su` connectivity and OS metadata on target hosts (`POST /api/v1/inventory/probe`).
///
/// # Errors
///
/// Returns [`ApiError`] if the workspace `inventory.yaml` cannot be loaded.
pub async fn probe_inventory_hosts(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Json(req): Json<ProbeHostsRequest>,
) -> Result<Json<ProbeHostsResponse>, ApiError> {
    let inv_str = state
        .workspace()
        .inventory_path()
        .to_string_lossy()
        .into_owned();
    let loaded = crate::cli::load_inventory(&inv_str)
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let target_hosts: Vec<String> = if req.hosts.is_empty() {
        loaded.flat.groups.get("all").cloned().unwrap_or_default()
    } else {
        req.hosts
    };

    let work_dir = state.workspace().root();
    let mut handles = Vec::with_capacity(target_hosts.len());
    for h in target_hosts {
        let mut tc = if h == "localhost" {
            crate::connector::TargetConfig {
                host: "127.0.0.1".to_string(),
                connector_type: Some(crate::connector::ConnectorType::Local),
                ssh: None,
                privilege: None,
            }
        } else if let Some(cfg) = loaded.target_configs.get(&h) {
            cfg.clone()
        } else {
            return Err(ApiError::invalid_argument(format!(
                "Host '{h}' does not exist in inventory"
            )));
        };
        resolve_workspace_ssh_key_path(work_dir, &mut tc);
        handles.push(tokio::spawn(probe_single_host(h, tc)));
    }

    let mut results = Vec::with_capacity(handles.len());
    for handle in handles {
        if let Ok(res) = handle.await {
            results.push(res);
        }
    }
    Ok(Json(ProbeHostsResponse { results }))
}
