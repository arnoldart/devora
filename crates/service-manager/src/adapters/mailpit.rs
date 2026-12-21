use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use devora_domain::{PlatformInfo, PortProtocol, ServiceInstance, ServicePort, ServiceType};
use devora_platform::{AppDirectories, ProcessSignal};
use devora_process_manager::{ProcessSpec, StopStrategy};

use crate::detection::{
    dedupe_paths, executable_name, find_in_path, is_executable_file, source_hint_for,
};
use crate::types::{DetectedService, HealthStatus, ServiceAdapter, ServiceVersion};
use crate::ServiceError;

pub struct MailpitAdapter;

impl MailpitAdapter {
    fn smtp_port(instance: &ServiceInstance) -> u16 {
        port_for_label(instance, "SMTP").unwrap_or(1025)
    }

    fn http_port(instance: &ServiceInstance) -> u16 {
        port_for_label(instance, "Web UI").unwrap_or(8025)
    }
}

fn port_for_label(instance: &ServiceInstance, label: &str) -> Option<u16> {
    instance
        .ports
        .iter()
        .find(|port| port.label.eq_ignore_ascii_case(label))
        .or_else(|| {
            if label == "SMTP" {
                instance.ports.first()
            } else if label == "Web UI" {
                instance.ports.get(1)
            } else {
                None
            }
        })
        .map(|port| port.port)
}

fn parse_version(raw: &str) -> Option<String> {
    for token in raw.split_whitespace() {
        let trimmed = token
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != 'v' && c != 'V');
        let candidate = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let clean: String = candidate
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

impl ServiceAdapter for MailpitAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Mailpit
    }

    fn display_name(&self) -> &'static str {
        "Mailpit"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![
            ServicePort::new("SMTP", "127.0.0.1", 1025, PortProtocol::Tcp)
                .expect("valid default SMTP port"),
            ServicePort::new("Web UI", "127.0.0.1", 8025, PortProtocol::Tcp)
                .expect("valid default Web UI port"),
        ]
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedService> {
        let exe = executable_name("mailpit");
        let mut candidates = find_in_path(&exe);

        #[cfg(target_os = "macos")]
        {
            candidates.push(PathBuf::from("/opt/homebrew/bin").join(&exe));
            candidates.push(PathBuf::from("/usr/local/bin").join(&exe));
        }
        #[cfg(target_os = "linux")]
        {
            candidates.push(PathBuf::from("/usr/local/bin").join(&exe));
            candidates.push(PathBuf::from("/usr/bin").join(&exe));
        }
        #[cfg(target_os = "windows")]
        {
            candidates.push(PathBuf::from("C:\\Program Files\\Mailpit").join(&exe));
        }

        let candidates: Vec<PathBuf> = candidates
            .into_iter()
            .filter(|path| is_executable_file(path))
            .collect();

        let mut detected = Vec::new();
        for path in dedupe_paths(candidates) {
            if let Ok(version) = self.validate_binary(&path) {
                let source_hint = source_hint_for(&path, "PATH");
                detected.push(DetectedService {
                    service_type: ServiceType::Mailpit,
                    name: format!("Mailpit {}", version.version),
                    version: version.version,
                    binary_path: path,
                    source_hint,
                });
            }
        }
        detected
    }

    fn validate_binary(&self, binary: &Path) -> Result<ServiceVersion, ServiceError> {
        if !is_executable_file(binary) {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
                reason: "file is missing or not executable".to_string(),
            });
        }
        // `--no-release-check` keeps validation offline; newer Mailpit builds
        // otherwise query GitHub and exit non-zero when that check fails.
        let output = std::process::Command::new(binary)
            .args(["version", "--no-release-check"])
            .output()
            .map_err(|source| ServiceError::Command {
                program: binary.to_path_buf(),
                source,
            })?;
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = raw.trim().to_string();
        let version = parse_version(&raw).ok_or_else(|| ServiceError::InvalidBinary {
            path: binary.to_path_buf(),
            reason: if output.status.success() {
                format!("could not parse version output: {raw:?}")
            } else {
                format!("`version` exited with {}: {raw}", output.status)
            },
        })?;
        Ok(ServiceVersion { version, raw })
    }

    fn prepare_instance(
        &self,
        instance: &mut ServiceInstance,
        dirs: &AppDirectories,
    ) -> Result<(), ServiceError> {
        let data_dir = match &instance.data_dir {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => dirs
                .data
                .join("services")
                .join("mailpit")
                .join(&instance.id),
        };
        std::fs::create_dir_all(&data_dir)?;
        instance.data_dir = Some(data_dir.to_string_lossy().to_string());
        Ok(())
    }

    fn build_start_command(&self, instance: &ServiceInstance) -> Result<ProcessSpec, ServiceError> {
        let data_dir = PathBuf::from(
            instance
                .data_dir
                .as_deref()
                .ok_or(ServiceError::MissingDataDir)?,
        );
        let database = data_dir.join("mailpit.db");
        let smtp = Self::smtp_port(instance);
        let http = Self::http_port(instance);
        let spec = ProcessSpec::new(&instance.binary_path)
            .arg("--smtp")
            .arg(format!("127.0.0.1:{smtp}"))
            .arg("--listen")
            .arg(format!("127.0.0.1:{http}"))
            .arg("--database")
            .arg(database.to_string_lossy().to_string())
            .working_dir(data_dir);
        Ok(spec)
    }

    fn stop_strategy(&self, _instance: &ServiceInstance) -> StopStrategy {
        StopStrategy::signal(ProcessSignal::Terminate, Duration::from_secs(5))
    }

    fn health_check(&self, instance: &ServiceInstance) -> HealthStatus {
        let port = Self::http_port(instance);
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        match TcpStream::connect_timeout(&address, Duration::from_millis(400)) {
            Ok(_) => HealthStatus::Healthy,
            Err(error) => HealthStatus::Unhealthy(error.to_string()),
        }
    }

    fn connection_uri(&self, _instance: &ServiceInstance) -> Option<String> {
        None
    }

    fn web_ui_url(&self, instance: &ServiceInstance) -> Option<String> {
        Some(format!("http://127.0.0.1:{}", Self::http_port(instance)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mailpit_version_output() {
        let raw = "mailpit v1.34.1 compiled with go1.27.4 on darwin/arm64";
        assert_eq!(parse_version(raw).as_deref(), Some("1.34.1"));
    }

    #[test]
    fn parse_version_rejects_non_versions() {
        assert_eq!(parse_version("mailpit development build"), None);
    }
}
