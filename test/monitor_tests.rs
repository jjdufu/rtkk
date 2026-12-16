//! Integration and adversarial tests for the 12-probe monitor engine, timeout containment,
//! scoring/harden-tag aggregation, and `ClusterLock` write-lock avoidance (Stage 3.3).

use axum::response::IntoResponse as _;
use rtkk::connector::TargetConfig;
use rtkk::daemon::jobs::JobManager;
use rtkk::db::models::{
    ClusterStatus, CreateClusterInput, CreateRevisionInput, InspectionStatus, InspectionTrigger,
    RevisionSource,
};
use rtkk::db::{BoxFuture, DataDirLayout, SqliteStore};
use rtkk::monitor::MonitorEngine;
use rtkk::monitor::probes::{ProbeCommandOutput, ProbeRunner};
use rtkk::monitor::scheduler::MonitorScheduler;
use rtkk::monitor::scoring::InspectionSummary;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let rand_id: u64 = rand::random();
        let path = std::env::temp_dir().join(format!("rtkk-monitor-{tag}-{nanos}-{rand_id:016x}"));
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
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

#[derive(Clone, Copy)]
enum MockScenario {
    Healthy,
    Drifted,
    BlackholeHost,
}

struct MockProbeRunner {
    scenario: MockScenario,
}

impl ProbeRunner for MockProbeRunner {
    fn run_shell<'a>(
        &'a self,
        host: &'a str,
        _target: &'a TargetConfig,
        script: &'a str,
    ) -> BoxFuture<'a, Result<ProbeCommandOutput, String>> {
        let scenario = self.scenario;
        Box::pin(async move {
            if matches!(scenario, MockScenario::BlackholeHost) && host == "wk-1" {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            if script.contains("NTP_SYNC=") {
                return Ok(mock_host_snapshot_output(scenario, host));
            }
            if script.contains("get nodes -o json") {
                let nodes_json = json!({
                    "items": [
                        {"metadata": {"name": "cp-1"}, "status": {"conditions": [{"type": "Ready", "status": "True"}]}},
                        {"metadata": {"name": "wk-1"}, "status": {"conditions": [{"type": "Ready", "status": "True"}]}}
                    ]
                })
                .to_string();
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: nodes_json,
                    stderr: String::new(),
                });
            }
            if script.contains("endpoint health") {
                let out = match scenario {
                    MockScenario::Drifted => "HEALTH=ok\nTIMER=inactive\nSTATUS=[]\n",
                    MockScenario::Healthy | MockScenario::BlackholeHost => {
                        "HEALTH=ok\nTIMER=active\nSTATUS=[]\n"
                    }
                };
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: out.to_owned(),
                    stderr: String::new(),
                });
            }
            if script.contains("get ds kube-proxy") {
                let out = match scenario {
                    MockScenario::Drifted => "daemonset.apps/kube-proxy\n",
                    MockScenario::Healthy | MockScenario::BlackholeHost => "",
                };
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: out.to_owned(),
                    stderr: String::new(),
                });
            }
            if script.contains("NDNS_HOSTNET=") {
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: "PDB=poddisruptionbudget.policy/coredns\nNDNS_HOSTNET=false\n"
                        .to_owned(),
                    stderr: String::new(),
                });
            }
            if script.contains("openebs-maya-operator") {
                let out = match scenario {
                    MockScenario::Drifted => "SC=\n{\"rules\":[{\"resources\":[\"secrets\"]}]}\n",
                    MockScenario::Healthy | MockScenario::BlackholeHost => {
                        "SC=storageclass.storage.k8s.io/local-retain\n{\"rules\":[]}\n"
                    }
                };
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: out.to_owned(),
                    stderr: String::new(),
                });
            }
            Ok(ProbeCommandOutput {
                exit_code: 0,
                stdout: "True\n".to_owned(),
                stderr: String::new(),
            })
        })
    }
}

fn mock_host_snapshot_output(scenario: MockScenario, host: &str) -> ProbeCommandOutput {
    let vip = if host == "cp-1" { "VIP=held" } else { "VIP=no" };
    let stdout = match scenario {
        MockScenario::Drifted => format!(
            "NTP_SYNC=no\nNTP_OFF=900ms\nSYSCTL=20,0,128,128,65536,65530,0\nRPF_STRICT=ens18\nIPV6_DISABLED=0,0,0\nSYSCTL_CONFLICT=99-tuning.conf,sysctl.conf\nBG_CONFLICT=clamav-freshclam.service\nSD_NOFILE=1024\nDNS_NS=10.0.0.99,\nDNS_REACH=fail:10.0.0.99\nKUBELET=missing\nKUBE_SVC=present\n{vip}\nVIP_LEASE=15\n"
        ),
        MockScenario::Healthy | MockScenario::BlackholeHost => format!(
            "NTP_SYNC=yes\nNTP_OFF=5ms\nSYSCTL=0,268435456,32768,32768,524288,262144,1\nRPF_STRICT=\nIPV6_DISABLED=1,1,1\nSYSCTL_CONFLICT=\nBG_CONFLICT=\nSD_NOFILE=655350\nDNS_NS=10.0.0.1,\nDNS_REACH=ok\nKUBELET=present\nKUBE_SVC=clean\n{vip}\nVIP_LEASE=15\n"
        ),
    };
    ProbeCommandOutput {
        exit_code: 0,
        stdout,
        stderr: String::new(),
    }
}

async fn setup_monitored_cluster(
    dir: &Path,
    cid: &str,
    monitor_enabled: bool,
) -> Result<(Arc<SqliteStore>, Arc<JobManager>), String> {
    let layout = DataDirLayout::new(dir.join("data"));
    let store = Arc::new(SqliteStore::open(layout).map_err(|e| e.to_string())?);
    let jobs = JobManager::with_store(Arc::clone(&store));

    store
        .create_cluster(CreateClusterInput {
            id: cid.to_owned(),
            name: format!("cluster-{cid}"),
            description: "monitor test".to_owned(),
            status: ClusterStatus::Configured,
            configured: true,
            monitor_enabled,
            monitor_interval_s: 300,
        })
        .await
        .map_err(|e| e.to_string())?;

    store
        .create_revision(CreateRevisionInput {
            cluster_id: cid.to_owned(),
            vars_json: json!({
                "ansible_user": "debian",
                "control_plane_endpoint": "10.0.0.10:6443",
                "dns_servers": ["10.0.0.1"],
                "cilium_kube_proxy_replacement": true,
                "addons": {"metrics_server": true},
                "registry": {"url": ""}
            }),
            hosts_json: json!({"cp-1": "10.0.0.11", "wk-1": "10.0.0.21"}),
            roles_json: json!({
                "kube_control_plane": ["cp-1"],
                "etcd": ["cp-1"],
                "kube_node": ["wk-1"]
            }),
            role_vars_json: json!({}),
            change_note: "init".to_owned(),
            source: RevisionSource::ApiPut,
            configured: true,
            status: Some(ClusterStatus::Configured),
        })
        .await
        .map_err(|e| e.to_string())?;

    Ok((store, jobs))
}

#[tokio::test]
async fn twelve_probes_score_drift_and_deduplicate_harden_tags() -> Result<(), String> {
    let dir = TempDir::new("drift")?;
    let (store, jobs) = setup_monitored_cluster(dir.path(), "cls_m", false).await?;

    let healthy_engine = MonitorEngine::with_runner(
        Arc::clone(&store),
        Arc::clone(&jobs),
        Arc::new(MockProbeRunner {
            scenario: MockScenario::Healthy,
        }),
    );
    let report_ok = healthy_engine
        .inspect_cluster("cls_m", InspectionTrigger::Manual)
        .await
        .map_err(|_| "healthy inspect failed".to_owned())?;
    let findings_arr = report_ok
        .findings_json
        .as_array()
        .ok_or("findings_json must be array")?;
    if findings_arr.len() != 13 {
        return Err(format!("expected 13 findings, got {}", findings_arr.len()));
    }
    // Only ARTIFACTS_AND_REGISTRY warns because downloads/ is empty in test sandbox
    if report_ok.score < 90 || report_ok.status != InspectionStatus::Warn {
        return Err(format!(
            "unexpected healthy baseline report: score={} status={:?}",
            report_ok.score, report_ok.status
        ));
    }

    let drifted_engine = MonitorEngine::with_runner(
        Arc::clone(&store),
        Arc::clone(&jobs),
        Arc::new(MockProbeRunner {
            scenario: MockScenario::Drifted,
        }),
    );
    let report_drift = drifted_engine
        .inspect_cluster("cls_m", InspectionTrigger::Manual)
        .await
        .map_err(|_| "drifted inspect failed".to_owned())?;
    if report_drift.status != InspectionStatus::Critical || report_drift.score >= 70 {
        return Err(format!(
            "expected critical score < 70 on drifted cluster, got score={} status={:?}",
            report_drift.score, report_drift.status
        ));
    }
    let summary: InspectionSummary = serde_json::from_value(report_drift.summary_json)
        .map_err(|e| format!("parse summary: {e}"))?;
    for expected_tag in [
        "baseline", "cni", "dns", "etcd", "kubelet", "ntp", "openebs",
    ] {
        if !summary
            .recommended_harden_tags
            .iter()
            .any(|t| t == expected_tag)
        {
            return Err(format!(
                "missing expected harden tag '{expected_tag}' in {:?}",
                summary.recommended_harden_tags
            ));
        }
    }
    Ok(())
}

#[tokio::test]
async fn scheduler_avoids_write_lock_and_manual_inspect_returns_409() -> Result<(), String> {
    let dir = TempDir::new("lock-avoid")?;
    let (store, jobs) = setup_monitored_cluster(dir.path(), "cls_lock", true).await?;
    let engine = MonitorEngine::with_runner(
        Arc::clone(&store),
        Arc::clone(&jobs),
        Arc::new(MockProbeRunner {
            scenario: MockScenario::Healthy,
        }),
    );
    let scheduler = MonitorScheduler::new(Arc::clone(&engine));

    let write_guard = jobs
        .try_acquire_cluster_lock("cls_lock", "job-active-harden")
        .map_err(|_| "failed to hold cluster lock".to_owned())?;

    // Scheduled tick must silently skip busy cluster (0 runs)
    let skipped_runs = scheduler.run_single_tick().await;
    if skipped_runs != 0 {
        return Err(format!(
            "expected scheduler to skip write-locked cluster, got {skipped_runs} runs"
        ));
    }

    // Manual inspect must immediately return 409 CONFLICT_ACTIVE_JOB
    let Err(conflict_err) = engine
        .inspect_cluster("cls_lock", InspectionTrigger::Manual)
        .await
    else {
        return Err("expected manual inspect during ClusterLock to return 409".to_owned());
    };
    if conflict_err.into_response().status() != axum::http::StatusCode::CONFLICT {
        return Err("expected HTTP 409 CONFLICT on busy manual inspect".to_owned());
    }

    // Once lock is released, scheduled tick executes cleanly
    drop(write_guard);
    let ran = scheduler.run_single_tick().await;
    if ran != 1 {
        return Err(format!(
            "expected scheduler to inspect 1 cluster after lock release, got {ran}"
        ));
    }
    Ok(())
}

#[tokio::test]
async fn blackhole_node_converges_within_10s_probe_timeout() -> Result<(), String> {
    let dir = TempDir::new("timeout")?;
    let (store, jobs) = setup_monitored_cluster(dir.path(), "cls_to", false).await?;
    let engine = MonitorEngine::with_runner(
        Arc::clone(&store),
        Arc::clone(&jobs),
        Arc::new(MockProbeRunner {
            scenario: MockScenario::BlackholeHost,
        }),
    );

    let started = Instant::now();
    let report = engine
        .inspect_cluster("cls_to", InspectionTrigger::Manual)
        .await
        .map_err(|_| "timeout inspection should still produce report".to_owned())?;
    let elapsed = started.elapsed();
    if elapsed >= Duration::from_secs(16) {
        return Err(format!(
            "blackhole host dragged inspection to {elapsed:?}, expected ~10s convergence"
        ));
    }
    let summary: InspectionSummary =
        serde_json::from_value(report.summary_json).map_err(|e| e.to_string())?;
    if !summary.unreachable_hosts.iter().any(|h| h == "wk-1") {
        return Err(format!(
            "expected wk-1 marked unreachable, got {:?}",
            summary.unreachable_hosts
        ));
    }
    Ok(())
}

struct SingleFieldDriftRunner {
    rpf_strict: &'static str,
    ipv6_disabled: &'static str,
    sysctl_conflict: &'static str,
    bg_conflict: &'static str,
    sd_nofile: &'static str,
}

impl ProbeRunner for SingleFieldDriftRunner {
    fn run_shell<'a>(
        &'a self,
        host: &'a str,
        _target: &'a TargetConfig,
        script: &'a str,
    ) -> BoxFuture<'a, Result<ProbeCommandOutput, String>> {
        let rpf = self.rpf_strict;
        let ipv6 = self.ipv6_disabled;
        let sc = self.sysctl_conflict;
        let bg = self.bg_conflict;
        let nofile = self.sd_nofile;
        Box::pin(async move {
            if script.contains("NTP_SYNC=") {
                let vip = if host == "cp-1" { "VIP=held" } else { "VIP=no" };
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: format!(
                        "NTP_SYNC=yes\nNTP_OFF=5ms\nSYSCTL=0,268435456,32768,32768,524288,262144,1\nRPF_STRICT={rpf}\nIPV6_DISABLED={ipv6}\nSYSCTL_CONFLICT={sc}\nBG_CONFLICT={bg}\nSD_NOFILE={nofile}\nDNS_NS=10.0.0.1,\nDNS_REACH=ok\nKUBELET=present\nKUBE_SVC=clean\n{vip}\nVIP_LEASE=15\n"
                    ),
                    stderr: String::new(),
                });
            }
            if script.contains("get nodes -o json") {
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: json!({
                        "items": [
                            {"metadata": {"name": "cp-1"}, "status": {"conditions": [{"type": "Ready", "status": "True"}]}},
                            {"metadata": {"name": "wk-1"}, "status": {"conditions": [{"type": "Ready", "status": "True"}]}}
                        ]
                    })
                    .to_string(),
                    stderr: String::new(),
                });
            }
            if script.contains("endpoint health") {
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: "HEALTH=ok\nTIMER=active\nSTATUS=[]\n".to_owned(),
                    stderr: String::new(),
                });
            }
            if script.contains("get ds kube-proxy") {
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                });
            }
            if script.contains("NDNS_HOSTNET=") {
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: "PDB=poddisruptionbudget.policy/coredns\nNDNS_HOSTNET=false\n"
                        .to_owned(),
                    stderr: String::new(),
                });
            }
            if script.contains("openebs-maya-operator") {
                return Ok(ProbeCommandOutput {
                    exit_code: 0,
                    stdout: "SC=storageclass.storage.k8s.io/local-retain\n{\"rules\":[]}\n"
                        .to_owned(),
                    stderr: String::new(),
                });
            }
            Ok(ProbeCommandOutput {
                exit_code: 0,
                stdout: "True\n".to_owned(),
                stderr: String::new(),
            })
        })
    }
}

#[tokio::test]
async fn baseline_probe_flags_rpf_sysctl_conf_ipv6_and_clamav_drifts() -> Result<(), String> {
    let cases = [
        (
            "rpf_strict",
            SingleFieldDriftRunner {
                rpf_strict: "ens18",
                ipv6_disabled: "1,1,1",
                sysctl_conflict: "",
                bg_conflict: "",
                sd_nofile: "655350",
            },
            "rp_filter=1(ens18)",
        ),
        (
            "sysctl_conf",
            SingleFieldDriftRunner {
                rpf_strict: "",
                ipv6_disabled: "1,1,1",
                sysctl_conflict: "sysctl.conf",
                bg_conflict: "",
                sd_nofile: "655350",
            },
            "sysctl_conflict(sysctl.conf)",
        ),
        (
            "ipv6_drift",
            SingleFieldDriftRunner {
                rpf_strict: "",
                ipv6_disabled: "0,0,0",
                sysctl_conflict: "",
                bg_conflict: "",
                sd_nofile: "655350",
            },
            "disable_ipv6=0,0,0",
        ),
        (
            "clamav_active",
            SingleFieldDriftRunner {
                rpf_strict: "",
                ipv6_disabled: "1,1,1",
                sysctl_conflict: "",
                bg_conflict: "clamav-freshclam.service",
                sd_nofile: "655350",
            },
            "bg_conflict(clamav-freshclam.service)",
        ),
    ];

    for (tag, runner, expected_detail) in cases {
        let dir = TempDir::new(tag)?;
        let (store, jobs) = setup_monitored_cluster(dir.path(), "cls_drift", false).await?;
        let engine = MonitorEngine::with_runner(store, jobs, Arc::new(runner));
        let report = engine
            .inspect_cluster("cls_drift", InspectionTrigger::Manual)
            .await
            .map_err(|_| format!("inspect failed for {tag}"))?;
        let finding = report
            .findings_json
            .as_array()
            .and_then(|arr| {
                arr.iter()
                    .find(|f| f.get("code").and_then(|v| v.as_str()) == Some("KERNEL_SYSCTL_DRIFT"))
            })
            .ok_or_else(|| format!("{tag}: missing KERNEL_SYSCTL_DRIFT finding"))?;
        let severity = finding
            .get("severity")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let detail = finding.get("detail").and_then(|v| v.as_str()).unwrap_or("");
        let fix_target: Vec<&str> = finding
            .get("fix_target")
            .and_then(|v| v.as_array())
            .map_or_default(|a| a.iter().filter_map(|v| v.as_str()).collect());
        if severity != "warn" || !detail.contains(expected_detail) || fix_target != vec!["baseline"]
        {
            return Err(format!(
                "{tag}: unexpected KERNEL_SYSCTL_DRIFT finding: severity={severity}, fix_target={fix_target:?}, detail={detail}"
            ));
        }
    }
    Ok(())
}
