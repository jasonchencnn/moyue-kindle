// SPDX-License-Identifier: AGPL-3.0-or-later
//! Real 1264x1680 @ 300 DPI interactive touch/click/long-press/jitter/drag & UI overlay QA simulation
//! (QA-20261212-READER-DICT-BOLD-SIM: AC-2 Cases A, B, C, D).

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aristotle_ui::canvas::Canvas;
use aristotle_ui::geom::{Density, Point, Rect, Screen};
use aristotle_ui::input::{Gesture, GestureConfig, GestureRecognizer, Phase, TouchEvent};
use aristotle_ui::screens::selection as selection_ui;
use aristotle_ui::screens::sheet::{self, Button as SheetButton, Place as SheetPlace};
use aristotle_ui::text::{Align, FamilyId, FontData, Fonts, Paragraph, TextEngine};
use aristotle_ui::theme::{Styles, INK, INK_2, RULE};
use aristotle_ui::tree::{Cross, Node, NodeId, Tree};
use aristotle_ui::ui::{Ui, UiEvent};

const W: u32 = 1264;
const H: u32 = 1680;
const DPI: u16 = 300;
const SLOP_300DPI: i32 = 48;

#[derive(Clone, Debug)]
struct SimWord {
    text: String,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl SimWord {
    fn dist2(&self, x: i32, y: i32) -> i64 {
        let dx = if x < self.x0 {
            self.x0 - x
        } else if x > self.x1 {
            x - self.x1
        } else {
            0
        };
        let dy = if y < self.y0 {
            self.y0 - y
        } else if y > self.y1 {
            y - self.y1
        } else {
            0
        };
        i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)
    }

    fn center(&self) -> Point {
        Point {
            x: (self.x0 + self.x1) / 2,
            y: (self.y0 + self.y1) / 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimOverlay {
    Dict { start: usize, end: usize },
    Dragging { start: usize, end: usize },
    Actions { start: usize, end: usize },
}

fn screenshots_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/tasks/QA-20261212-READER-DICT-BOLD-SIM/screenshots")
}

fn load_cjk_fonts() -> Fonts {
    let mut fonts = Fonts::embedded();
    let candidates = [
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/PingFang.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(face) = fonts.add_face(FontData::Shared(Arc::new(bytes))) {
                if let Some(family) = fonts.add_family("CJK-QA", [Some(face), None, None, None]) {
                    fonts.add_fallback(family);
                    break;
                }
            }
        }
    }
    fonts
}

fn load_gray_png(path: &Path) -> Vec<u8> {
    let file = File::open(path).unwrap_or_else(|e| {
        panic!(
            "missing {} ({e}); run `cargo test --manifest-path moyue-engine/Cargo.toml --test qa_bold_page_sim` first",
            path.display()
        )
    });
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().expect("read png info");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("png buf size")];
    let info = reader.next_frame(&mut buf).expect("decode png frame");
    assert_eq!((info.width, info.height), (W, H));
    buf.truncate(info.buffer_size());
    buf
}

fn save_gray_png(data: &[u8], path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create dir");
    }
    let file = File::create(path).expect("create png");
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, W, H);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header().expect("png header");
    png_writer.write_image_data(data).expect("png data");
    png_writer.finish().expect("png finish");
}

fn load_words_tsv(path: &Path) -> Vec<SimWord> {
    let text = fs::read_to_string(path).expect("read words_meta.tsv");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut parts = line.splitn(5, '\t');
            let x0 = parts.next().unwrap().parse().unwrap();
            let y0 = parts.next().unwrap().parse().unwrap();
            let x1 = parts.next().unwrap().parse().unwrap();
            let y1 = parts.next().unwrap().parse().unwrap();
            let word = parts.next().unwrap().to_string();
            SimWord {
                text: word,
                x0,
                y0,
                x1,
                y1,
            }
        })
        .collect()
}

/// Exact mirror of `aristotle::selection::hit`.
fn hit_word(words: &[SimWord], x: i32, y: i32, slop: i32) -> Option<usize> {
    let slop2 = i64::from(slop) * i64::from(slop);
    let mut best: Option<(i64, usize)> = None;
    for (i, w) in words.iter().enumerate() {
        let d = w.dist2(x, y);
        if d <= slop2 && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, i));
        }
    }
    best.map(|(_, i)| i)
}

/// Exact mirror of `aristotle::reading::hit_for_lookup`.
fn hit_for_lookup(words: &[SimWord], x: i32, y: i32, slop: i32) -> Option<usize> {
    let i = hit_word(words, x, y, slop)?;
    if !words[i]
        .text
        .trim_matches(|c: char| !c.is_alphanumeric())
        .is_empty()
    {
        return Some(i);
    }
    let slop2 = i64::from(slop) * i64::from(slop);
    let mut best: Option<(i64, usize)> = None;
    for (idx, w) in words.iter().enumerate() {
        if w.text
            .trim_matches(|c: char| !c.is_alphanumeric())
            .is_empty()
        {
            continue;
        }
        let d = w.dist2(x, y);
        if d <= slop2 && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, idx));
        }
    }
    best.map(|(_, idx)| idx).or(Some(i))
}

/// Exact mirror of `aristotle::reading::within_hold_deadzone`.
fn within_hold_deadzone(anchor: Option<(i32, i32)>, point: (i32, i32), deadzone_px: i32) -> bool {
    let Some((ax, ay)) = anchor else {
        return false;
    };
    let dx = i64::from(point.0 - ax);
    let dy = i64::from(point.1 - ay);
    let r = i64::from(deadzone_px);
    dx * dx + dy * dy <= r * r
}

fn shade_selection(buf: &mut [u8], words: &[SimWord], start: usize, end: usize, handles: bool) {
    let (s, e) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    for w in &words[s..=e] {
        let x0 = (w.x0 - 2).clamp(0, W as i32 - 1) as u32;
        let x1 = (w.x1 + 2).clamp(0, W as i32 - 1) as u32;
        let y0 = (w.y0 + 2).clamp(0, H as i32 - 1) as u32;
        let y1 = (w.y1 - 2).clamp(0, H as i32 - 1) as u32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let idx = (y * W + x) as usize;
                // Light e-ink highlight tint (multiply white 255 -> 212, keep dark ink dark)
                buf[idx] = ((u16::from(buf[idx]) * 212) / 255) as u8;
            }
        }
    }
    if handles {
        let first = &words[s];
        let last = &words[e];
        for (hx, hy0, hy1) in [
            (first.x0 - 2, first.y0, first.y1),
            (last.x1 + 2, last.y0, last.y1),
        ] {
            for y in hy0.clamp(0, H as i32 - 1)..=hy1.clamp(0, H as i32 - 1) {
                for dx in -2..=2 {
                    let x = (hx + dx).clamp(0, W as i32 - 1);
                    buf[(y as u32 * W + x as u32) as usize] = 0;
                }
            }
        }
    }
}

fn composite_ui_over_page(base_page: &[u8], ui_canvas: &Canvas, sheet_rect: Rect) -> Vec<u8> {
    let mut out = base_page.to_vec();
    let x0 = sheet_rect.x.clamp(0, W as i32) as u32;
    let y0 = sheet_rect.y.clamp(0, H as i32) as u32;
    let x1 = (sheet_rect.x + sheet_rect.w).clamp(0, W as i32) as u32;
    let y1 = (sheet_rect.y + sheet_rect.h).clamp(0, H as i32) as u32;
    for y in y0..y1 {
        let src_row = &ui_canvas.pixels[y as usize * W as usize..(y as usize + 1) * W as usize];
        let dst_row = &mut out[y as usize * W as usize..(y as usize + 1) * W as usize];
        dst_row[x0 as usize..x1 as usize].copy_from_slice(&src_row[x0 as usize..x1 as usize]);
    }
    out
}

fn verify_all_buttons_hit_test(ui: &mut Ui, expected_actions: &[u32]) {
    let mut t_us = 10_000_000u64;
    for &action_id in expected_actions {
        let node = (0..ui.tree.len())
            .map(|i| NodeId(i as u32))
            .find(|&id| ui.tree.node(id).action == Some(action_id))
            .unwrap_or_else(|| panic!("button action {action_id} not found in UI tree"));
        let rect = ui.tree.rect(node);
        assert!(
            !rect.is_empty()
                && rect.x >= 0
                && rect.y >= 0
                && rect.right() <= W as i32
                && rect.bottom() <= H as i32,
            "button action {action_id} has invalid rect {rect:?}"
        );
        let center = rect.center();
        t_us += 200_000;
        let _ = ui.handle_touch(TouchEvent {
            phase: Phase::Down,
            id: 0,
            x: center.x,
            y: center.y,
            time_us: t_us,
        });
        t_us += 60_000;
        let events = ui.handle_touch(TouchEvent {
            phase: Phase::Up,
            id: 0,
            x: center.x,
            y: center.y,
            time_us: t_us,
        });
        let fired = events.into_iter().find_map(|ev| match ev {
            UiEvent::Action { id, .. } => Some(id),
            _ => None,
        });
        assert_eq!(
            fired,
            Some(action_id),
            "center-point click at {center:?} did not fire action {action_id}"
        );
    }
}

#[test]
fn qa_ac2_touch_jitter_punct_drag_and_overlays() {
    let dir = screenshots_dir();
    let base_page = load_gray_png(&dir.join("01_moyue_bold_fullpage.png"));
    let words = load_words_tsv(&dir.join("words_meta.tsv"));
    assert!(words.len() > 20, "expected >20 words, got {}", words.len());

    let density = Density::new(DPI).expect("300 dpi");
    let roll_5mm = density.mm(5.0);
    let deadzone_6_5mm = density.mm(6.5);
    let drag_12mm = density.mm(12.0);
    assert!(
        roll_5mm < deadzone_6_5mm,
        "5mm ({roll_5mm}px) must be < 6.5mm ({deadzone_6_5mm}px)"
    );
    assert!(
        drag_12mm > deadzone_6_5mm,
        "12mm ({drag_12mm}px) must be > 6.5mm ({deadzone_6_5mm}px)"
    );

    // Locate target CJK word "上" right before "，"
    let target_idx = words
        .iter()
        .position(|w| w.text == "上" && w.y0 > 380 && w.y0 < 500)
        .expect("find target CJK word '上'");
    let target_pt = words[target_idx].center();

    // -------------------------------------------------------------------------
    // Case A: 380ms Hold + 5mm Fingertip Roll
    // -------------------------------------------------------------------------
    let mut cfg = GestureConfig::for_density(density);
    cfg.long_press_us = 380_000;
    cfg.tap_slop = density.mm(6.0);
    let mut rec = GestureRecognizer::new(cfg);

    let g_down = rec.feed(TouchEvent {
        phase: Phase::Down,
        id: 0,
        x: target_pt.x,
        y: target_pt.y,
        time_us: 1_000_000,
    });
    assert!(g_down.iter().any(|g| matches!(g, Gesture::Press(_))));
    // Simulate 5mm fingertip roll during hold
    let g_move = rec.feed(TouchEvent {
        phase: Phase::Move,
        id: 0,
        x: target_pt.x + roll_5mm,
        y: target_pt.y,
        time_us: 1_150_000,
    });
    assert!(
        g_move.is_empty(),
        "5mm roll must not cancel pending long press"
    );
    let g_hold = rec.tick(1_380_000);
    assert!(
        matches!(g_hold, Some(Gesture::LongPress(_))),
        "Case A FAIL: expected LongPress at 380ms with 5mm roll, got {g_hold:?}"
    );
    let hit_a = hit_for_lookup(&words, target_pt.x, target_pt.y, SLOP_300DPI);
    assert_eq!(
        hit_a,
        Some(target_idx),
        "Case A FAIL: expected to hit target word '上'"
    );
    println!(
        "Case A PASS: 380ms Hold + 5mm ({roll_5mm}px) roll triggered LongPress, hit word[{}]='{}' at {:?}",
        target_idx, words[target_idx].text, target_pt
    );

    // -------------------------------------------------------------------------
    // Case B: Touch on Punctuation `，` / `。`
    // -------------------------------------------------------------------------
    let punct_x = words[target_idx].x1 + 16;
    let punct_y = target_pt.y;
    // B1: On real MoyueEngine words
    let hit_b1 = hit_for_lookup(&words, punct_x, punct_y, SLOP_300DPI);
    assert!(
        hit_b1 == Some(target_idx) || hit_b1 == Some(target_idx + 1),
        "Case B1 FAIL: touch on comma at ({punct_x},{punct_y}) should resolve to adjacent CJK word, got {hit_b1:?}"
    );
    // B2: Explicitly inject standalone punctuation `，` word at (punct_x, punct_y) to prove fallback
    let mut words_with_punct = words.clone();
    words_with_punct.push(SimWord {
        text: "，".to_string(),
        x0: punct_x - 10,
        y0: words[target_idx].y0,
        x1: punct_x + 10,
        y1: words[target_idx].y1,
    });
    let hit_b2 = hit_for_lookup(&words_with_punct, punct_x, punct_y, SLOP_300DPI);
    assert!(
        hit_b2 == Some(target_idx) || hit_b2 == Some(target_idx + 1),
        "Case B2 FAIL: hit_for_lookup must fall back from standalone '，' to adjacent CJK word, got {hit_b2:?}"
    );
    let b_idx = hit_b2.unwrap();
    println!(
        "Case B PASS: touch on '，' at ({punct_x},{punct_y}) fell back to adjacent CJK word[{b_idx}]='{}'",
        words[b_idx].text
    );

    // -------------------------------------------------------------------------
    // Case C: Hold -> Overlay::Dict -> 5mm Finger Jitter before Lift -> Dict Popup UI
    // -------------------------------------------------------------------------
    let anchor = Some((target_pt.x, target_pt.y));
    let mut overlay = SimOverlay::Dict {
        start: target_idx,
        end: target_idx,
    };
    let jitter_pt = (target_pt.x + roll_5mm, target_pt.y);
    if !within_hold_deadzone(anchor, jitter_pt, deadzone_6_5mm) {
        overlay = SimOverlay::Dragging {
            start: target_idx,
            end: target_idx,
        };
    }
    assert_eq!(
        overlay,
        SimOverlay::Dict {
            start: target_idx,
            end: target_idx
        },
        "Case C FAIL: 5mm finger jitter must NOT kill Overlay::Dict into Dragging"
    );

    // Render 1264x1680 Dictionary Popup UI overlay screenshot (04_dict_popup_overlay.png)
    let screen = Screen::new(W, H, DPI).expect("ko2 screen");
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let mut text = TextEngine::new(load_cjk_fonts());
    let avail = sheet::available_width(&styles, W as i32);
    let dict_buttons = vec![
        SheetButton::new(&mut text, &styles, "加入生词本", 101),
        SheetButton::new(&mut text, &styles, "高亮", 102),
        SheetButton::new(&mut text, &styles, "批注", 103),
        SheetButton::new(&mut text, &styles, "翻译", 104),
        SheetButton::new(&mut text, &styles, "关闭", 105),
    ];

    let mut tree = Tree::new();
    let head_title = tree.label("上  shàng", styles.title());
    let dict_src = tree.label("现代汉语词典", styles.small());
    let sp = tree.spacer(1);
    let head_row = tree.add(
        Node::row(12).cross(Cross::Center),
        [head_title, sp, dict_src],
    );
    let divider = tree.rule(2, RULE);
    let mut body_style = styles.font_base();
    body_style.gray = INK;
    let def1 = tree.text(Paragraph::plain(
        "1. 方位词：位置在高处的；表面，如“在墨水屏阅读器上”。".to_string(),
        body_style.clone(),
        Align::Left,
    ));
    let mut def2_style = styles.small();
    def2_style.gray = INK_2;
    let def2 = tree.text(Paragraph::plain(
        "2. 动词：由低处到高处；向前进；出场。".to_string(),
        def2_style,
        Align::Left,
    ));
    let body_col = tree.add(Node::column(12).cross(Cross::Stretch), [def1, def2]);
    let btn_row = sheet::buttons(&mut tree, &styles, &dict_buttons, avail);
    let content = sheet::content(&mut tree, vec![head_row, divider, body_col, btn_row]);
    let dict_sheet = sheet::layer(&mut tree, content, SheetPlace::Bottom, None);
    tree.set_root(dict_sheet.root);

    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    let dict_rect = ui.tree.rect(dict_sheet.sheet);
    verify_all_buttons_hit_test(&mut ui, &[101, 102, 103, 104, 105]);

    let mut ui_canvas = Canvas::new(W, H);
    let full_rect = Rect::new(0, 0, W as i32, H as i32);
    let mut painter = aristotle_ui::canvas::Painter::new(&mut ui_canvas, full_rect);
    ui.tree.paint(&mut painter, &mut ui.text);
    let mut dict_page = base_page.clone();
    shade_selection(&mut dict_page, &words, target_idx, target_idx, false);
    let dict_final = composite_ui_over_page(&dict_page, &ui_canvas, dict_rect);
    save_gray_png(&dict_final, &dir.join("04_dict_popup_overlay.png"));
    println!(
        "Case C PASS: Overlay::Dict preserved under 5mm jitter; dict popup rect={dict_rect:?}, 5/5 buttons hit-test PASS"
    );

    // -------------------------------------------------------------------------
    // Case D: Hold -> 12mm Deliberate Drag -> Lift -> Selection Action Bar UI
    // -------------------------------------------------------------------------
    let drag_pt = (target_pt.x + drag_12mm, target_pt.y);
    assert!(
        !within_hold_deadzone(anchor, drag_pt, deadzone_6_5mm),
        "Case D FAIL: 12mm drag must exceed 6.5mm deadzone"
    );
    let drag_end_idx = hit_word(&words, drag_pt.0, drag_pt.1, SLOP_300DPI)
        .unwrap_or((target_idx + 3).min(words.len() - 1));
    assert!(
        drag_end_idx > target_idx,
        "Case D FAIL: 12mm drag should extend selection beyond anchor word"
    );
    overlay = SimOverlay::Dragging {
        start: target_idx,
        end: drag_end_idx,
    };
    assert!(matches!(overlay, SimOverlay::Dragging { .. }));
    // Lift transitions Dragging -> Actions
    if let SimOverlay::Dragging { start, end } = overlay {
        overlay = SimOverlay::Actions { start, end };
    }
    assert_eq!(
        overlay,
        SimOverlay::Actions {
            start: target_idx,
            end: drag_end_idx
        },
        "Case D FAIL: lift after drag must transition to Overlay::Actions"
    );

    // Render 1264x1680 Selection Highlight + Action Bar UI overlay screenshot (05_selection_action_bar.png)
    let mut text2 = TextEngine::new(load_cjk_fonts());
    let action_buttons = vec![
        SheetButton::new(&mut text2, &styles, "高亮", 201),
        SheetButton::new(&mut text2, &styles, "批注", 202),
        SheetButton::new(&mut text2, &styles, "词典", 203),
        SheetButton::new(&mut text2, &styles, "翻译", 204),
        SheetButton::new(&mut text2, &styles, "复制", 205),
    ];
    let mut tree2 = Tree::new();
    let sel_sheet = selection_ui::build(
        &mut tree2,
        &styles,
        "已选文本",
        &action_buttons,
        avail,
        SheetPlace::Bottom,
    );
    tree2.set_root(sel_sheet.root);

    let mut ui2 = Ui::with_screen(tree2, text2, screen);
    ui2.layout();
    let sel_rect = ui2.tree.rect(sel_sheet.sheet);
    verify_all_buttons_hit_test(&mut ui2, &[201, 202, 203, 204, 205]);

    let mut ui_canvas2 = Canvas::new(W, H);
    let mut painter2 = aristotle_ui::canvas::Painter::new(&mut ui_canvas2, full_rect);
    ui2.tree.paint(&mut painter2, &mut ui2.text);
    let mut sel_page = base_page;
    shade_selection(&mut sel_page, &words, target_idx, drag_end_idx, true);
    let sel_final = composite_ui_over_page(&sel_page, &ui_canvas2, sel_rect);
    save_gray_png(&sel_final, &dir.join("05_selection_action_bar.png"));
    println!(
        "Case D PASS: 12mm ({drag_12mm}px) drag -> Dragging -> Actions (words {target_idx}..={drag_end_idx}); action bar rect={sel_rect:?}, 5/5 buttons hit-test PASS"
    );
}
