//! `Docker`-save compatible `.tar` archive writer and existing-archive contract verifier.

use super::image_list::ImageSpec;
use super::manifest::ManifestEntry;
use super::media::{MEDIA_META_NAME, MediaMeta};
use super::pull::PulledImage;
use super::tar::{leaf_repo_and_tag, validate_tar_entry_path};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Read as _, Write};
use std::path::{Path, PathBuf};

pub(super) fn write_legacy_tar(pulled: &PulledImage, output_tar: &Path) -> Result<(), String> {
    if let Some(parent) = output_tar.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create output dir {}: {e}", parent.display()))?;
    }
    let pid = std::process::id();
    let tmp_path = output_tar.with_extension(format!("tar.tmp.{pid}"));
    let _ = std::fs::remove_file(&tmp_path);
    write_legacy_tar_to_path(pulled, &tmp_path).inspect_err(|_e| {
        let _ = std::fs::remove_file(&tmp_path);
    })?;
    {
        let f =
            File::open(&tmp_path).map_err(|e| format!("failed to open tmp tar for fsync: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("failed to fsync tmp tar: {e}"))?;
    }
    std::fs::rename(&tmp_path, output_tar).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!(
            "failed to rename {} -> {}: {e}",
            tmp_path.display(),
            output_tar.display()
        )
    })?;
    Ok(())
}

fn write_legacy_tar_to_path(pulled: &PulledImage, path: &Path) -> Result<(), String> {
    let config_hex = strip_sha256_prefix(&pulled.config_digest)?;
    let config_name = format!("{config_hex}.json");
    let mut layer_names = Vec::with_capacity(pulled.layers.len());
    let mut media = MediaMeta {
        source_ref: Some(pulled.source_ref.clone()),
        config: Some(pulled.config_media_type.clone()),
        layers: HashMap::new(),
    };
    for layer in &pulled.layers {
        let hex = strip_sha256_prefix(&layer.digest)?;
        let name = format!("layers/{hex}/layer.tar");
        media.layers.insert(name.clone(), layer.media_type.clone());
        layer_names.push(name);
    }
    let entry = ManifestEntry {
        config: config_name.clone(),
        repo_tags: Some(vec![pulled.target_ref.clone()]),
        layers: layer_names.clone(),
    };
    let manifest_json = serde_json::to_vec(&vec![entry])
        .map_err(|e| format!("failed to serialize manifest.json: {e}"))?;
    let media_json = serde_json::to_vec(&media)
        .map_err(|e| format!("failed to serialize rtkk-media.json: {e}"))?;
    let file =
        File::create(path).map_err(|e| format!("failed to create tar {}: {e}", path.display()))?;
    let mut builder = tar::Builder::new(BufWriter::new(file));
    append_bytes(&mut builder, "manifest.json", &manifest_json)?;
    append_bytes(&mut builder, MEDIA_META_NAME, &media_json)?;
    append_file_stream(&mut builder, &config_name, &pulled.config_path)?;
    for (layer, name) in pulled.layers.iter().zip(layer_names.iter()) {
        append_file_stream(&mut builder, name, &layer.path)?;
    }
    builder
        .finish()
        .map_err(|e| format!("failed to finish tar archive: {e}"))?;
    Ok(())
}

fn append_bytes<W: Write>(
    builder: &mut tar::Builder<W>,
    name: &str,
    data: &[u8],
) -> Result<(), String> {
    let mut header = tar::Header::new_gnu();
    header
        .set_path(name)
        .map_err(|e| format!("tar set_path {name}: {e}"))?;
    let size = u64::try_from(data.len()).map_err(|_| format!("blob too large for tar: {name}"))?;
    header.set_size(size);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append(&header, data)
        .map_err(|e| format!("tar append {name}: {e}"))?;
    Ok(())
}

fn append_file_stream<W: Write>(
    builder: &mut tar::Builder<W>,
    name: &str,
    path: &Path,
) -> Result<(), String> {
    let file = File::open(path)
        .map_err(|e| format!("failed to open blob {} for tar: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("failed to stat blob {}: {e}", path.display()))?;
    let mut header = tar::Header::new_gnu();
    header
        .set_path(name)
        .map_err(|e| format!("tar set_path {name}: {e}"))?;
    header.set_size(meta.len());
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append(&header, file)
        .map_err(|e| format!("tar append stream {name}: {e}"))?;
    Ok(())
}

fn strip_sha256_prefix(digest: &str) -> Result<String, String> {
    let hex = digest
        .strip_prefix("sha256:")
        .unwrap_or(digest)
        .to_ascii_lowercase();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("invalid sha256 digest: {digest}"));
    }
    Ok(hex)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TarSpecInspection {
    pub repo_tags_matched: bool,
    pub has_media_manifest: bool,
    pub cache_ready: bool,
}

pub(super) fn inspect_tar_for_spec(
    tar_path: &Path,
    spec: &ImageSpec,
) -> Result<Option<TarSpecInspection>, String> {
    if !tar_path.is_file() {
        return Ok(None);
    }
    let file = File::open(tar_path)
        .map_err(|e| format!("failed to open existing tar {}: {e}", tar_path.display()))?;
    let mut archive = tar::Archive::new(file);
    let mut manifest_bytes = None;
    let mut media_bytes = None;
    let mut member_paths = HashSet::new();
    for entry_res in archive
        .entries()
        .map_err(|e| format!("failed to read tar entries: {e}"))?
    {
        let mut entry = entry_res.map_err(|e| format!("failed to read tar entry: {e}"))?;
        let path = {
            let entry_path = entry
                .path()
                .map_err(|e| format!("failed to get entry path: {e}"))?;
            validate_tar_entry_path(&entry_path)?
        };
        if path == "manifest.json" {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed to read manifest.json: {e}"))?;
            manifest_bytes = Some(buf);
        } else if path == MEDIA_META_NAME {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed to read {MEDIA_META_NAME}: {e}"))?;
            media_bytes = Some(buf);
        } else {
            member_paths.insert(path);
        }
    }
    let Some(raw_manifest) = manifest_bytes else {
        return Ok(None);
    };
    let Ok(entries) = serde_json::from_slice::<Vec<ManifestEntry>>(&raw_manifest) else {
        return Ok(None);
    };

    let mut valid_entries: Vec<Vec<String>> = Vec::new();
    for entry in &entries {
        let clean_config = validate_tar_entry_path(Path::new(&entry.config))?;
        if !member_paths.contains(&clean_config) {
            continue;
        }
        let mut layers_ok = true;
        for layer in &entry.layers {
            let clean_layer = validate_tar_entry_path(Path::new(layer))?;
            if !member_paths.contains(&clean_layer) {
                layers_ok = false;
                break;
            }
        }
        if layers_ok {
            valid_entries.push(entry.repo_tags.clone().unwrap_or_default());
        }
    }
    if valid_entries.is_empty() {
        return Ok(None);
    }

    let repo_tags_matched = valid_entries
        .iter()
        .any(|tags| tags.iter().any(|t| t == &spec.target));

    let (has_media_file, has_media_manifest) = match media_bytes {
        Some(ref raw_media) => {
            let matched = serde_json::from_slice::<MediaMeta>(raw_media)
                .is_ok_and(|meta| meta.source_ref.as_deref() == Some(spec.source.as_str()));
            (true, matched)
        }
        None => (false, false),
    };

    let cache_ready = if has_media_file {
        has_media_manifest
    } else if valid_entries.len() == 1 {
        let want_target_leaf = leaf_repo_and_tag(&spec.target);
        let want_source_leaf = leaf_repo_and_tag(&spec.source);
        valid_entries.first().is_some_and(|tags| {
            tags.iter().any(|t| {
                t == &spec.target
                    || t == &spec.source
                    || (want_target_leaf.is_some() && leaf_repo_and_tag(t) == want_target_leaf)
                    || (want_source_leaf.is_some() && leaf_repo_and_tag(t) == want_source_leaf)
            })
        })
    } else {
        false
    };

    Ok(Some(TarSpecInspection {
        repo_tags_matched,
        has_media_manifest,
        cache_ready,
    }))
}

/// Validates that an uploaded `.tar` archive contains a parseable `manifest.json` with
/// at least one image entry whose config and all layer blobs exist inside the tar.
///
/// # Errors
///
/// Returns a descriptive error string if the tar is unreadable, unsafe, or incomplete.
pub fn validate_uploaded_image_tar(tar_path: &Path) -> Result<(), String> {
    let file = File::open(tar_path)
        .map_err(|e| format!("failed to open uploaded tar {}: {e}", tar_path.display()))?;
    let mut archive = tar::Archive::new(file);
    let mut manifest_bytes = None;
    let mut member_paths = HashSet::new();
    for entry_res in archive
        .entries()
        .map_err(|e| format!("invalid tar archive: {e}"))?
    {
        let mut entry = entry_res.map_err(|e| format!("corrupted tar entry: {e}"))?;
        let path = {
            let entry_path = entry
                .path()
                .map_err(|e| format!("invalid tar entry path: {e}"))?;
            validate_tar_entry_path(&entry_path)?
        };
        if path == "manifest.json" {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed to read manifest.json: {e}"))?;
            manifest_bytes = Some(buf);
        } else {
            member_paths.insert(path);
        }
    }
    let raw_manifest =
        manifest_bytes.ok_or_else(|| "uploaded image tar is missing manifest.json".to_owned())?;
    let entries: Vec<ManifestEntry> = serde_json::from_slice(&raw_manifest)
        .map_err(|e| format!("uploaded image tar has invalid manifest.json: {e}"))?;
    if entries.is_empty() {
        return Err("uploaded image tar manifest.json contains zero entries".to_owned());
    }
    for entry in &entries {
        let clean_config = validate_tar_entry_path(Path::new(&entry.config))?;
        if !member_paths.contains(&clean_config) {
            return Err(format!(
                "uploaded image tar missing config blob '{clean_config}'"
            ));
        }
        for layer in &entry.layers {
            let clean_layer = validate_tar_entry_path(Path::new(layer))?;
            if !member_paths.contains(&clean_layer) {
                return Err(format!(
                    "uploaded image tar missing layer blob '{clean_layer}'"
                ));
            }
        }
    }
    Ok(())
}

#[must_use]
pub(super) fn image_tar_path(output_dir: &str, spec: &ImageSpec) -> PathBuf {
    let tag_dir = crate::db::artifact_paths::extract_image_tag_dir(&spec.source);
    Path::new(output_dir)
        .join(&spec.name)
        .join(tag_dir)
        .join(format!("{}.tar", spec.name))
}

#[must_use]
pub(super) fn legacy_flat_image_tar_path(output_dir: &str, name: &str) -> PathBuf {
    let base = Path::new(output_dir);
    let legacy_dir = if base.file_name().and_then(|n| n.to_str()) == Some("images")
        && let Some(arch_dir) = base.parent()
        && let Some(v2_dir) = arch_dir.parent()
        && v2_dir.file_name().and_then(|n| n.to_str()) == Some("v2")
        && let Some(downloads_root) = v2_dir.parent()
    {
        downloads_root.join("images")
    } else {
        base.to_path_buf()
    };
    legacy_dir.join(format!("{name}.tar"))
}
