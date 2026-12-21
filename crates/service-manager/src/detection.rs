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

pub fn source_hint_for(path: &Path, default: &str) -> String {
    let text = path.to_string_lossy();
    if text.contains("/Cellar/")
        || text.contains("/opt/homebrew/")
        || text.contains("/usr/local/opt/")
    {
        "Homebrew".to_string()
    } else if text.contains("Postgres.app") {
        "Postgres.app".to_string()
    } else if text.contains("/usr/lib/postgresql") {
        "System packages".to_string()
    } else if text.starts_with("/usr/bin/") || text.starts_with("/usr/local/bin/") {
        "System PATH".to_string()
    } else {
        default.to_string()
    }
}

/// Extract a `major.minor[.patch]` version from the first token that has one.
///
/// Handles outputs such as `nginx version: nginx/1.31.11`,
/// `mysqld  Ver 8.4.3 for ...`, and `mariadbd  Ver 11.4.5-MariaDB, ...`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_from_nginx_and_mysql_outputs() {
        assert_eq!(
            parse_version("nginx version: nginx/1.31.11").as_deref(),
            Some("1.31.11")
        );
        assert_eq!(
            parse_version("mysqld  Ver 8.4.3 for macos14.0 on arm64 (Homebrew)").as_deref(),
            Some("8.4.3")
        );
        assert_eq!(
            parse_version("mariadbd  Ver 13.1.2-MariaDB for osx10.21 on arm64 (Homebrew)")
                .as_deref(),
            Some("13.1.2")
        );
        assert_eq!(parse_version("no version here"), None);
    }
}
