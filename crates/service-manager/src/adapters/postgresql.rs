use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use devora_domain::{PlatformInfo, PortProtocol, ServiceInstance, ServicePort, ServiceType};
use devora_platform::{AppDirectories, ProcessSignal};
use devora_process_manager::{ProcessSpec, StopStrategy};

use crate::detection::{
    dedupe_paths, executable_name, is_executable_file, path_dirs, source_hint_for, subdirectories,
};
use crate::types::{DetectedService, HealthStatus, ServiceAdapter, ServiceVersion};
use crate::ServiceError;

const SUPERUSER: &str = "postgres";

/// Unix-domain socket paths are limited to 103 bytes on macOS
/// (`sun_path`), including the `/.s.PGSQL.<port>` suffix.
#[cfg(unix)]
const MAX_SOCKET_DIR_LEN: usize = 103 - "/.s.PGSQL.65535".len();

/// Use the instance's own `run` directory when it is short enough for the OS
/// socket path limit; otherwise fall back to a short per-instance directory
/// under the OS temp directory.
#[cfg_attr(not(unix), allow(unused_variables))]
fn choose_socket_dir(preferred: PathBuf, instance_id: &str) -> PathBuf {
    #[cfg(unix)]
    {
        if preferred.as_os_str().len() > MAX_SOCKET_DIR_LEN {
            let safe_id: String = instance_id
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c
                    } else {
                        '-'
                    }
                })
                .collect();
            let name = format!("devora-pg-{safe_id}");
            let candidate = std::env::temp_dir().join(&name);
            if candidate.as_os_str().len() <= MAX_SOCKET_DIR_LEN {
                return candidate;
            }
            return PathBuf::from("/tmp").join(name);
        }
    }
    preferred
}

pub struct PostgresqlAdapter;

impl PostgresqlAdapter {
    fn port(instance: &ServiceInstance) -> Option<u16> {
        instance
            .ports
            .iter()
            .find(|port| port.label.eq_ignore_ascii_case("PostgreSQL"))
            .or_else(|| instance.ports.first())
            .map(|port| port.port)
    }

    fn base_dir(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
        instance
            .data_dir
            .as_deref()
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .ok_or(ServiceError::MissingDataDir)
    }

    fn pgdata(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
        Ok(Self::base_dir(instance)?.join("pgdata"))
    }

    fn socket_dir(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
        let preferred = Self::base_dir(instance)?.join("run");
        Ok(choose_socket_dir(preferred, &instance.id))
    }

    fn binary_dir(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
        Path::new(&instance.binary_path)
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| ServiceError::InvalidBinary {
                path: PathBuf::from(&instance.binary_path),
                reason: "binary path has no parent directory".to_string(),
            })
    }

    fn candidate_bin_dirs() -> Vec<PathBuf> {
        let mut dirs = path_dirs();

        #[cfg(target_os = "macos")]
        {
            for base in ["/opt/homebrew/opt", "/usr/local/opt"] {
                for subdir in subdirectories(Path::new(base)) {
                    let is_postgres = subdir
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(|name| name.starts_with("postgresql"))
                        .unwrap_or(false);
                    if is_postgres {
                        dirs.push(subdir.join("bin"));
                    }
                }
            }
            for version_dir in
                subdirectories(Path::new("/Applications/Postgres.app/Contents/Versions"))
            {
                dirs.push(version_dir.join("bin"));
            }
        }

        #[cfg(target_os = "linux")]
        {
            for version_dir in subdirectories(Path::new("/usr/lib/postgresql")) {
                dirs.push(version_dir.join("bin"));
            }
        }

        #[cfg(target_os = "windows")]
        {
            for version_dir in subdirectories(Path::new("C:\\Program Files\\PostgreSQL")) {
                dirs.push(version_dir.join("bin"));
            }
        }

        dedupe_paths(dirs)
    }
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

impl ServiceAdapter for PostgresqlAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Postgresql
    }

    fn display_name(&self) -> &'static str {
        "PostgreSQL"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![
            ServicePort::new("PostgreSQL", "127.0.0.1", 5432, PortProtocol::Tcp)
                .expect("valid default PostgreSQL port"),
        ]
    }

    fn detect_external(&self, _platform: &PlatformInfo) -> Vec<DetectedService> {
        let postgres_name = executable_name("postgres");
        let initdb_name = executable_name("initdb");
        let pg_ctl_name = executable_name("pg_ctl");

        let mut detected = Vec::new();
        for dir in Self::candidate_bin_dirs() {
            let postgres = dir.join(&postgres_name);
            let initdb = dir.join(&initdb_name);
            let pg_ctl = dir.join(&pg_ctl_name);
            if !is_executable_file(&postgres)
                || !is_executable_file(&initdb)
                || !is_executable_file(&pg_ctl)
            {
                continue;
            }
            if let Ok(version) = self.validate_binary(&postgres) {
                let source_hint = source_hint_for(&postgres, "PATH");
                detected.push(DetectedService {
                    service_type: ServiceType::Postgresql,
                    name: format!("PostgreSQL {}", version.version),
                    version: version.version,
                    binary_path: postgres,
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
        let output = std::process::Command::new(binary)
            .arg("--version")
            .output()
            .map_err(|source| ServiceError::Command {
                program: binary.to_path_buf(),
                source,
            })?;
        if !output.status.success() {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
                reason: format!(
                    "`--version` exited with {}: {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        let raw = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = raw.trim().to_string();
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
            let base = dirs
                .data
                .join("services")
                .join("postgresql")
                .join(&instance.id);
            instance.data_dir = Some(base.to_string_lossy().to_string());
        }
        let base = Self::base_dir(instance)?;
        let pgdata = base.join("pgdata");
        let run_dir = Self::socket_dir(instance)?;
        std::fs::create_dir_all(&pgdata)?;
        std::fs::create_dir_all(&run_dir)?;

        let port = Self::port(instance)
            .ok_or_else(|| ServiceError::MissingPort("PostgreSQL".to_string()))?;
        let bin_dir = Self::binary_dir(instance)?;

        if !pgdata.join("PG_VERSION").exists() {
            let initdb = bin_dir.join(executable_name("initdb"));
            let pgdata_arg = pgdata.to_string_lossy().to_string();
            let mut cmd = std::process::Command::new(&initdb);
            cmd.args([
                "-D",
                &pgdata_arg,
                "-U",
                SUPERUSER,
                "--encoding=UTF8",
                "--auth=trust",
            ]);
            if let Some(locale) = fallback_locale() {
                cmd.env("LC_ALL", locale);
            }
            let output = cmd.output().map_err(|source| ServiceError::Command {
                program: initdb.clone(),
                source,
            })?;
            if !output.status.success() {
                return Err(ServiceError::CommandFailed {
                    program: initdb,
                    status: output.status.to_string(),
                    stderr: format!(
                        "{}{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    )
                    .trim()
                    .to_string(),
                });
            }
            tracing::info!(pgdata = %pgdata.display(), "PostgreSQL data directory initialized");
        }

        let escaped_socket = run_dir.to_string_lossy().replace('\'', "''");
        let devora_conf = format!(
            "# Managed by Devora. Regenerated on every start.\n\
             listen_addresses = '127.0.0.1'\n\
             port = {port}\n\
             unix_socket_directories = '{escaped_socket}'\n"
        );
        std::fs::write(pgdata.join("devora.conf"), devora_conf)?;

        let main_conf_path = pgdata.join("postgresql.conf");
        let mut main_conf = std::fs::read_to_string(&main_conf_path)?;
        if !main_conf.contains("include 'devora.conf'")
            && !main_conf.contains("include = 'devora.conf'")
        {
            if !main_conf.ends_with('\n') {
                main_conf.push('\n');
            }
            main_conf.push_str("\n# Added by Devora\ninclude 'devora.conf'\n");
            std::fs::write(&main_conf_path, main_conf)?;
        }

        instance.config_path = Some(pgdata.join("devora.conf").to_string_lossy().to_string());
        Ok(())
    }

    fn build_start_command(&self, instance: &ServiceInstance) -> Result<ProcessSpec, ServiceError> {
        let base = Self::base_dir(instance)?;
        let pgdata = Self::pgdata(instance)?;
        let run_dir = Self::socket_dir(instance)?;
        let port = Self::port(instance)
            .ok_or_else(|| ServiceError::MissingPort("PostgreSQL".to_string()))?;
        let mut spec = ProcessSpec::new(&instance.binary_path)
            .arg("-D")
            .arg(pgdata.to_string_lossy().to_string())
            .arg("-p")
            .arg(port.to_string())
            .arg("-k")
            .arg(run_dir.to_string_lossy().to_string())
            .working_dir(base);
        // When launched as a GUI app on macOS, LC_ALL/LANG may be unset, causing
        // CoreFoundation/ICU locale lookup to spawn a thread before postmaster forks
        // ("FATAL: postmaster became multithreaded during startup").
        if let Some(locale) = fallback_locale() {
            spec = spec.env("LC_ALL", locale);
        }
        Ok(spec)
    }

    fn stop_strategy(&self, instance: &ServiceInstance) -> StopStrategy {
        let pg_ctl = Self::binary_dir(instance)
            .map(|dir| dir.join(executable_name("pg_ctl")))
            .unwrap_or_else(|_| PathBuf::from(executable_name("pg_ctl")));
        let pgdata = Self::pgdata(instance)
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default();
        StopStrategy::CustomCommand {
            program: pg_ctl,
            args: vec![
                "-D".to_string(),
                pgdata,
                "-m".to_string(),
                "fast".to_string(),
                "-t".to_string(),
                "10".to_string(),
                "stop".to_string(),
            ],
            timeout: Duration::from_secs(12),
            fallback_signal: ProcessSignal::Interrupt,
            fallback_timeout: Duration::from_secs(5),
        }
    }

    fn health_check(&self, instance: &ServiceInstance) -> HealthStatus {
        let Some(port) = Self::port(instance) else {
            return HealthStatus::Unknown;
        };
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        match TcpStream::connect_timeout(&address, Duration::from_millis(400)) {
            Ok(_) => HealthStatus::Healthy,
            Err(error) => HealthStatus::Unhealthy(error.to_string()),
        }
    }

    fn connection_uri(&self, instance: &ServiceInstance) -> Option<String> {
        let port = Self::port(instance)?;
        Some(format!(
            "postgresql://{SUPERUSER}@127.0.0.1:{port}/postgres"
        ))
    }
}

/// Return a valid `LC_ALL` fallback when the parent GUI environment omits it.
///
/// On macOS, PostgreSQL started from a Finder/Dock app without `LC_ALL` triggers
/// a multithreaded CoreFoundation lookup during startup and aborts with
/// `FATAL: postmaster became multithreaded during startup`.
fn fallback_locale() -> Option<String> {
    if std::env::var("LC_ALL")
        .ok()
        .is_some_and(|value| !value.trim().is_empty())
    {
        return None;
    }
    if let Ok(lang) = std::env::var("LANG") {
        let trimmed = lang.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    Some("en_US.UTF-8".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_postgres_version_output() {
        let raw = "postgres (PostgreSQL) 17.12 (Homebrew)";
        assert_eq!(parse_version(raw).as_deref(), Some("17.12"));
        let raw = "postgres (PostgreSQL) 16.4";
        assert_eq!(parse_version(raw).as_deref(), Some("16.4"));
    }

    #[cfg(unix)]
    #[test]
    fn long_socket_dirs_fall_back_to_a_short_temp_path() {
        let long = PathBuf::from(
            "/Users/example/Library/Application Support/devora/data/services/postgresql/pg-ext-12345678/run",
        );
        let chosen = choose_socket_dir(long.clone(), "pg-ext-12345678");
        assert!(
            chosen.as_os_str().len() <= MAX_SOCKET_DIR_LEN,
            "chosen socket dir is too long: {}",
            chosen.display()
        );
        assert!(
            chosen.ends_with("devora-pg-pg-ext-12345678"),
            "unexpected fallback dir: {}",
            chosen.display()
        );

        let short = PathBuf::from("/tmp/devora/run");
        assert_eq!(choose_socket_dir(short.clone(), "pg-ext-12345678"), short);
    }
}
