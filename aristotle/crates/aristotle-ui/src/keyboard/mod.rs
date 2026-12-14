// SPDX-License-Identifier: AGPL-3.0-or-later
//! Screen keyboard and Chinese Pinyin IME component.
//!
//! Provides a full QWERTY keyboard, pinyin candidate selection, input box,
//! and numeric/symbol pages following the pure ink design guidelines.

pub mod opencc_data;
pub mod pinyin;
pub mod pinyin_data;
pub mod state;

pub use opencc_data::{to_simplified_char, to_simplified_str};
pub use pinyin::PinyinScheme;
pub use state::{InputMode, KeyboardPage, KeyboardState, Shift};

use crate::geom::{Insets, Rect, Size};
use crate::icons::Icon;
use crate::text::{
    layout_paragraph, Align, FamilyId, NoHyphenation, Paragraph, TextEngine, TextStyle,
};
use crate::theme::{Styles, INK, INK_2, INK_3};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};
use aristotle_i18n::{tr, Msg};

pub mod action {
    use crate::tree::ActionId;

    pub const CAND_PREV: ActionId = 500;
    pub const CAND_NEXT: ActionId = 501;
    pub const CAND_BASE: ActionId = 510; // 510..517 for candidates 0..7
    pub const MODE_ZH: ActionId = 520;
    pub const MODE_EN: ActionId = 521;
    pub const TOGGLE_PAGE: ActionId = 522;
    pub const SPACE: ActionId = 523;
    pub const DELETE: ActionId = 524;
    pub const CONFIRM: ActionId = 525;
    pub const SHIFT: ActionId = 526;
    pub const SCHEME_FULL: ActionId = 527;
    pub const SCHEME_XIAOHE: ActionId = 528;
    pub const SCHEME_ZIRANMA: ActionId = 529;
    pub const SCHEME_CYCLE: ActionId = 530;
    pub const KEY_BASE: ActionId = 600; // 600 + char codepoint
}

/// Dispatches a keyboard action ID to `KeyboardState`.
///
/// Returns `true` if the action was recognized and handled (excluding `CONFIRM`,
/// which is owned by the host screen).
pub fn handle_action(state: &mut KeyboardState, id: ActionId) -> bool {
    match id {
        action::CAND_PREV => {
            state.prev_cand_page();
            true
        }
        action::CAND_NEXT => {
            state.next_cand_page();
            true
        }
        id if (action::CAND_BASE..action::CAND_BASE + 10).contains(&id) => {
            state.pick_candidate((id - action::CAND_BASE) as usize)
        }
        action::MODE_ZH => {
            state.set_mode(InputMode::Chinese);
            true
        }
        action::MODE_EN => {
            state.set_mode(InputMode::English);
            true
        }
        action::SCHEME_FULL => {
            state.set_scheme(PinyinScheme::Full);
            true
        }
        action::SCHEME_XIAOHE => {
            state.set_scheme(PinyinScheme::Xiaohe);
            true
        }
        action::SCHEME_ZIRANMA => {
            state.set_scheme(PinyinScheme::Ziranma);
            true
        }
        action::SCHEME_CYCLE => {
            state.cycle_scheme();
            true
        }
        action::TOGGLE_PAGE => {
            state.toggle_page();
            true
        }
        action::SPACE => {
            state.press_space();
            true
        }
        action::DELETE => {
            state.press_delete();
            true
        }
        action::SHIFT => {
            state.press_shift();
            true
        }
        id if id >= action::KEY_BASE => {
            if let Some(ch) = char::from_u32(id - action::KEY_BASE) {
                state.press_key(ch);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Single-line input box widget displaying committed text, underlined uncommitted pinyin, and cursor.
#[derive(Clone, Debug)]
pub struct InputBoxWidget {
    pub committed: String,
    pub pinyin: String,
    pub placeholder: String,
    pub secret: bool,
}

impl Widget for InputBoxWidget {
    fn measure(&mut self, c: Constraints, _text: &mut TextEngine) -> Size {
        Size::new(c.max.w, 88)
    }

    fn paint(&self, rect: Rect, cx: &mut PaintCx) {
        let p = &mut cx.painter;
        let radius = 16.0;

        // White background with 2px black rounded border.
        p.fill_round_rect(rect, radius, 255);
        p.stroke_round_rect(rect, radius, 2.0, 0);

        let style = TextStyle::new(FamilyId(0), 36.0).gray(INK);
        let placeholder_style = TextStyle::new(FamilyId(0), 36.0).gray(INK_3);

        let pad_x = 24.0;
        let mut curr_x = rect.x as f32 + pad_x;
        let baseline_y = rect.y as f32 + (rect.h as f32 - 44.0) / 2.0;

        if self.committed.is_empty() && self.pinyin.is_empty() {
            if !self.placeholder.is_empty() {
                let para = Paragraph::plain(&self.placeholder, placeholder_style, Align::Left);
                let layout =
                    layout_paragraph(cx.text, &para, rect.w as f32 - pad_x * 2.0, &NoHyphenation);
                layout.draw(cx.text, p, curr_x, baseline_y);
            }
            // Cursor
            p.fill_rect(Rect::new(curr_x as i32, baseline_y as i32, 3, 44), 0);
            return;
        }

        // Draw committed text (masked with dots if secret/password)
        if !self.committed.is_empty() {
            let display_text = if self.secret {
                "•".repeat(self.committed.chars().count())
            } else {
                self.committed.clone()
            };
            let para = Paragraph::plain(&display_text, style.clone(), Align::Left);
            let layout = layout_paragraph(cx.text, &para, rect.w as f32, &NoHyphenation);
            layout.draw(cx.text, p, curr_x, baseline_y);
            curr_x += layout.width;
        }

        // Draw uncommitted pinyin with underline
        if !self.pinyin.is_empty() {
            curr_x += 4.0;
            let para = Paragraph::plain(&self.pinyin, style, Align::Left);
            let layout = layout_paragraph(cx.text, &para, rect.w as f32, &NoHyphenation);
            layout.draw(cx.text, p, curr_x, baseline_y);

            // 2px underline with 6px offset from text baseline
            let underline_y = baseline_y + 40.0;
            p.hline(curr_x as i32, underline_y as i32, layout.width as i32, 2, 0);
            curr_x += layout.width;
        }

        // Cursor bar (3px wide, 44px high)
        curr_x += 4.0;
        p.fill_rect(Rect::new(curr_x as i32, baseline_y as i32, 3, 44), 0);
    }
}

/// Builds an input box node displaying committed text, pinyin, and cursor.
pub fn build_input_box(
    t: &mut Tree,
    s: &Styles,
    committed: &str,
    pinyin: &str,
    placeholder: &str,
) -> NodeId {
    build_input_box_secret(t, s, committed, pinyin, placeholder, false)
}

/// Builds an input box node displaying committed text (optionally masked as secret), pinyin, and cursor.
pub fn build_input_box_secret(
    t: &mut Tree,
    _s: &Styles,
    committed: &str,
    pinyin: &str,
    placeholder: &str,
    secret: bool,
) -> NodeId {
    t.add(
        Node::new(Kind::Custom(Box::new(InputBoxWidget {
            committed: committed.to_string(),
            pinyin: pinyin.to_string(),
            placeholder: placeholder.to_string(),
            secret,
        }))),
        [],
    )
}

/// Builds the candidate bar displaying up to 7 candidates (or predictive associations),
/// pagination arrows, and the Chinese pinyin scheme switcher (`全拼 / 小鹤 / 自然`).
pub fn build_candidate_bar(t: &mut Tree, s: &Styles, state: &KeyboardState) -> NodeId {
    let scheme_bar = build_scheme_bar(t, s, state);
    let current_cands = state.current_candidate_labels();

    if current_cands.is_empty() {
        let spacer = t.spacer(1);
        let row = t.add(
            Node::row(s.density.px(8)).cross(Cross::Center),
            [scheme_bar, spacer],
        );
        return t.add(
            Node::new(Kind::Fixed {
                w: None,
                h: Some(s.density.px(88)),
            })
            .in_pixels(),
            [row],
        );
    }

    let prev_active = state.has_prev_cand_page();
    let next_active = state.has_next_cand_page();

    // Prev button
    let prev_icon = t.icon(Icon::ChevronLeft, 28, if prev_active { INK } else { INK_3 });
    let mut prev_node = Node::new(Kind::Fixed {
        w: Some(s.density.px(64)),
        h: Some(s.density.px(64)),
    })
    .in_pixels();
    if prev_active {
        prev_node = prev_node.action(action::CAND_PREV).feedback(Feedback::None);
    }
    let prev_align = t.align(0.5, 0.5, prev_icon);
    let prev_btn = t.add(prev_node, [prev_align]);

    // Candidate buttons (pinyin chars or predictive association words)
    let mut cand_nodes = Vec::new();
    if state.is_showing_associations() {
        let badge = t.label(
            "联想",
            TextStyle::new(FamilyId(0), 24.0)
                .at_density(s.density)
                .gray(INK_2),
        );
        cand_nodes.push(t.pad(Insets::vh(0, 6), badge));
    }

    for (i, text) in current_cands.iter().enumerate() {
        let label = t.label(
            text,
            TextStyle::new(FamilyId(0), 38.0)
                .at_density(s.density)
                .gray(INK),
        );
        let pad = t.pad(Insets::vh(0, 12), label);
        // The button keeps the 9 mm touch target on both axes.
        let btn = t.add(
            Node::new(Kind::MinSize(Size::new(64, 64)))
                .action(action::CAND_BASE + (i as ActionId))
                .feedback(Feedback::None),
            [pad],
        );
        cand_nodes.push(btn);
    }

    if next_active {
        let more_label = t.label(
            "…",
            TextStyle::new(FamilyId(0), 36.0)
                .at_density(s.density)
                .gray(INK_2),
        );
        cand_nodes.push(t.pad(Insets::vh(0, 8), more_label));
    }

    let cands_row = t.add(
        Node::row(s.density.px(6)).cross(Cross::Center).flex(1),
        cand_nodes,
    );

    // Next button
    let next_icon = t.icon(
        Icon::ChevronRight,
        28,
        if next_active { INK } else { INK_3 },
    );
    let mut next_node = Node::new(Kind::Fixed {
        w: Some(s.density.px(64)),
        h: Some(s.density.px(64)),
    })
    .in_pixels();
    if next_active {
        next_node = next_node.action(action::CAND_NEXT).feedback(Feedback::None);
    }
    let next_align = t.align(0.5, 0.5, next_icon);
    let next_btn = t.add(next_node, [next_align]);

    let bar = t.add(
        Node::row(s.density.px(8)).cross(Cross::Center),
        [scheme_bar, prev_btn, cands_row, next_btn],
    );

    t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(s.density.px(88)),
        })
        .in_pixels(),
        [bar],
    )
}

/// Builds the compact pinyin scheme selector (`全拼 | 小鹤 | 自然`) in the candidate bar.
fn build_scheme_bar(t: &mut Tree, s: &Styles, state: &KeyboardState) -> NodeId {
    let schemes = [
        (PinyinScheme::Full, action::SCHEME_FULL),
        (PinyinScheme::Xiaohe, action::SCHEME_XIAOHE),
        (PinyinScheme::Ziranma, action::SCHEME_ZIRANMA),
    ];
    let mut btns = Vec::with_capacity(3);
    for (scheme, act) in schemes {
        let active = state.mode == InputMode::Chinese && state.scheme == scheme;
        let lbl = t.label(
            scheme.label(),
            TextStyle::new(FamilyId(0), 26.0)
                .at_density(s.density)
                .gray(if active { 255 } else { INK }),
        );
        let align = t.align(0.5, 0.5, lbl);
        let btn = t.add(
            Node::new(Kind::Fixed {
                w: Some(s.density.px(80)),
                h: Some(s.density.px(64)),
            })
            .in_pixels()
            .bg(if active { 0 } else { 255 })
            .border(0, 0, 12)
            .action(act)
            .feedback(Feedback::None),
            [align],
        );
        btns.push(btn);
    }
    let row = t.add(Node::row(s.density.px(4)).cross(Cross::Center), btns);
    let pad = t.pad(Insets::all(4), row);
    t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(s.density.px(72)),
        })
        .in_pixels()
        .bg(255)
        .border(1, 0, 16),
        [pad],
    )
}

/// Builds a single keyboard key button with rounded corners, fine black border,
/// and no press-down inversion (avoids A2 residue and full-screen GLKW16 coalescing).
fn build_key(
    t: &mut Tree,
    s: &Styles,
    label_str: &str,
    ch: char,
    w: i32,
    h: i32,
    font_size: f32,
) -> NodeId {
    let label = t.label(
        label_str,
        TextStyle::new(FamilyId(0), font_size)
            .at_density(s.density)
            .gray(INK),
    );
    let align = t.align(0.5, 0.5, label);

    t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(w)),
            h: Some(s.density.px(h)),
        })
        .in_pixels()
        .bg(255)
        .border(1, 0, 16)
        .feedback(Feedback::None)
        .action(action::KEY_BASE + (ch as ActionId)),
        [align],
    )
}

/// Builds the shift key: "Aa" when off, inverted "Aa" for one letter, inverted "AA" for caps lock.
fn build_shift_key(t: &mut Tree, s: &Styles, shift: Shift) -> NodeId {
    let on = shift != Shift::Off;
    let label = t.label(
        if shift == Shift::Lock { "AA" } else { "Aa" },
        TextStyle::new(FamilyId(0), 34.0)
            .at_density(s.density)
            .bold()
            .gray(if on { 255 } else { INK }),
    );
    let align = t.align(0.5, 0.5, label);
    t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(94)),
            h: Some(s.density.px(136)),
        })
        .in_pixels()
        .bg(if on { 0 } else { 255 })
        .border(1, 0, 16)
        .feedback(Feedback::None)
        .action(action::SHIFT),
        [align],
    )
}

/// Builds the letter page (QWERTY layout + bottom controls).
fn build_letter_page(
    t: &mut Tree,
    s: &Styles,
    state: &KeyboardState,
    action_label: &str,
) -> NodeId {
    let row1 = ['q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p'];
    let row2 = ['a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l'];
    let row3 = ['z', 'x', 'c', 'v', 'b', 'n', 'm'];

    let english = state.mode == InputMode::English;
    let upper = english && state.shift != Shift::Off;
    let key_label = |c: char| {
        if upper {
            c.to_ascii_uppercase().to_string()
        } else {
            c.to_string()
        }
    };
    let r1_nodes: Vec<NodeId> = row1
        .iter()
        .map(|&c| build_key(t, s, &key_label(c), c, 94, 136, 40.0))
        .collect();
    let r1 = t.add(Node::row(s.density.px(8)).cross(Cross::Center), r1_nodes);

    let r2_nodes: Vec<NodeId> = row2
        .iter()
        .map(|&c| build_key(t, s, &key_label(c), c, 94, 136, 40.0))
        .collect();
    let r2 = t.add(Node::row(s.density.px(8)).cross(Cross::Center), r2_nodes);

    let mut r3_nodes: Vec<NodeId> = Vec::new();
    if english {
        r3_nodes.push(build_shift_key(t, s, state.shift));
    }
    r3_nodes.extend(
        row3.iter()
            .map(|&c| build_key(t, s, &key_label(c), c, 94, 136, 40.0)),
    );
    let r3 = t.add(Node::row(s.density.px(8)).cross(Cross::Center), r3_nodes);

    let rows_col = t.add(
        Node::column(s.density.px(14)).cross(Cross::Center),
        [r1, r2, r3],
    );

    // Bottom row:
    // [中|英] [123] [空格] [Backspace] [Action]
    let zh_active = state.mode == InputMode::Chinese;

    // Segmented button: ZH
    let zh_text = t.label(
        tr(Msg::ImeChinese),
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .gray(if zh_active { 255 } else { INK }),
    );
    let zh_align = t.align(0.5, 0.5, zh_text);
    let zh_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(76)),
            h: Some(s.density.px(96)),
        })
        .in_pixels()
        .bg(if zh_active { 0 } else { 255 })
        .border(0, 0, 14)
        .action(action::MODE_ZH)
        .feedback(Feedback::None),
        [zh_align],
    );

    // Segmented button: EN
    let en_text = t.label(
        tr(Msg::ImeEnglish),
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .gray(if !zh_active { 255 } else { INK }),
    );
    let en_align = t.align(0.5, 0.5, en_text);
    let en_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(76)),
            h: Some(s.density.px(96)),
        })
        .in_pixels()
        .bg(if !zh_active { 0 } else { 255 })
        .border(0, 0, 14)
        .action(action::MODE_EN)
        .feedback(Feedback::None),
        [en_align],
    );

    let mode_capsule = t.add(
        Node::row(s.density.px(6)).cross(Cross::Center),
        [zh_btn, en_btn],
    );
    let mode_pad = t.pad(Insets::all(6), mode_capsule);
    let mode_seg = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .bg(255)
        .border(1, 0, 20),
        [mode_pad],
    );

    // 123 button
    let num_label = t.label(
        "123",
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .gray(INK),
    );
    let num_align = t.align(0.5, 0.5, num_label);
    let num_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(140)),
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .bg(255)
        .border(1, 0, 20)
        .action(action::TOGGLE_PAGE)
        .feedback(Feedback::None),
        [num_align],
    );

    // Space button
    let space_label = t.label(
        tr(Msg::ImeSpace),
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .gray(INK),
    );
    let space_align = t.align(0.5, 0.5, space_label);
    let space_btn = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .flex(1)
        .bg(255)
        .border(1, 0, 20)
        .action(action::SPACE)
        .feedback(Feedback::None),
        [space_align],
    );

    // Delete (Backspace) button
    let del_icon = t.icon(Icon::Backspace, 44, INK);
    let del_align = t.align(0.5, 0.5, del_icon);
    let del_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(140)),
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .bg(255)
        .border(1, 0, 20)
        .action(action::DELETE)
        .feedback(Feedback::None),
        [del_align],
    );

    // Confirm / Action button (Search)
    let action_txt = t.label(
        action_label,
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .bold()
            .gray(255),
    );
    let action_align = t.align(0.5, 0.5, action_txt);
    let action_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(180)),
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .bg(0)
        .border(0, 0, 20)
        .action(action::CONFIRM)
        .feedback(Feedback::None),
        [action_align],
    );

    let bottom_row = t.add(
        Node::row(s.density.px(12)).cross(Cross::Center),
        [mode_seg, num_btn, space_btn, del_btn, action_btn],
    );

    let bottom_row = t.pad(Insets::new(s.density.px(14), 0, 0, 0), bottom_row);

    t.add(Node::column(0), [rows_col, bottom_row])
}

/// Builds the numeric/symbol page.
fn build_symbol_page(t: &mut Tree, s: &Styles, action_label: &str) -> NodeId {
    let row1 = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0'];
    let row2 = ['-', '_', '/', ':', ';', '(', ')', '$', '&', '@'];
    // The full stop the login form needs: no email address and no server URL
    // can be typed without it (device, QA-103).
    let row3 = ['!', '?', '\'', '"', '#', '%', '*', '+', '=', '.'];

    let r1_nodes: Vec<NodeId> = row1
        .iter()
        .map(|&c| build_key(t, s, &c.to_string(), c, 94, 136, 36.0))
        .collect();
    let r1 = t.add(Node::row(s.density.px(8)).cross(Cross::Center), r1_nodes);

    let r2_nodes: Vec<NodeId> = row2
        .iter()
        .map(|&c| build_key(t, s, &c.to_string(), c, 94, 136, 36.0))
        .collect();
    let r2 = t.add(Node::row(s.density.px(8)).cross(Cross::Center), r2_nodes);

    let r3_nodes: Vec<NodeId> = row3
        .iter()
        .map(|&c| build_key(t, s, &c.to_string(), c, 94, 136, 36.0))
        .collect();
    let r3 = t.add(Node::row(s.density.px(8)).cross(Cross::Center), r3_nodes);

    let rows_col = t.add(
        Node::column(s.density.px(14)).cross(Cross::Center),
        [r1, r2, r3],
    );

    // Bottom row: [ABC] [空格] [Backspace] [Action]
    let abc_label = t.label(
        "ABC",
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .gray(INK),
    );
    let abc_align = t.align(0.5, 0.5, abc_label);
    let abc_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(200)),
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .bg(255)
        .border(1, 0, 20)
        .action(action::TOGGLE_PAGE)
        .feedback(Feedback::None),
        [abc_align],
    );

    let space_label = t.label(
        tr(Msg::ImeSpace),
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .gray(INK),
    );
    let space_align = t.align(0.5, 0.5, space_label);
    let space_btn = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .flex(1)
        .bg(255)
        .border(1, 0, 20)
        .action(action::SPACE)
        .feedback(Feedback::None),
        [space_align],
    );

    let del_icon = t.icon(Icon::Backspace, 44, INK);
    let del_align = t.align(0.5, 0.5, del_icon);
    let del_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(140)),
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .bg(255)
        .border(1, 0, 20)
        .action(action::DELETE)
        .feedback(Feedback::None),
        [del_align],
    );

    let action_txt = t.label(
        action_label,
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .bold()
            .gray(255),
    );
    let action_align = t.align(0.5, 0.5, action_txt);
    let action_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(s.density.px(180)),
            h: Some(s.density.px(108)),
        })
        .in_pixels()
        .bg(0)
        .border(0, 0, 20)
        .action(action::CONFIRM)
        .feedback(Feedback::None),
        [action_align],
    );

    let bottom_row = t.add(
        Node::row(s.density.px(12)).cross(Cross::Center),
        [abc_btn, space_btn, del_btn, action_btn],
    );

    let bottom_row = t.pad(Insets::new(s.density.px(14), 0, 0, 0), bottom_row);

    t.add(Node::column(0), [rows_col, bottom_row])
}

/// Builds the complete keyboard component including candidate bar and keys.
pub fn build_keyboard(
    t: &mut Tree,
    s: &Styles,
    state: &KeyboardState,
    action_label: &str,
) -> NodeId {
    let cand_bar = build_candidate_bar(t, s, state);

    let keys = match state.page {
        KeyboardPage::Letters => build_letter_page(t, s, state, action_label),
        KeyboardPage::Symbols => build_symbol_page(t, s, action_label),
    };

    let col = t.add(Node::column(0), [cand_bar, keys]);

    let pad = t.pad(
        Insets::new(
            s.density.px(16),
            s.density.px(20),
            s.density.px(20),
            s.density.px(20),
        ),
        col,
    );

    // Outer panel: Gray-14 (#F2F2F2 / 238 in 16-level grayscale), rounded top corners (radius 32)
    t.add(
        Node::new(Kind::Fixed { w: None, h: None })
            .bg(238)
            .border(0, 0, 32),
        [pad],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Screen;
    use crate::text::Fonts;
    use crate::tree::NodeId;
    use crate::ui::Ui;

    #[test]
    fn keyboard_keys_are_all_at_least_64px() {
        let mut t = Tree::new();
        let s = Styles::new(FamilyId(0));
        let state = KeyboardState::new();

        let kb = build_keyboard(&mut t, &s, &state, "搜索");
        t.set_root(kb);

        let profile = Screen::new(1264, 1680, 300).unwrap();
        let text = TextEngine::new(Fonts::embedded());
        let mut ui = Ui::with_screen(t, text, profile);
        ui.layout();

        // Check every interactive button in the tree
        for i in 0..ui.tree.len() {
            let node = ui.tree.node(NodeId(i as u32));
            if let Some(act) = node.action {
                let rect = node.rect;
                assert!(
                    rect.w >= 64,
                    "Action {act} (node {i}) width {} < 64 px",
                    rect.w
                );
                assert!(
                    rect.h >= 64,
                    "Action {act} (node {i}) height {} < 64 px",
                    rect.h
                );
            }
        }
    }

    #[test]
    fn symbol_page_keys_are_all_at_least_64px() {
        let mut t = Tree::new();
        let s = Styles::new(FamilyId(0));
        let mut state = KeyboardState::new();
        state.toggle_page();
        assert_eq!(state.page, KeyboardPage::Symbols);

        let kb = build_keyboard(&mut t, &s, &state, "搜索");
        t.set_root(kb);

        let profile = Screen::new(1264, 1680, 300).unwrap();
        let text = TextEngine::new(Fonts::embedded());
        let mut ui = Ui::with_screen(t, text, profile);
        ui.layout();

        for i in 0..ui.tree.len() {
            let node = ui.tree.node(NodeId(i as u32));
            if let Some(act) = node.action {
                let rect = node.rect;
                assert!(
                    rect.w >= 64,
                    "Action {act} (node {i}) width {} < 64 px",
                    rect.w
                );
                assert!(
                    rect.h >= 64,
                    "Action {act} (node {i}) height {} < 64 px",
                    rect.h
                );
            }
        }
    }

    #[test]
    fn symbol_page_can_type_an_email_address() {
        // The login form asks for an email and the sync settings for a URL:
        // both need the full stop, which nothing else on the keyboard has.
        let mut t = Tree::new();
        let s = Styles::new(FamilyId(0));
        let mut state = KeyboardState::new();
        state.toggle_page();
        let kb = build_keyboard(&mut t, &s, &state, "登录");
        t.set_root(kb);
        let profile = Screen::new(1264, 1680, 300).unwrap();
        let text = TextEngine::new(Fonts::embedded());
        let mut ui = Ui::with_screen(t, text, profile);
        ui.layout();
        let dot = action::KEY_BASE + '.' as u32;
        let at = action::KEY_BASE + '@' as u32;
        for action in [dot, at] {
            let found = (0..ui.tree.len())
                .map(|i| NodeId(i as u32))
                .any(|n| ui.tree.node(n).action == Some(action));
            assert!(found, "no key for action {action} on the symbol page");
        }
    }

    fn load_cjk_fonts_for_test() -> Fonts {
        let mut fonts = Fonts::embedded();
        let candidates = [
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/PingFang.ttc",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(face) = fonts.add_face(crate::text::FontData::Shared(
                    std::sync::Arc::new(bytes),
                )) {
                    if let Some(family) =
                        fonts.add_family("CJK-QA", [Some(face), None, None, None])
                    {
                        fonts.add_fallback(family);
                        break;
                    }
                }
            }
        }
        fonts
    }

    fn find_action_rect(ui: &Ui, target: ActionId) -> Rect {
        for i in 0..ui.tree.len() {
            let id = NodeId(i as u32);
            if ui.tree.node(id).action == Some(target) {
                return ui.tree.rect(id);
            }
        }
        panic!("action {target} not found in UI tree");
    }

    fn hit_test_action(ui: &Ui, target: ActionId) -> ActionId {
        let r = find_action_rect(ui, target);
        let pt = crate::geom::Point {
            x: r.x + r.w / 2,
            y: r.y + r.h / 2,
        };
        let hit_node = match ui.tree.hit(pt) {
            crate::tree::Hit::Target(n) => n,
            other => panic!(
                "hit({pt:?}) missed center of action {target} ({r:?}), got {other:?}"
            ),
        };
        let hit_act = ui
            .tree
            .node(hit_node)
            .action
            .unwrap_or_else(|| panic!("hit node {hit_node:?} has no action"));
        assert_eq!(
            hit_act, target,
            "hit at center {pt:?} of {target} hit wrong action {hit_act}"
        );
        hit_act
    }

    fn save_png(canvas: &crate::canvas::Canvas, path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create qa screenshot dir");
        }
        let file = std::fs::File::create(path).expect("create png file");
        let writer = std::io::BufWriter::new(file);
        let mut encoder = png::Encoder::new(writer, canvas.width, canvas.height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut png_writer = encoder.write_header().expect("write png header");
        png_writer
            .write_image_data(&canvas.pixels)
            .expect("write png data");
    }

    #[test]
    fn fb10_e2e_hit_test_scheme_buttons_and_phrases_ko2_and_pw2() {
        use crate::screens::readest_login::{self, ReadestLoginState};
        use crate::screens::search::{self, SearchIndex};
        use crate::status::StatusLine;

        let profiles = [
            ("KO2", Screen::new(1264, 1680, 300).unwrap()),
            ("PW2", Screen::new(758, 1024, 212).unwrap()),
        ];

        for (name, profile) in profiles {
            let mut styles = Styles::new(FamilyId(0));
            styles.density = profile.density;
            let index = SearchIndex::build(&[]);
            let status = StatusLine::default();
            let mut kb_state = KeyboardState::new();

            let build_search_ui = |kb: &KeyboardState| {
                let mut t = Tree::new();
                let (root, search_ui) = search::build_search_screen(
                    &mut t,
                    &styles,
                    &[],
                    &mut |_| None,
                    &index,
                    kb,
                    &status,
                );
                t.set_root(root);
                let mut ui = Ui::with_screen(t, TextEngine::new(load_cjk_fonts_for_test()), profile);
                ui.layout();
                (ui, search_ui)
            };

            // 1. Tap Xiaohe -> Ziranma -> Full via hit_test + real SearchUi::handle_action
            let (ui, mut search_ui) = build_search_ui(&kb_state);
            let act = hit_test_action(&ui, action::SCHEME_XIAOHE);
            search_ui.handle_action(act);
            kb_state = search_ui.keyboard;
            assert_eq!(
                kb_state.scheme,
                PinyinScheme::Xiaohe,
                "{name}: Xiaohe button click failed"
            );

            let (ui, mut search_ui) = build_search_ui(&kb_state);
            let act = hit_test_action(&ui, action::SCHEME_ZIRANMA);
            search_ui.handle_action(act);
            kb_state = search_ui.keyboard;
            assert_eq!(
                kb_state.scheme,
                PinyinScheme::Ziranma,
                "{name}: Ziranma button click failed"
            );

            let (ui, mut search_ui) = build_search_ui(&kb_state);
            let act = hit_test_action(&ui, action::SCHEME_FULL);
            search_ui.handle_action(act);
            kb_state = search_ui.keyboard;
            assert_eq!(
                kb_state.scheme,
                PinyinScheme::Full,
                "{name}: Full button click failed"
            );

            // Also verify ReadestLoginState routes SCHEME_* actions
            let mut login_state = ReadestLoginState::new();
            let mut lt = Tree::new();
            let lroot =
                readest_login::build_readest_login_screen(&mut lt, &styles, &login_state, &status);
            lt.set_root(lroot);
            let mut lui = Ui::with_screen(lt, TextEngine::new(Fonts::embedded()), profile);
            lui.layout();
            let lact = hit_test_action(&lui, action::SCHEME_XIAOHE);
            login_state.handle_action(lact);
            assert_eq!(
                login_state.keyboard.scheme,
                PinyinScheme::Xiaohe,
                "{name}: ReadestLoginState Xiaohe click failed"
            );

            // 2. Full Pinyin: tap 'n' 'i' 'h' 'a' 'o' -> top candidate "你好" -> tap candidate -> committed "你好"
            for ch in ['n', 'i', 'h', 'a', 'o'] {
                let (ui, mut search_ui) = build_search_ui(&kb_state);
                let act = hit_test_action(&ui, action::KEY_BASE + ch as ActionId);
                search_ui.handle_action(act);
                kb_state = search_ui.keyboard;
            }
            assert_eq!(
                kb_state.all_candidates.first().map(String::as_str),
                Some("你好"),
                "{name}: Full Pinyin 'nihao' should have '你好' first, got {:?}",
                &kb_state.all_candidates[..kb_state.all_candidates.len().min(5)]
            );
            if name == "KO2" {
                let (mut ui, _) = build_search_ui(&kb_state);
                ui.render_clean();
                save_png(
                    ui.screen(),
                    std::path::Path::new(
                        "/Volumes/jasonchen/MyVault/Projects/readest墨水屏/_control/qa/FB-10/ko2_ime_nihao_full.png",
                    ),
                );
            }

            let (ui, mut search_ui) = build_search_ui(&kb_state);
            let cand_act = hit_test_action(&ui, action::CAND_BASE);
            search_ui.handle_action(cand_act);
            kb_state = search_ui.keyboard;
            assert_eq!(kb_state.committed, "你好");

            // 3. Xiaohe Shuangpin: switch via hit_test, tap 'n' 'i' 'h' 'c' -> "你好"; tap 'u' 'l' -> "双"
            kb_state.clear();
            let (ui, mut search_ui) = build_search_ui(&kb_state);
            let act = hit_test_action(&ui, action::SCHEME_XIAOHE);
            search_ui.handle_action(act);
            kb_state = search_ui.keyboard;
            assert_eq!(kb_state.scheme, PinyinScheme::Xiaohe);

            for ch in ['n', 'i', 'h', 'c'] {
                let (ui, mut search_ui) = build_search_ui(&kb_state);
                let act = hit_test_action(&ui, action::KEY_BASE + ch as ActionId);
                search_ui.handle_action(act);
                kb_state = search_ui.keyboard;
            }
            assert!(
                kb_state.all_candidates.iter().any(|s| s == "你好"),
                "{name}: Xiaohe 'nihc' should contain '你好', got {:?}",
                &kb_state.all_candidates[..kb_state.all_candidates.len().min(5)]
            );
            if name == "KO2" {
                let (mut ui, _) = build_search_ui(&kb_state);
                ui.render_clean();
                save_png(
                    ui.screen(),
                    std::path::Path::new(
                        "/Volumes/jasonchen/MyVault/Projects/readest墨水屏/_control/qa/FB-10/ko2_ime_xiaohe_active.png",
                    ),
                );
            }

            kb_state.clear();
            for ch in ['u', 'l'] {
                let (ui, mut search_ui) = build_search_ui(&kb_state);
                let act = hit_test_action(&ui, action::KEY_BASE + ch as ActionId);
                search_ui.handle_action(act);
                kb_state = search_ui.keyboard;
            }
            assert!(
                kb_state.all_candidates.iter().any(|s| s == "双"),
                "{name}: Xiaohe 'ul' should contain '双'"
            );

            // 4. Ziranma Shuangpin: switch via hit_test, tap 'n' 'i' 'h' 'k' -> "你好"
            kb_state.clear();
            let (ui, mut search_ui) = build_search_ui(&kb_state);
            let act = hit_test_action(&ui, action::SCHEME_ZIRANMA);
            search_ui.handle_action(act);
            kb_state = search_ui.keyboard;
            assert_eq!(kb_state.scheme, PinyinScheme::Ziranma);

            for ch in ['n', 'i', 'h', 'k'] {
                let (ui, mut search_ui) = build_search_ui(&kb_state);
                let act = hit_test_action(&ui, action::KEY_BASE + ch as ActionId);
                search_ui.handle_action(act);
                kb_state = search_ui.keyboard;
            }
            assert!(
                kb_state.all_candidates.iter().any(|s| s == "你好"),
                "{name}: Ziranma 'nihk' should contain '你好', got {:?}",
                &kb_state.all_candidates[..kb_state.all_candidates.len().min(5)]
            );
            if name == "KO2" {
                let (mut ui, _) = build_search_ui(&kb_state);
                ui.render_clean();
                save_png(
                    ui.screen(),
                    std::path::Path::new(
                        "/Volumes/jasonchen/MyVault/Projects/readest墨水屏/_control/qa/FB-10/ko2_ime_ziranma_active.png",
                    ),
                );
            }
        }
    }
}
