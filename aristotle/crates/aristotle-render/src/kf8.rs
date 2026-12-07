// SPDX-License-Identifier: AGPL-3.0-or-later
//! KF8 flow, index and link reconstruction. Record numbers in the MOBI
//! header are relative to the selected KF8 header, even in a joint book.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::LazyLock;

use percent_encoding::percent_decode_str;
use plato_core::anyhow::{bail, format_err, Context, Error};
use plato_core::helpers::decode_entities;
use regex::{Captures, Regex};

use crate::mobi::{chapter_file, decode, escape_attr, u32_at, xml_text, Mobi};

pub(super) struct Chapter {
    pub markup: String,
    pub positions: Vec<(usize, usize)>,
}

pub(super) struct Content {
    pub chapters: Vec<Chapter>,
    pub resources: Vec<Resource>,
    pub toc: Vec<TocEntry>,
}

pub(super) struct Resource {
    pub path: String,
    pub mime: &'static str,
    pub data: String,
}

pub(super) struct TocEntry {
    pub label: String,
    pub href: String,
    pub depth: usize,
}

impl Content {
    pub fn into_html(self) -> String {
        // The standalone HTML view carries the style flows with it. When
        // writing the cache, CSS and SVG flows are separate EPUB resources.
        let css: HashMap<_, _> = self
            .resources
            .iter()
            .filter(|r| r.mime == "text/css")
            .map(|r| (r.path.as_str(), r.data.as_str()))
            .collect();
        let mut html = String::new();
        for chapter in self.chapters {
            let markup = TAG.replace_all(&chapter.markup, |tag: &Captures<'_>| {
                let original = &tag[0];
                if tag
                    .get(2)
                    .is_some_and(|m| m.as_str().eq_ignore_ascii_case("link"))
                {
                    let attrs: Vec<_> = attributes(&tag[3]).collect();
                    if let Some(sheet) = attr(&attrs, "href").and_then(|path| css.get(path)) {
                        let media = attr(&attrs, "media").map_or_else(String::new, |media| {
                            format!(" media=\"{}\"", escape_attr(media))
                        });
                        return format!("<style{media}>{}</style>", xml_text(sheet));
                    }
                }
                original.to_owned()
            });
            html.push_str(&markup);
        }
        html
    }
}

static HTML: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<html(?:\s[^>]*)?>.*?</html\s*>").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<!--.*?-->|<!\[CDATA\[.*?\]\]>|<\?.*?\?>|<![^>]*>|<(/?)([a-zA-Z][\w:.-]*)((?:[^"'<>]|"[^"]*"|'[^']*')*)>"#).unwrap()
});
static ATTR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([^\s=/<>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?"#).unwrap()
});
static BODY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<body\b[^>]*>").unwrap());
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<h[1-6]\b[^>]*>(.*?)</h[1-6]\s*>").unwrap());
static RESOURCE_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)kindle:(embed|flow):([0-9a-v]+)(?:\?mime=[a-z0-9.+/-]+)?"#).unwrap()
});

fn field(record: &[u8], pos: usize) -> Option<usize> {
    u32_at(record, pos).map(|n| n as usize)
}

fn index_ref(header: &[u8], pos: usize) -> Option<usize> {
    u32_at(header, pos)
        .filter(|n| *n != 0 && *n != u32::MAX)
        .map(|n| n as usize)
}

fn flow_ranges(record: &[u8], len: usize) -> Option<Vec<Range<usize>>> {
    if record.get(..4) != Some(b"FDST") {
        return None;
    }
    let start = field(record, 4)?;
    let count = field(record, 8)?;
    let entries = record.get(start..)?.get(..count.checked_mul(8)?)?;
    let mut last = 0;
    let ranges: Option<Vec<_>> = entries
        .as_chunks::<8>()
        .0
        .iter()
        .map(|entry| {
            let start = field(entry, 0)?;
            let end = field(entry, 4)?;
            if start < last || start > end || end > len {
                return None;
            }
            last = end;
            Some(start..end)
        })
        .collect();
    ranges.filter(|ranges| !ranges.is_empty())
}

#[derive(Default)]
struct Index<'a> {
    entries: Vec<Entry<'a>>,
    strings: &'a [&'a [u8]],
}

struct Entry<'a> {
    key: &'a [u8],
    tags: HashMap<u8, Vec<usize>>,
}

impl Entry<'_> {
    fn value(&self, tag: u8, index: usize) -> Option<usize> {
        self.tags.get(&tag)?.get(index).copied()
    }
}

fn vint(bytes: &mut &[u8]) -> Option<usize> {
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

fn index_entry<'a>(bytes: &'a [u8], controls: usize, descriptors: &[[u8; 4]]) -> Option<Entry<'a>> {
    let (&key_len, rest) = bytes.split_first()?;
    let (key, rest) = rest.split_at_checked(key_len as usize)?;
    let (control, mut values) = rest.split_at_checked(controls)?;
    let mut control_index = 0;
    let mut active = Vec::new();
    // Variable-length byte counts for all saturated masks precede the tag values.
    for &[tag, arity, mask, end] in descriptors {
        if end == 1 {
            control_index += 1;
            continue;
        }
        let bits = control.get(control_index)? & mask;
        if bits == 0 {
            continue;
        }
        let byte_count = bits == mask && mask.count_ones() > 1;
        let count = if byte_count {
            vint(&mut values)?
        } else {
            usize::from(bits >> mask.trailing_zeros()) * usize::from(arity)
        };
        active.push((tag, count, byte_count));
    }
    let mut tags = HashMap::new();
    for (tag, count, byte_count) in active {
        let out = tags.entry(tag).or_insert_with(Vec::new);
        if byte_count {
            let (mut tag_data, rest) = values.split_at_checked(count)?;
            values = rest;
            while !tag_data.is_empty() {
                out.push(vint(&mut tag_data)?);
            }
        } else {
            if count > values.len() {
                return None;
            }
            for _ in 0..count {
                out.push(vint(&mut values)?);
            }
        }
    }
    Some(Entry { key, tags })
}

fn read_index<'a>(records: &'a [&'a [u8]], number: usize) -> Option<Index<'a>> {
    let meta = *records.get(number)?;
    if meta.get(..4) != Some(b"INDX") {
        return None;
    }
    let start = field(meta, 4)?;
    let tagx = meta.get(start..)?;
    if tagx.get(..4) != Some(b"TAGX") {
        return None;
    }
    let controls = field(tagx, 8)?;
    let (descriptors, remainder) = tagx.get(12..field(tagx, 4)?)?.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let (data, rest) = records
        .get(number + 1..)?
        .split_at_checked(field(meta, 24)?)?;
    let strings = rest.get(..field(meta, 52)?)?;
    let mut entries = Vec::new();
    for record in data {
        if record.get(..4) != Some(b"INDX") {
            return None;
        }
        let table_offset = field(record, 20)?;
        let table = record.get(table_offset..)?;
        if table.get(..4) != Some(b"IDXT") {
            return None;
        }
        let count = field(record, 24)?;
        let offsets = table.get(4..)?.get(..count.checked_mul(2)?)?;
        let mut offsets = offsets
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&n| usize::from(u16::from_be_bytes(n)))
            .chain(std::iter::once(table_offset))
            .peekable();
        while let Some(from) = offsets.next() {
            let Some(&to) = offsets.peek() else { break };
            entries.push(index_entry(record.get(from..to)?, controls, descriptors)?);
        }
    }
    (entries.len() == field(meta, 36)?).then_some(Index { entries, strings })
}

fn cncx(index: &Index<'_>, offset: usize, encoding: u32) -> Option<String> {
    let mut bytes = index.strings.get(offset >> 16)?.get(offset & 0xffff..)?;
    let len = vint(&mut bytes)?;
    Some(decode(bytes.get(..len)?, encoding))
}

// Position of a contiguous slice of source text within an assembled chapter.
struct Span {
    start: usize,
    source: Range<usize>,
}

struct Part {
    name: String,
    flow: usize,
    html: String,
    spans: Vec<Span>,
    // CP1252 offsets count encoded bytes, not bytes of the UTF-8 copy.
    offsets: Option<Vec<usize>>,
}

impl Part {
    fn new(name: String, flow: usize, bytes: &[u8], spans: Vec<Span>, encoding: u32) -> Self {
        let html = decode(bytes, encoding);
        let offsets = (encoding != 65001 || html.len() != bytes.len()).then(|| {
            if encoding == 65001 {
                // Invalid UTF-8 is uncommon. Use the original byte positions
                // of each valid sequence and the start of each replacement.
                let mut offsets = Vec::new();
                let mut source = 0;
                for chunk in bytes.utf8_chunks() {
                    offsets.extend(chunk.valid().char_indices().map(|(i, _)| source + i));
                    source += chunk.valid().len();
                    if !chunk.invalid().is_empty() {
                        offsets.push(source);
                        source += chunk.invalid().len();
                    }
                }
                offsets.push(source);
                offsets
            } else {
                (0..=bytes.len()).collect()
            }
        });
        let offsets = offsets.map(|source| {
            let mut offsets = vec![0; html.len() + 1];
            for ((i, ch), source) in html.char_indices().zip(source) {
                offsets[i..i + ch.len_utf8()].fill(source);
            }
            offsets[html.len()] = bytes.len();
            offsets
        });
        Self {
            name,
            flow,
            html,
            spans,
            offsets,
        }
    }

    fn source_position(&self, offset: usize) -> Option<usize> {
        let offset = match &self.offsets {
            Some(map) => map.get(offset).copied()?,
            None => offset,
        };
        let i = self
            .spans
            .partition_point(|span| span.start <= offset)
            .checked_sub(1)?;
        let span = &self.spans[i];
        let source = span.source.start + offset - span.start;
        (source <= span.source.end).then_some(source)
    }

    fn decoded_position(&self, offset: usize) -> usize {
        self.offsets
            .as_ref()
            .map_or(offset, |map| map.partition_point(|&p| p < offset))
    }
}

fn assemble(
    raw: &[u8],
    flow: &Range<usize>,
    skeletons: &Index<'_>,
    fragments: &Index<'_>,
    encoding: u32,
) -> Option<(Vec<Part>, Vec<Range<usize>>)> {
    let mut parts = Vec::new();
    let mut fragment_sources = Vec::new();
    let mut next_fragment = 0usize;
    for (number, skeleton) in skeletons.entries.iter().enumerate() {
        let start = flow.start.checked_add(skeleton.value(6, 0)?)?;
        let mut source = start.checked_add(skeleton.value(6, 1)?)?;
        let mut assembled = raw.get(start..source)?.to_vec();
        if source > flow.end {
            return None;
        }
        let mut spans = vec![Span {
            start: 0,
            source: start..source,
        }];
        let end_fragment = next_fragment.checked_add(skeleton.value(1, 0)?)?;
        for fragment in fragments.entries.get(next_fragment..end_fragment)? {
            if fragment.value(3, 0)? != number {
                return None;
            }
            let insert = std::str::from_utf8(fragment.key)
                .ok()?
                .parse::<usize>()
                .ok()?
                .checked_sub(start - flow.start)?;
            let end = source.checked_add(fragment.value(6, 1)?)?;
            if end > flow.end || insert > assembled.len() {
                return None;
            }
            let bytes = raw.get(source..end)?;
            assembled.splice(insert..insert, bytes.iter().copied());
            let i = spans.partition_point(|span| span.start < insert);
            for span in &mut spans[i..] {
                span.start += bytes.len();
            }
            if let Some(before) = i.checked_sub(1).and_then(|j| spans.get_mut(j)) {
                let split = before.source.start + insert - before.start;
                if split < before.source.end {
                    let tail = split..before.source.end;
                    before.source.end = split;
                    spans.insert(
                        i,
                        Span {
                            start: insert + bytes.len(),
                            source: tail,
                        },
                    );
                }
            }
            if !bytes.is_empty() {
                spans.insert(
                    i,
                    Span {
                        start: insert,
                        source: source..end,
                    },
                );
            }
            fragment_sources.push(source..end);
            source = end;
        }
        next_fragment = end_fragment;
        parts.push(Part::new(
            decode(skeleton.key, encoding),
            0,
            &assembled,
            spans,
            encoding,
        ));
    }
    (next_fragment == fragments.entries.len() && !parts.is_empty())
        .then_some((parts, fragment_sources))
}

fn loose_parts(flow: usize, bytes: &[u8], start: usize, encoding: u32) -> Vec<Part> {
    // Markup delimiters are ASCII in both supported encodings. Match them
    // on the decoded view, then use the raw ranges for links and positions.
    let part = Part::new(
        String::new(),
        flow,
        bytes,
        vec![Span {
            start: 0,
            source: start..start + bytes.len(),
        }],
        encoding,
    );
    let ranges: Vec<_> = HTML.find_iter(&part.html).map(|m| m.range()).collect();
    if ranges.len() <= 1 {
        if let Some(range) = ranges.first() {
            // Ignore text before the document only when it's an XML prolog
            // or whitespace. Trailing fragments can contain the entire body.
            if part.html[range.end..]
                .trim_matches(['\0', ' ', '\r', '\n', '\t'])
                .is_empty()
            {
                return vec![part];
            }
        } else if !TAG.is_match(&part.html) {
            return Vec::new();
        }
    }
    let mut boundaries: Vec<_> = ranges.iter().skip(1).map(|r| r.start).collect();
    boundaries.push(part.html.len());
    if boundaries.len() == 1 {
        return vec![part];
    }
    let mut from = start;
    boundaries
        .into_iter()
        .map(|end| {
            let to = part.source_position(end).unwrap_or(start + bytes.len());
            let this = Part::new(
                String::new(),
                flow,
                &bytes[from - start..to - start],
                vec![Span {
                    start: 0,
                    source: from..to,
                }],
                encoding,
            );
            from = to;
            this
        })
        .collect()
}

fn attributes(tag: &str) -> impl Iterator<Item = (&str, String)> {
    ATTR.captures_iter(tag.trim_end().trim_end_matches('/'))
        .map(|attr| {
            let key = attr.get(1).unwrap().as_str();
            let value = (2..=4).find_map(|i| attr.get(i)).map_or("", |m| m.as_str());
            (key, decode_entities(value).into_owned())
        })
}

fn attr<'a>(attrs: &'a [(&str, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn base32(value: &str) -> Option<usize> {
    usize::from_str_radix(value, 32).ok()
}

fn fid_off(value: &str) -> Option<(usize, usize)> {
    let (fid, off) = value.strip_prefix("kindle:pos:fid:")?.split_once(":off:")?;
    Some((base32(fid)?, base32(off)?))
}

fn frag_position(fragments: &[Range<usize>], fid: usize, off: usize) -> Option<usize> {
    let fragment = fragments.get(fid)?;
    (off <= fragment.len()).then(|| fragment.start + off)
}

struct Links {
    // Source slices are sorted separately from the reading order.
    source: Vec<(Range<usize>, usize, usize)>,
    anchors: HashMap<String, Vec<(usize, String)>>,
    paths: HashMap<String, usize>,
    flows: HashMap<usize, String>,
    images: HashMap<usize, String>,
    fragments: Vec<Range<usize>>,
}

impl Links {
    fn new(
        parts: &[Part],
        images: &[(u32, &'static str, Vec<u8>)],
        fragments: Vec<Range<usize>>,
    ) -> Self {
        let mut links = Self {
            source: Vec::new(),
            anchors: HashMap::new(),
            paths: HashMap::new(),
            flows: HashMap::new(),
            images: images
                .iter()
                .map(|(id, ext, _)| (*id as usize, format!("images/{id:05}.{ext}")))
                .collect(),
            fragments,
        };
        for (n, part) in parts.iter().enumerate() {
            for span in &part.spans {
                if !span.source.is_empty() {
                    links.source.push((span.source.clone(), n, span.start));
                }
            }
            for path in [
                part.name.clone(),
                chapter_file(n),
                format!("part{n:04}.xhtml"),
            ] {
                if !path.is_empty() {
                    links.paths.insert(path, n);
                }
            }
            links
                .flows
                .entry(part.flow)
                .or_insert_with(|| chapter_file(n));
            for tag in TAG.captures_iter(&part.html) {
                if tag.get(1).is_none_or(|m| !m.as_str().is_empty()) {
                    continue;
                }
                let attrs: Vec<_> = attributes(&tag[3]).collect();
                if let Some(id) = anchor_id(&attrs, &tag[2]) {
                    for key in ["id", "aid", "name"] {
                        if let Some(value) = attr(&attrs, key) {
                            links
                                .anchors
                                .entry(value.into())
                                .or_default()
                                .push((n, id.into()));
                        }
                    }
                }
            }
        }
        links
            .source
            .sort_unstable_by_key(|(range, _, _)| range.start);
        links
    }

    fn target(&self, parts: &[Part], source: usize) -> Option<(usize, usize)> {
        let i = self
            .source
            .partition_point(|(range, _, _)| range.start <= source)
            .checked_sub(1)?;
        let (range, n, offset) = &self.source[i];
        range.contains(&source).then(|| {
            (
                *n,
                parts[*n].decoded_position(offset + source - range.start),
            )
        })
    }

    fn resource(&self, kind: &str, id: &str) -> Option<&str> {
        let id = base32(id)?;
        let map = if kind.eq_ignore_ascii_case("embed") {
            &self.images
        } else {
            &self.flows
        };
        map.get(&id).map(String::as_str)
    }

    fn resources_in(&self, text: &str) -> String {
        RESOURCE_URL
            .replace_all(text, |caps: &Captures<'_>| {
                self.resource(&caps[1], &caps[2])
                    .unwrap_or(&caps[0])
                    .to_owned()
            })
            .into_owned()
    }

    fn href(&self, chapter: usize, href: &str) -> Option<String> {
        if href.contains(':') || href.starts_with("//") {
            return None;
        }
        let (path, id) = href
            .split_once('#')
            .or_else(|| href.strip_prefix("aid=").map(|id| ("", id)))
            .unwrap_or((href, ""));
        let id = percent_decode_str(id.trim_start_matches("aid=")).decode_utf8_lossy();
        let path = percent_decode_str(path).decode_utf8_lossy();
        let part = self
            .paths
            .get(path.as_ref())
            .or_else(|| self.paths.get(path.rsplit('/').next()?));
        if id.is_empty() {
            return part.map(|&n| chapter_file(n));
        }
        let targets = self.anchors.get(id.as_ref())?;
        let preferred = part.copied().unwrap_or(chapter);
        let (n, id) = targets
            .iter()
            .find(|(n, _)| *n == preferred)
            .or_else(|| (targets.iter().all(|(n, _)| *n == targets[0].0)).then_some(&targets[0]))?;
        Some(format!("{}#{id}", chapter_file(*n)))
    }
}

fn anchor_id<'a>(attrs: &'a [(&str, String)], tag: &str) -> Option<&'a str> {
    attr(attrs, "id")
        .or_else(|| attr(attrs, "aid"))
        .or_else(|| {
            (tag.eq_ignore_ascii_case("a"))
                .then(|| attr(attrs, "name"))
                .flatten()
        })
}

fn offset_link(links: &Links, attrs: &[(&str, String)]) -> Option<usize> {
    let href = attr(attrs, "href").unwrap_or_default();
    if let Some((fid, off)) = fid_off(href) {
        return frag_position(&links.fragments, fid, off);
    }
    attr(attrs, "filepos")
        .or_else(|| href.strip_prefix("filepos="))
        .or_else(|| href.strip_prefix("#filepos"))?
        .trim()
        .parse()
        .ok()
}

fn destination(source: usize, chapter: usize) -> String {
    format!("{}#filepos{source}", chapter_file(chapter))
}

fn toc_from_index(
    index: &Index<'_>,
    encoding: u32,
    links: &Links,
    parts: &[Part],
    offsets: &mut [BTreeMap<usize, Vec<usize>>],
) -> Vec<TocEntry> {
    index
        .entries
        .iter()
        .filter_map(|entry| {
            let label = cncx(index, entry.value(3, 0)?, encoding)?;
            let source = entry
                .value(6, 0)
                .zip(entry.value(6, 1))
                .and_then(|(fid, off)| frag_position(&links.fragments, fid, off))
                .or_else(|| entry.value(1, 0))?;
            let (n, target) = links.target(parts, source)?;
            let anchors = offsets[n].entry(target).or_default();
            if !anchors.contains(&source) {
                anchors.push(source);
            }
            Some(TocEntry {
                label,
                href: destination(source, n),
                depth: entry.value(4, 0).unwrap_or(0),
            })
        })
        .collect()
}

fn push_position(
    part: &Part,
    positions: &mut Vec<(usize, usize)>,
    source_at: usize,
    output: usize,
) {
    if let Some(source) = part.source_position(source_at) {
        if positions
            .last()
            .is_none_or(|&(s, o)| source > s && output > o)
        {
            positions.push((source, output));
        }
    }
}

fn tag_output(
    chapter: usize,
    tag: &Captures<'_>,
    attrs: &[(&str, String)],
    links: &Links,
    parts: &[Part],
) -> String {
    let name = &tag[2];
    let lower = name.to_ascii_lowercase();
    let mut output = format!("<{name}");
    let filepos = offset_link(links, attrs).and_then(|source| {
        links
            .target(parts, source)
            .map(|(n, _)| destination(source, n))
    });
    let image = (lower == "img")
        .then(|| {
            attr(attrs, "recindex")?
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|id| links.images.get(&id))
        })
        .flatten();
    if let Some(id) = anchor_id(attrs, name).filter(|_| attr(attrs, "id").is_none()) {
        output.push_str(&format!(" id=\"{}\"", escape_attr(id)));
    }
    for (key, value) in attrs {
        let normalized = key.to_ascii_lowercase();
        if matches!(normalized.as_str(), "recindex" | "filepos")
            || (normalized == "href" && filepos.is_some())
            || (normalized == "src" && image.is_some())
        {
            continue;
        }
        let rewritten = if normalized == "href" {
            links
                .href(chapter, value)
                .unwrap_or_else(|| links.resources_in(value))
        } else {
            links.resources_in(value)
        };
        output.push_str(&format!(" {key}=\"{}\"", escape_attr(&rewritten)));
    }
    if let Some(href) = filepos {
        output.push_str(&format!(" href=\"{}\"", escape_attr(&href)));
    }
    if let Some(src) = image {
        output.push_str(&format!(" src=\"{}\"", escape_attr(src)));
    }
    if tag[3].trim_end().ends_with('/') || crate::mobi::VOID.contains(&lower.as_str()) {
        output.push('/');
    }
    output.push('>');
    output
}

fn add_anchors(output: &mut String, sources: &[usize]) {
    for source in sources {
        output.push_str(&format!("<span id=\"filepos{source}\"></span>"));
    }
}

fn text_output(
    part: &Part,
    markup: &mut String,
    positions: &mut Vec<(usize, usize)>,
    links: &Links,
    offsets: &BTreeMap<usize, Vec<usize>>,
    range: Range<usize>,
    style: bool,
) {
    let snippet = &part.html[range.clone()];
    if style {
        markup.push_str(&xml_text(&links.resources_in(&decode_entities(snippet))));
        return;
    }
    let mut from = range.start;
    for (&at, sources) in offsets.range(range.clone()) {
        let at = (from..=at)
            .rev()
            .find(|&i| part.html.is_char_boundary(i))
            .unwrap_or(from);
        append_text(part, markup, positions, from..at);
        add_anchors(markup, sources);
        from = at;
    }
    append_text(part, markup, positions, from..range.end);
}

fn append_text(
    part: &Part,
    markup: &mut String,
    positions: &mut Vec<(usize, usize)>,
    range: Range<usize>,
) {
    if range.is_empty() {
        return;
    }
    let snippet = part.html[range.clone()].trim_end_matches('\0');
    if !snippet.trim().is_empty() {
        push_position(part, positions, range.start, markup.len());
    }
    markup.push_str(&xml_text(&decode_entities(snippet)));
    if !snippet.trim().is_empty() {
        push_position(part, positions, range.end, markup.len());
    }
}

fn chapter(
    n: usize,
    parts: &[Part],
    links: &Links,
    offsets: &BTreeMap<usize, Vec<usize>>,
    default_css: &[&str],
    title: &str,
) -> Chapter {
    let part = &parts[n];
    let html = &part.html;
    let mut markup = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    let mut positions = Vec::new();
    let (mut root, mut head_open, mut head_close, mut body_open) = (None, None, None, None);
    for tag in TAG.captures_iter(html) {
        let Some(name) = tag.get(2) else { continue };
        let name = name.as_str().to_ascii_lowercase();
        match (name.as_str(), &tag[1]) {
            ("html", "") if root.is_none() => root = Some(tag),
            ("head", "") if head_open.is_none() => head_open = Some(tag),
            ("head", "/") if head_close.is_none() => head_close = Some(tag),
            ("body", "") => {
                body_open = Some(tag);
                break;
            }
            _ => {}
        }
    }
    let emit_open = |tag: Option<&Captures<'_>>, name: &str| {
        tag.map_or_else(
            || format!("<{name}>"),
            |tag| {
                let attrs: Vec<_> = attributes(&tag[3]).collect();
                let out = tag_output(n, tag, &attrs, links, parts);
                format!(
                    "<{name}{}>",
                    out[1 + tag[2].len()..]
                        .trim_end_matches('>')
                        .trim_end_matches('/')
                )
            },
        )
    };
    let root = emit_open(root.as_ref(), "html");
    if root.contains(" xmlns=") {
        markup.push_str(&root);
    } else {
        markup.push_str("<html xmlns=\"http://www.w3.org/1999/xhtml\"");
        markup.push_str(&root[5..]);
    }
    markup.push_str("<head>");
    let (body_open, head_open, head_close) =
        (body_open.as_ref(), head_open.as_ref(), head_close.as_ref());
    let mut head_end = 0;
    if let Some(head) = head_open {
        let from = head.get(0).unwrap().end();
        let to = head_close
            .or(body_open)
            .map_or(from, |tag| tag.get(0).unwrap().start());
        head_end = head_close.map_or(to, |tag| tag.get(0).unwrap().end());
        if let Some(head) = html.get(from..to) {
            let mut header = Markup {
                chapter: n,
                parts,
                links,
                offsets: &BTreeMap::new(),
                output: &mut markup,
                positions: &mut Vec::new(),
            };
            header.emit(head, from);
        }
    }
    add_head(&mut markup, default_css, title);
    markup.push_str("</head>");
    markup.push_str(&emit_open(body_open, "body"));
    let body_start = body_open.map_or(head_end, |tag| tag.get(0).unwrap().end());
    let mut body = Markup {
        chapter: n,
        parts,
        links,
        offsets,
        output: &mut markup,
        positions: &mut positions,
    };
    body.emit(&html[body_start..], body_start);
    markup.push_str("</body></html>\n");
    Chapter { markup, positions }
}

struct Markup<'a> {
    chapter: usize,
    parts: &'a [Part],
    links: &'a Links,
    offsets: &'a BTreeMap<usize, Vec<usize>>,
    output: &'a mut String,
    positions: &'a mut Vec<(usize, usize)>,
}

impl Markup<'_> {
    fn emit(&mut self, source: &str, start: usize) {
        let part = &self.parts[self.chapter];
        let mut from = start;
        let mut open: Vec<&str> = Vec::new();
        for tag in TAG.captures_iter(source) {
            let m = tag.get(0).unwrap();
            let at = start + m.start();
            let end = start + m.end();
            let in_style = open.iter().any(|name| name.eq_ignore_ascii_case("style"));
            text_output(
                part,
                self.output,
                self.positions,
                self.links,
                self.offsets,
                from..at,
                in_style,
            );
            from = end;
            let Some(name) = tag.get(2).map(|m| m.as_str()) else {
                if in_style && m.as_str().starts_with("<![CDATA[") {
                    let css = &m.as_str()[9..m.as_str().len() - 3];
                    self.output
                        .push_str(&xml_text(&self.links.resources_in(css)));
                }
                continue;
            };
            let lower = name.to_ascii_lowercase();
            // Closing the shell here would hide trailing fragments rescued
            // from a flow without usable indexes.
            if matches!(lower.as_str(), "html" | "head" | "body") {
                continue;
            }
            let closing = &tag[1] == "/";
            if closing {
                if let Some(i) = open.iter().rposition(|n| n.eq_ignore_ascii_case(name)) {
                    while open.len() > i {
                        let name = open.pop().unwrap();
                        self.output.push_str(&format!("</{name}>"));
                    }
                }
                continue;
            }
            if crate::mobi::CLOSES_P.contains(&lower.as_str())
                && open.last().is_some_and(|n| n.eq_ignore_ascii_case("p"))
            {
                let name = open.pop().unwrap();
                self.output.push_str(&format!("</{name}>"));
            }
            let attrs: Vec<_> = attributes(&tag[3]).collect();
            // The source may be CP1252, but the EPUB documents are UTF-8.
            if lower == "meta"
                && (attr(&attrs, "charset").is_some()
                    || attr(&attrs, "http-equiv")
                        .is_some_and(|v| v.eq_ignore_ascii_case("content-type")))
            {
                continue;
            }
            let emitted = tag_output(self.chapter, &tag, &attrs, self.links, self.parts);
            let void = emitted.ends_with("/>");
            if !void {
                self.output.push_str(&emitted);
                open.push(name);
            }
            if !in_style && lower != "style" {
                for sources in self.offsets.range(at..end).map(|(_, v)| v) {
                    add_anchors(self.output, sources);
                }
            }
            if void {
                self.output.push_str(&emitted);
            }
        }
        text_output(
            part,
            self.output,
            self.positions,
            self.links,
            self.offsets,
            from..start + source.len(),
            open.iter().any(|name| name.eq_ignore_ascii_case("style")),
        );
        for name in open.into_iter().rev() {
            self.output.push_str(&format!("</{name}>"));
        }
    }
}

fn add_head(output: &mut String, css: &[&str], title: &str) {
    if !output.contains("<title") {
        output.push_str(&format!("<title>{}</title>", xml_text(title)));
    }
    for path in css {
        output.push_str(&format!(
            "<link rel=\"stylesheet\" type=\"text/css\" href=\"{path}\"/>"
        ));
    }
}

fn chapter_label(html: &str, n: usize) -> String {
    HEADING
        .captures_iter(html)
        .find_map(|capture| {
            let text = TAG.replace_all(&capture[1], "");
            let text = decode_entities(&text);
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        })
        .unwrap_or_else(|| format!("Chapter {}", n + 1))
}

fn content(
    parts: &[Part],
    mut resources: Vec<(usize, Resource)>,
    fragments: Vec<Range<usize>>,
    toc: &Index<'_>,
    mobi: &Mobi,
) -> Result<Content, Error> {
    if parts.is_empty() {
        bail!("KF8 has no readable HTML flow");
    }
    let mut links = Links::new(parts, &mobi.images, fragments);
    links.flows.extend(
        resources
            .iter()
            .map(|(flow, resource)| (*flow, resource.path.clone())),
    );
    for (_, res) in &mut resources {
        res.data = links.resources_in(&res.data);
    }
    let mut offsets = vec![BTreeMap::new(); parts.len()];
    for part in parts {
        for tag in TAG
            .captures_iter(&part.html)
            .filter(|t| t.get(1).is_some_and(|m| m.as_str().is_empty()))
        {
            let attrs: Vec<_> = attributes(&tag[3]).collect();
            if let Some((source, n, at)) = offset_link(&links, &attrs)
                .and_then(|source| links.target(parts, source).map(|(n, at)| (source, n, at)))
            {
                let anchors = offsets[n].entry(at).or_insert_with(Vec::new);
                if !anchors.contains(&source) {
                    anchors.push(source);
                }
            }
        }
    }
    let mut toc = toc_from_index(toc, mobi.info.encoding, &links, parts, &mut offsets);
    if toc.is_empty() {
        toc = parts
            .iter()
            .enumerate()
            .map(|(n, part)| TocEntry {
                label: chapter_label(&part.html, n),
                href: chapter_file(n),
                depth: 0,
            })
            .collect();
    }
    let default_css: Vec<_> = resources
        .iter()
        .filter(|(_, res)| res.mime == "text/css")
        .map(|(_, res)| res.path.as_str())
        .collect();
    let chapters: Vec<_> = parts
        .iter()
        .enumerate()
        .map(|(n, part)| {
            let css = if RESOURCE_URL.captures_iter(&part.html).any(|url| {
                url[1].eq_ignore_ascii_case("flow")
                    && links
                        .resource(&url[1], &url[2])
                        .is_some_and(|path| path.ends_with(".css"))
            }) {
                &[][..]
            } else {
                &default_css
            };
            chapter(
                n,
                parts,
                &links,
                &offsets[n],
                css,
                mobi.info.title.as_deref().unwrap_or("Untitled"),
            )
        })
        .collect();
    if !chapters.iter().any(|chapter: &Chapter| {
        !chapter.positions.is_empty()
            || chapter.markup.contains("<img")
            || chapter.markup.contains("<svg")
    }) {
        bail!("KF8 has no visible text or images");
    }
    Ok(Content {
        chapters,
        resources: resources.into_iter().map(|(_, r)| r).collect(),
        toc,
    })
}

pub(super) fn parse(records: &[&[u8]], raw: &[u8], mobi: &Mobi) -> Result<Content, Error> {
    let header_len = 16 + field(records[0], 20).unwrap_or(0);
    let header = records[0]
        .get(..header_len)
        .context("truncated KF8 header")?;
    let fdst = index_ref(header, 0xc0)
        .and_then(|i| records.get(i).copied())
        .filter(|r| r.starts_with(b"FDST"))
        .or_else(|| records.iter().copied().find(|r| r.starts_with(b"FDST")));
    let flows = match fdst {
        Some(record) => {
            flow_ranges(record, raw.len()).ok_or_else(|| format_err!("invalid KF8 FDST table"))?
        }
        None => std::iter::once(0..raw.len()).collect(),
    };
    let skel = index_ref(header, 0xfc);
    let frag = index_ref(header, 0xf8);
    let encoding = mobi.info.encoding;
    let reconstructed = skel.zip(frag).and_then(|(s, f)| {
        let skeletons = read_index(records, s)?;
        let fragments = read_index(records, f)?;
        assemble(raw, &flows[0], &skeletons, &fragments, encoding)
    });
    let (mut parts, fragments) = reconstructed.unwrap_or_else(|| {
        let flow = &flows[0];
        (
            loose_parts(0, &raw[flow.clone()], flow.start, encoding),
            Vec::new(),
        )
    });
    let mut resources = Vec::new();
    for (n, range) in flows.iter().enumerate().skip(1) {
        let data = decode(&raw[range.clone()], encoding);
        let data = data.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if data.is_empty() {
            continue;
        }
        if data.contains("<svg") && !BODY.is_match(data) && !HTML.is_match(data) {
            resources.push((
                n,
                Resource {
                    path: format!("flow{n:04}.svg"),
                    mime: "image/svg+xml",
                    data: data.into(),
                },
            ));
        } else if TAG.is_match(data) {
            parts.extend(loose_parts(n, &raw[range.clone()], range.start, encoding));
        } else if data.contains('{') || data.starts_with('@') {
            resources.push((
                n,
                Resource {
                    path: format!("flow{n:04}.css"),
                    mime: "text/css",
                    data: data.into(),
                },
            ));
        }
    }
    let toc = index_ref(header, 0xf4)
        .and_then(|i| read_index(records, i))
        .unwrap_or_default();
    content(&parts, resources, fragments, &toc, mobi)
}

pub(super) fn from_html(mobi: &Mobi) -> Result<Content, Error> {
    content(
        &loose_parts(0, mobi.html.as_bytes(), 0, 65001),
        Vec::new(),
        Vec::new(),
        &Index::default(),
        mobi,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobi::MobiInfo;

    #[test]
    fn source_position_rejects_offsets_past_decoded_end() {
        let part = Part::new(
            String::new(),
            0,
            b"\x80",
            vec![Span {
                start: 0,
                source: 10..11,
            }],
            1252,
        );
        assert_eq!(part.html, "€");
        assert_eq!(part.source_position(part.html.len()), Some(11));
        assert_eq!(part.source_position(part.html.len() + 1), None);
    }

    #[test]
    fn markup_skips_filepos_anchors_inside_style() {
        let html = "<STYLE>p { color: red; }</STYLE><p>Text</p><style>p { color: blue; }";
        let parts = loose_parts(0, html.as_bytes(), 0, 65001);
        let links = Links::new(&parts, &[], Vec::new());
        let offsets = BTreeMap::from([
            (html.find("STYLE").unwrap(), vec![1]),
            (html.find("red").unwrap(), vec![2]),
            (html.find("Text").unwrap(), vec![3]),
            (html.find("blue").unwrap(), vec![4]),
        ]);
        let mut output = String::new();
        Markup {
            chapter: 0,
            parts: &parts,
            links: &links,
            offsets: &offsets,
            output: &mut output,
            positions: &mut Vec::new(),
        }
        .emit(html, 0);

        assert_eq!(
            output,
            "<STYLE>p { color: red; }</STYLE><p><span id=\"filepos3\"></span>Text</p>\
             <style>p { color: blue; }</style>"
        );
    }

    fn put(record: &mut [u8], at: usize, value: usize) {
        record[at..at + 4].copy_from_slice(&(value as u32).to_be_bytes());
    }

    fn push_vint(bytes: &mut Vec<u8>, mut value: usize) {
        let mut digits = [0; 5];
        let mut i = digits.len() - 1;
        digits[i] = (value & 127) as u8 | 128;
        value >>= 7;
        while value > 0 {
            i -= 1;
            digits[i] = (value & 127) as u8;
            value >>= 7;
        }
        bytes.extend_from_slice(&digits[i..]);
    }

    fn index(tags: &[[u8; 4]], rows: &[(&str, u8, &[usize])], strings: &[u8]) -> [Vec<u8>; 3] {
        let mut meta = vec![0; 192];
        meta[..4].copy_from_slice(b"INDX");
        put(&mut meta, 4, 192);
        put(&mut meta, 24, 1);
        put(&mut meta, 36, rows.len());
        put(&mut meta, 52, usize::from(!strings.is_empty()));
        meta.extend_from_slice(b"TAGX");
        meta.extend_from_slice(&((16 + tags.len() * 4) as u32).to_be_bytes());
        meta.extend_from_slice(&1u32.to_be_bytes());
        for tag in tags {
            meta.extend_from_slice(tag);
        }
        meta.extend_from_slice(&[0, 0, 0, 1]);

        let mut data = vec![0; 192];
        data[..4].copy_from_slice(b"INDX");
        put(&mut data, 4, 192);
        put(&mut data, 24, rows.len());
        let mut offsets = Vec::new();
        for (label, flags, values) in rows {
            offsets.extend_from_slice(&(data.len() as u16).to_be_bytes());
            data.push(label.len() as u8);
            data.extend_from_slice(label.as_bytes());
            data.push(*flags);
            for &value in *values {
                push_vint(&mut data, value);
            }
        }
        let idxt = data.len();
        put(&mut data, 20, idxt);
        data.extend_from_slice(b"IDXT");
        data.extend(offsets);
        [meta, data, strings.to_vec()]
    }

    #[test]
    fn reconstructs_fragments_flows_images_links_toc_and_source_positions() {
        let shell = b"<html><head><link rel=\"stylesheet\" href=\"kindle:flow:0001?mime=text/css\"/></head><body><section></section></body></html>";
        let first = b"<h1>First heading</h1><p>Price \x80 and a <a href=\"kindle:pos:fid:0002:off:0000\">note</a>.</p><img src=\"kindle:embed:000A?mime=image/png\"/>";
        let next = b"<p>Another <a href=\"#aid=note2\">link</a>.</p>";
        let second =
            b"<h1 aid=\"note2\">Second heading</h1><p>Note contents <img recindex=10/></p>";
        let insertion = shell.windows(10).position(|s| s == b"</section>").unwrap();
        let chapter2 = shell.len() + first.len() + next.len();
        let second_offset = chapter2 + shell.len();
        let main = [shell.as_slice(), first, next, shell, second].concat();
        let css = b"p { background-image: url(kindle:embed:000A?mime=image/png); }";
        let raw = [main.as_slice(), css].concat();

        let mut header = vec![0; 16 + 0x108];
        put(&mut header, 20, 0x108);
        put(&mut header, 0xc0, 1);
        put(&mut header, 0xfc, 2);
        put(&mut header, 0xf8, 4);
        put(&mut header, 0xf4, 6);
        let mut fdst = b"FDST".to_vec();
        for value in [12, 2, 0, main.len(), main.len(), raw.len()] {
            fdst.extend_from_slice(&(value as u32).to_be_bytes());
        }
        let [skel, skel_rows, _] = index(
            &[[1, 1, 1, 0], [6, 2, 2, 0]],
            &[
                ("SKEL0", 3, &[2, 0, shell.len()]),
                ("SKEL1", 3, &[1, chapter2, shell.len()]),
            ],
            &[],
        );
        let [frag, frag_rows, _] = index(
            &[[3, 1, 1, 0], [6, 2, 2, 0]],
            &[
                (&insertion.to_string(), 3, &[0, 0, first.len()]),
                (
                    &(insertion + first.len()).to_string(),
                    3,
                    &[0, first.len(), next.len()],
                ),
                (
                    &(chapter2 + insertion).to_string(),
                    3,
                    &[1, 0, second.len()],
                ),
            ],
            &[],
        );
        let [ncx, ncx_rows, strings] = index(
            &[[3, 1, 1, 0], [4, 1, 2, 0], [6, 2, 4, 0]],
            &[("0", 7, &[0, 0, 0, 0]), ("1", 7, &[8, 1, 2, 0])],
            b"\x87Part A!\x87Part B!",
        );
        let records: Vec<_> = [
            &header, &fdst, &skel, &skel_rows, &frag, &frag_rows, &ncx, &ncx_rows, &strings,
        ]
        .into_iter()
        .map(Vec::as_slice)
        .collect();
        let mobi = Mobi {
            info: MobiInfo {
                encoding: 1252,
                ..Default::default()
            },
            html: String::new(),
            images: vec![(10, "png", vec![0])],
        };
        let out = parse(&records, &raw, &mobi).unwrap();
        assert_eq!(out.chapters.len(), 2);
        let a = &out.chapters[0];
        let b = &out.chapters[1];
        for chapter in &out.chapters {
            roxmltree::Document::parse(&chapter.markup).unwrap();
            assert!(chapter.markup.contains("href=\"flow0001.css\""));
            assert!(chapter.markup.contains("src=\"images/00010.png\""));
        }
        assert!(a.markup.contains("Price €"));
        assert!(a.markup.contains("First heading"));
        assert!(a.markup.contains("Another "));
        assert!(a.markup.contains("href=\"ch0001.xhtml#note2\""));
        let raw_href = format!("ch0001.xhtml#filepos{second_offset}");
        assert!(a.markup.contains(&raw_href));
        assert!(b.markup.contains(&format!("id=\"filepos{second_offset}\"")));
        assert!(out.resources[0].data.contains("url(images/00010.png)"));
        assert_eq!(out.toc[0].label, "Part A!");
        assert_eq!(out.toc[1].label, "Part B!");
        assert_eq!(out.toc[1].depth, 1);
        assert_eq!(out.toc[1].href, raw_href);
        let (source, output) = a
            .positions
            .iter()
            .find(|&&(_, p)| a.markup[p..].starts_with("Price "))
            .unwrap();
        assert_eq!(&raw[*source..][..6], b"Price ");
        assert!(a.markup[*output..].starts_with("Price €"));
    }

    #[test]
    fn fallback_preserves_html_css_and_resolves_filepos_links() {
        let first =
            "<html><head><link href=\"kindle:flow:3?mime=text/css\" rel=\"stylesheet\"/></head>\
            <body><p>Opening paragraph <a filepos=0000000000>1</a></p></body></html>";
        let second = "<body><p id=\"back\">Follow-up paragraph.</p></body>";
        let target = first.len() + second.find("<p").unwrap();
        let first = first.replace("0000000000", &format!("{target:010}"));
        let style = "p { font-weight: bold; }";
        let raw = format!("{first}{second}{style}");
        let mut header = vec![0; 16 + 0x108];
        put(&mut header, 20, 0x108);
        put(&mut header, 0xc0, 1);
        let mut fdst = b"FDST".to_vec();
        let boundary = first.len() + second.len();
        for value in [
            12,
            4,
            0,
            first.len(),
            first.len(),
            boundary,
            boundary,
            boundary,
            boundary,
            raw.len(),
        ] {
            fdst.extend_from_slice(&(value as u32).to_be_bytes());
        }
        let mut mobi = Mobi {
            info: MobiInfo {
                version: 8,
                encoding: 65001,
                ..Default::default()
            },
            html: String::new(),
            images: Vec::new(),
        };
        let out = parse(&[&header, &fdst], raw.as_bytes(), &mobi).unwrap();
        assert_eq!(out.chapters.len(), 2);
        assert!(out.chapters[0]
            .markup
            .contains(&format!("href=\"ch0001.xhtml#filepos{target}\"")));
        assert!(out.chapters[1]
            .markup
            .contains(&format!("id=\"filepos{target}\"")));
        assert!(out.resources.iter().any(|res| res.data == style));
        mobi.html = out.into_html();
        assert!(mobi.html.contains(&format!("<style>{style}</style>")));
        let round_trip = from_html(&mobi).unwrap();
        assert_eq!(round_trip.chapters.len(), 2);
        for chapter in round_trip.chapters {
            roxmltree::Document::parse(&chapter.markup).unwrap();
        }
    }

    #[test]
    fn tagx_decodes_extended_counts_and_rejects_truncation() {
        let descriptors = [[6, 1, 3, 0], [0, 0, 0, 1], [9, 1, 1, 0]];
        let entry = [1, b'x', 3, 1, 0x83, 0x80, 1, 0x81, 0xff];
        let parsed = index_entry(&entry, 2, &descriptors).unwrap();
        assert_eq!(parsed.tags[&6], [0, 129]);
        assert_eq!(parsed.tags[&9], [127]);
        assert!(index_entry(&entry[..8], 2, &descriptors).is_none());
    }
}
