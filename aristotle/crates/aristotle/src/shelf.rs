// SPDX-License-Identifier: AGPL-3.0-or-later
//! The library screens fed from the real library index.
//!
//! [`Nav`] is where the reader is: a view of the home screen (books with a
//! shelf filter, folders, series), or inside a folder or a series.
//! [`ShelfModel`] turns the index into the rows of that place and remembers
//! what each row opens.
//!
//! Folders mirror `documents/` exactly: a book's folder is the directory of
//! its path in the index, so "Mickiewicz, Adam/Dziady.epub" is in the folder
//! "Mickiewicz, Adam", and nested folders nest. Inside a folder its
//! subfolders come first, then its own books.
//!
//! The book to continue is the most recently opened one (by `last_opened`,
//! which stock-imported progress does not set, so before the first book is
//! opened here, the most recently updated progress counts).

use std::collections::{BTreeMap, HashMap, VecDeque};

use aristotle_i18n::{tf, tr, Msg};
use aristotle_library::cover::{read_pgm, ThumbSpec};
use aristotle_library::text::fold;
use aristotle_library::{BookRecord, Library, Query, SortKey, Status};
use aristotle_ui::screens::home as ui_home;
use aristotle_ui::screens::library::{
    self as ui_lib, Book, CoverMode, Filter, Item, LibraryLayout, LibraryLens, Place, Shelf,
    StatusLine, View,
};
use aristotle_ui::widgets::{CoverSyncState, GrayImage};

/// Sort orders offered by the sort button, in the order it cycles.
pub const SORTS: [(SortKey, Msg); 4] = [
    (SortKey::Recent, Msg::LibrarySortRecent),
    (SortKey::Title, Msg::LibrarySortTitle),
    (SortKey::Author, Msg::LibrarySortAuthor),
    (SortKey::Pinyin, Msg::LibrarySortPinyin),
];

/// Where the reader is in the library.
#[derive(Clone, Debug, PartialEq)]
pub struct Nav {
    pub view: View,
    pub filter: Filter,
    /// The scope of the unified shelf: everything, the books Moyue Cloud
    /// knows, or the ones whose files are on the device.
    pub lens: LibraryLens,
    /// Index into [`SORTS`].
    pub sort: usize,
    /// The open folder, as path components below `documents/`.
    pub folder: Vec<String>,
    /// The open series.
    pub series: Option<String>,
    /// The open custom shelf ID.
    pub shelf: Option<String>,
    /// Active A–Z / `#` letter filter on the local library.
    pub alpha: Option<char>,
}

impl Default for Nav {
    fn default() -> Self {
        Nav {
            view: View::Books,
            filter: Filter::All,
            lens: LibraryLens::All,
            sort: 0,
            folder: Vec::new(),
            series: None,
            shelf: None,
            alpha: None,
        }
    }
}

impl Nav {
    pub fn at_home(&self) -> bool {
        self.folder.is_empty() && self.series.is_none() && self.shelf.is_none()
    }

    /// One level up: out of the custom shelf, out of the series, or to the parent folder.
    pub fn up(&mut self) {
        self.alpha = None;
        if self.shelf.take().is_none() && self.series.take().is_none() {
            self.folder.pop();
        }
    }
}

/// What a row opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Book(String),
    /// A book Moyue Cloud lists whose file is not on the device yet: opening
    /// it downloads the file and then opens it.
    CloudBook(String),
    Folder(String),
    Series(String),
    Shelf(String),
}

/// The library as one screen shows it.
pub struct ShelfModel {
    pub hero: Option<(String, Book)>,
    pub items: Vec<Item>,
    /// What `items[i]` opens.
    pub targets: Vec<Target>,
    pub nav: Nav,
    /// The folder or series name shown in the header of a shelf.
    pub name: String,
    pub layout: LibraryLayout,
    pub total_local_books: usize,
}

/// Thumbnails already read from the cover cache, by cover key.
///
/// Only the ones that were read: a book whose key is in the index but whose
/// thumbnail is not on disk yet (the background fill has not reached it, or
/// the file was cleaned) is looked up again next time, so the cover shows
/// without a restart once the fill writes it.
#[derive(Default)]
pub struct Covers {
    loaded: HashMap<String, GrayImage>,
    order: VecDeque<String>,
    bytes: usize,
}

const COVER_CACHE_BYTES: usize = 8 * 1024 * 1024;
const COVER_CACHE_ENTRIES: usize = 128;

impl Covers {
    /// The shelf thumbnail of `rec` (the size every list uses).
    pub fn get(&mut self, lib: &Library, rec: &BookRecord) -> Option<GrayImage> {
        self.load(lib, rec, None)
    }

    /// The screensaver's large thumbnail of `rec`, made from the book the
    /// first time it is asked for.
    pub fn get_large(&mut self, lib: &Library, rec: &BookRecord) -> Option<GrayImage> {
        self.load(lib, rec, Some(ThumbSpec::large()))
    }

    fn load(
        &mut self,
        lib: &Library,
        rec: &BookRecord,
        spec: Option<ThumbSpec>,
    ) -> Option<GrayImage> {
        let mut key = match rec.cover.clone() {
            Some(key) => key,
            // A record whose scan found no cover: read the book once and
            // cache the picture, so EPUB/MOBI/AZW3/CBZ and cloud downloads
            // show a cover without a rescan.
            None => lib.ensure_cover_key(rec)?,
        };
        let cache_key = |k: &str| match spec {
            Some(s) => format!("{k}-{}x{}", s.width, s.max_height),
            None => k.to_string(),
        };
        if let Some(cached) = self.loaded.get(&cache_key(&key)) {
            return Some(cached.clone());
        }
        let resolve_path = |k: &str| -> Option<std::path::PathBuf> {
            match spec {
                Some(s) => lib.ensure_cover_path(rec, s),
                None => lib.cover_path(rec).or_else(|| {
                    let base = aristotle_library::cover::base_key(k);
                    lib.cover_path_for_key(&base, lib.cover_spec())
                }),
            }
        };
        // If `rec.cover` was recorded in the index but its `.pgm` thumbnail was
        // purged or is missing/corrupt on disk, regenerate it from the book file
        // instead of falling back to a default typographic cover.
        let mut path = resolve_path(&key);
        if path.is_none() {
            if let Some(regenerated) = lib.ensure_cover_key(rec) {
                key = regenerated;
                path = resolve_path(&key);
            }
        }
        let g = match path.as_deref().and_then(|p| read_pgm(p).ok()) {
            Some(g) => g,
            None => {
                let regenerated = lib.ensure_cover_key(rec)?;
                key = regenerated;
                let p = resolve_path(&key)?;
                read_pgm(&p).ok()?
            }
        };
        let image = GrayImage::new(g.width, g.height, g.pixels);
        self.remember(cache_key(&key), image.clone());
        Some(image)
    }

    fn remember(&mut self, key: String, image: GrayImage) {
        debug_assert!(!self.loaded.contains_key(&key));
        let bytes = image.pixels.capacity();
        if bytes > COVER_CACHE_BYTES {
            return;
        }
        while self.bytes + bytes > COVER_CACHE_BYTES || self.loaded.len() >= COVER_CACHE_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.loaded.remove(&oldest) {
                self.bytes -= old.pixels.capacity();
            }
        }
        self.bytes += bytes;
        self.order.push_back(key.clone());
        self.loaded.insert(key, image);
    }
}

/// The book to continue: the last one opened here, else the one whose
/// progress (perhaps imported from the stock reader) changed last.
pub fn current_book(lib: &Library) -> Option<&BookRecord> {
    lib.books()
        .iter()
        .filter(|b| b.last_opened.is_some())
        .max_by_key(|b| b.last_opened)
        .or_else(|| {
            lib.books()
                .iter()
                .filter(|b| b.status == Status::Reading)
                .filter_map(|b| b.progress.as_ref().map(|p| (p.updated, b)))
                .max_by_key(|(t, _)| *t)
                .map(|(_, b)| b)
        })
}

/// The folder of a book path relative to `documents/`, as components.
pub fn folder_of(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    parts.pop();
    parts
}

/// One level of the folder tree: the subfolders of `prefix` with their book
/// counts (all books below them, and how many are being read), and the
/// indices of the books lying directly in `prefix`.
pub fn folder_level(
    books: &[(&str, Status)],
    prefix: &[String],
) -> (Vec<(String, usize, usize)>, Vec<usize>) {
    let mut sub: BTreeMap<String, (String, usize, usize)> = BTreeMap::new();
    let mut own = Vec::new();
    for (i, (path, status)) in books.iter().enumerate() {
        let dir = folder_of(path);
        if dir.len() < prefix.len() || dir.iter().zip(prefix).any(|(a, b)| *a != b.as_str()) {
            continue;
        }
        match dir.get(prefix.len()) {
            None => own.push(i),
            Some(name) => {
                let e = sub
                    .entry(fold(name))
                    .or_insert_with(|| (name.to_string(), 0, 0));
                e.1 += 1;
                e.2 += (*status == Status::Reading) as usize;
            }
        }
    }
    (sub.into_values().collect(), own)
}

/// Origin-channel hashes resolved from the app's sync and download stores.
///
/// A book's channel tag is determined by where it came from or which cloud
/// channel tracks it rather than by which local folder holds the file on disk.
#[derive(Clone, Debug, Default)]
pub struct ChannelSources {
    pub weread_hashes: std::collections::HashSet<String>,
    pub jianguoyun_hashes: std::collections::HashSet<String>,
    pub readest_hashes: std::collections::HashSet<String>,
    /// Book hashes whose file is on the reader's cloud (a receipt, an
    /// uploaded path, or an entry of the cloud shelf).
    pub moyue_synced: std::collections::HashSet<String>,
    /// Book hashes waiting for their upload: the queue, and the local books
    /// of a reader that syncs everything to the cloud automatically.
    pub moyue_pending: std::collections::HashSet<String>,
}

impl ChannelSources {
    /// Resolve the book's origin channel: channel download/sync records first,
    /// then any directory segment fallback.
    ///
    /// An explicit Moyue download takes precedence over other account caches.
    pub fn resolve(&self, rec: &BookRecord) -> ui_lib::BookSource {
        let hash = rec.id.to_ascii_lowercase();
        let path_source = source_from_path(&rec.file.path);
        if path_source == ui_lib::BookSource::Moyue {
            ui_lib::BookSource::Moyue
        } else if self.weread_hashes.contains(&hash) || path_source == ui_lib::BookSource::WeRead {
            ui_lib::BookSource::WeRead
        } else if self.jianguoyun_hashes.contains(&hash)
            || path_source == ui_lib::BookSource::Jianguoyun
        {
            ui_lib::BookSource::Jianguoyun
        } else if self.readest_hashes.contains(&hash) || path_source == ui_lib::BookSource::Readest
        {
            ui_lib::BookSource::Readest
        } else {
            ui_lib::BookSource::Local
        }
    }
}

/// A library record as the screens show it, with the book's own cover
/// whenever the library has a thumbnail of it. Every screen that draws a
/// cover uses this: the generated card is only for books without one.
pub fn screen_book(lib: &Library, rec: &BookRecord, covers: &mut Covers) -> Book {
    screen_book_with_sources(lib, rec, covers, &ChannelSources::default())
}

/// Like [`screen_book`], resolving the badge from download/sync channels.
pub fn screen_book_with_sources(
    lib: &Library,
    rec: &BookRecord,
    covers: &mut Covers,
    sources: &ChannelSources,
) -> Book {
    let cover = covers.get(lib, rec);
    screen_book_with(rec, cover, sources)
}

/// A record as the screens show it, without reading its cover. The library
/// with covers off ("none" or "cards") takes this road: a page of a
/// thousand books must not read a thousand thumbnails to draw cards.
pub fn screen_book_plain(rec: &BookRecord) -> Book {
    screen_book_plain_with_sources(rec, &ChannelSources::default())
}

/// Like [`screen_book_plain`], resolving the badge from download/sync channels.
pub fn screen_book_plain_with_sources(rec: &BookRecord, sources: &ChannelSources) -> Book {
    screen_book_with(rec, None, sources)
}

fn screen_book_with(rec: &BookRecord, cover: Option<GrayImage>, sources: &ChannelSources) -> Book {
    let author = rec
        .meta
        .authors
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut b = Book::new(&rec.meta.title, &author, 0.0);
    b.format = rec.format.name().to_uppercase();
    b.progress = rec.progress.as_ref().map_or(0.0, |p| p.fraction);
    b.status = match rec.status {
        Status::Unread => ui_lib::Status::Unread,
        Status::Reading => ui_lib::Status::Reading,
        Status::Finished => ui_lib::Status::Finished,
    };
    if let Some(page) = rec.progress.as_ref().and_then(|p| p.page.as_ref()) {
        b.chapter = tf!(Msg::LibraryPage, page = page);
    }
    let dir = folder_of(&rec.file.path);
    if !dir.is_empty() {
        b.folder = Some(dir.join("/"));
    }
    b.source = sources.resolve(rec);
    b.sync = if sources.moyue_synced.contains(&rec.id) {
        CoverSyncState::Synced
    } else if sources.moyue_pending.contains(&rec.id) {
        CoverSyncState::Pending
    } else {
        CoverSyncState::Unsaved
    };
    if let Some(s) = &rec.meta.series {
        b.series = Some((s.name.clone(), s.index.unwrap_or(0.0) as f32));
    }
    b.cover = cover;
    b
}

/// A cloud book as the shelf shows it: the washed-in card of a book whose
/// file the device still has to fetch.
fn cloud_book(book: &inkread_core::cloud::CloudBook) -> Book {
    let progress = book
        .progress
        .filter(|&(_, total)| total > 0)
        .map_or(0.0, |(current, total)| {
            (current as f32 / total as f32).clamp(0.0, 1.0)
        });
    let mut out = Book::new(&book.title, &book.author, progress)
        .with_format(&book.format)
        .with_source(ui_lib::BookSource::Moyue)
        .with_cloud_only();
    if book
        .reading_status
        .as_deref()
        .is_some_and(|state| state.eq_ignore_ascii_case("finished"))
    {
        out.status = ui_lib::Status::Finished;
        out.progress = 1.0;
    }
    out
}

/// Infer the origin channel from any folder segment of a library-relative path.
///
/// The Kindle library widens `documents/` scans to `/mnt/us`, so WeRead and
/// Readest downloads live under paths like `documents/WeRead/<id>.epub` or
/// `documents/readest/<hash>.epub`. Checking all directory segments (excluding
/// the filename itself) handles both `WeRead/...` and `documents/WeRead/...`.
pub fn source_from_path(path: &str) -> ui_lib::BookSource {
    let mut parts = path
        .trim_start_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .peekable();
    while let Some(part) = parts.next() {
        // Skip the final file name segment.
        if parts.peek().is_none() {
            break;
        }
        if part.eq_ignore_ascii_case("moyue-cloud") {
            return ui_lib::BookSource::Moyue;
        }
        if part.eq_ignore_ascii_case("weread") {
            return ui_lib::BookSource::WeRead;
        }
        if part.eq_ignore_ascii_case("jianguoyun") || part.eq_ignore_ascii_case("nutstore") {
            return ui_lib::BookSource::Jianguoyun;
        }
        if part.eq_ignore_ascii_case("readest") || part.eq_ignore_ascii_case("cloud") {
            return ui_lib::BookSource::Readest;
        }
    }
    ui_lib::BookSource::Local
}

impl ShelfModel {
    /// Loads photos after laying out this model's library tree and page.
    pub fn load_covers(
        &self,
        lib: &Library,
        covers: &mut Covers,
        view: &ui_lib::Library,
        tree: &mut aristotle_ui::tree::Tree,
    ) {
        view.update_covers(tree, |index| {
            let Target::Book(id) = self.target(index)? else {
                return None;
            };
            covers.get(lib, lib.book(id)?)
        });
    }

    pub fn build(lib: &Library, nav: &Nav, layout: LibraryLayout) -> ShelfModel {
        Self::build_with_sources(lib, nav, layout, &ChannelSources::default())
    }

    /// Build the library view resolving origin badges from download/sync channels.
    pub fn build_with_sources(
        lib: &Library,
        nav: &Nav,
        layout: LibraryLayout,
        sources: &ChannelSources,
    ) -> ShelfModel {
        Self::build_with_cloud(lib, nav, layout, sources, &[])
    }

    /// The unified shelf: the local index, merged with the books Moyue Cloud
    /// lists but the device does not hold yet. A cloud-only book is a normal
    /// card of the one shelf; opening it downloads the file first.
    pub fn build_with_cloud(
        lib: &Library,
        nav: &Nav,
        layout: LibraryLayout,
        sources: &ChannelSources,
        cloud: &[inkread_core::cloud::CloudBook],
    ) -> ShelfModel {
        let sort = SORTS[nav.sort % SORTS.len()].0;
        let sorted = lib.query(&Query {
            sort,
            ..Query::default()
        });
        let mut items = Vec::new();
        let mut targets = Vec::new();
        // Books come after any folders; collected here, added at the end.
        let mut book_rows: Vec<&BookRecord> = Vec::new();
        let mut name = String::new();
        if let Some(shelf_id) = &nav.shelf {
            if let Some(shelf) = lib.shelf(shelf_id) {
                name = shelf.name.clone();
                let member_ids: std::collections::HashSet<&str> =
                    shelf.book_ids.iter().map(String::as_str).collect();
                book_rows.extend(
                    sorted
                        .iter()
                        .copied()
                        .filter(|r| member_ids.contains(r.id.as_str())),
                );
            }
        } else if let Some(series) = &nav.series {
            name = series.clone();
            let mut books: Vec<&BookRecord> = sorted
                .iter()
                .copied()
                .filter(|r| r.meta.series.as_ref().is_some_and(|s| &s.name == series))
                .collect();
            books.sort_by(|a, b| {
                let i = |r: &BookRecord| r.meta.series.as_ref().and_then(|s| s.index);
                i(a).partial_cmp(&i(b)).unwrap_or(std::cmp::Ordering::Equal)
            });
            book_rows = books;
        } else if !nav.folder.is_empty() || nav.view == View::Folders {
            name = nav.folder.last().cloned().unwrap_or_default();
            let paths: Vec<(&str, Status)> = sorted
                .iter()
                .map(|r| (r.file.path.as_str(), r.status))
                .collect();
            let (subs, own) = folder_level(&paths, &nav.folder);
            for (folder, books, reading) in subs {
                targets.push(Target::Folder(folder.clone()));
                items.push(Item::Folder {
                    name: folder,
                    books,
                    reading,
                });
            }
            book_rows.extend(own.into_iter().map(|i| sorted[i]));
        } else if nav.view == View::Shelves {
            for shelf in lib.shelves() {
                let (books, reading) = lib.shelf_stats(&shelf.id);
                targets.push(Target::Shelf(shelf.id.clone()));
                items.push(Item::Shelf {
                    id: shelf.id.clone(),
                    name: shelf.name.clone(),
                    books,
                    reading,
                });
            }
        } else if nav.view == View::Series {
            let mut series: BTreeMap<String, (String, usize, usize)> = BTreeMap::new();
            for r in &sorted {
                if let Some(s) = &r.meta.series {
                    let e = series
                        .entry(fold(&s.name))
                        .or_insert_with(|| (s.name.clone(), 0, 0));
                    e.1 += 1;
                    e.2 += (r.status == Status::Finished) as usize;
                }
            }
            for (name, books, finished) in series.into_values() {
                targets.push(Target::Series(name.clone()));
                items.push(Item::Series {
                    name,
                    books,
                    finished,
                });
            }
        } else if nav.view == View::Cloud {
            let cloud_hashes: std::collections::HashSet<String> = cloud
                .iter()
                .map(|book| book.book_hash.to_ascii_lowercase())
                .collect();
            for r in &sorted {
                if cloud_hashes.contains(&r.id.to_ascii_lowercase()) {
                    book_rows.push(r);
                }
            }
        } else {
            for r in &sorted {
                book_rows.push(r);
            }
        }
        // The device's own books first; then the cloud list joins the one
        // shelf on the books and cloud views, only for the books the device
        // does not hold, so a downloaded book appears once, as its local
        // record.
        for r in book_rows {
            items.push(Item::Book(screen_book_plain_with_sources(r, sources)));
            targets.push(Target::Book(r.id.clone()));
        }
        if nav.at_home() && matches!(nav.view, View::Books | View::Cloud) {
            let local: std::collections::HashSet<String> = lib
                .books()
                .iter()
                .map(|book| book.id.to_ascii_lowercase())
                .collect();
            for book in cloud {
                if local.contains(&book.book_hash.to_ascii_lowercase()) {
                    continue;
                }
                items.push(Item::Book(cloud_book(book)));
                targets.push(Target::CloudBook(book.book_hash.clone()));
            }
        }
        let total_local_books = lib.books().len();
        ShelfModel {
            hero: None,
            items,
            targets,
            nav: nav.clone(),
            name,
            layout,
            total_local_books,
        }
    }

    pub fn shelf<'a>(&'a self, status: StatusLine<'a>, covers: CoverMode) -> Shelf<'a> {
        let place = if let Some(shelf_id) = &self.nav.shelf {
            Place::Shelf {
                id: shelf_id.as_str(),
                name: &self.name,
            }
        } else if self.nav.series.is_some() {
            Place::Series { name: &self.name }
        } else if !self.nav.folder.is_empty() {
            Place::Folder { name: &self.name }
        } else {
            Place::Home {
                view: self.nav.view,
                filter: self.nav.filter,
            }
        };
        let sort = if self.nav.series.is_some() {
            ""
        } else {
            tr(SORTS[self.nav.sort % SORTS.len()].1)
        };
        Shelf {
            place,
            hero: None,
            items: &self.items,
            sort,
            status,
            covers,
            layout: self.layout,
            local_books_count: self.total_local_books,
        }
    }

    /// What `action::ITEM + i` opens.
    pub fn target(&self, i: usize) -> Option<&Target> {
        self.targets.get(i)
    }

    pub fn hero_id(&self) -> Option<&str> {
        self.hero.as_ref().map(|(id, _)| id.as_str())
    }
}

/// The home screen's data: the book being read and the books opened
/// lately.
///
/// Both come from the index that is already in memory, so building the
/// home screen costs no disk read and no scan.
pub struct HomeModel {
    /// The book being read, with the key it is opened by.
    pub reading: Option<(String, Book)>,
    /// The books opened most recently, at most three of them, with the
    /// keys they are opened by. The book being read is not among them: it
    /// has the card of its own.
    pub recent: Vec<(String, Book)>,
}

impl HomeModel {
    /// The home screen's data for `lib`.
    pub fn build(lib: &Library, covers: &mut Covers) -> HomeModel {
        Self::build_with_sources(lib, covers, &ChannelSources::default())
    }

    /// Build home screen rows with explicit channel source mapping.
    pub fn build_with_sources(
        lib: &Library,
        covers: &mut Covers,
        sources: &ChannelSources,
    ) -> HomeModel {
        let sorted = lib.query(&Query {
            sort: SortKey::Recent,
            ..Query::default()
        });
        let reading = current_book(lib).and_then(|r| lib.book(&r.id)).map(|r| {
            (
                r.id.clone(),
                screen_book_with_sources(lib, r, covers, sources),
            )
        });
        let recent = sorted
            .iter()
            .copied()
            .filter(|r| reading.as_ref().is_none_or(|(id, _)| id != &r.id))
            .take(ui_home::RECENT_BOOKS)
            .map(|r| {
                (
                    r.id.clone(),
                    screen_book_with_sources(lib, r, covers, sources),
                )
            })
            .collect();
        HomeModel { reading, recent }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn folders_mirror_documents() {
        let books = [
            ("Mickiewicz, Adam/Pan Tadeusz.epub", Status::Reading),
            ("Mickiewicz, Adam/Dziady.epub", Status::Unread),
            ("Platon/Fedon.epub", Status::Finished),
            ("Filozofia/Stoicy/Medytacje.epub", Status::Reading),
            ("Filozofia/Etyka.pdf", Status::Unread),
            ("Moby Dick.mobi", Status::Unread),
        ];
        let (subs, own) = folder_level(&books, &[]);
        let names: Vec<&str> = subs.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(names, ["Filozofia", "Mickiewicz, Adam", "Platon"]);
        assert_eq!(subs[0], ("Filozofia".into(), 2, 1), "nested books count");
        assert_eq!(subs[1], ("Mickiewicz, Adam".into(), 2, 1));
        assert_eq!(own, [5], "loose books at the top");
        let (subs, own) = folder_level(&books, &s(&["Filozofia"]));
        assert_eq!(subs, [("Stoicy".to_string(), 1, 1)]);
        assert_eq!(own, [4]);
        let (subs, own) = folder_level(&books, &s(&["Filozofia", "Stoicy"]));
        assert!(subs.is_empty());
        assert_eq!(own, [3]);
        // A sibling whose name starts the same is not inside.
        let (_, own) = folder_level(&[("Platonizm/x.epub", Status::Unread)], &s(&["Platon"]));
        assert!(own.is_empty());
    }

    #[test]
    fn nav_goes_up_one_level() {
        let mut n = Nav {
            folder: s(&["Filozofia", "Stoicy"]),
            ..Nav::default()
        };
        n.up();
        assert_eq!(n.folder, s(&["Filozofia"]));
        n.series = Some("Trylogia".into());
        n.up();
        assert_eq!(n.folder, s(&["Filozofia"]), "leaving a series first");
        n.up();
        assert!(n.at_home());
    }

    #[test]
    fn folder_of_paths() {
        assert_eq!(folder_of("a/b/c.epub"), ["a", "b"]);
        assert!(folder_of("c.epub").is_empty());
    }

    /// A book can have its key in the index and no thumbnail on disk: the
    /// data directory was cleaned, or the background fill has not reached it
    /// yet. That miss must not be remembered, or the cover the fill writes
    /// later would only show after a restart.
    #[test]
    fn a_cover_written_after_a_miss_shows_without_a_restart() {
        use aristotle_library::cover::{write_pgm, Gray};
        use aristotle_library::index::{FileStamp, Index};
        use aristotle_library::library::COVERS_DIR;

        let dir = crate::testdir("covers-late");
        let root = dir.join("documents");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Lalka.epub"), b"not opened here").unwrap();
        let key = "0123456789abcdef0123456789abcdef";
        let index = Index {
            root: Some(root.to_string_lossy().into_owned()),
            books: vec![BookRecord {
                id: "a".into(),
                file: FileStamp {
                    path: "Lalka.epub".into(),
                    size: 1,
                    mtime: 0,
                    mtime_ns: 0,
                },
                format: aristotle_library::Format::Epub,
                meta: Default::default(),
                cover: Some(key.into()),
                added: 0,
                last_opened: None,
                status: Default::default(),
                progress: None,
                settings: Default::default(),
                annotations: Vec::new(),
                annotation_tombstones: Vec::new(),
            }],
            ..Default::default()
        };
        index.save(&dir.join("library.json")).unwrap();
        let lib = Library::open(&dir).unwrap();
        let rec = &lib.books()[0];
        let mut covers = Covers::default();
        assert!(
            covers.get(&lib, rec).is_none(),
            "the thumbnail is not on disk yet"
        );
        // The background fill (covers.rs) writes it under the same key and
        // the app repaints; the next look must read the file.
        std::fs::create_dir_all(dir.join(COVERS_DIR)).unwrap();
        write_pgm(
            &lib.data_dir()
                .join(COVERS_DIR)
                .join(format!("{key}-200x320.pgm")),
            &Gray {
                width: 200,
                height: 320,
                pixels: vec![0x22; 200 * 320],
            },
        )
        .unwrap();
        let model = ShelfModel::build(&lib, &Nav::default(), LibraryLayout::List);
        assert!(model
            .items
            .iter()
            .all(|item| { matches!(item, Item::Book(book) if book.cover.is_none()) }));
        let image = covers
            .get(&lib, rec)
            .expect("a thumbnail written after a miss is read on the next look");
        assert_eq!((image.width, image.height), (200, 320));
        for i in 0..COVER_CACHE_ENTRIES {
            covers.remember(format!("other-{i}"), GrayImage::new(1, 1, vec![0]));
        }
        assert!(!covers.loaded.contains_key(key));
        assert_eq!(covers.get(&lib, rec), Some(image));
    }

    #[test]
    fn cover_cache_bounds_memory_and_preserves_visible_images() {
        let mut covers = Covers::default();
        let visible = GrayImage::new(200, 320, vec![42; 200 * 320]);
        let weak = std::rc::Rc::downgrade(&visible.pixels);
        covers.remember("first".into(), visible.clone());
        for i in 0..1000 {
            covers.remember(i.to_string(), GrayImage::new(200, 320, vec![0; 200 * 320]));
            assert!(covers.bytes <= COVER_CACHE_BYTES);
            assert!(covers.loaded.len() <= COVER_CACHE_ENTRIES);
            assert_eq!(covers.loaded.len(), covers.order.len());
        }
        assert!(!covers.loaded.contains_key("first"));
        assert_eq!(visible.pixels[0], 42);
        drop(visible);
        assert!(weak.upgrade().is_none());
        let oversized = GrayImage::new(
            COVER_CACHE_BYTES as u32 + 1,
            1,
            vec![0; COVER_CACHE_BYTES + 1],
        );
        covers.remember("oversized".into(), oversized);
        assert!(!covers.loaded.contains_key("oversized"));
        for i in 0..1000 {
            covers.remember(format!("small-{i}"), GrayImage::new(1, 1, vec![0]));
        }
        assert_eq!(covers.loaded.len(), COVER_CACHE_ENTRIES);
        assert_eq!(covers.bytes, COVER_CACHE_ENTRIES);
    }

    #[test]
    fn channel_sources_resolve_by_origin_and_nested_folder() {
        use aristotle_library::index::{BookRecord, FileStamp};

        let make_rec = |id: &str, path: &str| BookRecord {
            id: id.into(),
            file: FileStamp {
                path: path.into(),
                size: 1,
                mtime: 0,
                mtime_ns: 0,
            },
            format: aristotle_library::Format::Epub,
            meta: Default::default(),
            cover: None,
            added: 0,
            last_opened: None,
            status: Default::default(),
            progress: None,
            settings: Default::default(),
            annotations: Vec::new(),
            annotation_tombstones: Vec::new(),
        };

        let mut sources = ChannelSources::default();
        sources.weread_hashes.insert("wr_hash_1".into());
        sources.jianguoyun_hashes.insert("jgy_hash_1".into());
        sources.readest_hashes.insert("rd_hash_1".into());

        // Kindle widened scan_root puts downloaded WeRead books under `documents/WeRead/...`
        assert_eq!(
            sources.resolve(&make_rec("other", "documents/WeRead/123.epub")),
            ui_lib::BookSource::WeRead
        );
        assert_eq!(
            sources.resolve(&make_rec("other", "WeRead/123.epub")),
            ui_lib::BookSource::WeRead
        );
        // Channel hash takes precedence even if moved into another folder.
        assert_eq!(
            sources.resolve(&make_rec("WR_HASH_1", "documents/赘婿.epub")),
            ui_lib::BookSource::WeRead
        );
        // Jianguoyun folder and hash resolution.
        assert_eq!(
            sources.resolve(&make_rec("other", "documents/jianguoyun/book.epub")),
            ui_lib::BookSource::Jianguoyun
        );
        assert_eq!(
            sources.resolve(&make_rec("other", "nutstore/book.epub")),
            ui_lib::BookSource::Jianguoyun
        );
        assert_eq!(
            sources.resolve(&make_rec("JGY_HASH_1", "documents/moved.epub")),
            ui_lib::BookSource::Jianguoyun
        );
        assert_eq!(
            sources.resolve(&make_rec("other", "documents/readest/abc.epub")),
            ui_lib::BookSource::Readest
        );
        assert_eq!(
            sources.resolve(&make_rec("RD_HASH_1", "documents/old_cloud_book.epub")),
            ui_lib::BookSource::Readest
        );
        // Plain sideloaded book (even if filename happens to be `weread.epub`) stays Local.
        assert_eq!(
            sources.resolve(&make_rec("local_1", "documents/三体.epub")),
            ui_lib::BookSource::Local
        );
        assert_eq!(
            sources.resolve(&make_rec("local_2", "documents/weread.epub")),
            ui_lib::BookSource::Local
        );

        // The priorities: WeRead > Jianguoyun > Readest > Local.
        let mut both = ChannelSources::default();
        both.weread_hashes.insert("h".into());
        both.jianguoyun_hashes.insert("h".into());
        both.readest_hashes.insert("h".into());
        assert_eq!(
            both.resolve(&make_rec("h", "documents/x.epub")),
            ui_lib::BookSource::WeRead,
            "WeRead outranks the other channels"
        );
        let mut jianguoyun_and_readest = ChannelSources::default();
        jianguoyun_and_readest.jianguoyun_hashes.insert("h".into());
        jianguoyun_and_readest.readest_hashes.insert("h".into());
        assert_eq!(
            jianguoyun_and_readest.resolve(&make_rec("h", "documents/x.epub")),
            ui_lib::BookSource::Jianguoyun,
            "Nutstore outranks Readest"
        );
        // The folder wins over a hash of a different channel: the file is
        // where the channel put it.
        assert_eq!(
            both.resolve(&make_rec("other", "documents/nutstore/x.epub")),
            ui_lib::BookSource::Jianguoyun
        );
        assert_eq!(
            both.resolve(&make_rec("other", "documents/WeRead/x.epub")),
            ui_lib::BookSource::WeRead,
            "the WeRead folder is checked before the Nutstore one"
        );
        // A book in a folder of another channel is not retagged by a hash:
        // the channel record names the book, not the place.
        assert_eq!(
            jianguoyun_and_readest.resolve(&make_rec("other", "documents/readest/x.epub")),
            ui_lib::BookSource::Readest
        );
    }

    #[test]
    fn shelf_model_lists_custom_shelves_and_opens_shelf_books() {
        use aristotle_library::index::{FileStamp, Index};

        let dir = crate::testdir("shelf-model-custom");
        let root = dir.join("documents");
        std::fs::create_dir_all(&root).unwrap();
        let make_rec = |id: &str, title: &str| BookRecord {
            id: id.into(),
            file: FileStamp {
                path: format!("{id}.epub"),
                size: 10,
                mtime: 0,
                mtime_ns: 0,
            },
            format: aristotle_library::Format::Epub,
            meta: aristotle_library::Metadata {
                title: title.into(),
                ..Default::default()
            },
            cover: None,
            added: 0,
            last_opened: None,
            status: Status::Reading,
            progress: None,
            settings: Default::default(),
            annotations: Vec::new(),
            annotation_tombstones: Vec::new(),
        };
        let index = Index {
            version: aristotle_library::index::INDEX_VERSION,
            root: Some(root.to_string_lossy().into_owned()),
            books: vec![make_rec("b1", "红楼梦"), make_rec("b2", "三体")],
            ..Default::default()
        };
        index.save(&dir.join("library.json")).unwrap();
        let mut lib = Library::open(&dir).unwrap();
        let shelf_id = lib.create_shelf("文学").unwrap().id.clone();
        lib.add_book_to_shelf(&shelf_id, "b1");

        // View::Shelves lists custom shelves with accurate counts.
        let nav_list = Nav {
            view: View::Shelves,
            ..Nav::default()
        };
        let model_list = ShelfModel::build(&lib, &nav_list, LibraryLayout::List);
        assert_eq!(model_list.targets, vec![Target::Shelf(shelf_id.clone())]);
        assert!(matches!(
            &model_list.items[0],
            Item::Shelf {
                name,
                books: 1,
                reading: 1,
                ..
            } if name == "文学"
        ));

        // Opening the custom shelf shows only its books and Place::Shelf.
        let mut nav_open = Nav {
            view: View::Shelves,
            shelf: Some(shelf_id.clone()),
            alpha: Some('H'),
            ..Nav::default()
        };
        let model_open = ShelfModel::build(&lib, &nav_open, LibraryLayout::Grid);
        assert_eq!(model_open.targets, vec![Target::Book("b1".into())]);
        let shelf = model_open.shelf(
            StatusLine {
                clock: "12:00",
                battery: Some(0.8),
                charging: false,
            },
            CoverMode::Cards,
        );
        assert!(matches!(
            shelf.place,
            Place::Shelf { id, name } if id == shelf_id && name == "文学"
        ));

        nav_open.up();
        assert!(nav_open.at_home());
        assert_eq!(nav_open.alpha, None);
    }

    #[test]
    fn unified_shelf_merges_and_deduplicates_local_and_cloud_books_with_labels() {
        use aristotle_library::index::{FileStamp, Index};
        use inkread_core::cloud::CloudBook;

        let dir = crate::testdir("unified-shelf-merge");
        let root = dir.join("documents");
        std::fs::create_dir_all(&root).unwrap();
        let make_rec = |id: &str, title: &str| BookRecord {
            id: id.into(),
            file: FileStamp {
                path: format!("{title}.epub"),
                size: 100,
                mtime: 1,
                mtime_ns: 0,
            },
            format: aristotle_library::Format::Epub,
            meta: aristotle_library::Meta {
                title: title.into(),
                ..Default::default()
            },
            cover: None,
            added: 1,
            last_opened: None,
            status: Status::Unread,
            progress: None,
            settings: Default::default(),
            annotations: Vec::new(),
            annotation_tombstones: Vec::new(),
        };
        let index = Index {
            version: aristotle_library::index::INDEX_VERSION,
            root: Some(root.to_string_lossy().into_owned()),
            books: vec![
                make_rec("hash-local-only", "仅本地书"),
                make_rec("hash-synced", "本地加云端书"),
            ],
            ..Default::default()
        };
        index.save(&dir.join("library.json")).unwrap();
        let lib = Library::open(&dir).unwrap();

        let mut sources = ChannelSources::default();
        sources.moyue_synced.insert("hash-synced".into());

        let cloud = vec![
            CloudBook {
                book_hash: "HASH-SYNCED".into(),
                title: "本地加云端书".into(),
                author: "作者".into(),
                format: "EPUB".into(),
                file_key: None,
                progress: Some((3, 10)),
                reading_status: None,
                updated_at: 10,
                deleted_at: None,
                is_local: true,
            },
            CloudBook {
                book_hash: "hash-cloud-only".into(),
                title: "仅云端书".into(),
                author: "作者".into(),
                format: "EPUB".into(),
                file_key: None,
                progress: Some((1, 5)),
                reading_status: None,
                updated_at: 20,
                deleted_at: None,
                is_local: false,
            },
        ];

        let model = ShelfModel::build_with_cloud(
            &lib,
            &Nav::default(),
            LibraryLayout::List,
            &sources,
            &cloud,
        );
        // Deduplicated: 2 local + 1 cloud-only = 3 entries total.
        assert_eq!(model.items.len(), 3);
        assert_eq!(model.targets.len(), 3);
        assert!(model
            .targets
            .contains(&Target::Book("hash-local-only".into())));
        assert!(model.targets.contains(&Target::Book("hash-synced".into())));
        assert!(model
            .targets
            .contains(&Target::CloudBook("hash-cloud-only".into())));

        aristotle_i18n::with_language("zh", || {
            for (item, target) in model.items.iter().zip(&model.targets) {
                let Item::Book(book) = item else {
                    panic!("expected book item");
                };
                match target {
                    Target::Book(id) if id == "hash-local-only" => {
                        assert_eq!(book.sync, CoverSyncState::Unsaved);
                        assert!(!book.cloud_only);
                        assert_eq!(book.storage_state_label(), "本地");
                    }
                    Target::Book(id) if id == "hash-synced" => {
                        assert_eq!(book.sync, CoverSyncState::Synced);
                        assert!(!book.cloud_only);
                        assert_eq!(book.storage_state_label(), "本地+云端");
                        assert_eq!(book.cloud_state_label(), Some("本地+云端"));
                    }
                    Target::CloudBook(id) if id == "hash-cloud-only" => {
                        assert_eq!(book.sync, CoverSyncState::CloudOnly);
                        assert!(book.cloud_only);
                        assert_eq!(book.storage_state_label(), "云端");
                        assert_eq!(book.cloud_state_label(), Some("云端"));
                    }
                    other => panic!("unexpected target: {other:?}"),
                }
            }
        });
    }

    #[test]
    fn local_books_always_precede_cloud_only_books_across_all_sorts_and_sign_out() {
        let dir = tempdir("shelf-local-first-sort");
        let mut lib = Library::open(dir.path()).unwrap();
        let make_rec = |id: &str, title: &str, author: &str, added: u64| BookRecord {
            id: id.into(),
            file: FileRef {
                path: dir.path().join(format!("{id}.epub")),
                size: 1024,
                modified: added,
            },
            format: Format::Epub,
            meta: Metadata {
                title: title.into(),
                author: author.into(),
                language: None,
                series: None,
            },
            added,
            last_opened: Some(added),
            status: Status::Unread,
            progress: None,
            cover: None,
        };
        lib.upsert(make_rec("local-z", "Z Local", "Z Author", 10));
        lib.upsert(make_rec("local-m", "M Downloaded", "M Author", 20));
        lib.save().unwrap();

        let cloud = vec![
            inkread_core::cloud::CloudBook {
                book_hash: "cloud-a".into(),
                title: "A Cloud Only".into(),
                author: "A Author".into(),
                format: "EPUB".into(),
                file_key: None,
                progress: None,
                reading_status: None,
                updated_at: 999,
                deleted_at: None,
                is_local: false,
            },
            inkread_core::cloud::CloudBook {
                book_hash: "local-m".into(),
                title: "M Downloaded".into(),
                author: "M Author".into(),
                format: "EPUB".into(),
                file_key: None,
                progress: None,
                reading_status: None,
                updated_at: 500,
                deleted_at: None,
                is_local: false,
            },
        ];

        for sort_idx in 0..SORTS.len() {
            let nav = Nav {
                sort: sort_idx,
                ..Nav::default()
            };
            let model = ShelfModel::build_with_cloud(
                &lib,
                &nav,
                LibraryLayout::Grid,
                &ChannelSources::default(),
                &cloud,
            );
            assert_eq!(model.targets.len(), 3);
            assert!(
                matches!(model.targets[0], Target::Book(_))
                    && matches!(model.targets[1], Target::Book(_)),
                "sort {sort_idx}: local books must come first: {:?}",
                model.targets
            );
            assert_eq!(
                model.targets[2],
                Target::CloudBook("cloud-a".into()),
                "sort {sort_idx}: cloud-only books must come strictly after local books"
            );
        }

        // After signing out (cloud list cleared), downloaded local books stay
        // in the unified library while cloud-only books disappear completely.
        let signed_out = ShelfModel::build_with_cloud(
            &lib,
            &Nav::default(),
            LibraryLayout::Grid,
            &ChannelSources::default(),
            &[],
        );
        assert_eq!(signed_out.targets.len(), 2);
        assert!(signed_out
            .targets
            .iter()
            .all(|t| matches!(t, Target::Book(_))));
    }
}
