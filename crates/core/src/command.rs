use devora_domain::{RuntimeType, ServiceType};

/// Commands sent from the UI to the core layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    RefreshDashboard,
    OpenLogsFolder,
    OpenDataFolder,
    UpdateSetting {
        key: String,
        value: String,
    },

    // Tahap 1: services
    ScanServices,
    ScanAll,
    SetActiveServiceVersion {
        id: String,
    },
    RegisterCustomBinary {
        kind: String,
        type_id: String,
        binary_path: String,
    },
    RegisterDetectedService {
        service_type: ServiceType,
        binary_path: String,
    },
    InstallManagedService {
        service_type: ServiceType,
        version: String,
    },
    CancelInstall,
    RemoveService {
        id: String,
        delete_data: bool,
    },
    UpdateServicePorts {
        id: String,
        port1: u16,
        port2: Option<u16>,
    },
    StartService {
        id: String,
    },
    StopService {
        id: String,
    },
    ForceStopService {
        id: String,
    },
    RestartService {
        id: String,
    },
    ReadServiceLogs {
        id: String,
    },
    OpenServiceLogFolder {
        id: String,
    },
    CopyServiceLogs {
        id: String,
    },
    CopyText {
        label: String,
        text: String,
    },
    OpenWebUi {
        id: String,
    },

    // Tahap 1: ports
    CheckPort {
        port: u16,
    },
    RefreshPorts,

    // Tahap 2: services
    ReloadService {
        id: String,
    },

    // Tahap 2: runtimes
    ScanRuntimes,
    RegisterDetectedRuntime {
        runtime_type: RuntimeType,
        executable_path: String,
    },
    InstallManagedRuntime {
        runtime_type: RuntimeType,
        version: String,
    },
    SetDefaultRuntime {
        id: String,
    },
    RemoveRuntime {
        id: String,
        confirmed: bool,
    },
    RefreshRuntimes,

    // Tahap 3: projects
    RegisterProject {
        name: Option<String>,
        path: String,
    },
    RenameProject {
        id: String,
        name: String,
    },
    RemoveProject {
        id: String,
    },
    PinProjectRuntime {
        project_id: String,
        runtime_type: RuntimeType,
        runtime_installation_id: String,
    },
    UnpinProjectRuntime {
        project_id: String,
        runtime_type: RuntimeType,
    },
    LinkProjectService {
        project_id: String,
        service_instance_id: String,
    },
    UnlinkProjectService {
        project_id: String,
        service_instance_id: String,
    },
    OpenProjectFolder {
        id: String,
    },
    OpenProjectEditor {
        id: String,
    },
    OpenProjectTerminal {
        id: String,
    },
    RunProjectCommand {
        id: String,
        command: String,
    },
    WriteProjectConfig {
        id: String,
    },

    // P1: config export/import, local domains, autostart
    ExportConfig {
        path: String,
    },
    ImportConfig {
        path: String,
    },
    ResetSettings {
        confirmed: bool,
    },
    SetProjectLocalDomain {
        id: String,
        domain: String,
    },
    ApplyHostsFile,
    GenerateLocalCertificates,
    OpenCertificatesFolder,
    SetServiceAutoStart {
        id: String,
        enabled: bool,
    },
    SetOsAutostart {
        enabled: bool,
    },
}

impl AppCommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::RefreshDashboard => "refresh_dashboard",
            Self::OpenLogsFolder => "open_logs_folder",
            Self::OpenDataFolder => "open_data_folder",
            Self::UpdateSetting { .. } => "update_setting",
            Self::ScanServices => "scan_services",
            Self::ScanAll => "scan_all",
            Self::SetActiveServiceVersion { .. } => "set_active_service_version",
            Self::RegisterCustomBinary { .. } => "register_custom_binary",
            Self::RegisterDetectedService { .. } => "register_detected_service",
            Self::InstallManagedService { .. } => "install_managed_service",
            Self::CancelInstall => "cancel_install",
            Self::RemoveService { .. } => "remove_service",
            Self::UpdateServicePorts { .. } => "update_service_ports",
            Self::StartService { .. } => "start_service",
            Self::StopService { .. } => "stop_service",
            Self::ForceStopService { .. } => "force_stop_service",
            Self::RestartService { .. } => "restart_service",
            Self::ReadServiceLogs { .. } => "read_service_logs",
            Self::OpenServiceLogFolder { .. } => "open_service_log_folder",
            Self::CopyServiceLogs { .. } => "copy_service_logs",
            Self::CopyText { .. } => "copy_text",
            Self::OpenWebUi { .. } => "open_web_ui",
            Self::CheckPort { .. } => "check_port",
            Self::RefreshPorts => "refresh_ports",
            Self::ReloadService { .. } => "reload_service",
            Self::ScanRuntimes => "scan_runtimes",
            Self::RegisterDetectedRuntime { .. } => "register_detected_runtime",
            Self::InstallManagedRuntime { .. } => "install_managed_runtime",
            Self::SetDefaultRuntime { .. } => "set_default_runtime",
            Self::RemoveRuntime { .. } => "remove_runtime",
            Self::RefreshRuntimes => "refresh_runtimes",
            Self::RegisterProject { .. } => "register_project",
            Self::RenameProject { .. } => "rename_project",
            Self::RemoveProject { .. } => "remove_project",
            Self::PinProjectRuntime { .. } => "pin_project_runtime",
            Self::UnpinProjectRuntime { .. } => "unpin_project_runtime",
            Self::LinkProjectService { .. } => "link_project_service",
            Self::UnlinkProjectService { .. } => "unlink_project_service",
            Self::OpenProjectFolder { .. } => "open_project_folder",
            Self::OpenProjectEditor { .. } => "open_project_editor",
            Self::OpenProjectTerminal { .. } => "open_project_terminal",
            Self::RunProjectCommand { .. } => "run_project_command",
            Self::WriteProjectConfig { .. } => "write_project_config",
            Self::ExportConfig { .. } => "export_config",
            Self::ImportConfig { .. } => "import_config",
            Self::ResetSettings { .. } => "reset_settings",
            Self::SetProjectLocalDomain { .. } => "set_project_local_domain",
            Self::ApplyHostsFile => "apply_hosts_file",
            Self::GenerateLocalCertificates => "generate_local_certificates",
            Self::OpenCertificatesFolder => "open_certificates_folder",
            Self::SetServiceAutoStart { .. } => "set_service_auto_start",
            Self::SetOsAutostart { .. } => "set_os_autostart",
        }
    }
}
