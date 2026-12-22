//! Application core: commands, events, and the coordinator that ties the
//! platform, config, database, and managers together.

mod app;
mod command;
mod error;
mod event;
pub mod export;

pub use app::AppCore;
pub use command::AppCommand;
pub use error::CoreError;
pub use event::{
    AppEvent, AppState, DetectedRuntimeView, DetectedServiceView, ManagedOptionView, PortRowView,
    ProjectRuntimeView, ProjectServiceView, ProjectView, RuntimeManagedOptionView, RuntimeView,
    ServiceView,
};
pub use export::{
    export_config_json, format_hosts_preview, import_settings_json, ExportedConfig, ExportedProject,
};
