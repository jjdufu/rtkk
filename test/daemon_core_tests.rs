//! Integration tests for Step 02 Daemon core: token/session auth, single-flight mutating
//! [`JobManager`] mutex (`409 CONFLICT_ACTIVE_JOB`), and gapless JSONL + live SSE event replay.

use axum::response::IntoResponse as _;
use rtkk::daemon::jobs::{JobConcurrencyClass, JobLockPlan, JobStatus, SpawnScopedJobSpec};
use rtkk::daemon::{ServeOptions, build_app_router, initialize_daemon_state};
use rtkk::db::models::{ClusterStatus, CreateClusterInput, JobScope};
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
