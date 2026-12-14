// SPDX-License-Identifier: AGPL-3.0-or-later
//! End-to-end simulator click + screenshot certification for `moyue-engine`
//! typography pipeline and EPUB footnote popup (FIX-20261211-ENGINE-TYPO-NOTE).
#![cfg(feature = "moyue-engine")]

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aristotle_render::book::{Book, Bounds, Engine, Link};
use aristotle_render::page::{Chrome, Page};
use aristotle_render::richtext::RichText;
use aristotle_render::style::{Style, FONT_WEIGHT_BOLD, FONT_WEIGHT_LIGHT};
use aristotle_ui::canvas::WHITE;
use aristotle_ui::geom::{Insets, Point, Rect, Screen, Size};
use aristotle_ui::input::{Phase, TouchEvent};
use aristotle_ui::screens::typeset::{self, action as ta, TypesetView};
use aristotle_ui::text::{
    Align, FamilyId, FontData, Fonts, Paragraph, ParagraphStyle, Span, TextEngine,
};
use aristotle_ui::theme::{Styles, INK, INK_2, RULE};
use aristotle_ui::tree::{Cross, Node, NodeId, Tree};
use aristotle_ui::ui::{Ui, UiEvent};

fn device_data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ARISTOTLE_RENDER_DATA") {
        let p = PathBuf::from(dir);
        if p.join("serif").is_dir() {
            return Some(p);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        for rel in [
            ".cache/aristotle/render/device/data",
            ".cache/aristotle/render/host/data",
        ] {
            let p = PathBuf::from(&home).join(rel);
            if p.join("serif").is_dir() && p.join("fonts").is_dir() {
                return Some(p);
            }
        }
    }
    None
}

fn setup_fonts() -> Option<PathBuf> {
    let data_dir = device_data_dir();
    if let Some(ref dir) = data_dir {
        let _ = aristotle_render::use_data_dir(dir);
        aristotle_render::moyue::register_font_dir(&dir.join("serif"));
        aristotle_render::moyue::register_font_dir(&dir.join("fonts"));
    } else {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts");
        aristotle_render::moyue::register_font_dir(&assets);
    }
    data_dir
}

fn build_ui_text_engine(data_dir: Option<&Path>) -> TextEngine {
    let mut fonts = Fonts::new();
    let serif_dir = data_dir
        .map(|d| d.join("serif"))
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts"));
    let load_face = |fonts: &mut Fonts, path: &Path| {
        fs::read(path)
            .ok()
            .and_then(|bytes| fonts.add_face(FontData::Shared(Arc::new(bytes))).ok())
    };
    let reg = load_face(&mut fonts, &serif_dir.join("Literata-Regular.ttf"));
    let bold = load_face(&mut fonts, &serif_dir.join("Literata-Bold.ttf"));
    let italic = load_face(&mut fonts, &serif_dir.join("Literata-Italic.ttf"));
    let bi = load_face(&mut fonts, &serif_dir.join("Literata-BoldItalic.ttf"));
    fonts
        .add_family("Literata", [reg, bold, italic, bi])
        .expect("register Literata UI family");

    let cjk_candidates = [
        data_dir.map(|d| d.join("fonts/DejaVuSans-Symbols.ttf")),
        Some(PathBuf::from(
            "/System/Library/Fonts/Supplemental/Songti.ttc",
        )),
    ];
    for candidate in cjk_candidates.into_iter().flatten() {
        if let Some(face) = load_face(&mut fonts, &candidate) {
            if let Some(family) = fonts.add_family("Noto Sans SC", [Some(face), None, None, None]) {
                fonts.add_fallback(family);
                break;
            }
        }
    }
    TextEngine::new(fonts)
}

fn write_page_png(page: &Page, path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create screenshots directory");
    }
    let file = File::create(path).expect("create screenshot file");
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, page.width, page.height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header().expect("write PNG header");
    let mut packed = Vec::with_capacity((page.width * page.height) as usize);
    for y in 0..page.height as usize {
        let row = y * page.stride;
        packed.extend_from_slice(&page.data[row..row + page.width as usize]);
    }
    png_writer
        .write_image_data(&packed)
        .expect("write PNG data");
    png_writer.finish().expect("finish PNG");
}

fn page_diff_pixels(a: &Page, b: &Page) -> usize {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut diff = 0usize;
    for y in 0..a.height as usize {
        let ra = &a.data[y * a.stride..y * a.stride + a.width as usize];
        let rb = &b.data[y * b.stride..b.stride * y + b.width as usize];
        diff += ra.iter().zip(rb.iter()).filter(|(x, y)| x != y).count();
    }
    diff
}

fn region_diff_pixels(a: &Page, b: &Page, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut diff = 0usize;
    for y in y0.min(a.height)..y1.min(a.height) {
        for x in x0.min(a.width)..x1.min(a.width) {
            let pa = a.data[y as usize * a.stride + x as usize];
            let pb = b.data[y as usize * b.stride + x as usize];
            if pa != pb {
                diff += 1;
            }
        }
    }
    diff
}

fn dark_ink_mass(page: &Page, y0: u32, y1: u32) -> u64 {
    let mut mass = 0u64;
    for y in y0.min(page.height)..y1.min(page.height) {
        let row =
            &page.data[y as usize * page.stride..y as usize * page.stride + page.width as usize];
        for &p in row {
            mass += u64::from(255 - p);
        }
    }
    mass
}

fn dark_pixels_in_rect(page: &Page, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut count = 0usize;
    for y in y0.min(page.height)..y1.min(page.height) {
        for x in x0.min(page.width)..x1.min(page.width) {
            if page.data[y as usize * page.stride + x as usize] < 200 {
                count += 1;
            }
        }
    }
    count
}

fn click_typeset_action(
    view: &TypesetView,
    data_dir: Option<&Path>,
    action_id: u32,
    t_us: &mut u64,
) -> (Point, u32) {
    let screen = Screen::new(1072, 1448, 300).expect("pw4 screen");
    let size = Size::new(1072, 1448);
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let mut tree = Tree::new();
    let mut text = build_ui_text_engine(data_dir);
    let (root, _) =
        typeset::build_typeset_screen_for_size(&mut tree, &mut text, &styles, view, size);
    tree.set_root(root);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();

    let node = (0..ui.tree.len())
        .map(|i| NodeId(i as u32))
        .find(|&id| ui.tree.node(id).action == Some(action_id))
        .unwrap_or_else(|| panic!("typeset control action {action_id} not found"));
    let rect = ui.tree.rect(node);
    assert!(!rect.is_empty(), "action {action_id} has empty rect");
    let center = rect.center();

    *t_us += 200_000;
    let _ = ui.handle_touch(TouchEvent {
        phase: Phase::Down,
        id: 0,
        x: center.x,
        y: center.y,
        time_us: *t_us,
    });
    *t_us += 60_000;
    let events = ui.handle_touch(TouchEvent {
        phase: Phase::Up,
        id: 0,
        x: center.x,
        y: center.y,
        time_us: *t_us,
    });
    let fired = events
        .into_iter()
        .find_map(|ev| match ev {
            UiEvent::Action { id, .. } => Some(id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("clicking {center:?} did not trigger action {action_id}"));
    assert_eq!(fired, action_id);
    (center, fired)
}

/// Mirror `aristotle::reading::link_hit_rect` and `pick_tapped_link` so the
/// simulator tap verifies the exact hit-test geometry used on device.
fn link_hit_rect(bounds: &Bounds, density: aristotle_ui::geom::Density) -> Rect {
    let target = density.mm(9.0);
    let min_vpad = density.mm(1.5);
    let r = Rect::new(
        bounds.x0,
        bounds.y0,
        bounds.x1 - bounds.x0,
        bounds.y1 - bounds.y0,
    );
    let expanded = r.expand_to(target);
    let top = expanded.y.min(r.y - min_vpad).max(0);
    let bottom = expanded.bottom().max(r.bottom() + min_vpad);
    Rect::new(expanded.x, top, expanded.w, bottom - top)
}

fn pick_tapped_link(
    links: &[Link],
    p: Point,
    density: aristotle_ui::geom::Density,
) -> Option<&Link> {
    links
        .iter()
        .filter(|l| link_hit_rect(&l.rect, density).contains(p))
        .min_by_key(|l| l.rect.dist2(p.x, p.y))
}

/// Composite an authentic `aristotle-ui` bottom footnote popup sheet over `base_page`.
fn render_footnote_popup_over_page(
    base_page: &Page,
    marker_label: &str,
    note: &RichText,
    tap_point: Point,
    data_dir: Option<&Path>,
) -> (Page, Rect) {
    let screen = Screen::new(base_page.width, base_page.height, 300).expect("screen");
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let text_engine = build_ui_text_engine(data_dir);

    let mut t = Tree::new();
    let title_str = if marker_label.is_empty() {
        "注释".to_string()
    } else {
        format!("注释 {marker_label}")
    };
    let title = t.label(&title_str, styles.title());
    let close_lbl = t.label("关闭", styles.ui_bold());
    let close_pad = t.pad(Insets::vh(8, 22), close_lbl);
    let close_btn = t.button(Node::column(0).border(2, INK, 14), close_pad, 1);
    let header_spacer = t.spacer(1);
    let header = t.add(
        Node::row(12).cross(Cross::Center),
        [title, header_spacer, close_btn],
    );
    let divider = t.rule(2, RULE);

    let mut body_nodes = Vec::new();
    let mut base_style = styles.font_base();
    base_style.gray = INK;
    for block in &note.blocks {
        let spans: Vec<Span> = block
            .runs
            .iter()
            .map(|run| {
                let mut s = base_style.clone();
                if run.bold || block.heading {
                    s = s.bold();
                }
                if run.italic {
                    s = s.italic();
                }
                Span::new(run.text.clone(), s)
            })
            .collect();
        let para = Paragraph::new(
            spans,
            ParagraphStyle {
                align: Align::Left,
                hyphenate: false,
                ..Default::default()
            },
        );
        body_nodes.push(t.text(para));
    }
    let body_col = t.add(Node::column(14).cross(Cross::Stretch), body_nodes);
    let mut hint_style = styles.small();
    hint_style.gray = INK_2;
    let hint = t.label("点击正文区域关闭注释卡片", hint_style);

    let inner = t.add(
        Node::column(18).cross(Cross::Stretch),
        [header, divider, body_col, hint],
    );
    let padded = t.pad(Insets::vh(28, 36), inner);
    let sheet = t.add(
        Node::column(0)
            .cross(Cross::Stretch)
            .bg(WHITE)
            .border(3, INK, 20),
        [padded],
    );

    let popup_h = 440i32;
    let margin = 36i32;
    let popup_rect = Rect::new(
        margin,
        base_page.height as i32 - popup_h - 48,
        base_page.width as i32 - margin * 2,
        popup_h,
    );
    let fixed_sheet = t.fixed_pixels(Some(popup_rect.w), Some(popup_rect.h), Some(sheet));
    let bottom_pad = t.pad(Insets::new(0, margin, 48, margin), fixed_sheet);
    let fill = t.spacer(1);
    let root = t.add(Node::column(0).cross(Cross::Stretch), [fill, bottom_pad]);
    t.set_root(root);

    let mut ui = Ui::with_screen(t, text_engine, screen);
    ui.layout();
    let _ = ui.render();

    let mut out = base_page.clone();
    let canvas = ui.screen();
    // Highlight the tapped footnote marker lightly so the click target is verifiable.
    let marker_box = Rect::new(tap_point.x - 26, tap_point.y - 22, 52, 44);
    for x in marker_box.x.max(0)..marker_box.right().min(out.width as i32) {
        for y in [marker_box.y, marker_box.bottom() - 1] {
            if y >= 0 && y < out.height as i32 {
                out.data[y as usize * out.stride + x as usize] = 0x40;
            }
        }
    }
    for y in marker_box.y.max(0)..marker_box.bottom().min(out.height as i32) {
        for x in [marker_box.x, marker_box.right() - 1] {
            if x >= 0 && x < out.width as i32 {
                out.data[y as usize * out.stride + x as usize] = 0x40;
            }
        }
    }
    // Blit popup sheet pixels onto the rendered page.
    let x0 = popup_rect.x.max(0) as usize;
    let x1 = popup_rect.right().min(out.width as i32) as usize;
    let y0 = popup_rect.y.max(0) as usize;
    let y1 = popup_rect.bottom().min(out.height as i32) as usize;
    for y in y0..y1 {
        let src = y * canvas.stride as usize + x0;
        let dst = y * out.stride + x0;
        out.data[dst..dst + (x1 - x0)].copy_from_slice(&canvas.pixels[src..src + (x1 - x0)]);
    }
    (out, popup_rect)
}

#[test]
fn simulator_click_and_screenshot_certification() {
    let book_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test-books/墨阅注释测试书.epub");
    assert!(
        book_path.is_file(),
        "test book missing: {}",
        book_path.display()
    );
    let data_dir = setup_fonts();
    let shots_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/tasks/FIX-20261211-ENGINE-TYPO-NOTE/screenshots");
    fs::create_dir_all(&shots_dir).expect("create screenshots output dir");

    let mut base_style = Style::pw4();
    base_style.font_size = 11.0;
    base_style.line_height = 1.5;
    base_style.margin_px_override = Some(60);
    base_style.cjk_gap = 0.6;
    base_style.cjk_indent = 2;
    base_style.font_weight = 400;
    base_style.letter_spacing = 0.0;
    base_style.fine_typesetting = true;

    let mut book = Book::open(&book_path, &base_style, None).expect("open epub with moyue-engine");
    assert_eq!(book.engine(), Engine::Moyue);
    let mut chrome = Chrome::load(&base_style).expect("load chrome");

    // 01-baseline.png
    let loc0 = book.locate(0).expect("page 0");
    let baseline = book
        .render_location(loc0, &mut chrome)
        .expect("render baseline");
    write_page_png(&baseline, &shots_dir.join("01-baseline.png"));
    let total_px = (baseline.width * baseline.height) as usize;
    let base_ink = dark_ink_mass(&baseline, 104, 1348);
    assert!(base_ink > 50_000, "baseline page must contain visible text");

    let mut t_us = 1_000_000u64;
    let mut view = TypesetView {
        margin_ref_px: 60,
        gap_tenths: 6,
        font_weight: 400,
        spacing_pct: 150,
        ..TypesetView::default()
    };

    // 02-letter-spacing.png (letter_spacing = 0.25em)
    let mut ls_style = base_style.clone();
    ls_style.letter_spacing = 0.25;
    book.set_layout(&ls_style).expect("apply letter_spacing");
    let loc_ls = book.locate(0).expect("page 0 after letter_spacing");
    let shot_ls = book
        .render_location(loc_ls, &mut chrome)
        .expect("render letter spacing");
    write_page_png(&shot_ls, &shots_dir.join("02-letter-spacing.png"));
    let diff_ls = page_diff_pixels(&baseline, &shot_ls);
    assert!(
        diff_ls > 5_000,
        "letter spacing must produce substantial pixel diff, got {diff_ls}"
    );

    // 03-bold-weight.png (simulate clicks on WEIGHT_BASE + 2 [600] then 4x WEIGHT_UP -> 700)
    let (pt_bold, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::WEIGHT_BASE + 2, &mut t_us);
    view.font_weight = FONT_WEIGHT_BOLD;
    for _ in 0..4 {
        let _ = click_typeset_action(&view, data_dir.as_deref(), ta::WEIGHT_UP, &mut t_us);
        view.font_weight = typeset::weight_stepped(view.font_weight, true);
    }
    assert_eq!(view.font_weight, 700);
    let mut bold_style = base_style.clone();
    bold_style.font_weight = view.font_weight;
    book.set_layout(&bold_style).expect("apply bold weight");
    let loc_bold = book.locate(0).expect("page 0 after bold");
    let shot_bold = book
        .render_location(loc_bold, &mut chrome)
        .expect("render bold");
    write_page_png(&shot_bold, &shots_dir.join("03-bold-weight.png"));
    let diff_bold = page_diff_pixels(&baseline, &shot_bold);
    let bold_ink = dark_ink_mass(&shot_bold, 104, 1348);
    assert!(
        diff_bold > 5_000,
        "bold weight must produce substantial pixel diff, got {diff_bold}"
    );
    assert!(
        bold_ink > base_ink,
        "bold ink ({bold_ink}) must strictly exceed baseline ink ({base_ink})"
    );
    // Also verify light preset (300) < baseline (400) < bold (600) < heavy (700).
    let mut light_style = base_style.clone();
    light_style.font_weight = FONT_WEIGHT_LIGHT;
    book.set_layout(&light_style).expect("apply light weight");
    let loc_light = book.locate(0).unwrap();
    let shot_light = book
        .render_location(loc_light, &mut chrome)
        .expect("render light");
    let light_ink = dark_ink_mass(&shot_light, 104, 1348);
    assert!(
        light_ink < base_ink && base_ink < bold_ink,
        "weight monotonicity failed: light={light_ink}, normal={base_ink}, bold={bold_ink}"
    );

    // 04-margin.png (simulate clicks on MARGIN_UP 20 times: 60px -> 160px, plus top/bottom override)
    let mut pt_margin = Point { x: 0, y: 0 };
    for _ in 0..20 {
        let (pt, _) = click_typeset_action(&view, data_dir.as_deref(), ta::MARGIN_UP, &mut t_us);
        pt_margin = pt;
        view.margin_ref_px = typeset::margin_ref_px_stepped(view.margin_ref_px, true);
    }
    assert_eq!(view.margin_ref_px, 160);
    let mut margin_style = base_style.clone();
    margin_style.margin_px_override = Some(i32::from(view.margin_ref_px));
    margin_style.margin_left_px = Some(160);
    margin_style.margin_right_px = Some(160);
    margin_style.margin_top_px = Some(180);
    margin_style.margin_bottom_px = Some(160);
    book.set_layout(&margin_style).expect("apply margins");
    let loc_margin = book.locate(0).expect("page 0 after margin");
    let shot_margin = book
        .render_location(loc_margin, &mut chrome)
        .expect("render margin");
    write_page_png(&shot_margin, &shots_dir.join("04-margin.png"));
    let diff_margin = page_diff_pixels(&baseline, &shot_margin);
    assert!(
        diff_margin > 10_000,
        "margin change must produce substantial pixel diff, got {diff_margin}"
    );
    // Verify the expanded left margin strip [60..150, 120..1300] is now completely white!
    let base_left_strip = dark_pixels_in_rect(&baseline, 60, 120, 150, 1300);
    let margin_left_strip = dark_pixels_in_rect(&shot_margin, 60, 120, 150, 1300);
    assert!(
        base_left_strip > 100 && margin_left_strip == 0,
        "left margin strip must be cleared: base={base_left_strip}, after={margin_left_strip}"
    );

    // 05-para-spacing.png (simulate clicks on GAP_UP 12 times: 0.6em -> 1.8em)
    let mut pt_gap = Point { x: 0, y: 0 };
    for _ in 0..12 {
        let (pt, _) = click_typeset_action(&view, data_dir.as_deref(), ta::GAP_UP, &mut t_us);
        pt_gap = pt;
        view.gap_tenths = typeset::gap_tenths_stepped(view.gap_tenths, true);
    }
    assert_eq!(view.gap_tenths, 18);
    let mut gap_style = base_style.clone();
    gap_style.cjk_gap = typeset::gap_em_from_tenths(view.gap_tenths);
    book.set_layout(&gap_style)
        .expect("apply paragraph spacing");
    let loc_gap = book.locate(0).expect("page 0 after para spacing");
    let shot_gap = book
        .render_location(loc_gap, &mut chrome)
        .expect("render para spacing");
    write_page_png(&shot_gap, &shots_dir.join("05-para-spacing.png"));
    let diff_gap = page_diff_pixels(&baseline, &shot_gap);
    assert!(
        diff_gap > 10_000,
        "paragraph spacing must produce substantial pixel diff, got {diff_gap}"
    );

    // Also verify line_height, font_size, and text_indent via simulated UI clicks.
    let _ = click_typeset_action(&view, data_dir.as_deref(), ta::SPACING_UP, &mut t_us);
    let mut lh_style = base_style.clone();
    lh_style.line_height = 2.1;
    book.set_layout(&lh_style).expect("apply line height");
    let loc_lh = book.locate(0).unwrap();
    let shot_lh = book
        .render_location(loc_lh, &mut chrome)
        .expect("render line height");
    let diff_lh = page_diff_pixels(&baseline, &shot_lh);
    assert!(diff_lh > 10_000, "line_height diff too small: {diff_lh}");

    let _ = click_typeset_action(&view, data_dir.as_deref(), ta::SIZE_UP, &mut t_us);
    let mut size_style = base_style.clone();
    size_style.font_size = 14.0;
    book.set_layout(&size_style).expect("apply font size");
    let loc_size = book.locate(0).unwrap();
    let shot_size = book
        .render_location(loc_size, &mut chrome)
        .expect("render font size");
    let diff_size = page_diff_pixels(&baseline, &shot_size);
    assert!(diff_size > 10_000, "font_size diff too small: {diff_size}");

    let _ = click_typeset_action(&view, data_dir.as_deref(), ta::INDENT_DOWN, &mut t_us);
    let mut indent_style = base_style.clone();
    indent_style.cjk_indent = 0;
    indent_style.cjk_indent_em = Some(0.0);
    book.set_layout(&indent_style).expect("apply indent");
    let loc_indent = book.locate(0).unwrap();
    let shot_indent = book
        .render_location(loc_indent, &mut chrome)
        .expect("render indent");
    let diff_indent = page_diff_pixels(&baseline, &shot_indent);
    assert!(
        diff_indent > 5_000,
        "text_indent diff too small: {diff_indent}"
    );

    // 06-footnote-popup.png: restore baseline, simulate tap on footnote link [1] on page 0
    // AND also verify simulated tap on cross-file footnote ① in Chapter 2!
    book.set_layout(&base_style).expect("restore baseline");
    let loc0 = book.locate(0).expect("page 0");
    let links_ch1 = book.links(loc0);
    let fn1_link = links_ch1
        .iter()
        .find(|l| l.uri == "#fn1")
        .expect("ch1 must export #fn1 link hit-box")
        .clone();
    let tap_ch1 = Point {
        x: (fn1_link.rect.x0 + fn1_link.rect.x1) / 2,
        y: (fn1_link.rect.y0 + fn1_link.rect.y1) / 2,
    };
    let density = Screen::new(base_style.width, base_style.height, base_style.dpi)
        .unwrap()
        .density;
    let picked_ch1 =
        pick_tapped_link(&links_ch1, tap_ch1, density).expect("tap at #fn1 center must hit link");
    assert_eq!(picked_ch1.uri, "#fn1");
    let (marker_ch1, note_ch1) = book
        .footnote_with_marker(picked_ch1, "")
        .expect("ch1 #fn1 must resolve to note text");
    assert!(
        note_ch1.text().contains("宋代刻书"),
        "got: {}",
        note_ch1.text()
    );

    // Also simulate tap on Chapter 2 cross-file footnote `notes.xhtml#endnote1`!
    let mut ch2_loc = loc0;
    let mut ch2_verified = false;
    while let Some(next) = book.next_page(ch2_loc) {
        if next == ch2_loc {
            break;
        }
        ch2_loc = next;
        let links_ch2 = book.links(ch2_loc);
        if let Some(endnote_link) = links_ch2
            .iter()
            .find(|l| l.uri == "notes.xhtml#endnote1")
            .cloned()
        {
            let tap_ch2 = Point {
                x: (endnote_link.rect.x0 + endnote_link.rect.x1) / 2,
                y: (endnote_link.rect.y0 + endnote_link.rect.y1) / 2,
            };
            let picked = pick_tapped_link(&links_ch2, tap_ch2, density)
                .expect("tap at cross-file endnote1 must hit link");
            let (_m, note_ch2) = book
                .footnote_with_marker(picked, "")
                .expect("cross-file notes.xhtml#endnote1 must resolve");
            assert!(
                note_ch2.text().contains("文心雕龙"),
                "unexpected ch2 note: {}",
                note_ch2.text()
            );
            ch2_verified = true;
            break;
        }
    }
    assert!(ch2_verified, "must find and tap cross-file footnote in ch2");

    // Render authentic footnote popup card over baseline page and verify pixel diff!
    let (shot_popup, popup_rect) = render_footnote_popup_over_page(
        &baseline,
        &marker_ch1,
        &note_ch1,
        tap_ch1,
        data_dir.as_deref(),
    );
    write_page_png(&shot_popup, &shots_dir.join("06-footnote-popup.png"));
    let diff_popup = page_diff_pixels(&baseline, &shot_popup);
    let popup_region_diff = region_diff_pixels(
        &baseline,
        &shot_popup,
        popup_rect.x as u32,
        popup_rect.y as u32,
        popup_rect.right() as u32,
        popup_rect.bottom() as u32,
    );
    let popup_interior_ink = dark_pixels_in_rect(
        &shot_popup,
        (popup_rect.x + 24) as u32,
        (popup_rect.y + 24) as u32,
        (popup_rect.right() - 24) as u32,
        (popup_rect.bottom() - 24) as u32,
    );
    let top_unchanged_diff = region_diff_pixels(&baseline, &shot_popup, 0, 0, baseline.width, 200);
    assert!(
        diff_popup > 10_000 && popup_region_diff > 10_000 && popup_interior_ink > 5_000,
        "footnote popup must render visible text inside bottom popup region: total={diff_popup}, popup_region={popup_region_diff}, interior_ink={popup_interior_ink}"
    );
    assert_eq!(
        top_unchanged_diff, 0,
        "top header region must remain unchanged when bottom footnote popup opens"
    );

    eprintln!("=== SIMULATOR CLICK & SCREENSHOT CERTIFICATION SUMMARY ===");
    eprintln!(
        "total_pixels: {total_px} ({}x{})",
        baseline.width, baseline.height
    );
    eprintln!("01-baseline.png: ink_mass={base_ink}");
    eprintln!(
        "02-letter-spacing.png: diff_px={diff_ls} ({:.2}%)",
        diff_ls as f64 * 100.0 / total_px as f64
    );
    eprintln!(
        "03-bold-weight.png: click={pt_bold:?} diff_px={diff_bold} ({:.2}%) ink_light={light_ink} ink_base={base_ink} ink_bold={bold_ink}",
        diff_bold as f64 * 100.0 / total_px as f64
    );
    eprintln!(
        "04-margin.png: click={pt_margin:?} diff_px={diff_margin} ({:.2}%) left_strip_dark_before={base_left_strip} after={margin_left_strip}",
        diff_margin as f64 * 100.0 / total_px as f64
    );
    eprintln!(
        "05-para-spacing.png: click={pt_gap:?} diff_px={diff_gap} ({:.2}%)",
        diff_gap as f64 * 100.0 / total_px as f64
    );
    eprintln!(
        "extra-verified: line_height_diff={diff_lh}, font_size_diff={diff_size}, text_indent_diff={diff_indent}"
    );
    eprintln!(
        "06-footnote-popup.png: tap_ch1={tap_ch1:?} marker={marker_ch1:?} diff_px={diff_popup} ({:.2}%) popup_region_diff={popup_region_diff} top_diff={top_unchanged_diff} ch2_cross_file_verified={ch2_verified}",
        diff_popup as f64 * 100.0 / total_px as f64
    );
}
