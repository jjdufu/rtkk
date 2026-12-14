//! Infrastructure health inspection endpoints (`inspections/run`, `inspections/latest`,
//! `inspections`, and `PATCH .../monitoring`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::models::{ClusterRecord, InspectionRecord, InspectionTrigger, UpdateClusterInput};
use axum::Json;

/// Minimum periodic monitoring interval in seconds (`5 minutes`).
const MIN_MONITOR_INTERVAL_SECS: i64 = 300;
use axum::extract::{Path as AxumPath, Query, State};
use serde::{Deserialize, Serialize};

/// Query parameters for `GET /api/v1/clusters/{cid}/inspections`.
#[derive(Debug, Default, Deserialize)]
pub struct ListInspectionsQuery {
    /// Maximum inspection records to return (`1..=100`, default `20`).
    pub limit: Option<usize>,
}

/// Response returned by `GET /api/v1/clusters/{cid}/inspections`.
#[derive(Debug, Serialize)]
pub struct ListInspectionsResponse {
    /// Inspection records ordered newest first.
    pub items: Vec<InspectionRecord>,
}

/// Response returned by `GET /api/v1/clusters/{cid}/inspections/latest`.
#[derive(Debug, Serialize)]
pub struct LatestInspectionResponse {
    /// Owning cluster ID.
    pub cluster_id: String,
    /// Most recent inspection record, or `null` if never inspected.
    pub inspection: Option<InspectionRecord>,
}

/// Request body for `PATCH /api/v1/clusters/{cid}/monitoring`.
#[derive(Debug, Default, Deserialize)]
pub struct UpdateMonitoringRequest {
    /// Enable or disable periodic background inspections.
    pub monitor_enabled: Option<bool>,
    /// Periodic inspection interval in seconds (must be `>= 300`).
    pub monitor_interval_s: Option<i64>,
}

/// Executes an on-demand 12-probe infrastructure health inspection (`POST /api/v1/clusters/{cid}/inspections/run`).
///
/// Rejects with `409 CONFLICT_ACTIVE_JOB` while a mutating job holds `ClusterLock(cid)` or
/// another inspection is already running on the same cluster.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`).
pub async fn run_inspection(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<InspectionRecord>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let record = state
        .monitor()
        .inspect_cluster(&cid, InspectionTrigger::Manual)
        .await?;
    Ok(Json(record))
}

/// Returns the latest persisted inspection report for a cluster (`GET /api/v1/clusters/{cid}/inspections/latest`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster does not exist or querying `SQLite` fails.
pub async fn get_latest_inspection(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<LatestInspectionResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let inspection = state
        .store()
        .get_latest_inspection(&cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to load latest inspection: {e}")))?;
    Ok(Json(LatestInspectionResponse {
        cluster_id: cid,
        inspection,
    }))
}

/// Lists historical inspection reports for a cluster (`GET /api/v1/clusters/{cid}/inspections`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster does not exist or querying `SQLite` fails.
pub async fn list_inspections(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Query(query): Query<ListInspectionsQuery>,
) -> Result<Json<ListInspectionsResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let items = state
        .store()
        .list_inspections(&cid, limit, 0)
        .await
        .map_err(|e| ApiError::internal(format!("failed to list inspections: {e}")))?;
    Ok(Json(ListInspectionsResponse { items }))
}

/// Updates periodic background monitoring policy (`PATCH /api/v1/clusters/{cid}/monitoring`).
///
/// Enforces `monitor_interval_s >= 300` seconds.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `500`) on invalid interval or missing cluster.
pub async fn patch_monitoring(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<UpdateMonitoringRequest>,
) -> Result<Json<ClusterRecord>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    if let Some(interval) = req.monitor_interval_s
        && interval < MIN_MONITOR_INTERVAL_SECS
    {
        return Err(ApiError::invalid_argument(format!(
            "monitor_interval_s must be >= {MIN_MONITOR_INTERVAL_SECS} seconds, got {interval}"
        )));
    }

    let updated = state
        .store()
        .update_cluster(
            &cid,
            UpdateClusterInput {
                monitor_enabled: req.monitor_enabled,
                monitor_interval_s: req.monitor_interval_s,
                ..UpdateClusterInput::default()
            },
        )
        .await
        .map_err(|e| ApiError::internal(format!("failed to update monitoring settings: {e}")))?;
    Ok(Json(updated))
}
