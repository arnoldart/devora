use devora_domain::ServiceType;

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
    OpenWebUi {
        id: String,
    },

    // Tahap 1: ports
    CheckPort {
        port: u16,
    },
    RefreshPorts,
}

impl AppCommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::RefreshDashboard => "refresh_dashboard",
            Self::OpenLogsFolder => "open_logs_folder",
            Self::OpenDataFolder => "open_data_folder",
            Self::UpdateSetting { .. } => "update_setting",
            Self::ScanServices => "scan_services",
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
            Self::OpenWebUi { .. } => "open_web_ui",
            Self::CheckPort { .. } => "check_port",
            Self::RefreshPorts => "refresh_ports",
        }
    }
}
