//! Cluster-scoped `Harbor` v2 project/repository/artifact management and transparent mirror
//! import routes (`/api/v1/clusters/{cid}/harbor/*`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::jobs::{JobConcurrencyClass, JobLockPlan, SpawnScopedJobSpec};
use crate::daemon::routes::artifacts::{SpawnedJobResponse, load_cluster_doc_and_ca};
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::SqliteStore;
use crate::db::models::JobScope;
use crate::registry::{
    HarborArtifactInfo, HarborMirrorSyncOutcome, HarborProjectsOverview, HarborRepositoryInfo,
    MirrorExecutionMode, MirrorImportOptions, PublicRegistryMirror, RegistryConfig,
    TransparentMirrorTarget, collect_mirror_project_names, delete_harbor_artifact,
    ensure_harbor_mirror_projects, execute_mirror_images_from_doc, list_harbor_artifacts,
    list_harbor_projects_reconciled, list_harbor_repositories, parse_mirror_settings_from_vars,
    plan_transparent_mirrors,
};
use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// Response for `GET /api/v1/clusters/{cid}/harbor/projects`.
#[derive(Debug, Serialize)]
pub struct HarborProjectsResponse {
    /// Reconciled `Harbor` project overview.
    #[serde(flatten)]
    pub overview: HarborProjectsOverview,
    /// Configured explicit upstream-to-project mirror mappings.
    pub mirrors: Vec<PublicRegistryMirror>,
}

/// Request body for `POST /api/v1/clusters/{cid}/harbor/projects/sync`.
#[derive(Debug, Default, Deserialize)]
pub struct HarborProjectsSyncRequest {
    /// Optional explicit project names to create; when empty, creates all configured mirror & fallback projects.
    #[serde(default)]
    pub projects: Vec<String>,
    /// Fail on `401`/`403`/`404` when `true` instead of emitting non-fatal warnings.
    #[serde(default)]
    pub strict: bool,
}

/// Query parameters for `GET /api/v1/clusters/{cid}/harbor/projects/{project}/repositories`.
#[derive(Debug, Default, Deserialize)]
pub struct HarborRepoQuery {
    /// Optional substring filter matched against repository name.
    pub q: Option<String>,
}

/// Response for `GET /api/v1/clusters/{cid}/harbor/projects/{project}/repositories`.
#[derive(Debug, Serialize)]
pub struct HarborRepositoriesResponse {
    /// Target `Harbor` project name.
    pub project: String,
    /// Repositories discovered in the project.
    pub repositories: Vec<HarborRepositoryInfo>,
}

/// Query parameters for `GET /api/v1/clusters/{cid}/harbor/projects/{project}/artifacts`.
#[derive(Debug, Deserialize)]
pub struct HarborArtifactListQuery {
    /// Repository path relative to the project (e.g. `"library/nginx"`).
    pub repository: String,
}

/// Response for `GET /api/v1/clusters/{cid}/harbor/projects/{project}/artifacts`.
#[derive(Debug, Serialize)]
pub struct HarborArtifactsResponse {
    /// Target `Harbor` project name.
    pub project: String,
    /// Repository short path.
    pub repository: String,
    /// Artifacts and tags in the repository.
    pub artifacts: Vec<HarborArtifactInfo>,
}

/// Query parameters for `DELETE /api/v1/clusters/{cid}/harbor/projects/{project}/artifacts`.
#[derive(Debug, Deserialize)]
pub struct HarborArtifactDeleteQuery {
    /// Repository path relative to the project.
    pub repository: String,
    /// Tag name or `sha256:...` digest to delete.
    pub reference: String,
}

/// Response for `DELETE /api/v1/clusters/{cid}/harbor/projects/{project}/artifacts`.
#[derive(Debug, Serialize)]
pub struct HarborArtifactDeleteResponse {
    /// Always `true` on successful deletion.
    pub deleted: bool,
    /// Owning `Harbor` project.
    pub project: String,
    /// Repository short path.
    pub repository: String,
    /// Deleted tag or digest reference.
    pub reference: String,
}

/// Request body for `POST /api/v1/clusters/{cid}/harbor/mirror/plan`.
#[derive(Debug, Default, Deserialize)]
pub struct HarborMirrorPlanRequest {
    /// Raw upstream image references.
    #[serde(default)]
    pub images: Vec<String>,
    /// Probe `Harbor` for target project & tag existence when `true` (default: `true`).
    #[serde(default = "default_true")]
    pub check_remote: bool,
}

const fn default_true() -> bool {
    true
}

/// Response for `POST /api/v1/clusters/{cid}/harbor/mirror/plan`.
#[derive(Debug, Serialize)]
pub struct HarborMirrorPlanResponse {
    /// Registry host extracted from `vars.registry.url`.
    pub registry_host: String,
    /// Whether `enable_public_registry_mirrors` is enabled.
    pub mirrors_enabled: bool,
    /// Whether `public_registry_mirrors_fallback` is enabled.
    pub allow_fallback: bool,
    /// Configured `_default` catch-all project name (if enabled).
    pub default_fallback_project: Option<String>,
    /// Per-image resolved transparent mapping plan.
    pub plans: Vec<TransparentMirrorTarget>,
}

/// Request body for `POST /api/v1/clusters/{cid}/harbor/mirror/import`.
#[derive(Debug, Default, Deserialize)]
pub struct HarborMirrorImportRequest {
    /// Raw upstream image references to pull and import into transparent `Harbor` mirror paths.
    #[serde(default)]
    pub images: Vec<String>,
    /// Optional target `OCI` platform override (e.g. `"linux/amd64"`).
    pub platform: Option<String>,
    /// Persist downloaded `.tar` archives under `<data_dir>/downloads/images/mirror/` when `Some(true)`.
    #[serde(default)]
    pub save_tar: Option<bool>,
    /// Skip `TLS` verification when pulling from upstream source registries when `Some(true)`.
    #[serde(default)]
    pub insecure: Option<bool>,
    /// Overwrite existing tags on `Harbor` when `Some(true)`.
    #[serde(default)]
    pub force: Option<bool>,
}

fn parse_bool_var(vars: &Value, key: &str, default_val: bool) -> bool {
    match vars.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => true,
            "false" | "0" | "no" => false,
            _ => default_val,
        },
        _ => default_val,
    }
}

async fn load_cluster_registry_and_vars(
    store: &SqliteStore,
    cid: &str,
) -> Result<(RegistryConfig, Value), ApiError> {
    let _ = ensure_cluster_exists(store, cid).await?;
    let (doc, ca_pem) = load_cluster_doc_and_ca(store, cid).await?;
    let vars = doc
        .get("vars")
        .cloned()
        .ok_or_else(|| ApiError::invalid_argument("Missing vars section in cluster config"))?;
    let reg_val = vars
        .get("registry")
        .cloned()
        .ok_or_else(|| ApiError::invalid_argument("Missing vars.registry in cluster config"))?;
    let mut reg_cfg: RegistryConfig = serde_json::from_value(reg_val)
        .map_err(|e| ApiError::invalid_argument(format!("Invalid registry config: {e}")))?;
    if reg_cfg.ca_cert_pem.is_none() {
        reg_cfg.ca_cert_pem = ca_pem;
    }
    Ok((reg_cfg, vars))
}

fn extract_registry_host(url: &str) -> String {
    let trimmed = url.trim();
    let no_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    no_scheme.split('/').next().unwrap_or("").to_owned()
}

/// Lists `Harbor` projects reconciled against cluster transparent mirror mappings
/// (`GET /api/v1/clusters/{cid}/harbor/projects`).
///
/// # Errors
///
/// Returns [`ApiError`] if the cluster is invalid or `Harbor` is unreachable.
pub async fn list_projects(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<HarborProjectsResponse>, ApiError> {
    let (reg_cfg, vars) = load_cluster_registry_and_vars(state.store(), &cid).await?;
    let (mirrors, default_proj) = parse_mirror_settings_from_vars(&vars);
    let mirrors_enabled = parse_bool_var(&vars, "enable_public_registry_mirrors", true);
    let allow_fallback = parse_bool_var(&vars, "public_registry_mirrors_fallback", false);
    let overview = list_harbor_projects_reconciled(
        &reg_cfg,
        &mirrors,
        default_proj.as_deref(),
        mirrors_enabled,
        allow_fallback,
    )
    .await
    .map_err(ApiError::upstream_unreachable)?;
    Ok(Json(HarborProjectsResponse { overview, mirrors }))
}

/// Ensures missing `Harbor` mirror projects exist (`POST /api/v1/clusters/{cid}/harbor/projects/sync`).
///
/// # Errors
///
/// Returns [`ApiError`] if project names are invalid or `Harbor` API calls fail.
pub async fn sync_projects(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<HarborProjectsSyncRequest>,
) -> Result<Json<HarborMirrorSyncOutcome>, ApiError> {
    let (reg_cfg, vars) = load_cluster_registry_and_vars(state.store(), &cid).await?;
    let projects = if req.projects.is_empty() {
        let (mirrors, default_proj) = parse_mirror_settings_from_vars(&vars);
        collect_mirror_project_names(&mirrors, default_proj.as_deref())
    } else {
        req.projects
    };
    let outcome = ensure_harbor_mirror_projects(&reg_cfg, &projects, req.strict)
        .await
        .map_err(|e| {
            if e.contains("invalid Harbor mirror project name") {
                ApiError::invalid_argument(e)
            } else {
                ApiError::upstream_unreachable(e)
            }
        })?;
    Ok(Json(outcome))
}

/// Lists repositories under a `Harbor` project (`GET /api/v1/clusters/{cid}/harbor/projects/{project}/repositories`).
///
/// # Errors
///
/// Returns [`ApiError`] if `project` is invalid or `Harbor` is unreachable.
pub async fn list_repositories(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath((cid, project)): AxumPath<(String, String)>,
    Query(query): Query<HarborRepoQuery>,
) -> Result<Json<HarborRepositoriesResponse>, ApiError> {
    let (reg_cfg, _) = load_cluster_registry_and_vars(state.store(), &cid).await?;
    let repositories = list_harbor_repositories(&reg_cfg, &project, query.q.as_deref())
        .await
        .map_err(|e| {
            if e.contains("invalid Harbor project name") {
                ApiError::invalid_argument(e)
            } else {
                ApiError::upstream_unreachable(e)
            }
        })?;
    Ok(Json(HarborRepositoriesResponse {
        project,
        repositories,
    }))
}

/// Lists artifacts and tags inside a `Harbor` repository (`GET /api/v1/clusters/{cid}/harbor/projects/{project}/artifacts`).
///
/// # Errors
///
/// Returns [`ApiError`] if `project`/`repository` is invalid or `Harbor` is unreachable.
pub async fn list_artifacts(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath((cid, project)): AxumPath<(String, String)>,
    Query(query): Query<HarborArtifactListQuery>,
) -> Result<Json<HarborArtifactsResponse>, ApiError> {
    let (reg_cfg, _) = load_cluster_registry_and_vars(state.store(), &cid).await?;
    let artifacts = list_harbor_artifacts(&reg_cfg, &project, &query.repository)
        .await
        .map_err(|e| {
            if e.contains("invalid Harbor") {
                ApiError::invalid_argument(e)
            } else {
                ApiError::upstream_unreachable(e)
            }
        })?;
    Ok(Json(HarborArtifactsResponse {
        project,
        repository: query.repository,
        artifacts,
    }))
}

/// Deletes an artifact tag or digest from `Harbor` (`DELETE /api/v1/clusters/{cid}/harbor/projects/{project}/artifacts`).
///
/// # Errors
///
/// Returns [`ApiError`] if arguments are invalid or `Harbor` rejects deletion.
pub async fn delete_artifact(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath((cid, project)): AxumPath<(String, String)>,
    Query(query): Query<HarborArtifactDeleteQuery>,
) -> Result<Json<HarborArtifactDeleteResponse>, ApiError> {
    let (reg_cfg, _) = load_cluster_registry_and_vars(state.store(), &cid).await?;
    delete_harbor_artifact(&reg_cfg, &project, &query.repository, &query.reference)
        .await
        .map_err(|e| {
            if e.contains("invalid Harbor") {
                ApiError::invalid_argument(e)
            } else {
                ApiError::upstream_unreachable(e)
            }
        })?;
    Ok(Json(HarborArtifactDeleteResponse {
        deleted: true,
        project,
        repository: query.repository,
        reference: query.reference,
    }))
}

/// Computes a transparent mirror plan (`POST /api/v1/clusters/{cid}/harbor/mirror/plan`).
///
/// # Errors
///
/// Returns [`ApiError`] if the image list is empty or `Harbor` config is missing.
pub async fn post_mirror_plan(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<HarborMirrorPlanRequest>,
) -> Result<Json<HarborMirrorPlanResponse>, ApiError> {
    if req.images.is_empty() {
        return Err(ApiError::invalid_argument(
            "images list cannot be empty for mirror plan",
        ));
    }
    let (reg_cfg, vars) = load_cluster_registry_and_vars(state.store(), &cid).await?;
    let (_, default_proj) = parse_mirror_settings_from_vars(&vars);
    let mirrors_enabled = parse_bool_var(&vars, "enable_public_registry_mirrors", true);
    let allow_fallback = parse_bool_var(&vars, "public_registry_mirrors_fallback", false);
    let plans = plan_transparent_mirrors(&reg_cfg, &vars, &req.images, req.check_remote)
        .await
        .map_err(ApiError::invalid_argument)?;
    Ok(Json(HarborMirrorPlanResponse {
        registry_host: extract_registry_host(&reg_cfg.url),
        mirrors_enabled,
        allow_fallback,
        default_fallback_project: default_proj,
        plans,
    }))
}

/// Launches an async transparent mirror import job (`POST /api/v1/clusters/{cid}/harbor/mirror/import`).
///
/// Acquires `GlobalArtifactsRwLock::Write`.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `409`) if `images` is empty or another artifact writer is active.
pub async fn post_mirror_import(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<HarborMirrorImportRequest>,
) -> Result<Json<SpawnedJobResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    if req.images.is_empty() {
        return Err(ApiError::invalid_argument(
            "images list cannot be empty for mirror import",
        ));
    }
    let store = Arc::clone(state.store());
    let cid_clone = cid.clone();
    let images = req.images;
    let platform = req.platform;
    let save_tar = req.save_tar.unwrap_or(false);
    let insecure = req.insecure;
    let force = req.force.unwrap_or(false);
    let title = format!("Mirror import ({} images)", images.len());

    let summary = state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid),
                kind: "harbor_mirror_import".to_owned(),
                title,
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::GlobalArtifactsExclusive,
                params_json: serde_json::json!({ "images": images, "force": force }),
            },
            move |_cancel| async move {
                let (doc, ca_pem) = load_cluster_doc_and_ca(&store, &cid_clone)
                    .await
                    .map_err(|e| format!("{e:?}"))?;
                let arch = doc
                    .get("vars")
                    .and_then(|v| v.get("download_arch"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| matches!(*s, "amd64" | "arm64"))
                    .unwrap_or("amd64");
                let img_out_dir = crate::db::artifact_paths::resolve_images_dir(
                    &store.layout().downloads_dir(),
                    arch,
                )
                .map_or_else(
                    |_| store.layout().downloads_images_dir(),
                    |resolved| resolved.abs_path,
                );
                let opts = MirrorImportOptions {
                    inventory_path: String::new(),
                    images,
                    platform,
                    output_dir: Some(img_out_dir.to_string_lossy().into_owned()),
                    insecure,
                    mode: MirrorExecutionMode::Execute {
                        force,
                        save_tar,
                        append_extra_images: false,
                    },
                };
                let outcome =
                    execute_mirror_images_from_doc(&doc, ca_pem.as_deref(), &opts).await?;
                crate::log_println!(
                    "Harbor mirror import finished: {} imported, {} skipped",
                    outcome.imported.len(),
                    outcome.skipped.len()
                );
                Ok(())
            },
        )
        .await?;

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}
