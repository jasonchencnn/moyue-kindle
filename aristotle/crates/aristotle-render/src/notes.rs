// SPDX-License-Identifier: AGPL-3.0-or-later
//! Footnotes: what a tapped link points at, as text for a popup.
//!
//! Plato's engine keeps only a link's `href`, so the note is found again in
//! the book's source: the target file is parsed with Plato's XML parser,
//! the element with the fragment's id is located, and the note's text is
//! taken from it ([`note_text`]). Whether a link is a footnote at all
//! ([`is_footnote`]) is decided from the markup around both ends:
//!
//! - EPUB 3 and DPUB-ARIA semantics: `epub:type="noteref"` or
//!   `role="doc-noteref"` on the link, `footnote`, `endnote`, `rearnote`
//!   or `note` (`doc-footnote`, `doc-endnote`) on the target or an
//!   ancestor;
//! - classes and ids that publishers and converters use (`footnote`,
//!   `fn`, `note`, `przypis`, calibre's `filepos12345`);
//! - the link text: a short marker such as `1`, `[12]`, `iv`, `*` or `†`,
//!   usually set as a superscript.
//!
//! Anything else (a cross reference, a table of contents entry) is a plain
//! link the reader follows.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use percent_encoding::percent_decode_str;
use plato_core::document::html::dom::NodeRef;
use plato_core::document::html::xml::XmlParser;
use plato_core::helpers::{decode_entities, Normalize};
use zip::ZipArchive;

use crate::richtext::{self, Block, RichText};

/// Notes longer than this are cut (with an ellipsis): a popup is for a
/// note, not for a chapter that a link happened to point at.
const MAX_NOTE: usize = 2400;

/// A link split into the archive path it points at and its fragment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: String,
    pub fragment: Option<String>,
}

/// Resolve `href` (as written in the book) against the spine item `base`.
/// `None` for external links.
pub fn target(base: &str, href: &str) -> Option<Target> {
    let lower = href.to_ascii_lowercase();
    if lower.contains("://") || lower.starts_with("mailto:") || lower.starts_with("tel:") {
        return None;
    }
    let (file, fragment) = match href.split_once('#') {
        Some((f, frag)) => (f, Some(frag.to_string()).filter(|s| !s.is_empty())),
        None => (href, None),
    };
    let path = if file.is_empty() {
        base.to_string()
    } else {
        let parent = Path::new(base).parent().unwrap_or_else(|| Path::new(""));
        parent.join(file).normalize().to_string_lossy().into_owned()
    };
    Some(Target { path, fragment })
}

/// Publisher CSS locks detected inside an EPUB book's stylesheets.
///
/// When fine typesetting (`fine_typesetting = true`) is active, crengine
/// honours the book's own CSS rules over default reader settings:
/// - `has_embedded_fonts`: the book declares `@font-face` rules so when
///   `embedded_fonts = true`, the book's built-in fonts override the reader's
///   font picker.
/// - `locks_line_height`: the book's CSS sets an explicit `line-height` on
///   body/paragraph selectors, which overrides `setDefaultInterlineSpace`
///   while fine typesetting is enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FineBookLocks {
    pub has_embedded_fonts: bool,
    pub locks_line_height: bool,
}

/// Strip `/* ... */` comments from CSS text before inspecting rules.
fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let bytes = css.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            let ch = css[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Whether a CSS selector targets main body text (`body`, `html`, `p`, `*`,
/// `p.class`, `.body`, `.content`, `.paragraph`, `.maintext`, etc.) rather
/// than isolated headings/captions/footnotes.
fn selector_targets_body(selector_list: &str) -> bool {
    for sel in selector_list.split(',') {
        let sel = sel.trim().to_ascii_lowercase();
        if sel.is_empty() || sel.starts_with('@') {
            continue;
        }
        // Take the last compound selector after combinators.
        let last = sel
            .split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
            .rfind(|s| !s.is_empty())
            .unwrap_or("");
        if matches!(last, "body" | "html" | "p" | "*") {
            return true;
        }
        if last.starts_with("p.") || last.starts_with("body.") {
            // Exclude obvious non-body paragraph classes like caption/title/footnote/quote.
            let cls = last.split_once('.').map(|(_, c)| c).unwrap_or("");
            if !cls.contains("title")
                && !cls.contains("caption")
                && !cls.contains("footnote")
                && !cls.contains("note")
                && !cls.contains("header")
                && !cls.contains("footer")
                && !cls.contains("copyright")
                && !cls.contains("epigraph")
                && !cls.contains("poem")
                && !cls.contains("poetry")
                && !cls.contains("quote")
                && !cls.contains("pic")
                && !cls.contains("img")
            {
                return true;
            }
        }
    }
    false
}

/// Whether a CSS declaration block sets an explicit (non-`normal`/`inherit`)
/// `line-height` value.
fn block_locks_line_height(block: &str) -> bool {
    for decl in block.split(';') {
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        if prop.trim().eq_ignore_ascii_case("line-height") {
            let v = val
                .split("!important")
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if !v.is_empty() && v != "normal" && v != "inherit" && v != "initial" && v != "unset" {
                return true;
            }
        }
    }
    false
}

/// Inspect CSS text for `@font-face` declarations and body `line-height` locks.
pub fn inspect_css_fine_locks(css: &str) -> FineBookLocks {
    let cleaned = strip_css_comments(css);
    let lower = cleaned.to_ascii_lowercase();
    let mut locks = FineBookLocks {
        has_embedded_fonts: lower.contains("@font-face"),
        locks_line_height: false,
    };

    // Walk top-level selector { declarations } blocks.
    let mut rest = cleaned.as_str();
    while let Some(open) = rest.find('{') {
        let selector = rest[..open].trim();
        let after_open = &rest[open + 1..];
        // Handle nested braces (e.g. @media { ... }) by skipping to matching close.
        let mut depth = 1usize;
        let mut close_idx = None;
        for (idx, ch) in after_open.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close_idx = Some(idx);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close_idx else {
            break;
        };
        let body = &after_open[..close];
        if !locks.locks_line_height
            && selector_targets_body(selector)
            && block_locks_line_height(body)
        {
            locks.locks_line_height = true;
        }
        rest = &after_open[close + 1..];
        if locks.has_embedded_fonts && locks.locks_line_height {
            break;
        }
    }
    locks
}

/// Inspect an EPUB archive's stylesheets for publisher fine-typesetting locks
/// (`@font-face` and body `line-height`). Returns defaults for non-EPUB files.
pub fn inspect_fine_locks(epub: &Path) -> FineBookLocks {
    let Ok(file) = File::open(epub) else {
        return FineBookLocks::default();
    };
    let Ok(mut zip) = ZipArchive::new(file) else {
        return FineBookLocks::default();
    };
    let mut locks = FineBookLocks::default();
    let mut bytes_budget: usize = 512 * 1024;
    for i in 0..zip.len() {
        let Ok(mut entry) = zip.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let Ok(raw_name) = entry.name() else {
            continue;
        };
        let name = raw_name.to_ascii_lowercase();
        if !name.ends_with(".css") {
            continue;
        }
        let size = entry.size() as usize;
        if size == 0 || size > bytes_budget {
            continue;
        }
        let mut css = String::new();
        if entry.read_to_string(&mut css).is_ok() {
            bytes_budget = bytes_budget.saturating_sub(css.len());
            let part = inspect_css_fine_locks(&css);
            locks.has_embedded_fonts |= part.has_embedded_fonts;
            locks.locks_line_height |= part.locks_line_height;
            if locks.has_embedded_fonts && locks.locks_line_height {
                break;
            }
        }
    }
    locks
}

/// Reads members of an EPUB, keeping the last few files parsed (a chapter
/// and its separate notes file can stay cached together).
pub struct Source {
    zip: ZipArchive<File>,
    cached: Vec<(String, String)>,
}

impl Source {
    pub fn open(epub: &Path) -> Option<Source> {
        let zip = ZipArchive::new(File::open(epub).ok()?).ok()?;
        Some(Source {
            zip,
            cached: Vec::new(),
        })
    }

    fn text(&mut self, path: &str) -> Option<&str> {
        let norm = normalize_archive_path(path);
        if let Some(pos) = self.cached.iter().position(|(p, _)| p == &norm) {
            return Some(self.cached[pos].1.as_str());
        }
        let mut s = String::new();
        let mut read_ok = false;
        if let Ok(mut entry) = self.zip.by_name(&norm) {
            read_ok = entry.read_to_string(&mut s).is_ok();
        }
        if !read_ok {
            let decoded = percent_decode_str(&norm).decode_utf8_lossy().into_owned();
            if decoded != norm {
                if let Ok(mut entry) = self.zip.by_name(&decoded) {
                    s.clear();
                    read_ok = entry.read_to_string(&mut s).is_ok();
                }
            }
        }
        if !read_ok {
            return None;
        }
        if self.cached.len() >= 4 {
            self.cached.remove(0);
        }
        self.cached.push((norm, s));
        self.cached.last().map(|(_, s)| s.as_str())
    }

    /// Byte offset of the element with id `id` in the file `path`, the way
    /// Plato counts locations inside a spine item.
    pub fn id_offset(&mut self, path: &str, id: &str) -> Option<usize> {
        let src = self.text(path)?;
        let tree = XmlParser::new(src).parse();
        let node = find_target_node(tree.root(), id)?;
        Some(node.offset())
    }

    /// The footnote behind a link in spine item `base`: its text, if the
    /// link is a footnote. `link_text` is what the link shows (the marker).
    pub fn footnote(&mut self, base: &str, href: &str, link_text: &str) -> Option<RichText> {
        self.footnote_with_marker(base, href, link_text)
            .map(|(_, text)| text)
    }

    /// Like [`Source::footnote`], also returning the resolved marker text
    /// (falling back to the `<a href>` text/alt in the source XHTML when
    /// `link_text` is empty).
    pub fn footnote_with_marker(
        &mut self,
        base: &str,
        href: &str,
        link_text: &str,
    ) -> Option<(String, RichText)> {
        let t = target(base, href)?;
        let frag = t.fragment.as_deref()?;
        self.footnote_target_with_marker(Some(base), &t.path, frag, link_text)
    }

    /// The footnote behind a link pointing to `target_path` with fragment `frag`.
    pub fn footnote_target(
        &mut self,
        source_base: Option<&str>,
        target_path: &str,
        frag: &str,
        link_text: &str,
    ) -> Option<RichText> {
        self.footnote_target_with_marker(source_base, target_path, frag, link_text)
            .map(|(_, text)| text)
    }

    /// Like [`Source::footnote_target`], also returning the resolved marker
    /// text from `link_text` or the source `<a href>` element.
    pub fn footnote_target_with_marker(
        &mut self,
        source_base: Option<&str>,
        target_path: &str,
        frag: &str,
        link_text: &str,
    ) -> Option<(String, RichText)> {
        let frag_trimmed = frag.trim();
        let frag_decoded = percent_decode_str(frag_trimmed)
            .decode_utf8_lossy()
            .into_owned();
        let target_norm = normalize_archive_path(target_path);
        let (link_semantics, xml_marker) = source_base
            .and_then(|base| self.text(base).map(|s| (base, s)))
            .map(|(base, src)| {
                let tree = XmlParser::new(src).parse();
                let mut fallback = None;
                let mut exact = None;
                for n in tree.root().descendants() {
                    if n.tag_name() != Some("a") {
                        continue;
                    }
                    let Some(raw_href) = n.attribute("href") else {
                        continue;
                    };
                    let decoded_href = decode_entities(raw_href.trim());
                    let Some((href_file, href_frag)) = decoded_href.split_once('#') else {
                        continue;
                    };
                    let href_frag_trimmed = href_frag.trim();
                    let href_frag_decoded = percent_decode_str(href_frag_trimmed)
                        .decode_utf8_lossy()
                        .into_owned();
                    if href_frag_trimmed != frag_trimmed && href_frag_decoded != frag_decoded {
                        continue;
                    }
                    let info = extract_anchor_info(n);
                    let path_matches = if href_file.is_empty() {
                        normalize_archive_path(base) == target_norm
                    } else {
                        target(base, &decoded_href)
                            .is_some_and(|t| normalize_archive_path(&t.path) == target_norm)
                    };
                    if path_matches {
                        exact = Some(info);
                        break;
                    }
                    if fallback.is_none() {
                        fallback = Some(info);
                    }
                }
                exact.or(fallback).unwrap_or((false, String::new()))
            })
            .unwrap_or((false, String::new()));
        let trimmed_link_text = link_text.trim();
        let effective_marker =
            if trimmed_link_text.is_empty() || (!xml_marker.is_empty() && is_marker(&xml_marker)) {
                xml_marker.clone()
            } else {
                trimmed_link_text.to_string()
            };
        let src = self.text(target_path)?;
        let tree = XmlParser::new(src).parse();
        let node = find_target_node(tree.root(), frag_trimmed)?;
        let text = note_text(node);
        if text.is_empty() {
            return None;
        }
        let note_like = link_semantics
            || is_marker(&effective_marker)
            || is_marker(&xml_marker)
            || is_marker(trimmed_link_text)
            || note_markup(node)
            || note_id(frag_trimmed)
            || note_id(&frag_decoded)
            || node.ancestor_elements().any(note_markup);
        note_like.then_some((effective_marker, text))
    }
}

fn normalize_archive_path(path: &str) -> String {
    let trimmed = path.trim().trim_start_matches('/');
    Path::new(trimmed)
        .normalize()
        .to_string_lossy()
        .trim_start_matches("./")
        .to_string()
}

/// Find the element targeted by `frag` in `root`: checks `id`, percent-decoded
/// `id`, and EPUB 2 / Word `<a name="...">` / `xml:id="..."` anchors.
fn find_target_node<'a>(root: NodeRef<'a>, frag: &str) -> Option<NodeRef<'a>> {
    if frag.is_empty() {
        return None;
    }
    if let Some(n) = root.find_by_id(frag) {
        return Some(n);
    }
    let decoded = percent_decode_str(frag).decode_utf8_lossy();
    if decoded.as_ref() != frag {
        if let Some(n) = root.find_by_id(decoded.as_ref()) {
            return Some(n);
        }
    }
    root.descendants().find(|n| {
        n.attribute("name")
            .or_else(|| n.attribute("xml:id"))
            .is_some_and(|v| v == frag || v == decoded.as_ref())
    })
}

fn extract_anchor_info(a: NodeRef) -> (bool, String) {
    let text = a.text().trim().to_string();
    let marker = if !text.is_empty() {
        text
    } else {
        a.descendants()
            .find(|c| c.tag_name() == Some("img"))
            .and_then(|img| img.attribute("alt"))
            .map(|alt| alt.trim().to_string())
            .unwrap_or_default()
    };
    (noteref_markup(a), marker)
}

fn has_word(value: Option<&str>, words: &[&str]) -> bool {
    value.is_some_and(|v| {
        v.split(|c: char| c.is_whitespace() || c == ',')
            .any(|w| words.contains(&w.to_ascii_lowercase().as_str()))
    })
}

fn is_noteref_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c.contains("noteref")
        || c.contains("note-ref")
        || c.contains("footnote")
        || c.contains("footer_note")
        || c.contains("footernote")
        || c.contains("fnref")
        || c.contains("zhushi")
        || c == "fn"
        || c == "note"
        || c == "zhu"
}

fn is_footnote_icon_src(src: &str) -> bool {
    let base = src
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(src)
        .to_ascii_lowercase();
    let stem = base.split('.').next().unwrap_or(&base);
    stem == "note"
        || stem == "notes"
        || stem == "fn"
        || stem == "zhu"
        || stem.contains("footnote")
        || stem.contains("noteref")
        || stem.contains("zhushi")
        || stem.contains("duokan_note")
        || stem.contains("duokan-note")
        || stem.starts_with("note_")
        || stem.starts_with("note-")
        || stem.ends_with("_note")
        || stem.ends_with("-note")
}

/// `epub:type="noteref"` or publisher-specific footnote link markup
/// (including Duokan `duokan-footnote`, WeRead `qqreader-footnote`/`wr-footnote`/
/// `reader_footer_note`, iReader/Zhangyue, `sup > a > img`, `span.duokan-footnote > a`,
/// and image-icon note links like `<a ...><img alt="注"/></a>`).
fn noteref_markup(a: NodeRef) -> bool {
    let image_only = a.text().trim().is_empty();
    has_word(a.attribute("epub:type"), &["noteref"])
        || has_word(a.attribute("role"), &["doc-noteref"])
        || a.classes().any(is_noteref_class)
        || a.parent_element().is_some_and(|parent| {
            parent.classes().any(is_noteref_class)
                || (image_only && parent.tag_name() == Some("sup"))
        })
        || a.descendants().any(|child| match child.tag_name() {
            Some("img") => {
                child.classes().any(is_noteref_class)
                    || child.attribute("alt").is_some_and(|alt| {
                        let t = alt.trim();
                        t == "注"
                            || t == "註"
                            || t == "注释"
                            || t == "註釋"
                            || t.eq_ignore_ascii_case("note")
                            || t.eq_ignore_ascii_case("footnote")
                            || is_marker(t)
                    })
                    || (image_only && child.attribute("src").is_some_and(is_footnote_icon_src))
            }
            Some("svg") => child.classes().any(is_noteref_class),
            _ => false,
        })
}

/// Footnote semantics on a target element.
fn note_markup(n: NodeRef) -> bool {
    n.tag_name() == Some("aside")
        || has_word(
            n.attribute("epub:type"),
            &[
                "footnote",
                "endnote",
                "rearnote",
                "note",
                "footnotes",
                "endnotes",
                "rearnotes",
            ],
        )
        || has_word(
            n.attribute("role"),
            &["doc-footnote", "doc-endnote", "doc-endnotes"],
        )
        || n.classes().any(|c| {
            let c = c.to_ascii_lowercase();
            c.contains("footnote")
                || c.contains("footer_note")
                || c.contains("footernote")
                || c.contains("endnote")
                || c.contains("przypis")
                || c.contains("zhushi")
                || c.contains("note-content")
                || c.contains("notecontent")
                || c.contains("note-item")
                || c.contains("note-body")
                || c.contains("notebody")
                || c.contains("notetext")
                || c.contains("fn-text")
                || c.contains("fntext")
                || c == "zhu"
                || c == "annotation"
        })
}

/// Ids publishers and converters give notes: fn3, ftn3, note-3, footnote3,
/// przypis3, calibre's filepos12345, Word's _ftn3, Duokan's df-1/duokan-note-1,
/// WeRead's reader_note_1, Chinese publisher zhu1/zhushi-1, chapter-prefixed
/// `ch1_fn1` / `c01-note2`, or `longfn1`.
///
/// Overly broad single-letter prefixes (`n1`, `f1`) are intentionally excluded
/// so plain internal cross-references are not hijacked as footnotes; short ids
/// still work whenever link/target markup or a footnote marker is present.
pub fn note_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    let trimmed = lower.trim_start_matches('_');
    if matches_note_id_stem(trimmed) {
        return true;
    }
    // Chapter/section-prefixed note ids such as `ch1_fn1`, `c01-note2`, `p1_df-3`.
    if let Some((_, suffix)) = trimmed.split_once(['_', '-']) {
        if matches_note_id_stem(suffix) {
            return true;
        }
    }
    false
}

fn matches_note_id_stem(id: &str) -> bool {
    [
        "fn",
        "ftn",
        "note",
        "footnote",
        "foot_note",
        "foot-note",
        "endnote",
        "end_note",
        "end-note",
        "longfn",
        "przyp",
        "przypis",
        "filepos",
        "en",
        "nt",
        "df",
        "duokan-note",
        "duokan_note",
        "reader_note",
        "reader-note",
        "wrnote",
        "zhushi",
        "zhu",
        "annotation",
    ]
    .iter()
    .any(|p| {
        id.strip_prefix(p).is_some_and(|rest| {
            let rest = rest.trim_start_matches(['-', '_', ':', '.']);
            let mut chars = rest.chars();
            let Some(first) = chars.next() else {
                return false;
            };
            if !first.is_ascii_digit() {
                return false;
            }
            // Allow digits, separators, and an optional single trailing disambiguation letter (`fn1a`).
            let bytes = rest.as_bytes();
            let core = if bytes.len() >= 2 && bytes[bytes.len() - 1].is_ascii_alphabetic() {
                &rest[..rest.len() - 1]
            } else {
                rest
            };
            !core.is_empty()
                && core
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '-' || c == '_')
        })
    })
}

/// A footnote marker: 1, [12], (3), 〔1〕, 【注】, ①, iv, *, †, ※, a.
pub fn is_marker(text: &str) -> bool {
    let t = text
        .trim()
        .trim_matches(|c: char| "[]()<>{}.〔〕【】（）「」『』".contains(c))
        .trim();
    if t.is_empty() || t.chars().count() > 4 {
        return false;
    }
    let zh_stripped = t.strip_prefix('注').or_else(|| t.strip_prefix('註'));
    if let Some(rest) = zh_stripped {
        return rest.is_empty() || rest.chars().all(|c| c.is_ascii_digit());
    }
    t.chars().all(|c| c.is_ascii_digit())
        || t.chars().all(|c| "*†‡§¶#※＊".contains(c))
        || t.chars().all(|c| ('①'..='⑳').contains(&c))
        || t.chars().all(|c| "ivxlcIVXLC".contains(c))
        || (t.chars().count() == 1 && t.chars().all(|c| c.is_ascii_alphabetic()))
        || t.chars().all(|c| "⁰¹²³⁴⁵⁶⁷⁸⁹".contains(c))
}

fn is_block(n: &NodeRef) -> bool {
    matches!(
        n.tag_name(),
        Some(
            "p" | "li"
                | "aside"
                | "div"
                | "dd"
                | "dt"
                | "section"
                | "td"
                | "blockquote"
                | "body"
                | "ol"
                | "ul"
                | "dl"
        )
    )
}

fn visible_len(n: NodeRef) -> usize {
    n.text().split_whitespace().map(str::len).sum()
}

/// The text of the note whose anchor is `node`.
///
/// - A block with text of its own (`<aside id>`, `<p id>`, `<li id>`) is
///   the note.
/// - An empty or tiny anchor (`<a id="fn1"/>`, `<sup id><a>1</a></sup>`,
///   calibre's `<a id="filepos…">`) stands at the start of its note: the
///   note is the enclosing paragraph, or, when the enclosing block holds
///   many notes, the siblings after the anchor up to the next anchor.
pub fn note_text(node: NodeRef) -> RichText {
    let own = visible_len(node);
    let own_trimmed = node.text();
    let own_trimmed = own_trimmed.trim();
    let self_contained_block = is_block(&node)
        && node.tag_name() != Some("body")
        && own > 0
        && (own > 6 || matches!(node.tag_name(), Some("aside" | "li")) || !is_marker(own_trimmed));
    let text = if self_contained_block {
        richtext::from_node(node)
    } else {
        // Climb to the block that holds the anchor.
        let mut anchor = node;
        let mut block = node.parent_element();
        while let Some(b) = block {
            if is_block(&b) {
                break;
            }
            anchor = b;
            block = b.parent_element();
        }
        // A block holding several anchors holds several notes.
        let anchors = |b: NodeRef| b.descendants().filter(|n| n.id().is_some()).count();
        match block {
            Some(b)
                if visible_len(b) <= MAX_NOTE && b.tag_name() != Some("body") && anchors(b) < 2 =>
            {
                richtext::from_node(b)
            }
            Some(_) => siblings_after(anchor),
            None => richtext::from_node(node),
        }
    };
    cut(text)
}

/// The anchor and what follows it in its parent, up to the next element
/// that carries an id (the next note's anchor).
fn siblings_after(anchor: NodeRef) -> RichText {
    let mut out = RichText::default();
    let mut first = true;
    let mut n = Some(anchor);
    while let Some(node) = n {
        if !first && node.id().is_some() && node.is_element() {
            break;
        }
        first = false;
        out.blocks.extend(richtext::from_node(node).blocks);
        if out.len() > MAX_NOTE {
            break;
        }
        n = node.next_sibling();
    }
    // Inline siblings come out as separate blocks; join them.
    if out.blocks.len() > 1 {
        let mut joined = Block::default();
        for b in out.blocks {
            if !joined.runs.is_empty() {
                if let Some(r) = joined.runs.last_mut() {
                    r.text.push(' ');
                }
            }
            joined.runs.extend(b.runs);
        }
        out.blocks = vec![joined];
    }
    out
}

fn cut(mut text: RichText) -> RichText {
    let mut total = 0;
    let mut keep = 0;
    for b in &text.blocks {
        total += b.text().len();
        keep += 1;
        if total > MAX_NOTE {
            break;
        }
    }
    if keep < text.blocks.len() || total > MAX_NOTE {
        text.blocks.truncate(keep);
        if let Some(r) = text.blocks.last_mut().and_then(|b| b.runs.last_mut()) {
            r.text.push_str(" …");
        }
    }
    // Back links ("↩", "^") at the end of a note mean nothing in a popup.
    if let Some(b) = text.blocks.last_mut() {
        if let Some(r) = b.runs.last_mut() {
            let t = r
                .text
                .trim_end_matches(['↩', '↑', '^', '\u{FE0E}', ' '])
                .len();
            r.text.truncate(t);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(xhtml: &str, id: &str) -> String {
        let tree = XmlParser::new(xhtml).parse();
        let node = tree.root().find_by_id(id).expect("id");
        note_text(node).text()
    }

    #[test]
    fn targets() {
        assert_eq!(
            target("OEBPS/text/ch1.xhtml", "../notes.xhtml#fn3"),
            Some(Target {
                path: "OEBPS/notes.xhtml".into(),
                fragment: Some("fn3".into())
            })
        );
        assert_eq!(
            target("OEBPS/ch1.xhtml", "#n1").unwrap().path,
            "OEBPS/ch1.xhtml"
        );
        assert_eq!(target("a.xhtml", "https://pl.wikipedia.org/#x"), None);
    }

    #[test]
    fn markers_and_ids() {
        for m in ["1", "[12]", "(3)", "iv", "*", "†", "a", "²"] {
            assert!(is_marker(m), "{m}");
        }
        for m in ["Rozdział", "12345", "zob. dalej"] {
            assert!(!is_marker(m), "{m}");
        }
        for id in [
            "fn3",
            "ftn-3",
            "note_12",
            "footnote1",
            "przypis4",
            "filepos12345",
            "_ftn2",
        ] {
            assert!(note_id(id), "{id}");
        }
        for id in ["chapter3", "fnord", "toc", "note"] {
            assert!(!note_id(id), "{id}");
        }
    }

    #[test]
    fn epub3_aside() {
        let x = r##"<html><body><p>Tekst<a epub:type="noteref" href="#n1">1</a>.</p>
            <aside epub:type="footnote" id="n1"><p>Zob. <i>Fajdros</i> 245c.</p></aside></body></html>"##;
        assert_eq!(note(x, "n1"), "Zob. Fajdros 245c.");
    }

    #[test]
    fn calibre_empty_anchor_in_a_paragraph() {
        let x = r#"<html><body><div class="notes">
            <p class="calibre1"><a id="filepos1234"></a><sup>1</sup> Platon, <i>Fedon</i>, 64a.</p>
            <p class="calibre1"><a id="filepos1300"></a><sup>2</sup> Tamże.</p></div></body></html>"#;
        assert_eq!(note(x, "filepos1234"), "1 Platon, Fedon, 64a.");
        assert_eq!(note(x, "filepos1300"), "2 Tamże.");
    }

    #[test]
    fn endnote_list_items_and_backlinks() {
        let x = r#"<html><body><ol><li id="fn1"><p>Pierwsza uwaga. <a href="ch1.xhtml#r1">↩</a></p></li>
            <li id="fn2"><p>Druga.</p></li></ol></body></html>"#;
        assert_eq!(note(x, "fn1"), "Pierwsza uwaga.");
    }

    #[test]
    fn duokan_and_chinese_refined_footnotes() {
        for m in ["①", "⑫", "〔1〕", "【注】", "注1", "※"] {
            assert!(is_marker(m), "{m}");
        }
        for id in ["df-1", "df12", "zhushi-3", "zhu_2", "reader_note_5"] {
            assert!(note_id(id), "{id}");
        }
        let x = r##"<html><body>
            <p>正文内容<a class="duokan-footnote" href="#df-1"><img src="../Images/note.png" alt="注"/></a>。</p>
            <ol class="duokan-footnote-content">
                <li class="duokan-footnote-item" id="df-1"><p>多看富文本注释：支持<b>加粗</b>与多段。</p></li>
            </ol>
        </body></html>"##;
        let tree = XmlParser::new(x).parse();
        let link = tree
            .root()
            .descendants()
            .find(|n| n.tag_name() == Some("a"))
            .expect("duokan link");
        assert!(noteref_markup(link));
        let item = tree.root().find_by_id("df-1").expect("df-1");
        assert!(note_markup(item));
        assert_eq!(note_text(item).text(), "多看富文本注释：支持加粗与多段。");
    }

    #[test]
    fn many_notes_in_one_block() {
        // Anchors and text as siblings directly in one big block.
        let filler = "x ".repeat(1500);
        let x = format!(
            r#"<html><body><div><span id="fn1">1</span> Pierwsza. <span id="fn2">2</span> Druga. {filler}</div></body></html>"#
        );
        assert_eq!(note(&x, "fn1"), "1 Pierwsza.");
    }

    #[test]
    fn inspect_css_fine_locks_detects_font_face_and_body_line_height() {
        let locks = inspect_css_fine_locks(
            r#"
            /* line-height: 2.0; commented out */
            @font-face {
                font-family: "FZShuSong";
                src: url("../Fonts/fz.ttf");
            }
            h1 { line-height: 1.2; }
            p.caption { line-height: 1.3; }
            "#,
        );
        assert!(locks.has_embedded_fonts);
        assert!(
            !locks.locks_line_height,
            "heading/caption line-height should not lock body spacing"
        );

        let locks_body = inspect_css_fine_locks(
            r#"
            body { font-size: 1em; line-height: 1.65; }
            "#,
        );
        assert!(!locks_body.has_embedded_fonts);
        assert!(locks_body.locks_line_height);

        let locks_p = inspect_css_fine_locks(
            r#"
            p { line-height: 1.8 !important; }
            "#,
        );
        assert!(locks_p.locks_line_height);

        let locks_normal = inspect_css_fine_locks(
            r#"
            body { line-height: normal; }
            p { line-height: inherit; }
            "#,
        );
        assert!(!locks_normal.locks_line_height);
    }

    #[test]
    fn real_world_chinese_footnote_patterns_and_edge_cases() {
        // 1. Short Chinese/Latin notes (<= 6 UTF-8 bytes) must stay self-contained without
        //    pulling in subsequent body paragraphs.
        let short_xml = r#"<html><body>
            <aside epub:type="footnote" id="fn1"><p>同上</p></aside>
            <p>不该混入弹窗的正文段落。</p>
            <p id="fn2">略</p>
            <p>另一段正文。</p>
        </body></html>"#;
        assert_eq!(note(short_xml, "fn1"), "同上");
        assert_eq!(note(short_xml, "fn2"), "略");

        // 2. Percent-encoded Chinese anchor IDs & EPUB 2 <a name="..."> anchors.
        let encoded_xml = r#"<html><body>
            <p id="注1">中文锚点注释内容。</p>
            <p><a name="epub2_note"></a>EPUB2 name 锚点注释内容。</p>
        </body></html>"#;
        let tree = XmlParser::new(encoded_xml).parse();
        let n_zh = find_target_node(tree.root(), "%E6%B3%A81").expect("percent-decoded id");
        assert_eq!(note_text(n_zh).text(), "中文锚点注释内容。");
        let n_name = find_target_node(tree.root(), "epub2_note").expect("a[name] anchor");
        assert_eq!(note_text(n_name).text(), "EPUB2 name 锚点注释内容。");

        // 3. Expanded noteref_markup: WeRead reader_footer_note, span.duokan-footnote > a > img,
        //    sup > a > img, a.fn > img, img[alt="footnote"], and bare image-only note.png icon.
        let markup_xml = r##"<html><body>
            <p>
              <a class="reader_footer_note" href="#x1"><img src="i.png"/></a>
              <span class="duokan-footnote"><a href="#x2"><img src="i.png"/></a></span>
              <sup><a href="#x3"><img src="i.png"/></a></sup>
              <a class="fn" href="#x4"><img src="i.png"/></a>
              <a href="#x5"><img src="i.png" alt="footnote"/></a>
              <a href="#x6"><img src="../Images/note.png"/></a>
              <a href="#x7">普通交叉引用链接</a>
            </p>
        </body></html>"##;
        let mtree = XmlParser::new(markup_xml).parse();
        let links: Vec<_> = mtree
            .root()
            .descendants()
            .filter(|n| n.tag_name() == Some("a"))
            .collect();
        assert_eq!(links.len(), 7);
        for (idx, a) in links[..6].iter().enumerate() {
            assert!(
                noteref_markup(*a),
                "link #{} should be noteref_markup",
                idx + 1
            );
        }
        assert!(
            !noteref_markup(links[6]),
            "plain text cross-reference link must not be classified as noteref"
        );

        // 4. Expanded note_id coverage without false positives (bare `n1`/`f1` must NOT match).
        for id in [
            "fn1a",
            "longfn1",
            "ch1_fn1",
            "c01-note2",
            "p1_df-3",
            "duokan_note_4",
        ] {
            assert!(note_id(id), "expected note_id({id:?}) == true");
        }
        for id in [
            "n1",
            "f1",
            "ch1_n1",
            "ch1_f1",
            "chapter3",
            "section1",
            "target-sec",
            "fig1",
            "fnord",
            "toc",
            "note",
        ] {
            assert!(!note_id(id), "expected note_id({id:?}) == false");
        }
    }

    fn write_test_stored_zip(path: &Path, entries: &[(&str, &[u8])]) {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let offset = out.len() as u32;
            let crc = crc32(data);
            let len = data.len() as u32;
            let name_bytes = name.as_bytes();
            let name_len = name_bytes.len() as u16;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        std::fs::write(path, out).expect("write inline test epub");
    }

    #[test]
    fn inline_epub_source_resolves_all_footnote_variants_and_rejects_plain_short_id_links() {
        let epub = std::env::temp_dir().join(format!(
            "aristotle-notes-portable-{}.epub",
            std::process::id()
        ));
        let ch1 = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <p>同页注<a class="noteref" epub:type="noteref" role="doc-noteref" href="#fn1"><sup>[1]</sup></a>，
     跨文件尾注<a class="footnote" href="notes.xhtml#endnote1"><sup>①</sup></a>、
     <a class="footnote" href="notes.xhtml#endnote2"><sup>*</sup></a>、
     <a class="fn" href="notes.xhtml#endnote3"><sup>4</sup></a>，
     多段长注<a class="noteref" epub:type="noteref" href="#longfn1"><sup>[长注1]</sup></a>，
     多看图注<a class="duokan-footnote" href="#df-1"><img src="note.png" alt="注"/></a>，
     微信图注<a class="reader_footer_note" href="#wr_1"><img src="i.png"/></a>，
     URL编码锚点<a class="footnote" href="#%E6%B3%A81"><sup>[2]</sup></a>，
     EPUB2锚点<a class="footnote" href="notes.xhtml#epub2_note"><sup>[3]</sup></a>，
     带语义短ID<a epub:type="noteref" href="#n2">1</a>。</p>
  <p>普通跳转：<a href="#n1">详见第一部分</a>、<a href="#f1">查看图一</a>、<a href="ch2.xhtml">下一章</a>。</p>
  <p id="n1">这是普通正文第一部分，并非脚注。</p>
  <div id="f1"><p>这是普通图一说明，并非脚注。</p></div>
  <aside epub:type="footnote" role="doc-footnote" id="fn1"><p>[1] 宋代刻书分官刻、家刻与坊刻三大系统。</p></aside>
  <aside epub:type="footnote" role="doc-footnote" id="longfn1"><p>第一段：背景考证。</p><p>第二段：交互预期。</p></aside>
  <ol class="duokan-footnote-content"><li class="duokan-footnote-item" id="df-1"><p>同上</p></li></ol>
  <div id="wr_1"><p>微信读书纯图片图标注释。</p></div>
  <div id="注1"><p>百分比编码中文锚点注释。</p></div>
  <aside epub:type="footnote" id="n2"><p>带明确脚注语义的短 ID 注释。</p></aside>
</body>
</html>"##;
        let notes = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <div class="footnote-block" epub:type="endnote" role="doc-endnote" id="endnote1"><p>① 出自《文心雕龙》。<a href="ch1.xhtml">↩</a></p></div>
  <div class="footnote-block" epub:type="endnote" role="doc-endnote" id="endnote2"><p>* 星号脚注。<a href="ch1.xhtml">↩</a></p></div>
  <div class="footnote-block" epub:type="endnote" role="doc-endnote" id="endnote3"><p>4 class="fn" 尾注。<a href="ch1.xhtml">↩</a></p></div>
  <p><a name="epub2_note"></a>EPUB2 name 锚点尾注内容。</p>
</body>
</html>"##;
        let ch2 = r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p>第二章正文。</p></body></html>"#;

        write_test_stored_zip(
            &epub,
            &[
                ("mimetype", b"application/epub+zip"),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
                ("OEBPS/notes.xhtml", notes.as_bytes()),
                ("OEBPS/ch2.xhtml", ch2.as_bytes()),
            ],
        );

        let mut src = Source::open(&epub).expect("open inline test epub");
        let _ = std::fs::remove_file(&epub);

        // Positive cases: all footnote patterns must resolve.
        let (m, t) = src
            .footnote_with_marker("OEBPS/ch1.xhtml", "#fn1", "干扰正文[1]")
            .expect("same-file epub3 + noisy link_text");
        assert_eq!(m, "[1]");
        assert!(t.text().contains("宋代刻书"));

        assert!(src
            .footnote("OEBPS/ch1.xhtml", "notes.xhtml#endnote1", "")
            .unwrap()
            .text()
            .contains("文心雕龙"));
        assert!(src
            .footnote("OEBPS/ch1.xhtml", "notes.xhtml#endnote2", "")
            .unwrap()
            .text()
            .contains("星号脚注"));
        assert!(src
            .footnote("OEBPS/ch1.xhtml", "notes.xhtml#endnote3", "")
            .unwrap()
            .text()
            .contains("class=\"fn\""));
        let long_t = src
            .footnote("OEBPS/ch1.xhtml", "#longfn1", "")
            .expect("multi-paragraph long note");
        assert!(long_t.text().contains("背景考证") && long_t.text().contains("交互预期"));
        assert_eq!(
            src.footnote("OEBPS/ch1.xhtml", "#df-1", "")
                .expect("duokan short note")
                .text(),
            "同上"
        );
        assert!(src
            .footnote("OEBPS/ch1.xhtml", "#wr_1", "")
            .expect("weread reader_footer_note image-only")
            .text()
            .contains("微信读书"));
        assert!(src
            .footnote("OEBPS/ch1.xhtml", "#%E6%B3%A81", "")
            .expect("percent-encoded Chinese fragment")
            .text()
            .contains("百分比编码"));
        assert!(src
            .footnote("OEBPS/ch1.xhtml", "notes.xhtml#epub2_note", "")
            .expect("EPUB2 a[name] anchor")
            .text()
            .contains("EPUB2 name"));
        assert!(src
            .footnote("OEBPS/ch1.xhtml", "#n2", "1")
            .expect("short id WITH explicit noteref/aside semantics")
            .text()
            .contains("带明确脚注语义"));

        // Negative cases: plain internal cross-references with bare `#n1`/`#f1` must NOT be hijacked.
        assert_eq!(
            src.footnote("OEBPS/ch1.xhtml", "#n1", "详见第一部分"),
            None,
            "plain link to #n1 without footnote semantics must remain a normal jump"
        );
        assert_eq!(
            src.footnote("OEBPS/ch1.xhtml", "#f1", "查看图一"),
            None,
            "plain link to #f1 without footnote semantics must remain a normal jump"
        );
        assert_eq!(src.footnote("OEBPS/ch1.xhtml", "ch2.xhtml", "下一章"), None);
    }

    #[cfg(feature = "crengine")]
    #[test]
    fn moyue_footnote_test_book_resolves_all_footnotes_and_clickable_rects() {
        use crate::book::Book;
        use crate::style::Style;
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let epub = repo_root.join("test-books/墨阅注释测试书.epub");
        if !epub.is_file() {
            return;
        }
        let style = Style::pw4();
        let mut book = Book::open(&epub, &style, None).expect("open 墨阅注释测试书.epub");

        let mut resolved_ids = Vec::new();
        let mut plain_links = 0usize;
        for p in 0..book.len() {
            let links = book.links(p);
            let words = book.words(p);
            for l in &links {
                assert!(
                    l.rect.x1 > l.rect.x0 && l.rect.y1 > l.rect.y0,
                    "link {} on page {p} must have non-empty clickable rect: {:?}",
                    l.uri,
                    l.rect
                );
                let word_marker: String = words
                    .iter()
                    .filter(|w| {
                        let (x, y) = ((w.rect.x0 + w.rect.x1) / 2, (w.rect.y0 + w.rect.y1) / 2);
                        l.rect.contains(x, y)
                    })
                    .map(|w| w.text.as_str())
                    .collect();
                if let Some(note) = book.footnote(l, &word_marker) {
                    assert!(
                        !note.text().trim().is_empty(),
                        "footnote {} must resolve to non-empty popup text",
                        l.uri
                    );
                    // Also verify noisy word_marker never suppresses XML footnote resolution.
                    let noisy = book
                        .footnote(l, &format!("干扰正文{word_marker}"))
                        .expect("noisy word marker must still resolve via XML semantics/marker");
                    assert_eq!(noisy.text(), note.text());
                    resolved_ids.push(l.uri.clone());
                } else {
                    plain_links += 1;
                }
            }
        }

        // All 8 footnotes across ch1 (fn1..fn3), ch2 (endnote1..endnote3), ch3 (longfn1..longfn2)
        // must resolve to non-empty popups, while ch4's plain chapter jump stays a non-footnote link.
        for expected in [
            "fn1", "fn2", "fn3", "endnote1", "endnote2", "endnote3", "longfn1", "longfn2",
        ] {
            assert!(
                resolved_ids.iter().any(|u| u.ends_with(expected)),
                "missing footnote `{expected}` in resolved list: {resolved_ids:?}"
            );
        }
        assert!(
            plain_links >= 1,
            "ch4 plain chapter link should remain a non-footnote navigation link"
        );
    }

    #[cfg(feature = "crengine")]
    #[test]
    fn fine_duokan_image_footnote_resolves_with_empty_word_marker() {
        use crate::book::Book;
        use crate::style::Style;
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let epub = repo_root.join("engine/fixtures/fine_duokan.epub");
        let style = Style::pw4();
        let mut book = Book::open(&epub, &style, None).expect("open fine_duokan.epub");

        let mut found = false;
        for p in 0..book.len() {
            for l in book.links(p) {
                if l.uri.contains("df-1") {
                    assert!(l.rect.x1 > l.rect.x0 && l.rect.y1 > l.rect.y0);
                    let (marker, text) = book
                        .footnote_with_marker(&l, "")
                        .expect("duokan image-only footnote must resolve");
                    assert_eq!(marker, "注");
                    assert!(text.text().contains("多看富文本页下注"));
                    assert!(
                        book.link_page(p, &l.uri).is_none(),
                        "display:none duokan footnote must not report a bogus page 0 jump target"
                    );
                    found = true;
                }
            }
        }
        assert!(found, "df-1 link must be found in fine_duokan.epub");
    }
}
