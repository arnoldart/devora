use devora_config::AppConfig;
use devora_core::{AppCommand, AppCore, AppEvent};
use devora_domain::{
    Arch, InstallSource, OsKind, PlatformInfo, PortProtocol, ServiceInstance, ServicePort,
    ServiceStatus, ServiceType,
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
        .any(|option| option.service_type == ServiceType::Postgresql && !option.available));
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
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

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
