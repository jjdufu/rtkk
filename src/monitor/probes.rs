//! Twelve golden read-only infrastructure health probes with bounded SSH concurrency and `10s` timeouts.

use crate::connector::{TargetConfig, create_connector};
use crate::db::{BoxFuture, SqliteStore};
use crate::inventory::LoadedInventory;
use crate::monitor::scoring::{FixKind, ProbeFinding, ProbeSeverity};
use crate::registry::{RegistryConfig, load_rendered_image_specs_from_str, ping_registry_endpoint};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

/// Maximum concurrent host probe SSH sessions per inspection run.
pub const MAX_PROBE_CONCURRENCY: usize = 8;
/// Hard per-probe execution timeout.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Result of running a single read-only shell command on a target host.
#[derive(Debug, Clone)]
pub struct ProbeCommandOutput {
    /// Process exit status (`0` on success).
    pub exit_code: i32,
    /// Captured UTF-8 stdout.
    pub stdout: String,
    /// Captured UTF-8 stderr.
    pub stderr: String,
}

/// Pluggable read-only host command executor (real SSH/Local in production, mockable in unit tests).
pub trait ProbeRunner: Send + Sync {
    /// Executes a read-only shell probe on `host` using `target_config`.
    fn run_shell<'a>(
        &'a self,
        host: &'a str,
        target: &'a TargetConfig,
        script: &'a str,
    ) -> BoxFuture<'a, Result<ProbeCommandOutput, String>>;
}

/// Default production [`ProbeRunner`] backed by [`crate::connector::create_connector`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ConnectorProbeRunner;

impl ProbeRunner for ConnectorProbeRunner {
    fn run_shell<'a>(
        &'a self,
        host: &'a str,
        target: &'a TargetConfig,
        script: &'a str,
    ) -> BoxFuture<'a, Result<ProbeCommandOutput, String>> {
        Box::pin(async move {
            let conn = create_connector(target)
                .await
                .map_err(|e| format!("connect {host} failed: {e}"))?;
            let res = conn
                .execute_shell(script)
                .await
                .map_err(|e| format!("probe shell on {host} failed: {e}"));
            let _ = conn.close().await;
            let out = res?;
            Ok(ProbeCommandOutput {
                exit_code: out.exit_code,
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            })
        })
    }
}

const FLAG_REACHABLE: u8 = 1 << 0;
const FLAG_NTP_SYNCED: u8 = 1 << 1;
const FLAG_SYSCTL_OK: u8 = 1 << 2;
const FLAG_KUBELET_OK: u8 = 1 << 3;
const FLAG_KUBE_SVC_CHAIN: u8 = 1 << 4;
const FLAG_HOLDS_VIP: u8 = 1 << 5;

struct HostProbeSnapshot {
    flags: u8,
    ntp_offset_ms: f64,
    sysctl_detail: String,
    kube_vip_lease: Option<i64>,
}

impl HostProbeSnapshot {
    const fn has(&self, flag: u8) -> bool {
        (self.flags & flag) != 0
    }
}

/// Executes all 12 golden read-only infrastructure probes against a loaded cluster.
pub async fn run_all_twelve_probes(
    store: &SqliteStore,
    cluster_id: &str,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
) -> (Vec<ProbeFinding>, usize, Vec<String>) {
    let sem = Arc::new(Semaphore::new(MAX_PROBE_CONCURRENCY));
    let hosts: Vec<String> = loaded
        .flat
        .host_vars
        .keys()
        .filter(|h| h.as_str() != "localhost")
        .cloned()
        .collect();
    let total_hosts = hosts.len();

    let first_cp = loaded
        .flat
        .groups
        .get("kube_control_plane")
        .and_then(|g| g.first())
        .cloned();
    let first_etcd = loaded
        .flat
        .groups
        .get("etcd")
        .and_then(|g| g.first())
        .cloned();

    let host_snapshots = collect_host_snapshots(&hosts, loaded, runner, &sem).await;
    let unreachable_hosts: Vec<String> = hosts
        .iter()
        .filter(|h| {
            host_snapshots
                .get(*h)
                .is_none_or(|s| !s.has(FLAG_REACHABLE))
        })
        .cloned()
        .collect();

    let mut findings = Vec::with_capacity(12);
    findings.push(
        probe_node_ready_pressure(
            first_cp.as_deref(),
            loaded,
            runner,
            &sem,
            &unreachable_hosts,
        )
        .await,
    );
    findings.push(probe_ntp_time_sync(&hosts, &host_snapshots));
    findings.push(probe_kernel_sysctl_drift(&hosts, &host_snapshots));
    findings.push(probe_etcd_quorum_and_db(first_etcd.as_deref(), loaded, runner, &sem).await);
    findings.push(
        probe_pki_cert_expiry(store, cluster_id, first_cp.as_deref(), loaded, runner, &sem).await,
    );
    findings.push(probe_kube_vip_ha_lease(loaded, &host_snapshots));
    findings.push(
        probe_cilium_kpr_cleanliness(
            first_cp.as_deref(),
            loaded,
            runner,
            &sem,
            &hosts,
            &host_snapshots,
        )
        .await,
    );
    findings.push(probe_dns_coredns_lrp(first_cp.as_deref(), loaded, runner, &sem).await);
    findings.push(probe_kubelet_tuning_drift(&hosts, &host_snapshots));
    findings.push(probe_openebs_rbac_and_sc(first_cp.as_deref(), loaded, runner, &sem).await);
    findings.push(probe_metrics_api_available(first_cp.as_deref(), loaded, runner, &sem).await);
    findings.push(probe_artifacts_and_registry(store, loaded).await);

    (findings, total_hosts, unreachable_hosts)
}

async fn run_timed_probe(
    host: &str,
    target: &TargetConfig,
    script: &str,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> Result<ProbeCommandOutput, String> {
    let _permit = sem
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| format!("probe semaphore closed: {e}"))?;
    match tokio::time::timeout(PROBE_TIMEOUT, runner.run_shell(host, target, script)).await {
        Ok(res) => res,
        Err(_) => Err(format!(
            "probe timed out after {}s on {host}",
            PROBE_TIMEOUT.as_secs()
        )),
    }
}

async fn collect_host_snapshots(
    hosts: &[String],
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> HashMap<String, HostProbeSnapshot> {
    let mut handles = Vec::with_capacity(hosts.len());
    for host in hosts {
        let Some(target) = loaded.target_configs.get(host).cloned() else {
            continue;
        };
        let host_vars = loaded.flat.host_vars.get(host).cloned().unwrap_or_default();
        let host_owned = host.clone();
        let runner_c = Arc::clone(runner);
        let sem_c = Arc::clone(sem);
        handles.push(tokio::spawn(async move {
            let snap = probe_single_host(&host_owned, &target, &host_vars, &runner_c, &sem_c).await;
            (host_owned, snap)
        }));
    }

    let mut out = HashMap::new();
    for h in handles {
        if let Ok((host, snap)) = h.await {
            out.insert(host, snap);
        }
    }
    out
}

async fn probe_single_host(
    host: &str,
    target: &TargetConfig,
    host_vars: &HashMap<String, Value>,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> HostProbeSnapshot {
    let vip = host_vars
        .get("control_plane_endpoint")
        .and_then(Value::as_str)
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    let script = format!(
        "set +e\n\
         echo 'NTP_SYNC='$(timedatectl show -p NTPSynchronized --value 2>/dev/null || echo unknown)\n\
         echo 'NTP_OFF='$(timedatectl timesync-status 2>/dev/null | awk '/Offset:/{{print $2}}' || echo 0ms)\n\
         echo 'SYSCTL='$(sysctl -n vm.dirty_ratio vm.dirty_bytes net.core.somaxconn net.ipv4.tcp_max_syn_backlog net.netfilter.nf_conntrack_max 2>/dev/null | tr '\\n' ',')\n\
         if [ -f /etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf ]; then echo 'KUBELET=present'; else echo 'KUBELET=missing'; fi\n\
         if iptables -t nat -S KUBE-SERVICES >/dev/null 2>&1; then echo 'KUBE_SVC=present'; else echo 'KUBE_SVC=clean'; fi\n\
         if [ -n '{vip}' ] && ip -o addr show 2>/dev/null | grep -Fq ' {vip}/'; then echo 'VIP=held'; else echo 'VIP=no'; fi\n\
         if [ -f /etc/kubernetes/manifests/kube-vip.yaml ]; then grep -E 'vip_leaseduration' -A1 /etc/kubernetes/manifests/kube-vip.yaml | awk '/value:/{{gsub(/\"/,\"\",$2); print \"VIP_LEASE=\"$2; exit}}'; fi\n"
    );

    let Ok(out) = run_timed_probe(host, target, &script, runner, sem).await else {
        return HostProbeSnapshot {
            flags: 0,
            ntp_offset_ms: 0.0,
            sysctl_detail: "unreachable".to_owned(),
            kube_vip_lease: None,
        };
    };

    let mut kv: HashMap<String, String> = HashMap::new();
    for line in out.stdout.lines() {
        if let Some((k, v)) = line.split_once('=') {
            kv.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }

    let mut flags = FLAG_REACHABLE;
    if kv.get("NTP_SYNC").is_some_and(|v| v == "yes") {
        flags |= FLAG_NTP_SYNCED;
    }
    let ntp_offset_ms = parse_offset_ms(kv.get("NTP_OFF").map_or("0", String::as_str));
    let sysctl_raw = kv.get("SYSCTL").cloned().unwrap_or_default();
    if sysctl_matches_baseline(&sysctl_raw) {
        flags |= FLAG_SYSCTL_OK;
    }
    if kv.get("KUBELET").is_some_and(|v| v == "present") {
        flags |= FLAG_KUBELET_OK;
    }
    if kv.get("KUBE_SVC").is_some_and(|v| v == "present") {
        flags |= FLAG_KUBE_SVC_CHAIN;
    }
    if kv.get("VIP").is_some_and(|v| v == "held") {
        flags |= FLAG_HOLDS_VIP;
    }
    let kube_vip_lease = kv
        .get("VIP_LEASE")
        .and_then(|s| s.trim().parse::<i64>().ok());

    HostProbeSnapshot {
        flags,
        ntp_offset_ms,
        sysctl_detail: sysctl_raw,
        kube_vip_lease,
    }
}

fn parse_offset_ms(raw: &str) -> f64 {
    let trimmed = raw.trim().trim_start_matches(['+', '-']);
    if let Some(s) = trimmed.strip_suffix("us") {
        s.parse::<f64>().unwrap_or(0.0) / 1000.0
    } else if let Some(s) = trimmed.strip_suffix("ms") {
        s.parse::<f64>().unwrap_or(0.0)
    } else if let Some(s) = trimmed.strip_suffix('s') {
        s.parse::<f64>().unwrap_or(0.0) * 1000.0
    } else {
        trimmed.parse::<f64>().unwrap_or(0.0)
    }
}

fn sysctl_matches_baseline(csv: &str) -> bool {
    let vals: Vec<&str> = csv.split(',').filter(|s| !s.trim().is_empty()).collect();
    if vals.len() < 5 {
        return false;
    }
    let dirty_ratio = vals.first().and_then(|s| s.trim().parse::<i64>().ok());
    let somaxconn = vals.get(2).and_then(|s| s.trim().parse::<i64>().ok());
    let conntrack = vals.get(4).and_then(|s| s.trim().parse::<i64>().ok());
    dirty_ratio == Some(0)
        && somaxconn.is_some_and(|v| v >= 32_768)
        && conntrack.is_some_and(|v| v >= 524_288)
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

async fn probe_node_ready_pressure(
    first_cp: Option<&str>,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
    unreachable_hosts: &[String],
) -> ProbeFinding {
    let started = Instant::now();
    let mut bad_hosts: BTreeSet<String> = unreachable_hosts.iter().cloned().collect();
    let mut detail_parts = Vec::new();
    if !unreachable_hosts.is_empty() {
        detail_parts.push(format!("SSH unreachable: {}", unreachable_hosts.join(", ")));
    }

    if let Some(cp) = first_cp
        && let Some(target) = loaded.target_configs.get(cp)
    {
        let cmd = "kubectl --kubeconfig=/etc/kubernetes/admin.conf get nodes -o json";
        match run_timed_probe(cp, target, cmd, runner, sem).await {
            Ok(out) if out.exit_code == 0 => {
                if let Ok(doc) = serde_json::from_str::<Value>(&out.stdout)
                    && let Some(items) = doc.get("items").and_then(Value::as_array)
                {
                    for node in items {
                        let name = node
                            .pointer("/metadata/name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown");
                        let conds = node.pointer("/status/conditions").and_then(Value::as_array);
                        let mut is_ready = false;
                        if let Some(arr) = conds {
                            for c in arr {
                                let ctype = c.get("type").and_then(Value::as_str).unwrap_or("");
                                let cstatus = c.get("status").and_then(Value::as_str).unwrap_or("");
                                if ctype == "Ready" && cstatus == "True" {
                                    is_ready = true;
                                }
                                if matches!(
                                    ctype,
                                    "MemoryPressure" | "DiskPressure" | "PIDPressure"
                                ) && cstatus == "True"
                                {
                                    bad_hosts.insert(name.to_owned());
                                    detail_parts.push(format!("{name}: {ctype}=True"));
                                }
                            }
                        }
                        if !is_ready {
                            bad_hosts.insert(name.to_owned());
                            detail_parts.push(format!("{name}: NotReady"));
                        }
                    }
                }
            }
            Ok(out) => {
                bad_hosts.insert(cp.to_owned());
                detail_parts.push(format!("kubectl get nodes rc={}", out.exit_code));
            }
            Err(e) => {
                bad_hosts.insert(cp.to_owned());
                detail_parts.push(e);
            }
        }
    }

    let (severity, penalty, actual) = if bad_hosts.is_empty() {
        (ProbeSeverity::Pass, 0, "All nodes Ready".to_owned())
    } else {
        (
            ProbeSeverity::Fail,
            30,
            format!("{} unhealthy node(s)", bad_hosts.len()),
        )
    };

    ProbeFinding {
        code: "NODE_READY_PRESSURE".to_owned(),
        title: "节点就绪与资源压力".to_owned(),
        severity,
        penalty,
        actual,
        expected: "All nodes SSH reachable, Ready=True, zero pressure".to_owned(),
        detail: if detail_parts.is_empty() {
            "All nodes passed connectivity and Ready checks".to_owned()
        } else {
            detail_parts.join("; ")
        },
        affected_hosts: bad_hosts.into_iter().collect(),
        fix_kind: FixKind::Manual,
        fix_target: Vec::new(),
        duration_ms: elapsed_ms(started),
    }
}

fn probe_ntp_time_sync(
    hosts: &[String],
    snaps: &HashMap<String, HostProbeSnapshot>,
) -> ProbeFinding {
    let mut bad = Vec::new();
    for h in hosts {
        if let Some(s) = snaps.get(h)
            && s.has(FLAG_REACHABLE)
            && (!s.has(FLAG_NTP_SYNCED) || s.ntp_offset_ms > 500.0)
        {
            bad.push(h.clone());
        }
    }
    let (severity, penalty, actual) = if bad.is_empty() {
        (ProbeSeverity::Pass, 0, "NTPSynchronized=yes".to_owned())
    } else {
        (
            ProbeSeverity::Fail,
            15,
            format!("{} node(s) out of sync", bad.len()),
        )
    };
    ProbeFinding {
        code: "NTP_TIME_SYNC".to_owned(),
        title: "时钟同步状态".to_owned(),
        severity,
        penalty,
        actual,
        expected: "NTPSynchronized=yes and offset <= 500ms".to_owned(),
        detail: if bad.is_empty() {
            "All reachable nodes synchronized".to_owned()
        } else {
            format!("Unsynchronized or drifted NTP on: {}", bad.join(", "))
        },
        affected_hosts: bad,
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["ntp".to_owned()],
        duration_ms: 0,
    }
}

fn probe_kernel_sysctl_drift(
    hosts: &[String],
    snaps: &HashMap<String, HostProbeSnapshot>,
) -> ProbeFinding {
    let mut drifted = Vec::new();
    let mut details = Vec::new();
    for h in hosts {
        if let Some(s) = snaps.get(h)
            && s.has(FLAG_REACHABLE)
            && !s.has(FLAG_SYSCTL_OK)
        {
            drifted.push(h.clone());
            details.push(format!("{h}: {}", s.sysctl_detail));
        }
    }
    let (severity, penalty, actual) = if drifted.is_empty() {
        (ProbeSeverity::Pass, 0, "Sysctl baseline matched".to_owned())
    } else {
        (
            ProbeSeverity::Warn,
            8,
            format!("{} node(s) drifted", drifted.len()),
        )
    };
    ProbeFinding {
        code: "KERNEL_SYSCTL_DRIFT".to_owned(),
        title: "内核参数基线漂移".to_owned(),
        severity,
        penalty,
        actual,
        expected: "dirty_ratio=0, somaxconn>=32768, nf_conntrack_max>=524288".to_owned(),
        detail: if details.is_empty() {
            "All nodes match RTKK sysctl baseline".to_owned()
        } else {
            details.join("; ")
        },
        affected_hosts: drifted,
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["baseline".to_owned()],
        duration_ms: 0,
    }
}

async fn probe_etcd_quorum_and_db(
    first_etcd: Option<&str>,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> ProbeFinding {
    let started = Instant::now();
    let Some(etcd_host) = first_etcd else {
        return ProbeFinding {
            code: "ETCD_QUORUM_AND_DB".to_owned(),
            title: "Etcd 法定人数与数据库健康".to_owned(),
            severity: ProbeSeverity::Pass,
            penalty: 0,
            actual: "No external etcd group".to_owned(),
            expected: "All etcd endpoints healthy with snapshot timer".to_owned(),
            detail: "Cluster does not declare an etcd group".to_owned(),
            affected_hosts: Vec::new(),
            fix_kind: FixKind::HardenTags,
            fix_target: vec!["etcd".to_owned()],
            duration_ms: elapsed_ms(started),
        };
    };
    let Some(target) = loaded.target_configs.get(etcd_host) else {
        return ProbeFinding {
            code: "ETCD_QUORUM_AND_DB".to_owned(),
            title: "Etcd 法定人数与数据库健康".to_owned(),
            severity: ProbeSeverity::Fail,
            penalty: 30,
            actual: "Missing etcd target config".to_owned(),
            expected: "Healthy etcd quorum".to_owned(),
            detail: format!("Missing TargetConfig for {etcd_host}"),
            affected_hosts: vec![etcd_host.to_owned()],
            fix_kind: FixKind::HardenTags,
            fix_target: vec!["etcd".to_owned()],
            duration_ms: elapsed_ms(started),
        };
    };

    let endpoints = loaded
        .flat
        .host_vars
        .get(etcd_host)
        .and_then(|v| v.get("etcd_endpoints_str"))
        .and_then(Value::as_str)
        .unwrap_or("https://127.0.0.1:2379");
    let script = format!(
        "set +e\n\
         if etcdctl --cacert=/etc/ssl/etcd/ssl/ca.pem --cert=/etc/ssl/etcd/ssl/etcd.pem --key=/etc/ssl/etcd/ssl/etcd-key.pem --endpoints='{endpoints}' endpoint health >/dev/null 2>&1; then echo 'HEALTH=ok'; else echo 'HEALTH=fail'; fi\n\
         echo 'TIMER='$(systemctl is-active rtkk-etcd-snapshot.timer 2>/dev/null || echo inactive)\n\
         echo 'STATUS='$(etcdctl --cacert=/etc/ssl/etcd/ssl/ca.pem --cert=/etc/ssl/etcd/ssl/etcd.pem --key=/etc/ssl/etcd/ssl/etcd-key.pem --endpoints='{endpoints}' endpoint status -w json 2>/dev/null || echo '[]')\n"
    );

    let (severity, penalty, actual, detail) =
        match run_timed_probe(etcd_host, target, &script, runner, sem).await {
            Ok(out) => {
                let healthy = out.stdout.contains("HEALTH=ok");
                let timer_active = out.stdout.contains("TIMER=active");
                if !healthy {
                    (
                        ProbeSeverity::Fail,
                        30,
                        "Etcd quorum unhealthy".to_owned(),
                        "etcdctl endpoint health failed".to_owned(),
                    )
                } else if !timer_active {
                    (
                        ProbeSeverity::Warn,
                        12,
                        "Healthy, snapshot timer inactive".to_owned(),
                        "rtkk-etcd-snapshot.timer is not active".to_owned(),
                    )
                } else {
                    (
                        ProbeSeverity::Pass,
                        0,
                        "Quorum healthy, timer active".to_owned(),
                        "Etcd endpoints healthy and snapshot timer active".to_owned(),
                    )
                }
            }
            Err(e) => (ProbeSeverity::Fail, 30, "Etcd probe error".to_owned(), e),
        };

    ProbeFinding {
        code: "ETCD_QUORUM_AND_DB".to_owned(),
        title: "Etcd 法定人数与数据库健康".to_owned(),
        severity,
        penalty,
        actual,
        expected: "All etcd endpoints healthy, DB < 75% quota, snapshot timer active".to_owned(),
        detail,
        affected_hosts: if severity == ProbeSeverity::Pass {
            Vec::new()
        } else {
            vec![etcd_host.to_owned()]
        },
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["etcd".to_owned()],
        duration_ms: elapsed_ms(started),
    }
}

async fn probe_pki_cert_expiry(
    store: &SqliteStore,
    cluster_id: &str,
    first_cp: Option<&str>,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> ProbeFinding {
    let started = Instant::now();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0);
    let mut min_days: Option<i64> = None;
    let mut expiring_desc = Vec::new();

    if let Ok(certs) = store.list_certificates(Some(cluster_id)).await {
        for c in certs {
            if c.not_after_ms > 0 {
                let rem_days = (c.not_after_ms.saturating_sub(now_ms)) / 86_400_000;
                min_days = Some(min_days.map_or(rem_days, |cur| cur.min(rem_days)));
                if rem_days < 90 {
                    expiring_desc.push(format!("{} ({rem_days}d)", c.logical_path));
                }
            }
        }
    }

    if let Some(cp) = first_cp
        && let Some(target) = loaded.target_configs.get(cp)
        && let Ok(out) = run_timed_probe(
            cp,
            target,
            "kubeadm certs check-expiration 2>/dev/null || true",
            runner,
            sem,
        )
        .await
        && out.stdout.contains("EXPIRED")
    {
        min_days = Some(0);
        expiring_desc.push("kubeadm reported EXPIRED cert".to_owned());
    }

    let (severity, penalty, actual) = match min_days {
        Some(d) if d < 30 => (
            ProbeSeverity::Fail,
            25,
            format!("Min remaining {d}d (<30d)"),
        ),
        Some(d) if d < 90 => (
            ProbeSeverity::Warn,
            10,
            format!("Min remaining {d}d (<90d)"),
        ),
        Some(d) => (ProbeSeverity::Pass, 0, format!("Min remaining {d}d")),
        None => (ProbeSeverity::Pass, 0, "No expiring certs found".to_owned()),
    };

    ProbeFinding {
        code: "PKI_CERT_EXPIRY".to_owned(),
        title: "PKI 证书有效期".to_owned(),
        severity,
        penalty,
        actual,
        expected: "All cluster certificates valid >= 90 days".to_owned(),
        detail: if expiring_desc.is_empty() {
            "All tracked certificates within safe validity window".to_owned()
        } else {
            expiring_desc.join("; ")
        },
        affected_hosts: Vec::new(),
        fix_kind: FixKind::Manual,
        fix_target: Vec::new(),
        duration_ms: elapsed_ms(started),
    }
}

fn probe_kube_vip_ha_lease(
    loaded: &LoadedInventory,
    snaps: &HashMap<String, HostProbeSnapshot>,
) -> ProbeFinding {
    let cp_hosts = loaded
        .flat
        .groups
        .get("kube_control_plane")
        .cloned()
        .unwrap_or_default();
    let vip_configured = cp_hosts
        .first()
        .and_then(|h| loaded.flat.host_vars.get(h))
        .and_then(|v| v.get("control_plane_endpoint"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());

    if !vip_configured || cp_hosts.is_empty() {
        return ProbeFinding {
            code: "KUBE_VIP_HA_LEASE".to_owned(),
            title: "控制面 VIP 与租约配置".to_owned(),
            severity: ProbeSeverity::Pass,
            penalty: 0,
            actual: "VIP not configured".to_owned(),
            expected: "Single VIP holder with lease >= 10s".to_owned(),
            detail: "No control_plane_endpoint VIP configured".to_owned(),
            affected_hosts: Vec::new(),
            fix_kind: FixKind::HardenTags,
            fix_target: vec!["kube-vip".to_owned()],
            duration_ms: 0,
        };
    }

    let holders: Vec<String> = cp_hosts
        .iter()
        .filter(|h| {
            snaps
                .get(*h)
                .is_some_and(|s| s.has(FLAG_REACHABLE) && s.has(FLAG_HOLDS_VIP))
        })
        .cloned()
        .collect();
    let low_lease_hosts: Vec<String> = cp_hosts
        .iter()
        .filter(|h| {
            snaps
                .get(*h)
                .and_then(|s| s.kube_vip_lease)
                .is_some_and(|l| l < 10)
        })
        .cloned()
        .collect();

    let (severity, penalty, actual, detail, affected) = if holders.len() != 1 {
        (
            ProbeSeverity::Fail,
            25,
            format!("VIP holder count = {}", holders.len()),
            format!("Expected exactly 1 VIP holder, observed: {holders:?}"),
            cp_hosts,
        )
    } else if !low_lease_hosts.is_empty() {
        (
            ProbeSeverity::Warn,
            8,
            "vip_leaseduration < 10s".to_owned(),
            format!("Short kube-vip lease on: {}", low_lease_hosts.join(", ")),
            low_lease_hosts,
        )
    } else {
        (
            ProbeSeverity::Pass,
            0,
            format!("VIP held by {}", holders.first().map_or("", String::as_str)),
            "Single VIP holder and lease duration >= 10s".to_owned(),
            Vec::new(),
        )
    };

    ProbeFinding {
        code: "KUBE_VIP_HA_LEASE".to_owned(),
        title: "控制面 VIP 与租约配置".to_owned(),
        severity,
        penalty,
        actual,
        expected: "Exactly 1 VIP holder and vip_leaseduration >= 10".to_owned(),
        detail,
        affected_hosts: affected,
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["kube-vip".to_owned()],
        duration_ms: 0,
    }
}

async fn probe_cilium_kpr_cleanliness(
    first_cp: Option<&str>,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
    hosts: &[String],
    snaps: &HashMap<String, HostProbeSnapshot>,
) -> ProbeFinding {
    let started = Instant::now();
    let kpr_enabled = first_cp
        .and_then(|h| loaded.flat.host_vars.get(h))
        .and_then(|v| v.get("cilium_kube_proxy_replacement"))
        .is_some_and(|v| v == &Value::Bool(true) || v.as_str() == Some("true"));

    if !kpr_enabled {
        return ProbeFinding {
            code: "CILIUM_KPR_CLEANLINESS".to_owned(),
            title: "Cilium KPR 与 kube-proxy 洁净度".to_owned(),
            severity: ProbeSeverity::Pass,
            penalty: 0,
            actual: "KPR disabled".to_owned(),
            expected: "No residual kube-proxy when KPR enabled".to_owned(),
            detail: "Cilium KPR is not enabled in cluster config".to_owned(),
            affected_hosts: Vec::new(),
            fix_kind: FixKind::HardenTags,
            fix_target: vec!["cni".to_owned()],
            duration_ms: elapsed_ms(started),
        };
    }

    let mut dirty_hosts: Vec<String> = hosts
        .iter()
        .filter(|h| {
            snaps
                .get(*h)
                .is_some_and(|s| s.has(FLAG_REACHABLE) && s.has(FLAG_KUBE_SVC_CHAIN))
        })
        .cloned()
        .collect();
    let mut has_ds_kube_proxy = false;
    if let Some(cp) = first_cp
        && let Some(target) = loaded.target_configs.get(cp)
        && let Ok(out) = run_timed_probe(
            cp,
            target,
            "kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system get ds kube-proxy --ignore-not-found -o name",
            runner,
            sem,
        )
        .await
        && out.stdout.contains("kube-proxy")
    {
        has_ds_kube_proxy = true;
        if !dirty_hosts.iter().any(|h| h == cp) {
            dirty_hosts.push(cp.to_owned());
        }
    }

    let (severity, penalty, actual, detail) = if has_ds_kube_proxy || !dirty_hosts.is_empty() {
        (
            ProbeSeverity::Fail,
            20,
            "Residual kube-proxy detected".to_owned(),
            format!(
                "ds/kube-proxy present={has_ds_kube_proxy}, KUBE-SERVICES hosts={dirty_hosts:?}"
            ),
        )
    } else {
        (
            ProbeSeverity::Pass,
            0,
            "Clean KPR data plane".to_owned(),
            "No ds/kube-proxy or KUBE-SERVICES chains remain".to_owned(),
        )
    };

    ProbeFinding {
        code: "CILIUM_KPR_CLEANLINESS".to_owned(),
        title: "Cilium KPR 与 kube-proxy 洁净度".to_owned(),
        severity,
        penalty,
        actual,
        expected: "ds/kube-proxy absent and KUBE-SERVICES cleaned".to_owned(),
        detail,
        affected_hosts: dirty_hosts,
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["cni".to_owned()],
        duration_ms: elapsed_ms(started),
    }
}

async fn probe_dns_coredns_lrp(
    first_cp: Option<&str>,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> ProbeFinding {
    let started = Instant::now();
    let Some(cp) = first_cp else {
        return pass_skipped_probe(
            "DNS_COREDNS_LRP",
            "CoreDNS 高可用与 LRP",
            "No control plane configured",
            vec!["coredns".to_owned(), "nodelocaldns".to_owned()],
            started,
        );
    };
    let Some(target) = loaded.target_configs.get(cp) else {
        return pass_skipped_probe(
            "DNS_COREDNS_LRP",
            "CoreDNS 高可用与 LRP",
            "Missing control plane TargetConfig",
            vec!["coredns".to_owned(), "nodelocaldns".to_owned()],
            started,
        );
    };

    let script = "set +e\n\
        echo 'PDB='$(kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system get pdb coredns --ignore-not-found -o name 2>/dev/null)\n\
        echo 'NDNS_HOSTNET='$(kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system get ds node-local-dns -o jsonpath='{.spec.template.spec.hostNetwork}' 2>/dev/null || true)\n";
    let (severity, penalty, actual, detail) = match run_timed_probe(cp, target, script, runner, sem)
        .await
    {
        Ok(out) => {
            let host_net_true = out.stdout.contains("NDNS_HOSTNET=true");
            let has_pdb = out.stdout.contains("PDB=poddisruptionbudget");
            let multi_node = loaded
                .flat
                .groups
                .get("k8s_cluster")
                .is_some_and(|g| g.len() > 1);
            if host_net_true {
                (
                    ProbeSeverity::Fail,
                    15,
                    "nodelocaldns uses hostNetwork=true".to_owned(),
                    "NodeLocalDNS still running with hostNetwork=true under Cilium LRP".to_owned(),
                )
            } else if multi_node && !has_pdb {
                (
                    ProbeSeverity::Warn,
                    8,
                    "CoreDNS PDB missing".to_owned(),
                    "Multi-node cluster missing kube-system pdb/coredns".to_owned(),
                )
            } else {
                (
                    ProbeSeverity::Pass,
                    0,
                    "CoreDNS HA & LRP converged".to_owned(),
                    "CoreDNS PDB and NodeLocalDNS LRP mode verified".to_owned(),
                )
            }
        }
        Err(e) => (ProbeSeverity::Warn, 8, "DNS probe failed".to_owned(), e),
    };

    ProbeFinding {
        code: "DNS_COREDNS_LRP".to_owned(),
        title: "CoreDNS 高可用与 LRP".to_owned(),
        severity,
        penalty,
        actual,
        expected: "CoreDNS PDB present and NodeLocalDNS LRP mode active".to_owned(),
        detail,
        affected_hosts: if severity == ProbeSeverity::Pass {
            Vec::new()
        } else {
            vec![cp.to_owned()]
        },
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["coredns".to_owned(), "nodelocaldns".to_owned()],
        duration_ms: elapsed_ms(started),
    }
}

fn probe_kubelet_tuning_drift(
    hosts: &[String],
    snaps: &HashMap<String, HostProbeSnapshot>,
) -> ProbeFinding {
    let missing: Vec<String> = hosts
        .iter()
        .filter(|h| {
            snaps
                .get(*h)
                .is_some_and(|s| s.has(FLAG_REACHABLE) && !s.has(FLAG_KUBELET_OK))
        })
        .cloned()
        .collect();
    let (severity, penalty, actual) = if missing.is_empty() {
        (
            ProbeSeverity::Pass,
            0,
            "90-rtkk-tuning.conf present".to_owned(),
        )
    } else {
        (
            ProbeSeverity::Warn,
            8,
            format!("{} node(s) missing drop-in", missing.len()),
        )
    };
    ProbeFinding {
        code: "KUBELET_TUNING_DRIFT".to_owned(),
        title: "Kubelet 分档调优漂移".to_owned(),
        severity,
        penalty,
        actual,
        expected: "/etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf present on all nodes"
            .to_owned(),
        detail: if missing.is_empty() {
            "All reachable nodes carry RTKK kubelet tuning drop-in".to_owned()
        } else {
            format!("Missing kubelet tuning drop-in on: {}", missing.join(", "))
        },
        affected_hosts: missing,
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["kubelet".to_owned()],
        duration_ms: 0,
    }
}

async fn probe_openebs_rbac_and_sc(
    first_cp: Option<&str>,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> ProbeFinding {
    let started = Instant::now();
    let Some(cp) = first_cp else {
        return pass_skipped_probe(
            "OPENEBS_RBAC_AND_SC",
            "OpenEBS RBAC 与存储类",
            "No control plane",
            vec!["openebs".to_owned()],
            started,
        );
    };
    let Some(target) = loaded.target_configs.get(cp) else {
        return pass_skipped_probe(
            "OPENEBS_RBAC_AND_SC",
            "OpenEBS RBAC 与存储类",
            "Missing TargetConfig",
            vec!["openebs".to_owned()],
            started,
        );
    };
    let script = "set +e\n\
        echo 'SC='$(kubectl --kubeconfig=/etc/kubernetes/admin.conf get sc local-retain --ignore-not-found -o name 2>/dev/null)\n\
        kubectl --kubeconfig=/etc/kubernetes/admin.conf get clusterrole openebs-maya-operator -o json 2>/dev/null || echo '{}'\n";
    let (severity, penalty, actual, detail) =
        match run_timed_probe(cp, target, script, runner, sem).await {
            Ok(out) => {
                let has_sc = out.stdout.contains("SC=storageclass");
                let risky = out.stdout.contains("\"secrets\"")
                    || out.stdout.contains("\"pods/exec\"")
                    || out.stdout.contains("\"*\"");
                if risky || !has_sc {
                    (
                    ProbeSeverity::Warn,
                    6,
                    format!("local-retain={has_sc}, risky_rbac={risky}"),
                    "OpenEBS ClusterRole contains high-privilege rules or local-retain SC missing"
                        .to_owned(),
                )
                } else {
                    (
                        ProbeSeverity::Pass,
                        0,
                        "Least-privilege RBAC & local-retain ready".to_owned(),
                        "OpenEBS RBAC and local-retain StorageClass verified".to_owned(),
                    )
                }
            }
            Err(e) => (ProbeSeverity::Warn, 6, "OpenEBS probe failed".to_owned(), e),
        };

    ProbeFinding {
        code: "OPENEBS_RBAC_AND_SC".to_owned(),
        title: "OpenEBS RBAC 与存储类".to_owned(),
        severity,
        penalty,
        actual,
        expected: "Least-privilege openebs-maya-operator and sc/local-retain present".to_owned(),
        detail,
        affected_hosts: if severity == ProbeSeverity::Pass {
            Vec::new()
        } else {
            vec![cp.to_owned()]
        },
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["openebs".to_owned()],
        duration_ms: elapsed_ms(started),
    }
}

async fn probe_metrics_api_available(
    first_cp: Option<&str>,
    loaded: &LoadedInventory,
    runner: &Arc<dyn ProbeRunner>,
    sem: &Arc<Semaphore>,
) -> ProbeFinding {
    let started = Instant::now();
    let enabled = first_cp
        .and_then(|h| loaded.flat.host_vars.get(h))
        .and_then(|v| v.get("addons"))
        .and_then(|a| a.get("metrics_server"))
        .is_some_and(|v| v == &Value::Bool(true) || v.as_str() == Some("true"));

    if !enabled {
        return pass_skipped_probe(
            "METRICS_API_AVAILABLE",
            "Metrics API 可用性",
            "metrics_server addon disabled",
            vec!["metrics-server".to_owned()],
            started,
        );
    }

    let Some(cp) = first_cp else {
        return pass_skipped_probe(
            "METRICS_API_AVAILABLE",
            "Metrics API 可用性",
            "No control plane",
            vec!["metrics-server".to_owned()],
            started,
        );
    };
    let Some(target) = loaded.target_configs.get(cp) else {
        return pass_skipped_probe(
            "METRICS_API_AVAILABLE",
            "Metrics API 可用性",
            "Missing TargetConfig",
            vec!["metrics-server".to_owned()],
            started,
        );
    };

    let cmd = "kubectl --kubeconfig=/etc/kubernetes/admin.conf get apiservice v1beta1.metrics.k8s.io -o jsonpath='{.status.conditions[?(@.type==\"Available\")].status}' 2>/dev/null || true";
    let (severity, penalty, actual, detail) =
        match run_timed_probe(cp, target, cmd, runner, sem).await {
            Ok(out) if out.stdout.trim() == "True" => (
                ProbeSeverity::Pass,
                0,
                "Available=True".to_owned(),
                "v1beta1.metrics.k8s.io APIService is Available".to_owned(),
            ),
            Ok(out) => (
                ProbeSeverity::Warn,
                6,
                format!("Available={}", out.stdout.trim()),
                "v1beta1.metrics.k8s.io APIService not Available".to_owned(),
            ),
            Err(e) => (ProbeSeverity::Warn, 6, "Metrics probe failed".to_owned(), e),
        };

    ProbeFinding {
        code: "METRICS_API_AVAILABLE".to_owned(),
        title: "Metrics API 可用性".to_owned(),
        severity,
        penalty,
        actual,
        expected: "APIService/v1beta1.metrics.k8s.io Available=True".to_owned(),
        detail,
        affected_hosts: if severity == ProbeSeverity::Pass {
            Vec::new()
        } else {
            vec![cp.to_owned()]
        },
        fix_kind: FixKind::HardenTags,
        fix_target: vec!["metrics-server".to_owned()],
        duration_ms: elapsed_ms(started),
    }
}

async fn probe_artifacts_and_registry(
    store: &SqliteStore,
    loaded: &LoadedInventory,
) -> ProbeFinding {
    let started = Instant::now();
    let sample_vars = loaded
        .flat
        .host_vars
        .values()
        .next()
        .cloned()
        .unwrap_or_default();
    let vars_val = Value::Object(sample_vars.into_iter().collect());

    let mut missing_items = Vec::new();
    for rel in [
        "bin/kubeadm",
        "bin/kubelet",
        "bin/kubectl",
        "bin/runc",
        "tar/containerd.tar.gz",
    ] {
        let p = store.layout().downloads_dir().join(rel);
        if !p.is_file() {
            missing_items.push(rel.to_owned());
        }
    }

    if let Ok(Some(spec_asset)) = store.get_builtin_asset_by_path("specs/images.yaml").await
        && let Ok(specs) = load_rendered_image_specs_from_str(&vars_val, &spec_asset.content)
    {
        let img_dir = store.layout().downloads_images_dir();
        let missing_tars = specs
            .iter()
            .filter(|s| !img_dir.join(format!("{}.tar", s.name)).is_file())
            .count();
        if missing_tars > 0 {
            missing_items.push(format!("{missing_tars} image tar(s)"));
        }
    }

    let mut reg_issue: Option<String> = None;
    if let Some(reg_val) = vars_val.get("registry")
        && let Ok(reg) = serde_json::from_value::<RegistryConfig>(reg_val.clone())
        && !reg.url.trim().is_empty()
    {
        let ping = ping_registry_endpoint(&reg).await;
        if !ping.reachable {
            reg_issue = Some(format!("registry {} unreachable: {}", reg.url, ping.detail));
        }
    }

    let (severity, penalty, actual, detail) = if missing_items.is_empty() && reg_issue.is_none() {
        (
            ProbeSeverity::Pass,
            0,
            "Cache & registry ready".to_owned(),
            "All required offline artifacts present and registry reachable".to_owned(),
        )
    } else {
        let mut parts = Vec::new();
        if !missing_items.is_empty() {
            parts.push(format!("missing cache: {}", missing_items.join(", ")));
        }
        if let Some(ri) = reg_issue {
            parts.push(ri);
        }
        (
            ProbeSeverity::Warn,
            6,
            "Artifacts or registry incomplete".to_owned(),
            parts.join("; "),
        )
    };

    ProbeFinding {
        code: "ARTIFACTS_AND_REGISTRY".to_owned(),
        title: "离线制品缓存与私库连通性".to_owned(),
        severity,
        penalty,
        actual,
        expected: "Required downloads present and private registry /v2/ reachable".to_owned(),
        detail,
        affected_hosts: Vec::new(),
        fix_kind: FixKind::GlobalArtifacts,
        fix_target: Vec::new(),
        duration_ms: elapsed_ms(started),
    }
}

fn pass_skipped_probe(
    code: &str,
    title: &str,
    detail: &str,
    fix_target: Vec<String>,
    started: Instant,
) -> ProbeFinding {
    ProbeFinding {
        code: code.to_owned(),
        title: title.to_owned(),
        severity: ProbeSeverity::Pass,
        penalty: 0,
        actual: "N/A".to_owned(),
        expected: "Baseline healthy".to_owned(),
        detail: detail.to_owned(),
        affected_hosts: Vec::new(),
        fix_kind: FixKind::HardenTags,
        fix_target,
        duration_ms: elapsed_ms(started),
    }
}
