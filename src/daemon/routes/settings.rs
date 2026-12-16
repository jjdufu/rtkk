//! Global artifact download source & OCI pull acceleration settings endpoints.

use crate::daemon::auth::RequireAuth;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::models::{ArtifactSources, StackVersions};
use crate::db::recommended_stacks::{official_artifact_sources, recommended_stack_versions};
use axum::Json;
use axum::extract::State;
use serde::Serialize;

/// Response returned by `GET /api/v1/settings/artifact-sources` and `PUT /api/v1/settings/artifact-sources`.
#[derive(Debug, Serialize)]
pub struct ArtifactSourcesResponse {
    /// Whether the operator has saved explicit global download sources in `SQLite`.
    pub configured: bool,
    /// Saved global download sources, or `None` when using official upstream defaults.
    pub sources: Option<ArtifactSources>,
    /// Last modification timestamp in Unix epoch milliseconds, if configured.
    pub updated_at_ms: Option<i64>,
    /// Read-only official upstream defaults served by backend so `web/src/` contains zero external URLs.
    pub official_defaults: ArtifactSources,
    /// Read-only gate-verified 14-component recommended version preset for one-shot cluster fill.
    pub recommended_versions: StackVersions,
}

/// Response returned by `DELETE /api/v1/settings/artifact-sources`.
#[derive(Debug, Serialize)]
pub struct DeleteArtifactSourcesResponse {
    /// Whether an existing setting row was removed.
    pub deleted: bool,
}

/// Reads global artifact download sources and read-only official defaults
/// (`GET /api/v1/settings/artifact-sources`).
///
/// # Errors
///
/// Returns [`ApiError::internal`] if reading `system_settings` fails.
pub async fn get_artifact_sources(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<ArtifactSourcesResponse>, ApiError> {
    let saved = state
        .store()
        .get_artifact_sources()
        .await
        .map_err(|e| ApiError::internal(format!("failed to read artifact sources: {e}")))?;
    let (configured, sources, updated_at_ms) = match saved {
        Some((s, ts)) => (true, Some(s), Some(ts)),
        None => (false, None, None),
    };
    Ok(Json(ArtifactSourcesResponse {
        configured,
        sources,
        updated_at_ms,
        official_defaults: official_artifact_sources(),
        recommended_versions: recommended_stack_versions(),
    }))
}

/// Saves global artifact download sources (`PUT /api/v1/settings/artifact-sources`).
///
/// Validates URL schemes (`http`/`https`), architecture, and positive transport bounds,
/// and holds `GlobalArtifactsRwLock::Write` until the `SQLite` transaction commits.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) on validation failure, lock conflict, or storage error.
pub async fn put_artifact_sources(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Json(sources): Json<ArtifactSources>,
) -> Result<Json<ArtifactSourcesResponse>, ApiError> {
    sources
        .validate()
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write("settings:artifact-sources:put")?;

    state
        .store()
        .set_artifact_sources(&sources)
        .await
        .map_err(|e| ApiError::internal(format!("failed to save artifact sources: {e}")))?;

    let saved = state
        .store()
        .get_artifact_sources()
        .await
        .map_err(|e| ApiError::internal(format!("failed to reload artifact sources: {e}")))?;
    let updated_at_ms = saved.map(|(_, ts)| ts);

    Ok(Json(ArtifactSourcesResponse {
        configured: true,
        sources: Some(sources),
        updated_at_ms,
        official_defaults: official_artifact_sources(),
        recommended_versions: recommended_stack_versions(),
    }))
}

/// Clears global artifact download sources back to unconfigured state
/// (`DELETE /api/v1/settings/artifact-sources`).
///
/// Holds `GlobalArtifactsRwLock::Write` until the `SQLite` transaction commits.
///
/// # Errors
///
/// Returns [`ApiError`] (`409` or `500`) on lock conflict or storage failure.
pub async fn delete_artifact_sources(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<DeleteArtifactSourcesResponse>, ApiError> {
    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write("settings:artifact-sources:delete")?;

    let deleted = state
        .store()
        .delete_artifact_sources()
        .await
        .map_err(|e| ApiError::internal(format!("failed to delete artifact sources: {e}")))?;

    Ok(Json(DeleteArtifactSourcesResponse { deleted }))
}
