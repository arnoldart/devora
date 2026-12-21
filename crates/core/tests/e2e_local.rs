//! End-to-end checks for Tahap 1 against real local binaries.
//!
//! These tests are ignored by default because they download a managed Mailpit
//! build and require local `mailpit` / PostgreSQL (`initdb`, `postgres`,
//! `pg_ctl`, `psql`) installations. Run them explicitly with:
//!
//! ```text
//! cargo test -p devora-core --test e2e_local -- --ignored --nocapture --test-threads=1
//! ```

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use devora_config::AppConfig;
use devora_core::{AppCommand, AppCore, AppEvent, AppState};
use devora_domain::{InstallSource, RuntimeType, ServiceStatus, ServiceType, ValidationStatus};
use devora_platform::paths::AppDirectories;
use devora_platform::{process, ProcessSignal};

fn new_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn open_core(root: &Path) -> AppCore {
    let dirs = AppDirectories::from_root(root);
    AppCore::initialize(
        AppConfig::default(),
        devora_platform::detect_platform(),
        dirs,
    )
    .unwrap()
}

fn run(
    runtime: &tokio::runtime::Runtime,
    core: &mut AppCore,
    command: AppCommand,
) -> Vec<AppEvent> {
    runtime.block_on(core.handle_command(command))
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

fn last_state(events: &[AppEvent]) -> Option<&AppState> {
    events.iter().rev().find_map(|event| match event {
        AppEvent::StateUpdated(state) => Some(state.as_ref()),
        _ => None,
    })
}

fn logs_event(events: &[AppEvent]) -> Option<(String, String, String)> {
    events.iter().find_map(|event| match event {
        AppEvent::LogsUpdated {
            stdout,
            stderr,
            log_dir,
            ..
        } => Some((stdout.clone(), stderr.clone(), log_dir.clone())),
        _ => None,
    })
}

/// Stops a tracked PID when dropped so a failed assertion never leaks a child.
struct ProcessGuard {
    pid: Option<u32>,
    graceful: ProcessSignal,
}

impl ProcessGuard {
    fn new(graceful: ProcessSignal) -> Self {
        Self {
            pid: None,
            graceful,
        }
    }

    fn track(&mut self, pid: u32) {
        self.pid = Some(pid);
    }

    fn release(&mut self) {
        self.pid = None;
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            if process::is_process_alive(pid) {
                let _ = process::send_signal(pid, self.graceful);
                wait_until(Duration::from_secs(3), || !process::is_process_alive(pid));
                if process::is_process_alive(pid) {
                    let _ = process::send_signal(pid, ProcessSignal::Kill);
                }
            }
        }
    }
}

fn http_get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn read_smtp_response(reader: &mut BufReader<TcpStream>) -> String {
    let mut response = String::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).unwrap();
        if read == 0 {
            break;
        }
        response.push_str(&line);
        let bytes = line.as_bytes();
        if bytes.len() >= 4 && bytes[3] == b' ' {
            break;
        }
    }
    response
}

fn send_smtp(port: u16, subject: &str) {
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);

    let greeting = read_smtp_response(&mut reader);
    assert!(greeting.starts_with("220"), "greeting: {greeting}");

    let commands: [(&str, &str); 4] = [
        ("EHLO devora.test\r\n", "250"),
        ("MAIL FROM:<devora@example.test>\r\n", "250"),
        ("RCPT TO:<inbox@example.test>\r\n", "250"),
        ("DATA\r\n", "354"),
    ];
    for (command, expected) in commands {
        writer.write_all(command.as_bytes()).unwrap();
        writer.flush().unwrap();
        let response = read_smtp_response(&mut reader);
        assert!(
            response.starts_with(expected),
            "command {command:?} got: {response}"
        );
    }

    let message = format!(
        "Subject: {subject}\r\nFrom: devora@example.test\r\nTo: inbox@example.test\r\n\r\nHello from Devora\r\n.\r\n"
    );
    writer.write_all(message.as_bytes()).unwrap();
    writer.flush().unwrap();
    let response = read_smtp_response(&mut reader);
    assert!(response.starts_with("250"), "DATA got: {response}");

    writer.write_all(b"QUIT\r\n").unwrap();
    writer.flush().unwrap();
    let _ = read_smtp_response(&mut reader);
}

fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "downloads managed Mailpit and needs local network access"]
fn mailpit_managed_install_start_smtp_webui_logs_and_stop() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("devora");
    let runtime = new_runtime();
    let mut core = open_core(&root);
    let mut guard = ProcessGuard::new(ProcessSignal::Terminate);

    // 1. Managed install: HTTPS download, SHA-256 verification, safe extraction.
    let mut events = run(
        &runtime,
        &mut core,
        AppCommand::InstallManagedService {
            service_type: ServiceType::Mailpit,
            version: String::new(),
        },
    );
    let mut outcome: Option<Result<(), String>> = None;
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        for event in &events {
            match event {
                AppEvent::NoticeOccurred { message } if message.contains("installed") => {
                    outcome = Some(Ok(()));
                }
                AppEvent::ErrorOccurred { message } => outcome = Some(Err(message.clone())),
                _ => {}
            }
        }
        if outcome.is_some() || Instant::now() >= deadline {
            break;
        }
        runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(100)).await;
        });
        events = core.tick();
    }
    match outcome {
        Some(Ok(())) => {}
        Some(Err(message)) => panic!("managed install failed: {message}"),
        None => panic!("managed install timed out"),
    }

    let state = core.snapshot().unwrap();
    assert_eq!(state.services.len(), 1, "one managed instance expected");
    let service = state.services[0].clone();
    assert_eq!(service.source, InstallSource::Managed);
    assert_eq!(service.status, ServiceStatus::Stopped);
    assert!(
        service.version.starts_with("1.35"),
        "version {}",
        service.version
    );
    let binary = Path::new(&service.binary_path);
    assert!(binary.is_file(), "binary {} missing", binary.display());
    assert!(
        binary.starts_with(&core.dirs().services),
        "managed binary {} should live under {}",
        binary.display(),
        core.dirs().services.display()
    );
    assert!(Path::new(&service.data_dir).is_dir());
    let id = service.id.clone();

    // 2. Move off the default ports (1025/8025 may be taken on this machine).
    let events = run(
        &runtime,
        &mut core,
        AppCommand::UpdateServicePorts {
            id: id.clone(),
            port1: 1125,
            port2: Some(8125),
        },
    );
    assert!(notice(&events).is_some(), "expected notice: {events:?}");

    // 3. Start and verify readiness.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("start failed: {message}");
    }
    let state = last_state(&events).expect("state after start");
    assert_eq!(state.services[0].status, ServiceStatus::Running);
    let pid = state.services[0].pid.expect("running service has a PID");
    guard.track(pid);
    assert!(process::is_process_alive(pid));

    // 4. Web UI responds over HTTP.
    let page = http_get(8125, "/");
    assert!(page.starts_with("HTTP/1.1 200"), "web ui response: {page}");
    assert!(
        page.to_ascii_lowercase().contains("mailpit"),
        "web ui should mention Mailpit"
    );

    // 5. SMTP accepts a test email and Mailpit's API lists it.
    let subject = "Devora Tahap 1 test";
    send_smtp(1125, subject);
    let mut messages = String::new();
    let delivered = wait_until(Duration::from_secs(5), || {
        messages = http_get(8125, "/api/v1/messages");
        messages.contains(subject)
    });
    assert!(
        delivered,
        "message with subject {subject:?} not found in API response: {messages}"
    );

    // 6. Logs are captured and readable.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::ReadServiceLogs { id: id.clone() },
    );
    let (stdout, stderr, log_dir) = logs_event(&events).expect("logs event");
    assert!(Path::new(&log_dir).is_dir(), "log dir {log_dir}");
    assert!(
        !stdout.trim().is_empty() || !stderr.trim().is_empty(),
        "expected captured log output; stdout={stdout:?} stderr={stderr:?}"
    );

    // 7. Clean stop releases the ports and marks the service Stopped.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StopService { id: id.clone() },
    );
    assert!(
        notice(&events).unwrap_or("").contains("stopped"),
        "expected stop notice: {events:?}"
    );
    let state = last_state(&events).expect("state after stop");
    assert_eq!(state.services[0].status, ServiceStatus::Stopped);
    assert!(state.services[0].pid.is_none());
    guard.release();
    assert!(
        !process::is_process_alive(pid)
            || wait_until(Duration::from_secs(2), || !process::is_process_alive(pid)),
        "process {pid} should have exited"
    );
    assert!(TcpListener::bind(("127.0.0.1", 8125)).is_ok());
    assert!(TcpListener::bind(("127.0.0.1", 1125)).is_ok());
}

#[test]
#[ignore = "requires local PostgreSQL binaries (initdb, postgres, pg_ctl, psql)"]
fn postgres_detect_register_isolated_initdb_start_psql_logs_and_stop() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("devora");
    let runtime = new_runtime();
    let mut core = open_core(&root);
    let mut guard = ProcessGuard::new(ProcessSignal::Interrupt);

    // 1. Detect the local PostgreSQL installation.
    let state = core.snapshot().unwrap();
    let detected = state
        .detected_services
        .iter()
        .find(|detected| detected.service_type == ServiceType::Postgresql)
        .expect("PostgreSQL should be detected on this machine")
        .clone();
    assert!(!detected.version.is_empty());

    // 2. Register it as an external service.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RegisterDetectedService {
            service_type: ServiceType::Postgresql,
            binary_path: detected.binary_path.clone(),
        },
    );
    assert!(
        notice(&events).unwrap_or("").contains("registered"),
        "expected register notice: {events:?}"
    );
    let state = last_state(&events).expect("state after register");
    assert_eq!(state.services.len(), 1);
    let service = state.services[0].clone();
    assert_eq!(service.source, InstallSource::External);
    assert_eq!(service.status, ServiceStatus::Stopped);
    let id = service.id.clone();

    // 3. Isolated data directory was initialized (initdb + devora.conf include).
    let data_dir = Path::new(&service.data_dir).to_path_buf();
    let pgdata = data_dir.join("pgdata");
    assert!(
        pgdata.join("PG_VERSION").is_file(),
        "initdb should create PG_VERSION in {}",
        pgdata.display()
    );
    assert!(
        !pgdata.join("postmaster.pid").exists(),
        "initdb must not leave a running postmaster"
    );
    let conf_path = Path::new(&service.config_path);
    assert_eq!(conf_path, pgdata.join("devora.conf"));
    let conf = std::fs::read_to_string(conf_path).unwrap();
    assert!(conf.contains("listen_addresses = '127.0.0.1'"), "{conf}");
    assert!(conf.contains("port = 5432"), "{conf}");
    assert!(conf.contains("unix_socket_directories"), "{conf}");
    let main_conf = std::fs::read_to_string(pgdata.join("postgresql.conf")).unwrap();
    assert!(
        main_conf.contains("include 'devora.conf'"),
        "postgresql.conf should include devora.conf once"
    );

    // 4. If a system PostgreSQL already occupies 5432 (e.g. Homebrew/FlyEnv),
    //    start must be refused before spawning and explain the conflict.
    let default_busy = !core.snapshot().unwrap().services[0].conflicts.is_empty();
    if default_busy {
        let events = run(
            &runtime,
            &mut core,
            AppCommand::StartService { id: id.clone() },
        );
        let message = error(&events).expect("expected port conflict error");
        assert!(message.contains("Cannot start"), "{message}");
        assert!(message.contains("5432"), "{message}");
        assert!(message.contains("already in use"), "{message}");
        assert!(message.contains("PID"), "{message}");
        let state = core.snapshot().unwrap();
        assert_eq!(state.services[0].status, ServiceStatus::Stopped);
        assert!(
            state.services[0].pid.is_none(),
            "no process should have been spawned on conflict"
        );
        println!("PostgreSQL 5432 conflict refused: {message}");
    } else {
        println!("port 5432 was free; conflict refusal covered by unit tests");
    }

    // 5. Move to 5433 so the isolated instance can start alongside it.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::UpdateServicePorts {
            id: id.clone(),
            port1: 5433,
            port2: None,
        },
    );
    assert!(notice(&events).is_some(), "expected notice: {events:?}");

    // 6. Start.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("postgres start failed: {message}");
    }
    let state = last_state(&events).expect("state after start");
    assert_eq!(state.services[0].status, ServiceStatus::Running);
    let pid = state.services[0].pid.expect("running service has a PID");
    guard.track(pid);
    assert!(process::is_process_alive(pid));
    assert_eq!(
        state.services[0].connection_uri,
        "postgresql://postgres@127.0.0.1:5433/postgres"
    );
    let conf = std::fs::read_to_string(conf_path).unwrap();
    assert!(conf.contains("port = 5433"), "{conf}");

    // 7. Accepts psql connections and real writes.
    let output = Command::new("psql")
        .args([
            "-h",
            "127.0.0.1",
            "-p",
            "5433",
            "-U",
            "postgres",
            "-d",
            "postgres",
            "-v",
            "ON_ERROR_STOP=1",
            "-q",
            "-tAc",
            "CREATE TABLE devora_probe(id int); INSERT INTO devora_probe VALUES (42); SELECT id FROM devora_probe;",
        ])
        .output()
        .expect("psql should be available in PATH");
    assert!(
        output.status.success(),
        "psql failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");

    // 8. Logs are captured.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::ReadServiceLogs { id: id.clone() },
    );
    let (stdout, stderr, log_dir) = logs_event(&events).expect("logs event");
    assert!(Path::new(&log_dir).is_dir());
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        combined.contains("database system is ready to accept connections"),
        "expected postgres startup log, got: {combined}"
    );

    // 9. Stop via pg_ctl -m fast; the postmaster exits cleanly.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StopService { id: id.clone() },
    );
    assert!(
        notice(&events).unwrap_or("").contains("stopped"),
        "expected stop notice: {events:?}"
    );
    let state = last_state(&events).expect("state after stop");
    assert_eq!(state.services[0].status, ServiceStatus::Stopped);
    assert!(state.services[0].pid.is_none());
    guard.release();
    assert!(!process::is_process_alive(pid));
    assert!(
        !pgdata.join("postmaster.pid").exists(),
        "clean shutdown should remove postmaster.pid"
    );
    assert!(TcpListener::bind(("127.0.0.1", 5433)).is_ok());

    // 10. Stopping the Devora instance must not touch the pre-existing
    //     PostgreSQL on 5432.
    if default_busy {
        let output = Command::new("psql")
            .args([
                "-h",
                "127.0.0.1",
                "-p",
                "5432",
                "-U",
                "postgres",
                "-d",
                "postgres",
                "-q",
                "-tAc",
                "SELECT 1",
            ])
            .output()
            .expect("psql should be available in PATH");
        assert!(
            output.status.success(),
            "the pre-existing PostgreSQL on 5432 must keep running: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
#[ignore = "uses local Mailpit and assumes default ports may be occupied by other apps"]
fn mailpit_port_conflict_reconcile_and_stale_pid_protection() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("devora");
    let runtime = new_runtime();
    let mut core = open_core(&root);
    let mut guard = ProcessGuard::new(ProcessSignal::Terminate);

    // 1. Register external Mailpit on its default ports (1025 / 8025).
    let state = core.snapshot().unwrap();
    let detected = state
        .detected_services
        .iter()
        .find(|detected| detected.service_type == ServiceType::Mailpit)
        .expect("Mailpit should be detected on this machine")
        .clone();
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RegisterDetectedService {
            service_type: ServiceType::Mailpit,
            binary_path: detected.binary_path.clone(),
        },
    );
    assert!(
        notice(&events).unwrap_or("").contains("registered"),
        "expected register notice: {events:?}"
    );
    let state = last_state(&events).expect("state after register");
    let id = state.services[0].id.clone();

    // 2. If the default ports are occupied, start must be refused before spawning.
    let state = core.snapshot().unwrap();
    let conflicts = state.services[0].conflicts.clone();
    if !conflicts.is_empty() {
        let events = run(
            &runtime,
            &mut core,
            AppCommand::StartService { id: id.clone() },
        );
        let message = error(&events).expect("expected port conflict error");
        assert!(message.contains("Cannot start"), "{message}");
        assert!(message.contains("already in use"), "{message}");
        assert!(message.contains("PID"), "{message}");
        let state = core.snapshot().unwrap();
        assert_eq!(state.services[0].status, ServiceStatus::Stopped);
        assert!(
            state.services[0].pid.is_none(),
            "no process should have been spawned on conflict"
        );
        println!("port conflict correctly refused: {message}");
    } else {
        println!("default ports 1025/8025 were free; conflict refusal covered by unit tests");
    }

    // 3. Change ports and start successfully.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::UpdateServicePorts {
            id: id.clone(),
            port1: 1125,
            port2: Some(8125),
        },
    );
    assert!(notice(&events).is_some());
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("start after port change failed: {message}");
    }
    let state = last_state(&events).expect("state after start");
    assert_eq!(state.services[0].status, ServiceStatus::Running);
    let pid = state.services[0].pid.expect("PID");
    guard.track(pid);
    assert!(process::is_process_alive(pid));

    // 4. Simulate closing the app: drop the core and runtime while the service
    //    keeps running, then reopen against the same data directory.
    drop(core);
    drop(runtime);
    assert!(
        process::is_process_alive(pid),
        "service process should survive app shutdown"
    );

    let runtime = new_runtime();
    let mut core = open_core(&root);
    let state = core.snapshot().unwrap();
    assert_eq!(state.services.len(), 1);
    assert_eq!(state.services[0].status, ServiceStatus::Running);
    assert_eq!(state.services[0].pid, Some(pid));

    // 5. Stop from the reopened app.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StopService { id: id.clone() },
    );
    assert!(
        notice(&events).unwrap_or("").contains("stopped"),
        "expected stop notice: {events:?}"
    );
    assert!(wait_until(Duration::from_secs(3), || {
        !process::is_process_alive(pid)
    }));
    guard.release();

    // 6. Start again, kill the process outside Devora: the periodic tick reaps
    //    it, reports the failure, and clears the PID (no stale PID left).
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("second start failed: {message}");
    }
    let state = last_state(&events).expect("state after second start");
    let second_pid = state.services[0].pid.expect("PID");
    guard.track(second_pid);
    process::send_signal(second_pid, ProcessSignal::Kill).unwrap();
    let mut exit_events = Vec::new();
    let detected_exit = wait_until(Duration::from_secs(5), || {
        exit_events = core.tick();
        exit_events
            .iter()
            .any(|event| matches!(event, AppEvent::StateUpdated(_)))
    });
    assert!(detected_exit, "tick should detect the killed process");
    assert!(
        error(&exit_events).is_some(),
        "unexpected exit should be reported: {exit_events:?}"
    );
    guard.release();
    let state = core.snapshot().unwrap();
    assert_eq!(state.services[0].status, ServiceStatus::Failed);
    assert!(
        state.services[0].pid.is_none(),
        "dead process must not keep its PID"
    );

    // Reopening the app must not resurrect a stale PID.
    drop(core);
    drop(runtime);
    let runtime = new_runtime();
    let mut core = open_core(&root);
    let state = core.snapshot().unwrap();
    assert_eq!(state.services[0].status, ServiceStatus::Failed);
    assert!(
        state.services[0].pid.is_none(),
        "dead process must not be reported as running after reopen"
    );

    // Clean up registry state so nothing is left behind in the temp root.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RemoveService {
            id: id.clone(),
            delete_data: true,
        },
    );
    assert!(
        notice(&events).is_some(),
        "expected remove notice: {events:?}"
    );
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

/// Poll `tick()` until the pending managed install reports completion or an
/// error. Returns the collected progress/terminal events.
fn drive_install(
    runtime: &tokio::runtime::Runtime,
    core: &mut AppCore,
    initial: Vec<AppEvent>,
    timeout: Duration,
) -> Vec<AppEvent> {
    let deadline = Instant::now() + timeout;
    let mut events = initial;
    let mut collected = Vec::new();
    loop {
        for event in events {
            let terminal = match &event {
                AppEvent::NoticeOccurred { message } => message.contains("installed"),
                AppEvent::ErrorOccurred { .. } => true,
                _ => false,
            };
            collected.push(event);
            if terminal {
                return collected;
            }
        }
        if Instant::now() >= deadline {
            return collected;
        }
        runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(100)).await;
        });
        events = core.tick();
    }
}

#[test]
#[ignore = "downloads managed Node.js archives and needs local network access"]
fn nodejs_managed_install_multi_version_env_and_removal() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("devora");
    let runtime = new_runtime();
    let mut core = open_core(&root);
    let before_path = std::env::var("PATH").ok();

    // 1. Managed install of 24.24.0: HTTPS download, SHA-256 verified against
    //    the official SHASUMS256.txt, safe extraction, version validation.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::InstallManagedRuntime {
            runtime_type: RuntimeType::Nodejs,
            version: "24.24.0".to_string(),
        },
    );
    match events.first() {
        Some(AppEvent::OperationProgress { operation, .. }) => {
            assert_eq!(operation, "Downloading Node.js 24.24.0");
        }
        other => panic!("expected progress event, got {other:?}"),
    }
    let collected = drive_install(&runtime, &mut core, events, Duration::from_secs(300));
    if let Some(message) = error(&collected) {
        panic!("managed Node.js 24.24.0 install failed: {message}");
    }
    assert_eq!(notice(&collected), Some("Node.js 24.24.0 installed"));
    assert!(
        collected
            .iter()
            .any(|event| matches!(event, AppEvent::OperationProgress { .. })),
        "expected progress events during install"
    );

    let state = core.snapshot().unwrap();
    assert_eq!(state.runtimes.len(), 1);
    let v24 = state.runtimes[0].clone();
    assert_eq!(v24.runtime_type, RuntimeType::Nodejs);
    assert_eq!(v24.source, InstallSource::Managed);
    assert_eq!(v24.version, "24.24.0");
    assert_eq!(v24.validation_status, ValidationStatus::Valid);
    assert!(v24.is_default);
    assert!(!v24.last_validated_at.is_empty());
    let dir24 = core.dirs().runtimes.join("nodejs").join("24.24.0");
    assert_eq!(Path::new(&v24.install_dir), dir24);
    let bin24 = dir24.join("bin");
    assert_eq!(Path::new(&v24.executable_path), bin24.join("node"));
    assert!(bin24.join("node").is_file());
    assert!(bin24.join("npm").is_file());

    // 2. Runtime environment overlay works without mutating global PATH.
    let record24 = core
        .database()
        .runtimes()
        .find_by_id(&v24.id)
        .unwrap()
        .unwrap();
    let manager = core.runtimes().clone();
    let adapter = manager.adapter(RuntimeType::Nodejs).unwrap();
    let env24 = adapter.resolve_env(&record24);
    assert_eq!(env24.path_prepend, vec![bin24.clone()]);
    assert!(env24.vars.is_empty());
    let merged = env24.path_env_value(before_path.as_deref());
    assert!(
        merged.starts_with(&bin24.to_string_lossy().to_string()),
        "PATH overlay: {merged}"
    );
    let node = Command::new(bin24.join("node"))
        .arg("--version")
        .env("PATH", &merged)
        .output()
        .unwrap();
    assert!(node.status.success());
    assert_eq!(String::from_utf8_lossy(&node.stdout).trim(), "v24.24.0");
    let npm = Command::new(bin24.join("npm"))
        .arg("--version")
        .env("PATH", &merged)
        .output()
        .unwrap();
    assert!(
        npm.status.success(),
        "npm failed with overlaid PATH: {}",
        String::from_utf8_lossy(&npm.stderr)
    );
    assert!(!String::from_utf8_lossy(&npm.stdout).trim().is_empty());
    assert_eq!(
        std::env::var("PATH").ok(),
        before_path,
        "global PATH must not be modified"
    );

    // 3. A second managed version installs side by side without stealing default.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::InstallManagedRuntime {
            runtime_type: RuntimeType::Nodejs,
            version: "22.24.0".to_string(),
        },
    );
    let collected = drive_install(&runtime, &mut core, events, Duration::from_secs(300));
    if let Some(message) = error(&collected) {
        panic!("managed Node.js 22.24.0 install failed: {message}");
    }
    assert_eq!(notice(&collected), Some("Node.js 22.24.0 installed"));

    let state = core.snapshot().unwrap();
    assert_eq!(state.runtimes.len(), 2);
    let v22 = state
        .runtimes
        .iter()
        .find(|runtime| runtime.version == "22.24.0")
        .expect("22.24.0 runtime")
        .clone();
    let v24 = state
        .runtimes
        .iter()
        .find(|runtime| runtime.version == "24.24.0")
        .unwrap()
        .clone();
    assert!(v24.is_default);
    assert!(!v22.is_default);
    let dir22 = core.dirs().runtimes.join("nodejs").join("22.24.0");
    assert_eq!(Path::new(&v22.install_dir), dir22);
    assert!(dir22.join("bin").join("node").is_file());

    // 4. Switching the default is validated and persisted.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::SetDefaultRuntime { id: v22.id.clone() },
    );
    assert_eq!(notice(&events), Some("Default Node.js set to 22.24.0"));
    let state = last_state(&events).expect("state after set default");
    let defaults: Vec<_> = state
        .runtimes
        .iter()
        .filter(|runtime| runtime.is_default)
        .collect();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].id, v22.id);
    let record22 = core
        .database()
        .runtimes()
        .find_by_id(&v22.id)
        .unwrap()
        .unwrap();
    let env22 = adapter.resolve_env(&record22);
    let node22 = Command::new(&record22.executable_path)
        .arg("--version")
        .env("PATH", env22.path_env_value(before_path.as_deref()))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&node22.stdout).trim(), "v22.24.0");

    // 5. Re-installing an already installed managed version is a no-op.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::InstallManagedRuntime {
            runtime_type: RuntimeType::Nodejs,
            version: "24.24.0".to_string(),
        },
    );
    assert_eq!(
        notice(&events),
        Some("Node.js 24.24.0 is already installed")
    );
    assert!(!events
        .iter()
        .any(|event| matches!(event, AppEvent::OperationProgress { .. })));

    // 6. Removing the default managed version deletes only its own directory
    //    and promotes the remaining valid version to default.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RemoveRuntime {
            id: v22.id.clone(),
            confirmed: true,
        },
    );
    assert_eq!(notice(&events), Some("Node.js 22.24.0 removed"));
    assert!(!dir22.exists(), "removed managed directory must be deleted");
    assert!(
        dir24.exists(),
        "the other managed version must stay installed"
    );
    let state = last_state(&events).expect("state after remove");
    assert_eq!(state.runtimes.len(), 1);
    assert_eq!(state.runtimes[0].id, v24.id);
    assert!(
        state.runtimes[0].is_default,
        "remaining valid version should become default"
    );
}

#[test]
#[ignore = "requires local PHP installation (Homebrew or system packages)"]
fn php_detect_register_env_and_windows_only_managed_install() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("devora");
    let runtime = new_runtime();
    let mut core = open_core(&root);

    // 1. PHP is detected from PATH/Homebrew/system locations.
    let state = core.snapshot().unwrap();
    let detected = state
        .detected_runtimes
        .iter()
        .find(|detected| detected.runtime_type == RuntimeType::Php)
        .expect("PHP should be detected on this machine")
        .clone();
    assert!(!detected.version.is_empty());
    assert!(
        detected.available_binaries.contains("php"),
        "available binaries: {}",
        detected.available_binaries
    );

    // 2. Managed PHP is Windows-only; on other platforms it is reported
    //    unavailable with a transparent note and rejected before downloading.
    let option = state
        .runtime_managed_options
        .iter()
        .find(|option| option.runtime_type == RuntimeType::Php)
        .expect("PHP managed option");
    if !option.available {
        assert!(
            option
                .note
                .contains("No managed package is available for platform"),
            "note: {}",
            option.note
        );
        assert!(option.note.contains("Windows"), "note: {}", option.note);
        let events = run(
            &runtime,
            &mut core,
            AppCommand::InstallManagedRuntime {
                runtime_type: RuntimeType::Php,
                version: String::new(),
            },
        );
        assert!(
            error(&events)
                .unwrap_or("")
                .contains("No managed package is available for platform"),
            "expected unavailable error: {events:?}"
        );
    }

    // 3. Register the detected external PHP installation.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Php,
            executable_path: detected.executable_path.clone(),
        },
    );
    let expected_register = format!("PHP {} registered", detected.version);
    assert_eq!(notice(&events), Some(expected_register.as_str()));
    let state = last_state(&events).expect("state after register");
    let php = state
        .runtimes
        .iter()
        .find(|runtime| runtime.runtime_type == RuntimeType::Php)
        .expect("registered PHP runtime")
        .clone();
    assert_eq!(php.source, InstallSource::External);
    assert_eq!(php.validation_status, ValidationStatus::Valid);
    assert!(php.is_default);
    assert_eq!(php.executable_path, detected.executable_path);
    assert!(Path::new(&php.executable_path).is_file());

    // 4. Environment overlay prepends the PHP bin directory (no PHPRC for
    //    external installs) and runs the binary without touching global PATH.
    let record = core
        .database()
        .runtimes()
        .find_by_id(&php.id)
        .unwrap()
        .unwrap();
    let manager = core.runtimes().clone();
    let adapter = manager.adapter(RuntimeType::Php).unwrap();
    let env = adapter.resolve_env(&record);
    let bin_dir = Path::new(&record.executable_path)
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(env.path_prepend, vec![bin_dir]);
    assert_eq!(env.var("PHPRC"), None);
    let output = Command::new(&record.executable_path)
        .arg("-v")
        .env(
            "PATH",
            env.path_env_value(std::env::var("PATH").ok().as_deref()),
        )
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout).starts_with("PHP "),
        "php -v output: {}",
        String::from_utf8_lossy(&output.stdout)
    );

    // 5. Registering the same executable again is rejected.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RegisterDetectedRuntime {
            runtime_type: RuntimeType::Php,
            executable_path: detected.executable_path.clone(),
        },
    );
    assert!(
        error(&events).unwrap_or("").contains("already registered"),
        "expected duplicate error: {events:?}"
    );

    // 6. Removing an external runtime deletes only the registry record.
    let binary = PathBuf::from(&php.executable_path);
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RemoveRuntime {
            id: php.id.clone(),
            confirmed: true,
        },
    );
    let expected_remove = format!("PHP {} removed", php.version);
    assert_eq!(notice(&events), Some(expected_remove.as_str()));
    assert!(
        binary.is_file(),
        "external PHP binary must not be deleted: {}",
        binary.display()
    );
    assert!(core.snapshot().unwrap().runtimes.is_empty());
}

#[test]
#[ignore = "requires local nginx binary"]
fn nginx_detect_register_start_reload_logs_and_stop() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("devora");
    let runtime = new_runtime();
    let mut core = open_core(&root);
    let mut guard = ProcessGuard::new(ProcessSignal::Terminate);

    // 1. Detect and register external nginx.
    let state = core.snapshot().unwrap();
    let detected = state
        .detected_services
        .iter()
        .find(|detected| detected.service_type == ServiceType::Nginx)
        .expect("Nginx should be detected on this machine")
        .clone();
    assert!(!detected.version.is_empty());
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RegisterDetectedService {
            service_type: ServiceType::Nginx,
            binary_path: detected.binary_path.clone(),
        },
    );
    assert!(
        notice(&events).unwrap_or("").contains("registered"),
        "expected register notice: {events:?}"
    );
    let state = last_state(&events).expect("state after register");
    let service = state
        .services
        .iter()
        .find(|service| service.service_type == ServiceType::Nginx)
        .expect("registered nginx")
        .clone();
    assert_eq!(service.source, InstallSource::External);
    assert_eq!(service.status, ServiceStatus::Stopped);
    assert!(!service.can_reload, "stopped nginx is not reloadable");
    let id = service.id.clone();
    let data_dir = PathBuf::from(&service.data_dir);
    let conf_path = PathBuf::from(&service.config_path);
    assert_eq!(conf_path, data_dir.join("nginx.conf"));
    let conf = std::fs::read_to_string(&conf_path).unwrap();
    assert!(conf.contains("daemon off;"), "{conf}");
    assert!(conf.contains("listen 127.0.0.1:8080;"), "{conf}");
    assert!(data_dir.join("www").join("index.html").is_file());
    assert!(data_dir.join("logs").is_dir());
    assert!(data_dir.join("temp").is_dir());

    // 2. Move to a free port and start; prepare_instance regenerates nginx.conf.
    let port = free_port();
    let events = run(
        &runtime,
        &mut core,
        AppCommand::UpdateServicePorts {
            id: id.clone(),
            port1: port,
            port2: None,
        },
    );
    assert!(notice(&events).is_some(), "expected notice: {events:?}");

    let events = run(
        &runtime,
        &mut core,
        AppCommand::StartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("nginx start failed: {message}");
    }
    let state = last_state(&events).expect("state after start");
    let view = state
        .services
        .iter()
        .find(|service| service.id == id)
        .unwrap()
        .clone();
    assert_eq!(view.status, ServiceStatus::Running);
    let pid = view.pid.expect("running nginx has a PID");
    guard.track(pid);
    assert!(process::is_process_alive(pid));
    assert!(view.can_reload, "running nginx should support reload");
    assert_eq!(view.web_ui_url, format!("http://127.0.0.1:{port}"));
    let port_row = state
        .port_rows
        .iter()
        .find(|row| row.port == port && row.service_name == view.name)
        .expect("port row for nginx");
    assert_eq!(port_row.status, "In use by this service");
    assert!(port_row.in_use);
    let conf = std::fs::read_to_string(&conf_path).unwrap();
    assert!(
        conf.contains(&format!("listen 127.0.0.1:{port};")),
        "{conf}"
    );

    // 3. Serves the generated index page.
    let page = http_get(port, "/");
    assert!(page.starts_with("HTTP/1.1 200"), "page: {page}");
    assert!(page.contains("Devora Nginx is running"), "page: {page}");

    // 4. Logs are written and readable.
    let access_log = data_dir.join("logs").join("access.log");
    assert!(
        wait_until(Duration::from_secs(5), || {
            std::fs::read_to_string(&access_log)
                .map(|text| text.contains("GET / HTTP/1.1"))
                .unwrap_or(false)
        }),
        "access log should record the request: {}",
        std::fs::read_to_string(&access_log).unwrap_or_default()
    );
    let events = run(
        &runtime,
        &mut core,
        AppCommand::ReadServiceLogs { id: id.clone() },
    );
    let (_stdout, _stderr, log_dir) = logs_event(&events).expect("logs event");
    assert!(Path::new(&log_dir).is_dir(), "log dir {log_dir}");
    assert!(data_dir.join("logs").join("error.log").is_file());

    // 5. Reload via `nginx -s reload` keeps the same master process.
    let marker = data_dir.join("www").join("reload-check.txt");
    std::fs::write(&marker, "reloaded-ok").unwrap();
    let events = run(
        &runtime,
        &mut core,
        AppCommand::ReloadService { id: id.clone() },
    );
    assert!(
        notice(&events).unwrap_or("").contains("reloaded"),
        "expected reload notice: {events:?}"
    );
    assert!(process::is_process_alive(pid));
    assert_eq!(
        core.snapshot()
            .unwrap()
            .services
            .iter()
            .find(|service| service.id == id)
            .unwrap()
            .pid,
        Some(pid)
    );
    let marker_page = http_get(port, "/reload-check.txt");
    assert!(
        marker_page.starts_with("HTTP/1.1 200"),
        "marker response: {marker_page}"
    );
    assert!(marker_page.ends_with("reloaded-ok"), "{marker_page}");

    // 6. Restart stops and starts cleanly with a new PID.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RestartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("nginx restart failed: {message}");
    }
    let state = last_state(&events).expect("state after restart");
    let restarted = state
        .services
        .iter()
        .find(|service| service.id == id)
        .unwrap()
        .clone();
    assert_eq!(restarted.status, ServiceStatus::Running);
    let new_pid = restarted.pid.expect("restarted nginx has a PID");
    assert_ne!(new_pid, pid, "restart should spawn a new process");
    guard.release();
    guard.track(new_pid);
    assert!(process::is_process_alive(new_pid));
    assert!(
        wait_until(Duration::from_secs(3), || !process::is_process_alive(pid)),
        "previous nginx process {pid} should have exited"
    );
    let page = http_get(port, "/");
    assert!(
        page.starts_with("HTTP/1.1 200"),
        "page after restart: {page}"
    );
    assert!(
        page.contains("Devora Nginx is running"),
        "page after restart: {page}"
    );
    let pid = new_pid;

    // 7. Clean stop via `nginx -s quit` releases the port and removes the PID file.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StopService { id: id.clone() },
    );
    assert!(
        notice(&events).unwrap_or("").contains("stopped"),
        "expected stop notice: {events:?}"
    );
    let state = last_state(&events).expect("state after stop");
    let view = state
        .services
        .iter()
        .find(|service| service.id == id)
        .unwrap();
    assert_eq!(view.status, ServiceStatus::Stopped);
    assert!(view.pid.is_none());
    assert!(!view.can_reload);
    guard.release();
    assert!(
        wait_until(Duration::from_secs(3), || !process::is_process_alive(pid)),
        "nginx process {pid} should have exited"
    );
    assert!(
        TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "port {port} should be free after stop"
    );
    assert!(
        wait_until(Duration::from_secs(3), || !data_dir
            .join("nginx.pid")
            .exists()),
        "nginx.pid should be removed after quit"
    );
}

#[test]
#[ignore = "requires local MariaDB binaries (mariadbd, mariadb-install-db, mariadb-admin)"]
fn mariadb_detect_register_isolated_init_start_query_logs_and_stop() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("devora");
    let runtime = new_runtime();
    let mut core = open_core(&root);
    let mut guard = ProcessGuard::new(ProcessSignal::Terminate);

    // 1. Detect and register external MariaDB; datadir is initialized in isolation.
    let state = core.snapshot().unwrap();
    let detected = state
        .detected_services
        .iter()
        .find(|detected| detected.service_type == ServiceType::Mariadb)
        .expect("MariaDB should be detected on this machine")
        .clone();
    assert!(!detected.version.is_empty());
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RegisterDetectedService {
            service_type: ServiceType::Mariadb,
            binary_path: detected.binary_path.clone(),
        },
    );
    assert!(
        notice(&events).unwrap_or("").contains("registered"),
        "expected register notice: {events:?}"
    );
    let state = last_state(&events).expect("state after register");
    let service = state
        .services
        .iter()
        .find(|service| service.service_type == ServiceType::Mariadb)
        .expect("registered mariadb")
        .clone();
    assert_eq!(service.source, InstallSource::External);
    let id = service.id.clone();
    let data_dir = PathBuf::from(&service.data_dir);
    let conf_path = PathBuf::from(&service.config_path);
    assert_eq!(conf_path, data_dir.join("my.cnf"));
    let datadir = data_dir.join("data");
    assert!(
        datadir.join("mysql").is_dir(),
        "mariadb-install-db should initialize {}",
        datadir.display()
    );
    assert!(!data_dir.join("mysqld.pid").exists());
    let conf = std::fs::read_to_string(&conf_path).unwrap();
    assert!(conf.contains("bind-address=127.0.0.1"), "{conf}");
    assert!(conf.contains("port=3306"), "{conf}");
    assert!(
        conf.contains(&format!("datadir={}", datadir.display())),
        "{conf}"
    );

    // 2. Move to a free port and start the isolated server.
    let port = free_port();
    let events = run(
        &runtime,
        &mut core,
        AppCommand::UpdateServicePorts {
            id: id.clone(),
            port1: port,
            port2: None,
        },
    );
    assert!(notice(&events).is_some(), "expected notice: {events:?}");

    let events = run(
        &runtime,
        &mut core,
        AppCommand::StartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("mariadb start failed: {message}");
    }
    let state = last_state(&events).expect("state after start");
    let view = state
        .services
        .iter()
        .find(|service| service.id == id)
        .unwrap()
        .clone();
    assert_eq!(view.status, ServiceStatus::Running);
    let pid = view.pid.expect("running mariadb has a PID");
    guard.track(pid);
    assert!(process::is_process_alive(pid));
    assert_eq!(
        view.connection_uri,
        format!("mysql://root@127.0.0.1:{port}/")
    );
    let port_row = state
        .port_rows
        .iter()
        .find(|row| row.port == port && row.service_name == view.name)
        .expect("port row for mariadb");
    assert_eq!(port_row.status, "In use by this service");
    assert!(port_row.in_use);
    let conf = std::fs::read_to_string(&conf_path).unwrap();
    assert!(conf.contains(&format!("port={port}")), "{conf}");

    // 3. Accepts real SQL through the bundled client over TCP.
    let bin_dir = Path::new(&detected.binary_path)
        .parent()
        .unwrap()
        .to_path_buf();
    let client = if bin_dir.join("mariadb").is_file() {
        bin_dir.join("mariadb")
    } else {
        PathBuf::from("mariadb")
    };
    let port_arg = port.to_string();
    let output = Command::new(&client)
        .args([
            "-h",
            "127.0.0.1",
            "-P",
            &port_arg,
            "-u",
            "root",
            "-N",
            "-B",
            "-e",
            "CREATE DATABASE devora_probe; USE devora_probe; CREATE TABLE t(id INT); INSERT INTO t VALUES (42); SELECT id FROM t;",
        ])
        .output()
        .expect("mariadb client should be runnable");
    assert!(
        output.status.success(),
        "mariadb query failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");

    // 4. Restart reuses the existing datadir; data survives and a new PID runs.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::RestartService { id: id.clone() },
    );
    if let Some(message) = error(&events) {
        panic!("mariadb restart failed: {message}");
    }
    let state = last_state(&events).expect("state after restart");
    let restarted = state
        .services
        .iter()
        .find(|service| service.id == id)
        .unwrap()
        .clone();
    assert_eq!(restarted.status, ServiceStatus::Running);
    let new_pid = restarted.pid.expect("restarted mariadb has a PID");
    assert_ne!(new_pid, pid, "restart should spawn a new process");
    guard.release();
    guard.track(new_pid);
    assert!(process::is_process_alive(new_pid));
    assert!(
        wait_until(Duration::from_secs(3), || !process::is_process_alive(pid)),
        "previous mariadb process {pid} should have exited"
    );
    let output = Command::new(&client)
        .args([
            "-h",
            "127.0.0.1",
            "-P",
            &port_arg,
            "-u",
            "root",
            "-N",
            "-B",
            "-e",
            "SELECT id FROM devora_probe.t;",
        ])
        .output()
        .expect("mariadb client should be runnable");
    assert!(
        output.status.success(),
        "mariadb query after restart failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");
    let pid = new_pid;

    // 5. Logs are written to the isolated directory and readable through core.
    let error_log = data_dir.join("logs").join("error.log");
    assert!(
        wait_until(Duration::from_secs(5), || {
            std::fs::read_to_string(&error_log)
                .map(|text| text.to_ascii_lowercase().contains("ready for connections"))
                .unwrap_or(false)
        }),
        "error log should report readiness: {}",
        std::fs::read_to_string(&error_log).unwrap_or_default()
    );
    let events = run(
        &runtime,
        &mut core,
        AppCommand::ReadServiceLogs { id: id.clone() },
    );
    let (_stdout, _stderr, log_dir) = logs_event(&events).expect("logs event");
    assert!(Path::new(&log_dir).is_dir(), "log dir {log_dir}");

    // 6. Clean shutdown via mariadb-admin; PID file is removed and port freed.
    let events = run(
        &runtime,
        &mut core,
        AppCommand::StopService { id: id.clone() },
    );
    assert!(
        notice(&events).unwrap_or("").contains("stopped"),
        "expected stop notice: {events:?}"
    );
    let state = last_state(&events).expect("state after stop");
    let view = state
        .services
        .iter()
        .find(|service| service.id == id)
        .unwrap();
    assert_eq!(view.status, ServiceStatus::Stopped);
    assert!(view.pid.is_none());
    guard.release();
    assert!(
        wait_until(Duration::from_secs(3), || !process::is_process_alive(pid)),
        "mariadb process {pid} should have exited"
    );
    assert!(
        wait_until(Duration::from_secs(3), || !data_dir
            .join("mysqld.pid")
            .exists()),
        "mysqld.pid should be removed after clean shutdown"
    );
    assert!(
        TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "port {port} should be free after stop"
    );
}
