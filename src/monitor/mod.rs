//! Infrastructure health monitoring facade, 12-probe orchestration, and write-lock avoidance.

pub mod probes;
pub mod scheduler;
pub mod scoring;

use crate::daemon::jobs::JobManager;
use crate::daemon::state::ApiError;
use crate::db::SqliteStore;
use crate::db::models::{CreateInspectionInput, InspectionRecord, InspectionTrigger};
use crate::inventory::load_inventory_from_cluster_store;
use crate::monitor::probes::{ConnectorProbeRunner, ProbeRunner, run_all_twelve_probes};
use crate::monitor::scoring::evaluate_findings;
use std::sync::Arc;
use std::time::Instant;

/// Orchestrates on-demand, post-operation baseline, and scheduled 12-probe cluster inspections.
pub struct MonitorEngine {
    store: Arc<SqliteStore>,
    jobs: Arc<JobManager>,
    runner: Arc<dyn ProbeRunner>,
}

impl std::fmt::Debug for MonitorEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonitorEngine").finish_non_exhaustive()
    }
}

impl MonitorEngine {
    /// Creates a production [`MonitorEngine`] using [`ConnectorProbeRunner`].
    #[must_use]
    pub fn new(store: Arc<SqliteStore>, jobs: Arc<JobManager>) -> Arc<Self> {
        Self::with_runner(store, jobs, Arc::new(ConnectorProbeRunner))
    }

    /// Creates a [`MonitorEngine`] with a custom [`ProbeRunner`] (for deterministic testing).
    #[must_use]
    pub fn with_runner(
        store: Arc<SqliteStore>,
        jobs: Arc<JobManager>,
        runner: Arc<dyn ProbeRunner>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            jobs,
            runner,
        })
    }

    /// Returns the backing [`SqliteStore`].
    #[must_use]
    pub fn store(&self) -> &Arc<SqliteStore> {
        &self.store
    }

    /// Returns the shared [`JobManager`].
    #[must_use]
    pub fn jobs(&self) -> &Arc<JobManager> {
        &self.jobs
    }

    /// Runs a full 12-probe read-only inspection on `cluster_id` and persists the report.
    ///
    /// Acquires `InspectLockGuard` (rejecting with `409 CONFLICT_ACTIVE_JOB` if a mutating
    /// `ClusterLock(cid)` or concurrent inspection is active).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`404`, `400`, `409`, or `500`) if the cluster does not exist,
    /// is unconfigured, is currently write-locked, or persistence fails.
    pub async fn inspect_cluster(
        &self,
        cluster_id: &str,
        trigger: InspectionTrigger,
    ) -> Result<InspectionRecord, ApiError> {
        let cluster = self
            .store
            .get_cluster(cluster_id)
            .await
            .map_err(|e| ApiError::internal(format!("failed to load cluster: {e}")))?
            .ok_or_else(|| ApiError::not_found(format!("Cluster '{cluster_id}' not found")))?;

        if !cluster.configured {
            return Err(ApiError::invalid_argument(format!(
                "Cluster '{}' is not configured yet",
                cluster.name
            )));
        }

        let _inspect_guard = self.jobs.try_begin_inspect(cluster_id)?;

        let started = Instant::now();
        let loaded = load_inventory_from_cluster_store(&self.store, cluster_id, &[])
            .await
            .map_err(|e| ApiError::invalid_argument(format!("invalid cluster config: {e}")))?;

        let (findings, total_hosts, unreachable_hosts) =
            run_all_twelve_probes(&self.store, cluster_id, &loaded, &self.runner).await;
        let eval = evaluate_findings(findings, total_hosts, unreachable_hosts);

        let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        let summary_json = serde_json::to_value(&eval.summary)
            .map_err(|e| ApiError::internal(format!("failed to serialize summary: {e}")))?;
        let findings_json = serde_json::to_value(&eval.findings)
            .map_err(|e| ApiError::internal(format!("failed to serialize findings: {e}")))?;

        self.store
            .create_inspection(CreateInspectionInput {
                cluster_id: cluster_id.to_owned(),
                trigger_source: trigger,
                status: eval.status,
                score: eval.score,
                summary_json,
                findings_json,
                duration_ms,
            })
            .await
            .map_err(|e| ApiError::internal(format!("failed to save inspection report: {e}")))
    }

    /// Asynchronously triggers a post-operation baseline inspection (`PostDeploy` / `PostHarden`)
    /// after a mutating job completes and releases `ClusterLock(cid)`.
    pub fn trigger_post_operation_baseline(
        self: &Arc<Self>,
        cluster_id: String,
        trigger: InspectionTrigger,
    ) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(err) = engine.inspect_cluster(&cluster_id, trigger).await {
                tracing::debug!(
                    cluster_id = %cluster_id,
                    error = ?err,
                    "post-operation baseline inspection skipped or failed"
                );
            }
        });
    }
}
