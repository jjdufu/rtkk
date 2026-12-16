//! Integration and adversarial tests for the diskless execution engine, controlled URIs,
//! in-memory PKI, and encrypted SSH key/passphrase injection (Stage 3.2).

use rtkk::connector::{Connector, LocalConnector};
use rtkk::db::models::{
    ClusterStatus, CreateClusterInput, CreateRevisionInput, RevisionSource, UpsertManifestInput,
};
use rtkk::db::{AssetStore, DataDirLayout, SqliteStore};
use rtkk::inventory::load_inventory_from_cluster_store;
use rtkk::playbook::{
    ExecutionEngine, compile_playbook_from_store, extract_playbook_outline_from_store,
};
use rtkk::tasks::{Task, TaskExecutionContext, execute_task_module_with_context};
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
        let path = std::env::temp_dir().join(format!("rtkk-diskless-{tag}-{nanos}-{rand_id:016x}"));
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

async fn setup_cluster_store(dir: &Path, cid: &str) -> Result<Arc<SqliteStore>, String> {
    let layout = DataDirLayout::new(dir.join("data"));
    let store = Arc::new(SqliteStore::open(layout).map_err(|e| e.to_string())?);
    store
        .create_cluster(CreateClusterInput {
            id: cid.to_owned(),
            name: format!("cluster-{cid}"),
            description: "diskless test".to_owned(),
            status: ClusterStatus::Configured,
            configured: true,
            monitor_enabled: false,
            monitor_interval_s: 300,
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(store)
}

#[tokio::test]
async fn compile_playbook_from_store_without_disk_configs() -> Result<(), String> {
    let dir = TempDir::new("compile")?;
    let store = setup_cluster_store(dir.path(), "cls_compile").await?;
    if dir.path().join("data/configs").exists() {
        return Err("configs/ directory must not exist on disk".to_owned());
    }

    let (pb, tpl_reg) = compile_playbook_from_store(store.as_ref(), "deploy").await?;
    if pb.0.is_empty() {
        return Err("compiled deploy playbook should not be empty".to_owned());
    }
    if tpl_reg.get("etcd.service.gtmpl")?.is_none()
        || tpl_reg.get("templates/etcd.service.gtmpl")?.is_none()
    {
        return Err(
            "expected builtin templates registered in isolated TemplateRegistry".to_owned(),
        );
    }

    let outline = extract_playbook_outline_from_store(store.as_ref(), "download").await?;
    if outline.plays.is_empty() || !outline.all_tags.iter().any(|t| t == "images") {
        return Err(format!("unexpected download outline: {outline:?}"));
    }
    Ok(())
}

async fn seed_diskless_assets(store: &SqliteStore, cid: &str) -> Result<(), String> {
    store
        .upsert_secret(cid, "registry_ca_crt", b"CA-BUNDLE-PEM\n".to_vec())
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_manifest(UpsertManifestInput {
            cluster_id: cid.to_owned(),
            name: "01-static.yaml".to_owned(),
            enabled: true,
            apply_order: 10,
            is_template: false,
            content: "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: demo\n".to_owned(),
        })
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_manifest(UpsertManifestInput {
            cluster_id: cid.to_owned(),
            name: "02-tmpl.yaml.gtmpl".to_owned(),
            enabled: true,
            apply_order: 20,
            is_template: true,
            content: "cluster: {{ .cluster_label }}\n".to_owned(),
        })
        .await
        .map_err(|e| e.to_string())?;
    std::fs::write(
        store.layout().downloads_bin_dir().join("sample-bin"),
        b"ELF-BINARY",
    )
    .map_err(|e| e.to_string())
}

async fn verify_diskless_copy_and_template(
    connector: &Connector,
    target_dir: &Path,
    host_vars: &mut serde_json::Value,
    task_ctx: &TaskExecutionContext,
) -> Result<(), String> {
    for (src, dest_rel) in [
        ("cert://etcd/ca#cert", "copied-ca.pem"),
        ("cert://etcd/ca#key", "copied-ca.key"),
        ("secret://registry_ca_crt", "harbor-ca.crt"),
        ("downloads://bin/sample-bin", "bin/sample-bin"),
        ("manifest://01-static.yaml", "addons/01-static.yaml"),
    ] {
        let dest = target_dir.join(dest_rel);
        let copy_task = Task {
            copy: Some(json!({
                "src": src,
                "dest": dest.to_string_lossy(),
                "mode": "0644"
            })),
            ..Task::default()
        };
        let r = execute_task_module_with_context(&copy_task, connector, host_vars, task_ctx)
            .await
            .map_err(|e| format!("copy {src} failed: {e}"))?;
        if !r.changed || !dest.is_file() {
            return Err(format!("copy {src} did not write {}", dest.display()));
        }
    }

    let tmpl_dest = target_dir.join("addons/02-tmpl.yaml");
    let tmpl_task = Task {
        template: Some(json!({
            "src": "manifest://02-tmpl.yaml.gtmpl",
            "dest": tmpl_dest.to_string_lossy(),
            "mode": "0644"
        })),
        ..Task::default()
    };
    execute_task_module_with_context(&tmpl_task, connector, host_vars, task_ctx)
        .await
        .map_err(|e| e.to_string())?;
    let rendered_manifest = std::fs::read_to_string(&tmpl_dest).map_err(|e| e.to_string())?;
    if rendered_manifest.trim() != "cluster: prod-east" {
        return Err(format!(
            "unexpected rendered manifest: {rendered_manifest:?}"
        ));
    }
    Ok(())
}

#[tokio::test]
async fn diskless_gen_cert_copy_template_and_fetch_zero_host_artifacts() -> Result<(), String> {
    let dir = TempDir::new("tasks")?;
    let store = setup_cluster_store(dir.path(), "cls_tasks").await?;
    let target_dir = dir.path().join("remote_node");
    std::fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
    seed_diskless_assets(&store, "cls_tasks").await?;

    let connector = Connector::Local(LocalConnector::new());
    let task_ctx = TaskExecutionContext {
        asset_store: Some(store.clone()),
        cluster_id: Some("cls_tasks".to_owned()),
    };
    let mut host_vars = json!({
        "inventory_hostname": "node-1",
        "ip": "10.0.0.11",
        "cluster_label": "prod-east"
    });

    let ca_cert_path = target_dir.join("etcd/ca.pem");
    let ca_key_path = target_dir.join("etcd/ca-key.pem");
    let ca_task = Task {
        gen_cert: Some(json!({
            "cn": "etcd-ca",
            "is_ca": true,
            "logical_path": "etcd/ca",
            "out_cert": ca_cert_path.to_string_lossy(),
            "out_key": ca_key_path.to_string_lossy(),
            "policy": "if_not_present"
        })),
        ..Task::default()
    };
    let res1 = execute_task_module_with_context(&ca_task, &connector, &mut host_vars, &task_ctx)
        .await
        .map_err(|e| e.to_string())?;
    let res2 = execute_task_module_with_context(&ca_task, &connector, &mut host_vars, &task_ctx)
        .await
        .map_err(|e| e.to_string())?;
    if !res1.changed || res2.changed {
        return Err("expected diskless gen_cert idempotency changed=(true,false)".to_owned());
    }

    verify_diskless_copy_and_template(&connector, &target_dir, &mut host_vars, &task_ctx).await?;

    let admin_conf_src = target_dir.join("admin.conf");
    std::fs::write(&admin_conf_src, b"apiVersion: v1\nkind: Config\n")
        .map_err(|e| e.to_string())?;
    let fetch_bak = Task {
        fetch: Some(json!({
            "src": admin_conf_src.to_string_lossy(),
            "dest": "backup://kubeconfig/node-1/admin.conf"
        })),
        ..Task::default()
    };
    let fb1 = execute_task_module_with_context(&fetch_bak, &connector, &mut host_vars, &task_ctx)
        .await
        .map_err(|e| e.to_string())?;
    let fb2 = execute_task_module_with_context(&fetch_bak, &connector, &mut host_vars, &task_ctx)
        .await
        .map_err(|e| e.to_string())?;
    if !fb1.changed || fb2.changed {
        return Err("expected backup fetch changed=(true,false)".to_owned());
    }

    let fetch_pki = Task {
        fetch: Some(json!({
            "src": ca_cert_path.to_string_lossy(),
            "dest": "pki://imported/etcd-ca#cert"
        })),
        ..Task::default()
    };
    execute_task_module_with_context(&fetch_pki, &connector, &mut host_vars, &task_ctx)
        .await
        .map_err(|e| e.to_string())?;
    if store
        .get_certificate_pair(Some("cls_tasks"), "imported/etcd-ca")
        .await
        .map_err(|e| e.to_string())?
        .is_none()
    {
        return Err("pki:// fetch did not persist certificate".to_owned());
    }

    for forbidden in ["pki", "rtkk_bak", "configs"] {
        if dir.path().join("data").join(forbidden).exists() {
            return Err(format!(
                "forbidden host artifact directory '{forbidden}' was created"
            ));
        }
    }
    Ok(())
}

#[tokio::test]
async fn redteam_copy_rejects_traversal_symlinks_and_arbitrary_host_paths() -> Result<(), String> {
    let dir = TempDir::new("redteam")?;
    let store = setup_cluster_store(dir.path(), "cls_rt").await?;
    let dest = dir.path().join("out.txt");

    #[cfg(unix)]
    {
        let symlink_path = store.layout().downloads_bin_dir().join("leak-key");
        std::os::unix::fs::symlink(store.layout().master_key_file(), &symlink_path)
            .map_err(|e| e.to_string())?;
    }

    let connector = Connector::Local(LocalConnector::new());
    let task_ctx = TaskExecutionContext {
        asset_store: Some(store),
        cluster_id: Some("cls_rt".to_owned()),
    };
    let mut host_vars = json!({"inventory_hostname": "localhost"});

    for attack_src in [
        "downloads://../../master.key",
        "downloads:///etc/passwd",
        "downloads://bin/leak-key",
        "/etc/passwd",
    ] {
        let task = Task {
            copy: Some(json!({
                "src": attack_src,
                "dest": dest.to_string_lossy()
            })),
            ..Task::default()
        };
        if execute_task_module_with_context(&task, &connector, &mut host_vars, &task_ctx)
            .await
            .is_ok()
        {
            return Err(format!("expected attack copy src '{attack_src}' to fail"));
        }
        if dest.exists() {
            return Err(format!(
                "attack copy src '{attack_src}' leaked output file!"
            ));
        }
    }
    Ok(())
}

#[tokio::test]
async fn cluster_store_loader_injects_in_memory_encrypted_ssh_key_and_known_hosts()
-> Result<(), String> {
    let dir = TempDir::new("ssh-mem")?;
    let store = setup_cluster_store(dir.path(), "cls_ssh").await?;

    store
        .create_revision(CreateRevisionInput {
            cluster_id: "cls_ssh".to_owned(),
            vars_json: json!({
                "ansible_user": "debian",
                "ansible_ssh_host_key_checking": "accept-new",
                "registry": {"url": "10.0.0.5/rtkk"}
            }),
            hosts_json: json!({"cp-1": "10.0.0.11"}),
            roles_json: json!({"kube_control_plane": ["cp-1"]}),
            role_vars_json: json!({
                "kube_control_plane": {"kubelet_kube_reserved_memory": "512Mi"}
            }),
            change_note: "init".to_owned(),
            source: RevisionSource::ApiPut,
            configured: true,
            status: Some(ClusterStatus::Configured),
        })
        .await
        .map_err(|e| e.to_string())?;

    let fake_enc_pem =
        "-----BEGIN OPENSSH PRIVATE KEY-----\nENCRYPTED-KEY\n-----END OPENSSH PRIVATE KEY-----\n";
    store
        .upsert_secret(
            "cls_ssh",
            "ssh_private_key",
            fake_enc_pem.as_bytes().to_vec(),
        )
        .await
        .map_err(|e| e.to_string())?;
    store
        .upsert_secret(
            "cls_ssh",
            "ssh_private_key_passphrase",
            b"passphrase-9912".to_vec(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let loaded = load_inventory_from_cluster_store(&store, "cls_ssh", &[])
        .await
        .map_err(|e| e.to_string())?;
    let cp1 = loaded
        .target_configs
        .get("cp-1")
        .ok_or("missing cp-1 TargetConfig")?;
    let ssh = cp1.ssh.as_ref().ok_or("missing cp-1 SshConfig")?;
    if ssh.private_key_content.as_deref() != Some(fake_enc_pem) {
        return Err("private_key_content not injected in memory".to_owned());
    }
    if ssh.private_key_passphrase.as_deref() != Some("passphrase-9912") {
        return Err("private_key_passphrase not injected in memory".to_owned());
    }
    if ssh.private_key.is_some() {
        return Err("private_key file path should be None when in-memory PEM is set".to_owned());
    }
    let expected_kh = store
        .layout()
        .known_hosts_path()
        .to_string_lossy()
        .into_owned();
    if ssh.known_hosts_file.as_deref() != Some(expected_kh.as_str()) {
        return Err(format!(
            "expected managed known_hosts '{expected_kh}', got {:?}",
            ssh.known_hosts_file
        ));
    }

    let engine = ExecutionEngine::new(loaded.flat, loaded.target_configs, 4, None);
    if engine.asset_store.is_some() {
        return Err("default engine asset_store should start None".to_owned());
    }
    Ok(())
}

#[tokio::test]
async fn diskless_pki_bridge_fetch_copy_roundtrip_sa_pub_and_traversal_block() -> Result<(), String>
{
    let dir = TempDir::new("pki-bridge")?;
    let store = setup_cluster_store(dir.path(), "cls_pki").await?;
    let src_dir = dir.path().join("remote-src");
    let dst_dir = dir.path().join("remote-dst");
    std::fs::create_dir_all(&src_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dst_dir).map_err(|e| e.to_string())?;

    let ca_pair = rtkk::cert::generate_certificate_in_memory("etcd-ca", &[], true, 8760, None)
        .map_err(|e| e.to_string())?;
    let sa_pub_pem = "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEphase4testpubkey0123456789abcdef\n-----END PUBLIC KEY-----\n";
    let sa_key_pem = "-----BEGIN PRIVATE KEY-----\nMIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgphase4testprivkey\n-----END PRIVATE KEY-----\n";

    let ca_src = src_dir.join("ca.pem");
    let sa_pub_src = src_dir.join("sa.pub");
    let sa_key_src = src_dir.join("sa.key");
    std::fs::write(&ca_src, &ca_pair.cert_pem).map_err(|e| e.to_string())?;
    std::fs::write(&sa_pub_src, sa_pub_pem).map_err(|e| e.to_string())?;
    std::fs::write(&sa_key_src, sa_key_pem).map_err(|e| e.to_string())?;

    let connector = Connector::Local(LocalConnector::new());
    let task_ctx = TaskExecutionContext {
        asset_store: Some(store),
        cluster_id: Some("cls_pki".to_owned()),
    };
    let mut host_vars = json!({
        "inventory_hostname": "cp-1",
        "ip": "127.0.0.1",
        "pki_dir": "./pki"
    });

    for (src_path, pki_dest) in [
        (&ca_src, "./pki/etcd/ca.pem"),
        (&sa_pub_src, "./pki/kubernetes/sa.pub"),
        (&sa_key_src, "./pki/kubernetes/sa.key"),
    ] {
        let fetch_task = Task {
            fetch: Some(json!({
                "src": src_path.to_string_lossy(),
                "dest": pki_dest,
            })),
            ..Task::default()
        };
        execute_task_module_with_context(&fetch_task, &connector, &mut host_vars, &task_ctx)
            .await
            .map_err(|e| format!("fetch {pki_dest} failed: {e}"))?;
    }

    if dir.path().join("pki").exists() || Path::new("./pki").exists() {
        return Err("diskless ./pki/* bridge must not create ./pki directory on host".to_owned());
    }

    let ca_out = dst_dir.join("ca.pem");
    let sa_pub_out = dst_dir.join("sa.pub");
    let sa_key_out = dst_dir.join("sa.key");
    for (pki_src, out_path, expected) in [
        ("./pki/etcd/ca.pem", &ca_out, ca_pair.cert_pem.as_str()),
        ("./pki/kubernetes/sa.pub", &sa_pub_out, sa_pub_pem),
        ("./pki/kubernetes/sa.key", &sa_key_out, sa_key_pem),
    ] {
        let copy_task = Task {
            copy: Some(json!({
                "src": pki_src,
                "dest": out_path.to_string_lossy(),
                "mode": "0600"
            })),
            ..Task::default()
        };
        execute_task_module_with_context(&copy_task, &connector, &mut host_vars, &task_ctx)
            .await
            .map_err(|e| format!("copy {pki_src} failed: {e}"))?;
        let actual = std::fs::read_to_string(out_path).map_err(|e| e.to_string())?;
        if actual != expected {
            return Err(format!(
                "roundtrip mismatch for {pki_src}: expected {expected:?}, got {actual:?}"
            ));
        }
    }

    let bad_fetch = Task {
        fetch: Some(json!({
            "src": ca_src.to_string_lossy(),
            "dest": "./pki/../master.key"
        })),
        ..Task::default()
    };
    if execute_task_module_with_context(&bad_fetch, &connector, &mut host_vars, &task_ctx)
        .await
        .is_ok()
    {
        return Err("expected traversal ./pki/../master.key fetch to be rejected".to_owned());
    }
    let bad_copy = Task {
        copy: Some(json!({
            "src": "./pki/../master.key",
            "dest": dst_dir.join("leak.key").to_string_lossy()
        })),
        ..Task::default()
    };
    if execute_task_module_with_context(&bad_copy, &connector, &mut host_vars, &task_ctx)
        .await
        .is_ok()
    {
        return Err("expected traversal ./pki/../master.key copy to be rejected".to_owned());
    }

    Ok(())
}

#[tokio::test]
async fn v2_artifact_paths_file_exists_and_diskless_copy_independent_of_cwd() -> Result<(), String>
{
    use rtkk::connector::{Connector, LocalConnector};
    use rtkk::db::artifact_paths::{ArtifactPathMode, resolve_debian_deps_path};
    use rtkk::inventory::load_inventory_from_cluster_store;
    use rtkk::tasks::{Task, TaskExecutionContext, execute_task_module_with_context};
    use rtkk::template::render_template_string;

    let dir = TempDir::new("v2-artifact-cwd")?;
    let store = setup_cluster_store(dir.path(), "cls_v2_cwd").await?;
    store
        .create_revision(CreateRevisionInput {
            cluster_id: "cls_v2_cwd".to_owned(),
            vars_json: json!({
                "kube_version": "v1.37.2",
                "containerd_version": "2.4.2",
                "runc_version": "v1.5.3",
                "cni_version": "v1.10.0",
                "etcd_version": "v3.7.4",
                "helm_version": "v4.3.2",
                "cilium_version": "v1.20.5",
                "download_arch": "amd64",
                "registry": {"url": "127.0.0.1:5000/rtkk", "host": "127.0.0.1:5000"},
                "control_plane_endpoint": "127.0.0.1:6443",
            }),
            hosts_json: json!({
                "node1": {"ip": "127.0.0.1", "ansible_connection": "local"}
            }),
            roles_json: json!({
                "kube_control_plane": ["node1"],
                "kube_node": ["node1"],
                "etcd": ["node1"],
                "k8s_cluster": ["kube_control_plane", "kube_node"]
            }),
            role_vars_json: json!({}),
            change_note: "v2 cwd test".to_owned(),
            source: RevisionSource::ApiPut,
            configured: true,
            status: Some(ClusterStatus::Configured),
        })
        .await
        .map_err(|e| e.to_string())?;

    // Place offline debian13-deps.tar.gz inside v2 data_dir (NOT in process CWD ./downloads/)
    let debs_res = resolve_debian_deps_path(
        &store.layout().downloads_dir(),
        "amd64",
        ArtifactPathMode::Write,
    )
    .map_err(|e| e.to_string())?;
    if let Some(parent) = debs_res.abs_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&debs_res.abs_path, b"offline-deb-bundle-bytes").map_err(|e| e.to_string())?;

    let loaded = load_inventory_from_cluster_store(&store, "cls_v2_cwd", &[])
        .await
        .map_err(|e| e.to_string())?;
    let host_vars = loaded
        .flat
        .host_vars
        .get("node1")
        .cloned()
        .ok_or("missing node1 host_vars")?;

    // Verify fileExists against artifact_paths.debian_deps.path returns true even outside data_dir CWD
    let mut vars_val = serde_json::to_value(&host_vars).map_err(|e| e.to_string())?;
    let gtmpl_ctx = rtkk::template::json_to_gtmpl(&vars_val);
    let exists_rendered = render_template_string(
        r#"{{ fileExists (index . "artifact_paths" "debian_deps" "path") }}"#,
        &gtmpl_ctx,
    )?;
    if exists_rendered.trim() != "true" {
        return Err(format!(
            "expected fileExists on v2 debian_deps path to be true, got '{exists_rendered}'"
        ));
    }

    // Verify diskless copy using artifact_paths.debian_deps.uri succeeds
    let out_file = dir.path().join("copied-debs.tar.gz");
    let copy_task = Task {
        copy: Some(json!({
            "src": r#"{{ index . "artifact_paths" "debian_deps" "uri" }}"#,
            "dest": out_file.to_string_lossy(),
            "mode": "0644"
        })),
        ..Task::default()
    };
    let connector = Connector::Local(LocalConnector::new());
    let task_ctx = TaskExecutionContext {
        asset_store: Some(store),
        cluster_id: Some("cls_v2_cwd".to_owned()),
    };
    execute_task_module_with_context(&copy_task, &connector, &mut vars_val, &task_ctx)
        .await
        .map_err(|e| format!("diskless v2 copy failed: {e}"))?;
    let copied = std::fs::read(&out_file).map_err(|e| e.to_string())?;
    if copied != b"offline-deb-bundle-bytes" {
        return Err("copied v2 debian_deps content mismatch".to_owned());
    }
    Ok(())
}
