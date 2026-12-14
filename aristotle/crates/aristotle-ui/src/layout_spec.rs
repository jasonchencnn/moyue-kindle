// SPDX-License-Identifier: AGPL-3.0-or-later
//! The screens' layout specs: one `const` table per screen family.
//!
//! Every value is in reference pixels, the prototypes' 300 DPI grid, so the
//! tree scales the whole design once for a panel of another DPI. The tables
//! are plain `Copy` data: choosing one costs a match and allocates nothing.
//!
//! The five portrait tables follow [`ScreenProfile`], plus [`LANDSCAPE`] for
//! a panel wider than it is tall. The six-inch table is the one the old
//! `Compact` rhythm squeezed: a Paperwhite 3 has the same physical 6-inch
//! page as a Voyage, so it gets the prototype's full type and card sizes,
//! not the 600 x 800 emergency ones.
//!
//! [`HomeSpec`] covers the home screen, [`LibrarySpec`] the library grid,
//! [`MineSpec`] the "mine" page, [`TypesetSpec`] the reader's typeset sheet
//! and [`SettingsSpec`] the settings pages.

use crate::geom::{Density, Size};
use crate::theme::ScreenProfile;

/// The type scale of the home screen, in reference pixels.
///
/// Each entry is a size and its line height, because the compact rhythm
/// used tighter lines than the roomy one and both are part of the look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeType {
    /// The big time of the clock card.
    pub clock: f32,
    /// Its line height.
    pub clock_lh: f32,
    /// The time of the one-line clock.
    pub clock_line: f32,
    /// Its line height.
    pub clock_line_lh: f32,
    /// The weekday of the "big weekday" clock.
    pub weekday: f32,
    /// Its line height.
    pub weekday_lh: f32,
    /// The title of the book being read.
    pub book: f32,
    /// Its line height.
    pub book_lh: f32,
    /// A number of the statistics row.
    pub number: f32,
    /// Its line height.
    pub number_lh: f32,
    /// A section title, a date.
    pub section: f32,
    /// Its line height.
    pub section_lh: f32,
    /// A date that is not a title.
    pub date: f32,
    /// Its line height.
    pub date_lh: f32,
    /// The quotation.
    pub quote: f32,
    /// Its line height.
    pub quote_lh: f32,
    /// The lunar calendar.
    pub lunar: f32,
    /// Its line height.
    pub lunar_lh: f32,
    /// The words on a black button.
    pub button: f32,
    /// Its line height.
    pub button_lh: f32,
    /// A line of metadata.
    pub meta: f32,
    /// Its line height.
    pub meta_lh: f32,
    /// The title of a book in the recent row.
    pub recent: f32,
    /// Its line height.
    pub recent_lh: f32,
    /// A percentage.
    pub percent: f32,
    /// Its line height.
    pub percent_lh: f32,
    /// A small label.
    pub small: f32,
    /// Its line height.
    pub small_lh: f32,
    /// The words of a chip.
    pub chip: f32,
    /// Its line height.
    pub chip_lh: f32,
}

/// The card of the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockSpec {
    /// Padding above and below the content.
    pub pad_y: i32,
    /// Padding on the left and right.
    pub pad_x: i32,
    /// Corner radius of the card.
    pub radius: i32,
    /// The gap between the time and the date column.
    pub gap: i32,
    /// Padding of the one-line clock.
    pub line_pad_y: i32,
    /// Padding of the one-line clock.
    pub line_pad_x: i32,
    /// Its gap between the time and the date.
    pub line_gap: i32,
    /// Its corner radius.
    pub line_radius: i32,
    /// The gap between the date and the line under it.
    pub col_gap: i32,
    /// The gap of the weekday clock's column.
    pub weekday_gap: i32,
    /// The gap between the lunar calendar and the solar term.
    pub term_gap: i32,
}

/// The card of the book being read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadingSpec {
    /// The height of the row of the card, without its padding.
    pub h: i32,
    /// The padding around the row.
    pub pad: i32,
    /// The width of the cover.
    pub cover_w: i32,
    /// The height of the cover.
    pub cover_h: i32,
    /// The smallest width of the column that holds the button.
    pub button_col: i32,
    /// The gap between the cover, the text and the button.
    pub row_gap: i32,
    /// Corner radius of the card.
    pub radius: i32,
    /// The space above the title.
    pub title_gap: i32,
    /// The space above the author and chapter line.
    pub sub_gap: i32,
    /// The space above the line of the time left.
    pub left_gap: i32,
    /// The gap between the progress bar and its percentage.
    pub pct_gap: i32,
    /// The height of the progress bar.
    pub bar_h: i32,
    /// The horizontal padding of the black button.
    pub button_pad_x: i32,
    /// The height of the black button.
    pub button_h: i32,
}

/// The row of three statistics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatsSpec {
    /// The gap between two cards.
    pub gap: i32,
    /// The padding above and below the content of a card.
    pub pad_y: i32,
    /// The padding on the left and right.
    pub pad_x: i32,
    /// Corner radius of a card.
    pub radius: i32,
    /// The gap between the label and the value.
    pub inner_gap: i32,
    /// The gap between the number and its unit.
    pub col_gap: i32,
}

/// The block of the books opened lately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecentSpec {
    /// The width of a cover.
    pub cover_w: i32,
    /// The height of a cover.
    pub cover_h: i32,
    /// How many books one page holds.
    pub per_page: usize,
    /// The height of the heading row.
    pub heading_h: i32,
    /// The gap between the heading and the books.
    pub heading_gap: i32,
    /// The gap between two books of a page.
    pub row_gap: i32,
    /// The gap between the books and the dots.
    pub dots_gap: i32,
    /// The gap between a cover and its text.
    pub cell_gap: i32,
    /// The gap between the title and the progress line.
    pub info_gap: i32,
    /// The gap between the progress bar and its percentage.
    pub pct_gap: i32,
    /// The height of the progress bar.
    pub bar_h: i32,
}

/// The card of the quotation of the day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteSpec {
    /// The most lines the quotation may take.
    pub lines: usize,
    /// The padding above and below the content.
    pub pad_y: i32,
    /// The padding on the left and right.
    pub pad_x: i32,
    /// Corner radius of the card.
    pub radius: i32,
    /// The side of the button that asks for another quotation.
    pub button: i32,
    /// The gap between the words and the button.
    pub row_gap: i32,
    /// The gap between the quotation and its byline.
    pub text_gap: i32,
    /// The padding of the mark above and below.
    pub mark_pad_y: i32,
    /// The padding of the mark on the left and right.
    pub mark_pad_x: i32,
    /// The size of the icon on the button.
    pub icon: i32,
}

/// The home screen's measurements for one panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeSpec {
    /// The space between the status bar and the first block.
    pub top_pad: i32,
    /// The space between the last block and the navigation bar.
    pub bottom_pad: i32,
    /// The least space between two blocks.
    pub block_gap: i32,
    /// The least space between the books opened lately and the quotation.
    pub quote_gap: i32,
    /// How the spare height is shared by the gaps between blocks, including
    /// the one under the clock card. Zero keeps those gaps fixed.
    pub gap_weight: u16,
    /// How the spare height before the quotation is shared. The reference
    /// 7-inch look leans on this one so the quotation stays at the foot.
    pub quote_weight: u16,
    /// The gap weight when the quotation is off: the spare height is then
    /// shared by the gaps that are left, so the screen does not end in one
    /// dead band under the books.
    pub open_gap_weight: u16,
    /// The space under the last block when the quotation is off. It takes a
    /// share of the spare height too, so nothing collects at the foot.
    pub tail_weight: u16,
    /// The padding of the chip that marks the reading card or the term.
    pub chip_pad_y: i32,
    /// The padding of the chip on the left and right.
    pub chip_pad_x: i32,
    /// The clock card.
    pub clock: ClockSpec,
    /// The card of the book being read.
    pub reading: ReadingSpec,
    /// The row of statistics.
    pub stats: StatsSpec,
    /// The books opened lately.
    pub recent: RecentSpec,
    /// The quotation of the day.
    pub quote: QuoteSpec,
    /// The type scale.
    pub ty: HomeType,
}

/// A six-inch high-DPI panel: Paperwhite 3/4, Voyage, Oasis 1, Basic 4/5.
const COMPACT_HI_DPI: HomeSpec = HomeSpec {
    top_pad: 20,
    bottom_pad: 24,
    block_gap: 24,
    quote_gap: 24,
    gap_weight: 1,
    quote_weight: 1,
    open_gap_weight: 1,
    tail_weight: 1,
    chip_pad_y: 9,
    chip_pad_x: 16,
    clock: ClockSpec {
        pad_y: 22,
        pad_x: 30,
        radius: 26,
        gap: 26,
        line_pad_y: 18,
        line_pad_x: 28,
        line_gap: 26,
        line_radius: 22,
        col_gap: 10,
        weekday_gap: 8,
        term_gap: 18,
    },
    reading: ReadingSpec {
        h: 324,
        pad: 24,
        cover_w: 200,
        cover_h: 272,
        button_col: 226,
        row_gap: 26,
        radius: 24,
        title_gap: 15,
        sub_gap: 5,
        left_gap: 3,
        pct_gap: 18,
        bar_h: 12,
        button_pad_x: 26,
        button_h: 80,
    },
    stats: StatsSpec {
        gap: 16,
        pad_y: 15,
        pad_x: 19,
        radius: 22,
        inner_gap: 4,
        col_gap: 8,
    },
    recent: RecentSpec {
        cover_w: 126,
        cover_h: 168,
        per_page: 3,
        heading_h: 64,
        heading_gap: 12,
        row_gap: 20,
        dots_gap: 10,
        cell_gap: 14,
        info_gap: 8,
        pct_gap: 10,
        bar_h: 10,
    },
    quote: QuoteSpec {
        lines: 3,
        pad_y: 20,
        pad_x: 24,
        radius: 22,
        button: 80,
        row_gap: 18,
        text_gap: 7,
        mark_pad_y: 7,
        mark_pad_x: 15,
        icon: 32,
    },
    ty: HomeType {
        clock: 132.0,
        clock_lh: 0.86,
        clock_line: 80.0,
        clock_line_lh: 1.0,
        weekday: 46.0,
        weekday_lh: 1.18,
        book: 52.0,
        book_lh: 1.18,
        number: 42.0,
        number_lh: 1.1,
        section: 36.0,
        section_lh: 1.18,
        date: 34.0,
        date_lh: 1.18,
        quote: 38.0,
        quote_lh: 1.4,
        lunar: 32.0,
        lunar_lh: 1.18,
        button: 34.0,
        button_lh: 1.18,
        meta: 30.0,
        meta_lh: 1.3,
        recent: 32.0,
        recent_lh: 1.3,
        percent: 36.0,
        percent_lh: 1.0,
        small: 30.0,
        small_lh: 1.18,
        chip: 28.0,
        chip_lh: 1.0,
    },
};

/// A 6-inch low-DPI panel: Kindle 10, Basic 2/3 (600 x 800 at 167 DPI).
/// The page is the same physical 6 inches as the high-DPI one, but its
/// coarser grid rounds line heights up, so the cards are a little shorter
/// and the covers a little smaller to keep the same rhythm without spilling.
const SMALL_LOW_DPI: HomeSpec = HomeSpec {
    top_pad: 18,
    bottom_pad: 20,
    block_gap: 20,
    quote_gap: 20,
    gap_weight: 1,
    quote_weight: 1,
    open_gap_weight: 1,
    tail_weight: 1,
    chip_pad_y: 8,
    chip_pad_x: 14,
    clock: ClockSpec {
        pad_y: 20,
        pad_x: 28,
        radius: 24,
        gap: 24,
        line_pad_y: 16,
        line_pad_x: 26,
        line_gap: 24,
        line_radius: 20,
        col_gap: 8,
        weekday_gap: 6,
        term_gap: 16,
    },
    reading: ReadingSpec {
        h: 312,
        pad: 22,
        cover_w: 192,
        cover_h: 256,
        button_col: 214,
        row_gap: 22,
        radius: 22,
        title_gap: 13,
        sub_gap: 4,
        left_gap: 3,
        pct_gap: 16,
        bar_h: 12,
        button_pad_x: 24,
        button_h: 76,
    },
    stats: StatsSpec {
        gap: 14,
        pad_y: 14,
        pad_x: 17,
        radius: 20,
        inner_gap: 4,
        col_gap: 7,
    },
    recent: RecentSpec {
        cover_w: 120,
        cover_h: 160,
        per_page: 3,
        heading_h: 64,
        heading_gap: 10,
        row_gap: 18,
        dots_gap: 9,
        cell_gap: 12,
        info_gap: 7,
        pct_gap: 9,
        bar_h: 10,
    },
    quote: QuoteSpec {
        lines: 3,
        pad_y: 18,
        pad_x: 22,
        radius: 20,
        button: 74,
        row_gap: 16,
        text_gap: 6,
        mark_pad_y: 6,
        mark_pad_x: 14,
        icon: 30,
    },
    ty: HomeType {
        clock: 124.0,
        clock_lh: 0.86,
        clock_line: 76.0,
        clock_line_lh: 1.0,
        weekday: 44.0,
        weekday_lh: 1.16,
        book: 50.0,
        book_lh: 1.16,
        number: 40.0,
        number_lh: 1.1,
        section: 34.0,
        section_lh: 1.16,
        date: 32.0,
        date_lh: 1.16,
        quote: 36.0,
        quote_lh: 1.36,
        lunar: 30.0,
        lunar_lh: 1.16,
        button: 32.0,
        button_lh: 1.16,
        meta: 29.0,
        meta_lh: 1.28,
        recent: 30.0,
        recent_lh: 1.28,
        percent: 34.0,
        percent_lh: 1.0,
        small: 29.0,
        small_lh: 1.16,
        chip: 27.0,
        chip_lh: 1.0,
    },
};

/// A 6-inch mid-DPI panel: Paperwhite 1/2 (758 x 1024 at 212 DPI).
const SMALL_MID_DPI: HomeSpec = HomeSpec {
    top_pad: 19,
    bottom_pad: 22,
    block_gap: 22,
    quote_gap: 22,
    gap_weight: 1,
    quote_weight: 1,
    open_gap_weight: 1,
    tail_weight: 1,
    chip_pad_y: 8,
    chip_pad_x: 15,
    clock: ClockSpec {
        pad_y: 21,
        pad_x: 29,
        radius: 25,
        gap: 25,
        line_pad_y: 17,
        line_pad_x: 27,
        line_gap: 25,
        line_radius: 21,
        col_gap: 9,
        weekday_gap: 7,
        term_gap: 17,
    },
    reading: ReadingSpec {
        h: 316,
        pad: 23,
        cover_w: 196,
        cover_h: 264,
        button_col: 220,
        row_gap: 24,
        radius: 23,
        title_gap: 14,
        sub_gap: 5,
        left_gap: 3,
        pct_gap: 17,
        bar_h: 12,
        button_pad_x: 25,
        button_h: 78,
    },
    stats: StatsSpec {
        gap: 15,
        pad_y: 15,
        pad_x: 18,
        radius: 21,
        inner_gap: 4,
        col_gap: 8,
    },
    recent: RecentSpec {
        cover_w: 122,
        cover_h: 162,
        per_page: 3,
        heading_h: 64,
        heading_gap: 11,
        row_gap: 19,
        dots_gap: 10,
        cell_gap: 13,
        info_gap: 8,
        pct_gap: 10,
        bar_h: 10,
    },
    quote: QuoteSpec {
        lines: 3,
        pad_y: 19,
        pad_x: 23,
        radius: 21,
        button: 77,
        row_gap: 17,
        text_gap: 7,
        mark_pad_y: 7,
        mark_pad_x: 14,
        icon: 31,
    },
    ty: HomeType {
        clock: 128.0,
        clock_lh: 0.86,
        clock_line: 78.0,
        clock_line_lh: 1.0,
        weekday: 45.0,
        weekday_lh: 1.17,
        book: 51.0,
        book_lh: 1.17,
        number: 41.0,
        number_lh: 1.1,
        section: 35.0,
        section_lh: 1.17,
        date: 33.0,
        date_lh: 1.17,
        quote: 37.0,
        quote_lh: 1.38,
        lunar: 31.0,
        lunar_lh: 1.17,
        button: 33.0,
        button_lh: 1.17,
        meta: 30.0,
        meta_lh: 1.29,
        recent: 31.0,
        recent_lh: 1.29,
        percent: 35.0,
        percent_lh: 1.0,
        small: 30.0,
        small_lh: 1.17,
        chip: 28.0,
        chip_lh: 1.0,
    },
};

/// A 6.8 to 7-inch flagship panel: Paperwhite 5, Oasis 2/3, Paperwhite 6.
/// This is the reference look of the prototype; it is kept as it was.
const MEDIUM_7_INCH: HomeSpec = HomeSpec {
    top_pad: 28,
    bottom_pad: 20,
    block_gap: 28,
    // Minimum slack above the quotation: keeps 1236x1648 (PW5) from collapsing
    // the quote footer in English while preserving top-of-screen alignment and
    // letting 1264x1680+ share extra height evenly via gap_weight/quote_weight.
    quote_gap: 22,
    gap_weight: 1,
    quote_weight: 1,
    open_gap_weight: 1,
    tail_weight: 1,
    chip_pad_y: 14,
    chip_pad_x: 22,
    clock: ClockSpec {
        pad_y: 28,
        pad_x: 40,
        radius: 32,
        gap: 40,
        line_pad_y: 24,
        line_pad_x: 36,
        line_gap: 32,
        line_radius: 24,
        col_gap: 12,
        weekday_gap: 10,
        term_gap: 20,
    },
    reading: ReadingSpec {
        h: 360,
        pad: 36,
        cover_w: 240,
        cover_h: 320,
        button_col: 264,
        row_gap: 36,
        radius: 32,
        title_gap: 22,
        sub_gap: 6,
        left_gap: 4,
        pct_gap: 24,
        bar_h: 12,
        button_pad_x: 36,
        button_h: 88,
    },
    stats: StatsSpec {
        gap: 20,
        pad_y: 20,
        pad_x: 24,
        radius: 24,
        inner_gap: 4,
        col_gap: 10,
    },
    recent: RecentSpec {
        cover_w: 144,
        cover_h: 192,
        per_page: 3,
        heading_h: 64,
        heading_gap: 24,
        row_gap: 32,
        dots_gap: 16,
        cell_gap: 20,
        info_gap: 10,
        pct_gap: 12,
        bar_h: 10,
    },
    quote: QuoteSpec {
        lines: 8,
        pad_y: 26,
        pad_x: 30,
        radius: 24,
        button: 88,
        row_gap: 24,
        text_gap: 8,
        mark_pad_y: 10,
        mark_pad_x: 18,
        icon: 36,
    },
    ty: HomeType {
        clock: 160.0,
        clock_lh: 0.86,
        clock_line: 96.0,
        clock_line_lh: 1.0,
        weekday: 56.0,
        weekday_lh: 1.2,
        book: 64.0,
        book_lh: 1.2,
        number: 48.0,
        number_lh: 1.1,
        section: 40.0,
        section_lh: 1.2,
        date: 40.0,
        date_lh: 1.2,
        quote: 40.0,
        quote_lh: 1.5,
        lunar: 36.0,
        lunar_lh: 1.2,
        button: 36.0,
        button_lh: 1.2,
        meta: 34.0,
        meta_lh: 1.4,
        recent: 34.0,
        recent_lh: 1.3,
        percent: 40.0,
        percent_lh: 1.0,
        small: 32.0,
        small_lh: 1.2,
        chip: 32.0,
        chip_lh: 1.0,
    },
};

/// A 10-inch panel: Scribe (1860 x 2480 at 300 DPI). Everything grows with
/// the page: the clock, the reading card, the statistics, four covers at a
/// time, and a four-line quotation, so the two-thirds of the screen that
/// used to be white are filled.
const LARGE_10_INCH: HomeSpec = HomeSpec {
    top_pad: 36,
    bottom_pad: 40,
    block_gap: 34,
    quote_gap: 34,
    gap_weight: 1,
    quote_weight: 1,
    open_gap_weight: 1,
    tail_weight: 1,
    chip_pad_y: 14,
    chip_pad_x: 26,
    clock: ClockSpec {
        pad_y: 38,
        pad_x: 48,
        radius: 34,
        gap: 40,
        line_pad_y: 32,
        line_pad_x: 52,
        line_gap: 40,
        line_radius: 30,
        col_gap: 16,
        weekday_gap: 14,
        term_gap: 28,
    },
    reading: ReadingSpec {
        h: 520,
        pad: 42,
        cover_w: 300,
        cover_h: 400,
        button_col: 360,
        row_gap: 44,
        radius: 36,
        title_gap: 26,
        sub_gap: 10,
        left_gap: 6,
        pct_gap: 30,
        bar_h: 16,
        button_pad_x: 44,
        button_h: 108,
    },
    stats: StatsSpec {
        gap: 26,
        pad_y: 28,
        pad_x: 34,
        radius: 28,
        inner_gap: 4,
        col_gap: 12,
    },
    recent: RecentSpec {
        cover_w: 208,
        cover_h: 276,
        per_page: 4,
        heading_h: 80,
        heading_gap: 22,
        row_gap: 40,
        dots_gap: 16,
        cell_gap: 24,
        info_gap: 12,
        pct_gap: 16,
        bar_h: 12,
    },
    quote: QuoteSpec {
        lines: 4,
        pad_y: 34,
        pad_x: 38,
        radius: 30,
        button: 112,
        row_gap: 30,
        text_gap: 12,
        mark_pad_y: 12,
        mark_pad_x: 22,
        icon: 44,
    },
    ty: HomeType {
        clock: 208.0,
        clock_lh: 0.86,
        clock_line: 128.0,
        clock_line_lh: 1.0,
        weekday: 68.0,
        weekday_lh: 1.2,
        book: 82.0,
        book_lh: 1.2,
        number: 60.0,
        number_lh: 1.1,
        section: 50.0,
        section_lh: 1.2,
        date: 48.0,
        date_lh: 1.2,
        quote: 52.0,
        quote_lh: 1.45,
        lunar: 44.0,
        lunar_lh: 1.2,
        button: 44.0,
        button_lh: 1.2,
        meta: 40.0,
        meta_lh: 1.4,
        recent: 42.0,
        recent_lh: 1.3,
        percent: 48.0,
        percent_lh: 1.0,
        small: 38.0,
        small_lh: 1.2,
        chip: 34.0,
        chip_lh: 1.0,
    },
};

/// A panel held sideways. It is the tightest case (a 6-inch panel turned
/// landscape has only about 814 reference pixels of height), so every card
/// is built to fit it; the spare height of a larger panel is shared by the
/// four gaps.
pub const LANDSCAPE: HomeSpec = HomeSpec {
    top_pad: 12,
    bottom_pad: 12,
    block_gap: 12,
    quote_gap: 12,
    gap_weight: 1,
    quote_weight: 1,
    open_gap_weight: 1,
    tail_weight: 1,
    chip_pad_y: 6,
    chip_pad_x: 12,
    clock: ClockSpec {
        pad_y: 14,
        pad_x: 22,
        radius: 18,
        gap: 20,
        line_pad_y: 12,
        line_pad_x: 20,
        line_gap: 18,
        line_radius: 16,
        col_gap: 6,
        weekday_gap: 4,
        term_gap: 12,
    },
    reading: ReadingSpec {
        h: 200,
        pad: 14,
        cover_w: 128,
        cover_h: 170,
        button_col: 170,
        row_gap: 18,
        radius: 16,
        title_gap: 8,
        sub_gap: 3,
        left_gap: 2,
        pct_gap: 12,
        bar_h: 8,
        button_pad_x: 20,
        button_h: 64,
    },
    stats: StatsSpec {
        gap: 10,
        pad_y: 10,
        pad_x: 14,
        radius: 14,
        inner_gap: 4,
        col_gap: 6,
    },
    recent: RecentSpec {
        cover_w: 90,
        cover_h: 120,
        per_page: 3,
        heading_h: 52,
        heading_gap: 6,
        row_gap: 14,
        dots_gap: 8,
        cell_gap: 10,
        info_gap: 6,
        pct_gap: 6,
        bar_h: 8,
    },
    quote: QuoteSpec {
        lines: 2,
        pad_y: 12,
        pad_x: 18,
        radius: 14,
        button: 60,
        row_gap: 12,
        text_gap: 4,
        mark_pad_y: 5,
        mark_pad_x: 12,
        icon: 26,
    },
    ty: HomeType {
        clock: 92.0,
        clock_lh: 0.86,
        clock_line: 60.0,
        clock_line_lh: 1.0,
        weekday: 36.0,
        weekday_lh: 1.15,
        book: 40.0,
        book_lh: 1.15,
        number: 34.0,
        number_lh: 1.1,
        section: 30.0,
        section_lh: 1.15,
        date: 28.0,
        date_lh: 1.15,
        quote: 28.0,
        quote_lh: 1.3,
        lunar: 26.0,
        lunar_lh: 1.15,
        button: 28.0,
        button_lh: 1.15,
        meta: 24.0,
        meta_lh: 1.25,
        recent: 26.0,
        recent_lh: 1.25,
        percent: 28.0,
        percent_lh: 1.0,
        small: 24.0,
        small_lh: 1.15,
        chip: 22.0,
        chip_lh: 1.0,
    },
};

impl HomeSpec {
    /// The spec of the panel of `size`, in reference pixels, at `density`.
    pub fn for_size(size: Size, density: Density) -> &'static HomeSpec {
        if size.w > size.h {
            return &LANDSCAPE;
        }
        match ScreenProfile::for_size(size, density) {
            ScreenProfile::SmallLowDpi => &SMALL_LOW_DPI,
            ScreenProfile::SmallMidDpi => &SMALL_MID_DPI,
            ScreenProfile::CompactHiDpi => &COMPACT_HI_DPI,
            ScreenProfile::Medium7Inch => &MEDIUM_7_INCH,
            ScreenProfile::Large10Inch => &LARGE_10_INCH,
        }
    }
}

/// The columns, the cover size and the column gap of a library grid, in
/// reference pixels, solved from the width a grid page has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LibraryGrid {
    /// How many covers share one row.
    pub columns: usize,
    /// The width of a cover.
    pub cover_w: i32,
    /// The height of a cover.
    pub cover_h: i32,
    /// The horizontal gap between two covers of a row.
    pub gap: i32,
}

impl LibraryGrid {
    /// How many rows of cards one grid page shows: two rows of three columns,
    /// six books a page, on every panel this reader runs on.
    pub const ROWS: usize = 2;
}

/// The library screen's measurements for one panel.
///
/// The grid shares its row between [`columns`](Self::columns) covers: a
/// six-inch panel holds two, a 6-inch 300 DPI panel and the 7-inch one three,
/// and the 10-inch one four. The cover width is solved from the width of the
/// row and [`target_gap`](Self::target_gap), then clamped, so a wide panel
/// grows its covers instead of its gutters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LibrarySpec {
    /// How many covers one row holds in portrait.
    pub columns: usize,
    /// How many covers one row holds in landscape.
    pub landscape_columns: usize,
    /// The narrowest cover, in reference pixels.
    pub min_cover_w: i32,
    /// The widest cover in portrait.
    pub max_cover_w: i32,
    /// The widest cover in landscape.
    pub landscape_max_cover_w: i32,
    /// The gap between two columns that a full row aims for.
    pub target_gap: i32,
    /// The gap below which two columns are not pushed closer.
    pub min_gap: i32,
    /// The widest gap two columns are allowed to stand apart.
    pub max_gap: i32,
    /// The cover's width in the aspect ratio it is drawn at (`272:363`).
    pub cover_aspect_w: i32,
    /// The cover's height in the aspect ratio it is drawn at (`272:363`).
    pub cover_aspect_h: i32,
    /// The vertical gap between two rows of the grid.
    pub row_gap: i32,
    /// The gap between two grid pages' rows, so the pager keeps its air.
    pub page_gap: i32,
    /// The padding above the first row of a grid page.
    pub top_pad: i32,
    /// The padding below the last row of a grid page, before the pager.
    pub bottom_pad: i32,
    /// The space between a cover and its title.
    pub cover_info_gap: i32,
    /// The space between the title and the status line of a card.
    pub info_status_gap: i32,
    /// The height of the home header above a list.
    pub header_h: i32,
    /// The height of the home header above a grid.
    pub grid_header_h: i32,
    /// The gap below the segmented control.
    pub segment_gap: i32,
}

impl LibrarySpec {
    /// The spec of the panel of `size`, in reference pixels, at `density`.
    pub fn for_size(size: Size, density: Density) -> &'static LibrarySpec {
        match ScreenProfile::for_size(size, density) {
            ScreenProfile::SmallLowDpi => &SMALL_LOW_DPI_LIBRARY,
            ScreenProfile::SmallMidDpi => &SMALL_MID_DPI_LIBRARY,
            ScreenProfile::CompactHiDpi => &COMPACT_HI_DPI_LIBRARY,
            ScreenProfile::Medium7Inch => &MEDIUM_7_INCH_LIBRARY,
            ScreenProfile::Large10Inch => &LARGE_10_INCH_LIBRARY,
        }
    }

    /// Solves the grid for `available` reference pixels of content width.
    ///
    /// A full row aims at [`target_gap`](Self::target_gap) between its
    /// covers; the cover width is clamped, and when the clamp leaves a wider
    /// gutter the gutter stops at [`max_gap`](Self::max_gap) and the row is
    /// centred in what is left.
    pub fn grid(&self, available: i32, landscape: bool) -> LibraryGrid {
        self.grid_rows(available, landscape, i32::MAX)
    }

    /// Solves the grid so `rows` whole rows of cards fit in a grid page of
    /// `page_h` reference pixels, `info_h` of them under every cover.
    ///
    /// The page is filled, never left with a blank second row: the covers
    /// shrink along their own aspect ratio until the rows and the gaps
    /// between them fit, and never below [`min_cover_w`](Self::min_cover_w)
    /// (the narrowest a 3-column shelf keeps a whole card legible at).
    pub fn grid_page(
        &self,
        available: i32,
        landscape: bool,
        page_h: i32,
        info_h: i32,
        rows: usize,
    ) -> LibraryGrid {
        let grid = self.grid(available, landscape);
        let rows = rows.max(1) as i32;
        let budget = (page_h - (rows - 1) * self.page_gap).max(1) / rows;
        let cover_h = budget - info_h.max(0);
        if cover_h <= 0 {
            return grid;
        }
        let widest = (cover_h as f32 * self.cover_aspect_w as f32 / self.cover_aspect_h as f32)
            .floor()
            .max(0.0) as i32;
        if widest >= grid.cover_w || widest < self.min_cover_w {
            return grid;
        }
        self.grid_rows(available, landscape, widest)
    }

    /// The tallest cover that still lets `rows` rows of cards fit in a grid
    /// page of `page_h` reference pixels, `info_h` of them under the cover.
    /// Zero when the page cannot hold the rows at all.
    pub fn grid_card_h(&self, page_h: i32, info_h: i32, rows: usize) -> i32 {
        let rows = rows.max(1) as i32;
        let budget = (page_h - (rows - 1) * self.page_gap).max(1) / rows;
        (budget - info_h.max(0)).max(0)
    }

    fn grid_rows(&self, available: i32, landscape: bool, max_cover_w: i32) -> LibraryGrid {
        let columns = if landscape {
            self.landscape_columns
        } else {
            self.columns
        }
        .max(1);
        let available = available.max(1);
        let cols = columns as i32;
        let spec_max = if landscape {
            self.landscape_max_cover_w
        } else {
            self.max_cover_w
        };
        let max_cover_w = max_cover_w.min(spec_max);
        let widest = (available - (cols - 1) * self.min_gap) / cols;
        let fill = (available - (cols - 1) * self.target_gap) / cols;
        let cover_w = fill.clamp(self.min_cover_w, max_cover_w).min(widest.max(1));
        let cover_h = (cover_w as f32 * self.cover_aspect_h as f32 / self.cover_aspect_w as f32)
            .round() as i32;
        let gap = if columns > 1 {
            ((available - cols * cover_w) / (cols - 1)).clamp(self.min_gap, self.max_gap)
        } else {
            0
        };
        LibraryGrid {
            columns,
            cover_w,
            cover_h,
            gap,
        }
    }
}

/// A 6-inch low-DPI panel: Kindle 10, Basic 2/3.
///
/// Three columns that keep two rows on one grid page, showing six books at a
/// time (matching the 6-inch high-DPI 3 x 2 grid).
const SMALL_LOW_DPI_LIBRARY: LibrarySpec = LibrarySpec {
    columns: 3,
    landscape_columns: 4,
    min_cover_w: 150,
    // Two rows have to share the page with the header, the pager and the
    // navigation bar. 196 keeps the cover's 272:363 height around 262 px, so
    // two rows of three covers plus their titles fit cleanly.
    max_cover_w: 196,
    landscape_max_cover_w: 280,
    target_gap: 24,
    min_gap: 16,
    max_gap: 64,
    cover_aspect_w: 272,
    cover_aspect_h: 363,
    row_gap: 24,
    page_gap: 20,
    top_pad: 12,
    bottom_pad: 16,
    cover_info_gap: 12,
    info_status_gap: 8,
    header_h: 104,
    grid_header_h: 96,
    segment_gap: 24,
};

/// A 6-inch mid-DPI panel: Paperwhite 1/2.
///
/// Three columns and two rows (six books per page), matching the 6-inch
/// high-DPI grid.
const SMALL_MID_DPI_LIBRARY: LibrarySpec = LibrarySpec {
    columns: 3,
    landscape_columns: 4,
    min_cover_w: 150,
    // Two rows on the 758 x 1024 page. A 200 px cover is 267 px high, which
    // leaves the six covers, their titles and the pager their air.
    max_cover_w: 200,
    landscape_max_cover_w: 280,
    target_gap: 24,
    min_gap: 16,
    max_gap: 64,
    cover_aspect_w: 272,
    cover_aspect_h: 363,
    row_gap: 24,
    page_gap: 20,
    top_pad: 12,
    bottom_pad: 16,
    cover_info_gap: 12,
    info_status_gap: 8,
    header_h: 112,
    grid_header_h: 104,
    segment_gap: 24,
};

/// A 6-inch high-DPI panel: Paperwhite 3/4, Voyage, Oasis 1.
///
/// Three columns that keep two rows on one grid page. The covers are clamped
/// so the row leaves the pager its air, and the gutter stays narrow instead
/// of the 167 px one a fixed 188 px card used to leave.
const COMPACT_HI_DPI_LIBRARY: LibrarySpec = LibrarySpec {
    columns: 3,
    landscape_columns: 4,
    min_cover_w: 150,
    max_cover_w: 190,
    landscape_max_cover_w: 280,
    target_gap: 24,
    min_gap: 16,
    max_gap: 60,
    cover_aspect_w: 272,
    cover_aspect_h: 363,
    row_gap: 32,
    page_gap: 40,
    top_pad: 24,
    bottom_pad: 24,
    cover_info_gap: 16,
    info_status_gap: 10,
    header_h: 112,
    grid_header_h: 104,
    segment_gap: 24,
};

/// A 6.8 to 7-inch flagship panel: Paperwhite 5/6, Oasis 2/3.
///
/// The reference look: three covers a row, two rows a page, wide gutters.
const MEDIUM_7_INCH_LIBRARY: LibrarySpec = LibrarySpec {
    columns: 3,
    landscape_columns: 4,
    min_cover_w: 200,
    max_cover_w: 280,
    landscape_max_cover_w: 300,
    target_gap: 24,
    min_gap: 24,
    max_gap: 140,
    cover_aspect_w: 272,
    cover_aspect_h: 363,
    row_gap: 32,
    page_gap: 40,
    top_pad: 24,
    bottom_pad: 24,
    cover_info_gap: 16,
    info_status_gap: 10,
    header_h: 112,
    grid_header_h: 104,
    segment_gap: 24,
};

/// A 10-inch panel: Scribe.
const LARGE_10_INCH_LIBRARY: LibrarySpec = LibrarySpec {
    columns: 4,
    landscape_columns: 6,
    min_cover_w: 260,
    max_cover_w: 400,
    landscape_max_cover_w: 400,
    target_gap: 24,
    min_gap: 16,
    max_gap: 120,
    cover_aspect_w: 272,
    cover_aspect_h: 363,
    row_gap: 40,
    page_gap: 40,
    top_pad: 32,
    bottom_pad: 32,
    cover_info_gap: 16,
    info_status_gap: 10,
    header_h: 120,
    grid_header_h: 112,
    segment_gap: 28,
};

/// The "mine" screen's measurements for one panel.
///
/// The five panels grow their statistics tiles, their rows and the gaps
/// between their sections together. On the 10-inch panel the list of entries
/// takes the height that is left, so the foot of the page does not collect
/// the spare height in one white band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MineSpec {
    /// The height of the page header.
    pub header_h: i32,
    /// The padding above and below the body.
    pub body_pad: i32,
    /// The gap between two sections of the body.
    pub section_gap: i32,
    /// How the spare height is shared by the section gaps; zero keeps them
    /// fixed.
    pub section_weight: u16,
    /// The height of a statistics tile.
    pub tile_h: i32,
    /// The padding inside a statistics tile, above and below.
    pub tile_pad: i32,
    /// The gap between two tiles of a row.
    pub tile_gap: i32,
    /// The gap between the two rows of tiles.
    pub tile_row_gap: i32,
    /// How many statistics tiles share one row: four on the 10-inch panel,
    /// two columns of two elsewhere.
    pub stats_columns: usize,
    /// The padding above and below the streak row.
    pub streak_pad: i32,
    /// The height of the account card's button.
    pub account_btn_h: i32,
    /// The height of the account card itself.
    pub account_h: i32,
    /// The least height of an entry row on the 10-inch panel.
    pub entry_row_h: i32,
    /// The padding inside the card that holds the entries.
    pub entry_pad: i32,
    /// The gap between two compact entry cells.
    pub entry_gap: i32,
    /// The gap above the two buttons at the foot.
    pub foot_gap: i32,
    /// Whether the entry rows grow to fill the body (10-inch panel).
    pub fill_entries: bool,
}

impl MineSpec {
    /// The spec of the panel of `size`, in reference pixels, at `density`.
    pub fn for_size(size: Size, density: Density) -> &'static MineSpec {
        match ScreenProfile::for_size(size, density) {
            ScreenProfile::SmallLowDpi => &SMALL_LOW_DPI_MINE,
            ScreenProfile::SmallMidDpi => &SMALL_MID_DPI_MINE,
            ScreenProfile::CompactHiDpi => &COMPACT_HI_DPI_MINE,
            ScreenProfile::Medium7Inch => &MEDIUM_7_INCH_MINE,
            ScreenProfile::Large10Inch => &LARGE_10_INCH_MINE,
        }
    }
}

/// A 6-inch low-DPI panel: Kindle 10. A shorter header keeps the chrome out
/// of the way, and the tiles stay large enough to read.
const SMALL_LOW_DPI_MINE: MineSpec = MineSpec {
    header_h: 88,
    body_pad: 8,
    section_gap: 8,
    section_weight: 0,
    tile_h: 124,
    tile_pad: 8,
    tile_gap: 12,
    tile_row_gap: 12,
    stats_columns: 2,
    streak_pad: 14,
    account_btn_h: 72,
    account_h: 128,
    entry_row_h: 106,
    entry_pad: 8,
    entry_gap: 12,
    foot_gap: 16,
    fill_entries: false,
};

/// A 6-inch mid-DPI panel: Paperwhite 1/2.
const SMALL_MID_DPI_MINE: MineSpec = MineSpec {
    header_h: 96,
    body_pad: 8,
    section_gap: 10,
    section_weight: 0,
    tile_h: 128,
    tile_pad: 10,
    tile_gap: 14,
    tile_row_gap: 14,
    stats_columns: 2,
    streak_pad: 16,
    account_btn_h: 76,
    account_h: 132,
    entry_row_h: 106,
    entry_pad: 8,
    entry_gap: 12,
    foot_gap: 16,
    fill_entries: false,
};

/// A 6-inch high-DPI panel: Paperwhite 3/4. The tile heights and section
/// gaps the 600 x 800 rhythm squeezed are restored, without dropping the
/// entries below a full touch target.
const COMPACT_HI_DPI_MINE: MineSpec = MineSpec {
    header_h: 112,
    body_pad: 8,
    section_gap: 10,
    section_weight: 0,
    tile_h: 136,
    tile_pad: 12,
    tile_gap: 16,
    tile_row_gap: 16,
    stats_columns: 2,
    streak_pad: 12,
    account_btn_h: 80,
    account_h: 120,
    entry_row_h: 106,
    entry_pad: 8,
    entry_gap: 12,
    foot_gap: 20,
    fill_entries: false,
};

/// A 6.8 to 7-inch flagship panel: Paperwhite 5/6, Oasis 2/3.
const MEDIUM_7_INCH_MINE: MineSpec = MineSpec {
    header_h: 112,
    body_pad: 28,
    section_gap: 28,
    section_weight: 0,
    tile_h: 156,
    tile_pad: 20,
    tile_gap: 20,
    tile_row_gap: 20,
    stats_columns: 2,
    streak_pad: 18,
    account_btn_h: 80,
    account_h: 136,
    entry_row_h: 106,
    entry_pad: 8,
    entry_gap: 12,
    foot_gap: 24,
    fill_entries: false,
};

/// A 10-inch panel: Scribe. Four statistics in a row, full-width entries,
/// taller tiles and rows, and a list that takes the height that is left so
/// the space above the foot stays a margin instead of a white band.
const LARGE_10_INCH_MINE: MineSpec = MineSpec {
    header_h: 120,
    body_pad: 32,
    section_gap: 36,
    section_weight: 1,
    tile_h: 208,
    tile_pad: 28,
    tile_gap: 26,
    tile_row_gap: 26,
    stats_columns: 4,
    streak_pad: 24,
    account_btn_h: 88,
    account_h: 152,
    entry_row_h: 152,
    entry_pad: 12,
    entry_gap: 16,
    foot_gap: 24,
    fill_entries: true,
};

/// The reader's typeset sheet's measurements for one panel.
///
/// The sheet is drawn in reference pixels, so the six-inch panels share one
/// layout whatever their native width: the tight rows of a narrow page, one
/// line of the sample above them and the same three font cards. The bigger
/// panels get roomier rows, a longer sample, and the 10-inch sheet caps its
/// content width so the chips do not stretch across the whole panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypesetSpec {
    /// The padding on the left and right of the sheet, at each side.
    pub sheet_pad_x: i32,
    /// The widest content column; zero means the whole sheet width.
    pub max_content_w: i32,
    /// Whether the rows use the tight arrangement of a narrow panel.
    pub compact: bool,
    /// Whether the live preview is drawn above the sheet.
    pub preview: bool,
    /// How many lines of the sample the preview holds.
    pub preview_lines: usize,
    /// How many font cards one page of a font strip holds.
    pub fonts_per_page: usize,
    /// The height of a control row.
    pub row_h: i32,
    /// The height of a font card.
    pub font_card_h: i32,
    /// The height of the heading above a strip of font cards.
    pub font_header_h: i32,
    /// The gap between two rows of the sheet.
    pub row_gap: i32,
    /// The height of the title bar above the preview.
    pub top_bar_h: i32,
    /// The height of a button in the sheet header.
    pub header_button_h: i32,
    /// The padding above the sheet's content.
    pub top_pad: i32,
    /// The padding below the sheet's content.
    pub bottom_pad: i32,
}

impl TypesetSpec {
    /// The spec of the panel of `size`, in reference pixels, at `density`.
    pub fn for_size(size: Size, density: Density) -> &'static TypesetSpec {
        match ScreenProfile::for_size(size, density) {
            ScreenProfile::SmallLowDpi => &SMALL_LOW_DPI_TYPESET,
            ScreenProfile::SmallMidDpi => &SMALL_MID_DPI_TYPESET,
            ScreenProfile::CompactHiDpi => &COMPACT_HI_DPI_TYPESET,
            ScreenProfile::Medium7Inch => &MEDIUM_7_INCH_TYPESET,
            ScreenProfile::Large10Inch => &LARGE_10_INCH_TYPESET,
        }
    }
}

/// A 6-inch low-DPI panel: a tighter sheet padding (56 px) buys width for the
/// labels, and the cards grow from 84 to 96 px so the sample line clears the
/// border without pushing the preview off the page.
const SMALL_LOW_DPI_TYPESET: TypesetSpec = TypesetSpec {
    sheet_pad_x: 56,
    max_content_w: 0,
    compact: false,
    preview: true,
    preview_lines: 1,
    fonts_per_page: 3,
    row_h: 68,
    font_card_h: 96,
    font_header_h: 34,
    row_gap: 8,
    top_bar_h: 96,
    header_button_h: 68,
    top_pad: 12,
    bottom_pad: 16,
};

/// A 6-inch mid-DPI panel: Paperwhite 1/2. The cards grow from 88 to 100 px,
/// and the sheet padding narrows to 60 px to keep the pairs on one line.
const SMALL_MID_DPI_TYPESET: TypesetSpec = TypesetSpec {
    sheet_pad_x: 60,
    max_content_w: 0,
    compact: false,
    preview: true,
    preview_lines: 1,
    fonts_per_page: 3,
    row_h: 70,
    font_card_h: 100,
    font_header_h: 36,
    row_gap: 10,
    top_bar_h: 96,
    header_button_h: 70,
    top_pad: 14,
    bottom_pad: 18,
};

/// A 6-inch high-DPI panel: Paperwhite 3/4, the sheet's reference.
///
/// The font cards gain the 12 px their second sample line needed: at 92 px
/// the sample's baseline sat on the card's bottom border. The sheet padding
/// narrows to 40 px so the side labels and the verbose locales (pl) keep
/// their pairs on one line; without it the longer rows pushed the preview
/// out of the panel.
const COMPACT_HI_DPI_TYPESET: TypesetSpec = TypesetSpec {
    sheet_pad_x: 40,
    max_content_w: 0,
    compact: false,
    preview: true,
    preview_lines: 1,
    fonts_per_page: 3,
    row_h: 72,
    font_card_h: 104,
    font_header_h: 38,
    row_gap: 12,
    top_bar_h: 96,
    header_button_h: 72,
    top_pad: 16,
    bottom_pad: 20,
};

/// A 6.8 to 7-inch flagship panel.
const MEDIUM_7_INCH_TYPESET: TypesetSpec = TypesetSpec {
    sheet_pad_x: 88,
    max_content_w: 0,
    compact: false,
    preview: true,
    preview_lines: 3,
    fonts_per_page: 3,
    row_h: 76,
    font_card_h: 108,
    font_header_h: 40,
    row_gap: 14,
    top_bar_h: 96,
    header_button_h: 76,
    top_pad: 18,
    bottom_pad: 24,
};

/// A 10-inch panel: the content is capped and centred so a row does not
/// stretch a chip across 168 mm of panel.
const LARGE_10_INCH_TYPESET: TypesetSpec = TypesetSpec {
    sheet_pad_x: 96,
    max_content_w: 1400,
    compact: false,
    preview: true,
    preview_lines: 3,
    fonts_per_page: 3,
    row_h: 84,
    font_card_h: 124,
    font_header_h: 44,
    row_gap: 16,
    top_bar_h: 104,
    header_button_h: 80,
    top_pad: 20,
    bottom_pad: 28,
};

/// The settings screen's measurements for one panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsSpec {
    /// The height of the page header.
    pub header_h: i32,
    /// The height of the pager row above the footer.
    pub pager_h: i32,
    /// The gap between the exit buttons and the pager.
    pub page_gap: i32,
    /// The padding above the page content.
    pub content_top: i32,
    /// The padding below the page content.
    pub content_bottom: i32,
    /// The gap between two cards of a section.
    pub card_gap: i32,
    /// The gap below a section.
    pub section_gap: i32,
    /// The height of the frontlight card.
    pub light_card_h: i32,
    /// The height of a chip that offers a choice.
    pub chip_h: i32,
    /// The narrowest chip that offers a choice.
    pub chip_min_w: i32,
    /// The width of a stepper's button.
    pub step_w: i32,
    /// The height of a stepper's button.
    pub step_h: i32,
}

impl SettingsSpec {
    /// The spec of the panel of `size`, in reference pixels, at `density`.
    pub fn for_size(size: Size, density: Density) -> &'static SettingsSpec {
        match ScreenProfile::for_size(size, density) {
            ScreenProfile::SmallLowDpi => &SMALL_LOW_DPI_SETTINGS,
            ScreenProfile::SmallMidDpi => &SMALL_MID_DPI_SETTINGS,
            ScreenProfile::CompactHiDpi => &COMPACT_HI_DPI_SETTINGS,
            ScreenProfile::Medium7Inch => &MEDIUM_7_INCH_SETTINGS,
            ScreenProfile::Large10Inch => &LARGE_10_INCH_SETTINGS,
        }
    }
}

/// A 6-inch low-DPI panel: Kindle 10. The header and the pager shrink to
/// give the content more of the page, and every control keeps a target of at
/// least 64 reference pixels on both axes, so the 167 DPI panel never falls
/// under the smallest finger-sized button.
const SMALL_LOW_DPI_SETTINGS: SettingsSpec = SettingsSpec {
    header_h: 96,
    pager_h: 88,
    page_gap: 20,
    content_top: 20,
    content_bottom: 24,
    card_gap: 10,
    section_gap: 24,
    light_card_h: 165,
    chip_h: 72,
    chip_min_w: 64,
    step_w: 72,
    step_h: 72,
};

/// A 6-inch mid-DPI panel: Paperwhite 1/2.
const SMALL_MID_DPI_SETTINGS: SettingsSpec = SettingsSpec {
    header_h: 104,
    pager_h: 96,
    page_gap: 22,
    content_top: 22,
    content_bottom: 26,
    card_gap: 12,
    section_gap: 26,
    light_card_h: 171,
    chip_h: 72,
    chip_min_w: 64,
    step_w: 72,
    step_h: 72,
};

/// A 6-inch high-DPI panel: Paperwhite 3/4, the settings screen's reference.
const COMPACT_HI_DPI_SETTINGS: SettingsSpec = SettingsSpec {
    header_h: 112,
    pager_h: 104,
    page_gap: 24,
    content_top: 24,
    content_bottom: 28,
    card_gap: 12,
    section_gap: 28,
    light_card_h: 171,
    chip_h: 72,
    chip_min_w: 64,
    step_w: 72,
    step_h: 72,
};

/// A 6.8 to 7-inch flagship panel: Paperwhite 5/6, Oasis 2/3.
const MEDIUM_7_INCH_SETTINGS: SettingsSpec = SettingsSpec {
    header_h: 112,
    pager_h: 104,
    page_gap: 24,
    content_top: 24,
    content_bottom: 28,
    card_gap: 12,
    section_gap: 28,
    light_card_h: 171,
    chip_h: 72,
    chip_min_w: 64,
    step_w: 72,
    step_h: 72,
};

/// A 10-inch panel: Scribe.
const LARGE_10_INCH_SETTINGS: SettingsSpec = SettingsSpec {
    header_h: 120,
    pager_h: 112,
    page_gap: 28,
    content_top: 28,
    content_bottom: 32,
    card_gap: 16,
    section_gap: 32,
    light_card_h: 192,
    chip_h: 80,
    chip_min_w: 72,
    step_w: 84,
    step_h: 84,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(w: i32, h: i32, dpi: u16) -> &'static HomeSpec {
        let density = Density::new(dpi).unwrap();
        HomeSpec::for_size(Size::new(w, h), density)
    }

    #[test]
    fn every_panel_gets_its_own_table() {
        assert_eq!(spec(600, 800, 167), &SMALL_LOW_DPI);
        assert_eq!(spec(758, 1024, 212), &SMALL_MID_DPI);
        assert_eq!(spec(1072, 1448, 300), &COMPACT_HI_DPI);
        assert_eq!(spec(1264, 1680, 300), &MEDIUM_7_INCH);
        assert_eq!(spec(1860, 2480, 300), &LARGE_10_INCH);
        assert_eq!(spec(1680, 1264, 300), &LANDSCAPE);
        assert_eq!(spec(1024, 758, 212), &LANDSCAPE);
    }

    #[test]
    fn bigger_panels_get_bigger_cards() {
        let six = spec(1072, 1448, 300);
        let seven = spec(1264, 1680, 300);
        let ten = spec(1860, 2480, 300);
        assert!(six.reading.h < seven.reading.h);
        assert!(seven.reading.h < ten.reading.h);
        assert!(six.recent.cover_h < ten.recent.cover_h);
        assert_eq!(ten.recent.per_page, 4);
    }

    #[test]
    fn the_six_inch_table_is_not_the_compressed_one() {
        // The old `PanelLayout::Compact` rhythm: 288 px cards, 16 px gaps.
        let six = spec(1072, 1448, 300);
        assert!(six.reading.h >= 300, "the card is {}", six.reading.h);
        assert!(six.block_gap >= 20, "the gap is {}", six.block_gap);
        assert!(six.recent.cover_h >= 160);
        assert!(six.quote.lines >= 3);
        assert!(six.ty.clock >= 120.0);
    }

    fn library(w: i32, h: i32, dpi: u16) -> &'static LibrarySpec {
        LibrarySpec::for_size(Size::new(w, h), Density::new(dpi).unwrap())
    }

    fn mine(w: i32, h: i32, dpi: u16) -> &'static MineSpec {
        MineSpec::for_size(Size::new(w, h), Density::new(dpi).unwrap())
    }

    fn typeset(w: i32, h: i32, dpi: u16) -> &'static TypesetSpec {
        TypesetSpec::for_size(Size::new(w, h), Density::new(dpi).unwrap())
    }

    fn settings(w: i32, h: i32, dpi: u16) -> &'static SettingsSpec {
        SettingsSpec::for_size(Size::new(w, h), Density::new(dpi).unwrap())
    }

    #[test]
    fn every_screen_gets_a_table_per_panel() {
        let panels = [
            (600, 800, 167),
            (758, 1024, 212),
            (1072, 1448, 300),
            (1264, 1680, 300),
            (1860, 2480, 300),
        ];
        let expected = [3usize, 3, 3, 3, 4];
        for (i, &(w, h, dpi)) in panels.iter().enumerate() {
            assert_eq!(library(w, h, dpi).columns, expected[i], "{w}x{h}");
            assert_eq!(
                mine(w, h, dpi).stats_columns,
                if expected[i] == 4 { 4 } else { 2 },
                "{w}x{h}"
            );
            assert!(typeset(w, h, dpi).preview, "{w}x{h}: no preview");
            let set = settings(w, h, dpi);
            assert!(set.chip_min_w >= 64 && set.step_w >= 64, "{w}x{h}");
        }
    }

    #[test]
    fn the_library_grid_fills_its_row_without_a_ditch() {
        // One row's content width per panel: the panel minus the 6 mm margins
        // the library uses at the sides (88 reference pixels each). The two
        // narrow panels cap their cover width so two rows fit the page; the
        // spare width goes into a centred gutter of at most 64 reference
        // pixels, not the old 167 px ditch.
        let cases = [
            (600, 800, 167, 902, 64),
            (758, 1024, 212, 896, 64),
            (1072, 1448, 300, 896, 60),
            (1264, 1680, 300, 1088, 140),
            (1860, 2480, 300, 1684, 120),
        ];
        for (w, h, dpi, available, max_gap) in cases {
            let spec = library(w, h, dpi);
            let grid = spec.grid(available, false);
            let row = grid.columns as i32 * grid.cover_w + (grid.columns as i32 - 1) * grid.gap;
            assert!(
                row <= available,
                "{w}x{h}: the row is {row} wide in {available}"
            );
            assert!(
                grid.gap <= max_gap,
                "{w}x{h}: the gutter is {} (max {max_gap})",
                grid.gap
            );
            assert!(grid.cover_w >= spec.min_cover_w, "{w}x{h}: narrow cover");
            assert!(grid.cover_h > grid.cover_w, "{w}x{h}: flat cover");
        }
        // The Paperwhite 3 and 4 keep two rows on the grid page: the covers
        // may not grow past what two of them plus the pager allow.
        let six = library(1072, 1448, 300);
        let grid = six.grid(896, false);
        assert!(grid.cover_h + 113 <= 373, "the cover is {}", grid.cover_h);
        // Held sideways the six-inch page takes four columns.
        assert_eq!(six.grid(1272, true).columns, 4);
        // The 10-inch page takes six columns sideways.
        assert_eq!(library(1860, 2480, 300).grid(2304, true).columns, 6);
    }

    #[test]
    fn the_grid_page_fits_two_rows_whatever_the_chrome_costs() {
        // FIX-KO2-CLOUD-QR-001 (#3): the covers are solved from the height a
        // grid page has, so a narrower page shrinks them instead of leaving
        // the second row blank.
        let spec = library(1264, 1680, 300);
        let info = 113;
        let wide = spec.grid(1088, false);
        assert_eq!(wide.columns, 3);
        // A page taller than two rows changes nothing.
        let roomy = spec.grid_page(1088, false, 2400, info, LibraryGrid::ROWS);
        assert_eq!(roomy, wide);
        // A page that only holds one row at the spec's cover shrinks them.
        let tight = spec.grid_page(1088, false, 968, info, LibraryGrid::ROWS);
        assert!(tight.cover_w < wide.cover_w, "{tight:?} vs {wide:?}");
        assert!(tight.cover_w >= spec.min_cover_w, "{tight:?}");
        let rows = LibraryGrid::ROWS as i32;
        let row = tight.cover_h + info;
        assert!(
            rows * row + (rows - 1) * spec.page_gap <= 968,
            "{tight:?} does not fit two rows in 968"
        );
        assert!(tight.cover_h > tight.cover_w, "the cover stays upright");
        let width = tight.columns as i32 * tight.cover_w + (tight.columns as i32 - 1) * tight.gap;
        assert!(width <= 1088, "{tight:?} is wider than the page");
        // A page too short for the narrowest cover keeps the spec: the fit
        // gives up rather than draw an unreadable card.
        let hopeless = spec.grid_page(1088, false, 400, info, LibraryGrid::ROWS);
        assert_eq!(hopeless, wide);
        // The three-column panels keep the two rows the shelf is designed
        // for; the 10-inch page keeps four columns and two rows.
        for (w, h, dpi, columns) in [
            (600, 800, 167, 3),
            (758, 1024, 212, 3),
            (1072, 1448, 300, 3),
            (1264, 1680, 300, 3),
            (1860, 2480, 300, 4),
        ] {
            assert_eq!(library(w, h, dpi).columns, columns, "{w}x{h}");
        }
    }

    #[test]
    fn the_mine_page_grows_with_the_panel() {
        let kindle = mine(600, 800, 167);
        let six = mine(1072, 1448, 300);
        let seven = mine(1264, 1680, 300);
        let ten = mine(1860, 2480, 300);
        // The 600 x 800 header shrinks to give the content more of the page;
        // the 6-inch 300 DPI one restores the compressed tiles and gaps.
        assert!(kindle.header_h < six.header_h);
        assert!(kindle.tile_h < six.tile_h);
        assert!(six.tile_h < seven.tile_h);
        assert!(seven.tile_h < ten.tile_h);
        // The 10-inch panel holds four statistics in a row and lets the
        // entry list take the height that is left.
        assert_eq!(ten.stats_columns, 4);
        assert!(ten.fill_entries);
        assert!(ten.entry_row_h > six.entry_row_h);
        // Every statistics tile leaves room for its goal bar.
        for spec in [kindle, six, seven, ten] {
            assert!(
                spec.tile_h - 2 * spec.tile_pad >= 107,
                "the goal bar is squeezed: {spec:?}"
            );
        }
    }

    #[test]
    fn the_settings_controls_keep_their_touch_targets() {
        let panels = [
            (600, 800, 167),
            (758, 1024, 212),
            (1072, 1448, 300),
            (1264, 1680, 300),
            (1860, 2480, 300),
        ];
        for (w, h, dpi) in panels {
            let spec = settings(w, h, dpi);
            assert!(
                spec.chip_h >= 64 && spec.chip_min_w >= 64,
                "{w}x{h}: a chip is {}x{} reference pixels",
                spec.chip_min_w,
                spec.chip_h
            );
            assert!(
                spec.step_w >= 64 && spec.step_h >= 64,
                "{w}x{h}: a stepper button is {}x{}",
                spec.step_w,
                spec.step_h
            );
        }
        // The low-DPI panel gives the content more of the page.
        assert!(settings(600, 800, 167).header_h < settings(1072, 1448, 300).header_h);
        assert!(settings(600, 800, 167).pager_h < settings(1072, 1448, 300).pager_h);
    }

    #[test]
    fn the_typeset_sheet_follows_the_panel_family() {
        let panels = [
            (600, 800, 167),
            (758, 1024, 212),
            (1072, 1448, 300),
            (1264, 1680, 300),
            (1860, 2480, 300),
        ];
        for (w, h, dpi) in panels {
            let spec = typeset(w, h, dpi);
            // The app paginates the font strip by the shared constant, so
            // every sheet holds the same number of cards.
            assert_eq!(spec.fonts_per_page, 3, "{w}x{h}");
            assert!(spec.preview, "{w}x{h}: no live preview");
            assert!(spec.preview_lines >= 1, "{w}x{h}");
            assert!(spec.row_h >= 64, "{w}x{h}: short row");
        }
        // The six-inch sheet keeps one line of the sample above the rows;
        // the bigger panels have room for more.
        assert_eq!(typeset(1072, 1448, 300).preview_lines, 1);
        assert_eq!(typeset(600, 800, 167).preview_lines, 1);
        assert!(typeset(1264, 1680, 300).preview_lines > 1);
        // The 10-inch sheet caps its width and centres the content.
        let large = typeset(1860, 2480, 300);
        assert!(large.max_content_w > 0);
        assert!(large.row_h > typeset(1072, 1448, 300).row_h);
    }

    /// The font cards hold the name and the sample line with their padding.
    /// The old 84/88/92 px cards cut the sample's baseline on the border.
    #[test]
    fn the_font_cards_leave_room_for_the_sample_line() {
        let panels = [
            (600, 800, 167),
            (758, 1024, 212),
            (1072, 1448, 300),
            (1264, 1680, 300),
            (1860, 2480, 300),
        ];
        for (w, h, dpi) in panels {
            let spec = typeset(w, h, dpi);
            assert!(
                spec.font_card_h >= 96,
                "{w}x{h}: a font card is only {} px high",
                spec.font_card_h
            );
        }
        assert!(typeset(1072, 1448, 300).font_card_h >= 104);
        assert!(typeset(1860, 2480, 300).font_card_h > typeset(1264, 1680, 300).font_card_h);
    }
}
