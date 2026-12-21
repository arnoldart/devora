//! Pure domain model for Devora.
//!
//! This crate must stay free of infrastructure dependencies (no Slint, rusqlite,
//! tokio, reqwest, or OS-specific APIs).

mod error;
mod platform;
mod process;
mod project;
mod runtime;
mod service;
mod setting;

pub use error::DomainError;
pub use platform::{Arch, OsKind, PlatformInfo};
pub use process::{ProcessRecord, ProcessStatus};
pub use project::{Project, ProjectRuntimePin, ProjectServiceLink};
pub use runtime::{RuntimeInstallation, RuntimeType, ValidationStatus};
pub use service::{
    InstallSource, PortProtocol, ServiceInstance, ServicePort, ServiceStatus, ServiceType,
};
pub use setting::AppSetting;
