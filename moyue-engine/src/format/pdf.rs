use std::fs::File;
use std::io::Read;
use std::path::Path;

use inkread_engine::{Error, Result};
use inkread_platform::GrayBuffer;
use lopdf::{content::Content, Dictionary, Encoding, LoadOptions, Object, ObjectId};

use super::open_error;

mod stream;
use stream::decode_stream;

const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PDF_STREAM: usize = 8 * 1024 * 1024;
const MAX_PDF_PAGE_CONTENT: usize = 2 * 1024 * 1024;
const MAX_PDF_FONT_MAP: usize = 256 * 1024;
const MAX_PDF_PAGE_TEXT: usize = 256 * 1024;
const MAX_CMAP_TARGET_UNITS: usize = 32;

/// Navigation entry produced by a PDF provider.
pub struct PdfTocEntry {
    /// Display label.
    pub title: String,
    /// Nesting level from zero.
    pub level: u32,
    /// Target page from zero.
    pub page: u32,
}

/// An open fixed-layout PDF independent of the ebook pagination backend.
pub trait PdfPageBackend: Send + Sync {
    /// Return the fixed page count.
    fn page_count(&self) -> u32;

    /// Return the title if present in the document.
    fn title(&self) -> String {
        String::new()
    }

    /// Return the author if present in the document.
    fn author(&self) -> String {
        String::new()
    }

    /// Return the flattened outline.
    fn toc(&self) -> Vec<PdfTocEntry> {
        Vec::new()
    }

    /// Extract text for a zero-based page.
    fn page_text(&self, page: u32) -> Result<String>;

    /// Return the page's natural `(width, height)` in points if known.
    fn page_dimensions(&self, _page: u32) -> Option<(f32, f32)> {
        None
    }

    /// Draw a zero-based page into an existing viewport.
    ///
    /// Return false to request text or placeholder rendering for the page.
    fn render_page(&self, _page: u32, _buffer: &mut GrayBuffer) -> Result<bool> {
        Ok(false)
    }
}

/// Opens a PDF using an application-provided backend.
pub trait PdfFactory: Send + Sync {
    /// Open a PDF and return its fixed page provider.
    fn open(&self, path: &Path) -> Result<Box<dyn PdfPageBackend>>;
}

/// Pure Rust PDF metadata, outline and text fallback.
#[derive(Default)]
pub struct RustPdfFactory;

struct RustPdf {
    document: lopdf::Document,
    pages: Vec<ObjectId>,
    title: String,
    author: String,
}

impl PdfFactory for RustPdfFactory {
    fn open(&self, path: &Path) -> Result<Box<dyn PdfPageBackend>> {
        let file = File::open(path).map_err(open_error)?;
        if file.metadata().map_err(open_error)?.len() > MAX_PDF_BYTES {
            return Err(open_error("PDF 文件超过 64 MiB"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_PDF_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(open_error)?;
        if bytes.len() as u64 > MAX_PDF_BYTES {
            return Err(open_error("PDF 文件超过 64 MiB"));
        }
        let options = LoadOptions::with_max_decompressed_size(MAX_PDF_STREAM);
        let document = lopdf::Document::load_mem_with_options(&bytes, options)
            .map_err(|error| open_error(format!("PDF 解析失败：{error}")))?;
        if document.is_encrypted() {
            return Err(Error::Open("PDF 需要密码".into()));
        }
        let pages: Vec<_> = document.page_iter().take(100_001).collect();
        if pages.len() > 100_000 {
            return Err(open_error("PDF 页数超过支持上限"));
        }
        let info = document.trailer.get(b"Info").ok().and_then(|object| {
            object
                .as_dict()
                .ok()
                .or_else(|| document.get_dictionary(object.as_reference().ok()?).ok())
        });
        let read = |key: &[u8]| {
            info.and_then(|dict| dict.get(key).ok())
                .and_then(|value| lopdf::decode_text_string(value).ok())
                .unwrap_or_default()
        };
        let title = read(b"Title");
        let author = read(b"Author");
        Ok(Box::new(RustPdf {
            document,
            pages,
            title,
            author,
        }))
    }
}

impl PdfPageBackend for RustPdf {
    fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn author(&self) -> String {
        self.author.clone()
    }

    fn toc(&self) -> Vec<PdfTocEntry> {
        self.document.get_toc().ok().map_or_else(Vec::new, |toc| {
            toc.toc
                .into_iter()
                .map(|entry| PdfTocEntry {
                    title: entry.title,
                    level: entry.level.saturating_sub(1) as u32,
                    page: entry.page.saturating_sub(1) as u32,
                })
                .collect()
        })
    }

    fn page_dimensions(&self, page: u32) -> Option<(f32, f32)> {
        let id = *self.pages.get(page as usize)?;
        self.extract_dimensions(id)
    }

    fn page_text(&self, page: u32) -> Result<String> {
        let id = *self
            .pages
            .get(page as usize)
            .ok_or_else(|| Error::PageOutOfRange(page.to_string()))?;
        self.extract_text(id).map_err(|error| {
            let detail = match error {
                lopdf::Error::Decompress(error) => error.to_string(),
                lopdf::Error::Parse(error) => error.to_string(),
                error => error.to_string(),
            };
            Error::Render(format!("PDF 第 {} 页文字提取失败：{detail}", page + 1))
        })
    }
}

impl RustPdf {
    fn extract_dimensions(&self, page: ObjectId) -> Option<(f32, f32)> {
        let mut current = Some(page);
        let mut box_rect = None;
        let mut rotate = 0i64;
        let mut has_rotate = false;
        for _ in 0..16 {
            let Some(id) = current else { break };
            let Ok(dict) = self.document.get_dictionary(id) else {
                break;
            };
            if box_rect.is_none() {
                for key in [b"CropBox".as_slice(), b"MediaBox".as_slice()] {
                    if let Ok(obj) = dict.get(key) {
                        let resolved = self
                            .document
                            .dereference(obj)
                            .map(|(_, o)| o)
                            .unwrap_or(obj);
                        if let Ok(arr) = resolved.as_array() {
                            if arr.len() == 4 {
                                let num = |o: &Object| -> Option<f32> {
                                    match o {
                                        Object::Integer(v) => Some(*v as f32),
                                        Object::Real(v) => Some(*v as f32),
                                        _ => None,
                                    }
                                };
                                if let (Some(x0), Some(y0), Some(x1), Some(y1)) =
                                    (num(&arr[0]), num(&arr[1]), num(&arr[2]), num(&arr[3]))
                                {
                                    let w = (x1 - x0).abs();
                                    let h = (y1 - y0).abs();
                                    if w > 0.0 && h > 0.0 {
                                        box_rect = Some((w, h));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !has_rotate {
                if let Ok(obj) = dict.get(b"Rotate") {
                    let resolved = self
                        .document
                        .dereference(obj)
                        .map(|(_, o)| o)
                        .unwrap_or(obj);
                    if let Ok(deg) = resolved.as_i64() {
                        rotate = deg.rem_euclid(360);
                        has_rotate = true;
                    }
                }
            }
            if box_rect.is_some() && has_rotate {
                break;
            }
            current = dict.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
        }
        let (w, h) = box_rect?;
        if rotate == 90 || rotate == 270 {
            Some((h, w))
        } else {
            Some((w, h))
        }
    }

    fn extract_text(&self, page: ObjectId) -> lopdf::Result<String> {
        let mut contents = Vec::new();
        let dictionary = self.document.get_dictionary(page)?;
        if let Ok(entry) = dictionary.get(b"Contents") {
            let (_, object) = self.document.dereference(entry)?;
            let streams = match object {
                Object::Null => &[],
                Object::Array(streams) => streams.as_slice(),
                stream => std::slice::from_ref(stream),
            };
            for entry in streams {
                let (_, object) = self.document.dereference(entry)?;
                let stream = object.as_stream()?;
                let remaining = MAX_PDF_PAGE_CONTENT
                    .checked_sub(contents.len() + 1)
                    .ok_or_else(page_size_error)?;
                let data =
                    decode_stream(&self.document, stream, remaining).map_err(
                        |error| match error {
                            lopdf::Error::Decompress(
                                lopdf::DecompressError::MemoryLimitExceeded { .. },
                            ) => page_size_error(),
                            error => error,
                        },
                    )?;
                contents.extend(data);
                contents.push(b'\n');
            }
        }
        let content = Content::decode_strict(&contents)?;
        let fonts = self.document.get_page_fonts(page)?;
        let mut encoding = None;
        let mut active_font = None;
        let mut loaded_font = None;
        let mut graphics_stack = Vec::new();
        let mut text = String::new();
        for operation in &content.operations {
            let operands = &operation.operands;
            match operation.operator.as_str() {
                "Tf" => {
                    let name = operands.first().ok_or_else(invalid_text)?.as_name()?;
                    active_font = Some(name);
                }
                "q" => graphics_stack.push(active_font),
                "Q" => {
                    active_font = graphics_stack.pop().ok_or_else(invalid_text)?;
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let name = active_font.ok_or_else(invalid_text)?;
                    if loaded_font != Some(name) {
                        let font = fonts.get(name).ok_or_else(invalid_text)?;
                        // Drop the old CMap before parsing a different font.
                        drop(encoding.take());
                        encoding = Some(TextEncoding::new(&self.document, font)?);
                        loaded_font = Some(name);
                    }
                    let encoding = encoding.as_ref().ok_or_else(invalid_text)?;
                    if matches!(operation.operator.as_str(), "'" | "\"") && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    let index = if operation.operator == "\"" { 2 } else { 0 };
                    let operand = operands.get(index).ok_or_else(invalid_text)?;
                    if operation.operator == "TJ" {
                        for value in operand.as_array()? {
                            match value {
                                Object::String(bytes, _) => encoding.append(bytes, &mut text)?,
                                Object::Integer(n) if *n < -100 => text.push(' '),
                                Object::Real(n) if *n < -100.0 => text.push(' '),
                                _ => {}
                            }
                            if text.len() > MAX_PDF_PAGE_TEXT {
                                return Err(text_size_error());
                            }
                        }
                        text.push(' ');
                    } else {
                        encoding.append(operand.as_str()?, &mut text)?;
                    }
                }
                "T*" | "ET" if !text.ends_with('\n') => text.push('\n'),
                _ => {}
            }
            if text.len() > MAX_PDF_PAGE_TEXT {
                return Err(text_size_error());
            }
        }
        Ok(text)
    }
}

struct TextEncoding<'a> {
    encoding: Encoding<'a>,
    max_bytes_per_input: usize,
}

impl<'a> TextEncoding<'a> {
    fn new(document: &'a lopdf::Document, font: &'a Dictionary) -> lopdf::Result<Self> {
        let mut max_bytes_per_input = 4;
        let encoding = if font.has(b"ToUnicode") {
            let stream = font.get_deref(b"ToUnicode", document)?.as_stream()?;
            let cmap = decode_stream(document, stream, MAX_PDF_FONT_MAP)?;
            // Every destination in a ToUnicode map is a hexadecimal UTF-16BE string.
            // Bound its width before lopdf can expand range entries or decode operands.
            for span in cmap.split(|&byte| byte == b'<').skip(1) {
                let Some(end) = span.iter().position(|&byte| byte == b'>') else {
                    continue;
                };
                let hex = &span[..end];
                if !hex
                    .iter()
                    .all(|byte| byte.is_ascii_hexdigit() || byte.is_ascii_whitespace())
                {
                    continue;
                }
                let digits = hex.iter().filter(|byte| byte.is_ascii_hexdigit()).count();
                let units = digits.div_ceil(4);
                if units > MAX_CMAP_TARGET_UNITS {
                    return Err(lopdf::Error::Syntax(
                        "PDF ToUnicode 单个映射超过 32 个 UTF-16 单元".into(),
                    ));
                }
                max_bytes_per_input = max_bytes_per_input.max(units * 3);
            }
            // Parse the verified bytes, so the font path never decodes the filters again.
            let mut decoded_font = Dictionary::new();
            for key in [b"Type".as_slice(), b"Subtype", b"Encoding"] {
                if let Ok(value) = font.get(key) {
                    decoded_font.set(key, value.clone());
                }
            }
            decoded_font.set(b"ToUnicode", lopdf::Stream::new(Dictionary::new(), cmap));
            let Encoding::UnicodeMapEncoding(cmap) =
                decoded_font.get_font_encoding_with_limit(document, MAX_PDF_FONT_MAP)?
            else {
                return Err(lopdf::Error::Syntax("无效的 PDF ToUnicode 映射".into()));
            };
            Encoding::UnicodeMapEncoding(cmap)
        } else {
            font.get_font_encoding_with_limit(document, MAX_PDF_FONT_MAP)?
        };
        if !matches!(encoding, Encoding::UnicodeMapEncoding(_)) {
            max_bytes_per_input = 4;
        }
        Ok(Self {
            encoding,
            max_bytes_per_input,
        })
    }

    fn append(&self, bytes: &[u8], text: &mut String) -> lopdf::Result<()> {
        let remaining = MAX_PDF_PAGE_TEXT.saturating_sub(text.len());
        if bytes.len() > remaining / self.max_bytes_per_input {
            return Err(text_size_error());
        }
        self.encoding.write_to_string(bytes, text)
    }
}

fn page_size_error() -> lopdf::Error {
    lopdf::DecompressError::MemoryLimitExceeded {
        limit: MAX_PDF_PAGE_CONTENT,
    }
    .into()
}

fn invalid_text() -> lopdf::Error {
    lopdf::Error::Syntax("无效的 PDF 文字或字体引用".into())
}

fn text_size_error() -> lopdf::Error {
    lopdf::Error::Syntax("PDF 单页提取文字超过 256 KiB".into())
}
