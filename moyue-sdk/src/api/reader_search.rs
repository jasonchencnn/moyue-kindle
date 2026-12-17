use super::{ReaderRect, ReaderWord};
use crate::{SdkError, SdkResult};

const MAX_QUERY_CHARS: usize = 256;
const MAX_RESULTS: usize = 1000;

/// A text match in the current pagination.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ReaderSearchHit {
    /// Zero-based page containing the beginning of the match.
    pub page: u32,
    /// Native start of the first matching word.
    pub xpointer: String,
    /// Native end of the last matching word.
    pub end_xpointer: String,
    /// Surrounding searchable text.
    pub snippet: String,
    /// Matching word boxes on the first page of the hit.
    pub rects: Vec<ReaderRect>,
}

struct IndexedWord {
    word: ReaderWord,
    page: u32,
    separator: Option<char>,
    start: usize,
    end: usize,
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af)
}

fn block_path(pointer: &str) -> &str {
    let mut path = pointer
        .rsplit_once('.')
        .filter(|(_, offset)| !offset.is_empty() && offset.bytes().all(|b| b.is_ascii_digit()))
        .map_or(pointer, |(path, _)| path);
    // Keep block and unknown elements, including their sibling indexes.
    // This inline list also drives native selection quotes in Dart.
    while let Some((parent, step)) = path.rsplit_once('/') {
        let tag = step.split('[').next().unwrap_or(step);
        if !matches!(
            tag,
            "text()"
                | "a"
                | "abbr"
                | "b"
                | "bdi"
                | "bdo"
                | "cite"
                | "code"
                | "del"
                | "dfn"
                | "em"
                | "emphasis"
                | "font"
                | "i"
                | "ins"
                | "kbd"
                | "mark"
                | "q"
                | "rp"
                | "rt"
                | "ruby"
                | "s"
                | "samp"
                | "small"
                | "span"
                | "strike"
                | "strikethrough"
                | "strong"
                | "sub"
                | "sup"
                | "time"
                | "tt"
                | "u"
                | "var"
                | "wbr"
        ) {
            break;
        }
        path = parent;
    }
    path
}

fn has_layout_gap(previous: &ReaderWord, next: &ReaderWord) -> bool {
    let (Some(a), Some(b)) = (previous.rects.last(), next.rects.first()) else {
        return false;
    };
    let gap_x = b.x.max(a.x) - (b.x + b.width).min(a.x + a.width);
    let gap_y = b.y.max(a.y) - (b.y + b.height).min(a.y + a.height);
    let height = a.height.max(b.height);
    // Reading down to the next line or up to the next vertical column resets
    // the other coordinate. Measure only the space between those lines.
    if gap_y < 0 || (gap_x >= 0 && b.y < a.y && b.x < a.x) {
        gap_x >= height
    } else {
        gap_y >= height
    }
}

fn separator(previous: &IndexedWord, next: &ReaderWord, page: u32) -> Option<char> {
    let word = &previous.word;
    if block_path(&word.start_xpointer) != block_path(&next.start_xpointer)
        || (previous.page == page && has_layout_gap(word, next))
    {
        // A newline cannot be matched by a whitespace-normalized query.
        Some('\n')
    } else if word.end_xpointer == next.start_xpointer
        || (word.text.ends_with(is_cjk) && next.text.starts_with(is_cjk))
    {
        None
    } else {
        Some(' ')
    }
}

fn snippet(words: &[IndexedWord], first: usize, last: usize) -> String {
    let start = first.saturating_sub(8);
    let end = (last + 13).min(words.len());
    let mut text = String::new();
    for (index, word) in words[start..end].iter().enumerate() {
        if let Some(separator) = word.separator.filter(|_| index > 0) {
            text.push(separator);
        }
        text.push_str(&word.word.text);
    }
    text
}

pub(super) fn search(
    pages: u32,
    query: &str,
    max_results: Option<usize>,
    mut page_words: impl FnMut(u32) -> SdkResult<Vec<ReaderWord>>,
) -> SdkResult<Vec<ReaderSearchHit>> {
    let query = query.trim();
    if query.chars().take(MAX_QUERY_CHARS + 1).count() > MAX_QUERY_CHARS {
        return Err(SdkError::Invalid(
            "search query exceeds 256 characters".into(),
        ));
    }
    let limit = max_results.unwrap_or(100).min(MAX_RESULTS);
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let needle = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let mut hits = Vec::new();
    let mut text = String::new();
    let mut words: Vec<IndexedWord> = Vec::new();
    for page in 0..pages {
        let prior_end = text.len();
        for word in page_words(page)? {
            let separator = words.last().and_then(|last| separator(last, &word, page));
            if let Some(separator) = separator {
                text.push(separator);
            }
            let start = text.len();
            text.push_str(&word.text.to_lowercase());
            words.push(IndexedWord {
                word,
                page,
                separator,
                start,
                end: text.len(),
            });
        }
        // Recheck only matches that touch the newly appended page.
        let mut from = prior_end.saturating_sub(needle.len() - 1);
        while !text.is_char_boundary(from) {
            from += 1;
        }
        for (offset, matched) in text[from..].match_indices(&needle) {
            let start = from + offset;
            let end = start + matched.len();
            let first = words.partition_point(|word| word.end <= start);
            let last = words.partition_point(|word| word.start < end) - 1;
            let page = words[first].page;
            hits.push(ReaderSearchHit {
                page,
                xpointer: words[first].word.start_xpointer.clone(),
                end_xpointer: words[last].word.end_xpointer.clone(),
                snippet: snippet(&words, first, last),
                rects: words[first..=last]
                    .iter()
                    .take_while(|word| word.page == page)
                    .flat_map(|word| word.word.rects.iter().copied())
                    .collect(),
            });
            if hits.len() == limit {
                return Ok(hits);
            }
        }
        // Keep just enough of the previous pages for a phrase crossing a page break.
        let keep =
            words.partition_point(|word| word.end <= text.len().saturating_sub(needle.len()));
        let shift = words.get(keep).map_or(text.len(), |word| word.start);
        text.drain(..shift);
        words.drain(..keep);
        for word in &mut words {
            word.start -= shift;
            word.end -= shift;
        }
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_search_joins_inline_nodes_and_respects_block_and_layout_boundaries() {
        let word = |text: &str, path: &str, offset, x, y| ReaderWord {
            text: text.into(),
            start_xpointer: format!("/body/{path}.{offset}"),
            end_xpointer: format!("/body/{path}.{}", offset + 1),
            rects: vec![ReaderRect {
                x,
                y,
                width: 12,
                height: 12,
            }],
        };
        let words = vec![
            word("晨", "DocFragment[1]/p[1]/text()[1]", 0, 0, 0),
            word("光", "DocFragment[1]/p[1]/em/span[2]/text()", 0, 12, 0),
            word("墨", "DocFragment[1]/p[2]/text()", 0, 24, 0),
            word("阅", "DocFragment[1]/p[2]/text()", 1, 48, 0),
            word("远", "DocFragment[1]/p[2]/strong/text()", 0, 48, 24),
            word("山", "DocFragment[1]/p[2]/text()[2]", 0, 0, 40),
            word("海", "DocFragment[2]/p[2]/text()[2]", 0, 12, 40),
        ];
        let find = |query| search(1, query, None, |_| Ok(words.clone())).unwrap();
        let hits = find("晨光");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].xpointer, words[0].start_xpointer);
        assert_eq!(hits[0].end_xpointer, words[1].end_xpointer);
        assert!(hits[0].snippet.starts_with("晨光\n"));
        assert_eq!(hits[0].rects.len(), 2);
        assert_eq!(find("远山").len(), 1, "normal line wrap across nodes");
        for query in ["光墨", "光 墨", "墨阅", "阅远", "山海"] {
            assert!(find(query).is_empty(), "unexpected match for {query}");
        }
    }

    #[test]
    fn phrase_spanning_pages_is_returned_once_with_its_first_page_geometry() {
        let pages = [
            vec![("opening", "p1.0", "p1.7"), ("Quiet", "p1.8", "p1.13")],
            vec![],
            vec![("LIGHT", "p1.14", "p1.19"), ("returns", "p1.20", "p1.27")],
        ];
        let hits = search(pages.len() as u32, "quiet  light", None, |page| {
            Ok(pages[page as usize]
                .iter()
                .map(|(word, start, end)| ReaderWord {
                    text: (*word).into(),
                    start_xpointer: (*start).into(),
                    end_xpointer: (*end).into(),
                    rects: vec![ReaderRect {
                        x: 2,
                        y: page as i32 * 10,
                        width: 8,
                        height: 6,
                    }],
                })
                .collect())
        })
        .unwrap();

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page, 0);
        assert_eq!(hits[0].xpointer, "p1.8");
        assert_eq!(hits[0].end_xpointer, "p1.19");
        assert_eq!(hits[0].rects.len(), 1);
        assert_eq!(hits[0].rects[0].y, 0);
    }
}
