//! MOBI, PalmDOC and KF8 (AZW3) books.
//!
//! The Palm database is decoded into virtual spine items at open. The engine
//! parses these HTML fragments and paginates them on demand. KF8 uses the
//! SKEL/FRAG index tables to rebuild XHTML from the raw markup flow.
//!
//! Supported: uncompressed, PalmDOC and HUFF/CDIC text records; EXTH title and
//! author; MOBI 7 page-break shards; KF8 flows, CSS flows shared with the CSS
//! cascade, skeleton/fragment assembly, NCX labels and depth; `recindex` and
//! `kindle:embed` image rewriting to stable `images/NNNNN.ext` keys.
//!
//! Not supported: DRM/encrypted books, embedded fonts and SVG flow resources,
//! MOBI 7 `filepos` links, and fixed-layout/print-replica rendering.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use inkread_engine::{Error, Result};

use super::{Book, TocItem};

/// Refuse absurdly large files before allocating.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Cap for a single record after decompression.
const MAX_RECORD_BYTES: usize = 128 * 1024 * 1024;
/// Cap for one virtual chapter.
const MAX_CHAPTER_BYTES: usize = 512 * 1024;
/// Cap for one embedded resource.
const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;
/// Cap for all embedded resources kept in memory.
const MAX_ASSETS_TOTAL: usize = 256 * 1024 * 1024;
/// Cap for the number of entries in a generated table of contents.
const MAX_TOC_ITEMS: usize = 8192;
/// Cap for nested index walks.
const MAX_TOC_DEPTH: u32 = 32;

const COMPRESSION_NONE: u16 = 1;
const COMPRESSION_PALMDOC: u16 = 2;
const COMPRESSION_HUFFCDIC: u16 = 17480;

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn open_error(message: impl Into<String>) -> Error {
    Error::Open(message.into())
}

/// A Palm database: the file bytes plus the record offset table.
struct PalmDb {
    data: Vec<u8>,
    records: Vec<(usize, usize)>,
    name: String,
}

impl PalmDb {
    fn parse(data: Vec<u8>) -> Result<Self> {
        let count = u16_at(&data, 76).ok_or_else(|| open_error("PalmDB 文件头不完整"))? as usize;
        if count == 0 {
            return Err(open_error("PalmDB 没有记录"));
        }
        if count > 20_000 {
            return Err(open_error("PalmDB 记录数异常"));
        }
        let table_end = 78usize
            .checked_add(
                count
                    .checked_mul(8)
                    .ok_or_else(|| open_error("PalmDB 记录数溢出"))?,
            )
            .ok_or_else(|| open_error("PalmDB 记录表溢出"))?;
        if table_end > data.len() {
            return Err(open_error("PalmDB 记录表超出文件"));
        }
        let mut offsets = Vec::with_capacity(count + 1);
        for index in 0..count {
            let offset = u32_at(&data, 78 + index * 8)
                .ok_or_else(|| open_error("PalmDB 记录表损坏"))? as usize;
            if offset < table_end || offset > data.len() {
                return Err(open_error("PalmDB 记录偏移无效"));
            }
            offsets.push(offset);
        }
        offsets.push(data.len());
        let mut records = Vec::with_capacity(count);
        for pair in offsets.windows(2) {
            if pair[1] < pair[0] {
                return Err(open_error("PalmDB 记录偏移未排序"));
            }
            records.push((pair[0], pair[1]));
        }
        let name = data
            .get(..32)
            .map(|bytes| {
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                decode_cp1252(&bytes[..end])
            })
            .unwrap_or_default();
        Ok(Self {
            data,
            records,
            name,
        })
    }

    fn record(&self, index: usize) -> Option<&[u8]> {
        let (start, end) = *self.records.get(index)?;
        self.data.get(start..end)
    }

    fn record_count(&self) -> usize {
        self.records.len()
    }
}

/// The PalmDOC/MOBI header fields we need.
#[derive(Clone, Debug)]
struct Header {
    compression: u16,
    text_length: u32,
    text_records: usize,
    encrypted: bool,
    encoding: u32,
    version: u32,
    title_offset: usize,
    title_length: usize,
    first_resource: Option<usize>,
    exth_flags: u32,
    extra_flags: u16,
    mobi_length: usize,
    min_version: u32,
    kf8_boundary: Option<usize>,
    fdst: Option<usize>,
    fragment: Option<usize>,
    skeleton: Option<usize>,
    ncx: Option<usize>,
    huff_offset: Option<usize>,
    huff_count: usize,
}

impl Header {
    fn parse(record: &[u8]) -> Result<Self> {
        if record.len() < 16 {
            return Err(open_error("MOBI 头记录不完整"));
        }
        let compression = u16_at(record, 0).ok_or_else(|| open_error("MOBI 压缩方式缺失"))?;
        let text_length = u32_at(record, 4).ok_or_else(|| open_error("MOBI 文本长度缺失"))?;
        let text_records = u16_at(record, 8).ok_or_else(|| open_error("MOBI 记录数缺失"))? as usize;
        let encrypted = u16_at(record, 12).unwrap_or(0) != 0;
        let mut header = Header {
            compression,
            text_length,
            text_records,
            encrypted,
            encoding: 1252,
            version: 0,
            title_offset: 0,
            title_length: 0,
            first_resource: None,
            exth_flags: 0,
            extra_flags: 0,
            mobi_length: 0,
            min_version: 0,
            kf8_boundary: None,
            fdst: None,
            fragment: None,
            skeleton: None,
            ncx: None,
            huff_offset: None,
            huff_count: 0,
        };
        if record.get(16..20) != Some(b"MOBI") {
            return Ok(header);
        }
        let mobi_length = u32_at(record, 20).ok_or_else(|| open_error("MOBI 头长度缺失"))? as usize;
        let header_end = 16usize
            .checked_add(mobi_length)
            .ok_or_else(|| open_error("MOBI 头长度溢出"))?;
        if header_end > record.len() {
            return Err(open_error("MOBI 头超出记录"));
        }
        header.mobi_length = mobi_length;
        if header_end >= 32 {
            header.encoding = u32_at(record, 28).unwrap_or(1252);
        }
        if header_end >= 40 {
            header.version = u32_at(record, 36).unwrap_or(0);
        }
        if header_end >= 92 {
            header.title_offset = u32_at(record, 84).unwrap_or(0) as usize;
            header.title_length = u32_at(record, 88).unwrap_or(0) as usize;
        }
        if header_end >= 108 {
            header.min_version = u32_at(record, 104).unwrap_or(0);
        }
        if header_end >= 120 {
            header.huff_offset = u32_at(record, 112)
                .filter(|&n| n != u32::MAX)
                .map(|n| n as usize);
            header.huff_count = u32_at(record, 116).unwrap_or(0) as usize;
        }
        if header_end >= 112 {
            header.first_resource = u32_at(record, 108)
                .filter(|&n| n != 0 && n != u32::MAX)
                .map(|n| n as usize);
        }
        if header_end >= 132 {
            header.exth_flags = u32_at(record, 128).unwrap_or(0);
        }
        if mobi_length >= 0xe4 && header_end >= 244 && header.min_version >= 5 {
            header.extra_flags = u16_at(record, 242).unwrap_or(0);
        }
        if header_end >= 0xc4 {
            header.fdst = u32_at(record, 0xc0)
                .filter(|&n| n != u32::MAX)
                .map(|n| n as usize);
        }
        if header_end >= 0xf8 {
            header.ncx = u32_at(record, 0xf4)
                .filter(|&n| n != u32::MAX)
                .map(|n| n as usize);
        }
        if header_end >= 0xfc {
            header.fragment = u32_at(record, 0xf8)
                .filter(|&n| n != 0 && n != u32::MAX)
                .map(|n| n as usize);
        }
        if header_end >= 0x100 {
            header.skeleton = u32_at(record, 0xfc)
                .filter(|&n| n != 0 && n != u32::MAX)
                .map(|n| n as usize);
        }
        if header.title_length > 0
            && header
                .title_offset
                .checked_add(header.title_length)
                .is_none_or(|end| end > record.len())
        {
            header.title_offset = 0;
            header.title_length = 0;
        }
        if header.exth_flags & 0x40 != 0 {
            let exth = record.get(header_end..).unwrap_or_default();
            let exth_length = u32_at(exth, 4).unwrap_or(0) as usize;
            if let Some(exth) = exth.get(..exth_length.max(12)) {
                let count = u32_at(exth, 8).unwrap_or(0) as usize;
                let mut offset = 12usize;
                for _ in 0..count.min(1024) {
                    let (Some(kind), Some(length)) =
                        (u32_at(exth, offset), u32_at(exth, offset + 4))
                    else {
                        break;
                    };
                    let Some(end) = offset.checked_add(length as usize) else {
                        break;
                    };
                    let Some(value) = exth.get(offset + 8..end) else {
                        break;
                    };
                    match kind {
                        503 | 100 if !value.is_empty() => {}
                        121 => {
                            header.kf8_boundary = u32_at(value, 0)
                                .filter(|&n| n != u32::MAX)
                                .map(|n| n as usize);
                        }
                        _ => {}
                    }
                    if end <= offset {
                        break;
                    }
                    offset = end;
                }
            }
        }
        Ok(header)
    }

    fn is_kf8(&self) -> bool {
        self.version >= 8
    }
}

fn cp1252_char(byte: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039,
        0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014,
        0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178,
    ];
    match byte {
        0x80..=0x9f => char::from_u32(HIGH[(byte - 0x80) as usize] as u32).unwrap_or('?'),
        _ => byte as char,
    }
}

fn decode_cp1252(bytes: &[u8]) -> String {
    bytes.iter().copied().map(cp1252_char).collect()
}

fn decode(bytes: &[u8], encoding: u32) -> String {
    if encoding == 65001 {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        decode_cp1252(bytes)
    }
}

fn decoded_len(bytes: &[u8], encoding: u32) -> usize {
    if encoding == 65001 {
        bytes.len()
    } else {
        bytes.iter().map(|&byte| cp1252_char(byte).len_utf8()).sum()
    }
}

fn decode_kf8(bytes: Vec<u8>, encoding: u32, decoded_len: usize) -> Result<String> {
    if encoding == 65001 {
        String::from_utf8(bytes).map_err(|_| open_error("KF8 章节不是合法 UTF-8"))
    } else {
        let mut decoded = String::with_capacity(decoded_len);
        decoded.extend(bytes.into_iter().map(cp1252_char));
        Ok(decoded)
    }
}

/// Decompress a PalmDOC LZ77 record into `out`.
fn palmdoc_decompress(src: &[u8], out: &mut Vec<u8>, limit: usize) -> Result<()> {
    let mut index = 0;
    while index < src.len() {
        let byte = src[index];
        index += 1;
        match byte {
            0x01..=0x08 => {
                let end = (index + byte as usize).min(src.len());
                reserve_text(out, end - index, limit)?;
                out.extend_from_slice(&src[index..end]);
                index = end;
            }
            0x80..=0xbf => {
                let Some(&next) = src.get(index) else {
                    break;
                };
                index += 1;
                let pair = ((byte as usize) << 8) | next as usize;
                let distance = (pair >> 3) & 0x7ff;
                let length = (pair & 7) + 3;
                if distance == 0 || distance > out.len() {
                    continue;
                }
                reserve_text(out, length, limit)?;
                let start = out.len() - distance;
                for offset in 0..length {
                    let value = out[start + offset];
                    out.push(value);
                }
            }
            0xc0..=0xff => {
                reserve_text(out, 2, limit)?;
                out.push(b' ');
                out.push(byte ^ 0x80);
            }
            _ => {
                reserve_text(out, 1, limit)?;
                out.push(byte);
            }
        }
    }
    Ok(())
}

fn reserve_text(out: &mut Vec<u8>, count: usize, limit: usize) -> Result<()> {
    let length = out.len().saturating_add(count);
    if length > limit {
        return Err(open_error(format!("MOBI 正文解压超过 {limit} 字节")));
    }
    if length > out.capacity() {
        let capacity = out.capacity().saturating_mul(2).max(length).min(limit);
        out.reserve_exact(capacity - out.len());
    }
    Ok(())
}

/// Size of the trailing entries at the end of a text record.
pub(super) fn trailing_size(record: &[u8], flags: u16) -> usize {
    let mut size = 0usize;
    let mut bits = flags >> 1;
    while bits != 0 {
        if bits & 1 != 0 {
            let end = record.len().saturating_sub(size);
            let (mut value, mut shift, mut position) = (0usize, 0u32, end);
            while position > 0 {
                let byte = record[position - 1];
                position -= 1;
                value |= ((byte & 0x7f) as usize) << shift;
                shift += 7;
                if byte & 0x80 != 0 || shift >= 28 {
                    break;
                }
            }
            size = size.saturating_add(value).min(record.len());
        }
        bits >>= 1;
    }
    if flags & 1 != 0 {
        if let Some(&byte) = record
            .len()
            .checked_sub(size + 1)
            .and_then(|i| record.get(i))
        {
            size += (byte & 3) as usize + 1;
        }
    }
    size.min(record.len())
}

fn read_book(path: &Path) -> Result<Vec<u8>> {
    let read_error = |error| open_error(format!("读取书籍失败：{error}"));
    let file = File::open(path).map_err(read_error)?;
    let len = file.metadata().map_err(read_error)?.len();
    if len > MAX_FILE_BYTES {
        return Err(open_error("书籍文件过大"));
    }
    let mut data = Vec::with_capacity(len as usize);
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(read_error)?;
    if data.len() as u64 > MAX_FILE_BYTES {
        return Err(open_error("书籍文件过大"));
    }
    Ok(data)
}

fn palm_book(data: &[u8]) -> bool {
    matches!(data.get(60..68), Some(b"BOOKMOBI") | Some(b"TEXtREAd"))
}

/// Open a MOBI, PalmDOC or KF8 book.
pub(super) fn open(path: &Path, prefer_kf8: bool) -> Result<Book> {
    let data = read_book(path)?;
    if !palm_book(&data) {
        return Err(open_error("不是 Mobipocket 书籍"));
    }
    let db = PalmDb::parse(data)?;
    let first_record = db.record(0).ok_or_else(|| open_error("MOBI 缺少头记录"))?;
    let first = Header::parse(first_record)?;
    if first.encrypted {
        return Err(open_error("DRM 加密的 MOBI/KF8 不受支持"));
    }
    let joint = if first.version < 8 {
        first
            .kf8_boundary
            .filter(|&boundary| boundary > 0 && boundary < db.record_count())
            .and_then(|boundary| {
                if is_kf8_header(db.record(boundary).unwrap_or_default()) {
                    Some(boundary)
                } else if is_kf8_header(db.record(boundary + 1).unwrap_or_default()) {
                    Some(boundary + 1)
                } else {
                    None
                }
            })
    } else {
        None
    };
    let selected = if first.version >= 8 {
        0
    } else if prefer_kf8 {
        joint.unwrap_or(0)
    } else {
        0
    };
    let header_record = db
        .record(selected)
        .ok_or_else(|| open_error("MOBI 头记录越界"))?;
    let header = Header::parse(header_record)?;
    if header.encrypted {
        return Err(open_error("DRM 加密的 MOBI/KF8 不受支持"));
    }
    if header.is_kf8() {
        return kf8::open_book(&db, &header, selected);
    }
    mobi7::open_book(&db, &header, &first, selected)
}

fn is_kf8_header(record: &[u8]) -> bool {
    record.get(16..20) == Some(b"MOBI") && u32_at(record, 36).is_some_and(|version| version >= 8)
}

fn header_title(record: &[u8], header: &Header) -> Option<String> {
    if header.title_length == 0 {
        return None;
    }
    let end = header.title_offset.checked_add(header.title_length)?;
    let bytes = record.get(header.title_offset..end)?;
    let title = decode(bytes, header.encoding)
        .trim_matches('\0')
        .trim()
        .to_owned();
    (!title.is_empty()).then_some(title)
}

fn exth_metadata(
    db: &PalmDb,
    header: &Header,
    selected: usize,
) -> (Option<String>, Option<String>) {
    let mut title = None;
    let mut author = None;
    let Some(record) = db.record(selected) else {
        return (title, author);
    };
    if header.exth_flags & 0x40 == 0 {
        return (title, author);
    }
    let start = 16usize.saturating_add(header.mobi_length);
    let Some(exth) = record.get(start..) else {
        return (title, author);
    };
    if exth.get(..4) != Some(b"EXTH") {
        return (title, author);
    }
    let length = u32_at(exth, 4).unwrap_or(0) as usize;
    let Some(exth) = exth.get(..length.max(12)) else {
        return (title, author);
    };
    let count = u32_at(exth, 8).unwrap_or(0) as usize;
    let mut offset = 12usize;
    for _ in 0..count.min(1024) {
        let (Some(kind), Some(size)) = (u32_at(exth, offset), u32_at(exth, offset + 4)) else {
            break;
        };
        let Some(end) = offset.checked_add(size as usize) else {
            break;
        };
        let Some(value) = exth.get(offset + 8..end) else {
            break;
        };
        if !value.is_empty() {
            let text = decode(value, header.encoding)
                .trim_matches('\0')
                .trim()
                .to_owned();
            if !text.is_empty() {
                match kind {
                    100 => author = Some(text),
                    503 => title = Some(text),
                    _ => {}
                }
            }
        }
        if end <= offset {
            break;
        }
        offset = end;
    }
    (title, author)
}

fn book_metadata(
    db: &PalmDb,
    header: &Header,
    first: &Header,
    selected: usize,
    fallback: &str,
) -> (String, String) {
    let (exth_title, exth_author) = exth_metadata(db, header, selected);
    let (first_title, first_author) = if selected != 0 {
        exth_metadata(db, first, 0)
    } else {
        (None, None)
    };
    let record_title = db
        .record(selected)
        .and_then(|record| header_title(record, header));
    let first_header_title = if selected != 0 {
        db.record(0).and_then(|record| header_title(record, first))
    } else {
        None
    };
    let title = exth_title
        .or(record_title)
        .or(first_title)
        .or(first_header_title)
        .unwrap_or_else(|| fallback.to_owned());
    let author = exth_author.or(first_author).unwrap_or_default();
    (title, author)
}

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len().min(256));
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_entities(&out)
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let Some(end) = rest.find(';').filter(|&end| end <= 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix('#')
                .and_then(|number| {
                    number
                        .strip_prefix('x')
                        .or_else(|| number.strip_prefix('X'))
                        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                        .or_else(|| number.parse::<u32>().ok())
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.len() > 512 {
            break;
        }
    }
    out
}

fn first_heading(html: &str) -> Option<(String, u32)> {
    let bytes = html.as_bytes();
    let mut index = 0;
    while index + 3 < bytes.len() {
        let Some(found) = find_ci(html, "<h", index) else {
            break;
        };
        let level = bytes.get(found + 2).copied()?;
        let after = bytes.get(found + 3).copied();
        if !(b'1'..=b'6').contains(&level) || !matches!(after, Some(b'>') | Some(b' ')) {
            index = found + 2;
            continue;
        }
        let Some(open_end) = html[found..].find('>').map(|offset| found + offset) else {
            break;
        };
        let close_start = find_ci(html, &format!("</h{}", level as char), open_end + 1)
            .and_then(|close| html[close..].find('>').map(|offset| close + offset));
        let Some(close_start) = close_start else {
            break;
        };
        let text = collapse_whitespace(&strip_tags(&html[open_end + 1..close_start]));
        if !text.is_empty() {
            return Some((text, u32::from(level - b'1')));
        }
        index = close_start + 1;
    }
    None
}

fn find_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || from >= haystack.len() || needle.len() > haystack.len() {
        return None;
    }
    let last = haystack.len() - needle.len();
    for start in from..=last {
        let matches = haystack[start..start + needle.len()]
            .iter()
            .zip(needle)
            .all(|(left, right)| left.eq_ignore_ascii_case(right));
        if matches {
            return Some(start);
        }
    }
    None
}

fn image_extension(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if data.starts_with(b"\x89PNG") {
        Some("png")
    } else if data.starts_with(b"GIF8") {
        Some("gif")
    } else if data.starts_with(b"BM") {
        Some("bmp")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// Resources after the text records, in record order. `image_keys[n - 1]`
/// is the key used by MOBI `recindex`/KF8 `kindle:embed` number `n`.
struct Resources {
    assets: HashMap<String, Vec<u8>>,
    image_keys: Vec<Option<String>>,
    total: usize,
}

fn collect_resources(db: &PalmDb, first: usize, last: Option<usize>) -> Resources {
    let mut resources = Resources {
        assets: HashMap::new(),
        image_keys: Vec::new(),
        total: 0,
    };
    let end = last.unwrap_or(db.record_count()).min(db.record_count());
    if first >= end {
        return resources;
    }
    for (index, record_index) in (first..end).enumerate() {
        let Some(record) = db.record(record_index) else {
            break;
        };
        let recindex = index + 1;
        if let Some(extension) = image_extension(record) {
            if record.len() > MAX_ASSET_BYTES
                || resources.total.saturating_add(record.len()) > MAX_ASSETS_TOTAL
            {
                resources.image_keys.push(None);
                continue;
            }
            let key = format!("images/{recindex:05}.{extension}");
            resources.total += record.len();
            resources.assets.insert(key.clone(), record.to_vec());
            resources.image_keys.push(Some(key));
        } else {
            resources.image_keys.push(None);
        }
    }
    resources
}

fn rewrite_recindex(html: &str, image_keys: &[Option<String>]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = find_ci(rest, "<img", 0) {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>').map(|end| start + end) else {
            out.push_str(&rest[start..]);
            return out;
        };
        let tag = &rest[start..=end];
        out.push_str(&rewrite_img_tag(tag, image_keys));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn rewrite_img_tag(tag: &str, image_keys: &[Option<String>]) -> String {
    let Some(attr) = find_ci(tag, "recindex", 0) else {
        return tag.to_owned();
    };
    let Some(eq) = tag[attr..].find('=').map(|offset| attr + offset) else {
        return tag.to_owned();
    };
    let mut value_start = eq + 1;
    let bytes = tag.as_bytes();
    while bytes.get(value_start).is_some_and(u8::is_ascii_whitespace) {
        value_start += 1;
    }
    let quote = bytes
        .get(value_start)
        .copied()
        .filter(|byte| *byte == b'"' || *byte == b'\'');
    if quote.is_some() {
        value_start += 1;
    }
    let value_end = tag[value_start..]
        .find(|ch: char| !ch.is_ascii_digit())
        .map(|offset| value_start + offset)
        .unwrap_or(tag.len());
    let Ok(number) = tag[value_start..value_end].parse::<usize>() else {
        return tag.to_owned();
    };
    let Some(key) = number
        .checked_sub(1)
        .and_then(|index| image_keys.get(index))
        .and_then(Option::as_deref)
    else {
        return tag.to_owned();
    };
    let mut end = value_end;
    if quote.is_some() && bytes.get(end) == quote.as_ref() {
        end += 1;
    }
    let mut replacement = String::with_capacity(tag.len() + key.len());
    replacement.push_str(&tag[..attr]);
    replacement.push_str("src=\"");
    replacement.push_str(key);
    replacement.push('"');
    replacement.push_str(&tag[end..]);
    replacement
}

fn chapter_title(html: &str, index: usize, cjk: bool) -> (String, u32) {
    first_heading(html).unwrap_or_else(|| {
        if cjk {
            (format!("第 {} 章", index + 1), 0)
        } else {
            (format!("Chapter {}", index + 1), 0)
        }
    })
}

fn build_toc(chapters: &[(String, String)], cjk: bool) -> Vec<TocItem> {
    chapters
        .iter()
        .enumerate()
        .take(MAX_TOC_ITEMS)
        .map(|(index, (_, html))| {
            let (title, level) = chapter_title(html, index, cjk);
            TocItem {
                title,
                level,
                chapter: index,
                fragment: None,
            }
        })
        .collect()
}

/// Split plain or HTML text into bounded virtual chapters at page breaks,
/// falling back to heading and paragraph boundaries.
fn split_text(text: &str, max_bytes: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut position = 0;
    while let Some(start) = find_ci(text, "<mbp:pagebreak", position) {
        let Some(close) = text[start..].find('>').map(|offset| start + offset) else {
            break;
        };
        let piece = text[position..start].trim();
        if !piece.is_empty() {
            pieces.push(piece.to_owned());
        }
        position = close + 1;
    }
    let tail = text[position..].trim();
    if !tail.is_empty() {
        pieces.push(tail.to_owned());
    }
    if pieces.is_empty() {
        pieces.push(text.trim().to_owned());
    }
    let mut out = Vec::new();
    for piece in pieces {
        if piece.len() <= max_bytes {
            out.push(piece);
        } else {
            out.extend(bounded_split(&piece, max_bytes));
        }
    }
    out.retain(|piece| !piece.trim().is_empty());
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn bounded_split(text: &str, max_bytes: usize) -> Vec<String> {
    let mut shards = Vec::new();
    let mut rest = text;
    while rest.len() > max_bytes.max(4) {
        let (shard, tail) = rest.split_at(shard_end(rest, max_bytes));
        shards.push(shard.to_owned());
        rest = tail;
    }
    shards.push(rest.to_owned());
    shards
}

fn shard_end(text: &str, max_bytes: usize) -> usize {
    if text.len() <= max_bytes.max(4) {
        return text.len();
    }
    let limit = text.floor_char_boundary(max_bytes.max(4));
    text[..limit]
        .rfind('\n')
        .map(|offset| offset + 1)
        .or_else(|| text[..limit].rfind("</p>").map(|offset| offset + 4))
        .unwrap_or(limit)
}

fn wrap_html(body: &str) -> String {
    if find_ci(body, "<html", 0).is_some() {
        body.to_owned()
    } else {
        format!("<html><body>{body}</body></html>")
    }
}

fn text_bytes(db: &PalmDb, header: &Header, selected: usize) -> Result<Vec<u8>> {
    let decompressor = Decompressor::new(db, header, selected)?;
    let mut out = Vec::new();
    let limit = if header.is_kf8() {
        kf8::MAX_BOOK_OUTPUT_BYTES
    } else {
        MAX_RECORD_BYTES
    };
    let start = selected + 1;
    for index in 0..header.text_records {
        let record = db
            .record(start + index)
            .ok_or_else(|| open_error("MOBI 文本记录越界"))?;
        let trim = trailing_size(record, header.extra_flags);
        let body = record
            .get(..record.len().saturating_sub(trim))
            .unwrap_or(record);
        decompressor.decompress(body, &mut out, limit)?;
    }
    let length = header.text_length as usize;
    if out.len() > length {
        out.truncate(length);
    }
    Ok(out)
}

fn file_stem_from_db(db: &PalmDb) -> String {
    if db.name.is_empty() {
        "MOBI".to_owned()
    } else {
        db.name.clone()
    }
}

mod mobi7 {
    use super::*;

    pub(super) fn open_book(
        db: &PalmDb,
        header: &Header,
        first: &Header,
        selected: usize,
    ) -> Result<Book> {
        let (title, author) = book_metadata(db, header, first, selected, &file_stem_from_db(db));
        let cjk = has_cjk(&title);
        let text = text_bytes(db, header, selected)?;
        let decoded = decode(&text, header.encoding);
        let first_resource = header
            .first_resource
            .filter(|&index| index > selected && index < db.record_count())
            .unwrap_or_else(|| selected + 1 + header.text_records);
        let resources = collect_resources(db, first_resource.max(selected + 1), None);
        let palm = db.data.get(60..68) == Some(b"TEXtREAd");
        let mut chapters = Vec::new();
        if palm {
            let escaped = escape_html(&decoded);
            chapters.push((
                "palmdoc-0000.html".to_owned(),
                wrap_html(&format!("<pre>{escaped}</pre>")),
            ));
        } else {
            for (index, piece) in split_text(&decoded, MAX_CHAPTER_BYTES)
                .into_iter()
                .enumerate()
            {
                let html = rewrite_recindex(&wrap_html(&piece), &resources.image_keys);
                chapters.push((format!("part{index:04}.html"), html));
            }
        }
        if chapters.is_empty() {
            return Err(open_error("MOBI 没有正文"));
        }
        let toc = build_toc(&chapters, cjk);
        Ok(Book::html_parts(
            title,
            author,
            chapters,
            resources.assets,
            toc,
            Vec::new(),
        ))
    }

    fn escape_html(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
}

enum Decompressor {
    None,
    PalmDoc,
    Huff(HuffCdic),
}

impl Decompressor {
    fn new(db: &PalmDb, header: &Header, selected: usize) -> Result<Self> {
        match header.compression {
            COMPRESSION_NONE => Ok(Self::None),
            COMPRESSION_PALMDOC => Ok(Self::PalmDoc),
            COMPRESSION_HUFFCDIC => Ok(Self::Huff(HuffCdic::load(db, header, selected)?)),
            other => Err(open_error(format!("未知的 MOBI 压缩方式：{other}"))),
        }
    }

    fn decompress(&self, body: &[u8], out: &mut Vec<u8>, limit: usize) -> Result<()> {
        match self {
            Self::None => {
                reserve_text(out, body.len(), limit)?;
                out.extend_from_slice(body);
                Ok(())
            }
            Self::PalmDoc => palmdoc_decompress(body, out, limit),
            Self::Huff(huff) => huff.decompress(body, out, limit, 0),
        }
    }
}

struct HuffCdic {
    dict1: Vec<(u32, bool, u32)>,
    mincode: Vec<u32>,
    maxcode: Vec<u32>,
    phrases: Vec<Phrase>,
}

struct Phrase {
    bytes: Vec<u8>,
    compressed: bool,
}

impl HuffCdic {
    fn load(db: &PalmDb, header: &Header, selected: usize) -> Result<Self> {
        let offset = header
            .huff_offset
            .ok_or_else(|| open_error("HUFF 记录偏移缺失"))?;
        let count = header.huff_count.max(1);
        if count > 1024 {
            return Err(open_error("HUFF 记录数异常"));
        }
        let first = db
            .record(selected + offset)
            .ok_or_else(|| open_error("HUFF 记录越界"))?;
        let (dict1, mincode, maxcode) = parse_huff(first)?;
        let mut phrases = Vec::new();
        for index in 1..count {
            let record = db
                .record(selected + offset + index)
                .ok_or_else(|| open_error("CDIC 记录越界"))?;
            parse_cdic(record, &mut phrases)?;
        }
        if phrases.is_empty() {
            return Err(open_error("CDIC 词典为空"));
        }
        Ok(Self {
            dict1,
            mincode,
            maxcode,
            phrases,
        })
    }

    fn decompress(&self, body: &[u8], out: &mut Vec<u8>, limit: usize, depth: u32) -> Result<()> {
        if depth > 16 {
            return Err(open_error("CDIC 词典递归过深"));
        }
        let mut bits_left = (body.len() * 8) as i64;
        let mut position = 0usize;
        let mut window = huff_window(body, position);
        let mut available: i32 = 32;
        loop {
            if available <= 0 {
                position += 4;
                window = huff_window(body, position);
                available += 32;
            }
            let code = ((window >> available) & 0xffff_ffff) as u32;
            let (mut codelen, terminal, mut maxcode) = self
                .dict1
                .get((code >> 24) as usize)
                .copied()
                .ok_or_else(|| open_error("HUFF 首级表越界"))?;
            if !terminal {
                while codelen <= 32
                    && self
                        .mincode
                        .get(codelen as usize)
                        .is_some_and(|&min| code < min)
                {
                    codelen += 1;
                }
                maxcode = *self
                    .maxcode
                    .get(codelen as usize)
                    .ok_or_else(|| open_error("HUFF 码长越界"))?;
            }
            if codelen == 0 || codelen > 32 {
                return Err(open_error("HUFF 码长无效"));
            }
            available -= codelen as i32;
            bits_left -= codelen as i64;
            if bits_left < 0 {
                break;
            }
            let value = (maxcode.wrapping_sub(code)) >> (32 - codelen);
            let phrase = self
                .phrases
                .get(value as usize)
                .ok_or_else(|| open_error("CDIC 词典索引越界"))?;
            if phrase.compressed {
                self.decompress(&phrase.bytes, out, limit, depth + 1)?;
            } else {
                reserve_text(out, phrase.bytes.len(), limit)?;
                out.extend_from_slice(&phrase.bytes);
            }
        }
        Ok(())
    }
}

fn huff_window(bytes: &[u8], offset: usize) -> u64 {
    let mut padded = [0; 8];
    let slice = bytes.get(offset..).unwrap_or_default();
    let length = slice.len().min(padded.len());
    padded[..length].copy_from_slice(&slice[..length]);
    u64::from_be_bytes(padded)
}

type HuffTables = (Vec<(u32, bool, u32)>, Vec<u32>, Vec<u32>);

fn parse_huff(record: &[u8]) -> Result<HuffTables> {
    if record.get(..8) != Some(b"HUFF\x00\x00\x00\x18") {
        return Err(open_error("HUFF 记录头无效"));
    }
    let offset1 = u32_at(record, 8).ok_or_else(|| open_error("HUFF 表 1 偏移缺失"))? as usize;
    let offset2 = u32_at(record, 12).ok_or_else(|| open_error("HUFF 表 2 偏移缺失"))? as usize;
    let table1 = record
        .get(offset1..offset1 + 1024)
        .ok_or_else(|| open_error("HUFF 表 1 越界"))?;
    let table2 = record
        .get(offset2..offset2 + 256)
        .ok_or_else(|| open_error("HUFF 表 2 越界"))?;
    let mut dict1 = Vec::with_capacity(256);
    for index in 0..256 {
        let value = u32_at(table1, index * 4).ok_or_else(|| open_error("HUFF 表 1 损坏"))?;
        let codelen = value & 0x1f;
        let terminal = value & 0x80 != 0;
        let maxcode = value >> 8;
        if codelen == 0 || codelen > 32 {
            return Err(open_error("HUFF 码长无效"));
        }
        let maxcode = maxcode
            .checked_add(1)
            .and_then(|value| value.checked_shl(32 - codelen))
            .ok_or_else(|| open_error("HUFF 最大码溢出"))?
            .wrapping_sub(1);
        dict1.push((codelen, terminal, maxcode));
    }
    let mut mincode = vec![0u32; 33];
    let mut maxcode = vec![0u32; 33];
    for codelen in 1..=32usize {
        let min = u32_at(table2, (codelen - 1) * 8).ok_or_else(|| open_error("HUFF 表 2 损坏"))?;
        let max =
            u32_at(table2, (codelen - 1) * 8 + 4).ok_or_else(|| open_error("HUFF 表 2 损坏"))?;
        mincode[codelen] = min
            .checked_shl((32 - codelen) as u32)
            .ok_or_else(|| open_error("HUFF 最小编码溢出"))?;
        maxcode[codelen] = max
            .checked_add(1)
            .and_then(|value| value.checked_shl((32 - codelen) as u32))
            .ok_or_else(|| open_error("HUFF 最大编码溢出"))?
            .wrapping_sub(1);
    }
    Ok((dict1, mincode, maxcode))
}

fn parse_cdic(record: &[u8], phrases: &mut Vec<Phrase>) -> Result<()> {
    if record.get(..8) != Some(b"CDIC\x00\x00\x00\x10") {
        return Err(open_error("CDIC 记录头无效"));
    }
    let total = u32_at(record, 8).ok_or_else(|| open_error("CDIC 短语数缺失"))? as usize;
    let bits = u32_at(record, 12).ok_or_else(|| open_error("CDIC 位数缺失"))?;
    if bits > 20 {
        return Err(open_error("CDIC 位数异常"));
    }
    let capacity = 1usize << bits;
    let count = capacity.min(total.saturating_sub(phrases.len()));
    if count > 65536 {
        return Err(open_error("CDIC 短语数异常"));
    }
    let table = record
        .get(16..16 + count * 2)
        .ok_or_else(|| open_error("CDIC 偏移表越界"))?;
    for index in 0..count {
        let offset = u16_at(table, index * 2).ok_or_else(|| open_error("CDIC 偏移损坏"))? as usize;
        let header = 16usize
            .checked_add(offset)
            .ok_or_else(|| open_error("CDIC 偏移溢出"))?;
        let length = u16_at(record, header).ok_or_else(|| open_error("CDIC 短语长度越界"))?;
        let compressed = length & 0x8000 == 0;
        let length = (length & 0x7fff) as usize;
        let bytes = record
            .get(header + 2..header + 2 + length)
            .ok_or_else(|| open_error("CDIC 短语越界"))?
            .to_vec();
        phrases.push(Phrase { bytes, compressed });
    }
    Ok(())
}

mod kf8 {
    use std::borrow::Cow;
    use std::collections::HashSet;
    use std::ops::Range;
    use std::sync::Arc;

    use super::*;

    /// Cap for one reconstructed chapter, checked before its bytes are copied.
    pub(super) const MAX_CHAPTER_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
    /// Cap for the reconstructed markup of the whole book.
    pub(super) const MAX_BOOK_OUTPUT_BYTES: usize = 64 * 1024 * 1024;
    /// Cap for the shared CSS flows kept for the cascade.
    const MAX_SHARED_CSS_BYTES: usize = 4 * 1024 * 1024;

    pub(super) struct IndexEntry {
        key: Vec<u8>,
        tags: HashMap<u8, Vec<usize>>,
    }

    impl IndexEntry {
        fn value(&self, tag: u8, index: usize) -> Option<usize> {
            self.tags.get(&tag)?.get(index).copied()
        }
    }

    pub(super) struct Index {
        entries: Vec<IndexEntry>,
        strings: Vec<Vec<u8>>,
    }

    impl Index {
        fn string(&self, offset: usize, encoding: u32) -> Option<String> {
            let record = self.strings.get(offset >> 16)?;
            let mut bytes = record.get(offset & 0xffff..)?;
            let length = read_vint(&mut bytes)?;
            Some(decode(bytes.get(..length)?, encoding))
        }
    }

    pub(super) struct Assembly {
        pub(super) chapters: Vec<(String, String)>,
        pub(super) ranges: Vec<(usize, usize, usize)>,
        pub(super) fragments: Vec<Range<usize>>,
    }

    pub(super) fn open_book(db: &PalmDb, header: &Header, selected: usize) -> Result<Book> {
        let first = if selected != 0 {
            db.record(0).and_then(|record| Header::parse(record).ok())
        } else {
            None
        };
        let first = first.as_ref().unwrap_or(header);
        let (title, author) = book_metadata(db, header, first, selected, &file_stem_from_db(db));
        let cjk = has_cjk(&title);
        let mut raw = text_bytes(db, header, selected)?;
        if raw.is_empty() {
            return Err(open_error("KF8 正文为空"));
        }
        let flows = flow_ranges(db, header, selected, raw.len());
        // CSS flows stay in the book and are handed to the cascade verbatim.
        // They are never copied into chapter markup, so the shared bytes are
        // allocated exactly once regardless of the chapter count.
        let styles = shared_styles(&raw, &flows, header.encoding)?;
        let records: Vec<&[u8]> = (selected..db.record_count())
            .filter_map(|index| db.record(index))
            .collect();
        let Assembly {
            mut chapters,
            ranges,
            fragments: fragment_ranges,
        } = match (header.skeleton, header.fragment) {
            (Some(skeleton), fragment) => {
                let skeletons =
                    read_index(&records, skeleton).ok_or_else(|| open_error("KF8 骨架索引损坏"))?;
                let fragments = match fragment {
                    Some(index) => {
                        read_index(&records, index).ok_or_else(|| open_error("KF8 片段索引损坏"))?
                    }
                    None => Index {
                        entries: Vec::new(),
                        strings: Vec::new(),
                    },
                };
                assemble(
                    &raw,
                    flows.first().cloned().unwrap_or(0..raw.len()),
                    &skeletons,
                    &fragments,
                    header.encoding,
                )?
            }
            (None, Some(_)) => return Err(open_error("KF8 缺少骨架索引")),
            (None, None) => {
                if let Some(body) = flows.first() {
                    raw.truncate(body.end);
                    raw.drain(..body.start);
                }
                Assembly {
                    chapters: loose_chapters(raw, header.encoding)?,
                    ranges: Vec::new(),
                    fragments: Vec::new(),
                }
            }
        };
        if chapters.is_empty() {
            return Err(open_error("KF8 没有可读的正文"));
        }

        let resources = resources_for(db, header, selected);
        let mut total = 0;
        let budgets = Budgets::default();
        for (_, html) in &mut chapters {
            if let Some(rewritten) =
                prepare_chapter(html, &resources.image_keys, &mut total, budgets)?
            {
                *html = rewritten;
            }
        }

        let mut toc = header
            .ncx
            .filter(|&index| index < records.len())
            .and_then(|index| read_index(&records, index))
            .map(|index| toc_from_index(&index, header.encoding, &ranges, &fragment_ranges))
            .unwrap_or_default();
        if toc.is_empty() {
            toc = build_toc(&chapters, cjk);
        }
        toc.truncate(MAX_TOC_ITEMS);
        Ok(Book::html_parts(
            title,
            author,
            chapters,
            resources.assets,
            toc,
            styles,
        ))
    }

    /// Collect the book CSS flows in their original order.
    fn shared_styles(raw: &[u8], flows: &[Range<usize>], encoding: u32) -> Result<Vec<Arc<str>>> {
        let mut styles = Vec::new();
        let mut total = 0usize;
        for range in flows.iter().skip(1) {
            let Some(bytes) = raw.get(range.clone()) else {
                continue;
            };
            if bytes
                .windows(4)
                .any(|window| window.eq_ignore_ascii_case(b"<svg"))
                || !(bytes.contains(&b'{')
                    || bytes
                        .iter()
                        .find(|&&byte| !byte.is_ascii_whitespace() && byte != 0)
                        == Some(&b'@'))
            {
                continue;
            }
            let size = decoded_len(bytes, encoding);
            if total + size > MAX_SHARED_CSS_BYTES {
                return Err(open_error("KF8 样式超出预算"));
            }
            let text = if encoding == 65001 {
                Cow::Borrowed(
                    std::str::from_utf8(bytes).map_err(|_| open_error("KF8 样式不是合法 UTF-8"))?,
                )
            } else {
                let mut text = String::with_capacity(size);
                text.extend(bytes.iter().copied().map(cp1252_char));
                Cow::Owned(text)
            };
            let text = text.trim_matches(|ch: char| ch == '\0' || ch.is_whitespace());
            total += text.len();
            styles.push(Arc::<str>::from(text));
        }
        Ok(styles)
    }

    fn resources_for(db: &PalmDb, header: &Header, selected: usize) -> Resources {
        let fallback = selected + 1 + header.text_records;
        let first = header
            .first_resource
            .filter(|&index| index > selected && index < db.record_count())
            .unwrap_or(fallback);
        collect_resources(db, first.min(db.record_count()), None)
    }

    fn flow_ranges(
        db: &PalmDb,
        header: &Header,
        selected: usize,
        length: usize,
    ) -> Vec<Range<usize>> {
        if let Some(index) = header.fdst {
            if let Some(record) = db.record(selected + index) {
                if let Some(ranges) = parse_fdst(record, length) {
                    if !ranges.is_empty() {
                        return ranges;
                    }
                }
            }
        }
        std::iter::once(0..length).collect()
    }

    fn parse_fdst(record: &[u8], length: usize) -> Option<Vec<Range<usize>>> {
        if record.get(..4) != Some(b"FDST") {
            return None;
        }
        let count = u32_at(record, 8)? as usize;
        if count <= 1 || count > 1024 {
            return None;
        }
        let start = u32_at(record, 4)
            .map(|value| value as usize)
            .filter(|&value| {
                value >= 12
                    && value
                        .checked_add(count * 8)
                        .is_some_and(|end| end <= record.len())
            })
            .unwrap_or(12);
        let table = record.get(start..start + count * 8)?;
        let mut ranges = Vec::with_capacity(count);
        let mut previous = 0usize;
        for index in 0..count {
            let begin = u32_at(table, index * 8)? as usize;
            let end = u32_at(table, index * 8 + 4)? as usize;
            if begin < previous || begin > end || end > length {
                return None;
            }
            previous = end;
            ranges.push(begin..end);
        }
        Some(ranges)
    }

    /// Output budgets for one reconstructed book.
    #[derive(Clone, Copy)]
    pub(super) struct Budgets {
        pub(super) chapter: usize,
        pub(super) book: usize,
    }

    impl Default for Budgets {
        fn default() -> Self {
            Self {
                chapter: MAX_CHAPTER_OUTPUT_BYTES,
                book: MAX_BOOK_OUTPUT_BYTES,
            }
        }
    }

    impl Budgets {
        fn check(self, total: usize, chapter: usize) -> Result<usize> {
            if chapter > self.chapter {
                return Err(open_error("KF8 单章输出超出预算"));
            }
            total
                .checked_add(chapter)
                .filter(|&bytes| bytes <= self.book)
                .ok_or_else(|| open_error("KF8 整书输出超出预算"))
        }
    }

    pub(super) fn assemble(
        raw: &[u8],
        flow: Range<usize>,
        skeletons: &Index,
        fragments: &Index,
        encoding: u32,
    ) -> Result<Assembly> {
        assemble_with_budgets(
            raw,
            flow,
            skeletons,
            fragments,
            encoding,
            Budgets::default(),
        )
    }

    pub(super) fn assemble_with_budgets(
        raw: &[u8],
        flow: Range<usize>,
        skeletons: &Index,
        fragments: &Index,
        encoding: u32,
        budgets: Budgets,
    ) -> Result<Assembly> {
        let mut chapters = Vec::new();
        let mut ranges = Vec::new();
        let mut fragment_ranges = Vec::new();
        let mut used = HashSet::new();
        let mut next_fragment = 0usize;
        let mut previous_end = flow.start;
        let mut total_output = 0usize;
        if skeletons.entries.len() > MAX_TOC_ITEMS {
            return Err(open_error("KF8 章节数超出上限"));
        }
        for (number, skeleton) in skeletons.entries.iter().enumerate() {
            let relative = skeleton
                .value(6, 0)
                .ok_or_else(|| open_error("KF8 骨架偏移缺失"))?;
            let length = skeleton
                .value(6, 1)
                .ok_or_else(|| open_error("KF8 骨架长度缺失"))?;
            let start = flow
                .start
                .checked_add(relative)
                .ok_or_else(|| open_error("KF8 骨架偏移溢出"))?;
            let mut source = start
                .checked_add(length)
                .ok_or_else(|| open_error("KF8 骨架长度溢出"))?;
            if start < previous_end {
                return Err(open_error("KF8 骨架范围重叠"));
            }
            let skeleton_bytes = raw
                .get(start..source)
                .filter(|_| source <= flow.end)
                .ok_or_else(|| open_error("KF8 骨架超出正文范围"))?;
            let mut raw_len = length;
            let mut chapter_bytes = decoded_len(skeleton_bytes, encoding);
            budgets.check(total_output, chapter_bytes)?;
            let fragment_count = skeleton.value(1, 0).unwrap_or(0);
            let end_fragment = next_fragment
                .checked_add(fragment_count)
                .ok_or_else(|| open_error("KF8 片段数溢出"))?;
            let fragments = fragments
                .entries
                .get(next_fragment..end_fragment)
                .ok_or_else(|| open_error("KF8 片段索引越界"))?;
            let mut inserts = Vec::new();
            for fragment in fragments {
                if fragment.value(3, 0) != Some(number) {
                    return Err(open_error("KF8 片段归属不一致"));
                }
                let insert = std::str::from_utf8(&fragment.key)
                    .ok()
                    .and_then(|key| key.parse::<usize>().ok())
                    .and_then(|offset| offset.checked_sub(relative))
                    .filter(|&offset| offset <= raw_len)
                    .ok_or_else(|| open_error("KF8 片段插入位置越界"))?;
                // The source bytes immediately follow the skeleton and its
                // preceding fragments. Tag 6's first value is an insertion
                // hint inside the destination element, not a source offset.
                let length = fragment
                    .value(6, 1)
                    .ok_or_else(|| open_error("KF8 片段长度缺失"))?;
                let end = source
                    .checked_add(length)
                    .ok_or_else(|| open_error("KF8 片段长度溢出"))?;
                let bytes = raw
                    .get(source..end)
                    .filter(|_| end <= flow.end)
                    .ok_or_else(|| open_error("KF8 片段超出正文范围"))?;
                chapter_bytes += decoded_len(bytes, encoding);
                budgets.check(total_output, chapter_bytes)?;
                raw_len += length;
                inserts.push((insert, bytes));
                fragment_ranges.push(source..end);
                ranges.push((source, end, chapters.len()));
                source = end;
            }
            next_fragment = end_fragment;
            total_output = budgets.check(total_output, chapter_bytes)?;
            let mut assembled = Vec::with_capacity(raw_len);
            assembled.extend_from_slice(skeleton_bytes);
            for (insert, bytes) in inserts {
                assembled.splice(insert..insert, bytes.iter().copied());
            }
            let name = String::from_utf8_lossy(&skeleton.key);
            let mut key = name
                .rsplit('/')
                .next()
                .filter(|name| !name.is_empty())
                .map(|name| name.to_owned())
                .unwrap_or_else(|| format!("part{number:04}.xhtml"));
            if !key.to_ascii_lowercase().ends_with(".xhtml")
                && !key.to_ascii_lowercase().ends_with(".html")
            {
                key.push_str(".xhtml");
            }
            if !used.insert(key.clone()) {
                key = format!("part{number:04}-{key}");
                used.insert(key.clone());
            }
            let text = decode_kf8(assembled, encoding, chapter_bytes)?;
            chapters.push((key, text));
            ranges.push((start, source, chapters.len() - 1));
            previous_end = source;
        }
        if next_fragment != fragments.entries.len() || chapters.is_empty() {
            return Err(open_error("KF8 骨架与片段索引不一致"));
        }
        ranges.sort_by_key(|(start, _, _)| *start);
        Ok(Assembly {
            chapters,
            ranges,
            fragments: fragment_ranges,
        })
    }

    fn loose_chapters(raw: Vec<u8>, encoding: u32) -> Result<Vec<(String, String)>> {
        let chapter_bytes = decoded_len(&raw, encoding);
        if chapter_bytes > MAX_BOOK_OUTPUT_BYTES {
            return Err(open_error("KF8 整书输出超出预算"));
        }
        let text = decode_kf8(raw, encoding, chapter_bytes)?;
        let html = find_ci(&text, "<html", 0).is_some();
        let mut remaining = text.as_str();
        let mut chapters = Vec::new();
        let mut total = 0;
        while !remaining.is_empty() {
            let (piece, rest) = if html {
                let Some(start) = find_ci(remaining, "<html", 0) else {
                    break;
                };
                let end = find_ci(remaining, "</html>", start)
                    .map_or(remaining.len(), |end| end + "</html>".len());
                (&remaining[start..end], &remaining[end..])
            } else if let Some((start, end)) =
                find_ci(remaining, "<mbp:pagebreak", 0).and_then(|start| {
                    remaining[start..]
                        .find('>')
                        .map(|end| (start, start + end + 1))
                })
            {
                (&remaining[..start], &remaining[end..])
            } else {
                (remaining, "")
            };
            remaining = rest;
            let mut piece = piece.trim();
            while !piece.is_empty() {
                let end = shard_end(piece, MAX_CHAPTER_OUTPUT_BYTES - HTML_WRAPPER_BYTES);
                let (chapter, rest) = piece.split_at(end);
                piece = rest;
                if chapters.len() == MAX_TOC_ITEMS {
                    return Err(open_error("KF8 章节数超出上限"));
                }
                total = Budgets::default().check(total, chapter.len())?;
                chapters.push((
                    format!("part{:04}.xhtml", chapters.len()),
                    chapter.to_owned(),
                ));
            }
        }
        Ok(chapters)
    }

    pub(super) fn toc_from_index(
        index: &Index,
        encoding: u32,
        ranges: &[(usize, usize, usize)],
        fragments: &[Range<usize>],
    ) -> Vec<TocItem> {
        let mut toc = Vec::new();
        for entry in &index.entries {
            let Some(title) = entry
                .value(3, 0)
                .and_then(|offset| index.string(offset, encoding))
            else {
                continue;
            };
            let title = collapse_whitespace(&decode_entities(&title));
            if title.is_empty() {
                continue;
            }
            let source = entry
                .value(6, 0)
                .zip(entry.value(6, 1))
                .and_then(|(fid, offset)| {
                    let range = fragments.get(fid)?;
                    range.start.checked_add(offset)
                })
                .or_else(|| entry.value(1, 0));
            let Some(source) = source else {
                continue;
            };
            let Some(chapter) = chapter_at(ranges, source) else {
                continue;
            };
            toc.push(TocItem {
                title,
                level: entry.value(4, 0).unwrap_or(0).min(MAX_TOC_DEPTH as usize) as u32,
                chapter,
                fragment: None,
            });
            if toc.len() >= MAX_TOC_ITEMS {
                break;
            }
        }
        toc
    }

    fn chapter_at(ranges: &[(usize, usize, usize)], position: usize) -> Option<usize> {
        let mut low = 0usize;
        let mut high = ranges.len();
        while low < high {
            let middle = (low + high) / 2;
            if ranges[middle].0 <= position {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let index = low.checked_sub(1)?;
        let (start, end, chapter) = ranges[index];
        (position >= start && position < end).then_some(chapter)
    }

    pub(super) fn read_index(records: &[&[u8]], number: usize) -> Option<Index> {
        let meta = *records.get(number)?;
        if meta.get(..4) != Some(b"INDX") {
            return None;
        }
        let start = u32_at(meta, 4)? as usize;
        let tagx = meta.get(start..)?;
        if tagx.get(..4) != Some(b"TAGX") {
            return None;
        }
        let controls = u32_at(tagx, 8)? as usize;
        if controls == 0 || controls > 4 {
            return None;
        }
        let descriptors_end = u32_at(tagx, 4)? as usize;
        let bytes = tagx.get(12..descriptors_end)?;
        if bytes.len() % 4 != 0 || bytes.len() > 256 {
            return None;
        }
        let mut descriptors = Vec::with_capacity(bytes.len() / 4);
        let mut descriptor = 0usize;
        while descriptor + 4 <= bytes.len() {
            descriptors.push([
                bytes[descriptor],
                bytes[descriptor + 1],
                bytes[descriptor + 2],
                bytes[descriptor + 3],
            ]);
            descriptor += 4;
        }
        let data_count = u32_at(meta, 24)? as usize;
        let (data, rest) = records.get(number + 1..)?.split_at_checked(data_count)?;
        let string_count = u32_at(meta, 52)? as usize;
        let strings: Vec<Vec<u8>> = rest
            .iter()
            .take(string_count)
            .map(|record| record.to_vec())
            .collect();
        let mut entries = Vec::new();
        for record in data {
            if record.get(..4) != Some(b"INDX") {
                return None;
            }
            let table_offset = u32_at(record, 20)? as usize;
            let table = record.get(table_offset..)?;
            if table.get(..4) != Some(b"IDXT") {
                return None;
            }
            let count = u32_at(record, 24)? as usize;
            if count > 1_000_000 {
                return None;
            }
            let offsets_end = 4usize.checked_add(count.checked_mul(2)?)?;
            let raw_offsets = table.get(4..offsets_end)?;
            let mut offsets = Vec::with_capacity(count + 1);
            let mut offset = 0usize;
            while offset + 2 <= raw_offsets.len() {
                offsets.push(
                    u16::from_be_bytes([raw_offsets[offset], raw_offsets[offset + 1]]) as usize,
                );
                offset += 2;
            }
            offsets.push(table_offset);
            for pair in offsets.windows(2) {
                let entry = index_entry(record.get(pair[0]..pair[1])?, controls, &descriptors)?;
                entries.push(entry);
                if entries.len() > 1_000_000 {
                    return None;
                }
            }
        }
        if entries.len() != u32_at(meta, 36)? as usize {
            return None;
        }
        Some(Index { entries, strings })
    }

    fn read_vint(bytes: &mut &[u8]) -> Option<usize> {
        let mut value = 0u32;
        for _ in 0..5 {
            let (&byte, tail) = bytes.split_first()?;
            *bytes = tail;
            value = value
                .checked_mul(128)?
                .checked_add(u32::from(byte & 0x7f))?;
            if byte & 0x80 != 0 {
                return Some(value as usize);
            }
        }
        None
    }

    fn index_entry(bytes: &[u8], controls: usize, descriptors: &[[u8; 4]]) -> Option<IndexEntry> {
        let (&key_len, rest) = bytes.split_first()?;
        let (key, rest) = rest.split_at_checked(key_len as usize)?;
        let (control, mut values) = rest.split_at_checked(controls)?;
        let mut control_index = 0usize;
        let mut active = Vec::new();
        for &[tag, arity, mask, end] in descriptors {
            if end == 1 {
                control_index += 1;
                continue;
            }
            let bits = *control.get(control_index)? & mask;
            if bits == 0 {
                continue;
            }
            let byte_count = bits == mask && mask.count_ones() > 1;
            let count = if byte_count {
                read_vint(&mut values)?
            } else {
                usize::from(bits >> mask.trailing_zeros()) * usize::from(arity)
            };
            if count > 1_000_000 {
                return None;
            }
            active.push((tag, count, byte_count));
        }
        let mut tags: HashMap<u8, Vec<usize>> = HashMap::new();
        for (tag, count, byte_count) in active {
            let output = tags.entry(tag).or_default();
            if byte_count {
                let (mut data, rest) = values.split_at_checked(count)?;
                values = rest;
                while !data.is_empty() {
                    output.push(read_vint(&mut data)?);
                }
            } else {
                if count > values.len() {
                    return None;
                }
                for _ in 0..count {
                    output.push(read_vint(&mut values)?);
                }
            }
        }
        Some(IndexEntry {
            key: key.to_vec(),
            tags,
        })
    }

    fn is_base32(byte: u8) -> bool {
        byte.is_ascii_digit() || (b'a'..=b'v').contains(&byte.to_ascii_lowercase())
    }

    fn base32(text: &str) -> Option<usize> {
        let mut value = 0usize;
        for byte in text.bytes() {
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'v' => byte - b'a' + 10,
                b'A'..=b'V' => byte - b'A' + 10,
                _ => return None,
            };
            value = value.checked_mul(32)?.checked_add(digit as usize)?;
        }
        Some(value)
    }

    const HTML_START: &str = "<html><body>";
    const HTML_END: &str = "</body></html>";
    const HTML_WRAPPER_BYTES: usize = HTML_START.len() + HTML_END.len();

    fn prepare_chapter(
        html: &str,
        image_keys: &[Option<String>],
        total: &mut usize,
        budgets: Budgets,
    ) -> Result<Option<String>> {
        let wrap = find_ci(html, "<html", 0).is_none();
        let mut bytes = html.len() + if wrap { HTML_WRAPPER_BYTES } else { 0 };
        let mut rewrite = false;
        for (span, key) in embed_replacements(html, image_keys) {
            bytes = bytes - span.len() + key.len();
            rewrite = true;
        }
        *total = budgets.check(*total, bytes)?;
        if !rewrite && !wrap {
            return Ok(None);
        }
        let mut out = String::with_capacity(bytes);
        if wrap {
            out.push_str(HTML_START);
        }
        let mut position = 0;
        for (span, key) in embed_replacements(html, image_keys) {
            out.push_str(&html[position..span.start]);
            out.push_str(key);
            position = span.end;
        }
        out.push_str(&html[position..]);
        if wrap {
            out.push_str(HTML_END);
        }
        Ok(Some(out))
    }

    fn embed_replacements<'a>(
        html: &'a str,
        image_keys: &'a [Option<String>],
    ) -> impl Iterator<Item = (Range<usize>, &'a str)> {
        let mut position = 0;
        let bytes = html.as_bytes();
        std::iter::from_fn(move || {
            while let Some(start) = find_ci(html, "kindle:embed:", position) {
                let digits_start = start + "kindle:embed:".len();
                let mut digits_end = digits_start;
                while digits_end < bytes.len() && is_base32(bytes[digits_end]) {
                    digits_end += 1;
                }
                position = digits_end;
                while position < bytes.len()
                    && !matches!(
                        bytes[position],
                        b'"' | b'\'' | b')' | b' ' | b'\n' | b'\r' | b'>' | b'<' | b';'
                    )
                {
                    position += 1;
                }
                if let Some(key) = base32(&html[digits_start..digits_end])
                    .and_then(|number| number.checked_sub(1))
                    .and_then(|index| image_keys.get(index))
                    .and_then(Option::as_deref)
                {
                    return Some((start..position, key));
                }
            }
            None
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;

    use inkread_engine::{Document, LayoutSettings};
    use inkread_platform::GrayBuffer;

    use super::*;
    use crate::format::Chapter;

    #[test]
    fn mobi_input_exceeding_the_file_budget_is_rejected() {
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(MAX_FILE_BYTES + 1).unwrap();
        let error = read_book(file.path()).unwrap_err();
        assert!(error.to_string().contains("书籍文件过大"));
    }

    #[test]
    fn text_shards_never_cut_a_utf8_character() {
        let source = "第一章🙂中文内容";
        let shards = bounded_split(source, 7);
        assert!(shards.iter().all(|text| text.len() <= 7));
        assert_eq!(shards.concat(), source);
    }

    fn assert_renders(path: &Path, word: &str) {
        let engine = crate::MoyueEngine::default();
        let mut document = engine
            .open_at(path, (600, 800), &LayoutSettings::default(), None)
            .unwrap();
        let mut gray = GrayBuffer::new(600, 800);
        document.render_page(0, &mut gray).unwrap();
        assert!(gray.pixels().iter().any(|pixel| *pixel < 192));
        assert!(document
            .page_words(0)
            .unwrap()
            .iter()
            .any(|entry| entry.text == word));
    }

    fn put16(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn put32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn vint(mut value: usize) -> Vec<u8> {
        let mut groups = vec![(value & 0x7f) as u8];
        value >>= 7;
        while value > 0 {
            groups.push((value & 0x7f) as u8);
            value >>= 7;
        }
        groups.reverse();
        let last = groups.len() - 1;
        groups[last] |= 0x80;
        groups
    }

    fn exth(author: &str, title: &str) -> Vec<u8> {
        let mut records = Vec::new();
        for (kind, value) in [(100u32, author), (503, title)] {
            let bytes = value.as_bytes();
            let mut record = Vec::new();
            record.extend_from_slice(&kind.to_be_bytes());
            record.extend_from_slice(&((bytes.len() + 8) as u32).to_be_bytes());
            record.extend_from_slice(bytes);
            records.extend_from_slice(&record);
        }
        let length = 12 + records.len();
        let mut out = Vec::new();
        out.extend_from_slice(b"EXTH");
        out.extend_from_slice(&(length as u32).to_be_bytes());
        out.extend_from_slice(&2u32.to_be_bytes());
        out.extend_from_slice(&records);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn mobi_header(
        compression: u16,
        text_length: u32,
        text_records: u16,
        version: u32,
        author: &str,
        title: &str,
        first_resource: u32,
        extra_flags: u16,
        fdst: u32,
        fragment: u32,
        skeleton: u32,
        huff_offset: u32,
        huff_count: u32,
    ) -> Vec<u8> {
        let mut header = vec![0u8; 264];
        put16(&mut header, 0, compression);
        put32(&mut header, 4, text_length);
        put16(&mut header, 8, text_records);
        put16(&mut header, 10, 4096);
        put16(&mut header, 12, 0);
        header[16..20].copy_from_slice(b"MOBI");
        put32(&mut header, 20, 248);
        put32(&mut header, 24, 2);
        put32(&mut header, 28, 65001);
        put32(&mut header, 36, version);
        put32(&mut header, 108, first_resource);
        put32(&mut header, 128, 0x40);
        put16(&mut header, 242, extra_flags);
        put32(&mut header, 0xc0, fdst);
        put32(&mut header, 0xf4, u32::MAX);
        put32(&mut header, 0xf8, fragment);
        put32(&mut header, 0xfc, skeleton);
        put32(&mut header, 0x70, huff_offset);
        put32(&mut header, 0x74, huff_count);
        let exth = exth(author, title);
        let title_offset = header.len() + exth.len();
        put32(&mut header, 84, title_offset as u32);
        put32(&mut header, 88, title.len() as u32);
        header.extend_from_slice(&exth);
        header.extend_from_slice(title.as_bytes());
        header
    }

    fn palmdb(kind: &[u8; 8], records: Vec<Vec<u8>>) -> Vec<u8> {
        let count = records.len();
        let table_end = 78 + count * 8;
        let mut offsets = Vec::with_capacity(count);
        let mut position = table_end;
        for record in &records {
            offsets.push(position as u32);
            position += record.len();
        }
        let mut out = vec![0u8; table_end];
        out[60..68].copy_from_slice(kind);
        put16(&mut out, 76, count as u16);
        for (index, offset) in offsets.iter().enumerate() {
            put32(&mut out, 78 + index * 8, *offset);
        }
        for record in records {
            out.extend_from_slice(&record);
        }
        out
    }

    fn palmdoc_compress(input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut index = 0;
        while index < input.len() {
            let byte = input[index];
            if (0x09..=0x7f).contains(&byte) {
                out.push(byte);
                index += 1;
            } else {
                let length = (input.len() - index).min(8);
                out.push(length as u8);
                out.extend_from_slice(&input[index..index + length]);
                index += length;
            }
        }
        out
    }

    fn write_temp(data: &[u8]) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().expect("temp file");
        file.write_all(data).expect("write");
        file
    }

    fn indx_index_with(
        descriptors: &[(u8, u8, u8)],
        entries: &[(Vec<u8>, Vec<u8>)],
        control: u8,
        strings: Option<&[u8]>,
    ) -> Vec<Vec<u8>> {
        let tagx_length = 12 + descriptors.len() * 4;
        let mut meta = vec![0u8; 192];
        meta[..4].copy_from_slice(b"INDX");
        put32(&mut meta, 4, 192);
        put32(&mut meta, 24, 1);
        put32(&mut meta, 36, entries.len() as u32);
        put32(&mut meta, 52, u32::from(strings.is_some()));
        meta.extend_from_slice(b"TAGX");
        meta.extend_from_slice(&(tagx_length as u32).to_be_bytes());
        meta.extend_from_slice(&1u32.to_be_bytes());
        for (tag, arity, mask) in descriptors {
            meta.extend_from_slice(&[*tag, *arity, *mask, 0]);
        }
        let mut data = vec![0u8; 192];
        data[..4].copy_from_slice(b"INDX");
        let mut offsets = Vec::new();
        for (key, values) in entries {
            offsets.push(data.len() as u16);
            data.push(key.len() as u8);
            data.extend_from_slice(key);
            data.push(control);
            data.extend_from_slice(values);
        }
        let table_offset = data.len() as u32;
        data.extend_from_slice(b"IDXT");
        for offset in &offsets {
            data.extend_from_slice(&offset.to_be_bytes());
        }
        put32(&mut data, 20, table_offset);
        put32(&mut data, 24, entries.len() as u32);
        let mut records = vec![meta, data];
        if let Some(strings) = strings {
            records.push(strings.to_vec());
        }
        records
    }

    fn indx_index(descriptors: &[(u8, u8, u8)], entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<Vec<u8>> {
        indx_index_with(descriptors, entries, 0x03, None)
    }

    fn image() -> Vec<u8> {
        vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0]
    }

    /// Build a minimal KF8 container: header, body flow, FDST, fragment index,
    /// skeleton index and one image resource.
    fn kf8_file(
        raw: &[u8],
        html_end: usize,
        skeleton_entries: Vec<(Vec<u8>, Vec<u8>)>,
        fragment_entries: Vec<(Vec<u8>, Vec<u8>)>,
    ) -> tempfile::NamedTempFile {
        let mut fdst = Vec::new();
        fdst.extend_from_slice(b"FDST");
        fdst.extend_from_slice(&12u32.to_be_bytes());
        fdst.extend_from_slice(&2u32.to_be_bytes());
        fdst.extend_from_slice(&0u32.to_be_bytes());
        fdst.extend_from_slice(&(html_end as u32).to_be_bytes());
        fdst.extend_from_slice(&(html_end as u32).to_be_bytes());
        fdst.extend_from_slice(&(raw.len() as u32).to_be_bytes());
        let fragment_records = indx_index(&[(3, 1, 0x01), (6, 2, 0x02)], &fragment_entries);
        let skeleton_records = indx_index(&[(1, 1, 0x01), (6, 2, 0x02)], &skeleton_entries);
        let header = mobi_header(
            1,
            raw.len() as u32,
            1,
            8,
            "Author",
            "Kf8",
            7,
            0,
            2,
            3,
            5,
            u32::MAX,
            0,
        );
        let mut records = vec![header, raw.to_vec(), fdst];
        records.extend(fragment_records);
        records.extend(skeleton_records);
        records.push(image());
        write_temp(&palmdb(b"BOOKMOBI", records))
    }

    fn kf8_indexes(
        skeleton_entries: &[(Vec<u8>, Vec<u8>)],
        fragment_entries: &[(Vec<u8>, Vec<u8>)],
    ) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        (
            indx_index(&[(1, 1, 0x01), (6, 2, 0x02)], skeleton_entries),
            indx_index(&[(3, 1, 0x01), (6, 2, 0x02)], fragment_entries),
        )
    }

    #[test]
    fn palmdoc_literal_runs_and_back_references() {
        let mut out = Vec::new();
        palmdoc_decompress(&[0x05, b'a', b'b', b'c', b'd', b'e'], &mut out, 32).unwrap();
        assert_eq!(out, b"abcde");
        let mut out = Vec::new();
        palmdoc_decompress(&[0x03, b'a', b'b', b'c', 0x80, 0x18], &mut out, 32).unwrap();
        assert_eq!(out, b"abcabc");
        out.clear();
        assert!(palmdoc_decompress(&[0x03, b'a', b'b', b'c', 0x80, 0x18], &mut out, 5).is_err());
        assert_eq!(out, b"abc");
    }

    #[test]
    fn trailing_entries_are_stripped_from_the_end() {
        let record = b"hello\x01\x02\x03\x84";
        assert_eq!(trailing_size(record, 0b10), 4);
        assert_eq!(trailing_size(record, 0), 0);
    }

    #[test]
    fn palmdoc_mobi_book_opens_with_metadata_and_chapters() {
        let chapter_one =
            b"<html><body><h1>One</h1><p>Hello<img recindex=\"1\"/></p></body></html>";
        let chapter_two = b"<html><body><h1>Two</h1><p>World</p></body></html>";
        let mut raw = Vec::new();
        raw.extend_from_slice(chapter_one);
        raw.extend_from_slice(b"<mbp:pagebreak/>");
        raw.extend_from_slice(chapter_two);
        let compressed = palmdoc_compress(&raw);
        let text_records = compressed.len().div_ceil(4096);
        let chunks: Vec<Vec<u8>> = compressed.chunks(4096).map(<[u8]>::to_vec).collect();
        let first_resource = 1 + chunks.len() as u32;
        let header = mobi_header(
            COMPRESSION_PALMDOC,
            raw.len() as u32,
            text_records as u16,
            6,
            "Author",
            "Book",
            first_resource,
            0,
            u32::MAX,
            u32::MAX,
            u32::MAX,
            u32::MAX,
            0,
        );
        let mut records = vec![header];
        records.extend(chunks);
        records.push(image());
        let file = write_temp(&palmdb(b"BOOKMOBI", records));
        let book = open(file.path(), false).expect("open");
        assert_eq!(book.title, "Book");
        assert_eq!(book.author, "Author");
        assert_eq!(book.spine.len(), 2);
        assert!(book.toc.iter().any(|entry| entry.title == "One"));
        let first = match book.load(0).expect("load") {
            Chapter::Html(html) => html,
            _ => panic!("expected html"),
        };
        assert!(first.contains("src=\"images/00001.png\""));
        assert!(book.resource("images/00001.png").is_ok());
    }

    #[test]
    fn huff_cdic_book_decompresses_through_public_path() {
        let mut huff = Vec::new();
        huff.extend_from_slice(b"HUFF\x00\x00\x00\x18");
        huff.extend_from_slice(&16u32.to_be_bytes());
        huff.extend_from_slice(&1040u32.to_be_bytes());
        for _ in 0..256 {
            huff.extend_from_slice(&9u32.to_be_bytes());
        }
        for _ in 0..64 {
            huff.extend_from_slice(&0u32.to_be_bytes());
        }
        let mut cdic = Vec::new();
        cdic.extend_from_slice(b"CDIC\x00\x00\x00\x10");
        cdic.extend_from_slice(&1u32.to_be_bytes());
        cdic.extend_from_slice(&0u32.to_be_bytes());
        cdic.extend_from_slice(&2u16.to_be_bytes());
        cdic.extend_from_slice(&0x8003u16.to_be_bytes());
        cdic.extend_from_slice(b"abc");
        let header = mobi_header(
            COMPRESSION_HUFFCDIC,
            9,
            1,
            6,
            "Author",
            "Huff",
            4,
            0,
            u32::MAX,
            u32::MAX,
            u32::MAX,
            2,
            2,
        );
        let records = vec![header, vec![0, 0, 0, 0], huff, cdic, image()];
        let file = write_temp(&palmdb(b"BOOKMOBI", records));
        let book = open(file.path(), false).expect("open");
        assert_eq!(book.title, "Huff");
        assert_eq!(book.spine.len(), 1);
        assert_renders(file.path(), "abcabcabc");
    }

    #[test]
    fn huff_cdic_decodes_a_phrase() {
        let mut huff = Vec::new();
        huff.extend_from_slice(b"HUFF\x00\x00\x00\x18");
        huff.extend_from_slice(&16u32.to_be_bytes());
        huff.extend_from_slice(&1040u32.to_be_bytes());
        for _ in 0..256 {
            huff.extend_from_slice(&9u32.to_be_bytes());
        }
        for _ in 0..64 {
            huff.extend_from_slice(&0u32.to_be_bytes());
        }
        let mut cdic = Vec::new();
        cdic.extend_from_slice(b"CDIC\x00\x00\x00\x10");
        cdic.extend_from_slice(&1u32.to_be_bytes());
        cdic.extend_from_slice(&0u32.to_be_bytes());
        cdic.extend_from_slice(&2u16.to_be_bytes());
        cdic.extend_from_slice(&0x8003u16.to_be_bytes());
        cdic.extend_from_slice(b"abc");
        let (dict1, mincode, maxcode) = parse_huff(&huff).expect("huff");
        let mut phrases = Vec::new();
        parse_cdic(&cdic, &mut phrases).expect("cdic");
        let reader = HuffCdic {
            dict1,
            mincode,
            maxcode,
            phrases,
        };
        let mut out = Vec::new();
        reader
            .decompress(&[0, 0, 0, 0], &mut out, 32, 0)
            .expect("decode");
        assert_eq!(out, b"abcabcabc");
        let mut limited = Vec::new();
        assert!(reader
            .decompress(&[0, 0, 0, 0], &mut limited, 8, 0)
            .is_err());
        assert_eq!(limited, b"abcabc");
    }

    #[test]
    fn kf8_book_opens_through_header_indexes() {
        let skeleton_one =
            b"<html><body><h1>One</h1><p>Hello <img src=\"kindle:embed:0001\"/></p></body></html>";
        let fragment_one = b"<b>world</b>";
        let skeleton_two = b"<html><body><h1>Two</h1><p>Second</p></body></html>";
        let fragment_two = b"!";
        let insert_one = skeleton_one
            .windows(4)
            .position(|window| window == b"</p>")
            .expect("insert one");
        let insert_two = skeleton_two
            .windows(4)
            .position(|window| window == b"</p>")
            .expect("insert two");
        let mut raw = Vec::new();
        raw.extend_from_slice(skeleton_one);
        raw.extend_from_slice(fragment_one);
        let skeleton_two_start = raw.len();
        raw.extend_from_slice(skeleton_two);
        raw.extend_from_slice(fragment_two);
        let skeleton_entries = vec![
            (
                b"part0000.xhtml".to_vec(),
                [vint(1), vint(0), vint(skeleton_one.len())].concat(),
            ),
            (
                b"part0001.xhtml".to_vec(),
                [vint(1), vint(skeleton_two_start), vint(skeleton_two.len())].concat(),
            ),
        ];
        let fragment_entries = vec![
            (
                insert_one.to_string().into_bytes(),
                [vint(0), vint(0), vint(fragment_one.len())].concat(),
            ),
            (
                (skeleton_two_start + insert_two).to_string().into_bytes(),
                [vint(1), vint(0), vint(fragment_two.len())].concat(),
            ),
        ];
        let fragment_records = indx_index(&[(3, 1, 0x01), (6, 2, 0x02)], &fragment_entries);
        let skeleton_records = indx_index(&[(1, 1, 0x01), (6, 2, 0x02)], &skeleton_entries);
        let header = mobi_header(
            1,
            raw.len() as u32,
            1,
            8,
            "Author",
            "Kf8",
            7,
            0,
            2,
            3,
            5,
            u32::MAX,
            0,
        );
        let mut fdst = Vec::new();
        fdst.extend_from_slice(b"FDST");
        fdst.extend_from_slice(&12u32.to_be_bytes());
        fdst.extend_from_slice(&1u32.to_be_bytes());
        fdst.extend_from_slice(&0u32.to_be_bytes());
        fdst.extend_from_slice(&(raw.len() as u32).to_be_bytes());
        let mut records = vec![header, raw, fdst];
        records.extend(fragment_records);
        records.extend(skeleton_records);
        records.push(image());
        let file = write_temp(&palmdb(b"BOOKMOBI", records));
        let book = open(file.path(), true).expect("open kf8");
        assert_eq!(book.title, "Kf8");
        assert_eq!(book.author, "Author");
        assert_eq!(book.spine.len(), 2);
        assert!(book.toc.iter().any(|entry| entry.title == "One"));
        assert!(book.toc.iter().any(|entry| entry.title == "Two"));
        let first = match book.load(0).expect("load") {
            Chapter::Html(html) => html,
            _ => panic!("expected html"),
        };
        assert!(first.contains("src=\"images/00001.png\""));
        assert_renders(file.path(), "world");
    }

    #[test]
    fn kf8_skeleton_and_fragment_reconstruction() {
        let skeleton_one =
            b"<html><body><h1>One</h1><p>Hello <img src=\"kindle:embed:0001\"/></p></body></html>";
        let fragment_one = b"<b>world</b>";
        let skeleton_two = b"<html><body><h1>Two</h1><p>Second</p></body></html>";
        let fragment_two = b"!";
        let insert_one = skeleton_one
            .windows(4)
            .position(|window| window == b"</p>")
            .expect("insert one");
        let insert_two = skeleton_two
            .windows(4)
            .position(|window| window == b"</p>")
            .expect("insert two");
        let mut raw = Vec::new();
        raw.extend_from_slice(skeleton_one);
        raw.extend_from_slice(fragment_one);
        let skeleton_two_start = raw.len();
        raw.extend_from_slice(skeleton_two);
        raw.extend_from_slice(fragment_two);
        let skeleton_entries = vec![
            (
                b"part0000.xhtml".to_vec(),
                [vint(1), vint(0), vint(skeleton_one.len())].concat(),
            ),
            (
                b"part0001.xhtml".to_vec(),
                [vint(1), vint(skeleton_two_start), vint(skeleton_two.len())].concat(),
            ),
        ];
        let fragment_entries = vec![
            (
                insert_one.to_string().into_bytes(),
                [vint(0), vint(0), vint(fragment_one.len())].concat(),
            ),
            (
                (skeleton_two_start + insert_two).to_string().into_bytes(),
                [vint(1), vint(0), vint(fragment_two.len())].concat(),
            ),
        ];
        let skeleton_records = indx_index(&[(1, 1, 0x01), (6, 2, 0x02)], &skeleton_entries);
        let fragment_records = indx_index(&[(3, 1, 0x01), (6, 2, 0x02)], &fragment_entries);
        let records: Vec<&[u8]> = skeleton_records
            .iter()
            .chain(fragment_records.iter())
            .map(Vec::as_slice)
            .collect();
        let skeletons = kf8::read_index(&records, 0).expect("skeleton index");
        let fragments = kf8::read_index(&records, 2).expect("fragment index");
        let assembly =
            kf8::assemble(&raw, 0..raw.len(), &skeletons, &fragments, 65001).expect("assemble");
        assert_eq!(assembly.chapters.len(), 2);
        assert!(assembly.chapters[0].1.contains("<b>world</b>"));
        assert!(assembly.chapters[1].1.contains("Second!"));
    }
    #[test]
    fn kf8_ncx_toc_keeps_depth_and_chapter_mapping() {
        let skeleton_one = b"<html><body><h1>One</h1><p>Hello</p></body></html>";
        let skeleton_two = b"<html><body><h1>Two</h1><p>Second</p></body></html>";
        let mut raw = Vec::new();
        raw.extend_from_slice(skeleton_one);
        let second_start = raw.len();
        raw.extend_from_slice(skeleton_two);
        let skeleton_entries = vec![
            (
                b"part0000.xhtml".to_vec(),
                [vint(0), vint(0), vint(skeleton_one.len())].concat(),
            ),
            (
                b"part0001.xhtml".to_vec(),
                [vint(0), vint(second_start), vint(skeleton_two.len())].concat(),
            ),
        ];
        let label_one = b"Chapter One";
        let label_two = b"Section";
        let mut strings = Vec::new();
        strings.push(0x80 | label_one.len() as u8);
        strings.extend_from_slice(label_one);
        let second_offset = strings.len();
        strings.push(0x80 | label_two.len() as u8);
        strings.extend_from_slice(label_two);
        let ncx_entries = vec![
            (b"1".to_vec(), [vint(0), vint(0), vint(0)].concat()),
            (
                b"2".to_vec(),
                [vint(second_offset), vint(1), vint(second_start)].concat(),
            ),
        ];
        let skeletons = indx_index(&[(1, 1, 0x01), (6, 2, 0x02)], &skeleton_entries);
        let fragments = indx_index(&[(3, 1, 0x01), (6, 2, 0x02)], &[]);
        let ncx = indx_index_with(
            &[(3, 1, 0x01), (4, 1, 0x02), (1, 1, 0x04)],
            &ncx_entries,
            0x07,
            Some(&strings),
        );
        let records = [skeletons, fragments, ncx].concat();
        let records: Vec<&[u8]> = records.iter().map(Vec::as_slice).collect();
        let skeleton = kf8::read_index(&records, 0).expect("skeleton");
        let fragment = kf8::read_index(&records, 2).expect("fragment");
        let ncx = kf8::read_index(&records, 4).expect("ncx");
        let assembly =
            kf8::assemble(&raw, 0..raw.len(), &skeleton, &fragment, 65001).expect("assemble");
        let toc = kf8::toc_from_index(&ncx, 65001, &assembly.ranges, &assembly.fragments);
        assert_eq!(toc.len(), 2);
        assert_eq!(toc[0].title, "Chapter One");
        assert_eq!(toc[0].level, 0);
        assert_eq!(toc[0].chapter, 0);
        assert_eq!(toc[1].title, "Section");
        assert_eq!(toc[1].level, 1);
        assert_eq!(toc[1].chapter, 1);
    }

    #[test]
    fn kf8_shared_css_is_cascaded_without_injecting_style_elements() {
        let skeleton =
            b"<html><head><title>T</title></head><body><p id=\"p\">Hello</p></body></html>";
        let css = b"p { text-align: center; color: #303030; }";
        let mut raw = skeleton.to_vec();
        raw.extend_from_slice(css);
        let entries = vec![(
            b"part0000.xhtml".to_vec(),
            [vint(0), vint(0), vint(skeleton.len())].concat(),
        )];
        let file = kf8_file(&raw, skeleton.len(), entries, Vec::new());
        let book = open(file.path(), true).expect("open kf8");

        assert_eq!(book.spine.len(), 1);
        assert_eq!(book.styles.len(), 1);
        assert_eq!(&*book.styles[0], std::str::from_utf8(css).expect("css"));

        let html = match book.load(0).expect("load") {
            Chapter::Html(html) => html,
            _ => panic!("expected html"),
        };
        // The shared flow must not be materialised as per-chapter markup.
        assert!(!html.contains("<style"));
        assert!(html.contains("<p id=\"p\">Hello</p>"));

        let dom = crate::dom::Dom::html(&html).unwrap();
        let index = dom
            .nodes
            .iter()
            .position(|node| node.attr("id") == Some("p"))
            .expect("paragraph");
        let settings = LayoutSettings::default();
        let styles = crate::css::compute_with_book_css(
            &dom,
            &book.spine[0].key,
            &book.styles,
            &settings,
            (600, 800),
            false,
            |_| None,
        );
        assert_eq!(styles.nodes[index].align, crate::css::Align::Center);
        assert_eq!(styles.nodes[index].color, 48);

        let disabled = LayoutSettings {
            embedded_styles: false,
            ..LayoutSettings::default()
        };
        let styles = crate::css::compute_with_book_css(
            &dom,
            &book.spine[0].key,
            &book.styles,
            &disabled,
            (600, 800),
            false,
            |_| None,
        );
        assert_eq!(styles.nodes[index].align, crate::css::Align::Left);
    }

    #[test]
    fn kf8_overlapping_skeletons_are_rejected() {
        let raw = vec![b'a'; 200];
        let entries = vec![
            (b"a.xhtml".to_vec(), [vint(0), vint(0), vint(120)].concat()),
            (b"b.xhtml".to_vec(), [vint(0), vint(80), vint(120)].concat()),
        ];
        let file = kf8_file(&raw, raw.len(), entries, Vec::new());
        let error = open(file.path(), true).err().expect("overlap rejected");
        assert!(error.to_string().contains("骨架范围重叠"), "{error}");
    }

    #[test]
    fn kf8_damaged_declared_index_cannot_bypass_skeleton_checks() {
        let raw = b"<html><body><p>Still readable</p></body></html>";
        let entries = vec![
            (b"a.xhtml".to_vec(), [vint(0), vint(0), vint(20)].concat()),
            (b"b.xhtml".to_vec(), [vint(0), vint(10), vint(20)].concat()),
        ];
        let file = kf8_file(raw, raw.len(), entries, Vec::new());
        let mut data = fs::read(file.path()).unwrap();
        let fragment_index = u32_at(&data, 78 + 3 * 8).unwrap() as usize;
        data[fragment_index..fragment_index + 4].copy_from_slice(b"VOID");
        fs::write(file.path(), data).unwrap();
        let error = open(file.path(), true)
            .err()
            .expect("damaged index rejected");
        assert!(error.to_string().contains("片段索引损坏"), "{error}");
    }

    #[test]
    fn kf8_fragment_cannot_consume_the_next_skeleton() {
        let raw = vec![b'a'; 200];
        let entries = vec![
            (b"a.xhtml".to_vec(), [vint(1), vint(0), vint(50)].concat()),
            (b"b.xhtml".to_vec(), [vint(0), vint(60), vint(60)].concat()),
        ];
        let fragments = vec![(b"10".to_vec(), [vint(0), vint(0), vint(20)].concat())];
        let file = kf8_file(&raw, raw.len(), entries, fragments);
        let error = open(file.path(), true)
            .err()
            .expect("fragment overlap rejected");
        assert!(error.to_string().contains("骨架范围重叠"), "{error}");
    }

    #[test]
    fn kf8_invalid_utf8_content_is_rejected() {
        let mut skeleton = b"<html><body><p>Hello ".to_vec();
        skeleton.push(0xff);
        skeleton.extend_from_slice(b"</p></body></html>");
        let entries = vec![(
            b"part0000.xhtml".to_vec(),
            [vint(0), vint(0), vint(skeleton.len())].concat(),
        )];
        let file = kf8_file(&skeleton, skeleton.len(), entries, Vec::new());
        let error = open(file.path(), true)
            .err()
            .expect("invalid utf8 rejected");
        assert!(error.to_string().contains("UTF-8"), "{error}");
    }

    #[test]
    fn kf8_chapter_and_book_output_budgets_are_enforced() {
        let raw = vec![b'a'; 200];
        let skeleton_entries = vec![(b"a.xhtml".to_vec(), [vint(0), vint(0), vint(150)].concat())];
        let (skeleton_records, fragment_records) = kf8_indexes(&skeleton_entries, &[]);
        let records: Vec<&[u8]> = skeleton_records
            .iter()
            .chain(fragment_records.iter())
            .map(Vec::as_slice)
            .collect();
        let skeletons = kf8::read_index(&records, 0).expect("skeleton");
        let fragments = kf8::read_index(&records, 2).expect("fragment");
        let error = kf8::assemble_with_budgets(
            &raw,
            0..raw.len(),
            &skeletons,
            &fragments,
            65001,
            kf8::Budgets {
                chapter: 100,
                book: 1000,
            },
        )
        .err()
        .expect("chapter budget rejected");
        assert!(error.to_string().contains("单章输出超出预算"), "{error}");

        let skeleton_entries = vec![
            (b"a.xhtml".to_vec(), [vint(0), vint(0), vint(60)].concat()),
            (b"b.xhtml".to_vec(), [vint(0), vint(60), vint(60)].concat()),
        ];
        let (skeleton_records, fragment_records) = kf8_indexes(&skeleton_entries, &[]);
        let records: Vec<&[u8]> = skeleton_records
            .iter()
            .chain(fragment_records.iter())
            .map(Vec::as_slice)
            .collect();
        let skeletons = kf8::read_index(&records, 0).expect("skeleton");
        let fragments = kf8::read_index(&records, 2).expect("fragment");
        let error = kf8::assemble_with_budgets(
            &raw[..120],
            0..120,
            &skeletons,
            &fragments,
            65001,
            kf8::Budgets {
                chapter: 60,
                book: 100,
            },
        )
        .err()
        .expect("book budget rejected");
        assert!(error.to_string().contains("整书输出超出预算"), "{error}");

        let assembly = kf8::assemble_with_budgets(
            &raw[..120],
            0..120,
            &skeletons,
            &fragments,
            65001,
            kf8::Budgets {
                chapter: 60,
                book: 120,
            },
        )
        .expect("valid order accepted");
        assert_eq!(assembly.chapters.len(), 2);
        assert_eq!(assembly.ranges.len(), 2);
    }
}
