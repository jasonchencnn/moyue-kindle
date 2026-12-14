// SPDX-License-Identifier: AGPL-3.0-or-later
//! Device font registration for the Rust book engine.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use moyue_engine::{FontRegistry, MoyueEngine, ScriptConversion};
use plato_core::anyhow::{format_err, Error};

use crate::crengine::{font_paths, resolve_font_file, CJK_FACE, FONT_FILES, LATIN_FACE};
use crate::style::{CjkScript, Style};

/// Kindle firmware fonts, available without copying them to the user directory.
pub const KINDLE_SYSTEM_FONTS: &str = "/usr/java/lib/fonts";

/// Default Kindle and extension font directories scanned by `moyue-engine`.
pub const DEVICE_FONT_DIRS: &[&str] = &[
    "/mnt/us/fonts",
    KINDLE_SYSTEM_FONTS,
    "/mnt/us/extensions/aristotle/fonts",
    "/mnt/us/aristotle/data/fonts",
    "fonts",
];

#[derive(PartialEq, Eq)]
struct FontFile {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, i64, i64),
}

impl FontFile {
    fn new(path: PathBuf) -> Option<Self> {
        let meta = path.metadata().ok()?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        meta.is_file().then(|| Self {
            path,
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            identity: (meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }
}

struct FontIndex {
    dir: Option<PathBuf>,
    files: Vec<FontFile>,
    fonts: FontRegistry,
}

#[derive(Default)]
struct FontCatalog {
    dirs: BTreeSet<PathBuf>,
    files: BTreeSet<PathBuf>,
    indexes: VecDeque<FontIndex>,
}

impl FontCatalog {
    fn index(&mut self, dir: Option<PathBuf>) -> &FontRegistry {
        let paths = match &dir {
            Some(dir) => font_paths(dir),
            None => self.files.iter().cloned().collect(),
        };
        let files: Vec<_> = paths.into_iter().filter_map(FontFile::new).collect();
        let cached = self
            .indexes
            .iter()
            .position(|item| item.dir == dir)
            .and_then(|index| self.indexes.remove(index));
        let index = match cached {
            Some(index) if index.files == files => index,
            _ => {
                let mut fonts = FontRegistry::empty();
                for file in &files {
                    // One damaged font should not hide the other families in the directory.
                    if let Err(error) = fonts.register_font_file_faces(&file.path) {
                        eprintln!("aristotle-render: {}: {error}", file.path.display());
                    }
                }
                FontIndex { dir, files, fonts }
            }
        };
        // These indexes contain names and table metadata only, no loaded glyphs.
        self.indexes.truncate(15);
        self.indexes.push_front(index);
        &self.indexes[0].fonts
    }

    fn add_selected(&mut self, fonts: &mut FontRegistry, explicit: Option<&Path>, name: &str) {
        let mut dirs = Vec::new();
        dirs.extend(explicit.map(Path::to_owned));
        dirs.extend(self.dirs.iter().cloned());
        dirs.extend(DEVICE_FONT_DIRS.iter().map(PathBuf::from));
        let mut visited = HashSet::new();
        for dir in dirs {
            let Ok(dir) = dir.canonicalize() else {
                continue;
            };
            if visited.insert(dir.clone()) && fonts.add_matching_files(self.index(Some(dir)), name)
            {
                return;
            }
        }
        fonts.add_matching_files(self.index(None), name);
    }
}

fn catalog() -> std::sync::MutexGuard<'static, FontCatalog> {
    static CATALOG: OnceLock<Mutex<FontCatalog>> = OnceLock::new();
    CATALOG
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Register a font directory so `moyue-engine` can resolve faces from it.
pub fn register_font_dir(dir: &Path) {
    if let Ok(dir) = dir.canonicalize() {
        catalog().dirs.insert(dir);
    }
}

/// Register individual font files so `moyue-engine` can resolve faces from them.
pub fn register_fonts<P: AsRef<Path>>(paths: &[P]) {
    catalog().files.extend(
        paths
            .iter()
            .filter_map(|path| path.as_ref().canonicalize().ok()),
    );
}

#[cfg(feature = "crengine")]
pub(crate) fn add_font_dir(dir: &Path) {
    register_font_dir(dir);
}

#[cfg(feature = "crengine")]
pub(crate) fn add_font_files<P: AsRef<Path>>(paths: &[P]) {
    register_fonts(paths);
}

/// Names that can be resolved by v2 in this directory, for the font picker.
pub fn font_names(dir: &Path) -> HashSet<String> {
    dir.canonicalize().ok().map_or_else(HashSet::new, |dir| {
        catalog()
            .index(Some(dir))
            .registered_names()
            .map(str::to_owned)
            .collect()
    })
}

pub(crate) fn engine(style: &Style) -> Result<(MoyueEngine, String, Vec<String>), Error> {
    let mut fonts = FontRegistry::default();
    for path in FONT_FILES.iter().filter_map(|name| resolve_font_file(name)) {
        let alias = (path.file_name().and_then(|name| name.to_str())
            == Some("DejaVuSans-Symbols.ttf"))
        .then_some(CJK_FACE);
        fonts
            .register_font_file(&path, 0, alias)
            .map_err(|e| format_err!("{}: {e}", path.display()))?;
    }
    // Keep the catalog file-backed: the engine loads outlines only for faces it uses.
    {
        let mut catalog = catalog();
        let mut dirs: Vec<PathBuf> = catalog.dirs.iter().cloned().collect();
        dirs.extend(DEVICE_FONT_DIRS.iter().map(PathBuf::from));
        let mut visited = HashSet::new();
        for dir in dirs {
            if let Ok(dir) = dir.canonicalize() {
                if visited.insert(dir.clone()) {
                    let index = catalog.index(Some(dir));
                    for family in index.registered_names() {
                        fonts.add_matching_files(index, family);
                    }
                }
            }
        }
        let explicit_index = catalog.index(None);
        for family in explicit_index.registered_names() {
            fonts.add_matching_files(explicit_index, family);
        }
    }
    let face = if style.font_family.is_empty() {
        LATIN_FACE
    } else {
        &style.font_family
    };
    if !face.eq_ignore_ascii_case(LATIN_FACE) {
        catalog().add_selected(&mut fonts, Some(Path::new(&style.font_dir)), face);
    }
    let mut fallback = Vec::new();
    if !style.cjk_font_family.is_empty() {
        let cjk = &style.cjk_font_family;
        if !cjk.eq_ignore_ascii_case(CJK_FACE) {
            let dir = style.cjk_font_dir.as_deref().unwrap_or(&style.font_dir);
            catalog().add_selected(&mut fonts, Some(Path::new(dir)), cjk);
        }
        fonts.set_cjk_family(cjk);
        fallback.push(cjk.clone());
    }
    fallback.extend(
        [
            "Noto Sans CJK SC",
            "Noto Serif CJK SC",
            "Droid Sans Fallback",
            "Songti SC",
            "SimSun",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    fallback.push(CJK_FACE.to_owned());
    fallback.push(LATIN_FACE.to_owned());
    let script = match style.cjk_script {
        CjkScript::Original => ScriptConversion::None,
        CjkScript::Simplified => ScriptConversion::ToSimplified,
        CjkScript::Traditional => ScriptConversion::ToTraditional,
    };
    Ok((
        MoyueEngine::new(Arc::new(fonts))
            .with_reader_css_defaults()
            .with_script_conversion(script),
        face.to_owned(),
        fallback,
    ))
}
