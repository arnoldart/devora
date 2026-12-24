use serde::{Deserialize, Serialize};

use crate::DomainError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallSource {
    Managed,
    External,
}

impl InstallSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Managed => "managed",
            Self::External => "external",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "managed" => Some(Self::Managed),
            "external" => Some(Self::External),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceType {
    Mailpit,
    Postgresql,
    Nginx,
    Mysql,
    Mariadb,
    Redis,
    Apache,
    Memcached,
}

impl ServiceType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Mailpit => "mailpit",
            Self::Postgresql => "postgresql",
            Self::Nginx => "nginx",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Redis => "redis",
            Self::Apache => "apache",
            Self::Memcached => "memcached",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "mailpit" => Some(Self::Mailpit),
            "postgresql" => Some(Self::Postgresql),
            "nginx" => Some(Self::Nginx),
            "mysql" => Some(Self::Mysql),
            "mariadb" => Some(Self::Mariadb),
            "redis" => Some(Self::Redis),
            "apache" => Some(Self::Apache),
            "memcached" => Some(Self::Memcached),
            _ => None,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Mailpit => "Mailpit",
            Self::Postgresql => "PostgreSQL",
            Self::Nginx => "Nginx",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Redis => "Redis",
            Self::Apache => "Apache",
            Self::Memcached => "Memcached",
        }
    }

    pub fn category_label(&self) -> &'static str {
        match self {
            Self::Postgresql | Self::Mysql | Self::Mariadb => "Database",
            Self::Nginx | Self::Apache => "Web Server",
            Self::Redis | Self::Memcached => "Cache",
            Self::Mailpit => "Email Testing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
    Unknown,
}

impl ServiceStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "stopped" => Some(Self::Stopped),
            "starting" => Some(Self::Starting),
            "running" => Some(Self::Running),
            "stopping" => Some(Self::Stopping),
            "failed" => Some(Self::Failed),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }

    /// A status is considered active while a lifecycle operation is in progress
    /// or the service is running.
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Stopping)
    }

    /// Lifecycle state machine for managed services.
    ///
    /// ```text
    /// Stopped  -> Starting
    /// Starting -> Running | Failed | Stopped
    /// Running  -> Stopping | Failed
    /// Stopping -> Stopped | Failed
    /// Failed   -> Starting | Stopped
    /// Unknown  -> Stopped | Failed | Starting
    /// ```
    pub fn can_transition_to(&self, next: ServiceStatus) -> bool {
        use ServiceStatus::*;
        matches!(
            (self, next),
            (Stopped, Starting)
                | (Starting, Running | Failed | Stopped)
                | (Running, Stopping | Failed)
                | (Stopping, Stopped | Failed)
                | (Failed, Starting | Stopped)
                | (Unknown, Stopped | Failed | Starting)
        )
    }

    pub fn transition_to(&self, next: ServiceStatus) -> Result<ServiceStatus, DomainError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(DomainError::InvalidStateTransition {
                from: *self,
                to: next,
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortProtocol {
    Tcp,
    Udp,
}

impl PortProtocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "tcp" => Some(Self::Tcp),
            "udp" => Some(Self::Udp),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePort {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub protocol: PortProtocol,
}

impl ServicePort {
    pub fn new(
        label: impl Into<String>,
        host: impl Into<String>,
        port: u16,
        protocol: PortProtocol,
    ) -> Result<Self, DomainError> {
        if port == 0 {
            return Err(DomainError::InvalidPort(port));
        }
        Ok(Self {
            label: label.into(),
            host: host.into(),
            port,
            protocol,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceInstance {
    pub id: String,
    pub service_type: ServiceType,
    pub name: String,
    pub source: InstallSource,
    pub version: String,
    pub binary_path: String,
    pub config_path: Option<String>,
    pub data_dir: Option<String>,
    pub ports: Vec<ServicePort>,
    pub status: ServiceStatus,
    pub log_dir: String,
    #[serde(default)]
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_lifecycle_transitions() {
        use ServiceStatus::*;

        assert!(Stopped.can_transition_to(Starting));
        assert!(Starting.can_transition_to(Running));
        assert!(Starting.can_transition_to(Failed));
        assert!(Starting.can_transition_to(Stopped));
        assert!(Running.can_transition_to(Stopping));
        assert!(Running.can_transition_to(Failed));
        assert!(Stopping.can_transition_to(Stopped));
        assert!(Stopping.can_transition_to(Failed));
        assert!(Failed.can_transition_to(Starting));
        assert!(Failed.can_transition_to(Stopped));
        assert!(Unknown.can_transition_to(Stopped));
        assert!(Unknown.can_transition_to(Failed));
        assert!(Unknown.can_transition_to(Starting));
    }

    #[test]
    fn invalid_lifecycle_transitions() {
        use ServiceStatus::*;

        for (from, to) in [
            (Stopped, Running),
            (Stopped, Stopping),
            (Stopped, Failed),
            (Starting, Stopping),
            (Running, Starting),
            (Running, Stopped),
            (Stopping, Running),
            (Stopping, Starting),
            (Failed, Running),
            (Unknown, Running),
            (Running, Running),
            (Stopped, Stopped),
        ] {
            assert!(
                !from.can_transition_to(to),
                "{from:?} -> {to:?} should be rejected"
            );
        }
    }

    #[test]
    fn transition_to_returns_error_for_invalid_transition() {
        let err = ServiceStatus::Stopped
            .transition_to(ServiceStatus::Running)
            .unwrap_err();
        assert_eq!(
            err,
            DomainError::InvalidStateTransition {
                from: ServiceStatus::Stopped,
                to: ServiceStatus::Running,
            }
        );
        assert_eq!(
            ServiceStatus::Stopped
                .transition_to(ServiceStatus::Starting)
                .unwrap(),
            ServiceStatus::Starting
        );
    }

    #[test]
    fn active_statuses() {
        assert!(ServiceStatus::Starting.is_active());
        assert!(ServiceStatus::Running.is_active());
        assert!(ServiceStatus::Stopping.is_active());
        assert!(!ServiceStatus::Stopped.is_active());
        assert!(!ServiceStatus::Failed.is_active());
        assert!(!ServiceStatus::Unknown.is_active());
    }

    #[test]
    fn status_and_type_parsing_roundtrip() {
        for status in [
            ServiceStatus::Stopped,
            ServiceStatus::Starting,
            ServiceStatus::Running,
            ServiceStatus::Stopping,
            ServiceStatus::Failed,
            ServiceStatus::Unknown,
        ] {
            assert_eq!(ServiceStatus::parse(status.as_str()), Some(status));
        }
        for service_type in [
            ServiceType::Mailpit,
            ServiceType::Postgresql,
            ServiceType::Nginx,
            ServiceType::Mysql,
            ServiceType::Mariadb,
            ServiceType::Redis,
            ServiceType::Apache,
            ServiceType::Memcached,
        ] {
            assert_eq!(
                ServiceType::parse(service_type.as_str()),
                Some(service_type)
            );
        }
        for source in [InstallSource::Managed, InstallSource::External] {
            assert_eq!(InstallSource::parse(source.as_str()), Some(source));
        }
        for protocol in [PortProtocol::Tcp, PortProtocol::Udp] {
            assert_eq!(PortProtocol::parse(protocol.as_str()), Some(protocol));
        }
        assert_eq!(ServiceStatus::parse("bogus"), None);
    }

    #[test]
    fn service_port_rejects_zero_port() {
        assert_eq!(
            ServicePort::new("SMTP", "127.0.0.1", 0, PortProtocol::Tcp),
            Err(DomainError::InvalidPort(0))
        );
        let port = ServicePort::new("SMTP", "127.0.0.1", 1025, PortProtocol::Tcp).unwrap();
        assert_eq!(port.port, 1025);
        assert_eq!(port.label, "SMTP");
    }
}
