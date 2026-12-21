use std::path::PathBuf;

use chrono::{SecondsFormat, Utc};
use devora_config::AppConfig;
use devora_database::Database;
use devora_domain::{PlatformInfo, ServiceStatus};
use devora_platform::paths::AppDirectories;

use crate::{AppCommand, AppEvent, AppState, CoreError};

/// Core application coordinator. Owned by a single worker thread; UI
/// interactions happen through `AppCommand` and `AppEvent`.
pub struct AppCore {
    config: AppConfig,
    platform: PlatformInfo,
    dirs: AppDirectories,
    db: Database,
}

impl AppCore {
    /// Initialize directories, open the SQLite registry, run migrations, and
    /// store first-run metadata.
    pub fn initialize(
        config: AppConfig,
        platform: PlatformInfo,
        dirs: AppDirectories,
    ) -> Result<Self, CoreError> {
        dirs.ensure_directories()?;
        let db = Database::open(&dirs.database_file())?;
        let core = Self {
            config,
            platform,
            dirs,
            db,
        };
        core.first_run()?;
        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            os = %core.platform.os,
            os_version = %core.platform.os_version,
            arch = %core.platform.arch,
            data_dir = %core.dirs.data.display(),
            "Devora core initialized"
        );
        Ok(core)
    }

    fn first_run(&self) -> Result<(), CoreError> {
        let settings = self.db.settings();
        if settings.get("app.first_run_at")?.is_none() {
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
            settings.set("app.first_run_at", &now)?;
            settings.set("app.version", env!("CARGO_PKG_VERSION"))?;
            settings.set("platform.os", self.platform.os.as_str())?;
            settings.set("platform.arch", self.platform.arch.as_str())?;
            tracing::info!("First run completed; local metadata initialized");
        }
        Ok(())
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn platform(&self) -> &PlatformInfo {
        &self.platform
    }

    pub fn dirs(&self) -> &AppDirectories {
        &self.dirs
    }

    pub fn database(&self) -> &Database {
        &self.db
    }

    /// Build the current state snapshot from the actual registry.
    pub fn snapshot(&self) -> Result<AppState, CoreError> {
        let services = self.db.services().list()?;
        let service_running = services
            .iter()
            .filter(|service| service.status == ServiceStatus::Running)
            .count();
        Ok(AppState {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            platform: self.platform.clone(),
            data_dir: self.dirs.data.clone(),
            logs_dir: self.dirs.logs.clone(),
            config_dir: self.dirs.config.clone(),
            runtimes_dir: self.dirs.runtimes.clone(),
            services_dir: self.dirs.services.clone(),
            service_total: services.len(),
            service_running,
            database_ready: true,
        })
    }

    /// Handle a single UI command and return the events to forward to the UI.
    pub fn handle_command(&mut self, command: AppCommand) -> Vec<AppEvent> {
        tracing::debug!(command = command.name(), "Handling command");
        match command {
            AppCommand::RefreshDashboard => self.state_events(),
            AppCommand::OpenLogsFolder => self.open_folder(self.dirs.logs.clone(), "logs"),
            AppCommand::OpenDataFolder => self.open_folder(self.dirs.data.clone(), "data"),
            AppCommand::UpdateSetting { key, value } => {
                if key.trim().is_empty() {
                    return vec![AppEvent::ErrorOccurred {
                        message: "Setting key must not be empty".to_string(),
                    }];
                }
                match self.db.settings().set(&key, &value) {
                    Ok(()) => {
                        tracing::info!(key = %key, "Setting updated");
                        self.state_events()
                    }
                    Err(error) => vec![AppEvent::ErrorOccurred {
                        message: format!("Failed to save setting '{key}': {error}"),
                    }],
                }
            }
        }
    }

    fn open_folder(&self, path: PathBuf, label: &str) -> Vec<AppEvent> {
        match devora_platform::open_in_file_manager(&path) {
            Ok(()) => Vec::new(),
            Err(error) => vec![AppEvent::ErrorOccurred {
                message: format!("Failed to open {label} folder: {error}"),
            }],
        }
    }

    fn state_events(&self) -> Vec<AppEvent> {
        match self.snapshot() {
            Ok(state) => vec![AppEvent::StateUpdated(state)],
            Err(error) => vec![AppEvent::ErrorOccurred {
                message: format!("Failed to refresh state: {error}"),
            }],
        }
    }
}
