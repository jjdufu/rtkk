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

const CORE_BINARIES: &[&str] = &["kubeadm", "kubelet", "kubectl", "runc", "helm"];
const CORE_ARCHIVES: &[&str] = &[
    "containerd.tar.gz",
    "etcd.tar.gz",
    "cni-plugins.tgz",
    "helm.tar.gz",
    "cilium-chart.tgz",
];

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

fn scan_shared_downloads(downloads_dir: &Path) -> SharedDownloadsSummary {
    let mut summary = SharedDownloadsSummary {
        binaries_total: CORE_BINARIES.len(),
        archives_total: CORE_ARCHIVES.len(),
        ..SharedDownloadsSummary::default()
    };

    let bin_dir = downloads_dir.join("bin");
    for bin in CORE_BINARIES {
        if let Ok(meta) = std::fs::metadata(bin_dir.join(bin))
            && meta.is_file()
        {
            summary.binaries_ready = summary.binaries_ready.saturating_add(1);
            summary.total_bytes = summary.total_bytes.saturating_add(meta.len());
        }
    }

    let tar_dir = downloads_dir.join("tar");
    for arc in CORE_ARCHIVES {
        if let Ok(meta) = std::fs::metadata(tar_dir.join(arc))
            && meta.is_file()
        {
            summary.archives_ready = summary.archives_ready.saturating_add(1);
            summary.total_bytes = summary.total_bytes.saturating_add(meta.len());
        }
    }
    if let Ok(meta) = std::fs::metadata(tar_dir.join("debian13-deps.tar.gz"))
        && meta.is_file()
    {
        summary.debs_bundle_ready = true;
        summary.total_bytes = summary.total_bytes.saturating_add(meta.len());
    }

    let (img_count, img_bytes) = scan_dir_stats(&downloads_dir.join("images"), Some("tar"));
    summary.images_ready = img_count;
    summary.total_bytes = summary.total_bytes.saturating_add(img_bytes);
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

    let downloads_dir = state.store().layout().downloads_dir();
    let downloads = tokio::task::spawn_blocking(move || scan_shared_downloads(&downloads_dir))
        .await
        .unwrap_or_default();

    let (recent_jobs, _) = state.jobs().list_jobs(10, None);
    let recent_jobs = if recent_jobs.is_empty() {
        state
            .jobs()
            .list_jobs_persisted(None, None, None, 10, None)
            .await?
    } else {
        recent_jobs
    };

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
