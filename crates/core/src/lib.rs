//! Application core: commands, events, and the coordinator that ties the
//! platform, config, database, and managers together.

mod app;
mod command;
mod error;
mod event;
pub mod export;
mod local_domain;

pub use app::{AppCore, CLOSE_TO_TRAY_SETTING_KEY, DARK_APPEARANCE_SETTING_KEY};
pub use command::AppCommand;
pub use error::CoreError;
pub use event::{
    AppEvent, AppState, DetectedRuntimeView, DetectedServiceView, ManagedOptionView, PortRowView,
    ProjectRuntimeView, ProjectServiceView, ProjectView, RuntimeManagedOptionView, RuntimeView,
    ServiceView, UnifiedAvailableVersionView, UnifiedCatalogItemView, UnifiedDetectedItemView,
    UnifiedServiceGroupView, UnifiedVersionView,
};
pub use export::{
    export_config_json, format_hosts_preview, import_settings_json, ExportedConfig, ExportedProject,
};
pub use local_domain::{
    apply_hosts_domains, certificate_info, ensure_certificates, hosts_block, merge_hosts_content,
    trust_command, validate_local_domain, CertificateInfo,
};
