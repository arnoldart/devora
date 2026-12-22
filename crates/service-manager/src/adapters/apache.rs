use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use devora_domain::{PlatformInfo, PortProtocol, ServiceInstance, ServicePort, ServiceType};
use devora_platform::{AppDirectories, ProcessSignal};
use devora_process_manager::{ProcessSpec, StopStrategy};

use crate::detection::{dedupe_paths, find_in_path};
use crate::{DetectedService, HealthStatus, ServiceAdapter, ServiceError, ServiceVersion};

pub const DEFAULT_APACHE_PORT: u16 = 8081;

pub struct ApacheAdapter;

impl ApacheAdapter {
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

pub(crate) fn parse_apache_version(output: &str) -> Option<String> {
    for token in output.split_whitespace() {
        if let Some(rest) = token.strip_prefix("Apache/") {
            let trimmed = rest
                .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                .to_string();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

impl ServiceAdapter for ApacheAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Apache
    }

    fn display_name(&self) -> &'static str {
        "Apache HTTP Server"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![ServicePort::new("HTTP", "127.0.0.1", DEFAULT_APACHE_PORT, PortProtocol::Tcp).unwrap()]
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedService> {
        let mut candidates = find_in_path("httpd");
        candidates.extend(find_in_path("apache2"));
        for known in [
            "/opt/homebrew/bin/httpd",
            "/usr/local/bin/httpd",
            "/usr/sbin/httpd",
            "/usr/sbin/apache2",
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
                    service_type: ServiceType::Apache,
                    name: format!("Apache {}", version.version),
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
                .arg("-v")
                .output()
                .map_err(|source| ServiceError::Command {
                    program: binary.to_path_buf(),
                    source,
                })?;
        if !output.status.success() {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
                reason: format!("`-v` exited with {}", output.status),
            });
        }
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_string();
        let version = parse_apache_version(&raw).ok_or_else(|| ServiceError::InvalidBinary {
            path: binary.to_path_buf(),
            reason: format!("could not parse Apache version: {raw:?}"),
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
            let base = dirs.data.join("services").join("apache").join(&instance.id);
            instance.data_dir = Some(base.to_string_lossy().to_string());
        }
        let base = Self::base_dir(instance)?;
        let www = base.join("www");
        let logs = PathBuf::from(&instance.log_dir);
        std::fs::create_dir_all(&www)?;
        std::fs::create_dir_all(&logs)?;
        let index_path = www.join("index.html");
        if !index_path.exists() {
            std::fs::write(&index_path, "<h1>Devora Apache is running</h1>\n")?;
        }
        let port = Self::port(instance).unwrap_or(DEFAULT_APACHE_PORT);
        let conf_path = base.join("httpd.conf");
        let conf = format!(
            "# Managed by Devora. Regenerated on every start.\n\
             ServerRoot \"{}\"\n\
             Listen 127.0.0.1:{port}\n\
             ServerName localhost:{port}\n\
             DocumentRoot \"{}\"\n\
             PidFile \"{}\"\n\
             ErrorLog \"{}\"\n",
            base.display(),
            www.display(),
            base.join("httpd.pid").display(),
            logs.join("error.log").display()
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
            .unwrap_or_else(|| base.join("httpd.conf"));
        Ok(ProcessSpec::new(&instance.binary_path)
            .args(["-DFOREGROUND", "-f"])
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

    fn connection_uri(&self, _instance: &ServiceInstance) -> Option<String> {
        None
    }

    fn web_ui_url(&self, instance: &ServiceInstance) -> Option<String> {
        let port = Self::port(instance)?;
        Some(format!("http://127.0.0.1:{port}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_apache_version_output() {
        assert_eq!(
            parse_apache_version("Server version: Apache/2.4.62 (Unix)").as_deref(),
            Some("2.4.62")
        );
    }
}
