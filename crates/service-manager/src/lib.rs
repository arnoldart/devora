//! Service adapters and orchestration for Mailpit and PostgreSQL.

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
    InstallSource, PlatformInfo, ServiceInstance, ServicePort, ServiceStatus, ServiceType,
};
use devora_downloader::{
    CancelToken, DownloadError, DownloadProgress, DownloadRequest, Downloader,
};
use devora_platform::AppDirectories;

pub use adapters::{
    ApacheAdapter, MailpitAdapter, MariadbAdapter, MemcachedAdapter, MysqlAdapter, NginxAdapter,
    PostgresqlAdapter, RedisAdapter,
};
pub use manifest::{
    manifest_for, platform_key, ArtifactFormat, ManifestArtifact, ManifestVersion, ServiceManifest,
};
pub use types::{DetectedService, HealthStatus, ReloadCommand, ServiceAdapter, ServiceVersion};

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("unsupported service type: {0:?}")]
    UnsupportedService(ServiceType),
    #[error("invalid binary {path}: {reason}", path = path.display())]
    InvalidBinary { path: PathBuf, reason: String },
    #[error("failed to run {program}: {source}", program = program.display())]
    Command {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{program} failed with status {status}: {stderr}", program = program.display())]
    CommandFailed {
        program: PathBuf,
        status: String,
        stderr: String,
    },
    #[error("instance is missing its data directory")]
    MissingDataDir,
    #[error("instance is missing required port: {0}")]
    MissingPort(String),
    #[error("no manifest available for service {0:?}")]
    NoManifest(ServiceType),
    #[error("managed install is not available for {service_type:?}: {note}")]
    ManagedInstallUnavailable {
        service_type: ServiceType,
        note: String,
    },
    #[error("no release {version} found in manifest for {service_type:?}")]
    VersionNotFound {
        service_type: ServiceType,
        version: String,
    },
    #[error("no artifact for platform {platform} in manifest for {service_type:?}")]
    UnsupportedPlatform {
        service_type: ServiceType,
        platform: String,
    },
    #[error("invalid manifest for {service_type:?}: {reason}")]
    InvalidManifest {
        service_type: ServiceType,
        reason: String,
    },
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Registry of service adapters plus managed-install orchestration.
#[derive(Clone)]
pub struct ServiceManager {
    adapters: Arc<Vec<Box<dyn ServiceAdapter>>>,
    dirs: AppDirectories,
    platform: PlatformInfo,
}

impl ServiceManager {
    pub fn new(dirs: AppDirectories, platform: PlatformInfo) -> Self {
        let adapters: Vec<Box<dyn ServiceAdapter>> = vec![
            Box::new(MailpitAdapter),
            Box::new(PostgresqlAdapter),
            Box::new(NginxAdapter),
            Box::new(MysqlAdapter),
            Box::new(MariadbAdapter),
            Box::new(RedisAdapter),
            Box::new(ApacheAdapter),
            Box::new(MemcachedAdapter),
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

    pub fn supported_services(&self) -> Vec<ServiceType> {
        self.adapters
            .iter()
            .map(|adapter| adapter.service_type())
            .collect()
    }

    pub fn adapter(&self, service_type: ServiceType) -> Result<&dyn ServiceAdapter, ServiceError> {
        self.adapters
            .iter()
            .find(|adapter| adapter.service_type() == service_type)
            .map(|adapter| adapter.as_ref())
            .ok_or(ServiceError::UnsupportedService(service_type))
    }

    pub fn default_ports(
        &self,
        service_type: ServiceType,
    ) -> Result<Vec<ServicePort>, ServiceError> {
        Ok(self.adapter(service_type)?.default_ports())
    }

    /// Scan the machine read-only for existing Mailpit and PostgreSQL
    /// installations.
    pub fn scan_external(&self) -> Vec<DetectedService> {
        let mut detected = Vec::new();
        for adapter in self.adapters.iter() {
            detected.extend(adapter.detect_external(&self.platform));
        }
        detected
    }

    pub fn manifests(&self) -> Vec<ServiceManifest> {
        self.adapters
            .iter()
            .filter_map(|adapter| manifest_for(adapter.service_type()))
            .collect()
    }

    pub fn create_instance(
        &self,
        service_type: ServiceType,
        name: String,
        source: InstallSource,
        version: String,
        binary_path: PathBuf,
        ports: Vec<ServicePort>,
    ) -> Result<ServiceInstance, ServiceError> {
        self.adapter(service_type)?;
        let prefix = match service_type {
            ServiceType::Mailpit => "mailpit",
            ServiceType::Postgresql => "pg",
            other => other.as_str(),
        };
        let tag = match source {
            InstallSource::Managed => "mgd",
            InstallSource::External => "ext",
        };
        let id = format!("{prefix}-{tag}-{}", generate_short_id());
        let data_dir = self
            .dirs
            .data
            .join("services")
            .join(service_type.as_str())
            .join(&id);
        let log_dir = self.dirs.logs.join("services").join(&id);
        let now = now_rfc3339();
        let config_path = match service_type {
            ServiceType::Postgresql => {
                Some(data_dir.join("devora.conf").to_string_lossy().to_string())
            }
            ServiceType::Nginx => Some(data_dir.join("nginx.conf").to_string_lossy().to_string()),
            ServiceType::Mysql | ServiceType::Mariadb => {
                Some(data_dir.join("my.cnf").to_string_lossy().to_string())
            }
            _ => None,
        };
        Ok(ServiceInstance {
            id,
            service_type,
            name,
            source,
            version,
            binary_path: binary_path.to_string_lossy().to_string(),
            config_path,
            data_dir: Some(data_dir.to_string_lossy().to_string()),
            ports,
            status: ServiceStatus::Stopped,
            log_dir: log_dir.to_string_lossy().to_string(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Download, verify, extract, validate, and install a managed service
    /// version into `<services_dir>/<service>/<version>/`, then return an
    /// unpersisted `ServiceInstance` pointing at the managed binary.
    pub async fn install_managed(
        &self,
        service_type: ServiceType,
        version: Option<&str>,
        cancel: CancelToken,
        on_progress: &mut (dyn FnMut(DownloadProgress) + Send),
    ) -> Result<ServiceInstance, ServiceError> {
        let adapter = self.adapter(service_type)?;
        let manifest = manifest_for(service_type).ok_or(ServiceError::NoManifest(service_type))?;
        if manifest.versions.is_empty() {
            return Err(ServiceError::ManagedInstallUnavailable {
                service_type,
                note: manifest.managed_install_note.clone().unwrap_or_else(|| {
                    "No managed package is published for this service.".to_string()
                }),
            });
        }
        let manifest_version =
            match version {
                Some(requested) => manifest.find_version(requested).ok_or_else(|| {
                    ServiceError::VersionNotFound {
                        service_type,
                        version: requested.to_string(),
                    }
                })?,
                None => manifest
                    .latest_version()
                    .ok_or(ServiceError::NoManifest(service_type))?,
            };
        let platform = platform_key(&self.platform);
        let artifact =
            manifest_version
                .artifacts
                .get(&platform)
                .ok_or(ServiceError::UnsupportedPlatform {
                    service_type,
                    platform,
                })?;
        let _format = artifact
            .format()
            .ok_or_else(|| ServiceError::InvalidManifest {
                service_type,
                reason: format!("unsupported archive type {:?}", artifact.archive),
            })?;
        let binary_rel = validate_relative_binary(&artifact.binary).ok_or_else(|| {
            ServiceError::InvalidManifest {
                service_type,
                reason: format!("unsafe binary path {:?}", artifact.binary),
            }
        })?;
        let version_dir_name = manifest_version.version.trim_start_matches('v');
        let target_dir = self
            .dirs
            .services
            .join(service_type.as_str())
            .join(version_dir_name);
        let target_binary = target_dir.join(&binary_rel);

        let installed_version = if detection::is_executable_file(&target_binary) {
            match adapter.validate_binary(&target_binary) {
                Ok(validated) => validated.version,
                Err(_) => {
                    self.download_and_install(
                        service_type,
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
                service_type,
                artifact,
                &binary_rel,
                &target_dir,
                cancel,
                on_progress,
            )
            .await?
        };

        let ports = adapter.default_ports();
        self.create_instance(
            service_type,
            format!("{} {}", adapter.display_name(), installed_version),
            InstallSource::Managed,
            installed_version,
            target_binary,
            ports,
        )
    }

    async fn download_and_install(
        &self,
        service_type: ServiceType,
        artifact: &ManifestArtifact,
        binary_rel: &Path,
        target_dir: &Path,
        cancel: CancelToken,
        on_progress: &mut (dyn FnMut(DownloadProgress) + Send),
    ) -> Result<String, ServiceError> {
        let adapter = self.adapter(service_type)?;
        let downloader = Downloader::new()?;
        let job_id = format!("{}-{}", service_type.as_str(), generate_short_id());
        let request = DownloadRequest {
            job_id,
            url: artifact.url.clone(),
            expected_sha256: artifact.sha256.clone(),
            file_name: artifact.file_name(),
            staging_root: self.dirs.cache.join("staging"),
            cancel,
        };
        let downloaded = downloader.download(&request, on_progress).await?;
        let extract_dir = downloaded.staging_dir.join("extracted");

        let install_result = (|| -> Result<String, ServiceError> {
            devora_archive::extract(&downloaded.path, &extract_dir)?;
            let root = resolve_extracted_root(&extract_dir);
            let extracted_binary = root.join(binary_rel);
            ensure_executable(&extracted_binary)?;
            let validated = adapter.validate_binary(&extracted_binary)?;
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

/// Archives such as the official nginx Windows zip wrap everything in a
/// single top-level directory; treat that directory as the install root.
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

fn ensure_executable(path: &Path) -> Result<(), ServiceError> {
    if !path.is_file() {
        return Err(ServiceError::InvalidBinary {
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
    use devora_domain::{Arch, OsKind, PortProtocol};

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
    fn create_instance_uses_isolated_paths_and_short_ids() {
        let (_temp, dirs) = test_dirs();
        let manager = ServiceManager::new(dirs.clone(), test_platform());
        let ports = manager.default_ports(ServiceType::Postgresql).unwrap();
        let instance = manager
            .create_instance(
                ServiceType::Postgresql,
                "PostgreSQL 17".to_string(),
                InstallSource::External,
                "17.12".to_string(),
                PathBuf::from("/opt/homebrew/bin/postgres"),
                ports,
            )
            .unwrap();
        assert!(instance.id.starts_with("pg-ext-"));
        let data_dir = PathBuf::from(instance.data_dir.as_ref().unwrap());
        assert!(data_dir.starts_with(dirs.data.join("services").join("postgresql")));
        let log_dir = PathBuf::from(&instance.log_dir);
        assert!(log_dir.starts_with(dirs.logs.join("services")));
        assert!(instance
            .config_path
            .as_ref()
            .unwrap()
            .ends_with("devora.conf"));
        assert_eq!(instance.ports[0].port, 5432);
    }

    #[test]
    fn mailpit_start_command_is_direct_and_uses_instance_ports() {
        let (_temp, dirs) = test_dirs();
        let manager = ServiceManager::new(dirs.clone(), test_platform());
        let ports = vec![
            ServicePort::new("SMTP", "127.0.0.1", 1125, PortProtocol::Tcp).unwrap(),
            ServicePort::new("Web UI", "127.0.0.1", 8125, PortProtocol::Tcp).unwrap(),
        ];
        let mut instance = manager
            .create_instance(
                ServiceType::Mailpit,
                "Mailpit 1.34.1".to_string(),
                InstallSource::External,
                "1.34.1".to_string(),
                PathBuf::from("/opt/homebrew/bin/mailpit"),
                ports,
            )
            .unwrap();
        let adapter = manager.adapter(ServiceType::Mailpit).unwrap();
        adapter.prepare_instance(&mut instance, &dirs).unwrap();
        let data_dir = instance.data_dir.clone().unwrap();
        assert!(Path::new(&data_dir).is_dir());

        let spec = adapter.build_start_command(&instance).unwrap();
        assert_eq!(spec.executable, PathBuf::from("/opt/homebrew/bin/mailpit"));
        assert_eq!(spec.args[0], "--smtp");
        assert_eq!(spec.args[1], "127.0.0.1:1125");
        assert_eq!(spec.args[2], "--listen");
        assert_eq!(spec.args[3], "127.0.0.1:8125");
        assert_eq!(spec.args[4], "--database");
        assert!(spec.args[5].ends_with("mailpit.db"));
        assert_eq!(spec.working_dir, Some(PathBuf::from(data_dir)));
        assert_eq!(
            adapter.web_ui_url(&instance).as_deref(),
            Some("http://127.0.0.1:8125")
        );
    }

    #[test]
    fn postgres_stop_strategy_uses_pg_ctl_fast_shutdown() {
        let (_temp, dirs) = test_dirs();
        let manager = ServiceManager::new(dirs.clone(), test_platform());
        let instance = manager
            .create_instance(
                ServiceType::Postgresql,
                "PostgreSQL 17".to_string(),
                InstallSource::External,
                "17.12".to_string(),
                PathBuf::from("/opt/homebrew/bin/postgres"),
                manager.default_ports(ServiceType::Postgresql).unwrap(),
            )
            .unwrap();
        let adapter = manager.adapter(ServiceType::Postgresql).unwrap();
        match adapter.stop_strategy(&instance) {
            devora_process_manager::StopStrategy::CustomCommand { program, args, .. } => {
                assert!(program.ends_with("pg_ctl"));
                assert!(args.windows(2).any(|pair| pair == ["-m", "fast"]));
                assert!(args.iter().any(|arg| arg == "stop"));
            }
            other => panic!("unexpected stop strategy: {other:?}"),
        }
    }

    #[test]
    fn memcached_defaults_and_start_command() {
        let (_temp, dirs) = test_dirs();
        let manager = ServiceManager::new(dirs.clone(), test_platform());
        let ports = manager.default_ports(ServiceType::Memcached).unwrap();
        assert_eq!(ports[0].port, 11211);
        let mut instance = manager
            .create_instance(
                ServiceType::Memcached,
                "Memcached 1.6".to_string(),
                InstallSource::External,
                "1.6.24".to_string(),
                PathBuf::from("/opt/homebrew/bin/memcached"),
                ports,
            )
            .unwrap();
        let adapter = manager.adapter(ServiceType::Memcached).unwrap();
        adapter.prepare_instance(&mut instance, &dirs).unwrap();
        let spec = adapter.build_start_command(&instance).unwrap();
        let args: Vec<&str> = spec.args.iter().map(String::as_str).collect();
        assert_eq!(
            args,
            vec!["-p", "11211", "-l", "127.0.0.1", "-U", "0", "-m", "64"]
        );
        assert_eq!(
            adapter.connection_uri(&instance).as_deref(),
            Some("memcached://127.0.0.1:11211")
        );
    }

    #[tokio::test]
    async fn postgres_managed_install_reports_clear_unavailability() {
        let (_temp, dirs) = test_dirs();
        let manager = ServiceManager::new(dirs, test_platform());
        let cancel = CancelToken::new();
        let error = manager
            .install_managed(ServiceType::Postgresql, None, cancel, &mut |_| {})
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            ServiceError::ManagedInstallUnavailable { .. }
        ));
        assert!(error.to_string().contains("Managed install is not offered"));
    }
}
