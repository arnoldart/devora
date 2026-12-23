use serde::{Deserialize, Serialize};

use crate::InstallSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeType {
    Php,
    Nodejs,
    Python,
    Go,
    Java,
}

impl RuntimeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Php => "php",
            Self::Nodejs => "nodejs",
            Self::Python => "python",
            Self::Go => "go",
            Self::Java => "java",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "php" => Some(Self::Php),
            "nodejs" => Some(Self::Nodejs),
            "python" => Some(Self::Python),
            "go" => Some(Self::Go),
            "java" => Some(Self::Java),
            _ => None,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Php => "PHP",
            Self::Nodejs => "Node.js",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::Java => "Java",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStatus {
    Valid,
    Invalid,
    Unknown,
}

impl ValidationStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Invalid => "invalid",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "valid" => Some(Self::Valid),
            "invalid" => Some(Self::Invalid),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInstallation {
    pub id: String,
    pub runtime_type: RuntimeType,
    pub version: String,
    pub source: InstallSource,
    pub executable_path: String,
    pub install_dir: Option<String>,
    pub os: String,
    pub arch: String,
    pub is_default: bool,
    pub validation_status: ValidationStatus,
    pub last_validated_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl RuntimeInstallation {
    /// Human-readable label such as `Node.js 24.24.0`.
    pub fn name(&self) -> String {
        format!("{} {}", self.runtime_type.display_name(), self.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_type_parsing_roundtrip() {
        for runtime_type in [
            RuntimeType::Php,
            RuntimeType::Nodejs,
            RuntimeType::Python,
            RuntimeType::Go,
            RuntimeType::Java,
        ] {
            assert_eq!(
                RuntimeType::parse(runtime_type.as_str()),
                Some(runtime_type)
            );
        }
        assert_eq!(RuntimeType::parse("ruby"), None);
        assert_eq!(RuntimeType::Nodejs.display_name(), "Node.js");
        assert_eq!(RuntimeType::Java.display_name(), "Java");
    }

    #[test]
    fn validation_status_parsing_roundtrip() {
        for status in [
            ValidationStatus::Valid,
            ValidationStatus::Invalid,
            ValidationStatus::Unknown,
        ] {
            assert_eq!(ValidationStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(ValidationStatus::parse("bogus"), None);
    }
}
