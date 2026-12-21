/// Commands sent from the UI to the core layer.
///
/// Tahap 1 will add service commands such as `ScanServices`, `InstallService`,
/// `StartService`, `StopService`, `RestartService`, `InspectPorts`, and
/// `ReadServiceLogs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    RefreshDashboard,
    OpenLogsFolder,
    OpenDataFolder,
    UpdateSetting { key: String, value: String },
}

impl AppCommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::RefreshDashboard => "refresh_dashboard",
            Self::OpenLogsFolder => "open_logs_folder",
            Self::OpenDataFolder => "open_data_folder",
            Self::UpdateSetting { .. } => "update_setting",
        }
    }
}
