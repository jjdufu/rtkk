//! Health probe (`GET /api/v1/health`) and platform multi-cluster overview (`GET /api/v1/system/overview`).

use crate::daemon::auth::RequireAuth;
use crate::daemon::jobs::{ArtifactsLockSnapshot, JobSummary};
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::models::{ClusterRecord, ClusterStatus, SystemOverviewStats};
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use std::path::Path;

/// Public health response returned by `GET /api/v1/health`.
#[derive(Debug, Serialize)]
pub struct HealthResponse {
    /// Service readiness label (`"ok"`).
    pub status: &'static str,
    /// `Cargo.toml` crate version.
    pub version: &'static str,
    /// Process uptime in whole seconds.
    pub uptime_secs: u64,
}

/// Public liveness and readiness probe handler.
pub async fn get_health(State(state): State<DaemonState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        uptime_secs: state.uptime_secs(),
    })
}

/// Per-status counts across all managed clusters.
#[derive(Debug, Default, Serialize)]
pub struct ClusterStatusCounts {
    /// Clusters in `draft` state.
    pub draft: usize,
    /// Clusters in `configured` state.
    pub configured: usize,
    /// Clusters in `running` state.
    pub running: usize,
    /// Clusters in `healthy` state.
    pub healthy: usize,
    /// Clusters in `degraded` state.
    pub degraded: usize,
    /// Clusters in `error` state.
    pub error: usize,
}

/// Shared `<data_dir>/downloads/` artifact readiness summary.
#[derive(Debug, Default, Serialize)]
pub struct SharedDownloadsSummary {
    /// Ready core binaries under `<data_dir>/downloads/bin`.
    pub binaries_ready: usize,
    /// Expected core binary count (`5`).
    pub binaries_total: usize,
    /// Ready core archives under `<data_dir>/downloads/tar`.
    pub archives_ready: usize,
    /// Expected core archive count (`5`).
    pub archives_total: usize,
    /// Whether `debian13-deps.tar.gz` is present.
    pub debs_bundle_ready: bool,
    /// Ready `.tar` image archives under `<data_dir>/downloads/images`.
    pub images_ready: usize,
    /// Total byte size across cached files in `<data_dir>/downloads/`.
    pub total_bytes: u64,
}

/// Authenticated platform overview response returned by `GET /api/v1/system/overview`.
#[derive(Debug, Serialize)]
pub struct SystemOverviewResponse {
    /// Canonicalized or configured `<data_dir>` path.
    pub data_dir: String,
    /// Total managed cluster count.
    pub clusters_total: usize,
    /// Per-health-state cluster counts.
    pub status_counts: ClusterStatusCounts,
    /// Number of currently active cluster-scoped jobs.
    pub active_cluster_jobs: usize,
    /// Number of currently active global-scoped jobs.
    pub active_global_jobs: usize,
    /// Current `GlobalArtifactsRwLock` state.
    pub artifacts_lock: ArtifactsLockSnapshot,
    /// Shared `<data_dir>/downloads/` cache summary.
    pub downloads: SharedDownloadsSummary,
    /// Aggregate `SQLite` platform counters.
    pub stats: SystemOverviewStats,
    /// Managed cluster records (ordered by update recency).
    pub clusters: Vec<ClusterRecord>,
    /// Up to 10 most recent platform jobs.
    pub recent_jobs: Vec<JobSummary>,
}

use serde_json::Value;

fn scan_dir_stats(dir: &Path, ext: Option<&str>) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let (c, b) = scan_dir_stats(&p, ext);
            count = count.saturating_add(c);
            bytes = bytes.saturating_add(b);
        } else if p.is_file() {
            let matched = match ext {
                None => true,
                Some(wanted) => p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(wanted)),
            };
            if matched {
                count = count.saturating_add(1);
                if let Ok(meta) = std::fs::metadata(&p) {
                    bytes = bytes.saturating_add(meta.len());
                }
            }
        }
    }
    (count, bytes)
}

fn scan_shared_downloads(
    downloads_dir: &Path,
    ref_doc: Option<&Value>,
    images_yaml: Option<&str>,
) -> SharedDownloadsSummary {
    let mut summary = SharedDownloadsSummary::default();
    if let Some(doc) = ref_doc {
        let mut art_summary = super::artifacts::ArtifactsSummary::default();
        let _ = super::artifacts::scan_binaries_and_archives(
            downloads_dir,
            doc.get("vars"),
            &mut art_summary,
        );
        if let Some(yaml) = images_yaml {
            let _ = super::artifacts::scan_images_against_doc(
                downloads_dir,
                doc,
                yaml,
                &mut art_summary,
            );
        }
        summary.binaries_ready = art_summary.binaries_ready;
        summary.binaries_total = art_summary.binaries_total;
        summary.archives_ready = art_summary.archives_ready;
        summary.archives_total = art_summary.archives_total;
        summary.debs_bundle_ready = art_summary.debs_bundle_ready;
        summary.images_ready = art_summary.images_ready;
    }

    let (_, total_bytes) = scan_dir_stats(downloads_dir, None);
    summary.total_bytes = total_bytes;
    summary
}

/// Authenticated platform multi-cluster overview handler (`GET /api/v1/system/overview`).
///
/// # Errors
///
/// Returns [`ApiError::internal`] if querying `SQLite` fails.
pub async fn get_system_overview(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<SystemOverviewResponse>, ApiError> {
    let clusters = state
        .store()
        .list_clusters()
        .await
        .map_err(|e| ApiError::internal(format!("failed to list clusters: {e}")))?;
    let overview_stats = state
        .store()
        .system_overview_stats()
        .await
        .map_err(|e| ApiError::internal(format!("failed to query overview stats: {e}")))?;

    let mut status_counts = ClusterStatusCounts::default();
    for c in &clusters {
        match c.status {
            ClusterStatus::Draft => status_counts.draft = status_counts.draft.saturating_add(1),
            ClusterStatus::Configured => {
                status_counts.configured = status_counts.configured.saturating_add(1);
            }
            ClusterStatus::Running => {
                status_counts.running = status_counts.running.saturating_add(1);
            }
            ClusterStatus::Healthy => {
                status_counts.healthy = status_counts.healthy.saturating_add(1);
            }
            ClusterStatus::Degraded => {
                status_counts.degraded = status_counts.degraded.saturating_add(1);
            }
            ClusterStatus::Error => status_counts.error = status_counts.error.saturating_add(1),
        }
    }

    let ref_doc = super::artifacts::load_reference_context(state.store(), None)
        .await
        .ok()
        .and_then(|ctx| ctx.doc);
    let images_yaml = if ref_doc.is_some() {
        state
            .store()
            .get_effective_asset_by_path("specs/images.yaml")
            .await
            .ok()
            .flatten()
            .map(|a| a.content)
    } else {
        None
    };
    let downloads_dir = state.store().layout().downloads_dir();
    let downloads = tokio::task::spawn_blocking(move || {
        scan_shared_downloads(&downloads_dir, ref_doc.as_ref(), images_yaml.as_deref())
    })
    .await
    .unwrap_or_default();

    let (recent_jobs, _) = state
        .jobs()
        .list_jobs_unified(None, None, None, 10, None)
        .await?;

    let data_dir = std::fs::canonicalize(state.data_dir())
        .unwrap_or_else(|_| state.data_dir().to_path_buf())
        .to_string_lossy()
        .into_owned();

    let active_cluster_jobs = usize::try_from(overview_stats.active_cluster_jobs).unwrap_or(0);
    let active_global_jobs = usize::try_from(overview_stats.active_global_jobs).unwrap_or(0);

    Ok(Json(SystemOverviewResponse {
        data_dir,
        clusters_total: clusters.len(),
        status_counts,
        active_cluster_jobs,
        active_global_jobs,
        artifacts_lock: state.jobs().artifacts_lock_snapshot(),
        downloads,
        stats: overview_stats,
        clusters,
        recent_jobs,
    }))
}
