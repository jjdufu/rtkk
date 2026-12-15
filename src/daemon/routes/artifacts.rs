//! Global shared offline artifact cache (`status`, `download`, streaming `upload`) and
//! cluster-scoped OCI registry sync (`ping`, `pull`, `push`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::jobs::{
    ArtifactsLockSnapshot, JobConcurrencyClass, JobLockPlan, SpawnScopedJobSpec,
};
use crate::daemon::mask::restore_masked_secrets;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::assets::BUILTIN_ASSETS;
use crate::db::models::JobScope;
use crate::db::{AssetStore as _, SqliteStore};
use crate::inventory::{
    InMemoryClusterSecrets, load_inventory_from_cluster_store, load_inventory_from_yaml_str,
};
use crate::playbook::{ExecutionEngine, compile_playbook_from_store};
use crate::registry::{
    RegistryConfig, RegistryPingReport, execute_pull_images_in_memory,
    execute_push_images_in_memory, extract_vars_and_sync, inspect_local_image_tar,
    load_rendered_image_specs_from_str, ping_registry_endpoint, registry_from_doc,
};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use futures_util::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;
use tokio::io::AsyncWriteExt as _;

/// Aggregated offline readiness counters for `GET /api/v1/artifacts/status`.
#[derive(Debug, Default, Serialize)]
pub struct ArtifactsSummary {
    /// Ready binary count in `<data_dir>/downloads/bin`.
    pub binaries_ready: usize,
    /// Total expected binary count.
    pub binaries_total: usize,
    /// Ready archive count in `<data_dir>/downloads/tar` (excluding optional debs).
    pub archives_ready: usize,
    /// Total expected core archive count.
    pub archives_total: usize,
    /// Whether `downloads/tar/debian13-deps.tar.gz` is present.
    pub debs_bundle_ready: bool,
    /// Ready verified `.tar` count in `<data_dir>/downloads/images`.
    pub images_ready: usize,
    /// Expected image count rendered from `specs/images.yaml`.
    pub images_total: usize,
    /// Total byte size across all ready artifacts.
    pub total_bytes: u64,
}

/// Single binary or archive checklist item.
#[derive(Debug, Serialize)]
pub struct FileArtifactItem {
    /// Logical component name.
    pub name: String,
    /// Configured version.
    pub version: String,
    /// Relative path under `<data_dir>/`.
    pub rel_path: String,
    /// Whether the file exists on disk.
    pub exists: bool,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Last modification UTC timestamp in milliseconds.
    pub modified_ms: Option<u64>,
    /// Whether this item is optional (e.g. offline `.deb` bundle).
    pub optional: bool,
}

/// Single container image `.tar` checklist item.
#[derive(Debug, Serialize)]
pub struct ImageArtifactItem {
    /// Logical image stem (`<name>.tar`).
    pub name: String,
    /// Upstream source image reference.
    pub source: String,
    /// Target private registry reference.
    pub target: String,
    /// Relative `.tar` path under `<data_dir>/`.
    pub rel_path: String,
    /// Whether the `.tar` file exists on disk.
    pub exists: bool,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Whether `manifest.json` `RepoTags` matches `target`.
    pub repo_tags_matched: bool,
    /// Whether `rtkk-media.json` is intact and matches `source`.
    pub has_media_manifest: bool,
}

/// Response returned by `GET /api/v1/artifacts/status`.
#[derive(Debug, Serialize)]
pub struct ArtifactsStatusResponse {
    /// Current `GlobalArtifactsRwLock` snapshot.
    pub lock: ArtifactsLockSnapshot,
    /// High-level readiness counters.
    pub summary: ArtifactsSummary,
    /// Expected binaries under `downloads/bin`.
    pub binaries: Vec<FileArtifactItem>,
    /// Expected archives under `downloads/tar`.
    pub archives: Vec<FileArtifactItem>,
    /// Expected container image tarballs under `downloads/images`.
    pub images: Vec<ImageArtifactItem>,
}

/// Optional query parameters for `GET /api/v1/artifacts/status`.
#[derive(Debug, Default, Deserialize)]
pub struct ArtifactsStatusQuery {
    /// Optional cluster ID whose `vars` govern version & `images.yaml` rendering.
    pub cluster_id: Option<String>,
}

/// Async job launch response shared by download/pull/push/operations endpoints.
#[derive(Debug, Serialize)]
pub struct SpawnedJobResponse {
    /// Spawned job identifier.
    pub job_id: String,
    /// Initial job status (`"running"`).
    pub status: &'static str,
}

/// Request body for `POST /api/v1/artifacts/download`.
#[derive(Debug, Default, Deserialize)]
pub struct ArtifactDownloadRequest {
    /// Optional cluster ID whose version & registry variables drive `download.yaml`.
    pub cluster_id: Option<String>,
    /// Optional tag scopes (`"binaries"`, `"archives"`, `"charts"`, `"debs"`, `"images"`).
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Overwrite existing artifacts when `true`.
    #[serde(default)]
    pub force: bool,
}

/// Query parameters for streaming artifact upload (`POST /api/v1/artifacts/upload`).
#[derive(Debug, Deserialize)]
pub struct ArtifactUploadQuery {
    /// Target subdirectory (`"bin"`, `"tar"`, or `"images"`).
    pub category: String,
    /// Safe target filename (no path separators or `..`).
    pub filename: String,
    /// Optional expected lowercase hex `SHA-256` digest verified before atomic rename.
    pub sha256: Option<String>,
}

/// Response returned by `POST /api/v1/artifacts/upload`.
#[derive(Debug, Serialize)]
pub struct ArtifactUploadResponse {
    /// Always `true` when atomically committed into `<data_dir>/downloads/{category}/{filename}`.
    pub uploaded: bool,
    /// Target category (`bin`, `tar`, or `images`).
    pub category: String,
    /// Target filename.
    pub filename: String,
    /// Relative path inside `<data_dir>/`.
    pub rel_path: String,
    /// Total streamed bytes written.
    pub size_bytes: u64,
    /// Computed lowercase hex `SHA-256` digest.
    pub sha256: String,
}

/// Request body for `POST /api/v1/clusters/{cid}/registry/ping`.
#[derive(Debug, Default, Deserialize)]
pub struct RegistryPingRequest {
    /// Optional candidate registry object overriding cluster `vars.registry`.
    pub registry_override: Option<Value>,
}

/// Request body for `POST /api/v1/clusters/{cid}/registry/pull`.
#[derive(Debug, Default, Deserialize)]
pub struct RegistryPullRequest {
    /// Optional subset of `ImageSpec.name` entries (empty pulls all).
    #[serde(default)]
    pub image_names: Vec<String>,
    /// Force re-pulling even when local `.tar` matches.
    #[serde(default)]
    pub force: bool,
    /// Skip TLS verification on upstream source registries.
    #[serde(default)]
    pub insecure: bool,
}

/// Request body for `POST /api/v1/clusters/{cid}/registry/push`.
#[derive(Debug, Default, Deserialize)]
pub struct RegistryPushRequest {
    /// Optional subset of `ImageSpec.name` entries (empty pushes all).
    #[serde(default)]
    pub image_names: Vec<String>,
    /// Allow remapping single-entry offline `.tar` archives to current `images.yaml` targets.
    #[serde(default)]
    pub retag: bool,
}

fn inspect_file(path: &Path) -> (bool, u64, Option<u64>) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (false, 0, None);
    };
    if !meta.is_file() {
        return (false, 0, None);
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_millis()).ok());
    (true, meta.len(), mtime)
}

pub(crate) const CORE_BINARY_SPECS: &[(&str, &str)] = &[
    ("kubeadm", "kube_version"),
    ("kubelet", "kube_version"),
    ("kubectl", "kube_version"),
    ("runc", "runc_version"),
    ("helm", "helm_version"),
];

pub(crate) const CORE_ARCHIVE_SPECS: &[(&str, &str)] = &[
    ("containerd.tar.gz", "containerd_version"),
    ("etcd.tar.gz", "etcd_version"),
    ("cni-plugins.tgz", "cni_version"),
    ("helm.tar.gz", "helm_version"),
    ("cilium-chart.tgz", "cilium_version"),
];

pub(crate) const OPTIONAL_DEBS_ARCHIVE: &str = "debian13-deps.tar.gz";

fn skeleton_default_vars() -> &'static Value {
    static DEFAULTS: OnceLock<Value> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        BUILTIN_ASSETS
            .iter()
            .find(|seed| seed.asset_path == "skeletons/inventory.yaml")
            .and_then(|seed| serde_yml::from_str::<Value>(seed.content).ok())
            .and_then(|doc| doc.get("vars").cloned())
            .unwrap_or(Value::Null)
    })
}

fn var_str(vars: Option<&Value>, key: &str) -> String {
    vars.and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| skeleton_default_vars().get(key).and_then(Value::as_str))
        .unwrap_or("")
        .to_owned()
}

fn scan_binaries_and_archives(
    downloads_root: &Path,
    vars: Option<&Value>,
    summary: &mut ArtifactsSummary,
) -> (Vec<FileArtifactItem>, Vec<FileArtifactItem>) {
    summary.binaries_total = CORE_BINARY_SPECS.len();
    summary.archives_total = CORE_ARCHIVE_SPECS.len();

    let mut binaries = Vec::with_capacity(CORE_BINARY_SPECS.len());
    for (name, ver_key) in CORE_BINARY_SPECS {
        let sub = format!("bin/{name}");
        let (exists, size_bytes, modified_ms) = inspect_file(&downloads_root.join(&sub));
        if exists {
            summary.binaries_ready = summary.binaries_ready.saturating_add(1);
            summary.total_bytes = summary.total_bytes.saturating_add(size_bytes);
        }
        binaries.push(FileArtifactItem {
            name: (*name).to_owned(),
            version: var_str(vars, ver_key),
            rel_path: format!("downloads/{sub}"),
            exists,
            size_bytes,
            modified_ms,
            optional: false,
        });
    }

    let mut archives = Vec::with_capacity(CORE_ARCHIVE_SPECS.len().saturating_add(1));
    for (name, ver_key) in CORE_ARCHIVE_SPECS {
        let sub = format!("tar/{name}");
        let (exists, size_bytes, modified_ms) = inspect_file(&downloads_root.join(&sub));
        if exists {
            summary.total_bytes = summary.total_bytes.saturating_add(size_bytes);
            summary.archives_ready = summary.archives_ready.saturating_add(1);
        }
        archives.push(FileArtifactItem {
            name: (*name).to_owned(),
            version: var_str(vars, ver_key),
            rel_path: format!("downloads/{sub}"),
            exists,
            size_bytes,
            modified_ms,
            optional: false,
        });
    }
    let debs_sub = format!("tar/{OPTIONAL_DEBS_ARCHIVE}");
    let (debs_exists, debs_size, debs_mtime) = inspect_file(&downloads_root.join(&debs_sub));
    if debs_exists {
        summary.total_bytes = summary.total_bytes.saturating_add(debs_size);
        summary.debs_bundle_ready = true;
    }
    archives.push(FileArtifactItem {
        name: OPTIONAL_DEBS_ARCHIVE.to_owned(),
        version: "debian13".to_owned(),
        rel_path: format!("downloads/{debs_sub}"),
        exists: debs_exists,
        size_bytes: debs_size,
        modified_ms: debs_mtime,
        optional: true,
    });
    (binaries, archives)
}

pub(crate) async fn load_cluster_doc_and_ca(
    store: &SqliteStore,
    cid: &str,
) -> Result<(Value, Option<String>), ApiError> {
    let loaded = load_inventory_from_cluster_store(store, cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    let raw_secrets = store
        .decrypt_all_secrets(cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to decrypt cluster secrets: {e}")))?;
    let secrets = InMemoryClusterSecrets::from_raw_map(&raw_secrets);

    let first_host = loaded
        .flat
        .groups
        .get("kube_control_plane")
        .and_then(|g| g.first())
        .or_else(|| loaded.flat.groups.get("all").and_then(|g| g.first()));
    let mut vars_val = first_host
        .and_then(|h| loaded.flat.host_vars.get(h))
        .and_then(|hv| serde_json::to_value(hv).ok())
        .or_else(|| {
            loaded
                .flat
                .host_vars
                .get("localhost")
                .and_then(|hv| serde_json::to_value(hv).ok())
        })
        .unwrap_or(Value::Null);

    if !vars_val.is_object() {
        let rev_vars = store
            .get_latest_revision(cid)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_or_else(|| Value::Object(serde_json::Map::new()), |r| r.vars_json);
        vars_val = rev_vars;
        if let Some(reg_obj) = vars_val.get_mut("registry").and_then(Value::as_object_mut) {
            if let Some(ref pw) = secrets.registry_password {
                reg_obj.insert("password".to_owned(), Value::String(pw.clone()));
            }
            if let Some(ref ab) = secrets.registry_auth_basic {
                reg_obj.insert("auth_basic".to_owned(), Value::String(ab.clone()));
            }
            if let Some(ref ca) = secrets.registry_ca_crt {
                reg_obj.insert("ca_cert_pem".to_owned(), Value::String(ca.clone()));
            }
        }
    }

    let doc = serde_json::json!({ "vars": vars_val });
    Ok((doc, secrets.registry_ca_crt))
}

async fn load_reference_doc(
    store: &SqliteStore,
    cluster_id: Option<&str>,
) -> Result<Value, ApiError> {
    if let Some(cid) = cluster_id.filter(|s| !s.trim().is_empty()) {
        let _ = ensure_cluster_exists(store, cid).await?;
        let (doc, _) = load_cluster_doc_and_ca(store, cid).await?;
        return Ok(doc);
    }
    let clusters = store
        .list_clusters()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if let Some(first) = clusters.first()
        && let Ok((doc, _)) = load_cluster_doc_and_ca(store, &first.id).await
    {
        return Ok(doc);
    }
    let skeleton_str = store
        .get_builtin_asset_by_path("skeletons/inventory.yaml")
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_or_else(|| "vars: {}\nhosts: {}\n".to_owned(), |a| a.content);
    let doc: Value = serde_yml::from_str(&skeleton_str)
        .map_err(|e| ApiError::internal(format!("invalid built-in skeleton inventory: {e}")))?;
    Ok(doc)
}

/// Scans shared `<data_dir>/downloads/{bin,tar,images}` readiness (`GET /api/v1/artifacts/status`).
///
/// # Errors
///
/// Returns [`ApiError`] if rendering `specs/images.yaml` or scanning disk fails.
pub async fn get_artifacts_status(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Query(query): Query<ArtifactsStatusQuery>,
) -> Result<Json<ArtifactsStatusResponse>, ApiError> {
    let doc = load_reference_doc(state.store(), query.cluster_id.as_deref()).await?;
    let images_yaml = state
        .store()
        .get_builtin_asset_by_path("specs/images.yaml")
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Missing built-in specs/images.yaml"))?
        .content;
    let downloads_root = state.store().layout().downloads_dir();
    let lock = state.jobs().artifacts_lock_snapshot();

    let (summary, binaries, archives, images) = tokio::task::spawn_blocking(move || {
        let mut summary = ArtifactsSummary::default();
        let (binaries, archives) =
            scan_binaries_and_archives(&downloads_root, doc.get("vars"), &mut summary);

        let vars_ctx = doc.get("vars").unwrap_or(&doc);
        let specs = load_rendered_image_specs_from_str(vars_ctx, &images_yaml)
            .map_err(ApiError::template_render)?;
        summary.images_total = specs.len();
        let img_dir_str = downloads_root.join("images").to_string_lossy().into_owned();
        let mut images = Vec::with_capacity(specs.len());
        for spec in specs {
            let st = inspect_local_image_tar(&img_dir_str, &spec);
            if st.exists {
                summary.total_bytes = summary.total_bytes.saturating_add(st.size_bytes);
                if st.repo_tags_matched {
                    summary.images_ready = summary.images_ready.saturating_add(1);
                }
            }
            images.push(ImageArtifactItem {
                rel_path: format!("downloads/images/{}.tar", spec.name),
                name: spec.name,
                source: spec.source,
                target: spec.target,
                exists: st.exists,
                size_bytes: st.size_bytes,
                repo_tags_matched: st.repo_tags_matched,
                has_media_manifest: st.has_media_manifest,
            });
        }
        Ok::<_, ApiError>((summary, binaries, archives, images))
    })
    .await
    .map_err(|e| ApiError::internal(format!("Artifacts status join error: {e}")))??;

    Ok(Json(ArtifactsStatusResponse {
        lock,
        summary,
        binaries,
        archives,
        images,
    }))
}

/// Starts an async global `download` playbook prefetch job (`POST /api/v1/artifacts/download`).
///
/// Acquires `GlobalArtifactsRwLock::Write` so concurrent cluster deployments cannot observe partial files.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `409`) on invalid scope tags or lock contention.
pub async fn post_artifacts_download(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Json(req): Json<ArtifactDownloadRequest>,
) -> Result<Json<SpawnedJobResponse>, ApiError> {
    for scope in &req.scopes {
        if !crate::utils::is_safe_module_name(scope) {
            return Err(ApiError::invalid_argument(format!(
                "Invalid download scope tag: '{scope}'"
            )));
        }
    }
    if let Some(ref cid) = req.cluster_id {
        let _ = ensure_cluster_exists(state.store(), cid).await?;
    }

    let store = Arc::clone(state.store());
    let tags = req.scopes;
    let force = req.force;
    let cluster_id = req.cluster_id;
    let params_json = serde_json::json!({
        "scopes": tags,
        "force": force,
        "cluster_id": cluster_id,
    });

    let summary = state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Global,
                cluster_id: None,
                kind: "artifacts_download".to_owned(),
                title: "Prefetch offline binaries & archives".to_owned(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::GlobalArtifactsExclusive,
                params_json,
            },
            move |_cancel| async move {
                let overrides = if force {
                    vec![("force_download".to_owned(), "true".to_owned())]
                } else {
                    Vec::new()
                };
                let loaded = if let Some(ref cid) = cluster_id {
                    load_inventory_from_cluster_store(&store, cid, &overrides)
                        .await
                        .map_err(|e| e.to_string())?
                } else {
                    let skeleton = store
                        .get_builtin_asset_by_path("skeletons/inventory.yaml")
                        .await
                        .map_err(|e| e.to_string())?
                        .map_or_else(|| "vars: {}\nhosts: {}\n".to_owned(), |a| a.content);
                    let mut ld = load_inventory_from_yaml_str(&skeleton, &overrides, None)
                        .map_err(|e| e.to_string())?;
                    let dl_str = store
                        .layout()
                        .downloads_dir()
                        .to_string_lossy()
                        .into_owned();
                    for vars in ld.flat.host_vars.values_mut() {
                        vars.insert("downloads_dir".to_owned(), Value::String(dl_str.clone()));
                    }
                    ld
                };

                let asset_store: Arc<dyn crate::db::AssetStore> = store;
                let (compiled_pb, tmpl_reg) =
                    compile_playbook_from_store(asset_store.as_ref(), "playbooks/download.yaml")
                        .await?;
                let mut engine = ExecutionEngine::new(loaded.flat, loaded.target_configs, 8, None);
                engine.template_registry = tmpl_reg;
                engine.tag_filter = tags;
                engine.asset_store = Some(asset_store);
                engine.cluster_id = cluster_id;
                Arc::new(engine).run_playbook(&compiled_pb).await
            },
        )
        .await?;

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}

fn validate_upload_target(category: &str, filename: &str) -> Result<String, ApiError> {
    let cat = category.trim();
    if !matches!(cat, "bin" | "tar" | "images") {
        return Err(ApiError::invalid_argument(format!(
            "Unsupported upload category '{cat}' (expected bin, tar, or images)"
        )));
    }
    let name = filename.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(ApiError::invalid_argument(
            "Upload filename must be 1..=200 characters",
        ));
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.starts_with('.') {
        return Err(ApiError::invalid_argument(format!(
            "Unsafe upload filename '{name}'"
        )));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ApiError::invalid_argument(format!(
            "Upload filename contains unsupported characters: '{name}'"
        )));
    }
    Ok(format!("{cat}/{name}"))
}

fn format_sha256_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for b in bytes {
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{b:02x}"));
    }
    out
}

/// Streams an offline binary, archive, or OCI `.tar` directly to `<data_dir>/downloads/.upload-<rand>.part`,
/// verifies optional `?sha256=`, and atomically renames it into `<data_dir>/downloads/{category}/{filename}`
/// (`POST /api/v1/artifacts/upload`).
///
/// Acquires `GlobalArtifactsRwLock::Write` for the duration of the upload.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) on unsafe target path, `SHA-256` mismatch,
/// active artifact lock conflict, or I/O error.
pub async fn post_artifacts_upload(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Query(query): Query<ArtifactUploadQuery>,
    body: Body,
) -> Result<Json<ArtifactUploadResponse>, ApiError> {
    let rel_sub = validate_upload_target(&query.category, &query.filename)?;
    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write(&format!("upload:{rel_sub}"))?;

    let final_path = state
        .store()
        .resolve_download_path(&rel_sub)
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    if let Some(parent) = final_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| ApiError::internal(format!("failed to create upload dir: {e}")))?;
    }

    let part_name = format!(".upload-{:016x}.part", rand::random::<u64>());
    let part_path = state.store().layout().downloads_dir().join(&part_name);

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| ApiError::internal(format!("failed to create staging file: {e}")))?;

    let mut hasher = Sha256::new();
    let mut size_bytes = 0u64;
    let mut stream = body.into_data_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(ApiError::invalid_argument(format!(
                    "Error reading upload stream: {e}"
                )));
            }
        };
        hasher.update(&chunk);
        size_bytes = size_bytes.saturating_add(u64::try_from(chunk.len()).unwrap_or(0));
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(ApiError::internal(format!(
                "Failed writing upload staging file: {e}"
            )));
        }
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(ApiError::internal(format!("Failed flushing upload: {e}")));
    }
    drop(file);

    let actual_sha256 = format_sha256_digest(&hasher.finalize());
    if let Some(expected_raw) = query
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !actual_sha256.eq_ignore_ascii_case(expected_raw)
    {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(ApiError::invalid_argument(format!(
            "SHA-256 mismatch: expected {expected_raw}, got {actual_sha256}"
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = if query.category.trim() == "bin" {
            0o755
        } else {
            0o644
        };
        let _ = std::fs::set_permissions(&part_path, std::fs::Permissions::from_mode(mode));
    }

    if let Err(e) = tokio::fs::rename(&part_path, &final_path).await {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(ApiError::internal(format!(
            "Failed atomic rename into {}: {e}",
            final_path.display()
        )));
    }

    Ok(Json(ArtifactUploadResponse {
        uploaded: true,
        category: query.category.trim().to_owned(),
        filename: query.filename.trim().to_owned(),
        rel_path: format!("downloads/{rel_sub}"),
        size_bytes,
        sha256: actual_sha256,
    }))
}

/// Tests target cluster private registry `/v2/` connectivity and auth (`POST /api/v1/clusters/{cid}/registry/ping`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `500`) if the cluster or registry config is missing.
pub async fn post_registry_ping(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<RegistryPingRequest>,
) -> Result<Json<RegistryPingReport>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let (doc, ca_pem) = load_cluster_doc_and_ca(state.store(), &cid).await?;

    let reg_val = if let Some(override_reg) = req.registry_override {
        let mut wrapper = serde_json::json!({ "vars": { "registry": override_reg } });
        restore_masked_secrets(&mut wrapper, &doc);
        wrapper
            .get("vars")
            .and_then(|v| v.get("registry"))
            .cloned()
            .unwrap_or(Value::Null)
    } else {
        doc.get("vars")
            .and_then(|v| v.get("registry"))
            .cloned()
            .ok_or_else(|| ApiError::invalid_argument("Missing vars.registry in cluster config"))?
    };

    let mut reg_cfg: RegistryConfig = serde_json::from_value(reg_val)
        .map_err(|e| ApiError::invalid_argument(format!("Invalid registry config: {e}")))?;
    if reg_cfg.ca_cert_pem.is_none() {
        reg_cfg.ca_cert_pem = ca_pem;
    }

    let report = ping_registry_endpoint(&reg_cfg).await;
    Ok(Json(report))
}

/// Starts an async OCI image pull job for a cluster (`POST /api/v1/clusters/{cid}/registry/pull`).
///
/// Acquires `GlobalArtifactsRwLock::Write` because `.tar` archives are written to shared `<data_dir>/downloads/images`.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `409`) on invalid filter names or lock contention.
pub async fn post_registry_pull(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<RegistryPullRequest>,
) -> Result<Json<SpawnedJobResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    for n in &req.image_names {
        if !crate::utils::is_safe_module_name(n) {
            return Err(ApiError::invalid_argument(format!(
                "Invalid image name: '{n}'"
            )));
        }
    }
    let store = Arc::clone(state.store());
    let cid_clone = cid.clone();
    let names = req.image_names;
    let force = req.force;
    let insecure = req.insecure;

    let summary = state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid),
                kind: "registry_pull".to_owned(),
                title: "Pull OCI container images".to_owned(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::GlobalArtifactsExclusive,
                params_json: serde_json::json!({ "image_names": names, "force": force }),
            },
            move |_cancel| async move {
                let (doc, ca_pem) = load_cluster_doc_and_ca(&store, &cid_clone)
                    .await
                    .map_err(|e| format!("{e:?}"))?;
                let images_yaml = store
                    .get_builtin_asset_by_path("specs/images.yaml")
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "missing built-in specs/images.yaml".to_owned())?
                    .content;
                let mut reg_cfg = registry_from_doc(&doc)?;
                if reg_cfg.ca_cert_pem.is_none() {
                    reg_cfg.ca_cert_pem = ca_pem;
                }
                let (vars, mut sync_cfg) = extract_vars_and_sync(&doc)?;
                sync_cfg.output_dir = store
                    .layout()
                    .downloads_images_dir()
                    .to_string_lossy()
                    .into_owned();
                if insecure {
                    sync_cfg.insecure = true;
                }
                let _ = execute_pull_images_in_memory(
                    &vars,
                    &images_yaml,
                    &reg_cfg,
                    &sync_cfg,
                    &names,
                    force,
                )
                .await?;
                Ok(())
            },
        )
        .await?;

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}

/// Starts an async private registry batch push job (`POST /api/v1/clusters/{cid}/registry/push`).
///
/// Acquires `ClusterLock(cid)` + `GlobalArtifactsRwLock::Read`.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `409`) on invalid filter names or lock contention.
pub async fn post_registry_push(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<RegistryPushRequest>,
) -> Result<Json<SpawnedJobResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    for n in &req.image_names {
        if !crate::utils::is_safe_module_name(n) {
            return Err(ApiError::invalid_argument(format!(
                "Invalid image name: '{n}'"
            )));
        }
    }
    let store = Arc::clone(state.store());
    let cid_clone = cid.clone();
    let names = req.image_names;
    let retag = req.retag;

    let summary = state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid.clone()),
                kind: "registry_push".to_owned(),
                title: "Push OCI container images to private registry".to_owned(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::ClusterExclusiveAndArtifactsRead(cid),
                params_json: serde_json::json!({ "image_names": names, "retag": retag }),
            },
            move |_cancel| async move {
                let (doc, ca_pem) = load_cluster_doc_and_ca(&store, &cid_clone)
                    .await
                    .map_err(|e| format!("{e:?}"))?;
                let images_yaml = store
                    .get_builtin_asset_by_path("specs/images.yaml")
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "missing built-in specs/images.yaml".to_owned())?
                    .content;
                let mut reg_cfg = registry_from_doc(&doc)?;
                if reg_cfg.ca_cert_pem.is_none() {
                    reg_cfg.ca_cert_pem = ca_pem;
                }
                let (vars, mut sync_cfg) = extract_vars_and_sync(&doc)?;
                sync_cfg.output_dir = store
                    .layout()
                    .downloads_images_dir()
                    .to_string_lossy()
                    .into_owned();
                let _ = execute_push_images_in_memory(
                    &vars,
                    &images_yaml,
                    &reg_cfg,
                    &sync_cfg,
                    &names,
                    retag,
                )
                .await?;
                Ok(())
            },
        )
        .await?;

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}
