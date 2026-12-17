use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use moyue_engine::{
    Document, Engine, FontRegistry, GrayBuffer, LayoutSettings, LinkTarget, Margins, MoyueEngine,
    PaperTheme, RenderOptions, Underline, UnderlineScope,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const SIZE: (u32, u32) = (480, 640);
const BASE_FONT: &[u8] = include_bytes!("fixtures/ReaderBase.ttf");
const EMBEDDED_FONT: &[u8] = include_bytes!("fixtures/ReaderEmbedded.ttf");

fn engine() -> MoyueEngine {
    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(BASE_FONT.to_vec(), 0, Some("Songti SC"))
        .unwrap();
    MoyueEngine::new(Arc::new(fonts))
}

fn settings() -> LayoutSettings {
    LayoutSettings {
        font_face: "ReaderBase".into(),
        font_size_px: 22,
        line_spacing_percent: 140,
        dpi: 96,
        margins: Margins {
            left: 48,
            right: 48,
            top: 40,
            bottom: 40,
        },
        ..Default::default()
    }
}

fn png(w: u32, h: u32, gray: u8) -> Vec<u8> {
    let image =
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, Rgba([gray, gray, gray, 255])));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn epub(
    dir: &Path,
    filename: &str,
    chapters: &[(&str, &str)],
    assets: &[(&str, &[u8])],
) -> PathBuf {
    let path = dir.join(filename);
    let mut zip = ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut add = |key: &str, data: &[u8]| {
        zip.start_file(key, options).unwrap();
        zip.write_all(data).unwrap();
    };
    add("mimetype", b"application/epub+zip");
    add("META-INF/container.xml", br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#);
    let mut manifest = String::from(
        r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#,
    );
    let mut spine = String::new();
    let mut toc = String::new();
    for (i, (body, props)) in chapters.iter().enumerate() {
        manifest.push_str(&format!(
            r#"<item id="s{i}" href="s{i}.xhtml" media-type="application/xhtml+xml"/>"#
        ));
        spine.push_str(&format!(r#"<itemref idref="s{i}" properties="{props}"/>"#));
        toc.push_str(&format!(
            r#"<li><a href="s{i}.xhtml">Chapter {}</a></li>"#,
            i + 1
        ));
        add(&format!("OPS/s{i}.xhtml"), body.as_bytes());
    }
    for (i, (key, data)) in assets.iter().enumerate() {
        if let Some(root_key) = key.strip_prefix('/') {
            add(root_key, data);
            continue;
        }
        let media = if key.ends_with(".png") {
            "image/png"
        } else if key.ends_with(".css") {
            "text/css"
        } else {
            "font/ttf"
        };
        manifest.push_str(&format!(
            r#"<item id="a{i}" href="{key}" media-type="{media}"/>"#
        ));
        add(&format!("OPS/{key}"), data);
    }
    add("OPS/book.opf", format!(r#"<package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/" version="3.0" unique-identifier="book"><metadata><dc:title>Reader fixture</dc:title><dc:creator>Fixture author</dc:creator><dc:identifier id="book">urn:book:test</dc:identifier><dc:language>zh</dc:language></metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#).as_bytes());
    add("OPS/nav.xhtml", format!(r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol>{toc}</ol></nav></body></html>"#).as_bytes());
    zip.finish().unwrap();
    path
}

#[test]
fn epub_colons_in_zip_paths_preserve_spine_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("colon-paths.epub");
    let mut archive = ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, body) in [
        (
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>"#,
        ),
        (
            "OPS/book.opf",
            r#"<package><manifest><item id="first" href="Text/:*:*.xhtml"/><item id="second" href="Text/%3A%2A.xhtml"/><item id="nav" href="nav.xhtml" properties="nav"/></manifest><spine><itemref idref="first"/><itemref idref="second"/></spine></package>"#,
        ),
        (
            "OPS/Text/:*:*.xhtml",
            r#"<html><body><p>First chapter <a href="./:*.xhtml#target">next</a> <a href="https://example.org">external</a></p></body></html>"#,
        ),
        (
            "OPS/Text/:*.xhtml",
            r#"<html><body><p id="target">Second chapter</p></body></html>"#,
        ),
        (
            "OPS/nav.xhtml",
            r#"<html><body><nav><ol><li><a href="Text/:*.xhtml#target">Second</a></li></ol></nav></body></html>"#,
        ),
    ] {
        archive
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(body.as_bytes()).unwrap();
    }
    archive.finish().unwrap();

    let engine = engine();
    let page_size = (320, 480);
    let mut doc = engine
        .open_chapter_local(&path, page_size, &settings(), 0.0, None)
        .unwrap();
    assert!(!doc.pagination_complete());
    let first = doc.current_location().unwrap();
    let second = doc.neighbor_location(first, true).unwrap().unwrap();
    let target = doc.toc().unwrap().pop().unwrap();
    assert_eq!(doc.page_of_xpointer(&target.xpointer).unwrap(), second);
    let links = doc.page_links(first).unwrap();
    assert!(links.iter().any(|link| matches!(
        link.target,
        LinkTarget::Internal { page: Some(page), .. } if page == second
    )));
    assert!(links
        .iter()
        .any(|link| matches!(link.target, LinkTarget::External { .. })));
    assert!(doc
        .page_words(second)
        .unwrap()
        .iter()
        .any(|word| word.text == "Second"));
    let mut buffer = GrayBuffer::new(page_size.0, page_size.1);
    doc.render_page(second, &mut buffer).unwrap();
    assert!(buffer.pixels().iter().any(|&value| value < 160));
    assert_eq!(doc.neighbor_location(second, false).unwrap(), Some(first));
}

#[test]
fn chapter_local_location_survives_earlier_page_count_correction() {
    let dir = TempDir::new().unwrap();
    let first = format!("<!--{}--><p>Short first chapter</p>", "x".repeat(60_000));
    let last = "<p>Last chapter starts here</p>";
    let path = epub(dir.path(), "resume.epub", &[(&first, ""), (last, "")], &[]);
    let mut progress = Vec::new();
    let mut doc = engine()
        .open_chapter_local(
            &path,
            SIZE,
            &settings(),
            1.0,
            Some(&mut |value| progress.push(value)),
        )
        .unwrap();
    assert_eq!(progress, [0, 30, 100]);
    assert!(!doc.pagination_complete());
    let current = doc.current_location().unwrap();
    let index_before = doc.index_of_location(current);
    assert!(index_before > 1);
    assert!(doc
        .page_words(current)
        .unwrap()
        .iter()
        .any(|word| word.text == "Last"));
    let pointer = doc.page_xpointer(current).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !doc.step_idle_layout(20).unwrap() {
        assert!(Instant::now() < deadline);
    }
    assert_eq!(doc.page_count(), 2);
    assert_eq!(doc.index_of_location(current), 1);
    assert_eq!(doc.page_of_xpointer(&pointer).unwrap(), current);
    assert_eq!(doc.location_at_index(1).unwrap(), current);
    assert_eq!(doc.neighbor_location(current, false).unwrap(), Some(0));
}

fn gray(document: &mut dyn Document, page: u32, size: (u32, u32)) -> GrayBuffer {
    let mut gray = GrayBuffer::new(size.0, size.1);
    document.render_page(page, &mut gray).unwrap();
    gray
}

fn has_ink(buffer: &GrayBuffer) -> bool {
    buffer.pixels().iter().any(|pixel| *pixel < 192)
}

#[test]
fn six_formats_cover_the_shared_reader_contract() {
    let temp = TempDir::new().unwrap();
    let dir = temp.path();
    let chapters = [
        (
            r##"<p>墨阅正文 <a href="s1.xhtml#next">Next chapter</a></p>"##,
            "",
        ),
        (r#"<p id="next">第二章正文</p>"#, ""),
    ];
    let epub_path = epub(dir, "fixture.epub", &chapters, &[]);
    let kepub = epub(dir, "fixture.kepub.epub", &chapters, &[]);
    let txt = dir.join("text.txt");
    std::fs::write(&txt, "第一章\n中文正文\n\n第二章\n世界").unwrap();
    let gb = dir.join("gb.txt");
    let (bytes, _, _) = encoding_rs::GB18030.encode("第一章\n中文正文");
    std::fs::write(&gb, bytes).unwrap();
    let utf16 = dir.join("utf16.txt");
    let bytes: Vec<_> = [0xfeffu16]
        .into_iter()
        .chain("第一章\n样本".encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(&utf16, bytes).unwrap();
    let mobi = dir.join("legacy.mobi");
    let azw3 = dir.join("new.azw3");
    palm_book(&mobi, 6);
    palm_book(&azw3, 8);
    let cbz = dir.join("comic.cbz");
    let mut zip = ZipWriter::new(std::fs::File::create(&cbz).unwrap());
    for (name, gray) in [("page10.png", 120), ("page2.png", 30)] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&png(3, 5, gray)).unwrap();
    }
    zip.finish().unwrap();
    let pdf = dir.join("fixed.pdf");
    pdf_book(&pdf, "PDF text");
    append_pdf_page(&pdf);

    let engine = engine();
    for (path, toc_titles, has_words, has_links, fixed) in [
        (
            &epub_path,
            &["Chapter 1", "Chapter 2"][..],
            true,
            true,
            false,
        ),
        (&kepub, &["Chapter 1", "Chapter 2"], true, true, false),
        (&txt, &["第一章", "第二章"], true, false, false),
        (&mobi, &["Chapter 1", "Chapter 2"], true, true, false),
        (&azw3, &["Chapter 1", "Chapter 2"], true, true, false),
        (&cbz, &[], false, false, true),
        (&pdf, &["PDF section"], true, false, true),
    ] {
        let label = path.file_name().unwrap().to_string_lossy();
        let mut doc = engine
            .open_at(path, SIZE, &settings(), None)
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        doc.catchup_render().unwrap();
        let count = doc.page_count();
        assert!(count >= 2, "{label}");
        assert_eq!(
            doc.toc()
                .unwrap()
                .iter()
                .map(|entry| entry.title.clone())
                .collect::<Vec<_>>(),
            toc_titles,
            "{label}"
        );
        for entry in doc.toc().unwrap() {
            assert_eq!(
                doc.page_of_xpointer(&entry.xpointer).unwrap(),
                entry.page,
                "{label}"
            );
        }

        let first = gray(&mut doc, 0, SIZE);
        let last = gray(&mut doc, count - 1, SIZE);
        assert!(has_ink(&first) && has_ink(&last), "{label}");
        assert_ne!(first.pixels(), last.pixels(), "{label}");
        assert_eq!(doc.current_page(), count - 1, "{label}");
        assert_eq!(gray(&mut doc, 0, SIZE).pixels(), first.pixels(), "{label}");
        let anchor = doc.page_xpointer(0).unwrap();
        let last_anchor = doc.page_xpointer(count - 1).unwrap();
        assert_eq!(doc.page_of_xpointer(&anchor).unwrap(), 0, "{label}");
        assert_eq!(
            doc.page_of_xpointer(&last_anchor).unwrap(),
            count - 1,
            "{label}"
        );

        let mut scratch = GrayBuffer::new(SIZE.0, SIZE.1);
        for theme in [
            PaperTheme::XuanWhite,
            PaperTheme::EyeCareBeige,
            PaperTheme::WarmParchment,
            PaperTheme::PineSootNight,
        ] {
            let frame = doc
                .render_page_rgba(0, &mut scratch, &RenderOptions::default(), theme)
                .unwrap();
            let (paper, _) = theme.colors();
            assert_eq!(&frame.pixels()[..4], &paper, "{label}");
            assert_eq!(
                frame.pixels().len(),
                (SIZE.0 * SIZE.1 * 4) as usize,
                "{label}"
            );
            assert!(
                frame
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| *pixel != paper),
                "{label}"
            );
        }

        let words = doc.page_words(0).unwrap();
        assert_eq!(!words.is_empty(), has_words, "{label}");
        if let Some(word) = words.first() {
            assert!(!word.rects.is_empty(), "{label}");
            assert_eq!(
                doc.page_of_xpointer(&word.start_xpointer).unwrap(),
                0,
                "{label}"
            );
            assert_eq!(
                doc.page_of_xpointer(&word.end_xpointer).unwrap(),
                0,
                "{label}"
            );
        }
        let links = doc.page_links(0).unwrap();
        assert_eq!(!links.is_empty(), has_links, "{label}");
        for link in links {
            assert!(!link.rects.is_empty(), "{label}");
            match link.target {
                LinkTarget::Internal { xpointer, .. } => {
                    assert_eq!(doc.page_of_xpointer(&xpointer).unwrap(), 1, "{label}");
                }
                LinkTarget::External { .. }
                    if matches!(
                        path.extension().and_then(|extension| extension.to_str()),
                        Some("mobi")
                    ) =>
                {
                    assert_eq!(link.href, "https://example.org/source", "{label}");
                }
                target => panic!("{label}: {target:?}"),
            }
        }

        let mut changed = settings();
        changed.font_size_px += 11;
        doc.set_layout(&changed).unwrap();
        doc.catchup_render().unwrap();
        assert_eq!(
            doc.page_of_xpointer(&anchor).unwrap(),
            doc.current_page(),
            "{label}"
        );
        let reflowed = gray(&mut doc, 0, SIZE);
        if fixed {
            assert_eq!(doc.page_count(), count, "{label}");
            assert_eq!(
                doc.page_of_xpointer(&last_anchor).unwrap(),
                count - 1,
                "{label}"
            );
            assert!(!doc.can_partial_rerender(), "{label}");
        } else {
            assert_ne!(reflowed.pixels(), first.pixels(), "{label}");
            assert!(doc.can_partial_rerender(), "{label}");
        }
        assert!(
            matches!(
                doc.render_page(doc.page_count(), &mut scratch),
                Err(moyue_engine::Error::PageOutOfRange(_))
            ),
            "{label}"
        );
        assert!(
            matches!(
                doc.page_of_xpointer("invalid xpointer"),
                Err(moyue_engine::Error::XPointer(_))
            ),
            "{label}"
        );
        assert!(
            doc.set_layout_with_size(&changed, (0, 0)).is_err(),
            "{label}"
        );
        if path == &cbz {
            assert_eq!(reflowed.get_pixel(240, 320), Some(30));
            assert_eq!(last.get_pixel(240, 320), Some(120));
        }
    }

    for path in [gb, utf16] {
        let mut doc = engine.open(&path, SIZE, &settings()).unwrap();
        assert_eq!(doc.toc().unwrap()[0].title, "第一章");
        assert!(has_ink(&gray(&mut *doc, 0, SIZE)));
    }
}

#[test]
fn truncated_container_headers_and_oversized_text_fail_to_open() {
    let temp = TempDir::new().unwrap();
    for filename in [
        "broken.epub",
        "broken.kepub.epub",
        "broken.mobi",
        "broken.azw3",
        "broken.cbz",
        "broken.pdf",
        "large.txt",
    ] {
        let path = temp.path().join(filename);
        if filename.ends_with(".txt") {
            std::fs::File::create(&path)
                .unwrap()
                .set_len(128 * 1024 * 1024 + 1)
                .unwrap();
        } else {
            std::fs::write(&path, b"incomplete file").unwrap();
        }
        assert!(
            matches!(
                engine().open(&path, SIZE, &settings()),
                Err(moyue_engine::Error::Open(_))
            ),
            "{filename}"
        );
    }
}

fn palm_book(path: &Path, version: u32) {
    let second = r#"<h1 id="second">Chapter 2</h1><p>第二章正文</p>"#;
    let (first, second) = if version == 8 {
        let first = r#"<h1>Chapter 1</h1><p>测试正文 Kindle <a href="part0001.xhtml#second">Next chapter</a></p>"#;
        (
            format!("<html><body>{first}</body></html>"),
            format!("<html><body>{second}</body></html>"),
        )
    } else {
        (
            r#"<html><body><h1>Chapter 1</h1><p>测试正文 Kindle <a href="https://example.org/source">Source</a></p>"#.into(),
            format!("<mbp:pagebreak/>{second}</body></html>"),
        )
    };
    let mut header = vec![0; 16 + 264];
    header[0..2].copy_from_slice(&1u16.to_be_bytes());
    header[4..8].copy_from_slice(&((first.len() + second.len()) as u32).to_be_bytes());
    header[8..10].copy_from_slice(&1u16.to_be_bytes());
    header[10..12].copy_from_slice(&4096u16.to_be_bytes());
    header[16..20].copy_from_slice(b"MOBI");
    header[20..24].copy_from_slice(&264u32.to_be_bytes());
    header[24..28].copy_from_slice(&2u32.to_be_bytes());
    header[28..32].copy_from_slice(&65001u32.to_be_bytes());
    header[36..40].copy_from_slice(&version.to_be_bytes());
    for offset in [108, 112, 128, 192, 244, 248, 252, 256] {
        header[offset..offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    }
    let mut records = vec![header, [first.as_bytes(), second.as_bytes()].concat()];
    if version == 8 {
        records[0][252..256].copy_from_slice(&2u32.to_be_bytes());
        records.extend(kf8_skeleton_index([first.len(), second.len()]));
    }
    let mut pdb = vec![0; 78 + records.len() * 8 + 2];
    pdb[..6].copy_from_slice(b"Reader");
    pdb[60..68].copy_from_slice(b"BOOKMOBI");
    pdb[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
    for (index, record) in records.into_iter().enumerate() {
        let position = pdb.len() as u32;
        let slot = 78 + index * 8;
        pdb[slot..slot + 4].copy_from_slice(&position.to_be_bytes());
        pdb.extend_from_slice(&record);
    }
    std::fs::write(path, pdb).unwrap();
}

fn kf8_skeleton_index(lengths: [usize; 2]) -> [Vec<u8>; 2] {
    let mut header = vec![0; 192];
    header[..4].copy_from_slice(b"INDX");
    header[4..8].copy_from_slice(&192u32.to_be_bytes());
    header[24..28].copy_from_slice(&1u32.to_be_bytes());
    header[36..40].copy_from_slice(&2u32.to_be_bytes());
    header.extend_from_slice(b"TAGX");
    header.extend_from_slice(&16u32.to_be_bytes());
    header.extend_from_slice(&1u32.to_be_bytes());
    // Tag 6 identifies each skeleton's offset and size in the main flow.
    header.extend_from_slice(&[6, 2, 1, 0]);
    let variable_int = |record: &mut Vec<u8>, value: usize| {
        assert!(value < 16_384);
        if value >= 128 {
            record.push((value >> 7) as u8);
        }
        record.push((value as u8 & 127) | 128);
    };
    let mut entries = vec![0; 192];
    entries[..4].copy_from_slice(b"INDX");
    let mut offsets = [0_u16; 2];
    let mut start = 0;
    for (index, length) in lengths.into_iter().enumerate() {
        offsets[index] = entries.len() as u16;
        let key = format!("part{index:04}.xhtml");
        entries.push(key.len() as u8);
        entries.extend_from_slice(key.as_bytes());
        entries.push(1);
        variable_int(&mut entries, start);
        variable_int(&mut entries, length);
        start += length;
    }
    let table = entries.len() as u32;
    entries[20..24].copy_from_slice(&table.to_be_bytes());
    entries[24..28].copy_from_slice(&2u32.to_be_bytes());
    entries.extend_from_slice(b"IDXT");
    for offset in offsets {
        entries.extend_from_slice(&offset.to_be_bytes());
    }
    [header, entries]
}

fn pdf_book(path: &Path, text: &str) {
    let content = format!("BT /F1 16 Tf 20 180 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 180 220] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
        "<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>".into(),
        "<< /Title (PDF section) /Parent 6 0 R /Dest [3 0 R /Fit] >>".into(),
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let xref = pdf.len();
    pdf.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        offsets.len() + 1
    ));
    for offset in &offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        offsets.len() + 1
    ));
    std::fs::write(path, pdf).unwrap();
}

fn append_pdf_page(path: &Path) {
    use lopdf::{dictionary, Object, Stream};

    let mut pdf = lopdf::Document::load(path).unwrap();
    let contents = pdf.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 16 Tf 20 180 Td (Second PDF page) Tj ET".to_vec(),
    ));
    let mut page = pdf.get_dictionary((3, 0)).unwrap().clone();
    page.set("Contents", Object::Reference(contents));
    let page = pdf.add_object(page);
    let pages = pdf.get_object_mut((2, 0)).unwrap().as_dict_mut().unwrap();
    pages.set("Count", 2);
    pages.set(
        "Kids",
        vec![Object::Reference((3, 0)), Object::Reference(page)],
    );
    pdf.save(path).unwrap();
}

#[test]
fn fullscreen_spine_flags_fill_the_viewport_with_a_contained_image() {
    let temp = TempDir::new().unwrap();
    let image = png(16, 16, 36);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 16 16"><image xlink:href="i.png" width="16" height="16"/></svg>"#;
    let path = epub(
        temp.path(),
        "cover.epub",
        &[
            (r#"<img src="i.png"/>"#, "duokan-page-fullscreen"),
            (svg, "duokan-page-fitwindow"),
        ],
        &[("i.png", &image)],
    );
    let mut doc = engine().open(&path, SIZE, &settings()).unwrap();
    assert_eq!(doc.page_count(), 2);
    for page in 0..2 {
        let image = gray(&mut *doc, page, SIZE);
        assert_eq!(image.get_pixel(0, 80), Some(36));
        assert_eq!(image.get_pixel(479, 559), Some(36));
        assert_eq!(image.get_pixel(0, 79), Some(255));
        assert_eq!(image.get_pixel(200, 560), Some(255));
    }
}

#[test]
fn duokan_bleed_indent_and_rounded_pixels() {
    let temp = TempDir::new().unwrap();
    let bleed = [
        ("left", (0, 40), (479, 40)),
        ("right", (479, 40), (0, 40)),
        ("top", (48, 0), (0, 0)),
        ("leftright", (0, 40), (0, 39)),
        ("lefttopright", (479, 0), (479, 64)),
    ];
    let sections: Vec<_> = bleed.iter().map(|(value, _, _)| {
        format!(r#"<div style="margin:0;height:60px;background-color:#222;duokan-bleed:{value}"></div>"#)
    }).collect();
    let rounded = r#"<div style="margin:0;width:100px;height:70px;background-color:#999;border:5px solid #000;border-radius:25px"></div><p style="margin:0;duokan-text-indent:2em">缩进测试</p>"#;
    let mut chapters: Vec<_> = sections
        .iter()
        .map(|section| (section.as_str(), ""))
        .collect();
    chapters.push((rounded, ""));
    let path = epub(temp.path(), "style.epub", &chapters, &[]);
    let mut doc = engine().open(&path, SIZE, &settings()).unwrap();
    doc.catchup_render().unwrap();
    for (index, (_, inside, outside)) in bleed.into_iter().enumerate() {
        let image = gray(&mut *doc, index as u32, SIZE);
        assert!(
            image.get_pixel(inside.0, inside.1).unwrap() < 64,
            "bleed {index}"
        );
        assert_eq!(
            image.get_pixel(outside.0, outside.1),
            Some(255),
            "bleed {index}"
        );
    }
    let page = 5;
    let image = gray(&mut *doc, page, SIZE);
    assert_eq!(image.get_pixel(48, 40), Some(255));
    assert_eq!(image.get_pixel(85, 40), Some(0));
    assert_eq!(image.get_pixel(85, 70), Some(153));
    assert!((48..74).any(|x| (40..66).any(|y| image
        .get_pixel(x, y)
        .is_some_and(|v| v > 0 && v < 255 && v != 153))));
    assert!(doc.page_words(page).unwrap()[0].rects[0].x >= 92);
}

#[test]
fn font_alias_css_and_embedded_switch_change_real_glyph_pixels() {
    use sha1::{Digest, Sha1};

    let temp = TempDir::new().unwrap();
    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(BASE_FONT.to_vec(), 0, Some("Songti SC"))
        .unwrap();
    fonts
        .register_font(EMBEDDED_FONT.to_vec(), 0, Some("Hiragino Sans GB"))
        .unwrap();
    let engine = MoyueEngine::new(Arc::new(fonts));
    for alias in [
        "DK-SONGTI",
        "DK-XIAOBIAOSONG",
        "DK-SERIF",
        "DK-HEITI",
        "DK-XIHEITI",
        "DK-KAITI",
        "DK-FANGSONG",
        "DK-CODE",
    ] {
        assert!(!FontRegistry::family_aliases(alias).is_empty());
    }
    let mask = Sha1::digest(b"urn:book:test");
    let mut font = EMBEDDED_FONT.to_vec();
    for (byte, key) in font.iter_mut().take(1040).zip(mask.iter().cycle()) {
        *byte ^= key;
    }
    let encryption = br#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData xmlns="http://www.w3.org/2001/04/xmlenc#"><EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/><CipherData><CipherReference URI="OPS/embedded.ttf"/></CipherData></EncryptedData></encryption>"#;
    let path = epub(temp.path(), "fonts.epub", &[(
        r#"<html><head><link rel="stylesheet" href="book.css"/></head><body><p class="embedded">Abc</p></body></html>"#, ""
    )], &[("embedded.ttf", &font), ("/META-INF/encryption.xml", encryption), ("book.css", b"@font-face{font-family:Fixture;src:url('embedded.ttf')}p.embedded{font-family:Fixture,DK-SONGTI;margin:0;padding:0}")]);
    let mut doc = engine.open(&path, SIZE, &settings()).unwrap();
    let enabled = gray(&mut *doc, 0, SIZE);
    let mut disabled = settings();
    disabled.embedded_fonts = false;
    doc.set_layout(&disabled).unwrap();
    let off = gray(&mut *doc, 0, SIZE);
    assert!(has_ink(&enabled) && has_ink(&off));
    assert_ne!(enabled.pixels(), off.pixels());
    let mut sans = disabled.clone();
    sans.user_css = Some("p.embedded{font-family:DK-HEITI!important}".into());
    doc.set_layout(&sans).unwrap();
    assert_eq!(enabled.pixels(), gray(&mut *doc, 0, SIZE).pixels());
}

#[test]
fn footnote_picture_wraps_with_the_preceding_text_and_links_resolve() {
    let temp = TempDir::new().unwrap();
    let icon = png(20, 12, 64);
    let path = epub(
        temp.path(),
        "notes.epub",
        &[(
            r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><body><p style="margin:0">正文正文正文<a epub:type="noteref" href="#note"><img src="note.png" width="20" height="12"/></a></p><p id="note">注</p><p><a href="https://example.com">Web</a></p></body></html>"##,
            "",
        )],
        &[("note.png", &icon)],
    );
    let size = (191, 320);
    let mut doc = engine().open(&path, size, &settings()).unwrap();
    let _ = gray(&mut *doc, 0, size);
    let links = doc.page_links(0).unwrap();
    let note = links.iter().find(|link| link.href == "#note").unwrap();
    assert!(matches!(
        &note.target,
        LinkTarget::Internal { page: Some(0), .. }
    ));
    let inline = note.rects[0];
    let words = doc.page_words(0).unwrap();
    assert!(words.iter().any(|word| {
        let word = word.rects[0];
        word.right() <= inline.x + 1 && word.y < inline.bottom() && inline.y < word.bottom()
    }));
    assert!(words.first().unwrap().rects[0].y < inline.y);
    assert!(links
        .iter()
        .any(|link| matches!(link.target, LinkTarget::External { .. })));
}

#[test]
fn paper_options_buffer_validation_and_progress_use_shared_trait() {
    let temp = TempDir::new().unwrap();
    let image = png(20, 16, 80);
    let path = epub(
        temp.path(),
        "render.epub",
        &[(
            r#"<p style="margin:0">正文<img src="i.png" width="20" height="16"/></p>"#,
            "",
        )],
        &[("i.png", &image)],
    );
    let mut values = Vec::new();
    let mut doc = engine()
        .open_with_progress(
            &path,
            SIZE,
            &settings(),
            Some(&mut |value| values.push(value)),
        )
        .unwrap();
    assert_eq!(values.first(), Some(&0));
    assert_eq!(values.last(), Some(&100));
    assert!(values.windows(2).all(|span| span[0] <= span[1]));
    assert!(doc.render_page(0, &mut GrayBuffer::new(80, 80)).is_err());
    let normal = gray(&mut *doc, 0, SIZE);
    let mut scratch = GrayBuffer::new(SIZE.0, SIZE.1);
    for theme in [
        PaperTheme::XuanWhite,
        PaperTheme::EyeCareBeige,
        PaperTheme::WarmParchment,
        PaperTheme::PineSootNight,
    ] {
        let options = RenderOptions {
            underline: Underline::Dotted,
            underline_gray: 101,
            underline_scope: UnderlineScope::FullLine,
            invert_images: true,
        };
        let rgba = doc
            .render_page_rgba(0, &mut scratch, &options, theme)
            .unwrap();
        assert_eq!(&rgba.pixels()[..4], &theme.colors().0);
        assert!(scratch.pixels().contains(&101));
        assert!(normal.pixels().contains(&80));
        assert!(scratch.pixels().contains(&175));
    }
    let xp = doc.page_xpointer(0).unwrap();
    assert!(doc.set_layout_with_size(&settings(), (0, 0)).is_err());
    assert_eq!(doc.page_of_xpointer(&xp).unwrap(), 0);
}

#[test]
fn performance_gate_large_epub() {
    let temp = TempDir::new().unwrap();
    let chapter = format!(
        "<h1>第一章</h1>{}",
        "<p>春山与青草，秋月夜江河。正文测试中文与 English。</p>".repeat(220)
    );
    let spine: Vec<_> = (0..100).map(|_| (chapter.as_str(), "")).collect();
    let path = epub(temp.path(), "large.epub", &spine, &[]);
    assert!(path.metadata().unwrap().len() > 1_500_000);
    measure_pagination("EPUB", &path);
}

#[test]
fn performance_gate_large_txt() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("large.txt");
    let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let chapter_text = "春山与青草，秋月夜江河。正文测试中文与 English。
"
    .repeat(880);
    for chapter in 1..=100 {
        writeln!(file, "第{chapter}章").unwrap();
        file.write_all(chapter_text.as_bytes()).unwrap();
    }
    file.flush().unwrap();
    assert!(path.metadata().unwrap().len() > 5 * 1024 * 1024);
    measure_pagination("TXT", &path);
}

fn measure_pagination(kind: &str, path: &Path) {
    let engine = MoyueEngine::default();
    let size = (1264, 1680);
    let mut scratch = GrayBuffer::new(size.0, size.1);
    let start = Instant::now();
    let mut doc = engine.open_at(path, size, &settings(), None).unwrap();
    doc.render_page(0, &mut scratch).unwrap();
    let opened = start.elapsed();
    assert!(doc.is_rerender_delayed());
    assert!(has_ink(&scratch));
    let pointer = doc.page_xpointer(0).unwrap();

    let mut changed = settings();
    changed.font_size_px = 31;
    changed.line_spacing_percent = 167;
    let start = Instant::now();
    doc.set_layout(&changed).unwrap();
    doc.render_page(doc.current_page(), &mut scratch).unwrap();
    let resized = start.elapsed();
    assert!(doc.is_rerender_delayed());

    let start = Instant::now();
    while !doc.step_idle_layout(20).unwrap() {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "idle layout stalled"
        );
    }
    let idle = start.elapsed();
    let exact = doc.page_count();
    eprintln!(
        "{kind} bytes={} open={:.1}ms relayout={:.1}ms idle={:.1}ms pages={exact}",
        path.metadata().unwrap().len(),
        opened.as_secs_f64() * 1000.0,
        resized.as_secs_f64() * 1000.0,
        idle.as_secs_f64() * 1000.0
    );
    assert!(opened < Duration::from_millis(1000));
    assert!(resized < Duration::from_millis(1000));
    assert!(doc.pagination_complete());
    assert_eq!(doc.page_of_xpointer(&pointer).unwrap(), 0);
    let last = doc.page_xpointer(exact - 1).unwrap();
    assert_eq!(doc.page_of_xpointer(&last).unwrap(), exact - 1);
    doc.catchup_render().unwrap();
    assert_eq!(doc.page_count(), exact);
}

#[test]
fn disk_cache_reopens_and_resume_anchor_survives_generation_change() {
    let temp = TempDir::new().unwrap();
    let verbose = format!("<p>{}</p>", "中文测试。".repeat(260));
    let path = epub(
        temp.path(),
        "cache.epub",
        &[("<p>第一章</p>", ""), (&verbose, ""), ("<p>第二章</p>", "")],
        &[],
    );
    let engine = engine().with_cache_dir(temp.path().join("layout-cache"));
    let mut original = engine.open_at(&path, SIZE, &settings(), None).unwrap();
    assert!(!original.opened_from_cache());
    assert!(original.reformatted());
    assert!(original.can_partial_rerender());
    assert!(original.is_partial_rerender_enabled());
    original.catchup_render().unwrap();
    let total = original.page_count();
    let chapter = original.toc().unwrap()[1].page;
    let before = gray(&mut original, chapter + 1, SIZE);
    let pointer = original.page_xpointer(chapter + 1).unwrap();
    drop(original);

    let mut reopened = engine
        .open_at(&path, SIZE, &settings(), Some(&pointer))
        .unwrap();
    assert!(reopened.opened_from_cache());
    assert!(!reopened.reformatted());
    let page = reopened.current_page();
    assert_eq!(gray(&mut reopened, page, SIZE), before);
    reopened.step_idle_layout(1).unwrap();
    let changed = LayoutSettings {
        font_size_px: 32,
        ..settings()
    };
    reopened.set_layout_with_size(&changed, (490, 650)).unwrap();
    assert!(reopened.reformatted());
    assert_eq!(
        reopened.page_of_xpointer(&pointer).unwrap(),
        reopened.current_page()
    );
    while !reopened.step_idle_layout(10).unwrap() {}
    assert_eq!(
        reopened.page_of_xpointer(&pointer).unwrap(),
        reopened.current_page()
    );
    assert!(reopened.page_count() > total);
    reopened.enable_partial_rerender(false).unwrap();
    assert!(!reopened.is_partial_rerender_enabled());
    reopened.set_layout(&settings()).unwrap();
    assert!(reopened.pagination_complete());
}

#[test]
fn pdf_backend_supplies_fixed_pixels_and_outline() {
    struct Factory;
    struct Backend;

    impl moyue_engine::PdfFactory for Factory {
        fn open(&self, _: &Path) -> moyue_engine::Result<Box<dyn moyue_engine::PdfPageBackend>> {
            Ok(Box::new(Backend))
        }
    }

    impl moyue_engine::PdfPageBackend for Backend {
        fn page_count(&self) -> u32 {
            2
        }

        fn toc(&self) -> Vec<moyue_engine::PdfTocEntry> {
            vec![moyue_engine::PdfTocEntry {
                title: "Picture".into(),
                level: 0,
                page: 1,
            }]
        }

        fn page_text(&self, page: u32) -> moyue_engine::Result<String> {
            Ok(format!("PDF {page}"))
        }

        fn render_page(&self, page: u32, buffer: &mut GrayBuffer) -> moyue_engine::Result<bool> {
            buffer.fill((page * 40 + 20) as u8);
            Ok(true)
        }
    }

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("injected.pdf");
    std::fs::write(&path, b"%PDF-1.7").unwrap();
    let mut doc = engine()
        .with_pdf_backend(Arc::new(Factory))
        .open(&path, SIZE, &settings())
        .unwrap();
    assert_eq!(doc.page_count(), 2);
    assert_eq!(doc.toc().unwrap()[0].page, 1);
    assert!(doc.reformatted());
    assert_eq!(gray(&mut *doc, 1, SIZE).get_pixel(0, 0), Some(60));
    doc.set_layout_with_size(&settings(), (490, 650)).unwrap();
    assert_eq!(doc.page_count(), 2);
    assert_eq!(gray(&mut *doc, 1, (490, 650)).get_pixel(489, 649), Some(60));
}

#[test]
fn epub2_ncx_nested_and_fragment_targets_come_from_container() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("legacy.epub");
    let mut zip = ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file("mimetype", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    for (name, data) in [
        (
            "META-INF/container.xml",
            r#"<container version="1.0"><rootfiles><rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        ),
        (
            "OPS/book.opf",
            r#"<package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/" version="2.0" unique-identifier="book"><metadata><dc:identifier id="book">legacy</dc:identifier><dc:title>EPUB2 fixture</dc:title><dc:creator>Author</dc:creator></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="s1" href="part.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="s1"/></spine></package>"#,
        ),
        (
            "OPS/toc.ncx",
            r##"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><navMap><navPoint id="outer" playOrder="1"><navLabel><text>First section</text></navLabel><content src="part.xhtml"/><navPoint id="inner" playOrder="2"><navLabel><text>Subsection</text></navLabel><content src="part.xhtml#end"/></navPoint></navPoint></navMap></ncx>"##,
        ),
        (
            "OPS/part.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><div style="height:550px"></div><p id="end">正文样本</p></body></html>"#,
        ),
    ] {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap();

    let doc = engine().open(&path, SIZE, &settings()).unwrap();
    assert_eq!(doc.title(), "EPUB2 fixture");
    assert_eq!(doc.author(), "Author");
    let toc = doc.toc().unwrap();
    assert_eq!(toc.len(), 2);
    assert_eq!(toc[1].title, "Subsection");
    assert_eq!(toc[1].level, 1);
    assert_eq!(doc.page_of_xpointer(&toc[1].xpointer).unwrap(), 1);
    assert_eq!(doc.chapter_of_page(1).unwrap(), Some(1));
}

#[test]
fn tables_ruby_drop_caps_and_vertical_columns_have_hit_geometry() {
    let temp = TempDir::new().unwrap();
    let path = epub(
        temp.path(),
        "typesetting.epub",
        &[
            (
                r#"<table><tr><td><p style="margin:0">A</p></td><td><p style="margin:0">B</p></td></tr></table><p style="initial-letter:2;margin:0">Chapter</p><p><ruby>中<rt>zhong</rt></ruby></p>"#,
                "",
            ),
            (
                r#"<div style="writing-mode:vertical-rl"><p>春山与青草</p><p>秋月夜江河</p></div>"#,
                "",
            ),
        ],
        &[],
    );
    let mut doc = engine().open(&path, SIZE, &settings()).unwrap();
    doc.catchup_render().unwrap();
    let words = doc.page_words(0).unwrap();
    let rect = |text| words.iter().find(|word| word.text == text).unwrap().rects[0];
    assert!(rect("A").x < rect("B").x);
    assert_eq!(rect("A").y, rect("B").y);
    assert!(rect("C").height > rect("hapter").height);
    assert!(rect("zhong").y < rect("中").y);
    let vertical = doc.page_words(doc.toc().unwrap()[1].page).unwrap();
    let rect = |text| {
        vertical
            .iter()
            .find(|word| word.text == text)
            .unwrap()
            .rects[0]
    };
    assert_eq!(rect("春").x, rect("山").x);
    assert!(rect("春").y < rect("山").y);
    assert!(rect("秋").x < rect("春").x);
}

#[test]
fn chinese_punctuation_and_mixed_scripts_change_line_break_geometry() {
    let temp = TempDir::new().unwrap();
    let path = epub(
        temp.path(),
        "cjk.epub",
        &[(
            r#"<p style="margin:0;width:32px">正文，测</p><p style="margin:0;width:32px">第（章</p><p style="margin:0">A中文</p>"#,
            "",
        )],
        &[],
    );
    let mut config = settings();
    let engine = engine();
    let doc = engine.open(&path, SIZE, &config).unwrap();
    let fine = doc.page_words(0).unwrap();
    assert!(fine[1].rects[0].y > fine[0].rects[0].y);
    assert!(fine[4].rects[0].y > fine[3].rects[0].y);
    config.fine_typesetting = false;
    let legacy = engine
        .open(&path, SIZE, &config)
        .unwrap()
        .page_words(0)
        .unwrap();
    assert_eq!(legacy[0].rects[0].y, legacy[1].rects[0].y);
    assert!(fine[6].rects[0].x > legacy[6].rects[0].x);
}

#[test]
fn fitting_duokan_single_figure_keeps_its_caption_on_the_same_page() {
    let temp = TempDir::new().unwrap();
    let image = png(100, 100, 110);
    let path = epub(
        temp.path(),
        "figure.epub",
        &[(
            r#"<div style="height:438px"></div><div class="duokan-image-single"><img src="i.png" width="100" height="100"/><p style="margin:0">图片</p></div>"#,
            "",
        )],
        &[("i.png", &image)],
    );
    let mut doc = engine().open(&path, SIZE, &settings()).unwrap();
    assert_eq!(doc.page_count(), 2);
    assert!(!has_ink(&gray(&mut *doc, 0, SIZE)));
    let figure = gray(&mut *doc, 1, SIZE);
    assert_eq!(figure.get_pixel(240, 80), Some(110));
    let caption = doc.page_words(1).unwrap();
    assert_eq!(
        caption.iter().map(|w| w.text.as_str()).collect::<String>(),
        "图片"
    );
    assert!(caption[0].rects[0].y >= 140);
    assert!(caption[0].rects[0].x > 210);
}

#[test]
fn blank_spreads_with_css_height_have_distinct_positions() {
    let temp = TempDir::new().unwrap();
    let body = r#"<div style="height:550px"></div><div style="height:550px"></div><p>正文</p>"#;
    let path = epub(temp.path(), "blank.epub", &[(body, "")], &[]);
    let engine = engine();
    let mut doc = engine.open_at(&path, SIZE, &settings(), None).unwrap();
    assert_eq!(doc.page_count(), 3);
    for page in 0..doc.page_count() {
        let pointer = doc.page_xpointer(page).unwrap();
        assert_eq!(doc.page_of_xpointer(&pointer).unwrap(), page);
        assert_eq!(has_ink(&gray(&mut doc, page, SIZE)), page == 2);
    }
}

#[test]
fn fixed_pdf_fallback_keeps_all_extracted_text_on_its_original_page() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("long-page.pdf");
    let text = format!("{}END", "Word ".repeat(420));
    pdf_book(&path, &text);
    let mut layout = settings();
    layout.font_size_px = 58;
    let mut doc = engine().open(&path, SIZE, &layout).unwrap();

    assert_eq!(doc.page_count(), 1);
    assert_eq!(doc.toc().unwrap()[0].title, "PDF section");
    let words = doc.page_words(0).unwrap();
    assert_eq!(words.len(), 421);
    assert_eq!(words.last().unwrap().text, "END");
    assert!(has_ink(&gray(&mut *doc, 0, SIZE)));
}

#[test]
fn looking_at_a_cross_chapter_link_defers_its_pagination_until_navigation() {
    let temp = TempDir::new().unwrap();
    let chapter = format!("<!--{}--><p id=\"end\">第二章</p>", "large ".repeat(10000));
    let path = epub(
        temp.path(),
        "cross.epub",
        &[
            (r##"<p><a href="s1.xhtml#end">Next</a></p>"##, ""),
            (&chapter, ""),
        ],
        &[],
    );
    let engine = engine();
    let doc = engine.open(&path, SIZE, &settings()).unwrap();
    let count = doc.page_count();
    let links = doc.page_links(0).unwrap();
    let LinkTarget::Internal { xpointer, page } = &links[0].target else {
        panic!("expected internal link");
    };
    assert_eq!(*page, None);
    assert_eq!(doc.page_count(), count);
    assert!(doc.is_rerender_delayed());
    assert_eq!(doc.page_of_xpointer(xpointer).unwrap(), 1);
    assert!(!doc.is_rerender_delayed());
    assert!(matches!(
        doc.page_links(0).unwrap()[0].target,
        LinkTarget::Internal { page: Some(1), .. }
    ));
}

#[test]
fn a_jump_to_an_estimated_last_page_lands_on_the_actual_last_page() {
    let temp = TempDir::new().unwrap();
    let chapter = format!("<!--{}--><p>第二章</p>", "note ".repeat(10000));
    let path = epub(
        temp.path(),
        "jump.epub",
        &[("<p>第一章</p>", ""), (&chapter, "")],
        &[],
    );
    let mut doc = engine().open_at(&path, SIZE, &settings(), None).unwrap();
    let estimated_last = doc.page_count() - 1;
    assert!(estimated_last > 1);
    assert!(has_ink(&gray(&mut doc, estimated_last, SIZE)));
    assert_eq!(doc.current_page(), 1);
    assert_eq!(doc.page_count(), 2);
    assert!(doc
        .render_page(2, &mut GrayBuffer::new(SIZE.0, SIZE.1))
        .is_err());
}

#[test]
fn vertical_words_and_guidelines_follow_the_same_column() {
    let temp = TempDir::new().unwrap();
    let path = epub(
        temp.path(),
        "vertical.epub",
        &[(
            r#"<p style="margin:0;writing-mode:vertical-rl">ABC墨阅</p>"#,
            "",
        )],
        &[],
    );
    let mut doc = engine().open(&path, SIZE, &settings()).unwrap();
    let words = doc.page_words(0).unwrap();
    assert_eq!(words[0].text, "ABC");
    assert_eq!(words[0].rects[0].x, words[1].rects[0].x);
    let mut image = GrayBuffer::new(SIZE.0, SIZE.1);
    for scope in [UnderlineScope::TextOnly, UnderlineScope::FullLine] {
        let options = RenderOptions {
            underline: Underline::Solid,
            underline_gray: 101,
            underline_scope: scope,
            ..Default::default()
        };
        doc.render_page_with_options(0, &mut image, &options)
            .unwrap();
        assert!(image.pixels().contains(&101));
    }
    let word = words[0].rects[0];
    assert!((word.y..word.bottom()).any(
        |y| (word.x..word.right()).any(|x| image.get_pixel(x, y).is_some_and(|gray| gray < 80))
    ));
}

#[test]
fn consecutive_reflows_with_current_page_render_keep_a_precise_anchor() {
    let temp = TempDir::new().unwrap();
    let body = format!("<p>{}</p>", "春山与青草，秋月夜江河。".repeat(300));
    let path = epub(temp.path(), "anchor.epub", &[(&body, ""), (&body, "")], &[]);
    let engine = engine();
    let small = (280, 350);
    let wide = (830, 900);
    let initial = settings();
    let mut wide_style = initial.clone();
    wide_style.font_size_px = 16;
    let original = engine.open_at(&path, small, &initial, None).unwrap();
    let words = original.page_words(3).unwrap();
    let pointer = words[words.len() / 2].start_xpointer.clone();
    assert_ne!(pointer, original.page_xpointer(3).unwrap());
    let mut doc = engine
        .open_at(&path, small, &initial, Some(&pointer))
        .unwrap();
    assert_eq!(doc.current_page(), 3);

    for _ in 0..3 {
        for (layout, size) in [(&wide_style, wide), (&initial, small)] {
            doc.set_layout_with_size(layout, size).unwrap();
            let page = doc.current_page();
            assert_eq!(doc.page_of_xpointer(&pointer).unwrap(), page);
            assert_ne!(doc.page_xpointer(page).unwrap(), pointer);
            assert!(has_ink(&gray(&mut doc, page, size)));
            assert_eq!(doc.current_page(), page);
        }
        assert_eq!(doc.current_page(), 3);
    }

    assert!(has_ink(&gray(&mut doc, 1, small)));
    let turned = doc.page_xpointer(1).unwrap();
    doc.set_layout_with_size(&wide_style, wide).unwrap();
    assert_eq!(doc.current_page(), doc.page_of_xpointer(&turned).unwrap());
    let page = doc.current_page();
    gray(&mut doc, page, wide);
    doc.set_layout_with_size(&initial, small).unwrap();
    assert_eq!(doc.current_page(), 1);
}

#[test]
fn chapters_exceeding_epub_byte_or_node_budget_return_errors() {
    let temp = TempDir::new().unwrap();
    let too_many_bytes = "字".repeat(3_000_000);
    let too_many_nodes = "<i></i>".repeat(100_001);
    for (index, (body, message)) in [(too_many_bytes, "8388608 字节"), (too_many_nodes, "节点数")]
        .into_iter()
        .enumerate()
    {
        let chapter = format!("<html><body>{body}</body></html>");
        let path = epub(
            temp.path(),
            &format!("oversized{index}.epub"),
            &[("<p>首章可读</p>", ""), (&chapter, "")],
            &[],
        );
        let mut doc = engine().open(&path, SIZE, &settings()).unwrap();
        assert!(has_ink(&gray(&mut *doc, 0, SIZE)));
        let error = doc.catchup_render().unwrap_err();
        assert!(
            matches!(
                &error,
                moyue_engine::Error::Open(detail) if detail.contains(message)
            ),
            "{error}"
        );
    }
}

#[test]
fn corrupt_cbz_page_reports_render_error_and_keeps_previous_page() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("damaged.cbz");
    let mut zip = ZipWriter::new(std::fs::File::create(&path).unwrap());
    let good = png(12, 14, 61);
    zip.start_file("1.png", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&good).unwrap();
    zip.start_file("2.png", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&good[..29]).unwrap();
    zip.finish().unwrap();

    let mut doc = engine().open_at(&path, SIZE, &settings(), None).unwrap();
    assert!(has_ink(&gray(&mut doc, 0, SIZE)));
    let mut buffer = GrayBuffer::new(SIZE.0, SIZE.1);
    assert!(matches!(
        doc.render_page(1, &mut buffer),
        Err(moyue_engine::Error::Render(message)) if message.contains("2.png")
    ));
    assert_eq!(doc.current_page(), 0);
}

#[test]
fn pdf_input_and_cumulative_page_decompression_are_bounded() {
    use lopdf::{dictionary, Object, Stream};

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("budget.pdf");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(256 * 1024 * 1024 + 1).unwrap();
    assert!(matches!(
        engine().open(&path, SIZE, &settings()),
        Err(moyue_engine::Error::Open(message)) if message.contains("256 MiB")
    ));

    pdf_book(&path, "Bounded PDF");
    let mut pdf = lopdf::Document::load(&path).unwrap();
    let mut stream = Stream::new(dictionary! {}, vec![b' '; 1100 * 1024]);
    stream.compress().unwrap();
    assert!(stream.content.len() < 4096);
    let stream_id = pdf.add_object(stream);
    pdf.get_object_mut((3, 0))
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("Contents", vec![Object::Reference(stream_id); 2]);
    pdf.save(&path).unwrap();

    let error = engine()
        .open(&path, SIZE, &settings())
        .err()
        .expect("PDF page budget");
    assert!(
        matches!(
            &error,
            moyue_engine::Error::Render(message)
                if message.contains("文字提取失败") && message.contains("2097152")
        ),
        "{error}"
    );

    // The first filter alone exceeds the page budget, before RunLength sees any bytes.
    let mut ascii = vec![b'z'; 2 * 1024 * 1024 / 4];
    ascii.extend_from_slice(b"~>");
    replace_pdf_content(
        &path,
        Stream::new(
            dictionary! { "Filter" => vec![Object::Name(b"A85".to_vec()), Object::Name(b"RL".to_vec())] },
            ascii,
        ),
    );
    let error = engine()
        .open(&path, SIZE, &settings())
        .err()
        .expect("per-filter budget");
    assert!(error.to_string().contains("2097152"), "{error}");
}

#[test]
fn pdf_eager_object_stream_budget_is_checked_during_open() {
    use lopdf::Object;

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("object-stream.pdf");
    pdf_book(&path, "Page text");
    let mut pdf = lopdf::Document::load(&path).unwrap();
    let large = pdf.add_object(Object::string_literal(vec![b'a'; 8 * 1024 * 1024 + 1]));
    pdf.get_object_mut((1, 0))
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("TestData", large);
    let mut file = std::fs::File::create(&path).unwrap();
    pdf.save_modern(&mut file).unwrap();
    assert!(file.metadata().unwrap().len() < 64 * 1024);

    let error = engine()
        .open(&path, SIZE, &settings())
        .err()
        .expect("object stream must be bounded during load");
    assert!(
        matches!(&error, moyue_engine::Error::Open(message) if message.contains("PDF 解析失败")),
        "{error}"
    );
}

#[test]
fn pdf_corrupt_stream_and_invalid_text_operations_propagate_errors() {
    use lopdf::{dictionary, Object, Stream};

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("damaged.pdf");
    let streams = [
        Stream::new(
            dictionary! { "Filter" => "FlateDecode" },
            b"BT /F1 12 Tf (Silently accepted without decoding) Tj ET".to_vec(),
        ),
        Stream::new(dictionary! {}, b"BT /F1 12 Tf Tj ET".to_vec()),
    ];
    for stream in streams {
        pdf_book(&path, "Healthy PDF");
        let mut pdf = lopdf::Document::load(&path).unwrap();
        pdf.objects.insert((4, 0), Object::Stream(stream));
        pdf.save(&path).unwrap();
        let error = engine()
            .open(&path, SIZE, &settings())
            .err()
            .expect("corrupt PDF page");
        assert!(
            matches!(
                &error,
                moyue_engine::Error::Render(message) if message.contains("文字提取失败")
            ),
            "{error}"
        );
    }
}

#[test]
fn pdf_text_expansion_budget_is_checked_before_decoding_cmap_glyphs() {
    use lopdf::{dictionary, Object, Stream};
    use moyue_engine::PdfFactory;

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("cmap-budget.pdf");
    let text = "A".repeat(12_000);
    pdf_book(&path, &text);
    let mut pdf = lopdf::Document::load(&path).unwrap();
    let cmap = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Budget def\n/CMapType 2 def\n\
         1 begincodespacerange\n<00> <FF>\nendcodespacerange\n\
         1 beginbfchar\n<41> <{}>\nendbfchar\n\
         endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n",
        "0042".repeat(24)
    );
    let mut compressed = pdf_flate(cmap.as_bytes());
    let filters = dictionary! { "Filter" => vec![Object::Name(b"AHx".to_vec()), Object::Name(b"Fl".to_vec())] };
    let cmap = pdf.add_object(Stream::new(filters.clone(), ascii_hex_pdf(&compressed)));
    pdf.get_object_mut((5, 0))
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("ToUnicode", Object::Reference(cmap));
    pdf.save(&path).unwrap();
    let provider = moyue_engine::RustPdfFactory.open(&path).unwrap();
    let error = provider.page_text(0).unwrap_err();
    assert!(error.to_string().contains("256 KiB"), "{error}");

    *compressed.last_mut().unwrap() ^= 1;
    pdf.objects.insert(
        cmap,
        Stream::new(filters, ascii_hex_pdf(&compressed)).into(),
    );
    pdf.save(&path).unwrap();
    let provider = moyue_engine::RustPdfFactory.open(&path).unwrap();
    let error = provider.page_text(0).unwrap_err();
    assert!(error.to_string().contains("Flate"), "{error}");
}

#[test]
fn pdf_text_extraction_restores_the_font_after_graphics_state_pop() {
    use lopdf::{dictionary, Object, Stream};
    use moyue_engine::PdfFactory;

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("graphics-state.pdf");
    pdf_book(&path, "Page text");
    let mut pdf = lopdf::Document::load(&path).unwrap();
    let mac_font = pdf.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        "Encoding" => "MacRomanEncoding",
    });
    let page = pdf.get_object_mut((3, 0)).unwrap().as_dict_mut().unwrap();
    page.set(
        "Resources",
        dictionary! {
            "Font" => dictionary! { "F1" => (5, 0), "F2" => mac_font },
        },
    );
    pdf.objects.insert(
        (4, 0),
        Object::Stream(Stream::new(
            dictionary! {},
            br"BT /F1 12 Tf (\216) Tj ET q BT /F2 12 Tf (\216) Tj ET Q BT (\216) Tj ET".to_vec(),
        )),
    );
    pdf.save(&path).unwrap();
    let provider = moyue_engine::RustPdfFactory.open(&path).unwrap();
    assert_eq!(provider.page_text(0).unwrap(), "Ž\né\nŽ\n");
}

#[test]
fn explicit_normal_css_weight_uses_the_reader_weight_in_pixels() {
    let temp = TempDir::new().unwrap();
    let path = epub(
        temp.path(),
        "font-weight.epub",
        &[(r#"<p style="font-weight:400"><span>Abc Abc</span></p>"#, "")],
        &[],
    );
    let mut doc = engine().open(&path, SIZE, &settings()).unwrap();
    let regular = gray(&mut *doc, 0, SIZE);
    let words = doc.page_words(0).unwrap();
    doc.set_layout(&LayoutSettings {
        font_weight: 600,
        ..settings()
    })
    .unwrap();
    let heavier = gray(&mut *doc, 0, SIZE);
    let ink = |buffer: &GrayBuffer| {
        buffer
            .pixels()
            .iter()
            .map(|pixel| u64::from(255 - pixel))
            .sum::<u64>()
    };
    assert!(ink(&regular) > 0);
    assert!(ink(&heavier) > ink(&regular));
    assert_eq!(doc.page_words(0).unwrap()[0].rects, words[0].rects);
}

#[test]
fn vertical_breaks_keep_punctuation_and_footnotes_attached_across_columns_and_pages() {
    let temp = TempDir::new().unwrap();
    let mut text = String::from(r#"<p style="writing-mode:vertical-rl;margin:0;line-height:1">"#);
    for index in 0..10 {
        text.push_str(&format!(
            r##"甲乙<a href="#comma{index}">，</a>丙<a href="#open{index}">（</a>丁戊己<a class="duokan-footnote" href="#note{index}"><img src="note.png" width="32" height="20"/></a>庚"##
        ));
    }
    text.push_str("</p>");
    let icon = png(32, 20, 63);
    let path = epub(
        temp.path(),
        "vertical-wrap.epub",
        &[(&text, "")],
        &[("note.png", &icon)],
    );
    let size = (90, 80);
    let style = LayoutSettings {
        margins: Margins {
            top: 12,
            bottom: 12,
            left: 0,
            right: 0,
        },
        font_size_px: 22,
        ..settings()
    };
    let mut doc = engine().open(&path, size, &style).unwrap();
    assert!(doc.page_count() > 1);
    let mut links_seen = 0;
    let mut commas_seen = 0;
    let mut opening_marks_seen = 0;
    let mut pages_with_notes = 0;
    let mut columns_with_notes = std::collections::HashSet::new();
    for page in 0..doc.page_count() {
        let image = gray(&mut *doc, page, size);
        let words = doc.page_words(page).unwrap();
        let links = doc.page_links(page).unwrap();
        pages_with_notes += usize::from(links.iter().any(|link| link.href.starts_with("#note")));
        for word in &words {
            let rect = word.rects[0];
            assert!(rect.bottom() <= size.1 as i32, "{:?} {rect:?}", word.text);
        }
        for link in links {
            let rect = link.rects[0];
            assert!(rect.bottom() <= size.1 as i32);
            if link.href.starts_with("#comma") {
                commas_seen += 1;
                assert!(words.iter().any(|prev| prev.text == "乙"
                    && prev.rects[0].x == rect.x
                    && prev.rects[0].bottom() == rect.y));
            } else if link.href.starts_with("#open") {
                opening_marks_seen += 1;
                assert!(words.iter().any(|next| next.text == "丁"
                    && next.rects[0].x == rect.x
                    && rect.bottom() == next.rects[0].y));
            } else if link.href.starts_with("#note") {
                links_seen += 1;
                columns_with_notes.insert(rect.x);
                assert!(words.iter().any(|prev| prev.text == "己"
                    && prev.rects[0].x == rect.x
                    && prev.rects[0].bottom() == rect.y));
                assert_eq!(rect.width, 22);
                assert!(rect.right() <= size.0 as i32);
                assert_eq!(image.get_pixel(rect.x + 2, rect.y + 2), Some(63));
                assert_eq!(image.get_pixel(rect.right() - 2, rect.y + 2), Some(63));
            }
        }
    }
    assert_eq!(links_seen, 10);
    assert_eq!(commas_seen, 10);
    assert_eq!(opening_marks_seen, 10);
    assert!(pages_with_notes > 1);
    assert!(columns_with_notes.len() > 1);
}

#[test]
fn pdf_corrupt_filter_chains_and_lzw_report_the_failing_filter() {
    use lopdf::{dictionary, Object, Stream};
    use weezl::{encode::Encoder, BitOrder};

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("filter-chain.pdf");
    let text = b"BT /F1 12 Tf (A complete prefix must not render) Tj ET";
    let mut compressed = Stream::new(dictionary! {}, text.to_vec());
    compressed.compress().unwrap();
    *compressed.content.last_mut().unwrap() ^= 1; // The text is valid, but its Adler-32 is not.
    let mut hex = ascii_hex_pdf(&compressed.content);
    let mut lzw = Encoder::with_tiff_size_switch(BitOrder::Msb, 8)
        .encode(text)
        .unwrap();
    let mut lzw_trailing_data = lzw.clone();
    lzw_trailing_data.push(0xff);
    lzw.pop(); // Truncates the EOD code after a syntactically complete PDF text operation.

    for (dictionary, data, filter) in [
        (
            dictionary! { "Filter" => vec![Object::Name(b"AHx".to_vec()), Object::Name(b"Fl".to_vec())], "DecodeParms" => vec![Object::Null, Object::Dictionary(dictionary! { "Predictor" => 1 })] },
            hex.clone(),
            "Flate",
        ),
        (
            dictionary! { "Filter" => "ASCIIHexDecode" },
            {
                hex.pop();
                hex
            },
            "ASCIIHex",
        ),
        (
            dictionary! { "Filter" => "ASCII85Decode" },
            b"z!~>".to_vec(),
            "ASCII85",
        ),
        (
            dictionary! { "Filter" => "RunLengthDecode" },
            [vec![text.len() as u8 - 1], text.to_vec()].concat(),
            "RunLength",
        ),
        (dictionary! { "Filter" => "LZWDecode" }, lzw.clone(), "LZW"),
        (
            dictionary! { "Filter" => "LZWDecode" },
            lzw_trailing_data,
            "LZW",
        ),
        (
            dictionary! { "Filter" => vec![Object::Name(b"AHx".to_vec()), Object::Name(b"LZW".to_vec())] },
            ascii_hex_pdf(&lzw),
            "LZW",
        ),
        (
            dictionary! { "Filter" => "FlateDecode", "DecodeParms" => dictionary! { "Predictor" => 15, "Columns" => 8 } },
            pdf_flate(&[0, b'A', b'B']),
            "PNG Predictor",
        ),
        (
            dictionary! { "Filter" => "LZWDecode", "DecodeParms" => dictionary! { "Predictor" => 2, "Columns" => 2 } },
            Encoder::with_tiff_size_switch(BitOrder::Msb, 8)
                .encode(b"A")
                .unwrap(),
            "TIFF Predictor",
        ),
    ] {
        replace_pdf_content(&path, Stream::new(dictionary, data));
        let error = engine().open(&path, SIZE, &settings()).err().expect(filter);
        assert!(
            matches!(&error, moyue_engine::Error::Render(message)
                if message.contains("文字提取失败") && message.contains(filter)),
            "{error}"
        );
    }
}

#[test]
fn pdf_lzw_rejects_nonzero_bits_after_eod() {
    use lopdf::{dictionary, Stream};
    use moyue_engine::PdfFactory;

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("lzw-padding.pdf");
    let filter = dictionary! { "Filter" => "LZWDecode" };
    // Five 9-bit codes: Clear, 'q', space, 'Q', EOD; then three zero padding bits.
    let valid = [0x80, 0x1c, 0x44, 0x05, 0x18, 0x08];
    replace_pdf_content(&path, Stream::new(filter.clone(), valid.to_vec()));
    let pdf = moyue_engine::RustPdfFactory.open(&path).unwrap();
    assert!(pdf.page_text(0).is_ok());

    for padding_bit in [1, 2, 4] {
        let mut damaged = valid;
        damaged[5] |= padding_bit;
        replace_pdf_content(&path, Stream::new(filter.clone(), damaged.to_vec()));
        let error = engine()
            .open(&path, SIZE, &settings())
            .err()
            .expect("LZW must reject a set padding bit");
        assert!(
            matches!(&error, moyue_engine::Error::Render(message)
                if message.contains("LZW") && message.contains("结束码后有非零填充位")),
            "{error}"
        );
    }
}

#[test]
fn pdf_filter_chains_preserve_valid_png_and_tiff_predictors() {
    use lopdf::{dictionary, Object, Stream};
    use weezl::{encode::Encoder, BitOrder};

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("predictors.pdf");
    let text = b"BT /F1 12 Tf (Verified PDF text) Tj ET";
    let differenced: Vec<_> = text
        .iter()
        .zip([0].iter().chain(text))
        .map(|(&value, &left)| value.wrapping_sub(left))
        .collect();
    let png_row = [vec![1], differenced.clone()].concat();
    let data = vec![
        Object::Null,
        Object::Dictionary(dictionary! { "Predictor" => 15, "Columns" => text.len() as i64 }),
    ];
    let ascii85 = ascii85_pdf(&pdf_flate(&png_row));
    replace_pdf_content(
        &path,
        Stream::new(
            dictionary! { "Filter" => vec![Object::Name(b"A85".to_vec()), Object::Name(b"Fl".to_vec())], "DecodeParms" => data },
            ascii85,
        ),
    );
    assert_pdf_verified_text(&path);

    for early_change in [0, 1] {
        let mut encoder = if early_change == 0 {
            Encoder::new(BitOrder::Msb, 8)
        } else {
            Encoder::with_tiff_size_switch(BitOrder::Msb, 8)
        };
        let data = encoder.encode(&differenced.repeat(128)).unwrap();
        replace_pdf_content(
            &path,
            Stream::new(
                dictionary! { "Filter" => "LZW", "DecodeParms" => dictionary! {
                    "Predictor" => 2, "Columns" => text.len() as i64, "EarlyChange" => early_change
                }},
                data,
            ),
        );
        assert_pdf_verified_text(&path);
    }

    // Brotli followed by RunLength: both filters must reach their own end markers.
    let mut brotli_data = b"\x8f\x13\x80\x25\x42\x54\x20\x2f\x46\x31\x20\x31\x32\x20\x54\x66\x20\x28\x56\x65\x72\x69\x66\x69\x65\x64\x20\x50\x44\x46\x20\x74\x65\x78\x74\x29\x20\x54\x6a\x20\x45\x54\x80\x03".to_vec();
    let filter = dictionary! { "Filter" => vec![Object::Name(b"BrotliDecode".to_vec()), Object::Name(b"RL".to_vec())] };
    replace_pdf_content(&path, Stream::new(filter.clone(), brotli_data.clone()));
    assert_pdf_verified_text(&path);
    brotli_data.push(0);
    replace_pdf_content(&path, Stream::new(filter, brotli_data));
    let error = engine()
        .open(&path, SIZE, &settings())
        .err()
        .expect("Brotli trailing byte");
    assert!(error.to_string().contains("Brotli"), "{error}");
}

fn assert_pdf_verified_text(path: &Path) {
    use moyue_engine::PdfFactory;

    let provider = moyue_engine::RustPdfFactory.open(path).unwrap();
    assert!(provider.page_text(0).unwrap().contains("Verified PDF text"));
}

fn replace_pdf_content(path: &Path, stream: lopdf::Stream) {
    pdf_book(path, "Healthy PDF");
    let mut pdf = lopdf::Document::load(path).unwrap();
    pdf.objects.insert((4, 0), lopdf::Object::Stream(stream));
    pdf.save(path).unwrap();
}

fn pdf_flate(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn ascii_hex_pdf(data: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::new();
    for byte in data {
        write!(encoded, "{byte:02x}").unwrap();
    }
    encoded.push(b'>');
    encoded
}

fn ascii85_pdf(data: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    for group in data.chunks(4) {
        let mut bytes = [0; 4];
        bytes[..group.len()].copy_from_slice(group);
        let mut value = u32::from_be_bytes(bytes);
        let mut digits = [0; 5];
        for digit in digits.iter_mut().rev() {
            *digit = (value % 85) as u8 + b'!';
            value /= 85;
        }
        output.extend_from_slice(&digits[..group.len() + 1]);
    }
    output.extend_from_slice(b"~>\r\n");
    output
}

#[test]
fn repository_epubs_preserve_layout_navigation_and_text() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let engine = MoyueEngine::default();
    let size = (758, 1024);
    let mut layout = settings();
    layout.font_face = "Songti SC".into();
    for (sample, toc_label, link, word) in [
        (
            "test-books/墨阅注释测试书.epub",
            "跨文件尾注",
            Some("notes.xhtml#endnote1"),
            None,
        ),
        (
            "test-books/音标与词典测试书.epub",
            "正文国际音标",
            None,
            Some("ɪ"),
        ),
        (
            "engine/fixtures/fine_duokan.epub",
            "多看精排",
            Some("#df-1"),
            None,
        ),
        (
            "engine/fixtures/alice.epub",
            "Rabbit-Hole",
            None,
            Some("Alice"),
        ),
    ] {
        let path = root.join(sample);
        let mut doc = engine.open_at(&path, size, &layout, None).unwrap();
        doc.catchup_render().unwrap();
        let chapter = doc
            .toc()
            .unwrap()
            .into_iter()
            .find(|entry| entry.title.contains(toc_label))
            .unwrap_or_else(|| panic!("{sample}: missing TOC entry {toc_label}"));
        let count = doc.page_count();
        assert!(count > 1, "{sample}");
        let target_page = doc.page_of_xpointer(&chapter.xpointer).unwrap();
        assert_eq!(target_page, chapter.page, "{sample}");
        let mut ink_pages = 0;
        let mut found_word = word.is_none();
        let mut found_link = link.is_none();
        for page in 0..count {
            let frame = gray(&mut doc, page, size);
            ink_pages += u32::from(has_ink(&frame));
            let pointer = doc.page_xpointer(page).unwrap();
            assert_eq!(
                doc.page_of_xpointer(&pointer).unwrap(),
                page,
                "{sample}: page {page}, pointer {pointer}, ink {}",
                has_ink(&frame)
            );
            if let Some(word) = word {
                found_word |= doc
                    .page_words(page)
                    .unwrap()
                    .iter()
                    .any(|item| item.text.contains(word) && !item.rects.is_empty());
            }
            if let Some(href) = link {
                for item in doc
                    .page_links(page)
                    .unwrap()
                    .into_iter()
                    .filter(|item| item.href == href)
                {
                    let LinkTarget::Internal { xpointer, .. } = item.target else {
                        panic!("{sample}: {href} must resolve inside the book");
                    };
                    assert!(!item.rects.is_empty(), "{sample}: {href}");
                    assert!(
                        doc.page_of_xpointer(&xpointer).unwrap() < count,
                        "{sample}: {href}"
                    );
                    found_link = true;
                }
            }
        }
        assert!(
            ink_pages > 1 && found_word && found_link,
            "{sample}: ink={ink_pages} word={found_word} link={found_link}"
        );
        let mut resumed = engine
            .open_at(&path, size, &layout, Some(&chapter.xpointer))
            .unwrap();
        let mut changed = layout.clone();
        changed.font_size_px += 6;
        resumed.set_layout(&changed).unwrap();
        resumed.catchup_render().unwrap();
        let current = resumed.current_page();
        assert_eq!(
            resumed.page_of_xpointer(&chapter.xpointer).unwrap(),
            current,
            "{sample}"
        );
        assert!(has_ink(&gray(&mut resumed, current, size)), "{sample}");
    }
}

#[test]
fn drop_caps_exclude_every_intersecting_line_and_painted_pixel() {
    let temp = TempDir::new().unwrap();
    let styles = r#"<style>
        body { margin:0; line-height:26px }
        p { margin:0; text-align:left; text-indent:0 }
        .dropcap { float:left; font-size:78px; line-height:1; padding-right:8px }
        .duokan-dropcap { font-size:78px; line-height:1; margin-right:8px }
        .pseudo::first-letter { float:left; font-size:78px; line-height:1; margin-right:8px }
        .initial { initial-letter:3 }
        </style>"#;
    let intro = [
        (r#"<p> <span class="dropcap">M</span> "#, "M", "</p>"),
        (
            r#"<p><em><span class="duokan-dropcap">M</span></em> "#,
            "M",
            "</p>",
        ),
        (r#"<p class="pseudo"><b>M</b> "#, "M", "</p>"),
        (r#"<p class="initial">M "#, "M", "</p>"),
        (r#"<p><span style="font-size:78px">M</span> "#, "M", "</p>"),
    ];
    let body = "alpha beta gamma delta epsilon zeta eta theta ".repeat(22);
    for (variant, (open, letter, close)) in intro.iter().enumerate() {
        let chapter = format!("{styles}{open}{body}{close}");
        let isolated = format!("{styles}{open}{close}");
        let path = epub(
            temp.path(),
            &format!("drop-{variant}.epub"),
            &[(&chapter, "")],
            &[],
        );
        let cap_path = epub(
            temp.path(),
            &format!("cap-{variant}.epub"),
            &[(&isolated, "")],
            &[],
        );
        let mut settings = settings();
        settings.fine_typesetting = true;
        let engine = engine();
        let mut doc = engine.open_at(&path, SIZE, &settings, None).unwrap();
        let mut cap_doc = engine.open_at(&cap_path, SIZE, &settings, None).unwrap();
        let words = doc.page_words(0).unwrap();
        let cap = words
            .iter()
            .find(|word| word.text == *letter)
            .unwrap()
            .rects[0];
        assert!(cap.height >= 65, "{variant}: {cap:?}");
        let mut avoided = Vec::new();
        let mut returned = false;
        for word in words.iter().filter(|word| word.text != *letter) {
            for rect in &word.rects {
                if rect.y < cap.bottom() && rect.bottom() > cap.y {
                    assert!(
                        rect.x >= cap.right(),
                        "{variant}: {cap:?} overlaps {rect:?}"
                    );
                    if !avoided.contains(&rect.y) {
                        avoided.push(rect.y);
                    }
                } else if rect.y >= cap.bottom() && rect.x == cap.x {
                    returned = true;
                }
            }
        }
        assert!(avoided.len() >= 2 && returned, "{variant}: {avoided:?}");
        let rendered = gray(&mut doc, 0, SIZE);
        let cap_only = gray(&mut cap_doc, 0, SIZE);
        let y_end = cap.bottom().min(SIZE.1 as i32) as usize;
        let x_end = cap.right() as usize;
        let mut ink = 0;
        for y in cap.y as usize..y_end {
            let range = y * SIZE.0 as usize + cap.x as usize..y * SIZE.0 as usize + x_end;
            let a = &cap_only.pixels()[range.clone()];
            let b = &rendered.pixels()[range];
            ink += a.iter().filter(|&&value| value < 192).count();
            assert_eq!(a, b, "{variant}: row {y} inside cap's paint area");
        }
        assert!(ink > 100, "{variant}: fixture must paint real ink");
        assert!(doc
            .page_words(1)
            .unwrap()
            .iter()
            .any(|word| word.rects[0].x == cap.x));
    }
}

#[test]
fn fine_epub_background_cover_and_repeating_card_paint_without_distortion() {
    let temp = TempDir::new().unwrap();
    let cover = png(80, 120, 40);
    let tile = png(14, 10, 173);
    let css = br#"
      body.cover { background: white url(../images/cover.png) center / contain no-repeat }
      .card { background: url(../images/tile.png) repeat; border: 1px solid #999;
              border-left: 5px solid #222; border-radius: 9px; padding: 15px;
              width: 90px; height: 44px; box-shadow: 6px 6px 0 #777 }
    "#;
    let cover_html = r#"<html><head><link rel="stylesheet" href="style/book.css"/></head><body class="cover"></body></html>"#;
    let card_html = r#"<html><head><link rel="stylesheet" href="style/book.css"/></head><body><div class="card">Card</div><hr/></body></html>"#;
    let path = epub(
        temp.path(),
        "background.epub",
        &[(cover_html, "duokan-page-fullscreen"), (card_html, "")],
        &[
            ("style/book.css", css),
            ("images/cover.png", &cover),
            ("images/tile.png", &tile),
        ],
    );
    let mut doc = engine().open_at(&path, SIZE, &settings(), None).unwrap();
    let cover = gray(&mut doc, 0, SIZE);
    let card = gray(&mut doc, 1, SIZE);
    let pixel = |image: &GrayBuffer, x: usize, y: usize| image.pixels()[y * SIZE.0 as usize + x];
    assert_eq!(pixel(&cover, 240, 5), 40);
    assert_eq!(pixel(&cover, 2, 320), 255);
    assert_eq!(pixel(&card, 62, 49), 173);
    assert_eq!(pixel(&card, 49, 57), 34);
    assert_eq!(pixel(&card, 92, 40), 153);
    assert_eq!(pixel(&card, 177, 60), 119);
    assert!(pixel(&card, 48, 40) > 210);
}

#[test]
fn fine_epub_preserves_author_alignment_linked_notes_tables_and_ruby() {
    let temp = TempDir::new().unwrap();
    let note = png(16, 16, 30);
    let figure = png(90, 45, 96);
    let html = r##"
      <html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
      <head><style>
        p { text-indent:2em }
        .poem { text-align:center; text-indent:0; margin:0 }
        .signature { text-align:right; duokan-text-indent:0 }
        .spaced { letter-spacing:5px }
        figcaption { text-align:center }
      </style></head><body>
      <p class="poem">Verse</p><p class="signature">Signed</p>
      <p>Note<a class="duokan-footnote" href="#foot"><img src="note.png" style="width:12px;height:12px"/></a></p>
      <aside id="foot" epub:type="footnote"><p>PopupOnly</p></aside>
      <p><ruby>A<rt>alpha</rt>B<rt>beta</rt></ruby> End</p>
      <figure class="duokan-image-single"><img src="figure.png" width="90" height="90"/><figcaption>Caption</figcaption></figure>
      <ol start="4"><li>Ordered</li><li value="9">Repeated</li></ol>
      <table style="width:100%;border:1px solid;"><tr><td>West</td><td>East</td></tr></table>
      <p>Wide</p><p class="spaced">Wide</p><hr/>
      </body></html>"##;
    let path = epub(
        temp.path(),
        "fine.epub",
        &[(html, "")],
        &[("note.png", &note), ("figure.png", &figure)],
    );
    let mut styles = settings();
    styles.fine_typesetting = true;
    styles.user_css = Some("body, p { text-indent: 2em; }".into());
    let mut doc = engine()
        .with_reader_css_defaults()
        .open_at(&path, SIZE, &styles, None)
        .unwrap();
    let mut all = Vec::new();
    for page in 0..doc.page_count() {
        all.extend(doc.page_words(page).unwrap());
    }
    let word = |value| all.iter().find(|entry| entry.text == value).unwrap().rects[0];
    assert!((word("Verse").x + word("Verse").width / 2 - 240).abs() <= 1);
    assert_eq!(word("Signed").right(), 432);
    assert!(all
        .iter()
        .all(|entry| entry.text != "PopupOnly" && entry.text != "4" && entry.text != "9"));
    assert!(!doc.page_links(0).unwrap().is_empty());
    assert!(word("alpha").bottom() <= word("A").y + 1);
    assert!(word("beta").x >= word("alpha").right() - 1);
    assert!((word("Caption").x + word("Caption").width / 2 - 240).abs() <= 1);
    assert!(word("Ordered").x >= 75);
    assert_eq!(word("West").y, word("East").y);
    assert!(word("West").right() < word("East").x);
    let widths: Vec<_> = all
        .iter()
        .filter(|entry| entry.text == "Wide")
        .map(|entry| entry.rects[0].width)
        .collect();
    assert!(widths[1] - widths[0] >= 15, "{widths:?}");
    let mut image_rows = 0;
    for page in 0..doc.page_count() {
        let image = gray(&mut doc, page, SIZE);
        let (rows, tail) = image.pixels().as_chunks::<{ SIZE.0 as usize }>();
        assert!(tail.is_empty());
        image_rows += rows
            .iter()
            .filter(|row| row[215..265].iter().all(|&pixel| pixel == 96))
            .count();
    }
    // The raster bounds cover one extra row when the figure starts between pixels.
    assert!(
        (45..=46).contains(&image_rows),
        "2:1 figure painted {image_rows} rows"
    );
}

#[test]
fn page_break_aliases_keep_small_boxes_together_and_split_overlong_ones() {
    let temp = TempDir::new().unwrap();
    let story = "Survives ".repeat(180);
    let html = format!(
        r#"<style>
      p {{margin:0}} .filler {{height:455px}} .keep {{page-break-inside:avoid; padding:20px; border:1px solid}}
      .force {{break-before:page; page-break-after:always}}
      </style><div class="filler">First</div>
      <div class="keep"><p>KeepOne</p><p>KeepTwo</p><p>KeepThree</p></div>
      <p class="force">Forced</p><div class="keep">{story}</div><p style="break-after:page">End</p>"#
    );
    let path = epub(temp.path(), "breaks.epub", &[(&html, "")], &[]);
    let mut doc = engine().open_at(&path, SIZE, &settings(), None).unwrap();
    doc.catchup_render().unwrap();
    let page = |n| {
        doc.page_words(n)
            .unwrap()
            .into_iter()
            .map(|word| word.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(page(0), ["First"]);
    assert_eq!(page(1), ["KeepOne", "KeepTwo", "KeepThree"]);
    assert_eq!(page(2), ["Forced"]);
    assert_eq!(page(3).first().map(String::as_str), Some("Survives"));
    let tokens: Vec<_> = (3..doc.page_count()).flat_map(page).collect();
    assert_eq!(
        tokens
            .iter()
            .filter(|token| token.as_str() == "Survives")
            .count(),
        180
    );
    assert_eq!(tokens.last().map(String::as_str), Some("End"));
    assert!(doc
        .page_words(doc.page_count() - 1)
        .unwrap()
        .iter()
        .any(|word| word.text == "End"));
}

#[test]
fn modern_fine_sample_paints_vector_primitives_and_structured_math() {
    let engine = engine();
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fixtures/fine_modern.epub");
    let mut doc = engine.open_at(&sample, SIZE, &settings(), None).unwrap();
    let svg = gray(&mut doc, 0, SIZE);
    let pixel = |x: usize, y: usize| svg.pixels()[y * SIZE.0 as usize + x];
    assert!(pixel(72, 55) < 70, "SVG rectangle");
    assert!(pixel(125, 100) > 225, "SVG white circle");
    assert!(doc
        .page_words(0)
        .unwrap()
        .iter()
        .any(|word| word.text == "SVG"));

    let page = doc.page_of_xpointer("/body/DocFragment[4]").unwrap();
    let words = doc.page_words(page).unwrap();
    let numerator = words.iter().find(|word| word.text == "m").unwrap().rects[0];
    let denominator = words.iter().find(|word| word.text == "v").unwrap().rects[0];
    assert!(denominator.y >= numerator.bottom());
    assert!((denominator.x - numerator.x).abs() < 70);
}

#[test]
fn inline_float_wraps_and_keeps_its_first_annotated_line_at_a_page_break() {
    let temp = TempDir::new().unwrap();
    let html = r#"<style>
        body, p { line-height:26px; margin:0; text-indent:0 }
        .small { float:left; font-size:30px; line-height:1; padding-right:6px }
        .wide { float:left; width:110px; font-size:22px; line-height:1.2 }
        </style><div style="height:525px">Filler</div>
        <p><span class="small">M</span><ruby>Base<rt>Note</rt></ruby> after</p>
        <p><span class="wide">Alpha Beta Gamma Delta Epsilon Zeta</span>Some text follows the full floating caption.</p>"#;
    let path = epub(temp.path(), "float-boundary.epub", &[(html, "")], &[]);
    let doc = engine().open_at(&path, SIZE, &settings(), None).unwrap();
    let first = doc.page_words(0).unwrap();
    assert!(first.iter().all(|word| word.text != "M"));
    let following = doc.page_words(1).unwrap();
    let rect = |text| {
        following
            .iter()
            .find(|word| word.text == text)
            .unwrap()
            .rects[0]
    };
    assert!(rect("Base").x >= rect("M").right());
    assert!(rect("Note").y <= rect("Base").y);
    assert!(rect("Alpha").height >= 20);
    assert!(rect("Zeta").y > rect("Alpha").y);
}

#[test]
fn keep_together_remeasures_when_an_existing_float_changes_line_width() {
    let temp = TempDir::new().unwrap();
    let image = png(190, 175, 80);
    let html = format!(
        r#"<style>
        body, p {{ line-height:26px; margin:0; text-indent:0 }}
        .keep {{ break-inside:avoid }}
        </style><div style="height:370px">Filler</div>
        <img src="square.png" style="width:190px;height:175px;float:left"/>
        <p class="keep">{}Finished</p>"#,
        "Group ".repeat(36)
    );
    let path = epub(
        temp.path(),
        "avoid-float.epub",
        &[(&html, "")],
        &[("square.png", &image)],
    );
    let doc = engine().open_at(&path, SIZE, &settings(), None).unwrap();
    assert!(doc
        .page_words(0)
        .unwrap()
        .iter()
        .all(|word| word.text != "Group"));
    let next = doc.page_words(1).unwrap();
    assert_eq!(next.iter().filter(|word| word.text == "Group").count(), 36);
    assert!(next.iter().any(|word| word.text == "Finished"));
}

#[test]
fn force_bw_text_renders_light_colored_text_as_pure_black() {
    let temp = TempDir::new().unwrap();

    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    let engine = MoyueEngine::new(Arc::new(fonts));

    let size = (480, 360);
    let base_settings = LayoutSettings {
        font_face: "Noto Sans SC".into(),
        font_size_px: 46,
        line_spacing_percent: 150,
        dpi: 300,
        margins: Margins {
            left: 24,
            right: 24,
            top: 24,
            bottom: 24,
        },
        force_bw_text: false,
        ..LayoutSettings::default()
    };
    let bw_settings = LayoutSettings {
        force_bw_text: true,
        ..base_settings.clone()
    };

    // Each paragraph is checked on its own page so the assertions do not depend on where
    // pagination happens to place the line inside the viewport.
    let paragraphs = [
        (
            "light-gray",
            r#"<p style="color:#cccccc;margin:0">中文正文测试</p>"#,
        ),
        (
            "light-blue",
            r#"<p style="color:#7cc4ff;margin:0">测试世界中文</p>"#,
        ),
        (
            "thin-light",
            r#"<p style="color:#d0d0d0;font-weight:100;margin:0">正文测试世界</p>"#,
        ),
    ];
    let inked_page = |document: &mut dyn Document, size: (u32, u32)| {
        for page in 0..document.page_count() {
            let buffer = gray(document, page, size);
            if buffer.pixels().iter().any(|&pixel| pixel < 255) {
                return buffer;
            }
        }
        panic!("paragraph rendered no visible pixels on any page");
    };
    for (label, body) in paragraphs {
        let html = format!("<html><body>{body}</body></html>");
        let path = epub(
            temp.path(),
            &format!("{label}.epub"),
            &[(html.as_str(), "")],
            &[],
        );

        let mut normal_doc = engine.open_at(&path, size, &base_settings, None).unwrap();
        let normal_buf = inked_page(&mut normal_doc, size);
        let normal_min = *normal_buf.pixels().iter().min().unwrap();
        let normal_non_white = normal_buf.pixels().iter().filter(|&&p| p < 255).count();
        assert!(
            normal_non_white > 100,
            "{label}: expected visible light-colored text pixels, got {normal_non_white}"
        );
        assert!(
            normal_min > 120,
            "{label}: without force_bw_text light text must stay light, min pixel={normal_min}"
        );

        let mut bw_doc = engine.open_at(&path, size, &bw_settings, None).unwrap();
        let bw_buf = inked_page(&mut bw_doc, size);
        let pure_black_pixels = bw_buf.pixels().iter().filter(|&&p| p == 0).count();
        assert!(
            pure_black_pixels > 40,
            "{label}: expected pure black (0) glyph interiors with force_bw_text=true, got {pure_black_pixels}"
        );
        assert_eq!(
            bw_buf.pixels().iter().min(),
            Some(&0),
            "{label}: force_bw_text=true must reach pure black, min pixel={:?}",
            bw_buf.pixels().iter().min()
        );
        assert!(
            bw_buf.pixels() != normal_buf.pixels(),
            "{label}: force_bw_text=true must change the rasterized page"
        );
    }

    // Verify LayoutSettings serde roundtrip preserves force_bw_text.
    let encoded = bincode::serialize(&bw_settings).unwrap();
    let decoded: LayoutSettings = bincode::deserialize(&encoded).unwrap();
    assert_eq!(decoded, bw_settings);
    assert!(decoded.force_bw_text);
}

#[test]
fn android_high_dpi_cold_open_and_page_turns_stay_smooth_and_non_tofu() {
    let temp = TempDir::new().unwrap();
    let mut chapters_owned = Vec::new();
    for ch in 0..20 {
        let mut body = format!("<h1>第{}章 中文正文</h1>", ch + 1);
        for p in 0..45 {
            body.push_str(&format!(
                r#"<p id="c{ch}-p{p}">中文正文（测试世界），Body font testing. 中文正文「测试」世界。测试正文，中文世界！</p>"#
            ));
        }
        chapters_owned.push(body);
    }
    let chapters: Vec<(&str, &str)> = chapters_owned.iter().map(|s| (s.as_str(), "")).collect();
    let path = epub(temp.path(), "android-hidpi-3x.epub", &chapters, &[]);

    // Simulate an Android device font registry with real CJK + Latin fonts.
    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans CJK SC"),
        )
        .unwrap();
    fonts
        .register_font(
            include_bytes!("fixtures/SourceHanSerifCN-subset.otf").to_vec(),
            0,
            Some("Source Han Serif CN"),
        )
        .unwrap();
    fonts
        .register_font(BASE_FONT.to_vec(), 0, Some("Roboto"))
        .unwrap();
    fonts.set_cjk_family("Noto Sans CJK SC");
    let engine = MoyueEngine::new(Arc::new(fonts));

    // Android flagship viewport: 1260x2800 @ 3x DPR (480 DPI), 60px reading font.
    let size = (1260u32, 2800u32);
    let layout = LayoutSettings {
        font_face: "Noto Sans CJK SC".into(),
        fallback_font_faces: vec!["Roboto".into()],
        font_size_px: 60,
        line_spacing_percent: 170,
        dpi: 480,
        margins: Margins {
            left: 72,
            right: 72,
            top: 96,
            bottom: 96,
        },
        fine_typesetting: true,
        ..LayoutSettings::default()
    };

    let mut buffer = GrayBuffer::new(size.0, size.1);
    let cold_start = Instant::now();
    let mut doc = engine.open_at(&path, size, &layout, None).unwrap();
    doc.render_page(0, &mut buffer).unwrap();
    let cold_open_ms = cold_start.elapsed();

    let first_page_ink = buffer.pixels().iter().filter(|&&p| p < 128).count();
    assert!(
        first_page_ink > 5_000,
        "high-DPI page 0 should render dense non-tofu CJK ink, got {first_page_ink}"
    );
    assert!(
        cold_open_ms < Duration::from_millis(800),
        "1260x2800 @ 3x DPR cold open + first frame took {cold_open_ms:?} (> 800ms budget)"
    );

    // Measure sequential page turns across current and next chapters.
    let mut turn_durations = Vec::new();
    let total_turns = doc.page_count().min(10);
    assert!(
        total_turns >= 4,
        "expected multi-page high-DPI chapter, got {} pages",
        doc.page_count()
    );
    let mut previous_pixels = buffer.pixels().to_vec();
    let mut distinct_pages = 0usize;
    for page in 1..total_turns {
        let t0 = Instant::now();
        doc.render_page(page, &mut buffer).unwrap();
        turn_durations.push(t0.elapsed());
        let ink = buffer.pixels().iter().filter(|&&p| p < 128).count();
        assert!(ink > 1_000, "page {page} had insufficient ink: {ink}");
        if buffer.pixels() != previous_pixels.as_slice() {
            distinct_pages += 1;
        }
        previous_pixels.copy_from_slice(buffer.pixels());
    }
    assert!(
        distinct_pages >= 2,
        "sequential pages must render distinct content"
    );

    let max_turn = turn_durations.iter().copied().max().unwrap_or_default();
    let avg_turn =
        turn_durations.iter().copied().sum::<Duration>() / (turn_durations.len().max(1) as u32);
    assert!(
        max_turn < Duration::from_millis(250),
        "high-DPI page turn spike too slow: max={max_turn:?}, avg={avg_turn:?}"
    );
    assert!(
        avg_turn < Duration::from_millis(120),
        "high-DPI average page turn too slow: avg={avg_turn:?}, max={max_turn:?}"
    );

    // Verify restyle (font size change) + first frame is also responsive.
    let restyle_start = Instant::now();
    let larger = LayoutSettings {
        font_size_px: 68,
        ..layout
    };
    doc.set_layout(&larger).unwrap();
    doc.render_page(0, &mut buffer).unwrap();
    let restyle_ms = restyle_start.elapsed();
    assert!(
        restyle_ms < Duration::from_millis(800),
        "high-DPI restyle + render took {restyle_ms:?}"
    );

    // Verify distinct CJK glyphs render distinct pixels (non-tofu check at 1260x2800).
    let zhong_path = temp.path().join("zhong.txt");
    let guo_path = temp.path().join("guo.txt");
    std::fs::write(&zhong_path, "中").unwrap();
    std::fs::write(&guo_path, "文").unwrap();
    fn inked_page(document: &mut dyn Document, size: (u32, u32)) -> GrayBuffer {
        for page in 0..document.page_count() {
            let buffer = gray(document, page, size);
            if buffer.pixels().iter().any(|&pixel| pixel < 128) {
                return buffer;
            }
        }
        panic!("glyph must render visible ink on some page");
    }
    let mut zhong_doc = engine
        .open_at(&zhong_path, (320, 320), &larger, None)
        .unwrap();
    let mut wen_doc = engine
        .open_at(&guo_path, (320, 320), &larger, None)
        .unwrap();
    let zhong_buf = inked_page(&mut zhong_doc, (320, 320));
    let wen_buf = inked_page(&mut wen_doc, (320, 320));
    assert_ne!(
        zhong_buf.pixels(),
        wen_buf.pixels(),
        "distinct CJK glyphs must not collapse to identical tofu boxes"
    );

    eprintln!(
        "[android-hidpi-3x-perf] size={}x{} cold_open={:?} avg_turn={:?} max_turn={:?} restyle={:?}",
        size.0, size.1, cold_open_ms, avg_turn, max_turn, restyle_ms
    );
}

#[test]
fn typography_letter_spacing_weight_margins_para_spacing_line_height_and_indent() {
    let temp = TempDir::new().unwrap();
    let html = r#"
        <html><head><style>
            body { line-height: 1.7; }
            h1 { font-size: 1.4em; margin: 1em 0 0.8em; text-align: center; }
            p { text-indent: 2em; margin: 0.6em 0; }
            p.poem { text-indent: 0; margin: 0; text-align: center; }
        </style></head><body>
            <h1>排版全链路验证</h1>
            <p>第一段正文测试字距、字重加粗、页边距、段落间距、行距与首行缩进的真实渲染效果。</p>
            <p>第二段正文用于验证段落间距与四边页边距的垂直水平偏移，以及中英混排 Hello World 表现。</p>
            <p class="poem">精排诗句保留原样</p>
        </body></html>
    "#;
    let path = epub(temp.path(), "typo-all.epub", &[(html, "")], &[]);

    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    fonts
        .register_font(
            include_bytes!("fixtures/ReaderBase.ttf").to_vec(),
            0,
            Some("ReaderBase"),
        )
        .unwrap();
    let eng = MoyueEngine::new(Arc::new(fonts)).with_reader_css_defaults();

    let size = (600, 900);
    let base = LayoutSettings {
        font_size_px: 36,
        line_spacing_percent: 140,
        margins: Margins {
            left: 30,
            right: 30,
            top: 30,
            bottom: 30,
        },
        font_face: "ReaderBase".into(),
        fallback_font_faces: vec!["Noto Sans SC".into()],
        embedded_styles: true,
        embedded_fonts: true,
        fine_typesetting: true,
        font_weight: 400,
        dpi: 300,
        user_css: Some(
            "body { text-indent: 2em; line-height: 1.40; }\np { text-indent: 2em; margin-top: 0em; margin-bottom: 0.6em; }"
                .into(),
        ),
        force_bw_text: false,
    };

    let render = |layout: &LayoutSettings| -> (GrayBuffer, Vec<moyue_engine::Word>) {
        let mut doc = eng.open_at(&path, size, layout, None).unwrap();
        let buf = gray(&mut doc, 0, size);
        let words = doc.page_words(0).unwrap();
        (buf, words)
    };
    let ink_mass = |buf: &GrayBuffer| -> u64 {
        buf.pixels()
            .iter()
            .map(|&p| u64::from(255 - p))
            .sum::<u64>()
    };
    let diff_count = |a: &GrayBuffer, b: &GrayBuffer| -> usize {
        a.pixels()
            .iter()
            .zip(b.pixels())
            .filter(|(x, y)| x != y)
            .count()
    };

    let (base_buf, base_words) = render(&base);
    let base_ink = ink_mass(&base_buf);
    assert!(base_ink > 1000, "baseline must have visible ink");

    // 1. Font weight: synthetic thinning (300) < normal (400) < 500 < 600 < 700 on single-weight CJK font.
    let mut prev_ink = 0u64;
    for weight in [300u16, 400, 500, 600, 700] {
        let mut s = base.clone();
        s.font_weight = weight;
        let (buf, _) = render(&s);
        let ink = ink_mass(&buf);
        assert!(
            ink > prev_ink,
            "weight {weight} ink ({ink}) must strictly exceed previous ({prev_ink})"
        );
        if weight != 400 {
            assert!(
                diff_count(&base_buf, &buf) > 500,
                "weight {weight} must produce visible pixel diff"
            );
        }
        prev_ink = ink;
    }

    // 2. Letter spacing: positive em spacing spreads glyphs and changes pixels.
    let mut ls = base.clone();
    ls.user_css = Some(format!(
        "{}\nbody, p, div, span, li {{ letter-spacing: 0.250em !important; }}",
        base.user_css.as_deref().unwrap()
    ));
    let (ls_buf, ls_words) = render(&ls);
    assert!(diff_count(&base_buf, &ls_buf) > 1000);
    let base_p1_x = base_words.iter().find(|w| w.text == "段").unwrap().rects[0].x;
    let ls_p1_x = ls_words.iter().find(|w| w.text == "段").unwrap().rects[0].x;
    assert!(
        ls_p1_x > base_p1_x + 5,
        "letter-spacing must push later chars right: base={base_p1_x}, spaced={ls_p1_x}"
    );

    // 3. Margins (all 4 sides): increasing margins shifts content right and down.
    let mut mg = base.clone();
    mg.margins = Margins {
        left: 110,
        right: 110,
        top: 120,
        bottom: 90,
    };
    let (mg_buf, mg_words) = render(&mg);
    assert!(diff_count(&base_buf, &mg_buf) > 1000);
    let base_first_y = base_words.iter().map(|w| w.rects[0].y).min().unwrap();
    let mg_first_y = mg_words.iter().map(|w| w.rects[0].y).min().unwrap();
    assert!(
        mg_first_y >= base_first_y + 70,
        "top margin must push content down: base={base_first_y}, margin={mg_first_y}"
    );
    let base_min_x = base_words.iter().map(|w| w.rects[0].x).min().unwrap();
    let mg_min_x = mg_words.iter().map(|w| w.rects[0].x).min().unwrap();
    assert!(
        mg_min_x >= base_min_x + 50,
        "left margin must push content right: base={base_min_x}, margin={mg_min_x}"
    );

    // 4. Paragraph spacing: overrides bare author `p { margin: 0.6em 0 }` in fine mode.
    let mut gap = base.clone();
    gap.user_css = Some(
        "body { text-indent: 2em; line-height: 1.40; }\np { text-indent: 2em; margin-top: 0em; margin-bottom: 2.0em; }"
            .into(),
    );
    let (gap_buf, gap_words) = render(&gap);
    assert!(diff_count(&base_buf, &gap_buf) > 1000);
    let base_p2_y = base_words.iter().find(|w| w.text == "二").unwrap().rects[0].y;
    let gap_p2_y = gap_words.iter().find(|w| w.text == "二").unwrap().rects[0].y;
    assert!(
        gap_p2_y > base_p2_y + 30,
        "paragraph spacing must push 2nd paragraph down: base={base_p2_y}, gap={gap_p2_y}"
    );

    // 5. Line height: overrides bare author `body { line-height: 1.7 }` in fine mode.
    let mut lh = base.clone();
    lh.line_spacing_percent = 220;
    lh.user_css = Some(
        "body { text-indent: 2em; line-height: 2.20; }\np { text-indent: 2em; margin-top: 0em; margin-bottom: 0.6em; }"
            .into(),
    );
    let (lh_buf, lh_words) = render(&lh);
    assert!(diff_count(&base_buf, &lh_buf) > 1000);
    let lh_p2_y = lh_words.iter().find(|w| w.text == "二").unwrap().rects[0].y;
    assert!(
        lh_p2_y > base_p2_y + 20,
        "line height must push later lines down: base={base_p2_y}, lh={lh_p2_y}"
    );

    // 6. Text indent: changing indent to 0 shifts plain <p> left while preserving .poem centering.
    let mut ind = base.clone();
    ind.user_css = Some(
        "body { text-indent: 0em; line-height: 1.40; }\np { text-indent: 0em; margin-top: 0em; margin-bottom: 0.6em; }"
            .into(),
    );
    let (ind_buf, ind_words) = render(&ind);
    assert!(diff_count(&base_buf, &ind_buf) > 1000);
    let base_p1_start_x = base_words.iter().find(|w| w.text == "第").unwrap().rects[0].x;
    let ind_p1_start_x = ind_words.iter().find(|w| w.text == "第").unwrap().rects[0].x;
    assert!(
        ind_p1_start_x + 40 < base_p1_start_x,
        "text-indent 0em must shift first char left: base={base_p1_start_x}, ind={ind_p1_start_x}"
    );
    // `.poem` still keeps its publisher centered alignment.
    let poem_x = ind_words.iter().find(|w| w.text == "精").unwrap().rects[0].x;
    assert!(
        poem_x > 100,
        "publisher `.poem` centering must survive reader defaults, got x={poem_x}"
    );
}

#[test]
fn generic_serif_css_defers_to_reader_cjk_and_latin_fonts() {
    let temp = TempDir::new().unwrap();
    let html = r#"
        <html><head><style>
            body { font-family: serif; }
        </style></head><body>
            <p>Typography on e-ink panels and 中文正文测试世界.</p>
        </body></html>
    "#;
    let path = epub(temp.path(), "generic-serif.epub", &[(html, "")], &[]);

    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    fonts
        .register_font(
            include_bytes!("fixtures/SourceHanSerifCN-subset.otf").to_vec(),
            0,
            Some("Source Han Serif CN"),
        )
        .unwrap();
    fonts
        .register_font(
            include_bytes!("fixtures/ReaderBase.ttf").to_vec(),
            0,
            Some("ReaderBase"),
        )
        .unwrap();
    fonts
        .register_font(
            include_bytes!("fixtures/ReaderEmbedded.ttf").to_vec(),
            0,
            Some("AltLatin"),
        )
        .unwrap();
    fonts.set_cjk_family("Noto Sans SC");
    let eng_sans_cjk = MoyueEngine::new(Arc::new(fonts));

    let mut fonts_serif_cjk = FontRegistry::empty();
    fonts_serif_cjk
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    fonts_serif_cjk
        .register_font(
            include_bytes!("fixtures/SourceHanSerifCN-subset.otf").to_vec(),
            0,
            Some("Source Han Serif CN"),
        )
        .unwrap();
    fonts_serif_cjk
        .register_font(
            include_bytes!("fixtures/ReaderBase.ttf").to_vec(),
            0,
            Some("ReaderBase"),
        )
        .unwrap();
    fonts_serif_cjk
        .register_font(
            include_bytes!("fixtures/ReaderEmbedded.ttf").to_vec(),
            0,
            Some("AltLatin"),
        )
        .unwrap();
    fonts_serif_cjk.set_cjk_family("Source Han Serif CN");
    let eng_serif_cjk = MoyueEngine::new(Arc::new(fonts_serif_cjk));

    let size = (500, 400);
    let base = LayoutSettings {
        font_size_px: 34,
        font_face: "ReaderBase".into(),
        embedded_styles: true,
        embedded_fonts: true,
        fine_typesetting: true,
        ..LayoutSettings::default()
    };
    let mut doc_a = eng_sans_cjk.open_at(&path, size, &base, None).unwrap();
    let buf_a = gray(&mut doc_a, 0, size);

    // Switching CJK family must change pixels even when CSS sets `body { font-family: serif; }`.
    let mut doc_cjk = eng_serif_cjk.open_at(&path, size, &base, None).unwrap();
    let buf_cjk = gray(&mut doc_cjk, 0, size);
    let cjk_diff = buf_a
        .pixels()
        .iter()
        .zip(buf_cjk.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        cjk_diff > 500,
        "CJK font switch must take effect under generic serif CSS, diff={cjk_diff}"
    );

    // Switching Latin font_face must also change pixels under generic serif CSS.
    let mut alt_latin = base.clone();
    alt_latin.font_face = "AltLatin".into();
    let mut doc_latin = eng_sans_cjk.open_at(&path, size, &alt_latin, None).unwrap();
    let buf_latin = gray(&mut doc_latin, 0, size);
    let latin_diff = buf_a
        .pixels()
        .iter()
        .zip(buf_latin.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        latin_diff > 500,
        "Latin font switch must take effect under generic serif CSS, diff={latin_diff}"
    );
}

#[test]
fn script_conversion_transforms_text_without_breaking_layout() {
    let temp = TempDir::new().unwrap();
    let html = r#"<html><body><p>测试与万象，繁體轉換中文世界。</p></body></html>"#;
    let path = epub(temp.path(), "script-conv.epub", &[(html, "")], &[]);

    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    fonts.set_cjk_family("Noto Sans SC");
    let shared = Arc::new(fonts);

    let size = (500, 400);
    let settings = LayoutSettings {
        font_size_px: 34,
        font_face: "Noto Sans SC".into(),
        ..LayoutSettings::default()
    };

    let orig = MoyueEngine::new(Arc::clone(&shared))
        .open_at(&path, size, &settings, None)
        .unwrap();
    let trad = MoyueEngine::new(Arc::clone(&shared))
        .with_script_conversion(moyue_engine::ScriptConversion::ToTraditional)
        .open_at(&path, size, &settings, None)
        .unwrap();
    let simp = MoyueEngine::new(Arc::clone(&shared))
        .with_script_conversion(moyue_engine::ScriptConversion::ToSimplified)
        .open_at(&path, size, &settings, None)
        .unwrap();

    let orig_text: String = orig
        .page_words(0)
        .unwrap()
        .into_iter()
        .map(|w| w.text)
        .collect();
    let trad_text: String = trad
        .page_words(0)
        .unwrap()
        .into_iter()
        .map(|w| w.text)
        .collect();
    let simp_text: String = simp
        .page_words(0)
        .unwrap()
        .into_iter()
        .map(|w| w.text)
        .collect();

    assert!(orig_text.contains("测试与万"));
    assert!(
        trad_text.contains("測試與萬"),
        "expected ToTraditional to convert 测试与万 -> 測試與萬, got {trad_text}"
    );
    assert!(
        simp_text.contains("繁体转换"),
        "expected ToSimplified to convert 繁體轉換 -> 繁体转换, got {simp_text}"
    );
}

#[test]
fn full_line_underline_aligns_to_text_lines_without_striking_runs() {
    let temp = TempDir::new().unwrap();
    let html = r#"
        <html><head><style>
            h1 { font-size: 1.6em; margin: 0.4em 0 0.8em; }
            p { text-indent: 2em; margin: 0.5em 0; }
        </style></head><body>
            <h1>测试标题</h1>
            <p>中文正文测试世界，中文正文测试世界。</p>
        </body></html>
    "#;
    let path = epub(temp.path(), "underline-full.epub", &[(html, "")], &[]);

    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    fonts.set_cjk_family("Noto Sans SC");
    let eng = MoyueEngine::new(Arc::new(fonts));
    let size = (500, 600);
    let settings = LayoutSettings {
        font_size_px: 32,
        font_face: "Noto Sans SC".into(),
        ..LayoutSettings::default()
    };
    let mut doc = eng.open_at(&path, size, &settings, None).unwrap();

    let mut plain = GrayBuffer::new(size.0, size.1);
    doc.render_page_with_options(0, &mut plain, &moyue_engine::RenderOptions::default())
        .unwrap();
    let mut text_only = GrayBuffer::new(size.0, size.1);
    doc.render_page_with_options(
        0,
        &mut text_only,
        &moyue_engine::RenderOptions {
            underline: moyue_engine::Underline::Solid,
            underline_scope: moyue_engine::UnderlineScope::TextOnly,
            underline_gray: 120,
            ..moyue_engine::RenderOptions::default()
        },
    )
    .unwrap();
    let mut full_line = GrayBuffer::new(size.0, size.1);
    doc.render_page_with_options(
        0,
        &mut full_line,
        &moyue_engine::RenderOptions {
            underline: moyue_engine::Underline::Solid,
            underline_scope: moyue_engine::UnderlineScope::FullLine,
            underline_gray: 120,
            ..moyue_engine::RenderOptions::default()
        },
    )
    .unwrap();

    let text_diff = plain
        .pixels()
        .iter()
        .zip(text_only.pixels())
        .filter(|(a, b)| a != b)
        .count();
    let scope_diff = text_only
        .pixels()
        .iter()
        .zip(full_line.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(text_diff > 100, "TextOnly underline must draw ink");
    assert!(scope_diff > 100, "FullLine must extend beyond TextOnly");

    // Verify no FullLine-only rule cuts horizontally across the middle of the first paragraph's glyphs.
    let p_word = doc
        .page_words(0)
        .unwrap()
        .into_iter()
        .find(|w| w.text == "中")
        .unwrap();
    let mid_y = (p_word.rects[0].y + p_word.rects[0].height / 2) as usize;
    let w = size.0 as usize;
    let struck_px = (0..w)
        .filter(|&x| {
            let idx = mid_y * w + x;
            full_line.pixels()[idx] != text_only.pixels()[idx]
        })
        .count();
    assert_eq!(
        struck_px, 0,
        "FullLine underline must not strike through the middle of text glyphs at y={mid_y}"
    );
}

#[test]
fn fixed_layout_cbz_supports_fit_modes_autocrop_and_spread_halves() {
    let temp = TempDir::new().unwrap();
    let cbz_path = temp.path().join("fixed-test.cbz");

    let make_png = |w: u32, h: u32, paint: &dyn Fn(u32, u32) -> [u8; 3]| -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(x, y, image::Rgb(paint(x, y)));
            }
        }
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    };
    let page0 = make_png(300, 400, &|x, y| {
        if (90..210).contains(&x) && (100..300).contains(&y) {
            [40, 40, 40]
        } else {
            [255, 255, 255]
        }
    });
    let page1 = make_png(600, 400, &|x, y| {
        if x < 300 {
            if (y / 20) % 2 == 0 {
                [20, 20, 20]
            } else {
                [240, 240, 240]
            }
        } else if ((x / 20) + (y / 20)) % 2 == 0 {
            [90, 90, 90]
        } else {
            [230, 230, 230]
        }
    });

    {
        let file = std::fs::File::create(&cbz_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("001.png", opts).unwrap();
        std::io::Write::write_all(&mut zip, &page0).unwrap();
        zip.start_file("002.png", opts).unwrap();
        std::io::Write::write_all(&mut zip, &page1).unwrap();
        zip.finish().unwrap();
    }

    let engine = MoyueEngine::new(Arc::new(FontRegistry::empty()));
    let size = (400, 600);
    let mut doc = engine
        .open_at(&cbz_path, size, &LayoutSettings::default(), None)
        .unwrap();
    assert_eq!(doc.fixed_page_count(), 2);
    assert_eq!(doc.fixed_page_dims(0), Some((300.0, 400.0)));
    assert_eq!(doc.fixed_page_dims(1), Some((600.0, 400.0)));

    let mut buf_plain = GrayBuffer::new(size.0, size.1);
    let rect_plain = doc
        .render_fixed_page(
            0,
            moyue_engine::FixedSpreadHalf::Full,
            moyue_engine::FixedFitMode::FitPage,
            false,
            &mut buf_plain,
        )
        .unwrap();
    let mut buf_crop = GrayBuffer::new(size.0, size.1);
    let _rect_crop = doc
        .render_fixed_page(
            0,
            moyue_engine::FixedSpreadHalf::Full,
            moyue_engine::FixedFitMode::FitPage,
            true,
            &mut buf_crop,
        )
        .unwrap();
    let dark_plain = buf_plain.pixels().iter().filter(|&&p| p < 128).count();
    let dark_crop = buf_crop.pixels().iter().filter(|&&p| p < 128).count();
    assert!(rect_plain.width > 0 && rect_plain.height > 0);
    assert!(
        dark_crop > dark_plain * 2,
        "auto_crop must enlarge inner artwork: plain={dark_plain}, crop={dark_crop}"
    );

    let mut buf_left = GrayBuffer::new(size.0, size.1);
    let mut buf_right = GrayBuffer::new(size.0, size.1);
    doc.render_fixed_page(
        1,
        moyue_engine::FixedSpreadHalf::Left,
        moyue_engine::FixedFitMode::FitPage,
        false,
        &mut buf_left,
    )
    .unwrap();
    doc.render_fixed_page(
        1,
        moyue_engine::FixedSpreadHalf::Right,
        moyue_engine::FixedFitMode::FitPage,
        false,
        &mut buf_right,
    )
    .unwrap();
    let half_diff = buf_left
        .pixels()
        .iter()
        .zip(buf_right.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        half_diff > 10_000,
        "Left and Right spread halves must render distinct images, diff={half_diff}"
    );
}

// ---------------------------------------------------------------------------
// Black-and-white text mode: ink, not a post-raster snap.
// ---------------------------------------------------------------------------

/// The B&W mode must give pale text the same black ink as black text while
/// keeping the rasterizer's anti-aliasing coverage intact.
#[test]
fn force_bw_text_inks_gray_text_black_without_crushing_anti_aliasing() {
    let temp = TempDir::new().unwrap();
    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    let engine = MoyueEngine::new(Arc::new(fonts));
    let size = (480, 360);
    let settings = |force_bw: bool| LayoutSettings {
        font_face: "Noto Sans SC".into(),
        font_size_px: 46,
        line_spacing_percent: 150,
        dpi: 300,
        margins: Margins {
            left: 24,
            right: 24,
            top: 24,
            bottom: 24,
        },
        force_bw_text: force_bw,
        ..LayoutSettings::default()
    };
    let book = |label: &str, color: &str| {
        let html = format!(
            r#"<html><body><p style="color:{color};margin:0">中文正文测试世界</p></body></html>"#
        );
        epub(
            temp.path(),
            &format!("{label}.epub"),
            &[(html.as_str(), "")],
            &[],
        )
    };
    // The first page with ink, so the assertion does not depend on how
    // pagination spreads the single paragraph.
    let inked_page = |path: &Path, force_bw: bool| {
        let mut doc = engine
            .open_at(path, size, &settings(force_bw), None)
            .unwrap();
        for page in 0..doc.page_count() {
            let buffer = gray(&mut doc, page, size);
            if buffer.pixels().iter().any(|&pixel| pixel < 255) {
                return buffer;
            }
        }
        panic!("the paragraph rendered no ink on any page");
    };
    let gray_path = book("gray-text-aa", "#777777");
    let black_path = book("black-text-aa", "#000000");

    let gray_bw = inked_page(&gray_path, true);
    let black_bw = inked_page(&black_path, true);
    assert_eq!(
        gray_bw.pixels(),
        black_bw.pixels(),
        "force_bw_text=true must ink #777777 text exactly like #000000 text"
    );
    assert_eq!(
        gray_bw.pixels().iter().min(),
        Some(&0),
        "gray text cores must reach pure black"
    );
    let intermediate = gray_bw
        .pixels()
        .iter()
        .filter(|&&pixel| (1..=254).contains(&pixel))
        .count();
    assert!(
        intermediate > 100,
        "glyph edges must keep intermediate anti-aliasing grays, got {intermediate}"
    );

    // Without the mode the same text stays light: the pixel difference is the
    // ink change above, not a global contrast curve.
    let gray_normal = inked_page(&gray_path, false);
    assert!(
        *gray_normal.pixels().iter().min().unwrap() > 100,
        "without force_bw_text the gray text must stay light, min pixel={:?}",
        gray_normal.pixels().iter().min()
    );
}

/// Coloured border strokes are ink too: the B&W mode draws them black, and
/// their edges keep the coverage ramp.
#[test]
fn force_bw_text_inks_colored_borders_black_without_crushing_edges() {
    let temp = TempDir::new().unwrap();
    let html = r#"<html><body><div style="margin:0;height:40px;border:4px solid #777777;border-radius:12px"></div></body></html>"#;
    let path = epub(temp.path(), "border-bw.epub", &[(html, "")], &[]);
    let engine = engine();
    let size = (240, 200);
    let border_settings = |force_bw: bool| LayoutSettings {
        font_face: "ReaderBase".into(),
        font_size_px: 22,
        force_bw_text: force_bw,
        ..settings()
    };
    let render = |force_bw: bool| {
        let mut doc = engine
            .open_at(&path, size, &border_settings(force_bw), None)
            .unwrap();
        gray(&mut doc, 0, size)
    };
    let normal = render(false);
    let enhanced = render(true);
    let normal_min = *normal.pixels().iter().min().unwrap();
    assert!(
        (1..=200).contains(&normal_min),
        "the #777777 border must stay mid-gray without the mode, min={normal_min}"
    );
    assert_eq!(
        enhanced.pixels().iter().min(),
        Some(&0),
        "the coloured border stroke must be inked black"
    );
    assert!(
        enhanced
            .pixels()
            .iter()
            .any(|&pixel| (1..=254).contains(&pixel)),
        "the border edge must keep its anti-aliasing coverage"
    );
}

#[test]
fn k8_and_pw4_bw_text_ink_density_and_aa() {
    let temp = TempDir::new().unwrap();
    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/SourceHanSerifCN-subset.otf").to_vec(),
            0,
            Some("Source Han Serif CN"),
        )
        .unwrap();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    let engine = MoyueEngine::new(Arc::new(fonts));
    let html = r#"<html><body>
        <p style="color:#000000;margin:0">中文正文，测试世界。中文正文，测试世界。中文正文，测试世界。</p>
        <p style="color:#000000;margin:0">中文正文，测试世界。中文正文，测试世界。中文正文，测试世界。</p>
    </body></html>"#;
    let path = epub(temp.path(), "k8-pw4-density.epub", &[(html, "")], &[]);

    let measure = |buf: &GrayBuffer| -> (f32, f32, f32, f32, usize) {
        let mut inked = 0usize;
        let mut pure_black = 0usize;
        let mut deep_black = 0usize;
        let mut intermediate = 0usize;
        let mut sum = 0u64;
        for &p in buf.pixels() {
            if p < 255 {
                inked += 1;
                sum += u64::from(p);
                if p == 0 {
                    pure_black += 1;
                } else {
                    intermediate += 1;
                }
                if p <= 64 {
                    deep_black += 1;
                }
            }
        }
        assert!(inked > 200, "expected rendered ink pixels, got {inked}");
        (
            pure_black as f32 / inked as f32,
            deep_black as f32 / inked as f32,
            intermediate as f32 / inked as f32,
            sum as f32 / inked as f32,
            inked,
        )
    };

    // Kindle 8 (600x800, 167 PPI) at 10pt (23px) and 9pt (21px) with both thin serif and sans.
    for (font_name, font_size_px) in [
        ("Source Han Serif CN", 23),
        ("Source Han Serif CN", 21),
        ("Noto Sans SC", 23),
    ] {
        let base = LayoutSettings {
            font_face: font_name.into(),
            font_size_px,
            line_spacing_percent: 160,
            dpi: 167,
            margins: Margins {
                left: 33,
                right: 33,
                top: 36,
                bottom: 36,
            },
            force_bw_text: false,
            ..LayoutSettings::default()
        };
        let bw = LayoutSettings {
            force_bw_text: true,
            ..base.clone()
        };
        let mut normal_doc = engine.open_at(&path, (600, 800), &base, None).unwrap();
        let normal_buf = gray(&mut normal_doc, 0, (600, 800));
        let (norm_black, _, _, norm_avg, _) = measure(&normal_buf);

        let mut bw_doc = engine.open_at(&path, (600, 800), &bw, None).unwrap();
        let bw_buf = gray(&mut bw_doc, 0, (600, 800));
        let (bw_black, bw_deep, bw_aa, bw_avg, _) = measure(&bw_buf);

        assert!(
            bw_black >= 0.65,
            "K8 {font_name} {font_size_px}px: expected pure black ratio >= 0.65, got {:.3} (normal={:.3})",
            bw_black,
            norm_black
        );
        assert!(
            bw_deep >= 0.75,
            "K8 {font_name} {font_size_px}px: expected deep black ratio >= 0.75, got {:.3}",
            bw_deep
        );
        assert!(
            bw_avg <= 55.0 && bw_avg < norm_avg,
            "K8 {font_name} {font_size_px}px: expected avg ink gray <= 55 and darker than normal ({:.1}), got {:.1}",
            norm_avg,
            bw_avg
        );
        assert!(
            bw_aa >= 0.10,
            "K8 {font_name} {font_size_px}px: expected AA intermediate gray ratio >= 0.10, got {:.3}",
            bw_aa
        );
    }

    // PW4 (1072x1448, 300 PPI) at 10pt (42px): keeps smooth anti-aliasing and crisp cores.
    let pw4 = LayoutSettings {
        font_face: "Source Han Serif CN".into(),
        font_size_px: 42,
        line_spacing_percent: 160,
        dpi: 300,
        margins: Margins {
            left: 60,
            right: 60,
            top: 64,
            bottom: 64,
        },
        force_bw_text: true,
        ..LayoutSettings::default()
    };
    let mut pw4_doc = engine.open_at(&path, (1072, 1448), &pw4, None).unwrap();
    let pw4_buf = gray(&mut pw4_doc, 0, (1072, 1448));
    let (pw4_black, _, pw4_aa, _, _) = measure(&pw4_buf);
    assert!(
        pw4_black >= 0.35,
        "PW4 42px: expected pure black ratio >= 0.35, got {:.3}",
        pw4_black
    );
    assert!(
        pw4_aa >= 0.15,
        "PW4 42px: expected AA intermediate gray ratio >= 0.15, got {:.3}",
        pw4_aa
    );
}

#[test]
fn k8_force_bw_text_whitens_tinted_callout_background_and_preserves_images() {
    let temp = TempDir::new().unwrap();
    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/SourceHanSerifCN-subset.otf").to_vec(),
            0,
            Some("Source Han Serif CN"),
        )
        .unwrap();
    let engine = MoyueEngine::new(Arc::new(fonts));
    let photo = png(120, 80, 150);
    let html = r#"<html><body>
        <div style="background-color:#EAEAEA;height:60px;margin-bottom:12px"></div>
        <div style="background-color:#EAEAEA;padding:12px;margin-bottom:16px">
            <p style="color:#444444;margin:0">中文正文，测试世界。</p>
        </div>
        <p style="margin:0"><img src="photo.png" width="120" height="80"/></p>
    </body></html>"#;
    let path = epub(
        temp.path(),
        "k8-callout-bleach.epub",
        &[(html, "")],
        &[("photo.png", photo.as_slice())],
    );
    let base = LayoutSettings {
        font_face: "Source Han Serif CN".into(),
        font_size_px: 23,
        line_spacing_percent: 160,
        dpi: 167,
        margins: Margins {
            left: 33,
            right: 33,
            top: 36,
            bottom: 36,
        },
        force_bw_text: false,
        ..LayoutSettings::default()
    };
    let bw = LayoutSettings {
        force_bw_text: true,
        ..base.clone()
    };

    let mut normal_doc = engine.open_at(&path, (600, 800), &base, None).unwrap();
    let normal_buf = gray(&mut normal_doc, 0, (600, 800));
    let callout_band = |buf: &GrayBuffer| {
        let mut count = 0usize;
        for y in 40..90usize {
            let row = &buf.pixels()[y * 600..(y + 1) * 600];
            count += row[40..560].iter().filter(|&&p| p == 234).count();
        }
        count
    };
    let normal_tint_px = callout_band(&normal_buf);
    assert!(
        normal_tint_px > 20_000,
        "without force_bw_text, #EAEAEA (234) callout pixels must be present, got {normal_tint_px}"
    );

    let mut bw_doc = engine.open_at(&path, (600, 800), &bw, None).unwrap();
    let bw_buf = gray(&mut bw_doc, 0, (600, 800));
    let bw_tint_px = callout_band(&bw_buf);
    assert_eq!(
        bw_tint_px, 0,
        "force_bw_text=true must bleach #EAEAEA (234) callout background to 0 dirty gray pixels"
    );
    assert_eq!(
        bw_buf.pixels().iter().min(),
        Some(&0),
        "callout text must reach pure black (0) under force_bw_text=true"
    );
    let preserved_photo_px = bw_buf.pixels().iter().filter(|&&p| p == 150).count();
    assert!(
        preserved_photo_px > 1_000,
        "embedded mid-gray image (150) must not be crushed under force_bw_text=true, got {preserved_photo_px}"
    );
}

#[test]
fn fine_typesetting_preserves_cn_classes_and_duokan_aliases() {
    let temp = TempDir::new().unwrap();
    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(
            include_bytes!("fixtures/NotoSansSC-subset.otf").to_vec(),
            0,
            Some("Noto Sans SC"),
        )
        .unwrap();
    fonts
        .register_font(
            include_bytes!("fixtures/SourceHanSerifCN-subset.otf").to_vec(),
            0,
            Some("Kaiti SC"),
        )
        .unwrap();
    fonts.set_cjk_family("Noto Sans SC");
    let engine = MoyueEngine::new(Arc::new(fonts)).with_reader_css_defaults();

    let css = r#"
        body { font-family: "SimSun", serif; font-size: 16px; line-height: 1.5; }
        p.bt { font-size: 20px; margin-top: 1.5em; text-indent: 0; }
        p.noindent { text-indent: 0; }
        p.calibre2 { text-indent: 0; }
        p.scene { margin-top: 2em; text-indent: 0; }
        p.kt { font-family: "DK-KAITI", "Kaiti SC", serif; text-indent: 0; }
        p.zw { text-indent: 2em; margin-top: 0.2em; margin-bottom: 0.5em; line-height: 1.5; }
    "#;
    let html = r#"<html><head><link rel="stylesheet" href="book.css"/></head><body>
        <p class="bt">Body</p>
        <p class="noindent">中文</p>
        <p class="calibre2">测试</p>
        <p class="scene">世界</p>
        <div class="content-box"><p>正文</p></div>
        <p class="zw">testing</p>
    </body></html>"#;
    let path = epub(
        temp.path(),
        "cn-fine-classes.epub",
        &[(html, "")],
        &[("book.css", css.as_bytes())],
    );

    let user_css = "body {\n    line-height: 1.60;\n    page-break-before: always;\n}\np {\n    text-indent: 2em;\n    line-height: 1.60;\n    margin-top: 0em;\n    margin-bottom: 0.6em;\n}";
    let layout = LayoutSettings {
        font_face: "Noto Sans SC".into(),
        font_size_px: 23,
        line_spacing_percent: 160,
        dpi: 167,
        margins: Margins {
            left: 33,
            right: 33,
            top: 36,
            bottom: 36,
        },
        fine_typesetting: true,
        embedded_styles: true,
        embedded_fonts: true,
        user_css: Some(user_css.to_owned()),
        ..LayoutSettings::default()
    };

    let doc = engine.open_at(&path, (600, 800), &layout, None).unwrap();
    let words = doc.page_words(0).unwrap();
    let find_rect = |needle: &str| {
        words
            .iter()
            .find(|w| w.text.contains(needle))
            .and_then(|w| w.rects.first().copied())
            .unwrap_or_else(|| panic!("missing word containing {needle:?} in {words:?}"))
    };

    let bt = find_rect("Body");
    let noindent = find_rect("中");
    let calibre2 = find_rect("测");
    let scene = find_rect("世");
    let content_box = find_rect("正");
    let zw = find_rect("testing");

    // 1) p.bt preserves explicit 20px font-size at 167 DPI (~35px > 23px body).
    assert!(
        bt.height as f32 >= 30.0 && bt.height > zw.height + 6,
        "p.bt font-size:20px at 167 DPI must render taller than body: bt={bt:?}, zw={zw:?}"
    );
    // 2) p.noindent, p.calibre2, p.scene are NOT forced to 2em indent (x ≈ 33, not 79).
    assert!(
        (noindent.x - 33).abs() <= 4,
        "p.noindent must stay at margin_left=33, got x={}",
        noindent.x
    );
    assert!(
        (calibre2.x - 33).abs() <= 4,
        "p.calibre2 with explicit text-indent:0 must stay at margin_left=33, got x={}",
        calibre2.x
    );
    assert!(
        (scene.x - 33).abs() <= 4,
        "p.scene must stay at margin_left=33, got x={}",
        scene.x
    );
    // 3) p.scene preserves its 2em (46px) margin-top gap above it.
    let normal_gap = calibre2.y - noindent.y;
    let scene_gap = scene.y - calibre2.y;
    assert!(
        scene_gap >= normal_gap + 30,
        "p.scene must preserve margin-top:2em gap: normal_gap={normal_gap}, scene_gap={scene_gap}"
    );
    // 4) <div class="content-box"><p> is NOT falsely matched by "box", so it receives 2em indent.
    assert!(
        content_box.x >= 33 + 40,
        "<div class=\"content-box\"><p> must receive user 2em indent (~79), got x={}",
        content_box.x
    );
    // 5) p.zw still receives user 2em indent.
    assert!(
        zw.x >= 33 + 40,
        "p.zw must still receive user 2em indent (~79), got x={}",
        zw.x
    );

    // 6) DK-KAITI alias on p.kt genuinely switches rendered glyph pixels vs plain body font.
    let body_html = r#"<html><head><link rel="stylesheet" href="book.css"/></head><body><p class="noindent">中文正文，测试世界。</p></body></html>"#;
    let kt_html = r#"<html><head><link rel="stylesheet" href="book.css"/></head><body><p class="kt">中文正文，测试世界。</p></body></html>"#;
    let body_path = epub(
        temp.path(),
        "cn-dk-body.epub",
        &[(body_html, "")],
        &[("book.css", css.as_bytes())],
    );
    let kt_path = epub(
        temp.path(),
        "cn-dk-kaiti.epub",
        &[(kt_html, "")],
        &[("book.css", css.as_bytes())],
    );
    let mut body_doc = engine
        .open_at(&body_path, (600, 800), &layout, None)
        .unwrap();
    let mut kt_doc = engine.open_at(&kt_path, (600, 800), &layout, None).unwrap();
    let body_buf = gray(&mut body_doc, 0, (600, 800));
    let kt_buf = gray(&mut kt_doc, 0, (600, 800));
    assert_ne!(
        body_buf.pixels(),
        kt_buf.pixels(),
        "p.kt with font-family: \"DK-KAITI\" must switch rendered glyph pixels via Kaiti SC alias"
    );
}

#[test]
fn fine_typesetting_illustrations_never_clip_and_preserve_aspect_ratio() {
    let temp = TempDir::new().unwrap();
    let engine = engine();
    let mut layout = settings();
    layout.fine_typesetting = true;
    layout.embedded_styles = true;
    layout.margins = Margins {
        left: 40,
        right: 40,
        top: 40,
        bottom: 40,
    };
    layout.user_css = Some("p { text-indent: 2em; }".into());

    let wide = png(400, 200, 32);
    let tall = png(300, 1200, 48);

    // Helper: bounding box of dark pixels (< 200) in a GrayBuffer.
    let dark_bounds = |buf: &GrayBuffer| -> Option<(u32, u32, u32, u32)> {
        let (w, h) = (buf.width(), buf.height());
        let px = buf.pixels();
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0u32, 0u32);
        for y in 0..h {
            for x in 0..w {
                if px[(y * w + x) as usize] < 200 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        (min_x <= max_x && min_y <= max_y).then_some((min_x, min_y, max_x, max_y))
    };

    // 1) Inline <img> inside 2em-indented <p> must not shift past right margin.
    let p_img_html =
        r#"<html><body><p><img src="wide.png" width="1200" height="600"/></p></body></html>"#;
    let p_img_path = epub(
        temp.path(),
        "fine-img-p.epub",
        &[(p_img_html, "")],
        &[("wide.png", &wide)],
    );
    let mut doc = engine
        .open_at(&p_img_path, (480, 640), &layout, None)
        .unwrap();
    let buf = gray(&mut doc, 0, (480, 640));
    let (x0, y0, x1, y1) = dark_bounds(&buf).expect("inline p image should paint dark pixels");
    assert!(
        x0 >= 38 && x1 <= 442,
        "inline image clipped horizontally: x={x0}..={x1}"
    );
    assert!(
        y0 >= 38 && y1 <= 602,
        "inline image clipped vertically: y={y0}..={y1}"
    );
    let painted_w = (x1 - x0 + 1) as f32;
    let painted_h = (y1 - y0 + 1) as f32;
    let ratio = painted_w / painted_h;
    assert!(
        (ratio - 2.0).abs() < 0.15,
        "inline image aspect ratio distorted: {painted_w}x{painted_h} (ratio={ratio})"
    );

    // 2) CSS width:100%; height:auto overrides conflicting HTML height="800" attribute.
    let auto_h_html = r#"<html><body><div style="padding:0 20px"><img src="wide.png" width="800" height="800" style="width:100%;height:auto;"/></div></body></html>"#;
    let auto_h_path = epub(
        temp.path(),
        "fine-img-auto-h.epub",
        &[(auto_h_html, "")],
        &[("wide.png", &wide)],
    );
    let mut doc = engine
        .open_at(&auto_h_path, (480, 640), &layout, None)
        .unwrap();
    let buf = gray(&mut doc, 0, (480, 640));
    let (x0, y0, x1, y1) = dark_bounds(&buf).expect("auto-height image should paint");
    assert!(
        x0 >= 58 && x1 <= 422,
        "padded div image overflowed: x={x0}..={x1}"
    );
    let ratio = (x1 - x0 + 1) as f32 / (y1 - y0 + 1) as f32;
    assert!(
        (ratio - 2.0).abs() < 0.15,
        "CSS height:auto failed to override HTML height=800: ratio={ratio}"
    );

    // 3) Tall image with top/bottom margins must not clip past bottom margin.
    let tall_html =
        r#"<html><body><img src="tall.png" style="display:block;margin:40px 0;"/></body></html>"#;
    let tall_path = epub(
        temp.path(),
        "fine-img-tall.epub",
        &[(tall_html, "")],
        &[("tall.png", &tall)],
    );
    let mut doc = engine
        .open_at(&tall_path, (480, 640), &layout, None)
        .unwrap();
    let buf = gray(&mut doc, 0, (480, 640));
    let (_x0, y0, _x1, y1) = dark_bounds(&buf).expect("tall image should paint");
    assert!(
        y0 >= 75 && y1 <= 565,
        "tall block image with margin clipped vertically: y={y0}..={y1}"
    );

    // 4) Nested <svg><g><image/></g></svg> renders its bitmap.
    let svg_html = r#"<html><body><svg viewBox="0 0 400 200"><g><image href="wide.png" width="400" height="200"/></g></svg></body></html>"#;
    let svg_path = epub(
        temp.path(),
        "fine-img-svg-g.epub",
        &[(svg_html, "")],
        &[("wide.png", &wide)],
    );
    let mut doc = engine
        .open_at(&svg_path, (480, 640), &layout, None)
        .unwrap();
    let buf = gray(&mut doc, 0, (480, 640));
    assert!(
        dark_bounds(&buf).is_some(),
        "nested <svg><g><image/></g></svg> should render dark pixels"
    );

    // 5) duokan-image-single wrapping <a href="..."><img/></a> promotes to centered block image with link.
    let single_link_html = r#"<html><body><div class="duokan-image-single"><a href="chapter2.xhtml"><img src="wide.png" width="200" height="100"/></a></div></body></html>"#;
    let single_link_path = epub(
        temp.path(),
        "fine-img-single-a.epub",
        &[
            (single_link_html, ""),
            ("<html><body><p>Target</p></body></html>", ""),
        ],
        &[("wide.png", &wide)],
    );
    let mut doc = engine
        .open_at(&single_link_path, (480, 640), &layout, None)
        .unwrap();
    let buf = gray(&mut doc, 0, (480, 640));
    let (x0, _y0, x1, _y1) = dark_bounds(&buf).expect("single wrapped link image should paint");
    let center_x = (x0 + x1) as f32 / 2.0;
    assert!(
        (center_x - 240.0).abs() <= 10.0,
        "duokan-image-single <a><img></a> should be centered, got x={x0}..={x1}"
    );
    let links = doc.page_links(0).unwrap();
    assert!(
        links.iter().any(|l| l.href == "chapter2.xhtml"),
        "promoted duokan-image-single <a><img></a> should preserve link hit target"
    );
}

#[test]
fn tables_support_colspan_rowspan_column_widths_headers_and_pagination() {
    let temp = TempDir::new().unwrap();
    let engine = engine();
    let mut layout = settings();
    layout.fine_typesetting = true;
    layout.embedded_styles = true;
    layout.margins = Margins {
        left: 30,
        right: 30,
        top: 30,
        bottom: 30,
    };

    // 1) Table with caption, colgroup widths, thead/tfoot/tbody ordering, colspan, rowspan, and border="1".
    let table_html = r#"<html><body>
        <table border="1" style="width:100%;border-collapse:collapse;">
            <caption>TableCaption</caption>
            <colgroup><col style="width:25%"/><col style="width:75%"/></colgroup>
            <thead><tr><th colspan="2">SpanHeader</th></tr></thead>
            <tfoot><tr><td>FootLeft</td><td>FootRight</td></tr></tfoot>
            <tbody>
                <tr><td rowspan="2">RowSpanCell</td><td>TopRightCell</td></tr>
                <tr><td>BottomRightCell</td></tr>
            </tbody>
        </table>
    </body></html>"#;
    let table_path = epub(temp.path(), "table-full.epub", &[(table_html, "")], &[]);
    let doc = engine
        .open_at(&table_path, (480, 640), &layout, None)
        .unwrap();
    let words = doc.page_words(0).unwrap();
    let rect_of = |needle: &str| {
        words
            .iter()
            .find(|w| w.text.contains(needle))
            .unwrap_or_else(|| panic!("missing word hit box for {needle}"))
            .rects[0]
    };

    let cap = rect_of("TableCaption");
    let hdr = rect_of("SpanHeader");
    let rspan = rect_of("RowSpanCell");
    let top_r = rect_of("TopRightCell");
    let bot_r = rect_of("BottomRightCell");
    let foot_l = rect_of("FootLeft");
    let foot_r = rect_of("FootRight");

    // Caption -> thead -> tbody -> tfoot vertical ordering.
    assert!(cap.y < hdr.y, "caption must appear above thead");
    assert!(hdr.y < top_r.y, "thead must appear above tbody");
    assert!(top_r.y < bot_r.y, "row 1 must appear below row 0");
    assert!(bot_r.y < foot_l.y, "tfoot must render after tbody");
    assert_eq!(foot_l.y, foot_r.y, "tfoot cells must align on the same row");

    // Rowspan geometry: both right-column cells sit to the right of the rowspan cell.
    assert!(
        top_r.x > rspan.x + 20 && bot_r.x > rspan.x + 20,
        "cells beside rowspan must shift into column 1: rspan.x={}, top_r.x={}, bot_r.x={}",
        rspan.x,
        top_r.x,
        bot_r.x
    );
    assert!(
        (top_r.x - bot_r.x).abs() <= 4 && (top_r.x - foot_r.x).abs() <= 4,
        "column 1 cells must align vertically: top_r.x={}, bot_r.x={}, foot_r.x={}",
        top_r.x,
        bot_r.x,
        foot_r.x
    );
    // Colgroup 25% / 75% width split on 420px inner width -> column 1 starts around 30 + 105 = 135.
    assert!(
        top_r.x >= 120 && top_r.x <= 165,
        "colgroup 25%/75% width split not applied: col1 x={}",
        top_r.x
    );

    // 2) Multi-page table repeats <thead> on continuation pages.
    let mut rows = String::new();
    for i in 1..=18 {
        rows.push_str(&format!(
            "<tr><td>Item{i:02}</td><td>Description text for row {i:02}</td></tr>"
        ));
    }
    let multi_html = format!(
        r#"<html><body><table border="1" style="width:100%;border-collapse:collapse;">
            <thead><tr><th>RepeatHdrA</th><th>RepeatHdrB</th></tr></thead>
            <tbody>{rows}</tbody>
        </table></body></html>"#
    );
    let multi_path = epub(
        temp.path(),
        "table-multipage.epub",
        &[(&multi_html, "")],
        &[],
    );
    let doc = engine
        .open_at(&multi_path, (480, 360), &layout, None)
        .unwrap();
    let total_pages = doc.page_count();
    assert!(
        total_pages >= 2,
        "18-row table on 360px viewport should span multiple pages, got {total_pages}"
    );
    let page0_words = doc.page_words(0).unwrap();
    let page1_words = doc.page_words(1).unwrap();
    assert!(
        page0_words.iter().any(|w| w.text.contains("RepeatHdrA")),
        "page 0 should contain thead"
    );
    assert!(
        page1_words.iter().any(|w| w.text.contains("RepeatHdrA")),
        "continuation page 1 should repeat thead"
    );
}

#[test]
fn table_cell_paragraph_ignores_user_css_indent_and_ua_margins() {
    let temp = TempDir::new().unwrap();
    let engine = engine();
    let mut layout = settings();
    layout.fine_typesetting = true;
    layout.embedded_styles = true;
    layout.user_css = Some("p { text-indent: 2em; }".into());
    layout.margins = Margins {
        left: 30,
        right: 30,
        top: 30,
        bottom: 30,
    };

    let html = r#"<html><body>
        <table border="1" style="width:100%;border-collapse:collapse;">
            <tr><td>BareCellText</td></tr>
            <tr><td><p>ParaCellText</p></td></tr>
        </table>
    </body></html>"#;
    let path = epub(temp.path(), "table-p-indent.epub", &[(html, "")], &[]);
    let doc = engine.open_at(&path, (480, 640), &layout, None).unwrap();
    let words = doc.page_words(0).unwrap();
    let bare = words
        .iter()
        .find(|w| w.text.contains("BareCellText"))
        .expect("missing BareCellText")
        .rects[0];
    let para = words
        .iter()
        .find(|w| w.text.contains("ParaCellText"))
        .expect("missing ParaCellText")
        .rects[0];

    assert!(
        (para.x - bare.x).abs() <= 2,
        "<p> inside <td> should not inherit user_css text-indent: bare.x={}, para.x={}",
        bare.x,
        para.x
    );
}

#[test]
fn table_overlapping_rowspan_and_colspan_avoids_collision() {
    let temp = TempDir::new().unwrap();
    let engine = engine();
    let mut layout = settings();
    layout.fine_typesetting = true;
    layout.embedded_styles = true;
    layout.margins = Margins {
        left: 30,
        right: 30,
        top: 30,
        bottom: 30,
    };

    let html = r#"<html><body>
        <table border="1" style="width:100%;border-collapse:collapse;">
            <tr><td>CellA</td><td rowspan="2">CellB</td></tr>
            <tr><td colspan="2">CellC</td></tr>
        </table>
    </body></html>"#;
    let path = epub(temp.path(), "table-overlap.epub", &[(html, "")], &[]);
    let doc = engine.open_at(&path, (480, 640), &layout, None).unwrap();
    let words = doc.page_words(0).unwrap();
    let rect_of = |needle: &str| {
        words
            .iter()
            .find(|w| w.text.contains(needle))
            .unwrap_or_else(|| panic!("missing {needle}"))
            .rects[0]
    };
    let a = rect_of("CellA");
    let b = rect_of("CellB");
    let c = rect_of("CellC");

    assert!(
        b.x > a.x + 10,
        "CellB should be to the right of CellA: a.x={}, b.x={}",
        a.x,
        b.x
    );
    assert!(
        c.x >= b.x + b.width,
        "CellC (colspan=2) should be placed after occupied CellB without overlapping: b={b:?}, c={c:?}"
    );
}

#[test]
fn table_nested_inside_cell_keeps_sibling_within_right_margin() {
    let temp = TempDir::new().unwrap();
    let engine = engine();
    let mut layout = settings();
    layout.fine_typesetting = true;
    layout.embedded_styles = true;
    layout.margins = Margins {
        left: 30,
        right: 30,
        top: 30,
        bottom: 30,
    };

    let html = r#"<html><body>
        <table border="1" style="width:100%;border-collapse:collapse;">
            <tr>
                <td>
                    <table border="1">
                        <tr><td>InnerAlphaLongText</td><td>InnerBetaLongText</td></tr>
                        <tr><td>InnerGammaLongText</td><td>InnerDeltaLongText</td></tr>
                    </table>
                </td>
                <td>OuterRight</td>
            </tr>
        </table>
    </body></html>"#;
    let path = epub(temp.path(), "table-nested.epub", &[(html, "")], &[]);
    let doc = engine.open_at(&path, (480, 640), &layout, None).unwrap();
    let words = doc.page_words(0).unwrap();
    let right_cell = words
        .iter()
        .find(|w| w.text.contains("OuterRight"))
        .expect("missing OuterRight")
        .rects[0];
    let right_edge = right_cell.x + right_cell.width;
    assert!(
        right_edge <= 480 - 30,
        "OuterRight should stay within right margin (450), got rect={right_cell:?} (right={right_edge})"
    );
}

#[test]
fn table_oversized_single_row_paginates_without_border_overflow() {
    let temp = TempDir::new().unwrap();
    let engine = engine();
    let mut layout = settings();
    layout.fine_typesetting = true;
    layout.embedded_styles = true;
    layout.margins = Margins {
        left: 30,
        right: 30,
        top: 30,
        bottom: 30,
    };

    let mut paras = String::new();
    for i in 1..=25 {
        paras.push_str(&format!(
            "<p>OversizedRowParagraph {i:02} with enough text to span across multiple lines.</p>"
        ));
    }
    let html = format!(
        r#"<html><body>
            <table border="1" style="width:100%;border-collapse:collapse;">
                <tr><td>{paras}</td></tr>
            </table>
        </body></html>"#
    );
    let path = epub(temp.path(), "table-oversized-row.epub", &[(&html, "")], &[]);
    let mut doc = engine.open_at(&path, (480, 360), &layout, None).unwrap();
    assert!(
        doc.page_count() >= 2,
        "oversized single-row cell should span multiple pages, got {}",
        doc.page_count()
    );
    let page0_words = doc.page_words(0).unwrap();
    assert!(
        page0_words
            .iter()
            .any(|w| w.text.contains("OversizedRowParagraph")),
        "page 0 should not be a blank orphan page"
    );

    let mut buf = GrayBuffer::new(480, 360);
    doc.render_page(0, &mut buf).unwrap();
    let max_dark_y = (0..buf.height())
        .rev()
        .find(|&y| {
            let row_start = (y * buf.width()) as usize;
            let row_end = row_start + buf.width() as usize;
            buf.pixels()[row_start..row_end].iter().any(|&p| p < 200)
        })
        .expect("page 0 should have painted content");
    assert!(
        max_dark_y <= 360 - 30 + 2,
        "page 0 cell border/content should not overflow column.bottom (330), got y1={max_dark_y}"
    );
}
