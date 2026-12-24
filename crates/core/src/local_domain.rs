//! Local `.test` domains: validation, non-invasive `/etc/hosts` block
//! management, and local development certificate generation (P1).

use std::path::{Path, PathBuf};

use devora_domain::{OsKind, PlatformInfo};
use devora_platform::paths::AppDirectories;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};

use crate::CoreError;

pub const HOSTS_BEGIN: &str = "# BEGIN Devora local domains";
pub const HOSTS_END: &str = "# END Devora local domains";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateInfo {
    pub dir: PathBuf,
    pub ca_cert_path: PathBuf,
    pub server_cert_path: PathBuf,
    pub server_key_path: PathBuf,
    pub ca_ready: bool,
}

/// Validate and normalize a project local domain. Only `*.test` domains are
/// accepted so Devora never claims a real public domain.
pub fn validate_local_domain(input: &str) -> Result<String, CoreError> {
    let domain = input.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty() {
        return Err(CoreError::Message(
            "Local domain cannot be empty. Use a name like myapp.test".to_string(),
        ));
    }
    if domain.len() > 253 {
        return Err(CoreError::Message(
            "Local domain is too long (maximum 253 characters)".to_string(),
        ));
    }
    if !domain.ends_with(".test") {
        return Err(CoreError::Message(
            "Local domain must end with .test (for example myapp.test)".to_string(),
        ));
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return Err(CoreError::Message(
            "Local domain must include a name before .test".to_string(),
        ));
    }
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return Err(CoreError::Message(format!(
                "Invalid local domain label '{label}'"
            )));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(CoreError::Message(format!(
                "Local domain label '{label}' cannot start or end with '-'"
            )));
        }
        if !label
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        {
            return Err(CoreError::Message(format!(
                "Local domain label '{label}' may only contain letters, digits, and '-'"
            )));
        }
    }
    Ok(domain)
}

/// Format the marked hosts block managed by Devora.
pub fn hosts_block(domains: &[String]) -> String {
    let mut lines = vec![HOSTS_BEGIN.to_string()];
    for domain in domains {
        let trimmed = domain.trim();
        if !trimmed.is_empty() {
            lines.push(format!("127.0.0.1 {trimmed}"));
        }
    }
    lines.push(HOSTS_END.to_string());
    lines.join("\n")
}

/// Replace Devora's marked block inside `existing` hosts content, leaving all
/// user-managed entries untouched. Empty `domains` removes the block.
pub fn merge_hosts_content(existing: &str, domains: &[String]) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut skipping = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed == HOSTS_BEGIN {
            skipping = true;
            continue;
        }
        if skipping {
            if trimmed == HOSTS_END {
                skipping = false;
            }
            continue;
        }
        kept.push(line);
    }
    while kept
        .last()
        .map(|line| line.trim().is_empty())
        .unwrap_or(false)
    {
        kept.pop();
    }
    let mut result = kept.join("\n");
    if !domains.is_empty() {
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str(&hosts_block(domains));
        result.push('\n');
    } else if !result.is_empty() {
        result.push('\n');
    }
    result
}

/// Apply the current `.test` domains to the OS hosts file. Callers must obtain
/// explicit user confirmation first.
pub fn apply_hosts_domains(domains: &[String]) -> Result<PathBuf, CoreError> {
    let path = devora_platform::hosts_file_path();
    let existing = std::fs::read_to_string(&path).map_err(|error| {
        CoreError::Message(format!(
            "Failed to read hosts file {}: {error}",
            path.display()
        ))
    })?;
    let updated = merge_hosts_content(&existing, domains);
    if updated != existing {
        std::fs::write(&path, updated).map_err(|error| {
            CoreError::Message(format!(
                "Failed to update hosts file {}: {error}. Administrator/root privileges are required; copy the preview and edit it manually if you prefer.",
                path.display()
            ))
        })?;
    }
    Ok(path)
}

pub fn certificates_dir(dirs: &AppDirectories) -> PathBuf {
    dirs.data.join("certs")
}

pub fn certificate_info(dirs: &AppDirectories) -> CertificateInfo {
    let dir = certificates_dir(dirs);
    let ca_cert_path = dir.join("devora-ca.crt");
    let ca_ready = ca_cert_path.is_file() && dir.join("devora-ca.key").is_file();
    CertificateInfo {
        server_cert_path: dir.join("server.crt"),
        server_key_path: dir.join("server.key"),
        dir,
        ca_cert_path,
        ca_ready,
    }
}

fn ca_params() -> Result<CertificateParams, CoreError> {
    let mut params = CertificateParams::new(Vec::new())
        .map_err(|error| CoreError::Message(format!("Failed to prepare CA: {error}")))?;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "Devora Local Development CA");
    params.distinguished_name = dn;
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    Ok(params)
}

fn write_private(path: &Path, contents: &str) -> Result<(), CoreError> {
    std::fs::write(path, contents).map_err(|error| {
        CoreError::Message(format!(
            "Failed to write certificate file {}: {error}",
            path.display()
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Create the local development CA if missing, then generate a server
/// certificate signed by it with SANs for all current `.test` domains,
/// `localhost`, and `127.0.0.1`.
pub fn ensure_certificates(
    dirs: &AppDirectories,
    domains: &[String],
) -> Result<CertificateInfo, CoreError> {
    let info = certificate_info(dirs);
    std::fs::create_dir_all(&info.dir).map_err(|error| {
        CoreError::Message(format!(
            "Failed to create certificates directory {}: {error}",
            info.dir.display()
        ))
    })?;
    let ca_key_path = info.dir.join("devora-ca.key");
    let ca_key = if info.ca_ready {
        let pem = std::fs::read_to_string(&ca_key_path).map_err(|error| {
            CoreError::Message(format!(
                "Failed to read CA key {}: {error}",
                ca_key_path.display()
            ))
        })?;
        KeyPair::from_pem(&pem)
            .map_err(|error| CoreError::Message(format!("Failed to load CA key: {error}")))?
    } else {
        let params = ca_params()?;
        let key = KeyPair::generate()
            .map_err(|error| CoreError::Message(format!("Failed to generate CA key: {error}")))?;
        let cert = params
            .self_signed(&key)
            .map_err(|error| CoreError::Message(format!("Failed to sign CA: {error}")))?;
        write_private(&info.ca_cert_path, &cert.pem())?;
        write_private(&ca_key_path, &key.serialize_pem())?;
        key
    };

    let mut sans: Vec<String> = domains
        .iter()
        .map(|domain| domain.trim().to_string())
        .filter(|domain| !domain.is_empty())
        .collect();
    for extra in ["localhost", "127.0.0.1"] {
        if !sans.iter().any(|item| item == extra) {
            sans.push(extra.to_string());
        }
    }
    let mut params = CertificateParams::new(sans)
        .map_err(|error| CoreError::Message(format!("Failed to prepare certificate: {error}")))?;
    params.is_ca = IsCa::NoCa;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "Devora Local Development");
    params.distinguished_name = dn;
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

    let server_key = KeyPair::generate()
        .map_err(|error| CoreError::Message(format!("Failed to generate server key: {error}")))?;
    let issuer = Issuer::new(ca_params()?, ca_key);
    let server_cert = params
        .signed_by(&server_key, &issuer)
        .map_err(|error| CoreError::Message(format!("Failed to sign server cert: {error}")))?;
    write_private(&info.server_cert_path, &server_cert.pem())?;
    write_private(&info.server_key_path, &server_key.serialize_pem())?;

    Ok(certificate_info(dirs))
}

/// Copyable command that installs the local CA into the OS trust store.
pub fn trust_command(platform: &PlatformInfo, ca_cert_path: &Path) -> String {
    let ca = ca_cert_path.display();
    match platform.os {
        OsKind::MacOs => format!(
            "sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain \"{ca}\""
        ),
        OsKind::Linux => format!(
            "sudo cp \"{ca}\" /usr/local/share/ca-certificates/devora-local-ca.crt && sudo update-ca-certificates"
        ),
        OsKind::Windows => format!("certutil -addstore -user Root \"{ca}\""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_test_domains() {
        assert_eq!(validate_local_domain(" MyApp.TEST ").unwrap(), "myapp.test");
        assert_eq!(
            validate_local_domain("api.my-app.test").unwrap(),
            "api.my-app.test"
        );
        assert!(validate_local_domain("example.com").is_err());
        assert!(validate_local_domain("test").is_err());
        assert!(validate_local_domain("-bad.test").is_err());
        assert!(validate_local_domain("bad domain.test").is_err());
    }

    #[test]
    fn merges_and_replaces_hosts_block_without_touching_user_entries() {
        let existing = "127.0.0.1 localhost\n# my note\n";
        let domains = vec!["app.test".to_string(), "api.app.test".to_string()];
        let merged = merge_hosts_content(existing, &domains);
        assert!(merged.contains("127.0.0.1 localhost"));
        assert!(merged.contains("# my note"));
        assert!(merged.contains("127.0.0.1 app.test"));
        assert!(merged.contains("127.0.0.1 api.app.test"));

        let updated_domains = vec!["next.test".to_string()];
        let replaced = merge_hosts_content(&merged, &updated_domains);
        assert!(!replaced.contains("app.test"));
        assert!(replaced.contains("127.0.0.1 next.test"));
        assert_eq!(replaced.matches(HOSTS_BEGIN).count(), 1);

        let removed = merge_hosts_content(&replaced, &[]);
        assert!(!removed.contains(HOSTS_BEGIN));
        assert!(removed.contains("127.0.0.1 localhost"));
    }

    #[test]
    fn generates_ca_and_server_certificates() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirectories::from_root(temp.path().join("devora"));
        dirs.ensure_directories().unwrap();
        let domains = vec!["app.test".to_string()];
        let info = ensure_certificates(&dirs, &domains).unwrap();
        assert!(info.ca_ready);
        assert!(info.ca_cert_path.is_file());
        assert!(info.server_cert_path.is_file());
        assert!(info.server_key_path.is_file());

        // Regenerating keeps the existing CA and refreshes the server cert.
        let ca_before = std::fs::read_to_string(&info.ca_cert_path).unwrap();
        let info = ensure_certificates(&dirs, &["next.test".to_string()]).unwrap();
        let ca_after = std::fs::read_to_string(&info.ca_cert_path).unwrap();
        assert_eq!(ca_before, ca_after);
    }
}
