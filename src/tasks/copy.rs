use super::remote_fs::{
    atomic_put_bytes, atomic_put_local_path, chmod_remote, mkdir_p, octal_modes_equal,
    shell_sha256_cmd, shell_stat_octal_cmd,
};
use super::{Task, TaskExecutionContext, TaskModuleError, TaskResult, render_value};
use crate::connector::Connector;
use crate::utils::{parse_file_mode, shell_single_quote};
use serde_json::Value;
use sha2::Digest as _;
use std::path::{Path, PathBuf};

pub(crate) enum RemoteCheckOutcome {
    Identical,
    ModeMismatch,
    ContentDiffersOrMissing,
}

enum CopyPayload {
    Bytes(Vec<u8>),
    LocalFile(PathBuf),
}

pub(crate) async fn check_remote_sha_and_mode(
    connector: &Connector,
    dest: &str,
    expected_sha: &str,
    expected_mode: u32,
) -> Result<RemoteCheckOutcome, TaskModuleError> {
    let dest_q = shell_single_quote(dest);
    let stat_cmd = format!(
        "{} && {}",
        shell_stat_octal_cmd(&dest_q),
        shell_sha256_cmd(&dest_q)
    );
    let check_res = connector
        .execute_shell(&stat_cmd)
        .await
        .map_err(TaskModuleError::from_connector)?;
    if check_res.exit_code != 0 {
        return Ok(RemoteCheckOutcome::ContentDiffersOrMissing);
    }
    let out_str = String::from_utf8_lossy(&check_res.stdout);
    let mut lines = out_str.lines();
    let Some(remote_mode_str) = lines.next() else {
        return Ok(RemoteCheckOutcome::ContentDiffersOrMissing);
    };
    let Some(remote_sha_line) = lines.next() else {
        return Ok(RemoteCheckOutcome::ContentDiffersOrMissing);
    };
    let Some(remote_sha) = remote_sha_line.split_whitespace().next() else {
        return Ok(RemoteCheckOutcome::ContentDiffersOrMissing);
    };
    if !remote_sha.trim().eq_ignore_ascii_case(expected_sha.trim()) {
        return Ok(RemoteCheckOutcome::ContentDiffersOrMissing);
    }
    if octal_modes_equal(remote_mode_str, expected_mode) {
        Ok(RemoteCheckOutcome::Identical)
    } else {
        Ok(RemoteCheckOutcome::ModeMismatch)
    }
}

async fn sha256_local_file_streaming(path: &Path) -> Result<String, TaskModuleError> {
    let path_buf = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        use std::io::Read as _;
        let mut file = std::fs::File::open(&path_buf).map_err(|e| {
            TaskModuleError::Message(format!(
                "failed to open local src {}: {e}",
                path_buf.display()
            ))
        })?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = vec![0u8; 65536];
        loop {
            let n = file.read(&mut buf).map_err(|e| {
                TaskModuleError::Message(format!(
                    "failed to read local src {}: {e}",
                    path_buf.display()
                ))
            })?;
            if n == 0 {
                break;
            }
            if let Some(slice) = buf.get(..n) {
                hasher.update(slice);
            }
        }
        Ok(format!("{:x}", hasher.finalize()))
    })
    .await
    .map_err(|e| TaskModuleError::Message(format!("local sha256 task join failed: {e}")))?
}

async fn resolve_cert_spec_payload(
    store: &dyn crate::db::AssetStore,
    cluster_id: Option<&str>,
    cert_spec: &str,
    raw_src: &str,
    mode: &mut u32,
) -> Result<CopyPayload, TaskModuleError> {
    let (logical_path, fragment) = cert_spec.split_once('#').ok_or_else(|| {
        TaskModuleError::Message(format!(
            "copy: cert:// URI must specify #cert or #key fragment: '{raw_src}'"
        ))
    })?;
    let pair = store
        .get_certificate_pair(cluster_id, logical_path.trim())
        .await
        .map_err(|e| TaskModuleError::Message(format!("copy cert:// failed: {e}")))?
        .ok_or_else(|| {
            TaskModuleError::Message(format!("copy: certificate '{logical_path}' not found"))
        })?;
    match fragment.trim() {
        "cert" => {
            if pair.record.cert_pem.is_empty() {
                return Err(TaskModuleError::Message(format!(
                    "copy: certificate '{logical_path}' has no certificate content stored"
                )));
            }
            Ok(CopyPayload::Bytes(pair.record.cert_pem.into_bytes()))
        }
        "key" => {
            let key = pair.key_pem.ok_or_else(|| {
                TaskModuleError::Message(format!(
                    "copy: certificate '{logical_path}' has no private key stored"
                ))
            })?;
            *mode &= 0o600;
            Ok(CopyPayload::Bytes(key.into_bytes()))
        }
        other => Err(TaskModuleError::Message(format!(
            "copy: unsupported cert:// fragment '#{other}' (expected #cert or #key)"
        ))),
    }
}

async fn resolve_controlled_copy_src(
    raw_src: &str,
    host_vars: &Value,
    task_ctx: &TaskExecutionContext,
    mode: &mut u32,
) -> Result<CopyPayload, TaskModuleError> {
    let store = task_ctx.asset_store.as_ref().ok_or_else(|| {
        TaskModuleError::Message(format!(
            "copy: controlled URI '{raw_src}' requires an active AssetStore"
        ))
    })?;

    if let Some(rel) = raw_src
        .strip_prefix("downloads://")
        .or_else(|| raw_src.strip_prefix("./downloads/"))
        .or_else(|| raw_src.strip_prefix("downloads/"))
    {
        let resolved = store
            .resolve_download_path(rel)
            .map_err(|e| TaskModuleError::Message(e.to_string()))?;
        return Ok(CopyPayload::LocalFile(resolved));
    }

    if let Some(cert_spec) = raw_src.strip_prefix("cert://") {
        return resolve_cert_spec_payload(
            store.as_ref(),
            task_ctx.cluster_id.as_deref(),
            cert_spec,
            raw_src,
            mode,
        )
        .await;
    }

    if let Some(pki_spec) = super::fetch::parse_diskless_pki_path(raw_src, host_vars)? {
        return resolve_cert_spec_payload(
            store.as_ref(),
            task_ctx.cluster_id.as_deref(),
            &pki_spec,
            raw_src,
            mode,
        )
        .await;
    }

    if let Some(secret_key) = raw_src.strip_prefix("secret://") {
        let cid = task_ctx.cluster_id.as_deref().ok_or_else(|| {
            TaskModuleError::Message("copy: secret:// requires cluster_id context".to_owned())
        })?;
        let bytes = store
            .decrypt_cluster_secret(cid, secret_key.trim())
            .await
            .map_err(|e| TaskModuleError::Message(format!("copy secret:// failed: {e}")))?
            .ok_or_else(|| {
                TaskModuleError::Message(format!(
                    "copy: secret '{secret_key}' not found for cluster '{cid}'"
                ))
            })?;
        return Ok(CopyPayload::Bytes(bytes));
    }

    if let Some(manifest_name) = raw_src.strip_prefix("manifest://") {
        let cid = task_ctx.cluster_id.as_deref().ok_or_else(|| {
            TaskModuleError::Message("copy: manifest:// requires cluster_id context".to_owned())
        })?;
        let manifest = store
            .get_cluster_manifest(cid, manifest_name.trim())
            .await
            .map_err(|e| TaskModuleError::Message(format!("copy manifest:// failed: {e}")))?
            .ok_or_else(|| {
                TaskModuleError::Message(format!(
                    "copy: manifest '{manifest_name}' not found for cluster '{cid}'"
                ))
            })?;
        if manifest.is_template {
            return Err(TaskModuleError::Message(format!(
                "copy: manifest '{manifest_name}' is a template (is_template=true); use template module"
            )));
        }
        return Ok(CopyPayload::Bytes(manifest.content.into_bytes()));
    }

    Err(TaskModuleError::Message(format!(
        "copy: host filesystem path '{raw_src}' is forbidden in diskless mode; use downloads://, cert://, secret://, or manifest://"
    )))
}

fn is_controlled_copy_uri(src: &str) -> bool {
    src.starts_with("downloads://")
        || src.starts_with("cert://")
        || src.starts_with("secret://")
        || src.starts_with("manifest://")
}

pub(crate) async fn execute_copy(
    task: &Task,
    connector: &Connector,
    host_vars: &Value,
    context: &gtmpl::Value,
    task_ctx: &TaskExecutionContext,
) -> Result<Option<TaskResult>, TaskModuleError> {
    let Some(ref copy_config) = task.copy else {
        return Ok(None);
    };
    let rendered = render_value(copy_config, context)?;
    let dest = rendered
        .get("dest")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| TaskModuleError::Message("copy: missing dest".to_string()))?;
    let mut mode = parse_file_mode(rendered.get("mode"), 0o644)?;
    let content_opt = rendered.get("content").and_then(Value::as_str);
    let raw_src_opt = rendered
        .get("src")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if content_opt.is_some() && raw_src_opt.is_some() {
        return Err(TaskModuleError::Message(
            "copy: cannot specify both content and src".to_string(),
        ));
    }

    let payload = if let Some(content) = content_opt {
        CopyPayload::Bytes(content.as_bytes().to_vec())
    } else if let Some(raw_src) = raw_src_opt {
        if task_ctx.asset_store.is_some() || is_controlled_copy_uri(raw_src) {
            resolve_controlled_copy_src(raw_src, host_vars, task_ctx, &mut mode).await?
        } else {
            CopyPayload::LocalFile(crate::utils::expand_tilde_path(raw_src))
        }
    } else {
        return Err(TaskModuleError::Message(
            "copy: must specify either content or src".to_string(),
        ));
    };

    let local_sha = match &payload {
        CopyPayload::Bytes(bytes) => {
            let mut hasher = sha2::Sha256::new();
            hasher.update(bytes);
            format!("{:x}", hasher.finalize())
        }
        CopyPayload::LocalFile(path) => sha256_local_file_streaming(path).await?,
    };

    match check_remote_sha_and_mode(connector, dest, &local_sha, mode).await? {
        RemoteCheckOutcome::Identical => {
            return Ok(Some(TaskResult {
                stdout: format!("file already exists and is identical: {dest}"),
                stderr: String::new(),
                exit_code: 0,
                changed: false,
                failed: false,
            }));
        }
        RemoteCheckOutcome::ModeMismatch => {
            chmod_remote(connector, dest, mode)
                .await
                .map_err(TaskModuleError::from_connector)?;
            return Ok(Some(TaskResult {
                stdout: format!("updated file permissions on {dest}"),
                stderr: String::new(),
                exit_code: 0,
                changed: true,
                failed: false,
            }));
        }
        RemoteCheckOutcome::ContentDiffersOrMissing => {}
    }

    if let Some(parent) = Path::new(dest).parent() {
        mkdir_p(connector, &parent.to_string_lossy())
            .await
            .map_err(TaskModuleError::from_connector)?;
    }
    match &payload {
        CopyPayload::Bytes(bytes) => {
            atomic_put_bytes(connector, bytes, dest, mode)
                .await
                .map_err(TaskModuleError::from_connector)?;
        }
        CopyPayload::LocalFile(path) => {
            atomic_put_local_path(connector, path, dest, mode)
                .await
                .map_err(TaskModuleError::from_connector)?;
        }
    }
    Ok(Some(TaskResult {
        stdout: format!("copied successfully to {dest}"),
        stderr: String::new(),
        exit_code: 0,
        changed: true,
        failed: false,
    }))
}
