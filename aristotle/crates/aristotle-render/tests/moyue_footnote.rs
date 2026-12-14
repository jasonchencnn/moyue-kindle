// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Rust engine keeps the footnote popup: a noteref on a rendered page
//! must resolve to the note's text, the same way the crengine path does.
#![cfg(feature = "moyue-engine")]

use std::path::Path;

use aristotle_render::book::Book;
use aristotle_render::style::Style;

fn register_fonts() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts");
    let files: Vec<_> = [
        "Literata-Regular.ttf",
        "Literata-Italic.ttf",
        "Literata-Bold.ttf",
        "Literata-BoldItalic.ttf",
    ]
    .iter()
    .map(|name| assets.join(name))
    .filter(|path| path.is_file())
    .collect();
    aristotle_render::moyue::register_fonts(&files);
}

#[test]
fn moyue_epub_noteref_resolves_to_note_text() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test-books/墨阅注释测试书.epub");
    if !path.is_file() {
        return;
    }
    register_fonts();
    let style = Style::pw4();
    let mut book = Book::open(&path, &style, None).expect("open the annotation test book");
    assert!(
        book.engine() == aristotle_render::book::Engine::Moyue,
        "the Rust engine should lay this EPUB out"
    );

    // Chapter 1 starts on the first page: find the page that carries the
    // first noteref and resolve it.
    let mut resolved = false;
    for page in 0..8 {
        let Some(location) = book.locate(page) else {
            break;
        };
        if !book.has_page_footnotes(location) {
            continue;
        }
        let notes = book.page_footnotes(location);
        assert!(
            !notes.is_empty(),
            "page {page} has footnotes but listed none"
        );
        for note in &notes {
            let text = note.text.text();
            if text.contains("脚注") || text.contains("注释") || !text.trim().is_empty() {
                resolved = true;
                break;
            }
        }
        if resolved {
            break;
        }
    }
    assert!(
        resolved,
        "a footnote on an early page of the Rust engine's book must resolve"
    );
}

#[test]
fn moyue_epub_resolves_same_file_cross_file_long_and_skips_plain_links() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test-books/墨阅注释测试书.epub");
    if !path.is_file() {
        return;
    }
    register_fonts();
    let style = Style::pw4();
    let mut book = Book::open(&path, &style, None).expect("open the annotation test book");
    assert_eq!(book.engine(), aristotle_render::book::Engine::Moyue);

    // Walk every page across all 5 spine items.
    let mut loc = book.locate(0).expect("page 0");
    let mut found_ch1 = 0usize;
    let mut found_ch2_cross_file = 0usize;
    let mut found_ch3_long = 0usize;
    let mut found_ch4_plain_jump = false;

    loop {
        let links = book.links(loc);
        let notes = book.page_footnotes(loc);
        for note in &notes {
            let text = note.text.text();
            if note.link.uri.contains("#fn") {
                assert!(
                    text.contains("宋代") || text.contains("标点") || text.contains("第三条"),
                    "unexpected ch1 note text for {}: {text}",
                    note.link.uri
                );
                found_ch1 += 1;
            } else if note.link.uri.contains("notes.xhtml#endnote") {
                assert!(
                    text.contains("文心雕龙")
                        || text.contains("星号")
                        || text.contains("class=\"fn\"")
                        || text.contains("纯数字"),
                    "unexpected ch2 cross-file note text for {}: {text}",
                    note.link.uri
                );
                found_ch2_cross_file += 1;
            } else if note.link.uri.contains("#longfn") {
                assert!(
                    text.contains("背景考证") || text.contains("E Ink Carta"),
                    "unexpected ch3 note text for {}: {text}",
                    note.link.uri
                );
                found_ch3_long += 1;
            }
        }
        for link in &links {
            if link.uri == "ch1.xhtml" {
                assert!(
                    book.footnote(link, "").is_none(),
                    "plain chapter link ch1.xhtml must NOT be treated as a footnote"
                );
                assert!(
                    book.link_page(loc, &link.uri).is_some(),
                    "plain chapter link ch1.xhtml must resolve as a jump"
                );
                found_ch4_plain_jump = true;
            }
        }
        let Some(next) = book.next_page(loc) else {
            break;
        };
        if next == loc {
            break;
        }
        loc = next;
    }

    assert_eq!(found_ch1, 3, "expected all 3 ch1 same-file footnotes");
    assert_eq!(
        found_ch2_cross_file, 3,
        "expected all 3 ch2 cross-file notes.xhtml#endnote* footnotes"
    );
    assert_eq!(found_ch3_long, 2, "expected both ch3 long footnotes");
    assert!(
        found_ch4_plain_jump,
        "expected ch4 plain chapter jump link to be verified"
    );
}
