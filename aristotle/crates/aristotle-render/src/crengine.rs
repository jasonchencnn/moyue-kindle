// SPDX-License-Identifier: AGPL-3.0-or-later
//! Laying a book out with crengine-ng, through the readest engine crate.
//!
//! Behind the `crengine` cargo feature (off by default). crengine-ng has its
//! own CSS engine and font handling: it lays the book out once and hands out
//! pages as 8-bit grayscale buffers. Aristotle's side of the deal is small:
//! the geometry (see [`crate::style::Style`]), the fonts, and the conversion
//! of a grayscale buffer into a [`crate::page::Page`].
//!
//! Unlike Plato's engine, crengine addresses a place in the book with an
//! XPointer (a path into the book's DOM), not with a page number, so the
//! engine's positions survive a re-layout: see [`crate::book::Position`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;

#[cfg(feature = "crengine")]
use inkread_engine::crengine::CrengineEngine;
#[cfg(feature = "crengine")]
use inkread_engine::Engine as _;
use inkread_engine::{
    Document, LayoutSettings, Margins, TocEntry, MAX_DPI, MAX_FONT_SIZE_PX,
    MAX_LINE_SPACING_PERCENT, MAX_MARGIN_PX, MAX_PAGE_DIMENSION_PX, MIN_DPI, MIN_FONT_SIZE_PX,
    MIN_LINE_SPACING_PERCENT,
};
use inkread_platform::GrayBuffer;
use plato_core::anyhow::{format_err, Error};

use crate::style::Style;

/// The fonts crengine registers, relative to the data directory.
///
/// The serif is the Literata the rest of Aristotle uses; the Chinese face is
/// the merged DejaVu Sans + Noto Sans SC file the UI package ships.
pub(crate) const FONT_FILES: &[&str] = &[
    "serif/Literata-Regular.ttf",
    "serif/Literata-Italic.ttf",
    "serif/Literata-Bold.ttf",
    "serif/Literata-BoldItalic.ttf",
    "fonts/DejaVuSans-Symbols.ttf",
];

/// The face the body text is set in.
pub(crate) const LATIN_FACE: &str = "Literata";

/// The face Chinese, Japanese and Korean glyphs are set in.
pub(crate) const CJK_FACE: &str = "Noto Sans SC";

/// The directory the document cache lives in, under the library's data
/// directory.
pub const CACHE_DIR: &str = "crengine-cache";

/// How much space the document cache may use, in bytes.
///
/// 64 MB is about forty books' worth of cache files: a 1.2 MB EPUB lays out
/// to roughly 1.5 MB of cache. The cache is a cache: when it grows past this
/// the oldest books are dropped from it.
pub const CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Turn on crengine's document cache, under the library's data directory.
///
/// The cache holds the parsed document, so opening the same book again does
/// not have to parse it a second time; crengine also keeps the layout in
/// there and reuses it when the render context still matches. The library's
/// data directory is the right place for it: it is emptied with the rest of
/// the library's data, and it is on the device's own storage rather than in
/// the slow system partition.
///
/// The cache is process-wide, so this is called once, when the app starts.
/// Not being able to set it up is not fatal: the reader lays books out the
/// slow way, as it did before.
#[cfg(feature = "crengine")]
pub fn configure_cache(data_dir: &Path) -> Result<(), Error> {
    let dir = data_dir.join(CACHE_DIR);
    inkread_engine::crengine::configure_cache(&dir, CACHE_MAX_BYTES)
        .map_err(|e| format_err!("crengine cache: {e}"))
}

/// A chapter start named by the book's table of contents.
///
/// crengine merges the EPUB spine items into one DOM and prefixes every id
/// with the fragment it came from (`_doc_fragment_2_ chapter3`, see
/// `ldomDocumentFragmentWriter::convertId` in the vendored engine), so the
/// rule has to name that prefixed attribute value, not the bare id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterAnchor {
    /// Zero-based spine item index, as crengine numbers `DocFragment`s.
    pub spine: usize,
    /// The target element's id in that spine item, without the leading `#`.
    pub id: String,
}

/// A document that supplies page indices and grayscale rasters.
pub struct PagedDoc {
    doc: Backend,
    #[cfg(feature = "moyue-engine")]
    moyue_idle_failed: bool,
    #[cfg(feature = "moyue-engine")]
    moyue_fixed: bool,
    /// The layout the book was laid out with.
    layout: LayoutSettings,
    /// Chapter starts from the book's table of contents: they survive a
    /// restyle because every new layout is built from the same anchors.
    #[cfg(feature = "crengine")]
    chapter_anchors: Option<Vec<ChapterAnchor>>,
    /// The text block's size in pixels: what crengine lays out into.
    width: u32,
    height: u32,
    /// Where the text block starts on the screen.
    top: i32,
    page_words_calls: AtomicUsize,
}

enum Backend {
    #[cfg(feature = "crengine")]
    Crengine(Box<dyn Document>),
    #[cfg(feature = "moyue-engine")]
    Moyue(Box<moyue_engine::MoyueDocument>),
}

impl std::ops::Deref for Backend {
    type Target = dyn Document;

    fn deref(&self) -> &Self::Target {
        match self {
            #[cfg(feature = "crengine")]
            Self::Crengine(doc) => doc.as_ref(),
            #[cfg(feature = "moyue-engine")]
            Self::Moyue(doc) => doc.as_ref(),
        }
    }
}

impl std::ops::DerefMut for Backend {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            #[cfg(feature = "crengine")]
            Self::Crengine(doc) => doc.as_mut(),
            #[cfg(feature = "moyue-engine")]
            Self::Moyue(doc) => doc.as_mut(),
        }
    }
}

#[cfg(feature = "crengine")]
pub use PagedDoc as CrengineDoc;

impl PagedDoc {
    /// Open `path` and lay it out for `style`.
    ///
    /// The layout is the text block's size in pixels: the same area Plato's
    /// engine is given, so both engines put the text in the same place.
    #[cfg(feature = "crengine")]
    pub fn open(path: &Path, style: &Style) -> Result<CrengineDoc, Error> {
        Self::open_with_progress_and_chapters(path, style, None, &[])
    }

    /// Open `path` and lay it out for `style`, reporting formatting progress (0..=100)
    /// to `progress` if provided.
    #[cfg(feature = "crengine")]
    pub fn open_with_progress(
        path: &Path,
        style: &Style,
        progress: Option<&Arc<AtomicU8>>,
    ) -> Result<CrengineDoc, Error> {
        Self::open_with_progress_and_chapters(path, style, progress, &[])
    }

    /// Open `path` and lay it out for `style`, reporting progress and starting
    /// each table of contents anchor on a new page.
    ///
    /// The anchors come from the EPUB's own navigation, so a mid-chapter
    /// heading the table of contents does not name never forces a page. The
    /// rules are part of the user stylesheet at open time, which keeps the
    /// engine's warm cache usable: there is no second layout after opening.
    #[cfg(feature = "crengine")]
    pub fn open_with_progress_and_chapters(
        path: &Path,
        style: &Style,
        progress: Option<&Arc<AtomicU8>>,
        chapter_anchors: &[ChapterAnchor],
    ) -> Result<CrengineDoc, Error> {
        let engine = engine()?;
        let (size, top) = body_size(style)?;
        let (face, fallback_faces) = faces_for(&engine, style);
        let layout = layout_for(style, &face, &fallback_faces, chapter_anchors);
        let mut cb = progress.map(|p| {
            let p = p.clone();
            move |val: u32| {
                p.fetch_max(val.min(100) as u8, Ordering::Relaxed);
            }
        });
        let doc = engine
            .open_with_progress(
                path,
                size,
                &layout,
                cb.as_mut().map(|f| f as &mut dyn FnMut(u32)),
            )
            .map_err(|e| format_err!("{}: {e}", path.display()))?;
        Ok(CrengineDoc {
            doc: Backend::Crengine(doc),
            #[cfg(feature = "moyue-engine")]
            moyue_idle_failed: false,
            #[cfg(feature = "moyue-engine")]
            moyue_fixed: false,
            layout,
            chapter_anchors: Some(chapter_anchors.to_vec()),
            width: size.0,
            height: size.1,
            top,
            page_words_calls: AtomicUsize::new(0),
        })
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn open_moyue(
        path: &Path,
        style: &Style,
        progress: Option<&Arc<AtomicU8>>,
        fraction: f32,
        fixed: bool,
    ) -> Result<Self, Error> {
        if let Some(progress) = progress {
            progress.fetch_max(5, Ordering::Relaxed);
        }
        let (size, top) = if fixed {
            let (_, vp_y, vp_w, vp_h) = crate::fixed::viewport_rect(style);
            ((vp_w, vp_h), vp_y)
        } else {
            body_size(style)?
        };
        let (engine, face, fallback_faces) = crate::moyue::engine(style)?;
        let mut layout = layout_for(style, &face, &fallback_faces, &[]);
        if fixed {
            layout.margins = Margins {
                left: 0,
                right: 0,
                top: 0,
                bottom: 0,
            };
        } else if style.writing_mode.is_vertical() {
            layout
                .user_css
                .get_or_insert_with(String::new)
                .push_str("\nbody, body * { writing-mode: vertical-rl !important; }");
        }
        let mut report = progress.map(|p| {
            |value: u32| {
                p.fetch_max((10 + value.min(100) * 80 / 100) as u8, Ordering::Relaxed);
            }
        });
        let doc = engine
            .open_chapter_local(
                path,
                size,
                &layout,
                fraction,
                report.as_mut().map(|f| f as _),
            )
            .map_err(|e| format_err!("{}: {e}", path.display()))?;
        doc.current_location().map_err(|e| format_err!("{e}"))?;
        Ok(Self {
            doc: Backend::Moyue(Box::new(doc)),
            moyue_idle_failed: false,
            moyue_fixed: fixed,
            layout,
            #[cfg(feature = "crengine")]
            chapter_anchors: None,
            width: size.0,
            height: size.1,
            top,
            page_words_calls: AtomicUsize::new(0),
        })
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn moyue_fixed(&self) -> bool {
        self.moyue_fixed
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn moyue(&self) -> Option<&moyue_engine::MoyueDocument> {
        match &self.doc {
            Backend::Moyue(doc) => Some(doc),
            #[cfg(feature = "crengine")]
            Backend::Crengine(_) => None,
        }
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn moyue_spine_key(&self, location: usize) -> Option<&str> {
        self.moyue()?.spine_key(location as u32)
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn moyue_fixed_page_count(&self) -> usize {
        self.moyue()
            .map_or(0, |doc| doc.fixed_page_count() as usize)
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn moyue_fixed_page_dims(&self, page: usize) -> Option<(f32, f32)> {
        self.moyue()?.fixed_page_dims(page as u32)
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn render_moyue_fixed_page(
        &mut self,
        doc_page: usize,
        half: crate::fixed::SpreadHalf,
        fit: crate::style::FitMode,
        auto_crop: bool,
    ) -> Result<(GrayBuffer, inkread_engine::Rect), Error> {
        let half = match half {
            crate::fixed::SpreadHalf::Full => moyue_engine::FixedSpreadHalf::Full,
            crate::fixed::SpreadHalf::Left => moyue_engine::FixedSpreadHalf::Left,
            crate::fixed::SpreadHalf::Right => moyue_engine::FixedSpreadHalf::Right,
        };
        let fit = match fit {
            crate::style::FitMode::FitPage => moyue_engine::FixedFitMode::FitPage,
            crate::style::FitMode::FitWidth => moyue_engine::FixedFitMode::FitWidth,
            crate::style::FitMode::FitHeight => moyue_engine::FixedFitMode::FitHeight,
        };
        let mut buffer = GrayBuffer::new(self.width, self.height);
        let art = match &mut self.doc {
            Backend::Moyue(doc) => doc
                .render_fixed_page(doc_page as u32, half, fit, auto_crop, &mut buffer)
                .map_err(|e| format_err!("can't render fixed page {}: {e}", doc_page + 1))?,
            #[cfg(feature = "crengine")]
            Backend::Crengine(_) => {
                return Err(format_err!("fixed render requested on non-moyue backend"));
            }
        };
        Ok((buffer, art))
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn moyue_idle_pending(&self) -> bool {
        !self.moyue_idle_failed && self.moyue().is_some_and(|doc| !doc.pagination_complete())
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn step_moyue_idle(&mut self, budget_ms: u64) -> Result<bool, Error> {
        match &mut self.doc {
            Backend::Moyue(doc) => match doc.step_idle_layout(budget_ms) {
                Ok(complete) => Ok(complete),
                Err(e) => {
                    self.moyue_idle_failed = true;
                    Err(format_err!("{e}"))
                }
            },
            #[cfg(feature = "crengine")]
            Backend::Crengine(_) => Ok(false),
        }
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn moyue_neighbor(&self, location: usize, forward: bool) -> Option<usize> {
        let doc = self.moyue()?;
        match doc.neighbor_location(location as u32, forward) {
            Ok(next) => next.map(|loc| loc as usize),
            Err(e) => {
                eprintln!("aristotle-render: can't find adjacent v2 page: {e}");
                None
            }
        }
    }

    /// Lay the document out again with `style`.
    #[cfg(feature = "crengine")]
    pub fn set_layout(&mut self, style: &Style) -> Result<(), Error> {
        self.set_layout_with_progress(style, None)
    }

    /// Lay the document out again with `style`, reporting formatting progress
    /// to `progress` if provided.
    ///
    /// The page size comes from `style` too, so this is the one call that
    /// changes both the typography and the viewport: the engine resizes its
    /// view and re-paginates in the same pass, and we only publish the new
    /// geometry once that has succeeded.
    #[cfg(feature = "crengine")]
    pub fn set_layout_with_progress(
        &mut self,
        style: &Style,
        progress: Option<&Arc<AtomicU8>>,
    ) -> Result<(), Error> {
        let (size, top) = body_size(style)?;
        let anchors = self
            .chapter_anchors
            .as_deref()
            .ok_or_else(|| format_err!("reopen the document to change v2 layout"))?;
        let (face, fallback_faces) = faces_for(&engine()?, style);
        let layout = layout_for(style, &face, &fallback_faces, anchors);
        let mut cb = progress.map(|p| {
            let p = p.clone();
            move |val: u32| {
                p.store(val.min(100) as u8, Ordering::Relaxed);
            }
        });
        self.doc
            .set_layout_with_size_and_progress(
                &layout,
                size,
                cb.as_mut().map(|f| f as &mut dyn FnMut(u32)),
            )
            .map_err(|e| format_err!("set_layout: {e}"))?;
        self.layout = layout;
        self.width = size.0;
        self.height = size.1;
        self.top = top;
        Ok(())
    }

    /// The layout the book was laid out with.
    pub fn layout(&self) -> &LayoutSettings {
        &self.layout
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn title(&self) -> Option<String> {
        let title = self.doc.title();
        (!title.trim().is_empty()).then_some(title)
    }

    #[cfg(feature = "moyue-engine")]
    pub(crate) fn author(&self) -> Option<String> {
        let author = self.doc.author();
        (!author.trim().is_empty()).then_some(author)
    }

    /// The book's page count.
    pub fn page_count(&self) -> usize {
        self.doc.page_count() as usize
    }

    /// Render the page at `index` (0-based) into a grayscale buffer.
    pub fn render_page(&mut self, index: usize) -> Result<GrayBuffer, Error> {
        self.render_page_with_options(index, &inkread_engine::RenderOptions::default())
    }

    /// Render the page at `index` (0-based) into a grayscale buffer with options.
    pub fn render_page_with_options(
        &mut self,
        index: usize,
        options: &inkread_engine::RenderOptions,
    ) -> Result<GrayBuffer, Error> {
        let mut buffer = GrayBuffer::new(self.width, self.height);
        self.doc
            .render_page_with_options(index as u32, &mut buffer, options)
            .map_err(|e| format_err!("can't render page {}: {e}", index + 1))?;
        Ok(buffer)
    }

    /// Where the page at `index` starts, as an XPointer: a position that
    /// survives a re-layout of the same book better than a page number.
    pub fn page_xpointer(&self, index: usize) -> Option<String> {
        self.doc.page_xpointer(index as u32).ok()
    }

    /// The page an XPointer points at.
    pub fn page_of_xpointer(&self, xpointer: &str) -> Option<usize> {
        self.doc.page_of_xpointer(xpointer).ok().map(|p| p as usize)
    }

    /// The book's table of contents, flattened, with the page each entry
    /// starts on.
    pub fn toc(&self) -> Vec<TocEntry> {
        self.doc.toc().unwrap_or_default()
    }

    /// The words on the page at `index`, with the XPointers that start and
    /// end them.
    pub fn page_words(&self, index: usize) -> Vec<inkread_engine::Word> {
        self.page_words_calls.fetch_add(1, Ordering::Relaxed);
        self.doc.page_words(index as u32).unwrap_or_default()
    }

    /// Number of times `page_words` has been called on this document.
    pub fn page_words_calls(&self) -> usize {
        self.page_words_calls.load(Ordering::Relaxed)
    }

    /// The links on the page at `index`.
    pub fn page_links(&self, index: usize) -> Vec<inkread_engine::Link> {
        self.doc.page_links(index as u32).unwrap_or_default()
    }

    /// Where the text block starts on the screen.
    pub fn top(&self) -> i32 {
        self.top
    }

    /// Whether the document supports partial rerendering (multi-fragment + cache enabled).
    pub fn can_partial_rerender(&self) -> bool {
        self.doc.can_partial_rerender()
    }

    /// Turn partial rerender mode on or off.
    pub fn enable_partial_rerender(&mut self, enable: bool) -> Result<(), Error> {
        self.doc
            .enable_partial_rerender(enable)
            .map_err(|e| format_err!("{e}"))
    }

    /// Whether the document is currently in delayed relayout state.
    pub fn is_rerender_delayed(&self) -> bool {
        self.doc.is_rerender_delayed()
    }

    /// Complete formatting the rest of the book in the background.
    pub fn catchup_render(&mut self) -> Result<(), Error> {
        self.catchup_render_with_progress(None)
    }

    /// Complete formatting the rest of the book in the background, reporting progress.
    pub fn catchup_render_with_progress(
        &mut self,
        progress: Option<&Arc<AtomicU8>>,
    ) -> Result<(), Error> {
        let mut cb = progress.map(|p| {
            let p = p.clone();
            move |val: u32| {
                p.store(val.min(100) as u8, Ordering::Relaxed);
            }
        });
        self.doc
            .catchup_render_with_progress(cb.as_mut().map(|f| f as &mut dyn FnMut(u32)))
            .map_err(|e| format_err!("{e}"))
    }
}

pub(crate) fn resolve_font_file(file: &str) -> Option<PathBuf> {
    let p = PathBuf::from(file);
    if p.is_file() {
        return Some(p);
    }
    let data_p = Path::new("data").join(file);
    if data_p.is_file() {
        return Some(data_p);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let cache_p = PathBuf::from(home)
            .join(".cache/aristotle/render/device/data")
            .join(file);
        if cache_p.is_file() {
            return Some(cache_p);
        }
    }
    None
}

/// Register font files with crengine.
#[cfg(feature = "crengine")]
pub fn register_fonts<P: AsRef<Path>>(paths: &[P]) -> Result<(), Error> {
    #[cfg(feature = "moyue-engine")]
    crate::moyue::add_font_files(paths);
    inkread_engine::crengine::register_fonts(paths)
        .map_err(|e| format_err!("crengine register fonts: {e}"))
}

/// Register all TTF, OTF and TTC fonts found directly in `dir` with crengine.
#[cfg(feature = "crengine")]
pub fn register_font_dir(dir: &Path) -> Result<(), Error> {
    #[cfg(feature = "moyue-engine")]
    crate::moyue::add_font_dir(dir);
    let files: Vec<_> = font_paths(dir)
        .into_iter()
        .filter(|path| path.is_file())
        .collect();
    if !files.is_empty() {
        inkread_engine::crengine::register_fonts(&files)
            .map_err(|e| format_err!("crengine register fonts: {e}"))?;
    }
    Ok(())
}

pub(crate) fn font_paths(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ["ttf", "otf", "ttc"]
                        .iter()
                        .any(|kind| kind.eq_ignore_ascii_case(ext))
                })
        })
        .collect();
    paths.sort();
    paths
}

/// The engine, with the package's fonts registered.
///
/// The fonts live in the data directory, next to the ones Plato uses: the
/// serif the rest of Aristotle sets the body in, and the Chinese face the UI
/// package ships. Without them the engine falls back to its own candidates,
/// which on the host are the system's CJK fonts.
#[cfg(feature = "crengine")]
fn engine() -> Result<CrengineEngine, Error> {
    let fonts: Vec<PathBuf> = FONT_FILES
        .iter()
        .filter_map(|path| resolve_font_file(path))
        .collect();
    if fonts.is_empty() {
        return CrengineEngine::with_default_fonts().map_err(|e| format_err!("crengine: {e}"));
    }
    CrengineEngine::new(fonts).map_err(|e| format_err!("crengine: {e}"))
}

/// The face names currently registered in crengine's font manager.
#[cfg(feature = "crengine")]
pub fn registered_faces() -> Vec<String> {
    engine().map(|e| e.font_faces()).unwrap_or_default()
}

/// The faces the body text is set in: the main one, and the ones that take
/// over the glyphs it does not have.
///
/// The body is set in the Latin face, and the Chinese face takes over the Chinese
/// characters. One font for the whole book would be a compromise: a Chinese
/// book set in the Chinese face has its Latin words in a sans-serif face,
/// and Literata would never be used at all.
#[cfg(feature = "crengine")]
fn faces_for(engine: &CrengineEngine, style: &Style) -> (String, Vec<String>) {
    let faces = engine.font_faces();
    let main = if !style.font_family.is_empty() {
        faces
            .iter()
            .find(|face| face.eq_ignore_ascii_case(&style.font_family))
            .cloned()
            .or_else(|| {
                eprintln!(
                    "aristotle-render: font family {:?} not found among {:?}, falling back to {:?}",
                    style.font_family, faces, LATIN_FACE
                );
                faces
                    .iter()
                    .find(|face| face.eq_ignore_ascii_case(LATIN_FACE))
                    .cloned()
            })
    } else {
        faces
            .iter()
            .find(|face| face.eq_ignore_ascii_case(LATIN_FACE))
            .cloned()
    };

    let fallback = if !style.cjk_font_family.is_empty() {
        faces
            .iter()
            .find(|face| face.eq_ignore_ascii_case(&style.cjk_font_family))
            .cloned()
            .or_else(|| {
                eprintln!(
                    "aristotle-render: CJK font family {:?} not found among {:?}, falling back to {:?}",
                    style.cjk_font_family, faces, CJK_FACE
                );
                faces
                    .iter()
                    .find(|face| face.eq_ignore_ascii_case(CJK_FACE))
                    .cloned()
            })
    } else {
        faces
            .iter()
            .find(|face| face.eq_ignore_ascii_case(CJK_FACE))
            .cloned()
    };

    // Without the package's fonts the engine picks its own: let it, and keep
    // the Chinese face as the fallback when there is one.
    (main.unwrap_or_default(), fallback.into_iter().collect())
}

/// Generate CSS rules for CJK first-line indent and paragraph gap in uniform
/// (non-fine) override mode.
///
/// The declarations are `!important` so uniform mode takes full control over
/// poorly formatted books (READER-001 C.2). For publisher fine typesetting,
/// use [`build_typeset_css`] with `fine_typesetting = true` so book-defined
/// captions, headings, poetry, and Duokan/WeRead layouts are never overwritten.
pub fn build_cjk_css(indent_chars: usize, gap_em: f32) -> String {
    build_cjk_css_with_anchors(indent_chars, gap_em, &[])
}

/// [`build_cjk_css`], with a page break before every table of contents anchor.
pub fn build_cjk_css_with_anchors(
    indent_chars: usize,
    gap_em: f32,
    chapter_anchors: &[ChapterAnchor],
) -> String {
    build_typeset_css(indent_chars, gap_em, false, chapter_anchors)
}

/// Generate the user stylesheet for crengine according to `fine_typesetting`.
///
/// - When `fine_typesetting` is `true`, body/paragraph indent and paragraph gap
///   are emitted WITHOUT `!important` and without zeroing `margin-top`, so
///   publisher styles (centered titles, captions, epigraphs, poetry, scene
///   breaks, Duokan/WeRead/EPUB3 rules) always win while plain unstyled
///   paragraphs still follow the user's indent and gap.
/// - When `fine_typesetting` is `false`, `!important` rules enforce uniform
///   typography across the whole book.
pub fn build_typeset_css(
    indent_chars: usize,
    gap_em: f32,
    fine_typesetting: bool,
    chapter_anchors: &[ChapterAnchor],
) -> String {
    build_typeset_css_em(
        indent_chars as f32,
        gap_em,
        fine_typesetting,
        chapter_anchors,
    )
}

/// Generate the user stylesheet for crengine with fractional `indent_em` support.
pub fn build_typeset_css_em(
    indent_em: f32,
    gap_em: f32,
    fine_typesetting: bool,
    chapter_anchors: &[ChapterAnchor],
) -> String {
    build_typeset_css_full(
        indent_em,
        gap_em,
        None,
        0.0,
        fine_typesetting,
        chapter_anchors,
    )
}

/// Generate the full reader stylesheet with indent, paragraph gap, optional line height,
/// and optional letter spacing.
pub fn build_typeset_css_full(
    indent_em: f32,
    gap_em: f32,
    line_height: Option<f32>,
    letter_spacing_em: f32,
    fine_typesetting: bool,
    chapter_anchors: &[ChapterAnchor],
) -> String {
    let indent_str = if (indent_em - indent_em.round()).abs() <= 0.001 {
        format!("{}em", indent_em.round().max(0.0) as i32)
    } else {
        format!("{:.1}em", indent_em.max(0.0))
    };
    let gap_str = if gap_em <= 0.001 {
        "0em".to_string()
    } else {
        format!("{gap_em:.1}em")
    };
    let lh_decl = line_height
        .filter(|lh| lh.is_finite() && *lh > 0.0)
        .map(|lh| {
            if fine_typesetting {
                format!("\n    line-height: {lh:.2};")
            } else {
                format!("\n    line-height: {lh:.2} !important;")
            }
        });
    let lh_str = lh_decl.as_deref().unwrap_or("");
    let mut css = if fine_typesetting {
        format!(
            "body {{{lh_str}\n    page-break-before: always;\n}}\np {{\n    text-indent: {indent_str};{lh_str}\n    margin-top: 0em;\n    margin-bottom: {gap_str};\n}}"
        )
    } else {
        format!(
            "body {{\n    text-indent: {indent_str} !important;{lh_str}\n    page-break-before: always !important;\n}}\np {{\n    text-indent: {indent_str} !important;{lh_str}\n    margin-top: 0em !important;\n    margin-bottom: {gap_str} !important;\n}}"
        )
    };
    if letter_spacing_em.is_finite() && letter_spacing_em.abs() > 0.0001 {
        let clamped = letter_spacing_em.clamp(-0.5, 2.0);
        css.push_str(&format!(
            "\nbody, p, div, span, li {{\n    letter-spacing: {clamped:.3}em !important;\n}}"
        ));
    }
    for anchor in chapter_anchors {
        let id = format!("_doc_fragment_{}_ {}", anchor.spine, anchor.id);
        let Some(quoted) = css_quoted(&id) else {
            // crengine's attribute parser takes the value between quotes
            // literally, so an id holding both quote characters cannot be
            // named safely. Skipping it is better than emitting a rule that
            // matches the wrong element.
            continue;
        };
        // The body rule already starts every spine item; the anchor rule adds
        // the break inside a spine item. An inline empty `a` is a common
        // anchor target, so it needs a block box for the break to apply.
        // EPUB2 books may name an anchor with `name` instead of `id`;
        // crengine prefixes both attributes the same way.
        css.push_str(&format!(
            "\n[id={quoted}], [name={quoted}] {{\n    page-break-before: always !important;\n}}"
        ));
        css.push_str(&format!(
            "\na[id={quoted}], a[name={quoted}] {{\n    display: block !important;\n}}"
        ));
    }
    css
}

/// Quote an attribute value the way crengine's CSS parser reads it.
///
/// It copies the value between the quotes without unescaping, so a value
/// that contains both quote characters is rejected instead of escaped.
fn css_quoted(value: &str) -> Option<String> {
    if value.len() >= 500 || value.chars().any(|c| c.is_control()) {
        return None;
    }
    if !value.contains('"') {
        Some(format!("\"{value}\""))
    } else if !value.contains('\'') {
        Some(format!("'{value}'"))
    } else {
        None
    }
}

/// The page size `style` asks for, as (width, body height), plus the top of
/// the text block.
///
/// `style.width`/`style.height` are checked before [`Style::body()`]: a
/// height past `i32::MAX` wraps to a negative number there, and the
/// subtraction can overflow (a panic in debug builds) before the size ever
/// reaches the engine. A body height that underflowed (a screen shorter than
/// the footer margin) is not a page size either: `Style::body()` wraps it
/// into a huge number.
fn body_size(style: &Style) -> Result<((u32, u32), i32), Error> {
    if style.width == 0
        || style.width > MAX_PAGE_DIMENSION_PX
        || style.height == 0
        || style.height > MAX_PAGE_DIMENSION_PX
    {
        return Err(format_err!(
            "page size {}x{} is not valid",
            style.width,
            style.height
        ));
    }
    if style.has_vertical_margin_override() {
        return Ok(((style.width, style.height), 0));
    }
    let m = style.margin_px().clamp(0, MAX_MARGIN_PX as i32);
    let top = style.text_top as i32 - m;
    let bottom = style.height as i32 - style.text_bottom as i32 + m;
    let body_height = (bottom - top) as u32;
    let size = (style.width, body_height);
    if size.1 == 0 || size.1 > MAX_PAGE_DIMENSION_PX {
        return Err(format_err!("page size {}x{} is not valid", size.0, size.1));
    }
    Ok((size, top))
}

/// crengine's layout parameters, from Aristotle's style.
///
/// The margins are the same on all four sides, as in Plato: the layout area
/// is the text block plus its margins, and the chrome (header and footer)
/// lives outside it.
fn layout_for(
    style: &Style,
    face: &str,
    fallback_faces: &[String],
    chapter_anchors: &[ChapterAnchor],
) -> LayoutSettings {
    // Plato takes the font size in points and the dpi; crengine wants
    // device pixels.
    let font_size_px = ((style.font_size * style.dpi as f32) / 72.0)
        .round()
        .clamp(MIN_FONT_SIZE_PX as f32, MAX_FONT_SIZE_PX as f32) as u32;
    let line_spacing_percent = ((style.line_height * 100.0).round() as u32)
        .clamp(MIN_LINE_SPACING_PERCENT, MAX_LINE_SPACING_PERCENT);
    let left = style.margin_left_px().clamp(0, MAX_MARGIN_PX as i32) as u32;
    let right = style.margin_right_px().clamp(0, MAX_MARGIN_PX as i32) as u32;
    let (top, bottom) = if style.has_vertical_margin_override() {
        (
            style
                .margin_top_px()
                .max(style.text_top as i32)
                .clamp(0, MAX_MARGIN_PX as i32) as u32,
            style
                .margin_bottom_px()
                .max(style.text_bottom as i32)
                .clamp(0, MAX_MARGIN_PX as i32) as u32,
        )
    } else {
        let margin = style.margin_px().clamp(0, MAX_MARGIN_PX as i32) as u32;
        (margin, margin)
    };
    let css = build_typeset_css_full(
        style.cjk_indent_em(),
        style.cjk_gap,
        Some(style.line_height),
        style.letter_spacing,
        style.fine_typesetting,
        chapter_anchors,
    );
    let user_css = Some(css);
    let dpi = u32::from(style.dpi).clamp(MIN_DPI, MAX_DPI);
    LayoutSettings {
        font_size_px,
        line_spacing_percent,
        margins: Margins {
            left,
            right,
            top,
            bottom,
        },
        font_face: face.to_string(),
        // The glyphs the main face does not have: the Chinese ones.
        fallback_font_faces: fallback_faces.to_vec(),
        // Fine typesetting preserves the book's own CSS stylesheets; turning
        // it off strips publisher styles so the reader's uniform typography
        // takes full control.
        embedded_styles: style.fine_typesetting,
        embedded_fonts: style.fine_typesetting && style.embedded_fonts,
        fine_typesetting: style.fine_typesetting,
        // The engine treats this as a base weight and shifts the book's own
        // weights relative to it (see `LayoutSettings::font_weight`).
        font_weight: style.font_weight,
        dpi,
        user_css,
        // The engine draws every glyph in pure black, ignoring pale or
        // coloured book colours: the black-and-white mode.
        force_bw_text: style.bw_enhance,
    }
}

/// The directory a page belongs to.
///
/// The book's table of contents is a tree; the engine hands it over
/// flattened, with the level of every entry. An entry owns the pages from
/// its own page to the page of the next entry of the same or a shallower
/// level; a page inside several entries' ranges belongs to the deepest one.
/// The pages before the first entry belong to no entry.
pub fn chapter_of_page(entries: &[TocEntry], page: u32) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (index, entry) in entries.iter().enumerate() {
        if entry.page > page {
            continue;
        }
        let end = entries[index + 1..]
            .iter()
            .find(|next| next.level <= entry.level)
            .map(|next| next.page)
            .unwrap_or(u32::MAX);
        if page >= end {
            continue;
        }
        match best {
            Some(current) if entries[current].level >= entry.level => {}
            _ => best = Some(index),
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::style::{FONT_WEIGHT_BOLD, FONT_WEIGHT_LIGHT};

    /// A table of contents entry.
    fn entry(title: &str, level: u32, page: u32) -> TocEntry {
        TocEntry {
            title: title.to_string(),
            level,
            xpointer: format!("/body/DocFragment[{page}]"),
            page,
        }
    }

    #[test]
    fn the_font_files_are_the_packages_own() {
        // The serif is what the rest of Aristotle sets the body in, the CJK
        // face is what the UI package ships.
        assert!(FONT_FILES.contains(&"serif/Literata-Regular.ttf"));
        assert!(FONT_FILES.contains(&"fonts/DejaVuSans-Symbols.ttf"));
    }

    #[test]
    fn the_layout_follows_aristotles_style() {
        let style = Style::pw4();
        let layout = layout_for(&style, "Literata", &["Noto Sans SC".to_string()], &[]);
        // 10 pt at 300 dpi is 42 px.
        assert_eq!(layout.font_size_px, 42);
        // 1.3 em is 130 %, passed through directly now that MIN_LINE_SPACING_PERCENT is 0.
        assert_eq!(layout.line_spacing_percent, 130);
        // 5 mm at 300 dpi is 59 px, on all four sides, as in Plato.
        let margin = style.margin_px() as u32;
        assert_eq!(margin, 59);
        assert_eq!(layout.margins.left, margin);
        assert_eq!(layout.margins.right, margin);
        assert_eq!(layout.margins.top, margin);
        assert_eq!(layout.margins.bottom, margin);
        assert_eq!(layout.font_face, "Literata");
        assert!(layout.embedded_styles);
        assert!(layout.fine_typesetting);
        assert_eq!(layout.dpi, 300);
        let css = layout.user_css.as_deref().expect("the CJK sheet is set");
        assert!(css.contains("text-indent: 2em;"), "{css}");
        assert!(!css.contains("text-indent: 2em !important;"), "{css}");
        assert!(css.contains("page-break-before: always;"), "{css}");
    }

    #[test]
    fn an_invalid_page_size_is_rejected_before_body_wraps() {
        // Past i32::MAX, `Style::body()`'s `height as i32` goes negative and
        // the subtraction can overflow; the size must be rejected first.
        let mut style = Style::pw4();
        style.height = u32::MAX;
        assert!(
            body_size(&style).is_err(),
            "a height past i32::MAX must be rejected, not overflow"
        );
        style.height = MAX_PAGE_DIMENSION_PX + 1;
        assert!(body_size(&style).is_err());
        style.height = Style::pw4().height;
        style.width = 0;
        assert!(body_size(&style).is_err());

        // The normal PW4 style still yields the panel size.
        assert_eq!(
            body_size(&Style::pw4()).expect("PW4 size is valid").0 .0,
            1072
        );
    }

    #[test]
    fn cjk_css_mapping_supports_indent_and_gap_variations() {
        for (indent, gap, gap_css) in [(2, 0.6, "0.6em"), (0, 0.0, "0em"), (2, 0.3, "0.3em")] {
            let css = build_cjk_css(indent, gap);
            assert!(
                css.contains(&format!("text-indent: {indent}em !important;")),
                "{css}"
            );
            assert!(
                css.contains(&format!("margin-bottom: {gap_css} !important;")),
                "{css}"
            );
            // Every body starts a page (EPUB spine files and TXT chapters).
            // Table of contents anchors add breaks inside one spine file.
            assert!(
                css.contains("page-break-before: always !important;"),
                "{css}"
            );
            // No heading selector may force or avoid a chapter page: the
            // book's table of contents is the only source of chapter breaks.
            assert!(!css.contains("h1"), "{css}");
            assert!(!css.contains("h2"), "{css}");
            assert!(!css.contains("h3"), "{css}");
        }

        let mut style = Style::pw4();
        style.cjk_indent = 0;
        style.cjk_gap = 0.0;
        // Fine typesetting (default) emits non-!important defaults so publisher
        // CSS (captions, centered titles, Duokan layouts) can override them.
        let layout = layout_for(&style, LATIN_FACE, &[CJK_FACE.to_string()], &[]);
        let css = layout.user_css.as_deref().expect("the CJK sheet is set");
        assert!(css.contains("text-indent: 0em;"), "{css}");
        assert!(!css.contains("text-indent: 0em !important;"), "{css}");
        assert!(!css.contains("margin-top: 0em !important;"), "{css}");
        assert!(css.contains("page-break-before: always;"), "{css}");

        // Turning fine typesetting off switches to uniform !important overrides.
        style.fine_typesetting = false;
        let uniform = layout_for(&style, LATIN_FACE, &[CJK_FACE.to_string()], &[]);
        let uniform_css = uniform.user_css.as_deref().expect("the CJK sheet is set");
        assert!(
            uniform_css.contains("text-indent: 0em !important;"),
            "{uniform_css}"
        );
        assert!(
            uniform_css.contains("page-break-before: always !important;"),
            "{uniform_css}"
        );

        let full_fine = build_typeset_css_full(1.5, 0.8, Some(1.75), 0.0, true, &[]);
        let body_block = full_fine
            .split("p {")
            .next()
            .expect("body block before p block");
        assert!(
            !body_block.contains("text-indent"),
            "fine mode body rule must not set text-indent (inherited by headings/captions/quotes): {full_fine}"
        );
        assert!(body_block.contains("line-height: 1.75;"), "{full_fine}");
        assert!(!body_block.contains("!important"), "{full_fine}");
        assert!(full_fine.contains("text-indent: 1.5em;"), "{full_fine}");
        assert!(full_fine.contains("margin-bottom: 0.8em;"), "{full_fine}");
    }

    #[test]
    fn chapter_css_names_only_toc_anchors_and_their_crengine_ids() {
        let anchors = [
            ChapterAnchor {
                spine: 0,
                id: "c0".into(),
            },
            ChapterAnchor {
                spine: 2,
                id: "part/one".into(),
            },
        ];
        let css = build_cjk_css_with_anchors(2, 0.6, &anchors);
        // crengine prefixes every EPUB id with its DocFragment, space included.
        assert!(css.contains(r#"[id="_doc_fragment_0_ c0"]"#), "{css}");
        assert!(css.contains(r#"[id="_doc_fragment_2_ part/one"]"#), "{css}");
        // The inline anchor target needs a block box for the break to apply;
        // EPUB2 `name` anchors are prefixed the same way.
        assert!(css.contains(r#"a[id="_doc_fragment_0_ c0"]"#), "{css}");
        assert!(css.contains(r#"[name="_doc_fragment_0_ c0"]"#), "{css}");
        // No tag or position may turn an unnamed subheading into a chapter.
        for wildcard in [
            "body > h1",
            "body > h2",
            "body > h3",
            "section > h2:first-child",
            "div > h2:first-child",
        ] {
            assert!(!css.contains(wildcard), "{wildcard} in {css}");
        }

        // Attributes with both quote characters cannot be escaped by
        // crengine's CSS parser; they are skipped, not mismatched.
        let awkward = [ChapterAnchor {
            spine: 1,
            id: "a\"b'c".into(),
        }];
        let css = build_cjk_css_with_anchors(2, 0.6, &awkward);
        assert!(!css.contains("a\"b'c"), "{css}");
    }

    #[test]
    fn the_chinese_face_is_the_fallback_for_the_body_face() {
        let style = Style::pw4();
        let layout = layout_for(&style, LATIN_FACE, &[CJK_FACE.to_string()], &[]);
        // The body is set in Literata; the Chinese characters go to the
        // Chinese face.
        assert_eq!(layout.font_face, LATIN_FACE);
        assert_eq!(layout.fallback_font_faces, vec![CJK_FACE.to_string()]);
    }

    #[cfg(feature = "crengine")]
    #[test]
    fn faces_for_resolves_style_fonts_or_falls_back() {
        if let Ok(eng) = engine() {
            let mut style = Style::pw4();
            style.font_family = "NonExistentLatin".into();
            style.cjk_font_family = "NonExistentCJK".into();
            let (main, fallback) = faces_for(&eng, &style);
            // Must not panic, must fall back to Literata and Noto Sans SC (if available)
            assert_eq!(main, LATIN_FACE);
            assert_eq!(fallback, vec![CJK_FACE.to_string()]);
        }
    }

    #[test]
    fn a_flat_toc_covers_the_pages_up_to_the_next_entry() {
        let toc = vec![
            entry("第一章", 0, 0),
            entry("第二章", 0, 3),
            entry("第三章", 0, 6),
        ];
        assert_eq!(chapter_of_page(&toc, 0), Some(0));
        assert_eq!(chapter_of_page(&toc, 2), Some(0));
        assert_eq!(chapter_of_page(&toc, 3), Some(1));
        assert_eq!(chapter_of_page(&toc, 6), Some(2));
        assert_eq!(chapter_of_page(&toc, 99), Some(2));
    }

    #[test]
    fn a_nested_toc_picks_the_deepest_entry() {
        let toc = vec![
            entry("第一章", 0, 0),
            entry("1.1", 1, 1),
            entry("1.2", 1, 4),
            entry("第二章", 0, 8),
        ];
        assert_eq!(chapter_of_page(&toc, 0), Some(0));
        assert_eq!(chapter_of_page(&toc, 3), Some(1));
        assert_eq!(chapter_of_page(&toc, 4), Some(2));
        assert_eq!(chapter_of_page(&toc, 8), Some(3));
    }

    #[test]
    fn the_pages_before_the_first_entry_have_no_chapter() {
        let toc = vec![entry("第一章", 0, 3), entry("第二章", 0, 7)];
        assert_eq!(chapter_of_page(&toc, 0), None);
        assert_eq!(chapter_of_page(&toc, 2), None);
        assert_eq!(chapter_of_page(&toc, 3), Some(0));
    }

    #[test]
    fn layout_for_passes_fine_typesetting_and_weight_to_the_engine() {
        let mut style = Style::pw4();
        style.fine_typesetting = false;
        style.font_weight = FONT_WEIGHT_LIGHT;
        style.dpi = 167;
        let layout = layout_for(&style, "Literata", &[], &[]);
        assert!(!layout.fine_typesetting);
        assert!(!layout.embedded_styles);
        assert_eq!(layout.font_weight, FONT_WEIGHT_LIGHT);
        assert_eq!(layout.dpi, 167);

        style.fine_typesetting = true;
        style.font_weight = FONT_WEIGHT_BOLD;
        style.dpi = 300;
        let layout = layout_for(&style, "Literata", &[], &[]);
        assert!(layout.fine_typesetting);
        assert!(layout.embedded_styles);
        assert_eq!(layout.font_weight, FONT_WEIGHT_BOLD);
        assert_eq!(layout.dpi, 300);
    }

    #[test]
    fn font_size_steps_are_strictly_increasing_across_device_dpis() {
        const STEPS_PT: [f32; 9] = [7.5, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0];
        for dpi in [167u16, 212, 300] {
            let mut prev = 0u32;
            for pt in STEPS_PT {
                let mut style = Style::pw4();
                style.dpi = dpi;
                style.font_size = pt;
                let layout = layout_for(&style, "Literata", &[], &[]);
                assert!(
                    layout.font_size_px > prev,
                    "dpi={dpi} pt={pt} collapsed to {}px (prev {prev}px)",
                    layout.font_size_px
                );
                prev = layout.font_size_px;
            }
        }
    }
}
