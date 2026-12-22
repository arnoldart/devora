use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use devora_domain::{PlatformInfo, PortProtocol, ServiceInstance, ServicePort, ServiceType};
use devora_platform::{AppDirectories, ProcessSignal};
use devora_process_manager::{ProcessSpec, StopStrategy};

use crate::detection::{dedupe_paths, find_in_path};
use crate::{DetectedService, HealthStatus, ServiceAdapter, ServiceError, ServiceVersion};

pub const DEFAULT_REDIS_PORT: u16 = 6379;

pub struct RedisAdapter;

impl RedisAdapter {
    fn base_dir(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
        instance
            .data_dir
            .as_deref()
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .ok_or(ServiceError::MissingDataDir)
    }

    fn port(instance: &ServiceInstance) -> Option<u16> {
        instance.ports.first().map(|port| port.port)
    }
}

pub(crate) fn parse_redis_version(output: &str) -> Option<String> {
    for token in output.split_whitespace() {
        let candidate = token.strip_prefix("v=").unwrap_or(token);
        if candidate.chars().next().is_some_and(|c| c.is_ascii_digit()) && candidate.contains('.') {
            let trimmed = candidate
                .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                .to_string();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

impl ServiceAdapter for RedisAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Redis
    }

    fn display_name(&self) -> &'static str {
        "Redis"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![ServicePort::new("Redis", "127.0.0.1", DEFAULT_REDIS_PORT, PortProtocol::Tcp).unwrap()]
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedService> {
        let mut candidates = find_in_path("redis-server");
        for known in [
            "/opt/homebrew/bin/redis-server",
            "/usr/local/bin/redis-server",
            "/usr/bin/redis-server",
        ] {
            let path = PathBuf::from(known);
            if path.is_file() {
                candidates.push(path);
            }
        }
        let mut found = Vec::new();
        for binary in dedupe_paths(candidates) {
            if let Ok(version) = self.validate_binary(&binary) {
                let source_hint = if binary.to_string_lossy().contains("homebrew") {
                    "Homebrew"
                } else {
                    "PATH / system"
                };
                found.push(DetectedService {
                    service_type: ServiceType::Redis,
                    name: format!("Redis {}", version.version),
                    version: version.version,
                    binary_path: binary,
                    source_hint: source_hint.to_string(),
                });
            }
        }
        found
    }

    fn validate_binary(&self, binary: &Path) -> Result<ServiceVersion, ServiceError> {
        let output = Command::new(binary)
            .arg("--version")
            .output()
            .map_err(|source| ServiceError::Command {
                program: binary.to_path_buf(),
                source,
            })?;
        if !output.status.success() {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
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
        let version = parse_redis_version(&raw).ok_or_else(|| ServiceError::InvalidBinary {
            path: binary.to_path_buf(),
            reason: format!("could not parse Redis version: {raw:?}"),
        })?;
        Ok(ServiceVersion { version, raw })
    }

    fn prepare_instance(
        &self,
        instance: &mut ServiceInstance,
        dirs: &AppDirectories,
    ) -> Result<(), ServiceError> {
        if instance
            .data_dir
            .as_deref()
            .map(str::is_empty)
            .unwrap_or(true)
        {
            let base = dirs.data.join("services").join("redis").join(&instance.id);
            instance.data_dir = Some(base.to_string_lossy().to_string());
        }
        let base = Self::base_dir(instance)?;
        let data = base.join("data");
        std::fs::create_dir_all(&data)?;
        let port = Self::port(instance).unwrap_or(DEFAULT_REDIS_PORT);
        let conf_path = base.join("redis.conf");
        let conf = format!(
            "# Managed by Devora. Regenerated on every start.\n\
             bind 127.0.0.1\n\
             port {port}\n\
             daemonize no\n\
             dir \"{}\"\n\
             appendonly no\n",
            data.display()
        );
        std::fs::write(&conf_path, conf)?;
        instance.config_path = Some(conf_path.to_string_lossy().to_string());
        Ok(())
    }

    fn build_start_command(&self, instance: &ServiceInstance) -> Result<ProcessSpec, ServiceError> {
        let base = Self::base_dir(instance)?;
        let conf_path = instance
            .config_path
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| base.join("redis.conf"));
        Ok(ProcessSpec::new(&instance.binary_path)
            .arg(conf_path.to_string_lossy().to_string())
            .working_dir(base))
    }

    fn stop_strategy(&self, _instance: &ServiceInstance) -> StopStrategy {
        StopStrategy::Signal {
            signal: ProcessSignal::Terminate,
            timeout: Duration::from_secs(5),
        }
    }

    fn health_check(&self, instance: &ServiceInstance) -> HealthStatus {
        let Some(port) = Self::port(instance) else {
            return HealthStatus::Unknown;
        };
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        match TcpStream::connect_timeout(&addr, Duration::from_millis(400)) {
            Ok(_) => HealthStatus::Healthy,
            Err(error) => HealthStatus::Unhealthy(error.to_string()),
        }
    }

    fn connection_uri(&self, instance: &ServiceInstance) -> Option<String> {
        let port = Self::port(instance)?;
        Some(format!("redis://127.0.0.1:{port}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_redis_version_output() {
        assert_eq!(
            parse_redis_version("Redis server v=7.4.2 sha=00000000:0 malloc=libc bits=64")
                .as_deref(),
            Some("7.4.2")
        );
    }
}
