use std::path::{Path, PathBuf};

use devora_domain::{PlatformInfo, RuntimeInstallation, RuntimeType};

use crate::detection::{
    dedupe_paths, executable_name, find_in_path, home_dir, install_dir_for, is_executable_file,
    parse_version, path_dirs, subdirectories,
};
use crate::types::{DetectedRuntime, RuntimeAdapter, RuntimeEnv, RuntimeVersion};
use crate::RuntimeError;

const COMPANION_BINARIES: [&str; 4] = ["node", "npm", "npx", "corepack"];

pub struct NodejsAdapter;

impl NodejsAdapter {
    fn candidate_executables() -> Vec<PathBuf> {
        let exe = executable_name("node");
        let mut candidates = find_in_path(&exe);

        #[cfg(target_os = "macos")]
        {
            candidates.push(PathBuf::from("/opt/homebrew/bin").join(&exe));
            candidates.push(PathBuf::from("/usr/local/bin").join(&exe));
            for base in ["/opt/homebrew/opt", "/usr/local/opt"] {
                for subdir in subdirectories(Path::new(base)) {
                    let is_node = subdir
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(|name| name == "node" || name.starts_with("node@"))
                        .unwrap_or(false);
                    if is_node {
                        candidates.push(subdir.join("bin").join(&exe));
                    }
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            candidates.push(PathBuf::from("/usr/local/bin").join(&exe));
            candidates.push(PathBuf::from("/usr/bin").join(&exe));
            for subdir in subdirectories(Path::new("/usr/local/lib/nodejs")) {
                candidates.push(subdir.join("bin").join(&exe));
            }
        }
        #[cfg(target_os = "windows")]
        {
            candidates.push(PathBuf::from("C:\\Program Files\\nodejs").join(&exe));
        }

        if let Some(home) = home_dir() {
            // nvm (Unix layout).
            let nvm_dir = std::env::var_os("NVM_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".nvm"));
            for dir in subdirectories(&nvm_dir.join("versions").join("node")) {
                candidates.push(dir.join("bin").join(&exe));
            }
            // fnm.
            for base in [
                home.join(".local/share/fnm/node-versions"),
                home.join("Library/Application Support/fnm/node-versions"),
                home.join(".fnm/node-versions"),
            ] {
                for dir in subdirectories(&base) {
                    candidates.push(dir.join("installation").join("bin").join(&exe));
                }
            }
            // Volta.
            for dir in subdirectories(&home.join(".volta/tools/image/node")) {
                candidates.push(dir.join("bin").join(&exe));
            }
            // mise.
            for dir in subdirectories(&home.join(".local/share/mise/installs/node")) {
                candidates.push(dir.join("bin").join(&exe));
            }
            // asdf.
            for dir in subdirectories(&home.join(".asdf/installs/nodejs")) {
                candidates.push(dir.join("bin").join(&exe));
            }
        }

        #[cfg(target_os = "windows")]
        {
            if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
                for dir in subdirectories(&appdata.join("nvm")) {
                    candidates.push(dir.join(&exe));
                }
                for dir in subdirectories(&appdata.join("fnm").join("node-versions")) {
                    candidates.push(dir.join("installation").join(&exe));
                }
            }
            if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
                for dir in
                    subdirectories(&local.join("Volta").join("tools").join("image").join("node"))
                {
                    candidates.push(dir.join(&exe));
                }
            }
        }

        dedupe_paths(
            candidates
                .into_iter()
                .filter(|path| is_executable_file(path))
                .collect(),
        )
    }

    fn available_binaries(executable: &Path) -> Vec<String> {
        let Some(dir) = executable.parent() else {
            return Vec::new();
        };
        COMPANION_BINARIES
            .iter()
            .filter(|name| is_executable_file(&dir.join(executable_name(name))))
            .map(|name| (*name).to_string())
            .collect()
    }

    fn source_hint(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        if text.contains("/.nvm/") || text.contains("/nvm/") || text.contains("nvm-windows") {
            "nvm".to_string()
        } else if text.contains("fnm") {
            "fnm".to_string()
        } else if text.contains(".volta") || text.contains("Volta") {
            "Volta".to_string()
        } else if text.contains("mise") {
            "mise".to_string()
        } else if text.contains(".asdf") {
            "asdf".to_string()
        } else if text.contains("/Cellar/")
            || text.contains("/opt/homebrew/")
            || text.contains("/usr/local/opt/")
        {
            "Homebrew".to_string()
        } else if text.contains("Program Files") {
            "Node.js installer".to_string()
        } else if text.starts_with("/usr/bin/") || text.starts_with("/usr/local/bin/") {
            "System packages".to_string()
        } else {
            "PATH".to_string()
        }
    }
}

impl RuntimeAdapter for NodejsAdapter {
    fn runtime_type(&self) -> RuntimeType {
        RuntimeType::Nodejs
    }

    fn display_name(&self) -> &'static str {
        "Node.js"
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedRuntime> {
        let mut detected = Vec::new();
        for path in Self::candidate_executables() {
            if let Ok(version) = self.validate_executable(&path) {
                detected.push(DetectedRuntime {
                    runtime_type: RuntimeType::Nodejs,
                    name: format!("Node.js {}", version.version),
                    version: version.version,
                    install_dir: install_dir_for(&path),
                    source_hint: Self::source_hint(&path),
                    available_binaries: Self::available_binaries(&path),
                    executable_path: path,
                });
            }
        }
        detected
    }

    fn validate_executable(&self, executable: &Path) -> Result<RuntimeVersion, RuntimeError> {
        if !is_executable_file(executable) {
            return Err(RuntimeError::InvalidBinary {
                path: executable.to_path_buf(),
                reason: "file is missing or not executable".to_string(),
            });
        }
        let output = std::process::Command::new(executable)
            .arg("--version")
            .output()
            .map_err(|source| RuntimeError::Command {
                program: executable.to_path_buf(),
                source,
            })?;
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = raw.trim().to_string();
        if !output.status.success() {
            return Err(RuntimeError::InvalidBinary {
                path: executable.to_path_buf(),
                reason: format!("`--version` exited with {}: {raw}", output.status),
            });
        }
        let version = parse_version(&raw).ok_or_else(|| RuntimeError::InvalidBinary {
            path: executable.to_path_buf(),
            reason: format!("could not parse version output: {raw:?}"),
        })?;
        Ok(RuntimeVersion { version, raw })
    }

    fn resolve_env(&self, installation: &RuntimeInstallation) -> RuntimeEnv {
        let mut env = RuntimeEnv::default();
        let executable = Path::new(&installation.executable_path);
        if let Some(bin_dir) = executable.parent() {
            env.path_prepend.push(bin_dir.to_path_buf());
        } else if !path_dirs().is_empty() {
            tracing::warn!(
                executable = %executable.display(),
                "Node.js executable has no parent directory"
            );
        }
        env
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_hints_identify_version_managers() {
        assert_eq!(
            NodejsAdapter::source_hint(Path::new("/home/u/.nvm/versions/node/v24.0.0/bin/node")),
            "nvm"
        );
        assert_eq!(
            NodejsAdapter::source_hint(Path::new("/opt/homebrew/Cellar/node/24.0.0/bin/node")),
            "Homebrew"
        );
        assert_eq!(
            NodejsAdapter::source_hint(Path::new("/usr/local/bin/node")),
            "System packages"
        );
        assert_eq!(
            NodejsAdapter::source_hint(Path::new("/custom/bin/node")),
            "PATH"
        );
    }
}
