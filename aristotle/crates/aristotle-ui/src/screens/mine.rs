// SPDX-License-Identifier: AGPL-3.0-or-later
//! The last screen of the app: the account, the reading, and the way out.
//!
//! The screen follows the prototype of `docs/ui/prototype-v2`: the account
//! card, the figures of the reading, the streak, the list of entries and
//! the two buttons that leave the app. Everything the prototype shows is
//! here; the features it links to but that are not built yet (the reading
//! calendar, the notes, the quotations) open a page that says so.
//!
//! The measurements are the prototype's, in reference pixels: a 88 px
//! margin, a 112 px header, 24 px round cards on the panel gray.

use super::library::{status_line, StatusLine};
use crate::geom::{Insets, Size};
use crate::icons::Icon;
use crate::layout_spec::MineSpec;
use crate::status::LoadingNodes;
use crate::text::{Align, Paragraph, TextEngine};
use crate::theme::{home_margin, Styles, CARD, INK, INK_MID, PAPER};
use crate::tree::{ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};
use crate::widgets::GoalBar;
use aristotle_i18n::{tr, trn, Msg, Plural};

pub mod action {
    use crate::tree::ActionId;
    /// The calendar of the header.
    pub const CALENDAR: ActionId = 1;
    /// The button of the account card: sign in, or sync.
    pub const ACCOUNT: ActionId = 2;
    /// The "reading calendar" of the statistics.
    pub const STATS_CALENDAR: ActionId = 3;
    /// The entries of the list.
    pub const ENTRY_CALENDAR: ActionId = 4;
    pub const ENTRY_MARKS: ActionId = 5;
    pub const ENTRY_QUOTES: ActionId = 6;
    /// The settings and the about page.
    pub const SETTINGS: ActionId = 7;
    pub const ABOUT: ActionId = 8;
    /// The two buttons at the foot of the screen.
    pub const RETURN_KINDLE: ActionId = 9;
    pub const OPEN_KUAL: ActionId = 10;
    /// The software update.
    pub const ENTRY_OTA: ActionId = 11;
    /// The account card's "sign out", shown only while signed in.
    pub const SIGN_OUT: ActionId = 12;
    /// Unified Download Manager screen.
    pub const ENTRY_DOWNLOADS: ActionId = 13;
    pub const ENTRY_FILES: ActionId = 14;
}

/// The account card: who the reader is.
pub enum Account {
    /// Nobody is signed in: the card offers to sign in.
    Guest,
    /// Entry to the primary account while it is signed out.
    MoyueGuest,
    /// Signed in as `name`; `last_sync` says when the last sync was, and the
    /// card carries the sign-out button beside the sync one.
    SignedIn { name: String, last_sync: String },
}

/// The figures of the reading.
pub struct Stats {
    /// The minutes read today.
    pub today_minutes: u32,
    /// The daily goal, in minutes.
    pub goal_minutes: u32,
    /// The hours read this week.
    pub week_hours: f32,
    /// The hours read in all.
    pub total_hours: u32,
    /// The books finished.
    pub finished: u32,
}

/// The streak row: the days read in a row, and the last seven days.
pub struct Streak {
    /// The days read in a row.
    pub days: u32,
    /// The last seven days, the oldest first: true when the day was read.
    pub week: [bool; 7],
}

/// The values the entries of the list show on the right.
pub struct Entries {
    /// The highlights in the library.
    pub highlights: u32,
    /// The notes in the library.
    pub notes: u32,
    /// The version of the program, as "0.3.0".
    pub version: String,
}

/// How many quotations the library holds. The quotations themselves are
/// not in the app yet (`docs/ui/quotes-zh.json`); the count follows the
/// prototype until they are.
pub const QUOTES: u32 = 100;

/// What the "mine" screen shows.
pub struct Mine<'a> {
    pub status: StatusLine<'a>,
    pub account: Account,
    pub stats: Stats,
    pub streak: Streak,
    pub entries: Entries,
}

/// A sample of the screen, for the preview and the tests: the figures of
/// the prototype.
pub fn sample(status: StatusLine<'static>) -> Mine<'static> {
    Mine {
        status,
        account: Account::Guest,
        stats: Stats {
            today_minutes: 23,
            goal_minutes: 30,
            week_hours: 3.2,
            total_hours: 186,
            finished: 24,
        },
        streak: Streak {
            days: 5,
            week: [true, false, true, true, true, true, true],
        },
        entries: Entries {
            highlights: 12,
            notes: 3,
            // The version of the build, like the app shows it.
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
    }
}

/// Handles to the nodes of the "mine" screen.
pub struct MineUi {
    /// The rows of the list of entries.
    pub rows: Vec<NodeId>,
    /// The loading area in the middle of the status line, hidden.
    pub loading: LoadingNodes,
}

/// The height of a tile of the grid, when the panel keeps the reference one.
const TILE_H: i32 = 156;

impl MineUi {
    /// Builds the "mine" screen.
    pub fn build(text: &mut TextEngine, s: &Styles, mine: &Mine) -> (Tree, Self) {
        Self::build_for_size(
            text,
            s,
            mine,
            Size::new(
                s.density.px(crate::geom::SCREEN_WIDTH),
                s.density.px(crate::geom::SCREEN_HEIGHT),
            ),
        )
    }

    /// Builds the Mine page using the panel's native dimensions and density.
    pub fn build_for_size(
        _text: &mut TextEngine,
        s: &Styles,
        mine: &Mine,
        size: Size,
    ) -> (Tree, Self) {
        let spec = MineSpec::for_size(size, s.density);
        let mut t = Tree::new();
        let bar = status_line(&mut t, s, &mine.status);
        let status = t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar.root);
        let header = header(&mut t, s, spec);
        let header = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);
        let mut rows = Vec::new();
        let landscape = size.w > size.h;
        let body = body(&mut t, s, mine, &mut rows, spec, landscape);
        let nav = crate::nav::build(&mut t, s, crate::nav::Tab::Mine);
        let root = t.add(Node::column(0), [status, header, body, nav.root]);
        t.set_root(root);
        (
            t,
            MineUi {
                rows,
                loading: bar.loading,
            },
        )
    }
}

/// The header: the name of the screen, and the calendar beside it.
fn header(t: &mut Tree, s: &Styles, spec: &MineSpec) -> NodeId {
    let title = t.label(
        tr(Msg::MineTitle),
        s.font_lg().bold().line_height(1.2).tracking(4.0),
    );
    let icon = t.icon(Icon::Calendar, 40, INK);
    let label = t.label(tr(Msg::MineCalendar), s.font_link());
    let link = t.add(Node::row(10).cross(Cross::Center), [icon, label]);
    // The header is 64 px tall; the action fills it so the visible target
    // is 64 px while the icon and label keep their size (QA-101 P2-2).
    let link = t.add(
        Node::new(Kind::MinSize(Size::new(0, 64)))
            .action(action::CALENDAR)
            .feedback(Feedback::Invert),
        [link],
    );
    let fill = t.spacer(1);
    let row = t.add(Node::row(0).cross(Cross::Center), [title, fill, link]);
    t.fixed(None, Some(spec.header_h), Some(row))
}

/// Everything between the header and the navigation bar.
fn body(
    t: &mut Tree,
    s: &Styles,
    mine: &Mine,
    rows: &mut Vec<NodeId>,
    spec: &MineSpec,
    landscape: bool,
) -> NodeId {
    if landscape {
        // In landscape (wide, shorter viewport e.g. 1680x1264), split the
        // body into two columns so the entry list (including Settings) never
        // gets clipped off the bottom.
        let left_parts = vec![
            account_card(t, s, &mine.account, spec),
            t.gap(0, 14),
            stats_title(t, s),
            t.gap(0, 6),
            grid(
                t,
                s,
                &mine.stats,
                spec.stats_columns,
                spec.tile_h.min(120),
                spec,
            ),
            t.gap(0, 12),
            streak_row(t, s, &mine.streak, spec),
        ];
        let left_col = t.add(Node::column(0).flex(1), left_parts);
        let right_list = entry_list_landscape(t, s, &mine.entries, rows, spec);
        let right_col = t.add(Node::column(0).flex(1), [right_list]);
        let columns = t.add(
            Node::row(24).cross(Cross::Start).flex(1),
            [left_col, right_col],
        );
        let gap = t.gap(0, 16);
        let foot_node = foot(t, s);
        let col = t.add(Node::column(0).flex(1), [columns, gap, foot_node]);
        let col = t.pad(Insets::new(16, home_margin(), 16, home_margin()), col);
        return t.add(Node::column(0).flex(1), [col]);
    }
    let section_gap = spec.section_gap;
    let gap = |t: &mut Tree| t.gap(0, section_gap);
    let weighted = |t: &mut Tree| t.gap(0, i32::from(spec.section_weight));
    let mut parts = vec![
        account_card(t, s, &mine.account, spec),
        weighted(t),
        stats_title(t, s),
        // 6 px: the stats heading is 64 px (8 more than before) so the grid
        // below stays where it was.
        t.gap(0, 6),
        grid(t, s, &mine.stats, spec.stats_columns, spec.tile_h, spec),
        t.gap(0, 14),
        streak_row(t, s, &mine.streak, spec),
        weighted(t),
    ];
    if !spec.fill_entries {
        parts.push(gap(t));
    }
    parts.push(entry_list(t, s, &mine.entries, rows, spec));
    parts.push(t.gap(0, spec.foot_gap));
    parts.push(foot(t, s));
    let mut col = t.add(Node::column(0), parts);
    if spec.fill_entries {
        col = t.add(Node::column(0).flex(1), [col]);
    }
    let padding = spec.body_pad;
    let col = t.pad(
        Insets::new(padding, home_margin(), padding, home_margin()),
        col,
    );
    t.add(Node::column(0).flex(1), [col])
}

/// The account card: the avatar, the name, the state of the sync, and the
/// button that starts it.
fn account_card(t: &mut Tree, s: &Styles, account: &Account, spec: &MineSpec) -> NodeId {
    let glyph = t.icon(Icon::User, 52, PAPER);
    let glyph = t.align(0.5, 0.5, glyph);
    let avatar = t.add(
        Node::new(Kind::Fixed {
            w: Some(88),
            h: Some(88),
        })
        .bg(INK)
        .border(0, INK, 44),
        [glyph],
    );

    let (name, line, button, signed_in) = match account {
        Account::MoyueGuest => (
            super::moyue::name().into(),
            super::moyue::text("主书源", "Primary library").into(),
            tr(Msg::MineAccountLogin).into(),
            false,
        ),
        Account::Guest => (
            tr(Msg::MineAccountGuest).to_string(),
            tr(Msg::MineAccountGuestHint).to_string(),
            tr(Msg::MineAccountLogin).to_string(),
            false,
        ),
        Account::SignedIn { name, last_sync } => (
            name.clone(),
            aristotle_i18n::tf!(Msg::MineAccountSignedIn, time = last_sync),
            tr(Msg::MineAccountSync).to_string(),
            true,
        ),
    };
    let name_node = one_line(t, &name, s.font_base().bold().line_height(1.2));
    let line_node = one_line(t, &line, s.font_xs().gray(INK_MID).line_height(1.3));
    let words = t.add(Node::column(4).flex(1), [name_node, line_node]);

    let glyph = t.icon(Icon::Sync, 30, PAPER);
    let label = t.label(&button, s.font_link().bold().gray(PAPER));
    let content = t.add(Node::row(10).cross(Cross::Center), [glyph, label]);
    // The sign-out button shares the row with this one, so both give up the
    // padding the pair no longer has room for on a six-inch panel.
    let pad = if signed_in { 20 } else { 28 };
    let content = t.pad(Insets::new(0, pad, 0, pad), content);
    let sync = t.add(
        Node::new(Kind::MinSize(Size::new(0, spec.account_btn_h)))
            .bg(INK)
            .border(0, INK, 20)
            .action(action::ACCOUNT),
        [content],
    );
    // Only a signed-in account can be signed out: the guest card keeps the
    // single "sign in" button.
    let buttons = if signed_in {
        let label = t.label(tr(Msg::MineAccountSignOut), s.font_xs().bold().gray(INK));
        let content = t.pad(Insets::vh(0, 20), label);
        let sign_out = t.add(
            Node::new(Kind::MinSize(Size::new(0, spec.account_btn_h)))
                .bg(PAPER)
                .border(2, INK, 20)
                .action(action::SIGN_OUT)
                .feedback(Feedback::Invert),
            [content],
        );
        t.add(Node::row(12).cross(Cross::Center), [sync, sign_out])
    } else {
        sync
    };

    let row = t.add(Node::row(24).cross(Cross::Center), [avatar, words, buttons]);
    let pad_y = ((spec.account_h - 88) / 2).max(8);
    t.add(
        Node::new(Kind::Padding(Insets::new(pad_y, 32, pad_y, 32)))
            .bg(CARD)
            .border(0, CARD, 32),
        [row],
    )
}

/// The heading of the statistics, and the link to the calendar.
fn stats_title(t: &mut Tree, s: &Styles) -> NodeId {
    let title = t.label(
        tr(Msg::MineStatsTitle),
        s.font_base().bold().line_height(1.2),
    );
    let title = t.pad(Insets::new(6, 0, 0, 0), title);
    let label = t.label(tr(Msg::MineEntryCalendar), s.font_link());
    let chevron = t.icon(Icon::ChevronRight, 28, INK);
    let link = t.add(Node::row(8).cross(Cross::Center), [label, chevron]);
    // The row is 64 px tall and the link fills it, so the visible target is
    // 64 px. Its content keeps the old 6 px top offset; the 8 px the row
    // gains is taken back from the gap before the grid (QA-101 P2-2).
    let link = t.pad(Insets::new(6, 0, 14, 0), link);
    let link = t.add(
        Node::new(Kind::Padding(Insets::all(0)))
            .action(action::STATS_CALENDAR)
            .feedback(Feedback::Invert),
        [link],
    );
    let fill = t.spacer(1);
    let row = t.add(Node::row(0).cross(Cross::Start), [title, fill, link]);
    t.fixed(None, Some(64), Some(row))
}

/// The figures of the reading: four tiles, in one row on the 10-inch panel
/// and two by two elsewhere.
fn grid(
    t: &mut Tree,
    s: &Styles,
    stats: &Stats,
    columns: usize,
    tile_h: i32,
    spec: &MineSpec,
) -> NodeId {
    let today = today_tile(t, s, stats, 1, tile_h, spec);
    let week = tile(
        t,
        s,
        tr(Msg::MineWeek),
        &hours(stats.week_hours),
        tr(Msg::MineHours),
        1,
        tile_h,
        spec,
    );
    let total = tile(
        t,
        s,
        tr(Msg::MineTotal),
        &stats.total_hours.to_string(),
        tr(Msg::MineHours),
        1,
        tile_h,
        spec,
    );
    let finished = tile(
        t,
        s,
        tr(Msg::MineFinished),
        &stats.finished.to_string(),
        tr(Msg::MineBooks),
        1,
        tile_h,
        spec,
    );
    if columns >= 4 {
        return t.add(
            Node::row(spec.tile_gap).cross(Cross::Start),
            [today, week, total, finished],
        );
    }
    let first = t.add(Node::row(spec.tile_gap).cross(Cross::Start), [today, week]);
    let second = t.add(
        Node::row(spec.tile_gap).cross(Cross::Start),
        [total, finished],
    );
    t.add(Node::column(spec.tile_row_gap), [first, second])
}

/// The tile of the minutes read today, with the bar of the goal under the
/// figure.
fn today_tile(
    t: &mut Tree,
    s: &Styles,
    stats: &Stats,
    flex: u16,
    tile_h: i32,
    spec: &MineSpec,
) -> NodeId {
    let label = t.label(
        tr(Msg::MineToday),
        s.font_xs().gray(INK_MID).line_height(1.2),
    );
    let number = t.label(
        &stats.today_minutes.to_string(),
        s.font_md().bold().line_height(1.1),
    );
    let goal = aristotle_i18n::tf!(Msg::MineGoal, minutes = stats.goal_minutes);
    let unit = t.label(&goal, s.font_xs().line_height(1.2));
    let figures = t.add(Node::row(10).cross(Cross::End), [number, unit]);
    let bar = t.custom(GoalBar {
        value: stats.today_minutes as f32 / stats.goal_minutes.max(1) as f32,
    });
    let block = t.add(
        Node::column(if tile_h < TILE_H { 6 } else { 12 }),
        [figures, bar],
    );
    let fill = t.spacer(1);
    let col = t.add(Node::column(0), [label, fill, block]);
    let col = t.pad(Insets::new(spec.tile_pad, 24, spec.tile_pad, 24), col);
    t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(tile_h),
        })
        .bg(CARD)
        .border(0, CARD, 24)
        .flex(flex),
        [col],
    )
}

/// A tile of the grid: a label on top, a figure at the foot.
#[allow(clippy::too_many_arguments)]
fn tile(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    value: &str,
    unit: &str,
    flex: u16,
    tile_h: i32,
    spec: &MineSpec,
) -> NodeId {
    let label = t.label(label, s.font_xs().gray(INK_MID).line_height(1.2));
    let number = t.label(value, s.font_md().bold().line_height(1.1));
    let unit = t.label(unit, s.font_xs().line_height(1.2));
    let figures = t.add(Node::row(10).cross(Cross::End), [number, unit]);
    let fill = t.spacer(1);
    let col = t.add(Node::column(0), [label, fill, figures]);
    let col = t.pad(Insets::new(spec.tile_pad, 24, spec.tile_pad, 24), col);
    t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(tile_h),
        })
        .bg(CARD)
        .border(0, CARD, 24)
        .flex(flex),
        [col],
    )
}

/// The streak: the days read in a row, and the last seven days.
fn streak_row(t: &mut Tree, s: &Styles, streak: &Streak, spec: &MineSpec) -> NodeId {
    let label = t.label(
        tr(Msg::MineStreak),
        s.font_xs().gray(INK_MID).line_height(1.2),
    );
    let number = t.label(
        &streak.days.to_string(),
        s.font_md().bold().line_height(1.0),
    );
    let unit = t.label(tr(Msg::MineDays), s.font_xs().line_height(1.0));
    let figures = t.add(Node::row(8).cross(Cross::End), [number, unit]);

    let mut dots = Vec::new();
    for read in streak.week {
        let dot = if read {
            t.add(
                Node::new(Kind::Fixed {
                    w: Some(32),
                    h: Some(32),
                })
                .bg(INK)
                .border(0, INK, 16),
                [],
            )
        } else {
            t.add(
                Node::new(Kind::Fixed {
                    w: Some(32),
                    h: Some(32),
                })
                .bg(PAPER)
                .border(2, INK, 16),
                [],
            )
        };
        dots.push(dot);
    }
    let dots = t.add(Node::row(14).cross(Cross::Center), dots);
    let fill = t.spacer(1);
    let dots = t.add(Node::row(0).cross(Cross::Center), [fill, dots]);

    let row = t.add(Node::row(16).cross(Cross::Center), [label, figures, dots]);
    t.add(
        Node::new(Kind::Padding(Insets::new(
            spec.streak_pad,
            24,
            spec.streak_pad,
            24,
        )))
        .bg(CARD)
        .border(0, CARD, 24),
        [row],
    )
}

/// Compact single-column entry list for the right column in landscape layout.
fn entry_list_landscape(
    t: &mut Tree,
    s: &Styles,
    entries: &Entries,
    rows: &mut Vec<NodeId>,
    spec: &MineSpec,
) -> NodeId {
    let marks = format!(
        "{} · {}",
        trn(Plural::MineHighlights, entries.highlights as usize),
        trn(Plural::MineNotes, entries.notes as usize),
    );
    let quotes = trn(Plural::MineQuotes, QUOTES as usize);
    let version = aristotle_i18n::tf!(Msg::MineVersion, version = entries.version);
    let items = [
        (tr(Msg::MineEntryCalendar), None, action::ENTRY_CALENDAR),
        (tr(Msg::MineEntryMarks), Some(marks), action::ENTRY_MARKS),
        (tr(Msg::MineEntryQuotes), Some(quotes), action::ENTRY_QUOTES),
        (super::moyue::text("下载管理", "Downloads"), None, action::ENTRY_DOWNLOADS),
        (super::moyue::text("本地文件", "Local Files"), None, action::ENTRY_FILES),
        (tr(Msg::SettingsTitle), None, action::SETTINGS),
        (tr(Msg::MineAbout), Some(version), action::ABOUT),
        (tr(Msg::OtaEntry), None, action::ENTRY_OTA),
    ];
    let mut list = Vec::new();
    for (label, value, id) in items {
        let row = entry_row(t, s, label, value.as_deref(), id, true);
        rows.push(row);
        list.push(row);
    }
    let lines: Vec<_> = list
        .chunks(2)
        .map(|cells| {
            let row = t.add(Node::row(10), cells.iter().copied());
            t.fixed(None, Some(104), Some(row))
        })
        .collect();
    let col = t.add(Node::column(10), lines);
    t.add(
        Node::new(Kind::Padding(Insets::new(
            spec.entry_pad,
            24,
            spec.entry_pad,
            24,
        )))
        .bg(CARD)
        .border(0, CARD, 28),
        [col],
    )
}

/// The list of entries: the calendar, the notes, the quotations, the
/// settings and the about page.
fn entry_list(
    t: &mut Tree,
    s: &Styles,
    entries: &Entries,
    rows: &mut Vec<NodeId>,
    spec: &MineSpec,
) -> NodeId {
    let marks = format!(
        "{} · {}",
        trn(Plural::MineHighlights, entries.highlights as usize),
        trn(Plural::MineNotes, entries.notes as usize),
    );
    let quotes = trn(Plural::MineQuotes, QUOTES as usize);
    let version = aristotle_i18n::tf!(Msg::MineVersion, version = entries.version);
    let items = [
        (tr(Msg::MineEntryCalendar), None, action::ENTRY_CALENDAR),
        (tr(Msg::MineEntryMarks), Some(marks), action::ENTRY_MARKS),
        (tr(Msg::MineEntryQuotes), Some(quotes), action::ENTRY_QUOTES),
        (super::moyue::text("下载管理", "Downloads"), None, action::ENTRY_DOWNLOADS),
        (super::moyue::text("本地文件", "Local Files"), None, action::ENTRY_FILES),
        (tr(Msg::SettingsTitle), None, action::SETTINGS),
        (tr(Msg::MineAbout), Some(version), action::ABOUT),
        (tr(Msg::OtaEntry), None, action::ENTRY_OTA),
    ];
    let full_width = spec.fill_entries;
    let mut list = Vec::new();
    for (label, value, id) in items {
        let row = entry_row(t, s, label, value.as_deref(), id, !full_width);
        rows.push(row);
        if full_width {
            // The rows share whatever height the body leaves, so the space
            // above the foot is a row rather than white paper.
            list.push(t.add(Node::new(Kind::Fixed { w: None, h: None }).flex(1), [row]));
        } else {
            list.push(row);
        }
    }
    let col = if full_width {
        t.add(Node::column(spec.entry_gap), list)
    } else {
        let lines: Vec<_> = list
            .chunks(2)
            .map(|cells| {
                let row = t.add(Node::row(spec.entry_gap), cells.iter().copied());
                let h = 64.max(spec.entry_row_h);
                t.fixed(None, Some(h), Some(row))
            })
            .collect();
        t.add(Node::column(spec.entry_gap), lines)
    };
    let pad = spec.entry_pad;
    t.add(
        Node::new(Kind::Padding(Insets::new(pad, 28, pad, 28)))
            .bg(CARD)
            .border(0, CARD, 24)
            .flex(1),
        [col],
    )
}

/// A row of the list: the name on the left, the value and a chevron on the
/// right.
fn entry_row(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    value: Option<&str>,
    id: ActionId,
    compact: bool,
) -> NodeId {
    if compact {
        let name = one_line(t, label, s.font_sm().line_height(1.3));
        let name = t.add(Node::column(0).flex(1), [name]);
        let arrow = t.icon(Icon::ChevronRight, 28, INK);
        let header = t.add(Node::row(8).cross(Cross::Center).flex(1), [name, arrow]);
        let mut parts = vec![header];
        if let Some(value) = value {
            parts.push(one_line(
                t,
                value,
                s.font_xs().gray(INK_MID).line_height(1.2),
            ));
        }
        let content = t.add(Node::column(0), parts);
        return t.add(
            Node::new(Kind::Padding(Insets::all(8)))
                .bg(PAPER)
                .border(1, CARD, 12)
                .flex(1)
                .action(id)
                .feedback(Feedback::Invert),
            [content],
        );
    }
    let name = one_line(t, label, s.font_sm().line_height(1.3));
    let name = t.add(Node::column(0).flex(1), [name]);
    let mut parts = Vec::new();
    if let Some(v) = value {
        parts.push(t.label(v, s.font_xs().gray(INK_MID).line_height(1.2)));
    }
    parts.push(t.icon(Icon::ChevronRight, 28, INK));
    let value = t.add(Node::row(10).cross(Cross::Center), parts);
    let row = Node::row(20).cross(Cross::Center);
    t.add(
        row.flex(1).action(id).feedback(Feedback::Invert),
        [name, value],
    )
}

/// The two buttons at the foot: back to the stock reader, and to the KUAL
/// extension.
fn foot(t: &mut Tree, s: &Styles) -> NodeId {
    let back = outline_button(
        t,
        s,
        Icon::ChevronLeft,
        tr(Msg::SettingsReturnKindle),
        action::RETURN_KINDLE,
    );
    let kual = outline_button(
        t,
        s,
        Icon::App,
        tr(Msg::SettingsOpenKual),
        action::OPEN_KUAL,
    );
    t.add(Node::row(16).cross(Cross::Center), [back, kual])
}

/// A button with an outline: a white field, a black frame, an icon and a
/// word.
fn outline_button(t: &mut Tree, s: &Styles, icon: Icon, label: &str, id: ActionId) -> NodeId {
    let glyph = t.icon(icon, 32, INK);
    let label = t.label(label, s.font_xs());
    let content = t.add(Node::row(12).cross(Cross::Center), [glyph, label]);
    t.add(
        Node::new(Kind::MinSize(Size::new(0, crate::geom::MIN_TARGET)))
            .border(2, INK, 20)
            .flex(1)
            .action(id)
            .feedback(Feedback::Invert),
        [content],
    )
}

/// A line of text that ends in an ellipsis when it does not fit.
fn one_line(t: &mut Tree, text: &str, style: crate::text::TextStyle) -> NodeId {
    let mut p = Paragraph::plain(text, style, Align::Left);
    p.style.max_lines = Some(1);
    t.text(p)
}

/// The hours of a week, with the decimal mark of the language.
fn hours(value: f32) -> String {
    let text = format!("{value:.1}");
    let mark = aristotle_i18n::locale().decimal;
    if mark == "." {
        text
    } else {
        text.replace('.', mark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Fonts, TextEngine};
    use crate::theme::Styles;

    fn mine() -> Mine<'static> {
        sample(StatusLine {
            clock: "21:38",
            battery: Some(0.82),
            charging: false,
        })
    }

    fn build() -> (Tree, TextEngine) {
        let mut text = TextEngine::new(Fonts::embedded());
        let s = Styles::new(crate::text::FamilyId(0));
        let (tree, _view) = MineUi::build(&mut text, &s, &mine());
        (tree, text)
    }

    /// The screen of the prototype: a Kindle Oasis 2 at 300 DPI.
    fn oasis() -> aristotle_screen::Screen {
        aristotle_screen::Screen::new(1264, 1680, 300).unwrap()
    }

    fn signed_in() -> Mine<'static> {
        let mut mine = mine();
        mine.account = Account::SignedIn {
            name: format!("{} · reader@example.com", super::super::moyue::name()),
            last_sync: "12:00".into(),
        };
        mine
    }

    fn nodes_with(t: &Tree, action: ActionId) -> Vec<NodeId> {
        (0..t.len())
            .map(|i| NodeId(i as u32))
            .filter(|&id| t.node(id).action == Some(action))
            .collect()
    }

    fn find_text(t: &Tree, id: NodeId, needle: &str) -> bool {
        match &t.node(id).kind {
            Kind::Text { para, .. } => para.spans.iter().any(|span| span.text == needle),
            _ => t.node(id).children.iter().any(|&c| find_text(t, c, needle)),
        }
    }

    /// A signed-in card carries a "Sign out" button beside the sync one, and
    /// the button is a real touch target: on the screen, tall enough, and the
    /// node a tap in its middle hits.
    #[test]
    fn the_signed_in_account_card_offers_a_clickable_sign_out() {
        let screen = aristotle_screen::Screen::new(1072, 1448, 300).unwrap();
        let min_h = screen.density.px(64);
        let s = Styles::new(crate::text::FamilyId(0)).with_density(screen.density);
        let mut text = TextEngine::new(Fonts::embedded());
        let (tree, _view) = MineUi::build_for_size(
            &mut text,
            &s,
            &signed_in(),
            Size::new(screen.width as i32, screen.height as i32),
        );
        let mut ui = crate::ui::Ui::with_screen(tree, text, screen);
        ui.layout();

        let sign_out = nodes_with(&ui.tree, action::SIGN_OUT);
        assert_eq!(
            sign_out.len(),
            1,
            "one sign-out button on the signed-in card"
        );
        let sign_out = sign_out[0];
        assert!(
            find_text(&ui.tree, sign_out, tr(Msg::MineAccountSignOut)),
            "the button is labelled {:?}",
            tr(Msg::MineAccountSignOut)
        );
        let r = ui.tree.rect(sign_out);
        assert!(r.w > 0 && r.h > 0, "the button has no area: {r:?}");
        assert!(
            ui.bounds().contains_rect(&r),
            "the button is off the screen: {r:?}"
        );
        assert!(r.h >= min_h, "the button is too short to hit: {r:?}");
        let hit = ui.tree.hit(crate::geom::Point {
            x: r.x + r.w / 2,
            y: r.y + r.h / 2,
        });
        assert!(
            matches!(hit, crate::tree::Hit::Target(id) if id == sign_out),
            "a tap in the middle hits {hit:?} instead of the sign-out button"
        );
        // Signing in keeps the way to the cloud panel.
        assert_eq!(nodes_with(&ui.tree, action::ACCOUNT).len(), 1);
    }

    /// Nobody is signed in: no sign-out button, so a tap cannot sign out an
    /// account that is not there.
    #[test]
    fn a_signed_out_account_card_has_no_sign_out() {
        for account in [Account::Guest, Account::MoyueGuest] {
            let mut mine = mine();
            mine.account = account;
            let mut text = TextEngine::new(Fonts::embedded());
            let s = Styles::new(crate::text::FamilyId(0));
            let (tree, _view) = MineUi::build(&mut text, &s, &mine);
            assert!(
                nodes_with(&tree, action::SIGN_OUT).is_empty(),
                "a signed-out card showed a sign-out button"
            );
            assert_eq!(
                nodes_with(&tree, action::ACCOUNT).len(),
                1,
                "a signed-out card keeps its sign-in button"
            );
        }
    }

    /// The pair of account buttons fits every panel, the six-inch one
    /// included, and both stay tappable.
    #[test]
    fn both_account_buttons_stay_reachable_on_every_panel() {
        for (w, h, dpi) in [
            (600u32, 800u32, 167u16),
            (1072, 1448, 300),
            (1264, 1680, 300),
        ] {
            let screen = aristotle_screen::Screen::new(w, h, dpi).unwrap();
            let s = Styles::new(crate::text::FamilyId(0)).with_density(screen.density);
            let mut text = TextEngine::new(Fonts::embedded());
            let (tree, _view) =
                MineUi::build_for_size(&mut text, &s, &signed_in(), Size::new(w as i32, h as i32));
            let mut ui = crate::ui::Ui::with_screen(tree, text, screen);
            ui.layout();
            for action in [action::ACCOUNT, action::SIGN_OUT] {
                let id = nodes_with(&ui.tree, action)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| panic!("{w}x{h}: action {action} is missing"));
                let r = ui.tree.rect(id);
                assert!(
                    !r.is_empty() && ui.bounds().contains_rect(&r),
                    "{w}x{h}: action {action} is off the screen: {r:?}"
                );
                let hit = ui.tree.hit(crate::geom::Point {
                    x: r.x + r.w / 2,
                    y: r.y + r.h / 2,
                });
                assert!(
                    matches!(hit, crate::tree::Hit::Target(hit) if hit == id),
                    "{w}x{h}: action {action} is covered: {hit:?}"
                );
            }
        }
    }

    #[test]
    fn the_screen_stands_on_the_navigation_bar() {
        let (mut tree, mut text) = build();
        let screen = oasis();
        tree.layout(
            crate::geom::Rect::new(0, 0, screen.width as i32, screen.height as i32),
            &mut text,
        );
        let root = tree.root().unwrap();
        let children = &tree.node(root).children;
        // The status line, the header, the body and the bar.
        assert_eq!(children.len(), 4);
        assert_eq!(tree.rect(*children.last().unwrap()).h, crate::nav::HEIGHT);
    }

    #[test]
    fn the_body_stays_inside_the_screen() {
        let (mut tree, mut text) = build();
        let screen = oasis();
        tree.layout(
            crate::geom::Rect::new(0, 0, screen.width as i32, screen.height as i32),
            &mut text,
        );
        let root = tree.root().unwrap();
        let body = tree.node(tree.node(root).children[2]);
        let bottom = body.rect.bottom();
        let nav = tree.node(tree.node(root).children[3]);
        assert_eq!(bottom, nav.rect.y);
        assert!(bottom <= screen.height as i32);
    }

    #[test]
    fn the_header_carries_the_title_and_the_calendar() {
        let screen = oasis();
        let mut text = TextEngine::new(Fonts::embedded());
        let s = Styles::new(crate::text::FamilyId(0)).with_density(screen.density);
        let (mut tree, _view) = MineUi::build_for_size(
            &mut text,
            &s,
            &mine(),
            Size::new(screen.width as i32, screen.height as i32),
        );
        tree.layout(
            crate::geom::Rect::new(0, 0, screen.width as i32, screen.height as i32),
            &mut text,
        );
        let root = tree.root().unwrap();
        let header = tree.node(root).children[1];
        let spec = MineSpec::for_size(
            Size::new(screen.width as i32, screen.height as i32),
            screen.density,
        );
        assert_eq!(tree.rect(header).h, spec.header_h);
    }

    #[test]
    fn the_list_has_eight_entries() {
        let mut text = TextEngine::new(Fonts::embedded());
        let s = Styles::new(crate::text::FamilyId(0));
        let (_tree, view) = MineUi::build(&mut text, &s, &mine());
        assert_eq!(view.rows.len(), 8);
    }

    #[test]
    fn six_inch_mine_entries_do_not_overlap_foot_buttons() {
        for (w, h, dpi) in [(600u32, 800u32, 167u16), (758, 1024, 212), (1072, 1448, 300)] {
            let screen = aristotle_screen::Screen::new(w, h, dpi).unwrap();
            let mut text = TextEngine::new(Fonts::embedded());
            let s = Styles::new(crate::text::FamilyId(0)).with_density(screen.density);
            let (tree, view) = MineUi::build_for_size(
                &mut text,
                &s,
                &mine(),
                Size::new(w as i32, h as i32),
            );
            let mut ui = crate::ui::Ui::with_screen(tree, text, screen);
            ui.render();
            let max_row_bottom = view
                .rows
                .iter()
                .map(|&r| ui.tree.rect(r).bottom())
                .max()
                .unwrap_or(0);
            let foot_top = (0..ui.tree.len())
                .map(|i| crate::tree::NodeId(i as u32))
                .filter(|&id| {
                    matches!(
                        ui.tree.node(id).action,
                        Some(action::RETURN_KINDLE | action::OPEN_KUAL)
                    )
                })
                .map(|id| ui.tree.rect(id).y)
                .min()
                .unwrap();
            assert!(
                max_row_bottom <= foot_top,
                "{w}x{h}@{dpi}: entry row bottom ({max_row_bottom}) overlaps foot top ({foot_top})"
            );
        }
    }

    #[test]
    fn landscape_mine_keeps_settings_and_all_entries_visible_and_hittable() {
        for (w, h) in [(1680u32, 1264u32), (1448, 1072)] {
            let mut text = TextEngine::new(Fonts::embedded());
            let s = Styles::new(crate::text::FamilyId(0));
            let (tree, view) =
                MineUi::build_for_size(&mut text, &s, &mine(), Size::new(w as i32, h as i32));
            let mut ui = crate::ui::Ui::new(tree, text, w, h);
            ui.render();
            let bounds = ui.bounds();
            assert_eq!(view.rows.len(), 8);
            let mut found_settings = false;
            for &row in &view.rows {
                let r = ui.tree.rect(row);
                assert!(r.w > 100 && r.h >= 64, "{w}x{h}: row rect too small: {r:?}");
                assert!(
                    r.x >= 0
                        && r.y >= 0
                        && r.right() <= bounds.right()
                        && r.bottom() <= bounds.bottom(),
                    "{w}x{h}: row out of screen bounds: {r:?} vs {bounds:?}"
                );
                let hit = ui.tree.hit(crate::geom::Point {
                    x: r.x + r.w / 2,
                    y: r.y + r.h / 2,
                });
                assert_eq!(
                    hit,
                    crate::tree::Hit::Target(row),
                    "{w}x{h}: row not hittable"
                );
                if ui.tree.node(row).action == Some(action::SETTINGS) {
                    found_settings = true;
                }
            }
            assert!(
                found_settings,
                "{w}x{h}: Settings entry missing in landscape"
            );
        }
    }
}
