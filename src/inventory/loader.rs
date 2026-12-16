//! Unified inventory loading, `TargetConfig` construction, and `SQLite` cluster secret injection.

use crate::connector::{
    BecomeMethod, ConnectorType, HostKeyPolicy, PrivilegeConfig, SshConfig, TargetConfig,
};
use crate::db::SqliteStore;
use crate::db::models::ClusterRevisionRecord;
use crate::error::RtkkError;
use crate::inventory::{FlatInventory, GroupConfig, Inventory, resolve_inventory};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Loaded and resolved inventory state ready for playbook or monitor execution.
#[derive(Debug)]
pub struct LoadedInventory {
    /// Raw parsed or synthesized `Inventory` model.
    pub inventory: Inventory,
    /// Flattened groups and merged per-host variables.
    pub flat: FlatInventory,
    /// Per-host transport and privilege escalation configurations.
    pub target_configs: HashMap<String, TargetConfig>,
    /// Optional parent directory of a file-backed inventory (`None` for database-backed clusters).
    pub inventory_dir: Option<PathBuf>,
}

/// Decrypted in-memory cluster secrets injected into host variables and `SSH` configurations.
#[derive(Debug, Clone, Default)]
pub struct InMemoryClusterSecrets {
    /// Global cluster `SSH` private key `PEM` text (`ssh_private_key`).
    pub ssh_private_key: Option<String>,
    /// Optional passphrase for `ssh_private_key` (`ssh_private_key_passphrase`).
    pub ssh_private_key_passphrase: Option<String>,
    /// Global `SSH` login password (`ssh_password`).
    pub ssh_password: Option<String>,
    /// Global privilege escalation password (`become_password`).
    pub become_password: Option<String>,
    /// Private registry password (`registry_password`).
    pub registry_password: Option<String>,
    /// Private registry `Basic` auth token (`registry_auth_basic`).
    pub registry_auth_basic: Option<String>,
    /// Private registry custom `CA` certificate `PEM` (`registry_ca_crt`).
    pub registry_ca_crt: Option<String>,
    /// Per-host `SSH` password overrides (`host:<name>:ssh_password`).
    pub host_ssh_passwords: HashMap<String, String>,
    /// Per-host `become` password overrides (`host:<name>:become_password`).
    pub host_become_passwords: HashMap<String, String>,
    /// Upstream `source_auths` password overrides (`source_auth:<host>:password`).
    pub source_auth_passwords: HashMap<String, String>,
}

impl InMemoryClusterSecrets {
    /// Parses a decrypted `secret_key -> bytes` map from `cluster_secrets` into structured fields.
    #[must_use]
    pub fn from_raw_map(raw: &HashMap<String, Vec<u8>>) -> Self {
        let mut out = Self::default();
        for (key, bytes) in raw {
            let Ok(text) = String::from_utf8(bytes.clone()) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            match key.as_str() {
                "ssh_private_key" => out.ssh_private_key = Some(text),
                "ssh_private_key_passphrase" => out.ssh_private_key_passphrase = Some(text),
                "ssh_password" | "ansible_ssh_pass" => out.ssh_password = Some(text),
                "become_password" | "ansible_become_pass" => out.become_password = Some(text),
                "registry_password" => out.registry_password = Some(text),
                "registry_auth_basic" => out.registry_auth_basic = Some(text),
                "registry_ca_crt" => out.registry_ca_crt = Some(text),
                other => {
                    if let Some(rest) = other.strip_prefix("host:") {
                        if let Some(host) = rest.strip_suffix(":ssh_password") {
                            out.host_ssh_passwords.insert(host.to_owned(), text);
                        } else if let Some(host) = rest.strip_suffix(":become_password") {
                            out.host_become_passwords.insert(host.to_owned(), text);
                        }
                    } else if let Some(rest) = other.strip_prefix("source_auth:")
                        && let Some(reg_host) = rest.strip_suffix(":password")
                    {
                        out.source_auth_passwords.insert(reg_host.to_owned(), text);
                    }
                }
            }
        }
        out
    }
}

fn parse_bool_val(val: &Value) -> Option<bool> {
    if let Some(b) = val.as_bool() {
        return Some(b);
    }
    let s = val.as_str()?.trim().to_ascii_lowercase();
    match s.as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_u16_val(val: &Value) -> Option<u16> {
    if let Some(n) = val.as_u64() {
        return u16::try_from(n).ok();
    }
    val.as_str()?.trim().parse::<u16>().ok()
}

fn host_key_policy_from_vars(vars: &HashMap<String, Value>) -> HostKeyPolicy {
    let raw = vars
        .get("ansible_ssh_host_key_checking")
        .or_else(|| vars.get("host_key_checking"));
    let Some(val) = raw else {
        return HostKeyPolicy::Off;
    };
    if let Some(b) = val.as_bool() {
        return if b {
            HostKeyPolicy::Strict
        } else {
            HostKeyPolicy::Off
        };
    }
    if let Some(s) = val.as_str() {
        return match s.trim().to_ascii_lowercase().as_str() {
            "accept-new" | "accept_new" => HostKeyPolicy::AcceptNew,
            "true" | "1" | "yes" | "strict" => HostKeyPolicy::Strict,
            _ => HostKeyPolicy::Off,
        };
    }
    HostKeyPolicy::Off
}

fn ssh_config_from_vars(
    vars: &HashMap<String, Value>,
    default_known_hosts: Option<&Path>,
    in_memory_key: Option<&str>,
    in_memory_passphrase: Option<&str>,
) -> SshConfig {
    let user = vars
        .get("ansible_user")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("root");
    let password = vars
        .get("ansible_ssh_pass")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let private_key_content = in_memory_key
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            vars.get("ansible_ssh_private_key_content")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        });
    let private_key_passphrase = in_memory_passphrase
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            vars.get("ansible_ssh_private_key_passphrase")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        });
    let private_key = if private_key_content.is_some() {
        None
    } else {
        vars.get("ansible_ssh_private_key_file")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(crate::utils::expand_tilde_str)
    };
    let port = vars.get("ansible_port").and_then(parse_u16_val);
    let private_key_fallback_password = vars
        .get("ansible_ssh_private_key_fallback_password")
        .and_then(parse_bool_val)
        .unwrap_or(false);
    let known_hosts_file = vars
        .get("ansible_ssh_known_hosts_file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(crate::utils::expand_tilde_str)
        .or_else(|| default_known_hosts.map(|p| p.to_string_lossy().into_owned()));

    SshConfig {
        username: user.to_string(),
        port,
        private_key_content,
        private_key_passphrase,
        private_key,
        password,
        private_key_fallback_password,
        host_key_policy: host_key_policy_from_vars(vars),
        known_hosts_file,
    }
}

fn privilege_from_vars(
    vars: &HashMap<String, Value>,
) -> Result<Option<PrivilegeConfig>, RtkkError> {
    let become_enabled = vars
        .get("ansible_become")
        .or_else(|| vars.get("become"))
        .and_then(parse_bool_val)
        .unwrap_or(false);
    let become_method_opt = match vars
        .get("ansible_become_method")
        .or_else(|| vars.get("become_method"))
        .and_then(Value::as_str)
    {
        Some(raw) => Some(BecomeMethod::parse_str(raw).map_err(RtkkError::Inventory)?),
        None => None,
    };
    let become_user = vars
        .get("ansible_become_user")
        .or_else(|| vars.get("become_user"))
        .and_then(Value::as_str)
        .map(String::from);
    let become_password = vars
        .get("ansible_become_pass")
        .or_else(|| vars.get("ansible_become_password"))
        .or_else(|| vars.get("become_pass"))
        .and_then(Value::as_str)
        .map(String::from);
    if !become_enabled
        && become_method_opt.is_none()
        && become_user.is_none()
        && become_password.is_none()
    {
        return Ok(None);
    }
    Ok(Some(PrivilegeConfig {
        become_enabled,
        become_method: become_method_opt.unwrap_or_default(),
        become_user,
        become_password,
    }))
}

fn connector_type_from_vars(vars: &HashMap<String, Value>) -> Option<ConnectorType> {
    let raw = vars
        .get("ansible_connection")
        .and_then(Value::as_str)
        .or_else(|| vars.get("connector_type").and_then(Value::as_str))?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "local" => Some(ConnectorType::Local),
        "ssh" => Some(ConnectorType::Ssh),
        _ => None,
    }
}

/// Constructs per-host [`TargetConfig`] entries from a resolved [`FlatInventory`].
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if any host specifies an unrecognized privilege escalation method.
pub fn build_target_configs_for_flat(
    flat: &FlatInventory,
) -> Result<HashMap<String, TargetConfig>, RtkkError> {
    build_target_configs_with_options(flat, None, None)
}

/// Constructs per-host [`TargetConfig`] entries with optional managed `known_hosts` path
/// and decrypted in-memory [`InMemoryClusterSecrets`].
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if any host specifies an invalid privilege escalation method.
pub fn build_target_configs_with_options(
    flat: &FlatInventory,
    default_known_hosts: Option<&Path>,
    secrets: Option<&InMemoryClusterSecrets>,
) -> Result<HashMap<String, TargetConfig>, RtkkError> {
    let mut target_configs = HashMap::new();
    for (host, vars) in &flat.host_vars {
        let privilege = privilege_from_vars(vars)?;
        if host == "localhost" {
            target_configs.insert(
                host.clone(),
                TargetConfig {
                    host: "127.0.0.1".to_string(),
                    connector_type: Some(ConnectorType::Local),
                    ssh: None,
                    privilege,
                },
            );
            continue;
        }
        let host_ip = vars
            .get("ip")
            .and_then(Value::as_str)
            .map_or_else(|| host.clone(), String::from);
        let ssh = ssh_config_from_vars(
            vars,
            default_known_hosts,
            secrets.and_then(|s| s.ssh_private_key.as_deref()),
            secrets.and_then(|s| s.ssh_private_key_passphrase.as_deref()),
        );
        target_configs.insert(
            host.clone(),
            TargetConfig {
                host: host_ip,
                connector_type: connector_type_from_vars(vars),
                ssh: Some(ssh),
                privilege,
            },
        );
    }
    Ok(target_configs)
}

fn validate_cert_validity_vars(flat: &FlatInventory) -> Result<(), RtkkError> {
    for (hname, hvars) in &flat.host_vars {
        if let Some(cv) = hvars.get("cert_validity")
            && !cv.is_null()
            && cv.as_str().is_none_or(|s| !s.trim().is_empty())
        {
            crate::cert::parse_duration_value(cv).map_err(|e| {
                RtkkError::Inventory(format!("invalid cert_validity on host '{hname}': {e}"))
            })?;
        }
    }
    Ok(())
}

/// Parses and resolves an inventory directly from an in-memory `YAML` string.
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if parsing, resolution, or validation fails.
pub fn load_inventory_from_yaml_str(
    yaml_content: &str,
    set_vars: &[(String, String)],
    default_known_hosts: Option<&Path>,
) -> Result<LoadedInventory, RtkkError> {
    let inventory: Inventory = serde_yml::from_str(yaml_content)
        .map_err(|e| RtkkError::Inventory(format!("failed to parse inventory YAML: {e}")))?;
    let mut flat = resolve_inventory(&inventory).map_err(RtkkError::Inventory)?;
    if !set_vars.is_empty() {
        for vars in flat.host_vars.values_mut() {
            for (k, v) in set_vars {
                vars.insert(k.clone(), Value::String(v.clone()));
            }
        }
    }
    validate_cert_validity_vars(&flat)?;
    crate::playbook::inject_dynamic_inventory_vars(&flat.groups, &mut flat.host_vars);
    crate::playbook::inject_runtime_vars(&mut flat.host_vars, "");
    let target_configs = build_target_configs_with_options(&flat, default_known_hosts, None)?;
    Ok(LoadedInventory {
        inventory,
        flat,
        target_configs,
        inventory_dir: None,
    })
}

/// Loads and resolves an inventory file without extra `-s` overrides.
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if reading, parsing, or resolving fails.
pub async fn load_inventory(inventory_path: &str) -> Result<LoadedInventory, RtkkError> {
    load_inventory_with_overrides(inventory_path, &[]).await
}

/// Loads and resolves an inventory file, applying `key=value` overrides before building connectors.
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if reading, parsing, or resolving fails.
pub async fn load_inventory_with_overrides(
    inventory_path: &str,
    set_vars: &[(String, String)],
) -> Result<LoadedInventory, RtkkError> {
    let inventory_content = tokio::fs::read_to_string(inventory_path)
        .await
        .map_err(|e| {
            RtkkError::Inventory(format!("failed to read inventory {inventory_path}: {e}"))
        })?;
    let inventory: Inventory = serde_yml::from_str(&inventory_content)
        .map_err(|e| RtkkError::Inventory(format!("failed to parse inventory: {e}")))?;
    let mut flat = resolve_inventory(&inventory).map_err(RtkkError::Inventory)?;
    if !set_vars.is_empty() {
        for vars in flat.host_vars.values_mut() {
            for (k, v) in set_vars {
                vars.insert(k.clone(), Value::String(v.clone()));
            }
        }
    }
    validate_cert_validity_vars(&flat)?;
    crate::playbook::inject_dynamic_inventory_vars(&flat.groups, &mut flat.host_vars);
    crate::playbook::inject_runtime_vars(&mut flat.host_vars, inventory_path);
    let target_configs = build_target_configs_for_flat(&flat)?;
    let inventory_dir = Path::new(inventory_path).parent().map(|p| {
        if p.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            p.to_path_buf()
        }
    });
    Ok(LoadedInventory {
        inventory,
        flat,
        target_configs,
        inventory_dir,
    })
}

/// Builds an [`Inventory`] model from a persisted [`ClusterRevisionRecord`].
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if `vars_json`, `hosts_json`, `roles_json`, or `role_vars_json`
/// cannot be interpreted as JSON objects.
pub fn inventory_from_revision(rev: &ClusterRevisionRecord) -> Result<Inventory, RtkkError> {
    let vars_map: HashMap<String, Value> = rev
        .vars_json
        .as_object()
        .map_or_default(|obj| obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    let hosts_map: HashMap<String, Value> = rev
        .hosts_json
        .as_object()
        .map_or_default(|obj| obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    let mut roles_map: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(roles_obj) = rev.roles_json.as_object() {
        for (role_name, members_val) in roles_obj {
            let members: Vec<String> = members_val.as_array().map_or_default(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
            roles_map.insert(role_name.clone(), members);
        }
    }
    let mut groups: HashMap<String, GroupConfig> = HashMap::new();
    if let Some(rv_obj) = rev.role_vars_json.as_object() {
        for (group_name, group_vars_val) in rv_obj {
            if let Some(g_obj) = group_vars_val.as_object()
                && !g_obj.is_empty()
            {
                let g_vars: HashMap<String, Value> =
                    g_obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                groups.insert(
                    group_name.clone(),
                    GroupConfig {
                        vars: Some(g_vars),
                        ..GroupConfig::default()
                    },
                );
            }
        }
    }
    Ok(Inventory {
        all: None,
        hosts: Some(hosts_map),
        roles: Some(roles_map),
        vars: Some(vars_map),
        groups,
    })
}

fn inject_secrets_into_host_vars(
    host_vars: &mut HashMap<String, HashMap<String, Value>>,
    secrets: &InMemoryClusterSecrets,
) {
    for (host, vars) in host_vars.iter_mut() {
        if let Some(pw) = secrets
            .host_ssh_passwords
            .get(host)
            .or(secrets.ssh_password.as_ref())
        {
            vars.insert("ansible_ssh_pass".to_owned(), Value::String(pw.clone()));
        }
        if let Some(bpw) = secrets
            .host_become_passwords
            .get(host)
            .or(secrets.become_password.as_ref())
        {
            vars.insert("ansible_become_pass".to_owned(), Value::String(bpw.clone()));
        }
        if let Some(reg_val) = vars.get_mut("registry")
            && let Some(reg_obj) = reg_val.as_object_mut()
        {
            if let Some(ref pw) = secrets.registry_password {
                reg_obj.insert("password".to_owned(), Value::String(pw.clone()));
            }
            if let Some(ref ab) = secrets.registry_auth_basic {
                reg_obj.insert("auth_basic".to_owned(), Value::String(ab.clone()));
            }
            if let Some(ref ca) = secrets.registry_ca_crt {
                reg_obj.insert("ca_cert_pem".to_owned(), Value::String(ca.clone()));
            }
        }
        if !secrets.source_auth_passwords.is_empty()
            && let Some(sync_val) = vars.get_mut("image_sync")
            && let Some(sync_obj) = sync_val.as_object_mut()
            && let Some(sa_val) = sync_obj.get_mut("source_auths")
            && let Some(sa_obj) = sa_val.as_object_mut()
        {
            for (reg_host, pw) in &secrets.source_auth_passwords {
                if let Some(entry) = sa_obj.get_mut(reg_host).and_then(Value::as_object_mut) {
                    entry.insert("password".to_owned(), Value::String(pw.clone()));
                }
            }
        }
    }
}

/// Injects `downloads_dir`, `artifact_paths`, `image_sync.output_dir`, and default `image_sync.platform`
/// into every host variable map based on `downloads_root` and `mode`.
///
/// # Errors
///
/// Returns [`RtkkError`] if `download_arch` is invalid.
pub fn inject_artifact_paths_into_host_vars<S1, S2>(
    host_vars: &mut HashMap<String, HashMap<String, Value, S2>, S1>,
    downloads_root: &Path,
    mode: crate::db::artifact_paths::ArtifactPathMode,
) -> Result<(), RtkkError>
where
    S1: std::hash::BuildHasher,
    S2: std::hash::BuildHasher,
{
    let downloads_str = downloads_root.to_string_lossy().into_owned();
    for vars in host_vars.values_mut() {
        vars.insert(
            "downloads_dir".to_owned(),
            Value::String(downloads_str.clone()),
        );
        let arch = vars
            .get("download_arch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("amd64")
            .to_owned();
        let vars_map: serde_json::Map<String, Value> =
            vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let artifact_paths = crate::db::artifact_paths::build_artifact_paths_var(
            downloads_root,
            &arch,
            &vars_map,
            mode,
        )?;
        let images_dir_path = artifact_paths
            .get("images_dir")
            .and_then(|v| v.get("path"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        vars.insert("artifact_paths".to_owned(), artifact_paths);

        let sync_entry = vars
            .entry("image_sync".to_owned())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !sync_entry.is_object() {
            *sync_entry = Value::Object(serde_json::Map::new());
        }
        if let Some(sync_obj) = sync_entry.as_object_mut() {
            if let Some(img_path) = images_dir_path {
                sync_obj.insert("output_dir".to_owned(), Value::String(img_path));
            }
            let platform_missing = sync_obj
                .get("platform")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_none_or(str::is_empty);
            if platform_missing {
                sync_obj.insert(
                    "platform".to_owned(),
                    Value::String(format!("linux/{arch}")),
                );
            }
        }
    }
    Ok(())
}

/// Loads a cluster's latest configuration revision with [`crate::db::artifact_paths::ArtifactPathMode::Read`].
///
/// # Errors
///
/// Returns [`RtkkError`] if the cluster has no revision, decryption fails, or topology resolution fails.
pub async fn load_inventory_from_cluster_store(
    store: &SqliteStore,
    cluster_id: &str,
    set_vars: &[(String, String)],
) -> Result<LoadedInventory, RtkkError> {
    load_inventory_from_cluster_store_with_mode(
        store,
        cluster_id,
        set_vars,
        crate::db::artifact_paths::ArtifactPathMode::Read,
    )
    .await
}

/// Recursively deep-merges `overlay` into `base` (JSON objects merge key-by-key;
/// scalars and arrays replace).
pub fn deep_merge_json_value(base: &mut Value, overlay: &Value) {
    if let (Some(base_obj), Some(overlay_obj)) = (base.as_object_mut(), overlay.as_object()) {
        for (k, v) in overlay_obj {
            if let Some(existing) = base_obj.get_mut(k) {
                if existing.is_object() && v.is_object() {
                    deep_merge_json_value(existing, v);
                } else {
                    *existing = v.clone();
                }
            } else {
                base_obj.insert(k.clone(), v.clone());
            }
        }
    } else {
        *base = overlay.clone();
    }
}

/// Returns missing or blank required 14-component version keys in `vars`.
#[must_use]
pub fn missing_required_version_keys(vars: &serde_json::Map<String, Value>) -> Vec<&'static str> {
    crate::db::models::StackVersions::missing_keys_in_vars(vars)
}

/// Validates that all 14 required component versions are non-empty on every host in `flat`.
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] listing exact missing version keys.
pub fn validate_required_versions_in_flat(flat: &FlatInventory) -> Result<(), RtkkError> {
    if let Some((_, hvars)) = flat.host_vars.iter().next() {
        let map: serde_json::Map<String, Value> =
            hvars.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let missing = missing_required_version_keys(&map);
        if !missing.is_empty() {
            return Err(RtkkError::Inventory(format!(
                "missing required component version keys (configure all 14 versions in cluster vars): {}",
                missing.join(", ")
            )));
        }
    }
    Ok(())
}

/// Synthesized cluster variables alongside audit metadata (revision and global artifact sources).
#[derive(Debug, Clone)]
pub struct EffectiveClusterVars {
    /// Cluster metadata record.
    pub cluster: crate::db::models::ClusterRecord,
    /// Latest cluster configuration revision.
    pub revision: ClusterRevisionRecord,
    /// Last modification timestamp of global `artifact_sources` setting, if configured.
    pub artifact_sources_updated_at_ms: Option<i64>,
    /// Merged `vars` JSON object (`cluster rev.vars_json` overlaid with explicit global `artifact_sources`).
    pub merged_vars: serde_json::Map<String, Value>,
}

/// Computes the effective variable map for a cluster (`cluster rev.vars_json` + explicit global `artifact_sources`).
///
/// When global `artifact_sources` is explicitly configured in `system_settings`, bastion-level download URLs,
/// upstream pull mirrors, and HTTP transport settings overlay cluster defaults so operator network overrides
/// take effect even on imported clusters that carry default `image_sync` transport fields.
///
/// # Errors
///
/// Returns [`RtkkError`] if the cluster or its latest revision is missing or database reads fail.
pub async fn load_effective_cluster_vars(
    store: &SqliteStore,
    cluster_id: &str,
) -> Result<EffectiveClusterVars, RtkkError> {
    let cluster = store
        .get_cluster(cluster_id)
        .await?
        .ok_or_else(|| RtkkError::Inventory(format!("cluster '{cluster_id}' not found")))?;
    let rev = store
        .get_latest_revision(cluster_id)
        .await?
        .ok_or_else(|| {
            RtkkError::Inventory(format!(
                "cluster '{cluster_id}' has no configuration revision"
            ))
        })?;
    let global_sources = store.get_artifact_sources().await?;

    let mut merged = Value::Object(serde_json::Map::new());

    // Layer 1: cluster revision vars_json (canonical single source of truth for topology, versions, addons)
    if rev.vars_json.is_object() {
        deep_merge_json_value(&mut merged, &rev.vars_json);
    }

    // Layer 2: explicit global artifact_sources (bastion download prefixes, pull mirrors & transport)
    if let Some((ref sources, _)) = global_sources {
        let mut global_vars = sources.to_inventory_vars();
        let cluster_has_arch = merged
            .as_object()
            .and_then(|m| m.get("download_arch"))
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if cluster_has_arch {
            global_vars.remove("download_arch");
        }
        deep_merge_json_value(&mut merged, &Value::Object(global_vars));
    }

    let merged_vars = match merged {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };

    Ok(EffectiveClusterVars {
        cluster,
        revision: rev,
        artifact_sources_updated_at_ms: global_sources.map(|(_, ts)| ts),
        merged_vars,
    })
}

/// Loads a cluster's latest configuration revision, applying explicit global `artifact_sources`
/// and runtime variables, decrypting `cluster_secrets` in memory after merging.
///
/// # Errors
///
/// Returns [`RtkkError`] if the cluster has no revision, decryption fails, or topology resolution fails.
pub async fn load_inventory_from_cluster_store_with_mode(
    store: &SqliteStore,
    cluster_id: &str,
    set_vars: &[(String, String)],
    path_mode: crate::db::artifact_paths::ArtifactPathMode,
) -> Result<LoadedInventory, RtkkError> {
    let eff = load_effective_cluster_vars(store, cluster_id).await?;
    let mut rev_with_merged = eff.revision;
    rev_with_merged.vars_json = Value::Object(eff.merged_vars);

    let raw_secrets = store.decrypt_all_secrets(cluster_id).await?;
    let secrets = InMemoryClusterSecrets::from_raw_map(&raw_secrets);
    let enabled_manifests = store.list_manifests(cluster_id, true).await?;

    let inventory = inventory_from_revision(&rev_with_merged)?;
    let mut flat = resolve_inventory(&inventory).map_err(RtkkError::Inventory)?;

    let manifests_json: Vec<Value> = enabled_manifests
        .iter()
        .map(|m| {
            serde_json::json!({
                "name": m.name,
                "is_template": m.is_template,
                "apply_order": m.apply_order,
                "uri": format!("manifest://{}", m.name),
            })
        })
        .collect();

    for vars in flat.host_vars.values_mut() {
        vars.insert(
            "cluster_manifests".to_owned(),
            Value::Array(manifests_json.clone()),
        );
        for (k, v) in set_vars {
            vars.insert(k.clone(), Value::String(v.clone()));
        }
    }

    inject_artifact_paths_into_host_vars(
        &mut flat.host_vars,
        &store.layout().downloads_dir(),
        path_mode,
    )?;

    inject_secrets_into_host_vars(&mut flat.host_vars, &secrets);
    validate_cert_validity_vars(&flat)?;
    crate::playbook::inject_dynamic_inventory_vars(&flat.groups, &mut flat.host_vars);
    crate::playbook::inject_runtime_vars(&mut flat.host_vars, "");

    let known_hosts = store.layout().known_hosts_path();
    let target_configs =
        build_target_configs_with_options(&flat, Some(&known_hosts), Some(&secrets))?;
    Ok(LoadedInventory {
        inventory,
        flat,
        target_configs,
        inventory_dir: None,
    })
}

/// Validates that a `scale-add` topology change only adds hosts into `kube_node`
/// and does not alter `etcd` or `kube_control_plane` membership.
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if `etcd` or `kube_control_plane` changed, or if no new
/// `kube_node` Worker host was added.
pub fn validate_scale_add_topology(
    baseline: &FlatInventory,
    proposed: &FlatInventory,
) -> Result<Vec<String>, RtkkError> {
    for protected_group in ["etcd", "kube_control_plane"] {
        let base_set: std::collections::BTreeSet<&String> = baseline
            .groups
            .get(protected_group)
            .map_or_default(|v| v.iter().collect());
        let prop_set: std::collections::BTreeSet<&String> = proposed
            .groups
            .get(protected_group)
            .map_or_default(|v| v.iter().collect());
        if base_set != prop_set {
            return Err(RtkkError::Inventory(format!(
                "scale-add forbids modifying '{protected_group}' membership (only kube_node workers may scale online)"
            )));
        }
    }

    let base_workers: std::collections::BTreeSet<&String> = baseline
        .groups
        .get("kube_node")
        .map_or_default(|v| v.iter().collect());
    let prop_workers: std::collections::BTreeSet<&String> = proposed
        .groups
        .get("kube_node")
        .map_or_default(|v| v.iter().collect());
    let added: Vec<String> = prop_workers
        .difference(&base_workers)
        .map(|h| (*h).clone())
        .collect();
    if added.is_empty() {
        return Err(RtkkError::Inventory(
            "scale-add requires at least one newly added kube_node worker".to_owned(),
        ));
    }
    Ok(added)
}

/// Validates that every host requested for `scale-remove` belongs exclusively to `kube_node`
/// (not `kube_control_plane` or `etcd`) and leaves at least 1 schedulable cluster node.
///
/// # Errors
///
/// Returns [`RtkkError::Inventory`] if `target_hosts` is empty, contains a control-plane/etcd
/// node or unknown host, or would leave zero remaining cluster nodes.
pub fn validate_scale_remove_targets(
    flat: &FlatInventory,
    target_hosts: &[String],
) -> Result<Vec<String>, RtkkError> {
    if target_hosts.is_empty() {
        return Err(RtkkError::Inventory(
            "scale-remove requires at least one target worker host".to_owned(),
        ));
    }
    let workers: std::collections::BTreeSet<&String> = flat
        .groups
        .get("kube_node")
        .map_or_default(|v| v.iter().collect());
    let cps: std::collections::BTreeSet<&String> = flat
        .groups
        .get("kube_control_plane")
        .map_or_default(|v| v.iter().collect());
    let etcds: std::collections::BTreeSet<&String> = flat
        .groups
        .get("etcd")
        .map_or_default(|v| v.iter().collect());

    let mut deduped = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for raw in target_hosts {
        let host = raw.trim().to_owned();
        if host.is_empty() {
            return Err(RtkkError::Inventory(
                "scale-remove target hostname cannot be empty".to_owned(),
            ));
        }
        if cps.contains(&host) || etcds.contains(&host) {
            return Err(RtkkError::Inventory(format!(
                "scale-remove refused: host '{host}' belongs to kube_control_plane or etcd"
            )));
        }
        if !workers.contains(&host) {
            return Err(RtkkError::Inventory(format!(
                "scale-remove refused: host '{host}' is not a kube_node worker"
            )));
        }
        if seen.insert(host.clone()) {
            deduped.push(host);
        }
    }

    let remaining = workers.len().saturating_sub(deduped.len());
    if remaining == 0 {
        return Err(RtkkError::Inventory(
            "scale-remove refused: cluster must retain at least 1 schedulable kube_node worker"
                .to_owned(),
        ));
    }
    Ok(deduped)
}
