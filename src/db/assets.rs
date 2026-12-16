//! Compiled-in official orchestration asset catalog and startup transaction reconciliation.

use crate::db::cipher::sha256_hex;
use crate::db::models::{AssetFormat, AssetKind, ReconcileReport};
use crate::error::RtkkError;
use rusqlite::{Transaction, params};
use std::collections::{HashMap, HashSet};

/// Compile-time descriptor of an official read-only orchestration asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinAssetSeed {
    /// Canonical primary key path stored in `builtin_assets.asset_path`.
    pub asset_path: &'static str,
    /// Asset kind discriminator.
    pub kind: AssetKind,
    /// Logical name unique within `kind`.
    pub logical_name: &'static str,
    /// Format (`yaml` or `gtmpl`).
    pub format: AssetFormat,
    /// Embedded UTF-8 asset content.
    pub content: &'static str,
}

/// Official embedded orchestration assets reconciled into `builtin_assets` on daemon startup.
pub const BUILTIN_ASSETS: &[BuiltinAssetSeed] = &[
    BuiltinAssetSeed {
        asset_path: "playbooks/deploy.yaml",
        kind: AssetKind::Playbook,
        logical_name: "deploy",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/deploy.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "playbooks/cleanup.yaml",
        kind: AssetKind::Playbook,
        logical_name: "cleanup",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/cleanup.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "playbooks/download.yaml",
        kind: AssetKind::Playbook,
        logical_name: "download",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/download.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "playbooks/harden.yaml",
        kind: AssetKind::Playbook,
        logical_name: "harden",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/harden.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "playbooks/scale-add.yaml",
        kind: AssetKind::Playbook,
        logical_name: "scale-add",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/scale-add.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "playbooks/scale-remove.yaml",
        kind: AssetKind::Playbook,
        logical_name: "scale-remove",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/scale-remove.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "playbooks/renew-certs.yaml",
        kind: AssetKind::Playbook,
        logical_name: "renew-certs",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/renew-certs.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/addon-metrics-server/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "addon-metrics-server",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/addon-metrics-server/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/addon-metrics-server/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "addon-metrics-server",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/addon-metrics-server/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/addon-nodelocaldns/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "addon-nodelocaldns",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/addon-nodelocaldns/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/addon-nodelocaldns/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "addon-nodelocaldns",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/addon-nodelocaldns/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/addon-openebs/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "addon-openebs",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/addon-openebs/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/addon-openebs/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "addon-openebs",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/addon-openebs/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/cni-cilium/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "cni-cilium",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/cni-cilium/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/cni-cilium/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "cni-cilium",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/cni-cilium/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/custom-manifests/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "custom-manifests",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/custom-manifests/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/custom-manifests/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "custom-manifests",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/custom-manifests/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/debian13-baseline/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "debian13-baseline",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/debian13-baseline/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/debian13-baseline/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "debian13-baseline",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/debian13-baseline/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/debian13-baseline-restore/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "debian13-baseline-restore",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/debian13-baseline-restore/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/debian13-baseline-restore/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "debian13-baseline-restore",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/debian13-baseline-restore/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/debian13-preflight/defaults/main.yaml",
        kind: AssetKind::RoleDefaults,
        logical_name: "debian13-preflight",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/debian13-preflight/defaults/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "roles/debian13-preflight/tasks/main.yaml",
        kind: AssetKind::RoleTasks,
        logical_name: "debian13-preflight",
        format: AssetFormat::Yaml,
        content: include_str!("../../configs/roles/debian13-preflight/tasks/main.yaml"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/cilium-values.yaml.gtmpl",
        kind: AssetKind::Template,
        logical_name: "cilium-values.yaml.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/cilium-values.yaml.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/containerd-config.toml.gtmpl",
        kind: AssetKind::Template,
        logical_name: "containerd-config.toml.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/containerd-config.toml.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/etcd.service.gtmpl",
        kind: AssetKind::Template,
        logical_name: "etcd.service.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/etcd.service.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/kube-vip.yaml.gtmpl",
        kind: AssetKind::Template,
        logical_name: "kube-vip.yaml.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/kube-vip.yaml.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/kubeadm-config.yaml.gtmpl",
        kind: AssetKind::Template,
        logical_name: "kubeadm-config.yaml.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/kubeadm-config.yaml.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/local-volume.yaml.gtmpl",
        kind: AssetKind::Template,
        logical_name: "local-volume.yaml.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/local-volume.yaml.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/metrics-server.yaml.gtmpl",
        kind: AssetKind::Template,
        logical_name: "metrics-server.yaml.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/metrics-server.yaml.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "templates/nodelocaldns.yaml.gtmpl",
        kind: AssetKind::Template,
        logical_name: "nodelocaldns.yaml.gtmpl",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/templates/nodelocaldns.yaml.gtmpl"),
    },
    BuiltinAssetSeed {
        asset_path: "specs/images.yaml",
        kind: AssetKind::ImagesSpec,
        logical_name: "images.yaml",
        format: AssetFormat::Gtmpl,
        content: include_str!("../../configs/images.yaml"),
    },
];

/// Reconciles `builtin_assets` inside an open write transaction against [`BUILTIN_ASSETS`].
///
/// Missing or modified assets are upserted by `(asset_path, content_sha256, builtin_version)`,
/// and any obsolete `asset_path` rows no longer present in the compiled binary are deleted.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if querying, upserting, or deleting rows fails.
pub fn reconcile_builtin_assets(
    tx: &Transaction<'_>,
    now_ms: i64,
) -> Result<ReconcileReport, RtkkError> {
    let builtin_version = env!("CARGO_PKG_VERSION");

    let mut existing: HashMap<String, (String, String)> = HashMap::new();
    {
        let mut stmt = tx
            .prepare("SELECT asset_path, content_sha256, builtin_version FROM builtin_assets")
            .map_err(|e| {
                RtkkError::Storage(format!("failed to prepare builtin asset scan: {e}"))
            })?;
        let rows = stmt
            .query_map([], |row| {
                let path: String = row.get(0)?;
                let sha: String = row.get(1)?;
                let ver: String = row.get(2)?;
                Ok((path, (sha, ver)))
            })
            .map_err(|e| RtkkError::Storage(format!("failed to scan builtin_assets: {e}")))?;

        for row in rows {
            let (path, meta) = row.map_err(|e| {
                RtkkError::Storage(format!("failed to read builtin asset row: {e}"))
            })?;
            existing.insert(path, meta);
        }
    }

    let mut desired_paths: HashSet<&'static str> = HashSet::with_capacity(BUILTIN_ASSETS.len());
    let mut report = ReconcileReport::default();

    for seed in BUILTIN_ASSETS {
        desired_paths.insert(seed.asset_path);
        let digest = sha256_hex(seed.content.as_bytes());
        let is_same = existing
            .get(seed.asset_path)
            .is_some_and(|(sha, ver)| sha == &digest && ver == builtin_version);
        if is_same {
            report.unchanged += 1;
            continue;
        }

        tx.execute(
            "INSERT INTO builtin_assets \
                (asset_path, kind, logical_name, format, builtin_version, content, content_sha256, updated_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(asset_path) DO UPDATE SET \
                kind = excluded.kind, \
                logical_name = excluded.logical_name, \
                format = excluded.format, \
                builtin_version = excluded.builtin_version, \
                content = excluded.content, \
                content_sha256 = excluded.content_sha256, \
                updated_at_ms = excluded.updated_at_ms",
            params![
                seed.asset_path,
                seed.kind.as_str(),
                seed.logical_name,
                seed.format.as_str(),
                builtin_version,
                seed.content,
                digest,
                now_ms,
            ],
        )
        .map_err(|e| {
            RtkkError::Storage(format!(
                "failed to upsert builtin asset {}: {e}",
                seed.asset_path
            ))
        })?;
        report.upserted += 1;
    }

    for stale_path in existing.keys() {
        if !desired_paths.contains(stale_path.as_str()) {
            let deleted = tx
                .execute(
                    "DELETE FROM builtin_assets WHERE asset_path = ?1",
                    params![stale_path],
                )
                .map_err(|e| {
                    RtkkError::Storage(format!(
                        "failed to delete obsolete builtin asset {stale_path}: {e}"
                    ))
                })?;
            report.deleted += deleted;
        }
    }

    Ok(report)
}
