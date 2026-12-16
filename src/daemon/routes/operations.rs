//! Built-in playbook catalog/outline and cluster-scoped async orchestration routes
//! (`playbooks`, `playbooks/{name}/outline`, `operations/prep-hosts`, `operations/run`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::jobs::{JobConcurrencyClass, JobLockPlan, JobStatus, SpawnScopedJobSpec};
use crate::daemon::routes::artifacts::SpawnedJobResponse;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::models::{InspectionTrigger, JobScope};
use crate::inventory::{load_inventory_from_cluster_store, validate_scale_remove_targets};
use crate::playbook::{
    ExecutionEngine, PlaybookOutline, compile_playbook_from_store,
    extract_playbook_outline_from_store,
};
use axum::Json;
use axum::extract::{Path as AxumPath, State};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const OFFICIAL_PLAYBOOKS: &[(&str, &str, &str, &str)] = &[
    (
        "deploy",
        "playbooks/deploy.yaml",
        "cluster",
        "Full Kubernetes HA cluster deployment",
    ),
    (
        "harden",
        "playbooks/harden.yaml",
        "cluster",
        "Zero-downtime rolling cluster hardening and configuration convergence",
    ),
    (
        "scale-add",
        "playbooks/scale-add.yaml",
        "cluster",
        "Join newly added kube_node worker hosts",
    ),
    (
        "scale-remove",
        "playbooks/scale-remove.yaml",
        "cluster",
        "Drain, delete, and clean up removed kube_node worker hosts",
    ),
    (
        "renew-certs",
        "playbooks/renew-certs.yaml",
        "cluster",
        "Zero-downtime offline rolling renewal of cluster leaf certificates (Etcd, K8s control plane, Cilium)",
    ),
    (
        "cleanup",
        "playbooks/cleanup.yaml",
        "cluster",
        "Reset and clean up Kubernetes cluster components on target nodes",
    ),
    (
        "download",
        "playbooks/download.yaml",
        "global",
        "Prefetch shared offline binaries, archives, charts, and OCI images",
    ),
];

/// Metadata item returned by `GET /api/v1/playbooks`.
#[derive(Debug, Serialize)]
pub struct PlaybookCatalogItem {
    /// Logical playbook name (`deploy`, `harden`, `scale-add`, `scale-remove`, `renew-certs`, `cleanup`, `download`).
    pub name: String,
    /// Built-in asset path inside `builtin_assets`.
    pub asset_path: String,
    /// Execution scope (`"cluster"` or `"global"`).
    pub scope: String,
    /// Short factual summary.
    pub description: String,
    /// `SHA-256` digest of the reconciled official built-in asset.
    pub sha256: String,
    /// `SHA-256` digest of the active effective asset (override if present, else built-in).
    pub effective_sha256: String,
    /// Whether an active user override exists for this playbook.
    pub is_overridden: bool,
}

/// Response returned by `GET /api/v1/playbooks`.
#[derive(Debug, Serialize)]
pub struct ListPlaybooksResponse {
    /// All 7 official read-only built-in playbooks.
    pub items: Vec<PlaybookCatalogItem>,
}

/// Request body for `POST /api/v1/clusters/{cid}/operations/prep-hosts`.
#[derive(Debug, Default, Deserialize)]
pub struct PrepHostsRequest {
    /// Continue updating reachable nodes when some nodes fail hostname lookup.
    #[serde(default)]
    pub best_effort: bool,
}

/// Request body for `POST /api/v1/clusters/{cid}/operations/run`.
#[derive(Debug, Deserialize)]
pub struct RunPlaybookRequest {
    /// Built-in cluster playbook name (`"deploy"`, `"harden"`, `"scale-add"`, `"scale-remove"`, `"renew-certs"`, `"cleanup"`).
    pub playbook: String,
    /// Optional tag filter list.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional host concurrency override (`>= 1`).
    pub forks: Option<usize>,
    /// Target worker hostnames for `scale-add` or `scale-remove`.
    #[serde(default)]
    pub target_hosts: Vec<String>,
    /// Optional temporary variable overrides.
    #[serde(default)]
    pub extra_vars: HashMap<String, Value>,
}

fn resolve_official_asset_path(name: &str) -> Result<&'static str, ApiError> {
    let trimmed = name.trim();
    for &(pb_name, asset_path, _, _) in OFFICIAL_PLAYBOOKS {
        if pb_name == trimmed {
            return Ok(asset_path);
        }
    }
    Err(ApiError::not_found(format!(
        "Unsupported playbook '{trimmed}' (expected deploy, harden, scale-add, scale-remove, renew-certs, cleanup, or download)"
    )))
}

fn value_to_override_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        _ => serde_json::to_string(v).unwrap_or_default(),
    }
}

fn extract_target_hosts(req: &RunPlaybookRequest) -> Vec<String> {
    if !req.target_hosts.is_empty() {
        return req.target_hosts.clone();
    }
    for key in ["scale_remove_targets", "scale_add_targets", "target_hosts"] {
        if let Some(val) = req.extra_vars.get(key) {
            match val {
                Value::Array(arr) => {
                    let list: Vec<String> = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !list.is_empty() {
                        return list;
                    }
                }
                Value::String(s) => {
                    let list: Vec<String> = s
                        .split(',')
                        .map(|part| part.trim().to_owned())
                        .filter(|part| !part.is_empty())
                        .collect();
                    if !list.is_empty() {
                        return list;
                    }
                }
                _ => {}
            }
        }
    }
    Vec::new()
}

fn validate_scale_add_targets(
    flat: &crate::inventory::FlatInventory,
    target_hosts: &[String],
) -> Result<(), ApiError> {
    if target_hosts.is_empty() {
        return Ok(());
    }
    let workers = flat.groups.get("kube_node");
    let cps = flat.groups.get("kube_control_plane");
    let etcds = flat.groups.get("etcd");
    for h in target_hosts {
        let host = h.trim();
        if cps.is_some_and(|v| v.iter().any(|x| x == host))
            || etcds.is_some_and(|v| v.iter().any(|x| x == host))
        {
            return Err(ApiError::invalid_argument(format!(
                "scale-add refused: host '{host}' belongs to kube_control_plane or etcd"
            )));
        }
        if !workers.is_some_and(|v| v.iter().any(|x| x == host)) {
            return Err(ApiError::invalid_argument(format!(
                "scale-add refused: host '{host}' is not listed in kube_node"
            )));
        }
    }
    Ok(())
}

/// Lists all 7 official read-only built-in playbooks (`GET /api/v1/playbooks`).
///
/// # Errors
///
/// Returns [`ApiError::internal`] if querying `builtin_assets` fails.
pub async fn list_playbooks(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<ListPlaybooksResponse>, ApiError> {
    let mut items = Vec::with_capacity(OFFICIAL_PLAYBOOKS.len());
    for &(name, asset_path, scope, description) in OFFICIAL_PLAYBOOKS {
        let detail = state
            .store()
            .get_effective_asset_detail(asset_path)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let (sha256, effective_sha256, is_overridden) = detail.map_or_else(
            || (String::new(), String::new(), false),
            |d| (d.builtin_sha256, d.effective_sha256, d.is_overridden),
        );
        items.push(PlaybookCatalogItem {
            name: name.to_owned(),
            asset_path: asset_path.to_owned(),
            scope: scope.to_owned(),
            description: description.to_owned(),
            sha256,
            effective_sha256,
            is_overridden,
        });
    }
    Ok(Json(ListPlaybooksResponse { items }))
}

/// Compiles a built-in playbook from `builtin_assets` and returns its static Play/Task/Tag outline
/// (`GET /api/v1/playbooks/{name}/outline`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `400`) if `name` is unknown or compilation fails.
pub async fn get_playbook_outline(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(name): AxumPath<String>,
) -> Result<Json<PlaybookOutline>, ApiError> {
    let _asset_path = resolve_official_asset_path(&name)?;
    let logical = name.trim().to_owned();
    let snapshot = state
        .store()
        .snapshot_effective_assets()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let outline = extract_playbook_outline_from_store(&snapshot, &logical)
        .await
        .map_err(ApiError::invalid_argument)?;
    Ok(Json(outline))
}

/// Starts an async cluster `/etc/hosts` synchronization job (`POST /api/v1/clusters/{cid}/operations/prep-hosts`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `409`) if the cluster is missing, unconfigured, or locked.
pub async fn post_prep_hosts(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<PrepHostsRequest>,
) -> Result<Json<SpawnedJobResponse>, ApiError> {
    let cluster = ensure_cluster_exists(state.store(), &cid).await?;
    if !cluster.configured {
        return Err(ApiError::invalid_argument(
            "Cluster is not configured yet: set hosts, kube_control_plane, control_plane_endpoint, and registry.url first",
        ));
    }
    let store = Arc::clone(state.store());
    let cid_clone = cid.clone();
    let best_effort = req.best_effort;

    let summary = state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid.clone()),
                kind: "prep_hosts".to_owned(),
                title: "Synchronize cluster /etc/hosts".to_owned(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::ClusterExclusive(cid),
                params_json: serde_json::json!({ "best_effort": best_effort }),
            },
            move |_cancel| async move {
                let loaded = load_inventory_from_cluster_store(&store, &cid_clone, &[])
                    .await
                    .map_err(|e| e.to_string())?;
                crate::prep::execute_prep_hosts(
                    &format!("cluster://{cid_clone}"),
                    &loaded.flat,
                    &loaded.target_configs,
                    best_effort,
                )
                .await
            },
        )
        .await?;

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}

fn spawn_post_op_baseline_watcher(
    state: &DaemonState,
    cid: String,
    job_id: String,
    pb_name: &str,
    is_readonly_check: bool,
) {
    let baseline_trigger = if pb_name == "deploy" && !is_readonly_check {
        Some(InspectionTrigger::PostDeploy)
    } else if matches!(pb_name, "harden" | "renew-certs") {
        Some(InspectionTrigger::PostHarden)
    } else {
        None
    };
    let Some(trigger) = baseline_trigger else {
        return;
    };
    let jobs = Arc::clone(state.jobs());
    let monitor = Arc::clone(state.monitor());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let Some(detail) = jobs.get_job(&job_id) else {
                break;
            };
            match detail.summary.status {
                JobStatus::Succeeded => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    monitor.trigger_post_operation_baseline(cid, trigger);
                    break;
                }
                JobStatus::Failed | JobStatus::Cancelled => break,
                JobStatus::Queued | JobStatus::Running => {}
            }
        }
    });
}

struct ValidatedPlaybookVars {
    overrides: Vec<(String, String)>,
    cleanup_options_json: Option<Value>,
    finalize_cleanup_wipe_backups: Option<bool>,
}

struct ClusterPlaybookJobSpec {
    store: Arc<crate::db::SqliteStore>,
    cid: String,
    asset_path: &'static str,
    overrides: Vec<(String, String)>,
    validated_remove_targets: Option<Vec<String>>,
    forks_val: usize,
    tags: Vec<String>,
    finalize_cleanup_wipe_backups: Option<bool>,
}

fn value_renders_true(val: &Value) -> bool {
    match val {
        Value::Bool(b) => *b,
        Value::String(s) => s == "true",
        _ => false,
    }
}

fn validate_cleanup_extra_vars(
    clean_tags: &[String],
    extra_vars: &HashMap<String, Value>,
) -> Result<ValidatedPlaybookVars, ApiError> {
    let tags_allowed = clean_tags.is_empty()
        || (clean_tags.len() == 1 && clean_tags.first().map(String::as_str) == Some("stage5"));
    if !tags_allowed {
        return Err(ApiError::invalid_argument(
            "cleanup tags may only be empty (full cleanup) or [\"stage5\"] (readonly verification)",
        ));
    }

    let mut cleanup_profile = "rtkk".to_owned();
    let mut wipe_backups = false;
    let mut wipe_storage_data = false;
    let mut purge_docker = false;
    let mut reboot_after_cleanup = false;

    for (key, val) in extra_vars {
        match key.as_str() {
            "cleanup_profile" => {
                let Some(profile) = val.as_str() else {
                    return Err(ApiError::invalid_argument(
                        "Invalid cleanup_profile: expected string 'rtkk' or 'universal'",
                    ));
                };
                if profile != "rtkk" && profile != "universal" {
                    return Err(ApiError::invalid_argument(format!(
                        "Invalid cleanup_profile '{profile}': expected 'rtkk' or 'universal'"
                    )));
                }
                profile.clone_into(&mut cleanup_profile);
            }
            "wipe_backups" => {
                wipe_backups = val.as_bool().ok_or_else(|| {
                    ApiError::invalid_argument("Invalid wipe_backups: expected JSON boolean")
                })?;
            }
            "wipe_storage_data" => {
                wipe_storage_data = val.as_bool().ok_or_else(|| {
                    ApiError::invalid_argument("Invalid wipe_storage_data: expected JSON boolean")
                })?;
            }
            "purge_docker" => {
                purge_docker = val.as_bool().ok_or_else(|| {
                    ApiError::invalid_argument("Invalid purge_docker: expected JSON boolean")
                })?;
            }
            "reboot_after_cleanup" => {
                reboot_after_cleanup = val.as_bool().ok_or_else(|| {
                    ApiError::invalid_argument(
                        "Invalid reboot_after_cleanup: expected JSON boolean",
                    )
                })?;
            }
            other => {
                return Err(ApiError::invalid_argument(format!(
                    "Unsupported extra_vars key '{other}' for playbook 'cleanup'"
                )));
            }
        }
    }

    if cleanup_profile != "universal" && purge_docker {
        return Err(ApiError::invalid_argument(
            "purge_docker=true is only allowed when cleanup_profile is 'universal'",
        ));
    }

    let overrides = vec![
        ("cleanup_profile".to_owned(), cleanup_profile.clone()),
        ("wipe_backups".to_owned(), wipe_backups.to_string()),
        (
            "wipe_storage_data".to_owned(),
            wipe_storage_data.to_string(),
        ),
        ("purge_docker".to_owned(), purge_docker.to_string()),
        (
            "reboot_after_cleanup".to_owned(),
            reboot_after_cleanup.to_string(),
        ),
    ];
    let cleanup_options_json = serde_json::json!({
        "cleanup_profile": cleanup_profile,
        "wipe_backups": wipe_backups,
        "wipe_storage_data": wipe_storage_data,
        "purge_docker": purge_docker,
        "reboot_after_cleanup": reboot_after_cleanup,
    });
    let finalize_cleanup_wipe_backups = clean_tags.is_empty().then_some(wipe_backups);
    Ok(ValidatedPlaybookVars {
        overrides,
        cleanup_options_json: Some(cleanup_options_json),
        finalize_cleanup_wipe_backups,
    })
}

fn validate_playbook_extra_vars(
    pb_name: &str,
    clean_tags: &[String],
    extra_vars: &HashMap<String, Value>,
    flat: &crate::inventory::FlatInventory,
) -> Result<ValidatedPlaybookVars, ApiError> {
    if pb_name == "cleanup" {
        return validate_cleanup_extra_vars(clean_tags, extra_vars);
    }
    if pb_name == "deploy" {
        if let Some(fr) = extra_vars.get("force_reinstall") {
            let Some(fr_bool) = fr.as_bool() else {
                return Err(ApiError::invalid_argument(
                    "Invalid force_reinstall override for deploy: expected JSON boolean",
                ));
            };
            if fr_bool && !clean_tags.is_empty() {
                return Err(ApiError::invalid_argument(
                    "deploy with force_reinstall=true cannot be combined with tags",
                ));
            }
        }
        if !clean_tags.is_empty()
            && flat
                .host_vars
                .values()
                .any(|hvars| hvars.get("force_reinstall").is_some_and(value_renders_true))
        {
            return Err(ApiError::invalid_argument(
                "deploy with tags is refused while cluster inventory sets force_reinstall=true",
            ));
        }
    }
    if pb_name == "renew-certs"
        && let Some(cv) = extra_vars.get("cert_validity")
    {
        crate::cert::parse_duration_value(cv).map_err(|e| {
            ApiError::invalid_argument(format!(
                "Invalid cert_validity override for renew-certs: {e}"
            ))
        })?;
    }
    Ok(ValidatedPlaybookVars {
        overrides: extra_vars
            .iter()
            .map(|(k, v)| (k.clone(), value_to_override_string(v)))
            .collect(),
        cleanup_options_json: None,
        finalize_cleanup_wipe_backups: None,
    })
}

fn resolve_playbook_lock_plan(
    cid: &str,
    pb_name: &str,
    is_readonly_check: bool,
) -> (JobConcurrencyClass, JobLockPlan) {
    if is_readonly_check {
        (JobConcurrencyClass::Readonly, JobLockPlan::None)
    } else if matches!(pb_name, "deploy" | "harden" | "scale-add") {
        (
            JobConcurrencyClass::Mutating,
            JobLockPlan::ClusterExclusiveAndArtifactsRead(cid.to_owned()),
        )
    } else {
        (
            JobConcurrencyClass::Mutating,
            JobLockPlan::ClusterExclusive(cid.to_owned()),
        )
    }
}

async fn execute_cluster_playbook_job(
    spec: ClusterPlaybookJobSpec,
    snapshot: Arc<crate::db::SnapshotAssetStore>,
) -> Result<(), String> {
    let mut loaded = load_inventory_from_cluster_store(&spec.store, &spec.cid, &spec.overrides)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(ref remove_list) = spec.validated_remove_targets {
        let json_list: Vec<Value> = remove_list.iter().cloned().map(Value::String).collect();
        for hvars in loaded.flat.host_vars.values_mut() {
            hvars.insert(
                "scale_remove_targets".to_owned(),
                Value::Array(json_list.clone()),
            );
        }
    }

    let store_for_finalize = Arc::clone(&spec.store);
    let cid_for_finalize = spec.cid.clone();
    let asset_store: Arc<dyn crate::db::AssetStore> = snapshot;
    let (compiled_pb, tmpl_reg) =
        compile_playbook_from_store(asset_store.as_ref(), spec.asset_path).await?;
    let mut engine = ExecutionEngine::new(loaded.flat, loaded.target_configs, spec.forks_val, None);
    engine.template_registry = tmpl_reg;
    engine.tag_filter = spec.tags;
    engine.asset_store = Some(asset_store);
    engine.cluster_id = Some(spec.cid);
    Arc::new(engine).run_playbook(&compiled_pb).await?;

    if let Some(wipe_backups) = spec.finalize_cleanup_wipe_backups {
        store_for_finalize
            .finalize_cluster_cleanup(&cid_for_finalize, wipe_backups)
            .await
            .map_err(|e| {
                format!("node cleanup succeeded, but SQLite state convergence failed: {e}")
            })?;
    }
    Ok(())
}

fn build_run_params_json(
    pb_name: &str,
    clean_tags: &[String],
    forks_val: usize,
    target_hosts: &[String],
    cleanup_options_json: Option<Value>,
) -> Value {
    let mut params = serde_json::json!({
        "playbook": pb_name,
        "tags": clean_tags,
        "forks": forks_val,
        "target_hosts": target_hosts,
    });
    if let Some(opts) = cleanup_options_json
        && let Some(obj) = params.as_object_mut()
    {
        obj.insert("cleanup_options".to_owned(), opts);
    }
    params
}

async fn prepare_cluster_playbook_snapshot(
    store: &Arc<crate::db::SqliteStore>,
    cid: &str,
) -> Result<(Arc<crate::db::SnapshotAssetStore>, Option<Value>), ApiError> {
    let snapshot = Arc::new(
        store
            .snapshot_effective_assets()
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?,
    );
    let eff = crate::inventory::load_effective_cluster_vars(store, cid)
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    let audit = serde_json::json!({
        "audit": {
            "cluster_revision": eff.revision.revision,
            "artifact_sources_updated_at_ms": eff.artifact_sources_updated_at_ms,
            "asset_overrides": snapshot.active_overrides(),
        }
    });
    Ok((snapshot, Some(audit)))
}

async fn precheck_playbook_inputs(
    store: &crate::db::SqliteStore,
    cid: &str,
    pb_name: &str,
    clean_tags: &[String],
    target_hosts: &[String],
    extra_vars: &HashMap<String, Value>,
) -> Result<(Option<Vec<String>>, ValidatedPlaybookVars), ApiError> {
    let precheck_loaded = load_inventory_from_cluster_store(store, cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    if matches!(pb_name, "deploy" | "scale-add" | "harden" | "renew-certs") {
        crate::inventory::validate_required_versions_in_flat(&precheck_loaded.flat)
            .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    }
    let validated_remove_targets = if pb_name == "scale-remove" {
        Some(
            validate_scale_remove_targets(&precheck_loaded.flat, target_hosts)
                .map_err(|e| ApiError::invalid_argument(e.to_string()))?,
        )
    } else {
        if pb_name == "scale-add" {
            validate_scale_add_targets(&precheck_loaded.flat, target_hosts)?;
        }
        None
    };
    let validated =
        validate_playbook_extra_vars(pb_name, clean_tags, extra_vars, &precheck_loaded.flat)?;
    Ok((validated_remove_targets, validated))
}

/// Starts an async built-in cluster playbook execution job (`POST /api/v1/clusters/{cid}/operations/run`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `409`) on invalid playbook, unconfigured cluster,
/// forbidden control-plane/etcd scale mutation, or active lock conflict.
pub async fn post_run_playbook(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<RunPlaybookRequest>,
) -> Result<Json<SpawnedJobResponse>, ApiError> {
    let cluster = ensure_cluster_exists(state.store(), &cid).await?;
    let pb_name = req.playbook.trim().to_owned();
    if pb_name == "download" {
        return Err(ApiError::invalid_argument(
            "Playbook 'download' is global-scoped; invoke POST /api/v1/artifacts/download instead",
        ));
    }
    let asset_path = resolve_official_asset_path(&pb_name)?;
    if !cluster.configured {
        return Err(ApiError::invalid_argument(
            "Cluster is not configured yet: set hosts, kube_control_plane, control_plane_endpoint, and registry.url first",
        ));
    }
    if let Some(f) = req.forks
        && f == 0
    {
        return Err(ApiError::invalid_argument("forks must be >= 1"));
    }

    let clean_tags: Vec<String> = req
        .tags
        .iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    let target_hosts = extract_target_hosts(&req);
    let (validated_remove_targets, validated) = precheck_playbook_inputs(
        state.store(),
        &cid,
        &pb_name,
        &clean_tags,
        &target_hosts,
        &req.extra_vars,
    )
    .await?;

    let is_readonly_check = pb_name == "deploy"
        && clean_tags.len() == 1
        && clean_tags.first().map(String::as_str) == Some("check");
    let (concurrency_class, lock_plan) =
        resolve_playbook_lock_plan(&cid, &pb_name, is_readonly_check);
    let forks_val = req.forks.unwrap_or(20).max(1);
    let title = if clean_tags.is_empty() {
        format!("Run {pb_name}.yaml")
    } else {
        format!("Run {pb_name}.yaml [{}]", clean_tags.join(","))
    };
    let params_json = build_run_params_json(
        &pb_name,
        &clean_tags,
        forks_val,
        &target_hosts,
        validated.cleanup_options_json,
    );
    let job_spec = ClusterPlaybookJobSpec {
        store: Arc::clone(state.store()),
        cid: cid.clone(),
        asset_path,
        overrides: validated.overrides,
        validated_remove_targets,
        forks_val,
        tags: clean_tags,
        finalize_cleanup_wipe_backups: validated.finalize_cleanup_wipe_backups,
    };

    let store_for_prepare = Arc::clone(state.store());
    let cid_for_prepare = cid.clone();
    let summary = state
        .jobs()
        .spawn_scoped_job_prepared(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid.clone()),
                kind: format!("playbook_{pb_name}"),
                title,
                concurrency_class,
                lock_plan,
                params_json,
            },
            move || async move {
                prepare_cluster_playbook_snapshot(&store_for_prepare, &cid_for_prepare).await
            },
            move |_cancel, snapshot| execute_cluster_playbook_job(job_spec, snapshot),
        )
        .await?;

    spawn_post_op_baseline_watcher(&state, cid, summary.id.clone(), &pb_name, is_readonly_check);

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}
