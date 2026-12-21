use devora_config::AppConfig;
use devora_core::{AppCommand, AppCore, AppEvent};
use devora_domain::{Arch, OsKind, PlatformInfo};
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
}

#[test]
fn refresh_dashboard_emits_state_update() {
    let (_temp, mut core) = test_core();
    let events = core.handle_command(AppCommand::RefreshDashboard);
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
    let events = core.handle_command(AppCommand::UpdateSetting {
        key: "ui.theme".to_string(),
        value: "dark".to_string(),
    });
    assert!(matches!(events.as_slice(), [AppEvent::StateUpdated(_)]));
    assert_eq!(
        core.database().settings().get("ui.theme").unwrap(),
        Some("dark".to_string())
    );
}

#[test]
fn update_setting_rejects_empty_key() {
    let (_temp, mut core) = test_core();
    let events = core.handle_command(AppCommand::UpdateSetting {
        key: "   ".to_string(),
        value: "value".to_string(),
    });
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

    let events = core.handle_command(AppCommand::OpenLogsFolder);
    assert_eq!(events.len(), 1);
    match &events[0] {
        AppEvent::ErrorOccurred { message } => {
            assert!(message.contains("logs folder"), "message: {message}");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}
