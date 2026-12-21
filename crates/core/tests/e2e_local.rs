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
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use devora_config::AppConfig;
use devora_core::{AppCommand, AppCore, AppEvent, AppState};
use devora_domain::{InstallSource, ServiceStatus, ServiceType};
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
        AppEvent::StateUpdated(state) => Some(state),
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
