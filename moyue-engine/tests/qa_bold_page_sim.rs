// SPDX-License-Identifier: AGPL-3.0-or-later
//! Real 1264x1680 @ 300 DPI `MoyueEngine` bold typography & word extraction QA simulation
//! (QA-20261212-READER-DICT-BOLD-SIM: AC-1 & AC-2 part 1).

#![cfg(target_os = "macos")]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{GrayImage, Luma, Rgb, RgbImage};
use moyue_engine::{Engine, FontRegistry, GrayBuffer, LayoutSettings, Margins, MoyueEngine, Word};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const W: u32 = 1264;
const H: u32 = 1680;
const DPI: u16 = 300;

fn screenshots_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../docs/tasks/QA-20261212-READER-DICT-BOLD-SIM/screenshots")
}

fn build_qa_epub(path: &Path) {
    let file = File::create(path).expect("create temp epub");
    let mut zip = ZipWriter::new(file);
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

    zip.start_file("OEBPS/content.opf", deflated).unwrap();
    zip.write_all(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">qa-bold-dict-sim-20261212</dc:identifier>
    <dc:title>墨阅排版与查词仿真测试</dc:title>
    <dc:language>zh-CN</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
  </spine>
</package>"#
            .as_bytes(),
    )
    .unwrap();

    let xhtml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">
<head>
  <meta charset="UTF-8"/>
  <title>第一章 墨阅排版与加粗测试</title>
  <style>
    body { font-family: "Songti SC", "STHeiti", "Literata", serif; line-height: 1.55; }
    h1 { font-size: 1.55em; font-weight: 700; margin-bottom: 0.7em; }
    p { text-indent: 2em; margin: 0.55em 0; }
    .w500 { font-weight: 500; }
    .w600 { font-weight: 600; }
    .w700 { font-weight: 700; }
    .w800 { font-weight: 800; }
  </style>
</head>
<body>
  <h1>第一章 墨阅繁饕赢：加粗字重与查词仿真</h1>
  <p>在墨水屏阅读器上，常规正文的笔画应当清晰克制，例如“墨阅繁饕赢”这类高密度汉字，即便在三百像素每英寸的屏幕上也不能糊成一团。标点符号，如逗号、句号、顿号和引号，都需要与汉字保持恰当的字距与视觉平衡。</p>
  <p>段落中混排的<b>加粗短语墨阅引擎</b>与<strong>重点强调繁饕赢字形</strong>应当明显比常规正文更厚重，同时保留内部留白。不同字重梯度测试：<span class="w500">五百中细</span>、<span class="w600">六百半粗</span>、<span class="w700">七百标准粗体</span>、<span class="w800">八百特粗墨阅</span>，便于在放大裁剪图中直观比对。</p>
  <p>Mixed English and CJK typography requires <strong>crisp bold rendering</strong> alongside regular serif body text, ensuring that <strong>dictionary lookup</strong> and <b>long-press selection</b> work reliably across scripts.</p>
  <p>当手指长按屏幕上的某个词语或紧邻的标点符号，例如“阅读体验”后面的逗号时，系统应当在三百八十毫秒内触发查词，并在手指轻微抖动时保持词典弹窗不被误取消；只有当手指明确拖动超过阈值后，才进入多词划选状态。</p>
</body>
</html>"#;

    zip.start_file("OEBPS/ch1.xhtml", deflated).unwrap();
    zip.write_all(xhtml.as_bytes()).unwrap();
    zip.finish().unwrap();
}

fn build_font_registry() -> (FontRegistry, String, Vec<String>) {
    let mut fonts = FontRegistry::default();
    let mut cjk_family = String::new();

    // Register real macOS CJK Regular face first so there is zero tofu and
    // 500/600/700(<b>/<strong>)/800 all exercise WeightSynthesis (matching
    // single-weight CJK fonts on Kindle; Songti.ttc face 6 is Songti SC Regular 400).
    let songti = Path::new("/System/Library/Fonts/Supplemental/Songti.ttc");
    if songti.is_file()
        && fonts
            .register_font_file(songti, 6, Some("Songti SC"))
            .is_ok()
    {
        fonts.set_cjk_family("Songti SC");
        cjk_family = "Songti SC".to_string();
    } else {
        let cjk_candidates = [
            ("/System/Library/Fonts/STHeiti Medium.ttc", "STHeiti"),
            ("/System/Library/Fonts/PingFang.ttc", "PingFang SC"),
        ];
        for (path, family) in cjk_candidates {
            let p = Path::new(path);
            if p.is_file() && fonts.register_font_file_faces(p).is_ok() {
                fonts.set_cjk_family(family);
                cjk_family = family.to_string();
                break;
            }
        }
    }
    assert!(
        !cjk_family.is_empty(),
        "expected a real macOS CJK font (Songti.ttc / STHeiti Medium.ttc / PingFang.ttc)"
    );

    // Register Latin serif font (Literata) if available.
    let mut latin_family = cjk_family.clone();
    let latin_dirs = [
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".cache/aristotle/render/device/data/serif")),
        Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../aristotle/crates/aristotle-render/assets/fonts"),
        ),
    ];
    for dir in latin_dirs.into_iter().flatten() {
        if dir.is_dir() {
            let mut loaded_any = false;
            for name in [
                "Literata-Regular.ttf",
                "Literata-Bold.ttf",
                "Literata-Italic.ttf",
                "Literata-BoldItalic.ttf",
            ] {
                let p = dir.join(name);
                if p.is_file() && fonts.register_font_file(&p, 0, Some("Literata")).is_ok() {
                    loaded_any = true;
                }
            }
            if loaded_any {
                latin_family = "Literata".to_string();
                break;
            }
        }
    }

    let fallback = vec![cjk_family.clone(), latin_family.clone()];
    (fonts, latin_family, fallback)
}

fn gray_buffer_to_image(buf: &GrayBuffer) -> GrayImage {
    let w = buf.width();
    let h = buf.height();
    let pixels = buf.pixels();
    let mut img = GrayImage::new(w, h);
    for y in 0..h {
        let row = &pixels[y as usize * w as usize..(y as usize + 1) * w as usize];
        for (x, &v) in row.iter().enumerate() {
            img.put_pixel(x as u32, y, Luma([v]));
        }
    }
    img
}

fn draw_rect_outline(img: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgb<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let lx0 = x0.clamp(0, w - 1);
    let ly0 = y0.clamp(0, h - 1);
    let lx1 = x1.clamp(0, w - 1);
    let ly1 = y1.clamp(0, h - 1);
    if lx0 >= lx1 || ly0 >= ly1 {
        return;
    }
    for x in lx0..=lx1 {
        img.put_pixel(x as u32, ly0 as u32, color);
        img.put_pixel(x as u32, ly1 as u32, color);
    }
    for y in ly0..=ly1 {
        img.put_pixel(lx0 as u32, y as u32, color);
        img.put_pixel(lx1 as u32, y as u32, color);
    }
}

fn draw_crosshair(img: &mut RgbImage, cx: i32, cy: i32, color: Rgb<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for d in -18..=18 {
        for t in -1..=1 {
            let x = cx + d;
            let y = cy + t;
            if x >= 0 && x < w && y >= 0 && y < h {
                img.put_pixel(x as u32, y as u32, color);
            }
            let x2 = cx + t;
            let y2 = cy + d;
            if x2 >= 0 && x2 < w && y2 >= 0 && y2 < h {
                img.put_pixel(x2 as u32, y2 as u32, color);
            }
        }
    }
    draw_rect_outline(img, cx - 10, cy - 10, cx + 10, cy + 10, color);
}

fn word_bounds(w: &Word) -> Option<(i32, i32, i32, i32)> {
    let first = w.rects.first()?;
    let mut x0 = first.x;
    let mut y0 = first.y;
    let mut x1 = first.x + first.width;
    let mut y1 = first.y + first.height;
    for r in &w.rects[1..] {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.width);
        y1 = y1.max(r.y + r.height);
    }
    Some((x0, y0, x1, y1))
}

#[test]
fn qa_ac1_bold_fullpage_and_ac2_word_hitboxes() {
    let out_dir = screenshots_dir();
    fs::create_dir_all(&out_dir).expect("create screenshots dir");

    let tmp = tempfile::tempdir().expect("tempdir");
    let epub_path = tmp.path().join("qa_bold_dict.epub");
    build_qa_epub(&epub_path);

    let (fonts, latin_family, fallback) = build_font_registry();
    let engine = MoyueEngine::new(Arc::new(fonts)).with_reader_css_defaults();

    let layout = LayoutSettings {
        font_face: latin_family,
        fallback_font_faces: fallback,
        font_size_px: 42,
        dpi: u32::from(DPI),
        line_spacing_percent: 155,
        margins: Margins {
            left: 72,
            right: 72,
            top: 96,
            bottom: 96,
        },
        ..Default::default()
    };

    let mut doc = engine
        .open(&epub_path, (W, H), &layout)
        .expect("open QA epub with MoyueEngine");
    assert!(doc.page_count() >= 1, "expected at least 1 rendered page");

    let mut buf = GrayBuffer::new(W, H);
    doc.render_page(0, &mut buf).expect("render page 0");
    let gray_img = gray_buffer_to_image(&buf);

    // AC-1: Save full 1264x1680 page
    let fullpage_path = out_dir.join("01_moyue_bold_fullpage.png");
    gray_img
        .save(&fullpage_path)
        .expect("save 01_moyue_bold_fullpage.png");

    // Extract REAL words from MoyueEngine
    let words: Vec<Word> = doc.page_words(0).expect("page_words(0)");
    assert!(
        words.len() > 20,
        "expected words.len() > 20 from MoyueEngine, got {}",
        words.len()
    );
    for w in &words {
        let (x0, y0, x1, y1) = word_bounds(w).expect("word has at least one rect");
        assert!(
            x0 >= 0 && y0 >= 0 && x1 <= W as i32 && y1 <= H as i32,
            "word {:?} rect ({x0},{y0},{x1},{y1}) out of 1264x1680 bounds",
            w.text,
        );
    }

    // Find paragraph with inline <b>/<strong> ("加粗短语墨阅引擎") for 2x zoomed crop
    let bold_word = words
        .iter()
        .find(|w| w.text == "加" && word_bounds(w).is_some_and(|(_, y0, _, _)| y0 > 650))
        .expect("expected inline <b> word '加' in body paragraph");
    let (_, by0, _, _) = word_bounds(bold_word).unwrap();
    let crop_y0 = (by0 - 40).clamp(0, (H - 360) as i32) as u32;
    let crop_h = 360u32.min(H - crop_y0);
    let crop_x0 = 48u32;
    let crop_w = (W - 96).min(1168);

    // 2x nearest-neighbor zoom so pixel edges of bold vs regular glyphs are crisp
    let mut zoomed = GrayImage::new(crop_w * 2, crop_h * 2);
    for y in 0..crop_h {
        for x in 0..crop_w {
            let p = *gray_img.get_pixel(crop_x0 + x, crop_y0 + y);
            zoomed.put_pixel(x * 2, y * 2, p);
            zoomed.put_pixel(x * 2 + 1, y * 2, p);
            zoomed.put_pixel(x * 2, y * 2 + 1, p);
            zoomed.put_pixel(x * 2 + 1, y * 2 + 1, p);
        }
    }
    let crop_path = out_dir.join("02_moyue_bold_inline_crop.png");
    zoomed
        .save(&crop_path)
        .expect("save 02_moyue_bold_inline_crop.png");

    // Verify rendered page has substantial ink (zero-tofu sanity check)
    let dark_pixels = buf.pixels().iter().filter(|&&v| v < 200).count();
    assert!(
        dark_pixels > 20_000,
        "expected substantial rendered text ink (>20000 dark pixels), got {dark_pixels}"
    );

    // AC-2 Part 1: Render 03_moyue_word_hitboxes.png with every word outlined + touch markers
    let mut rgb = RgbImage::new(W, H);
    for y in 0..H {
        for x in 0..W {
            let v = gray_img.get_pixel(x, y)[0];
            rgb.put_pixel(x, y, Rgb([v, v, v]));
        }
    }
    for w in &words {
        let Some((x0, y0, x1, y1)) = word_bounds(w) else {
            continue;
        };
        let is_punct = w.text.chars().all(|c| !c.is_alphanumeric());
        let color = if is_punct {
            Rgb([220, 120, 0]) // orange for punctuation
        } else {
            Rgb([0, 110, 210]) // blue for words
        };
        draw_rect_outline(&mut rgb, x0, y0, x1, y1, color);
    }

    // Pick simulated touch targets: CJK word ("上" before "，"), punctuation `，`, Latin word ("bold")
    let target_cjk = words
        .iter()
        .find(|w| {
            w.text == "上" && word_bounds(w).is_some_and(|(_, y0, _, _)| y0 > 380 && y0 < 500)
        })
        .expect("target CJK word '上' before comma");
    let target_punct_word = words
        .iter()
        .find(|w| w.text.contains('，') || w.text.contains('。'));
    let target_latin = words
        .iter()
        .find(|w| w.text.eq_ignore_ascii_case("dictionary") || w.text.eq_ignore_ascii_case("bold"))
        .expect("target Latin word");

    let (cx0, cy0, cx1, cy1) = word_bounds(target_cjk).unwrap();
    let (lx0, ly0, lx1, ly1) = word_bounds(target_latin).unwrap();
    let cjk_pt = ((cx0 + cx1) / 2, (cy0 + cy1) / 2);
    let (punct_label, punct_pt) = if let Some(tp) = target_punct_word {
        let (px0, py0, px1, py1) = word_bounds(tp).unwrap();
        (tp.text.clone(), ((px0 + px1) / 2, (py0 + py1) / 2))
    } else {
        // MoyueEngine strips standalone punctuation from page_words(); place the simulated
        // punctuation touch right on the comma/period glyph immediately following target_cjk.
        (
            "，(adjacent)".to_string(),
            ((cx1 + 16).min(W as i32 - 20), (cy0 + cy1) / 2),
        )
    };
    let latin_pt = ((lx0 + lx1) / 2, (ly0 + ly1) / 2);

    draw_crosshair(&mut rgb, cjk_pt.0, cjk_pt.1, Rgb([220, 20, 20])); // red = CJK target
    draw_crosshair(&mut rgb, punct_pt.0, punct_pt.1, Rgb([180, 0, 200])); // purple = punct target
    draw_crosshair(&mut rgb, latin_pt.0, latin_pt.1, Rgb([0, 160, 40])); // green = Latin target

    let hitboxes_path = out_dir.join("03_moyue_word_hitboxes.png");
    rgb.save(&hitboxes_path)
        .expect("save 03_moyue_word_hitboxes.png");

    // Export words metadata (TSV: x0\ty0\tx1\ty1\ttext) for aristotle-ui interactive overlay simulation (AC-2 part 2)
    let mut tsv = String::new();
    for w in &words {
        let Some((x0, y0, x1, y1)) = word_bounds(w) else {
            continue;
        };
        let clean = w.text.replace(['\t', '\n', '\r'], " ");
        tsv.push_str(&format!("{x0}\t{y0}\t{x1}\t{y1}\t{clean}\n"));
    }
    let meta_path = out_dir.join("words_meta.tsv");
    fs::write(&meta_path, tsv).expect("write words_meta.tsv");

    println!(
        "AC-1/AC-2a PASS: words={}, dark_pixels={}, cjk_target={}@{:?}, punct_target={}@{:?}, latin_target={}@{:?}",
        words.len(),
        dark_pixels,
        target_cjk.text,
        cjk_pt,
        punct_label,
        punct_pt,
        target_latin.text,
        latin_pt,
    );
}
