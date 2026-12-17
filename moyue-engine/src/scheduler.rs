use std::collections::{BTreeSet, HashMap};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use inkread_engine::{Error, Result};

use crate::cache::Cache;
use crate::fonts::BookFonts;
use crate::format::Book;
use crate::layout::{self, ChapterLayout, Config, Generation, Resources};
use crate::render::ImageStore;

const NEIGHBOR_RADIUS: usize = 1;

pub(crate) struct Source {
    pub(crate) book: Book,
    pub(crate) fonts: BookFonts,
    pub(crate) images: ImageStore,
    pub(crate) generation: AtomicU64,
}

impl Source {
    pub(crate) fn resources(&self) -> Resources<'_> {
        Resources {
            book: &self.book,
            fonts: &self.fonts,
            images: &self.images,
        }
    }
}

struct ChapterSlot {
    count: u32,
    anchors: HashMap<String, u32>,
    layout: Option<Arc<ChapterLayout>>,
}

pub(crate) struct Pagination {
    pub(crate) config: Config,
    slots: Vec<RwLock<ChapterSlot>>,
    unformatted: RwLock<BTreeSet<usize>>,
    current: Mutex<usize>,
    cache: Option<Cache>,
}

impl Pagination {
    pub(crate) fn new(
        source: &Source,
        config: Config,
        cache: Option<Cache>,
        current: usize,
    ) -> Self {
        let area = config.area();
        let per_line = (area.w / config.settings.font_size_px as f32)
            .floor()
            .max(1.0);
        let lines = (area.h / config.line_height()).floor().max(1.0);
        let bytes_per_page = ((per_line * lines * 3.0) as u64).max(1);
        let fixed = source.book.fixed();
        let slots = source
            .book
            .spine
            .iter()
            .map(|item| {
                let count = if fixed || item.fullscreen {
                    1
                } else {
                    item.bytes
                        .div_ceil(bytes_per_page)
                        .clamp(1, u64::from(u32::MAX)) as u32
                };
                RwLock::new(ChapterSlot {
                    count,
                    anchors: HashMap::new(),
                    layout: None,
                })
            })
            .collect();
        let unformatted = if fixed {
            BTreeSet::new()
        } else {
            (0..source.book.spine.len()).collect()
        };
        Self {
            config,
            slots,
            unformatted: RwLock::new(unformatted),
            current: Mutex::new(current),
            cache,
        }
    }

    fn count(&self, chapter: usize) -> u32 {
        self.slots[chapter].read().expect("chapter state").count
    }

    pub(crate) fn total(&self) -> u32 {
        self.prefix(self.slots.len())
    }

    pub(crate) fn prefix(&self, chapter: usize) -> u32 {
        (0..chapter).fold(0u32, |total, index| total.saturating_add(self.count(index)))
    }

    pub(crate) fn locate(&self, mut page: u32) -> Option<(usize, u32)> {
        for chapter in 0..self.slots.len() {
            let count = self.count(chapter);
            if page < count {
                return Some((chapter, page));
            }
            page -= count;
        }
        None
    }

    pub(crate) fn exact_count(&self) -> usize {
        self.slots.len() - self.unformatted.read().expect("pagination state").len()
    }

    /// Move the resident window after a page has been rendered successfully.
    pub(crate) fn keep_current(&self, index: usize, layout: Arc<ChapterLayout>) {
        let mut current = self.current.lock().expect("chapter retention");
        let start = current.saturating_sub(NEIGHBOR_RADIUS);
        let end = (*current + NEIGHBOR_RADIUS).min(self.slots.len() - 1);
        for (chapter, slot) in self.slots.iter().enumerate().take(end + 1).skip(start) {
            if chapter.abs_diff(index) > NEIGHBOR_RADIUS {
                slot.write().expect("chapter state").layout = None;
            }
        }
        *current = index;
        self.slots[index].write().expect("chapter state").layout = Some(layout);
    }

    pub(crate) fn anchor_page(&self, chapter: usize, fragment: &str) -> Option<u32> {
        self.slots[chapter]
            .read()
            .ok()?
            .anchors
            .get(fragment)
            .copied()
    }

    pub(crate) fn chapter_is_exact(&self, chapter: usize) -> bool {
        !self
            .unformatted
            .read()
            .expect("pagination state")
            .contains(&chapter)
    }

    pub(crate) fn next(&self, center: usize) -> Option<usize> {
        let pending = self.unformatted.read().expect("pagination state");
        let after = pending.range((Excluded(center), Unbounded)).next();
        let before = pending.range(..center).next_back();
        match (after, before) {
            (Some(right), Some(left)) if right - center > center - left => Some(*left),
            (Some(right), _) => Some(*right),
            (None, left) => left.copied(),
        }
    }

    pub(crate) fn obtain(
        &self,
        source: &Source,
        chapter: usize,
    ) -> Result<(Arc<ChapterLayout>, bool)> {
        let slot = &self.slots[chapter];
        let cached = slot.read().expect("chapter state").layout.clone();
        if let Some(layout) = cached {
            return Ok((layout, true));
        }
        let generation = source.generation.load(Ordering::Acquire);
        let (layout, cached) = self.compute(source, chapter, generation)?;
        Ok((self.accept(chapter, layout), cached))
    }

    /// Calibrate a chapter's metadata without retaining distant layouts.
    pub(crate) fn paginate(&self, source: &Source, chapter: usize) -> Result<bool> {
        let generation = source.generation.load(Ordering::Acquire);
        let (layout, cached) = self.compute(source, chapter, generation)?;
        self.accept(chapter, layout);
        Ok(cached)
    }

    fn compute(
        &self,
        source: &Source,
        chapter: usize,
        generation: u64,
    ) -> Result<(ChapterLayout, bool)> {
        let generation = Generation {
            value: generation,
            current: &source.generation,
        };
        generation.check()?;
        if !source.book.fixed() {
            if let Some(layout) = self.cache.as_ref().and_then(|cache| cache.load(chapter)) {
                generation.check()?;
                return Ok((layout, true));
            }
        }
        let item = layout::chapter(&source.resources(), &self.config, chapter, generation)?;
        generation.check()?;
        if !source.book.fixed() {
            if let Some(cache) = &self.cache {
                cache.save(chapter, &item);
            }
        }
        Ok((item, false))
    }

    fn accept(&self, chapter: usize, layout: ChapterLayout) -> Arc<ChapterLayout> {
        let published = Arc::new(layout);
        let anchors = published.resolve_anchor_pages();
        {
            let current = self.current.lock().expect("chapter retention");
            let mut slot = self.slots[chapter].write().expect("chapter state");
            slot.count = published.pages.len() as u32;
            slot.anchors = anchors;
            if chapter.abs_diff(*current) <= NEIGHBOR_RADIUS {
                slot.layout = Some(Arc::clone(&published));
            }
        }
        self.unformatted
            .write()
            .expect("pagination state")
            .remove(&chapter);
        published
    }
}

pub(crate) struct IdleJob {
    chapter: usize,
    generation: u64,
    receiver: mpsc::Receiver<Result<(ChapterLayout, bool)>>,
}

struct IdleRequest {
    chapter: usize,
    generation: u64,
    pagination: Arc<Pagination>,
    result: mpsc::SyncSender<Result<(ChapterLayout, bool)>>,
}

pub(crate) struct IdleWorker(mpsc::SyncSender<IdleRequest>);

impl IdleWorker {
    pub(crate) fn new(source: Arc<Source>) -> Result<Self> {
        Self::spawn(source, |_| {})
    }

    fn spawn(source: Arc<Source>, before_publish: impl Fn(bool) + Send + 'static) -> Result<Self> {
        let (sender, receiver) = mpsc::sync_channel::<IdleRequest>(1);
        std::thread::Builder::new()
            .name("moyue-layout".into())
            .spawn(move || {
                while let Ok(request) = receiver.recv() {
                    let result =
                        request
                            .pagination
                            .compute(&source, request.chapter, request.generation);
                    before_publish(result.is_ok());
                    let _ = request.result.send(result);
                }
            })
            .map_err(|error| Error::Engine(error.to_string()))?;
        Ok(Self(sender))
    }

    pub(crate) fn start(
        &self,
        source: &Source,
        pagination: Arc<Pagination>,
        chapter: usize,
    ) -> Result<Option<IdleJob>> {
        let generation = source.generation.load(Ordering::Acquire);
        let (sender, receiver) = mpsc::sync_channel(1);
        let request = IdleRequest {
            chapter,
            generation,
            pagination,
            result: sender,
        };
        match self.0.try_send(request) {
            Ok(()) => Ok(Some(IdleJob {
                chapter,
                generation,
                receiver,
            })),
            Err(mpsc::TrySendError::Full(_)) => Ok(None),
            Err(mpsc::TrySendError::Disconnected(_)) => Err(Error::Engine("后台排版已退出".into())),
        }
    }
}

impl IdleJob {
    pub(crate) fn finish(
        &self,
        source: &Source,
        pagination: &Pagination,
        deadline: Option<Instant>,
    ) -> Result<bool> {
        let result = if let Some(deadline) = deadline {
            match self
                .receiver
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(result) => result,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(false),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Error::Engine("后台排版已退出".into()));
                }
            }
        } else {
            self.receiver
                .recv()
                .map_err(|error| Error::Engine(error.to_string()))?
        };
        if self.generation == source.generation.load(Ordering::Acquire) {
            pagination.accept(self.chapter, result?.0);
        }
        Ok(true)
    }
}

pub(crate) fn deadline(budget_ms: u64) -> Instant {
    // Instant has a platform-dependent range. No individual idle slice needs
    // to reserve the calling thread beyond the bounds of a reading session.
    Instant::now() + Duration::from_millis(budget_ms.min(3_600_000))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FontRegistry, MoyueEngine};
    use inkread_engine::{Document, LayoutSettings, Margins};
    use std::io::Write;
    use std::sync::Barrier;

    #[test]
    fn distant_xpointer_queries_preserve_the_current_chapter_window() {
        let mut file = tempfile::Builder::new().suffix(".txt").tempfile().unwrap();
        for chapter in 1..=10 {
            writeln!(file, "Chapter {chapter}\nA short paragraph.").unwrap();
        }
        let engine = MoyueEngine::new(Arc::new(FontRegistry::empty()));
        let resume = layout::chapter_pointer(4);
        let document = engine
            .open_at(
                file.path(),
                (480, 640),
                &LayoutSettings::default(),
                Some(&resume),
            )
            .unwrap();
        let pagination = document.pagination();
        for chapter in [3, 5] {
            document.page_xpointer(pagination.prefix(chapter)).unwrap();
        }
        let current_page = document.current_page();
        let current_pointer = document.page_xpointer(current_page).unwrap();
        let path = current_pointer.strip_prefix(&resume).unwrap();
        assert!(!path.is_empty());
        let assert_resident_window = || {
            for (chapter, slot) in pagination.slots.iter().enumerate() {
                assert_eq!(
                    slot.read().unwrap().layout.is_some(),
                    (3..=5).contains(&chapter),
                    "resident layout for chapter {}",
                    chapter + 1
                );
            }
        };
        assert_resident_window();

        assert!(!pagination.chapter_is_exact(8));
        let pointer = document.page_xpointer(pagination.prefix(8)).unwrap();
        assert!(pointer.starts_with(&layout::chapter_pointer(8)));
        assert!(pagination.chapter_is_exact(8));
        assert_resident_window();

        assert!(!pagination.chapter_is_exact(9));
        let pointer = format!("{}{path}", layout::chapter_pointer(9));
        assert_eq!(
            document.page_of_xpointer(&pointer).unwrap(),
            pagination.prefix(9)
        );
        assert!(pagination.chapter_is_exact(9));
        assert_resident_window();
        assert_eq!(document.current_page(), current_page);
    }

    #[test]
    fn continuous_navigation_and_catchup_release_distant_layouts() {
        let mut file = tempfile::Builder::new().suffix(".txt").tempfile().unwrap();
        for chapter in 0..24 {
            writeln!(file, "Chapter {chapter}\n{}", "Abc ".repeat(60)).unwrap();
        }
        let source = Source {
            book: Book::open(file.path(), &crate::RustPdfFactory).unwrap(),
            fonts: BookFonts::new(Arc::new(FontRegistry::empty())),
            images: ImageStore::default(),
            generation: AtomicU64::new(0),
        };
        let pagination = Pagination::new(
            &source,
            Config {
                settings: LayoutSettings::default(),
                size: (480, 640),
                reader_css_defaults: false,
                script: crate::ScriptConversion::None,
            },
            None,
            4,
        );
        let first = Arc::downgrade(&pagination.obtain(&source, 4).unwrap().0);
        while let Some(chapter) = pagination.next(4) {
            pagination.paginate(&source, chapter).unwrap();
        }
        assert_eq!(pagination.exact_count(), 24);
        assert!(first.upgrade().is_some());
        for (index, slot) in pagination.slots.iter().enumerate() {
            assert_eq!(
                slot.read().unwrap().layout.is_some(),
                (3..=5).contains(&index)
            );
        }
        let total = pagination.total();
        for chapter in 5..24 {
            let (layout, _) = pagination.obtain(&source, chapter).unwrap();
            pagination.keep_current(chapter, Arc::clone(&layout));
            assert!(Arc::ptr_eq(
                &layout,
                pagination.slots[chapter]
                    .read()
                    .unwrap()
                    .layout
                    .as_ref()
                    .unwrap()
            ));
            for (index, slot) in pagination.slots.iter().enumerate() {
                if slot.read().unwrap().layout.is_some() {
                    assert!(index.abs_diff(chapter) <= 1);
                }
            }
        }
        assert!(first.upgrade().is_none());
        assert_eq!(pagination.total(), total);
    }

    #[test]
    fn old_idle_job_that_finishes_late_cannot_publish_into_new_layout() {
        let mut file = tempfile::Builder::new().suffix(".txt").tempfile().unwrap();
        write!(file, "{}", "春山夜月照江河。".repeat(120)).unwrap();
        let source = Arc::new(Source {
            book: Book::open(file.path(), &crate::RustPdfFactory).unwrap(),
            fonts: BookFonts::new(Arc::new(FontRegistry::empty())),
            images: ImageStore::default(),
            generation: AtomicU64::new(0),
        });
        let settings = LayoutSettings {
            margins: Margins {
                top: 0,
                right: 0,
                bottom: 0,
                left: 0,
            },
            ..LayoutSettings::default()
        };
        let old = Arc::new(Pagination::new(
            &source,
            Config {
                settings: settings.clone(),
                size: (480, 640),
                reader_css_defaults: false,
                script: crate::ScriptConversion::None,
            },
            None,
            0,
        ));
        let release = Arc::new(Barrier::new(2));
        let worker_release = Arc::clone(&release);
        let (computed, ready) = mpsc::sync_channel(1);
        let worker = IdleWorker::spawn(Arc::clone(&source), move |succeeded| {
            computed.send(succeeded).unwrap();
            worker_release.wait();
        })
        .unwrap();
        let late = worker.start(&source, old, 0).unwrap().unwrap();
        assert!(ready.recv_timeout(Duration::from_secs(5)).unwrap());

        source.generation.fetch_add(1, Ordering::AcqRel);
        let next = Pagination::new(
            &source,
            Config {
                settings,
                size: (180, 260),
                reader_css_defaults: false,
                script: crate::ScriptConversion::None,
            },
            None,
            0,
        );
        let (newest, _) = next.obtain(&source, 0).unwrap();
        release.wait();
        assert!(late.finish(&source, &next, Some(deadline(5000))).unwrap());
        let (after, _) = next.obtain(&source, 0).unwrap();
        assert!(Arc::ptr_eq(&newest, &after));
    }
}
