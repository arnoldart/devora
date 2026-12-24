//! Child process supervisor: direct spawning without a shell, log capture to
//! files, PID identity verification, graceful/custom/force stop, startup
//! reconciliation, and log tail reading.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use devora_database::{Database, DatabaseError};
use devora_domain::{ProcessRecord, ProcessStatus};
use devora_platform::process::{self as platform_process, ProcessMatch};
use devora_platform::ProcessSignal;
use tokio::process::{Child, Command};
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSpec {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub working_dir: Option<PathBuf>,
}

impl ProcessSpec {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            args: Vec::new(),
            env: Vec::new(),
            working_dir: None,
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn working_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopStrategy {
    Signal {
        signal: ProcessSignal,
        timeout: Duration,
    },
    CustomCommand {
        program: PathBuf,
        args: Vec<String>,
        timeout: Duration,
        fallback_signal: ProcessSignal,
        fallback_timeout: Duration,
    },
}

impl StopStrategy {
    pub fn signal(signal: ProcessSignal, timeout: Duration) -> Self {
        Self::Signal { signal, timeout }
    }
}

#[derive(Debug, Clone)]
pub struct SpawnRequest {
    pub owner_type: String,
    pub owner_id: String,
    pub spec: ProcessSpec,
    pub log_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessExit {
    pub record_id: String,
    pub owner_type: String,
    pub owner_id: String,
    pub status: ProcessStatus,
    pub exit_code: Option<i32>,
    /// True when the record was stale (PID reused or identity mismatch).
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogTail {
    pub stdout: String,
    pub stderr: String,
}

impl LogTail {
    pub fn combined(&self) -> String {
        format!(
            "=== stdout ===\n{}\n=== stderr ===\n{}",
            self.stdout, self.stderr
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("failed to spawn {program}: {source}")]
    Spawn {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("process {program} exited immediately with code {exit_code:?}: {stderr}")]
    ExitedEarly {
        program: PathBuf,
        exit_code: Option<i32>,
        stderr: String,
    },
    #[error("spawned process did not report a PID")]
    MissingPid,
    #[error("failed to prepare log directory {path}: {source}")]
    LogDirectory {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to open log file {path}: {source}")]
    LogFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to inspect process PID {pid}: {source}")]
    Wait {
        pid: u32,
        #[source]
        source: std::io::Error,
    },
    #[error("process identity check failed for PID {pid}: {reason}; no signal was sent")]
    IdentityMismatch { pid: u32, reason: String },
    #[error("failed to signal PID {pid}: {source}")]
    Signal {
        pid: u32,
        #[source]
        source: devora_platform::PlatformError,
    },
    #[error("failed to run stop command {program}: {source}")]
    StopCommand {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("process PID {pid} did not stop within {timeout_secs}s")]
    StopTimeout { pid: u32, timeout_secs: u64 },
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

#[derive(Default)]
pub struct ProcessManager {
    children: HashMap<String, Child>,
}

impl ProcessManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Spawn a process directly (never through a shell), redirect stdout and
    /// stderr to files in `log_dir`, and persist a `ProcessRecord`.
    pub async fn spawn(
        &mut self,
        db: &Database,
        request: SpawnRequest,
    ) -> Result<ProcessRecord, ProcessError> {
        let log_dir = &request.log_dir;
        std::fs::create_dir_all(log_dir).map_err(|source| ProcessError::LogDirectory {
            path: log_dir.clone(),
            source,
        })?;
        let stdout_path = log_dir.join("stdout.log");
        let stderr_path = log_dir.join("stderr.log");
        let stdout_file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&stdout_path)
            .map_err(|source| ProcessError::LogFile {
                path: stdout_path.clone(),
                source,
            })?;
        let stderr_file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&stderr_path)
            .map_err(|source| ProcessError::LogFile {
                path: stderr_path.clone(),
                source,
            })?;

        let mut command = Command::new(&request.spec.executable);
        command.args(&request.spec.args);
        for (key, value) in &request.spec.env {
            command.env(key, value);
        }
        if let Some(working_dir) = &request.spec.working_dir {
            command.current_dir(working_dir);
        }
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(stdout_file))
            .stderr(std::process::Stdio::from(stderr_file));

        let mut child = command.spawn().map_err(|source| ProcessError::Spawn {
            program: request.spec.executable.clone(),
            source,
        })?;
        let pid = child.id().ok_or(ProcessError::MissingPid)?;

        // Give the process a short grace period to catch immediate startup
        // failures (bad flags, missing files) with a useful stderr message.
        tokio::time::sleep(Duration::from_millis(80)).await;
        if let Some(status) = child
            .try_wait()
            .map_err(|source| ProcessError::Wait { pid, source })?
        {
            let stderr = read_tail(&stderr_path, 30);
            return Err(ProcessError::ExitedEarly {
                program: request.spec.executable.clone(),
                exit_code: status.code(),
                stderr,
            });
        }

        let mut start_token = None;
        for _ in 0..5 {
            start_token = platform_process::process_start_token(pid);
            if start_token.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let record = ProcessRecord {
            id: next_process_id(),
            owner_type: request.owner_type,
            owner_id: request.owner_id,
            pid,
            process_start_token: start_token,
            executable_path: request.spec.executable.to_string_lossy().to_string(),
            args: request.spec.args.clone(),
            status: ProcessStatus::Running,
            started_at: now_rfc3339(),
            stopped_at: None,
            exit_code: None,
        };

        if let Err(error) = db.processes().insert(&record) {
            let _ = child.start_kill();
            return Err(error.into());
        }
        self.children.insert(record.id.clone(), child);
        tracing::info!(
            process_id = %record.id,
            owner_type = %record.owner_type,
            owner_id = %record.owner_id,
            pid = record.pid,
            "Process spawned"
        );
        Ok(record)
    }

    pub fn is_managed(&self, process_id: &str) -> bool {
        self.children.contains_key(process_id)
    }

    /// Poll managed children and active records not owned by this instance.
    /// Returns only records whose state changed.
    pub fn poll(&mut self, db: &Database) -> Vec<ProcessExit> {
        let mut exits = Vec::new();

        let child_ids: Vec<String> = self.children.keys().cloned().collect();
        for record_id in child_ids {
            let outcome = match self.children.get_mut(&record_id) {
                Some(child) => child.try_wait(),
                None => continue,
            };
            match outcome {
                Ok(Some(status)) => {
                    self.children.remove(&record_id);
                    let exit_code = status.code();
                    let final_status = if status.success() {
                        ProcessStatus::Stopped
                    } else {
                        ProcessStatus::Failed
                    };
                    if let Ok(Some(record)) = db.processes().find_by_id(&record_id) {
                        let _ = db
                            .processes()
                            .mark_finished(&record_id, final_status, exit_code);
                        exits.push(ProcessExit {
                            record_id,
                            owner_type: record.owner_type,
                            owner_id: record.owner_id,
                            status: final_status,
                            exit_code,
                            stale: false,
                        });
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(process_id = %record_id, %error, "Failed to poll child process");
                }
            }
        }

        if let Ok(active) = db.processes().find_active() {
            for record in active {
                if self.children.contains_key(&record.id) {
                    continue;
                }
                let verdict = platform_process::verify_process(
                    record.pid,
                    record.process_start_token.as_deref(),
                    Some(&record.executable_path),
                );
                match verdict {
                    ProcessMatch::Alive => {}
                    ProcessMatch::Dead => {
                        let final_status = if record.status == ProcessStatus::Stopping {
                            ProcessStatus::Stopped
                        } else {
                            ProcessStatus::Failed
                        };
                        let _ = db.processes().mark_finished(&record.id, final_status, None);
                        exits.push(ProcessExit {
                            record_id: record.id,
                            owner_type: record.owner_type,
                            owner_id: record.owner_id,
                            status: final_status,
                            exit_code: None,
                            stale: false,
                        });
                    }
                    ProcessMatch::Mismatch { reason } => {
                        tracing::warn!(
                            pid = record.pid,
                            %reason,
                            "Stale process record detected; marking stopped without signalling"
                        );
                        let _ =
                            db.processes()
                                .mark_finished(&record.id, ProcessStatus::Stopped, None);
                        exits.push(ProcessExit {
                            record_id: record.id,
                            owner_type: record.owner_type,
                            owner_id: record.owner_id,
                            status: ProcessStatus::Stopped,
                            exit_code: None,
                            stale: true,
                        });
                    }
                }
            }
        }

        exits
    }

    /// Reconcile active process records on application startup.
    pub fn reconcile(&mut self, db: &Database) -> Vec<ProcessExit> {
        if let Ok(active) = db.processes().find_active() {
            for record in active {
                if record.status == ProcessStatus::Running {
                    continue;
                }
                let verdict = platform_process::verify_process(
                    record.pid,
                    record.process_start_token.as_deref(),
                    Some(&record.executable_path),
                );
                if verdict == ProcessMatch::Alive {
                    let _ = db
                        .processes()
                        .update_status(&record.id, ProcessStatus::Running);
                }
            }
        }
        self.poll(db)
    }

    /// Gracefully stop a process using the adapter's strategy. Never signals a
    /// PID whose identity does not match the stored record.
    pub async fn stop(
        &mut self,
        db: &Database,
        record: &ProcessRecord,
        strategy: &StopStrategy,
    ) -> Result<ProcessExit, ProcessError> {
        let verdict = platform_process::verify_process(
            record.pid,
            record.process_start_token.as_deref(),
            Some(&record.executable_path),
        );
        match verdict {
            ProcessMatch::Dead => {
                self.children.remove(&record.id);
                db.processes()
                    .mark_finished(&record.id, ProcessStatus::Stopped, None)?;
                return Ok(exit_for(record, ProcessStatus::Stopped, None, false));
            }
            ProcessMatch::Mismatch { reason } => {
                // Never signal a PID that no longer belongs to Devora.
                self.children.remove(&record.id);
                db.processes()
                    .mark_finished(&record.id, ProcessStatus::Stopped, None)?;
                return Err(ProcessError::IdentityMismatch {
                    pid: record.pid,
                    reason,
                });
            }
            ProcessMatch::Alive => {}
        }

        db.processes()
            .update_status(&record.id, ProcessStatus::Stopping)?;
        let token = record.process_start_token.as_deref();

        match strategy {
            StopStrategy::Signal { signal, timeout } => {
                platform_process::send_signal(record.pid, *signal).map_err(|source| {
                    ProcessError::Signal {
                        pid: record.pid,
                        source,
                    }
                })?;
                match self
                    .wait_for_exit(&record.id, record.pid, token, *timeout)
                    .await
                {
                    Some(exit_code) => {
                        db.processes().mark_finished(
                            &record.id,
                            ProcessStatus::Stopped,
                            exit_code,
                        )?;
                        Ok(exit_for(record, ProcessStatus::Stopped, exit_code, false))
                    }
                    None => Err(ProcessError::StopTimeout {
                        pid: record.pid,
                        timeout_secs: timeout.as_secs(),
                    }),
                }
            }
            StopStrategy::CustomCommand {
                program,
                args,
                timeout,
                fallback_signal,
                fallback_timeout,
            } => {
                let mut command = Command::new(program);
                command
                    .args(args)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                match command.spawn() {
                    Ok(child) => {
                        match tokio::time::timeout(*timeout, child.wait_with_output()).await {
                            Ok(Ok(output)) => {
                                if !output.status.success() {
                                    tracing::warn!(
                                        program = %program.display(),
                                        status = %output.status,
                                        stderr = %String::from_utf8_lossy(&output.stderr),
                                        "Custom stop command failed; falling back to signal"
                                    );
                                }
                            }
                            Ok(Err(error)) => {
                                tracing::warn!(program = %program.display(), %error, "Custom stop command failed; falling back to signal");
                            }
                            Err(_) => {
                                tracing::warn!(program = %program.display(), "Custom stop command timed out; falling back to signal");
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!(program = %program.display(), %error, "Failed to run custom stop command; falling back to signal");
                    }
                }

                if let Some(exit_code) = self
                    .wait_for_exit(&record.id, record.pid, token, *fallback_timeout)
                    .await
                {
                    db.processes()
                        .mark_finished(&record.id, ProcessStatus::Stopped, exit_code)?;
                    return Ok(exit_for(record, ProcessStatus::Stopped, exit_code, false));
                }

                platform_process::send_signal(record.pid, *fallback_signal).map_err(|source| {
                    ProcessError::Signal {
                        pid: record.pid,
                        source,
                    }
                })?;
                match self
                    .wait_for_exit(&record.id, record.pid, token, *fallback_timeout)
                    .await
                {
                    Some(exit_code) => {
                        db.processes().mark_finished(
                            &record.id,
                            ProcessStatus::Stopped,
                            exit_code,
                        )?;
                        Ok(exit_for(record, ProcessStatus::Stopped, exit_code, false))
                    }
                    None => Err(ProcessError::StopTimeout {
                        pid: record.pid,
                        timeout_secs: fallback_timeout.as_secs(),
                    }),
                }
            }
        }
    }

    /// Force-kill a verified process. Only use when graceful stop timed out.
    pub async fn force_kill(
        &mut self,
        db: &Database,
        record: &ProcessRecord,
    ) -> Result<ProcessExit, ProcessError> {
        let verdict = platform_process::verify_process(
            record.pid,
            record.process_start_token.as_deref(),
            Some(&record.executable_path),
        );
        match verdict {
            ProcessMatch::Dead => {
                self.children.remove(&record.id);
                db.processes()
                    .mark_finished(&record.id, ProcessStatus::Stopped, None)?;
                return Ok(exit_for(record, ProcessStatus::Stopped, None, false));
            }
            ProcessMatch::Mismatch { reason } => {
                self.children.remove(&record.id);
                db.processes()
                    .mark_finished(&record.id, ProcessStatus::Stopped, None)?;
                return Err(ProcessError::IdentityMismatch {
                    pid: record.pid,
                    reason,
                });
            }
            ProcessMatch::Alive => {}
        }

        db.processes()
            .update_status(&record.id, ProcessStatus::Stopping)?;
        platform_process::send_signal(record.pid, ProcessSignal::Kill).map_err(|source| {
            ProcessError::Signal {
                pid: record.pid,
                source,
            }
        })?;
        let timeout = Duration::from_secs(3);
        match self
            .wait_for_exit(
                &record.id,
                record.pid,
                record.process_start_token.as_deref(),
                timeout,
            )
            .await
        {
            Some(exit_code) => {
                db.processes()
                    .mark_finished(&record.id, ProcessStatus::Stopped, exit_code)?;
                Ok(exit_for(record, ProcessStatus::Stopped, exit_code, false))
            }
            None => Err(ProcessError::StopTimeout {
                pid: record.pid,
                timeout_secs: timeout.as_secs(),
            }),
        }
    }

    async fn wait_for_exit(
        &mut self,
        record_id: &str,
        pid: u32,
        start_token: Option<&str>,
        timeout: Duration,
    ) -> Option<Option<i32>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(child) = self.children.get_mut(record_id) {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        self.children.remove(record_id);
                        return Some(status.code());
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(process_id = %record_id, %error, "Failed to poll child during stop");
                    }
                }
            }

            match platform_process::verify_process(pid, start_token, None) {
                ProcessMatch::Dead | ProcessMatch::Mismatch { .. } => {
                    if let Some(mut child) = self.children.remove(record_id) {
                        if let Ok(Some(status)) = child.try_wait() {
                            return Some(status.code());
                        }
                    }
                    return Some(None);
                }
                ProcessMatch::Alive => {}
            }

            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn log_paths(log_dir: &Path) -> (PathBuf, PathBuf) {
        (log_dir.join("stdout.log"), log_dir.join("stderr.log"))
    }

    /// Read the last `max_lines` lines of stdout and stderr logs.
    pub fn tail_logs(&self, log_dir: &Path, max_lines: usize) -> LogTail {
        let (stdout, stderr) = Self::log_paths(log_dir);
        LogTail {
            stdout: read_tail(&stdout, max_lines),
            stderr: read_tail(&stderr, max_lines),
        }
    }
}

fn exit_for(
    record: &ProcessRecord,
    status: ProcessStatus,
    exit_code: Option<i32>,
    stale: bool,
) -> ProcessExit {
    ProcessExit {
        record_id: record.id.clone(),
        owner_type: record.owner_type.clone(),
        owner_id: record.owner_id.clone(),
        status,
        exit_code,
        stale,
    }
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn next_process_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("proc-{}-{}", Utc::now().timestamp_millis(), counter)
}

fn read_tail(path: &Path, max_lines: usize) -> String {
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    const MAX_BYTES: u64 = 128 * 1024;
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let start = len.saturating_sub(MAX_BYTES);
    if start > 0 {
        let _ = file.seek(SeekFrom::Start(start));
    }
    let mut buffer = Vec::new();
    let _ = file.read_to_end(&mut buffer);
    let text = String::from_utf8_lossy(&buffer);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && lines.len() > 1 {
        // The first line may be truncated; drop it.
        lines.remove(0);
    }
    let start_index = lines.len().saturating_sub(max_lines);
    lines[start_index..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::process::Command as StdCommand;

    #[cfg(unix)]
    fn base_record(
        id: &str,
        pid: u32,
        token: Option<String>,
        status: ProcessStatus,
    ) -> ProcessRecord {
        ProcessRecord {
            id: id.to_string(),
            owner_type: "service".to_string(),
            owner_id: "svc-test".to_string(),
            pid,
            process_start_token: token,
            executable_path: "/bin/sleep".to_string(),
            args: vec!["30".to_string()],
            status,
            started_at: now_rfc3339(),
            stopped_at: None,
            exit_code: None,
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawn_captures_logs_and_stops_cleanly() {
        let db = Database::open_in_memory().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let log_dir = temp.path().join("logs");
        let mut manager = ProcessManager::new();

        let request = SpawnRequest {
            owner_type: "service".to_string(),
            owner_id: "svc-mailpit".to_string(),
            spec: ProcessSpec::new("/bin/sh").args([
                "-c",
                "echo hello-out; echo hello-err >&2; while true; do sleep 0.1; done",
            ]),
            log_dir: log_dir.clone(),
        };
        let record = manager.spawn(&db, request).await.unwrap();
        assert!(platform_process::is_process_alive(record.pid));
        assert_eq!(record.status, ProcessStatus::Running);
        assert!(record.process_start_token.is_some());
        assert!(manager.is_managed(&record.id));

        let mut captured = false;
        for _ in 0..40 {
            let tail = manager.tail_logs(&log_dir, 50);
            if tail.stdout.contains("hello-out") && tail.stderr.contains("hello-err") {
                captured = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(captured, "stdout/stderr logs should be captured to files");

        let strategy = StopStrategy::signal(ProcessSignal::Terminate, Duration::from_secs(5));
        let exit = manager.stop(&db, &record, &strategy).await.unwrap();
        assert_eq!(exit.status, ProcessStatus::Stopped);
        assert!(!platform_process::is_process_alive(record.pid));

        let stored = db.processes().find_by_id(&record.id).unwrap().unwrap();
        assert_eq!(stored.status, ProcessStatus::Stopped);
        assert!(stored.stopped_at.is_some());
        assert!(!manager.is_managed(&record.id));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stale_record_never_signals_unrelated_process() {
        let db = Database::open_in_memory().unwrap();
        let mut orphan = StdCommand::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = orphan.id();
        let record = base_record(
            "proc-stale",
            pid,
            Some("bogus-start-token".to_string()),
            ProcessStatus::Running,
        );
        db.processes().insert(&record).unwrap();

        let mut manager = ProcessManager::new();
        let strategy = StopStrategy::signal(ProcessSignal::Terminate, Duration::from_secs(1));
        let error = manager.stop(&db, &record, &strategy).await.unwrap_err();
        assert!(matches!(error, ProcessError::IdentityMismatch { .. }));
        assert!(
            platform_process::is_process_alive(pid),
            "unrelated process must stay alive"
        );

        let stored = db.processes().find_by_id("proc-stale").unwrap().unwrap();
        assert_eq!(stored.status, ProcessStatus::Stopped);

        let _ = platform_process::send_signal(pid, ProcessSignal::Kill);
        let _ = orphan.wait();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reconcile_marks_dead_and_stale_records_without_killing() {
        let db = Database::open_in_memory().unwrap();
        let mut manager = ProcessManager::new();

        // Dead PID record.
        let mut exited = StdCommand::new("/bin/sleep").arg("0").spawn().unwrap();
        let dead_pid = exited.id();
        let _ = exited.wait();
        db.processes()
            .insert(&base_record(
                "proc-dead",
                dead_pid,
                Some("some-token".to_string()),
                ProcessStatus::Running,
            ))
            .unwrap();

        // Alive record with matching token stays running.
        let mut alive = StdCommand::new("/bin/sleep").arg("30").spawn().unwrap();
        let alive_pid = alive.id();
        let token = platform_process::process_start_token(alive_pid).unwrap();
        db.processes()
            .insert(&base_record(
                "proc-alive",
                alive_pid,
                Some(token),
                ProcessStatus::Running,
            ))
            .unwrap();

        // Alive process with mismatched token is stale and must not be killed.
        let mut orphan = StdCommand::new("/bin/sleep").arg("30").spawn().unwrap();
        let orphan_pid = orphan.id();
        db.processes()
            .insert(&base_record(
                "proc-stale",
                orphan_pid,
                Some("wrong-token".to_string()),
                ProcessStatus::Running,
            ))
            .unwrap();

        let changes = manager.reconcile(&db);
        assert_eq!(changes.len(), 2);

        assert_eq!(
            db.processes()
                .find_by_id("proc-dead")
                .unwrap()
                .unwrap()
                .status,
            ProcessStatus::Failed
        );
        assert_eq!(
            db.processes()
                .find_by_id("proc-alive")
                .unwrap()
                .unwrap()
                .status,
            ProcessStatus::Running
        );
        let stale = db.processes().find_by_id("proc-stale").unwrap().unwrap();
        assert_eq!(stale.status, ProcessStatus::Stopped);
        assert!(platform_process::is_process_alive(orphan_pid));

        let _ = platform_process::send_signal(alive_pid, ProcessSignal::Kill);
        let _ = platform_process::send_signal(orphan_pid, ProcessSignal::Kill);
        let _ = alive.wait();
        let _ = orphan.wait();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn custom_stop_command_stops_process() {
        let db = Database::open_in_memory().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let mut manager = ProcessManager::new();
        let record = manager
            .spawn(
                &db,
                SpawnRequest {
                    owner_type: "service".to_string(),
                    owner_id: "svc-pg".to_string(),
                    spec: ProcessSpec::new("/bin/sleep").args(["30"]),
                    log_dir: temp.path().join("logs"),
                },
            )
            .await
            .unwrap();

        let strategy = StopStrategy::CustomCommand {
            program: PathBuf::from("/bin/kill"),
            args: vec!["-TERM".to_string(), record.pid.to_string()],
            timeout: Duration::from_secs(5),
            fallback_signal: ProcessSignal::Interrupt,
            fallback_timeout: Duration::from_secs(5),
        };
        let exit = manager.stop(&db, &record, &strategy).await.unwrap();
        assert_eq!(exit.status, ProcessStatus::Stopped);
        assert!(!platform_process::is_process_alive(record.pid));
    }

    #[test]
    fn tail_logs_returns_last_lines() {
        let temp = tempfile::tempdir().unwrap();
        let (stdout, stderr) = ProcessManager::log_paths(temp.path());
        let contents: String = (1..=10).map(|n| format!("line-{n}\n")).collect();
        std::fs::write(&stdout, contents).unwrap();
        std::fs::write(&stderr, "err-a\nerr-b\n").unwrap();

        let manager = ProcessManager::new();
        let tail = manager.tail_logs(temp.path(), 3);
        assert_eq!(tail.stdout, "line-8\nline-9\nline-10");
        assert_eq!(tail.stderr, "err-a\nerr-b");
        assert!(tail.combined().contains("=== stdout ==="));
    }
}
