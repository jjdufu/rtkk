//! In-process native `OCI` image `pull_images` and `push_images` playbook task modules.

use super::{Task, TaskExecutionContext, TaskModuleError, TaskResult, render_value};
use crate::registry::{
    ImageSyncConfig, RegistryConfig, execute_pull_images_in_memory, execute_push_images_in_memory,
};
use serde_json::Value;

fn parse_string_list(val: Option<&Value>) -> Vec<String> {
    match val {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => s
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

async fn resolve_images_yaml_source(
    rendered: &Value,
    host_vars: &Value,
    task_ctx: &TaskExecutionContext,
) -> Result<String, TaskModuleError> {
    if let Some(ref store) = task_ctx.asset_store {
        let asset = store
            .get_builtin_asset("specs/images.yaml")
            .await
            .map_err(|e| {
                TaskModuleError::Message(format!("failed to load specs/images.yaml: {e}"))
            })?
            .ok_or_else(|| {
                TaskModuleError::Message("builtin asset 'specs/images.yaml' not found".to_owned())
            })?;
        return Ok(asset.content);
    }

    let images_file = rendered
        .get("images_file")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            host_vars
                .get("images_file")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or("configs/images.yaml");
    tokio::fs::read_to_string(images_file).await.map_err(|e| {
        TaskModuleError::Message(format!("failed to read images_file '{images_file}': {e}"))
    })
}

async fn build_registry_and_sync(
    rendered: &Value,
    host_vars: &Value,
    task_ctx: &TaskExecutionContext,
) -> Result<(RegistryConfig, ImageSyncConfig), TaskModuleError> {
    let reg_val = host_vars
        .get("registry")
        .cloned()
        .ok_or_else(|| TaskModuleError::Message("missing 'registry' in host_vars".to_owned()))?;
    let mut registry: RegistryConfig = serde_json::from_value(reg_val)
        .map_err(|e| TaskModuleError::Message(format!("invalid registry config: {e}")))?;

    if registry.ca_cert_pem.is_none()
        && let (Some(store), Some(cid)) = (&task_ctx.asset_store, task_ctx.cluster_id.as_deref())
        && let Ok(Some(bytes)) = store.decrypt_cluster_secret(cid, "registry_ca_crt").await
        && let Ok(pem) = String::from_utf8(bytes)
        && !pem.trim().is_empty()
    {
        registry.ca_cert_pem = Some(pem);
    }

    let mut sync: ImageSyncConfig = host_vars
        .get("image_sync")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| TaskModuleError::Message(format!("invalid image_sync config: {e}")))?
        .unwrap_or_default();

    if let Some(dir) = rendered
        .get("output_dir")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        dir.clone_into(&mut sync.output_dir);
    } else if let Some(dir) = host_vars
        .get("artifact_paths")
        .and_then(|ap| ap.get("images_dir"))
        .and_then(|v| v.get("path"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        dir.clone_into(&mut sync.output_dir);
    } else if let Some(ref store) = task_ctx.asset_store {
        let arch = host_vars
            .get("download_arch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("amd64");
        let valid_arch = crate::db::artifact_paths::validate_arch(arch)
            .map_err(|e| TaskModuleError::Message(e.to_string()))?;
        let rel = format!("v2/{valid_arch}/images");
        let resolved = store
            .resolve_download_path(&rel)
            .map_err(|e| TaskModuleError::Message(e.to_string()))?;
        sync.output_dir = resolved.to_string_lossy().into_owned();
    }

    if let Some(platform) = rendered
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        platform.clone_into(&mut sync.platform);
    }
    if let Some(insecure) = rendered.get("insecure").and_then(Value::as_bool) {
        sync.insecure = insecure;
    }

    Ok((registry, sync))
}

pub(crate) async fn execute_pull_images_task(
    task: &Task,
    host_vars: &Value,
    context: &gtmpl::Value,
    task_ctx: &TaskExecutionContext,
) -> Result<Option<TaskResult>, TaskModuleError> {
    let Some(ref cfg) = task.pull_images else {
        return Ok(None);
    };
    let rendered = render_value(cfg, context)?;
    let images_yaml = resolve_images_yaml_source(&rendered, host_vars, task_ctx).await?;
    let (registry, sync) = build_registry_and_sync(&rendered, host_vars, task_ctx).await?;
    let force = rendered
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let image_names = parse_string_list(rendered.get("image_names"));

    let pulled = execute_pull_images_in_memory(
        host_vars,
        &images_yaml,
        &registry,
        &sync,
        &image_names,
        force,
    )
    .await
    .map_err(TaskModuleError::Message)?;

    Ok(Some(TaskResult {
        stdout: format!(
            "pulled {} image archive(s) into {}",
            pulled.len(),
            sync.output_dir
        ),
        stderr: String::new(),
        exit_code: 0,
        changed: !pulled.is_empty(),
        failed: false,
    }))
}

pub(crate) async fn execute_push_images_task(
    task: &Task,
    host_vars: &Value,
    context: &gtmpl::Value,
    task_ctx: &TaskExecutionContext,
) -> Result<Option<TaskResult>, TaskModuleError> {
    let Some(ref cfg) = task.push_images else {
        return Ok(None);
    };
    let rendered = render_value(cfg, context)?;
    let images_yaml = resolve_images_yaml_source(&rendered, host_vars, task_ctx).await?;
    let (registry, sync) = build_registry_and_sync(&rendered, host_vars, task_ctx).await?;
    let retag = rendered
        .get("retag")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let image_names = parse_string_list(rendered.get("image_names"));

    let pushed = execute_push_images_in_memory(
        host_vars,
        &images_yaml,
        &registry,
        &sync,
        &image_names,
        retag,
    )
    .await
    .map_err(TaskModuleError::Message)?;

    Ok(Some(TaskResult {
        stdout: format!("pushed {pushed} image archive(s) to {}", registry.url),
        stderr: String::new(),
        exit_code: 0,
        changed: pushed > 0,
        failed: false,
    }))
}
