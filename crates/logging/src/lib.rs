//! Logging setup for Devora.
//!
//! Writes timestamped structured logs to `<logs_dir>/devora.log` and mirrors
//! them to stderr in development builds. Never log secrets or sensitive payloads.

use std::path::{Path, PathBuf};

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

#[derive(Debug, thiserror::Error)]
pub enum LoggingError {
    #[error("failed to create logs directory {path}: {source}", path = path.display())]
    CreateDirectory {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to install global tracing subscriber: {0}")]
    Init(#[from] tracing_subscriber::util::TryInitError),
}

/// Keeps the non-blocking file writer alive. Hold this for the lifetime of the app.
#[derive(Debug)]
pub struct LoggingGuard {
    _worker_guard: tracing_appender::non_blocking::WorkerGuard,
}

/// Initialize logging.
///
/// The filter level is read from the `DEVORA_LOG` environment variable when set,
/// otherwise from the configured `level` (falling back to `info`).
pub fn init(logs_dir: &Path, level: &str) -> Result<LoggingGuard, LoggingError> {
    std::fs::create_dir_all(logs_dir).map_err(|source| LoggingError::CreateDirectory {
        path: logs_dir.to_path_buf(),
        source,
    })?;

    let file_appender = tracing_appender::rolling::never(logs_dir, "devora.log");
    let (non_blocking, worker_guard) =
        tracing_appender::non_blocking::NonBlockingBuilder::default()
            .buffered_lines_limit(1024)
            .finish(file_appender);

    let filter = EnvFilter::try_from_env("DEVORA_LOG")
        .or_else(|_| EnvFilter::try_new(level))
        .unwrap_or_else(|_| EnvFilter::new("info"));

    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_target(true);

    let registry = tracing_subscriber::registry().with(filter).with(file_layer);

    #[cfg(debug_assertions)]
    let registry = registry.with(
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_target(true),
    );

    registry.try_init()?;

    Ok(LoggingGuard {
        _worker_guard: worker_guard,
    })
}
