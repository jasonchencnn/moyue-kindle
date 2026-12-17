//! Reader handles, native locations, RGBA page frames and notes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(feature = "moyue-engine")]
use std::sync::Arc;
#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
use std::{fs, io, io::Read, io::Write};

use inkread_core::sync::{is_txt_format, records::format_progress_pair, DbBookConfig, DbBookNote};
#[cfg(all(feature = "crengine", not(feature = "moyue-engine")))]
use inkread_engine::crengine::CrengineEngine;
#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
use inkread_engine::Engine;
use inkread_engine::{
    validate_page_size, Document, LayoutSettings, Margins, PaperTheme, RenderOptions, DEFAULT_DPI,
    DEFAULT_FONT_SIZE_PX, DEFAULT_FONT_WEIGHT, DEFAULT_LINE_SPACING_PERCENT,
    DEFAULT_MARGIN_HORIZONTAL_PX, DEFAULT_MARGIN_VERTICAL_PX, MAX_FONT_WEIGHT, MIN_FONT_WEIGHT,
};
pub use inkread_engine::{Underline, UnderlineScope};
use inkread_platform::GrayBuffer;
#[cfg(feature = "moyue-engine")]
use moyue_engine::{FontRegistry, MoyueEngine, ScriptConversion};
use uuid::Uuid;

#[path = "reader_search.rs"]
mod search;
pub use search::ReaderSearchHit;

use super::library::{list_notes, live_book};
use crate::{db, lock, next_timestamp, Sdk, SdkError, SdkResult};

/// Host-selectable paper color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderPaperTheme {
    /// 宣纸白.
    #[default]
    XuanWhite,
    /// 护眼米.
    EyeCareBeige,
    /// 羊皮暖.
    WarmParchment,
    /// 暗夜松烟.
    PineSootNight,
}

impl From<ReaderPaperTheme> for PaperTheme {
    fn from(theme: ReaderPaperTheme) -> Self {
        match theme {
            ReaderPaperTheme::XuanWhite => Self::XuanWhite,
            ReaderPaperTheme::EyeCareBeige => Self::EyeCareBeige,
            ReaderPaperTheme::WarmParchment => Self::WarmParchment,
            ReaderPaperTheme::PineSootNight => Self::PineSootNight,
        }
    }
}

/// Simplified / Traditional Chinese script conversion mode for body text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderScriptConversion {
    /// Leave source text unchanged.
    #[default]
    Original,
    /// Convert Traditional Chinese characters to Simplified Chinese.
    Simplified,
    /// Convert Simplified Chinese characters to Traditional Chinese.
    Traditional,
}

#[cfg(feature = "moyue-engine")]
impl From<ReaderScriptConversion> for ScriptConversion {
    fn from(value: ReaderScriptConversion) -> Self {
        match value {
            ReaderScriptConversion::Original => Self::None,
            ReaderScriptConversion::Simplified => Self::ToSimplified,
            ReaderScriptConversion::Traditional => Self::ToTraditional,
        }
    }
}

/// Layout in physical pixels, with optional custom CSS.
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderStyle {
    /// Width of the viewport.
    pub width: u32,
    /// Height of the viewport.
    pub height: u32,
    /// Body font size.
    pub font_size_px: u32,
    /// Line height as a percentage of the font size.
    pub line_spacing_percent: u32,
    /// Left and right margins.
    pub margin_horizontal_px: u32,
    /// Top and bottom margins.
    pub margin_vertical_px: u32,
    /// Registered font face. An empty string uses the engine default.
    pub font_face: String,
    /// Ordered font fallback faces.
    pub fallback_font_faces: Vec<String>,
    /// Layout DPI.
    pub dpi: u32,
    /// Additional styles for the document.
    pub user_css: Option<String>,
    /// Color preset for the rendered frame.
    pub theme: ReaderPaperTheme,
    /// Enable modern fine typesetting (Web box model, kerning, publisher defaults).
    pub fine_typesetting: bool,
    /// Respect embedded publisher CSS stylesheets and inline styles.
    pub embedded_styles: bool,
    /// Allow embedded `@font-face` fonts in fine typesetting mode.
    pub embedded_fonts: bool,
    /// Base CSS `font-weight` value (`100..=900`).
    pub font_weight: u16,
    /// Force high-contrast pure black text regardless of CSS colors.
    pub force_bw_text: bool,
    /// Lay out text in right-to-left vertical columns (`writing-mode: vertical-rl`).
    pub vertical: bool,
    /// Paragraph first-line indent in `em` units.
    pub first_line_indent_em: f32,
    /// Spacing below paragraphs in `em` units.
    pub paragraph_spacing_em: f32,
    /// Extra letter spacing in `em` units.
    pub letter_spacing_em: f32,
    /// Enable CJK punctuation compression/trimming preference.
    pub punctuation_trim: bool,
    /// Simplified / Traditional Chinese character conversion mode.
    pub script_conversion: ReaderScriptConversion,
    /// Guide line style drawn under each line of body text.
    pub underline: Underline,
    /// Horizontal span of the body-text guide line.
    pub underline_scope: UnderlineScope,
}

impl Default for ReaderStyle {
    fn default() -> Self {
        Self {
            width: 1264,
            height: 1680,
            font_size_px: DEFAULT_FONT_SIZE_PX,
            line_spacing_percent: DEFAULT_LINE_SPACING_PERCENT,
            margin_horizontal_px: DEFAULT_MARGIN_HORIZONTAL_PX,
            margin_vertical_px: DEFAULT_MARGIN_VERTICAL_PX,
            font_face: String::new(),
            fallback_font_faces: Vec::new(),
            dpi: DEFAULT_DPI,
            user_css: None,
            theme: ReaderPaperTheme::default(),
            fine_typesetting: true,
            embedded_styles: true,
            embedded_fonts: true,
            font_weight: DEFAULT_FONT_WEIGHT,
            force_bw_text: false,
            vertical: false,
            first_line_indent_em: 2.0,
            paragraph_spacing_em: 0.3,
            letter_spacing_em: 0.0,
            punctuation_trim: true,
            script_conversion: ReaderScriptConversion::Original,
            underline: Underline::Off,
            underline_scope: UnderlineScope::TextOnly,
        }
    }
}

impl ReaderStyle {
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(crate) fn build_reader_css(&self) -> String {
        let indent_em = if self.first_line_indent_em.is_finite() {
            self.first_line_indent_em.max(0.0)
        } else {
            0.0
        };
        let indent_str = if (indent_em - indent_em.round()).abs() <= 0.001 {
            format!("{}em", indent_em.round().min(100.0) as i32)
        } else {
            format!("{indent_em:.1}em")
        };
        let gap_em = if self.paragraph_spacing_em.is_finite() {
            self.paragraph_spacing_em.max(0.0)
        } else {
            0.0
        };
        let gap_str = if gap_em <= 0.001 {
            "0em".to_string()
        } else {
            format!("{gap_em:.1}em")
        };
        let line_height =
            (self.line_spacing_percent > 0).then(|| self.line_spacing_percent as f32 / 100.0);
        let lh_decl = line_height.map(|lh| {
            if self.fine_typesetting {
                format!("\n    line-height: {lh:.2};")
            } else {
                format!("\n    line-height: {lh:.2} !important;")
            }
        });
        let lh_str = lh_decl.as_deref().unwrap_or("");
        let mut css = if self.fine_typesetting {
            format!(
                "body {{{lh_str}\n    page-break-before: always;\n}}\np {{\n    text-indent: {indent_str};{lh_str}\n    margin-top: 0em;\n    margin-bottom: {gap_str};\n}}"
            )
        } else {
            format!(
                "body {{\n    text-indent: {indent_str} !important;{lh_str}\n    page-break-before: always !important;\n}}\np {{\n    text-indent: {indent_str} !important;{lh_str}\n    margin-top: 0em !important;\n    margin-bottom: {gap_str} !important;\n}}"
            )
        };
        if self.letter_spacing_em.is_finite() && self.letter_spacing_em.abs() > 0.0001 {
            let clamped = self.letter_spacing_em.clamp(-0.5, 2.0);
            css.push_str(&format!(
                "\nbody, p, div, span, li {{\n    letter-spacing: {clamped:.3}em !important;\n}}"
            ));
        }
        if self.vertical {
            css.push_str("\nbody { writing-mode: vertical-rl; }");
        }
        if let Some(extra) = self.user_css.as_deref() {
            if !extra.is_empty() {
                css.push('\n');
                css.push_str(extra);
            }
        }
        css
    }

    pub(crate) fn layout(&self) -> SdkResult<LayoutSettings> {
        validate_page_size(self.size())?;
        let layout = LayoutSettings {
            font_size_px: self.font_size_px,
            line_spacing_percent: self.line_spacing_percent,
            margins: Margins {
                left: self.margin_horizontal_px,
                right: self.margin_horizontal_px,
                top: self.margin_vertical_px,
                bottom: self.margin_vertical_px,
            },
            font_face: self.font_face.clone(),
            fallback_font_faces: self.fallback_font_faces.clone(),
            embedded_styles: self.embedded_styles,
            embedded_fonts: self.embedded_fonts,
            fine_typesetting: self.fine_typesetting,
            font_weight: self.font_weight.clamp(MIN_FONT_WEIGHT, MAX_FONT_WEIGHT),
            dpi: self.dpi,
            user_css: Some(self.build_reader_css()),
            force_bw_text: self.force_bw_text,
        };
        layout.validate()?;
        if self.margin_horizontal_px.saturating_mul(2) >= self.width
            || self.margin_vertical_px.saturating_mul(2) >= self.height
        {
            return Err(SdkError::Invalid(
                "margins leave no room for page content".into(),
            ));
        }
        Ok(layout)
    }
}

/// Native location in the current pagination.
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderPosition {
    /// Zero-based page index.
    pub page: u32,
    /// Total pages.
    pub page_count: u32,
    /// Native document location.
    pub xpointer: String,
    /// Fraction of pages through the end of this page, from zero to one.
    pub fraction: f64,
}

/// Page pixels and their reader position.
pub struct ReaderPage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes per row.
    pub stride: u64,
    /// Packed straight-alpha RGBA8888 pixels in row-major order.
    pub rgba: Vec<u8>,
    /// Zero-based page index.
    pub page: u32,
    /// Total pages.
    pub page_count: u32,
    /// Native document location.
    pub xpointer: String,
    /// Fraction of pages through the end of this page, from zero to one.
    pub fraction: f64,
}

/// A newly opened reader.
pub struct ReaderOpenResult {
    /// Opaque handle for reader entry points.
    pub handle: u64,
    /// Initial zero-based page index.
    pub page: u32,
    /// Total pages.
    pub page_count: u32,
    /// Initial native document location.
    pub xpointer: String,
    /// Fraction of pages through the end of the initial page, from zero to one.
    pub fraction: f64,
    /// The persisted location could not be restored by the current engine.
    pub resume_failed: bool,
}

/// An item in the flattened table of contents.
pub struct ReaderTocEntry {
    /// Chapter title.
    pub title: String,
    /// Nesting level, starting at zero.
    pub level: u32,
    /// Native chapter position.
    pub xpointer: String,
    /// Zero-based page index.
    pub page: u32,
}

/// Axis-aligned rectangle in page pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ReaderRect {
    /// Left edge in pixels, inclusive.
    pub x: i32,
    /// Top edge in pixels, inclusive.
    pub y: i32,
    /// Width in pixels.
    pub width: i32,
    /// Height in pixels.
    pub height: i32,
}

/// Selectable word or CJK character on a rendered page.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ReaderWord {
    /// Text of the word or character.
    pub text: String,
    /// Bounding rectangles in page pixel coordinates.
    pub rects: Vec<ReaderRect>,
    /// Native start XPointer of the word.
    pub start_xpointer: String,
    /// Native end XPointer of the word.
    pub end_xpointer: String,
}

/// Note variants supported when editing from the SDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderNoteKind {
    /// A selected range with an optional comment.
    Annotation,
    /// A point in the document.
    Bookmark,
}

/// Editable note fields and native range.
#[derive(Debug, Clone)]
pub struct ReaderNoteEdit {
    /// Existing note ID, or empty to create a new UUID.
    pub id: Option<String>,
    /// Type of note.
    pub kind: ReaderNoteKind,
    /// Start of the range or bookmark anchor.
    pub xpointer0: String,
    /// End of a selected range.
    pub xpointer1: Option<String>,
    /// Text of the selected range.
    pub text: Option<String>,
    /// Display style, such as highlight or underline.
    pub style: Option<String>,
    /// Highlight color.
    pub color: Option<String>,
    /// User comment.
    pub note: String,
}

/// Saved note, including records pulled from clients using CFI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderNote {
    /// Unique note ID within this book.
    pub id: String,
    /// Wire note type.
    pub kind: String,
    /// Start XPointer, if present.
    pub xpointer0: Option<String>,
    /// End XPointer, if present.
    pub xpointer1: Option<String>,
    /// CFI data retained from another client.
    pub cfi: Option<String>,
    /// Selected text.
    pub text: Option<String>,
    /// Display style.
    pub style: Option<String>,
    /// Highlight color.
    pub color: Option<String>,
    /// User comment.
    pub note: String,
}

impl From<DbBookNote> for ReaderNote {
    fn from(note: DbBookNote) -> Self {
        Self {
            id: note.id,
            kind: note.kind,
            xpointer0: note.xpointer0,
            xpointer1: note.xpointer1,
            cfi: note.cfi,
            text: note.text,
            style: note.style,
            color: note.color,
            note: note.note.unwrap_or_default(),
        }
    }
}

struct Reader {
    book_hash: String,
    doc: Box<dyn Document>,
    style: ReaderStyle,
    gray: GrayBuffer,
    position: ReaderPosition,
    #[cfg(feature = "moyue-engine")]
    fonts: ReaderFontSnapshot,
}

#[cfg(feature = "moyue-engine")]
struct ReaderFontSnapshot {
    path: PathBuf,
    explicit_files: Vec<String>,
    registry: Arc<FontRegistry>,
}

#[derive(Clone)]
struct ReaderFonts {
    #[cfg(any(feature = "crengine", feature = "moyue-engine"))]
    directory: PathBuf,
    #[cfg(feature = "moyue-engine")]
    registry: Arc<FontRegistry>,
}

pub(crate) struct ReaderManager {
    last_handle: u64,
    readers: HashMap<u64, Reader>,
    fonts: ReaderFonts,
}

impl ReaderManager {
    pub(crate) fn new(database_path: &Path) -> Self {
        let parent = database_path.parent().unwrap_or_else(|| Path::new("."));
        Self::with_fonts_directory(parent.join("fonts"))
    }

    pub(crate) fn with_fonts_directory(directory: PathBuf) -> Self {
        #[cfg(feature = "moyue-engine")]
        let registry = {
            let mut registry = FontRegistry::default();
            registry.prefer_reader_face();
            registry.register_font_directory(&directory);
            Arc::new(registry)
        };
        #[cfg(not(any(feature = "crengine", feature = "moyue-engine")))]
        let _ = directory;
        Self {
            last_handle: 0,
            readers: HashMap::new(),
            fonts: ReaderFonts {
                #[cfg(any(feature = "crengine", feature = "moyue-engine"))]
                directory,
                #[cfg(feature = "moyue-engine")]
                registry,
            },
        }
    }

    fn insert(&mut self, reader: Reader) -> SdkResult<u64> {
        let handle = self
            .last_handle
            .checked_add(1)
            .ok_or_else(|| SdkError::Invalid("reader handle space exhausted".into()))?;
        self.readers.insert(handle, reader);
        self.last_handle = handle;
        Ok(handle)
    }

    fn get(&mut self, handle: u64) -> SdkResult<&mut Reader> {
        self.readers.get_mut(&handle).ok_or_else(unknown_reader)
    }
}

fn unknown_reader() -> SdkError {
    SdkError::NotFound("unknown reader handle".into())
}

#[cfg(feature = "moyue-engine")]
fn build_moyue_engine(
    registry: &Arc<FontRegistry>,
    fonts: &[String],
    script_conversion: ReaderScriptConversion,
) -> SdkResult<MoyueEngine> {
    let engine = if fonts.is_empty() {
        MoyueEngine::new(Arc::clone(registry))
    } else {
        let mut registry = registry.as_ref().clone();
        for font in fonts {
            registry
                .register_font_file_faces(font)
                .map_err(|error| match error {
                    inkread_engine::Error::Open(detail) => SdkError::Io(detail),
                    other => other.into(),
                })?;
        }
        MoyueEngine::new(Arc::new(registry))
    };
    Ok(engine
        .with_reader_css_defaults()
        .with_script_conversion(script_conversion.into()))
}

#[cfg(all(feature = "crengine", not(feature = "moyue-engine")))]
fn build_crengine(fonts: &ReaderFonts, explicit: &[String]) -> SdkResult<CrengineEngine> {
    let mut managed: Vec<_> = fonts
        .directory
        .read_dir()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc")
                })
                && path.is_file()
        })
        .collect();
    managed.sort_unstable();
    if explicit.is_empty() {
        match CrengineEngine::with_default_fonts() {
            Ok(engine) => {
                // A corrupt externally added font must not prevent the default fonts from working.
                for file in managed {
                    let _ = engine.register_fonts(&[file]);
                }
                return Ok(engine);
            }
            Err(error) if managed.is_empty() => return Err(error.into()),
            Err(_) => {}
        }
    }
    Ok(CrengineEngine::new(
        explicit.iter().map(PathBuf::from).chain(managed).collect(),
    )?)
}

/// Return the installed reader font families, including fonts managed by this profile.
pub fn reader_list_fonts(sdk: &Sdk) -> SdkResult<Vec<String>> {
    let fonts = &lock(&sdk.readers)?.fonts;
    #[cfg(feature = "moyue-engine")]
    return Ok(fonts.registry.available_families());
    #[cfg(all(feature = "crengine", not(feature = "moyue-engine")))]
    return Ok(build_crengine(fonts, &[])?.font_faces());
    #[cfg(not(any(feature = "crengine", feature = "moyue-engine")))]
    {
        let _ = fonts;
        Ok(Vec::new())
    }
}

/// Copy a font into the managed font directory and return the refreshed family list.
pub fn reader_import_font(sdk: &Sdk, path: String) -> SdkResult<Vec<String>> {
    #[cfg(any(feature = "crengine", feature = "moyue-engine"))]
    {
        let source = Path::new(&path);
        if !source.is_file() {
            return Err(SdkError::Invalid(
                "font import requires a regular file".into(),
            ));
        }
        let mut source = fs::File::open(source)?;
        let mut header = [0; 4];
        let extension = match source.read_exact(&mut header).map(|()| &header) {
            Ok(b"ttcf") => "ttc",
            Ok(b"OTTO") => "otf",
            Ok(b"\0\x01\0\0" | b"true") => "ttf",
            _ => {
                return Err(SdkError::Invalid(
                    "unsupported font file (TTF, OTF or TTC required)".into(),
                ))
            }
        };
        let directory = lock(&sdk.readers)?.fonts.directory.clone();
        fs::create_dir_all(&directory)?;
        let mut staging = tempfile::NamedTempFile::new_in(&directory)?;
        staging.write_all(&header)?;
        io::copy(&mut source, &mut staging)?;
        staging.as_file().sync_all()?;
        #[cfg(feature = "moyue-engine")]
        FontRegistry::empty().register_font_file_faces(staging.path())?;

        let destination = directory.join(format!("{}.{}", Uuid::new_v4(), extension));
        staging
            .persist_noclobber(&destination)
            .map_err(|error| error.error)?;
        let result = register_imported_font(sdk, &destination);
        if result.is_err() {
            let _ = fs::remove_file(destination);
        }
        result
    }
    #[cfg(not(any(feature = "crengine", feature = "moyue-engine")))]
    {
        let _ = (sdk, path);
        Err(SdkError::Engine(
            "font import requires a reader engine".into(),
        ))
    }
}

#[cfg(feature = "moyue-engine")]
fn register_imported_font(sdk: &Sdk, path: &Path) -> SdkResult<Vec<String>> {
    let mut readers = lock(&sdk.readers)?;
    let registry = Arc::make_mut(&mut readers.fonts.registry);
    registry.register_font_file_faces(path)?;
    Ok(registry.available_families())
}

#[cfg(all(feature = "crengine", not(feature = "moyue-engine")))]
fn register_imported_font(sdk: &Sdk, path: &Path) -> SdkResult<Vec<String>> {
    let initial = CrengineEngine::with_default_fonts()
        .or_else(|_| CrengineEngine::new(vec![path.to_path_buf()]))?;
    initial.register_fonts(&[path])?;
    reader_list_fonts(sdk)
}

/// Open a document using the active engine backend.
///
/// Feature selection policy when both engine features are enabled:
/// `moyue-engine` takes precedence over `crengine` so additive invocations such as
/// `--features moyue-engine` (with default `crengine` still enabled) run on `MoyueEngine`,
/// while the default build (`crengine` only) preserves `CrengineEngine` behavior unchanged.
fn open_document(
    path: &Path,
    style: &ReaderStyle,
    fonts: &ReaderFonts,
    explicit_files: &[String],
) -> SdkResult<Box<dyn Document>> {
    let layout = style.layout()?;
    #[cfg(feature = "moyue-engine")]
    {
        let engine = build_moyue_engine(&fonts.registry, explicit_files, style.script_conversion)?;
        let mut doc = engine.open(path, style.size(), &layout)?;
        // SDK reader endpoints expose synchronous exact page counts, TOC targets and restyle
        // snapshots through the shared `Document` trait, so materialize full pagination on open.
        if doc.is_partial_rerender_enabled() || doc.is_rerender_delayed() {
            doc.enable_partial_rerender(false)?;
        }
        Ok(doc)
    }
    #[cfg(all(feature = "crengine", not(feature = "moyue-engine")))]
    {
        let engine = build_crengine(fonts, explicit_files)?;
        Ok(engine.open(path, style.size(), &layout)?)
    }
    #[cfg(not(any(feature = "crengine", feature = "moyue-engine")))]
    {
        let _ = (path, fonts, explicit_files, layout);
        Err(SdkError::Engine(
            "reader requires the crengine or moyue-engine feature".into(),
        ))
    }
}

/// Normalize a raw XPointer string, stripping surrounding whitespace and an
/// optional `moyue:` or `xpointer:` prefix produced by `aristotle-render`.
fn normalize_xpointer(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let body = trimmed
        .strip_prefix("moyue:")
        .or_else(|| trimmed.strip_prefix("xpointer:"))
        .unwrap_or(trimmed)
        .trim();
    (body.starts_with('/') && body.len() > 1).then(|| body.to_string())
}

/// Tag a `moyue-engine` TXT XPointer with the `moyue:` prefix so Moyue Cloud
/// can distinguish screen-size-independent native TXT anchors from legacy
/// local-EPUB XPointers.
fn format_moyue_txt_xpointer(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(body) = trimmed.strip_prefix("moyue:").map(str::trim) {
        if body.starts_with('/') && body.len() > 1 {
            return format!("moyue:{body}");
        }
    }
    if let Some(body) = normalize_xpointer(trimmed) {
        format!("moyue:{body}")
    } else {
        trimmed.to_string()
    }
}

/// Resolve an XPointer against `doc`, trying exact match first and then
/// progressively coarser structural ancestors (text node start, parent element,
/// chapter `DocFragment[N]`) before falling back to percentage.
fn resolve_xpointer_with_fallback(doc: &dyn Document, raw: &str) -> Option<(u32, String)> {
    let normalized = normalize_xpointer(raw)?;
    if let Ok(page) = doc.page_of_xpointer(&normalized) {
        return Some((page, normalized));
    }
    // If a trailing `/text().<offset>` is slightly out of range (e.g. whitespace
    // folding across engines), try the start of the same text node first.
    if let Some((prefix, _)) = normalized.rsplit_once("/text().") {
        let zeroed = format!("{prefix}/text().0");
        if let Ok(page) = doc.page_of_xpointer(&zeroed) {
            return Some((page, zeroed));
        }
    }
    // Walk up the DOM path down to `/body/DocFragment[N]` so we stay in the
    // exact paragraph/chapter instead of falling back to coarse page ratio.
    let mut current = normalized.as_str();
    while let Some((parent, _)) = current.rsplit_once('/') {
        if parent.is_empty() || parent == "/body" {
            break;
        }
        if let Ok(page) = doc.page_of_xpointer(parent) {
            return Some((page, parent.to_string()));
        }
        current = parent;
    }
    None
}

/// Derive a chapter-level XPointer (`/body/DocFragment[N]`) from an EPUB CFI
/// such as `epubcfi(/6/4!/4/2/1:12)` when no XPointer is present.
fn resolve_cfi_chapter_fallback(doc: &dyn Document, cfi: &str) -> Option<(u32, String)> {
    let inner = cfi
        .trim()
        .strip_prefix("epubcfi(")?
        .strip_suffix(')')?
        .trim();
    let rest = inner.strip_prefix("/6/")?;
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let step: u32 = rest[..digits_len].parse().ok()?;
    if step < 2 || !step.is_multiple_of(2) {
        return None;
    }
    let fragment = step / 2;
    let candidate = format!("/body/DocFragment[{fragment}]");
    doc.page_of_xpointer(&candidate)
        .ok()
        .map(|page| (page, candidate))
}

fn position(doc: &dyn Document, page: u32, anchor: Option<String>) -> SdkResult<ReaderPosition> {
    let page_count = doc.page_count();
    if page >= page_count {
        return Err(SdkError::Engine(format!(
            "page {page} is outside 0..{page_count}"
        )));
    }
    let xpointer = match anchor {
        Some(anchor) => anchor,
        None => doc.page_xpointer(page)?,
    };
    Ok(ReaderPosition {
        page,
        page_count,
        xpointer,
        fraction: f64::from(page + 1) / f64::from(page_count),
    })
}

/// Open an imported book and restore its XPointer when valid. Supply font files for platforms
/// where the engine has no suitable system fonts. Use [`reader_list_notes`] to load annotations.
pub fn reader_open(
    sdk: &Sdk,
    book_hash: String,
    style: ReaderStyle,
    font_files: Vec<String>,
) -> SdkResult<ReaderOpenResult> {
    let (path, book, config) = {
        let connection = lock(&sdk.db)?;
        let book = live_book(&connection, &book_hash)?;
        let path = db::book_path(&connection, &book_hash)?
            .ok_or_else(|| SdkError::NotFound("book has no local file".into()))?;
        (
            path,
            book,
            db::config(&connection, &book_hash)?.map(|(config, _)| config),
        )
    };
    let fonts = lock(&sdk.readers)?.fonts.clone();
    let doc = open_document(Path::new(&path), &style, &fonts, &font_files)?;
    let config = config.filter(|config| {
        config.deleted_at.is_none()
            && (!is_txt_format(&book.format)
                || crate::timestamp_ms(config.updated_at.as_deref())
                    >= crate::timestamp_ms(book.updated_at.as_deref()))
    });
    let saved = config
        .as_ref()
        .and_then(|config| config.xpointer.as_deref())
        .filter(|pointer| !pointer.trim().is_empty());
    let saved_cfi = config
        .as_ref()
        .and_then(|config| config.location.as_deref())
        .filter(|cfi| !cfi.trim().is_empty());
    let restored = saved
        .and_then(|anchor| resolve_xpointer_with_fallback(doc.as_ref(), anchor))
        .or_else(|| saved_cfi.and_then(|cfi| resolve_cfi_chapter_fallback(doc.as_ref(), cfi)));
    let had_location = saved.is_some() || saved_cfi.is_some();
    let fallback = config
        .as_ref()
        .and_then(|row| row.to_model().progress)
        .or(book.progress);
    let resume_failed = restored.is_none() && fallback.is_none() && had_location;
    let (page, anchor) = match (restored, fallback) {
        (Some((page, anchor)), _) => (page, Some(anchor)),
        (None, Some(progress)) => (page_for_progress(doc.page_count(), progress), None),
        (None, None) => (0, None),
    };
    let position = position(doc.as_ref(), page, anchor)?;
    let gray = GrayBuffer::new(style.width, style.height);
    let handle = lock(&sdk.readers)?.insert(Reader {
        book_hash,
        doc,
        style,
        gray,
        position: position.clone(),
        #[cfg(feature = "moyue-engine")]
        fonts: ReaderFontSnapshot {
            path: PathBuf::from(path),
            explicit_files: font_files,
            registry: fonts.registry,
        },
    })?;
    Ok(ReaderOpenResult {
        handle,
        page: position.page,
        page_count: position.page_count,
        xpointer: position.xpointer,
        fraction: position.fraction,
        resume_failed,
    })
}

/// Close a reader handle and release its native document.
pub fn reader_close(sdk: &Sdk, handle: u64) -> SdkResult<()> {
    lock(&sdk.readers)?
        .readers
        .remove(&handle)
        .map(drop)
        .ok_or_else(unknown_reader)
}

/// Render the current page, or move to and persist an explicitly requested page.
pub fn reader_render_page(sdk: &Sdk, handle: u64, page: Option<u32>) -> SdkResult<ReaderPage> {
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    let target = page.unwrap_or(reader.position.page);
    let theme = PaperTheme::from(reader.style.theme);
    let underline_gray = match reader.style.theme {
        ReaderPaperTheme::PineSootNight => 0xB8,
        ReaderPaperTheme::XuanWhite
        | ReaderPaperTheme::EyeCareBeige
        | ReaderPaperTheme::WarmParchment => 0x78,
    };
    let options = RenderOptions {
        invert_images: false,
        underline: reader.style.underline,
        underline_gray,
        underline_scope: reader.style.underline_scope,
    };
    let rgba = reader
        .doc
        .render_page_rgba(target, &mut reader.gray, &options, theme)?;
    let anchor = (target == reader.position.page).then(|| reader.position.xpointer.clone());
    let rendered = position(reader.doc.as_ref(), target, anchor)?;
    if page.is_some() {
        save_position(sdk, &reader.book_hash, &rendered, false)?;
    }
    reader.position = rendered.clone();
    Ok(ReaderPage {
        width: rgba.width(),
        height: rgba.height(),
        stride: rgba.stride(),
        rgba: rgba.into_pixels(),
        page: rendered.page,
        page_count: rendered.page_count,
        xpointer: rendered.xpointer,
        fraction: rendered.fraction,
    })
}

/// Update paper and layout settings while keeping the current native location.
pub fn reader_restyle(sdk: &Sdk, handle: u64, style: ReaderStyle) -> SdkResult<ReaderPosition> {
    let layout = style.layout()?;
    let mut readers = lock(&sdk.readers)?;
    #[cfg(feature = "moyue-engine")]
    let fonts = readers.fonts.clone();
    let reader = readers.get(handle)?;
    #[cfg(feature = "moyue-engine")]
    if !Arc::ptr_eq(&fonts.registry, &reader.fonts.registry)
        || style.script_conversion != reader.style.script_conversion
    {
        let doc = open_document(
            &reader.fonts.path,
            &style,
            &fonts,
            &reader.fonts.explicit_files,
        )?;
        let anchor = reader.position.xpointer.clone();
        let (page, restored_anchor) = match resolve_xpointer_with_fallback(doc.as_ref(), &anchor) {
            Some((page, resolved)) => (page, Some(resolved)),
            None => {
                let last = doc.page_count().saturating_sub(1);
                (reader.position.page.min(last), None)
            }
        };
        let updated = position(doc.as_ref(), page, restored_anchor)?;
        reader.doc = doc;
        reader.gray = GrayBuffer::new(style.width, style.height);
        reader.fonts.registry = fonts.registry;
        reader.style = style;
        reader.position = updated.clone();
        return Ok(updated);
    }
    let resized = style.size() != reader.style.size();
    if resized {
        reader.doc.set_layout_with_size(&layout, style.size())?;
        reader.gray = GrayBuffer::new(style.width, style.height);
    } else if layout != reader.style.layout()? {
        reader.doc.set_layout(&layout)?;
    } else {
        reader.style = style;
        return Ok(reader.position.clone());
    }
    reader.style = style;
    let anchor = reader.position.xpointer.clone();
    let page = match reader.doc.page_of_xpointer(&anchor) {
        Ok(page) => page,
        Err(error) => {
            if let Some(last) = reader.doc.page_count().checked_sub(1) {
                let page = reader.position.page.min(last);
                reader.position = position(reader.doc.as_ref(), page, None)?;
            }
            return Err(error.into());
        }
    };
    reader.position = position(reader.doc.as_ref(), page, Some(anchor))?;
    Ok(reader.position.clone())
}

/// Navigate to and persist an exact XPointer.
pub fn reader_goto_xpointer(sdk: &Sdk, handle: u64, xpointer: String) -> SdkResult<ReaderPosition> {
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    let page = reader.doc.page_of_xpointer(&xpointer)?;
    let target = position(reader.doc.as_ref(), page, Some(xpointer))?;
    save_position(sdk, &reader.book_hash, &target, false)?;
    reader.position = target.clone();
    Ok(target)
}

/// Save the visible position for an explicit push, including the first page.
pub fn reader_save_progress(sdk: &Sdk, handle: u64) -> SdkResult<()> {
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    save_position(sdk, &reader.book_hash, &reader.position, true)
}

/// Apply only the current book's cloud position to the open document.
pub fn reader_pull_progress(sdk: &Sdk, handle: u64) -> SdkResult<ReaderPosition> {
    let _cloud = lock(&sdk.cloud)?;
    let hash = lock(&sdk.readers)?.get(handle)?.book_hash.clone();
    let txt = {
        let db = lock(&sdk.db)?;
        is_txt_format(&live_book(&db, &hash)?.format)
    };
    let remote = super::sync::fetch_book_progress(sdk, &hash, txt)?;
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    let restored = remote
        .xpointer
        .as_deref()
        .and_then(|anchor| resolve_xpointer_with_fallback(reader.doc.as_ref(), anchor))
        .or_else(|| {
            remote
                .location
                .as_deref()
                .and_then(|cfi| resolve_cfi_chapter_fallback(reader.doc.as_ref(), cfi))
        })
        .map(|(page, anchor)| (page, Some(anchor)));
    let (page, anchor) = match restored {
        Some(location) => location,
        None => {
            let (page, total) = remote
                .to_model()
                .progress
                .ok_or_else(|| SdkError::Data("云端进度无法在这本书中定位".into()))?;
            (
                page_for_progress(reader.doc.page_count(), (page, total)),
                None,
            )
        }
    };
    let target = position(reader.doc.as_ref(), page, anchor)?;
    let mut db = lock(&sdk.db)?;
    let tx = db::write(&mut db)?;
    let mut config = db::config(&tx, &hash)?
        .map(|(config, _)| config)
        .unwrap_or_else(|| remote.clone());
    config.deleted_at = None;
    config.location.clone_from(&remote.location);
    let stored_xpointer = if txt && cfg!(feature = "moyue-engine") {
        format_moyue_txt_xpointer(&target.xpointer)
    } else {
        target.xpointer.clone()
    };
    config.xpointer = Some(stored_xpointer);
    config.progress = format_progress_pair(Some((target.page + 1, target.page_count)));
    if txt {
        let mut book = live_book(&tx, &hash)?;
        book.progress = remote
            .to_model()
            .progress
            .or(Some((target.page + 1, target.page_count)));
        book.updated_at.clone_from(&remote.updated_at);
        config.updated_at.clone_from(&book.updated_at);
        let (_, dirty) = db::book(&tx, &hash)?.ok_or_else(unknown_reader)?;
        db::put_book(&tx, &book, dirty)?;
    } else {
        config.updated_at.clone_from(&remote.updated_at);
    }
    // Keep local view settings, but do not immediately push the just-pulled location.
    db::put_config(&tx, &config, false)?;
    tx.commit()?;
    reader.position = target.clone();
    Ok(target)
}

pub(crate) fn page_for_progress(page_count: u32, (page, total): (u32, u32)) -> u32 {
    let last = page_count.saturating_sub(1);
    let fraction = f64::from(page.saturating_sub(1)) / f64::from(total.saturating_sub(1).max(1));
    ((f64::from(last) * fraction).round() as u32).min(last)
}

fn save_position(sdk: &Sdk, hash: &str, position: &ReaderPosition, force: bool) -> SdkResult<()> {
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let mut book = live_book(&tx, hash)?;
    let mut config = db::config(&tx, hash)?
        .map(|(row, _)| row)
        .unwrap_or_else(|| DbBookConfig {
            book_hash: hash.to_string(),
            meta_hash: book.meta_hash.clone(),
            ..DbBookConfig::default()
        });
    let page_pair = Some((position.page + 1, position.page_count));
    let progress = format_progress_pair(page_pair);
    let txt = is_txt_format(&book.format);
    let stored_xpointer = if txt && cfg!(feature = "moyue-engine") {
        format_moyue_txt_xpointer(&position.xpointer)
    } else {
        position.xpointer.clone()
    };
    if !force
        && config.xpointer.as_deref() == Some(&stored_xpointer)
        && config.progress == progress
        && config.deleted_at.is_none()
        && (!txt || book.progress == page_pair)
    {
        return Ok(());
    }
    let time = next_timestamp(&[
        book.updated_at.as_deref(),
        config.updated_at.as_deref(),
        config.deleted_at.as_deref(),
    ]);
    config.created_at.get_or_insert_with(|| time.clone());
    config.updated_at = Some(time.clone());
    config.deleted_at = None;
    config.location = None;
    config.xpointer = Some(stored_xpointer);
    config.progress = progress;
    db::put_config(&tx, &config, true)?;
    if txt && (force || book.progress != page_pair) {
        book.progress = page_pair;
        book.updated_at = Some(time);
        db::put_book(&tx, &book, true)?;
    }
    tx.commit()?;
    Ok(())
}

/// Return the document's chapter list in display order.
pub fn reader_toc(sdk: &Sdk, handle: u64) -> SdkResult<Vec<ReaderTocEntry>> {
    Ok(lock(&sdk.readers)?
        .get(handle)?
        .doc
        .toc()?
        .into_iter()
        .map(|entry| ReaderTocEntry {
            title: entry.title,
            level: entry.level,
            xpointer: entry.xpointer,
            page: entry.page,
        })
        .collect())
}

/// Return selectable words and bounding boxes for the current or requested page.
pub fn reader_page_words(sdk: &Sdk, handle: u64, page: Option<u32>) -> SdkResult<Vec<ReaderWord>> {
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    let target = page.unwrap_or(reader.position.page);
    page_words(reader.doc.as_ref(), reader.style.size(), target)
}

fn page_words(doc: &dyn Document, size: (u32, u32), page: u32) -> SdkResult<Vec<ReaderWord>> {
    Ok(doc
        .page_words(page)?
        .into_iter()
        .filter_map(|word| {
            let rects: Vec<_> = word
                .rects
                .into_iter()
                .filter_map(|rect| {
                    let x = rect.x.max(0);
                    let y = rect.y.max(0);
                    let right = rect.x.saturating_add(rect.width).min(size.0 as i32);
                    let bottom = rect.y.saturating_add(rect.height).min(size.1 as i32);
                    (x < right && y < bottom).then_some(ReaderRect {
                        x,
                        y,
                        width: right - x,
                        height: bottom - y,
                    })
                })
                .collect();
            (!rects.is_empty() && !word.text.is_empty()).then_some(ReaderWord {
                text: word.text,
                rects,
                start_xpointer: word.start_xpointer,
                end_xpointer: word.end_xpointer,
            })
        })
        .collect())
}

/// Search the entire document without changing the current position or saving progress.
pub fn reader_search_text(
    sdk: &Sdk,
    handle: u64,
    query: &str,
    max_results: Option<usize>,
) -> SdkResult<Vec<ReaderSearchHit>> {
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    search::search(reader.doc.page_count(), query, max_results, |page| {
        page_words(reader.doc.as_ref(), reader.style.size(), page)
    })
}

/// Resolve existing anchors in the current layout without moving or saving progress.
/// An unresolvable anchor produces a null entry at its original index.
pub fn reader_resolve_pages(
    sdk: &Sdk,
    handle: u64,
    xpointers: &[String],
) -> SdkResult<Vec<Option<u32>>> {
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    Ok(xpointers
        .iter()
        .map(|anchor| reader.doc.page_of_xpointer(anchor).ok())
        .collect())
}

/// List active notes and bookmarks for an open book.
pub fn reader_list_notes(sdk: &Sdk, handle: u64) -> SdkResult<Vec<ReaderNote>> {
    let mut readers = lock(&sdk.readers)?;
    let book_hash = &readers.get(handle)?.book_hash;
    let connection = lock(&sdk.db)?;
    Ok(list_notes(&connection, book_hash)?
        .into_iter()
        .map(Into::into)
        .collect())
}

/// Create or update a note or bookmark using native locations.
pub fn reader_save_note(sdk: &Sdk, handle: u64, edit: ReaderNoteEdit) -> SdkResult<ReaderNote> {
    let mut readers = lock(&sdk.readers)?;
    let reader = readers.get(handle)?;
    let page = reader.doc.page_of_xpointer(&edit.xpointer0)?;
    let (kind, end) = match edit.kind {
        ReaderNoteKind::Bookmark => ("bookmark", None),
        ReaderNoteKind::Annotation => {
            let end = edit
                .xpointer1
                .filter(|anchor| !anchor.is_empty())
                .ok_or_else(|| SdkError::Invalid("annotations need an end XPointer".into()))?;
            reader.doc.page_of_xpointer(&end)?;
            ("annotation", Some(end))
        }
    };
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let book = live_book(&tx, &reader.book_hash)?;
    let mut note = match edit.id.filter(|id| !id.is_empty()) {
        Some(id) => db::note(&tx, &book.book_hash, &id)?
            .map(|(note, _)| note)
            .ok_or_else(|| SdkError::NotFound("unknown note ID".into()))?,
        None => DbBookNote {
            book_hash: book.book_hash,
            meta_hash: book.meta_hash,
            id: Uuid::new_v4().to_string(),
            ..DbBookNote::default()
        },
    };
    if note.xpointer0.as_deref() != Some(&edit.xpointer0) || note.xpointer1 != end {
        note.cfi = None;
    }
    let time = next_timestamp(&[note.updated_at.as_deref(), note.deleted_at.as_deref()]);
    note.created_at.get_or_insert_with(|| time.clone());
    note.updated_at = Some(time);
    note.deleted_at = None;
    note.kind = kind.into();
    note.xpointer0 = Some(edit.xpointer0);
    note.xpointer1 = end;
    note.page = Some(page + 1);
    note.text = edit.text;
    note.style = edit.style;
    note.color = edit.color;
    note.note = Some(edit.note);
    db::put_note(&tx, &note, true)?;
    tx.commit()?;
    Ok(note.into())
}

/// Mark a note as deleted and retain its tombstone for sync.
pub fn reader_delete_note(sdk: &Sdk, handle: u64, note_id: String) -> SdkResult<()> {
    let mut readers = lock(&sdk.readers)?;
    let hash = &readers.get(handle)?.book_hash;
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let (mut note, _) = db::note(&tx, hash, &note_id)?
        .ok_or_else(|| SdkError::NotFound("unknown note ID".into()))?;
    if note.deleted_at.is_none() {
        note.deleted_at = Some(next_timestamp(&[note.updated_at.as_deref()]));
        db::put_note(&tx, &note, true)?;
    }
    tx.commit()?;
    Ok(())
}
