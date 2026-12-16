//! Integration tests for pure Daemon `clap` argument parsing (`src/args.rs`), in-memory
//! `X.509` generation/verification, pre-connector inventory `-s` `SSH`/privilege overrides,
//! tilde/duration normalization, and `prep` hostname guards.

use clap::Parser as _;
use rtkk::args::DaemonArgs;
use rtkk::cert::{generate_certificate_in_memory, parse_duration_hours, verify_certificate_pem};
use rtkk::connector::{HostKeyPolicy, TargetConfig};
use rtkk::inventory::{FlatInventory, load_inventory_from_yaml_str};
use rtkk::prep::execute_prep_hosts;
use serde_json::json;
use std::collections::HashMap;

fn ensure(cond: bool, msg: &str) -> Result<(), String> {
    if cond { Ok(()) } else { Err(msg.to_string()) }
}

#[test]
fn daemon_args_parses_flat_root_flags_and_rejects_removed_subcommands() -> Result<(), String> {
    let parsed = DaemonArgs::try_parse_from([
        "rtkk",
        "--listen",
        "0.0.0.0:19912",
        "--data-dir",
        "/var/lib/rtkk",
        "--token-file",
        "/run/secrets/admin.token",
        "--master-key-file",
        "/run/secrets/master.key",
        "-l",
        "/var/log/rtkk.log",
    ])
    .map_err(|e| e.to_string())?;

    ensure(
        parsed.resolved_listen() == "0.0.0.0:19912",
        "resolved_listen must match --listen",
    )?;
    ensure(
        parsed.resolved_data_dir() == std::path::Path::new("/var/lib/rtkk"),
        "resolved_data_dir must match --data-dir",
    )?;
    ensure(
        parsed.resolved_token_file().as_deref()
            == Some(std::path::Path::new("/run/secrets/admin.token")),
        "resolved_token_file must match --token-file",
    )?;
    ensure(
        parsed.resolved_master_key_file().as_deref()
            == Some(std::path::Path::new("/run/secrets/master.key")),
        "resolved_master_key_file must match --master-key-file",
    )?;
    ensure(
        parsed.resolved_log_file().as_deref() == Some("/var/log/rtkk.log"),
        "resolved_log_file must match -l",
    )?;
    ensure(
        parsed.resolved_healthcheck_url().is_none(),
        "healthcheck must default to None",
    )?;

    let hc_default =
        DaemonArgs::try_parse_from(["rtkk", "--listen", "0.0.0.0:29912", "--healthcheck"])
            .map_err(|e| e.to_string())?;
    ensure(
        hc_default.resolved_healthcheck_url().as_deref()
            == Some("http://127.0.0.1:29912/api/v1/health"),
        "default --healthcheck must normalize 0.0.0.0 to 127.0.0.1",
    )?;

    let hc_explicit = DaemonArgs::try_parse_from([
        "rtkk",
        "--healthcheck",
        "http://127.0.0.1:19912/api/v1/health",
    ])
    .map_err(|e| e.to_string())?;
    ensure(
        hc_explicit.resolved_healthcheck_url().as_deref()
            == Some("http://127.0.0.1:19912/api/v1/health"),
        "explicit --healthcheck URL must be preserved",
    )?;

    // Removed v0.0.7 CLI subcommands must fail to parse
    for legacy in ["serve", "run", "prep", "pull-images", "push-images", "cert"] {
        ensure(
            DaemonArgs::try_parse_from(["rtkk", legacy]).is_err(),
            &format!("removed legacy subcommand '{legacy}' must be rejected"),
        )?;
    }
    Ok(())
}

#[test]
fn in_memory_cert_gen_99y_and_1y_verify_chain_and_key_mismatch() -> Result<(), String> {
    let hours_99y = parse_duration_hours("867240h")?;
    let ca = generate_certificate_in_memory("cluster-root-ca", &[], true, hours_99y, None)
        .map_err(|e| e.to_string())?;
    let ca_span_hours = (ca.metadata.not_after_ms - ca.metadata.not_before_ms) / 3_600_000;
    ensure(
        (867_240..=867_242).contains(&ca_span_hours),
        &format!("default CA validity must be ~867240h, got {ca_span_hours}h"),
    )?;

    let hours_1y = parse_duration_hours("1y")?;
    let leaf = generate_certificate_in_memory(
        "kube-apiserver",
        &["127.0.0.1".to_owned(), "kubernetes.default.svc".to_owned()],
        false,
        hours_1y,
        Some((&ca.cert_pem, &ca.key_pem)),
    )
    .map_err(|e| e.to_string())?;
    let leaf_span_hours = (leaf.metadata.not_after_ms - leaf.metadata.not_before_ms) / 3_600_000;
    ensure(
        (8_760..=8_762).contains(&leaf_span_hours),
        &format!("1y leaf span must be ~8760h, got {leaf_span_hours}h"),
    )?;

    verify_certificate_pem(&leaf.cert_pem, Some(&leaf.key_pem), Some(&ca.cert_pem))
        .map_err(|e| e.to_string())?;
    ensure(
        verify_certificate_pem(&leaf.cert_pem, Some(&ca.key_pem), Some(&ca.cert_pem)).is_err(),
        "cert verify with mismatched private key must fail",
    )?;
    Ok(())
}

#[test]
fn set_overrides_apply_before_target_config_construction() -> Result<(), String> {
    let inv_yaml = r#"vars:
  ansible_user: "root"
  ansible_port: 22
  ansible_become: false
hosts:
  worker-01: 10.0.0.71
roles:
  kube_node: [worker-01]
"#;

    let overrides = vec![
        ("ansible_user".to_owned(), "deploy".to_owned()),
        ("ansible_port".to_owned(), "2222".to_owned()),
        ("ansible_become".to_owned(), "true".to_owned()),
        ("ansible_become_method".to_owned(), "su".to_owned()),
        ("ansible_become_user".to_owned(), "secadmin".to_owned()),
        ("ansible_become_pass".to_owned(), "root-secret".to_owned()),
        (
            "ansible_ssh_host_key_checking".to_owned(),
            "accept-new".to_owned(),
        ),
    ];
    let loaded =
        load_inventory_from_yaml_str(inv_yaml, &overrides, None).map_err(|e| e.to_string())?;

    let tc = loaded
        .target_configs
        .get("worker-01")
        .ok_or("missing TargetConfig for worker-01")?;
    let ssh = tc.ssh.as_ref().ok_or("missing SshConfig for worker-01")?;
    ensure(
        ssh.username == "deploy",
        &format!("expected ssh.username='deploy', got '{}'", ssh.username),
    )?;
    ensure(
        ssh.port == Some(2222),
        &format!("expected ssh.port=Some(2222), got {:?}", ssh.port),
    )?;
    ensure(
        ssh.host_key_policy == HostKeyPolicy::AcceptNew,
        "expected HostKeyPolicy::AcceptNew from override",
    )?;

    let priv_cfg = tc
        .privilege
        .as_ref()
        .ok_or("expected PrivilegeConfig from ansible_become=true")?;
    ensure(
        priv_cfg.become_enabled
            && priv_cfg.become_method == rtkk::connector::BecomeMethod::Su
            && priv_cfg.become_user.as_deref() == Some("secadmin")
            && priv_cfg.become_password.as_deref() == Some("root-secret"),
        "expected become_enabled=true, become_method=Su, become_user=secadmin, become_password=root-secret",
    )?;

    // Implicit localhost must never inherit remote cluster become/su escalation from global vars
    let local_inv = r#"vars:
  ansible_user: "jwczjzl"
  ansible_become: true
  ansible_become_method: "su"
  ansible_become_user: "root"
  ansible_become_pass: "123"
hosts:
  master-1: 192.168.26.31
roles:
  kube_control_plane: [master-1]
"#;
    let loaded_local =
        load_inventory_from_yaml_str(local_inv, &[], None).map_err(|e| e.to_string())?;
    let local_tc = loaded_local
        .target_configs
        .get("localhost")
        .ok_or("missing TargetConfig for implicit localhost")?;
    ensure(
        local_tc.privilege.is_none(),
        "implicit localhost must not inherit remote cluster ansible_become/su settings",
    )?;
    let remote_tc = loaded_local
        .target_configs
        .get("master-1")
        .ok_or("missing TargetConfig for master-1")?;
    ensure(
        remote_tc
            .privilege
            .as_ref()
            .is_some_and(|p| p.become_enabled),
        "remote host must still inherit global ansible_become=true",
    )?;

    let bad_overrides = vec![("ansible_become_method".to_owned(), "doas".to_owned())];
    ensure(
        load_inventory_from_yaml_str(inv_yaml, &bad_overrides, None).is_err(),
        "unsupported ansible_become_method must be rejected during inventory loading",
    )?;
    Ok(())
}

#[tokio::test]
async fn prep_hosts_rejects_unsafe_hostnames() -> Result<(), String> {
    let mut bad_host_vars = HashMap::new();
    let mut vars = HashMap::new();
    vars.insert("ip".to_owned(), json!("10.0.0.1"));
    bad_host_vars.insert("bad host\nname".to_owned(), vars);
    let bad_flat = FlatInventory {
        groups: HashMap::new(),
        host_vars: bad_host_vars,
    };
    ensure(
        execute_prep_hosts(
            "cluster://test",
            &bad_flat,
            &HashMap::<String, TargetConfig>::new(),
            false,
        )
        .await
        .is_err(),
        "execute_prep_hosts must reject hostnames containing whitespace/newlines",
    )
}

#[test]
fn tilde_expansion_and_cert_validity_normalization_work_in_memory() -> Result<(), String> {
    let inv_body = r#"vars:
  ansible_user: "ops"
  ansible_ssh_private_key_file: "~/.ssh/rtkk_ed25519"
  ansible_ssh_known_hosts_file: "~/.ssh/custom_known_hosts"
  ansible_become: true
  ansible_become_method: "su"
  ansible_become_pass: "change-me"
  cert_validity: "100y"
hosts:
  m1: 10.0.0.61
roles:
  kube_control_plane: [m1]
"#;
    let loaded = load_inventory_from_yaml_str(inv_body, &[], None).map_err(|e| e.to_string())?;
    let tc = loaded.target_configs.get("m1").ok_or("missing m1 config")?;
    let ssh = tc.ssh.as_ref().ok_or("missing ssh config on m1")?;
    let pkey = ssh.private_key.as_deref().ok_or("missing private_key")?;
    let kh = ssh
        .known_hosts_file
        .as_deref()
        .ok_or("missing known_hosts_file")?;
    ensure(
        !pkey.starts_with('~') && pkey.ends_with("/.ssh/rtkk_ed25519"),
        &format!("expected ~ expanded in private_key, got '{pkey}'"),
    )?;
    ensure(
        !kh.starts_with('~') && kh.ends_with("/.ssh/custom_known_hosts"),
        &format!("expected ~ expanded in known_hosts_file, got '{kh}'"),
    )?;

    let m1_vars = loaded.flat.host_vars.get("m1").ok_or("missing m1 vars")?;
    let hours_str = m1_vars
        .get("cert_validity_hours_str")
        .and_then(serde_json::Value::as_str);
    ensure(
        hours_str == Some("876000h"),
        &format!("expected cert_validity_hours_str == 876000h for 100y, got {hours_str:?}"),
    )?;

    let loaded_365d = load_inventory_from_yaml_str(
        inv_body,
        &[("cert_validity".to_owned(), "365d".to_owned())],
        None,
    )
    .map_err(|e| e.to_string())?;
    let d365_hours = loaded_365d
        .flat
        .host_vars
        .get("m1")
        .and_then(|v| v.get("cert_validity_hours_str"))
        .and_then(serde_json::Value::as_str);
    ensure(
        d365_hours == Some("8760h"),
        &format!("expected 8760h for 365d, got {d365_hours:?}"),
    )?;

    ensure(
        load_inventory_from_yaml_str(
            inv_body,
            &[("cert_validity".to_owned(), "invalid-unit".to_owned())],
            None,
        )
        .is_err(),
        "invalid cert_validity must be rejected during inventory loading",
    )
}
