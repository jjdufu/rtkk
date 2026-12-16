//! Axum `/api/v1/*` route registration tree (`check_routes.py` verified against `A4`).

/// Global offline artifact cache & cluster OCI registry sync endpoints.
pub mod artifacts;
/// Official orchestration asset catalog, validated user overrides, import/export, and reset endpoints.
pub mod assets;
/// Authentication and session inspection endpoints.
pub mod auth;
/// Cluster encrypted credentials (`ssh-key`, `registry-ca`) and custom manifests endpoints.
pub mod cluster_assets;
/// Multi-cluster lifecycle, config revisions, YAML import, clone, export, rollback, validate, and probe endpoints.
pub mod clusters;
/// Cluster-scoped `Harbor` v2 project/repository/artifact and transparent mirror endpoints.
pub mod harbor;
/// Health probe and platform multi-cluster overview endpoints.
pub mod health;
/// Cluster 12-probe infrastructure health inspection and periodic monitoring endpoints.
pub mod inspections;
/// Global & cluster asynchronous job listing, cancellation, logs, and SSE stream endpoints.
pub mod jobs;
/// Official playbook catalog, outline inspection, and cluster async orchestration endpoints.
pub mod operations;
/// Cluster-scoped diskless X.509 PKI certificate and encrypted backup export endpoints.
pub mod pki;
/// Global artifact download source & pull acceleration settings endpoints.
pub mod settings;
/// Cluster-scoped live `.gtmpl`, `images.yaml`, and custom manifest rendering preview endpoint.
pub mod templates;

use crate::daemon::state::DaemonState;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, patch, post, put};
use tower_http::limit::RequestBodyLimitLayer;

/// Streaming artifact upload body limit (`4 GiB`).
const ARTIFACT_UPLOAD_BODY_LIMIT_BYTES: usize = 4 * 1024 * 1024 * 1024;

/// Builds the dedicated streaming upload router (`POST /api/v1/artifacts/upload`) with a `4 GiB` limit.
pub fn build_streaming_upload_router() -> Router<DaemonState> {
    Router::new()
        .route(
            "/api/v1/artifacts/upload",
            post(artifacts::post_artifacts_upload),
        )
        .layer(DefaultBodyLimit::max(ARTIFACT_UPLOAD_BODY_LIMIT_BYTES))
        .layer(RequestBodyLimitLayer::new(ARTIFACT_UPLOAD_BODY_LIMIT_BYTES))
}

fn build_global_routes() -> Router<DaemonState> {
    Router::new()
        .route("/api/v1/health", get(health::get_health))
        .route("/api/v1/auth/login", post(auth::post_login))
        .route("/api/v1/auth/logout", post(auth::post_logout))
        .route("/api/v1/auth/me", get(auth::get_me))
        .route("/api/v1/system/overview", get(health::get_system_overview))
        .route("/api/v1/playbooks", get(operations::list_playbooks))
        .route(
            "/api/v1/playbooks/{name}/outline",
            get(operations::get_playbook_outline),
        )
        .route(
            "/api/v1/artifacts/status",
            get(artifacts::get_artifacts_status),
        )
        .route(
            "/api/v1/artifacts/download",
            post(artifacts::post_artifacts_download),
        )
        .route(
            "/api/v1/settings/artifact-sources",
            get(settings::get_artifact_sources),
        )
        .route(
            "/api/v1/settings/artifact-sources",
            put(settings::put_artifact_sources),
        )
        .route(
            "/api/v1/settings/artifact-sources",
            delete(settings::delete_artifact_sources),
        )
        .route("/api/v1/assets", get(assets::list_assets))
        .route("/api/v1/assets/import", post(assets::import_assets))
        .route("/api/v1/assets/export", get(assets::export_assets))
        .route("/api/v1/assets/reset-all", post(assets::reset_all_assets))
        .route("/api/v1/assets/{*asset_path}", get(assets::get_asset))
        .route("/api/v1/assets/{*asset_path}", put(assets::put_asset))
        .route("/api/v1/assets/{*asset_path}", delete(assets::delete_asset))
        .route("/api/v1/jobs", get(jobs::list_jobs))
        .route("/api/v1/jobs/{id}", get(jobs::get_job))
        .route("/api/v1/jobs/{id}/events", get(jobs::stream_job_events))
        .route("/api/v1/jobs/{id}/logs", get(jobs::get_job_logs))
        .route("/api/v1/jobs/{id}/cancel", post(jobs::cancel_job))
}

fn build_cluster_config_routes() -> Router<DaemonState> {
    Router::new()
        .route("/api/v1/clusters", get(clusters::list_clusters))
        .route("/api/v1/clusters", post(clusters::create_cluster))
        .route("/api/v1/clusters/{cid}", get(clusters::get_cluster))
        .route("/api/v1/clusters/{cid}", patch(clusters::patch_cluster))
        .route("/api/v1/clusters/{cid}", delete(clusters::delete_cluster))
        .route(
            "/api/v1/clusters/{cid}/clone",
            post(clusters::clone_cluster),
        )
        .route(
            "/api/v1/clusters/{cid}/config",
            get(clusters::get_cluster_config),
        )
        .route(
            "/api/v1/clusters/{cid}/config",
            put(clusters::put_cluster_config),
        )
        .route(
            "/api/v1/clusters/{cid}/config",
            patch(clusters::patch_cluster_config),
        )
        .route(
            "/api/v1/clusters/{cid}/config",
            delete(clusters::reset_cluster_config),
        )
        .route(
            "/api/v1/clusters/{cid}/config/export",
            get(clusters::export_cluster_config),
        )
        .route(
            "/api/v1/clusters/{cid}/config/revisions",
            get(clusters::list_cluster_revisions),
        )
        .route(
            "/api/v1/clusters/{cid}/config/rollback",
            post(clusters::rollback_cluster_config),
        )
        .route(
            "/api/v1/clusters/{cid}/config/validate",
            post(clusters::validate_cluster_config),
        )
        .route(
            "/api/v1/clusters/{cid}/config/probe",
            post(clusters::probe_cluster_hosts),
        )
        .route(
            "/api/v1/clusters/{cid}/secrets/ssh-key",
            put(cluster_assets::put_ssh_key),
        )
        .route(
            "/api/v1/clusters/{cid}/secrets/ssh-key",
            delete(cluster_assets::delete_ssh_key),
        )
        .route(
            "/api/v1/clusters/{cid}/secrets/registry-ca",
            put(cluster_assets::put_registry_ca),
        )
        .route(
            "/api/v1/clusters/{cid}/secrets/registry-ca",
            delete(cluster_assets::delete_registry_ca),
        )
        .route(
            "/api/v1/clusters/{cid}/manifests",
            get(cluster_assets::list_manifests),
        )
        .route(
            "/api/v1/clusters/{cid}/manifests/{name}",
            put(cluster_assets::put_manifest),
        )
        .route(
            "/api/v1/clusters/{cid}/manifests/{name}",
            delete(cluster_assets::delete_manifest),
        )
}

fn build_cluster_runtime_routes() -> Router<DaemonState> {
    Router::new()
        .route(
            "/api/v1/clusters/{cid}/templates/render",
            post(templates::render_templates),
        )
        .route(
            "/api/v1/clusters/{cid}/registry/ping",
            post(artifacts::post_registry_ping),
        )
        .route(
            "/api/v1/clusters/{cid}/registry/pull",
            post(artifacts::post_registry_pull),
        )
        .route(
            "/api/v1/clusters/{cid}/registry/push",
            post(artifacts::post_registry_push),
        )
        .route(
            "/api/v1/clusters/{cid}/harbor/projects",
            get(harbor::list_projects),
        )
        .route(
            "/api/v1/clusters/{cid}/harbor/projects/sync",
            post(harbor::sync_projects),
        )
        .route(
            "/api/v1/clusters/{cid}/harbor/projects/{project}/repositories",
            get(harbor::list_repositories),
        )
        .route(
            "/api/v1/clusters/{cid}/harbor/projects/{project}/artifacts",
            get(harbor::list_artifacts),
        )
        .route(
            "/api/v1/clusters/{cid}/harbor/projects/{project}/artifacts",
            delete(harbor::delete_artifact),
        )
        .route(
            "/api/v1/clusters/{cid}/harbor/mirror/plan",
            post(harbor::post_mirror_plan),
        )
        .route(
            "/api/v1/clusters/{cid}/harbor/mirror/import",
            post(harbor::post_mirror_import),
        )
        .route(
            "/api/v1/clusters/{cid}/operations/run",
            post(operations::post_run_playbook),
        )
        .route(
            "/api/v1/clusters/{cid}/operations/prep-hosts",
            post(operations::post_prep_hosts),
        )
        .route("/api/v1/clusters/{cid}/jobs", get(jobs::list_cluster_jobs))
        .route(
            "/api/v1/clusters/{cid}/inspections/run",
            post(inspections::run_inspection),
        )
        .route(
            "/api/v1/clusters/{cid}/inspections/latest",
            get(inspections::get_latest_inspection),
        )
        .route(
            "/api/v1/clusters/{cid}/inspections",
            get(inspections::list_inspections),
        )
        .route(
            "/api/v1/clusters/{cid}/monitoring",
            patch(inspections::patch_monitoring),
        )
        .route(
            "/api/v1/clusters/{cid}/pki/certificates",
            get(pki::list_certificates),
        )
        .route(
            "/api/v1/clusters/{cid}/pki/live",
            get(pki::inspect_live_cluster_certificates),
        )
        .route(
            "/api/v1/clusters/{cid}/pki/generate",
            post(pki::post_generate_certificate),
        )
        .route(
            "/api/v1/clusters/{cid}/pki/verify",
            post(pki::post_verify_certificate),
        )
        .route("/api/v1/clusters/{cid}/backups", get(pki::list_backups))
        .route(
            "/api/v1/clusters/{cid}/backups/archive",
            get(pki::download_backups_archive),
        )
        .route(
            "/api/v1/clusters/{cid}/backups/kubeconfig",
            get(pki::download_backup_kubeconfig),
        )
}

/// Builds the `/api/v1/*` [`Router`] containing all platform global and multi-cluster endpoints.
pub fn build_api_router() -> Router<DaemonState> {
    Router::new()
        .merge(build_global_routes())
        .merge(build_cluster_config_routes())
        .merge(build_cluster_runtime_routes())
}
