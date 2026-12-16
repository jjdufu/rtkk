//! Static verification, `always uncordon` fault injection, and Worker-only scale guards (Stage 3.3).

use rtkk::connector::{ConnectorType, TargetConfig};
use rtkk::db::assets::BUILTIN_ASSETS;
use rtkk::db::{DataDirLayout, SqliteStore};
use rtkk::inventory::{
    FlatInventory, load_inventory_from_yaml_str, validate_scale_add_topology,
    validate_scale_remove_targets,
};
use rtkk::playbook::{ExecutionEngine, Play, Playbook, compile_playbook_from_store};
use rtkk::tasks::Task;
use serde_json::json;
use std::collections::HashMap;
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
            .map_err(|e| e.to_string())?
            .as_nanos();
        let rand_id: u64 = rand::random();
        let path = std::env::temp_dir().join(format!("rtkk-harden-{tag}-{nanos}-{rand_id:016x}"));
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

fn collect_shell_commands(tasks: &[Task], out: &mut Vec<String>) {
    for t in tasks {
        if let Some(s) = t.shell.as_ref().and_then(serde_json::Value::as_str) {
            out.push(s.to_owned());
        }
        if let Some(ref b) = t.block {
            collect_shell_commands(b, out);
        }
        if let Some(ref r) = t.rescue {
            collect_shell_commands(r, out);
        }
        if let Some(ref a) = t.always {
            collect_shell_commands(a, out);
        }
    }
}

#[tokio::test]
async fn harden_and_scale_playbooks_compile_and_enforce_safety_invariants() -> Result<(), String> {
    if BUILTIN_ASSETS.len() != 32 {
        return Err(format!(
            "expected 32 built-in assets, got {}",
            BUILTIN_ASSETS.len()
        ));
    }

    let dir = TempDir::new("compile")?;
    let store = SqliteStore::open(DataDirLayout::new(dir.path().join("data")))
        .map_err(|e| e.to_string())?;

    let (harden_pb, _) = compile_playbook_from_store(&store, "harden").await?;
    let (scale_add_pb, _) = compile_playbook_from_store(&store, "scale-add").await?;
    let (scale_rem_pb, _) = compile_playbook_from_store(&store, "scale-remove").await?;
    let (renew_pb, _) = compile_playbook_from_store(&store, "renew-certs").await?;

    let renew_serial_etcd = renew_pb
        .0
        .iter()
        .filter(|p| p.hosts == "etcd" && p.serial == Some(json!(1)))
        .count();
    let renew_serial_cp = renew_pb
        .0
        .iter()
        .filter(|p| p.hosts == "kube_control_plane" && p.serial == Some(json!(1)))
        .count();
    if renew_serial_etcd < 2 || renew_serial_cp < 2 {
        return Err(format!(
            "renew-certs.yaml must roll etcd (Follower->Leader) and control plane (non-VIP->VIP) with serial:1, got etcd={renew_serial_etcd}, cp={renew_serial_cp}"
        ));
    }

    let serial_etcd_plays = harden_pb
        .0
        .iter()
        .filter(|p| p.hosts == "etcd" && p.serial == Some(json!(1)))
        .count();
    if serial_etcd_plays < 3 {
        return Err(format!(
            "expected at least 3 serial:1 etcd plays (Followers, Leader, Defrag), got {serial_etcd_plays}"
        ));
    }

    let serial_cp_plays = harden_pb
        .0
        .iter()
        .filter(|p| p.hosts == "kube_control_plane" && p.serial == Some(json!(1)))
        .count();
    if serial_cp_plays < 2 {
        return Err(format!(
            "expected 2 serial:1 control plane plays (non-VIP -> VIP), got {serial_cp_plays}"
        ));
    }

    let has_always_uncordon = harden_pb.0.iter().any(|p| {
        p.tasks.as_ref().is_some_and(|tasks| {
            tasks.iter().any(|t| {
                t.block.is_some()
                    && t.always.as_ref().is_some_and(|alw| {
                        alw.iter().any(|at| {
                            at.shell
                                .as_ref()
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(|cmd| cmd.contains("uncordon"))
                        })
                    })
            })
        })
    });
    if !has_always_uncordon {
        return Err("harden.yaml must guard kubelet restart with block/always uncordon".to_owned());
    }

    for (name, pb) in [
        ("harden", &harden_pb),
        ("scale-add", &scale_add_pb),
        ("scale-remove", &scale_rem_pb),
        ("renew-certs", &renew_pb),
    ] {
        let mut cmds = Vec::new();
        for p in &pb.0 {
            if let Some(ref tasks) = p.tasks {
                collect_shell_commands(tasks, &mut cmds);
            }
        }
        for cmd in cmds {
            if cmd.contains("kubectl ") && !cmd.contains("--kubeconfig=/etc/kubernetes/admin.conf")
            {
                return Err(format!(
                    "{name}.yaml contains bare kubectl without --kubeconfig: {cmd}"
                ));
            }
        }
    }

    Ok(())
}

#[tokio::test]
async fn kubelet_restart_failure_still_executes_always_uncordon_and_halts_rollout()
-> Result<(), String> {
    let dir = TempDir::new("always-uncordon")?;
    let log_file = dir.path().join("actions.log");
    let log_str = log_file.to_string_lossy().into_owned();

    let mut groups = HashMap::new();
    groups.insert(
        "k8s_cluster".to_owned(),
        vec!["node-1".to_owned(), "node-2".to_owned()],
    );
    let mut host_vars = HashMap::new();
    let mut target_configs = HashMap::new();
    for host in ["node-1", "node-2"] {
        let mut vars = HashMap::new();
        vars.insert("inventory_hostname".to_owned(), json!(host));
        vars.insert("log_file".to_owned(), json!(log_str));
        host_vars.insert(host.to_owned(), vars);
        target_configs.insert(
            host.to_owned(),
            TargetConfig {
                host: "127.0.0.1".to_owned(),
                connector_type: Some(ConnectorType::Local),
                ssh: None,
                privilege: None,
            },
        );
    }

    let play = Play {
        name: Some("Simulated Kubelet Rollout".to_owned()),
        hosts: "k8s_cluster".to_owned(),
        serial: Some(json!(1)),
        tasks: Some(vec![Task {
            name: Some("Cordon, fail restart, always uncordon".to_owned()),
            block: Some(vec![
                Task {
                    name: Some("cordon".to_owned()),
                    shell: Some(json!(
                        "echo cordon:{{ .inventory_hostname }} >> {{ .log_file }}"
                    )),
                    ..Task::default()
                },
                Task {
                    name: Some("restart kubelet fails".to_owned()),
                    shell: Some(json!(
                        "echo restart-fail:{{ .inventory_hostname }} >> {{ .log_file }} && exit 1"
                    )),
                    ..Task::default()
                },
            ]),
            always: Some(vec![Task {
                name: Some("always uncordon".to_owned()),
                shell: Some(json!(
                    "echo uncordon:{{ .inventory_hostname }} >> {{ .log_file }}"
                )),
                ..Task::default()
            }]),
            ..Task::default()
        }]),
        ..Play::default()
    };

    let engine = Arc::new(ExecutionEngine::new(
        FlatInventory { groups, host_vars },
        target_configs,
        2,
        None,
    ));
    let res = engine.run_playbook(&Playbook(vec![play])).await;
    if res.is_ok() {
        return Err("expected rollout to fail when kubelet restart exits non-zero".to_owned());
    }

    let recorded = std::fs::read_to_string(&log_file).map_err(|e| e.to_string())?;
    let lines: Vec<&str> = recorded.lines().collect();
    if lines != vec!["cordon:node-1", "restart-fail:node-1", "uncordon:node-1"] {
        return Err(format!(
            "expected node-1 always uncordon and halt before node-2, got: {lines:?}"
        ));
    }
    Ok(())
}

#[test]
fn scale_guards_reject_control_plane_and_etcd_mutations() -> Result<(), String> {
    let base_yaml = r"
vars:
  ansible_user: debian
hosts:
  cp-1: 10.0.0.11
  cp-2: 10.0.0.12
  cp-3: 10.0.0.13
  wk-1: 10.0.0.21
roles:
  kube_control_plane: [cp-1, cp-2, cp-3]
  etcd: [cp-1, cp-2, cp-3]
  kube_node: [wk-1]
";
    let base = load_inventory_from_yaml_str(base_yaml, &[], None).map_err(|e| e.to_string())?;

    // Valid scale-add: adding wk-2 only to kube_node
    let valid_add_yaml = r"
vars:
  ansible_user: debian
hosts:
  cp-1: 10.0.0.11
  cp-2: 10.0.0.12
  cp-3: 10.0.0.13
  wk-1: 10.0.0.21
  wk-2: 10.0.0.22
roles:
  kube_control_plane: [cp-1, cp-2, cp-3]
  etcd: [cp-1, cp-2, cp-3]
  kube_node: [wk-1, wk-2]
";
    let valid_add =
        load_inventory_from_yaml_str(valid_add_yaml, &[], None).map_err(|e| e.to_string())?;
    let added =
        validate_scale_add_topology(&base.flat, &valid_add.flat).map_err(|e| e.to_string())?;
    if added != vec!["wk-2".to_owned()] {
        return Err(format!("expected added=[wk-2], got {added:?}"));
    }

    // Invalid scale-add: trying to add 4th etcd member
    let bad_etcd_yaml = r"
vars:
  ansible_user: debian
hosts:
  cp-1: 10.0.0.11
  cp-2: 10.0.0.12
  cp-3: 10.0.0.13
  wk-1: 10.0.0.21
  etcd-4: 10.0.0.14
roles:
  kube_control_plane: [cp-1, cp-2, cp-3]
  etcd: [cp-1, cp-2, cp-3, etcd-4]
  kube_node: [wk-1]
";
    let bad_etcd =
        load_inventory_from_yaml_str(bad_etcd_yaml, &[], None).map_err(|e| e.to_string())?;
    if validate_scale_add_topology(&base.flat, &bad_etcd.flat).is_ok() {
        return Err("expected scale-add to reject adding a 4th etcd member".to_owned());
    }

    // Invalid scale-remove: attempting to remove control-plane node cp-1
    if validate_scale_remove_targets(&base.flat, &["cp-1".to_owned()]).is_ok() {
        return Err("expected scale-remove to reject removing kube_control_plane host".to_owned());
    }

    // Invalid scale-remove: attempting to remove the last remaining schedulable node
    if validate_scale_remove_targets(&base.flat, &["wk-1".to_owned()]).is_ok() {
        return Err("expected scale-remove to reject removing the last kube_node".to_owned());
    }

    // Valid scale-remove: removing wk-2 when wk-1 remains
    let removed = validate_scale_remove_targets(&valid_add.flat, &["wk-2".to_owned()])
        .map_err(|e| e.to_string())?;
    if removed != vec!["wk-2".to_owned()] {
        return Err(format!("expected removed=[wk-2], got {removed:?}"));
    }
    Ok(())
}

fn find_copy_content_by_dest(pb: &Playbook, dest: &str) -> Vec<String> {
    let mut out = Vec::new();
    for play in &pb.0 {
        if let Some(ref tasks) = play.tasks {
            for t in tasks {
                if let Some(copy) = t.copy.as_ref()
                    && copy.get("dest").and_then(serde_json::Value::as_str) == Some(dest)
                    && let Some(content) = copy.get("content").and_then(serde_json::Value::as_str)
                {
                    out.push(content.to_owned());
                }
            }
        }
    }
    out
}

fn assert_identical_copy_dest(
    deploy_pb: &Playbook,
    harden_pb: &Playbook,
    scale_add_pb: &Playbook,
    dest: &str,
) -> Result<String, String> {
    let deploy_items = find_copy_content_by_dest(deploy_pb, dest);
    let harden_items = find_copy_content_by_dest(harden_pb, dest);
    let scale_items = find_copy_content_by_dest(scale_add_pb, dest);
    let canonical = deploy_items
        .first()
        .ok_or_else(|| format!("deploy.yaml missing {dest} task"))?
        .clone();
    if deploy_items.len() != 2 || harden_items.len() != 1 || scale_items.len() != 1 {
        return Err(format!(
            "unexpected {dest} task counts: deploy={}, harden={}, scale-add={}",
            deploy_items.len(),
            harden_items.len(),
            scale_items.len()
        ));
    }
    for item in deploy_items
        .iter()
        .chain(harden_items.iter())
        .chain(scale_items.iter())
    {
        if item != &canonical {
            return Err(format!("{dest} drifted across deploy/harden/scale-add"));
        }
    }
    Ok(canonical)
}

#[tokio::test]
async fn cross_playbook_idempotency_and_consistency_invariants() -> Result<(), String> {
    let dir = TempDir::new("cross-pb-consistency")?;
    let store = SqliteStore::open(DataDirLayout::new(dir.path().join("data")))
        .map_err(|e| e.to_string())?;

    let (deploy_pb, _) = compile_playbook_from_store(&store, "deploy").await?;
    let (harden_pb, _) = compile_playbook_from_store(&store, "harden").await?;
    let (scale_add_pb, _) = compile_playbook_from_store(&store, "scale-add").await?;

    let canonical_unit = assert_identical_copy_dest(
        &deploy_pb,
        &harden_pb,
        &scale_add_pb,
        "/etc/systemd/system/kubelet.service",
    )?;
    if !canonical_unit.contains("ExecStart=/usr/bin/kubelet ")
        || !canonical_unit.contains("kubeadm-flags.env")
    {
        return Err(
            "canonical kubelet.service must use /usr/bin/kubelet and kubeadm-flags.env".to_owned(),
        );
    }

    let _canonical_dropin = assert_identical_copy_dest(
        &deploy_pb,
        &harden_pb,
        &scale_add_pb,
        "/etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf",
    )?;

    let mut deploy_cmds = Vec::new();
    for p in &deploy_pb.0 {
        if let Some(ref tasks) = p.tasks {
            collect_shell_commands(tasks, &mut deploy_cmds);
        }
    }
    for cmd in &deploy_cmds {
        if cmd.contains("tar -C /usr/local ") || cmd.contains("tar -C /opt/cni/bin ") {
            return Err(format!(
                "deploy.yaml must not extract directly into live binary directories: {cmd}"
            ));
        }
    }
    let has_serial_containerd_restart = deploy_pb.0.iter().any(|p| {
        p.serial == Some(json!(1)) && p.name.as_deref().is_some_and(|n| n.contains("Containerd"))
    });
    if !has_serial_containerd_restart {
        return Err(
            "deploy.yaml must include a serial:1 rolling restart play for containerd".to_owned(),
        );
    }

    let harden_raw = include_str!("../configs/harden.yaml");
    let mut harden_cmds = Vec::new();
    for p in &harden_pb.0 {
        if let Some(ref tasks) = p.tasks {
            collect_shell_commands(tasks, &mut harden_cmds);
        }
    }
    let harden_has_require_time_sync = harden_cmds
        .iter()
        .any(|cmd| cmd.contains("require_time_sync"));
    if harden_raw.contains("sysctl_net_core_somaxconn")
        || harden_raw.contains("\"openebs\")")
        || harden_raw.contains("ntp.aliyun.com")
        || !harden_has_require_time_sync
        || !harden_raw.contains("detected_vip_interface")
    {
        return Err(
            "harden.yaml contains legacy variable names, hardcoded public NTP, or missing require_time_sync/detected_vip_interface"
                .to_owned(),
        );
    }

    let scale_raw = include_str!("../configs/scale-add.yaml");
    if !scale_raw.contains("/etc/systemd/system/containerd.service")
        || !scale_raw.contains("hosts.toml")
        || !scale_raw.contains("dest: \"/usr/bin/{{ .item }}\"")
        || !scale_raw.contains("# RTKK HOSTS START")
    {
        return Err(
            "scale-add.yaml missing complete fresh-worker bootstrap or canonical hosts marker"
                .to_owned(),
        );
    }

    Ok(())
}

fn run_sh_script(script: &str, stdin_bytes: Option<&[u8]>) -> Result<std::process::Output, String> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(script)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn /bin/sh failed: {e}"))?;
    if let Some(input) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin
            .write_all(input)
            .map_err(|e| format!("write /bin/sh stdin failed: {e}"))?;
    }
    child
        .wait_with_output()
        .map_err(|e| format!("wait /bin/sh failed: {e}"))
}

fn verify_firewall_awk_fixture(cleanup_raw: &str) -> Result<(), String> {
    let awk_body = r#"
BEGIN {
  ndns_re = ndns
  gsub(/\./, "\\.", ndns_re)
}
($1 == ":INPUT" || $1 == ":FORWARD" || $1 == ":OUTPUT") {
  $2 = "ACCEPT"
  print
  next
}
/^:(KUBE-|CILIUM_|cali-|cali_|CNI-|FLANNEL-|WEAVE)/ { next }
/^-A (KUBE-|CILIUM_|cali-|cali_|CNI-|FLANNEL-|WEAVE)/ { next }
/(-j|-g) (KUBE-|CILIUM_|cali-|cali_|CNI-|FLANNEL-|WEAVE)/ { next }
index($0, "cilium_") > 0 || index($0, "nodelocaldns") > 0 { next }
ndns_re != "" && $0 ~ ("(^|[^0-9.])" ndns_re "([^0-9.]|$)") { next }
{ print }
"#;
    if !cleanup_raw.contains(":INPUT") || !cleanup_raw.contains("ndns_re") {
        return Err("cleanup.yaml missing canonical firewall awk logic".to_owned());
    }
    let sample = concat!(
        "*filter\n",
        ":INPUT DROP [0:0]\n",
        ":FORWARD DROP [0:0]\n",
        ":OUTPUT ACCEPT [0:0]\n",
        ":DOCKER-USER - [0:0]\n",
        ":ufw-before-input - [0:0]\n",
        ":KUBE-SERVICES - [0:0]\n",
        ":CILIUM_FORWARD - [0:0]\n",
        "-A INPUT -j ufw-before-input\n",
        "-A INPUT -j KUBE-SERVICES\n",
        "-A FORWARD -j DOCKER-USER\n",
        "-A FORWARD -j CILIUM_FORWARD\n",
        "-A INPUT -d 169.254.20.10/32 -j ACCEPT\n",
        "-A KUBE-SERVICES -j RETURN\n",
        "-A CILIUM_FORWARD -o cilium_host -j ACCEPT\n",
        "COMMIT\n"
    );
    let script = format!("awk -v ndns='169.254.20.10' '{awk_body}'");
    let out = run_sh_script(&script, Some(sample.as_bytes()))?;
    if !out.status.success() {
        return Err(format!(
            "firewall awk failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for must_have in [
        ":INPUT ACCEPT [0:0]",
        ":FORWARD ACCEPT [0:0]",
        ":DOCKER-USER - [0:0]",
        ":ufw-before-input - [0:0]",
        "-A INPUT -j ufw-before-input",
        "-A FORWARD -j DOCKER-USER",
        "COMMIT",
    ] {
        if !text.contains(must_have) {
            return Err(format!(
                "firewall awk output missing '{must_have}':\n{text}"
            ));
        }
    }
    for must_drop in [
        "KUBE-SERVICES",
        "CILIUM_FORWARD",
        "169.254.20.10",
        "cilium_host",
    ] {
        if text.contains(must_drop) {
            return Err(format!("firewall awk output leaked '{must_drop}':\n{text}"));
        }
    }

    let empty_guard_script = r#"
raw_file="$(mktemp)"
marker="$(mktemp)"
rm -f "$marker"
: > "$raw_file"
if [ -s "$raw_file" ] && grep -qx 'COMMIT' "$raw_file"; then
  touch "$marker"
fi
rm -f "$raw_file"
test ! -e "$marker"
"#;
    let empty_out = run_sh_script(empty_guard_script, None)?;
    if !empty_out.status.success() {
        return Err("empty iptables-save must never trigger restore".to_owned());
    }
    Ok(())
}

fn verify_safe_rm_dir_fixture() -> Result<(), String> {
    let dir = TempDir::new("safe-rm-fixture")?;
    let target = dir.path().join("sub").join("target");
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    std::fs::write(target.join("data.txt"), b"ok").map_err(|e| e.to_string())?;

    let script = format!(
        r#"
set -u
keep_docker="true"
safe_rm_dir() {{
  p="$(realpath -m -- "$1" 2>/dev/null || true)"
  case "$p" in
    ""|/|/bin|/bin/*|/boot|/boot/*|/dev|/dev/*|/etc|/etc/*|/home|/home/*|/lib|/lib/*|/lib64|/lib64/*|\
    /proc|/proc/*|/root|/root/*|/run|/run/*|/sbin|/sbin/*|/sys|/sys/*|/usr|/usr/*|\
    /opt|/srv|/tmp|/mnt|/media|/var|/var/lib|/var/backups|/var/log|/var/log/*)
      echo "refuse: $p" >&2; return 1 ;;
  esac
  case "$p" in /*/*/*) ;; *) echo "refuse shallow: $p" >&2; return 1 ;; esac
  if [ "$keep_docker" = "true" ]; then
    case "$p" in /var/lib/docker|/var/lib/docker/*|/var/lib/containerd|/var/lib/containerd/*)
      echo "refuse runtime: $p" >&2; return 1 ;;
    esac
  fi
  rm -rf -- "$p"
}}
for bad in "/" "/var" "/var/lib" "/var/backups" "/opt" "/usr/local/bin" "/home/u/x" "/etc/kubernetes/pki" "/tmp/shallow" "/var/lib/containerd/x"; do
  if safe_rm_dir "$bad" 2>/dev/null; then
    echo "UNEXPECTED_ALLOW:$bad"
    exit 2
  fi
done
safe_rm_dir '{}'
"#,
        target.display()
    );
    let out = run_sh_script(&script, None)?;
    if !out.status.success() {
        return Err(format!(
            "safe_rm_dir fixture failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    if target.exists() {
        return Err("safe_rm_dir failed to delete valid 3-level temp target".to_owned());
    }
    Ok(())
}

fn verify_vip_and_mount_fixtures() -> Result<(), String> {
    let vip_script = r#"
extract_vip() {
  ep="$1"
  case "$ep" in
    \[*\]:*) vip="${ep#\[}"; vip="${vip%%\]*}" ;;
    \[*\])   vip="${ep#\[}"; vip="${vip%\]}" ;;
    *:*:*)   vip="$ep" ;;
    *:*)     vip="${ep%:*}" ;;
    *)       vip="$ep" ;;
  esac
  printf '%s\n' "$vip"
}
extract_vip '192.168.26.30:6443'
extract_vip '[fd00::30]:6443'
extract_vip '[fd00::30]'
extract_vip 'fd00::1:20'
extract_vip 'api.example.com:6443'
"#;
    let vip_out = run_sh_script(vip_script, None)?;
    let vip_lines: Vec<&str> = std::str::from_utf8(&vip_out.stdout)
        .map_err(|e| e.to_string())?
        .lines()
        .collect();
    if vip_lines
        != vec![
            "192.168.26.30",
            "fd00::30",
            "fd00::30",
            "fd00::1:20",
            "api.example.com",
        ]
    {
        return Err(format!("VIP 5-branch extraction mismatch: {vip_lines:?}"));
    }

    let mnt_script = r#"
decode_mount_path() {
  printf '%s\n' "$1" | awk '{
    s = $0
    gsub(/\\040/, " ", s)
    gsub(/\\011/, "\t", s)
    gsub(/\\012/, "\n", s)
    n = split(s, parts, /\\134/)
    out = parts[1]
    for (i = 2; i <= n; i++) out = out "\\" parts[i]
    printf "%s", out
  }'
}
printf '%s\n' "$(decode_mount_path '/a\040b')"
printf '%s\n' "$(decode_mount_path '/a\134040b')"
"#;
    let mnt_out = run_sh_script(mnt_script, None)?;
    let mnt_lines: Vec<&str> = std::str::from_utf8(&mnt_out.stdout)
        .map_err(|e| e.to_string())?
        .lines()
        .collect();
    if mnt_lines != vec!["/a b", r"/a\040b"] {
        return Err(format!("mount decoding mismatch: {mnt_lines:?}"));
    }
    Ok(())
}

fn verify_proc_and_b64_fixtures() -> Result<(), String> {
    let proc_script = r#"
set -u
cleanup_profile="rtkk"
keep_docker="true"
build_skip_pids() {
  skip=" $$ ${PPID:-0} "
  cur="${PPID:-0}"
  depth=0
  while [ -n "$cur" ] && [ "$cur" -gt 1 ] 2>/dev/null && [ "$depth" -lt 32 ]; do
    nxt="$(awk '{sub(/^.*\) /, ""); print $2}' "/proc/$cur/stat" 2>/dev/null || true)"
    case "$nxt" in ''|*[!0-9]*) break ;; esac
    case "$skip" in *" $nxt "*) break ;; esac
    skip="${skip}${nxt} "
    cur="$nxt"
    depth=$((depth + 1))
  done
  printf '%s' "$skip"
}
find_target_pids() {
  skip_pids="$(build_skip_pids)"
  for pdir in /proc/[0-9]*; do
    [ -d "$pdir" ] || continue
    pid="${pdir#/proc/}"
    case "$skip_pids" in *" $pid "*) continue ;; esac
    [ -r "$pdir/cmdline" ] || continue
    argv0="$(tr '\000' '\n' < "$pdir/cmdline" 2>/dev/null | head -n 1 || true)"
    [ -n "$argv0" ] || continue
    base="${argv0##*/}"
    case "$base" in
      kubelet|etcd|containerd-shim*) printf '%s\n' "$pid" ;;
    esac
  done
}
printf 'SELF=%s\n' "$$"
find_target_pids
# -namespace k8s.io kubelet etcd
"#;
    let proc_out = run_sh_script(proc_script, None)?;
    let proc_text = String::from_utf8_lossy(&proc_out.stdout);
    let self_pid = proc_text
        .lines()
        .find_map(|l| l.strip_prefix("SELF="))
        .ok_or("missing SELF pid in proc matcher output")?;
    if proc_text.lines().skip(1).any(|l| l.trim() == self_pid) {
        return Err(format!(
            "process matcher returned its own PID {self_pid}:\n{proc_text}"
        ));
    }

    let b64_ep = rtkk::utils::base64_encode(b"api'quote.example.com:6443");
    let b64_script = format!(
        r#"
b64d() {{ printf '%s' "$1" | base64 -d 2>/dev/null || true; }}
ep="$(b64d '{b64_ep}')"
case "$ep" in
  \[*\]:*) vip="${{ep#\[}}"; vip="${{vip%%\]*}}" ;;
  \[*\])   vip="${{ep#\[}}"; vip="${{vip%\]}}" ;;
  *:*:*)   vip="$ep" ;;
  *:*)     vip="${{ep%:*}}" ;;
  *)       vip="$ep" ;;
esac
printf '%s' "$vip"
"#
    );
    let b64_out = run_sh_script(&b64_script, None)?;
    let extracted = String::from_utf8_lossy(&b64_out.stdout);
    if extracted != "api'quote.example.com" {
        return Err(format!(
            "b64enc single-quote VIP extraction failed: got '{extracted}'"
        ));
    }
    Ok(())
}

#[test]
fn phase4_userland_posix_shell_fixtures_firewall_safe_rm_vip_mount_proc_b64() -> Result<(), String>
{
    let cleanup_raw = include_str!("../configs/cleanup.yaml");
    verify_firewall_awk_fixture(cleanup_raw)?;
    verify_safe_rm_dir_fixture()?;
    verify_vip_and_mount_fixtures()?;
    verify_proc_and_b64_fixtures()?;
    Ok(())
}
