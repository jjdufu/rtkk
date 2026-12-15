//! Integration and adversarial tests for the embedded `SQLite` multi-cluster store (Stage 3.1).

use rtkk::db::assets::BUILTIN_ASSETS;
use rtkk::db::cipher::{SecretCipher, encode_hex};
use rtkk::db::models::{
    BackupCategory, ClusterStatus, ConcurrencyClass, CreateClusterInput, CreateInspectionInput,
    CreateJobInput, CreateRevisionInput, FinishJobInput, InspectionStatus, InspectionTrigger,
    JobEventRecord, JobListFilter, JobScope, JobStatus, RevisionSource, UpsertCertificateInput,
    UpsertManifestInput,
};
use rtkk::db::{AssetStore, DataDirLayout, SqliteStore};
use rtkk::error::RtkkError;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| format!("clock error: {e}"))?
            .as_nanos();
        let rand_id: u64 = rand::random();
        let path = std::env::temp_dir().join(format!("rtkk-db-test-{tag}-{nanos}-{rand_id:016x}"));
        std::fs::create_dir_all(&path).map_err(|e| format!("create temp dir failed: {e}"))?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.windows(needle.len()).any(|win| win == needle)
}

fn sample_cluster(id: &str, name: &str) -> CreateClusterInput {
    CreateClusterInput {
        id: id.to_owned(),
        name: name.to_owned(),
        description: format!("cluster {name}"),
        status: ClusterStatus::Draft,
        configured: false,
        monitor_enabled: false,
        monitor_interval_s: 300,
    }
}

fn assert_layout_permissions(layout: &DataDirLayout) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir_mode = std::fs::metadata(layout.root())
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o777;
        if dir_mode != 0o700 {
            return Err(format!("expected data_dir mode 0700, got 0{dir_mode:o}"));
        }
        for file in [
            layout.db_path(),
            layout.master_key_file().to_path_buf(),
            layout.known_hosts_path(),
        ] {
            let mode = std::fs::metadata(&file)
                .map_err(|e| e.to_string())?
                .permissions()
                .mode()
                & 0o777;
            if mode != 0o600 {
                return Err(format!(
                    "expected 0600 on {}, got 0{mode:o}",
                    file.display()
                ));
            }
        }
    }
    Ok(())
}

async fn seed_encrypted_markers(
    store: &SqliteStore,
    ssh_marker: &[u8],
    cert_key_marker: &str,
    backup_marker: &[u8],
) -> Result<(), String> {
    store
        .create_cluster(sample_cluster("cls_enc", "encrypted-cluster"))
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_secret("cls_enc", "ssh_private_key", ssh_marker.to_vec())
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_certificate(UpsertCertificateInput {
            cluster_id: Some("cls_enc".to_owned()),
            logical_path: "etcd/ca".to_owned(),
            cn: "etcd-ca".to_owned(),
            issuer: "etcd-ca".to_owned(),
            is_ca: true,
            sans: vec!["127.0.0.1".to_owned()],
            not_before_ms: 1_700_000_000_000,
            not_after_ms: 4_800_000_000_000,
            cert_pem: "-----BEGIN CERTIFICATE-----\nPUBLIC\n-----END CERTIFICATE-----\n".to_owned(),
            key_pem: Some(cert_key_marker.to_owned()),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_encrypted_backup(
            "cls_enc",
            "10.0.0.11",
            BackupCategory::Kubeconfig,
            "cp-1/admin.conf",
            backup_marker.to_vec(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn verify_master_key_rejection_and_hex_reload(
    temp_root: &Path,
    data_dir: &Path,
    orig_key_file: &Path,
    expected_ssh_marker: &[u8],
) -> Result<(), String> {
    let wrong_key_path = temp_root.join("wrong.key");
    std::fs::write(&wrong_key_path, [0x42_u8; 32]).map_err(|e| e.to_string())?;
    let wrong_layout = DataDirLayout::with_overrides(data_dir, None, Some(wrong_key_path));
    if !matches!(SqliteStore::open(wrong_layout), Err(RtkkError::Crypto(_))) {
        return Err("expected RtkkError::Crypto on mismatched master key".to_owned());
    }

    let bad_len_path = temp_root.join("short.key");
    std::fs::write(&bad_len_path, b"too-short-key").map_err(|e| e.to_string())?;
    let bad_layout = DataDirLayout::with_overrides(data_dir, None, Some(bad_len_path));
    if !matches!(SqliteStore::open(bad_layout), Err(RtkkError::Crypto(_))) {
        return Err("expected RtkkError::Crypto on short master key".to_owned());
    }

    let hex_key_path = temp_root.join("hex.key");
    let raw_key = std::fs::read(orig_key_file).map_err(|e| e.to_string())?;
    std::fs::write(&hex_key_path, format!("{}\n", encode_hex(&raw_key)))
        .map_err(|e| e.to_string())?;
    let hex_layout = DataDirLayout::with_overrides(data_dir, None, Some(hex_key_path));
    let reopened = SqliteStore::open(hex_layout).map_err(|e| format!("hex key reopen: {e}"))?;
    let dec_again = reopened
        .decrypt_secret("cls_enc", "ssh_private_key")
        .await
        .map_err(|e| e.to_string())?;
    if dec_again.as_deref() != Some(expected_ssh_marker) {
        return Err("hex-encoded master key failed to decrypt existing secret".to_owned());
    }
    Ok(())
}

#[tokio::test]
async fn permissions_cipher_random_nonce_and_zero_plaintext_at_rest() -> Result<(), String> {
    let dir = TempDir::new("crypto")?;
    let data_dir = dir.path().join("data");
    let layout = DataDirLayout::new(&data_dir);
    let store = SqliteStore::open(layout.clone()).map_err(|e| format!("open failed: {e}"))?;
    assert_layout_permissions(&layout)?;

    let cipher = SecretCipher::load_or_generate(layout.master_key_file())
        .map_err(|e| format!("load cipher: {e}"))?;
    let enc_a = cipher
        .encrypt(b"identical-secret")
        .map_err(|e| e.to_string())?;
    let enc_b = cipher
        .encrypt(b"identical-secret")
        .map_err(|e| e.to_string())?;
    if enc_a.nonce == enc_b.nonce || enc_a.ciphertext == enc_b.ciphertext {
        return Err("expected random 12B nonce to yield distinct ciphertexts".to_owned());
    }
    if enc_a.fingerprint != enc_b.fingerprint || enc_a.fingerprint.len() != 12 {
        return Err("expected deterministic 12-char SHA256 fingerprint".to_owned());
    }

    let ssh_marker = b"SECRET_MARKER_SSH_KEY_9912_PRIVATE_PEM";
    let cert_key_marker = "SECRET_MARKER_CERT_KEY_9912_ECDSA_PEM";
    let backup_marker = b"SECRET_MARKER_BACKUP_9912_ADMIN_CONF";
    seed_encrypted_markers(&store, ssh_marker, cert_key_marker, backup_marker).await?;

    if store
        .decrypt_secret("cls_enc", "ssh_private_key")
        .await
        .map_err(|e| e.to_string())?
        .as_deref()
        != Some(ssh_marker.as_slice())
    {
        return Err("decrypted cluster secret mismatch".to_owned());
    }
    let cert_pair = store
        .get_certificate_pair(Some("cls_enc"), "etcd/ca")
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing certificate pair".to_owned())?;
    if cert_pair.key_pem.as_deref() != Some(cert_key_marker) {
        return Err("decrypted certificate key mismatch".to_owned());
    }
    let dec_backup = store
        .decrypt_backup_by_path("cls_enc", "cp-1/admin.conf")
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing backup".to_owned())?;
    if dec_backup.plaintext.as_slice() != backup_marker {
        return Err("decrypted backup mismatch".to_owned());
    }

    store
        .wal_checkpoint_full()
        .await
        .map_err(|e| e.to_string())?;
    drop(store);

    let db_bytes = std::fs::read(layout.db_path()).map_err(|e| e.to_string())?;
    for (label, needle) in [
        ("cluster_secrets", ssh_marker.as_slice()),
        ("certificates.key", cert_key_marker.as_bytes()),
        ("backups", backup_marker.as_slice()),
    ] {
        if contains_subslice(&db_bytes, needle) {
            return Err(format!("plaintext marker leaked into rtkk.db for {label}!"));
        }
    }

    verify_master_key_rejection_and_hex_reload(
        dir.path(),
        &data_dir,
        layout.master_key_file(),
        ssh_marker,
    )
    .await
}

async fn populate_full_cluster_graph(
    store: &SqliteStore,
    cid: &str,
    name: &str,
) -> Result<(), String> {
    store
        .create_cluster(sample_cluster(cid, name))
        .await
        .map_err(|e| e.to_string())?;
    store
        .create_revision(CreateRevisionInput {
            cluster_id: cid.to_owned(),
            vars_json: json!({"cluster_name": name}),
            hosts_json: json!({"cp-1": "10.0.0.1"}),
            roles_json: json!({"kube_control_plane": ["cp-1"]}),
            role_vars_json: json!({}),
            change_note: "init".to_owned(),
            source: RevisionSource::ApiPut,
            configured: true,
            status: Some(ClusterStatus::Configured),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_secret(cid, "registry_password", b"pw-secret".to_vec())
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_manifest(UpsertManifestInput {
            cluster_id: cid.to_owned(),
            name: "01-pool.yaml".to_owned(),
            enabled: true,
            apply_order: 10,
            is_template: false,
            content: "kind: ConfigMap\n".to_owned(),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_certificate(UpsertCertificateInput {
            cluster_id: Some(cid.to_owned()),
            logical_path: "etcd/ca".to_owned(),
            cn: "etcd-ca".to_owned(),
            issuer: "etcd-ca".to_owned(),
            is_ca: true,
            sans: vec![],
            not_before_ms: 1_700_000_000_000,
            not_after_ms: 4_800_000_000_000,
            cert_pem: "CERT".to_owned(),
            key_pem: Some("KEY".to_owned()),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_encrypted_backup(
            cid,
            "10.0.0.1",
            BackupCategory::Manifest,
            "cp-1/apiserver.yaml",
            b"yaml".to_vec(),
        )
        .await
        .map_err(|e| e.to_string())?;
    let job_id = format!("job-{cid}");
    store
        .create_job(CreateJobInput {
            id: job_id.clone(),
            scope: JobScope::Cluster,
            cluster_id: Some(cid.to_owned()),
            kind: "deploy".to_owned(),
            title: "deploy".to_owned(),
            concurrency_class: ConcurrencyClass::Mutating,
            params_json: json!({}),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .append_job_events(vec![JobEventRecord {
            job_id,
            seq: 1,
            ts_ms: 1_700_000_000_001,
            event_kind: "task_ok".to_owned(),
            host: Some("cp-1".to_owned()),
            failed: false,
            payload_json: json!({"ok": true}),
        }])
        .await
        .map_err(|e| e.to_string())?;
    store
        .create_inspection(CreateInspectionInput {
            cluster_id: cid.to_owned(),
            trigger_source: InspectionTrigger::Manual,
            status: InspectionStatus::Healthy,
            score: 100,
            summary_json: json!({}),
            findings_json: json!([]),
            duration_ms: 120,
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn count_cluster_child_rows(store: &SqliteStore, cid: &str) -> Result<usize, String> {
    let job_id = format!("job-{cid}");
    let total = store
        .list_revisions(cid, 10)
        .await
        .map_err(|e| e.to_string())?
        .len()
        + store
            .list_secret_metadata(cid)
            .await
            .map_err(|e| e.to_string())?
            .len()
        + store
            .list_manifests(cid, false)
            .await
            .map_err(|e| e.to_string())?
            .len()
        + store
            .list_certificates(Some(cid))
            .await
            .map_err(|e| e.to_string())?
            .len()
        + store
            .list_backups(cid)
            .await
            .map_err(|e| e.to_string())?
            .len()
        + store
            .list_jobs(JobListFilter {
                cluster_id: Some(cid.to_owned()),
                limit: 10,
                ..JobListFilter::default()
            })
            .await
            .map_err(|e| e.to_string())?
            .len()
        + store
            .list_job_events(&job_id, 0, 10, false)
            .await
            .map_err(|e| e.to_string())?
            .len()
        + store
            .list_inspections(cid, 10, 0)
            .await
            .map_err(|e| e.to_string())?
            .len();
    Ok(total)
}

#[tokio::test]
async fn foreign_key_cascade_preserves_other_clusters_and_global_rows() -> Result<(), String> {
    let dir = TempDir::new("cascade")?;
    let layout = DataDirLayout::new(dir.path().join("data"));
    let store = SqliteStore::open(layout).map_err(|e| e.to_string())?;

    populate_full_cluster_graph(&store, "cls_a", "cluster-a").await?;
    populate_full_cluster_graph(&store, "cls_b", "cluster-b").await?;

    store
        .upsert_certificate(UpsertCertificateInput {
            cluster_id: None,
            logical_path: "global/root-ca".to_owned(),
            cn: "global-ca".to_owned(),
            issuer: "global-ca".to_owned(),
            is_ca: true,
            sans: vec![],
            not_before_ms: 1_700_000_000_000,
            not_after_ms: 4_800_000_000_000,
            cert_pem: "GLOBAL-CERT".to_owned(),
            key_pem: Some("GLOBAL-KEY".to_owned()),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .create_job(CreateJobInput {
            id: "job-global-1".to_owned(),
            scope: JobScope::Global,
            cluster_id: None,
            kind: "artifacts_download".to_owned(),
            title: "download".to_owned(),
            concurrency_class: ConcurrencyClass::Mutating,
            params_json: json!({}),
        })
        .await
        .map_err(|e| e.to_string())?;

    let deleted = store
        .delete_cluster("cls_a")
        .await
        .map_err(|e| e.to_string())?;
    if !deleted {
        return Err("expected cls_a deletion to return true".to_owned());
    }
    if store
        .get_cluster("cls_a")
        .await
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("cls_a should be deleted".to_owned());
    }
    if count_cluster_child_rows(&store, "cls_a").await? != 0 {
        return Err("cls_a cascade failed: orphaned child rows remain".to_owned());
    }
    if store
        .get_cluster("cls_b")
        .await
        .map_err(|e| e.to_string())?
        .is_none()
        || count_cluster_child_rows(&store, "cls_b").await? != 8
        || store
            .list_certificates(None)
            .await
            .map_err(|e| e.to_string())?
            .len()
            != 1
        || store
            .get_job("job-global-1")
            .await
            .map_err(|e| e.to_string())?
            .is_none()
    {
        return Err("deleting cls_a unexpectedly damaged cls_b or global rows".to_owned());
    }
    Ok(())
}

#[tokio::test]
async fn builtin_assets_reconcile_and_crash_job_recovery() -> Result<(), String> {
    let dir = TempDir::new("reconcile")?;
    let layout = DataDirLayout::new(dir.path().join("data"));
    let store = SqliteStore::open(layout.clone()).map_err(|e| e.to_string())?;
    let first = store.startup_report();
    if first.assets.upserted != BUILTIN_ASSETS.len() || first.assets.deleted != 0 {
        return Err(format!("unexpected initial reconcile report: {first:?}"));
    }

    store
        .create_job(CreateJobInput {
            id: "job-crashed".to_owned(),
            scope: JobScope::Global,
            cluster_id: None,
            kind: "artifacts_download".to_owned(),
            title: "download".to_owned(),
            concurrency_class: ConcurrencyClass::Mutating,
            params_json: json!({}),
        })
        .await
        .map_err(|e| e.to_string())?;
    drop(store);

    let raw_conn = rusqlite::Connection::open(layout.db_path()).map_err(|e| e.to_string())?;
    raw_conn
        .execute(
            "UPDATE builtin_assets SET content = 'TAMPERED', content_sha256 = 'deadbeef' \
             WHERE asset_path = 'playbooks/deploy.yaml'",
            [],
        )
        .map_err(|e| e.to_string())?;
    raw_conn
        .execute(
            "INSERT INTO builtin_assets \
                (asset_path, kind, logical_name, format, builtin_version, content, content_sha256, updated_at_ms) \
             VALUES ('playbooks/obsolete.yaml', 'playbook', 'obsolete', 'yaml', '0.0.1', 'old', '0000', 1)",
            [],
        )
        .map_err(|e| e.to_string())?;
    drop(raw_conn);

    let store2 = SqliteStore::open(layout).map_err(|e| e.to_string())?;
    let second = store2.startup_report();
    if second.assets.upserted != 1
        || second.assets.deleted != 1
        || second.assets.unchanged != BUILTIN_ASSETS.len() - 1
        || second.recovered_jobs != 1
    {
        return Err(format!("unexpected restart reconcile report: {second:?}"));
    }

    let deploy = store2
        .get_builtin_asset("playbooks/deploy.yaml")
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing deploy asset after reconcile".to_owned())?;
    if deploy.content == "TAMPERED" {
        return Err("tampered builtin asset was not restored".to_owned());
    }
    if store2
        .get_builtin_asset("playbooks/obsolete.yaml")
        .await
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("obsolete builtin asset was not deleted".to_owned());
    }
    let crashed = store2
        .get_job("job-crashed")
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing recovered job".to_owned())?;
    if crashed.status != JobStatus::Failed
        || crashed.error.as_deref() != Some("daemon_restarted_during_execution")
        || crashed.finished_at_ms.is_none()
    {
        return Err(format!("crashed job not recovered properly: {crashed:?}"));
    }
    Ok(())
}

async fn run_concurrent_event_batch_workload(store: &Arc<SqliteStore>) -> Result<(), String> {
    let mut handles = Vec::new();
    for seq in 1_i64..=80_i64 {
        let s = Arc::clone(store);
        handles.push(tokio::spawn(async move {
            s.append_job_events(vec![JobEventRecord {
                job_id: "job-batch".to_owned(),
                seq,
                ts_ms: 1_700_000_000_000 + seq,
                event_kind: "task_event".to_owned(),
                host: Some("cp-1".to_owned()),
                failed: seq % 10 == 0,
                payload_json: json!({"seq": seq}),
            }])
            .await
        }));
    }
    for _ in 0..16 {
        let s = Arc::clone(store);
        handles.push(tokio::spawn(async move {
            let _ = s.list_clusters().await?;
            let _ = s.list_job_events("job-batch", 0, 100, false).await?;
            Ok(())
        }));
    }
    for handle in handles {
        handle
            .await
            .map_err(|e| format!("join failed: {e}"))?
            .map_err(|e| format!("task failed: {e}"))?;
    }

    store
        .append_job_events(vec![JobEventRecord {
            job_id: "job-batch".to_owned(),
            seq: 1,
            ts_ms: 999,
            event_kind: "duplicate".to_owned(),
            host: None,
            failed: true,
            payload_json: json!({"dup": true}),
        }])
        .await
        .map_err(|e| e.to_string())?;
    store.flush_job_events().await.map_err(|e| e.to_string())
}

async fn verify_retention_pruning(store: &SqliteStore) -> Result<(), String> {
    store
        .finish_job(FinishJobInput {
            id: "job-batch".to_owned(),
            status: JobStatus::Succeeded,
            host_stats_json: json!({"cp-1": {"ok": 80}}),
            error: None,
        })
        .await
        .map_err(|e| e.to_string())?;

    for idx in 1..=5_u8 {
        let jid = format!("job-extra-{idx}");
        store
            .create_job(CreateJobInput {
                id: jid.clone(),
                scope: JobScope::Cluster,
                cluster_id: Some("cls_p".to_owned()),
                kind: "harden".to_owned(),
                title: jid.clone(),
                concurrency_class: ConcurrencyClass::Mutating,
                params_json: json!({}),
            })
            .await
            .map_err(|e| e.to_string())?;
        store
            .finish_job(FinishJobInput {
                id: jid,
                status: JobStatus::Succeeded,
                host_stats_json: json!({}),
                error: None,
            })
            .await
            .map_err(|e| e.to_string())?;
    }

    let kept_jobs = store
        .list_jobs(JobListFilter {
            cluster_id: Some("cls_p".to_owned()),
            limit: 50,
            ..JobListFilter::default()
        })
        .await
        .map_err(|e| e.to_string())?;
    if kept_jobs.len() != 3 {
        return Err(format!("expected 3 retained jobs, got {}", kept_jobs.len()));
    }
    if !store
        .list_job_events("job-batch", 0, 10, false)
        .await
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Err("pruned job events were not cascade-deleted".to_owned());
    }

    for idx in 1..=7_i64 {
        store
            .create_inspection(CreateInspectionInput {
                cluster_id: "cls_p".to_owned(),
                trigger_source: InspectionTrigger::Scheduled,
                status: InspectionStatus::Healthy,
                score: 90 + (idx % 10),
                summary_json: json!({"round": idx}),
                findings_json: json!([]),
                duration_ms: 50,
            })
            .await
            .map_err(|e| e.to_string())?;
    }
    let kept_inspections = store
        .list_inspections("cls_p", 50, 0)
        .await
        .map_err(|e| e.to_string())?;
    if kept_inspections.len() != 4 {
        return Err(format!(
            "expected 4 retained inspections, got {}",
            kept_inspections.len()
        ));
    }
    Ok(())
}

#[tokio::test]
async fn concurrent_reads_microbatch_events_and_retention_pruning() -> Result<(), String> {
    let dir = TempDir::new("batch-prune")?;
    let layout = DataDirLayout::new(dir.path().join("data"));
    let store = Arc::new(SqliteStore::open(layout).map_err(|e| e.to_string())?);

    store
        .set_system_setting("retention.max_jobs_per_cluster".to_owned(), "3".to_owned())
        .await
        .map_err(|e| e.to_string())?;
    store
        .set_system_setting(
            "retention.max_inspections_per_cluster".to_owned(),
            "4".to_owned(),
        )
        .await
        .map_err(|e| e.to_string())?;
    store
        .create_cluster(sample_cluster("cls_p", "prune-cluster"))
        .await
        .map_err(|e| e.to_string())?;
    store
        .create_job(CreateJobInput {
            id: "job-batch".to_owned(),
            scope: JobScope::Cluster,
            cluster_id: Some("cls_p".to_owned()),
            kind: "deploy".to_owned(),
            title: "batch".to_owned(),
            concurrency_class: ConcurrencyClass::Mutating,
            params_json: json!({}),
        })
        .await
        .map_err(|e| e.to_string())?;

    run_concurrent_event_batch_workload(&store).await?;

    let all_events = store
        .list_job_events("job-batch", 0, 200, false)
        .await
        .map_err(|e| e.to_string())?;
    let failed_events = store
        .list_job_events("job-batch", 0, 200, true)
        .await
        .map_err(|e| e.to_string())?;
    let tail = store
        .tail_job_events("job-batch", 5, false)
        .await
        .map_err(|e| e.to_string())?;
    if all_events.len() != 80 || failed_events.len() != 8 || tail.len() != 5 {
        return Err(format!(
            "unexpected event counts: all={} failed={} tail={}",
            all_events.len(),
            failed_events.len(),
            tail.len()
        ));
    }
    if tail.first().map(|e| e.seq) != Some(76) || tail.last().map(|e| e.seq) != Some(80) {
        return Err(format!("unexpected tail sequence bounds: {tail:?}"));
    }

    verify_retention_pruning(&store).await
}

#[tokio::test]
async fn resolve_download_path_blocks_traversal_and_symlinks() -> Result<(), String> {
    let dir = TempDir::new("downloads-guard")?;
    let layout = DataDirLayout::new(dir.path().join("data"));
    let store = SqliteStore::open(layout.clone()).map_err(|e| e.to_string())?;

    let valid = store
        .resolve_download_path("bin/kubeadm")
        .map_err(|e| e.to_string())?;
    if !valid.ends_with("downloads/bin/kubeadm") {
        return Err(format!("unexpected resolved path: {}", valid.display()));
    }

    for bad in [
        "",
        "../master.key",
        "bin/../../master.key",
        "/etc/passwd",
        "./bin/kubeadm",
        "bin\\kubeadm",
    ] {
        if store.resolve_download_path(bad).is_ok() {
            return Err(format!("expected path {bad:?} to be rejected"));
        }
    }

    #[cfg(unix)]
    {
        let link_path = layout.downloads_bin_dir().join("escape-key");
        std::os::unix::fs::symlink(layout.master_key_file(), &link_path)
            .map_err(|e| format!("create symlink: {e}"))?;
        if store.resolve_download_path("bin/escape-key").is_ok() {
            return Err("expected symlink escaping downloads root to be rejected".to_owned());
        }
    }

    Ok(())
}

async fn seed_cleanup_store_fixture(store: &SqliteStore, cid: &str) -> Result<(), String> {
    store
        .create_cluster(CreateClusterInput {
            id: cid.to_owned(),
            name: "cleanup-db-test".to_owned(),
            description: String::new(),
            status: ClusterStatus::Healthy,
            configured: true,
            monitor_enabled: true,
            monitor_interval_s: 300,
        })
        .await
        .map_err(|e| e.to_string())?;

    for lpath in ["custom/registry-ca", "etcd/ca", "cilium/ca"] {
        store
            .upsert_certificate(UpsertCertificateInput {
                cluster_id: Some(cid.to_owned()),
                logical_path: lpath.to_owned(),
                cn: lpath.to_owned(),
                issuer: "test".to_owned(),
                is_ca: true,
                sans: vec![],
                not_before_ms: 1_000,
                not_after_ms: 9_999_999_999_000,
                cert_pem: "-----BEGIN CERTIFICATE-----\nTEST\n-----END CERTIFICATE-----\n"
                    .to_owned(),
                key_pem: Some(
                    "-----BEGIN PRIVATE KEY-----\nKEY\n-----END PRIVATE KEY-----\n".to_owned(),
                ),
            })
            .await
            .map_err(|e| e.to_string())?;
    }

    store
        .upsert_encrypted_backup(
            cid,
            "10.0.0.11",
            BackupCategory::Kubeconfig,
            "nodes/10.0.0.11/kubeconfig/admin.conf",
            b"apiVersion: v1".to_vec(),
        )
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_encrypted_backup(
            cid,
            "10.0.0.11",
            BackupCategory::Pki,
            "nodes/10.0.0.11/pki/apiserver.crt",
            b"cert-bytes".to_vec(),
        )
        .await
        .map_err(|e| e.to_string())?;

    store
        .create_inspection(CreateInspectionInput {
            cluster_id: cid.to_owned(),
            trigger_source: InspectionTrigger::Manual,
            status: InspectionStatus::Healthy,
            score: 98,
            summary_json: json!({"ok": 12}),
            findings_json: json!([]),
            duration_ms: 40,
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn verify_scheduled_vs_manual_inspection_guard(
    store: &SqliteStore,
    cid: &str,
) -> Result<(), String> {
    store
        .create_inspection(CreateInspectionInput {
            cluster_id: cid.to_owned(),
            trigger_source: InspectionTrigger::Scheduled,
            status: InspectionStatus::Critical,
            score: 40,
            summary_json: json!({"ok": 1}),
            findings_json: json!([]),
            duration_ms: 20,
        })
        .await
        .map_err(|e| e.to_string())?;
    let after_sched = store
        .get_cluster(cid)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("missing cluster after scheduled inspection")?;
    if after_sched.status != ClusterStatus::Configured || after_sched.health_score.is_some() {
        return Err(format!(
            "in-flight scheduled inspection must not overwrite reset cluster state: {after_sched:?}"
        ));
    }

    store
        .create_inspection(CreateInspectionInput {
            cluster_id: cid.to_owned(),
            trigger_source: InspectionTrigger::Manual,
            status: InspectionStatus::Healthy,
            score: 95,
            summary_json: json!({"ok": 12}),
            findings_json: json!([]),
            duration_ms: 25,
        })
        .await
        .map_err(|e| e.to_string())?;
    let after_manual = store
        .get_cluster(cid)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("missing cluster after manual inspection")?;
    if after_manual.status != ClusterStatus::Healthy || after_manual.health_score != Some(95) {
        return Err(format!(
            "manual inspection must still update cluster state: {after_manual:?}"
        ));
    }
    Ok(())
}

#[tokio::test]
async fn finalize_cluster_cleanup_preserves_custom_certs_and_guards_scheduled_inspections()
-> Result<(), String> {
    let dir = TempDir::new("cleanup-finalize")?;
    let store = SqliteStore::open(DataDirLayout::new(dir.path().join("data")))
        .map_err(|e| e.to_string())?;
    let cid = "cls_cleanup_db";
    seed_cleanup_store_fixture(&store, cid).await?;

    store
        .finalize_cluster_cleanup(cid, false)
        .await
        .map_err(|e| e.to_string())?;

    let certs = store
        .list_certificates(Some(cid))
        .await
        .map_err(|e| e.to_string())?;
    let cert_paths: Vec<&str> = certs.iter().map(|c| c.logical_path.as_str()).collect();
    if cert_paths != vec!["custom/registry-ca"] {
        return Err(format!(
            "expected only custom/registry-ca retained, got {cert_paths:?}"
        ));
    }
    let backups_kept = store.list_backups(cid).await.map_err(|e| e.to_string())?;
    if backups_kept.len() != 2 {
        return Err(format!(
            "expected 2 backups preserved when wipe_backups=false, got {}",
            backups_kept.len()
        ));
    }
    let rec = store
        .get_cluster(cid)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("missing cluster after cleanup")?;
    if rec.status != ClusterStatus::Configured
        || rec.health_score.is_some()
        || rec.last_inspected_ms.is_some()
        || rec.monitor_enabled
    {
        return Err(format!("unexpected cluster state after cleanup: {rec:?}"));
    }

    verify_scheduled_vs_manual_inspection_guard(&store, cid).await?;

    store
        .finalize_cluster_cleanup(cid, true)
        .await
        .map_err(|e| e.to_string())?;
    let backups_wiped = store.list_backups(cid).await.map_err(|e| e.to_string())?;
    if !backups_wiped.is_empty() {
        return Err(format!(
            "expected backups cleared when wipe_backups=true, got {}",
            backups_wiped.len()
        ));
    }
    let certs_after_wipe = store
        .list_certificates(Some(cid))
        .await
        .map_err(|e| e.to_string())?;
    if certs_after_wipe.len() != 1
        || certs_after_wipe.first().map(|c| c.logical_path.as_str()) != Some("custom/registry-ca")
    {
        return Err(
            "custom/* certificate must still be preserved when wipe_backups=true".to_owned(),
        );
    }
    Ok(())
}
