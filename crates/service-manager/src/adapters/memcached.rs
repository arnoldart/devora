use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use devora_domain::{PlatformInfo, PortProtocol, ServiceInstance, ServicePort, ServiceType};
use devora_platform::{AppDirectories, ProcessSignal};
use devora_process_manager::{ProcessSpec, StopStrategy};

use crate::detection::{dedupe_paths, find_in_path};
use crate::{DetectedService, HealthStatus, ServiceAdapter, ServiceError, ServiceVersion};

pub const DEFAULT_MEMCACHED_PORT: u16 = 11211;

pub struct MemcachedAdapter;

impl MemcachedAdapter {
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

pub(crate) fn parse_memcached_version(output: &str) -> Option<String> {
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        if let Some(first) = parts.next() {
            if first.eq_ignore_ascii_case("memcached") {
                if let Some(token) = parts.next() {
                    let clean: String = token
                        .chars()
                        .take_while(|c| c.is_ascii_digit() || *c == '.')
                        .collect();
                    let clean = clean.trim_end_matches('.').to_string();
                    if clean.contains('.') {
                        return Some(clean);
                    }
                }
            }
        }
    }
    None
}

impl ServiceAdapter for MemcachedAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Memcached
    }

    fn display_name(&self) -> &'static str {
        "Memcached"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![ServicePort::new(
            "Memcached",
            "127.0.0.1",
            DEFAULT_MEMCACHED_PORT,
            PortProtocol::Tcp,
        )
        .unwrap()]
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedService> {
        let mut candidates = find_in_path("memcached");
        for known in [
            "/opt/homebrew/bin/memcached",
            "/usr/local/bin/memcached",
            "/usr/bin/memcached",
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
                    service_type: ServiceType::Memcached,
                    name: format!("Memcached {}", version.version),
                    version: version.version,
                    binary_path: binary,
                    source_hint: source_hint.to_string(),
                });
            }
        }
        found
    }

    fn validate_binary(&self, binary: &Path) -> Result<ServiceVersion, ServiceError> {
        let output =
            Command::new(binary)
                .arg("-h")
                .output()
                .map_err(|source| ServiceError::Command {
                    program: binary.to_path_buf(),
                    source,
                })?;
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_string();
        let version = parse_memcached_version(&raw).ok_or_else(|| ServiceError::InvalidBinary {
            path: binary.to_path_buf(),
            reason: format!(
                "could not parse Memcached version (exit {}): {raw:?}",
                output.status
            ),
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
            let base = dirs
                .data
                .join("services")
                .join("memcached")
                .join(&instance.id);
            instance.data_dir = Some(base.to_string_lossy().to_string());
        }
        let base = Self::base_dir(instance)?;
        std::fs::create_dir_all(&base)?;
        Ok(())
    }

    fn build_start_command(&self, instance: &ServiceInstance) -> Result<ProcessSpec, ServiceError> {
        let base = Self::base_dir(instance)?;
        let port = Self::port(instance).unwrap_or(DEFAULT_MEMCACHED_PORT);
        Ok(ProcessSpec::new(&instance.binary_path)
            .arg("-p")
            .arg(port.to_string())
            .arg("-l")
            .arg("127.0.0.1")
            .arg("-U")
            .arg("0")
            .arg("-m")
            .arg("64")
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
        Some(format!("memcached://127.0.0.1:{port}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_memcached_version_output() {
        assert_eq!(
            parse_memcached_version("memcached 1.6.24\n-p, --port=<num> ...").as_deref(),
            Some("1.6.24")
        );
        assert_eq!(parse_memcached_version("usage: memcached"), None);
    }
}
