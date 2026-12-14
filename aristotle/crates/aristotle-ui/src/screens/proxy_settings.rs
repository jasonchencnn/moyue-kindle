// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dedicated Network Proxy & Custom Z-Library Entry settings screen.
//!
//! Lets the reader toggle custom HTTP / SOCKS5 proxy, edit the proxy address
//! via the on-screen keyboard, switch between `ExternalOnly` and `All` scope,
//! optionally override the Z-Library entry URL, and run a non-blocking
//! connectivity test.

use super::library::{status_line, StatusLine};
use crate::geom::{Insets, Size, MIN_TARGET};
use crate::icons::Icon;
use crate::keyboard::{
    action as kb_action, build_input_box_secret, build_keyboard, to_simplified_str, InputMode,
    KeyboardState,
};
use crate::status::LoadingNodes;
use crate::text::{Align, Paragraph, TextEngine};
use crate::theme::{home_margin, Styles, CARD, INK, INK_MID, PAPER, RULE};
use crate::tree::{ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};
use crate::widgets::Toggle;
use aristotle_i18n::{tr, Msg};

pub mod action {
    use crate::tree::ActionId;
    /// Back to the Settings screen.
    pub const BACK: ActionId = 1;
    /// Toggle custom proxy on/off.
    pub const TOGGLE_ENABLED: ActionId = 2;
    /// Open keyboard editor for the proxy URL.
    pub const EDIT_PROXY_URL: ActionId = 3;
    /// Cycle proxy scope between ExternalOnly and All.
    pub const TOGGLE_SCOPE: ActionId = 4;
    /// Open keyboard editor for the optional Z-Library custom entry URL.
    pub const EDIT_ZLIB_ENTRY: ActionId = 5;
    /// Trigger background proxy connectivity probe.
    pub const TEST_PROXY: ActionId = 6;
    /// Save the active inline editor field.
    pub const FIELD_SAVE: ActionId = 40;
    /// Cancel the active inline editor field.
    pub const FIELD_CANCEL: ActionId = 41;
}

/// Fixed compact button height in reference pixels (matches `ota.rs` / `settings.rs`).
const BTN_H: i32 = 74;

/// Which configuration field is currently open in the inline keyboard editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditField {
    ProxyUrl,
    ZlibEntry,
}

impl EditField {
    /// Localized title for the inline editor.
    pub fn title(self) -> &'static str {
        match self {
            EditField::ProxyUrl => tr(Msg::ProxySettingsEditProxyTitle),
            EditField::ZlibEntry => tr(Msg::ProxySettingsEditZlibTitle),
        }
    }

    /// Localized placeholder for the inline editor input box.
    pub fn placeholder(self) -> &'static str {
        match self {
            EditField::ProxyUrl => tr(Msg::ProxySettingsEditProxyPlaceholder),
            EditField::ZlibEntry => tr(Msg::ProxySettingsEditZlibPlaceholder),
        }
    }
}

/// Inline keyboard editor state for a single proxy/entry field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldEditor {
    pub field: EditField,
    pub keyboard: KeyboardState,
    pub error: Option<String>,
}

impl FieldEditor {
    pub fn new(field: EditField, initial: &str) -> Self {
        let mut keyboard = KeyboardState::new();
        keyboard.set_mode(InputMode::English);
        keyboard.committed = initial.to_string();
        Self {
            field,
            keyboard,
            error: None,
        }
    }

    /// The trimmed value the editor would save.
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
        let changed = match id {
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
        };
        if changed {
            self.error = None;
        }
        changed
    }
}

/// View model for the Network Proxy settings screen.
pub struct ProxySettingsView<'a> {
    pub screen: Size,
    pub status: StatusLine<'a>,
    pub enabled: bool,
    pub proxy_url: &'a str,
    pub scope_all: bool,
    pub zlib_entry: &'a str,
    pub testing: bool,
    pub test_status: Option<&'a str>,
    pub message: Option<&'a str>,
    pub editor: Option<&'a FieldEditor>,
}

/// Node handles returned after building the screen.
#[derive(Clone, Copy, Debug)]
pub struct ProxySettingsUi {
    pub loading: LoadingNodes,
    pub test_button: NodeId,
}

impl ProxySettingsUi {
    pub fn build(
        _text: &mut TextEngine,
        s: &Styles,
        v: &ProxySettingsView<'_>,
    ) -> (Tree, ProxySettingsUi) {
        let mut t = Tree::new();
        let m = home_margin();
        let bar = status_line(&mut t, s, &v.status);
        let status = t.pad(Insets::new(0, m, 0, m), bar.root);

        // Header: back button + centered title.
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
        let title_lbl = t.label(tr(Msg::ProxySettingsTitle), s.font_lg().bold().gray(INK));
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

        let (body, test_button) = if let Some(ed) = v.editor {
            (build_editor_body(&mut t, s, ed, m), NodeId(0))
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
            ProxySettingsUi {
                loading: bar.loading,
                test_button,
            },
        )
    }
}

fn build_main_body(
    t: &mut Tree,
    s: &Styles,
    v: &ProxySettingsView<'_>,
    m: i32,
) -> (NodeId, NodeId) {
    let mut children: Vec<NodeId> = Vec::new();

    if let Some(msg) = v.message {
        let p = Paragraph::plain(
            msg.to_string(),
            s.font_xs().gray(INK).line_height(1.3),
            Align::Left,
        );
        let msg_node = t.text(p);
        let msg_pad = t.pad(Insets::vh(10, 16), msg_node);
        let msg_card = t.add(Node::column(0).bg(CARD).border(1, RULE, 12), [msg_pad]);
        children.push(msg_card);
        children.push(t.gap(0, 14));
    }

    // Row 1: Enable custom proxy toggle.
    let enable_state = if v.enabled {
        tr(Msg::ProxySettingsEnableOn)
    } else {
        tr(Msg::ProxySettingsEnableOff)
    };
    children.push(toggle_row(
        t,
        s,
        tr(Msg::ProxySettingsEnableLabel),
        enable_state,
        v.enabled,
        action::TOGGLE_ENABLED,
    ));
    children.push(t.gap(0, 12));

    // Row 2: Proxy URL.
    let url_display = if v.proxy_url.trim().is_empty() {
        tr(Msg::ProxySettingsUrlPlaceholder).to_string()
    } else {
        short_middle(v.proxy_url.trim(), 30)
    };
    children.push(field_row(
        t,
        s,
        tr(Msg::ProxySettingsUrlLabel),
        url_display,
        action::EDIT_PROXY_URL,
    ));
    children.push(t.gap(0, 12));

    // Row 3: Proxy scope.
    let scope_display = if v.scope_all {
        tr(Msg::ProxySettingsScopeAll)
    } else {
        tr(Msg::ProxySettingsScopeExternal)
    };
    children.push(field_row(
        t,
        s,
        tr(Msg::ProxySettingsScopeLabel),
        scope_display.to_string(),
        action::TOGGLE_SCOPE,
    ));
    children.push(t.gap(0, 12));

    // Row 4: Z-Library custom entry (optional).
    let zlib_display = if v.zlib_entry.trim().is_empty() {
        tr(Msg::ProxySettingsZlibEntryDefault).to_string()
    } else {
        short_middle(v.zlib_entry.trim(), 28)
    };
    children.push(field_row(
        t,
        s,
        tr(Msg::ProxySettingsZlibEntryLabel),
        zlib_display,
        action::EDIT_ZLIB_ENTRY,
    ));
    children.push(t.gap(0, 20));

    // Action Row: Test Proxy Connectivity button (fixed height, never stretched).
    let btn_label = if v.testing {
        tr(Msg::ProxySettingsTesting)
    } else {
        tr(Msg::ProxySettingsTestBtn)
    };
    let test_btn = compact_button(t, s, btn_label, action::TEST_PROXY, !v.testing, false);
    children.push(test_btn);

    if let Some(status) = v.test_status {
        children.push(t.gap(0, 10));
        let mut p = Paragraph::plain(
            status.to_string(),
            s.font_xs().gray(INK_MID).line_height(1.3),
            Align::Left,
        );
        p.style.max_lines = Some(3);
        children.push(t.text(p));
    }

    children.push(t.gap(0, 20));
    let mut tip = Paragraph::plain(
        tr(Msg::ProxySettingsTip),
        s.font_xs().gray(INK_MID).line_height(1.35),
        Align::Left,
    );
    tip.style.max_lines = Some(3);
    children.push(t.text(tip));

    let col = t.add(Node::column(0), children);
    let padded = t.pad(Insets::vh(18, m), col);
    (t.add(Node::column(0).flex(1), [padded]), test_btn)
}

fn build_editor_body(t: &mut Tree, s: &Styles, ed: &FieldEditor, m: i32) -> NodeId {
    let title = t.label(ed.field.title(), s.font_base().bold().gray(INK));
    let input_box = build_input_box_secret(
        t,
        s,
        &ed.keyboard.committed,
        &ed.keyboard.pinyin,
        ed.field.placeholder(),
        false,
    );

    let mut parts = vec![title, t.gap(0, 12), input_box];

    if let Some(err) = &ed.error {
        let mut err_p = Paragraph::plain(
            err.clone(),
            s.font_xs().bold().gray(INK).line_height(1.3),
            Align::Left,
        );
        err_p.style.max_lines = Some(3);
        let err_node = t.text(err_p);
        let err_pad = t.pad(Insets::vh(8, 14), err_node);
        let err_card = t.add(Node::column(0).bg(CARD).border(1, INK, 10), [err_pad]);
        parts.push(t.gap(0, 10));
        parts.push(err_card);
    }

    let cancel_btn = compact_button(
        t,
        s,
        tr(Msg::CommonCancel),
        action::FIELD_CANCEL,
        false,
        true,
    );
    let save_btn = compact_button(
        t,
        s,
        tr(Msg::ProxySettingsSave),
        action::FIELD_SAVE,
        true,
        true,
    );
    let btn_gap = t.gap(12, 1);
    let btn_row = t.add(
        Node::row(0).cross(Cross::Center),
        [cancel_btn, btn_gap, save_btn],
    );

    parts.push(t.gap(0, 14));
    parts.push(btn_row);

    let col = t.add(Node::column(0), parts);
    let pad = t.pad(Insets::vh(14, m), col);
    let kb = build_keyboard(t, s, &ed.keyboard, tr(Msg::ProxySettingsSave));
    let spacer = t.spacer(1);
    let gap = t.gap(0, 14);
    t.add(Node::column(0).flex(1), [pad, spacer, gap, kb])
}

fn field_row(t: &mut Tree, s: &Styles, label: &str, value: String, act: ActionId) -> NodeId {
    let l = t.label(label, s.font_sm().bold().gray(INK));
    let l_col = t.add(Node::column(0).flex(1), [l]);
    let v = t.label(&value, s.font_xs().gray(INK_MID));
    let g = t.gap(10, 1);
    let chev = t.icon(Icon::ChevronRight, 24, INK_MID);
    let row = t.add(Node::row(0).cross(Cross::Center), [l_col, v, g, chev]);
    let pad = t.pad(Insets::vh(24, 18), row);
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
    let pad = t.pad(Insets::vh(14, 18), row);
    t.add(
        Node::column(0)
            .bg(CARD)
            .border(1, RULE, 14)
            .action(act)
            .feedback(Feedback::Invert),
        [pad],
    )
}

fn compact_button(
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
        h: Some(BTN_H),
    })
    .border(2, INK, 14)
    .action(act)
    .feedback(Feedback::Invert);
    if grow {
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
    use crate::canvas::{Canvas, Painter};
    use crate::geom::{Rect, SCREEN_HEIGHT, SCREEN_WIDTH};
    use crate::text::{FamilyId, Fonts};
    use crate::theme::Styles;

    fn render_tree(tree: &mut Tree, text: &mut TextEngine) -> Canvas {
        let bounds = Rect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT);
        tree.layout(bounds, text);
        let mut canvas = Canvas::new(SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        let mut painter = Painter::new(&mut canvas, bounds);
        tree.paint(&mut painter, text);
        canvas
    }

    #[test]
    fn proxy_settings_renders_cleanly_at_300_dpi_with_compact_button() {
        aristotle_i18n::with_language("zh", || {
            let styles = Styles::new(FamilyId(0));
            let mut text = TextEngine::new(Fonts::embedded());
            let view = ProxySettingsView {
                screen: Size::new(SCREEN_WIDTH, SCREEN_HEIGHT),
                status: StatusLine {
                    clock: "14:30",
                    battery: Some(0.88),
                    charging: false,
                },
                enabled: true,
                proxy_url: "http://192.168.1.25:7890",
                scope_all: false,
                zlib_entry: "",
                testing: false,
                test_status: Some("连接成功（42 ms）"),
                message: None,
                editor: None,
            };
            let (mut tree, ids) = ProxySettingsUi::build(&mut text, &styles, &view);
            let canvas = render_tree(&mut tree, &mut text);

            let btn_rect = tree.rect(ids.test_button);
            assert!(
                (70..=80).contains(&btn_rect.h),
                "test button height {} should stay compact (~74px), not stretched",
                btn_rect.h
            );
            assert!(
                btn_rect.w > 200,
                "button width should span the content area"
            );

            let non_white = canvas.pixels.iter().filter(|&&p| p < 250).count();
            assert!(
                non_white > 10_000,
                "rendered screen should have visible content, got {non_white}"
            );
        });
    }

    #[test]
    fn proxy_settings_editor_displays_inline_error_and_keyboard() {
        aristotle_i18n::with_language("zh", || {
            let styles = Styles::new(FamilyId(0));
            let mut text = TextEngine::new(Fonts::embedded());
            let mut ed = FieldEditor::new(EditField::ProxyUrl, "bad-url");
            ed.error = Some("代理地址无效：缺少协议前缀".into());
            let view = ProxySettingsView {
                screen: Size::new(SCREEN_WIDTH, SCREEN_HEIGHT),
                status: StatusLine {
                    clock: "14:30",
                    battery: Some(0.88),
                    charging: false,
                },
                enabled: false,
                proxy_url: "",
                scope_all: false,
                zlib_entry: "",
                testing: false,
                test_status: None,
                message: None,
                editor: Some(&ed),
            };
            let (mut tree, _ids) = ProxySettingsUi::build(&mut text, &styles, &view);
            let canvas = render_tree(&mut tree, &mut text);
            assert!(tree.len() > 20);
            let non_white = canvas.pixels.iter().filter(|&&p| p < 250).count();
            assert!(non_white > 10_000);
        });
    }

    #[test]
    #[ignore = "writes 300 DPI preview PNG to docs/tasks/FEAT-20261212-PROXY-SETTINGS-UI/proxy_settings_preview.png"]
    fn export_300dpi_preview_png() {
        use crate::text::FontData;
        use std::path::PathBuf;
        use std::sync::Arc;

        aristotle_i18n::with_language("zh", || {
            let styles = Styles::new(FamilyId(0));
            let mut fonts = Fonts::embedded();
            let candidates: Vec<PathBuf> = [
                std::env::var_os("ARISTOTLE_CJK_FONT").map(PathBuf::from),
                std::env::var_os("HOME").map(|h| {
                    PathBuf::from(h)
                        .join(".cache/aristotle/render/device/data/fonts/DejaVuSans-Symbols.ttf")
                }),
                std::env::var_os("HOME")
                    .map(|h| PathBuf::from(h).join("Library/Fonts/Alibaba-PuHuiTi-Regular.ttf")),
                Some(PathBuf::from("/System/Library/Fonts/STHeiti Light.ttc")),
                Some(PathBuf::from("/System/Library/Fonts/PingFang.ttc")),
            ]
            .into_iter()
            .flatten()
            .collect();
            for path in candidates {
                if let Ok(bytes) = std::fs::read(&path) {
                    if let Ok(face) = fonts.add_face(FontData::Shared(Arc::new(bytes))) {
                        if let Some(fam) =
                            fonts.add_family("Preview CJK", [Some(face), None, None, None])
                        {
                            fonts.add_fallback(fam);
                            break;
                        }
                    }
                }
            }
            let mut text = TextEngine::new(fonts);
            let view = ProxySettingsView {
                screen: Size::new(SCREEN_WIDTH, SCREEN_HEIGHT),
                status: StatusLine {
                    clock: "14:30",
                    battery: Some(0.88),
                    charging: false,
                },
                enabled: true,
                proxy_url: "http://192.168.1.25:7890",
                scope_all: false,
                zlib_entry: "",
                testing: false,
                test_status: Some("连接成功（42 ms）"),
                message: None,
                editor: None,
            };
            let (mut tree, _ids) = ProxySettingsUi::build(&mut text, &styles, &view);
            let canvas = render_tree(&mut tree, &mut text);

            let out_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .join("docs/tasks/FEAT-20261212-PROXY-SETTINGS-UI/proxy_settings_preview.png");
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            let f = std::fs::File::create(&out_path).unwrap();
            let mut enc =
                png::Encoder::new(std::io::BufWriter::new(f), canvas.width, canvas.height);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&canvas.pixels).unwrap();
        });
    }
}
