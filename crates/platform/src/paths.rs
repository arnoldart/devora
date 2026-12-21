use std::path::{Path, PathBuf};

use crate::PlatformError;

/// Standard application directories for Devora.
///
/// Layout under `root`:
/// `runtimes/`, `services/`, `data/`, `logs/`, `cache/`, `config/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDirectories {
    pub root: PathBuf,
    pub runtimes: PathBuf,
    pub services: PathBuf,
    pub data: PathBuf,
    pub logs: PathBuf,
    pub cache: PathBuf,
    pub config: PathBuf,
}

impl AppDirectories {
    /// Resolve the default OS-specific root directory:
    /// - macOS: `~/Library/Application Support/devora`
    /// - Linux: `$XDG_DATA_HOME/devora` (fallback `~/.local/share/devora`)
    /// - Windows: `%LOCALAPPDATA%\devora`
    pub fn default_for_os() -> Result<Self, PlatformError> {
        let base = directories::BaseDirs::new().ok_or(PlatformError::BaseDirectoriesUnavailable)?;

        #[cfg(target_os = "windows")]
        let root = base.data_local_dir().join("devora");

        #[cfg(not(target_os = "windows"))]
        let root = base.data_dir().join("devora");

        Ok(Self::from_root(root))
    }

    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            runtimes: root.join("runtimes"),
            services: root.join("services"),
            data: root.join("data"),
            logs: root.join("logs"),
            cache: root.join("cache"),
            config: root.join("config"),
            root,
        }
    }

    /// Create the root and all subdirectories. Idempotent.
    pub fn ensure_directories(&self) -> Result<(), PlatformError> {
        for dir in self.all() {
            std::fs::create_dir_all(dir).map_err(|source| PlatformError::CreateDirectory {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        Ok(())
    }

    pub fn all(&self) -> [&Path; 7] {
        [
            &self.root,
            &self.runtimes,
            &self.services,
            &self.data,
            &self.logs,
            &self.cache,
            &self.config,
        ]
    }

    /// Apply optional user overrides from the application config.
    ///
    /// `data_dir` replaces the `data` subdirectory (SQLite and service data),
    /// `runtimes_dir` replaces the `runtimes` subdirectory.
    pub fn apply_overrides(&mut self, data_dir: Option<&Path>, runtimes_dir: Option<&Path>) {
        if let Some(data_dir) = data_dir {
            self.data = data_dir.to_path_buf();
        }
        if let Some(runtimes_dir) = runtimes_dir {
            self.runtimes = runtimes_dir.to_path_buf();
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("devora.toml")
    }

    pub fn database_file(&self) -> PathBuf {
        self.data.join("devora.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_expected_subdirectories() {
        let dirs = AppDirectories::from_root("/tmp/devora-root");
        assert_eq!(dirs.root, PathBuf::from("/tmp/devora-root"));
        assert_eq!(dirs.runtimes, PathBuf::from("/tmp/devora-root/runtimes"));
        assert_eq!(dirs.services, PathBuf::from("/tmp/devora-root/services"));
        assert_eq!(dirs.data, PathBuf::from("/tmp/devora-root/data"));
        assert_eq!(dirs.logs, PathBuf::from("/tmp/devora-root/logs"));
        assert_eq!(dirs.cache, PathBuf::from("/tmp/devora-root/cache"));
        assert_eq!(dirs.config, PathBuf::from("/tmp/devora-root/config"));
        assert_eq!(
            dirs.config_file(),
            PathBuf::from("/tmp/devora-root/config/devora.toml")
        );
        assert_eq!(
            dirs.database_file(),
            PathBuf::from("/tmp/devora-root/data/devora.db")
        );
    }

    #[test]
    fn ensure_directories_is_idempotent() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirectories::from_root(temp.path().join("devora"));
        dirs.ensure_directories().unwrap();
        for dir in dirs.all() {
            assert!(dir.is_dir(), "{} should exist", dir.display());
        }
        // Calling again must not fail.
        dirs.ensure_directories().unwrap();
    }

    #[test]
    fn overrides_replace_data_and_runtimes_only() {
        let mut dirs = AppDirectories::from_root("/tmp/root");
        dirs.apply_overrides(
            Some(Path::new("/var/devora-data")),
            Some(Path::new("/opt/rt")),
        );
        assert_eq!(dirs.data, PathBuf::from("/var/devora-data"));
        assert_eq!(dirs.runtimes, PathBuf::from("/opt/rt"));
        assert_eq!(dirs.logs, PathBuf::from("/tmp/root/logs"));
        assert_eq!(
            dirs.database_file(),
            PathBuf::from("/var/devora-data/devora.db")
        );
    }
}
