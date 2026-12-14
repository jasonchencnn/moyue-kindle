mod epub;
mod mobi;
mod pdf;
mod text;
mod zip_source;

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use inkread_engine::{Error, Result};

pub use pdf::{PdfFactory, PdfPageBackend, PdfTocEntry, RustPdfFactory};
use zip_source::ZipSource;

pub(crate) struct Book {
    pub(crate) title: String,
    pub(crate) author: String,
    pub(crate) spine: Vec<SpineItem>,
    pub(crate) toc: Vec<TocItem>,
    /// Format-level book CSS shared by every chapter, in source flow order.
    ///
    /// KF8 stores its stylesheets in separate flows. Keeping them here lets the
    /// CSS cascade borrow one copy per book instead of inlining a copy into
    /// every chapter's HTML.
    pub(crate) styles: Vec<Arc<str>>,
    keys: HashMap<String, usize>,
    backing: Backing,
}

pub(crate) struct SpineItem {
    pub(crate) key: String,
    pub(crate) bytes: u64,
    pub(crate) fullscreen: bool,
}

pub(crate) struct TocItem {
    pub(crate) title: String,
    pub(crate) level: u32,
    pub(crate) chapter: usize,
    pub(crate) fragment: Option<String>,
}

pub(crate) enum Chapter {
    Html(String),
    Text(String),
    Image(String),
    Pdf(u32),
}

enum Backing {
    Epub(epub::EpubSource),
    Cbz(ZipSource),
    Txt(text::TextSource),
    Mobi(Vec<String>, HashMap<String, Vec<u8>>),
    Pdf(Box<dyn PdfPageBackend>),
}

impl Book {
    pub(crate) fn open(path: &Path, pdf: &dyn PdfFactory) -> Result<Self> {
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut file = File::open(path).map_err(open_error)?;
        let mut signature = [0u8; 78];
        let count = file.read(&mut signature).map_err(open_error)?;
        let signature = &signature[..count];
        if signature.starts_with(b"%PDF-") || extension == "pdf" {
            return Self::open_pdf(path, pdf);
        }
        if signature.starts_with(b"PK\x03\x04")
            || matches!(extension.as_str(), "epub" | "kepub" | "cbz")
        {
            let archive = ZipSource::open(file)?;
            if archive.contains("META-INF/container.xml") {
                return epub::open(archive);
            }
            if matches!(extension.as_str(), "epub" | "kepub") {
                return Err(Error::Open("EPUB 缺少 META-INF/container.xml".into()));
            }
            return Self::open_cbz(path, archive);
        }
        if matches!(extension.as_str(), "mobi" | "azw" | "azw3" | "prc" | "pdoc")
            || signature
                .get(60..68)
                .is_some_and(|kind| matches!(kind, b"BOOKMOBI" | b"TEXtREAd"))
        {
            return mobi::open(path, extension == "azw3");
        }
        if extension == "txt" || extension.is_empty() {
            return text::open(path, file);
        }
        Err(Error::Open(format!("不支持的格式 {extension}")))
    }

    fn new(
        title: String,
        author: String,
        spine: Vec<SpineItem>,
        toc: Vec<TocItem>,
        backing: Backing,
    ) -> Self {
        let mut keys = HashMap::with_capacity(spine.len());
        for (index, item) in spine.iter().enumerate() {
            keys.entry(item.key.clone()).or_insert(index);
        }
        Self {
            title,
            author,
            spine,
            toc,
            styles: Vec::new(),
            keys,
            backing,
        }
    }

    pub(super) fn html_parts(
        title: String,
        author: String,
        chapters: Vec<(String, String)>,
        assets: HashMap<String, Vec<u8>>,
        toc: Vec<TocItem>,
        styles: Vec<Arc<str>>,
    ) -> Self {
        let (spine, contents) = chapters
            .into_iter()
            .map(|(key, html)| {
                (
                    SpineItem {
                        key,
                        bytes: html.len() as u64,
                        fullscreen: false,
                    },
                    html,
                )
            })
            .unzip();
        let mut book = Self::new(title, author, spine, toc, Backing::Mobi(contents, assets));
        book.styles = styles;
        book
    }

    fn open_cbz(path: &Path, archive: ZipSource) -> Result<Self> {
        let mut keys: Vec<_> = archive
            .names()
            .filter(|name| {
                !name
                    .split('/')
                    .any(|component| component.starts_with('.') || component == "__MACOSX")
                    && name.rsplit_once('.').is_some_and(|(_, ext)| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
                        )
                    })
            })
            .map(str::to_string)
            .collect();
        keys.sort_by(|a, b| zip_source::natural_order(a, b));
        let spine = keys
            .into_iter()
            .map(|key| SpineItem {
                bytes: 1,
                key,
                fullscreen: true,
            })
            .collect();
        Ok(Self::new(
            file_title(path),
            String::new(),
            spine,
            Vec::new(),
            Backing::Cbz(archive),
        ))
    }

    fn open_pdf(path: &Path, factory: &dyn PdfFactory) -> Result<Self> {
        let pdf = factory.open(path)?;
        let count = pdf.page_count();
        if count > 100_000 {
            return Err(Error::Open("PDF 页数超过支持上限".into()));
        }
        let spine = (0..count)
            .map(|page| SpineItem {
                key: page.to_string(),
                bytes: 1,
                fullscreen: false,
            })
            .collect();
        let toc = pdf
            .toc()
            .into_iter()
            .filter(|entry| entry.page < count)
            .map(|entry| TocItem {
                title: entry.title,
                level: entry.level,
                chapter: entry.page as usize,
                fragment: None,
            })
            .collect();
        Ok(Self::new(
            pdf.title(),
            pdf.author(),
            spine,
            toc,
            Backing::Pdf(pdf),
        ))
    }

    pub(crate) fn load(&self, chapter: usize) -> Result<Chapter> {
        let item = self
            .spine
            .get(chapter)
            .ok_or_else(|| Error::PageOutOfRange(chapter.to_string()))?;
        match &self.backing {
            Backing::Epub(zip) => Ok(Chapter::Html(decode_markup(
                &zip.read_bounded(&item.key, crate::dom::MAX_INPUT_BYTES)?,
            ))),
            Backing::Cbz(_) => Ok(Chapter::Image(item.key.clone())),
            Backing::Txt(text) => text.read(chapter).map(Chapter::Text),
            Backing::Mobi(chapters, _) => Ok(Chapter::Html(chapters[chapter].clone())),
            Backing::Pdf(_) => Ok(Chapter::Pdf(chapter as u32)),
        }
    }

    pub(crate) fn resource(&self, key: &str) -> Result<Vec<u8>> {
        match &self.backing {
            Backing::Epub(epub) => epub.read(key),
            Backing::Cbz(zip) => zip.read(key),
            Backing::Mobi(_, assets) => assets
                .get(key)
                .cloned()
                .ok_or_else(|| Error::Open(format!("缺少资源 {key}"))),
            Backing::Txt(..) | Backing::Pdf(_) => Err(Error::Open(format!("缺少资源 {key}"))),
        }
    }

    pub(crate) fn embedded_font(&self, key: &str, limit: usize) -> Result<Vec<u8>> {
        match &self.backing {
            Backing::Epub(epub) => epub.read_bounded(key, limit),
            _ => Err(open_error(format!("找不到内嵌字体 {key}"))),
        }
    }

    pub(crate) fn is_cbz(&self) -> bool {
        matches!(self.backing, Backing::Cbz(_))
    }

    pub(crate) fn pdf(&self) -> Option<&dyn PdfPageBackend> {
        if let Backing::Pdf(pdf) = &self.backing {
            Some(pdf.as_ref())
        } else {
            None
        }
    }

    pub(crate) fn fixed(&self) -> bool {
        matches!(self.backing, Backing::Pdf(_) | Backing::Cbz(_))
    }

    pub(crate) fn target(&self, chapter: usize, href: &str) -> Option<(usize, Option<String>)> {
        split_target(&self.keys, chapter, &self.spine.get(chapter)?.key, href)
    }
}

fn split_target(
    keys: &HashMap<String, usize>,
    current: usize,
    base: &str,
    href: &str,
) -> Option<(usize, Option<String>)> {
    let (path, fragment) = href
        .split_once('#')
        .map_or((href, None), |(p, f)| (p, Some(f)));
    let chapter = if path.is_empty() {
        current
    } else {
        *keys.get(&resource_key(base, path)?)?
    };
    let fragment = fragment.filter(|f| !f.is_empty()).and_then(decode_percent);
    Some((chapter, fragment))
}

pub(crate) fn resource_key(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if uri_scheme(href).is_some() {
        return None;
    }
    let path = decode_percent(href.split(['#', '?']).next()?)?;
    if path.is_empty() || path.contains(['\\', '\0']) || path.starts_with("//") {
        return None;
    }
    let mut parts = Vec::new();
    if !path.starts_with('/') {
        if let Some((parent, _)) = base.rsplit_once('/') {
            parts.extend(parent.split('/').filter(|part| !part.is_empty()));
        }
    }
    for part in path.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub(crate) fn uri_scheme(href: &str) -> Option<&str> {
    let (scheme, _) = href.split_once(':')?;
    let mut bytes = scheme.bytes();
    (bytes.next()?.is_ascii_alphabetic()
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte)))
    .then_some(scheme)
}

fn decode_percent(value: &str) -> Option<String> {
    if !value.contains('%') {
        return Some(value.to_owned());
    }
    let mut input = value.as_bytes().iter().copied();
    let mut output = Vec::with_capacity(value.len());
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = char::from(input.next()?).to_digit(16)?;
            let low = char::from(input.next()?).to_digit(16)?;
            output.push((high * 16 + low) as u8);
        } else {
            output.push(byte);
        }
    }
    String::from_utf8(output).ok()
}

fn decode_markup(bytes: &[u8]) -> String {
    let (data, _, _) = encoding_rs::UTF_8.decode(bytes);
    data.into_owned()
}

fn open_error(error: impl std::fmt::Display) -> Error {
    Error::Open(error.to_string())
}

fn file_title(path: &Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
