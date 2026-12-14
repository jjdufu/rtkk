//! Asynchronous job listing, detail lookup, cooperative cancellation, and SSE streaming routes.

use crate::daemon::auth::RequireAuth;
use crate::daemon::jobs::{JobDetail, JobStatus, JobSummary, SequencedExecutionEvent};
use crate::daemon::sse::build_job_sse_response;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::models::JobScope;
use crate::logging::ExecutionEvent;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::{Deserialize, Serialize};

/// Pagination query parameters for `GET /api/v1/jobs`.
#[derive(Debug, Default, Deserialize)]
pub struct ListJobsQuery {
    /// Optional scope filter (`cluster` or `global`).
    pub scope: Option<JobScope>,
    /// Optional cluster ID filter.
    pub cluster_id: Option<String>,
    /// Optional job status filter.
    pub status: Option<JobStatus>,
    /// Maximum items to return (`1..=100`, default `20`).
    pub limit: Option<usize>,
    /// Optional pagination cursor (`job_id` or `created_at_ms`).
    pub cursor: Option<String>,
}

/// Paginated response returned by `GET /api/v1/jobs`.
#[derive(Debug, Serialize)]
pub struct ListJobsResponse {
    /// Ordered job summaries (newest first).
    pub items: Vec<JobSummary>,
    /// Next page cursor if additional older jobs exist.
    pub next_cursor: Option<String>,
}

/// Query parameters for `GET /api/v1/jobs/{id}/events`.
#[derive(Debug, Default, Deserialize)]
pub struct JobEventsQuery {
    /// Replay events strictly greater than `after_seq` (defaults to `0`).
    pub after_seq: Option<u64>,
}

/// Query parameters for `GET /api/v1/jobs/{id}/logs`.
#[derive(Debug, Default, Deserialize)]
pub struct JobLogsQuery {
    /// Return events with sequence strictly greater than `after_seq` (defaults to `0`).
    pub after_seq: Option<u64>,
    /// Maximum number of events to return (`1..=1000`, defaults to `200`).
    pub limit: Option<usize>,
    /// Optional tail count; when provided, returns the last `tail` matching events.
    pub tail: Option<usize>,
    /// When `true`, returns only failed task and error log events.
    #[serde(default)]
    pub failed_only: bool,
}

/// Extracted summary for a failed task event inside [`JobLogsResponse`].
#[derive(Debug, Serialize)]
pub struct FailedTaskLogItem {
    /// Monotonic event sequence number.
    pub seq: u64,
    /// Target hostname where the task failed.
    pub host: String,
    /// Task display name.
    pub task_name: String,
    /// Sanitized captured standard output.
    pub stdout: String,
    /// Sanitized captured standard error.
    pub stderr: String,
}

/// Non-streaming structured JSON log response returned by `GET /api/v1/jobs/{id}/logs`.
#[derive(Debug, Serialize)]
pub struct JobLogsResponse {
    /// Job identifier.
    pub job_id: String,
    /// Current lifecycle status.
    pub status: JobStatus,
    /// Derived exit code (`0` on succeeded, `1` on failed/cancelled, `null` while running).
    pub exit_code: Option<i32>,
    /// Highest sequence number returned (or `after_seq` when no new events matched).
    pub next_seq: u64,
    /// Extracted summaries of all failed task events in this job's log.
    pub failed_tasks: Vec<FailedTaskLogItem>,
    /// Filtered sequenced execution events.
    pub events: Vec<SequencedExecutionEvent>,
}

/// Response returned by `POST /api/v1/jobs/{id}/cancel`.
#[derive(Debug, Serialize)]
pub struct CancelJobResponse {
    /// Cancelled job ID.
    pub id: String,
    /// Updated job status.
    pub status: JobStatus,
}

/// Lists historical and running jobs (`GET /api/v1/jobs`).
///
/// # Errors
///
/// Returns [`ApiError`] if querying `SQLite` fails.
pub async fn list_jobs(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<ListJobsResponse>, ApiError> {
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    if query.scope.is_some() || query.cluster_id.is_some() || query.status.is_some() {
        let before_ms = query.cursor.as_deref().and_then(|s| s.parse::<i64>().ok());
        let items = state
            .jobs()
            .list_jobs_persisted(
                query.scope,
                query.cluster_id,
                query.status,
                limit,
                before_ms,
            )
            .await?;
        let next_cursor = if items.len() == limit {
            items.last().map(|j| j.created_at_ms.to_string())
        } else {
            None
        };
        return Ok(Json(ListJobsResponse { items, next_cursor }));
    }

    let (items, next_cursor) = state.jobs().list_jobs(limit, query.cursor.as_deref());
    if !items.is_empty() || query.cursor.is_some() {
        return Ok(Json(ListJobsResponse { items, next_cursor }));
    }
    let persisted = state
        .jobs()
        .list_jobs_persisted(None, None, None, limit, None)
        .await?;
    Ok(Json(ListJobsResponse {
        items: persisted,
        next_cursor: None,
    }))
}

/// Lists historical and running jobs scoped to a single cluster (`GET /api/v1/clusters/{cid}/jobs`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster does not exist or querying `SQLite` fails.
pub async fn list_cluster_jobs(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Path(cid): Path<String>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<ListJobsResponse>, ApiError> {
    let cluster = state
        .store()
        .get_cluster(&cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to load cluster '{cid}': {e}")))?;
    if cluster.is_none() {
        return Err(ApiError::not_found(format!("Cluster '{cid}' not found")));
    }
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let before_ms = query.cursor.as_deref().and_then(|s| s.parse::<i64>().ok());
    let items = state
        .jobs()
        .list_jobs_persisted(
            Some(JobScope::Cluster),
            Some(cid),
            query.status,
            limit,
            before_ms,
        )
        .await?;
    let next_cursor = if items.len() == limit {
        items.last().map(|j| j.created_at_ms.to_string())
    } else {
        None
    };
    Ok(Json(ListJobsResponse { items, next_cursor }))
}

/// Fetches detailed metadata and per-host counters for a single job (`GET /api/v1/jobs/{id}`).
///
/// # Errors
///
/// Returns [`ApiError::not_found`] if `id` does not exist.
pub async fn get_job(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<JobDetail>, ApiError> {
    let detail = state.jobs().get_job_async(&id).await?;
    Ok(Json(detail))
}

/// Cancels an active job (`POST /api/v1/jobs/{id}/cancel`).
///
/// # Errors
///
/// Returns [`ApiError::not_found`] if `id` does not exist.
pub async fn cancel_job(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<CancelJobResponse>, ApiError> {
    let status = state.jobs().cancel_job(&id).await?;
    Ok(Json(CancelJobResponse { id, status }))
}

/// Streams historical `SQLite` events and live SSE increments (`GET /api/v1/jobs/{id}/events`).
///
/// # Errors
///
/// Returns [`ApiError::not_found`] if `id` does not exist.
pub async fn stream_job_events(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<JobEventsQuery>,
) -> Result<Response, ApiError> {
    let header_seq = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let after_seq = query.after_seq.or(header_seq).unwrap_or(0);
    let (detail, store, rx) = state.jobs().subscribe_job(&id).await?;
    Ok(build_job_sse_response(detail, store, rx, after_seq))
}

/// Returns non-streaming structured JSON job events and failed task summaries (`GET /api/v1/jobs/{id}/logs`).
///
/// # Errors
///
/// Returns [`ApiError::not_found`] if `id` does not exist.
pub async fn get_job_logs(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Path(id): Path<String>,
    Query(query): Query<JobLogsQuery>,
) -> Result<Json<JobLogsResponse>, ApiError> {
    let detail = state.jobs().get_job_async(&id).await?;
    let store = state.store();
    let _ = store.flush_job_events().await;

    let failed_rows = store
        .list_job_events(&id, 0, 1000, true)
        .await
        .map_err(|e| ApiError::internal(format!("failed to load failed job events: {e}")))?;
    let mut failed_tasks = Vec::new();
    for row in failed_rows {
        if let Ok(ev) = serde_json::from_value::<SequencedExecutionEvent>(row.payload_json)
            && let ExecutionEvent::TaskFinished {
                task_name,
                host,
                failed: true,
                stdout,
                stderr,
                ..
            } = ev.event
        {
            failed_tasks.push(FailedTaskLogItem {
                seq: ev.seq,
                host,
                task_name,
                stdout,
                stderr,
            });
        }
    }

    let after_seq = query.after_seq.unwrap_or(0);
    let after_i64 = i64::try_from(after_seq).unwrap_or(i64::MAX);
    let raw_events = if let Some(tail_n) = query.tail {
        let keep = tail_n.clamp(1, 1000);
        store
            .tail_job_events(&id, keep, query.failed_only)
            .await
            .map_err(|e| ApiError::internal(format!("failed to tail job events: {e}")))?
    } else {
        let cap = query.limit.unwrap_or(200).clamp(1, 1000);
        store
            .list_job_events(&id, after_i64, cap, query.failed_only)
            .await
            .map_err(|e| ApiError::internal(format!("failed to query job events: {e}")))?
    };

    let events: Vec<SequencedExecutionEvent> = raw_events
        .into_iter()
        .filter_map(|row| serde_json::from_value::<SequencedExecutionEvent>(row.payload_json).ok())
        .filter(|ev| ev.seq > after_seq)
        .collect();

    let next_seq = events.last().map_or(after_seq, |ev| ev.seq);
    let exit_code = match detail.summary.status {
        JobStatus::Succeeded => Some(0),
        JobStatus::Failed | JobStatus::Cancelled => Some(1),
        JobStatus::Queued | JobStatus::Running => None,
    };

    Ok(Json(JobLogsResponse {
        job_id: detail.summary.id,
        status: detail.summary.status,
        exit_code,
        next_seq,
        failed_tasks,
        events,
    }))
}
