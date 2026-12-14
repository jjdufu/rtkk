//! Background periodic infrastructure inspection scheduler with write-lock avoidance.

use crate::db::models::InspectionTrigger;
use crate::db::writer::now_unix_ms;
use crate::monitor::MonitorEngine;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

const SCHEDULER_TICK_SECS: u64 = 30;
const MIN_MONITOR_INTERVAL_S: i64 = 300;

/// Background periodic inspection scheduler that automatically skips busy/mutating clusters.
#[derive(Debug, Clone)]
pub struct MonitorScheduler {
    engine: Arc<MonitorEngine>,
}

impl MonitorScheduler {
    /// Creates a new [`MonitorScheduler`] wrapping `engine`.
    #[must_use]
    pub const fn new(engine: Arc<MonitorEngine>) -> Self {
        Self { engine }
    }

    /// Runs a single scan cycle across all clusters, returning the number of clusters inspected.
    ///
    /// Clusters with `monitor_enabled == false`, `configured == false`, interval not yet elapsed,
    /// or an active `ClusterLock` / `InspectRunning` lock are silently skipped.
    pub async fn run_single_tick(&self) -> usize {
        let Ok(now_ms) = now_unix_ms() else {
            return 0;
        };
        let Ok(clusters) = self.engine.store().list_clusters().await else {
            return 0;
        };

        let mut inspected = 0_usize;
        for cluster in clusters {
            if !cluster.monitor_enabled || !cluster.configured {
                continue;
            }
            let period_secs = cluster.monitor_interval_s.max(MIN_MONITOR_INTERVAL_S);
            let period_millis = period_secs.saturating_mul(1000);
            if let Some(last_ms) = cluster.last_inspected_ms
                && now_ms.saturating_sub(last_ms) < period_millis
            {
                continue;
            }
            if self.engine.jobs().is_cluster_busy_for_monitor(&cluster.id) {
                tracing::debug!(
                    cluster_id = %cluster.id,
                    "skipping scheduled inspection while cluster write lock is held"
                );
                continue;
            }
            if self
                .engine
                .inspect_cluster(&cluster.id, InspectionTrigger::Scheduled)
                .await
                .is_ok()
            {
                inspected += 1;
            }
        }
        inspected
    }

    /// Spawns the `30s` periodic background monitor loop until `shutdown_rx` signals `true`.
    #[must_use]
    pub fn spawn(self, mut shutdown_rx: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(SCHEDULER_TICK_SECS));
            let _ = ticker.tick().await;
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let _ = self.run_single_tick().await;
                    }
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                }
            }
        })
    }
}
