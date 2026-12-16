//! `SQLite` connection `PRAGMA` setup, schema migrations, and crash recovery.

use crate::error::RtkkError;
use rusqlite::{Connection, OptionalExtension as _, params};

const MIGRATION_0001_VERSION: i64 = 1;
const MIGRATION_0001_NAME: &str = "0001_init_v1_platform";

const MIGRATION_0002_VERSION: i64 = 2;
const MIGRATION_0002_NAME: &str = "0002_sqlite_first_overrides";

const MIGRATION_0003_VERSION: i64 = 3;
const MIGRATION_0003_NAME: &str = "0003_drop_stack_profiles";

const DDL_0002_ASSET_OVERRIDES: &str = r"
CREATE TABLE IF NOT EXISTS asset_overrides (
    asset_path TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('playbook', 'role_tasks', 'role_defaults', 'template', 'images_spec')),
    logical_name TEXT NOT NULL,
    format TEXT NOT NULL CHECK (format IN ('yaml', 'gtmpl')),
    content TEXT NOT NULL,
    content_sha256 TEXT NOT NULL,
    base_builtin_sha256 TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('webui', 'import')),
    note TEXT NOT NULL DEFAULT '',
    updated_at_ms INTEGER NOT NULL
);
";

const DDL_0003_REBUILD_CLUSTERS_WITHOUT_STACK: &str = r"
DROP INDEX IF EXISTS idx_clusters_stack_profile;

CREATE TABLE clusters_new (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL CHECK (status IN ('draft','configured','running','healthy','degraded','error')),
    configured INTEGER NOT NULL DEFAULT 0 CHECK (configured IN (0,1)),
    current_revision INTEGER NOT NULL DEFAULT 0,
    health_score INTEGER CHECK (health_score IS NULL OR (health_score >= 0 AND health_score <= 100)),
    last_inspected_ms INTEGER,
    monitor_enabled INTEGER NOT NULL DEFAULT 0 CHECK (monitor_enabled IN (0,1)),
    monitor_interval_s INTEGER NOT NULL DEFAULT 300 CHECK (monitor_interval_s >= 300),
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

INSERT INTO clusters_new
    (id, name, description, status, configured, current_revision, health_score,
     last_inspected_ms, monitor_enabled, monitor_interval_s, created_at_ms, updated_at_ms)
SELECT
    id, name, description, status, configured, current_revision, health_score,
    last_inspected_ms, monitor_enabled, monitor_interval_s, created_at_ms, updated_at_ms
FROM clusters;

DROP TABLE clusters;
ALTER TABLE clusters_new RENAME TO clusters;
";

const DDL_0001_INIT_V1_PLATFORM: &str = r"
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    applied_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS system_settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS clusters (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL CHECK (status IN ('draft','configured','running','healthy','degraded','error')),
    configured INTEGER NOT NULL DEFAULT 0 CHECK (configured IN (0,1)),
    current_revision INTEGER NOT NULL DEFAULT 0,
    health_score INTEGER CHECK (health_score IS NULL OR (health_score >= 0 AND health_score <= 100)),
    last_inspected_ms INTEGER,
    monitor_enabled INTEGER NOT NULL DEFAULT 0 CHECK (monitor_enabled IN (0,1)),
    monitor_interval_s INTEGER NOT NULL DEFAULT 300 CHECK (monitor_interval_s >= 300),
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS cluster_config_revisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    cluster_id TEXT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    vars_json TEXT NOT NULL,
    hosts_json TEXT NOT NULL,
    roles_json TEXT NOT NULL,
    role_vars_json TEXT NOT NULL,
    change_note TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL CHECK (source IN ('webui','api_put','api_patch','yaml_import','clone','rollback','scale')),
    created_at_ms INTEGER NOT NULL,
    UNIQUE(cluster_id, revision)
);

CREATE INDEX IF NOT EXISTS idx_cluster_revisions_lookup
    ON cluster_config_revisions(cluster_id, revision DESC);

CREATE TABLE IF NOT EXISTS cluster_secrets (
    cluster_id TEXT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    secret_key TEXT NOT NULL,
    ciphertext BLOB NOT NULL,
    nonce BLOB NOT NULL CHECK (length(nonce) = 12),
    enc_alg TEXT NOT NULL DEFAULT 'aes-256-gcm',
    fingerprint TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY(cluster_id, secret_key)
);

CREATE TABLE IF NOT EXISTS builtin_assets (
    asset_path TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('playbook','role_tasks','role_defaults','template','images_spec','skeleton')),
    logical_name TEXT NOT NULL,
    format TEXT NOT NULL CHECK (format IN ('yaml','gtmpl')),
    builtin_version TEXT NOT NULL,
    content TEXT NOT NULL,
    content_sha256 TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE(kind, logical_name)
);

CREATE TABLE IF NOT EXISTS cluster_manifests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    cluster_id TEXT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    apply_order INTEGER NOT NULL DEFAULT 100,
    is_template INTEGER NOT NULL DEFAULT 0 CHECK (is_template IN (0,1)),
    content TEXT NOT NULL,
    content_sha256 TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE(cluster_id, name)
);

CREATE INDEX IF NOT EXISTS idx_cluster_manifests_order
    ON cluster_manifests(cluster_id, enabled, apply_order, name);

CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('cluster','global')),
    cluster_id TEXT REFERENCES clusters(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    concurrency_class TEXT NOT NULL CHECK (concurrency_class IN ('mutating','readonly')),
    status TEXT NOT NULL CHECK (status IN ('running','succeeded','failed','cancelled')),
    params_json TEXT NOT NULL,
    host_stats_json TEXT NOT NULL,
    error TEXT,
    created_at_ms INTEGER NOT NULL,
    started_at_ms INTEGER NOT NULL,
    finished_at_ms INTEGER,
    CHECK (
        (scope = 'global' AND cluster_id IS NULL)
        OR (scope = 'cluster' AND cluster_id IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_jobs_cluster_created
    ON jobs(cluster_id, created_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_jobs_global_created
    ON jobs(scope, created_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_jobs_status
    ON jobs(status, created_at_ms DESC);

CREATE TABLE IF NOT EXISTS job_events (
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    ts_ms INTEGER NOT NULL,
    event_kind TEXT NOT NULL,
    host TEXT,
    failed INTEGER NOT NULL DEFAULT 0 CHECK (failed IN (0,1)),
    payload_json TEXT NOT NULL,
    PRIMARY KEY(job_id, seq)
);

CREATE INDEX IF NOT EXISTS idx_job_events_failed
    ON job_events(job_id, failed, seq);

CREATE TABLE IF NOT EXISTS certificates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    cluster_id TEXT REFERENCES clusters(id) ON DELETE CASCADE,
    logical_path TEXT NOT NULL,
    cn TEXT NOT NULL,
    issuer TEXT NOT NULL,
    is_ca INTEGER NOT NULL DEFAULT 0 CHECK (is_ca IN (0,1)),
    sans_json TEXT NOT NULL,
    not_before_ms INTEGER NOT NULL,
    not_after_ms INTEGER NOT NULL,
    cert_pem TEXT NOT NULL,
    cert_sha256 TEXT NOT NULL,
    key_ciphertext BLOB,
    key_nonce BLOB CHECK (key_ciphertext IS NULL OR length(key_nonce) = 12),
    key_sha256 TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_certificates_cluster_path
    ON certificates(cluster_id, logical_path)
    WHERE cluster_id IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_certificates_global_path
    ON certificates(logical_path)
    WHERE cluster_id IS NULL;

CREATE TABLE IF NOT EXISTS backups (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    cluster_id TEXT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    node_ip TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN ('kubeconfig','pki','systemd','containerd','manifest')),
    rel_path TEXT NOT NULL,
    ciphertext BLOB NOT NULL,
    nonce BLOB NOT NULL CHECK (length(nonce) = 12),
    size_bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    collected_at_ms INTEGER NOT NULL,
    UNIQUE(cluster_id, rel_path)
);

CREATE TABLE IF NOT EXISTS cluster_inspections (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    cluster_id TEXT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    trigger_source TEXT NOT NULL CHECK (trigger_source IN ('manual','scheduled','post_deploy','post_harden')),
    status TEXT NOT NULL CHECK (status IN ('healthy','warn','critical','unreachable')),
    score INTEGER NOT NULL CHECK (score >= 0 AND score <= 100),
    summary_json TEXT NOT NULL,
    findings_json TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_inspections_cluster_time
    ON cluster_inspections(cluster_id, created_at_ms DESC);
";

/// Applies database-level creation pragmas (`auto_vacuum = INCREMENTAL` and `journal_mode = WAL`).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if executing any pragma fails.
pub fn apply_bootstrap_pragmas(conn: &Connection) -> Result<(), RtkkError> {
    conn.execute_batch(
        "PRAGMA auto_vacuum = INCREMENTAL;\n\
         PRAGMA journal_mode = WAL;",
    )
    .map_err(|e| RtkkError::Storage(format!("failed to apply SQLite bootstrap pragmas: {e}")))
}

/// Applies mandatory per-connection pragmas on every writer and reader connection.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if executing any pragma fails.
pub fn apply_connection_pragmas(conn: &Connection, read_only: bool) -> Result<(), RtkkError> {
    let batch = if read_only {
        "PRAGMA foreign_keys = ON;\n\
         PRAGMA busy_timeout = 5000;\n\
         PRAGMA synchronous = NORMAL;\n\
         PRAGMA query_only = ON;"
    } else {
        "PRAGMA foreign_keys = ON;\n\
         PRAGMA busy_timeout = 5000;\n\
         PRAGMA synchronous = NORMAL;"
    };
    conn.execute_batch(batch)
        .map_err(|e| RtkkError::Storage(format!("failed to apply SQLite connection pragmas: {e}")))
}

fn inline_bound_stacks_into_latest_revisions(
    tx: &rusqlite::Transaction<'_>,
) -> Result<(), RtkkError> {
    let mut stmt = tx
        .prepare(
            "SELECT c.id, c.current_revision, s.arch, s.versions_json, s.extra_images_json \
             FROM clusters c \
             INNER JOIN stack_profiles s ON c.stack_profile_id = s.id",
        )
        .map_err(|e| {
            RtkkError::Storage(format!("migration 0003 query bound clusters failed: {e}"))
        })?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| {
            RtkkError::Storage(format!("migration 0003 map bound clusters failed: {e}"))
        })?;

    let mut bound: Vec<(String, i64, String, String, String)> = Vec::new();
    for item in rows {
        bound.push(item.map_err(|e| {
            RtkkError::Storage(format!("migration 0003 read bound cluster row failed: {e}"))
        })?);
    }
    drop(stmt);

    for (cluster_id, current_rev, arch, versions_raw, extra_raw) in bound {
        if current_rev <= 0 {
            continue;
        }
        let rev_row: Option<(i64, String)> = tx
            .query_row(
                "SELECT id, vars_json FROM cluster_config_revisions \
                 WHERE cluster_id = ?1 AND revision = ?2",
                params![cluster_id, current_rev],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| RtkkError::Storage(format!("migration 0003 load revision failed: {e}")))?;
        let Some((rev_id, vars_raw)) = rev_row else {
            continue;
        };

        let mut base = serde_json::Map::new();
        if let Ok(serde_json::Value::Object(versions_map)) =
            serde_json::from_str::<serde_json::Value>(&versions_raw)
        {
            for (k, v) in versions_map {
                base.insert(k, v);
            }
        }
        if !arch.trim().is_empty() {
            base.insert(
                "download_arch".to_owned(),
                serde_json::Value::String(arch.trim().to_owned()),
            );
        }
        if let Ok(serde_json::Value::Array(extras)) =
            serde_json::from_str::<serde_json::Value>(&extra_raw)
            && !extras.is_empty()
        {
            base.insert("extra_images".to_owned(), serde_json::Value::Array(extras));
        }

        let mut merged = serde_json::Value::Object(base);
        if let Ok(existing_vars) = serde_json::from_str::<serde_json::Value>(&vars_raw)
            && existing_vars.is_object()
        {
            crate::inventory::deep_merge_json_value(&mut merged, &existing_vars);
        }
        let merged_str = serde_json::to_string(&merged).map_err(|e| {
            RtkkError::Storage(format!("migration 0003 serialize merged vars failed: {e}"))
        })?;
        tx.execute(
            "UPDATE cluster_config_revisions SET vars_json = ?1 WHERE id = ?2",
            params![merged_str, rev_id],
        )
        .map_err(|e| {
            RtkkError::Storage(format!("migration 0003 update revision vars failed: {e}"))
        })?;
    }
    Ok(())
}

fn is_migration_applied(tx: &rusqlite::Transaction<'_>, version: i64) -> Result<bool, RtkkError> {
    let applied: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = ?1",
            params![version],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| RtkkError::Storage(format!("failed to query schema_migrations: {e}")))?;
    Ok(applied.is_some())
}

fn record_migration(
    tx: &rusqlite::Transaction<'_>,
    version: i64,
    name: &str,
    now_ms: i64,
) -> Result<(), RtkkError> {
    tx.execute(
        "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
        params![version, name, now_ms],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to record migration {version:04}: {e}")))?;
    Ok(())
}

fn apply_migration_0003(tx: &rusqlite::Transaction<'_>, now_ms: i64) -> Result<(), RtkkError> {
    if is_migration_applied(tx, MIGRATION_0003_VERSION)? {
        return Ok(());
    }
    let has_stack_table: bool = tx
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'stack_profiles'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(|e| RtkkError::Storage(format!("migration 0003 table probe failed: {e}")))?
        .is_some();
    let has_stack_col: bool = tx
        .query_row(
            "SELECT 1 FROM pragma_table_info('clusters') WHERE name = 'stack_profile_id'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(|e| RtkkError::Storage(format!("migration 0003 column probe failed: {e}")))?
        .is_some();

    if has_stack_table && has_stack_col {
        inline_bound_stacks_into_latest_revisions(tx)?;
    }
    if has_stack_col {
        tx.execute_batch(DDL_0003_REBUILD_CLUSTERS_WITHOUT_STACK)
            .map_err(|e| {
                RtkkError::Storage(format!("migration 0003 clusters rebuild failed: {e}"))
            })?;
    }
    if has_stack_table {
        tx.execute_batch("DROP TABLE IF EXISTS stack_profiles;")
            .map_err(|e| {
                RtkkError::Storage(format!("migration 0003 drop stack_profiles failed: {e}"))
            })?;
    }
    record_migration(tx, MIGRATION_0003_VERSION, MIGRATION_0003_NAME, now_ms)
}

/// Runs idempotent `SQLite` schema migrations (`0001` through `0003`) safely.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if any migration transaction or foreign-key integrity check fails.
pub fn run_migrations(conn: &mut Connection, now_ms: i64) -> Result<(), RtkkError> {
    conn.execute_batch("PRAGMA foreign_keys = OFF;")
        .map_err(|e| {
            RtkkError::Storage(format!("failed to disable foreign_keys for migration: {e}"))
        })?;

    let mig_res: Result<(), RtkkError> = (|| {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| {
                RtkkError::Storage(format!("failed to begin migration transaction: {e}"))
            })?;

        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (\n\
                 version INTEGER PRIMARY KEY,\n\
                 name TEXT NOT NULL,\n\
                 applied_at_ms INTEGER NOT NULL\n\
             );",
        )
        .map_err(|e| {
            RtkkError::Storage(format!("failed to ensure schema_migrations table: {e}"))
        })?;

        if !is_migration_applied(&tx, MIGRATION_0001_VERSION)? {
            tx.execute_batch(DDL_0001_INIT_V1_PLATFORM)
                .map_err(|e| RtkkError::Storage(format!("migration 0001 DDL failed: {e}")))?;
            record_migration(&tx, MIGRATION_0001_VERSION, MIGRATION_0001_NAME, now_ms)?;
        }

        if !is_migration_applied(&tx, MIGRATION_0002_VERSION)? {
            tx.execute_batch(DDL_0002_ASSET_OVERRIDES)
                .map_err(|e| RtkkError::Storage(format!("migration 0002 DDL failed: {e}")))?;
            record_migration(&tx, MIGRATION_0002_VERSION, MIGRATION_0002_NAME, now_ms)?;
        }

        apply_migration_0003(&tx, now_ms)?;

        tx.commit().map_err(|e| {
            RtkkError::Storage(format!("failed to commit migration transaction: {e}"))
        })?;
        Ok(())
    })();

    let fk_restore = conn.execute_batch("PRAGMA foreign_keys = ON;");
    mig_res?;
    fk_restore.map_err(|e| RtkkError::Storage(format!("failed to re-enable foreign_keys: {e}")))?;

    let fk_violation: Option<String> = conn
        .query_row("PRAGMA foreign_key_check", [], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(|e| RtkkError::Storage(format!("foreign_key_check failed: {e}")))?;
    if let Some(table_name) = fk_violation {
        return Err(RtkkError::Storage(format!(
            "SQLite foreign_key_check violation detected in table '{table_name}'"
        )));
    }
    Ok(())
}

/// Marks any stale `running` jobs left behind by an unclean daemon exit as `failed`.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if the update statement fails.
pub fn recover_interrupted_jobs(conn: &Connection, now_ms: i64) -> Result<usize, RtkkError> {
    conn.execute(
        "UPDATE jobs \
         SET status = 'failed', \
             error = 'daemon_restarted_during_execution', \
             finished_at_ms = ?1 \
         WHERE status = 'running'",
        params![now_ms],
    )
    .map_err(|e| RtkkError::Storage(format!("failed to recover interrupted jobs: {e}")))
}
