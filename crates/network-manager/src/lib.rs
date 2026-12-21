//! Port Inspector: checks whether TCP/UDP ports are available and identifies
//! which local process owns a port when the OS allows it without elevation.

use std::net::{Ipv6Addr, TcpListener, UdpSocket};

use devora_domain::{PortProtocol, ServicePort};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortOwner {
    None,
    Process { pid: u32, name: String },
    Restricted,
    Unknown,
}

impl PortOwner {
    pub fn describe(&self) -> String {
        match self {
            Self::None => "free".to_string(),
            Self::Process { pid, name } => format!("{name} (PID {pid})"),
            Self::Restricted => "another process (owner restricted by OS permissions)".to_string(),
            Self::Unknown => "another process (owner unknown)".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortStatus {
    pub host: String,
    pub port: u16,
    pub protocol: PortProtocol,
    pub available: bool,
    pub owner: PortOwner,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortConflict {
    pub service_port: ServicePort,
    pub owner: PortOwner,
}

impl PortConflict {
    pub fn message(&self) -> String {
        format!(
            "Port {} ({} on {}) is already in use by {} — change the instance port or stop that process",
            self.service_port.port,
            self.service_port.label,
            self.service_port.host,
            self.owner.describe()
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct PortInspector;

impl PortInspector {
    pub fn new() -> Self {
        Self
    }

    /// Check a single port by attempting to bind it. When the bind fails the
    /// process owner is looked up through OS tools.
    pub fn check_port(&self, host: &str, port: u16, protocol: PortProtocol) -> PortStatus {
        let available = match protocol {
            PortProtocol::Tcp => tcp_port_available(host, port),
            PortProtocol::Udp => udp_port_available(host, port),
        };

        let owner = if available {
            PortOwner::None
        } else {
            self.find_owner(port, protocol)
        };

        PortStatus {
            host: host.to_string(),
            port,
            protocol,
            available,
            owner,
        }
    }

    /// Check a custom TCP port on the loopback interface.
    pub fn check_custom(&self, port: u16) -> PortStatus {
        self.check_port("127.0.0.1", port, PortProtocol::Tcp)
    }

    /// Return every configured port that is currently unavailable.
    pub fn check_ports(&self, ports: &[ServicePort]) -> Vec<PortConflict> {
        ports
            .iter()
            .filter_map(|service_port| {
                let status =
                    self.check_port(&service_port.host, service_port.port, service_port.protocol);
                if status.available {
                    None
                } else {
                    Some(PortConflict {
                        service_port: service_port.clone(),
                        owner: status.owner,
                    })
                }
            })
            .collect()
    }

    pub fn find_owner(&self, port: u16, protocol: PortProtocol) -> PortOwner {
        match protocol {
            PortProtocol::Tcp => find_tcp_owner(port),
            PortProtocol::Udp => PortOwner::Unknown,
        }
    }
}

fn tcp_port_available(host: &str, port: u16) -> bool {
    match TcpListener::bind((host, port)) {
        Ok(listener) => {
            drop(listener);
            // Also verify IPv6 loopback when binding the IPv4 loopback, since a
            // dual-stack listener can occupy one family while the other binds.
            if host == "127.0.0.1" {
                match TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
                    Ok(listener) => {
                        drop(listener);
                        true
                    }
                    Err(_) => false,
                }
            } else {
                true
            }
        }
        Err(_) => false,
    }
}

fn udp_port_available(host: &str, port: u16) -> bool {
    let address = if host == "localhost" {
        "127.0.0.1".to_string()
    } else {
        host.to_string()
    };
    match UdpSocket::bind((address.as_str(), port)) {
        Ok(socket) => {
            drop(socket);
            true
        }
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// macOS
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn find_tcp_owner(port: u16) -> PortOwner {
    let output = std::process::Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-F", "pc"])
        .output();

    let output = match output {
        Ok(output) => output,
        Err(_) => return PortOwner::Unknown,
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut pid: Option<u32> = None;
    let mut name: Option<String> = None;
    for line in stdout.lines() {
        if let Some(value) = line.strip_prefix('p') {
            if pid.is_none() {
                pid = value.trim().parse::<u32>().ok();
            }
        } else if let Some(value) = line.strip_prefix('c') {
            if name.is_none() {
                name = Some(value.trim().to_string());
            }
        }
    }

    if let Some(pid) = pid {
        return PortOwner::Process {
            pid,
            name: name.unwrap_or_else(|| "unknown".to_string()),
        };
    }

    let stderr = String::from_utf8_lossy(&output.stderr).to_lowercase();
    if stderr.contains("permission") || stderr.contains("operation not permitted") {
        PortOwner::Restricted
    } else if stdout.trim().is_empty() && output.status.success() {
        PortOwner::Unknown
    } else {
        PortOwner::Restricted
    }
}

// ---------------------------------------------------------------------------
// Linux
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn find_tcp_owner(port: u16) -> PortOwner {
    if let Some(owner) = find_tcp_owner_with_ss(port) {
        return owner;
    }
    find_tcp_owner_from_proc(port)
}

#[cfg(target_os = "linux")]
fn find_tcp_owner_with_ss(port: u16) -> Option<PortOwner> {
    let output = std::process::Command::new("ss")
        .args(["-ltnp"])
        .output()
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let needle = format!(":{port} ");
    let mut saw_restricted = false;

    for line in stdout.lines() {
        if !line.contains(&needle) {
            continue;
        }
        if let Some(pid) = parse_pid_from_ss_line(line) {
            let name = parse_name_from_ss_line(line).unwrap_or_else(|| "unknown".to_string());
            return Some(PortOwner::Process { pid, name });
        }
        // A listener line without users:(...) means another user's process.
        if line.contains("LISTEN") {
            saw_restricted = true;
        }
    }

    saw_restricted.then_some(PortOwner::Restricted)
}

#[cfg(target_os = "linux")]
fn parse_pid_from_ss_line(line: &str) -> Option<u32> {
    let idx = line.find("pid=")?;
    let rest = &line[idx + 4..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

#[cfg(target_os = "linux")]
fn parse_name_from_ss_line(line: &str) -> Option<String> {
    let idx = line.find("((\"")?;
    let rest = &line[idx + 3..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(target_os = "linux")]
fn find_tcp_owner_from_proc(port: u16) -> PortOwner {
    let hex_port = format!("{port:04X}");
    let mut inodes: Vec<String> = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(contents) = std::fs::read_to_string(table) else {
            continue;
        };
        for line in contents.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 10 {
                continue;
            }
            let local = fields[1];
            let state = fields[3];
            if state != "0A" {
                continue;
            }
            if let Some((_, p)) = local.rsplit_once(':') {
                if p.eq_ignore_ascii_case(&hex_port) {
                    inodes.push(fields[9].to_string());
                }
            }
        }
    }

    if inodes.is_empty() {
        return PortOwner::Unknown;
    }

    let mut restricted = false;
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(pid_str) = file_name.to_str() else {
                continue;
            };
            let Ok(pid) = pid_str.parse::<u32>() else {
                continue;
            };
            let Ok(fd_entries) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
                restricted = true;
                continue;
            };
            for fd in fd_entries.flatten() {
                if let Ok(target) = std::fs::read_link(fd.path()) {
                    let target = target.to_string_lossy();
                    if let Some(inode) = target
                        .strip_prefix("socket:[")
                        .and_then(|value| value.strip_suffix(']'))
                    {
                        if inodes.iter().any(|candidate| candidate == inode) {
                            let name = std::fs::read_to_string(format!("/proc/{pid}/comm"))
                                .map(|value| value.trim().to_string())
                                .ok()
                                .filter(|value| !value.is_empty())
                                .unwrap_or_else(|| "unknown".to_string());
                            return PortOwner::Process { pid, name };
                        }
                    }
                }
            }
        }
    }

    if restricted {
        PortOwner::Restricted
    } else {
        PortOwner::Unknown
    }
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn find_tcp_owner(port: u16) -> PortOwner {
    let output = std::process::Command::new("netstat")
        .args(["-ano", "-p", "tcp"])
        .output();
    let Ok(output) = output else {
        return PortOwner::Unknown;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let suffix = format!(":{port}");
    for line in stdout.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 5 {
            continue;
        }
        let local = fields[1];
        let state = fields[3];
        if !state.eq_ignore_ascii_case("LISTENING") || !local.ends_with(&suffix) {
            continue;
        }
        if let Ok(pid) = fields[4].parse::<u32>() {
            let name = windows_process_name(pid).unwrap_or_else(|| "unknown".to_string());
            return PortOwner::Process { pid, name };
        }
    }
    PortOwner::Restricted
}

#[cfg(windows)]
fn windows_process_name(pid: u32) -> Option<String> {
    let output = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    let name = line.trim_start_matches('"').split('"').next()?;
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn find_tcp_owner(_port: u16) -> PortOwner {
    PortOwner::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn detects_in_use_port_and_release() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let inspector = PortInspector::new();

        let status = inspector.check_custom(port);
        assert!(!status.available, "bound port must be reported in use");
        assert_ne!(status.owner, PortOwner::None);

        drop(listener);
        let status = inspector.check_custom(port);
        assert!(status.available, "released port must be reported available");
        assert_eq!(status.owner, PortOwner::None);
    }

    #[test]
    fn check_ports_reports_conflicts_with_clear_messages() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let ports = vec![ServicePort::new("Test", "127.0.0.1", port, PortProtocol::Tcp).unwrap()];
        let inspector = PortInspector::new();

        let conflicts = inspector.check_ports(&ports);
        assert_eq!(conflicts.len(), 1);
        let message = conflicts[0].message();
        assert!(message.contains(&port.to_string()), "message: {message}");
        assert!(message.contains("Test"), "message: {message}");
        assert!(message.contains("already in use"), "message: {message}");
        assert!(matches!(conflicts[0].owner, PortOwner::Process { .. }));
        drop(listener);
    }

    #[test]
    fn free_port_has_no_conflicts() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let ports = vec![ServicePort::new("Free", "127.0.0.1", port, PortProtocol::Tcp).unwrap()];
        let conflicts = PortInspector::new().check_ports(&ports);
        assert!(conflicts.is_empty());
    }
}
