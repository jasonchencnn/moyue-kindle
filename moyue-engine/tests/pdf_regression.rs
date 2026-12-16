use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use moyue_engine::{
    Engine, FontRegistry, LayoutSettings, Margins, MoyueEngine, PdfFactory, RustPdfFactory,
};
use tempfile::TempDir;

const BASE_FONT: &[u8] = include_bytes!("fixtures/ReaderBase.ttf");

fn write_pdf(path: &Path, objects: &[String]) {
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

fn stream_object(content: &str) -> String {
    format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    )
}

fn page_pdf(path: &Path, content: &str, resources: &str) {
    write_pdf(
        path,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources {resources} /Contents 4 0 R >>"
            ),
            stream_object(content),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .into(),
        ],
    );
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

#[test]
fn tm_td_and_td_operator_lines_are_separated() {
    let temp = TempDir::new().unwrap();
    let tm = temp.path().join("tm-lines.pdf");
    page_pdf(
        &tm,
        "BT /F1 12 Tf\n\
         1 0 0 1 60 780 Tm (First line) Tj\n\
         1 0 0 1 60 764 Tm (Second line) Tj\n\
         1 0 0 1 60 748 Tm (Third line) Tj\n\
         ET\n",
        "<< /Font << /F1 5 0 R >> >>",
    );
    let provider = RustPdfFactory.open(&tm).unwrap();
    assert_eq!(
        provider.page_text(0).unwrap(),
        "First line\nSecond line\nThird line\n"
    );

    let td = temp.path().join("td-lines.pdf");
    page_pdf(
        &td,
        "BT /F1 12 Tf 60 780 Td (Td line one) Tj 0 -16 Td (Td line two) Tj 0 -16 TD (TD line three) Tj ET",
        "<< /Font << /F1 5 0 R >> >>",
    );
    let provider = RustPdfFactory.open(&td).unwrap();
    assert_eq!(
        provider.page_text(0).unwrap(),
        "Td line one\nTd line two\nTD line three\n"
    );
}

#[test]
fn tj_kerning_keeps_words_whole_and_word_gaps_add_spaces() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("tj-spacing.pdf");
    page_pdf(
        &path,
        "BT /F1 12 Tf 60 780 Td \
         [(Hel) -20 (lo) -250 (World)] TJ \
         0 -16 Td [(f) 120 (i) -300 (ne)] TJ \
         0 -16 Td [(Hello)] TJ \
         0 -16 Td [(,)] TJ ET",
        "<< /Font << /F1 5 0 R >> >>",
    );
    let provider = RustPdfFactory.open(&path).unwrap();
    let text = provider.page_text(0).unwrap();
    assert_eq!(text, "Hello World\nfine\nHello,\n");
    assert!(!text.contains("fi ne"));
    assert!(!text.contains("Hello ,"));
    assert!(!text.contains(" ,"));
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(normalized, "Hello World fine Hello,");
}

#[test]
fn form_xobject_text_is_extracted_and_recursive_forms_are_bounded() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("form.pdf");
    write_pdf(
        &path,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] \
             /Resources << /XObject << /Fm0 5 0 R >> >> /Contents 4 0 R >>"
                .into(),
            stream_object("q 1 0 0 1 0 0 cm /Fm0 Do Q"),
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 595 842] \
                 /Resources << /Font << /F1 6 0 R >> >> /Length {} >>\nstream\n{}\nendstream",
                "BT /F1 12 Tf 60 780 Td (Text inside Form XObject is visible) Tj ET".len(),
                "BT /F1 12 Tf 60 780 Td (Text inside Form XObject is visible) Tj ET"
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .into(),
        ],
    );
    let provider = RustPdfFactory.open(&path).unwrap();
    assert_eq!(
        provider.page_text(0).unwrap(),
        "Text inside Form XObject is visible\n"
    );

    let cyclic = temp.path().join("cyclic-form.pdf");
    let form = "q /Fm0 Do Q BT /F1 12 Tf 60 780 Td (Safe recursive text) Tj ET";
    write_pdf(
        &cyclic,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] \
             /Resources << /XObject << /Fm0 5 0 R >> >> /Contents 4 0 R >>"
                .into(),
            stream_object("q /Fm0 Do Q"),
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 595 842] \
                 /Resources << /XObject << /Fm0 5 0 R >> /Font << /F1 6 0 R >> >> /Length {} >>\nstream\n{form}\nendstream",
                form.len()
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .into(),
        ],
    );
    let provider = RustPdfFactory.open(&cyclic).unwrap();
    assert_eq!(provider.page_text(0).unwrap(), "Safe recursive text\n");
}

#[test]
fn row_major_two_column_stream_is_reordered_by_column() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("two-column.pdf");
    page_pdf(
        &path,
        "BT /F1 11 Tf\n\
         1 0 0 1 50 760 Tm (Left column line one) Tj ET\n\
         BT /F1 11 Tf 1 0 0 1 320 760 Tm (Right column line one) Tj ET\n\
         BT /F1 11 Tf 1 0 0 1 50 744 Tm (Left column line two) Tj ET\n\
         BT /F1 11 Tf 1 0 0 1 320 744 Tm (Right column line two) Tj ET\n\
         BT /F1 11 Tf 1 0 0 1 50 728 Tm (Left column line three) Tj ET\n\
         BT /F1 11 Tf 1 0 0 1 320 728 Tm (Right column line three) Tj ET\n",
        "<< /Font << /F1 5 0 R >> >>",
    );
    let provider = RustPdfFactory.open(&path).unwrap();
    assert_eq!(
        provider.page_text(0).unwrap(),
        "Left column line one\nLeft column line two\nLeft column line three\n\
         Right column line one\nRight column line two\nRight column line three\n"
    );
}

#[test]
fn synthetic_large_pdf_over_64_mib_opens_in_factory_and_engine() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("large.pdf");
    write_large_pdf(&path, 80);

    let metadata = std::fs::metadata(&path).unwrap();
    assert!(
        metadata.len() > 64 * 1024 * 1024,
        "synthetic PDF is only {} bytes",
        metadata.len()
    );
    let provider = RustPdfFactory
        .open(&path)
        .unwrap_or_else(|error| panic!("large PDF must open: {error}"));
    assert_eq!(provider.page_count(), 1);
    let text = provider.page_text(0).unwrap();
    assert!(text.contains("Big PDF line one"), "{text:?}");
    assert!(text.contains("Big PDF line two"), "{text:?}");
    drop(provider);

    let mut fonts = FontRegistry::empty();
    fonts
        .register_font(BASE_FONT.to_vec(), 0, Some("ReaderBase"))
        .unwrap();
    let engine = MoyueEngine::new(Arc::new(fonts));
    let doc = engine.open(&path, (480, 640), &settings()).unwrap();
    assert_eq!(doc.page_count(), 1);
    let words = doc.page_words(0).unwrap();
    assert!(words.iter().any(|word| word.text == "Big"));
    assert!(words.iter().any(|word| word.text == "two"));
}

fn write_large_pdf(path: &Path, stream_count: u32) {
    const STREAM_BYTES: u64 = 1_000_000;
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(b"%PDF-1.4\n").unwrap();
    let mut offsets = Vec::new();
    let content = "BT /F1 12 Tf 60 780 Td (Big PDF line one) Tj T* (Big PDF line two) Tj ET\n";
    let small = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] \
         /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
            .to_string(),
        stream_object(content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    ];
    for (index, object) in small.iter().enumerate() {
        offsets.push(file.stream_position().unwrap());
        write!(file, "{} 0 obj\n{object}\nendobj\n", index + 1).unwrap();
    }
    for index in 0..stream_count {
        let object_number = 6 + index;
        offsets.push(file.stream_position().unwrap());
        write!(
            file,
            "{object_number} 0 obj\n<< /Type /EmbeddedFile /Length {STREAM_BYTES} >>\nstream\n"
        )
        .unwrap();
        file.seek(SeekFrom::Current(STREAM_BYTES as i64)).unwrap();
        file.write_all(b"\nendstream\nendobj\n").unwrap();
    }
    let xref = file.stream_position().unwrap();
    writeln!(file, "xref\n0 {}", offsets.len() + 1).unwrap();
    file.write_all(b"0000000000 65535 f \n").unwrap();
    for offset in &offsets {
        writeln!(file, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        file,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF",
        offsets.len() + 1
    )
    .unwrap();
    file.flush().unwrap();
}
