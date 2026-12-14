//! Pure Daemon root-level CLI argument parser (`v1.0` — zero operational subcommands).

use crate::daemon::ServeOptions;
use crate::error::RtkkError;
use clap::Parser;
use std::path::PathBuf;

/// Root-level startup flags for the pure `rtkk` HTTP/SSE Daemon and embedded Park UI.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "rtkk",
    version,
    about = "RTKK embedded SQLite multi-cluster deployment, rolling hardening, and monitoring Daemon"
)]
pub struct DaemonArgs {
    /// Socket address to bind (`RTKK_BIND_ADDR`, default `127.0.0.1:19912`).
    #[arg(long, value_name = "ADDR")]
    pub listen: Option<String>,

    /// Unified `<data_dir>` storing `rtkk.db`, `downloads/`, `known_hosts`, and default credentials (`RTKK_DATA_DIR`, default `./data`).
    #[arg(long, value_name = "PATH")]
    pub data_dir: Option<PathBuf>,

    /// Path to the `0600` admin token file (`RTKK_TOKEN_FILE`, default `<data-dir>/admin.token`).
    #[arg(long, value_name = "PATH")]
    pub token_file: Option<PathBuf>,

    /// Path to the 32-byte `0600` `AES-256-GCM` master key file (`RTKK_MASTER_KEY_FILE`, default `<data-dir>/master.key`).
    #[arg(long, value_name = "PATH")]
    pub master_key_file: Option<PathBuf>,

    /// Probe a running daemon's `/api/v1/health` endpoint and exit `0` if healthy or non-zero otherwise.
    #[arg(long, value_name = "URL", num_args = 0..=1, default_missing_value = "")]
    pub healthcheck: Option<String>,

    /// Optional structured log file path (`RTKK_LOG_FILE`).
    #[arg(short = 'l', long = "log-file", value_name = "PATH")]
    pub log_file: Option<String>,
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

impl DaemonArgs {
    /// Resolves the effective listen address from `--listen`, `RTKK_BIND_ADDR`, or `127.0.0.1:19912`.
    #[must_use]
    pub fn resolved_listen(&self) -> String {
        self.listen
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| non_empty_env("RTKK_BIND_ADDR"))
            .unwrap_or_else(|| "127.0.0.1:19912".to_owned())
    }

    /// Resolves the effective data directory from `--data-dir`, `RTKK_DATA_DIR`, or `./data`.
    #[must_use]
    pub fn resolved_data_dir(&self) -> PathBuf {
        self.data_dir
            .clone()
            .or_else(|| non_empty_env("RTKK_DATA_DIR").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("./data"))
    }

    /// Resolves the effective admin token file override from `--token-file` or `RTKK_TOKEN_FILE`.
    #[must_use]
    pub fn resolved_token_file(&self) -> Option<PathBuf> {
        self.token_file
            .clone()
            .or_else(|| non_empty_env("RTKK_TOKEN_FILE").map(PathBuf::from))
    }

    /// Resolves the effective master key file override from `--master-key-file` or `RTKK_MASTER_KEY_FILE`.
    #[must_use]
    pub fn resolved_master_key_file(&self) -> Option<PathBuf> {
        self.master_key_file
            .clone()
            .or_else(|| non_empty_env("RTKK_MASTER_KEY_FILE").map(PathBuf::from))
    }

    /// Resolves the optional log file path from `-l/--log-file` or `RTKK_LOG_FILE`.
    #[must_use]
    pub fn resolved_log_file(&self) -> Option<String> {
        self.log_file
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| non_empty_env("RTKK_LOG_FILE"))
    }

    /// Resolves the effective healthcheck URL when `--healthcheck` is passed.
    #[must_use]
    pub fn resolved_healthcheck_url(&self) -> Option<String> {
        let raw = self.healthcheck.as_deref()?;
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
        let listen = self.resolved_listen();
        let probe_host = if let Some(port) = listen.strip_prefix("0.0.0.0:") {
            format!("127.0.0.1:{port}")
        } else if let Some(port) = listen.strip_prefix("[::]:") {
            format!("127.0.0.1:{port}")
        } else {
            listen
        };
        Some(format!("http://{probe_host}/api/v1/health"))
    }

    /// Converts parsed CLI flags and environment variables into [`ServeOptions`].
    #[must_use]
    pub fn into_serve_options(&self) -> ServeOptions {
        ServeOptions {
            listen: self.resolved_listen(),
            data_dir: self.resolved_data_dir(),
            token_file: self.resolved_token_file(),
            master_key_file: self.resolved_master_key_file(),
        }
    }
}

/// Parses root-level [`DaemonArgs`] from `std::env::args` and runs either `--healthcheck` or the HTTP/SSE Daemon.
///
/// # Errors
///
/// Returns [`RtkkError`] if logging initialization, healthcheck probing, storage setup, or TCP binding fails.
pub async fn run_daemon_cli() -> Result<(), RtkkError> {
    let args = DaemonArgs::parse();
    if let Some(url) = args.resolved_healthcheck_url() {
        return crate::daemon::execute_healthcheck(&url, 5).await;
    }

    if let Some(log_path) = args.resolved_log_file() {
        crate::logging::Logger::init(Some(&log_path)).map_err(RtkkError::Daemon)?;
    } else {
        crate::logging::Logger::init_stderr();
    }

    crate::daemon::run_daemon(args.into_serve_options()).await
}
