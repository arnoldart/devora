//! Project workflow helpers for Devora: registration validation, portable
//! `.devora/config.toml`, external editor/terminal launching, and isolated
//! project command execution.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::{SecondsFormat, Utc};
use devora_domain::Project;
use devora_runtime_manager::RuntimeEnv;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PROJECT_CONFIG_REL_PATH: &str = ".devora/config.toml";
pub const DEFAULT_EDITOR_SETTING_KEY: &str = "external_editor";
pub const DEFAULT_EDITOR: &str = "code";

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("project path does not exist: {path}", path = path.display())]
    PathNotFound { path: PathBuf },
    #[error("project path is not a directory: {path}", path = path.display())]
    NotADirectory { path: PathBuf },
    #[error("project name cannot be empty")]
    EmptyName,
    #[error("command cannot be empty")]
    EmptyCommand,
    #[error("editor command cannot be empty")]
    EmptyEditor,
    #[error("failed to read project config {path}: {source}", path = path.display())]
    ReadConfig {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse project config {path}: {source}", path = path.display())]
    ParseConfig {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("failed to serialize project config: {0}")]
    SerializeConfig(#[source] toml::ser::Error),
    #[error("failed to write project config {path}: {source}", path = path.display())]
    WriteConfig {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to launch editor '{editor}': {source}")]
    LaunchEditor {
        editor: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to launch external terminal: {0}")]
    LaunchTerminal(#[source] std::io::Error),
    #[error("failed to run project command '{program}': {source}")]
    RunCommand {
        program: String,
        #[source]
        source: std::io::Error,
    },
}

/// Portable project configuration stored in `<project>/.devora/config.toml`.
///
/// Only repository-safe preferences live here (runtime versions and service
/// types), never absolute local paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default)]
    pub runtimes: BTreeMap<String, String>,
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_domain: Option<String>,
}

/// Output captured from running a project command in an isolated environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub program: String,
    pub exit_code: Option<i32>,
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Validate that `raw_path` exists and is a directory, returning the
/// canonical absolute path when possible.
pub fn validate_project_path(raw_path: &str) -> Result<PathBuf, ProjectError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(ProjectError::PathNotFound {
            path: PathBuf::new(),
        });
    }
    let path = PathBuf::from(trimmed);
    if !path.exists() {
        return Err(ProjectError::PathNotFound { path });
    }
    if !path.is_dir() {
        return Err(ProjectError::NotADirectory { path });
    }
    Ok(std::fs::canonicalize(&path).unwrap_or(path))
}

/// Build a stable short ID derived from a project's canonical path.
pub fn project_id_for_path(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(8);
    for byte in &digest[..4] {
        hex.push_str(&format!("{byte:02x}"));
    }
    format!("prj-{hex}")
}

/// Create a new `Project` domain record after validating its path and name.
pub fn create_project(name: Option<&str>, raw_path: &str) -> Result<Project, ProjectError> {
    let path = validate_project_path(raw_path)?;
    let display_name = match name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(explicit) => explicit.to_string(),
        None => path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .ok_or(ProjectError::EmptyName)?,
    };
    let now = now_rfc3339();
    Ok(Project {
        id: project_id_for_path(&path),
        name: display_name,
        path: path.to_string_lossy().to_string(),
        last_opened_at: None,
        created_at: now.clone(),
        updated_at: now,
    })
}

pub fn project_config_path(project_path: &Path) -> PathBuf {
    project_path.join(PROJECT_CONFIG_REL_PATH)
}

/// Load `<project>/.devora/config.toml` if present.
pub fn load_project_config(project_path: &Path) -> Result<Option<ProjectConfig>, ProjectError> {
    let config_path = project_config_path(project_path);
    if !config_path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&config_path).map_err(|source| ProjectError::ReadConfig {
        path: config_path.clone(),
        source,
    })?;
    let parsed: ProjectConfig =
        toml::from_str(&raw).map_err(|source| ProjectError::ParseConfig {
            path: config_path,
            source,
        })?;
    Ok(Some(parsed))
}

/// Write portable preferences to `<project>/.devora/config.toml`.
pub fn save_project_config(
    project_path: &Path,
    config: &ProjectConfig,
) -> Result<PathBuf, ProjectError> {
    let config_path = project_config_path(project_path);
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| ProjectError::WriteConfig {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let encoded = toml::to_string_pretty(config).map_err(ProjectError::SerializeConfig)?;
    std::fs::write(&config_path, encoded).map_err(|source| ProjectError::WriteConfig {
        path: config_path.clone(),
        source,
    })?;
    Ok(config_path)
}

/// Open a project folder in the user's configured external editor directly
/// (without invoking a shell).
pub fn open_in_editor(editor: &str, project_path: &Path) -> Result<(), ProjectError> {
    let editor = editor.trim();
    if editor.is_empty() {
        return Err(ProjectError::EmptyEditor);
    }
    if !project_path.is_dir() {
        return Err(ProjectError::PathNotFound {
            path: project_path.to_path_buf(),
        });
    }

    let mut command = Command::new(editor);
    command.arg(project_path);
    command
        .spawn()
        .map_err(|source| ProjectError::LaunchEditor {
            editor: editor.to_string(),
            source,
        })?;
    Ok(())
}

/// Build a merged PATH value by prepending runtime bin directories without
/// mutating the current process environment.
pub fn build_merged_path(runtime_envs: &[RuntimeEnv]) -> Option<std::ffi::OsString> {
    let mut entries: Vec<PathBuf> = Vec::new();
    for env in runtime_envs {
        for dir in &env.path_prepend {
            if !entries.contains(dir) {
                entries.push(dir.clone());
            }
        }
    }
    if entries.is_empty() {
        return None;
    }
    if let Some(existing) = std::env::var_os("PATH") {
        entries.extend(std::env::split_paths(&existing));
    }
    std::env::join_paths(entries).ok()
}

/// Open an external terminal window at `project_path` with project runtime
/// environments injected only into that session.
pub fn open_in_terminal(
    project_path: &Path,
    runtime_envs: &[RuntimeEnv],
) -> Result<(), ProjectError> {
    if !project_path.is_dir() {
        return Err(ProjectError::PathNotFound {
            path: project_path.to_path_buf(),
        });
    }

    let merged_path = build_merged_path(runtime_envs);

    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        command.arg("-a").arg("Terminal").arg(project_path);
        if let Some(path) = merged_path {
            command.env("PATH", path);
        }
        for env in runtime_envs {
            for (key, value) in &env.vars {
                command.env(key, value);
            }
        }
        command.spawn().map_err(ProjectError::LaunchTerminal)?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", "cmd", "/K"]);
        command.current_dir(project_path);
        if let Some(path) = merged_path {
            command.env("PATH", path);
        }
        for env in runtime_envs {
            for (key, value) in &env.vars {
                command.env(key, value);
            }
        }
        command.spawn().map_err(ProjectError::LaunchTerminal)?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let candidates = ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"];
        let mut last_err = None;
        for terminal in candidates {
            let mut command = Command::new(terminal);
            command.current_dir(project_path);
            if let Some(ref path) = merged_path {
                command.env("PATH", path);
            }
            for env in runtime_envs {
                for (key, value) in &env.vars {
                    command.env(key, value);
                }
            }
            match command.spawn() {
                Ok(_) => return Ok(()),
                Err(error) => last_err = Some(error),
            }
        }
        Err(ProjectError::LaunchTerminal(last_err.unwrap_or_else(
            || std::io::Error::other("no supported terminal found"),
        )))
    }
}

/// Split a user-entered command line safely without invoking a shell,
/// honoring single and double quotes.
pub fn split_command_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

/// Execute a command directly inside `project_path` with isolated project
/// runtime environments (`PATH` prepend + extra env vars). Never uses a shell.
pub fn run_project_command(
    project_path: &Path,
    command_line: &str,
    runtime_envs: &[RuntimeEnv],
) -> Result<CommandOutput, ProjectError> {
    if !project_path.is_dir() {
        return Err(ProjectError::PathNotFound {
            path: project_path.to_path_buf(),
        });
    }
    let parts = split_command_args(command_line);
    let Some((program, args)) = parts.split_first() else {
        return Err(ProjectError::EmptyCommand);
    };

    let mut command = Command::new(program);
    command.args(args).current_dir(project_path);

    if let Some(merged_path) = build_merged_path(runtime_envs) {
        command.env("PATH", merged_path);
    }
    for env in runtime_envs {
        for (key, value) in &env.vars {
            command.env(key, value);
        }
    }

    let output = command
        .output()
        .map_err(|source| ProjectError::RunCommand {
            program: program.clone(),
            source,
        })?;

    Ok(CommandOutput {
        program: program.clone(),
        exit_code: output.status.code(),
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn create_project_validates_and_derives_name() {
        let temp = TempDir::new().unwrap();
        let project = create_project(None, temp.path().to_str().unwrap()).unwrap();
        assert!(project.id.starts_with("prj-"));
        assert!(!project.name.is_empty());
        assert!(create_project(Some("Missing"), "/definitely/does/not/exist/devora").is_err());
    }

    #[test]
    fn project_config_roundtrip_is_portable() {
        let temp = TempDir::new().unwrap();
        let mut runtimes = BTreeMap::new();
        runtimes.insert("nodejs".to_string(), "22.24.0".to_string());
        runtimes.insert("php".to_string(), "8.4.1".to_string());
        let cfg = ProjectConfig {
            runtimes,
            services: vec!["postgresql".to_string(), "mailpit".to_string()],
            local_domain: Some("app.test".to_string()),
        };

        let saved_path = save_project_config(temp.path(), &cfg).unwrap();
        assert!(saved_path.ends_with(PROJECT_CONFIG_REL_PATH));
        let loaded = load_project_config(temp.path()).unwrap().unwrap();
        assert_eq!(loaded, cfg);
    }

    #[test]
    fn split_command_args_handles_quotes_and_spaces() {
        let args = split_command_args(r#"node -e "console.log('hello world')" 'arg with space'"#);
        assert_eq!(
            args,
            vec!["node", "-e", "console.log('hello world')", "arg with space"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_project_command_uses_isolated_runtime_env_without_mutating_process_path() {
        use std::os::unix::fs::PermissionsExt;

        let project_dir = TempDir::new().unwrap();
        let bin_dir = TempDir::new().unwrap();
        let tool_path = bin_dir.path().join("devora-fake-rt");
        std::fs::write(&tool_path, "#!/bin/sh\necho \"$DEVORA_TEST_VAR\"\n").unwrap();
        let mut perms = std::fs::metadata(&tool_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&tool_path, perms).unwrap();

        let original_path = std::env::var_os("PATH");
        let env = RuntimeEnv {
            path_prepend: vec![bin_dir.path().to_path_buf()],
            vars: vec![("DEVORA_TEST_VAR".to_string(), "isolated-ok".to_string())],
        };

        let output = run_project_command(project_dir.path(), "devora-fake-rt", &[env]).unwrap();
        assert!(output.success);
        assert_eq!(output.stdout.trim(), "isolated-ok");
        assert_eq!(std::env::var_os("PATH"), original_path);
        assert!(std::env::var_os("DEVORA_TEST_VAR").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn run_project_command_does_not_interpret_shell_metacharacters() {
        let project_dir = TempDir::new().unwrap();
        let sentinel = project_dir.path().join("pwned");
        let cmd = format!("echo ok; touch {}", sentinel.display());
        let output = run_project_command(project_dir.path(), &cmd, &[]).unwrap();
        assert!(output.success);
        assert!(!sentinel.exists(), "shell metacharacters must not execute");
        assert!(output.stdout.contains("ok;"));
    }
}
