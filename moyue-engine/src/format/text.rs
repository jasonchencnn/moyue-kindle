use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;

use encoding_rs::{CoderResult, Encoding, GB18030, UTF_8};
use inkread_engine::{Error, Result};

use super::{file_title, open_error, Backing, Book, SpineItem, TocItem};

const CHUNK: usize = 32 * 1024;
const MAX_TEXT: u64 = 128 * 1024 * 1024;
const HEADING_BYTES: usize = 100;

pub(super) struct TextSource {
    file: Mutex<File>,
    ranges: Vec<Range<usize>>,
}

impl TextSource {
    pub(super) fn read(&self, chapter: usize) -> Result<String> {
        let mut file = self
            .file
            .lock()
            .map_err(|_| open_error("TXT reader lock"))?;
        read_range(&mut file, &self.ranges[chapter]).map_err(open_error)
    }
}

pub(super) fn open(path: &Path, mut file: File) -> Result<Book> {
    if file.metadata().map_err(open_error)?.len() > MAX_TEXT {
        return Err(Error::Open("TXT 文件过大".into()));
    }
    file.rewind().map_err(open_error)?;
    let mut signature = Vec::with_capacity(3);
    (&mut file)
        .take(3)
        .read_to_end(&mut signature)
        .map_err(open_error)?;
    let (encoding, bom) = Encoding::for_bom(&signature).unwrap_or((UTF_8, 0));
    let index = if encoding == UTF_8 {
        match scan(&mut file, bom) {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                let fallback = if bom == 0 { GB18030 } else { UTF_8 };
                file = transcode(file, bom, fallback).map_err(open_error)?;
                scan(&mut file, 0)
            }
            result => result,
        }
    } else {
        file = transcode(file, bom, encoding).map_err(open_error)?;
        scan(&mut file, 0)
    };
    let (ranges, toc) = index.map_err(open_error)?;
    let spine = ranges
        .iter()
        .enumerate()
        .map(|(index, range)| SpineItem {
            key: format!("text-{index}"),
            bytes: range.len() as u64,
            fullscreen: false,
        })
        .collect();
    Ok(Book::new(
        file_title(path),
        String::new(),
        spine,
        toc,
        Backing::Txt(TextSource {
            file: Mutex::new(file),
            ranges,
        }),
    ))
}

fn transcode(mut file: File, bom: usize, encoding: &'static Encoding) -> io::Result<File> {
    file.seek(SeekFrom::Start(bom as u64))?;
    let mut decoded = tempfile::tempfile()?;
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut input = [0; CHUNK];
    let mut output = [0; CHUNK];
    loop {
        let size = file.read(&mut input)?;
        let last = size == 0;
        let mut next = &input[..size];
        loop {
            let (status, read, written, _) = decoder.decode_to_utf8(next, &mut output, last);
            decoded.write_all(&output[..written])?;
            next = &next[read..];
            if status == CoderResult::InputEmpty {
                break;
            }
        }
        if last {
            return Ok(decoded);
        }
    }
}

type TextIndex = (Vec<Range<usize>>, Vec<TocItem>);

fn scan(file: &mut File, bom: usize) -> io::Result<TextIndex> {
    file.seek(SeekFrom::Start(bom as u64))?;
    let mut reader = BufReader::with_capacity(CHUNK, file);
    let mut bytes = Vec::with_capacity(CHUNK + 4);
    let mut ranges = Vec::new();
    let mut toc = Vec::new();
    let mut long_headings = Vec::new();
    let mut start = bom;
    let mut offset = bom;
    while let Some(piece) = read_piece(&mut reader, &mut bytes)? {
        let long = piece.len() > CHUNK;
        let heading = (!long)
            .then(|| piece.trim())
            .filter(|line| is_heading(line));
        if offset > start && (heading.is_some() || offset + piece.len() - start > CHUNK) {
            ranges.push(start..offset);
            start = offset;
        }
        let chapter = ranges.len();
        if !long {
            if let Some(heading) = heading {
                toc.push(toc_item(heading.to_owned(), chapter));
            }
            offset += piece.len();
            bytes.clear();
            continue;
        }

        // Long lines can still be headings if most of the line is whitespace.
        // Track the trimmed bounds and read the candidate after scanning.
        let mut trimmed: Option<Range<usize>> = None;
        let mut piece = piece;
        loop {
            let split = piece.len() > CHUNK;
            let end = if split {
                piece.floor_char_boundary(CHUNK)
            } else {
                piece.len()
            };
            let segment = &piece[..end];
            let leading = segment.trim_start();
            let useful = leading.trim_end();
            if !useful.is_empty() {
                let first = offset + segment.len() - leading.len();
                trimmed.get_or_insert(first..first).end = first + useful.len();
            }
            offset += end;
            if !split {
                bytes.clear();
                break;
            }
            ranges.push(start..offset);
            start = offset;
            bytes.drain(..end);
            let Some(next) = read_piece(&mut reader, &mut bytes)? else {
                break;
            };
            piece = next;
        }
        if let Some(trimmed) = trimmed.filter(|range| range.len() <= HEADING_BYTES) {
            long_headings.push((chapter, trimmed));
        }
    }
    if start < offset || ranges.is_empty() {
        ranges.push(start..offset);
    }
    let file = reader.into_inner();
    for (chapter, range) in long_headings {
        let title = read_range(file, &range)?;
        if is_heading(&title) {
            toc.push(toc_item(title, chapter));
        }
    }
    toc.sort_by_key(|item| item.chapter);
    Ok((ranges, toc))
}

fn read_piece<'a>(
    reader: &mut impl BufRead,
    bytes: &'a mut Vec<u8>,
) -> io::Result<Option<&'a str>> {
    let capacity = CHUNK + 4;
    if !bytes.ends_with(b"\n") {
        reader
            .take((capacity - bytes.len()) as u64)
            .read_until(b'\n', bytes)?;
    }
    if bytes.is_empty() {
        return Ok(None);
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if bytes.len() == capacity && error.error_len().is_none() => {
            // Leave the incomplete code point for the next fill.
            std::str::from_utf8(&bytes[..error.valid_up_to()]).map_err(io::Error::other)?
        }
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
    };
    Ok(Some(text))
}

fn read_range(file: &mut File, range: &Range<usize>) -> io::Result<String> {
    file.seek(SeekFrom::Start(range.start as u64))?;
    let mut bytes = vec![0; range.len()];
    file.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn toc_item(title: String, chapter: usize) -> TocItem {
    TocItem {
        title,
        chapter,
        level: 0,
        fragment: None,
    }
}

fn is_heading(line: &str) -> bool {
    if line.is_empty() || line.len() > HEADING_BYTES {
        return false;
    }
    if let Some(rest) = line.strip_prefix('第') {
        let count = rest
            .chars()
            .take_while(|c| {
                c.is_ascii_digit()
                    || "零〇一二两三四五六七八九十百千万１２３４５６７８９０".contains(*c)
            })
            .count();
        if count != 0 {
            return rest
                .chars()
                .nth(count)
                .is_some_and(|c| "章节卷回部篇集".contains(c));
        }
    }
    if ["序章", "楔子", "尾声", "后记", "前言", "番外"]
        .iter()
        .any(|name| line.starts_with(name))
    {
        return true;
    }
    let mut words = line.split_ascii_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    ["chapter", "part", "book"]
        .iter()
        .any(|word| first.eq_ignore_ascii_case(word))
        && words.next().is_some_and(|number| {
            let number = number.trim_matches(|c: char| matches!(c, '.' | ':' | ')' | '('));
            !number.is_empty()
                && (number.chars().all(|c| c.is_ascii_digit())
                    || number.chars().all(|c| "IVXLCDMivxlcdm".contains(c))
                    || [
                        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
                        "ten",
                    ]
                    .iter()
                    .any(|word| number.eq_ignore_ascii_case(word)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_index_preserves_boundaries_and_headings_on_long_lines() {
        let text = format!(
            "preface\n{}第十二章{}\r\n{}\nChapter XIII\nfinal\n",
            "\u{3000}".repeat(CHUNK / 2),
            " ".repeat(CHUNK + 1),
            format_args!("{}𠀀{}", "A".repeat(CHUNK - 1), "月".repeat(CHUNK / 2)),
        );
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"\xEF\xBB\xBF").unwrap();
        file.write_all(text.as_bytes()).unwrap();
        let (ranges, toc) = scan(&mut file, 3).unwrap();
        let mut expected = Vec::new();
        let mut headings = Vec::new();
        let mut start = 0;
        let mut offset = 0;
        // Reference: the original in-memory chapter splitter.
        for line in text.split_inclusive('\n') {
            let heading = is_heading(line.trim());
            if offset > start && (heading || offset + line.len() - start > CHUNK) {
                expected.push(start + 3..offset + 3);
                start = offset;
            }
            if heading {
                headings.push((line.trim(), expected.len()));
            }
            offset += line.len();
            while offset - start > CHUNK {
                let end = text.floor_char_boundary(start + CHUNK);
                expected.push(start + 3..end + 3);
                start = end;
            }
        }
        if start < offset {
            expected.push(start + 3..offset + 3);
        }
        assert_eq!(ranges, expected);
        assert_eq!(
            toc.iter()
                .map(|item| (item.title.as_str(), item.chapter))
                .collect::<Vec<_>>(),
            headings
        );
        let decoded: String = ranges
            .iter()
            .map(|range| read_range(&mut file, range).unwrap())
            .collect();
        assert_eq!(decoded, text);
    }

    #[test]
    fn streaming_legacy_conversion_preserves_chunk_edges_and_replacement() {
        let text = format!("{}𠀀\n第二章\n后记", "A".repeat(CHUNK / 2 - 1));
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes.push(0xAB);
        let expected = encoding_rs::UTF_16LE
            .decode_without_bom_handling(&bytes[2..])
            .0;
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&bytes).unwrap();
        let mut decoded = transcode(file, 2, encoding_rs::UTF_16LE).unwrap();
        let (ranges, toc) = scan(&mut decoded, 0).unwrap();
        let joined: String = ranges
            .iter()
            .map(|range| read_range(&mut decoded, range).unwrap())
            .collect();
        assert_eq!(joined, expected);
        assert_eq!(
            toc.iter()
                .map(|item| item.title.as_str())
                .collect::<Vec<_>>(),
            ["第二章", "后记�"]
        );
    }
}
