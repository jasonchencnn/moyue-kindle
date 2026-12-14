use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use inkread_engine::{
    validate_page_size, Document, Error, LayoutSettings, Link, LinkTarget, RenderOptions, Result,
    TocEntry, Word,
};
use inkread_platform::{GrayBuffer, Rect};

use crate::cache::Cache;
use crate::fonts::{BookFonts, FontRegistry};
use crate::format::Book;
use crate::layout::{chapter_pointer, ChapterLayout, Config, Content, Position};
use crate::render::{self, FixedFitMode, FixedSpreadHalf, GlyphCache, ImageStore};
use crate::scheduler::{deadline, IdleJob, IdleWorker, Pagination, Source};
use crate::MoyueEngine;

// An EPUB can have up to 100,000 spine items. Reserve the lower 15 bits
// for the page within an item so locations fit on 32-bit readers.
const PAGES_PER_CHAPTER: u32 = 1 << 15;

/// Open book with chapter-local reflow and a caller-driven idle scheduler.
pub struct MoyueDocument {
    path: PathBuf,
    cache_dir: Option<PathBuf>,
    fonts: Arc<FontRegistry>,
    source: Arc<Source>,
    pagination: Arc<Pagination>,
    idle: Option<IdleJob>,
    worker: Option<IdleWorker>,
    glyphs: GlyphCache,
    current: (usize, u32),
    reading_anchor: Position,
    page_start_anchor: Option<Position>,
    partial: bool,
    opened_from_cache: bool,
    reformatted: bool,
    chapter_locations: bool,
}

impl MoyueDocument {
    pub(crate) fn open(
        engine: &MoyueEngine,
        path: &Path,
        size: (u32, u32),
        settings: &LayoutSettings,
        resume: Option<&str>,
        resume_fraction: Option<f32>,
        progress: Option<&mut dyn FnMut(u32)>,
    ) -> Result<Self> {
        settings.validate()?;
        validate_page_size(size)?;
        let mut noop = |_| {};
        let report = progress.unwrap_or(&mut noop);
        report(0);
        let book = Book::open(path, engine.pdf.as_ref())?;
        if book.spine.is_empty() {
            return Err(Error::Open("书籍没有页面".into()));
        }
        let locator = resume.map(parse_pointer).transpose()?;
        let mut chapter = locator.as_ref().map_or(0, |location| location.chapter);
        if chapter >= book.spine.len() {
            return Err(Error::XPointer(resume.unwrap_or_default().into()));
        }
        let config = Config {
            settings: settings.clone(),
            size,
            reader_css_defaults: engine.reader_css_defaults,
            script: engine.script,
        };
        let cache = Cache::new(engine.cache_dir.as_deref(), path, &config, &engine.fonts);
        let reflow = !book.fixed();
        let partial = reflow && book.spine.len() > 1;
        let source = Arc::new(Source {
            book,
            fonts: BookFonts::new(Arc::clone(&engine.fonts)),
            images: ImageStore::default(),
            generation: AtomicU64::new(0),
        });
        let pagination = Arc::new(Pagination::new(&source, config, cache, chapter));
        let mut estimated_local = 0;
        if let Some(fraction) = resume_fraction {
            let total = pagination.total();
            let index = (fraction.clamp(0.0, 1.0) * total as f32).round() as u32;
            (chapter, estimated_local) = pagination
                .locate(index.min(total - 1))
                .ok_or_else(|| Error::PageOutOfRange(index.to_string()))?;
        }
        report(30);
        let (layout, cached) = pagination.obtain(&source, chapter)?;
        pagination.keep_current(chapter, Arc::clone(&layout));
        let estimated_local = estimated_local.min(layout.pages.len() as u32 - 1);
        let reading_anchor = locator
            .map(|locator| resolve_position(&layout, locator.path))
            .transpose()?
            .unwrap_or_else(|| {
                layout.pages[estimated_local as usize]
                    .anchor()
                    .unwrap_or_default()
            });
        let page = if resume_fraction.is_some() {
            estimated_local
        } else {
            layout.page_at(reading_anchor)
        };
        let page_start_anchor = layout.pages[page as usize].anchor();
        report(100);
        Ok(Self {
            path: path.into(),
            cache_dir: engine.cache_dir.clone(),
            fonts: Arc::clone(&engine.fonts),
            source,
            pagination,
            idle: None,
            worker: None,
            glyphs: GlyphCache::default(),
            current: (chapter, page),
            reading_anchor,
            page_start_anchor,
            partial,
            opened_from_cache: cached,
            reformatted: !cached,
            chapter_locations: resume_fraction.is_some(),
        })
    }

    /// Return the stable location of the currently rendered page.
    pub fn current_location(&self) -> Result<u32> {
        self.location(self.current.0, self.current.1)
    }

    fn location(&self, chapter: usize, local: u32) -> Result<u32> {
        if !self.chapter_locations {
            return Ok(self.pagination.prefix(chapter).saturating_add(local));
        }
        u32::try_from(chapter)
            .ok()
            .and_then(|chapter| chapter.checked_mul(PAGES_PER_CHAPTER))
            .filter(|_| local < PAGES_PER_CHAPTER)
            .map(|base| base + local)
            .ok_or_else(|| Error::PageOutOfRange(format!("{chapter}:{local}")))
    }

    /// Resolve an ordinal in the current page estimates to a stable location.
    pub fn location_at_index(&self, index: u32) -> Result<u32> {
        let (chapter, local) = self
            .pagination
            .locate(index)
            .ok_or_else(|| Error::PageOutOfRange(index.to_string()))?;
        let (layout, _) = self.pagination.obtain(&self.source, chapter)?;
        self.location(chapter, local.min(layout.pages.len() as u32 - 1))
    }

    /// Return the current ordinal of a stable chapter-local location.
    pub fn index_of_location(&self, location: u32) -> u32 {
        let (chapter, local) = Self::split_location(location);
        self.pagination
            .prefix(chapter.min(self.source.book.spine.len()))
            .saturating_add(local)
    }

    /// Return the exclusive end of the chapter-local location space.
    pub fn end_location(&self) -> u32 {
        (self.source.book.spine.len() as u32).saturating_mul(PAGES_PER_CHAPTER)
    }

    fn split_location(location: u32) -> (usize, u32) {
        (
            (location / PAGES_PER_CHAPTER) as usize,
            location % PAGES_PER_CHAPTER,
        )
    }

    /// Find the adjacent page in chapter-local location mode.
    pub fn neighbor_location(&self, location: u32, forward: bool) -> Result<Option<u32>> {
        let (chapter, local, layout) = self.page(location)?;
        if forward {
            if local + 1 < layout.pages.len() {
                return self.location(chapter, local as u32 + 1).map(Some);
            }
            if chapter + 1 < self.source.book.spine.len() {
                return self.location(chapter + 1, 0).map(Some);
            }
        } else if local > 0 {
            return self.location(chapter, local as u32 - 1).map(Some);
        } else if let Some(previous) = chapter.checked_sub(1) {
            let (layout, _) = self.pagination.obtain(&self.source, previous)?;
            return self
                .location(previous, layout.pages.len() as u32 - 1)
                .map(Some);
        }
        Ok(None)
    }

    /// Return the current reading page using the latest chapter counts.
    pub fn current_page(&self) -> u32 {
        self.pagination
            .prefix(self.current.0)
            .saturating_add(self.current.1)
    }

    /// Return the archive path/key of the spine item containing `page`.
    pub fn spine_key(&self, page: u32) -> Option<&str> {
        let chapter = if self.chapter_locations {
            Self::split_location(page).0
        } else {
            self.pagination.locate(page)?.0
        };
        self.source
            .book
            .spine
            .get(chapter)
            .map(|item| item.key.as_str())
    }

    /// Number of physical pages in a fixed-layout document (CBZ/PDF).
    pub fn fixed_page_count(&self) -> u32 {
        self.source.book.spine.len() as u32
    }

    /// Natural `(width, height)` of physical page `page` for fixed-layout (CBZ/PDF) documents.
    pub fn fixed_page_dims(&self, page: u32) -> Option<(f32, f32)> {
        let item = self.source.book.spine.get(page as usize)?;
        if self.source.book.is_cbz() {
            let (w, h) = self
                .source
                .images
                .dimensions(&self.source.book, &item.key)?;
            Some((w as f32, h as f32))
        } else if let Some(pdf) = self.source.book.pdf() {
            pdf.page_dimensions(page)
        } else {
            None
        }
    }

    /// Render a fixed-layout physical page (CBZ or PDF) into `buffer` with
    /// optional horizontal spread slicing, white-margin auto-crop, and fit-mode
    /// scaling. Returns the rendered artwork bounds in `buffer` coordinates.
    pub fn render_fixed_page(
        &mut self,
        page: u32,
        half: FixedSpreadHalf,
        fit: FixedFitMode,
        auto_crop: bool,
        buffer: &mut GrayBuffer,
    ) -> Result<Rect> {
        let item = self
            .source
            .book
            .spine
            .get(page as usize)
            .ok_or_else(|| Error::PageOutOfRange(page.to_string()))?;
        if self.source.book.is_cbz() {
            let key = item.key.clone();
            let image = self.source.images.decode(&self.source.book, &key)?;
            let (w, h, gray) = render::rgba_to_gray(&image);
            return Ok(render::paint_fixed_gray(
                w, h, &gray, half, fit, auto_crop, buffer,
            ));
        }
        if let Some(pdf) = self.source.book.pdf() {
            // Compute a source raster size proportional to the PDF page's natural
            // aspect ratio (at least as large as the target viewport for crisp text).
            let (bw, bh) = (buffer.width().max(1), buffer.height().max(1));
            let (src_w, src_h) = match pdf.page_dimensions(page) {
                Some((pw, ph)) if pw > 0.0 && ph > 0.0 => {
                    let base = bw.max(bh) as f32;
                    let scale = if pw >= ph { base / pw } else { base / ph };
                    let w = (pw * scale).round().clamp(64.0, 2400.0) as u32;
                    let h = (ph * scale).round().clamp(64.0, 2400.0) as u32;
                    (w, h)
                }
                _ => (bw, bh),
            };
            let mut src = GrayBuffer::new(src_w, src_h);
            src.fill(255);
            let used_backend = pdf.render_page(page, &mut src)?;
            if !used_backend {
                // Pure-Rust fallback: lay out and paint the PDF's extracted text at
                // the page's natural aspect ratio, then apply half/crop/fit.
                let mut cfg = self.pagination.config.clone();
                cfg.size = (src_w, src_h);
                let margin_x = (src_w / 14).max(16);
                let margin_y = (src_h / 14).max(16);
                cfg.settings.margins = inkread_engine::Margins {
                    left: margin_x,
                    right: margin_x,
                    top: margin_y,
                    bottom: margin_y,
                };
                let generation = crate::layout::Generation {
                    value: self.source.generation.load(Ordering::Acquire),
                    current: &self.source.generation,
                };
                let layout = crate::layout::chapter(
                    &self.source.resources(),
                    &cfg,
                    page as usize,
                    generation,
                )?;
                let layout = std::sync::Arc::new(layout);
                render::paint(
                    &self.source.resources(),
                    &cfg,
                    &layout,
                    &layout.pages[0],
                    &mut src,
                    &RenderOptions::default(),
                    &mut self.glyphs,
                )?;
            }
            return Ok(render::paint_fixed_gray(
                src.width(),
                src.height(),
                src.pixels(),
                half,
                fit,
                auto_crop,
                buffer,
            ));
        }
        Err(Error::Render("当前文档不是固定版式".into()))
    }

    /// Return whether every chapter's page count is known for this layout.
    pub fn pagination_complete(&self) -> bool {
        self.pagination.exact_count() == self.source.book.spine.len()
    }

    #[cfg(test)]
    pub(crate) fn pagination(&self) -> &Pagination {
        &self.pagination
    }

    /// Spend at most the given time waiting for chapter pagination, in milliseconds.
    ///
    /// Work that exceeds a slice continues on a worker and is collected on the
    /// next slice. Returns true when all estimated chapter counts are calibrated.
    pub fn step_idle_layout(&mut self, budget_ms: u64) -> Result<bool> {
        if budget_ms == 0 {
            return Ok(self.pagination_complete());
        }
        let end = deadline(budget_ms);
        while Instant::now() < end {
            if self.idle.is_none() {
                let Some(next) = self.pagination.next(self.current.0) else {
                    return Ok(true);
                };
                if self.worker.is_none() {
                    self.worker = Some(IdleWorker::new(Arc::clone(&self.source))?);
                }
                if let Some(worker) = &self.worker {
                    self.idle = worker.start(&self.source, Arc::clone(&self.pagination), next)?;
                }
                if self.idle.is_none() {
                    break;
                }
            }
            if let Some(job) = self.idle.take() {
                if !job.finish(&self.source, &self.pagination, Some(end))? {
                    self.idle = Some(job);
                    break;
                }
            }
        }
        Ok(self.pagination_complete())
    }

    fn page(&self, absolute: u32) -> Result<(usize, usize, Arc<ChapterLayout>)> {
        if self.chapter_locations {
            let (chapter, local) = Self::split_location(absolute);
            if chapter >= self.source.book.spine.len() {
                return Err(Error::PageOutOfRange(absolute.to_string()));
            }
            let (layout, _) = self.pagination.obtain(&self.source, chapter)?;
            if (local as usize) >= layout.pages.len() {
                return Err(Error::PageOutOfRange(absolute.to_string()));
            }
            return Ok((chapter, local as usize, layout));
        }
        let mut selected = absolute;
        let mut location = self
            .pagination
            .locate(selected)
            .ok_or_else(|| Error::PageOutOfRange(absolute.to_string()))?;
        loop {
            let (chapter, _) = location;
            let (layout, _) = self.pagination.obtain(&self.source, chapter)?;
            selected = selected.min(self.pagination.total().saturating_sub(1));
            location = self
                .pagination
                .locate(selected)
                .ok_or_else(|| Error::PageOutOfRange(absolute.to_string()))?;
            let (resolved, local) = location;
            if resolved == chapter && (local as usize) < layout.pages.len() {
                return Ok((chapter, local as usize, layout));
            }
        }
    }

    fn change_layout(
        &mut self,
        settings: &LayoutSettings,
        size: (u32, u32),
        progress: Option<&mut dyn FnMut(u32)>,
    ) -> Result<()> {
        settings.validate()?;
        validate_page_size(size)?;
        let mut noop = |_| {};
        let report = progress.unwrap_or(&mut noop);
        report(0);
        if settings == &self.pagination.config.settings && size == self.pagination.config.size {
            self.reformatted = false;
        } else {
            self.source.generation.fetch_add(1, Ordering::AcqRel);
            self.idle = None;
            let config = Config {
                settings: settings.clone(),
                size,
                reader_css_defaults: self.pagination.config.reader_css_defaults,
                script: self.pagination.config.script,
            };
            let cache = Cache::new(self.cache_dir.as_deref(), &self.path, &config, &self.fonts);
            let (chapter, _) = self.current;
            let next = Pagination::new(&self.source, config, cache, chapter);
            let (layout, cached) = next.obtain(&self.source, chapter)?;
            let mut formatted = !cached;
            if !self.partial && !self.source.book.fixed() {
                let total = self.source.book.spine.len() as u64;
                while let Some(chapter) = next.next(chapter) {
                    formatted |= !next.paginate(&self.source, chapter)?;
                    report((next.exact_count() as u64 * 99 / total) as u32);
                }
            }
            self.current.1 = layout.page_at(self.reading_anchor);
            self.page_start_anchor = layout.pages[self.current.1 as usize].anchor();
            self.pagination = Arc::new(next);
            self.reformatted = formatted;
        }
        report(100);
        Ok(())
    }

    fn link_target(&self, chapter: usize, href: &str) -> LinkTarget {
        let trimmed = href.trim();
        if trimmed.starts_with("//")
            || crate::format::uri_scheme(trimmed).is_some_and(|scheme| scheme != "kindle")
        {
            return LinkTarget::External { url: href.into() };
        }
        let target = self
            .source
            .book
            .target(chapter, href)
            .and_then(|(chapter, fragment)| {
                let xpointer = pointer_for(chapter, fragment.as_deref());
                let page = match fragment.as_deref() {
                    None => self.location(chapter, 0).ok(),
                    Some(id) => self
                        .pagination
                        .anchor_page(chapter, id)
                        .and_then(|local| self.location(chapter, local).ok()),
                };
                if page.is_none() && self.pagination.chapter_is_exact(chapter) {
                    return None;
                }
                Some((xpointer, page))
            });
        match target {
            Some((xpointer, page)) => LinkTarget::Internal { xpointer, page },
            None => LinkTarget::Internal {
                xpointer: String::new(),
                page: None,
            },
        }
    }
}

impl Drop for MoyueDocument {
    fn drop(&mut self) {
        self.source.generation.fetch_add(1, Ordering::Release);
    }
}

impl Document for MoyueDocument {
    fn page_count(&self) -> u32 {
        self.pagination.total()
    }

    fn opened_from_cache(&self) -> bool {
        self.opened_from_cache
    }

    fn reformatted(&self) -> bool {
        self.reformatted
    }

    fn render_page_with_options(
        &mut self,
        page: u32,
        buffer: &mut GrayBuffer,
        options: &RenderOptions,
    ) -> Result<()> {
        if self.pagination.config.size != (buffer.width(), buffer.height()) {
            return Err(Error::Render("缓冲区尺寸与排版尺寸不匹配".into()));
        }
        let (chapter, local, layout) = self.page(page)?;
        let page = &layout.pages[local];
        render::paint(
            &self.source.resources(),
            &self.pagination.config,
            &layout,
            page,
            buffer,
            options,
            &mut self.glyphs,
        )?;
        let rendered = (chapter, local as u32);
        self.page_start_anchor = page.anchor();
        if rendered != self.current {
            self.reading_anchor = self.page_start_anchor.unwrap_or_default();
        }
        self.current = rendered;
        self.pagination.keep_current(chapter, layout);
        Ok(())
    }

    fn can_partial_rerender(&self) -> bool {
        !self.source.book.fixed() && self.source.book.spine.len() > 1
    }

    fn enable_partial_rerender(&mut self, enable: bool) -> Result<()> {
        if enable && !self.can_partial_rerender() {
            return Err(Error::Engine("当前文档不支持局部重排".into()));
        }
        if !enable {
            self.catchup_render()?;
        }
        self.partial = enable;
        Ok(())
    }

    fn is_partial_rerender_enabled(&self) -> bool {
        self.partial
    }

    fn is_rerender_delayed(&self) -> bool {
        !self.pagination_complete()
    }

    fn catchup_render_with_progress(
        &mut self,
        progress: Option<&mut dyn FnMut(u32)>,
    ) -> Result<()> {
        let mut noop = |_| {};
        let report = progress.unwrap_or(&mut noop);
        report(0);
        if let Some(job) = self.idle.take() {
            job.finish(&self.source, &self.pagination, None)?;
        }
        let total = self.source.book.spine.len() as u64;
        while let Some(chapter) = self.pagination.next(self.current.0) {
            self.pagination.paginate(&self.source, chapter)?;
            report((self.pagination.exact_count() as u64 * 99 / total) as u32);
        }
        report(100);
        Ok(())
    }

    fn set_layout_with_progress(
        &mut self,
        layout: &LayoutSettings,
        progress: Option<&mut dyn FnMut(u32)>,
    ) -> Result<()> {
        self.change_layout(layout, self.pagination.config.size, progress)
    }

    fn set_layout_with_size_and_progress(
        &mut self,
        layout: &LayoutSettings,
        size: (u32, u32),
        progress: Option<&mut dyn FnMut(u32)>,
    ) -> Result<()> {
        self.change_layout(layout, size, progress)
    }

    fn page_xpointer(&self, page: u32) -> Result<String> {
        let (chapter, local, layout) = self.page(page)?;
        let start = if (chapter, local as u32) == self.current {
            self.page_start_anchor
        } else {
            layout.pages[local].anchor()
        };
        Ok(start.map_or_else(
            || chapter_pointer(chapter),
            |position| layout.pointer(chapter, position),
        ))
    }

    fn page_of_xpointer(&self, xpointer: &str) -> Result<u32> {
        let location = parse_pointer(xpointer)?;
        if location.chapter >= self.source.book.spine.len() {
            return Err(Error::XPointer(xpointer.into()));
        }
        if location.path.is_empty() {
            return self.location(location.chapter, 0);
        }
        if let Some(page) = location
            .path
            .strip_prefix('#')
            .and_then(|id| self.pagination.anchor_page(location.chapter, id))
        {
            return self.location(location.chapter, page);
        }
        let (layout, _) = self.pagination.obtain(&self.source, location.chapter)?;
        let position = resolve_position(&layout, location.path)?;
        self.location(location.chapter, layout.page_at(position))
    }

    fn title(&self) -> String {
        self.source.book.title.clone()
    }

    fn author(&self) -> String {
        self.source.book.author.clone()
    }

    fn toc(&self) -> Result<Vec<TocEntry>> {
        self.source
            .book
            .toc
            .iter()
            .map(|entry| {
                let relative = entry
                    .fragment
                    .as_deref()
                    .and_then(|fragment| self.pagination.anchor_page(entry.chapter, fragment))
                    .unwrap_or(0);
                Ok(TocEntry {
                    title: entry.title.clone(),
                    level: entry.level,
                    xpointer: pointer_for(entry.chapter, entry.fragment.as_deref()),
                    page: self.location(entry.chapter, relative)?,
                })
            })
            .collect()
    }

    fn page_words(&self, page: u32) -> Result<Vec<Word>> {
        let (chapter, relative, layout) = self.page(page)?;
        let mut words: Vec<Word> = Vec::new();
        let mut previous_word_end = None;
        for run in &layout.pages[relative].runs {
            if let Content::Text {
                value, vertical, ..
            } = &run.content
            {
                if run.length != 0 && value.chars().any(char::is_alphanumeric) {
                    let end = Position {
                        offset: run.position.offset.saturating_add(run.length),
                        ..run.position
                    };
                    let continuing_word = *vertical && !value.chars().any(crate::layout::cjk);
                    let area = run.area.rect();
                    if continuing_word && previous_word_end == Some(run.position) {
                        if let Some(word) = words.last_mut() {
                            word.text.push_str(value);
                            word.end_xpointer = layout.pointer(chapter, end);
                            if let Some(last) =
                                word.rects.last_mut().filter(|last| last.x == area.x)
                            {
                                *last = last.union(&area);
                            } else {
                                word.rects.push(area);
                            }
                            previous_word_end = Some(end);
                            continue;
                        }
                    }
                    words.push(Word {
                        text: value.clone(),
                        rects: vec![area],
                        start_xpointer: layout.pointer(chapter, run.position),
                        end_xpointer: layout.pointer(chapter, end),
                    });
                    previous_word_end = continuing_word.then_some(end);
                }
            }
        }
        Ok(words)
    }

    fn page_links(&self, page: u32) -> Result<Vec<Link>> {
        let (chapter, relative, layout) = self.page(page)?;
        let mut regions: Vec<(u32, Vec<Rect>)> = Vec::new();
        for run in &layout.pages[relative].runs {
            let Some(href) = run.href else { continue };
            let area = run.area.rect();
            let index = regions
                .iter()
                .position(|(seen, _)| *seen == href)
                .unwrap_or_else(|| {
                    regions.push((href, Vec::new()));
                    regions.len() - 1
                });
            let rects = &mut regions[index].1;
            if let Some(last) = rects.last_mut().filter(|last| {
                area.y < last.bottom()
                    && area.bottom() > last.y
                    && area.x <= last.right().saturating_add(12)
            }) {
                *last = last.union(&area);
            } else {
                rects.push(area);
            }
        }
        Ok(regions
            .into_iter()
            .filter_map(|(id, rects)| {
                let href = layout.links.get(id as usize)?;
                Some(Link {
                    href: href.clone(),
                    target: self.link_target(chapter, href),
                    rects,
                })
            })
            .collect())
    }
}

struct Locator<'a> {
    chapter: usize,
    path: &'a str,
}

fn parse_pointer(pointer: &str) -> Result<Locator<'_>> {
    let error = || Error::XPointer(pointer.into());
    let (index, path) = pointer
        .strip_prefix("/body/DocFragment[")
        .and_then(|value| value.split_once(']'))
        .ok_or_else(error)?;
    let chapter = index
        .parse::<usize>()
        .ok()
        .and_then(|index| index.checked_sub(1))
        .ok_or_else(error)?;
    Ok(Locator { chapter, path })
}

fn pointer_for(chapter: usize, fragment: Option<&str>) -> String {
    let mut pointer = chapter_pointer(chapter);
    if let Some(fragment) = fragment.filter(|fragment| !fragment.is_empty()) {
        pointer.push('#');
        pointer.push_str(fragment);
    }
    pointer
}

fn resolve_position(layout: &ChapterLayout, path: &str) -> Result<Position> {
    let error = || Error::XPointer(path.into());
    if path.is_empty() {
        return Ok(Position::default());
    }
    if let Some(fragment) = path.strip_prefix('#') {
        return layout.anchors.get(fragment).copied().ok_or_else(error);
    }
    let (node, offset) = path
        .rsplit_once('.')
        .and_then(|(path, offset)| Some((path, offset.parse::<u32>().ok()?)))
        .unwrap_or((path, 0));
    let id = layout
        .paths
        .iter()
        .position(|path| path == node)
        .or_else(|| {
            let normalized = node.replace("[1]", "");
            layout
                .paths
                .iter()
                .position(|path| path.replace("[1]", "") == normalized)
        })
        .ok_or_else(error)?;
    let length = layout.node_lengths.get(id).copied().unwrap_or_default();
    if offset > length {
        return Err(error());
    }
    if length == 0 {
        if let Some(position) = layout.node_starts.get(id).copied().flatten() {
            return Ok(position);
        }
    }
    Ok(Position {
        node: id as u32,
        offset,
    })
}
