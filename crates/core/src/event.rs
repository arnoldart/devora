use std::path::PathBuf;

use devora_domain::PlatformInfo;

/// Immutable snapshot of the state the UI needs to render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub app_version: String,
    pub platform: PlatformInfo,
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub config_dir: PathBuf,
    pub runtimes_dir: PathBuf,
    pub services_dir: PathBuf,
    pub service_total: usize,
    pub service_running: usize,
    pub database_ready: bool,
}

/// Events emitted by the core back to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    StateUpdated(AppState),
    OperationProgress {
        operation: String,
        current: u64,
        total: Option<u64>,
    },
    ErrorOccurred {
        message: String,
    },
}
