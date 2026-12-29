//! Multi-cluster lifecycle, configuration revisions, `v0.0.7` YAML import, clone, export, rollback,
//! validation, and read-only SSH/`become` host probing (`/api/v1/clusters/*`).

use crate::connector::create_connector;
use crate::daemon::auth::RequireAuth;
use crate::daemon::mask::{SECRET_MASK, contains_mask_placeholder};
use crate::daemon::state::{ApiError, DaemonState};
use crate::db::SqliteStore;
use crate::db::models::{
    ClusterManifestRecord, ClusterRecord, ClusterRevisionRecord, ClusterStatus, CreateClusterInput,
    CreateRevisionInput, RevisionSource, UpdateClusterInput, UpsertManifestInput,
};
use crate::inventory::{
    FlatInventory, Inventory, build_target_configs_with_options, inventory_from_revision,
    load_inventory_from_cluster_store, resolve_inventory,
};
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Dynamically derived cluster variables exposed to Cluster Studio.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DerivedInventoryVars {
    /// First control-plane hostname.
    pub first_control_plane: Option<String>,
    /// Comma-separated `https://ip:2379` etcd endpoints.
    pub etcd_endpoints_str: String,
    /// Comma-separated `name=https://ip:2380` etcd initial cluster string.
    pub etcd_initial_cluster: String,
}

/// Response returned by `GET /api/v1/clusters`.
#[derive(Debug, Serialize)]
pub struct ListClustersResponse {
    /// All managed clusters ordered by most recently updated.
    pub items: Vec<ClusterRecord>,
}

/// Optional query parameters for `POST /api/v1/clusters` (used with `YAML` import).
#[derive(Debug, Default, Deserialize)]
pub struct CreateClusterQuery {
    /// Cluster name override when importing raw `YAML`.
    pub name: Option<String>,
    /// Cluster description override when importing raw `YAML`.
    pub description: Option<String>,
}

/// JSON request payload for `POST /api/v1/clusters`.
#[derive(Debug, Deserialize)]
pub struct CreateClusterJsonRequest {
    /// Unique human-friendly cluster name.
    pub name: String,
    /// Optional cluster description.
    #[serde(default)]
    pub description: String,
    /// Optional topology preset (`"blank"`, `"single"`, `"ha3"`).
    #[serde(default)]
    pub preset: Option<String>,
    /// Optional raw `v0.0.7` / `v1.0` `inventory.yaml` content to import during creation.
    #[serde(default)]
    pub raw_yaml: Option<String>,
    /// When `true` (and `raw_yaml` is absent), pre-populates the 14 verified recommended component versions into `vars`.
    #[serde(default)]
    pub fill_recommended_versions: bool,
    /// Optional existing cluster ID from which to one-shot copy the 14 component versions (and `download_arch`).
    #[serde(default)]
    pub copy_versions_from_cluster_id: Option<String>,
}

/// Request body for `PATCH /api/v1/clusters/{cid}`.
#[derive(Debug, Default, Deserialize)]
pub struct PatchClusterRequest {
    /// Optional new unique cluster name.
    pub name: Option<String>,
    /// Optional new description.
    pub description: Option<String>,
}

/// Response returned by `DELETE /api/v1/clusters/{cid}`.
#[derive(Debug, Serialize)]
pub struct DeleteClusterResponse {
    /// Deleted cluster ID.
    pub id: String,
    /// Always `true` when deleted.
    pub deleted: bool,
}

/// Request body for `POST /api/v1/clusters/{cid}/clone`.
#[derive(Debug, Deserialize)]
pub struct CloneClusterRequest {
    /// Unique name for the newly cloned cluster.
    pub name: String,
    /// Optional description for the clone.
    #[serde(default)]
    pub description: Option<String>,
    /// Whether to copy encrypted `cluster_secrets` (defaults to `false`; certs & backups are never copied).
    #[serde(default)]
    pub copy_secrets: bool,
}

/// Response returned by `GET /api/v1/clusters/{cid}/config`.
#[derive(Debug, Serialize)]
pub struct GetClusterConfigResponse {
    /// Owning cluster metadata.
    pub cluster: ClusterRecord,
    /// Active configuration revision number.
    pub revision: i64,
    /// Whether minimum cluster topology, control-plane endpoint, and private registry URL are configured.
    pub configured: bool,
    /// Count of resolved cluster hosts excluding `localhost`.
    pub hosts_count: usize,
    /// Sanitized structured inventory object (`vars`, `hosts`, `roles`, `role_vars`).
    pub inventory: Value,
    /// Resolved deterministic group -> hostnames map.
    pub groups: HashMap<String, Vec<String>>,
    /// Derived topology variables.
    pub derived: DerivedInventoryVars,
    /// Masked `YAML` representation for source preview/editing.
    pub masked_yaml: String,
    /// 12-hex-character `SHA-256` fingerprints of encrypted `cluster_secrets` entries.
    pub secret_fingerprints: HashMap<String, String>,
    /// Non-blocking configuration advisories.
    pub warnings: Vec<String>,
}

/// Response returned by `PUT` / `PATCH` `/api/v1/clusters/{cid}/config`.
#[derive(Debug, Serialize)]
pub struct SaveClusterConfigResponse {
    /// Always `true` when persisted.
    pub saved: bool,
    /// Newly persisted revision number.
    pub revision: i64,
    /// Whether the saved configuration satisfies cluster readiness requirements.
    pub configured: bool,
    /// Count of resolved cluster hosts excluding `localhost`.
    pub hosts_count: usize,
    /// Resolved deterministic group -> hostnames map.
    pub groups: HashMap<String, Vec<String>>,
    /// Recomputed derived cluster variables.
    pub derived: DerivedInventoryVars,
    /// Updated 12-char `SHA-256` fingerprints of encrypted secrets.
    pub secret_fingerprints: HashMap<String, String>,
    /// Non-blocking configuration advisories.
    pub warnings: Vec<String>,
}

/// Response returned by `DELETE /api/v1/clusters/{cid}/config`.
#[derive(Debug, Serialize)]
pub struct ResetClusterConfigResponse {
    /// Always `true` when reset to clean-slate skeleton.
    pub reset: bool,
    /// Newly created clean-slate revision number.
    pub revision: i64,
    /// Always `false` after reset.
    pub configured: bool,
    /// Always `0` after reset.
    pub hosts_count: usize,
}

/// Query parameters for `GET /api/v1/clusters/{cid}/config/export`.
#[derive(Debug, Default, Deserialize)]
pub struct ExportConfigQuery {
    /// Export format (`"yaml"` default, or `"json"`).
    pub format: Option<String>,
}

/// Query parameters for `GET /api/v1/clusters/{cid}/config/revisions`.
#[derive(Debug, Default, Deserialize)]
pub struct ListRevisionsQuery {
    /// Maximum revision count (`1..=100`, default `30`).
    pub limit: Option<usize>,
}

/// Response returned by `GET /api/v1/clusters/{cid}/config/revisions`.
#[derive(Debug, Serialize)]
pub struct ListRevisionsResponse {
    /// Ordered configuration revision snapshots (newest first).
    pub items: Vec<ClusterRevisionRecord>,
}

/// Request body for `POST /api/v1/clusters/{cid}/config/rollback`.
#[derive(Debug, Deserialize)]
pub struct RollbackConfigRequest {
    /// Target historical revision number to restore.
    #[serde(alias = "target_revision")]
    pub revision: i64,
}

/// Response returned by `POST /api/v1/clusters/{cid}/config/rollback`.
#[derive(Debug, Serialize)]
pub struct RollbackConfigResponse {
    /// Always `true` when rolled back.
    pub rolled_back: bool,
    /// Newly generated rollback revision number.
    pub revision: i64,
    /// Source revision number that was restored.
    pub restored_from: i64,
    /// Updated cluster readiness state.
    pub configured: bool,
    /// Preserved encrypted secret fingerprints (rolling back topology never destroys secrets).
    pub secret_fingerprints: HashMap<String, String>,
}

/// Response returned by `POST /api/v1/clusters/{cid}/config/validate`.
#[derive(Debug, Serialize)]
pub struct ValidateConfigResponse {
    /// Always `true` when valid (`400` returned on hard errors).
    pub valid: bool,
    /// Whether the candidate configuration satisfies full readiness requirements.
    pub configured: bool,
    /// Count of resolved cluster hosts excluding `localhost`.
    pub hosts_count: usize,
    /// Resolved group memberships.
    pub groups: HashMap<String, Vec<String>>,
    /// Derived cluster variables.
    pub derived: DerivedInventoryVars,
    /// Non-blocking configuration advisories.
    pub warnings: Vec<String>,
}

/// Request body for `POST /api/v1/clusters/{cid}/config/probe`.
#[derive(Debug, Default, Deserialize)]
pub struct ProbeHostsRequest {
    /// Hostnames to probe (empty means probe all cluster hosts).
    #[serde(default)]
    pub hosts: Vec<String>,
}

/// Per-host read-only connectivity and privilege probe result.
#[derive(Debug, Serialize)]
pub struct HostProbeResult {
    /// Inventory hostname alias.
    pub host: String,
    /// Target IP or address.
    pub ip: String,
    /// Whether connection and privilege escalation succeeded.
    pub reachable: bool,
    /// Effective numeric user ID (`0` when `root` / `sudo` / `su` succeeded).
    pub uid: Option<u32>,
    /// Operating system `PRETTY_NAME`.
    pub os_pretty: String,
    /// Machine architecture (`uname -m`).
    pub arch: String,
    /// Detected network interface names.
    pub nics: Vec<String>,
    /// Detected primary network interface matching the host IP (or default route).
    pub primary_nic: String,
    /// Round-trip probe latency in milliseconds.
    pub latency_ms: u64,
    /// Missing required Debian 13 packages if detected.
    pub missing_packages: Vec<String>,
    /// Diagnostic error if unreachable.
    pub error: Option<String>,
}

/// Response returned by `POST /api/v1/clusters/{cid}/config/probe`.
#[derive(Debug, Serialize)]
pub struct ProbeHostsResponse {
    /// Ordered probe results matching requested hosts.
    pub results: Vec<HostProbeResult>,
}

/// Payload accepted by `PUT /api/v1/clusters/{cid}/config` and `POST .../validate`.
#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum StructuredOrYamlPayload {
    Structured { inventory: Value },
    Yaml { raw_yaml: String },
}

fn default_manifest_enabled() -> bool {
    true
}

fn default_manifest_order() -> i64 {
    100
}

fn default_monitor_interval() -> i64 {
    300
}

/// Custom manifest entry carried in full cluster export/import documents.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ImportedManifestEntry {
    pub name: String,
    #[serde(default = "default_manifest_enabled")]
    pub enabled: bool,
    #[serde(default = "default_manifest_order")]
    pub apply_order: i64,
    #[serde(default)]
    pub is_template: bool,
    pub content: String,
}

/// Monitoring policy carried in full cluster export/import documents.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct ImportedMonitoringConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_monitor_interval")]
    pub interval_s: i64,
}

/// Normalized cluster configuration extracted from JSON or `YAML` (including secrets, manifests & monitoring).
#[derive(Debug, Clone)]
pub(crate) struct NormalizedClusterDoc {
    pub vars: Value,
    pub hosts: Value,
    pub roles: Value,
    pub role_vars: Value,
    pub extracted_secrets: Vec<(String, String)>,
    pub manifests: Vec<ImportedManifestEntry>,
    pub monitoring: Option<ImportedMonitoringConfig>,
}

fn generate_cluster_id() -> String {
    let raw: u64 = rand::random();
    format!("cls_{raw:012x}")
}

fn validate_cluster_name(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(ApiError::invalid_argument(
            "Cluster name must be 1..=64 characters",
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ApiError::invalid_argument(
            "Cluster name may only contain ASCII letters, digits, '-', '_', or '.'",
        ));
    }
    Ok(trimmed.to_owned())
}

pub(crate) async fn ensure_cluster_exists(
    store: &SqliteStore,
    cid: &str,
) -> Result<ClusterRecord, ApiError> {
    store
        .get_cluster(cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to load cluster '{cid}': {e}")))?
        .ok_or_else(|| ApiError::not_found(format!("Cluster '{cid}' not found")))
}

/// Evaluates the unified 4-condition cluster readiness predicate for a cluster revision.
#[must_use]
pub(crate) fn is_inventory_configured(raw_doc: &Value, flat: &FlatInventory) -> bool {
    let has_hosts = flat
        .groups
        .get("all")
        .is_some_and(|hosts| hosts.iter().any(|h| h != "localhost"));
    let Some(first_cp) = flat
        .groups
        .get("kube_control_plane")
        .and_then(|hosts| hosts.first())
    else {
        return false;
    };
    if !has_hosts {
        return false;
    }

    let cp_vars = flat.host_vars.get(first_cp);
    let cp_endpoint = cp_vars
        .and_then(|m| m.get("control_plane_endpoint"))
        .or_else(|| {
            raw_doc
                .get("vars")
                .and_then(|v| v.get("control_plane_endpoint"))
        })
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());

    let reg_url = cp_vars
        .and_then(|m| m.get("registry"))
        .and_then(|r| r.get("url"))
        .or_else(|| {
            raw_doc
                .get("vars")
                .and_then(|v| v.get("registry"))
                .and_then(|r| r.get("url"))
        })
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());

    cp_endpoint && reg_url
}

fn count_cluster_hosts(flat: &FlatInventory) -> usize {
    flat.groups.get("all").map_or(0, |hosts| {
        hosts.iter().filter(|h| *h != "localhost").count()
    })
}

fn extract_derived(flat: &FlatInventory) -> DerivedInventoryVars {
    let ref_host = flat
        .groups
        .get("kube_control_plane")
        .and_then(|v| v.first())
        .or_else(|| flat.groups.get("all").and_then(|v| v.first()));
    let Some(h) = ref_host else {
        return DerivedInventoryVars::default();
    };
    let Some(vars) = flat.host_vars.get(h) else {
        return DerivedInventoryVars::default();
    };
    DerivedInventoryVars {
        first_control_plane: vars
            .get("first_control_plane")
            .and_then(Value::as_str)
            .map(String::from),
        etcd_endpoints_str: vars
            .get("etcd_endpoints_str")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        etcd_initial_cluster: vars
            .get("etcd_initial_cluster")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    }
}

fn is_yaml_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            let low = ct.to_ascii_lowercase();
            low.contains("yaml") || low.contains("text/plain")
        })
}

fn json_merge_patch(target: &mut Value, patch: &Value) {
    if let Value::Object(patch_map) = patch {
        if !target.is_object() {
            *target = Value::Object(Map::new());
        }
        if let Some(target_map) = target.as_object_mut() {
            for (k, v) in patch_map {
                if v.is_null() {
                    target_map.remove(k);
                } else if let Some(existing) = target_map.get_mut(k) {
                    json_merge_patch(existing, v);
                } else {
                    let mut fresh = Value::Null;
                    json_merge_patch(&mut fresh, v);
                    target_map.insert(k.clone(), fresh);
                }
            }
        }
    } else {
        *target = patch.clone();
    }
}

fn take_secret_string(obj: &mut Map<String, Value>, field: &str) -> Option<String> {
    let val = obj.remove(field)?;
    let s = val.as_str()?.trim();
    if s.is_empty() || contains_mask_placeholder(&Value::String(s.to_owned())) {
        return None;
    }
    Some(s.to_owned())
}

fn extract_and_strip_secrets(vars: &mut Value, hosts: &mut Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(vobj) = vars.as_object_mut() {
        if let Some(pw) = take_secret_string(vobj, "ansible_ssh_pass") {
            out.push(("ssh_password".to_owned(), pw));
        }
        if let Some(pw) = take_secret_string(vobj, "ansible_become_pass") {
            out.push(("become_password".to_owned(), pw));
        }
        if let Some(key) = take_secret_string(vobj, "ssh_private_key_pem")
            .or_else(|| take_secret_string(vobj, "ansible_ssh_private_key_pem"))
        {
            out.push(("ssh_private_key".to_owned(), key));
        }
        if let Some(passphrase) = take_secret_string(vobj, "ssh_private_key_passphrase")
            .or_else(|| take_secret_string(vobj, "ansible_ssh_private_key_passphrase"))
        {
            out.push(("ssh_private_key_passphrase".to_owned(), passphrase));
        }
        if let Some(reg_obj) = vobj.get_mut("registry").and_then(Value::as_object_mut) {
            if let Some(pw) = take_secret_string(reg_obj, "password") {
                out.push(("registry_password".to_owned(), pw));
            }
            if let Some(ab) = take_secret_string(reg_obj, "auth_basic") {
                out.push(("registry_auth_basic".to_owned(), ab));
            }
            if let Some(ca) = take_secret_string(reg_obj, "ca_cert_pem") {
                out.push(("registry_ca_crt".to_owned(), ca));
            }
        }
        if let Some(sa_obj) = vobj
            .get_mut("image_sync")
            .and_then(Value::as_object_mut)
            .and_then(|s| s.get_mut("source_auths"))
            .and_then(Value::as_object_mut)
        {
            for (reg_host, entry) in sa_obj.iter_mut() {
                if let Some(eobj) = entry.as_object_mut()
                    && let Some(pw) = take_secret_string(eobj, "password")
                {
                    out.push((format!("source_auth:{reg_host}:password"), pw));
                }
            }
        }
    }
    if let Some(hobj) = hosts.as_object_mut() {
        for (hname, hval) in hobj.iter_mut() {
            if let Some(hm) = hval.as_object_mut() {
                if let Some(pw) = take_secret_string(hm, "ansible_ssh_pass") {
                    out.push((format!("host:{hname}:ssh_password"), pw));
                }
                if let Some(pw) = take_secret_string(hm, "ansible_become_pass") {
                    out.push((format!("host:{hname}:become_password"), pw));
                }
            }
        }
    }
    out
}

fn parse_imported_extras(
    root: &Map<String, Value>,
) -> Result<(Vec<ImportedManifestEntry>, Option<ImportedMonitoringConfig>), ApiError> {
    let manifests = if let Some(raw_manifests) = root.get("manifests") {
        let entries: Vec<ImportedManifestEntry> = serde_json::from_value(raw_manifests.clone())
            .map_err(|e| ApiError::invalid_argument(format!("Invalid manifests section: {e}")))?;
        for entry in &entries {
            if entry.name.trim().is_empty() {
                return Err(ApiError::invalid_argument(
                    "Imported manifest name cannot be empty",
                ));
            }
            if entry.content.trim().is_empty() {
                return Err(ApiError::invalid_argument(format!(
                    "Imported manifest '{}' content cannot be empty",
                    entry.name
                )));
            }
        }
        entries
    } else {
        Vec::new()
    };

    let monitoring = if let Some(raw_mon) = root.get("monitoring") {
        let mon: ImportedMonitoringConfig = serde_json::from_value(raw_mon.clone())
            .map_err(|e| ApiError::invalid_argument(format!("Invalid monitoring section: {e}")))?;
        if mon.interval_s < 300 {
            return Err(ApiError::invalid_argument(
                "monitoring.interval_s must be >= 300 seconds",
            ));
        }
        Some(mon)
    } else {
        None
    };

    Ok((manifests, monitoring))
}

fn normalize_inventory_doc(raw: &Value) -> Result<NormalizedClusterDoc, ApiError> {
    let Some(root) = raw.as_object() else {
        return Err(ApiError::invalid_argument(
            "Inventory configuration must be a JSON/YAML mapping object",
        ));
    };

    let mut vars = root
        .get("vars")
        .or_else(|| root.get("all").and_then(|a| a.get("vars")))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut hosts = root
        .get("hosts")
        .or_else(|| root.get("all").and_then(|a| a.get("hosts")))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut roles = root
        .get("roles")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut role_vars = root
        .get("role_vars")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    // Also harvest Ansible-style top-level group blocks (e.g. `kube_node: { vars: ... }`)
    for (k, v) in root {
        if matches!(
            k.as_str(),
            "vars"
                | "hosts"
                | "roles"
                | "role_vars"
                | "all"
                | "groups"
                | "manifests"
                | "monitoring"
                | "stack_profile_id"
                | "stack_profile"
        ) {
            continue;
        }
        if let Some(gobj) = v.as_object() {
            if let Some(gvars) = gobj.get("vars")
                && gvars.is_object()
                && let Some(rv_map) = role_vars.as_object_mut()
            {
                rv_map.insert(k.clone(), gvars.clone());
            }
            if let Some(ghosts) = gobj.get("hosts").and_then(Value::as_object)
                && let Some(rmap) = roles.as_object_mut()
            {
                let names: Vec<Value> = ghosts.keys().cloned().map(Value::String).collect();
                rmap.entry(k.clone()).or_insert_with(|| Value::Array(names));
            }
        }
    }

    if !vars.is_object() {
        vars = Value::Object(Map::new());
    }
    if !hosts.is_object() {
        hosts = Value::Object(Map::new());
    }
    if !roles.is_object() {
        roles = Value::Object(Map::new());
    }
    if !role_vars.is_object() {
        role_vars = Value::Object(Map::new());
    }

    let (manifests, monitoring) = parse_imported_extras(root)?;
    let mut extracted_secrets = extract_and_strip_secrets(&mut vars, &mut hosts);
    for (key, val) in &mut extracted_secrets {
        if key == "registry_ca_crt" {
            *val = crate::cert::validate_ca_cert_bundle_pem(val)
                .map_err(ApiError::invalid_argument)?;
        }
    }
    Ok(NormalizedClusterDoc {
        vars,
        hosts,
        roles,
        role_vars,
        extracted_secrets,
        manifests,
        monitoring,
    })
}

fn revision_to_inventory_json(
    rev: &ClusterRevisionRecord,
    secret_fps: Option<&HashMap<String, String>>,
) -> Value {
    let mut vars = rev.vars_json.clone();
    if let Some(fps) = secret_fps
        && let Some(vobj) = vars.as_object_mut()
    {
        if fps.contains_key("ssh_password") {
            vobj.insert(
                "ansible_ssh_pass".to_owned(),
                Value::String(SECRET_MASK.to_owned()),
            );
        }
        if fps.contains_key("become_password") {
            vobj.insert(
                "ansible_become_pass".to_owned(),
                Value::String(SECRET_MASK.to_owned()),
            );
        }
        if (fps.contains_key("registry_password") || fps.contains_key("registry_auth_basic"))
            && let Some(reg_obj) = vobj.get_mut("registry").and_then(Value::as_object_mut)
        {
            if fps.contains_key("registry_password") {
                reg_obj.insert("password".to_owned(), Value::String(SECRET_MASK.to_owned()));
            }
            if fps.contains_key("registry_auth_basic") {
                reg_obj.insert(
                    "auth_basic".to_owned(),
                    Value::String(SECRET_MASK.to_owned()),
                );
            }
        }
    }
    let mut root = Map::new();
    root.insert("vars".to_owned(), vars);
    root.insert("hosts".to_owned(), rev.hosts_json.clone());
    root.insert("roles".to_owned(), rev.roles_json.clone());
    if rev
        .role_vars_json
        .as_object()
        .is_some_and(|m| !m.is_empty())
    {
        root.insert("role_vars".to_owned(), rev.role_vars_json.clone());
    }
    Value::Object(root)
}

fn validate_normalized_doc(
    norm: &NormalizedClusterDoc,
) -> Result<(FlatInventory, bool, Vec<String>), ApiError> {
    let synthetic_rev = ClusterRevisionRecord {
        id: 0,
        cluster_id: String::new(),
        revision: 0,
        vars_json: norm.vars.clone(),
        hosts_json: norm.hosts.clone(),
        roles_json: norm.roles.clone(),
        role_vars_json: norm.role_vars.clone(),
        change_note: String::new(),
        created_at_ms: 0,
        source: RevisionSource::ApiPut,
    };
    let inv: Inventory = inventory_from_revision(&synthetic_rev)
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;
    let mut flat = resolve_inventory(&inv).map_err(ApiError::invalid_argument)?;
    crate::playbook::inject_dynamic_inventory_vars(&flat.groups, &mut flat.host_vars);

    for (hname, hvars) in &flat.host_vars {
        let mut leaf_hours: Option<u64> = None;
        if let Some(cv) = hvars.get("cert_validity")
            && !cv.is_null()
            && cv.as_str().is_none_or(|s| !s.trim().is_empty())
        {
            let h = crate::cert::parse_duration_value(cv).map_err(|e| {
                ApiError::invalid_argument(format!("Invalid cert_validity on host '{hname}': {e}"))
            })?;
            leaf_hours = Some(h);
        }
        if let Some(ca_cv) = hvars.get("ca_cert_validity")
            && !ca_cv.is_null()
            && ca_cv.as_str().is_none_or(|s| !s.trim().is_empty())
        {
            let ca_h = crate::cert::parse_duration_value(ca_cv).map_err(|e| {
                ApiError::invalid_argument(format!(
                    "Invalid ca_cert_validity on host '{hname}': {e}"
                ))
            })?;
            let effective_leaf = leaf_hours.unwrap_or(crate::cert::DEFAULT_CERT_VALIDITY_HOURS);
            if ca_h < effective_leaf {
                return Err(ApiError::invalid_argument(format!(
                    "ca_cert_validity ({ca_h}h) must be >= cert_validity ({effective_leaf}h) on host '{hname}'"
                )));
            }
        }
    }

    let doc = revision_to_inventory_json(&synthetic_rev, None);
    let configured = is_inventory_configured(&doc, &flat);
    let mut warnings = Vec::new();
    if !configured {
        warnings.push(
            "Cluster is not ready yet: configure hosts, kube_control_plane, control_plane_endpoint, and registry.url"
                .to_owned(),
        );
    }
    let etcd_count = flat.groups.get("etcd").map_or(0, Vec::len);
    if etcd_count > 0 && etcd_count % 2 == 0 {
        warnings.push(format!(
            "Etcd member count is even ({etcd_count}); odd quorum (1, 3, or 5) is recommended"
        ));
    }
    Ok((flat, configured, warnings))
}

fn clean_minimal_inventory_doc() -> Value {
    serde_json::json!({
        "vars": {},
        "hosts": {},
        "roles": {
            "kube_control_plane": [],
            "etcd": [],
            "kube_node": [],
            "k8s_cluster": ["kube_control_plane", "kube_node"]
        },
        "role_vars": {}
    })
}

fn apply_topology_preset(doc: &mut Value, preset: Option<&str>) {
    let Some(p) = preset.map(str::trim) else {
        return;
    };
    let Some(obj) = doc.as_object_mut() else {
        return;
    };
    match p {
        "single" => {
            obj.insert(
                "hosts".to_owned(),
                serde_json::json!({ "node-1": "10.0.0.11" }),
            );
            obj.insert(
                "roles".to_owned(),
                serde_json::json!({
                    "kube_control_plane": ["node-1"],
                    "etcd": ["node-1"],
                    "kube_node": ["node-1"]
                }),
            );
        }
        "ha3" => {
            obj.insert(
                "hosts".to_owned(),
                serde_json::json!({
                    "cp-1": "10.0.0.11",
                    "cp-2": "10.0.0.12",
                    "cp-3": "10.0.0.13",
                    "wk-1": "10.0.0.21"
                }),
            );
            obj.insert(
                "roles".to_owned(),
                serde_json::json!({
                    "kube_control_plane": ["cp-1", "cp-2", "cp-3"],
                    "etcd": ["cp-1", "cp-2", "cp-3"],
                    "kube_node": ["wk-1"]
                }),
            );
        }
        _ => {}
    }
}

async fn persist_extracted_secrets(
    store: &SqliteStore,
    cid: &str,
    secrets: &[(String, String)],
) -> Result<(), ApiError> {
    for (key, value) in secrets {
        store
            .upsert_secret(cid, key, value.as_bytes().to_vec())
            .await
            .map_err(|e| ApiError::internal(format!("failed to encrypt secret '{key}': {e}")))?;
    }
    Ok(())
}

async fn persist_imported_manifests(
    store: &SqliteStore,
    cid: &str,
    manifests: &[ImportedManifestEntry],
) -> Result<(), ApiError> {
    for entry in manifests {
        store
            .upsert_manifest(UpsertManifestInput {
                cluster_id: cid.to_owned(),
                name: entry.name.trim().to_owned(),
                enabled: entry.enabled,
                apply_order: entry.apply_order,
                is_template: entry.is_template,
                content: entry.content.clone(),
            })
            .await
            .map_err(|e| {
                ApiError::internal(format!(
                    "failed to persist imported manifest '{}': {e}",
                    entry.name
                ))
            })?;
    }
    Ok(())
}

fn secret_utf8<'a>(secrets: &'a HashMap<String, Vec<u8>>, key: &str) -> Option<&'a str> {
    secrets
        .get(key)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .filter(|s| !s.is_empty())
}

fn ensure_nested_object<'a>(
    parent: &'a mut Map<String, Value>,
    key: &str,
) -> Option<&'a mut Map<String, Value>> {
    let entry = parent
        .entry(key.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    entry.as_object_mut()
}

fn hydrate_export_var_secrets(
    vars_obj: &mut Map<String, Value>,
    secrets: &HashMap<String, Vec<u8>>,
) {
    if let Some(pw) = secret_utf8(secrets, "ssh_password") {
        vars_obj.insert("ansible_ssh_pass".to_owned(), Value::String(pw.to_owned()));
    }
    if let Some(pw) = secret_utf8(secrets, "become_password") {
        vars_obj.insert(
            "ansible_become_pass".to_owned(),
            Value::String(pw.to_owned()),
        );
    }
    if let Some(key) = secret_utf8(secrets, "ssh_private_key") {
        vars_obj.insert(
            "ssh_private_key_pem".to_owned(),
            Value::String(key.to_owned()),
        );
    }
    if let Some(pp) = secret_utf8(secrets, "ssh_private_key_passphrase") {
        vars_obj.insert(
            "ssh_private_key_passphrase".to_owned(),
            Value::String(pp.to_owned()),
        );
    }

    let reg_pw = secret_utf8(secrets, "registry_password");
    let reg_ab = secret_utf8(secrets, "registry_auth_basic");
    let reg_ca = secret_utf8(secrets, "registry_ca_crt");
    if (reg_pw.is_some() || reg_ab.is_some() || reg_ca.is_some())
        && let Some(reg_obj) = ensure_nested_object(vars_obj, "registry")
    {
        if let Some(pw) = reg_pw {
            reg_obj.insert("password".to_owned(), Value::String(pw.to_owned()));
        }
        if let Some(ab) = reg_ab {
            reg_obj.insert("auth_basic".to_owned(), Value::String(ab.to_owned()));
        }
        if let Some(ca) = reg_ca {
            reg_obj.insert("ca_cert_pem".to_owned(), Value::String(ca.to_owned()));
        }
    }

    for (k, raw_bytes) in secrets {
        let Ok(plain) = std::str::from_utf8(raw_bytes) else {
            continue;
        };
        if plain.is_empty() {
            continue;
        }
        if let Some(rest) = k.strip_prefix("source_auth:")
            && let Some(reg_host) = rest.strip_suffix(":password")
            && let Some(img_sync) = ensure_nested_object(vars_obj, "image_sync")
            && let Some(source_auths) = ensure_nested_object(img_sync, "source_auths")
            && let Some(entry_obj) = ensure_nested_object(source_auths, reg_host)
        {
            entry_obj.insert("password".to_owned(), Value::String(plain.to_owned()));
        }
    }
}

fn hydrate_export_host_secrets(
    hosts_obj: &mut Map<String, Value>,
    secrets: &HashMap<String, Vec<u8>>,
) {
    for (k, raw_bytes) in secrets {
        let Ok(plain) = std::str::from_utf8(raw_bytes) else {
            continue;
        };
        if plain.is_empty() {
            continue;
        }
        let Some(rest) = k.strip_prefix("host:") else {
            continue;
        };
        let (hname, field) = if let Some(h) = rest.strip_suffix(":ssh_password") {
            (h, "ansible_ssh_pass")
        } else if let Some(h) = rest.strip_suffix(":become_password") {
            (h, "ansible_become_pass")
        } else {
            continue;
        };
        if let Some(host_val) = hosts_obj.get_mut(hname) {
            if let Some(ip_str) = host_val.as_str().map(str::to_owned) {
                let mut m = Map::new();
                m.insert("ip".to_owned(), Value::String(ip_str));
                m.insert(field.to_owned(), Value::String(plain.to_owned()));
                *host_val = Value::Object(m);
            } else if let Some(hm) = host_val.as_object_mut() {
                hm.insert(field.to_owned(), Value::String(plain.to_owned()));
            }
        }
    }
}

fn build_full_export_json(
    cluster: &ClusterRecord,
    rev: &ClusterRevisionRecord,
    secrets: &HashMap<String, Vec<u8>>,
    manifests: &[ClusterManifestRecord],
) -> Value {
    let mut doc = revision_to_inventory_json(rev, None);
    if let Some(root) = doc.as_object_mut() {
        if let Some(vars_obj) = ensure_nested_object(root, "vars") {
            hydrate_export_var_secrets(vars_obj, secrets);
        }
        if let Some(hosts_obj) = ensure_nested_object(root, "hosts") {
            hydrate_export_host_secrets(hosts_obj, secrets);
        }

        root.insert(
            "monitoring".to_owned(),
            serde_json::json!({
                "enabled": cluster.monitor_enabled,
                "interval_s": cluster.monitor_interval_s,
            }),
        );

        if !manifests.is_empty() {
            let list: Vec<ImportedManifestEntry> = manifests
                .iter()
                .map(|m| ImportedManifestEntry {
                    name: m.name.clone(),
                    enabled: m.enabled,
                    apply_order: m.apply_order,
                    is_template: m.is_template,
                    content: m.content.clone(),
                })
                .collect();
            if let Ok(val) = serde_json::to_value(list) {
                root.insert("manifests".to_owned(), val);
            }
        }
    }
    doc
}

/// Lists all managed clusters (`GET /api/v1/clusters`).
///
/// # Errors
///
/// Returns [`ApiError::internal`] if querying `SQLite` fails.
pub async fn list_clusters(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
) -> Result<Json<ListClustersResponse>, ApiError> {
    let items = state
        .store()
        .list_clusters()
        .await
        .map_err(|e| ApiError::internal(format!("failed to list clusters: {e}")))?;
    Ok(Json(ListClustersResponse { items }))
}

async fn apply_initial_version_fill(
    store: &SqliteStore,
    doc: &mut Value,
    fill_recommended: bool,
    copy_from_cid: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(src_cid) = copy_from_cid.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = ensure_cluster_exists(store, src_cid).await?;
        let rev = store
            .get_latest_revision(src_cid)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| {
                ApiError::invalid_argument(format!(
                    "Source cluster '{src_cid}' has no configuration"
                ))
            })?;
        if let Some(src_vars) = rev.vars_json.as_object()
            && let Some(root) = doc.as_object_mut()
            && let Some(target_vars) = ensure_nested_object(root, "vars")
        {
            for key in crate::db::models::REQUIRED_VERSION_KEYS {
                if let Some(val) = src_vars.get(key) {
                    target_vars.insert(key.to_owned(), val.clone());
                }
            }
            if let Some(arch) = src_vars.get("download_arch") {
                target_vars.insert("download_arch".to_owned(), arch.clone());
            }
        }
        return Ok(());
    }
    if fill_recommended
        && let Some(root) = doc.as_object_mut()
        && let Some(target_vars) = ensure_nested_object(root, "vars")
    {
        for (k, v) in crate::db::recommended_stacks::recommended_stack_versions().to_json_map() {
            target_vars.insert(k, v);
        }
    }
    Ok(())
}

struct ParsedCreateClusterInput {
    name_raw: String,
    description: String,
    initial_doc: Value,
    source: RevisionSource,
    fill_recommended_versions: bool,
    copy_versions_from_cluster_id: Option<String>,
}

fn parse_create_cluster_payload(
    headers: &HeaderMap,
    query: CreateClusterQuery,
    body: &Bytes,
) -> Result<ParsedCreateClusterInput, ApiError> {
    if is_yaml_content_type(headers) {
        let yaml_str = std::str::from_utf8(body)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid UTF-8 YAML body: {e}")))?;
        let parsed: Value = serde_yml::from_str(yaml_str)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid inventory YAML: {e}")))?;
        let name_raw = query
            .name
            .unwrap_or_else(|| format!("imported-{:06x}", rand::random::<u32>() & 0x00ff_ffff));
        let description = query
            .description
            .unwrap_or_else(|| "Imported from inventory.yaml".to_owned());
        return Ok(ParsedCreateClusterInput {
            name_raw,
            description,
            initial_doc: parsed,
            source: RevisionSource::YamlImport,
            fill_recommended_versions: false,
            copy_versions_from_cluster_id: None,
        });
    }

    let req: CreateClusterJsonRequest = serde_json::from_slice(body)
        .map_err(|e| ApiError::invalid_argument(format!("Invalid JSON body: {e}")))?;
    if let Some(raw_yaml) = req.raw_yaml.as_deref().filter(|s| !s.trim().is_empty()) {
        let parsed: Value = serde_yml::from_str(raw_yaml)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid inventory YAML: {e}")))?;
        Ok(ParsedCreateClusterInput {
            name_raw: req.name,
            description: req.description,
            initial_doc: parsed,
            source: RevisionSource::YamlImport,
            fill_recommended_versions: false,
            copy_versions_from_cluster_id: None,
        })
    } else {
        let mut doc = clean_minimal_inventory_doc();
        apply_topology_preset(&mut doc, req.preset.as_deref());
        Ok(ParsedCreateClusterInput {
            name_raw: req.name,
            description: req.description,
            initial_doc: doc,
            source: RevisionSource::Webui,
            fill_recommended_versions: req.fill_recommended_versions,
            copy_versions_from_cluster_id: req.copy_versions_from_cluster_id,
        })
    }
}

/// Creates a new cluster from JSON options or imports a `v0.0.7` `inventory.yaml` (`POST /api/v1/clusters`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `409`, or `500`) if the cluster name is invalid/duplicate or `YAML` is malformed.
pub async fn create_cluster(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    headers: HeaderMap,
    Query(query): Query<CreateClusterQuery>,
    body: Bytes,
) -> Result<(StatusCode, Json<ClusterRecord>), ApiError> {
    let mut parsed = parse_create_cluster_payload(&headers, query, &body)?;
    apply_initial_version_fill(
        state.store(),
        &mut parsed.initial_doc,
        parsed.fill_recommended_versions,
        parsed.copy_versions_from_cluster_id.as_deref(),
    )
    .await?;

    let name = validate_cluster_name(&parsed.name_raw)?;
    if state
        .store()
        .get_cluster_by_name(&name)
        .await
        .map_err(|e| ApiError::internal(format!("failed to check cluster name: {e}")))?
        .is_some()
    {
        return Err(ApiError::conflict(format!(
            "Cluster with name '{name}' already exists"
        )));
    }

    let norm = normalize_inventory_doc(&parsed.initial_doc)?;
    let (_flat, configured, _warnings) = validate_normalized_doc(&norm)?;
    let status = if configured {
        ClusterStatus::Configured
    } else {
        ClusterStatus::Draft
    };
    let cid = generate_cluster_id();

    let monitor_enabled = norm.monitoring.is_some_and(|m| m.enabled);
    let monitor_interval_s = norm.monitoring.map_or(300, |m| m.interval_s);

    let created = state
        .store()
        .create_cluster(CreateClusterInput {
            id: cid.clone(),
            name,
            description: parsed.description,
            status,
            configured,
            monitor_enabled,
            monitor_interval_s,
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to create cluster: {e}")))?;

    let _rev = state
        .store()
        .create_revision(CreateRevisionInput {
            cluster_id: cid.clone(),
            vars_json: norm.vars,
            hosts_json: norm.hosts,
            roles_json: norm.roles,
            role_vars_json: norm.role_vars,
            change_note: "Initial cluster creation".to_owned(),
            source: parsed.source,
            configured,
            status: Some(status),
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to persist initial revision: {e}")))?;

    persist_extracted_secrets(state.store(), &cid, &norm.extracted_secrets).await?;
    persist_imported_manifests(state.store(), &cid, &norm.manifests).await?;

    let refreshed = state
        .store()
        .get_cluster(&cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to reload created cluster: {e}")))?
        .unwrap_or(created);

    Ok((StatusCode::CREATED, Json(refreshed)))
}

/// Returns metadata for a single cluster (`GET /api/v1/clusters/{cid}`).
///
/// # Errors
///
/// Returns [`ApiError::not_found`] if the cluster does not exist.
pub async fn get_cluster(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<ClusterRecord>, ApiError> {
    let cluster = ensure_cluster_exists(state.store(), &cid).await?;
    Ok(Json(cluster))
}

/// Updates cluster display metadata (`PATCH /api/v1/clusters/{cid}`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, or `409`) if invalid, missing, locked, or duplicate name.
pub async fn patch_cluster(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<PatchClusterRequest>,
) -> Result<Json<ClusterRecord>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "patch_cluster")?;
    let existing = ensure_cluster_exists(state.store(), &cid).await?;
    let new_name = match req.name {
        Some(ref raw) => {
            let valid = validate_cluster_name(raw)?;
            if valid != existing.name
                && state
                    .store()
                    .get_cluster_by_name(&valid)
                    .await
                    .map_err(|e| ApiError::internal(e.to_string()))?
                    .is_some()
            {
                return Err(ApiError::conflict(format!(
                    "Cluster with name '{valid}' already exists"
                )));
            }
            Some(valid)
        }
        None => None,
    };

    let updated = state
        .store()
        .update_cluster(
            &cid,
            UpdateClusterInput {
                name: new_name,
                description: req.description,
                ..UpdateClusterInput::default()
            },
        )
        .await
        .map_err(|e| ApiError::internal(format!("failed to update cluster: {e}")))?;
    Ok(Json(updated))
}

/// Deletes a cluster and cascades all 12-table records (`DELETE /api/v1/clusters/{cid}`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `409`) if missing or if an active job holds `ClusterLock(cid)`.
pub async fn delete_cluster(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<DeleteClusterResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "delete_cluster")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let deleted = state
        .store()
        .delete_cluster(&cid)
        .await
        .map_err(|e| ApiError::internal(format!("failed to delete cluster '{cid}': {e}")))?;
    Ok(Json(DeleteClusterResponse { id: cid, deleted }))
}

/// Clones a cluster's latest configuration and manifests into a new cluster (`POST /api/v1/clusters/{cid}/clone`).
///
/// `copy_secrets` defaults to `false`; certificates and backups are never copied.
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) if source is missing or target name conflicts.
pub async fn clone_cluster(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<CloneClusterRequest>,
) -> Result<(StatusCode, Json<ClusterRecord>), ApiError> {
    let source = ensure_cluster_exists(state.store(), &cid).await?;
    let new_name = validate_cluster_name(&req.name)?;
    if state
        .store()
        .get_cluster_by_name(&new_name)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .is_some()
    {
        return Err(ApiError::conflict(format!(
            "Cluster with name '{new_name}' already exists"
        )));
    }

    let rev = state
        .store()
        .get_latest_revision(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found(format!("Cluster '{cid}' has no configuration")))?;

    let new_cid = generate_cluster_id();
    let desc = req
        .description
        .unwrap_or_else(|| format!("Cloned from {}", source.name));
    let new_status = if source.configured {
        ClusterStatus::Configured
    } else {
        ClusterStatus::Draft
    };

    let created = state
        .store()
        .create_cluster(CreateClusterInput {
            id: new_cid.clone(),
            name: new_name,
            description: desc,
            status: new_status,
            configured: source.configured,
            monitor_enabled: false,
            monitor_interval_s: source.monitor_interval_s.max(300),
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to create cloned cluster: {e}")))?;

    let _ = state
        .store()
        .create_revision(CreateRevisionInput {
            cluster_id: new_cid.clone(),
            vars_json: rev.vars_json,
            hosts_json: rev.hosts_json,
            roles_json: rev.roles_json,
            role_vars_json: rev.role_vars_json,
            change_note: format!("Cloned from {}", source.name),
            source: RevisionSource::Clone,
            configured: source.configured,
            status: Some(new_status),
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to clone revision: {e}")))?;

    let manifests = state
        .store()
        .list_manifests(&cid, false)
        .await
        .map_err(|e| ApiError::internal(format!("failed to list source manifests: {e}")))?;
    for m in manifests {
        let _ = state
            .store()
            .upsert_manifest(UpsertManifestInput {
                cluster_id: new_cid.clone(),
                name: m.name,
                content: m.content,
                is_template: m.is_template,
                enabled: m.enabled,
                apply_order: m.apply_order,
            })
            .await
            .map_err(|e| ApiError::internal(format!("failed to clone manifest: {e}")))?;
    }

    if req.copy_secrets {
        let decrypted = state
            .store()
            .decrypt_all_secrets(&cid)
            .await
            .map_err(|e| ApiError::internal(format!("failed to copy secrets: {e}")))?;
        for (k, bytes) in decrypted {
            state
                .store()
                .upsert_secret(&new_cid, &k, bytes)
                .await
                .map_err(|e| ApiError::internal(format!("failed to re-encrypt secret: {e}")))?;
        }
    }

    let refreshed = state
        .store()
        .get_cluster(&new_cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .unwrap_or(created);
    Ok((StatusCode::CREATED, Json(refreshed)))
}

/// Returns the current masked cluster configuration and secret fingerprints (`GET /api/v1/clusters/{cid}/config`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster or its configuration revision is missing.
pub async fn get_cluster_config(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<GetClusterConfigResponse>, ApiError> {
    let cluster = ensure_cluster_exists(state.store(), &cid).await?;
    let rev = state
        .store()
        .get_latest_revision(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found(format!("Cluster '{cid}' has no configuration")))?;
    let secret_fingerprints = state
        .store()
        .secret_fingerprints(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let norm = NormalizedClusterDoc {
        vars: rev.vars_json.clone(),
        hosts: rev.hosts_json.clone(),
        roles: rev.roles_json.clone(),
        role_vars: rev.role_vars_json.clone(),
        extracted_secrets: Vec::new(),
        manifests: Vec::new(),
        monitoring: None,
    };
    let (flat, configured, warnings) = validate_normalized_doc(&norm)?;
    let inventory = revision_to_inventory_json(&rev, Some(&secret_fingerprints));
    let masked_yaml = serde_yml::to_string(&inventory)
        .map_err(|e| ApiError::internal(format!("failed to serialize YAML: {e}")))?;

    Ok(Json(GetClusterConfigResponse {
        cluster,
        revision: rev.revision,
        configured,
        hosts_count: count_cluster_hosts(&flat),
        inventory,
        derived: extract_derived(&flat),
        groups: flat.groups,
        masked_yaml,
        secret_fingerprints,
        warnings,
    }))
}

fn parse_write_doc(headers: &HeaderMap, body: &Bytes) -> Result<Value, ApiError> {
    if is_yaml_content_type(headers) {
        let yaml_str = std::str::from_utf8(body)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid UTF-8 YAML body: {e}")))?;
        return serde_yml::from_str(yaml_str)
            .map_err(|e| ApiError::invalid_argument(format!("Invalid YAML: {e}")));
    }
    if let Ok(tagged) = serde_json::from_slice::<StructuredOrYamlPayload>(body) {
        return match tagged {
            StructuredOrYamlPayload::Structured { inventory } => Ok(inventory),
            StructuredOrYamlPayload::Yaml { raw_yaml } => serde_yml::from_str(&raw_yaml)
                .map_err(|e| ApiError::invalid_argument(format!("Invalid YAML: {e}"))),
        };
    }
    serde_json::from_slice(body)
        .map_err(|e| ApiError::invalid_argument(format!("Invalid JSON config body: {e}")))
}

/// Replaces a cluster's configuration creating a new revision (`PUT /api/v1/clusters/{cid}/config`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) if locked, invalid, or missing.
pub async fn put_cluster_config(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<SaveClusterConfigResponse>, ApiError> {
    let _lock = state.jobs().try_acquire_cluster_lock(&cid, "put_config")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let candidate = parse_write_doc(&headers, &body)?;
    let norm = normalize_inventory_doc(&candidate)?;
    let (flat, configured, warnings) = validate_normalized_doc(&norm)?;
    let next_status = if configured {
        ClusterStatus::Configured
    } else {
        ClusterStatus::Draft
    };

    let rev = state
        .store()
        .create_revision(CreateRevisionInput {
            cluster_id: cid.clone(),
            vars_json: norm.vars,
            hosts_json: norm.hosts,
            roles_json: norm.roles,
            role_vars_json: norm.role_vars,
            change_note: "Replace configuration via PUT".to_owned(),
            source: RevisionSource::ApiPut,
            configured,
            status: Some(next_status),
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to save revision: {e}")))?;

    persist_extracted_secrets(state.store(), &cid, &norm.extracted_secrets).await?;
    persist_imported_manifests(state.store(), &cid, &norm.manifests).await?;
    if let Some(mon) = norm.monitoring {
        let _ = state
            .store()
            .update_cluster(
                &cid,
                UpdateClusterInput {
                    monitor_enabled: Some(mon.enabled),
                    monitor_interval_s: Some(mon.interval_s),
                    ..UpdateClusterInput::default()
                },
            )
            .await
            .map_err(|e| ApiError::internal(format!("failed to apply monitoring config: {e}")))?;
    }
    let secret_fingerprints = state
        .store()
        .secret_fingerprints(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    Ok(Json(SaveClusterConfigResponse {
        saved: true,
        revision: rev.revision,
        configured,
        hosts_count: count_cluster_hosts(&flat),
        derived: extract_derived(&flat),
        groups: flat.groups,
        secret_fingerprints,
        warnings,
    }))
}

/// Incrementally merges a JSON RFC 7396 patch or `YAML` patch into a cluster's configuration
/// (`PATCH /api/v1/clusters/{cid}/config`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400`, `404`, `409`, or `500`) if locked, invalid, or missing.
pub async fn patch_cluster_config(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<SaveClusterConfigResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "patch_config")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let existing_rev = state
        .store()
        .get_latest_revision(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found(format!("Cluster '{cid}' has no configuration")))?;

    let mut merged = revision_to_inventory_json(&existing_rev, None);
    let patch_doc = parse_write_doc(&headers, &body)?;
    json_merge_patch(&mut merged, &patch_doc);

    let norm = normalize_inventory_doc(&merged)?;
    let (flat, configured, warnings) = validate_normalized_doc(&norm)?;
    let next_status = if configured {
        ClusterStatus::Configured
    } else {
        ClusterStatus::Draft
    };

    let rev = state
        .store()
        .create_revision(CreateRevisionInput {
            cluster_id: cid.clone(),
            vars_json: norm.vars,
            hosts_json: norm.hosts,
            roles_json: norm.roles,
            role_vars_json: norm.role_vars,
            change_note: "Merge patch via PATCH".to_owned(),
            source: RevisionSource::ApiPatch,
            configured,
            status: Some(next_status),
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to save patched revision: {e}")))?;

    persist_extracted_secrets(state.store(), &cid, &norm.extracted_secrets).await?;
    persist_imported_manifests(state.store(), &cid, &norm.manifests).await?;
    if let Some(mon) = norm.monitoring {
        let _ = state
            .store()
            .update_cluster(
                &cid,
                UpdateClusterInput {
                    monitor_enabled: Some(mon.enabled),
                    monitor_interval_s: Some(mon.interval_s),
                    ..UpdateClusterInput::default()
                },
            )
            .await
            .map_err(|e| ApiError::internal(format!("failed to apply monitoring config: {e}")))?;
    }
    let secret_fingerprints = state
        .store()
        .secret_fingerprints(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    Ok(Json(SaveClusterConfigResponse {
        saved: true,
        revision: rev.revision,
        configured,
        hosts_count: count_cluster_hosts(&flat),
        derived: extract_derived(&flat),
        groups: flat.groups,
        secret_fingerprints,
        warnings,
    }))
}

/// Resets a cluster's configuration to the clean-slate skeleton (`DELETE /api/v1/clusters/{cid}/config`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404`, `409`, or `500`) if missing or locked.
pub async fn reset_cluster_config(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
) -> Result<Json<ResetClusterConfigResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "reset_config")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let blank_doc = clean_minimal_inventory_doc();
    let norm = normalize_inventory_doc(&blank_doc)?;

    let rev = state
        .store()
        .create_revision(CreateRevisionInput {
            cluster_id: cid,
            vars_json: norm.vars,
            hosts_json: norm.hosts,
            roles_json: norm.roles,
            role_vars_json: norm.role_vars,
            change_note: "Reset to clean blank config".to_owned(),
            source: RevisionSource::ApiPut,
            configured: false,
            status: Some(ClusterStatus::Draft),
        })
        .await
        .map_err(|e| ApiError::internal(format!("failed to reset config: {e}")))?;

    Ok(Json(ResetClusterConfigResponse {
        reset: true,
        revision: rev.revision,
        configured: false,
        hosts_count: 0,
    }))
}

/// Exports a complete, directly re-importable `YAML` or `JSON` configuration document
/// (`GET /api/v1/clusters/{cid}/config/export`), including decrypted cluster credentials,
/// SSH private key/CA, custom manifests, and monitoring policy.
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster, revision, or secrets fail to load.
pub async fn export_cluster_config(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Query(query): Query<ExportConfigQuery>,
) -> Result<Response, ApiError> {
    let cluster = ensure_cluster_exists(state.store(), &cid).await?;
    let rev = state
        .store()
        .get_latest_revision(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found(format!("Cluster '{cid}' has no configuration")))?;
    let plain_secrets =
        state.store().decrypt_all_secrets(&cid).await.map_err(|e| {
            ApiError::internal(format!("failed to decrypt secrets for export: {e}"))
        })?;
    let manifests = state
        .store()
        .list_manifests(&cid, false)
        .await
        .map_err(|e| ApiError::internal(format!("failed to list manifests for export: {e}")))?;

    let full_doc = build_full_export_json(&cluster, &rev, &plain_secrets, &manifests);
    let as_json = query
        .format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("json"));
    let (content, mime, ext) = if as_json {
        let s = serde_json::to_string_pretty(&full_doc)
            .map_err(|e| ApiError::internal(format!("JSON export error: {e}")))?;
        (s, "application/json", "json")
    } else {
        let s = serde_yml::to_string(&full_doc)
            .map_err(|e| ApiError::internal(format!("YAML export error: {e}")))?;
        (s, "application/x-yaml", "yaml")
    };

    let disp = format!("attachment; filename=\"{}-inventory.{ext}\"", cluster.name);
    let mut res = Response::new(Body::from(content));
    *res.status_mut() = StatusCode::OK;
    res.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    if let Ok(hv) = HeaderValue::from_str(&disp) {
        res.headers_mut().insert(CONTENT_DISPOSITION, hv);
    }
    Ok(res)
}

/// Lists historical configuration revisions (`GET /api/v1/clusters/{cid}/config/revisions`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404` or `500`) if the cluster is missing.
pub async fn list_cluster_revisions(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Query(query): Query<ListRevisionsQuery>,
) -> Result<Json<ListRevisionsResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let limit = query.limit.unwrap_or(30).clamp(1, 100);
    let items = state
        .store()
        .list_revisions(&cid, limit)
        .await
        .map_err(|e| ApiError::internal(format!("failed to list revisions: {e}")))?;
    Ok(Json(ListRevisionsResponse { items }))
}

/// Rolls back topology and variables to an earlier revision while preserving all current
/// encrypted `cluster_secrets` (`POST /api/v1/clusters/{cid}/config/rollback`).
///
/// # Errors
///
/// Returns [`ApiError`] (`404`, `409`, or `500`) if missing, locked, or target revision does not exist.
pub async fn rollback_cluster_config(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<RollbackConfigRequest>,
) -> Result<Json<RollbackConfigResponse>, ApiError> {
    let _lock = state
        .jobs()
        .try_acquire_cluster_lock(&cid, "rollback_config")?;
    let _ = ensure_cluster_exists(state.store(), &cid).await?;

    let rolled = state
        .store()
        .rollback_revision(
            &cid,
            req.revision,
            format!("Rollback to revision {}", req.revision),
        )
        .await
        .map_err(|e| {
            let msg = e.to_string();
            if msg.contains("not found") {
                ApiError::not_found(msg)
            } else {
                ApiError::internal(msg)
            }
        })?;

    let norm = NormalizedClusterDoc {
        vars: rolled.vars_json.clone(),
        hosts: rolled.hosts_json.clone(),
        roles: rolled.roles_json.clone(),
        role_vars: rolled.role_vars_json.clone(),
        extracted_secrets: Vec::new(),
        manifests: Vec::new(),
        monitoring: None,
    };
    let (_flat, configured, _warnings) = validate_normalized_doc(&norm)?;
    let status = if configured {
        ClusterStatus::Configured
    } else {
        ClusterStatus::Draft
    };
    let _ = state
        .store()
        .update_cluster(
            &cid,
            UpdateClusterInput {
                configured: Some(configured),
                status: Some(status),
                ..UpdateClusterInput::default()
            },
        )
        .await;

    let secret_fingerprints = state
        .store()
        .secret_fingerprints(&cid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    Ok(Json(RollbackConfigResponse {
        rolled_back: true,
        revision: rolled.revision,
        restored_from: req.revision,
        configured,
        secret_fingerprints,
    }))
}

/// Validates a candidate cluster configuration without persisting (`POST /api/v1/clusters/{cid}/config/validate`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400` or `404`) if the cluster does not exist or validation fails.
pub async fn validate_cluster_config(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ValidateConfigResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let candidate = if body.is_empty() {
        let rev = state
            .store()
            .get_latest_revision(&cid)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .ok_or_else(|| ApiError::not_found(format!("Cluster '{cid}' has no configuration")))?;
        revision_to_inventory_json(&rev, None)
    } else {
        parse_write_doc(&headers, &body)?
    };

    let norm = normalize_inventory_doc(&candidate)?;
    let (flat, configured, mut warnings) = validate_normalized_doc(&norm)?;
    let _ = build_target_configs_with_options(
        &flat,
        Some(&state.store().layout().known_hosts_path()),
        None,
    )
    .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    if let Some(obj) = norm.vars.as_object() {
        let missing = crate::inventory::missing_required_version_keys(obj);
        if !missing.is_empty() {
            warnings.push(format!(
                "Missing component version keys (fill all 14 versions in cluster vars): {}",
                missing.join(", ")
            ));
        }
    }

    Ok(Json(ValidateConfigResponse {
        valid: true,
        configured,
        hosts_count: count_cluster_hosts(&flat),
        derived: extract_derived(&flat),
        groups: flat.groups,
        warnings,
    }))
}

async fn probe_single_host(host: String, tc: crate::connector::TargetConfig) -> HostProbeResult {
    let ip = tc.host.clone();
    let started = Instant::now();
    let ip_q = ip.replace('\'', "'\"'\"'");
    let probe_cmd = format!(
        concat!(
            "printf 'UID=%s\\n' \"$(id -u)\"; ",
            "printf 'ARCH=%s\\n' \"$(uname -m)\"; ",
            "printf 'OS=%s\\n' \"$(grep -E '^PRETTY_NAME=' /etc/os-release 2>/dev/null | head -n1 | cut -d= -f2- | tr -d '\"')\"; ",
            "printf 'NICS=%s\\n' \"$(ls /sys/class/net 2>/dev/null | grep -vx lo | tr '\\n' ',')\"; ",
            "PNIC=\"$(ip -o -4 addr show 2>/dev/null | awk -v ip='{ip_q}' '{{split($4,a,\"/\"); if (a[1]==ip) {{sub(/@.*/,\"\",$2); print $2; exit}}}}')\"; ",
            "if [ -z \"$PNIC\" ]; then PNIC=\"$(ip -o route show default 2>/dev/null | awk '{{for(i=1;i<=NF;i++) if($i==\"dev\") {{print $(i+1); exit}}}}')\"; fi; ",
            "printf 'PRIMARY_NIC=%s\\n' \"$PNIC\"; ",
            "MISSING=''; for pkg in conntrack socat ipset ebtables curl tar; do ",
            "command -v \"$pkg\" >/dev/null 2>&1 || MISSING=\"${{MISSING}}${{pkg}},\"; done; ",
            "printf 'MISSING=%s\\n' \"$MISSING\""
        ),
        ip_q = ip_q
    );

    let fut = async move {
        let conn = create_connector(&tc).await.map_err(|e| e.to_string())?;
        let res = conn
            .execute_shell(&probe_cmd)
            .await
            .map_err(|e| e.to_string())?;
        let _ = conn.close().await;
        Ok::<_, String>(res)
    };

    match tokio::time::timeout(Duration::from_secs(10), fut).await {
        Ok(Ok(res)) if res.exit_code == 0 => {
            let stdout_str = String::from_utf8_lossy(&res.stdout);
            parse_probe_stdout(host, ip, &stdout_str, started)
        }
        Ok(Ok(res)) => HostProbeResult {
            host,
            ip,
            reachable: false,
            uid: None,
            os_pretty: String::new(),
            arch: String::new(),
            nics: Vec::new(),
            primary_nic: String::new(),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            missing_packages: Vec::new(),
            error: Some(format!(
                "Probe exited with code {}: {}",
                res.exit_code,
                String::from_utf8_lossy(&res.stderr).trim()
            )),
        },
        Ok(Err(err)) => HostProbeResult {
            host,
            ip,
            reachable: false,
            uid: None,
            os_pretty: String::new(),
            arch: String::new(),
            nics: Vec::new(),
            primary_nic: String::new(),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            missing_packages: Vec::new(),
            error: Some(err),
        },
        Err(_) => HostProbeResult {
            host,
            ip,
            reachable: false,
            uid: None,
            os_pretty: String::new(),
            arch: String::new(),
            nics: Vec::new(),
            primary_nic: String::new(),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            missing_packages: Vec::new(),
            error: Some("Host probe timed out after 10s".to_owned()),
        },
    }
}

fn parse_probe_stdout(host: String, ip: String, stdout: &str, started: Instant) -> HostProbeResult {
    let mut uid = None;
    let mut arch = String::new();
    let mut os_pretty = String::new();
    let mut nics = Vec::new();
    let mut primary_nic = String::new();
    let mut missing_packages = Vec::new();

    for line in stdout.lines() {
        if let Some(v) = line.strip_prefix("UID=") {
            uid = v.trim().parse::<u32>().ok();
        } else if let Some(v) = line.strip_prefix("ARCH=") {
            v.trim().clone_into(&mut arch);
        } else if let Some(v) = line.strip_prefix("OS=") {
            v.trim().clone_into(&mut os_pretty);
        } else if let Some(v) = line.strip_prefix("NICS=") {
            nics = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect();
        } else if let Some(v) = line.strip_prefix("PRIMARY_NIC=") {
            v.trim().clone_into(&mut primary_nic);
        } else if let Some(v) = line.strip_prefix("MISSING=") {
            missing_packages = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect();
        }
    }

    HostProbeResult {
        host,
        ip,
        reachable: true,
        uid,
        os_pretty,
        arch,
        nics,
        primary_nic,
        latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        missing_packages,
        error: None,
    }
}

/// Probes SSH connectivity and privilege escalation on cluster hosts (`POST /api/v1/clusters/{cid}/config/probe`).
///
/// # Errors
///
/// Returns [`ApiError`] (`400` or `404`) if the cluster does not exist or has no configured hosts.
pub async fn probe_cluster_hosts(
    _auth: RequireAuth,
    State(state): State<DaemonState>,
    AxumPath(cid): AxumPath<String>,
    Json(req): Json<ProbeHostsRequest>,
) -> Result<Json<ProbeHostsResponse>, ApiError> {
    let _ = ensure_cluster_exists(state.store(), &cid).await?;
    let loaded = load_inventory_from_cluster_store(state.store(), &cid, &[])
        .await
        .map_err(|e| ApiError::invalid_argument(e.to_string()))?;

    let targets: Vec<String> = if req.hosts.is_empty() {
        loaded
            .flat
            .groups
            .get("all")
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|h| h != "localhost")
            .collect()
    } else {
        req.hosts
    };

    if targets.is_empty() {
        return Err(ApiError::invalid_argument(
            "No target hosts configured in cluster inventory",
        ));
    }

    let mut handles = Vec::with_capacity(targets.len());
    for host in targets {
        let Some(tc) = loaded.target_configs.get(&host).cloned() else {
            return Err(ApiError::invalid_argument(format!(
                "Host '{host}' not found in cluster inventory"
            )));
        };
        handles.push(tokio::spawn(probe_single_host(host, tc)));
    }

    let mut results = Vec::with_capacity(handles.len());
    for h in handles {
        let item = h
            .await
            .map_err(|e| ApiError::internal(format!("host probe task failed: {e}")))?;
        results.push(item);
    }

    Ok(Json(ProbeHostsResponse { results }))
}
