use std::collections::HashMap;

use inkread_engine::{Error, Result};
use roxmltree::{Document, Node, ParsingOptions};
use sha1::{Digest, Sha1};

use super::{
    decode_markup, open_error, resource_key, split_target, Backing, Book, SpineItem, TocItem,
    ZipSource,
};

const MAX_ITEMS: usize = 100_000;
const MAX_TOC_DEPTH: u32 = 64;

struct Resource {
    path: String,
    properties: String,
}

pub(super) struct EpubSource {
    archive: ZipSource,
    obfuscated_fonts: HashMap<String, FontKey>,
}

#[derive(Clone, Copy)]
enum FontKey {
    Idpf([u8; 20]),
    Adobe([u8; 16]),
}

impl EpubSource {
    pub(super) fn read(&self, key: &str) -> Result<Vec<u8>> {
        self.read_bounded(key, usize::MAX)
    }

    pub(super) fn read_bounded(&self, key: &str, limit: usize) -> Result<Vec<u8>> {
        let mut bytes = self.archive.read_bounded(key, limit)?;
        if let Some(key) = self.obfuscated_fonts.get(key) {
            let (key, limit) = match key {
                FontKey::Idpf(value) => (value.as_slice(), 1040),
                FontKey::Adobe(value) => (value.as_slice(), 1024),
            };
            for (byte, mask) in bytes.iter_mut().take(limit).zip(key.iter().cycle()) {
                *byte ^= mask;
            }
        }
        Ok(bytes)
    }
}

fn xml(input: &str) -> Result<Document<'_>> {
    Document::parse_with_options(
        input,
        ParsingOptions {
            allow_dtd: true,
            nodes_limit: 250_000,
            ..Default::default()
        },
    )
    .map_err(open_error)
}

fn named<'a, 'input>(node: Node<'a, 'input>, tag: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| child.has_tag_name(tag))
}

fn label(node: Node<'_, '_>) -> String {
    let mut raw = String::new();
    for text in node
        .descendants()
        .filter(|entry| entry.is_text())
        .filter_map(|entry| entry.text())
    {
        raw.push_str(text);
    }
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn font_keys(archive: &ZipSource, identifier: Option<&str>) -> HashMap<String, FontKey> {
    let mut fonts = HashMap::new();
    let Some(identifier) = identifier else {
        return fonts;
    };
    let Ok(data) = archive.read("META-INF/encryption.xml") else {
        return fonts;
    };
    let data = decode_markup(&data);
    let Ok(encryption) = xml(&data) else {
        return fonts;
    };
    let identifier: String = identifier
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\r'))
        .collect();
    if identifier.is_empty() {
        return fonts;
    }
    let idpf = FontKey::Idpf(Sha1::digest(identifier.as_bytes()).into());
    let adobe = adobe_key(&identifier).map(FontKey::Adobe);
    for encrypted in encryption
        .descendants()
        .filter(|node| node.has_tag_name("EncryptedData"))
    {
        let algorithm =
            named(encrypted, "EncryptionMethod").and_then(|node| node.attribute("Algorithm"));
        let key = match algorithm {
            Some("http://www.idpf.org/2008/embedding") => Some(idpf),
            Some("http://ns.adobe.com/pdf/enc#RC") => adobe,
            _ => None,
        };
        let path = encrypted
            .descendants()
            .find(|node| node.has_tag_name("CipherReference"))
            .and_then(|node| node.attribute("URI"))
            .and_then(|uri| resource_key("", uri));
        if let (Some(path), Some(key)) = (path, key) {
            fonts.insert(path, key);
        }
    }
    fonts
}

fn adobe_key(identifier: &str) -> Option<[u8; 16]> {
    let hex = identifier
        .strip_prefix("urn:uuid:")
        .unwrap_or(identifier)
        .replace('-', "");
    if hex.len() != 32 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0; 16];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(key)
}

pub(super) fn open(archive: ZipSource) -> Result<Book> {
    let container = decode_markup(&archive.read("META-INF/container.xml")?);
    let container = xml(&container)?;
    let package_path = container
        .descendants()
        .find(|node| node.has_tag_name("rootfile") && node.attribute("full-path").is_some())
        .and_then(|node| node.attribute("full-path"))
        .and_then(|path| resource_key("", path))
        .ok_or_else(|| Error::Open("EPUB 容器没有 OPF 路径".into()))?;
    let package = decode_markup(&archive.read(&package_path)?);
    let package = xml(&package)?;
    let package = package.root_element();
    let metadata = named(package, "metadata");
    let title = metadata
        .and_then(|node| named(node, "title"))
        .map(label)
        .unwrap_or_default();
    let author = metadata
        .map(|node| {
            node.children()
                .filter(|entry| entry.has_tag_name("creator"))
                .map(label)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let mut manifest = HashMap::new();
    let mut nav = None;
    let mut legacy_toc = None;
    if let Some(container) = named(package, "manifest") {
        for item in container
            .children()
            .filter(|node| node.has_tag_name("item"))
            .take(MAX_ITEMS)
        {
            let Some(id) = item.attribute("id") else {
                continue;
            };
            let Some(path) = item
                .attribute("href")
                .and_then(|href| resource_key(&package_path, href))
            else {
                continue;
            };
            let properties = item.attribute("properties").unwrap_or_default().to_owned();
            if properties
                .split_ascii_whitespace()
                .any(|property| property == "nav")
            {
                nav = Some(path.clone());
            }
            if item.attribute("media-type") == Some("application/x-dtbncx+xml") {
                legacy_toc = Some(path.clone());
            }
            manifest.insert(id, Resource { path, properties });
        }
    }
    let list = named(package, "spine").ok_or_else(|| Error::Open("EPUB 缺少 spine".into()))?;
    let mut spine = Vec::new();
    for reference in list.children().filter(|node| node.has_tag_name("itemref")) {
        if spine.len() >= MAX_ITEMS {
            return Err(Error::Open("EPUB 章节数超过支持上限".into()));
        }
        let Some(item) = reference.attribute("idref").and_then(|id| manifest.get(id)) else {
            continue;
        };
        let fullscreen = reference
            .attribute("properties")
            .unwrap_or_default()
            .split_ascii_whitespace()
            .chain(item.properties.split_ascii_whitespace())
            .any(|property| {
                matches!(property, "duokan-page-fullscreen" | "duokan-page-fitwindow")
                    || property.starts_with("duokan:")
                        && matches!(&property[7..], "page-fullscreen" | "page-fitwindow")
            });
        let bytes = archive.size(&item.path).unwrap_or(0);
        spine.push(SpineItem {
            key: item.path.clone(),
            bytes,
            fullscreen,
        });
    }
    let ncx = list
        .attribute("toc")
        .and_then(|id| manifest.get(id))
        .map(|item| &item.path)
        .or(legacy_toc.as_ref());
    let identifier = package.attribute("unique-identifier").and_then(|id| {
        metadata?
            .children()
            .find(|node| node.has_tag_name("identifier") && node.attribute("id") == Some(id))?
            .text()
    });
    let obfuscated_fonts = font_keys(&archive, identifier);
    let epub = EpubSource {
        archive,
        obfuscated_fonts,
    };
    let mut book = Book::new(title, author, spine, Vec::new(), Backing::Epub(epub));
    if let Some(nav) = nav {
        book.toc = book
            .resource(&nav)
            .ok()
            .map(|data| nav_toc(&decode_markup(&data), &nav, &book.keys))
            .unwrap_or_default();
    }
    if book.toc.is_empty() {
        if let Some(ncx) = ncx {
            book.toc = book
                .resource(ncx)
                .ok()
                .map(|data| ncx_toc(&decode_markup(&data), ncx, &book.keys))
                .unwrap_or_default();
        }
    }
    Ok(book)
}

fn nav_toc(data: &str, base: &str, keys: &HashMap<String, usize>) -> Vec<TocItem> {
    let html = scraper::Html::parse_document(data);
    let Ok(nav) = scraper::Selector::parse("nav") else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let selected = html
        .select(&nav)
        .find(|node| {
            node.value().attrs().any(|(key, value)| {
                (key == "epub:type" || key == "type")
                    && value.split_ascii_whitespace().any(|kind| kind == "toc")
            }) || node.value().attr("role") == Some("doc-toc")
        })
        .or_else(|| html.select(&nav).next());
    if let Some(selected) = selected {
        nav_entries(selected, 0, base, keys, &mut entries);
    }
    entries
}

fn nav_entries(
    node: scraper::ElementRef<'_>,
    level: u32,
    base: &str,
    keys: &HashMap<String, usize>,
    entries: &mut Vec<TocItem>,
) {
    if level >= MAX_TOC_DEPTH {
        return;
    }
    for child in node.child_elements() {
        match child.value().name() {
            "ol" | "ul" | "div" => nav_entries(child, level, base, keys, entries),
            "li" => {
                let anchor = child
                    .child_elements()
                    .find(|node| node.value().name() == "a");
                if let Some(anchor) = anchor {
                    if let Some((chapter, fragment)) = anchor
                        .value()
                        .attr("href")
                        .and_then(|href| split_target(keys, 0, base, href))
                    {
                        let title = anchor.text().collect::<String>();
                        entries.push(TocItem {
                            title: title.split_whitespace().collect::<Vec<_>>().join(" "),
                            level,
                            chapter,
                            fragment,
                        });
                    }
                }
                nav_entries(child, level + 1, base, keys, entries);
            }
            _ => {}
        }
    }
}

fn ncx_toc(data: &str, base: &str, keys: &HashMap<String, usize>) -> Vec<TocItem> {
    let mut entries = Vec::new();
    if let Ok(doc) = xml(data) {
        for point in doc
            .descendants()
            .filter(|node| node.has_tag_name("navPoint"))
        {
            let level = point
                .ancestors()
                .skip(1)
                .filter(|node| node.has_tag_name("navPoint"))
                .count() as u32;
            if level >= MAX_TOC_DEPTH {
                continue;
            }
            let title = named(point, "navLabel").map(label).unwrap_or_default();
            if let Some((chapter, fragment)) = named(point, "content")
                .and_then(|node| node.attribute("src"))
                .and_then(|href| split_target(keys, 0, base, href))
            {
                entries.push(TocItem {
                    title,
                    level,
                    chapter,
                    fragment,
                });
            }
        }
    }
    entries
}
