use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use devora_domain::{PlatformInfo, PortProtocol, ServiceInstance, ServicePort, ServiceType};
use devora_platform::{AppDirectories, ProcessSignal};
use devora_process_manager::{ProcessSpec, StopStrategy};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::detection::subdirectories;
use crate::detection::{
    dedupe_paths, executable_name, is_executable_file, parse_version, path_dirs, source_hint_for,
};
use crate::types::{DetectedService, HealthStatus, ServiceAdapter, ServiceVersion};
use crate::ServiceError;

/// Unix-domain socket paths are limited to 103 bytes on macOS, including the
/// `/.s.PGSQL`-style suffix. MySQL sockets use `mysql.sock` / `mysqld.sock`.
#[cfg(unix)]
const MAX_SOCKET_DIR_LEN: usize = 103 - "/mysql.sock".len();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Variant {
    Mysql,
    Mariadb,
}

impl Variant {
    fn service_type(self) -> ServiceType {
        match self {
            Self::Mysql => ServiceType::Mysql,
            Self::Mariadb => ServiceType::Mariadb,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
        }
    }

    fn server_binaries(self) -> &'static [&'static str] {
        match self {
            Self::Mysql => &["mysqld"],
            Self::Mariadb => &["mariadbd", "mysqld"],
        }
    }

    fn admin_binaries(self) -> &'static [&'static str] {
        match self {
            Self::Mysql => &["mysqladmin"],
            Self::Mariadb => &["mariadb-admin", "mysqladmin"],
        }
    }

    #[cfg(target_os = "macos")]
    fn opt_dir_matches(self, name: &str) -> bool {
        match self {
            Self::Mysql => name == "mysql" || name.starts_with("mysql@"),
            Self::Mariadb => name == "mariadb" || name.starts_with("mariadb@"),
        }
    }
}

pub struct MysqlAdapter;
pub struct MariadbAdapter;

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
            let name = format!("devora-my-{safe_id}");
            let candidate = std::env::temp_dir().join(&name);
            if candidate.as_os_str().len() <= MAX_SOCKET_DIR_LEN {
                return candidate;
            }
            return PathBuf::from("/tmp").join(name);
        }
    }
    preferred
}

fn bin_in_dir(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|name| dir.join(executable_name(name)))
        .find(|path| is_executable_file(path))
}

#[cfg_attr(target_os = "linux", allow(unused_variables))]
fn candidate_bin_dirs(variant: Variant) -> Vec<PathBuf> {
    let mut dirs = path_dirs();

    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/local/mysql/bin"));
        dirs.push(PathBuf::from("/usr/local/mariadb/bin"));
        for base in ["/opt/homebrew/opt", "/usr/local/opt"] {
            for subdir in subdirectories(Path::new(base)) {
                let matches = subdir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| variant.opt_dir_matches(name))
                    .unwrap_or(false);
                if matches {
                    dirs.push(subdir.join("bin"));
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/sbin"));
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/local/mysql/bin"));
        dirs.push(PathBuf::from("/usr/local/mariadb/bin"));
    }
    #[cfg(target_os = "windows")]
    {
        match variant {
            Variant::Mysql => {
                dirs.push(PathBuf::from("C:\\xampp\\mysql\\bin"));
                for version_dir in subdirectories(Path::new("C:\\Program Files\\MySQL")) {
                    dirs.push(version_dir.join("bin"));
                }
            }
            Variant::Mariadb => {
                dirs.push(PathBuf::from("C:\\Program Files\\MariaDB"));
                for version_dir in subdirectories(Path::new("C:\\Program Files\\MariaDB")) {
                    dirs.push(version_dir.join("bin"));
                }
            }
        }
    }

    dedupe_paths(dirs)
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

fn base_dir(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
    instance
        .data_dir
        .as_deref()
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .ok_or(ServiceError::MissingDataDir)
}

fn conf_path(instance: &ServiceInstance) -> Result<PathBuf, ServiceError> {
    Ok(base_dir(instance)?.join("my.cnf"))
}

fn port(instance: &ServiceInstance, variant: Variant) -> Option<u16> {
    instance
        .ports
        .iter()
        .find(|port| port.label.eq_ignore_ascii_case(variant.label()))
        .or_else(|| instance.ports.first())
        .map(|port| port.port)
}

fn command_failed(program: PathBuf, output: std::process::Output, log_path: &Path) -> ServiceError {
    let mut detail = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .trim()
    .to_string();
    if detail.is_empty() {
        if let Ok(text) = std::fs::read_to_string(log_path) {
            let lines: Vec<&str> = text.lines().collect();
            let start = lines.len().saturating_sub(10);
            detail = lines[start..].join("\n");
        }
    }
    if detail.is_empty() {
        detail = "(no output)".to_string();
    }
    ServiceError::CommandFailed {
        program,
        status: output.status.to_string(),
        stderr: detail,
    }
}

fn validate_binary(variant: Variant, binary: &Path) -> Result<ServiceVersion, ServiceError> {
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
    let raw = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let raw = raw.trim().to_string();
    if !output.status.success() {
        return Err(ServiceError::InvalidBinary {
            path: binary.to_path_buf(),
            reason: format!("`--version` exited with {}: {raw}", output.status),
        });
    }
    let is_mariadb = raw.contains("MariaDB");
    match (variant, is_mariadb) {
        (Variant::Mysql, true) => {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
                reason: format!("this is a MariaDB server, not MySQL: {raw}"),
            });
        }
        (Variant::Mariadb, false) => {
            return Err(ServiceError::InvalidBinary {
                path: binary.to_path_buf(),
                reason: format!("this is not a MariaDB server: {raw}"),
            });
        }
        _ => {}
    }
    let version = parse_version(&raw).ok_or_else(|| ServiceError::InvalidBinary {
        path: binary.to_path_buf(),
        reason: format!("could not parse version output: {raw:?}"),
    })?;
    Ok(ServiceVersion { version, raw })
}

fn detect_external(variant: Variant, _platform: &PlatformInfo) -> Vec<DetectedService> {
    let mut detected = Vec::new();
    for dir in candidate_bin_dirs(variant) {
        let Some(server) = bin_in_dir(&dir, variant.server_binaries()) else {
            continue;
        };
        if bin_in_dir(&dir, variant.admin_binaries()).is_none() {
            continue;
        }
        if let Ok(version) = validate_binary(variant, &server) {
            let source_hint = source_hint_for(&server, "PATH");
            detected.push(DetectedService {
                service_type: variant.service_type(),
                name: format!("{} {}", variant.label(), version.version),
                version: version.version,
                binary_path: server,
                source_hint,
            });
        }
    }
    detected
}

fn prepare_instance(
    variant: Variant,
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
            .join(variant.service_type().as_str())
            .join(&instance.id);
        instance.data_dir = Some(base.to_string_lossy().to_string());
    }
    let base = base_dir(instance)?;
    let datadir = base.join("data");
    let run_dir = choose_socket_dir(base.join("run"), &instance.id);
    let logs = base.join("logs");
    let tmp = base.join("tmp");
    for dir in [&base, &datadir, &run_dir, &logs, &tmp] {
        std::fs::create_dir_all(dir)?;
    }
    let port = port(instance, variant)
        .ok_or_else(|| ServiceError::MissingPort(variant.label().to_string()))?;
    let conf = base.join("my.cnf");
    let datadir_q = datadir.to_string_lossy();
    let run_q = run_dir.to_string_lossy();
    let logs_q = logs.to_string_lossy();
    let tmp_q = tmp.to_string_lossy();
    let mut conf_text = format!(
        "# Managed by Devora. Regenerated on every start.\n\
         [mysqld]\n\
         datadir={datadir_q}\n\
         socket={run_q}/mysql.sock\n\
         pid-file={base}/mysqld.pid\n\
         port={port}\n\
         bind-address=127.0.0.1\n\
         log-error={logs_q}/error.log\n\
         tmpdir={tmp_q}\n\
         character-set-server=utf8mb4\n\
         skip-name-resolve\n",
        base = base.to_string_lossy()
    );
    if variant == Variant::Mysql {
        conf_text.push_str("mysqlx=0\n");
    }
    conf_text.push_str(&format!(
        "[client]\nsocket={run_q}/mysql.sock\nport={port}\n"
    ));
    std::fs::write(&conf, conf_text)?;

    if !datadir.join("mysql").is_dir() {
        // Clear an incomplete previous initialization attempt.
        if let Ok(entries) = std::fs::read_dir(&datadir) {
            if entries.flatten().next().is_some() {
                tracing::warn!(
                    datadir = %datadir.display(),
                    "Incomplete database initialization found; re-initializing data directory"
                );
                std::fs::remove_dir_all(&datadir)?;
                std::fs::create_dir_all(&datadir)?;
            }
        }
        let bin_dir = binary_dir(instance)?;
        let log_path = logs.join("error.log");
        let defaults_arg = format!("--defaults-file={}", conf.to_string_lossy());
        let datadir_arg = format!("--datadir={}", datadir.to_string_lossy());
        match variant {
            Variant::Mysql => {
                let program = PathBuf::from(&instance.binary_path);
                let output = std::process::Command::new(&program)
                    .arg(&defaults_arg)
                    .arg("--initialize-insecure")
                    .arg(&datadir_arg)
                    .output()
                    .map_err(|source| ServiceError::Command {
                        program: program.clone(),
                        source,
                    })?;
                if !output.status.success() {
                    return Err(command_failed(program, output, &log_path));
                }
            }
            Variant::Mariadb => {
                let init = bin_in_dir(&bin_dir, &["mariadb-install-db", "mysql_install_db"])
                    .ok_or_else(|| ServiceError::InvalidBinary {
                        path: bin_dir.clone(),
                        reason: "mariadb-install-db was not found next to the server binary"
                            .to_string(),
                    })?;
                let output = std::process::Command::new(&init)
                    .arg(&defaults_arg)
                    .arg(&datadir_arg)
                    .arg("--auth-root-authentication-method=normal")
                    .arg("--skip-test-db")
                    .output()
                    .map_err(|source| ServiceError::Command {
                        program: init.clone(),
                        source,
                    })?;
                if !output.status.success() {
                    return Err(command_failed(init, output, &log_path));
                }
            }
        }
        tracing::info!(
            service = variant.label(),
            datadir = %datadir.display(),
            "Database data directory initialized"
        );
    }

    instance.config_path = Some(conf.to_string_lossy().to_string());
    Ok(())
}

fn build_start_command(
    variant: Variant,
    instance: &ServiceInstance,
) -> Result<ProcessSpec, ServiceError> {
    let base = base_dir(instance)?;
    let conf = conf_path(instance)?;
    let _ = variant;
    let spec = ProcessSpec::new(&instance.binary_path)
        .arg(format!("--defaults-file={}", conf.to_string_lossy()))
        .working_dir(base);
    Ok(spec)
}

fn stop_strategy(variant: Variant, instance: &ServiceInstance) -> StopStrategy {
    let admin = binary_dir(instance)
        .ok()
        .and_then(|dir| bin_in_dir(&dir, variant.admin_binaries()))
        .unwrap_or_else(|| PathBuf::from(executable_name(variant.admin_binaries()[0])));
    let conf = conf_path(instance)
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    StopStrategy::CustomCommand {
        program: admin,
        args: vec![
            format!("--defaults-file={conf}"),
            "-u".to_string(),
            "root".to_string(),
            "shutdown".to_string(),
        ],
        timeout: Duration::from_secs(15),
        fallback_signal: ProcessSignal::Terminate,
        fallback_timeout: Duration::from_secs(5),
    }
}

fn health_check(variant: Variant, instance: &ServiceInstance) -> HealthStatus {
    let Some(port) = port(instance, variant) else {
        return HealthStatus::Unknown;
    };
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    match TcpStream::connect_timeout(&address, Duration::from_millis(400)) {
        Ok(_) => HealthStatus::Healthy,
        Err(error) => HealthStatus::Unhealthy(error.to_string()),
    }
}

fn connection_uri(variant: Variant, instance: &ServiceInstance) -> Option<String> {
    let port = port(instance, variant)?;
    Some(format!("mysql://root@127.0.0.1:{port}/"))
}

impl ServiceAdapter for MysqlAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Mysql
    }

    fn display_name(&self) -> &'static str {
        "MySQL"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![
            ServicePort::new("MySQL", "127.0.0.1", 3306, PortProtocol::Tcp)
                .expect("valid default MySQL port"),
        ]
    }

    fn detect_external(&self, platform: &PlatformInfo) -> Vec<DetectedService> {
        detect_external(Variant::Mysql, platform)
    }

    fn validate_binary(&self, binary: &Path) -> Result<ServiceVersion, ServiceError> {
        validate_binary(Variant::Mysql, binary)
    }

    fn prepare_instance(
        &self,
        instance: &mut ServiceInstance,
        dirs: &AppDirectories,
    ) -> Result<(), ServiceError> {
        prepare_instance(Variant::Mysql, instance, dirs)
    }

    fn build_start_command(&self, instance: &ServiceInstance) -> Result<ProcessSpec, ServiceError> {
        build_start_command(Variant::Mysql, instance)
    }

    fn stop_strategy(&self, instance: &ServiceInstance) -> StopStrategy {
        stop_strategy(Variant::Mysql, instance)
    }

    fn health_check(&self, instance: &ServiceInstance) -> HealthStatus {
        health_check(Variant::Mysql, instance)
    }

    fn connection_uri(&self, instance: &ServiceInstance) -> Option<String> {
        connection_uri(Variant::Mysql, instance)
    }
}

impl ServiceAdapter for MariadbAdapter {
    fn service_type(&self) -> ServiceType {
        ServiceType::Mariadb
    }

    fn display_name(&self) -> &'static str {
        "MariaDB"
    }

    fn default_ports(&self) -> Vec<ServicePort> {
        vec![
            ServicePort::new("MariaDB", "127.0.0.1", 3306, PortProtocol::Tcp)
                .expect("valid default MariaDB port"),
        ]
    }

    fn detect_external(&self, platform: &PlatformInfo) -> Vec<DetectedService> {
        detect_external(Variant::Mariadb, platform)
    }

    fn validate_binary(&self, binary: &Path) -> Result<ServiceVersion, ServiceError> {
        validate_binary(Variant::Mariadb, binary)
    }

    fn prepare_instance(
        &self,
        instance: &mut ServiceInstance,
        dirs: &AppDirectories,
    ) -> Result<(), ServiceError> {
        prepare_instance(Variant::Mariadb, instance, dirs)
    }

    fn build_start_command(&self, instance: &ServiceInstance) -> Result<ProcessSpec, ServiceError> {
        build_start_command(Variant::Mariadb, instance)
    }

    fn stop_strategy(&self, instance: &ServiceInstance) -> StopStrategy {
        stop_strategy(Variant::Mariadb, instance)
    }

    fn health_check(&self, instance: &ServiceInstance) -> HealthStatus {
        health_check(Variant::Mariadb, instance)
    }

    fn connection_uri(&self, instance: &ServiceInstance) -> Option<String> {
        connection_uri(Variant::Mariadb, instance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn long_socket_dirs_fall_back_to_a_short_temp_path() {
        let long = PathBuf::from(
            "/Users/example/Library/Application Support/devora/data/services/mariadb/mariadb-ext-12345678/run",
        );
        let chosen = choose_socket_dir(long, "mariadb-ext-12345678");
        assert!(chosen.as_os_str().len() <= MAX_SOCKET_DIR_LEN);
        assert!(chosen.ends_with("devora-my-mariadb-ext-12345678"));
        let short = PathBuf::from("/tmp/devora/run");
        assert_eq!(choose_socket_dir(short.clone(), "mariadb-ext-1"), short);
    }

    #[test]
    fn default_ports_are_3306_on_loopback() {
        let mysql = MysqlAdapter.default_ports();
        assert_eq!(mysql[0].label, "MySQL");
        assert_eq!(mysql[0].port, 3306);
        let mariadb = MariadbAdapter.default_ports();
        assert_eq!(mariadb[0].label, "MariaDB");
        assert_eq!(mariadb[0].port, 3306);
    }
}
