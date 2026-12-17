//! Original book cover extraction for EPUB and FB2 files.
//!
//! The SDK returns the embedded raster image as stored in the container, so the
//! client can render the original artwork without a server-side cover pipeline.
//! Only JPEG, PNG, GIF and WebP are accepted; every other format, broken
//! container or oversized resource falls back to `None`.

use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::{DecodePaddingMode, Engine};
use roxmltree::{Document, ParsingOptions};
use zip::ZipArchive;

/// Upper bound for one cover image, matching the cloud cover sidecar limit.
const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;
/// Upper bound for EPUB package and container XML resources.
const MAX_XML_BYTES: u64 = 4 * 1024 * 1024;
/// Upper bound for a standalone FB2 document, including embedded images.
const MAX_FB2_BYTES: u64 = 16 * 1024 * 1024;
/// Parser cap that keeps hostile or broken markup from exhausting memory.
const MAX_XML_NODES: u32 = 200_000;

/// Base64 decoder that tolerates the missing padding seen in some FB2 files.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Return the original embedded cover image for `path`, or `None`.
///
/// EPUB 3 `properties="cover-image"`, EPUB 2 `<meta name="cover">` and FB2
/// `<coverpage>` references are supported, including FB2 files stored inside a
/// ZIP archive. The bytes are returned unchanged, so callers keep the original
/// artwork. Missing, invalid, encrypted or oversized resources yield `None`.
pub fn extract_book_cover(path: &Path) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    extract_from_reader(file)
}

fn extract_from_reader<R: Read + Seek>(mut reader: R) -> Option<Vec<u8>> {
    let mut signature = [0u8; 4];
    let count = reader.read(&mut signature).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    if count >= 2 && &signature[..2] == b"PK" {
        let archive = ZipArchive::new(reader).ok()?;
        extract_from_archive(archive)
    } else {
        let mut bytes = Vec::new();
        reader
            .take(MAX_FB2_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_FB2_BYTES {
            return None;
        }
        extract_from_fb2(&bytes)
    }
}

fn extract_from_archive<R: Read + Seek>(mut archive: ZipArchive<R>) -> Option<Vec<u8>> {
    if let Some(cover) = extract_from_epub(&mut archive) {
        return Some(cover);
    }
    extract_from_zipped_fb2(&mut archive)
}

fn extract_from_epub<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Option<Vec<u8>> {
    let container = read_entry(archive, "META-INF/container.xml", MAX_XML_BYTES)?;
    let package_path = container_rootfile(&container)?;
    let package = read_entry(archive, &package_path, MAX_XML_BYTES)?;
    for href in cover_hrefs(&package, &package_path) {
        let Some(bytes) = read_entry(archive, &href, MAX_COVER_BYTES) else {
            continue;
        };
        if let Some(bytes) = supported_cover(bytes) {
            return Some(bytes);
        }
    }
    None
}

fn extract_from_zipped_fb2<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Option<Vec<u8>> {
    let name = archive
        .file_names()
        .find(|name| name.to_ascii_lowercase().ends_with(".fb2"))
        .map(str::to_owned)?;
    let bytes = read_entry(archive, &name, MAX_FB2_BYTES)?;
    extract_from_fb2(&bytes)
}

/// Read one archive member, refusing directories and over-limit payloads.
fn read_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let index = entry_index(archive, name)?;
    let entry = archive.by_index(index).ok()?;
    if entry.is_dir() || entry.size() > limit {
        return None;
    }
    let mut bytes = Vec::with_capacity((entry.size().min(512 * 1024)) as usize);
    entry.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn entry_index<R: Read + Seek>(archive: &ZipArchive<R>, name: &str) -> Option<usize> {
    if let Some(index) = archive.index_for_name(name) {
        return Some(index);
    }
    archive
        .file_names()
        .position(|candidate| candidate.eq_ignore_ascii_case(name))
}

fn container_rootfile(bytes: &[u8]) -> Option<String> {
    let text = decode_markup(bytes);
    let document = parse_xml(&text)?;
    document
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == "rootfile")
        .and_then(|node| node.attribute("full-path"))
        .map(str::trim)
        .map(|path| path.trim_start_matches('/'))
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

struct ManifestItem<'a> {
    id: &'a str,
    href: &'a str,
    media_type: &'a str,
    properties: &'a str,
}

/// Cover hrefs in priority order: EPUB 3 property, EPUB 2 metadata, then a
/// conservative id/href heuristic used by older or hand-made books.
fn cover_hrefs(bytes: &[u8], package_path: &str) -> Vec<String> {
    let text = decode_markup(bytes);
    let Some(document) = parse_xml(&text) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut legacy_cover: Option<String> = None;
    for node in document.descendants().filter(|node| node.is_element()) {
        match node.tag_name().name() {
            "item" => items.push(ManifestItem {
                id: node.attribute("id").unwrap_or_default(),
                href: node.attribute("href").unwrap_or_default(),
                media_type: node.attribute("media-type").unwrap_or_default(),
                properties: node.attribute("properties").unwrap_or_default(),
            }),
            "meta" => {
                let named_cover = node
                    .attribute("name")
                    .is_some_and(|name| name.eq_ignore_ascii_case("cover"));
                if named_cover {
                    if let Some(content) = node.attribute("content") {
                        if !content.trim().is_empty() {
                            legacy_cover = Some(content.trim().to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut ordered: Vec<&ManifestItem<'_>> = Vec::new();
    for item in &items {
        if item
            .properties
            .split_whitespace()
            .any(|property| property.eq_ignore_ascii_case("cover-image"))
        {
            ordered.push(item);
        }
    }
    if let Some(cover) = legacy_cover.as_deref() {
        if let Some(item) = items
            .iter()
            .find(|item| item.id.eq_ignore_ascii_case(cover))
        {
            ordered.push(item);
        } else if let Some(item) = items
            .iter()
            .find(|item| item.href.eq_ignore_ascii_case(cover))
        {
            ordered.push(item);
        }
    }
    for item in &items {
        let named = item.id.to_ascii_lowercase().contains("cover")
            || item.href.to_ascii_lowercase().contains("cover");
        if named && is_image_item(item) {
            ordered.push(item);
        }
    }
    let mut hrefs: Vec<String> = Vec::new();
    for item in ordered {
        let Some(path) = resolve_href(package_path, item.href) else {
            continue;
        };
        if !hrefs.contains(&path) {
            hrefs.push(path);
        }
    }
    hrefs
}

fn is_image_item(item: &ManifestItem<'_>) -> bool {
    if item.media_type.to_ascii_lowercase().starts_with("image/") {
        return true;
    }
    let path = item.href.split(['#', '?']).next().unwrap_or_default();
    let extension = path
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "gif" | "webp")
}

/// Resolve an OPF-relative href to an archive path without escaping the root.
fn resolve_href(package_path: &str, href: &str) -> Option<String> {
    let target = href.split(['#', '?']).next()?.trim();
    if target.is_empty() {
        return None;
    }
    let decoded = percent_decode(target);
    let absolute = decoded.starts_with('/');
    let mut parts: Vec<String> = if absolute {
        Vec::new()
    } else {
        package_path
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    };
    if !absolute {
        parts.pop()?;
    }
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other.to_owned()),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn percent_decode(value: &str) -> Cow<'_, str> {
    if !value.contains('%') {
        return Cow::Borrowed(value);
    }
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                decoded.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    match String::from_utf8(decoded) {
        Ok(decoded) => Cow::Owned(decoded),
        Err(_) => Cow::Borrowed(value),
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn extract_from_fb2(bytes: &[u8]) -> Option<Vec<u8>> {
    let text = decode_markup(bytes);
    let document = parse_xml(&text)?;
    let cover = document
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == "coverpage")?;
    let image = cover
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == "image")?;
    let href = image
        .attributes()
        .find(|attribute| attribute.name() == "href")
        .map(|attribute| attribute.value().trim())?;
    let id = href.strip_prefix('#').unwrap_or(href);
    if id.is_empty() {
        return None;
    }
    let binary = document.descendants().find(|node| {
        node.is_element()
            && node.tag_name().name() == "binary"
            && node.attribute("id").is_some_and(|value| value.trim() == id)
    })?;
    let encoded: String = binary
        .children()
        .filter(|node| node.is_text())
        .filter_map(|node| node.text())
        .collect();
    let bytes = decode_base64(&encoded)?;
    supported_cover(bytes)
}

fn decode_base64(encoded: &str) -> Option<Vec<u8>> {
    let compact: String = encoded
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    if compact.is_empty() {
        return None;
    }
    let limit = MAX_COVER_BYTES / 3 * 4 + 4;
    if compact.len() as u64 > limit {
        return None;
    }
    BASE64.decode(compact.as_bytes()).ok()
}

fn parse_xml(text: &str) -> Option<Document<'_>> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_XML_NODES,
            ..ParsingOptions::default()
        },
    )
    .ok()
}

/// Decode XML bytes written as UTF-8 or UTF-16; other single-byte encodings
/// degrade through lossy UTF-8, which keeps ASCII ids and hrefs intact.
fn decode_markup(bytes: &[u8]) -> Cow<'_, str> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return Cow::Owned(String::from_utf16_lossy(&utf16_units(rest, true)));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return Cow::Owned(String::from_utf16_lossy(&utf16_units(rest, false)));
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(String::from_utf8_lossy(bytes).into_owned())
}

fn utf16_units(bytes: &[u8], little_endian: bool) -> Vec<u16> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect()
}

/// Return the bytes only when Flutter's image decoders accept the format.
fn supported_cover(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if bytes.len() < 12 {
        return None;
    }
    let supported = bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP");
    supported.then_some(bytes)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;

    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::{extract_book_cover, MAX_COVER_BYTES};

    const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;

    fn jpeg() -> Vec<u8> {
        let mut bytes = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00,
        ];
        bytes.extend([0x11; 40]);
        bytes.extend([0xFF, 0xD9]);
        bytes
    }

    fn png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend([0, 0, 0, 13]);
        bytes.extend(b"IHDR");
        bytes.extend([0x22; 24]);
        bytes
    }

    fn gif() -> Vec<u8> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend([0x33; 24]);
        bytes
    }

    fn webp() -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(28u32.to_le_bytes());
        bytes.extend(b"WEBP");
        bytes.extend(b"VP8 ");
        bytes.extend([0x44; 20]);
        bytes
    }

    fn write_zip(path: &PathBuf, entries: &[(&str, &[u8], CompressionMethod)]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        for (name, bytes, compression) in entries {
            let options = SimpleFileOptions::default()
                .compression_method(*compression)
                .unix_permissions(0o644);
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    fn epub(
        directory: &TempDir,
        name: &str,
        package: &str,
        cover_name: &str,
        cover: &[u8],
    ) -> PathBuf {
        let path = directory.path().join(name);
        write_zip(
            &path,
            &[
                (
                    "mimetype",
                    b"application/epub+zip",
                    CompressionMethod::Stored,
                ),
                (
                    "META-INF/container.xml",
                    CONTAINER.as_bytes(),
                    CompressionMethod::Deflated,
                ),
                (
                    "OEBPS/content.opf",
                    package.as_bytes(),
                    CompressionMethod::Deflated,
                ),
                (cover_name, cover, CompressionMethod::Deflated),
            ],
        );
        path
    }

    fn epub3_package(properties: &str, href: &str, media_type: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">urn:uuid:test</dc:identifier>
    <dc:title>Cover Test</dc:title>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="artwork" href="{href}" media-type="{media_type}" properties="{properties}"/>
  </manifest>
  <spine><itemref idref="nav"/></spine>
</package>"#
        )
    }

    fn epub2_package(href: &str, media_type: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="book-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">urn:uuid:test</dc:identifier>
    <dc:title>Cover Test</dc:title>
    <meta name="cover" content="cover-image"/>
  </metadata>
  <manifest>
    <item id="cover-image" href="{href}" media-type="{media_type}"/>
    <item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="chapter"/></spine>
</package>"#
        )
    }

    fn fb2(cover_href: &str, binary_id: &str, image: &[u8]) -> Vec<u8> {
        let encoded = base64_encode(image);
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE FictionBook SYSTEM "FictionBook.dtd">
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
  <description>
    <title-info>
      <book-title>Cover Test</book-title>
      <coverpage><image l:href="{cover_href}"/></coverpage>
    </title-info>
  </description>
  <body><section><p>Text</p></section></body>
  <binary id="{binary_id}" content-type="image/jpeg">{encoded}</binary>
</FictionBook>"#
        )
        .into_bytes()
    }

    fn base64_encode(bytes: &[u8]) -> String {
        use base64::engine::general_purpose::STANDARD;
        use base64::Engine;
        STANDARD.encode(bytes)
    }

    #[test]
    fn epub3_cover_image_property_returns_original_bytes() {
        let directory = TempDir::new().unwrap();
        let cover = jpeg();
        let path = epub(
            &directory,
            "epub3.epub",
            &epub3_package("cover-image", "../Images/cover.jpg", "image/jpeg"),
            "Images/cover.jpg",
            &cover,
        );
        assert_eq!(extract_book_cover(&path), Some(cover));
    }

    #[test]
    fn epub3_cover_property_list_and_escaped_href_are_supported() {
        let directory = TempDir::new().unwrap();
        let cover = webp();
        let path = epub(
            &directory,
            "epub3-list.epub",
            &epub3_package("nav cover-image", "images/cover%20art.webp", "image/webp"),
            "OEBPS/images/cover art.webp",
            &cover,
        );
        assert_eq!(extract_book_cover(&path), Some(cover));
    }

    #[test]
    fn epub3_cover_from_utf16_package_is_extracted() {
        let directory = TempDir::new().unwrap();
        let cover = jpeg();
        let package = epub3_package("cover-image", "images/cover.jpg", "image/jpeg")
            .replace("encoding=\"UTF-8\"", "encoding=\"UTF-16\"");
        let mut encoded = vec![0xFF, 0xFE];
        for unit in package.encode_utf16() {
            encoded.extend(unit.to_le_bytes());
        }
        let path = directory.path().join("utf16.epub");
        write_zip(
            &path,
            &[
                (
                    "mimetype",
                    b"application/epub+zip",
                    CompressionMethod::Stored,
                ),
                (
                    "META-INF/container.xml",
                    CONTAINER.as_bytes(),
                    CompressionMethod::Deflated,
                ),
                ("OEBPS/content.opf", &encoded, CompressionMethod::Deflated),
                (
                    "OEBPS/images/cover.jpg",
                    &cover,
                    CompressionMethod::Deflated,
                ),
            ],
        );
        assert_eq!(extract_book_cover(&path), Some(cover));
    }

    #[test]
    fn epub2_meta_cover_returns_original_png() {
        let directory = TempDir::new().unwrap();
        let cover = png();
        let path = epub(
            &directory,
            "epub2.epub",
            &epub2_package("images/cover.png", "image/png"),
            "OEBPS/images/cover.png",
            &cover,
        );
        assert_eq!(extract_book_cover(&path), Some(cover));
    }

    #[test]
    fn epub_cover_named_item_without_metadata_still_works() {
        let directory = TempDir::new().unwrap();
        let cover = gif();
        let package = epub3_package("", "images/cover.gif", "image/gif");
        let path = epub(
            &directory,
            "named.epub",
            &package,
            "OEBPS/images/cover.gif",
            &cover,
        );
        assert_eq!(extract_book_cover(&path), Some(cover));
    }

    #[test]
    fn epub_without_cover_returns_none() {
        let directory = TempDir::new().unwrap();
        let package = epub3_package("", "images/plate.jpg", "image/jpeg");
        let path = epub(
            &directory,
            "no-cover.epub",
            &package,
            "OEBPS/images/plate.jpg",
            &jpeg(),
        );
        assert!(extract_book_cover(&path).is_none());
    }

    #[test]
    fn fb2_coverpage_returns_decoded_binary() {
        let directory = TempDir::new().unwrap();
        let cover = jpeg();
        let path = directory.path().join("book.fb2");
        fs::write(&path, fb2("#cover.jpg", "cover.jpg", &cover)).unwrap();
        assert_eq!(extract_book_cover(&path), Some(cover));
    }

    #[test]
    fn zipped_fb2_coverpage_returns_decoded_binary() {
        let directory = TempDir::new().unwrap();
        let cover = png();
        let path = directory.path().join("book.fb2.zip");
        write_zip(
            &path,
            &[(
                "book.fb2",
                &fb2("#artwork", "artwork", &cover),
                CompressionMethod::Deflated,
            )],
        );
        assert_eq!(extract_book_cover(&path), Some(cover));
    }

    #[test]
    fn fb2_without_coverpage_returns_none() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("plain.fb2");
        let book = br#"<?xml version="1.0" encoding="UTF-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">
  <body><section><p>Text</p></section></body>
</FictionBook>"#;
        fs::write(&path, book).unwrap();
        assert!(extract_book_cover(&path).is_none());
    }

    #[test]
    fn fb2_dangling_cover_reference_returns_none() {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("dangling.fb2");
        fs::write(&path, fb2("#missing", "cover.jpg", &jpeg())).unwrap();
        assert!(extract_book_cover(&path).is_none());
    }

    #[test]
    fn cover_rejects_unsupported_image_formats() {
        let directory = TempDir::new().unwrap();
        let bitmap = {
            let mut bytes = b"BM".to_vec();
            bytes.extend([0x55; 30]);
            bytes
        };
        let svg =
            br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#;
        for (name, bytes) in [("cover.bmp", bitmap), ("cover.svg", svg.to_vec())] {
            let path = epub(
                &directory,
                &format!("{name}.epub"),
                &epub3_package("cover-image", name, "application/octet-stream"),
                &format!("OEBPS/{name}"),
                &bytes,
            );
            assert!(extract_book_cover(&path).is_none(), "{name}");
        }
    }

    #[test]
    fn cover_larger_than_limit_returns_none() {
        let directory = TempDir::new().unwrap();
        let mut cover = vec![0xFF, 0xD8, 0xFF];
        cover.resize(MAX_COVER_BYTES as usize + 1, 0);
        let path = epub(
            &directory,
            "huge.epub",
            &epub3_package("cover-image", "images/cover.jpg", "image/jpeg"),
            "OEBPS/images/cover.jpg",
            &cover,
        );
        assert!(extract_book_cover(&path).is_none());
    }

    #[test]
    fn cover_outside_archive_root_returns_none() {
        let directory = TempDir::new().unwrap();
        let package = epub3_package("cover-image", "../../../etc/cover.jpg", "image/jpeg");
        let path = epub(
            &directory,
            "traversal.epub",
            &package,
            "OEBPS/etc/cover.jpg",
            &jpeg(),
        );
        assert!(extract_book_cover(&path).is_none());
    }

    #[test]
    fn cover_from_missing_or_broken_file_returns_none() {
        let directory = TempDir::new().unwrap();
        assert!(extract_book_cover(&directory.path().join("missing.epub")).is_none());
        let broken = directory.path().join("broken.epub");
        fs::write(&broken, b"PK\x03\x04 not really a zip").unwrap();
        assert!(extract_book_cover(&broken).is_none());
        let text = directory.path().join("book.txt");
        fs::write(&text, b"plain text is not a book container").unwrap();
        assert!(extract_book_cover(&text).is_none());
    }
}
