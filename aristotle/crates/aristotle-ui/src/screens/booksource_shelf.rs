// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cloud BookSource shelf and its phone pairing dialog.

use aristotle_i18n::{tf, tr, Msg};

use super::library::{
    segment_control_channels, status_line, ChannelVisibility, Segment, StatusLine,
};
use crate::geom::{Insets, Rect, Size};
use crate::nav::{self, Tab};
use crate::text::{Align, Paragraph, TextEngine, TextStyle};
use crate::theme::{home_margin, Styles, CARD, INK, INK_MID, PAPER};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};

/// Actions scoped to the shelf, apart from the shared channel entry.
pub mod action {
    use crate::tree::ActionId;

    /// Opens Cloud BookSource from any shelf.
    pub const CHANNEL: ActionId = 110_000;
    pub const LOCAL: ActionId = 1;
    pub const READEST: ActionId = 2;
    pub const WEREAD: ActionId = 3;
    pub const JIANGUOYUN: ActionId = 4;
    pub const SEARCH: ActionId = 5;
    pub const MANAGE: ActionId = 6;
    pub const REFRESH: ActionId = 7;
    pub const CHECK_UPDATES: ActionId = 8;
    pub const SOURCES: ActionId = 9;
    pub const RESULTS: ActionId = 10;
    pub const TOC: ActionId = 11;
    pub const PREV: ActionId = 12;
    pub const NEXT: ActionId = 13;
    pub const CLOSE_PAIR: ActionId = 14;
    pub const REMOTE_PREV: ActionId = 15;
    pub const REMOTE_NEXT: ActionId = 16;
    pub const FILTER_SOURCES: ActionId = 17;
    pub const CLEAR_FILTER: ActionId = 18;
    pub const RESEARCH: ActionId = 19;
    /// Opens the built-in Z-Library screen directly from the shelf top bar.

    /// Each row action owns an independent range of visible-page slots.
    pub const PAGE_ACTION_SLOTS: ActionId = 64;
    pub const SELECT: ActionId = 1000;
    pub const DOWNLOAD: ActionId = SELECT + PAGE_ACTION_SLOTS;
    pub const CANCEL: ActionId = DOWNLOAD + PAGE_ACTION_SLOTS;
    pub const OPEN: ActionId = CANCEL + PAGE_ACTION_SLOTS;
    pub const TOGGLE_SOURCE: ActionId = OPEN + PAGE_ACTION_SLOTS;
    pub const DETAIL_DOWNLOAD: ActionId = TOGGLE_SOURCE + PAGE_ACTION_SLOTS;
    pub const DETAIL_CANCEL: ActionId = DETAIL_DOWNLOAD + 1;
    pub const DETAIL_OPEN: ActionId = DETAIL_CANCEL + 1;

    /// Decode an action only within the requested visible-row range.
    pub fn slot(id: ActionId, base: ActionId) -> Option<usize> {
        id.checked_sub(base)
            .filter(|offset| *offset < PAGE_ACTION_SLOTS)
            .map(|offset| offset as usize)
    }
}

/// The three views of the Cloud BookSource shelf.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Sources,
    Results,
    Toc,
}

/// One visible action alongside a book or source.
#[derive(Clone, Copy)]
pub struct RowAction {
    pub label: Msg,
    pub base: ActionId,
    pub active: bool,
}

/// Source-filter status and controls shown above the list.
#[derive(Clone, Copy, Default)]
pub struct FilterBar<'a> {
    pub summary: &'a str,
    pub has_selection: bool,
    pub show_filter_button: bool,
    pub show_research_button: bool,
}

/// A source, category, book, or chapter row.
pub struct Row {
    pub title: String,
    pub subtitle: String,
    pub selectable: bool,
    pub buttons: Vec<RowAction>,
}

/// Pairing information safe to display on the device.
pub struct Pairing<'a> {
    pub url: &'a str,
    pub code: &'a str,
    pub expires_at: i64,
    pub now: i64,
}

/// Shelf inputs. Rows contain only the current local page.
pub struct Shelf<'a> {
    pub status: StatusLine<'a>,
    pub local_count: usize,
    pub channels: ChannelVisibility,
    pub view: View,
    pub filter: FilterBar<'a>,
    pub rows: &'a [Row],
    pub detail: Option<&'a Row>,
    pub message: &'a str,
    pub page: usize,
    pub pages: usize,
    pub remote_page: Option<u32>,
    pub remote_more: bool,
    pub pairing: Option<Pairing<'a>>,
}

const CHANNEL_H: i32 = 66;
const CONTROL_H: i32 = 64;
const FILTER_H: i32 = 64;
const MESSAGE_H: i32 = 38;
const ROW_H: i32 = 104;

/// Number of rows that fit on this panel, capped by the action ranges.
pub fn rows_per_page(size: Size, s: &Styles, detail: bool, remote: bool) -> usize {
    let px = |v| s.density.px(v);
    let nav_h = if size.w > size.h { 0 } else { px(nav::HEIGHT) };
    let reserved = px(super::library::STATUS_H)
        + px(CHANNEL_H)
        + 3 * px(CONTROL_H)
        + px(FILTER_H)
        + px(MESSAGE_H)
        + nav_h
        + i32::from(detail) * px(ROW_H)
        + i32::from(remote) * px(CONTROL_H);
    ((size.h - reserved) / px(ROW_H)).clamp(1, action::PAGE_ACTION_SLOTS as i32) as usize
}

fn line(t: &mut Tree, text: &str, style: TextStyle) -> NodeId {
    let mut paragraph = Paragraph::plain(text, style, Align::Left);
    paragraph.style.max_lines = Some(1);
    t.text(paragraph)
}

fn button_styled(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    id: Option<ActionId>,
    active: bool,
    on_card: bool,
) -> NodeId {
    let chosen = id.is_none() || active;
    let gray = if chosen { PAPER } else { INK };
    let label = line(t, label, s.font_xs().gray(gray));
    let label = t.align(0.5, 0.5, label);
    let (bg, border_w, border_color) = if chosen {
        (INK, 0, 0)
    } else if on_card {
        (PAPER, 1, INK)
    } else {
        (CARD, 0, 0)
    };
    let mut node = Node::column(0)
        .flex(1)
        .bg(bg)
        .border(border_w, border_color, 12);
    if let Some(id) = id {
        node = node.action(id).feedback(Feedback::Invert);
    }
    t.add(node, [label])
}

fn button(t: &mut Tree, s: &Styles, label: &str, id: Option<ActionId>) -> NodeId {
    button_styled(t, s, label, id, false, false)
}

fn controls(t: &mut Tree, children: impl IntoIterator<Item = NodeId>) -> NodeId {
    let row = t.add(Node::row(6).cross(Cross::Stretch), children);
    t.fixed(None, Some(CONTROL_H), Some(row))
}

fn filter_bar(t: &mut Tree, s: &Styles, filter: &FilterBar<'_>) -> NodeId {
    let summary = line(t, filter.summary, s.font_xs().gray(INK));
    let summary = t.align(0.0, 0.5, summary);
    let summary_box = t.add(Node::column(0).flex(3).cross(Cross::Stretch), [summary]);
    let mut children = vec![summary_box];
    if filter.show_research_button {
        children.push(button_styled(
            t,
            s,
            tr(Msg::BooksourceResearch),
            Some(action::RESEARCH),
            true,
            false,
        ));
    }
    if filter.show_filter_button {
        children.push(button(
            t,
            s,
            tr(Msg::BooksourceFilterSources),
            Some(action::FILTER_SOURCES),
        ));
    }
    if filter.has_selection {
        children.push(button(
            t,
            s,
            tr(Msg::BooksourceFilterClear),
            Some(action::CLEAR_FILTER),
        ));
    }
    let row = t.add(Node::row(6).cross(Cross::Stretch), children);
    t.fixed(None, Some(FILTER_H), Some(row))
}

fn margins(t: &mut Tree, child: NodeId) -> NodeId {
    t.pad(Insets::new(0, home_margin(), 0, home_margin()), child)
}

fn book_row(t: &mut Tree, s: &Styles, row: &Row, slot: ActionId) -> NodeId {
    let title = line(t, &row.title, s.font_sm().bold().line_height(1.25));
    let subtitle = line(
        t,
        &row.subtitle,
        s.font_xs().gray(INK_MID).line_height(1.25),
    );
    let mut text = Node::column(2).flex(3).cross(Cross::Start);
    if row.selectable {
        text = text
            .action(action::SELECT + slot)
            .feedback(Feedback::Invert);
    }
    let title_area = t.add(text, [title, subtitle]);
    let mut children = vec![title_area];
    for b in &row.buttons {
        children.push(button_styled(
            t,
            s,
            tr(b.label),
            Some(b.base + slot),
            b.active,
            true,
        ));
    }
    let inner = t.add(Node::row(8).cross(Cross::Center), children);
    let padded = t.pad(Insets::new(8, 12, 8, 12), inner);
    let card = t.add(Node::column(0).bg(CARD).border(0, 0, 12), [padded]);
    t.fixed(None, Some(ROW_H), Some(card))
}

struct Qr(crate::widgets::GrayImage);

impl Widget for Qr {
    fn measure(&mut self, c: Constraints, _: &mut TextEngine) -> Size {
        c.constrain(Size::new(self.0.width as i32, self.0.height as i32))
    }

    fn paint(&self, r: Rect, cx: &mut PaintCx) {
        let im = &self.0;
        cx.painter.blit_gray(
            r.x + (r.w - im.width as i32) / 2,
            r.y + (r.h - im.height as i32) / 2,
            im.width,
            im.height,
            im.width as usize,
            &im.pixels,
        );
    }
}

fn attach_pairing(t: &mut Tree, s: &Styles, size: Size, pair: &Pairing<'_>) {
    let remaining = pair.expires_at.saturating_sub(pair.now);
    let target = (size.w / 2).min(size.h / 3).min(s.density.px(340));
    let title = t.label(tr(Msg::BooksourceManage), s.font_sm().bold());
    let mut children = vec![title];
    if remaining > 0 {
        let hint = t.label(tr(Msg::BooksourcePairHint), s.font_xs());
        children.push(hint);
        if let Some(image) = super::weread_login::render_qr(pair.url, target) {
            let side = image.width as i32;
            let qr = t.custom(Qr(image));
            children.push(t.fixed_pixels(Some(side), Some(side), Some(qr)));
        } else {
            children.push(t.label(tr(Msg::BooksourceQrFailed), s.font_xs()));
        }
        let code = tf!(Msg::BooksourcePairCode, code = pair.code);
        children.push(t.label(&code, s.font_sm().bold()));
    }
    let expiry = if remaining > 0 {
        tf!(
            Msg::BooksourcePairExpiry,
            minutes = remaining.saturating_add(59) / 60
        )
    } else {
        tr(Msg::BooksourcePairExpired).to_string()
    };
    children.push(t.label(&expiry, s.font_xs()));
    let renew = button(t, s, tr(Msg::BooksourceNewCode), Some(action::MANAGE));
    let close = button(t, s, tr(Msg::CommonClose), Some(action::CLOSE_PAIR));
    children.push(controls(t, [renew, close]));
    let contents = t.add(Node::column(8).cross(Cross::Center), children);
    let padded = t.pad(Insets::all(20), contents);
    let card = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [padded]);
    let card = t.fixed(Some(500), None, Some(card));
    let center = t.align(0.5, 0.5, card);
    let scrim = t.add(Node::plain().bg(INK_MID).action(action::CLOSE_PAIR), []);
    let overlay = t.add(Node::new(Kind::Stack), [scrim, center]);
    t.attach_overlay(overlay);
}

/// Build the shelf with actions for only its current page.
pub fn build(s: &Styles, size: Size, shelf: &Shelf<'_>) -> Tree {
    let mut t = Tree::new();
    let status = status_line(&mut t, s, &shelf.status);
    let status = margins(&mut t, status.root);
    let channels = segment_control_channels(
        &mut t,
        s,
        shelf.local_count,
        Segment::BookSource,
        Some(action::LOCAL),
        Some(action::READEST),
        Some(action::WEREAD),
        Some(action::JIANGUOYUN),
        shelf.channels,
    );
    let channels = t.fixed(None, Some(CHANNEL_H), Some(channels));
    let top = [
        (Msg::CommonSearch, action::SEARCH),
        (Msg::BooksourceManage, action::MANAGE),
        (Msg::BooksourceRefresh, action::REFRESH),
        (Msg::BooksourceCheckUpdates, action::CHECK_UPDATES),
    ]
    .map(|(label, id)| button(&mut t, s, tr(label), Some(id)));
    let top = controls(&mut t, top);
    let tabs = [
        (Msg::BooksourceSources, View::Sources, action::SOURCES),
        (Msg::BooksourceResults, View::Results, action::RESULTS),
        (Msg::BooksourceToc, View::Toc, action::TOC),
    ]
    .map(|(label, view, id)| button(&mut t, s, tr(label), (view != shelf.view).then_some(id)));
    let tabs = controls(&mut t, tabs);
    let filter = filter_bar(&mut t, s, &shelf.filter);
    let message = line(&mut t, shelf.message, s.font_xs().gray(INK_MID));
    let message = t.fixed(None, Some(MESSAGE_H), Some(message));
    let mut body = vec![channels, top, tabs, filter, message];
    if let Some(detail) = shelf.detail {
        body.push(book_row(&mut t, s, detail, 0));
    }
    for (slot, row) in shelf
        .rows
        .iter()
        .take(action::PAGE_ACTION_SLOTS as usize)
        .enumerate()
    {
        body.push(book_row(&mut t, s, row, slot as ActionId));
    }
    body.push(t.spacer(1));

    let mut pager = Vec::new();
    if shelf.page > 0 {
        pager.push(button(
            &mut t,
            s,
            tr(Msg::BooksourcePrevious),
            Some(action::PREV),
        ));
    }
    let page = tf!(
        Msg::LibraryPagerPageOf,
        page = shelf.page + 1,
        count = shelf.pages
    );
    let page = line(&mut t, &page, s.font_xs());
    pager.push(t.align(0.5, 0.5, page));
    if shelf.page + 1 < shelf.pages {
        pager.push(button(
            &mut t,
            s,
            tr(Msg::BooksourceNext),
            Some(action::NEXT),
        ));
    }
    body.push(controls(&mut t, pager));
    if let Some(page) = shelf.remote_page {
        let mut pager = Vec::new();
        if page > 1 {
            pager.push(button(&mut t, s, "«", Some(action::REMOTE_PREV)));
        }
        let label = tf!(Msg::BooksourcePage, page = page);
        pager.push(t.label(&label, s.font_xs()));
        if shelf.remote_more {
            pager.push(button(&mut t, s, "»", Some(action::REMOTE_NEXT)));
        }
        body.push(controls(&mut t, pager));
    }
    let body = t.add(Node::column(0).flex(1).cross(Cross::Stretch), body);
    let body = margins(&mut t, body);
    let body = t.add(Node::column(0).flex(1).cross(Cross::Stretch), [body]);
    let mut chrome = vec![status, body];
    if size.w <= size.h {
        chrome.push(nav::build(&mut t, s, Tab::Library).root);
    }
    let root = t.add(Node::column(0).cross(Cross::Stretch).bg(PAPER), chrome);
    t.set_root(root);
    if let Some(pair) = &shelf.pairing {
        attach_pairing(&mut t, s, size, pair);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{FamilyId, FontData, Fonts};
    use crate::tree::Hit;
    use aristotle_screen::Density;

    #[test]
    fn chinese_title_and_subtitle_fit_in_the_row_at_both_densities() {
        let mut fonts = Fonts::embedded();
        let face = fonts
            .add_face(FontData::Static(include_bytes!(
                "../../assets/test-fonts/CjkFixture-Regular.ttf"
            )))
            .unwrap();
        let cjk = fonts
            .add_family("Noto Sans SC", [Some(face), None, None, None])
            .unwrap();
        fonts.add_fallback(cjk);
        let mut text = TextEngine::new(fonts);
        let row = Row {
            title: "墨阅排版样张".into(),
            subtitle: "紅樓夢".into(),
            selectable: true,
            buttons: vec![RowAction {
                label: Msg::BooksourceOpen,
                base: action::OPEN,
                active: false,
            }],
        };

        for (width, dpi) in [(600, 167), (1072, 300)] {
            let density = Density::new(dpi).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(density);
            let mut tree = Tree::new();
            tree.set_density(density);
            let root = book_row(&mut tree, &styles, &row, 0);
            tree.set_root(root);
            let height = density.px(ROW_H);
            tree.layout(Rect::new(0, 0, width, height), &mut text);

            let text_column = (0..tree.len() as u32)
                .map(NodeId)
                .find(|&id| tree.node(id).action == Some(action::SELECT))
                .unwrap();
            let [title_id, subtitle_id] = tree.node(text_column).children[..] else {
                panic!("expected a title and subtitle");
            };
            let title = tree.rect(title_id);
            let subtitle = tree.rect(subtitle_id);
            let padding = density.px(8);
            assert!(title.y >= padding, "{dpi} DPI: {title:?}");
            assert!(title.y + title.h <= subtitle.y, "{dpi} DPI: {subtitle:?}");
            assert!(
                subtitle.y + subtitle.h <= height - padding,
                "{dpi} DPI: {subtitle:?}"
            );
            for (id, rect) in [(title_id, title), (subtitle_id, subtitle)] {
                let Kind::Text {
                    cache: Some((_, layout)),
                    ..
                } = &tree.node(id).kind
                else {
                    panic!("missing row text layout");
                };
                assert_eq!(layout.lines.len(), 1);
                assert!(layout
                    .runs
                    .iter()
                    .all(|run| run.glyphs.iter().all(|glyph| glyph.face.face == face)));
                assert_eq!(rect.h, layout.height.ceil() as i32, "{dpi} DPI: {rect:?}");
            }
        }
    }

    #[test]
    fn row_actions_do_not_overlap_shared_actions() {
        let row_bases = [
            action::SELECT,
            action::DOWNLOAD,
            action::CANCEL,
            action::OPEN,
            action::TOGGLE_SOURCE,
        ];
        let fixed_actions = [
            action::CHANNEL,
            action::LOCAL,
            action::READEST,
            action::WEREAD,
            action::JIANGUOYUN,
            action::SEARCH,
            action::MANAGE,
            action::REFRESH,
            action::CHECK_UPDATES,
            action::SOURCES,
            action::RESULTS,
            action::TOC,
            action::PREV,
            action::NEXT,
            action::CLOSE_PAIR,
            action::REMOTE_PREV,
            action::REMOTE_NEXT,
            action::FILTER_SOURCES,
            action::CLEAR_FILTER,
            action::RESEARCH,
            super::super::zlibrary::action::CHANNEL,
            action::DETAIL_DOWNLOAD,
            action::DETAIL_CANCEL,
            action::DETAIL_OPEN,
            crate::status::action::QUICK_PANEL,
        ];
        let unique: std::collections::HashSet<_> = fixed_actions.into_iter().collect();
        assert_eq!(unique.len(), fixed_actions.len());

        for (idx, &base) in row_bases.iter().enumerate() {
            assert!(base >= 1000);
            for (other_idx, &other_base) in row_bases.iter().enumerate() {
                if idx != other_idx {
                    for slot in 0..action::PAGE_ACTION_SLOTS {
                        assert_eq!(action::slot(base + slot, other_base), None);
                    }
                }
            }
            for shared in fixed_actions
                .into_iter()
                .chain(nav::action::TAB..nav::action::TAB + Tab::ALL.len() as ActionId)
            {
                assert_eq!(action::slot(shared, base), None);
            }
        }
    }

    #[test]
    fn page_actions_fit_on_device_and_pairing_blocks_underlay() {
        let mut text = TextEngine::new(Fonts::embedded());
        for (w, h, dpi) in [(600, 800, 167), (800, 600, 167), (1072, 1448, 300)] {
            let density = Density::new(dpi).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(density);
            let size = Size::new(w, h);
            let count = rows_per_page(size, &styles, false, true);
            let rows: Vec<_> = (0..count)
                .map(|_| Row {
                    title: "Public-domain test book".into(),
                    subtitle: "Author".into(),
                    selectable: true,
                    buttons: vec![RowAction {
                        label: Msg::BooksourceOpen,
                        base: action::OPEN,
                        active: false,
                    }],
                })
                .collect();
            let mut shelf = Shelf {
                status: StatusLine {
                    clock: "12:30",
                    battery: None,
                    charging: false,
                },
                local_count: 1,
                channels: ChannelVisibility {
                    readest: true,
                    weread: true,
                    jianguoyun: true,
                },
                view: View::Results,
                filter: FilterBar {
                    summary: "匹配：已选 2 个书源",
                    has_selection: true,
                    show_filter_button: true,
                    show_research_button: true,
                },
                rows: &rows,
                detail: None,
                message: "",
                page: 0,
                pages: 2,
                remote_page: Some(1),
                remote_more: true,
                pairing: None,
            };
            let mut tree = build(&styles, size, &shelf);
            tree.set_density(density);
            tree.layout(Rect::new(0, 0, w, h), &mut text);
            let mut slots = Vec::new();
            let mut filter_rects = Vec::new();
            for i in 0..tree.len() {
                let node = NodeId(i as u32);
                if let Some(id) = tree.node(node).action {
                    let rect = tree.rect(node);
                    if let Some(slot) = action::slot(id, action::OPEN) {
                        assert!(
                            rect.w > 0
                                && rect.h > 0
                                && rect.x + rect.w <= w
                                && rect.y + rect.h <= h,
                            "{w}×{h}: {rect:?}"
                        );
                        slots.push(slot);
                    } else if matches!(
                        id,
                        action::RESEARCH | action::FILTER_SOURCES | action::CLEAR_FILTER
                    ) {
                        assert!(
                            rect.w > 0
                                && rect.h >= density.px(FILTER_H)
                                && rect.x + rect.w <= w
                                && rect.y + rect.h <= h,
                            "{w}×{h} filter action {id}: {rect:?}"
                        );
                        filter_rects.push(rect);
                    }
                }
            }
            assert_eq!(slots, (0..count).collect::<Vec<_>>());
            assert_eq!(filter_rects.len(), 3);
            for pair in filter_rects.windows(2) {
                assert!(
                    pair[0].x + pair[0].w <= pair[1].x,
                    "{w}×{h}: filter buttons overlap: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
            assert_eq!(action::slot(action::DETAIL_OPEN, action::OPEN), None);

            // Verify View::Sources toggle buttons also fit cleanly on every panel.
            let source_count = rows_per_page(size, &styles, false, false);
            let source_rows: Vec<_> = (0..source_count)
                .map(|idx| Row {
                    title: format!("Source {idx}"),
                    subtitle: "Group".into(),
                    selectable: true,
                    buttons: vec![RowAction {
                        label: if idx % 2 == 0 {
                            Msg::BooksourceFilterPicked
                        } else {
                            Msg::BooksourceFilterPick
                        },
                        base: action::TOGGLE_SOURCE,
                        active: idx % 2 == 0,
                    }],
                })
                .collect();
            let sources_shelf = Shelf {
                status: shelf.status,
                local_count: 1,
                channels: shelf.channels,
                view: View::Sources,
                filter: FilterBar {
                    summary: "匹配：Source 0",
                    has_selection: true,
                    show_filter_button: false,
                    show_research_button: false,
                },
                rows: &source_rows,
                detail: None,
                message: "",
                page: 0,
                pages: 1,
                remote_page: None,
                remote_more: false,
                pairing: None,
            };
            let mut tree = build(&styles, size, &sources_shelf);
            tree.set_density(density);
            tree.layout(Rect::new(0, 0, w, h), &mut text);
            let mut toggle_slots = Vec::new();
            for i in 0..tree.len() {
                let node = NodeId(i as u32);
                if let Some(slot) = tree
                    .node(node)
                    .action
                    .and_then(|id| action::slot(id, action::TOGGLE_SOURCE))
                {
                    let rect = tree.rect(node);
                    assert!(
                        rect.w > 0 && rect.h > 0 && rect.x + rect.w <= w && rect.y + rect.h <= h,
                        "{w}×{h} toggle slot {slot}: {rect:?}"
                    );
                    toggle_slots.push(slot);
                }
            }
            assert_eq!(toggle_slots, (0..source_count).collect::<Vec<_>>());

            shelf.pairing = Some(Pairing {
                url: "https://example.com/manage?code=TEST123",
                code: "TEST123",
                now: 10,
                expires_at: 120,
            });
            let mut tree = build(&styles, size, &shelf);
            tree.set_density(density);
            tree.layout(Rect::new(0, 0, w, h), &mut text);
            assert!(
                matches!(tree.hit(crate::geom::Point { x: 2, y: h - 2 }), Hit::Target(node)
                if tree.node(node).action == Some(action::CLOSE_PAIR))
            );
        }
    }
}
