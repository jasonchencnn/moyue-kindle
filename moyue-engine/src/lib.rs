//! A pure Rust engine for chapter-local ebook pagination.
#![forbid(unsafe_code)]

mod cache;
mod css;
mod document;
mod dom;
mod fonts;
mod format;
mod layout;
mod render;
mod scheduler;
mod script;

pub use document::MoyueDocument;
pub use fonts::FontRegistry;
pub use format::{PdfFactory, PdfPageBackend, PdfTocEntry, RustPdfFactory};
pub use inkread_engine::{
    Document, Engine, Error, LayoutSettings, Link, LinkTarget, Margins, PaperTheme, Rect,
    RenderOptions, Result, RgbaBuffer, TocEntry, Underline, UnderlineScope, Word,
};
pub use inkread_platform::GrayBuffer;
pub use render::{FixedFitMode, FixedSpreadHalf};
pub use script::ScriptConversion;

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Engine that shares its font configuration across open documents.
pub struct MoyueEngine {
    fonts: Arc<FontRegistry>,
    cache_dir: Option<PathBuf>,
    reader_css_defaults: bool,
    script: ScriptConversion,
    pdf: Arc<dyn PdfFactory>,
}

impl Default for MoyueEngine {
    fn default() -> Self {
        Self::new(Arc::new(FontRegistry::default()))
    }
}

impl MoyueEngine {
    /// Construct an engine with application or device fonts.
    pub fn new(fonts: Arc<FontRegistry>) -> Self {
        Self {
            fonts,
            cache_dir: None,
            reader_css_defaults: false,
            script: ScriptConversion::None,
            pdf: Arc::new(RustPdfFactory),
        }
    }

    /// Enable best-effort disk caching beneath an application-owned directory.
    pub fn with_cache_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(directory.into());
        self
    }

    /// Treat normal reader stylesheet declarations as defaults in fine typesetting.
    ///
    /// Embedded publisher styles can override these defaults. Important reader
    /// declarations still take precedence.
    pub fn with_reader_css_defaults(mut self) -> Self {
        self.reader_css_defaults = true;
        self
    }

    /// Replace the text-only PDF fallback with a custom page provider.
    pub fn with_pdf_backend(mut self, factory: Arc<dyn PdfFactory>) -> Self {
        self.pdf = factory;
        self
    }

    /// Enable Simplified/Traditional Chinese character conversion during text layout.
    pub fn with_script_conversion(mut self, script: ScriptConversion) -> Self {
        self.script = script;
        self
    }

    /// Open and synchronously paginate only the chapter containing the resume pointer.
    ///
    /// Use `None` to open at the beginning. The returned document exposes its
    /// current page and idle scheduling in addition to the shared engine trait.
    pub fn open_at(
        &self,
        path: &Path,
        size: (u32, u32),
        layout: &LayoutSettings,
        resume: Option<&str>,
    ) -> Result<MoyueDocument> {
        MoyueDocument::open(self, path, size, layout, resume, None, None)
    }

    /// Lay out the chapter estimated to contain `fraction` and report initial progress.
    ///
    /// Page arguments and navigation results use stable chapter-local locations.
    /// The page count remains book-wide.
    pub fn open_chapter_local(
        &self,
        path: &Path,
        size: (u32, u32),
        layout: &LayoutSettings,
        fraction: f32,
        progress: Option<&mut dyn FnMut(u32)>,
    ) -> Result<MoyueDocument> {
        MoyueDocument::open(self, path, size, layout, None, Some(fraction), progress)
    }
}

impl Engine for MoyueEngine {
    fn open_with_progress(
        &self,
        path: &Path,
        size: (u32, u32),
        layout: &LayoutSettings,
        progress: Option<&mut dyn FnMut(u32)>,
    ) -> Result<Box<dyn Document>> {
        Ok(Box::new(MoyueDocument::open(
            self, path, size, layout, None, None, progress,
        )?))
    }
}
