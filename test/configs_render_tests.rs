//! End-to-end validation and rendering tests for repository `configs/*.yaml` playbooks,
//! `configs/images.yaml`, and all eight `configs/templates/*.gtmpl`
//! manifests across 3-master `HA`, single-node control-plane, and dedicated external `etcd` topologies.

use rtkk::inventory::{FlatInventory, Inventory, resolve_inventory};
use rtkk::playbook::{
    compile_playbook, eval_condition, inject_dynamic_inventory_vars, inject_runtime_vars,
};
use rtkk::template::{json_to_gtmpl, render_template_string};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const TEMPLATE_FILES: [&str; 8] = [
    "kubeadm-config.yaml.gtmpl",
    "kube-vip.yaml.gtmpl",
    "containerd-config.toml.gtmpl",
    "etcd.service.gtmpl",
    "cilium-values.yaml.gtmpl",
    "local-volume.yaml.gtmpl",
    "nodelocaldns.yaml.gtmpl",
    "metrics-server.yaml.gtmpl",
];

const YAML_MANIFEST_TEMPLATES: [&str; 6] = [
    "kubeadm-config.yaml.gtmpl",
    "kube-vip.yaml.gtmpl",
    "cilium-values.yaml.gtmpl",
    "local-volume.yaml.gtmpl",
    "nodelocaldns.yaml.gtmpl",
    "metrics-server.yaml.gtmpl",
];

fn ensure(cond: bool, msg: &str) -> Result<(), String> {
    if cond { Ok(()) } else { Err(msg.to_string()) }
}

fn configs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("configs")
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("test/fixtures")
}

fn read_config_file(rel: &str) -> Result<String, String> {
    let p = configs_dir().join(rel);
    std::fs::read_to_string(&p).map_err(|e| format!("failed to read {}: {e}", p.display()))
}

fn load_base_inventory() -> Result<Inventory, String> {
    let fixture_path = fixtures_dir().join("inventory-ha-sample.yaml");
    let raw = std::fs::read_to_string(&fixture_path)
        .map_err(|e| format!("failed to read {}: {e}", fixture_path.display()))?;
    serde_yml::from_str(&raw)
        .map_err(|e| format!("failed to parse test/fixtures/inventory-ha-sample.yaml: {e}"))
}

fn finalize_flat_inventory(inv: &Inventory) -> Result<FlatInventory, String> {
    let mut flat = resolve_inventory(inv)?;
    inject_dynamic_inventory_vars(&flat.groups, &mut flat.host_vars);
    inject_runtime_vars(&mut flat.host_vars, "configs/inventory.yaml");
    Ok(flat)
}

fn host_context_json(flat: &FlatInventory, host: &str) -> Result<Value, String> {
    let vars = flat
        .host_vars
        .get(host)
        .ok_or_else(|| format!("missing host '{host}' in resolved inventory"))?;
    serde_json::to_value(vars).map_err(|e| e.to_string())
}

fn render_config_template(rel_path: &str, host_vars: &Value) -> Result<String, String> {
    let src = read_config_file(rel_path)?;
    let ctx = json_to_gtmpl(host_vars);
    let rendered = render_template_string(&src, &ctx)
        .map_err(|e| format!("failed to render {rel_path}: {e}"))?;
    ensure(
        !rendered.contains("<no value>"),
        &format!("{rel_path} rendered '<no value>' placeholder"),
    )?;
    ensure(
        !rendered.contains("{{"),
        &format!("{rel_path} left unrendered '{{{{' delimiter"),
    )?;
    Ok(rendered)
}

fn parse_multi_doc_yaml(label: &str, rendered: &str) -> Result<Vec<Value>, String> {
    let mut docs = Vec::new();
    let mut current = String::new();
    for line in rendered.lines() {
        if line.trim_end() == "---" {
            if !current.trim().is_empty() {
                let val: Value = serde_yml::from_str(&current)
                    .map_err(|e| format!("{label}: multi-document YAML syntax error: {e}"))?;
                if !val.is_null() {
                    docs.push(val);
                }
            }
            current.clear();
        } else {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.trim().is_empty() {
        let val: Value = serde_yml::from_str(&current)
            .map_err(|e| format!("{label}: multi-document YAML syntax error: {e}"))?;
        if !val.is_null() {
            docs.push(val);
        }
    }
    ensure(
        !docs.is_empty(),
        &format!("{label}: expected at least one non-null YAML document"),
    )?;
    Ok(docs)
}

fn render_and_validate_all_templates(
    flat: &FlatInventory,
    cp_host: &str,
    etcd_host: &str,
) -> Result<HashMap<String, String>, String> {
    let cp_vars = host_context_json(flat, cp_host)?;
    let etcd_vars = host_context_json(flat, etcd_host)?;

    let images_rendered = render_config_template("images.yaml", &cp_vars)?;
    let images_doc: Value = serde_yml::from_str(&images_rendered)
        .map_err(|e| format!("rendered images.yaml invalid YAML: {e}"))?;
    let items = images_doc
        .get("images")
        .and_then(Value::as_array)
        .ok_or("images.yaml must contain images sequence")?;
    ensure(
        items.len() >= 10,
        "images.yaml should define all core cluster images",
    )?;

    let mut rendered_map = HashMap::new();
    for tmpl in TEMPLATE_FILES {
        let vars = if tmpl == "etcd.service.gtmpl" {
            &etcd_vars
        } else {
            &cp_vars
        };
        let out = render_config_template(&format!("templates/{tmpl}"), vars)?;
        rendered_map.insert(tmpl.to_string(), out);
    }

    for yaml_tmpl in YAML_MANIFEST_TEMPLATES {
        let body = rendered_map
            .get(yaml_tmpl)
            .ok_or_else(|| format!("missing rendered {yaml_tmpl}"))?;
        parse_multi_doc_yaml(yaml_tmpl, body)?;
    }
    Ok(rendered_map)
}

fn find_cilium_operator_replicas(cilium_docs: &[Value]) -> Result<u64, String> {
    let doc = cilium_docs
        .first()
        .ok_or("cilium-values.yaml must contain a root YAML mapping")?;
    doc.get("operator")
        .and_then(|op| op.get("replicas"))
        .and_then(Value::as_u64)
        .ok_or_else(|| "cilium-values.yaml missing integer operator.replicas".into())
}

#[test]
fn all_real_playbooks_compile_cleanly() -> Result<(), String> {
    let base = configs_dir();
    for name in ["download.yaml", "cleanup.yaml", "deploy.yaml"] {
        let pb = compile_playbook(&base.join(name))
            .map_err(|e| format!("compile_playbook failed for configs/{name}: {e}"))?;
        ensure(
            !pb.0.is_empty(),
            &format!("configs/{name} compiled to zero plays"),
        )?;
    }
    Ok(())
}

#[test]
fn render_ha_3master_3worker_topology_and_verify_defaults() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let rendered = render_and_validate_all_templates(&flat, "c23-p61", "c23-p61")?;

    let containerd_toml = rendered
        .get("containerd-config.toml.gtmpl")
        .ok_or("missing containerd render")?;
    ensure(
        containerd_toml.contains("version = 3")
            && containerd_toml.contains("sandbox = \"10.0.0.10/rtkk/pause:3.10.2\"")
            && containerd_toml.contains("SystemdCgroup = true"),
        "containerd-config.toml must render v3 private pause image and SystemdCgroup = true",
    )?;

    let cilium_yaml = rendered
        .get("cilium-values.yaml.gtmpl")
        .ok_or("missing cilium-values render")?;
    let cilium_docs = parse_multi_doc_yaml("cilium-ha", cilium_yaml)?;
    let replicas = find_cilium_operator_replicas(&cilium_docs)?;
    ensure(
        replicas == 2,
        &format!("HA 6-node cluster should run 2 cilium-operator replicas, got {replicas}"),
    )?;
    ensure(
        cilium_yaml.contains("override: \"10.0.0.10/rtkk/cilium:v1.20.5\"")
            && cilium_yaml.contains("override: \"10.0.0.10/rtkk/operator-generic:v1.20.5\""),
        "cilium-values.yaml must point cilium and operator-generic overrides to private registry",
    )?;

    let kubeadm_yaml = rendered
        .get("kubeadm-config.yaml.gtmpl")
        .ok_or("missing kubeadm render")?;
    verify_kubeadm_validity_and_openebs_analytics(
        kubeadm_yaml,
        rendered
            .get("local-volume.yaml.gtmpl")
            .ok_or("missing local-volume render")?,
        &flat,
    )
}

fn verify_kubeadm_validity_and_openebs_analytics(
    default_kubeadm_yaml: &str,
    local_vol_yaml: &str,
    flat: &FlatInventory,
) -> Result<(), String> {
    let docs_default = parse_multi_doc_yaml("kubeadm-default", default_kubeadm_yaml)?;
    check_cluster_config_cert_validity(&docs_default, "867240h")?;
    let dns_tag = docs_default
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("ClusterConfiguration"))
        .and_then(|d| d.get("dns"))
        .and_then(|dns| dns.get("imageTag"))
        .and_then(Value::as_str);
    ensure(
        dns_tag == Some("v1.14.6"),
        &format!("expected ClusterConfiguration.dns.imageTag == \"v1.14.6\", got {dns_tag:?}"),
    )?;

    let mut vars_unset = host_context_json(flat, "c23-p61")?;
    if let Some(obj) = vars_unset.as_object_mut() {
        obj.remove("cert_validity");
    }
    let rendered_fallback =
        render_config_template("templates/kubeadm-config.yaml.gtmpl", &vars_unset)?;
    let docs_fallback = parse_multi_doc_yaml("kubeadm-fallback", &rendered_fallback)?;
    check_cluster_config_cert_validity(&docs_fallback, "867240h")?;

    let mut vars_1y = host_context_json(flat, "c23-p61")?;
    if let Some(obj) = vars_1y.as_object_mut() {
        obj.insert("cert_validity".to_string(), json!("8760h"));
    }
    let rendered_1y = render_config_template("templates/kubeadm-config.yaml.gtmpl", &vars_1y)?;
    let docs_1y = parse_multi_doc_yaml("kubeadm-1y", &rendered_1y)?;
    check_cluster_config_cert_validity(&docs_1y, "8760h")?;

    let lv_docs = parse_multi_doc_yaml("local-volume", local_vol_yaml)?;
    verify_openebs_analytics_disabled(&lv_docs)
}

fn check_cluster_config_cert_validity(docs: &[Value], expected: &str) -> Result<(), String> {
    let cluster_cfg = docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("ClusterConfiguration"))
        .ok_or("ClusterConfiguration missing in kubeadm-config.yaml")?;
    let cert_period = cluster_cfg
        .get("certificateValidityPeriod")
        .and_then(Value::as_str);
    let ca_period = cluster_cfg
        .get("caCertificateValidityPeriod")
        .and_then(Value::as_str);
    ensure(
        cert_period == Some(expected) && ca_period == Some(expected),
        &format!(
            "expected certificateValidityPeriod & caCertificateValidityPeriod == {expected}, got {cert_period:?} / {ca_period:?}"
        ),
    )
}

fn verify_openebs_analytics_disabled(lv_docs: &[Value]) -> Result<(), String> {
    let deploy = lv_docs
        .iter()
        .find(|d| {
            d.get("kind").and_then(Value::as_str) == Some("Deployment")
                && d.get("metadata")
                    .and_then(|m| m.get("name"))
                    .and_then(Value::as_str)
                    == Some("openebs-localpv-provisioner")
        })
        .ok_or("openebs-localpv-provisioner Deployment missing")?;
    let envs = deploy
        .get("spec")
        .and_then(|s| s.get("template"))
        .and_then(|t| t.get("spec"))
        .and_then(|s| s.get("containers"))
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("env"))
        .and_then(Value::as_array)
        .ok_or("openebs container env list missing")?;
    let analytics = envs
        .iter()
        .find(|e| e.get("name").and_then(Value::as_str) == Some("OPENEBS_IO_ENABLE_ANALYTICS"))
        .and_then(|e| e.get("value"))
        .and_then(Value::as_str);
    ensure(
        analytics == Some("false"),
        &format!("OPENEBS_IO_ENABLE_ANALYTICS must be \"false\", got {analytics:?}"),
    )
}

#[test]
fn render_single_node_control_plane_only_topology_sets_cilium_operator_replicas_1()
-> Result<(), String> {
    let mut inv = load_base_inventory()?;
    let mut single_hosts = HashMap::new();
    single_hosts.insert("c23-p61".to_string(), json!("10.0.0.61"));
    inv.hosts = Some(single_hosts);

    let mut roles = HashMap::new();
    roles.insert(
        "kube_control_plane".to_string(),
        vec!["c23-p61".to_string()],
    );
    roles.insert("kube_node".to_string(), Vec::new());
    roles.insert("etcd".to_string(), vec!["c23-p61".to_string()]);
    roles.insert(
        "k8s_cluster".to_string(),
        vec!["kube_control_plane".to_string(), "kube_node".to_string()],
    );
    inv.roles = Some(roles);

    let flat = finalize_flat_inventory(&inv)?;
    let rendered = render_and_validate_all_templates(&flat, "c23-p61", "c23-p61")?;
    let cilium_yaml = rendered
        .get("cilium-values.yaml.gtmpl")
        .ok_or("missing single-node cilium-values render")?;
    let cilium_docs = parse_multi_doc_yaml("cilium-single-node", cilium_yaml)?;
    let replicas = find_cilium_operator_replicas(&cilium_docs)?;
    ensure(
        replicas == 1,
        &format!(
            "single-node control-plane-only topology (kube_node: []) must set cilium-operator replicas: 1, got {replicas}"
        ),
    )?;
    Ok(())
}

#[test]
fn render_cilium_with_dynamic_pki_registers_secrets_without_static_keys() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let base_vars = host_context_json(&flat, "c23-p61")?;

    let fallback_yaml = render_config_template("templates/cilium-values.yaml.gtmpl", &base_vars)?;
    let fallback_docs = parse_multi_doc_yaml("cilium-auto-tls", &fallback_yaml)?;
    let auto_enabled = fallback_docs
        .first()
        .and_then(|d| d.get("hubble"))
        .and_then(|h| h.get("tls"))
        .and_then(|t| t.get("auto"))
        .and_then(|a| a.get("enabled"))
        .and_then(Value::as_bool);
    ensure(
        auto_enabled == Some(true),
        "cilium-values.yaml without pre-generated PKI should enable hubble.tls.auto",
    )?;

    let mut vars = base_vars;
    if let Some(obj) = vars.as_object_mut() {
        obj.insert("cilium_ca_crt".to_string(), json!({ "stdout": "Y2EtY3J0" }));
        obj.insert("cilium_ca_key".to_string(), json!({ "stdout": "Y2Eta2V5" }));
        obj.insert(
            "hubble_tls_crt".to_string(),
            json!({ "stdout": "dGxzLWNydA==" }),
        );
        obj.insert(
            "hubble_tls_key".to_string(),
            json!({ "stdout": "dGxzLWtleQ==" }),
        );
    }
    let cilium_yaml = render_config_template("templates/cilium-values.yaml.gtmpl", &vars)?;
    let docs = parse_multi_doc_yaml("cilium-dynamic-pki", &cilium_yaml)?;
    let root = docs.first().ok_or("missing cilium-values root doc")?;
    let auto_disabled = root
        .get("hubble")
        .and_then(|h| h.get("tls"))
        .and_then(|t| t.get("auto"))
        .and_then(|a| a.get("enabled"))
        .and_then(Value::as_bool);
    let ca_crt = root
        .get("tls")
        .and_then(|t| t.get("ca"))
        .and_then(|ca| ca.get("cert"))
        .and_then(Value::as_str);
    let srv_crt = root
        .get("hubble")
        .and_then(|h| h.get("tls"))
        .and_then(|t| t.get("server"))
        .and_then(|s| s.get("cert"))
        .and_then(Value::as_str);
    ensure(
        auto_disabled == Some(false)
            && ca_crt == Some("Y2EtY3J0")
            && srv_crt == Some("dGxzLWNydA=="),
        "dynamic PKI variables must populate tls.ca and hubble.tls.server with auto.enabled=false",
    )
}

#[test]
fn render_external_dedicated_etcd_topology_points_endpoints_to_dedicated_etcd_ips()
-> Result<(), String> {
    let mut inv = load_base_inventory()?;
    let hosts_map = inv.hosts.get_or_insert_with(HashMap::new);
    hosts_map.insert("etcd-1".to_string(), json!("10.0.0.81"));
    hosts_map.insert("etcd-2".to_string(), json!("10.0.0.82"));
    hosts_map.insert("etcd-3".to_string(), json!("10.0.0.83"));
    let roles_map = inv.roles.get_or_insert_with(HashMap::new);
    roles_map.insert(
        "etcd".to_string(),
        vec![
            "etcd-1".to_string(),
            "etcd-2".to_string(),
            "etcd-3".to_string(),
        ],
    );

    let flat = finalize_flat_inventory(&inv)?;
    let rendered = render_and_validate_all_templates(&flat, "c23-p61", "etcd-1")?;

    let kubeadm_yaml = rendered
        .get("kubeadm-config.yaml.gtmpl")
        .ok_or("missing kubeadm render")?;
    let docs = parse_multi_doc_yaml("kubeadm-ext-etcd", kubeadm_yaml)?;
    let cluster_cfg = docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("ClusterConfiguration"))
        .ok_or("ClusterConfiguration missing")?;
    let endpoints: Vec<&str> = cluster_cfg
        .get("etcd")
        .and_then(|e| e.get("external"))
        .and_then(|ex| ex.get("endpoints"))
        .and_then(Value::as_array)
        .ok_or("etcd.external.endpoints missing")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    ensure(
        endpoints
            == vec![
                "https://10.0.0.81:2379",
                "https://10.0.0.82:2379",
                "https://10.0.0.83:2379",
            ],
        &format!("expected dedicated etcd IPs in kubeadm-config, got {endpoints:?}"),
    )?;

    let etcd_unit = rendered
        .get("etcd.service.gtmpl")
        .ok_or("missing etcd.service render")?;
    ensure(
        etcd_unit.contains(
            "--initial-cluster=etcd-1=https://10.0.0.81:2380,etcd-2=https://10.0.0.82:2380,etcd-3=https://10.0.0.83:2380"
        ),
        "etcd.service must target dedicated etcd peer endpoints",
    )?;
    Ok(())
}

fn render_containerd_for_version(
    base_vars: &Value,
    version: Option<&str>,
) -> Result<String, String> {
    let mut vars = base_vars.clone();
    if let Some(obj) = vars.as_object_mut() {
        if let Some(v) = version {
            obj.insert("containerd_version".to_string(), json!(v));
        } else {
            obj.remove("containerd_version");
        }
    }
    render_config_template("templates/containerd-config.toml.gtmpl", &vars)
}

const EXPECTED_CONTAINERD_V2: &str = "\
version = 2
[plugins]
  [plugins.\"io.containerd.grpc.v1.cri\"]
    sandbox_image = \"10.0.0.10/rtkk/pause:3.10.2\"
    [plugins.\"io.containerd.grpc.v1.cri\".cni]
      bin_dir = \"/opt/cni/bin\"
      conf_dir = \"/etc/cni/net.d\"
    [plugins.\"io.containerd.grpc.v1.cri\".containerd]
      snapshotter = \"overlayfs\"
      default_runtime_name = \"runc\"
      [plugins.\"io.containerd.grpc.v1.cri\".containerd.runtimes]
        [plugins.\"io.containerd.grpc.v1.cri\".containerd.runtimes.runc]
          runtime_type = \"io.containerd.runc.v2\"
          [plugins.\"io.containerd.grpc.v1.cri\".containerd.runtimes.runc.options]
            SystemdCgroup = true
    [plugins.\"io.containerd.grpc.v1.cri\".registry]
      config_path = \"/etc/containerd/certs.d\"
";

const EXPECTED_CONTAINERD_V3_2_0: &str = "\
version = 3
[plugins]
  [plugins.\"io.containerd.cri.v1.images\"]
    snapshotter = \"overlayfs\"
    [plugins.\"io.containerd.cri.v1.images\".pinned_images]
      sandbox = \"10.0.0.10/rtkk/pause:3.10.2\"
    [plugins.\"io.containerd.cri.v1.images\".registry]
      config_path = \"/etc/containerd/certs.d\"
  [plugins.\"io.containerd.cri.v1.runtime\"]
    [plugins.\"io.containerd.cri.v1.runtime\".cni]
      bin_dir = \"/opt/cni/bin\"
      conf_dir = \"/etc/cni/net.d\"
    [plugins.\"io.containerd.cri.v1.runtime\".containerd]
      default_runtime_name = \"runc\"
      [plugins.\"io.containerd.cri.v1.runtime\".containerd.runtimes]
        [plugins.\"io.containerd.cri.v1.runtime\".containerd.runtimes.runc]
          runtime_type = \"io.containerd.runc.v2\"
          [plugins.\"io.containerd.cri.v1.runtime\".containerd.runtimes.runc.options]
            SystemdCgroup = true
  [plugins.\"io.containerd.transfer.v1.local\"]
    config_path = \"/etc/containerd/certs.d\"
";

const EXPECTED_CONTAINERD_V3_2_1_PLUS: &str = "\
version = 3
[plugins]
  [plugins.\"io.containerd.cri.v1.images\"]
    snapshotter = \"overlayfs\"
    [plugins.\"io.containerd.cri.v1.images\".pinned_images]
      sandbox = \"10.0.0.10/rtkk/pause:3.10.2\"
    [plugins.\"io.containerd.cri.v1.images\".registry]
      config_path = \"/etc/containerd/certs.d\"
  [plugins.\"io.containerd.cri.v1.runtime\"]
    [plugins.\"io.containerd.cri.v1.runtime\".cni]
      bin_dirs = [\"/opt/cni/bin\"]
      conf_dir = \"/etc/cni/net.d\"
    [plugins.\"io.containerd.cri.v1.runtime\".containerd]
      default_runtime_name = \"runc\"
      [plugins.\"io.containerd.cri.v1.runtime\".containerd.runtimes]
        [plugins.\"io.containerd.cri.v1.runtime\".containerd.runtimes.runc]
          runtime_type = \"io.containerd.runc.v2\"
          [plugins.\"io.containerd.cri.v1.runtime\".containerd.runtimes.runc.options]
            SystemdCgroup = true
  [plugins.\"io.containerd.transfer.v1.local\"]
    config_path = \"/etc/containerd/certs.d\"
";

#[test]
fn render_containerd_config_auto_switches_between_v2_and_v3_across_versions() -> Result<(), String>
{
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let base_vars = host_context_json(&flat, "c23-p61")?;

    for v1 in ["1.7.32", "v1.7.32", "1.7.32-rc.1"] {
        let out = render_containerd_for_version(&base_vars, Some(v1))?;
        ensure(
            out == EXPECTED_CONTAINERD_V2,
            &format!("unexpected Containerd 1.x TOML for {v1}:\n{out}"),
        )?;
    }

    for v2_0 in ["2.0.0", "2.0.5", "v2.0.5", "2.0.0-rc.3"] {
        let out = render_containerd_for_version(&base_vars, Some(v2_0))?;
        ensure(
            out == EXPECTED_CONTAINERD_V3_2_0,
            &format!("unexpected Containerd 2.0.x TOML for {v2_0}:\n{out}"),
        )?;
    }

    for v2_1_plus in [
        None,
        Some("2.1.0"),
        Some("2.2.0"),
        Some("v2.2.0"),
        Some("2.4.2"),
        Some("v2.4.2-rc.1"),
    ] {
        let out = render_containerd_for_version(&base_vars, v2_1_plus)?;
        ensure(
            out == EXPECTED_CONTAINERD_V3_2_1_PLUS,
            &format!("unexpected Containerd 2.1+ TOML for {v2_1_plus:?}:\n{out}"),
        )?;
    }
    Ok(())
}

#[test]
fn download_playbook_normalizes_containerd_version_with_or_without_v_prefix() -> Result<(), String>
{
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let base_vars = host_context_json(&flat, "c23-p61")?;

    for (raw_ver, clean_ver) in [
        ("1.7.32", "1.7.32"),
        ("v1.7.32", "1.7.32"),
        ("2.4.2", "2.4.2"),
        ("v2.4.2", "2.4.2"),
        ("V2.4.2", "2.4.2"),
    ] {
        let mut vars = base_vars.clone();
        if let Some(obj) = vars.as_object_mut() {
            obj.insert("containerd_version".to_string(), json!(raw_ver));
        }
        let rendered = render_config_template("download.yaml", &vars)?;
        let expected_url = format!(
            "https://github.com/containerd/containerd/releases/download/v{clean_ver}/containerd-{clean_ver}-linux-amd64.tar.gz"
        );
        ensure(
            rendered.contains(&expected_url),
            &format!("download.yaml for '{raw_ver}' did not contain '{expected_url}':\n{rendered}"),
        )?;
        ensure(
            !rendered.contains("/vv"),
            &format!("download.yaml for '{raw_ver}' rendered duplicate 'vv' tag prefix"),
        )?;
    }
    Ok(())
}

#[test]
fn images_yaml_supports_optional_cni_addons_and_extra_images() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let base_vars = host_context_json(&flat, "c23-p61")?;

    let mut minimal_vars = base_vars.clone();
    if let Some(obj) = minimal_vars.as_object_mut() {
        obj.insert("cni_plugin".to_string(), json!("none"));
        obj.insert(
            "addons".to_string(),
            json!({ "nodelocaldns": false, "openebs_localpv": false }),
        );
    }
    let minimal_rendered = render_config_template("images.yaml", &minimal_vars)?;
    let minimal_doc: Value = serde_yml::from_str(&minimal_rendered).map_err(|e| e.to_string())?;
    let minimal_items = minimal_doc
        .get("images")
        .and_then(Value::as_array)
        .ok_or("missing images array")?;
    ensure(
        minimal_items.len() == 7,
        &format!(
            "expected 7 core images when CNI & addons disabled, got {}",
            minimal_items.len()
        ),
    )?;
    ensure(
        !minimal_rendered.contains("cilium")
            && !minimal_rendered.contains("provisioner-localpv")
            && !minimal_rendered.contains("k8s-dns-node-cache"),
        "disabled CNI and addons must be omitted from rendered images.yaml",
    )?;

    let mut custom_vars = base_vars;
    if let Some(obj) = custom_vars.as_object_mut() {
        obj.insert("cni_plugin".to_string(), json!("custom"));
        obj.insert(
            "extra_images".to_string(),
            json!([{
                "name": "calico-node",
                "source": "quay.io/calico/node:v3.30.0",
                "target": "10.0.0.10/rtkk/calico-node:v3.30.0"
            }]),
        );
    }
    let custom_rendered = render_config_template("images.yaml", &custom_vars)?;
    ensure(
        !custom_rendered.contains("quay.io/cilium/cilium")
            && custom_rendered.contains("quay.io/calico/node:v3.30.0"),
        "custom CNI mode with extra_images must replace Cilium with custom image entries",
    )
}

#[test]
fn deploy_playbook_compiles_pluggable_addon_roles_and_evaluates_conditions() -> Result<(), String> {
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let addons_play =
        pb.0.iter()
            .find(|p| {
                p.name
                    .as_deref()
                    .is_some_and(|n| n.contains("Pluggable CNI"))
            })
            .ok_or("missing Pluggable CNI play in deploy.yaml")?;
    let role_blocks = addons_play
        .tasks
        .as_ref()
        .ok_or("Pluggable CNI play missing compiled role tasks")?;
    ensure(
        role_blocks.len() == 9,
        &format!(
            "expected 5 compiled addon role blocks + 4 CoreDNS HA tasks = 9 items, got {}",
            role_blocks.len()
        ),
    )?;

    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let cp1 = host_context_json(&flat, "c23-p61")?;
    let cp2 = host_context_json(&flat, "c23-p62")?;

    let cilium_when = role_blocks
        .first()
        .and_then(|t| t.when.as_ref())
        .ok_or("missing cni-cilium role condition")?;
    let openebs_when = role_blocks
        .get(1)
        .and_then(|t| t.when.as_ref())
        .ok_or("missing addon-openebs role condition")?;
    let metrics_when = role_blocks
        .get(3)
        .and_then(|t| t.when.as_ref())
        .ok_or("missing addon-metrics-server role condition")?;
    let custom_when = role_blocks
        .get(4)
        .and_then(|t| t.when.as_ref())
        .ok_or("missing custom-manifests role condition")?;

    ensure(
        eval_condition(cilium_when, &cp1)? && !eval_condition(cilium_when, &cp2)?,
        "cni-cilium must run on first_control_plane only by default",
    )?;
    ensure(
        eval_condition(openebs_when, &cp1)?
            && !eval_condition(metrics_when, &cp1)?
            && !eval_condition(custom_when, &cp1)?,
        "default inventory must enable openebs and skip disabled metrics_server & empty custom_manifests",
    )?;

    let mut bare_cp1 = cp1;
    if let Some(obj) = bare_cp1.as_object_mut() {
        obj.insert("cni_plugin".to_string(), json!("none"));
        obj.insert(
            "addons".to_string(),
            json!({ "openebs_localpv": false, "metrics_server": true }),
        );
        obj.insert(
            "custom_manifests".to_string(),
            json!(["templates/local-volume.yaml.gtmpl"]),
        );
    }
    ensure(
        !eval_condition(cilium_when, &bare_cp1)?
            && !eval_condition(openebs_when, &bare_cp1)?
            && eval_condition(metrics_when, &bare_cp1)?
            && eval_condition(custom_when, &bare_cp1)?,
        "toggling cni_plugin=none, openebs_localpv=false, metrics_server=true, and custom_manifests must flip role conditions",
    )
}

#[test]
fn deploy_hosts_sync_task_preserves_existing_prep_hosts_block() -> Result<(), String> {
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play1 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 1")))
            .ok_or("missing Play 1 in deploy.yaml")?;
    let hosts_task = play1
        .tasks
        .as_ref()
        .and_then(|tasks| {
            tasks
                .iter()
                .find(|t| t.name.as_deref().is_some_and(|n| n.contains("/etc/hosts")))
        })
        .ok_or("missing /etc/hosts task in Play 1")?;
    let raw_script = hosts_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("expected shell string on /etc/hosts task")?;

    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let mut cp1 = host_context_json(&flat, "c23-p61")?;
    let mut hostvars_map = serde_json::Map::new();
    for (h, hv) in &flat.host_vars {
        let val = serde_json::to_value(hv).map_err(|e| e.to_string())?;
        hostvars_map.insert(h.clone(), val);
    }
    if let Some(obj) = cp1.as_object_mut() {
        obj.insert("hostvars".to_string(), Value::Object(hostvars_map));
    }

    let rendered = render_template_string(raw_script, &json_to_gtmpl(&cp1))?;
    let tmp_hosts = std::env::temp_dir().join(format!("rtkk_hosts_guard_{}", std::process::id()));
    let sandbox_script = rendered
        .replace("/etc/hosts", &tmp_hosts.to_string_lossy())
        .replace(
            "/tmp/.rtkk_deploy_hosts",
            &format!("{}.tmp", tmp_hosts.display()),
        );

    let prepared = "127.0.0.1 localhost\n# RTKK HOSTS START\n10.0.0.61 c23-p61 os-host-p61\n# RTKK HOSTS END\n";
    std::fs::write(&tmp_hosts, prepared).map_err(|e| e.to_string())?;
    let out1 = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(&sandbox_script)
        .output()
        .map_err(|e| e.to_string())?;
    let after_prepared = std::fs::read_to_string(&tmp_hosts).map_err(|e| e.to_string())?;
    ensure(
        out1.status.success() && after_prepared.contains("os-host-p61"),
        "deploy.yaml must preserve OS hostname entries written by `rtkk prep hosts`",
    )?;

    std::fs::write(&tmp_hosts, "127.0.0.1 localhost\n").map_err(|e| e.to_string())?;
    let out2 = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(&sandbox_script)
        .output()
        .map_err(|e| e.to_string())?;
    let after_bare = std::fs::read_to_string(&tmp_hosts).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&tmp_hosts);
    ensure(
        out2.status.success() && after_bare.contains("10.0.0.61 c23-p61"),
        "deploy.yaml must populate fallback /etc/hosts block when prep hosts has not run",
    )
}

fn check_posix_sh_syntax(label: &str, script: &str) -> Result<(), String> {
    let out = std::process::Command::new("/bin/sh")
        .arg("-n")
        .arg("-c")
        .arg(script)
        .output()
        .map_err(|e| format!("{label}: failed to spawn /bin/sh -n: {e}"))?;
    ensure(
        out.status.success(),
        &format!(
            "{label}: /bin/sh -n syntax check failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

fn merge_task_role_defaults(base_vars: &Value, task: &rtkk::tasks::Task) -> Value {
    let mut merged = base_vars.clone();
    if let Some(defaults) = task.role_defaults.as_ref()
        && let Some(obj) = merged.as_object_mut()
    {
        for (k, v) in defaults {
            if !obj.contains_key(k) {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    merged
}

#[test]
fn debian13_preflight_role_propagates_defaults_validates_shell_and_conditions() -> Result<(), String>
{
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play1 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 1")))
            .ok_or("missing Play 1 in deploy.yaml")?;
    let tasks = play1.tasks.as_ref().ok_or("Play 1 has no tasks")?;

    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let mut hostvars_map = serde_json::Map::new();
    for (h, hv) in &flat.host_vars {
        hostvars_map.insert(
            h.clone(),
            serde_json::to_value(hv).map_err(|e| e.to_string())?,
        );
    }
    let mut cp_base = host_context_json(&flat, "c23-p61")?;
    let worker_base = host_context_json(&flat, "c23-p64")?;
    if let Some(obj) = cp_base.as_object_mut() {
        obj.insert("hostvars".to_string(), Value::Object(hostvars_map));
        obj.insert(
            "remaining_deb_pkgs".to_string(),
            json!({ "stdout": "conntrack ipset" }),
        );
    }

    for task in tasks {
        let name = task.name.as_deref().unwrap_or("unnamed");
        let vars = merge_task_role_defaults(&cp_base, task);
        if let Some(raw_shell) = task.shell.as_ref().and_then(Value::as_str) {
            let rendered = render_template_string(raw_shell, &json_to_gtmpl(&vars))?;
            ensure(
                !rendered.contains("<no value>") && !rendered.contains("{{"),
                &format!("Play 1 task '{name}' rendered incomplete template:\n{rendered}"),
            )?;
            check_posix_sh_syntax(name, &rendered)?;
        }
    }

    verify_debian13_preflight_conditions(tasks, &cp_base, &worker_base)?;

    let dl_pb = compile_playbook(&configs_dir().join("download.yaml"))?;
    let dl_tasks = dl_pb
        .0
        .first()
        .and_then(|p| p.tasks.as_ref())
        .ok_or("download.yaml missing tasks")?;
    let deb_cache_task = dl_tasks
        .iter()
        .find(|t| t.name.as_deref().is_some_and(|n| n.contains(".deb")))
        .ok_or("missing .deb cache task in download.yaml")?;
    let deb_script = deb_cache_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("expected shell on .deb cache task")?;
    let rendered_dl = render_template_string(deb_script, &json_to_gtmpl(&cp_base))?;
    check_posix_sh_syntax("download.yaml .deb cache", &rendered_dl)
}

fn verify_debian13_preflight_conditions(
    tasks: &[rtkk::tasks::Task],
    cp_base: &Value,
    worker_base: &Value,
) -> Result<(), String> {
    let vip_task = tasks
        .iter()
        .find(|t| t.name.as_deref().is_some_and(|n| n.contains("kube-vip")))
        .ok_or("missing kube-vip interface check task")?;
    let vip_when = vip_task.when.as_ref().ok_or("missing when on vip check")?;
    ensure(
        eval_condition(vip_when, cp_base)? && !eval_condition(vip_when, worker_base)?,
        "kube-vip interface check must run on control plane nodes only",
    )?;

    let detect_task = tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Detect missing"))
        })
        .ok_or("missing Detect missing packages task")?;
    let mut with_extra = merge_task_role_defaults(cp_base, detect_task);
    if let Some(obj) = with_extra.as_object_mut() {
        obj.insert("extra_apt_packages".to_string(), json!(["chrony"]));
    }
    let detect_shell = detect_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing shell on detect_task")?;
    let detect_rendered = render_template_string(detect_shell, &json_to_gtmpl(&with_extra))?;
    ensure(
        detect_rendered.contains("'conntrack'")
            && detect_rendered.contains("'iptables'")
            && detect_rendered.contains("'chrony'"),
        "Detect missing packages script must combine role defaults and extra_apt_packages",
    )?;

    let apt_task = tasks
        .iter()
        .find(|t| t.name.as_deref().is_some_and(|n| n.contains("via apt-get")))
        .ok_or("missing apt-get install task")?;
    let apt_when = apt_task.when.as_ref().ok_or("missing when on apt_task")?;
    let base_vars = merge_task_role_defaults(worker_base, apt_task);
    ensure(
        !eval_condition(apt_when, &base_vars)?,
        "apt-get task must skip safely when missing_deb_pkgs is unset",
    )?;

    let mut clean_node = base_vars.clone();
    if let Some(obj) = clean_node.as_object_mut() {
        obj.insert("missing_deb_pkgs".to_string(), json!({ "stdout": "" }));
    }
    ensure(
        !eval_condition(apt_when, &clean_node)?,
        "apt-get task must skip when missing_deb_pkgs.stdout is empty",
    )?;

    let mut missing_node = base_vars;
    if let Some(obj) = missing_node.as_object_mut() {
        obj.insert(
            "missing_deb_pkgs".to_string(),
            json!({ "stdout": "conntrack" }),
        );
        obj.insert(
            "remaining_deb_pkgs".to_string(),
            json!({ "stdout": "conntrack" }),
        );
    }
    ensure(
        eval_condition(apt_when, &missing_node)?,
        "apt-get task must run when packages remain missing and auto_install_apt_deps is true",
    )?;
    if let Some(obj) = missing_node.as_object_mut() {
        obj.insert("auto_install_apt_deps".to_string(), json!(false));
    }
    ensure(
        !eval_condition(apt_when, &missing_node)?,
        "apt-get task must skip when auto_install_apt_deps is false",
    )
}

#[test]
fn public_registries_hijack_hosts_toml() -> Result<(), String> {
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let mut copy_tmpl: Option<String> = None;
    for play in &pb.0 {
        if let Some(ref tasks) = play.tasks {
            for t in tasks {
                if t.name
                    .as_deref()
                    .is_some_and(|n| n.contains("hosts.toml for public registries"))
                    && let Some(ref c) = t.copy
                    && let Some(s) = c.get("content").and_then(Value::as_str)
                {
                    copy_tmpl = Some(s.to_string());
                }
            }
        }
    }
    let tmpl = copy_tmpl.ok_or("missing public registries hosts.toml task in deploy.yaml")?;

    // Default strict HTTPS mode (public_registries_insecure: false)
    let strict_ctx = json_to_gtmpl(&json!({
        "item": "docker.io",
        "public_registries_insecure": false
    }));
    let strict_out = render_template_string(&tmpl, &strict_ctx)?;
    ensure(
        strict_out.contains("[host.\"https://docker.io\"]")
            && !strict_out.contains("skip_verify = true")
            && !strict_out.contains("[host.\"http://docker.io\"]"),
        &format!("strict public hosts.toml must not enable skip_verify or HTTP: {strict_out}"),
    )?;

    // LAN DNS hijack mode (public_registries_insecure: true)
    let hijack_ctx = json_to_gtmpl(&json!({
        "item": "docker.io",
        "public_registries_insecure": true
    }));
    let hijack_out = render_template_string(&tmpl, &hijack_ctx)?;
    ensure(
        hijack_out.contains("[host.\"https://docker.io\"]")
            && hijack_out.contains("[host.\"http://docker.io\"]")
            && hijack_out.contains("skip_verify = true"),
        &format!("hijack public hosts.toml must render dual-stack skip_verify: {hijack_out}"),
    )
}

const HA_3M_10W_INVENTORY: &str = r#"vars:
  ansible_user: "deploy"
  ansible_ssh_private_key_file: "~/.ssh/rtkk_ed25519"
  ansible_become: true
  ansible_become_method: "su"
  ansible_become_pass: "change-me"
  registry:
    url: "192.168.26.3/rtkk"
    host: "192.168.26.3"
    username: "admin"
    password: "change-me"
    insecure: true
    scheme: "https"
  cert_validity: "100y"
  kube_version: "v1.37.2"
  etcd_version: "v3.7.4"
  containerd_version: "2.4.2"
  runc_version: "v1.5.3"
  cni_version: "v1.10.0"
  helm_version: "v4.3.2"
  control_plane_endpoint: "192.168.26.68:6443"
  vip_interface: "ens18"
  pod_subnet: "10.233.0.0/18"
  service_subnet: "10.233.64.0/18"
  cluster_dns_ip: "10.233.64.10"
  cluster_domain: "cluster.local"
  cluster_pool_mask_size: "24"
  nodelocaldns_ip: "169.254.20.10"
  public_registries_insecure: true
  public_registries_auth: true
  public_registries_mirrors:
    docker.io: "https://192.168.26.3"
  public_registries:
    - docker.io
    - index.docker.io
    - registry.k8s.io
    - quay.io
  coredns_version: "v1.14.6"
  kube_vip_version: "v1.3.2"
  pause_version: "3.10.2"
  nodelocaldns_version: "1.27.1"
  cilium_version: "v1.20.5"
  cilium_envoy_version: "v1.39.6"
  openebs_version: "4.6.0"
  cni_plugin: "cilium"
  cilium_kube_proxy_replacement: true
  cilium_l2_announcements: true
  cilium_devices: ["ens18"]
  addons:
    nodelocaldns: true
    openebs_localpv: true
  custom_manifests:
    - "configs/l2-pool.yaml"
hosts:
  m1: 192.168.26.61
  m2: 192.168.26.62
  m3: 192.168.26.63
  w01: 192.168.26.71
  w02: 192.168.26.72
  w03: 192.168.26.73
  w04: 192.168.26.74
  w05: 192.168.26.75
  w06: 192.168.26.76
  w07: 192.168.26.77
  w08: 192.168.26.78
  w09: 192.168.26.79
  w10: 192.168.26.80
roles:
  kube_control_plane: [m1, m2, m3]
  kube_node: [w01, w02, w03, w04, w05, w06, w07, w08, w09, w10]
  etcd: [m1, m2, m3]
  k8s_cluster: [kube_control_plane, kube_node]
"#;

fn verify_play4_short_circuit_conditions(
    pb: &rtkk::playbook::Playbook,
    m1_ctx: &Value,
    m2_ctx: &Value,
) -> Result<(), String> {
    for play in &pb.0 {
        if play
            .name
            .as_deref()
            .is_some_and(|n| n.contains("Play 4 - Deploy Kubernetes Control Plane"))
            && let Some(ref tasks) = play.tasks
        {
            for t in tasks {
                if let Some(ref cond) = t.when {
                    let r1 = eval_condition(cond, m1_ctx).map_err(|e| {
                        format!(
                            "Play 4 task {:?} failed on m1 (missing secondary_cp_joined): {e}",
                            t.name
                        )
                    })?;
                    let r2 = eval_condition(cond, m2_ctx).map_err(|e| {
                        format!(
                            "Play 4 task {:?} failed on m2 (missing first_cp_initialized): {e}",
                            t.name
                        )
                    })?;
                    if t.name
                        .as_deref()
                        .is_some_and(|n| n.contains("Initialize first Kubernetes control plane"))
                    {
                        ensure(r1 && !r2, "kubeadm init must run on m1 and skip on m2")?;
                    }
                    if t.name
                        .as_deref()
                        .is_some_and(|n| n.contains("Join secondary control plane nodes"))
                    {
                        ensure(
                            !r1 && r2,
                            "secondary control plane join must skip on m1 and run on m2",
                        )?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn verify_public_registries_mirror_and_auth(
    pb: &rtkk::playbook::Playbook,
    base_ctx: &Value,
) -> Result<(), String> {
    let mut pub_task_mode = None;
    let mut pub_task_tmpl = None;
    for play in &pb.0 {
        if let Some(ref tasks) = play.tasks {
            for t in tasks {
                if t.name
                    .as_deref()
                    .is_some_and(|n| n.contains("hosts.toml for public registries"))
                    && let Some(ref c) = t.copy
                {
                    pub_task_mode = c.get("mode").and_then(Value::as_str).map(str::to_string);
                    pub_task_tmpl = c.get("content").and_then(Value::as_str).map(str::to_string);
                }
            }
        }
    }
    ensure(
        pub_task_mode.as_deref() == Some("0600"),
        &format!("public registries hosts.toml must use mode 0600, got {pub_task_mode:?}"),
    )?;
    let pub_tmpl = pub_task_tmpl.ok_or("missing public hosts.toml template")?;
    let mut mirror_ctx = base_ctx.clone();
    if let Some(obj) = mirror_ctx.as_object_mut() {
        obj.insert("item".to_string(), json!("docker.io"));
    }
    let mirror_toml = render_template_string(&pub_tmpl, &json_to_gtmpl(&mirror_ctx))?;
    ensure(
        mirror_toml.contains("[host.\"https://192.168.26.3\"]")
            && mirror_toml.contains("skip_verify = true")
            && mirror_toml.contains("authorization = \"Basic YWRtaW46Y2hhbmdlLW1l\""),
        &format!("public_registries mirror+auth hosts.toml unexpected:\n{mirror_toml}"),
    )?;

    // Also verify Mode A default fallback key, automatic override_path on /v2/ mirror URL, and CA mount
    let mut default_mirror_ctx = base_ctx.clone();
    if let Some(obj) = default_mirror_ctx.as_object_mut() {
        obj.insert("item".to_string(), json!("quay.io"));
        obj.insert(
            "public_registries_mirrors".to_string(),
            json!({ "default": "https://192.168.26.3/v2/proxy-cache" }),
        );
        obj.insert("public_registries_fallback".to_string(), json!(false));
        if let Some(reg) = obj.get_mut("registry").and_then(Value::as_object_mut) {
            reg.insert("ca_cert_file".to_string(), json!("./pki/registry-ca.crt"));
        }
    }
    let default_toml = render_template_string(&pub_tmpl, &json_to_gtmpl(&default_mirror_ctx))?;
    ensure(
        default_toml.contains("[host.\"https://192.168.26.3/v2/proxy-cache\"]")
            && default_toml.contains("override_path = true")
            && default_toml.contains("ca = \"/etc/containerd/certs.d/192.168.26.3/ca.crt\"")
            && !default_toml.contains("server = "),
        &format!(
            "Mode A default mirror + override_path + CA hosts.toml unexpected:\n{default_toml}"
        ),
    )
}

#[test]
fn ha_3master_10worker_su_cilium_l2_cert100y_and_public_mirrors_regression() -> Result<(), String> {
    let base_inv = load_base_inventory()?;
    let base_pub_regs = base_inv
        .vars
        .as_ref()
        .and_then(|v| v.get("public_registries"))
        .and_then(Value::as_array)
        .ok_or("missing vars.public_registries in test/fixtures/inventory-ha-sample.yaml")?;
    ensure(
        base_pub_regs
            .iter()
            .any(|v| v.as_str() == Some("index.docker.io")),
        "test fixture public_registries must include index.docker.io",
    )?;

    let inv: Inventory = serde_yml::from_str(HA_3M_10W_INVENTORY).map_err(|e| e.to_string())?;
    let flat = finalize_flat_inventory(&inv)?;
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;

    let mut m1_ctx = host_context_json(&flat, "m1")?;
    if let Some(obj) = m1_ctx.as_object_mut() {
        obj.insert("inventory_hostname".to_string(), json!("m1"));
        obj.insert(
            "first_cp_initialized".to_string(),
            json!({ "stdout": "false" }),
        );
    }
    let mut m2_ctx = host_context_json(&flat, "m2")?;
    if let Some(obj) = m2_ctx.as_object_mut() {
        obj.insert("inventory_hostname".to_string(), json!("m2"));
        obj.insert(
            "secondary_cp_joined".to_string(),
            json!({ "stdout": "false" }),
        );
    }
    verify_play4_short_circuit_conditions(&pb, &m1_ctx, &m2_ctx)?;

    let rendered = render_and_validate_all_templates(&flat, "m1", "m1")?;
    let kubeadm_docs = parse_multi_doc_yaml(
        "kubeadm-100y",
        rendered
            .get("kubeadm-config.yaml.gtmpl")
            .ok_or("missing kubeadm render")?,
    )?;
    check_cluster_config_cert_validity(&kubeadm_docs, "876000h")?;

    let mut m1_365d = m1_ctx.clone();
    if let Some(obj) = m1_365d.as_object_mut() {
        obj.insert("cert_validity".to_string(), json!("365d"));
    }
    let kubeadm_365d = render_config_template("templates/kubeadm-config.yaml.gtmpl", &m1_365d)?;
    let docs_365d = parse_multi_doc_yaml("kubeadm-365d", &kubeadm_365d)?;
    check_cluster_config_cert_validity(&docs_365d, "8760h")?;

    let cilium_yaml = rendered
        .get("cilium-values.yaml.gtmpl")
        .ok_or("missing cilium render")?;
    ensure(
        cilium_yaml.contains("kubeProxyReplacement: \"true\"")
            && cilium_yaml.contains("k8sServiceHost: \"192.168.26.68\"")
            && cilium_yaml.contains("k8sServicePort: 6443")
            && cilium_yaml.contains("l2announcements:")
            && cilium_yaml.contains("externalIPs:")
            && cilium_yaml.contains("ens18"),
        &format!("Cilium L2/KPR values missing expected fields:\n{cilium_yaml}"),
    )?;

    verify_public_registries_mirror_and_auth(&pb, &m1_ctx)
}

fn verify_override_path_disabled_mode(
    play2_tasks: &[rtkk::tasks::Task],
    base_ctx: &Value,
) -> Result<(), String> {
    let harbor_task = play2_tasks
        .iter()
        .find(|t| t.ensure_harbor_projects.is_some())
        .ok_or("missing ensure_harbor_projects task in Play 2")?;
    let harbor_when = harbor_task.when.as_ref().ok_or("missing harbor when")?;
    ensure(
        !eval_condition(harbor_when, base_ctx)?,
        "ensure_harbor_projects must be skipped when enable_public_registry_mirrors is false",
    )?;

    let legacy_task = play2_tasks
        .iter()
        .find(|t| t.name.as_deref() == Some("Write HTTPS hosts.toml for public registries"))
        .ok_or("missing legacy public registries hosts.toml task")?;
    let legacy_when = legacy_task.when.as_ref().ok_or("missing legacy when")?;
    ensure(
        eval_condition(legacy_when, base_ctx)?,
        "legacy public_registries task must run when enable_public_registry_mirrors is false",
    )?;

    let mirror_task = play2_tasks
        .iter()
        .find(|t| {
            t.name.as_deref()
                == Some("Write override_path hosts.toml for mirrored public registries")
        })
        .ok_or("missing override_path hosts.toml task")?;
    let mirror_when = mirror_task.when.as_ref().ok_or("missing mirror when")?;
    ensure(
        !eval_condition(mirror_when, base_ctx)?,
        "override_path hosts.toml task must be skipped when enable_public_registry_mirrors is false",
    )?;

    let default_task = play2_tasks
        .iter()
        .find(|t| {
            t.name.as_deref()
                == Some("Write override_path _default hosts.toml for unlisted external registries")
        })
        .ok_or("missing _default hosts.toml task")?;
    let default_when = default_task.when.as_ref().ok_or("missing _default when")?;
    ensure(
        !eval_condition(default_when, base_ctx)?,
        "_default hosts.toml task must be skipped when enable_public_registry_mirrors is false",
    )
}

fn verify_override_path_enabled_renders(
    play2_tasks: &[rtkk::tasks::Task],
    enabled_ctx: &Value,
) -> Result<(), String> {
    let harbor_task = play2_tasks
        .iter()
        .find(|t| t.ensure_harbor_projects.is_some())
        .ok_or("missing ensure_harbor_projects task")?;
    ensure(
        eval_condition(
            harbor_task.when.as_ref().ok_or("missing harbor when")?,
            enabled_ctx,
        )?,
        "ensure_harbor_projects must run when enable_public_registry_mirrors & auto_create_mirror_projects are true",
    )?;

    let mirror_task = play2_tasks
        .iter()
        .find(|t| {
            t.name.as_deref()
                == Some("Write override_path hosts.toml for mirrored public registries")
        })
        .ok_or("missing override_path hosts.toml task")?;
    let copy_val = mirror_task.copy.as_ref().ok_or("missing copy body")?;
    ensure(
        copy_val.get("mode").and_then(Value::as_str) == Some("0600"),
        "override_path hosts.toml must enforce mode 0600",
    )?;
    let content_tpl = copy_val
        .get("content")
        .and_then(Value::as_str)
        .ok_or("missing content template")?;
    let dest_tpl = copy_val
        .get("dest")
        .and_then(Value::as_str)
        .ok_or("missing dest template")?;

    let mirrors = enabled_ctx
        .get("public_registry_mirrors")
        .and_then(Value::as_array)
        .ok_or("missing public_registry_mirrors array")?;
    ensure(
        mirrors.len() == 22,
        &format!(
            "expected 22 default public_registry_mirrors, got {}",
            mirrors.len()
        ),
    )?;

    for item in mirrors {
        let host = item
            .get("host")
            .and_then(Value::as_str)
            .ok_or("missing host")?;
        let proj = item
            .get("project")
            .and_then(Value::as_str)
            .ok_or("missing project")?;
        let mut loop_ctx = enabled_ctx.clone();
        if let Some(obj) = loop_ctx.as_object_mut() {
            obj.insert("item".to_string(), item.clone());
        }
        let gctx = json_to_gtmpl(&loop_ctx);
        let dest = render_template_string(dest_tpl, &gctx)?;
        let rendered = render_template_string(content_tpl, &gctx)?;
        ensure(
            dest == format!("/etc/containerd/certs.d/{host}/hosts.toml"),
            &format!("unexpected dest: {dest}"),
        )?;
        let expected_section = format!("[host.\"https://10.0.0.10/v2/{proj}\"]");
        ensure(
            !rendered.contains("server = ")
                && rendered.contains(&expected_section)
                && rendered.contains("override_path = true")
                && rendered.contains("ca = \"/etc/containerd/certs.d/10.0.0.10/ca.crt\"")
                && !rendered.contains("skip_verify")
                && rendered.contains("authorization = \"Basic "),
            &format!("unexpected no-fallback override_path hosts.toml for {host}:\n{rendered}"),
        )?;
    }

    // Verify explicit opt-in fallback restores server = "https://<host>"
    let mut fallback_ctx = enabled_ctx.clone();
    if let Some(obj) = fallback_ctx.as_object_mut() {
        obj.insert("public_registry_mirrors_fallback".to_string(), json!(true));
        obj.insert(
            "item".to_string(),
            json!({"host": "docker.io", "project": "dockerhub"}),
        );
    }
    let fallback_rendered = render_template_string(content_tpl, &json_to_gtmpl(&fallback_ctx))?;
    ensure(
        fallback_rendered.contains("server = \"https://docker.io\""),
        &format!("fallback=true must render server line:\n{fallback_rendered}"),
    )?;

    verify_default_catchall_hosts_toml(play2_tasks, enabled_ctx)
}

fn verify_default_catchall_hosts_toml(
    play2_tasks: &[rtkk::tasks::Task],
    enabled_ctx: &Value,
) -> Result<(), String> {
    let default_task = play2_tasks
        .iter()
        .find(|t| {
            t.name.as_deref()
                == Some("Write override_path _default hosts.toml for unlisted external registries")
        })
        .ok_or("missing _default hosts.toml task")?;
    ensure(
        eval_condition(
            default_task.when.as_ref().ok_or("missing _default when")?,
            enabled_ctx,
        )?,
        "_default hosts.toml must run when default mirror project is non-empty",
    )?;
    let def_copy = default_task.copy.as_ref().ok_or("missing _default copy")?;
    ensure(
        def_copy.get("mode").and_then(Value::as_str) == Some("0600")
            && def_copy.get("dest").and_then(Value::as_str)
                == Some("/etc/containerd/certs.d/_default/hosts.toml"),
        "_default hosts.toml must target /etc/containerd/certs.d/_default/hosts.toml with mode 0600",
    )?;
    let def_tpl = def_copy
        .get("content")
        .and_then(Value::as_str)
        .ok_or("missing _default content")?;
    let def_rendered = render_template_string(def_tpl, &json_to_gtmpl(enabled_ctx))?;
    ensure(
        !def_rendered.contains("server = ")
            && def_rendered.contains("[host.\"https://10.0.0.10/v2/external\"]")
            && def_rendered.contains("override_path = true")
            && def_rendered.contains("ca = \"/etc/containerd/certs.d/10.0.0.10/ca.crt\""),
        &format!("unexpected _default hosts.toml:\n{def_rendered}"),
    )?;

    let mut no_default_ctx = enabled_ctx.clone();
    if let Some(obj) = no_default_ctx.as_object_mut() {
        obj.insert(
            "public_registry_default_mirror_project".to_string(),
            json!(""),
        );
    }
    ensure(
        !eval_condition(
            default_task.when.as_ref().ok_or("missing _default when")?,
            &no_default_ctx,
        )?,
        "_default hosts.toml must be skipped when public_registry_default_mirror_project is empty",
    )
}

#[test]
fn public_registry_mirrors_override_path_enabled_and_disabled_modes() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;

    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play2 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 2")))
            .ok_or("missing Play 2")?;
    let play2_tasks = play2.tasks.as_ref().ok_or("missing Play 2 tasks")?;

    let base_ctx = host_context_json(&flat, "c23-p61")?;
    let mut disabled_ctx = base_ctx.clone();
    if let Some(obj) = disabled_ctx.as_object_mut() {
        obj.insert("enable_public_registry_mirrors".to_string(), json!(false));
    }
    verify_override_path_disabled_mode(play2_tasks, &disabled_ctx)?;

    // Default inventory enables transparent mirrors out of the box
    let mut enabled_ctx = base_ctx;
    if let Some(obj) = enabled_ctx.as_object_mut()
        && let Some(reg) = obj.get_mut("registry").and_then(Value::as_object_mut)
    {
        reg.insert("scheme".to_string(), json!("https"));
        reg.insert("insecure".to_string(), json!(false));
        reg.insert("ca_cert_file".to_string(), json!("./pki/registry-ca.crt"));
    }
    verify_override_path_enabled_renders(play2_tasks, &enabled_ctx)
}

#[test]
fn production_repo_has_no_static_inventory_and_recommended_stack_is_complete() -> Result<(), String>
{
    ensure(
        !configs_dir().join("inventory.yaml").exists(),
        "production repository must not ship static configs/inventory.yaml",
    )?;
    ensure(
        rtkk::db::assets::BUILTIN_ASSETS.len() == 32,
        "compiled-in orchestration catalog must contain exactly 32 assets",
    )?;
    let rec = rtkk::db::recommended_stacks::recommended_stack_versions();
    let rec_val = serde_json::to_value(&rec).map_err(|e| e.to_string())?;
    let rec_obj = rec_val
        .as_object()
        .ok_or("recommended stack versions must serialize to JSON object")?;
    for key in rtkk::db::models::REQUIRED_VERSION_KEYS {
        ensure(
            rec_obj
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|v| !v.trim().is_empty()),
            &format!("recommended stack missing version key '{key}'"),
        )?;
    }
    Ok(())
}

#[test]
fn phase2_preflight_ntp_and_sysctl_render_and_conditions() -> Result<(), String> {
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play1 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 1")))
            .ok_or("missing Play 1")?;
    let tasks = play1.tasks.as_ref().ok_or("Play 1 missing tasks")?;

    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let base_ctx = host_context_json(&flat, "c23-p61")?;

    let ntp_cfg_task = tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("NTP time servers"))
        })
        .ok_or("missing NTP configure task in Play 1")?;
    let ntp_when = ntp_cfg_task
        .when
        .as_ref()
        .ok_or("missing when on NTP task")?;
    ensure(
        !eval_condition(ntp_when, &base_ctx)?,
        "NTP config task must skip when ntp_servers is empty",
    )?;
    let mut with_ntp = merge_task_role_defaults(&base_ctx, ntp_cfg_task);
    if let Some(obj) = with_ntp.as_object_mut() {
        obj.insert(
            "ntp_servers".to_string(),
            json!(["192.168.26.1", "192.168.26.2"]),
        );
    }
    ensure(
        eval_condition(ntp_when, &with_ntp)?,
        "NTP config task must run when ntp_servers is non-empty",
    )?;
    let ntp_script = ntp_cfg_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing shell on NTP config task")?;
    let rendered_ntp = render_template_string(ntp_script, &json_to_gtmpl(&with_ntp))?;
    check_posix_sh_syntax("ntp-config", &rendered_ntp)?;
    ensure(
        rendered_ntp.contains("192.168.26.1 192.168.26.2")
            && rendered_ntp.contains("/etc/chrony/sources.d/99-rtkk-ntp.sources")
            && rendered_ntp.contains("elif [ -x /lib/systemd/systemd-timesyncd ]")
            && rendered_ntp.contains("/etc/systemd/timesyncd.conf.d/99-rtkk-ntp.conf"),
        "NTP script must implement strict chrony/timesyncd mutual exclusion",
    )?;

    let ntp_check_task = tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("NTP synchronization status"))
        })
        .ok_or("missing NTP sync check task")?;
    let check_script = ntp_check_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing shell on NTP check task")?;
    let mut strict_ntp = merge_task_role_defaults(&base_ctx, ntp_check_task);
    if let Some(obj) = strict_ntp.as_object_mut() {
        obj.insert("require_time_sync".to_string(), json!(true));
    }
    let rendered_check = render_template_string(check_script, &json_to_gtmpl(&strict_ntp))?;
    check_posix_sh_syntax("ntp-check", &rendered_check)?;
    ensure(
        rendered_check.contains("require_sync='true'") && rendered_check.contains("-le 5"),
        "NTP check script must enforce bounded 5x3s loop when require_time_sync=true",
    )?;

    verify_play1_baseline_sysctl_and_bg(tasks, &base_ctx)
}

fn verify_play1_baseline_sysctl_and_bg(
    tasks: &[rtkk::tasks::Task],
    base_ctx: &Value,
) -> Result<(), String> {
    let sysctl_task = tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Archive conflicting sysctl"))
        })
        .ok_or("missing debian13-baseline sysctl task in Play 1")?;
    let sysctl_sh = sysctl_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing shell on sysctl baseline task")?;
    let sysctl_vars = merge_task_role_defaults(base_ctx, sysctl_task);
    let rendered_sysctl = render_template_string(sysctl_sh, &json_to_gtmpl(&sysctl_vars))?;
    check_posix_sh_syntax("baseline-sysctl", &rendered_sysctl)?;
    for needle in [
        "/etc/sysctl.conf",
        "/etc/sysctl.d/99-zz-rtkk-k8s.conf",
        "*cilium*) continue",
        "rp_filter",
        "disable_ipv6='true'",
        "net.ipv6.conf.all.disable_ipv6 = 1",
        "vm.swappiness",
        "vm.dirty_background_bytes",
        "vm.dirty_bytes",
        "net.core.somaxconn",
        "net.netfilter.nf_conntrack_max",
        "rmem_max='16777216'",
        "wmem_max='16777216'",
        "netdev_backlog='32768'",
        "inotify_instances='8192'",
    ] {
        ensure(
            rendered_sysctl.contains(needle),
            &format!("Play 1 baseline sysctl script missing '{needle}'"),
        )?;
    }
    let mut ipv6_escape = sysctl_vars;
    if let Some(obj) = ipv6_escape.as_object_mut() {
        obj.insert("sysctl_disable_ipv6".to_string(), json!(false));
    }
    let rendered_v6_escape = render_template_string(sysctl_sh, &json_to_gtmpl(&ipv6_escape))?;
    ensure(
        rendered_v6_escape.contains("disable_ipv6='false'"),
        "sysctl_disable_ipv6=false must render disable_ipv6='false'",
    )?;
    let bg_task = tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("disruptive background services"))
        })
        .ok_or("missing disruptive background services task in Play 1")?;
    let bg_sh = bg_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing shell on disruptive background services task")?;
    ensure(
        bg_sh.contains("clamav-freshclam.service") && bg_sh.contains("disabled-units.list"),
        "background services task must record clamav-freshclam ledger",
    )
}

fn verify_phase2_kubevip_and_etcd(cp_ctx: &Value) -> Result<(), String> {
    let kv_rendered = render_config_template("templates/kube-vip.yaml.gtmpl", cp_ctx)?;
    let kv_docs = parse_multi_doc_yaml("kube-vip", &kv_rendered)?;
    let kv_envs = kv_docs
        .first()
        .and_then(|d| d.get("spec"))
        .and_then(|s| s.get("containers"))
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("env"))
        .and_then(Value::as_array)
        .ok_or("kube-vip env list missing")?;
    let env_val = |k: &str| -> Option<u64> {
        kv_envs
            .iter()
            .find(|e| e.get("name").and_then(Value::as_str) == Some(k))
            .and_then(|e| e.get("value"))
            .and_then(Value::as_str)
            .and_then(|v| v.parse::<u64>().ok())
    };
    let (lease, renew, retry) = (
        env_val("vip_leaseduration").ok_or("missing vip_leaseduration")?,
        env_val("vip_renewdeadline").ok_or("missing vip_renewdeadline")?,
        env_val("vip_retryperiod").ok_or("missing vip_retryperiod")?,
    );
    ensure(
        lease == 15 && renew == 10 && retry == 2 && lease > renew && renew > retry,
        &format!("kube-vip lease defaults must satisfy 15 > 10 > 2, got {lease}/{renew}/{retry}"),
    )?;

    let etcd_unit = render_config_template("templates/etcd.service.gtmpl", cp_ctx)?;
    ensure(
        etcd_unit.contains("--quota-backend-bytes=4294967296")
            && etcd_unit.contains("--auto-compaction-mode=periodic")
            && etcd_unit.contains("--auto-compaction-retention=1h")
            && etcd_unit.contains("LimitNOFILE=1048576"),
        &format!("etcd.service missing quota/compaction/LimitNOFILE:\n{etcd_unit}"),
    )
}

fn verify_phase2_kubeadm_kubelet_defaults(cp_ctx: &Value) -> Result<(), String> {
    let kubeadm_yaml = render_config_template("templates/kubeadm-config.yaml.gtmpl", cp_ctx)?;
    let kubeadm_docs = parse_multi_doc_yaml("kubeadm-phase2", &kubeadm_yaml)?;
    let kubelet_cfg = kubeadm_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("KubeletConfiguration"))
        .ok_or("missing KubeletConfiguration")?;
    ensure(
        kubelet_cfg
            .get("systemReserved")
            .and_then(|m| m.get("memory"))
            .and_then(Value::as_str)
            == Some("256Mi")
            && kubelet_cfg
                .get("kubeReserved")
                .and_then(|m| m.get("memory"))
                .and_then(Value::as_str)
                == Some("256Mi")
            && kubelet_cfg
                .get("evictionHard")
                .and_then(|m| m.get("memory.available"))
                .and_then(Value::as_str)
                == Some("500Mi")
            && kubelet_cfg
                .get("serializeImagePulls")
                .and_then(Value::as_bool)
                == Some(false)
            && kubelet_cfg
                .get("maxParallelImagePulls")
                .and_then(Value::as_u64)
                == Some(3)
            && kubelet_cfg
                .get("containerLogMaxSize")
                .and_then(Value::as_str)
                == Some("50Mi")
            && kubelet_cfg
                .get("containerLogMaxFiles")
                .and_then(Value::as_u64)
                == Some(5),
        &format!("KubeletConfiguration defaults mismatch:\n{kubeadm_yaml}"),
    )?;
    ensure(
        kubeadm_yaml.contains("enable-aggregator-routing"),
        "kubeadm-config.yaml must include enable-aggregator-routing",
    )
}

#[test]
fn phase2_control_plane_kubevip_etcd_kubelet_and_nonroot_sync() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let cp_ctx = host_context_json(&flat, "c23-p61")?;

    verify_phase2_kubevip_and_etcd(&cp_ctx)?;
    verify_phase2_kubeadm_kubelet_defaults(&cp_ctx)?;

    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play3 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 3")))
            .ok_or("missing Play 3")?;
    let snap_svc = play3
        .tasks
        .as_ref()
        .and_then(|ts| {
            ts.iter().find(|t| {
                t.name
                    .as_deref()
                    .is_some_and(|n| n.contains("snapshot systemd service"))
            })
        })
        .and_then(|t| t.copy.as_ref())
        .and_then(|c| c.get("content"))
        .and_then(Value::as_str)
        .ok_or("missing etcd snapshot service task")?;
    ensure(
        snap_svc.contains("UMask=0077")
            && snap_svc.contains("/etc/ssl/etcd/ssl/etcd.pem")
            && snap_svc.contains("install -d -m 0700"),
        "etcd snapshot service must enforce UMask=0077, 0700 dir, and etcd.pem cert",
    )?;

    let play4 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 4")))
            .ok_or("missing Play 4")?;
    let play4_tasks = play4.tasks.as_ref().ok_or("Play 4 missing tasks")?;
    let sync_task = play4_tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("non-root SSH login user"))
        })
        .ok_or("missing non-root kubeconfig sync task")?;
    let sync_when = sync_task.when.as_ref().ok_or("missing sync_task when")?;
    ensure(
        !eval_condition(sync_when, &cp_ctx)?,
        "root user with sync_login_user_kubeconfig=false must skip kubeconfig sync",
    )?;
    let mut non_root = cp_ctx;
    if let Some(obj) = non_root.as_object_mut() {
        obj.insert("ansible_user".to_string(), json!("deploy"));
        obj.insert("sync_login_user_kubeconfig".to_string(), json!(true));
    }
    ensure(
        eval_condition(sync_when, &non_root)?,
        "non-root user with sync_login_user_kubeconfig=true must run kubeconfig sync",
    )?;
    let sync_sh = sync_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing sync shell")?;
    let rendered_sync = render_template_string(sync_sh, &json_to_gtmpl(&non_root))?;
    check_posix_sh_syntax("non-root-kubeconfig-sync", &rendered_sync)?;
    ensure(
        rendered_sync.contains("getent passwd 'deploy'")
            && rendered_sync.contains("install -m 0600"),
        "non-root kubeconfig sync must resolve uid/gid/home via getent passwd and install 0600",
    )
}

fn verify_cilium_native_and_nodelocaldns_lrp(lrp_ctx: &Value) -> Result<(), String> {
    let cilium_native = render_config_template("templates/cilium-values.yaml.gtmpl", lrp_ctx)?;
    let cilium_docs = parse_multi_doc_yaml("cilium-native", &cilium_native)?;
    let root = cilium_docs.first().ok_or("missing cilium root")?;
    ensure(
        root.get("routingMode").and_then(Value::as_str) == Some("native")
            && root.get("autoDirectNodeRoutes").and_then(Value::as_bool) == Some(true)
            && root
                .get("bpf")
                .and_then(|b| b.get("masquerade"))
                .and_then(Value::as_bool)
                == Some(true)
            && root
                .get("localRedirectPolicies")
                .and_then(|l| l.get("enabled"))
                .and_then(Value::as_bool)
                == Some(true)
            && root
                .get("socketLB")
                .and_then(|s| s.get("hostNamespaceOnly"))
                .and_then(Value::as_bool)
                == Some(true)
            && root
                .get("k8sClientRateLimit")
                .and_then(|k| k.get("qps"))
                .and_then(Value::as_u64)
                == Some(20)
            && root
                .get("k8sClientRateLimit")
                .and_then(|k| k.get("burst"))
                .and_then(Value::as_u64)
                == Some(40),
        &format!("Cilium native/LRP/socketLB/rateLimit mismatch:\n{cilium_native}"),
    )?;

    let lrp_ndns = render_config_template("templates/nodelocaldns.yaml.gtmpl", lrp_ctx)?;
    let ndns_docs = parse_multi_doc_yaml("nodelocaldns-lrp", &lrp_ndns)?;
    let ds = ndns_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("DaemonSet"))
        .ok_or("missing nodelocaldns DaemonSet")?;
    let pod_spec = ds
        .get("spec")
        .and_then(|s| s.get("template"))
        .and_then(|t| t.get("spec"))
        .ok_or("missing nodelocaldns pod spec")?;
    ensure(
        pod_spec.get("hostNetwork").and_then(Value::as_bool) != Some(true)
            && pod_spec.get("dnsPolicy").and_then(Value::as_str) == Some("Default"),
        "LRP nodelocaldns must omit hostNetwork: true and keep dnsPolicy: Default",
    )?;
    let has_clrp = ndns_docs
        .iter()
        .any(|d| d.get("kind").and_then(Value::as_str) == Some("CiliumLocalRedirectPolicy"));
    ensure(
        has_clrp
            && lrp_ndns.contains("bind 0.0.0.0")
            && lrp_ndns.contains("-setupiptables=false")
            && lrp_ndns.contains("0.0.0.0:9353")
            && !lrp_ndns.contains("privileged: true"),
        "LRP nodelocaldns must render CiliumLocalRedirectPolicy, non-privileged spec, and bind 0.0.0.0",
    )
}

#[test]
fn phase2_cilium_kpr_lrp_kubeproxy_skip_and_coredns_ha() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let base_ctx = host_context_json(&flat, "c23-p61")?;

    let legacy_ndns = render_config_template("templates/nodelocaldns.yaml.gtmpl", &base_ctx)?;
    ensure(
        legacy_ndns.contains("hostNetwork: true")
            && !legacy_ndns.contains("CiliumLocalRedirectPolicy"),
        "non-KPR mode must keep legacy hostNetwork nodelocaldns without Cilium CRD",
    )?;

    let mut lrp_ctx = base_ctx.clone();
    if let Some(obj) = lrp_ctx.as_object_mut() {
        obj.insert("cilium_kube_proxy_replacement".to_string(), json!(true));
        obj.insert("cilium_l2_announcements".to_string(), json!(true));
        obj.insert("cilium_routing_mode".to_string(), json!("native"));
        obj.insert("cilium_auto_direct_node_routes".to_string(), json!(true));
        obj.insert("cilium_bpf_masquerade".to_string(), json!(true));
    }
    verify_cilium_native_and_nodelocaldns_lrp(&lrp_ctx)?;

    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play4 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 4")))
            .ok_or("missing Play 4")?;
    let init_task = play4
        .tasks
        .as_ref()
        .and_then(|ts| {
            ts.iter().find(|t| {
                t.name
                    .as_deref()
                    .is_some_and(|n| n.contains("Initialize first Kubernetes control plane"))
            })
        })
        .ok_or("missing kubeadm init task")?;
    let init_sh = init_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing init shell")?;
    let init_legacy = render_template_string(init_sh, &json_to_gtmpl(&base_ctx))?;
    let init_kpr = render_template_string(init_sh, &json_to_gtmpl(&lrp_ctx))?;
    ensure(
        !init_legacy.contains("--skip-phases=addon/kube-proxy")
            && init_kpr.contains("--skip-phases=addon/kube-proxy"),
        "kubeadm init must include --skip-phases=addon/kube-proxy if and only if Cilium KPR/L2 is enabled",
    )?;

    let play6b =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 6b")))
            .ok_or("missing Play 6b residual cleanup play")?;
    let cleanup_tasks = play6b.tasks.as_ref().ok_or("Play 6b missing tasks")?;
    ensure(
        cleanup_tasks.len() == 2,
        "Play 6b must have 2 cleanup tasks",
    )?;
    for t in cleanup_tasks {
        let w = t.when.as_ref().ok_or("Play 6b task missing when")?;
        ensure(
            !eval_condition(w, &base_ctx)? && eval_condition(w, &lrp_ctx)?,
            "Play 6b cleanup tasks must run only under Cilium KPR/LRP",
        )?;
    }

    let play6 =
        pb.0.iter()
            .find(|p| {
                p.name
                    .as_deref()
                    .is_some_and(|n| n.contains("Play 6 - Deploy"))
            })
            .ok_or("missing Play 6")?;
    let addon_tasks = play6.tasks.as_ref().ok_or("Play 6 missing tasks")?;
    let single_dns = addon_tasks
        .iter()
        .find(|t| t.name.as_deref().is_some_and(|n| n.contains("single-node")))
        .ok_or("missing CoreDNS single-node task")?;
    let multi_dns = addon_tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("multi-node replicas"))
        })
        .ok_or("missing CoreDNS multi-node task")?;
    ensure(
        !eval_condition(single_dns.when.as_ref().ok_or("missing when")?, &base_ctx)?
            && eval_condition(multi_dns.when.as_ref().ok_or("missing when")?, &base_ctx)?,
        "6-node HA topology must select CoreDNS multi-node HA branch",
    )?;

    let mut single_ctx = base_ctx;
    if let Some(groups) = single_ctx.get_mut("groups").and_then(Value::as_object_mut) {
        groups.insert("k8s_cluster".to_string(), json!(["c23-p61"]));
    }
    ensure(
        eval_condition(single_dns.when.as_ref().ok_or("missing when")?, &single_ctx)?
            && !eval_condition(multi_dns.when.as_ref().ok_or("missing when")?, &single_ctx)?,
        "1-node topology must select CoreDNS single-node branch without PDB",
    )
}

fn collect_kubectl_commands_recursive(
    tasks: &[rtkk::tasks::Task],
    out: &mut Vec<(String, String)>,
) {
    for t in tasks {
        let name = t.name.clone().unwrap_or_else(|| "unnamed".to_string());
        for field in [&t.shell, &t.command] {
            if let Some(cmd) = field.as_ref().and_then(Value::as_str)
                && cmd.contains("kubectl ")
            {
                out.push((name.clone(), cmd.to_string()));
            }
        }
        if let Some(ref b) = t.block {
            collect_kubectl_commands_recursive(b, out);
        }
        if let Some(ref r) = t.rescue {
            collect_kubectl_commands_recursive(r, out);
        }
        if let Some(ref a) = t.always {
            collect_kubectl_commands_recursive(a, out);
        }
    }
}

fn verify_openebs_rbac_and_storage_classes(cp_ctx: &Value) -> Result<(), String> {
    let lv_yaml = render_config_template("templates/local-volume.yaml.gtmpl", cp_ctx)?;
    let lv_docs = parse_multi_doc_yaml("local-volume-phase2", &lv_yaml)?;

    let sc_names: Vec<&str> = lv_docs
        .iter()
        .filter(|d| d.get("kind").and_then(Value::as_str) == Some("StorageClass"))
        .filter_map(|d| {
            d.get("metadata")
                .and_then(|m| m.get("name"))
                .and_then(Value::as_str)
        })
        .collect();
    ensure(
        sc_names.contains(&"local") && sc_names.contains(&"local-retain"),
        &format!("OpenEBS manifest must render both local and local-retain SCs, got {sc_names:?}"),
    )?;

    let cluster_role = lv_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("ClusterRole"))
        .ok_or("missing OpenEBS ClusterRole")?;
    let rules = cluster_role
        .get("rules")
        .and_then(Value::as_array)
        .ok_or("OpenEBS ClusterRole missing rules")?;
    for rule in rules {
        for field in ["apiGroups", "resources", "verbs"] {
            if let Some(arr) = rule.get(field).and_then(Value::as_array) {
                for item in arr.iter().filter_map(Value::as_str) {
                    ensure(
                        item != "*"
                            && item != "secrets"
                            && item != "pods/exec"
                            && item != "nodes/proxy"
                            && item != "customresourcedefinitions",
                        &format!("Forbidden over-privileged OpenEBS RBAC entry in {field}: {item}"),
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn phase2_addons_rbac_metrics_server_and_kubectl_kubeconfig_hygiene() -> Result<(), String> {
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let mut kubectl_cmds = Vec::new();
    for play in &pb.0 {
        if let Some(ref tasks) = play.tasks {
            collect_kubectl_commands_recursive(tasks, &mut kubectl_cmds);
        }
    }
    ensure(
        kubectl_cmds.len() >= 8,
        &format!(
            "expected >= 8 kubectl commands in deploy.yaml, found {}",
            kubectl_cmds.len()
        ),
    )?;
    for (task_name, cmd) in &kubectl_cmds {
        ensure(
            cmd.contains("--kubeconfig=/etc/kubernetes/admin.conf"),
            &format!(
                "Task '{task_name}' runs kubectl without --kubeconfig=/etc/kubernetes/admin.conf: {cmd}"
            ),
        )?;
    }

    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let cp_ctx = host_context_json(&flat, "c23-p61")?;
    verify_openebs_rbac_and_storage_classes(&cp_ctx)?;

    let default_imgs = render_config_template("images.yaml", &cp_ctx)?;
    ensure(
        !default_imgs.contains("metrics-server"),
        "default addons.metrics_server=false must not add metrics-server to images.yaml",
    )?;

    let mut ms_ctx = cp_ctx;
    if let Some(obj) = ms_ctx.as_object_mut() {
        obj.insert(
            "addons".to_string(),
            json!({ "nodelocaldns": true, "openebs_localpv": true, "metrics_server": true }),
        );
    }
    let ms_imgs = render_config_template("images.yaml", &ms_ctx)?;
    ensure(
        ms_imgs.contains("registry.k8s.io/metrics-server/metrics-server:v0.8.1")
            && ms_imgs.contains("10.0.0.10/rtkk/metrics-server:v0.8.1"),
        "enabling addons.metrics_server=true must include metrics-server in images.yaml",
    )?;

    let ms_yaml = render_config_template("templates/metrics-server.yaml.gtmpl", &ms_ctx)?;
    let ms_docs = parse_multi_doc_yaml("metrics-server", &ms_yaml)?;
    let ms_deploy = ms_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("Deployment"))
        .ok_or("metrics-server Deployment missing")?;
    let ms_api = ms_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("APIService"))
        .ok_or("metrics-server APIService missing")?;
    ensure(
        ms_deploy
            .get("spec")
            .and_then(|s| s.get("replicas"))
            .and_then(Value::as_u64)
            == Some(2)
            && ms_api
                .get("spec")
                .and_then(|s| s.get("insecureSkipTLSVerify"))
                .and_then(Value::as_bool)
                == Some(true)
            && ms_yaml.contains("mountPath: /tmp")
            && ms_yaml.contains("emptyDir: {}")
            && !ms_yaml.contains("--kubelet-insecure-tls"),
        &format!(
            "metrics-server manifest missing required HA/tmp/APIService fields or unexpectedly sets insecure kubelet TLS:\n{ms_yaml}"
        ),
    )?;
    let mut ms_insecure_ctx = ms_ctx;
    if let Some(obj) = ms_insecure_ctx.as_object_mut() {
        obj.insert(
            "metrics_server_kubelet_insecure_tls".to_string(),
            json!(true),
        );
    }
    let ms_insecure_yaml =
        render_config_template("templates/metrics-server.yaml.gtmpl", &ms_insecure_ctx)?;
    ensure(
        ms_insecure_yaml.contains("--kubelet-insecure-tls"),
        "metrics_server_kubelet_insecure_tls=true must opt back into --kubelet-insecure-tls",
    )
}

#[test]
fn kube_vip_interface_auto_detect_and_override() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let base_ctx = host_context_json(&flat, "c23-p61")?;

    // 1. Explicit vip_interface overrides detected_vip_interface
    let mut explicit_ctx = base_ctx.clone();
    if let Some(obj) = explicit_ctx.as_object_mut() {
        obj.insert("vip_interface".to_owned(), json!("ens192"));
        obj.insert(
            "detected_vip_interface".to_owned(),
            json!({ "stdout": "eth0" }),
        );
    }
    let explicit_kv = render_config_template("templates/kube-vip.yaml.gtmpl", &explicit_ctx)?;
    ensure(
        explicit_kv.contains("value: \"ens192\""),
        &format!("explicit vip_interface must win over detected:\n{explicit_kv}"),
    )?;

    // 2. Empty or "auto" vip_interface falls back to detected_vip_interface.stdout
    for mode in ["", "auto"] {
        let mut auto_ctx = base_ctx.clone();
        if let Some(obj) = auto_ctx.as_object_mut() {
            obj.insert("vip_interface".to_owned(), json!(mode));
            obj.insert(
                "detected_vip_interface".to_owned(),
                json!({ "stdout": "enp1s0" }),
            );
        }
        let auto_kv = render_config_template("templates/kube-vip.yaml.gtmpl", &auto_ctx)?;
        ensure(
            auto_kv.contains("value: \"enp1s0\""),
            &format!("vip_interface='{mode}' must use detected_vip_interface.stdout:\n{auto_kv}"),
        )?;
    }

    // 3. Verify preflight detection script passes POSIX /bin/sh -n
    let pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play1 =
        pb.0.iter()
            .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 1")))
            .ok_or("missing Play 1 in deploy.yaml")?;
    let nic_task = play1
        .tasks
        .as_ref()
        .and_then(|ts| {
            ts.iter().find(|t| {
                t.name
                    .as_deref()
                    .is_some_and(|n| n.contains("kube-vip network interface"))
            })
        })
        .ok_or("missing kube-vip network interface detection task")?;
    let raw_sh = nic_task
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("missing shell on kube-vip interface task")?;
    let rendered_sh = render_template_string(raw_sh, &json_to_gtmpl(&base_ctx))?;
    check_posix_sh_syntax("vip-interface-detect", &rendered_sh)
}

fn collect_shell_tasks_recursive<'a>(
    tasks: &'a [rtkk::tasks::Task],
    out: &mut Vec<(String, &'a str)>,
) {
    for t in tasks {
        if let Some(sh) = t.shell.as_ref().and_then(Value::as_str) {
            out.push((t.name.clone().unwrap_or_default(), sh));
        }
        if let Some(ref b) = t.block {
            collect_shell_tasks_recursive(b, out);
        }
        if let Some(ref r) = t.rescue {
            collect_shell_tasks_recursive(r, out);
        }
        if let Some(ref a) = t.always {
            collect_shell_tasks_recursive(a, out);
        }
    }
}

fn assert_rendered_shells_valid(
    label: &str,
    pb: &rtkk::playbook::Playbook,
    play_indices: Option<&[usize]>,
    ctx: &Value,
) -> Result<(), String> {
    let gctx = json_to_gtmpl(ctx);
    for (idx, play) in pb.0.iter().enumerate() {
        if let Some(allowed) = play_indices
            && !allowed.contains(&idx)
        {
            continue;
        }
        let Some(ref tasks) = play.tasks else {
            continue;
        };
        let mut shells = Vec::new();
        collect_shell_tasks_recursive(tasks, &mut shells);
        for (tname, raw_sh) in shells {
            let rendered = render_template_string(raw_sh, &gctx)
                .map_err(|e| format!("{label} play#{idx} task '{tname}' render failed: {e}"))?;
            check_posix_sh_syntax(&format!("{label}:{tname}"), &rendered)?;
        }
    }
    Ok(())
}

fn assert_cleanup_yaml_structure_invariants(
    cleanup_pb: &rtkk::playbook::Playbook,
) -> Result<(), String> {
    ensure(
        cleanup_pb.0.len() == 6,
        &format!("cleanup.yaml must have 6 plays, got {}", cleanup_pb.0.len()),
    )?;
    for play in &cleanup_pb.0 {
        let Some(ref tasks) = play.tasks else {
            continue;
        };
        for t in tasks {
            ensure(
                t.ignore_errors.is_none(),
                &format!("cleanup.yaml task {:?} must not set ignore_errors", t.name),
            )?;
            ensure(
                t.delegate_to.as_deref() != Some("localhost"),
                &format!(
                    "cleanup.yaml task {:?} must not delegate_to localhost",
                    t.name
                ),
            )?;
            if let Some(ref blk) = t.block {
                for child in blk {
                    ensure(
                        child.ignore_errors.is_none(),
                        &format!(
                            "cleanup.yaml block child {:?} must not set ignore_errors",
                            child.name
                        ),
                    )?;
                }
            }
        }
    }

    let play1b = cleanup_pb.0.get(1).ok_or("cleanup.yaml missing Play 1b")?;
    ensure(
        play1b
            .name
            .as_deref()
            .is_some_and(|n| n.starts_with("Play 1b - Restore Pre-K8s Host Baseline")),
        "cleanup.yaml play#1 must be Play 1b restore play",
    )?;
    let play1c_tasks = cleanup_pb
        .0
        .get(2)
        .and_then(|p| p.tasks.as_ref())
        .ok_or("cleanup.yaml Play 1c missing tasks")?;
    let play1_stage5 = play1c_tasks
        .iter()
        .find(|t| {
            t.tags
                .as_ref()
                .is_some_and(|ts| ts.iter().any(|x| x == "stage5"))
        })
        .ok_or("cleanup.yaml Play 1c missing stage5 task")?;
    ensure(
        play1_stage5.failed_when.is_some(),
        "cleanup.yaml Play 1c Stage 5 must declare failed_when",
    )?;
    let stage5_sh = play1_stage5
        .shell
        .as_ref()
        .and_then(Value::as_str)
        .ok_or("Play 1c Stage 5 missing shell")?;
    ensure(
        stage5_sh.contains("/etc/sysctl.d/99-zz-rtkk-k8s.conf")
            && stage5_sh.contains("/var/backups/rtkk/pre-k8s"),
        "cleanup.yaml Play 1c Stage 5 must verify baseline sysctl and backup dir cleared",
    )?;

    assert_cleanup_etcd_plays_invariants(cleanup_pb)?;

    let outline =
        rtkk::playbook::extract_playbook_outline("cleanup", &configs_dir().join("cleanup.yaml"))?;
    ensure(
        !outline.all_tags.iter().any(|t| t == "cleanup"),
        &format!(
            "cleanup.yaml must not use global 'cleanup' tag: {:?}",
            outline.all_tags
        ),
    )?;
    for st in ["stage1", "stage2", "stage3", "stage4", "stage5", "stage6"] {
        ensure(
            outline.all_tags.iter().any(|t| t == st),
            &format!("cleanup.yaml outline missing {st}: {:?}", outline.all_tags),
        )?;
    }
    Ok(())
}

fn assert_cleanup_etcd_plays_invariants(
    cleanup_pb: &rtkk::playbook::Playbook,
) -> Result<(), String> {
    let etcd_clean_play = cleanup_pb.0.get(3).ok_or("cleanup.yaml missing Play 2")?;
    let etcd_clean_tasks = etcd_clean_play
        .tasks
        .as_ref()
        .ok_or("cleanup.yaml Play 2 missing tasks")?;
    let outer_block = etcd_clean_tasks
        .first()
        .ok_or("cleanup.yaml Play 2 missing outer block")?;
    ensure(
        etcd_clean_tasks.len() == 1 && outer_block.block.is_some() && outer_block.tags.is_none(),
        "cleanup.yaml Play 2 must have a single untagged outer block task",
    )?;

    let etcd_restore_play = cleanup_pb.0.get(4).ok_or("cleanup.yaml missing Play 2b")?;
    ensure(
        etcd_restore_play
            .name
            .as_deref()
            .is_some_and(|n| n.starts_with("Play 2b - Restore Pre-K8s Host Baseline")),
        "cleanup.yaml play#4 must be Play 2b restore play",
    )?;

    let etcd_verify_play = cleanup_pb.0.get(5).ok_or("cleanup.yaml missing Play 2c")?;
    let etcd_verify_tasks = etcd_verify_play
        .tasks
        .as_ref()
        .ok_or("cleanup.yaml Play 2c missing tasks")?;
    let verify_block = etcd_verify_tasks
        .first()
        .ok_or("cleanup.yaml Play 2c missing outer block")?;
    ensure(
        etcd_verify_tasks.len() == 1 && verify_block.block.is_some() && verify_block.tags.is_none(),
        "cleanup.yaml Play 2c must have a single untagged outer block task",
    )?;
    let etcd_stage5 = verify_block
        .block
        .as_ref()
        .and_then(|b| {
            b.iter().find(|t| {
                t.tags
                    .as_ref()
                    .is_some_and(|ts| ts.iter().any(|x| x == "stage5"))
            })
        })
        .ok_or("cleanup.yaml Play 2c missing stage5 task")?;
    ensure(
        etcd_stage5.failed_when.is_some(),
        "cleanup.yaml Play 2c Stage 5 must declare failed_when",
    )
}

fn assert_raw_playbook_safety_invariants() -> Result<(), String> {
    for rel in ["cleanup.yaml", "deploy.yaml", "scale-remove.yaml"] {
        let raw = read_config_file(rel)?;
        let docs: Vec<serde_yml::Value> =
            serde_yml::from_str(&raw).map_err(|e| format!("parse {rel} raw yaml: {e}"))?;
        for play in &docs {
            if let Some(map) = play.as_mapping() {
                ensure(
                    !map.contains_key("when"),
                    &format!("{rel} must not contain top-level Play.when"),
                )?;
                ensure(
                    map.get("hosts").and_then(serde_yml::Value::as_str) != Some("localhost"),
                    &format!("{rel} must not contain hosts: localhost play"),
                )?;
            }
        }
        for forbidden in [
            "nft flush ruleset",
            "apt-get autoremove",
            "wipefs",
            "grep -E '^lxc'",
        ] {
            ensure(
                !raw.contains(forbidden),
                &format!("{rel} contains forbidden pattern '{forbidden}'"),
            )?;
        }
        if rel == "deploy.yaml" {
            let pb = compile_playbook(&configs_dir().join(rel))?;
            for play in &pb.0 {
                if let Some(ref tasks) = play.tasks {
                    for t in tasks {
                        if t.delegate_to.as_deref() == Some("localhost") {
                            let is_delete = t
                                .shell
                                .as_ref()
                                .or(t.command.as_ref())
                                .and_then(Value::as_str)
                                .is_some_and(|s| s.contains("rm "));
                            ensure(
                                !is_delete,
                                &format!(
                                    "deploy.yaml must not delete files on localhost: {:?}",
                                    t.name
                                ),
                            )?;
                        }
                    }
                }
            }
        } else {
            ensure(
                !raw.contains("delegate_to: localhost"),
                &format!("{rel} must not contain delegate_to: localhost"),
            )?;
        }
    }

    let cilium_raw = read_config_file("roles/cni-cilium/tasks/main.yaml")?;
    ensure(
        cilium_raw.contains("logical_path: \"cilium/ca\"")
            && cilium_raw.contains("root_logical_path: \"cilium/ca\""),
        "cni-cilium must declare explicit cilium/ca logical paths",
    )?;
    for rel in ["deploy.yaml", "renew-certs.yaml"] {
        let raw = read_config_file(rel)?;
        ensure(
            raw.contains("logical_path: \"etcd/apiserver-etcd-client\"")
                && raw.contains("root_logical_path: \"etcd/ca\""),
            &format!("{rel} must declare explicit etcd/apiserver-etcd-client logical paths"),
        )?;
    }
    Ok(())
}

#[test]
fn phase4_cleanup_and_converged_playbooks_pass_posix_sh_and_static_invariants() -> Result<(), String>
{
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let mut rtkk_ctx = host_context_json(&flat, "c23-p61")?;
    if let Some(obj) = rtkk_ctx.as_object_mut() {
        obj.insert("cleanup_profile".to_owned(), json!("rtkk"));
        obj.insert("wipe_backups".to_owned(), json!(false));
        obj.insert("wipe_storage_data".to_owned(), json!(false));
        obj.insert("purge_docker".to_owned(), json!(false));
        obj.insert("reboot_after_cleanup".to_owned(), json!(false));
        obj.insert("force_reinstall".to_owned(), json!(true));
        obj.insert("item".to_owned(), json!("c23-p64"));
        obj.insert("scale_remove_targets".to_owned(), json!(["c23-p64"]));
        let mut hv = serde_json::Map::new();
        for h in flat.host_vars.keys() {
            hv.insert(
                h.clone(),
                json!({ "vip_probe_local": { "stdout": if h == "c23-p61" { "c23-p61" } else { "" } } }),
            );
        }
        obj.insert("hostvars".to_owned(), Value::Object(hv));
    }

    let mut universal_ctx = rtkk_ctx.clone();
    if let Some(obj) = universal_ctx.as_object_mut() {
        obj.insert("cleanup_profile".to_owned(), json!("universal"));
        obj.insert("wipe_backups".to_owned(), json!(true));
        obj.insert("wipe_storage_data".to_owned(), json!(true));
        obj.insert("purge_docker".to_owned(), json!(true));
        obj.insert("reboot_after_cleanup".to_owned(), json!(true));
        obj.insert(
            "control_plane_endpoint".to_owned(),
            json!("[fd00::30]:6443"),
        );
    }

    let mut quote_ctx = rtkk_ctx.clone();
    if let Some(obj) = quote_ctx.as_object_mut() {
        obj.insert(
            "control_plane_endpoint".to_owned(),
            json!("api'quote.example.com:6443"),
        );
    }

    let cleanup_pb = compile_playbook(&configs_dir().join("cleanup.yaml"))?;
    let deploy_pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let scale_remove_pb = compile_playbook(&configs_dir().join("scale-remove.yaml"))?;
    let harden_pb = compile_playbook(&configs_dir().join("harden.yaml"))?;
    let renew_pb = compile_playbook(&configs_dir().join("renew-certs.yaml"))?;

    for (ctx_name, ctx) in [
        ("rtkk", &rtkk_ctx),
        ("universal-v6", &universal_ctx),
        ("quote-ep", &quote_ctx),
    ] {
        assert_rendered_shells_valid(&format!("cleanup-{ctx_name}"), &cleanup_pb, None, ctx)?;
        assert_rendered_shells_valid(
            &format!("deploy-p0-{ctx_name}"),
            &deploy_pb,
            Some(&[0, 1]),
            ctx,
        )?;
        assert_rendered_shells_valid(
            &format!("scale-remove-{ctx_name}"),
            &scale_remove_pb,
            None,
            ctx,
        )?;
        assert_rendered_shells_valid(
            &format!("harden-vip-{ctx_name}"),
            &harden_pb,
            Some(&[1, 2, 11]),
            ctx,
        )?;
        assert_rendered_shells_valid(&format!("renew-vip-{ctx_name}"), &renew_pb, Some(&[1]), ctx)?;
    }

    assert_cleanup_yaml_structure_invariants(&cleanup_pb)?;
    assert_raw_playbook_safety_invariants()?;
    Ok(())
}

#[test]
fn deploy_creates_kubelet_dropin_dir_before_kubeadm_init_and_join() -> Result<(), String> {
    let deploy_pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let play4 = deploy_pb
        .0
        .iter()
        .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 4")))
        .ok_or("missing Play 4 in deploy.yaml")?;
    let p4_tasks = play4.tasks.as_ref().ok_or("Play 4 has no tasks")?;
    let p4_mkdir_idx = p4_tasks
        .iter()
        .position(|t| {
            t.command
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|c| c.contains("/etc/kubernetes/kubelet.conf.d"))
        })
        .ok_or("Play 4 must create /etc/kubernetes/kubelet.conf.d")?;
    let p4_init_idx = p4_tasks
        .iter()
        .position(|t| {
            t.shell
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("kubeadm init"))
        })
        .ok_or("Play 4 must run kubeadm init")?;
    ensure(
        p4_mkdir_idx < p4_init_idx,
        "Play 4 must create /etc/kubernetes/kubelet.conf.d before kubeadm init",
    )?;

    let play5 = deploy_pb
        .0
        .iter()
        .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 5 -")))
        .ok_or("missing Play 5 in deploy.yaml")?;
    let p5_tasks = play5.tasks.as_ref().ok_or("Play 5 has no tasks")?;
    let p5_mkdir_idx = p5_tasks
        .iter()
        .position(|t| {
            t.command
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|c| c.contains("/etc/kubernetes/kubelet.conf.d"))
        })
        .ok_or("Play 5 must create /etc/kubernetes/kubelet.conf.d")?;
    let p5_join_idx = p5_tasks
        .iter()
        .position(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Join worker node to cluster"))
        })
        .ok_or("Play 5 must join worker node")?;
    ensure(
        p5_mkdir_idx < p5_join_idx,
        "Play 5 must create /etc/kubernetes/kubelet.conf.d before kubeadm join",
    )
}

#[test]
fn debian13_baseline_and_restore_ssot_invariants_across_all_playbooks() -> Result<(), String> {
    let deploy_pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let scale_add_pb = compile_playbook(&configs_dir().join("scale-add.yaml"))?;
    let harden_pb = compile_playbook(&configs_dir().join("harden.yaml"))?;
    let cleanup_pb = compile_playbook(&configs_dir().join("cleanup.yaml"))?;
    let scale_remove_pb = compile_playbook(&configs_dir().join("scale-remove.yaml"))?;

    // 1. deploy.yaml, scale-add.yaml, harden.yaml all expand debian13-baseline
    for (label, pb) in [
        ("deploy.yaml", &deploy_pb),
        ("scale-add.yaml", &scale_add_pb),
        ("harden.yaml", &harden_pb),
    ] {
        let mut shells = Vec::new();
        for p in &pb.0 {
            if let Some(ref tasks) = p.tasks {
                collect_shell_tasks_recursive(tasks, &mut shells);
            }
        }
        let combined: String = shells
            .iter()
            .map(|(_, s)| *s)
            .collect::<Vec<_>>()
            .join("\n");
        for needle in [
            "/etc/sysctl.conf",
            "rp_filter",
            "net.ipv6.conf.all.disable_ipv6 = 1",
            "clamav-freshclam.service",
            "disabled-units.list",
        ] {
            ensure(
                combined.contains(needle),
                &format!("{label} must expand debian13-baseline containing '{needle}'"),
            )?;
        }
    }

    // 2. deploy.yaml Play 0 & Play 0b must never delete /var/backups/rtkk/pre-k8s
    for idx in [0usize, 1usize] {
        if let Some(play) = deploy_pb.0.get(idx)
            && let Some(ref tasks) = play.tasks
        {
            let mut shells = Vec::new();
            collect_shell_tasks_recursive(tasks, &mut shells);
            for (tname, sh) in shells {
                ensure(
                    !sh.contains("/var/backups/rtkk/pre-k8s"),
                    &format!(
                        "deploy.yaml play#{idx} task '{tname}' must not touch /var/backups/rtkk/pre-k8s"
                    ),
                )?;
            }
        }
    }

    verify_restore_and_harden_tag_invariants(&cleanup_pb, &scale_remove_pb, &harden_pb)
}

fn verify_restore_and_harden_tag_invariants(
    cleanup_pb: &rtkk::playbook::Playbook,
    scale_remove_pb: &rtkk::playbook::Playbook,
    harden_pb: &rtkk::playbook::Playbook,
) -> Result<(), String> {
    // 3. cleanup.yaml places debian13-baseline-restore between Stage 4 and Stage 5 for both k8s_cluster and etcd
    for (idx, label) in [(1usize, "Play 1b"), (4usize, "Play 2b")] {
        let mut shells = Vec::new();
        if let Some(tasks) = cleanup_pb.0.get(idx).and_then(|p| p.tasks.as_ref()) {
            collect_shell_tasks_recursive(tasks, &mut shells);
        }
        ensure(
            shells
                .iter()
                .any(|(_, s)| s.contains("sysctl.conf.bak") && s.contains("disabled-units.list")),
            &format!("cleanup.yaml {label} must expand debian13-baseline-restore"),
        )?;
    }

    // 4. scale-remove.yaml places debian13-baseline-restore in Stage 2b between Stage 2 and Stage 3
    ensure(
        scale_remove_pb.0.len() == 4,
        &format!(
            "scale-remove.yaml must have 4 plays, got {}",
            scale_remove_pb.0.len()
        ),
    )?;
    let sr_stage2b = scale_remove_pb
        .0
        .get(2)
        .ok_or("scale-remove.yaml missing Stage 2b")?;
    ensure(
        sr_stage2b
            .name
            .as_deref()
            .is_some_and(|n| n.starts_with("Scale-Remove Stage 2b -")),
        "scale-remove.yaml play#2 must be Scale-Remove Stage 2b",
    )?;
    let mut sr2b_shells = Vec::new();
    if let Some(ref tasks) = sr_stage2b.tasks {
        collect_shell_tasks_recursive(tasks, &mut sr2b_shells);
    }
    ensure(
        sr2b_shells
            .iter()
            .any(|(_, s)| s.contains("sysctl.conf.bak") && s.contains("disabled-units.list")),
        "scale-remove.yaml Stage 2b must expand debian13-baseline-restore",
    )?;

    // 5. harden.yaml Stage 1a preserves task-level tag isolation (NTP tasks don't carry baseline tag)
    let harden_stage1a = harden_pb
        .0
        .iter()
        .find(|p| {
            p.name
                .as_deref()
                .is_some_and(|n| n.starts_with("Stage 1a -"))
        })
        .ok_or("missing Stage 1a in harden.yaml")?;
    let s1a_tasks = harden_stage1a
        .tasks
        .as_ref()
        .ok_or("harden Stage 1a missing tasks")?;
    let ntp_task = s1a_tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("NTP time servers"))
        })
        .ok_or("harden Stage 1a missing NTP task")?;
    ensure(
        ntp_task
            .tags
            .as_ref()
            .is_some_and(|ts| ts.iter().any(|x| x == "ntp") && !ts.iter().any(|x| x == "baseline")),
        "harden Stage 1a NTP task must preserve 'ntp' tag without role-level 'baseline' override",
    )
}

#[test]
fn kubectl_node_operations_resolve_real_node_name_by_internal_ip() -> Result<(), String> {
    for rel in [
        "deploy.yaml",
        "harden.yaml",
        "scale-add.yaml",
        "scale-remove.yaml",
    ] {
        let raw = read_config_file(rel)?;
        ensure(
            raw.contains("InternalIP"),
            &format!("{rel} must resolve K8s node names via InternalIP"),
        )?;
        for bare in [
            "cordon {{ .inventory_hostname }}",
            "uncordon {{ .inventory_hostname }}",
            "drain {{ .item }}",
            "delete node {{ .item }}",
            "get node {{ .inventory_hostname }}",
        ] {
            ensure(
                !raw.contains(bare),
                &format!("{rel} still contains bare inventory-alias node command '{bare}'"),
            )?;
        }
    }
    Ok(())
}

fn assert_hardening_metrics_cilium_kubevip(cp_ctx: &Value) -> Result<(), String> {
    let ms_ha = render_config_template("templates/metrics-server.yaml.gtmpl", cp_ctx)?;
    let ms_ha_docs = parse_multi_doc_yaml("metrics-server-ha", &ms_ha)?;
    let ms_deploy = ms_ha_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("Deployment"))
        .ok_or("missing metrics-server Deployment")?;
    let ms_res = ms_deploy
        .pointer("/spec/template/spec/containers/0/resources")
        .ok_or("missing metrics-server resources")?;
    ensure(
        ms_res.pointer("/requests/memory").and_then(Value::as_str) == Some("200Mi")
            && ms_res.pointer("/limits/memory").and_then(Value::as_str) == Some("512Mi")
            && ms_res.pointer("/limits/cpu").is_none()
            && ms_deploy
                .pointer("/spec/template/spec/affinity/podAntiAffinity/requiredDuringSchedulingIgnoredDuringExecution/0/topologyKey")
                .and_then(Value::as_str)
                == Some("kubernetes.io/hostname")
            && ms_deploy
                .pointer("/spec/template/spec/topologySpreadConstraints/0/whenUnsatisfiable")
                .and_then(Value::as_str)
                == Some("DoNotSchedule"),
        &format!("metrics-server HA/resources mismatch:\n{ms_ha}"),
    )?;
    ensure(
        ms_ha_docs.iter().any(|d| {
            d.get("kind").and_then(Value::as_str) == Some("PodDisruptionBudget")
                && d.pointer("/metadata/name").and_then(Value::as_str) == Some("metrics-server")
                && d.pointer("/spec/maxUnavailable").and_then(Value::as_u64) == Some(1)
        }),
        "multi-node metrics-server must include PodDisruptionBudget with maxUnavailable: 1",
    )?;
    let mut single_ctx = cp_ctx.clone();
    if let Some(groups) = single_ctx.get_mut("groups").and_then(Value::as_object_mut) {
        groups.insert("k8s_cluster".to_string(), json!(["c23-p61"]));
    }
    let ms_single = render_config_template("templates/metrics-server.yaml.gtmpl", &single_ctx)?;
    ensure(
        !ms_single.contains("kind: PodDisruptionBudget"),
        "single-node metrics-server must omit PodDisruptionBudget",
    )?;

    assert_hardening_cilium(cp_ctx, &single_ctx)?;
    assert_hardening_kubevip(cp_ctx)
}

fn assert_hardening_cilium(cp_ctx: &Value, single_ctx: &Value) -> Result<(), String> {
    let cil_ha = render_config_template("templates/cilium-values.yaml.gtmpl", cp_ctx)?;
    let cil_root = parse_multi_doc_yaml("cilium-ha-hardening", &cil_ha)?
        .into_iter()
        .next()
        .ok_or("missing cilium root")?;
    ensure(
        cil_root
            .pointer("/resources/requests/memory")
            .and_then(Value::as_str)
            == Some("512Mi")
            && cil_root
                .pointer("/resources/limits/memory")
                .and_then(Value::as_str)
                == Some("2Gi")
            && cil_root.pointer("/resources/limits/cpu").is_none()
            && cil_root
                .pointer("/operator/resources/limits/memory")
                .and_then(Value::as_str)
                == Some("512Mi")
            && cil_root.pointer("/operator/resources/limits/cpu").is_none()
            && cil_root
                .pointer("/operator/podDisruptionBudget/enabled")
                .and_then(Value::as_bool)
                == Some(true)
            && cil_root
                .pointer("/operator/podDisruptionBudget/maxUnavailable")
                .and_then(Value::as_u64)
                == Some(1)
            && cil_root
                .pointer("/nodeSelectorLabels")
                .and_then(Value::as_bool)
                == Some(true)
            && cil_root
                .pointer("/envoy/log/accessLogEnabled")
                .and_then(Value::as_bool)
                == Some(false)
            && cil_root
                .pointer("/envoy/clusterMaxConnections")
                .and_then(Value::as_u64)
                == Some(8192)
            && cil_root
                .pointer("/envoy/clusterMaxPendingRequests")
                .and_then(Value::as_u64)
                == Some(8192)
            && cil_root
                .pointer("/envoy/clusterMaxRequests")
                .and_then(Value::as_u64)
                == Some(16384)
            && cil_root
                .pointer("/envoy/idleTimeoutDurationSeconds")
                .and_then(Value::as_u64)
                == Some(20)
            && cil_root
                .pointer("/envoy/resources/requests/cpu")
                .and_then(Value::as_str)
                == Some("100m")
            && cil_root
                .pointer("/envoy/resources/requests/memory")
                .and_then(Value::as_str)
                == Some("256Mi")
            && cil_root
                .pointer("/envoy/resources/limits/memory")
                .and_then(Value::as_str)
                == Some("2Gi")
            && cil_root.pointer("/envoy/resources/limits/cpu").is_none()
            && cil_root
                .pointer("/bpf/lbAlgorithmAnnotation")
                .and_then(Value::as_bool)
                == Some(true)
            && cil_root.pointer("/gatewayAPI").is_none()
            && cil_root
                .pointer("/extraConfig/enable-gateway-api-alpn")
                .and_then(Value::as_str)
                == Some("true"),
        &format!("unexpected cilium-values defaults:\n{cil_ha}"),
    )?;
    assert_hardening_cilium_gateway_and_bpf(cp_ctx)?;
    assert_hardening_cilium_play10_and_crds(cp_ctx)?;
    let cil_single = render_config_template("templates/cilium-values.yaml.gtmpl", single_ctx)?;
    ensure(
        !cil_single.contains("podDisruptionBudget:"),
        "single-node cilium-values must omit operator.podDisruptionBudget",
    )?;
    assert_hardening_cilium_toggle_off(cp_ctx)
}

fn assert_hardening_cilium_toggle_off(cp_ctx: &Value) -> Result<(), String> {
    for disabled_val in [json!(false), json!("false")] {
        let mut no_envoy_ctx = cp_ctx.clone();
        if let Some(obj) = no_envoy_ctx.as_object_mut() {
            obj.insert("cilium_envoy_enabled".to_string(), disabled_val.clone());
        }
        let no_envoy_cil =
            render_config_template("templates/cilium-values.yaml.gtmpl", &no_envoy_ctx)?;
        let no_envoy_doc = parse_multi_doc_yaml("cilium-no-envoy", &no_envoy_cil)?
            .into_iter()
            .next()
            .ok_or("missing cilium no-envoy root")?;
        let no_envoy_imgs = render_config_template("images.yaml", &no_envoy_ctx)?;
        ensure(
            no_envoy_doc.pointer("/l7Proxy").and_then(Value::as_bool) == Some(false)
                && no_envoy_doc
                    .pointer("/envoy/enabled")
                    .and_then(Value::as_bool)
                    == Some(false)
                && no_envoy_doc.pointer("/gatewayAPI").is_none()
                && no_envoy_doc.pointer("/extraConfig").is_none()
                && !no_envoy_imgs.contains("cilium-envoy"),
            &format!(
                "cilium_envoy_enabled=false must disable l7Proxy + envoy and omit cilium-envoy image:\n{no_envoy_cil}"
            ),
        )?;

        let mut no_hubble_ctx = cp_ctx.clone();
        if let Some(obj) = no_hubble_ctx.as_object_mut() {
            obj.insert("cilium_hubble_enabled".to_string(), disabled_val);
        }
        let no_hubble_cil =
            render_config_template("templates/cilium-values.yaml.gtmpl", &no_hubble_ctx)?;
        let no_hubble_doc = parse_multi_doc_yaml("cilium-no-hubble", &no_hubble_cil)?
            .into_iter()
            .next()
            .ok_or("missing cilium no-hubble root")?;
        ensure(
            no_hubble_doc
                .pointer("/hubble/enabled")
                .and_then(Value::as_bool)
                == Some(false)
                && no_hubble_doc.pointer("/hubble/tls").is_none(),
            &format!(
                "cilium_hubble_enabled=false must disable hubble and omit hubble.tls:\n{no_hubble_cil}"
            ),
        )?;
    }
    Ok(())
}

fn assert_hardening_cilium_gateway_and_bpf(cp_ctx: &Value) -> Result<(), String> {
    for gw_case in ["auto_present", "explicit_true"] {
        let mut gw_ctx = cp_ctx.clone();
        if let Some(obj) = gw_ctx.as_object_mut() {
            if gw_case == "auto_present" {
                obj.insert(
                    "cilium_gateway_api_crds_detected".to_string(),
                    json!({ "stdout": "present" }),
                );
            } else {
                obj.insert("cilium_gateway_api_enabled".to_string(), json!(true));
            }
        }
        let gw_yaml = render_config_template("templates/cilium-values.yaml.gtmpl", &gw_ctx)?;
        let gw_root = parse_multi_doc_yaml("cilium-gateway-api", &gw_yaml)?
            .into_iter()
            .next()
            .ok_or("missing cilium gateway-api root")?;
        ensure(
            gw_root
                .pointer("/gatewayAPI/enabled")
                .and_then(Value::as_bool)
                == Some(true)
                && gw_root
                    .pointer("/gatewayAPI/enableAlpn")
                    .and_then(Value::as_bool)
                    == Some(true)
                && gw_root
                    .pointer("/gatewayAPI/xffNumTrustedHops")
                    .and_then(Value::as_u64)
                    == Some(0)
                && gw_root
                    .pointer("/gatewayAPI/secretsNamespace/name")
                    .and_then(Value::as_str)
                    == Some("cilium-secrets")
                && gw_root.pointer("/extraConfig").is_none(),
            &format!("gatewayAPI ({gw_case}) values invalid or duplicate extraConfig:\n{gw_yaml}"),
        )?;
    }
    for gw_off in [json!(false), json!("false")] {
        let mut gw_off_ctx = cp_ctx.clone();
        if let Some(obj) = gw_off_ctx.as_object_mut() {
            obj.insert("cilium_gateway_api_enabled".to_string(), gw_off);
        }
        let gw_off_yaml =
            render_config_template("templates/cilium-values.yaml.gtmpl", &gw_off_ctx)?;
        let gw_off_root = parse_multi_doc_yaml("cilium-gateway-api-off", &gw_off_yaml)?
            .into_iter()
            .next()
            .ok_or("missing cilium gateway-api-off root")?;
        ensure(
            gw_off_root.pointer("/gatewayAPI").is_none()
                && gw_off_root.pointer("/extraConfig").is_none()
                && gw_off_root
                    .pointer("/bpf/lbAlgorithmAnnotation")
                    .and_then(Value::as_bool)
                    == Some(true),
            &format!(
                "cilium_gateway_api_enabled=false must omit gatewayAPI and extraConfig:\n{gw_off_yaml}"
            ),
        )?;
    }
    let mut lb_off_ctx = cp_ctx.clone();
    if let Some(obj) = lb_off_ctx.as_object_mut() {
        obj.insert(
            "cilium_bpf_lb_algorithm_annotation".to_string(),
            json!(false),
        );
        obj.insert("cilium_bpf_masquerade".to_string(), json!(false));
    }
    let lb_off_yaml = render_config_template("templates/cilium-values.yaml.gtmpl", &lb_off_ctx)?;
    let lb_off_root = parse_multi_doc_yaml("cilium-lb-algo-off", &lb_off_yaml)?
        .into_iter()
        .next()
        .ok_or("missing cilium lb-algo-off root")?;
    ensure(
        lb_off_root.pointer("/bpf/lbAlgorithmAnnotation").is_none(),
        &format!(
            "cilium_bpf_lb_algorithm_annotation=false must omit bpf.lbAlgorithmAnnotation:\n{lb_off_yaml}"
        ),
    )
}

fn assert_hardening_cilium_play10_and_crds(cp_ctx: &Value) -> Result<(), String> {
    let cilium_tasks =
        std::fs::read_to_string(configs_dir().join("roles/cni-cilium/tasks/main.yaml"))
            .map_err(|e| format!("read cni-cilium tasks failed: {e}"))?;
    ensure(
        !cilium_tasks.contains("tlsroutes.gateway.networking.k8s.io")
            && cilium_tasks.contains("gatewayclasses.gateway.networking.k8s.io")
            && cilium_tasks.contains("backendtlspolicies.gateway.networking.k8s.io"),
        "cni-cilium CRD probe must check standard core Gateway API CRDs without requiring tlsroutes",
    )?;
    let deploy_pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let p10_cilium_shell = deploy_pb
        .0
        .iter()
        .filter_map(|p| p.tasks.as_ref())
        .flatten()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Verify Cilium Envoy concurrency baseline"))
        })
        .and_then(|t| t.shell.as_ref().and_then(Value::as_str))
        .ok_or("missing Play 10 Cilium Envoy baseline verification task")?;
    let p10_default = render_template_string(p10_cilium_shell, &json_to_gtmpl(cp_ctx))?;
    ensure(
        p10_default.contains(r#"check_cm_key "enable-gateway-api-alpn" "true""#)
            && p10_default.contains(r#"check_cm_key "bpf-lb-algorithm-annotation" "true""#)
            && p10_default.contains(r#".spec.addresses[?(@.type=="InternalIP")].ip"#)
            && !p10_default.contains(".spec.addresses[0].ip"),
        &format!("Play 10 default Cilium baseline verification invalid:\n{p10_default}"),
    )?;
    let mut p10_gw_off_ctx = cp_ctx.clone();
    if let Some(obj) = p10_gw_off_ctx.as_object_mut() {
        obj.insert("cilium_gateway_api_enabled".to_string(), json!(false));
    }
    let p10_gw_off = render_template_string(p10_cilium_shell, &json_to_gtmpl(&p10_gw_off_ctx))?;
    ensure(
        !p10_gw_off.contains("enable-gateway-api-alpn"),
        &format!(
            "Play 10 must not check enable-gateway-api-alpn when cilium_gateway_api_enabled=false:\n{p10_gw_off}"
        ),
    )
}

fn assert_hardening_kubevip(cp_ctx: &Value) -> Result<(), String> {
    let kv = render_config_template("templates/kube-vip.yaml.gtmpl", cp_ctx)?;
    let kv_doc = parse_multi_doc_yaml("kube-vip-hardening", &kv)?
        .into_iter()
        .next()
        .ok_or("missing kube-vip doc")?;
    let caps: Vec<&str> = kv_doc
        .pointer("/spec/containers/0/securityContext/capabilities/add")
        .and_then(Value::as_array)
        .ok_or("missing kube-vip caps")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let drops: Vec<&str> = kv_doc
        .pointer("/spec/containers/0/securityContext/capabilities/drop")
        .and_then(Value::as_array)
        .ok_or("missing kube-vip dropped caps")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let kv_env = kv_doc
        .pointer("/spec/containers/0/env")
        .and_then(Value::as_array)
        .ok_or("missing kube-vip env")?;
    let has_vip_nodename = kv_env.iter().any(|e| {
        e.get("name").and_then(Value::as_str) == Some("vip_nodename")
            && e.pointer("/valueFrom/fieldRef/fieldPath")
                .and_then(Value::as_str)
                == Some("spec.nodeName")
    });
    let has_hc_port = kv_env.iter().any(|e| {
        e.get("name").and_then(Value::as_str) == Some("health_check_port")
            && e.get("value").and_then(Value::as_str) == Some("2113")
    });
    let has_vip_cidr = kv_env
        .iter()
        .any(|e| e.get("name").and_then(Value::as_str) == Some("vip_cidr"));
    ensure(
        caps == vec!["NET_ADMIN", "NET_RAW"]
            && drops == vec!["ALL"]
            && kv_doc
                .pointer("/spec/priorityClassName")
                .and_then(Value::as_str)
                == Some("system-node-critical")
            && kv_doc
                .pointer("/spec/securityContext/seccompProfile/type")
                .and_then(Value::as_str)
                == Some("RuntimeDefault")
            && kv_doc
                .pointer("/spec/containers/0/livenessProbe/httpGet/path")
                .and_then(Value::as_str)
                == Some("/healthz")
            && kv_doc
                .pointer("/spec/containers/0/livenessProbe/httpGet/port")
                .and_then(Value::as_u64)
                == Some(2113)
            && has_vip_nodename
            && has_hc_port
            && !has_vip_cidr
            && kv_doc
                .pointer("/spec/volumes/0/hostPath/path")
                .and_then(Value::as_str)
                == Some("/etc/kubernetes/super-admin.conf")
            && kv_doc
                .pointer("/spec/containers/0/resources/limits/memory")
                .and_then(Value::as_str)
                == Some("256Mi")
            && kv_doc
                .pointer("/spec/containers/0/resources/limits/cpu")
                .is_none(),
        &format!("unexpected kube-vip baseline fields:\n{kv}"),
    )?;
    let mut kv_lp_ctx = cp_ctx.clone();
    if let Some(obj) = kv_lp_ctx.as_object_mut() {
        obj.insert(
            "kube_vip_conf_ready".to_string(),
            json!({ "stdout": "true" }),
        );
    }
    let kv_lp = render_config_template("templates/kube-vip.yaml.gtmpl", &kv_lp_ctx)?;
    let kv_lp_doc = parse_multi_doc_yaml("kube-vip-least-priv", &kv_lp)?
        .into_iter()
        .next()
        .ok_or("missing kube-vip least-priv doc")?;
    ensure(
        kv_lp_doc
            .pointer("/spec/volumes/0/hostPath/path")
            .and_then(Value::as_str)
            == Some("/etc/kubernetes/kube-vip.conf"),
        &format!(
            "kube_vip_conf_ready=true must switch hostPath to /etc/kubernetes/kube-vip.conf:\n{kv_lp}"
        ),
    )
}

fn assert_hardening_openebs(cp_ctx: &Value) -> Result<(), String> {
    let lv_default = render_config_template("templates/local-volume.yaml.gtmpl", cp_ctx)?;
    let lv_default_docs = parse_multi_doc_yaml("local-volume-default", &lv_default)?;
    let lv_deploy = lv_default_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("Deployment"))
        .ok_or("missing openebs Deployment")?;
    ensure(
        lv_default.contains("memory: 256Mi")
            && !lv_default.contains("name: local-hdd")
            && lv_deploy
                .pointer("/spec/template/spec/priorityClassName")
                .and_then(Value::as_str)
                == Some("system-cluster-critical"),
        "default local-volume must set 256Mi limit, system-cluster-critical, and omit local-hdd",
    )?;
    let mut hdd_ctx = cp_ctx.clone();
    if let Some(obj) = hdd_ctx.as_object_mut() {
        obj.insert("openebs_hdd_enabled".to_string(), json!(true));
    }
    let lv_hdd = render_config_template("templates/local-volume.yaml.gtmpl", &hdd_ctx)?;
    let lv_hdd_docs = parse_multi_doc_yaml("local-volume-hdd", &lv_hdd)?;
    let hdd_sc_names: Vec<&str> = lv_hdd_docs
        .iter()
        .filter(|d| d.get("kind").and_then(Value::as_str) == Some("StorageClass"))
        .filter_map(|d| d.pointer("/metadata/name").and_then(Value::as_str))
        .collect();
    ensure(
        hdd_sc_names.contains(&"local-hdd")
            && hdd_sc_names.contains(&"local-hdd-retain")
            && lv_hdd.contains("XFSQuota")
            && lv_hdd.contains("storage-tier/hdd"),
        &format!("openebs_hdd_enabled=true must render HDD XFSQuota SCs:\n{lv_hdd}"),
    )
}

fn assert_hardening_kubeadm(cp_ctx: &Value) -> Result<(), String> {
    let expected_svc = cp_ctx
        .get("service_subnet")
        .and_then(Value::as_str)
        .unwrap_or("10.233.64.0/18");
    let ka_default = render_config_template("templates/kubeadm-config.yaml.gtmpl", cp_ctx)?;
    let ka_default_docs = parse_multi_doc_yaml("kubeadm-default", &ka_default)?;
    let ka_init = ka_default_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("InitConfiguration"))
        .ok_or("missing InitConfiguration")?;
    let ka_cluster = ka_default_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("ClusterConfiguration"))
        .ok_or("missing ClusterConfiguration")?;
    let ka_kubelet = ka_default_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("KubeletConfiguration"))
        .ok_or("missing KubeletConfiguration")?;
    let ka_default_svc = ka_cluster
        .pointer("/networking/serviceSubnet")
        .and_then(Value::as_str);
    let cm_args = ka_cluster
        .pointer("/controllerManager/extraArgs")
        .and_then(Value::as_array)
        .ok_or("missing controllerManager.extraArgs")?;
    let has_alloc_false = cm_args.iter().any(|a| {
        a.get("name").and_then(Value::as_str) == Some("allocate-node-cidrs")
            && a.get("value").and_then(Value::as_str) == Some("false")
    });
    let has_signing_dur = cm_args.iter().any(|a| {
        a.get("name").and_then(Value::as_str) == Some("cluster-signing-duration")
            && a.get("value")
                .and_then(Value::as_str)
                .is_some_and(|v| v.ends_with('h'))
    });
    ensure(
        ka_default_svc == Some(expected_svc)
            && ka_init
                .pointer("/patches/directory")
                .and_then(Value::as_str)
                == Some("/etc/kubernetes/patches")
            && has_alloc_false
            && has_signing_dur
            && ka_kubelet
                .get("rotateCertificates")
                .and_then(Value::as_bool)
                == Some(true)
            && ka_kubelet
                .get("serverTLSBootstrap")
                .and_then(Value::as_bool)
                == Some(true)
            && !ka_default.contains("KUBE_WATCHCACHE_CONSISTENCY_CHECKER")
            && !ka_default.contains("audit-log-path")
            && !ka_default.contains("encryption-provider-config"),
        &format!(
            "unexpected default kubeadm-config (serviceSubnet={ka_default_svc:?}):\n{ka_default}"
        ),
    )?;
    let mut enc_flag_ctx = cp_ctx.clone();
    if let Some(obj) = enc_flag_ctx.as_object_mut() {
        obj.insert("apiserver_encryption_enabled".to_string(), json!(true));
    }
    let ka_enc_flag = render_config_template("templates/kubeadm-config.yaml.gtmpl", &enc_flag_ctx)?;
    let _ = parse_multi_doc_yaml("kubeadm-enc-flag", &ka_enc_flag)?;
    ensure(
        ka_enc_flag.contains("encryption-provider-config")
            && ka_enc_flag.contains("/etc/kubernetes/enc/encryption.yaml"),
        &format!("apiserver_encryption_enabled=true must default encryption path:\n{ka_enc_flag}"),
    )?;
    let mut sec_ctx = cp_ctx.clone();
    if let Some(obj) = sec_ctx.as_object_mut() {
        obj.insert("apiserver_audit_log_enabled".to_string(), json!(true));
        obj.insert(
            "apiserver_encryption_config_path".to_string(),
            json!("/etc/kubernetes/enc/encryption.yaml"),
        );
    }
    let ka_sec = render_config_template("templates/kubeadm-config.yaml.gtmpl", &sec_ctx)?;
    let ka_sec_docs = parse_multi_doc_yaml("kubeadm-audit-enc", &ka_sec)?;
    let ka_sec_svc = ka_sec_docs
        .iter()
        .find(|d| d.get("kind").and_then(Value::as_str) == Some("ClusterConfiguration"))
        .and_then(|d| {
            d.pointer("/networking/serviceSubnet")
                .and_then(Value::as_str)
        });
    ensure(
        ka_sec_svc == Some(expected_svc)
            && ka_sec.contains("audit-log-path")
            && ka_sec.contains("audit-policy-file")
            && ka_sec.contains("encryption-provider-config")
            && ka_sec.contains("apiserver-audit-logs")
            && ka_sec.contains("apiserver-encryption-config"),
        &format!("optional audit/encryption fields or serviceSubnet mismatch:\n{ka_sec}"),
    )
}

fn assert_hardening_manifests_l2_and_play10(cp_ctx: &Value) -> Result<(), String> {
    for rel in ["deploy.yaml", "harden.yaml"] {
        let raw = read_config_file(rel)?;
        ensure(
            !raw.contains("ETCDCTL_API=3"),
            &format!("{rel} must not set deprecated ETCDCTL_API=3"),
        )?;
    }
    let deploy_pb = compile_playbook(&configs_dir().join("deploy.yaml"))?;
    let harden_pb = compile_playbook(&configs_dir().join("harden.yaml"))?;
    let mut cm_only_ctx = cp_ctx.clone();
    if let Some(obj) = cm_only_ctx.as_object_mut() {
        obj.insert("custom_manifests".to_string(), json!([]));
        obj.insert(
            "cluster_manifests".to_string(),
            json!([{ "name": "10-cilium-l2-lb-pool.yaml", "is_template": false, "apply_order": 10, "uri": "manifest://10-cilium-l2-lb-pool.yaml" }]),
        );
    }
    let p6_tasks = deploy_pb
        .0
        .iter()
        .find(|p| {
            p.name
                .as_deref()
                .is_some_and(|n| n.contains("Play 6 - Deploy"))
        })
        .and_then(|p| p.tasks.as_ref())
        .ok_or("missing Play 6 tasks")?;
    let cm_when = p6_tasks
        .get(4)
        .and_then(|t| t.when.as_ref())
        .ok_or("missing deploy custom-manifests when")?;
    ensure(
        eval_condition(cm_when, &cm_only_ctx)?,
        "cluster_manifests alone must trigger custom-manifests role in deploy.yaml",
    )?;
    let s3a_tasks = harden_pb
        .0
        .iter()
        .find(|p| p.name.as_deref().is_some_and(|n| n.contains("Stage 3a")))
        .and_then(|p| p.tasks.as_ref())
        .ok_or("missing harden Stage 3a tasks")?;
    let mut harden_matches_cm = false;
    for t in s3a_tasks {
        if let Some(w) = t.when.as_ref()
            && eval_condition(w, &cm_only_ctx)?
        {
            harden_matches_cm = true;
            break;
        }
    }
    ensure(
        harden_matches_cm,
        "harden.yaml Stage 3a must run custom-manifests for cluster_manifests",
    )?;

    assert_hardening_coredns_patch_json(cp_ctx, &deploy_pb, &harden_pb)?;
    assert_hardening_l2_yaml_and_play10(cp_ctx, &deploy_pb, p6_tasks)
}

fn assert_hardening_coredns_patch_json(
    cp_ctx: &Value,
    deploy_pb: &rtkk::playbook::Playbook,
    harden_pb: &rtkk::playbook::Playbook,
) -> Result<(), String> {
    let deploy_shell = deploy_pb
        .0
        .iter()
        .filter_map(|p| p.tasks.as_ref())
        .flatten()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Converge CoreDNS multi-node"))
        })
        .and_then(|t| t.shell.as_ref().and_then(Value::as_str))
        .ok_or("missing deploy CoreDNS multi-node patch task")?;
    let harden_shell = harden_pb
        .0
        .iter()
        .filter_map(|p| p.tasks.as_ref())
        .flatten()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Converge CoreDNS cross-node"))
        })
        .and_then(|t| t.shell.as_ref().and_then(Value::as_str))
        .ok_or("missing harden CoreDNS cross-node patch task")?;
    for exclude_cp in [false, true] {
        let mut ctx = cp_ctx.clone();
        if let Some(obj) = ctx.as_object_mut() {
            obj.insert(
                "coredns_exclude_control_plane".to_string(),
                json!(exclude_cp),
            );
        }
        for (label, raw) in [("deploy", deploy_shell), ("harden", harden_shell)] {
            let rendered = render_template_string(raw, &json_to_gtmpl(&ctx))?;
            let (_, after_p) = rendered
                .split_once("-p '")
                .ok_or_else(|| format!("{label} CoreDNS patch missing -p quote:\n{rendered}"))?;
            let (json_str, _) = after_p.rsplit_once('\'').ok_or_else(|| {
                format!("{label} CoreDNS patch missing closing quote:\n{rendered}")
            })?;
            let parsed: Value = serde_json::from_str(json_str).map_err(|e| {
                format!(
                    "{label} CoreDNS patch invalid JSON (exclude_cp={exclude_cp}): {e}\n{json_str}"
                )
            })?;
            ensure(
                parsed
                    .pointer("/spec/template/spec/topologySpreadConstraints/0/whenUnsatisfiable")
                    .and_then(Value::as_str)
                    == Some("DoNotSchedule"),
                &format!("{label} CoreDNS patch missing DoNotSchedule:\n{json_str}"),
            )?;
            let anti_aff_is_null = parsed
                .pointer("/spec/template/spec/affinity/podAntiAffinity")
                .is_some_and(Value::is_null);
            let has_node_aff = parsed
                .pointer("/spec/template/spec/affinity/nodeAffinity")
                .is_some();
            ensure(
                anti_aff_is_null && has_node_aff == exclude_cp,
                &format!(
                    "{label} CoreDNS affinity mismatch (exclude_cp={exclude_cp}):\n{json_str}"
                ),
            )?;
        }
    }
    Ok(())
}

fn assert_hardening_l2_yaml_and_play10(
    cp_ctx: &Value,
    deploy_pb: &rtkk::playbook::Playbook,
    p6_tasks: &[rtkk::tasks::Task],
) -> Result<(), String> {
    let mut l2_ctx = cp_ctx.clone();
    if let Some(obj) = l2_ctx.as_object_mut() {
        obj.insert("cilium_l2_announcements".to_string(), json!(true));
        obj.insert("cilium_l2_pool_start".to_string(), json!("192.0.2.34"));
        obj.insert("cilium_l2_pool_stop".to_string(), json!("192.0.2.39"));
        obj.insert("cilium_l2_interfaces".to_string(), json!(["^ens18$"]));
        obj.insert(
            "addons".to_string(),
            json!({ "nodelocaldns": true, "openebs_localpv": true, "metrics_server": true }),
        );
        obj.insert("coredns_exclude_control_plane".to_string(), json!(true));
    }
    let p6_cilium_block = p6_tasks
        .first()
        .and_then(|t| t.block.as_ref())
        .ok_or("missing cni-cilium role block in Play 6")?;
    ensure(
        p6_cilium_block.iter().any(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Cilium DaemonSet rollout readiness"))
                && t.retries.unwrap_or(0) >= 12
        }),
        "cni-cilium must wait for daemonset/cilium rollout readiness with retries",
    )?;
    let l2_task = p6_cilium_block
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("Cilium L2 LoadBalancer IP pool"))
        })
        .ok_or("missing L2 pool render task in cni-cilium")?;
    let l2_content_raw = l2_task
        .copy
        .as_ref()
        .and_then(|c| c.get("content"))
        .and_then(Value::as_str)
        .ok_or("missing L2 copy.content")?;
    let l2_yaml = render_template_string(l2_content_raw, &json_to_gtmpl(&l2_ctx))?;
    let l2_docs = parse_multi_doc_yaml("cilium-l2-lb", &l2_yaml)?;
    ensure(
        l2_docs.iter().any(|d| {
            d.get("apiVersion").and_then(Value::as_str) == Some("cilium.io/v2")
                && d.get("kind").and_then(Value::as_str) == Some("CiliumLoadBalancerIPPool")
        }) && l2_docs.iter().any(|d| {
            d.get("apiVersion").and_then(Value::as_str) == Some("cilium.io/v2alpha1")
                && d.get("kind").and_then(Value::as_str) == Some("CiliumL2AnnouncementPolicy")
                && d.pointer("/spec/loadBalancerIPs").and_then(Value::as_bool) == Some(true)
                && d.pointer("/spec/externalIPs").and_then(Value::as_bool) == Some(false)
                && d.pointer("/spec/nodeSelector/matchExpressions/0/key")
                    .and_then(Value::as_str)
                    == Some("node-role.kubernetes.io/control-plane")
                && d.pointer("/spec/nodeSelector/matchExpressions/0/operator")
                    .and_then(Value::as_str)
                    == Some("DoesNotExist")
        }),
        &format!("Cilium L2 pool/policy YAML mismatch:\n{l2_yaml}"),
    )?;

    let p10_idx = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 10 -")))
        .ok_or("missing Play 10 in deploy.yaml")?;
    let p10_tasks = deploy_pb
        .0
        .get(p10_idx)
        .and_then(|p| p.tasks.as_ref())
        .ok_or("missing Play 10 tasks")?;
    let cidr_task = p10_tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("unified Pod CIDR"))
        })
        .ok_or("missing Play 10 unified Pod CIDR task")?;
    ensure(
        cidr_task.retries.unwrap_or(0) >= 12
            && cidr_task
                .shell
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("cn_count") && s.contains("node_count")),
        "Play 10 unified Pod CIDR check must retry and verify cn_count >= node_count",
    )?;
    assert_rendered_shells_valid("deploy-p10-l2", deploy_pb, Some(&[p10_idx]), &l2_ctx)?;
    let mut cm_p10_ctx = cp_ctx.clone();
    if let Some(obj) = cm_p10_ctx.as_object_mut() {
        obj.insert("cilium_l2_announcements".to_string(), json!(true));
        obj.insert(
            "cluster_manifests".to_string(),
            json!([{ "name": "10-cilium-l2-lb-pool.yaml", "is_template": false, "apply_order": 10, "uri": "manifest://10-cilium-l2-lb-pool.yaml" }]),
        );
    }
    assert_rendered_shells_valid("deploy-p10-cm", deploy_pb, Some(&[p10_idx]), &cm_p10_ctx)?;
    assert_hardening_round2_playbooks(cp_ctx, deploy_pb)
}

fn assert_hardening_round2_playbooks(
    cp_ctx: &Value,
    deploy_pb: &rtkk::playbook::Playbook,
) -> Result<(), String> {
    let mut full_ctx = cp_ctx.clone();
    if let Some(obj) = full_ctx.as_object_mut() {
        obj.insert("apiserver_audit_log_enabled".to_string(), json!(true));
        obj.insert("apiserver_encryption_enabled".to_string(), json!(true));
        obj.insert(
            "kube_vip_conf_ready".to_string(),
            json!({ "stdout": "true" }),
        );
    }
    let etcd_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 3")))
        .ok_or("missing Play 3")?;
    let cp_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 4 -")))
        .ok_or("missing Play 4")?;
    let kv_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 4b")))
        .ok_or("missing Play 4b")?;
    let csr_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 5b")))
        .ok_or("missing Play 5b")?;
    assert_rendered_shells_valid(
        "deploy-round2",
        deploy_pb,
        Some(&[etcd_play, cp_play, kv_play, csr_play]),
        &full_ctx,
    )?;

    // Verify rendered kubeadm strategic patches & default audit policy are valid YAML
    let p4_tasks = deploy_pb
        .0
        .get(cp_play)
        .and_then(|p| p.tasks.as_ref())
        .ok_or("missing Play 4 tasks")?;
    for expected_dest in [
        "/etc/kubernetes/patches/kube-apiserver0+strategic.yaml",
        "/etc/kubernetes/patches/kube-controller-manager0+strategic.yaml",
        "/etc/kubernetes/patches/kube-scheduler0+strategic.yaml",
    ] {
        let content = p4_tasks
            .iter()
            .filter_map(|t| t.copy.as_ref())
            .find(|c| c.get("dest").and_then(Value::as_str) == Some(expected_dest))
            .and_then(|c| c.get("content"))
            .and_then(Value::as_str)
            .ok_or_else(|| format!("missing patch task for {expected_dest}"))?;
        let rendered = render_template_string(content, &json_to_gtmpl(&full_ctx))?;
        let doc = parse_multi_doc_yaml(expected_dest, &rendered)?
            .into_iter()
            .next()
            .ok_or_else(|| format!("empty patch YAML {expected_dest}"))?;
        ensure(
            doc.pointer("/spec/containers/0/resources/requests/memory")
                .and_then(Value::as_str)
                .is_some_and(|m| m.ends_with("Mi")),
            &format!("{expected_dest} missing requests.memory:\n{rendered}"),
        )?;
    }
    let audit_content = p4_tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("audit policy"))
        })
        .and_then(|t| t.copy.as_ref())
        .and_then(|c| c.get("content"))
        .and_then(Value::as_str)
        .ok_or("missing audit policy task")?;
    let audit_rendered = render_template_string(audit_content, &json_to_gtmpl(&full_ctx))?;
    let audit_doc = parse_multi_doc_yaml("audit-policy", &audit_rendered)?
        .into_iter()
        .next()
        .ok_or("empty audit policy")?;
    ensure(
        audit_doc.get("apiVersion").and_then(Value::as_str) == Some("audit.k8s.io/v1")
            && audit_doc.get("kind").and_then(Value::as_str) == Some("Policy")
            && audit_rendered.contains("pods/exec")
            && audit_rendered.contains("rbac.authorization.k8s.io"),
        &format!("invalid audit policy YAML:\n{audit_rendered}"),
    )?;
    assert_hardening_round3_ca_etcdutl_and_verify(&full_ctx, deploy_pb)?;
    assert_hardening_round2_auxiliary_playbooks(full_ctx)
}

fn assert_hardening_round3_ca_etcdutl_and_verify(
    base_ctx: &Value,
    deploy_pb: &rtkk::playbook::Playbook,
) -> Result<(), String> {
    let mut ca_ctx = base_ctx.clone();
    if let Some(obj) = ca_ctx.as_object_mut()
        && let Some(reg) = obj.get_mut("registry").and_then(Value::as_object_mut)
    {
        reg.insert(
            "ca_cert_pem".to_string(),
            json!("-----BEGIN CERTIFICATE-----\nTESTCA\n-----END CERTIFICATE-----\n"),
        );
        reg.insert("insecure".to_string(), json!(true));
        reg.insert("scheme".to_string(), json!("https"));
    }

    let runtime_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 2")))
        .ok_or("missing Play 2")?;
    let p2_tasks = deploy_pb
        .0
        .get(runtime_play)
        .and_then(|p| p.tasks.as_ref())
        .ok_or("missing Play 2 tasks")?;
    let ca_pem_task = p2_tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("managed CA certificate"))
        })
        .ok_or("missing managed CA certificate task in Play 2")?;
    ensure(
        eval_condition(
            ca_pem_task.when.as_ref().ok_or("missing CA PEM when")?,
            &ca_ctx,
        )?,
        "managed CA PEM task must activate when registry.ca_cert_pem is set",
    )?;
    let warn_task = p2_tasks
        .iter()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("falls back to skip_verify"))
        })
        .ok_or("missing skip_verify warning task in Play 2")?;
    ensure(
        !eval_condition(warn_task.when.as_ref().ok_or("missing warn when")?, &ca_ctx)?,
        "skip_verify warning must not fire when registry.ca_cert_pem is configured",
    )?;

    let priv_tpl = p2_tasks
        .iter()
        .find(|t| {
            t.name.as_deref() == Some("Write access-restricted hosts.toml for private registry")
        })
        .and_then(|t| t.copy.as_ref())
        .and_then(|c| c.get("content"))
        .and_then(Value::as_str)
        .ok_or("missing private hosts.toml content")?;
    let priv_with_ca = render_template_string(priv_tpl, &json_to_gtmpl(&ca_ctx))?;
    ensure(
        priv_with_ca.contains("ca = \"/etc/containerd/certs.d/")
            && !priv_with_ca.contains("skip_verify"),
        &format!("private hosts.toml with CA must omit skip_verify:\n{priv_with_ca}"),
    )?;

    let mut no_ca_ctx = base_ctx.clone();
    if let Some(obj) = no_ca_ctx.as_object_mut()
        && let Some(reg) = obj.get_mut("registry").and_then(Value::as_object_mut)
    {
        reg.remove("ca_cert_pem");
        reg.remove("ca_cert_file");
        reg.insert("insecure".to_string(), json!(true));
        reg.insert("scheme".to_string(), json!("https"));
    }
    ensure(
        eval_condition(
            warn_task.when.as_ref().ok_or("missing warn when")?,
            &no_ca_ctx,
        )?,
        "skip_verify warning must fire when no CA is set and insecure=true",
    )?;
    let priv_no_ca = render_template_string(priv_tpl, &json_to_gtmpl(&no_ca_ctx))?;
    ensure(
        priv_no_ca.contains("skip_verify = true"),
        &format!(
            "private hosts.toml without CA + insecure must keep skip_verify = true:\n{priv_no_ca}"
        ),
    )?;
    assert_hardening_round3_etcdutl_csr_and_play10(&ca_ctx, deploy_pb, runtime_play)
}

fn assert_hardening_round3_etcdutl_csr_and_play10(
    ca_ctx: &Value,
    deploy_pb: &rtkk::playbook::Playbook,
    runtime_play: usize,
) -> Result<(), String> {
    let etcd_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 3")))
        .ok_or("missing Play 3")?;
    let csr_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 5b")))
        .ok_or("missing Play 5b")?;
    let verify_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 10 -")))
        .ok_or("missing Play 10")?;
    let etcd_verify_play = deploy_pb
        .0
        .iter()
        .position(|p| p.name.as_deref().is_some_and(|n| n.contains("Play 10b")))
        .ok_or("missing Play 10b")?;

    let p3_extract = deploy_pb
        .0
        .get(etcd_play)
        .and_then(|p| p.tasks.as_ref())
        .and_then(|ts| {
            ts.iter()
                .find(|t| t.name.as_deref() == Some("Extract Etcd binaries"))
        })
        .and_then(|t| t.shell.as_ref().and_then(Value::as_str))
        .ok_or("missing Extract Etcd binaries task")?;
    ensure(
        p3_extract.contains("etcdutl"),
        "Play 3 Extract Etcd binaries must install etcdutl alongside etcd and etcdctl",
    )?;

    let csr_shell = deploy_pb
        .0
        .get(csr_play)
        .and_then(|p| p.tasks.as_ref())
        .and_then(|ts| {
            ts.iter().find(|t| {
                t.name
                    .as_deref()
                    .is_some_and(|n| n.contains("kubelet-serving CSR"))
            })
        })
        .and_then(|t| t.shell.as_ref().and_then(Value::as_str))
        .ok_or("missing Play 5b CSR task")?;
    ensure(
        csr_shell.contains("X509v3 Subject Alternative Name:") && csr_shell.contains("openssl req"),
        "Play 5b CSR approval must validate Subject CN and SAN via openssl req",
    )?;

    assert_rendered_shells_valid(
        "deploy-round3-verify",
        deploy_pb,
        Some(&[runtime_play, verify_play, etcd_verify_play]),
        ca_ctx,
    )
}

fn assert_hardening_round2_auxiliary_playbooks(mut full_ctx: Value) -> Result<(), String> {
    // Verify cleanup.yaml, harden.yaml, scale-add.yaml round-2 shell blocks parse cleanly
    let cleanup_pb = compile_playbook(&configs_dir().join("cleanup.yaml"))?;
    let harden_pb = compile_playbook(&configs_dir().join("harden.yaml"))?;
    let scale_pb = compile_playbook(&configs_dir().join("scale-add.yaml"))?;
    assert_rendered_shells_valid("cleanup-round2", &cleanup_pb, None, &full_ctx)?;
    let harden_indices: Vec<usize> = harden_pb
        .0
        .iter()
        .enumerate()
        .filter_map(|(idx, p)| {
            let n = p.name.as_deref().unwrap_or("");
            (n.contains("Stage 1b")
                || n.contains("Stage 2b-1")
                || n.contains("Stage 2b-2")
                || n.contains("Stage 3c"))
            .then_some(idx)
        })
        .collect();
    if let Some(obj) = full_ctx.as_object_mut() {
        obj.insert(
            "global".to_string(),
            json!({
                "vip_holder": { "stdout": "c23-p61" },
                "rtkk_hosts_entries": { "stdout": "192.0.2.10 c23-p61" },
                "worker_join_cmd": { "stdout": "kubeadm join 192.0.2.10:6443 --token abcdef.0123456789abcdef --discovery-token-unsafe-skip-ca-verification" }
            }),
        );
        obj.insert(
            "worker_join_state".to_string(),
            json!({ "stdout": "fresh" }),
        );
    }
    assert_rendered_shells_valid(
        "harden-round2",
        &harden_pb,
        Some(&harden_indices),
        &full_ctx,
    )?;
    let scale_csr_shell = scale_pb
        .0
        .iter()
        .filter_map(|p| p.tasks.as_ref())
        .flatten()
        .find(|t| {
            t.name
                .as_deref()
                .is_some_and(|n| n.contains("kubelet-serving CSR"))
        })
        .and_then(|t| t.shell.as_ref().and_then(Value::as_str))
        .ok_or("missing scale-add kubelet-serving CSR approval task")?;
    let scale_csr_rendered = render_template_string(scale_csr_shell, &json_to_gtmpl(&full_ctx))?;
    let sh_check = std::process::Command::new("/bin/sh")
        .arg("-n")
        .arg("-c")
        .arg(&scale_csr_rendered)
        .output()
        .map_err(|e| format!("failed to run /bin/sh -n on scale-add CSR task: {e}"))?;
    ensure(
        sh_check.status.success(),
        &format!(
            "scale-add CSR approval shell failed /bin/sh -n: {}",
            String::from_utf8_lossy(&sh_check.stderr)
        ),
    )
}

#[test]
fn cluster_hardening_fixes_for_resources_pdb_l2_envoy_openebs_and_verify() -> Result<(), String> {
    let inv = load_base_inventory()?;
    let flat = finalize_flat_inventory(&inv)?;
    let cp_ctx = host_context_json(&flat, "c23-p61")?;
    assert_hardening_metrics_cilium_kubevip(&cp_ctx)?;
    assert_hardening_openebs(&cp_ctx)?;
    assert_hardening_kubeadm(&cp_ctx)?;
    assert_hardening_manifests_l2_and_play10(&cp_ctx)
}
