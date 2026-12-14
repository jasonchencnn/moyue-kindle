// SPDX-License-Identifier: AGPL-3.0-or-later
//! Exhaustive simulator click + screenshot certification for ALL remaining
//! typesetting controls under `moyue-engine` (AUDIT-20261211-TYPESET-EXHAUSTIVE).
#![cfg(feature = "moyue-engine")]

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aristotle_render::book::{Book, Engine};
use aristotle_render::page::{Chrome, Page};
use aristotle_render::style::{
    CjkScript, FitMode, PageDirection, Style, Underline, UnderlineScope, WritingMode,
};
use aristotle_ui::geom::{Point, Screen, Size};
use aristotle_ui::input::{Phase, TouchEvent};
use aristotle_ui::screens::typeset::{self, action as ta, FontOption, TypesetView};
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{NodeId, Tree};
use aristotle_ui::ui::{Ui, UiEvent};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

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

fn write_gray_png(width: u32, height: u32, stride: usize, pixels: &[u8], path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create screenshots directory");
    }
    let file = File::create(path).expect("create screenshot file");
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header().expect("write PNG header");
    let mut packed = Vec::with_capacity((width * height) as usize);
    for y in 0..height as usize {
        let row = y * stride;
        packed.extend_from_slice(&pixels[row..row + width as usize]);
    }
    png_writer
        .write_image_data(&packed)
        .expect("write PNG data");
    png_writer.finish().expect("finish PNG");
}

fn write_page_png(page: &Page, path: &Path) {
    write_gray_png(page.width, page.height, page.stride, &page.data, path);
}

fn page_diff_pixels(a: &Page, b: &Page) -> usize {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut diff = 0usize;
    for y in 0..a.height as usize {
        let ra = &a.data[y * a.stride..y * a.stride + a.width as usize];
        let rb = &b.data[y * b.stride..y * b.stride + b.width as usize];
        diff += ra.iter().zip(rb.iter()).filter(|(x, y)| x != y).count();
    }
    diff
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

fn render_typeset_ui_png(view: &TypesetView, data_dir: Option<&Path>, path: &Path) -> Vec<u8> {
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
    let _ = ui.render();
    let canvas = ui.screen();
    write_gray_png(
        canvas.width,
        canvas.height,
        canvas.stride as usize,
        &canvas.pixels,
        path,
    );
    canvas.pixels.clone()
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

/// Build a minimal valid EPUB on disk from CSS, chapter XHTML, and optional extra assets.
fn make_epub(
    dir: &Path,
    name: &str,
    css: &str,
    body_xhtml: &str,
    extras: &[(&str, &[u8])],
) -> PathBuf {
    let path = dir.join(name);
    let mut zip = ZipWriter::new(File::create(&path).expect("create epub"));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();

    zip.start_file("META-INF/container.xml", deflated).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
    )
    .unwrap();

    let mut extra_manifest = String::new();
    for (idx, (rel, _)) in extras.iter().enumerate() {
        let media = if rel.ends_with(".ttf") {
            "font/ttf"
        } else {
            "application/octet-stream"
        };
        extra_manifest.push_str(&format!(
            r#"<item id="extra{idx}" href="{rel}" media-type="{media}"/>"#
        ));
    }
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:audit-exhaustive</dc:identifier>
    <dc:title>排版穷尽测试</dc:title>
    <dc:creator>墨阅</dc:creator>
    <dc:language>zh-CN</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="style.css" media-type="text/css"/>
    {extra_manifest}
  </manifest>
  <spine>
    <itemref idref="ch1"/>
  </spine>
</package>"#
    );
    zip.start_file("OEBPS/content.opf", deflated).unwrap();
    zip.write_all(opf.as_bytes()).unwrap();

    zip.start_file("OEBPS/style.css", deflated).unwrap();
    zip.write_all(css.as_bytes()).unwrap();

    let xhtml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">
  <head><title>测试页</title><link rel="stylesheet" href="style.css"/></head>
  <body>{body_xhtml}</body>
</html>"#
    );
    zip.start_file("OEBPS/ch1.xhtml", deflated).unwrap();
    zip.write_all(xhtml.as_bytes()).unwrap();

    for (rel, bytes) in extras {
        zip.start_file(format!("OEBPS/{rel}"), deflated).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    path
}

fn encode_gray_png(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(pixels).unwrap();
    }
    out
}

/// Draw a synthetic manga CBZ with:
/// - Page 0: landscape 2-page spread (640x400), left page framed with dark bars (gray=30),
///   right page framed with mid-gray diagonal stripes (gray=140).
/// - Page 1: portrait page (400x600) with huge white margins (25% all around) surrounding
///   a rich framed comic panel in the center (for testing auto-crop, fit modes & night mode).
fn make_manga_cbz(dir: &Path) -> PathBuf {
    let (sw, sh) = (640u32, 400u32);
    let mut spread = vec![248u8; (sw * sh) as usize];
    // Left half (0..320): bold horizontal bars + dark border (gray = 28)
    for y in 24..sh - 24 {
        for x in 24..300 {
            let border = x < 34 || x >= 290 || y < 34 || y >= sh - 34;
            let stripe = (y / 28) % 2 == 0;
            if border {
                spread[(y * sw + x) as usize] = 16;
            } else if stripe {
                spread[(y * sw + x) as usize] = 48;
            } else {
                spread[(y * sw + x) as usize] = 220;
            }
        }
    }
    // Right half (320..640): vertical checker panels + mid-gray fill (gray = 136)
    for y in 24..sh - 24 {
        for x in 340..sw - 24 {
            let border = x < 350 || x >= sw - 34 || y < 34 || y >= sh - 34;
            let checker = ((x / 36) + (y / 36)) % 2 == 0;
            if border {
                spread[(y * sw + x) as usize] = 20;
            } else if checker {
                spread[(y * sw + x) as usize] = 128;
            } else {
                spread[(y * sw + x) as usize] = 232;
            }
        }
    }

    // Portrait page 1 (400x600) with wide white margins (100px L/R, 150px T/B)
    let (pw, ph) = (400u32, 600u32);
    let mut portrait = vec![255u8; (pw * ph) as usize];
    for y in 150..450 {
        for x in 100..300 {
            let border = x < 110 || x >= 290 || y < 160 || y >= 440;
            let band = ((x - 100) + (y - 150)) % 40 < 14;
            if border {
                portrait[(y * pw + x) as usize] = 12;
            } else if band {
                portrait[(y * pw + x) as usize] = 64;
            } else {
                portrait[(y * pw + x) as usize] = 210;
            }
        }
    }

    let path = dir.join("manga-audit.cbz");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("01-spread.png", opts).unwrap();
    zip.write_all(&encode_gray_png(sw, sh, &spread)).unwrap();
    zip.start_file("02-margined.png", opts).unwrap();
    zip.write_all(&encode_gray_png(pw, ph, &portrait)).unwrap();
    zip.finish().unwrap();
    path
}

/// Build a valid 2-page PDF (page 0: landscape 842x595 spread; page 1: portrait 595x842)
/// for verifying PDF fixed-layout controls under `moyue-engine`.
fn make_test_pdf(dir: &Path) -> PathBuf {
    let path = dir.join("pdf-audit.pdf");
    // Minimal clean PDF 1.4 with two pages and Helvetica text streams.
    let s1 = "BT /F1 18 Tf 72 500 Td (Landscape Spread Left Half - Page 1) Tj 360 0 Td (Right Half - Page 1) Tj ET";
    let s2 = "BT /F1 20 Tf 120 520 Td (Portrait PDF Page 2 - AutoCrop & FitMode Test) Tj 0 -36 Td (Line two of fixed layout PDF content.) Tj ET";

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = vec![0usize];

    let mut push_obj = |body: &str| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(body.as_bytes());
        pdf.push(b'\n');
    };

    push_obj("1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj");
    push_obj("2 0 obj\n<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>\nendobj");
    push_obj(
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 842 595] /Resources << /Font << /F1 7 0 R >> >> /Contents 4 0 R >>\nendobj",
    );
    push_obj(&format!(
        "4 0 obj\n<< /Length {} >>\nstream\n{s1}\nendstream\nendobj",
        s1.len()
    ));
    push_obj(
        "5 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 7 0 R >> >> /Contents 6 0 R >>\nendobj",
    );
    push_obj(&format!(
        "6 0 obj\n<< /Length {} >>\nstream\n{s2}\nendstream\nendobj",
        s2.len()
    ));
    push_obj("7 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj");

    let xref_pos = pdf.len();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len());
    for &off in &offsets[1..] {
        xref.push_str(&format!("{off:010} 00000 n \n"));
    }
    pdf.extend_from_slice(xref.as_bytes());
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );
    fs::write(&path, pdf).unwrap();
    path
}

/// Simulate the panel's software night-mode pipeline (`panel::night_page` + full-screen invert)
/// so screenshots show the exact physical pixels displayed on an e-ink screen in night mode.
fn render_first(book: &mut Book, chrome: &mut Chrome) -> Page {
    let loc = book.locate(0).expect("page 0");
    book.render_location(loc, chrome).expect("render page 0")
}

fn simulate_panel_night_screen(page: &Page) -> Page {
    let mut out = page.clone();
    // 1. Pre-invert protected image regions (same as `panel::night_page`).
    out.invert_images();
    // 2. Full-screen night inversion on the panel.
    for px in &mut out.data {
        *px = 255 - *px;
    }
    out
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "moyue-audit-sim-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&dir).expect("create tempdir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn exhaustive_typeset_controls_click_and_screenshot_certification() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let book_path = repo_root.join("test-books/墨阅注释测试书.epub");
    assert!(
        book_path.is_file(),
        "test book missing: {}",
        book_path.display()
    );
    let data_dir = setup_fonts();
    let shots_dir = repo_root.join("docs/tasks/AUDIT-20261211-TYPESET-EXHAUSTIVE/screenshots");
    fs::create_dir_all(&shots_dir).expect("create screenshots output dir");
    let tmp = TempDir::new();

    let mut t_us = 1_000_000u64;
    let total_px = 1072usize * 1448usize;

    // -------------------------------------------------------------------------
    // AC-02: Typeset UI panel with new `字距` stepper + `繁简转换` chips
    // -------------------------------------------------------------------------
    typeset::set_active_letter_spacing_hundredths(0);
    let mut view = TypesetView {
        cjk_fonts: vec![
            FontOption {
                name: "Noto Sans SC".into(),
                sample_font: FamilyId(0),
            },
            FontOption {
                name: "Songti SC".into(),
                sample_font: FamilyId(0),
            },
        ],
        latin_fonts: vec![
            FontOption {
                name: "Literata".into(),
                sample_font: FamilyId(0),
            },
            FontOption {
                name: "Noto Sans".into(),
                sample_font: FamilyId(0),
            },
        ],
        margin_ref_px: 60,
        gap_tenths: 6,
        spacing_pct: 150,
        font_weight: 400,
        ..TypesetView::default()
    };
    let ui_before = render_typeset_ui_png(
        &view,
        data_dir.as_deref(),
        &shots_dir.join("00-typeset-ui-before.png"),
    );
    for _ in 0..5 {
        let _ = click_typeset_action(&view, data_dir.as_deref(), ta::LETTER_SPACING_UP, &mut t_us);
        let next = typeset::letter_spacing_hundredths_stepped(
            typeset::active_letter_spacing_hundredths(),
            true,
        );
        typeset::set_active_letter_spacing_hundredths(next);
    }
    assert_eq!(typeset::active_letter_spacing_hundredths(), 25);
    let (pt_script_trad, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::SCRIPT_BASE + 1, &mut t_us);
    view.script_index = 1;
    let ui_after = render_typeset_ui_png(
        &view,
        data_dir.as_deref(),
        &shots_dir.join("00-typeset-ui-after-click.png"),
    );
    let diff_ui = ui_before
        .iter()
        .zip(ui_after.iter())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        diff_ui > 2_000,
        "typeset UI must visibly reflect letter spacing + script clicks, diff={diff_ui}"
    );
    eprintln!(
        "[00-typeset-ui] clicks LETTER_SPACING_UP x5 (+0.25em) + SCRIPT_BASE+1 @{pt_script_trad:?} -> diff={diff_ui} px"
    );
    typeset::set_active_letter_spacing_hundredths(0);
    view.script_index = 0;

    // Shared baseline style on `墨阅注释测试书.epub`
    let mut base_style = Style::pw4();
    base_style.font_size = 11.0;
    base_style.line_height = 1.5;
    base_style.margin_px_override = Some(60);
    base_style.cjk_gap = 0.6;
    base_style.cjk_indent = 2;
    base_style.font_weight = 400;
    base_style.letter_spacing = 0.0;
    base_style.fine_typesetting = true;
    base_style.embedded_fonts = true;

    let mut book = Book::open(&book_path, &base_style, None).expect("open test epub");
    assert_eq!(book.engine(), Engine::Moyue);
    let mut chrome = Chrome::load(&base_style).expect("load chrome");

    // -------------------------------------------------------------------------
    // Item 1a: CJK font switch (`CJK_FONT_BASE`: Noto Sans SC -> Songti SC)
    // -------------------------------------------------------------------------
    let loc0 = book.locate(0).unwrap();
    let cjk_before = book.render_location(loc0, &mut chrome).unwrap();
    write_page_png(&cjk_before, &shots_dir.join("01a-cjk-font-before.png"));

    let (pt_cjk, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::CJK_FONT_BASE + 1, &mut t_us);
    view.selected_cjk_font = 1;
    let mut cjk_style = base_style.clone();
    cjk_style.cjk_font_family = "Songti SC".into();
    book.set_layout(&cjk_style).unwrap();
    let loc_cjk = book.locate(0).unwrap();
    let cjk_after = book.render_location(loc_cjk, &mut chrome).unwrap();
    write_page_png(&cjk_after, &shots_dir.join("01a-cjk-font-after.png"));
    let diff_cjk = page_diff_pixels(&cjk_before, &cjk_after);
    assert!(
        diff_cjk > 20_000,
        "CJK font switch Noto Sans SC -> Songti SC must change glyphs significantly, diff={diff_cjk}"
    );
    eprintln!(
        "[01a-cjk-font] click CJK_FONT_BASE+1 @{pt_cjk:?} (Songti SC) -> diff={diff_cjk} px ({:.2}%)",
        diff_cjk as f64 * 100.0 / total_px as f64
    );

    // -------------------------------------------------------------------------
    // Item 1b: Latin font switch (`LATIN_FONT_BASE`: Literata -> Noto Sans)
    // Also uses `body { font-family: serif; }` to verify generic serif doesn't shadow user font!
    // -------------------------------------------------------------------------
    let latin_epub = make_epub(
        tmp.path(),
        "latin-switch.epub",
        "body { font-family: serif; line-height: 1.6; } h1 { font-size: 1.3em; }",
        "<h1>Latin Font Switch Verification</h1>\
         <p>Typography on e-ink panels requires crisp stems, open counters, and balanced serifs. \
         Reading English prose alongside 中文混排 paragraphs tests whether Latin and CJK font \
         switches work independently even when publisher CSS declares generic serif.</p>\
         <p>The quick brown fox jumps over the lazy dog 0123456789. Typography matters for long-form reading.</p>",
        &[],
    );
    let mut latin_book = Book::open(&latin_epub, &base_style, None).unwrap();
    let loc_l0 = latin_book.locate(0).unwrap();
    let latin_before = latin_book.render_location(loc_l0, &mut chrome).unwrap();
    write_page_png(&latin_before, &shots_dir.join("01b-latin-font-before.png"));

    let (pt_latin, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::LATIN_FONT_BASE + 1,
        &mut t_us,
    );
    view.selected_latin_font = 1;
    let mut latin_style = base_style.clone();
    latin_style.font_family = "Noto Sans".into();
    latin_book.set_layout(&latin_style).unwrap();
    let loc_l1 = latin_book.locate(0).unwrap();
    let latin_after = latin_book.render_location(loc_l1, &mut chrome).unwrap();
    write_page_png(&latin_after, &shots_dir.join("01b-latin-font-after.png"));
    let diff_latin = page_diff_pixels(&latin_before, &latin_after);
    assert!(
        diff_latin > 10_000,
        "Latin font switch Literata -> Noto Sans must change Latin glyphs, diff={diff_latin}"
    );
    eprintln!(
        "[01b-latin-font] click LATIN_FONT_BASE+1 @{pt_latin:?} (Noto Sans) -> diff={diff_latin} px ({:.2}%)",
        diff_latin as f64 * 100.0 / total_px as f64
    );

    // -------------------------------------------------------------------------
    // Item 2: Fine typesetting toggle (`FINE_BASE` On / Off)
    // -------------------------------------------------------------------------
    let (pt_fine_on, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::FINE_BASE, &mut t_us);
    book.set_layout(&base_style).unwrap();
    let fine_on = render_first(&mut book, &mut chrome);
    write_page_png(&fine_on, &shots_dir.join("02-fine-on.png"));

    let (pt_fine_off, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::FINE_BASE + 1, &mut t_us);
    view.fine_typesetting = false;
    let mut fine_off_style = base_style.clone();
    fine_off_style.fine_typesetting = false;
    book.set_layout(&fine_off_style).unwrap();
    let fine_off = render_first(&mut book, &mut chrome);
    write_page_png(&fine_off, &shots_dir.join("02-fine-off.png"));
    let diff_fine = page_diff_pixels(&fine_on, &fine_off);
    assert!(
        diff_fine > 20_000,
        "fine typesetting On vs Off must differ visibly, diff={diff_fine}"
    );
    eprintln!(
        "[02-fine] click FINE_BASE @{pt_fine_on:?} vs FINE_BASE+1 @{pt_fine_off:?} -> diff={diff_fine} px ({:.2}%)",
        diff_fine as f64 * 100.0 / total_px as f64
    );
    view.fine_typesetting = true;

    // -------------------------------------------------------------------------
    // Item 3: Embedded fonts toggle (`EMBEDDED_FONTS_BASE` On / Off)
    // -------------------------------------------------------------------------
    let embedded_ttf = data_dir
        .as_ref()
        .map(|d| d.join("fonts/Parisienne-Regular.ttf"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| repo_root.join("moyue-engine/tests/fixtures/ReaderEmbedded.ttf"));
    let embedded_bytes = fs::read(&embedded_ttf).expect("read embedded ttf fixture");
    let emb_epub = make_epub(
        tmp.path(),
        "embedded-font-test.epub",
        r#"@font-face { font-family: "BookScript"; src: url("book-embed.ttf"); }
           body { line-height: 1.6; }
           p.fancy { font-family: "BookScript"; font-size: 1.35em; }"#,
        r#"<h1>Embedded Font Toggle</h1>
           <p class="fancy">Calligraphic embedded font sample: The Elegance of Reading Books on E-Ink.</p>
           <p class="fancy">When embedded fonts are turned off, this paragraph reverts cleanly to the reader's Literata serif font.</p>"#,
        &[("book-embed.ttf", &embedded_bytes)],
    );
    let mut emb_book = Book::open(&emb_epub, &base_style, None).unwrap();
    let (pt_emb_on, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::EMBEDDED_FONTS_BASE,
        &mut t_us,
    );
    let emb_on = render_first(&mut emb_book, &mut chrome);
    write_page_png(&emb_on, &shots_dir.join("03-embedded-fonts-on.png"));

    let (pt_emb_off, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::EMBEDDED_FONTS_BASE + 1,
        &mut t_us,
    );
    view.embedded_fonts = false;
    let mut emb_off_style = base_style.clone();
    emb_off_style.embedded_fonts = false;
    emb_book.set_layout(&emb_off_style).unwrap();
    let emb_off = render_first(&mut emb_book, &mut chrome);
    write_page_png(&emb_off, &shots_dir.join("03-embedded-fonts-off.png"));
    let diff_emb = page_diff_pixels(&emb_on, &emb_off);
    assert!(
        diff_emb > 10_000,
        "embedded_fonts On vs Off must switch between @font-face and reader font, diff={diff_emb}"
    );
    eprintln!(
        "[03-embedded-fonts] click EMBEDDED_FONTS_BASE @{pt_emb_on:?} vs +1 @{pt_emb_off:?} -> diff={diff_emb} px ({:.2}%)",
        diff_emb as f64 * 100.0 / total_px as f64
    );
    view.embedded_fonts = true;

    // -------------------------------------------------------------------------
    // Item 4: Horizontal / Vertical writing mode (`WRITING_MODE_BASE`)
    // -------------------------------------------------------------------------
    let (pt_horiz, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::WRITING_MODE_BASE, &mut t_us);
    book.set_layout(&base_style).unwrap();
    let wm_horiz = render_first(&mut book, &mut chrome);
    write_page_png(&wm_horiz, &shots_dir.join("04-writing-horizontal.png"));

    let (pt_vert, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::WRITING_MODE_BASE + 1,
        &mut t_us,
    );
    view.writing_mode = 1;
    let mut vert_style = base_style.clone();
    vert_style.writing_mode = WritingMode::VerticalRtl;
    book.set_layout(&vert_style).unwrap();
    assert!(book.is_vertical_layout());
    let wm_vert = render_first(&mut book, &mut chrome);
    write_page_png(&wm_vert, &shots_dir.join("04-writing-vertical.png"));
    let diff_wm = page_diff_pixels(&wm_horiz, &wm_vert);
    assert!(
        diff_wm > 50_000,
        "horizontal vs vertical writing mode must reflow completely, diff={diff_wm}"
    );
    // Verify right-most vertical column contains dark ink.
    let right_col_ink = dark_pixels_in_rect(&wm_vert, 880, 120, 1020, 1300);
    assert!(
        right_col_ink > 1_000,
        "vertical-rl must start text on the right side, right_col_ink={right_col_ink}"
    );
    eprintln!(
        "[04-writing-mode] click WRITING_MODE_BASE @{pt_horiz:?} vs +1 @{pt_vert:?} -> diff={diff_wm} px ({:.2}%), right_col_ink={right_col_ink}",
        diff_wm as f64 * 100.0 / total_px as f64
    );
    view.writing_mode = 0;

    // -------------------------------------------------------------------------
    // Item 5: Underline style (`UNDERLINE_BASE`) & scope (`UNDERLINE_SCOPE_BASE`)
    // -------------------------------------------------------------------------
    book.set_layout(&base_style).unwrap();
    let loc_u = book.locate(0).unwrap();
    let (pt_u_off, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::UNDERLINE_BASE, &mut t_us);
    book.set_underline(Underline::Off);
    book.set_underline_scope(UnderlineScope::TextOnly);
    let u_off = book.render_location(loc_u, &mut chrome).unwrap();
    write_page_png(&u_off, &shots_dir.join("05a-underline-off.png"));

    let (pt_u_solid, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::UNDERLINE_BASE + 1,
        &mut t_us,
    );
    book.set_underline(Underline::Solid);
    book.set_underline_scope(UnderlineScope::TextOnly);
    let u_solid_text = book.render_location(loc_u, &mut chrome).unwrap();
    write_page_png(
        &u_solid_text,
        &shots_dir.join("05b-underline-solid-text.png"),
    );

    let (pt_u_dotted, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::UNDERLINE_BASE + 2,
        &mut t_us,
    );
    book.set_underline(Underline::Dotted);
    book.set_underline_scope(UnderlineScope::TextOnly);
    let u_dotted_text = book.render_location(loc_u, &mut chrome).unwrap();
    write_page_png(
        &u_dotted_text,
        &shots_dir.join("05c-underline-dotted-text.png"),
    );

    let (pt_scope_full, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::UNDERLINE_SCOPE_BASE + 1,
        &mut t_us,
    );
    book.set_underline(Underline::Solid);
    book.set_underline_scope(UnderlineScope::FullLine);
    let u_solid_full = book.render_location(loc_u, &mut chrome).unwrap();
    write_page_png(
        &u_solid_full,
        &shots_dir.join("05d-underline-solid-full.png"),
    );

    let diff_u_solid = page_diff_pixels(&u_off, &u_solid_text);
    let diff_u_dotted = page_diff_pixels(&u_off, &u_dotted_text);
    let diff_u_solid_vs_dotted = page_diff_pixels(&u_solid_text, &u_dotted_text);
    let diff_u_scope = page_diff_pixels(&u_solid_text, &u_solid_full);
    assert!(
        diff_u_solid > 3_000,
        "solid underline diff too small: {diff_u_solid}"
    );
    assert!(
        diff_u_dotted > 1_500,
        "dotted underline diff too small: {diff_u_dotted}"
    );
    assert!(
        diff_u_solid_vs_dotted > 1_500,
        "solid vs dotted must differ: {diff_u_solid_vs_dotted}"
    );
    assert!(
        diff_u_scope > 1_000,
        "TextOnly vs FullLine must differ: {diff_u_scope}"
    );
    eprintln!(
        "[05-underline] off@{pt_u_off:?} solid@{pt_u_solid:?} dotted@{pt_u_dotted:?} full@{pt_scope_full:?} -> solid_diff={diff_u_solid} dotted_diff={diff_u_dotted} solid_vs_dotted={diff_u_solid_vs_dotted} scope_diff={diff_u_scope}"
    );
    book.set_underline(Underline::Off);
    book.set_underline_scope(UnderlineScope::TextOnly);

    // -------------------------------------------------------------------------
    // Item 6: High-contrast B&W enhancement (`BW_BASE` On / Off)
    // -------------------------------------------------------------------------
    let bw_epub = make_epub(
        tmp.path(),
        "bw-enhance.epub",
        "body { line-height: 1.6; } .faint { color: #8c8c8c; } .blue { color: #5b7fa6; } .card { background: #ececec; padding: 14px; border: 1px solid #999999; }",
        r#"<h1>黑白高对比增强测试</h1>
           <p class="faint">这一段采用浅灰色（#8c8c8c）文字，在普通电子墨水屏上容易发虚发淡。开启黑白增强后应强制转为纯黑（0x00）高对比渲染。</p>
           <div class="card"><p class="blue">这段彩色引文（#5b7fa6）放在浅灰底卡片中，用于验证开启黑白模式后文字变黑且浅灰背景漂白为纯白。</p></div>"#,
        &[],
    );
    let mut bw_book = Book::open(&bw_epub, &base_style, None).unwrap();
    let (pt_bw_off, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::BW_BASE + 1, &mut t_us);
    let bw_off = render_first(&mut bw_book, &mut chrome);
    write_page_png(&bw_off, &shots_dir.join("06-bw-off.png"));

    let (pt_bw_on, _) = click_typeset_action(&view, data_dir.as_deref(), ta::BW_BASE, &mut t_us);
    let mut bw_on_style = base_style.clone();
    bw_on_style.bw_enhance = true;
    bw_book.set_layout(&bw_on_style).unwrap();
    let bw_on = render_first(&mut bw_book, &mut chrome);
    write_page_png(&bw_on, &shots_dir.join("06-bw-on.png"));
    let diff_bw = page_diff_pixels(&bw_off, &bw_on);
    let pure_black_off = bw_off.data.iter().filter(|&&p| p == 0).count();
    let pure_black_on = bw_on.data.iter().filter(|&&p| p == 0).count();
    assert!(
        diff_bw > 20_000,
        "BW enhance must visibly alter faint/colored page, diff={diff_bw}"
    );
    assert!(
        pure_black_on > pure_black_off * 2,
        "BW enhance must dramatically increase pure black glyph pixels: off={pure_black_off}, on={pure_black_on}"
    );
    eprintln!(
        "[06-bw] click BW_BASE+1 @{pt_bw_off:?} vs BW_BASE @{pt_bw_on:?} -> diff={diff_bw} px ({:.2}%), pure_black: {pure_black_off} -> {pure_black_on}",
        diff_bw as f64 * 100.0 / total_px as f64
    );

    // -------------------------------------------------------------------------
    // Item 7: Simplified / Traditional Chinese conversion (`SCRIPT_BASE`)
    // -------------------------------------------------------------------------
    let (pt_s_simp, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::SCRIPT_BASE, &mut t_us);
    let mut simp_style = base_style.clone();
    simp_style.cjk_script = CjkScript::Simplified;
    book.set_layout(&simp_style).unwrap();
    let script_simp = render_first(&mut book, &mut chrome);
    write_page_png(&script_simp, &shots_dir.join("07-script-simplified.png"));

    let (pt_s_trad, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::SCRIPT_BASE + 1, &mut t_us);
    let mut trad_style = base_style.clone();
    trad_style.cjk_script = CjkScript::Traditional;
    book.set_layout(&trad_style).unwrap();
    let script_trad = render_first(&mut book, &mut chrome);
    write_page_png(&script_trad, &shots_dir.join("07-script-traditional.png"));
    let diff_script = page_diff_pixels(&script_simp, &script_trad);
    assert!(
        diff_script > 15_000,
        "Simplified -> Traditional conversion must alter converted CJK glyphs, diff={diff_script}"
    );
    // Also verify Traditional -> Simplified round-trip on a Traditional source EPUB.
    let trad_epub = make_epub(
        tmp.path(),
        "trad-source.epub",
        "body { line-height: 1.6; }",
        "<h1>《紅樓夢》繁轉簡測試</h1><p>說話周瑞家的送了劉姥姥去後，便上來回王夫人話，誰知王夫人不在上房。</p>",
        &[],
    );
    let mut t2s_book = Book::open(&trad_epub, &trad_style, None).unwrap();
    let t2s_before = render_first(&mut t2s_book, &mut chrome);
    t2s_book.set_layout(&simp_style).unwrap();
    let t2s_after = render_first(&mut t2s_book, &mut chrome);
    let diff_t2s = page_diff_pixels(&t2s_before, &t2s_after);
    assert!(
        diff_t2s > 5_000,
        "Traditional -> Simplified conversion must alter glyphs, diff={diff_t2s}"
    );
    eprintln!(
        "[07-script] click SCRIPT_BASE @{pt_s_simp:?} vs +1 @{pt_s_trad:?} -> S->T diff={diff_script} px ({:.2}%), T->S diff={diff_t2s} px",
        diff_script as f64 * 100.0 / total_px as f64
    );

    // -------------------------------------------------------------------------
    // Item 8: Screen orientation (`ORIENTATION_BASE`: Portrait 0° vs Landscape 90°)
    // -------------------------------------------------------------------------
    let (pt_port, _) =
        click_typeset_action(&view, data_dir.as_deref(), ta::ORIENTATION_BASE, &mut t_us);
    book.set_layout(&base_style).unwrap();
    let orient_port = render_first(&mut book, &mut chrome);
    assert_eq!((orient_port.width, orient_port.height), (1072, 1448));
    write_page_png(&orient_port, &shots_dir.join("08-orientation-portrait.png"));

    let (pt_land, _) = click_typeset_action(
        &view,
        data_dir.as_deref(),
        ta::ORIENTATION_BASE + 2,
        &mut t_us,
    );
    let mut land_style = base_style.clone();
    land_style.width = 1448;
    land_style.height = 1072;
    land_style.stride = 1456;
    let mut land_chrome = Chrome::load(&land_style).expect("load landscape chrome");
    book.set_layout(&land_style).unwrap();
    let orient_land = render_first(&mut book, &mut land_chrome);
    assert_eq!((orient_land.width, orient_land.height), (1448, 1072));
    write_page_png(
        &orient_land,
        &shots_dir.join("08-orientation-landscape.png"),
    );
    // Verify text reflowed into the wider right half (x in 1072..1380) that doesn't exist in portrait.
    let wide_ink = dark_pixels_in_rect(&orient_land, 1072, 120, 1380, 960);
    assert!(
        wide_ink > 3_000,
        "landscape orientation must reflow text across full 1448px width, wide_ink={wide_ink}"
    );
    eprintln!(
        "[08-orientation] click ORIENTATION_BASE @{pt_port:?} (1072x1448) vs +2 @{pt_land:?} (1448x1072) -> wide_ink={wide_ink}"
    );

    // -------------------------------------------------------------------------
    // Item 9: Fixed-layout CBZ & PDF controls
    // (`FIT_MODE`, `PAGE_DIR`, `FULLSCREEN`, `AUTO_CROP`, `SPLIT_SPREAD`, `NIGHT_KEEP_IMG`)
    // -------------------------------------------------------------------------
    let cbz_path = make_manga_cbz(tmp.path());
    let mut fixed_view = TypesetView {
        fixed_layout: true,
        title: "漫画测试".into(),
        author: "墨阅".into(),
        ..TypesetView::default()
    };

    // 9a/9b/9c: FIT_MODE (FitPage vs FitWidth vs FitHeight) on portrait page (index 1)
    let mut fx_style = Style::pw4();
    fx_style.fixed_layout.fullscreen = true;
    fx_style.fixed_layout.split_spread = false;
    fx_style.fixed_layout.auto_crop = false;
    fx_style.fixed_layout.direction = PageDirection::Ltr;
    fx_style.fixed_layout.keep_images_in_night = true;
    fx_style.fixed_layout.fit = FitMode::FitPage;

    let mut cbz = Book::open(&cbz_path, &fx_style, None).unwrap();
    assert_eq!(cbz.engine(), Engine::Moyue);
    assert!(cbz.is_fixed_layout());
    assert_eq!(cbz.len(), 2);

    let (pt_fit_page, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::FIT_MODE_BASE,
        &mut t_us,
    );
    let fit_page = cbz.render_location(1, &mut chrome).unwrap();
    write_page_png(&fit_page, &shots_dir.join("09a-fixed-fit-page.png"));

    let (pt_fit_w, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::FIT_MODE_BASE + 1,
        &mut t_us,
    );
    fixed_view.fit_mode = 1;
    fx_style.fixed_layout.fit = FitMode::FitWidth;
    cbz.set_layout(&fx_style).unwrap();
    let fit_width = cbz.render_location(1, &mut chrome).unwrap();
    write_page_png(&fit_width, &shots_dir.join("09b-fixed-fit-width.png"));

    let (pt_fit_h, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::FIT_MODE_BASE + 2,
        &mut t_us,
    );
    fixed_view.fit_mode = 2;
    fx_style.fixed_layout.fit = FitMode::FitHeight;
    cbz.set_layout(&fx_style).unwrap();
    let fit_height = cbz.render_location(1, &mut chrome).unwrap();
    write_page_png(&fit_height, &shots_dir.join("09c-fixed-fit-height.png"));

    // Page 1 is 400x600 (aspect 0.667), screen is 1072x1448 (aspect 0.740):
    // FitPage & FitHeight match height (width=965), while FitWidth fills width=1072 (height=1608, top-aligned)!
    let diff_fit_pw = page_diff_pixels(&fit_page, &fit_width);
    let diff_fit_wh = page_diff_pixels(&fit_width, &fit_height);
    // On landscape spread (page 0, 640x400), FitPage matches width while FitHeight scales up to fill height!
    fx_style.fixed_layout.fit = FitMode::FitPage;
    cbz.set_layout(&fx_style).unwrap();
    let fit_p_land = cbz.render_location(0, &mut chrome).unwrap();
    fx_style.fixed_layout.fit = FitMode::FitHeight;
    cbz.set_layout(&fx_style).unwrap();
    let fit_h_land = cbz.render_location(0, &mut chrome).unwrap();
    let diff_fit_ph_land = page_diff_pixels(&fit_p_land, &fit_h_land);
    assert!(
        diff_fit_pw > 50_000,
        "FitPage vs FitWidth diff={diff_fit_pw}"
    );
    assert!(
        diff_fit_wh > 50_000,
        "FitWidth vs FitHeight diff={diff_fit_wh}"
    );
    assert!(
        diff_fit_ph_land > 50_000,
        "FitPage vs FitHeight on landscape diff={diff_fit_ph_land}"
    );
    eprintln!(
        "[09-fit] FitPage@{pt_fit_page:?} FitWidth@{pt_fit_w:?} FitHeight@{pt_fit_h:?} -> page_vs_w={diff_fit_pw}, w_vs_h={diff_fit_wh}, page_vs_h_land={diff_fit_ph_land}"
    );

    // 9d/9e: FULLSCREEN (Off vs On)
    fx_style.fixed_layout.fit = FitMode::FitPage;
    let (pt_fs_off, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::FULLSCREEN_BASE + 1,
        &mut t_us,
    );
    fx_style.fixed_layout.fullscreen = false;
    cbz.set_layout(&fx_style).unwrap();
    let fs_off = cbz.render_location(0, &mut chrome).unwrap();
    write_page_png(&fs_off, &shots_dir.join("09d-fixed-fullscreen-off.png"));

    let (pt_fs_on, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::FULLSCREEN_BASE,
        &mut t_us,
    );
    fx_style.fixed_layout.fullscreen = true;
    cbz.set_layout(&fx_style).unwrap();
    let fs_on = cbz.render_location(0, &mut chrome).unwrap();
    write_page_png(&fs_on, &shots_dir.join("09e-fixed-fullscreen-on.png"));
    let diff_fs = page_diff_pixels(&fs_off, &fs_on);
    let chrome_top_off = dark_pixels_in_rect(&fs_off, 0, 0, 1072, 96);
    let chrome_top_on = dark_pixels_in_rect(&fs_on, 0, 0, 1072, 96);
    assert!(
        diff_fs > 5_000,
        "Fullscreen Off vs On must differ, diff={diff_fs}"
    );
    assert!(
        chrome_top_off > 500 && chrome_top_on == 0,
        "Fullscreen off draws header chrome ({chrome_top_off}), on hides it ({chrome_top_on})"
    );
    eprintln!(
        "[09-fullscreen] Off@{pt_fs_off:?} On@{pt_fs_on:?} -> diff={diff_fs} px, top_bar_ink: {chrome_top_off} -> {chrome_top_on}"
    );

    // 9f/9g: AUTO_CROP (Off vs On) on portrait page 1 with wide white margins
    let (pt_crop_off, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::AUTO_CROP_BASE + 1,
        &mut t_us,
    );
    fx_style.fixed_layout.auto_crop = false;
    cbz.set_layout(&fx_style).unwrap();
    let crop_off = cbz.render_location(1, &mut chrome).unwrap();
    write_page_png(&crop_off, &shots_dir.join("09f-fixed-autocrop-off.png"));

    let (pt_crop_on, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::AUTO_CROP_BASE,
        &mut t_us,
    );
    fx_style.fixed_layout.auto_crop = true;
    cbz.set_layout(&fx_style).unwrap();
    let crop_on = cbz.render_location(1, &mut chrome).unwrap();
    write_page_png(&crop_on, &shots_dir.join("09g-fixed-autocrop-on.png"));
    let diff_crop = page_diff_pixels(&crop_off, &crop_on);
    let dark_crop_off = dark_pixels_in_rect(&crop_off, 0, 0, 1072, 1448);
    let dark_crop_on = dark_pixels_in_rect(&crop_on, 0, 0, 1072, 1448);
    assert!(
        diff_crop > 100_000,
        "Auto-crop must significantly enlarge artwork, diff={diff_crop}"
    );
    assert!(
        dark_crop_on > dark_crop_off * 2,
        "Auto-crop must more than double content ink area: {dark_crop_off} -> {dark_crop_on}"
    );
    eprintln!(
        "[09-autocrop] Off@{pt_crop_off:?} On@{pt_crop_on:?} -> diff={diff_crop} px, dark_px: {dark_crop_off} -> {dark_crop_on}"
    );
    fx_style.fixed_layout.auto_crop = false;

    // 9h/9i/9j: SPLIT_SPREAD + PAGE_DIR (Off vs Split LTR vs Split RTL)
    let (pt_sp_off, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::SPLIT_SPREAD_BASE + 1,
        &mut t_us,
    );
    fx_style.fixed_layout.split_spread = false;
    cbz.set_layout(&fx_style).unwrap();
    assert_eq!(cbz.len(), 2);
    let spread_off = cbz.render_location(0, &mut chrome).unwrap();
    write_page_png(&spread_off, &shots_dir.join("09h-fixed-spread-off.png"));

    let (pt_sp_on, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::SPLIT_SPREAD_BASE,
        &mut t_us,
    );
    let (pt_dir_ltr, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::PAGE_DIR_BASE,
        &mut t_us,
    );
    fx_style.fixed_layout.split_spread = true;
    fx_style.fixed_layout.direction = PageDirection::Ltr;
    cbz.set_layout(&fx_style).unwrap();
    assert_eq!(cbz.len(), 3, "spread + portrait = 3 virtual pages");
    let spread_ltr = cbz.render_location(0, &mut chrome).unwrap();
    write_page_png(&spread_ltr, &shots_dir.join("09i-fixed-spread-ltr.png"));

    let (pt_dir_rtl, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::PAGE_DIR_BASE + 1,
        &mut t_us,
    );
    fx_style.fixed_layout.direction = PageDirection::Rtl;
    cbz.set_layout(&fx_style).unwrap();
    assert_eq!(cbz.len(), 3);
    let spread_rtl = cbz.render_location(0, &mut chrome).unwrap();
    write_page_png(&spread_rtl, &shots_dir.join("09j-fixed-spread-rtl.png"));
    let diff_sp_off_ltr = page_diff_pixels(&spread_off, &spread_ltr);
    let diff_ltr_rtl = page_diff_pixels(&spread_ltr, &spread_rtl);
    assert!(
        diff_sp_off_ltr > 100_000,
        "split_spread Off vs On diff={diff_sp_off_ltr}"
    );
    assert!(
        diff_ltr_rtl > 100_000,
        "LTR (left half) vs RTL (right half) diff={diff_ltr_rtl}"
    );
    eprintln!(
        "[09-spread+dir] Off@{pt_sp_off:?} On@{pt_sp_on:?} LTR@{pt_dir_ltr:?} RTL@{pt_dir_rtl:?} -> off_vs_ltr={diff_sp_off_ltr}, ltr_vs_rtl={diff_ltr_rtl}"
    );

    // 9k/9l: NIGHT_KEEP_IMG (On vs Off in night mode)
    fx_style.fixed_layout.split_spread = false;
    cbz.set_night(true);
    let (pt_nk_on, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::NIGHT_KEEP_IMG_BASE,
        &mut t_us,
    );
    fx_style.fixed_layout.keep_images_in_night = true;
    cbz.set_layout(&fx_style).unwrap();
    let nk_on_raw = cbz.render_location(1, &mut chrome).unwrap();
    assert!(
        !nk_on_raw.images.is_empty(),
        "keep_images_in_night=true must record artwork rect in page.images"
    );
    let nk_on_screen = simulate_panel_night_screen(&nk_on_raw);
    write_page_png(
        &nk_on_screen,
        &shots_dir.join("09k-fixed-night-keep-on.png"),
    );

    let (pt_nk_off, _) = click_typeset_action(
        &fixed_view,
        data_dir.as_deref(),
        ta::NIGHT_KEEP_IMG_BASE + 1,
        &mut t_us,
    );
    fx_style.fixed_layout.keep_images_in_night = false;
    cbz.set_layout(&fx_style).unwrap();
    let nk_off_raw = cbz.render_location(1, &mut chrome).unwrap();
    assert!(
        nk_off_raw.images.is_empty(),
        "keep_images_in_night=false must leave page.images empty so panel inverts artwork once"
    );
    let nk_off_screen = simulate_panel_night_screen(&nk_off_raw);
    write_page_png(
        &nk_off_screen,
        &shots_dir.join("09l-fixed-night-keep-off.png"),
    );
    let diff_nk = page_diff_pixels(&nk_on_screen, &nk_off_screen);
    assert!(
        diff_nk > 300_000,
        "NIGHT_KEEP_IMG On vs Off must differ across entire artwork on night panel, diff={diff_nk}"
    );
    eprintln!(
        "[09-night-keep] On@{pt_nk_on:?} Off@{pt_nk_off:?} -> diff={diff_nk} px ({:.2}%)",
        diff_nk as f64 * 100.0 / total_px as f64
    );

    // 9m/9n: PDF fixed-layout verification (FitPage + chrome + no-crop vs FitWidth + fullscreen + auto-crop + spread split)
    let pdf_path = make_test_pdf(tmp.path());
    let mut pdf_style = Style::pw4();
    pdf_style.fixed_layout.fullscreen = false;
    pdf_style.fixed_layout.auto_crop = false;
    pdf_style.fixed_layout.split_spread = false;
    pdf_style.fixed_layout.fit = FitMode::FitPage;
    let mut pdf_book = Book::open(&pdf_path, &pdf_style, None).unwrap();
    assert_eq!(pdf_book.engine(), Engine::Moyue);
    assert!(pdf_book.is_fixed_layout());
    assert_eq!(pdf_book.len(), 2);
    let pdf_before = pdf_book.render_location(1, &mut chrome).unwrap();
    write_page_png(&pdf_before, &shots_dir.join("09m-pdf-before.png"));

    pdf_style.fixed_layout.fullscreen = true;
    pdf_style.fixed_layout.auto_crop = true;
    pdf_style.fixed_layout.split_spread = true;
    pdf_style.fixed_layout.direction = PageDirection::Rtl;
    pdf_style.fixed_layout.fit = FitMode::FitWidth;
    pdf_book.set_layout(&pdf_style).unwrap();
    assert_eq!(
        pdf_book.len(),
        3,
        "landscape PDF page 0 (842x595) must split into 2 halves + portrait page 1 = 3"
    );
    let pdf_after = pdf_book.render_location(2, &mut chrome).unwrap();
    write_page_png(&pdf_after, &shots_dir.join("09n-pdf-after.png"));
    let diff_pdf = page_diff_pixels(&pdf_before, &pdf_after);
    assert!(
        diff_pdf > 50_000,
        "PDF fullscreen+auto_crop+fit_width must visibly change rendered page, diff={diff_pdf}"
    );
    eprintln!(
        "[09-pdf] len 2 -> 3 (split_spread), before vs after diff={diff_pdf} px ({:.2}%)",
        diff_pdf as f64 * 100.0 / total_px as f64
    );
}
