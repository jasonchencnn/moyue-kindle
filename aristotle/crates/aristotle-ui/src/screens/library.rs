// SPDX-License-Identifier: AGPL-3.0-or-later
//! Library home, and the folder and series shelves under it.
//!
//! One job: get back into a book, or find the next one. So the home screen
//! holds the book being read at the top, then the library in three views:
//!
//! - **Books**: every book, narrowed by a shelf chip: All, Reading (being
//!   read), New (never opened), Finished.
//! - **Folders**: the folders of the scanned storage as they are on the device
//!   (author folders such as "Mickiewicz, Adam", topics such as
//!   "Filozofia"), then the books lying loose at the top. A folder opens as
//!   its own shelf, with subfolders first.
//! - **Series**: one shelf per series, its books in series order.
//!
//! Lists turn pages, never scroll, and say where you are ("Page 1 of 3").
//! There is no store, no recommendations, no reading lists and no "more
//! for you": nothing on the screen exists to sell something.
//!
//! Covers are optional ([`CoverMode`]): none by default, a clean list of
//! titles; typographic cards (`widgets::Cover`); or the books' own covers.
//!
//! Labels come from `aristotle-i18n`, in the UI language.

use super::icon_button;
use crate::geom::{mm, Insets, Rect, Size, MIN_TARGET};
use crate::icons::Icon;
use crate::input::Direction;
use crate::layout_spec::{LibraryGrid, LibrarySpec};
use crate::status::{self, LoadingNodes, StatusBar};
use crate::text::{Align, Paragraph, TextEngine};
use crate::theme::{
    home_margin, margin, Space, Styles, CARD, INK, INK_2, INK_3, INK_MID, PAPER, RULE,
};
use crate::theme_render::{
    framed_cover, keeps_native_targets, native_control, native_controls, PageTheme,
};
use crate::theme_v2::LibraryCard;
use crate::tree::{
    pages, ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Refresh, Tree,
    Widget,
};
use crate::widgets::{series_number, Cover, CoverMark, CoverSyncState, GrayImage};
use aristotle_i18n::{tf, tr, trn, Msg, Plural};

/// Reading state of a book, as the library index keeps it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Unread,
    Reading,
    Finished,
}

/// Origin channel of a book in the library.
///
/// Extensible for future cloud channels (e.g. WebDAV / Jianguoyun). Used both
/// for the cover badge and for channel-isolated cloud sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BookSource {
    /// Downloaded from the primary Moyue Cloud library.
    Moyue,
    /// Side-loaded over USB or Wi-Fi transfer.
    #[default]
    Local,
    /// Downloaded from Readest cloud.
    Readest,
    /// Downloaded from WeRead.
    WeRead,
    /// Downloaded from Nutstore (Jianguoyun) over WebDAV.
    Jianguoyun,
}

impl BookSource {
    /// Short localized badge shown on the book cover and list metadata.
    pub fn label(self) -> &'static str {
        tr(match self {
            BookSource::Moyue => return super::moyue::name(),
            BookSource::Local => Msg::LibrarySourceLocal,
            BookSource::Readest => Msg::LibrarySourceReadest,
            BookSource::WeRead => Msg::LibrarySourceWeread,
            BookSource::Jianguoyun => Msg::LibrarySourceJianguoyun,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Book {
    pub title: String,
    pub author: String,
    pub format: String,
    /// 0.0 is the start, 1.0 the end.
    pub progress: f32,
    pub status: Status,
    /// Where the reader is, in words: a chapter title or a printed page
    /// ("Page 4 of 180"). Shown on the "continue reading" card; may be empty.
    pub chapter: String,
    /// Reading time left, when known.
    pub minutes_left: Option<u32>,
    /// The cover thumbnail, if the book has one and photo covers are on.
    pub cover: Option<GrayImage>,
    /// Series and shelf, for the typographic card and the list.
    pub series: Option<(String, f32)>,
    /// The folder the book lies in (relative to `documents/`), if any.
    pub folder: Option<String>,
    /// Origin channel of this book (Local / Readest / WeRead).
    pub source: BookSource,
    /// Whether the book file is on the reader's cloud; drawn as a small
    /// icon on the cover in the 3-column shelf.
    pub sync: CoverSyncState,
    /// True when the book is listed by Moyue Cloud but its file is not on
    /// the device yet: tapping the card downloads it and then opens it.
    pub cloud_only: bool,
}

impl Book {
    pub fn new(title: &str, author: &str, progress: f32) -> Self {
        let status = if progress >= 1.0 {
            Status::Finished
        } else if progress > 0.0 {
            Status::Reading
        } else {
            Status::Unread
        };
        Self {
            title: title.into(),
            author: author.into(),
            format: "EPUB".into(),
            progress,
            status,
            chapter: String::new(),
            minutes_left: None,
            cover: None,
            series: None,
            folder: None,
            source: BookSource::Local,
            sync: CoverSyncState::Unsaved,
            cloud_only: false,
        }
    }

    pub fn with_source(mut self, source: BookSource) -> Self {
        self.source = source;
        self
    }

    pub fn with_sync(mut self, sync: CoverSyncState) -> Self {
        self.sync = sync;
        self.cloud_only = sync == CoverSyncState::CloudOnly;
        self
    }

    /// Marks a book that Moyue Cloud lists and the device does not hold yet.
    /// Such a book always belongs to the cloud, so its source says so.
    pub fn with_cloud_only(mut self) -> Self {
        self.cloud_only = true;
        self.sync = CoverSyncState::CloudOnly;
        self.source = BookSource::Moyue;
        self
    }

    /// The unified storage provenance label for this book:
    /// - `本地` (Local only)
    /// - `云端` (Cloud only, not downloaded)
    /// - `本地+云端` (Local + Cloud synced)
    /// - `同步中` (Pending upload)
    pub fn storage_state_label(&self) -> &'static str {
        if self.cloud_only || self.sync == CoverSyncState::CloudOnly {
            super::moyue::text("云端", "Cloud")
        } else {
            match self.sync {
                CoverSyncState::Synced => super::moyue::text("本地+云端", "Local + Cloud"),
                CoverSyncState::Pending => self.sync.label(),
                CoverSyncState::CloudOnly => super::moyue::text("云端", "Cloud"),
                CoverSyncState::Unsaved => super::moyue::text("本地", "Local"),
            }
        }
    }

    /// The cloud state in words, for the list rows; empty when the book was
    /// never compared with the cloud (where `source.label()` already says "本地").
    pub fn cloud_state_label(&self) -> Option<&'static str> {
        (self.sync != CoverSyncState::Unsaved).then(|| self.storage_state_label())
    }

    pub fn with_format(mut self, format: &str) -> Self {
        self.format = format.into();
        self
    }

    pub fn in_folder(mut self, folder: &str) -> Self {
        self.folder = Some(folder.into());
        self
    }

    pub fn in_series(mut self, name: &str, index: f32) -> Self {
        self.series = Some((name.into(), index));
        self
    }

    /// What the typographic card shows: the series, else the folder,
    /// decides the binding.
    pub fn mark(&self) -> CoverMark {
        CoverMark {
            group: self
                .series
                .as_ref()
                .map(|(s, _)| s.clone())
                .or_else(|| self.folder.clone()),
            series_index: self.series.as_ref().map(|(_, i)| *i),
        }
    }
}

/// A plausible library of public-domain books, most recently opened first:
/// author folders and topic folders, one series.
pub fn sample_books() -> Vec<Book> {
    let mut lalka = Book::new("Lalka", "Bolesław Prus", 0.43).in_folder("Prus, Bolesław");
    lalka.chapter = "Rozdział VII · Idylla".into();
    lalka.minutes_left = Some(742);
    vec![
        lalka,
        Book::new("紅樓夢", "曹雪芹", 0.42).in_folder("中國小說"),
        Book::new("Pan Tadeusz", "Adam Mickiewicz", 0.02).in_folder("Mickiewicz, Adam"),
        Book::new("Duma i uprzedzenie", "Jane Austen", 0.01).in_folder("Powieści"),
        Book::new("Państwo", "Platon", 0.61).in_folder("Platon"),
        Book::new("Dziady", "Adam Mickiewicz", 0.0).in_folder("Mickiewicz, Adam"),
        Book::new("Obrona Sokratesa", "Platon", 1.0).in_folder("Platon"),
        Book::new("Ogniem i mieczem", "Henryk Sienkiewicz", 0.88)
            .in_series("Trylogia", 1.0)
            .in_folder("Sienkiewicz, Henryk"),
        Book::new("Potop", "Henryk Sienkiewicz", 0.0)
            .in_series("Trylogia", 2.0)
            .in_folder("Sienkiewicz, Henryk"),
        Book::new("Rozmyślania", "Marek Aureliusz", 0.0).in_folder("Filozofia"),
        Book::new("Fedon", "Platon", 0.18).in_folder("Platon"),
        Book::new("Moby Dick", "Herman Melville", 0.0),
    ]
}

/// The home screen's views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Books,
    Shelves,
    Folders,
    Series,
    Cloud,
}

impl View {
    pub const ALL: [View; 5] = [
        View::Books,
        View::Shelves,
        View::Folders,
        View::Series,
        View::Cloud,
    ];

    pub fn label(self) -> &'static str {
        match self {
            View::Books => tr(Msg::LibraryViewBooks),
            View::Shelves => tr(Msg::LibraryViewShelves),
            View::Folders => tr(Msg::LibraryViewFolders),
            View::Series => tr(Msg::LibraryViewSeries),
            View::Cloud => super::moyue::text("墨阅云", "Cloud"),
        }
    }
}

/// The shelves of the books view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Reading,
    New,
    Finished,
}

impl Filter {
    pub const ALL: [Filter; 4] = [Filter::All, Filter::Reading, Filter::New, Filter::Finished];

    pub fn label(self) -> &'static str {
        tr(match self {
            Filter::All => Msg::LibraryFilterAll,
            Filter::Reading => Msg::LibraryFilterReading,
            Filter::New => Msg::LibraryFilterNew,
            Filter::Finished => Msg::LibraryFilterFinished,
        })
    }

    pub fn accepts(self, b: &Book) -> bool {
        match self {
            Filter::All => true,
            Filter::Reading => b.status == Status::Reading,
            Filter::New => b.status == Status::Unread,
            Filter::Finished => b.status == Status::Finished,
        }
    }
}

/// The scope of the unified shelf: the merged Moyue Library (local books
/// first, then cloud-only books when signed in) or only the books whose files
/// are already on the device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryLens {
    /// Unified Moyue Library: local books first, cloud-only books after.
    #[default]
    All,
    /// Only the books whose file is stored on the device.
    Downloaded,
}

impl LibraryLens {
    pub const ALL: [LibraryLens; 2] = [LibraryLens::All, LibraryLens::Downloaded];

    pub fn label(self) -> &'static str {
        match self {
            LibraryLens::All => super::moyue::text("墨阅书库", "Moyue Library"),
            LibraryLens::Downloaded => super::moyue::text("已下载", "Downloaded"),
        }
    }

    /// Whether `b` belongs to this lens.
    pub fn accepts(self, b: &Book) -> bool {
        match self {
            LibraryLens::All => true,
            LibraryLens::Downloaded => !b.cloud_only,
        }
    }
}

/// How books are pictured in lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoverMode {
    /// Text only: the calmest list, and the default.
    #[default]
    None,
    /// Typographic cards.
    Cards,
    /// The books' own covers where they have one, cards otherwise.
    Photos,
}

impl CoverMode {
    pub const ALL: [CoverMode; 3] = [CoverMode::None, CoverMode::Cards, CoverMode::Photos];

    pub fn label(self) -> &'static str {
        tr(match self {
            CoverMode::None => Msg::CoversNone,
            CoverMode::Cards => Msg::CoversCards,
            CoverMode::Photos => Msg::CoversPhotos,
        })
    }
}

/// The display layout of the library screen: list or 3x2 grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryLayout {
    /// Vertical list with one row per book/shelf.
    #[default]
    List,
    /// 3 columns x 2 rows cover grid.
    Grid,
}

impl LibraryLayout {
    pub fn toggle(self) -> Self {
        match self {
            LibraryLayout::List => LibraryLayout::Grid,
            LibraryLayout::Grid => LibraryLayout::List,
        }
    }
}

/// One line of a list.
#[derive(Clone, Debug)]
pub enum Item {
    Book(Book),
    Folder {
        name: String,
        books: usize,
        reading: usize,
    },
    Series {
        name: String,
        books: usize,
        finished: usize,
    },
    Shelf {
        id: String,
        name: String,
        books: usize,
        reading: usize,
    },
}

/// Where the list is: the home screen with its views, or one shelf.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place<'a> {
    Home { view: View, filter: Filter },
    Folder { name: &'a str },
    Series { name: &'a str },
    Shelf { id: &'a str, name: &'a str },
}

pub mod action {
    use crate::tree::ActionId;
    pub const RESUME: ActionId = 1;
    pub const SEARCH: ActionId = 3;
    pub const SORT: ActionId = 4;
    pub const PREV_PAGE: ActionId = 5;
    pub const NEXT_PAGE: ActionId = 6;
    /// Open the jump-to-page dialog.
    pub const JUMP: ActionId = 7;
    /// Up from a folder or series shelf.
    pub const BACK: ActionId = 8;
    /// Switch between list and grid view.
    pub const TOGGLE_LAYOUT: ActionId = 9;
    /// `FILTER + i` selects `Filter::ALL[i]`.
    pub const FILTER: ActionId = 10;
    /// `VIEW + i` selects `View::ALL[i]`.
    pub const VIEW: ActionId = 20;

    /// Jump dialog: jump to first page.
    pub const JUMP_FIRST: ActionId = 30;
    /// Jump dialog: step back 5 pages.
    pub const JUMP_MINUS_5: ActionId = 31;
    /// Jump dialog: step back 1 page.
    pub const JUMP_MINUS_1: ActionId = 32;
    /// Jump dialog: step forward 1 page.
    pub const JUMP_PLUS_1: ActionId = 33;
    /// Jump dialog: step forward 5 pages.
    pub const JUMP_PLUS_5: ActionId = 34;
    /// Jump dialog: jump to last page.
    pub const JUMP_LAST: ActionId = 35;
    /// Jump dialog: confirm jump.
    pub const JUMP_GO: ActionId = 36;
    /// Jump dialog: cancel and close.
    pub const JUMP_CANCEL: ActionId = 37;

    /// Wi-Fi transfer button
    pub const WIFI_TRANSFER: ActionId = 40;
    /// Cloud library segment
    pub const CLOUD_LIBRARY: ActionId = 41;
    /// The primary Moyue Cloud shelf.
    pub const MOYUE_LIBRARY: ActionId = 69_900;
    /// Upload all books in the local index, independent of the active filter.
    pub const MOYUE_SYNC_ALL: ActionId = 69_901;
    /// Upload one book on the current page.
    pub const MOYUE_SYNC_BOOK: ActionId = 74_000;
    /// Scan button
    pub const SCAN: ActionId = 42;
    /// WeRead library segment
    pub const WEREAD_LIBRARY: ActionId = 43;
    /// Nutstore (Jianguoyun) library segment
    pub const JIANGUOYUN_LIBRARY: ActionId = 44;
    /// Open the A–Z / `#` alphabet index overlay.
    pub const ALPHA_OPEN: ActionId = 45;
    /// Close the A–Z / `#` alphabet index overlay without changing the filter.
    pub const ALPHA_CLOSE: ActionId = 46;
    /// Clear the active A–Z / `#` letter filter.
    pub const ALPHA_ALL: ActionId = 47;
    /// Create a new custom shelf.
    pub const SHELF_CREATE: ActionId = 48;
    /// Rename the currently open custom shelf.
    pub const SHELF_RENAME: ActionId = 49;
    /// Open the delete-shelf confirmation dialog.
    pub const SHELF_DELETE: ActionId = 50;
    /// Confirm deleting the currently open custom shelf (grouping only).
    pub const SHELF_DELETE_CONFIRM: ActionId = 51;
    /// Cancel deleting the custom shelf.
    pub const SHELF_DELETE_CANCEL: ActionId = 52;
    /// Open the batch book manager for the currently open custom shelf.
    pub const SHELF_MANAGE_BOOKS: ActionId = 53;
    /// Back out of the shelf name editor screen.
    pub const SHELF_NAME_BACK: ActionId = 54;
    /// Back out of the batch book manager screen without saving.
    pub const SHELF_BOOKS_BACK: ActionId = 55;
    /// Save the batch book selection for the custom shelf.
    pub const SHELF_BOOKS_SAVE: ActionId = 56;
    /// Previous page in the batch book manager.
    pub const SHELF_BOOKS_PREV: ActionId = 57;
    /// Next page in the batch book manager.
    pub const SHELF_BOOKS_NEXT: ActionId = 58;
    /// Open the unified Download Manager screen.
    pub const DOWNLOADS: ActionId = 59;
    /// `ALPHA_BASE + i` selects `ALPHA_BUCKETS[i]` (`0..27`).
    pub const ALPHA_BASE: ActionId = 60;

    /// `LENS + i` selects `LibraryLens::ALL[i]`: the unified shelf's scope.
    /// The three ids sit clear of the filter's, the view's, the jump
    /// dialog's, the alphabet's and the status bar's.
    pub const LENS: ActionId = 15;

    /// Bounded number of page-relative row action slots (`0..PAGE_ACTION_SLOTS`).
    ///
    /// Every rendered page (list or grid) fits far fewer than 64 items, so
    /// mapping row `r_idx` to `r_idx % PAGE_ACTION_SLOTS` keeps `ITEM`,
    /// `ITEM_MORE`, and `SHELF_BOOKS_TOGGLE_BASE` strictly disjoint regardless
    /// of total library size (even with >50k books).
    pub const PAGE_ACTION_SLOTS: ActionId = 64;
    /// `ITEM + slot` opens the visible row bound to `slot`.
    pub const ITEM: ActionId = 100;
    /// `ITEM_MORE + slot` opens actions for the visible book row bound to `slot`.
    pub const ITEM_MORE: ActionId = 50_000;
    /// `SHELF_BOOKS_TOGGLE_BASE + slot` toggles the visible book row in the batch picker.
    pub const SHELF_BOOKS_TOGGLE_BASE: ActionId = 60_000;
}

/// Which cell of the "Local / Cloud" segmented control is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    /// The primary Moyue Cloud shelf.
    Moyue,
    Local,
    Cloud,
    Weread,
    Jianguoyun,
    /// The Cloud BookSource shelf.
    BookSource,
    /// The Z-Library shelf.
    ZLibrary,
}

/// Which cloud channels the library's segmented control shows.
///
/// The local cell is always visible. Cloud cells follow the reader settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChannelVisibility {
    /// The Readest cloud library.
    pub readest: bool,
    /// The WeRead library.
    pub weread: bool,
    /// The Nutstore (Jianguoyun) library.
    pub jianguoyun: bool,
}

thread_local! {
    static MOYUE_VISIBLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BOOKSOURCE_VISIBLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ZLIBRARY_VISIBLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Show the primary cloud channel while building app shelves.
pub fn with_moyue_channel<T>(render: impl FnOnce() -> T) -> T {
    with_channel_visibility(&MOYUE_VISIBLE, true, render)
}

/// Apply the BookSource preference while the app builds its shared shelf chrome.
/// Legacy channel and preview models can continue to use their three-field literals.
pub fn with_booksource_channel<T>(visible: bool, render: impl FnOnce() -> T) -> T {
    with_channel_visibility(&BOOKSOURCE_VISIBLE, visible, render)
}

/// Apply the Z-Library preference while building shared shelf chrome.
pub fn with_zlibrary_channel<T>(visible: bool, render: impl FnOnce() -> T) -> T {
    with_channel_visibility(&ZLIBRARY_VISIBLE, visible, render)
}

fn with_channel_visibility<T>(
    channel: &'static std::thread::LocalKey<std::cell::Cell<bool>>,
    visible: bool,
    render: impl FnOnce() -> T,
) -> T {
    channel.with(|value| {
        struct Restore<'a>(&'a std::cell::Cell<bool>, bool);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _restore = Restore(value, value.replace(visible));
        render()
    })
}

impl ChannelVisibility {
    /// Whether the app presents Moyue Cloud as its primary source.
    pub fn moyue(self) -> bool {
        MOYUE_VISIBLE.get()
    }

    /// Whether the app enabled Cloud BookSource for this shelf.
    pub fn booksource(self) -> bool {
        BOOKSOURCE_VISIBLE.get()
    }

    /// Whether the app enabled Z-Library for this shelf.
    pub fn zlibrary(self) -> bool {
        ZLIBRARY_VISIBLE.get()
    }

    /// How many cloud channels are on.
    pub fn count(self) -> usize {
        usize::from(self.readest)
            + usize::from(self.weread)
            + usize::from(self.jianguoyun)
            + usize::from(self.booksource())
            + usize::from(self.zlibrary())
    }

    /// The visibility of the two channels the older call sites know about.
    pub fn readest_and_weread(readest: bool, weread: bool) -> Self {
        Self {
            readest,
            weread,
            jianguoyun: false,
        }
    }
}

/// The side margins of a list shelf, and the gap above its first page: the
/// local list and the cloud shelf share them, so their cards line up with the
/// page header and leave the same gap below the filter chips.
pub fn list_insets() -> Insets {
    Insets::new(28, home_margin(), 0, home_margin())
}

/// One cell of the "Local / Cloud" segmented control: the chosen cell is
/// black with white bold text and takes no action.
///
/// Compact rows use a smaller face and keep every cell on one line.
fn segment_cell(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    chosen: bool,
    id: Option<ActionId>,
    compact: bool,
) -> NodeId {
    let style = if compact {
        if chosen {
            s.font_xs().bold().gray(PAPER)
        } else {
            s.font_xs().gray(INK)
        }
    } else if chosen {
        s.font_sm().bold().gray(PAPER)
    } else {
        s.font_sm().gray(INK)
    };
    let mut para = Paragraph::plain(label, style, Align::Left);
    para.style.max_lines = Some(1);
    let label = t.text(para);
    let (cell, content) = if compact {
        (
            Node::new(Kind::MinSize(Size::new(64, 0))),
            t.pad(Insets::vh(0, 2), label),
        )
    } else {
        (Node::column(0).flex(1), t.align(0.5, 0.5, label))
    };
    let mut cell = cell.border(0, 0, 18);
    if chosen {
        cell = cell.bg(INK);
    }
    if let Some(id) = id {
        cell = cell.action(id).feedback(Feedback::Invert);
    }
    t.add(cell, [content])
}

/// The local cell's label. The compact row has no room for the word
/// "books", so it drops it and keeps the count.
pub fn segment_local_label(local_books_count: usize, compact: bool) -> String {
    if compact {
        tf!(Msg::LibrarySegmentLocalCompact, count = local_books_count)
    } else {
        tf!(Msg::LibrarySegmentLocal, count = local_books_count)
    }
}

/// The "Local / Cloud" segmented control: the same cells, of the same size,
/// in the same place on the local shelf, the cloud shelf and the empty-library
/// guide. `local` and `cloud` are the actions their cells carry; the chosen
/// cell carries none.
pub fn segment_control(
    t: &mut Tree,
    s: &Styles,
    local_books_count: usize,
    selected: Segment,
    local: Option<ActionId>,
    cloud: Option<ActionId>,
) -> NodeId {
    let local_str = tf!(Msg::LibrarySegmentLocal, count = local_books_count);
    let cloud_str = tr(Msg::LibrarySegmentCloud);
    let local = segment_cell(t, s, &local_str, selected == Segment::Local, local, false);
    let cloud = segment_cell(t, s, cloud_str, selected == Segment::Cloud, cloud, false);
    let row = t.add(Node::row(6).cross(Cross::Stretch), [local, cloud]);
    let inner = t.pad(Insets::all(6), row);
    t.add(Node::column(0).bg(CARD).border(0, 0, 24), [inner])
}

/// The three cells of the library's segmented control: Local, Cloud and
/// WeRead. `selected` takes no action; the others get the action their cell
/// carries.
pub fn segment_control_three(
    t: &mut Tree,
    s: &Styles,
    local_books_count: usize,
    selected: Segment,
    local: Option<ActionId>,
    cloud: Option<ActionId>,
    weread: Option<ActionId>,
) -> NodeId {
    segment_control_for(
        t,
        s,
        local_books_count,
        selected,
        local,
        cloud,
        weread,
        true,
        true,
    )
}

/// Dynamic segmented control showing Local plus whichever cloud libraries are
/// enabled in Settings (`show_cloud`, `show_weread`).
#[allow(clippy::too_many_arguments)]
pub fn segment_control_for(
    t: &mut Tree,
    s: &Styles,
    local_books_count: usize,
    selected: Segment,
    local: Option<ActionId>,
    cloud: Option<ActionId>,
    weread: Option<ActionId>,
    show_cloud: bool,
    show_weread: bool,
) -> NodeId {
    segment_control_channels(
        t,
        s,
        local_books_count,
        selected,
        local,
        cloud,
        weread,
        None,
        ChannelVisibility::readest_and_weread(show_cloud, show_weread),
    )
}

/// The library's segmented control with every channel Settings turns on:
/// Local, plus Readest, WeRead, Nutstore, Cloud BookSource and Z-Library.
///
/// Four or more channels use a compact font. Denser rows size cells by their
/// labels, and the six-cell row leaves off the local count to fit the labels.
#[allow(clippy::too_many_arguments)]
pub fn segment_control_channels(
    t: &mut Tree,
    s: &Styles,
    local_books_count: usize,
    selected: Segment,
    local: Option<ActionId>,
    readest: Option<ActionId>,
    weread: Option<ActionId>,
    jianguoyun: Option<ActionId>,
    channels: ChannelVisibility,
) -> NodeId {
    let mut cells: Vec<(Segment, String, Option<ActionId>)> = Vec::new();
    let moyue_unified = MOYUE_VISIBLE.get();
    if moyue_unified {
        let is_selected = selected == Segment::Local || selected == Segment::Moyue;
        cells.push((
            Segment::Local,
            super::moyue::text("墨阅书库", "Moyue Library").into(),
            (!is_selected).then_some(local).flatten(),
        ));
    } else {
        if selected == Segment::Moyue {
            cells.push((Segment::Moyue, super::moyue::name().into(), None));
        }
        cells.push((Segment::Local, String::new(), local));
    }
    if channels.readest {
        cells.push((
            Segment::Cloud,
            tr(Msg::LibrarySegmentCloud).to_string(),
            readest,
        ));
    }
    if channels.weread {
        cells.push((
            Segment::Weread,
            tr(Msg::LibrarySegmentWeread).to_string(),
            weread,
        ));
    }
    if channels.jianguoyun {
        cells.push((
            Segment::Jianguoyun,
            tr(Msg::LibrarySegmentJianguoyun).to_string(),
            jianguoyun,
        ));
    }
    if channels.booksource() || selected == Segment::BookSource {
        cells.push((
            Segment::BookSource,
            tr(Msg::BooksourceChannel).to_string(),
            (selected != Segment::BookSource).then_some(super::booksource_shelf::action::CHANNEL),
        ));
    }
    if channels.zlibrary() || selected == Segment::ZLibrary {
        cells.push((
            Segment::ZLibrary,
            tr(Msg::ZlibraryTitle).to_string(),
            (selected != Segment::ZLibrary).then_some(super::zlibrary::action::CHANNEL),
        ));
    }
    let compact = cells.len() > 3;
    let local_label = if cells.len() >= 6 {
        BookSource::Local.label().to_string()
    } else {
        segment_local_label(local_books_count, compact)
    };
    let cells = cells
        .into_iter()
        .map(|(segment, label, id)| {
            let chosen = if moyue_unified && segment == Segment::Local {
                selected == Segment::Local || selected == Segment::Moyue
            } else {
                segment == selected
            };
            let label = match segment {
                Segment::Local if !moyue_unified => local_label.clone(),
                Segment::Cloud if compact => BookSource::Readest.label().to_string(),
                _ => label,
            };
            (label, chosen, id)
        })
        .collect();
    segment_row(t, s, cells)
}

/// The segment of the unified shelf: `墨阅书库`, then the external channels
/// Settings turns on.
///
/// `墨阅书库` merges the local shelf and Moyue Cloud into one unified library
/// (local books first, cloud-only books after); the `已下载` filter lives in
/// the shelf's filter chips row rather than the top source bar.
pub fn segment_control_scope(
    t: &mut Tree,
    s: &Styles,
    _lens: LibraryLens,
    readest: Option<ActionId>,
    weread: Option<ActionId>,
    jianguoyun: Option<ActionId>,
    channels: ChannelVisibility,
) -> NodeId {
    let mut cells: Vec<(Segment, String, Option<ActionId>)> = Vec::new();
    cells.push((Segment::Moyue, LibraryLens::All.label().to_string(), None));
    if channels.readest {
        cells.push((
            Segment::Cloud,
            tr(Msg::LibrarySegmentCloud).to_string(),
            readest,
        ));
    }
    if channels.weread {
        cells.push((
            Segment::Weread,
            tr(Msg::LibrarySegmentWeread).to_string(),
            weread,
        ));
    }
    if channels.jianguoyun {
        cells.push((
            Segment::Jianguoyun,
            tr(Msg::LibrarySegmentJianguoyun).to_string(),
            jianguoyun,
        ));
    }
    if channels.booksource() {
        cells.push((
            Segment::BookSource,
            tr(Msg::BooksourceChannel).to_string(),
            Some(super::booksource_shelf::action::CHANNEL),
        ));
    }
    if channels.zlibrary() {
        cells.push((
            Segment::ZLibrary,
            tr(Msg::ZlibraryTitle).to_string(),
            Some(super::zlibrary::action::CHANNEL),
        ));
    }
    let compact = cells.len() > 3;
    let cells = cells
        .into_iter()
        .map(|(segment, label, id)| {
            let label = match segment {
                Segment::Cloud if compact => BookSource::Readest.label().to_string(),
                _ => label,
            };
            (label, segment == Segment::Moyue, id)
        })
        .collect();
    segment_row(t, s, cells)
}

/// Draws the cells of a segmented control: equal cells in a rounded frame,
/// the chosen one inverted. Four or more cells use the compact font and share
/// the row between spacers.
fn segment_row(t: &mut Tree, s: &Styles, cells: Vec<(String, bool, Option<ActionId>)>) -> NodeId {
    let compact = cells.len() > 3;
    let mut nodes = Vec::new();
    if compact {
        nodes.push(t.spacer(1));
    }
    for (label, chosen, id) in cells {
        nodes.push(segment_cell(t, s, &label, chosen, id, compact));
        if compact {
            nodes.push(t.spacer(1));
        }
    }
    let gap = if compact { 0 } else { 6 };
    let row = t.add(Node::row(gap).cross(Cross::Stretch), nodes);
    let inner = t.pad(Insets::all(6), row);
    t.add(Node::column(0).bg(CARD).border(0, 0, 24), [inner])
}

/// The status line: the clock and the battery.
pub use crate::status::{StatusLine, STATUS_H};

/// The status line node, and the loading area of its middle (hidden; write
/// what loads into it with `status::set_loading`, see
/// `docs/ui-framework.md`, "Transitions").
pub fn status_line(t: &mut Tree, s: &Styles, line: &StatusLine) -> StatusBar {
    status::status_bar(t, &s.font_xs(), line, status::Left::TimeAndSlogan)
}

/// A horizontal rounded progress bar with a background track and solid black fill.
#[derive(Clone, Copy, Debug)]
pub struct RoundedBar {
    pub value: f32,
    pub height: i32,
    pub track_gray: u8,
}

impl Widget for RoundedBar {
    fn measure(&mut self, c: Constraints, _text: &mut TextEngine) -> Size {
        c.constrain(Size::new(c.max.w, self.height))
    }

    fn paint(&self, r: Rect, cx: &mut PaintCx) {
        let radius = (r.h as f32) / 2.0;
        cx.painter.fill_round_rect(r, radius, self.track_gray);
        let fill_w = ((r.w as f32) * self.value.clamp(0.0, 1.0)).round() as i32;
        if fill_w > 0 {
            let fill_radius = radius.min(fill_w as f32 / 2.0);
            let fill_r = Rect::new(r.x, r.y, fill_w, r.h);
            cx.painter.fill_round_rect(fill_r, fill_radius, INK);
        }
    }
}

/// Everything a library screen shows.
pub struct Shelf<'a> {
    pub place: Place<'a>,
    /// The book to continue, shown large on the home screen.
    pub hero: Option<&'a Book>,
    /// The list; `action::ITEM + i` opens `items[i]`. In the books view
    /// the screen applies the filter itself.
    pub items: &'a [Item],
    /// Name of the current sort order, shown on the sort button; empty
    /// hides the button (a series keeps its own order).
    pub sort: &'a str,
    pub status: StatusLine<'a>,
    pub covers: CoverMode,
    pub layout: LibraryLayout,
    /// Total count of local books (for the segmented control "本地 · 128 本")
    pub local_books_count: usize,
}

/// Optional filters and controls layered onto the local library screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LibraryOptions<'a> {
    /// The status of the most recent manual Moyue upload.
    pub moyue_message: Option<&'a str>,
    /// Active A–Z / `#` letter filter, if any.
    pub alpha_filter: Option<char>,
    /// The scope chosen in the unified shelf's filter row.
    pub lens: LibraryLens,
}

/// Handles to the nodes the library updates in place.
pub struct Library {
    pub list: NodeId,
    pub pager_label: NodeId,
    pub prev: NodeId,
    pub next: NodeId,
    /// The screen title. Holding it quits the app on the device.
    pub title: NodeId,
    /// The loading area in the middle of the status line, hidden.
    pub loading: LoadingNodes,
    /// Node of each list row, for tests and the preview.
    pub rows: Vec<NodeId>,
    /// Item indices and cover widgets, for loading only the visible page.
    pub cover_nodes: Vec<(usize, NodeId)>,
    /// Jump dialog overlay root.
    pub jump_overlay: NodeId,
    /// The page label inside the jump dialog.
    pub jump_label: NodeId,
    /// Currently selected target page in the jump dialog (1-indexed).
    pub jump_target: usize,
    /// Whether the jump dialog is open.
    pub jump_open: bool,
    /// A–Z / `#` alphabet index overlay root.
    pub alpha_overlay: NodeId,
    /// Whether the alphabet index overlay is open.
    pub alpha_open: bool,
    /// Delete-shelf confirmation overlay (only built inside `Place::Shelf`).
    pub delete_shelf_overlay: Option<NodeId>,
    /// Whether the delete-shelf confirmation overlay is open.
    pub delete_shelf_open: bool,
    /// Original index into `Shelf::items` for each built row in `self.rows`.
    row_targets: Vec<usize>,
    /// `(slot, original_item_index)` pairs currently visible on the active page.
    visible_slots: std::cell::RefCell<Vec<(usize, usize)>>,
}

/// How long a book row must be held to open the book's actions: the same
/// hold as the reader's long press.
pub const LONG_PRESS_MS: u32 = 500;

/// Touch-down feedback for a book row or the book to continue. Inverting
/// is the clearest signal and suits text and typographic cards (a card
/// simply shows its inverse binding), but it would turn a cover photo into
/// a negative; with photos the row gets a heavy frame instead.
fn press_feedback(covers: CoverMode) -> Feedback {
    if covers == CoverMode::Photos {
        Feedback::Outline
    } else {
        Feedback::Invert
    }
}

/// "Page 2 of 5": the pager and reader position label.
pub fn page_of(page: usize, count: usize) -> String {
    tf!(Msg::LibraryPagerPageOf, page = page, count = count)
}

/// "3 books".
pub fn books_label(n: usize) -> String {
    trn(Plural::LibraryBooks, n)
}

impl Library {
    /// The prototype entry point: all books in the books view, with a sample clock and battery.
    pub fn build(
        text: &mut TextEngine,
        s: &Styles,
        books: &[Book],
        filter: Filter,
    ) -> (Tree, Self) {
        let items: Vec<Item> = books.iter().cloned().map(Item::Book).collect();
        let shelf = Shelf {
            place: Place::Home {
                view: View::Books,
                filter,
            },
            hero: None,
            items: &items,
            sort: tr(Msg::LibrarySortRecent),
            status: StatusLine {
                clock: "21:38",
                battery: Some(0.82),
                charging: false,
            },
            covers: CoverMode::Cards,
            layout: LibraryLayout::List,
            local_books_count: books.len(),
        };
        Self::build_shelf(text, s, &shelf)
    }

    /// Builds the library tree for `shelf`.
    pub fn build_shelf(text: &mut TextEngine, s: &Styles, shelf: &Shelf) -> (Tree, Self) {
        Self::build_shelf_for_width(text, s, shelf, s.density.px(crate::geom::SCREEN_WIDTH))
    }

    /// Wraps shelf filters to keep their labels visible at the supplied width.
    pub fn build_shelf_for_width(
        text: &mut TextEngine,
        s: &Styles,
        shelf: &Shelf,
        width: i32,
    ) -> (Tree, Self) {
        Self::build_shelf_for_size(
            text,
            s,
            shelf,
            Size::new(width, s.density.px(crate::geom::SCREEN_HEIGHT)),
        )
    }

    /// Builds a shelf using the panel's native dimensions and density.
    pub fn build_shelf_for_size(
        text: &mut TextEngine,
        s: &Styles,
        shelf: &Shelf,
        size: Size,
    ) -> (Tree, Self) {
        Self::build_shelf_with_sources(text, s, shelf, size, true, true)
    }

    /// Builds a shelf using the panel's native dimensions, showing only the
    /// enabled cloud channels (`show_cloud` for Readest, `show_weread` for WeRead).
    pub fn build_shelf_with_sources(
        text: &mut TextEngine,
        s: &Styles,
        shelf: &Shelf,
        size: Size,
        show_cloud: bool,
        show_weread: bool,
    ) -> (Tree, Self) {
        Self::build_shelf_with_channels(
            text,
            s,
            shelf,
            size,
            ChannelVisibility::readest_and_weread(show_cloud, show_weread),
        )
    }

    /// Builds a shelf using the panel's native dimensions, showing the cloud
    /// channels Settings turns on: Readest, WeRead and Nutstore.
    pub fn build_shelf_with_channels(
        text: &mut TextEngine,
        s: &Styles,
        shelf: &Shelf,
        size: Size,
        channels: ChannelVisibility,
    ) -> (Tree, Self) {
        Self::build_shelf_with_options(text, s, shelf, size, channels, LibraryOptions::default())
    }

    /// Builds a shelf with optional A–Z / `#` filtering and custom-shelf controls.
    pub fn build_shelf_with_options(
        text: &mut TextEngine,
        s: &Styles,
        shelf: &Shelf,
        size: Size,
        channels: ChannelVisibility,
        options: LibraryOptions<'_>,
    ) -> (Tree, Self) {
        Self::build_shelf_with_theme(text, s, shelf, size, channels, options, None)
    }

    /// Builds the shelf with its optional page theme and current layout choice.
    pub fn build_shelf_with_theme(
        text: &mut TextEngine,
        s: &Styles,
        shelf: &Shelf,
        size: Size,
        channels: ChannelVisibility,
        options: LibraryOptions<'_>,
        theme: Option<(&PageTheme, Option<LibraryLayout>)>,
    ) -> (Tree, Self) {
        let card_template = theme.and_then(|(theme, _)| theme.page.library_card());
        let layout = card_template.map_or(shelf.layout, |card| {
            theme
                .and_then(|(_, layout)| layout)
                .unwrap_or(if card.columns() == 1 {
                    LibraryLayout::List
                } else {
                    LibraryLayout::Grid
                })
        });
        let width = (size.w as f32 * 300.0 / s.density.dpi() as f32).round() as i32;
        let spec = LibrarySpec::for_size(size, s.density);
        let landscape = size.w > size.h;
        let mut t = Tree::new();
        let bar = status_line(&mut t, s, &shelf.status);
        let status = t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar.root);
        let mut column = vec![status];
        // The reference-pixel height of the status bar; every other piece of
        // chrome the screen stacks reports its own height below.
        let mut chrome = GridChrome {
            above: crate::status::STATUS_H,
            below: crate::nav::HEIGHT + MIN_TARGET,
        };

        // Build the sort button only where it is attached, avoiding orphaned nodes.
        let build_sort_btn = |t: &mut Tree, compact: bool| {
            let style = if compact { s.font_xs() } else { s.font_link() };
            let sort_label = t.label(shelf.sort, style);
            let chevron = t.icon(Icon::ChevronDown, if compact { 24 } else { 28 }, INK);
            let g = t.gap(if compact { 4 } else { 8 }, 1);
            let sort_row = t.add(Node::row(0).cross(Cross::Center), [sort_label, g, chevron]);
            let sort = t.add(
                Node::row(0)
                    .cross(Cross::Center)
                    .action(action::SORT)
                    .feedback(Feedback::Invert),
                [sort_row],
            );
            t.fixed(None, Some(64), Some(sort))
        };

        let alpha_btn =
            super::search::build_alpha_button(&mut t, s, options.alpha_filter, action::ALPHA_OPEN);

        // Header: the title with actions, or back and the shelf's name.
        let title;
        let mut delete_shelf_overlay = None;
        match shelf.place {
            Place::Home { .. } => {
                let title_text = tr(Msg::LibraryTitle);
                let title_style = s.font_lg().bold().line_height(1.2).tracking(4.0);
                title = t.label(title_text, title_style);
                let toggle_icon = match layout {
                    LibraryLayout::List => Icon::Grid,
                    LibraryLayout::Grid => Icon::List,
                };
                let search_btn = icon_button(&mut t, Icon::Search, 44, action::SEARCH);
                let downloads_btn = icon_button(&mut t, Icon::Download, 44, action::DOWNLOADS);
                let wifi_btn = icon_button(&mut t, Icon::Upload, 44, action::WIFI_TRANSFER);
                let toggle = icon_button(&mut t, toggle_icon, 44, action::TOGGLE_LAYOUT);
                // The cloud upload sits in the header on the unified shelf, so
                // it costs no row of its own above the grid.
                let mut buttons_row = vec![alpha_btn];
                if MOYUE_VISIBLE.get() {
                    buttons_row.push(moyue_button(
                        &mut t,
                        s,
                        super::moyue::text("同步", "Sync"),
                        action::MOYUE_SYNC_ALL,
                    ));
                }
                buttons_row.extend([search_btn, downloads_btn, wifi_btn, toggle]);
                let buttons = t.add(Node::row(8).cross(Cross::Center), buttons_row);
                let fill = t.spacer(1);
                let header = t.add(Node::row(0).cross(Cross::Center), [title, fill, buttons]);
                let header_h = if layout == LibraryLayout::Grid {
                    spec.grid_header_h
                } else {
                    spec.header_h
                };
                let header = t.fixed(None, Some(header_h), Some(header));
                let header = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);
                column.push(header);
                chrome.above += header_h;

                // Segmented control: unified Moyue Library (or Local) + enabled
                // external sources (omitted when every external channel is
                // turned off in Settings).
                if channels.count() > 0 {
                    // The unified shelf's segment is its scope: 全部 / 墨阅云 /
                    // 已下载, then the enabled channels beside it.
                    let seg_box = if MOYUE_VISIBLE.get() {
                        segment_control_scope(
                            &mut t,
                            s,
                            options.lens,
                            channels.readest.then_some(action::CLOUD_LIBRARY),
                            channels.weread.then_some(action::WEREAD_LIBRARY),
                            channels.jianguoyun.then_some(action::JIANGUOYUN_LIBRARY),
                            channels,
                        )
                    } else {
                        segment_control_channels(
                            &mut t,
                            s,
                            shelf.local_books_count,
                            Segment::Local,
                            None,
                            channels.readest.then_some(action::CLOUD_LIBRARY),
                            channels.weread.then_some(action::WEREAD_LIBRARY),
                            channels.jianguoyun.then_some(action::JIANGUOYUN_LIBRARY),
                            channels,
                        )
                    };
                    let seg_box = t.fixed(None, Some(76), Some(seg_box));
                    let bottom_margin = if layout == LibraryLayout::Grid {
                        spec.segment_gap
                    } else {
                        spec.segment_gap + 4
                    };
                    let seg_control = t.pad(
                        Insets::new(0, home_margin(), bottom_margin, home_margin()),
                        seg_box,
                    );
                    column.push(seg_control);
                    chrome.above += SEGMENT_H + bottom_margin;
                }
                if MOYUE_VISIBLE.get() {
                    if let Some(message) = options.moyue_message {
                        let mut line =
                            Paragraph::plain(message, s.font_xs().gray(INK_2), Align::Right);
                        line.style.max_lines = Some(1);
                        let line = t.text(line);
                        column.push(t.pad(Insets::vh(0, home_margin()), line));
                        chrome.above += line_ref(s, &s.font_xs());
                    }
                }
            }
            Place::Folder { name } | Place::Series { name } | Place::Shelf { name, .. } => {
                let back = icon_button(&mut t, Icon::ArrowLeft, 44, action::BACK);
                let mut p = Paragraph::plain(name, s.headline(), Align::Left);
                p.style.max_lines = Some(2);
                title = t.text(p);
                let kind = tr(match shelf.place {
                    Place::Folder { .. } => Msg::LibraryFolder,
                    Place::Series { .. } => Msg::LibrarySeries,
                    Place::Shelf { .. } => Msg::LibraryShelf,
                    Place::Home { .. } => unreachable!(),
                });
                let count = shelf
                    .items
                    .iter()
                    .filter(|i| matches!(i, Item::Book(_)))
                    .count();
                let sub = t.label(&format!("{kind} · {}", books_label(count)), s.small());
                let words = t.add(Node::column(2).flex(1), [title, sub]);
                let g = t.gap(Space::XS, 1);
                let mut parts = vec![back, g, words, alpha_btn];
                if !shelf.sort.is_empty() {
                    parts.push(t.gap(Space::XS, 1));
                    parts.push(build_sort_btn(&mut t, false));
                }
                let toggle_icon = match layout {
                    LibraryLayout::List => Icon::Grid,
                    LibraryLayout::Grid => Icon::List,
                };
                let toggle = icon_button(&mut t, toggle_icon, 44, action::TOGGLE_LAYOUT);
                let g_toggle = t.gap(Space::XS, 1);
                parts.extend([g_toggle, toggle]);
                let header = t.add(Node::row(0).cross(Cross::Center), parts);
                let header = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);
                let g = t.gap(1, Space::S);
                let rule = t.rule(2, RULE);
                column.extend([header, g, rule]);
                // A shelf keeps its title to two lines; the rule and the gap
                // under it are fixed. Reserving the two lines keeps a grid
                // page whole even for a long shelf name.
                chrome.above +=
                    2 * line_ref(s, &s.headline()) + line_ref(s, &s.small()) + Space::S + 2;

                if let Place::Shelf { name, .. } = shelf.place {
                    let manage = shelf_action_pill(
                        &mut t,
                        s,
                        tr(Msg::LibraryShelfManageBooks),
                        action::SHELF_MANAGE_BOOKS,
                        true,
                    );
                    let rename = shelf_action_pill(
                        &mut t,
                        s,
                        tr(Msg::LibraryShelfRename),
                        action::SHELF_RENAME,
                        false,
                    );
                    let delete = shelf_action_pill(
                        &mut t,
                        s,
                        tr(Msg::LibraryShelfDelete),
                        action::SHELF_DELETE,
                        false,
                    );
                    let bar = t.add(Node::row(12).cross(Cross::Center), [manage, rename, delete]);
                    let bar = t.pad(Insets::new(16, home_margin(), 0, home_margin()), bar);
                    column.push(bar);
                    chrome.above += SHELF_ACTION_BAR_H;
                    delete_shelf_overlay = Some(build_delete_shelf_overlay(&mut t, s, name));
                }
            }
        }

        // Tabs row: Books / Shelves / Folders / Series + Scan + Sort.
        // Always stays on a single row of height `tabs_h` so grid layout keeps
        // its exact 3x2 vertical budget on 6-inch panels.
        if let Place::Home { view, .. } = shelf.place {
            let available = (width - 2 * home_margin()).max(1);
            let measure_px =
                |text: &mut TextEngine, label: &str, style: &crate::text::TextStyle| {
                    (text.measure(label, style) * 300.0 / s.density.dpi() as f32).ceil() as i32
                };
            let base_tabs_w: i32 = View::ALL
                .iter()
                .map(|v| {
                    let st = if *v == view {
                        s.font_base().bold()
                    } else {
                        s.font_base()
                    };
                    measure_px(text, v.label(), &st)
                })
                .sum();
            let scan_w = measure_px(text, tr(Msg::LibraryScan), &s.font_xs()) + 88;
            let sort_w = measure_px(text, shelf.sort, &s.font_link()) + 56;
            let tools_w = scan_w + sort_w + 24;

            let gap_count = View::ALL.len().saturating_sub(1) as i32;
            let compact_tabs = base_tabs_w + gap_count * 28 + tools_w + 32 > available;
            let sm_tabs_w: i32 = View::ALL
                .iter()
                .map(|v| {
                    let st = if *v == view {
                        s.font_sm().bold()
                    } else {
                        s.font_sm()
                    };
                    measure_px(text, v.label(), &st)
                })
                .sum();
            let ultra_compact =
                compact_tabs && (sm_tabs_w + gap_count * 18 + tools_w + 48 > available);
            let tab_gap = if ultra_compact {
                12
            } else if compact_tabs {
                18
            } else {
                28
            };
            let mut tab_nodes = Vec::new();
            for (i, v) in View::ALL.iter().enumerate() {
                let is_selected = *v == view;
                let action_id = action::VIEW + i as ActionId;
                let style = if ultra_compact {
                    if is_selected {
                        s.font_xs().bold().line_height(1.2)
                    } else {
                        s.font_xs().gray(INK_MID).line_height(1.2)
                    }
                } else if compact_tabs {
                    if is_selected {
                        s.font_sm().bold().line_height(1.2)
                    } else {
                        s.font_sm().gray(INK_MID).line_height(1.2)
                    }
                } else if is_selected {
                    s.font_base().bold().line_height(1.2)
                } else {
                    s.font_base().gray(INK_MID).line_height(1.2)
                };
                if is_selected {
                    let label = t.label(v.label(), style);
                    let line_w = if ultra_compact { 36 } else { 48 };
                    let line = t.add(Node::column(0).bg(INK).border(0, 0, 3), []);
                    let line = t.fixed(Some(line_w), Some(6), Some(line));
                    let col = t.add(Node::column(10).cross(Cross::Center), [label, line]);
                    let tab_btn = t.add(
                        Node::row(0)
                            .cross(Cross::Center)
                            .action(action_id)
                            .feedback(Feedback::Invert),
                        [col],
                    );
                    tab_nodes.push(tab_btn);
                } else {
                    let label = t.label(v.label(), style);
                    let padded = t.pad(Insets::new(0, 0, 16, 0), label);
                    let tab_btn = t.add(
                        Node::row(0)
                            .cross(Cross::Center)
                            .action(action_id)
                            .feedback(Feedback::Invert),
                        [padded],
                    );
                    tab_nodes.push(tab_btn);
                }
            }
            let tabs_left = t.add(Node::row(tab_gap).cross(Cross::End), tab_nodes);

            // Scan button
            let scan_icon = t.icon(Icon::Refresh, 28, INK);
            let scan_label = t.label(tr(Msg::LibraryScan), s.font_xs());
            let scan_inner = t.add(Node::row(6).cross(Cross::Center), [scan_icon, scan_label]);
            let scan_inner = t.pad(
                Insets::vh(0, if ultra_compact { 10 } else { 16 }),
                scan_inner,
            );
            let scan_btn = t.add(
                Node::row(0)
                    .bg(PAPER)
                    .border(2, INK, 20)
                    .cross(Cross::Center)
                    .action(action::SCAN)
                    .feedback(Feedback::Invert),
                [scan_inner],
            );
            let scan_btn = t.fixed(None, Some(64), Some(scan_btn));

            let sort_btn = build_sort_btn(&mut t, ultra_compact);

            let tools_right = t.add(
                Node::row(if ultra_compact { 8 } else { 12 }).cross(Cross::Center),
                [scan_btn, sort_btn],
            );
            let fill = t.spacer(1);
            let tabs_h = if layout == LibraryLayout::Grid {
                64
            } else {
                68
            };
            let tabs_row = t.add(
                Node::row(0).cross(Cross::End),
                [tabs_left, fill, tools_right],
            );
            let tabs_row = t.fixed(None, Some(tabs_h), Some(tabs_row));
            let tabs_row = t.pad(Insets::new(0, home_margin(), 0, home_margin()), tabs_row);
            column.push(tabs_row);
            chrome.above += tabs_h;
        }

        // Shelf filter chips in the books view, or New shelf button in the shelves view.
        let filter = match shelf.place {
            Place::Home {
                view: View::Books | View::Cloud,
                filter,
            } => {
                let available = (width - 2 * home_margin()).max(1);
                let mut chip_rows = Vec::new();
                let mut current_chips = Vec::new();
                let mut used = 0;
                let chip_gap = 16;
                for (i, f) in Filter::ALL.iter().enumerate() {
                    let on = *f == filter;
                    let action_id = action::FILTER + i as ActionId;
                    let style = if on { s.ui_bold() } else { s.ui() };
                    let chip_w = (text.measure(f.label(), &style) * 300.0 / s.density.dpi() as f32)
                        .ceil() as i32
                        + 2 * crate::components::CHIP_PADDING_X;
                    if !current_chips.is_empty() && used + chip_gap + chip_w > available {
                        chip_rows.push(t.add(
                            Node::row(chip_gap).cross(Cross::Center),
                            std::mem::take(&mut current_chips),
                        ));
                        used = 0;
                    }
                    if !current_chips.is_empty() {
                        used += chip_gap;
                    }
                    used += chip_w;
                    current_chips.push(crate::components::chip(
                        &mut t,
                        s,
                        f.label(),
                        on,
                        action_id,
                    ));
                }
                if MOYUE_VISIBLE.get() {
                    let on = options.lens == LibraryLens::Downloaded;
                    let action_id = if on { action::LENS } else { action::LENS + 1 };
                    let label = LibraryLens::Downloaded.label();
                    let style = if on { s.ui_bold() } else { s.ui() };
                    let chip_w = (text.measure(label, &style) * 300.0 / s.density.dpi() as f32)
                        .ceil() as i32
                        + 2 * crate::components::CHIP_PADDING_X;
                    if !current_chips.is_empty() && used + chip_gap + chip_w > available {
                        chip_rows.push(t.add(
                            Node::row(chip_gap).cross(Cross::Center),
                            std::mem::take(&mut current_chips),
                        ));
                        used = 0;
                    }
                    if !current_chips.is_empty() {
                        used += chip_gap;
                    }
                    let _ = used + chip_w;
                    current_chips.push(crate::components::chip(&mut t, s, label, on, action_id));
                }
                if !current_chips.is_empty() {
                    chip_rows.push(t.add(Node::row(chip_gap).cross(Cross::Center), current_chips));
                }
                let rows_count = chip_rows.len().max(1) as i32;
                let chips_col = t.add(Node::column(12), chip_rows);
                let chips_pad = t.pad(Insets::new(28, home_margin(), 0, home_margin()), chips_col);
                let is_grid = layout == LibraryLayout::Grid;
                let chips_row = t.add(Node::column(0).hidden(is_grid), [chips_pad]);
                column.push(chips_row);
                if !is_grid {
                    chrome.above += 28 + rows_count * chip_h(s) + (rows_count - 1) * 12;
                }
                Some(filter)
            }
            Place::Home {
                view: View::Shelves,
                ..
            } => {
                let plus = t.icon(Icon::Plus, 28, PAPER);
                let lbl = t.label(tr(Msg::LibraryShelfCreate), s.font_xs().bold().gray(PAPER));
                let inner = t.add(Node::row(10).cross(Cross::Center), [plus, lbl]);
                let pad = t.pad(Insets::vh(0, 22), inner);
                let create_btn = t.add(
                    Node::row(0)
                        .bg(INK)
                        .border(0, 0, 20)
                        .cross(Cross::Center)
                        .action(action::SHELF_CREATE)
                        .feedback(Feedback::Invert),
                    [pad],
                );
                let create_btn = t.fixed(None, Some(68), Some(create_btn));
                let bar = t.add(Node::row(0).cross(Cross::Center), [create_btn]);
                let bar = t.pad(Insets::new(20, home_margin(), 0, home_margin()), bar);
                column.push(bar);
                chrome.above += 20 + 68;
                None
            }
            _ => None,
        };

        let present_alphas = super::search::present_alphas(shelf.items.iter().filter_map(|item| {
            if let Item::Book(b) = item {
                if filter.is_some_and(|f| !f.accepts(b)) {
                    return None;
                }
            }
            Some(item_title(item))
        }));

        // The list or grid, one page at a time.
        let mut rows = Vec::new();
        let mut row_targets = Vec::new();
        let mut cover_nodes = Vec::new();
        let (list, pages_node) = match layout {
            LibraryLayout::List => {
                for (i, item) in shelf.items.iter().enumerate() {
                    if let Some(letter) = options.alpha_filter {
                        if super::search::alpha_bucket(item_title(item)) != letter {
                            continue;
                        }
                    }
                    if !lens_accepts(options.lens, item) {
                        continue;
                    }
                    if let Item::Book(b) = item {
                        if filter.is_some_and(|f| !f.accepts(b)) {
                            continue;
                        }
                    }
                    let slot = (rows.len() % action::PAGE_ACTION_SLOTS as usize) as ActionId;
                    let id = action::ITEM + slot;
                    let row = match item {
                        Item::Book(b) => {
                            let in_series = matches!(shelf.place, Place::Series { .. });
                            let (row, cover) = Self::book_row(
                                &mut t,
                                s,
                                b,
                                shelf.covers,
                                in_series,
                                (slot, id),
                                card_template,
                            );
                            if shelf.covers == CoverMode::Photos {
                                if let Some(cover) = cover {
                                    cover_nodes.push((i, cover));
                                }
                            }
                            row
                        }
                        Item::Folder {
                            name,
                            books,
                            reading,
                        } => {
                            let mut sub = books_label(*books);
                            if *reading > 0 {
                                sub.push_str(" · ");
                                sub.push_str(&tf!(Msg::LibraryFolderReading, n = reading));
                            }
                            Self::shelf_row(&mut t, s, Icon::Folder, name, &sub, id)
                        }
                        Item::Series {
                            name,
                            books,
                            finished,
                        } => {
                            let mut sub = trn(Plural::LibraryVolumes, *books);
                            if *finished > 0 {
                                sub.push_str(" · ");
                                sub.push_str(&tf!(Msg::LibrarySeriesFinished, n = finished));
                            }
                            Self::shelf_row(&mut t, s, Icon::Series, name, &sub, id)
                        }
                        Item::Shelf {
                            name,
                            books,
                            reading,
                            ..
                        } => {
                            let mut sub = books_label(*books);
                            if *reading > 0 {
                                sub.push_str(" · ");
                                sub.push_str(&tf!(Msg::LibraryFolderReading, n = reading));
                            }
                            Self::shelf_row(&mut t, s, Icon::Library, name, &sub, id)
                        }
                    };
                    rows.push(row);
                    row_targets.push(i);
                }
                let mut children = Vec::new();
                if rows.is_empty() {
                    let msg = empty_shelf_message(shelf, options.alpha_filter);
                    let l = t.text(Paragraph::plain(&msg, s.ui().gray(INK_2), Align::Center));
                    children.push(t.pad(Insets::vh(mm(10.0), Space::L), l));
                } else {
                    children.extend(rows.iter().copied());
                }
                let pages_node = t.add(pages(24).flex(1), children);
                let list = t.add(
                    Node::new(Kind::Padding(Insets::new(
                        28,
                        home_margin(),
                        0,
                        home_margin(),
                    )))
                    .flex(1),
                    [pages_node],
                );
                (list, pages_node)
            }
            LibraryLayout::Grid => {
                let available = (width - 2 * home_margin()).max(1);
                // Two whole rows of three covers, every time: the covers are
                // solved from the page the chrome leaves, so a taller header
                // or the new scope row shrinks them a little instead of
                // leaving the second row blank (FIX-KO2-CLOUD-QR-001).
                let grid_page_h = chrome.page_height(
                    (size.h as f32 * 300.0 / s.density.dpi() as f32).round() as i32,
                    spec,
                );
                let grid_info_h = grid_card_info_h(s, spec, card_template);
                let metrics = card_template.map_or_else(
                    || {
                        spec.grid_page(
                            available,
                            landscape,
                            grid_page_h,
                            grid_info_h,
                            crate::layout_spec::LibraryGrid::ROWS,
                        )
                    },
                    |card| {
                        let min = MIN_TARGET + 1;
                        let columns = (card.columns().max(2) as i32).min((available / min).max(1));
                        let gap = (card.gap.unwrap_or(20.0).round() as i32)
                            .min((available - columns * min).max(0) / (columns - 1).max(1));
                        let cover_w =
                            ((available - (columns - 1) * gap) / columns).min(if landscape {
                                spec.landscape_max_cover_w
                            } else {
                                spec.max_cover_w
                            });
                        let ratio = card.cover_ratio.unwrap_or(0.75);
                        let cover_h = (cover_w as f32 / ratio).round() as i32;
                        // A themed card keeps its own columns and ratio; only
                        // its height gives way when two rows would not fit.
                        let fit_h = spec.grid_card_h(
                            grid_page_h,
                            grid_info_h,
                            crate::layout_spec::LibraryGrid::ROWS,
                        );
                        let cover_h = if fit_h > 0 {
                            cover_h.min((fit_h as f32 * ratio).round() as i32)
                        } else {
                            cover_h
                        };
                        LibraryGrid {
                            columns: columns as usize,
                            cover_w,
                            cover_h: cover_h.min(spec.max_cover_w * 4 / 3),
                            gap,
                        }
                    },
                );
                let columns = metrics.columns;
                let card_w = metrics.cover_w;
                let card = (card_w, metrics.cover_h);
                let col_gap = metrics.gap;
                // A row narrower than the page (the cover width is clamped
                // so two rows still fit) is centred as a block, so every row
                // shares one left edge and the pager keeps its air.
                let row_w = columns as i32 * card_w + (columns as i32 - 1) * col_gap;
                let side = ((available - row_w) / 2).max(0);

                for (i, item) in shelf.items.iter().enumerate() {
                    if let Some(letter) = options.alpha_filter {
                        if super::search::alpha_bucket(item_title(item)) != letter {
                            continue;
                        }
                    }
                    if !lens_accepts(options.lens, item) {
                        continue;
                    }
                    if let Item::Book(b) = item {
                        if filter.is_some_and(|f| !f.accepts(b)) {
                            continue;
                        }
                    }
                    let slot = (rows.len() % action::PAGE_ACTION_SLOTS as usize) as ActionId;
                    let id = action::ITEM + slot;
                    let cell = match item {
                        Item::Book(b) => {
                            let (cell, cover) = Self::book_grid_cell(
                                &mut t,
                                s,
                                b,
                                card,
                                spec,
                                shelf.covers,
                                id,
                                card_template,
                            );
                            if shelf.covers != CoverMode::Cards {
                                cover_nodes.push((i, cover));
                            }
                            cell
                        }
                        Item::Folder {
                            name,
                            books,
                            reading,
                        } => Self::folder_grid_cell(
                            &mut t, s, name, *books, *reading, card, spec, id,
                        ),
                        Item::Series {
                            name,
                            books,
                            finished,
                        } => Self::series_grid_cell(
                            &mut t, s, name, *books, *finished, card, spec, id,
                        ),
                        Item::Shelf {
                            name,
                            books,
                            reading,
                            ..
                        } => Self::custom_shelf_grid_cell(
                            &mut t, s, name, *books, *reading, card, spec, id,
                        ),
                    };
                    rows.push(cell);
                    row_targets.push(i);
                }
                let mut children = Vec::new();
                if rows.is_empty() {
                    let msg = empty_shelf_message(shelf, options.alpha_filter);
                    let l = t.text(Paragraph::plain(&msg, s.ui().gray(INK_2), Align::Center));
                    children.push(t.pad(Insets::vh(mm(10.0), Space::L), l));
                } else {
                    for row_chunk in rows.chunks(columns) {
                        children.push(t.add(
                            Node::row(col_gap).cross(Cross::Start),
                            row_chunk.iter().copied(),
                        ));
                    }
                }
                let pages_node = t.add(pages(spec.page_gap).flex(1), children);
                let list = t.add(
                    Node::new(Kind::Padding(Insets::new(
                        spec.top_pad,
                        home_margin() + side,
                        spec.bottom_pad,
                        home_margin() + side,
                    )))
                    .flex(1),
                    [pages_node],
                );
                (list, pages_node)
            }
        };

        // Pager.
        let prev = icon_button(&mut t, Icon::ChevronLeft, 44, action::PREV_PAGE);
        let next = icon_button(&mut t, Icon::ChevronRight, 44, action::NEXT_PAGE);
        let initial_page_of = tf!(Msg::LibraryPagerPageOf, page = 1, count = 1);
        let pager_label = t.text(Paragraph::plain(
            initial_page_of,
            s.font_sm().line_height(1.3),
            Align::Center,
        ));
        let pager_hint = t.text(Paragraph::plain(
            tr(Msg::LibraryPagerHintScroll),
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Center,
        ));
        let pager_center_col = t.add(
            Node::column(0).cross(Cross::Center),
            [pager_label, pager_hint],
        );
        let pager_btn = t.add(
            Node::new(Kind::MinSize(crate::geom::Size::new(0, MIN_TARGET)))
                .action(action::JUMP)
                .feedback(Feedback::Invert),
            [pager_center_col],
        );
        let pager_center = t.add(Node::column(0).cross(Cross::Center).flex(1), [pager_btn]);
        let pager_row = t.add(
            Node::row(0).cross(Cross::Center),
            [prev, pager_center, next],
        );
        let pager_h = MIN_TARGET;
        let pager_fixed = t.fixed(None, Some(pager_h), Some(pager_row));
        let pager = t.pad(Insets::new(0, home_margin(), 0, home_margin()), pager_fixed);

        column.extend([list, pager]);
        let col = t.add(Node::column(0).flex(1), column);
        let nav = crate::nav::build(&mut t, s, crate::nav::Tab::Library);
        let content = t.add(Node::column(0), [col, nav.root]);

        let (jump_overlay, jump_label) = build_jump_overlay(&mut t, s);
        let alpha_overlay = super::search::build_alpha_overlay(
            &mut t,
            s,
            &super::search::AlphaOverlayConfig {
                selected: options.alpha_filter,
                present: present_alphas,
                action_close: action::ALPHA_CLOSE,
                action_all: action::ALPHA_ALL,
                action_letter_base: action::ALPHA_BASE,
            },
        );
        let content = if let Some((theme, _)) = theme {
            let controls = native_controls(&t, content);
            t.set_root(content);
            t.set_density(s.density);
            t.layout(Rect::from_size(size), text);
            let reserved = [
                t.rect(list),
                t.rect(status),
                t.rect(nav.root),
                t.rect(title),
            ];
            let available: Vec<_> = theme
                .page
                .targets()
                .filter(|&(id, rect)| {
                    controls.contains_key(&id)
                        && !reserved.iter().any(|area| rect.intersects(area))
                        && keeps_native_targets(&t, &controls, s.density, id, rect)
                })
                .collect();
            theme
                .page
                .compose_with_native(
                    &mut t,
                    &theme.vars,
                    Some(content),
                    None,
                    |id, rect| available.contains(&(id, rect)),
                    |t, id, font| native_control(t, controls[&id], font),
                )
                .root
        } else {
            content
        };
        let mut stack_children = vec![content, jump_overlay, alpha_overlay];
        if let Some(del_overlay) = delete_shelf_overlay {
            stack_children.push(del_overlay);
        }
        let root = t.add(Node::new(Kind::Stack), stack_children);
        t.set_root(root);
        let initial_slots = row_targets
            .iter()
            .enumerate()
            .take(action::PAGE_ACTION_SLOTS as usize)
            .map(|(r_idx, &orig_idx)| (r_idx, orig_idx))
            .collect();
        let lib = Self {
            list: pages_node,
            pager_label,
            prev: t.node(prev).children[0],
            next: t.node(next).children[0],
            title,
            loading: bar.loading,
            rows,
            cover_nodes,
            jump_overlay,
            jump_label,
            jump_target: 1,
            jump_open: false,
            alpha_overlay,
            alpha_open: false,
            delete_shelf_overlay,
            delete_shelf_open: false,
            row_targets,
            visible_slots: std::cell::RefCell::new(initial_slots),
        };
        (t, lib)
    }

    fn status_badge(t: &mut Tree, s: &Styles, text: &str, finished: bool) -> NodeId {
        let style = if finished {
            s.font_xs().bold().line_height(1.0).gray(PAPER)
        } else {
            s.font_xs().line_height(1.0).gray(INK)
        };
        let mut p = Paragraph::plain(text, style, Align::Left);
        p.style.max_lines = Some(1);
        let label = t.text(p);
        let pad = t.pad(Insets::new(2, 18, 0, 18), label);
        let bg = if finished { INK } else { PAPER };
        t.add(
            Node::row(0).bg(bg).border(2, INK, 20).cross(Cross::Center),
            [pad],
        )
    }

    fn book_row(
        t: &mut Tree,
        s: &Styles,
        b: &Book,
        covers: CoverMode,
        in_series: bool,
        (slot, id): (ActionId, ActionId),
        themed: Option<&LibraryCard>,
    ) -> (NodeId, Option<NodeId>) {
        let mut image_node = None;
        let cover_box = if covers != CoverMode::None || themed.is_some() {
            let cover = Cover::new(&b.title, &b.author, s.family)
                .with_mark(b.mark())
                .with_source_tag(b.source.label())
                .with_image(b.cover.clone().filter(|_| covers == CoverMode::Photos));
            let cover_node = t.custom(cover);
            image_node = Some(cover_node);
            let frame = themed.map_or(cover_node, |card| framed_cover(t, cover_node, card));
            let height = themed
                .and_then(|card| card.cover_ratio)
                .map_or(144, |ratio| (108.0 / ratio).round().min(164.0) as i32);
            Some(t.fixed(Some(108), Some(height), Some(frame)))
        } else {
            None
        };

        let mut tp = Paragraph::plain(
            &b.title,
            s.font_base().bold().line_height(1.25),
            Align::Left,
        );
        tp.style.max_lines = Some(1);
        let title = t.text(tp);

        let src_lbl = b.source.label();
        let author = if themed.is_some_and(|card| card.show_author == Some(false)) {
            ""
        } else {
            &b.author
        };
        let meta_str = if let Some((series, idx)) = &b.series {
            if let Some(lbl) = series_label(series, *idx, in_series) {
                format!("{author} · {} · {} · {}", b.format, src_lbl, lbl)
            } else {
                format!("{author} · {} · {}", b.format, src_lbl)
            }
        } else {
            format!("{author} · {} · {}", b.format, src_lbl)
        };
        let meta_str = match b.cloud_state_label() {
            Some(state) => format!("{meta_str} · {state}"),
            None => meta_str,
        };
        let meta_str = if themed.is_some_and(|card| card.show_author == Some(false)) {
            meta_str.trim_start_matches(" · ")
        } else {
            &meta_str
        };
        let mut mp = Paragraph::plain(
            meta_str,
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Left,
        );
        mp.style.max_lines = Some(1);
        let meta = t.text(mp);

        let status_row = match b.status {
            Status::Reading => {
                let bar_node = t.custom(RoundedBar {
                    value: b.progress,
                    height: 10,
                    track_gray: PAPER,
                });
                let bar_box = t.fixed(Some(320), Some(10), Some(bar_node));
                let pct_str = format!("{:.0}%", (b.progress * 100.0).floor());
                let pct = t.label(&pct_str, s.font_xs().line_height(1.0));
                let g = t.gap(16, 1);
                let row = t.add(Node::row(0).cross(Cross::Center), [bar_box, g, pct]);
                t.fixed(None, Some(40), Some(row))
            }
            Status::Finished => {
                let badge = Self::status_badge(t, s, tr(Msg::LibraryBookFinished), true);
                t.fixed(None, Some(40), Some(badge))
            }
            Status::Unread => {
                let badge = Self::status_badge(t, s, tr(Msg::LibraryBookUnread), false);
                t.fixed(None, Some(40), Some(badge))
            }
        };

        let show_title = !themed.is_some_and(|card| card.show_title == Some(false));
        let show_progress = !themed.is_some_and(|card| card.show_progress == Some(false));
        let info = t.add(
            Node::column(8).cross(Cross::Start).flex(1),
            show_title
                .then_some(title)
                .into_iter()
                .chain([meta])
                .chain(show_progress.then_some(status_row)),
        );

        let more_icon = t.icon(Icon::More, 40, INK);
        let more_align = t.align(0.5, 0.5, more_icon);
        let more_btn = t.add(
            Node::column(0)
                .action(action::ITEM_MORE + slot)
                .feedback(Feedback::Invert),
            [more_align],
        );
        let more_btn = t.fixed(Some(88), Some(88), Some(more_btn));

        let mut card_children = Vec::new();
        if let Some(cb) = cover_box {
            card_children.push(cb);
        }
        card_children.push(info);
        card_children.push(more_btn);

        let card_row = t.add(Node::row(28).cross(Cross::Center), card_children);
        // A cloud-only book has nothing to upload: its card is the download,
        // and the sync button would ask the cloud for a file it already holds.
        let uploadable = MOYUE_VISIBLE.get() && !b.cloud_only;
        let main = if uploadable {
            let upload = moyue_button(
                t,
                s,
                super::moyue::sync_book(),
                action::MOYUE_SYNC_BOOK + slot,
            );
            let upload = right_aligned(t, upload);
            t.add(Node::column(0).cross(Cross::Stretch), [card_row, upload])
        } else {
            card_row
        };
        let card_pad = t.pad(Insets::new(35, 24, 36, 24), main);
        let card_bg = t.add(Node::column(0).bg(CARD).border(0, 0, 24), [card_pad]);
        let card_fixed = t.fixed(
            None,
            Some(if uploadable { 275 } else { 215 }),
            Some(card_bg),
        );
        let row = t.add(
            Node::new(Kind::MinSize(crate::geom::Size::new(0, MIN_TARGET)))
                .action(id)
                .feedback(press_feedback(covers))
                .hold_ms(LONG_PRESS_MS)
                .full_width_invert(true),
            [card_fixed],
        );
        (row, image_node)
    }

    fn shelf_row(
        t: &mut Tree,
        s: &Styles,
        icon: Icon,
        name: &str,
        sub: &str,
        id: ActionId,
    ) -> NodeId {
        let icon = t.icon(icon, 72, INK);
        let aligned_icon = t.align(0.5, 0.5, icon);
        let icon_box = t.fixed(Some(108), Some(144), Some(aligned_icon));

        let mut tp = Paragraph::plain(name, s.font_base().bold().line_height(1.25), Align::Left);
        tp.style.max_lines = Some(1);
        let title = t.text(tp);

        let mut sp = Paragraph::plain(sub, s.font_xs().gray(INK_MID).line_height(1.3), Align::Left);
        sp.style.max_lines = Some(1);
        let sub_node = t.text(sp);

        let words = t.add(
            Node::column(8).cross(Cross::Start).flex(1),
            [title, sub_node],
        );

        let chevron = t.icon(Icon::ChevronRight, 40, INK_3);
        let aligned_chevron = t.align(0.5, 0.5, chevron);
        let chevron_box = t.fixed(Some(88), Some(88), Some(aligned_chevron));

        let card_row = t.add(
            Node::row(28).cross(Cross::Center),
            [icon_box, words, chevron_box],
        );
        let card_pad = t.pad(Insets::new(35, 24, 36, 24), card_row);
        let card_bg = t.add(Node::column(0).bg(CARD).border(0, 0, 24), [card_pad]);
        let card_fixed = t.fixed(None, Some(215), Some(card_bg));
        t.add(
            Node::new(Kind::MinSize(crate::geom::Size::new(0, MIN_TARGET)))
                .action(id)
                .feedback(Feedback::Invert)
                .full_width_invert(true),
            [card_fixed],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn book_grid_cell(
        t: &mut Tree,
        s: &Styles,
        b: &Book,
        (card_w, cover_h): (i32, i32),
        spec: &LibrarySpec,
        covers: CoverMode,
        id: ActionId,
        themed: Option<&LibraryCard>,
    ) -> (NodeId, NodeId) {
        let sync = MOYUE_VISIBLE.get().then_some(b.sync);
        let cover = Cover::new(&b.title, &b.author, s.family)
            .with_mark(b.mark())
            .with_source_tag(b.source.label())
            .with_sync(sync)
            .with_image(b.cover.clone().filter(|_| covers != CoverMode::Cards));
        let cover_node = t.custom(cover);
        let frame = themed.map_or(cover_node, |card| framed_cover(t, cover_node, card));
        // The 3-column shelf marks cloud state in the cover's top-left corner
        // instead of a text button under the title.
        let cover_box = t.fixed(Some(card_w), Some(cover_h), Some(frame));

        let mut tp = Paragraph::plain(&b.title, s.font_sm().bold().line_height(1.3), Align::Left);
        tp.style.max_lines = Some(1);
        let title = t.text(tp);
        let title_box = t.fixed(Some(card_w), None, Some(title));

        let status = match b.status {
            Status::Reading => {
                let bar = t.custom(RoundedBar {
                    value: b.progress,
                    height: 10,
                    track_gray: CARD,
                });
                let bar = t.add(Node::column(0).flex(1), [bar]);
                let pct = (b.progress * 100.0).floor();
                let pct = t.label(&format!("{pct:.0}%"), s.font_xs().line_height(1.0));
                let g = t.gap(14, 1);
                t.add(Node::row(0).cross(Cross::Center), [bar, g, pct])
            }
            Status::Finished => {
                let badge = Self::status_badge(t, s, tr(Msg::LibraryBookFinished), true);
                t.add(Node::row(0).cross(Cross::Center), [badge])
            }
            Status::Unread => {
                let badge = Self::status_badge(t, s, tr(Msg::LibraryBookUnread), false);
                t.add(Node::row(0).cross(Cross::Center), [badge])
            }
        };
        let status = t.fixed(Some(card_w), Some(40), Some(status));

        let g1 = t.gap(1, spec.cover_info_gap);
        let g2 = t.gap(1, spec.info_status_gap);
        let mut children = vec![cover_box];
        if !themed.is_some_and(|card| card.show_title == Some(false)) {
            children.extend([g1, title_box]);
        }
        if themed.is_some_and(|card| card.show_author == Some(true)) && !b.author.is_empty() {
            let mut author = Paragraph::plain(&b.author, s.font_xs(), Align::Left);
            author.style.max_lines = Some(1);
            children.push(t.text(author));
        }
        if !themed.is_some_and(|card| card.show_progress == Some(false)) {
            children.extend([g2, status]);
        }
        let col = t.add(Node::column(0).cross(Cross::Stretch), children);
        let col = t.fixed(Some(card_w), None, Some(col));
        let cell = t.add(
            Node::new(Kind::MinSize(crate::geom::Size::new(
                MIN_TARGET, MIN_TARGET,
            )))
            .action(id)
            .feedback(Feedback::Invert)
            .hold_ms(LONG_PRESS_MS),
            [col],
        );
        (cell, cover_node)
    }

    /// Loads photos for the laid-out page and releases photos on hidden pages.
    pub fn update_covers(&self, t: &mut Tree, mut load: impl FnMut(usize) -> Option<GrayImage>) {
        let mut changed = false;
        for &(index, node) in &self.cover_nodes {
            let image = if t.rect(node).w > 0 {
                load(index)
            } else {
                None
            };
            changed |= t
                .widget_mut::<Cover>(node)
                .is_some_and(|cover| cover.set_image(image));
        }
        if changed {
            t.invalidate(self.list, Refresh::Auto);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_grid_cell(
        t: &mut Tree,
        s: &Styles,
        name: &str,
        books: usize,
        reading: usize,
        (card_w, cover_h): (i32, i32),
        spec: &LibrarySpec,
        id: ActionId,
    ) -> NodeId {
        let icon = t.icon(Icon::Folder, 72, INK);
        let icon_box = t.align(0.5, 0.5, icon);
        let icon_box = t.add(Node::column(0).border(2, RULE, 14), [icon_box]);
        let icon_box = t.fixed(Some(card_w), Some(cover_h), Some(icon_box));

        let mut np = Paragraph::plain(name, s.font_sm().bold().line_height(1.3), Align::Left);
        np.style.max_lines = Some(1);
        let name_node = t.text(np);
        let name_box = t.fixed(Some(card_w), None, Some(name_node));

        let mut sub = books_label(books);
        if reading > 0 {
            sub.push_str(" · ");
            sub.push_str(&tf!(Msg::LibraryFolderReading, n = reading));
        }
        let mut sp = Paragraph::plain(
            &sub,
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Left,
        );
        sp.style.max_lines = Some(1);
        let sub_node = t.text(sp);
        let sub_box = t.fixed(Some(card_w), Some(28), Some(sub_node));

        let g1 = t.gap(1, spec.cover_info_gap);
        let g2 = t.gap(1, spec.info_status_gap);
        let col = t.add(
            Node::column(0).cross(Cross::Start),
            [icon_box, g1, name_box, g2, sub_box],
        );
        let col = t.fixed(Some(card_w), None, Some(col));
        t.add(
            Node::new(Kind::MinSize(crate::geom::Size::new(
                MIN_TARGET, MIN_TARGET,
            )))
            .action(id)
            .feedback(Feedback::Invert),
            [col],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn series_grid_cell(
        t: &mut Tree,
        s: &Styles,
        name: &str,
        books: usize,
        finished: usize,
        (card_w, cover_h): (i32, i32),
        spec: &LibrarySpec,
        id: ActionId,
    ) -> NodeId {
        let icon = t.icon(Icon::Series, 72, INK);
        let icon_box = t.align(0.5, 0.5, icon);
        let icon_box = t.add(Node::column(0).border(2, RULE, 14), [icon_box]);
        let icon_box = t.fixed(Some(card_w), Some(cover_h), Some(icon_box));

        let mut np = Paragraph::plain(name, s.font_sm().bold().line_height(1.3), Align::Left);
        np.style.max_lines = Some(1);
        let name_node = t.text(np);
        let name_box = t.fixed(Some(card_w), None, Some(name_node));

        let mut sub = trn(Plural::LibraryVolumes, books);
        if finished > 0 {
            sub.push_str(" · ");
            sub.push_str(&tf!(Msg::LibrarySeriesFinished, n = finished));
        }
        let mut sp = Paragraph::plain(
            &sub,
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Left,
        );
        sp.style.max_lines = Some(1);
        let sub_node = t.text(sp);
        let sub_box = t.fixed(Some(card_w), Some(28), Some(sub_node));

        let g1 = t.gap(1, spec.cover_info_gap);
        let g2 = t.gap(1, spec.info_status_gap);
        let col = t.add(
            Node::column(0).cross(Cross::Start),
            [icon_box, g1, name_box, g2, sub_box],
        );
        let col = t.fixed(Some(card_w), None, Some(col));
        t.add(
            Node::new(Kind::MinSize(crate::geom::Size::new(
                MIN_TARGET, MIN_TARGET,
            )))
            .action(id)
            .feedback(Feedback::Invert),
            [col],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn custom_shelf_grid_cell(
        t: &mut Tree,
        s: &Styles,
        name: &str,
        books: usize,
        reading: usize,
        (card_w, cover_h): (i32, i32),
        spec: &LibrarySpec,
        id: ActionId,
    ) -> NodeId {
        let icon = t.icon(Icon::Library, 72, INK);
        let icon_box = t.align(0.5, 0.5, icon);
        let icon_box = t.add(Node::column(0).border(2, RULE, 14), [icon_box]);
        let icon_box = t.fixed(Some(card_w), Some(cover_h), Some(icon_box));

        let mut np = Paragraph::plain(name, s.font_sm().bold().line_height(1.3), Align::Left);
        np.style.max_lines = Some(1);
        let name_node = t.text(np);
        let name_box = t.fixed(Some(card_w), None, Some(name_node));

        let mut sub = books_label(books);
        if reading > 0 {
            sub.push_str(" · ");
            sub.push_str(&tf!(Msg::LibraryFolderReading, n = reading));
        }
        let mut sp = Paragraph::plain(
            &sub,
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Left,
        );
        sp.style.max_lines = Some(1);
        let sub_node = t.text(sp);
        let sub_box = t.fixed(Some(card_w), Some(28), Some(sub_node));

        let g1 = t.gap(1, spec.cover_info_gap);
        let g2 = t.gap(1, spec.info_status_gap);
        let col = t.add(
            Node::column(0).cross(Cross::Start),
            [icon_box, g1, name_box, g2, sub_box],
        );
        let col = t.fixed(Some(card_w), None, Some(col));
        t.add(
            Node::new(Kind::MinSize(crate::geom::Size::new(
                MIN_TARGET, MIN_TARGET,
            )))
            .action(id)
            .feedback(Feedback::Invert),
            [col],
        )
    }

    /// Updates the pager and visible page-relative slot table after layout.
    pub fn sync(&self, t: &mut Tree) {
        let (page, count) = t.page(self.list);
        let count = count.max(1);
        t.set_text(self.pager_label, &page_of(page + 1, count));
        t.set_icon_gray(self.prev, if page == 0 { RULE } else { INK });
        t.set_icon_gray(self.next, if page + 1 >= count { RULE } else { INK });
        if self.jump_open {
            t.set_text(self.jump_label, &page_of(self.jump_target, count));
        }
        let mut slots = self.visible_slots.borrow_mut();
        slots.clear();
        let modulo = action::PAGE_ACTION_SLOTS as usize;
        for (r_idx, (&row, &orig_idx)) in self.rows.iter().zip(&self.row_targets).enumerate() {
            if !t.rect(row).is_empty() {
                slots.push((r_idx % modulo, orig_idx));
            }
        }
    }

    /// Resolves a bounded `ITEM + slot` action on the currently visible page
    /// to its original index in `Shelf::items`.
    pub fn item_index(&self, id: ActionId) -> Option<usize> {
        self.resolve_slot(action::ITEM, id)
    }

    /// Resolves a bounded `ITEM_MORE + slot` action on the currently visible
    /// page to its original index in `Shelf::items`.
    pub fn more_index(&self, id: ActionId) -> Option<usize> {
        self.resolve_slot(action::ITEM_MORE, id)
    }

    /// Resolve a visible single-book Moyue Cloud action.
    pub fn moyue_index(&self, id: ActionId) -> Option<usize> {
        self.resolve_slot(action::MOYUE_SYNC_BOOK, id)
    }

    fn resolve_slot(&self, base: ActionId, id: ActionId) -> Option<usize> {
        let slot = id.checked_sub(base)?;
        if slot >= action::PAGE_ACTION_SLOTS {
            return None;
        }
        let slot = slot as usize;
        self.visible_slots
            .borrow()
            .iter()
            .find_map(|&(s, orig_idx)| (s == slot).then_some(orig_idx))
    }

    /// Applies an action that stays within this screen. Returns true if it
    /// was handled.
    pub fn handle(&mut self, t: &mut Tree, id: ActionId) -> bool {
        let (page, count) = t.page(self.list);
        let count = count.max(1);
        match id {
            action::PREV_PAGE => {
                t.set_page(self.list, page.saturating_sub(1));
            }
            action::NEXT_PAGE => {
                t.set_page(self.list, page + 1);
            }
            action::JUMP => {
                self.jump_target = page + 1;
                t.set_text(self.jump_label, &page_of(self.jump_target, count));
                t.set_hidden(self.jump_overlay, false);
                self.jump_open = true;
            }
            action::JUMP_PLUS_1 => {
                self.jump_target = (self.jump_target + 1).min(count);
                t.set_text(self.jump_label, &page_of(self.jump_target, count));
            }
            action::JUMP_MINUS_1 => {
                self.jump_target = self.jump_target.saturating_sub(1).max(1);
                t.set_text(self.jump_label, &page_of(self.jump_target, count));
            }
            action::JUMP_PLUS_5 => {
                self.jump_target = (self.jump_target + 5).min(count);
                t.set_text(self.jump_label, &page_of(self.jump_target, count));
            }
            action::JUMP_MINUS_5 => {
                self.jump_target = self.jump_target.saturating_sub(5).max(1);
                t.set_text(self.jump_label, &page_of(self.jump_target, count));
            }
            action::JUMP_FIRST => {
                self.jump_target = 1;
                t.set_text(self.jump_label, &page_of(self.jump_target, count));
            }
            action::JUMP_LAST => {
                self.jump_target = count;
                t.set_text(self.jump_label, &page_of(self.jump_target, count));
            }
            action::JUMP_GO => {
                t.set_page(self.list, self.jump_target.saturating_sub(1));
                t.set_hidden(self.jump_overlay, true);
                self.jump_open = false;
            }
            action::JUMP_CANCEL => {
                t.set_hidden(self.jump_overlay, true);
                self.jump_open = false;
            }
            action::ALPHA_OPEN => {
                t.set_hidden(self.alpha_overlay, false);
                self.alpha_open = true;
            }
            action::ALPHA_CLOSE => {
                t.set_hidden(self.alpha_overlay, true);
                self.alpha_open = false;
            }
            action::SHELF_DELETE => {
                if let Some(overlay) = self.delete_shelf_overlay {
                    t.set_hidden(overlay, false);
                    self.delete_shelf_open = true;
                } else {
                    return false;
                }
            }
            action::SHELF_DELETE_CANCEL => {
                if let Some(overlay) = self.delete_shelf_overlay {
                    t.set_hidden(overlay, true);
                    self.delete_shelf_open = false;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }

    /// Applies a swipe gesture to flip pages. Up/Left flips to next page,
    /// Down/Right flips to previous page. Returns true if handled.
    pub fn handle_swipe(&mut self, t: &mut Tree, dir: Direction) -> bool {
        if self.jump_open || self.alpha_open || self.delete_shelf_open {
            return false;
        }
        let (page, _) = t.page(self.list);
        match dir {
            Direction::Up | Direction::Left => {
                t.set_page(self.list, page + 1);
                true
            }
            Direction::Down | Direction::Right => {
                t.set_page(self.list, page.saturating_sub(1));
                true
            }
        }
    }
}

fn jump_btn(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    action: ActionId,
    primary: bool,
    border_w: i32,
) -> NodeId {
    let style = if primary { s.ui_bold() } else { s.ui() };
    let border_gray = if primary { INK } else { RULE };
    let l = t.label(label, style);
    let l = t.pad(Insets::vh(10, 16), l);
    let b = t.button(Node::plain().border(border_w, border_gray, 16), l, action);
    t.add(Node::column(0).flex(1), [b])
}

fn build_jump_overlay(t: &mut Tree, s: &Styles) -> (NodeId, NodeId) {
    let scrim = t.add(
        Node::column(0)
            .flex(1)
            .action(action::JUMP_CANCEL)
            .feedback(Feedback::None),
        [],
    );

    let title = t.label(tr(Msg::LibraryJumpTitle), s.title());
    let jump_label = t.label(&page_of(1, 1), s.headline());
    let label_c = t.add(Node::column(0).cross(Cross::Center), [jump_label]);

    let b_m5 = jump_btn(t, s, "−5", action::JUMP_MINUS_5, false, 2);
    let b_m1 = jump_btn(t, s, "−1", action::JUMP_MINUS_1, false, 2);
    let b_p1 = jump_btn(t, s, "+1", action::JUMP_PLUS_1, false, 2);
    let b_p5 = jump_btn(t, s, "+5", action::JUMP_PLUS_5, false, 2);
    let step_row = t.add(Node::row(16).cross(Cross::Center), [b_m5, b_m1, b_p1, b_p5]);

    let b_first = jump_btn(
        t,
        s,
        tr(Msg::LibraryJumpFirst),
        action::JUMP_FIRST,
        false,
        2,
    );
    let b_last = jump_btn(t, s, tr(Msg::LibraryJumpLast), action::JUMP_LAST, false, 2);
    let bounds_row = t.add(Node::row(16).cross(Cross::Center), [b_first, b_last]);

    let b_go = jump_btn(t, s, tr(Msg::ReaderGo), action::JUMP_GO, true, 3);
    let b_cancel = jump_btn(t, s, tr(Msg::CommonCancel), action::JUMP_CANCEL, false, 2);
    let action_row = t.add(Node::row(16).cross(Cross::Center), [b_go, b_cancel]);

    let g1 = t.gap(1, 12);
    let g2 = t.gap(1, 16);
    let g3 = t.gap(1, 16);
    let g4 = t.gap(1, 20);

    let content = t.add(
        Node::column(0).cross(Cross::Stretch),
        [
            title, g1, label_c, g2, step_row, g3, bounds_row, g4, action_row,
        ],
    );
    let padded = t.pad(Insets::new(20, margin(), 28, margin()), content);
    let rule = t.rule(3, INK);
    let sheet = t.add(Node::column(0).bg(255), [rule, padded]);

    let root = t.add(Node::column(0).hidden(true), [scrim, sheet]);
    (root, jump_label)
}

fn right_aligned(t: &mut Tree, child: NodeId) -> NodeId {
    let spacer = t.spacer(1);
    t.add(Node::row(0).cross(Cross::Center), [spacer, child])
}

const MOYUE_BUTTON_H: i32 = 52;

/// The height of the segmented control, in reference pixels.
const SEGMENT_H: i32 = 76;
/// The height of the custom shelf's manage/rename/delete bar, with its top pad.
const SHELF_ACTION_BAR_H: i32 = 88;

/// The reference-pixel heights of the library's chrome: what it stacks above
/// and below a grid page.
///
/// A 3-column shelf must show two whole rows on one page. The covers are
/// therefore solved from the page height that is left, not from the spec's
/// widest cover: brand-new rows of the header or of the filter row shrink
/// the covers a little instead of pushing the second row onto the next page
/// and leaving it blank (FIX-KO2-CLOUD-QR-001).
#[derive(Clone, Copy, Debug, Default)]
struct GridChrome {
    /// The status line, the header, the channel segment, the scope row, the
    /// message line, the view tabs and the filter chips.
    above: i32,
    /// The pager and the bottom navigation bar.
    below: i32,
}

impl GridChrome {
    /// The height of a grid page on a `screen_h` reference-pixel screen.
    fn page_height(&self, screen_h: i32, spec: &LibrarySpec) -> i32 {
        (screen_h - self.above - self.below - spec.top_pad - spec.bottom_pad).max(1)
    }
}

/// The height of one line of `style`, in reference pixels.
///
/// The text engine works in native pixels while the specs are written in
/// reference pixels: a font twice the density is twice as tall on the panel
/// but the same number of reference pixels.
fn line_ref(s: &Styles, style: &crate::text::TextStyle) -> i32 {
    (style.size * style.line_height * 300.0 / s.density.dpi() as f32).ceil() as i32
}

/// The height of a filter chip: its label and the 10 px pads above and below.
fn chip_h(s: &Styles) -> i32 {
    line_ref(s, &s.ui()) + 20
}

/// The height of the status row a grid card keeps under its title.
const GRID_STATUS_H: i32 = 40;

/// The reference-pixel height of the block a grid card keeps under its cover:
/// the gap, the title line, the optional author line, the gap above the
/// status and the status row itself.
fn grid_card_info_h(
    s: &Styles,
    spec: &LibrarySpec,
    card: Option<&crate::theme_v2::LibraryCard>,
) -> i32 {
    let mut h = 0;
    if !card.is_some_and(|card| card.show_title == Some(false)) {
        h += spec.cover_info_gap + line_ref(s, &s.font_sm().bold().line_height(1.3));
    }
    if card.is_some_and(|card| card.show_author == Some(true)) {
        h += line_ref(s, &s.font_xs());
    }
    if !card.is_some_and(|card| card.show_progress == Some(false)) {
        h += spec.info_status_gap + GRID_STATUS_H;
    }
    h
}

/// Whether `item` belongs to the scope chosen in the filter row.
fn lens_accepts(lens: LibraryLens, item: &Item) -> bool {
    match item {
        Item::Book(book) => lens.accepts(book),
        // Folders, series and custom shelves group the whole library: the
        // cloud lenses narrow the books, not the tree.
        _ => lens == LibraryLens::All,
    }
}

fn moyue_button(t: &mut Tree, s: &Styles, label: &str, action: ActionId) -> NodeId {
    let label = t.label(label, s.font_xs().bold().gray(INK));
    let pad = t.pad(Insets::vh(0, 14), label);
    let center = t.add(Node::row(0).cross(Cross::Center), [pad]);
    t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(MOYUE_BUTTON_H),
        })
        .bg(PAPER)
        .border(2, INK, 12)
        .action(action)
        .feedback(Feedback::Invert),
        [center],
    )
}

fn item_title(item: &Item) -> &str {
    match item {
        Item::Book(b) => &b.title,
        Item::Folder { name, .. } | Item::Series { name, .. } | Item::Shelf { name, .. } => name,
    }
}

fn empty_shelf_message(shelf: &Shelf, alpha_filter: Option<char>) -> String {
    if let Some(letter) = alpha_filter {
        return tf!(Msg::LibraryAlphaEmpty, letter = letter);
    }
    if matches!(
        shelf.place,
        Place::Home {
            view: View::Cloud,
            ..
        }
    ) {
        return super::moyue::text("墨阅云暂无书籍", "No books in Moyue Cloud").to_string();
    }
    tr(match shelf.place {
        Place::Home {
            view: View::Shelves,
            ..
        } => Msg::LibraryNoShelves,
        Place::Home {
            view: View::Folders,
            ..
        } => Msg::LibraryNoFolders,
        Place::Home {
            view: View::Series, ..
        } => Msg::LibraryNoSeries,
        Place::Shelf { .. } => Msg::LibraryShelfEmpty,
        _ if shelf.items.is_empty() && shelf.hero.is_none() => Msg::LibraryNoBooks,
        _ => Msg::LibraryEmptyShelf,
    })
    .to_string()
}

fn shelf_action_pill(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    act: ActionId,
    primary: bool,
) -> NodeId {
    let style = if primary {
        s.font_xs().bold().gray(PAPER)
    } else {
        s.font_xs().bold().gray(INK)
    };
    let mut p = Paragraph::plain(label, style, Align::Center);
    p.style.max_lines = Some(1);
    let text = t.text(p);
    let centered = t.align(0.5, 0.5, text);
    let pad = t.pad(Insets::vh(0, 14), centered);
    let btn = t.add(
        Node::column(0)
            .bg(if primary { INK } else { PAPER })
            .border(2, INK, 18)
            .action(act)
            .feedback(Feedback::Invert),
        [pad],
    );
    let sized = t.fixed(None, Some(72), Some(btn));
    t.add(Node::column(0).flex(1), [sized])
}

fn build_delete_shelf_overlay(t: &mut Tree, s: &Styles, name: &str) -> NodeId {
    let scrim = t.add(
        Node::column(0)
            .flex(1)
            .action(action::SHELF_DELETE_CANCEL)
            .feedback(Feedback::None),
        [],
    );
    let title_str = tf!(Msg::LibraryShelfDeleteConfirmTitle, name = name);
    let mut tp = Paragraph::plain(&title_str, s.title(), Align::Left);
    tp.style.max_lines = Some(2);
    let title = t.text(tp);

    let mut hp = Paragraph::plain(
        tr(Msg::LibraryShelfDeleteConfirmHint),
        s.ui().gray(INK_2),
        Align::Left,
    );
    hp.style.max_lines = Some(3);
    let hint = t.text(hp);

    let cancel = jump_btn(
        t,
        s,
        tr(Msg::CommonCancel),
        action::SHELF_DELETE_CANCEL,
        false,
        2,
    );
    let confirm = jump_btn(
        t,
        s,
        tr(Msg::LibraryActionConfirmDelete),
        action::SHELF_DELETE_CONFIRM,
        true,
        3,
    );
    let buttons = t.add(Node::row(16).cross(Cross::Center), [cancel, confirm]);

    let g1 = t.gap(1, 12);
    let g2 = t.gap(1, 24);
    let content = t.add(
        Node::column(0).cross(Cross::Stretch),
        [title, g1, hint, g2, buttons],
    );
    let padded = t.pad(Insets::new(24, margin(), 32, margin()), content);
    let rule = t.rule(3, INK);
    let sheet = t.add(Node::column(0).bg(PAPER), [rule, padded]);
    t.add(Node::column(0).hidden(true), [scrim, sheet])
}

/// State for the shelf name input screen (create or rename a custom shelf).
#[derive(Clone, Debug)]
pub struct ShelfNameEditor {
    /// On-screen keyboard state holding the name being typed.
    pub keyboard: crate::keyboard::KeyboardState,
    /// `None` when creating a new shelf, `Some(shelf_id)` when renaming.
    pub editing_shelf_id: Option<String>,
    /// Validation error message (empty / duplicate), if any.
    pub error: Option<String>,
    /// If opened from a book's long-press sheet, immediately add this book
    /// to the newly created shelf and return to the book's library screen.
    pub attach_book_id: Option<String>,
}

/// Builds the create/rename custom shelf screen reusing the on-screen keyboard.
pub fn build_shelf_name_screen(
    t: &mut Tree,
    s: &Styles,
    editor: &ShelfNameEditor,
    status: &StatusLine,
) -> NodeId {
    let bar = status_line(t, s, status);
    let status_bar = t.pad(Insets::vh(0, margin()), bar.root);

    let back_btn = icon_button(t, Icon::ArrowLeft, 44, action::SHELF_NAME_BACK);
    let heading_msg = if editor.editing_shelf_id.is_some() {
        Msg::LibraryShelfRename
    } else {
        Msg::LibraryShelfCreate
    };
    let heading = t.label(tr(heading_msg), s.headline());
    let header_bar = t.add(Node::row(16).cross(Cross::Center), [back_btn, heading]);
    let header_bar = t.pad(Insets::vh(0, margin()), header_bar);

    let input = crate::keyboard::build_input_box(
        t,
        s,
        &editor.keyboard.committed,
        &editor.keyboard.pinyin,
        tr(Msg::LibraryShelfNamePlaceholder),
    );
    let input_wrap = t.fixed(None, Some(s.density.px(88)), Some(input));
    let mut body_items = vec![input_wrap];
    if let Some(err) = &editor.error {
        let err_lbl = t.label(err, s.ui_bold().gray(INK));
        body_items.push(t.pad(Insets::new(16, 0, 0, 0), err_lbl));
    }
    let body_col = t.add(Node::column(12).cross(Cross::Stretch), body_items);
    let body_pad = t.pad(Insets::new(24, margin(), 0, margin()), body_col);

    let top_half = t.add(Node::column(12).flex(1), [status_bar, header_bar, body_pad]);
    let kb = crate::keyboard::build_keyboard(t, s, &editor.keyboard, tr(Msg::LibraryShelfSave));
    let root = t.add(Node::column(0), [top_half, kb]);
    t.set_root(root);
    root
}

/// One book row inside the batch shelf-membership manager screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShelfBookChoice {
    pub id: String,
    pub title: String,
    pub author: String,
    pub format: String,
    pub selected: bool,
    pub cover: Option<GrayImage>,
}

/// Interactive handles for the batch shelf-membership manager screen.
pub struct ShelfBooksUi {
    pub list: NodeId,
    pub pager_label: NodeId,
    pub prev: NodeId,
    pub next: NodeId,
    pub alpha_overlay: NodeId,
    pub alpha_open: bool,
    /// Book IDs in displayed row order.
    pub row_ids: Vec<String>,
    /// Row nodes for visible-page slot tracking.
    pub rows: Vec<NodeId>,
    /// `(slot, global_row_index)` pairs currently visible on the active page.
    visible_slots: std::cell::RefCell<Vec<(usize, usize)>>,
}

impl ShelfBooksUi {
    /// Empty placeholder before the first screen build.
    pub fn empty() -> Self {
        Self {
            list: NodeId(0),
            pager_label: NodeId(0),
            prev: NodeId(0),
            next: NodeId(0),
            alpha_overlay: NodeId(0),
            alpha_open: false,
            row_ids: Vec::new(),
            rows: Vec::new(),
            visible_slots: std::cell::RefCell::new(Vec::new()),
        }
    }

    /// Updates pager labels, arrow colors, and visible slot table after layout.
    pub fn sync(&self, t: &mut Tree) {
        let (page, count) = t.page(self.list);
        let count = count.max(1);
        t.set_text(self.pager_label, &page_of(page + 1, count));
        t.set_icon_gray(self.prev, if page == 0 { RULE } else { INK });
        t.set_icon_gray(self.next, if page + 1 >= count { RULE } else { INK });
        let mut slots = self.visible_slots.borrow_mut();
        slots.clear();
        let modulo = action::PAGE_ACTION_SLOTS as usize;
        for (global_idx, &row) in self.rows.iter().enumerate() {
            if !t.rect(row).is_empty() {
                slots.push((global_idx % modulo, global_idx));
            }
        }
    }

    /// Resolves a bounded `SHELF_BOOKS_TOGGLE_BASE + slot` action on the
    /// currently visible page to its book id.
    pub fn book_id_for_action(&self, id: ActionId) -> Option<&str> {
        let slot = id.checked_sub(action::SHELF_BOOKS_TOGGLE_BASE)?;
        if slot >= action::PAGE_ACTION_SLOTS {
            return None;
        }
        let slot = slot as usize;
        let global_idx = self
            .visible_slots
            .borrow()
            .iter()
            .find_map(|&(s, idx)| (s == slot).then_some(idx))?;
        self.row_ids.get(global_idx).map(String::as_str)
    }

    /// Handles in-place paging and A–Z overlay open/close.
    pub fn handle(&mut self, t: &mut Tree, id: ActionId) -> bool {
        let (page, _) = t.page(self.list);
        match id {
            action::SHELF_BOOKS_PREV => {
                t.set_page(self.list, page.saturating_sub(1));
            }
            action::SHELF_BOOKS_NEXT => {
                t.set_page(self.list, page + 1);
            }
            action::ALPHA_OPEN => {
                t.set_hidden(self.alpha_overlay, false);
                self.alpha_open = true;
            }
            action::ALPHA_CLOSE => {
                t.set_hidden(self.alpha_overlay, true);
                self.alpha_open = false;
            }
            _ => return false,
        }
        true
    }

    /// Swipe turns pages when the A–Z overlay is closed.
    pub fn handle_swipe(&mut self, t: &mut Tree, dir: Direction) -> bool {
        if self.alpha_open {
            return false;
        }
        let (page, _) = t.page(self.list);
        match dir {
            Direction::Up | Direction::Left => {
                t.set_page(self.list, page + 1);
                true
            }
            Direction::Down | Direction::Right => {
                t.set_page(self.list, page.saturating_sub(1));
                true
            }
        }
    }
}

/// Builds the batch book-selection screen for adding/removing books in a custom shelf.
pub fn build_shelf_books_screen(
    t: &mut Tree,
    s: &Styles,
    shelf_name: &str,
    choices: &[ShelfBookChoice],
    alpha_filter: Option<char>,
    status: &StatusLine,
) -> (NodeId, ShelfBooksUi) {
    let bar = status_line(t, s, status);
    let status_bar = t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar.root);

    let selected_count = choices.iter().filter(|c| c.selected).count();
    let back = icon_button(t, Icon::ArrowLeft, 44, action::SHELF_BOOKS_BACK);
    let mut tp = Paragraph::plain(shelf_name, s.headline(), Align::Left);
    tp.style.max_lines = Some(1);
    let title = t.text(tp);
    let sub = t.label(
        &tf!(Msg::LibraryShelfSelectedCount, count = selected_count),
        s.small(),
    );
    let words = t.add(Node::column(2).flex(1), [title, sub]);

    let alpha_btn = super::search::build_alpha_button(t, s, alpha_filter, action::ALPHA_OPEN);

    let save_lbl = t.label(tr(Msg::LibraryShelfSave), s.font_xs().bold().gray(PAPER));
    let save_pad = t.pad(Insets::vh(0, 22), save_lbl);
    let save_btn = t.add(
        Node::row(0)
            .bg(INK)
            .border(0, 0, 18)
            .cross(Cross::Center)
            .action(action::SHELF_BOOKS_SAVE)
            .feedback(Feedback::Invert),
        [save_pad],
    );
    let save_btn = t.fixed(None, Some(68), Some(save_btn));

    let header = t.add(
        Node::row(12).cross(Cross::Center),
        [back, words, alpha_btn, save_btn],
    );
    let header = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);
    let rule = t.rule(2, RULE);

    let present_alphas = super::search::present_alphas(choices.iter().map(|c| c.title.as_str()));
    let mut row_nodes = Vec::new();
    let mut row_ids = Vec::new();
    for choice in choices {
        if let Some(letter) = alpha_filter {
            if super::search::alpha_bucket(&choice.title) != letter {
                continue;
            }
        }
        let idx = row_ids.len();
        row_ids.push(choice.id.clone());

        let check_box = if choice.selected {
            let tick = t.icon(Icon::Check, 34, PAPER);
            let box_ = t.add(
                Node::new(Kind::Align { x: 0.5, y: 0.5 })
                    .bg(INK)
                    .border(2, INK, 12),
                [tick],
            );
            t.fixed(Some(56), Some(56), Some(box_))
        } else {
            let box_ = t.add(Node::column(0).bg(PAPER).border(2, INK, 12), []);
            t.fixed(Some(56), Some(56), Some(box_))
        };

        let mut btp = Paragraph::plain(
            &choice.title,
            s.font_base().bold().line_height(1.25),
            Align::Left,
        );
        btp.style.max_lines = Some(1);
        let btitle = t.text(btp);

        let sub_text = if choice.author.trim().is_empty() {
            choice.format.clone()
        } else {
            format!("{} · {}", choice.author, choice.format)
        };
        let mut bmp = Paragraph::plain(
            &sub_text,
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Left,
        );
        bmp.style.max_lines = Some(1);
        let bmeta = t.text(bmp);

        let cover = Cover::new(&choice.title, &choice.author, s.family)
            .with_image(choice.cover.clone());
        let cover_node = t.custom(cover);
        let cover_box = t.fixed(Some(72), Some(96), Some(cover_node));
        let info = t.add(Node::column(6).cross(Cross::Start).flex(1), [btitle, bmeta]);
        let row_inner = t.add(
            Node::row(18).cross(Cross::Center),
            [check_box, cover_box, info],
        );
        let row_pad = t.pad(Insets::new(16, 20, 16, 20), row_inner);
        let card = t.add(
            Node::column(0)
                .bg(CARD)
                .border(if choice.selected { 2 } else { 0 }, INK, 20),
            [row_pad],
        );
        let card = t.fixed(None, Some(128), Some(card));
        let slot = (idx % action::PAGE_ACTION_SLOTS as usize) as ActionId;
        let row_btn = t.add(
            Node::new(Kind::MinSize(Size::new(0, MIN_TARGET)))
                .action(action::SHELF_BOOKS_TOGGLE_BASE + slot)
                .feedback(Feedback::Invert),
            [card],
        );
        row_nodes.push(row_btn);
    }

    let mut list_children = Vec::new();
    if row_nodes.is_empty() {
        let msg = match alpha_filter {
            Some(letter) => tf!(Msg::LibraryAlphaEmpty, letter = letter),
            None => tr(Msg::LibraryNoBooks).to_string(),
        };
        let empty = t.text(Paragraph::plain(&msg, s.ui().gray(INK_2), Align::Center));
        list_children.push(t.pad(Insets::vh(mm(10.0), Space::L), empty));
    } else {
        list_children.extend(row_nodes.iter().copied());
    }

    let pages_node = t.add(pages(16).flex(1), list_children);
    let list_pad = t.add(
        Node::new(Kind::Padding(Insets::new(
            20,
            home_margin(),
            0,
            home_margin(),
        )))
        .flex(1),
        [pages_node],
    );

    let prev = icon_button(t, Icon::ChevronLeft, 44, action::SHELF_BOOKS_PREV);
    let next = icon_button(t, Icon::ChevronRight, 44, action::SHELF_BOOKS_NEXT);
    let pager_label = t.text(Paragraph::plain(
        page_of(1, 1),
        s.font_sm().line_height(1.3),
        Align::Center,
    ));
    let center = t.add(Node::column(0).cross(Cross::Center).flex(1), [pager_label]);
    let pager_row = t.add(Node::row(0).cross(Cross::Center), [prev, center, next]);
    let pager = t.fixed(None, Some(MIN_TARGET), Some(pager_row));
    let pager = t.pad(Insets::new(0, home_margin(), 0, home_margin()), pager);

    let base = t.add(Node::column(0), [status_bar, header, rule, list_pad, pager]);
    let alpha_overlay = super::search::build_alpha_overlay(
        t,
        s,
        &super::search::AlphaOverlayConfig {
            selected: alpha_filter,
            present: present_alphas,
            action_close: action::ALPHA_CLOSE,
            action_all: action::ALPHA_ALL,
            action_letter_base: action::ALPHA_BASE,
        },
    );
    let root = t.add(Node::new(Kind::Stack), [base, alpha_overlay]);
    t.set_root(root);

    let initial_slots = (0..row_ids.len().min(action::PAGE_ACTION_SLOTS as usize))
        .map(|i| (i, i))
        .collect();
    let ui = ShelfBooksUi {
        list: pages_node,
        pager_label,
        prev: t.node(prev).children[0],
        next: t.node(next).children[0],
        alpha_overlay,
        alpha_open: false,
        row_ids,
        rows: row_nodes,
        visible_slots: std::cell::RefCell::new(initial_slots),
    };
    (root, ui)
}

/// Folder, series and custom shelves of a sample library, for the preview.
pub fn sample_items(books: &[Book], view: View) -> Vec<Item> {
    use std::collections::BTreeMap;
    match view {
        View::Books => books.iter().cloned().map(Item::Book).collect(),
        View::Shelves => {
            if books.is_empty() {
                Vec::new()
            } else {
                vec![
                    Item::Shelf {
                        id: "sample-favorites".into(),
                        name: "Favorites".into(),
                        books: books.len().min(4),
                        reading: books
                            .iter()
                            .take(4)
                            .filter(|b| b.status == Status::Reading)
                            .count(),
                    },
                    Item::Shelf {
                        id: "sample-classics".into(),
                        name: "Classics".into(),
                        books: books.len().min(3),
                        reading: books
                            .iter()
                            .take(3)
                            .filter(|b| b.status == Status::Reading)
                            .count(),
                    },
                ]
            }
        }
        View::Folders => {
            let mut folders: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
            let mut loose = Vec::new();
            for b in books {
                match &b.folder {
                    Some(f) => {
                        let e = folders.entry(f).or_default();
                        e.0 += 1;
                        e.1 += (b.status == Status::Reading) as usize;
                    }
                    None => loose.push(Item::Book(b.clone())),
                }
            }
            let mut items: Vec<Item> = folders
                .into_iter()
                .map(|(name, (books, reading))| Item::Folder {
                    name: name.into(),
                    books,
                    reading,
                })
                .collect();
            items.extend(loose);
            items
        }
        View::Series => {
            let mut series: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
            for b in books {
                if let Some((name, _)) = &b.series {
                    let e = series.entry(name).or_default();
                    e.0 += 1;
                    e.1 += (b.status == Status::Finished) as usize;
                }
            }
            series
                .into_iter()
                .map(|(name, (books, finished))| Item::Series {
                    name: name.into(),
                    books,
                    finished,
                })
                .collect()
        }
        View::Cloud => books
            .iter()
            .filter(|b| b.cloud_only || b.sync == CoverSyncState::Synced)
            .cloned()
            .map(Item::Book)
            .collect(),
    }
}

/// The series line of a library card: "Name · vol. n", or "Volume n"
/// inside the series' own view. A missing index arrives as 0 (and a 0 or
/// negative one numbers nothing), so it is never shown as "vol. 0": the
/// name alone, or no line inside the series.
fn series_label(name: &str, index: f32, in_series: bool) -> Option<String> {
    let numbered = index > 0.0;
    let n = series_number(index);
    match (in_series, numbered) {
        (true, true) => Some(tf!(Msg::LibraryVolume, n = n)),
        (true, false) => None,
        (false, true) => Some(tf!(Msg::LibrarySeriesVolume, series = name, n = n)),
        (false, false) => Some(name.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn series_index_zero_is_never_shown() {
        assert_eq!(
            series_label("Gazeta", 0.0, false).as_deref(),
            Some("Gazeta")
        );
        assert_eq!(series_label("Gazeta", 0.0, true), None);
        aristotle_i18n::with_language("en", || {
            assert_eq!(
                series_label("Dialogues", 3.0, false).as_deref(),
                Some("Dialogues · vol. 3")
            );
            assert_eq!(
                series_label("Dialogues", 2.5, true).as_deref(),
                Some("Volume 2.5")
            );
        });
        aristotle_i18n::with_language("pl", || {
            assert_eq!(
                series_label("Dialogi", 3.0, false).as_deref(),
                Some("Dialogi · tom 3")
            );
            assert_eq!(series_label("Dialogi", 3.0, true).as_deref(), Some("Tom 3"));
            assert_eq!(
                series_label("Dialogi", 2.5, true).as_deref(),
                Some("Tom 2,5")
            );
        });
    }
    use crate::geom::{SCREEN_HEIGHT, SCREEN_WIDTH};
    use crate::text::{FamilyId, Fonts};
    use crate::ui::Ui;

    fn ui_for(shelf: &Shelf) -> (Ui, Library) {
        let mut text = TextEngine::new(Fonts::embedded());
        let styles = Styles::new(FamilyId(0));
        let (tree, lib) = Library::build_shelf(&mut text, &styles, shelf);
        let mut ui = Ui::new(tree, text, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        ui.layout();
        lib.sync(&mut ui.tree);
        ui.render();
        (ui, lib)
    }

    fn home<'a>(items: &'a [Item], view: View, filter: Filter, covers: CoverMode) -> Shelf<'a> {
        Shelf {
            place: Place::Home { view, filter },
            hero: None,
            items,
            sort: "Recent",
            status: StatusLine {
                clock: "12:00",
                battery: Some(0.5),
                charging: false,
            },
            covers,
            layout: LibraryLayout::List,
            local_books_count: items.len(),
        }
    }

    #[test]
    fn shelves_follow_the_status() {
        let books = sample_books();
        let items = sample_items(&books, View::Books);
        let count = |f: Filter| books.iter().filter(|b| f.accepts(b)).count();
        assert_eq!(count(Filter::All), books.len());
        assert_eq!(
            count(Filter::Reading) + count(Filter::New) + count(Filter::Finished),
            books.len()
        );
        let (_, lib) = ui_for(&home(
            &items,
            View::Books,
            Filter::Finished,
            CoverMode::None,
        ));
        assert_eq!(lib.rows.len(), count(Filter::Finished));
    }

    #[test]
    fn folders_mirror_the_tree_with_loose_books_last() {
        let books = sample_books();
        let items = sample_items(&books, View::Folders);
        assert!(matches!(&items[0], Item::Folder { name, .. } if name == "Filozofia"));
        assert!(matches!(items.last(), Some(Item::Book(b)) if b.title == "Moby Dick"));
        let platon = items.iter().find_map(|i| match i {
            Item::Folder {
                name,
                books,
                reading,
            } if name == "Platon" => Some((*books, *reading)),
            _ => None,
        });
        assert_eq!(platon, Some((3, 2)));
        let (_, lib) = ui_for(&home(&items, View::Folders, Filter::All, CoverMode::None));
        assert_eq!(lib.rows.len(), items.len());
    }

    #[test]
    fn empty_library_still_builds_with_one_page() {
        let (ui, lib) = ui_for(&home(&[], View::Books, Filter::All, CoverMode::Cards));
        assert!(lib.rows.is_empty());
        assert_eq!(ui.tree.page(lib.list).1, 1);
    }

    #[test]
    fn photo_covers_only_when_asked() {
        let mut books = sample_books();
        // A black cover: the row's cover box turns dark only with photos.
        books[1].cover = Some(GrayImage::new(200, 300, vec![0; 200 * 300]));
        let items = sample_items(&books[1..2], View::Books);
        let dark = |covers| {
            let (ui, lib) = ui_for(&home(&items, View::Books, Filter::All, covers));
            let r = ui.tree.rect(lib.rows[0]);
            (r.y..r.bottom())
                .filter(|&y| ui.screen().get(r.x + 24 + 36, y) < 40)
                .count()
        };
        assert!(dark(CoverMode::Photos) > 80);
        assert!(dark(CoverMode::None) < 40);
        // A black cover fills the compact cell, so the whole screen
        // has thousands more dark pixels with
        // photos than with the generated card.
        let dark_grid = |covers| {
            let (ui, _) = ui_for(&Shelf {
                layout: LibraryLayout::Grid,
                ..home(&items, View::Books, Filter::All, covers)
            });
            let c = ui.screen();
            let mut n = 0;
            for y in 0..c.height as i32 {
                for x in 0..c.width as i32 {
                    n += usize::from(c.get(x, y) < 40);
                }
            }
            n
        };
        assert!(
            dark_grid(CoverMode::Photos) > dark_grid(CoverMode::Cards) + 30_000,
            "the grid draws the photo in the photos setting"
        );
        assert!(
            dark_grid(CoverMode::None) > dark_grid(CoverMode::Cards) + 30_000,
            "the grid still shows real covers when covers mode is none"
        );
    }

    #[test]
    fn plurals_follow_the_language() {
        aristotle_i18n::with_language("pl", || {
            assert_eq!(books_label(1), "1 książka");
            assert_eq!(books_label(3), "3 książki");
            assert_eq!(books_label(5), "5 książek");
            assert_eq!(books_label(12), "12 książek");
            assert_eq!(books_label(22), "22 książki");
        });
        aristotle_i18n::with_language("en", || {
            assert_eq!(books_label(1), "1 book");
            assert_eq!(books_label(22), "22 books");
        });
    }

    #[test]
    fn every_row_is_a_full_target() {
        let books = sample_books();
        for view in View::ALL {
            let items = sample_items(&books, view);
            let (ui, lib) = ui_for(&home(&items, view, Filter::All, CoverMode::Cards));
            for r in &lib.rows {
                let rect = ui.tree.rect(*r);
                if !rect.is_empty() {
                    assert!(rect.h >= MIN_TARGET, "{view:?}: {rect:?}");
                }
            }
        }
    }

    #[test]
    fn filters_keep_their_labels_and_touch_targets_on_narrow_screens() {
        for lang in ["en", "pl"] {
            aristotle_i18n::with_language(lang, || {
                for (width, height, dpi) in [
                    (800, 1200, 300),
                    (1072, 1448, 300),
                    (1236, 1648, 300),
                    (600, 800, 167),
                    (758, 1024, 212),
                ] {
                    let profile = crate::geom::Screen::new(width, height, dpi).unwrap();
                    for selected in Filter::ALL {
                        let mut text = TextEngine::new(Fonts::embedded());
                        let styles = Styles::new(FamilyId(0)).with_density(profile.density);
                        let shelf = home(&[], View::Books, selected, CoverMode::None);
                        let (tree, _) = Library::build_shelf_for_width(
                            &mut text,
                            &styles,
                            &shelf,
                            width as i32,
                        );
                        let mut ui = Ui::with_screen(tree, text, profile);
                        ui.layout();
                        for (i, f) in Filter::ALL.iter().enumerate() {
                            let action = action::FILTER + i as ActionId;
                            let id = (0..ui.tree.len())
                                .map(|n| NodeId(n as u32))
                                .find(|n| ui.tree.node(*n).action == Some(action))
                                .unwrap();
                            let rect = ui.tree.rect(id);
                            assert_eq!(rect.intersect(&ui.bounds()), Some(rect));
                            let style = if *f == selected {
                                styles.ui_bold()
                            } else {
                                styles.ui()
                            };
                            let label = ui.text.measure(f.label(), &style).ceil() as i32;
                            assert!(
                                rect.w
                                    >= label
                                        + 2 * profile.density.px(crate::components::CHIP_PADDING_X),
                                "{lang} {width}: {f:?} {rect:?}"
                            );
                            assert_eq!(ui.tree.hit(rect.center()), crate::tree::Hit::Target(id));
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn titles_and_pager_fit_on_screen() {
        let books = sample_books();
        let items = sample_items(&books, View::Books);
        let mut shelf = home(&items, View::Books, Filter::All, CoverMode::Cards);
        shelf.hero = Some(&books[0]);
        let (ui, lib) = ui_for(&shelf);
        let pager = ui.tree.rect(lib.next);
        assert!(pager.bottom() <= SCREEN_HEIGHT, "{pager:?}");
        assert!(ui.tree.page(lib.list).1 >= 2);
    }

    /// The library as the app builds it on a Kindle Oasis 2: the Moyue Cloud
    /// channel on, the scope segment above the shelf.
    fn ko2_shelf(layout: LibraryLayout, items: &[Item], lens: LibraryLens) -> (Ui, Library) {
        let screen = crate::geom::Screen::new(1264, 1680, 300).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let mut text = TextEngine::new(Fonts::embedded());
        let shelf = Shelf {
            place: Place::Home {
                view: View::Books,
                filter: Filter::All,
            },
            hero: None,
            items,
            sort: "Recent",
            status: StatusLine {
                clock: "12:00",
                battery: Some(0.5),
                charging: false,
            },
            covers: CoverMode::Cards,
            layout,
            local_books_count: items.len(),
        };
        let size = Size::new(screen.width as i32, screen.height as i32);
        let (tree, lib) = with_moyue_channel(|| {
            Library::build_shelf_with_options(
                &mut text,
                &styles,
                &shelf,
                size,
                ChannelVisibility::default(),
                LibraryOptions {
                    moyue_message: None,
                    alpha_filter: None,
                    lens,
                },
            )
        });
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        lib.sync(&mut ui.tree);
        (ui, lib)
    }

    /// The cloud book list and the local books are merged into one unified
    /// `墨阅书库` scope, with `已下载` as a filter chip inside the shelf.
    #[test]
    fn the_cloud_lens_narrows_the_one_shelf() {
        let items = vec![
            Item::Book(Book::new("本地一", "作者", 0.2)),
            Item::Book(
                Book::new("已同步", "作者", 0.5)
                    .with_source(BookSource::Moyue)
                    .with_sync(CoverSyncState::Synced),
            ),
            Item::Book(Book::new("仅云端", "作者", 0.0).with_cloud_only()),
            Item::Book(Book::new("本地二", "作者", 0.0)),
        ];
        let screen = crate::geom::Screen::new(1264, 1680, 300).unwrap();
        let build = |lens: LibraryLens| {
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let mut text = TextEngine::new(Fonts::embedded());
            let shelf = Shelf {
                place: Place::Home {
                    view: View::Books,
                    filter: Filter::All,
                },
                hero: None,
                items: &items,
                sort: "Recent",
                status: StatusLine {
                    clock: "12:00",
                    battery: Some(0.5),
                    charging: false,
                },
                covers: CoverMode::Cards,
                layout: LibraryLayout::Grid,
                local_books_count: 3,
            };
            with_moyue_channel(|| {
                Library::build_shelf_with_options(
                    &mut text,
                    &styles,
                    &shelf,
                    Size::new(1264, 1680),
                    ChannelVisibility::default(),
                    LibraryOptions {
                        moyue_message: None,
                        alpha_filter: None,
                        lens,
                    },
                )
            })
        };
        assert_eq!(build(LibraryLens::All).1.rows.len(), 4, "one merged shelf");
        assert_eq!(
            build(LibraryLens::Downloaded).1.rows.len(),
            3,
            "the downloaded lens drops the cloud-only book"
        );
        // Only two scope cells: 墨阅书库 (LENS+0) and 已下载 (LENS+1).
        let (tree, lib) = build(LibraryLens::Downloaded);
        let mut ui = Ui::with_screen(tree, TextEngine::new(Fonts::embedded()), screen);
        ui.layout();
        let actions: Vec<ActionId> = (0..ui.tree.len())
            .map(|i| NodeId(i as u32))
            .filter_map(|id| ui.tree.node(id).action)
            .collect();
        assert!(
            actions.contains(&action::LENS),
            "the unified moyue library cell"
        );
        assert!(
            !actions.contains(&(action::LENS + 1)),
            "downloaded is active"
        );
        assert!(
            !actions.contains(&action::MOYUE_LIBRARY),
            "no separate cloud tab"
        );
        assert!(actions.contains(&action::MOYUE_SYNC_ALL), "the upload");
        let (all_tree, _) = build(LibraryLens::All);
        let mut all_ui = Ui::with_screen(all_tree, TextEngine::new(Fonts::embedded()), screen);
        all_ui.layout();
        let all_actions: Vec<ActionId> = (0..all_ui.tree.len())
            .map(|i| NodeId(i as u32))
            .filter_map(|id| all_ui.tree.node(id).action)
            .collect();
        assert!(
            !all_actions.contains(&action::LENS),
            "unified moyue library is active"
        );
        assert!(
            all_actions.contains(&(action::LENS + 1)),
            "downloaded cell is live"
        );
        assert!(
            !all_actions.contains(&action::MOYUE_LIBRARY),
            "no separate cloud tab"
        );
        assert!(!ui.tree.rect(lib.rows[0]).is_empty());
        aristotle_i18n::with_language("zh", || {
            assert_eq!(LibraryLens::All.label(), "墨阅书库");
            assert_eq!(LibraryLens::Downloaded.label(), "已下载");
        });
    }

    /// The cover's top-left badge tells the three cloud states apart.
    #[test]
    fn the_cover_badge_tells_synced_pending_and_cloud_only_apart() {
        let states = [
            CoverSyncState::Synced,
            CoverSyncState::Pending,
            CoverSyncState::CloudOnly,
            CoverSyncState::Unsaved,
        ];
        assert_eq!(CoverSyncState::Synced.icon(), Icon::SquareCheck);
        assert_eq!(CoverSyncState::Pending.icon(), Icon::Sync);
        assert_eq!(CoverSyncState::CloudOnly.icon(), Icon::Download);
        // Every state has its own words, and the cloud-only one says what the
        // card will do when tapped.
        let labels: Vec<&str> = states.iter().map(|state| state.label()).collect();
        let unique: std::collections::HashSet<&&str> = labels.iter().collect();
        assert_eq!(unique.len(), states.len(), "{labels:?}");
        // The badge is painted: the same card with a different state has a
        // different top-left corner.
        let corner = |state: CoverSyncState| {
            let items = vec![Item::Book(Book::new("Cover", "作者", 0.0).with_sync(state))];
            let screen = crate::geom::Screen::new(600, 800, 167).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let mut text = TextEngine::new(Fonts::embedded());
            let shelf = Shelf {
                place: Place::Home {
                    view: View::Books,
                    filter: Filter::All,
                },
                hero: None,
                items: &items,
                sort: "Recent",
                status: StatusLine {
                    clock: "12:00",
                    battery: Some(0.5),
                    charging: false,
                },
                covers: CoverMode::Cards,
                layout: LibraryLayout::Grid,
                local_books_count: 1,
            };
            let (tree, lib) =
                with_moyue_channel(|| Library::build_shelf(&mut text, &styles, &shelf));
            let mut ui = Ui::with_screen(tree, text, screen);
            ui.layout();
            ui.render();
            let card = ui.tree.rect(lib.rows[0]);
            assert!(!card.is_empty(), "the card is on the page");
            let mut out = Vec::new();
            for y in card.y + 6..card.y + 44 {
                for x in card.x + 6..card.x + 44 {
                    out.push(ui.screen().get(x, y));
                }
            }
            out
        };
        let synced = corner(CoverSyncState::Synced);
        let pending = corner(CoverSyncState::Pending);
        let cloud = corner(CoverSyncState::CloudOnly);
        assert_ne!(synced, pending, "a tick is not two arrows");
        assert_ne!(pending, cloud, "two arrows are not a download");
        assert_ne!(synced, cloud);
    }

    /// FIX-KO2-CLOUD-QR-001 (#3): the 3-column shelf of a Kindle Oasis 2 fits
    /// two whole rows of three books, so the second row is never blank.
    #[test]
    fn ko2_grid_keeps_two_full_rows_of_three_on_the_first_page() {
        let books = sample_books();
        let items: Vec<Item> = books.iter().cloned().map(Item::Book).collect();
        assert!(items.len() >= 6);
        let (ui, lib) = ko2_shelf(LibraryLayout::Grid, &items, LibraryLens::All);
        let (page, pages) = ui.tree.page(lib.list);
        assert_eq!(page, 0);
        assert_eq!(
            pages,
            items.len().div_ceil(6),
            "six books a page on 1264x1680"
        );

        let page_rect = ui.tree.rect(lib.list);
        let rects: Vec<Rect> = lib.rows[..6].iter().map(|&row| ui.tree.rect(row)).collect();
        for (i, r) in rects.iter().enumerate() {
            assert!(
                r.w >= MIN_TARGET && r.h >= MIN_TARGET,
                "book {i} has no face: {r:?}"
            );
            assert!(
                r.y >= page_rect.y && r.bottom() <= page_rect.bottom(),
                "book {i} {r:?} leaves the page {page_rect:?}"
            );
        }
        // Three columns: three distinct left edges, one row of three.
        let mut xs: Vec<i32> = rects[..3].iter().map(|r| r.x).collect();
        xs.sort_unstable();
        xs.dedup();
        assert_eq!(xs.len(), 3, "three columns: {rects:?}");
        assert!(
            rects[..3].windows(2).all(|w| w[0].x < w[1].x),
            "the first row reads left to right: {rects:?}"
        );
        // Two rows: the first three share a top, so do the next three, and
        // the second row stands below the first.
        let top = rects[0].y;
        let second = rects[3].y;
        assert!(rects[..3].iter().all(|r| r.y == top), "{rects:?}");
        assert!(rects[3..].iter().all(|r| r.y == second), "{rects:?}");
        assert!(second > top + rects[0].h, "the rows meet: {rects:?}");
        // The seventh book opens the second page.
        assert!(
            lib.rows
                .get(6)
                .is_some_and(|&row| ui.tree.rect(row).is_empty()),
            "page one holds exactly six books"
        );
    }

    /// The same page with the cloud upload message under the header: the
    /// covers give way, the two rows stay.
    #[test]
    fn ko2_grid_keeps_two_rows_while_the_cloud_message_shows() {
        let books = sample_books();
        let items: Vec<Item> = books.iter().cloned().map(Item::Book).collect();
        let screen = crate::geom::Screen::new(1264, 1680, 300).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let mut text = TextEngine::new(Fonts::embedded());
        let shelf = Shelf {
            place: Place::Home {
                view: View::Books,
                filter: Filter::All,
            },
            hero: None,
            items: &items,
            sort: "Recent",
            status: StatusLine {
                clock: "12:00",
                battery: Some(0.5),
                charging: false,
            },
            covers: CoverMode::Cards,
            layout: LibraryLayout::Grid,
            local_books_count: items.len(),
        };
        let (tree, lib) = with_moyue_channel(|| {
            Library::build_shelf_with_options(
                &mut text,
                &styles,
                &shelf,
                Size::new(1264, 1680),
                ChannelVisibility::default(),
                LibraryOptions {
                    moyue_message: Some("已同步至墨阅云 12"),
                    alpha_filter: None,
                    lens: LibraryLens::All,
                },
            )
        });
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        lib.sync(&mut ui.tree);
        assert_eq!(
            ui.tree.page(lib.list).1,
            items.len().div_ceil(6),
            "the message line does not push the second row away"
        );
        let page_rect = ui.tree.rect(lib.list);
        for &row in &lib.rows[..6] {
            let r = ui.tree.rect(row);
            assert!(!r.is_empty() && r.bottom() <= page_rect.bottom(), "{r:?}");
        }
    }

    #[test]
    fn grid_layout_paginates_six_items_per_page() {
        let books = sample_books();
        let items = sample_items(&books, View::Books);
        let mut shelf = home(&items, View::Books, Filter::All, CoverMode::Cards);
        shelf.layout = LibraryLayout::Grid;
        let (mut ui, mut lib) = ui_for(&shelf);
        assert_eq!(lib.rows.len(), items.len());
        let expected_pages = items.len().div_ceil(6);
        let (page, count) = ui.tree.page(lib.list);
        assert_eq!(page, 0);
        assert_eq!(count, expected_pages);

        // Turn to page 2.
        assert!(lib.handle(&mut ui.tree, action::NEXT_PAGE));
        ui.layout();
        lib.sync(&mut ui.tree);
        assert_eq!(ui.tree.page(lib.list).0, 1);
    }

    #[test]
    fn grid_layout_folders_and_series() {
        let books = sample_books();
        for view in [View::Folders, View::Series] {
            let items = sample_items(&books, view);
            let mut shelf = home(&items, view, Filter::All, CoverMode::Cards);
            shelf.layout = LibraryLayout::Grid;
            let (ui, lib) = ui_for(&shelf);
            assert_eq!(lib.rows.len(), items.len());
            for r in &lib.rows {
                let rect = ui.tree.rect(*r);
                if !rect.is_empty() {
                    assert!(rect.h >= MIN_TARGET, "{view:?}: {rect:?}");
                    assert!(rect.w >= MIN_TARGET, "{view:?}: {rect:?}");
                }
            }
        }
    }

    #[test]
    fn list_layout_paginates_complete_rows() {
        let books = sample_books();
        let items = sample_items(&books, View::Books);
        let shelf = home(&items, View::Books, Filter::All, CoverMode::Cards);
        let (mut ui, mut lib) = ui_for(&shelf);
        assert_eq!(lib.rows.len(), items.len());
        let expected_pages = items.len().div_ceil(3);
        let (page, count) = ui.tree.page(lib.list);
        assert_eq!(page, 0);
        assert_eq!(count, expected_pages);

        // Turn to page 2.
        assert!(lib.handle(&mut ui.tree, action::NEXT_PAGE));
        ui.layout();
        lib.sync(&mut ui.tree);
        assert_eq!(ui.tree.page(lib.list).0, 1);
    }

    #[test]
    fn photo_loading_tracks_only_the_visible_page() {
        for (layout, per_page) in [(LibraryLayout::List, 3), (LibraryLayout::Grid, 6)] {
            let items: Vec<Item> = (0..200)
                .map(|i| Item::Book(Book::new(&format!("Book {i}"), "Test author", 0.0)))
                .collect();
            let mut shelf = home(&items, View::Books, Filter::All, CoverMode::Photos);
            shelf.layout = layout;
            let mut text = TextEngine::new(Fonts::embedded());
            let (tree, mut lib) =
                Library::build_shelf(&mut text, &Styles::new(FamilyId(0)), &shelf);
            let mut ui = Ui::new(tree, text, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
            ui.layout();
            lib.sync(&mut ui.tree);
            let mut eager_items = items.clone();
            for item in &mut eager_items {
                if let Item::Book(book) = item {
                    book.cover = Some(GrayImage::new(2, 2, vec![42; 4]));
                }
            }
            let mut eager_shelf = home(&eager_items, View::Books, Filter::All, CoverMode::Photos);
            eager_shelf.layout = layout;
            let (mut eager_ui, eager_lib) = ui_for(&eager_shelf);
            for page in [0, 1, 10, 0] {
                ui.tree.set_page(lib.list, page);
                ui.layout();
                let mut loaded = Vec::new();
                let mut weak = Vec::new();
                lib.update_covers(&mut ui.tree, |index| {
                    loaded.push(index);
                    let image = GrayImage::new(2, 2, vec![42; 4]);
                    weak.push(Rc::downgrade(&image.pixels));
                    Some(image)
                });
                assert_eq!(
                    loaded,
                    (page * per_page..(page + 1) * per_page).collect::<Vec<_>>()
                );
                ui.render();
                eager_ui.tree.set_page(eager_lib.list, page);
                eager_ui.render();
                assert!(
                    ui.screen() == eager_ui.screen(),
                    "{layout:?} page {page}, pixel differences {:?}",
                    ui.screen().diff_bounds(eager_ui.screen(), ui.bounds())
                );
                let photos = lib
                    .cover_nodes
                    .iter()
                    .filter(|(_, node)| ui.tree.widget::<Cover>(*node).unwrap().image.is_some())
                    .count();
                assert_eq!(photos, per_page);
                assert!(lib.handle(&mut ui.tree, action::NEXT_PAGE));
                ui.layout();
                lib.update_covers(&mut ui.tree, |_| None);
                assert!(weak.iter().all(|image| image.upgrade().is_none()));
            }
        }
    }

    #[test]
    fn alpha_filter_filters_local_books_and_toggles_overlay() {
        let books = sample_books();
        let items = sample_items(&books, View::Books);
        let shelf = home(&items, View::Books, Filter::All, CoverMode::Cards);
        let mut text = TextEngine::new(Fonts::embedded());
        let styles = Styles::new(FamilyId(0));
        let (tree, mut lib) = Library::build_shelf_with_options(
            &mut text,
            &styles,
            &shelf,
            Size::new(SCREEN_WIDTH, SCREEN_HEIGHT),
            ChannelVisibility::default(),
            LibraryOptions {
                moyue_message: None,
                alpha_filter: Some('H'),
                lens: LibraryLens::All,
            },
        );
        let mut ui = Ui::new(tree, text, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        ui.layout();
        // Only "紅樓夢" starts with pinyin initial H in sample_books().
        assert_eq!(lib.rows.len(), 1);
        assert!(!lib.alpha_open);
        assert!(lib.handle(&mut ui.tree, action::ALPHA_OPEN));
        assert!(lib.alpha_open);
        assert!(lib.handle(&mut ui.tree, action::ALPHA_CLOSE));
        assert!(!lib.alpha_open);
    }

    #[test]
    fn custom_shelf_view_and_management_screens_layout_cleanly() {
        let books = sample_books();
        let items = sample_items(&books, View::Shelves);
        for layout in [LibraryLayout::List, LibraryLayout::Grid] {
            let mut shelf = home(&items, View::Shelves, Filter::All, CoverMode::Cards);
            shelf.layout = layout;
            let (ui, lib) = ui_for(&shelf);
            assert_eq!(lib.rows.len(), items.len());
            assert!(
                (0..ui.tree.len())
                    .map(|n| NodeId(n as u32))
                    .any(|n| ui.tree.node(n).action == Some(action::SHELF_CREATE)),
                "New shelf button must be present in {layout:?}"
            );
        }

        // Inside a custom shelf: Manage books, Rename, Delete + delete confirm overlay.
        let book_items = sample_items(&books[..3], View::Books);
        let shelf = Shelf {
            place: Place::Shelf {
                id: "s1",
                name: "历史经典",
            },
            ..home(&book_items, View::Shelves, Filter::All, CoverMode::Cards)
        };
        let (mut ui, mut lib) = ui_for(&shelf);
        assert!(lib.delete_shelf_overlay.is_some());
        assert!(lib.handle(&mut ui.tree, action::SHELF_DELETE));
        assert!(lib.delete_shelf_open);
        assert!(lib.handle(&mut ui.tree, action::SHELF_DELETE_CANCEL));
        assert!(!lib.delete_shelf_open);

        // Shelf name editor & batch book picker screens.
        let mut t = Tree::new();
        let styles = Styles::new(FamilyId(0));
        let editor = ShelfNameEditor {
            keyboard: crate::keyboard::KeyboardState::new(),
            editing_shelf_id: None,
            error: None,
            attach_book_id: None,
        };
        build_shelf_name_screen(&mut t, &styles, &editor, &shelf.status);
        let mut ui_name = Ui::new(
            t,
            TextEngine::new(Fonts::embedded()),
            SCREEN_WIDTH as u32,
            SCREEN_HEIGHT as u32,
        );
        ui_name.layout();

        let mut t2 = Tree::new();
        let choices = vec![
            ShelfBookChoice {
                id: "1".into(),
                title: "紅樓夢".into(),
                author: "曹雪芹".into(),
                format: "EPUB".into(),
                selected: true,
                cover: None,
            },
            ShelfBookChoice {
                id: "2".into(),
                title: "Lalka".into(),
                author: "Bolesław Prus".into(),
                format: "EPUB".into(),
                selected: false,
                cover: None,
            },
        ];
        let (_root, books_ui) = build_shelf_books_screen(
            &mut t2,
            &styles,
            "历史经典",
            &choices,
            Some('H'),
            &shelf.status,
        );
        assert_eq!(books_ui.row_ids, vec!["1"]);
    }

    #[test]
    fn paginated_action_ids_never_collide_beyond_50k_items() {
        // Verify bounded slot math at the old `50_000` (`ITEM_MORE`) collision boundary.
        let styles = Styles::new(FamilyId(0));
        let sample = Book::new("Boundary", "Author", 0.25);
        for row_idx in [49_900usize, 50_000, 50_050] {
            let slot = (row_idx % action::PAGE_ACTION_SLOTS as usize) as ActionId;
            let mut t = Tree::new();
            let (_row, _) = Library::book_row(
                &mut t,
                &styles,
                &sample,
                CoverMode::None,
                false,
                (slot, action::ITEM + slot),
                None,
            );
            let actions: Vec<ActionId> = (0..t.len())
                .filter_map(|n| t.node(NodeId(n as u32)).action)
                .collect();
            assert!(actions.contains(&(action::ITEM + slot)));
            assert!(actions.contains(&(action::ITEM_MORE + slot)));
            for &act in &actions {
                assert!(
                    (action::ITEM..action::ITEM + action::PAGE_ACTION_SLOTS).contains(&act)
                        || (action::ITEM_MORE..action::ITEM_MORE + action::PAGE_ACTION_SLOTS)
                            .contains(&act),
                    "unexpected action id {act}"
                );
            }
        }

        // End-to-end wrap-around past `2 * PAGE_ACTION_SLOTS` in both List and Grid layouts,
        // including filtered items where original item index != built row index.
        let items: Vec<Item> = (0..135)
            .map(|i| {
                // First 5 items are Finished so Filter::New shifts row_targets by +5.
                let progress = if i < 5 { 1.0 } else { 0.0 };
                Item::Book(Book::new(&format!("Book {i:03}"), "Author", progress))
            })
            .collect();

        for layout in [LibraryLayout::List, LibraryLayout::Grid] {
            let mut shelf = home(&items, View::Books, Filter::New, CoverMode::None);
            shelf.layout = layout;
            let (mut ui, lib) = ui_for(&shelf);
            lib.sync(&mut ui.tree);
            // Built row 0 corresponds to original item index 5.
            assert_eq!(lib.item_index(action::ITEM), Some(5));
            if layout == LibraryLayout::List {
                assert_eq!(lib.more_index(action::ITEM_MORE), Some(5));
            }

            let (_, count) = ui.tree.page(lib.list);
            assert!(count > 1);
            ui.tree.set_page(lib.list, count - 1);
            ui.layout();
            lib.sync(&mut ui.tree);

            // Built row 129 (orig 134) wraps to slot 1 — always on the last page and
            // must decode to original item 134, never to row 1 (orig 6).
            let slot_129 = (129 % action::PAGE_ACTION_SLOTS as usize) as ActionId;
            assert_eq!(lib.item_index(action::ITEM + slot_129), Some(134));
            if layout == LibraryLayout::List {
                assert_eq!(lib.more_index(action::ITEM_MORE + slot_129), Some(134));
            }

            // Built row 128 (orig 133) wraps to slot 0; check whichever page holds it
            // (last page or penultimate page depending on rows-per-page).
            if ui.tree.rect(lib.rows[128]).is_empty() {
                ui.tree.set_page(lib.list, count - 2);
                ui.layout();
                lib.sync(&mut ui.tree);
            }
            assert!(!ui.tree.rect(lib.rows[128]).is_empty());
            let slot_128 = (128 % action::PAGE_ACTION_SLOTS as usize) as ActionId;
            assert_eq!(lib.item_index(action::ITEM + slot_128), Some(133));
            if layout == LibraryLayout::List {
                assert_eq!(lib.more_index(action::ITEM_MORE + slot_128), Some(133));
            }
        }

        // ShelfBooksUi batch picker wrap-around across pages.
        let choices: Vec<ShelfBookChoice> = (0..130)
            .map(|i| ShelfBookChoice {
                id: format!("book-{i}"),
                title: format!("Title {i}"),
                author: "Author".into(),
                format: "EPUB".into(),
                selected: false,
                cover: None,
            })
            .collect();
        let mut t = Tree::new();
        let status = StatusLine {
            clock: "12:00",
            battery: Some(0.5),
            charging: false,
        };
        let (_root, books_ui) =
            build_shelf_books_screen(&mut t, &styles, "Shelf", &choices, None, &status);
        let mut ui = Ui::new(
            t,
            TextEngine::new(Fonts::embedded()),
            SCREEN_WIDTH as u32,
            SCREEN_HEIGHT as u32,
        );
        ui.layout();
        books_ui.sync(&mut ui.tree);
        assert_eq!(
            books_ui.book_id_for_action(action::SHELF_BOOKS_TOGGLE_BASE),
            Some("book-0")
        );

        let (_, count) = ui.tree.page(books_ui.list);
        assert!(count > 1);
        ui.tree.set_page(books_ui.list, count - 1);
        ui.layout();
        books_ui.sync(&mut ui.tree);
        let slot_128 = (128 % action::PAGE_ACTION_SLOTS as usize) as ActionId;
        let slot_129 = (129 % action::PAGE_ACTION_SLOTS as usize) as ActionId;
        assert_eq!(
            books_ui.book_id_for_action(action::SHELF_BOOKS_TOGGLE_BASE + slot_128),
            Some("book-128")
        );
        assert_eq!(
            books_ui.book_id_for_action(action::SHELF_BOOKS_TOGGLE_BASE + slot_129),
            Some("book-129")
        );
    }

    #[test]
    fn unified_source_menu_omits_downloaded_and_local_split() {
        fn collect_texts(tree: &Tree, node: NodeId, out: &mut Vec<String>) {
            if let Kind::Text { para, .. } = &tree.node(node).kind {
                let s: String = para.spans.iter().map(|sp| sp.text.as_str()).collect();
                out.push(s);
            }
            for &child in &tree.node(node).children {
                collect_texts(tree, child, out);
            }
        }

        aristotle_i18n::with_language("zh", || {
            let screen = crate::geom::Screen::new(1264, 1680, 300).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let mut text = TextEngine::new(Fonts::embedded());
            let mut all_channels = ChannelVisibility::readest_and_weread(true, true);
            all_channels.jianguoyun = true;

            with_booksource_channel(true, || {
                with_zlibrary_channel(true, || {
                    // 1. Main library with external channels: top bar has 墨阅书库 + external
                    // sources, never 已下载 / 墨阅云 / 本地.
                    let items = vec![
                        Item::Book(Book::new("本地", "作者", 0.1)),
                        Item::Book(Book::new("云端", "作者", 0.0).with_cloud_only()),
                    ];
                    let shelf = Shelf {
                        place: Place::Home {
                            view: View::Books,
                            filter: Filter::All,
                        },
                        hero: None,
                        items: &items,
                        sort: "Recent",
                        status: StatusLine {
                            clock: "12:00",
                            battery: Some(0.5),
                            charging: false,
                        },
                        covers: CoverMode::Cards,
                        layout: LibraryLayout::List,
                        local_books_count: 1,
                    };
                    let (tree, _lib) = with_moyue_channel(|| {
                        Library::build_shelf_with_options(
                            &mut text,
                            &styles,
                            &shelf,
                            Size::new(1264, 1680),
                            all_channels,
                            LibraryOptions {
                                moyue_message: None,
                                alpha_filter: None,
                                lens: LibraryLens::All,
                            },
                        )
                    });
                    let mut ui = Ui::with_screen(tree, TextEngine::new(Fonts::embedded()), screen);
                    ui.layout();

                    // Check that the 已下载 chip is visible inside the filter bar (List layout).
                    let downloaded_chip = (0..ui.tree.len())
                        .map(|i| NodeId(i as u32))
                        .find(|&n| ui.tree.node(n).action == Some(action::LENS + 1))
                        .expect("已下载 filter chip must exist in Place::Home");
                    assert!(!ui.tree.rect(downloaded_chip).is_empty());

                    // Check segment_control_scope directly: no 已下载 in top bar.
                    let mut seg_tree = Tree::new();
                    let seg_root = with_moyue_channel(|| {
                        segment_control_scope(
                            &mut seg_tree,
                            &styles,
                            LibraryLens::Downloaded,
                            Some(action::CLOUD_LIBRARY),
                            Some(action::WEREAD_LIBRARY),
                            Some(action::JIANGUOYUN_LIBRARY),
                            all_channels,
                        )
                    });
                    let mut labels = Vec::new();
                    collect_texts(&seg_tree, seg_root, &mut labels);
                    assert_eq!(labels.first().map(String::as_str), Some("墨阅书库"));
                    assert!(!labels.iter().any(|l| l == "已下载"));
                    assert!(!labels.iter().any(|l| l.contains("墨阅云")));
                    assert!(!labels.iter().any(|l| l.contains("本地")));

                    // 2. External source screens calling segment_control_channels under
                    // with_moyue_channel: only 墨阅书库 + external sources, no 墨阅云 / 本地 split.
                    const BACK_HOME: ActionId = 9999;
                    for selected in [
                        Segment::Cloud,
                        Segment::Weread,
                        Segment::Jianguoyun,
                        Segment::BookSource,
                        Segment::ZLibrary,
                    ] {
                        let mut ch_tree = Tree::new();
                        let ch_root = with_moyue_channel(|| {
                            segment_control_channels(
                                &mut ch_tree,
                                &styles,
                                42,
                                selected,
                                Some(BACK_HOME),
                                (selected != Segment::Cloud).then_some(action::CLOUD_LIBRARY),
                                (selected != Segment::Weread).then_some(action::WEREAD_LIBRARY),
                                (selected != Segment::Jianguoyun)
                                    .then_some(action::JIANGUOYUN_LIBRARY),
                                all_channels,
                            )
                        });
                        let mut ch_labels = Vec::new();
                        collect_texts(&ch_tree, ch_root, &mut ch_labels);
                        assert_eq!(
                            ch_labels.first().map(String::as_str),
                            Some("墨阅书库"),
                            "{selected:?}: {ch_labels:?}"
                        );
                        assert!(!ch_labels.iter().any(|l| l == "已下载"));
                        assert!(!ch_labels.iter().any(|l| l.contains("墨阅云")));
                        assert!(!ch_labels.iter().any(|l| l.contains("本地")));
                        let back_node = (0..ch_tree.len())
                            .map(|i| NodeId(i as u32))
                            .find(|&n| ch_tree.node(n).action == Some(BACK_HOME));
                        assert!(
                            back_node.is_some(),
                            "{selected:?}: 墨阅书库 cell must trigger local back action"
                        );
                    }
                });
            });
        });
    }

    #[test]
    fn alpha_and_sync_header_buttons_have_identical_height() {
        let screen = crate::geom::Screen::new(1264, 1680, 300).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let mut text = TextEngine::new(Fonts::embedded());
        let items = vec![Item::Book(Book::new("书名", "作者", 0.25))];
        let shelf = Shelf {
            place: Place::Home {
                view: View::Books,
                filter: Filter::All,
            },
            hero: None,
            items: &items,
            sort: "Recent",
            status: StatusLine {
                clock: "12:00",
                battery: Some(0.8),
                charging: false,
            },
            covers: CoverMode::Cards,
            layout: LibraryLayout::Grid,
            local_books_count: 1,
        };
        let (tree, _) = with_moyue_channel(|| {
            Library::build_shelf_with_theme(
                &mut text,
                &styles,
                &shelf,
                Size::new(1264, 1680),
                ChannelVisibility::default(),
                LibraryOptions {
                    moyue_message: None,
                    alpha_filter: None,
                    lens: LibraryLens::All,
                },
                None,
            )
        });
        let mut ui = Ui::with_screen(tree, TextEngine::new(Fonts::embedded()), screen);
        ui.layout();

        let alpha_node = (0..ui.tree.len())
            .map(|i| NodeId(i as u32))
            .find(|&n| ui.tree.node(n).action == Some(action::ALPHA_OPEN))
            .expect("A-Z button must exist in library header");
        let sync_node = (0..ui.tree.len())
            .map(|i| NodeId(i as u32))
            .find(|&n| ui.tree.node(n).action == Some(action::MOYUE_SYNC_ALL))
            .expect("Sync button must exist in library header");

        let alpha_rect = ui.tree.rect(alpha_node);
        let sync_rect = ui.tree.rect(sync_node);
        assert!(!alpha_rect.is_empty());
        assert!(!sync_rect.is_empty());
        assert_eq!(
            alpha_rect.h, sync_rect.h,
            "alpha button height ({}) must match sync button height ({})",
            alpha_rect.h, sync_rect.h
        );
    }
}
