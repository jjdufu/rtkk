//! Cluster-scoped encrypted credentials (`secrets/ssh-key`, `secrets/registry-ca`) and custom
//! Kubernetes manifests (`manifests`, `manifests/{name}`) stored exclusively in `SQLite`.

use crate::daemon::auth::RequireAuth;
use crate::daemon::routes::clusters::ensure_cluster_exists;
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::models::{ClusterManifestRecord, UpsertManifestInput};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};

/// JSON request payload for `PUT /api/v1/clusters/{cid}/secrets/ssh-key`.
#[derive(Debug, Deserialize)]
struct PutSshKeyPayload {
    private_key_pem: String,
    #[serde(default)]
    passphrase: Option<String>,
}

/// Response returned by `PUT /api/v1/clusters/{cid}/secrets/ssh-key`.
#[derive(Debug, Serialize)]
pub struct PutSshKeyResponse {
    /// Always `true` when encrypted and stored in `SQLite`.
    pub saved: bool,
    /// 12-hex-character `SHA-256` fingerprint of the stored SSH private key.
    pub fingerprint: String,
    /// Whether an optional private key passphrase is also stored.
    pub has_passphrase: bool,
}

/// Response returned by `DELETE /api/v1/clusters/{cid}/secrets/{ssh-key,registry-ca}`.
#[derive(Debug, Serialize)]
pub struct DeleteSecretResponse {
    /// Always `true` when deleted (or already absent).
    pub deleted: bool,
    /// Logical secret group name (`"ssh_private_key"` or `"registry_ca_crt"`).
    pub secret: &'static str,
}

/// JSON wrapper optionally accepted by `PUT /api/v1/clusters/{cid}/secrets/registry-ca`.
#[derive(Debug, Deserialize)]
struct PutRegistryCaJson {
    ca_cert_pem: String,
}

/// Response returned by `PUT /api/v1/clusters/{cid}/secrets/registry-ca`.
#[derive(Debug, Serialize)]
pub struct PutRegistryCaResponse {
    /// Always `true` when encrypted and stored in `SQLite`.
    pub saved: bool,
    /// 12-hex-character `SHA-256` fingerprint of the stored CA certificate `PEM`.
    pub fingerprint: String,
}

/// Response returned by `GET /api/v1/clusters/{cid}/manifests`.
#[derive(Debug, Serialize)]
pub struct ListManifestsResponse {
    /// Custom manifests ordered by `(apply_order ASC, name ASC)`.
    pub items: Vec<ClusterManifestRecord>,
}

/// Request body for `PUT /api/v1/clusters/{cid}/manifests/{name}`.
#[derive(Debug, Deserialize)]
pub struct PutManifestRequest {
    /// Raw `YAML` or `gtmpl` manifest text.
    pub content: String,
    /// Render through `gtmpl` before applying when `true`.
    #[serde(default)]
    pub is_template: bool,
    /// Include in `deploy` / `templates/render` when `true` (default `true`).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Deterministic application order (default `100`).
    #[serde(default = "default_apply_order")]
    pub apply_order: i64,
}

const fn default_true() -> bool {
    true
}

const fn default_apply_order() -> i64 {
    100
}

/// Response returned by `DELETE /api/v1/clusters/{cid}/manifests/{name}`.
#[derive(Debug, Serialize)]
pub struct DeleteManifestResponse {
    /// Manifest name that was removed.
    pub name: String,
    /// Whether a manifest row existed and was deleted.
    pub deleted: bool,
}

fn validate_manifest_name(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(ApiError::invalid_argument(
            "Manifest name must be 1..=128 characters",
        ));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err(ApiError::invalid_argument(
            "Manifest name cannot contain path separators or '..'",
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ApiError::invalid_argument(
            "Manifest name may only contain ASCII letters, digits, '-', '_', or '.'",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Encrypts and stores a cluster's SSH private key `PEM` and optional passphrase in `SQLite`
/// (`PUT /api/v1/clusters/{cid}/secrets/ssh-key`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) if the PEM is invalid, cluster is missing, or locked.
pub async fn put_ssh_key(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PutSshKeyResponse>, ApiError> {
    let _lock = state.jobs().try_acquire_cluster_lock(&cid, "put_ssh_key")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;

    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"));

    let (pem, passphrase) = if is_json {
        let payload: PutSshKeyPayload = serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid JSON payload: {e}")))?;
        (payload.private_key_pem, payload.passphrase)
    } else {
        let raw = std::str::from_utf8(&body)
            .map_err(|e| ApiError::invalid_argument(format!("SSH key must be UTF-8 PEM: {e}")))?;
        (raw.to_owned(), None)
    };

    let trimmed = pem.trim();
    if !trimmed.contains("BEGIN") || !trimmed.contains("PRIVATE KEY") {
        return Err(ApiError::invalid_argument(
            "Payload does not appear to be a valid PEM private key",
        ));
    }
    let normalized = format!("{trimmed}\n");
    state
        .store()
        .upsert_secret(&cid, "ssh_private_key", normalized.as_bytes().to_vec())
        .await
        .map_err(|e| ApiError::internal(format!("failed to encrypt SSH key: {e}")))?;

    let has_passphrase = match passphrase.as_deref() {
        Some(p) if !p.is_empty() => {
            state
                .store()
                .upsert_secret(&cid, "ssh_private_key_passphrase", p.as_bytes().to_vec())
                .await
                .map_err(|e| ApiError::internal(format!("failed to encrypt passphrase: {e}")))?;
            true
        }
        Some(_) => {
            let _ = state
                .store()
                .delete_secret(&cid, "ssh_private_key_passphrase")
                .await;
            false
        }
        None => false,
    };

    let fps = state
        .store()
        .secret_fingerprints(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let fingerprint = fps.get("ssh_private_key").cloned().unwrap_or_default();

    Ok(Json(PutSshKeyResponse {
        saved: true,
        fingerprint,
        has_passphrase,
    }))
}

/// Removes a cluster's managed SSH private key and passphrase (`DELETE /api/v1/clusters/{cid}/secrets/ssh-key`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404`, `409`, or `500`) if the cluster is missing or locked.
pub async fn delete_ssh_key(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<DeleteSecretResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "delete_ssh_key")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let _ = state.store().delete_secret(&cid, "ssh_private_key").await;
    let _ = state
        .store()
        .delete_secret(&cid, "ssh_private_key_passphrase")
        .await;
    Ok(Json(DeleteSecretResponse {
        deleted: true,
        secret: "ssh_private_key",
    }))
}

/// Encrypts and stores a cluster's private registry CA certificate `PEM` (`PUT /api/v1/clusters/{cid}/secrets/registry-ca`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) if the PEM is invalid, cluster is missing, or locked.
pub async fn put_registry_ca(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PutRegistryCaResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "put_registry_ca")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;

    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"));

    let pem = if is_json {
        let payload: PutRegistryCaJson = serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid JSON payload: {e}")))?;
        payload.ca_cert_pem
    } else {
        std::str::from_utf8(&body)
            .map_err(|e| ApiError::invalid_argument(format!("CA cert must be UTF-8 PEM: {e}")))?
            .to_owned()
    };

    let trimmed = pem.trim();
    if !trimmed.contains("BEGIN CERTIFICATE") {
        return Err(ApiError::invalid_argument(
            "Payload does not appear to be a valid X.509 PEM certificate",
        ));
    }
    let normalized = format!("{trimmed}\n");
    state
        .store()
        .upsert_secret(&cid, "registry_ca_crt", normalized.as_bytes().to_vec())
        .await
        .map_err(|e| ApiError::internal(format!("failed to encrypt registry CA: {e}")))?;

    let fps = state
        .store()
        .secret_fingerprints(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let fingerprint = fps.get("registry_ca_crt").cloned().unwrap_or_default();

    Ok(Json(PutRegistryCaResponse {
        saved: true,
        fingerprint,
    }))
}

/// Removes a cluster's managed private registry CA certificate (`DELETE /api/v1/clusters/{cid}/secrets/registry-ca`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404`, `409`, or `500`) if the cluster is missing or locked.
pub async fn delete_registry_ca(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<DeleteSecretResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "delete_registry_ca")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let _ = state.store().delete_secret(&cid, "registry_ca_crt").await;
    Ok(Json(DeleteSecretResponse {
        deleted: true,
        secret: "registry_ca_crt",
    }))
}

/// Lists all custom manifests configured for a cluster (`GET /api/v1/clusters/{cid}/manifests`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster does not exist.
pub async fn list_manifests(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<ListManifestsResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let items = state
        .store()
        .list_manifests(&cid, false)
        .await
        .map_err(|e| ApiError::internal(format!("failed to list manifests: {e}")))?;
    Ok(Json(ListManifestsResponse { items }))
}

/// Creates or updates a named custom manifest for a cluster (`PUT /api/v1/clusters/{cid}/manifests/{name}`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) on invalid name/content or active lock conflict.
pub async fn put_manifest(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath((cid, name)): AxumPath<(String, String)>,
    Json(req): Json<PutManifestRequest>,
) -> Result<Json<ClusterManifestRecord>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "put_manifest")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let valid_name = validate_manifest_name(&name)?;
    if req.content.trim().is_empty() {
        return Err(ApiError::invalid_argument(
            "Manifest content cannot be empty",
        ));
    }

    let record = state
        .store()
        .upsert_manifest(UpsertManifestInput {
            cluster_id: cid,
            name: valid_name,
            content: req.content,
            is_template: req.is_template,
            enabled: req.enabled,
            apply_order: req.apply_order,
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to save manifest: {e}")))?;
    Ok(Json(record))
}

/// Deletes a named custom manifest from a cluster (`DELETE /api/v1/clusters/{cid}/manifests/{name}`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) on invalid name, missing cluster, or lock conflict.
pub async fn delete_manifest(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath((cid, name)): AxumPath<(String, String)>,
) -> Result<Json<DeleteManifestResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "delete_manifest")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let valid_name = validate_manifest_name(&name)?;
    let deleted = state
        .store()
        .delete_manifest(&cid, &valid_name)
        .await
        .map_err(|e| ApiError::internal(format!("failed to delete manifest: {e}")))?;
    Ok(Json(DeleteManifestResponse {
        name: valid_name,
        deleted,
    }))
}
