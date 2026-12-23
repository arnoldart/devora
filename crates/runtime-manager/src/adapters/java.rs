use std::path::{Path, PathBuf};
use std::process::Command;

use devora_domain::{PlatformInfo, RuntimeInstallation, RuntimeType};

use crate::detection::{dedupe_paths, executable_name, find_in_path, install_dir_for};
use crate::{DetectedRuntime, RuntimeAdapter, RuntimeEnv, RuntimeError, RuntimeVersion};

pub struct JavaAdapter;

pub(crate) fn parse_java_version(output: &str) -> Option<String> {
    for segment in output.split('"').skip(1).step_by(2) {
        let clean: String = segment
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let clean = clean.trim_end_matches('.').to_string();
        let mut parts = clean.split('.');
        let major = parts.next().unwrap_or("");
        let minor = parts.next().unwrap_or("");
        if !major.is_empty()
            && major.chars().all(|c| c.is_ascii_digit())
            && !minor.is_empty()
            && minor.chars().all(|c| c.is_ascii_digit())
        {
            return Some(clean);
        }
    }
    None
}

fn looks_like_java_home(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    ["jdk", "jre", "jvm", "java", "openjdk"]
        .iter()
        .any(|marker| lower.contains(marker))
}

impl RuntimeAdapter for JavaAdapter {
    fn runtime_type(&self) -> RuntimeType {
        RuntimeType::Java
    }

    fn display_name(&self) -> &'static str {
        "Java"
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedRuntime> {
        let mut candidates = find_in_path(&executable_name("java"));
        if !cfg!(windows) {
            candidates.extend(find_in_path("java"));
        }
        for known in [
            "/opt/homebrew/bin/java",
            "/usr/local/bin/java",
            "/usr/bin/java",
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
                } else if text.contains("jdk") || text.contains("Java") {
                    "JDK installation"
                } else {
                    "PATH / system"
                };
                found.push(DetectedRuntime {
                    runtime_type: RuntimeType::Java,
                    name: format!("Java {}", version.version),
                    version: version.version,
                    install_dir: install_dir_for(&binary),
                    executable_path: binary,
                    source_hint: source_hint.to_string(),
                    available_binaries: vec!["java".to_string()],
                });
            }
        }
        found
    }

    fn validate_executable(&self, executable: &Path) -> Result<RuntimeVersion, RuntimeError> {
        let output = Command::new(executable)
            .arg("-version")
            .output()
            .map_err(|source| RuntimeError::Command {
                program: executable.to_path_buf(),
                source,
            })?;
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_string();
        let version = parse_java_version(&raw).ok_or_else(|| RuntimeError::InvalidBinary {
            path: executable.to_path_buf(),
            reason: format!(
                "could not parse Java version (exit {}): {raw:?}",
                output.status
            ),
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
            if looks_like_java_home(dir) {
                vars.push(("JAVA_HOME".to_string(), dir.to_string_lossy().to_string()));
            }
        }
        RuntimeEnv { path_prepend, vars }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_java_version_output() {
        assert_eq!(
            parse_java_version("openjdk version \"21.0.2\" 2024-01-16").as_deref(),
            Some("21.0.2")
        );
        assert_eq!(
            parse_java_version("java version \"1.8.0_392\"").as_deref(),
            Some("1.8.0")
        );
        assert_eq!(parse_java_version("not java"), None);
    }

    #[test]
    fn resolves_java_home_for_jdk_install_dirs() {
        let adapter = JavaAdapter;
        let installation = RuntimeInstallation {
            id: "java-ext-00000001".to_string(),
            runtime_type: RuntimeType::Java,
            version: "21.0.2".to_string(),
            source: devora_domain::InstallSource::External,
            executable_path: "/opt/homebrew/opt/openjdk/bin/java".to_string(),
            install_dir: Some("/opt/homebrew/opt/openjdk".to_string()),
            os: "macOS".to_string(),
            arch: "aarch64".to_string(),
            is_default: false,
            validation_status: devora_domain::ValidationStatus::Valid,
            last_validated_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let env = adapter.resolve_env(&installation);
        assert_eq!(env.var("JAVA_HOME"), Some("/opt/homebrew/opt/openjdk"));
        assert_eq!(
            env.path_prepend,
            vec![PathBuf::from("/opt/homebrew/opt/openjdk/bin")]
        );
    }
}
