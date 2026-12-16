//! Scoped two-tier concurrency locks (`ClusterLock` + `GlobalArtifactsRwLock`),
//! cooperative cancellation, and `SQLite`-backed job/event persistence.

use crate::daemon::state::ApiError;
use crate::db::SqliteStore;
use crate::db::models::{
    ConcurrencyClass as DbConcurrencyClass, CreateJobInput, FinishJobInput, JobEventRecord,
    JobRecord as DbJobRecord, JobScope, JobStatus as DbJobStatus,
};
use crate::logging::{EventSink, ExecutionEvent, with_event_sink};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{Notify, broadcast};

/// Lifecycle state of an asynchronous Daemon job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Accepted and queued for execution.
    Queued,
    /// Currently running in background Tokio task.
    Running,
    /// Completed with zero unignored errors.
    Succeeded,
    /// Terminated with error.
    Failed,
    /// Aborted via cooperative cancellation request.
    Cancelled,
}

impl JobStatus {
    /// Returns `true` if this job has reached a final state.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    const fn to_db(self) -> DbJobStatus {
        match self {
            Self::Queued | Self::Running => DbJobStatus::Running,
            Self::Succeeded => DbJobStatus::Succeeded,
            Self::Failed => DbJobStatus::Failed,
            Self::Cancelled => DbJobStatus::Cancelled,
        }
    }

    const fn from_db(status: DbJobStatus) -> Self {
        match status {
            DbJobStatus::Running => Self::Running,
            DbJobStatus::Succeeded => Self::Succeeded,
            DbJobStatus::Failed => Self::Failed,
            DbJobStatus::Cancelled => Self::Cancelled,
        }
    }
}

/// Concurrency mutex classification for Daemon jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobConcurrencyClass {
    /// Acquires scoped write lock (`409` on contention).
    Mutating,
    /// Runs concurrently without acquiring exclusive mutation locks.
    Readonly,
}

impl JobConcurrencyClass {
    const fn to_db(self) -> DbConcurrencyClass {
        match self {
            Self::Mutating => DbConcurrencyClass::Mutating,
            Self::Readonly => DbConcurrencyClass::Readonly,
        }
    }

    const fn from_db(cc: DbConcurrencyClass) -> Self {
        match cc {
            DbConcurrencyClass::Mutating => Self::Mutating,
            DbConcurrencyClass::Readonly => Self::Readonly,
        }
    }
}

/// Two-tier non-blocking lock acquisition plan for an asynchronous job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobLockPlan {
    /// No concurrency lock required.
    None,
    /// Exclusive write lock on a single cluster (`ClusterLock(cid)`).
    ClusterExclusive(String),
    /// Exclusive write lock on a single cluster plus shared read lock on `<data_dir>/downloads/`.
    ClusterExclusiveAndArtifactsRead(String),
    /// Exclusive write lock on `<data_dir>/downloads/`.
    GlobalArtifactsExclusive,
}

/// Parameters for launching a cluster-scoped or global-scoped asynchronous job.
#[derive(Debug, Clone)]
pub struct SpawnScopedJobSpec {
    /// Execution scope (`Cluster` or `Global`).
    pub scope: JobScope,
    /// Owning cluster identifier (`Some` when `scope == JobScope::Cluster`).
    pub cluster_id: Option<String>,
    /// Logical operation kind (e.g. `deploy`, `harden`, `artifacts_download`).
    pub kind: String,
    /// Concise human-readable title.
    pub title: String,
    /// Concurrency classification.
    pub concurrency_class: JobConcurrencyClass,
    /// Two-tier lock plan enforced immediately on submission.
    pub lock_plan: JobLockPlan,
    /// Serialized request parameters stored in `jobs.params_json`.
    pub params_json: Value,
}

/// Per-host task outcome counters aggregated during a job.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HostJobStats {
    /// Succeeded unchanged tasks.
    pub ok: u32,
    /// Succeeded changed tasks.
    pub changed: u32,
    /// Failed tasks.
    pub failed: u32,
    /// Skipped tasks.
    pub skipped: u32,
}

/// Summary metadata for a running or historical job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSummary {
    /// Unique monotonic job identifier (`job_<ms>_<rand>`).
    pub id: String,
    /// Execution scope (`cluster` or `global`).
    #[serde(default = "default_global_scope")]
    pub scope: JobScope,
    /// Owning cluster identifier when `scope == JobScope::Cluster`.
    #[serde(default)]
    pub cluster_id: Option<String>,
    /// Logical operation category (`"deploy"`, `"harden"`, `"artifacts_download"`, etc.).
    pub kind: String,
    /// Concise human-readable title.
    pub title: String,
    /// Concurrency mutex class.
    pub concurrency_class: JobConcurrencyClass,
    /// Current lifecycle status.
    pub status: JobStatus,
    /// Creation epoch timestamp in milliseconds.
    pub created_at_ms: u64,
    /// Execution start epoch timestamp in milliseconds.
    pub started_at_ms: Option<u64>,
    /// Completion epoch timestamp in milliseconds.
    pub finished_at_ms: Option<u64>,
    /// Terminal error summary if failed or cancelled.
    pub error: Option<String>,
}

const fn default_global_scope() -> JobScope {
    JobScope::Global
}

/// Detailed job metadata including per-host execution statistics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobDetail {
    /// Embedded summary fields.
    #[serde(flatten)]
    pub summary: JobSummary,
    /// Per-host outcome counters.
    pub host_stats: HashMap<String, HostJobStats>,
}

/// Single sequenced execution event persisted in `SQLite` `job_events` and replayed over SSE.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequencedExecutionEvent {
    /// 1-based monotonic sequence number within this job.
    pub seq: u64,
    /// Emission UTC timestamp in milliseconds.
    pub ts_ms: u64,
    /// Underlying structured execution event.
    pub event: ExecutionEvent,
}

/// Frame broadcast over in-memory live SSE channels.
#[derive(Debug, Clone)]
pub enum LiveJobFrame {
    /// Structured execution telemetry frame.
    Execution(SequencedExecutionEvent),
    /// Terminal job state transition frame.
    State {
        /// Sequence number immediately following all execution events.
        seq: u64,
        /// UTC timestamp in milliseconds.
        ts_ms: u64,
        /// Final job status.
        status: JobStatus,
        /// Optional failure message.
        error: Option<String>,
    },
}

/// Cooperative cancellation token shared with a running job task.
#[derive(Debug, Default)]
pub struct JobCancelHandle {
    cancelled: AtomicBool,
    notify: Notify,
}

impl JobCancelHandle {
    /// Signals cancellation to all waiters.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    /// Returns `true` if cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Resolves as soon as cancellation is requested.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

#[derive(Debug, Default)]
struct ScopeLocks {
    cluster_locks: HashMap<String, String>,
    artifacts_writer: Option<String>,
    artifacts_readers: HashMap<String, usize>,
    inspecting_clusters: HashSet<String>,
}

impl ScopeLocks {
    fn try_acquire_cluster(&mut self, cluster_id: &str, holder: &str) -> Result<(), ApiError> {
        if let Some(active) = self.cluster_locks.get(cluster_id) {
            return Err(ApiError::conflict_active_job(active));
        }
        self.cluster_locks
            .insert(cluster_id.to_owned(), holder.to_owned());
        Ok(())
    }

    fn release_cluster(&mut self, cluster_id: &str, holder: &str) {
        if self
            .cluster_locks
            .get(cluster_id)
            .is_some_and(|h| h == holder)
        {
            self.cluster_locks.remove(cluster_id);
        }
    }

    fn try_acquire_artifacts_read(&mut self, holder: &str) -> Result<(), ApiError> {
        if let Some(ref writer) = self.artifacts_writer {
            return Err(ApiError::conflict_active_job(writer));
        }
        let entry = self.artifacts_readers.entry(holder.to_owned()).or_insert(0);
        *entry = entry.saturating_add(1);
        Ok(())
    }

    fn release_artifacts_read(&mut self, holder: &str) {
        if let Some(count) = self.artifacts_readers.get_mut(holder) {
            if *count <= 1 {
                self.artifacts_readers.remove(holder);
            } else {
                *count -= 1;
            }
        }
    }

    fn try_acquire_artifacts_write(&mut self, holder: &str) -> Result<(), ApiError> {
        if let Some(ref writer) = self.artifacts_writer {
            return Err(ApiError::conflict_active_job(writer));
        }
        if let Some(reader) = self.artifacts_readers.keys().next() {
            return Err(ApiError::conflict_active_job(reader));
        }
        self.artifacts_writer = Some(holder.to_owned());
        Ok(())
    }

    fn release_artifacts_write(&mut self, holder: &str) {
        if self.artifacts_writer.as_deref() == Some(holder) {
            self.artifacts_writer = None;
        }
    }

    fn try_acquire_plan(&mut self, plan: &JobLockPlan, holder: &str) -> Result<(), ApiError> {
        match plan {
            JobLockPlan::None => Ok(()),
            JobLockPlan::ClusterExclusive(cid) => self.try_acquire_cluster(cid, holder),
            JobLockPlan::ClusterExclusiveAndArtifactsRead(cid) => {
                self.try_acquire_cluster(cid, holder)?;
                if let Err(err) = self.try_acquire_artifacts_read(holder) {
                    self.release_cluster(cid, holder);
                    return Err(err);
                }
                Ok(())
            }
            JobLockPlan::GlobalArtifactsExclusive => self.try_acquire_artifacts_write(holder),
        }
    }

    fn release_plan(&mut self, plan: &JobLockPlan, holder: &str) {
        match plan {
            JobLockPlan::None => {}
            JobLockPlan::ClusterExclusive(cid) => self.release_cluster(cid, holder),
            JobLockPlan::ClusterExclusiveAndArtifactsRead(cid) => {
                self.release_artifacts_read(holder);
                self.release_cluster(cid, holder);
            }
            JobLockPlan::GlobalArtifactsExclusive => self.release_artifacts_write(holder),
        }
    }
}

/// RAII guard holding an exclusive `ClusterLock(cid)` for synchronous config/secret/delete operations.
#[derive(Debug)]
pub struct ClusterLockGuard {
    locks: Arc<Mutex<ScopeLocks>>,
    cluster_id: String,
    holder: String,
}

impl Drop for ClusterLockGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.locks.lock() {
            guard.release_cluster(&self.cluster_id, &self.holder);
        }
    }
}

/// RAII guard holding either a read or write lock on `GlobalArtifactsRwLock`.
#[derive(Debug)]
pub struct ArtifactsLockGuard {
    locks: Arc<Mutex<ScopeLocks>>,
    holder: String,
    is_write: bool,
}

impl Drop for ArtifactsLockGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.locks.lock() {
            if self.is_write {
                guard.release_artifacts_write(&self.holder);
            } else {
                guard.release_artifacts_read(&self.holder);
            }
        }
    }
}

/// RAII guard enforcing single-flight inspection per cluster and shared read lock on artifacts.
#[derive(Debug)]
pub struct InspectLockGuard {
    locks: Arc<Mutex<ScopeLocks>>,
    cluster_id: String,
    holder: String,
}

impl Drop for InspectLockGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.locks.lock() {
            guard.inspecting_clusters.remove(&self.cluster_id);
            guard.release_artifacts_read(&self.holder);
        }
    }
}

#[derive(Debug)]
struct ActiveJobState {
    detail: JobDetail,
    lock_plan: JobLockPlan,
    seq_counter: Arc<AtomicI64>,
    broadcaster: broadcast::Sender<LiveJobFrame>,
    cancel_handle: Arc<JobCancelHandle>,
}

#[derive(Debug, Default)]
struct ActiveJobTable {
    order: Vec<String>,
    jobs: HashMap<String, ActiveJobState>,
}

/// Snapshot of global artifacts lock state for UI/API diagnostics.
#[derive(Debug, Clone, Serialize)]
pub struct ArtifactsLockSnapshot {
    /// Whether an exclusive writer currently holds `GlobalArtifactsRwLock`.
    pub writing: bool,
    /// Active writer job or request holder ID, if any.
    pub writer_holder: Option<String>,
    /// Number of concurrent cluster readers holding shared read access.
    pub active_readers: usize,
}

/// Coordinates multi-cluster two-tier locks, live SSE fan-out, and `SQLite` job persistence.
#[derive(Debug)]
pub struct JobManager {
    store: Arc<SqliteStore>,
    locks: Arc<Mutex<ScopeLocks>>,
    active: Arc<Mutex<ActiveJobTable>>,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn event_metadata(event: &ExecutionEvent) -> (&'static str, Option<String>, bool) {
    match event {
        ExecutionEvent::PlayStarted { .. } => ("play_started", None, false),
        ExecutionEvent::TaskStarted { host, .. } => ("task_started", Some(host.clone()), false),
        ExecutionEvent::TaskProgress { host, .. } => ("task_progress", Some(host.clone()), false),
        ExecutionEvent::TaskFinished { host, failed, .. } => {
            ("task_finished", Some(host.clone()), *failed)
        }
        ExecutionEvent::ArtifactProgress { .. } => ("artifact_progress", None, false),
        ExecutionEvent::LogLine { level, .. } => {
            ("log_line", None, level.eq_ignore_ascii_case("error"))
        }
    }
}

#[derive(Debug)]
struct SqliteJobSink {
    job_id: String,
    store: Arc<SqliteStore>,
    active: Arc<Mutex<ActiveJobTable>>,
    seq_counter: Arc<AtomicI64>,
    broadcaster: broadcast::Sender<LiveJobFrame>,
    rt_handle: tokio::runtime::Handle,
}

impl EventSink for SqliteJobSink {
    fn emit(&self, event: ExecutionEvent) {
        let ts_ms = now_epoch_ms();
        let db_seq = self.seq_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let frame_seq = u64::try_from(db_seq).unwrap_or(1);

        if let ExecutionEvent::TaskFinished {
            ref host,
            changed,
            failed,
            skipped,
            ..
        } = event
            && let Ok(mut guard) = self.active.lock()
            && let Some(rec) = guard.jobs.get_mut(&self.job_id)
        {
            let entry = rec.detail.host_stats.entry(host.clone()).or_default();
            if failed {
                entry.failed = entry.failed.saturating_add(1);
            } else if skipped {
                entry.skipped = entry.skipped.saturating_add(1);
            } else if changed {
                entry.changed = entry.changed.saturating_add(1);
            } else {
                entry.ok = entry.ok.saturating_add(1);
            }
        }

        let should_persist = match &event {
            ExecutionEvent::TaskProgress { .. } => false,
            ExecutionEvent::ArtifactProgress {
                bytes_done,
                bytes_total,
                ..
            } => bytes_total.is_some_and(|total| *bytes_done >= total),
            _ => true,
        };
        let (event_kind, host, failed) = event_metadata(&event);
        let seq_ev = SequencedExecutionEvent {
            seq: frame_seq,
            ts_ms,
            event,
        };
        let payload_json = if should_persist {
            serde_json::to_value(&seq_ev).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let _ = self.broadcaster.send(LiveJobFrame::Execution(seq_ev));

        if !should_persist {
            return;
        }
        let db_record = JobEventRecord {
            job_id: self.job_id.clone(),
            seq: db_seq,
            ts_ms: i64::try_from(ts_ms).unwrap_or(i64::MAX),
            event_kind: event_kind.to_owned(),
            host,
            failed,
            payload_json,
        };
        let store = Arc::clone(&self.store);
        self.rt_handle.spawn(async move {
            let _ = store.append_job_events(vec![db_record]).await;
        });
    }
}

impl JobManager {
    /// Initializes a [`JobManager`] backed by `store`.
    #[must_use]
    pub fn with_store(store: Arc<SqliteStore>) -> Arc<Self> {
        Arc::new(Self {
            store,
            locks: Arc::new(Mutex::new(ScopeLocks::default())),
            active: Arc::new(Mutex::new(ActiveJobTable::default())),
        })
    }

    /// Returns the underlying [`SqliteStore`].
    #[must_use]
    pub fn store(&self) -> &Arc<SqliteStore> {
        &self.store
    }

    /// Attempts to acquire an exclusive `ClusterLock(cid)` for synchronous config or delete actions.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`409 CONFLICT_ACTIVE_JOB`) if another mutating operation holds `cid`.
    pub fn try_acquire_cluster_lock(
        &self,
        cluster_id: &str,
        holder: &str,
    ) -> Result<ClusterLockGuard, ApiError> {
        let mut guard = self
            .locks
            .lock()
            .map_err(|_| ApiError::internal("scope lock poisoned"))?;
        guard.try_acquire_cluster(cluster_id, holder)?;
        Ok(ClusterLockGuard {
            locks: Arc::clone(&self.locks),
            cluster_id: cluster_id.to_owned(),
            holder: holder.to_owned(),
        })
    }

    /// Attempts to acquire an exclusive write lock on `<data_dir>/downloads/`.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`409 CONFLICT_ACTIVE_JOB`) if any reader or writer holds the artifacts lock.
    pub fn try_acquire_artifacts_write(
        &self,
        holder: &str,
    ) -> Result<ArtifactsLockGuard, ApiError> {
        let mut guard = self
            .locks
            .lock()
            .map_err(|_| ApiError::internal("scope lock poisoned"))?;
        guard.try_acquire_artifacts_write(holder)?;
        Ok(ArtifactsLockGuard {
            locks: Arc::clone(&self.locks),
            holder: holder.to_owned(),
            is_write: true,
        })
    }

    /// Attempts to acquire a shared read lock on `<data_dir>/downloads/`.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`409 CONFLICT_ACTIVE_JOB`) if a writer holds the artifacts lock.
    pub fn try_acquire_artifacts_read(&self, holder: &str) -> Result<ArtifactsLockGuard, ApiError> {
        let mut guard = self
            .locks
            .lock()
            .map_err(|_| ApiError::internal("scope lock poisoned"))?;
        guard.try_acquire_artifacts_read(holder)?;
        Ok(ArtifactsLockGuard {
            locks: Arc::clone(&self.locks),
            holder: holder.to_owned(),
            is_write: false,
        })
    }

    /// Attempts to begin a cluster health inspection: verifies `ClusterLock(cid)` is free,
    /// enforces single-flight `InspectRunning(cid)`, and acquires shared read access to artifacts.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`409 CONFLICT_ACTIVE_JOB`) if the cluster is currently mutating,
    /// already being inspected, or global artifacts are being written.
    pub fn try_begin_inspect(&self, cluster_id: &str) -> Result<InspectLockGuard, ApiError> {
        let holder = format!("inspect:{cluster_id}");
        let mut guard = self
            .locks
            .lock()
            .map_err(|_| ApiError::internal("scope lock poisoned"))?;
        if let Some(active) = guard.cluster_locks.get(cluster_id) {
            return Err(ApiError::conflict_active_job(active));
        }
        if guard.inspecting_clusters.contains(cluster_id) {
            return Err(ApiError::conflict_active_job(&holder));
        }
        guard.try_acquire_artifacts_read(&holder)?;
        guard.inspecting_clusters.insert(cluster_id.to_owned());
        Ok(InspectLockGuard {
            locks: Arc::clone(&self.locks),
            cluster_id: cluster_id.to_owned(),
            holder,
        })
    }

    /// Returns `true` if `cluster_id` currently holds a mutating `ClusterLock` or active inspection.
    #[must_use]
    pub fn is_cluster_busy_for_monitor(&self, cluster_id: &str) -> bool {
        self.locks.lock().is_ok_and(|g| {
            g.cluster_locks.contains_key(cluster_id)
                || g.inspecting_clusters.contains(cluster_id)
                || g.artifacts_writer.is_some()
        })
    }

    /// Returns a snapshot of `GlobalArtifactsRwLock` status.
    #[must_use]
    pub fn artifacts_lock_snapshot(&self) -> ArtifactsLockSnapshot {
        self.locks.lock().map_or_else(
            |_| ArtifactsLockSnapshot {
                writing: false,
                writer_holder: None,
                active_readers: 0,
            },
            |g| ArtifactsLockSnapshot {
                writing: g.artifacts_writer.is_some(),
                writer_holder: g.artifacts_writer.clone(),
                active_readers: g.artifacts_readers.len(),
            },
        )
    }

    /// Returns any currently active global or cluster mutating job ID (compatibility helper).
    #[must_use]
    pub fn active_mutating_job_id(&self) -> Option<String> {
        self.locks.lock().ok().and_then(|g| {
            g.artifacts_writer
                .clone()
                .or_else(|| g.cluster_locks.values().next().cloned())
        })
    }

    /// Launches a scoped asynchronous job with strict two-tier concurrency lock enforcement
    /// and immediate `SQLite` `jobs` persistence.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`409 CONFLICT_ACTIVE_JOB`) if the requested lock plan conflicts,
    /// or `500 INTERNAL_ERROR` if persisting the initial job row fails.
    pub async fn spawn_scoped_job<F, Fut>(
        self: &Arc<Self>,
        spec: SpawnScopedJobSpec,
        runner: F,
    ) -> Result<JobSummary, ApiError>
    where
        F: FnOnce(Arc<JobCancelHandle>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.spawn_scoped_job_prepared(
            spec,
            || async { Ok(((), None)) },
            move |cancel, ()| runner(cancel),
        )
        .await
    }

    /// Launches a scoped asynchronous job where `prepare` executes *after* acquiring `spec.lock_plan`
    /// and *before* persisting the initial `jobs` row, guaranteeing atomic lock-scoped sampling of
    /// execution snapshots and audit metadata into `jobs.params_json`.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`409 CONFLICT_ACTIVE_JOB`, `400`, `404`, or `500`) if lock acquisition,
    /// `prepare`, or persisting the job row fails (releasing locks automatically on error).
    pub async fn spawn_scoped_job_prepared<C, P, PFut, F, Fut>(
        self: &Arc<Self>,
        mut spec: SpawnScopedJobSpec,
        prepare: P,
        runner: F,
    ) -> Result<JobSummary, ApiError>
    where
        C: Send + 'static,
        P: FnOnce() -> PFut,
        PFut: Future<Output = Result<(C, Option<serde_json::Value>), ApiError>>,
        F: FnOnce(Arc<JobCancelHandle>, C) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        let created_at_ms = now_epoch_ms();
        let suffix: u32 = rand::random();
        let job_id = format!("job_{created_at_ms}_{suffix:08x}");

        {
            let mut lock_guard = self
                .locks
                .lock()
                .map_err(|_| ApiError::internal("scope lock poisoned"))?;
            lock_guard.try_acquire_plan(&spec.lock_plan, &job_id)?;
        }

        let prepared = match prepare().await {
            Ok((ctx, extra_params)) => {
                if let Some(extra) = extra_params {
                    crate::inventory::deep_merge_json_value(&mut spec.params_json, &extra);
                }
                ctx
            }
            Err(err) => {
                if let Ok(mut lock_guard) = self.locks.lock() {
                    lock_guard.release_plan(&spec.lock_plan, &job_id);
                }
                return Err(err);
            }
        };

        let db_input = CreateJobInput {
            id: job_id.clone(),
            scope: spec.scope,
            cluster_id: spec.cluster_id.clone(),
            kind: spec.kind.clone(),
            title: spec.title.clone(),
            concurrency_class: spec.concurrency_class.to_db(),
            params_json: spec.params_json.clone(),
        };
        if let Err(err) = self.store.create_job(db_input).await {
            if let Ok(mut lock_guard) = self.locks.lock() {
                lock_guard.release_plan(&spec.lock_plan, &job_id);
            }
            return Err(ApiError::internal(format!(
                "failed to persist job record: {err}"
            )));
        }

        let summary =
            self.register_and_spawn_prepared_job(job_id, created_at_ms, spec, prepared, runner)?;
        Ok(summary)
    }

    fn register_and_spawn_prepared_job<C, F, Fut>(
        self: &Arc<Self>,
        job_id: String,
        created_at_ms: u64,
        spec: SpawnScopedJobSpec,
        prepared: C,
        runner: F,
    ) -> Result<JobSummary, ApiError>
    where
        C: Send + 'static,
        F: FnOnce(Arc<JobCancelHandle>, C) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        let summary = JobSummary {
            id: job_id.clone(),
            scope: spec.scope,
            cluster_id: spec.cluster_id,
            kind: spec.kind,
            title: spec.title,
            concurrency_class: spec.concurrency_class,
            status: JobStatus::Running,
            created_at_ms,
            started_at_ms: Some(created_at_ms),
            finished_at_ms: None,
            error: None,
        };
        let detail = JobDetail {
            summary: summary.clone(),
            host_stats: HashMap::new(),
        };
        let (tx, _rx) = broadcast::channel(1024);
        let cancel_handle = Arc::new(JobCancelHandle::default());
        let seq_counter = Arc::new(AtomicI64::new(0));

        {
            let mut table = self
                .active
                .lock()
                .map_err(|_| ApiError::internal("active jobs lock poisoned"))?;
            table.order.push(job_id.clone());
            table.jobs.insert(
                job_id.clone(),
                ActiveJobState {
                    detail,
                    lock_plan: spec.lock_plan,
                    seq_counter: Arc::clone(&seq_counter),
                    broadcaster: tx.clone(),
                    cancel_handle: Arc::clone(&cancel_handle),
                },
            );
        }

        let mgr = Arc::clone(self);
        let rt_handle = tokio::runtime::Handle::current();
        let sink: Arc<dyn EventSink> = Arc::new(SqliteJobSink {
            job_id: job_id.clone(),
            store: Arc::clone(&self.store),
            active: Arc::clone(&self.active),
            seq_counter,
            broadcaster: tx,
            rt_handle,
        });

        tokio::spawn(async move {
            let cancel_for_select = Arc::clone(&cancel_handle);
            let outcome = with_event_sink(sink, async move {
                tokio::select! {
                    res = runner(Arc::clone(&cancel_for_select), prepared) => Some(res),
                    () = cancel_for_select.cancelled() => None,
                }
            })
            .await;
            mgr.complete_job_async(&job_id, outcome).await;
        });

        Ok(summary)
    }

    /// Compatibility wrapper preserving single-workspace `spawn_job` semantics for legacy callers.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] (`409 CONFLICT_ACTIVE_JOB`) if another global mutating job is active.
    pub fn spawn_job<F, Fut>(
        self: &Arc<Self>,
        kind: impl Into<String>,
        title: impl Into<String>,
        concurrency_class: JobConcurrencyClass,
        runner: F,
    ) -> Result<JobSummary, ApiError>
    where
        F: FnOnce(Arc<JobCancelHandle>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        let created_at_ms = now_epoch_ms();
        let suffix: u32 = rand::random();
        let job_id = format!("job_{created_at_ms}_{suffix:08x}");
        let lock_plan = if concurrency_class == JobConcurrencyClass::Mutating {
            JobLockPlan::GlobalArtifactsExclusive
        } else {
            JobLockPlan::None
        };

        {
            let mut lock_guard = self
                .locks
                .lock()
                .map_err(|_| ApiError::internal("scope lock poisoned"))?;
            lock_guard.try_acquire_plan(&lock_plan, &job_id)?;
        }

        let kind_str = kind.into();
        let title_str = title.into();
        let summary = JobSummary {
            id: job_id.clone(),
            scope: JobScope::Global,
            cluster_id: None,
            kind: kind_str.clone(),
            title: title_str.clone(),
            concurrency_class,
            status: JobStatus::Running,
            created_at_ms,
            started_at_ms: Some(created_at_ms),
            finished_at_ms: None,
            error: None,
        };
        let detail = JobDetail {
            summary: summary.clone(),
            host_stats: HashMap::new(),
        };
        let (tx, _rx) = broadcast::channel(1024);
        let cancel_handle = Arc::new(JobCancelHandle::default());
        let seq_counter = Arc::new(AtomicI64::new(0));

        {
            let mut table = self
                .active
                .lock()
                .map_err(|_| ApiError::internal("active jobs lock poisoned"))?;
            table.order.push(job_id.clone());
            table.jobs.insert(
                job_id.clone(),
                ActiveJobState {
                    detail,
                    lock_plan,
                    seq_counter: Arc::clone(&seq_counter),
                    broadcaster: tx.clone(),
                    cancel_handle: Arc::clone(&cancel_handle),
                },
            );
        }

        let mgr = Arc::clone(self);
        let rt_handle = tokio::runtime::Handle::current();
        let sink: Arc<dyn EventSink> = Arc::new(SqliteJobSink {
            job_id: job_id.clone(),
            store: Arc::clone(&self.store),
            active: Arc::clone(&self.active),
            seq_counter,
            broadcaster: tx,
            rt_handle,
        });
        let db_input = CreateJobInput {
            id: job_id.clone(),
            scope: JobScope::Global,
            cluster_id: None,
            kind: kind_str,
            title: title_str,
            concurrency_class: concurrency_class.to_db(),
            params_json: serde_json::json!({}),
        };

        tokio::spawn(async move {
            let _ = mgr.store.create_job(db_input).await;
            let cancel_for_select = Arc::clone(&cancel_handle);
            let outcome = with_event_sink(sink, async move {
                tokio::select! {
                    res = runner(Arc::clone(&cancel_for_select)) => Some(res),
                    () = cancel_for_select.cancelled() => None,
                }
            })
            .await;
            mgr.complete_job_async(&job_id, outcome).await;
        });

        Ok(summary)
    }

    async fn complete_job_async(&self, job_id: &str, outcome: Option<Result<(), String>>) {
        let finished_ms = now_epoch_ms();
        let (final_status, err_msg) = match outcome {
            None => (
                JobStatus::Cancelled,
                Some("Cancelled by operator".to_string()),
            ),
            Some(Ok(())) => (JobStatus::Succeeded, None),
            Some(Err(e)) => (JobStatus::Failed, Some(e)),
        };

        let transition = {
            let Ok(mut table) = self.active.lock() else {
                return;
            };
            let Some(rec) = table.jobs.get_mut(job_id) else {
                return;
            };
            if rec.detail.summary.status.is_terminal() {
                return;
            }
            rec.detail.summary.status = final_status;
            rec.detail.summary.finished_at_ms = Some(finished_ms);
            rec.detail.summary.error.clone_from(&err_msg);
            let state_seq =
                u64::try_from(rec.seq_counter.fetch_add(1, Ordering::SeqCst) + 1).unwrap_or(1);
            let host_stats = serde_json::to_value(&rec.detail.host_stats).unwrap_or(Value::Null);
            let plan = rec.lock_plan.clone();
            let broadcaster = rec.broadcaster.clone();
            Some((state_seq, host_stats, plan, broadcaster))
        };

        let Some((state_seq, host_stats, plan, broadcaster)) = transition else {
            return;
        };

        let _ = self.store.flush_job_events().await;
        let _ = self
            .store
            .finish_job(FinishJobInput {
                id: job_id.to_owned(),
                status: final_status.to_db(),
                host_stats_json: host_stats,
                error: err_msg.clone(),
            })
            .await;

        if let Ok(mut locks) = self.locks.lock() {
            locks.release_plan(&plan, job_id);
        }

        let _ = broadcaster.send(LiveJobFrame::State {
            seq: state_seq,
            ts_ms: finished_ms,
            status: final_status,
            error: err_msg,
        });
    }

    /// Lists jobs in reverse chronological order with optional cursor pagination (compat sync view).
    #[must_use]
    pub fn list_jobs(
        &self,
        limit: usize,
        cursor: Option<&str>,
    ) -> (Vec<JobSummary>, Option<String>) {
        let cap = limit.clamp(1, 100);
        let Ok(guard) = self.active.lock() else {
            return (Vec::new(), None);
        };
        let mut iter = guard.order.iter().rev();
        if let Some(cur) = cursor {
            for id in iter.by_ref() {
                if id == cur {
                    break;
                }
            }
        }
        let mut items = Vec::with_capacity(cap);
        for id in iter.by_ref() {
            if let Some(rec) = guard.jobs.get(id) {
                items.push(rec.detail.summary.clone());
                if items.len() == cap {
                    break;
                }
            }
        }
        let next_cursor = if iter.next().is_some() {
            items.last().map(|j| j.id.clone())
        } else {
            None
        };
        (items, next_cursor)
    }

    async fn resolve_cursor_ms(&self, cursor: Option<&str>) -> Option<i64> {
        let raw = cursor?.trim();
        if raw.is_empty() {
            return None;
        }
        if let Ok(ms) = raw.parse::<i64>() {
            return Some(ms);
        }
        if let Some(live) = self.get_job(raw) {
            return i64::try_from(live.summary.created_at_ms).ok();
        }
        self.store
            .get_job(raw)
            .await
            .ok()
            .flatten()
            .map(|rec| rec.created_at_ms)
    }

    /// Lists persisted and active in-memory jobs in reverse chronological order with optional
    /// scope, cluster, status, and cursor filtering.
    ///
    /// Active in-memory entries overlay matching `SQLite` rows so callers observe real-time status
    /// transitions while preserving historical `SQLite` records across daemon restarts.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] on storage query failure.
    pub async fn list_jobs_unified(
        &self,
        scope: Option<JobScope>,
        cluster_id: Option<String>,
        status: Option<JobStatus>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<(Vec<JobSummary>, Option<String>), ApiError> {
        let cap = limit.clamp(1, 100);
        let before_created_ms = self.resolve_cursor_ms(cursor).await;
        let fetch_limit = cap.saturating_add(1);
        let rows = self
            .store
            .list_jobs(crate::db::models::JobListFilter {
                scope,
                cluster_id: cluster_id.clone(),
                status: status.map(JobStatus::to_db),
                limit: fetch_limit,
                before_created_ms,
            })
            .await
            .map_err(|e| ApiError::internal(format!("failed to list jobs: {e}")))?;

        let mut merged: HashMap<String, JobSummary> = rows
            .into_iter()
            .map(|rec| {
                let summary = job_summary_from_db(rec);
                (summary.id.clone(), summary)
            })
            .collect();

        let live_summaries: Vec<JobSummary> = self.active.lock().map_or_default(|guard| {
            guard
                .jobs
                .values()
                .map(|rec| rec.detail.summary.clone())
                .collect()
        });

        for live in live_summaries {
            let scope_ok = scope.is_none_or(|s| live.scope == s);
            let cluster_ok = cluster_id
                .as_deref()
                .is_none_or(|cid| live.cluster_id.as_deref() == Some(cid));
            let cursor_ok = before_created_ms
                .is_none_or(|before| i64::try_from(live.created_at_ms).is_ok_and(|ts| ts < before));
            if !(scope_ok && cluster_ok && cursor_ok) {
                continue;
            }
            if let Some(expected_status) = status
                && live.status != expected_status
            {
                merged.remove(&live.id);
                continue;
            }
            merged.insert(live.id.clone(), live);
        }

        let mut items: Vec<JobSummary> = merged.into_values().collect();
        items.sort_by(|a, b| {
            b.created_at_ms
                .cmp(&a.created_at_ms)
                .then_with(|| b.id.cmp(&a.id))
        });

        let has_more = items.len() > cap;
        items.truncate(cap);
        let next_cursor = if has_more {
            items.last().map(|j| j.created_at_ms.to_string())
        } else {
            None
        };
        Ok((items, next_cursor))
    }

    /// Queries persisted jobs directly from `SQLite` with optional scope/cluster/status filtering.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] on storage query failure.
    pub async fn list_jobs_persisted(
        &self,
        scope: Option<JobScope>,
        cluster_id: Option<String>,
        status: Option<JobStatus>,
        limit: usize,
        before_created_ms: Option<i64>,
    ) -> Result<Vec<JobSummary>, ApiError> {
        let cursor = before_created_ms.map(|ms| ms.to_string());
        let (items, _) = self
            .list_jobs_unified(scope, cluster_id, status, limit, cursor.as_deref())
            .await?;
        Ok(items)
    }

    /// Retrieves detailed metadata for a single job from active memory or `SQLite`.
    #[must_use]
    pub fn get_job(&self, job_id: &str) -> Option<JobDetail> {
        let guard = self.active.lock().ok()?;
        guard.jobs.get(job_id).map(|r| r.detail.clone())
    }

    /// Retrieves detailed metadata for a single job from active memory, falling back to `SQLite`.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::not_found`] if the job does not exist in memory or `SQLite`.
    pub async fn get_job_async(&self, job_id: &str) -> Result<JobDetail, ApiError> {
        if let Some(live) = self.get_job(job_id) {
            return Ok(live);
        }
        let db_rec = self
            .store
            .get_job(job_id)
            .await
            .map_err(|e| ApiError::internal(format!("failed to load job: {e}")))?
            .ok_or_else(|| ApiError::not_found(format!("Job '{job_id}' not found")))?;
        Ok(job_detail_from_db(db_rec))
    }

    /// Requests cooperative cancellation of a job.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::not_found`] if `job_id` does not exist.
    pub async fn cancel_job(&self, job_id: &str) -> Result<JobStatus, ApiError> {
        let maybe_live = {
            let guard = self
                .active
                .lock()
                .map_err(|_| ApiError::internal("active jobs lock poisoned"))?;
            guard.jobs.get(job_id).map(|rec| {
                (
                    Arc::clone(&rec.cancel_handle),
                    rec.detail.summary.status.is_terminal(),
                    rec.detail.summary.status,
                )
            })
        };

        if let Some((handle, already_terminal, current_status)) = maybe_live {
            if already_terminal {
                return Ok(current_status);
            }
            handle.cancel();
            self.complete_job_async(job_id, None).await;
            return Ok(JobStatus::Cancelled);
        }

        let db_rec = self
            .store
            .get_job(job_id)
            .await
            .map_err(|e| ApiError::internal(format!("failed to query job: {e}")))?
            .ok_or_else(|| ApiError::not_found(format!("job '{job_id}' not found")))?;
        Ok(JobStatus::from_db(db_rec.status))
    }

    /// Subscribes to a job's live broadcast channel (or returns a closed channel for historical DB jobs).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::not_found`] if `job_id` does not exist.
    pub async fn subscribe_job(
        &self,
        job_id: &str,
    ) -> Result<
        (
            JobDetail,
            Arc<SqliteStore>,
            broadcast::Receiver<LiveJobFrame>,
        ),
        ApiError,
    > {
        let live_entry = {
            let guard = self
                .active
                .lock()
                .map_err(|_| ApiError::internal("active jobs lock poisoned"))?;
            guard
                .jobs
                .get(job_id)
                .map(|rec| (rec.detail.clone(), rec.broadcaster.subscribe()))
        };
        if let Some((detail, rx)) = live_entry {
            return Ok((detail, Arc::clone(&self.store), rx));
        }

        let db_rec = self
            .store
            .get_job(job_id)
            .await
            .map_err(|e| ApiError::internal(format!("failed to query job: {e}")))?
            .ok_or_else(|| ApiError::not_found(format!("job '{job_id}' not found")))?;
        let (_, rx) = broadcast::channel(1);
        Ok((job_detail_from_db(db_rec), Arc::clone(&self.store), rx))
    }

    /// Cancels any active running jobs on graceful Daemon shutdown.
    pub fn cancel_all_running(&self) {
        let handles: Vec<Arc<JobCancelHandle>> = self.active.lock().map_or_default(|g| {
            g.jobs
                .values()
                .filter(|r| !r.detail.summary.status.is_terminal())
                .map(|r| Arc::clone(&r.cancel_handle))
                .collect()
        });
        for h in handles {
            h.cancel();
        }
    }
}

fn job_summary_from_db(rec: DbJobRecord) -> JobSummary {
    JobSummary {
        id: rec.id,
        scope: rec.scope,
        cluster_id: rec.cluster_id,
        kind: rec.kind,
        title: rec.title,
        concurrency_class: JobConcurrencyClass::from_db(rec.concurrency_class),
        status: JobStatus::from_db(rec.status),
        created_at_ms: u64::try_from(rec.created_at_ms).unwrap_or(0),
        started_at_ms: Some(u64::try_from(rec.started_at_ms).unwrap_or(0)),
        finished_at_ms: rec.finished_at_ms.and_then(|v| u64::try_from(v).ok()),
        error: rec.error,
    }
}

fn job_detail_from_db(rec: DbJobRecord) -> JobDetail {
    let host_stats: HashMap<String, HostJobStats> =
        serde_json::from_value(rec.host_stats_json.clone()).unwrap_or_default();
    JobDetail {
        summary: job_summary_from_db(rec),
        host_stats,
    }
}
