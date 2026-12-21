//! Safe archive extraction for `.tar.gz` / `.tgz` and `.zip` files.
//!
//! Every entry path is validated before extraction: absolute paths, `..`
//! components, and links that resolve outside the destination are rejected
//! (Zip Slip / Tar Slip protection).

use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    TarGz,
    Zip,
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("unsupported archive format: {path}", path = path.display())]
    UnsupportedFormat { path: PathBuf },
    #[error("failed to open archive {path}: {source}", path = path.display())]
    Open {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid archive: {0}")]
    InvalidArchive(String),
    #[error("unsafe archive entry {entry:?}: {reason}")]
    UnsafeEntry { entry: String, reason: String },
    #[error("failed to create directory {path}: {source}", path = path.display())]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to extract to {path}: {source}", path = path.display())]
    Extract {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub fn detect_format(path: &Path) -> Option<ArchiveFormat> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Some(ArchiveFormat::TarGz)
    } else if name.ends_with(".zip") {
        Some(ArchiveFormat::Zip)
    } else {
        None
    }
}

/// Extract an archive into `dest`, choosing the format from the file name.
pub fn extract(archive_path: &Path, dest: &Path) -> Result<(), ArchiveError> {
    match detect_format(archive_path) {
        Some(ArchiveFormat::TarGz) => extract_tar_gz(archive_path, dest),
        Some(ArchiveFormat::Zip) => extract_zip(archive_path, dest),
        None => Err(ArchiveError::UnsupportedFormat {
            path: archive_path.to_path_buf(),
        }),
    }
}

pub fn extract_tar_gz(archive_path: &Path, dest: &Path) -> Result<(), ArchiveError> {
    fs::create_dir_all(dest).map_err(|source| ArchiveError::CreateDir {
        path: dest.to_path_buf(),
        source,
    })?;
    let file = File::open(archive_path).map_err(|source| ArchiveError::Open {
        path: archive_path.to_path_buf(),
        source,
    })?;
    let decoder = GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| ArchiveError::InvalidArchive(error.to_string()))?;

    for entry in entries {
        let mut entry = entry.map_err(|error| ArchiveError::InvalidArchive(error.to_string()))?;
        let entry_path = entry
            .path()
            .map_err(|error| ArchiveError::InvalidArchive(error.to_string()))?
            .into_owned();
        let cleaned = validate_relative_path(&entry_path)?;
        if cleaned.as_os_str().is_empty() {
            continue;
        }
        let display_path = entry_path.display().to_string();
        let entry_type = entry.header().entry_type();

        if entry_type.is_dir() {
            let target = dest.join(&cleaned);
            fs::create_dir_all(&target).map_err(|source| ArchiveError::CreateDir {
                path: target,
                source,
            })?;
            continue;
        }

        if entry_type.is_symlink() || entry_type.is_hard_link() {
            let link_name = entry
                .link_name()
                .map_err(|error| ArchiveError::InvalidArchive(error.to_string()))?
                .ok_or_else(|| ArchiveError::UnsafeEntry {
                    entry: display_path.clone(),
                    reason: "link entry has no target".to_string(),
                })?;
            validate_link_target(&entry_path, &link_name, entry_type.is_symlink())?;
        } else if !entry_type.is_file() {
            return Err(ArchiveError::UnsafeEntry {
                entry: display_path,
                reason: format!("unsupported tar entry type {entry_type:?}"),
            });
        }

        let unpacked = entry
            .unpack_in(dest)
            .map_err(|source| ArchiveError::Extract {
                path: dest.join(&cleaned),
                source,
            })?;
        if !unpacked {
            return Err(ArchiveError::UnsafeEntry {
                entry: display_path,
                reason: "tar entry would be extracted outside the destination".to_string(),
            });
        }
    }

    Ok(())
}

pub fn extract_zip(archive_path: &Path, dest: &Path) -> Result<(), ArchiveError> {
    fs::create_dir_all(dest).map_err(|source| ArchiveError::CreateDir {
        path: dest.to_path_buf(),
        source,
    })?;
    let file = File::open(archive_path).map_err(|source| ArchiveError::Open {
        path: archive_path.to_path_buf(),
        source,
    })?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| ArchiveError::InvalidArchive(error.to_string()))?;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| ArchiveError::InvalidArchive(error.to_string()))?;
        let raw_name = entry.name().to_string();
        let cleaned = validate_relative_path(Path::new(&raw_name))?;
        if cleaned.as_os_str().is_empty() {
            continue;
        }

        if let Some(mode) = entry.unix_mode() {
            let file_type = mode & 0o170000;
            if file_type == 0o120000 {
                return Err(ArchiveError::UnsafeEntry {
                    entry: raw_name,
                    reason: "symlink entries are not allowed in zip archives".to_string(),
                });
            }
        }

        let target = dest.join(&cleaned);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|source| ArchiveError::CreateDir {
                path: target,
                source,
            })?;
            continue;
        }

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|source| ArchiveError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut output = File::create(&target).map_err(|source| ArchiveError::Extract {
            path: target.clone(),
            source,
        })?;
        std::io::copy(&mut entry, &mut output).map_err(|source| ArchiveError::Extract {
            path: target.clone(),
            source,
        })?;

        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let permissions = fs::Permissions::from_mode(mode & 0o777);
            fs::set_permissions(&target, permissions).map_err(|source| ArchiveError::Extract {
                path: target,
                source,
            })?;
        }
    }

    Ok(())
}

/// Validate an archive entry path and return a normalized relative path.
fn validate_relative_path(path: &Path) -> Result<PathBuf, ArchiveError> {
    let display = path.display().to_string();
    if path.as_os_str().is_empty() {
        return Err(ArchiveError::UnsafeEntry {
            entry: display,
            reason: "empty entry path".to_string(),
        });
    }
    if path.is_absolute() {
        return Err(ArchiveError::UnsafeEntry {
            entry: display,
            reason: "absolute paths are not allowed".to_string(),
        });
    }
    let mut cleaned = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => cleaned.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(ArchiveError::UnsafeEntry {
                    entry: display,
                    reason: "parent directory component '..' is not allowed".to_string(),
                });
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(ArchiveError::UnsafeEntry {
                    entry: display,
                    reason: "absolute paths are not allowed".to_string(),
                });
            }
        }
    }
    Ok(cleaned)
}

fn validate_link_target(
    entry_path: &Path,
    link_target: &Path,
    is_symlink: bool,
) -> Result<(), ArchiveError> {
    let entry_display = entry_path.display().to_string();
    if link_target.is_absolute() {
        return Err(ArchiveError::UnsafeEntry {
            entry: entry_display,
            reason: format!("link target {} is absolute", link_target.display()),
        });
    }

    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    if is_symlink {
        if let Some(parent) = entry_path.parent() {
            for component in parent.components() {
                if let Component::Normal(part) = component {
                    stack.push(part.to_os_string());
                }
            }
        }
    }

    for component in link_target.components() {
        match component {
            Component::Normal(part) => stack.push(part.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(ArchiveError::UnsafeEntry {
                        entry: entry_display,
                        reason: format!(
                            "link target {} escapes the destination directory",
                            link_target.display()
                        ),
                    });
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(ArchiveError::UnsafeEntry {
                    entry: entry_display,
                    reason: format!("link target {} is absolute", link_target.display()),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn write_tar_gz(path: &Path, build: impl FnOnce(&mut tar::Builder<&mut Vec<u8>>)) {
        let mut buffer = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut buffer);
            build(&mut builder);
            builder.finish().unwrap();
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&buffer).unwrap();
        let compressed = encoder.finish().unwrap();
        fs::write(path, compressed).unwrap();
    }

    fn gnu_header(name: &str, entry_type: tar::EntryType, size: u64, mode: u32) -> tar::Header {
        let mut header = tar::Header::new_gnu();
        {
            let gnu = header.as_gnu_mut().unwrap();
            let bytes = name.as_bytes();
            gnu.name[..bytes.len()].copy_from_slice(bytes);
        }
        header.set_entry_type(entry_type);
        header.set_size(size);
        header.set_mode(mode);
        header.set_cksum();
        header
    }

    #[test]
    fn extracts_safe_tar_gz_and_preserves_executable_mode() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("safe.tar.gz");
        write_tar_gz(&archive, |builder| {
            let header = gnu_header("bin/tool", tar::EntryType::Regular, 5, 0o755);
            builder.append(&header, &b"hello"[..]).unwrap();
        });

        let dest = temp.path().join("out");
        extract(&archive, &dest).unwrap();
        let extracted = dest.join("bin/tool");
        assert_eq!(fs::read(&extracted).unwrap(), b"hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&extracted).unwrap().permissions().mode();
            assert_ne!(mode & 0o111, 0, "executable bit should be preserved");
        }
    }

    #[test]
    fn rejects_tar_gz_path_traversal() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("evil.tar.gz");
        write_tar_gz(&archive, |builder| {
            let header = gnu_header("../evil.txt", tar::EntryType::Regular, 5, 0o644);
            builder.append(&header, &b"evil!"[..]).unwrap();
        });

        let dest = temp.path().join("root").join("extract");
        let error = extract(&archive, &dest).unwrap_err();
        assert!(matches!(error, ArchiveError::UnsafeEntry { .. }));
        assert!(!temp.path().join("root/evil.txt").exists());
        assert!(!dest.join("../evil.txt").exists());
    }

    #[test]
    fn rejects_tar_gz_absolute_path() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("abs.tar.gz");
        write_tar_gz(&archive, |builder| {
            let header = gnu_header("/tmp/devora-evil.txt", tar::EntryType::Regular, 5, 0o644);
            builder.append(&header, &b"evil!"[..]).unwrap();
        });

        let dest = temp.path().join("extract");
        let error = extract(&archive, &dest).unwrap_err();
        assert!(matches!(error, ArchiveError::UnsafeEntry { .. }));
        assert!(!Path::new("/tmp/devora-evil.txt").exists());
    }

    #[test]
    fn rejects_tar_gz_symlink_escaping_destination() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("link.tar.gz");
        write_tar_gz(&archive, |builder| {
            let mut header = gnu_header("link", tar::EntryType::Symlink, 0, 0o777);
            {
                let gnu = header.as_gnu_mut().unwrap();
                let target = b"../../outside";
                gnu.linkname[..target.len()].copy_from_slice(target);
            }
            header.set_cksum();
            builder.append(&header, &[][..]).unwrap();
        });

        let dest = temp.path().join("root").join("extract");
        let error = extract(&archive, &dest).unwrap_err();
        assert!(matches!(error, ArchiveError::UnsafeEntry { .. }));
    }

    #[test]
    fn rejects_zip_path_traversal() {
        let temp = tempfile::tempdir().unwrap();
        let archive_path = temp.path().join("evil.zip");
        {
            let file = File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            writer.start_file("../evil.txt", options).unwrap();
            writer.write_all(b"evil!").unwrap();
            writer.finish().unwrap();
        }

        let dest = temp.path().join("root").join("extract");
        let error = extract(&archive_path, &dest).unwrap_err();
        assert!(matches!(error, ArchiveError::UnsafeEntry { .. }));
        assert!(!temp.path().join("root/evil.txt").exists());
    }

    #[test]
    fn rejects_zip_absolute_path() {
        let temp = tempfile::tempdir().unwrap();
        let archive_path = temp.path().join("abs.zip");
        {
            let file = File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            writer
                .start_file("/tmp/devora-evil-zip.txt", options)
                .unwrap();
            writer.write_all(b"evil!").unwrap();
            writer.finish().unwrap();
        }

        let dest = temp.path().join("extract");
        let error = extract(&archive_path, &dest).unwrap_err();
        assert!(matches!(error, ArchiveError::UnsafeEntry { .. }));
        assert!(!Path::new("/tmp/devora-evil-zip.txt").exists());
    }

    #[test]
    fn extracts_safe_zip() {
        let temp = tempfile::tempdir().unwrap();
        let archive_path = temp.path().join("safe.zip");
        {
            let file = File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            writer.add_directory("nested", options).unwrap();
            writer.start_file("nested/tool.exe", options).unwrap();
            writer.write_all(b"binary").unwrap();
            writer.finish().unwrap();
        }

        let dest = temp.path().join("out");
        extract(&archive_path, &dest).unwrap();
        assert_eq!(fs::read(dest.join("nested/tool.exe")).unwrap(), b"binary");
    }

    #[test]
    fn detects_format_by_extension() {
        assert_eq!(
            detect_format(Path::new("/tmp/a.tar.gz")),
            Some(ArchiveFormat::TarGz)
        );
        assert_eq!(
            detect_format(Path::new("/tmp/a.tgz")),
            Some(ArchiveFormat::TarGz)
        );
        assert_eq!(
            detect_format(Path::new("/tmp/a.zip")),
            Some(ArchiveFormat::Zip)
        );
        assert_eq!(detect_format(Path::new("/tmp/a.bin")), None);
    }
}
