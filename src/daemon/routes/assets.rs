//! Orchestration asset inspection, validated `asset_overrides` editing, batch import/export, and reset endpoints.

use crate::daemon::auth::RequireAuth;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::models::{AssetFormat, AssetKind, AssetOverrideSource, EffectiveAssetDetail};
use crate::playbook::validate::{resolve_editable_builtin_seed, validate_asset_overrides_overlay};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Summary row returned by `GET /api/v1/assets` (without full bodies to keep listing lightweight).
#[derive(Debug, Serialize)]
pub struct AssetSummaryItem {
    /// Canonical official asset path (e.g. `playbooks/deploy.yaml`).
    pub asset_path: String,
    /// Asset kind (`playbook`, `role_tasks`, `role_defaults`, `template`, `images_spec`).
    pub kind: AssetKind,
    /// Logical name unique within `kind`.
    pub logical_name: String,
    /// Document format (`yaml` or `gtmpl`).
    pub format: AssetFormat,
    /// Binary version that wrote the built-in baseline.
    pub builtin_version: String,
    /// `SHA-256` digest of the compiled built-in baseline.
    pub builtin_sha256: String,
    /// `SHA-256` digest of the active effective content.
    pub effective_sha256: String,
    /// Whether an active user override exists in `asset_overrides`.
    pub is_overridden: bool,
    /// Whether the compiled baseline changed since the override was saved.
    pub base_drifted: bool,
    /// Override origin (`webui` or `import`), if overridden.
    pub override_source: Option<AssetOverrideSource>,
    /// Optional operator note, if overridden.
    pub override_note: Option<String>,
    /// Last modification timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}

impl From<EffectiveAssetDetail> for AssetSummaryItem {
    fn from(d: EffectiveAssetDetail) -> Self {
        Self {
            asset_path: d.asset_path,
            kind: d.kind,
            logical_name: d.logical_name,
            format: d.format,
            builtin_version: d.builtin_version,
            builtin_sha256: d.builtin_sha256,
            effective_sha256: d.effective_sha256,
            is_overridden: d.is_overridden,
            base_drifted: d.base_drifted,
            override_source: d.override_source,
            override_note: d.override_note,
            updated_at_ms: d.updated_at_ms,
        }
    }
}

/// Optional query parameters for `GET /api/v1/assets`.
#[derive(Debug, Default, Deserialize)]
pub struct ListAssetsQuery {
    /// Optional filter by asset kind (`playbook`, `role_tasks`, `role_defaults`, `template`, `images_spec`).
    pub kind: Option<String>,
}

/// Response returned by `GET /api/v1/assets`.
#[derive(Debug, Serialize)]
pub struct ListAssetsResponse {
    /// Total number of official orchestration assets (`28`).
    pub total: usize,
    /// Count of assets currently overridden in `asset_overrides`.
    pub overridden_count: usize,
    /// Count of overridden assets whose compiled baseline has drifted.
    pub drifted_count: usize,
    /// Ordered asset summary items.
    pub items: Vec<AssetSummaryItem>,
}

/// Request body for `PUT /api/v1/assets/{*asset_path}`.
#[derive(Debug, Deserialize)]
pub struct PutAssetOverrideRequest {
    /// Replacement UTF-8 orchestration asset content.
    pub content: String,
    /// Optional operator note stored alongside the override.
    #[serde(default)]
    pub note: String,
}

/// Response returned by `DELETE /api/v1/assets/{*asset_path}`.
#[derive(Debug, Serialize)]
pub struct DeleteAssetOverrideResponse {
    /// Canonical asset path restored to built-in baseline.
    pub asset_path: String,
    /// Whether an active override row was deleted.
    pub deleted: bool,
}

/// Request payload for `POST /api/v1/assets/import` (JSON or YAML bundle).
#[derive(Debug, Deserialize)]
pub struct ImportAssetsBundleRequest {
    /// Mapping of canonical `asset_path -> content`.
    pub assets: BTreeMap<String, String>,
    /// Optional operator note applied to all imported overrides.
    #[serde(default)]
    pub note: String,
}

/// Response returned by `POST /api/v1/assets/import`.
#[derive(Debug, Serialize)]
pub struct ImportAssetsResponse {
    /// Number of overrides atomically committed in the transaction.
    pub imported: usize,
    /// Canonical asset paths imported.
    pub asset_paths: Vec<String>,
}

/// Query parameters for `GET /api/v1/assets/export`.
#[derive(Debug, Default, Deserialize)]
pub struct ExportAssetsQuery {
    /// Export only currently overridden assets when `true` (default `false` exports all 28 effective assets).
    #[serde(default)]
    pub only_overridden: bool,
    /// Output serialization format (`json` default, or `yaml`).
    #[serde(default)]
    pub format: Option<String>,
}

/// Export bundle document returned by `GET /api/v1/assets/export`.
#[derive(Debug, Serialize)]
pub struct ExportedAssetsBundle {
    /// Binary version that exported this bundle.
    pub rtkk_version: String,
    /// Whether only overridden assets were exported.
    pub only_overridden: bool,
    /// Mapping of canonical `asset_path -> effective_content`.
    pub assets: BTreeMap<String, String>,
}

/// Response returned by `POST /api/v1/assets/reset-all`.
#[derive(Debug, Serialize)]
pub struct ResetAllAssetsResponse {
    /// Number of user override rows removed.
    pub reset_count: usize,
}

fn normalize_allowlisted_path(raw: &str) -> Result<&'static str, ApiError> {
    resolve_editable_builtin_seed(raw)
        .map(|seed| seed.asset_path)
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "Unknown or non-editable orchestration asset '{raw}'"
            ))
        })
}

/// Lists all 28 official orchestration assets with baseline/override metadata (`GET /api/v1/assets`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400` or `500`) on invalid `kind` filter or database failure.
pub async fn list_assets(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Query(query): Query<ListAssetsQuery>,
) -> Result<Json<ListAssetsResponse>, ApiError> {
    let filter_kind = match query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(raw) => {
            let parsed = AssetKind::parse_db(raw).ok_or_else(|| {
                ApiError::invalid_argument(format!(
                    "Unsupported asset kind '{raw}' (expected playbook, role_tasks, role_defaults, template, or images_spec)"
                ))
            })?;
            Some(parsed)
        }
    };

    let details = state
        .store()
        .list_effective_asset_details(filter_kind)
        .await
        .map_err(|e| ApiError::internal(format!("failed to list assets: {e}")))?;

    let items: Vec<AssetSummaryItem> = details.into_iter().map(AssetSummaryItem::from).collect();
    let total = items.len();
    let overridden_count = items.iter().filter(|i| i.is_overridden).count();
    let drifted_count = items.iter().filter(|i| i.base_drifted).count();

    Ok(Json(ListAssetsResponse {
        total,
        overridden_count,
        drifted_count,
        items,
    }))
}

/// Reads a single official orchestration asset with both built-in baseline and effective content
/// (`GET /api/v1/assets/{*asset_path}`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the path is not in the 28-asset allowlist or query fails.
pub async fn get_asset(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(asset_path): AxumPath<String>,
) -> Result<Json<EffectiveAssetDetail>, ApiError> {
    let canonical = normalize_allowlisted_path(&asset_path)?;
    let detail = state
        .store()
        .get_effective_asset_detail(canonical)
        .await
        .map_err(|e| ApiError::internal(format!("failed to fetch asset '{canonical}': {e}")))?
        .ok_or_else(|| ApiError::not_found(format!("Asset '{canonical}' not found")))?;
    Ok(Json(detail))
}

/// Creates or updates a single user override after passing all four static security & compilation gates
/// (`PUT /api/v1/assets/{*asset_path}`).
///
/// Validates in memory before acquiring `GlobalArtifactsRwLock::Write` to commit.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) on validation failure, unknown path, or lock conflict.
pub async fn put_asset(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(asset_path): AxumPath<String>,
    Json(req): Json<PutAssetOverrideRequest>,
) -> Result<Json<EffectiveAssetDetail>, ApiError> {
    let canonical = normalize_allowlisted_path(&asset_path)?;

    let mut pending = BTreeMap::new();
    pending.insert(canonical.to_owned(), req.content);

    // Pre-validate outside the lock to fail fast without blocking readers
    let pre_snapshot = state
        .store()
        .snapshot_effective_assets()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let validated = validate_asset_overrides_overlay(
        &pre_snapshot,
        &pending,
        AssetOverrideSource::Webui,
        req.note.trim(),
    )
    .await
    .map_err(ApiError::invalid_argument)?;

    let input = validated
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::internal("validator produced empty override output"))?;

    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write(&format!("asset:put:{canonical}"))?;

    // Re-validate against fresh snapshot under write lock if concurrent override changed state
    let locked_snapshot = state
        .store()
        .snapshot_effective_assets()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if locked_snapshot.active_overrides() != pre_snapshot.active_overrides() {
        let _ = validate_asset_overrides_overlay(
            &locked_snapshot,
            &pending,
            AssetOverrideSource::Webui,
            req.note.trim(),
        )
        .await
        .map_err(ApiError::invalid_argument)?;
    }

    let _ = state
        .store()
        .upsert_asset_override(input)
        .await
        .map_err(|e| ApiError::internal(format!("failed to persist asset override: {e}")))?;

    let detail = state
        .store()
        .get_effective_asset_detail(canonical)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found(format!("Asset '{canonical}' not found")))?;
    Ok(Json(detail))
}

/// Deletes a single override row, restoring the asset to its compiled built-in baseline
/// (`DELETE /api/v1/assets/{*asset_path}`).
///
/// Holds `GlobalArtifactsRwLock::Write` until the `SQLite` transaction commits.
///
/// # Errors
///
/// Returns [`ApiError`] (`404`, `409`, or `500`) on unknown path, lock conflict, or storage error.
pub async fn delete_asset(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(asset_path): AxumPath<String>,
) -> Result<Json<DeleteAssetOverrideResponse>, ApiError> {
    let canonical = normalize_allowlisted_path(&asset_path)?;
    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write(&format!("asset:delete:{canonical}"))?;

    let deleted = state
        .store()
        .delete_asset_override(canonical)
        .await
        .map_err(|e| ApiError::internal(format!("failed to delete asset override: {e}")))?;

    Ok(Json(DeleteAssetOverrideResponse {
        asset_path: canonical.to_owned(),
        deleted,
    }))
}

/// Atomically imports a batch of orchestration asset overrides from JSON or YAML bundle
/// (`POST /api/v1/assets/import`).
///
/// Validates the entire bundle via the 7-playbook overlay compiler before committing in a single
/// `SQLite` transaction under `GlobalArtifactsRwLock::Write`.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) on syntax/security failure, lock conflict, or storage error.
pub async fn import_assets(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ImportAssetsResponse>, ApiError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_yaml = content_type.contains("yaml") || content_type.contains("text/plain");
    let bundle: ImportAssetsBundleRequest = if is_yaml {
        let text = std::str::from_utf8(&body)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid UTF-8 YAML body: {e}")))?;
        serde_yml::from_str(text)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid YAML asset bundle: {e}")))?
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid JSON asset bundle: {e}")))?
    };

    let pre_snapshot = state
        .store()
        .snapshot_effective_assets()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let validated = validate_asset_overrides_overlay(
        &pre_snapshot,
        &bundle.assets,
        AssetOverrideSource::Import,
        bundle.note.trim(),
    )
    .await
    .map_err(ApiError::invalid_argument)?;

    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write("asset:import-batch")?;

    let locked_snapshot = state
        .store()
        .snapshot_effective_assets()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let inputs_to_commit = if locked_snapshot.active_overrides() == pre_snapshot.active_overrides()
    {
        validated
    } else {
        validate_asset_overrides_overlay(
            &locked_snapshot,
            &bundle.assets,
            AssetOverrideSource::Import,
            bundle.note.trim(),
        )
        .await
        .map_err(ApiError::invalid_argument)?
    };

    let committed = state
        .store()
        .upsert_asset_overrides_batch(inputs_to_commit)
        .await
        .map_err(|e| ApiError::internal(format!("failed to commit asset overrides batch: {e}")))?;

    let asset_paths: Vec<String> = committed.into_iter().map(|r| r.asset_path).collect();
    Ok(Json(ImportAssetsResponse {
        imported: asset_paths.len(),
        asset_paths,
    }))
}

/// Exports all effective assets (or only overridden assets via `?only_overridden=true`)
/// as JSON or YAML (`GET /api/v1/assets/export`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400` or `500`) on unsupported format or storage/serialization failure.
pub async fn export_assets(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    Query(query): Query<ExportAssetsQuery>,
) -> Result<Response, ApiError> {
    let details = state
        .store()
        .list_effective_asset_details(None)
        .await
        .map_err(|e| ApiError::internal(format!("failed to load assets for export: {e}")))?;

    let mut assets = BTreeMap::new();
    for d in details {
        if query.only_overridden && !d.is_overridden {
            continue;
        }
        assets.insert(d.asset_path, d.effective_content);
    }

    let bundle = ExportedAssetsBundle {
        rtkk_version: env!("CARGO_PKG_VERSION").to_owned(),
        only_overridden: query.only_overridden,
        assets,
    };

    let fmt = query
        .format
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("json")
        .to_ascii_lowercase();

    match fmt.as_str() {
        "json" => {
            let body = serde_json::to_string_pretty(&bundle)
                .map_err(|e| ApiError::internal(format!("failed to serialize export JSON: {e}")))?;
            let mut resp = (StatusCode::OK, body).into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            Ok(resp)
        }
        "yaml" => {
            let body = serde_yml::to_string(&bundle)
                .map_err(|e| ApiError::internal(format!("failed to serialize export YAML: {e}")))?;
            let mut resp = (StatusCode::OK, body).into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-yaml; charset=utf-8"),
            );
            Ok(resp)
        }
        other => Err(ApiError::invalid_argument(format!(
            "Unsupported export format '{other}' (expected 'json' or 'yaml')"
        ))),
    }
}

/// Clears all entries in `asset_overrides`, restoring every asset to official built-in baseline
/// (`POST /api/v1/assets/reset-all`).
///
/// Holds `GlobalArtifactsRwLock::Write` until the `SQLite` transaction commits.
///
/// # Errors
///
/// Returns [`ApiError`] (`409` or `500`) on lock conflict or database failure.
pub async fn reset_all_assets(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<ResetAllAssetsResponse>, ApiError> {
    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write("asset:reset-all")?;

    let reset_count = state
        .store()
        .reset_all_asset_overrides()
        .await
        .map_err(|e| ApiError::internal(format!("failed to reset asset overrides: {e}")))?;

    Ok(Json(ResetAllAssetsResponse { reset_count }))
}
