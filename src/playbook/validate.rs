//! Pure in-memory static validator for `asset_overrides` single writes and batch imports.
//!
//! Enforces the four security & correctness gates defined in `IRON_RULES.md`:
//! 1. Strict canonical 28-asset allowlist (no path traversal or arbitrary filenames).
//! 2. Zero inline private-key PEM headers and zero URL `userinfo` credentials on non-comment lines.
//! 3. YAML formatting hygiene (no leading tab indentation, quoted `mode:` values), strict Role
//!    `defaults/main.yaml` YAML mapping checks, full 7-playbook overlay compilation, recursive
//!    Play/Task AST checks (`hosts.toml` locked to `mode: "0600"` and inline `{{ ... }}` syntax).
//! 4. Parse-only `.gtmpl` syntax checks (never evaluated) and sandboxed `specs/images.yaml`
//!    dry-run rendering (`fileExists` stubbed false, `tpl`/`include` disabled) into non-empty `ImagesFile`.

use crate::db::artifact_paths::validate_path_segment;
use crate::db::assets::{BUILTIN_ASSETS, BuiltinAssetSeed};
use crate::db::cipher::sha256_hex;
use crate::db::models::{
    AssetFormat, AssetKind, AssetOverrideSource, BackupCategory, BackupRecord, BuiltinAssetRecord,
    CertificatePair, CertificateRecord, ClusterManifestRecord, UpsertAssetOverrideInput,
    UpsertCertificateInput,
};
use crate::db::recommended_stacks::recommended_stack_versions;
use crate::db::{AssetStore, BoxFuture, SnapshotAssetStore};
use crate::error::RtkkError;
use crate::playbook::parser::compile_playbook_from_store;
use crate::registry::ImageSpec;
use crate::tasks::Task;
use crate::template::{json_to_gtmpl, render_template_string_sandboxed, validate_gtmpl_syntax};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// All 7 official playbooks compiled together whenever any Playbook or Role override is validated.
pub const OFFICIAL_PLAYBOOK_NAMES: [&str; 7] = [
    "deploy",
    "cleanup",
    "download",
    "harden",
    "scale-add",
    "scale-remove",
    "renew-certs",
];

/// Normalizes an incoming asset path (stripping leading `/`) and matches it strictly against
/// the 28 official editable orchestration assets (excluding legacy `skeletons/*`).
#[must_use]
pub fn resolve_editable_builtin_seed(raw_path: &str) -> Option<&'static BuiltinAssetSeed> {
    let trimmed = raw_path.trim().trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains("..") {
        return None;
    }
    BUILTIN_ASSETS.iter().find(|seed| {
        seed.asset_path == trimmed
            && matches!(
                seed.kind,
                AssetKind::Playbook
                    | AssetKind::RoleTasks
                    | AssetKind::RoleDefaults
                    | AssetKind::Template
                    | AssetKind::ImagesSpec
            )
    })
}

/// Overlay [`AssetStore`] combining pending candidate overrides over a frozen [`SnapshotAssetStore`].
struct OverlayAssetStore<'a> {
    base: &'a SnapshotAssetStore,
    pending: BTreeMap<String, BuiltinAssetRecord>,
}

impl AssetStore for OverlayAssetStore<'_> {
    fn get_builtin_asset<'a>(
        &'a self,
        asset_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<BuiltinAssetRecord>, RtkkError>> {
        let found = self
            .pending
            .get(asset_path)
            .cloned()
            .or_else(|| self.base.get_asset(asset_path).cloned());
        Box::pin(async move { Ok(found) })
    }

    fn list_builtin_templates(&self) -> BoxFuture<'_, Result<Vec<BuiltinAssetRecord>, RtkkError>> {
        let mut merged: BTreeMap<String, BuiltinAssetRecord> = BTreeMap::new();
        for (path, rec) in self.base.all_assets() {
            if rec.kind == AssetKind::Template {
                merged.insert(path.clone(), rec.clone());
            }
        }
        for (path, rec) in &self.pending {
            if rec.kind == AssetKind::Template {
                merged.insert(path.clone(), rec.clone());
            }
        }
        let list: Vec<BuiltinAssetRecord> = merged.into_values().collect();
        Box::pin(async move { Ok(list) })
    }

    fn get_cluster_manifest<'a>(
        &'a self,
        cluster_id: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<ClusterManifestRecord>, RtkkError>> {
        self.base.get_cluster_manifest(cluster_id, name)
    }

    fn list_enabled_cluster_manifests<'a>(
        &'a self,
        cluster_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<ClusterManifestRecord>, RtkkError>> {
        self.base.list_enabled_cluster_manifests(cluster_id)
    }

    fn decrypt_cluster_secret<'a>(
        &'a self,
        cluster_id: &'a str,
        secret_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, RtkkError>> {
        self.base.decrypt_cluster_secret(cluster_id, secret_key)
    }

    fn get_certificate_pair<'a>(
        &'a self,
        cluster_id: Option<&'a str>,
        logical_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<CertificatePair>, RtkkError>> {
        self.base.get_certificate_pair(cluster_id, logical_path)
    }

    fn upsert_certificate_pair(
        &self,
        input: UpsertCertificateInput,
    ) -> BoxFuture<'_, Result<CertificateRecord, RtkkError>> {
        self.base.upsert_certificate_pair(input)
    }

    fn get_backup_sha256<'a>(
        &'a self,
        cluster_id: &'a str,
        rel_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, RtkkError>> {
        self.base.get_backup_sha256(cluster_id, rel_path)
    }

    fn upsert_encrypted_backup<'a>(
        &'a self,
        cluster_id: &'a str,
        node_ip: &'a str,
        category: BackupCategory,
        rel_path: &'a str,
        plaintext: Vec<u8>,
    ) -> BoxFuture<'a, Result<BackupRecord, RtkkError>> {
        self.base
            .upsert_encrypted_backup(cluster_id, node_ip, category, rel_path, plaintext)
    }

    fn resolve_download_path(&self, rel_path: &str) -> Result<PathBuf, RtkkError> {
        self.base.resolve_download_path(rel_path)
    }
}

/// Validates a set of pending `asset_overrides` in memory against `snapshot` and produces
/// ready-to-persist [`UpsertAssetOverrideInput`] records.
///
/// # Errors
///
/// Returns a descriptive validation error string if any path, syntax, security, or compilation
/// invariant fails.
pub async fn validate_asset_overrides_overlay(
    snapshot: &SnapshotAssetStore,
    pending_contents: &BTreeMap<String, String>,
    source: AssetOverrideSource,
    note: &str,
) -> Result<Vec<UpsertAssetOverrideInput>, String> {
    if pending_contents.is_empty() {
        return Err("override payload must contain at least one asset".to_owned());
    }

    let mut overlay_records: BTreeMap<String, BuiltinAssetRecord> = BTreeMap::new();
    let mut outputs: Vec<UpsertAssetOverrideInput> = Vec::with_capacity(pending_contents.len());
    let mut touches_playbook_or_role = false;

    for (raw_path, content) in pending_contents {
        let seed = resolve_editable_builtin_seed(raw_path).ok_or_else(|| {
            format!(
                "asset path '{raw_path}' is not in the 28-asset official orchestration allowlist"
            )
        })?;
        let canonical_path = seed.asset_path;

        check_no_inline_secrets(canonical_path, content)?;

        if seed.format == AssetFormat::Yaml {
            check_yaml_formatting_hygiene(canonical_path, content)?;
        }

        match seed.kind {
            AssetKind::Playbook | AssetKind::RoleTasks => {
                if content.trim().is_empty() {
                    return Err(format!("{canonical_path}: YAML asset cannot be empty"));
                }
                touches_playbook_or_role = true;
            }
            AssetKind::RoleDefaults => {
                validate_role_defaults_mapping(canonical_path, content)?;
                touches_playbook_or_role = true;
            }
            AssetKind::Template => {
                validate_gtmpl_syntax(content)
                    .map_err(|e| format!("{canonical_path}: Go template syntax error: {e}"))?;
            }
            AssetKind::ImagesSpec => {
                validate_images_spec_sandboxed(canonical_path, content)?;
            }
        }

        let content_sha = sha256_hex(content.as_bytes());
        let base_builtin_sha = sha256_hex(seed.content.as_bytes());

        overlay_records.insert(
            canonical_path.to_owned(),
            BuiltinAssetRecord {
                asset_path: canonical_path.to_owned(),
                kind: seed.kind,
                logical_name: seed.logical_name.to_owned(),
                format: seed.format,
                builtin_version: env!("CARGO_PKG_VERSION").to_owned(),
                content: content.clone(),
                content_sha256: content_sha,
                updated_at_ms: 0,
            },
        );

        outputs.push(UpsertAssetOverrideInput {
            asset_path: canonical_path.to_owned(),
            kind: seed.kind,
            logical_name: seed.logical_name.to_owned(),
            format: seed.format,
            content: content.clone(),
            base_builtin_sha256: base_builtin_sha,
            source,
            note: note.to_owned(),
        });
    }

    if touches_playbook_or_role {
        let overlay = OverlayAssetStore {
            base: snapshot,
            pending: overlay_records,
        };
        compile_and_audit_all_playbooks_from_overlay(&overlay).await?;
    }

    Ok(outputs)
}

async fn compile_and_audit_all_playbooks_from_overlay(
    overlay: &OverlayAssetStore<'_>,
) -> Result<(), String> {
    for pb_name in OFFICIAL_PLAYBOOK_NAMES {
        let (compiled, _tpl_reg) = compile_playbook_from_store(overlay, pb_name)
            .await
            .map_err(|e| format!("overlay compilation failed for playbook '{pb_name}': {e}"))?;
        for (play_idx, play) in compiled.0.iter().enumerate() {
            if let Some(tasks) = &play.tasks {
                audit_tasks_recursive(pb_name, play_idx, tasks)?;
            }
        }
    }
    Ok(())
}

fn audit_tasks_recursive(pb_name: &str, play_idx: usize, tasks: &[Task]) -> Result<(), String> {
    for (task_idx, task) in tasks.iter().enumerate() {
        let label = task.name.as_deref().unwrap_or("<unnamed task>");
        audit_hosts_toml_mode(pb_name, play_idx, task_idx, label, task)?;
        audit_task_inline_templates(pb_name, label, task)?;
        if let Some(sub) = &task.block {
            audit_tasks_recursive(pb_name, play_idx, sub)?;
        }
        if let Some(sub) = &task.rescue {
            audit_tasks_recursive(pb_name, play_idx, sub)?;
        }
        if let Some(sub) = &task.always {
            audit_tasks_recursive(pb_name, play_idx, sub)?;
        }
    }
    Ok(())
}

fn audit_hosts_toml_mode(
    pb_name: &str,
    play_idx: usize,
    task_idx: usize,
    label: &str,
    task: &Task,
) -> Result<(), String> {
    for (module_name, module_val) in [("copy", &task.copy), ("template", &task.template)] {
        if let Some(Value::Object(obj)) = module_val
            && let Some(dest) = obj.get("dest").and_then(Value::as_str)
            && dest.contains("hosts.toml")
        {
            let mode = obj.get("mode").and_then(Value::as_str).map(str::trim);
            if mode != Some("0600") {
                return Err(format!(
                    "playbooks/{pb_name}.yaml play #{play_idx} task #{task_idx} ('{label}'): \
                     {module_name} task targeting hosts.toml must lock mode to \"0600\" (got {mode:?})"
                ));
            }
        }
    }
    Ok(())
}

fn audit_task_inline_templates(pb_name: &str, label: &str, task: &Task) -> Result<(), String> {
    for (field, val_opt) in [
        ("gen_cert", &task.gen_cert),
        ("template", &task.template),
        ("fetch", &task.fetch),
        ("http_get_file", &task.http_get_file),
        ("command", &task.command),
        ("shell", &task.shell),
        ("copy", &task.copy),
        ("systemd", &task.systemd),
        ("sysctl", &task.sysctl),
        ("modprobe", &task.modprobe),
        ("ensure_harbor_projects", &task.ensure_harbor_projects),
        ("pull_images", &task.pull_images),
        ("push_images", &task.push_images),
        ("loop", &task.r#loop),
        ("with_items", &task.with_items),
    ] {
        if let Some(v) = val_opt {
            audit_value_templates(pb_name, label, field, v)?;
        }
    }
    for (cond_field, cond_opt) in [
        ("when", &task.when),
        ("changed_when", &task.changed_when),
        ("failed_when", &task.failed_when),
    ] {
        if let Some(cond_val) = cond_opt {
            audit_condition_value(pb_name, label, cond_field, cond_val)?;
        }
    }
    Ok(())
}

fn audit_value_templates(
    pb_name: &str,
    label: &str,
    field: &str,
    val: &Value,
) -> Result<(), String> {
    match val {
        Value::String(s) => {
            if s.contains("{{") {
                validate_gtmpl_syntax(s).map_err(|e| {
                    format!("playbooks/{pb_name}.yaml task '{label}' ({field}): invalid template syntax: {e}")
                })?;
            }
            Ok(())
        }
        Value::Array(arr) => {
            for item in arr {
                audit_value_templates(pb_name, label, field, item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map {
                audit_value_templates(pb_name, label, &format!("{field}.{k}"), v)?;
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
    }
}

fn audit_condition_value(
    pb_name: &str,
    label: &str,
    field: &str,
    val: &Value,
) -> Result<(), String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("true")
                || trimmed.eq_ignore_ascii_case("false")
            {
                return Ok(());
            }
            if trimmed.contains("{{") {
                validate_gtmpl_syntax(trimmed).map_err(|e| {
                    format!("playbooks/{pb_name}.yaml task '{label}' ({field}): invalid condition template: {e}")
                })?;
            } else {
                let wrapped = format!("{{{{ {trimmed} }}}}");
                validate_gtmpl_syntax(&wrapped).map_err(|e| {
                    format!("playbooks/{pb_name}.yaml task '{label}' ({field}): invalid condition expression: {e}")
                })?;
            }
            Ok(())
        }
        Value::Array(arr) => {
            for item in arr {
                audit_condition_value(pb_name, label, field, item)?;
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => Ok(()),
    }
}

fn validate_role_defaults_mapping(asset_path: &str, content: &str) -> Result<(), String> {
    if content.trim().is_empty() {
        return Ok(());
    }
    let parsed: Value = serde_yml::from_str(content)
        .map_err(|e| format!("{asset_path}: invalid YAML in role defaults: {e}"))?;
    match parsed {
        Value::Null | Value::Object(_) => Ok(()),
        other => Err(format!(
            "{asset_path}: role defaults must be a YAML mapping, got {other}"
        )),
    }
}

#[derive(Debug, Deserialize)]
struct ValidatedImagesFile {
    images: Vec<ImageSpec>,
}

fn validate_images_spec_sandboxed(asset_path: &str, content: &str) -> Result<(), String> {
    validate_gtmpl_syntax(content)
        .map_err(|e| format!("{asset_path}: Go template syntax error: {e}"))?;

    let mut vars = recommended_stack_versions().to_json_map();
    vars.insert(
        "registry".to_owned(),
        json!({ "url": "sandbox.local/rtkk", "host": "sandbox.local" }),
    );
    vars.insert("cni_plugin".to_owned(), Value::String("cilium".to_owned()));
    vars.insert(
        "addons".to_owned(),
        json!({
            "nodelocaldns": true,
            "openebs_localpv": true,
            "metrics_server": true
        }),
    );
    vars.insert("extra_images".to_owned(), Value::Array(Vec::new()));

    let gtmpl_ctx = json_to_gtmpl(&Value::Object(vars));
    let rendered = render_template_string_sandboxed(content, &gtmpl_ctx)
        .map_err(|e| format!("{asset_path}: sandboxed dry-run render failed: {e}"))?;

    let parsed: ValidatedImagesFile = serde_yml::from_str(&rendered).map_err(|e| {
        format!("{asset_path}: rendered output is not a valid ImagesFile YAML: {e}")
    })?;
    if parsed.images.is_empty() {
        return Err(format!(
            "{asset_path}: rendered images list must not be empty"
        ));
    }
    for spec in &parsed.images {
        validate_path_segment("images[].name", &spec.name)
            .map_err(|e| format!("{asset_path}: {e}"))?;
        if spec.source.trim().is_empty() {
            return Err(format!(
                "{asset_path}: image '{}' has empty source",
                spec.name
            ));
        }
        if spec.target.trim().is_empty() {
            return Err(format!(
                "{asset_path}: image '{}' has empty target",
                spec.name
            ));
        }
    }
    Ok(())
}

fn check_no_inline_secrets(asset_path: &str, content: &str) -> Result<(), String> {
    for (idx, line) in content.lines().enumerate() {
        let lineno = idx.saturating_add(1);
        if contains_private_key_pem_header(line) {
            return Err(format!(
                "{asset_path}:{lineno}: inline private key PEM header is forbidden in orchestration assets"
            ));
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        let code_part = strip_inline_yaml_comment(trimmed);
        if contains_url_with_userinfo(code_part) {
            return Err(format!(
                "{asset_path}:{lineno}: URL with embedded userinfo credentials is forbidden in orchestration assets"
            ));
        }
    }
    Ok(())
}

fn contains_private_key_pem_header(line: &str) -> bool {
    let mut rest = line;
    while let Some(pos) = rest.find("-----BEGIN ") {
        let after = rest.get(pos + 11..).unwrap_or("");
        if let Some(end_pos) = after.find("PRIVATE KEY-----") {
            let middle = after.get(..end_pos).unwrap_or("");
            if middle
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ')
            {
                return true;
            }
        }
        rest = after;
    }
    false
}

fn contains_url_with_userinfo(line: &str) -> bool {
    let mut rest = line;
    while let Some(pos) = rest.find("://") {
        let prefix = rest.get(..pos).unwrap_or("");
        let scheme_ok = prefix
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'))
            .next()
            .is_some_and(|s| {
                !s.is_empty() && s.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
            });
        let after = rest.get(pos + 3..).unwrap_or("");
        if scheme_ok {
            let authority_end = after
                .find(['/', '?', '#', ' ', '\t', '"', '\''])
                .unwrap_or(after.len());
            let authority = after.get(..authority_end).unwrap_or("");
            if let Some((userinfo, host)) = authority.split_once('@')
                && !userinfo.is_empty()
                && !host.is_empty()
                && userinfo.contains(':')
            {
                return true;
            }
        }
        rest = after;
    }
    false
}

fn check_yaml_formatting_hygiene(asset_path: &str, content: &str) -> Result<(), String> {
    for (idx, line) in content.lines().enumerate() {
        let lineno = idx.saturating_add(1);
        let leading_ws: String = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        if leading_ws.contains('\t') {
            return Err(format!(
                "{asset_path}:{lineno}: tab character used in YAML indentation"
            ));
        }

        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(after_mode) = strip_mode_key_prefix(trimmed) {
            let raw_val = strip_inline_yaml_comment(after_mode).trim();
            let quoted = (raw_val.starts_with('"') && raw_val.ends_with('"') && raw_val.len() >= 2)
                || (raw_val.starts_with('\'') && raw_val.ends_with('\'') && raw_val.len() >= 2);
            if !quoted {
                return Err(format!(
                    "{asset_path}:{lineno}: unquoted mode value '{raw_val}'; wrap octal modes in quotes (e.g. mode: \"0600\")"
                ));
            }
        }
    }
    Ok(())
}

fn strip_mode_key_prefix(trimmed_line: &str) -> Option<&str> {
    let rest = trimmed_line.strip_prefix("mode")?;
    let after_ws = rest.trim_start_matches([' ', '\t']);
    after_ws.strip_prefix(':')
}

fn strip_inline_yaml_comment(val: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_ws = true;
    for (idx, ch) in val.char_indices() {
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if ch == '#' && !in_single && !in_double && prev_ws {
            return val.get(..idx).unwrap_or("").trim();
        }
        prev_ws = ch.is_whitespace();
    }
    val.trim()
}
