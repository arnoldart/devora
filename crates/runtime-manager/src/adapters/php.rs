use std::collections::HashSet;
use std::path::{Path, PathBuf};

use devora_domain::{InstallSource, PlatformInfo, RuntimeInstallation, RuntimeType};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::detection::subdirectories;
use crate::detection::{
    dedupe_paths, executable_name, install_dir_for, is_executable_file, parse_version, path_dirs,
};
use crate::types::{DetectedRuntime, RuntimeAdapter, RuntimeEnv, RuntimeVersion};
use crate::RuntimeError;

const BINARY_NAMES: [&str; 3] = ["php", "php-cgi", "php-fpm"];

pub struct PhpAdapter;

impl PhpAdapter {
    fn candidate_dirs() -> Vec<PathBuf> {
        let mut dirs = path_dirs();

        #[cfg(target_os = "macos")]
        {
            dirs.push(PathBuf::from("/opt/homebrew/bin"));
            dirs.push(PathBuf::from("/usr/local/bin"));
            dirs.push(PathBuf::from("/opt/homebrew/sbin"));
            dirs.push(PathBuf::from("/usr/local/sbin"));
            for base in ["/opt/homebrew/opt", "/usr/local/opt"] {
                for subdir in subdirectories(Path::new(base)) {
                    let is_php = subdir
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(|name| name == "php" || name.starts_with("php@"))
                        .unwrap_or(false);
                    if is_php {
                        dirs.push(subdir.join("bin"));
                    }
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            dirs.push(PathBuf::from("/usr/local/bin"));
            dirs.push(PathBuf::from("/usr/bin"));
            dirs.push(PathBuf::from("/usr/local/sbin"));
            dirs.push(PathBuf::from("/usr/sbin"));
            dirs.push(PathBuf::from("/usr/local/php/bin"));
        }
        #[cfg(target_os = "windows")]
        {
            dirs.push(PathBuf::from("C:\\php"));
            dirs.push(PathBuf::from("C:\\xampp\\php"));
            for dir in subdirectories(Path::new("C:\\laragon\\bin\\php")) {
                dirs.push(dir);
            }
            for dir in subdirectories(Path::new("C:\\Program Files\\PHP")) {
                dirs.push(dir);
            }
            for dir in subdirectories(Path::new("C:\\tools")) {
                let is_php = dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.starts_with("php"))
                    .unwrap_or(false);
                if is_php {
                    dirs.push(dir);
                }
            }
        }

        dedupe_paths(dirs)
    }

    fn binaries_in(dir: &Path) -> Vec<(String, PathBuf)> {
        // PHP installs keep `php`/`php-cgi` in `bin/` and `php-fpm` in
        // `sbin/`, so look in the sibling directory as well.
        let mut search_dirs = Vec::new();
        let is_sbin = dir
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name == "sbin")
            .unwrap_or(false);
        if is_sbin {
            if let Some(parent) = dir.parent() {
                search_dirs.push(parent.join("bin"));
            }
            search_dirs.push(dir.to_path_buf());
        } else {
            search_dirs.push(dir.to_path_buf());
            if let Some(parent) = dir.parent() {
                let sibling_sbin = parent.join("sbin");
                if sibling_sbin.is_dir() {
                    search_dirs.push(sibling_sbin);
                }
            }
        }
        BINARY_NAMES
            .iter()
            .filter_map(|name| {
                let exe = executable_name(name);
                search_dirs
                    .iter()
                    .map(|search_dir| search_dir.join(&exe))
                    .find(|path| is_executable_file(path))
                    .map(|path| ((*name).to_string(), path))
            })
            .collect()
    }

    fn source_hint(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        if text.contains("/Cellar/")
            || text.contains("/opt/homebrew/")
            || text.contains("/usr/local/opt/")
        {
            "Homebrew".to_string()
        } else if text.to_ascii_lowercase().contains("xampp") {
            "XAMPP".to_string()
        } else if text.to_ascii_lowercase().contains("laragon") {
            "Laragon".to_string()
        } else if text.contains("Program Files") {
            "PHP installer".to_string()
        } else if text.starts_with("/usr/bin/") || text.starts_with("/usr/local/bin/") {
            "System packages".to_string()
        } else {
            "PATH".to_string()
        }
    }
}

impl RuntimeAdapter for PhpAdapter {
    fn runtime_type(&self) -> RuntimeType {
        RuntimeType::Php
    }

    fn display_name(&self) -> &'static str {
        "PHP"
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedRuntime> {
        let mut detected = Vec::new();
        let mut seen = HashSet::new();
        for dir in Self::candidate_dirs() {
            let binaries = Self::binaries_in(&dir);
            let Some((_, primary)) = binaries.first() else {
                continue;
            };
            let key = primary.canonicalize().unwrap_or_else(|_| primary.clone());
            if !seen.insert(key) {
                continue;
            }
            if let Ok(version) = self.validate_executable(primary) {
                detected.push(DetectedRuntime {
                    runtime_type: RuntimeType::Php,
                    name: format!("PHP {}", version.version),
                    version: version.version,
                    executable_path: primary.clone(),
                    install_dir: install_dir_for(primary),
                    source_hint: Self::source_hint(primary),
                    available_binaries: binaries.into_iter().map(|(name, _)| name).collect(),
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
            .arg("-v")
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
                reason: format!("`-v` exited with {}: {raw}", output.status),
            });
        }
        if !raw.contains("PHP") {
            return Err(RuntimeError::InvalidBinary {
                path: executable.to_path_buf(),
                reason: format!("output does not look like PHP: {raw:?}"),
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
        }
        if installation.source == InstallSource::Managed {
            if let Some(dir) = &installation.install_dir {
                let ini = Path::new(dir).join("php.ini");
                if ini.is_file() {
                    env.vars.push(("PHPRC".to_string(), dir.clone()));
                }
            }
        }
        env
    }

    fn finalize_install(&self, install_dir: &Path) -> Result<(), RuntimeError> {
        let ini = install_dir.join("php.ini");
        if !ini.exists() {
            let template = install_dir.join("php.ini-development");
            if template.is_file() {
                std::fs::copy(&template, &ini)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_hints_identify_distributions() {
        assert_eq!(
            PhpAdapter::source_hint(Path::new("/opt/homebrew/opt/php@8.4/bin/php")),
            "Homebrew"
        );
        assert_eq!(
            PhpAdapter::source_hint(Path::new("C:\\xampp\\php\\php.exe")),
            "XAMPP"
        );
        assert_eq!(
            PhpAdapter::source_hint(Path::new("/usr/bin/php")),
            "System packages"
        );
        assert_eq!(
            PhpAdapter::source_hint(Path::new("/opt/custom/php")),
            "PATH"
        );
    }
}
