//! Workspace directory layout and permission hardening for diskless runtime state.

use crate::error::RtkkError;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

/// Canonical directory model for a `rtkk` Daemon working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// Creates a [`Workspace`] rooted at `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Resolves a [`Workspace`] from `RTKK_WORK_DIR` if set and non-empty, otherwise `.`.
    #[must_use]
    pub fn from_env_or_current() -> Self {
        match std::env::var("RTKK_WORK_DIR") {
            Ok(val) if !val.trim().is_empty() => Self::new(PathBuf::from(val.trim())),
            _ => Self::new(PathBuf::from(".")),
        }
    }

    /// Returns the workspace root directory path.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns `<work_dir>/downloads`.
    #[must_use]
    pub fn downloads_dir(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// Returns `<work_dir>/downloads/v2`.
    #[must_use]
    pub fn downloads_v2_dir(&self) -> PathBuf {
        self.downloads_dir().join("v2")
    }

    /// Returns `<work_dir>/pki` (`0700`).
    #[must_use]
    pub fn pki_dir(&self) -> PathBuf {
        self.root.join("pki")
    }

    /// Returns `<work_dir>/logs`.
    #[must_use]
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Returns `<work_dir>/logs/jobs`.
    #[must_use]
    pub fn logs_jobs_dir(&self) -> PathBuf {
        self.logs_dir().join("jobs")
    }

    /// Returns `<work_dir>/rtkk_bak` (`0700`).
    #[must_use]
    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("rtkk_bak")
    }

    /// Returns `<work_dir>/.rtkk-daemon` (`0700`).
    #[must_use]
    pub fn daemon_state_dir(&self) -> PathBuf {
        self.root.join(".rtkk-daemon")
    }

    /// Returns `<work_dir>/.rtkk-daemon/admin.token` (`0600`).
    #[must_use]
    pub fn default_token_file(&self) -> PathBuf {
        self.daemon_state_dir().join("admin.token")
    }

    /// Ensures all standard runtime subdirectories exist with hardened permissions.
    ///
    /// Orchestration assets are compiled directly into the binary and reconciled into `SQLite`,
    /// so no `configs/` tree is extracted onto disk.
    ///
    /// Returns `Ok(true)` if `.rtkk-daemon` was newly created during this call,
    /// or `Ok(false)` if the workspace was already initialized.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Workspace`] if directory creation or permission enforcement fails.
    pub fn ensure_initialized(&self) -> Result<bool, RtkkError> {
        let first_init = !self.daemon_state_dir().exists();
        let public_dirs = [
            self.root.clone(),
            self.downloads_v2_dir(),
            self.logs_jobs_dir(),
        ];
        for dir in &public_dirs {
            std::fs::create_dir_all(dir).map_err(|e| {
                RtkkError::Workspace(format!("failed to create directory {}: {e}", dir.display()))
            })?;
        }

        let restricted_dirs = [self.pki_dir(), self.backups_dir(), self.daemon_state_dir()];
        for dir in &restricted_dirs {
            std::fs::create_dir_all(dir).map_err(|e| {
                RtkkError::Workspace(format!(
                    "failed to create restricted directory {}: {e}",
                    dir.display()
                ))
            })?;
            set_dir_mode_0700(dir)?;
        }

        Ok(first_init)
    }
}

#[cfg(unix)]
fn set_dir_mode_0700(path: &Path) -> Result<(), RtkkError> {
    let perms = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(path, perms).map_err(|e| {
        RtkkError::Workspace(format!(
            "failed to set 0700 mode on {}: {e}",
            path.display()
        ))
    })
}

#[cfg(not(unix))]
fn set_dir_mode_0700(_path: &Path) -> Result<(), RtkkError> {
    Ok(())
}
