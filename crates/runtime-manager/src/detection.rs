use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn executable_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

pub fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default()
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
}

pub fn find_in_path(executable: &str) -> Vec<PathBuf> {
    path_dirs()
        .into_iter()
        .map(|dir| dir.join(executable))
        .filter(|candidate| is_executable_file(candidate))
        .collect()
}

pub fn subdirectories(base: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(base) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs
}

pub fn dedupe_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for path in paths {
        let key = path.canonicalize().unwrap_or_else(|_| path.clone());
        if seen.insert(key) {
            unique.push(path);
        }
    }
    unique
}

/// Extract a `major.minor[.patch]` version from the first token that has one.
///
/// Handles outputs such as `v24.24.0`, `PHP 8.4.29 (cli)`,
/// `nginx version: nginx/1.31.11`, and `mysqld  Ver 8.4.3 for ...`.
pub fn parse_version(raw: &str) -> Option<String> {
    for token in raw.split_whitespace() {
        let candidate = token.rsplit('/').next().unwrap_or(token);
        let trimmed = candidate
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != 'v' && c != 'V');
        let candidate = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let clean: String = candidate
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let clean = clean.trim_end_matches('.').to_string();
        let mut parts = clean.split('.');
        let major = parts.next().unwrap_or("");
        let minor = parts.next().unwrap_or("");
        if !major.is_empty()
            && major.chars().all(|c| c.is_ascii_digit())
            && !minor.is_empty()
            && minor.chars().all(|c| c.is_ascii_digit())
        {
            return Some(clean);
        }
    }
    None
}

/// Installation root for a runtime executable: the parent of `bin/` when the
/// executable lives in a `bin` directory, otherwise the executable's parent.
pub fn install_dir_for(executable: &Path) -> Option<PathBuf> {
    let parent = executable.parent()?;
    if parent
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.eq_ignore_ascii_case("bin"))
        .unwrap_or(false)
    {
        parent
            .parent()
            .map(Path::to_path_buf)
            .or_else(|| Some(parent.to_path_buf()))
    } else {
        Some(parent.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_from_common_tool_outputs() {
        assert_eq!(parse_version("v24.24.0").as_deref(), Some("24.24.0"));
        assert_eq!(
            parse_version("PHP 8.4.29 (cli) (built: Dec 1 2026)").as_deref(),
            Some("8.4.29")
        );
        assert_eq!(
            parse_version("nginx version: nginx/1.31.11").as_deref(),
            Some("1.31.11")
        );
        assert_eq!(
            parse_version("mysqld  Ver 8.4.3 for macos14.0 on arm64").as_deref(),
            Some("8.4.3")
        );
        assert_eq!(
            parse_version("mariadbd  Ver 11.4.5-MariaDB, for osx10.20 (arm64)").as_deref(),
            Some("11.4.5")
        );
        assert_eq!(parse_version("not a version"), None);
    }

    #[test]
    fn install_dir_strips_bin_directory() {
        assert_eq!(
            install_dir_for(Path::new("/opt/node/bin/node")),
            Some(PathBuf::from("/opt/node"))
        );
        assert_eq!(
            install_dir_for(Path::new("/opt/php/php")),
            Some(PathBuf::from("/opt/php"))
        );
        #[cfg(windows)]
        assert_eq!(
            install_dir_for(Path::new("C:\\php\\php.exe")),
            Some(PathBuf::from("C:\\php"))
        );
    }
}
