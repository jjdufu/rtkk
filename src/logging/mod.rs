//! Structured file/stderr logging and task-scoped [`EventSink`] routing.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tracing_appender::non_blocking;
use tracing_subscriber::{Registry, prelude::*};

/// Structured execution event definitions and pluggable sinks.
pub mod events;

pub use events::{CompositeSink, EventSink, ExecutionEvent, MemoryCaptureSink, NoopSink};

tokio::task_local! {
    static SCOPED_EVENT_SINK: Arc<dyn EventSink>;
}

static ACTIVE_WRITER: Mutex<Option<non_blocking::NonBlocking>> = Mutex::new(None);
static WORKER_GUARD: Mutex<Option<non_blocking::WorkerGuard>> = Mutex::new(None);

/// Executes `fut` with `sink` bound as the task-local [`EventSink`].
///
/// While a task-local sink is active, `log_println!`, task lifecycle notifications, and
/// registry transfer updates route exclusively to `sink` without polluting global terminal output.
pub async fn with_event_sink<F>(sink: Arc<dyn EventSink>, fut: F) -> F::Output
where
    F: Future,
{
    SCOPED_EVENT_SINK.scope(sink, fut).await
}

/// Executes `fut` under `sink` when `Some`, or directly when `None` (preserving any outer sink).
pub async fn with_optional_event_sink<F>(sink: Option<Arc<dyn EventSink>>, fut: F) -> F::Output
where
    F: Future,
{
    if let Some(s) = sink {
        SCOPED_EVENT_SINK.scope(s, fut).await
    } else if let Some(inherited) = current_event_sink() {
        SCOPED_EVENT_SINK.scope(inherited, fut).await
    } else {
        fut.await
    }
}

/// Returns a clone of the currently bound task-local [`EventSink`], if any.
#[must_use]
pub fn current_event_sink() -> Option<Arc<dyn EventSink>> {
    SCOPED_EVENT_SINK.try_with(Arc::clone).ok()
}

/// Emits `event` to the active task-local [`EventSink`] if bound, returning `true` if delivered.
#[must_use]
pub fn emit_event(event: ExecutionEvent) -> bool {
    if let Some(sink) = current_event_sink() {
        sink.emit(event);
        true
    } else {
        false
    }
}

struct DynamicLogWriter;

impl std::io::Write for DynamicLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let writer = ACTIVE_WRITER.lock().ok().and_then(|g| g.clone());
        if let Some(mut nb) = writer {
            nb.write(buf)
        } else {
            Ok(buf.len())
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let writer = ACTIVE_WRITER.lock().ok().and_then(|g| g.clone());
        if let Some(mut nb) = writer {
            nb.flush()
        } else {
            Ok(())
        }
    }
}

/// Central logger coordinating file/stderr tracing output and task-local [`EventSink`] dispatch.
pub struct Logger;

impl Logger {
    /// Initializes non-blocking file logging to `file_path` (defaulting to `"deploy.log"`).
    ///
    /// Safe to call multiple times: subsequent calls rotate the active log file writer
    /// without failing if the global `tracing` subscriber is already installed.
    ///
    /// # Errors
    ///
    /// Returns an error if the parent directory cannot be created or the log file cannot
    /// be opened for appending.
    pub fn init(file_path: Option<&str>) -> Result<(), String> {
        let path_str = file_path.unwrap_or("deploy.log");
        let path = Path::new(path_str);
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create log directory {}: {e}", parent.display()))?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("failed to open log file {}: {e}", path.display()))?;

        let (non_blocking_writer, guard) = non_blocking(file);
        if let Ok(mut active) = ACTIVE_WRITER.lock() {
            *active = Some(non_blocking_writer);
        }
        if let Ok(mut slot) = WORKER_GUARD.lock() {
            *slot = Some(guard);
        }

        let file_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(|| DynamicLogWriter)
            .with_filter(tracing_subscriber::filter::LevelFilter::INFO);
        let subscriber = Registry::default().with(file_layer);
        let _ = tracing::subscriber::set_global_default(subscriber);
        Ok(())
    }

    /// Initializes structured stderr tracing when no explicit `--log-file` is configured.
    pub fn init_stderr() {
        let stderr_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(std::io::stderr)
            .with_filter(tracing_subscriber::filter::LevelFilter::INFO);
        let subscriber = Registry::default().with(stderr_layer);
        let _ = tracing::subscriber::set_global_default(subscriber);
    }

    /// Routes `msg` to the active task-local [`EventSink`] when bound; otherwise logs via `tracing`.
    pub fn log(msg: &str) {
        let cleaned = crate::utils::clean_ansi_escapes(msg);
        let trimmed = cleaned.trim();
        if let Some(sink) = current_event_sink() {
            if !trimmed.is_empty() {
                sink.emit(ExecutionEvent::LogLine {
                    level: "info".to_string(),
                    message: trimmed.to_string(),
                });
            }
            return;
        }
        let trimmed_end = cleaned.trim_end();
        if !trimmed_end.is_empty() {
            tracing::info!("{trimmed_end}");
        }
    }
}

/// Flushes all buffered log records to disk.
pub fn shutdown_logging() {
    if let Ok(mut active) = ACTIVE_WRITER.lock() {
        drop(active.take());
    }
    if let Ok(mut guard) = WORKER_GUARD.lock() {
        drop(guard.take());
    }
}

/// Records the start of a task on `host` in the active [`EventSink`] or tracing log.
pub fn start_task(host: &str, task_name: &str) {
    if !emit_event(ExecutionEvent::TaskStarted {
        play_name: String::new(),
        task_name: task_name.to_string(),
        host: host.to_string(),
    }) {
        tracing::info!(host, task = task_name, "task started");
    }
}

/// Updates explicit percentage completion and status `text` for a running task on `host`.
pub fn update_task(host: &str, task_name: &str, percent: u32, text: &str) {
    let clamped = percent.min(100);
    let _ = emit_event(ExecutionEvent::TaskProgress {
        task_name: task_name.to_string(),
        host: host.to_string(),
        percent: clamped,
        detail: text.to_string(),
    });
}

/// Marks a running task on `host` as completed successfully.
pub fn finish_task_success(host: &str, task_name: &str) {
    if !emit_event(ExecutionEvent::TaskFinished {
        task_name: task_name.to_string(),
        host: host.to_string(),
        changed: false,
        failed: false,
        skipped: false,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 0,
    }) {
        tracing::info!(host, task = task_name, "task succeeded");
    }
}

/// Marks a running task on `host` as failed with error summary `err`.
pub fn finish_task_failed(host: &str, task_name: &str, err: &str) {
    if !emit_event(ExecutionEvent::TaskFinished {
        task_name: task_name.to_string(),
        host: host.to_string(),
        changed: false,
        failed: true,
        skipped: false,
        stdout: String::new(),
        stderr: err.to_string(),
        duration_ms: 0,
    }) {
        tracing::warn!(host, task = task_name, error = err, "task failed");
    }
}

/// Formats and logs a line (with trailing newline) through [`Logger::log`].
#[macro_export]
macro_rules! log_println {
    () => {
        $crate::logging::Logger::log("\n");
    };
    ($($arg:tt)*) => {
        $crate::logging::Logger::log(&format!("{}\n", format_args!($($arg)*)));
    };
}

/// Formats and logs text (without adding a newline) through [`Logger::log`].
#[macro_export]
macro_rules! log_print {
    ($($arg:tt)*) => {
        $crate::logging::Logger::log(&format!("{}", format_args!($($arg)*)));
    };
}
