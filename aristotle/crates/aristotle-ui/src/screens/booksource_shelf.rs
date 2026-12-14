// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cloud BookSource shelf: default source selector, keyword search, download to
//! local library, and add-source modal (QR JSON drag-and-drop or online URL).
//!
//! Layout strictly mirrors [`super::library`]: status bar -> header -> channel
//! segmented control -> controls/list -> pager -> bottom navigation bar.

use aristotle_i18n::{tf, tr, Msg};

use super::icon_button;
use super::library::{
    segment_control_channels, status_line, ChannelVisibility, Segment, StatusLine,
};
use super::moyue::text as zh_en;
use crate::geom::{Insets, Rect, Size};
use crate::icons::Icon;
use crate::keyboard::{
    action as kb_action, build_keyboard, to_simplified_str, InputMode, KeyboardState,
};
use crate::layout_spec::LibrarySpec;
use crate::nav::{self, Tab};
use crate::text::{
    layout_paragraph, Align, FamilyId, NoHyphenation, Paragraph, TextEngine, TextStyle,
};
use crate::theme::{home_margin, Styles, CARD, INK, INK_2, INK_3, INK_MID, PAPER};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};

/// Actions scoped to the Cloud BookSource shelf.
pub mod action {
    use crate::tree::ActionId;

    /// Opens Cloud BookSource from any shelf.
    pub const CHANNEL: ActionId = 110_000;
    pub const LOCAL: ActionId = 1;
    pub const READEST: ActionId = 2;
    pub const WEREAD: ActionId = 3;
    pub const JIANGUOYUN: ActionId = 4;

    pub const OPEN_SOURCE_PICKER: ActionId = 5;
    pub const CLOSE_SOURCE_PICKER: ActionId = 6;
    pub const ADD_SOURCE: ActionId = 7;
    pub const CLOSE_ADD_SOURCE: ActionId = 8;
    pub const SUBMIT_ADD_URL: ActionId = 9;
    pub const OPEN_SEARCH: ActionId = 10;
    pub const CLOSE_SEARCH: ActionId = 11;
    pub const SUBMIT_SEARCH: ActionId = 12;
    pub const PREV: ActionId = 13;
    pub const NEXT: ActionId = 14;

    /// Pick default source `SELECT_SOURCE_BASE + i`.
    pub const SELECT_SOURCE_BASE: ActionId = 100;
    pub const MAX_SOURCE_SLOTS: ActionId = 64;

    /// Each visible book row owns an independent range of slots.
    pub const PAGE_ACTION_SLOTS: ActionId = 64;
    pub const DOWNLOAD: ActionId = 72_000;
    pub const CANCEL: ActionId = DOWNLOAD + PAGE_ACTION_SLOTS;
    pub const OPEN: ActionId = CANCEL + PAGE_ACTION_SLOTS;

    /// Decode an action within `[base, base + PAGE_ACTION_SLOTS)`.
    pub fn slot(id: ActionId, base: ActionId) -> Option<usize> {
        id.checked_sub(base)
            .filter(|offset| *offset < PAGE_ACTION_SLOTS)
            .map(|offset| offset as usize)
    }
}

/// One visible action alongside a book row.
#[derive(Clone, Copy)]
pub struct RowAction {
    pub label: Msg,
    pub base: ActionId,
    pub active: bool,
}

/// A search result book row.
pub struct Row {
    pub title: String,
    pub subtitle: String,
    pub buttons: Vec<RowAction>,
}

/// One selectable book source in the default-source picker.
pub struct SourceChoice<'a> {
    pub name: &'a str,
    pub detail: &'a str,
    pub selected: bool,
}

/// Result of routing an action into [`BookSourceTextInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputOutcome {
    None,
    Changed,
    Cancel,
    Submit(String),
}

/// Reusable on-screen keyboard input state for BookSource search and URL import.
#[derive(Clone, Debug)]
pub struct BookSourceTextInput {
    pub keyboard: KeyboardState,
}

impl BookSourceTextInput {
    pub fn new(initial: &str, chinese_default: bool) -> Self {
        let mut keyboard = KeyboardState::new();
        keyboard.set_mode(if chinese_default {
            InputMode::Chinese
        } else {
            InputMode::English
        });
        keyboard.committed = initial.to_string();
        Self { keyboard }
    }

    pub fn text(&self) -> String {
        let mut out = self.keyboard.committed.clone();
        if !self.keyboard.pinyin.is_empty() {
            if self.keyboard.mode == InputMode::Chinese {
                out.push_str(&to_simplified_str(&self.keyboard.pinyin));
            } else {
                out.push_str(&self.keyboard.pinyin);
            }
        }
        out
    }

    pub fn handle_action(
        &mut self,
        id: ActionId,
        submit_id: ActionId,
        cancel_id: ActionId,
    ) -> TextInputOutcome {
        if id == cancel_id {
            return TextInputOutcome::Cancel;
        }
        if id == submit_id || id == kb_action::CONFIRM {
            let val = self.text().trim().to_string();
            if val.is_empty() {
                return TextInputOutcome::None;
            }
            return TextInputOutcome::Submit(val);
        }
        if handle_keyboard_action(&mut self.keyboard, id) {
            TextInputOutcome::Changed
        } else {
            TextInputOutcome::None
        }
    }
}

fn handle_keyboard_action(keyboard: &mut KeyboardState, id: ActionId) -> bool {
    match id {
        kb_action::CAND_PREV => {
            keyboard.prev_cand_page();
            true
        }
        kb_action::CAND_NEXT => {
            keyboard.next_cand_page();
            true
        }
        id if (kb_action::CAND_BASE..kb_action::CAND_BASE + 10).contains(&id) => {
            let idx = (id - kb_action::CAND_BASE) as usize;
            keyboard.pick_candidate(idx)
        }
        kb_action::MODE_ZH => {
            keyboard.set_mode(InputMode::Chinese);
            true
        }
        kb_action::MODE_EN => {
            keyboard.set_mode(InputMode::English);
            true
        }
        kb_action::SCHEME_FULL
        | kb_action::SCHEME_XIAOHE
        | kb_action::SCHEME_ZIRANMA
        | kb_action::SCHEME_CYCLE => crate::keyboard::handle_action(keyboard, id),
        kb_action::TOGGLE_PAGE => {
            keyboard.toggle_page();
            true
        }
        kb_action::SHIFT => {
            keyboard.press_shift();
            true
        }
        kb_action::SPACE => {
            keyboard.press_space();
            true
        }
        kb_action::DELETE => {
            keyboard.press_delete();
            true
        }
        id if (kb_action::KEY_BASE..kb_action::KEY_BASE + 0x1000).contains(&id) => {
            if let Some(ch) = char::from_u32(id - kb_action::KEY_BASE) {
                keyboard.press_key(ch);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Add-source modal model (QR JSON drag-and-drop + online URL input).
pub struct AddSourceModal<'a> {
    pub qr_url: Option<&'a str>,
    pub url_input: &'a BookSourceTextInput,
    pub busy: bool,
    pub message: &'a str,
}

/// Shelf inputs for Cloud BookSource.
pub struct Shelf<'a> {
    pub status: StatusLine<'a>,
    pub local_count: usize,
    pub channels: ChannelVisibility,
    pub default_source_name: &'a str,
    pub sources: &'a [SourceChoice<'a>],
    pub show_source_picker: bool,
    pub add_source: Option<AddSourceModal<'a>>,
    pub query: &'a str,
    pub search_input: Option<&'a BookSourceTextInput>,
    pub rows: &'a [Row],
    pub message: &'a str,
    pub page: usize,
    pub pages: usize,
}

const CHANNEL_H: i32 = 76;
const TOOLBAR_H: i32 = 70;
const MESSAGE_H: i32 = 40;
const PAGER_H: i32 = 64;
const ROW_H: i32 = 104;
const ROW_GAP: i32 = 6;

/// Number of result rows that fit on this panel, matching `library.rs` vertical budget.
pub fn rows_per_page(size: Size, s: &Styles) -> usize {
    let px = |v| s.density.px(v);
    let spec = LibrarySpec::for_size(size, s.density);
    let nav_h = if size.w > size.h { 0 } else { px(nav::HEIGHT) };
    let reserved = px(super::library::STATUS_H)
        + px(spec.header_h)
        + px(CHANNEL_H + 16)
        + px(TOOLBAR_H + 8)
        + px(MESSAGE_H)
        + px(PAGER_H)
        + nav_h
        + px(16);
    ((size.h - reserved) / (px(ROW_H) + px(ROW_GAP))).clamp(1, action::PAGE_ACTION_SLOTS as i32)
        as usize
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
    let label = line(t, label, s.font_xs().bold().gray(gray));
    let label = t.align(0.5, 0.5, label);
    let padded = t.pad(Insets::vh(8, 12), label);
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
    t.add(node, [padded])
}

fn pill_button(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    id: Option<ActionId>,
    primary: bool,
) -> NodeId {
    let gray = if primary { PAPER } else { INK };
    let text = line(t, label, s.font_xs().bold().gray(gray));
    let padded = t.pad(Insets::vh(14, 16), text);
    let (bg, bw, bc) = if primary {
        (INK, 0, 0)
    } else {
        (PAPER, 1, INK)
    };
    let mut node = Node::column(0)
        .cross(Cross::Center)
        .bg(bg)
        .border(bw, bc, 14);
    if let Some(id) = id {
        node = node.action(id).feedback(Feedback::Invert);
    }
    t.add(node, [padded])
}

fn margins(t: &mut Tree, child: NodeId) -> NodeId {
    t.pad(Insets::new(0, home_margin(), 0, home_margin()), child)
}

#[derive(Clone, Debug)]
struct InputBoxWidget {
    text: String,
    pinyin: String,
    placeholder: String,
    focused: bool,
    height_px: i32,
    font_px: f32,
    pad_x: f32,
    radius: f32,
}

impl Widget for InputBoxWidget {
    fn measure(&mut self, c: Constraints, _text: &mut TextEngine) -> Size {
        Size::new(c.max.w, self.height_px)
    }

    fn paint(&self, rect: Rect, cx: &mut PaintCx) {
        let p = &mut cx.painter;
        p.fill_round_rect(rect, self.radius, 255);
        p.stroke_round_rect(rect, self.radius, if self.focused { 2.0 } else { 1.0 }, 0);

        let style = TextStyle::new(FamilyId(0), self.font_px).gray(INK);
        let placeholder_style = TextStyle::new(FamilyId(0), self.font_px).gray(INK_3);
        let line_h = (self.font_px * 1.25).round();
        let curr_x = rect.x as f32 + self.pad_x;
        let baseline_y = rect.y as f32 + ((rect.h as f32 - line_h) / 2.0).max(2.0);
        let avail_w = (rect.w as f32 - self.pad_x * 2.0).max(8.0);

        if self.text.is_empty() && self.pinyin.is_empty() {
            if !self.placeholder.is_empty() {
                let mut para = Paragraph::plain(&self.placeholder, placeholder_style, Align::Left);
                para.style.max_lines = Some(1);
                let layout = layout_paragraph(cx.text, &para, avail_w, &NoHyphenation);
                layout.draw(cx.text, p, curr_x, baseline_y);
            }
            if self.focused {
                p.fill_rect(
                    Rect::new(curr_x as i32, baseline_y as i32, 2, line_h as i32),
                    0,
                );
            }
            return;
        }

        let mut shown = self.text.clone();
        if self.focused && !self.pinyin.is_empty() {
            if !shown.is_empty() {
                shown.push(' ');
            }
            shown.push_str(&self.pinyin);
        }
        let mut para = Paragraph::plain(&shown, style, Align::Left);
        para.style.max_lines = Some(1);
        let layout = layout_paragraph(cx.text, &para, avail_w, &NoHyphenation);
        layout.draw(cx.text, p, curr_x, baseline_y);
        if self.focused {
            let cursor_x = (curr_x + layout.width + 2.0).min((rect.right() - 4) as f32);
            p.fill_rect(
                Rect::new(cursor_x as i32, baseline_y as i32, 2, line_h as i32),
                0,
            );
        }
    }
}

fn input_box(t: &mut Tree, s: &Styles, input: &BookSourceTextInput, placeholder: &str) -> NodeId {
    let height_px = s.density.px(64).max(34);
    let font_px = (s.density.px(26) as f32).max(14.0);
    t.add(
        Node::new(Kind::Custom(Box::new(InputBoxWidget {
            text: input.keyboard.committed.clone(),
            pinyin: input.keyboard.pinyin.clone(),
            placeholder: placeholder.to_string(),
            focused: true,
            height_px,
            font_px,
            pad_x: s.density.px(14) as f32,
            radius: s.density.px(12) as f32,
        }))),
        [],
    )
}

fn book_row(t: &mut Tree, s: &Styles, row: &Row, slot: ActionId) -> NodeId {
    let title = line(t, &row.title, s.font_sm().bold().line_height(1.25));
    let subtitle = line(
        t,
        &row.subtitle,
        s.font_xs().gray(INK_MID).line_height(1.25),
    );
    let title_area = t.add(
        Node::column(2).flex(3).cross(Cross::Start),
        [title, subtitle],
    );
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

fn attach_source_picker(t: &mut Tree, s: &Styles, sources: &[SourceChoice<'_>]) {
    let title = t.label(
        zh_en("选择默认书源", "Default Book Source"),
        s.font_sm().bold(),
    );
    let mut items = vec![title];
    if sources.is_empty() {
        items.push(t.label(
            zh_en("暂无书源，请先添加书源", "No sources yet. Add one first."),
            s.font_xs().gray(INK_2),
        ));
    } else {
        for (i, src) in sources
            .iter()
            .take(action::MAX_SOURCE_SLOTS as usize)
            .enumerate()
        {
            let name = line(t, src.name, s.font_sm().bold().gray(INK));
            let detail = line(t, src.detail, s.font_xs().gray(INK_2));
            let col = t.add(Node::column(2).flex(1).cross(Cross::Start), [name, detail]);
            let mut row_children = vec![col];
            if src.selected {
                row_children.push(t.icon(Icon::Check, 28, INK));
            }
            let row = t.add(Node::row(10).cross(Cross::Center), row_children);
            let padded = t.pad(Insets::vh(10, 14), row);
            let card = t.add(
                Node::new(Kind::MinSize(Size::new(0, 68)))
                    .bg(if src.selected { CARD } else { PAPER })
                    .border(
                        if src.selected { 2 } else { 1 },
                        if src.selected { INK } else { INK_3 },
                        12,
                    )
                    .action(action::SELECT_SOURCE_BASE + i as ActionId)
                    .feedback(Feedback::Invert),
                [padded],
            );
            items.push(card);
        }
    }
    let add_btn = button_styled(
        t,
        s,
        zh_en("+ 添加书源", "+ Add Source"),
        Some(action::ADD_SOURCE),
        false,
        false,
    );
    let close_btn = button_styled(
        t,
        s,
        tr(Msg::CommonClose),
        Some(action::CLOSE_SOURCE_PICKER),
        true,
        false,
    );
    let footer = t.add(Node::row(8).cross(Cross::Stretch), [add_btn, close_btn]);
    let footer = t.fixed(None, Some(60), Some(footer));
    items.push(footer);

    let contents = t.add(Node::column(8).cross(Cross::Stretch), items);
    let padded = t.pad(Insets::all(20), contents);
    let card = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [padded]);
    let card = t.fixed(Some(560), None, Some(card));
    let center = t.align(0.5, 0.5, card);
    let scrim = t.add(
        Node::plain()
            .bg(INK_MID)
            .action(action::CLOSE_SOURCE_PICKER),
        [],
    );
    let overlay = t.add(Node::new(Kind::Stack), [scrim, center]);
    t.attach_overlay(overlay);
}

fn attach_add_source(t: &mut Tree, s: &Styles, size: Size, add: &AddSourceModal<'_>) {
    let title = t.label(zh_en("添加书源", "Add Book Source"), s.font_sm().bold());
    let mut children = vec![title];

    if let Some(qr_url) = add.qr_url {
        let hint = t.label(
            zh_en(
                "手机/电脑扫码拖入书源 JSON，或粘贴 JSON/网址：",
                "Scan QR to drag-drop JSON or paste source URL:",
            ),
            s.font_xs().gray(INK_2),
        );
        children.push(hint);
        let target = (size.w / 3).min(size.h / 5).min(s.density.px(220));
        if let Some(image) = super::weread_login::render_qr(qr_url, target) {
            let side = image.width as i32;
            let qr = t.custom(Qr(image));
            children.push(t.fixed_pixels(Some(side), Some(side), Some(qr)));
        }
        children.push(line(t, qr_url, s.font_xs().gray(INK_MID)));
    }

    let url_label = t.label(
        zh_en(
            "或填写在线书源地址 (JSON)：",
            "Or enter online book source URL (JSON):",
        ),
        s.font_xs().bold().gray(INK),
    );
    children.push(url_label);
    let url_field = input_box(t, s, add.url_input, "https://example.com/booksource.json");
    children.push(url_field);

    if !add.message.is_empty() {
        children.push(line(t, add.message, s.font_xs().gray(INK_2)));
    }

    let import_label = if add.busy {
        zh_en("导入中...", "Importing...")
    } else {
        zh_en("导入", "Import")
    };
    let import_btn = button_styled(
        t,
        s,
        import_label,
        (!add.busy).then_some(action::SUBMIT_ADD_URL),
        true,
        false,
    );
    let close_btn = button_styled(
        t,
        s,
        tr(Msg::CommonClose),
        Some(action::CLOSE_ADD_SOURCE),
        false,
        false,
    );
    let btn_row = t.add(Node::row(8).cross(Cross::Stretch), [import_btn, close_btn]);
    children.push(t.fixed(None, Some(60), Some(btn_row)));

    let contents = t.add(Node::column(8).cross(Cross::Stretch), children);
    let padded = t.pad(Insets::all(18), contents);
    let card = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [padded]);
    let card = t.fixed(Some(580), None, Some(card));
    let card_centered = t.align(0.5, 0.25, card);

    let mut kb_styles = s.clone();
    let dpi = s.density.dpi() * 4 / 5;
    kb_styles.density = crate::geom::Density::new(dpi).unwrap_or(s.density);
    let kb_node = build_keyboard(
        t,
        &kb_styles,
        &add.url_input.keyboard,
        zh_en("导入", "Import"),
    );
    let top_area = t.add(Node::column(0).flex(1), [card_centered]);
    let modal_col = t.add(Node::column(0).cross(Cross::Stretch), [top_area, kb_node]);

    let scrim = t.add(
        Node::plain().bg(INK_MID).action(action::CLOSE_ADD_SOURCE),
        [],
    );
    let overlay = t.add(Node::new(Kind::Stack), [scrim, modal_col]);
    t.attach_overlay(overlay);
}

/// Build the Cloud BookSource shelf strictly aligned with `library.rs` layout.
pub fn build(s: &Styles, size: Size, shelf: &Shelf<'_>) -> Tree {
    let mut t = Tree::new();
    let spec = LibrarySpec::for_size(size, s.density);

    // 1. Status bar (matching library.rs)
    let status = status_line(&mut t, s, &shelf.status);
    let status = margins(&mut t, status.root);

    // 2. Header bar (matching library.rs: large bold title on left, action buttons on right)
    let title_text = zh_en("云书源", "BookSource");
    let title_style = s.font_lg().bold().line_height(1.2).tracking(4.0);
    let title = t.label(title_text, title_style);
    let add_btn = pill_button(
        &mut t,
        s,
        zh_en("+ 添加书源", "+ Add Source"),
        Some(action::ADD_SOURCE),
        false,
    );
    let search_icon_btn = icon_button(&mut t, Icon::Search, 44, action::OPEN_SEARCH);
    let buttons = t.add(
        Node::row(8).cross(Cross::Center),
        [add_btn, search_icon_btn],
    );
    let fill = t.spacer(1);
    let header = t.add(Node::row(0).cross(Cross::Center), [title, fill, buttons]);
    let header = t.fixed(None, Some(spec.header_h), Some(header));
    let header = margins(&mut t, header);

    // 3. Channel segmented control (matching library.rs)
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
    let channels = t.pad(Insets::new(0, home_margin(), 16, home_margin()), channels);

    // 4. Default source selector + Search bar row
    let source_label = if shelf.default_source_name.trim().is_empty() {
        zh_en("选择默认书源", "Select Source").to_string()
    } else {
        shelf.default_source_name.to_string()
    };
    let source_text = line(&mut t, &source_label, s.font_xs().bold().gray(INK));
    let source_text_col = t.add(Node::column(0).flex(1), [source_text]);
    let source_chevron = t.icon(Icon::ChevronDown, 22, INK);
    let source_row = t.add(
        Node::row(8).cross(Cross::Center),
        [source_text_col, source_chevron],
    );
    let source_padded = t.pad(Insets::vh(10, 14), source_row);
    let source_btn = t.add(
        Node::column(0)
            .flex(2)
            .bg(CARD)
            .border(1, INK_3, 12)
            .action(action::OPEN_SOURCE_PICKER)
            .feedback(Feedback::Invert),
        [source_padded],
    );

    if let Some(search) = shelf.search_input {
        // Inline search keyboard mode
        let search_box = input_box(
            &mut t,
            s,
            search,
            zh_en("输入书名或作者搜索...", "Search title or author..."),
        );
        let search_wrap = t.add(Node::column(0).flex(3), [search_box]);
        let go_btn = pill_button(
            &mut t,
            s,
            tr(Msg::CommonSearch),
            Some(action::SUBMIT_SEARCH),
            true,
        );
        let cancel_btn = pill_button(
            &mut t,
            s,
            tr(Msg::CommonCancel),
            Some(action::CLOSE_SEARCH),
            false,
        );
        let bar = t.add(
            Node::row(8).cross(Cross::Center),
            [search_wrap, go_btn, cancel_btn],
        );
        let bar = t.fixed(None, Some(TOOLBAR_H), Some(bar));
        let bar = t.pad(Insets::new(0, home_margin(), 8, home_margin()), bar);

        let msg_node = line(&mut t, shelf.message, s.font_xs().gray(INK_MID));
        let msg_bar = t.fixed(None, Some(MESSAGE_H), Some(msg_node));
        let msg_bar = margins(&mut t, msg_bar);

        let mut kb_styles = s.clone();
        if size.w > size.h {
            let dpi = s.density.dpi() * 4 / 5;
            kb_styles.density = crate::geom::Density::new(dpi).unwrap_or(s.density);
        }
        let kb = build_keyboard(&mut t, &kb_styles, &search.keyboard, tr(Msg::CommonSearch));
        let fill = t.spacer(1);
        let body = t.add(
            Node::column(0).flex(1).cross(Cross::Stretch),
            [bar, msg_bar, fill],
        );
        let root = t.add(
            Node::column(0).cross(Cross::Stretch).bg(PAPER),
            [status, header, channels, body, kb],
        );
        t.set_root(root);
        return t;
    }

    // Browse mode: default source selector + tappable search trigger
    let search_icon = t.icon(Icon::Search, 28, INK_2);
    let search_label = if shelf.query.trim().is_empty() {
        line(
            &mut t,
            zh_en("搜索当前默认书源...", "Search default source..."),
            s.font_xs().gray(INK_3),
        )
    } else {
        line(&mut t, shelf.query, s.font_xs().gray(INK))
    };
    let search_text_wrap = t.add(Node::column(0).flex(1), [search_label]);
    let search_inner = t.add(
        Node::row(8).cross(Cross::Center),
        [search_icon, search_text_wrap],
    );
    let search_padded = t.pad(Insets::vh(10, 14), search_inner);
    let search_field = t.add(
        Node::column(0)
            .flex(3)
            .bg(PAPER)
            .border(1, INK, 12)
            .action(action::OPEN_SEARCH)
            .feedback(Feedback::Invert),
        [search_padded],
    );
    let toolbar = t.add(
        Node::row(8).cross(Cross::Center),
        [source_btn, search_field],
    );
    let toolbar = t.fixed(None, Some(TOOLBAR_H), Some(toolbar));
    let toolbar = t.pad(Insets::new(0, home_margin(), 8, home_margin()), toolbar);

    let message = line(&mut t, shelf.message, s.font_xs().gray(INK_MID));
    let message = t.fixed(None, Some(MESSAGE_H), Some(message));

    let mut body = vec![message];
    for (slot, row) in shelf
        .rows
        .iter()
        .take(action::PAGE_ACTION_SLOTS as usize)
        .enumerate()
    {
        body.push(book_row(&mut t, s, row, slot as ActionId));
        body.push(t.gap(0, ROW_GAP));
    }
    body.push(t.spacer(1));

    // Pager (matching library.rs)
    let mut pager = Vec::new();
    if shelf.page > 0 {
        pager.push(button_styled(
            &mut t,
            s,
            tr(Msg::BooksourcePrevious),
            Some(action::PREV),
            false,
            false,
        ));
    } else {
        pager.push(t.spacer(1));
    }
    let page = tf!(
        Msg::LibraryPagerPageOf,
        page = shelf.page + 1,
        count = shelf.pages
    );
    let page = line(&mut t, &page, s.font_xs().gray(INK_2));
    let page_centered = t.align(0.5, 0.5, page);
    pager.push(t.add(Node::column(0).flex(2), [page_centered]));
    if shelf.page + 1 < shelf.pages {
        pager.push(button_styled(
            &mut t,
            s,
            tr(Msg::BooksourceNext),
            Some(action::NEXT),
            false,
            false,
        ));
    } else {
        pager.push(t.spacer(1));
    }
    let pager_row = t.add(Node::row(8).cross(Cross::Center), pager);
    body.push(t.fixed(None, Some(PAGER_H), Some(pager_row)));

    let body = t.add(Node::column(0).flex(1).cross(Cross::Stretch), body);
    let body = t.add(
        Node::new(Kind::Padding(Insets::new(
            0,
            home_margin(),
            0,
            home_margin(),
        )))
        .flex(1),
        [body],
    );
    let mut chrome = vec![status, header, channels, toolbar, body];
    if size.w <= size.h {
        chrome.push(nav::build(&mut t, s, Tab::Library).root);
    }
    let root = t.add(Node::column(0).cross(Cross::Stretch).bg(PAPER), chrome);
    t.set_root(root);

    if shelf.show_source_picker {
        attach_source_picker(&mut t, s, shelf.sources);
    } else if let Some(add) = &shelf.add_source {
        attach_add_source(&mut t, s, size, add);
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
    fn row_actions_do_not_overlap_shared_actions() {
        let row_bases = [action::DOWNLOAD, action::CANCEL, action::OPEN];
        let fixed_actions = [
            action::CHANNEL,
            action::LOCAL,
            action::READEST,
            action::WEREAD,
            action::JIANGUOYUN,
            action::OPEN_SOURCE_PICKER,
            action::CLOSE_SOURCE_PICKER,
            action::ADD_SOURCE,
            action::CLOSE_ADD_SOURCE,
            action::SUBMIT_ADD_URL,
            action::OPEN_SEARCH,
            action::CLOSE_SEARCH,
            action::SUBMIT_SEARCH,
            action::PREV,
            action::NEXT,
            super::super::zlibrary::action::CHANNEL,
            crate::status::action::QUICK_PANEL,
        ];
        let unique: std::collections::HashSet<_> = fixed_actions.into_iter().collect();
        assert_eq!(unique.len(), fixed_actions.len());

        for (idx, &base) in row_bases.iter().enumerate() {
            assert!(base > kb_action::KEY_BASE + 0xFFFF);
            assert!(base + action::PAGE_ACTION_SLOTS < nav::action::TAB);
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
    fn shelf_lays_out_cleanly_at_all_device_sizes() {
        let mut fonts = Fonts::embedded();
        if let Ok(face) = fonts.add_face(FontData::Static(include_bytes!(
            "../../assets/test-fonts/CjkFixture-Regular.ttf"
        ))) {
            if let Some(cjk) = fonts.add_family("Noto Sans SC", [Some(face), None, None, None]) {
                fonts.add_fallback(cjk);
            }
        }
        let mut text = TextEngine::new(fonts);
        for (w, h, dpi) in [(600, 800, 167), (1072, 1448, 300), (1264, 1680, 300)] {
            let density = Density::new(dpi).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(density);
            let size = Size::new(w, h);
            let count = rows_per_page(size, &styles);
            let rows: Vec<_> = (0..count)
                .map(|idx| Row {
                    title: format!("测试书名 {idx}"),
                    subtitle: "作者 · 笔趣阁 · 最新章".into(),
                    buttons: vec![RowAction {
                        label: Msg::BooksourceDownload,
                        base: action::DOWNLOAD,
                        active: false,
                    }],
                })
                .collect();
            let sources = vec![
                SourceChoice {
                    name: "笔趣阁",
                    detail: "小说 · 本地书源",
                    selected: true,
                },
                SourceChoice {
                    name: "起点源",
                    detail: "精选 · 本地书源",
                    selected: false,
                },
            ];
            let shelf = Shelf {
                status: StatusLine {
                    clock: "12:30",
                    battery: Some(0.85),
                    charging: false,
                },
                local_count: 12,
                channels: ChannelVisibility {
                    readest: true,
                    weread: true,
                    jianguoyun: true,
                },
                default_source_name: "笔趣阁",
                sources: &sources,
                show_source_picker: false,
                add_source: None,
                query: "三体",
                search_input: None,
                rows: &rows,
                message: "共找到 3 本",
                page: 0,
                pages: 1,
            };
            let mut tree = build(&styles, size, &shelf);
            tree.set_density(density);
            tree.layout(Rect::new(0, 0, w, h), &mut text);
            let mut slots = Vec::new();
            for i in 0..tree.len() {
                let node = NodeId(i as u32);
                if let Some(id) = tree.node(node).action {
                    let rect = tree.rect(node);
                    assert!(
                        rect.w > 0
                            && rect.h > 0
                            && rect.x >= 0
                            && rect.y >= 0
                            && rect.right() <= w
                            && rect.bottom() <= h,
                        "{w}x{h} act={id}: {rect:?}"
                    );
                    if let Some(slot) = action::slot(id, action::DOWNLOAD) {
                        slots.push(slot);
                    }
                }
            }
            assert_eq!(slots, (0..count).collect::<Vec<_>>());

            // Verify source picker overlay blocks underlay
            let picker_shelf = Shelf {
                show_source_picker: true,
                ..shelf
            };
            let mut picker_tree = build(&styles, size, &picker_shelf);
            picker_tree.set_density(density);
            picker_tree.layout(Rect::new(0, 0, w, h), &mut text);
            assert!(matches!(
                picker_tree.hit(crate::geom::Point { x: 2, y: h - 2 }),
                Hit::Target(node) if picker_tree.node(node).action == Some(action::CLOSE_SOURCE_PICKER)
            ));
        }
    }

    fn save_png(c: &crate::canvas::Canvas, path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut q = c.clone();
        q.quantize16();
        let f = std::fs::File::create(path).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), q.width, q.height);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        e.write_header()
            .and_then(|mut w| w.write_image_data(&q.packed()))
            .unwrap();
    }

    #[test]
    fn render_booksource_screenshots() {
        let make_fonts = || {
            let mut fonts = Fonts::embedded();
            if let Ok(face) = fonts.add_face(FontData::Static(include_bytes!(
                "../../assets/test-fonts/CjkFixture-Regular.ttf"
            ))) {
                if let Some(cjk) = fonts.add_family("Noto Sans SC", [Some(face), None, None, None])
                {
                    fonts.add_fallback(cjk);
                }
            }
            fonts
        };
        let shots_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../docs/tasks/FIX-20261211-CLOUD-ZLIB-UI/screenshots");
        let profile = crate::geom::Screen::new(1264, 1680, 300).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(profile.density);
        let size = Size::new(1264, 1680);

        let rows = vec![
            Row {
                title: "三体".into(),
                subtitle: "刘慈欣 · 笔趣阁 · 第42章".into(),
                buttons: vec![RowAction {
                    label: Msg::BooksourceOpen,
                    base: action::OPEN,
                    active: true,
                }],
            },
            Row {
                title: "流浪地球".into(),
                subtitle: "刘慈欣 · 笔趣阁 · 全本".into(),
                buttons: vec![RowAction {
                    label: Msg::BooksourceDownload,
                    base: action::DOWNLOAD,
                    active: false,
                }],
            },
            Row {
                title: "球状闪电".into(),
                subtitle: "刘慈欣 · 笔趣阁 · 全本".into(),
                buttons: vec![RowAction {
                    label: Msg::BooksourceDownload,
                    base: action::DOWNLOAD,
                    active: false,
                }],
            },
        ];
        let sources = vec![
            SourceChoice {
                name: "笔趣阁",
                detail: "小说 · https://biquge.example",
                selected: true,
            },
            SourceChoice {
                name: "起点中文",
                detail: "精选 · https://qidian.example",
                selected: false,
            },
        ];
        let status = StatusLine {
            clock: "14:30",
            battery: Some(0.88),
            charging: false,
        };
        let channels = ChannelVisibility {
            readest: true,
            weread: true,
            jianguoyun: true,
        };

        let shoot = |name: &str, shelf: &Shelf<'_>| {
            let tree = build(&styles, size, shelf);
            let mut ui = crate::ui::Ui::with_screen(tree, TextEngine::new(make_fonts()), profile);
            ui.layout();
            ui.render();
            save_png(ui.screen(), &shots_dir.join(name));
        };

        aristotle_i18n::with_language("zh", || {
            let main_shelf = Shelf {
                status,
                local_count: 18,
                channels,
                default_source_name: "笔趣阁",
                sources: &sources,
                show_source_picker: false,
                add_source: None,
                query: "三体",
                search_input: None,
                rows: &rows,
                message: "共找到 3 本",
                page: 0,
                pages: 1,
            };
            shoot("booksource_main.png", &main_shelf);

            let picker_shelf = Shelf {
                show_source_picker: true,
                ..main_shelf
            };
            shoot("booksource_source_picker.png", &picker_shelf);

            let url_input = BookSourceTextInput::new("https://example.com/sources.json", false);
            let add_shelf = Shelf {
                show_source_picker: false,
                add_source: Some(AddSourceModal {
                    qr_url: Some("http://192.168.1.23:8089"),
                    url_input: &url_input,
                    busy: false,
                    message: "",
                }),
                ..main_shelf
            };
            shoot("booksource_add_source.png", &add_shelf);
        });
    }
}
