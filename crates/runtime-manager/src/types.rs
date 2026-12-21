use std::path::{Path, PathBuf};

use devora_domain::{PlatformInfo, RuntimeInstallation, RuntimeType};

use crate::RuntimeError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedRuntime {
    pub runtime_type: RuntimeType,
    pub name: String,
    pub version: String,
    pub executable_path: PathBuf,
    pub install_dir: Option<PathBuf>,
    pub source_hint: String,
    pub available_binaries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeVersion {
    pub version: String,
    pub raw: String,
}

/// Environment overlay for running tools with a specific runtime, without
/// modifying the user's global PATH.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuntimeEnv {
    pub path_prepend: Vec<PathBuf>,
    pub vars: Vec<(String, String)>,
}

impl RuntimeEnv {
    pub fn var(&self, key: &str) -> Option<&str> {
        self.vars
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// Build a PATH value with this runtime's directories prepended to
    /// `existing` (typically the current `PATH`).
    pub fn path_env_value(&self, existing: Option<&str>) -> String {
        let mut parts: Vec<PathBuf> = self.path_prepend.clone();
        if let Some(existing) = existing {
            parts.extend(std::env::split_paths(existing));
        }
        std::env::join_paths(parts)
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

pub trait RuntimeAdapter: Send + Sync {
    fn runtime_type(&self) -> RuntimeType;
    fn display_name(&self) -> &'static str;

    /// Read-only scan for existing installations on this machine.
    fn detect_external(&self, platform: &PlatformInfo) -> Vec<DetectedRuntime>;

    /// Run the runtime's version command and parse its version.
    fn validate_executable(&self, executable: &Path) -> Result<RuntimeVersion, RuntimeError>;

    /// Compute the PATH prefix and environment variables for this runtime
    /// without touching the OS-level environment.
    fn resolve_env(&self, installation: &RuntimeInstallation) -> RuntimeEnv;

    /// Hook invoked after extracting a managed install (e.g. creating a
    /// local php.ini from the bundled template).
    fn finalize_install(&self, _install_dir: &Path) -> Result<(), RuntimeError> {
        Ok(())
    }
}
