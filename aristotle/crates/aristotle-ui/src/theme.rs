// SPDX-License-Identifier: AGPL-3.0-or-later
//! Design tokens: grays, spacing and the type scale.
//!
//! E-ink shows 16 gray levels and light grays fade under the frontlight, so
//! the palette is deliberately short. Hierarchy comes from size, weight and
//! space first and from gray second, and no text is lighter than `INK_3`.
//! Every gray is one of the panel's 16 levels (a multiple of 17), so what
//! the preview shows is what GL16 reproduces, without dithering.
//!
//! Night mode inverts the final pixels (`Ui::set_night`), so the night
//! palette is the day palette mirrored: `INK` 0x00 becomes 0xff (white
//! text), `INK_2` 0x44 becomes 0xbb, `INK_3` 0x66 becomes 0x99, `RULE` 0xaa
//! becomes 0x55 and `TONE` 0xdd becomes 0x22. Black-and-white chrome stays
//! black and white, so it keeps qualifying for DU.

use crate::geom::{mm, pt};
use crate::text::{FamilyId, TextStyle};

pub const INK: u8 = 0x00;
/// Secondary text: authors, metadata.
pub const INK_2: u8 = 0x44;
/// Tertiary text: captions, page numbers. The lightest text allowed.
pub const INK_3: u8 = 0x66;
/// The label under a number and the value on the right of a row: the
/// prototype's #333333, one step below `INK_2`.
pub const INK_MID: u8 = 0x33;
/// Hairlines and inactive tracks.
pub const RULE: u8 = 0xaa;
/// Quiet fills: inactive chips, card tones.
pub const TONE: u8 = 0xdd;
/// Chrome that cannot be used, as the prototype's #888888. Lighter than
/// `INK_3`, and never used for text.
pub const DISABLED: u8 = 0x88;
/// Cards and panels: the prototype's #F2F2F2, rounded to the nearest of
/// the panel's 16 levels (gray-14).
pub const CARD: u8 = 0xee;
/// The home screen's name for [`CARD`].
pub const CARD_BG: u8 = CARD;
pub const PAPER: u8 = 0xff;

/// Side margin of UI screens, 6 mm.
pub fn margin() -> i32 {
    mm(6.0)
}

/// Side margin of the home screen, 7.45 mm: the prototype's 88 px at
/// 300 DPI. The other screens keep the narrower 6 mm.
pub fn home_margin() -> i32 {
    mm(7.45)
}

/// The spacing scale: multiples of an 8 px unit (0.68 mm at 300 DPI).
/// Every gap and padding in the screens comes from here.
pub struct Space;

impl Space {
    pub const XS: i32 = 8;
    pub const S: i32 = 16;
    pub const M: i32 = 24;
    pub const L: i32 = 32;
    pub const XL: i32 = 48;
    pub const XXL: i32 = 64;
}

/// The UI type scale, in points so it reads the same on any density.
/// Roughly a 1.15 ratio between neighbours, with a jump to the display
/// size for the one title per screen.
pub struct Type;

impl Type {
    /// The screen title ("Biblioteka", "Ustawienia").
    pub const DISPLAY: f32 = 15.0;
    /// The book to continue, the folder title.
    pub const HEADLINE: f32 = 12.0;
    pub const TITLE: f32 = 11.0;
    /// A list item's main line.
    pub const ITEM: f32 = 9.5;
    /// Body text of the chrome: tabs, labels, buttons.
    pub const UI: f32 = 8.5;
    /// Secondary lines: authors, values, hints.
    pub const SMALL: f32 = 7.5;

    /// The sizes of `docs/design/README.md`, in points. At 300 DPI one point
    /// is 4.167 px, so these are that document's px sizes: the smallest
    /// UI text is `FONT_XS` (32 px), the page title `FONT_LG` (56 px).
    pub const FONT_XS: f32 = 7.68;
    /// 36 px: a list item's main line.
    pub const FONT_SM: f32 = 8.64;
    /// 40 px: the body of the chrome and a section heading.
    pub const FONT_BASE: f32 = 9.6;
    /// 48 px: the number that leads a figure.
    pub const FONT_MD: f32 = 11.52;
    /// 56 px: the title of the page.
    pub const FONT_LG: f32 = 13.44;
    /// 34 px: the text of a link and of a button.
    pub const FONT_LINK: f32 = 8.16;
}

/// Icon sizes in pixels. 48 is the standard (see `icons`); 36 for the
/// status line and inline marks.
pub struct IconSize;

impl IconSize {
    pub const SMALL: i32 = 36;
    pub const STANDARD: i32 = 48;
    pub const LARGE: i32 = 60;
}

/// Text styles for the UI chrome, all in the UI family (Literata).
#[derive(Clone)]
pub struct Styles {
    pub family: FamilyId,
    pub density: crate::geom::Density,
}

impl Styles {
    pub fn new(family: FamilyId) -> Self {
        Self {
            family,
            density: crate::geom::Density::default(),
        }
    }

    pub fn with_density(mut self, density: crate::geom::Density) -> Self {
        self.density = density;
        self
    }

    fn style(&self, points: f32) -> TextStyle {
        TextStyle::new(self.family, pt(points))
            .at_density(self.density)
            .line_height(1.3)
    }

    pub fn display(&self) -> TextStyle {
        self.style(Type::DISPLAY).bold().line_height(1.15)
    }

    pub fn headline(&self) -> TextStyle {
        self.style(Type::HEADLINE).bold().line_height(1.15)
    }

    pub fn title(&self) -> TextStyle {
        self.style(Type::TITLE).bold().line_height(1.2)
    }

    pub fn item(&self) -> TextStyle {
        self.style(Type::ITEM).bold().line_height(1.15)
    }

    /// A list item's main line without the emphasis, for the rows of a
    /// menu where only the one that does something irreversible is bold.
    pub fn item_regular(&self) -> TextStyle {
        self.style(Type::ITEM).line_height(1.15)
    }

    pub fn ui(&self) -> TextStyle {
        self.style(Type::UI)
    }

    pub fn ui_bold(&self) -> TextStyle {
        self.style(Type::UI).bold()
    }

    pub fn small(&self) -> TextStyle {
        self.style(Type::SMALL).gray(INK_2)
    }

    /// Small capitals with a little tracking, for section labels.
    pub fn caps(&self) -> TextStyle {
        self.style(Type::SMALL)
            .small_caps()
            .tracking(pt(Type::SMALL) * 0.08)
            .gray(INK_3)
    }

    /// 32 px: the smallest UI text (`docs/design/README.md`, `font-xs`).
    pub fn font_xs(&self) -> TextStyle {
        self.style(Type::FONT_XS)
    }

    /// 36 px: a list item's main line (`font-sm`).
    pub fn font_sm(&self) -> TextStyle {
        self.style(Type::FONT_SM)
    }

    /// 40 px: the body of the chrome and a section heading (`font-base`).
    pub fn font_base(&self) -> TextStyle {
        self.style(Type::FONT_BASE)
    }

    /// 48 px: the number that leads a figure (`font-md`).
    pub fn font_md(&self) -> TextStyle {
        self.style(Type::FONT_MD)
    }

    /// 56 px: the title of the page (`font-lg`).
    pub fn font_lg(&self) -> TextStyle {
        self.style(Type::FONT_LG)
    }

    /// 34 px: the text of a link and of a button.
    pub fn font_link(&self) -> TextStyle {
        self.style(Type::FONT_LINK)
    }

    /// A text style of `size` reference pixels, for the sizes the scale
    /// does not hold: 34 px for a day of the calendar, 44 px for its
    /// month.
    pub fn font_px(&self, size: i32) -> TextStyle {
        self.style(size as f32 * 72.0 / 300.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grays_are_panel_levels() {
        for g in [INK, INK_2, INK_3, RULE, TONE, PAPER] {
            assert_eq!(g % 17, 0, "{g:#x} is not one of the 16 levels");
        }
    }

    #[test]
    fn spacing_is_on_the_grid() {
        for s in [
            Space::XS,
            Space::S,
            Space::M,
            Space::L,
            Space::XL,
            Space::XXL,
        ] {
            assert_eq!(s % 8, 0);
        }
    }

    fn profile(w: i32, h: i32, dpi: u16) -> ScreenProfile {
        let size = crate::geom::Size::new(w, h);
        let density = crate::geom::Density::new(dpi).unwrap();
        ScreenProfile::for_size(size, density)
    }

    #[test]
    fn the_five_screen_profiles_cover_the_kindle_family() {
        // The 6-inch low-DPI panels.
        assert_eq!(profile(600, 800, 167), ScreenProfile::SmallLowDpi);
        // The 6-inch mid-DPI panels.
        assert_eq!(profile(758, 1024, 212), ScreenProfile::SmallMidDpi);
        // The 6-inch high-DPI panels: PW3/PW4, Voyage, Oasis 1, Basic 4/5.
        for (w, h) in [(1072, 1448), (1080, 1440)] {
            assert_eq!(profile(w, h, 300), ScreenProfile::CompactHiDpi);
        }
        // The 6.8 to 7-inch flagships: PW5, KO2/KO3, PW6.
        for (w, h) in [(1236, 1648), (1264, 1680), (1272, 1696)] {
            assert_eq!(profile(w, h, 300), ScreenProfile::Medium7Inch);
        }
        // The 10-inch panel.
        assert_eq!(profile(1860, 2480, 300), ScreenProfile::Large10Inch);
        // Landscape keeps the same profile: only the home layout branches on
        // the orientation.
        assert_eq!(profile(1680, 1264, 300), ScreenProfile::Medium7Inch);
    }

    #[test]
    fn the_profile_edges_sit_where_the_kindles_do() {
        // 6.5 inches exactly: the first flagship size, 1950 px at 300 DPI.
        assert_eq!(profile(1170, 1560, 300), ScreenProfile::Medium7Inch);
        // Just under: still a six-inch panel.
        assert_eq!(profile(1169, 1559, 300), ScreenProfile::CompactHiDpi);
        // 9 inches exactly is the first large panel, 2700 px at 300 DPI.
        assert_eq!(profile(1620, 2160, 300), ScreenProfile::Large10Inch);
        // The DPI split of the six-inch panels.
        assert_eq!(profile(600, 800, 189), ScreenProfile::SmallLowDpi);
        assert_eq!(profile(600, 800, 190), ScreenProfile::SmallMidDpi);
        assert_eq!(profile(600, 800, 259), ScreenProfile::SmallMidDpi);
        assert_eq!(profile(600, 800, 260), ScreenProfile::CompactHiDpi);
    }
}

/// Content arrangements for six-inch, seven-inch and larger panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelLayout {
    Compact,
    Standard,
    Large,
}

impl PanelLayout {
    pub(crate) fn for_size(size: crate::geom::Size, density: crate::geom::Density) -> Self {
        let inches = (size.w as f64).hypot(size.h as f64) / density.dpi() as f64;
        if inches < 6.5 {
            Self::Compact
        } else if inches < 9.0 {
            Self::Standard
        } else {
            Self::Large
        }
    }
}

/// The five screen families the panels fall into, from the 6-inch low-DPI
/// Kindle to the 10-inch Scribe.
///
/// [`PanelLayout`] stays as it is for the pages that only need the three
/// broad buckets; the home screen uses this finer scale because a 600 x 800
/// panel and a 1072 x 1448 panel are both "compact" to [`PanelLayout`] yet
/// need very different type and card sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScreenProfile {
    /// A 6-inch low-DPI panel: Kindle 10, Basic 2/3 (600 x 800 at 167 DPI).
    SmallLowDpi,
    /// A 6-inch mid-DPI panel: Paperwhite 1/2 (758 x 1024 at 212 DPI).
    SmallMidDpi,
    /// A 6-inch high-DPI panel: Paperwhite 3/4, Voyage, Oasis 1,
    /// Basic 4/5 (1072 x 1448 at 300 DPI).
    CompactHiDpi,
    /// A 6.8 to 7-inch flagship panel: Paperwhite 5, Oasis 2/3,
    /// Paperwhite 6.
    Medium7Inch,
    /// A 10-inch panel: Scribe (1860 x 2480 at 300 DPI).
    Large10Inch,
}

impl ScreenProfile {
    /// The diagonal of `size` at `density`, in inches.
    pub fn inches(size: crate::geom::Size, density: crate::geom::Density) -> f64 {
        (size.w as f64).hypot(size.h as f64) / density.dpi() as f64
    }

    /// The profile of a panel. Panels smaller than 6.5 inches are split by
    /// DPI: under 190 is the 167 DPI Kindle, 190 to 259 the 212 DPI
    /// Paperwhite, and 260 and over the 300 DPI 6-inch panels.
    pub fn for_size(size: crate::geom::Size, density: crate::geom::Density) -> Self {
        let inches = Self::inches(size, density);
        let dpi = density.dpi();
        if inches >= 9.0 {
            Self::Large10Inch
        } else if inches >= 6.5 {
            Self::Medium7Inch
        } else if dpi >= 260 {
            Self::CompactHiDpi
        } else if dpi >= 190 {
            Self::SmallMidDpi
        } else {
            Self::SmallLowDpi
        }
    }
}
