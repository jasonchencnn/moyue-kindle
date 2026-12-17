// SPDX-License-Identifier: AGPL-3.0-or-later
//! Local file manager backend for viewing and deleting files on Kindle (`/mnt/us`)
//! and Kobo (`/mnt/onboard`).

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use aristotle_library::library::Library;

use crate::bookdelete;

/// Top-level system / firmware / reader directories that must not be deleted
/// from the local file manager to protect device stability.
const PROTECTED_TOP_DIRS: &[&str] = &[
    "system",
    "extensions",
    "koreader",
    ".kobo",
    ".adds",
    ".aristotle",
    "aristotle",
    "moyue",
];

/// A single directory or file entry inside the device storage root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalEntry {
    pub name: String,
    pub relative: String,
    pub is_dir: bool,
    pub size: u64,
    pub protected: bool,
}

/// Format a byte count into a compact human-readable label.
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Normalize and validate a relative path under `root`, rejecting `..` traversal
/// or absolute escapes.
fn resolve_under_root(root: &Path, rel: &str) -> io::Result<(PathBuf, PathBuf)> {
    let canon_root = fs::canonicalize(root)?;
    let mut clean_rel = PathBuf::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => clean_rel.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "invalid path traversal",
                ));
            }
        }
    }
    let joined = canon_root.join(&clean_rel);
    let canon_target = fs::canonicalize(&joined)?;
    if !canon_target.starts_with(&canon_root) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "path escapes storage root",
        ));
    }
    Ok((canon_root, canon_target))
}

/// Whether `rel` refers to a protected top-level system directory or any path inside one.
pub fn is_protected_relative(rel: &str) -> bool {
    let first = Path::new(rel).components().find_map(|c| match c {
        Component::Normal(part) => Some(part),
        _ => None,
    });
    let Some(first) = first else {
        return false;
    };
    let lower = first.to_string_lossy().to_ascii_lowercase();
    PROTECTED_TOP_DIRS.iter().any(|&p| p == lower)
}

/// Return the parent relative path (`""` for root or top-level entries).
pub fn parent_relative(rel: &str) -> String {
    let trimmed = rel.trim_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    match trimmed.rsplit_once('/') {
        Some((parent, _)) => parent.to_string(),
        None => String::new(),
    }
}

/// List all files and subdirectories under `root/rel`, sorted directories first
/// then case-insensitively by name.
pub fn list_dir(root: &Path, rel: &str) -> io::Result<Vec<LocalEntry>> {
    let (_, dir_path) = resolve_under_root(root, rel)?;
    let mut entries = Vec::new();
    let prefix = rel.trim_matches('/');
    for item in fs::read_dir(&dir_path)? {
        let Ok(item) = item else {
            continue;
        };
        let name = item.file_name().to_string_lossy().into_owned();
        if name == "." || name == ".." {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(item.path()) else {
            continue;
        };
        let is_dir = meta.is_dir();
        let size = if is_dir { 0 } else { meta.len() };
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let protected = is_protected_relative(&relative);
        entries.push(LocalEntry {
            name,
            relative,
            is_dir,
            size,
            protected,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// Build a concise human-readable detail string for a file entry.
pub fn describe_entry(root: &Path, entry: &LocalEntry, zh: bool) -> String {
    let full = root.join(&entry.relative);
    if zh {
        format!(
            "文件名：{}\n大小：{}\n路径：{}",
            entry.name,
            format_size(entry.size),
            full.display()
        )
    } else {
        format!(
            "Name: {}\nSize: {}\nPath: {}",
            entry.name,
            format_size(entry.size),
            full.display()
        )
    }
}

/// Permanently delete a local file or directory under `root`.
///
/// If the target file matches an indexed book in `lib`, uses [`bookdelete::delete`]
/// and removes it from the library index so covers and caches are also cleaned up.
pub fn delete_entry(
    root: &Path,
    rel: &str,
    lib: &mut Library,
    mobi_cache: &Path,
) -> io::Result<String> {
    let trimmed = rel.trim_matches('/');
    if trimmed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cannot delete storage root",
        ));
    }
    if is_protected_relative(trimmed) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "system directory is protected",
        ));
    }
    let canon_root = fs::canonicalize(root)?;
    let mut clean_rel = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(part) => clean_rel.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "invalid path traversal",
                ));
            }
        }
    }
    let joined = canon_root.join(&clean_rel);
    let sym_meta = fs::symlink_metadata(&joined)?;
    if sym_meta.file_type().is_symlink() {
        let name = joined
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| trimmed.to_string());
        fs::remove_file(&joined)?;
        return Ok(name);
    }

    let (_, canon_target) = resolve_under_root(root, trimmed)?;
    if canon_target == canon_root {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cannot delete storage root",
        ));
    }

    let name = canon_target
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| trimmed.to_string());

    if canon_target.is_dir() {
        // Collect indexed books inside this directory BEFORE removing it so canonicalize succeeds.
        let removed_recs: Vec<_> = lib
            .books()
            .iter()
            .filter(|rec| {
                lib.absolute_path(rec).is_some_and(|p| {
                    p.starts_with(&canon_target)
                        || fs::canonicalize(&p)
                            .map(|cp| cp.starts_with(&canon_target))
                            .unwrap_or(false)
                })
            })
            .cloned()
            .collect();
        for rec in &removed_recs {
            let _ = bookdelete::delete(lib, rec, mobi_cache);
            lib.remove_book(&rec.id);
        }
        if canon_target.exists() {
            fs::remove_dir_all(&canon_target)?;
        }
        return Ok(name);
    }

    // Check if the file is an indexed book in the library.
    let matched_book = lib
        .books()
        .iter()
        .find(|rec| {
            lib.absolute_path(rec)
                .and_then(|p| fs::canonicalize(p).ok())
                .is_some_and(|cp| cp == canon_target)
        })
        .cloned();
    if let Some(rec) = matched_book {
        let _ = bookdelete::delete(lib, &rec, mobi_cache);
        lib.remove_book(&rec.id);
        if canon_target.exists() {
            fs::remove_file(&canon_target)?;
        }
    } else {
        fs::remove_file(&canon_target)?;
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_protects_system_dirs() {
        let dir = std::env::temp_dir().join(format!("aristotle-fm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("system")).unwrap();
        fs::create_dir_all(dir.join("documents")).unwrap();
        fs::write(dir.join("notes.txt"), b"hello").unwrap();

        let entries = list_dir(&dir, "").unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_dir && entries[0].name == "documents" && !entries[0].protected);
        assert!(entries[1].is_dir && entries[1].name == "system" && entries[1].protected);
        assert!(!entries[2].is_dir && entries[2].name == "notes.txt" && entries[2].size == 5);
        assert!(list_dir(&dir, "../etc").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_sizes_and_parents() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2 KB");
        assert_eq!(format_size(2 * 1024 * 1024), "2.0 MB");
        assert_eq!(parent_relative(""), "");
        assert_eq!(parent_relative("documents"), "");
        assert_eq!(parent_relative("documents/sci-fi"), "documents");
    }
}
