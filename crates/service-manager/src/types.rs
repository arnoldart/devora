use std::path::PathBuf;

use devora_domain::{ServicePort, ServiceType};
use devora_process_manager::{ProcessSpec, StopStrategy};

use crate::ServiceError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedService {
    pub service_type: ServiceType,
    pub name: String,
    pub version: String,
    pub binary_path: PathBuf,
    pub source_hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceVersion {
    pub version: String,
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthStatus {
    Healthy,
    Unhealthy(String),
    Unknown,
}

impl HealthStatus {
    pub fn is_healthy(&self) -> bool {
        matches!(self, Self::Healthy)
    }
}

/// Command used to gracefully reload a running service (e.g. `nginx -s reload`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Contract implemented by every service adapter (Mailpit, PostgreSQL, and in
/// later phases Nginx/MySQL/MariaDB).
pub trait ServiceAdapter: Send + Sync {
    fn service_type(&self) -> ServiceType;
    fn display_name(&self) -> &'static str;
    fn default_ports(&self) -> Vec<ServicePort>;

    /// Read-only scan for existing installations on this machine.
    fn detect_external(&self, platform: &devora_domain::PlatformInfo) -> Vec<DetectedService>;

    /// Run `<binary> --version` / `<binary> version` and parse the version.
    fn validate_binary(&self, binary: &std::path::Path) -> Result<ServiceVersion, ServiceError>;

    /// Create data/config directories and perform one-time initialization
    /// (e.g. `initdb` for PostgreSQL).
    fn prepare_instance(
        &self,
        instance: &mut devora_domain::ServiceInstance,
        dirs: &devora_platform::AppDirectories,
    ) -> Result<(), ServiceError>;

    /// Build the direct command (no shell) used to start the service.
    fn build_start_command(
        &self,
        instance: &devora_domain::ServiceInstance,
    ) -> Result<ProcessSpec, ServiceError>;

    /// Strategy used to stop the service cleanly.
    fn stop_strategy(&self, instance: &devora_domain::ServiceInstance) -> StopStrategy;

    /// Optional command to gracefully reload the running service.
    fn reload_command(&self, _instance: &devora_domain::ServiceInstance) -> Option<ReloadCommand> {
        None
    }

    /// Optional readiness probe (port/process check).
    fn health_check(&self, instance: &devora_domain::ServiceInstance) -> HealthStatus;

    /// Copy-ready connection URI shown in the UI, when applicable.
    fn connection_uri(&self, instance: &devora_domain::ServiceInstance) -> Option<String>;

    /// Browser URL for services with a web UI.
    fn web_ui_url(&self, _instance: &devora_domain::ServiceInstance) -> Option<String> {
        None
    }
}
