// SPDX-License-Identifier: AGPL-3.0-or-later
//! The reader's own fonts: TTF and OTF files in `fonts/` at the root of the
//! USB drive (`/mnt/us/fonts`, the folder the stock reader takes its custom
//! fonts from).
//!
//! - **Families.** Files are grouped by the family and style names FreeType
//!   reads from their name tables, the same names Plato matches when it
//!   loads a family. A style name the table gives but Plato's list does not
//!   know (as "Normal" or "Oblique") is read from the file name instead
//!   (`Family-Regular.ttf`, `Family-BoldItalic.otf`). Files FreeType cannot
//!   open, files over [`MAX_BYTES`] and families without a regular face
//!   are left out.
//! - **Lazily, cached.** The folder is read when the font list opens, not at
//!   start. The list is kept in `fonts.json` in the library data directory
//!   with the folder's mtime and file names, and read again only when they
//!   change.
//! - **A folder per family.** Plato loads a family by opening every font
//!   file in a directory and keeping the ones whose family name matches.
//!   Pointed at the user's folder it would open all of them for every book,
//!   on every thread that lays out. So the chosen family's faces (four at
//!   most) are copied to `reading-fonts/<name>-<stamp>/` in the library data
//!   directory and Plato is pointed there. FAT has no links, so a copy it
//!   is. The stamp hashes the sources' paths, sizes and mtimes: a changed
//!   font gets a new folder, and the folder's path is part of the style, so
//!   saved page numbers and snapshots of the old one are not used.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use aristotle_i18n::{tr, Msg};
use aristotle_render::plato_core::anyhow::Error;
use aristotle_render::plato_core::font::FontOpener;
use aristotle_ui::status::Loading;
use aristotle_ui::text::FamilyId;
use aristotle_ui::tree::Refresh;
use serde::{Deserialize, Serialize};

use crate::reading::Overlay;
use crate::{perf, App, Screen};

/// A font load slower than this (in milliseconds) is worth a word in the
/// status bar: the reader's own fonts are registered before every layout.
pub const FONT_LOAD_SLOW_MS: u64 = 300;

/// The built-in reading font.
pub const DEFAULT: &str = "Literata";
/// The built-in reading font for Latin text.
pub const DEFAULT_LATIN: &str = "Literata";
/// The built-in reading font for CJK text.
pub const DEFAULT_CJK: &str = "Noto Sans SC";
/// Where the stock reader and Aristotle look for the user's fonts.
pub const DEFAULT_DIR: &str = "/mnt/us/fonts";
/// Larger files are skipped: most CJK reading fonts (including Source Han,
/// Founder, LXGW WenKai and TTC collections) fit well under 64 MiB.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The family list, in the library data directory.
const LIST_FILE: &str = "fonts.json";
/// Copies of chosen families, in the library data directory.
pub const COPIES_DIR: &str = "reading-fonts";

/// Face slots, in the order Plato and the UI use: regular, italic, bold,
/// bold italic.
pub const SLOTS: [&str; 4] = ["Regular", "Italic", "Bold", "BoldItalic"];

/// Style names Plato's `FontFamily::from_name` takes for each slot, in its
/// order of preference.
const PLATO_STYLES: [&[&str]; 4] = [
    &["Regular", "Roman", "Book"],
    &["Italic", "Book Italic", "Regular Italic"],
    &["Bold", "Semibold", "SemiBold", "Medium"],
    &["Bold Italic", "SemiBold Italic", "Medium Italic"],
];

/// One font file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub path: PathBuf,
    /// The style name from the name table, as FreeType reports it.
    pub style: String,
    pub size: u64,
    pub mtime: i64,
}

/// A family with its faces by slot ([`SLOTS`]); the regular one is always
/// there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Family {
    /// The family name FreeType reads; the engine and saved preferences use it.
    pub name: String,
    /// A Chinese-friendly name for the UI: the font's own Chinese `name`
    /// record when it has one, else a known Chinese alias, else a tidied
    /// form of `name`. Never used to load or save a font.
    #[serde(default)]
    pub display_name: String,
    /// Script group, computed once when the folder is scanned and kept in the
    /// list cache so the font menu does not re-probe `cmap` on every open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<FontScript>,
    pub faces: [Option<Face>; 4],
}

impl Family {
    pub fn regular(&self) -> &Face {
        self.faces[0].as_ref().expect("a family has a regular face")
    }

    /// The faces copied for Plato. Plato needs a face named as in its list
    /// for each style it should use, and a regular one among them, unless
    /// the folder holds one file, which then serves every style. So a
    /// regular face with another name goes alone.
    fn for_plato(&self) -> Vec<(usize, &Face)> {
        let named = |slot: usize, f: &Face| PLATO_STYLES[slot].contains(&f.style.as_str());
        if !named(0, self.regular()) {
            return vec![(0, self.regular())];
        }
        self.faces
            .iter()
            .enumerate()
            .filter_map(|(slot, f)| f.as_ref().map(|f| (slot, f)))
            .filter(|(slot, f)| named(*slot, f))
            .collect()
    }

    /// A hash of the sources, for the copy's folder name.
    fn stamp(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.name.hash(&mut h);
        for (slot, f) in self.for_plato() {
            slot.hash(&mut h);
            f.path.hash(&mut h);
            f.size.hash(&mut h);
            f.mtime.hash(&mut h);
        }
        h.finish()
    }
}

/// What a scan learnt about one file.
#[derive(Clone, Debug)]
pub struct Scanned {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: i64,
    pub family: String,
    pub style: String,
    /// Chinese name read from the file's SFNT `name` table, if it has one.
    pub display_name: Option<String>,
}

/// The slot a style name stands for: Plato's names first, then common
/// variants.
pub fn slot_of_style(style: &str) -> Option<usize> {
    if let Some(slot) = PLATO_STYLES.iter().position(|names| names.contains(&style)) {
        return Some(slot);
    }
    let s: String = style
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    match s.as_str() {
        "regular" | "roman" | "book" | "normal" | "plain" | "text" | "" => Some(0),
        "italic" | "oblique" | "bookitalic" | "regularitalic" | "textitalic" => Some(1),
        "bold" | "semibold" | "demibold" | "medium" => Some(2),
        "bolditalic" | "boldoblique" | "semibolditalic" | "demibolditalic" | "mediumitalic" => {
            Some(3)
        }
        _ => None,
    }
}

/// The slot a file name gives, as in `Family-BoldItalic.ttf`.
pub fn slot_of_file_name(path: &Path) -> Option<usize> {
    let stem = path.file_stem()?.to_str()?;
    let (_, style) = stem.rsplit_once(['-', '_'])?;
    slot_of_style(style)
}

/// Group scanned files into families: by family name, each style to its
/// slot (from the style name, else the file name), the first of Plato's
/// names winning where two files claim a slot. A family keeps a regular
/// face, or is a single file of any style, which then serves as regular.
/// Sorted by name.
pub fn group(files: Vec<Scanned>) -> Vec<Family> {
    let mut by_name: std::collections::BTreeMap<String, Vec<Scanned>> = Default::default();
    for f in files {
        by_name.entry(f.family.clone()).or_default().push(f);
    }
    let mut out = Vec::new();
    for (name, mut files) in by_name {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let display = files.iter().find_map(|file| file.display_name.clone());
        let mut faces: [Option<(usize, Face)>; 4] = Default::default();
        let single = files.len() == 1;
        for f in files {
            let rank = |slot: usize| {
                PLATO_STYLES[slot]
                    .iter()
                    .position(|s| *s == f.style)
                    .unwrap_or(PLATO_STYLES[slot].len())
            };
            let slot = slot_of_style(&f.style)
                .or_else(|| slot_of_file_name(&f.path))
                .or(single.then_some(0));
            let Some(slot) = slot else { continue };
            let r = rank(slot);
            let face = Face {
                path: f.path,
                style: f.style,
                size: f.size,
                mtime: f.mtime,
            };
            match &faces[slot] {
                Some((best, _)) if *best <= r => {}
                _ => faces[slot] = Some((r, face)),
            }
        }
        let faces = faces.map(|f| f.map(|(_, f)| f));
        if faces[0].is_some() {
            let display_name = display.unwrap_or_else(|| chinese_display_name(&name, None));
            out.push(Family {
                name,
                display_name,
                script: None,
                faces,
            });
        }
    }
    out
}

/// Tell the typeset panel the Chinese names of the families just scanned.
fn register_display_names(families: &[Family]) {
    for family in families {
        aristotle_ui::screens::typeset::register_font_display_name(
            &family.name,
            &family.display_name,
        );
    }
}

/// Whether `path` looks like a font file (`.ttf`, `.otf`, `.ttc`).
pub fn is_font(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.eq_ignore_ascii_case("ttf")
            || e.eq_ignore_ascii_case("otf")
            || e.eq_ignore_ascii_case("ttc")
    })
}

/// Format label (`TTF`, `OTF`, `TTC`) for a font path.
pub fn font_format(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_uppercase())
        .unwrap_or_else(|| "FONT".to_string())
}

/// Whether a top-level store folder should be skipped when browsing or
/// scanning for fonts. Unlike book scanning, the root `fonts` folder is
/// always allowed so users can inspect or keep it as their font directory.
pub fn excluded_font_store_folder(name: &str) -> bool {
    if name.eq_ignore_ascii_case("fonts") || name.eq_ignore_ascii_case("koreader") {
        return false;
    }
    aristotle_library::library::excluded_store_folder(name)
}

/// Resolves a designated fonts folder under `root`, allowing `/mnt/us/fonts`
/// while still blocking symlinks escaping `root`, hidden segments, and system
/// folders.
pub fn resolve_fonts_destination(root: &Path, destination: &Path) -> std::io::Result<PathBuf> {
    if !destination.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "fonts folder must be absolute",
        ));
    }
    let root = std::fs::canonicalize(root)?;
    let mut existing = destination.to_path_buf();
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let resolved = loop {
        match std::fs::canonicalize(&existing) {
            Ok(path) => {
                break missing
                    .iter()
                    .rev()
                    .fold(path, |path, part| path.join(part));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match (existing.file_name(), existing.parent()) {
                    (Some(name), Some(parent)) if parent != existing => {
                        missing.push(name.to_os_string());
                        existing = parent.to_path_buf();
                    }
                    _ => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "fonts folder cannot be resolved",
                        ));
                    }
                }
            }
            Err(e) => return Err(e),
        }
    };
    if !resolved.starts_with(&root) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "fonts folder must be inside the scan root",
        ));
    }
    let relative = resolved.strip_prefix(&root).unwrap_or(Path::new(""));
    for part in relative.components() {
        if let std::path::Component::Normal(name) = part {
            if name.to_string_lossy().starts_with('.') {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "fonts folder cannot be hidden",
                ));
            }
        }
    }
    if root == Path::new(aristotle_library::library::KINDLE_STORE) {
        if let Some(std::path::Component::Normal(first)) = relative.components().next() {
            if excluded_font_store_folder(&first.to_string_lossy()) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "fonts folder cannot be a system folder",
                ));
            }
        }
    }
    Ok(resolved)
}

/// Effectiveness status of a discovered font file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontEffectStatus {
    /// Inside the designated fonts folder and registered with the renderer.
    Effective,
    /// Valid font file outside the designated fonts folder (ready to migrate).
    ValidPendingMigration,
    /// Inside the designated fonts folder and readable, but not yet registered.
    ValidNotRegistered,
    /// File exceeds [`MAX_BYTES`] or is empty.
    TooLarge,
    /// File cannot be parsed by FreeType or lacks a family name.
    Unreadable,
}

impl FontEffectStatus {
    /// Whether this font can be migrated into the designated fonts folder.
    pub fn migratable(self) -> bool {
        matches!(self, FontEffectStatus::ValidPendingMigration)
    }

    /// Short localized status label for the scan review list.
    pub fn label(self) -> &'static str {
        match self {
            FontEffectStatus::Effective => tr(Msg::FontStatusEffective),
            FontEffectStatus::ValidPendingMigration => tr(Msg::FontStatusPending),
            FontEffectStatus::ValidNotRegistered => tr(Msg::FontStatusNotRegistered),
            FontEffectStatus::TooLarge => tr(Msg::FontStatusTooLarge),
            FontEffectStatus::Unreadable => tr(Msg::FontStatusUnreadable),
        }
    }
}

/// A font file discovered during a unified book + font scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredFont {
    /// Path relative to the scan root.
    pub path: String,
    /// Display title: FreeType family name when valid, else file stem.
    pub title: String,
    /// Uppercase format (`TTF`, `OTF`, `TTC`).
    pub format: String,
    /// Whether the file already lives inside the designated fonts folder.
    pub in_destination: bool,
    /// Whether the font is currently effective / valid / why not.
    pub status: FontEffectStatus,
}

/// Face names currently registered in the active layout engine's font manager.
pub fn registered_crengine_faces() -> Vec<String> {
    #[cfg(feature = "crengine")]
    {
        aristotle_render::crengine::registered_faces()
    }
    #[cfg(all(feature = "moyue-engine", not(feature = "crengine")))]
    {
        let mut names = std::collections::BTreeSet::new();
        for dir in [
            DEFAULT_DIR,
            aristotle_render::moyue::KINDLE_SYSTEM_FONTS,
            "/mnt/us/extensions/aristotle/fonts",
        ] {
            names.extend(aristotle_render::moyue::font_names(Path::new(dir)));
        }
        names.into_iter().collect()
    }
    #[cfg(not(any(feature = "crengine", feature = "moyue-engine")))]
    {
        Vec::new()
    }
}

/// Walks `sources` (or the whole `root` when `sources` is empty) for `.ttf`,
/// `.otf`, and `.ttc` files and inspects each with FreeType to report whether
/// it is effective, ready to migrate, or invalid.
pub fn discover_fonts_in_sources(
    root: &Path,
    sources: &[PathBuf],
    destination: &Path,
    registered_faces: &[String],
) -> Vec<DiscoveredFont> {
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return Vec::new();
    };
    let dest_rel = crate::scan_scope::relative_path(
        &canonical_root,
        &std::fs::canonicalize(destination).unwrap_or_else(|_| destination.to_path_buf()),
    );
    let in_dest = |rel: &str| {
        !dest_rel.is_empty()
            && (rel == dest_rel
                || rel
                    .strip_prefix(&dest_rel)
                    .is_some_and(|rest| rest.starts_with('/')))
    };

    let mut roots: Vec<PathBuf> = if sources.is_empty() {
        vec![canonical_root.clone()]
    } else {
        sources.to_vec()
    };
    // Always include the designated fonts folder in whole-store scans so users
    // can inspect whether fonts already inside it are effective.
    if sources.is_empty() && destination.is_dir() {
        if let Ok(canon_dest) = std::fs::canonicalize(destination) {
            if !roots.iter().any(|r| canon_dest.starts_with(r)) {
                roots.push(canon_dest);
            }
        }
    }

    let mut found_paths = Vec::new();
    let mut visited_dirs = std::collections::HashSet::new();
    let is_kindle_store = canonical_root == Path::new(aristotle_library::library::KINDLE_STORE);
    for start in roots {
        collect_font_files(
            &canonical_root,
            &start,
            is_kindle_store,
            &mut visited_dirs,
            &mut found_paths,
        );
    }
    found_paths.sort();
    found_paths.dedup();

    let opener = FontOpener::new().ok();
    let mut out = Vec::new();
    for path in found_paths {
        let rel = crate::scan_scope::relative_path(&canonical_root, &path);
        if rel.is_empty() {
            continue;
        }
        let format = font_format(&path);
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&rel)
            .to_string();
        let meta = match std::fs::metadata(&path) {
            Ok(m) if m.is_file() => m,
            _ => continue,
        };
        let in_destination = in_dest(&rel);
        let (title, status) = if meta.len() == 0 || meta.len() > MAX_BYTES {
            (fallback_title, FontEffectStatus::TooLarge)
        } else if let Some(family) =
            opener
                .as_ref()
                .and_then(|o| o.open(&path).ok())
                .and_then(|f| {
                    f.family_name()
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .map(str::to_string)
                })
        {
            let status = if in_destination {
                if registered_faces.is_empty()
                    || registered_faces
                        .iter()
                        .any(|r| r.eq_ignore_ascii_case(&family))
                {
                    FontEffectStatus::Effective
                } else {
                    FontEffectStatus::ValidNotRegistered
                }
            } else {
                FontEffectStatus::ValidPendingMigration
            };
            (family, status)
        } else {
            (fallback_title, FontEffectStatus::Unreadable)
        };
        out.push(DiscoveredFont {
            path: rel,
            title,
            format,
            in_destination,
            status,
        });
    }
    out
}

fn collect_font_files(
    root: &Path,
    dir: &Path,
    is_kindle_store: bool,
    visited: &mut std::collections::HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) {
    let Ok(canon) = std::fs::canonicalize(dir) else {
        return;
    };
    if !canon.starts_with(root) || !visited.insert(canon.clone()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&canon) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if name_str.to_lowercase().ends_with(".sdr") {
                continue;
            }
            if is_kindle_store && canon == root && excluded_font_store_folder(&name_str) {
                continue;
            }
            collect_font_files(root, &path, is_kindle_store, visited, out);
        } else if ft.is_file() && is_font(&path) {
            out.push(path);
        }
    }
}

/// Safely migrates one font file (`relative` under `root`) into `destination`,
/// removing the original after byte-for-byte verification.
pub fn migrate_font(root: &Path, relative: &str, destination: &Path) -> std::io::Result<PathBuf> {
    transfer_font(root, relative, destination, false)
}

/// Safely copies one font file (`relative` under `root`) into `destination`,
/// keeping the original file intact.
pub fn copy_font(root: &Path, relative: &str, destination: &Path) -> std::io::Result<PathBuf> {
    transfer_font(root, relative, destination, true)
}

fn transfer_font(
    root: &Path,
    relative: &str,
    destination: &Path,
    keep_original: bool,
) -> std::io::Result<PathBuf> {
    use std::io::{Read, Write};

    let canon_root = std::fs::canonicalize(root)?;
    let source = canon_root.join(relative);
    let canon_source = std::fs::canonicalize(&source)?;
    if !canon_source.starts_with(&canon_root) || !canon_source.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "font source is outside the scan root",
        ));
    }
    let dest = resolve_fonts_destination(&canon_root, destination)?;
    std::fs::create_dir_all(&dest)?;
    let canon_dest = std::fs::canonicalize(&dest)?;
    if canon_source.parent() == Some(canon_dest.as_path()) {
        return Ok(canon_source);
    }

    let raw_name = canon_source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "font has no file name")
        })?;

    // If an identical file already lives in the fonts destination, reuse it
    // instead of creating duplicate `Font (2).ttf` copies.
    let direct_target = canon_dest.join(&raw_name);
    if direct_target.is_file() {
        let same_existing = (|| -> std::io::Result<bool> {
            let m1 = std::fs::metadata(&canon_source)?;
            let m2 = std::fs::metadata(&direct_target)?;
            if m1.len() != m2.len() {
                return Ok(false);
            }
            let mut f1 = std::fs::File::open(&canon_source)?;
            let mut f2 = std::fs::File::open(&direct_target)?;
            let mut b1 = [0u8; 64 * 1024];
            let mut b2 = [0u8; 64 * 1024];
            loop {
                let n1 = f1.read(&mut b1)?;
                let n2 = f2.read(&mut b2)?;
                if n1 != n2 || b1[..n1] != b2[..n2] {
                    return Ok(false);
                }
                if n1 == 0 {
                    return Ok(true);
                }
            }
        })()
        .unwrap_or(false);
        if same_existing {
            if !keep_original {
                std::fs::remove_file(&canon_source)?;
                if let Some(parent) = canon_source.parent() {
                    if let Ok(dir) = std::fs::File::open(parent) {
                        let _ = dir.sync_all();
                    }
                }
            }
            return Ok(direct_target);
        }
    }

    let target = {
        let mut attempt = 0usize;
        loop {
            let candidate_name = if attempt == 0 {
                raw_name.clone()
            } else {
                let n = attempt + 1;
                match raw_name.rsplit_once('.') {
                    Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
                    _ => format!("{raw_name} ({n})"),
                }
            };
            let candidate = canon_dest.join(&candidate_name);
            if !candidate.exists() {
                break candidate;
            }
            attempt += 1;
            if attempt > 9999 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "no free filename in fonts destination",
                ));
            }
        }
    };

    let temp = canon_dest.join(format!(
        ".{}.part",
        target
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default()
    ));
    let copy_result = (|| -> std::io::Result<()> {
        let mut src = std::fs::File::open(&canon_source)?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])?;
        }
        dst.flush()?;
        dst.sync_all()?;
        Ok(())
    })();
    if let Err(e) = copy_result {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }

    // Verify byte-for-byte before renaming and removing source.
    let same = (|| -> std::io::Result<bool> {
        let m1 = std::fs::metadata(&canon_source)?;
        let m2 = std::fs::metadata(&temp)?;
        if m1.len() != m2.len() {
            return Ok(false);
        }
        let mut f1 = std::fs::File::open(&canon_source)?;
        let mut f2 = std::fs::File::open(&temp)?;
        let mut b1 = [0u8; 64 * 1024];
        let mut b2 = [0u8; 64 * 1024];
        loop {
            let n1 = f1.read(&mut b1)?;
            let n2 = f2.read(&mut b2)?;
            if n1 != n2 || b1[..n1] != b2[..n2] {
                return Ok(false);
            }
            if n1 == 0 {
                return Ok(true);
            }
        }
    })()?;
    if !same {
        let _ = std::fs::remove_file(&temp);
        return Err(std::io::Error::other("font copy verification failed"));
    }

    std::fs::rename(&temp, &target)?;
    if let Ok(dir) = std::fs::File::open(&canon_dest) {
        let _ = dir.sync_all();
    }
    if !keep_original {
        std::fs::remove_file(&canon_source)?;
        if let Some(parent) = canon_source.parent() {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
    }
    Ok(target)
}

/// The font files in `dir` (not its subfolders), sorted, with their
/// metadata. Hidden files (macOS leaves `._Name.ttf` next to each) are
/// skipped.
fn list(dir: &Path) -> Vec<(PathBuf, std::fs::Metadata)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| is_font(p))
        .filter_map(|p| {
            let m = std::fs::metadata(&p).ok()?;
            m.is_file().then_some((p, m))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// Read every font file in `dir` with FreeType.
pub fn scan(dir: &Path) -> Vec<Family> {
    let Ok(opener) = FontOpener::new() else {
        return Vec::new();
    };
    let mut scanned = Vec::new();
    for (path, meta) in list(dir) {
        if meta.len() > MAX_BYTES || meta.len() == 0 {
            continue;
        }
        let Ok(font) = opener.open(&path) else {
            continue;
        };
        // Plato matches families by this name; a face without one could
        // not be loaded.
        let Some(family) = font.family_name().filter(|n| !n.trim().is_empty()) else {
            continue;
        };
        let display_name = sfnt_names(&path).and_then(|names| names.chinese);
        scanned.push(Scanned {
            family: family.to_string(),
            style: font.style_name().unwrap_or("Regular").to_string(),
            size: meta.len(),
            mtime: meta.mtime(),
            path,
            display_name,
        });
    }
    let mut families = group(scanned);
    for family in &mut families {
        family.script = Some(classify_family(family));
    }
    register_display_names(&families);
    families
}

/// The cached list: the folder's mtime and file names it was made from.
#[derive(Serialize, Deserialize)]
struct List {
    dir: PathBuf,
    key: u64,
    families: Vec<Family>,
}

/// What decides whether a cached list is still good: the folder's mtime
/// and its font files' names, sizes and mtimes (FAT keeps mtimes to 2 s,
/// and replacing a file need not touch the folder).
fn folder_key(dir: &Path) -> Option<u64> {
    let meta = std::fs::metadata(dir).ok()?;
    let mut h = DefaultHasher::new();
    (meta.mtime(), meta.mtime_nsec()).hash(&mut h);
    for (p, m) in list(dir) {
        (p, m.len(), m.mtime()).hash(&mut h);
    }
    Some(h.finish())
}

/// The families in `dir`, from the cache in `data_dir` when the folder has
/// not changed. An absent folder has none.
pub fn families(data_dir: &Path, dir: &Path) -> Vec<Family> {
    cached_families(data_dir, dir, LIST_FILE)
}

fn cached_families(data_dir: &Path, dir: &Path, cache_name: &str) -> Vec<Family> {
    let Some(key) = folder_key(dir) else {
        return Vec::new();
    };
    let path = data_dir.join(cache_name);
    if let Some(mut cached) = std::fs::read(&path)
        .ok()
        .and_then(|d| serde_json::from_slice::<List>(&d).ok())
        .filter(|l| l.dir == dir && l.key == key)
    {
        // Lists written before `display_name` existed get their Chinese names
        // now, then the cache is saved again so the next open is free.
        let mut changed = false;
        for family in &mut cached.families {
            if family.display_name.is_empty() {
                let names = family.faces[0]
                    .as_ref()
                    .and_then(|face| sfnt_names(&face.path));
                family.display_name = chinese_display_name(&family.name, names.as_ref());
                changed = true;
            }
            if family.script.is_none() && family.faces[0].is_some() {
                family.script = Some(classify_family(family));
                changed = true;
            }
        }
        if changed {
            save_list(&path, &cached);
        }
        register_display_names(&cached.families);
        return cached.families;
    }
    let list = List {
        dir: dir.to_path_buf(),
        key,
        families: scan(dir),
    };
    save_list(&path, &list);
    register_display_names(&list.families);
    list.families
}

/// Write the family list to `path`, reporting a failed write.
fn save_list(path: &Path, list: &List) {
    if let Ok(data) = serde_json::to_vec_pretty(list) {
        if let Err(e) = aristotle_library::index::write_atomic(path, &data) {
            eprintln!("aristotle: can't save the font list: {e}");
        }
    }
}

/// A file-name-safe form of a family name.
fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    s.trim_matches('-').to_string()
}

/// The folder Plato loads `family` from: its copy in `data_dir`, made now if
/// missing. Older copies of the same family are removed.
pub fn prepare(data_dir: &Path, family: &Family) -> std::io::Result<PathBuf> {
    let root = data_dir.join(COPIES_DIR);
    let base = slug(&family.name);
    let name = format!("{base}-{:016x}", family.stamp());
    let dir = root.join(&name);
    if dir.is_dir() {
        return Ok(dir);
    }
    std::fs::create_dir_all(&root)?;
    // Copy into a fresh folder and rename it into place, so a copy cut
    // short by a crash or a full drive is never used.
    let part = root.join(format!("{name}.part"));
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    std::fs::create_dir(&part)?;
    for (slot, f) in family.for_plato() {
        let ext = f.path.extension().and_then(|e| e.to_str()).unwrap_or("ttf");
        let to = part.join(format!(
            "{base}-{}.{}",
            SLOTS[slot],
            ext.to_ascii_lowercase()
        ));
        std::fs::copy(&f.path, &to)?;
    }
    std::fs::rename(&part, &dir)?;
    if let Ok(entries) = std::fs::read_dir(&root) {
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let stale = n != name
                && n.strip_prefix(&base)
                    .and_then(|r| r.strip_prefix('-'))
                    .is_some_and(|r| {
                        r.len() >= 16 && r[..16].bytes().all(|b| b.is_ascii_hexdigit())
                    });
            if stale {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(dir)
}

/// The folder for the family called `name` in `dir`, prepared; `None` if
/// it is not there (any more) or cannot be copied.
#[cfg(test)]
fn resolve(data_dir: &Path, dir: &Path, name: &str) -> Option<PathBuf> {
    let families = families(data_dir, dir);
    let family = families.iter().find(|f| f.name == name)?;
    match prepare(data_dir, family) {
        Ok(p) => Some(p),
        Err(e) => {
            eprintln!("aristotle: can't prepare the font {name}: {e}");
            None
        }
    }
}

/// Script group a reading font belongs to (Chinese/CJK vs Western/Latin).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontScript {
    /// Chinese / Japanese / Korean body font.
    Cjk,
    /// Western / Latin body font.
    Latin,
}

/// Known Western / Latin font families whose names may contain ambiguous words
/// (such as "Gothic" in "Century Gothic" or "Franklin Gothic").
const KNOWN_LATIN_PATTERNS: &[&str] = &[
    "literata",
    "charis",
    "gentium",
    "bookerly",
    "caecilia",
    "amazon ember",
    "baskerville",
    "palatino",
    "garamond",
    "georgia",
    "helvetica",
    "times new roman",
    "arial",
    "verdana",
    "tahoma",
    "trebuchet",
    "century gothic",
    "franklin gothic",
    "trade gothic",
    "news gothic",
    "copperplate gothic",
    "bank gothic",
    "didot",
    "bodoni",
    "caslon",
    "minion",
    "myriad",
    "frutiger",
    "futura",
    "gill sans",
    "optima",
    "avenir",
    "sabon",
    "bembo",
    "janson",
    "rockwell",
    "clarendon",
    "cambria",
    "calibri",
    "candara",
    "consolas",
    "constantia",
    "corbel",
    "segoe",
    "roboto",
    "noto sans",
    "noto serif",
    "noto mono",
    "source sans",
    "source serif",
    "source code",
    "open sans",
    "lato",
    "montserrat",
    "merriweather",
    "lora",
    "crimson",
    "fira",
    "inter",
    "jetbrains",
    "cascadia",
    "ubuntu",
    "dejavu",
    "liberation",
    "atkinson",
    "spectral",
    "alegreya",
    "vollkorn",
    "bitter",
    "ibm plex",
    "pt serif",
    "pt sans",
    "stix",
    "linux libertine",
    "linux biolinum",
    "tex gyre",
    "charter",
    "iowan",
    "new york",
    "san francisco",
    "sf pro",
    "sf mono",
    "sf compact",
    "cochin",
    "hoefler",
    "american typewriter",
    "courier",
    "monaco",
    "menlo",
];

/// Known Chinese / CJK font families, foundries, and romanized style names.
///
/// Matched case-insensitively against the FreeType family name so CJK fonts
/// with English metadata (such as `LXGW WenKai Lite`, `Source Han Serif CN`,
/// `Zhuque Fangsong`, `FZShuSong`, `HYQiHei`, `PingFang`, `SimSun`, `MiSans`)
/// are classified into the Chinese font row rather than the Western row.
const KNOWN_CJK_PATTERNS: &[&str] = &[
    // Open-source & popular e-ink Chinese reading fonts
    "lxgw",
    "wenkai",
    "xihei",
    "source han",
    "siyuan",
    "zhuque",
    "huiwen",
    "kinghwa",
    "jinghua",
    "wenyue",
    "canger",
    "tsanger",
    "smiley sans",
    "zcool",
    "wenquanyi",
    "fandol",
    "sarasa",
    "genwan",
    "genyo",
    "genryu",
    "genseki",
    "gensen",
    "genjyuu",
    "cwtex",
    "ar pl",
    "i.ming",
    "oradano",
    "hanazono",
    "babelstone han",
    "plangothic",
    "maple mono cn",
    "ma shan zheng",
    "zhi mang xing",
    "liu jian mao cao",
    "long cang",
    "jiangcheng",
    "jinling",
    "chillround",
    "chillkai",
    "yozai",
    "hanyi",
    "founder",
    "fangzheng",
    "zhongyi",
    "changfangsong",
    // System & commercial CJK fonts (Windows, macOS, Android, OEM)
    "simsun",
    "nsimsun",
    "simhei",
    "simkai",
    "simfang",
    "simli",
    "simyou",
    "kaiti",
    "fangsong",
    "songti",
    "heiti",
    "yahei",
    "jhenghei",
    "dengxian",
    "mingliu",
    "pmingliu",
    "dfkai",
    "pingfang",
    "stsong",
    "stkaiti",
    "stfangsong",
    "stheiti",
    "stxihei",
    "stzhongsong",
    "stxinwei",
    "stxingkai",
    "stcaiyun",
    "sthupo",
    "stliti",
    "lisu",
    "youyuan",
    "lantinghei",
    "lanting",
    "baoli",
    "hannotate",
    "hanzipen",
    "libian",
    "lingwai",
    "wawati",
    "weibei",
    "xingkai",
    "yuanti",
    "yuppy",
    "biaukai",
    "hiragino sans gb",
    "hiragino mincho",
    "hiragino kaku",
    "hiragino maru",
    "misans",
    "harmonyos sans sc",
    "harmonyos sans tc",
    "puhuiti",
    "alibaba sans",
    "oppo sans",
    "vivo sans",
    "honor sans",
    "droid sans fallback",
    // Common Chinese romanized style suffixes/words
    "shusong",
    "biaosong",
    "xinsong",
    "cusong",
    "zhongsong",
    "yansong",
    "xiaobiaosong",
    "mingti",
    "yuansong",
    "keshu",
    // Japanese / Korean CJK reading families
    "kozuka",
    "yumincho",
    "yugothic",
    "meiryo",
    "ms mincho",
    "ms gothic",
    "ms pmincho",
    "ms pgothic",
    "ipaex",
    "ipamincho",
    "ipagothic",
    "shippori",
    "klee",
    "biz ud",
    "nanum",
    "malgun",
    "batang",
    "dotum",
    "gulim",
    "gungsuh",
    "pretendard",
    "spoqa",
];

/// Foundry prefixes commonly used in Chinese commercial/free font family names
/// (Founder `FZ*`, Hanyi `HY*`, DynaFont `DF*`, Arphic `AR*`, Taiwan `TW-*`,
/// WeRead/QQ `WR*` / `DK-*`).
const KNOWN_CJK_PREFIXES: &[&str] = &["fz", "hy", "df", "tw-", "han "];

/// Regional/script tokens that identify a CJK variant when appearing as a
/// standalone word (e.g. `Noto Serif SC`, `Source Han Serif CN`, `Noto Sans HK`).
const CJK_REGION_TOKENS: &[&str] = &["cjk", "sc", "tc", "cn", "hk", "tw", "jp", "kr", "gb", "gbk"];

fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x2EFF
            | 0x3000..=0x30FF
            | 0x3100..=0x312F
            | 0x31A0..=0x31BF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

/// Classify a font family name using the built-in Chinese / Western font
/// knowledge base. Returns `Some(FontScript)` when the name matches a known
/// rule, or `None` when the name is unrecognized and file-level inspection
/// should be consulted.
pub fn classify_font_name_known(name: &str) -> Option<FontScript> {
    if name.chars().any(is_cjk_char) {
        return Some(FontScript::Cjk);
    }
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    // Explicit CJK knowledge base matches take precedence before generic Latin
    // prefixes (e.g. `Source Han Serif CN` vs `Source Serif`, `Noto Sans SC` vs `Noto Sans`).
    if KNOWN_CJK_PATTERNS.iter().any(|pat| lower.contains(pat)) {
        return Some(FontScript::Cjk);
    }

    // Standalone regional/script tokens such as `SC`, `TC`, `CN`, `CJK`, `HK`, `JP`, `KR`.
    if lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| CJK_REGION_TOKENS.contains(&tok))
    {
        return Some(FontScript::Cjk);
    }

    // Foundry prefixes like `FZShuSong-Z01`, `HYQiHei-55S`, `DFKai-SB`, `TW-Kai`.
    if KNOWN_CJK_PREFIXES.iter().any(|prefix| {
        lower.starts_with(prefix)
            && (prefix.ends_with('-')
                || prefix.ends_with(' ')
                || name.len() > prefix.len()
                    && name
                        .as_bytes()
                        .get(prefix.len())
                        .is_some_and(|b| b.is_ascii_uppercase() || *b == b'-' || *b == b'_'))
    }) {
        return Some(FontScript::Cjk);
    }

    if KNOWN_LATIN_PATTERNS.iter().any(|pat| lower.contains(pat)) {
        return Some(FontScript::Latin);
    }

    None
}

/// Names read from a font file's SFNT `name` table.
///
/// `family` is the typographic family (`nameID=16`) when present, else the
/// font family (`nameID=1`), in the preferred Western record. `chinese` is a
/// Simplified or Traditional Chinese record of either ID, if the font carries
/// one. A face inside a TTC contributes its records like a standalone font.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SfntNames {
    /// The family name the file declares, preferring `nameID=16` over `nameID=1`.
    pub family: Option<String>,
    /// The Chinese display name, preferring zh-CN over zh-TW and Mac Chinese.
    pub chinese: Option<String>,
}

/// Common English package and family names of Chinese fonts, and the standard
/// Chinese name the reader shows for them. Used only when the font file has no
/// Chinese `name` record of its own. Keys are normalized by
/// [`normalize_family_name`]; a family whose normalized name starts with a key
/// (on a word boundary) takes the value, the longest key winning.
const CHINESE_FAMILY_NAMES: &[(&str, &str)] = &[
    ("source han sans cn", "思源黑体"),
    ("source han sans sc", "思源黑体"),
    ("source han sans tw", "思源黑体（繁体）"),
    ("source han sans hk", "思源黑体（繁体）"),
    ("source han serif cn", "思源宋体"),
    ("source han serif sc", "思源宋体"),
    ("source han serif tw", "思源宋体（繁体）"),
    ("source han serif hk", "思源宋体（繁体）"),
    ("noto sans cjk sc", "思源黑体"),
    ("noto sans cjk tc", "思源黑体（繁体）"),
    ("noto sans cjk hk", "思源黑体（繁体）"),
    ("noto serif cjk sc", "思源宋体"),
    ("noto serif cjk tc", "思源宋体（繁体）"),
    ("noto serif cjk hk", "思源宋体（繁体）"),
    ("noto sans sc", "思源黑体"),
    ("noto sans tc", "思源黑体（繁体）"),
    ("noto sans hk", "思源黑体（繁体）"),
    ("noto serif sc", "思源宋体"),
    ("noto serif tc", "思源宋体（繁体）"),
    ("noto serif hk", "思源宋体（繁体）"),
    ("lxgw marker gothic", "霞鹜漫黑"),
    ("lxgw wenkai", "霞鹜文楷"),
    ("wenkai", "霞鹜文楷"),
    ("zhuque fangsong", "朱雀仿宋"),
    ("kinghwa oldsong", "京华老宋体"),
    ("sarasa gothic sc", "更纱黑体"),
    ("sarasa gothic tc", "更纱黑体（繁体）"),
    ("sarasa gothic", "更纱黑体"),
    ("smiley sans", "得意黑"),
    ("wenquanyi zen hei", "文泉驿正黑"),
    ("wenquanyi micro hei", "文泉驿微米黑"),
    ("alibaba puhuiti", "阿里巴巴普惠体"),
    ("alibaba sans", "阿里巴巴普惠体"),
    ("misans", "小米兰亭"),
    ("harmonyos sans sc", "鸿蒙黑体"),
    ("harmonyos sans tc", "鸿蒙黑体（繁体）"),
    ("harmonyos sans", "鸿蒙黑体"),
    ("fzshusong", "方正书宋"),
    ("fz fangsong", "方正仿宋"),
    ("fzfangsong", "方正仿宋"),
    ("fzkaiti", "方正楷体"),
    ("fzhei", "方正黑体"),
    ("fzsong", "方正宋体"),
    ("fzyasong", "方正雅宋"),
    ("hyqihei", "汉仪旗黑"),
    ("pingfang sc", "苹方"),
    ("pingfang tc", "苹方（繁体）"),
    ("pingfang", "苹方"),
    ("stsong", "华文宋体"),
    ("stkaiti", "华文楷体"),
    ("stfangsong", "华文仿宋"),
    ("stheiti", "华文黑体"),
    ("nsimsun", "新宋体"),
    ("simsun", "宋体"),
    ("simhei", "黑体"),
    ("simkai", "楷体"),
    ("simfang", "仿宋"),
    ("kaiti", "楷体"),
    ("fangsong", "仿宋"),
    ("songti", "宋体"),
    ("heiti", "黑体"),
    ("microsoft yahei", "微软雅黑"),
    ("microsoft jhenghei", "微软正黑体"),
    ("dengxian", "等线"),
];

/// A record of the SFNT `name` table, already decoded.
#[derive(Clone, Debug)]
struct LocalizedName {
    /// `0` for the typographic family (`nameID=16`), `1` for the family (`nameID=1`).
    kind: u8,
    platform: u16,
    language: u16,
    value: String,
}

impl LocalizedName {
    /// 0: Simplified Chinese, 1: Traditional Chinese, 2: Mac Simplified
    /// Chinese, `None`: not a Chinese record.
    fn chinese_rank(&self) -> Option<u8> {
        if self.platform == 1 && self.language == 33 {
            return Some(2);
        }
        match self.language {
            0x0804 => Some(0),
            0x0404 | 0x0C04 | 0x1004 | 0x1404 => Some(1),
            _ => None,
        }
    }

    /// A Western family name beats a localized one for `SfntNames::family`;
    /// Windows English (`0x0409`) beats every other record.
    fn western_rank(&self) -> (u8, u8) {
        let language = if self.language == 0x0409 || self.language == 0 {
            0
        } else if self.platform == 3 {
            1
        } else {
            2
        };
        (language, self.platform as u8)
    }
}

impl SfntNames {
    fn from_records(records: Vec<LocalizedName>) -> Option<Self> {
        let chinese = records
            .iter()
            .filter_map(|record| record.chinese_rank().map(|rank| (rank, record)))
            .min_by_key(|(rank, record)| (*rank, record.kind))
            .map(|(_, record)| record.value.clone());
        let family = records
            .iter()
            .min_by_key(|record| {
                let (language, platform) = record.western_rank();
                (record.kind, language, platform)
            })
            .map(|record| record.value.clone());
        (chinese.is_some() || family.is_some()).then_some(Self { family, chinese })
    }
}

/// Read the Chinese and family names of a TTF, OTF or TTC file with a small
/// pure-Rust SFNT parser.
///
/// The whole collection is inspected, so a Chinese face in a TTC is found even
/// when face 0 is not Chinese. Returns `None` for a file that is not SFNT or
/// has no usable `name` table.
pub fn sfnt_names(path: &Path) -> Option<SfntNames> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let faces = sfnt_face_offsets(&mut file, len)?;
    let mut records = Vec::new();
    for face in faces {
        let Some(tables) = sfnt_table_directory(&mut file, face, len) else {
            continue;
        };
        let Some(table) = tables.iter().find(|table| &table.tag == b"name") else {
            continue;
        };
        let Some(data) = read_sfnt_table(&mut file, table, len, NAME_TABLE_MAX) else {
            continue;
        };
        records.extend(parse_name_table(&data));
    }
    SfntNames::from_records(records)
}

/// A Chinese-friendly display name for `family`.
///
/// The font's own Chinese `name` record wins; then a known English package
/// name is mapped to its standard Chinese name; otherwise the English name is
/// tidied (underscores and hyphens become spaces) rather than translated.
fn chinese_display_name(family: &str, names: Option<&SfntNames>) -> String {
    if let Some(chinese) = names.and_then(|names| names.chinese.as_deref()) {
        let chinese = chinese.trim();
        if !chinese.is_empty() {
            return chinese.to_owned();
        }
    }
    if let Some(chinese) = mapped_chinese_name(family) {
        return chinese.to_owned();
    }
    tidy_family_name(family)
}

/// Normalize a family name for the alias table: lowercase, with underscores,
/// hyphens and runs of whitespace folded to one space.
fn normalize_family_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_whitespace() || c == '_' || c == '-' {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out.trim_end().to_owned()
}

/// The standard Chinese name for a known English family name, longest match
/// on a word boundary first.
fn mapped_chinese_name(family: &str) -> Option<&'static str> {
    let normalized = normalize_family_name(family);
    if normalized.is_empty() {
        return None;
    }
    let mut best: Option<(&'static str, &'static str)> = None;
    for &(key, chinese) in CHINESE_FAMILY_NAMES {
        let matches = normalized == key
            || normalized
                .strip_prefix(key)
                .is_some_and(|rest| rest.starts_with(' '));
        if matches && best.is_none_or(|(best, _)| key.len() > best.len()) {
            best = Some((key, chinese));
        }
    }
    best.map(|(_, chinese)| chinese)
}

/// A tidy fallback for a family without a Chinese name: separators become
/// spaces. Latin names are already readable, so they are otherwise unchanged.
fn tidy_family_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut space = false;
    for c in name.chars() {
        let c = if c == '_' || c == '-' { ' ' } else { c };
        if c.is_whitespace() {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if out.is_empty() {
        name.trim().to_owned()
    } else {
        out
    }
}

/// Largest `name` table read: enough for every real font, and a hard bound on
/// a malformed file.
const NAME_TABLE_MAX: u64 = 4 * 1024 * 1024;
/// Largest `cmap` table read by the coverage probe.
const CMAP_TABLE_MAX: u64 = 8 * 1024 * 1024;

/// A table record of one SFNT face directory.
#[derive(Clone, Copy, Debug)]
struct SfntTable {
    tag: [u8; 4],
    offset: u64,
    length: u32,
}

impl SfntTable {
    fn in_bounds(self, len: u64) -> bool {
        self.offset
            .checked_add(u64::from(self.length))
            .is_some_and(|end| end <= len)
    }
}

fn be_u16(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Byte offsets of the SFNT table directories in a font file: offset 0 for a
/// standalone TTF/OTF, one offset per face for a TTC.
fn sfnt_face_offsets(file: &mut std::fs::File, len: u64) -> Option<Vec<u64>> {
    if len < 12 {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"ttcf" {
        return Some(vec![0]);
    }
    let count = u32::from_be_bytes(header[8..12].try_into().ok()?);
    if count == 0 || count > 4096 || 12 + u64::from(count) * 4 > len {
        return None;
    }
    let mut raw = vec![0u8; count as usize * 4];
    file.read_exact(&mut raw).ok()?;
    let offsets: Vec<u64> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| u32::from_be_bytes(*bytes) as u64)
        .collect();
    offsets
        .iter()
        .all(|offset| offset.checked_add(12).is_some_and(|end| end <= len))
        .then_some(offsets)
}

/// Read one face's table directory at `face`.
fn sfnt_table_directory(file: &mut std::fs::File, face: u64, len: u64) -> Option<Vec<SfntTable>> {
    let header_end = face.checked_add(12)?;
    if header_end > len {
        return None;
    }
    file.seek(SeekFrom::Start(face)).ok()?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    if header[0..4] != [0x00, 0x01, 0x00, 0x00]
        && header[0..4] != *b"OTTO"
        && header[0..4] != *b"true"
    {
        return None;
    }
    let count = usize::from(u16::from_be_bytes([header[4], header[5]]));
    if count == 0 || count > 4096 {
        return None;
    }
    let records_end = header_end.checked_add(count as u64 * 16)?;
    if records_end > len {
        return None;
    }
    let mut raw = vec![0u8; count * 16];
    file.read_exact(&mut raw).ok()?;
    let tables = raw
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|record| {
            Some(SfntTable {
                tag: record[0..4].try_into().ok()?,
                offset: u64::from(be_u32(record, 8)?),
                length: be_u32(record, 12)?,
            })
        })
        .collect();
    Some(tables)
}

/// Read a table, capped at `max` bytes and refusing one past the file.
///
/// The cap keeps a malformed table from allocating unbounded memory; callers
/// that only need a fixed header (the 86-byte `OS/2` fields) get the prefix,
/// while parsers that need the whole table reject a truncated one.
fn read_sfnt_table(
    file: &mut std::fs::File,
    table: &SfntTable,
    len: u64,
    max: u64,
) -> Option<Vec<u8>> {
    if table.length == 0 || !table.in_bounds(len) {
        return None;
    }
    let size = usize::try_from(u64::from(table.length).min(max)).ok()?;
    let mut data = vec![0u8; size];
    file.seek(SeekFrom::Start(table.offset)).ok()?;
    file.read_exact(&mut data).ok()?;
    Some(data)
}

/// Parse a `name` table (format 0 and 1) into its family records.
fn parse_name_table(data: &[u8]) -> Vec<LocalizedName> {
    let Some(count) = be_u16(data, 2).map(usize::from) else {
        return Vec::new();
    };
    let Some(storage) = be_u16(data, 4).map(usize::from) else {
        return Vec::new();
    };
    if count == 0 || 6 + count * 12 > data.len() {
        return Vec::new();
    }
    let mut records = Vec::new();
    for index in 0..count {
        let at = 6 + index * 12;
        let (Some(platform), Some(encoding), Some(language), Some(name_id)) = (
            be_u16(data, at),
            be_u16(data, at + 2),
            be_u16(data, at + 4),
            be_u16(data, at + 6),
        ) else {
            continue;
        };
        let (Some(length), Some(offset)) = (
            be_u16(data, at + 8).map(usize::from),
            be_u16(data, at + 10).map(usize::from),
        ) else {
            continue;
        };
        let kind = match name_id {
            16 => 0,
            1 => 1,
            _ => continue,
        };
        let Some(start) = storage.checked_add(offset) else {
            continue;
        };
        let Some(end) = start.checked_add(length) else {
            continue;
        };
        let Some(bytes) = data.get(start..end) else {
            continue;
        };
        let Some(value) = decode_name(platform, encoding, language, bytes) else {
            continue;
        };
        records.push(LocalizedName {
            kind,
            platform,
            language,
            value,
        });
    }
    records
}

/// Decode a `name` record. Windows and Unicode records are UTF-16BE; Mac
/// Simplified Chinese records are read as UTF-16BE when that is what they
/// hold (the legacy GB2312 encoding is left unread; such fonts almost always
/// carry a Windows record as well).
fn decode_name(platform: u16, encoding: u16, language: u16, bytes: &[u8]) -> Option<String> {
    match (platform, encoding) {
        (0, _) | (3, 0 | 1 | 10) => decode_utf16be(bytes),
        (1, _) if language == 33 => decode_utf16be(bytes),
        _ => None,
    }
}

/// Decode big-endian UTF-16, rejecting unpaired surrogates, NULs and empty
/// strings.
fn decode_utf16be(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_be_bytes(*unit));
    let mut text = String::with_capacity(bytes.len() / 2);
    for unit in char::decode_utf16(units) {
        text.push(unit.ok()?);
    }
    let text = text.trim_matches('\0').trim();
    if text.is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    Some(text.to_owned())
}

/// Whether the font files of `family` actually map at least two common
/// Chinese codepoints to a nonzero glyph.
fn sfnt_covers_cjk(path: &Path) -> Option<bool> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let faces = sfnt_face_offsets(&mut file, len)?;
    let mut parsed = false;
    for face in faces {
        let Some(tables) = sfnt_table_directory(&mut file, face, len) else {
            continue;
        };
        let Some(table) = tables.iter().find(|table| &table.tag == b"cmap") else {
            continue;
        };
        let Some(data) = read_sfnt_table(&mut file, table, len, CMAP_TABLE_MAX) else {
            continue;
        };
        match cmap_covers_cjk(&data) {
            Some(true) => return Some(true),
            Some(false) => parsed = true,
            None => {}
        }
    }
    parsed.then_some(false)
}

/// Probe a `cmap` table (Format 4 and Format 12 subtables) for common Chinese
/// codepoints.
fn cmap_covers_cjk(data: &[u8]) -> Option<bool> {
    let count = be_u16(data, 2).map(usize::from)?;
    if count == 0 || 4 + count * 8 > data.len() {
        return None;
    }
    let mut parsed = false;
    let mut seen = std::collections::BTreeSet::new();
    for index in 0..count {
        let at = 4 + index * 8;
        let (Some(platform), Some(_), Some(offset)) =
            (be_u16(data, at), be_u16(data, at + 2), be_u32(data, at + 4))
        else {
            continue;
        };
        // Mac platform cmaps use a script encoding, not Unicode codepoints.
        if platform != 0 && platform != 3 {
            continue;
        }
        let offset = offset as usize;
        if !seen.insert(offset) {
            continue;
        }
        let Some(subtable) = data.get(offset..) else {
            continue;
        };
        let probe = match be_u16(subtable, 0) {
            Some(4) => cmap_format4_covers_cjk(subtable),
            Some(12) => cmap_format12_covers_cjk(subtable),
            _ => None,
        };
        match probe {
            Some(true) => return Some(true),
            Some(false) => parsed = true,
            None => {}
        }
    }
    parsed.then_some(false)
}

/// The Chinese codepoints the probe looks for: 「一」「的」「中」「文」.
const CJK_PROBES: [u16; 4] = [0x4E00, 0x7684, 0x4E2D, 0x6587];

fn cmap_format4_covers_cjk(data: &[u8]) -> Option<bool> {
    let length = be_u16(data, 2).map(usize::from)?;
    let table = data.get(..length)?;
    let segs_x2 = be_u16(table, 6).map(usize::from)?;
    if segs_x2 == 0 || segs_x2 % 2 != 0 {
        return None;
    }
    let segments = segs_x2 / 2;
    let end_base = 14;
    let start_base = end_base + segs_x2 + 2;
    let delta_base = start_base + segs_x2;
    let range_base = delta_base + segs_x2;
    let glyph_base = range_base + segs_x2;
    if glyph_base > table.len() {
        return None;
    }
    let mut found = 0;
    for code in CJK_PROBES {
        let code = u32::from(code);
        let mut glyph = 0u32;
        for segment in 0..segments {
            let end = be_u16(table, end_base + segment * 2).map(u32::from)?;
            if end < code {
                continue;
            }
            let start = be_u16(table, start_base + segment * 2).map(u32::from)?;
            if start > code {
                break;
            }
            let delta = be_u16(table, delta_base + segment * 2).map(i32::from)?;
            let range = be_u16(table, range_base + segment * 2).map(usize::from)?;
            if range == 0 {
                glyph = ((code as i32 + delta) & 0xFFFF) as u32;
            } else {
                let position = range_base + segment * 2 + range + 2 * (code - start) as usize;
                let raw = be_u16(table, position).map(u32::from)?;
                glyph = if raw == 0 {
                    0
                } else {
                    ((raw as i32 + delta) & 0xFFFF) as u32
                };
            }
            break;
        }
        if glyph != 0 {
            found += 1;
        }
    }
    Some(found >= 2)
}

fn cmap_format12_covers_cjk(data: &[u8]) -> Option<bool> {
    let length = be_u32(data, 4)? as usize;
    let table = data.get(..length)?;
    let groups = be_u32(table, 12)? as usize;
    if groups == 0 || 16 + groups * 12 > table.len() {
        return None;
    }
    let mut found = 0;
    for code in CJK_PROBES {
        let code = u32::from(code);
        let mut glyph = 0u32;
        for group in 0..groups {
            let at = 16 + group * 12;
            let (Some(start), Some(end), Some(start_glyph)) = (
                be_u32(table, at),
                be_u32(table, at + 4),
                be_u32(table, at + 8),
            ) else {
                return None;
            };
            if code < start || code > end {
                continue;
            }
            glyph = start_glyph.wrapping_add(code - start);
            break;
        }
        if glyph != 0 {
            found += 1;
        }
    }
    Some(found >= 2)
}

/// Inspect every face's SFNT `OS/2` table for a declared CJK Unicode range or
/// codepage. TTC collections are walked face by face.
fn sfnt_declares_cjk(path: &Path) -> Option<bool> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let faces = sfnt_face_offsets(&mut file, len)?;
    let mut parsed = false;
    for face in faces {
        let Some(tables) = sfnt_table_directory(&mut file, face, len) else {
            continue;
        };
        let Some(table) = tables.iter().find(|table| &table.tag == b"OS/2") else {
            continue;
        };
        if !table.in_bounds(len) || table.length < 58 {
            continue;
        }
        let Some(os2) = read_sfnt_table(&mut file, table, len, 86) else {
            continue;
        };
        parsed = true;
        let unicode_range_2 = be_u32(&os2, 46).unwrap_or(0);
        let has_ideographs = (unicode_range_2 & (1 << 27)) != 0;
        let version = be_u16(&os2, 0).unwrap_or(0);
        let has_codepage = if version >= 1 {
            be_u32(&os2, 78)
                .is_some_and(|cp1| (cp1 & ((1 << 17) | (1 << 18) | (1 << 19) | (1 << 20))) != 0)
        } else {
            false
        };
        if has_ideographs || has_codepage {
            return Some(true);
        }
    }
    parsed.then_some(false)
}

/// Classify a font family name into [`FontScript::Cjk`] or [`FontScript::Latin`]
/// using the font knowledge base alone.
#[cfg(test)]
pub fn classify_font_name(name: &str) -> FontScript {
    classify_font_name_known(name).unwrap_or(FontScript::Latin)
}

/// Classify a scanned [`Family`] into [`FontScript::Cjk`] or [`FontScript::Latin`].
///
/// Name rules come first. An English name that looks Western is still Chinese
/// when the font itself maps Chinese codepoints in its `cmap` table; a plain
/// Western face stays in the Latin row even when its `OS/2` range bits claim
/// wide Unicode coverage. TTC collections are probed face by face.
pub fn classify_family(family: &Family) -> FontScript {
    if let Some(script) = family.script {
        return script;
    }
    let name = classify_font_name_known(&family.name);
    if name == Some(FontScript::Cjk) {
        return FontScript::Cjk;
    }
    let path = &family.regular().path;
    let covers = sfnt_covers_cjk(path);
    if covers == Some(true) {
        return FontScript::Cjk;
    }
    if name == Some(FontScript::Latin) {
        return FontScript::Latin;
    }
    if sfnt_declares_cjk(path) == Some(true) {
        return FontScript::Cjk;
    }
    FontScript::Latin
}

/// Which font group is being configured in the reader menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontTarget {
    Latin,
    Cjk,
}

/// A row of the font list.
pub struct FontRow {
    pub name: String,
    pub meta: Option<String>,
    /// The UI family the name is set in; `None` for the hint.
    pub ui: Option<FamilyId>,
    /// What picking the row chooses; `None` for the hint.
    pub pick: Option<Pick>,
}

pub enum Pick {
    Default,
    Family(Box<Family>),
}

/// Regular faces up to this size are read to show the family's name in its
/// own face; larger ones show it in the UI font.
const PREVIEW_BYTES: u64 = 2 * 1024 * 1024;

impl App {
    /// The families the reader can select, with user fonts taking precedence.
    pub(crate) fn reading_families(&self) -> Vec<Family> {
        let data = self.lib.data_dir();
        let faces = families(data, &self.fonts_dir);
        #[cfg(feature = "moyue-engine")]
        if aristotle_render::book::horizontal_epub_engine() == aristotle_render::book::Engine::Moyue
        {
            use aristotle_render::moyue::{font_names, KINDLE_SYSTEM_FONTS};

            let mut faces = faces;
            let available = font_names(&self.fonts_dir);
            faces.retain(|face| available.contains(&face.name.trim().to_lowercase()));
            let system = Path::new(KINDLE_SYSTEM_FONTS);
            let available = font_names(system);
            let mut seen: std::collections::HashSet<_> =
                faces.iter().map(|face| face.name.to_lowercase()).collect();
            faces.extend(
                cached_families(data, system, "system-fonts.json")
                    .into_iter()
                    .filter(|face| {
                        let name = face.name.trim().to_lowercase();
                        available.contains(&name) && seen.insert(name)
                    }),
            );
            return faces;
        }
        faces
    }

    /// At start: find the folders of the reading fonts in the preferences.
    /// A family no longer there reads in default, and comes back when its
    /// files do.
    pub(crate) fn load_font(&mut self) {
        let t = std::time::Instant::now();
        self.prefs.font_dir = None;
        self.prefs.font_ui = 0;
        self.prefs.font_cjk_dir = None;
        self.prefs.font_cjk_ui = 0;

        let data = self.lib.data_dir().to_path_buf();
        let families =
            if self.prefs.font_latin != DEFAULT_LATIN || self.prefs.font_cjk != DEFAULT_CJK {
                self.reading_families()
            } else {
                Vec::new()
            };

        if self.prefs.font_latin != DEFAULT_LATIN {
            if let Some(family) = families.iter().find(|f| f.name == self.prefs.font_latin) {
                match prepare(&data, family) {
                    Ok(dir) => {
                        self.prefs.font_dir = Some(dir.to_string_lossy().into_owned());
                        self.prefs.font_ui = self.ui_family(family).0 as usize;
                    }
                    Err(e) => eprintln!("aristotle: can't prepare the font {}: {e}", family.name),
                }
            } else {
                perf!(
                    "fonts: Latin {} is not in {}",
                    self.prefs.font_latin,
                    self.fonts_dir.display()
                );
            }
        }

        if self.prefs.font_cjk != DEFAULT_CJK {
            if let Some(family) = families.iter().find(|f| f.name == self.prefs.font_cjk) {
                match prepare(&data, family) {
                    Ok(dir) => {
                        self.prefs.font_cjk_dir = Some(dir.to_string_lossy().into_owned());
                        self.prefs.font_cjk_ui = self.ui_family(family).0 as usize;
                    }
                    Err(e) => {
                        eprintln!("aristotle: can't prepare the CJK font {}: {e}", family.name)
                    }
                }
            } else {
                perf!(
                    "fonts: CJK {} is not in {}",
                    self.prefs.font_cjk,
                    self.fonts_dir.display()
                );
            }
        }

        self.register_user_fonts_for_crengine();

        perf!(
            "fonts: Latin '{}', CJK '{}' ready in {:.0} ms",
            self.prefs.font_latin,
            self.prefs.font_cjk,
            crate::ms(t.elapsed())
        );
    }

    /// Register all TTF/OTF fonts in user's `fonts/` directory to the layout engine.
    pub(crate) fn register_user_fonts_for_crengine(&self) {
        #[cfg(feature = "crengine")]
        {
            let _ = aristotle_render::crengine::register_font_dir(&self.fonts_dir);
        }
        #[cfg(all(feature = "moyue-engine", not(feature = "crengine")))]
        {
            aristotle_render::moyue::register_font_dir(&self.fonts_dir);
        }
    }

    /// Register the user's fonts for crengine, saying so in the status bar
    /// when it takes long. The work is synchronous, so the bar can only
    /// say it after the fact: the time it took is remembered, and the next
    /// book opens with the word on the bar before the work starts.
    pub(crate) fn register_fonts_for_crengine(&mut self) -> Result<(), Error> {
        let slow = self.font_load_ms >= FONT_LOAD_SLOW_MS;
        if slow {
            self.set_loading(
                crate::LoadingSource::Fonts,
                Some(Loading::without_percent(tr(Msg::StatusFonts).to_string())),
            );
            self.render_ui()?;
        }
        let t = std::time::Instant::now();
        self.register_user_fonts_for_crengine();
        self.font_load_ms = crate::ms(t.elapsed()) as u64;
        if slow {
            self.set_loading(crate::LoadingSource::Fonts, None);
        }
        Ok(())
    }

    /// The UI family showing `family`'s name: its regular face, read once,
    /// or the UI font when that is large or unreadable.
    pub(crate) fn ui_family(&mut self, family: &Family) -> FamilyId {
        let regular = family.regular();
        #[cfg(feature = "moyue-engine")]
        if regular
            .path
            .starts_with(aristotle_render::moyue::KINDLE_SYSTEM_FONTS)
        {
            return FamilyId(0);
        }
        if let Some(id) = self.font_faces.get(&regular.path) {
            return *id;
        }
        let id = (regular.size <= PREVIEW_BYTES)
            .then(|| std::fs::read(&regular.path).ok())
            .flatten()
            .and_then(|bytes| {
                let fonts = &mut self.ui.text.fonts;
                let face = fonts
                    .add_face(aristotle_ui::text::FontData::Shared(std::sync::Arc::new(
                        bytes,
                    )))
                    .ok()?;
                fonts.add_family(&family.name, [Some(face), None, None, None])
            })
            .unwrap_or(FamilyId(0));
        self.font_faces.insert(regular.path.clone(), id);
        id
    }

    /// Applies a reading font chosen on a list that is not the reader's own
    /// (the settings typeset panel). The page is laid out again only when
    /// the book next opens; nothing on the panel needs a live preview.
    pub(crate) fn apply_reading_font(&mut self, target: FontTarget, name: &str) {
        let data = self.lib.data_dir().to_path_buf();
        let default = match target {
            FontTarget::Latin => DEFAULT_LATIN,
            FontTarget::Cjk => DEFAULT_CJK,
        };
        let chosen = if name == default {
            Some((default.to_string(), None, 0))
        } else {
            let all = self.reading_families();
            all.iter().find(|f| f.name == name).and_then(|family| {
                let dir = prepare(&data, family).ok()?;
                let ui = self.ui_family(family).0 as usize;
                Some((
                    family.name.clone(),
                    Some(dir.to_string_lossy().into_owned()),
                    ui,
                ))
            })
        };
        let Some((name, dir, ui)) = chosen else {
            return;
        };
        match target {
            FontTarget::Latin => {
                self.prefs.font_latin = name;
                self.prefs.font_dir = dir;
                self.prefs.font_ui = ui;
            }
            FontTarget::Cjk => {
                self.prefs.font_cjk = name;
                self.prefs.font_cjk_dir = dir;
                self.prefs.font_cjk_ui = ui;
            }
        }
        self.save_prefs();
        self.register_user_fonts_for_crengine();
    }

    /// The list of fonts, from the menu's font row: default, then the
    /// user's families. One full update.
    pub(crate) fn open_fonts(&mut self, target: FontTarget) -> Result<(), Error> {
        let t = std::time::Instant::now();
        let default_name = match target {
            FontTarget::Latin => DEFAULT_LATIN,
            FontTarget::Cjk => DEFAULT_CJK,
        };
        let families: Vec<Family> = self
            .reading_families()
            .into_iter()
            .filter(|f| f.name != default_name)
            .collect();
        let in_use = match target {
            FontTarget::Latin => self.prefs.font_latin_in_use().to_string(),
            FontTarget::Cjk => self.prefs.font_cjk_in_use().to_string(),
        };
        let mark = |name: &str, meta: Option<&str>| {
            let used = (name == in_use).then(|| tr(Msg::ReaderFontInUse));
            let parts: Vec<&str> = meta.into_iter().chain(used).collect();
            (!parts.is_empty()).then(|| parts.join(" · "))
        };
        let mut rows = vec![FontRow {
            // The list shows the friendly name; picking still uses the
            // underlying family through `Pick`.
            name: chinese_display_name(default_name, None),
            meta: mark(default_name, Some(tr(Msg::ReaderFontBuiltIn))),
            ui: Some(FamilyId(0)),
            pick: Some(Pick::Default),
        }];
        let registered = if aristotle_render::book::horizontal_epub_engine()
            == aristotle_render::book::Engine::Moyue
        {
            Vec::new() // The v2 catalog has already validated the listed families.
        } else {
            registered_crengine_faces()
        };
        for f in &families {
            let ui = self.ui_family(f);
            let status = if registered.is_empty()
                || registered.iter().any(|r| r.eq_ignore_ascii_case(&f.name))
            {
                Some(tr(Msg::FontStatusEffective))
            } else {
                Some(tr(Msg::FontStatusNotRegistered))
            };
            let display_name = if f.display_name.is_empty() {
                chinese_display_name(&f.name, None)
            } else {
                f.display_name.clone()
            };
            rows.push(FontRow {
                name: display_name,
                meta: mark(&f.name, status),
                ui: Some(ui),
                pick: Some(Pick::Family(Box::new(f.clone()))),
            });
        }
        if families.is_empty() {
            rows.push(FontRow {
                name: tr(Msg::ReaderFontsHint).into(),
                meta: None,
                ui: None,
                pick: None,
            });
        }
        perf!(
            "fonts: {} families listed in {:.0} ms for {:?}",
            families.len(),
            crate::ms(t.elapsed()),
            target
        );
        let Screen::Reader(r) = &mut self.screen else {
            return Ok(());
        };
        r.overlay = Overlay::Fonts {
            target,
            rows,
            page: 0,
        };
        r.menu_open = false;
        self.rebuild_reader(Refresh::Auto)?;
        self.present_full()
    }

    /// A row of the font list tapped: lay the book out in that font and show
    /// it under the menu, in one full update. The tapped row's outline is
    /// the acknowledgement meanwhile.
    pub(crate) fn pick_font(&mut self, i: usize) -> Result<(), Error> {
        let Screen::Reader(r) = &mut self.screen else {
            return Ok(());
        };
        let Overlay::Fonts { target, rows, .. } = &r.overlay else {
            return Ok(());
        };
        let target = *target;
        let Some(pick) = rows.get(i).and_then(|row| row.pick.as_ref()) else {
            return Ok(());
        };
        let default_name = match target {
            FontTarget::Latin => DEFAULT_LATIN,
            FontTarget::Cjk => DEFAULT_CJK,
        };
        let data = self.lib.data_dir().to_path_buf();
        let (name, dir, ui) = match pick {
            Pick::Default => (default_name.to_string(), None, FamilyId(0)),
            Pick::Family(f) => {
                let f = (**f).clone();
                match prepare(&data, &f) {
                    Ok(dir) => {
                        let ui = self.ui_family(&f);
                        (f.name, Some(dir.to_string_lossy().into_owned()), ui)
                    }
                    Err(e) => {
                        eprintln!("aristotle: can't prepare the font {}: {e}", f.name);
                        return self.fonts_back();
                    }
                }
            }
        };
        let already_in_use = match target {
            FontTarget::Latin => name == self.prefs.font_latin_in_use(),
            FontTarget::Cjk => name == self.prefs.font_cjk_in_use(),
        };
        if already_in_use {
            return self.fonts_back();
        }
        match target {
            FontTarget::Latin => {
                self.prefs.font_latin = name;
                self.prefs.font_dir = dir;
                self.prefs.font_ui = ui.0 as usize;
            }
            FontTarget::Cjk => {
                self.prefs.font_cjk = name;
                self.prefs.font_cjk_dir = dir;
                self.prefs.font_cjk_ui = ui.0 as usize;
            }
        }
        self.save_prefs();
        self.register_user_fonts_for_crengine();
        let Screen::Reader(r) = &mut self.screen else {
            return Ok(());
        };
        r.overlay = Overlay::None;
        r.nodes = Default::default();
        r.menu_open = true;
        r.gestures.reset();
        let mut settings = r.settings;
        settings.family = self.prefs.font_ui;
        settings.cjk_family = self.prefs.font_cjk_ui;
        self.request_restyle(settings)
    }

    /// "Back" from the font list: the menu over the page, in one full
    /// update.
    pub(crate) fn fonts_back(&mut self) -> Result<(), Error> {
        let Screen::Reader(r) = &mut self.screen else {
            return Ok(());
        };
        r.overlay = Overlay::None;
        r.menu_open = true;
        r.gestures.reset();
        self.rebuild_reader(Refresh::Auto)?;
        let Screen::Reader(r) = &mut self.screen else {
            return Ok(());
        };
        let page = r.session.page(r.session.current)?;
        crate::fit_menu(
            &mut self.ui,
            &self.styles,
            &r.session.title,
            &r.settings,
            &page,
            &mut r.menu,
            &mut r.page_node,
            &mut r.nav,
            &mut r.progress,
        );
        crate::update_menu_labels(&mut self.ui, r, self.readest.manual_message.as_deref());
        self.present_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../aristotle-ui/assets/fonts");

    fn scanned(path: &str, family: &str, style: &str) -> Scanned {
        Scanned {
            path: PathBuf::from(path),
            size: 1,
            mtime: 0,
            family: family.into(),
            style: style.into(),
            display_name: None,
        }
    }

    fn slots(f: &Family) -> Vec<Option<&str>> {
        f.faces
            .iter()
            .map(|f| f.as_ref().map(|f| f.path.to_str().unwrap()))
            .collect()
    }

    #[test]
    fn styles_and_file_names_give_slots() {
        assert_eq!(slot_of_style("Regular"), Some(0));
        assert_eq!(slot_of_style("Bold Italic"), Some(3));
        assert_eq!(slot_of_style("Oblique"), Some(1));
        assert_eq!(slot_of_style("Light"), None);
        assert_eq!(
            slot_of_file_name(Path::new("a/Foo-BoldItalic.otf")),
            Some(3)
        );
        assert_eq!(slot_of_file_name(Path::new("Foo_Italic.ttf")), Some(1));
        assert_eq!(slot_of_file_name(Path::new("Foo.ttf")), None);
    }

    #[test]
    fn grouping_by_name_table() {
        let fams = group(vec![
            scanned("x/b.ttf", "Foo", "Bold"),
            scanned("x/a.ttf", "Foo", "Regular"),
            scanned("x/m.ttf", "Foo", "Medium"),
            scanned("x/i.ttf", "Foo", "Italic"),
            scanned("x/l.ttf", "Foo", "Light"),
            // A style name only the file name explains.
            scanned("x/Foo-BoldItalic.ttf", "Foo", "Heavy Slanted"),
            // No regular face among several: left out.
            scanned("x/bar-i.ttf", "Bar", "Italic"),
            scanned("x/bar-b.ttf", "Bar", "Bold"),
            // A single file of any style serves as regular.
            scanned("x/one.ttf", "Solo", "Light"),
        ]);
        let names: Vec<_> = fams.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Foo", "Solo"]);
        assert_eq!(
            slots(&fams[0]),
            [
                Some("x/a.ttf"),
                Some("x/i.ttf"),
                Some("x/b.ttf"),
                Some("x/Foo-BoldItalic.ttf")
            ]
        );
        // Plato would not take "Heavy Slanted" as bold italic: not copied.
        let plato: Vec<usize> = fams[0].for_plato().iter().map(|(s, _)| *s).collect();
        assert_eq!(plato, [0, 1, 2]);
        // A regular Plato would not find goes alone.
        let normal = group(vec![
            scanned("y/n.ttf", "Baz", "Normal"),
            scanned("y/i.ttf", "Baz", "Italic"),
        ]);
        assert_eq!(normal[0].for_plato().len(), 1);
    }

    /// The OFL fonts in the repository, copied under other names, a broken
    /// file, an italic without its regular and a file that is too large.
    #[test]
    fn scanning_a_folder_of_real_fonts() {
        let dir = crate::testdir("fonts-scan");
        let user = dir.join("fonts");
        std::fs::create_dir_all(&user).unwrap();
        let assets = Path::new(ASSETS);
        for (from, to) in [
            ("Charis-Regular.ttf", "c1.ttf"),
            ("Charis-Italic.ttf", "c2.TTF"),
            ("GentiumBook-Italic.ttf", "gentium.otf"),
            ("Literata-Regular.ttf", "lit.ttf"),
            ("Literata-Bold.ttf", "lit-b.ttf"),
            ("Literata-BoldItalic.ttf", "lit-bi.ttf"),
        ] {
            std::fs::copy(assets.join(from), user.join(to)).unwrap();
        }
        std::fs::write(user.join("broken.ttf"), b"not a font").unwrap();
        std::fs::write(user.join("notes.txt"), b"x").unwrap();
        std::fs::copy(assets.join("Charis-Regular.ttf"), user.join("._c1.ttf")).unwrap();
        let big = std::fs::File::create(user.join("huge.ttf")).unwrap();
        big.set_len(MAX_BYTES + 1).unwrap();

        let fams = families(&dir, &user);
        let names: Vec<_> = fams.iter().map(|f| f.name.as_str()).collect();
        // Gentium Book has only its italic here.
        assert_eq!(names, ["Charis", "Literata"]);
        let charis = &fams[0];
        assert!(charis.faces[0].as_ref().unwrap().path.ends_with("c1.ttf"));
        assert!(charis.faces[1].as_ref().unwrap().path.ends_with("c2.TTF"));
        assert!(charis.faces[2].is_none());
        let lit = &fams[1];
        assert!(lit.faces[1].is_none() && lit.faces[2].is_some() && lit.faces[3].is_some());

        // The list is cached until the folder changes.
        assert!(dir.join(LIST_FILE).exists());
        assert_eq!(families(&dir, &user), fams);
        std::fs::copy(
            assets.join("GentiumBook-Regular.ttf"),
            user.join("gentium-r.ttf"),
        )
        .unwrap();
        let names: Vec<_> = families(&dir, &user).into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["Charis", "Gentium Book", "Literata"]);
        assert!(families(&dir, &dir.join("absent")).is_empty());
    }

    /// The copy holds the faces under fixed names; Plato loads the family
    /// from it with its italic; a changed source gets a new folder and the
    /// old one goes.
    #[test]
    fn prepared_folder_loads_in_plato() {
        use aristotle_render::plato_core::font::FontFamily;
        let dir = crate::testdir("fonts-prepare");
        let user = dir.join("fonts");
        std::fs::create_dir_all(&user).unwrap();
        let assets = Path::new(ASSETS);
        std::fs::copy(assets.join("Charis-Regular.ttf"), user.join("one.ttf")).unwrap();
        std::fs::copy(assets.join("Charis-Italic.ttf"), user.join("two.ttf")).unwrap();
        let p = resolve(&dir, &user, "Charis").unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&p)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["Charis-Italic.ttf", "Charis-Regular.ttf"]);
        let fam = FontFamily::from_name("Charis", &p).expect("Plato loads the copy");
        assert_eq!(fam.italic.style_name(), Some("Italic"));
        assert_eq!(resolve(&dir, &user, "Charis").unwrap(), p, "made once");
        assert!(resolve(&dir, &user, "Nothing").is_none());

        // Replace the italic: a new folder, the old one removed.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::copy(assets.join("Charis-Regular.ttf"), user.join("two.ttf")).unwrap();
        let q = resolve(&dir, &user, "Charis").unwrap();
        assert_ne!(p, q);
        assert!(!p.exists());
    }

    #[test]
    fn font_knowledge_base_classifies_chinese_and_western_fonts() {
        for cjk in [
            "LXGW WenKai Lite",
            "LXGW WenKai Screen",
            "Source Han Serif CN",
            "Source Han Sans CN",
            "Zhuque Fangsong",
            "Noto Serif SC",
            "Noto Sans CJK TC",
            "FZShuSong-Z01",
            "HYQiHei-55S",
            "SimSun",
            "PingFang SC",
            "MiSans",
            "Alibaba PuHuiTi 3.0",
            "KingHwa_OldSong",
            "霞鹜文楷",
            "方正书宋",
            "Sarasa Gothic SC",
        ] {
            assert_eq!(
                classify_font_name(cjk),
                FontScript::Cjk,
                "{cjk} should be classified as CJK"
            );
        }
        for latin in [
            "Literata",
            "Charis",
            "Gentium Book",
            "Bookerly",
            "Georgia",
            "Baskerville",
            "Century Gothic",
            "Franklin Gothic",
            "EB Garamond",
            "Merriweather",
            "Source Serif 4",
            "Noto Serif",
            "Inter",
            "Roboto",
        ] {
            assert_eq!(
                classify_font_name(latin),
                FontScript::Latin,
                "{latin} should be classified as Latin"
            );
        }
    }

    // --- SFNT name table and cmap probes -------------------------------

    fn push_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn utf16be(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>()
    }

    /// A format-0 `name` table with the given (platform, encoding, language,
    /// nameID, text) records.
    fn name_table(records: &[(u16, u16, u16, u16, &str)]) -> Vec<u8> {
        let mut storage = Vec::new();
        let mut rows = Vec::new();
        for &(platform, encoding, language, name_id, text) in records {
            let bytes = utf16be(text);
            rows.push((
                platform,
                encoding,
                language,
                name_id,
                storage.len() as u16,
                bytes.len() as u16,
            ));
            storage.extend_from_slice(&bytes);
        }
        let mut out = Vec::new();
        push_u16(&mut out, 0);
        push_u16(&mut out, rows.len() as u16);
        push_u16(&mut out, 6 + rows.len() as u16 * 12);
        for (platform, encoding, language, name_id, offset, length) in rows {
            push_u16(&mut out, platform);
            push_u16(&mut out, encoding);
            push_u16(&mut out, language);
            push_u16(&mut out, name_id);
            push_u16(&mut out, length);
            push_u16(&mut out, offset);
        }
        out.extend_from_slice(&storage);
        out
    }

    /// Append one SFNT face (header, table directory, table data) to `out`.
    fn append_face(out: &mut Vec<u8>, tables: &[(&[u8; 4], Vec<u8>)]) {
        let count = tables.len() as u16;
        let base = out.len();
        out.extend_from_slice(&[0, 1, 0, 0]);
        push_u16(out, count);
        push_u16(out, 0);
        push_u16(out, 0);
        push_u16(out, 0);
        let directory_end = base + 12 + tables.len() * 16;
        let mut offset = directory_end;
        let mut rows = Vec::new();
        for (tag, data) in tables {
            rows.push((**tag, offset as u32, data.len() as u32));
            offset += data.len();
            offset = (offset + 3) & !3;
        }
        for (tag, offset, length) in rows {
            out.extend_from_slice(&tag);
            push_u32(out, 0);
            push_u32(out, offset);
            push_u32(out, length);
        }
        for (_, data) in tables {
            out.extend_from_slice(data);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
    }

    fn sfnt_font(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        append_face(&mut out, tables);
        out
    }

    fn ttc_font(faces: &[Vec<(&[u8; 4], Vec<u8>)>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"ttcf");
        push_u32(&mut out, 0x0001_0000);
        push_u32(&mut out, faces.len() as u32);
        for _ in faces {
            push_u32(&mut out, 0);
        }
        for (index, face) in faces.iter().enumerate() {
            let offset = out.len() as u32;
            out[12 + index * 4..16 + index * 4].copy_from_slice(&offset.to_be_bytes());
            append_face(&mut out, face);
        }
        out
    }

    fn cmap_table(platform: u16, encoding: u16, subtable: Vec<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        push_u16(&mut out, 0);
        push_u16(&mut out, 1);
        push_u16(&mut out, platform);
        push_u16(&mut out, encoding);
        push_u32(&mut out, 12);
        out.extend_from_slice(&subtable);
        out
    }

    fn cmap_format4(pairs: &[(u16, u16)]) -> Vec<u8> {
        let mut segments: Vec<(u16, u16, i16)> = pairs
            .iter()
            .map(|&(code, glyph)| (code, code, (i32::from(glyph) - i32::from(code)) as i16))
            .collect();
        segments.sort();
        let count = segments.len() + 1;
        let seg_x2 = (count * 2) as u16;
        let mut out = Vec::new();
        push_u16(&mut out, 4);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, seg_x2);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        for (end, ..) in &segments {
            push_u16(&mut out, *end);
        }
        push_u16(&mut out, 0xFFFF);
        push_u16(&mut out, 0);
        for (start, ..) in &segments {
            push_u16(&mut out, *start);
        }
        push_u16(&mut out, 0xFFFF);
        for (.., delta) in &segments {
            push_u16(&mut out, *delta as u16);
        }
        push_u16(&mut out, 1);
        for _ in 0..count {
            push_u16(&mut out, 0);
        }
        let length = out.len() as u16;
        out[2..4].copy_from_slice(&length.to_be_bytes());
        out
    }

    fn cmap_format12(pairs: &[(u32, u32)]) -> Vec<u8> {
        let mut groups = pairs.to_vec();
        groups.sort();
        let mut out = Vec::new();
        push_u16(&mut out, 12);
        push_u16(&mut out, 0);
        push_u32(&mut out, 16 + groups.len() as u32 * 12);
        push_u32(&mut out, 0);
        push_u32(&mut out, groups.len() as u32);
        for (code, glyph) in groups {
            push_u32(&mut out, code);
            push_u32(&mut out, code);
            push_u32(&mut out, glyph);
        }
        out
    }

    fn os2_table(cjk_bits: bool) -> Vec<u8> {
        // Version 4 is 96 bytes, the common real-world size; the parser reads
        // the 86-byte prefix it needs.
        let mut out = vec![0u8; 96];
        out[0..2].copy_from_slice(&4u16.to_be_bytes());
        if cjk_bits {
            out[46..50].copy_from_slice(&(1u32 << 27).to_be_bytes());
            out[78..82].copy_from_slice(&((1u32 << 18) | (1u32 << 20)).to_be_bytes());
        }
        out
    }

    fn write_font(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn family_at(name: &str, path: PathBuf) -> Family {
        Family {
            name: name.to_owned(),
            display_name: name.to_owned(),
            script: None,
            faces: [
                Some(Face {
                    path,
                    style: "Regular".to_owned(),
                    size: 1,
                    mtime: 0,
                }),
                None,
                None,
                None,
            ],
        }
    }

    #[test]
    fn sfnt_name_table_prefers_simplified_chinese_typographic_name() {
        use std::fs;
        let dir = crate::testdir("fonts-sfnt-name");
        let bytes = sfnt_font(&[(
            b"name",
            name_table(&[
                (3, 1, 0x0409, 1, "Songti SC"),
                (3, 1, 0x0409, 16, "Songti SC"),
                (3, 1, 0x0404, 16, "宋體-簡"),
                (3, 1, 0x0804, 1, "宋体-简"),
                (3, 1, 0x0804, 16, "宋体-简"),
            ]),
        )]);
        let path = write_font(&dir, "songti.ttf", &bytes);
        let names = sfnt_names(&path).expect("names");
        assert_eq!(names.chinese.as_deref(), Some("宋体-简"));
        assert_eq!(names.family.as_deref(), Some("Songti SC"));
        assert_eq!(chinese_display_name("Songti SC", Some(&names)), "宋体-简");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sfnt_name_table_falls_back_to_family_id_and_traditional_chinese() {
        let dir = crate::testdir("fonts-sfnt-fallback");
        let bytes = sfnt_font(&[(
            b"name",
            name_table(&[(3, 1, 0x0409, 1, "MingLiU"), (3, 1, 0x0404, 1, "細明體")]),
        )]);
        let path = write_font(&dir, "mingliu.ttf", &bytes);
        let names = sfnt_names(&path).expect("names");
        assert_eq!(names.chinese.as_deref(), Some("細明體"));
        assert_eq!(names.family.as_deref(), Some("MingLiU"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sfnt_name_table_reads_every_ttc_face() {
        let dir = crate::testdir("fonts-sfnt-ttc");
        let bytes = ttc_font(&[
            vec![(
                b"name",
                name_table(&[(3, 1, 0x0409, 1, "Klee One"), (3, 1, 0x0411, 16, "クレー")]),
            )],
            vec![(
                b"name",
                name_table(&[(3, 1, 0x0409, 1, "KaiTi"), (3, 1, 0x0804, 16, "楷体")]),
            )],
        ]);
        let path = write_font(&dir, "collection.ttc", &bytes);
        let names = sfnt_names(&path).expect("names");
        assert_eq!(names.chinese.as_deref(), Some("楷体"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chinese_display_name_maps_common_packages_and_tidies_the_rest() {
        for (family, chinese) in [
            ("LXGW WenKai", "霞鹜文楷"),
            ("LXGW WenKai Lite", "霞鹜文楷"),
            ("Noto Sans SC", "思源黑体"),
            ("Noto Serif SC", "思源宋体"),
            ("Noto Sans CJK SC", "思源黑体"),
            ("Source Han Sans CN", "思源黑体"),
            ("Source Han Serif CN", "思源宋体"),
            ("FZShuSong-Z01", "方正书宋"),
            ("PingFang SC", "苹方"),
            ("SimSun", "宋体"),
            ("SimHei", "黑体"),
            ("KaiTi", "楷体"),
            ("FangSong", "仿宋"),
            ("Zhuque Fangsong", "朱雀仿宋"),
            ("MiSans VF", "小米兰亭"),
            ("HarmonyOS Sans SC", "鸿蒙黑体"),
            ("KingHwa_OldSong", "京华老宋体"),
            ("Sarasa Gothic SC", "更纱黑体"),
            ("霞鹜文楷", "霞鹜文楷"),
            ("Literata", "Literata"),
            ("Some_Font-Lite", "Some Font Lite"),
        ] {
            assert_eq!(chinese_display_name(family, None), chinese, "{family}");
        }
        let names = SfntNames {
            family: Some("Songti SC".into()),
            chinese: Some("宋体-简".into()),
        };
        assert_eq!(chinese_display_name("Songti SC", Some(&names)), "宋体-简");
    }

    #[test]
    fn scanned_display_names_reach_the_typeset_panel() {
        let family = family_at("Private Foundry Face", PathBuf::from("x/private.ttf"));
        let family = Family {
            display_name: "私家字坊体".into(),
            ..family
        };
        register_display_names(std::slice::from_ref(&family));
        aristotle_i18n::with_language("zh", || {
            assert_eq!(
                aristotle_ui::screens::typeset::display_font_name("Private Foundry Face"),
                "私家字坊体"
            );
        });
    }

    #[test]
    fn grouped_family_keeps_the_chinese_name_of_its_face() {
        let mut regular = scanned("x/a.ttf", "LXGW WenKai Lite", "Regular");
        regular.display_name = Some("霞鹜文楷".into());
        let mut bold = scanned("x/b.ttf", "LXGW WenKai Lite", "Bold");
        bold.display_name = None;
        let families = group(vec![regular, bold]);
        assert_eq!(families[0].display_name, "霞鹜文楷");
        let mapped = group(vec![scanned("x/n.ttf", "Noto Sans SC", "Regular")]);
        assert_eq!(mapped[0].display_name, "思源黑体");
    }

    /// The `cmap` Format 4 probes map every common Chinese character the
    /// classifier looks for; an unknown English package name becomes CJK.
    #[test]
    fn cmap_format4_probe_classifies_an_unknown_chinese_package() {
        let dir = crate::testdir("fonts-cmap4");
        let probes = [(0x4E00, 11), (0x4E2D, 12), (0x6587, 13), (0x7684, 14)];
        let bytes = sfnt_font(&[(b"cmap", cmap_table(3, 1, cmap_format4(&probes)))]);
        let path = write_font(&dir, "mystery.ttf", &bytes);
        assert_eq!(
            classify_family(&family_at("Mystery Sans", path)),
            FontScript::Cjk
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Format 12 covers the same codepoints through its group array.
    #[test]
    fn cmap_format12_probe_classifies_an_unknown_chinese_package() {
        let dir = crate::testdir("fonts-cmap12");
        let probes = [(0x4E00, 11), (0x4E2D, 12), (0x6587, 13), (0x7684, 14)];
        let bytes = sfnt_font(&[(b"cmap", cmap_table(3, 10, cmap_format12(&probes)))]);
        let path = write_font(&dir, "mystery12.ttf", &bytes);
        assert_eq!(
            classify_family(&family_at("Mystery Sans", path)),
            FontScript::Cjk
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A known Western name with no Chinese glyphs stays Latin even when the
    /// `OS/2` range bits claim wide coverage; actual coverage still wins.
    #[test]
    fn latin_names_stay_latin_without_chinese_glyphs() {
        let dir = crate::testdir("fonts-latin-cmap");
        let os2 = os2_table(true);
        let empty_with_name = sfnt_font(&[
            (b"cmap", cmap_table(3, 1, cmap_format4(&[(0x41, 5)]))),
            (b"OS/2", os2.clone()),
        ]);
        let literata = write_font(&dir, "literata.ttf", &empty_with_name);
        assert_eq!(
            classify_family(&family_at("Literata", literata)),
            FontScript::Latin
        );

        let os2_only = sfnt_font(&[(b"OS/2", os2.clone())]);
        let bookerly = write_font(&dir, "bookerly.ttf", &os2_only);
        assert_eq!(
            classify_family(&family_at("Bookerly", bookerly)),
            FontScript::Latin
        );
        let noto = write_font(&dir, "noto-serif.ttf", &os2_only);
        assert_eq!(
            classify_family(&family_at("Noto Serif", noto)),
            FontScript::Latin
        );

        let probes = [(0x4E00, 11), (0x4E2D, 12)];
        let covered = sfnt_font(&[(b"cmap", cmap_table(3, 1, cmap_format4(&probes)))]);
        let literata_cn = write_font(&dir, "literata-cn.ttf", &covered);
        assert_eq!(
            classify_family(&family_at("Literata SC", literata_cn)),
            FontScript::Cjk
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every face of a TTC is probed: a Chinese face after a Latin face makes
    /// the whole family CJK.
    #[test]
    fn ttc_any_face_with_chinese_glyphs_is_cjk() {
        let dir = crate::testdir("fonts-cmap-ttc");
        let probes = [(0x4E00, 11), (0x4E2D, 12)];
        let bytes = ttc_font(&[
            vec![(b"cmap", cmap_table(3, 1, cmap_format4(&[(0x41, 5)])))],
            vec![(b"cmap", cmap_table(3, 1, cmap_format4(&probes)))],
        ]);
        let path = write_font(&dir, "collection.ttc", &bytes);
        assert_eq!(
            classify_family(&family_at("Unknown Collection", path)),
            FontScript::Cjk
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without a usable cmap the `OS/2` declaration still classifies an
    /// unrecognized package name.
    #[test]
    fn os2_fallback_classifies_an_unknown_chinese_package() {
        let dir = crate::testdir("fonts-os2");
        let bytes = sfnt_font(&[(b"OS/2", os2_table(true))]);
        let path = write_font(&dir, "unknown.ttf", &bytes);
        assert_eq!(
            classify_family(&family_at("Mystery Serif", path)),
            FontScript::Cjk
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
