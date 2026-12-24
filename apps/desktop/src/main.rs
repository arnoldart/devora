use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use devora_config::AppConfig;
use devora_core::{
    AppCommand, AppCore, AppEvent, AppState, RuntimeView, ServiceView, CLOSE_TO_TRAY_SETTING_KEY,
};
use devora_domain::{RuntimeType, ServiceStatus, ServiceType, ValidationStatus};
use devora_platform::paths::AppDirectories;
use devora_ui::{
    DetectedRow, DetectedRuntimeRow, DevoraTray, MainWindow, ManagedOption, PortRow, ProjectRow,
    RuntimeManagedOption, RuntimeRow, ServiceRow, SLINT_VERSION,
};
use slint::{CloseRequestResponse, ComponentHandle};
use tokio::sync::mpsc;

#[cfg(target_os = "macos")]
mod allocator;

#[cfg(target_os = "macos")]
#[global_allocator]
static GLOBAL_ALLOCATOR: allocator::LargeMmapAllocator = allocator::LargeMmapAllocator;

#[derive(Clone)]
struct UiHandles {
    window_slot: Rc<RefCell<Option<MainWindow>>>,
    window_weak: Arc<Mutex<Option<slint::Weak<MainWindow>>>>,
    command_tx: mpsc::UnboundedSender<AppCommand>,
    close_to_tray: Arc<AtomicBool>,
    latest_state: Arc<Mutex<Arc<AppState>>>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let startup = std::time::Instant::now();
    // Release the native window and framebuffer when the main window is hidden
    // (close-to-tray) instead of keeping them alive for a later show().
    std::env::set_var("SLINT_DESTROY_WINDOW_ON_HIDE", "1");
    let platform = devora_platform::detect_platform();

    // Resolve directories and load config before applying overrides.
    let mut dirs = AppDirectories::default_for_os()?;
    let config_path = dirs.config_file();
    let config = AppConfig::load(&config_path)?;
    dirs.apply_overrides(config.data_dir.as_deref(), config.runtimes_dir.as_deref());
    dirs.ensure_directories()?;

    let _logging_guard = devora_logging::init(&dirs.logs, &config.log_level)?;
    tracing::info!(
        os = %platform.os,
        os_version = %platform.os_version,
        arch = %platform.arch,
        version = env!("CARGO_PKG_VERSION"),
        "Starting Devora"
    );

    let mut core = AppCore::initialize(config, platform, dirs)?;
    let initial_state = core.snapshot()?;
    let mut busy = initial_state.service_running > 0;
    let initial_status = format!(
        "Services Running: {} / {}",
        initial_state.service_running, initial_state.service_total
    );
    let close_to_tray = Arc::new(AtomicBool::new(initial_state.close_to_tray));
    let latest_state = Arc::new(Mutex::new(Arc::new(initial_state)));
    let (command_tx, mut command_rx) = mpsc::unbounded_channel::<AppCommand>();

    let handles = UiHandles {
        window_slot: Rc::new(RefCell::new(None)),
        window_weak: Arc::new(Mutex::new(None)),
        command_tx,
        close_to_tray,
        latest_state,
    };

    let ui = create_window(&handles)?;
    ui.show()?;
    tracing::info!(
        elapsed_ms = startup.elapsed().as_millis() as u64,
        "UI shown"
    );
    drop(ui);

    let tray = DevoraTray::new()?;
    tray.set_status_text(initial_status.into());
    {
        let handles = handles.clone();
        tray.on_open_window(move || {
            if let Some(existing) = handles.window_slot.borrow().as_ref() {
                let _ = existing.show();
                return;
            }
            match create_window(&handles) {
                Ok(ui) => {
                    if let Err(error) = ui.show() {
                        tracing::error!(%error, "Failed to show main window");
                    }
                }
                Err(error) => tracing::error!(%error, "Failed to create main window"),
            }
        });
    }
    {
        tray.on_quit_app(|| {
            let _ = slint::quit_event_loop();
        });
    }

    let ui_weak = handles.window_weak.clone();
    let tray_weak = tray.as_weak();
    let latest_state = handles.latest_state.clone();
    let close_to_tray = handles.close_to_tray.clone();
    std::thread::Builder::new()
        .name("devora-core".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!(%error, "Failed to create Tokio runtime");
                    return;
                }
            };

            runtime.block_on(async move {
                let mut autostart_done = false;
                loop {
                    let events = if !autostart_done {
                        autostart_done = true;
                        core.run_autostart().await
                    } else {
                        let wait = if busy {
                            Duration::from_millis(250)
                        } else {
                            Duration::from_millis(1500)
                        };
                        tokio::select! {
                            command = command_rx.recv() => match command {
                                Some(command) => core.handle_command(command).await,
                                None => break,
                            },
                            _ = tokio::time::sleep(wait) => core.tick(),
                        }
                    };
                    for event in events {
                        match &event {
                            AppEvent::StateUpdated(state) => {
                                busy = state.service_running > 0;
                            }
                            AppEvent::OperationProgress { .. } => {
                                busy = true;
                            }
                            _ => {}
                        }
                        forward_event(&ui_weak, &tray_weak, &latest_state, &close_to_tray, event);
                    }
                }
            });
        })?;

    slint::run_event_loop_until_quit()?;
    drop(tray);
    Ok(())
}

fn create_window(handles: &UiHandles) -> Result<MainWindow, slint::PlatformError> {
    let ui = MainWindow::new()?;
    ui.set_slint_version(SLINT_VERSION.into());
    let state = handles
        .latest_state
        .lock()
        .ok()
        .map(|state| Arc::clone(&state));
    if let Some(state) = state {
        apply_state(&ui, &state);
    }
    register_callbacks(&ui, &handles.command_tx, &handles.close_to_tray);

    let slot = handles.window_slot.clone();
    let close_to_tray = handles.close_to_tray.clone();
    ui.window().on_close_requested(move || {
        if close_to_tray.load(Ordering::Relaxed) {
            // Defer dropping the component until after the close callback returns,
            // so the backend can hide the window and the framebuffer is released.
            let slot = slot.clone();
            slint::Timer::single_shot(Duration::from_millis(0), move || {
                let window = slot.borrow_mut().take();
                let dropped = window.is_some();
                drop(window);
                // Wake the event loop once more so AppKit finishes tearing down
                // the destroyed window and releases its backing buffer.
                slint::Timer::single_shot(Duration::from_millis(500), || {});
                tracing::info!(dropped, "Main window closed to tray");
            });
            CloseRequestResponse::HideWindow
        } else {
            let _ = slint::quit_event_loop();
            CloseRequestResponse::HideWindow
        }
    });

    *handles.window_slot.borrow_mut() = Some(ui.clone_strong());
    if let Ok(mut weak) = handles.window_weak.lock() {
        *weak = Some(ui.as_weak());
    }
    Ok(ui)
}

fn register_callbacks(
    ui: &MainWindow,
    command_tx: &mpsc::UnboundedSender<AppCommand>,
    close_to_tray: &Arc<AtomicBool>,
) {
    let command_tx = command_tx.clone();
    let send = move |command: AppCommand| {
        let _ = command_tx.send(command);
    };

    {
        let send = send.clone();
        ui.on_open_logs_folder(move || send(AppCommand::OpenLogsFolder));
    }
    {
        let send = send.clone();
        ui.on_open_data_folder(move || send(AppCommand::OpenDataFolder));
    }
    {
        let send = send.clone();
        ui.on_scan_services(move || send(AppCommand::ScanServices));
    }
    {
        let send = send.clone();
        ui.on_register_service(move |service_type, binary_path| {
            if let Some(service_type) = ServiceType::parse(&service_type) {
                send(AppCommand::RegisterDetectedService {
                    service_type,
                    binary_path: binary_path.to_string(),
                });
            }
        });
    }
    {
        let send = send.clone();
        ui.on_install_managed(move |service_type, version| {
            if let Some(service_type) = ServiceType::parse(&service_type) {
                send(AppCommand::InstallManagedService {
                    service_type,
                    version: version.to_string(),
                });
            }
        });
    }
    {
        let send = send.clone();
        ui.on_cancel_install(move || send(AppCommand::CancelInstall));
    }
    {
        let send = send.clone();
        ui.on_start_service(move |id| {
            send(AppCommand::StartService { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_stop_service(move |id| {
            send(AppCommand::StopService { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_force_stop_service(move |id| {
            send(AppCommand::ForceStopService { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_restart_service(move |id| {
            send(AppCommand::RestartService { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_read_service_logs(move |id| {
            send(AppCommand::ReadServiceLogs { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_copy_service_logs(move |id| {
            send(AppCommand::CopyServiceLogs { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_copy_text(move |label, text| {
            send(AppCommand::CopyText {
                label: label.to_string(),
                text: text.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_open_service_log_folder(move |id| {
            send(AppCommand::OpenServiceLogFolder { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_update_service_ports(move |id, port1, port2, has_port2| {
            if !is_valid_port(port1) || (has_port2 && !is_valid_port(port2)) {
                return;
            }
            send(AppCommand::UpdateServicePorts {
                id: id.to_string(),
                port1: port1 as u16,
                port2: if has_port2 { Some(port2 as u16) } else { None },
            });
        });
    }
    {
        let send = send.clone();
        ui.on_remove_service(move |id, delete_data| {
            send(AppCommand::RemoveService {
                id: id.to_string(),
                delete_data,
            });
        });
    }
    {
        let send = send.clone();
        ui.on_open_web_ui(move |id| {
            send(AppCommand::OpenWebUi { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        let ui_weak = ui.as_weak();
        ui.on_check_port(move |text| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            match text.trim().parse::<u16>() {
                Ok(port) if port > 0 => {
                    send(AppCommand::CheckPort { port });
                }
                _ => {
                    ui.set_custom_port_message("Enter a port number between 1 and 65535".into());
                    ui.set_custom_port_ok(false);
                }
            }
        });
    }
    {
        let send = send.clone();
        ui.on_refresh_ports(move || send(AppCommand::RefreshPorts));
    }
    {
        let send = send.clone();
        ui.on_reload_service(move |id| {
            send(AppCommand::ReloadService { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_scan_runtimes(move || send(AppCommand::ScanRuntimes));
    }
    {
        let send = send.clone();
        ui.on_register_runtime(move |runtime_type, executable_path| {
            if let Some(runtime_type) = RuntimeType::parse(&runtime_type) {
                send(AppCommand::RegisterDetectedRuntime {
                    runtime_type,
                    executable_path: executable_path.to_string(),
                });
            }
        });
    }
    {
        let send = send.clone();
        ui.on_install_runtime(move |runtime_type, version| {
            if let Some(runtime_type) = RuntimeType::parse(&runtime_type) {
                send(AppCommand::InstallManagedRuntime {
                    runtime_type,
                    version: version.to_string(),
                });
            }
        });
    }
    {
        let send = send.clone();
        ui.on_set_default_runtime(move |id| {
            send(AppCommand::SetDefaultRuntime { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_remove_runtime(move |id| {
            send(AppCommand::RemoveRuntime {
                id: id.to_string(),
                confirmed: true,
            });
        });
    }
    {
        let send = send.clone();
        ui.on_register_project(move |name, path| {
            let name = name.trim().to_string();
            send(AppCommand::RegisterProject {
                name: (!name.is_empty()).then_some(name),
                path: path.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_rename_project(move |id, name| {
            send(AppCommand::RenameProject {
                id: id.to_string(),
                name: name.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_remove_project(move |id| {
            send(AppCommand::RemoveProject { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_open_project_folder(move |id| {
            send(AppCommand::OpenProjectFolder { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_open_project_editor(move |id| {
            send(AppCommand::OpenProjectEditor { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_open_project_terminal(move |id| {
            send(AppCommand::OpenProjectTerminal { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_run_project_command(move |id, command| {
            send(AppCommand::RunProjectCommand {
                id: id.to_string(),
                command: command.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_write_project_config(move |id| {
            send(AppCommand::WriteProjectConfig { id: id.to_string() });
        });
    }
    {
        let send = send.clone();
        ui.on_pin_project_runtime(move |project_id, runtime_type, runtime_installation_id| {
            if let Some(runtime_type) = RuntimeType::parse(&runtime_type) {
                send(AppCommand::PinProjectRuntime {
                    project_id: project_id.to_string(),
                    runtime_type,
                    runtime_installation_id: runtime_installation_id.to_string(),
                });
            }
        });
    }
    {
        let send = send.clone();
        ui.on_unpin_project_runtime(move |project_id, runtime_type| {
            if let Some(runtime_type) = RuntimeType::parse(&runtime_type) {
                send(AppCommand::UnpinProjectRuntime {
                    project_id: project_id.to_string(),
                    runtime_type,
                });
            }
        });
    }
    {
        let send = send.clone();
        ui.on_link_project_service(move |project_id, service_instance_id| {
            send(AppCommand::LinkProjectService {
                project_id: project_id.to_string(),
                service_instance_id: service_instance_id.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_unlink_project_service(move |project_id, service_instance_id| {
            send(AppCommand::UnlinkProjectService {
                project_id: project_id.to_string(),
                service_instance_id: service_instance_id.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_update_external_editor(move |editor| {
            send(AppCommand::UpdateSetting {
                key: "external_editor".to_string(),
                value: editor.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        let close_to_tray = close_to_tray.clone();
        ui.on_update_close_to_tray(move |enabled| {
            close_to_tray.store(enabled, Ordering::Relaxed);
            send(AppCommand::UpdateSetting {
                key: CLOSE_TO_TRAY_SETTING_KEY.to_string(),
                value: enabled.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_set_project_local_domain(move |id, domain| {
            send(AppCommand::SetProjectLocalDomain {
                id: id.to_string(),
                domain: domain.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_export_config(move |path| {
            send(AppCommand::ExportConfig {
                path: path.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_import_config(move |path| {
            send(AppCommand::ImportConfig {
                path: path.to_string(),
            });
        });
    }
    {
        let send = send.clone();
        ui.on_apply_hosts(move || send(AppCommand::ApplyHostsFile));
    }
    {
        let send = send.clone();
        ui.on_generate_certificates(move || send(AppCommand::GenerateLocalCertificates));
    }
    {
        let send = send.clone();
        ui.on_open_certificates_folder(move || send(AppCommand::OpenCertificatesFolder));
    }
    {
        let send = send.clone();
        ui.on_reset_settings(move || send(AppCommand::ResetSettings { confirmed: true }));
    }
    {
        let send = send.clone();
        ui.on_set_service_auto_start(move |id, enabled| {
            send(AppCommand::SetServiceAutoStart {
                id: id.to_string(),
                enabled,
            });
        });
    }
    {
        let send = send.clone();
        ui.on_update_os_autostart(move |enabled| {
            send(AppCommand::SetOsAutostart { enabled });
        });
    }
}

fn is_valid_port(port: i32) -> bool {
    (1..=65535).contains(&port)
}

fn with_window<F>(window_weak: &Arc<Mutex<Option<slint::Weak<MainWindow>>>>, f: F)
where
    F: FnOnce(&MainWindow) + Send + 'static,
{
    let window_weak = window_weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        let ui = window_weak
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().and_then(|weak| weak.upgrade()));
        if let Some(ui) = ui {
            f(&ui);
        }
    });
}

fn forward_event(
    window_weak: &Arc<Mutex<Option<slint::Weak<MainWindow>>>>,
    tray_weak: &slint::Weak<DevoraTray>,
    latest_state: &Arc<Mutex<Arc<AppState>>>,
    close_to_tray: &Arc<AtomicBool>,
    event: AppEvent,
) {
    match event {
        AppEvent::StateUpdated(state) => {
            let state: Arc<AppState> = Arc::from(state);
            if let Ok(mut guard) = latest_state.lock() {
                *guard = Arc::clone(&state);
            }
            close_to_tray.store(state.close_to_tray, Ordering::Relaxed);
            let status_text = format!(
                "Services Running: {} / {}",
                state.service_running, state.service_total
            );
            let tray_weak = tray_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(tray) = tray_weak.upgrade() {
                    tray.set_status_text(status_text.into());
                }
            });
            with_window(window_weak, move |ui| {
                apply_state(ui, &state);
            });
        }
        AppEvent::ErrorOccurred { message } => {
            tracing::error!(%message, "UI operation failed");
            with_window(window_weak, move |ui| {
                ui.set_error_message(message.into());
                ui.set_notice_message("".into());
                clear_install_progress(ui);
            });
        }
        AppEvent::NoticeOccurred { message } => {
            tracing::info!(%message, "Notice");
            with_window(window_weak, move |ui| {
                ui.set_notice_message(message.into());
                ui.set_error_message("".into());
                clear_install_progress(ui);
            });
        }
        AppEvent::LogsUpdated {
            service_id,
            service_name,
            stdout,
            stderr,
            log_dir,
        } => {
            with_window(window_weak, move |ui| {
                if ui.get_log_service_id().as_str() == service_id {
                    ui.set_log_service_name(service_name.into());
                    ui.set_log_stdout(stdout.into());
                    ui.set_log_stderr(stderr.into());
                    ui.set_log_dir(log_dir.into());
                }
            });
        }
        AppEvent::PortChecked {
            available, message, ..
        } => {
            with_window(window_weak, move |ui| {
                ui.set_custom_port_message(message.into());
                ui.set_custom_port_ok(available);
            });
        }
        AppEvent::OperationProgress {
            operation,
            current,
            total,
        } => {
            tracing::debug!(%operation, current, total = ?total, "Operation progress");
            let detail = format_progress_detail(current, total);
            let fraction = match total {
                Some(total) if total > 0 => (current as f32 / total as f32).clamp(0.0, 1.0),
                _ => 0.0,
            };
            with_window(window_weak, move |ui| {
                ui.set_installing(true);
                ui.set_install_label(operation.into());
                ui.set_install_progress(fraction);
                ui.set_install_detail(detail.into());
            });
        }
        AppEvent::ProjectCommandOutput {
            project_id,
            command,
            exit_code,
            success,
            stdout,
            stderr,
        } => {
            let code_label = exit_code
                .map(|code| format!("exit {code}"))
                .unwrap_or_else(|| "no exit code".to_string());
            let title = format!("{command} ({code_label})");
            with_window(window_weak, move |ui| {
                ui.set_project_cmd_id(project_id.into());
                ui.set_project_cmd_title(title.into());
                ui.set_project_cmd_success(success);
                ui.set_project_cmd_stdout(stdout.into());
                ui.set_project_cmd_stderr(stderr.into());
            });
        }
    }
}

fn clear_install_progress(ui: &MainWindow) {
    if ui.get_installing() {
        ui.set_installing(false);
        ui.set_install_label("".into());
        ui.set_install_progress(0.0);
        ui.set_install_detail("".into());
    }
}

fn format_progress_detail(current: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => {
            let percent = (current as f64 / total as f64 * 100.0).clamp(0.0, 100.0);
            format!(
                "{} / {} ({:.0}%)",
                format_bytes(current),
                format_bytes(total),
                percent
            )
        }
        _ => format!("{} downloaded", format_bytes(current)),
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KIB {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.1} KB", value / KIB)
    } else {
        format!("{:.1} MB", value / (KIB * KIB))
    }
}

fn apply_state(ui: &MainWindow, state: &AppState) {
    ui.set_os_name(state.platform.os.as_str().into());
    ui.set_os_version(state.platform.os_version.as_str().into());
    ui.set_arch(state.platform.arch.as_str().into());
    ui.set_app_version(state.app_version.as_str().into());
    ui.set_data_dir(state.data_dir.display().to_string().into());
    ui.set_logs_dir(state.logs_dir.display().to_string().into());
    ui.set_config_dir(state.config_dir.display().to_string().into());
    ui.set_services_total(state.service_total as i32);
    ui.set_services_running(state.service_running as i32);
    let services_failed = state
        .services
        .iter()
        .filter(|service| service.status == ServiceStatus::Failed)
        .count() as i32;
    let services_conflicts = state
        .services
        .iter()
        .filter(|service| !service.conflicts.is_empty())
        .count() as i32;
    ui.set_services_failed(services_failed);
    ui.set_services_conflicts(services_conflicts);

    let services: Vec<ServiceRow> = state.services.iter().map(service_row).collect();
    ui.set_services(slint::ModelRc::new(slint::VecModel::from(services)));

    let detected: Vec<DetectedRow> = state
        .detected_services
        .iter()
        .map(|detected| DetectedRow {
            service_type: detected.service_type.as_str().into(),
            name: detected.name.as_str().into(),
            version: detected.version.as_str().into(),
            binary_path: detected.binary_path.as_str().into(),
            source_hint: detected.source_hint.as_str().into(),
            registered: detected.registered,
        })
        .collect();
    ui.set_detected_services(slint::ModelRc::new(slint::VecModel::from(detected)));

    let managed: Vec<ManagedOption> = state
        .managed_options
        .iter()
        .map(|option| ManagedOption {
            service_type: option.service_type.as_str().into(),
            name: option.name.as_str().into(),
            version: option.version.as_str().into(),
            size_label: option
                .size_bytes
                .map(format_bytes)
                .unwrap_or_default()
                .into(),
            available: option.available,
            note: option.note.as_str().into(),
        })
        .collect();
    ui.set_managed_options(slint::ModelRc::new(slint::VecModel::from(managed)));

    let ports: Vec<PortRow> = state
        .port_rows
        .iter()
        .map(|row| PortRow {
            label: row.label.as_str().into(),
            host: row.host.as_str().into(),
            port: row.port as i32,
            service_name: row.service_name.as_str().into(),
            status: row.status.as_str().into(),
            owner: row.owner.as_str().into(),
            message: row.message.as_str().into(),
            in_use: row.in_use,
        })
        .collect();
    ui.set_port_rows(slint::ModelRc::new(slint::VecModel::from(ports)));

    let runtimes: Vec<RuntimeRow> = state.runtimes.iter().map(runtime_row).collect();
    ui.set_runtimes(slint::ModelRc::new(slint::VecModel::from(runtimes)));

    let detected_runtimes: Vec<DetectedRuntimeRow> = state
        .detected_runtimes
        .iter()
        .map(|detected| DetectedRuntimeRow {
            runtime_type: detected.runtime_type.as_str().into(),
            name: detected.name.as_str().into(),
            version: detected.version.as_str().into(),
            executable_path: detected.executable_path.as_str().into(),
            install_dir: detected.install_dir.as_str().into(),
            source_hint: detected.source_hint.as_str().into(),
            available_binaries: detected.available_binaries.as_str().into(),
            registered: detected.registered,
        })
        .collect();
    ui.set_detected_runtimes(slint::ModelRc::new(slint::VecModel::from(
        detected_runtimes,
    )));

    let runtime_managed: Vec<RuntimeManagedOption> = state
        .runtime_managed_options
        .iter()
        .map(|option| RuntimeManagedOption {
            runtime_type: option.runtime_type.as_str().into(),
            name: option.name.as_str().into(),
            version: option.version.as_str().into(),
            size_label: option
                .size_bytes
                .map(format_bytes)
                .unwrap_or_default()
                .into(),
            available: option.available,
            note: option.note.as_str().into(),
        })
        .collect();
    ui.set_runtime_managed(slint::ModelRc::new(slint::VecModel::from(runtime_managed)));
    ui.set_external_editor(state.external_editor.as_str().into());
    ui.set_close_to_tray(state.close_to_tray);
    ui.set_hosts_file(state.hosts_file.as_str().into());
    ui.set_hosts_preview(state.hosts_preview.as_str().into());
    ui.set_certificates_dir(state.certificates_dir.as_str().into());
    ui.set_ca_cert_path(state.ca_cert_path.as_str().into());
    ui.set_ca_ready(state.ca_ready);
    ui.set_trust_command(state.trust_command.as_str().into());
    ui.set_os_autostart(state.os_autostart);
    ui.set_os_autostart_location(state.os_autostart_location.as_str().into());

    let projects: Vec<ProjectRow> = state
        .projects
        .iter()
        .map(|project| {
            let pinned_runtimes_summary = project
                .pinned_runtimes
                .iter()
                .map(|pin| pin.label.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let linked_services_summary = project
                .linked_services
                .iter()
                .map(|svc| svc.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            ProjectRow {
                id: project.id.as_str().into(),
                name: project.name.as_str().into(),
                path: project.path.as_str().into(),
                last_opened_at: project.last_opened_at.as_str().into(),
                has_devora_config: project.has_devora_config,
                local_domain: project.local_domain.as_str().into(),
                pinned_runtimes_summary: pinned_runtimes_summary.into(),
                linked_services_summary: linked_services_summary.into(),
            }
        })
        .collect();
    ui.set_projects(slint::ModelRc::new(slint::VecModel::from(projects)));
}

fn runtime_row(runtime: &RuntimeView) -> RuntimeRow {
    let validation_label = match runtime.validation_status {
        ValidationStatus::Valid => "Valid",
        ValidationStatus::Invalid => "Invalid",
        ValidationStatus::Unknown => "Unknown",
    };
    RuntimeRow {
        id: runtime.id.as_str().into(),
        runtime_type: runtime.runtime_type.as_str().into(),
        name: runtime.name.as_str().into(),
        version: runtime.version.as_str().into(),
        source: runtime.source.as_str().into(),
        executable_path: runtime.executable_path.as_str().into(),
        install_dir: runtime.install_dir.as_str().into(),
        is_default: runtime.is_default,
        validation_status: runtime.validation_status.as_str().into(),
        validation_label: validation_label.into(),
        last_validated_at: runtime.last_validated_at.as_str().into(),
        can_set_default: !runtime.is_default
            && runtime.validation_status == ValidationStatus::Valid,
        update_available: runtime.available_update.as_str().into(),
    }
}

fn service_row(service: &ServiceView) -> ServiceRow {
    let status = service.status;
    let has_pid = service.pid.is_some();
    let is_active = matches!(
        status,
        ServiceStatus::Running | ServiceStatus::Starting | ServiceStatus::Stopping
    );
    let running_or_failed = matches!(status, ServiceStatus::Running | ServiceStatus::Failed);

    let ports_summary = service
        .ports
        .iter()
        .map(|port| format!("{} {}:{}", port.label, port.host, port.port))
        .collect::<Vec<_>>()
        .join(", ");

    let port1 = service.ports.first();
    let port2 = service.ports.get(1);

    ServiceRow {
        id: service.id.as_str().into(),
        name: service.name.as_str().into(),
        service_type: service.service_type.as_str().into(),
        source: service.source.as_str().into(),
        version: service.version.as_str().into(),
        status: status.as_str().into(),
        binary_path: service.binary_path.as_str().into(),
        config_path: service.config_path.as_str().into(),
        data_dir: service.data_dir.as_str().into(),
        log_dir: service.log_dir.as_str().into(),
        ports_summary: ports_summary.into(),
        conflict_summary: service.conflicts.join("\n").into(),
        web_ui_url: service.web_ui_url.as_str().into(),
        connection_uri: service.connection_uri.as_str().into(),
        pid: service.pid.unwrap_or(0) as i32,
        port1_label: port1.map(|port| port.label.as_str()).unwrap_or("").into(),
        port1_port: port1.map(|port| port.port as i32).unwrap_or(0),
        port2_label: port2.map(|port| port.label.as_str()).unwrap_or("").into(),
        port2_port: port2.map(|port| port.port as i32).unwrap_or(0),
        has_port2: port2.is_some(),
        can_start: matches!(
            status,
            ServiceStatus::Stopped | ServiceStatus::Failed | ServiceStatus::Unknown
        ) && !has_pid,
        can_stop: has_pid && matches!(status, ServiceStatus::Running | ServiceStatus::Failed)
            || status == ServiceStatus::Starting,
        can_force_stop: has_pid && running_or_failed || status == ServiceStatus::Starting,
        can_restart: matches!(status, ServiceStatus::Running | ServiceStatus::Failed),
        can_edit_ports: !is_active && !service.ports.is_empty(),
        can_open_web_ui: status == ServiceStatus::Running && !service.web_ui_url.is_empty(),
        can_remove: !has_pid,
        can_reload: service.can_reload,
        auto_start: service.auto_start,
    }
}
