// SPDX-License-Identifier: AGPL-3.0-or-later
//! Native Z-Library screen: account login with on-screen keyboard, session &
//! daily quota header, keyword search with inline keyboard, paginated book
//! results, and download / open controls.

use aristotle_i18n::{tf, tr, Msg};

use super::library::{
    segment_control_channels, status_line, ChannelVisibility, Segment, StatusLine,
};
use crate::geom::{Insets, Rect, Size};
use crate::icons::Icon;
use crate::keyboard::{
    action as kb_action, build_keyboard, to_simplified_str, InputMode, KeyboardState,
};
use crate::nav::{self, Tab};
use crate::text::{layout_paragraph, Align, FamilyId, NoHyphenation, Paragraph, TextStyle};
use crate::theme::{home_margin, Styles, CARD, INK, INK_2, INK_3, INK_MID, PAPER};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};

/// Action identifiers scoped to `Screen::ZLibrary`.
///
/// Row actions live at `70_000..` so they never collide with fixed screen
/// actions, keyboard key actions (`500..66_136`), or bottom-bar tabs (`100_000..`).
pub mod action {
    use crate::tree::ActionId;

    pub const BACK: ActionId = 1;
    pub const FOCUS_EMAIL: ActionId = 10;
    pub const FOCUS_PASSWORD: ActionId = 11;
    pub const TOGGLE_SHOW_PASSWORD: ActionId = 12;
    pub const LOGIN: ActionId = 13;
    pub const LOGOUT: ActionId = 14;
    pub const OPEN_SEARCH: ActionId = 15;
    pub const CLOSE_SEARCH: ActionId = 16;
    pub const SUBMIT_SEARCH: ActionId = 17;
    pub const REFRESH: ActionId = 18;
    pub const PREV_PAGE: ActionId = 20;
    pub const NEXT_PAGE: ActionId = 21;
    /// Open Z-Library from any shelf.
    pub const CHANNEL: ActionId = 110_001;
    /// Switch to the local Library channel.
    pub const LOCAL: ActionId = 22;
    /// Switch to the Readest Library channel.
    pub const READEST: ActionId = 23;
    /// Switch to the WeRead Library channel.
    pub const WEREAD: ActionId = 24;
    /// Switch to the Nutstore Library channel.
    pub const JIANGUOYUN: ActionId = 25;
    /// Go back to the entry picker from the login or browse view.
    pub const ENTRY: ActionId = 26;
    /// Fetch the entry list again.
    pub const REFRESH_ENTRIES: ActionId = 27;
    /// Toggle the URL dropdown menu on the login screen.
    pub const TOGGLE_URL_DROPDOWN: ActionId = 28;
    /// Close the URL dropdown menu.
    pub const CLOSE_URL_DROPDOWN: ActionId = 29;
    /// Pick entry `ENTRY_BASE + i` (up to 64 entries: 30..94).
    pub const ENTRY_BASE: ActionId = 30;
    /// Open the "Add custom URL" modal.
    pub const OPEN_ADD_URL: ActionId = 94;
    /// Close the "Add custom URL" modal.
    pub const CLOSE_ADD_URL: ActionId = 95;
    /// Save the custom URL entered in the modal.
    pub const SAVE_ADD_URL: ActionId = 96;
    /// Open the LAN QR input modal for email/password.
    pub const OPEN_LAN_QR: ActionId = 97;
    /// Close the LAN QR input modal.
    pub const CLOSE_LAN_QR: ActionId = 98;

    pub const PAGE_ACTION_SLOTS: ActionId = 64;
    pub const DOWNLOAD: ActionId = 70_000;
    pub const CANCEL: ActionId = DOWNLOAD + PAGE_ACTION_SLOTS;
    pub const OPEN: ActionId = CANCEL + PAGE_ACTION_SLOTS;

    /// Decode a visible-row action within `[base, base + PAGE_ACTION_SLOTS)`.
    pub fn slot(id: ActionId, base: ActionId) -> Option<usize> {
        id.checked_sub(base)
            .filter(|offset| *offset < PAGE_ACTION_SLOTS)
            .map(|offset| offset as usize)
    }
}

/// Active input field on the Z-Library login form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZLibraryLoginField {
    Email,
    Password,
}

/// One selectable Z-Library URL entry shown in the dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZLibraryUrlChoice {
    pub label: String,
    pub detail: String,
    pub selected: bool,
}

/// State for the "Add custom URL" modal popup.
#[derive(Clone, Debug)]
pub struct ZLibraryAddUrlState {
    pub keyboard: KeyboardState,
    pub error_message: Option<String>,
}

impl Default for ZLibraryAddUrlState {
    fn default() -> Self {
        Self::new()
    }
}

impl ZLibraryAddUrlState {
    pub fn new() -> Self {
        let mut keyboard = KeyboardState::new();
        keyboard.set_mode(InputMode::English);
        Self {
            keyboard,
            error_message: None,
        }
    }

    pub fn text(&self) -> String {
        let mut out = self.keyboard.committed.clone();
        if !self.keyboard.pinyin.is_empty() {
            out.push_str(&self.keyboard.pinyin);
        }
        out
    }
}

/// Result of routing a UI action into [`ZLibraryLoginForm`].
#[derive(Clone, PartialEq, Eq)]
pub enum ZLibraryLoginOutcome {
    None,
    Changed,
    Cancel,
    SelectUrl(usize),
    RefreshUrls,
    SaveCustomUrl(String),
    ToggleLanQr(bool),
    Submit { email: String, password: String },
}

impl std::fmt::Debug for ZLibraryLoginOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => write!(f, "None"),
            Self::Changed => write!(f, "Changed"),
            Self::Cancel => write!(f, "Cancel"),
            Self::SelectUrl(i) => write!(f, "SelectUrl({i})"),
            Self::RefreshUrls => write!(f, "RefreshUrls"),
            Self::SaveCustomUrl(u) => write!(f, "SaveCustomUrl({u})"),
            Self::ToggleLanQr(open) => write!(f, "ToggleLanQr({open})"),
            Self::Submit { email, .. } => f
                .debug_struct("Submit")
                .field("email", email)
                .field("password", &"[REDACTED]")
                .finish(),
        }
    }
}

/// Editable login form state (URL selector, email, password, and on-screen keyboard).
#[derive(Clone)]
pub struct ZLibraryLoginForm {
    /// The selected entry's label, shown in the URL dropdown.
    pub entry: Option<String>,
    /// Status/latency badge of the selected entry (e.g. "32 ms" or "不可用").
    pub entry_status: Option<String>,
    /// All known mirror & custom URLs for the dropdown.
    pub entries: Vec<ZLibraryUrlChoice>,
    pub url_dropdown_open: bool,
    pub entries_loading: bool,
    pub add_url_modal: Option<ZLibraryAddUrlState>,
    pub lan_qr_url: Option<String>,
    pub email: String,
    pub password: String,
    pub active_field: ZLibraryLoginField,
    pub keyboard: KeyboardState,
    pub error_message: Option<String>,
    pub is_logging_in: bool,
    pub show_password: bool,
}

impl std::fmt::Debug for ZLibraryLoginForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZLibraryLoginForm")
            .field("entry", &self.entry)
            .field("entry_status", &self.entry_status)
            .field("url_dropdown_open", &self.url_dropdown_open)
            .field("entries_loading", &self.entries_loading)
            .field("email", &self.email)
            .field("password", &"[REDACTED]")
            .field("active_field", &self.active_field)
            .field("keyboard", &self.keyboard)
            .field("error_message", &self.error_message)
            .field("is_logging_in", &self.is_logging_in)
            .field("show_password", &self.show_password)
            .finish()
    }
}

impl Default for ZLibraryLoginForm {
    fn default() -> Self {
        Self::new()
    }
}

impl ZLibraryLoginForm {
    pub fn new() -> Self {
        let mut keyboard = KeyboardState::new();
        keyboard.set_mode(InputMode::English);
        Self {
            entry: None,
            entry_status: None,
            entries: Vec::new(),
            url_dropdown_open: false,
            entries_loading: false,
            add_url_modal: None,
            lan_qr_url: None,
            email: String::new(),
            password: String::new(),
            active_field: ZLibraryLoginField::Email,
            keyboard,
            error_message: None,
            is_logging_in: false,
            show_password: false,
        }
    }

    pub fn with_email(email: &str) -> Self {
        let mut form = Self::new();
        form.email = email.to_string();
        form.keyboard.committed = email.to_string();
        form
    }

    pub fn switch_field(&mut self, field: ZLibraryLoginField) {
        if self.active_field == field {
            return;
        }
        self.sync_committed_from_keyboard();
        self.active_field = field;
        let current = match field {
            ZLibraryLoginField::Email => self.email.clone(),
            ZLibraryLoginField::Password => self.password.clone(),
        };
        self.keyboard.committed = current;
        self.keyboard.pinyin.clear();
        self.keyboard.all_candidates.clear();
        self.keyboard.cand_page = 0;
    }

    pub fn sync_committed_from_keyboard(&mut self) {
        if !self.keyboard.pinyin.is_empty() {
            if self.keyboard.mode == InputMode::Chinese {
                let converted = to_simplified_str(&self.keyboard.pinyin);
                self.keyboard.committed.push_str(&converted);
            } else {
                self.keyboard.committed.push_str(&self.keyboard.pinyin);
            }
            self.keyboard.pinyin.clear();
            self.keyboard.all_candidates.clear();
            self.keyboard.cand_page = 0;
        }
        match self.active_field {
            ZLibraryLoginField::Email => self.email = self.keyboard.committed.clone(),
            ZLibraryLoginField::Password => self.password = self.keyboard.committed.clone(),
        }
    }

    pub fn handle_action(&mut self, id: ActionId) -> ZLibraryLoginOutcome {
        // Add-URL modal captures actions when open.
        if let Some(modal) = &mut self.add_url_modal {
            match id {
                action::CLOSE_ADD_URL => {
                    self.add_url_modal = None;
                    return ZLibraryLoginOutcome::Changed;
                }
                action::SAVE_ADD_URL | kb_action::CONFIRM => {
                    let url = modal.text().trim().to_string();
                    if url.is_empty() {
                        modal.error_message = Some(
                            super::moyue::text("请输入网址", "Please enter a URL").to_string(),
                        );
                        return ZLibraryLoginOutcome::Changed;
                    }
                    return ZLibraryLoginOutcome::SaveCustomUrl(url);
                }
                other => {
                    if handle_keyboard_action(&mut modal.keyboard, other) {
                        modal.error_message = None;
                        return ZLibraryLoginOutcome::Changed;
                    }
                    return ZLibraryLoginOutcome::None;
                }
            }
        }
        // LAN QR modal captures close action when open.
        if self.lan_qr_url.is_some() {
            if id == action::CLOSE_LAN_QR {
                return ZLibraryLoginOutcome::ToggleLanQr(false);
            }
            return ZLibraryLoginOutcome::None;
        }
        // URL dropdown captures selection or close when open.
        if self.url_dropdown_open {
            match id {
                action::CLOSE_URL_DROPDOWN | action::TOGGLE_URL_DROPDOWN => {
                    self.url_dropdown_open = false;
                    return ZLibraryLoginOutcome::Changed;
                }
                id if (action::ENTRY_BASE..action::ENTRY_BASE + 64).contains(&id) => {
                    self.url_dropdown_open = false;
                    return ZLibraryLoginOutcome::SelectUrl((id - action::ENTRY_BASE) as usize);
                }
                _ => return ZLibraryLoginOutcome::None,
            }
        }
        match id {
            action::BACK => ZLibraryLoginOutcome::Cancel,
            action::TOGGLE_URL_DROPDOWN => {
                self.url_dropdown_open = !self.url_dropdown_open;
                ZLibraryLoginOutcome::Changed
            }
            action::REFRESH_ENTRIES => ZLibraryLoginOutcome::RefreshUrls,
            action::OPEN_ADD_URL => {
                self.add_url_modal = Some(ZLibraryAddUrlState::new());
                ZLibraryLoginOutcome::Changed
            }
            action::OPEN_LAN_QR => ZLibraryLoginOutcome::ToggleLanQr(true),
            action::TOGGLE_SHOW_PASSWORD => {
                self.show_password = !self.show_password;
                ZLibraryLoginOutcome::Changed
            }
            action::FOCUS_EMAIL => {
                self.switch_field(ZLibraryLoginField::Email);
                ZLibraryLoginOutcome::Changed
            }
            action::FOCUS_PASSWORD => {
                self.switch_field(ZLibraryLoginField::Password);
                ZLibraryLoginOutcome::Changed
            }
            action::LOGIN | kb_action::CONFIRM => {
                if self.is_logging_in {
                    return ZLibraryLoginOutcome::None;
                }
                self.sync_committed_from_keyboard();
                let email = self.email.trim().to_string();
                let password = self.password.clone();
                if email.is_empty() {
                    self.error_message = Some(tr(Msg::ZlibraryErrEmail).to_string());
                    ZLibraryLoginOutcome::Changed
                } else if password.is_empty() {
                    self.error_message = Some(tr(Msg::ZlibraryErrPassword).to_string());
                    ZLibraryLoginOutcome::Changed
                } else {
                    self.error_message = None;
                    self.is_logging_in = true;
                    ZLibraryLoginOutcome::Submit { email, password }
                }
            }
            other => {
                if handle_keyboard_action(&mut self.keyboard, other) {
                    self.sync_committed_from_keyboard();
                    ZLibraryLoginOutcome::Changed
                } else {
                    ZLibraryLoginOutcome::None
                }
            }
        }
    }
}

/// Result of routing an action into [`ZLibrarySearchInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZLibrarySearchOutcome {
    None,
    Changed,
    Cancel,
    Submit(String),
}

/// Inline search keyboard state for Z-Library keyword lookup.
#[derive(Clone, Debug)]
pub struct ZLibrarySearchInput {
    pub keyboard: KeyboardState,
}

impl ZLibrarySearchInput {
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

    pub fn handle_action(&mut self, id: ActionId) -> ZLibrarySearchOutcome {
        match id {
            action::CLOSE_SEARCH | action::BACK => ZLibrarySearchOutcome::Cancel,
            action::SUBMIT_SEARCH | kb_action::CONFIRM => {
                let query = self.text().trim().to_string();
                if query.is_empty() {
                    ZLibrarySearchOutcome::None
                } else {
                    ZLibrarySearchOutcome::Submit(query)
                }
            }
            other => {
                if handle_keyboard_action(&mut self.keyboard, other) {
                    ZLibrarySearchOutcome::Changed
                } else {
                    ZLibrarySearchOutcome::None
                }
            }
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

/// Right-hand button on a Z-Library book row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowButton {
    Download,
    Cancel,
    Open,
}

/// One visible book row on the logged-in Z-Library screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ZLibraryRow {
    pub title: String,
    pub subtitle: String,
    pub button: Option<RowButton>,
    pub cover: Option<crate::widgets::GrayImage>,
}

/// One row of the entry picker.
pub struct ZLibraryEntryView<'a> {
    pub name: &'a str,
    /// Host and probe status ("z-library.sk · online, 32 ms").
    pub detail: &'a str,
    pub selected: bool,
}

/// Data model for the Z-Library entry picker.
pub struct ZLibraryEntries<'a> {
    pub entries: &'a [ZLibraryEntryView<'a>],
    pub loading: bool,
    pub message: &'a str,
}

/// Data model for the logged-in Z-Library browse & search view.
pub struct ZLibraryBrowse<'a> {
    pub email: &'a str,
    /// The entry the device is connected to, for the account strip.
    pub entry: &'a str,
    /// `(remaining, daily_limit)` when quota was fetched from `/zlibrary/quota`.
    pub quota: Option<(u32, u32)>,
    pub query: &'a str,
    pub search_input: Option<&'a ZLibrarySearchInput>,
    pub busy: bool,
    pub message: &'a str,
    pub total: Option<u32>,
    pub rows: &'a [ZLibraryRow],
    pub page_label: &'a str,
    pub can_prev: bool,
    pub can_next: bool,
}

/// Which mode `Screen::ZLibrary` is currently showing.
pub enum ZLibraryView<'a> {
    /// Choose a Z-Library entry to connect to directly.
    Entries(ZLibraryEntries<'a>),
    Checking {
        message: &'a str,
    },
    Login(&'a ZLibraryLoginForm),
    Browse(ZLibraryBrowse<'a>),
}

/// Library channel bar model when Z-Library is opened from a shelf.
pub struct ZLibraryShelfChrome {
    /// Total number of local books.
    pub local_count: usize,
    /// Enabled Library channels.
    pub channels: ChannelVisibility,
}

const HEADER_H: i32 = 88;
const CHANNEL_H: i32 = 76;
const ACCOUNT_H: i32 = 58;
const SHELF_ACCOUNT_H: i32 = 112;
const SEARCH_BAR_H: i32 = 72;
const MESSAGE_H: i32 = 42;
const ROW_H: i32 = 104;
const ROW_GAP: i32 = 6;
const PAGER_H: i32 = 66;
const BODY_BOTTOM: i32 = 10;

/// Number of result rows that fit on the browse view at this panel size & DPI.
pub fn rows_per_page(size: Size, s: &Styles) -> usize {
    rows_per_page_with_chrome(size, s, false)
}

/// Number of result rows, accounting for the Library channel and navigation bars.
pub fn rows_per_page_with_chrome(size: Size, s: &Styles, in_library: bool) -> usize {
    let px = |v| s.density.px(v);
    let (header, account, footer_px, row_gap) = if in_library {
        (
            CHANNEL_H,
            SHELF_ACCOUNT_H,
            px(BODY_BOTTOM) + if size.w <= size.h { px(nav::HEIGHT) } else { 0 },
            ROW_GAP,
        )
    } else {
        (HEADER_H, ACCOUNT_H, px(40), 0)
    };
    let reserved = px(super::library::STATUS_H)
        + px(header)
        + px(account)
        + px(SEARCH_BAR_H)
        + px(MESSAGE_H)
        + px(PAGER_H)
        + footer_px;
    ((size.h - reserved) / (px(ROW_H) + px(row_gap))).clamp(1, action::PAGE_ACTION_SLOTS as i32)
        as usize
}

/// Density-scaled single-line input box widget for Z-Library email, password, and search fields.
#[derive(Clone, Debug)]
struct ZLibraryInputBoxWidget {
    text: String,
    pinyin: String,
    placeholder: String,
    secret: bool,
    focused: bool,
    height_px: i32,
    font_px: f32,
    pad_x: f32,
    radius: f32,
}

impl Widget for ZLibraryInputBoxWidget {
    fn measure(&mut self, c: Constraints, _text: &mut crate::text::TextEngine) -> Size {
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

        let mut shown = if self.secret {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };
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

fn single_line(t: &mut Tree, text: &str, style: TextStyle) -> NodeId {
    let mut para = Paragraph::plain(text, style, Align::Left);
    para.style.max_lines = Some(1);
    t.text(para)
}

fn pill_button(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    id: Option<ActionId>,
    primary: bool,
    on_card: bool,
) -> NodeId {
    let gray = if primary { PAPER } else { INK };
    let text = single_line(t, label, s.font_xs().bold().gray(gray));
    let padded = t.pad(Insets::vh(14, 18), text);
    let (bg, bw, bc) = if primary {
        (INK, 0, 0)
    } else if on_card {
        (PAPER, 1, INK)
    } else {
        (CARD, 0, 0)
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

fn flex_button(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    id: Option<ActionId>,
    primary: bool,
    on_card: bool,
) -> NodeId {
    let gray = if primary { PAPER } else { INK };
    let text = single_line(t, label, s.font_xs().bold().gray(gray));
    let centered = t.align(0.5, 0.5, text);
    let padded = t.pad(Insets::vh(8, 12), centered);
    let (bg, bw, bc) = if primary {
        (INK, 0, 0)
    } else if on_card {
        (PAPER, 1, INK)
    } else {
        (CARD, 0, 0)
    };
    let mut node = Node::column(0).flex(1).bg(bg).border(bw, bc, 14);
    if let Some(id) = id {
        node = node.action(id).feedback(Feedback::Invert);
    }
    t.add(node, [padded])
}

fn header_bar(
    t: &mut Tree,
    s: &Styles,
    title: &str,
    right: impl IntoIterator<Item = NodeId>,
) -> NodeId {
    let back_icon = t.icon(Icon::ChevronLeft, 44, INK);
    let back = t.add(
        Node::new(Kind::MinSize(Size::new(72, 72)))
            .action(action::BACK)
            .feedback(Feedback::Invert),
        [back_icon],
    );
    let title_node = single_line(t, title, s.font_lg().bold().line_height(1.2));
    let title_box = t.add(Node::column(0).flex(1), [title_node]);
    let mut children = vec![back, title_box];
    children.extend(right);
    let row = t.add(Node::row(12).cross(Cross::Center), children);
    let bar = t.fixed(None, Some(HEADER_H), Some(row));
    t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar)
}

fn input_field_widget(
    t: &mut Tree,
    s: &Styles,
    text: &str,
    pinyin: &str,
    placeholder: &str,
    secret: bool,
    focused: bool,
) -> NodeId {
    let height_px = s.density.px(64).max(36);
    let font_px = (s.density.px(28) as f32).max(14.0);
    t.add(
        Node::new(Kind::Custom(Box::new(ZLibraryInputBoxWidget {
            text: text.to_string(),
            pinyin: pinyin.to_string(),
            placeholder: placeholder.to_string(),
            secret,
            focused,
            height_px,
            font_px,
            pad_x: s.density.px(16) as f32,
            radius: s.density.px(14) as f32,
        }))),
        [],
    )
}

fn build_checking(t: &mut Tree, s: &Styles, message: &str, in_library: bool) -> [NodeId; 2] {
    let refresh_btn = pill_button(
        t,
        s,
        tr(Msg::ZlibraryRefresh),
        Some(action::REFRESH),
        false,
        false,
    );
    let header = if in_library {
        let refresh = t.align(1.0, 0.5, refresh_btn);
        let refresh = t.fixed(None, Some(ACCOUNT_H), Some(refresh));
        t.pad(Insets::vh(0, home_margin()), refresh)
    } else {
        header_bar(t, s, tr(Msg::ZlibraryTitle), [refresh_btn])
    };
    let text = if message.is_empty() {
        tr(Msg::ZlibraryCheckingSession)
    } else {
        message
    };
    let mut p = Paragraph::plain(text, s.font_sm().gray(INK_2), Align::Center);
    p.style.max_lines = Some(3);
    let msg = t.text(p);
    let body = t.align(0.5, 0.4, msg);
    let body = t.pad(Insets::all(home_margin()), body);
    let body = t.add(Node::column(0).flex(1), [body]);
    [header, body]
}

fn build_entries(
    t: &mut Tree,
    s: &Styles,
    entries: &ZLibraryEntries<'_>,
    chrome: &mut Vec<NodeId>,
) {
    chrome.push(header_bar(t, s, tr(Msg::ZlibraryEntriesTitle), []));
    let mut items: Vec<NodeId> = Vec::new();
    if entries.loading {
        items.push(single_line(
            t,
            tr(Msg::ZlibraryEntryLoading),
            s.font_xs().gray(INK_2),
        ));
        items.push(t.gap(0, 10));
    }
    if !entries.message.is_empty() {
        items.push(single_line(t, entries.message, s.font_xs().gray(INK_2)));
        items.push(t.gap(0, 10));
    }
    for (i, entry) in entries.entries.iter().enumerate() {
        let name = single_line(t, entry.name, s.font_base().bold().gray(INK));
        let detail = single_line(t, entry.detail, s.font_xs().gray(INK_2));
        let col = t.add(
            Node::column(2).cross(Cross::Stretch).flex(1),
            [name, detail],
        );
        let selected = entry.selected;
        let mark = if selected {
            t.icon(Icon::Check, 28, INK)
        } else {
            t.spacer(1)
        };
        let row = t.add(Node::row(12).cross(Cross::Center), [col, mark]);
        let pad = t.pad(Insets::vh(12, 16), row);
        let card = t.add(
            Node::new(Kind::MinSize(Size::new(0, 74)))
                .bg(PAPER)
                .border(
                    if selected { 2 } else { 1 },
                    if selected { INK } else { INK_3 },
                    16,
                )
                .action(action::ENTRY_BASE + i as ActionId)
                .feedback(Feedback::Invert),
            [pad],
        );
        items.push(card);
        items.push(t.gap(0, 8));
    }
    items.push(t.gap(0, 6));
    items.push(pill_button(
        t,
        s,
        tr(Msg::ZlibraryEntryRefresh),
        Some(action::REFRESH_ENTRIES),
        false,
        false,
    ));
    let col = t.add(Node::column(0).cross(Cross::Stretch), items);
    chrome.push(t.pad(Insets::new(4, home_margin(), 8, home_margin()), col));
}

struct ZLibraryQr(crate::widgets::GrayImage);

impl Widget for ZLibraryQr {
    fn measure(&mut self, c: Constraints, _: &mut crate::text::TextEngine) -> Size {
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

fn attach_url_dropdown(t: &mut Tree, s: &Styles, entries: &[ZLibraryUrlChoice]) {
    let title = t.label(
        super::moyue::text("选择 Z-Library 网址", "Select Z-Library URL"),
        s.font_sm().bold(),
    );
    let mut items = vec![title];
    if entries.is_empty() {
        items.push(t.label(
            super::moyue::text("暂无可用网址，请点击刷新或添加", "No URLs available."),
            s.font_xs().gray(INK_2),
        ));
    } else {
        for (i, choice) in entries.iter().take(64).enumerate() {
            let name = single_line(t, &choice.label, s.font_sm().bold().gray(INK));
            let detail = single_line(t, &choice.detail, s.font_xs().gray(INK_2));
            let col = t.add(Node::column(2).flex(1).cross(Cross::Start), [name, detail]);
            let mut row_children = vec![col];
            if choice.selected {
                row_children.push(t.icon(Icon::Check, 28, INK));
            }
            let row = t.add(Node::row(10).cross(Cross::Center), row_children);
            let padded = t.pad(Insets::vh(10, 14), row);
            let card = t.add(
                Node::new(Kind::MinSize(Size::new(0, 68)))
                    .bg(if choice.selected { CARD } else { PAPER })
                    .border(
                        if choice.selected { 2 } else { 1 },
                        if choice.selected { INK } else { INK_3 },
                        12,
                    )
                    .action(action::ENTRY_BASE + i as ActionId)
                    .feedback(Feedback::Invert),
                [padded],
            );
            items.push(card);
        }
    }
    let close_btn = flex_button(
        t,
        s,
        tr(Msg::CommonClose),
        Some(action::CLOSE_URL_DROPDOWN),
        true,
        false,
    );
    let footer = t.fixed(None, Some(60), Some(close_btn));
    items.push(footer);

    let contents = t.add(Node::column(8).cross(Cross::Stretch), items);
    let padded = t.pad(Insets::all(20), contents);
    let card = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [padded]);
    let card = t.fixed(Some(580), None, Some(card));
    let center = t.align(0.5, 0.45, card);
    let scrim = t.add(
        Node::plain().bg(INK_MID).action(action::CLOSE_URL_DROPDOWN),
        [],
    );
    let overlay = t.add(Node::new(Kind::Stack), [scrim, center]);
    t.attach_overlay(overlay);
}

fn attach_add_url_modal(
    t: &mut Tree,
    s: &Styles,
    keyboard_styles: &Styles,
    modal: &ZLibraryAddUrlState,
) {
    let title = t.label(
        super::moyue::text("添加自定义网址", "Add Custom URL"),
        s.font_sm().bold(),
    );
    let hint = t.label(
        super::moyue::text(
            "请输入 Z-Library 镜像或私有代理地址：",
            "Enter a Z-Library mirror or proxy URL:",
        ),
        s.font_xs().gray(INK_2),
    );
    let url_box = input_field_widget(
        t,
        s,
        &modal.keyboard.committed,
        &modal.keyboard.pinyin,
        "https://z-library.sk",
        false,
        true,
    );
    let mut children = vec![title, hint, url_box];
    if let Some(err) = &modal.error_message {
        children.push(single_line(t, err, s.font_xs().bold().gray(INK)));
    }
    let save_btn = flex_button(
        t,
        s,
        super::moyue::text("保存", "Save"),
        Some(action::SAVE_ADD_URL),
        true,
        false,
    );
    let cancel_btn = flex_button(
        t,
        s,
        tr(Msg::ZlibraryCancel),
        Some(action::CLOSE_ADD_URL),
        false,
        false,
    );
    let btn_row = t.add(Node::row(10).cross(Cross::Stretch), [save_btn, cancel_btn]);
    children.push(t.fixed(None, Some(64), Some(btn_row)));

    let contents = t.add(Node::column(10).cross(Cross::Stretch), children);
    let padded = t.pad(Insets::all(20), contents);
    let card = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [padded]);
    let card = t.fixed(Some(580), None, Some(card));
    let card_center = t.align(0.5, 0.35, card);
    let top_area = t.add(Node::column(0).flex(1), [card_center]);
    let kb_node = build_keyboard(
        t,
        keyboard_styles,
        &modal.keyboard,
        super::moyue::text("保存", "Save"),
    );
    let col = t.add(Node::column(0).cross(Cross::Stretch), [top_area, kb_node]);
    let scrim = t.add(Node::plain().bg(INK_MID).action(action::CLOSE_ADD_URL), []);
    let overlay = t.add(Node::new(Kind::Stack), [scrim, col]);
    t.attach_overlay(overlay);
}

fn attach_lan_qr_modal(t: &mut Tree, s: &Styles, size: Size, qr_url: &str) {
    let title = t.label(
        super::moyue::text("手机扫码输入账号密码", "Scan QR to Sign In"),
        s.font_sm().bold(),
    );
    let hint = t.label(
        super::moyue::text(
            "使用手机浏览器扫码，即可直接输入账号和密码：",
            "Scan with your phone to enter email and password:",
        ),
        s.font_xs().gray(INK_2),
    );
    let mut children = vec![title, hint];
    let target = (size.w / 2).min(size.h / 3).min(s.density.px(320));
    if let Some(image) = super::weread_login::render_qr(qr_url, target) {
        let side = image.width as i32;
        let qr = t.custom(ZLibraryQr(image));
        children.push(t.fixed_pixels(Some(side), Some(side), Some(qr)));
    }
    children.push(single_line(t, qr_url, s.font_xs().gray(INK_MID)));
    let close_btn = flex_button(
        t,
        s,
        tr(Msg::CommonClose),
        Some(action::CLOSE_LAN_QR),
        true,
        false,
    );
    children.push(t.fixed(None, Some(60), Some(close_btn)));
    let contents = t.add(Node::column(10).cross(Cross::Center), children);
    let padded = t.pad(Insets::all(20), contents);
    let card = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [padded]);
    let card = t.fixed(Some(540), None, Some(card));
    let center = t.align(0.5, 0.5, card);
    let scrim = t.add(Node::plain().bg(INK_MID).action(action::CLOSE_LAN_QR), []);
    let overlay = t.add(Node::new(Kind::Stack), [scrim, center]);
    t.attach_overlay(overlay);
}

fn build_login(
    t: &mut Tree,
    s: &Styles,
    form: &ZLibraryLoginForm,
    in_library: bool,
    keyboard_styles: &Styles,
    chrome: &mut Vec<NodeId>,
) {
    if !in_library {
        chrome.push(header_bar(t, s, tr(Msg::ZlibraryLoginTitle), []));
    }
    let mut items = Vec::new();

    // URL selector row: [Dropdown v] [Refresh] [+ Add]
    let current_entry = form
        .entry
        .as_deref()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| super::moyue::text("选择网址", "Select URL"));
    let dropdown_text = match form.entry_status.as_deref().filter(|st| !st.is_empty()) {
        Some(st) => format!("{current_entry} ({st})"),
        None => current_entry.to_string(),
    };
    let dd_label = single_line(t, &dropdown_text, s.font_xs().bold().gray(INK));
    let dd_label_col = t.add(Node::column(0).flex(1), [dd_label]);
    let dd_chevron = t.icon(Icon::ChevronDown, 22, INK);
    let dd_row = t.add(
        Node::row(8).cross(Cross::Center),
        [dd_label_col, dd_chevron],
    );
    let dd_pad = t.pad(Insets::vh(10, 14), dd_row);
    let dd_btn = t.add(
        Node::column(0)
            .flex(3)
            .bg(PAPER)
            .border(1, INK, 12)
            .action(action::TOGGLE_URL_DROPDOWN)
            .feedback(Feedback::Invert),
        [dd_pad],
    );
    let refresh_label = if form.entries_loading {
        super::moyue::text("测速中", "Probing")
    } else {
        super::moyue::text("刷新", "Refresh")
    };
    let refresh_btn = flex_button(
        t,
        s,
        refresh_label,
        (!form.entries_loading).then_some(action::REFRESH_ENTRIES),
        false,
        false,
    );
    let add_btn = flex_button(
        t,
        s,
        super::moyue::text("+ 添加", "+ Add"),
        Some(action::OPEN_ADD_URL),
        false,
        false,
    );
    let url_row = t.add(
        Node::row(8).cross(Cross::Stretch),
        [dd_btn, refresh_btn, add_btn],
    );
    items.push(t.fixed(None, Some(60), Some(url_row)));
    items.push(t.gap(0, 6));

    if let Some(err) = &form.error_message {
        let icon = t.icon(Icon::SquareInfo, 28, INK);
        let err_label = single_line(t, err, s.font_xs().bold().gray(INK));
        let err_col = t.add(Node::column(0).flex(1), [err_label]);
        let content = t.add(Node::row(12).cross(Cross::Center), [icon, err_col]);
        let banner = t.add(
            Node::new(Kind::Padding(Insets::vh(8, 16)))
                .bg(CARD)
                .border(2, INK, 14),
            [content],
        );
        items.push(banner);
        items.push(t.gap(0, 4));
    } else if in_library {
        // Keep compact vertical budget when Library channel bar is also shown.
    } else {
        let mut hint = Paragraph::plain(
            tr(Msg::ZlibraryLoginHint),
            s.font_xs().gray(INK_MID).line_height(1.2),
            Align::Left,
        );
        hint.style.max_lines = Some(2);
        items.push(t.text(hint));
        items.push(t.gap(0, 6));
    }

    // Email field
    let email_focused = form.active_field == ZLibraryLoginField::Email;
    let email_label = t.label(tr(Msg::ZlibraryEmail), s.font_xs().bold());
    let email_box = input_field_widget(
        t,
        s,
        if email_focused {
            &form.keyboard.committed
        } else {
            &form.email
        },
        if email_focused {
            &form.keyboard.pinyin
        } else {
            ""
        },
        tr(Msg::ZlibraryEmailPlaceholder),
        false,
        email_focused,
    );
    let email_touch = t.add(
        Node::new(Kind::MinSize(Size::new(0, 64)))
            .action(action::FOCUS_EMAIL)
            .feedback(Feedback::None),
        [email_box],
    );
    items.push(email_label);
    items.push(t.gap(0, 4));
    items.push(email_touch);
    items.push(t.gap(0, 6));

    // Password field with visibility toggle
    let pw_focused = form.active_field == ZLibraryLoginField::Password;
    let pw_label = t.label(tr(Msg::ZlibraryPassword), s.font_xs().bold());
    let pw_box = input_field_widget(
        t,
        s,
        if pw_focused {
            &form.keyboard.committed
        } else {
            &form.password
        },
        if pw_focused {
            &form.keyboard.pinyin
        } else {
            ""
        },
        tr(Msg::ZlibraryPasswordPlaceholder),
        !form.show_password,
        pw_focused,
    );
    let pw_touch = t.add(
        Node::new(Kind::MinSize(Size::new(0, 64)))
            .flex(1)
            .action(action::FOCUS_PASSWORD)
            .feedback(Feedback::None),
        [pw_box],
    );
    let eye_icon = t.icon(
        if form.show_password {
            Icon::EyeOff
        } else {
            Icon::Eye
        },
        36,
        INK_2,
    );
    let eye_center = t.align(0.5, 0.5, eye_icon);
    let eye_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(72)),
            h: Some(s.density.px(72)),
        })
        .in_pixels()
        .action(action::TOGGLE_SHOW_PASSWORD)
        .feedback(Feedback::Invert),
        [eye_center],
    );
    let pw_row = t.add(Node::row(8).cross(Cross::Center), [pw_touch, eye_btn]);
    items.push(pw_label);
    items.push(t.gap(0, 4));
    items.push(pw_row);
    items.push(t.gap(0, 8));

    // Sign-in button + LAN QR Input button
    let btn_label = if form.is_logging_in {
        tr(Msg::ZlibraryLoggingIn)
    } else {
        tr(Msg::ZlibraryLoginBtn)
    };
    let submit = flex_button(t, s, btn_label, Some(action::LOGIN), true, false);
    let qr_btn = flex_button(
        t,
        s,
        super::moyue::text("扫码输入", "QR Input"),
        Some(action::OPEN_LAN_QR),
        false,
        false,
    );
    let action_row = t.add(Node::row(10).cross(Cross::Stretch), [submit, qr_btn]);
    items.push(t.fixed(None, Some(68), Some(action_row)));

    let form_col = t.add(Node::column(0).flex(1), items);
    let form_pad = body_panel(t, form_col, 4, 8, in_library);
    let kb_node = build_keyboard(
        t,
        keyboard_styles,
        &form.keyboard,
        tr(Msg::ZlibraryLoginBtn),
    );

    chrome.extend([form_pad, kb_node]);
}

fn book_row(t: &mut Tree, s: &Styles, row: &ZLibraryRow, slot: ActionId) -> NodeId {
    let cover = crate::widgets::Cover::new(&row.title, "", s.family)
        .with_image(row.cover.clone());
    let cover_node = t.custom(cover);
    let cover_box = t.fixed(Some(64), Some(86), Some(cover_node));
    let title = single_line(t, &row.title, s.font_sm().bold().line_height(1.25));
    let subtitle = single_line(
        t,
        &row.subtitle,
        s.font_xs().gray(INK_MID).line_height(1.25),
    );
    let text_col = t.add(
        Node::column(2).flex(3).cross(Cross::Start),
        [title, subtitle],
    );
    let mut children = vec![cover_box, text_col];
    if let Some(button) = row.button {
        let (label, action_id, primary) = match button {
            RowButton::Download => (tr(Msg::ZlibraryDownload), action::DOWNLOAD + slot, false),
            RowButton::Cancel => (tr(Msg::ZlibraryCancel), action::CANCEL + slot, false),
            RowButton::Open => (tr(Msg::ZlibraryOpen), action::OPEN + slot, true),
        };
        children.push(flex_button(t, s, label, Some(action_id), primary, true));
    }
    let inner = t.add(Node::row(10).cross(Cross::Center), children);
    let padded = t.pad(Insets::new(8, 14, 8, 14), inner);
    let card = t.add(Node::column(0).bg(CARD).border(0, 0, 14), [padded]);
    t.fixed(None, Some(ROW_H), Some(card))
}

fn build_browse(
    t: &mut Tree,
    s: &Styles,
    browse: &ZLibraryBrowse<'_>,
    in_library: bool,
    keyboard_styles: &Styles,
    chrome: &mut Vec<NodeId>,
) {
    let logout_btn = pill_button(
        t,
        s,
        tr(Msg::ZlibraryLogout),
        Some(action::LOGOUT),
        false,
        false,
    );
    // Account + remaining daily quota strip
    let acct_text = if browse.email.is_empty() {
        tr(Msg::ZlibraryTitle).to_string()
    } else if browse.entry.is_empty() {
        tf!(Msg::ZlibraryAccount, email = browse.email)
    } else {
        format!(
            "{} · {}",
            tf!(Msg::ZlibraryAccount, email = browse.email),
            browse.entry
        )
    };
    let quota_text = match browse.quota {
        Some((remaining, limit)) => tf!(Msg::ZlibraryQuota, remaining = remaining, limit = limit),
        None => tr(Msg::ZlibraryQuotaUnknown).to_string(),
    };
    let acct_node = single_line(t, &acct_text, s.font_xs().gray(INK));
    let quota_node = single_line(t, &quota_text, s.font_xs().bold().gray(INK_2));
    let account_bar = if in_library {
        let spacer = t.spacer(1);
        let controls = t.add(
            Node::row(12).cross(Cross::Center),
            [quota_node, spacer, logout_btn],
        );
        let account = t.add(Node::column(0).cross(Cross::Stretch), [acct_node, controls]);
        t.fixed(None, Some(SHELF_ACCOUNT_H), Some(account))
    } else {
        chrome.push(header_bar(t, s, tr(Msg::ZlibraryTitle), [logout_btn]));
        let acct_box = t.add(Node::column(0).flex(3), [acct_node]);
        let account = t.add(Node::row(12).cross(Cross::Center), [acct_box, quota_node]);
        t.fixed(None, Some(ACCOUNT_H), Some(account))
    };

    // Inline search input + on-screen keyboard mode
    if let Some(search) = browse.search_input {
        let input_box = input_field_widget(
            t,
            s,
            &search.keyboard.committed,
            &search.keyboard.pinyin,
            tr(Msg::ZlibrarySearchPlaceholder),
            false,
            true,
        );
        let input_wrap = t.add(Node::column(0).flex(1), [input_box]);
        let search_btn = pill_button(
            t,
            s,
            tr(Msg::ZlibrarySearch),
            Some(action::SUBMIT_SEARCH),
            true,
            false,
        );
        let cancel_btn = pill_button(
            t,
            s,
            tr(Msg::ZlibraryCancel),
            Some(action::CLOSE_SEARCH),
            false,
            false,
        );
        let search_row = t.add(
            Node::row(8).cross(Cross::Center),
            [input_wrap, search_btn, cancel_btn],
        );
        let search_box = t.fixed(None, Some(SEARCH_BAR_H + 8), Some(search_row));

        let msg_node = single_line(t, browse.message, s.font_xs().gray(INK_MID));
        let msg_bar = t.fixed(None, Some(MESSAGE_H), Some(msg_node));

        let top_body = t.add(
            Node::column(8).flex(1).cross(Cross::Stretch),
            [account_bar, search_box, msg_bar],
        );
        let top_pad = body_panel(t, top_body, 4, 8, in_library);
        let kb = build_keyboard(
            t,
            keyboard_styles,
            &search.keyboard,
            tr(Msg::ZlibrarySearch),
        );
        chrome.extend([top_pad, kb]);
        return;
    }

    // Browse mode: tappable search trigger bar + status line + paginated results
    let search_icon = t.icon(Icon::Search, 32, INK_2);
    let search_label = if browse.query.trim().is_empty() {
        single_line(
            t,
            tr(Msg::ZlibrarySearchPlaceholder),
            s.font_xs().gray(INK_3),
        )
    } else {
        single_line(t, browse.query, s.font_xs().gray(INK))
    };
    let search_text_wrap = t.add(Node::column(0).flex(1), [search_label]);
    let search_inner = t.add(
        Node::row(10).cross(Cross::Center),
        [search_icon, search_text_wrap],
    );
    let search_padded = t.pad(Insets::vh(10, 16), search_inner);
    let search_field = t.add(
        Node::column(0)
            .flex(1)
            .bg(PAPER)
            .border(1, INK, 14)
            .action(action::OPEN_SEARCH)
            .feedback(Feedback::Invert),
        [search_padded],
    );
    let search_go = pill_button(
        t,
        s,
        tr(Msg::ZlibrarySearch),
        Some(action::OPEN_SEARCH),
        true,
        false,
    );
    let search_row = t.add(
        Node::row(10).cross(Cross::Center),
        [search_field, search_go],
    );
    let search_bar = t.fixed(None, Some(SEARCH_BAR_H), Some(search_row));

    let status_text = if !browse.message.is_empty() {
        browse.message.to_string()
    } else if browse.busy {
        tr(Msg::ZlibrarySearching).to_string()
    } else if let Some(total) = browse.total {
        tf!(Msg::ZlibraryResultsCount, total = total)
    } else {
        String::new()
    };
    let message_node = single_line(t, &status_text, s.font_xs().gray(INK_MID));
    let message_bar = t.fixed(None, Some(MESSAGE_H), Some(message_node));

    let mut body_items = vec![account_bar, search_bar, message_bar];
    if browse.rows.is_empty() && !browse.busy {
        let empty = if browse.query.trim().is_empty() {
            tr(Msg::ZlibraryEmptyPrompt).to_string()
        } else {
            tf!(Msg::ZlibraryNoResults, query = browse.query)
        };
        let mut ep = Paragraph::plain(&empty, s.font_sm().gray(INK_2), Align::Center);
        ep.style.max_lines = Some(3);
        let ep_node = t.text(ep);
        let centered = t.align(0.5, 0.35, ep_node);
        body_items.push(t.add(Node::column(0).flex(1), [centered]));
    } else {
        for (slot, row) in browse
            .rows
            .iter()
            .take(action::PAGE_ACTION_SLOTS as usize)
            .enumerate()
        {
            body_items.push(book_row(t, s, row, slot as ActionId));
            body_items.push(t.gap(0, ROW_GAP));
        }
        body_items.push(t.spacer(1));
    }

    // Footer pager
    let mut pager_items = Vec::new();
    if browse.can_prev {
        pager_items.push(flex_button(
            t,
            s,
            tr(Msg::ZlibraryPrevPage),
            Some(action::PREV_PAGE),
            false,
            false,
        ));
    } else {
        pager_items.push(t.spacer(1));
    }
    let page_node = single_line(t, browse.page_label, s.font_xs().gray(INK_2));
    let page_centered = t.align(0.5, 0.5, page_node);
    pager_items.push(t.add(Node::column(0).flex(2), [page_centered]));
    if browse.can_next {
        pager_items.push(flex_button(
            t,
            s,
            tr(Msg::ZlibraryNextPage),
            Some(action::NEXT_PAGE),
            false,
            false,
        ));
    } else {
        pager_items.push(t.spacer(1));
    }
    let pager_row = t.add(Node::row(8).cross(Cross::Center), pager_items);
    let pager = t.fixed(None, Some(PAGER_H), Some(pager_row));
    body_items.push(pager);

    let body = t.add(Node::column(0).flex(1).cross(Cross::Stretch), body_items);
    chrome.push(body_panel(t, body, 0, BODY_BOTTOM, in_library));
}

fn body_panel(t: &mut Tree, body: NodeId, top: i32, bottom: i32, flex: bool) -> NodeId {
    let insets = Insets::new(top, home_margin(), bottom, home_margin());
    t.add(
        Node::new(Kind::Padding(insets)).flex(u16::from(flex)),
        [body],
    )
}

/// Build the complete tree for `Screen::ZLibrary`.
pub fn build(s: &Styles, size: Size, status: &StatusLine<'_>, view: &ZLibraryView<'_>) -> Tree {
    build_with_chrome(s, size, status, view, None)
}

/// Build Z-Library with the shared Library chrome when opened as a channel.
pub fn build_with_chrome(
    s: &Styles,
    size: Size,
    status: &StatusLine<'_>,
    view: &ZLibraryView<'_>,
    shelf_chrome: Option<ZLibraryShelfChrome>,
) -> Tree {
    let mut t = Tree::new();
    let bar = status_line(&mut t, s, status);
    let mut chrome = vec![t.pad(Insets::vh(0, home_margin()), bar.root)];
    let in_library = shelf_chrome.is_some();
    let portrait_shelf = in_library && size.w <= size.h;
    let mut keyboard_styles = s.clone();
    if in_library && !portrait_shelf {
        // Leave room above the keyboard for both login fields on a rotated panel.
        let dpi = s.density.dpi() * 4 / 5;
        keyboard_styles.density = crate::geom::Density::new(dpi).unwrap_or(s.density);
    }
    if let Some(shelf) = shelf_chrome {
        let channels = segment_control_channels(
            &mut t,
            s,
            shelf.local_count,
            Segment::ZLibrary,
            Some(action::LOCAL),
            Some(action::READEST),
            Some(action::WEREAD),
            Some(action::JIANGUOYUN),
            shelf.channels,
        );
        let channels = t.fixed(None, Some(CHANNEL_H), Some(channels));
        chrome.push(t.pad(Insets::vh(0, home_margin()), channels));
    }
    match view {
        ZLibraryView::Entries(entries) => build_entries(&mut t, s, entries, &mut chrome),
        ZLibraryView::Checking { message } => {
            chrome.extend(build_checking(&mut t, s, message, in_library));
        }
        ZLibraryView::Login(form) => {
            build_login(&mut t, s, form, in_library, &keyboard_styles, &mut chrome)
        }
        ZLibraryView::Browse(browse) => {
            build_browse(&mut t, s, browse, in_library, &keyboard_styles, &mut chrome)
        }
    }
    let keyboard_visible = match view {
        ZLibraryView::Entries(_) | ZLibraryView::Checking { .. } => false,
        ZLibraryView::Login(_) => true,
        ZLibraryView::Browse(browse) => browse.search_input.is_some(),
    };
    if portrait_shelf && !keyboard_visible {
        chrome.push(nav::build(&mut t, s, Tab::Library).root);
    }
    let root = t.add(Node::column(0).cross(Cross::Stretch).bg(PAPER), chrome);
    t.set_root(root);
    if let ZLibraryView::Login(form) = view {
        if form.url_dropdown_open {
            attach_url_dropdown(&mut t, s, &form.entries);
        } else if let Some(modal) = &form.add_url_modal {
            attach_add_url_modal(&mut t, s, &keyboard_styles, modal);
        } else if let Some(qr_url) = &form.lan_qr_url {
            attach_lan_qr_modal(&mut t, s, size, qr_url);
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::{booksource_shelf, library};
    use crate::text::{FamilyId, Fonts, TextEngine};
    use aristotle_screen::Density;

    fn status() -> StatusLine<'static> {
        StatusLine {
            clock: "12:30",
            battery: Some(0.85),
            charging: false,
        }
    }

    #[test]
    fn login_form_redacts_password_and_validates_fields() {
        let mut form = ZLibraryLoginForm::new();
        form.email = "reader@example.com".into();
        form.password = "super-secret-pw".into();
        let dbg = format!("{form:?}");
        assert!(!dbg.contains("super-secret-pw"));
        assert!(dbg.contains("[REDACTED]"));

        let mut empty = ZLibraryLoginForm::new();
        assert_eq!(
            empty.handle_action(action::LOGIN),
            ZLibraryLoginOutcome::Changed
        );
        assert!(empty.error_message.is_some());

        empty.handle_action(kb_action::KEY_BASE + 'a' as u32);
        empty.handle_action(kb_action::KEY_BASE + '@' as u32);
        empty.handle_action(kb_action::KEY_BASE + 'b' as u32);
        assert_eq!(empty.email, "a@b");

        empty.handle_action(action::FOCUS_PASSWORD);
        assert_eq!(empty.active_field, ZLibraryLoginField::Password);
        empty.handle_action(kb_action::KEY_BASE + 'p' as u32);
        empty.handle_action(kb_action::KEY_BASE + 'w' as u32);
        assert_eq!(empty.password, "pw");

        let outcome = empty.handle_action(action::LOGIN);
        assert_eq!(
            outcome,
            ZLibraryLoginOutcome::Submit {
                email: "a@b".into(),
                password: "pw".into(),
            }
        );
        let outcome_dbg = format!("{outcome:?}");
        assert!(!outcome_dbg.contains("\"pw\""));
        assert!(outcome_dbg.contains("[REDACTED]"));
    }

    #[test]
    fn search_input_submits_and_cancels() {
        let mut input = ZLibrarySearchInput::new("", false);
        assert_eq!(
            input.handle_action(action::SUBMIT_SEARCH),
            ZLibrarySearchOutcome::None
        );
        input.handle_action(kb_action::KEY_BASE + 'd' as u32);
        input.handle_action(kb_action::KEY_BASE + 'u' as u32);
        input.handle_action(kb_action::KEY_BASE + 'n' as u32);
        input.handle_action(kb_action::KEY_BASE + 'e' as u32);
        assert_eq!(
            input.handle_action(kb_action::CONFIRM),
            ZLibrarySearchOutcome::Submit("dune".into())
        );
        assert_eq!(
            input.handle_action(action::CLOSE_SEARCH),
            ZLibrarySearchOutcome::Cancel
        );
    }

    #[test]
    fn actions_do_not_overlap_keyboard_or_nav() {
        let fixed = [
            action::BACK,
            action::FOCUS_EMAIL,
            action::FOCUS_PASSWORD,
            action::TOGGLE_SHOW_PASSWORD,
            action::LOGIN,
            action::LOGOUT,
            action::OPEN_SEARCH,
            action::CLOSE_SEARCH,
            action::SUBMIT_SEARCH,
            action::REFRESH,
            action::PREV_PAGE,
            action::NEXT_PAGE,
            action::LOCAL,
            action::READEST,
            action::WEREAD,
            action::JIANGUOYUN,
            action::CHANNEL,
            booksource_shelf::action::CHANNEL,
            crate::status::action::QUICK_PANEL,
        ];
        let unique: std::collections::HashSet<_> = fixed.into_iter().collect();
        assert_eq!(unique.len(), fixed.len());
        for base in [action::DOWNLOAD, action::CANCEL, action::OPEN] {
            assert!(base > kb_action::KEY_BASE + 0xFFFF);
            assert!(base + action::PAGE_ACTION_SLOTS < crate::nav::action::TAB);
            for id in fixed {
                assert_eq!(action::slot(id, base), None);
            }
        }
    }

    #[test]
    fn library_channel_labels_fit_four_to_six_cells() {
        let mut text = TextEngine::new(Fonts::embedded());
        library::with_booksource_channel(true, || {
            library::with_zlibrary_channel(true, || {
                for lang in ["zh", "en", "pl"] {
                    aristotle_i18n::with_language(lang, || {
                        for (w, h, dpi) in [(600, 800, 167), (1072, 1448, 300), (1264, 1680, 300)] {
                            let density = Density::new(dpi).unwrap();
                            let styles = Styles::new(FamilyId(0)).with_density(density);
                            for (weread, jianguoyun) in
                                [(false, false), (true, false), (false, true), (true, true)]
                            {
                                let channels = ChannelVisibility {
                                    readest: true,
                                    weread,
                                    jianguoyun,
                                };
                                for selected in [
                                    Segment::Local,
                                    Segment::Cloud,
                                    Segment::Weread,
                                    Segment::Jianguoyun,
                                    Segment::BookSource,
                                    Segment::ZLibrary,
                                ] {
                                    assert_channel_labels_fit(
                                        &styles,
                                        &mut text,
                                        Rect::new(0, 0, w, h),
                                        channels,
                                        selected,
                                    );
                                }
                            }
                        }
                    });
                }
            });
        });
    }

    fn assert_channel_labels_fit(
        styles: &Styles,
        text: &mut TextEngine,
        bounds: Rect,
        channels: ChannelVisibility,
        selected: Segment,
    ) {
        let mut tree = Tree::new();
        let control = segment_control_channels(
            &mut tree,
            styles,
            1234,
            selected,
            (selected != Segment::Local).then_some(action::LOCAL),
            (selected != Segment::Cloud).then_some(action::READEST),
            (selected != Segment::Weread).then_some(action::WEREAD),
            (selected != Segment::Jianguoyun).then_some(action::JIANGUOYUN),
            channels,
        );
        let bar = tree.fixed(None, Some(CHANNEL_H), Some(control));
        let root = tree.pad(Insets::vh(0, home_margin()), bar);
        tree.set_root(root);
        tree.set_density(styles.density);
        tree.layout(bounds, text);

        let padding = tree.node(control).children[0];
        let row = tree.node(padding).children[0];
        let cells: Vec<_> = tree
            .node(row)
            .children
            .iter()
            .copied()
            .filter(|&node| !matches!(tree.node(node).kind, Kind::Spacer))
            .collect();
        assert_eq!(cells.len(), channels.count() + 1);
        assert_eq!(
            tree.node(cells[cells.len() - 2]).action,
            (selected != Segment::BookSource).then_some(booksource_shelf::action::CHANNEL)
        );
        assert_eq!(
            tree.node(*cells.last().unwrap()).action,
            (selected != Segment::ZLibrary).then_some(action::CHANNEL)
        );
        let mut right = 0;
        for cell in cells {
            let rect = tree.rect(cell);
            assert!(rect.x >= right && rect.right() <= bounds.w);
            assert_eq!(rect.bottom(), tree.rect(row).bottom());
            right = rect.right();
            let label = tree.node(tree.node(cell).children[0]).children[0];
            let Kind::Text { para, .. } = &tree.node(label).kind else {
                panic!("missing channel label");
            };
            let span = &para.spans[0];
            let natural = text.measure(&span.text, &span.style).ceil() as i32;
            let width = tree.rect(label).w;
            assert_eq!(para.style.max_lines, Some(1));
            assert!(
                natural <= width,
                "{} {}x{} {selected:?}: {} needs {natural}px in {width}px",
                aristotle_i18n::language(),
                bounds.w,
                bounds.h,
                span.text,
            );
        }
    }

    #[test]
    fn library_chrome_keeps_nav_clear_of_results_and_keyboards() {
        let mut text = TextEngine::new(Fonts::embedded());
        for (w, h, dpi) in [
            (600, 800, 167),
            (1072, 1448, 300),
            (1264, 1680, 300),
            (800, 600, 167),
            (1448, 1072, 300),
        ] {
            let density = Density::new(dpi).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(density);
            let size = Size::new(w, h);
            let bounds = Rect::new(0, 0, w, h);
            let rows: Vec<_> = (0..rows_per_page_with_chrome(size, &styles, true))
                .map(|_| ZLibraryRow {
                    title: "Public-domain test book".into(),
                    subtitle: "Author · EPUB".into(),
                    button: Some(RowButton::Download),
                    cover: None,
                })
                .collect();
            let search = ZLibrarySearchInput::new("test", false);
            let browse = |search_input| {
                ZLibraryView::Browse(ZLibraryBrowse {
                    entry: "",
                    email: "reader@example.com",
                    quota: Some((8, 10)),
                    query: "test",
                    search_input,
                    busy: false,
                    message: "",
                    total: Some(42),
                    rows: &rows,
                    page_label: "1 / 3",
                    can_prev: true,
                    can_next: true,
                })
            };
            let form = ZLibraryLoginForm::new();
            for (view, keyboard_action) in [
                (ZLibraryView::Checking { message: "" }, None),
                (ZLibraryView::Login(&form), Some(action::LOGIN)),
                (browse(Some(&search)), Some(action::SUBMIT_SEARCH)),
                (browse(None), None),
            ] {
                let chrome = ZLibraryShelfChrome {
                    local_count: 42,
                    channels: ChannelVisibility::readest_and_weread(true, true),
                };
                let mut tree = build_with_chrome(&styles, size, &status(), &view, Some(chrome));
                tree.set_density(density);
                tree.layout(bounds, &mut text);
                let find = |id| {
                    (0..tree.len())
                        .map(|i| NodeId(i as u32))
                        .find(|&node| tree.node(node).action == Some(id))
                        .map(|node| tree.rect(node))
                };
                assert!(find(action::LOCAL).is_some());
                assert!(find(action::BACK).is_none());
                assert!(find(action::CHANNEL).is_none());
                let has_nav = w <= h && keyboard_action.is_none();
                for i in 0..3 {
                    assert_eq!(find(nav::action::TAB + i).is_some(), has_nav);
                }
                if let Some(id) = keyboard_action {
                    for id in [id, kb_action::CONFIRM] {
                        let target = find(id).unwrap();
                        assert!(
                            target.h > 0 && target.bottom() <= h,
                            "{w}x{h}: {id} {target:?}"
                        );
                    }
                }
                if matches!(&view, ZLibraryView::Browse(browse) if browse.search_input.is_none()) {
                    let footer_top = if has_nav {
                        let root = tree.node(tree.root().unwrap());
                        let nav = tree.rect(*root.children.last().unwrap());
                        assert_eq!(nav.bottom(), h);
                        nav.y
                    } else {
                        h
                    };
                    let pager = find(action::NEXT_PAGE).unwrap();
                    assert!(pager.h > 0 && pager.bottom() <= footer_top);
                    assert!(find(action::LOGOUT).is_some_and(|rect| rect.h > 0));
                    for slot in 0..rows.len() as ActionId {
                        let row = find(action::DOWNLOAD + slot).unwrap();
                        assert!(
                            row.h > 0 && row.bottom() <= pager.y,
                            "{w}x{h}: row {slot} {row:?}, pager {pager:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn login_and_browse_screens_fit_all_device_sizes() {
        let mut text = TextEngine::new(Fonts::embedded());
        for lang in ["zh", "en"] {
            aristotle_i18n::with_language(lang, || {
                for (w, h, dpi) in [(600, 800, 167), (758, 1024, 212), (1264, 1680, 300)] {
                    let density = Density::new(dpi).unwrap();
                    let styles = Styles::new(FamilyId(0)).with_density(density);
                    let size = Size::new(w, h);

                    // Login view
                    let form = ZLibraryLoginForm::with_email("reader@example.com");
                    let mut login_tree =
                        build(&styles, size, &status(), &ZLibraryView::Login(&form));
                    login_tree.set_density(density);
                    login_tree.layout(Rect::new(0, 0, w, h), &mut text);
                    let mut has_login = false;
                    let mut has_back = false;
                    for i in 0..login_tree.len() {
                        let node = NodeId(i as u32);
                        if let Some(act) = login_tree.node(node).action {
                            let rect = login_tree.rect(node);
                            assert!(
                                rect.w > 0
                                    && rect.h > 0
                                    && rect.x >= 0
                                    && rect.y >= 0
                                    && rect.right() <= w
                                    && rect.bottom() <= h,
                                "{lang} login {w}x{h} act={act}: {rect:?}"
                            );
                            if act == action::LOGIN {
                                has_login = true;
                            }
                            if act == action::BACK {
                                has_back = true;
                            }
                        }
                    }
                    assert!(has_login && has_back);

                    // Browse view with rows
                    let per_page = rows_per_page(size, &styles);
                    let rows: Vec<_> = (0..per_page)
                        .map(|idx| ZLibraryRow {
                            title: format!("Book {idx}"),
                            subtitle: "Author · EPUB · 1.2 MB".into(),
                            button: Some(if idx == 0 {
                                RowButton::Open
                            } else {
                                RowButton::Download
                            }),
                            cover: None,
                        })
                        .collect();
                    let browse = ZLibraryBrowse {
                        entry: "",
                        email: "reader@example.com",
                        quota: Some((8, 10)),
                        query: "三体",
                        search_input: None,
                        busy: false,
                        message: "",
                        total: Some(42),
                        rows: &rows,
                        page_label: "第 1/3 页",
                        can_prev: false,
                        can_next: true,
                    };
                    let mut browse_tree =
                        build(&styles, size, &status(), &ZLibraryView::Browse(browse));
                    browse_tree.set_density(density);
                    browse_tree.layout(Rect::new(0, 0, w, h), &mut text);
                    let mut open_slots = Vec::new();
                    let mut dl_slots = Vec::new();
                    for i in 0..browse_tree.len() {
                        let node = NodeId(i as u32);
                        if let Some(act) = browse_tree.node(node).action {
                            let rect = browse_tree.rect(node);
                            assert!(
                                rect.w > 0
                                    && rect.h > 0
                                    && rect.x >= 0
                                    && rect.y >= 0
                                    && rect.right() <= w
                                    && rect.bottom() <= h,
                                "{lang} browse {w}x{h} act={act}: {rect:?}"
                            );
                            if let Some(slot) = action::slot(act, action::OPEN) {
                                open_slots.push(slot);
                            }
                            if let Some(slot) = action::slot(act, action::DOWNLOAD) {
                                dl_slots.push(slot);
                            }
                        }
                    }
                    assert_eq!(open_slots, vec![0]);
                    assert_eq!(dl_slots, (1..per_page).collect::<Vec<_>>());

                    // Inline search-input mode
                    let search_input = ZLibrarySearchInput::new("三体", lang == "zh");
                    let search_browse = ZLibraryBrowse {
                        entry: "",
                        email: "reader@example.com",
                        quota: Some((8, 10)),
                        query: "三体",
                        search_input: Some(&search_input),
                        busy: false,
                        message: "",
                        total: None,
                        rows: &[],
                        page_label: "",
                        can_prev: false,
                        can_next: false,
                    };
                    let mut search_tree = build(
                        &styles,
                        size,
                        &status(),
                        &ZLibraryView::Browse(search_browse),
                    );
                    search_tree.set_density(density);
                    search_tree.layout(Rect::new(0, 0, w, h), &mut text);
                    let mut has_submit = false;
                    let mut has_close = false;
                    for i in 0..search_tree.len() {
                        let node = NodeId(i as u32);
                        if let Some(act) = search_tree.node(node).action {
                            let rect = search_tree.rect(node);
                            assert!(
                                rect.w > 0
                                    && rect.h > 0
                                    && rect.x >= 0
                                    && rect.y >= 0
                                    && rect.right() <= w
                                    && rect.bottom() <= h,
                                "{lang} search {w}x{h} act={act}: {rect:?}"
                            );
                            if act == action::SUBMIT_SEARCH {
                                has_submit = true;
                            }
                            if act == action::CLOSE_SEARCH {
                                has_close = true;
                            }
                        }
                    }
                    assert!(has_submit && has_close);
                }
            });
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
    fn render_zlibrary_screenshots() {
        let make_fonts = || {
            let mut fonts = Fonts::embedded();
            if let Ok(face) = fonts.add_face(crate::text::FontData::Static(include_bytes!(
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
        let chrome = || ZLibraryShelfChrome {
            local_count: 18,
            channels: ChannelVisibility {
                readest: true,
                weread: true,
                jianguoyun: true,
            },
        };
        let shoot = |name: &str, view: &ZLibraryView<'_>| {
            let tree = build_with_chrome(&styles, size, &status(), view, Some(chrome()));
            let mut ui = crate::ui::Ui::with_screen(tree, TextEngine::new(make_fonts()), profile);
            ui.layout();
            ui.render();
            save_png(ui.screen(), &shots_dir.join(name));
        };

        aristotle_i18n::with_language("zh", || {
            let mut form = ZLibraryLoginForm::with_email("reader@example.com");
            form.entry = Some("Z-Library".into());
            form.entry_status = Some("32 ms".into());
            form.entries = vec![
                ZLibraryUrlChoice {
                    label: "Z-Library".into(),
                    detail: "https://z-library.sk · 32 ms".into(),
                    selected: true,
                },
                ZLibraryUrlChoice {
                    label: "Z-Lib GD".into(),
                    detail: "https://z-lib.gd · 58 ms".into(),
                    selected: false,
                },
                ZLibraryUrlChoice {
                    label: "Singlelogin".into(),
                    detail: "https://singlelogin.re · offline".into(),
                    selected: false,
                },
            ];
            shoot("zlibrary_login.png", &ZLibraryView::Login(&form));

            form.url_dropdown_open = true;
            shoot("zlibrary_url_dropdown.png", &ZLibraryView::Login(&form));
            form.url_dropdown_open = false;

            let mut add_modal = ZLibraryAddUrlState::new();
            add_modal.keyboard.committed = "https://zlib.custom.org".into();
            form.add_url_modal = Some(add_modal);
            shoot("zlibrary_add_url.png", &ZLibraryView::Login(&form));
            form.add_url_modal = None;

            let rows = vec![
                ZLibraryRow {
                    title: "三体".into(),
                    subtitle: "刘慈欣 · 2008 · EPUB · 1.45 MB".into(),
                    button: Some(RowButton::Open),
                    cover: None,
                },
                ZLibraryRow {
                    title: "Dune".into(),
                    subtitle: "Frank Herbert · 1965 · EPUB · 2.10 MB".into(),
                    button: Some(RowButton::Download),
                    cover: None,
                },
                ZLibraryRow {
                    title: "Project Hail Mary".into(),
                    subtitle: "Andy Weir · 2021 · EPUB · 1.80 MB".into(),
                    button: Some(RowButton::Download),
                    cover: None,
                },
            ];
            let browse = ZLibraryBrowse {
                email: "reader@example.com",
                entry: "Z-Library",
                quota: Some((8, 10)),
                query: "三体",
                search_input: None,
                busy: false,
                message: "",
                total: Some(42),
                rows: &rows,
                page_label: "第 1/3 页",
                can_prev: false,
                can_next: true,
            };
            shoot("zlibrary_browse.png", &ZLibraryView::Browse(browse));
        });
    }
}
