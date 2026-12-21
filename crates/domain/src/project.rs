use serde::{Deserialize, Serialize};

use crate::RuntimeType;

/// A developer project registered in Devora.
///
/// Project files are never copied or moved by Devora; only metadata and
/// runtime/service associations are stored in the local registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub last_opened_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Pins a project to a specific registered runtime installation per type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRuntimePin {
    pub project_id: String,
    pub runtime_type: RuntimeType,
    pub runtime_installation_id: String,
}

/// Associates a project with a registered service instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectServiceLink {
    pub project_id: String,
    pub service_instance_id: String,
}
