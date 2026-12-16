use std::fs::File;
use std::path::Path;

use inkread_engine::{Error, Result};
use inkread_platform::GrayBuffer;
use lopdf::{content::Content, Dictionary, Encoding, LoadOptions, Object, ObjectId, Stream};

use super::open_error;

mod stream;
use stream::decode_stream;

const MAX_PDF_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PDF_STREAM: usize = 8 * 1024 * 1024;
const MAX_PDF_PAGE_CONTENT: usize = 2 * 1024 * 1024;
const MAX_PDF_FONT_MAP: usize = 256 * 1024;
const MAX_PDF_PAGE_TEXT: usize = 256 * 1024;
const MAX_CMAP_TARGET_UNITS: usize = 32;
const MAX_FORM_DEPTH: usize = 8;
/// TJ values at or beyond this cumulative displacement (thousandths of an em)
/// and with a sufficiently large individual adjustment start a new word.
const TJ_WORD_GAP_DRIFT: f32 = 250.0;
const TJ_WORD_GAP_ADJUST: f32 = 150.0;
/// Baseline change, in ems, above which a new text span starts a new line.
const LINE_BREAK_EMS: f32 = 0.5;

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

/// Drop large binary streams that text extraction never reads (images and
/// embedded files). Without this, a scanned 80 MiB PDF keeps the whole image
/// payload resident inside `lopdf::Document` for the lifetime of the book.
fn keep_text_objects(id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    if let Object::Stream(stream) = object {
        let image = stream
            .dict
            .get(b"Subtype")
            .ok()
            .and_then(|value| value.as_name().ok())
            .is_some_and(|name| name == b"Image");
        let embedded = stream.dict.has_type(b"EmbeddedFile");
        if image || embedded {
            return None;
        }
    }
    Some((id, object.clone()))
}

impl PdfFactory for RustPdfFactory {
    fn open(&self, path: &Path) -> Result<Box<dyn PdfPageBackend>> {
        let file = File::open(path).map_err(open_error)?;
        let file_len = file.metadata().map_err(open_error)?.len();
        if file_len > MAX_PDF_BYTES {
            return Err(open_error(format!(
                "PDF 文件超过 {} MiB",
                MAX_PDF_BYTES / (1024 * 1024)
            )));
        }
        drop(file);
        let mut options = LoadOptions::with_max_decompressed_size(MAX_PDF_STREAM);
        // Keep lopdf's damaged-xref recovery for ordinary small files; large
        // files discard image/embedded streams that text extraction never reads.
        if file_len > 1024 * 1024 {
            options.filter = Some(keep_text_objects);
        }
        // Load from the path so lopdf owns the sole file-sized buffer while
        // parsing; no second full copy is kept after `open` returns.
        let document = lopdf::Document::load_with_options(path, options)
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
        let (resource_dict, resource_ids) = self.document.get_page_resources(page)?;
        let resources = Resources {
            dict: resource_dict,
            ids: resource_ids,
        };
        let mut extractor = TextExtractor::new(
            &self.document,
            MAX_PDF_PAGE_CONTENT.saturating_sub(contents.len()),
        );
        extractor.process_operations(&resources, &content.operations)?;
        Ok(extractor.finish())
    }
}

struct Resources<'a> {
    dict: Option<&'a Dictionary>,
    ids: Vec<ObjectId>,
}

impl<'a> Resources<'a> {
    fn for_form(document: &'a lopdf::Document, stream: &'a Stream, parent: &Self) -> Self {
        if let Ok(object) = stream.dict.get(b"Resources") {
            if let Ok((_, resolved)) = document.dereference(object) {
                if let Ok(dict) = resolved.as_dict() {
                    return Self {
                        dict: Some(dict),
                        ids: Vec::new(),
                    };
                }
            }
        }
        Self {
            dict: parent.dict,
            ids: parent.ids.clone(),
        }
    }

    fn lookup(
        &self,
        document: &'a lopdf::Document,
        group: &[u8],
        name: &[u8],
    ) -> Option<(Option<ObjectId>, &'a Object)> {
        if let Some(dict) = self.dict {
            if let Some(found) = lookup_resource(document, dict, group, name) {
                return Some(found);
            }
        }
        for id in &self.ids {
            if let Ok(dict) = document.get_dictionary(*id) {
                if let Some(found) = lookup_resource(document, dict, group, name) {
                    return Some(found);
                }
            }
        }
        None
    }
}

fn lookup_resource<'a>(
    document: &'a lopdf::Document,
    resources: &'a Dictionary,
    group: &[u8],
    name: &[u8],
) -> Option<(Option<ObjectId>, &'a Object)> {
    let group = resources.get(group).ok()?;
    let (_, group) = document.dereference(group).ok()?;
    let group = group.as_dict().ok()?;
    let value = group.get(name).ok()?;
    document.dereference(value).ok()
}

#[derive(Clone, Copy, Debug)]
struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Matrix {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    fn translate(tx: f32, ty: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    fn multiply(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.b * other.c,
            b: self.a * other.b + self.b * other.d,
            c: self.c * other.a + self.d * other.c,
            d: self.c * other.b + self.d * other.d,
            e: self.e * other.a + self.f * other.c + other.e,
            f: self.e * other.b + self.f * other.d + other.f,
        }
    }

    fn point(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    fn vertical_scale(self) -> f32 {
        (self.c * self.c + self.d * self.d).sqrt()
    }
}

#[derive(Clone, Copy)]
struct TextState<'a> {
    font: Option<&'a Dictionary>,
    font_size: f32,
    leading: f32,
    char_spacing: f32,
    word_spacing: f32,
    horizontal_scale: f32,
    rise: f32,
    ctm: Matrix,
}

impl<'a> TextState<'a> {
    fn new() -> Self {
        Self {
            font: None,
            font_size: 0.0,
            leading: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            horizontal_scale: 100.0,
            rise: 0.0,
            ctm: Matrix::IDENTITY,
        }
    }
}

struct TextSpan {
    x: f32,
    y: f32,
    font_size: f32,
    text: String,
    newline_before: bool,
}

struct TextExtractor<'a> {
    document: &'a lopdf::Document,
    budget: usize,
    spans: Vec<TextSpan>,
    state: TextState<'a>,
    stack: Vec<TextState<'a>>,
    tm: Matrix,
    tlm: Matrix,
    pending_newline: bool,
    last_y: Option<f32>,
    last_size: f32,
    encoding: Option<(usize, TextEncoding<'a>)>,
    total_text_bytes: usize,
    form_depth: usize,
    form_stack: Vec<ObjectId>,
}

impl<'a> TextExtractor<'a> {
    fn new(document: &'a lopdf::Document, budget: usize) -> Self {
        Self {
            document,
            budget,
            spans: Vec::new(),
            state: TextState::new(),
            stack: Vec::new(),
            tm: Matrix::IDENTITY,
            tlm: Matrix::IDENTITY,
            pending_newline: false,
            last_y: None,
            last_size: 0.0,
            encoding: None,
            total_text_bytes: 0,
            form_depth: 0,
            form_stack: Vec::new(),
        }
    }

    fn finish(self) -> String {
        let trailing = self.pending_newline;
        render_spans(&self.spans, trailing)
    }

    fn process_operations(
        &mut self,
        resources: &Resources<'a>,
        operations: &[lopdf::content::Operation],
    ) -> lopdf::Result<()> {
        for operation in operations {
            self.process_operation(resources, operation)?;
            if self.total_text_bytes > MAX_PDF_PAGE_TEXT {
                return Err(text_size_error());
            }
        }
        Ok(())
    }

    fn process_operation(
        &mut self,
        resources: &Resources<'a>,
        operation: &lopdf::content::Operation,
    ) -> lopdf::Result<()> {
        let operands = &operation.operands;
        match operation.operator.as_str() {
            "Tf" => {
                let name = operands.first().ok_or_else(invalid_text)?.as_name()?;
                let font = resources
                    .lookup(self.document, b"Font", name)
                    .and_then(|(_, object)| object.as_dict().ok())
                    .ok_or_else(invalid_text)?;
                self.state.font = Some(font);
                if let Some(size) = operands.get(1).and_then(as_number) {
                    self.state.font_size = size;
                }
            }
            "q" => self.stack.push(self.state),
            "Q" => {
                self.state = self.stack.pop().ok_or_else(invalid_text)?;
            }
            "cm" => {
                if let Some(matrix) = parse_matrix(operands) {
                    self.state.ctm = matrix.multiply(self.state.ctm);
                }
            }
            "BT" => {
                self.tm = Matrix::IDENTITY;
                self.tlm = Matrix::IDENTITY;
            }
            "ET" => {
                if !self.spans.is_empty() {
                    self.pending_newline = true;
                }
            }
            "Td" | "TD" => {
                if let (Some(tx), Some(ty)) = (
                    operands.first().and_then(as_number),
                    operands.get(1).and_then(as_number),
                ) {
                    if operation.operator == "TD" {
                        self.state.leading = -ty;
                    }
                    self.move_line(tx, ty);
                }
            }
            "Tm" => {
                if let Some(matrix) = parse_matrix(operands) {
                    self.tlm = matrix;
                    self.tm = matrix;
                }
            }
            "T*" => {
                let leading = self.state.leading;
                self.move_line(0.0, -leading);
                if !self.spans.is_empty() {
                    self.pending_newline = true;
                }
            }
            "TL" => {
                if let Some(leading) = operands.first().and_then(as_number) {
                    self.state.leading = leading;
                }
            }
            "Tc" => {
                if let Some(value) = operands.first().and_then(as_number) {
                    self.state.char_spacing = value;
                }
            }
            "Tw" => {
                if let Some(value) = operands.first().and_then(as_number) {
                    self.state.word_spacing = value;
                }
            }
            "Tz" => {
                if let Some(value) = operands.first().and_then(as_number) {
                    self.state.horizontal_scale = value;
                }
            }
            "Ts" => {
                if let Some(value) = operands.first().and_then(as_number) {
                    self.state.rise = value;
                }
            }
            "Tj" | "TJ" | "'" | "\"" => {
                self.show_text(&operation.operator, operands)?;
            }
            "Do" => {
                let name = operands.first().ok_or_else(invalid_text)?.as_name()?;
                if let Some((id, object)) = resources.lookup(self.document, b"XObject", name) {
                    if let Ok(stream) = object.as_stream() {
                        let is_form = stream
                            .dict
                            .get(b"Subtype")
                            .ok()
                            .and_then(|value| value.as_name().ok())
                            .is_some_and(|subtype| subtype == b"Form");
                        if is_form {
                            self.process_form(resources, id, stream)?;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn move_line(&mut self, tx: f32, ty: f32) {
        let translation = Matrix::translate(tx, ty);
        self.tlm = translation.multiply(self.tlm);
        self.tm = self.tlm;
    }

    fn advance_text(&mut self, dx: f32) {
        if dx != 0.0 {
            let translation = Matrix::translate(dx, 0.0);
            self.tm = translation.multiply(self.tm);
        }
    }

    fn text_origin(&self) -> (f32, f32, f32) {
        let combined = self.tm.multiply(self.state.ctm);
        let (x, y) = combined.point(0.0, self.state.rise);
        let scale = combined.vertical_scale();
        let em = if scale.is_finite() && scale > 0.0 {
            (self.state.font_size * scale).abs()
        } else {
            0.0
        };
        (x, y, em.max(1.0))
    }

    fn encoding_for(&mut self, font: &'a Dictionary) -> lopdf::Result<&TextEncoding<'a>> {
        let key = font as *const Dictionary as usize;
        let replace = !matches!(self.encoding, Some((current, _)) if current == key);
        if replace {
            self.encoding = None;
            let encoding = TextEncoding::new(self.document, font)?;
            self.encoding = Some((key, encoding));
        }
        Ok(&self.encoding.as_ref().expect("encoding just loaded").1)
    }

    fn show_text(&mut self, operator: &str, operands: &[Object]) -> lopdf::Result<()> {
        if matches!(operator, "'" | "\"") {
            if operator == "\"" {
                if let Some(aw) = operands.first().and_then(as_number) {
                    self.state.word_spacing = aw;
                }
                if let Some(ac) = operands.get(1).and_then(as_number) {
                    self.state.char_spacing = ac;
                }
            }
            let leading = self.state.leading;
            self.move_line(0.0, -leading);
            if !self.spans.is_empty() {
                self.pending_newline = true;
            }
        }
        let operand_index = if operator == "\"" { 2 } else { 0 };
        let operand = operands.get(operand_index).ok_or_else(invalid_text)?;
        let font = self.state.font.ok_or_else(invalid_text)?;
        let font_size = self.state.font_size.max(0.0);
        let horizontal_scale = if self.state.horizontal_scale == 0.0 {
            1.0
        } else {
            self.state.horizontal_scale / 100.0
        };
        let char_spacing = self.state.char_spacing;
        let word_spacing = self.state.word_spacing;
        let (origin_x, origin_y, em) = self.text_origin();
        let used_bytes = self.total_text_bytes;
        let mut span = String::new();
        let mut advance = 0.0f32;
        {
            let encoding = self.encoding_for(font)?;
            if operator == "TJ" {
                let values = operand.as_array()?;
                let mut drift = 0.0f32;
                let mut had_chunk = false;
                let mut pending_gap = false;
                for value in values {
                    match value {
                        Object::String(bytes, _) => {
                            let mut chunk = String::new();
                            append_bytes(encoding, bytes, &mut chunk, used_bytes + span.len())?;
                            let mut gap = pending_gap;
                            pending_gap = false;
                            if gap && !span.is_empty() {
                                let ends_space =
                                    span.chars().last().is_some_and(char::is_whitespace);
                                let starts_punct = chunk
                                    .chars()
                                    .next()
                                    .is_some_and(|ch| ch == ' ' || is_closing_punctuation(ch));
                                if ends_space || starts_punct {
                                    gap = false;
                                }
                            }
                            if gap {
                                span.push(' ');
                                drift = 0.0;
                            }
                            span.push_str(&chunk);
                            had_chunk = true;
                            advance += estimate_advance(
                                &chunk,
                                font_size,
                                horizontal_scale,
                                char_spacing,
                                word_spacing,
                            );
                        }
                        Object::Integer(number) => {
                            let number = *number as f32;
                            advance += tj_advance(number, font_size, horizontal_scale);
                            drift -= number;
                            if number < 0.0
                                && -number >= TJ_WORD_GAP_ADJUST
                                && drift >= TJ_WORD_GAP_DRIFT
                                && had_chunk
                            {
                                pending_gap = true;
                            }
                        }
                        Object::Real(number) => {
                            let number = *number as f32;
                            advance += tj_advance(number, font_size, horizontal_scale);
                            drift -= number;
                            if number < 0.0
                                && -number >= TJ_WORD_GAP_ADJUST
                                && drift >= TJ_WORD_GAP_DRIFT
                                && had_chunk
                            {
                                pending_gap = true;
                            }
                        }
                        _ => {}
                    }
                }
            } else {
                let bytes = operand.as_str()?;
                append_bytes(encoding, bytes, &mut span, used_bytes)?;
                advance += estimate_advance(
                    &span,
                    font_size,
                    horizontal_scale,
                    char_spacing,
                    word_spacing,
                );
            }
        }
        self.advance_text(advance);
        if !span.is_empty() {
            if used_bytes + span.len() > MAX_PDF_PAGE_TEXT {
                return Err(text_size_error());
            }
            self.total_text_bytes = used_bytes + span.len();
            self.push_span(span, origin_x, origin_y, em);
        }
        Ok(())
    }

    fn push_span(&mut self, text: String, x: f32, y: f32, font_size: f32) {
        let mut newline_before = false;
        if !self.spans.is_empty() {
            if self.pending_newline {
                newline_before = true;
            } else if let Some(previous_y) = self.last_y {
                let threshold = LINE_BREAK_EMS * self.last_size.max(font_size).max(1.0);
                if (y - previous_y).abs() > threshold {
                    newline_before = true;
                }
            }
        }
        self.pending_newline = false;
        self.spans.push(TextSpan {
            x,
            y,
            font_size,
            text,
            newline_before,
        });
        self.last_y = Some(y);
        self.last_size = font_size;
    }

    fn process_form(
        &mut self,
        parent_resources: &Resources<'a>,
        id: Option<ObjectId>,
        stream: &'a Stream,
    ) -> lopdf::Result<()> {
        if self.form_depth >= MAX_FORM_DEPTH {
            return Ok(());
        }
        if let Some(id) = id {
            if self.form_stack.contains(&id) {
                return Ok(());
            }
        }
        if self.budget == 0 {
            return Err(page_size_error());
        }
        let data =
            decode_stream(self.document, stream, self.budget).map_err(|error| match error {
                lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded {
                    ..
                }) => page_size_error(),
                error => error,
            })?;
        self.budget = self.budget.saturating_sub(data.len());
        let content = Content::decode_strict(&data)?;
        let resources = Resources::for_form(self.document, stream, parent_resources);
        let matrix = stream_matrix(self.document, stream).unwrap_or(Matrix::IDENTITY);
        let saved_state = self.state;
        let saved_tm = self.tm;
        let saved_tlm = self.tlm;
        self.state.ctm = matrix.multiply(self.state.ctm);
        self.tm = Matrix::IDENTITY;
        self.tlm = Matrix::IDENTITY;
        self.form_depth += 1;
        if let Some(id) = id {
            self.form_stack.push(id);
        }
        let result = self.process_operations(&resources, &content.operations);
        if id.is_some() {
            self.form_stack.pop();
        }
        self.form_depth -= 1;
        self.state = saved_state;
        self.tm = saved_tm;
        self.tlm = saved_tlm;
        result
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
}

fn as_number(object: &Object) -> Option<f32> {
    match object {
        Object::Integer(value) => Some(*value as f32),
        Object::Real(value) => Some(*value as f32),
        _ => None,
    }
}

fn parse_matrix(operands: &[Object]) -> Option<Matrix> {
    if operands.len() < 6 {
        return None;
    }
    Some(Matrix {
        a: as_number(&operands[0])?,
        b: as_number(&operands[1])?,
        c: as_number(&operands[2])?,
        d: as_number(&operands[3])?,
        e: as_number(&operands[4])?,
        f: as_number(&operands[5])?,
    })
}

fn stream_matrix(document: &lopdf::Document, stream: &Stream) -> Option<Matrix> {
    let object = stream.dict.get(b"Matrix").ok()?;
    let (_, object) = document.dereference(object).ok()?;
    let values = object.as_array().ok()?;
    parse_matrix(values)
}

fn append_bytes(
    encoding: &TextEncoding<'_>,
    bytes: &[u8],
    output: &mut String,
    used_bytes: usize,
) -> lopdf::Result<()> {
    let remaining = MAX_PDF_PAGE_TEXT.saturating_sub(used_bytes + output.len());
    if bytes.len() > remaining / encoding.max_bytes_per_input {
        return Err(text_size_error());
    }
    encoding.encoding.write_to_string(bytes, output)
}

fn tj_advance(number: f32, font_size: f32, horizontal_scale: f32) -> f32 {
    (-number / 1000.0) * font_size * horizontal_scale
}

fn estimate_advance(
    text: &str,
    font_size: f32,
    horizontal_scale: f32,
    char_spacing: f32,
    word_spacing: f32,
) -> f32 {
    let mut width = 0.0f32;
    for ch in text.chars() {
        width += if ch.is_ascii() { 0.5 } else { 1.0 } * font_size;
        if ch.is_ascii() {
            width += char_spacing;
        }
        if ch == ' ' {
            width += word_spacing;
        }
    }
    width * horizontal_scale
}

fn is_closing_punctuation(ch: char) -> bool {
    matches!(
        ch,
        ',' | '.'
            | ';'
            | ':'
            | '!'
            | '?'
            | ')'
            | ']'
            | '}'
            | '%'
            | '，'
            | '。'
            | '、'
            | '；'
            | '：'
            | '！'
            | '？'
            | '）'
            | '】'
            | '》'
            | '」'
            | '』'
    )
}

fn is_punctuation_only(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_whitespace() || is_closing_punctuation(ch))
}

fn render_spans(spans: &[TextSpan], trailing_newline: bool) -> String {
    if spans.is_empty() {
        return String::new();
    }
    if let Some(columns) = detect_columns(spans) {
        return render_columns(spans, &columns, trailing_newline);
    }
    let mut output = String::new();
    let mut previous: Option<&TextSpan> = None;
    for span in spans {
        let mut newline = span.newline_before;
        if newline
            && is_punctuation_only(&span.text)
            && !output.is_empty()
            && !output.ends_with('\n')
        {
            newline = false;
        }
        if newline && !output.is_empty() {
            if !output.ends_with('\n') {
                output.push('\n');
            }
        } else if let Some(previous) = previous {
            if needs_space_between(previous, span, &output) {
                output.push(' ');
            }
        }
        output.push_str(&span.text);
        previous = Some(span);
    }
    if trailing_newline && !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
    output
}

fn needs_space_between(previous: &TextSpan, next: &TextSpan, output: &str) -> bool {
    if output.is_empty()
        || output.chars().last().is_some_and(char::is_whitespace)
        || next
            .text
            .chars()
            .next()
            .is_some_and(|ch| ch.is_whitespace() || is_closing_punctuation(ch))
        || previous
            .text
            .chars()
            .last()
            .is_some_and(char::is_whitespace)
    {
        return false;
    }
    let size = previous.font_size.max(next.font_size).max(1.0);
    if (next.y - previous.y).abs() > LINE_BREAK_EMS * size {
        return false;
    }
    let estimated_end =
        previous.x + estimate_advance(&previous.text, previous.font_size, 1.0, 0.0, 0.0);
    next.x - estimated_end > 0.25 * size
}

fn detect_columns(spans: &[TextSpan]) -> Option<Vec<Vec<usize>>> {
    let nonempty: Vec<usize> = spans
        .iter()
        .enumerate()
        .filter(|(_, span)| !span.text.trim().is_empty())
        .map(|(index, _)| index)
        .collect();
    if nonempty.len() < 4 {
        return None;
    }
    let mut fonts: Vec<f32> = nonempty
        .iter()
        .map(|&index| spans[index].font_size.max(1.0))
        .collect();
    fonts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median_font = fonts[fonts.len() / 2];
    let x_tolerance = (median_font * 2.0).max(24.0);
    let line_tolerance = (median_font * LINE_BREAK_EMS).max(2.0);

    let mut sorted = nonempty.clone();
    sorted.sort_by(|&a, &b| {
        spans[a]
            .x
            .partial_cmp(&spans[b].x)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut raw_clusters: Vec<(f32, Vec<usize>)> = Vec::new();
    for index in sorted {
        let x = spans[index].x;
        if let Some((representative, members)) = raw_clusters.last_mut() {
            if (x - *representative).abs() <= x_tolerance {
                members.push(index);
                continue;
            }
        }
        raw_clusters.push((x, vec![index]));
    }
    if raw_clusters.len() < 2 {
        return None;
    }

    struct Column {
        x_min: f32,
        x_max: f32,
        y_min: f32,
        y_max: f32,
        spans: Vec<usize>,
    }

    let mut columns: Vec<Column> = Vec::new();
    for (_, members) in raw_clusters {
        if members.len() < 2 {
            continue;
        }
        let mut ys: Vec<f32> = members.iter().map(|&index| spans[index].y).collect();
        ys.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let mut lines = 0;
        let mut last_y = f32::NAN;
        for y in ys {
            if last_y.is_nan() || (y - last_y).abs() > line_tolerance {
                lines += 1;
                last_y = y;
            }
        }
        if lines < 2 {
            continue;
        }
        let x_min = members
            .iter()
            .map(|&index| spans[index].x)
            .fold(f32::INFINITY, f32::min);
        let x_max = members
            .iter()
            .map(|&index| spans[index].x)
            .fold(f32::NEG_INFINITY, f32::max);
        let y_min = members
            .iter()
            .map(|&index| spans[index].y)
            .fold(f32::INFINITY, f32::min);
        let y_max = members
            .iter()
            .map(|&index| spans[index].y)
            .fold(f32::NEG_INFINITY, f32::max);
        columns.push(Column {
            x_min,
            x_max,
            y_min,
            y_max,
            spans: members,
        });
    }
    if columns.len() < 2 {
        return None;
    }
    columns.sort_by(|a, b| {
        a.x_min
            .partial_cmp(&b.x_min)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let minimum_gap = (median_font * 3.0).max(48.0);
    for pair in columns.windows(2) {
        if pair[1].x_min - pair[0].x_max < minimum_gap {
            return None;
        }
        let max_end = pair[0]
            .spans
            .iter()
            .map(|&index| {
                let span = &spans[index];
                span.x + estimate_advance(&span.text, span.font_size, 1.0, 0.0, 0.0)
            })
            .fold(f32::NEG_INFINITY, f32::max);
        if max_end > pair[1].x_min {
            return None;
        }
    }
    let first = &columns[0];
    let second = &columns[1];
    let overlap = first.y_max.min(second.y_max) - first.y_min.max(second.y_min);
    let shorter = (first.y_max - first.y_min).min(second.y_max - second.y_min);
    if overlap <= 0.0 || (shorter > 0.0 && overlap < shorter * 0.5) {
        return None;
    }

    let mut ordered = Vec::with_capacity(columns.len());
    for column in columns {
        let mut members = column.spans;
        members.sort_by(|&a, &b| {
            let y = spans[b]
                .y
                .partial_cmp(&spans[a].y)
                .unwrap_or(std::cmp::Ordering::Equal);
            if (spans[a].y - spans[b].y).abs() <= line_tolerance {
                spans[a]
                    .x
                    .partial_cmp(&spans[b].x)
                    .unwrap_or(std::cmp::Ordering::Equal)
            } else {
                y
            }
        });
        ordered.push(members);
    }
    Some(ordered)
}

fn render_columns(spans: &[TextSpan], columns: &[Vec<usize>], trailing_newline: bool) -> String {
    let mut output = String::new();
    for (column_index, members) in columns.iter().enumerate() {
        let mut previous: Option<usize> = None;
        let mut line_y = 0.0f32;
        for &index in members {
            let span = &spans[index];
            let mut new_line = false;
            if let Some(previous_index) = previous {
                let previous_span = &spans[previous_index];
                let tolerance = (LINE_BREAK_EMS
                    * previous_span.font_size.max(span.font_size).max(1.0))
                .max(2.0);
                if (span.y - line_y).abs() > tolerance {
                    new_line = true;
                }
            } else if column_index > 0 && !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            if new_line {
                if !output.ends_with('\n') {
                    output.push('\n');
                }
                line_y = span.y;
            } else if previous.is_none() {
                line_y = span.y;
            } else if let Some(previous_index) = previous {
                if needs_space_between(&spans[previous_index], span, &output) {
                    output.push(' ');
                }
            }
            output.push_str(&span.text);
            previous = Some(index);
        }
    }
    if trailing_newline && !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
    output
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
