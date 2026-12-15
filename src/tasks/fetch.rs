use super::{Task, TaskExecutionContext, TaskModuleError, TaskResult, render_value};
use crate::cert::parse_x509_metadata_pem;
use crate::connector::Connector;
use crate::db::models::{BackupCategory, UpsertCertificateInput};
use crate::utils::shell_single_quote;
use serde_json::Value;
use sha2::Digest as _;
use std::path::Path;
use tokio::io::AsyncReadExt as _;

const MAX_IN_MEMORY_FETCH_BYTES: usize = 16 * 1024 * 1024;

async fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .await
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        if let Some(slice) = buf.get(..n) {
            hasher.update(slice);
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn infer_backup_category(rel_path: &str) -> BackupCategory {
    let lower = rel_path.to_ascii_lowercase();
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if lower.contains("kubeconfig") || ext.eq_ignore_ascii_case("conf") {
        BackupCategory::Kubeconfig
    } else if lower.contains("pki/")
        || ext.eq_ignore_ascii_case("pem")
        || ext.eq_ignore_ascii_case("crt")
        || ext.eq_ignore_ascii_case("key")
        || ext.eq_ignore_ascii_case("pub")
    {
        BackupCategory::Pki
    } else if lower.contains("systemd/")
        || ext.eq_ignore_ascii_case("service")
        || ext.eq_ignore_ascii_case("timer")
    {
        BackupCategory::Systemd
    } else if lower.contains("containerd") {
        BackupCategory::Containerd
    } else {
        BackupCategory::Manifest
    }
}

fn parse_backup_uri(dest: &str) -> Result<Option<(BackupCategory, String)>, TaskModuleError> {
    if let Some(rest) = dest.strip_prefix("backup://") {
        let (cat_str, rel_path) = rest.split_once('/').ok_or_else(|| {
            TaskModuleError::Message(format!(
                "fetch: backup:// URI must be backup://<category>/<rel_path>, got '{dest}'"
            ))
        })?;
        let cat = BackupCategory::parse_db(cat_str.trim()).ok_or_else(|| {
            TaskModuleError::Message(format!("fetch: unknown backup category '{cat_str}'"))
        })?;
        let clean_rel = rel_path.trim().trim_start_matches('/');
        if clean_rel.is_empty() || clean_rel.contains("..") {
            return Err(TaskModuleError::Message(format!(
                "fetch: invalid backup relative path '{rel_path}'"
            )));
        }
        return Ok(Some((cat, clean_rel.to_owned())));
    }
    if let Some(rel) = dest
        .strip_prefix("./rtkk_bak/")
        .or_else(|| dest.strip_prefix("rtkk_bak/"))
    {
        let clean_rel = rel.trim().trim_start_matches('/');
        if clean_rel.is_empty() || clean_rel.contains("..") {
            return Err(TaskModuleError::Message(format!(
                "fetch: invalid backup relative path '{dest}'"
            )));
        }
        return Ok(Some((
            infer_backup_category(clean_rel),
            clean_rel.to_owned(),
        )));
    }
    Ok(None)
}

async fn execute_fetch_to_backup_store(
    src: &str,
    dest: &str,
    category: BackupCategory,
    rel_path: &str,
    connector: &Connector,
    host_vars: &Value,
    task_ctx: &TaskExecutionContext,
) -> Result<TaskResult, TaskModuleError> {
    let store = task_ctx.asset_store.as_ref().ok_or_else(|| {
        TaskModuleError::Message("fetch: backup:// requires an active AssetStore".to_owned())
    })?;
    let cid = task_ctx.cluster_id.as_deref().ok_or_else(|| {
        TaskModuleError::Message("fetch: backup:// requires cluster_id context".to_owned())
    })?;

    let before_sha = store
        .get_backup_sha256(cid, rel_path)
        .await
        .map_err(|e| TaskModuleError::Message(format!("failed to query backup sha256: {e}")))?;

    if let Some(ref existing_sha) = before_sha {
        let src_q = shell_single_quote(src);
        let remote_sha_cmd = super::remote_fs::shell_sha256_cmd(&src_q);
        match connector.execute_shell(&remote_sha_cmd).await {
            Ok(remote_res) if remote_res.exit_code == 0 => {
                let out_str = String::from_utf8_lossy(&remote_res.stdout);
                if let Some(remote_sha) = out_str.split_whitespace().next()
                    && remote_sha.trim().eq_ignore_ascii_case(existing_sha.trim())
                {
                    return Ok(TaskResult {
                        stdout: format!("encrypted backup already identical: {dest}"),
                        stderr: String::new(),
                        exit_code: 0,
                        changed: false,
                        failed: false,
                    });
                }
            }
            Ok(_) => {}
            Err(e) => return Err(TaskModuleError::from_connector(e)),
        }
    }

    let bytes = connector
        .fetch_bytes_bounded(Path::new(src), MAX_IN_MEMORY_FETCH_BYTES)
        .await
        .map_err(TaskModuleError::from_connector)?;
    let after_sha = sha256_bytes_hex(&bytes);
    if before_sha.as_deref() == Some(after_sha.as_str()) {
        return Ok(TaskResult {
            stdout: format!("encrypted backup already identical: {dest}"),
            stderr: String::new(),
            exit_code: 0,
            changed: false,
            failed: false,
        });
    }

    let node_ip = host_vars
        .get("ip")
        .or_else(|| host_vars.get("inventory_hostname"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");

    store
        .upsert_encrypted_backup(cid, node_ip, category, rel_path, bytes)
        .await
        .map_err(|e| TaskModuleError::Message(format!("failed to store encrypted backup: {e}")))?;

    Ok(TaskResult {
        stdout: format!(
            "fetched encrypted backup {src} -> backup://{}/{rel_path}",
            category.as_str()
        ),
        stderr: String::new(),
        exit_code: 0,
        changed: true,
        failed: false,
    })
}

fn strip_pki_dir_prefix<'a>(raw_path: &'a str, host_vars: &Value) -> Option<&'a str> {
    if let Some(pki_dir) = host_vars
        .get("pki_dir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let normalized = pki_dir.trim_end_matches('/');
        if !normalized.is_empty()
            && let Some(rest) = raw_path.strip_prefix(normalized)
            && let Some(rel) = rest.strip_prefix('/')
        {
            return Some(rel);
        }
        if let Some(bare) = normalized.strip_prefix("./")
            && !bare.is_empty()
            && let Some(rest) = raw_path.strip_prefix(bare)
            && let Some(rel) = rest.strip_prefix('/')
        {
            return Some(rel);
        }
    }
    raw_path
        .strip_prefix("./pki/")
        .or_else(|| raw_path.strip_prefix("pki/"))
}

pub(crate) fn parse_diskless_pki_path(
    raw_path: &str,
    host_vars: &Value,
) -> Result<Option<String>, TaskModuleError> {
    let Some(rel) = strip_pki_dir_prefix(raw_path.trim(), host_vars) else {
        return Ok(None);
    };
    if rel.is_empty() || rel.starts_with('/') || rel.contains("..") || rel.contains('\\') {
        return Err(TaskModuleError::Message(format!(
            "invalid diskless pki path '{raw_path}': must be '<namespace>/<file>' without path traversal"
        )));
    }
    let mut parts = rel.split('/');
    let (Some(ns), Some(file), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(TaskModuleError::Message(format!(
            "invalid diskless pki path '{raw_path}': expected '<namespace>/<file>'"
        )));
    };
    if ns.is_empty()
        || file.is_empty()
        || ns == "."
        || file == "."
        || ns.contains('#')
        || file.contains('#')
        || ns.chars().any(char::is_whitespace)
        || file.chars().any(char::is_whitespace)
    {
        return Err(TaskModuleError::Message(format!(
            "invalid diskless pki path '{raw_path}': invalid namespace or filename"
        )));
    }
    let (stem, fragment) = if let Some(s) = file.strip_suffix("-key.pem") {
        (s, "key")
    } else if let Some(s) = file.strip_suffix(".key") {
        (s, "key")
    } else if let Some(s) = file
        .strip_suffix(".pem")
        .or_else(|| file.strip_suffix(".crt"))
        .or_else(|| file.strip_suffix(".pub"))
    {
        (s, "cert")
    } else {
        return Err(TaskModuleError::Message(format!(
            "unsupported diskless pki file extension in '{raw_path}'"
        )));
    };
    if stem.is_empty() || stem == "." {
        return Err(TaskModuleError::Message(format!(
            "invalid diskless pki stem in '{raw_path}'"
        )));
    }
    Ok(Some(format!("{ns}/{stem}#{fragment}")))
}

fn is_public_key_pem(pem_text: &str) -> bool {
    const MARKERS: &[(&str, &str)] = &[
        ("-----BEGIN PUBLIC KEY-----", "-----END PUBLIC KEY-----"),
        (
            "-----BEGIN RSA PUBLIC KEY-----",
            "-----END RSA PUBLIC KEY-----",
        ),
        (
            "-----BEGIN EC PUBLIC KEY-----",
            "-----END EC PUBLIC KEY-----",
        ),
    ];
    MARKERS.iter().any(|(begin, end)| {
        pem_text
            .find(begin)
            .and_then(|start| {
                let rest = pem_text.get(start.saturating_add(begin.len())..)?;
                let end_idx = rest.find(end)?;
                let body = rest.get(..end_idx)?.trim();
                Some(!body.is_empty())
            })
            .unwrap_or(false)
    })
}

async fn upsert_fetched_pki_cert(
    store: &dyn crate::db::AssetStore,
    cluster_id: Option<String>,
    lpath: &str,
    existing_key: Option<String>,
    pem_text: String,
) -> Result<(), TaskModuleError> {
    let (cn, issuer, is_ca, sans, not_before_ms, not_after_ms) =
        match parse_x509_metadata_pem(&pem_text) {
            Ok(meta) => (
                meta.cn,
                meta.issuer,
                meta.is_ca,
                meta.sans,
                meta.not_before_ms,
                meta.not_after_ms,
            ),
            Err(err) => {
                if is_public_key_pem(&pem_text) {
                    (lpath.to_owned(), String::new(), false, Vec::new(), 0, 0)
                } else {
                    return Err(TaskModuleError::Message(format!(
                        "invalid X.509 cert PEM: {err}"
                    )));
                }
            }
        };
    store
        .upsert_certificate_pair(UpsertCertificateInput {
            cluster_id,
            logical_path: lpath.to_owned(),
            cn,
            issuer,
            is_ca,
            sans,
            not_before_ms,
            not_after_ms,
            cert_pem: pem_text,
            key_pem: existing_key,
        })
        .await
        .map(|_| ())
        .map_err(|e| TaskModuleError::Message(format!("failed to store pki cert: {e}")))
}

async fn upsert_fetched_pki_key(
    store: &dyn crate::db::AssetStore,
    cluster_id: Option<String>,
    lpath: &str,
    existing: Option<crate::db::models::CertificatePair>,
    pem_text: String,
) -> Result<(), TaskModuleError> {
    let (cn, issuer, is_ca, sans, not_before_ms, not_after_ms, cert_pem) =
        if let Some(ex) = existing {
            (
                ex.record.cn,
                ex.record.issuer,
                ex.record.is_ca,
                ex.record.sans,
                ex.record.not_before_ms,
                ex.record.not_after_ms,
                ex.record.cert_pem,
            )
        } else {
            (
                lpath.to_owned(),
                String::new(),
                false,
                Vec::new(),
                0,
                0,
                String::new(),
            )
        };
    store
        .upsert_certificate_pair(UpsertCertificateInput {
            cluster_id,
            logical_path: lpath.to_owned(),
            cn,
            issuer,
            is_ca,
            sans,
            not_before_ms,
            not_after_ms,
            cert_pem,
            key_pem: Some(pem_text),
        })
        .await
        .map(|_| ())
        .map_err(|e| TaskModuleError::Message(format!("failed to store pki key: {e}")))
}

async fn execute_fetch_to_pki_store(
    src: &str,
    pki_spec: &str,
    connector: &Connector,
    task_ctx: &TaskExecutionContext,
) -> Result<TaskResult, TaskModuleError> {
    let store = task_ctx.asset_store.as_ref().ok_or_else(|| {
        TaskModuleError::Message("fetch: pki:// requires an active AssetStore".to_owned())
    })?;
    let (logical_path, fragment) = pki_spec.split_once('#').ok_or_else(|| {
        TaskModuleError::Message(format!(
            "fetch: pki:// URI must specify #cert or #key fragment: 'pki://{pki_spec}'"
        ))
    })?;
    let lpath = logical_path.trim();
    if lpath.is_empty() {
        return Err(TaskModuleError::Message(
            "fetch: pki:// logical_path cannot be empty".to_owned(),
        ));
    }

    let bytes = connector
        .fetch_bytes_bounded(Path::new(src), MAX_IN_MEMORY_FETCH_BYTES)
        .await
        .map_err(TaskModuleError::from_connector)?;
    let pem_text = String::from_utf8(bytes)
        .map_err(|e| TaskModuleError::Message(format!("fetch pki:// non-UTF8 PEM: {e}")))?;
    let fetched_sha = sha256_bytes_hex(pem_text.as_bytes());
    let existing = store
        .get_certificate_pair(task_ctx.cluster_id.as_deref(), lpath)
        .await
        .map_err(|e| TaskModuleError::Message(format!("failed to load existing pki cert: {e}")))?;

    match fragment.trim() {
        "cert" => {
            if existing
                .as_ref()
                .is_some_and(|p| p.record.cert_sha256 == fetched_sha)
            {
                return Ok(TaskResult {
                    stdout: format!("pki certificate already identical: pki://{lpath}#cert"),
                    stderr: String::new(),
                    exit_code: 0,
                    changed: false,
                    failed: false,
                });
            }
            let existing_key = existing.and_then(|p| p.key_pem);
            upsert_fetched_pki_cert(
                store.as_ref(),
                task_ctx.cluster_id.clone(),
                lpath,
                existing_key,
                pem_text,
            )
            .await?;
        }
        "key" => {
            if existing
                .as_ref()
                .and_then(|p| p.record.key_sha256.as_deref())
                == Some(fetched_sha.as_str())
            {
                return Ok(TaskResult {
                    stdout: format!("pki private key already identical: pki://{lpath}#key"),
                    stderr: String::new(),
                    exit_code: 0,
                    changed: false,
                    failed: false,
                });
            }
            upsert_fetched_pki_key(
                store.as_ref(),
                task_ctx.cluster_id.clone(),
                lpath,
                existing,
                pem_text,
            )
            .await?;
        }
        other => {
            return Err(TaskModuleError::Message(format!(
                "fetch: unsupported pki:// fragment '#{other}' (expected #cert or #key)"
            )));
        }
    }

    Ok(TaskResult {
        stdout: format!("fetched encrypted pki asset {src} -> pki://{pki_spec}"),
        stderr: String::new(),
        exit_code: 0,
        changed: true,
        failed: false,
    })
}

pub(crate) async fn execute_fetch(
    task: &Task,
    connector: &Connector,
    host_vars: &Value,
    context: &gtmpl::Value,
    task_ctx: &TaskExecutionContext,
) -> Result<Option<TaskResult>, TaskModuleError> {
    let Some(ref fetch_config) = task.fetch else {
        return Ok(None);
    };
    let rendered = render_value(fetch_config, context)?;
    let src = rendered
        .get("src")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| TaskModuleError::Message("fetch: missing or empty src".to_string()))?;
    let dest = rendered
        .get("dest")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| TaskModuleError::Message("fetch: missing or empty dest".to_string()))?;

    if let Some(pki_spec) = dest.strip_prefix("pki://") {
        let res = execute_fetch_to_pki_store(src, pki_spec, connector, task_ctx).await?;
        return Ok(Some(res));
    }
    if task_ctx.asset_store.is_some()
        && let Some(pki_spec) = parse_diskless_pki_path(dest, host_vars)?
    {
        let res = execute_fetch_to_pki_store(src, &pki_spec, connector, task_ctx).await?;
        return Ok(Some(res));
    }

    if (task_ctx.asset_store.is_some() || dest.starts_with("backup://"))
        && let Some((category, rel_path)) = parse_backup_uri(dest)?
    {
        let res = execute_fetch_to_backup_store(
            src, dest, category, &rel_path, connector, host_vars, task_ctx,
        )
        .await?;
        return Ok(Some(res));
    }

    if task_ctx.asset_store.is_some() {
        return Err(TaskModuleError::Message(format!(
            "fetch: local filesystem dest '{dest}' is forbidden in diskless mode; use backup://<category>/<rel_path> or pki://<logical_path>#cert|key"
        )));
    }

    let dest_path = Path::new(dest);
    let before_sha = if dest_path.exists() {
        sha256_file(dest_path).await.ok()
    } else {
        None
    };

    if let Some(ref local_sha) = before_sha {
        let src_q = shell_single_quote(src);
        let remote_sha_cmd = super::remote_fs::shell_sha256_cmd(&src_q);
        match connector.execute_shell(&remote_sha_cmd).await {
            Ok(remote_res) if remote_res.exit_code == 0 => {
                let out_str = String::from_utf8_lossy(&remote_res.stdout);
                if let Some(remote_sha) = out_str.split_whitespace().next()
                    && remote_sha.trim().eq_ignore_ascii_case(local_sha.trim())
                {
                    return Ok(Some(TaskResult {
                        stdout: format!("file already fetched and is identical: {dest}"),
                        stderr: String::new(),
                        exit_code: 0,
                        changed: false,
                        failed: false,
                    }));
                }
            }
            Ok(_) => {}
            Err(e) => return Err(TaskModuleError::from_connector(e)),
        }
    }

    if let Some(parent) = dest_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| TaskModuleError::Message(format!("failed to create local dir: {e}")))?;
    }
    connector
        .fetch_file(Path::new(src), dest_path)
        .await
        .map_err(TaskModuleError::from_connector)?;

    let after_sha = sha256_file(dest_path)
        .await
        .map_err(TaskModuleError::Message)?;
    let changed = before_sha.as_deref() != Some(after_sha.as_str());
    let stdout = if changed {
        format!("fetched {src} -> {dest}")
    } else {
        format!("file already fetched and is identical: {dest}")
    };
    Ok(Some(TaskResult {
        stdout,
        stderr: String::new(),
        exit_code: 0,
        changed,
        failed: false,
    }))
}
