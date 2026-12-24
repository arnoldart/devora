use std::collections::BTreeMap;

use devora_domain::{Arch, OsKind, PlatformInfo, RuntimeType};
use serde::Deserialize;

const NODEJS_MANIFEST: &str = include_str!("../../../manifests/runtimes/nodejs.toml");
const PHP_MANIFEST: &str = include_str!("../../../manifests/runtimes/php.toml");
const PYTHON_MANIFEST: &str = include_str!("../../../manifests/runtimes/python.toml");
const GO_MANIFEST: &str = include_str!("../../../manifests/runtimes/go.toml");
const JAVA_MANIFEST: &str = include_str!("../../../manifests/runtimes/java.toml");
const RUST_MANIFEST: &str = include_str!("../../../manifests/runtimes/rust.toml");
const RUBY_MANIFEST: &str = include_str!("../../../manifests/runtimes/ruby.toml");
const BUN_MANIFEST: &str = include_str!("../../../manifests/runtimes/bun.toml");
const DENO_MANIFEST: &str = include_str!("../../../manifests/runtimes/deno.toml");

#[derive(Debug, Clone, Deserialize)]
pub struct RuntimeManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub managed_install_note: Option<String>,
    #[serde(default)]
    pub versions: Vec<RuntimeManifestVersion>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuntimeManifestVersion {
    pub version: String,
    #[serde(default)]
    pub checksums_url: Option<String>,
    #[serde(default)]
    pub artifacts: BTreeMap<String, RuntimeManifestArtifact>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuntimeManifestArtifact {
    pub url: String,
    #[serde(default)]
    pub sha256: Option<String>,
    pub archive: String,
    pub binary: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

impl RuntimeManifestArtifact {
    pub fn file_name(&self) -> String {
        self.url
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("artifact")
            .to_string()
    }
}

impl RuntimeManifest {
    pub fn latest_version(&self) -> Option<&RuntimeManifestVersion> {
        self.versions.first()
    }

    pub fn find_version(&self, version: &str) -> Option<&RuntimeManifestVersion> {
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

pub fn manifest_for(runtime_type: RuntimeType) -> Option<RuntimeManifest> {
    let raw = match runtime_type {
        RuntimeType::Nodejs => NODEJS_MANIFEST,
        RuntimeType::Php => PHP_MANIFEST,
        RuntimeType::Python => PYTHON_MANIFEST,
        RuntimeType::Go => GO_MANIFEST,
        RuntimeType::Java => JAVA_MANIFEST,
        RuntimeType::Rust => RUST_MANIFEST,
        RuntimeType::Ruby => RUBY_MANIFEST,
        RuntimeType::Bun => BUN_MANIFEST,
        RuntimeType::Deno => DENO_MANIFEST,
    };
    toml::from_str(raw).ok()
}

/// True when `candidate` is a strictly newer semantic version than `current`.
/// Numeric dot-separated components are compared; pre-release suffixes are ignored.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    fn parts(version: &str) -> Vec<u64> {
        version
            .trim()
            .trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let candidate = parts(candidate);
    let current = parts(current);
    let len = candidate.len().max(current.len());
    for index in 0..len {
        let left = candidate.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

/// Look up the SHA-256 of `file_name` in a `SHASUMS256.txt`-style document.
pub fn find_checksum(shasums: &str, file_name: &str) -> Option<String> {
    for line in shasums.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let name = name.trim_start_matches('*');
        if name == file_name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodejs_manifest_has_multiple_versions_and_shasums_source() {
        let manifest = manifest_for(RuntimeType::Nodejs).expect("nodejs manifest");
        assert_eq!(manifest.versions.len(), 2);
        let latest = manifest.latest_version().expect("latest version");
        assert_eq!(latest.version, "24.24.0");
        assert!(latest
            .checksums_url
            .as_deref()
            .unwrap_or("")
            .ends_with("/v24.24.0/SHASUMS256.txt"));
        let platform = PlatformInfo {
            os: OsKind::MacOs,
            os_version: "15".to_string(),
            arch: Arch::Aarch64,
        };
        let artifact = latest
            .artifacts
            .get(&platform_key(&platform))
            .expect("macos-aarch64 artifact");
        assert!(artifact.url.starts_with("https://nodejs.org/dist/"));
        assert_eq!(artifact.binary, "bin/node");
        assert_eq!(artifact.file_name(), "node-v24.24.0-darwin-arm64.tar.gz");
        assert!(manifest.find_version("22.24.0").is_some());
        assert!(manifest.find_version("v22.24.0").is_some());
        assert!(manifest.find_version("99.0.0").is_none());
    }

    #[test]
    fn php_manifest_offers_windows_only_and_documents_other_platforms() {
        let manifest = manifest_for(RuntimeType::Php).expect("php manifest");
        let latest = manifest.latest_version().expect("latest version");
        assert_eq!(latest.version, "8.4.29");
        let artifact = latest
            .artifacts
            .get("windows-x86_64")
            .expect("windows artifact");
        assert_eq!(artifact.binary, "php.exe");
        assert!(artifact.url.starts_with("https://windows.php.net/"));
        assert_eq!(artifact.sha256.as_deref().map(str::len), Some(64));
        assert!(!latest.artifacts.contains_key("macos-aarch64"));
        assert!(manifest
            .managed_install_note
            .as_deref()
            .unwrap_or("")
            .contains("Windows"));
    }

    #[test]
    fn java_manifest_documents_detection_only() {
        let manifest = manifest_for(RuntimeType::Java).expect("java manifest");
        assert!(manifest.versions.is_empty());
        assert!(manifest
            .managed_install_note
            .as_deref()
            .unwrap_or("")
            .contains("local detection"));
    }

    #[test]
    fn p2_runtime_manifests_document_detection_only() {
        for runtime_type in [
            RuntimeType::Rust,
            RuntimeType::Ruby,
            RuntimeType::Bun,
            RuntimeType::Deno,
        ] {
            let manifest =
                manifest_for(runtime_type).unwrap_or_else(|| panic!("{runtime_type:?} manifest"));
            assert_eq!(manifest.id, runtime_type.as_str());
            assert!(manifest.versions.is_empty());
            assert!(manifest
                .managed_install_note
                .as_deref()
                .unwrap_or("")
                .contains("local detection"));
        }
    }

    #[test]
    fn compares_semantic_versions() {
        assert!(is_newer_version("24.24.0", "22.24.0"));
        assert!(is_newer_version("v8.4.29", "8.3.38"));
        assert!(!is_newer_version("22.24.0", "22.24.0"));
        assert!(!is_newer_version("22.24.0", "24.24.0"));
        assert!(is_newer_version("1.10.0", "1.9.9"));
    }

    #[test]
    fn finds_checksum_in_shasums_document() {
        let text = "\
a729e07b7a04780eaf657544ab0a6d6c25a64a06f835cbc4caf50d9fe4126e14  node-v24.24.0-darwin-arm64.tar.gz
584e8ea7a28ae61bd74d550c23883026b6febf7c0def35588a0ff62128875272 *node-v24.24.0-darwin-x64.tar.gz
not-a-hash  node-v24.24.0-linux-x64.tar.gz
";
        assert_eq!(
            find_checksum(text, "node-v24.24.0-darwin-arm64.tar.gz").as_deref(),
            Some("a729e07b7a04780eaf657544ab0a6d6c25a64a06f835cbc4caf50d9fe4126e14")
        );
        assert_eq!(
            find_checksum(text, "node-v24.24.0-darwin-x64.tar.gz").as_deref(),
            Some("584e8ea7a28ae61bd74d550c23883026b6febf7c0def35588a0ff62128875272")
        );
        assert_eq!(find_checksum(text, "node-v24.24.0-linux-x64.tar.gz"), None);
        assert_eq!(find_checksum(text, "missing.tar.gz"), None);
    }

    #[test]
    fn platform_keys_match_node_artifact_tables() {
        let cases = [
            (OsKind::MacOs, Arch::Aarch64, "macos-aarch64"),
            (OsKind::MacOs, Arch::X86_64, "macos-x86_64"),
            (OsKind::Linux, Arch::Aarch64, "linux-aarch64"),
            (OsKind::Linux, Arch::X86_64, "linux-x86_64"),
            (OsKind::Windows, Arch::Aarch64, "windows-aarch64"),
            (OsKind::Windows, Arch::X86_64, "windows-x86_64"),
        ];
        let manifest = manifest_for(RuntimeType::Nodejs).unwrap();
        let latest = manifest.latest_version().unwrap();
        for (os, arch, expected) in cases {
            let platform = PlatformInfo {
                os,
                os_version: String::new(),
                arch,
            };
            assert_eq!(platform_key(&platform), expected);
            assert!(
                latest.artifacts.contains_key(expected),
                "missing artifact for {expected}"
            );
        }
    }
}
