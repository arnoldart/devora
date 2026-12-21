//! Cross-platform helpers to inspect and signal OS processes.
//!
//! These helpers back the process manager's identity verification: before a
//! signal is sent to a PID, the PID must still be alive and its start token and
//! executable must match what Devora recorded when it spawned the process.

use std::path::{Path, PathBuf};

use crate::PlatformError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSignal {
    /// Graceful termination (`SIGTERM` on Unix).
    Terminate,
    /// Fast interrupt (`SIGINT` on Unix, used for PostgreSQL fast shutdown).
    Interrupt,
    /// Forced termination (`SIGKILL` on Unix).
    Kill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessMatch {
    Alive,
    Dead,
    Mismatch { reason: String },
}

/// Return true if a process with `pid` currently exists.
pub fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if result == 0 {
            return true;
        }
        matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPERM)
        )
    }

    #[cfg(windows)]
    {
        windows_process_exists(pid)
    }

    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// OS-provided process start token used to detect PID reuse.
pub fn process_start_token(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }

    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("ps")
            .args(["-o", "lstart=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let raw = String::from_utf8_lossy(&output.stdout);
        let token = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        (!token.is_empty()).then_some(token)
    }

    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let end_of_comm = stat.rfind(')')?;
        let rest = &stat[end_of_comm + 1..];
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // Field 22 (starttime) is at index 19 after the command field.
        fields.get(19).map(|value| (*value).to_string())
    }

    #[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
    {
        let output = std::process::Command::new("ps")
            .args(["-o", "lstart=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let raw = String::from_utf8_lossy(&output.stdout);
        let token = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        (!token.is_empty()).then_some(token)
    }

    #[cfg(windows)]
    {
        windows_process_start_token(pid)
    }

    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Best-effort path of the executable for a running process.
pub fn process_executable(pid: u32) -> Option<PathBuf> {
    if pid == 0 {
        return None;
    }

    #[cfg(target_os = "macos")]
    {
        // `ps -o comm=` returns the (possibly rewritten) process title for
        // processes such as nginx that call setproctitle, so prefer the
        // kernel-provided executable path via proc_pidpath.
        let mut buffer = [0u8; 4096];
        let len = unsafe {
            libc::proc_pidpath(
                pid as libc::pid_t,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
            )
        };
        if len > 0 {
            let path = String::from_utf8_lossy(&buffer[..len as usize])
                .trim()
                .to_string();
            if !path.is_empty() {
                return Some(PathBuf::from(path));
            }
        }
        ps_process_title(pid).map(PathBuf::from)
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            return Some(path);
        }
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        let comm = comm.trim();
        (!comm.is_empty()).then(|| PathBuf::from(comm))
    }

    #[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
    {
        let output = std::process::Command::new("ps")
            .args(["-o", "comm=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!path.is_empty()).then(|| PathBuf::from(path))
    }

    #[cfg(windows)]
    {
        windows_process_executable(pid)
    }

    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Verify that `pid` still refers to the same process Devora recorded.
pub fn verify_process(
    pid: u32,
    expected_start_token: Option<&str>,
    expected_executable: Option<&str>,
) -> ProcessMatch {
    if !is_process_alive(pid) {
        return ProcessMatch::Dead;
    }

    if let Some(expected) = expected_start_token {
        match process_start_token(pid) {
            Some(actual) if actual == expected => {}
            Some(actual) => {
                return ProcessMatch::Mismatch {
                    reason: format!(
                        "process start token changed (expected {expected:?}, found {actual:?}); PID was reused"
                    ),
                };
            }
            None => {
                return ProcessMatch::Mismatch {
                    reason: "unable to read process start token for identity verification"
                        .to_string(),
                };
            }
        }
    }

    if let Some(expected) = expected_executable {
        if !expected.is_empty() {
            let expected_path = Path::new(expected);
            let actual = process_executable(pid);
            let mut matched = actual
                .as_deref()
                .map(|actual| same_executable(actual, expected_path))
                .unwrap_or(false);
            #[cfg(target_os = "macos")]
            if !matched {
                // /bin/sh may exec /bin/bash, so proc_pidpath reports the
                // exec'd binary while `ps` still reports the spawned path.
                if let Some(title) = ps_process_title(pid) {
                    let first = title.split_whitespace().next().unwrap_or(title.as_str());
                    matched = same_executable(Path::new(first), expected_path);
                }
            }
            if !matched {
                return match actual {
                    Some(actual) => ProcessMatch::Mismatch {
                        reason: format!(
                            "executable mismatch (expected {expected:?}, found {:?})",
                            actual.display().to_string()
                        ),
                    },
                    None => ProcessMatch::Mismatch {
                        reason: "unable to read executable path for identity verification"
                            .to_string(),
                    },
                };
            }
        }
    }

    ProcessMatch::Alive
}

#[cfg(target_os = "macos")]
fn ps_process_title(pid: u32) -> Option<String> {
    let output = std::process::Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let title = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!title.is_empty()).then_some(title)
}

fn same_executable(actual: &Path, expected: &Path) -> bool {
    if actual == expected {
        return true;
    }
    if let (Ok(actual), Ok(expected)) = (actual.canonicalize(), expected.canonicalize()) {
        if actual == expected {
            return true;
        }
    }
    // On macOS the kernel may report a resolved path while Devora recorded a
    // symlink (e.g. Homebrew's bin shim). Compare file names as a last resort.
    match (actual.file_name(), expected.file_name()) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Send a signal to a process. Callers must verify process identity first.
pub fn send_signal(pid: u32, signal: ProcessSignal) -> Result<(), PlatformError> {
    if pid == 0 {
        return Err(PlatformError::Signal {
            pid,
            source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid pid 0"),
        });
    }

    #[cfg(unix)]
    {
        let signal_number = match signal {
            ProcessSignal::Terminate => libc::SIGTERM,
            ProcessSignal::Interrupt => libc::SIGINT,
            ProcessSignal::Kill => libc::SIGKILL,
        };
        let result = unsafe { libc::kill(pid as libc::pid_t, signal_number) };
        if result == 0 {
            Ok(())
        } else {
            Err(PlatformError::Signal {
                pid,
                source: std::io::Error::last_os_error(),
            })
        }
    }

    #[cfg(windows)]
    {
        windows_send_signal(pid, signal)
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = signal;
        Err(PlatformError::Signal {
            pid,
            source: std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "process signals are not supported on this platform",
            ),
        })
    }
}

#[cfg(windows)]
fn windows_process_exists(pid: u32) -> bool {
    let output = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output();
    match output {
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stdout);
            text.lines()
                .any(|line| line.contains(&format!(",\"{pid}\",")))
        }
        Err(_) => false,
    }
}

#[cfg(windows)]
fn windows_process_start_token(pid: u32) -> Option<String> {
    let script = format!(
        "(Get-Process -Id {pid} -ErrorAction Stop).StartTime.ToUniversalTime().ToString('o')"
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!token.is_empty()).then_some(token)
}

#[cfg(windows)]
fn windows_process_executable(pid: u32) -> Option<PathBuf> {
    let script = format!("(Get-Process -Id {pid} -ErrorAction Stop).Path");
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(windows)]
fn windows_send_signal(pid: u32, signal: ProcessSignal) -> Result<(), PlatformError> {
    let mut command = std::process::Command::new("taskkill");
    command.args(["/PID", &pid.to_string(), "/T"]);
    if matches!(signal, ProcessSignal::Kill | ProcessSignal::Terminate) {
        command.arg("/F");
    }
    let status = command
        .status()
        .map_err(|source| PlatformError::Signal { pid, source })?;
    if status.success() {
        Ok(())
    } else {
        Err(PlatformError::Signal {
            pid,
            source: std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("taskkill exited with status {status}"),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_is_alive_and_verifiable() {
        let pid = std::process::id();
        assert!(is_process_alive(pid));
        let token = process_start_token(pid).expect("start token for current process");
        assert!(!token.is_empty());
        let exe = process_executable(pid).expect("executable for current process");
        assert!(!exe.as_os_str().is_empty());
        assert_eq!(
            verify_process(pid, Some(&token), Some(&exe.to_string_lossy())),
            ProcessMatch::Alive
        );
    }

    #[test]
    fn wrong_start_token_is_reported_as_mismatch() {
        let pid = std::process::id();
        match verify_process(pid, Some("definitely-not-the-start-token"), None) {
            ProcessMatch::Mismatch { reason } => assert!(reason.contains("start token")),
            other => panic!("expected mismatch, got {other:?}"),
        }
    }

    #[test]
    fn exited_process_is_dead() {
        let mut child = std::process::Command::new("sleep")
            .arg("0")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let _ = child.wait();
        assert!(!is_process_alive(pid));
        assert_eq!(verify_process(pid, None, None), ProcessMatch::Dead);
    }

    #[cfg(unix)]
    #[test]
    fn send_signal_terminates_child() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        send_signal(pid, ProcessSignal::Terminate).unwrap();
        let status = child.wait().expect("wait child");
        assert!(!status.success());
        assert!(!is_process_alive(pid));
    }
}
