use std::path::PathBuf;

use devora_domain::{
    InstallSource, PlatformInfo, RuntimeType, ServicePort, ServiceStatus, ServiceType,
    ValidationStatus,
};

/// Per-service row rendered on the Services page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceView {
    pub id: String,
    pub service_type: ServiceType,
    pub name: String,
    pub source: InstallSource,
    pub version: String,
    pub binary_path: String,
    pub config_path: String,
    pub data_dir: String,
    pub status: ServiceStatus,
    pub log_dir: String,
    pub ports: Vec<ServicePort>,
    pub conflicts: Vec<String>,
    pub web_ui_url: String,
    pub connection_uri: String,
    pub pid: Option<u32>,
    pub can_reload: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedServiceView {
    pub service_type: ServiceType,
    pub name: String,
    pub version: String,
    pub binary_path: String,
    pub source_hint: String,
    pub registered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedOptionView {
    pub service_type: ServiceType,
    pub name: String,
    pub version: String,
    pub size_bytes: Option<u64>,
    pub available: bool,
    pub note: String,
}

/// Configured port row rendered on the Ports page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortRowView {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub service_name: String,
    pub status: String,
    pub owner: String,
    pub message: String,
    pub in_use: bool,
}

/// Registered runtime row rendered on the Runtimes page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeView {
    pub id: String,
    pub runtime_type: RuntimeType,
    pub name: String,
    pub version: String,
    pub source: InstallSource,
    pub executable_path: String,
    pub install_dir: String,
    pub os: String,
    pub arch: String,
    pub is_default: bool,
    pub validation_status: ValidationStatus,
    pub last_validated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedRuntimeView {
    pub runtime_type: RuntimeType,
    pub name: String,
    pub version: String,
    pub executable_path: String,
    pub install_dir: String,
    pub source_hint: String,
    pub available_binaries: String,
    pub registered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeManagedOptionView {
    pub runtime_type: RuntimeType,
    pub name: String,
    pub version: String,
    pub size_bytes: Option<u64>,
    pub available: bool,
    pub note: String,
}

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
    pub services: Vec<ServiceView>,
    pub detected_services: Vec<DetectedServiceView>,
    pub managed_options: Vec<ManagedOptionView>,
    pub port_rows: Vec<PortRowView>,
    pub runtimes: Vec<RuntimeView>,
    pub detected_runtimes: Vec<DetectedRuntimeView>,
    pub runtime_managed_options: Vec<RuntimeManagedOptionView>,
}

/// Events emitted by the core back to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    StateUpdated(Box<AppState>),
    OperationProgress {
        operation: String,
        current: u64,
        total: Option<u64>,
    },
    ErrorOccurred {
        message: String,
    },
    NoticeOccurred {
        message: String,
    },
    LogsUpdated {
        service_id: String,
        service_name: String,
        stdout: String,
        stderr: String,
        log_dir: String,
    },
    PortChecked {
        port: u16,
        available: bool,
        owner: String,
        message: String,
    },
}
