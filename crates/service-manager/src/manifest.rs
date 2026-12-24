use std::collections::BTreeMap;

use devora_domain::{Arch, OsKind, PlatformInfo, ServiceType};
use serde::Deserialize;

const MAILPIT_MANIFEST: &str = include_str!("../../../manifests/services/mailpit.toml");
const POSTGRESQL_MANIFEST: &str = include_str!("../../../manifests/services/postgresql.toml");
const NGINX_MANIFEST: &str = include_str!("../../../manifests/services/nginx.toml");
const MYSQL_MANIFEST: &str = include_str!("../../../manifests/services/mysql.toml");
const MARIADB_MANIFEST: &str = include_str!("../../../manifests/services/mariadb.toml");
const REDIS_MANIFEST: &str = include_str!("../../../manifests/services/redis.toml");
const APACHE_MANIFEST: &str = include_str!("../../../manifests/services/apache.toml");
const MEMCACHED_MANIFEST: &str = include_str!("../../../manifests/services/memcached.toml");

#[derive(Debug, Clone, Deserialize)]
pub struct ServiceManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub managed_install_note: Option<String>,
    #[serde(default)]
    pub versions: Vec<ManifestVersion>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestVersion {
    pub version: String,
    #[serde(default)]
    pub artifacts: BTreeMap<String, ManifestArtifact>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestArtifact {
    pub url: String,
    pub sha256: String,
    pub archive: String,
    pub binary: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactFormat {
    TarGz,
    Zip,
}

impl ManifestArtifact {
    pub fn format(&self) -> Option<ArtifactFormat> {
        match self.archive.as_str() {
            "tar.gz" | "tgz" => Some(ArtifactFormat::TarGz),
            "zip" => Some(ArtifactFormat::Zip),
            _ => None,
        }
    }

    pub fn file_name(&self) -> String {
        self.url
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("artifact")
            .to_string()
    }
}

impl ServiceManifest {
    pub fn latest_version(&self) -> Option<&ManifestVersion> {
        self.versions.first()
    }

    pub fn find_version(&self, version: &str) -> Option<&ManifestVersion> {
        let wanted = version.trim().trim_start_matches('v');
        self.versions
            .iter()
            .find(|candidate| candidate.version.trim_start_matches('v') == wanted)
    }
}

/// Key used in manifest artifact tables, e.g. `macos-aarch64`.
pub fn platform_key(platform: &PlatformInfo) -> String {
    let os = match platform.os {
        OsKind::MacOs => "macos",
        OsKind::Windows => "windows",
        OsKind::Linux => "linux",
    };
    let arch = match &platform.arch {
        Arch::X86_64 => "x86_64",
        Arch::Aarch64 => "aarch64",
        Arch::Other(other) => other.as_str(),
    };
    format!("{os}-{arch}")
}

pub fn manifest_for(service_type: ServiceType) -> Option<ServiceManifest> {
    let raw = match service_type {
        ServiceType::Mailpit => MAILPIT_MANIFEST,
        ServiceType::Postgresql => POSTGRESQL_MANIFEST,
        ServiceType::Nginx => NGINX_MANIFEST,
        ServiceType::Mysql => MYSQL_MANIFEST,
        ServiceType::Mariadb => MARIADB_MANIFEST,
        ServiceType::Redis => REDIS_MANIFEST,
        ServiceType::Apache => APACHE_MANIFEST,
        ServiceType::Memcached => MEMCACHED_MANIFEST,
    };
    toml::from_str(raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mailpit_manifest_parses_and_has_current_platform_artifact() {
        let manifest = manifest_for(ServiceType::Mailpit).expect("mailpit manifest");
        let version = manifest.latest_version().expect("latest version");
        assert_eq!(version.version, "1.35.1");
        let platform = PlatformInfo {
            os: OsKind::MacOs,
            os_version: "15".to_string(),
            arch: Arch::Aarch64,
        };
        let artifact = version
            .artifacts
            .get(&platform_key(&platform))
            .expect("macos-aarch64 artifact");
        assert!(artifact.url.starts_with("https://"));
        assert_eq!(artifact.sha256.len(), 64);
        assert_eq!(artifact.format(), Some(ArtifactFormat::TarGz));
        assert_eq!(artifact.file_name(), "mailpit-darwin-arm64.tar.gz");
    }

    #[test]
    fn postgresql_manifest_offers_managed_versions_17_16_15() {
        let manifest = manifest_for(ServiceType::Postgresql).expect("postgres manifest");
        assert_eq!(manifest.versions.len(), 3);
        let versions: Vec<&str> = manifest
            .versions
            .iter()
            .map(|v| v.version.as_str())
            .collect();
        assert_eq!(versions, vec!["17.12.0", "16.16.0", "15.20.0"]);
        for version in &manifest.versions {
            let artifact = version
                .artifacts
                .get("macos-aarch64")
                .expect("macos-aarch64 artifact");
            assert!(artifact.url.starts_with("https://"));
            assert_eq!(artifact.sha256.len(), 64);
            assert_eq!(artifact.format(), Some(ArtifactFormat::TarGz));
            assert_eq!(artifact.binary, "bin/postgres");
        }
    }

    #[test]
    fn nginx_manifest_offers_windows_artifact_and_documents_other_platforms() {
        let manifest = manifest_for(ServiceType::Nginx).expect("nginx manifest");
        let latest = manifest.latest_version().expect("latest version");
        assert_eq!(latest.version, "1.30.9");
        let artifact = latest
            .artifacts
            .get("windows-x86_64")
            .expect("windows artifact");
        assert_eq!(artifact.format(), Some(ArtifactFormat::Zip));
        assert_eq!(artifact.binary, "nginx.exe");
        assert_eq!(artifact.sha256.len(), 64);
        assert!(!latest.artifacts.contains_key("macos-aarch64"));
        assert!(manifest
            .managed_install_note
            .as_deref()
            .unwrap_or("")
            .contains("macOS"));
    }

    #[test]
    fn mysql_and_mariadb_manifests_document_no_managed_install() {
        for service_type in [ServiceType::Mysql, ServiceType::Mariadb] {
            let manifest = manifest_for(service_type).expect("database manifest");
            assert!(manifest.versions.is_empty());
            assert!(manifest
                .managed_install_note
                .as_deref()
                .unwrap_or("")
                .contains("Managed"));
        }
    }

    #[test]
    fn memcached_manifest_documents_detection_only() {
        let manifest = manifest_for(ServiceType::Memcached).expect("memcached manifest");
        assert!(manifest.versions.is_empty());
        assert!(manifest
            .managed_install_note
            .as_deref()
            .unwrap_or("")
            .contains("local detection"));
    }

    #[test]
    fn platform_keys_match_manifest_tables() {
        let cases = [
            (OsKind::MacOs, Arch::Aarch64, "macos-aarch64"),
            (OsKind::MacOs, Arch::X86_64, "macos-x86_64"),
            (OsKind::Linux, Arch::Aarch64, "linux-aarch64"),
            (OsKind::Linux, Arch::X86_64, "linux-x86_64"),
            (OsKind::Windows, Arch::Aarch64, "windows-aarch64"),
            (OsKind::Windows, Arch::X86_64, "windows-x86_64"),
        ];
        let manifest = manifest_for(ServiceType::Mailpit).unwrap();
        let version = manifest.latest_version().unwrap();
        for (os, arch, expected) in cases {
            let platform = PlatformInfo {
                os,
                os_version: String::new(),
                arch,
            };
            assert_eq!(platform_key(&platform), expected);
            assert!(
                version.artifacts.contains_key(expected),
                "missing artifact for {expected}"
            );
        }
    }
}
