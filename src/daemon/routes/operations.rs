//! Built-in playbook catalog/outline and cluster-scoped async orchestration routes
//! (`playbooks`, `playbooks/{name}/outline`, `operations/prep-hosts`, `operations/run`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::jobs::{JobConcurrencyClass, JobLockPlan, JobStatus, SpawnScopedJobSpec};
use crate::daemon::routes::artifacts::SpawnedJobResponse;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::AssetStore as _;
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
    /// `SHA-256` digest of the reconciled built-in asset.
    pub sha256: String,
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
        let sha256 = state
            .store()
            .get_builtin_asset(asset_path)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_or_default(|a| a.content_sha256);
        items.push(PlaybookCatalogItem {
            name: name.to_owned(),
            asset_path: asset_path.to_owned(),
            scope: scope.to_owned(),
            description: description.to_owned(),
            sha256,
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
    let outline = extract_playbook_outline_from_store(state.store().as_ref(), &logical)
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

fn validate_playbook_extra_vars(
    pb_name: &str,
    extra_vars: &HashMap<String, Value>,
) -> Result<Vec<(String, String)>, ApiError> {
    if pb_name == "renew-certs"
        && let Some(cv) = extra_vars.get("cert_validity")
    {
        crate::cert::parse_duration_value(cv).map_err(|e| {
            ApiError::invalid_argument(format!(
                "Invalid cert_validity override for renew-certs: {e}"
            ))
        })?;
    }
    Ok(extra_vars
        .iter()
        .map(|(k, v)| (k.clone(), value_to_override_string(v)))
        .collect())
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
    store: Arc<crate::db::SqliteStore>,
    cid: String,
    asset_path: &'static str,
    overrides: Vec<(String, String)>,
    validated_remove_targets: Option<Vec<String>>,
    forks_val: usize,
    tags: Vec<String>,
) -> Result<(), String> {
    let mut loaded = load_inventory_from_cluster_store(&store, &cid, &overrides)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(ref remove_list) = validated_remove_targets {
        let json_list: Vec<Value> = remove_list.iter().cloned().map(Value::String).collect();
        for hvars in loaded.flat.host_vars.values_mut() {
            hvars.insert(
                "scale_remove_targets".to_owned(),
                Value::Array(json_list.clone()),
            );
        }
    }

    let asset_store: Arc<dyn crate::db::AssetStore> = store;
    let (compiled_pb, tmpl_reg) =
        compile_playbook_from_store(asset_store.as_ref(), asset_path).await?;
    let mut engine = ExecutionEngine::new(loaded.flat, loaded.target_configs, forks_val, None);
    engine.template_registry = tmpl_reg;
    engine.tag_filter = tags;
    engine.asset_store = Some(asset_store);
    engine.cluster_id = Some(cid);
    Arc::new(engine).run_playbook(&compiled_pb).await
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

    let precheck_loaded = load_inventory_from_cluster_store(state.store(), &cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    let validated_remove_targets = if pb_name == "scale-remove" {
        Some(
            validate_scale_remove_targets(&precheck_loaded.flat, &target_hosts)
                .map_err(|e| ApiError::invalid_argument(e.to_string()))?,
        )
    } else {
        if pb_name == "scale-add" {
            validate_scale_add_targets(&precheck_loaded.flat, &target_hosts)?;
        }
        None
    };

    let is_readonly_check = pb_name == "deploy"
        && clean_tags.len() == 1
        && clean_tags.first().map(String::as_str) == Some("check");
    let (concurrency_class, lock_plan) =
        resolve_playbook_lock_plan(&cid, &pb_name, is_readonly_check);

    let overrides = validate_playbook_extra_vars(&pb_name, &req.extra_vars)?;
    let forks_val = req.forks.unwrap_or(20).max(1);
    let title = if clean_tags.is_empty() {
        format!("Run {pb_name}.yaml")
    } else {
        format!("Run {pb_name}.yaml [{}]", clean_tags.join(","))
    };

    let store = Arc::clone(state.store());
    let cid_for_job = cid.clone();
    let tags_for_job = clean_tags.clone();
    let params_json = serde_json::json!({
        "playbook": pb_name,
        "tags": clean_tags,
        "forks": forks_val,
        "target_hosts": target_hosts,
    });

    let summary = state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid.clone()),
                kind: format!("playbook_{pb_name}"),
                title,
                concurrency_class,
                lock_plan,
                params_json,
            },
            move |_cancel| {
                execute_cluster_playbook_job(
                    store,
                    cid_for_job,
                    asset_path,
                    overrides,
                    validated_remove_targets,
                    forks_val,
                    tags_for_job,
                )
            },
        )
        .await?;

    spawn_post_op_baseline_watcher(&state, cid, summary.id.clone(), &pb_name, is_readonly_check);

    Ok(Json(SpawnedJobResponse {
        job_id: summary.id,
        status: "running",
    }))
}
