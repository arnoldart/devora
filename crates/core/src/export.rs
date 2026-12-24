//! Portable configuration export/import and non-invasive `.test` local domain
//! `/etc/hosts` preview helpers (Tahap 5 — P1).

use std::collections::BTreeMap;

use devora_database::Database;
use serde::{Deserialize, Serialize};

use crate::CoreError;

/// Portable JSON representation of non-sensitive Devora preferences.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedConfig {
    pub version: u32,
    pub settings: BTreeMap<String, String>,
    pub projects: Vec<ExportedProject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedProject {
    pub name: String,
    pub path: String,
}

/// Export current `app_settings` and project metadata as pretty JSON.
/// Internal first-run/platform metadata is excluded from the portable export.
pub fn export_config_json(db: &Database) -> Result<String, CoreError> {
    let mut settings = BTreeMap::new();
    for entry in db.settings().list_all()? {
        if matches!(
            entry.key.as_str(),
            "app.first_run_at" | "app.version" | "platform.os" | "platform.arch"
        ) {
            continue;
        }
        settings.insert(entry.key, entry.value);
    }
    let projects = db
        .projects()
        .list()?
        .into_iter()
        .map(|project| ExportedProject {
            name: project.name,
            path: project.path,
        })
        .collect();
    let payload = ExportedConfig {
        version: 1,
        settings,
        projects,
    };
    serde_json::to_string_pretty(&payload)
        .map_err(|error| CoreError::Message(format!("Failed to serialize config: {error}")))
}

/// Parse and apply portable `app_settings` from an exported JSON string.
/// Returns the number of settings imported.
pub fn import_settings_json(db: &Database, raw_json: &str) -> Result<usize, CoreError> {
    let payload: ExportedConfig = serde_json::from_str(raw_json)
        .map_err(|error| CoreError::Message(format!("Invalid config JSON: {error}")))?;
    let mut count = 0;
    for (key, value) in payload.settings {
        if key.trim().is_empty() {
            continue;
        }
        db.settings().set(&key, &value)?;
        count += 1;
    }
    Ok(count)
}

/// Build a read-only `/etc/hosts` preview block for local `.test` domains.
/// Devora never edits the OS hosts file without explicit user consent.
pub fn format_hosts_preview(domains: &[&str]) -> String {
    let domains: Vec<String> = domains
        .iter()
        .map(|domain| domain.trim().to_string())
        .filter(|domain| !domain.is_empty())
        .collect();
    crate::local_domain::hosts_block(&domains)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_and_import_settings_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        db.settings().set("external_editor", "zed").unwrap();
        db.settings().set("theme", "dark").unwrap();

        let json = export_config_json(&db).unwrap();
        let target_db = Database::open_in_memory().unwrap();
        let imported = import_settings_json(&target_db, &json).unwrap();
        assert_eq!(imported, 2);
        assert_eq!(
            target_db.settings().get("external_editor").unwrap(),
            Some("zed".to_string())
        );
    }

    #[test]
    fn hosts_preview_formats_loopback_entries() {
        let preview = format_hosts_preview(&["app.test", " api.test ", ""]);
        assert!(preview.contains("127.0.0.1 app.test"));
        assert!(preview.contains("127.0.0.1 api.test"));
        assert_eq!(preview.lines().count(), 4);
    }
}
