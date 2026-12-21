use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use devora_config::AppConfig;
use devora_database::Database;
use devora_domain::{
    InstallSource, PlatformInfo, ProcessRecord, ProcessStatus, ServiceInstance, ServiceStatus,
    ServiceType,
};
use devora_downloader::{CancelToken, DownloadProgress};
use devora_network_manager::PortInspector;
use devora_platform::paths::AppDirectories;
use devora_platform::ProcessMatch;
use devora_process_manager::{ProcessError, ProcessExit, ProcessManager, SpawnRequest};
use devora_service_manager::{manifest_for, platform_key, DetectedService, ServiceManager};
use tokio::sync::oneshot;

use crate::{
    AppCommand, AppEvent, AppState, CoreError, DetectedServiceView, ManagedOptionView, PortRowView,
    ServiceView,
};

struct InstallProgress {
    bytes: u64,
    total: Option<u64>,
    label: String,
}

struct PendingInstall {
    cancel: CancelToken,
    progress: Arc<Mutex<InstallProgress>>,
    result_rx: oneshot::Receiver<Result<ServiceInstance, String>>,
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
    ports: PortInspector,
    processes: ProcessManager,
    detected: Vec<DetectedService>,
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
        let mut core = Self {
            config,
            platform,
            dirs,
            db,
            services,
            ports: PortInspector::new(),
            processes: ProcessManager::new(),
            detected: Vec::new(),
            pending_install: None,
        };
        core.first_run()?;
        core.reconcile_startup()?;
        let detected = core.services.scan_external();
        core.detected = detected;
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

    /// Build the current state snapshot from the actual registry and OS.
    pub fn snapshot(&self) -> Result<AppState, CoreError> {
        let services = self.db.services().list()?;
        let active_records = self.db.processes().find_active()?;
        let mut pid_by_owner: HashMap<String, u32> = HashMap::new();
        for record in &active_records {
            if record.owner_type == "service" {
                pid_by_owner.insert(record.owner_id.clone(), record.pid);
            }
        }

        let mut service_views = Vec::with_capacity(services.len());
        let mut port_rows = Vec::new();
        for service in &services {
            let pid = pid_by_owner.get(&service.id).copied();
            let adapter = self.services.adapter(service.service_type).ok();
            let web_ui_url = adapter
                .and_then(|adapter| adapter.web_ui_url(service))
                .unwrap_or_default();
            let connection_uri = adapter
                .and_then(|adapter| adapter.connection_uri(service))
                .unwrap_or_default();

            let mut conflicts = Vec::new();
            for port in &service.ports {
                let (status_text, owner_text, in_use, message) = if let Some(pid) = pid {
                    (
                        "In use by this service".to_string(),
                        format!("{} (PID {})", service.name, pid),
                        true,
                        String::new(),
                    )
                } else {
                    let status = self.ports.check_port(&port.host, port.port, port.protocol);
                    if status.available {
                        (
                            "Available".to_string(),
                            "free".to_string(),
                            false,
                            String::new(),
                        )
                    } else {
                        let owner = status.owner.describe();
                        let message = format!(
                            "Port {} ({}) is already in use by {} — change the instance port or stop that process",
                            port.port, port.label, owner
                        );
                        conflicts.push(message.clone());
                        ("Conflict".to_string(), owner, true, message)
                    }
                };
                port_rows.push(PortRowView {
                    label: port.label.clone(),
                    host: port.host.clone(),
                    port: port.port,
                    service_name: service.name.clone(),
                    status: status_text,
                    owner: owner_text,
                    message,
                    in_use,
                });
            }

            service_views.push(ServiceView {
                id: service.id.clone(),
                service_type: service.service_type,
                name: service.name.clone(),
                source: service.source,
                version: service.version.clone(),
                binary_path: service.binary_path.clone(),
                config_path: service.config_path.clone().unwrap_or_default(),
                data_dir: service.data_dir.clone().unwrap_or_default(),
                status: service.status,
                log_dir: service.log_dir.clone(),
                ports: service.ports.clone(),
                conflicts,
                web_ui_url,
                connection_uri,
                pid,
            });
        }

        let detected_services = self
            .detected
            .iter()
            .map(|detected| DetectedServiceView {
                service_type: detected.service_type,
                name: detected.name.clone(),
                version: detected.version.clone(),
                binary_path: detected.binary_path.to_string_lossy().to_string(),
                source_hint: detected.source_hint.clone(),
                registered: services.iter().any(|service| {
                    service.service_type == detected.service_type
                        && same_path(&service.binary_path, &detected.binary_path)
                }),
            })
            .collect();

        let managed_options = self.managed_options();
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
            services: service_views,
            detected_services,
            managed_options,
            port_rows,
        })
    }

    fn managed_options(&self) -> Vec<ManagedOptionView> {
        let mut options = Vec::new();
        for manifest in self.services.manifests() {
            let Some(service_type) = ServiceType::parse(&manifest.id) else {
                continue;
            };
            let key = platform_key(&self.platform);
            match manifest.latest_version() {
                Some(version) => match version.artifacts.get(&key) {
                    Some(artifact) => options.push(ManagedOptionView {
                        service_type,
                        name: manifest.name.clone(),
                        version: version.version.clone(),
                        size_bytes: artifact.size_bytes,
                        available: true,
                        note: manifest.managed_install_note.clone().unwrap_or_default(),
                    }),
                    None => options.push(ManagedOptionView {
                        service_type,
                        name: manifest.name.clone(),
                        version: version.version.clone(),
                        size_bytes: None,
                        available: false,
                        note: format!("No managed package is available for platform {key}."),
                    }),
                },
                None => options.push(ManagedOptionView {
                    service_type,
                    name: manifest.name.clone(),
                    version: String::new(),
                    size_bytes: None,
                    available: false,
                    note: manifest.managed_install_note.clone().unwrap_or_default(),
                }),
            }
        }
        options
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
            AppCommand::OpenWebUi { id } => self.open_web_ui_impl(&id),
            AppCommand::CheckPort { port } => self.check_port_impl(port),
            AppCommand::RefreshPorts => self.state_events(),
        }
    }

    /// Periodic maintenance tick: reap exited processes, report download
    /// progress, and finalize pending managed installs. Returns no events when
    /// nothing changed.
    pub fn tick(&mut self) -> Vec<AppEvent> {
        let mut events = Vec::new();
        let exits = self.processes.poll(&self.db);
        let mut state_changed = false;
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
        let mut pending_result: Option<Result<Result<ServiceInstance, String>, ()>> = None;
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
                Ok(Ok(instance)) => {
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
        instance.updated_at = now_rfc3339();
        self.db.services().upsert(&instance)?;
        Ok(())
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
            let _ = tx.send(result.map_err(|error| error.to_string()));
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
            Ok(state) => vec![AppEvent::StateUpdated(state)],
            Err(error) => error_event(format!("Failed to refresh state: {error}")),
        }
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
