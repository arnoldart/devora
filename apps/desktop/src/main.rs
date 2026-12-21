use std::error::Error;

use devora_config::AppConfig;
use devora_core::{AppCommand, AppCore, AppEvent, AppState};
use devora_platform::paths::AppDirectories;
use devora_ui::{MainWindow, SLINT_VERSION};
use slint::ComponentHandle;
use tokio::sync::mpsc;

fn main() -> Result<(), Box<dyn Error>> {
    let startup = std::time::Instant::now();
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

    let ui = MainWindow::new()?;
    ui.set_slint_version(SLINT_VERSION.into());
    apply_state(&ui, &initial_state);

    let (command_tx, mut command_rx) = mpsc::unbounded_channel::<AppCommand>();

    {
        let command_tx = command_tx.clone();
        ui.on_open_logs_folder(move || {
            let _ = command_tx.send(AppCommand::OpenLogsFolder);
        });
    }
    {
        let command_tx = command_tx.clone();
        ui.on_open_data_folder(move || {
            let _ = command_tx.send(AppCommand::OpenDataFolder);
        });
    }

    let ui_weak = ui.as_weak();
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
                while let Some(command) = command_rx.recv().await {
                    let events = core.handle_command(command);
                    for event in events {
                        forward_event(&ui_weak, event);
                    }
                }
            });
        })?;

    ui.show()?;
    tracing::info!(
        elapsed_ms = startup.elapsed().as_millis() as u64,
        "UI shown"
    );
    slint::run_event_loop()?;
    Ok(())
}

fn forward_event(ui_weak: &slint::Weak<MainWindow>, event: AppEvent) {
    match event {
        AppEvent::StateUpdated(state) => {
            let ui_weak = ui_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    apply_state(&ui, &state);
                }
            });
        }
        AppEvent::ErrorOccurred { message } => {
            tracing::error!(%message, "UI operation failed");
            let ui_weak = ui_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_error_message(message.into());
                }
            });
        }
        AppEvent::OperationProgress {
            operation,
            current,
            total,
        } => {
            tracing::debug!(%operation, current, total = ?total, "Operation progress");
        }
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
}
