use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use devora_domain::{
    InstallSource, RuntimeInstallation, RuntimeType, ServiceInstance, ServiceStatus, ServiceType,
    ValidationStatus,
};
use devora_project_manager as project_mgr;
use devora_runtime_manager as runtime_mgr;
use devora_service_manager::platform_key;

use super::{same_path, AppCore, CLOSE_TO_TRAY_SETTING_KEY, DARK_APPEARANCE_SETTING_KEY};
use crate::{
    local_domain, AppState, CoreError, DetectedRuntimeView, DetectedServiceView, ManagedOptionView,
    PortRowView, ProjectRuntimeView, ProjectServiceView, ProjectView, RuntimeManagedOptionView,
    RuntimeView, ServiceView, UnifiedAvailableVersionView, UnifiedCatalogItemView,
    UnifiedDetectedItemView, UnifiedServiceGroupView, UnifiedVersionView,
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
                    service_id: service.id.clone(),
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
                is_active: service.is_active,
            });
        }

        let detected_services: Vec<DetectedServiceView> = self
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
        let runtime_views: Vec<RuntimeView> = registered_runtimes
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
        let detected_runtimes: Vec<DetectedRuntimeView> = self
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

        let dark_appearance = self
            .db
            .settings()
            .get(DARK_APPEARANCE_SETTING_KEY)?
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"));

        let local_domains = self.db.projects().list_local_domains()?;
        let domain_names: Vec<String> = local_domains
            .iter()
            .map(|(_, domain)| domain.clone())
            .collect();
        let hosts_preview = local_domain::hosts_block(&domain_names);
        let projects = self.project_views(&registered_runtimes, &services, local_domains)?;
        let certs = local_domain::certificate_info(&self.dirs);
        let trust_command = local_domain::trust_command(&self.platform, &certs.ca_cert_path);

        let unified_services = build_unified_services(
            &service_views,
            &runtime_views,
            &managed_options,
            &runtime_managed_options,
        );
        let unified_catalog = build_unified_catalog(
            &managed_options,
            &runtime_managed_options,
            &service_views,
            &runtime_views,
        );
        let unified_detected = build_unified_detected(
            &detected_services,
            &detected_runtimes,
            &service_views,
            &runtime_views,
        );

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
            dark_appearance,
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
            unified_services,
            unified_catalog,
            unified_detected,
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
            let manifest_note = manifest.managed_install_note.clone().unwrap_or_default();
            if manifest.versions.is_empty() {
                options.push(ManagedOptionView {
                    service_type,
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
                    Some(artifact) => options.push(ManagedOptionView {
                        service_type,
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
                        options.push(ManagedOptionView {
                            service_type,
                            name: manifest.name.clone(),
                            version: version.version.clone(),
                            size_bytes: None,
                            available: false,
                            note,
                        })
                    }
                }
            }
        }
        options
    }
}

fn format_size_bytes(size: Option<u64>) -> String {
    match size {
        Some(bytes) if bytes >= 1024 * 1024 => {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        }
        Some(bytes) if bytes >= 1024 => format!("{:.0} KB", bytes as f64 / 1024.0),
        Some(bytes) => format!("{bytes} B"),
        None => String::new(),
    }
}

fn format_ports_summary(ports: &[devora_domain::ServicePort]) -> String {
    if ports.is_empty() {
        return String::new();
    }
    let nums: Vec<String> = ports.iter().map(|p| p.port.to_string()).collect();
    if nums.len() == 1 {
        format!("Port {}", nums[0])
    } else {
        format!("Ports {}", nums.join(", "))
    }
}

fn status_label_and_tone(status: ServiceStatus) -> (&'static str, &'static str) {
    match status {
        ServiceStatus::Running => ("Running", "success"),
        ServiceStatus::Starting => ("Starting", "warning"),
        ServiceStatus::Stopping => ("Stopping", "warning"),
        ServiceStatus::Failed => ("Failed", "danger"),
        ServiceStatus::Stopped => ("Stopped", "neutral"),
        ServiceStatus::Unknown => ("Unknown", "neutral"),
    }
}

fn build_unified_services(
    services: &[ServiceView],
    runtimes: &[RuntimeView],
    managed_options: &[ManagedOptionView],
    runtime_managed_options: &[RuntimeManagedOptionView],
) -> Vec<UnifiedServiceGroupView> {
    let mut groups = Vec::new();

    // 1. Daemon service groups
    let mut daemons_by_type: BTreeMap<&'static str, Vec<&ServiceView>> = BTreeMap::new();
    for svc in services {
        daemons_by_type
            .entry(svc.service_type.as_str())
            .or_default()
            .push(svc);
    }

    for (_type_key, mut instances) in daemons_by_type {
        let Some(first) = instances.first().copied() else {
            continue;
        };
        let service_type = first.service_type;
        // Sort active first, then running, then newest version string descending.
        instances.sort_by(|a, b| {
            b.is_active
                .cmp(&a.is_active)
                .then_with(|| {
                    (b.status == ServiceStatus::Running).cmp(&(a.status == ServiceStatus::Running))
                })
                .then_with(|| b.version.cmp(&a.version))
                .then_with(|| a.id.cmp(&b.id))
        });

        let active = instances
            .iter()
            .copied()
            .find(|s| s.is_active)
            .or_else(|| {
                instances
                    .iter()
                    .copied()
                    .find(|s| s.status == ServiceStatus::Running)
            })
            .unwrap_or(first);

        let ports_summary = format_ports_summary(&active.ports);
        let meta_subtitle = if ports_summary.is_empty() {
            service_type.category_label().to_string()
        } else {
            format!("{} · {}", service_type.category_label(), ports_summary)
        };
        let (status_label, status_tone) = status_label_and_tone(active.status);
        let source_summary = match active.source {
            InstallSource::Managed => "Managed".to_string(),
            InstallSource::External => "External".to_string(),
        };

        let installed_versions: HashSet<&str> = instances
            .iter()
            .map(|s| s.version.trim_start_matches('v'))
            .collect();

        let versions: Vec<UnifiedVersionView> = instances
            .iter()
            .map(|svc| {
                let p1 = svc.ports.first();
                let p2 = svc.ports.get(1);
                let is_active_row = svc.id == active.id;
                UnifiedVersionView {
                    id: svc.id.clone(),
                    kind: "daemon".to_string(),
                    type_id: service_type.as_str().to_string(),
                    name: svc.name.clone(),
                    version: svc.version.clone(),
                    source: svc.source,
                    is_active: is_active_row,
                    status: svc.status.as_str().to_string(),
                    binary_path: svc.binary_path.clone(),
                    data_dir: svc.data_dir.clone(),
                    install_dir: String::new(),
                    ports_summary: format_ports_summary(&svc.ports),
                    pid: svc.pid,
                    can_start: matches!(
                        svc.status,
                        ServiceStatus::Stopped | ServiceStatus::Failed | ServiceStatus::Unknown
                    ),
                    can_stop: matches!(
                        svc.status,
                        ServiceStatus::Running | ServiceStatus::Starting
                    ),
                    can_restart: svc.status == ServiceStatus::Running,
                    can_reload: svc.can_reload,
                    can_force_stop: svc.status.is_active(),
                    can_edit_ports: !svc.ports.is_empty() && !svc.status.is_active(),
                    can_open_web_ui: !svc.web_ui_url.is_empty()
                        && svc.status == ServiceStatus::Running,
                    can_remove: !svc.status.is_active(),
                    port1_label: p1.map(|p| p.label.clone()).unwrap_or_default(),
                    port1_port: p1.map(|p| p.port).unwrap_or(0),
                    port2_label: p2.map(|p| p.label.clone()).unwrap_or_default(),
                    port2_port: p2.map(|p| p.port).unwrap_or(0),
                    has_port2: p2.is_some(),
                    validation_status: String::new(),
                    validation_label: String::new(),
                }
            })
            .collect();

        let mut is_first_available = true;
        let available_versions: Vec<UnifiedAvailableVersionView> = managed_options
            .iter()
            .filter(|opt| {
                opt.service_type == service_type
                    && opt.available
                    && !opt.version.is_empty()
                    && !installed_versions.contains(opt.version.trim_start_matches('v'))
            })
            .map(|opt| {
                let latest = is_first_available;
                is_first_available = false;
                UnifiedAvailableVersionView {
                    kind: "daemon".to_string(),
                    type_id: service_type.as_str().to_string(),
                    version: opt.version.clone(),
                    size_label: format_size_bytes(opt.size_bytes),
                    is_latest: latest,
                }
            })
            .collect();

        let p1 = active.ports.first();
        let p2 = active.ports.get(1);
        groups.push(UnifiedServiceGroupView {
            group_key: format!("daemon:{}", service_type.as_str()),
            kind: "daemon".to_string(),
            type_id: service_type.as_str().to_string(),
            display_name: service_type.display_name().to_string(),
            category: service_type.category_label().to_string(),
            meta_subtitle,
            active_id: active.id.clone(),
            active_version: active.version.clone(),
            installed_count: versions.len(),
            source_summary,
            status_label: status_label.to_string(),
            status_tone: status_tone.to_string(),
            conflict_summary: active.conflicts.join(" · "),
            connection_uri: active.connection_uri.clone(),
            web_ui_url: active.web_ui_url.clone(),
            auto_start: active.auto_start,
            can_start: matches!(
                active.status,
                ServiceStatus::Stopped | ServiceStatus::Failed | ServiceStatus::Unknown
            ),
            can_stop: matches!(
                active.status,
                ServiceStatus::Running | ServiceStatus::Starting
            ),
            can_edit_ports: !active.ports.is_empty() && !active.status.is_active(),
            port1_label: p1.map(|p| p.label.clone()).unwrap_or_default(),
            port1_port: p1.map(|p| p.port).unwrap_or(0),
            port2_label: p2.map(|p| p.label.clone()).unwrap_or_default(),
            port2_port: p2.map(|p| p.port).unwrap_or(0),
            has_port2: p2.is_some(),
            versions,
            available_versions,
        });
    }

    // 2. Runtime groups
    let mut runtimes_by_type: BTreeMap<&'static str, Vec<&RuntimeView>> = BTreeMap::new();
    for rt in runtimes {
        runtimes_by_type
            .entry(rt.runtime_type.as_str())
            .or_default()
            .push(rt);
    }

    for (_type_key, mut items) in runtimes_by_type {
        let Some(first) = items.first().copied() else {
            continue;
        };
        let runtime_type = first.runtime_type;
        items.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then_with(|| b.version.cmp(&a.version))
                .then_with(|| a.id.cmp(&b.id))
        });

        let active = items
            .iter()
            .copied()
            .find(|r| r.is_default)
            .unwrap_or(first);

        let (status_label, status_tone) = if active.validation_status == ValidationStatus::Invalid {
            ("Invalid", "danger")
        } else if active.is_default {
            ("Default", "accent")
        } else {
            ("Ready", "neutral")
        };

        let source_summary = match active.source {
            InstallSource::Managed => "Managed".to_string(),
            InstallSource::External => "External".to_string(),
        };

        let installed_versions: HashSet<&str> = items
            .iter()
            .map(|r| r.version.trim_start_matches('v'))
            .collect();

        let versions: Vec<UnifiedVersionView> = items
            .iter()
            .map(|rt| {
                let (v_status, v_label) = match rt.validation_status {
                    ValidationStatus::Valid => ("valid", "Valid"),
                    ValidationStatus::Invalid => ("invalid", "Invalid"),
                    ValidationStatus::Unknown => ("unknown", "Unknown"),
                };
                UnifiedVersionView {
                    id: rt.id.clone(),
                    kind: "runtime".to_string(),
                    type_id: runtime_type.as_str().to_string(),
                    name: rt.name.clone(),
                    version: rt.version.clone(),
                    source: rt.source,
                    is_active: rt.is_default,
                    status: if rt.is_default {
                        "default".to_string()
                    } else {
                        "ready".to_string()
                    },
                    binary_path: rt.executable_path.clone(),
                    data_dir: String::new(),
                    install_dir: rt.install_dir.clone(),
                    ports_summary: String::new(),
                    pid: None,
                    can_start: false,
                    can_stop: false,
                    can_restart: false,
                    can_reload: false,
                    can_force_stop: false,
                    can_edit_ports: false,
                    can_open_web_ui: false,
                    can_remove: true,
                    port1_label: String::new(),
                    port1_port: 0,
                    port2_label: String::new(),
                    port2_port: 0,
                    has_port2: false,
                    validation_status: v_status.to_string(),
                    validation_label: v_label.to_string(),
                }
            })
            .collect();

        let mut is_first_available = true;
        let available_versions: Vec<UnifiedAvailableVersionView> = runtime_managed_options
            .iter()
            .filter(|opt| {
                opt.runtime_type == runtime_type
                    && opt.available
                    && !opt.version.is_empty()
                    && !installed_versions.contains(opt.version.trim_start_matches('v'))
            })
            .map(|opt| {
                let latest = is_first_available;
                is_first_available = false;
                UnifiedAvailableVersionView {
                    kind: "runtime".to_string(),
                    type_id: runtime_type.as_str().to_string(),
                    version: opt.version.clone(),
                    size_label: format_size_bytes(opt.size_bytes),
                    is_latest: latest,
                }
            })
            .collect();

        groups.push(UnifiedServiceGroupView {
            group_key: format!("runtime:{}", runtime_type.as_str()),
            kind: "runtime".to_string(),
            type_id: runtime_type.as_str().to_string(),
            display_name: runtime_type.display_name().to_string(),
            category: "Runtime".to_string(),
            meta_subtitle: if active.is_default {
                "Runtime · Default CLI".to_string()
            } else {
                "Runtime · CLI".to_string()
            },
            active_id: active.id.clone(),
            active_version: active.version.clone(),
            installed_count: versions.len(),
            source_summary,
            status_label: status_label.to_string(),
            status_tone: status_tone.to_string(),
            conflict_summary: String::new(),
            connection_uri: String::new(),
            web_ui_url: String::new(),
            auto_start: false,
            can_start: false,
            can_stop: false,
            can_edit_ports: false,
            port1_label: String::new(),
            port1_port: 0,
            port2_label: String::new(),
            port2_port: 0,
            has_port2: false,
            versions,
            available_versions,
        });
    }

    groups
}

fn build_unified_catalog(
    managed_options: &[ManagedOptionView],
    runtime_managed_options: &[RuntimeManagedOptionView],
    services: &[ServiceView],
    runtimes: &[RuntimeView],
) -> Vec<UnifiedCatalogItemView> {
    let mut catalog = Vec::new();

    // Group daemon managed options by ServiceType
    let mut seen_services: Vec<ServiceType> = Vec::new();
    for opt in managed_options {
        if !seen_services.contains(&opt.service_type) {
            seen_services.push(opt.service_type);
        }
    }
    for service_type in seen_services {
        let opts: Vec<&ManagedOptionView> = managed_options
            .iter()
            .filter(|o| o.service_type == service_type)
            .collect();
        let avail_opts: Vec<&ManagedOptionView> =
            opts.iter().copied().filter(|o| o.available).collect();
        let versions: Vec<String> = avail_opts.iter().map(|o| o.version.clone()).collect();
        let version_sizes: Vec<String> = avail_opts
            .iter()
            .map(|o| format_size_bytes(o.size_bytes))
            .collect();
        let existing_versions: Vec<&str> = services
            .iter()
            .filter(|s| s.service_type == service_type)
            .map(|s| s.version.as_str())
            .collect();
        let note = if !existing_versions.is_empty() && !versions.is_empty() {
            format!(
                "v{} loaded · groups under {}",
                existing_versions[0],
                service_type.display_name()
            )
        } else {
            opts.first().map(|o| o.note.clone()).unwrap_or_default()
        };
        let filter_group = match service_type {
            ServiceType::Postgresql | ServiceType::Mysql | ServiceType::Mariadb => "Databases",
            ServiceType::Nginx | ServiceType::Apache => "Web Servers",
            _ => "Tools",
        };
        catalog.push(UnifiedCatalogItemView {
            kind: "daemon".to_string(),
            type_id: service_type.as_str().to_string(),
            display_name: service_type.display_name().to_string(),
            category: service_type.category_label().to_string(),
            filter_group: filter_group.to_string(),
            versions,
            version_sizes,
            available: !avail_opts.is_empty(),
            note,
        });
    }

    // Group runtime managed options by RuntimeType
    let mut seen_runtimes: Vec<RuntimeType> = Vec::new();
    for opt in runtime_managed_options {
        if !seen_runtimes.contains(&opt.runtime_type) {
            seen_runtimes.push(opt.runtime_type);
        }
    }
    for runtime_type in seen_runtimes {
        let opts: Vec<&RuntimeManagedOptionView> = runtime_managed_options
            .iter()
            .filter(|o| o.runtime_type == runtime_type)
            .collect();
        let avail_opts: Vec<&RuntimeManagedOptionView> =
            opts.iter().copied().filter(|o| o.available).collect();
        let versions: Vec<String> = avail_opts.iter().map(|o| o.version.clone()).collect();
        let version_sizes: Vec<String> = avail_opts
            .iter()
            .map(|o| format_size_bytes(o.size_bytes))
            .collect();
        let existing_versions: Vec<&str> = runtimes
            .iter()
            .filter(|r| r.runtime_type == runtime_type)
            .map(|r| r.version.as_str())
            .collect();
        let note = if !existing_versions.is_empty() && !versions.is_empty() {
            format!(
                "v{} loaded · groups under {}",
                existing_versions[0],
                runtime_type.display_name()
            )
        } else {
            opts.first().map(|o| o.note.clone()).unwrap_or_default()
        };
        catalog.push(UnifiedCatalogItemView {
            kind: "runtime".to_string(),
            type_id: runtime_type.as_str().to_string(),
            display_name: runtime_type.display_name().to_string(),
            category: "Runtime".to_string(),
            filter_group: "Runtimes".to_string(),
            versions,
            version_sizes,
            available: !avail_opts.is_empty(),
            note,
        });
    }

    // Sort available items first so users immediately see downloadable releases.
    catalog.sort_by(|a, b| {
        b.available
            .cmp(&a.available)
            .then_with(|| a.display_name.cmp(&b.display_name))
    });
    catalog
}

fn build_unified_detected(
    detected_services: &[DetectedServiceView],
    detected_runtimes: &[DetectedRuntimeView],
    services: &[ServiceView],
    runtimes: &[RuntimeView],
) -> Vec<UnifiedDetectedItemView> {
    let mut out = Vec::with_capacity(detected_services.len() + detected_runtimes.len());
    for item in detected_services {
        let display_name = item.service_type.display_name().to_string();
        let has_group = services.iter().any(|s| s.service_type == item.service_type);
        let action_label = if item.registered {
            "Loaded".to_string()
        } else if has_group {
            format!("Load into {display_name}")
        } else {
            "Load".to_string()
        };
        out.push(UnifiedDetectedItemView {
            kind: "daemon".to_string(),
            type_id: item.service_type.as_str().to_string(),
            display_name,
            version: item.version.clone(),
            source_hint: item.source_hint.clone(),
            binary_path: item.binary_path.clone(),
            registered: item.registered,
            action_label,
        });
    }
    for item in detected_runtimes {
        let display_name = item.runtime_type.display_name().to_string();
        let has_group = runtimes.iter().any(|r| r.runtime_type == item.runtime_type);
        let action_label = if item.registered {
            "Loaded".to_string()
        } else if has_group {
            format!("Load into {display_name}")
        } else {
            "Load".to_string()
        };
        out.push(UnifiedDetectedItemView {
            kind: "runtime".to_string(),
            type_id: item.runtime_type.as_str().to_string(),
            display_name,
            version: item.version.clone(),
            source_hint: item.source_hint.clone(),
            binary_path: item.executable_path.clone(),
            registered: item.registered,
            action_label,
        });
    }
    out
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
