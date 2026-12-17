mod sfnt;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, Metadata};
use std::hash::{Hash, Hasher};
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::SystemTime;

use inkread_engine::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) type SharedFace = Arc<Face>;

const EMBEDDED_FONT_BYTES: usize = 16 * 1024 * 1024;
const EMBEDDED_FONT_ENTRIES: usize = 256;
const FACE_CHAR_CACHE_ENTRIES: usize = 8192;
#[cfg(any(target_os = "android", test))]
const MAX_ANDROID_EXTRA_FILES: usize = 32;
const MAX_ANDROID_CJK_FALLBACKS: usize = 6;
const MAX_ANDROID_LATIN_FALLBACKS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum FontSource {
    Registered(u32),
    System(u32),
    Embedded(String),
    Android(u32),
}

pub(crate) struct Face {
    data: Vec<u8>,
    index: u32,
    pub(crate) id: u64,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    char_metrics: RwLock<HashMap<char, Option<(u16, f32)>>>,
}

impl Face {
    fn new(data: Vec<u8>, index: u32) -> Result<Self> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let parsed = ttf_parser::Face::parse(&data, index).map_err(font_error)?;
        let weight = parsed.weight().to_number();
        let italic = parsed.is_italic();
        Ok(Self {
            data,
            index,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            weight,
            italic,
            char_metrics: RwLock::new(HashMap::new()),
        })
    }

    pub(crate) fn parsed(&self) -> Option<ttf_parser::Face<'_>> {
        ttf_parser::Face::parse(&self.data, self.index).ok()
    }

    pub(crate) fn lookup_char(&self, c: char) -> Option<Option<(u16, f32)>> {
        self.char_metrics.read().ok()?.get(&c).copied()
    }

    pub(crate) fn warm_chars(&self, chars: impl IntoIterator<Item = char>) {
        let missing: Vec<char> = {
            let Ok(cache) = self.char_metrics.read() else {
                return;
            };
            chars
                .into_iter()
                .filter(|c| !cache.contains_key(c))
                .collect()
        };
        if missing.is_empty() {
            return;
        }
        let Some(font) = self.parsed() else {
            return;
        };
        let em = f32::from(font.units_per_em());
        let Ok(mut cache) = self.char_metrics.write() else {
            return;
        };
        if cache.len() + missing.len() > FACE_CHAR_CACHE_ENTRIES {
            cache.clear();
        }
        for c in missing {
            cache.entry(c).or_insert_with(|| {
                let id = font.glyph_index(c)?;
                let advance = f32::from(font.glyph_hor_advance(id).unwrap_or(0)) / em;
                Some((id.0, advance))
            });
        }
    }

    pub(crate) fn lookup_or_warm_char(&self, c: char) -> Option<(u16, f32)> {
        if let Some(cached) = self.lookup_char(c) {
            return cached;
        }
        self.warm_chars(std::iter::once(c));
        self.lookup_char(c).flatten()
    }

    pub(crate) fn supports_parsed(font: &ttf_parser::Face<'_>, value: &str) -> bool {
        value
            .chars()
            .all(|c| c.is_control() || c == '\u{200d}' || font.glyph_index(c).is_some())
    }

    pub(crate) fn simple_parsed(font: &ttf_parser::Face<'_>, value: &str) -> Vec<ShapedGlyph> {
        let em = f32::from(font.units_per_em());
        value
            .chars()
            .filter_map(|c| {
                let id = font.glyph_index(c)?;
                Some(ShapedGlyph {
                    id: id.0,
                    advance: f32::from(font.glyph_hor_advance(id).unwrap_or(0)) / em,
                    x: 0.0,
                    y: 0.0,
                })
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn simple(&self, value: &str) -> Vec<ShapedGlyph> {
        let Some(font) = self.parsed() else {
            return Vec::new();
        };
        Self::simple_parsed(&font, value)
    }

    pub(crate) fn shape(&self, value: &str, vertical: bool) -> Vec<ShapedGlyph> {
        let Some(face) = rustybuzz::Face::from_slice(&self.data, self.index) else {
            return Vec::new();
        };
        let units = f32::from(face.units_per_em() as u16);
        let mut input = rustybuzz::UnicodeBuffer::new();
        input.push_str(value);
        if vertical {
            input.set_direction(rustybuzz::Direction::TopToBottom);
        }
        input.guess_segment_properties();
        let shaped = rustybuzz::shape(&face, &[], input);
        shaped
            .glyph_infos()
            .iter()
            .zip(shaped.glyph_positions())
            .map(|(info, position)| ShapedGlyph {
                id: info.glyph_id as u16,
                advance: if vertical {
                    -position.y_advance
                } else {
                    position.x_advance
                } as f32
                    / units,
                x: position.x_offset as f32 / units,
                y: position.y_offset as f32 / units,
            })
            .collect()
    }
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct ShapedGlyph {
    pub(crate) id: u16,
    pub(crate) advance: f32,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

#[derive(Clone)]
struct Registration {
    metadata: FaceMetadata,
    index: u32,
    digest: [u8; 32],
    file: Option<PathFont>,
    face: OnceLock<Option<SharedFace>>,
}

impl Registration {
    fn face(&self) -> Option<SharedFace> {
        self.face
            .get_or_init(|| Some(Arc::new(self.file.as_ref()?.load().ok()?)))
            .clone()
    }
}

#[derive(Clone)]
struct FaceMetadata {
    families: Vec<String>,
    display_family: Option<String>,
    cjk_rank: u8,
    weight: u16,
    italic: bool,
}

impl FaceMetadata {
    fn new(parsed: ttf_parser::Face<'_>, alias: Option<&str>) -> Self {
        let has_cjk = ['中', '国', '體', '汉', '語']
            .into_iter()
            .filter(|&character| parsed.glyph_index(character).is_some())
            .count()
            >= 2;
        Self::from_parts(parsed, alias, || Ok(has_cjk)).unwrap_or_else(|_| Self {
            families: Vec::new(),
            display_family: None,
            cjk_rank: 2,
            weight: 400,
            italic: false,
        })
    }

    fn from_parts(
        parsed: ttf_parser::Face<'_>,
        alias: Option<&str>,
        mut has_cjk: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<Self> {
        use ttf_parser::name_id::*;

        let names: Vec<_> = parsed
            .names()
            .into_iter()
            .filter(|name| {
                matches!(
                    name.name_id,
                    FAMILY
                        | TYPOGRAPHIC_FAMILY
                        | WWS_FAMILY
                        | FULL_NAME
                        | COMPATIBLE_FULL
                        | POST_SCRIPT_NAME
                )
            })
            .filter_map(|record| {
                let name = decode_name(record)?;
                let name = name.trim();
                if name.is_empty() {
                    return None;
                }
                let kind = match record.name_id {
                    TYPOGRAPHIC_FAMILY => 0,
                    FAMILY => 1,
                    WWS_FAMILY => 2,
                    _ => 3,
                };
                let localized = !matches!(record.language_id, 0 | 0x0409);
                Some(((kind, localized), name.to_owned()))
            })
            .collect();
        let alias = alias.map(str::trim).filter(|name| !name.is_empty());
        let display_family = names
            .iter()
            .min_by_key(|(priority, _)| *priority)
            .map(|(_, name)| name.clone())
            .or_else(|| alias.map(str::to_owned));
        let mut families: Vec<_> = names
            .iter()
            .map(|(_, name)| name.to_lowercase())
            .chain(alias.map(str::to_lowercase))
            .collect();
        families.sort_unstable();
        families.dedup();
        let simplified = families.iter().any(|name| {
            name.split([' ', '-', '_'])
                .any(|part| matches!(part, "sc" | "cn" | "chs"))
                || [
                    "cjk sc",
                    "simplified chinese",
                    "简体",
                    "简中",
                    "sanssc",
                    "serifsc",
                ]
                .iter()
                .any(|part| name.contains(part))
        });
        let cjk_rank = if simplified {
            0
        } else if has_cjk()? {
            1
        } else {
            2
        };
        Ok(Self {
            families,
            display_family,
            cjk_rank,
            weight: parsed.weight().to_number(),
            italic: parsed.is_italic(),
        })
    }
}

fn decode_name(name: ttf_parser::name::Name<'_>) -> Option<String> {
    use ttf_parser::PlatformId;

    let encoding = match (name.platform_id, name.encoding_id) {
        (PlatformId::Windows, 3) => encoding_rs::GBK,
        (PlatformId::Windows, 4) => encoding_rs::BIG5,
        (PlatformId::Windows, 5) => encoding_rs::EUC_KR,
        (PlatformId::Windows, _) | (PlatformId::Unicode, _) => encoding_rs::UTF_16BE,
        (PlatformId::Macintosh, 0) => encoding_rs::MACINTOSH,
        _ => return None,
    };
    encoding
        .decode_without_bom_handling_and_without_replacement(name.name)
        .map(|name| name.into_owned())
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FileStamp {
    length: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl FileStamp {
    fn new(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            length: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            identity: (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ),
        }
    }

    fn check(&self, file: &File) -> io::Result<()> {
        if *self != Self::new(&file.metadata()?) {
            return Err(io::Error::other("font file changed after registration"));
        }
        Ok(())
    }
}

#[derive(Clone)]
struct PathFont {
    path: PathBuf,
    index: u32,
    stamp: FileStamp,
}

impl PathFont {
    fn load(&self) -> Result<Face> {
        let mut input = File::open(&self.path).map_err(font_error)?;
        self.stamp.check(&input).map_err(font_error)?;
        let bytes = load_file(&mut input, self.stamp.length, self.index)?;
        self.stamp.check(&input).map_err(font_error)?;
        Face::new(bytes, 0)
    }
}

fn load_file(input: &mut File, length: u64, index: u32) -> Result<Vec<u8>> {
    sfnt::Directory::read(input, length, index)
        .and_then(|directory| directory.load(input, length))
        .map_err(font_error)
}

fn font_error(error: impl std::fmt::Display) -> Error {
    Error::Engine(error.to_string())
}

fn font_file_error(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => font_error(error),
        _ => Error::Open(error.to_string()),
    }
}

fn compact(bytes: Vec<u8>, index: u32) -> Result<Vec<u8>> {
    if !sfnt::is_collection(&bytes) {
        return Ok(bytes);
    }
    let length = bytes.len() as u64;
    let mut input = Cursor::new(bytes);
    sfnt::Directory::read(&mut input, length, index)
        .and_then(|directory| directory.load(&mut input, length))
        .map_err(font_error)
}

#[derive(Clone)]
struct SystemFace {
    name: &'static str,
    path: PathBuf,
    face: OnceLock<Option<SharedFace>>,
}

#[derive(Default)]
struct EmbeddedFonts {
    faces: VecDeque<(String, Option<SharedFace>)>,
    bytes: usize,
}

impl EmbeddedFonts {
    fn get_or_load(
        &mut self,
        key: &str,
        load: impl FnOnce() -> Option<SharedFace>,
    ) -> Option<SharedFace> {
        if let Some(index) = self.faces.iter().position(|(entry, _)| entry == key) {
            let entry = self.faces.remove(index)?;
            let face = entry.1.clone();
            self.faces.push_back(entry);
            return face;
        }
        let face = load();
        let size = Self::size(&face);
        if size <= EMBEDDED_FONT_BYTES {
            while self.bytes + size > EMBEDDED_FONT_BYTES
                || self.faces.len() >= EMBEDDED_FONT_ENTRIES
            {
                if let Some((_, evicted)) = self.faces.pop_front() {
                    self.bytes -= Self::size(&evicted);
                }
            }
            self.bytes += size;
            self.faces.push_back((key.to_owned(), face.clone()));
        }
        face
    }

    fn size(face: &Option<SharedFace>) -> usize {
        face.as_ref().map_or(0, |face| face.data.len())
    }
}

#[derive(Default)]
struct AndroidFonts {
    entries: Vec<Registration>,
    config_hash: u64,
}

impl AndroidFonts {
    #[cfg(any(target_os = "android", test))]
    fn new(entries: Vec<Registration>) -> Arc<Self> {
        let mut hasher = std::hash::DefaultHasher::new();
        entries.len().hash(&mut hasher);
        for entry in &entries {
            entry.metadata.families.hash(&mut hasher);
            entry.index.hash(&mut hasher);
            entry.digest.hash(&mut hasher);
            entry
                .file
                .as_ref()
                .map(|file| &file.stamp)
                .hash(&mut hasher);
        }
        Arc::new(Self {
            entries,
            config_hash: hasher.finish(),
        })
    }
}

/// Shared, read-only font configuration once given to an engine.
///
/// Register device fonts before constructing an engine. Host defaults are loaded on demand.
#[derive(Clone)]
pub struct FontRegistry {
    registered: Vec<Registration>,
    system: Vec<SystemFace>,
    android: Arc<AndroidFonts>,
    cjk_family: Option<String>,
    prefer_reader_face: bool,
}

const WINDOWS_SYSTEM_FONTS: &[(&str, &str)] = &[
    ("Microsoft YaHei", "C:/Windows/Fonts/msyh.ttc"),
    ("Microsoft YaHei", "C:/Windows/Fonts/msyhbd.ttc"),
    ("SimSun", "C:/Windows/Fonts/simsun.ttc"),
    ("SimHei", "C:/Windows/Fonts/simhei.ttf"),
    ("KaiTi", "C:/Windows/Fonts/simkai.ttf"),
    ("FangSong", "C:/Windows/Fonts/simfang.ttf"),
    ("DengXian", "C:/Windows/Fonts/Deng.ttf"),
    ("DengXian", "C:/Windows/Fonts/Dengb.ttf"),
    ("Noto Serif SC", "C:/Windows/Fonts/NotoSerifSC-Regular.otf"),
    ("Noto Sans SC", "C:/Windows/Fonts/NotoSansSC-Regular.otf"),
    ("Arial", "C:/Windows/Fonts/arial.ttf"),
    ("Times New Roman", "C:/Windows/Fonts/times.ttf"),
    ("Courier New", "C:/Windows/Fonts/cour.ttf"),
];

#[cfg(any(target_os = "windows", test))]
fn windows_user_fonts_dir(local_app_data: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let base = local_app_data.filter(|value| !value.is_empty())?;
    Some(
        PathBuf::from(base)
            .join("Microsoft")
            .join("Windows")
            .join("Fonts"),
    )
}

impl Default for FontRegistry {
    fn default() -> Self {
        let system = [
            ("Songti SC", "/System/Library/Fonts/Supplemental/Songti.ttc"),
            (
                "Hiragino Sans GB",
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
            ),
            ("Arial", "/System/Library/Fonts/Supplemental/Arial.ttf"),
            ("Arial", "/System/Library/Fonts/Supplemental/Arial Bold.ttf"),
            (
                "Arial",
                "/System/Library/Fonts/Supplemental/Arial Italic.ttf",
            ),
            (
                "Times New Roman",
                "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
            ),
            (
                "Courier New",
                "/System/Library/Fonts/Supplemental/Courier New.ttf",
            ),
            (
                "Noto Serif CJK SC",
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
            ),
            (
                "Noto Sans CJK SC",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            ),
            (
                "WenQuanYi Zen Hei",
                "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            ),
            (
                "DejaVu Sans",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ),
            (
                "DejaVu Serif",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            ),
            (
                "DejaVu Sans Mono",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            ),
            (
                "Liberation Sans",
                "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
            ),
        ]
        .into_iter()
        .chain(WINDOWS_SYSTEM_FONTS.iter().copied())
        .filter(|(_, path)| Path::new(path).is_file())
        .map(|(name, path)| SystemFace {
            name,
            path: path.into(),
            face: OnceLock::new(),
        })
        .collect();
        #[allow(unused_mut)]
        let mut registry = Self {
            registered: Vec::new(),
            system,
            #[cfg(target_os = "android")]
            android: android_fonts(),
            ..Self::empty()
        };
        #[cfg(target_os = "windows")]
        if let Some(dir) = windows_user_fonts_dir(std::env::var_os("LOCALAPPDATA")) {
            registry.register_font_directory(dir);
        }
        registry
    }
}

/// Process-wide Android system font table.
///
/// Discovery stats every candidate file and indexes its SFNT names, so it must run at most once
/// per process: every [`FontRegistry`] (and therefore every engine) then shares the same
/// read-only table instead of re-scanning `/system/fonts` on each open.
#[cfg(any(target_os = "android", test))]
fn android_fonts() -> Arc<AndroidFonts> {
    static ANDROID: OnceLock<Arc<AndroidFonts>> = OnceLock::new();
    Arc::clone(ANDROID.get_or_init(|| {
        AndroidFonts::new(FontRegistry::discover_android(&[
            Path::new("/system/fonts"),
            Path::new("/product/fonts"),
            Path::new("/system_ext/fonts"),
            Path::new("/vendor/fonts"),
        ]))
    }))
}

impl FontRegistry {
    /// Create an empty registry for applications that supply their own fonts.
    pub fn empty() -> Self {
        Self {
            registered: Vec::new(),
            system: Vec::new(),
            android: Arc::default(),
            cjk_family: None,
            prefer_reader_face: false,
        }
    }

    /// Let an explicitly selected reader family take precedence over publisher families.
    pub fn prefer_reader_face(&mut self) {
        self.prefer_reader_face = true;
    }

    /// Register an OpenType or TrueType face, optionally with an application-supplied alias.
    ///
    /// Use index zero for standalone fonts.
    pub fn register_font(&mut self, bytes: Vec<u8>, index: u32, alias: Option<&str>) -> Result<()> {
        let parsed = ttf_parser::Face::parse(&bytes, index).map_err(font_error)?;
        let metadata = FaceMetadata::new(parsed, alias);
        let bytes = compact(bytes, index)?;
        let digest = Sha256::digest(&bytes).into();
        let face = Arc::new(Face::new(bytes, 0)?);
        self.registered.push(Registration {
            metadata,
            index,
            digest,
            file: None,
            face: OnceLock::from(Some(face)),
        });
        Ok(())
    }

    /// Register a font on disk, reading its metadata now and its face on first use.
    ///
    /// Use index zero for standalone fonts. Keep the file available and unchanged
    /// until first use. Re-register a replacement in a new registry to use it.
    pub fn register_font_file(
        &mut self,
        path: impl AsRef<Path>,
        index: u32,
        alias: Option<&str>,
    ) -> Result<()> {
        let path = path.as_ref().canonicalize().map_err(font_file_error)?;
        let mut input = File::open(&path).map_err(font_file_error)?;
        let stamp = FileStamp::new(&input.metadata().map_err(font_file_error)?);
        let entry = Self::read_font_file(&path, &mut input, &stamp, index, alias, true)
            .map_err(font_file_error)?;
        self.registered.push(entry);
        Ok(())
    }

    /// Index the names of all readable faces in a font file. Outline data stays on disk.
    pub fn register_font_file_faces(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref().canonicalize().map_err(font_file_error)?;
        let mut input = File::open(&path).map_err(font_file_error)?;
        let stamp = FileStamp::new(&input.metadata().map_err(font_file_error)?);
        let count = sfnt::face_count(&mut input, stamp.length).map_err(font_file_error)?;
        let mut entries = Vec::new();
        let mut error = None;
        for index in 0..count {
            match Self::read_font_file(&path, &mut input, &stamp, index, None, false) {
                Ok(entry) => entries.push(entry),
                Err(err) => error = Some(err),
            }
        }
        if entries.is_empty() {
            return Err(font_file_error(error.unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "font file has no readable faces",
                )
            })));
        }
        stamp.check(&input).map_err(font_file_error)?;
        self.registered.extend(entries);
        Ok(())
    }

    /// Index readable TTF, OTF and TTC faces in a directory, ignoring unrelated files.
    /// Font outlines are loaded on first use.
    pub fn register_font_directory(&mut self, directory: impl AsRef<Path>) {
        for path in font_paths(directory.as_ref()) {
            let _ = self.register_font_file_faces(path);
        }
    }

    #[cfg(any(target_os = "android", test))]
    fn discover_android(directories: &[&Path]) -> Vec<Registration> {
        const PRIORITY: &[&str] = &[
            "NotoSansCJK-Regular.ttc",
            "NotoSerifCJK-Regular.ttc",
            "DroidSansFallback.ttf",
            "NotoSansSC-Regular.otf",
            "NotoSerifSC-Regular.otf",
            "SourceHanSansCN-Regular.otf",
            "SourceHanSerifCN-Regular.otf",
            "MiLanProVF.ttf",
            "MiSans-Regular.ttf",
            "HarmonyOS_Sans_SC_Regular.ttf",
            "HarmonyOS_Sans_SC.ttf",
            "OPPOSans-Regular.ttf",
            "VivoFont.ttf",
            "HonorSansCN-Regular.ttf",
            "SysFont-Regular.ttf",
            "Roboto-Regular.ttf",
            "Roboto-Bold.ttf",
            "Roboto-Italic.ttf",
            "Roboto-BoldItalic.ttf",
            "NotoSerif-Regular.ttf",
            "NotoSerif-Bold.ttf",
            "NotoSerif-Italic.ttf",
            "NotoSerif-BoldItalic.ttf",
            "DroidSansMono.ttf",
            "RobotoMono-Regular.ttf",
        ];
        let mut paths = HashSet::new();
        let mut registry = Self::empty();
        for name in PRIORITY {
            for directory in directories {
                let candidate = directory.join(name);
                if !candidate.is_file() {
                    continue;
                }
                if let Ok(canonical) = candidate.canonicalize() {
                    if paths.insert(canonical.clone()) {
                        let _ = registry.register_font_file_faces(canonical);
                    }
                }
            }
        }
        let mut extra_scanned = 0usize;
        'dirs: for directory in directories {
            for path in font_paths(directory) {
                if !is_android_candidate_font(&path) {
                    continue;
                }
                if let Ok(canonical) = path.canonicalize() {
                    if !paths.insert(canonical.clone()) {
                        continue;
                    }
                    let _ = registry.register_font_file_faces(canonical);
                    extra_scanned += 1;
                    if extra_scanned >= MAX_ANDROID_EXTRA_FILES {
                        break 'dirs;
                    }
                }
            }
        }
        // Stable sorting keeps preferred system files ahead of manufacturer fallbacks
        // with equivalent coverage. An SC face can occur at any index in a TTC.
        registry
            .registered
            .sort_by_key(|entry| entry.metadata.cjk_rank);
        registry.registered
    }

    fn read_font_file(
        path: &Path,
        input: &mut File,
        stamp: &FileStamp,
        index: u32,
        alias: Option<&str>,
        check_stamp: bool,
    ) -> io::Result<Registration> {
        let directory = sfnt::Directory::read(input, stamp.length, index)?;
        let metadata = directory.metadata(input, stamp.length, |parsed, has_cjk| {
            FaceMetadata::from_parts(parsed, alias, has_cjk)
        })??;
        if check_stamp {
            stamp.check(input)?;
        }
        let mut digest = Sha256::new();
        directory.fingerprint(&mut digest);
        Ok(Registration {
            metadata,
            index,
            digest: digest.finalize().into(),
            file: Some(PathFont {
                path: path.to_owned(),
                index,
                stamp: stamp.clone(),
            }),
            face: OnceLock::new(),
        })
    }

    /// Add only the file-backed faces matching a selected name from a metadata registry.
    /// Loaded outlines stay scoped to the destination registry.
    pub fn add_matching_files(&mut self, source: &Self, family: &str) -> bool {
        let key = family.trim().to_lowercase();
        let mut found = false;
        for entry in &source.registered {
            let Some(file) = &entry.file else { continue };
            if !entry.metadata.families.contains(&key) {
                continue;
            }
            found = true;
            if self.registered.iter().any(|other| {
                other
                    .file
                    .as_ref()
                    .is_some_and(|other| other.path == file.path && other.index == file.index)
            }) {
                continue;
            }
            self.registered.push(Registration {
                metadata: entry.metadata.clone(),
                index: entry.index,
                digest: entry.digest,
                file: Some(file.clone()),
                face: OnceLock::new(),
            });
        }
        found
    }

    /// Return the normalized names of the indexed faces.
    pub fn registered_names(&self) -> impl Iterator<Item = &str> {
        self.registered
            .iter()
            .flat_map(|entry| entry.metadata.families.iter().map(String::as_str))
    }

    /// List distinct display family names, with Chinese families before other fonts.
    pub fn available_families(&self) -> Vec<String> {
        let indexed = self
            .registered
            .iter()
            .chain(self.android.entries.iter())
            .filter_map(|entry| {
                Some((
                    entry.metadata.cjk_rank,
                    entry.metadata.display_family.as_deref()?,
                ))
            });
        let fixed = self.system.iter().map(|entry| {
            let rank = match entry.name {
                "Songti SC" | "Noto Serif CJK SC" | "Noto Sans CJK SC" | "Noto Serif SC"
                | "Noto Sans SC" => 0,
                "Hiragino Sans GB" | "WenQuanYi Zen Hei" | "Microsoft YaHei" | "SimSun"
                | "SimHei" | "KaiTi" | "FangSong" | "DengXian" => 1,
                _ => 2,
            };
            (rank, entry.name)
        });
        let mut names: Vec<_> = indexed
            .chain(fixed)
            .map(|(rank, family)| (rank, family.to_lowercase(), family))
            .collect();
        names.sort_unstable();
        let mut seen = HashSet::new();
        names
            .into_iter()
            .filter_map(|(_, key, name)| seen.insert(key).then(|| name.to_owned()))
            .collect()
    }

    /// Choose the first device family to try for CJK characters after publisher styles.
    pub fn set_cjk_family(&mut self, family: &str) {
        self.cjk_family = (!family.trim().is_empty()).then(|| family.to_owned());
    }

    /// Return the candidate system family names for a Duokan or CSS generic family.
    pub fn family_aliases(family: &str) -> &'static [&'static str] {
        match family.to_ascii_uppercase().as_str() {
            "DK-SONGTI" | "DK-XIAOBIAOSONG" | "DK-SERIF" => &[
                "Songti SC",
                "Noto Serif CJK SC",
                "Noto Serif SC",
                "SimSun",
                "STSong",
            ],
            "SERIF" => &[
                "Times New Roman",
                "DejaVu Serif",
                "Noto Serif",
                "Songti SC",
                "Noto Serif CJK SC",
                "Noto Serif SC",
                "SimSun",
            ],
            "DK-HEITI" | "DK-XIHEITI" | "SANS-SERIF" => &[
                "Hiragino Sans GB",
                "Noto Sans CJK SC",
                "Noto Sans SC",
                "Microsoft YaHei",
                "SimHei",
                "DengXian",
                "WenQuanYi Zen Hei",
                "Arial",
                "DejaVu Sans",
                "Liberation Sans",
                "Roboto",
            ],
            "DK-KAITI" => &["Kaiti SC", "KaiTi", "STKaiti", "Songti SC", "SimSun"],
            "DK-FANGSONG" => &["FangSong", "STFangsong", "Songti SC", "SimSun"],
            "DK-CODE" | "MONOSPACE" => {
                &["Courier New", "DejaVu Sans Mono", "Noto Sans Mono CJK SC"]
            }
            _ => &[],
        }
    }

    fn system_face(&self, index: u32) -> Option<SharedFace> {
        self.system
            .get(index as usize)?
            .face
            .get_or_init(|| {
                let file = &self.system[index as usize];
                let mut input = File::open(&file.path).ok()?;
                let length = input.metadata().ok()?.len();
                let index = match file.name {
                    "Songti SC" => 6,
                    _ => 0,
                };
                let bytes = load_file(&mut input, length, index).ok()?;
                Some(Arc::new(Face::new(bytes, 0).ok()?))
            })
            .clone()
    }

    pub(crate) fn hash_config(&self, hasher: &mut impl Hasher) {
        self.cjk_family.hash(hasher);
        if self.prefer_reader_face || !self.android.entries.is_empty() {
            self.prefer_reader_face.hash(hasher);
            self.android.entries.len().hash(hasher);
            self.android.config_hash.hash(hasher);
        }
        for entry in &self.registered {
            entry.metadata.families.hash(hasher);
            entry.index.hash(hasher);
            entry.digest.hash(hasher);
            entry.file.as_ref().map(|file| &file.stamp).hash(hasher);
        }
        for entry in &self.system {
            entry.name.hash(hasher);
            entry.path.hash(hasher);
            if let Ok(metadata) = entry.path.metadata() {
                metadata.len().hash(hasher);
                metadata.modified().ok().hash(hasher);
            }
        }
    }

    fn sources(&self, family: &str, weight: u16, italic: bool) -> Vec<FontSource> {
        let key = family.trim().to_lowercase();
        let mut sources = Vec::new();
        for (entries, source) in [
            (
                self.registered.as_slice(),
                FontSource::Registered as fn(u32) -> FontSource,
            ),
            (self.android.entries.as_slice(), FontSource::Android),
        ] {
            sources.extend(
                entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| entry.metadata.families.binary_search(&key).is_ok())
                    .map(|(index, entry)| {
                        (
                            distance(weight, italic, entry.metadata.weight, entry.metadata.italic),
                            source(index as u32),
                        )
                    }),
            );
        }
        sources.extend(
            self.system
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.name.eq_ignore_ascii_case(family))
                .map(|(index, entry)| {
                    let stem = entry.path.to_string_lossy();
                    let file_stem = entry
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default();
                    let is_bold = stem.contains(" Bold")
                        || file_stem.eq_ignore_ascii_case("msyhbd")
                        || file_stem.eq_ignore_ascii_case("dengb");
                    let weight_at = if is_bold { 700 } else { 400 };
                    (
                        distance(weight, italic, weight_at, stem.contains(" Italic")),
                        FontSource::System(index as u32),
                    )
                }),
        );
        sources.sort_by_key(|(score, _)| *score);
        sources.into_iter().map(|(_, source)| source).collect()
    }
}

#[cfg(any(target_os = "android", test))]
fn is_android_candidate_font(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    let lower = stem.to_ascii_lowercase();
    if [
        "emoji",
        "clock",
        "symbol",
        "music",
        "marlett",
        "wingding",
        "dingbat",
        "comingsoon",
        "dancingscript",
        "cutivemono",
        "carroisgothic",
    ]
    .iter()
    .any(|skip| lower.contains(skip))
    {
        return false;
    }
    if lower.starts_with("noto") {
        // Android /system/fonts ships 150+ NotoSans<Script>/NotoSerif<Script> fonts for
        // non-CJK/non-Latin scripts. Skip them before touching the filesystem or SFNT tables.
        let is_cjk = [
            "cjk", "sanssc", "serifsc", "hans", "hant", "-sc", "_sc", "-cn", "_cn",
        ]
        .iter()
        .any(|tag| lower.contains(tag));
        let is_latin_body = matches!(
            lower.as_str(),
            "notoserif-regular"
                | "notoserif-bold"
                | "notoserif-italic"
                | "notoserif-bolditalic"
                | "notosans-regular"
                | "notosans-bold"
                | "notosans-italic"
                | "notosans-bolditalic"
                | "notosansmono-regular"
        );
        return is_cjk || is_latin_body;
    }
    true
}

fn font_paths(directory: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = directory
        .read_dir()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    matches!(
                        extension.to_ascii_lowercase().as_str(),
                        "ttf" | "otf" | "ttc"
                    )
                })
                && path.is_file()
        })
        .collect();
    paths.sort_unstable();
    paths
}

fn distance(weight: u16, italic: bool, face_weight: u16, face_italic: bool) -> u16 {
    weight.abs_diff(face_weight) + if italic == face_italic { 0 } else { 1000 }
}

pub(crate) struct BookFonts {
    registry: Arc<FontRegistry>,
    embedded: Mutex<EmbeddedFonts>,
}

impl BookFonts {
    pub(crate) fn new(registry: Arc<FontRegistry>) -> Self {
        Self {
            registry,
            embedded: Mutex::default(),
        }
    }

    pub(crate) fn face(
        &self,
        source: &FontSource,
        book: &crate::format::Book,
    ) -> Option<SharedFace> {
        match source {
            FontSource::Registered(index) => self
                .registry
                .registered
                .get(*index as usize)
                .and_then(Registration::face),
            FontSource::System(index) => self.registry.system_face(*index),
            FontSource::Android(index) => self
                .registry
                .android
                .entries
                .get(*index as usize)
                .and_then(Registration::face),
            FontSource::Embedded(key) => self.embedded.lock().ok()?.get_or_load(key, || {
                book.embedded_font(key, EMBEDDED_FONT_BYTES)
                    .ok()
                    .and_then(|bytes| compact(bytes, 0).ok())
                    .and_then(|bytes| Face::new(bytes, 0).ok())
                    .map(Arc::new)
            }),
        }
    }

    pub(crate) fn stack(
        &self,
        style: &crate::css::Style,
        settings: &inkread_engine::LayoutSettings,
        faces: &[crate::css::FontFace],
        cjk: bool,
    ) -> Vec<FontSource> {
        let mut stack = Vec::new();
        let push_family = |stack: &mut Vec<FontSource>, family: &str| {
            let mut embedded: Vec<_> = faces
                .iter()
                .filter(|face| face.family.eq_ignore_ascii_case(family))
                .collect();
            embedded
                .sort_by_key(|face| distance(style.weight, style.italic, face.weight, face.italic));
            stack.extend(
                embedded
                    .into_iter()
                    .map(|face| FontSource::Embedded(face.key.clone())),
            );
            stack.extend(self.registry.sources(family, style.weight, style.italic));
            for alias in FontRegistry::family_aliases(family) {
                stack.extend(self.registry.sources(alias, style.weight, style.italic));
            }
        };
        // Fine typesetting with the book's embedded fonts enabled is a
        // typographic decision, not just a cosmetic one: the publisher laid
        // the chapter out for the face its `@font-face` rules declare, so that
        // face outranks the reader's own choice. Only the font lock switch
        // (`embedded_fonts = false`) or leaving fine typesetting hands the
        // body back to the reader's selected families.
        let embedded_priority =
            settings.fine_typesetting && settings.embedded_fonts && settings.embedded_styles;
        if self.registry.prefer_reader_face && !embedded_priority {
            if cjk {
                if let Some(cjk_family) = self.registry.cjk_family.as_deref() {
                    stack.extend(
                        self.registry
                            .sources(cjk_family, style.weight, style.italic),
                    );
                }
            }
            if !settings.font_face.is_empty() {
                stack.extend(self.registry.sources(
                    &settings.font_face,
                    style.weight,
                    style.italic,
                ));
            }
        }
        // Bare generic CSS families (`serif`, `sans-serif`) must not shadow the
        // reader's explicitly chosen CJK or Latin body font; defer them until
        // after the reader's selection while keeping `@font-face`, `DK-*`,
        // `monospace`, and explicitly named faces ahead of reader defaults.
        let is_deferred_generic = |family: &str| {
            let trimmed = family.trim();
            (trimmed.eq_ignore_ascii_case("serif") || trimmed.eq_ignore_ascii_case("sans-serif"))
                && !faces
                    .iter()
                    .any(|face| face.family.eq_ignore_ascii_case(trimmed))
        };
        for family in style
            .families
            .iter()
            .filter(|family| !is_deferred_generic(family))
        {
            push_family(&mut stack, family);
        }
        if cjk {
            if let Some(cjk_family) = self.registry.cjk_family.as_deref() {
                push_family(&mut stack, cjk_family);
            }
        }
        if !settings.font_face.is_empty() {
            push_family(&mut stack, &settings.font_face);
        }
        for family in style
            .families
            .iter()
            .filter(|family| is_deferred_generic(family))
        {
            push_family(&mut stack, family);
        }
        for family in &settings.fallback_font_faces {
            push_family(&mut stack, family);
        }
        // The platform defaults support documents without an explicit face selection.
        if settings.font_face.is_empty() || stack.is_empty() {
            stack.extend(
                (0..self.registry.registered.len())
                    .map(|index| FontSource::Registered(index as u32)),
            );
        }
        for default in [
            "Arial",
            "Songti SC",
            "DejaVu Sans",
            "Noto Sans CJK SC",
            "Noto Sans SC",
            "Noto Serif SC",
            "Hiragino Sans GB",
            "Microsoft YaHei",
            "SimSun",
            "SimHei",
            "DengXian",
            "WenQuanYi Zen Hei",
            "Liberation Sans",
        ] {
            stack.extend(self.registry.sources(default, style.weight, style.italic));
        }
        if !cjk {
            for family in ["Roboto", "Noto Serif"] {
                stack.extend(self.registry.sources(family, style.weight, style.italic));
            }
        }
        let mut push_android_fallbacks = |want_cjk: bool, limit: usize| {
            let mut candidates: Vec<_> = self
                .registry
                .android
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    if want_cjk {
                        entry.metadata.cjk_rank <= 1
                    } else {
                        entry.metadata.cjk_rank == 2
                    }
                })
                .map(|(index, entry)| {
                    (
                        entry.metadata.cjk_rank,
                        distance(
                            style.weight,
                            style.italic,
                            entry.metadata.weight,
                            entry.metadata.italic,
                        ),
                        index,
                        entry.metadata.display_family.as_deref(),
                    )
                })
                .collect();
            candidates.sort_by_key(|&(rank, dist, index, _)| (rank, dist, index));
            let mut seen_families = HashSet::new();
            let mut added = 0usize;
            for (_, _, index, family) in candidates {
                if let Some(name) = family {
                    if !seen_families.insert(name.to_ascii_lowercase()) {
                        continue;
                    }
                }
                stack.push(FontSource::Android(index as u32));
                added += 1;
                if added >= limit {
                    break;
                }
            }
        };
        if !cjk {
            push_android_fallbacks(false, MAX_ANDROID_LATIN_FALLBACKS);
            push_android_fallbacks(true, MAX_ANDROID_CJK_FALLBACKS);
        } else {
            push_android_fallbacks(true, MAX_ANDROID_CJK_FALLBACKS);
            push_android_fallbacks(false, MAX_ANDROID_LATIN_FALLBACKS);
        }
        let mut seen = HashSet::new();
        stack.retain(|source| seen.insert(source.clone()));
        stack
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, GrayBuffer, LayoutSettings, MoyueEngine};

    const BASE: &[u8] = include_bytes!("../tests/fixtures/ReaderBase.ttf");
    const EMBEDDED: &[u8] = include_bytes!("../tests/fixtures/ReaderEmbedded.ttf");

    fn collection() -> Vec<u8> {
        let mut ttc = b"ttcf\0\x01\0\0\0\0\0\x02\0\0\0\0\0\0\0\0".to_vec();
        for (index, source) in [EMBEDDED, BASE].into_iter().enumerate() {
            let offset = ttc.len();
            ttc[12 + index * 4..16 + index * 4].copy_from_slice(&(offset as u32).to_be_bytes());
            let count = usize::from(u16::from_be_bytes([source[4], source[5]]));
            let new_table = usize::from(index == 0);
            let mut header = source[..12].to_vec();
            header[4..6].copy_from_slice(&((count + new_table) as u16).to_be_bytes());
            ttc.extend(header);
            for record in source[12..12 + count * 16].as_chunks::<16>().0 {
                ttc.extend_from_slice(&record[..8]);
                let start = u32::from_be_bytes(record[8..12].try_into().unwrap());
                ttc.extend_from_slice(&(start + (offset + new_table * 16) as u32).to_be_bytes());
                ttc.extend_from_slice(&record[12..]);
            }
            if index == 0 {
                ttc.extend_from_slice(b"zzzz\0\0\0\0");
                ttc.extend_from_slice(&((offset + source.len() + 16) as u32).to_be_bytes());
                ttc.extend_from_slice(&(1024 * 1024u32).to_be_bytes());
            }
            ttc.extend_from_slice(&source[12 + count * 16..]);
            if index == 0 {
                ttc.resize(ttc.len() + 1024 * 1024, 0);
            }
            ttc.resize(ttc.len().next_multiple_of(4), 0);
        }
        ttc
    }

    fn render(fonts: Arc<FontRegistry>, book: &Path) -> GrayBuffer {
        let size = (480, 640);
        let settings = LayoutSettings {
            font_face: "Reader override".into(),
            ..Default::default()
        };
        let engine = MoyueEngine::new(fonts);
        let mut document = engine.open_at(book, size, &settings, None).unwrap();
        let mut buffer = GrayBuffer::new(size.0, size.1);
        document.render_page(0, &mut buffer).unwrap();
        assert!(buffer.pixels().iter().any(|&gray| gray < 128));
        buffer
    }

    #[test]
    fn ttc_path_and_bytes_keep_selected_glyphs_metrics_and_pixels() {
        let data = collection();
        let original = Face::new(data.clone(), 1).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.ttc");
        std::fs::write(&path, &data).unwrap();

        let mut file = FontRegistry::empty();
        file.register_font_file(&path, 1, Some("Reader override"))
            .unwrap();
        assert!(file.registered[0].face.get().is_none());
        assert!(file.register_font_file(&path, 2, None).is_err());
        file.system.push(SystemFace {
            name: "Hiragino Sans GB",
            path,
            face: OnceLock::new(),
        });
        let mut bytes = FontRegistry::empty();
        bytes
            .register_font(data, 1, Some("Reader override"))
            .unwrap();

        let selected = file.registered[0].face().unwrap();
        let mut index = FontRegistry::empty();
        index
            .register_font_file_faces(file.system[0].path.as_path())
            .unwrap();
        assert_eq!(index.registered.len(), 2);
        assert!(index
            .registered
            .iter()
            .all(|entry| entry.face.get().is_none()));
        let mut indexed_face = FontRegistry::empty();
        assert!(indexed_face.add_matching_files(&index, "readerBASE"));
        assert_eq!(indexed_face.registered.len(), 1);
        assert_eq!(indexed_face.registered[0].index, 1);
        assert_eq!(
            indexed_face.registered[0].face().unwrap().data,
            selected.data
        );
        assert_eq!(
            file.registered[0].metadata.families,
            bytes.registered[0].metadata.families
        );
        assert_eq!(file.registered[0].metadata.weight, original.weight);
        assert_eq!(file.registered[0].metadata.italic, original.italic);
        assert_eq!(selected.data, bytes.registered[0].face().unwrap().data);
        assert!(selected.data.len() < original.data.len() / 100);
        assert_eq!(
            selected
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_be_bytes)
                .fold(0u32, u32::wrapping_add),
            0xB1B0_AFBA
        );
        assert_eq!(original.simple("Abc"), selected.simple("Abc"));
        for vertical in [false, true] {
            assert_eq!(
                original.shape("Abc", vertical),
                selected.shape("Abc", vertical)
            );
        }
        let mut raw = FontRegistry::empty();
        raw.registered.push(Registration {
            metadata: FaceMetadata::new(original.parsed().unwrap(), Some("Reader override")),
            index: 1,
            digest: [0; 32],
            file: None,
            face: OnceLock::from(Some(Arc::new(original))),
        });
        let book = temp.path().join("glyphs.txt");
        std::fs::write(&book, "Abc").unwrap();
        let file = Arc::new(file);
        let expected = render(Arc::new(raw), &book);
        assert_eq!(render(Arc::clone(&file), &book).pixels(), expected.pixels());
        assert_eq!(render(Arc::new(bytes), &book).pixels(), expected.pixels());
        assert!(file.system[0].face.get().is_none());
    }

    #[test]
    fn file_font_choices_change_cjk_and_latin_pixels_independently() {
        let temp = tempfile::tempdir().unwrap();
        let cjk = temp.path().join("cjk.txt");
        let latin = temp.path().join("latin.txt");
        std::fs::write(&cjk, "中文正文，测试世界。").unwrap();
        std::fs::write(&latin, "Body font testing.").unwrap();
        let mut available = FontRegistry::empty();
        for (file, bytes) in [
            (
                "sans.otf",
                &include_bytes!("../tests/fixtures/NotoSansSC-subset.otf")[..],
            ),
            (
                "serif.otf",
                &include_bytes!("../tests/fixtures/SourceHanSerifCN-subset.otf")[..],
            ),
        ] {
            let path = temp.path().join(file);
            std::fs::write(&path, bytes).unwrap();
            available.register_font_file_faces(path).unwrap();
        }
        let pixels = |book: &Path, latin: &str, cjk: &str| {
            let mut fonts = FontRegistry::empty();
            assert!(fonts.add_matching_files(&available, latin));
            assert!(fonts.add_matching_files(&available, cjk));
            fonts.set_cjk_family(cjk);
            let config = LayoutSettings {
                font_face: latin.into(),
                ..Default::default()
            };
            let size = (480, 640);
            let engine = MoyueEngine::new(Arc::new(fonts));
            let mut document = engine.open_at(book, size, &config, None).unwrap();
            let mut buffer = GrayBuffer::new(size.0, size.1);
            document.render_page(0, &mut buffer).unwrap();
            assert!(buffer.pixels().iter().any(|&gray| gray < 128));
            buffer
        };
        let sans = "Noto Sans SC";
        let serif = "Source Han Serif CN";
        let serif_cjk = pixels(&cjk, sans, serif);
        assert_ne!(serif_cjk.pixels(), pixels(&cjk, sans, sans).pixels());
        assert_eq!(
            serif_cjk.pixels(),
            pixels(&cjk, sans, "思源宋体 cN").pixels()
        );
        assert_eq!(
            serif_cjk.pixels(),
            pixels(&cjk, sans, "sourcehanserifcn-regular").pixels()
        );
        assert_eq!(serif_cjk.pixels(), pixels(&cjk, serif, serif).pixels());
        let sans_latin = pixels(&latin, sans, serif);
        assert_ne!(sans_latin.pixels(), pixels(&latin, serif, serif).pixels());
        assert_eq!(sans_latin.pixels(), pixels(&latin, sans, sans).pixels());
    }

    #[test]
    fn file_font_cache_key_tracks_metadata_directory_index_and_alias() {
        fn key(fonts: &FontRegistry) -> u64 {
            let mut hash = std::hash::DefaultHasher::new();
            fonts.hash_config(&mut hash);
            hash.finish()
        }

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("font.ttf");
        std::fs::write(&path, BASE).unwrap();
        let make = |alias| {
            let mut fonts = FontRegistry::empty();
            fonts.register_font_file(&path, 0, alias).unwrap();
            fonts
        };
        let before = make(None);
        assert_eq!(key(&before), key(&make(None)));
        assert_ne!(key(&before), key(&make(Some("Different alias"))));
        assert_eq!(before.registered[0].face().unwrap().data, BASE);
        assert_eq!(key(&before), key(&make(None)));
        let dated = File::open(&path).unwrap();
        dated
            .set_times(std::fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH))
            .unwrap();
        let old_file = make(None);
        assert_ne!(key(&before), key(&old_file));
        let mut modified = BASE.to_vec();
        modified[16] ^= 1;
        std::fs::write(&path, modified).unwrap();
        dated
            .set_times(std::fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH))
            .unwrap();
        let changed = make(None);
        assert_ne!(old_file.registered[0].digest, changed.registered[0].digest);
        assert_ne!(key(&old_file), key(&changed));
        #[cfg(unix)]
        assert!(old_file.registered[0].face().is_none());

        std::fs::write(&path, collection()).unwrap();
        let first = make(None);
        let mut second = FontRegistry::empty();
        second.register_font_file(path, 1, None).unwrap();
        assert_ne!(key(&first), key(&second));
    }

    #[test]
    fn embedded_font_cache_evicts_by_bytes_and_releases_the_old_face() {
        let mut fonts = EmbeddedFonts::default();
        let load = || {
            let mut bytes = include_bytes!("../tests/fixtures/ReaderEmbedded.ttf").to_vec();
            bytes.resize(6 * 1024 * 1024, 0);
            Some(Arc::new(Face::new(bytes, 0).unwrap()))
        };
        let first = fonts.get_or_load("first.ttf", load).unwrap();
        let second = Arc::downgrade(&fonts.get_or_load("second.ttf", load).unwrap());
        assert!(Arc::ptr_eq(
            &first,
            &fonts
                .get_or_load("first.ttf", || panic!("font cache miss"))
                .unwrap()
        ));
        fonts.get_or_load("third.ttf", load);
        assert!(second.upgrade().is_none());
        assert_eq!(fonts.bytes, 12 * 1024 * 1024);
        assert!(fonts.get_or_load("damaged.ttf", || None).is_none());
        assert!(fonts
            .get_or_load("damaged.ttf", || panic!("failed fonts should be cached"))
            .is_none());
        let reloaded = fonts.get_or_load("second.ttf", load).unwrap();
        assert_ne!(first.id, reloaded.id);
        assert_eq!(fonts.bytes, 12 * 1024 * 1024);
    }

    fn build_ttc(sources: &[&[u8]]) -> Vec<u8> {
        let count = sources.len() as u32;
        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf\0\x01\0\0");
        ttc.extend_from_slice(&count.to_be_bytes());
        ttc.resize(12 + sources.len() * 4, 0);
        for (index, source) in sources.iter().enumerate() {
            let offset = ttc.len();
            ttc[12 + index * 4..16 + index * 4].copy_from_slice(&(offset as u32).to_be_bytes());
            let tables = usize::from(u16::from_be_bytes([source[4], source[5]]));
            ttc.extend_from_slice(&source[..12]);
            for record in source[12..12 + tables * 16].as_chunks::<16>().0 {
                ttc.extend_from_slice(&record[..8]);
                let start = u32::from_be_bytes(record[8..12].try_into().unwrap());
                ttc.extend_from_slice(&(start + offset as u32).to_be_bytes());
                ttc.extend_from_slice(&record[12..]);
            }
            ttc.extend_from_slice(&source[12 + tables * 16..]);
            ttc.resize(ttc.len().next_multiple_of(4), 0);
        }
        ttc
    }

    #[test]
    fn android_system_font_table_is_discovered_once_and_shared() {
        let first = android_fonts();
        let second = android_fonts();
        assert!(
            Arc::ptr_eq(&first, &second),
            "android font discovery must be cached process-wide instead of rescanning"
        );
        assert_eq!(first.config_hash, second.config_hash);
        let registry = FontRegistry {
            android: Arc::clone(&first),
            ..FontRegistry::empty()
        };
        let cloned = registry.clone();
        assert!(
            Arc::ptr_eq(&cloned.android, &first),
            "every registry clone must share the same cached face table"
        );
    }

    #[test]
    fn android_discovery_indexes_ttc_sc_face_and_renders_non_tofu_cjk_pixels() {
        let sans_sc = &include_bytes!("../tests/fixtures/NotoSansSC-subset.otf")[..];
        let serif_cn = &include_bytes!("../tests/fixtures/SourceHanSerifCN-subset.otf")[..];

        let root = tempfile::tempdir().unwrap();
        let system_fonts = root.path().join("system_fonts");
        let product_fonts = root.path().join("product_fonts");
        let custom_fonts = root.path().join("custom_fonts");
        std::fs::create_dir_all(&system_fonts).unwrap();
        std::fs::create_dir_all(&product_fonts).unwrap();
        std::fs::create_dir_all(&custom_fonts).unwrap();

        // Put a non-CJK face at TTC index 0 and Simplified Chinese faces at indexes 1 & 2.
        let ttc = build_ttc(&[EMBEDDED, sans_sc, serif_cn]);
        std::fs::write(system_fonts.join("NotoSansCJK-Regular.ttc"), &ttc).unwrap();
        std::fs::write(system_fonts.join("Roboto-Regular.ttf"), BASE).unwrap();
        // Manufacturer fallback in /product/fonts + unrelated file that must be ignored.
        std::fs::write(product_fonts.join("VendorFallback.otf"), serif_cn).unwrap();
        std::fs::write(product_fonts.join("README.txt"), b"not a font").unwrap();
        std::fs::write(custom_fonts.join("UserCustom.otf"), sans_sc).unwrap();

        let discovered = FontRegistry::discover_android(&[&system_fonts, &product_fonts]);
        assert!(discovered.len() >= 4);
        // SC faces from TTC indexes 1/2 must sort ahead of TTC index 0 non-CJK face.
        assert_eq!(discovered[0].metadata.cjk_rank, 0);
        assert_ne!(discovered[0].index, 0);
        assert!(discovered.iter().all(|entry| entry.face.get().is_none()));

        // Simulate Android runtime with zero macOS/Linux/Windows system faces.
        let mut android_only = FontRegistry::empty();
        android_only.android = AndroidFonts::new(discovered);
        android_only.register_font_directory(&custom_fonts);

        let families = android_only.available_families();
        assert!(!families.is_empty());
        let first_latin = families
            .iter()
            .position(|name| name.eq_ignore_ascii_case("ReaderBase"))
            .expect("Latin font listed in available_families");
        let first_cjk = families
            .iter()
            .position(|name| name.contains("Noto Sans SC") || name.contains("Source Han Serif"))
            .expect("SC CJK font listed in available_families");
        assert!(
            first_cjk < first_latin,
            "Chinese families must precede Latin families: {families:?}"
        );

        let engine = MoyueEngine::new(Arc::new(android_only));
        let render_text = |name: &str, text: &str| {
            let book = root.path().join(name);
            std::fs::write(&book, text).unwrap();
            let size = (320, 240);
            let mut document = engine
                .open_at(&book, size, &LayoutSettings::default(), None)
                .unwrap();
            let mut buffer = GrayBuffer::new(size.0, size.1);
            document.render_page(0, &mut buffer).unwrap();
            let dark_pixels = buffer.pixels().iter().filter(|&&gray| gray < 128).count();
            assert!(
                dark_pixels > 20,
                "expected visible glyph pixels for {text:?}, got {dark_pixels}"
            );
            buffer.pixels().to_vec()
        };

        let zhong = render_text("zhong.txt", "中");
        let guo = render_text("guo.txt", "国");
        let sentence = render_text("sentence.txt", "中文正文，测试世界。");
        assert_ne!(
            zhong, guo,
            "distinct CJK characters must render distinct glyphs, not identical tofu boxes"
        );
        assert_ne!(sentence, zhong);
    }

    #[test]
    fn android_discovery_skips_unrelated_scripts_and_bounds_fallback_stack() {
        let sans_sc = &include_bytes!("../tests/fixtures/NotoSansSC-subset.otf")[..];
        let serif_cn = &include_bytes!("../tests/fixtures/SourceHanSerifCN-subset.otf")[..];

        let root = tempfile::tempdir().unwrap();
        let system_fonts = root.path().join("system_fonts");
        std::fs::create_dir_all(&system_fonts).unwrap();

        let ttc = build_ttc(&[EMBEDDED, sans_sc, serif_cn]);
        std::fs::write(system_fonts.join("NotoSansCJK-Regular.ttc"), &ttc).unwrap();
        std::fs::write(system_fonts.join("Roboto-Regular.ttf"), BASE).unwrap();

        // Populate 120 unrelated Android script / emoji / clock fonts that should be skipped.
        let skipped_scripts = [
            "Arabic",
            "Armenian",
            "Bengali",
            "Devanagari",
            "Ethiopic",
            "Georgian",
            "Gujarati",
            "Gurmukhi",
            "Hebrew",
            "Kannada",
            "Khmer",
            "Lao",
            "Malayalam",
            "Myanmar",
            "Oriya",
            "Sinhala",
            "Tamil",
            "Telugu",
            "Thaana",
            "Thai",
            "Tibetan",
            "Cuneiform",
            "LinearA",
            "LinearB",
        ];
        for (i, script) in skipped_scripts.iter().enumerate() {
            for weight in ["Regular", "Bold", "Medium", "Light", "Black"] {
                let name = format!("NotoSans{script}-{weight}.ttf");
                std::fs::write(system_fonts.join(name), BASE).unwrap();
            }
            if i < 5 {
                std::fs::write(system_fonts.join(format!("NotoColorEmoji{i}.ttf")), BASE).unwrap();
                std::fs::write(system_fonts.join(format!("AndroidClock{i}.ttf")), BASE).unwrap();
            }
        }
        // Also populate 20 extra custom/vendor fonts to test fallback stack bounding.
        for i in 0..20 {
            std::fs::write(system_fonts.join(format!("ExtraLatin{i:02}.ttf")), BASE).unwrap();
        }

        let start = std::time::Instant::now();
        let discovered = FontRegistry::discover_android(&[&system_fonts]);
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "android discovery should skip unrelated scripts quickly, took {elapsed:?}"
        );
        // Must have indexed NotoSansCJK (3 faces) + Roboto (1) + ExtraLatin (20), NOT the 130 skipped files.
        assert!(
            discovered.len() <= 30,
            "expected unrelated Noto scripts/emoji/clock fonts to be skipped, got {} faces",
            discovered.len()
        );
        assert!(discovered.iter().all(|entry| entry.face.get().is_none()));

        let mut registry = FontRegistry::empty();
        registry.android = AndroidFonts::new(discovered);
        let book_fonts = BookFonts::new(Arc::new(registry.clone()));
        let dom = crate::dom::Dom::text("测试").unwrap();
        let styles =
            crate::css::compute(&dom, "", &LayoutSettings::default(), (1260, 2800), |_| None);
        let style = &styles.nodes[dom.body];
        let cjk_stack = book_fonts.stack(style, &LayoutSettings::default(), &[], true);
        let latin_stack = book_fonts.stack(style, &LayoutSettings::default(), &[], false);
        assert!(
            cjk_stack.len() <= MAX_ANDROID_CJK_FALLBACKS + MAX_ANDROID_LATIN_FALLBACKS + 4,
            "CJK fallback stack must remain bounded, got {}",
            cjk_stack.len()
        );
        assert!(
            latin_stack.len() <= MAX_ANDROID_CJK_FALLBACKS + MAX_ANDROID_LATIN_FALLBACKS + 4,
            "Latin fallback stack must remain bounded, got {}",
            latin_stack.len()
        );

        // Rendering an unmapped symbol must not load all 20 ExtraLatin files into memory.
        let book = root.path().join("unmapped.txt");
        std::fs::write(&book, "中文\u{1F999}测试").unwrap();
        let engine = MoyueEngine::new(Arc::new(registry.clone()));
        let mut doc = engine
            .open_at(&book, (480, 640), &LayoutSettings::default(), None)
            .unwrap();
        let mut buf = GrayBuffer::new(480, 640);
        doc.render_page(0, &mut buf).unwrap();
        let loaded_count = registry
            .android
            .entries
            .iter()
            .filter(|entry| entry.face.get().is_some())
            .count();
        assert!(
            loaded_count <= MAX_ANDROID_CJK_FALLBACKS + MAX_ANDROID_LATIN_FALLBACKS,
            "unmapped symbol must not load unbounded Android font files, loaded {loaded_count}"
        );
    }

    #[test]
    fn windows_system_table_and_user_font_dir_cover_cjk_and_bold_faces() {
        let paths: Vec<&str> = WINDOWS_SYSTEM_FONTS.iter().map(|(_, p)| *p).collect();
        for required in [
            "msyh.ttc",
            "msyhbd.ttc",
            "simsun.ttc",
            "simhei.ttf",
            "simkai.ttf",
            "simfang.ttf",
            "Deng.ttf",
            "Dengb.ttf",
            "NotoSerifSC-Regular.otf",
            "NotoSansSC-Regular.otf",
        ] {
            assert!(
                paths.iter().any(|path| path.ends_with(required)),
                "missing Windows system font {required} in {paths:?}"
            );
        }

        // Bold system face resolution distinguishes msyhbd.ttc / Dengb.ttf from regular faces.
        let mut registry = FontRegistry::empty();
        registry.system.push(SystemFace {
            name: "Microsoft YaHei",
            path: PathBuf::from("C:/Windows/Fonts/msyh.ttc"),
            face: OnceLock::new(),
        });
        registry.system.push(SystemFace {
            name: "Microsoft YaHei",
            path: PathBuf::from("C:/Windows/Fonts/msyhbd.ttc"),
            face: OnceLock::new(),
        });
        registry.system.push(SystemFace {
            name: "DengXian",
            path: PathBuf::from("C:/Windows/Fonts/Deng.ttf"),
            face: OnceLock::new(),
        });
        registry.system.push(SystemFace {
            name: "DengXian",
            path: PathBuf::from("C:/Windows/Fonts/Dengb.ttf"),
            face: OnceLock::new(),
        });
        assert_eq!(
            registry.sources("Microsoft YaHei", 400, false)[0],
            FontSource::System(0)
        );
        assert_eq!(
            registry.sources("Microsoft YaHei", 700, false)[0],
            FontSource::System(1)
        );
        assert_eq!(
            registry.sources("DengXian", 700, false)[0],
            FontSource::System(3)
        );

        // User font directory under %LOCALAPPDATA%\Microsoft\Windows\Fonts scans .ttf/.otf/.ttc.
        let temp = tempfile::tempdir().unwrap();
        assert!(windows_user_fonts_dir(None).is_none());
        assert!(windows_user_fonts_dir(Some(std::ffi::OsString::new())).is_none());
        let user_fonts =
            windows_user_fonts_dir(Some(temp.path().as_os_str().to_os_string())).unwrap();
        assert_eq!(
            user_fonts,
            temp.path().join("Microsoft").join("Windows").join("Fonts")
        );
        std::fs::create_dir_all(&user_fonts).unwrap();
        let sans_sc = &include_bytes!("../tests/fixtures/NotoSansSC-subset.otf")[..];
        std::fs::write(user_fonts.join("NotoSansSC-User.otf"), sans_sc).unwrap();
        std::fs::write(user_fonts.join("ReaderBase.ttf"), BASE).unwrap();
        std::fs::write(user_fonts.join("Collection.ttc"), build_ttc(&[BASE])).unwrap();
        std::fs::write(user_fonts.join("notes.txt"), b"ignored").unwrap();

        let mut user_registry = FontRegistry::empty();
        user_registry.register_font_directory(&user_fonts);
        let families = user_registry.available_families();
        assert!(
            families.iter().any(|name| name.contains("Noto Sans SC")),
            "expected user OTF font in {families:?}"
        );
        assert!(
            families
                .iter()
                .any(|name| name.eq_ignore_ascii_case("ReaderBase")),
            "expected user TTF/TTC font in {families:?}"
        );
    }
}
