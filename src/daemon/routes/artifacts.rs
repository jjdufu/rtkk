//! Global shared offline artifact cache (`status`, `download`, streaming `upload`) and
//! cluster-scoped OCI registry sync (`ping`, `pull`, `push`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::jobs::{
    ArtifactsLockSnapshot, JobConcurrencyClass, JobLockPlan, SpawnScopedJobSpec,
};
use crate::daemon::mask::restore_masked_secrets;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::artifact_paths::{
    ARCHIVE_COMPONENTS, ArtifactPathMode, BINARY_COMPONENTS, DEBIAN_DEPS_FILENAME,
    resolve_archive_path, resolve_binary_path, resolve_debian_deps_path, resolve_images_dir,
    resolve_upload_v2_path, validate_arch,
};
use crate::db::models::JobScope;
use crate::db::{AssetStore as _, SqliteStore};
use crate::inventory::{
    InMemoryClusterSecrets, load_inventory_from_cluster_store,
    load_inventory_from_cluster_store_with_mode, missing_required_version_keys,
    validate_required_versions_in_flat,
};
use crate::playbook::{ExecutionEngine, compile_playbook_from_store};
use crate::registry::{
    RegistryConfig, RegistryPingReport, execute_pull_images_in_memory,
    execute_push_images_in_memory, extract_vars_and_sync, inspect_local_image_tar,
    load_rendered_image_specs_from_str, ping_registry_endpoint, registry_from_doc,
    validate_uploaded_image_tar,
};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use futures_util::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::path::Path;
use std::sync::Arc;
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
    /// `true` when resolved via legacy flat `downloads/{bin,tar}` fallback.
    pub legacy_path: bool,
}

/// Readiness flags flattened into [`ImageArtifactItem`] JSON serialization.
#[derive(Debug, Serialize)]
pub struct ImageArtifactFlags {
    /// Whether `manifest.json` `RepoTags` matches `target`.
    pub repo_tags_matched: bool,
    /// Whether `rtkk-media.json` is intact and matches `source`.
    pub has_media_manifest: bool,
    /// Whether this image satisfies cross-cluster shared cache readiness.
    pub cache_ready: bool,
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
    /// Flattened readiness and retag verification flags.
    #[serde(flatten)]
    pub flags: ImageArtifactFlags,
    /// `true` when resolved via legacy flat `downloads/images/<name>.tar` fallback.
    pub legacy_path: bool,
}

/// Response returned by `GET /api/v1/artifacts/status`.
#[derive(Debug, Serialize)]
pub struct ArtifactsStatusResponse {
    /// Active reference scope (`"empty"`, `"cluster"`, or `"cluster_unconfigured"`).
    pub scope: String,
    /// Optional target cluster ID.
    pub target_id: Option<String>,
    /// Optional target cluster name.
    pub target_name: Option<String>,
    /// Effective target CPU architecture (`"amd64"` or `"arm64"`).
    pub arch: String,
    /// Current `GlobalArtifactsRwLock` snapshot.
    pub lock: ArtifactsLockSnapshot,
    /// High-level readiness counters.
    pub summary: ArtifactsSummary,
    /// Expected binaries under `downloads/v2/<arch>/bin` (with legacy fallback).
    pub binaries: Vec<FileArtifactItem>,
    /// Expected archives under `downloads/v2/<arch>/tar` & `debs` (with legacy fallback).
    pub archives: Vec<FileArtifactItem>,
    /// Expected container image tarballs under `downloads/v2/<arch>/images` (with legacy fallback).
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
    /// Target cluster ID whose version & registry variables drive `download.yaml`.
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
    /// Target category (`"bin"`, `"tar"`, `"debs"`, or `"images"`).
    pub category: String,
    /// Target CPU architecture (`"amd64"` or `"arm64"`).
    #[serde(default)]
    pub arch: Option<String>,
    /// Logical component or image stem name.
    #[serde(default)]
    pub component: Option<String>,
    /// Component version segment for `bin`/`tar`.
    #[serde(default)]
    pub version: Option<String>,
    /// Image tag or `sha256-<hex>` segment for `images`.
    #[serde(default)]
    pub tag: Option<String>,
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

fn var_str(vars: Option<&Value>, key: &str) -> String {
    vars.and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_owned()
}

pub(crate) fn resolve_arch_from_vars(vars: Option<&Value>) -> String {
    vars.and_then(|v| v.get("download_arch"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| matches!(*s, "amd64" | "arm64"))
        .unwrap_or("amd64")
        .to_owned()
}

fn scan_core_binaries(
    downloads_root: &Path,
    arch: &str,
    vars: Option<&Value>,
    summary: &mut ArtifactsSummary,
) -> Vec<FileArtifactItem> {
    summary.binaries_total = BINARY_COMPONENTS.len();
    let mut binaries = Vec::with_capacity(BINARY_COMPONENTS.len());
    for &(component, ver_key, filename) in BINARY_COMPONENTS {
        let ver = var_str(vars, ver_key);
        let (rel_path, abs_path, legacy_path) = if !ver.is_empty()
            && let Ok(res) = resolve_binary_path(
                downloads_root,
                arch,
                component,
                &ver,
                ArtifactPathMode::Read,
            ) {
            (
                format!("downloads/{}", res.rel_path),
                res.abs_path,
                res.legacy,
            )
        } else {
            let sub = format!("bin/{filename}");
            let p = downloads_root.join(&sub);
            (format!("downloads/{sub}"), p, false)
        };
        let (exists, size_bytes, modified_ms) = inspect_file(&abs_path);
        if exists {
            summary.binaries_ready = summary.binaries_ready.saturating_add(1);
            summary.total_bytes = summary.total_bytes.saturating_add(size_bytes);
        }
        binaries.push(FileArtifactItem {
            name: filename.to_owned(),
            version: ver,
            rel_path,
            exists,
            size_bytes,
            modified_ms,
            optional: false,
            legacy_path: exists && legacy_path,
        });
    }
    binaries
}

pub(crate) fn scan_binaries_and_archives(
    downloads_root: &Path,
    vars: Option<&Value>,
    summary: &mut ArtifactsSummary,
) -> (Vec<FileArtifactItem>, Vec<FileArtifactItem>) {
    summary.archives_total = ARCHIVE_COMPONENTS.len();
    let arch = resolve_arch_from_vars(vars);
    let binaries = scan_core_binaries(downloads_root, &arch, vars, summary);

    let mut archives = Vec::with_capacity(ARCHIVE_COMPONENTS.len().saturating_add(1));
    for &(component, ver_key, filename) in ARCHIVE_COMPONENTS {
        let ver = var_str(vars, ver_key);
        let (rel_path, abs_path, legacy_path) = if !ver.is_empty()
            && let Ok(res) = resolve_archive_path(
                downloads_root,
                &arch,
                component,
                &ver,
                ArtifactPathMode::Read,
            ) {
            (
                format!("downloads/{}", res.rel_path),
                res.abs_path,
                res.legacy,
            )
        } else {
            let sub = format!("tar/{filename}");
            let p = downloads_root.join(&sub);
            (format!("downloads/{sub}"), p, false)
        };
        let (exists, size_bytes, modified_ms) = inspect_file(&abs_path);
        if exists {
            summary.total_bytes = summary.total_bytes.saturating_add(size_bytes);
            summary.archives_ready = summary.archives_ready.saturating_add(1);
        }
        archives.push(FileArtifactItem {
            name: filename.to_owned(),
            version: ver,
            rel_path,
            exists,
            size_bytes,
            modified_ms,
            optional: false,
            legacy_path: exists && legacy_path,
        });
    }

    let (debs_rel, debs_abs, debs_legacy) =
        if let Ok(res) = resolve_debian_deps_path(downloads_root, &arch, ArtifactPathMode::Read) {
            (
                format!("downloads/{}", res.rel_path),
                res.abs_path,
                res.legacy,
            )
        } else {
            let sub = format!("tar/{DEBIAN_DEPS_FILENAME}");
            (format!("downloads/{sub}"), downloads_root.join(&sub), false)
        };
    let (debs_exists, debs_size, debs_mtime) = inspect_file(&debs_abs);
    if debs_exists {
        summary.total_bytes = summary.total_bytes.saturating_add(debs_size);
        summary.debs_bundle_ready = true;
    }
    archives.push(FileArtifactItem {
        name: DEBIAN_DEPS_FILENAME.to_owned(),
        version: "debian13".to_owned(),
        rel_path: debs_rel,
        exists: debs_exists,
        size_bytes: debs_size,
        modified_ms: debs_mtime,
        optional: true,
        legacy_path: debs_exists && debs_legacy,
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

pub(crate) struct ReferenceContext {
    pub(crate) scope: String,
    pub(crate) target_id: Option<String>,
    pub(crate) target_name: Option<String>,
    pub(crate) arch: String,
    pub(crate) doc: Option<Value>,
}

fn ensure_placeholder_registry_url(doc: &mut Value, placeholder: &str) {
    let Some(vars_obj) = doc.get_mut("vars").and_then(Value::as_object_mut) else {
        return;
    };
    let needs_url = vars_obj
        .get("registry")
        .and_then(|r| r.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .is_none_or(str::is_empty);
    if needs_url {
        let reg_entry = vars_obj
            .entry("registry".to_owned())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(reg_obj) = reg_entry.as_object_mut() {
            reg_obj.insert("url".to_owned(), Value::String(placeholder.to_owned()));
        } else {
            *reg_entry = serde_json::json!({ "url": placeholder });
        }
    }
}

fn doc_has_all_required_versions(doc: &Value) -> bool {
    let Some(vars_obj) = doc.get("vars").and_then(Value::as_object) else {
        return false;
    };
    missing_required_version_keys(vars_obj).is_empty()
}

async fn resolve_default_arch(store: &SqliteStore) -> String {
    if let Ok(Some((sources, _))) = store.get_artifact_sources().await {
        let arch = sources.download_arch.trim();
        if matches!(arch, "amd64" | "arm64") {
            return arch.to_owned();
        }
    }
    "amd64".to_owned()
}

pub(crate) async fn load_reference_context(
    store: &SqliteStore,
    cluster_id: Option<&str>,
) -> Result<ReferenceContext, ApiError> {
    if let Some(cid) = cluster_id.map(str::trim).filter(|s| !s.is_empty()) {
        let cluster = ensure_cluster_exists(store, cid).await?;
        let (mut doc, _) = load_cluster_doc_and_ca(store, cid).await?;
        let arch = resolve_arch_from_vars(doc.get("vars"));
        if !doc_has_all_required_versions(&doc) {
            return Ok(ReferenceContext {
                scope: "cluster_unconfigured".to_owned(),
                target_id: Some(cluster.id),
                target_name: Some(cluster.name),
                arch,
                doc: None,
            });
        }
        ensure_placeholder_registry_url(&mut doc, "cluster.local/rtkk");
        return Ok(ReferenceContext {
            scope: "cluster".to_owned(),
            target_id: Some(cluster.id),
            target_name: Some(cluster.name),
            arch,
            doc: Some(doc),
        });
    }
    let clusters = store
        .list_clusters()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    for cluster in &clusters {
        if let Ok((mut doc, _)) = load_cluster_doc_and_ca(store, &cluster.id).await
            && doc_has_all_required_versions(&doc)
        {
            let arch = resolve_arch_from_vars(doc.get("vars"));
            ensure_placeholder_registry_url(&mut doc, "cluster.local/rtkk");
            return Ok(ReferenceContext {
                scope: "cluster".to_owned(),
                target_id: Some(cluster.id.clone()),
                target_name: Some(cluster.name.clone()),
                arch,
                doc: Some(doc),
            });
        }
    }
    Ok(ReferenceContext {
        scope: "empty".to_owned(),
        target_id: None,
        target_name: None,
        arch: resolve_default_arch(store).await,
        doc: None,
    })
}

pub(crate) fn scan_images_against_doc(
    downloads_root: &Path,
    doc: &Value,
    images_yaml: &str,
    summary: &mut ArtifactsSummary,
) -> Result<Vec<ImageArtifactItem>, ApiError> {
    let vars_ctx = doc.get("vars").unwrap_or(doc);
    let arch_inner = resolve_arch_from_vars(doc.get("vars"));
    let specs = load_rendered_image_specs_from_str(vars_ctx, images_yaml)
        .map_err(ApiError::template_render)?;
    summary.images_total = specs.len();
    let img_dir_path = resolve_images_dir(downloads_root, &arch_inner)
        .map_or_else(|_| downloads_root.join("images"), |r| r.abs_path);
    let img_dir_str = img_dir_path.to_string_lossy().into_owned();
    let mut images = Vec::with_capacity(specs.len());
    for spec in specs {
        let st = inspect_local_image_tar(&img_dir_str, &spec);
        let exists = st.exists();
        if exists {
            summary.total_bytes = summary.total_bytes.saturating_add(st.size_bytes);
            if st.cache_ready {
                summary.images_ready = summary.images_ready.saturating_add(1);
            }
        }
        let rel_path = st.path.strip_prefix(downloads_root).map_or_else(
            |_| format!("downloads/images/{}.tar", spec.name),
            |p| format!("downloads/{}", p.to_string_lossy()),
        );
        images.push(ImageArtifactItem {
            rel_path,
            name: spec.name,
            source: spec.source,
            target: spec.target,
            exists,
            size_bytes: st.size_bytes,
            flags: ImageArtifactFlags {
                repo_tags_matched: st.repo_tags_matched,
                has_media_manifest: st.has_media_manifest,
                cache_ready: st.cache_ready,
            },
            legacy_path: st.is_legacy(),
        });
    }
    Ok(images)
}

/// Scans shared `<data_dir>/downloads/` readiness (`GET /api/v1/artifacts/status`).
///
/// # Errors
///
/// Returns [`ApiError`] if rendering `specs/images.yaml` or scanning disk fails.
pub async fn get_artifacts_status(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Query(query): Query<ArtifactsStatusQuery>,
) -> Result<Json<ArtifactsStatusResponse>, ApiError> {
    let ref_ctx = load_reference_context(state.store(), query.cluster_id.as_deref()).await?;
    let lock = state.jobs().artifacts_lock_snapshot();
    let Some(doc) = ref_ctx.doc else {
        return Ok(Json(ArtifactsStatusResponse {
            scope: ref_ctx.scope,
            target_id: ref_ctx.target_id,
            target_name: ref_ctx.target_name,
            arch: ref_ctx.arch,
            lock,
            summary: ArtifactsSummary::default(),
            binaries: Vec::new(),
            archives: Vec::new(),
            images: Vec::new(),
        }));
    };
    let images_yaml = state
        .store()
        .get_effective_asset_by_path("specs/images.yaml")
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("Missing built-in specs/images.yaml"))?
        .content;
    let downloads_root = state.store().layout().downloads_dir();

    let (summary, binaries, archives, images) = tokio::task::spawn_blocking(move || {
        let mut summary = ArtifactsSummary::default();
        let (binaries, archives) =
            scan_binaries_and_archives(&downloads_root, doc.get("vars"), &mut summary);
        let images = scan_images_against_doc(&downloads_root, &doc, &images_yaml, &mut summary)?;
        Ok::<_, ApiError>((summary, binaries, archives, images))
    })
    .await
    .map_err(|e| ApiError::internal(format!("Artifacts status join error: {e}")))??;

    Ok(Json(ArtifactsStatusResponse {
        scope: ref_ctx.scope,
        target_id: ref_ctx.target_id,
        target_name: ref_ctx.target_name,
        arch: ref_ctx.arch,
        lock,
        summary,
        binaries,
        archives,
        images,
    }))
}

async fn prepare_download_job_snapshot(
    store: &Arc<SqliteStore>,
    cluster_id: &str,
) -> Result<(Arc<crate::db::SnapshotAssetStore>, Option<Value>), ApiError> {
    let snapshot = Arc::new(
        store
            .snapshot_effective_assets()
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?,
    );
    let global_sources_ts = store
        .get_artifact_sources()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map(|(_, ts)| ts);
    let mut audit = serde_json::json!({
        "artifact_sources_updated_at_ms": global_sources_ts,
        "asset_overrides": snapshot.active_overrides(),
    });
    if let Ok(eff) = crate::inventory::load_effective_cluster_vars(store, cluster_id).await
        && let Some(obj) = audit.as_object_mut()
    {
        obj.insert(
            "cluster_revision".to_owned(),
            serde_json::json!(eff.revision.revision),
        );
    }
    Ok((snapshot, Some(serde_json::json!({ "audit": audit }))))
}

async fn execute_artifacts_download_job(
    store: Arc<SqliteStore>,
    snapshot: Arc<crate::db::SnapshotAssetStore>,
    cluster_id: String,
    tags: Vec<String>,
    force: bool,
) -> Result<(), String> {
    let overrides = if force {
        vec![("force_download".to_owned(), "true".to_owned())]
    } else {
        Vec::new()
    };
    let loaded = load_inventory_from_cluster_store_with_mode(
        &store,
        &cluster_id,
        &overrides,
        ArtifactPathMode::Write,
    )
    .await
    .map_err(|e| e.to_string())?;

    let asset_store: Arc<dyn crate::db::AssetStore> = snapshot;
    let (compiled_pb, tmpl_reg) =
        compile_playbook_from_store(asset_store.as_ref(), "playbooks/download.yaml").await?;
    let mut engine = ExecutionEngine::new(loaded.flat, loaded.target_configs, 8, None);
    engine.template_registry = tmpl_reg;
    engine.tag_filter = tags;
    engine.asset_store = Some(asset_store);
    engine.cluster_id = Some(cluster_id);
    Arc::new(engine).run_playbook(&compiled_pb).await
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
    let Some(cluster_id) = req
        .cluster_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    else {
        return Err(ApiError::invalid_argument(
            "Artifact download requires cluster_id",
        ));
    };
    let _ = ensure_cluster_exists(state.store(), &cluster_id).await?;
    let precheck = load_inventory_from_cluster_store(state.store(), &cluster_id, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    validate_required_versions_in_flat(&precheck.flat)
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let store = Arc::clone(state.store());
    let store_for_prepare = Arc::clone(state.store());
    let tags = req.scopes;
    let force = req.force;
    let cluster_id_for_prepare = cluster_id.clone();
    let params_json = serde_json::json!({
        "scopes": tags,
        "force": force,
        "cluster_id": cluster_id,
    });

    let summary = state
        .jobs()
        .spawn_scoped_job_prepared(
            SpawnScopedJobSpec {
                scope: JobScope::Global,
                cluster_id: None,
                kind: "artifacts_download".to_owned(),
                title: "Prefetch offline binaries & archives".to_owned(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::GlobalArtifactsExclusive,
                params_json,
            },
            move || async move {
                prepare_download_job_snapshot(&store_for_prepare, &cluster_id_for_prepare).await
            },
            move |_cancel, snapshot| {
                execute_artifacts_download_job(store, snapshot, cluster_id, tags, force)
            },
        )
        .await?;

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}

fn format_sha256_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for b in bytes {
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{b:02x}"));
    }
    out
}

fn resolve_upload_target(
    downloads_root: &Path,
    query: &ArtifactUploadQuery,
) -> Result<(String, String), ApiError> {
    let cat = query.category.trim();
    let arch = query
        .arch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::invalid_argument("Upload requires 'arch' query parameter (amd64 or arm64)")
        })?;
    let resolved = resolve_upload_v2_path(
        downloads_root,
        cat,
        arch,
        query.component.as_deref(),
        query.version.as_deref(),
        query.tag.as_deref(),
    )
    .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    let display_name = resolved
        .abs_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_owned();
    Ok((resolved.rel_path, display_name))
}

/// Streams an offline binary, archive, `.deb` bundle, or OCI `.tar` directly to a staging file,
/// verifies optional `?sha256=` (and image tar integrity for `category=images`), and atomically
/// commits it into `<data_dir>/downloads/v2/...` (`POST /api/v1/artifacts/upload`).
///
/// Acquires `GlobalArtifactsRwLock::Write` for the duration of the upload.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) on unsafe target path, `SHA-256` mismatch,
/// invalid image tar archive, active artifact lock conflict, or I/O error.
pub async fn post_artifacts_upload(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Query(query): Query<ArtifactUploadQuery>,
    body: Body,
) -> Result<Json<ArtifactUploadResponse>, ApiError> {
    let downloads_root = state.store().layout().downloads_dir();
    let (rel_sub, display_filename) = resolve_upload_target(&downloads_root, &query)?;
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
    let part_path = downloads_root.join(&part_name);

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

    if query.category.trim() == "images" {
        let tar_to_check = part_path.clone();
        let tar_check_res =
            tokio::task::spawn_blocking(move || validate_uploaded_image_tar(&tar_to_check))
                .await
                .map_err(|e| ApiError::internal(format!("tar validation join error: {e}")))?;
        if let Err(err) = tar_check_res {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(ApiError::invalid_argument(err));
        }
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
        filename: display_filename,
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
    let precheck = load_inventory_from_cluster_store(state.store(), &cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    validate_required_versions_in_flat(&precheck.flat)
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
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
                    .get_effective_asset_by_path("specs/images.yaml")
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "missing built-in specs/images.yaml".to_owned())?
                    .content;
                let mut reg_cfg = registry_from_doc(&doc)?;
                if reg_cfg.ca_cert_pem.is_none() {
                    reg_cfg.ca_cert_pem = ca_pem;
                }
                let (vars, mut sync_cfg) = extract_vars_and_sync(&doc)?;
                let arch = validate_arch(&resolve_arch_from_vars(Some(&vars)))
                    .map_err(|e| e.to_string())?;
                sync_cfg.output_dir = resolve_images_dir(&store.layout().downloads_dir(), arch)
                    .map_err(|e| e.to_string())?
                    .abs_path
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
    let precheck = load_inventory_from_cluster_store(state.store(), &cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    validate_required_versions_in_flat(&precheck.flat)
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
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
                    .get_effective_asset_by_path("specs/images.yaml")
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "missing built-in specs/images.yaml".to_owned())?
                    .content;
                let mut reg_cfg = registry_from_doc(&doc)?;
                if reg_cfg.ca_cert_pem.is_none() {
                    reg_cfg.ca_cert_pem = ca_pem;
                }
                let (vars, mut sync_cfg) = extract_vars_and_sync(&doc)?;
                let arch = validate_arch(&resolve_arch_from_vars(Some(&vars)))
                    .map_err(|e| e.to_string())?;
                sync_cfg.output_dir = resolve_images_dir(&store.layout().downloads_dir(), arch)
                    .map_err(|e| e.to_string())?
                    .abs_path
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
