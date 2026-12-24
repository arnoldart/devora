use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use devora_domain::{PlatformInfo, PortProtocol, ServiceInstance, ServicePort, ServiceType};
use devora_platform::{AppDirectories, ProcessSignal};
use devora_process_manager::{ProcessSpec, StopStrategy};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::detection::subdirectories;
use crate::detection::{
    dedupe_paths, executable_name, find_in_path, is_executable_file, parse_version, source_hint_for,
};
use crate::types::{DetectedService, HealthStatus, ReloadCommand, ServiceAdapter, ServiceVersion};
use crate::ServiceError;

pub struct NginxAdapter;

impl NginxAdapter {
    fn port(instance: &ServiceInstance) -> u16 {
        instance
            .ports
            .iter()
            .find(|port| port.label.eq_ignore_ascii_case("HTTP"))
            .or_else(|| instance.ports.first())
            .map(|port| port.port)
            .unwrap_or(8080)
    }

    fn base_dir(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
        instance
            .data_dir
            .as_deref()
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .ok_or(ServiceError::MissingDataDir)
    }

    fn conf_path(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
        Ok(Self::base_dir(instance)?.join("nginx.conf"))
    }

    fn candidate_binaries() -> Vec<PathBuf> {
        let exe = executable_name("nginx");
        let mut candidates = find_in_path(&exe);

        #[cfg(target_os = "macos")]
        {
            candidates.push(PathBuf::from("/opt/homebrew/bin").join(&exe));
            candidates.push(PathBuf::from("/usr/local/bin").join(&exe));
            for base in ["/opt/homebrew/opt", "/usr/local/opt"] {
                for subdir in subdirectories(Path::new(base)) {
                    let is_nginx = subdir
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(|name| name == "nginx" || name.starts_with("nginx@"))
                        .unwrap_or(false);
                    if is_nginx {
                        candidates.push(subdir.join("bin").join(&exe));
                    }
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            candidates.push(PathBuf::from("/usr/sbin").join(&exe));
            candidates.push(PathBuf::from("/usr/local/sbin").join(&exe));
            candidates.push(PathBuf::from("/usr/local/nginx/sbin").join(&exe));
        }
        #[cfg(target_os = "windows")]
        {
            candidates.push(PathBuf::from("C:\\nginx").join(&exe));
            for subdir in subdirectories(Path::new("C:\\")) {
                let is_nginx = subdir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.starts_with("nginx"))
                    .unwrap_or(false);
                if is_nginx {
                    candidates.push(subdir.join(&exe));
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
}

fn quote_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl ServiceAdapter for NginxAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Nginx
    }

    fn display_name(&self) -> &'static str {
        "Nginx"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![
            ServicePort::new("HTTP", "127.0.0.1", 8080, PortProtocol::Tcp)
                .expect("valid default HTTP port"),
        ]
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedService> {
        let mut detected = Vec::new();
        for path in Self::candidate_binaries() {
            if let Ok(version) = self.validate_binary(&path) {
                let source_hint = source_hint_for(&path, "PATH");
                detected.push(DetectedService {
                    service_type: ServiceType::Nginx,
                    name: format!("Nginx {}", version.version),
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
        // `nginx -v` writes the version to stderr.
        let output = std::process::Command::new(binary)
            .arg("-v")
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
        if !output.status.success() {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
                reason: format!("`-v` exited with {}: {raw}", output.status),
            });
        }
        if !raw.to_ascii_lowercase().contains("nginx") {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
                reason: format!("output does not look like nginx: {raw:?}"),
            });
        }
        let version = parse_version(&raw).ok_or_else(|| ServiceError::InvalidBinary {
            path: binary.to_path_buf(),
            reason: format!("could not parse version output: {raw:?}"),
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
            let base = dirs.data.join("services").join("nginx").join(&instance.id);
            instance.data_dir = Some(base.to_string_lossy().to_string());
        }
        let base = Self::base_dir(instance)?;
        for sub in ["logs", "temp", "www"] {
            std::fs::create_dir_all(base.join(sub))?;
        }
        let port = Self::port(instance);

        let index = base.join("www").join("index.html");
        if !index.exists() {
            std::fs::write(
                &index,
                "<!doctype html>\n<html><head><title>Devora Nginx</title></head>\
                 <body><h1>Devora Nginx is running</h1></body></html>\n",
            )?;
        }

        let base_q = quote_path(&base);
        let conf = format!(
            "# Managed by Devora. Regenerated on every start.\n\
             daemon off;\n\
             worker_processes 1;\n\
             pid \"{base_q}/nginx.pid\";\n\
             error_log \"{base_q}/logs/error.log\" info;\n\
             events {{\n    worker_connections 256;\n}}\n\
             http {{\n\
                 access_log \"{base_q}/logs/access.log\";\n\
                 client_body_temp_path \"{base_q}/temp/client_body\";\n\
                 proxy_temp_path \"{base_q}/temp/proxy\";\n\
                 fastcgi_temp_path \"{base_q}/temp/fastcgi\";\n\
                 uwsgi_temp_path \"{base_q}/temp/uwsgi\";\n\
                 scgi_temp_path \"{base_q}/temp/scgi\";\n\
                 default_type application/octet-stream;\n\
                 server {{\n\
                     listen 127.0.0.1:{port};\n\
                     server_name localhost;\n\
                     root \"{base_q}/www\";\n\
                     index index.html;\n\
                     location / {{\n\
                         try_files $uri $uri/ =404;\n\
                     }}\n\
                 }}\n\
             }}\n"
        );
        let conf_path = base.join("nginx.conf");
        std::fs::write(&conf_path, conf)?;
        instance.config_path = Some(conf_path.to_string_lossy().to_string());
        Ok(())
    }

    fn build_start_command(&self, instance: &ServiceInstance) -> Result<ProcessSpec, ServiceError> {
        let base = Self::base_dir(instance)?;
        let conf = Self::conf_path(instance)?;
        let spec = ProcessSpec::new(&instance.binary_path)
            .arg("-p")
            .arg(base.to_string_lossy().to_string())
            .arg("-c")
            .arg(conf.to_string_lossy().to_string())
            .working_dir(base);
        Ok(spec)
    }

    fn stop_strategy(&self, instance: &ServiceInstance) -> StopStrategy {
        let base = Self::base_dir(instance)
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default();
        let conf = Self::conf_path(instance)
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default();
        StopStrategy::CustomCommand {
            program: PathBuf::from(&instance.binary_path),
            args: vec![
                "-p".to_string(),
                base,
                "-c".to_string(),
                conf,
                "-s".to_string(),
                "quit".to_string(),
            ],
            timeout: Duration::from_secs(10),
            fallback_signal: ProcessSignal::Terminate,
            fallback_timeout: Duration::from_secs(5),
        }
    }

    fn reload_command(&self, instance: &ServiceInstance) -> Option<ReloadCommand> {
        let base = Self::base_dir(instance).ok()?;
        let conf = Self::conf_path(instance).ok()?;
        Some(ReloadCommand {
            program: PathBuf::from(&instance.binary_path),
            args: vec![
                "-p".to_string(),
                base.to_string_lossy().to_string(),
                "-c".to_string(),
                conf.to_string_lossy().to_string(),
                "-s".to_string(),
                "reload".to_string(),
            ],
        })
    }

    fn health_check(&self, instance: &ServiceInstance) -> HealthStatus {
        let port = Self::port(instance);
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
        Some(format!("http://127.0.0.1:{}", Self::port(instance)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_port_is_non_privileged_8080() {
        let ports = NginxAdapter.default_ports();
        assert_eq!(ports[0].label, "HTTP");
        assert_eq!(ports[0].port, 8080);
        assert_eq!(ports[0].host, "127.0.0.1");
    }

    #[test]
    fn conf_path_lives_in_instance_data_dir() {
        let instance = ServiceInstance {
            id: "nginx-ext-1".to_string(),
            service_type: ServiceType::Nginx,
            name: "Nginx".to_string(),
            source: devora_domain::InstallSource::External,
            version: "1.31.11".to_string(),
            binary_path: "/opt/homebrew/bin/nginx".to_string(),
            config_path: None,
            data_dir: Some("/tmp/nginx-data".to_string()),
            ports: NginxAdapter.default_ports(),
            status: devora_domain::ServiceStatus::Stopped,
            log_dir: "/tmp/nginx-logs".to_string(),
            is_active: true,
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            NginxAdapter::conf_path(&instance).unwrap(),
            PathBuf::from("/tmp/nginx-data/nginx.conf")
        );
    }
}
