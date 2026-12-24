//! Opt-in OS login autostart integration.
//!
//! Devora writes a per-user autostart entry only when the user explicitly
//! enables the option. Nothing is installed system-wide and no elevation is
//! requested.

use std::path::{Path, PathBuf};

use devora_domain::OsKind;

use crate::PlatformError;

const MACOS_LABEL: &str = "dev.devora.desktop";
#[cfg(target_os = "macos")]
const MACOS_PLIST_NAME: &str = "dev.devora.desktop.plist";
#[cfg(target_os = "linux")]
const LINUX_DESKTOP_NAME: &str = "devora.desktop";
#[cfg(target_os = "windows")]
const WINDOWS_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const WINDOWS_VALUE: &str = "Devora";

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn quote_desktop_exec(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let escaped = raw
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!("\"{escaped}\"")
}

/// Build the autostart entry contents for a platform. Windows uses the
/// registry instead of a file, so it returns `None`.
pub fn autostart_entry_contents(platform: OsKind, executable: &Path) -> Option<String> {
    match platform {
        OsKind::MacOs => Some(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key>\n\
             \t<string>{MACOS_LABEL}</string>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>\n\
             \t\t<string>{}</string>\n\
             \t</array>\n\
             \t<key>RunAtLoad</key>\n\
             \t<true/>\n\
             </dict>\n\
             </plist>\n",
            xml_escape(&executable.to_string_lossy())
        )),
        OsKind::Linux => Some(format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Devora\n\
             Comment=Local development environment manager\n\
             Exec={}\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n",
            quote_desktop_exec(executable)
        )),
        OsKind::Windows => None,
    }
}

/// Location of the per-user autostart entry on the current platform.
pub fn entry_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home_dir().map(|home| {
            home.join("Library")
                .join("LaunchAgents")
                .join(MACOS_PLIST_NAME)
        })
    }
    #[cfg(target_os = "linux")]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|home| home.join(".config")))?;
        Some(base.join("autostart").join(LINUX_DESKTOP_NAME))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// Human-readable location of the autostart entry for display in Settings.
pub fn location_label() -> String {
    #[cfg(target_os = "windows")]
    {
        format!(r"{WINDOWS_RUN_KEY}\{WINDOWS_VALUE}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        entry_path()
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default()
    }
}

/// True when Devora is currently configured to launch at OS sign-in.
pub fn is_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("reg")
            .args(["query", WINDOWS_RUN_KEY, "/v", WINDOWS_VALUE])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        entry_path().map(|path| path.is_file()).unwrap_or(false)
    }
}

/// Enable or disable launching Devora automatically when the user signs in.
pub fn set_enabled(enabled: bool) -> Result<(), PlatformError> {
    if enabled {
        let executable = std::env::current_exe().map_err(|error| {
            PlatformError::Autostart(format!(
                "could not resolve the Devora executable path: {error}"
            ))
        })?;
        enable(&executable)
    } else {
        disable()
    }
}

#[cfg(not(target_os = "windows"))]
fn enable(executable: &Path) -> Result<(), PlatformError> {
    let path = entry_path().ok_or_else(|| {
        PlatformError::Autostart("unable to determine the user home directory".to_string())
    })?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            PlatformError::Autostart(format!("failed to create {}: {error}", parent.display()))
        })?;
    }
    let platform = if cfg!(target_os = "macos") {
        OsKind::MacOs
    } else {
        OsKind::Linux
    };
    let contents = autostart_entry_contents(platform, executable).ok_or_else(|| {
        PlatformError::Autostart("autostart is not supported on this platform".to_string())
    })?;
    std::fs::write(&path, contents).map_err(|error| {
        PlatformError::Autostart(format!("failed to write {}: {error}", path.display()))
    })
}

#[cfg(not(target_os = "windows"))]
fn disable() -> Result<(), PlatformError> {
    let Some(path) = entry_path() else {
        return Ok(());
    };
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PlatformError::Autostart(format!(
            "failed to remove {}: {error}",
            path.display()
        ))),
    }
}

#[cfg(target_os = "windows")]
fn enable(executable: &Path) -> Result<(), PlatformError> {
    let value = format!("\"{}\"", executable.display());
    let status = std::process::Command::new("reg")
        .args([
            "add",
            WINDOWS_RUN_KEY,
            "/v",
            WINDOWS_VALUE,
            "/t",
            "REG_SZ",
            "/d",
            &value,
            "/f",
        ])
        .status()
        .map_err(|error| PlatformError::Autostart(format!("failed to run reg: {error}")))?;
    if !status.success() {
        return Err(PlatformError::Autostart(format!(
            "reg add exited with {status}"
        )));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn disable() -> Result<(), PlatformError> {
    let status = std::process::Command::new("reg")
        .args(["delete", WINDOWS_RUN_KEY, "/v", WINDOWS_VALUE, "/f"])
        .status()
        .map_err(|error| PlatformError::Autostart(format!("failed to run reg: {error}")))?;
    if !status.success() && is_enabled() {
        return Err(PlatformError::Autostart(format!(
            "reg delete exited with {status}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_macos_launch_agent_entry() {
        let contents =
            autostart_entry_contents(OsKind::MacOs, Path::new("/Applications/Devora & Co.app"))
                .expect("macOS entry");
        assert!(contents.contains("<string>dev.devora.desktop</string>"));
        assert!(contents.contains("/Applications/Devora &amp; Co.app"));
        assert!(contents.contains("<key>RunAtLoad</key>"));
    }

    #[test]
    fn builds_linux_desktop_entry() {
        let contents = autostart_entry_contents(
            OsKind::Linux,
            Path::new("/home/user/My Apps/devora-desktop"),
        )
        .expect("Linux entry");
        assert!(contents.contains("[Desktop Entry]"));
        assert!(contents.contains("Exec=\"/home/user/My Apps/devora-desktop\""));
        assert!(contents.contains("X-GNOME-Autostart-enabled=true"));
    }

    #[test]
    fn windows_uses_registry_not_file_contents() {
        assert!(autostart_entry_contents(OsKind::Windows, Path::new("C:\\Devora.exe")).is_none());
    }
}
