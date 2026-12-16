//! Embedded `SQLite` multi-cluster persistence, `AES-256-GCM` encryption, and `AssetStore` interface.

pub mod artifact_paths;
pub mod assets;
pub mod cipher;
pub mod models;
pub mod reader;
pub mod recommended_stacks;
pub mod schema;
pub mod writer;

use crate::db::assets::reconcile_builtin_assets;
use crate::db::cipher::{CIPHER_CANARY_SETTING_KEY, SecretCipher, set_file_mode_0600};
use crate::db::models::{
    ArtifactSources, AssetFormat, AssetKind, AssetOverrideRecord, AssetOverrideSource,
    BackupCategory, BackupRecord, BackupWithContent, BuiltinAssetRecord, CertificatePair,
    CertificateRecord, ClusterManifestRecord, ClusterRecord, ClusterRevisionRecord,
    ClusterSecretMeta, ClusterStatus, ConcurrencyClass, CreateClusterInput, CreateInspectionInput,
    CreateJobInput, CreateRevisionInput, EffectiveAssetDetail, FinishJobInput, InspectionRecord,
    InspectionStatus, InspectionTrigger, JobEventRecord, JobListFilter, JobRecord, JobScope,
    JobStatus, ReconcileReport, RevisionSource, SystemOverviewStats, UpdateClusterInput,
    UpsertAssetOverrideInput, UpsertCertificateInput, UpsertManifestInput,
};
use crate::db::reader::DbReaderPool;
use crate::db::recommended_stacks::ARTIFACT_SOURCES_SETTING_KEY;
use crate::db::schema::{
    apply_bootstrap_pragmas, apply_connection_pragmas, recover_interrupted_jobs, run_migrations,
};
use crate::db::writer::{DbWriterHandle, WriteCmd, now_unix_ms};
use crate::error::RtkkError;
use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

/// Boxed `Send` future alias used by the object-safe [`AssetStore`] trait.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Canonical `<data_dir>` directory and file permission layout for the `v1.0` platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirLayout {
    root: PathBuf,
    token_file: PathBuf,
    master_key_file: PathBuf,
}

impl DataDirLayout {
    /// Creates a [`DataDirLayout`] rooted at `data_dir` with default `admin.token` and `master.key`.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let root = data_dir.into();
        let token_file = root.join("admin.token");
        let master_key_file = root.join("master.key");
        Self {
            root,
            token_file,
            master_key_file,
        }
    }

    /// Creates a [`DataDirLayout`] with optional overrides for `--token-file` and `--master-key-file`.
    #[must_use]
    pub fn with_overrides(
        data_dir: impl Into<PathBuf>,
        token_file: Option<PathBuf>,
        master_key_file: Option<PathBuf>,
    ) -> Self {
        let root = data_dir.into();
        let resolved_token = token_file.unwrap_or_else(|| root.join("admin.token"));
        let resolved_master = master_key_file.unwrap_or_else(|| root.join("master.key"));
        Self {
            root,
            token_file: resolved_token,
            master_key_file: resolved_master,
        }
    }

    /// Returns `<data_dir>` root path (`0700`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns `<data_dir>/rtkk.db` (`0600`).
    #[must_use]
    pub fn db_path(&self) -> PathBuf {
        self.root.join("rtkk.db")
    }

    /// Returns the configured admin token path (`0600`).
    #[must_use]
    pub fn token_file(&self) -> &Path {
        &self.token_file
    }

    /// Returns the configured 32-byte master key path (`0600`).
    #[must_use]
    pub fn master_key_file(&self) -> &Path {
        &self.master_key_file
    }

    /// Returns `<data_dir>/known_hosts` (`0600`).
    #[must_use]
    pub fn known_hosts_path(&self) -> PathBuf {
        self.root.join("known_hosts")
    }

    /// Returns `<data_dir>/downloads` (`0755`).
    #[must_use]
    pub fn downloads_dir(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// Returns `<data_dir>/downloads/bin`.
    #[must_use]
    pub fn downloads_bin_dir(&self) -> PathBuf {
        self.downloads_dir().join("bin")
    }

    /// Returns `<data_dir>/downloads/tar`.
    #[must_use]
    pub fn downloads_tar_dir(&self) -> PathBuf {
        self.downloads_dir().join("tar")
    }

    /// Returns `<data_dir>/downloads/images`.
    #[must_use]
    pub fn downloads_images_dir(&self) -> PathBuf {
        self.downloads_dir().join("images")
    }

    /// Returns `<data_dir>/downloads/v2`.
    #[must_use]
    pub fn downloads_v2_dir(&self) -> PathBuf {
        self.downloads_dir().join("v2")
    }

    /// Creates required directories and enforces hardened Unix file/directory permissions.
    ///
    /// - `<data_dir>`: `0700`
    /// - `<data_dir>/downloads/{bin,tar,images,v2}`: `0755`
    /// - `<data_dir>/known_hosts`: created empty if missing, forced `0600`
    /// - `<data_dir>/rtkk.db`, `admin.token`, `master.key`: forced `0600` if already present
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if directory creation or permission enforcement fails.
    pub fn ensure_initialized(&self) -> Result<(), RtkkError> {
        std::fs::create_dir_all(&self.root).map_err(|e| {
            RtkkError::Storage(format!(
                "failed to create data_dir {}: {e}",
                self.root.display()
            ))
        })?;
        set_dir_mode(&self.root, 0o700)?;

        for dir in [
            self.downloads_dir(),
            self.downloads_bin_dir(),
            self.downloads_tar_dir(),
            self.downloads_images_dir(),
            self.downloads_v2_dir(),
        ] {
            std::fs::create_dir_all(&dir).map_err(|e| {
                RtkkError::Storage(format!(
                    "failed to create downloads directory {}: {e}",
                    dir.display()
                ))
            })?;
            set_dir_mode(&dir, 0o755)?;
        }

        let known_hosts = self.known_hosts_path();
        if !known_hosts.exists() {
            std::fs::write(&known_hosts, b"").map_err(|e| {
                RtkkError::Storage(format!(
                    "failed to initialize known_hosts {}: {e}",
                    known_hosts.display()
                ))
            })?;
        }
        set_file_mode_0600(&known_hosts)?;

        for sensitive in [
            self.db_path(),
            self.token_file.clone(),
            self.master_key_file.clone(),
        ] {
            if sensitive.exists() {
                set_file_mode_0600(&sensitive)?;
            }
        }

        Ok(())
    }
}

/// Object-safe asynchronous store interface consumed by diskless playbook and task engines.
pub trait AssetStore: Send + Sync {
    /// Fetches a read-only official asset by normalized `asset_path`.
    fn get_builtin_asset<'a>(
        &'a self,
        asset_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<BuiltinAssetRecord>, RtkkError>>;

    /// Lists all official `template` assets (`templates/*.gtmpl`).
    fn list_builtin_templates(&self) -> BoxFuture<'_, Result<Vec<BuiltinAssetRecord>, RtkkError>>;

    /// Fetches a custom cluster manifest by `(cluster_id, name)`.
    fn get_cluster_manifest<'a>(
        &'a self,
        cluster_id: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<ClusterManifestRecord>, RtkkError>>;

    /// Lists enabled custom manifests for a cluster ordered by `(apply_order ASC, name ASC)`.
    fn list_enabled_cluster_manifests<'a>(
        &'a self,
        cluster_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<ClusterManifestRecord>, RtkkError>>;

    /// Decrypts a cluster secret by `(cluster_id, secret_key)` in memory.
    fn decrypt_cluster_secret<'a>(
        &'a self,
        cluster_id: &'a str,
        secret_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, RtkkError>>;

    /// Fetches a certificate and its decrypted private key (if present) by scope and `logical_path`.
    fn get_certificate_pair<'a>(
        &'a self,
        cluster_id: Option<&'a str>,
        logical_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<CertificatePair>, RtkkError>>;

    /// Inserts or updates a certificate and encrypts its private key (if provided).
    fn upsert_certificate_pair(
        &self,
        input: UpsertCertificateInput,
    ) -> BoxFuture<'_, Result<CertificateRecord, RtkkError>>;

    /// Returns the stored plaintext `SHA-256` digest of an existing encrypted backup snapshot.
    fn get_backup_sha256<'a>(
        &'a self,
        cluster_id: &'a str,
        rel_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, RtkkError>>;

    /// Encrypts and upserts a node backup snapshot into `backups`.
    fn upsert_encrypted_backup<'a>(
        &'a self,
        cluster_id: &'a str,
        node_ip: &'a str,
        category: BackupCategory,
        rel_path: &'a str,
        plaintext: Vec<u8>,
    ) -> BoxFuture<'a, Result<BackupRecord, RtkkError>>;

    /// Safely resolves a relative path inside `<data_dir>/downloads/`, rejecting traversal or symlink escape.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if `rel_path` escapes `<data_dir>/downloads/`.
    fn resolve_download_path(&self, rel_path: &str) -> Result<PathBuf, RtkkError>;
}

/// Startup reconciliation and crash recovery statistics reported by [`SqliteStore::open`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartupReport {
    /// Built-in asset reconciliation counts.
    pub assets: ReconcileReport,
    /// Number of previously `running` jobs converged to `failed` on startup.
    pub recovered_jobs: usize,
}

/// Main multi-cluster `SQLite` storage facade combining single-writer thread, reader pool, and `AES-256-GCM` cipher.
#[derive(Clone)]
pub struct SqliteStore {
    layout: DataDirLayout,
    cipher: SecretCipher,
    writer: DbWriterHandle,
    reader: DbReaderPool,
    startup_report: StartupReport,
}

impl std::fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStore")
            .field("root", &self.layout.root)
            .field("startup_report", &self.startup_report)
            .finish_non_exhaustive()
    }
}

impl SqliteStore {
    /// Opens or initializes the embedded `SQLite` database under `layout`.
    ///
    /// Performs permission hardening, master-key validation, 12-table migrations, canary verification,
    /// built-in asset reconciliation, and interrupted job crash recovery before returning.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] if master key validation or canary decryption fails, or
    /// [`RtkkError::Storage`] if directory setup, migration, or connection initialization fails.
    pub fn open(layout: DataDirLayout) -> Result<Self, RtkkError> {
        layout.ensure_initialized()?;
        let cipher = SecretCipher::load_or_generate(layout.master_key_file())?;

        let db_path = layout.db_path();
        let mut conn = Connection::open(&db_path).map_err(|e| {
            RtkkError::Storage(format!("failed to open SQLite {}: {e}", db_path.display()))
        })?;
        set_file_mode_0600(&db_path)?;

        apply_bootstrap_pragmas(&conn)?;
        apply_connection_pragmas(&conn, false)?;

        let now = now_unix_ms()?;
        run_migrations(&mut conn, now)?;

        verify_or_init_canary(&mut conn, &cipher, now)?;

        let startup_report = {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| {
                    RtkkError::Storage(format!("failed to begin startup reconcile tx: {e}"))
                })?;
            let assets = reconcile_builtin_assets(&tx, now)?;
            let recovered_jobs = recover_interrupted_jobs(&tx, now)?;
            tx.commit().map_err(|e| {
                RtkkError::Storage(format!("failed to commit startup reconcile tx: {e}"))
            })?;
            StartupReport {
                assets,
                recovered_jobs,
            }
        };

        let reader = DbReaderPool::open(&db_path)?;
        let writer = DbWriterHandle::spawn(conn, cipher.clone())?;

        Ok(Self {
            layout,
            cipher,
            writer,
            reader,
            startup_report,
        })
    }

    /// Returns the directory and file layout managed by this store.
    #[must_use]
    pub const fn layout(&self) -> &DataDirLayout {
        &self.layout
    }

    /// Returns the startup asset reconciliation and crash-recovery report.
    #[must_use]
    pub const fn startup_report(&self) -> StartupReport {
        self.startup_report
    }

    /// Sets or updates a `system_settings` entry.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database write failure.
    pub async fn set_system_setting(
        &self,
        key: String,
        value_json: String,
    ) -> Result<(), RtkkError> {
        self.writer
            .send(|reply| WriteCmd::SetSystemSetting {
                key,
                value_json,
                reply,
            })
            .await
    }

    /// Reads a `system_settings` entry by key.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database query failure.
    pub async fn get_system_setting(&self, key: &str) -> Result<Option<String>, RtkkError> {
        let key_owned = key.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT value_json FROM system_settings WHERE key = ?1",
                    params![key_owned],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to read system_settings: {e}")))
            })
            .await
    }

    /// Reads a `system_settings` entry along with its `updated_at_ms` timestamp.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database query failure.
    pub async fn get_system_setting_with_meta(
        &self,
        key: &str,
    ) -> Result<Option<(String, i64)>, RtkkError> {
        let key_owned = key.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT value_json, updated_at_ms FROM system_settings WHERE key = ?1",
                    params![key_owned],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to read system_settings: {e}")))
            })
            .await
    }

    /// Deletes a `system_settings` entry by key.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database write failure.
    pub async fn delete_system_setting(&self, key: &str) -> Result<bool, RtkkError> {
        let key_owned = key.to_owned();
        self.writer
            .send(|reply| WriteCmd::DeleteSystemSetting {
                key: key_owned,
                reply,
            })
            .await
    }

    /// Reads the persisted global [`ArtifactSources`] setting along with its `updated_at_ms`.
    ///
    /// Returns `Ok(None)` when the operator has not configured global download sources yet.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if reading or deserializing fails.
    pub async fn get_artifact_sources(&self) -> Result<Option<(ArtifactSources, i64)>, RtkkError> {
        let Some((raw, updated_at_ms)) = self
            .get_system_setting_with_meta(ARTIFACT_SOURCES_SETTING_KEY)
            .await?
        else {
            return Ok(None);
        };
        let parsed: ArtifactSources = serde_json::from_str(&raw).map_err(|e| {
            RtkkError::Storage(format!(
                "corrupted artifact_sources in system_settings: {e}"
            ))
        })?;
        Ok(Some((parsed, updated_at_ms)))
    }

    /// Validates and persists the global [`ArtifactSources`] configuration.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if validation, serialization, or database write fails.
    pub async fn set_artifact_sources(&self, sources: &ArtifactSources) -> Result<(), RtkkError> {
        sources.validate()?;
        let value_json = serde_json::to_string(sources).map_err(|e| {
            RtkkError::Storage(format!("failed to serialize artifact_sources: {e}"))
        })?;
        self.set_system_setting(ARTIFACT_SOURCES_SETTING_KEY.to_owned(), value_json)
            .await
    }

    /// Deletes the persisted global [`ArtifactSources`] configuration, returning to unconfigured state.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database write failure.
    pub async fn delete_artifact_sources(&self) -> Result<bool, RtkkError> {
        self.delete_system_setting(ARTIFACT_SOURCES_SETTING_KEY)
            .await
    }

    /// Creates a new cluster.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on constraint violation or write failure.
    pub async fn create_cluster(
        &self,
        input: CreateClusterInput,
    ) -> Result<ClusterRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::CreateCluster { input, reply })
            .await
    }

    /// Updates mutable metadata fields of an existing cluster.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if the cluster does not exist or update fails.
    pub async fn update_cluster(
        &self,
        cluster_id: &str,
        input: UpdateClusterInput,
    ) -> Result<ClusterRecord, RtkkError> {
        let cid = cluster_id.to_owned();
        self.writer
            .send(|reply| WriteCmd::UpdateCluster {
                cluster_id: cid,
                input,
                reply,
            })
            .await
    }

    /// Deletes a cluster and cascades across all dependent tables.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on delete failure.
    pub async fn delete_cluster(&self, cluster_id: &str) -> Result<bool, RtkkError> {
        let cid = cluster_id.to_owned();
        self.writer
            .send(|reply| WriteCmd::DeleteCluster {
                cluster_id: cid,
                reply,
            })
            .await
    }

    /// Fetches a single cluster by `cluster_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_cluster(&self, cluster_id: &str) -> Result<Option<ClusterRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT id, name, description, status, configured, current_revision, health_score, \
                            last_inspected_ms, monitor_enabled, monitor_interval_s, \
                            created_at_ms, updated_at_ms \
                     FROM clusters WHERE id = ?1",
                    params![cid],
                    map_cluster_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to get cluster: {e}")))?
                .transpose()
            })
            .await
    }

    /// Fetches a single cluster by unique `name`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_cluster_by_name(
        &self,
        name: &str,
    ) -> Result<Option<ClusterRecord>, RtkkError> {
        let name_owned = name.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT id, name, description, status, configured, current_revision, health_score, \
                            last_inspected_ms, monitor_enabled, monitor_interval_s, \
                            created_at_ms, updated_at_ms \
                     FROM clusters WHERE name = ?1",
                    params![name_owned],
                    map_cluster_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to get cluster by name: {e}")))?
                .transpose()
            })
            .await
    }

    /// Lists all clusters ordered by creation time ascending.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_clusters(&self) -> Result<Vec<ClusterRecord>, RtkkError> {
        self.reader
            .execute(|conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, name, description, status, configured, current_revision, health_score, \
                                last_inspected_ms, monitor_enabled, monitor_interval_s, \
                                created_at_ms, updated_at_ms \
                         FROM clusters ORDER BY created_at_ms ASC, id ASC",
                    )
                    .map_err(|e| RtkkError::Storage(format!("failed to prepare list clusters: {e}")))?;
                let rows = stmt
                    .query_map([], map_cluster_row)
                    .map_err(|e| RtkkError::Storage(format!("failed to query clusters: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    let parsed = row
                        .map_err(|e| RtkkError::Storage(format!("failed to read cluster row: {e}")))??;
                    out.push(parsed);
                }
                Ok(out)
            })
            .await
    }

    /// Appends a new configuration revision and advances `clusters.current_revision`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database write failure.
    pub async fn create_revision(
        &self,
        input: CreateRevisionInput,
    ) -> Result<ClusterRevisionRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::CreateRevision { input, reply })
            .await
    }

    /// Rolls back topology and vars to `target_revision` by creating a new `rollback` revision
    /// while preserving existing `cluster_secrets`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if `target_revision` is missing or write fails.
    pub async fn rollback_revision(
        &self,
        cluster_id: &str,
        target_revision: i64,
        change_note: String,
    ) -> Result<ClusterRevisionRecord, RtkkError> {
        let cid = cluster_id.to_owned();
        self.writer
            .send(|reply| WriteCmd::RollbackRevision {
                cluster_id: cid,
                target_revision,
                change_note,
                reply,
            })
            .await
    }

    /// Fetches the latest configuration revision for `cluster_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_latest_revision(
        &self,
        cluster_id: &str,
    ) -> Result<Option<ClusterRevisionRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT id, cluster_id, revision, vars_json, hosts_json, roles_json, \
                            role_vars_json, change_note, source, created_at_ms \
                     FROM cluster_config_revisions \
                     WHERE cluster_id = ?1 \
                     ORDER BY revision DESC LIMIT 1",
                    params![cid],
                    map_revision_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to get latest revision: {e}")))?
                .transpose()
            })
            .await
    }

    /// Lists configuration revisions for `cluster_id` ordered newest first.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_revisions(
        &self,
        cluster_id: &str,
        limit: usize,
    ) -> Result<Vec<ClusterRevisionRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        let limit_i64 = i64::try_from(limit.clamp(1, 500))
            .map_err(|e| RtkkError::Storage(format!("invalid revision limit: {e}")))?;
        self.reader
            .execute(move |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, cluster_id, revision, vars_json, hosts_json, roles_json, \
                                role_vars_json, change_note, source, created_at_ms \
                         FROM cluster_config_revisions \
                         WHERE cluster_id = ?1 \
                         ORDER BY revision DESC LIMIT ?2",
                    )
                    .map_err(|e| {
                        RtkkError::Storage(format!("failed to prepare revisions query: {e}"))
                    })?;
                let rows = stmt
                    .query_map(params![cid, limit_i64], map_revision_row)
                    .map_err(|e| RtkkError::Storage(format!("failed to query revisions: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row.map_err(|e| {
                        RtkkError::Storage(format!("failed to read revision row: {e}"))
                    })??);
                }
                Ok(out)
            })
            .await
    }

    /// Encrypts and upserts a cluster secret using random-nonce `AES-256-GCM`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] or [`RtkkError::Storage`] on failure.
    pub async fn upsert_secret(
        &self,
        cluster_id: &str,
        secret_key: &str,
        plaintext: Vec<u8>,
    ) -> Result<ClusterSecretMeta, RtkkError> {
        let cid = cluster_id.to_owned();
        let skey = secret_key.to_owned();
        self.writer
            .send(|reply| WriteCmd::UpsertSecret {
                cluster_id: cid,
                secret_key: skey,
                plaintext,
                reply,
            })
            .await
    }

    /// Deletes a single secret key for `cluster_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on failure.
    pub async fn delete_secret(
        &self,
        cluster_id: &str,
        secret_key: &str,
    ) -> Result<bool, RtkkError> {
        let cid = cluster_id.to_owned();
        let skey = secret_key.to_owned();
        self.writer
            .send(|reply| WriteCmd::DeleteSecret {
                cluster_id: cid,
                secret_key: skey,
                reply,
            })
            .await
    }

    /// Lists redacted secret metadata (`secret_key` + 12-char `fingerprint`) without touching ciphertext.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_secret_metadata(
        &self,
        cluster_id: &str,
    ) -> Result<Vec<ClusterSecretMeta>, RtkkError> {
        let cid = cluster_id.to_owned();
        self.reader
            .execute(move |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT cluster_id, secret_key, enc_alg, fingerprint, updated_at_ms \
                         FROM cluster_secrets WHERE cluster_id = ?1 ORDER BY secret_key ASC",
                    )
                    .map_err(|e| {
                        RtkkError::Storage(format!("failed to prepare secret meta query: {e}"))
                    })?;
                let rows = stmt
                    .query_map(params![cid], |row| {
                        Ok(ClusterSecretMeta {
                            cluster_id: row.get(0)?,
                            secret_key: row.get(1)?,
                            enc_alg: row.get(2)?,
                            fingerprint: row.get(3)?,
                            updated_at_ms: row.get(4)?,
                        })
                    })
                    .map_err(|e| RtkkError::Storage(format!("failed to query secret meta: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row.map_err(|e| {
                        RtkkError::Storage(format!("failed to read secret meta row: {e}"))
                    })?);
                }
                Ok(out)
            })
            .await
    }

    /// Returns a map of `secret_key -> 12-char fingerprint` for redacted API responses.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn secret_fingerprints(
        &self,
        cluster_id: &str,
    ) -> Result<HashMap<String, String>, RtkkError> {
        let metas = self.list_secret_metadata(cluster_id).await?;
        let mut map = HashMap::with_capacity(metas.len());
        for meta in metas {
            map.insert(meta.secret_key, meta.fingerprint);
        }
        Ok(map)
    }

    /// Decrypts a single cluster secret in memory.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] or [`RtkkError::Crypto`] on failure.
    pub async fn decrypt_secret(
        &self,
        cluster_id: &str,
        secret_key: &str,
    ) -> Result<Option<Vec<u8>>, RtkkError> {
        let cid = cluster_id.to_owned();
        let skey = secret_key.to_owned();
        let cipher = self.cipher.clone();
        self.reader
            .execute(move |conn| {
                let row: Option<(Vec<u8>, Vec<u8>)> = conn
                    .query_row(
                        "SELECT ciphertext, nonce FROM cluster_secrets \
                         WHERE cluster_id = ?1 AND secret_key = ?2",
                        params![cid, skey],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| {
                        RtkkError::Storage(format!("failed to query cluster secret: {e}"))
                    })?;
                match row {
                    Some((ct, nonce)) => Ok(Some(cipher.decrypt(&ct, &nonce)?)),
                    None => Ok(None),
                }
            })
            .await
    }

    /// Decrypts all secrets belonging to `cluster_id` into memory (used for SSH/registry execution or cloning).
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] or [`RtkkError::Crypto`] on failure.
    pub async fn decrypt_all_secrets(
        &self,
        cluster_id: &str,
    ) -> Result<HashMap<String, Vec<u8>>, RtkkError> {
        let cid = cluster_id.to_owned();
        let cipher = self.cipher.clone();
        self.reader
            .execute(move |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT secret_key, ciphertext, nonce FROM cluster_secrets WHERE cluster_id = ?1",
                    )
                    .map_err(|e| RtkkError::Storage(format!("failed to prepare secrets scan: {e}")))?;
                let rows = stmt
                    .query_map(params![cid], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Vec<u8>>(1)?,
                            r.get::<_, Vec<u8>>(2)?,
                        ))
                    })
                    .map_err(|e| RtkkError::Storage(format!("failed to scan cluster secrets: {e}")))?;
                let mut out = HashMap::new();
                for row in rows {
                    let (key, ct, nonce) = row
                        .map_err(|e| RtkkError::Storage(format!("failed to read secret row: {e}")))?;
                    let plain = cipher.decrypt(&ct, &nonce)?;
                    out.insert(key, plain);
                }
                Ok(out)
            })
            .await
    }

    /// Lists all official read-only assets from `builtin_assets` optionally filtered by `kind`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_builtin_assets(
        &self,
        kind: Option<AssetKind>,
    ) -> Result<Vec<BuiltinAssetRecord>, RtkkError> {
        self.reader
            .execute(move |conn| {
                let mut out = Vec::new();
                if let Some(filter_kind) = kind {
                    let mut stmt = conn
                        .prepare(
                            "SELECT asset_path, kind, logical_name, format, builtin_version, \
                                    content, content_sha256, updated_at_ms \
                             FROM builtin_assets WHERE kind = ?1 ORDER BY asset_path ASC",
                        )
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to prepare builtin query: {e}"))
                        })?;
                    let rows = stmt
                        .query_map(params![filter_kind.as_str()], map_builtin_asset_row)
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to query builtin assets: {e}"))
                        })?;
                    for row in rows {
                        out.push(row.map_err(|e| {
                            RtkkError::Storage(format!("failed to read asset row: {e}"))
                        })??);
                    }
                } else {
                    let mut stmt = conn
                        .prepare(
                            "SELECT asset_path, kind, logical_name, format, builtin_version, \
                                    content, content_sha256, updated_at_ms \
                             FROM builtin_assets ORDER BY asset_path ASC",
                        )
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to prepare builtin query: {e}"))
                        })?;
                    let rows = stmt.query_map([], map_builtin_asset_row).map_err(|e| {
                        RtkkError::Storage(format!("failed to query builtin assets: {e}"))
                    })?;
                    for row in rows {
                        out.push(row.map_err(|e| {
                            RtkkError::Storage(format!("failed to read asset row: {e}"))
                        })??);
                    }
                }
                Ok(out)
            })
            .await
    }

    /// Fetches a single built-in asset by `asset_path` (official compiled baseline only).
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_builtin_asset_by_path(
        &self,
        asset_path: &str,
    ) -> Result<Option<BuiltinAssetRecord>, RtkkError> {
        let path_owned = asset_path.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT asset_path, kind, logical_name, format, builtin_version, \
                            content, content_sha256, updated_at_ms \
                     FROM builtin_assets WHERE asset_path = ?1",
                    params![path_owned],
                    map_builtin_asset_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to fetch builtin asset: {e}")))?
                .transpose()
            })
            .await
    }

    /// Fetches a single effective orchestration asset (`asset_overrides` if present, else `builtin_assets`).
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_effective_asset_by_path(
        &self,
        asset_path: &str,
    ) -> Result<Option<BuiltinAssetRecord>, RtkkError> {
        let path_owned = asset_path.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT b.asset_path, b.kind, b.logical_name, b.format, b.builtin_version, \
                            COALESCE(o.content, b.content), \
                            COALESCE(o.content_sha256, b.content_sha256), \
                            COALESCE(o.updated_at_ms, b.updated_at_ms) \
                     FROM builtin_assets b \
                     LEFT JOIN asset_overrides o ON o.asset_path = b.asset_path \
                     WHERE b.asset_path = ?1",
                    params![path_owned],
                    map_builtin_asset_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to fetch effective asset: {e}")))?
                .transpose()
            })
            .await
    }

    /// Lists effective orchestration assets (`asset_overrides` preferred over `builtin_assets`),
    /// optionally filtered by `kind`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_effective_assets(
        &self,
        kind: Option<AssetKind>,
    ) -> Result<Vec<BuiltinAssetRecord>, RtkkError> {
        self.reader
            .execute(move |conn| {
                let mut out = Vec::new();
                if let Some(filter_kind) = kind {
                    let mut stmt = conn
                        .prepare(
                            "SELECT b.asset_path, b.kind, b.logical_name, b.format, b.builtin_version, \
                                    COALESCE(o.content, b.content), \
                                    COALESCE(o.content_sha256, b.content_sha256), \
                                    COALESCE(o.updated_at_ms, b.updated_at_ms) \
                             FROM builtin_assets b \
                             LEFT JOIN asset_overrides o ON o.asset_path = b.asset_path \
                             WHERE b.kind = ?1 \
                             ORDER BY b.asset_path ASC",
                        )
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to prepare effective assets query: {e}"))
                        })?;
                    let rows = stmt
                        .query_map(params![filter_kind.as_str()], map_builtin_asset_row)
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to query effective assets: {e}"))
                        })?;
                    for row in rows {
                        out.push(row.map_err(|e| {
                            RtkkError::Storage(format!("failed to read effective asset row: {e}"))
                        })??);
                    }
                } else {
                    let mut stmt = conn
                        .prepare(
                            "SELECT b.asset_path, b.kind, b.logical_name, b.format, b.builtin_version, \
                                    COALESCE(o.content, b.content), \
                                    COALESCE(o.content_sha256, b.content_sha256), \
                                    COALESCE(o.updated_at_ms, b.updated_at_ms) \
                             FROM builtin_assets b \
                             LEFT JOIN asset_overrides o ON o.asset_path = b.asset_path \
                             ORDER BY b.asset_path ASC",
                        )
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to prepare effective assets query: {e}"))
                        })?;
                    let rows = stmt
                        .query_map([], map_builtin_asset_row)
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to query effective assets: {e}"))
                        })?;
                    for row in rows {
                        out.push(row.map_err(|e| {
                            RtkkError::Storage(format!("failed to read effective asset row: {e}"))
                        })??);
                    }
                }
                Ok(out)
            })
            .await
    }

    /// Fetches detailed baseline + override metadata for a single official asset.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_effective_asset_detail(
        &self,
        asset_path: &str,
    ) -> Result<Option<EffectiveAssetDetail>, RtkkError> {
        let path_owned = asset_path.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT b.asset_path, b.kind, b.logical_name, b.format, b.builtin_version, \
                            b.content, b.content_sha256, b.updated_at_ms, \
                            o.content, o.content_sha256, o.base_builtin_sha256, \
                            o.source, o.note, o.updated_at_ms \
                     FROM builtin_assets b \
                     LEFT JOIN asset_overrides o ON o.asset_path = b.asset_path \
                     WHERE b.asset_path = ?1",
                    params![path_owned],
                    map_effective_asset_detail_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to fetch asset detail: {e}")))?
                .transpose()
            })
            .await
    }

    /// Lists detailed baseline + override metadata for all official assets, optionally filtered by `kind`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_effective_asset_details(
        &self,
        kind: Option<AssetKind>,
    ) -> Result<Vec<EffectiveAssetDetail>, RtkkError> {
        self.reader
            .execute(move |conn| {
                let mut out = Vec::new();
                if let Some(filter_kind) = kind {
                    let mut stmt = conn
                        .prepare(
                            "SELECT b.asset_path, b.kind, b.logical_name, b.format, b.builtin_version, \
                                    b.content, b.content_sha256, b.updated_at_ms, \
                                    o.content, o.content_sha256, o.base_builtin_sha256, \
                                    o.source, o.note, o.updated_at_ms \
                             FROM builtin_assets b \
                             LEFT JOIN asset_overrides o ON o.asset_path = b.asset_path \
                             WHERE b.kind = ?1 \
                             ORDER BY b.asset_path ASC",
                        )
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to prepare asset details query: {e}"))
                        })?;
                    let rows = stmt
                        .query_map(params![filter_kind.as_str()], map_effective_asset_detail_row)
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to query asset details: {e}"))
                        })?;
                    for row in rows {
                        out.push(row.map_err(|e| {
                            RtkkError::Storage(format!("failed to read asset detail row: {e}"))
                        })??);
                    }
                } else {
                    let mut stmt = conn
                        .prepare(
                            "SELECT b.asset_path, b.kind, b.logical_name, b.format, b.builtin_version, \
                                    b.content, b.content_sha256, b.updated_at_ms, \
                                    o.content, o.content_sha256, o.base_builtin_sha256, \
                                    o.source, o.note, o.updated_at_ms \
                             FROM builtin_assets b \
                             LEFT JOIN asset_overrides o ON o.asset_path = b.asset_path \
                             ORDER BY b.asset_path ASC",
                        )
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to prepare asset details query: {e}"))
                        })?;
                    let rows = stmt
                        .query_map([], map_effective_asset_detail_row)
                        .map_err(|e| {
                            RtkkError::Storage(format!("failed to query asset details: {e}"))
                        })?;
                    for row in rows {
                        out.push(row.map_err(|e| {
                            RtkkError::Storage(format!("failed to read asset detail row: {e}"))
                        })??);
                    }
                }
                Ok(out)
            })
            .await
    }

    /// Creates or updates a single user override row in `asset_overrides`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database write failure.
    pub async fn upsert_asset_override(
        &self,
        input: UpsertAssetOverrideInput,
    ) -> Result<AssetOverrideRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::UpsertAssetOverride { input, reply })
            .await
    }

    /// Atomically upserts a batch of user overrides inside a single `SQLite` transaction.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if any row fails; the entire batch rolls back.
    pub async fn upsert_asset_overrides_batch(
        &self,
        inputs: Vec<UpsertAssetOverrideInput>,
    ) -> Result<Vec<AssetOverrideRecord>, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::UpsertAssetOverridesBatch { inputs, reply })
            .await
    }

    /// Deletes a single override row, restoring the asset to its compiled built-in baseline.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database write failure.
    pub async fn delete_asset_override(&self, asset_path: &str) -> Result<bool, RtkkError> {
        let path_owned = asset_path.to_owned();
        self.writer
            .send(|reply| WriteCmd::DeleteAssetOverride {
                asset_path: path_owned,
                reply,
            })
            .await
    }

    /// Removes all rows from `asset_overrides`, restoring every orchestration asset to built-in baseline.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on database write failure.
    pub async fn reset_all_asset_overrides(&self) -> Result<usize, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::ResetAllAssetOverrides { reply })
            .await
    }

    /// Captures an atomic in-memory snapshot of all effective orchestration assets via a single
    /// read-only `LEFT JOIN` query on a pooled reader connection.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn snapshot_effective_assets(&self) -> Result<SnapshotAssetStore, RtkkError> {
        let details = self.list_effective_asset_details(None).await?;
        let mut assets = HashMap::with_capacity(details.len());
        let mut active_overrides = BTreeMap::new();
        for detail in details {
            if detail.is_overridden {
                active_overrides.insert(detail.asset_path.clone(), detail.effective_sha256.clone());
            }
            let record = BuiltinAssetRecord {
                asset_path: detail.asset_path.clone(),
                kind: detail.kind,
                logical_name: detail.logical_name,
                format: detail.format,
                builtin_version: detail.builtin_version,
                content: detail.effective_content,
                content_sha256: detail.effective_sha256,
                updated_at_ms: detail.updated_at_ms,
            };
            assets.insert(detail.asset_path, record);
        }
        Ok(SnapshotAssetStore {
            backing: Arc::new(self.clone()),
            assets,
            active_overrides,
        })
    }

    /// Creates or updates a custom manifest for `cluster_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on write failure.
    pub async fn upsert_manifest(
        &self,
        input: UpsertManifestInput,
    ) -> Result<ClusterManifestRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::UpsertManifest { input, reply })
            .await
    }

    /// Deletes a custom manifest by `(cluster_id, name)`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on write failure.
    pub async fn delete_manifest(&self, cluster_id: &str, name: &str) -> Result<bool, RtkkError> {
        let cid = cluster_id.to_owned();
        let name_owned = name.to_owned();
        self.writer
            .send(|reply| WriteCmd::DeleteManifest {
                cluster_id: cid,
                name: name_owned,
                reply,
            })
            .await
    }

    /// Lists all manifests for `cluster_id`, optionally restricting to `enabled == 1`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_manifests(
        &self,
        cluster_id: &str,
        only_enabled: bool,
    ) -> Result<Vec<ClusterManifestRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        self.reader
            .execute(move |conn| {
                let sql = if only_enabled {
                    "SELECT id, cluster_id, name, enabled, apply_order, is_template, content, content_sha256, updated_at_ms \
                     FROM cluster_manifests WHERE cluster_id = ?1 AND enabled = 1 \
                     ORDER BY apply_order ASC, name ASC"
                } else {
                    "SELECT id, cluster_id, name, enabled, apply_order, is_template, content, content_sha256, updated_at_ms \
                     FROM cluster_manifests WHERE cluster_id = ?1 \
                     ORDER BY apply_order ASC, name ASC"
                };
                let mut stmt = conn
                    .prepare(sql)
                    .map_err(|e| RtkkError::Storage(format!("failed to prepare manifests query: {e}")))?;
                let rows = stmt
                    .query_map(params![cid], map_manifest_row)
                    .map_err(|e| RtkkError::Storage(format!("failed to query manifests: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(
                        row.map_err(|e| RtkkError::Storage(format!("failed to read manifest row: {e}")))?,
                    );
                }
                Ok(out)
            })
            .await
    }

    /// Fetches a single custom manifest by `(cluster_id, name)`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_manifest_by_name(
        &self,
        cluster_id: &str,
        name: &str,
    ) -> Result<Option<ClusterManifestRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        let name_owned = name.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT id, cluster_id, name, enabled, apply_order, is_template, content, content_sha256, updated_at_ms \
                     FROM cluster_manifests WHERE cluster_id = ?1 AND name = ?2",
                    params![cid, name_owned],
                    map_manifest_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to get manifest: {e}")))
            })
            .await
    }

    /// Inserts a new `running` job row.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on write failure.
    pub async fn create_job(&self, input: CreateJobInput) -> Result<JobRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::CreateJob { input, reply })
            .await
    }

    /// Updates `host_stats_json` on an in-flight job.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on write failure.
    pub async fn update_job_host_stats(
        &self,
        job_id: &str,
        host_stats_json: serde_json::Value,
    ) -> Result<(), RtkkError> {
        let id = job_id.to_owned();
        self.writer
            .send(|reply| WriteCmd::UpdateJobHostStats {
                job_id: id,
                host_stats_json,
                reply,
            })
            .await
    }

    /// Marks a job terminal and runs bounded retention pruning + `incremental_vacuum`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on write failure.
    pub async fn finish_job(&self, input: FinishJobInput) -> Result<JobRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::FinishJob { input, reply })
            .await
    }

    /// Enqueues job events into the writer thread's `50ms` / 32-event idempotent micro-batcher.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if the batch transaction fails.
    pub async fn append_job_events(&self, events: Vec<JobEventRecord>) -> Result<(), RtkkError> {
        if events.is_empty() {
            return Ok(());
        }
        self.writer
            .send(|reply| WriteCmd::AppendJobEvents { events, reply })
            .await
    }

    /// Forces any queued micro-batched job events to flush immediately to `SQLite`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if the writer thread has stopped.
    pub async fn flush_job_events(&self) -> Result<(), RtkkError> {
        self.writer
            .send(|reply| WriteCmd::FlushEvents { reply })
            .await
    }

    /// Fetches a single job record by `job_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, RtkkError> {
        let id = job_id.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT id, scope, cluster_id, kind, title, concurrency_class, status, \
                            params_json, host_stats_json, error, created_at_ms, started_at_ms, finished_at_ms \
                     FROM jobs WHERE id = ?1",
                    params![id],
                    map_job_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to fetch job: {e}")))?
                .transpose()
            })
            .await
    }

    /// Lists jobs filtered by scope, cluster, status, and cursor ordered newest first.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_jobs(&self, filter: JobListFilter) -> Result<Vec<JobRecord>, RtkkError> {
        let limit_i64 = i64::try_from(filter.limit.clamp(1, 500))
            .map_err(|e| RtkkError::Storage(format!("invalid job list limit: {e}")))?;
        self.reader
            .execute(move |conn| {
                let scope_str = filter.scope.map(JobScope::as_str);
                let status_str = filter.status.map(JobStatus::as_str);
                let mut stmt = conn
                    .prepare(
                        "SELECT id, scope, cluster_id, kind, title, concurrency_class, status, \
                                params_json, host_stats_json, error, created_at_ms, started_at_ms, finished_at_ms \
                         FROM jobs \
                         WHERE (?1 IS NULL OR scope = ?1) \
                           AND (?2 IS NULL OR cluster_id = ?2) \
                           AND (?3 IS NULL OR status = ?3) \
                           AND (?4 IS NULL OR created_at_ms < ?4) \
                         ORDER BY created_at_ms DESC, rowid DESC \
                         LIMIT ?5",
                    )
                    .map_err(|e| RtkkError::Storage(format!("failed to prepare list jobs: {e}")))?;
                let rows = stmt
                    .query_map(
                        params![
                            scope_str,
                            filter.cluster_id,
                            status_str,
                            filter.before_created_ms,
                            limit_i64,
                        ],
                        map_job_row,
                    )
                    .map_err(|e| RtkkError::Storage(format!("failed to query jobs: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(
                        row.map_err(|e| RtkkError::Storage(format!("failed to read job row: {e}")))??,
                    );
                }
                Ok(out)
            })
            .await
    }

    /// Queries ordered events for `job_id` after `after_seq`, optionally filtering `failed_only`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_job_events(
        &self,
        job_id: &str,
        after_seq: i64,
        limit: usize,
        failed_only: bool,
    ) -> Result<Vec<JobEventRecord>, RtkkError> {
        let id = job_id.to_owned();
        let limit_i64 = i64::try_from(limit.clamp(1, 5000))
            .map_err(|e| RtkkError::Storage(format!("invalid event limit: {e}")))?;
        self.reader
            .execute(move |conn| {
                let sql = if failed_only {
                    "SELECT job_id, seq, ts_ms, event_kind, host, failed, payload_json \
                     FROM job_events \
                     WHERE job_id = ?1 AND failed = 1 AND seq > ?2 \
                     ORDER BY seq ASC LIMIT ?3"
                } else {
                    "SELECT job_id, seq, ts_ms, event_kind, host, failed, payload_json \
                     FROM job_events \
                     WHERE job_id = ?1 AND seq > ?2 \
                     ORDER BY seq ASC LIMIT ?3"
                };
                let mut stmt = conn.prepare(sql).map_err(|e| {
                    RtkkError::Storage(format!("failed to prepare job_events query: {e}"))
                })?;
                let rows = stmt
                    .query_map(params![id, after_seq, limit_i64], map_job_event_row)
                    .map_err(|e| RtkkError::Storage(format!("failed to query job_events: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row.map_err(|e| {
                        RtkkError::Storage(format!("failed to read job_event row: {e}"))
                    })??);
                }
                Ok(out)
            })
            .await
    }

    /// Queries the trailing `tail` events for `job_id` in ascending `seq` order.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn tail_job_events(
        &self,
        job_id: &str,
        tail: usize,
        failed_only: bool,
    ) -> Result<Vec<JobEventRecord>, RtkkError> {
        let id = job_id.to_owned();
        let limit_i64 = i64::try_from(tail.clamp(1, 5000))
            .map_err(|e| RtkkError::Storage(format!("invalid tail limit: {e}")))?;
        self.reader
            .execute(move |conn| {
                let sql = if failed_only {
                    "SELECT job_id, seq, ts_ms, event_kind, host, failed, payload_json \
                     FROM job_events \
                     WHERE job_id = ?1 AND failed = 1 \
                     ORDER BY seq DESC LIMIT ?2"
                } else {
                    "SELECT job_id, seq, ts_ms, event_kind, host, failed, payload_json \
                     FROM job_events \
                     WHERE job_id = ?1 \
                     ORDER BY seq DESC LIMIT ?2"
                };
                let mut stmt = conn.prepare(sql).map_err(|e| {
                    RtkkError::Storage(format!("failed to prepare tail query: {e}"))
                })?;
                let rows = stmt
                    .query_map(params![id, limit_i64], map_job_event_row)
                    .map_err(|e| RtkkError::Storage(format!("failed to query tail events: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row.map_err(|e| {
                        RtkkError::Storage(format!("failed to read tail event: {e}"))
                    })??);
                }
                out.reverse();
                Ok(out)
            })
            .await
    }

    /// Lists public certificate metadata for `cluster_id` (or global scope when `None`).
    ///
    /// Explicitly omits `key_ciphertext` from SQL `SELECT`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_certificates(
        &self,
        cluster_id: Option<&str>,
    ) -> Result<Vec<CertificateRecord>, RtkkError> {
        let cid = cluster_id.map(ToOwned::to_owned);
        self.reader
            .execute(move |conn| {
                let mut out = Vec::new();
                if let Some(id) = cid {
                    let mut stmt = conn
                        .prepare(
                            "SELECT id, cluster_id, logical_path, cn, issuer, is_ca, sans_json, \
                                    not_before_ms, not_after_ms, cert_pem, cert_sha256, \
                                    (key_sha256 IS NOT NULL), key_sha256, created_at_ms, updated_at_ms \
                             FROM certificates WHERE cluster_id = ?1 ORDER BY logical_path ASC",
                        )
                        .map_err(|e| RtkkError::Storage(format!("failed to prepare cert list: {e}")))?;
                    let rows = stmt
                        .query_map(params![id], map_certificate_row)
                        .map_err(|e| RtkkError::Storage(format!("failed to list certificates: {e}")))?;
                    for row in rows {
                        out.push(
                            row.map_err(|e| RtkkError::Storage(format!("failed to read cert row: {e}")))??,
                        );
                    }
                } else {
                    let mut stmt = conn
                        .prepare(
                            "SELECT id, cluster_id, logical_path, cn, issuer, is_ca, sans_json, \
                                    not_before_ms, not_after_ms, cert_pem, cert_sha256, \
                                    (key_sha256 IS NOT NULL), key_sha256, created_at_ms, updated_at_ms \
                             FROM certificates WHERE cluster_id IS NULL ORDER BY logical_path ASC",
                        )
                        .map_err(|e| RtkkError::Storage(format!("failed to prepare global cert list: {e}")))?;
                    let rows = stmt
                        .query_map([], map_certificate_row)
                        .map_err(|e| RtkkError::Storage(format!("failed to list global certs: {e}")))?;
                    for row in rows {
                        out.push(
                            row.map_err(|e| RtkkError::Storage(format!("failed to read cert row: {e}")))??,
                        );
                    }
                }
                Ok(out)
            })
            .await
    }

    /// Upserts a certificate and encrypts its optional private key.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Crypto`] or [`RtkkError::Storage`] on failure.
    pub async fn upsert_certificate(
        &self,
        input: UpsertCertificateInput,
    ) -> Result<CertificateRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::UpsertCertificate { input, reply })
            .await
    }

    /// Fetches a certificate and decrypts its private key (if stored).
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] or [`RtkkError::Crypto`] on failure.
    pub async fn get_certificate_pair_internal(
        &self,
        cluster_id: Option<&str>,
        logical_path: &str,
    ) -> Result<Option<CertificatePair>, RtkkError> {
        let cid = cluster_id.map(ToOwned::to_owned);
        let lpath = logical_path.to_owned();
        let cipher = self.cipher.clone();
        self.reader
            .execute(move |conn| {
                let maybe_row = if let Some(id) = cid {
                    conn.query_row(
                        "SELECT id, cluster_id, logical_path, cn, issuer, is_ca, sans_json, \
                                not_before_ms, not_after_ms, cert_pem, cert_sha256, \
                                (key_sha256 IS NOT NULL), key_sha256, created_at_ms, updated_at_ms, \
                                key_ciphertext, key_nonce \
                         FROM certificates WHERE cluster_id = ?1 AND logical_path = ?2",
                        params![id, lpath],
                        map_certificate_pair_raw,
                    )
                    .optional()
                    .map_err(|e| RtkkError::Storage(format!("failed to query certificate pair: {e}")))?
                } else {
                    conn.query_row(
                        "SELECT id, cluster_id, logical_path, cn, issuer, is_ca, sans_json, \
                                not_before_ms, not_after_ms, cert_pem, cert_sha256, \
                                (key_sha256 IS NOT NULL), key_sha256, created_at_ms, updated_at_ms, \
                                key_ciphertext, key_nonce \
                         FROM certificates WHERE cluster_id IS NULL AND logical_path = ?1",
                        params![lpath],
                        map_certificate_pair_raw,
                    )
                    .optional()
                    .map_err(|e| RtkkError::Storage(format!("failed to query global cert pair: {e}")))?
                };

                let Some((record_res, key_ct, key_nonce)) = maybe_row else {
                    return Ok(None);
                };
                let record = record_res?;
                let key_pem = match (key_ct, key_nonce) {
                    (Some(ct), Some(nonce)) => {
                        let plain = cipher.decrypt(&ct, &nonce)?;
                        let text = String::from_utf8(plain).map_err(|e| {
                            RtkkError::Crypto(format!("decrypted key PEM is not UTF-8: {e}"))
                        })?;
                        Some(text)
                    }
                    _ => None,
                };
                Ok(Some(CertificatePair { record, key_pem }))
            })
            .await
    }

    /// Lists public backup metadata rows for `cluster_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_backups(&self, cluster_id: &str) -> Result<Vec<BackupRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        self.reader
            .execute(move |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, cluster_id, node_ip, category, rel_path, size_bytes, sha256, collected_at_ms \
                         FROM backups WHERE cluster_id = ?1 ORDER BY rel_path ASC",
                    )
                    .map_err(|e| RtkkError::Storage(format!("failed to prepare backups list: {e}")))?;
                let rows = stmt
                    .query_map(params![cid], map_backup_row)
                    .map_err(|e| RtkkError::Storage(format!("failed to query backups: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(
                        row.map_err(|e| RtkkError::Storage(format!("failed to read backup row: {e}")))??,
                    );
                }
                Ok(out)
            })
            .await
    }

    /// Decrypts all backups for `cluster_id` (used for authorized archive export).
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] or [`RtkkError::Crypto`] on failure.
    pub async fn decrypt_all_backups(
        &self,
        cluster_id: &str,
    ) -> Result<Vec<BackupWithContent>, RtkkError> {
        let cid = cluster_id.to_owned();
        let cipher = self.cipher.clone();
        self.reader
            .execute(move |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, cluster_id, node_ip, category, rel_path, size_bytes, sha256, \
                                collected_at_ms, ciphertext, nonce \
                         FROM backups WHERE cluster_id = ?1 ORDER BY rel_path ASC",
                    )
                    .map_err(|e| {
                        RtkkError::Storage(format!("failed to prepare decrypt backups: {e}"))
                    })?;
                let rows = stmt
                    .query_map(params![cid], |r| {
                        let rec = map_backup_row(r)?;
                        let ct: Vec<u8> = r.get(8)?;
                        let nonce: Vec<u8> = r.get(9)?;
                        Ok((rec, ct, nonce))
                    })
                    .map_err(|e| {
                        RtkkError::Storage(format!("failed to query encrypted backups: {e}"))
                    })?;
                let mut out = Vec::new();
                for row in rows {
                    let (rec_res, ct, nonce) = row.map_err(|e| {
                        RtkkError::Storage(format!("failed to read backup blob: {e}"))
                    })?;
                    let record = rec_res?;
                    let plaintext = cipher.decrypt(&ct, &nonce)?;
                    out.push(BackupWithContent { record, plaintext });
                }
                Ok(out)
            })
            .await
    }

    /// Decrypts a single backup by `(cluster_id, rel_path)`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] or [`RtkkError::Crypto`] on failure.
    pub async fn decrypt_backup_by_path(
        &self,
        cluster_id: &str,
        rel_path: &str,
    ) -> Result<Option<BackupWithContent>, RtkkError> {
        let cid = cluster_id.to_owned();
        let rpath = rel_path.to_owned();
        let cipher = self.cipher.clone();
        self.reader
            .execute(move |conn| {
                let maybe = conn
                    .query_row(
                        "SELECT id, cluster_id, node_ip, category, rel_path, size_bytes, sha256, \
                                collected_at_ms, ciphertext, nonce \
                         FROM backups WHERE cluster_id = ?1 AND rel_path = ?2",
                        params![cid, rpath],
                        |r| {
                            let rec = map_backup_row(r)?;
                            let ct: Vec<u8> = r.get(8)?;
                            let nonce: Vec<u8> = r.get(9)?;
                            Ok((rec, ct, nonce))
                        },
                    )
                    .optional()
                    .map_err(|e| {
                        RtkkError::Storage(format!("failed to query backup by path: {e}"))
                    })?;
                match maybe {
                    Some((rec_res, ct, nonce)) => {
                        let record = rec_res?;
                        let plaintext = cipher.decrypt(&ct, &nonce)?;
                        Ok(Some(BackupWithContent { record, plaintext }))
                    }
                    None => Ok(None),
                }
            })
            .await
    }

    /// Inserts a completed cluster inspection report, updates cluster health summary, and prunes old history.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on write failure.
    pub async fn create_inspection(
        &self,
        input: CreateInspectionInput,
    ) -> Result<InspectionRecord, RtkkError> {
        self.writer
            .send(|reply| WriteCmd::CreateInspection { input, reply })
            .await
    }

    /// Atomically converges `SQLite` state after a full cluster cleanup succeeds.
    ///
    /// Deletes cluster orchestration certificates while preserving `custom/*` certificates,
    /// optionally removes all managed `backups` rows when `wipe_backups` is `true`, resets cluster
    /// health/runtime status, and disables scheduled monitoring.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if the transaction fails.
    pub async fn finalize_cluster_cleanup(
        &self,
        cluster_id: &str,
        wipe_backups: bool,
    ) -> Result<(), RtkkError> {
        let cid = cluster_id.to_owned();
        self.writer
            .send(|reply| WriteCmd::FinalizeClusterCleanup {
                cluster_id: cid,
                wipe_backups,
                reply,
            })
            .await
    }

    /// Fetches the most recent inspection report for `cluster_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn get_latest_inspection(
        &self,
        cluster_id: &str,
    ) -> Result<Option<InspectionRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        self.reader
            .execute(move |conn| {
                conn.query_row(
                    "SELECT id, cluster_id, trigger_source, status, score, summary_json, \
                            findings_json, duration_ms, created_at_ms \
                     FROM cluster_inspections \
                     WHERE cluster_id = ?1 \
                     ORDER BY created_at_ms DESC, id DESC LIMIT 1",
                    params![cid],
                    map_inspection_row,
                )
                .optional()
                .map_err(|e| RtkkError::Storage(format!("failed to fetch latest inspection: {e}")))?
                .transpose()
            })
            .await
    }

    /// Lists paginated inspection reports for `cluster_id` ordered newest first.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn list_inspections(
        &self,
        cluster_id: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<InspectionRecord>, RtkkError> {
        let cid = cluster_id.to_owned();
        let limit_i64 = i64::try_from(limit.clamp(1, 500))
            .map_err(|e| RtkkError::Storage(format!("invalid inspection limit: {e}")))?;
        let offset_i64 = i64::try_from(offset)
            .map_err(|e| RtkkError::Storage(format!("invalid inspection offset: {e}")))?;
        self.reader
            .execute(move |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, cluster_id, trigger_source, status, score, summary_json, \
                                findings_json, duration_ms, created_at_ms \
                         FROM cluster_inspections \
                         WHERE cluster_id = ?1 \
                         ORDER BY created_at_ms DESC, id DESC LIMIT ?2 OFFSET ?3",
                    )
                    .map_err(|e| {
                        RtkkError::Storage(format!("failed to prepare inspections list: {e}"))
                    })?;
                let rows = stmt
                    .query_map(params![cid, limit_i64, offset_i64], map_inspection_row)
                    .map_err(|e| RtkkError::Storage(format!("failed to query inspections: {e}")))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row.map_err(|e| {
                        RtkkError::Storage(format!("failed to read inspection row: {e}"))
                    })??);
                }
                Ok(out)
            })
            .await
    }

    /// Computes platform-wide aggregate statistics for `/api/v1/system/overview`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] on query failure.
    pub async fn system_overview_stats(&self) -> Result<SystemOverviewStats, RtkkError> {
        self.reader
            .execute(|conn| {
                let (total, healthy, degraded, err, running, pending): (
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                ) = conn
                    .query_row(
                        "SELECT \
                            COUNT(*), \
                            COALESCE(SUM(CASE WHEN status = 'healthy' THEN 1 ELSE 0 END), 0), \
                            COALESCE(SUM(CASE WHEN status = 'degraded' THEN 1 ELSE 0 END), 0), \
                            COALESCE(SUM(CASE WHEN status = 'error' THEN 1 ELSE 0 END), 0), \
                            COALESCE(SUM(CASE WHEN status = 'running' THEN 1 ELSE 0 END), 0), \
                            COALESCE(SUM(CASE WHEN status IN ('draft','configured') THEN 1 ELSE 0 END), 0) \
                         FROM clusters",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                    )
                    .map_err(|e| RtkkError::Storage(format!("failed to aggregate clusters: {e}")))?;

                let (active_cluster, active_global): (i64, i64) = conn
                    .query_row(
                        "SELECT \
                            COALESCE(SUM(CASE WHEN scope = 'cluster' THEN 1 ELSE 0 END), 0), \
                            COALESCE(SUM(CASE WHEN scope = 'global' THEN 1 ELSE 0 END), 0) \
                         FROM jobs WHERE status = 'running'",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(|e| RtkkError::Storage(format!("failed to aggregate active jobs: {e}")))?;

                Ok(SystemOverviewStats {
                    total_clusters: total,
                    healthy_clusters: healthy,
                    degraded_clusters: degraded,
                    error_clusters: err,
                    running_clusters: running,
                    pending_clusters: pending,
                    active_cluster_jobs: active_cluster,
                    active_global_jobs: active_global,
                })
            })
            .await
    }

    /// Forces a `PRAGMA wal_checkpoint(FULL)` on the writer connection so all WAL frames are merged into `rtkk.db`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if the checkpoint fails.
    pub async fn wal_checkpoint_full(&self) -> Result<(), RtkkError> {
        self.writer
            .send(|reply| WriteCmd::WalCheckpointFull { reply })
            .await
    }
}

impl AssetStore for SqliteStore {
    fn get_builtin_asset<'a>(
        &'a self,
        asset_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<BuiltinAssetRecord>, RtkkError>> {
        Box::pin(self.get_effective_asset_by_path(asset_path))
    }

    fn list_builtin_templates(&self) -> BoxFuture<'_, Result<Vec<BuiltinAssetRecord>, RtkkError>> {
        Box::pin(self.list_effective_assets(Some(AssetKind::Template)))
    }

    fn get_cluster_manifest<'a>(
        &'a self,
        cluster_id: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<ClusterManifestRecord>, RtkkError>> {
        Box::pin(self.get_manifest_by_name(cluster_id, name))
    }

    fn list_enabled_cluster_manifests<'a>(
        &'a self,
        cluster_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<ClusterManifestRecord>, RtkkError>> {
        Box::pin(self.list_manifests(cluster_id, true))
    }

    fn decrypt_cluster_secret<'a>(
        &'a self,
        cluster_id: &'a str,
        secret_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, RtkkError>> {
        Box::pin(self.decrypt_secret(cluster_id, secret_key))
    }

    fn get_certificate_pair<'a>(
        &'a self,
        cluster_id: Option<&'a str>,
        logical_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<CertificatePair>, RtkkError>> {
        Box::pin(self.get_certificate_pair_internal(cluster_id, logical_path))
    }

    fn upsert_certificate_pair(
        &self,
        input: UpsertCertificateInput,
    ) -> BoxFuture<'_, Result<CertificateRecord, RtkkError>> {
        Box::pin(self.upsert_certificate(input))
    }

    fn get_backup_sha256<'a>(
        &'a self,
        cluster_id: &'a str,
        rel_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, RtkkError>> {
        Box::pin(async move {
            let cid = cluster_id.to_owned();
            let rpath = rel_path.to_owned();
            self.reader
                .execute(move |conn| {
                    conn.query_row(
                        "SELECT sha256 FROM backups WHERE cluster_id = ?1 AND rel_path = ?2",
                        params![cid, rpath],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|e| RtkkError::Storage(format!("failed to query backup sha256: {e}")))
                })
                .await
        })
    }

    fn upsert_encrypted_backup<'a>(
        &'a self,
        cluster_id: &'a str,
        node_ip: &'a str,
        category: BackupCategory,
        rel_path: &'a str,
        plaintext: Vec<u8>,
    ) -> BoxFuture<'a, Result<BackupRecord, RtkkError>> {
        let cid = cluster_id.to_owned();
        let ip = node_ip.to_owned();
        let rpath = rel_path.to_owned();
        Box::pin(async move {
            self.writer
                .send(|reply| WriteCmd::UpsertBackup {
                    cluster_id: cid,
                    node_ip: ip,
                    category,
                    rel_path: rpath,
                    plaintext,
                    reply,
                })
                .await
        })
    }

    fn resolve_download_path(&self, rel_path: &str) -> Result<PathBuf, RtkkError> {
        resolve_safe_download_path(&self.layout.downloads_dir(), rel_path)
    }
}

/// Job-scoped in-memory snapshot of all effective orchestration assets backed by [`SqliteStore`]
/// for dynamic cluster manifests, encrypted secrets, PKI, backups, and download path resolution.
#[derive(Clone, Debug)]
pub struct SnapshotAssetStore {
    backing: Arc<SqliteStore>,
    assets: HashMap<String, BuiltinAssetRecord>,
    active_overrides: BTreeMap<String, String>,
}

impl SnapshotAssetStore {
    /// Looks up a frozen effective orchestration asset by canonical `asset_path`.
    #[must_use]
    pub fn get_asset(&self, asset_path: &str) -> Option<&BuiltinAssetRecord> {
        self.assets.get(asset_path)
    }

    /// Returns the map of all frozen effective orchestration assets keyed by `asset_path`.
    #[must_use]
    pub const fn all_assets(&self) -> &HashMap<String, BuiltinAssetRecord> {
        &self.assets
    }

    /// Returns a deterministic map of active user overrides (`asset_path -> content_sha256`)
    /// captured in this snapshot, suitable for job audit trails.
    #[must_use]
    pub const fn active_overrides(&self) -> &BTreeMap<String, String> {
        &self.active_overrides
    }
}

impl AssetStore for SnapshotAssetStore {
    fn get_builtin_asset<'a>(
        &'a self,
        asset_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<BuiltinAssetRecord>, RtkkError>> {
        let found = self.assets.get(asset_path).cloned();
        Box::pin(async move { Ok(found) })
    }

    fn list_builtin_templates(&self) -> BoxFuture<'_, Result<Vec<BuiltinAssetRecord>, RtkkError>> {
        let mut templates: Vec<BuiltinAssetRecord> = self
            .assets
            .values()
            .filter(|a| a.kind == AssetKind::Template)
            .cloned()
            .collect();
        templates.sort_by(|a, b| a.asset_path.cmp(&b.asset_path));
        Box::pin(async move { Ok(templates) })
    }

    fn get_cluster_manifest<'a>(
        &'a self,
        cluster_id: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<ClusterManifestRecord>, RtkkError>> {
        self.backing.get_cluster_manifest(cluster_id, name)
    }

    fn list_enabled_cluster_manifests<'a>(
        &'a self,
        cluster_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<ClusterManifestRecord>, RtkkError>> {
        self.backing.list_enabled_cluster_manifests(cluster_id)
    }

    fn decrypt_cluster_secret<'a>(
        &'a self,
        cluster_id: &'a str,
        secret_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, RtkkError>> {
        self.backing.decrypt_cluster_secret(cluster_id, secret_key)
    }

    fn get_certificate_pair<'a>(
        &'a self,
        cluster_id: Option<&'a str>,
        logical_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<CertificatePair>, RtkkError>> {
        self.backing.get_certificate_pair(cluster_id, logical_path)
    }

    fn upsert_certificate_pair(
        &self,
        input: UpsertCertificateInput,
    ) -> BoxFuture<'_, Result<CertificateRecord, RtkkError>> {
        self.backing.upsert_certificate_pair(input)
    }

    fn get_backup_sha256<'a>(
        &'a self,
        cluster_id: &'a str,
        rel_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, RtkkError>> {
        self.backing.get_backup_sha256(cluster_id, rel_path)
    }

    fn upsert_encrypted_backup<'a>(
        &'a self,
        cluster_id: &'a str,
        node_ip: &'a str,
        category: BackupCategory,
        rel_path: &'a str,
        plaintext: Vec<u8>,
    ) -> BoxFuture<'a, Result<BackupRecord, RtkkError>> {
        self.backing
            .upsert_encrypted_backup(cluster_id, node_ip, category, rel_path, plaintext)
    }

    fn resolve_download_path(&self, rel_path: &str) -> Result<PathBuf, RtkkError> {
        self.backing.resolve_download_path(rel_path)
    }
}

/// Validates and resolves `rel_path` strictly inside `downloads_root`, blocking lexical traversal and symlink escape.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `rel_path` is empty, absolute, contains `..` / NUL,
/// or resolves via symlink outside `downloads_root`.
pub fn resolve_safe_download_path(
    downloads_root: &Path,
    rel_path: &str,
) -> Result<PathBuf, RtkkError> {
    if rel_path.is_empty() || rel_path.contains('\0') || rel_path.contains('\\') {
        return Err(RtkkError::Storage(format!(
            "invalid downloads path: {rel_path:?}"
        )));
    }
    let rel = Path::new(rel_path);
    if rel.is_absolute() {
        return Err(RtkkError::Storage(format!(
            "downloads path must be relative: {rel_path:?}"
        )));
    }

    let mut clean_segments: Vec<&std::ffi::OsStr> = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => clean_segments.push(seg),
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return Err(RtkkError::Storage(format!(
                    "path traversal or non-normal segment rejected in downloads path: {rel_path:?}"
                )));
            }
        }
    }
    if clean_segments.is_empty() {
        return Err(RtkkError::Storage(
            "downloads path cannot be empty".to_owned(),
        ));
    }

    let canonical_root = std::fs::canonicalize(downloads_root).map_err(|e| {
        RtkkError::Storage(format!(
            "failed to canonicalize downloads root {}: {e}",
            downloads_root.display()
        ))
    })?;

    let mut candidate = canonical_root.clone();
    for seg in clean_segments {
        candidate.push(seg);
        if candidate.exists() || candidate.symlink_metadata().is_ok() {
            let resolved = std::fs::canonicalize(&candidate).map_err(|e| {
                RtkkError::Storage(format!(
                    "failed to resolve downloads path {}: {e}",
                    candidate.display()
                ))
            })?;
            if !resolved.starts_with(&canonical_root) {
                return Err(RtkkError::Storage(format!(
                    "symlink escape rejected for downloads path {rel_path:?}"
                )));
            }
            candidate = resolved;
        }
    }

    if !candidate.starts_with(&canonical_root) {
        return Err(RtkkError::Storage(format!(
            "resolved downloads path escapes root: {rel_path:?}"
        )));
    }

    Ok(candidate)
}

fn verify_or_init_canary(
    conn: &mut Connection,
    cipher: &SecretCipher,
    now_ms: i64,
) -> Result<(), RtkkError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| RtkkError::Storage(format!("failed to begin canary tx: {e}")))?;

    let existing: Option<String> = tx
        .query_row(
            "SELECT value_json FROM system_settings WHERE key = ?1",
            params![CIPHER_CANARY_SETTING_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| RtkkError::Storage(format!("failed to read cipher_canary: {e}")))?;

    if let Some(raw_json) = existing {
        cipher.verify_canary_json(&raw_json)?;
    } else {
        let canary_json = cipher.create_canary_json()?;
        tx.execute(
            "INSERT INTO system_settings (key, value_json, updated_at_ms) VALUES (?1, ?2, ?3)",
            params![CIPHER_CANARY_SETTING_KEY, canary_json, now_ms],
        )
        .map_err(|e| RtkkError::Storage(format!("failed to persist cipher_canary: {e}")))?;
    }

    tx.commit()
        .map_err(|e| RtkkError::Storage(format!("failed to commit canary tx: {e}")))
}

fn map_cluster_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<ClusterRecord, RtkkError>> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let description: String = row.get(2)?;
    let status_raw: String = row.get(3)?;
    let configured_int: i64 = row.get(4)?;
    let current_revision: i64 = row.get(5)?;
    let health_score: Option<i64> = row.get(6)?;
    let last_inspected_ms: Option<i64> = row.get(7)?;
    let monitor_enabled_int: i64 = row.get(8)?;
    let monitor_interval_s: i64 = row.get(9)?;
    let created_at_ms: i64 = row.get(10)?;
    let updated_at_ms: i64 = row.get(11)?;

    Ok(ClusterStatus::parse_db(&status_raw)
        .ok_or_else(|| RtkkError::Storage(format!("invalid cluster status: {status_raw}")))
        .map(|status| ClusterRecord {
            id,
            name,
            description,
            status,
            configured: configured_int != 0,
            current_revision,
            health_score,
            last_inspected_ms,
            monitor_enabled: monitor_enabled_int != 0,
            monitor_interval_s,
            created_at_ms,
            updated_at_ms,
        }))
}

fn map_effective_asset_detail_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<EffectiveAssetDetail, RtkkError>> {
    let asset_path: String = row.get(0)?;
    let kind_raw: String = row.get(1)?;
    let logical_name: String = row.get(2)?;
    let format_raw: String = row.get(3)?;
    let builtin_version: String = row.get(4)?;
    let builtin_content: String = row.get(5)?;
    let builtin_sha256: String = row.get(6)?;
    let builtin_updated_at_ms: i64 = row.get(7)?;

    let override_content: Option<String> = row.get(8)?;
    let override_sha256: Option<String> = row.get(9)?;
    let base_builtin_sha256: Option<String> = row.get(10)?;
    let override_source_raw: Option<String> = row.get(11)?;
    let override_note: Option<String> = row.get(12)?;
    let override_updated_at_ms: Option<i64> = row.get(13)?;

    let parsed = (|| -> Result<EffectiveAssetDetail, RtkkError> {
        let kind = AssetKind::parse_db(&kind_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid asset kind: {kind_raw}")))?;
        let format = AssetFormat::parse_db(&format_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid asset format: {format_raw}")))?;
        let override_source = override_source_raw
            .as_deref()
            .map(|raw| {
                AssetOverrideSource::parse_db(raw).ok_or_else(|| {
                    RtkkError::Storage(format!("invalid asset override source: {raw}"))
                })
            })
            .transpose()?;

        let is_overridden = override_content.is_some();
        let base_drifted = base_builtin_sha256
            .as_deref()
            .is_some_and(|base| base != builtin_sha256);
        let effective_content = override_content.unwrap_or_else(|| builtin_content.clone());
        let effective_sha256 = override_sha256.unwrap_or_else(|| builtin_sha256.clone());
        let updated_at_ms = override_updated_at_ms.unwrap_or(builtin_updated_at_ms);

        Ok(EffectiveAssetDetail {
            asset_path,
            kind,
            logical_name,
            format,
            builtin_version,
            builtin_content,
            builtin_sha256,
            effective_content,
            effective_sha256,
            is_overridden,
            base_drifted,
            base_builtin_sha256,
            override_source,
            override_note,
            updated_at_ms,
        })
    })();
    Ok(parsed)
}

fn map_revision_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<ClusterRevisionRecord, RtkkError>> {
    let id: i64 = row.get(0)?;
    let cluster_id: String = row.get(1)?;
    let revision: i64 = row.get(2)?;
    let vars_raw: String = row.get(3)?;
    let hosts_raw: String = row.get(4)?;
    let roles_raw: String = row.get(5)?;
    let role_vars_raw: String = row.get(6)?;
    let change_note: String = row.get(7)?;
    let source_raw: String = row.get(8)?;
    let created_at_ms: i64 = row.get(9)?;

    let parsed = (|| -> Result<ClusterRevisionRecord, RtkkError> {
        let source = RevisionSource::parse_db(&source_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid revision source: {source_raw}")))?;
        Ok(ClusterRevisionRecord {
            id,
            cluster_id,
            revision,
            vars_json: parse_json(&vars_raw, "vars_json")?,
            hosts_json: parse_json(&hosts_raw, "hosts_json")?,
            roles_json: parse_json(&roles_raw, "roles_json")?,
            role_vars_json: parse_json(&role_vars_raw, "role_vars_json")?,
            change_note,
            source,
            created_at_ms,
        })
    })();
    Ok(parsed)
}

fn map_builtin_asset_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<BuiltinAssetRecord, RtkkError>> {
    let asset_path: String = row.get(0)?;
    let kind_raw: String = row.get(1)?;
    let logical_name: String = row.get(2)?;
    let format_raw: String = row.get(3)?;
    let builtin_version: String = row.get(4)?;
    let content: String = row.get(5)?;
    let content_sha256: String = row.get(6)?;
    let updated_at_ms: i64 = row.get(7)?;

    let parsed = (|| -> Result<BuiltinAssetRecord, RtkkError> {
        let kind = AssetKind::parse_db(&kind_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid asset kind: {kind_raw}")))?;
        let format = AssetFormat::parse_db(&format_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid asset format: {format_raw}")))?;
        Ok(BuiltinAssetRecord {
            asset_path,
            kind,
            logical_name,
            format,
            builtin_version,
            content,
            content_sha256,
            updated_at_ms,
        })
    })();
    Ok(parsed)
}

fn map_manifest_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClusterManifestRecord> {
    let enabled_int: i64 = row.get(3)?;
    let is_template_int: i64 = row.get(5)?;
    Ok(ClusterManifestRecord {
        id: row.get(0)?,
        cluster_id: row.get(1)?,
        name: row.get(2)?,
        enabled: enabled_int != 0,
        apply_order: row.get(4)?,
        is_template: is_template_int != 0,
        content: row.get(6)?,
        content_sha256: row.get(7)?,
        updated_at_ms: row.get(8)?,
    })
}

fn map_job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<JobRecord, RtkkError>> {
    let id: String = row.get(0)?;
    let scope_raw: String = row.get(1)?;
    let cluster_id: Option<String> = row.get(2)?;
    let kind: String = row.get(3)?;
    let title: String = row.get(4)?;
    let cc_raw: String = row.get(5)?;
    let status_raw: String = row.get(6)?;
    let params_raw: String = row.get(7)?;
    let host_stats_raw: String = row.get(8)?;
    let error: Option<String> = row.get(9)?;
    let created_at_ms: i64 = row.get(10)?;
    let started_at_ms: i64 = row.get(11)?;
    let finished_at_ms: Option<i64> = row.get(12)?;

    let parsed = (|| -> Result<JobRecord, RtkkError> {
        let scope = JobScope::parse_db(&scope_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid job scope: {scope_raw}")))?;
        let concurrency_class = ConcurrencyClass::parse_db(&cc_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid concurrency_class: {cc_raw}")))?;
        let status = JobStatus::parse_db(&status_raw)
            .ok_or_else(|| RtkkError::Storage(format!("invalid job status: {status_raw}")))?;
        Ok(JobRecord {
            id,
            scope,
            cluster_id,
            kind,
            title,
            concurrency_class,
            status,
            params_json: parse_json(&params_raw, "params_json")?,
            host_stats_json: parse_json(&host_stats_raw, "host_stats_json")?,
            error,
            created_at_ms,
            started_at_ms,
            finished_at_ms,
        })
    })();
    Ok(parsed)
}

fn map_job_event_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<JobEventRecord, RtkkError>> {
    let job_id: String = row.get(0)?;
    let seq: i64 = row.get(1)?;
    let ts_ms: i64 = row.get(2)?;
    let event_kind: String = row.get(3)?;
    let host: Option<String> = row.get(4)?;
    let failed_int: i64 = row.get(5)?;
    let payload_raw: String = row.get(6)?;

    let parsed = parse_json(&payload_raw, "payload_json").map(|payload_json| JobEventRecord {
        job_id,
        seq,
        ts_ms,
        event_kind,
        host,
        failed: failed_int != 0,
        payload_json,
    });
    Ok(parsed)
}

fn map_certificate_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<CertificateRecord, RtkkError>> {
    let id: i64 = row.get(0)?;
    let cluster_id: Option<String> = row.get(1)?;
    let logical_path: String = row.get(2)?;
    let cn: String = row.get(3)?;
    let issuer: String = row.get(4)?;
    let is_ca_int: i64 = row.get(5)?;
    let sans_raw: String = row.get(6)?;
    let not_before_ms: i64 = row.get(7)?;
    let not_after_ms: i64 = row.get(8)?;
    let cert_pem: String = row.get(9)?;
    let cert_sha256: String = row.get(10)?;
    let has_private_key_int: i64 = row.get(11)?;
    let key_sha256: Option<String> = row.get(12)?;
    let created_at_ms: i64 = row.get(13)?;
    let updated_at_ms: i64 = row.get(14)?;

    let parsed = serde_json::from_str::<Vec<String>>(&sans_raw)
        .map_err(|e| RtkkError::Storage(format!("corrupted certificate sans_json: {e}")))
        .map(|sans| CertificateRecord {
            id,
            cluster_id,
            logical_path,
            cn,
            issuer,
            is_ca: is_ca_int != 0,
            sans,
            not_before_ms,
            not_after_ms,
            cert_pem,
            cert_sha256,
            has_private_key: has_private_key_int != 0,
            key_sha256,
            created_at_ms,
            updated_at_ms,
        });
    Ok(parsed)
}

type CertificatePairRaw = (
    Result<CertificateRecord, RtkkError>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

fn map_certificate_pair_raw(row: &rusqlite::Row<'_>) -> rusqlite::Result<CertificatePairRaw> {
    let record = map_certificate_row(row)?;
    let key_ct: Option<Vec<u8>> = row.get(15)?;
    let key_nonce: Option<Vec<u8>> = row.get(16)?;
    Ok((record, key_ct, key_nonce))
}

fn map_backup_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<BackupRecord, RtkkError>> {
    let id: i64 = row.get(0)?;
    let cluster_id: String = row.get(1)?;
    let node_ip: String = row.get(2)?;
    let cat_raw: String = row.get(3)?;
    let rel_path: String = row.get(4)?;
    let size_bytes: i64 = row.get(5)?;
    let sha256: String = row.get(6)?;
    let collected_at_ms: i64 = row.get(7)?;

    let parsed = BackupCategory::parse_db(&cat_raw)
        .ok_or_else(|| RtkkError::Storage(format!("invalid backup category: {cat_raw}")))
        .map(|category| BackupRecord {
            id,
            cluster_id,
            node_ip,
            category,
            rel_path,
            size_bytes,
            sha256,
            collected_at_ms,
        });
    Ok(parsed)
}

fn map_inspection_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<InspectionRecord, RtkkError>> {
    let id: i64 = row.get(0)?;
    let cluster_id: String = row.get(1)?;
    let trigger_raw: String = row.get(2)?;
    let status_raw: String = row.get(3)?;
    let score: i64 = row.get(4)?;
    let summary_raw: String = row.get(5)?;
    let findings_raw: String = row.get(6)?;
    let duration_ms: i64 = row.get(7)?;
    let created_at_ms: i64 = row.get(8)?;

    let parsed = (|| -> Result<InspectionRecord, RtkkError> {
        let trigger_source = InspectionTrigger::parse_db(&trigger_raw).ok_or_else(|| {
            RtkkError::Storage(format!("invalid inspection trigger_source: {trigger_raw}"))
        })?;
        let status = InspectionStatus::parse_db(&status_raw).ok_or_else(|| {
            RtkkError::Storage(format!("invalid inspection status: {status_raw}"))
        })?;
        Ok(InspectionRecord {
            id,
            cluster_id,
            trigger_source,
            status,
            score,
            summary_json: parse_json(&summary_raw, "summary_json")?,
            findings_json: parse_json(&findings_raw, "findings_json")?,
            duration_ms,
            created_at_ms,
        })
    })();
    Ok(parsed)
}

fn parse_json(raw: &str, field: &str) -> Result<serde_json::Value, RtkkError> {
    serde_json::from_str(raw)
        .map_err(|e| RtkkError::Storage(format!("corrupted JSON in {field}: {e}")))
}

#[cfg(unix)]
fn set_dir_mode(path: &Path, mode: u32) -> Result<(), RtkkError> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|e| {
        RtkkError::Storage(format!(
            "failed to set mode 0{mode:o} on {}: {e}",
            path.display()
        ))
    })
}

#[cfg(not(unix))]
fn set_dir_mode(_path: &Path, _mode: u32) -> Result<(), RtkkError> {
    Ok(())
}
