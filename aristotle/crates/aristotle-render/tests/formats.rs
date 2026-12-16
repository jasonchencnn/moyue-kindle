// SPDX-License-Identifier: AGPL-3.0-or-later
//! Default-bundle format checks with generated content.

use std::io::Write;
use std::path::PathBuf;

use aristotle_library::format::{sniff, Format};
use aristotle_render::book::{Book, Engine, Position};
use aristotle_render::page::Chrome;
use aristotle_render::style::Style;
use plato_core::png::{BitDepth, ColorType, Encoder};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn png(gray: u8) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, 12, 16);
        encoder.set_color(ColorType::Grayscale);
        encoder.set_depth(BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[gray; 12 * 16])
            .unwrap();
    }
    out
}

fn scratch() -> Option<Scratch> {
    let cache = std::env::var_os("ARISTOTLE_CACHE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/aristotle")))
        .unwrap();
    let data = std::env::var_os("ARISTOTLE_RENDER_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| cache.join("render/host/data"));
    if !data.join("fonts").is_dir() {
        assert!(
            std::env::var_os("CI").is_none(),
            "no render data directory in CI"
        );
        eprintln!("skipped: no render data directory (run tools/build-render.sh host)");
        return None;
    }
    aristotle_render::use_data_dir(&data).unwrap();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "aristotle-formats-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
    std::fs::create_dir_all(&scratch.0).unwrap();
    Some(scratch)
}

fn comic(scratch: &Scratch, filename: &str, pages: &[(&str, u8)]) -> PathBuf {
    let path = scratch.0.join(filename);
    let mut archive = ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for &(name, gray) in pages {
        archive.start_file(name, options).unwrap();
        archive.write_all(&png(gray)).unwrap();
    }
    archive.finish().unwrap();
    path
}

fn center(book: &mut Book, location: usize) -> u8 {
    let pixmap = book.render_body(location).unwrap();
    let center = (pixmap.height / 2 * pixmap.width + pixmap.width / 2) as usize;
    pixmap.data[center]
}

#[test]
fn default_bundle_renders_cbz_pages_in_natural_order() {
    let Some(scratch) = scratch() else {
        return;
    };
    let path = comic(
        &scratch,
        "generated.cbz",
        &[("page20.png", 224), ("page10.png", 128), ("page2.png", 32)],
    );

    for filename in ["generated.cbz", "generated.zip"] {
        let renamed = scratch.0.join(filename);
        if renamed != path {
            std::fs::copy(&path, &renamed).unwrap();
        }
        assert_eq!(sniff(&renamed).unwrap(), Some(Format::Cbz));
        let metadata =
            aristotle_library::metadata::extract(&renamed, Format::Cbz, None, true).unwrap();
        assert_eq!(metadata.meta.pages, Some(3));
        assert_eq!(metadata.cover, Some(png(32)));
        let mut book = Book::open(&renamed, &Style::pw4(), None).unwrap();
        assert_eq!(book.engine(), Engine::Fixed);
        assert_eq!(book.known_page_count(), Some(3));
        for (page, expected) in [32u8, 128, 224].into_iter().enumerate() {
            let location = book.locate(page).unwrap();
            assert_eq!(book.position_at(location), Position::Page(page));
            assert_eq!(book.location_of(&Position::Page(page)), Some(location));
            assert!(
                center(&mut book, location).abs_diff(expected) <= 1,
                "{filename}: page {page}"
            );
        }
        assert_eq!(book.next_page(2), None);
        assert_eq!(book.previous_page(1), Some(0));
    }
}

#[test]
fn cbz_large_numeric_names_keep_the_cover_and_first_page_in_agreement() {
    let Some(scratch) = scratch() else {
        return;
    };
    let path = comic(
        &scratch,
        "large-numbers.cbz",
        &[
            ("PAGE2147483648.png", 128),
            ("page999999999999999999999999.png", 224),
            ("page9.png", 32),
        ],
    );
    let metadata = aristotle_library::metadata::extract(&path, Format::Cbz, None, true).unwrap();
    assert_eq!(metadata.cover, Some(png(32)));
    let mut book = Book::open(&path, &Style::pw4(), None).unwrap();
    assert_eq!(book.known_page_count(), Some(3));
    for (page, expected) in [32u8, 128, 224].into_iter().enumerate() {
        assert!(
            center(&mut book, page).abs_diff(expected) <= 1,
            "page {page}"
        );
    }
}

#[test]
fn cbz_numeric_and_ascii_case_ties_use_raw_filename_order() {
    let Some(scratch) = scratch() else {
        return;
    };
    let path = comic(
        &scratch,
        "ties.cbz",
        &[
            ("page3.png", 128),
            ("page02.png", 96),
            ("PAGE0002.PNG", 64),
            ("page2.png", 32),
        ],
    );
    let mut book = Book::open(&path, &Style::pw4(), None).unwrap();
    assert_eq!(book.known_page_count(), Some(4));
    for (page, expected) in [64u8, 96, 32, 128].into_iter().enumerate() {
        assert!(center(&mut book, page).abs_diff(expected) <= 1);
    }
}

#[test]
fn cbz_shuffled_numeric_ties_keep_cover_and_reader_on_the_same_first_page() {
    let Some(scratch) = scratch() else {
        return;
    };
    let names = [
        "page008.png",
        "page09.png",
        "page08.png",
        "page01.png",
        "page002.png",
        "page009.png",
        "page07.png",
        "page05.png",
        "page4.png",
        "page006.png",
        "page06.png",
        "page1.png",
        "page03.png",
        "page8.png",
        "page3.png",
        "page5.png",
        "page007.png",
        "page005.png",
        "page6.png",
        "page2.png",
        "page003.png",
        "page001.png",
        "page9.png",
        "page7.png",
        "page02.png",
    ];
    let pages: Vec<(&str, u8)> = names
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name, (16 + i * 7) as u8))
        .collect();
    let path = comic(&scratch, "shuffled-ties.cbz", &pages);
    let metadata = aristotle_library::metadata::extract(&path, Format::Cbz, None, true).unwrap();
    assert_eq!(metadata.cover, Some(png(163)));
    let mut book = Book::open(&path, &Style::pw4(), None).unwrap();
    assert_eq!(book.known_page_count(), Some(25));
    for (page, expected) in [163u8, 37, 93].into_iter().enumerate() {
        assert!(center(&mut book, page).abs_diff(expected) <= 1);
    }
}

#[test]
fn cbz_unicode_names_use_unsigned_utf8_bytes_on_every_target() {
    let Some(scratch) = scratch() else {
        return;
    };
    let path = comic(&scratch, "unicode.cbz", &[("é.png", 224), ("a.png", 32)]);
    let metadata = aristotle_library::metadata::extract(&path, Format::Cbz, None, true).unwrap();
    assert_eq!(metadata.cover, Some(png(32)));
    let mut book = Book::open(&path, &Style::pw4(), None).unwrap();
    assert_eq!(book.known_page_count(), Some(2));
    assert!(center(&mut book, 0).abs_diff(32) <= 1);
    assert!(center(&mut book, 1).abs_diff(224) <= 1);
}

/// Build an 8-bit grayscale PNG of arbitrary dimensions from raw pixels.
fn png_rect(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    assert_eq!(pixels.len(), (width * height) as usize);
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, width, height);
        encoder.set_color(ColorType::Grayscale);
        encoder.set_depth(BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(pixels)
            .unwrap();
    }
    out
}

#[test]
fn cbz_fixed_layout_fullscreen_autocrop_spread_split_and_night_images() {
    let Some(scratch) = scratch() else {
        return;
    };
    // Page 0: landscape two-page spread (160x80), left half gray=40, right half gray=180.
    let mut spread = vec![0u8; 160 * 80];
    for y in 0..80 {
        for x in 0..160 {
            spread[y * 160 + x] = if x < 80 { 40 } else { 180 };
        }
    }
    // Page 1: portrait page (100x140) with wide white margins around a dark center box (gray=24).
    let mut margined = vec![255u8; 100 * 140];
    for y in 35..105 {
        for x in 25..75 {
            margined[y * 100 + x] = 24;
        }
    }
    let path = scratch.0.join("manga-features.cbz");
    let p0 = png_rect(160, 80, &spread);
    let p1 = png_rect(100, 140, &margined);
    {
        let mut archive = ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        archive.start_file("01.png", options).unwrap();
        archive.write_all(&p0).unwrap();
        archive.start_file("02.png", options).unwrap();
        archive.write_all(&p1).unwrap();
        archive.finish().unwrap();
    }

    // 1. RTL spread split: page 0 splits into right (180) then left (40), page 1 stays whole.
    let mut style = Style::pw4();
    style.fixed_layout.fullscreen = true;
    style.fixed_layout.split_spread = true;
    style.fixed_layout.direction = aristotle_render::style::PageDirection::Rtl;
    style.fixed_layout.keep_images_in_night = true;

    let mut book = Book::open(&path, &style, None).unwrap();
    assert_eq!(book.len(), 3, "spread + portrait = 3 virtual pages");
    assert!(
        center(&mut book, 0).abs_diff(180) <= 2,
        "RTL shows right half first"
    );
    assert!(
        center(&mut book, 1).abs_diff(40) <= 2,
        "RTL shows left half second"
    );
    assert_eq!(book.position_at(0), Position::Page(0));
    assert_eq!(book.position_at(1), Position::Page(0));
    assert_eq!(book.position_at(2), Position::Page(1));

    // Night mode artwork protection records the rendered image bounds.
    let mut chrome = aristotle_render::page::Chrome::load(&style).unwrap();
    let rendered = book.render_page(0, &mut chrome).unwrap();
    assert!(
        !rendered.images.is_empty(),
        "keep_images_in_night populates page.images"
    );

    // 2. Auto-crop trims the wide white margins on page 1 so the dark box fills more of the page.
    let uncropped = book.render_body(2).unwrap();
    let dark_before = uncropped.data.iter().filter(|&&p| p < 128).count();
    style.fixed_layout.auto_crop = true;
    book.set_layout(&style).unwrap();
    let cropped = book.render_body(2).unwrap();
    let dark_after = cropped.data.iter().filter(|&&p| p < 128).count();
    assert!(
        dark_after > dark_before * 2,
        "auto-crop should enlarge the dark content area: before={dark_before}, after={dark_after}"
    );
}

fn azw3_fixture(joint: bool) -> Vec<u8> {
    fn header(version: u32, len: usize) -> Vec<u8> {
        let mut header = vec![0; 16 + 0x108];
        header[0..2].copy_from_slice(&1u16.to_be_bytes());
        header[4..8].copy_from_slice(&(len as u32).to_be_bytes());
        header[8..10].copy_from_slice(&1u16.to_be_bytes());
        header[16..20].copy_from_slice(b"MOBI");
        header[20..24].copy_from_slice(&0x108u32.to_be_bytes());
        header[28..32].copy_from_slice(&65001u32.to_be_bytes());
        header[36..40].copy_from_slice(&version.to_be_bytes());
        header
    }

    let first = format!(
        "<html><head><link href=\"kindle:flow:0002?mime=text/css\" rel=\"stylesheet\"/></head>\
         <body><h1>Coral shore</h1>{}</body></html>",
        "<p>Coral grows slowly, hidden in the shallows beyond the shore.</p>".repeat(40),
    );
    let second = format!(
        "<html><body><h1>Granite ridge</h1>{}</body></html>",
        "<p>Granite holds the heat of the sun above the sheltered bay.</p>".repeat(40),
    );
    let css = "h1 { margin: 0; }";
    let text = format!("{first}{second}{css}");
    let mut kf8 = header(8, text.len());
    kf8[0xc0..0xc4].copy_from_slice(&2u32.to_be_bytes());
    kf8[0xc4..0xc8].copy_from_slice(&3u32.to_be_bytes());
    let mut fdst = b"FDST".to_vec();
    let css_start = first.len() + second.len();
    for value in [
        12,
        3,
        0,
        first.len(),
        first.len(),
        css_start,
        css_start,
        text.len(),
    ] {
        fdst.extend_from_slice(&(value as u32).to_be_bytes());
    }

    let legacy_text = b"<html><body>Legacy placeholder.</body></html>";
    let mut legacy = header(6, legacy_text.len());
    legacy[128..132].copy_from_slice(&0x40u32.to_be_bytes());
    legacy.extend_from_slice(b"EXTH");
    for value in [24u32, 1, 121, 12, 3] {
        legacy.extend_from_slice(&value.to_be_bytes());
    }
    let mut records: Vec<&[u8]> = Vec::new();
    if joint {
        records.extend([legacy.as_slice(), legacy_text, b"BOUNDARY"]);
    }
    records.extend([kf8.as_slice(), text.as_bytes(), &fdst]);
    let mut file = vec![0; 78 + 8 * records.len() + 2];
    file[60..68].copy_from_slice(b"BOOKMOBI");
    file[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
    for (n, record) in records.iter().enumerate() {
        let offset = (file.len() as u32).to_be_bytes();
        file[78 + 8 * n..82 + 8 * n].copy_from_slice(&offset);
        file.extend_from_slice(record);
    }
    file
}

#[test]
fn kf8_only_and_joint_azw3_render_visible_pages_and_follow_the_toc() {
    let Some(scratch) = scratch() else {
        return;
    };
    let style = Style::pw4();
    for (name, joint) in [
        ("pure.azw3", false),
        ("joint.azw3", true),
        ("joint.azw", true),
    ] {
        let path = scratch.0.join(name);
        std::fs::write(&path, azw3_fixture(joint)).unwrap();
        let mut book = Book::open(&path, &style, Some(&scratch.0)).unwrap();
        let engine = if aristotle_render::book::epub_engine_is_crengine() {
            Engine::Crengine
        } else {
            Engine::Plato
        };
        assert_eq!(book.engine(), engine);
        let conversion = book.mobi().unwrap();
        assert_eq!(conversion.info.version, 8);
        assert_eq!(conversion.info.kf8_boundary.is_some(), joint);
        assert!(!conversion.posmap.as_ref().unwrap().anchors.is_empty());
        assert!(book.paginate() >= 2);
        assert_eq!(book.toc_items().len(), 2);
        let first = book.page_start(0).unwrap();
        let next = book.next_page(first).unwrap();
        let second = book.toc_page(1).unwrap();
        assert!(first < next && next < second);
        let mut chrome = Chrome::load(&style).unwrap();
        let (top, height) = style.body();
        for location in [first, next, second] {
            let page = book.render_location(location, &mut chrome).unwrap();
            let ink = page
                .data
                .chunks_exact(page.stride)
                .skip(top as usize)
                .take(height as usize)
                .flat_map(|row| &row[..style.width as usize])
                .filter(|&&p| p < 160)
                .count();
            assert!(
                ink > 1000,
                "{name} at {location} has only {ink} dark pixels"
            );
        }
        assert!(book.words(first).iter().any(|w| w.text == "Coral"));
        assert!(book.words(second).iter().any(|w| w.text == "Granite"));
        let position = book.position_at(next);
        if joint && engine == Engine::Plato {
            assert!(matches!(position, Position::Spine { .. }));
            assert_eq!(book.location_of(&Position::Kindle(512)), None);
        }
        let mut reopened = Book::open(&path, &style, Some(&scratch.0)).unwrap();
        let anchor = reopened.settled_location_of(&position).unwrap();
        assert_eq!(reopened.page_start(anchor), Some(next));
    }
}

#[test]
fn kf8_vertical_style_renders_with_or_without_a_cjk_font() {
    let Some(scratch) = scratch() else {
        return;
    };
    let path = scratch.0.join("vertical.azw3");
    std::fs::write(&path, azw3_fixture(true)).unwrap();
    let mut style = Style::pw4();
    style.writing_mode = aristotle_render::style::WritingMode::VerticalRtl;
    let expected = if aristotle_render::vertical::has_font(&style) {
        Engine::Vertical
    } else if aristotle_render::book::epub_engine_is_crengine() {
        Engine::Crengine
    } else {
        Engine::Plato
    };
    let mut book = Book::open(&path, &style, Some(&scratch.0)).unwrap();
    assert_eq!(book.engine(), expected);
    assert!(book.mobi().is_some());
    let first = book.page_start(0).unwrap();
    let next = book.next_page(first).unwrap();
    let mut chrome = Chrome::load(&style).unwrap();
    let (top, height) = style.body();
    for location in [first, next] {
        let page = book.render_location(location, &mut chrome).unwrap();
        let ink = page
            .data
            .chunks_exact(page.stride)
            .skip(top as usize)
            .take(height as usize)
            .flat_map(|row| &row[..style.width as usize])
            .filter(|&&p| p < 160)
            .count();
        assert!(ink > 1000, "page {location} has only {ink} dark pixels");
    }
}

#[cfg(feature = "moyue-engine")]
fn minimal_epub_bytes(title: &str, body_html: &str) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut archive = ZipWriter::new(std::io::Cursor::new(&mut out));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        archive.start_file("mimetype", stored).unwrap();
        archive.write_all(b"application/epub+zip").unwrap();
        archive
            .start_file("META-INF/container.xml", deflated)
            .unwrap();
        archive
            .write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
            )
            .unwrap();
        archive.start_file("OEBPS/content.opf", deflated).unwrap();
        archive
            .write_all(
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>{title}</dc:title>
    <dc:creator>Moyue Test</dc:creator>
    <dc:language>zh</dc:language>
    <dc:identifier id="uid">urn:uuid:moyue-render-test</dc:identifier>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
  </spine>
</package>"#
                )
                .as_bytes(),
            )
            .unwrap();
        archive.start_file("OEBPS/ch1.xhtml", deflated).unwrap();
        archive
            .write_all(
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <head><title>{title}</title></head>
  <body>{body_html}</body>
</html>"#
                )
                .as_bytes(),
            )
            .unwrap();
        archive.finish().unwrap();
    }
    out
}

#[cfg(feature = "moyue-engine")]
fn minimal_mobi6_bytes() -> Vec<u8> {
    let text = b"<html><body><h1>MOBI Six</h1><p>Pure Rust moyue-engine renders MOBI cleanly.</p></body></html>";
    let mut header = vec![0u8; 16 + 0x108];
    header[0..2].copy_from_slice(&1u16.to_be_bytes());
    header[4..8].copy_from_slice(&(text.len() as u32).to_be_bytes());
    header[8..10].copy_from_slice(&1u16.to_be_bytes());
    header[16..20].copy_from_slice(b"MOBI");
    header[20..24].copy_from_slice(&0x108u32.to_be_bytes());
    header[28..32].copy_from_slice(&65001u32.to_be_bytes());
    header[36..40].copy_from_slice(&6u32.to_be_bytes());
    let records: [&[u8]; 2] = [&header, text];
    let mut file = vec![0u8; 78 + 8 * records.len() + 2];
    file[60..68].copy_from_slice(b"BOOKMOBI");
    file[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
    for (n, record) in records.iter().enumerate() {
        let offset = (file.len() as u32).to_be_bytes();
        file[78 + 8 * n..82 + 8 * n].copy_from_slice(&offset);
        file.extend_from_slice(record);
    }
    file
}

#[cfg(feature = "moyue-engine")]
fn minimal_pdf_bytes() -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = Vec::new();
    let content = b"BT /F1 24 Tf 72 700 Td (Moyue PDF Page) Tj ET\n";
    let objs = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_vec(),
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_vec(),
        format!(
            "5 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            content.len(),
            std::str::from_utf8(content).unwrap()
        )
        .into_bytes(),
    ];
    for obj in objs {
        offsets.push(pdf.len());
        pdf.extend_from_slice(&obj);
    }
    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
    );
    pdf
}

#[cfg(feature = "moyue-engine")]
#[test]
fn moyue_opens_and_renders_text_in_both_writing_modes() {
    use aristotle_render::style::WritingMode;

    let dir = std::env::temp_dir();
    let path = dir.join(format!("aristotle-moyue-{}.txt", std::process::id()));
    std::fs::write(
        &path,
        "First English line for a short rendering fixture.\n墨阅新引擎中英文混排测试。\nSecond line.",
    )
    .unwrap();
    let mut style = Style::pw4();
    for mode in [WritingMode::Horizontal, WritingMode::VerticalRtl] {
        style.writing_mode = mode;
        let mut book = Book::open(&path, &style, None).unwrap();
        assert_eq!(book.engine(), Engine::Moyue);
        let first = book.locate(0).unwrap();
        let body = book.render_body(first).unwrap();
        assert!(body.data.iter().any(|&p| p < 128), "mode={mode:?}");
    }
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "moyue-engine")]
#[test]
fn moyue_routes_all_supported_ko2_formats_without_legacy_fallback() {
    let dir = Scratch(std::env::temp_dir().join(format!(
        "aristotle-moyue-formats-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
    std::fs::create_dir_all(&dir.0).unwrap();

    let epub_path = dir.0.join("sample.epub");
    std::fs::write(
        &epub_path,
        minimal_epub_bytes(
            "EPUB Fixture",
            "<h1>Chapter One</h1><p>Pure Rust EPUB layout with English and 中文排版.</p>",
        ),
    )
    .unwrap();

    let kepub_path = dir.0.join("sample.kepub.epub");
    std::fs::write(
        &kepub_path,
        minimal_epub_bytes(
            "KEPUB Fixture",
            "<p><span class=\"koboSpan\" id=\"kobo.1.1\">KEPUB content routed to moyue-engine.</span></p>",
        ),
    )
    .unwrap();

    let txt_path = dir.0.join("sample.txt");
    std::fs::write(&txt_path, "Plain text chapter.\n第二段中文内容测试。\n").unwrap();

    let mobi_path = dir.0.join("sample.mobi");
    std::fs::write(&mobi_path, minimal_mobi6_bytes()).unwrap();

    let azw3_path = dir.0.join("sample.azw3");
    std::fs::write(&azw3_path, azw3_fixture(true)).unwrap();

    let cbz_path = comic(&dir, "sample.cbz", &[("page2.png", 180), ("page1.png", 32)]);

    let pdf_path = dir.0.join("sample.pdf");
    std::fs::write(&pdf_path, minimal_pdf_bytes()).unwrap();

    let style = Style::pw4();
    for (label, path, expect_fixed) in [
        ("epub", &epub_path, false),
        ("kepub", &kepub_path, false),
        ("txt", &txt_path, false),
        ("mobi", &mobi_path, false),
        ("azw3", &azw3_path, false),
        ("cbz", &cbz_path, true),
        ("pdf", &pdf_path, true),
    ] {
        let mut book = Book::open(path, &style, None)
            .unwrap_or_else(|e| panic!("moyue-engine failed to open {label}: {e:#}"));
        let expected_engine = if label == "pdf" {
            Engine::Fixed
        } else {
            Engine::Moyue
        };
        assert_eq!(
            book.engine(),
            expected_engine,
            "{label} must route to {expected_engine:?}"
        );
        assert_eq!(
            book.is_fixed_layout(),
            expect_fixed,
            "{label} fixed_layout flag mismatch"
        );
        let loc = book
            .locate(0)
            .unwrap_or_else(|| panic!("{label}: missing page 0"));
        let body = book
            .render_body(loc)
            .unwrap_or_else(|| panic!("{label}: failed to render page 0"));
        assert!(
            body.data.iter().any(|&p| p < 200),
            "{label}: rendered page should contain visible ink"
        );
    }

    // Verify vertical EPUB routing & restyle via set_layout under moyue-engine.
    let mut vstyle = Style::pw4();
    vstyle.writing_mode = aristotle_render::style::WritingMode::VerticalRtl;
    let mut vbook = Book::open(&epub_path, &vstyle, None).unwrap();
    assert_eq!(vbook.engine(), Engine::Moyue);
    let loc = vbook.locate(0).unwrap();
    assert!(vbook
        .render_body(loc)
        .unwrap()
        .data
        .iter()
        .any(|&p| p < 200));
    vstyle.font_size = 12.0;
    vbook.set_layout(&vstyle).unwrap();
    assert_eq!(vbook.engine(), Engine::Moyue);
    assert!(vbook.render_body(0).unwrap().data.iter().any(|&p| p < 200));
}

#[cfg(feature = "moyue-engine")]
#[test]
fn moyue_configures_kindle_font_dirs_and_loads_registered_font_dir() {
    use aristotle_render::moyue::{
        font_names, register_font_dir, DEVICE_FONT_DIRS, KINDLE_SYSTEM_FONTS,
    };

    assert!(DEVICE_FONT_DIRS.contains(&"/mnt/us/fonts"));
    assert!(DEVICE_FONT_DIRS.contains(&KINDLE_SYSTEM_FONTS));
    assert_eq!(KINDLE_SYSTEM_FONTS, "/usr/java/lib/fonts");
    assert!(DEVICE_FONT_DIRS.contains(&"/mnt/us/extensions/aristotle/fonts"));

    let assets_fonts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/fonts");
    assert!(assets_fonts.is_dir());
    register_font_dir(&assets_fonts);
    let names = font_names(&assets_fonts);
    assert!(
        names.iter().any(|n| n.eq_ignore_ascii_case("Literata")),
        "expected Literata in {names:?}"
    );
}
