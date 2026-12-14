// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dedicated large-model translation settings screen (DICT-002): the
//! supplier preset, the address and key of the reader's own
//! OpenAI-compatible service, the model and the target language, with
//! inline on-screen keyboard editing and the phone's QR form.
//!
//! The screen is the template of `tts_settings.rs`: the same value cards,
//! the same inline keyboard editor and the same QR panel, so the two
//! configuration pages behave alike.

use super::library::{status_line, StatusLine};
use super::segmented;
use super::weread_login::render_qr;
use crate::geom::{Insets, Rect, Size, MIN_TARGET};
use crate::icons::Icon;
use crate::keyboard::{
    action as kb_action, build_input_box_secret, build_keyboard, to_simplified_str, InputMode,
    KeyboardState,
};
use crate::status::LoadingNodes;
use crate::text::{Align, Paragraph, TextEngine};
use crate::theme::{home_margin, Styles, CARD, INK, INK_MID, PAPER, RULE};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};
use crate::widgets::{GrayImage, Toggle};
use aristotle_i18n::{tr, Msg};

pub mod action {
    use crate::tree::ActionId;
    /// Back to the dictionary manager.
    pub const BACK: ActionId = 1;
    /// Turn the reader's own translation service on or off.
    pub const TOGGLE_ENABLED: ActionId = 2;
    /// `PROVIDER_BASE + i` picks preset `0..=3`: 0 = 硅基流动, 1 = DeepSeek,
    /// 2 = OpenAI, 3 = the reader's own service.
    pub const PROVIDER_BASE: ActionId = 10;
    /// `TARGET_BASE + i` picks the target language: 0 = 自动, 1 = 简体中文,
    /// 2 = English.
    pub const TARGET_BASE: ActionId = 20;
    pub const EDIT_ENDPOINT: ActionId = 30;
    pub const EDIT_API_KEY: ActionId = 31;
    pub const EDIT_MODEL: ActionId = 32;
    pub const FIELD_SAVE: ActionId = 40;
    pub const FIELD_CANCEL: ActionId = 41;
    /// Open the LAN QR panel that takes the whole configuration.
    pub const SCAN_QR: ActionId = 50;
    /// Close the LAN QR panel.
    pub const QR_CLOSE: ActionId = 51;
}

/// The number of supplier presets, the cells of the first segmented
/// control.
pub const PROVIDER_COUNT: usize = 4;
/// The number of target languages, the cells of the second one.
pub const TARGET_COUNT: usize = 3;

/// The stored `target` value of a choice index.
pub fn target_value(index: usize) -> &'static str {
    match index {
        1 => "zh-Hans",
        2 => "en",
        _ => "auto",
    }
}

/// The choice index of a stored `target` value; anything unknown is
/// "auto", which lets the text decide.
pub fn target_index(target: &str) -> usize {
    match target.trim() {
        "zh-Hans" => 1,
        "en" => 2,
        _ => 0,
    }
}

/// The localized name of a supplier preset.
pub fn provider_label(index: usize) -> &'static str {
    match index.min(PROVIDER_COUNT - 1) {
        0 => tr(Msg::TranslateLlmPresetSiliconflow),
        1 => tr(Msg::TranslateLlmPresetDeepseek),
        2 => tr(Msg::TranslateLlmPresetOpenai),
        _ => tr(Msg::TranslateLlmPresetCustom),
    }
}

/// Which configuration value is open in the inline keyboard editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditField {
    Endpoint,
    ApiKey,
    Model,
}

impl EditField {
    /// The title of the editor.
    pub fn title(self) -> String {
        match self {
            EditField::Endpoint => tr(Msg::TranslateLlmEditEndpoint),
            EditField::ApiKey => tr(Msg::TranslateLlmEditApiKey),
            EditField::Model => tr(Msg::TranslateLlmEditModel),
        }
        .to_string()
    }

    /// Whether the value is masked while it is typed.
    pub fn is_secret(self) -> bool {
        matches!(self, EditField::ApiKey)
    }
}

/// Inline keyboard editor state for a single translation setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldEditor {
    pub field: EditField,
    pub keyboard: KeyboardState,
}

impl FieldEditor {
    pub fn new(field: EditField, initial: &str) -> Self {
        let mut keyboard = KeyboardState::new();
        keyboard.set_mode(InputMode::English);
        keyboard.committed = initial.to_string();
        Self { field, keyboard }
    }

    /// The value the editor would save.
    pub fn value(&self) -> String {
        let mut out = self.keyboard.committed.clone();
        if !self.keyboard.pinyin.is_empty() {
            if self.keyboard.mode == InputMode::Chinese {
                out.push_str(&to_simplified_str(&self.keyboard.pinyin));
            } else {
                out.push_str(&self.keyboard.pinyin);
            }
        }
        out.trim().to_string()
    }

    /// Process a keyboard action. Returns `true` if the editor changed.
    pub fn handle_keyboard(&mut self, id: ActionId) -> bool {
        match id {
            kb_action::CAND_PREV => {
                self.keyboard.prev_cand_page();
                true
            }
            kb_action::CAND_NEXT => {
                self.keyboard.next_cand_page();
                true
            }
            id if (kb_action::CAND_BASE..kb_action::CAND_BASE + 10).contains(&id) => self
                .keyboard
                .pick_candidate((id - kb_action::CAND_BASE) as usize),
            kb_action::MODE_ZH => {
                self.keyboard.set_mode(InputMode::Chinese);
                true
            }
            kb_action::MODE_EN => {
                self.keyboard.set_mode(InputMode::English);
                true
            }
            kb_action::SCHEME_FULL
            | kb_action::SCHEME_XIAOHE
            | kb_action::SCHEME_ZIRANMA
            | kb_action::SCHEME_CYCLE => crate::keyboard::handle_action(&mut self.keyboard, id),
            kb_action::TOGGLE_PAGE => {
                self.keyboard.toggle_page();
                true
            }
            kb_action::SHIFT => {
                self.keyboard.press_shift();
                true
            }
            kb_action::SPACE => {
                self.keyboard.press_space();
                true
            }
            kb_action::DELETE => {
                self.keyboard.press_delete();
                true
            }
            id if (kb_action::KEY_BASE..kb_action::KEY_BASE + 0x1000).contains(&id) => {
                if let Some(ch) = char::from_u32(id - kb_action::KEY_BASE) {
                    self.keyboard.press_key(ch);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

/// View model for the large-model translation settings screen.
pub struct TranslateSettingsView<'a> {
    pub screen: Size,
    pub status: StatusLine<'a>,
    /// Whether the reader's own service answers instead of the free ones.
    pub enabled: bool,
    /// The selected supplier preset (`0..=3`).
    pub provider_index: usize,
    /// The selected target language (`0` = 自动, `1` = 简体中文, `2` = English).
    pub target_index: usize,
    pub endpoint: &'a str,
    /// The mask of the key, never the key itself.
    pub api_key_summary: &'a str,
    pub model: &'a str,
    pub message: Option<&'a str>,
    pub editor: Option<&'a FieldEditor>,
    /// When `Some(url)`, the LAN QR panel is shown.
    pub qr_url: Option<&'a str>,
}

/// Node handles returned after building the screen.
#[derive(Clone, Copy, Debug)]
pub struct TranslateSettingsUi {
    pub loading: LoadingNodes,
}

impl TranslateSettingsUi {
    pub fn build(
        _text: &mut TextEngine,
        s: &Styles,
        v: &TranslateSettingsView<'_>,
    ) -> (Tree, TranslateSettingsUi) {
        let mut t = Tree::new();
        let m = home_margin();
        let bar = status_line(&mut t, s, &v.status);
        let status = t.pad(Insets::new(0, m, 0, m), bar.root);

        // Header: back button + title.
        let back_ic = t.icon(Icon::ChevronLeft, 28, INK);
        let back_lbl = t.label(tr(Msg::CommonBack), s.font_xs().gray(INK));
        let back_g = t.gap(8, 1);
        let back_row = t.add(
            Node::row(0).cross(Cross::Center),
            [back_ic, back_g, back_lbl],
        );
        let back_pad = t.pad(Insets::vh(0, 14), back_row);
        let back_btn = t.add(
            Node::new(Kind::MinSize(Size::new(MIN_TARGET, MIN_TARGET)))
                .action(action::BACK)
                .feedback(Feedback::Invert),
            [back_pad],
        );
        let title_lbl = t.label(tr(Msg::TranslateLlmTitle), s.font_lg().bold().gray(INK));
        let title_align = t.align(0.5, 0.5, title_lbl);
        let title_col = t.add(Node::column(0).flex(1), [title_align]);
        let right_spacer = t.gap(MIN_TARGET, 1);
        let header_row = t.add(
            Node::row(0).cross(Cross::Center),
            [back_btn, title_col, right_spacer],
        );
        let header_fixed = t.fixed(None, Some(MIN_TARGET), Some(header_row));
        let header_pad = t.pad(Insets::vh(4, m), header_fixed);
        let header_rule = t.rule(1, RULE);

        let body = if let Some(url) = v.qr_url {
            build_qr_body(&mut t, s, url, m, v.screen.h)
        } else if let Some(ed) = v.editor {
            build_editor_body(&mut t, s, ed, m)
        } else {
            build_main_body(&mut t, s, v, m)
        };

        let root = t.add(
            Node::column(0).bg(PAPER),
            [status, header_pad, header_rule, body],
        );
        t.set_root(root);
        (
            t,
            TranslateSettingsUi {
                loading: bar.loading,
            },
        )
    }
}

fn build_main_body(t: &mut Tree, s: &Styles, v: &TranslateSettingsView<'_>, m: i32) -> NodeId {
    let mut children: Vec<NodeId> = Vec::new();

    if let Some(msg) = v.message {
        let p = Paragraph::plain(msg.to_string(), s.font_xs().gray(INK_MID), Align::Left);
        let msg_node = t.text(p);
        let msg_pad = t.pad(Insets::vh(8, 16), msg_node);
        let msg_card = t.add(Node::column(0).bg(CARD).border(1, RULE, 12), [msg_pad]);
        children.push(msg_card);
        children.push(t.gap(0, 12));
    }

    // The switch: the reader's own service, or the free ones.
    children.push(toggle_row(
        t,
        s,
        tr(Msg::TranslateLlmEnableLabel),
        tr(Msg::TranslateLlmEnableHint),
        v.enabled,
        action::TOGGLE_ENABLED,
    ));
    children.push(t.gap(0, 18));

    // The supplier preset.
    children.push(t.label(
        tr(Msg::TranslateLlmProviderLabel),
        s.font_sm().bold().gray(INK),
    ));
    children.push(t.gap(0, 10));
    let provider_cells: Vec<NodeId> = (0..PROVIDER_COUNT)
        .map(|i| t.label(provider_label(i), s.font_xs().gray(INK)))
        .collect();
    children.push(segmented(
        t,
        provider_cells,
        v.provider_index.min(PROVIDER_COUNT - 1),
        action::PROVIDER_BASE,
    ));
    children.push(t.gap(0, 16));

    // The language it translates into.
    children.push(t.label(
        tr(Msg::TranslateLlmTargetLabel),
        s.font_sm().bold().gray(INK),
    ));
    children.push(t.gap(0, 10));
    let target_cells: Vec<NodeId> = [
        Msg::TranslateLlmTargetAuto,
        Msg::TranslateLlmTargetZh,
        Msg::TranslateLlmTargetEn,
    ]
    .iter()
    .map(|msg| t.label(tr(*msg), s.font_xs().gray(INK)))
    .collect();
    children.push(segmented(
        t,
        target_cells,
        v.target_index.min(TARGET_COUNT - 1),
        action::TARGET_BASE,
    ));
    children.push(t.gap(0, 20));

    // The service itself.
    children.push(field_row(
        t,
        s,
        tr(Msg::TranslateLlmEndpointLabel),
        short_middle(v.endpoint, 34),
        action::EDIT_ENDPOINT,
    ));
    children.push(t.gap(0, 10));
    children.push(field_row(
        t,
        s,
        tr(Msg::TranslateLlmApiKeyLabel),
        v.api_key_summary.to_string(),
        action::EDIT_API_KEY,
    ));
    children.push(t.gap(0, 10));
    children.push(field_row(
        t,
        s,
        tr(Msg::TranslateLlmModelLabel),
        short_middle(v.model, 32),
        action::EDIT_MODEL,
    ));
    children.push(t.gap(0, 16));

    // The phone fills all of it in one go.
    children.push(pill_btn(
        t,
        s,
        tr(Msg::TranslateLlmScanQr),
        action::SCAN_QR,
        true,
        false,
    ));

    if !v.enabled {
        children.push(t.gap(0, 14));
        let mut hint = Paragraph::plain(
            tr(Msg::TranslateLlmDisabledHint),
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Left,
        );
        hint.style.max_lines = Some(3);
        children.push(t.text(hint));
    }

    let col = t.add(Node::column(0), children);
    let padded = t.pad(Insets::vh(16, m), col);
    t.add(Node::column(0).flex(1), [padded])
}

fn build_editor_body(t: &mut Tree, s: &Styles, ed: &FieldEditor, m: i32) -> NodeId {
    let title = t.label(&ed.field.title(), s.font_base().bold().gray(INK));
    let placeholder = if ed.field.is_secret() {
        tr(Msg::TranslateLlmEditorPlaceholderSecret)
    } else {
        tr(Msg::TranslateLlmEditorPlaceholderValue)
    };
    let input_box = build_input_box_secret(
        t,
        s,
        &ed.keyboard.committed,
        &ed.keyboard.pinyin,
        placeholder,
        ed.field.is_secret(),
    );

    let cancel_btn = pill_btn(
        t,
        s,
        tr(Msg::CommonCancel),
        action::FIELD_CANCEL,
        false,
        true,
    );
    let save_btn = pill_btn(
        t,
        s,
        tr(Msg::TranslateLlmSave),
        action::FIELD_SAVE,
        true,
        true,
    );
    let btn_gap = t.gap(12, 1);
    let btn_row = t.add(
        Node::row(0).cross(Cross::Center),
        [cancel_btn, btn_gap, save_btn],
    );

    let g1 = t.gap(0, 12);
    let g2 = t.gap(0, 14);
    let col = t.add(Node::column(0), [title, g1, input_box, g2, btn_row]);
    let pad = t.pad(Insets::vh(14, m), col);
    // The keyboard is the shared one: it is 1012 reference pixels wide and
    // takes the whole screen, so it must not sit inside the side margin
    // (a 600 x 800 panel would squeeze its last key to nothing).
    let kb = build_keyboard(t, s, &ed.keyboard, tr(Msg::TranslateLlmSave));
    let g3 = t.gap(0, 14);
    let spacer = t.spacer(1);
    t.add(Node::column(0).flex(1), [pad, spacer, g3, kb])
}

struct QrBox {
    image: GrayImage,
}

impl Widget for QrBox {
    fn measure(&mut self, c: Constraints, _text: &mut TextEngine) -> Size {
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

fn build_qr_body(t: &mut Tree, s: &Styles, url: &str, m: i32, screen_height: i32) -> NodeId {
    let h_lbl = t.label(tr(Msg::TranslateLlmQrTitle), s.font_base().bold().gray(INK));
    let mut hint_par = Paragraph::plain(
        tr(Msg::TranslateLlmQrHint),
        s.font_xs().gray(INK_MID).line_height(1.3),
        Align::Left,
    );
    hint_par.style.max_lines = Some(4);
    let hint_node = t.text(hint_par);

    // A 167 DPI panel has a third fewer pixels: a smaller code leaves the
    // hint and the close button on the screen.
    let target = if s.density.dpi() <= 200 { 300 } else { 420 };
    let qr_card = if let Some(img) = render_qr(url, target.min(screen_height * 3 / 8)) {
        let side = img.width as i32;
        let w = t.custom(QrBox { image: img });
        let centered = t.align(0.5, 0.5, w);
        let fixed = t.fixed_pixels(None, Some(side + 28), Some(centered));
        t.add(Node::column(0).bg(PAPER).border(2, INK, 18), [fixed])
    } else {
        let err = t.label(tr(Msg::TranslateLlmQrFailed), s.font_xs().gray(INK_MID));
        t.pad(Insets::vh(24, 16), err)
    };

    // The QR carries the pairing token. Show only the base address below it.
    let address = url.split('?').next().unwrap_or(url);
    let url_lbl = t.label(address, s.font_sm().bold().gray(INK));
    let url_center = t.align(0.5, 0.5, url_lbl);
    let url_fixed = t.fixed(None, Some(52), Some(url_center));

    let close_btn = pill_btn(
        t,
        s,
        tr(Msg::TranslateLlmQrClose),
        action::QR_CLOSE,
        false,
        false,
    );
    let close_row = t.add(Node::row(0), [close_btn]);

    let col = t.add(
        Node::column(14),
        [h_lbl, hint_node, qr_card, url_fixed, close_row],
    );
    let pad = t.pad(Insets::vh(18, m), col);
    t.add(Node::column(0).flex(1), [pad])
}

fn field_row(t: &mut Tree, s: &Styles, label: &str, value: String, act: ActionId) -> NodeId {
    let l = t.label(label, s.font_sm().bold().gray(INK));
    let l_col = t.add(Node::column(0).flex(1), [l]);
    let v = t.label(&value, s.font_xs().gray(INK_MID));
    let g = t.gap(10, 1);
    let chev = t.icon(Icon::ChevronRight, 24, INK_MID);
    let row = t.add(Node::row(0).cross(Cross::Center), [l_col, v, g, chev]);
    // The padding fills the 9 mm target, so the whole card is one tap.
    let pad = t.pad(Insets::vh(28, 18), row);
    let card = t.add(Node::column(0).bg(CARD).border(1, RULE, 14), [pad]);
    t.add(
        Node::new(Kind::MinSize(Size::new(0, MIN_TARGET)))
            .action(act)
            .feedback(Feedback::Invert),
        [card],
    )
}

fn toggle_row(t: &mut Tree, s: &Styles, title: &str, sub: &str, on: bool, act: ActionId) -> NodeId {
    let t_lbl = t.label(title, s.font_sm().bold().gray(INK));
    let s_lbl = t.label(sub, s.font_xs().gray(INK_MID));
    let text_col = t.add(Node::column(4).flex(1), [t_lbl, s_lbl]);
    let toggle = t.custom(Toggle { on });
    let row = t.add(Node::row(12).cross(Cross::Center), [text_col, toggle]);
    let pad = t.pad(Insets::vh(12, 18), row);
    t.add(
        Node::column(0)
            .bg(CARD)
            .border(1, RULE, 14)
            .action(act)
            .feedback(Feedback::Invert),
        [pad],
    )
}

fn pill_btn(
    t: &mut Tree,
    s: &Styles,
    text: &str,
    act: ActionId,
    filled: bool,
    grow: bool,
) -> NodeId {
    let l = t.label(
        text,
        s.font_sm().bold().gray(if filled { PAPER } else { INK }),
    );
    let c = t.align(0.5, 0.5, l);
    let mut node = Node::new(Kind::Fixed {
        w: None,
        h: Some(MIN_TARGET),
    })
    .border(2, INK, 14)
    .action(act)
    .feedback(Feedback::Invert);
    if grow {
        // In a row the buttons share the width; in a column a flex child
        // would also eat the remaining height (the 400 px black slab the
        // audit caught).
        node = node.flex(1);
    }
    node = if filled { node.bg(INK) } else { node.bg(PAPER) };
    t.add(node, [c])
}

fn short_middle(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 6 {
        return s.to_string();
    }
    let head = max_chars / 2;
    let tail = max_chars - head - 1;
    let mut out = String::new();
    for c in &chars[..head] {
        out.push(*c);
    }
    out.push('…');
    for c in &chars[chars.len() - tail..] {
        out.push(*c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Rect, SCREEN_HEIGHT, SCREEN_WIDTH};

    fn view<'a>(editor: Option<&'a FieldEditor>) -> TranslateSettingsView<'a> {
        TranslateSettingsView {
            screen: Size::new(SCREEN_WIDTH, SCREEN_HEIGHT),
            status: StatusLine {
                clock: "14:40",
                battery: Some(0.9),
                charging: false,
            },
            enabled: true,
            provider_index: 1,
            target_index: 1,
            endpoint: "https://api.deepseek.com/v1/chat/completions",
            api_key_summary: "已设置 (sk-…)",
            model: "deepseek-chat",
            message: Some("配置已保存"),
            editor,
            qr_url: None,
        }
    }

    fn paint(tree: &mut Tree, text: &mut TextEngine) -> usize {
        tree.layout(Rect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT), text);
        let mut canvas = crate::canvas::Canvas::new(SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        let mut painter =
            crate::canvas::Painter::new(&mut canvas, Rect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT));
        tree.paint(&mut painter, text);
        canvas.pixels.iter().filter(|&&p| p < 250).count()
    }

    #[test]
    fn translate_settings_builds_cleanly() {
        let mut text = TextEngine::new(crate::text::Fonts::embedded());
        let styles = Styles::new(crate::text::FamilyId(0));
        let (mut tree, _) = TranslateSettingsUi::build(&mut text, &styles, &view(None));
        let non_white = paint(&mut tree, &mut text);
        assert!(
            non_white > 100_000,
            "translate_settings rendered blank or collapsed: non_white={non_white}"
        );
    }

    #[test]
    fn the_editor_and_the_qr_panel_build_cleanly() {
        let styles = Styles::new(crate::text::FamilyId(0));
        let editor = FieldEditor::new(EditField::Model, "deepseek-chat");
        let mut text = TextEngine::new(crate::text::Fonts::embedded());
        let (mut tree, _) = TranslateSettingsUi::build(&mut text, &styles, &view(Some(&editor)));
        assert!(
            paint(&mut tree, &mut text) > 50_000,
            "the editor is not blank"
        );

        let mut qr = view(None);
        qr.qr_url = Some("http://192.168.1.7:8088");
        let (mut tree, _) = TranslateSettingsUi::build(&mut text, &styles, &qr);
        assert!(
            paint(&mut tree, &mut text) > 20_000,
            "the QR panel is not blank"
        );
    }

    #[test]
    fn the_target_language_round_trips_through_its_index() {
        for (index, value) in [(0, "auto"), (1, "zh-Hans"), (2, "en")] {
            assert_eq!(target_value(index), value);
            assert_eq!(target_index(value), index);
        }
        assert_eq!(target_value(9), "auto", "an unknown index is automatic");
        assert_eq!(target_index("pl"), 0, "an unknown value is automatic");
        assert_eq!(target_index(""), 0);
    }

    #[test]
    fn the_supplier_names_cover_every_preset() {
        for i in 0..PROVIDER_COUNT {
            assert!(!provider_label(i).is_empty(), "preset {i} has no name");
        }
        assert_eq!(provider_label(9), provider_label(PROVIDER_COUNT - 1));
    }
}
