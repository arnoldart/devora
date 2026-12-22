use std::path::{Path, PathBuf};
use std::process::Command;

use devora_domain::{PlatformInfo, RuntimeInstallation, RuntimeType};

use crate::detection::{dedupe_paths, find_in_path, install_dir_for};
use crate::{DetectedRuntime, RuntimeAdapter, RuntimeEnv, RuntimeError, RuntimeVersion};

pub struct GoAdapter;

pub(crate) fn parse_go_version(output: &str) -> Option<String> {
    for token in output.split_whitespace() {
        if let Some(rest) = token.strip_prefix("go") {
            if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return Some(rest.to_string());
            }
        }
    }
    None
}

impl RuntimeAdapter for GoAdapter {
    fn runtime_type(&self) -> RuntimeType {
        RuntimeType::Go
    }

    fn display_name(&self) -> &'static str {
        "Go"
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedRuntime> {
        let mut candidates = find_in_path("go");
        for known in [
            "/opt/homebrew/bin/go",
            "/usr/local/go/bin/go",
            "/usr/local/bin/go",
        ] {
            let path = PathBuf::from(known);
            if path.is_file() {
                candidates.push(path);
            }
        }
        let mut found = Vec::new();
        for binary in dedupe_paths(candidates) {
            if let Ok(version) = self.validate_executable(&binary) {
                let source_hint = if binary.to_string_lossy().contains("homebrew") {
                    "Homebrew"
                } else {
                    "PATH / system"
                };
                found.push(DetectedRuntime {
                    runtime_type: RuntimeType::Go,
                    name: format!("Go {}", version.version),
                    version: version.version,
                    install_dir: install_dir_for(&binary),
                    executable_path: binary,
                    source_hint: source_hint.to_string(),
                    available_binaries: vec!["go".to_string()],
                });
            }
        }
        found
    }

    fn validate_executable(&self, executable: &Path) -> Result<RuntimeVersion, RuntimeError> {
        let output = Command::new(executable)
            .arg("version")
            .output()
            .map_err(|source| RuntimeError::Command {
                program: executable.to_path_buf(),
                source,
            })?;
        if !output.status.success() {
            return Err(RuntimeError::InvalidBinary {
                path: executable.to_path_buf(),
                reason: format!("`version` exited with {}", output.status),
            });
        }
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_string();
        let version = parse_go_version(&raw).ok_or_else(|| RuntimeError::InvalidBinary {
            path: executable.to_path_buf(),
            reason: format!("could not parse Go version: {raw:?}"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_go_version_output() {
        assert_eq!(
            parse_go_version("go version go1.24.0 darwin/arm64").as_deref(),
            Some("1.24.0")
        );
    }
}
