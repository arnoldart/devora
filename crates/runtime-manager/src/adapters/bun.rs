use std::path::{Path, PathBuf};
use std::process::Command;

use devora_domain::{PlatformInfo, RuntimeInstallation, RuntimeType};

use crate::detection::{
    dedupe_paths, executable_name, find_in_path, home_dir, install_dir_for, parse_version,
};
use crate::{DetectedRuntime, RuntimeAdapter, RuntimeEnv, RuntimeError, RuntimeVersion};

pub struct BunAdapter;

impl RuntimeAdapter for BunAdapter {
    fn runtime_type(&self) -> RuntimeType {
        RuntimeType::Bun
    }

    fn display_name(&self) -> &'static str {
        "Bun"
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedRuntime> {
        let exe = executable_name("bun");
        let mut candidates = find_in_path(&exe);
        if let Some(home) = home_dir() {
            candidates.push(home.join(".bun").join("bin").join(&exe));
        }
        for known in [
            "/opt/homebrew/bin/bun",
            "/usr/local/bin/bun",
            "/usr/bin/bun",
        ] {
            let path = PathBuf::from(known);
            if path.is_file() {
                candidates.push(path);
            }
        }
        let mut found = Vec::new();
        for binary in dedupe_paths(candidates) {
            if let Ok(version) = self.validate_executable(&binary) {
                let text = binary.to_string_lossy();
                let source_hint = if text.contains("homebrew") || text.contains("/Cellar/") {
                    "Homebrew"
                } else if text.contains(".bun") {
                    "Bun installer"
                } else {
                    "PATH / system"
                };
                found.push(DetectedRuntime {
                    runtime_type: RuntimeType::Bun,
                    name: format!("Bun {}", version.version),
                    version: version.version,
                    install_dir: install_dir_for(&binary),
                    executable_path: binary,
                    source_hint: source_hint.to_string(),
                    available_binaries: vec!["bun".to_string(), "bunx".to_string()],
                });
            }
        }
        found
    }

    fn validate_executable(&self, executable: &Path) -> Result<RuntimeVersion, RuntimeError> {
        let output = Command::new(executable)
            .arg("--version")
            .output()
            .map_err(|source| RuntimeError::Command {
                program: executable.to_path_buf(),
                source,
            })?;
        if !output.status.success() {
            return Err(RuntimeError::InvalidBinary {
                path: executable.to_path_buf(),
                reason: format!("`--version` exited with {}", output.status),
            });
        }
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_string();
        let version = parse_version(&raw).ok_or_else(|| RuntimeError::InvalidBinary {
            path: executable.to_path_buf(),
            reason: format!("could not parse Bun version: {raw:?}"),
        })?;
        Ok(RuntimeVersion { version, raw })
    }

    fn resolve_env(&self, installation: &RuntimeInstallation) -> RuntimeEnv {
        let mut path_prepend = Vec::new();
        if let Some(parent) = Path::new(&installation.executable_path).parent() {
            path_prepend.push(parent.to_path_buf());
        }
        RuntimeEnv {
            path_prepend,
            vars: Vec::new(),
        }
    }
}
