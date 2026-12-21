//! OS abstraction layer: platform detection, application directories, and
//! helpers that differ between Windows, macOS, and Linux.

pub mod paths;

use devora_domain::{Arch, OsKind, PlatformInfo};

pub use paths::AppDirectories;

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("unable to determine the OS base data directory")]
    BaseDirectoriesUnavailable,
    #[error("failed to create directory {path}: {source}", path = path.display())]
    CreateDirectory {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("path does not exist: {path}", path = path.display())]
    PathNotFound { path: std::path::PathBuf },
    #[error("failed to open {path} in the file manager: {source}", path = path.display())]
    OpenInFileManager {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("file manager exited with status {status} while opening {path}", path = path.display())]
    FileManagerFailed {
        path: std::path::PathBuf,
        status: std::process::ExitStatus,
    },
}

/// Detect the running OS, architecture, and OS version.
pub fn detect_platform() -> PlatformInfo {
    let os = if cfg!(target_os = "windows") {
        OsKind::Windows
    } else if cfg!(target_os = "macos") {
        OsKind::MacOs
    } else {
        OsKind::Linux
    };

    let arch = match std::env::consts::ARCH {
        "x86_64" => Arch::X86_64,
        "aarch64" => Arch::Aarch64,
        other => Arch::Other(other.to_string()),
    };

    PlatformInfo {
        os,
        os_version: detect_os_version(),
        arch,
    }
}

#[cfg(target_os = "macos")]
fn detect_os_version() -> String {
    run_version_command("sw_vers", &["-productVersion"]).unwrap_or_else(|| "unknown".to_string())
}

#[cfg(target_os = "linux")]
fn detect_os_version() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|contents| {
            contents.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|value| value.trim().trim_matches('"').to_string())
            })
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(target_os = "windows")]
fn detect_os_version() -> String {
    run_version_command("cmd", &["/C", "ver"]).unwrap_or_else(|| "unknown".to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn detect_os_version() -> String {
    "unknown".to_string()
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn run_version_command(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Open a folder in the OS file manager.
pub fn open_in_file_manager(path: &std::path::Path) -> Result<(), PlatformError> {
    if !path.exists() {
        return Err(PlatformError::PathNotFound {
            path: path.to_path_buf(),
        });
    }

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(path);
        command
    };

    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("explorer");
        command.arg(path);
        command
    };

    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path);
        command
    };

    let status = command
        .status()
        .map_err(|source| PlatformError::OpenInFileManager {
            path: path.to_path_buf(),
            source,
        })?;
    if !status.success() {
        return Err(PlatformError::FileManagerFailed {
            path: path.to_path_buf(),
            status,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_platform_with_non_empty_version() {
        let info = detect_platform();
        assert!(!info.os_version.is_empty());
        assert!(!info.arch.as_str().is_empty());
    }
}
