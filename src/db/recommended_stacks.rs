//! Read-only verified recommended version presets and official artifact source defaults.
//!
//! Nothing in this module is auto-seeded into `SQLite` on daemon startup. The `WebUI` and cluster
//! creation API consume read-only recommended component versions and official download source
//! defaults from `GET /api/v1/settings/artifact-sources`.

use crate::db::models::{ArtifactSources, StackVersions};
use std::collections::BTreeMap;

/// Default target CPU architecture for verified presets and download defaults.
pub const RECOMMENDED_STACK_ARCH: &str = "amd64";

/// Default `system_settings` key storing global artifact download sources.
pub const ARTIFACT_SOURCES_SETTING_KEY: &str = "artifact_sources";

/// Default 10 public container registry hostnames injected when Harbor transparent mirroring is disabled.
pub const DEFAULT_PUBLIC_REGISTRIES: &[&str] = &[
    "docker.io",
    "registry-1.docker.io",
    "index.docker.io",
    "registry.k8s.io",
    "quay.io",
    "gcr.io",
    "ghcr.io",
    "higress-registry.cn-hangzhou.cr.aliyuncs.com",
    "public.ecr.aws",
    "code.forgejo.org",
];

/// Returns the gate-verified 14-component compatibility version matrix.
#[must_use]
pub fn recommended_stack_versions() -> StackVersions {
    StackVersions {
        kube_version: "v1.37.2".to_owned(),
        etcd_version: "v3.7.4".to_owned(),
        containerd_version: "2.4.2".to_owned(),
        runc_version: "v1.5.3".to_owned(),
        cni_version: "v1.10.0".to_owned(),
        helm_version: "v4.3.2".to_owned(),
        coredns_version: "v1.14.6".to_owned(),
        kube_vip_version: "v1.3.2".to_owned(),
        pause_version: "3.10.2".to_owned(),
        nodelocaldns_version: "1.27.1".to_owned(),
        cilium_version: "v1.20.5".to_owned(),
        cilium_envoy_version: "v1.39.6-1794557904-dee711ff0e84b106edd0abcdd71961af1b870359"
            .to_owned(),
        openebs_version: "4.6.0".to_owned(),
        metrics_server_version: "v0.8.1".to_owned(),
    }
}

/// Returns the official upstream download source URLs and transport defaults.
#[must_use]
pub fn official_artifact_sources() -> ArtifactSources {
    let mut source_mirrors = BTreeMap::new();
    source_mirrors.insert("registry.k8s.io".to_owned(), String::new());
    source_mirrors.insert("quay.io".to_owned(), String::new());
    source_mirrors.insert("docker.io".to_owned(), String::new());

    ArtifactSources {
        download_arch: RECOMMENDED_STACK_ARCH.to_owned(),
        k8s_base_url: "https://dl.k8s.io/release".to_owned(),
        github_base_url: "https://github.com".to_owned(),
        helm_base_url: "https://get.helm.sh".to_owned(),
        cilium_helm_base_url: "https://helm.cilium.io".to_owned(),
        source_mirrors,
        http_timeout_secs: 600,
        retries: 3,
        layer_concurrency: 4,
        insecure: false,
    }
}
