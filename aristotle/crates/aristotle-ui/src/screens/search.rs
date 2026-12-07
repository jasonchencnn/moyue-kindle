// SPDX-License-Identifier: AGPL-3.0-or-later
//! Search screen with on-screen keyboard, candidate bar, A–Z / # alphabet index,
//! and in-memory book matching shared across local and cloud libraries.

use crate::geom::{Insets, MIN_TARGET};
use crate::icons::Icon;
use crate::keyboard::{
    action as kb_action, build_input_box, build_keyboard, pinyin, to_simplified_str, InputMode,
    KeyboardState,
};
use crate::screens::library::{status_line, Book, StatusLine};
use crate::screens::{icon_button, text_button};
use crate::text::{Align, FamilyId, Paragraph, TextStyle};
use crate::theme::{margin, IconSize, Styles, CARD, INK, INK_2, INK_3, PAPER, RULE};
use crate::tree::{ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};
use crate::widgets::{Cover, GrayImage};
use aristotle_i18n::{tf, tr, Msg};

/// The 27 alphabet index buckets: `'A'` through `'Z'`, followed by `'#'` for digits/symbols.
pub const ALPHA_BUCKETS: [char; 27] = [
    'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S',
    'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '#',
];

/// Maximum results rendered on one page above the on-screen keyboard.
pub const RESULTS_PER_PAGE: usize = 3;

pub mod action {
    use crate::tree::ActionId;
    pub const BACK: ActionId = 2000;
    pub const CANCEL: ActionId = 2001;
    /// Open the A–Z / # alphabet index picker overlay.
    pub const ALPHA_OPEN: ActionId = 2010;
    /// Close the A–Z / # alphabet index picker overlay without changing selection.
    pub const ALPHA_CLOSE: ActionId = 2011;
    /// Clear the active A–Z / # letter filter.
    pub const ALPHA_ALL: ActionId = 2012;
    /// `ALPHA_BASE + i` selects `ALPHA_BUCKETS[i]` (`0..27`).
    pub const ALPHA_BASE: ActionId = 2020;
    /// Previous page of search results.
    pub const RESULTS_PREV: ActionId = 2050;
    /// Next page of search results.
    pub const RESULTS_NEXT: ActionId = 2051;
    /// `RESULT_BASE + i` opens the `i`-th visible result card on the current page.
    pub const RESULT_BASE: ActionId = 2100;
}

/// Maps a Latin letter with common European diacritics to its base ASCII uppercase letter.
fn fold_latin_letter(c: char) -> Option<char> {
    if c.is_ascii_alphabetic() {
        return Some(c.to_ascii_uppercase());
    }
    let mapped = match c {
        'À'..='Å' | 'à'..='å' | 'Ā' | 'ā' | 'Ă' | 'ă' | 'Ą' | 'ą' => 'A',
        'Ç' | 'ç' | 'Ć' | 'ć' | 'Ĉ' | 'ĉ' | 'Ċ' | 'ċ' | 'Č' | 'č' => 'C',
        'Ď' | 'ď' | 'Đ' | 'đ' => 'D',
        'È'..='Ë' | 'è'..='ë' | 'Ē' | 'ē' | 'Ĕ' | 'ĕ' | 'Ė' | 'ė' | 'Ę' | 'ę' | 'Ě' | 'ě' => {
            'E'
        }
        'Ĝ' | 'ĝ' | 'Ğ' | 'ğ' | 'Ġ' | 'ġ' | 'Ģ' | 'ģ' => 'G',
        'Ĥ' | 'ĥ' | 'Ħ' | 'ħ' => 'H',
        'Ì'..='Ï' | 'ì'..='ï' | 'Ĩ' | 'ĩ' | 'Ī' | 'ī' | 'Ĭ' | 'ĭ' | 'Į' | 'į' | 'İ' | 'ı' => {
            'I'
        }
        'Ĵ' | 'ĵ' => 'J',
        'Ķ' | 'ķ' => 'K',
        'Ĺ' | 'ĺ' | 'Ļ' | 'ļ' | 'Ľ' | 'ľ' | 'Ŀ' | 'ŀ' | 'Ł' | 'ł' => 'L',
        'Ñ' | 'ñ' | 'Ń' | 'ń' | 'Ņ' | 'ņ' | 'Ň' | 'ň' => 'N',
        'Ò'..='Ö' | 'Ø' | 'ò'..='ö' | 'ø' | 'Ō' | 'ō' | 'Ŏ' | 'ŏ' | 'Ő' | 'ő' => 'O',
        'Ŕ' | 'ŕ' | 'Ŗ' | 'ŗ' | 'Ř' | 'ř' => 'R',
        'Ś' | 'ś' | 'Ŝ' | 'ŝ' | 'Ş' | 'ş' | 'Š' | 'š' | 'ß' => 'S',
        'Ţ' | 'ţ' | 'Ť' | 'ť' | 'Ŧ' | 'ŧ' => 'T',
        'Ù'..='Ü'
        | 'ù'..='ü'
        | 'Ũ'
        | 'ũ'
        | 'Ū'
        | 'ū'
        | 'Ŭ'
        | 'ŭ'
        | 'Ů'
        | 'ů'
        | 'Ű'
        | 'ű'
        | 'Ų'
        | 'ų' => 'U',
        'Ŵ' | 'ŵ' => 'W',
        'Ý' | 'ý' | 'ÿ' | 'Ŷ' | 'ŷ' | 'Ÿ' => 'Y',
        'Ź' | 'ź' | 'Ż' | 'ż' | 'Ž' | 'ž' => 'Z',
        _ => return None,
    };
    Some(mapped)
}

/// Returns the A–Z / `#` index bucket for `title` (supporting Chinese pinyin initials
/// and Latin/English initials, skipping leading whitespace and punctuation like `《`).
pub fn alpha_bucket(title: &str) -> char {
    let simp = to_simplified_str(title);
    for c in simp.chars() {
        if let Some(syl) = pinyin::char_primary_pinyin(c) {
            if let Some(first) = syl.chars().next() {
                if first.is_ascii_alphabetic() {
                    return first.to_ascii_uppercase();
                }
            }
        }
        if let Some(letter) = fold_latin_letter(c) {
            return letter;
        }
        if c.is_ascii_digit() {
            return '#';
        }
    }
    '#'
}

/// Returns the index (`0..27`) of `bucket` in [`ALPHA_BUCKETS`].
pub fn alpha_bucket_index(bucket: char) -> Option<usize> {
    ALPHA_BUCKETS
        .iter()
        .position(|&c| c == bucket.to_ascii_uppercase())
}

/// Computes which A–Z / `#` buckets contain at least one title in `titles`.
pub fn present_alphas<'a>(titles: impl IntoIterator<Item = &'a str>) -> [bool; 27] {
    let mut present = [false; 27];
    for title in titles {
        if let Some(idx) = alpha_bucket_index(alpha_bucket(title)) {
            present[idx] = true;
        }
    }
    present
}

/// Configuration for the shared high-contrast A–Z / `#` alphabet index overlay.
#[derive(Clone, Copy, Debug)]
pub struct AlphaOverlayConfig {
    /// Currently active letter filter, if any.
    pub selected: Option<char>,
    /// Which of the 27 buckets in [`ALPHA_BUCKETS`] have at least one matching item.
    pub present: [bool; 27],
    /// Action dispatched when closing the overlay without selecting a letter.
    pub action_close: ActionId,
    /// Action dispatched when selecting "All" (clearing the letter filter).
    pub action_all: ActionId,
    /// Base action ID for letters: `action_letter_base + i` selects `ALPHA_BUCKETS[i]`.
    pub action_letter_base: ActionId,
}

/// Builds the header pill button that triggers the A–Z / `#` index picker.
///
/// When `selected` is `Some(ch)`, the button switches to high-contrast inverted ink
/// showing the active letter so the active filter is unmistakable on e-ink.
pub fn build_alpha_button(
    t: &mut Tree,
    s: &Styles,
    selected: Option<char>,
    act: ActionId,
) -> NodeId {
    let (label_text, active) = match selected {
        Some(ch) => (ch.to_string(), true),
        None => (tr(Msg::LibraryAlphaIndexShort).to_string(), false),
    };
    let style = if active {
        s.font_xs().bold().gray(PAPER)
    } else {
        s.font_xs().bold().gray(INK)
    };
    let label = t.label(&label_text, style);
    let centered = t.align(0.5, 0.5, label);
    let pad = t.pad(Insets::vh(0, 16), centered);
    let box_node = if active {
        Node::column(0)
            .bg(INK)
            .border(2, INK, 18)
            .action(act)
            .feedback(Feedback::Invert)
    } else {
        Node::column(0)
            .bg(PAPER)
            .border(2, INK, 18)
            .action(act)
            .feedback(Feedback::Invert)
    };
    let btn = t.add(box_node, [pad]);
    t.fixed(Some(92), Some(68), Some(btn))
}

/// Builds a high-contrast e-ink bottom-sheet overlay containing all 27 A–Z / `#`
/// buttons plus an "All" reset button, each meeting the 9 mm touch target guideline.
pub fn build_alpha_overlay(t: &mut Tree, s: &Styles, cfg: &AlphaOverlayConfig) -> NodeId {
    let scrim = t.add(
        Node::column(0)
            .flex(1)
            .action(cfg.action_close)
            .feedback(Feedback::None),
        [],
    );

    let title = t.label(tr(Msg::LibraryAlphaIndexTitle), s.title());
    let close_label = t.label(tr(Msg::CommonClose), s.font_sm().bold());
    let close_pad = t.pad(Insets::vh(8, 20), close_label);
    let close_btn = t.button(
        Node::plain().border(2, INK, 18),
        close_pad,
        cfg.action_close,
    );
    let fill = t.spacer(1);
    let header_row = t.add(Node::row(0).cross(Cross::Center), [title, fill, close_btn]);

    // 4 rows x 7 columns = 28 cells: A..Z (26) + '#' (1) + All (1).
    let mut grid_rows = Vec::with_capacity(4);
    for row_idx in 0..4 {
        let mut cells = Vec::with_capacity(7);
        for col_idx in 0..7 {
            let idx = row_idx * 7 + col_idx;
            if idx < ALPHA_BUCKETS.len() {
                let letter = ALPHA_BUCKETS[idx];
                let is_selected = cfg.selected == Some(letter);
                let has_items = cfg.present[idx];
                let style = if is_selected {
                    s.font_sm().bold().gray(PAPER)
                } else if has_items {
                    s.font_sm().bold().gray(INK)
                } else {
                    s.font_sm().gray(INK_3)
                };
                let label = t.label(&letter.to_string(), style);
                let aligned = t.align(0.5, 0.5, label);
                let cell_node = if is_selected {
                    Node::column(0)
                        .bg(INK)
                        .border(2, INK, 14)
                        .action(cfg.action_letter_base + idx as ActionId)
                        .feedback(Feedback::Invert)
                } else if has_items {
                    Node::column(0)
                        .bg(PAPER)
                        .border(2, INK, 14)
                        .action(cfg.action_letter_base + idx as ActionId)
                        .feedback(Feedback::Invert)
                } else {
                    Node::column(0)
                        .bg(CARD)
                        .border(1, RULE, 14)
                        .action(cfg.action_letter_base + idx as ActionId)
                        .feedback(Feedback::Invert)
                };
                let btn = t.add(cell_node, [aligned]);
                let sized = t.fixed(None, Some(MIN_TARGET), Some(btn));
                cells.push(t.add(Node::column(0).flex(1), [sized]));
            } else {
                let is_selected = cfg.selected.is_none();
                let style = if is_selected {
                    s.font_xs().bold().gray(PAPER)
                } else {
                    s.font_xs().bold().gray(INK)
                };
                let mut para = Paragraph::plain(tr(Msg::LibraryFilterAll), style, Align::Center);
                para.style.max_lines = Some(1);
                let label = t.text(para);
                let aligned = t.align(0.5, 0.5, label);
                let cell_node = if is_selected {
                    Node::column(0)
                        .bg(INK)
                        .border(2, INK, 14)
                        .action(cfg.action_all)
                        .feedback(Feedback::Invert)
                } else {
                    Node::column(0)
                        .bg(PAPER)
                        .border(2, INK, 14)
                        .action(cfg.action_all)
                        .feedback(Feedback::Invert)
                };
                let btn = t.add(cell_node, [aligned]);
                let sized = t.fixed(None, Some(MIN_TARGET), Some(btn));
                cells.push(t.add(Node::column(0).flex(1), [sized]));
            }
        }
        grid_rows.push(t.add(Node::row(12).cross(Cross::Center), cells));
    }

    let grid = t.add(Node::column(12).cross(Cross::Stretch), grid_rows);
    let gap = t.gap(1, 20);
    let content = t.add(
        Node::column(0).cross(Cross::Stretch),
        [header_row, gap, grid],
    );
    let padded = t.pad(Insets::new(20, margin(), 28, margin()), content);
    let rule = t.rule(3, INK);
    let sheet = t.add(Node::column(0).bg(PAPER), [rule, padded]);

    t.add(Node::column(0).hidden(true), [scrim, sheet])
}

/// The result of processing an action event on the search screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchOutcome {
    None,
    Back,
    OpenBook(usize),
    Changed,
}

/// Pre-computed search index for local and cloud library books.
/// Built once when the search screen is opened, avoiding full-collection
/// recomputation on keystrokes.
#[derive(Clone, Debug, Default)]
pub struct SearchIndex {
    pub books: Vec<IndexedBook>,
}

#[derive(Clone, Debug)]
pub struct IndexedBook {
    pub orig_index: usize,
    pub alpha: char,
    pub title_simp: String,
    pub author_simp: String,
    pub title_syllables: Vec<&'static str>,
    pub title_initials: String,
    pub title_word_initials: String,
    pub author_syllables: Vec<&'static str>,
    pub author_initials: String,
    pub author_word_initials: String,
}

fn index_text(raw: &str) -> (String, Vec<&'static str>, String, String) {
    let simp = to_simplified_str(raw);
    let mut syllables = Vec::new();
    let mut initials = String::new();
    let mut word_initials = String::new();
    let mut in_ascii_word = false;
    for c in simp.chars() {
        if let Some(syl) = pinyin::char_primary_pinyin(c) {
            syllables.push(syl);
            if let Some(first) = syl.chars().next() {
                initials.push(first);
                word_initials.push(first);
            }
            in_ascii_word = false;
        } else if let Some(letter) = fold_latin_letter(c) {
            let lower = letter.to_ascii_lowercase();
            initials.push(lower);
            if !in_ascii_word {
                word_initials.push(lower);
                in_ascii_word = true;
            }
        } else {
            in_ascii_word = false;
        }
    }
    (simp, syllables, initials, word_initials)
}

impl SearchIndex {
    /// Builds the search index from a slice of library books.
    pub fn build(books: &[Book]) -> Self {
        Self::build_pairs(books.iter().map(|b| (b.title.as_str(), b.author.as_str())))
    }

    /// Builds the search index from arbitrary `(title, author)` pairs so local,
    /// Readest, WeRead, and Jianguoyun shelves share identical matching behavior.
    pub fn build_pairs<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut indexed = Vec::new();
        for (i, (title, author)) in entries.into_iter().enumerate() {
            let alpha = alpha_bucket(title);
            let (title_simp, title_syllables, title_initials, title_word_initials) =
                index_text(title);
            let (author_simp, author_syllables, author_initials, author_word_initials) =
                index_text(author);
            indexed.push(IndexedBook {
                orig_index: i,
                alpha,
                title_simp,
                author_simp,
                title_syllables,
                title_initials,
                title_word_initials,
                author_syllables,
                author_initials,
                author_word_initials,
            });
        }
        Self { books: indexed }
    }

    /// Searches the index with a query string, returning original book indices.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let q_norm = to_simplified_str(query);
        let q = q_norm.trim();
        if q.is_empty() {
            return Vec::new();
        }

        let mut matches = Vec::new();
        for b in &self.books {
            if b.title_simp.contains(q)
                || b.author_simp.contains(q)
                || b.title_initials.contains(q)
                || b.author_initials.contains(q)
                || b.title_word_initials.contains(q)
                || b.author_word_initials.contains(q)
                || pinyin::match_pinyin_seq(&b.title_syllables, &b.title_initials, q)
                || pinyin::match_pinyin_seq(&b.author_syllables, &b.author_initials, q)
                || pinyin::match_initials(&b.title_simp, q)
                || pinyin::match_initials(&b.author_simp, q)
            {
                matches.push(b.orig_index);
            }
        }
        matches
    }

    /// Returns all original book indices whose title maps to the given A–Z / `#` bucket.
    pub fn filter_alpha(&self, letter: char) -> Vec<usize> {
        let target = letter.to_ascii_uppercase();
        self.books
            .iter()
            .filter(|b| b.alpha == target)
            .map(|b| b.orig_index)
            .collect()
    }

    /// Searches with an optional query and optional A–Z / `#` bucket filter.
    pub fn search_with_alpha(&self, query: &str, alpha: Option<char>) -> Vec<usize> {
        let trimmed = query.trim();
        match (trimmed.is_empty(), alpha) {
            (true, None) => Vec::new(),
            (true, Some(letter)) => self.filter_alpha(letter),
            (false, None) => self.search(trimmed),
            (false, Some(letter)) => {
                let target = letter.to_ascii_uppercase();
                self.search(trimmed)
                    .into_iter()
                    .filter(|&idx| self.books.get(idx).is_some_and(|b| b.alpha == target))
                    .collect()
            }
        }
    }

    /// Returns which of [`ALPHA_BUCKETS`] have at least one book in this index.
    pub fn present_alphas(&self) -> [bool; 27] {
        let mut present = [false; 27];
        for b in &self.books {
            if let Some(idx) = alpha_bucket_index(b.alpha) {
                present[idx] = true;
            }
        }
        present
    }
}

/// Handles to interactive nodes and state of the search screen.
pub struct SearchUi {
    pub keyboard: KeyboardState,
    pub back_btn: NodeId,
    pub cancel_btn: NodeId,
    pub index: SearchIndex,
    pub matched_indices: Vec<usize>,
    /// Currently selected A–Z / `#` bucket filter, if any.
    pub selected_alpha: Option<char>,
    /// Current zero-based result page (`RESULTS_PER_PAGE` items per page).
    pub result_page: usize,
    /// Whether the A–Z / `#` picker overlay is open.
    pub alpha_open: bool,
    /// Overlay node for the A–Z / `#` picker.
    pub alpha_overlay: NodeId,
}

impl SearchUi {
    /// Dispatches an action event on the search screen, updating internal state.
    pub fn handle_action(&mut self, id: ActionId) -> SearchOutcome {
        match id {
            action::BACK => SearchOutcome::Back,
            action::CANCEL => {
                if self.keyboard.pinyin.is_empty()
                    && self.keyboard.committed.is_empty()
                    && self.selected_alpha.is_none()
                {
                    SearchOutcome::Back
                } else {
                    self.keyboard.clear();
                    self.selected_alpha = None;
                    self.result_page = 0;
                    self.alpha_open = false;
                    SearchOutcome::Changed
                }
            }
            action::ALPHA_OPEN => {
                self.alpha_open = true;
                SearchOutcome::Changed
            }
            action::ALPHA_CLOSE => {
                self.alpha_open = false;
                SearchOutcome::Changed
            }
            action::ALPHA_ALL => {
                self.selected_alpha = None;
                self.result_page = 0;
                self.alpha_open = false;
                SearchOutcome::Changed
            }
            id if (action::ALPHA_BASE..action::ALPHA_BASE + ALPHA_BUCKETS.len() as ActionId)
                .contains(&id) =>
            {
                let idx = (id - action::ALPHA_BASE) as usize;
                let letter = ALPHA_BUCKETS[idx];
                if self.selected_alpha == Some(letter) {
                    self.selected_alpha = None;
                } else {
                    self.selected_alpha = Some(letter);
                }
                self.result_page = 0;
                self.alpha_open = false;
                SearchOutcome::Changed
            }
            action::RESULTS_PREV => {
                if self.result_page > 0 {
                    self.result_page -= 1;
                    SearchOutcome::Changed
                } else {
                    SearchOutcome::None
                }
            }
            action::RESULTS_NEXT => {
                let total_pages = self.matched_indices.len().div_ceil(RESULTS_PER_PAGE).max(1);
                if self.result_page + 1 < total_pages {
                    self.result_page += 1;
                    SearchOutcome::Changed
                } else {
                    SearchOutcome::None
                }
            }
            id if (action::RESULT_BASE..action::RESULT_BASE + 100).contains(&id) => {
                let offset = (id - action::RESULT_BASE) as usize;
                let idx = self.result_page * RESULTS_PER_PAGE + offset;
                if let Some(&orig_idx) = self.matched_indices.get(idx) {
                    SearchOutcome::OpenBook(orig_idx)
                } else {
                    SearchOutcome::None
                }
            }
            kb_action::SPACE => {
                self.keyboard.press_space();
                self.result_page = 0;
                SearchOutcome::Changed
            }
            kb_action::DELETE => {
                self.keyboard.press_delete();
                self.result_page = 0;
                SearchOutcome::Changed
            }
            kb_action::MODE_ZH => {
                self.keyboard.set_mode(InputMode::Chinese);
                SearchOutcome::Changed
            }
            kb_action::MODE_EN => {
                self.keyboard.set_mode(InputMode::English);
                SearchOutcome::Changed
            }
            kb_action::TOGGLE_PAGE => {
                self.keyboard.toggle_page();
                SearchOutcome::Changed
            }
            kb_action::SHIFT => {
                self.keyboard.press_shift();
                SearchOutcome::Changed
            }
            kb_action::CAND_PREV => {
                self.keyboard.prev_cand_page();
                SearchOutcome::Changed
            }
            kb_action::CAND_NEXT => {
                self.keyboard.next_cand_page();
                SearchOutcome::Changed
            }
            id if (kb_action::CAND_BASE..kb_action::CAND_BASE + 10).contains(&id) => {
                let idx = (id - kb_action::CAND_BASE) as usize;
                if self.keyboard.pick_candidate(idx) {
                    self.result_page = 0;
                    SearchOutcome::Changed
                } else {
                    SearchOutcome::None
                }
            }
            id if (kb_action::KEY_BASE..kb_action::KEY_BASE + 0x1000).contains(&id) => {
                if let Some(ch) = char::from_u32(id - kb_action::KEY_BASE) {
                    self.keyboard.press_key(ch);
                    self.result_page = 0;
                    SearchOutcome::Changed
                } else {
                    SearchOutcome::None
                }
            }
            kb_action::CONFIRM => {
                if let Some(&orig_idx) = self.matched_indices.first() {
                    SearchOutcome::OpenBook(orig_idx)
                } else {
                    SearchOutcome::None
                }
            }
            _ => SearchOutcome::None,
        }
    }
}

/// Extra options for [`build_search_screen_with_options`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchScreenOptions<'a> {
    /// Active A–Z / `#` letter filter, if any.
    pub selected_alpha: Option<char>,
    /// Current zero-based results page.
    pub result_page: usize,
    /// Whether the A–Z / `#` overlay is currently shown.
    pub alpha_open: bool,
    /// Optional source-specific placeholder override (e.g. "Search Readest").
    pub placeholder: Option<&'a str>,
}

/// Builds the search screen tree and UI handles.
///
/// `cover` reads the thumbnail of a result: only the handful of books the
/// screen draws ask for one, so searching a thousand books never reads a
/// thousand pictures.
pub fn build_search_screen(
    t: &mut Tree,
    s: &Styles,
    books: &[Book],
    cover: &mut dyn FnMut(usize) -> Option<GrayImage>,
    index: &SearchIndex,
    keyboard_state: &KeyboardState,
    status: &StatusLine,
) -> (NodeId, SearchUi) {
    build_search_screen_with_options(
        t,
        s,
        books,
        cover,
        index,
        keyboard_state,
        status,
        SearchScreenOptions::default(),
    )
}

/// Builds the search screen with A–Z / `#` filter state, result paging, and an
/// optional source-specific placeholder.
#[allow(clippy::too_many_arguments)]
pub fn build_search_screen_with_options(
    t: &mut Tree,
    s: &Styles,
    books: &[Book],
    cover: &mut dyn FnMut(usize) -> Option<GrayImage>,
    index: &SearchIndex,
    keyboard_state: &KeyboardState,
    status: &StatusLine,
    opts: SearchScreenOptions<'_>,
) -> (NodeId, SearchUi) {
    let bar = status_line(t, s, status);
    let status_bar = t.pad(Insets::vh(0, margin()), bar.root);

    let placeholder = opts
        .placeholder
        .unwrap_or_else(|| tr(Msg::ImeSearchPlaceholder));

    // Search header bar: [Back] [Input Box] [A-Z] [Cancel]
    let back_btn = icon_button(t, Icon::ArrowLeft, IconSize::STANDARD, action::BACK);

    let input_node = build_input_box(
        t,
        s,
        &keyboard_state.committed,
        &keyboard_state.pinyin,
        placeholder,
    );
    let input_wrap = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(s.density.px(88)),
        })
        .flex(1),
        [input_node],
    );

    let alpha_btn = build_alpha_button(t, s, opts.selected_alpha, action::ALPHA_OPEN);
    let cancel_btn = text_button(t, tr(Msg::CommonCancel), s.ui(), action::CANCEL);

    let header_bar = t.add(
        Node::row(s.density.px(12)).cross(Cross::Center),
        [back_btn, input_wrap, alpha_btn, cancel_btn],
    );
    let header_bar = t.pad(Insets::vh(0, margin()), header_bar);

    // Results area
    let query = keyboard_state.query();
    let matched_indices = index.search_with_alpha(&query, opts.selected_alpha);
    let total_pages = matched_indices.len().div_ceil(RESULTS_PER_PAGE).max(1);
    let result_page = opts.result_page.min(total_pages - 1);

    let mut results_nodes = Vec::new();

    let header_title_text = match opts.selected_alpha {
        Some(ch) if !matched_indices.is_empty() => {
            format!(
                "{} · [{}] ({})",
                tr(Msg::ImeSearchResults),
                ch,
                matched_indices.len()
            )
        }
        Some(ch) => format!("{} · [{}]", tr(Msg::ImeSearchResults), ch),
        None if !matched_indices.is_empty() => {
            format!("{} ({})", tr(Msg::ImeSearchResults), matched_indices.len())
        }
        None => tr(Msg::ImeSearchResults).to_string(),
    };
    let title_label = t.label(
        &header_title_text,
        TextStyle::new(FamilyId(0), 32.0)
            .at_density(s.density)
            .gray(INK_2),
    );
    if total_pages > 1 {
        let prev = icon_button(t, Icon::ChevronLeft, 36, action::RESULTS_PREV);
        let next = icon_button(t, Icon::ChevronRight, 36, action::RESULTS_NEXT);
        let page_lbl = t.label(
            &format!("{}/{}", result_page + 1, total_pages),
            TextStyle::new(FamilyId(0), 28.0)
                .at_density(s.density)
                .gray(INK_2),
        );
        let pager = t.add(Node::row(8).cross(Cross::Center), [prev, page_lbl, next]);
        let fill = t.spacer(1);
        results_nodes.push(t.add(
            Node::row(0).cross(Cross::Center),
            [title_label, fill, pager],
        ));
    } else {
        results_nodes.push(title_label);
    }

    if query.trim().is_empty() && opts.selected_alpha.is_none() {
        let hint = t.label(
            placeholder,
            TextStyle::new(FamilyId(0), 32.0)
                .at_density(s.density)
                .gray(INK_3),
        );
        results_nodes.push(t.pad(Insets::vh(s.density.px(24), 0), hint));
    } else if matched_indices.is_empty() {
        let empty_msg = match (query.trim().is_empty(), opts.selected_alpha) {
            (true, Some(letter)) => tf!(Msg::LibraryAlphaEmpty, letter = letter),
            _ => tr(Msg::ImeNoResults).to_string(),
        };
        let empty = t.label(
            &empty_msg,
            TextStyle::new(FamilyId(0), 32.0)
                .at_density(s.density)
                .gray(INK_3),
        );
        results_nodes.push(t.pad(Insets::vh(s.density.px(24), 0), empty));
    } else {
        let start = result_page * RESULTS_PER_PAGE;
        let end = (start + RESULTS_PER_PAGE).min(matched_indices.len());
        for (match_idx, &orig_idx) in matched_indices[start..end].iter().enumerate() {
            let book = &books[orig_idx];

            let cover = Cover::new(&book.title, &book.author, s.family)
                .with_mark(book.mark())
                .with_image(cover(orig_idx));
            let mark_node = t.custom(cover);
            let mark_box = t.fixed(
                Some(s.density.px(108)),
                Some(s.density.px(144)),
                Some(mark_node),
            );

            // Book info
            let book_title = t.label(
                &book.title,
                TextStyle::new(FamilyId(0), 40.0)
                    .at_density(s.density)
                    .bold()
                    .gray(INK),
            );
            // The format comes from the library record, the same field
            // the library list draws (FIX-106): search used to print
            // "EPUB" for every book, PDF and CBZ included.
            let sub_str = if book.author.trim().is_empty() {
                book.format.clone()
            } else if book.format.trim().is_empty() {
                book.author.clone()
            } else {
                format!("{} · {}", book.author, book.format)
            };
            let book_sub = t.label(
                &sub_str,
                TextStyle::new(FamilyId(0), 32.0)
                    .at_density(s.density)
                    .gray(INK_2),
            );
            let info_col = t.add(
                Node::column(s.density.px(8)).cross(Cross::Start).flex(1),
                [book_title, book_sub],
            );

            let card_row = t.add(
                Node::row(s.density.px(24)).cross(Cross::Center),
                [mark_box, info_col],
            );

            let card_pad = t.pad(Insets::all(s.density.px(20)), card_row);
            let card_btn = t.add(
                Node::new(Kind::Fixed { w: None, h: None })
                    .bg(242)
                    .border(0, 0, 24)
                    .action(action::RESULT_BASE + (match_idx as ActionId))
                    .feedback(Feedback::Invert),
                [card_pad],
            );

            results_nodes.push(t.pad(Insets::new(s.density.px(12), 0, 0, 0), card_btn));
        }
    }

    let results_col = t.add(Node::column(s.density.px(8)), results_nodes);
    let results_area = t.pad(
        Insets::new(s.density.px(20), margin(), 0, margin()),
        results_col,
    );
    let top_half = t.add(
        Node::column(s.density.px(12)).flex(1),
        [status_bar, header_bar, results_area],
    );

    // Keyboard at bottom
    let kb_node = build_keyboard(t, s, keyboard_state, tr(Msg::CommonSearch));

    let base = t.add(Node::column(0), [top_half, kb_node]);
    let alpha_overlay = build_alpha_overlay(
        t,
        s,
        &AlphaOverlayConfig {
            selected: opts.selected_alpha,
            present: index.present_alphas(),
            action_close: action::ALPHA_CLOSE,
            action_all: action::ALPHA_ALL,
            action_letter_base: action::ALPHA_BASE,
        },
    );
    if opts.alpha_open {
        t.set_hidden(alpha_overlay, false);
    }
    let root = t.add(Node::new(Kind::Stack), [base, alpha_overlay]);
    t.set_root(root);

    (
        root,
        SearchUi {
            keyboard: keyboard_state.clone(),
            back_btn,
            cancel_btn,
            index: index.clone(),
            matched_indices,
            selected_alpha: opts.selected_alpha,
            result_page,
            alpha_open: opts.alpha_open,
            alpha_overlay,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_test_books() -> Vec<Book> {
        vec![
            Book::new("紅樓夢", "曹雪芹", 0.35),
            Book::new("西游记", "吴承恩", 0.10),
            Book::new("三国演义", "罗贯中", 0.0),
            Book::new("水浒传", "施耐庵", 0.85),
            Book::new("War and Peace", "Leo Tolstoy", 0.5),
            Book::new("1984", "George Orwell", 0.2),
        ]
    }

    /// Every label under `id`, in tree order.
    fn texts(t: &Tree, id: NodeId) -> Vec<String> {
        let mut out = Vec::new();
        if let Kind::Text { para, .. } = &t.node(id).kind {
            out.push(para.text());
        }
        for child in &t.node(id).children {
            out.extend(texts(t, *child));
        }
        out
    }

    fn test_status() -> StatusLine<'static> {
        StatusLine {
            clock: "21:38",
            battery: Some(0.82),
            charging: false,
        }
    }

    /// FIX-106: a search result says the book's real format, the same one the
    /// library list shows. It used to say EPUB for every book.
    #[test]
    fn results_name_the_book_format_not_epub() {
        let books = vec![
            Book::new("Skan", "Jan Kowalski", 0.1).with_format("PDF"),
            Book::new("Komiks", "Anna Nowak", 0.2).with_format("CBZ"),
            Book::new("Notatki", "Bolesław Prus", 0.3).with_format("TXT"),
        ];
        let mut t = Tree::new();
        let s = Styles::new(FamilyId(0));
        let index = SearchIndex::build(&books);
        let mut keyboard = KeyboardState::new();
        keyboard.committed = "a".to_string();
        let (root, search) = build_search_screen(
            &mut t,
            &s,
            &books,
            &mut |_| None,
            &index,
            &keyboard,
            &test_status(),
        );
        assert_eq!(search.matched_indices.len(), 3);
        let shown = texts(&t, root);
        assert!(
            shown.contains(&"Jan Kowalski · PDF".to_string()),
            "{shown:?}"
        );
        assert!(shown.contains(&"Anna Nowak · CBZ".to_string()), "{shown:?}");
        assert!(
            shown.contains(&"Bolesław Prus · TXT".to_string()),
            "{shown:?}"
        );
        assert!(!shown.iter().any(|s| s.ends_with("· EPUB")), "{shown:?}");
    }

    /// The screen draws at most three results, so a library of a thousand
    /// books must not read a thousand thumbnails on the way in.
    #[test]
    fn only_the_results_drawn_ask_for_a_cover() {
        let mut t = Tree::new();
        let s = Styles::new(FamilyId(0));
        let books: Vec<Book> = (0..40)
            .map(|i| Book::new(&format!("Red Book {i}"), "An Author", 0.1))
            .collect();
        let index = SearchIndex::build(&books);
        let mut keyboard = KeyboardState::new();
        keyboard.set_mode(InputMode::English);
        for c in "red".chars() {
            keyboard.press_key(c);
        }
        let status = StatusLine {
            clock: "21:38",
            battery: Some(0.82),
            charging: false,
        };
        let mut asked = Vec::new();
        let (_, search) = build_search_screen(
            &mut t,
            &s,
            &books,
            &mut |i| {
                asked.push(i);
                None
            },
            &index,
            &keyboard,
            &status,
        );
        assert_eq!(search.matched_indices.len(), 40);
        assert_eq!(asked.len(), 3, "only the drawn results are asked");
    }

    #[test]
    fn alpha_bucket_handles_chinese_pinyin_english_diacritics_and_digits() {
        assert_eq!(alpha_bucket("紅樓夢"), 'H');
        assert_eq!(alpha_bucket("《红楼梦》"), 'H');
        assert_eq!(alpha_bucket("西游记"), 'X');
        assert_eq!(alpha_bucket("三国演义"), 'S');
        assert_eq!(alpha_bucket("War and Peace"), 'W');
        assert_eq!(alpha_bucket("Łódź"), 'L');
        assert_eq!(alpha_bucket("Świat"), 'S');
        assert_eq!(alpha_bucket("1984"), '#');
        assert_eq!(alpha_bucket("   "), '#');
    }

    #[test]
    fn alpha_index_and_initials_search_work_together() {
        let books = sample_test_books();
        let index = SearchIndex::build(&books);

        // Alpha bucket filtering: H -> 紅樓夢, S -> 三国演义 & 水浒传, W -> War and Peace, # -> 1984
        assert_eq!(index.filter_alpha('H'), vec![0]);
        assert_eq!(index.filter_alpha('S'), vec![2, 3]);
        assert_eq!(index.filter_alpha('W'), vec![4]);
        assert_eq!(index.filter_alpha('#'), vec![5]);

        // Initials search: Chinese title/author initials & English word initials
        assert_eq!(index.search("hlm"), vec![0]);
        assert_eq!(index.search("cxq"), vec![0]);
        assert_eq!(index.search("wap"), vec![4]);
        assert_eq!(index.search("tolstoy"), vec![4]);

        // Action dispatch for alpha filter selection & reset
        let mut t = Tree::new();
        let s = Styles::new(FamilyId(0));
        let state = KeyboardState::new();
        let (_, mut search) = build_search_screen(
            &mut t,
            &s,
            &books,
            &mut |_| None,
            &index,
            &state,
            &test_status(),
        );
        assert_eq!(
            search.handle_action(action::ALPHA_OPEN),
            SearchOutcome::Changed
        );
        assert!(search.alpha_open);
        let h_idx = alpha_bucket_index('H').unwrap() as ActionId;
        assert_eq!(
            search.handle_action(action::ALPHA_BASE + h_idx),
            SearchOutcome::Changed
        );
        assert_eq!(search.selected_alpha, Some('H'));
        assert!(!search.alpha_open);
        assert_eq!(
            search.handle_action(action::ALPHA_ALL),
            SearchOutcome::Changed
        );
        assert_eq!(search.selected_alpha, None);
    }

    #[test]
    fn search_screen_layout_and_matching() {
        let mut t = Tree::new();
        let s = Styles::new(FamilyId(0));
        let books = sample_test_books();
        let index = SearchIndex::build(&books);
        let state = KeyboardState::new();
        let status = StatusLine {
            clock: "21:38",
            battery: Some(0.82),
            charging: false,
        };

        // Initially empty
        let (_, mut search) = build_search_screen(
            &mut t,
            &s,
            &books,
            &mut |i| books[i].cover.clone(),
            &index,
            &state,
            &status,
        );
        assert!(search.matched_indices.is_empty());

        // 1. Uncommitted pinyin "hong" matches "紅樓夢"
        for c in "hong".chars() {
            search.handle_action(kb_action::KEY_BASE + (c as ActionId));
        }
        assert_eq!(search.keyboard.pinyin, "hong");
        let mut t_hong = Tree::new();
        let (_, search_hong) = build_search_screen(
            &mut t_hong,
            &s,
            &books,
            &mut |i| books[i].cover.clone(),
            &index,
            &search.keyboard,
            &status,
        );
        assert_eq!(search_hong.matched_indices.len(), 1);
        assert_eq!(search_hong.matched_indices[0], 0);

        // 2. Clear and type initials "hlm"
        search.keyboard.clear();
        for c in "hlm".chars() {
            search.handle_action(kb_action::KEY_BASE + (c as ActionId));
        }
        assert_eq!(search.keyboard.pinyin, "hlm");
        let mut t_hlm = Tree::new();
        let (_, search_hlm) = build_search_screen(
            &mut t_hlm,
            &s,
            &books,
            &mut |i| books[i].cover.clone(),
            &index,
            &search.keyboard,
            &status,
        );
        assert_eq!(search_hlm.matched_indices.len(), 1);
        assert_eq!(search_hlm.matched_indices[0], 0);

        // 3. Clear and type full pinyin prefix "honglou"
        search.keyboard.clear();
        for c in "honglou".chars() {
            search.handle_action(kb_action::KEY_BASE + (c as ActionId));
        }
        assert_eq!(search.keyboard.pinyin, "honglou");
        let mut t_hl = Tree::new();
        let (_, search_hl) = build_search_screen(
            &mut t_hl,
            &s,
            &books,
            &mut |i| books[i].cover.clone(),
            &index,
            &search.keyboard,
            &status,
        );
        assert_eq!(search_hl.matched_indices.len(), 1);
        assert_eq!(search_hl.matched_indices[0], 0);

        // 4. Select simplified candidate "红" matches traditional "紅樓夢"
        search.keyboard.clear();
        search.keyboard.committed = "红".to_string();
        let mut t_simp = Tree::new();
        let (_, search_simp) = build_search_screen(
            &mut t_simp,
            &s,
            &books,
            &mut |i| books[i].cover.clone(),
            &index,
            &search.keyboard,
            &status,
        );
        assert_eq!(search_simp.matched_indices.len(), 1);
        assert_eq!(search_simp.matched_indices[0], 0);

        // Cancel clears
        assert_eq!(search.handle_action(action::CANCEL), SearchOutcome::Changed);
        assert_eq!(search.keyboard.committed, "");
        assert_eq!(search.keyboard.pinyin, "");

        // Cancel again returns back
        assert_eq!(search.handle_action(action::CANCEL), SearchOutcome::Back);
    }
}
