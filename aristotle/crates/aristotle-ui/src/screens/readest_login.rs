// SPDX-License-Identifier: AGPL-3.0-or-later
//! Screen for Readest account login: email, password, error display, and on-screen keyboard.

use super::library::{status_line, StatusLine};
use super::weread_login::render_qr;
use crate::geom::{Insets, Rect, Size};
use crate::icons::Icon;
use crate::keyboard::{
    action as kb_action, build_input_box, build_input_box_secret, build_keyboard,
    to_simplified_str, InputMode, KeyboardState,
};
use crate::text::{layout_paragraph, Align, FamilyId, NoHyphenation, Paragraph, TextStyle};
use crate::theme::{home_margin, Styles, CARD, INK, INK_2, INK_3, PAPER};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};
use crate::widgets::GrayImage;
use aristotle_i18n::{tr, Msg};

/// The width of the pairing code's QR square, in reference pixels: about
/// 2.8 cm at 300 DPI, one whole number of pixels per module.
pub const PAIR_QR_PIXELS: i32 = 340;

pub mod action {
    use crate::tree::ActionId;
    pub const BACK: ActionId = 1;
    pub const FOCUS_EMAIL: ActionId = 10;
    pub const FOCUS_PASSWORD: ActionId = 11;
    pub const SUBMIT: ActionId = 12;
    /// The low-key link to the server settings, for signing in against a
    /// self-hosted instance or a mock server.
    pub const SETTINGS: ActionId = 13;
    pub const TOGGLE_SHOW_PASSWORD: ActionId = 14;
    /// Toggle LAN QR-code input from a phone browser.
    pub const TOGGLE_LAN_QR: ActionId = 15;
    /// Start or refresh the 8-char Moyue Cloud device pairing code.
    pub const PAIR_START: ActionId = 16;
    /// Poll the active pairing code status immediately.
    pub const PAIR_POLL: ActionId = 17;
    /// Exit pairing code mode back to email/password sign-in.
    pub const PAIR_CANCEL: ActionId = 18;
    /// Focus the confirm-password input field in registration mode.
    pub const FOCUS_CONFIRM_PASSWORD: ActionId = 19;
    /// Switch Moyue Cloud screen to sign-in mode.
    pub const MODE_LOGIN: ActionId = 20;
    /// Switch Moyue Cloud screen to registration mode.
    pub const MODE_REGISTER: ActionId = 21;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadestLoginField {
    Email,
    Password,
    ConfirmPassword,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ReadestLoginOutcome {
    None,
    Changed,
    Cancel,
    OpenSettings,
    ToggleLanQr,
    PairStart,
    PairPoll,
    PairCancel,
    Submit { email: String, password: String },
}

impl std::fmt::Debug for ReadestLoginOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => write!(f, "None"),
            Self::Changed => write!(f, "Changed"),
            Self::Cancel => write!(f, "Cancel"),
            Self::OpenSettings => write!(f, "OpenSettings"),
            Self::ToggleLanQr => write!(f, "ToggleLanQr"),
            Self::PairStart => write!(f, "PairStart"),
            Self::PairPoll => write!(f, "PairPoll"),
            Self::PairCancel => write!(f, "PairCancel"),
            Self::Submit { email, .. } => f
                .debug_struct("Submit")
                .field("email", email)
                .field("password", &"[REDACTED]")
                .finish(),
        }
    }
}

#[derive(Clone)]
pub struct ReadestLoginState {
    /// Use the independent Moyue Cloud account.
    pub moyue: bool,
    pub email: String,
    pub password: String,
    pub active_field: ReadestLoginField,
    pub keyboard: KeyboardState,
    pub error_message: Option<String>,
    pub is_logging_in: bool,
    /// Shows the password in plain text instead of dots.
    pub show_password: bool,
    /// Active LAN QR input URL (when phone-browser input is open).
    pub lan_qr_url: Option<String>,
    /// Error message when starting the LAN QR input server fails.
    pub lan_qr_error: Option<String>,
    /// Whether the Moyue 8-char device pairing view is shown.
    pub pair_mode: bool,
    /// Active 8-char pairing code (`XXXX-XXXX`).
    pub pair_code: Option<String>,
    /// True while requesting or polling the pairing code.
    pub pair_loading: bool,
    /// Status/error hint for the pairing flow.
    pub pair_message: Option<String>,
    /// Whether Moyue Cloud is in account registration mode.
    pub register_mode: bool,
    /// Confirmation password input when `register_mode` is active.
    pub confirm_password: String,
}

impl std::fmt::Debug for ReadestLoginState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadestLoginState")
            .field("moyue", &self.moyue)
            .field("email", &self.email)
            .field("password", &"[REDACTED]")
            .field("confirm_password", &"[REDACTED]")
            .field("register_mode", &self.register_mode)
            .field("active_field", &self.active_field)
            .field("keyboard", &self.keyboard)
            .field("error_message", &self.error_message)
            .field("is_logging_in", &self.is_logging_in)
            .field("show_password", &self.show_password)
            .field("lan_qr_url", &self.lan_qr_url)
            .field("pair_mode", &self.pair_mode)
            .field("pair_code", &self.pair_code)
            .field("pair_loading", &self.pair_loading)
            .field("pair_message", &self.pair_message)
            .finish()
    }
}

impl Default for ReadestLoginState {
    fn default() -> Self {
        Self::new()
    }
}

impl ReadestLoginState {
    pub fn new() -> Self {
        let mut keyboard = KeyboardState::new();
        // Default to English mode for email/password input
        keyboard.set_mode(InputMode::English);
        Self {
            email: String::new(),
            password: String::new(),
            moyue: false,
            active_field: ReadestLoginField::Email,
            keyboard,
            error_message: None,
            is_logging_in: false,
            show_password: false,
            lan_qr_url: None,
            lan_qr_error: None,
            pair_mode: false,
            pair_code: None,
            pair_loading: false,
            pair_message: None,
            register_mode: false,
            confirm_password: String::new(),
        }
    }

    /// Fill both credentials (e.g. from LAN QR input) and keep the active keyboard buffer synced.
    pub fn apply_credentials(&mut self, email: String, password: String) {
        self.email = email;
        self.password = password.clone();
        if self.register_mode {
            self.confirm_password = password;
        }
        self.keyboard.committed = match self.active_field {
            ReadestLoginField::Email => self.email.clone(),
            ReadestLoginField::Password => self.password.clone(),
            ReadestLoginField::ConfirmPassword => self.confirm_password.clone(),
        };
        self.keyboard.pinyin.clear();
        self.keyboard.all_candidates.clear();
        self.keyboard.cand_page = 0;
        self.lan_qr_url = None;
        self.lan_qr_error = None;
        self.pair_mode = false;
        self.error_message = None;
    }

    pub fn with_email(email: &str) -> Self {
        let mut s = Self::new();
        s.email = email.to_string();
        s.keyboard.committed = email.to_string();
        s
    }

    pub fn switch_field(&mut self, field: ReadestLoginField) {
        if self.active_field == field {
            return;
        }
        self.sync_committed_from_keyboard();
        self.active_field = field;
        let new_text = match field {
            ReadestLoginField::Email => self.email.clone(),
            ReadestLoginField::Password => self.password.clone(),
            ReadestLoginField::ConfirmPassword => self.confirm_password.clone(),
        };
        self.keyboard.committed = new_text;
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
            ReadestLoginField::Email => self.email = self.keyboard.committed.clone(),
            ReadestLoginField::Password => self.password = self.keyboard.committed.clone(),
            ReadestLoginField::ConfirmPassword => {
                self.confirm_password = self.keyboard.committed.clone()
            }
        }
    }

    pub fn handle_action(&mut self, id: ActionId) -> ReadestLoginOutcome {
        match id {
            action::BACK => ReadestLoginOutcome::Cancel,
            action::SETTINGS => ReadestLoginOutcome::OpenSettings,
            action::TOGGLE_LAN_QR => ReadestLoginOutcome::ToggleLanQr,
            action::PAIR_START => ReadestLoginOutcome::PairStart,
            action::PAIR_POLL => ReadestLoginOutcome::PairPoll,
            action::PAIR_CANCEL => ReadestLoginOutcome::PairCancel,
            action::TOGGLE_SHOW_PASSWORD => {
                self.show_password = !self.show_password;
                ReadestLoginOutcome::Changed
            }
            action::FOCUS_EMAIL => {
                self.pair_mode = false;
                self.lan_qr_url = None;
                self.lan_qr_error = None;
                self.switch_field(ReadestLoginField::Email);
                ReadestLoginOutcome::Changed
            }
            action::FOCUS_PASSWORD => {
                self.pair_mode = false;
                self.lan_qr_url = None;
                self.lan_qr_error = None;
                self.switch_field(ReadestLoginField::Password);
                ReadestLoginOutcome::Changed
            }
            action::FOCUS_CONFIRM_PASSWORD => {
                self.pair_mode = false;
                self.lan_qr_url = None;
                self.lan_qr_error = None;
                self.switch_field(ReadestLoginField::ConfirmPassword);
                ReadestLoginOutcome::Changed
            }
            action::MODE_LOGIN => {
                if self.moyue && self.register_mode {
                    self.sync_committed_from_keyboard();
                    self.register_mode = false;
                    self.error_message = None;
                    if self.active_field == ReadestLoginField::ConfirmPassword {
                        self.switch_field(ReadestLoginField::Password);
                    }
                    ReadestLoginOutcome::Changed
                } else {
                    ReadestLoginOutcome::None
                }
            }
            action::MODE_REGISTER => {
                if self.moyue && !self.register_mode {
                    self.sync_committed_from_keyboard();
                    self.register_mode = true;
                    self.pair_mode = false;
                    self.error_message = None;
                    ReadestLoginOutcome::Changed
                } else {
                    ReadestLoginOutcome::None
                }
            }
            action::SUBMIT | kb_action::CONFIRM => {
                if self.is_logging_in {
                    return ReadestLoginOutcome::None;
                }
                self.sync_committed_from_keyboard();
                let email = self.email.trim().to_string();
                let password = self.password.clone();
                if email.is_empty() {
                    self.error_message = Some(tr(Msg::ReadestEmailPlaceholder).to_string());
                    ReadestLoginOutcome::Changed
                } else if password.is_empty() {
                    self.error_message = Some(tr(Msg::ReadestPasswordPlaceholder).to_string());
                    ReadestLoginOutcome::Changed
                } else if self.moyue && self.register_mode && password.len() < 6 {
                    self.error_message = Some(
                        super::moyue::text(
                            "密码至少需要 6 位字符",
                            "Password must be at least 6 characters",
                        )
                        .to_string(),
                    );
                    ReadestLoginOutcome::Changed
                } else if self.moyue && self.register_mode && self.confirm_password != password {
                    self.error_message = Some(
                        super::moyue::text("两次输入的密码不一致", "Passwords do not match")
                            .to_string(),
                    );
                    ReadestLoginOutcome::Changed
                } else {
                    self.error_message = None;
                    self.is_logging_in = true;
                    ReadestLoginOutcome::Submit { email, password }
                }
            }
            // Keyboard actions
            kb_action::CAND_PREV => {
                self.keyboard.prev_cand_page();
                ReadestLoginOutcome::Changed
            }
            kb_action::CAND_NEXT => {
                self.keyboard.next_cand_page();
                ReadestLoginOutcome::Changed
            }
            id if (kb_action::CAND_BASE..kb_action::CAND_BASE + 10).contains(&id) => {
                let idx = (id - kb_action::CAND_BASE) as usize;
                if self.keyboard.pick_candidate(idx) {
                    self.sync_committed_from_keyboard();
                    ReadestLoginOutcome::Changed
                } else {
                    ReadestLoginOutcome::None
                }
            }
            kb_action::MODE_ZH => {
                self.keyboard.set_mode(InputMode::Chinese);
                self.sync_committed_from_keyboard();
                ReadestLoginOutcome::Changed
            }
            kb_action::MODE_EN => {
                self.keyboard.set_mode(InputMode::English);
                self.sync_committed_from_keyboard();
                ReadestLoginOutcome::Changed
            }
            kb_action::SCHEME_FULL
            | kb_action::SCHEME_XIAOHE
            | kb_action::SCHEME_ZIRANMA
            | kb_action::SCHEME_CYCLE => {
                crate::keyboard::handle_action(&mut self.keyboard, id);
                ReadestLoginOutcome::Changed
            }
            kb_action::TOGGLE_PAGE => {
                self.keyboard.toggle_page();
                ReadestLoginOutcome::Changed
            }
            kb_action::SHIFT => {
                self.keyboard.press_shift();
                ReadestLoginOutcome::Changed
            }
            kb_action::SPACE => {
                self.keyboard.press_space();
                self.sync_committed_from_keyboard();
                ReadestLoginOutcome::Changed
            }
            kb_action::DELETE => {
                self.keyboard.press_delete();
                self.sync_committed_from_keyboard();
                ReadestLoginOutcome::Changed
            }
            id if (kb_action::KEY_BASE..kb_action::KEY_BASE + 0x1000).contains(&id) => {
                if let Some(ch) = char::from_u32(id - kb_action::KEY_BASE) {
                    self.keyboard.press_key(ch);
                    if self.keyboard.mode != InputMode::Chinese {
                        self.sync_committed_from_keyboard();
                    }
                    ReadestLoginOutcome::Changed
                } else {
                    ReadestLoginOutcome::None
                }
            }
            _ => ReadestLoginOutcome::None,
        }
    }
}

/// Inactive input box widget displaying text (optionally masked as secret) without active cursor.
#[derive(Clone, Debug)]
struct InactiveInputBoxWidget {
    text: String,
    placeholder: String,
    secret: bool,
    height_px: i32,
    font_size: f32,
}

impl Widget for InactiveInputBoxWidget {
    fn measure(&mut self, c: Constraints, _text: &mut crate::text::TextEngine) -> Size {
        Size::new(c.max.w, self.height_px)
    }

    fn paint(&self, rect: Rect, cx: &mut PaintCx) {
        let p = &mut cx.painter;
        let radius = (self.height_px as f32 * 0.18).clamp(8.0, 16.0);

        p.fill_round_rect(rect, radius, 255);
        p.stroke_round_rect(rect, radius, 1.0, 0);

        let style = TextStyle::new(FamilyId(0), self.font_size).gray(INK);
        let placeholder_style = TextStyle::new(FamilyId(0), self.font_size).gray(INK_3);

        let pad_x = 24.0 * (self.height_px as f32 / 88.0).clamp(0.65, 1.0);
        let curr_x = rect.x as f32 + pad_x;
        let baseline_y = rect.y as f32 + (rect.h as f32 - self.font_size * 1.22) / 2.0;

        if self.text.is_empty() {
            if !self.placeholder.is_empty() {
                let para = Paragraph::plain(&self.placeholder, placeholder_style, Align::Left);
                let layout =
                    layout_paragraph(cx.text, &para, rect.w as f32 - pad_x * 2.0, &NoHyphenation);
                layout.draw(cx.text, p, curr_x, baseline_y);
            }
        } else {
            let display_text = if self.secret {
                "•".repeat(self.text.chars().count())
            } else {
                self.text.clone()
            };
            let para = Paragraph::plain(&display_text, style, Align::Left);
            let layout =
                layout_paragraph(cx.text, &para, rect.w as f32 - pad_x * 2.0, &NoHyphenation);
            layout.draw(cx.text, p, curr_x, baseline_y);
        }
    }
}

struct LoginQrBox {
    image: GrayImage,
}

impl Widget for LoginQrBox {
    fn measure(&mut self, c: Constraints, _text: &mut crate::text::TextEngine) -> Size {
        c.constrain(Size::new(self.image.width as i32, self.image.height as i32))
    }

    fn paint(&self, rect: Rect, cx: &mut PaintCx) {
        let p = &mut *cx.painter;
        p.fill_rect(rect, PAPER);
        let x = rect.x + (rect.w - self.image.width as i32) / 2;
        let y = rect.y + (rect.h - self.image.height as i32) / 2;
        p.blit_gray(
            x,
            y,
            self.image.width,
            self.image.height,
            self.image.width as usize,
            &self.image.pixels,
        );
    }
}

fn build_pill_btn(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    act: ActionId,
    primary: bool,
    height: i32,
) -> NodeId {
    let text_gray = if primary { PAPER } else { INK };
    let lbl = t.label(label, s.font_xs().bold().gray(text_gray));
    // A row, not an align box: the pill keeps its label's width and the row
    // of them fits inside the page, where a greedy align box would eat it.
    let centered = t.add(Node::row(0).cross(Cross::Center), [lbl]);
    let pad = t.pad(Insets::vh(0, 20), centered);
    let node = if primary {
        Node::new(Kind::Fixed {
            w: None,
            h: Some(height),
        })
        .bg(INK)
        .border(0, INK, 16)
    } else {
        Node::new(Kind::Fixed {
            w: None,
            h: Some(height),
        })
        .bg(PAPER)
        .border(2, INK, 16)
    };
    t.add(node.action(act).feedback(Feedback::Invert), [pad])
}

/// Builds the Readest / Moyue login screen tree.
pub fn build_readest_login_screen(
    t: &mut Tree,
    s: &Styles,
    state: &ReadestLoginState,
    status: &StatusLine,
) -> NodeId {
    let bar = status_line(t, s, status);
    let status_pad = t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar.root);

    // Header: back button, provider title, and quick action on the right.
    let glyph = t.icon(Icon::ChevronLeft, 44, INK);
    let back = t.add(
        Node::new(Kind::MinSize(Size::new(72, 72)))
            .action(action::BACK)
            .feedback(Feedback::Invert),
        [glyph],
    );
    let title = t.label(
        if state.moyue {
            if state.register_mode && !state.pair_mode {
                super::moyue::register_title()
            } else {
                super::moyue::login()
            }
        } else {
            tr(Msg::ReadestLoginTitle)
        },
        s.font_lg().bold().line_height(1.2),
    );
    let title_flex = t.add(Node::column(0).flex(1), [title]);
    let mut header_children = vec![back, title_flex];
    if !state.pair_mode {
        let qr_label = if state.lan_qr_url.is_some() {
            super::moyue::text("返回键盘", "Keyboard")
        } else {
            super::moyue::text("扫码输入", "Phone QR")
        };
        header_children.push(build_pill_btn(
            t,
            s,
            qr_label,
            action::TOGGLE_LAN_QR,
            false,
            60,
        ));
    }
    let header = t.add(Node::row(16).cross(Cross::Center), header_children);
    let header = t.fixed(None, Some(96), Some(header));
    let header_pad = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);

    if state.moyue && state.pair_mode {
        let mut children = Vec::new();
        let heading = t.text(Paragraph::plain(
            super::moyue::text("8 位配对码登录", "Device Pairing Code"),
            s.font_lg().bold().gray(INK),
            Align::Center,
        ));
        children.push(heading);
        children.push(t.gap(1, 20));
        // The code as a QR for the phone to scan. A phone that scans it is
        // signed in in one step; the code under it is for the desktop.
        if let Some(code) = state.pair_code.as_deref() {
            if let Some(image) = render_qr(&super::moyue::pair_uri(code), PAIR_QR_PIXELS) {
                let (side, height) = (image.width as i32, image.height as i32);
                let qr = t.custom(LoginQrBox { image });
                let centered = t.align(0.5, 0.5, qr);
                // The square keeps the code's own width, so the white card
                // hugs the code instead of running the width of the page.
                let qr_box = t.fixed(Some(side), Some(height), Some(centered));
                // A white card and a hairline keep the code high-contrast
                // and give it the quiet zone the scanner needs.
                let qr_card = t.pad(Insets::all(16), qr_box);
                // Centred, not stretched: the white card hugs the code.
                let qr_card = t.add(
                    Node::column(0)
                        .cross(Cross::Center)
                        .bg(PAPER)
                        .border(1, INK, 12),
                    [qr_card],
                );
                children.push(qr_card);
                children.push(t.gap(1, 20));
            }
        }
        let code_text = state.pair_code.as_deref().unwrap_or_else(|| {
            if state.pair_loading {
                super::moyue::text("正在获取配对码…", "Requesting pairing code…")
            } else {
                super::moyue::text("点击下方重新获取", "Tap below to request")
            }
        });
        let code_label = t.text(Paragraph::plain(
            code_text,
            s.font_px(64).bold().gray(INK).tracking(10.0),
            Align::Center,
        ));
        let code_pad = t.pad(Insets::vh(20, 36), code_label);
        let code_box = t.add(Node::column(0).bg(PAPER).border(2, INK, 16), [code_pad]);
        children.push(code_box);
        children.push(t.gap(1, 18));
        let hint_str = super::moyue::text(
            "手机墨阅 App 扫码或电脑端输入配对码登录",
            "Scan with the Moyue app, or type the code on your computer",
        );
        let mut hp = Paragraph::plain(hint_str, s.font_sm().gray(INK_2), Align::Center);
        hp.style.max_lines = Some(3);
        children.push(t.text(hp));
        if let Some(message) = state.pair_message.as_deref() {
            children.push(t.gap(1, 10));
            let mut mp = Paragraph::plain(message, s.font_sm().bold().gray(INK), Align::Center);
            mp.style.max_lines = Some(3);
            children.push(t.text(mp));
        }
        children.push(t.gap(1, 28));

        let poll_btn = build_pill_btn(
            t,
            s,
            super::moyue::text("检查配对状态", "Check status"),
            action::PAIR_POLL,
            true,
            72,
        );
        let regen_btn = build_pill_btn(
            t,
            s,
            super::moyue::text("重新获取", "New code"),
            action::PAIR_START,
            false,
            72,
        );
        let cancel_btn = build_pill_btn(
            t,
            s,
            super::moyue::text("账号密码登录", "Email sign-in"),
            action::PAIR_CANCEL,
            false,
            72,
        );
        let actions = t.add(
            Node::row(16).cross(Cross::Center),
            [poll_btn, regen_btn, cancel_btn],
        );
        children.push(actions);

        let card_col = t.add(Node::column(8).cross(Cross::Center), children);
        let card_pad = t.pad(Insets::vh(36, 28), card_col);
        let card = t.add(Node::column(0).bg(CARD).border(0, 0, 24), [card_pad]);
        let body_center = t.align(0.5, 0.35, card);
        let body_pad = t.add(
            Node::new(Kind::Padding(Insets::new(
                24,
                home_margin(),
                24,
                home_margin(),
            )))
            .flex(1),
            [body_center],
        );
        return t.add(Node::column(0), [status_pad, header_pad, body_pad]);
    }

    let register_mode = state.moyue && state.register_mode;
    let inactive_h = if register_mode { 64 } else { 88 };
    let inactive_h_px = s.density.px(inactive_h);
    let inactive_font = if register_mode {
        s.font_sm().size
    } else {
        s.font_base().size
    };
    let label_style = if register_mode {
        s.font_xs().bold()
    } else {
        s.font_sm().bold()
    };
    let label_gap = if register_mode { 4 } else { 6 };
    let field_gap = if register_mode { 8 } else { 14 };
    let submit_gap = if register_mode { 10 } else { 18 };

    let mut form_items = Vec::new();

    if state.moyue {
        let mode_h = if register_mode { 48 } else { 56 };
        let login_tab = build_pill_btn(
            t,
            s,
            super::moyue::mode_login(),
            action::MODE_LOGIN,
            !state.register_mode,
            mode_h,
        );
        let register_tab = build_pill_btn(
            t,
            s,
            super::moyue::mode_register(),
            action::MODE_REGISTER,
            state.register_mode,
            mode_h,
        );
        let mode_row = t.add(
            Node::row(12).cross(Cross::Center),
            [login_tab, register_tab],
        );
        form_items.push(mode_row);
        form_items.push(t.gap(0, field_gap));
    }

    // Error message banner if present
    if let Some(err) = state.error_message.as_ref().or(state.lan_qr_error.as_ref()) {
        let err_icon = t.icon(Icon::SquareInfo, if register_mode { 28 } else { 36 }, INK);
        let err_label = t.label(
            err,
            if register_mode {
                s.font_xs().bold().gray(INK)
            } else {
                s.font_sm().bold().gray(INK)
            },
        );
        let banner_content = t.add(Node::row(12).cross(Cross::Center), [err_icon, err_label]);
        let banner = t.add(
            Node::new(Kind::Padding(Insets::vh(
                if register_mode { 6 } else { 10 },
                20,
            )))
            .bg(CARD)
            .border(2, INK, 16),
            [banner_content],
        );
        form_items.push(banner);
        form_items.push(t.gap(0, field_gap));
    }

    // Email row
    let email_label = t.label(tr(Msg::ReadestEmail), label_style.clone());
    let email_active = state.active_field == ReadestLoginField::Email;
    let email_box = if email_active {
        build_input_box(
            t,
            s,
            &state.keyboard.committed,
            &state.keyboard.pinyin,
            tr(Msg::ReadestEmailPlaceholder),
        )
    } else {
        t.add(
            Node::new(Kind::Custom(Box::new(InactiveInputBoxWidget {
                text: state.email.clone(),
                placeholder: tr(Msg::ReadestEmailPlaceholder).to_string(),
                secret: false,
                height_px: inactive_h_px,
                font_size: inactive_font,
            }))),
            [],
        )
    };
    let email_touch = t.add(
        Node::new(Kind::MinSize(Size::new(
            0,
            if email_active { 88 } else { inactive_h },
        )))
        .action(action::FOCUS_EMAIL)
        .feedback(Feedback::None),
        [email_box],
    );
    form_items.push(email_label);
    form_items.push(t.gap(0, label_gap));
    form_items.push(email_touch);
    form_items.push(t.gap(0, field_gap));

    // Password row
    let password_label = t.label(tr(Msg::ReadestPassword), label_style.clone());
    let password_active = state.active_field == ReadestLoginField::Password;
    let password_box = if password_active {
        build_input_box_secret(
            t,
            s,
            &state.keyboard.committed,
            &state.keyboard.pinyin,
            tr(Msg::ReadestPasswordPlaceholder),
            !state.show_password,
        )
    } else {
        t.add(
            Node::new(Kind::Custom(Box::new(InactiveInputBoxWidget {
                text: state.password.clone(),
                placeholder: tr(Msg::ReadestPasswordPlaceholder).to_string(),
                secret: !state.show_password,
                height_px: inactive_h_px,
                font_size: inactive_font,
            }))),
            [],
        )
    };
    let password_touch = t.add(
        Node::new(Kind::MinSize(Size::new(
            0,
            if password_active { 88 } else { inactive_h },
        )))
        .flex(1)
        .action(action::FOCUS_PASSWORD)
        .feedback(Feedback::None),
        [password_box],
    );
    let eye_icon = t.icon(
        if state.show_password {
            Icon::EyeOff
        } else {
            Icon::Eye
        },
        if register_mode { 36 } else { 44 },
        INK_2,
    );
    let eye_center = t.align(0.5, 0.5, eye_icon);
    let eye_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(80)),
            h: Some(if password_active { 88 } else { inactive_h_px }),
        })
        .in_pixels()
        .action(action::TOGGLE_SHOW_PASSWORD)
        .feedback(Feedback::Invert),
        [eye_center],
    );
    let password_touch = t.add(
        Node::row(s.density.px(8)).cross(Cross::Center),
        [password_touch, eye_btn],
    );
    form_items.push(password_label);
    form_items.push(t.gap(0, label_gap));
    form_items.push(password_touch);
    form_items.push(t.gap(0, if register_mode { field_gap } else { submit_gap }));

    if register_mode {
        let confirm_label = t.label(super::moyue::confirm_password(), label_style);
        let confirm_active = state.active_field == ReadestLoginField::ConfirmPassword;
        let confirm_box = if confirm_active {
            build_input_box_secret(
                t,
                s,
                &state.keyboard.committed,
                &state.keyboard.pinyin,
                super::moyue::confirm_password_placeholder(),
                !state.show_password,
            )
        } else {
            t.add(
                Node::new(Kind::Custom(Box::new(InactiveInputBoxWidget {
                    text: state.confirm_password.clone(),
                    placeholder: super::moyue::confirm_password_placeholder().to_string(),
                    secret: !state.show_password,
                    height_px: inactive_h_px,
                    font_size: inactive_font,
                }))),
                [],
            )
        };
        let confirm_touch = t.add(
            Node::new(Kind::MinSize(Size::new(
                0,
                if confirm_active { 88 } else { inactive_h },
            )))
            .action(action::FOCUS_CONFIRM_PASSWORD)
            .feedback(Feedback::None),
            [confirm_box],
        );
        form_items.push(confirm_label);
        form_items.push(t.gap(0, label_gap));
        form_items.push(confirm_touch);
        form_items.push(t.gap(0, submit_gap));
    }

    // Submit button ("登录" / "注册并登录")
    let btn_text = if register_mode {
        if state.is_logging_in {
            super::moyue::registering()
        } else {
            super::moyue::register_submit()
        }
    } else if state.is_logging_in {
        tr(Msg::ReadestLoggingIn)
    } else {
        tr(Msg::ReadestLoginBtn)
    };
    let btn_label = t.label(btn_text, s.font_base().bold().gray(PAPER));
    let btn_center = t.align(0.5, 0.5, btn_label);
    let submit_btn = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(if register_mode { 64 } else { 80 }),
        })
        .bg(INK)
        .border(0, INK, 20)
        .action(action::SUBMIT)
        .feedback(Feedback::Invert),
        [btn_center],
    );
    form_items.push(submit_btn);
    if !register_mode {
        form_items.push(t.gap(0, 10));
    }

    // Secondary entry: Moyue 8-char pairing code (in sign-in mode), or Readest server settings.
    if state.moyue {
        if !register_mode {
            let pair_btn = build_pill_btn(
                t,
                s,
                super::moyue::text("8 位配对码一键登录", "Sign in with 8-char pairing code"),
                action::PAIR_START,
                false,
                68,
            );
            form_items.push(pair_btn);
            form_items.push(t.gap(0, 8));
            let origin_label = t.label("me.chen-cn.top", s.font_xs().gray(INK_2));
            let origin_center = t.align(0.5, 0.5, origin_label);
            let origin_fixed = t.fixed(None, Some(32), Some(origin_center));
            form_items.push(origin_fixed);
        }
    } else {
        let settings_label = t.label(tr(Msg::ReadestServerSettings), s.font_link().gray(INK_2));
        let settings_center = t.align(0.5, 0.5, settings_label);
        let settings_link = t.add(
            Node::new(Kind::Fixed {
                w: None,
                h: Some(72),
            })
            .action(action::SETTINGS)
            .feedback(Feedback::Invert),
            [settings_center],
        );
        form_items.push(settings_link);
    }

    let form_col = t.add(Node::column(0), form_items);
    // flex(1) on the outer Padding ensures layout_flex always measures the
    // bottom keyboard (or QR panel) first so it can never be pushed to 0px.
    let form_pad = t.add(
        Node::new(Kind::Padding(Insets::new(
            12,
            home_margin(),
            12,
            home_margin(),
        )))
        .flex(1),
        [form_col],
    );

    // Bottom input area: either LAN QR panel or the e-ink soft keyboard.
    let bottom_panel = if let Some(url) = &state.lan_qr_url {
        let hint = Paragraph::plain(
            super::moyue::text(
                "手机与 Kindle 连同一 Wi-Fi，扫码输入邮箱和密码，提交后自动填入",
                "Scan with your phone on the same Wi-Fi to send email & password",
            ),
            s.font_xs().gray(INK_2),
            Align::Center,
        );
        let hint_node = t.text(hint);
        let qr_node = if let Some(img) = render_qr(url, 320) {
            let w = t.custom(LoginQrBox { image: img });
            let centered = t.align(0.5, 0.5, w);
            t.fixed(None, Some(340), Some(centered))
        } else {
            let fallback = t.label(url, s.font_xs().gray(INK));
            t.fixed(None, Some(60), Some(fallback))
        };
        let url_lbl = t.label(url, s.font_xs().bold().gray(INK));
        let url_aligned = t.align(0.5, 0.5, url_lbl);
        let url_fixed = t.fixed(None, Some(36), Some(url_aligned));
        let back_kb = build_pill_btn(
            t,
            s,
            super::moyue::text("切换回软键盘", "Back to keyboard"),
            action::TOGGLE_LAN_QR,
            false,
            64,
        );
        let qr_col = t.add(
            Node::column(10).cross(Cross::Center),
            [hint_node, qr_node, url_fixed, back_kb],
        );
        let qr_pad = t.pad(Insets::vh(18, home_margin()), qr_col);
        t.add(Node::column(0).bg(CARD), [qr_pad])
    } else {
        let kb_confirm = if register_mode {
            super::moyue::register_submit()
        } else {
            tr(Msg::ReadestLoginBtn)
        };
        build_keyboard(t, s, &state.keyboard, kb_confirm)
    };

    t.add(
        Node::column(0),
        [status_pad, header_pad, form_pad, bottom_panel],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_the_password() {
        let mut state = ReadestLoginState::new();
        state.email = "reader@example.com".into();
        state.password = "hunter2-secret".into();

        let debug = format!("{state:?}");
        assert!(
            !debug.contains("hunter2-secret"),
            "password leaked into Debug: {debug}"
        );
        assert!(debug.contains("[REDACTED]"));

        let outcome = ReadestLoginOutcome::Submit {
            email: "reader@example.com".into(),
            password: "hunter2-secret".into(),
        };
        let debug = format!("{outcome:?}");
        assert!(
            !debug.contains("hunter2-secret"),
            "password leaked into Debug: {debug}"
        );
        assert!(debug.contains("[REDACTED]"));
    }

    fn find_text(t: &Tree, id: NodeId, text: &str) -> bool {
        match &t.node(id).kind {
            Kind::Text { para, .. } => para.spans.iter().any(|span| span.text == text),
            _ => t.node(id).children.iter().any(|&c| find_text(t, c, text)),
        }
    }

    #[test]
    fn show_password_toggles() {
        let mut state = ReadestLoginState::new();
        assert!(!state.show_password);
        state.handle_action(action::TOGGLE_SHOW_PASSWORD);
        assert!(state.show_password);
        state.handle_action(action::TOGGLE_SHOW_PASSWORD);
        assert!(!state.show_password);
    }

    #[test]
    fn login_has_one_server_settings_entry() {
        let mut tree = Tree::new();
        let styles = Styles::new(FamilyId(0));
        let status = StatusLine {
            clock: "12:00",
            battery: None,
            charging: false,
        };
        build_readest_login_screen(&mut tree, &styles, &ReadestLoginState::new(), &status);

        let settings: Vec<NodeId> = (0..tree.len())
            .map(|i| NodeId(i as u32))
            .filter(|&id| tree.node(id).action == Some(action::SETTINGS))
            .collect();
        assert_eq!(settings.len(), 1, "one server settings entry");
        assert!(find_text(
            &tree,
            settings[0],
            tr(Msg::ReadestServerSettings)
        ));
        assert_eq!(
            ReadestLoginState::new().handle_action(action::SETTINGS),
            ReadestLoginOutcome::OpenSettings
        );
    }

    #[test]
    fn empty_fields_do_not_say_the_password_is_wrong() {
        let mut state = ReadestLoginState::new();
        state.email = "reader@example.com".into();
        state.keyboard.committed = state.email.clone();
        assert_eq!(
            state.handle_action(action::SUBMIT),
            ReadestLoginOutcome::Changed
        );
        assert_eq!(
            state.error_message.as_deref(),
            Some(tr(Msg::ReadestPasswordPlaceholder))
        );

        state.email.clear();
        state.password = "secret".into();
        state.keyboard.committed = String::new();
        state.active_field = ReadestLoginField::Email;
        assert_eq!(
            state.handle_action(action::SUBMIT),
            ReadestLoginOutcome::Changed
        );
        assert_eq!(
            state.error_message.as_deref(),
            Some(tr(Msg::ReadestEmailPlaceholder))
        );
    }

    #[test]
    fn moyue_and_readest_login_keep_soft_keyboard_visible_and_hittable() {
        let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
        let status = StatusLine {
            clock: "12:00",
            battery: Some(0.8),
            charging: false,
        };
        for moyue in [false, true] {
            for (w, h) in [(1264, 1680), (1072, 1448), (600, 800)] {
                let mut state = ReadestLoginState::new();
                state.moyue = moyue;
                let mut tree = Tree::new();
                let styles = Styles::new(FamilyId(0));
                let root = build_readest_login_screen(&mut tree, &styles, &state, &status);
                tree.set_root(root);
                tree.layout(Rect::new(0, 0, w, h), &mut text);

                // Keyboard 'q' key must have non-zero rect inside the screen.
                let q_action = kb_action::KEY_BASE + ('q' as u32);
                let q_node = (0..tree.len())
                    .map(|i| NodeId(i as u32))
                    .find(|&id| tree.node(id).action == Some(q_action))
                    .expect("soft keyboard key 'q' must be present");
                let r = tree.rect(q_node);
                assert!(
                    r.w > 0 && r.h > 0 && r.y >= 0 && r.y + r.h <= h,
                    "moyue={moyue} screen={w}x{h}: key 'q' rect out of bounds or zero-sized: {r:?}"
                );
            }
        }
    }

    #[test]
    fn the_pairing_link_carries_the_eight_character_code() {
        assert_eq!(
            super::super::moyue::pair_uri("2345-ABCD"),
            "moyue://pair?code=2345-ABCD"
        );
        let state = ReadestLoginState {
            pair_code: Some("2345-ABCD".into()),
            ..ReadestLoginState::new()
        };
        assert_eq!(
            super::super::moyue::pair_uri(state.pair_code.as_deref().unwrap()),
            "moyue://pair?code=2345-ABCD"
        );
    }

    /// FIX-KO2-CLOUD-QR-001 (#2): the pairing page carries a QR bitmap of the
    /// pairing link, big enough to scan and full of black and white modules.
    #[test]
    fn the_pairing_page_draws_a_scannable_qr_and_the_big_code() {
        let mut state = ReadestLoginState::new();
        state.moyue = true;
        state.pair_mode = true;
        state.pair_code = Some("2345-ABCD".into());
        let mut tree = Tree::new();
        let styles = Styles::new(FamilyId(0));
        let status = StatusLine {
            clock: "12:00",
            battery: Some(0.8),
            charging: false,
        };
        let root = build_readest_login_screen(&mut tree, &styles, &state, &status);
        tree.set_root(root);

        // One QR square, and only one.
        let squares: Vec<NodeId> = (0..tree.len())
            .map(|i| NodeId(i as u32))
            .filter(|&id| tree.widget::<LoginQrBox>(id).is_some())
            .collect();
        assert_eq!(squares.len(), 1, "one QR square on the pairing page");
        let image = &tree.widget::<LoginQrBox>(squares[0]).unwrap().image;
        assert_eq!(image.width, image.height, "a QR code is square");
        assert!(
            (200..=420).contains(&image.width),
            "the code is {} px, too small to scan or too big for the page",
            image.width
        );
        assert_eq!(
            image.pixels.len(),
            image.width as usize * image.height as usize
        );
        let dark = image.pixels.iter().filter(|&&p| p < 128).count();
        let total = image.pixels.len();
        assert!(dark > 0, "the bitmap is blank");
        let share = dark * 100 / total;
        assert!(
            (20..=70).contains(&share),
            "{share}% of the bitmap is dark: not a QR code"
        );

        // The 8-char code and the hint sit under the code, not behind it.
        assert!(find_text(&tree, root, "2345-ABCD"));
        assert!(find_text(
            &tree,
            root,
            super::super::moyue::text(
                "手机墨阅 App 扫码或电脑端输入配对码登录",
                "Scan with the Moyue app, or type the code on your computer",
            )
        ));
        assert_eq!(
            super::super::moyue::pair_uri("2345-ABCD"),
            "moyue://pair?code=2345-ABCD"
        );
    }

    /// The pairing page on a Kindle Oasis 2 keeps its QR, its code and its
    /// three buttons on the screen.
    #[test]
    fn the_pairing_page_fits_the_oasis_2_screen() {
        let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
        let mut state = ReadestLoginState::new();
        state.moyue = true;
        state.pair_mode = true;
        state.pair_code = Some("2345-ABCD".into());
        let mut tree = Tree::new();
        let styles = Styles::new(FamilyId(0));
        let status = StatusLine {
            clock: "12:00",
            battery: Some(0.8),
            charging: false,
        };
        let root = build_readest_login_screen(&mut tree, &styles, &state, &status);
        tree.set_root(root);
        tree.layout(crate::geom::Rect::new(0, 0, 1264, 1680), &mut text);
        for id in (0..tree.len()).map(|i| NodeId(i as u32)) {
            let Some(action) = tree.node(id).action else {
                continue;
            };
            if !matches!(
                action,
                action::PAIR_POLL | action::PAIR_START | action::PAIR_CANCEL
            ) {
                continue;
            }
            let r = tree.rect(id);
            assert!(
                r.w > 0 && r.h > 0 && r.y >= 0 && r.bottom() <= 1680,
                "pairing button {action} is off the screen: {r:?}"
            );
        }
        let squares: Vec<NodeId> = (0..tree.len())
            .map(|i| NodeId(i as u32))
            .filter(|&id| tree.widget::<LoginQrBox>(id).is_some())
            .collect();
        let r = tree.rect(squares[0]);
        assert!(r.w > 0 && r.h > 0 && r.bottom() <= 1680, "{r:?}");
    }

    #[test]
    fn moyue_login_pairing_mode_and_focus_actions() {
        let mut state = ReadestLoginState::new();
        state.moyue = true;
        state.lan_qr_url = Some("http://192.168.1.2:8088/?token=abc".into());
        assert_eq!(
            state.handle_action(action::FOCUS_PASSWORD),
            ReadestLoginOutcome::Changed
        );
        assert_eq!(state.active_field, ReadestLoginField::Password);
        assert!(state.lan_qr_url.is_none());
        assert_eq!(
            state.handle_action(action::PAIR_START),
            ReadestLoginOutcome::PairStart
        );
        assert_eq!(
            state.handle_action(action::PAIR_POLL),
            ReadestLoginOutcome::PairPoll
        );
        assert_eq!(
            state.handle_action(action::PAIR_CANCEL),
            ReadestLoginOutcome::PairCancel
        );
    }
}
