//! Runtime adapters (Node.js, PHP) and managed-install orchestration.

mod adapters;
mod detection;
mod manifest;
mod types;

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use chrono::{SecondsFormat, Utc};
use devora_archive::ArchiveError;
use devora_domain::{
    InstallSource, PlatformInfo, RuntimeInstallation, RuntimeType, ValidationStatus,
};
use devora_downloader::{
    CancelToken, DownloadError, DownloadProgress, DownloadRequest, Downloader,
};
use devora_platform::AppDirectories;

pub use adapters::{
    BunAdapter, DenoAdapter, GoAdapter, JavaAdapter, NodejsAdapter, PhpAdapter, PythonAdapter,
    RubyAdapter, RustAdapter,
};
pub use detection::install_dir_for;
pub use manifest::{
    find_checksum, is_newer_version, manifest_for, platform_key, RuntimeManifest,
    RuntimeManifestArtifact, RuntimeManifestVersion,
};
pub use types::{DetectedRuntime, RuntimeAdapter, RuntimeEnv, RuntimeVersion};

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("unsupported runtime type: {0:?}")]
    UnsupportedRuntime(RuntimeType),
    #[error("no manifest available for runtime {0:?}")]
    NoManifest(RuntimeType),
    #[error("managed install is not available for {runtime_type:?}: {note}")]
    ManagedInstallUnavailable {
        runtime_type: RuntimeType,
        note: String,
    },
    #[error("no release {version} found in manifest for {runtime_type:?}")]
    VersionNotFound {
        runtime_type: RuntimeType,
        version: String,
    },
    #[error("no artifact for platform {platform} in manifest for {runtime_type:?}")]
    UnsupportedPlatform {
        runtime_type: RuntimeType,
        platform: String,
    },
    #[error("invalid manifest for {runtime_type:?}: {reason}")]
    InvalidManifest {
        runtime_type: RuntimeType,
        reason: String,
    },
    #[error("invalid binary {path}: {reason}", path = path.display())]
    InvalidBinary { path: PathBuf, reason: String },
    #[error("failed to run {program}: {source}", program = program.display())]
    Command {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not read checksum list {url}: {reason}")]
    ChecksumSource { url: String, reason: String },
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Registry of runtime adapters plus managed-install orchestration.
#[derive(Clone)]
pub struct RuntimeManager {
    adapters: Arc<Vec<Box<dyn RuntimeAdapter>>>,
    dirs: AppDirectories,
    platform: PlatformInfo,
}

impl RuntimeManager {
    pub fn new(dirs: AppDirectories, platform: PlatformInfo) -> Self {
        let adapters: Vec<Box<dyn RuntimeAdapter>> = vec![
            Box::new(NodejsAdapter),
            Box::new(PhpAdapter),
            Box::new(PythonAdapter),
            Box::new(GoAdapter),
            Box::new(JavaAdapter),
            Box::new(RustAdapter),
            Box::new(RubyAdapter),
            Box::new(BunAdapter),
            Box::new(DenoAdapter),
        ];
        Self {
            adapters: Arc::new(adapters),
            dirs,
            platform,
        }
    }

    pub fn dirs(&self) -> &AppDirectories {
        &self.dirs
    }

    pub fn platform(&self) -> &PlatformInfo {
        &self.platform
    }

    pub fn supported_runtimes(&self) -> Vec<RuntimeType> {
        self.adapters
            .iter()
            .map(|adapter| adapter.runtime_type())
            .collect()
    }

    pub fn adapter(&self, runtime_type: RuntimeType) -> Result<&dyn RuntimeAdapter, RuntimeError> {
        self.adapters
            .iter()
            .find(|adapter| adapter.runtime_type() == runtime_type)
            .map(|adapter| adapter.as_ref())
            .ok_or(RuntimeError::UnsupportedRuntime(runtime_type))
    }

    /// Scan the machine read-only for existing PHP and Node.js installations.
    pub fn scan_external(&self) -> Vec<DetectedRuntime> {
        let mut detected = Vec::new();
        for adapter in self.adapters.iter() {
            detected.extend(adapter.detect_external(&self.platform));
        }
        detected
    }

    pub fn manifests(&self) -> Vec<RuntimeManifest> {
        self.adapters
            .iter()
            .filter_map(|adapter| manifest_for(adapter.runtime_type()))
            .collect()
    }

    pub fn create_installation(
        &self,
        runtime_type: RuntimeType,
        source: InstallSource,
        version: String,
        executable_path: PathBuf,
        install_dir: Option<PathBuf>,
    ) -> Result<RuntimeInstallation, RuntimeError> {
        self.adapter(runtime_type)?;
        let prefix = match runtime_type {
            RuntimeType::Nodejs => "node",
            RuntimeType::Php => "php",
            RuntimeType::Python => "python",
            RuntimeType::Go => "go",
            RuntimeType::Java => "java",
            RuntimeType::Rust => "rust",
            RuntimeType::Ruby => "ruby",
            RuntimeType::Bun => "bun",
            RuntimeType::Deno => "deno",
        };
        let tag = match source {
            InstallSource::Managed => "mgd",
            InstallSource::External => "ext",
        };
        let id = format!("{prefix}-{tag}-{}", generate_short_id());
        let now = now_rfc3339();
        Ok(RuntimeInstallation {
            id,
            runtime_type,
            version,
            source,
            executable_path: executable_path.to_string_lossy().to_string(),
            install_dir: install_dir.map(|dir| dir.to_string_lossy().to_string()),
            os: self.platform.os.as_str().to_string(),
            arch: self.platform.arch.as_str().to_string(),
            is_default: false,
            validation_status: ValidationStatus::Valid,
            last_validated_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Download, verify against the manifest checksum list (e.g.
    /// `SHASUMS256.txt`), extract, validate, and install a managed runtime
    /// version into `<runtimes_dir>/<runtime>/<version>/`.
    pub async fn install_managed(
        &self,
        runtime_type: RuntimeType,
        version: Option<&str>,
        cancel: CancelToken,
        on_progress: &mut (dyn FnMut(DownloadProgress) + Send),
    ) -> Result<RuntimeInstallation, RuntimeError> {
        let adapter = self.adapter(runtime_type)?;
        let manifest = manifest_for(runtime_type).ok_or(RuntimeError::NoManifest(runtime_type))?;
        if manifest.versions.is_empty() {
            return Err(RuntimeError::ManagedInstallUnavailable {
                runtime_type,
                note: manifest.managed_install_note.clone().unwrap_or_else(|| {
                    "No managed package is published for this runtime.".to_string()
                }),
            });
        }
        let manifest_version =
            match version {
                Some(requested) => manifest.find_version(requested).ok_or_else(|| {
                    RuntimeError::VersionNotFound {
                        runtime_type,
                        version: requested.to_string(),
                    }
                })?,
                None => manifest
                    .latest_version()
                    .ok_or(RuntimeError::NoManifest(runtime_type))?,
            };
        let platform = platform_key(&self.platform);
        let artifact = manifest_version.artifacts.get(&platform).ok_or_else(|| {
            RuntimeError::UnsupportedPlatform {
                runtime_type,
                platform: platform.clone(),
            }
        })?;
        if devora_archive::detect_format(Path::new(&artifact.file_name())).is_none() {
            return Err(RuntimeError::InvalidManifest {
                runtime_type,
                reason: format!("unsupported archive type {:?}", artifact.archive),
            });
        }
        let binary_rel = validate_relative_binary(&artifact.binary).ok_or_else(|| {
            RuntimeError::InvalidManifest {
                runtime_type,
                reason: format!("unsafe binary path {:?}", artifact.binary),
            }
        })?;
        let version_dir_name = manifest_version.version.trim_start_matches('v');
        let target_dir = self
            .dirs
            .runtimes
            .join(runtime_type.as_str())
            .join(version_dir_name);
        let target_binary = target_dir.join(&binary_rel);

        let installed_version = if detection::is_executable_file(&target_binary) {
            match adapter.validate_executable(&target_binary) {
                Ok(validated) => validated.version,
                Err(_) => {
                    self.download_and_install(
                        runtime_type,
                        manifest_version,
                        artifact,
                        &binary_rel,
                        &target_dir,
                        cancel,
                        on_progress,
                    )
                    .await?
                }
            }
        } else {
            self.download_and_install(
                runtime_type,
                manifest_version,
                artifact,
                &binary_rel,
                &target_dir,
                cancel,
                on_progress,
            )
            .await?
        };

        self.create_installation(
            runtime_type,
            InstallSource::Managed,
            installed_version,
            target_binary,
            Some(target_dir),
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_and_install(
        &self,
        runtime_type: RuntimeType,
        manifest_version: &RuntimeManifestVersion,
        artifact: &RuntimeManifestArtifact,
        binary_rel: &Path,
        target_dir: &Path,
        cancel: CancelToken,
        on_progress: &mut (dyn FnMut(DownloadProgress) + Send),
    ) -> Result<String, RuntimeError> {
        let adapter = self.adapter(runtime_type)?;
        let downloader = Downloader::new()?;
        let file_name = artifact.file_name();
        let expected_sha256 = if let Some(checksums_url) = &manifest_version.checksums_url {
            let text = downloader.fetch_text(checksums_url, &cancel).await?;
            find_checksum(&text, &file_name).ok_or_else(|| RuntimeError::ChecksumSource {
                url: checksums_url.clone(),
                reason: format!("no checksum entry for {file_name}"),
            })?
        } else if let Some(sha256) = &artifact.sha256 {
            sha256.clone()
        } else {
            return Err(RuntimeError::InvalidManifest {
                runtime_type,
                reason: format!("no checksum source for {file_name}"),
            });
        };

        let job_id = format!("{}-{}", runtime_type.as_str(), generate_short_id());
        let request = DownloadRequest {
            job_id,
            url: artifact.url.clone(),
            expected_sha256,
            file_name,
            staging_root: self.dirs.cache.join("staging"),
            cancel,
        };
        let downloaded = downloader.download(&request, on_progress).await?;
        let extract_dir = downloaded.staging_dir.join("extracted");

        let install_result = (|| -> Result<String, RuntimeError> {
            devora_archive::extract(&downloaded.path, &extract_dir)?;
            let root = resolve_extracted_root(&extract_dir);
            let extracted_binary = root.join(binary_rel);
            ensure_executable(&extracted_binary)?;
            let validated = adapter.validate_executable(&extracted_binary)?;
            adapter.finalize_install(&root)?;
            if let Some(parent) = target_dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if target_dir.exists() {
                std::fs::remove_dir_all(target_dir)?;
            }
            match std::fs::rename(&root, target_dir) {
                Ok(()) => {}
                Err(_) => {
                    copy_dir_all(&root, target_dir)?;
                    std::fs::remove_dir_all(&root)?;
                }
            }
            Ok(validated.version)
        })();

        let _ = std::fs::remove_dir_all(&downloaded.staging_dir);
        install_result
    }
}

fn validate_relative_binary(binary: &str) -> Option<PathBuf> {
    let path = Path::new(binary);
    if path.as_os_str().is_empty() || path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            _ => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

/// Archives such as official Node.js tarballs wrap everything in a single
/// top-level directory; treat that directory as the install root.
fn resolve_extracted_root(extract_dir: &Path) -> PathBuf {
    let Ok(entries) = std::fs::read_dir(extract_dir) else {
        return extract_dir.to_path_buf();
    };
    let entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    if entries.len() == 1 && entries[0].is_dir() {
        entries
            .into_iter()
            .next()
            .unwrap_or_else(|| extract_dir.to_path_buf())
    } else {
        extract_dir.to_path_buf()
    }
}

fn ensure_executable(path: &Path) -> Result<(), RuntimeError> {
    if !path.is_file() {
        return Err(RuntimeError::InvalidBinary {
            path: path.to_path_buf(),
            reason: "archive did not contain the expected binary".to_string(),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(path)?;
        let mut permissions = metadata.permissions();
        let mode = permissions.mode();
        if mode & 0o111 == 0 {
            permissions.set_mode(mode | 0o755);
            std::fs::set_permissions(path, permissions)?;
        }
    }
    Ok(())
}

fn copy_dir_all(source: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target = dest.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn generate_short_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| u64::from(duration.subsec_nanos()))
        .unwrap_or(0);
    let mixed = nanos
        .wrapping_mul(2_654_435_761)
        .wrapping_add(counter.wrapping_mul(97));
    format!("{:08x}", (mixed & 0xffff_ffff) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use devora_domain::{Arch, OsKind};

    fn test_dirs() -> (tempfile::TempDir, AppDirectories) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirectories::from_root(temp.path().join("devora"));
        dirs.ensure_directories().unwrap();
        (temp, dirs)
    }

    fn test_platform() -> PlatformInfo {
        PlatformInfo {
            os: OsKind::MacOs,
            os_version: "15.0".to_string(),
            arch: Arch::Aarch64,
        }
    }

    #[test]
    fn create_installation_uses_expected_ids_and_metadata() {
        let (_temp, dirs) = test_dirs();
        let manager = RuntimeManager::new(dirs.clone(), test_platform());
        let node = manager
            .create_installation(
                RuntimeType::Nodejs,
                InstallSource::External,
                "24.24.0".to_string(),
                PathBuf::from("/opt/node/bin/node"),
                Some(PathBuf::from("/opt/node")),
            )
            .unwrap();
        assert!(node.id.starts_with("node-ext-"));
        assert_eq!(node.os, "macOS");
        assert_eq!(node.arch, "aarch64");
        assert_eq!(node.validation_status, ValidationStatus::Valid);
        assert!(node.last_validated_at.is_some());
        assert!(!node.is_default);

        let php = manager
            .create_installation(
                RuntimeType::Php,
                InstallSource::Managed,
                "8.4.29".to_string(),
                PathBuf::from("/runtimes/php/8.4.29/php.exe"),
                Some(PathBuf::from("/runtimes/php/8.4.29")),
            )
            .unwrap();
        assert!(php.id.starts_with("php-mgd-"));
    }

    #[test]
    fn node_resolve_env_prepends_bin_dir_without_touching_process_path() {
        let (_temp, dirs) = test_dirs();
        let manager = RuntimeManager::new(dirs, test_platform());
        let installation = manager
            .create_installation(
                RuntimeType::Nodejs,
                InstallSource::External,
                "24.24.0".to_string(),
                PathBuf::from("/opt/node/bin/node"),
                Some(PathBuf::from("/opt/node")),
            )
            .unwrap();
        let before = std::env::var("PATH").ok();
        let env = manager
            .adapter(RuntimeType::Nodejs)
            .unwrap()
            .resolve_env(&installation);
        assert_eq!(env.path_prepend, vec![PathBuf::from("/opt/node/bin")]);
        let merged = env.path_env_value(before.as_deref());
        assert!(merged.starts_with("/opt/node/bin"));
        assert_eq!(std::env::var("PATH").ok(), before);
    }

    #[test]
    fn php_managed_install_reports_unsupported_platform_on_macos() {
        let (_temp, dirs) = test_dirs();
        let manager = RuntimeManager::new(dirs, test_platform());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let cancel = CancelToken::new();
        let error = runtime
            .block_on(manager.install_managed(RuntimeType::Php, None, cancel, &mut |_| {}))
            .unwrap_err();
        assert!(matches!(error, RuntimeError::UnsupportedPlatform { .. }));
        let _ = manager
            .adapter(RuntimeType::Php)
            .unwrap()
            .detect_external(&test_platform());
    }

    #[test]
    fn php_managed_install_creates_local_ini_and_env() {
        let (_temp, dirs) = test_dirs();
        let manager = RuntimeManager::new(dirs, test_platform());
        let install_dir = manager.dirs().runtimes.join("php").join("8.4.29");
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::write(install_dir.join("php.ini-development"), "; dev template\n").unwrap();
        let adapter = manager.adapter(RuntimeType::Php).unwrap();
        adapter.finalize_install(&install_dir).unwrap();
        assert!(install_dir.join("php.ini").is_file());

        let installation = manager
            .create_installation(
                RuntimeType::Php,
                InstallSource::Managed,
                "8.4.29".to_string(),
                install_dir.join("php.exe"),
                Some(install_dir.clone()),
            )
            .unwrap();
        let env = adapter.resolve_env(&installation);
        assert_eq!(env.path_prepend, vec![install_dir.clone()]);
        assert_eq!(
            env.var("PHPRC"),
            Some(install_dir.to_string_lossy().as_ref())
        );
    }
}
