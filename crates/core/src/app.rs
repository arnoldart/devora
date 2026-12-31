use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use devora_config::AppConfig;
use devora_database::Database;
use devora_domain::{
    InstallSource, PlatformInfo, ProcessRecord, ProcessStatus, RuntimeInstallation, RuntimeType,
    ServiceInstance, ServiceStatus, ServiceType, ValidationStatus,
};
use devora_downloader::{CancelToken, DownloadProgress};
use devora_network_manager::PortInspector;
use devora_platform::paths::AppDirectories;
use devora_platform::ProcessMatch;
use devora_process_manager::{ProcessError, ProcessExit, ProcessManager, SpawnRequest};
use devora_project_manager as project_mgr;
use devora_runtime_manager::{self as runtime_mgr, RuntimeEnv, RuntimeManager};
use devora_service_manager::{manifest_for, platform_key, DetectedService, ServiceManager};
use tokio::sync::oneshot;

use crate::{local_domain, AppCommand, AppEvent, CoreError};

mod snapshot;

pub const DARK_APPEARANCE_SETTING_KEY: &str = "app.dark_appearance";
pub const CLOSE_TO_TRAY_SETTING_KEY: &str = "app.close_to_tray";

struct InstallProgress {
    bytes: u64,
    total: Option<u64>,
    label: String,
}

enum InstallResult {
    Service(ServiceInstance),
    Runtime(RuntimeInstallation),
}

struct PendingInstall {
    cancel: CancelToken,
    progress: Arc<Mutex<InstallProgress>>,
    result_rx: oneshot::Receiver<Result<InstallResult, String>>,
    last_reported_bytes: u64,
    last_reported_total: Option<u64>,
}

/// Core application coordinator. Owned by a single worker thread; UI
/// interactions happen through `AppCommand` and `AppEvent`.
pub struct AppCore {
    config: AppConfig,
    platform: PlatformInfo,
    dirs: AppDirectories,
    db: Database,
    services: ServiceManager,
    runtimes: RuntimeManager,
    ports: PortInspector,
    processes: ProcessManager,
    detected: Vec<DetectedService>,
    detected_runtimes: Vec<devora_runtime_manager::DetectedRuntime>,
    pending_install: Option<PendingInstall>,
}

impl AppCore {
    /// Initialize directories, open the SQLite registry, run migrations,
    /// reconcile active process records, and store first-run metadata.
    pub fn initialize(
        config: AppConfig,
        platform: PlatformInfo,
        dirs: AppDirectories,
    ) -> Result<Self, CoreError> {
        dirs.ensure_directories()?;
        let db = Database::open(&dirs.database_file())?;
        let services = ServiceManager::new(dirs.clone(), platform.clone());
        let runtimes = RuntimeManager::new(dirs.clone(), platform.clone());
        let mut core = Self {
            config,
            platform,
            dirs,
            db,
            services,
            runtimes,
            ports: PortInspector::new(),
            processes: ProcessManager::new(),
            detected: Vec::new(),
            detected_runtimes: Vec::new(),
            pending_install: None,
        };
        core.first_run()?;
        core.reconcile_startup()?;
        core.reconcile_runtimes()?;
        let detected = core.services.scan_external();
        core.detected = detected;
        let detected_runtimes = core.runtimes.scan_external();
        core.detected_runtimes = detected_runtimes;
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

    fn reconcile_startup(&mut self) -> Result<(), CoreError> {
        let exits = self.processes.reconcile(&self.db);
        for exit in &exits {
            tracing::info!(
                record_id = %exit.record_id,
                owner_id = %exit.owner_id,
                status = ?exit.status,
                stale = exit.stale,
                "Reconciled process record"
            );
            self.apply_process_exit(exit);
        }

        let active = self.db.processes().find_active()?;
        let active_owners: HashSet<String> = active
            .iter()
            .filter(|record| record.owner_type == "service")
            .map(|record| record.owner_id.clone())
            .collect();
        let services = self.db.services().list()?;
        for mut service in services {
            let new_status = if active_owners.contains(&service.id) {
                ServiceStatus::Running
            } else if service.status.is_active() {
                ServiceStatus::Stopped
            } else {
                service.status
            };
            if new_status != service.status {
                service.status = new_status;
                service.updated_at = now_rfc3339();
                self.db.services().upsert(&service)?;
            }
        }
        Ok(())
    }

    fn apply_process_exit(&self, exit: &ProcessExit) {
        if exit.owner_type != "service" {
            return;
        }
        let Ok(Some(mut service)) = self.db.services().find_by_id(&exit.owner_id) else {
            return;
        };
        let new_status = match exit.status {
            ProcessStatus::Failed => ServiceStatus::Failed,
            _ => ServiceStatus::Stopped,
        };
        if service.status != new_status {
            service.status = new_status;
            service.updated_at = now_rfc3339();
            let _ = self.db.services().upsert(&service);
        }
    }

    /// Re-validate registered runtimes on startup and persist the result.
    fn reconcile_runtimes(&mut self) -> Result<(), CoreError> {
        let runtimes = self.db.runtimes().list()?;
        for mut runtime in runtimes {
            let now = now_rfc3339();
            let outcome = self
                .runtimes
                .adapter(runtime.runtime_type)
                .and_then(|adapter| {
                    adapter.validate_executable(Path::new(&runtime.executable_path))
                });
            let (status, version) = match outcome {
                Ok(validated) => (ValidationStatus::Valid, Some(validated.version)),
                Err(error) => {
                    tracing::warn!(
                        runtime = %runtime.name(),
                        path = %runtime.executable_path,
                        %error,
                        "Registered runtime failed validation"
                    );
                    (ValidationStatus::Invalid, None)
                }
            };
            let mut changed = false;
            if let Some(version) = version {
                if runtime.version != version {
                    runtime.version = version;
                    changed = true;
                }
            }
            if runtime.validation_status != status || runtime.last_validated_at.is_none() {
                runtime.validation_status = status;
                changed = true;
            }
            runtime.last_validated_at = Some(now.clone());
            runtime.updated_at = now;
            if changed {
                self.db.runtimes().upsert(&runtime)?;
            }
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

    pub fn runtimes(&self) -> &RuntimeManager {
        &self.runtimes
    }

    /// Handle a single UI command and return the events to forward to the UI.
    pub async fn handle_command(&mut self, command: AppCommand) -> Vec<AppEvent> {
        tracing::debug!(command = command.name(), "Handling command");
        match command {
            AppCommand::RefreshDashboard => self.state_events(),
            AppCommand::OpenLogsFolder => self.open_folder(self.dirs.logs.clone(), "logs"),
            AppCommand::OpenDataFolder => self.open_folder(self.dirs.data.clone(), "data"),
            AppCommand::UpdateSetting { key, value } => {
                if key.trim().is_empty() {
                    return error_event("Setting key must not be empty");
                }
                match self.db.settings().set(&key, &value) {
                    Ok(()) => {
                        tracing::info!(key = %key, "Setting updated");
                        self.state_events()
                    }
                    Err(error) => error_event(format!("Failed to save setting '{key}': {error}")),
                }
            }
            AppCommand::ScanServices => {
                let detected = self.services.scan_external();
                self.detected = detected;
                self.state_events()
            }
            AppCommand::ScanAll => {
                self.detected = self.services.scan_external();
                self.detected_runtimes = self.runtimes.scan_external();
                self.state_events()
            }
            AppCommand::SetActiveServiceVersion { id } => {
                self.set_active_service_version_impl(&id).await
            }
            AppCommand::RegisterCustomBinary {
                kind,
                type_id,
                binary_path,
            } => self.register_custom_binary_impl(&kind, &type_id, &binary_path),
            AppCommand::RegisterDetectedService {
                service_type,
                binary_path,
            } => self.register_detected_impl(service_type, &binary_path),
            AppCommand::InstallManagedService {
                service_type,
                version,
            } => self.install_managed_impl(service_type, version),
            AppCommand::CancelInstall => {
                if let Some(pending) = &self.pending_install {
                    pending.cancel.cancel();
                    vec![AppEvent::NoticeOccurred {
                        message: "Cancelling download…".to_string(),
                    }]
                } else {
                    vec![AppEvent::NoticeOccurred {
                        message: "No download is in progress".to_string(),
                    }]
                }
            }
            AppCommand::RemoveService { id, delete_data } => {
                self.remove_service_impl(&id, delete_data)
            }
            AppCommand::UpdateServicePorts { id, port1, port2 } => {
                self.update_ports_impl(&id, port1, port2)
            }
            AppCommand::StartService { id } => self.start_service_impl(&id).await,
            AppCommand::StopService { id } => self.stop_service_impl(&id).await.0,
            AppCommand::ForceStopService { id } => self.force_stop_service_impl(&id).await,
            AppCommand::RestartService { id } => {
                let (mut events, stopped) = self.stop_service_impl(&id).await;
                if stopped {
                    events.extend(self.start_service_impl(&id).await);
                }
                events
            }
            AppCommand::ReadServiceLogs { id } => self.read_logs_impl(&id),
            AppCommand::OpenServiceLogFolder { id } => self.open_service_log_folder_impl(&id),
            AppCommand::CopyServiceLogs { id } => self.copy_logs_impl(&id),
            AppCommand::CopyText { label, text } => self.copy_text_impl(&label, &text),
            AppCommand::OpenWebUi { id } => self.open_web_ui_impl(&id),
            AppCommand::CheckPort { port } => self.check_port_impl(port),
            AppCommand::RefreshPorts => self.state_events(),
            AppCommand::ReloadService { id } => self.reload_service_impl(&id).await,
            AppCommand::ScanRuntimes => {
                let detected = self.runtimes.scan_external();
                self.detected_runtimes = detected;
                self.state_events()
            }
            AppCommand::RegisterDetectedRuntime {
                runtime_type,
                executable_path,
            } => self.register_detected_runtime_impl(runtime_type, &executable_path),
            AppCommand::InstallManagedRuntime {
                runtime_type,
                version,
            } => self.install_managed_runtime_impl(runtime_type, version),
            AppCommand::SetDefaultRuntime { id } => self.set_default_runtime_impl(&id),
            AppCommand::RemoveRuntime { id, confirmed } => self.remove_runtime_impl(&id, confirmed),
            AppCommand::RefreshRuntimes => self.state_events(),
            AppCommand::RegisterProject { name, path } => {
                self.register_project_impl(name.as_deref(), &path)
            }
            AppCommand::RenameProject { id, name } => self.rename_project_impl(&id, &name),
            AppCommand::RemoveProject { id } => self.remove_project_impl(&id),
            AppCommand::PinProjectRuntime {
                project_id,
                runtime_type,
                runtime_installation_id,
            } => self.pin_project_runtime_impl(&project_id, runtime_type, &runtime_installation_id),
            AppCommand::UnpinProjectRuntime {
                project_id,
                runtime_type,
            } => self.unpin_project_runtime_impl(&project_id, runtime_type),
            AppCommand::LinkProjectService {
                project_id,
                service_instance_id,
            } => self.link_project_service_impl(&project_id, &service_instance_id),
            AppCommand::UnlinkProjectService {
                project_id,
                service_instance_id,
            } => self.unlink_project_service_impl(&project_id, &service_instance_id),
            AppCommand::OpenProjectFolder { id } => self.open_project_folder_impl(&id),
            AppCommand::OpenProjectEditor { id } => self.open_project_editor_impl(&id),
            AppCommand::OpenProjectTerminal { id } => self.open_project_terminal_impl(&id),
            AppCommand::RunProjectCommand { id, command } => {
                self.run_project_command_impl(&id, &command)
            }
            AppCommand::WriteProjectConfig { id } => self.write_project_config_impl(&id),
            AppCommand::ExportConfig { path } => self.export_config_impl(&path),
            AppCommand::ImportConfig { path } => self.import_config_impl(&path),
            AppCommand::ResetSettings { confirmed } => self.reset_settings_impl(confirmed),
            AppCommand::SetProjectLocalDomain { id, domain } => {
                self.set_project_local_domain_impl(&id, &domain)
            }
            AppCommand::ApplyHostsFile => self.apply_hosts_file_impl(),
            AppCommand::GenerateLocalCertificates => self.generate_certificates_impl(),
            AppCommand::OpenCertificatesFolder => {
                self.open_folder(local_domain::certificates_dir(&self.dirs), "certificates")
            }
            AppCommand::SetServiceAutoStart { id, enabled } => {
                self.set_service_auto_start_impl(&id, enabled)
            }
            AppCommand::SetOsAutostart { enabled } => self.set_os_autostart_impl(enabled),
        }
    }

    /// Periodic maintenance tick: reap exited processes, report download
    /// progress, and finalize pending managed installs. Returns no events when
    /// nothing changed.
    pub fn tick(&mut self) -> Vec<AppEvent> {
        let mut events = Vec::new();
        let mut state_changed = false;
        let exits = self.processes.poll(&self.db);
        for exit in &exits {
            self.apply_process_exit(exit);
            state_changed = true;
            if exit.status == ProcessStatus::Failed {
                events.push(AppEvent::ErrorOccurred {
                    message: format!(
                        "A service process exited unexpectedly (exit code {:?}); see service logs",
                        exit.exit_code
                    ),
                });
            }
        }

        let mut progress_event: Option<AppEvent> = None;
        let mut pending_result: Option<Result<Result<InstallResult, String>, ()>> = None;
        if let Some(pending) = &mut self.pending_install {
            let (bytes, total, label) = match pending.progress.lock() {
                Ok(guard) => (guard.bytes, guard.total, guard.label.clone()),
                Err(_) => (0, None, String::new()),
            };
            if bytes != pending.last_reported_bytes || total != pending.last_reported_total {
                pending.last_reported_bytes = bytes;
                pending.last_reported_total = total;
                progress_event = Some(AppEvent::OperationProgress {
                    operation: label,
                    current: bytes,
                    total,
                });
            }
            match pending.result_rx.try_recv() {
                Ok(result) => pending_result = Some(Ok(result)),
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => pending_result = Some(Err(())),
            }
        }
        if let Some(event) = progress_event {
            events.push(event);
        }
        if let Some(result) = pending_result {
            self.pending_install = None;
            match result {
                Ok(Ok(InstallResult::Service(instance))) => {
                    let name = instance.name.clone();
                    match self.register_instance(instance) {
                        Ok(()) => {
                            events.push(AppEvent::NoticeOccurred {
                                message: format!("{name} installed"),
                            });
                            state_changed = true;
                        }
                        Err(error) => events.push(AppEvent::ErrorOccurred {
                            message: format!(
                                "Installed files are ready but registering the service failed: {error}"
                            ),
                        }),
                    }
                }
                Ok(Ok(InstallResult::Runtime(installation))) => {
                    let name = installation.name();
                    match self.register_runtime_installation(installation) {
                        Ok(()) => {
                            events.push(AppEvent::NoticeOccurred {
                                message: format!("{name} installed"),
                            });
                            state_changed = true;
                        }
                        Err(error) => events.push(AppEvent::ErrorOccurred {
                            message: format!(
                                "Installed files are ready but registering the runtime failed: {error}"
                            ),
                        }),
                    }
                }
                Ok(Err(message)) => events.push(AppEvent::ErrorOccurred { message }),
                Err(()) => events.push(AppEvent::ErrorOccurred {
                    message: "Install task stopped unexpectedly".to_string(),
                }),
            }
        }
        if state_changed {
            events.extend(self.state_events());
        }
        events
    }

    fn register_detected_impl(
        &mut self,
        service_type: ServiceType,
        binary_path: &str,
    ) -> Vec<AppEvent> {
        let manager = self.services.clone();
        let adapter = match manager.adapter(service_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported service: {error}")),
        };
        let binary = PathBuf::from(binary_path);
        let validated = match adapter.validate_binary(&binary) {
            Ok(version) => version,
            Err(error) => {
                return error_event(format!("Invalid binary {}: {error}", binary.display()))
            }
        };
        if let Ok(existing) = self.db.services().list() {
            if existing.iter().any(|service| {
                service.service_type == service_type && same_path(&service.binary_path, &binary)
            }) {
                return error_event(format!(
                    "{} at {} is already registered",
                    adapter.display_name(),
                    binary.display()
                ));
            }
        }
        let ports = adapter.default_ports();
        let name = format!("{} {}", adapter.display_name(), validated.version);
        let instance = match self.services.create_instance(
            service_type,
            name.clone(),
            InstallSource::External,
            validated.version,
            binary,
            ports,
        ) {
            Ok(instance) => instance,
            Err(error) => return error_event(format!("Failed to create instance: {error}")),
        };
        match self.register_instance(instance) {
            Ok(()) => {
                let mut events = vec![AppEvent::NoticeOccurred {
                    message: format!("{name} registered"),
                }];
                events.extend(self.state_events());
                events
            }
            Err(error) => error_event(format!("Failed to register service: {error}")),
        }
    }

    fn register_instance(&mut self, mut instance: ServiceInstance) -> Result<(), CoreError> {
        let manager = self.services.clone();
        let adapter = manager.adapter(instance.service_type)?;
        adapter.prepare_instance(&mut instance, &self.dirs)?;
        let has_sibling = self
            .db
            .services()
            .list()?
            .iter()
            .any(|svc| svc.service_type == instance.service_type && svc.id != instance.id);
        if !has_sibling {
            instance.is_active = true;
        }
        instance.updated_at = now_rfc3339();
        self.db.services().upsert(&instance)?;
        Ok(())
    }

    async fn set_active_service_version_impl(&mut self, id: &str) -> Vec<AppEvent> {
        let target = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        let mut events = Vec::new();
        // Auto-stop any currently running sibling of the same service_type before activating.
        if let Ok(siblings) = self.db.services().list() {
            for sibling in siblings {
                if sibling.service_type == target.service_type
                    && sibling.id != target.id
                    && sibling.status.is_active()
                {
                    let (stop_events, _) = self.stop_service_impl(&sibling.id).await;
                    events.extend(stop_events);
                }
            }
        }
        match self.db.services().set_active(id) {
            Ok(true) => {
                events.push(AppEvent::NoticeOccurred {
                    message: format!(
                        "{} active version switched to v{}",
                        target.service_type.display_name(),
                        target.version
                    ),
                });
                events.extend(self.state_events());
                events
            }
            Ok(false) => error_event(format!("Service instance '{id}' not found")),
            Err(error) => error_event(format!("Failed to switch active version: {error}")),
        }
    }

    fn register_custom_binary_impl(
        &mut self,
        kind: &str,
        type_id: &str,
        binary_path: &str,
    ) -> Vec<AppEvent> {
        let trimmed = binary_path.trim();
        if trimmed.is_empty() {
            return error_event("No binary path selected");
        }
        if kind == "daemon" {
            if let Some(service_type) = ServiceType::parse(type_id) {
                return self.register_detected_impl(service_type, trimmed);
            }
        }
        if kind == "runtime" {
            if let Some(runtime_type) = RuntimeType::parse(type_id) {
                return self.register_detected_runtime_impl(runtime_type, trimmed);
            }
        }
        // Auto-detect matching adapter when called from general Browse Binary...
        let candidate = PathBuf::from(trimmed);
        for service_type in self.services.supported_services() {
            if let Ok(adapter) = self.services.adapter(service_type) {
                if adapter.validate_binary(&candidate).is_ok() {
                    return self.register_detected_impl(service_type, trimmed);
                }
            }
        }
        for runtime_type in self.runtimes.supported_runtimes() {
            if let Ok(adapter) = self.runtimes.adapter(runtime_type) {
                if adapter.validate_executable(&candidate).is_ok() {
                    return self.register_detected_runtime_impl(runtime_type, trimmed);
                }
            }
        }
        error_event(format!(
            "Could not recognize '{}' as a supported service or runtime binary",
            trimmed
        ))
    }

    fn install_managed_impl(
        &mut self,
        service_type: ServiceType,
        requested_version: String,
    ) -> Vec<AppEvent> {
        if self.pending_install.is_some() {
            return error_event("Another installation is already in progress");
        }
        let manager = self.services.clone();
        let adapter = match manager.adapter(service_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported service: {error}")),
        };
        let manifest = match manifest_for(service_type) {
            Some(manifest) => manifest,
            None => return error_event("No manifest available for this service"),
        };
        if manifest.versions.is_empty() {
            let note = manifest
                .managed_install_note
                .clone()
                .unwrap_or_else(|| "No managed package is published for this service.".to_string());
            return error_event(format!(
                "Managed install is not available for {}: {}",
                adapter.display_name(),
                note
            ));
        }
        let version = if requested_version.trim().is_empty() {
            manifest
                .latest_version()
                .map(|version| version.version.clone())
                .unwrap_or_default()
        } else {
            requested_version
        };
        let manifest_version = match manifest.find_version(&version) {
            Some(version) => version,
            None => return error_event(format!("Version {version} not found in manifest")),
        };
        let key = platform_key(&self.platform);
        let Some(artifact) = manifest_version.artifacts.get(&key) else {
            return error_event(format!(
                "No managed package is available for platform {key}"
            ));
        };
        let size_bytes = artifact.size_bytes;
        let label = format!(
            "Downloading {} {}",
            adapter.display_name(),
            manifest_version.version
        );
        let cancel = CancelToken::new();
        let progress = Arc::new(Mutex::new(InstallProgress {
            bytes: 0,
            total: size_bytes,
            label: label.clone(),
        }));
        let (tx, rx) = oneshot::channel();
        let manager_task = manager.clone();
        let progress_task = progress.clone();
        let cancel_task = cancel.clone();
        let version_task = manifest_version.version.clone();
        tokio::spawn(async move {
            let mut on_progress = |update: DownloadProgress| {
                if let Ok(mut guard) = progress_task.lock() {
                    guard.bytes = update.bytes_downloaded;
                    guard.total = update.total_bytes;
                }
            };
            let result = manager_task
                .install_managed(
                    service_type,
                    Some(&version_task),
                    cancel_task,
                    &mut on_progress,
                )
                .await;
            let _ = tx.send(
                result
                    .map(InstallResult::Service)
                    .map_err(|error| error.to_string()),
            );
        });
        self.pending_install = Some(PendingInstall {
            cancel,
            progress,
            result_rx: rx,
            last_reported_bytes: u64::MAX,
            last_reported_total: None,
        });
        vec![AppEvent::OperationProgress {
            operation: label,
            current: 0,
            total: size_bytes,
        }]
    }

    fn register_detected_runtime_impl(
        &mut self,
        runtime_type: RuntimeType,
        executable_path: &str,
    ) -> Vec<AppEvent> {
        let manager = self.runtimes.clone();
        let adapter = match manager.adapter(runtime_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported runtime: {error}")),
        };
        let executable = PathBuf::from(executable_path);
        let validated = match adapter.validate_executable(&executable) {
            Ok(version) => version,
            Err(error) => {
                return error_event(format!(
                    "Invalid runtime binary {}: {error}",
                    executable.display()
                ))
            }
        };
        if let Ok(existing) = self.db.runtimes().list() {
            if existing.iter().any(|runtime| {
                runtime.runtime_type == runtime_type
                    && same_path(&runtime.executable_path, &executable)
            }) {
                return error_event(format!(
                    "{} at {} is already registered",
                    runtime_type.display_name(),
                    executable.display()
                ));
            }
        }
        let install_dir = runtime_mgr::install_dir_for(&executable);
        let mut installation = match manager.create_installation(
            runtime_type,
            InstallSource::External,
            validated.version.clone(),
            executable,
            install_dir,
        ) {
            Ok(installation) => installation,
            Err(error) => return error_event(format!("Failed to create runtime: {error}")),
        };
        let has_default = self
            .db
            .runtimes()
            .find_by_type(runtime_type)
            .map(|list| list.iter().any(|runtime| runtime.is_default))
            .unwrap_or(false);
        if !has_default {
            installation.is_default = true;
        }
        match self.db.runtimes().upsert(&installation) {
            Ok(()) => {
                let mut events = vec![AppEvent::NoticeOccurred {
                    message: format!("{} registered", installation.name()),
                }];
                events.extend(self.state_events());
                events
            }
            Err(error) => error_event(format!("Failed to register runtime: {error}")),
        }
    }

    fn register_runtime_installation(
        &mut self,
        mut installation: RuntimeInstallation,
    ) -> Result<(), CoreError> {
        let existing = self.db.runtimes().find_by_type(installation.runtime_type)?;
        if existing.iter().any(|runtime| {
            runtime.source == InstallSource::Managed
                && runtime.version == installation.version
                && same_path(
                    &runtime.executable_path,
                    Path::new(&installation.executable_path),
                )
        }) {
            return Ok(());
        }
        if !existing.iter().any(|runtime| runtime.is_default) {
            installation.is_default = true;
        }
        installation.updated_at = now_rfc3339();
        self.db.runtimes().upsert(&installation)?;
        Ok(())
    }

    fn install_managed_runtime_impl(
        &mut self,
        runtime_type: RuntimeType,
        requested_version: String,
    ) -> Vec<AppEvent> {
        if self.pending_install.is_some() {
            return error_event("Another installation is already in progress");
        }
        let manager = self.runtimes.clone();
        let adapter = match manager.adapter(runtime_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported runtime: {error}")),
        };
        let manifest = match runtime_mgr::manifest_for(runtime_type) {
            Some(manifest) => manifest,
            None => return error_event("No manifest available for this runtime"),
        };
        if manifest.versions.is_empty() {
            let note = manifest
                .managed_install_note
                .clone()
                .unwrap_or_else(|| "No managed package is published for this runtime.".to_string());
            return error_event(format!(
                "Managed install is not available for {}: {}",
                adapter.display_name(),
                note
            ));
        }
        let version = if requested_version.trim().is_empty() {
            manifest
                .latest_version()
                .map(|version| version.version.clone())
                .unwrap_or_default()
        } else {
            requested_version
        };
        let manifest_version = match manifest.find_version(&version) {
            Some(version) => version,
            None => return error_event(format!("Version {version} not found in manifest")),
        };
        let key = runtime_mgr::platform_key(&self.platform);
        let Some(artifact) = manifest_version.artifacts.get(&key) else {
            return error_event(format!(
                "No managed package is available for platform {key}"
            ));
        };
        let already_installed = self
            .db
            .runtimes()
            .find_by_type(runtime_type)
            .map(|list| {
                list.iter().any(|runtime| {
                    runtime.source == InstallSource::Managed
                        && runtime.version == manifest_version.version
                })
            })
            .unwrap_or(false);
        if already_installed {
            let mut events = vec![AppEvent::NoticeOccurred {
                message: format!(
                    "{} {} is already installed",
                    adapter.display_name(),
                    manifest_version.version
                ),
            }];
            events.extend(self.state_events());
            return events;
        }
        let size_bytes = artifact.size_bytes;
        let label = format!(
            "Downloading {} {}",
            adapter.display_name(),
            manifest_version.version
        );
        let cancel = CancelToken::new();
        let progress = Arc::new(Mutex::new(InstallProgress {
            bytes: 0,
            total: size_bytes,
            label: label.clone(),
        }));
        let (tx, rx) = oneshot::channel();
        let manager_task = manager.clone();
        let progress_task = progress.clone();
        let cancel_task = cancel.clone();
        let version_task = manifest_version.version.clone();
        tokio::spawn(async move {
            let mut on_progress = |update: DownloadProgress| {
                if let Ok(mut guard) = progress_task.lock() {
                    guard.bytes = update.bytes_downloaded;
                    guard.total = update.total_bytes;
                }
            };
            let result = manager_task
                .install_managed(
                    runtime_type,
                    Some(&version_task),
                    cancel_task,
                    &mut on_progress,
                )
                .await;
            let _ = tx.send(
                result
                    .map(InstallResult::Runtime)
                    .map_err(|error| error.to_string()),
            );
        });
        self.pending_install = Some(PendingInstall {
            cancel,
            progress,
            result_rx: rx,
            last_reported_bytes: u64::MAX,
            last_reported_total: None,
        });
        vec![AppEvent::OperationProgress {
            operation: label,
            current: 0,
            total: size_bytes,
        }]
    }

    fn set_default_runtime_impl(&mut self, id: &str) -> Vec<AppEvent> {
        let mut runtime = match self.db.runtimes().find_by_id(id) {
            Ok(Some(runtime)) => runtime,
            Ok(None) => return error_event(format!("Runtime '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load runtime: {error}")),
        };
        let manager = self.runtimes.clone();
        let adapter = match manager.adapter(runtime.runtime_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported runtime: {error}")),
        };
        let now = now_rfc3339();
        match adapter.validate_executable(Path::new(&runtime.executable_path)) {
            Ok(validated) => {
                runtime.version = validated.version;
                runtime.validation_status = ValidationStatus::Valid;
                runtime.last_validated_at = Some(now.clone());
                runtime.updated_at = now;
                if let Err(error) = self.db.runtimes().upsert(&runtime) {
                    return error_event(format!("Failed to update runtime: {error}"));
                }
            }
            Err(error) => {
                runtime.validation_status = ValidationStatus::Invalid;
                runtime.last_validated_at = Some(now.clone());
                runtime.updated_at = now;
                let _ = self.db.runtimes().upsert(&runtime);
                return error_event(format!(
                    "Cannot set {} as default: {}",
                    runtime.name(),
                    error
                ));
            }
        }
        match self
            .db
            .runtimes()
            .set_default(runtime.runtime_type, &runtime.id)
        {
            Ok(true) => {
                let mut events = vec![AppEvent::NoticeOccurred {
                    message: format!(
                        "Default {} set to {}",
                        runtime.runtime_type.display_name(),
                        runtime.version
                    ),
                }];
                events.extend(self.state_events());
                events
            }
            Ok(false) => error_event(format!("Runtime '{id}' was not found")),
            Err(error) => error_event(format!("Failed to set default runtime: {error}")),
        }
    }

    fn remove_runtime_impl(&mut self, id: &str, confirmed: bool) -> Vec<AppEvent> {
        if !confirmed {
            return error_event("Removing a runtime requires explicit confirmation");
        }
        let runtime = match self.db.runtimes().find_by_id(id) {
            Ok(Some(runtime)) => runtime,
            Ok(None) => return error_event(format!("Runtime '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load runtime: {error}")),
        };
        let install_dir = runtime
            .install_dir
            .as_deref()
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);

        // Refuse to remove a runtime that a running service or process is using.
        if let Some(dir) = &install_dir {
            if let Ok(services) = self.db.services().list() {
                for service in services {
                    let service_active = matches!(
                        service.status,
                        ServiceStatus::Running | ServiceStatus::Starting | ServiceStatus::Stopping
                    ) || self.active_record_for(&service.id).is_some();
                    if service_active && path_is_within(Path::new(&service.binary_path), dir) {
                        return error_event(format!(
                            "Cannot remove {}: {} is using it (binary {}). Stop the service first.",
                            runtime.name(),
                            service.name,
                            service.binary_path
                        ));
                    }
                }
            }
            if let Ok(active) = self.db.processes().find_active() {
                for record in active {
                    if path_is_within(Path::new(&record.executable_path), dir) {
                        return error_event(format!(
                            "Cannot remove {}: it is used by a running process (PID {}). Stop it first.",
                            runtime.name(),
                            record.pid
                        ));
                    }
                }
            }
        }

        if let Ok(projects) = self.db.projects().find_projects_using_runtime(id) {
            if !projects.is_empty() {
                let names = projects
                    .iter()
                    .map(|project| project.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                return error_event(format!(
                    "Cannot remove {}: it is pinned by project(s) {names}. Unpin it from those projects first.",
                    runtime.name()
                ));
            }
        }

        if let Err(error) = self.db.runtimes().delete(id) {
            return error_event(format!("Failed to delete runtime record: {error}"));
        }
        if runtime.is_default {
            // Keep a default of this type when other versions remain.
            if let Ok(remaining) = self.db.runtimes().find_by_type(runtime.runtime_type) {
                if let Some(next) = remaining
                    .iter()
                    .find(|other| other.validation_status == ValidationStatus::Valid)
                    .or_else(|| remaining.first())
                {
                    let _ = self
                        .db
                        .runtimes()
                        .set_default(runtime.runtime_type, &next.id);
                }
            }
        }

        let mut notes = Vec::new();
        if runtime.source == InstallSource::Managed {
            if let Some(dir) = &install_dir {
                if dir.starts_with(&self.dirs.runtimes) {
                    let still_used = self
                        .db
                        .runtimes()
                        .list()
                        .map(|list| {
                            list.iter().any(|other| {
                                other.install_dir.as_deref() == runtime.install_dir.as_deref()
                            })
                        })
                        .unwrap_or(true);
                    if !still_used && dir.exists() {
                        if let Err(error) = std::fs::remove_dir_all(dir) {
                            notes.push(format!(
                                "Failed to delete managed runtime directory {}: {error}",
                                dir.display()
                            ));
                        }
                    }
                } else if dir.exists() {
                    notes.push(format!(
                        "Runtime directory {} is outside Devora's runtimes directory and was left untouched",
                        dir.display()
                    ));
                }
            }
        }

        let mut events = vec![AppEvent::NoticeOccurred {
            message: format!("{} removed", runtime.name()),
        }];
        for note in notes {
            events.push(AppEvent::NoticeOccurred { message: note });
        }
        events.extend(self.state_events());
        events
    }

    async fn reload_service_impl(&mut self, id: &str) -> Vec<AppEvent> {
        let instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        let Some(record) = self.active_record_for(id) else {
            return error_event(format!("{} is not running", instance.name));
        };
        let detail = match devora_platform::process::verify_process(
            record.pid,
            record.process_start_token.as_deref(),
            Some(&record.executable_path),
        ) {
            ProcessMatch::Alive => None,
            ProcessMatch::Dead => Some("PID is gone".to_string()),
            ProcessMatch::Mismatch { reason } => Some(reason),
        };
        if let Some(detail) = detail {
            return error_event(format!(
                "{} is not running (PID {}): {}",
                instance.name, record.pid, detail
            ));
        }
        let manager = self.services.clone();
        let adapter = match manager.adapter(instance.service_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported service: {error}")),
        };
        let Some(reload) = adapter.reload_command(&instance) else {
            return error_event(format!("{} does not support reload", instance.name));
        };
        let mut command = tokio::process::Command::new(&reload.program);
        command
            .args(&reload.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let output = match tokio::time::timeout(Duration::from_secs(10), command.output()).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                return error_event(format!(
                    "Failed to run reload command {}: {error}",
                    reload.program.display()
                ))
            }
            Err(_) => {
                return error_event(format!("Reload command for {} timed out", instance.name))
            }
        };
        if !output.status.success() {
            let detail = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let detail = detail.trim();
            return error_event(format!(
                "Failed to reload {} ({}): {}",
                instance.name,
                output.status,
                if detail.is_empty() {
                    "no output"
                } else {
                    detail
                }
            ));
        }
        let mut events = vec![AppEvent::NoticeOccurred {
            message: format!("{} reloaded", instance.name),
        }];
        events.extend(self.state_events());
        events
    }

    fn remove_service_impl(&mut self, id: &str, delete_data: bool) -> Vec<AppEvent> {
        let instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        if let Some(record) = self.active_record_for(id) {
            if devora_platform::process::verify_process(
                record.pid,
                record.process_start_token.as_deref(),
                Some(&record.executable_path),
            ) == ProcessMatch::Alive
            {
                return error_event(format!(
                    "{} is still running (PID {}). Stop it before removing.",
                    instance.name, record.pid
                ));
            }
            let _ = self
                .db
                .processes()
                .mark_finished(&record.id, ProcessStatus::Stopped, None);
        }
        if let Err(error) = self.db.services().delete(id) {
            return error_event(format!("Failed to delete service record: {error}"));
        }
        let _ = self.db.processes().delete_by_owner("service", id);

        let log_dir = PathBuf::from(&instance.log_dir);
        if log_dir.starts_with(&self.dirs.logs) && log_dir.exists() {
            let _ = std::fs::remove_dir_all(&log_dir);
        }

        let mut notes = Vec::new();
        if delete_data {
            if let Some(data_dir) = &instance.data_dir {
                let path = PathBuf::from(data_dir);
                if path.starts_with(&self.dirs.data) {
                    if path.exists() {
                        if let Err(error) = std::fs::remove_dir_all(&path) {
                            notes.push(format!("Failed to delete data directory: {error}"));
                        }
                    }
                } else if path.exists() {
                    notes.push(format!(
                        "Data directory {} is outside Devora's data directory and was left untouched",
                        path.display()
                    ));
                }
            }
        }

        if instance.source == InstallSource::Managed {
            let binary = PathBuf::from(&instance.binary_path);
            if let Some(version_dir) = binary.parent() {
                if version_dir.starts_with(&self.dirs.services) {
                    let still_used = self
                        .db
                        .services()
                        .list()
                        .map(|list| {
                            list.iter()
                                .any(|service| same_path(&service.binary_path, &binary))
                        })
                        .unwrap_or(true);
                    if !still_used && version_dir.exists() {
                        let _ = std::fs::remove_dir_all(version_dir);
                    }
                }
            }
        }

        let mut events = vec![AppEvent::NoticeOccurred {
            message: format!("{} removed", instance.name),
        }];
        for note in notes {
            events.push(AppEvent::NoticeOccurred { message: note });
        }
        events.extend(self.state_events());
        events
    }

    fn update_ports_impl(&mut self, id: &str, port1: u16, port2: Option<u16>) -> Vec<AppEvent> {
        let mut instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        if matches!(
            instance.status,
            ServiceStatus::Running | ServiceStatus::Starting | ServiceStatus::Stopping
        ) {
            return error_event("Stop the service before changing its ports");
        }
        if port1 == 0 || port2 == Some(0) {
            return error_event("Port must be between 1 and 65535");
        }
        if instance.ports.is_empty() {
            return error_event("Service has no configured ports");
        }
        if let Some(second) = port2 {
            if instance.ports.len() >= 2 && second == port1 {
                return error_event("Ports must be different");
            }
        }
        instance.ports[0].port = port1;
        if let (Some(second), Some(port)) = (port2, instance.ports.get_mut(1)) {
            port.port = second;
        }
        instance.updated_at = now_rfc3339();
        if let Err(error) = self.db.services().upsert(&instance) {
            return error_event(format!("Failed to update ports: {error}"));
        }
        let mut events = vec![AppEvent::NoticeOccurred {
            message: format!("Ports updated for {}", instance.name),
        }];
        events.extend(self.state_events());
        events
    }

    async fn start_service_impl(&mut self, id: &str) -> Vec<AppEvent> {
        let mut instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        if matches!(
            instance.status,
            ServiceStatus::Running | ServiceStatus::Starting | ServiceStatus::Stopping
        ) {
            return error_event(format!(
                "{} is already {}",
                instance.name,
                instance.status.as_str()
            ));
        }
        if let Some(record) = self.active_record_for(id) {
            match devora_platform::process::verify_process(
                record.pid,
                record.process_start_token.as_deref(),
                Some(&record.executable_path),
            ) {
                ProcessMatch::Alive => {
                    instance.status = ServiceStatus::Running;
                    instance.updated_at = now_rfc3339();
                    let _ = self.db.services().upsert(&instance);
                    let mut events = error_event(format!(
                        "{} is already running (PID {})",
                        instance.name, record.pid
                    ));
                    events.extend(self.state_events());
                    return events;
                }
                _ => {
                    let _ =
                        self.db
                            .processes()
                            .mark_finished(&record.id, ProcessStatus::Stopped, None);
                }
            }
        }

        let manager = self.services.clone();
        let adapter = match manager.adapter(instance.service_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported service: {error}")),
        };

        if self.config.port_check_before_start {
            let conflicts = self.ports.check_ports(&instance.ports);
            if !conflicts.is_empty() {
                let messages: Vec<String> = conflicts
                    .iter()
                    .map(|conflict| conflict.message())
                    .collect();
                return error_event(format!(
                    "Cannot start {}: {}",
                    instance.name,
                    messages.join("; ")
                ));
            }
        }

        if let Err(error) = adapter.prepare_instance(&mut instance, &self.dirs) {
            return error_event(format!("Failed to prepare {}: {error}", instance.name));
        }
        let spec = match adapter.build_start_command(&instance) {
            Ok(spec) => spec,
            Err(error) => {
                return error_event(format!(
                    "Failed to build start command for {}: {error}",
                    instance.name
                ))
            }
        };

        instance.status = ServiceStatus::Starting;
        instance.updated_at = now_rfc3339();
        if let Err(error) = self.db.services().upsert(&instance) {
            return error_event(format!("Failed to update service: {error}"));
        }
        let mut events = self.state_events();

        let request = SpawnRequest {
            owner_type: "service".to_string(),
            owner_id: instance.id.clone(),
            spec,
            log_dir: PathBuf::from(&instance.log_dir),
        };
        let record = match self.processes.spawn(&self.db, request).await {
            Ok(record) => record,
            Err(error) => {
                instance.status = ServiceStatus::Failed;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::ErrorOccurred {
                    message: format!("Failed to start {}: {error}", instance.name),
                });
                events.extend(self.state_events());
                return events;
            }
        };

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut ready = false;
        let mut exited: Option<Option<i32>> = None;
        loop {
            if adapter.health_check(&instance).is_healthy() {
                ready = true;
                break;
            }
            let exits = self.processes.poll(&self.db);
            for exit in exits {
                if exit.record_id == record.id {
                    exited = Some(exit.exit_code);
                } else {
                    self.apply_process_exit(&exit);
                }
            }
            if exited.is_some() {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }

        if ready {
            instance.status = ServiceStatus::Running;
            instance.updated_at = now_rfc3339();
            let _ = self.db.services().upsert(&instance);
            events.push(AppEvent::NoticeOccurred {
                message: format!("{} started", instance.name),
            });
            events.extend(self.state_events());
        } else if let Some(exit_code) = exited {
            instance.status = ServiceStatus::Failed;
            instance.updated_at = now_rfc3339();
            let _ = self.db.services().upsert(&instance);
            let tail = self.processes.tail_logs(Path::new(&instance.log_dir), 5);
            let detail = tail
                .stderr
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("see service logs");
            events.push(AppEvent::ErrorOccurred {
                message: format!(
                    "{} exited during startup (exit code {:?}): {}",
                    instance.name, exit_code, detail
                ),
            });
            events.extend(self.state_events());
        } else {
            instance.status = ServiceStatus::Failed;
            instance.updated_at = now_rfc3339();
            let _ = self.db.services().upsert(&instance);
            events.push(AppEvent::ErrorOccurred {
                message: format!(
                    "{} did not become ready within 10s (PID {} is still running); check logs or use Force Stop",
                    instance.name, record.pid
                ),
            });
            events.extend(self.state_events());
        }
        events
    }

    async fn stop_service_impl(&mut self, id: &str) -> (Vec<AppEvent>, bool) {
        let mut instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => {
                return (
                    error_event(format!("Service instance '{id}' was not found")),
                    false,
                )
            }
            Err(error) => {
                return (
                    error_event(format!("Failed to load service: {error}")),
                    false,
                )
            }
        };
        let Some(record) = self.active_record_for(id) else {
            if instance.status != ServiceStatus::Stopped {
                instance.status = ServiceStatus::Stopped;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
            }
            return (self.state_events(), true);
        };

        let manager = self.services.clone();
        let adapter = match manager.adapter(instance.service_type) {
            Ok(adapter) => adapter,
            Err(error) => return (error_event(format!("Unsupported service: {error}")), false),
        };
        let strategy = adapter.stop_strategy(&instance);

        instance.status = ServiceStatus::Stopping;
        instance.updated_at = now_rfc3339();
        let _ = self.db.services().upsert(&instance);
        let mut events = self.state_events();

        match self.processes.stop(&self.db, &record, &strategy).await {
            Ok(_) => {
                instance.status = ServiceStatus::Stopped;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::NoticeOccurred {
                    message: format!("{} stopped", instance.name),
                });
                events.extend(self.state_events());
                (events, true)
            }
            Err(ProcessError::IdentityMismatch { pid, reason }) => {
                instance.status = ServiceStatus::Stopped;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::ErrorOccurred {
                    message: format!(
                        "Refused to stop PID {pid}: {reason}. Stale process record was cleared."
                    ),
                });
                events.extend(self.state_events());
                (events, true)
            }
            Err(ProcessError::StopTimeout { pid, timeout_secs }) => {
                instance.status = ServiceStatus::Failed;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::ErrorOccurred {
                    message: format!(
                        "{} (PID {pid}) did not stop within {timeout_secs}s. The process is still running; use Force Stop if needed.",
                        instance.name
                    ),
                });
                events.extend(self.state_events());
                (events, false)
            }
            Err(error) => {
                instance.status = ServiceStatus::Failed;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::ErrorOccurred {
                    message: format!("Failed to stop {}: {error}", instance.name),
                });
                events.extend(self.state_events());
                (events, false)
            }
        }
    }

    async fn force_stop_service_impl(&mut self, id: &str) -> Vec<AppEvent> {
        let mut instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        let Some(record) = self.active_record_for(id) else {
            if instance.status != ServiceStatus::Stopped {
                instance.status = ServiceStatus::Stopped;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
            }
            return self.state_events();
        };
        let mut events = Vec::new();
        match self.processes.force_kill(&self.db, &record).await {
            Ok(_) => {
                instance.status = ServiceStatus::Stopped;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::NoticeOccurred {
                    message: format!("{} force-stopped", instance.name),
                });
            }
            Err(ProcessError::IdentityMismatch { pid, reason }) => {
                instance.status = ServiceStatus::Stopped;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::ErrorOccurred {
                    message: format!(
                        "Refused to signal PID {pid}: {reason}. Stale process record was cleared."
                    ),
                });
            }
            Err(error) => {
                instance.status = ServiceStatus::Failed;
                instance.updated_at = now_rfc3339();
                let _ = self.db.services().upsert(&instance);
                events.push(AppEvent::ErrorOccurred {
                    message: format!("Failed to force stop {}: {error}", instance.name),
                });
            }
        }
        events.extend(self.state_events());
        events
    }

    fn read_logs_impl(&self, id: &str) -> Vec<AppEvent> {
        let instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        let tail = self.processes.tail_logs(Path::new(&instance.log_dir), 500);
        vec![AppEvent::LogsUpdated {
            service_id: instance.id,
            service_name: instance.name,
            stdout: tail.stdout,
            stderr: tail.stderr,
            log_dir: instance.log_dir,
        }]
    }

    fn open_service_log_folder_impl(&self, id: &str) -> Vec<AppEvent> {
        let instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        let log_dir = PathBuf::from(&instance.log_dir);
        match devora_platform::open_in_file_manager(&log_dir) {
            Ok(()) => Vec::new(),
            Err(_) if !log_dir.exists() => error_event(format!(
                "Logs folder for {} does not exist yet. Start the service once to create logs.",
                instance.name
            )),
            Err(error) => error_event(format!("Failed to open logs folder: {error}")),
        }
    }

    fn copy_logs_impl(&self, id: &str) -> Vec<AppEvent> {
        let instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        let tail = self.processes.tail_logs(Path::new(&instance.log_dir), 500);
        let combined = tail.combined();
        if tail.stdout.trim().is_empty() && tail.stderr.trim().is_empty() {
            return vec![AppEvent::NoticeOccurred {
                message: "No logs to copy yet".to_string(),
            }];
        }
        match devora_platform::copy_to_clipboard(&combined) {
            Ok(()) => vec![AppEvent::NoticeOccurred {
                message: "Logs copied to clipboard".to_string(),
            }],
            Err(error) => error_event(format!("Failed to copy logs: {error}")),
        }
    }

    fn copy_text_impl(&self, label: &str, text: &str) -> Vec<AppEvent> {
        if text.trim().is_empty() {
            return vec![AppEvent::NoticeOccurred {
                message: format!("No {label} to copy"),
            }];
        }
        match devora_platform::copy_to_clipboard(text) {
            Ok(()) => vec![AppEvent::NoticeOccurred {
                message: format!("{label} copied to clipboard"),
            }],
            Err(error) => error_event(format!("Failed to copy {label}: {error}")),
        }
    }

    fn open_web_ui_impl(&self, id: &str) -> Vec<AppEvent> {
        let instance = match self.db.services().find_by_id(id) {
            Ok(Some(instance)) => instance,
            Ok(None) => return error_event(format!("Service instance '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load service: {error}")),
        };
        let manager = self.services.clone();
        let adapter = match manager.adapter(instance.service_type) {
            Ok(adapter) => adapter,
            Err(error) => return error_event(format!("Unsupported service: {error}")),
        };
        let Some(url) = adapter.web_ui_url(&instance) else {
            return error_event(format!("{} does not have a web UI", instance.name));
        };
        match devora_platform::open_url(&url) {
            Ok(()) => Vec::new(),
            Err(error) => error_event(format!("Failed to open {url}: {error}")),
        }
    }

    fn check_port_impl(&self, port: u16) -> Vec<AppEvent> {
        if port == 0 {
            return error_event("Port must be between 1 and 65535");
        }
        let status = self.ports.check_custom(port);
        let owner = status.owner.describe();
        let message = if status.available {
            format!("Port {port} is available")
        } else {
            format!(
                "Port {port} is already in use by {owner} — change the port or stop that process"
            )
        };
        vec![AppEvent::PortChecked {
            port,
            available: status.available,
            owner,
            message,
        }]
    }

    fn active_record_for(&self, service_id: &str) -> Option<ProcessRecord> {
        let active = self.db.processes().find_active().ok()?;
        active
            .into_iter()
            .rfind(|record| record.owner_type == "service" && record.owner_id == service_id)
    }

    fn open_folder(&self, path: PathBuf, label: &str) -> Vec<AppEvent> {
        match devora_platform::open_in_file_manager(&path) {
            Ok(()) => Vec::new(),
            Err(error) => error_event(format!("Failed to open {label} folder: {error}")),
        }
    }

    fn state_events(&self) -> Vec<AppEvent> {
        match self.snapshot() {
            Ok(state) => vec![AppEvent::StateUpdated(Box::new(state))],
            Err(error) => error_event(format!("Failed to refresh state: {error}")),
        }
    }

    // -----------------------------------------------------------------------
    // Tahap 3: projects
    // -----------------------------------------------------------------------

    fn register_project_impl(&self, name: Option<&str>, raw_path: &str) -> Vec<AppEvent> {
        let result = (|| {
            let project =
                project_mgr::create_project(name, raw_path).map_err(|error| error.to_string())?;
            if let Some(existing) = self
                .db
                .projects()
                .find_by_path(&project.path)
                .map_err(|error| format!("Failed to check project path: {error}"))?
            {
                return Err(format!(
                    "Project '{}' is already registered for {}",
                    existing.name, existing.path
                ));
            }
            self.db
                .projects()
                .upsert(&project)
                .map_err(|error| format!("Failed to save project: {error}"))?;
            Ok(project.name)
        })();

        match result {
            Ok(name) => {
                let mut events = self.state_events();
                events.push(AppEvent::ProjectRegistrationFinished { error: None });
                events.push(AppEvent::NoticeOccurred {
                    message: format!("Registered project '{name}'"),
                });
                events
            }
            Err(message) => {
                let mut events = error_event(message.clone());
                events.push(AppEvent::ProjectRegistrationFinished {
                    error: Some(message),
                });
                events
            }
        }
    }

    fn rename_project_impl(&self, id: &str, name: &str) -> Vec<AppEvent> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return error_event("Project name cannot be empty");
        }
        match self.db.projects().rename(id, trimmed) {
            Ok(true) => {
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: format!("Renamed project to '{trimmed}'"),
                });
                events
            }
            Ok(false) => error_event(format!("Project '{id}' was not found")),
            Err(error) => error_event(format!("Failed to rename project: {error}")),
        }
    }

    fn remove_project_impl(&self, id: &str) -> Vec<AppEvent> {
        let project = match self.db.projects().find_by_id(id) {
            Ok(Some(project)) => project,
            Ok(None) => return error_event(format!("Project '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load project: {error}")),
        };
        if let Err(error) = self.db.projects().delete(id) {
            return error_event(format!("Failed to remove project: {error}"));
        }
        let mut events = self.state_events();
        events.push(AppEvent::NoticeOccurred {
            message: format!(
                "Removed project '{}' from Devora (project files were kept)",
                project.name
            ),
        });
        events
    }

    fn pin_project_runtime_impl(
        &self,
        project_id: &str,
        runtime_type: RuntimeType,
        runtime_installation_id: &str,
    ) -> Vec<AppEvent> {
        let runtime = match self.db.runtimes().find_by_id(runtime_installation_id) {
            Ok(Some(rt)) => rt,
            Ok(None) => {
                return error_event(format!("Runtime '{runtime_installation_id}' was not found"))
            }
            Err(error) => return error_event(format!("Failed to load runtime: {error}")),
        };
        if runtime.runtime_type != runtime_type {
            return error_event(format!(
                "Runtime {} is not a {} installation",
                runtime.name(),
                runtime_type.display_name()
            ));
        }
        if let Err(error) =
            self.db
                .projects()
                .pin_runtime(project_id, runtime_type, runtime_installation_id)
        {
            return error_event(format!("Failed to pin runtime: {error}"));
        }
        let mut events = self.state_events();
        events.push(AppEvent::NoticeOccurred {
            message: format!("Pinned {} to project", runtime.name()),
        });
        events
    }

    fn unpin_project_runtime_impl(
        &self,
        project_id: &str,
        runtime_type: RuntimeType,
    ) -> Vec<AppEvent> {
        if let Err(error) = self.db.projects().unpin_runtime(project_id, runtime_type) {
            return error_event(format!("Failed to unpin runtime: {error}"));
        }
        self.state_events()
    }

    fn link_project_service_impl(
        &self,
        project_id: &str,
        service_instance_id: &str,
    ) -> Vec<AppEvent> {
        if let Err(error) = self
            .db
            .projects()
            .link_service(project_id, service_instance_id)
        {
            return error_event(format!("Failed to link service: {error}"));
        }
        self.state_events()
    }

    fn unlink_project_service_impl(
        &self,
        project_id: &str,
        service_instance_id: &str,
    ) -> Vec<AppEvent> {
        if let Err(error) = self
            .db
            .projects()
            .unlink_service(project_id, service_instance_id)
        {
            return error_event(format!("Failed to unlink service: {error}"));
        }
        self.state_events()
    }

    fn project_runtime_envs(&self, project_id: &str) -> Result<Vec<RuntimeEnv>, CoreError> {
        let pins = self.db.projects().list_runtime_pins(project_id)?;
        let mut envs = Vec::new();
        for pin in pins {
            if let Some(runtime) = self
                .db
                .runtimes()
                .find_by_id(&pin.runtime_installation_id)?
            {
                let env = self
                    .runtimes
                    .adapter(runtime.runtime_type)
                    .map(|adapter| adapter.resolve_env(&runtime))
                    .unwrap_or_default();
                envs.push(env);
            }
        }
        Ok(envs)
    }

    fn open_project_folder_impl(&self, id: &str) -> Vec<AppEvent> {
        let project = match self.db.projects().find_by_id(id) {
            Ok(Some(project)) => project,
            Ok(None) => return error_event(format!("Project '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load project: {error}")),
        };
        if let Err(error) = devora_platform::open_in_file_manager(Path::new(&project.path)) {
            return error_event(error.to_string());
        }
        let _ = self.db.projects().touch_last_opened(id);
        self.state_events()
    }

    fn open_project_editor_impl(&self, id: &str) -> Vec<AppEvent> {
        let project = match self.db.projects().find_by_id(id) {
            Ok(Some(project)) => project,
            Ok(None) => return error_event(format!("Project '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load project: {error}")),
        };
        let editor = self
            .db
            .settings()
            .get(project_mgr::DEFAULT_EDITOR_SETTING_KEY)
            .ok()
            .flatten()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| project_mgr::DEFAULT_EDITOR.to_string());
        if let Err(error) = project_mgr::open_in_editor(&editor, Path::new(&project.path)) {
            return error_event(error.to_string());
        }
        let _ = self.db.projects().touch_last_opened(id);
        let mut events = self.state_events();
        events.push(AppEvent::NoticeOccurred {
            message: format!("Opened '{}' in {editor}", project.name),
        });
        events
    }

    fn open_project_terminal_impl(&self, id: &str) -> Vec<AppEvent> {
        let project = match self.db.projects().find_by_id(id) {
            Ok(Some(project)) => project,
            Ok(None) => return error_event(format!("Project '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load project: {error}")),
        };
        let envs = match self.project_runtime_envs(id) {
            Ok(envs) => envs,
            Err(error) => {
                return error_event(format!("Failed to resolve project runtimes: {error}"))
            }
        };
        if let Err(error) = project_mgr::open_in_terminal(Path::new(&project.path), &envs) {
            return error_event(error.to_string());
        }
        let _ = self.db.projects().touch_last_opened(id);
        self.state_events()
    }

    fn run_project_command_impl(&self, id: &str, command: &str) -> Vec<AppEvent> {
        let project = match self.db.projects().find_by_id(id) {
            Ok(Some(project)) => project,
            Ok(None) => return error_event(format!("Project '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load project: {error}")),
        };
        let envs = match self.project_runtime_envs(id) {
            Ok(envs) => envs,
            Err(error) => {
                return error_event(format!("Failed to resolve project runtimes: {error}"))
            }
        };
        let output =
            match project_mgr::run_project_command(Path::new(&project.path), command, &envs) {
                Ok(output) => output,
                Err(error) => return error_event(error.to_string()),
            };
        let _ = self.db.projects().touch_last_opened(id);
        let mut events = self.state_events();
        events.push(AppEvent::ProjectCommandOutput {
            project_id: project.id,
            command: command.to_string(),
            exit_code: output.exit_code,
            success: output.success,
            stdout: output.stdout,
            stderr: output.stderr,
        });
        events
    }

    fn write_project_config_impl(&self, id: &str) -> Vec<AppEvent> {
        let project = match self.db.projects().find_by_id(id) {
            Ok(Some(project)) => project,
            Ok(None) => return error_event(format!("Project '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load project: {error}")),
        };
        let pins = match self.db.projects().list_runtime_pins(id) {
            Ok(pins) => pins,
            Err(error) => return error_event(format!("Failed to load pinned runtimes: {error}")),
        };
        let mut runtimes = std::collections::BTreeMap::new();
        for pin in pins {
            if let Ok(Some(rt)) = self.db.runtimes().find_by_id(&pin.runtime_installation_id) {
                runtimes.insert(pin.runtime_type.as_str().to_string(), rt.version);
            }
        }
        let links = match self.db.projects().list_service_links(id) {
            Ok(links) => links,
            Err(error) => return error_event(format!("Failed to load linked services: {error}")),
        };
        let mut services = Vec::new();
        for link in links {
            if let Ok(Some(svc)) = self.db.services().find_by_id(&link.service_instance_id) {
                let svc_type = svc.service_type.as_str().to_string();
                if !services.contains(&svc_type) {
                    services.push(svc_type);
                }
            }
        }
        let local_domain = self.db.projects().local_domain(id).unwrap_or_default();
        let config = project_mgr::ProjectConfig {
            runtimes,
            services,
            local_domain,
        };
        match project_mgr::save_project_config(Path::new(&project.path), &config) {
            Ok(path) => {
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: format!("Saved portable config to {}", path.display()),
                });
                events
            }
            Err(error) => error_event(error.to_string()),
        }
    }

    // -----------------------------------------------------------------------
    // P1: config export/import, reset, local domains, autostart
    // -----------------------------------------------------------------------

    fn config_file_path(&self, raw_path: &str) -> PathBuf {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            self.dirs.data.join("devora-config.json")
        } else {
            PathBuf::from(trimmed)
        }
    }

    fn export_config_impl(&self, raw_path: &str) -> Vec<AppEvent> {
        let path = self.config_file_path(raw_path);
        let json = match crate::export::export_config_json(&self.db) {
            Ok(json) => json,
            Err(error) => return error_event(error.to_string()),
        };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(error) = std::fs::create_dir_all(parent) {
                    return error_event(format!(
                        "Failed to create export directory {}: {error}",
                        parent.display()
                    ));
                }
            }
        }
        if let Err(error) = std::fs::write(&path, json) {
            return error_event(format!("Failed to write {}: {error}", path.display()));
        }
        let mut events = self.state_events();
        events.push(AppEvent::NoticeOccurred {
            message: format!("Exported configuration to {}", path.display()),
        });
        events
    }

    fn import_config_impl(&self, raw_path: &str) -> Vec<AppEvent> {
        let path = self.config_file_path(raw_path);
        let raw = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(error) => {
                return error_event(format!("Failed to read {}: {error}", path.display()))
            }
        };
        match crate::export::import_settings_json(&self.db, &raw) {
            Ok(count) => {
                tracing::info!(count, path = %path.display(), "Imported configuration");
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: format!("Imported {count} settings from {}", path.display()),
                });
                events
            }
            Err(error) => error_event(error.to_string()),
        }
    }

    fn reset_settings_impl(&self, confirmed: bool) -> Vec<AppEvent> {
        if !confirmed {
            return error_event("Resetting settings requires explicit confirmation");
        }
        match self.db.settings().clear_preferences() {
            Ok(removed) => {
                tracing::info!(removed, "Reset user preferences");
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: format!(
                        "Reset {removed} preference(s). Projects, services, runtimes, and files on disk were kept."
                    ),
                });
                events
            }
            Err(error) => error_event(format!("Failed to reset settings: {error}")),
        }
    }

    fn set_project_local_domain_impl(&self, id: &str, raw_domain: &str) -> Vec<AppEvent> {
        let project = match self.db.projects().find_by_id(id) {
            Ok(Some(project)) => project,
            Ok(None) => return error_event(format!("Project '{id}' was not found")),
            Err(error) => return error_event(format!("Failed to load project: {error}")),
        };
        let domain = if raw_domain.trim().is_empty() {
            None
        } else {
            match local_domain::validate_local_domain(raw_domain) {
                Ok(domain) => Some(domain),
                Err(error) => return error_event(error.to_string()),
            }
        };
        if let Some(domain) = &domain {
            match self.db.projects().find_project_using_domain(domain) {
                Ok(Some(owner)) if owner != id => {
                    return error_event(format!(
                        "Local domain '{domain}' is already assigned to another project"
                    ))
                }
                Ok(_) => {}
                Err(error) => return error_event(format!("Failed to check domain: {error}")),
            }
        }
        match self.db.projects().set_local_domain(id, domain.as_deref()) {
            Ok(true) => {
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: match &domain {
                        Some(domain) => {
                            format!("Assigned local domain {domain} to '{}'", project.name)
                        }
                        None => format!("Cleared local domain for '{}'", project.name),
                    },
                });
                events
            }
            Ok(false) => error_event(format!("Project '{id}' was not found")),
            Err(error) => error_event(format!("Failed to save local domain: {error}")),
        }
    }

    fn apply_hosts_file_impl(&self) -> Vec<AppEvent> {
        let domains: Vec<String> = match self.db.projects().list_local_domains() {
            Ok(entries) => entries.into_iter().map(|(_, domain)| domain).collect(),
            Err(error) => return error_event(format!("Failed to load local domains: {error}")),
        };
        match local_domain::apply_hosts_domains(&domains) {
            Ok(path) => {
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: if domains.is_empty() {
                        format!("Removed Devora entries from {}", path.display())
                    } else {
                        format!(
                            "Updated Devora block in {} for {} domain(s)",
                            path.display(),
                            domains.len()
                        )
                    },
                });
                events
            }
            Err(error) => error_event(error.to_string()),
        }
    }

    fn generate_certificates_impl(&self) -> Vec<AppEvent> {
        let domains: Vec<String> = match self.db.projects().list_local_domains() {
            Ok(entries) => entries.into_iter().map(|(_, domain)| domain).collect(),
            Err(error) => return error_event(format!("Failed to load local domains: {error}")),
        };
        match local_domain::ensure_certificates(&self.dirs, &domains) {
            Ok(info) => {
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: format!("Local certificates ready in {}", info.dir.display()),
                });
                events
            }
            Err(error) => error_event(error.to_string()),
        }
    }

    fn set_service_auto_start_impl(&self, id: &str, enabled: bool) -> Vec<AppEvent> {
        match self.db.services().set_auto_start(id, enabled) {
            Ok(true) => {
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: if enabled {
                        "Service will start automatically when Devora launches".to_string()
                    } else {
                        "Service auto-start disabled".to_string()
                    },
                });
                events
            }
            Ok(false) => error_event(format!("Service instance '{id}' was not found")),
            Err(error) => error_event(format!("Failed to update auto-start: {error}")),
        }
    }

    fn set_os_autostart_impl(&self, enabled: bool) -> Vec<AppEvent> {
        match devora_platform::autostart::set_enabled(enabled) {
            Ok(()) => {
                let mut events = self.state_events();
                events.push(AppEvent::NoticeOccurred {
                    message: if enabled {
                        "Devora will launch automatically when you sign in. Services marked auto-start will start with it.".to_string()
                    } else {
                        "Devora login autostart disabled".to_string()
                    },
                });
                events
            }
            Err(error) => error_event(format!("Failed to update OS login autostart: {error}")),
        }
    }

    /// Start all services explicitly marked as auto-start. Called once at
    /// application launch; services that fail to start emit normal error events.
    pub async fn run_autostart(&mut self) -> Vec<AppEvent> {
        let ids = match self.db.services().auto_start_ids() {
            Ok(ids) => ids,
            Err(error) => {
                return error_event(format!("Failed to load auto-start services: {error}"))
            }
        };
        let mut events = Vec::new();
        for id in ids {
            events.extend(self.start_service_impl(&id).await);
        }
        events
    }
}

fn error_event(message: impl Into<String>) -> Vec<AppEvent> {
    vec![AppEvent::ErrorOccurred {
        message: message.into(),
    }]
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn same_path(a: &str, b: &Path) -> bool {
    let a_path = Path::new(a);
    if a_path == b {
        return true;
    }
    match (a_path.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// True when `candidate` is equal to or inside `dir` (canonicalized when
/// possible, lexical otherwise).
fn path_is_within(candidate: &Path, dir: &Path) -> bool {
    let candidate_canon = candidate.canonicalize();
    let dir_canon = dir.canonicalize();
    match (candidate_canon, dir_canon) {
        (Ok(candidate), Ok(dir)) => candidate.starts_with(dir),
        _ => candidate.starts_with(dir),
    }
}
