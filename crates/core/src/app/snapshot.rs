use std::collections::{HashMap, HashSet};
use std::path::Path;

use devora_domain::{
    RuntimeInstallation, RuntimeType, ServiceInstance, ServiceStatus, ServiceType,
};
use devora_project_manager as project_mgr;
use devora_runtime_manager as runtime_mgr;
use devora_service_manager::platform_key;

use super::{same_path, AppCore, CLOSE_TO_TRAY_SETTING_KEY};
use crate::{
    local_domain, AppState, CoreError, DetectedRuntimeView, DetectedServiceView, ManagedOptionView,
    PortRowView, ProjectRuntimeView, ProjectServiceView, ProjectView, RuntimeManagedOptionView,
    RuntimeView, ServiceView,
};

impl AppCore {
    /// Build the current state snapshot from the actual registry and OS.
    pub fn snapshot(&self) -> Result<AppState, CoreError> {
        let services = self.db.services().list()?;
        let active_records = self.db.processes().find_active()?;
        let mut pid_by_owner = HashMap::new();
        for record in &active_records {
            if record.owner_type == "service" {
                pid_by_owner.insert(record.owner_id.as_str(), record.pid);
            }
        }

        let mut service_views = Vec::with_capacity(services.len());
        let mut port_rows = Vec::new();
        let auto_start_ids: HashSet<String> =
            self.db.services().auto_start_ids()?.into_iter().collect();
        for service in &services {
            let pid = pid_by_owner.get(service.id.as_str()).copied();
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

            let can_reload = pid.is_some()
                && service.status == ServiceStatus::Running
                && adapter
                    .and_then(|adapter| adapter.reload_command(service))
                    .is_some();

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
                can_reload,
                auto_start: auto_start_ids.contains(&service.id),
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

        let registered_runtimes = self.db.runtimes().list()?;
        let runtime_managed_options = self.runtime_managed_options();
        let runtime_views = registered_runtimes
            .iter()
            .map(|runtime| RuntimeView {
                id: runtime.id.clone(),
                runtime_type: runtime.runtime_type,
                name: runtime.name(),
                version: runtime.version.clone(),
                source: runtime.source,
                executable_path: runtime.executable_path.clone(),
                install_dir: runtime.install_dir.clone().unwrap_or_default(),
                os: runtime.os.clone(),
                arch: runtime.arch.clone(),
                is_default: runtime.is_default,
                validation_status: runtime.validation_status,
                last_validated_at: runtime.last_validated_at.clone().unwrap_or_default(),
                available_update: available_runtime_update(runtime, &runtime_managed_options),
            })
            .collect();
        let detected_runtimes = self
            .detected_runtimes
            .iter()
            .map(|detected| DetectedRuntimeView {
                runtime_type: detected.runtime_type,
                name: detected.name.clone(),
                version: detected.version.clone(),
                executable_path: detected.executable_path.to_string_lossy().to_string(),
                install_dir: detected
                    .install_dir
                    .as_ref()
                    .map(|dir| dir.to_string_lossy().to_string())
                    .unwrap_or_default(),
                source_hint: detected.source_hint.clone(),
                available_binaries: detected.available_binaries.join(", "),
                registered: registered_runtimes.iter().any(|runtime| {
                    runtime.runtime_type == detected.runtime_type
                        && same_path(&runtime.executable_path, &detected.executable_path)
                }),
            })
            .collect();
        let external_editor = self
            .db
            .settings()
            .get(project_mgr::DEFAULT_EDITOR_SETTING_KEY)?
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| project_mgr::DEFAULT_EDITOR.to_string());
        let close_to_tray = self
            .db
            .settings()
            .get(CLOSE_TO_TRAY_SETTING_KEY)?
            .map(|value| {
                let value = value.trim();
                !value.eq_ignore_ascii_case("false") && value != "0"
            })
            .unwrap_or(true);

        let local_domains = self.db.projects().list_local_domains()?;
        let domain_names: Vec<String> = local_domains
            .iter()
            .map(|(_, domain)| domain.clone())
            .collect();
        let hosts_preview = local_domain::hosts_block(&domain_names);
        let projects = self.project_views(&registered_runtimes, &services, local_domains)?;
        let certs = local_domain::certificate_info(&self.dirs);
        let trust_command = local_domain::trust_command(&self.platform, &certs.ca_cert_path);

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
            external_editor,
            close_to_tray,
            hosts_file: devora_platform::hosts_file_path()
                .to_string_lossy()
                .to_string(),
            hosts_preview,
            certificates_dir: certs.dir.to_string_lossy().to_string(),
            ca_cert_path: certs.ca_cert_path.to_string_lossy().to_string(),
            server_cert_path: certs.server_cert_path.to_string_lossy().to_string(),
            ca_ready: certs.ca_ready,
            trust_command,
            os_autostart: devora_platform::autostart::is_enabled(),
            os_autostart_location: devora_platform::autostart::location_label(),
            services: service_views,
            detected_services,
            managed_options,
            port_rows,
            runtimes: runtime_views,
            detected_runtimes,
            runtime_managed_options,
            projects,
        })
    }

    fn project_views(
        &self,
        runtimes: &[RuntimeInstallation],
        services: &[ServiceInstance],
        local_domains: Vec<(String, String)>,
    ) -> Result<Vec<ProjectView>, CoreError> {
        let repository = self.db.projects();
        let projects = repository.list()?;
        if projects.is_empty() {
            return Ok(Vec::new());
        }

        let runtime_by_id: HashMap<_, _> = runtimes.iter().map(|rt| (rt.id.as_str(), rt)).collect();
        let service_by_id: HashMap<_, _> =
            services.iter().map(|svc| (svc.id.as_str(), svc)).collect();
        let mut domains_by_project: HashMap<_, _> = local_domains.into_iter().collect();
        let mut pins_by_project: HashMap<String, Vec<ProjectRuntimeView>> = HashMap::new();
        let mut links_by_project: HashMap<String, Vec<ProjectServiceView>> = HashMap::new();

        for pin in repository.list_all_runtime_pins()? {
            if let Some(runtime) = runtime_by_id.get(pin.runtime_installation_id.as_str()) {
                pins_by_project
                    .entry(pin.project_id)
                    .or_default()
                    .push(ProjectRuntimeView {
                        runtime_type: pin.runtime_type,
                        runtime_installation_id: pin.runtime_installation_id,
                        label: runtime.name(),
                        version: runtime.version.clone(),
                    });
            }
        }
        for link in repository.list_all_service_links()? {
            if let Some(service) = service_by_id.get(link.service_instance_id.as_str()) {
                links_by_project
                    .entry(link.project_id)
                    .or_default()
                    .push(ProjectServiceView {
                        service_instance_id: link.service_instance_id,
                        name: service.name.clone(),
                        service_type: service.service_type,
                        status: service.status,
                    });
            }
        }

        Ok(projects
            .into_iter()
            .map(|project| {
                let has_devora_config =
                    project_mgr::project_config_path(Path::new(&project.path)).is_file();
                ProjectView {
                    local_domain: domains_by_project.remove(&project.id).unwrap_or_default(),
                    pinned_runtimes: pins_by_project.remove(&project.id).unwrap_or_default(),
                    linked_services: links_by_project.remove(&project.id).unwrap_or_default(),
                    id: project.id,
                    name: project.name,
                    path: project.path,
                    last_opened_at: project.last_opened_at.unwrap_or_default(),
                    has_devora_config,
                }
            })
            .collect())
    }

    fn runtime_managed_options(&self) -> Vec<RuntimeManagedOptionView> {
        let mut options = Vec::new();
        let key = runtime_mgr::platform_key(&self.platform);
        for manifest in self.runtimes.manifests() {
            let Some(runtime_type) = RuntimeType::parse(&manifest.id) else {
                continue;
            };
            let manifest_note = manifest.managed_install_note.clone().unwrap_or_default();
            if manifest.versions.is_empty() {
                options.push(RuntimeManagedOptionView {
                    runtime_type,
                    name: manifest.name.clone(),
                    version: String::new(),
                    size_bytes: None,
                    available: false,
                    note: manifest_note,
                });
                continue;
            }
            for version in &manifest.versions {
                match version.artifacts.get(&key) {
                    Some(artifact) => options.push(RuntimeManagedOptionView {
                        runtime_type,
                        name: manifest.name.clone(),
                        version: version.version.clone(),
                        size_bytes: artifact.size_bytes,
                        available: true,
                        note: manifest_note.clone(),
                    }),
                    None => {
                        let platform_note =
                            format!("No managed package is available for platform {key}.");
                        let note = if manifest_note.is_empty() {
                            platform_note
                        } else {
                            format!("{platform_note} {manifest_note}")
                        };
                        options.push(RuntimeManagedOptionView {
                            runtime_type,
                            name: manifest.name.clone(),
                            version: version.version.clone(),
                            size_bytes: None,
                            available: false,
                            note,
                        });
                    }
                }
            }
        }
        options
    }

    fn managed_options(&self) -> Vec<ManagedOptionView> {
        let mut options = Vec::new();
        let key = platform_key(&self.platform);
        for manifest in self.services.manifests() {
            let Some(service_type) = ServiceType::parse(&manifest.id) else {
                continue;
            };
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
                    None => {
                        let platform_note =
                            format!("No managed package is available for platform {key}.");
                        let note = match manifest.managed_install_note.clone() {
                            Some(note) if !note.is_empty() => format!("{platform_note} {note}"),
                            _ => platform_note,
                        };
                        options.push(ManagedOptionView {
                            service_type,
                            name: manifest.name.clone(),
                            version: version.version.clone(),
                            size_bytes: None,
                            available: false,
                            note,
                        })
                    }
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
}

fn available_runtime_update(
    runtime: &RuntimeInstallation,
    options: &[RuntimeManagedOptionView],
) -> String {
    // The catalog lists versions in manifest order, with the latest first.
    options
        .iter()
        .find(|option| option.runtime_type == runtime.runtime_type)
        .filter(|latest| {
            latest.available && runtime_mgr::is_newer_version(&latest.version, &runtime.version)
        })
        .map(|latest| latest.version.clone())
        .unwrap_or_default()
}
