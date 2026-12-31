use devora_config::AppConfig;
use devora_core::{AppCommand, AppCore, AppEvent, CLOSE_TO_TRAY_SETTING_KEY};
use devora_domain::{
    Arch, InstallSource, OsKind, PlatformInfo, PortProtocol, RuntimeInstallation, RuntimeType,
    ServiceInstance, ServicePort, ServiceStatus, ServiceType, ValidationStatus,
};
use devora_platform::paths::AppDirectories;

fn test_platform() -> PlatformInfo {
    PlatformInfo {
        os: OsKind::MacOs,
        os_version: "15.0".to_string(),
        arch: Arch::Aarch64,
    }
}

fn test_core() -> (tempfile::TempDir, AppCore) {
    let temp = tempfile::tempdir().unwrap();
    let dirs = AppDirectories::from_root(temp.path().join("devora"));
    let core = AppCore::initialize(AppConfig::default(), test_platform(), dirs).unwrap();
    (temp, core)
}

fn run_command(core: &mut AppCore, command: AppCommand) -> Vec<AppEvent> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(core.handle_command(command))
}

#[test]
fn initialize_creates_directories_database_and_first_run_metadata() {
    let (_temp, core) = test_core();
    let dirs = core.dirs();

    for dir in dirs.all() {
        assert!(dir.is_dir(), "{} should exist", dir.display());
    }
    assert!(dirs.database_file().is_file());

    let settings = core.database().settings();
    assert!(settings.get("app.first_run_at").unwrap().is_some());
    assert_eq!(
        settings.get("app.version").unwrap(),
        Some(env!("CARGO_PKG_VERSION").to_string())
    );
    assert_eq!(
        settings.get("platform.os").unwrap(),
        Some("macOS".to_string())
    );
    assert_eq!(
        settings.get("platform.arch").unwrap(),
        Some("aarch64".to_string())
    );
}

#[test]
fn initialize_twice_keeps_first_run_timestamp() {
    let temp = tempfile::tempdir().unwrap();
    let dirs = AppDirectories::from_root(temp.path().join("devora"));

    let first = AppCore::initialize(AppConfig::default(), test_platform(), dirs.clone()).unwrap();
    let first_run_at = first
        .database()
        .settings()
        .get("app.first_run_at")
        .unwrap()
        .unwrap();
    drop(first);

    let second = AppCore::initialize(AppConfig::default(), test_platform(), dirs).unwrap();
    let second_run_at = second
        .database()
        .settings()
        .get("app.first_run_at")
        .unwrap()
        .unwrap();
    assert_eq!(first_run_at, second_run_at);
}

#[test]
fn snapshot_reports_platform_paths_and_empty_registry() {
    let (_temp, core) = test_core();
    let state = core.snapshot().unwrap();

    assert_eq!(state.app_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(state.platform.os, OsKind::MacOs);
    assert_eq!(state.platform.arch, Arch::Aarch64);
    assert_eq!(state.service_total, 0);
    assert_eq!(state.service_running, 0);
    assert!(state.database_ready);
    assert_eq!(state.data_dir, core.dirs().data);
    assert_eq!(state.logs_dir, core.dirs().logs);
    assert_eq!(state.config_dir, core.dirs().config);
    assert!(state.services.is_empty());
    assert!(!state.managed_options.is_empty());
    assert!(state
        .managed_options
        .iter()
        .any(|option| option.service_type == ServiceType::Mailpit && option.available));
    assert!(state
        .managed_options
        .iter()
        .any(|option| option.service_type == ServiceType::Postgresql && option.available));
    assert!(state
        .managed_options
        .iter()
        .any(|option| option.service_type == ServiceType::Redis && !option.available));
}

#[test]
fn refresh_dashboard_emits_state_update() {
    let (_temp, mut core) = test_core();
    let events = run_command(&mut core, AppCommand::RefreshDashboard);
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], AppEvent::StateUpdated(_)));
    match &events[0] {
        AppEvent::StateUpdated(state) => assert_eq!(state.service_total, 0),
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn update_setting_persists_and_emits_state() {
    let (_temp, mut core) = test_core();
    let events = run_command(
        &mut core,
        AppCommand::UpdateSetting {
            key: "ui.theme".to_string(),
            value: "dark".to_string(),
        },
    );
    assert!(matches!(events.as_slice(), [AppEvent::StateUpdated(_)]));
    assert_eq!(
        core.database().settings().get("ui.theme").unwrap(),
        Some("dark".to_string())
    );
}

#[test]
fn close_to_tray_defaults_true_and_persists_false() {
    let (_temp, mut core) = test_core();
    assert!(core.snapshot().unwrap().close_to_tray);

    let events = run_command(
        &mut core,
        AppCommand::UpdateSetting {
            key: CLOSE_TO_TRAY_SETTING_KEY.to_string(),
            value: "false".to_string(),
        },
    );
    assert!(matches!(events.as_slice(), [AppEvent::StateUpdated(_)]));
    assert!(!core.snapshot().unwrap().close_to_tray);
}

#[test]
fn update_setting_rejects_empty_key() {
    let (_temp, mut core) = test_core();
    let events = run_command(
        &mut core,
        AppCommand::UpdateSetting {
            key: "   ".to_string(),
            value: "value".to_string(),
        },
    );
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], AppEvent::ErrorOccurred { .. }));
    // Only the first-run metadata keys exist; the whitespace key was not stored.
    assert!(core.database().settings().get("   ").unwrap().is_none());
    assert_eq!(core.database().settings().list_all().unwrap().len(), 4);
}

#[test]
fn opening_missing_folder_reports_error_without_spawning() {
    let (_temp, mut core) = test_core();
    // Remove the logs directory so the platform layer fails before spawning
    // any file manager process.
    std::fs::remove_dir(core.dirs().logs.clone()).unwrap();

    let events = run_command(&mut core, AppCommand::OpenLogsFolder);
    assert_eq!(events.len(), 1);
    match &events[0] {
        AppEvent::ErrorOccurred { message } => {
            assert!(message.contains("logs folder"), "message: {message}");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn tick_is_silent_when_nothing_changed() {
    let (_temp, mut core) = test_core();
    assert!(core.tick().is_empty());
}

#[test]
fn scan_services_emits_state_with_detected_list() {
    let (_temp, mut core) = test_core();
    let events = run_command(&mut core, AppCommand::ScanServices);
    assert!(matches!(events.as_slice(), [AppEvent::StateUpdated(_)]));
    match &events[0] {
        AppEvent::StateUpdated(state) => {
            for detected in &state.detected_services {
                assert!(!detected.binary_path.is_empty());
                assert!(!detected.version.is_empty());
                assert!(!detected.registered);
            }
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn check_port_reports_in_use_then_available() {
    let (_temp, mut core) = test_core();
    // Pick an ephemeral port that is free on both IPv4 (127.0.0.1) and IPv6 (::1),
    // matching `tcp_port_available`'s dual-stack loopback check.
    let (listener, port) = (0..32)
        .find_map(|_| {
            let v4 = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
            let port = v4.local_addr().ok()?.port();
            let v6 = std::net::TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, port)).ok()?;
            drop(v6);
            Some((v4, port))
        })
        .expect("find free dual-stack loopback port");

    let events = run_command(&mut core, AppCommand::CheckPort { port });
    match &events[0] {
        AppEvent::PortChecked {
            available, message, ..
        } => {
            assert!(!available);
            assert!(message.contains("already in use"), "message: {message}");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    drop(listener);

    let events = run_command(&mut core, AppCommand::CheckPort { port });
    match &events[0] {
        AppEvent::PortChecked {
            available, message, ..
        } => {
            assert!(available);
            assert!(message.contains("available"), "message: {message}");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

fn sample_service(id: &str, ports: Vec<ServicePort>) -> ServiceInstance {
    ServiceInstance {
        id: id.to_string(),
        service_type: ServiceType::Mailpit,
        name: "Mailpit Test".to_string(),
        source: InstallSource::External,
        version: "1.34.1".to_string(),
        binary_path: "/opt/homebrew/bin/mailpit".to_string(),
        config_path: None,
        data_dir: None,
        ports,
        status: ServiceStatus::Stopped,
        log_dir: "/tmp/devora-logs".to_string(),
        is_active: true,
        created_at: "2026-12-21T00:00:00.000Z".to_string(),
        updated_at: "2026-12-21T00:00:00.000Z".to_string(),
    }
}

#[test]
fn update_service_ports_validates_and_persists() {
    let (_temp, mut core) = test_core();
    let ports = vec![
        ServicePort::new("SMTP", "127.0.0.1", 1025, PortProtocol::Tcp).unwrap(),
        ServicePort::new("Web UI", "127.0.0.1", 8025, PortProtocol::Tcp).unwrap(),
    ];
    core.database()
        .services()
        .upsert(&sample_service("svc-1", ports))
        .unwrap();

    core.database()
        .services()
        .upsert(&sample_service(
            "svc-2",
            vec![ServicePort::new("SMTP", "127.0.0.1", 2025, PortProtocol::Tcp).unwrap()],
        ))
        .unwrap();

    // Same port for both labels is rejected.
    let events = run_command(
        &mut core,
        AppCommand::UpdateServicePorts {
            id: "svc-1".to_string(),
            port1: 2025,
            port2: Some(2025),
        },
    );
    assert!(matches!(events[0], AppEvent::ErrorOccurred { .. }));

    let events = run_command(
        &mut core,
        AppCommand::UpdateServicePorts {
            id: "svc-1".to_string(),
            port1: 1125,
            port2: Some(8125),
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, AppEvent::NoticeOccurred { .. })));
    let updated = core
        .database()
        .services()
        .find_by_id("svc-1")
        .unwrap()
        .unwrap();
    assert_eq!(updated.ports[0].port, 1125);
    assert_eq!(updated.ports[1].port, 8125);
    let snapshot = last_state(&events).unwrap();
    assert!(snapshot
        .port_rows
        .iter()
        .any(|row| row.service_id == "svc-1" && row.port == 1125));
    assert!(snapshot
        .port_rows
        .iter()
        .any(|row| row.service_id == "svc-2" && row.port == 2025));
}

#[test]
fn start_refuses_port_conflict_before_spawning() {
    let (_temp, mut core) = test_core();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy_port = listener.local_addr().unwrap().port();
    let ports = vec![
        ServicePort::new("SMTP", "127.0.0.1", busy_port, PortProtocol::Tcp).unwrap(),
        ServicePort::new("Web UI", "127.0.0.1", busy_port + 1, PortProtocol::Tcp).unwrap(),
    ];
    core.database()
        .services()
        .upsert(&sample_service("svc-conflict", ports))
        .unwrap();

    let events = run_command(
        &mut core,
        AppCommand::StartService {
            id: "svc-conflict".to_string(),
        },
    );
    match events.first() {
        Some(AppEvent::ErrorOccurred { message }) => {
            assert!(message.contains("Cannot start"), "message: {message}");
            assert!(message.contains("already in use"), "message: {message}");
            assert!(message.contains("PID"), "message: {message}");
        }
        other => panic!("unexpected first event: {other:?}"),
    }
    let service = core
        .database()
        .services()
        .find_by_id("svc-conflict")
        .unwrap()
        .unwrap();
    assert_eq!(service.status, ServiceStatus::Stopped);
    drop(listener);
}

#[test]
fn remove_service_requires_stopped_and_deletes_only_devora_data() {
    let (_temp, mut core) = test_core();
    let ports = vec![
        ServicePort::new("SMTP", "127.0.0.1", 1025, PortProtocol::Tcp).unwrap(),
        ServicePort::new("Web UI", "127.0.0.1", 8025, PortProtocol::Tcp).unwrap(),
    ];
    let mut service = sample_service("svc-remove", ports);
    let data_dir = core
        .dirs()
        .data
        .join("services")
        .join("mailpit")
        .join("svc-remove");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(data_dir.join("mailpit.db"), b"db").unwrap();
    service.data_dir = Some(data_dir.to_string_lossy().to_string());
    core.database().services().upsert(&service).unwrap();

    let events = run_command(
        &mut core,
        AppCommand::RemoveService {
            id: "svc-remove".to_string(),
            delete_data: false,
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, AppEvent::NoticeOccurred { .. })));
    assert!(core
        .database()
        .services()
        .find_by_id("svc-remove")
        .unwrap()
        .is_none());
    assert!(
        data_dir.exists(),
        "data must be kept without explicit consent"
    );
}

fn notice(events: &[AppEvent]) -> Option<&str> {
    events.iter().find_map(|event| match event {
        AppEvent::NoticeOccurred { message } => Some(message.as_str()),
        _ => None,
    })
}

fn error(events: &[AppEvent]) -> Option<&str> {
    events.iter().find_map(|event| match event {
        AppEvent::ErrorOccurred { message } => Some(message.as_str()),
        _ => None,
    })
}

fn last_state(events: &[AppEvent]) -> Option<&devora_core::AppState> {
    events.iter().rev().find_map(|event| match event {
        AppEvent::StateUpdated(state) => Some(state.as_ref()),
        _ => None,
    })
}

#[test]
fn snapshot_reports_runtime_managed_options_for_platform() {
    let (_temp, core) = test_core();
    let state = core.snapshot().unwrap();

    assert!(state.runtimes.is_empty());
    let node_options: Vec<_> = state
        .runtime_managed_options
        .iter()
        .filter(|option| option.runtime_type == RuntimeType::Nodejs)
        .collect();
    assert_eq!(node_options.len(), 2);
    assert!(node_options
        .iter()
        .all(|option| option.available && option.size_bytes.is_some()));
    assert!(node_options
        .iter()
        .any(|option| option.version == "24.24.0"));

    let php_options: Vec<_> = state
        .runtime_managed_options
        .iter()
        .filter(|option| option.runtime_type == RuntimeType::Php)
        .collect();
    assert_eq!(php_options.len(), 2);
    assert!(php_options.iter().all(|option| !option.available));
    assert!(php_options.iter().all(|option| option
        .note
        .contains("No managed package is available for platform macos-aarch64")
        && option.note.contains("Windows")));
}

#[test]
fn scan_runtimes_emits_state_with_detected_list() {
    let (_temp, mut core) = test_core();
    let events = run_command(&mut core, AppCommand::ScanRuntimes);
    assert!(matches!(events.as_slice(), [AppEvent::StateUpdated(_)]));
    match &events[0] {
        AppEvent::StateUpdated(state) => {
            for detected in &state.detected_runtimes {
                assert!(!detected.executable_path.is_empty());
                assert!(!detected.version.is_empty());
                assert!(!detected.registered);
            }
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn refresh_runtimes_emits_state_update() {
    let (_temp, mut core) = test_core();
    let events = run_command(&mut core, AppCommand::RefreshRuntimes);
    assert!(matches!(events.as_slice(), [AppEvent::StateUpdated(_)]));
}

#[cfg(unix)]
fn write_fake_node(dir: &std::path::Path, version: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = bin.join("node");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo v{version}; fi\n"),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[cfg(unix)]
fn write_fake_php(dir: &std::path::Path, version: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = bin.join("php");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nif [ \"$1\" = \"-v\" ]; then echo \"PHP {version} (cli)\"; fi\n"),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[cfg(unix)]
#[test]
fn register_external_runtime_validates_dedupes_and_first_is_default() {
    let (temp, mut core) = test_core();
    let node_a = write_fake_node(&temp.path().join("node-a"), "24.24.0");
    let node_b = write_fake_node(&temp.path().join("node-b"), "22.24.0");
    let php = write_fake_php(&temp.path().join("php"), "8.4.29");

    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Nodejs,
            executable_path: node_a.to_string_lossy().to_string(),
        },
    );
    assert_eq!(notice(&events), Some("Node.js 24.24.0 registered"));
    let state = last_state(&events).expect("state after register");
    assert_eq!(state.runtimes.len(), 1);
    let first = &state.runtimes[0];
    assert_eq!(first.runtime_type, RuntimeType::Nodejs);
    assert_eq!(first.source, InstallSource::External);
    assert_eq!(first.version, "24.24.0");
    assert!(first.is_default);
    assert_eq!(first.validation_status, ValidationStatus::Valid);
    assert!(!first.last_validated_at.is_empty());
    assert_eq!(
        first.install_dir,
        node_a
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_string_lossy()
            .to_string()
    );

    // Same binary again is rejected without creating a duplicate.
    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Nodejs,
            executable_path: node_a.to_string_lossy().to_string(),
        },
    );
    assert!(error(&events).unwrap_or("").contains("already registered"));
    assert_eq!(core.snapshot().unwrap().runtimes.len(), 1);

    // Invalid binary is rejected with a clear error.
    let missing = temp.path().join("missing-node");
    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Nodejs,
            executable_path: missing.to_string_lossy().to_string(),
        },
    );
    assert!(error(&events)
        .unwrap_or("")
        .contains("Invalid runtime binary"));

    // Second Node.js version registers but does not steal the default flag.
    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Nodejs,
            executable_path: node_b.to_string_lossy().to_string(),
        },
    );
    assert_eq!(notice(&events), Some("Node.js 22.24.0 registered"));
    let state = last_state(&events).expect("state after second register");
    assert_eq!(state.runtimes.len(), 2);
    let a = state
        .runtimes
        .iter()
        .find(|runtime| runtime.version == "24.24.0")
        .unwrap();
    let b = state
        .runtimes
        .iter()
        .find(|runtime| runtime.version == "22.24.0")
        .unwrap();
    assert!(a.is_default);
    assert!(!b.is_default);

    // Default is tracked per runtime type: first PHP becomes PHP default.
    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Php,
            executable_path: php.to_string_lossy().to_string(),
        },
    );
    assert_eq!(notice(&events), Some("PHP 8.4.29 registered"));
    let state = last_state(&events).expect("state after php register");
    let php = state
        .runtimes
        .iter()
        .find(|runtime| runtime.runtime_type == RuntimeType::Php)
        .unwrap();
    assert!(php.is_default);
}

#[cfg(unix)]
#[test]
fn set_default_runtime_validates_and_switches_default() {
    let (temp, mut core) = test_core();
    let node_a = write_fake_node(&temp.path().join("node-a"), "24.24.0");
    let node_b = write_fake_node(&temp.path().join("node-b"), "22.24.0");
    for path in [&node_a, &node_b] {
        run_command(
            &mut core,
            AppCommand::RegisterDetectedRuntime {
                runtime_type: RuntimeType::Nodejs,
                executable_path: path.to_string_lossy().to_string(),
            },
        );
    }
    let state = core.snapshot().unwrap();
    let id_a = state
        .runtimes
        .iter()
        .find(|runtime| runtime.version == "24.24.0")
        .unwrap()
        .id
        .clone();
    let id_b = state
        .runtimes
        .iter()
        .find(|runtime| runtime.version == "22.24.0")
        .unwrap()
        .id
        .clone();

    let events = run_command(
        &mut core,
        AppCommand::SetDefaultRuntime { id: id_b.clone() },
    );
    assert_eq!(notice(&events), Some("Default Node.js set to 22.24.0"));
    let state = last_state(&events).expect("state after set default");
    let defaults: Vec<_> = state
        .runtimes
        .iter()
        .filter(|runtime| runtime.runtime_type == RuntimeType::Nodejs && runtime.is_default)
        .collect();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].id, id_b);

    // Unknown id reports a clear error.
    let events = run_command(
        &mut core,
        AppCommand::SetDefaultRuntime {
            id: "node-missing".to_string(),
        },
    );
    assert!(error(&events).unwrap_or("").contains("was not found"));

    // A runtime whose binary disappeared cannot become default; its status is
    // marked Invalid and the existing default is preserved.
    std::fs::remove_file(&node_a).unwrap();
    let events = run_command(
        &mut core,
        AppCommand::SetDefaultRuntime { id: id_a.clone() },
    );
    let message = error(&events).expect("expected validation error");
    assert!(
        message.contains("Cannot set Node.js 24.24.0 as default"),
        "message: {message}"
    );
    let state = core.snapshot().unwrap();
    let a = state
        .runtimes
        .iter()
        .find(|runtime| runtime.id == id_a)
        .unwrap();
    assert_eq!(a.validation_status, ValidationStatus::Invalid);
    assert!(!a.is_default);
    let b = state
        .runtimes
        .iter()
        .find(|runtime| runtime.id == id_b)
        .unwrap();
    assert!(b.is_default);
}

#[cfg(unix)]
#[test]
fn remove_runtime_requires_confirmation_and_respects_managed_boundaries() {
    let (temp, mut core) = test_core();
    let external = write_fake_node(&temp.path().join("external-node"), "24.24.0");
    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Nodejs,
            executable_path: external.to_string_lossy().to_string(),
        },
    );
    let external_id = last_state(&events).unwrap().runtimes[0].id.clone();

    // Without explicit confirmation nothing is deleted.
    let events = run_command(
        &mut core,
        AppCommand::RemoveRuntime {
            id: external_id.clone(),
            confirmed: false,
        },
    );
    assert!(error(&events)
        .unwrap_or("")
        .contains("explicit confirmation"));
    assert_eq!(core.snapshot().unwrap().runtimes.len(), 1);

    // Confirmed removal deletes the record but leaves external binaries alone.
    let events = run_command(
        &mut core,
        AppCommand::RemoveRuntime {
            id: external_id.clone(),
            confirmed: true,
        },
    );
    assert_eq!(notice(&events), Some("Node.js 24.24.0 removed"));
    assert!(external.is_file(), "external binary must not be deleted");
    assert!(core.snapshot().unwrap().runtimes.is_empty());

    // Managed runtime under Devora's runtimes directory is removed with its files.
    let managed_dir = core.dirs().runtimes.join("nodejs").join("22.24.0");
    let managed_bin = managed_dir.join("bin").join("node");
    std::fs::create_dir_all(managed_bin.parent().unwrap()).unwrap();
    std::fs::write(&managed_bin, b"#!/bin/sh\necho v22.24.0\n").unwrap();
    core.database()
        .runtimes()
        .upsert(&RuntimeInstallation {
            id: "node-mgd-inside".to_string(),
            runtime_type: RuntimeType::Nodejs,
            version: "22.24.0".to_string(),
            source: InstallSource::Managed,
            executable_path: managed_bin.to_string_lossy().to_string(),
            install_dir: Some(managed_dir.to_string_lossy().to_string()),
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            is_default: true,
            validation_status: ValidationStatus::Valid,
            last_validated_at: None,
            created_at: "2026-12-21T00:00:00.000Z".to_string(),
            updated_at: "2026-12-21T00:00:00.000Z".to_string(),
        })
        .unwrap();
    let events = run_command(
        &mut core,
        AppCommand::RemoveRuntime {
            id: "node-mgd-inside".to_string(),
            confirmed: true,
        },
    );
    assert_eq!(notice(&events), Some("Node.js 22.24.0 removed"));
    assert!(!managed_dir.exists(), "managed directory should be deleted");

    // Managed directory outside Devora's runtimes directory is left untouched.
    let outside_dir = temp.path().join("outside-managed");
    let outside_bin = outside_dir.join("bin").join("node");
    std::fs::create_dir_all(outside_bin.parent().unwrap()).unwrap();
    std::fs::write(&outside_bin, b"#!/bin/sh\necho v20.0.0\n").unwrap();
    core.database()
        .runtimes()
        .upsert(&RuntimeInstallation {
            id: "node-mgd-outside".to_string(),
            runtime_type: RuntimeType::Nodejs,
            version: "20.0.0".to_string(),
            source: InstallSource::Managed,
            executable_path: outside_bin.to_string_lossy().to_string(),
            install_dir: Some(outside_dir.to_string_lossy().to_string()),
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            is_default: false,
            validation_status: ValidationStatus::Valid,
            last_validated_at: None,
            created_at: "2026-12-21T00:00:00.000Z".to_string(),
            updated_at: "2026-12-21T00:00:00.000Z".to_string(),
        })
        .unwrap();
    let events = run_command(
        &mut core,
        AppCommand::RemoveRuntime {
            id: "node-mgd-outside".to_string(),
            confirmed: true,
        },
    );
    assert!(notice(&events).unwrap_or("").contains("removed"));
    assert!(
        events.iter().any(|event| matches!(
            event,
            AppEvent::NoticeOccurred { message } if message.contains("left untouched")
        )),
        "expected outside-directory note: {events:?}"
    );
    assert!(outside_dir.exists(), "outside directory must be kept");
}

#[cfg(unix)]
#[test]
fn remove_runtime_refuses_while_service_is_using_it() {
    let (_temp, mut core) = test_core();
    let managed_dir = core.dirs().runtimes.join("nodejs").join("24.24.0");
    let managed_bin = managed_dir.join("bin").join("node");
    std::fs::create_dir_all(managed_bin.parent().unwrap()).unwrap();
    std::fs::write(&managed_bin, b"#!/bin/sh\necho v24.24.0\n").unwrap();
    core.database()
        .runtimes()
        .upsert(&RuntimeInstallation {
            id: "node-mgd-busy".to_string(),
            runtime_type: RuntimeType::Nodejs,
            version: "24.24.0".to_string(),
            source: InstallSource::Managed,
            executable_path: managed_bin.to_string_lossy().to_string(),
            install_dir: Some(managed_dir.to_string_lossy().to_string()),
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            is_default: true,
            validation_status: ValidationStatus::Valid,
            last_validated_at: None,
            created_at: "2026-12-21T00:00:00.000Z".to_string(),
            updated_at: "2026-12-21T00:00:00.000Z".to_string(),
        })
        .unwrap();

    let mut service = sample_service("svc-using-runtime", Vec::new());
    service.binary_path = managed_dir
        .join("bin")
        .join("nginx")
        .to_string_lossy()
        .to_string();
    service.status = ServiceStatus::Running;
    core.database().services().upsert(&service).unwrap();

    let events = run_command(
        &mut core,
        AppCommand::RemoveRuntime {
            id: "node-mgd-busy".to_string(),
            confirmed: true,
        },
    );
    let message = error(&events).expect("expected refusal");
    assert!(message.contains("Cannot remove"), "message: {message}");
    assert!(
        message.contains("Stop the service first"),
        "message: {message}"
    );
    assert_eq!(core.snapshot().unwrap().runtimes.len(), 1);
    assert!(managed_dir.exists());
}

#[test]
fn install_managed_runtime_and_service_report_unavailable_manifests() {
    let (_temp, mut core) = test_core();

    // PHP managed install is Windows-only; on macOS the platform artifact is
    // missing and the attempt is rejected before any download starts.
    let events = run_command(
        &mut core,
        AppCommand::InstallManagedRuntime {
            runtime_type: RuntimeType::Php,
            version: String::new(),
        },
    );
    let message = error(&events).expect("expected unavailable error");
    assert!(
        message.contains("No managed package is available for platform macos-aarch64"),
        "message: {message}"
    );

    // Unknown Node.js version is rejected before starting any download.
    let events = run_command(
        &mut core,
        AppCommand::InstallManagedRuntime {
            runtime_type: RuntimeType::Nodejs,
            version: "0.0.1".to_string(),
        },
    );
    assert!(error(&events)
        .unwrap_or("")
        .contains("Version 0.0.1 not found in manifest"));

    // Nginx has a manifest but no artifact for macOS.
    let events = run_command(
        &mut core,
        AppCommand::InstallManagedService {
            service_type: ServiceType::Nginx,
            version: String::new(),
        },
    );
    assert!(error(&events)
        .unwrap_or("")
        .contains("No managed package is available for platform macos-aarch64"));

    // MySQL/MariaDB managed installs are intentionally not offered in Tahap 2.
    for (service_type, name) in [
        (ServiceType::Mysql, "MySQL"),
        (ServiceType::Mariadb, "MariaDB"),
    ] {
        let events = run_command(
            &mut core,
            AppCommand::InstallManagedService {
                service_type,
                version: String::new(),
            },
        );
        let message = error(&events).expect("expected unavailable error");
        assert!(
            message.contains(&format!("Managed install is not available for {name}")),
            "message: {message}"
        );
    }
}

#[test]
fn reload_service_reports_missing_and_stopped_instances() {
    let (_temp, mut core) = test_core();
    let events = run_command(
        &mut core,
        AppCommand::ReloadService {
            id: "missing".to_string(),
        },
    );
    assert!(error(&events).unwrap_or("").contains("was not found"));

    let ports = vec![ServicePort::new("HTTP", "127.0.0.1", 8080, PortProtocol::Tcp).unwrap()];
    let mut service = sample_service("svc-nginx-stopped", ports);
    service.service_type = ServiceType::Nginx;
    service.name = "Nginx Test".to_string();
    core.database().services().upsert(&service).unwrap();
    let state = core.snapshot().unwrap();
    let view = state
        .services
        .iter()
        .find(|view| view.id == "svc-nginx-stopped")
        .unwrap();
    assert!(!view.can_reload, "stopped service must not be reloadable");

    let events = run_command(
        &mut core,
        AppCommand::ReloadService {
            id: "svc-nginx-stopped".to_string(),
        },
    );
    assert!(error(&events).unwrap_or("").contains("is not running"));
}

#[cfg(unix)]
#[test]
fn runtime_reconciliation_marks_missing_binary_invalid_on_startup() {
    let temp = tempfile::tempdir().unwrap();
    let dirs = AppDirectories::from_root(temp.path().join("devora"));
    let node = write_fake_node(&temp.path().join("node"), "24.24.0");
    {
        let mut core =
            AppCore::initialize(AppConfig::default(), test_platform(), dirs.clone()).unwrap();
        let events = run_command(
            &mut core,
            AppCommand::RegisterDetectedRuntime {
                runtime_type: RuntimeType::Nodejs,
                executable_path: node.to_string_lossy().to_string(),
            },
        );
        assert!(notice(&events).is_some(), "register failed: {events:?}");
    }
    std::fs::remove_file(&node).unwrap();

    let core = AppCore::initialize(AppConfig::default(), test_platform(), dirs).unwrap();
    let state = core.snapshot().unwrap();
    assert_eq!(state.runtimes.len(), 1);
    assert_eq!(
        state.runtimes[0].validation_status,
        ValidationStatus::Invalid
    );
    assert!(state.runtimes[0].is_default);
}

#[test]
fn export_and_import_config_commands_roundtrip_settings() {
    let (temp, mut core) = test_core();
    let export_path = temp.path().join("backup").join("devora-config.json");

    let events = run_command(
        &mut core,
        AppCommand::UpdateSetting {
            key: "external_editor".to_string(),
            value: "zed".to_string(),
        },
    );
    assert!(matches!(events.as_slice(), [AppEvent::StateUpdated(_)]));

    let events = run_command(
        &mut core,
        AppCommand::ExportConfig {
            path: export_path.to_string_lossy().to_string(),
        },
    );
    assert!(notice(&events)
        .unwrap_or("")
        .contains("Exported configuration"));
    assert!(export_path.is_file());

    let events = run_command(&mut core, AppCommand::ResetSettings { confirmed: true });
    assert!(notice(&events).is_some());
    assert_eq!(core.snapshot().unwrap().external_editor, "code");

    let events = run_command(
        &mut core,
        AppCommand::ImportConfig {
            path: export_path.to_string_lossy().to_string(),
        },
    );
    assert!(notice(&events)
        .unwrap_or("")
        .contains("Imported 1 settings"));
    assert_eq!(core.snapshot().unwrap().external_editor, "zed");
}

#[test]
fn reset_settings_requires_confirmation_and_keeps_registry() {
    let (_temp, mut core) = test_core();
    let first_run = core
        .database()
        .settings()
        .get("app.first_run_at")
        .unwrap()
        .unwrap();
    run_command(
        &mut core,
        AppCommand::UpdateSetting {
            key: "external_editor".to_string(),
            value: "nvim".to_string(),
        },
    );
    core.database()
        .services()
        .upsert(&sample_service("svc-keep", vec![]))
        .unwrap();

    let events = run_command(&mut core, AppCommand::ResetSettings { confirmed: false });
    assert!(error(&events).unwrap_or("").contains("confirmation"));
    assert_eq!(core.snapshot().unwrap().external_editor, "nvim");

    let events = run_command(&mut core, AppCommand::ResetSettings { confirmed: true });
    assert!(notice(&events).is_some());
    let state = core.snapshot().unwrap();
    assert_eq!(state.external_editor, "code");
    assert_eq!(state.services.len(), 1);
    assert_eq!(
        core.database()
            .settings()
            .get("app.first_run_at")
            .unwrap()
            .as_deref(),
        Some(first_run.as_str())
    );
}

#[test]
fn snapshot_keeps_project_relationships_separate_and_ordered() {
    let (temp, core) = test_core();
    let db = core.database();
    let projects = db.projects();
    let timestamp = "2026-12-21T00:00:00.000Z";
    for id in ["alpha", "beta", "empty"] {
        projects
            .upsert(&devora_domain::Project {
                id: id.into(),
                name: id.into(),
                path: temp.path().join(id).to_string_lossy().into_owned(),
                last_opened_at: None,
                created_at: timestamp.into(),
                updated_at: timestamp.into(),
            })
            .unwrap();
    }

    for (id, runtime_type, version) in [
        ("node", RuntimeType::Nodejs, "22.24.0"),
        ("php", RuntimeType::Php, "8.3.0"),
    ] {
        db.runtimes()
            .upsert(&RuntimeInstallation {
                id: id.into(),
                runtime_type,
                version: version.into(),
                source: InstallSource::External,
                executable_path: temp.path().join(id).to_string_lossy().into_owned(),
                install_dir: None,
                os: "macos".into(),
                arch: "aarch64".into(),
                is_default: false,
                validation_status: ValidationStatus::Unknown,
                last_validated_at: None,
                created_at: timestamp.into(),
                updated_at: timestamp.into(),
            })
            .unwrap();
    }
    for id in ["svc-a", "svc-z"] {
        db.services().upsert(&sample_service(id, vec![])).unwrap();
    }
    projects
        .pin_runtime("alpha", RuntimeType::Php, "php")
        .unwrap();
    projects
        .pin_runtime("alpha", RuntimeType::Nodejs, "node")
        .unwrap();
    projects
        .pin_runtime("beta", RuntimeType::Php, "php")
        .unwrap();
    projects.link_service("alpha", "svc-z").unwrap();
    projects.link_service("alpha", "svc-a").unwrap();
    projects.link_service("beta", "svc-z").unwrap();
    projects
        .set_local_domain("alpha", Some("zeta.test"))
        .unwrap();
    projects
        .set_local_domain("beta", Some("alpha.test"))
        .unwrap();

    let state = core.snapshot().unwrap();
    let project = |id| {
        state
            .projects
            .iter()
            .find(|project| project.id == id)
            .unwrap()
    };
    let pins = |id| {
        project(id)
            .pinned_runtimes
            .iter()
            .map(|pin| pin.runtime_installation_id.as_str())
            .collect::<Vec<_>>()
    };
    let links = |id| {
        project(id)
            .linked_services
            .iter()
            .map(|link| link.service_instance_id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(pins("alpha"), ["node", "php"]);
    assert_eq!(pins("beta"), ["php"]);
    assert!(pins("empty").is_empty());
    assert_eq!(links("alpha"), ["svc-a", "svc-z"]);
    assert_eq!(links("beta"), ["svc-z"]);
    assert!(links("empty").is_empty());
    assert_eq!(project("alpha").local_domain, "zeta.test");
    assert_eq!(project("beta").local_domain, "alpha.test");
    assert!(project("empty").local_domain.is_empty());
    assert!(state
        .hosts_preview
        .contains("127.0.0.1 alpha.test\n127.0.0.1 zeta.test"));
    let runtime_update = |id| {
        state
            .runtimes
            .iter()
            .find(|runtime| runtime.id == id)
            .unwrap()
            .available_update
            .as_str()
    };
    assert_eq!(runtime_update("node"), "24.24.0");
    assert_eq!(runtime_update("php"), "");
}

#[test]
fn project_local_domain_validates_and_updates_hosts_preview() {
    let (temp, mut core) = test_core();
    let project_dir = temp.path().join("my-app");
    std::fs::create_dir_all(&project_dir).unwrap();
    let events = run_command(
        &mut core,
        AppCommand::RegisterProject {
            name: Some("My App".to_string()),
            path: project_dir.to_string_lossy().to_string(),
        },
    );
    let project_id = match last_state(&events) {
        Some(state) => state.projects[0].id.clone(),
        None => panic!("expected state after register: {events:?}"),
    };

    let events = run_command(
        &mut core,
        AppCommand::SetProjectLocalDomain {
            id: project_id.clone(),
            domain: "MyApp.test".to_string(),
        },
    );
    assert!(notice(&events).unwrap_or("").contains("myapp.test"));
    let state = core.snapshot().unwrap();
    assert_eq!(state.projects[0].local_domain, "myapp.test");
    assert!(state.hosts_preview.contains("127.0.0.1 myapp.test"));

    let events = run_command(
        &mut core,
        AppCommand::SetProjectLocalDomain {
            id: project_id.clone(),
            domain: "example.com".to_string(),
        },
    );
    assert!(error(&events).is_some());

    let events = run_command(
        &mut core,
        AppCommand::SetProjectLocalDomain {
            id: project_id,
            domain: String::new(),
        },
    );
    assert!(notice(&events).unwrap_or("").contains("Cleared"));
    assert_eq!(core.snapshot().unwrap().projects[0].local_domain, "");
}

#[test]
fn service_auto_start_is_opt_in_and_persists() {
    let (_temp, mut core) = test_core();
    core.database()
        .services()
        .upsert(&sample_service("svc-auto", vec![]))
        .unwrap();
    let state = core.snapshot().unwrap();
    assert!(!state.services[0].auto_start);

    let events = run_command(
        &mut core,
        AppCommand::SetServiceAutoStart {
            id: "svc-auto".to_string(),
            enabled: true,
        },
    );
    assert!(notice(&events).is_some());
    assert!(core.snapshot().unwrap().services[0].auto_start);

    run_command(
        &mut core,
        AppCommand::SetServiceAutoStart {
            id: "svc-auto".to_string(),
            enabled: false,
        },
    );
    assert!(!core.snapshot().unwrap().services[0].auto_start);
}

#[cfg(unix)]
#[test]
fn snapshot_reports_available_runtime_update_from_manifest() {
    let (temp, mut core) = test_core();
    let node = write_fake_node(&temp.path().join("node"), "22.0.0");
    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Nodejs,
            executable_path: node.to_string_lossy().to_string(),
        },
    );
    assert!(notice(&events).is_some(), "register failed: {events:?}");
    let state = core.snapshot().unwrap();
    assert_eq!(state.runtimes.len(), 1);
    assert_eq!(state.runtimes[0].available_update, "24.24.0");
}

#[cfg(unix)]
#[test]
fn registers_java_runtime_and_reports_detection_only_manifest() {
    use std::os::unix::fs::PermissionsExt;

    let (temp, mut core) = test_core();
    let bin = temp.path().join("jdk").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let java = bin.join("java");
    std::fs::write(
        &java,
        "#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then echo 'openjdk version \"21.0.2\" 2024-01-16' >&2; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o755)).unwrap();

    let events = run_command(
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Java,
            executable_path: java.to_string_lossy().to_string(),
        },
    );
    assert!(notice(&events).is_some(), "register failed: {events:?}");
    let state = core.snapshot().unwrap();
    assert_eq!(state.runtimes.len(), 1);
    assert_eq!(state.runtimes[0].runtime_type, RuntimeType::Java);
    assert_eq!(state.runtimes[0].version, "21.0.2");
    assert_eq!(state.runtimes[0].available_update, "");
    assert!(state
        .runtime_managed_options
        .iter()
        .any(|option| option.runtime_type == RuntimeType::Java && !option.available));
}

#[cfg(unix)]
#[test]
fn registers_p2_runtimes_from_local_detection() {
    use std::os::unix::fs::PermissionsExt;

    let (temp, mut core) = test_core();
    let cases = [
        (
            "rustc",
            RuntimeType::Rust,
            "rustc 1.85.0 (4d91de4e4 2025-02-17)\n",
            "1.85.0",
        ),
        (
            "ruby",
            RuntimeType::Ruby,
            "ruby 3.3.0 (2023-12-25 revision 5124f9ac75)\n",
            "3.3.0",
        ),
        ("bun", RuntimeType::Bun, "1.2.0\n", "1.2.0"),
        (
            "deno",
            RuntimeType::Deno,
            "deno 2.1.0 (stable, release)\n",
            "2.1.0",
        ),
    ];
    let mut expected = Vec::new();
    for (name, runtime_type, output, expected_version) in cases {
        let dir = temp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join(name);
        std::fs::write(
            &script,
            format!("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then printf '%s' '{output}'; fi\n"),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let events = run_command(
            &mut core,
            AppCommand::RegisterDetectedRuntime {
                runtime_type,
                executable_path: script.to_string_lossy().to_string(),
            },
        );
        assert!(
            notice(&events).is_some(),
            "register {name} failed: {events:?}"
        );
        expected.push((runtime_type, expected_version));
    }
    let state = core.snapshot().unwrap();
    assert_eq!(state.runtimes.len(), 4);
    for (runtime_type, expected_version) in expected {
        assert!(state
            .runtimes
            .iter()
            .any(|runtime| runtime.runtime_type == runtime_type
                && runtime.version == expected_version));
        assert!(state
            .runtime_managed_options
            .iter()
            .any(|option| option.runtime_type == runtime_type && !option.available));
    }
}

#[test]
fn generate_local_certificates_command_creates_ca_and_server_cert() {
    let (_temp, mut core) = test_core();
    let events = run_command(&mut core, AppCommand::GenerateLocalCertificates);
    assert!(notice(&events).unwrap_or("").contains("certificates ready"));
    let state = core.snapshot().unwrap();
    assert!(state.ca_ready);
    assert!(std::path::Path::new(&state.ca_cert_path).is_file());
    assert!(std::path::Path::new(&state.server_cert_path).is_file());
    assert!(state.trust_command.contains("devora-ca.crt"));
}

#[test]
fn unified_services_groups_versions_under_canonical_name_and_switches_active() {
    let (_temp, mut core) = test_core();

    let mut pg15 = sample_service(
        "pg-ext-15",
        vec![ServicePort::new("PostgreSQL", "127.0.0.1", 5432, PortProtocol::Tcp).unwrap()],
    );
    pg15.service_type = ServiceType::Postgresql;
    pg15.name = "PostgreSQL 15.8".to_string();
    pg15.source = InstallSource::External;
    pg15.version = "15.8".to_string();
    pg15.is_active = true;

    let mut pg16 = sample_service(
        "pg-mgd-16",
        vec![ServicePort::new("PostgreSQL", "127.0.0.1", 5432, PortProtocol::Tcp).unwrap()],
    );
    pg16.service_type = ServiceType::Postgresql;
    pg16.name = "PostgreSQL 16.16.0".to_string();
    pg16.source = InstallSource::Managed;
    pg16.version = "16.16.0".to_string();
    pg16.is_active = false;

    core.database().services().upsert(&pg15).unwrap();
    core.database().services().upsert(&pg16).unwrap();

    let state = core.snapshot().unwrap();
    let pg_groups: Vec<_> = state
        .unified_services
        .iter()
        .filter(|g| g.type_id == "postgresql")
        .collect();
    assert_eq!(
        pg_groups.len(),
        1,
        "outer list must show one PostgreSQL group"
    );
    let pg = pg_groups[0];
    assert_eq!(pg.display_name, "PostgreSQL");
    assert_eq!(pg.active_version, "15.8");
    assert_eq!(pg.installed_count, 2);
    assert_eq!(pg.versions.len(), 2);
    assert!(
        pg.available_versions.iter().any(|v| v.version == "17.12.0"),
        "PostgreSQL 17.12.0 should be offered inline"
    );
    assert!(
        !pg.available_versions.iter().any(|v| v.version == "16.16.0"),
        "already-installed 16.16.0 must not appear in available_versions"
    );

    // Switch active version to 16.16.0
    let events = run_command(
        &mut core,
        AppCommand::SetActiveServiceVersion {
            id: "pg-mgd-16".to_string(),
        },
    );
    assert!(notice(&events).unwrap_or("").contains("16.16.0"));
    let updated = core.snapshot().unwrap();
    let pg = updated
        .unified_services
        .iter()
        .find(|g| g.type_id == "postgresql")
        .unwrap();
    assert_eq!(pg.active_version, "16.16.0");
    assert_eq!(pg.active_id, "pg-mgd-16");
}
