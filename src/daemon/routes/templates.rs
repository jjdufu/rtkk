//! Live cluster `.gtmpl`, `specs/images.yaml`, and custom `cluster_manifests` rendering preview
//! (`POST /api/v1/clusters/{cid}/templates/render`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::AssetStore as _;
use crate::inventory::load_inventory_from_cluster_store;
use crate::template::{TemplateRegistry, json_to_gtmpl};
use axum::Json;
use axum::extract::{Path as AxumPath, State};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

const PREVIEW_TEMPLATES: &[(&str, &str, &str)] = &[
    (
        "kubeadm-config.yaml",
        "templates/kubeadm-config.yaml.gtmpl",
        "yaml",
    ),
    ("kube-vip.yaml", "templates/kube-vip.yaml.gtmpl", "yaml"),
    (
        "containerd-config.toml",
        "templates/containerd-config.toml.gtmpl",
        "toml",
    ),
    ("etcd.service", "templates/etcd.service.gtmpl", "systemd"),
    (
        "cilium-values.yaml",
        "templates/cilium-values.yaml.gtmpl",
        "yaml",
    ),
    (
        "nodelocaldns.yaml",
        "templates/nodelocaldns.yaml.gtmpl",
        "yaml",
    ),
    (
        "local-volume.yaml",
        "templates/local-volume.yaml.gtmpl",
        "yaml",
    ),
    (
        "metrics-server.yaml",
        "templates/metrics-server.yaml.gtmpl",
        "yaml",
    ),
    ("images.yaml", "specs/images.yaml", "yaml"),
];

/// Request body for `POST /api/v1/clusters/{cid}/templates/render`.
#[derive(Debug, Default, Deserialize)]
pub struct RenderTemplatesRequest {
    /// Target hostname from cluster inventory (empty selects first control-plane or first host).
    #[serde(default)]
    pub host: String,
    /// Subset of template names or `["all"]` (empty or `"all"` renders all built-ins + enabled manifests).
    #[serde(default)]
    pub templates: Vec<String>,
}

/// Single rendered configuration preview file with syntax validation status and `SHA-256` digest.
#[derive(Debug, Serialize)]
pub struct RenderedTemplateFile {
    /// Logical output filename (e.g. `"containerd-config.toml"`).
    pub name: String,
    /// Source asset path (`templates/*.gtmpl`, `specs/images.yaml`, or `manifest://<name>`).
    pub source_template: String,
    /// Format kind (`"yaml"`, `"toml"`, or `"systemd"`).
    pub format: String,
    /// Rendered plain-text configuration content.
    pub content: String,
    /// Lowercase hex `SHA-256` digest of rendered content.
    pub sha256: String,
    /// Whether post-render syntax validation passed.
    pub syntax_valid: bool,
    /// Optional syntax validation diagnostic.
    pub validation_error: Option<String>,
}

/// Response returned by `POST /api/v1/clusters/{cid}/templates/render`.
#[derive(Debug, Serialize)]
pub struct RenderTemplatesResponse {
    /// Owning cluster ID.
    pub cluster_id: String,
    /// Resolved target hostname used as template variable context.
    pub host: String,
    /// Rendered files in deterministic order.
    pub files: Vec<RenderedTemplateFile>,
}

fn sha256_hex_str(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{byte:02x}"));
    }
    out
}

fn validate_multi_doc_yaml(rendered: &str) -> Result<(), String> {
    let mut current = String::new();
    let mut doc_count = 0usize;
    for line in rendered.lines() {
        if line.trim_end() == "---" {
            if !current.trim().is_empty() {
                let v: Value =
                    serde_yml::from_str(&current).map_err(|e| format!("YAML syntax error: {e}"))?;
                if !v.is_null() {
                    doc_count = doc_count.saturating_add(1);
                }
            }
            current.clear();
        } else {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.trim().is_empty() {
        let v: Value =
            serde_yml::from_str(&current).map_err(|e| format!("YAML syntax error: {e}"))?;
        if !v.is_null() {
            doc_count = doc_count.saturating_add(1);
        }
    }
    if doc_count == 0 {
        return Err("Rendered YAML contained zero non-empty documents".to_owned());
    }
    Ok(())
}

fn validate_rendered_syntax(format_kind: &str, content: &str) -> Result<(), String> {
    if content.contains("{{") || content.contains("<no value>") {
        return Err("Unresolved template token detected in rendered output".to_owned());
    }
    match format_kind {
        "yaml" => validate_multi_doc_yaml(content),
        "toml" => {
            if !content.lines().any(|l| l.contains('=')) {
                return Err("Rendered TOML contains no key-value assignments".to_owned());
            }
            Ok(())
        }
        "systemd" => {
            if !content.contains("[Unit]") || !content.contains("[Service]") {
                return Err("Rendered systemd unit missing [Unit] or [Service] section".to_owned());
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn should_include(req: &RenderTemplatesRequest, logical: &str, source: &str) -> bool {
    if req.templates.is_empty() || req.templates.iter().any(|t| t == "all") {
        return true;
    }
    req.templates
        .iter()
        .any(|t| t == logical || t == source || source.ends_with(t.as_str()))
}

async fn build_builtin_registry(
    snapshot: &crate::db::SnapshotAssetStore,
) -> Result<TemplateRegistry, ApiError> {
    let builtin_templates = snapshot
        .list_builtin_templates()
        .await
        .map_err(|e| ApiError::internal(format!("failed to load built-in templates: {e}")))?;
    let registry = TemplateRegistry::new();
    for asset in &builtin_templates {
        let short = asset
            .asset_path
            .strip_prefix("templates/")
            .unwrap_or(&asset.asset_path);
        registry
            .register(short, &asset.content)
            .map_err(ApiError::internal)?;
        registry
            .register(&asset.asset_path, &asset.content)
            .map_err(ApiError::internal)?;
    }
    Ok(registry)
}

/// Renders built-in `.gtmpl` templates, `specs/images.yaml`, and enabled `cluster_manifests`
/// for a selected cluster host (`POST /api/v1/clusters/{cid}/templates/render`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `422`, or `500`) if the cluster/host is missing or rendering fails.
pub async fn render_templates(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<RenderTemplatesRequest>,
) -> Result<Json<RenderTemplatesResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let loaded = load_inventory_from_cluster_store(state.store(), &cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    crate::inventory::validate_required_versions_in_flat(&loaded.flat)
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let selected_host = if req.host.trim().is_empty() {
        loaded
            .flat
            .groups
            .get("kube_control_plane")
            .and_then(|v| v.first())
            .or_else(|| loaded.flat.groups.get("all").and_then(|v| v.first()))
            .cloned()
            .ok_or_else(|| ApiError::invalid_argument("Cluster inventory contains zero hosts"))?
    } else {
        req.host.trim().to_owned()
    };

    let host_vars_map = loaded.flat.host_vars.get(&selected_host).ok_or_else(|| {
        ApiError::invalid_argument(format!("Host '{selected_host}' not found in cluster"))
    })?;
    let host_vars_val =
        serde_json::to_value(host_vars_map).map_err(|e| ApiError::internal(e.to_string()))?;
    let gtmpl_ctx = json_to_gtmpl(&host_vars_val);
    let snapshot = state
        .store()
        .snapshot_effective_assets()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let registry = build_builtin_registry(&snapshot).await?;

    let mut files = Vec::new();
    for &(logical_name, asset_path, fmt_kind) in PREVIEW_TEMPLATES {
        if !should_include(&req, logical_name, asset_path) {
            continue;
        }
        let asset = snapshot
            .get_builtin_asset(asset_path)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found(format!("Missing built-in asset '{asset_path}'")))?;
        let rendered = registry
            .render(&asset.content, &gtmpl_ctx)
            .map_err(ApiError::template_render)?;
        let (syntax_valid, validation_error) = match validate_rendered_syntax(fmt_kind, &rendered) {
            Ok(()) => (true, None),
            Err(err) => (false, Some(err)),
        };
        files.push(RenderedTemplateFile {
            name: logical_name.to_owned(),
            source_template: asset_path.to_owned(),
            format: fmt_kind.to_owned(),
            sha256: sha256_hex_str(&rendered),
            content: rendered,
            syntax_valid,
            validation_error,
        });
    }

    let manifests = state
        .store()
        .list_manifests(&cid, true)
        .await
        .map_err(|e| ApiError::internal(format!("failed to load cluster manifests: {e}")))?;
    for manifest in manifests {
        let source = format!("manifest://{}", manifest.name);
        if !should_include(&req, &manifest.name, &source) {
            continue;
        }
        let rendered = if manifest.is_template {
            registry
                .render(&manifest.content, &gtmpl_ctx)
                .map_err(ApiError::template_render)?
        } else {
            manifest.content
        };
        let (syntax_valid, validation_error) = match validate_rendered_syntax("yaml", &rendered) {
            Ok(()) => (true, None),
            Err(err) => (false, Some(err)),
        };
        files.push(RenderedTemplateFile {
            name: manifest.name,
            source_template: source,
            format: "yaml".to_owned(),
            sha256: sha256_hex_str(&rendered),
            content: rendered,
            syntax_valid,
            validation_error,
        });
    }

    Ok(Json(RenderTemplatesResponse {
        cluster_id: cid,
        host: selected_host,
        files,
    }))
}
