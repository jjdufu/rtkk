//! Single-source versioned (`v2`) artifact path contract, closed component allowlist,
//! and deterministic legacy flat-cache read fallback.

use crate::error::RtkkError;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// Supported CPU architectures for versioned artifact directories.
pub const SUPPORTED_ARCHES: &[&str] = &["amd64", "arm64"];

/// Closed allowlist of core binary components: `(component, version_var_key, filename)`.
pub const BINARY_COMPONENTS: &[(&str, &str, &str)] = &[
    ("kubeadm", "kube_version", "kubeadm"),
    ("kubelet", "kube_version", "kubelet"),
    ("kubectl", "kube_version", "kubectl"),
    ("runc", "runc_version", "runc"),
    ("helm", "helm_version", "helm"),
];

/// Closed allowlist of core archive/chart components: `(component, version_var_key, filename)`.
pub const ARCHIVE_COMPONENTS: &[(&str, &str, &str)] = &[
    ("containerd", "containerd_version", "containerd.tar.gz"),
    ("etcd", "etcd_version", "etcd.tar.gz"),
    ("cni_plugins", "cni_version", "cni-plugins.tgz"),
    ("helm_archive", "helm_version", "helm.tar.gz"),
    ("cilium_chart", "cilium_version", "cilium-chart.tgz"),
];

/// Canonical filename for the optional Debian 13 offline `.deb` dependency bundle.
pub const DEBIAN_DEPS_FILENAME: &str = "debian13-deps.tar.gz";

/// Canonical logical component key for the Debian 13 `.deb` dependency bundle.
pub const DEBIAN_DEPS_COMPONENT: &str = "debian_deps";

/// Path resolution mode controlling whether legacy flat cache fallback is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactPathMode {
    /// Read paths (deploy, scale-add, push, status scan, overview, inspection):
    /// prefer `v2` path and fall back deterministically to legacy flat path if present.
    Read,
    /// Write paths (download job, image pull, streaming upload): always target `v2`.
    Write,
}

/// Resolved artifact location within `<data_dir>/downloads`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedArtifactPath {
    /// Relative path under `<data_dir>/downloads/` (e.g. `v2/amd64/bin/kubectl/v1.37.2/kubectl`).
    pub rel_path: String,
    /// Diskless URI consumed by `copy.src` (e.g. `downloads://v2/amd64/bin/kubectl/v1.37.2/kubectl`).
    pub uri: String,
    /// Absolute filesystem path under `<data_dir>/downloads/`.
    pub abs_path: PathBuf,
    /// `true` when `ArtifactPathMode::Read` fell back to a legacy flat `downloads/{bin,tar,images}` file.
    pub legacy: bool,
}

impl ResolvedArtifactPath {
    /// Converts this resolved path to the JSON object injected into `artifact_paths.<key>`.
    #[must_use]
    pub fn to_var_value(&self) -> Value {
        json!({
            "uri": self.uri,
            "path": self.abs_path.to_string_lossy(),
            "rel_path": format!("downloads/{}", self.rel_path),
            "legacy": self.legacy,
        })
    }
}

/// Validates that `arch` is one of the supported architectures (`amd64` or `arm64`).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `arch` is not supported.
pub fn validate_arch(arch: &str) -> Result<&'static str, RtkkError> {
    match arch.trim() {
        "amd64" => Ok("amd64"),
        "arm64" => Ok("arm64"),
        other => Err(RtkkError::Storage(format!(
            "unsupported artifact arch '{other}' (expected 'amd64' or 'arm64')"
        ))),
    }
}

/// Validates that a single path segment (`version`, `tag`, `component`, `name`) is safe and non-empty.
///
/// Rejects empty strings, `.` / `..`, path separators, NUL bytes, whitespace, and non-safe characters.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if the segment is invalid.
pub fn validate_path_segment<'a>(label: &str, seg: &'a str) -> Result<&'a str, RtkkError> {
    let trimmed = seg.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err(RtkkError::Storage(format!(
            "invalid {label} path segment '{seg}'"
        )));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    {
        return Err(RtkkError::Storage(format!(
            "invalid characters in {label} path segment '{seg}'"
        )));
    }
    Ok(trimmed)
}

/// Normalizes a binary component alias against the closed binary allowlist.
///
/// Returns `(canonical_component, canonical_filename)`.
#[must_use]
pub fn resolve_binary_component(component: &str) -> Option<(&'static str, &'static str)> {
    let key = component.trim();
    for &(comp, _, filename) in BINARY_COMPONENTS {
        if key == comp || key == filename {
            return Some((comp, filename));
        }
    }
    None
}

/// Normalizes an archive/chart component alias against the closed archive allowlist.
///
/// Returns `(canonical_component, canonical_filename)`.
#[must_use]
pub fn resolve_archive_component(component: &str) -> Option<(&'static str, &'static str)> {
    let key = component.trim();
    match key {
        "containerd" | "containerd.tar.gz" => Some(("containerd", "containerd.tar.gz")),
        "etcd" | "etcd.tar.gz" => Some(("etcd", "etcd.tar.gz")),
        "cni_plugins" | "cni-plugins" | "cni-plugins.tgz" => {
            Some(("cni_plugins", "cni-plugins.tgz"))
        }
        "helm_archive" | "helm" | "helm.tar.gz" => Some(("helm_archive", "helm.tar.gz")),
        "cilium_chart" | "cilium-chart" | "cilium-chart.tgz" => {
            Some(("cilium_chart", "cilium-chart.tgz"))
        }
        _ => None,
    }
}

/// Returns `true` if `component` refers to the optional Debian 13 `.deb` dependency bundle.
#[must_use]
pub fn is_debian_deps_component(component: &str) -> bool {
    matches!(
        component.trim(),
        "debian_deps" | "debian13-deps" | "debian13-deps.tar.gz" | "debs"
    )
}

/// Extracts the canonical `<tag_dir>` segment from an image `source` reference.
///
/// If `source_ref` contains a digest (`@sha256:<hex>`), the digest takes precedence over any tag
/// and normalizes to `sha256-<lowercase_hex>`. Otherwise uses the explicit `:tag` after the last
/// `/`, falling back to `"latest"`.
#[must_use]
pub fn extract_image_tag_dir(source_ref: &str) -> String {
    let trimmed = source_ref.trim();
    if let Some((_, digest_part)) = trimmed.split_once('@') {
        let normalized = digest_part.trim().to_ascii_lowercase();
        if let Some(hex) = normalized.strip_prefix("sha256:")
            && !hex.is_empty()
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return format!("sha256-{hex}");
        }
        let sanitized: String = normalized
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        if !sanitized.is_empty() && sanitized != "." && sanitized != ".." {
            return sanitized;
        }
    }

    let last_slash = trimmed.rfind('/').map_or(0, |idx| idx.saturating_add(1));
    let tail = trimmed.get(last_slash..).unwrap_or("");
    if let Some((_, tag)) = tail.split_once(':') {
        let tag_trimmed = tag.trim();
        if !tag_trimmed.is_empty() && validate_path_segment("tag", tag_trimmed).is_ok() {
            return tag_trimmed.to_owned();
        }
    }

    "latest".to_owned()
}

/// Resolves a versioned binary path with optional legacy flat fallback (`downloads/bin/<name>`).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `arch`, `component`, or `version` fails allowlist/segment validation.
pub fn resolve_binary_path(
    downloads_root: &Path,
    arch: &str,
    component: &str,
    version: &str,
    mode: ArtifactPathMode,
) -> Result<ResolvedArtifactPath, RtkkError> {
    let valid_arch = validate_arch(arch)?;
    let (canonical_comp, filename) = resolve_binary_component(component)
        .ok_or_else(|| RtkkError::Storage(format!("unsupported binary component '{component}'")))?;
    let valid_ver = validate_path_segment("version", version)?;

    let v2_rel = format!("v2/{valid_arch}/bin/{canonical_comp}/{valid_ver}/{filename}");
    let legacy_rel = format!("bin/{filename}");
    Ok(finalize_resolution(
        downloads_root,
        v2_rel,
        Some(legacy_rel),
        mode,
    ))
}

/// Resolves a versioned archive/chart path with optional legacy flat fallback (`downloads/tar/<filename>`).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `arch`, `component`, or `version` fails allowlist/segment validation.
pub fn resolve_archive_path(
    downloads_root: &Path,
    arch: &str,
    component: &str,
    version: &str,
    mode: ArtifactPathMode,
) -> Result<ResolvedArtifactPath, RtkkError> {
    let valid_arch = validate_arch(arch)?;
    let (canonical_comp, filename) = resolve_archive_component(component).ok_or_else(|| {
        RtkkError::Storage(format!("unsupported archive component '{component}'"))
    })?;
    let valid_ver = validate_path_segment("version", version)?;

    let v2_rel = format!("v2/{valid_arch}/tar/{canonical_comp}/{valid_ver}/{filename}");
    let legacy_rel = format!("tar/{filename}");
    Ok(finalize_resolution(
        downloads_root,
        v2_rel,
        Some(legacy_rel),
        mode,
    ))
}

/// Resolves the Debian 13 offline `.deb` bundle path (`v2/<arch>/debs/debian13-deps.tar.gz`)
/// with optional legacy fallback (`tar/debian13-deps.tar.gz`).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `arch` is unsupported.
pub fn resolve_debian_deps_path(
    downloads_root: &Path,
    arch: &str,
    mode: ArtifactPathMode,
) -> Result<ResolvedArtifactPath, RtkkError> {
    let valid_arch = validate_arch(arch)?;
    let v2_rel = format!("v2/{valid_arch}/debs/{DEBIAN_DEPS_FILENAME}");
    let legacy_rel = format!("tar/{DEBIAN_DEPS_FILENAME}");
    Ok(finalize_resolution(
        downloads_root,
        v2_rel,
        Some(legacy_rel),
        mode,
    ))
}

/// Resolves the versioned OCI images root directory (`v2/<arch>/images`).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `arch` is unsupported.
pub fn resolve_images_dir(
    downloads_root: &Path,
    arch: &str,
) -> Result<ResolvedArtifactPath, RtkkError> {
    let valid_arch = validate_arch(arch)?;
    let rel_path = format!("v2/{valid_arch}/images");
    Ok(ResolvedArtifactPath {
        uri: format!("downloads://{rel_path}"),
        abs_path: downloads_root.join(&rel_path),
        rel_path,
        legacy: false,
    })
}

/// Resolves the `v2` archive path for a single container image (`v2/<arch>/images/<name>/<tag_dir>/<name>.tar`).
///
/// Note: Legacy flat image fallback (`images/<name>.tar`) requires validating tar contents against
/// `ImageSpec` (`cache_ready`), so callers inspecting/pushing images should check [`legacy_image_tar_path`]
/// alongside content verification rather than blind file-existence fallback.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `arch`, `name`, or `tag_dir` is invalid.
pub fn resolve_v2_image_tar_path(
    downloads_root: &Path,
    arch: &str,
    name: &str,
    tag_dir: &str,
) -> Result<ResolvedArtifactPath, RtkkError> {
    let valid_arch = validate_arch(arch)?;
    let valid_name = validate_path_segment("component", name)?;
    let valid_tag = validate_path_segment("tag", tag_dir)?;
    let rel_path = format!("v2/{valid_arch}/images/{valid_name}/{valid_tag}/{valid_name}.tar");
    Ok(ResolvedArtifactPath {
        uri: format!("downloads://{rel_path}"),
        abs_path: downloads_root.join(&rel_path),
        rel_path,
        legacy: false,
    })
}

/// Returns the legacy flat container image tar path (`images/<name>.tar`) if `name` is valid.
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `name` is an invalid path segment.
pub fn legacy_image_tar_path(
    downloads_root: &Path,
    name: &str,
) -> Result<ResolvedArtifactPath, RtkkError> {
    let valid_name = validate_path_segment("component", name)?;
    let rel_path = format!("images/{valid_name}.tar");
    Ok(ResolvedArtifactPath {
        uri: format!("downloads://{rel_path}"),
        abs_path: downloads_root.join(&rel_path),
        rel_path,
        legacy: true,
    })
}

/// Resolves a versioned upload target relative path (under `<data_dir>/downloads/`) for
/// `POST /api/v1/artifacts/upload`.
///
/// Always targets `v2` (`ArtifactPathMode::Write`).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] on invalid category, architecture, component, version, or tag.
pub fn resolve_upload_v2_path(
    downloads_root: &Path,
    category: &str,
    arch: &str,
    component: Option<&str>,
    version: Option<&str>,
    tag: Option<&str>,
) -> Result<ResolvedArtifactPath, RtkkError> {
    let cat = category.trim();
    match cat {
        "bin" => {
            let comp = component.ok_or_else(|| {
                RtkkError::Storage("bin upload requires 'component' query parameter".to_owned())
            })?;
            let ver = version.ok_or_else(|| {
                RtkkError::Storage("bin upload requires 'version' query parameter".to_owned())
            })?;
            resolve_binary_path(downloads_root, arch, comp, ver, ArtifactPathMode::Write)
        }
        "tar" => {
            let comp = component.ok_or_else(|| {
                RtkkError::Storage("tar upload requires 'component' query parameter".to_owned())
            })?;
            if is_debian_deps_component(comp) {
                return resolve_debian_deps_path(downloads_root, arch, ArtifactPathMode::Write);
            }
            let ver = version.ok_or_else(|| {
                RtkkError::Storage("tar upload requires 'version' query parameter".to_owned())
            })?;
            resolve_archive_path(downloads_root, arch, comp, ver, ArtifactPathMode::Write)
        }
        "debs" => resolve_debian_deps_path(downloads_root, arch, ArtifactPathMode::Write),
        "images" => {
            let comp = component.ok_or_else(|| {
                RtkkError::Storage("images upload requires 'component' query parameter".to_owned())
            })?;
            let raw_tag = tag.or(version).ok_or_else(|| {
                RtkkError::Storage("images upload requires 'tag' query parameter".to_owned())
            })?;
            resolve_v2_image_tar_path(downloads_root, arch, comp, raw_tag)
        }
        other => Err(RtkkError::Storage(format!(
            "unsupported upload category '{other}' (expected bin, tar, debs, or images)"
        ))),
    }
}

/// Builds the `artifact_paths` JSON object injected into cluster or stack-profile inventory vars.
///
/// Missing component versions are skipped gracefully (non-blocking for draft clusters).
///
/// # Errors
///
/// Returns [`RtkkError::Storage`] if `arch` is unsupported.
pub fn build_artifact_paths_var(
    downloads_root: &Path,
    arch: &str,
    vars: &Map<String, Value>,
    mode: ArtifactPathMode,
) -> Result<Value, RtkkError> {
    let valid_arch = validate_arch(arch)?;
    let mut map = Map::new();

    for &(comp, ver_key, _) in BINARY_COMPONENTS {
        if let Some(ver) = non_empty_str(vars, ver_key)
            && let Ok(resolved) = resolve_binary_path(downloads_root, valid_arch, comp, ver, mode)
        {
            map.insert(comp.to_owned(), resolved.to_var_value());
        }
    }

    for &(comp, ver_key, _) in ARCHIVE_COMPONENTS {
        if let Some(ver) = non_empty_str(vars, ver_key)
            && let Ok(resolved) = resolve_archive_path(downloads_root, valid_arch, comp, ver, mode)
        {
            map.insert(comp.to_owned(), resolved.to_var_value());
        }
    }

    let debs = resolve_debian_deps_path(downloads_root, valid_arch, mode)?;
    map.insert(DEBIAN_DEPS_COMPONENT.to_owned(), debs.to_var_value());

    let images_dir = resolve_images_dir(downloads_root, valid_arch)?;
    map.insert("images_dir".to_owned(), images_dir.to_var_value());

    Ok(Value::Object(map))
}

fn non_empty_str<'a>(vars: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    vars.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn finalize_resolution(
    downloads_root: &Path,
    v2_rel: String,
    legacy_rel: Option<String>,
    mode: ArtifactPathMode,
) -> ResolvedArtifactPath {
    let v2_abs = downloads_root.join(&v2_rel);
    if mode == ArtifactPathMode::Read
        && !v2_abs.is_file()
        && let Some(leg_rel) = legacy_rel
    {
        let leg_abs = downloads_root.join(&leg_rel);
        if leg_abs.is_file() {
            return ResolvedArtifactPath {
                uri: format!("downloads://{leg_rel}"),
                abs_path: leg_abs,
                rel_path: leg_rel,
                legacy: true,
            };
        }
    }
    ResolvedArtifactPath {
        uri: format!("downloads://{v2_rel}"),
        abs_path: v2_abs,
        rel_path: v2_rel,
        legacy: false,
    }
}
