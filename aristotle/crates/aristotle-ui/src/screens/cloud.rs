// SPDX-License-Identifier: AGPL-3.0-or-later
//! The cloud shelf: the books of a Readest account, and their download
//! state.
//!
//! It shares the library's frame: the status line, the title with the
//! "Local / Cloud" segmented control, the list of four cards a page, and
//! the pager. A card shows the typographic cover, title, author, format and
//! the cloud reading progress; the button on its right downloads the book
//! or opens the copy already on the device.
//!
//! The screen is a view over data the app owns: the books, the account and
//! the download in flight. It only keeps the nodes it updates in place
//! (the pager).

use super::icon_button;
use super::library::{
    list_insets, page_of, segment_control_channels, status_line, ChannelVisibility, Segment,
    StatusLine,
};
use crate::geom::{mm, Insets, Size, MIN_TARGET};
use crate::icons::Icon;
use crate::input::Direction;
use crate::text::{Align, Paragraph, TextEngine};
use crate::theme::{home_margin, Styles, CARD, INK, INK_2, INK_MID, PAPER, RULE};
use crate::tree::{pages, ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};
use crate::widgets::{Cover, CoverMark, GrayImage};
use aristotle_i18n::{tf, tr, Msg};

pub mod action {
    /// Sign out of the Moyue Cloud account.
    pub const MOYUE_SIGN_OUT: u32 = 69_930;
    /// Switch from the primary shelf to the Readest shelf.
    pub const MOYUE_TO_READEST: u32 = 69_931;
    /// Start or regenerate an 8-character Moyue Cloud device pairing code.
    pub const MOYUE_PAIR: u32 = 69_932;
    /// Manually poll the active Moyue Cloud device pairing code.
    pub const MOYUE_PAIR_POLL: u32 = 69_933;
    /// Cancel active Moyue Cloud device pairing.
    pub const MOYUE_PAIR_CANCEL: u32 = 69_934;
    /// Trigger immediate Moyue Cloud reading progress push/pull sync.
    pub const MOYUE_SYNC_PROGRESS: u32 = 69_935;
    /// Upload local books to Moyue Cloud from the Moyue Cloud panel.
    pub const MOYUE_UPLOAD_LOCAL: u32 = 69_936;
    use crate::tree::ActionId;

    /// The "local" cell of the segmented control.
    pub const LOCAL: ActionId = 1;
    /// Ask the account for the list again.
    pub const SYNC: ActionId = 2;
    /// The guide shown when nobody is signed in.
    pub const LOGIN: ActionId = 3;
    /// The "WeRead" cell of the segmented control.
    pub const WEREAD: ActionId = 4;
    /// The "Nutstore" cell of the segmented control.
    pub const JIANGUOYUN: ActionId = 5;
    /// Open search for the Readest cloud library.
    pub const SEARCH: ActionId = 6;
    /// Open the A–Z / `#` alphabet index overlay.
    pub const ALPHA_OPEN: ActionId = 7;
    /// Close the A–Z / `#` alphabet index overlay.
    pub const ALPHA_CLOSE: ActionId = 8;
    /// Clear the active A–Z / `#` letter filter.
    pub const ALPHA_ALL: ActionId = 9;
    /// `FILTER + i` selects `CloudFilter::ALL[i]`.
    pub const FILTER: ActionId = 10;
    pub const PREV_PAGE: ActionId = 20;
    pub const NEXT_PAGE: ActionId = 21;
    /// `ALPHA_BASE + i` selects `ALPHA_BUCKETS[i]` (`0..27`).
    pub const ALPHA_BASE: ActionId = 40;
    /// Bounded number of page-relative row action slots (`0..PAGE_ACTION_SLOTS`).
    ///
    /// Every rendered page fits far fewer than 64 rows, so mapping row `i` to
    /// `i % PAGE_ACTION_SLOTS` keeps every row's action id strictly inside
    /// `[ITEM, ITEM + PAGE_ACTION_SLOTS)` or `[CANCEL, CANCEL + PAGE_ACTION_SLOTS)`
    /// regardless of total library size (including >10k books).
    pub const PAGE_ACTION_SLOTS: ActionId = 64;
    /// `ITEM + slot` downloads or opens the visible row bound to `slot`.
    pub const ITEM: ActionId = 100;
    /// `CANCEL + slot` stops the download of the visible row bound to `slot`.
    pub const CANCEL: ActionId = 10_000;
}

/// What the cloud list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudFilter {
    #[default]
    All,
    NotDownloaded,
    Downloaded,
}

impl CloudFilter {
    pub const ALL: [CloudFilter; 3] = [
        CloudFilter::All,
        CloudFilter::NotDownloaded,
        CloudFilter::Downloaded,
    ];

    pub fn label(self) -> &'static str {
        tr(match self {
            CloudFilter::All => Msg::CloudFilterAll,
            CloudFilter::NotDownloaded => Msg::CloudFilterNotDownloaded,
            CloudFilter::Downloaded => Msg::CloudFilterDownloaded,
        })
    }

    pub fn accepts(self, book: &CloudBook) -> bool {
        match self {
            CloudFilter::All => true,
            CloudFilter::NotDownloaded => !book.downloaded,
            CloudFilter::Downloaded => book.downloaded,
        }
    }
}

/// Download state of one cloud book.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudBookState {
    #[default]
    NotDownloaded,
    Downloading,
    Downloaded,
    Failed,
}

/// One book on the cloud shelf.
#[derive(Clone, Debug)]
pub struct CloudBook {
    /// The book's partial MD5, the key the app downloads and opens by.
    pub hash: String,
    pub title: String,
    pub author: String,
    pub format: String,
    /// Cloud reading progress as `[current, total]` pages, when known.
    pub progress: Option<(u32, u32)>,
    /// Explicit finished-reading flag (from local status or cloud `reading_status`).
    pub finished: bool,
    pub state: CloudBookState,
    /// Download progress, 0.0 to 1.0, while `state` is `Downloading`.
    pub progress_fraction: f32,
    /// The server gave a total size, so `progress_fraction` means something.
    pub progress_known: bool,
    pub downloaded: bool,
    /// The book's cover, when one is available.
    pub cover: Option<GrayImage>,
}

impl CloudBook {
    pub fn new(title: &str, author: &str, format: &str) -> Self {
        Self {
            hash: String::new(),
            title: title.into(),
            author: author.into(),
            format: format.into(),
            progress: None,
            finished: false,
            state: CloudBookState::NotDownloaded,
            progress_fraction: 0.0,
            progress_known: true,
            downloaded: false,
            cover: None,
        }
    }

    pub fn mark(&self) -> CoverMark {
        CoverMark::default()
    }
}

/// Extra Moyue Cloud panel state shown in the dedicated Moyue Cloud screen.
#[derive(Clone, Debug, Default)]
pub struct MoyuePanel<'a> {
    /// Display host of the configured Moyue Cloud service (e.g. `me.chen-cn.top`).
    pub origin_label: &'a str,
    /// Signed-in Moyue Cloud account email, when available.
    pub account_email: Option<&'a str>,
    /// Cloud storage usage `(used_bytes, quota_bytes)`, when loaded.
    pub quota: Option<(u64, u64)>,
    /// Active 8-character pairing code (e.g. `2345-ABCD`) during device pairing.
    pub pair_code: Option<&'a str>,
    /// Whether a pairing start or poll request is currently in flight.
    pub pair_loading: bool,
    /// Status or error text related to device pairing.
    pub pair_message: Option<&'a str>,
    /// Whether a progress sync or local upload is currently running.
    pub syncing: bool,
}

/// Everything the cloud shelf shows.
pub struct CloudView<'a> {
    pub status: StatusLine<'a>,
    pub signed_in: bool,
    /// Total cloud books, before the filter.
    pub book_count: usize,
    /// The local library's count, for the "Local" segment.
    pub local_books_count: usize,
    /// When the list was last fetched, in words.
    pub last_sync: Option<&'a str>,
    /// The list came from the cache on disk.
    pub offline: bool,
    pub filter: CloudFilter,
    pub loading: bool,
    /// A failure or a hint shown above the list.
    pub message: Option<&'a str>,
    pub books: &'a [CloudBook],
}

/// Handles to the nodes the screen updates in place.
pub struct CloudUi {
    pub list: NodeId,
    pub pager_label: NodeId,
    pub prev: NodeId,
    pub next: NodeId,
    /// Node of each list row, for tests and the preview.
    pub rows: Vec<NodeId>,
    /// The books the rows were built from, in the order they were drawn.
    pub row_books: CloudRows,
    /// `(slot, global_row_index)` pairs currently visible on the active page.
    visible_slots: std::cell::RefCell<Vec<(usize, usize)>>,
    /// A–Z / `#` alphabet index overlay root.
    pub alpha_overlay: NodeId,
    /// Whether the alphabet index overlay is open.
    pub alpha_open: bool,
}

/// The books the current screen drew, in the order it drew them.
///
/// Row actions carry a position in this list, and the app keeps the same
/// list beside the screen. A tap is then resolved against what the reader
/// sees, never against a freshly filtered list where the same position could
/// be another book after a download or a scan changed the library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudRows {
    order: Vec<String>,
}

impl CloudRows {
    pub fn new(order: Vec<String>) -> Self {
        Self { order }
    }

    /// The books' hashes, in drawing order.
    pub fn order(&self) -> &[String] {
        &self.order
    }

    /// The book `id` points at, when it is a row action from `base`.
    pub fn target(&self, base: ActionId, id: ActionId) -> Option<&str> {
        let index = id.checked_sub(base)? as usize;
        self.order.get(index).map(String::as_str)
    }
}

fn cloud_badge(t: &mut Tree) -> NodeId {
    let icon = t.icon(Icon::Storage, 44, PAPER);
    let aligned = t.align(0.5, 0.5, icon);
    let badge = t.add(Node::column(0).bg(INK).border(0, 0, 20), [aligned]);
    t.fixed(Some(76), Some(76), Some(badge))
}

fn filter_chips(t: &mut Tree, s: &Styles, filter: CloudFilter) -> NodeId {
    let mut chips = Vec::new();
    for (i, f) in CloudFilter::ALL.iter().enumerate() {
        chips.push(crate::components::chip(
            t,
            s,
            f.label(),
            *f == filter,
            action::FILTER + i as ActionId,
        ));
    }
    t.add(Node::row(16).cross(Cross::Center), chips)
}

fn state_label(book: &CloudBook) -> String {
    match book.state {
        CloudBookState::NotDownloaded => tr(Msg::CloudNotDownloaded).to_string(),
        CloudBookState::Downloaded => tr(Msg::CloudDownloaded).to_string(),
        CloudBookState::Downloading => downloading_label(book),
        CloudBookState::Failed => tr(Msg::CloudRetry).to_string(),
    }
}

fn downloading_label(book: &CloudBook) -> String {
    if book.progress_known {
        tf!(
            Msg::CloudDownloading,
            percent = format!("{:.0}", (book.progress_fraction * 100.0).floor())
        )
    } else {
        tr(Msg::CloudDownloadingUnknown).to_string()
    }
}

fn progress_label(book: &CloudBook) -> String {
    if book.finished {
        return tr(Msg::CloudProgressFinished).to_string();
    }
    match book.progress {
        // A `[1, 1]` pair without an explicit `finished` flag is an initial/unpaginated
        // Readest placeholder (page 1 of 1), not a completed book.
        Some((current, total)) if total > 1 && current > 0 => {
            if current >= total {
                tr(Msg::CloudProgressFinished).to_string()
            } else {
                let percent = ((current as f32 * 100.0 / total as f32).floor() as u32).clamp(1, 99);
                tf!(Msg::CloudProgress, percent = percent)
            }
        }
        _ => tr(Msg::CloudProgressUnread).to_string(),
    }
}

/// The button at the right of a card: download, progress, retry or open.
fn cloud_action(t: &mut Tree, s: &Styles, book: &CloudBook, index: usize) -> NodeId {
    let slot = (index % action::PAGE_ACTION_SLOTS as usize) as ActionId;
    let id = action::ITEM + slot;
    match book.state {
        CloudBookState::Downloading => {
            // The prototype has no cancel control here; this text button sits
            // in the same place as the other row buttons, at the 64 px
            // minimum touch target QA-101 asks for (kept by the Leader's
            // COVER-003 rework).
            let label = t.label(&downloading_label(book), s.font_xs().line_height(1.2));
            let mut items = vec![label];
            if book.progress_known {
                let bar = t.custom(super::library::RoundedBar {
                    value: book.progress_fraction,
                    height: 10,
                    track_gray: PAPER,
                });
                let bar = t.fixed(Some(248), Some(10), Some(bar));
                items.push(bar);
            }
            let cancel_label = t.label(tr(Msg::CommonCancel), s.font_xs().bold());
            let cancel_pad = t.pad(Insets::vh(0, 20), cancel_label);
            let cancel = t.button(
                Node::plain().border(2, INK, 18),
                cancel_pad,
                action::CANCEL + slot,
            );
            let cancel = t.fixed(Some(160), Some(64), Some(cancel));
            items.push(cancel);
            t.add(Node::column(10).cross(Cross::End), items)
        }
        CloudBookState::Downloaded => {
            let check = t.icon(Icon::Check, 28, PAPER);
            let label = t.label(tr(Msg::CloudOpen), s.font_sm().bold().gray(PAPER));
            let row = t.add(Node::row(10).cross(Cross::Center), [check, label]);
            let pad = t.pad(Insets::vh(0, 24), row);
            let button = t.button(Node::plain().bg(INK).border(0, 0, 20), pad, id);
            t.fixed(Some(248), Some(80), Some(button))
        }
        CloudBookState::NotDownloaded | CloudBookState::Failed => {
            let label_text = if book.state == CloudBookState::Failed {
                tr(Msg::CloudRetry)
            } else {
                tr(Msg::CloudDownload)
            };
            let icon = if book.state == CloudBookState::Failed {
                Icon::Refresh
            } else {
                Icon::Download
            };
            let icon = t.icon(icon, 28, INK);
            let label = t.label(label_text, s.font_sm());
            let row = t.add(Node::row(10).cross(Cross::Center), [icon, label]);
            let pad = t.pad(Insets::vh(0, 24), row);
            let button = t.button(Node::plain().border(2, INK, 20), pad, id);
            t.fixed(Some(248), Some(80), Some(button))
        }
    }
}

/// The books shown for `filter`, in the order the shelf draws them.
fn shown_books(books: &[CloudBook], filter: CloudFilter) -> Vec<&CloudBook> {
    books.iter().filter(|b| filter.accepts(b)).collect()
}

/// The books shown for `filter` and optional A–Z / `#` bucket.
fn shown_books_with_alpha(
    books: &[CloudBook],
    filter: CloudFilter,
    alpha_filter: Option<char>,
) -> Vec<&CloudBook> {
    books
        .iter()
        .filter(|b| {
            filter.accepts(b)
                && alpha_filter.is_none_or(|ch| super::search::alpha_bucket(&b.title) == ch)
        })
        .collect()
}

fn book_row(t: &mut Tree, s: &Styles, book: &CloudBook, index: usize, moyue: bool) -> NodeId {
    let cover = Cover::new(&book.title, &book.author, s.family)
        .with_mark(book.mark())
        .with_source_tag(if moyue {
            super::moyue::name()
        } else {
            super::library::BookSource::Readest.label()
        })
        .with_image(book.cover.clone());
    let cover_node = t.custom(cover);
    let cover_box = t.fixed(Some(108), Some(144), Some(cover_node));

    let mut tp = Paragraph::plain(
        &book.title,
        s.font_base().bold().line_height(1.25),
        Align::Left,
    );
    tp.style.max_lines = Some(1);
    let title = t.text(tp);

    let mut mp = Paragraph::plain(
        format!("{} · {}", book.author, book.format),
        s.font_xs().gray(INK_MID).line_height(1.3),
        Align::Left,
    );
    mp.style.max_lines = Some(1);
    let meta = t.text(mp);

    let progress = t.label(
        &format!("{} · {}", progress_label(book), state_label(book)),
        s.font_xs().gray(INK_2).line_height(1.3),
    );

    let info = t.add(
        Node::column(8).cross(Cross::Start).flex(1),
        [title, meta, progress],
    );
    let button = cloud_action(t, s, book, index);

    let row = t.add(
        Node::row(24).cross(Cross::Center),
        [cover_box, info, button],
    );
    let pad = t.pad(Insets::new(18, 24, 18, 24), row);
    let card = t.add(Node::column(0).bg(CARD).border(0, 0, 24), [pad]);
    let card = t.fixed(None, Some(215), Some(card));
    t.add(Node::new(Kind::MinSize(Size::new(0, MIN_TARGET))), [card])
}

fn empty_message(
    t: &mut Tree,
    s: &Styles,
    view: &CloudView,
    alpha_filter: Option<char>,
    moyue: Option<&MoyuePanel>,
) -> NodeId {
    if let Some(panel) = moyue.filter(|_| !view.signed_in) {
        let origin = if panel.origin_label.is_empty() {
            "me.chen-cn.top"
        } else {
            panel.origin_label
        };
        let mut children = Vec::new();
        if panel.pair_code.is_some() || panel.pair_loading {
            let heading = t.text(Paragraph::plain(
                super::moyue::text("8 位配对码登录", "Device Pairing Code"),
                s.ui().bold().gray(INK),
                Align::Center,
            ));
            children.push(heading);
            let code_text = panel.pair_code.unwrap_or_else(|| {
                super::moyue::text("正在获取配对码…", "Requesting pairing code…")
            });
            let code_label = t.text(Paragraph::plain(
                code_text,
                s.font_lg().bold().gray(INK).tracking(6.0),
                Align::Center,
            ));
            let code_pad = t.pad(Insets::vh(20, 32), code_label);
            let code_box = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [code_pad]);
            children.push(t.gap(1, 16));
            children.push(code_box);
            let hint_str = panel.pair_message.map(str::to_owned).unwrap_or_else(|| {
                format!(
                    "{} · {origin}",
                    super::moyue::text(
                        "请在手机或电脑端墨阅输入此配对码",
                        "Enter this code on your phone or desktop Moyue app"
                    )
                )
            });
            let mut hp = Paragraph::plain(&hint_str, s.small().gray(INK_2), Align::Center);
            hp.style.max_lines = Some(3);
            children.push(t.gap(1, 12));
            children.push(t.text(hp));

            let poll_label = t.label(
                super::moyue::text("检查配对状态", "Check status"),
                s.font_sm().bold().gray(PAPER),
            );
            let poll_pad = t.pad(Insets::vh(0, 24), poll_label);
            let poll_btn = t.button(
                Node::plain().bg(INK).border(0, 0, 18),
                poll_pad,
                action::MOYUE_PAIR_POLL,
            );
            let poll_btn = t.fixed(None, Some(72), Some(poll_btn));

            let regen_label = t.label(
                super::moyue::text("重新获取", "New code"),
                s.font_sm().gray(INK),
            );
            let regen_pad = t.pad(Insets::vh(0, 20), regen_label);
            let regen_btn = t.button(
                Node::plain().border(2, INK, 18),
                regen_pad,
                action::MOYUE_PAIR,
            );
            let regen_btn = t.fixed(None, Some(72), Some(regen_btn));

            let cancel_label = t.label(tr(Msg::CommonCancel), s.font_sm().gray(INK_2));
            let cancel_pad = t.pad(Insets::vh(0, 20), cancel_label);
            let cancel_btn = t.button(
                Node::plain().border(2, INK_2, 18),
                cancel_pad,
                action::MOYUE_PAIR_CANCEL,
            );
            let cancel_btn = t.fixed(None, Some(72), Some(cancel_btn));

            let actions = t.add(
                Node::row(16).cross(Cross::Center),
                [poll_btn, regen_btn, cancel_btn],
            );
            children.push(t.gap(1, 24));
            children.push(actions);
        } else {
            let mut tp = Paragraph::plain(
                super::moyue::login(),
                s.ui().bold().gray(INK),
                Align::Center,
            );
            tp.style.max_lines = Some(2);
            children.push(t.text(tp));
            let subtitle = panel.pair_message.map(str::to_owned).unwrap_or_else(|| {
                format!(
                    "{origin} · {}",
                    super::moyue::text(
                        "支持账号登录、8 位配对码登录与 100 MiB 云书库同步",
                        "Account sign-in, 8-char pairing code & 100 MiB cloud library"
                    )
                )
            });
            let mut hp = Paragraph::plain(&subtitle, s.small().gray(INK_2), Align::Center);
            hp.style.max_lines = Some(3);
            children.push(t.gap(1, 14));
            children.push(t.text(hp));

            let login_label = t.label(
                super::moyue::text("账号密码登录", "Sign in with account"),
                s.ui_bold().gray(PAPER),
            );
            let login_pad = t.pad(Insets::vh(0, 28), login_label);
            let login_btn = t.add(
                Node::new(Kind::MinSize(Size::new(420, 80)))
                    .bg(INK)
                    .border(0, 0, 20)
                    .action(action::LOGIN)
                    .feedback(Feedback::Invert),
                [login_pad],
            );

            let pair_label = t.label(
                super::moyue::text("8 位配对码登录", "Sign in with pairing code"),
                s.ui_bold().gray(INK),
            );
            let pair_pad = t.pad(Insets::vh(0, 28), pair_label);
            let pair_btn = t.add(
                Node::new(Kind::MinSize(Size::new(420, 80)))
                    .bg(PAPER)
                    .border(2, INK, 20)
                    .action(action::MOYUE_PAIR)
                    .feedback(Feedback::Invert),
                [pair_pad],
            );

            children.push(t.gap(1, 28));
            children.push(login_btn);
            children.push(t.gap(1, 16));
            children.push(pair_btn);
        }
        let column = t.add(Node::column(12).cross(Cross::Center), children);
        let pad = t.pad(Insets::vh(mm(8.0), 24), column);
        return t.add(Node::column(0).bg(CARD).border(0, 0, 24), [pad]);
    }

    let alpha_empty;
    let (title, hint) = if !view.signed_in {
        (tr(Msg::CloudLoginTitle), Some(tr(Msg::CloudLoginHint)))
    } else if view.loading {
        (tr(Msg::CloudLoading), None)
    } else if let Some(message) = view.message {
        // The failure is the title: "no books" next to "network down" says
        // two different things at once.
        (message, None)
    } else if let Some(letter) = alpha_filter {
        alpha_empty = tf!(Msg::LibraryAlphaEmpty, letter = letter);
        (alpha_empty.as_str(), None)
    } else {
        (tr(Msg::CloudEmpty), None)
    };
    let mut tp = Paragraph::plain(title, s.ui().bold().gray(INK), Align::Center);
    tp.style.max_lines = Some(3);
    let title = t.text(tp);
    let mut children = vec![title];
    if let Some(hint) = hint {
        let mut hp = Paragraph::plain(hint, s.small().gray(INK_2), Align::Center);
        hp.style.max_lines = Some(3);
        let hint = t.text(hp);
        let g = t.gap(1, 16);
        children.extend([g, hint]);
    }
    if !view.signed_in {
        let label = t.label(tr(Msg::CloudLoginButton), s.ui_bold().gray(PAPER));
        let pad = t.pad(Insets::vh(0, 28), label);
        let button = t.add(
            Node::new(Kind::MinSize(Size::new(420, 80)))
                .bg(INK)
                .border(0, 0, 20)
                .action(action::LOGIN)
                .feedback(Feedback::Invert),
            [pad],
        );
        let g = t.gap(1, 32);
        children.extend([g, button]);
    }
    let column = t.add(Node::column(16).cross(Cross::Center), children);
    let pad = t.pad(Insets::vh(mm(10.0), 24), column);
    t.add(Node::column(0).bg(CARD).border(0, 0, 24), [pad])
}

impl<'a> CloudView<'a> {
    pub fn build(text: &mut TextEngine, s: &Styles, view: &CloudView) -> (Tree, CloudUi) {
        Self::build_for_width(text, s, view, crate::geom::SCREEN_WIDTH)
    }

    /// Builds the shelf for a screen `width` px wide.
    pub fn build_for_width(
        text: &mut TextEngine,
        s: &Styles,
        view: &CloudView,
        width: i32,
    ) -> (Tree, CloudUi) {
        Self::build_for_width_with_sources(text, s, view, width, false)
    }

    /// Builds the cloud shelf for `width`, optionally showing the WeRead tab
    /// when enabled in Settings.
    pub fn build_for_width_with_sources(
        text: &mut TextEngine,
        s: &Styles,
        view: &CloudView,
        width: i32,
        show_weread: bool,
    ) -> (Tree, CloudUi) {
        Self::build_for_width_with_channels(
            text,
            s,
            view,
            width,
            ChannelVisibility::readest_and_weread(true, show_weread),
        )
    }

    /// Builds the cloud shelf for `width`, showing the cloud channels
    /// Settings turns on: Readest, WeRead and Nutstore.
    pub fn build_for_width_with_channels(
        text: &mut TextEngine,
        s: &Styles,
        view: &CloudView,
        width: i32,
        channels: ChannelVisibility,
    ) -> (Tree, CloudUi) {
        Self::build_for_width_with_options(text, s, view, width, channels, None)
    }

    /// Builds the cloud shelf with optional A–Z / `#` letter filtering.
    /// Build the primary Moyue Cloud shelf with the common cloud controls.
    pub fn build_moyue(
        s: &Styles,
        view: &CloudView,
        channels: ChannelVisibility,
        alpha_filter: Option<char>,
    ) -> (Tree, CloudUi) {
        let panel = MoyuePanel {
            origin_label: "me.chen-cn.top",
            ..MoyuePanel::default()
        };
        Self::build_shelf(s, view, channels, alpha_filter, Some(&panel))
    }

    /// Build the dedicated Moyue Cloud panel with account, quota, pairing, and sync actions.
    pub fn build_moyue_panel(
        s: &Styles,
        view: &CloudView,
        channels: ChannelVisibility,
        alpha_filter: Option<char>,
        panel: &MoyuePanel,
    ) -> (Tree, CloudUi) {
        Self::build_shelf(s, view, channels, alpha_filter, Some(panel))
    }

    pub fn build_for_width_with_options(
        text: &mut TextEngine,
        s: &Styles,
        view: &CloudView,
        _width: i32,
        channels: ChannelVisibility,
        alpha_filter: Option<char>,
    ) -> (Tree, CloudUi) {
        let _ = text;
        Self::build_shelf(s, view, channels, alpha_filter, None)
    }

    fn build_shelf(
        s: &Styles,
        view: &CloudView,
        channels: ChannelVisibility,
        alpha_filter: Option<char>,
        moyue_panel: Option<&MoyuePanel>,
    ) -> (Tree, CloudUi) {
        let moyue = moyue_panel.is_some();
        let mut t = Tree::new();
        let bar = status_line(&mut t, s, &view.status);
        let status = t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar.root);
        let mut column = vec![status];

        // Title + A-Z & Search buttons, in the same place as on the local library.
        let title_text = if moyue {
            super::moyue::name()
        } else {
            tr(Msg::LibraryTitle)
        };
        let title_style = s.font_lg().bold().line_height(1.2).tracking(4.0);
        let title = t.text(Paragraph::plain(title_text, title_style, Align::Left));
        let fill = t.spacer(1);
        let alpha_btn =
            super::search::build_alpha_button(&mut t, s, alpha_filter, action::ALPHA_OPEN);
        let search_btn = icon_button(&mut t, Icon::Search, 44, action::SEARCH);
        let sign_out = (moyue && view.signed_in).then(|| {
            let label = t.label(tr(Msg::MineAccountSignOut), s.font_xs().bold().gray(INK));
            let content = t.pad(Insets::vh(0, 16), label);
            // The header is 112 px tall; the whole of it is the target, so
            // the button is as easy to hit as the words are to read.
            t.add(
                Node::new(Kind::MinSize(Size::new(0, 64)))
                    .action(action::MOYUE_SIGN_OUT)
                    .feedback(Feedback::Invert),
                [content],
            )
        });
        let header_actions = t.add(
            Node::row(8).cross(Cross::Center),
            [alpha_btn]
                .into_iter()
                .chain((!moyue).then_some(search_btn))
                .chain(sign_out),
        );
        let header = t.add(
            Node::row(0).cross(Cross::Center),
            [title, fill, header_actions],
        );
        let header = t.fixed(None, Some(112), Some(header));
        let header = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);
        column.push(header);

        // Local / Cloud / optional WeRead and Nutstore, in the same place and
        // size as on the library. This screen is the Readest shelf, so its
        // own cell is always on.
        let channels = ChannelVisibility {
            readest: !moyue || channels.readest,
            ..channels
        };
        let seg = segment_control_channels(
            &mut t,
            s,
            view.local_books_count,
            if moyue {
                Segment::Moyue
            } else {
                Segment::Cloud
            },
            Some(action::LOCAL),
            (moyue && channels.readest).then_some(action::MOYUE_TO_READEST),
            channels.weread.then_some(action::WEREAD),
            channels.jianguoyun.then_some(action::JIANGUOYUN),
            channels,
        );
        let seg = t.fixed(None, Some(76), Some(seg));
        let seg = t.pad(Insets::new(0, home_margin(), 28, home_margin()), seg);
        column.push(seg);

        // Account card: whose books these are, quota, and quick actions.
        if view.signed_in {
            let badge = cloud_badge(&mut t);
            let account_heading = if let Some(email) = moyue_panel.and_then(|p| p.account_email) {
                format!(
                    "{email} · {}",
                    tf!(Msg::CloudAccount, count = view.book_count)
                )
            } else {
                tf!(Msg::CloudAccount, count = view.book_count)
            };
            let mut ap = Paragraph::plain(
                &account_heading,
                s.font_base().bold().line_height(1.3),
                Align::Left,
            );
            ap.style.max_lines = Some(1);
            let account = t.text(ap);
            let base_line = if let Some(message) = view.message {
                message.to_string()
            } else if let Some(time) = view.last_sync {
                if view.offline {
                    tf!(Msg::CloudSyncCached, time = time)
                } else {
                    tf!(Msg::CloudSyncLine, time = time)
                }
            } else {
                tr(Msg::CloudSyncNever).to_string()
            };
            let line = if let Some(panel) = moyue_panel {
                let mut parts = Vec::new();
                if let Some((used, quota)) = panel.quota {
                    parts.push(super::moyue::format_quota(used, quota));
                }
                if !panel.origin_label.is_empty() {
                    parts.push(panel.origin_label.to_string());
                }
                parts.push(base_line);
                parts.join(" · ")
            } else {
                base_line
            };
            let mut lp =
                Paragraph::plain(&line, s.font_xs().gray(INK_2).line_height(1.3), Align::Left);
            lp.style.max_lines = Some(2);
            let line = t.text(lp);
            let words = t.add(Node::column(4).flex(1), [account, line]);
            let sync_icon = t.icon(Icon::Refresh, 30, PAPER);
            let sync_label = t.label(tr(Msg::CloudSync), s.font_sm().bold().gray(PAPER));
            let sync_row = t.add(Node::row(10).cross(Cross::Center), [sync_icon, sync_label]);
            let sync_pad = t.pad(Insets::vh(0, 24), sync_row);
            let sync = t.button(
                Node::plain().bg(INK).border(0, 0, 20),
                sync_pad,
                action::SYNC,
            );
            let sync = t.fixed(Some(196), Some(80), Some(sync));
            let card_row = t.add(Node::row(24).cross(Cross::Center), [badge, words, sync]);
            let mut card_items = vec![card_row];
            if let Some(panel) = moyue_panel {
                let sync_prog_label = t.label(
                    if panel.syncing {
                        super::moyue::text("同步中…", "Syncing…")
                    } else {
                        super::moyue::text("立即同步进度", "Sync progress")
                    },
                    s.font_xs().bold().gray(INK),
                );
                let sync_prog_pad = t.pad(Insets::vh(0, 18), sync_prog_label);
                let sync_prog_btn = t.button(
                    Node::plain().bg(PAPER).border(2, INK, 16),
                    sync_prog_pad,
                    action::MOYUE_SYNC_PROGRESS,
                );
                let sync_prog_btn = t.fixed(None, Some(64), Some(sync_prog_btn));

                let upload_label = t.label(
                    super::moyue::text("上传本地书", "Upload local"),
                    s.font_xs().bold().gray(INK),
                );
                let upload_pad = t.pad(Insets::vh(0, 18), upload_label);
                let upload_btn = t.button(
                    Node::plain().bg(PAPER).border(2, INK, 16),
                    upload_pad,
                    action::MOYUE_UPLOAD_LOCAL,
                );
                let upload_btn = t.fixed(None, Some(64), Some(upload_btn));

                let action_bar = t.add(
                    Node::row(12).cross(Cross::Center),
                    [sync_prog_btn, upload_btn],
                );
                card_items.push(t.gap(1, 14));
                card_items.push(action_bar);
            }
            let card_col = t.add(Node::column(0), card_items);
            let pad = t.pad(Insets::new(22, 24, 22, 24), card_col);
            let card = t.add(Node::column(0).bg(CARD).border(0, 0, 24), [pad]);
            let card = t.pad(Insets::new(24, home_margin(), 0, home_margin()), card);
            column.push(card);

            let chips = filter_chips(&mut t, s, view.filter);
            let chips = t.pad(Insets::new(24, home_margin(), 0, home_margin()), chips);
            column.push(chips);
        }

        // The list: paginated by available height so six-inch, seven-inch and
        // larger panels each show as many complete cards as fit above the pager.
        let base_filtered = shown_books(view.books, view.filter);
        let present_alphas =
            super::search::present_alphas(base_filtered.iter().map(|b| b.title.as_str()));
        let filtered = shown_books_with_alpha(view.books, view.filter, alpha_filter);
        let mut rows = Vec::new();
        let mut row_books = Vec::new();
        let mut list_pages = None;
        let shelf = if filtered.is_empty() {
            let empty = empty_message(&mut t, s, view, alpha_filter, moyue_panel);
            let empty = t.pad(list_insets(), empty);
            t.add(Node::column(0).flex(1), [empty])
        } else {
            for (i, book) in filtered.iter().enumerate() {
                rows.push(book_row(&mut t, s, book, i, moyue));
                row_books.push(book.hash.clone());
            }
            let pages_node = t.add(pages(24).flex(1), rows.clone());
            list_pages = Some(pages_node);
            t.add(
                Node::new(Kind::Padding(list_insets())).flex(1),
                [pages_node],
            )
        };
        column.push(shelf);
        let list = list_pages.unwrap_or(shelf);

        // Pager, the same as the local list's.
        let prev = icon_button(&mut t, Icon::ChevronLeft, 44, action::PREV_PAGE);
        let next = icon_button(&mut t, Icon::ChevronRight, 44, action::NEXT_PAGE);
        let initial = page_of(1, 1);
        let pager_label = t.text(Paragraph::plain(
            initial,
            s.font_sm().line_height(1.3),
            Align::Center,
        ));
        let hint = t.text(Paragraph::plain(
            tr(Msg::LibraryPagerHintScroll),
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Center,
        ));
        let center = t.add(Node::column(0).cross(Cross::Center), [pager_label, hint]);
        let center = t.add(Node::column(0).cross(Cross::Center).flex(1), [center]);
        let pager_row = t.add(Node::row(0).cross(Cross::Center), [prev, center, next]);
        let pager = t.fixed(None, Some(104), Some(pager_row));
        let pager = t.pad(Insets::new(0, home_margin(), 0, home_margin()), pager);
        column.push(pager);

        let col = t.add(Node::column(0).flex(1), column);
        let nav = crate::nav::build(&mut t, s, crate::nav::Tab::Library);
        let content = t.add(Node::column(0), [col, nav.root]);
        let alpha_overlay = super::search::build_alpha_overlay(
            &mut t,
            s,
            &super::search::AlphaOverlayConfig {
                selected: alpha_filter,
                present: present_alphas,
                action_close: action::ALPHA_CLOSE,
                action_all: action::ALPHA_ALL,
                action_letter_base: action::ALPHA_BASE,
            },
        );
        let root = t.add(Node::new(Kind::Stack), [content, alpha_overlay]);
        t.set_root(root);

        let initial_slots = (0..rows.len().min(action::PAGE_ACTION_SLOTS as usize))
            .map(|i| (i, i))
            .collect();
        let ui = CloudUi {
            list,
            pager_label,
            prev: t.node(prev).children[0],
            next: t.node(next).children[0],
            rows,
            row_books: CloudRows::new(row_books),
            visible_slots: std::cell::RefCell::new(initial_slots),
            alpha_overlay,
            alpha_open: false,
        };
        (t, ui)
    }
}

impl CloudUi {
    /// Updates the pager and visible page-relative slot table after layout.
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

    /// Resolves a bounded row action (`ITEM + slot` or `CANCEL + slot`) on the
    /// currently visible page to its book hash.
    pub fn book_for_action(&self, base: ActionId, id: ActionId) -> Option<&str> {
        let slot = id.checked_sub(base)?;
        if slot >= action::PAGE_ACTION_SLOTS {
            return None;
        }
        let slot = slot as usize;
        let global_idx = self
            .visible_slots
            .borrow()
            .iter()
            .find_map(|&(s, idx)| (s == slot).then_some(idx))?;
        self.row_books.order().get(global_idx).map(String::as_str)
    }

    /// Applies the pager and A–Z overlay actions. Returns true when handled.
    pub fn handle(&mut self, t: &mut Tree, id: ActionId) -> bool {
        let (page, _) = t.page(self.list);
        match id {
            action::PREV_PAGE => {
                t.set_page(self.list, page.saturating_sub(1));
            }
            action::NEXT_PAGE => {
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

    /// Swipe pages the list. Returns true when handled.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_labels_are_translated() {
        aristotle_i18n::with_language("en", || {
            assert_eq!(CloudFilter::All.label(), "All");
            assert_eq!(CloudFilter::Downloaded.label(), "Downloaded");
        });
    }

    #[test]
    fn progress_label_reads_pages() {
        let mut b = CloudBook::new("Book", "Author", "EPUB");
        assert_eq!(progress_label(&b), tr(Msg::CloudProgressUnread));
        b.progress = Some((0, 100));
        assert_eq!(progress_label(&b), tr(Msg::CloudProgressUnread));
        // Readest placeholder `(1, 1)` must never render as finished.
        b.progress = Some((1, 1));
        assert_eq!(progress_label(&b), tr(Msg::CloudProgressUnread));
        // Downloaded but not started stays unread.
        b.downloaded = true;
        b.state = CloudBookState::Downloaded;
        b.progress = None;
        assert_eq!(progress_label(&b), tr(Msg::CloudProgressUnread));
        // Reading 1%..=99%.
        b.progress = Some((1, 200));
        assert!(progress_label(&b).contains("1"));
        b.progress = Some((43, 100));
        assert!(progress_label(&b).contains("43"));
        b.progress = Some((199, 200));
        assert!(progress_label(&b).contains("99"));
        // Truly finished by pages or explicit flag.
        b.progress = Some((100, 100));
        assert_eq!(progress_label(&b), tr(Msg::CloudProgressFinished));
        b.progress = None;
        b.finished = true;
        assert_eq!(progress_label(&b), tr(Msg::CloudProgressFinished));
    }

    #[test]
    fn filter_accepts_download_state() {
        let mut b = CloudBook::new("Book", "Author", "EPUB");
        assert!(CloudFilter::NotDownloaded.accepts(&b));
        assert!(!CloudFilter::Downloaded.accepts(&b));
        b.downloaded = true;
        b.state = CloudBookState::Downloaded;
        assert!(CloudFilter::Downloaded.accepts(&b));
    }

    #[test]
    fn row_actions_keep_the_books_the_screen_drew() {
        let mut done = CloudBook::new("Done", "Author", "EPUB");
        done.hash = "aaa".into();
        done.downloaded = true;
        let mut other = CloudBook::new("Other", "Author", "EPUB");
        other.hash = "bbb".into();
        let mut books = [done, other];

        let drawn: Vec<String> = shown_books(&books, CloudFilter::NotDownloaded)
            .iter()
            .map(|b| b.hash.clone())
            .collect();
        assert_eq!(drawn, ["bbb"]);
        let rows = CloudRows::new(drawn);

        // A download elsewhere changes the library: the same position in a
        // fresh list is now another book, but the id still means the book
        // that was drawn there.
        books[0].downloaded = false;
        let fresh: Vec<String> = shown_books(&books, CloudFilter::NotDownloaded)
            .iter()
            .map(|b| b.hash.clone())
            .collect();
        assert_eq!(fresh, ["aaa", "bbb"]);
        assert_eq!(rows.target(action::ITEM, action::ITEM), Some("bbb"));
        assert_eq!(rows.target(action::CANCEL, action::CANCEL), Some("bbb"));
        assert_eq!(rows.target(action::ITEM, action::ITEM + 1), None);
    }

    use crate::geom::{SCREEN_HEIGHT, SCREEN_WIDTH};
    use crate::screens::library::{
        self as local, CoverMode, Filter, Library, LibraryLayout, Place, Shelf, View,
    };
    use crate::text::{FamilyId, Fonts};
    use crate::ui::Ui;

    fn find_action(tree: &Tree, id: ActionId) -> NodeId {
        (0..tree.len())
            .map(|n| NodeId(n as u32))
            .find(|n| tree.node(*n).action == Some(id))
            .unwrap_or_else(|| panic!("action {id} not found"))
    }

    /// FIX-105: the cloud shelf shares the local list's frame, so its cards
    /// line up with the page header and keep the same gap below the chips.
    #[test]
    fn cards_line_up_with_the_local_list() {
        let books: Vec<CloudBook> = (0..4)
            .map(|i| CloudBook::new(&format!("Cloud {i}"), "Author", "EPUB"))
            .collect();
        let status = || StatusLine {
            clock: "12:00",
            battery: Some(0.5),
            charging: false,
        };
        let view = CloudView {
            status: status(),
            signed_in: true,
            book_count: books.len(),
            local_books_count: 4,
            last_sync: Some("2 min ago"),
            offline: false,
            filter: CloudFilter::All,
            loading: false,
            message: None,
            books: &books,
        };
        let mut text = TextEngine::new(Fonts::embedded());
        let styles = Styles::new(FamilyId(0));
        let (tree, cloud) = CloudView::build(&mut text, &styles, &view);
        let mut ui = Ui::new(tree, text, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        ui.layout();

        let local_books = local::sample_books();
        let items = local::sample_items(&local_books, View::Books);
        let shelf = Shelf {
            place: Place::Home {
                view: View::Books,
                filter: Filter::All,
            },
            hero: None,
            items: &items,
            sort: "Recent",
            status: status(),
            covers: CoverMode::Cards,
            layout: LibraryLayout::List,
            local_books_count: local_books.len(),
        };
        let mut text = TextEngine::new(Fonts::embedded());
        let (tree, library) = Library::build_shelf(&mut text, &styles, &shelf);
        let mut local_ui = Ui::new(tree, text, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        local_ui.layout();

        let card = ui.tree.rect(cloud.rows[0]);
        let local_card = local_ui.tree.rect(library.rows[0]);
        assert_eq!(card.x, local_card.x);
        assert_eq!(card.w, local_card.w);
        assert_eq!(card.x, home_margin());

        let chip = find_action(&ui.tree, action::FILTER);
        let local_chip = find_action(&local_ui.tree, local::action::FILTER);
        let gap = card.y - ui.tree.rect(chip).bottom();
        let local_gap = local_card.y - local_ui.tree.rect(local_chip).bottom();
        assert_eq!(gap, local_gap);
        assert_eq!(gap, list_insets().top);
    }

    #[test]
    fn cloud_shelf_exposes_search_and_alpha_index_filtering() {
        let books = vec![
            CloudBook::new("红楼梦", "曹雪芹", "EPUB"),
            CloudBook::new("三体", "刘慈欣", "EPUB"),
            CloudBook::new("Dune", "Frank Herbert", "EPUB"),
        ];
        let view = CloudView {
            status: StatusLine {
                clock: "12:00",
                battery: Some(0.5),
                charging: false,
            },
            signed_in: true,
            book_count: books.len(),
            local_books_count: 1,
            last_sync: Some("1 min ago"),
            offline: false,
            filter: CloudFilter::All,
            loading: false,
            message: None,
            books: &books,
        };
        let mut text = TextEngine::new(Fonts::embedded());
        let styles = Styles::new(FamilyId(0));
        let (tree, mut cloud) = CloudView::build_for_width_with_options(
            &mut text,
            &styles,
            &view,
            SCREEN_WIDTH,
            ChannelVisibility::default(),
            Some('H'),
        );
        let mut ui = Ui::new(tree, text, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        ui.layout();
        assert_eq!(cloud.rows.len(), 1);
        let _ = find_action(&ui.tree, action::SEARCH);
        let _ = find_action(&ui.tree, action::ALPHA_OPEN);
        assert!(cloud.handle(&mut ui.tree, action::ALPHA_OPEN));
        assert!(cloud.alpha_open);
        assert!(cloud.handle(&mut ui.tree, action::ALPHA_CLOSE));
        assert!(!cloud.alpha_open);
    }

    #[test]
    fn paginated_action_ids_never_collide_beyond_10k_items() {
        let mut t = Tree::new();
        let styles = Styles::new(FamilyId(0));
        let mut downloading = CloudBook::new("Big", "Author", "EPUB");
        downloading.state = CloudBookState::Downloading;
        let regular = CloudBook::new("Big", "Author", "EPUB");

        // Old global index `9_900` would have produced `100 + 9_900 == 10_000 == CANCEL`.
        for idx in [9_900usize, 10_000, 10_050] {
            let before = t.len();
            let _ = cloud_action(&mut t, &styles, &regular, idx);
            let item_actions: Vec<ActionId> = (before..t.len())
                .filter_map(|n| t.node(NodeId(n as u32)).action)
                .collect();
            assert_eq!(
                item_actions,
                vec![action::ITEM + (idx % action::PAGE_ACTION_SLOTS as usize) as ActionId]
            );
            assert!(item_actions[0] < action::ITEM + action::PAGE_ACTION_SLOTS);
            assert!(item_actions[0] < action::CANCEL);

            let before_c = t.len();
            let _ = cloud_action(&mut t, &styles, &downloading, idx);
            let cancel_actions: Vec<ActionId> = (before_c..t.len())
                .filter_map(|n| t.node(NodeId(n as u32)).action)
                .collect();
            assert_eq!(
                cancel_actions,
                vec![action::CANCEL + (idx % action::PAGE_ACTION_SLOTS as usize) as ActionId]
            );
            assert!(cancel_actions[0] < action::CANCEL + action::PAGE_ACTION_SLOTS);
        }

        // End-to-end wrap-around past `2 * PAGE_ACTION_SLOTS` across pages.
        let mut books: Vec<CloudBook> = (0..130)
            .map(|i| {
                let mut b = CloudBook::new(&format!("Book {i}"), "Author", "EPUB");
                b.hash = format!("hash-{i}");
                b
            })
            .collect();
        books[129].state = CloudBookState::Downloading;
        let view = CloudView {
            status: StatusLine {
                clock: "12:00",
                battery: Some(0.5),
                charging: false,
            },
            signed_in: true,
            book_count: books.len(),
            local_books_count: 1,
            last_sync: Some("1 min ago"),
            offline: false,
            filter: CloudFilter::All,
            loading: false,
            message: None,
            books: &books,
        };
        let mut text = TextEngine::new(Fonts::embedded());
        let (tree, cloud) = CloudView::build(&mut text, &styles, &view);
        let mut ui = Ui::new(tree, text, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        ui.layout();
        cloud.sync(&mut ui.tree);
        assert_eq!(
            cloud.book_for_action(action::ITEM, action::ITEM),
            Some("hash-0")
        );

        let (_, count) = ui.tree.page(cloud.list);
        assert!(count > 1);
        ui.tree.set_page(cloud.list, count - 1);
        ui.layout();
        cloud.sync(&mut ui.tree);

        // Index 128 wraps to slot 0, index 129 wraps to slot 1 — must decode to 128/129, not 0/1.
        let slot_128 = (128 % action::PAGE_ACTION_SLOTS as usize) as ActionId;
        let slot_129 = (129 % action::PAGE_ACTION_SLOTS as usize) as ActionId;
        assert_eq!(
            cloud.book_for_action(action::ITEM, action::ITEM + slot_128),
            Some("hash-128")
        );
        assert_eq!(
            cloud.book_for_action(action::CANCEL, action::CANCEL + slot_129),
            Some("hash-129")
        );
    }

    #[test]
    fn moyue_panel_renders_signed_out_pairing_and_signed_in_controls() {
        let styles = Styles::new(crate::text::FamilyId(0));
        let status = StatusLine {
            clock: "12:00",
            battery: Some(0.8),
            charging: false,
        };
        let channels = ChannelVisibility::readest_and_weread(true, false);

        let has_action = |t: &Tree, id: ActionId| {
            (0..t.len()).any(|i| t.node(NodeId(i as u32)).action == Some(id))
        };
        let has_text = |t: &Tree, needle: &str| {
            (0..t.len()).any(|i| match &t.node(NodeId(i as u32)).kind {
                Kind::Text { para, .. } => para.spans.iter().any(|sp| sp.text.contains(needle)),
                _ => false,
            })
        };

        // 1. Signed-out state shows me.chen-cn.top, password login and 8-char pairing button.
        let view_out = CloudView {
            status,
            signed_in: false,
            book_count: 0,
            local_books_count: 2,
            last_sync: None,
            offline: false,
            filter: CloudFilter::All,
            loading: false,
            message: None,
            books: &[],
        };
        let panel_out = MoyuePanel {
            origin_label: "me.chen-cn.top",
            ..MoyuePanel::default()
        };
        let (t_out, _) =
            CloudView::build_moyue_panel(&styles, &view_out, channels, None, &panel_out);
        assert!(has_text(&t_out, "me.chen-cn.top"));
        assert!(has_action(&t_out, action::LOGIN));
        assert!(has_action(&t_out, action::MOYUE_PAIR));
        assert!(
            !has_action(&t_out, action::MOYUE_SIGN_OUT),
            "a signed-out panel showed a sign-out button"
        );

        // 2. Active pairing state displays the 8-character code and poll/regenerate/cancel controls.
        let panel_pair = MoyuePanel {
            origin_label: "me.chen-cn.top",
            pair_code: Some("2345-ABCD"),
            ..MoyuePanel::default()
        };
        let (t_pair, _) =
            CloudView::build_moyue_panel(&styles, &view_out, channels, None, &panel_pair);
        assert!(has_text(&t_pair, "2345-ABCD"));
        assert!(has_action(&t_pair, action::MOYUE_PAIR_POLL));
        assert!(has_action(&t_pair, action::MOYUE_PAIR));
        assert!(has_action(&t_pair, action::MOYUE_PAIR_CANCEL));

        // 3. Signed-in state displays account email, storage quota, progress sync, upload & sign out.
        let book = CloudBook::new("Cloud Book", "Author", "EPUB");
        let view_in = CloudView {
            status,
            signed_in: true,
            book_count: 1,
            local_books_count: 2,
            last_sync: Some("12:00"),
            offline: false,
            filter: CloudFilter::All,
            loading: false,
            message: None,
            books: &[book],
        };
        let panel_in = MoyuePanel {
            origin_label: "me.chen-cn.top",
            account_email: Some("reader@example.com"),
            quota: Some((2 * 1024 * 1024, 100 * 1024 * 1024)),
            ..MoyuePanel::default()
        };
        let (t_in, _) = CloudView::build_moyue_panel(&styles, &view_in, channels, None, &panel_in);
        assert!(has_text(&t_in, "reader@example.com"));
        assert!(has_text(&t_in, "2 MiB / 100 MiB"));
        assert!(has_action(&t_in, action::SYNC));
        assert!(has_action(&t_in, action::MOYUE_SYNC_PROGRESS));
        assert!(has_action(&t_in, action::MOYUE_UPLOAD_LOCAL));
        assert!(has_action(&t_in, action::MOYUE_SIGN_OUT));
        let sign_out_count = (0..t_in.len())
            .filter(|&i| t_in.node(NodeId(i as u32)).action == Some(action::MOYUE_SIGN_OUT))
            .count();
        assert_eq!(
            sign_out_count, 1,
            "signed-in MoyuePanel must render exactly one sign-out button, got {sign_out_count}"
        );
        assert!(
            has_text(&t_in, tr(Msg::MineAccountSignOut)),
            "the signed-in panel names the sign-out button"
        );
    }
}
