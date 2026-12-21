//! Application configuration stored as TOML at `<config_dir>/devora.toml`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Optional override for the `data` directory (SQLite and service data).
    pub data_dir: Option<PathBuf>,
    /// Optional override for the managed runtime directory.
    pub runtimes_dir: Option<PathBuf>,
    pub log_level: String,
    pub port_check_before_start: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            data_dir: None,
            runtimes_dir: None,
            log_level: "info".to_string(),
            port_check_before_start: true,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}", path = path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse config file {path}: {source}", path = path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("failed to serialize config: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("invalid config file path: {path}", path = path.display())]
    InvalidPath { path: PathBuf },
    #[error("failed to write config file {path}: {source}", path = path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl AppConfig {
    /// Load the config file. A missing file falls back to defaults; a malformed
    /// file is reported as an error instead of silently resetting user settings.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(contents) => toml::from_str(&contents).map_err(|source| ConfigError::Parse {
                path: path.to_path_buf(),
                source,
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ConfigError::Read {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// Persist the config atomically: write to a temp file in the same
    /// directory, then rename over the destination.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| ConfigError::InvalidPath {
                path: path.to_path_buf(),
            })?;
        std::fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
            path: parent.to_path_buf(),
            source,
        })?;

        let contents = toml::to_string_pretty(self)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("devora.toml");
        let temp_path = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));

        std::fs::write(&temp_path, contents).map_err(|source| ConfigError::Write {
            path: temp_path.clone(),
            source,
        })?;

        if let Err(source) = std::fs::rename(&temp_path, path) {
            // On Windows renaming over an existing file can fail; retry once
            // after removing the destination.
            let retry = if path.exists() {
                std::fs::remove_file(path).and_then(|_| std::fs::rename(&temp_path, path))
            } else {
                Err(source)
            };
            if let Err(source) = retry {
                let _ = std::fs::remove_file(&temp_path);
                return Err(ConfigError::Write {
                    path: path.to_path_buf(),
                    source,
                });
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_returns_defaults() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config").join("devora.toml");
        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config, AppConfig::default());
        assert_eq!(config.log_level, "info");
        assert!(config.port_check_before_start);
        assert!(config.data_dir.is_none());
        assert!(config.runtimes_dir.is_none());
    }

    #[test]
    fn save_and_load_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config").join("devora.toml");
        let config = AppConfig {
            data_dir: Some(PathBuf::from("/tmp/devora-data")),
            runtimes_dir: Some(PathBuf::from("/tmp/devora-runtimes")),
            log_level: "debug".to_string(),
            port_check_before_start: false,
        };
        config.save(&path).unwrap();
        assert!(path.is_file());
        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded, config);
    }

    #[test]
    fn save_overwrites_existing_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("devora.toml");
        let mut config = AppConfig::default();
        config.save(&path).unwrap();
        config.log_level = "warn".to_string();
        config.port_check_before_start = false;
        config.save(&path).unwrap();
        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.log_level, "warn");
        assert!(!loaded.port_check_before_start);
    }

    #[test]
    fn partial_file_fills_missing_fields_with_defaults() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("devora.toml");
        std::fs::write(&path, "log_level = \"trace\"\n").unwrap();
        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config.log_level, "trace");
        assert!(config.port_check_before_start);
        assert!(config.data_dir.is_none());
    }

    #[test]
    fn malformed_file_returns_parse_error() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("devora.toml");
        std::fs::write(&path, "log_level = [not valid toml").unwrap();
        let err = AppConfig::load(&path).unwrap_err();
        assert!(matches!(err, ConfigError::Parse { .. }));
    }
}
