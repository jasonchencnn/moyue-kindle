// SPDX-License-Identifier: AGPL-3.0-or-later
//! Live typesetting preview drawn by the Rust book engine.
//!
//! The reader's typeset sheet shows a few lines of sample prose above the
//! controls. Drawing them with the same engine that lays out the book means
//! the preview changes exactly the way the page will: a font, a writing
//! direction, fine typesetting or the black-and-white mode is applied by
//! [`moyue_engine`], not approximated by the UI font.
//!
//! The sample is a tiny EPUB in the temporary directory. It is written once
//! and reused by every preview; only the layout settings change per call.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

use plato_core::anyhow::{format_err, Error};

use crate::crengine::PagedDoc;
use crate::page::apply_bw_enhance_slice;
use crate::style::Style;

/// A rendered preview, row-major 8-bit grayscale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Sample prose: mixed Chinese and Latin in the first page, so changing a
/// Chinese or Western font, a paragraph gap or an indent is visible in the
/// live preview before the text turns over to the next page.
const SAMPLE_HTML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh">
<head><meta charset="utf-8"/><title>墨阅排版预览 Moyue Typesetting Preview</title>
<style>
/* Publisher styles: they only apply with fine typesetting on, which makes
   the live preview show the difference between the two modes. */
p { margin-top: 1.2em; }
</style>
</head>
<body>
<p>永和九年，岁在癸丑。The quick brown fox jumps over the lazy dog. 中文正测试。</p>
<p>是日也，天朗气清，惠风和畅。Typography decides how a page reads.</p>
<p>仰观宇宙之大，俯察品类之盛。</p>
</body>
</html>
"#;

const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

const CONTENT_OPF: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid" xml:lang="zh">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="bookid">moyue-typeset-preview</dc:identifier>
    <dc:title>墨阅排版预览</dc:title>
    <dc:language>zh</dc:language>
    <meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="chapter"/>
  </spine>
</package>
"#;

/// Path of the sample EPUB, written on first use.
fn sample_epub() -> Result<&'static PathBuf, Error> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    let path = PATH.get_or_init(|| write_sample_epub().ok());
    path.as_ref()
        .ok_or_else(|| format_err!("can't write the typesetting preview book"))
}

fn write_sample_epub() -> std::io::Result<PathBuf> {
    // The version in the name keeps a sample written by an older build from
    // hiding a change to the prose or its stylesheet.
    let path = std::env::temp_dir().join("aristotle-typeset-preview-v7.epub");
    if path.is_file() {
        return Ok(path);
    }
    let tmp = path.with_extension("epub.tmp");
    {
        let file = fs::File::create(&tmp)?;
        let mut zip = zip::ZipWriter::new(file);
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let deflated = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("mimetype", stored)?;
        zip.write_all(b"application/epub+zip")?;
        zip.start_file("META-INF/container.xml", deflated)?;
        zip.write_all(CONTAINER_XML.as_bytes())?;
        zip.start_file("OEBPS/content.opf", deflated)?;
        zip.write_all(CONTENT_OPF.as_bytes())?;
        zip.start_file("OEBPS/chapter.xhtml", deflated)?;
        zip.write_all(SAMPLE_HTML.as_bytes())?;
        zip.finish()?;
    }
    fs::rename(&tmp, &path)?;
    Ok(path)
}

/// Render one page of the sample prose with `style` into `width` × `height`.
///
/// The page keeps the style's margins, so the sheet shows the real text
/// block: font, size, spacing, indent, writing direction, fine typesetting
/// and black-and-white enhancement all come from `style`.
pub fn render(style: &Style, width: u32, height: u32) -> Result<PreviewImage, Error> {
    if width == 0 || height == 0 {
        return Err(format_err!("preview size must not be zero"));
    }
    let mut preview = style.clone();
    preview.width = width;
    preview.height = height;
    // The engine starts the layout area at `text_top - margin`; setting both
    // margins as the chrome gives a full-height buffer with the margins
    // already inside it.
    let margin = preview.margin_px().max(0) as u32;
    preview.text_top = margin;
    preview.text_bottom = margin;
    preview.chrome_size = 0.0;

    let path = sample_epub()?;
    let mut doc = PagedDoc::open_moyue(path, &preview, None, 0.0, false)?;
    let mut buffer = doc.render_page(0)?;
    if preview.bw_enhance {
        apply_bw_enhance_slice(buffer.pixels_mut());
    }
    Ok(PreviewImage {
        width: buffer.width(),
        height: buffer.height(),
        pixels: buffer.pixels().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Literata faces the sample is laid out with; without them the
    /// engine has no face to draw.
    fn register_test_fonts() {
        // The OFL faces live with the UI crate; the renderer's own assets
        // only carry Literata.
        let assets =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../aristotle-ui/assets/fonts");
        let files: Vec<_> = [
            "Literata-Regular.ttf",
            "Literata-Italic.ttf",
            "Literata-Bold.ttf",
            "Literata-BoldItalic.ttf",
            "Charis-Regular.ttf",
            "Charis-Italic.ttf",
            "GentiumBook-Regular.ttf",
            "GentiumBook-Italic.ttf",
        ]
        .iter()
        .map(|name| assets.join(name))
        .filter(|path| path.is_file())
        .collect();
        crate::moyue::register_fonts(&files);
    }

    fn style() -> Style {
        let mut style = Style::pw4();
        style.width = 480;
        style.height = 320;
        style.font_size = 9.0;
        style
    }

    #[test]
    fn the_sample_book_is_a_valid_epub_zip() {
        let path = sample_epub().expect("sample book");
        let file = fs::File::open(path).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        assert!(zip.by_name("META-INF/container.xml").is_ok());
        assert!(zip.by_name("OEBPS/content.opf").is_ok());
        let mut chapter = String::new();
        std::io::Read::read_to_string(
            &mut zip.by_name("OEBPS/chapter.xhtml").unwrap(),
            &mut chapter,
        )
        .unwrap();
        assert!(chapter.contains("永和九年"));
    }

    #[test]
    fn render_returns_a_full_size_gray_page() {
        register_test_fonts();
        let image = render(&style(), 480, 320).expect("preview");
        assert_eq!((image.width, image.height), (480, 320));
        assert_eq!(image.pixels.len(), 480 * 320);
        // Ink somewhere in the text block.
        assert!(image.pixels.iter().any(|&p| p < 128));
    }

    /// How many pixels differ between two previews.
    fn changed_pixels(before: &PreviewImage, after: &PreviewImage) -> usize {
        before
            .pixels
            .iter()
            .zip(after.pixels.iter())
            .filter(|(before, after)| before != after)
            .count()
    }

    /// A typographic option must change the engine-drawn sample, not only
    /// the controls above it.
    fn assert_changes(label: &str, tweak: impl Fn(&mut Style)) {
        register_test_fonts();
        let base = style();
        // Tall enough that the second paragraph is on the page: paragraph
        // gaps and indents below the first lines still change pixels.
        let before = render(&base, 480, 640).expect("preview");
        let mut changed = base.clone();
        tweak(&mut changed);
        let after = render(&changed, 480, 640).expect("preview");
        let changed = changed_pixels(&before, &after);
        assert!(
            changed > 100,
            "{label}: only {changed} pixels changed; the option did not reach the layout"
        );
    }

    #[test]
    fn font_size_changes_the_preview() {
        assert_changes("font size", |style| style.font_size = 12.0);
    }

    #[test]
    fn line_spacing_changes_the_preview() {
        assert_changes("line spacing", |style| style.line_height = 2.0);
    }

    #[test]
    fn margin_changes_the_preview() {
        assert_changes("margin", |style| {
            style.margin_px_override = Some(40);
            style.margin_mm = 4;
        });
    }

    #[test]
    fn paragraph_gap_and_first_line_indent_change_the_preview() {
        assert_changes("paragraph gap", |style| style.cjk_gap = 1.4);
        assert_changes("first-line indent", |style| style.cjk_indent_em = Some(4.0));
    }

    #[test]
    fn weight_and_black_and_white_change_the_preview() {
        assert_changes("font weight", |style| style.font_weight = 700);
        assert_changes("black and white", |style| style.bw_enhance = true);
    }

    #[test]
    fn fine_typesetting_changes_the_preview() {
        assert_changes("fine typesetting", |style| {
            style.fine_typesetting = false;
            style.embedded_fonts = false;
        });
    }

    #[test]
    fn writing_mode_changes_the_preview() {
        assert_changes("vertical writing", |style| {
            style.writing_mode = crate::style::WritingMode::VerticalRtl;
        });
    }

    #[test]
    fn font_family_changes_the_preview() {
        assert_changes("font family", |style| {
            style.font_family = "Charis".into();
        });
    }

    #[test]
    fn cjk_font_family_changes_the_preview() {
        register_test_fonts();
        // A small Source Han Serif face covering the sample's test characters.
        let subset = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../moyue-engine/tests/fixtures/SourceHanSerifCN-subset.otf");
        if !subset.is_file() {
            return;
        }
        crate::moyue::register_fonts(&[subset]);
        assert_changes("CJK font family", |style| {
            style.cjk_font_family = "Source Han Serif CN".into();
            style.cjk_font_dir = None;
        });
    }

    #[test]
    fn black_and_white_enhancement_deepens_faint_text() {
        register_test_fonts();
        let normal = render(&style(), 480, 320).expect("preview");
        let mut s = style();
        s.bw_enhance = true;
        let enhanced = render(&s, 480, 320).expect("preview");
        let dark = |pixels: &[u8]| pixels.iter().filter(|&&p| p < 128).count();
        assert!(
            dark(&enhanced.pixels) >= dark(&normal.pixels),
            "the black-and-white mode must not lighten the sample"
        );
        // Faint paper and faint strokes are gone: no pixel sits in the
        // quarter-tone range a healthy page leaves for anti-aliasing.
        assert!(enhanced.pixels.contains(&0));
        assert!(
            enhanced
                .pixels
                .iter()
                .filter(|&&p| (32..=96).contains(&p))
                .count()
                <= normal
                    .pixels
                    .iter()
                    .filter(|&&p| (32..=96).contains(&p))
                    .count()
        );
    }
}
