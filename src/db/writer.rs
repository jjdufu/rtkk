//! Dedicated single-writer `SQLite` thread with `50ms` / 32-event micro-batching and bounded retention pruning.

use crate::db::cipher::{ENC_ALG_AES_256_GCM, SecretCipher, sha256_hex};
use crate::db::models::{
    AssetOverrideRecord, BackupCategory, BackupRecord, CertificateRecord, ClusterManifestRecord,
    ClusterRecord, ClusterRevisionRecord, ClusterSecretMeta, ClusterStatus, CreateClusterInput,
    CreateInspectionInput, CreateJobInput, CreateRevisionInput, FinishJobInput, InspectionRecord,
    InspectionStatus, JobEventRecord, JobRecord, JobScope, JobStatus, RevisionSource,
    UpdateClusterInput, UpsertAssetOverrideInput, UpsertCertificateInput, UpsertManifestInput,
};
use crate::error::RtkkError;
use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

const WRITER_QUEUE_CAPACITY: usize = 512;
const EVENT_BATCH_MAX_SIZE: usize = 32;
const EVENT_BATCH_MAX_WAIT: Duration = Duration::from_millis(50);

const DEFAULT_MAX_JOBS_PER_CLUSTER: i64 = 100;
const DEFAULT_MAX_INSPECTIONS_PER_CLUSTER: i64 = 500;
const SETTING_MAX_JOBS_PER_CLUSTER: &str = "retention.max_jobs_per_cluster";
const SETTING_MAX_INSPECTIONS_PER_CLUSTER: &str = "retention.max_inspections_per_cluster";

struct PendingEventItem {
    events: Vec<JobEventRecord>,
    reply: oneshot::Sender<Result<(), RtkkError>>,
    _permit: OwnedSemaphorePermit,
}

pub(crate) enum WriteCmd {
    SetSystemSetting {
        key: String,
        value_json: String,
        reply: oneshot::Sender<Result<(), RtkkError>>,
    },
    DeleteSystemSetting {
        key: String,
        reply: oneshot::Sender<Result<bool, RtkkError>>,
    },
    UpsertAssetOverride {
        input: UpsertAssetOverrideInput,
        reply: oneshot::Sender<Result<AssetOverrideRecord, RtkkError>>,
    },
    UpsertAssetOverridesBatch {
        inputs: Vec<UpsertAssetOverrideInput>,
        reply: oneshot::Sender<Result<Vec<AssetOverrideRecord>, RtkkError>>,
    },
    DeleteAssetOverride {
        asset_path: String,
        reply: oneshot::Sender<Result<bool, RtkkError>>,
    },
    ResetAllAssetOverrides {
        reply: oneshot::Sender<Result<usize, RtkkError>>,
    },
    CreateCluster {
        input: CreateClusterInput,
        reply: oneshot::Sender<Result<ClusterRecord, RtkkError>>,
    },
    UpdateCluster {
        cluster_id: String,
        input: UpdateClusterInput,
        reply: oneshot::Sender<Result<ClusterRecord, RtkkError>>,
    },
    DeleteCluster {
        cluster_id: String,
        reply: oneshot::Sender<Result<bool, RtkkError>>,
    },
    CreateRevision {
        input: CreateRevisionInput,
        reply: oneshot::Sender<Result<ClusterRevisionRecord, RtkkError>>,
    },
    RollbackRevision {
        cluster_id: String,
        target_revision: i64,
        change_note: String,
        reply: oneshot::Sender<Result<ClusterRevisionRecord, RtkkError>>,
    },
    UpsertSecret {
        cluster_id: String,
        secret_key: String,
        plaintext: Vec<u8>,
        reply: oneshot::Sender<Result<ClusterSecretMeta, RtkkError>>,
    },
    DeleteSecret {
        cluster_id: String,
        secret_key: String,
        reply: oneshot::Sender<Result<bool, RtkkError>>,
    },
    UpsertManifest {
        input: UpsertManifestInput,
        reply: oneshot::Sender<Result<ClusterManifestRecord, RtkkError>>,
    },
    DeleteManifest {
        cluster_id: String,
        name: String,
        reply: oneshot::Sender<Result<bool, RtkkError>>,
    },
    CreateJob {
        input: CreateJobInput,
        reply: oneshot::Sender<Result<JobRecord, RtkkError>>,
    },
    UpdateJobHostStats {
        job_id: String,
        host_stats_json: serde_json::Value,
        reply: oneshot::Sender<Result<(), RtkkError>>,
    },
    FinishJob {
        input: FinishJobInput,
        reply: oneshot::Sender<Result<JobRecord, RtkkError>>,
    },
    AppendJobEvents {
        events: Vec<JobEventRecord>,
        reply: oneshot::Sender<Result<(), RtkkError>>,
    },
    FlushEvents {
        reply: oneshot::Sender<Result<(), RtkkError>>,
    },
    UpsertCertificate {
        input: UpsertCertificateInput,
        reply: oneshot::Sender<Result<CertificateRecord, RtkkError>>,
    },
    UpsertBackup {
        cluster_id: String,
        node_ip: String,
        category: BackupCategory,
        rel_path: String,
        plaintext: Vec<u8>,
        reply: oneshot::Sender<Result<BackupRecord, RtkkError>>,
    },
    CreateInspection {
        input: CreateInspectionInput,
        reply: oneshot::Sender<Result<InspectionRecord, RtkkError>>,
    },
    FinalizeClusterCleanup {
        cluster_id: String,
        wipe_backups: bool,
        reply: oneshot::Sender<Result<(), RtkkError>>,
    },
    WalCheckpointFull {
        reply: oneshot::Sender<Result<(), RtkkError>>,
    },
}

/// Async handle to the dedicated single-writer `SQLite` thread.
#[derive(Clone)]
pub struct DbWriterHandle {
    tx: mpsc::Sender<(WriteCmd, OwnedSemaphorePermit)>,
    permits: Arc<Semaphore>,
}

impl std::fmt::Debug for DbWriterHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbWriterHandle").finish_non_exhaustive()
    }
}

impl DbWriterHandle {
    /// Spawns the dedicated `rtkk-db-writer` OS thread owning `conn`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if spawning the OS thread fails.
    pub fn spawn(conn: Connection, cipher: SecretCipher) -> Result<Self, RtkkError> {
        let (tx, rx) = mpsc::channel::<(WriteCmd, OwnedSemaphorePermit)>();
        thread::Builder::new()
            .name("rtkk-db-writer".to_owned())
            .spawn(move || writer_loop(conn, &cipher, &rx))
            .map_err(|e| {
                RtkkError::Storage(format!("failed to spawn rtkk-db-writer thread: {e}"))
            })?;

        Ok(Self {
            tx,
            permits: Arc::new(Semaphore::new(WRITER_QUEUE_CAPACITY)),
        })
    }

    pub(crate) async fn send<T>(
        &self,
        build_cmd: impl FnOnce(oneshot::Sender<Result<T, RtkkError>>) -> WriteCmd,
    ) -> Result<T, RtkkError> {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| RtkkError::Storage(format!("writer semaphore closed: {e}")))?;
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = build_cmd(reply_tx);
        self.tx
            .send((cmd, permit))
            .map_err(|_| RtkkError::Storage("rtkk-db-writer thread has terminated".to_owned()))?;
        reply_rx
            .await
            .map_err(|_| RtkkError::Storage("rtkk-db-writer dropped reply channel".to_owned()))?
    }
}

/// Current Unix epoch time in milliseconds as `i64`.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if system clock precedes Unix epoch or overflows `i64`.
pub fn now_unix_ms() -> Result<i64, RtkkError> {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| RtkkError::Storage(format!("system clock before UNIX_EPOCH: {e}")))?;
    i64::try_from(dur.as_millis())
        .map_err(|e| RtkkError::Storage(format!("timestamp overflow: {e}")))
}

fn writer_loop(
    mut conn: Connection,
    cipher: &SecretCipher,
    rx: &mpsc::Receiver<(WriteCmd, OwnedSemaphorePermit)>,
) {
    let mut pending_events: Vec<PendingEventItem> = Vec::new();
    let mut pending_event_count: usize = 0;
    let mut batch_started: Option<Instant> = None;

    loop {
        let next_msg = if let Some(started) = batch_started {
            let elapsed = started.elapsed();
            if elapsed >= EVENT_BATCH_MAX_WAIT {
                flush_pending_events(&mut conn, &mut pending_events);
                pending_event_count = 0;
                batch_started = None;
                continue;
            }
            let remaining = EVENT_BATCH_MAX_WAIT.saturating_sub(elapsed);
            match rx.recv_timeout(remaining) {
                Ok(item) => Some(item),
                Err(RecvTimeoutError::Timeout) => {
                    flush_pending_events(&mut conn, &mut pending_events);
                    pending_event_count = 0;
                    batch_started = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => None,
            }
        } else {
            rx.recv().ok()
        };

        let Some((cmd, permit)) = next_msg else {
            if !pending_events.is_empty() {
                flush_pending_events(&mut conn, &mut pending_events);
            }
            break;
        };

        match cmd {
            WriteCmd::AppendJobEvents { events, reply } => {
                pending_event_count = pending_event_count.saturating_add(events.len());
                if batch_started.is_none() {
                    batch_started = Some(Instant::now());
                }
                pending_events.push(PendingEventItem {
                    events,
                    reply,
                    _permit: permit,
                });
                if pending_event_count >= EVENT_BATCH_MAX_SIZE {
                    flush_pending_events(&mut conn, &mut pending_events);
                    pending_event_count = 0;
                    batch_started = None;
                }
            }
            other => {
                if !pending_events.is_empty() {
                    flush_pending_events(&mut conn, &mut pending_events);
                    pending_event_count = 0;
                    batch_started = None;
                }
                handle_control_cmd(&mut conn, cipher, other);
                drop(permit);
            }
        }
    }
}

fn flush_pending_events(conn: &mut Connection, pending: &mut Vec<PendingEventItem>) {
    if pending.is_empty() {
        return;
    }

    let result = exec_event_batch(conn, pending);
    for item in pending.drain(..) {
        let _ = item.reply.send(result.clone());
    }
}

fn exec_event_batch(conn: &mut Connection, pending: &[PendingEventItem]) -> Result<(), RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin job_events batch tx: {e}")))?;

    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO job_events \
                    (job_id, seq, ts_ms, event_kind, host, failed, payload_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(|e| RtkkError::Storage(format!("failed to prepare job_events insert: {e}")))?;

        for item in pending {
            for ev in &item.events {
                let payload_str = serde_json::to_string(&ev.payload_json).map_err(|e| {
                    RtkkError::Storage(format!("failed to serialize job event payload: {e}"))
                })?;
                let failed_int: i64 = i64::from(ev.failed);
                stmt.execute(params![
                    ev.job_id,
                    ev.seq,
                    ev.ts_ms,
                    ev.event_kind,
                    ev.host,
                    failed_int,
                    payload_str,
                ])
                .map_err(|e| RtkkError::Storage(format!("failed to insert job event: {e}")))?;
            }
        }
    }

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit job_events batch tx: {e}")))
}

fn handle_control_cmd(conn: &mut Connection, cipher: &SecretCipher, cmd: WriteCmd) {
    match cmd {
        WriteCmd::SetSystemSetting {
            key,
            value_json,
            reply,
        } => {
            let _ = reply.send(exec_set_system_setting(conn, &key, &value_json));
        }
        WriteCmd::DeleteSystemSetting { key, reply } => {
            let _ = reply.send(exec_delete_system_setting(conn, &key));
        }
        WriteCmd::UpsertAssetOverride { input, reply } => {
            let _ = reply.send(exec_upsert_asset_override(conn, &input));
        }
        WriteCmd::UpsertAssetOverridesBatch { inputs, reply } => {
            let _ = reply.send(exec_upsert_asset_overrides_batch(conn, &inputs));
        }
        WriteCmd::DeleteAssetOverride { asset_path, reply } => {
            let _ = reply.send(exec_delete_asset_override(conn, &asset_path));
        }
        WriteCmd::ResetAllAssetOverrides { reply } => {
            let _ = reply.send(exec_reset_all_asset_overrides(conn));
        }
        WriteCmd::CreateCluster { input, reply } => {
            let _ = reply.send(exec_create_cluster(conn, &input));
        }
        WriteCmd::UpdateCluster {
            cluster_id,
            input,
            reply,
        } => {
            let _ = reply.send(exec_update_cluster(conn, &cluster_id, &input));
        }
        WriteCmd::DeleteCluster { cluster_id, reply } => {
            let _ = reply.send(exec_delete_cluster(conn, &cluster_id));
        }
        WriteCmd::CreateRevision { input, reply } => {
            let _ = reply.send(exec_create_revision(conn, &input));
        }
        WriteCmd::RollbackRevision {
            cluster_id,
            target_revision,
            change_note,
            reply,
        } => {
            let _ = reply.send(exec_rollback_revision(
                conn,
                &cluster_id,
                target_revision,
                &change_note,
            ));
        }
        WriteCmd::UpsertSecret {
            cluster_id,
            secret_key,
            plaintext,
            reply,
        } => {
            let _ = reply.send(exec_upsert_secret(
                conn,
                cipher,
                &cluster_id,
                &secret_key,
                &plaintext,
            ));
        }
        WriteCmd::DeleteSecret {
            cluster_id,
            secret_key,
            reply,
        } => {
            let _ = reply.send(exec_delete_secret(conn, &cluster_id, &secret_key));
        }
        other => handle_runtime_cmd(conn, cipher, other),
    }
}

fn handle_runtime_cmd(conn: &mut Connection, cipher: &SecretCipher, cmd: WriteCmd) {
    match cmd {
        WriteCmd::UpsertManifest { input, reply } => {
            let _ = reply.send(exec_upsert_manifest(conn, &input));
        }
        WriteCmd::DeleteManifest {
            cluster_id,
            name,
            reply,
        } => {
            let _ = reply.send(exec_delete_manifest(conn, &cluster_id, &name));
        }
        WriteCmd::CreateJob { input, reply } => {
            let _ = reply.send(exec_create_job(conn, &input));
        }
        WriteCmd::UpdateJobHostStats {
            job_id,
            host_stats_json,
            reply,
        } => {
            let _ = reply.send(exec_update_job_host_stats(conn, &job_id, &host_stats_json));
        }
        WriteCmd::FinishJob { input, reply } => {
            let _ = reply.send(exec_finish_job(conn, &input));
        }
        WriteCmd::FlushEvents { reply } => {
            let _ = reply.send(Ok(()));
        }
        WriteCmd::UpsertCertificate { input, reply } => {
            let _ = reply.send(exec_upsert_certificate(conn, cipher, &input));
        }
        WriteCmd::UpsertBackup {
            cluster_id,
            node_ip,
            category,
            rel_path,
            plaintext,
            reply,
        } => {
            let _ = reply.send(exec_upsert_backup(
                conn,
                cipher,
                &cluster_id,
                &node_ip,
                category,
                &rel_path,
                &plaintext,
            ));
        }
        WriteCmd::CreateInspection { input, reply } => {
            let _ = reply.send(exec_create_inspection(conn, &input));
        }
        WriteCmd::FinalizeClusterCleanup {
            cluster_id,
            wipe_backups,
            reply,
        } => {
            let _ = reply.send(exec_finalize_cluster_cleanup(
                conn,
                &cluster_id,
                wipe_backups,
            ));
        }
        WriteCmd::WalCheckpointFull { reply } => {
            let res = conn
                .execute_batch("PRAGMA wal_checkpoint(FULL);")
                .map_err(|e| RtkkError::Storage(format!("wal_checkpoint(FULL) failed: {e}")));
            let _ = reply.send(res);
        }
        WriteCmd::SetSystemSetting { .. }
        | WriteCmd::DeleteSystemSetting { .. }
        | WriteCmd::UpsertAssetOverride { .. }
        | WriteCmd::UpsertAssetOverridesBatch { .. }
        | WriteCmd::DeleteAssetOverride { .. }
        | WriteCmd::ResetAllAssetOverrides { .. }
        | WriteCmd::CreateCluster { .. }
        | WriteCmd::UpdateCluster { .. }
        | WriteCmd::DeleteCluster { .. }
        | WriteCmd::CreateRevision { .. }
        | WriteCmd::RollbackRevision { .. }
        | WriteCmd::UpsertSecret { .. }
        | WriteCmd::DeleteSecret { .. }
        | WriteCmd::AppendJobEvents { .. } => {}
    }
}

fn exec_set_system_setting(
    conn: &mut Connection,
    key: &str,
    value_json: &str,
) -> Result<(), RtkkError> {
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin setting tx: {e}")))?;
    tx.execute(
        "INSERT INTO system_settings (key, value_json, updated_at_ms) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        params![key, value_json, now],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to upsert system_settings {key}: {e}")))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit setting tx: {e}")))
}

fn exec_delete_system_setting(conn: &mut Connection, key: &str) -> Result<bool, RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin delete setting tx: {e}")))?;
    let affected = tx
        .execute("DELETE FROM system_settings WHERE key = ?1", params![key])
        .map_err(|e| RtkkError::Storage(format!("failed to delete system_settings {key}: {e}")))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit delete setting tx: {e}")))?;
    Ok(affected > 0)
}

fn upsert_asset_override_in_tx(
    tx: &Transaction<'_>,
    input: &UpsertAssetOverrideInput,
    now: i64,
) -> Result<AssetOverrideRecord, RtkkError> {
    let digest = sha256_hex(input.content.as_bytes());
    tx.execute(
        "INSERT INTO asset_overrides \
            (asset_path, kind, logical_name, format, content, content_sha256, \
             base_builtin_sha256, source, note, updated_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
         ON CONFLICT(asset_path) DO UPDATE SET \
            kind = excluded.kind, \
            logical_name = excluded.logical_name, \
            format = excluded.format, \
            content = excluded.content, \
            content_sha256 = excluded.content_sha256, \
            base_builtin_sha256 = excluded.base_builtin_sha256, \
            source = excluded.source, \
            note = excluded.note, \
            updated_at_ms = excluded.updated_at_ms",
        params![
            input.asset_path,
            input.kind.as_str(),
            input.logical_name,
            input.format.as_str(),
            input.content,
            digest,
            input.base_builtin_sha256,
            input.source.as_str(),
            input.note,
            now,
        ],
    )
    .map_err(|e| {
        RtkkError::Storage(format!(
            "failed to upsert asset_override {}: {e}",
            input.asset_path
        ))
    })?;

    Ok(AssetOverrideRecord {
        asset_path: input.asset_path.clone(),
        kind: input.kind,
        logical_name: input.logical_name.clone(),
        format: input.format,
        content: input.content.clone(),
        content_sha256: digest,
        base_builtin_sha256: input.base_builtin_sha256.clone(),
        source: input.source,
        note: input.note.clone(),
        updated_at_ms: now,
    })
}

fn exec_upsert_asset_override(
    conn: &mut Connection,
    input: &UpsertAssetOverrideInput,
) -> Result<AssetOverrideRecord, RtkkError> {
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin asset override tx: {e}")))?;
    let record = upsert_asset_override_in_tx(&tx, input, now)?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit asset override tx: {e}")))?;
    Ok(record)
}

fn exec_upsert_asset_overrides_batch(
    conn: &mut Connection,
    inputs: &[UpsertAssetOverrideInput],
) -> Result<Vec<AssetOverrideRecord>, RtkkError> {
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin batch asset override tx: {e}")))?;
    let mut out = Vec::with_capacity(inputs.len());
    for input in inputs {
        out.push(upsert_asset_override_in_tx(&tx, input, now)?);
    }
    tx.commit().map_err(|e| {
        RtkkError::Storage(format!("failed to commit batch asset override tx: {e}"))
    })?;
    Ok(out)
}

fn exec_delete_asset_override(conn: &mut Connection, asset_path: &str) -> Result<bool, RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| {
            RtkkError::Storage(format!("failed to begin delete asset override tx: {e}"))
        })?;
    let affected = tx
        .execute(
            "DELETE FROM asset_overrides WHERE asset_path = ?1",
            params![asset_path],
        )
        .map_err(|e| {
            RtkkError::Storage(format!("failed to delete asset_override {asset_path}: {e}"))
        })?;
    tx.commit().map_err(|e| {
        RtkkError::Storage(format!("failed to commit delete asset override tx: {e}"))
    })?;
    Ok(affected > 0)
}

fn exec_reset_all_asset_overrides(conn: &mut Connection) -> Result<usize, RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| {
            RtkkError::Storage(format!("failed to begin reset asset overrides tx: {e}"))
        })?;
    let affected = tx
        .execute("DELETE FROM asset_overrides", [])
        .map_err(|e| RtkkError::Storage(format!("failed to reset asset_overrides: {e}")))?;
    tx.commit().map_err(|e| {
        RtkkError::Storage(format!("failed to commit reset asset overrides tx: {e}"))
    })?;
    Ok(affected)
}

fn exec_create_cluster(
    conn: &mut Connection,
    input: &CreateClusterInput,
) -> Result<ClusterRecord, RtkkError> {
    if input.monitor_interval_s < 300 {
        return Err(RtkkError::Storage(format!(
            "monitor_interval_s must be >= 300, got {}",
            input.monitor_interval_s
        )));
    }
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin create cluster tx: {e}")))?;
    tx.execute(
        "INSERT INTO clusters \
            (id, name, description, status, configured, current_revision, health_score, \
             last_inspected_ms, monitor_enabled, monitor_interval_s, \
             created_at_ms, updated_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, 0, NULL, NULL, ?6, ?7, ?8, ?8)",
        params![
            input.id,
            input.name,
            input.description,
            input.status.as_str(),
            i64::from(input.configured),
            i64::from(input.monitor_enabled),
            input.monitor_interval_s,
            now,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to insert cluster {}: {e}", input.id)))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit create cluster tx: {e}")))?;

    Ok(ClusterRecord {
        id: input.id.clone(),
        name: input.name.clone(),
        description: input.description.clone(),
        status: input.status,
        configured: input.configured,
        current_revision: 0,
        health_score: None,
        last_inspected_ms: None,
        monitor_enabled: input.monitor_enabled,
        monitor_interval_s: input.monitor_interval_s,
        created_at_ms: now,
        updated_at_ms: now,
    })
}

fn exec_update_cluster(
    conn: &mut Connection,
    cluster_id: &str,
    input: &UpdateClusterInput,
) -> Result<ClusterRecord, RtkkError> {
    if let Some(interval) = input.monitor_interval_s
        && interval < 300
    {
        return Err(RtkkError::Storage(format!(
            "monitor_interval_s must be >= 300, got {interval}"
        )));
    }
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin update cluster tx: {e}")))?;

    let mut current = load_cluster_in_tx(&tx, cluster_id)?;
    if let Some(name) = &input.name {
        current.name.clone_from(name);
    }
    if let Some(desc) = &input.description {
        current.description.clone_from(desc);
    }
    if let Some(status) = input.status {
        current.status = status;
    }
    if let Some(configured) = input.configured {
        current.configured = configured;
    }
    if let Some(mon_en) = input.monitor_enabled {
        current.monitor_enabled = mon_en;
    }
    if let Some(mon_int) = input.monitor_interval_s {
        current.monitor_interval_s = mon_int;
    }
    current.updated_at_ms = now;

    tx.execute(
        "UPDATE clusters \
         SET name = ?1, description = ?2, status = ?3, configured = ?4, \
             monitor_enabled = ?5, monitor_interval_s = ?6, updated_at_ms = ?7 \
         WHERE id = ?8",
        params![
            current.name,
            current.description,
            current.status.as_str(),
            i64::from(current.configured),
            i64::from(current.monitor_enabled),
            current.monitor_interval_s,
            current.updated_at_ms,
            cluster_id,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to update cluster {cluster_id}: {e}")))?;

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit update cluster tx: {e}")))?;
    Ok(current)
}

fn exec_delete_cluster(conn: &mut Connection, cluster_id: &str) -> Result<bool, RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin delete cluster tx: {e}")))?;
    let affected = tx
        .execute("DELETE FROM clusters WHERE id = ?1", params![cluster_id])
        .map_err(|e| RtkkError::Storage(format!("failed to delete cluster {cluster_id}: {e}")))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit delete cluster tx: {e}")))?;
    if affected > 0 {
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(64);");
    }
    Ok(affected > 0)
}

fn exec_create_revision(
    conn: &mut Connection,
    input: &CreateRevisionInput,
) -> Result<ClusterRevisionRecord, RtkkError> {
    let now = now_unix_ms()?;
    let vars_str = serde_json::to_string(&input.vars_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize vars_json: {e}")))?;
    let hosts_str = serde_json::to_string(&input.hosts_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize hosts_json: {e}")))?;
    let roles_str = serde_json::to_string(&input.roles_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize roles_json: {e}")))?;
    let role_vars_str = serde_json::to_string(&input.role_vars_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize role_vars_json: {e}")))?;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin create revision tx: {e}")))?;

    let cluster = load_cluster_in_tx(&tx, &input.cluster_id)?;
    let next_rev = cluster
        .current_revision
        .checked_add(1)
        .ok_or_else(|| RtkkError::Storage("cluster revision counter overflow".to_owned()))?;

    tx.execute(
        "INSERT INTO cluster_config_revisions \
            (cluster_id, revision, vars_json, hosts_json, roles_json, role_vars_json, change_note, source, created_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            input.cluster_id,
            next_rev,
            vars_str,
            hosts_str,
            roles_str,
            role_vars_str,
            input.change_note,
            input.source.as_str(),
            now,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to insert cluster revision: {e}")))?;
    let row_id = tx.last_insert_rowid();

    let next_status = input.status.unwrap_or_else(|| {
        if input.configured && cluster.status == ClusterStatus::Draft {
            ClusterStatus::Configured
        } else {
            cluster.status
        }
    });

    tx.execute(
        "UPDATE clusters \
         SET current_revision = ?1, configured = ?2, status = ?3, updated_at_ms = ?4 \
         WHERE id = ?5",
        params![
            next_rev,
            i64::from(input.configured),
            next_status.as_str(),
            now,
            input.cluster_id,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to update cluster revision pointer: {e}")))?;

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit create revision tx: {e}")))?;

    Ok(ClusterRevisionRecord {
        id: row_id,
        cluster_id: input.cluster_id.clone(),
        revision: next_rev,
        vars_json: input.vars_json.clone(),
        hosts_json: input.hosts_json.clone(),
        roles_json: input.roles_json.clone(),
        role_vars_json: input.role_vars_json.clone(),
        change_note: input.change_note.clone(),
        source: input.source,
        created_at_ms: now,
    })
}

fn exec_rollback_revision(
    conn: &mut Connection,
    cluster_id: &str,
    target_revision: i64,
    change_note: &str,
) -> Result<ClusterRevisionRecord, RtkkError> {
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin rollback tx: {e}")))?;

    let cluster = load_cluster_in_tx(&tx, cluster_id)?;
    let (vars_str, hosts_str, roles_str, role_vars_str): (String, String, String, String) = tx
        .query_row(
            "SELECT vars_json, hosts_json, roles_json, role_vars_json \
             FROM cluster_config_revisions \
             WHERE cluster_id = ?1 AND revision = ?2",
            params![cluster_id, target_revision],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|e| RtkkError::Storage(format!("failed to query target revision: {e}")))?
        .ok_or_else(|| {
            RtkkError::Storage(format!(
                "cluster {cluster_id} revision {target_revision} not found"
            ))
        })?;

    let next_rev = cluster
        .current_revision
        .checked_add(1)
        .ok_or_else(|| RtkkError::Storage("cluster revision counter overflow".to_owned()))?;

    tx.execute(
        "INSERT INTO cluster_config_revisions \
            (cluster_id, revision, vars_json, hosts_json, roles_json, role_vars_json, change_note, source, created_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            cluster_id,
            next_rev,
            vars_str,
            hosts_str,
            roles_str,
            role_vars_str,
            change_note,
            RevisionSource::Rollback.as_str(),
            now,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to insert rollback revision: {e}")))?;
    let row_id = tx.last_insert_rowid();

    tx.execute(
        "UPDATE clusters SET current_revision = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![next_rev, now, cluster_id],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to advance cluster revision pointer: {e}")))?;

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit rollback tx: {e}")))?;

    Ok(ClusterRevisionRecord {
        id: row_id,
        cluster_id: cluster_id.to_owned(),
        revision: next_rev,
        vars_json: parse_json_str(&vars_str, "vars_json")?,
        hosts_json: parse_json_str(&hosts_str, "hosts_json")?,
        roles_json: parse_json_str(&roles_str, "roles_json")?,
        role_vars_json: parse_json_str(&role_vars_str, "role_vars_json")?,
        change_note: change_note.to_owned(),
        source: RevisionSource::Rollback,
        created_at_ms: now,
    })
}

fn exec_upsert_secret(
    conn: &mut Connection,
    cipher: &SecretCipher,
    cluster_id: &str,
    secret_key: &str,
    plaintext: &[u8],
) -> Result<ClusterSecretMeta, RtkkError> {
    let encrypted = cipher.encrypt(plaintext)?;
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin secret upsert tx: {e}")))?;
    tx.execute(
        "INSERT INTO cluster_secrets \
            (cluster_id, secret_key, ciphertext, nonce, enc_alg, fingerprint, updated_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT(cluster_id, secret_key) DO UPDATE SET \
            ciphertext = excluded.ciphertext, \
            nonce = excluded.nonce, \
            enc_alg = excluded.enc_alg, \
            fingerprint = excluded.fingerprint, \
            updated_at_ms = excluded.updated_at_ms",
        params![
            cluster_id,
            secret_key,
            encrypted.ciphertext,
            encrypted.nonce.as_slice(),
            ENC_ALG_AES_256_GCM,
            encrypted.fingerprint,
            now,
        ],
    )
    .map_err(|e| {
        RtkkError::Storage(format!("failed to upsert cluster secret {secret_key}: {e}"))
    })?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit secret upsert tx: {e}")))?;

    Ok(ClusterSecretMeta {
        cluster_id: cluster_id.to_owned(),
        secret_key: secret_key.to_owned(),
        enc_alg: ENC_ALG_AES_256_GCM.to_owned(),
        fingerprint: encrypted.fingerprint,
        updated_at_ms: now,
    })
}

fn exec_delete_secret(
    conn: &mut Connection,
    cluster_id: &str,
    secret_key: &str,
) -> Result<bool, RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin secret delete tx: {e}")))?;
    let affected = tx
        .execute(
            "DELETE FROM cluster_secrets WHERE cluster_id = ?1 AND secret_key = ?2",
            params![cluster_id, secret_key],
        )
        .map_err(|e| RtkkError::Storage(format!("failed to delete cluster secret: {e}")))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit secret delete tx: {e}")))?;
    Ok(affected > 0)
}

fn exec_upsert_manifest(
    conn: &mut Connection,
    input: &UpsertManifestInput,
) -> Result<ClusterManifestRecord, RtkkError> {
    let now = now_unix_ms()?;
    let sha = sha256_hex(input.content.as_bytes());
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin manifest upsert tx: {e}")))?;

    tx.execute(
        "INSERT INTO cluster_manifests \
            (cluster_id, name, enabled, apply_order, is_template, content, content_sha256, updated_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT(cluster_id, name) DO UPDATE SET \
            enabled = excluded.enabled, \
            apply_order = excluded.apply_order, \
            is_template = excluded.is_template, \
            content = excluded.content, \
            content_sha256 = excluded.content_sha256, \
            updated_at_ms = excluded.updated_at_ms",
        params![
            input.cluster_id,
            input.name,
            i64::from(input.enabled),
            input.apply_order,
            i64::from(input.is_template),
            input.content,
            sha,
            now,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to upsert cluster manifest: {e}")))?;

    let row_id: i64 = tx
        .query_row(
            "SELECT id FROM cluster_manifests WHERE cluster_id = ?1 AND name = ?2",
            params![input.cluster_id, input.name],
            |row| row.get(0),
        )
        .map_err(|e| RtkkError::Storage(format!("failed to read upserted manifest id: {e}")))?;

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit manifest upsert tx: {e}")))?;

    Ok(ClusterManifestRecord {
        id: row_id,
        cluster_id: input.cluster_id.clone(),
        name: input.name.clone(),
        enabled: input.enabled,
        apply_order: input.apply_order,
        is_template: input.is_template,
        content: input.content.clone(),
        content_sha256: sha,
        updated_at_ms: now,
    })
}

fn exec_delete_manifest(
    conn: &mut Connection,
    cluster_id: &str,
    name: &str,
) -> Result<bool, RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin manifest delete tx: {e}")))?;
    let affected = tx
        .execute(
            "DELETE FROM cluster_manifests WHERE cluster_id = ?1 AND name = ?2",
            params![cluster_id, name],
        )
        .map_err(|e| RtkkError::Storage(format!("failed to delete manifest {name}: {e}")))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit manifest delete tx: {e}")))?;
    Ok(affected > 0)
}

fn exec_create_job(conn: &mut Connection, input: &CreateJobInput) -> Result<JobRecord, RtkkError> {
    let now = now_unix_ms()?;
    let params_str = serde_json::to_string(&input.params_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize job params: {e}")))?;
    let empty_stats = serde_json::json!({});
    let stats_str = serde_json::to_string(&empty_stats)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize empty host_stats: {e}")))?;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin create job tx: {e}")))?;
    tx.execute(
        "INSERT INTO jobs \
            (id, scope, cluster_id, kind, title, concurrency_class, status, params_json, \
             host_stats_json, error, created_at_ms, started_at_ms, finished_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running', ?7, ?8, NULL, ?9, ?9, NULL)",
        params![
            input.id,
            input.scope.as_str(),
            input.cluster_id,
            input.kind,
            input.title,
            input.concurrency_class.as_str(),
            params_str,
            stats_str,
            now,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to insert job {}: {e}", input.id)))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit create job tx: {e}")))?;

    Ok(JobRecord {
        id: input.id.clone(),
        scope: input.scope,
        cluster_id: input.cluster_id.clone(),
        kind: input.kind.clone(),
        title: input.title.clone(),
        concurrency_class: input.concurrency_class,
        status: JobStatus::Running,
        params_json: input.params_json.clone(),
        host_stats_json: empty_stats,
        error: None,
        created_at_ms: now,
        started_at_ms: now,
        finished_at_ms: None,
    })
}

fn exec_update_job_host_stats(
    conn: &mut Connection,
    job_id: &str,
    host_stats_json: &serde_json::Value,
) -> Result<(), RtkkError> {
    let stats_str = serde_json::to_string(host_stats_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize host_stats_json: {e}")))?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin job stats tx: {e}")))?;
    tx.execute(
        "UPDATE jobs SET host_stats_json = ?1 WHERE id = ?2",
        params![stats_str, job_id],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to update job stats {job_id}: {e}")))?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit job stats tx: {e}")))
}

fn exec_finish_job(conn: &mut Connection, input: &FinishJobInput) -> Result<JobRecord, RtkkError> {
    let now = now_unix_ms()?;
    let stats_str = serde_json::to_string(&input.host_stats_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize host_stats_json: {e}")))?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin finish job tx: {e}")))?;

    let updated = tx
        .execute(
            "UPDATE jobs \
             SET status = ?1, host_stats_json = ?2, error = ?3, finished_at_ms = ?4 \
             WHERE id = ?5",
            params![input.status.as_str(), stats_str, input.error, now, input.id,],
        )
        .map_err(|e| RtkkError::Storage(format!("failed to finalize job {}: {e}", input.id)))?;
    if updated == 0 {
        return Err(RtkkError::Storage(format!("job {} not found", input.id)));
    }

    let record = load_job_in_tx(&tx, &input.id)?;
    let pruned = prune_jobs_in_tx(&tx, record.scope, record.cluster_id.as_deref())?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit finish job tx: {e}")))?;

    if pruned > 0 {
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(64);");
    }
    Ok(record)
}

fn find_existing_certificate_in_tx(
    tx: &Transaction<'_>,
    cluster_id: Option<&str>,
    logical_path: &str,
) -> Result<Option<(i64, i64)>, RtkkError> {
    if let Some(cid) = cluster_id {
        tx.query_row(
            "SELECT id, created_at_ms FROM certificates WHERE cluster_id = ?1 AND logical_path = ?2",
            params![cid, logical_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| RtkkError::Storage(format!("failed to query cluster certificate: {e}")))
    } else {
        tx.query_row(
            "SELECT id, created_at_ms FROM certificates WHERE cluster_id IS NULL AND logical_path = ?1",
            params![logical_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| RtkkError::Storage(format!("failed to query global certificate: {e}")))
    }
}

fn exec_upsert_certificate(
    conn: &mut Connection,
    cipher: &SecretCipher,
    input: &UpsertCertificateInput,
) -> Result<CertificateRecord, RtkkError> {
    let now = now_unix_ms()?;
    let sans_str = serde_json::to_string(&input.sans)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize certificate SANs: {e}")))?;
    let cert_sha = sha256_hex(input.cert_pem.as_bytes());
    let (key_ct, key_nonce, key_sha) = if let Some(key_pem) = &input.key_pem {
        let encrypted = cipher.encrypt(key_pem.as_bytes())?;
        let sha = sha256_hex(key_pem.as_bytes());
        (
            Some(encrypted.ciphertext),
            Some(encrypted.nonce.to_vec()),
            Some(sha),
        )
    } else {
        (None, None, None)
    };

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin certificate upsert tx: {e}")))?;

    let existing_row =
        find_existing_certificate_in_tx(&tx, input.cluster_id.as_deref(), &input.logical_path)?;

    let (row_id, created_at_ms) = if let Some((id, created)) = existing_row {
        tx.execute(
            "UPDATE certificates \
             SET cn = ?1, issuer = ?2, is_ca = ?3, sans_json = ?4, \
                 not_before_ms = ?5, not_after_ms = ?6, cert_pem = ?7, cert_sha256 = ?8, \
                 key_ciphertext = ?9, key_nonce = ?10, key_sha256 = ?11, updated_at_ms = ?12 \
             WHERE id = ?13",
            params![
                input.cn,
                input.issuer,
                i64::from(input.is_ca),
                sans_str,
                input.not_before_ms,
                input.not_after_ms,
                input.cert_pem,
                cert_sha,
                key_ct,
                key_nonce,
                key_sha,
                now,
                id,
            ],
        )
        .map_err(|e| RtkkError::Storage(format!("failed to update certificate row: {e}")))?;
        (id, created)
    } else {
        tx.execute(
            "INSERT INTO certificates \
                (cluster_id, logical_path, cn, issuer, is_ca, sans_json, not_before_ms, not_after_ms, \
                 cert_pem, cert_sha256, key_ciphertext, key_nonce, key_sha256, created_at_ms, updated_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
            params![
                input.cluster_id,
                input.logical_path,
                input.cn,
                input.issuer,
                i64::from(input.is_ca),
                sans_str,
                input.not_before_ms,
                input.not_after_ms,
                input.cert_pem,
                cert_sha,
                key_ct,
                key_nonce,
                key_sha,
                now,
            ],
        )
        .map_err(|e| RtkkError::Storage(format!("failed to insert certificate row: {e}")))?;
        (tx.last_insert_rowid(), now)
    };

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit certificate upsert tx: {e}")))?;

    Ok(CertificateRecord {
        id: row_id,
        cluster_id: input.cluster_id.clone(),
        logical_path: input.logical_path.clone(),
        cn: input.cn.clone(),
        issuer: input.issuer.clone(),
        is_ca: input.is_ca,
        sans: input.sans.clone(),
        not_before_ms: input.not_before_ms,
        not_after_ms: input.not_after_ms,
        cert_pem: input.cert_pem.clone(),
        cert_sha256: cert_sha,
        has_private_key: input.key_pem.is_some(),
        key_sha256: key_sha,
        created_at_ms,
        updated_at_ms: now,
    })
}

fn exec_upsert_backup(
    conn: &mut Connection,
    cipher: &SecretCipher,
    cluster_id: &str,
    node_ip: &str,
    category: BackupCategory,
    rel_path: &str,
    plaintext: &[u8],
) -> Result<BackupRecord, RtkkError> {
    let now = now_unix_ms()?;
    let size_bytes = i64::try_from(plaintext.len())
        .map_err(|e| RtkkError::Storage(format!("backup payload size overflow: {e}")))?;
    let sha = sha256_hex(plaintext);
    let encrypted = cipher.encrypt(plaintext)?;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin backup upsert tx: {e}")))?;

    tx.execute(
        "INSERT INTO backups \
            (cluster_id, node_ip, category, rel_path, ciphertext, nonce, size_bytes, sha256, collected_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
         ON CONFLICT(cluster_id, rel_path) DO UPDATE SET \
            node_ip = excluded.node_ip, \
            category = excluded.category, \
            ciphertext = excluded.ciphertext, \
            nonce = excluded.nonce, \
            size_bytes = excluded.size_bytes, \
            sha256 = excluded.sha256, \
            collected_at_ms = excluded.collected_at_ms",
        params![
            cluster_id,
            node_ip,
            category.as_str(),
            rel_path,
            encrypted.ciphertext,
            encrypted.nonce.as_slice(),
            size_bytes,
            sha,
            now,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to upsert backup {rel_path}: {e}")))?;

    let row_id: i64 = tx
        .query_row(
            "SELECT id FROM backups WHERE cluster_id = ?1 AND rel_path = ?2",
            params![cluster_id, rel_path],
            |row| row.get(0),
        )
        .map_err(|e| RtkkError::Storage(format!("failed to read backup id: {e}")))?;

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit backup upsert tx: {e}")))?;

    Ok(BackupRecord {
        id: row_id,
        cluster_id: cluster_id.to_owned(),
        node_ip: node_ip.to_owned(),
        category,
        rel_path: rel_path.to_owned(),
        size_bytes,
        sha256: sha,
        collected_at_ms: now,
    })
}

fn exec_create_inspection(
    conn: &mut Connection,
    input: &CreateInspectionInput,
) -> Result<InspectionRecord, RtkkError> {
    if !(0..=100).contains(&input.score) {
        return Err(RtkkError::Storage(format!(
            "inspection score out of range 0..=100: {}",
            input.score
        )));
    }
    let now = now_unix_ms()?;
    let summary_str = serde_json::to_string(&input.summary_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize summary_json: {e}")))?;
    let findings_str = serde_json::to_string(&input.findings_json)
        .map_err(|e| RtkkError::Storage(format!("failed to serialize findings_json: {e}")))?;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin inspection insert tx: {e}")))?;

    tx.execute(
        "INSERT INTO cluster_inspections \
            (cluster_id, trigger_source, status, score, summary_json, findings_json, duration_ms, created_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            input.cluster_id,
            input.trigger_source.as_str(),
            input.status.as_str(),
            input.score,
            summary_str,
            findings_str,
            input.duration_ms,
            now,
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to insert cluster inspection: {e}")))?;
    let row_id = tx.last_insert_rowid();

    let next_cluster_status = match input.status {
        InspectionStatus::Healthy => ClusterStatus::Healthy,
        InspectionStatus::Warn => ClusterStatus::Degraded,
        InspectionStatus::Critical | InspectionStatus::Unreachable => ClusterStatus::Error,
    };

    tx.execute(
        "UPDATE clusters \
         SET health_score = ?1, \
             last_inspected_ms = ?2, \
             status = CASE WHEN status = 'running' THEN status ELSE ?3 END, \
             updated_at_ms = ?2 \
         WHERE id = ?4 \
           AND (?5 <> 'scheduled' OR monitor_enabled = 1)",
        params![
            input.score,
            now,
            next_cluster_status.as_str(),
            input.cluster_id,
            input.trigger_source.as_str(),
        ],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to update cluster health summary: {e}")))?;

    let pruned = prune_inspections_in_tx(&tx, &input.cluster_id)?;
    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit inspection insert tx: {e}")))?;

    if pruned > 0 {
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(64);");
    }

    Ok(InspectionRecord {
        id: row_id,
        cluster_id: input.cluster_id.clone(),
        trigger_source: input.trigger_source,
        status: input.status,
        score: input.score,
        summary_json: input.summary_json.clone(),
        findings_json: input.findings_json.clone(),
        duration_ms: input.duration_ms,
        created_at_ms: now,
    })
}

fn exec_finalize_cluster_cleanup(
    conn: &mut Connection,
    cluster_id: &str,
    wipe_backups: bool,
) -> Result<(), RtkkError> {
    let now = now_unix_ms()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin cleanup finalize tx: {e}")))?;

    let mut deleted_rows = tx
        .execute(
            "DELETE FROM certificates \
             WHERE cluster_id = ?1 \
               AND logical_path NOT GLOB 'custom/*'",
            params![cluster_id],
        )
        .map_err(|e| {
            RtkkError::Storage(format!("failed to purge orchestration certificates: {e}"))
        })?;

    if wipe_backups {
        let backups_deleted = tx
            .execute(
                "DELETE FROM backups WHERE cluster_id = ?1",
                params![cluster_id],
            )
            .map_err(|e| RtkkError::Storage(format!("failed to purge cluster backups: {e}")))?;
        deleted_rows = deleted_rows.saturating_add(backups_deleted);
    }

    tx.execute(
        "UPDATE clusters \
         SET status = CASE WHEN configured = 1 THEN 'configured' ELSE 'draft' END, \
             health_score = NULL, \
             last_inspected_ms = NULL, \
             monitor_enabled = 0, \
             updated_at_ms = ?2 \
         WHERE id = ?1",
        params![cluster_id, now],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to reset cluster runtime state: {e}")))?;

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit cleanup finalize tx: {e}")))?;

    if deleted_rows > 0 {
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(64);");
    }

    Ok(())
}

fn read_retention_limit(tx: &Transaction<'_>, key: &str, default_val: i64) -> i64 {
    let raw: Option<String> = tx
        .query_row(
            "SELECT value_json FROM system_settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    raw.and_then(|s| serde_json::from_str::<i64>(&s).ok())
        .filter(|&v| v > 0)
        .unwrap_or(default_val)
}

fn prune_jobs_in_tx(
    tx: &Transaction<'_>,
    scope: JobScope,
    cluster_id: Option<&str>,
) -> Result<usize, RtkkError> {
    let keep = read_retention_limit(
        tx,
        SETTING_MAX_JOBS_PER_CLUSTER,
        DEFAULT_MAX_JOBS_PER_CLUSTER,
    );
    match (scope, cluster_id) {
        (JobScope::Cluster, Some(cid)) => tx
            .execute(
                "DELETE FROM jobs \
                 WHERE id IN ( \
                     SELECT id FROM jobs \
                     WHERE scope = 'cluster' AND cluster_id = ?1 AND status != 'running' \
                     ORDER BY created_at_ms DESC, rowid DESC \
                     LIMIT -1 OFFSET ?2 \
                 )",
                params![cid, keep],
            )
            .map_err(|e| RtkkError::Storage(format!("failed to prune cluster jobs: {e}"))),
        (JobScope::Global, _) => tx
            .execute(
                "DELETE FROM jobs \
                 WHERE id IN ( \
                     SELECT id FROM jobs \
                     WHERE scope = 'global' AND status != 'running' \
                     ORDER BY created_at_ms DESC, rowid DESC \
                     LIMIT -1 OFFSET ?1 \
                 )",
                params![keep],
            )
            .map_err(|e| RtkkError::Storage(format!("failed to prune global jobs: {e}"))),
        (JobScope::Cluster, None) => Ok(0),
    }
}

fn prune_inspections_in_tx(tx: &Transaction<'_>, cluster_id: &str) -> Result<usize, RtkkError> {
    let keep = read_retention_limit(
        tx,
        SETTING_MAX_INSPECTIONS_PER_CLUSTER,
        DEFAULT_MAX_INSPECTIONS_PER_CLUSTER,
    );
    tx.execute(
        "DELETE FROM cluster_inspections \
         WHERE id IN ( \
             SELECT id FROM cluster_inspections \
             WHERE cluster_id = ?1 \
             ORDER BY created_at_ms DESC, id DESC \
             LIMIT -1 OFFSET ?2 \
         )",
        params![cluster_id, keep],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to prune cluster inspections: {e}")))
}

fn load_cluster_in_tx(tx: &Transaction<'_>, cluster_id: &str) -> Result<ClusterRecord, RtkkError> {
    tx.query_row(
        "SELECT id, name, description, status, configured, current_revision, health_score, \
                last_inspected_ms, monitor_enabled, monitor_interval_s, \
                created_at_ms, updated_at_ms \
         FROM clusters WHERE id = ?1",
        params![cluster_id],
        |row| {
            let status_raw: String = row.get(3)?;
            let configured_int: i64 = row.get(4)?;
            let mon_en_int: i64 = row.get(8)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                status_raw,
                configured_int,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<i64>>(6)?,
                row.get::<_, Option<i64>>(7)?,
                mon_en_int,
                row.get::<_, i64>(9)?,
                row.get::<_, i64>(10)?,
                row.get::<_, i64>(11)?,
            ))
        },
    )
    .optional()
    .map_err(|e| RtkkError::Storage(format!("failed to query cluster {cluster_id}: {e}")))?
    .ok_or_else(|| RtkkError::Storage(format!("cluster {cluster_id} not found")))
    .and_then(|tup| {
        let status = ClusterStatus::parse_db(&tup.3)
            .ok_or_else(|| RtkkError::Storage(format!("invalid cluster status: {}", tup.3)))?;
        Ok(ClusterRecord {
            id: tup.0,
            name: tup.1,
            description: tup.2,
            status,
            configured: tup.4 != 0,
            current_revision: tup.5,
            health_score: tup.6,
            last_inspected_ms: tup.7,
            monitor_enabled: tup.8 != 0,
            monitor_interval_s: tup.9,
            created_at_ms: tup.10,
            updated_at_ms: tup.11,
        })
    })
}

fn load_job_in_tx(tx: &Transaction<'_>, job_id: &str) -> Result<JobRecord, RtkkError> {
    let row = tx
        .query_row(
            "SELECT id, scope, cluster_id, kind, title, concurrency_class, status, \
                    params_json, host_stats_json, error, created_at_ms, started_at_ms, finished_at_ms \
             FROM jobs WHERE id = ?1",
            params![job_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, i64>(10)?,
                    r.get::<_, i64>(11)?,
                    r.get::<_, Option<i64>>(12)?,
                ))
            },
        )
        .map_err(|e| RtkkError::Storage(format!("failed to load job {job_id}: {e}")))?;

    let scope = JobScope::parse_db(&row.1)
        .ok_or_else(|| RtkkError::Storage(format!("invalid job scope: {}", row.1)))?;
    let concurrency_class = crate::db::models::ConcurrencyClass::parse_db(&row.5)
        .ok_or_else(|| RtkkError::Storage(format!("invalid concurrency_class: {}", row.5)))?;
    let status = JobStatus::parse_db(&row.6)
        .ok_or_else(|| RtkkError::Storage(format!("invalid job status: {}", row.6)))?;

    Ok(JobRecord {
        id: row.0,
        scope,
        cluster_id: row.2,
        kind: row.3,
        title: row.4,
        concurrency_class,
        status,
        params_json: parse_json_str(&row.7, "params_json")?,
        host_stats_json: parse_json_str(&row.8, "host_stats_json")?,
        error: row.9,
        created_at_ms: row.10,
        started_at_ms: row.11,
        finished_at_ms: row.12,
    })
}

fn parse_json_str(raw: &str, field: &str) -> Result<serde_json::Value, RtkkError> {
    serde_json::from_str(raw)
        .map_err(|e| RtkkError::Storage(format!("corrupted JSON in {field}: {e}")))
}
