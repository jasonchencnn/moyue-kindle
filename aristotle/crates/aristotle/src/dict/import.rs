// SPDX-License-Identifier: AGPL-3.0-or-later
//! Finding StarDict dictionaries on the device and moving or copying
//! complete ones into the dictionaries folder.
//!
//! A dictionary is a set of files that share a name: `stem.ifo` (the
//! description), `stem.idx` (the index), `stem.dict` or `stem.dict.dz` (the
//! articles) and, optionally, `stem.syn` (inflected forms). Half a set is
//! useless, so a folder is only offered for import when all of them are
//! there and the `.ifo` reads as StarDict.
//!
//! The safety model is [`crate::fonts`]': the destination is resolved
//! through the file system (so a symlink cannot lead out of the store),
//! hidden folders and the store's own system folders are refused, and every
//! file is written to a `.part` file, flushed, synced, read back and
//! compared byte for byte before it is renamed into place. A set that fails
//! half way is removed again; the source files are never touched before the
//! whole set is in the destination.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use aristotle_i18n::{tr, Msg};

use super::stardict::{Info, Paths};

/// Where the stock reader and KOReader look for the reader's dictionaries.
pub const DEFAULT_DIR: &str = "/mnt/us/dictionaries";

/// The first line of every StarDict `.ifo` file.
const IFO_HEADER: &str = "StarDict's dict ifo file";

/// Whether a top-level store folder should be skipped when browsing or
/// scanning for dictionaries. Unlike book scanning, the root
/// `dictionaries` and `koreader` folders are always allowed: that is where
/// dictionaries live.
pub fn excluded_dict_store_folder(name: &str) -> bool {
    if name.eq_ignore_ascii_case("dictionaries") || name.eq_ignore_ascii_case("koreader") {
        return false;
    }
    aristotle_library::library::excluded_store_folder(name)
}

/// Resolves a designated dictionaries folder under `root`, allowing
/// `/mnt/us/dictionaries` while still blocking symlinks escaping `root`,
/// hidden segments, and system folders.
pub fn resolve_dicts_destination(root: &Path, destination: &Path) -> io::Result<PathBuf> {
    if !destination.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "dictionaries folder must be absolute",
        ));
    }
    let root = fs::canonicalize(root)?;
    // The last folders may not exist yet: resolve the longest existing
    // ancestor and join the rest back on.
    let mut existing = destination.to_path_buf();
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let resolved = loop {
        match fs::canonicalize(&existing) {
            Ok(path) => {
                break missing
                    .iter()
                    .rev()
                    .fold(path, |path, part| path.join(part));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                match (existing.file_name(), existing.parent()) {
                    (Some(name), Some(parent)) if parent != existing => {
                        missing.push(name.to_os_string());
                        existing = parent.to_path_buf();
                    }
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "dictionaries folder cannot be resolved",
                        ));
                    }
                }
            }
            Err(e) => return Err(e),
        }
    };
    if !resolved.starts_with(&root) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "dictionaries folder must be inside the scan root",
        ));
    }
    let relative = resolved.strip_prefix(&root).unwrap_or(Path::new(""));
    for part in relative.components() {
        if let Component::Normal(name) = part {
            if name.to_string_lossy().starts_with('.') {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "dictionaries folder cannot be hidden",
                ));
            }
        }
    }
    if root == Path::new(aristotle_library::library::KINDLE_STORE) {
        if let Some(Component::Normal(first)) = relative.components().next() {
            if excluded_dict_store_folder(&first.to_string_lossy()) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "dictionaries folder cannot be a system folder",
                ));
            }
        }
    }
    Ok(resolved)
}

/// How a discovered dictionary would fare in the dictionaries folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DictEffectStatus {
    /// Complete, and already inside the dictionaries folder (or another
    /// folder the app loads dictionaries from).
    Effective,
    /// Complete, outside the dictionaries folder: ready to be moved.
    ValidPendingMigration,
    /// The `.ifo` is not StarDict, or the `.idx` / `.dict(.dz)` is missing.
    Incomplete,
}

impl DictEffectStatus {
    /// Whether this dictionary can be moved into the dictionaries folder.
    pub fn migratable(self) -> bool {
        matches!(self, DictEffectStatus::ValidPendingMigration)
    }

    /// Short localized status label for the scan review list.
    pub fn label(self) -> &'static str {
        match self {
            DictEffectStatus::Effective => tr(Msg::DictStatusEffective),
            DictEffectStatus::ValidPendingMigration => tr(Msg::DictStatusPending),
            DictEffectStatus::Incomplete => tr(Msg::DictStatusIncomplete),
        }
    }
}

/// A StarDict dictionary discovered during a dictionary scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredDict {
    /// The `.ifo` path relative to the scan root.
    pub path: String,
    /// Display title: the `.ifo`'s `bookname`, else the file stem.
    pub title: String,
    /// Format name, `StarDict`.
    pub format: String,
    /// Whether the `.ifo` already lives inside the dictionaries folder.
    pub in_destination: bool,
    /// Whether the dictionary is effective, ready to move, or incomplete.
    pub status: DictEffectStatus,
}

/// Whether `text` is a StarDict `.ifo`: its first line names the format.
fn is_stardict_ifo(text: &str) -> bool {
    text.lines()
        .next()
        .is_some_and(|line| line.trim() == IFO_HEADER)
}

/// The title and status of the dictionary at `ifo`.
fn inspect(ifo: &Path, in_destination: bool) -> (String, DictEffectStatus) {
    let stem = ifo
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Ok(text) = fs::read_to_string(ifo) else {
        return (stem, DictEffectStatus::Incomplete);
    };
    let info = Info::parse(&text);
    let title = if info.bookname.trim().is_empty() {
        stem
    } else {
        info.bookname
    };
    let complete = is_stardict_ifo(&text) && Paths::from_ifo(ifo).is_some();
    let status = match (complete, in_destination) {
        (false, _) => DictEffectStatus::Incomplete,
        (true, true) => DictEffectStatus::Effective,
        (true, false) => DictEffectStatus::ValidPendingMigration,
    };
    (title, status)
}

/// Walks `sources` (or the whole `root` when `sources` is empty) for `.ifo`
/// files and reports each as effective, ready to move, or incomplete.
///
/// Hidden folders, `*.sdr` folders, loops and the store's own system folders
/// are skipped; the dictionaries folder is always walked, so a whole-store
/// scan shows what is already installed.
pub fn discover_dicts_in_sources(
    root: &Path,
    sources: &[PathBuf],
    destination: &Path,
) -> Vec<DiscoveredDict> {
    let Ok(canonical_root) = fs::canonicalize(root) else {
        return Vec::new();
    };
    let destination = fs::canonicalize(destination).unwrap_or_else(|_| destination.to_path_buf());
    let destination_rel = crate::scan_scope::relative_path(&canonical_root, &destination);
    let in_destination = |rel: &str| {
        !destination_rel.is_empty()
            && (rel == destination_rel
                || rel
                    .strip_prefix(&destination_rel)
                    .is_some_and(|rest| rest.starts_with('/')))
    };

    let mut roots: Vec<PathBuf> = if sources.is_empty() {
        vec![canonical_root.clone()]
    } else {
        sources
            .iter()
            .filter_map(|path| fs::canonicalize(path).ok())
            .filter(|path| path.starts_with(&canonical_root))
            .collect()
    };
    // A whole-store scan always covers the dictionaries folder, even when it
    // is reached through a link that the walk below would not follow.
    if sources.is_empty()
        && destination.is_dir()
        && !roots.iter().any(|r| destination.starts_with(r))
    {
        roots.push(destination);
    }

    let mut found_paths = Vec::new();
    let mut visited_dirs = std::collections::HashSet::new();
    let is_kindle_store = canonical_root == Path::new(aristotle_library::library::KINDLE_STORE);
    for start in roots {
        collect_dict_files(
            &canonical_root,
            &start,
            is_kindle_store,
            &mut visited_dirs,
            &mut found_paths,
        );
    }
    found_paths.sort();
    found_paths.dedup();

    let mut out = Vec::new();
    for path in found_paths {
        let rel = crate::scan_scope::relative_path(&canonical_root, &path);
        if rel.is_empty() {
            continue;
        }
        let in_dest = in_destination(&rel);
        let (title, status) = inspect(&path, in_dest);
        out.push(DiscoveredDict {
            path: rel,
            title,
            format: "StarDict".to_string(),
            in_destination: in_dest,
            status,
        });
    }
    out
}

fn collect_dict_files(
    root: &Path,
    dir: &Path,
    is_kindle_store: bool,
    visited: &mut std::collections::HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) {
    let Ok(canon) = fs::canonicalize(dir) else {
        return;
    };
    if !canon.starts_with(root) || !visited.insert(canon.clone()) {
        return;
    }
    let Ok(entries) = fs::read_dir(&canon) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if name_str.to_lowercase().ends_with(".sdr") {
                continue;
            }
            if is_kindle_store && canon == root && excluded_dict_store_folder(&name_str) {
                continue;
            }
            collect_dict_files(root, &path, is_kindle_store, visited, out);
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ifo"))
        {
            out.push(path);
        }
    }
}

/// Safely moves one dictionary (`ifo_relative` under `root`) into
/// `destination`, removing the originals only after the whole set was
/// written and verified. Returns the `.ifo` in the destination.
pub fn migrate_dict(root: &Path, ifo_relative: &str, destination: &Path) -> io::Result<PathBuf> {
    transfer_dict(root, ifo_relative, destination, false)
}

/// Safely copies one dictionary (`ifo_relative` under `root`) into
/// `destination`, keeping the original files intact. Returns the `.ifo` in
/// the destination.
pub fn copy_dict(root: &Path, ifo_relative: &str, destination: &Path) -> io::Result<PathBuf> {
    transfer_dict(root, ifo_relative, destination, true)
}

/// The files of one StarDict set, the `.ifo` first.
///
/// Every file has to resolve to a plain file inside `root`: a `.idx` or
/// `.dict` that is a link out of the store is refused, so a scan cannot
/// import (or delete) what lives outside the folders it is allowed in.
fn suite_files(ifo: &Path, root: &Path) -> io::Result<Vec<PathBuf>> {
    let text = fs::read_to_string(ifo)?;
    if !is_stardict_ifo(&text) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a StarDict .ifo file",
        ));
    }
    let paths = Paths::from_ifo(ifo).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "incomplete StarDict dictionary")
    })?;
    let mut files = vec![paths.ifo.clone(), paths.idx.clone(), paths.dict.clone()];
    if let Some(syn) = paths.syn.clone() {
        files.push(syn);
    }
    for file in &files {
        let resolved = fs::canonicalize(file)?;
        if !resolved.starts_with(root) || !resolved.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "dictionary file is outside the scan root",
            ));
        }
    }
    Ok(files)
}

/// Whether two files hold the same bytes.
fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    let (Ok(meta_a), Ok(meta_b)) = (fs::metadata(a), fs::metadata(b)) else {
        return Ok(false);
    };
    if meta_a.len() != meta_b.len() {
        return Ok(false);
    }
    let mut file_a = File::open(a)?;
    let mut file_b = File::open(b)?;
    let mut buf_a = [0u8; 64 * 1024];
    let mut buf_b = [0u8; 64 * 1024];
    loop {
        let read_a = file_a.read(&mut buf_a)?;
        let read_b = file_b.read(&mut buf_b)?;
        if read_a != read_b || buf_a[..read_a] != buf_b[..read_b] {
            return Ok(false);
        }
        if read_a == 0 {
            return Ok(true);
        }
    }
}

/// Syncs a folder so the renames in it are on the medium. Best effort, the
/// way [`crate::fonts`] does it: a file system that cannot sync a folder
/// still has the files.
fn sync_dir(dir: &Path) {
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
}

/// Whether `dir` holds exactly the `files` byte for byte, under their own
/// names.
fn suite_matches(dir: &Path, files: &[PathBuf]) -> bool {
    let Some(ifo_name) = files.first().and_then(|file| file.file_name()) else {
        return false;
    };
    let ifo = dir.join(ifo_name);
    if !fs::symlink_metadata(&ifo).is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    let Ok(installed) = suite_files(&ifo, dir) else {
        return false;
    };
    // The files must stand on their own before a move may delete the source.
    files.len() == installed.len()
        && files.iter().zip(&installed).all(|(source, target)| {
            source.file_name() == target.file_name()
                && fs::symlink_metadata(target).is_ok_and(|meta| meta.is_file())
                && same_bytes(source, target).unwrap_or(false)
        })
}

/// Copies one file into `temp` and verifies it byte for byte.
fn copy_verified(source: &Path, temp: &Path) -> io::Result<()> {
    let mut from = File::open(source)?;
    let mut to = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(temp)?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        to.write_all(&buf[..n])?;
    }
    to.flush()?;
    to.sync_all()?;
    drop(to);
    if !same_bytes(source, temp)? {
        return Err(io::Error::other("dictionary copy verification failed"));
    }
    Ok(())
}

/// Writes the whole set into a fresh `dir`, or leaves nothing behind.
fn place_suite(dir: &Path, files: &[PathBuf]) -> io::Result<PathBuf> {
    // The caller saw the folder is not there; anything that appears now
    // (another import, a dangling link) is a conflict, not a folder to
    // write into.
    fs::create_dir(dir)?;
    let mut placed: Vec<PathBuf> = Vec::new();
    let mut temps: Vec<PathBuf> = Vec::new();
    let mut written = || -> io::Result<()> {
        for source in files {
            let name = source.file_name().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "dictionary file has no name")
            })?;
            let target = dir.join(name);
            let temp = dir.join(format!(".{}.part", name.to_string_lossy()));
            temps.push(temp.clone());
            copy_verified(source, &temp)?;
            fs::rename(&temp, &target)?;
            let _ = temps.pop();
            placed.push(target);
        }
        sync_dir(dir);
        Ok(())
    };
    if let Err(e) = written() {
        for temp in &temps {
            let _ = fs::remove_file(temp);
        }
        for target in &placed {
            let _ = fs::remove_file(target);
        }
        let _ = fs::remove_dir(dir);
        return Err(e);
    }
    let Some(ifo) = files.first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "dictionary has no files",
        ));
    };
    let name = ifo.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "dictionary file has no name")
    })?;
    Ok(dir.join(name))
}

fn transfer_dict(
    root: &Path,
    ifo_relative: &str,
    destination: &Path,
    keep_original: bool,
) -> io::Result<PathBuf> {
    let canon_root = fs::canonicalize(root)?;
    let source = canon_root.join(ifo_relative);
    let canon_source = fs::canonicalize(&source)?;
    if !canon_source.starts_with(&canon_root) || !canon_source.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "dictionary source is outside the scan root",
        ));
    }
    let files = suite_files(&canon_source, &canon_root)?;
    let destination = resolve_dicts_destination(&canon_root, destination)?;
    fs::create_dir_all(&destination)?;
    let canon_destination = fs::canonicalize(&destination)?;
    if canon_source.starts_with(&canon_destination) {
        // Already inside the dictionaries folder, at any depth: the service
        // loads it from there. Nothing may be copied over it or removed,
        // and no numbered duplicate may be made of it.
        return Ok(canon_source);
    }
    let ifo_name = canon_source.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "dictionary has no file name")
    })?;
    let stem = canon_source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "dictionary has no file name")
        })?;

    let mut attempt = 0usize;
    let target = loop {
        let name = if attempt == 0 {
            stem.clone()
        } else {
            format!("{stem} ({})", attempt + 1)
        };
        let candidate = canon_destination.join(&name);
        // `symlink_metadata` sees a dangling link too, which must not be
        // followed out of the dictionaries folder.
        let existing = fs::symlink_metadata(&candidate);
        if existing.is_err() {
            break place_suite(&candidate, &files)?;
        }
        let is_own_folder = existing
            .as_ref()
            .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink());
        // The same set, already imported: reuse it instead of stacking
        // `(2)`, `(3)` copies of identical files.
        if is_own_folder && suite_matches(&candidate, &files) {
            break candidate.join(ifo_name);
        }
        attempt += 1;
        if attempt > 9999 {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "no free folder in the dictionaries destination",
            ));
        }
    };

    if !keep_original {
        for file in &files {
            fs::remove_file(file)?;
        }
        if let Some(parent) = canon_source.parent() {
            sync_dir(parent);
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("aristotle-dict-import-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    /// Writes a StarDict set named `stem` into `dir`: the `.ifo` always, and
    /// the other files the caller names.
    fn write_suite(dir: &Path, stem: &str, bookname: &str, extras: &[&str]) {
        fs::create_dir_all(dir).unwrap();
        let ifo = dir.join(format!("{stem}.ifo"));
        fs::write(
            &ifo,
            format!(
                "StarDict's dict ifo file\nversion=3.0.0\nbookname={bookname}\nwordcount=2\nidxoffsetbits=32\nsametypesequence=m\n"
            ),
        )
        .unwrap();
        for extra in extras {
            fs::write(
                dir.join(format!("{stem}{extra}")),
                format!("{stem}{extra}").as_bytes(),
            )
            .unwrap();
        }
    }

    fn names(found: &[DiscoveredDict]) -> Vec<(String, String)> {
        found
            .iter()
            .map(|d| (d.path.clone(), d.title.clone()))
            .collect()
    }

    #[test]
    fn hidden_and_sdr_folders_are_skipped() {
        let root = temp_root("skipped");
        let destination = root.join("dictionaries");
        write_suite(
            &root.join("inbox").join(".hidden"),
            "hidden",
            "Hidden",
            &[".idx", ".dict"],
        );
        write_suite(
            &root.join("inbox").join("book.sdr"),
            "sdr",
            "Sidecar",
            &[".idx", ".dict"],
        );
        write_suite(&root.join("inbox"), "shown", "Shown", &[".idx", ".dict"]);
        let found = discover_dicts_in_sources(&root, &[root.join("inbox")], &destination);
        let paths: Vec<&str> = found.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["inbox/shown.ifo"]);
    }

    #[test]
    #[cfg(unix)]
    fn a_link_loop_is_walked_once() {
        let root = temp_root("loop");
        let destination = root.join("dictionaries");
        write_suite(&root.join("inbox"), "grc-pl", "Greek", &[".idx", ".dict"]);
        std::os::unix::fs::symlink(root.join("inbox"), root.join("inbox/loop")).unwrap();
        let found = discover_dicts_in_sources(&root, &[root.join("inbox")], &destination);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, "inbox/grc-pl.ifo");
    }

    #[test]
    #[cfg(unix)]
    fn a_link_in_the_destination_is_not_followed() {
        let root = temp_root("link-destination");
        let destination = root.join("dictionaries");
        write_suite(&root.join("a"), "grc-pl", "Greek", &[".idx", ".dict"]);
        fs::create_dir_all(&destination).unwrap();
        // A link where the set would go: not a folder of ours, so the new
        // set is numbered beside it instead of written through the link.
        std::os::unix::fs::symlink(root.join("elsewhere"), destination.join("grc-pl")).unwrap();
        let imported = copy_dict(&root, "a/grc-pl.ifo", &destination).unwrap();
        assert_eq!(imported, destination.join("grc-pl (2)").join("grc-pl.ifo"));
        assert!(!root.join("elsewhere").exists());
    }

    #[test]
    fn complete_sets_are_pending_outside_and_effective_inside() {
        let root = temp_root("pending-effective");
        let destination = root.join("dictionaries");
        write_suite(
            &root.join("inbox"),
            "grc-pl",
            "Ancient Greek–Polish",
            &[".idx", ".dict.dz", ".syn"],
        );
        write_suite(
            &root.join("inbox"),
            "la-pl",
            "Latin–Polish",
            &[".idx", ".dict"],
        );
        let found = discover_dicts_in_sources(&root, &[root.join("inbox")], &destination);
        assert_eq!(
            names(&found),
            [
                (
                    "inbox/grc-pl.ifo".to_string(),
                    "Ancient Greek–Polish".into()
                ),
                ("inbox/la-pl.ifo".to_string(), "Latin–Polish".into()),
            ]
        );
        for dict in &found {
            assert_eq!(dict.format, "StarDict");
            assert!(!dict.in_destination);
            assert_eq!(dict.status, DictEffectStatus::ValidPendingMigration);
            assert!(dict.status.migratable());
        }

        // Once the sets are inside the dictionaries folder they are
        // effective, not pending.
        for stem in ["grc-pl", "la-pl"] {
            let from = root.join("inbox");
            let to = destination.join(stem);
            fs::create_dir_all(&to).unwrap();
            for entry in fs::read_dir(&from).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with(stem) {
                    fs::rename(entry.path(), to.join(&name)).unwrap();
                }
            }
        }
        let found = discover_dicts_in_sources(&root, &[], &destination);
        assert_eq!(found.len(), 2);
        for dict in &found {
            assert!(dict.in_destination, "{}", dict.path);
            assert_eq!(dict.status, DictEffectStatus::Effective);
            assert!(!dict.status.migratable());
        }
    }

    #[test]
    fn an_incomplete_set_is_not_migratable() {
        let root = temp_root("incomplete");
        let destination = root.join("dictionaries");
        write_suite(&root.join("inbox"), "no-idx", "No index", &[".dict"]);
        write_suite(&root.join("inbox"), "no-dict", "No articles", &[".idx"]);
        write_suite(&root.join("inbox"), "complete", "Whole", &[".idx", ".dict"]);
        let found = discover_dicts_in_sources(&root, &[root.join("inbox")], &destination);
        let by_stem: Vec<(&str, DictEffectStatus)> =
            found.iter().map(|d| (d.path.as_str(), d.status)).collect();
        assert_eq!(
            by_stem,
            [
                (
                    "inbox/complete.ifo",
                    DictEffectStatus::ValidPendingMigration
                ),
                ("inbox/no-dict.ifo", DictEffectStatus::Incomplete),
                ("inbox/no-idx.ifo", DictEffectStatus::Incomplete),
            ]
        );
        for dict in found.iter().filter(|d| d.path != "inbox/complete.ifo") {
            assert!(!dict.status.migratable());
        }
        aristotle_i18n::with_language("en", || {
            assert_eq!(found[1].status.label(), "Incomplete");
        });
        assert_eq!(found[1].title, "No articles");
    }

    #[test]
    fn a_file_that_is_not_stardict_is_incomplete() {
        let root = temp_root("not-stardict");
        let destination = root.join("dictionaries");
        let dir = root.join("inbox");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("junk.ifo"), b"not a dictionary\n").unwrap();
        fs::write(dir.join("junk.idx"), b"idx").unwrap();
        fs::write(dir.join("junk.dict"), b"dict").unwrap();
        let found = discover_dicts_in_sources(&root, &[dir], &destination);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "junk");
        assert_eq!(found[0].status, DictEffectStatus::Incomplete);
    }

    #[test]
    fn the_dictionaries_folder_accepts_only_paths_inside_the_root() {
        let root = temp_root("destination");
        let outside = temp_root("destination-outside");
        fs::create_dir_all(root.join("dictionaries")).unwrap();
        let ok = resolve_dicts_destination(&root, &root.join("dictionaries")).unwrap();
        assert_eq!(ok, fs::canonicalize(root.join("dictionaries")).unwrap());
        // A folder that does not exist yet is fine: an import creates it.
        let future = resolve_dicts_destination(&root, &root.join("dicts").join("mine")).unwrap();
        assert_eq!(future, root.join("dicts").join("mine"));
        assert!(resolve_dicts_destination(&root, Path::new("dictionaries")).is_err());
        assert!(resolve_dicts_destination(&root, &outside).is_err());
        assert!(resolve_dicts_destination(&root, &root.join(".hidden")).is_err());
        assert!(resolve_dicts_destination(&root, &root.join("documents").join(".keys")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
            assert!(resolve_dicts_destination(&root, &root.join("escape")).is_err());
        }
    }

    #[test]
    fn the_store_allows_dictionaries_and_koreader_only() {
        for allowed in ["dictionaries", "koreader", "Dictionaries"] {
            assert!(!excluded_dict_store_folder(allowed), "{allowed}");
        }
        for blocked in ["system", "aristotle", "fonts", "dict", "extensions"] {
            assert!(excluded_dict_store_folder(blocked), "{blocked}");
        }
    }

    #[test]
    fn copy_keeps_the_source_and_move_removes_it() {
        let root = temp_root("copy-move");
        let destination = root.join("dictionaries");
        write_suite(
            &root.join("inbox"),
            "grc-pl",
            "Greek",
            &[".idx", ".dict.dz", ".syn"],
        );
        let copied = copy_dict(&root, "inbox/grc-pl.ifo", &destination).unwrap();
        assert_eq!(copied, destination.join("grc-pl").join("grc-pl.ifo"));
        for name in ["grc-pl.ifo", "grc-pl.idx", "grc-pl.dict.dz", "grc-pl.syn"] {
            assert!(root.join("inbox").join(name).is_file(), "copy keeps {name}");
            assert!(destination.join("grc-pl").join(name).is_file());
            assert_eq!(
                fs::read(destination.join("grc-pl").join(name)).unwrap(),
                fs::read(root.join("inbox").join(name)).unwrap()
            );
        }

        let moved = migrate_dict(&root, "inbox/grc-pl.ifo", &destination).unwrap();
        // The same set is already there: the move reuses it and drops the
        // originals.
        assert_eq!(moved, destination.join("grc-pl").join("grc-pl.ifo"));
        assert!(!root.join("inbox").join("grc-pl.ifo").exists());
        assert!(!root.join("inbox").join("grc-pl.idx").exists());
        assert!(!root.join("inbox").join("grc-pl.dict.dz").exists());
        assert!(!root.join("inbox").join("grc-pl.syn").exists());
    }

    #[test]
    fn moving_a_new_set_writes_every_file() {
        let root = temp_root("move-new");
        let destination = root.join("dictionaries");
        write_suite(&root.join("inbox"), "la-pl", "Latin", &[".idx", ".dict"]);
        let moved = migrate_dict(&root, "inbox/la-pl.ifo", &destination).unwrap();
        assert_eq!(moved, destination.join("la-pl").join("la-pl.ifo"));
        for name in ["la-pl.ifo", "la-pl.idx", "la-pl.dict"] {
            assert!(destination.join("la-pl").join(name).is_file(), "{name}");
            assert!(!root.join("inbox").join(name).exists(), "{name}");
        }
        assert!(!root.join("inbox").join("la-pl.syn").exists());
    }

    #[test]
    fn an_identical_set_is_not_imported_twice() {
        let root = temp_root("dedupe");
        let destination = root.join("dictionaries");
        write_suite(&root.join("a"), "grc-pl", "Greek", &[".idx", ".dict"]);
        write_suite(&root.join("b"), "grc-pl", "Greek", &[".idx", ".dict"]);
        let first = copy_dict(&root, "a/grc-pl.ifo", &destination).unwrap();
        let second = copy_dict(&root, "b/grc-pl.ifo", &destination).unwrap();
        assert_eq!(first, second);
        assert!(first.starts_with(destination.join("grc-pl")));
        assert!(!destination.join("grc-pl (2)").exists());
    }

    #[test]
    fn a_different_set_with_the_same_name_is_numbered() {
        let root = temp_root("numbering");
        let destination = root.join("dictionaries");
        write_suite(&root.join("a"), "grc-pl", "Greek", &[".idx", ".dict"]);
        fs::write(root.join("a").join("grc-pl.idx"), b"first index").unwrap();
        write_suite(&root.join("b"), "grc-pl", "Greek", &[".idx", ".dict"]);
        fs::write(root.join("b").join("grc-pl.idx"), b"second index").unwrap();
        let first = copy_dict(&root, "a/grc-pl.ifo", &destination).unwrap();
        let second = copy_dict(&root, "b/grc-pl.ifo", &destination).unwrap();
        assert_eq!(first, destination.join("grc-pl").join("grc-pl.ifo"));
        assert_eq!(second, destination.join("grc-pl (2)").join("grc-pl.ifo"));
        assert_eq!(
            fs::read(destination.join("grc-pl (2)").join("grc-pl.idx")).unwrap(),
            b"second index"
        );
    }

    #[test]
    fn an_incomplete_or_outside_source_is_refused() {
        let root = temp_root("refused");
        let outside = temp_root("refused-outside");
        let destination = root.join("dictionaries");
        write_suite(&root.join("inbox"), "no-idx", "No index", &[".dict"]);
        assert!(copy_dict(&root, "inbox/no-idx.ifo", &destination).is_err());
        assert!(!destination.join("no-idx").exists());
        write_suite(&outside, "other", "Other", &[".idx", ".dict"]);
        let escaped = outside.join("other.ifo").to_string_lossy().into_owned();
        assert!(copy_dict(&root, &escaped, &destination).is_err());
        assert!(copy_dict(&root, "inbox/missing.ifo", &destination).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn a_failed_copy_leaves_no_partial_set() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_root("partial");
        let destination = root.join("dictionaries");
        let inbox = root.join("inbox");
        write_suite(&inbox, "grc-pl", "Greek", &[".idx", ".dict"]);
        // The index cannot be read: the `.ifo` is placed, then the copy of
        // the index fails, and the placed file and the new folder go away.
        let idx = inbox.join("grc-pl.idx");
        fs::set_permissions(&idx, fs::Permissions::from_mode(0o000)).unwrap();
        let result = copy_dict(&root, "inbox/grc-pl.ifo", &destination);
        fs::set_permissions(&idx, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(result.is_err());
        assert!(!destination.join("grc-pl").join("grc-pl.ifo").exists());
        assert!(!destination.join("grc-pl").join("grc-pl.dict").exists());
        assert!(inbox.join("grc-pl.ifo").is_file());
        assert!(inbox.join("grc-pl.idx").is_file());
    }

    #[test]
    fn a_set_inside_the_destination_is_never_moved_or_deleted() {
        let root = temp_root("in-place-nested");
        let destination = root.join("dictionaries");
        // The usual layout after an import: <dictionaries>/<stem>/<stem>.ifo.
        write_suite(
            &destination.join("la-pl"),
            "la-pl",
            "Latin",
            &[".idx", ".dict"],
        );
        let kept = migrate_dict(&root, "dictionaries/la-pl/la-pl.ifo", &destination).unwrap();
        assert_eq!(
            kept,
            fs::canonicalize(destination.join("la-pl/la-pl.ifo")).unwrap(),
            "the installed dictionary is the one that is returned"
        );
        for name in ["la-pl.ifo", "la-pl.idx", "la-pl.dict"] {
            assert!(
                destination.join("la-pl").join(name).is_file(),
                "{name} is still installed"
            );
        }
        assert!(
            !destination.join("la-pl (2)").exists(),
            "no duplicate is made"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_suite_file_outside_the_root_is_refused() {
        let root = temp_root("suite-link");
        let outside = temp_root("suite-link-outside");
        let destination = root.join("dictionaries");
        fs::write(outside.join("real.dict"), b"articles from outside").unwrap();
        fs::write(outside.join("real.idx"), b"index from outside").unwrap();

        // A `.dict` that is a link out of the store.
        write_suite(&root.join("a"), "grc-pl", "Greek", &[".idx", ".dict"]);
        fs::remove_file(root.join("a/grc-pl.dict")).unwrap();
        std::os::unix::fs::symlink(outside.join("real.dict"), root.join("a/grc-pl.dict")).unwrap();
        assert!(copy_dict(&root, "a/grc-pl.ifo", &destination).is_err());
        assert!(
            root.join("a/grc-pl.ifo").is_file(),
            "the source set is left alone"
        );
        assert!(!destination.join("grc-pl").exists());

        // An `.idx` that is a link out of the store.
        write_suite(&root.join("b"), "la-pl", "Latin", &[".idx", ".dict"]);
        fs::remove_file(root.join("b/la-pl.idx")).unwrap();
        std::os::unix::fs::symlink(outside.join("real.idx"), root.join("b/la-pl.idx")).unwrap();
        assert!(migrate_dict(&root, "b/la-pl.ifo", &destination).is_err());
        assert!(root.join("b/la-pl.ifo").is_file());
        assert!(!destination.join("la-pl").exists());
        assert!(outside.join("real.dict").is_file());
        assert!(outside.join("real.idx").is_file());
    }

    #[test]
    #[cfg(unix)]
    fn moving_does_not_reuse_a_destination_linked_to_the_source() {
        let root = temp_root("linked-destination");
        let source = root.join("inbox");
        let destination = root.join("dictionaries");
        let installed = destination.join("la-pl");
        write_suite(&source, "la-pl", "Latin", &[".idx", ".dict"]);
        write_suite(&installed, "la-pl", "Latin", &[".idx"]);
        std::os::unix::fs::symlink(source.join("la-pl.dict"), installed.join("la-pl.dict"))
            .unwrap();

        let moved = migrate_dict(&root, "inbox/la-pl.ifo", &destination).unwrap();
        let new_dir = destination.join("la-pl (2)");
        assert_eq!(moved, new_dir.join("la-pl.ifo"));
        for name in ["la-pl.ifo", "la-pl.idx", "la-pl.dict"] {
            assert!(fs::symlink_metadata(new_dir.join(name)).unwrap().is_file());
            assert!(!source.join(name).exists());
        }
    }

    #[test]
    fn a_set_already_in_the_destination_is_left_alone() {
        let root = temp_root("in-place");
        let destination = root.join("dictionaries");
        write_suite(&destination, "la-pl", "Latin", &[".idx", ".dict"]);
        let kept = migrate_dict(&root, "dictionaries/la-pl.ifo", &destination).unwrap();
        assert_eq!(
            kept,
            fs::canonicalize(destination.join("la-pl.ifo")).unwrap()
        );
        assert!(destination.join("la-pl.ifo").is_file());
        assert!(destination.join("la-pl.idx").is_file());
    }
}
