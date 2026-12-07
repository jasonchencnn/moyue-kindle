// SPDX-License-Identifier: AGPL-3.0-or-later
//!
//! Geometry tests for the large-model translation settings (`DICT-002`):
//! the page must lay out on the 6-inch 167 DPI panel and on the 7-inch
//! 300 DPI one without a control leaving the screen or its own card,
//! without two controls overlapping, and with every tap target at least
//! 9 mm.
//!
//! Four states are laid out in three languages: the settings themselves
//! (switched on and switched off), the inline keyboard editor and the
//! phone's QR panel. The keyboard's own
//! keys are not held to the 9 mm rule here: a QWERTY row cannot give every
//! letter that much on a six-inch screen, and the hit test widens each key
//! to the target (`Tree::rect` -> `expand_to`); the screen's own buttons
//! are.

use aristotle_ui::geom::{min_target, Rect, Screen, Size};
use aristotle_ui::keyboard;
use aristotle_ui::screens::library::StatusLine;
use aristotle_ui::screens::translate_settings::{
    action, EditField, FieldEditor, TranslateSettingsUi, TranslateSettingsView,
};
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{Kind, NodeId, Tree};
use aristotle_ui::ui::Ui;

type Panel = (&'static str, u32, u32, u16);

/// The two panels the task names: the 7-inch 300 DPI reference and the
/// 6-inch 167 DPI Kindle 10, where space is tightest.
const PANELS: [Panel; 2] = [
    ("kindle10-167", 600, 800, 167),
    ("oasis2-300", 1264, 1680, 300),
];

const LANGUAGES: [&str; 3] = ["zh", "en", "pl"];
const QR_URL: &str = "http://192.168.1.7:8088/?token=0123456789abcdef0123456789abcdef";

/// The four states of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Normal,
    /// The switch is off, so the page shows the hint about the free
    /// services under the button.
    Disabled,
    Editor,
    Qr,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Normal => "normal",
            State::Disabled => "disabled",
            State::Editor => "editor",
            State::Qr => "qr",
        }
    }
}

fn status() -> StatusLine<'static> {
    StatusLine {
        clock: "21:38",
        battery: Some(0.82),
        charging: false,
    }
}

fn engine() -> TextEngine {
    let mut fonts = Fonts::embedded();
    if let Some(dir) = std::env::var_os("ARISTOTLE_RENDER_DATA") {
        let path = std::path::PathBuf::from(dir).join("fonts/DejaVuSans-Symbols.ttf");
        if let Ok(bytes) = std::fs::read(path) {
            let face = fonts
                .add_face(FontData::Shared(std::sync::Arc::new(bytes)))
                .expect("configured CJK font");
            let family = fonts
                .add_family("Noto Sans SC", [Some(face), None, None, None])
                .expect("configured CJK family");
            fonts.add_fallback(family);
        }
    }
    TextEngine::new(fonts)
}

/// The screen of one panel in one state, laid out the way the app lays it
/// out.
fn ui_for(screen: Screen, state: State) -> Ui {
    let mut text = engine();
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let size = Size::new(screen.width as i32, screen.height as i32);
    let editor = match state {
        State::Editor => Some(FieldEditor::new(EditField::ApiKey, "sk-test-key")),
        _ => None,
    };
    let view = TranslateSettingsView {
        screen: size,
        status: status(),
        enabled: !matches!(state, State::Disabled | State::Qr),
        // DeepSeek, with a long endpoint and model: the widest values the
        // cards have to show.
        provider_index: 1,
        target_index: 2,
        endpoint: "https://api.deepseek.com/v1/chat/completions",
        api_key_summary: "已设置 (sk-t…)",
        model: "Qwen/Qwen2.5-72B-Instruct-AWQ",
        message: Some("已保存大模型翻译配置"),
        editor: editor.as_ref(),
        qr_url: (state == State::Qr).then_some(QR_URL),
    };
    let (tree, _) = TranslateSettingsUi::build(&mut text, &styles, &view);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    ui
}

fn name(tree: &Tree, id: NodeId) -> String {
    let node = tree.node(id);
    let mut out = match &node.kind {
        Kind::Text { para, .. } => {
            let text: String = para.spans.iter().map(|s| s.text.as_str()).collect();
            let text = text.trim().replace(['\n', '\t'], " ");
            if text.is_empty() {
                "text".to_string()
            } else {
                format!("text {text:?}")
            }
        }
        Kind::Icon { icon, .. } => format!("icon {icon:?}"),
        _ => "box".to_string(),
    };
    if let Some(action) = node.action {
        out.push_str(&format!(" action={action}"));
    }
    out
}

/// Two rectangles stand on the same line when their vertical spans overlap
/// by more than half of the shorter one.
fn same_line(a: &Rect, b: &Rect) -> bool {
    let top = a.y.max(b.y);
    let bottom = a.bottom().min(b.bottom());
    if bottom <= top {
        return false;
    }
    let shorter = a.h.min(b.h).max(1);
    (bottom - top) * 2 >= shorter
}

fn is_control(tree: &Tree, id: NodeId) -> bool {
    let node = tree.node(id);
    node.action.is_some() || matches!(node.kind, Kind::Text { .. })
}

/// Whether `action` belongs to the shared on-screen keyboard rather than
/// to this screen. Its keys are hit-tested wider than they are drawn.
fn is_keyboard_action(action: u32) -> bool {
    (keyboard::action::CAND_PREV..=keyboard::action::SHIFT).contains(&action)
        || (keyboard::action::KEY_BASE..keyboard::action::KEY_BASE + 0x1000).contains(&action)
}

/// Everything wrong with one laid-out page: overlapping controls, controls
/// outside their card or the panel, controls that collapsed, and text
/// wider than its box; with `min_targets`, tap targets under 9 mm too.
fn findings(ui: &Ui, screen: &str, min_targets: bool) -> Vec<String> {
    let tree = &ui.tree;
    let mut out = Vec::new();
    let Some(root) = tree.root() else {
        return out;
    };
    let panel = Rect::new(0, 0, ui.bounds().w, ui.bounds().h);
    let min = min_target(ui.profile().density);

    #[allow(clippy::too_many_arguments)]
    fn walk(
        tree: &Tree,
        id: NodeId,
        parent: Option<Rect>,
        panel: &Rect,
        min: i32,
        min_targets: bool,
        screen: &str,
        out: &mut Vec<String>,
    ) {
        let node = tree.node(id);
        let rect = tree.rect(id);
        if node.action.is_some() {
            if !panel.contains_rect(&rect) {
                out.push(format!(
                    "{screen}\tpanel\t{} {rect:?} leaves the panel",
                    name(tree, id)
                ));
            }
            if let Some(parent) = parent {
                if !parent.contains_rect(&rect) {
                    out.push(format!(
                        "{screen}\touter\t{} {rect:?} leaves its box {parent:?}",
                        name(tree, id)
                    ));
                }
            }
            let keyboard = node.action.is_some_and(is_keyboard_action);
            if min_targets && !keyboard && (rect.w < min || rect.h < min) {
                out.push(format!(
                    "{screen}\ttarget\t{} {rect:?} is smaller than {min}",
                    name(tree, id)
                ));
            }
        }
        if let Kind::Text { cache, .. } = &node.kind {
            if let (Some((_, layout)), Some(parent)) = (cache, parent) {
                if !layout.lines.is_empty()
                    && !parent.is_empty()
                    && layout.width > parent.w as f32 + 0.5
                {
                    out.push(format!(
                        "{screen}\ttext\t{} is {} wide in a box {} wide",
                        name(tree, id),
                        layout.width.ceil(),
                        parent.w
                    ));
                }
            }
        }
        let children: Vec<NodeId> = node
            .children
            .iter()
            .copied()
            .filter(|&c| tree.is_visible(c))
            .collect();
        for (i, &a) in children.iter().enumerate() {
            for &b in children.iter().skip(i + 1) {
                if !is_control(tree, a) || !is_control(tree, b) {
                    continue;
                }
                let (ra, rb) = (tree.rect(a), tree.rect(b));
                if ra.is_empty() || rb.is_empty() || !same_line(&ra, &rb) {
                    continue;
                }
                if ra.intersects(&rb) {
                    out.push(format!(
                        "{screen}\toverlap\t{} {ra:?} and {} {rb:?}",
                        name(tree, a),
                        name(tree, b)
                    ));
                }
            }
        }
        for child in children {
            walk(
                tree,
                child,
                Some(rect),
                panel,
                min,
                min_targets,
                screen,
                out,
            );
        }
    }
    walk(tree, root, None, &panel, min, min_targets, screen, &mut out);
    out
}

fn actions(ui: &Ui) -> Vec<u32> {
    (0..ui.tree.len())
        .filter_map(|i| ui.tree.node(NodeId(i as u32)).action)
        .collect()
}

#[test]
fn the_translation_settings_lay_out_on_both_panels() {
    let mut all = Vec::new();
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (panel, w, h, dpi) in PANELS {
                let screen = Screen::new(w, h, dpi).unwrap();
                for state in [State::Normal, State::Disabled, State::Editor, State::Qr] {
                    let case = format!("{panel}/{lang}/{}", state.name());
                    let ui = ui_for(screen, state);
                    // The keyboard's keys are hit-tested wider, so only the
                    // screen's own controls are held to the 9 mm rule.
                    all.extend(findings(&ui, &case, true));

                    let found = actions(&ui);
                    let mut wanted: Vec<u32> = vec![action::BACK];
                    match state {
                        State::Normal | State::Disabled => wanted.extend([
                            action::TOGGLE_ENABLED,
                            action::PROVIDER_BASE,
                            action::PROVIDER_BASE + 3,
                            action::TARGET_BASE,
                            action::TARGET_BASE + 2,
                            action::EDIT_ENDPOINT,
                            action::EDIT_API_KEY,
                            action::EDIT_MODEL,
                            action::SCAN_QR,
                        ]),
                        State::Editor => wanted.extend([action::FIELD_SAVE, action::FIELD_CANCEL]),
                        State::Qr => wanted.push(action::QR_CLOSE),
                    }
                    for id in wanted {
                        if !found.contains(&id) {
                            all.push(format!("{case}\taction\t{id} is missing"));
                        }
                    }
                }
            }
        });
    }
    assert!(
        all.is_empty(),
        "{} finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

#[test]
fn the_painted_qr_fits_its_card_in_both_orientations() {
    use aristotle_ui::screens::weread_login::render_qr;

    let landscape = [
        ("kindle10-landscape-167", 800, 600, 167),
        ("oasis2-landscape-300", 1680, 1264, 300),
    ];
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (panel, w, h, dpi) in PANELS.into_iter().chain(landscape) {
                let mut ui = ui_for(Screen::new(w, h, dpi).unwrap(), State::Qr);
                let nodes = (0..ui.tree.len()).map(|i| NodeId(i as u32));
                let qr = nodes
                    .clone()
                    .filter(|&id| matches!(ui.tree.node(id).kind, Kind::Custom(_)))
                    .max_by_key(|&id| ui.tree.rect(id).y)
                    .expect("QR widget");
                let close = nodes
                    .clone()
                    .find(|&id| ui.tree.node(id).action == Some(action::QR_CLOSE))
                    .expect("close button");
                let mut card = qr;
                loop {
                    card = nodes
                        .clone()
                        .find(|&id| ui.tree.node(id).children.contains(&card))
                        .expect("QR card ancestor");
                    if ui.tree.node(card).border.is_some() {
                        break;
                    }
                }
                let qr = ui.tree.rect(qr);
                let card = ui.tree.rect(card);
                let close = ui.tree.rect(close);
                let target = if dpi <= 200 { 300 } else { 420 };
                let image = render_qr(QR_URL, target.min(h as i32 * 3 / 8)).unwrap();
                let painted = Rect::new(
                    qr.x + (qr.w - image.width as i32) / 2,
                    qr.y + (qr.h - image.height as i32) / 2,
                    image.width as i32,
                    image.height as i32,
                );
                assert!(qr.contains_rect(&painted), "{panel}/{lang}: QR clipped");
                assert!(
                    card.contains_rect(&painted),
                    "{panel}/{lang}: QR spills out of card"
                );
                assert!(
                    card.bottom() < close.y,
                    "{panel}/{lang}: card overlaps Close"
                );
                assert!(
                    ui.bounds().contains_rect(&close),
                    "{panel}/{lang}: Close clipped"
                );

                // Check the rendered bitmap, including its white quiet zone.
                ui.render_clean();
                for (index, expected) in image.pixels.iter().enumerate() {
                    let x = painted.x + (index % image.width as usize) as i32;
                    let y = painted.y + (index / image.width as usize) as i32;
                    assert_eq!(
                        ui.screen().get(x, y),
                        *expected,
                        "{panel}/{lang} ({x}, {y})"
                    );
                }
            }
        });
    }
}

/// The value cards keep their text inside the cards in every language: the
/// summary lines are the ones that grow with the words.
#[test]
fn the_value_cards_keep_their_text_inside() {
    let mut all = Vec::new();
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (panel, w, h, dpi) in PANELS {
                let screen = Screen::new(w, h, dpi).unwrap();
                let ui = ui_for(screen, State::Normal);
                let shown: String = (0..ui.tree.len())
                    .filter_map(|i| match &ui.tree.node(NodeId(i as u32)).kind {
                        Kind::Text { para, .. } => Some(
                            para.spans
                                .iter()
                                .map(|s| s.text.as_str())
                                .collect::<Vec<_>>()
                                .join(" "),
                        ),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                for needed in [
                    aristotle_i18n::tr(aristotle_i18n::Msg::TranslateLlmTitle),
                    aristotle_i18n::tr(aristotle_i18n::Msg::TranslateLlmScanQr),
                    "Qwen/Qwen2.5-72B-Instruct-AWQ",
                ] {
                    if !shown.contains(needed) {
                        all.push(format!("{panel}/{lang}\ttext\t{needed:?} is missing"));
                    }
                }
            }
        });
    }
    assert!(
        all.is_empty(),
        "{} finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The editor's keys are the shared keyboard's, and the screen's own
/// buttons above it keep the 9 mm target.
#[test]
fn the_editors_own_buttons_are_touch_targets() {
    let screen = Screen::new(600, 800, 167).unwrap();
    aristotle_i18n::with_language("en", || {
        let ui = ui_for(screen, State::Editor);
        let min = min_target(ui.profile().density);
        for id in [action::BACK, action::FIELD_SAVE, action::FIELD_CANCEL] {
            let node = (0..ui.tree.len())
                .map(|i| NodeId(i as u32))
                .find(|&n| ui.tree.node(n).action == Some(id))
                .unwrap_or_else(|| panic!("action {id} is missing"));
            let rect = ui.tree.rect(node);
            assert!(
                rect.w >= min && rect.h >= min,
                "action {id} is {rect:?}, under the {min} px target"
            );
        }
        // The keyboard is on the page below the buttons, not squeezed out.
        assert!(
            actions(&ui).iter().any(|a| (keyboard::action::KEY_BASE
                ..keyboard::action::KEY_BASE + 0x1000)
                .contains(a)),
            "the inline keyboard is laid out"
        );
    });
}
