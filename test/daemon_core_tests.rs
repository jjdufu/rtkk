//! Integration tests for Step 02 Daemon core: token/session auth, single-flight mutating
//! [`JobManager`] mutex (`409 CONFLICT_ACTIVE_JOB`), and gapless JSONL + live SSE event replay.

use axum::response::IntoResponse as _;
use rtkk::daemon::jobs::{JobConcurrencyClass, JobLockPlan, JobStatus, SpawnScopedJobSpec};
use rtkk::daemon::{ServeOptions, build_app_router, initialize_daemon_state};
use rtkk::db::AssetStore as _;
use rtkk::db::models::{
    BackupCategory, ClusterStatus, CreateClusterInput, CreateInspectionInput, CreateRevisionInput,
    InspectionStatus, InspectionTrigger, JobScope, RevisionSource, UpsertCertificateInput,
};
use rtkk::logging::{ExecutionEvent, emit_event};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Notify;

struct TempDaemonDir {
    path: PathBuf,
}

impl TempDaemonDir {
    fn new(prefix: &str) -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("rtkk-s02-{prefix}-{pid}-{nanos}"));
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        Ok(Self { path })
    }
}

impl Drop for TempDaemonDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn ensure(cond: bool, msg: &str) -> Result<(), String> {
    if cond { Ok(()) } else { Err(msg.to_string()) }
}

fn test_serve_opts(data_dir: &std::path::Path, token_file: PathBuf) -> ServeOptions {
    ServeOptions {
        listen: "127.0.0.1:0".to_string(),
        data_dir: data_dir.to_path_buf(),
        token_file: Some(token_file),
        master_key_file: None,
    }
}

#[tokio::test]
async fn mutating_job_mutex_blocks_concurrent_writes() -> Result<(), String> {
    let dir = TempDaemonDir::new("mutex")?;
    let opts = ServeOptions {
        listen: "127.0.0.1:0".to_string(),
        data_dir: dir.path.clone(),
        token_file: Some(dir.path.join("admin.token")),
        master_key_file: None,
    };
    let (state, _token_path, bootstrapped) =
        initialize_daemon_state(&opts).map_err(|e| e.to_string())?;
    ensure(bootstrapped, "token must bootstrap on empty workspace")?;

    let gate = Arc::new(Notify::new());
    let gate_for_job = Arc::clone(&gate);

    let first = state
        .jobs()
        .spawn_job(
            "deploy",
            "Cluster deploy",
            JobConcurrencyClass::Mutating,
            move |_cancel| async move {
                gate_for_job.notified().await;
                Ok(())
            },
        )
        .map_err(|_| "first mutating job must succeed".to_string())?;

    // Second mutating job while first is running must return 409 CONFLICT_ACTIVE_JOB
    let Err(conflict_err) = state.jobs().spawn_job(
        "cleanup",
        "Cluster cleanup",
        JobConcurrencyClass::Mutating,
        |_cancel| async move { Ok(()) },
    ) else {
        return Err("expected second mutating job to be blocked".to_string());
    };
    let resp = conflict_err.into_response();
    ensure(
        resp.status() == axum::http::StatusCode::CONFLICT,
        &format!("expected 409 CONFLICT, got {}", resp.status()),
    )?;

    // Read-only job must NOT be blocked while mutating job holds the lock
    let readonly = state
        .jobs()
        .spawn_job(
            "check",
            "Read-only preflight check",
            JobConcurrencyClass::Readonly,
            |_cancel| async move { Ok(()) },
        )
        .map_err(|_| "readonly job must run concurrently alongside mutating job".to_string())?;

    gate.notify_one();

    for _ in 0..50 {
        let d1 = state.jobs().get_job(&first.id);
        let d2 = state.jobs().get_job(&readonly.id);
        if d1.is_some_and(|d| d.summary.status == JobStatus::Succeeded)
            && d2.is_some_and(|d| d.summary.status == JobStatus::Succeeded)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    ensure(
        state.jobs().active_mutating_job_id().is_none(),
        "active mutating lock must clear once first job completes",
    )?;
    Ok(())
}

#[tokio::test]
async fn sse_replays_persisted_jsonl_and_tails_live_events() -> Result<(), String> {
    let dir = TempDaemonDir::new("sse")?;
    let token_path = dir.path.join("admin.token");
    let opts = test_serve_opts(&dir.path, token_path.clone());
    let (state, _, _) = initialize_daemon_state(&opts).map_err(|e| e.to_string())?;
    let token = std::fs::read_to_string(&token_path)
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let app = build_app_router(state.clone());
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let resume_live = Arc::new(Notify::new());
    let resume_clone = Arc::clone(&resume_live);
    let summary = state
        .jobs()
        .spawn_job(
            "playbook_run",
            "SSE replay & live tail test",
            JobConcurrencyClass::Mutating,
            move |_cancel| async move {
                let _ = emit_event(ExecutionEvent::PlayStarted {
                    play_name: "Historical Play".to_string(),
                    hosts: vec!["c23-p61".to_string()],
                });
                resume_clone.notified().await;
                let _ = emit_event(ExecutionEvent::TaskFinished {
                    task_name: "Live Task".to_string(),
                    host: "c23-p61".to_string(),
                    changed: true,
                    failed: false,
                    skipped: false,
                    stdout: "applied".to_string(),
                    stderr: String::new(),
                    duration_ms: 15,
                });
                Ok(())
            },
        )
        .map_err(|_| "failed to spawn SSE test job".to_string())?;

    // Allow event #1 to flush to JSONL before SSE client connects
    tokio::time::sleep(Duration::from_millis(60)).await;

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let sse_url = format!("http://{addr}/api/v1/jobs/{}/events", summary.id);
    let sse_fut = tokio::spawn({
        let c = client.clone();
        let tok = token.clone();
        let url = sse_url.clone();
        async move {
            c.get(&url)
                .bearer_auth(&tok)
                .send()
                .await
                .map_err(|e| e.to_string())?
                .text()
                .await
                .map_err(|e| e.to_string())
        }
    });

    tokio::time::sleep(Duration::from_millis(60)).await;
    resume_live.notify_one();

    let live_sse_body = sse_fut.await.map_err(|e| e.to_string())??;
    ensure(
        live_sse_body.contains("Historical Play"),
        "SSE stream must replay historical JSONL event",
    )?;
    ensure(
        live_sse_body.contains("Live Task"),
        "SSE stream must tail live incremental event",
    )?;
    ensure(
        live_sse_body.contains("event: job_state") && live_sse_body.contains("succeeded"),
        "SSE stream must emit terminal job_state frame",
    )?;

    let post_body = client
        .get(&sse_url)
        .bearer_auth(&token)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    ensure(
        post_body.contains("Historical Play") && post_body.contains("Live Task"),
        "post-completion SSE replay must return all persisted events",
    )?;
    server_handle.abort();
    Ok(())
}

async fn seed_two_clusters(state: &rtkk::daemon::state::DaemonState) -> Result<(), String> {
    for (cid, name) in [("cls_a", "alpha"), ("cls_b", "beta")] {
        state
            .store()
            .create_cluster(CreateClusterInput {
                id: cid.to_owned(),
                name: name.to_owned(),
                description: String::new(),
                status: ClusterStatus::Configured,
                configured: true,
                monitor_enabled: false,
                monitor_interval_s: 300,
            })
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn spawn_blocking_cluster_deploy(
    state: &rtkk::daemon::state::DaemonState,
    cid: &str,
    mut gate_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<String, String> {
    state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid.to_owned()),
                kind: "deploy".to_owned(),
                title: format!("deploy {cid}"),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::ClusterExclusiveAndArtifactsRead(cid.to_owned()),
                params_json: serde_json::json!({}),
            },
            move |_| async move {
                let _ = gate_rx.wait_for(|&released| released).await;
                Ok(())
            },
        )
        .await
        .map(|s| s.id)
        .map_err(|_| format!("cluster {cid} deploy should succeed"))
}

#[tokio::test]
async fn two_tier_scoped_locks_allow_parallel_clusters_and_guard_artifacts() -> Result<(), String> {
    let dir = TempDaemonDir::new("two-tier")?;
    let opts = ServeOptions {
        listen: "127.0.0.1:0".to_string(),
        data_dir: dir.path.clone(),
        token_file: Some(dir.path.join("admin.token")),
        master_key_file: None,
    };
    let (state, _, _) = initialize_daemon_state(&opts).map_err(|e| e.to_string())?;
    seed_two_clusters(&state).await?;

    let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
    let job_a = spawn_blocking_cluster_deploy(&state, "cls_a", gate_rx.clone()).await?;
    let job_b = spawn_blocking_cluster_deploy(&state, "cls_b", gate_rx).await?;

    let Err(download_conflict) = state
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Global,
                cluster_id: None,
                kind: "artifacts_download".to_owned(),
                title: "download".to_owned(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::GlobalArtifactsExclusive,
                params_json: serde_json::json!({}),
            },
            |_| async move { Ok(()) },
        )
        .await
    else {
        return Err("expected global artifacts download to be rejected during deploy".to_owned());
    };
    ensure(
        download_conflict.into_response().status() == axum::http::StatusCode::CONFLICT,
        "expected 409 CONFLICT on global artifacts write contention",
    )?;

    let Err(delete_conflict) = state.jobs().try_acquire_cluster_lock("cls_a", "delete") else {
        return Err("expected cluster A delete guard to fail while job_a active".to_owned());
    };
    ensure(
        delete_conflict.into_response().status() == axum::http::StatusCode::CONFLICT,
        "expected 409 CONFLICT on busy cluster delete guard",
    )?;

    let _ = gate_tx.send(true);
    for _ in 0..50 {
        let da = state.jobs().get_job(&job_a);
        let db = state.jobs().get_job(&job_b);
        if da.is_some_and(|d| d.summary.status == JobStatus::Succeeded)
            && db.is_some_and(|d| d.summary.status == JobStatus::Succeeded)
            && state.jobs().artifacts_lock_snapshot().active_readers == 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let _write_guard = state
        .jobs()
        .try_acquire_artifacts_write("post-deploy-upload")
        .map_err(|_| "artifacts write lock should be free after deployments finish".to_owned())?;
    let _cls_guard = state
        .jobs()
        .try_acquire_cluster_lock("cls_a", "post-deploy-delete")
        .map_err(|_| "cluster A lock should be free after deployment finishes".to_owned())?;
    Ok(())
}

async fn seed_cleanup_daemon_certs_and_backup(
    store: &rtkk::db::SqliteStore,
    cid: &str,
) -> Result<(), String> {
    let ca_pair = rtkk::cert::generate_certificate_in_memory("test-ca", &[], true, 8760, None)
        .map_err(|e| e.to_string())?;
    for lpath in ["custom/registry-ca", "etcd/ca"] {
        store
            .upsert_certificate(UpsertCertificateInput {
                cluster_id: Some(cid.to_owned()),
                logical_path: lpath.to_owned(),
                cn: ca_pair.metadata.cn.clone(),
                issuer: ca_pair.metadata.issuer.clone(),
                is_ca: true,
                sans: vec![],
                not_before_ms: ca_pair.metadata.not_before_ms,
                not_after_ms: ca_pair.metadata.not_after_ms,
                cert_pem: ca_pair.cert_pem.clone(),
                key_pem: Some(ca_pair.key_pem.clone()),
            })
            .await
            .map_err(|e| e.to_string())?;
    }
    store
        .upsert_certificate(UpsertCertificateInput {
            cluster_id: Some(cid.to_owned()),
            logical_path: "kubernetes/sa".to_owned(),
            cn: "kubernetes/sa".to_owned(),
            issuer: String::new(),
            is_ca: false,
            sans: vec![],
            not_before_ms: 0,
            not_after_ms: 0,
            cert_pem: "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEsa\n-----END PUBLIC KEY-----\n"
                .to_owned(),
            key_pem: Some(
                "-----BEGIN PRIVATE KEY-----\nSAKEY\n-----END PRIVATE KEY-----\n".to_owned(),
            ),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_encrypted_backup(
            cid,
            "127.0.0.1",
            BackupCategory::Kubeconfig,
            "nodes/127.0.0.1/kubeconfig/admin.conf",
            b"kubeconfig-data".to_vec(),
        )
        .await
        .map_err(|e| e.to_string())?;
    store
        .create_inspection(CreateInspectionInput {
            cluster_id: cid.to_owned(),
            trigger_source: InspectionTrigger::Manual,
            status: InspectionStatus::Healthy,
            score: 99,
            summary_json: serde_json::json!({"ok": 12}),
            findings_json: serde_json::json!([]),
            duration_ms: 15,
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn seed_cleanup_daemon_cluster(
    state: &rtkk::daemon::state::DaemonState,
    cid: &str,
    force_reinstall_in_vars: bool,
) -> Result<(), String> {
    let store = state.store();
    store
        .create_cluster(CreateClusterInput {
            id: cid.to_owned(),
            name: format!("name-{cid}"),
            description: String::new(),
            status: ClusterStatus::Healthy,
            configured: true,
            monitor_enabled: true,
            monitor_interval_s: 300,
        })
        .await
        .map_err(|e| e.to_string())?;
    let mut vars = serde_json::json!({
        "control_plane_endpoint": "127.0.0.1:6443",
        "vip_interface": "lo",
        "registry": {"url": "127.0.0.1:5000/rtkk", "host": "127.0.0.1:5000"}
    });
    if force_reinstall_in_vars && let Some(obj) = vars.as_object_mut() {
        obj.insert("force_reinstall".to_owned(), serde_json::json!(true));
    }
    store
        .create_revision(CreateRevisionInput {
            cluster_id: cid.to_owned(),
            vars_json: vars,
            hosts_json: serde_json::json!({
                "cp-local": {"ip": "127.0.0.1", "ansible_connection": "local"}
            }),
            roles_json: serde_json::json!({
                "kube_control_plane": ["cp-local"],
                "kube_node": ["cp-local"],
                "etcd": ["cp-local"]
            }),
            role_vars_json: serde_json::json!({}),
            change_note: "seed".to_owned(),
            source: RevisionSource::ApiPut,
            configured: true,
            status: Some(ClusterStatus::Healthy),
        })
        .await
        .map_err(|e| e.to_string())?;
    seed_cleanup_daemon_certs_and_backup(store, cid).await
}

async fn assert_run_returns_400(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    cid: &str,
    body: serde_json::Value,
    label: &str,
) -> Result<(), String> {
    let resp = client
        .post(format!("{base}/api/v1/clusters/{cid}/operations/run"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("{label} send failed: {e}"))?;
    let status = resp.status();
    let payload: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("{label} json parse failed: {e}"))?;
    ensure(
        status == reqwest::StatusCode::BAD_REQUEST
            && payload.get("code").and_then(serde_json::Value::as_str) == Some("INVALID_ARGUMENT"),
        &format!("{label} expected 400 INVALID_ARGUMENT, got {status} {payload}"),
    )
}

async fn wait_job_succeeded(
    state: &rtkk::daemon::state::DaemonState,
    job_id: &str,
) -> Result<(), String> {
    for _ in 0..100 {
        if let Some(detail) = state.jobs().get_job(job_id) {
            match detail.summary.status {
                JobStatus::Succeeded => return Ok(()),
                JobStatus::Failed | JobStatus::Cancelled => {
                    return Err(format!(
                        "job {job_id} ended in {:?}: {:?}",
                        detail.summary.status, detail.summary.error
                    ));
                }
                JobStatus::Queued | JobStatus::Running => {}
            }
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    Err(format!("job {job_id} timed out"))
}

async fn assert_negative_cleanup_and_deploy_guards(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    cid: &str,
    cid_inv_fr: &str,
) -> Result<(), String> {
    for (target_cid, payload, label) in [
        (
            cid,
            serde_json::json!({"playbook":"cleanup","extra_vars":{"pki_dir":"/etc"}}),
            "unknown key",
        ),
        (
            cid,
            serde_json::json!({"playbook":"cleanup","extra_vars":{"wipe_backups":"true"}}),
            "non-bool wipe_backups",
        ),
        (
            cid,
            serde_json::json!({"playbook":"cleanup","extra_vars":{"cleanup_profile":"rtkk","purge_docker":true}}),
            "rtkk + purge_docker",
        ),
        (
            cid,
            serde_json::json!({"playbook":"cleanup","tags":["stage2"]}),
            "disallowed cleanup tag",
        ),
        (
            cid,
            serde_json::json!({"playbook":"deploy","extra_vars":{"force_reinstall":"true"}}),
            "non-bool force_reinstall",
        ),
        (
            cid,
            serde_json::json!({"playbook":"deploy","tags":["check"],"extra_vars":{"force_reinstall":true}}),
            "deploy tags + extra force_reinstall",
        ),
        (
            cid_inv_fr,
            serde_json::json!({"playbook":"deploy","tags":["cni"]}),
            "deploy tags + inventory force_reinstall",
        ),
    ] {
        assert_run_returns_400(client, base, token, target_cid, payload, label).await?;
    }
    Ok(())
}

async fn trigger_cleanup_and_wait(
    client: &reqwest::Client,
    state: &rtkk::daemon::state::DaemonState,
    base: &str,
    token: &str,
    cid: &str,
    tags: serde_json::Value,
) -> Result<(), String> {
    let resp: serde_json::Value = client
        .post(format!("{base}/api/v1/clusters/{cid}/operations/run"))
        .bearer_auth(token)
        .json(&serde_json::json!({"playbook":"cleanup","tags":tags}))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let job_id = resp
        .get("job_id")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing cleanup job_id")?;
    wait_job_succeeded(state, job_id).await
}

#[tokio::test]
async fn cleanup_full_run_converges_sqlite_and_preserves_custom_certs() -> Result<(), String> {
    let dir = TempDaemonDir::new("cleanup-converge")?;
    let opts = test_serve_opts(&dir.path, dir.path.join("admin.token"));
    let (state, token_path, _) = initialize_daemon_state(&opts).map_err(|e| e.to_string())?;
    let token = std::fs::read_to_string(&token_path)
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned();
    let cid = "cls_cleanup_e2e";
    let cid_inv_fr = "cls_inv_fr";
    seed_cleanup_daemon_cluster(&state, cid, false).await?;
    seed_cleanup_daemon_cluster(&state, cid_inv_fr, true).await?;

    let stub_cleanup = "- name: Stub Cleanup\n  hosts: k8s_cluster\n  tasks:\n    - name: Stub Stage 5\n      shell: \"true\"\n      tags: [\"stage5\"]\n";
    let conn =
        rusqlite::Connection::open(state.store().layout().db_path()).map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE builtin_assets SET content = ?1 WHERE asset_path = 'playbooks/cleanup.yaml'",
        rusqlite::params![stub_cleanup],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let app = build_app_router(state.clone());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;

    let pki_text = client
        .get(format!("{base}/api/v1/clusters/{cid}/pki/certificates"))
        .bearer_auth(&token)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    ensure(
        !pki_text.contains("kubernetes/sa")
            && pki_text.contains("custom/registry-ca")
            && pki_text.contains("etcd/ca"),
        &format!("PKI list must hide non-X.509 kubernetes/sa and return X.509 rows: {pki_text}"),
    )?;

    assert_negative_cleanup_and_deploy_guards(&client, &base, &token, cid, cid_inv_fr).await?;

    trigger_cleanup_and_wait(
        &client,
        &state,
        &base,
        &token,
        cid,
        serde_json::json!(["stage5"]),
    )
    .await?;
    let certs_s5 = state
        .store()
        .list_certificates(Some(cid))
        .await
        .map_err(|e| e.to_string())?;
    let cls_s5 = state
        .store()
        .get_cluster(cid)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("missing cluster")?;
    ensure(
        certs_s5.len() == 3 && cls_s5.status == ClusterStatus::Healthy,
        "readonly tags:[stage5] must not mutate certificates or cluster status",
    )?;

    trigger_cleanup_and_wait(&client, &state, &base, &token, cid, serde_json::json!([])).await?;
    let certs_full = state
        .store()
        .list_certificates(Some(cid))
        .await
        .map_err(|e| e.to_string())?;
    let paths_full: Vec<&str> = certs_full.iter().map(|c| c.logical_path.as_str()).collect();
    ensure(
        paths_full == vec!["custom/registry-ca"],
        &format!("expected only custom/registry-ca after full cleanup, got {paths_full:?}"),
    )?;
    let cls_full = state
        .store()
        .get_cluster(cid)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("missing cluster after full cleanup")?;
    ensure(
        cls_full.status == ClusterStatus::Configured
            && cls_full.health_score.is_none()
            && !cls_full.monitor_enabled,
        &format!("cluster state must reset to Configured after full cleanup: {cls_full:?}"),
    )?;

    server.abort();
    Ok(())
}

async fn seed_persisted_jobs_before_restart(
    opts: &ServeOptions,
) -> Result<(String, String, String, String), String> {
    let (state1, token_path, _) = initialize_daemon_state(opts).map_err(|e| e.to_string())?;
    let token = std::fs::read_to_string(&token_path)
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();

    let cluster = state1
        .store()
        .create_cluster(CreateClusterInput {
            id: "cls_jobs_merge".to_string(),
            name: "jobs-merge-cluster".to_string(),
            description: String::new(),
            status: ClusterStatus::Configured,
            configured: true,
            monitor_enabled: false,
            monitor_interval_s: 300,
        })
        .await
        .map_err(|e| e.to_string())?;

    let hist_global = state1
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Global,
                cluster_id: None,
                kind: "artifacts_download".to_string(),
                title: "Historical global artifact pull".to_string(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::GlobalArtifactsExclusive,
                params_json: serde_json::json!({}),
            },
            |_cancel| async move { Ok(()) },
        )
        .await
        .map_err(|_| "failed to spawn hist_global".to_string())?;

    tokio::time::sleep(Duration::from_millis(25)).await;
    let hist_cluster = state1
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cluster.id.clone()),
                kind: "playbook_deploy".to_string(),
                title: "Historical cluster deploy".to_string(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::ClusterExclusive(cluster.id.clone()),
                params_json: serde_json::json!({}),
            },
            |_cancel| async move { Ok(()) },
        )
        .await
        .map_err(|_| "failed to spawn hist_cluster".to_string())?;

    wait_job_succeeded(&state1, &hist_global.id).await?;
    wait_job_succeeded(&state1, &hist_cluster.id).await?;
    Ok((token, cluster.id, hist_global.id, hist_cluster.id))
}

fn extract_job_ids(payload: &serde_json::Value) -> Vec<&str> {
    payload
        .get("items")
        .and_then(serde_json::Value::as_array)
        .map_or_default(|arr| {
            arr.iter()
                .filter_map(|row| row.get("id").and_then(serde_json::Value::as_str))
                .collect()
        })
}

async fn fetch_json_authed(
    client: &reqwest::Client,
    url: &str,
    token: &str,
) -> Result<serde_json::Value, String> {
    client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())
}

#[tokio::test]
async fn list_jobs_and_overview_merge_persisted_history_with_live_jobs_after_restart()
-> Result<(), String> {
    let dir = TempDaemonDir::new("jobs-unified")?;
    let opts = test_serve_opts(&dir.path, dir.path.join("admin.token"));
    let (token, cid, hist_global_id, hist_cluster_id) =
        seed_persisted_jobs_before_restart(&opts).await?;

    let (state2, _, _) = initialize_daemon_state(&opts).map_err(|e| e.to_string())?;
    tokio::time::sleep(Duration::from_millis(25)).await;
    let post_restart = state2
        .jobs()
        .spawn_scoped_job(
            SpawnScopedJobSpec {
                scope: JobScope::Cluster,
                cluster_id: Some(cid),
                kind: "registry_pull".to_string(),
                title: "Post-restart registry pull".to_string(),
                concurrency_class: JobConcurrencyClass::Mutating,
                lock_plan: JobLockPlan::GlobalArtifactsExclusive,
                params_json: serde_json::json!({}),
            },
            |_cancel| async move { Ok(()) },
        )
        .await
        .map_err(|_| "failed to spawn post_restart".to_string())?;
    wait_job_succeeded(&state2, &post_restart.id).await?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, build_app_router(state2)).await;
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;

    let list_json = fetch_json_authed(
        &client,
        &format!("http://{addr}/api/v1/jobs?limit=50"),
        &token,
    )
    .await?;
    let ids = extract_job_ids(&list_json);
    ensure(
        ids == vec![
            post_restart.id.as_str(),
            hist_cluster_id.as_str(),
            hist_global_id.as_str(),
        ],
        &format!(
            "unfiltered /api/v1/jobs must return all 3 unified jobs newest-first, got {ids:?}"
        ),
    )?;

    let page1 = fetch_json_authed(
        &client,
        &format!("http://{addr}/api/v1/jobs?limit=2"),
        &token,
    )
    .await?;
    let next_cursor = page1
        .get("next_cursor")
        .and_then(serde_json::Value::as_str)
        .ok_or("page1 expected non-null next_cursor")?;
    let page2 = fetch_json_authed(
        &client,
        &format!("http://{addr}/api/v1/jobs?limit=2&cursor={next_cursor}"),
        &token,
    )
    .await?;
    let page2_ids = extract_job_ids(&page2);
    ensure(
        page2_ids == vec![hist_global_id.as_str()]
            && page2
                .get("next_cursor")
                .is_some_and(serde_json::Value::is_null),
        &format!("page2 must return remaining oldest job with null next_cursor, got {page2}"),
    )?;

    let overview = fetch_json_authed(
        &client,
        &format!("http://{addr}/api/v1/system/overview"),
        &token,
    )
    .await?;
    let recent_count = overview
        .get("recent_jobs")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    ensure(
        recent_count == 3,
        &format!(
            "system overview recent_jobs must include persisted + live jobs (3), got {recent_count}"
        ),
    )?;

    server.abort();
    Ok(())
}
