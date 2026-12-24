use std::path::{Path, PathBuf};
use std::process::Command;

use devora_domain::{PlatformInfo, RuntimeInstallation, RuntimeType};

use crate::detection::{
    dedupe_paths, executable_name, find_in_path, home_dir, install_dir_for, parse_version,
};
use crate::{DetectedRuntime, RuntimeAdapter, RuntimeEnv, RuntimeError, RuntimeVersion};

pub struct RustAdapter;

impl RuntimeAdapter for RustAdapter {
    fn runtime_type(&self) -> RuntimeType {
        RuntimeType::Rust
    }

    fn display_name(&self) -> &'static str {
        "Rust"
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedRuntime> {
        let exe = executable_name("rustc");
        let mut candidates = find_in_path(&exe);
        if let Some(home) = home_dir() {
            candidates.push(home.join(".cargo").join("bin").join(&exe));
        }
        for known in [
            "/opt/homebrew/bin/rustc",
            "/usr/local/bin/rustc",
            "/usr/bin/rustc",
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
                } else if text.contains(".cargo") || text.contains(".rustup") {
                    "rustup"
                } else {
                    "PATH / system"
                };
                found.push(DetectedRuntime {
                    runtime_type: RuntimeType::Rust,
                    name: format!("Rust {}", version.version),
                    version: version.version,
                    install_dir: install_dir_for(&binary),
                    executable_path: binary,
                    source_hint: source_hint.to_string(),
                    available_binaries: vec!["rustc".to_string(), "cargo".to_string()],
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
            reason: format!("could not parse Rust version: {raw:?}"),
        })?;
        Ok(RuntimeVersion { version, raw })
    }

    fn resolve_env(&self, installation: &RuntimeInstallation) -> RuntimeEnv {
        let mut path_prepend = Vec::new();
        if let Some(parent) = Path::new(&installation.executable_path).parent() {
            path_prepend.push(parent.to_path_buf());
        }
        let mut vars = Vec::new();
        if let Some(dir) = installation.install_dir.as_deref().map(Path::new) {
            let is_cargo_home = dir
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == ".cargo" || name == "cargo");
            if is_cargo_home {
                vars.push(("CARGO_HOME".to_string(), dir.to_string_lossy().to_string()));
            }
        }
        RuntimeEnv { path_prepend, vars }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_cargo_home_for_cargo_install_dir() {
        let adapter = RustAdapter;
        let installation = RuntimeInstallation {
            id: "rust-ext-00000001".to_string(),
            runtime_type: RuntimeType::Rust,
            version: "1.85.0".to_string(),
            source: devora_domain::InstallSource::External,
            executable_path: "/home/user/.cargo/bin/rustc".to_string(),
            install_dir: Some("/home/user/.cargo".to_string()),
            os: "Linux".to_string(),
            arch: "x86_64".to_string(),
            is_default: false,
            validation_status: devora_domain::ValidationStatus::Valid,
            last_validated_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let env = adapter.resolve_env(&installation);
        assert_eq!(env.var("CARGO_HOME"), Some("/home/user/.cargo"));
        assert_eq!(
            env.path_prepend,
            vec![PathBuf::from("/home/user/.cargo/bin")]
        );
    }
}
