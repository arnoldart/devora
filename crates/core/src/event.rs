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
    pub auto_start: bool,
    pub is_active: bool,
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
    pub service_id: String,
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
    pub available_update: String,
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

/// Runtime pinned to a project, resolved against `runtime_installations`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRuntimeView {
    pub runtime_type: RuntimeType,
    pub runtime_installation_id: String,
    pub label: String,
    pub version: String,
}

/// Service linked to a project, resolved against `service_instances`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectServiceView {
    pub service_instance_id: String,
    pub name: String,
    pub service_type: ServiceType,
    pub status: ServiceStatus,
}

/// Registered project row rendered on Projects and Dashboard views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub last_opened_at: String,
    pub has_devora_config: bool,
    pub local_domain: String,
    pub pinned_runtimes: Vec<ProjectRuntimeView>,
    pub linked_services: Vec<ProjectServiceView>,
}

/// Installed version row inside a unified service group drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedVersionView {
    pub id: String,
    pub kind: String,
    pub type_id: String,
    pub name: String,
    pub version: String,
    pub source: InstallSource,
    pub is_active: bool,
    pub status: String,
    pub binary_path: String,
    pub data_dir: String,
    pub install_dir: String,
    pub ports_summary: String,
    pub pid: Option<u32>,
    pub can_start: bool,
    pub can_stop: bool,
    pub can_restart: bool,
    pub can_reload: bool,
    pub can_force_stop: bool,
    pub can_edit_ports: bool,
    pub can_open_web_ui: bool,
    pub can_remove: bool,
    pub port1_label: String,
    pub port1_port: u16,
    pub port2_label: String,
    pub port2_port: u16,
    pub has_port2: bool,
    pub validation_status: String,
    pub validation_label: String,
}

/// Online-installable version row inside a unified service group drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedAvailableVersionView {
    pub kind: String,
    pub type_id: String,
    pub version: String,
    pub size_label: String,
    pub is_latest: bool,
}

/// Canonical service group row (merges daemons and runtimes under one name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedServiceGroupView {
    pub group_key: String,
    pub kind: String,
    pub type_id: String,
    pub display_name: String,
    pub category: String,
    pub meta_subtitle: String,
    pub active_id: String,
    pub active_version: String,
    pub installed_count: usize,
    pub source_summary: String,
    pub status_label: String,
    pub status_tone: String,
    pub conflict_summary: String,
    pub connection_uri: String,
    pub web_ui_url: String,
    pub auto_start: bool,
    pub can_start: bool,
    pub can_stop: bool,
    pub can_edit_ports: bool,
    pub port1_label: String,
    pub port1_port: u16,
    pub port2_label: String,
    pub port2_port: u16,
    pub has_port2: bool,
    pub versions: Vec<UnifiedVersionView>,
    pub available_versions: Vec<UnifiedAvailableVersionView>,
}

/// Grouped catalog entry for the unified "Download from Internet" tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedCatalogItemView {
    pub kind: String,
    pub type_id: String,
    pub display_name: String,
    pub category: String,
    pub filter_group: String,
    pub versions: Vec<String>,
    pub version_sizes: Vec<String>,
    pub available: bool,
    pub note: String,
}

/// Unified detected local installation for the "Load Existing (Local)" tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedDetectedItemView {
    pub kind: String,
    pub type_id: String,
    pub display_name: String,
    pub version: String,
    pub source_hint: String,
    pub binary_path: String,
    pub registered: bool,
    pub action_label: String,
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
    pub external_editor: String,
    pub close_to_tray: bool,
    pub dark_appearance: bool,
    pub hosts_file: String,
    pub hosts_preview: String,
    pub certificates_dir: String,
    pub ca_cert_path: String,
    pub server_cert_path: String,
    pub ca_ready: bool,
    pub trust_command: String,
    pub os_autostart: bool,
    pub os_autostart_location: String,
    pub services: Vec<ServiceView>,
    pub detected_services: Vec<DetectedServiceView>,
    pub managed_options: Vec<ManagedOptionView>,
    pub port_rows: Vec<PortRowView>,
    pub runtimes: Vec<RuntimeView>,
    pub detected_runtimes: Vec<DetectedRuntimeView>,
    pub runtime_managed_options: Vec<RuntimeManagedOptionView>,
    pub unified_services: Vec<UnifiedServiceGroupView>,
    pub unified_catalog: Vec<UnifiedCatalogItemView>,
    pub unified_detected: Vec<UnifiedDetectedItemView>,
    pub projects: Vec<ProjectView>,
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
    ProjectRegistrationFinished {
        error: Option<String>,
    },
    ProjectCommandOutput {
        project_id: String,
        command: String,
        exit_code: Option<i32>,
        success: bool,
        stdout: String,
        stderr: String,
    },
}
