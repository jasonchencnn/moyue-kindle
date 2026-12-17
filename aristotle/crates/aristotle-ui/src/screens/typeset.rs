// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reader typeset panel according to Prototype v2 (F2, F3, X5).
//!
//! Renders the bottom sheet popup for reader typesetting settings with a live
//! text preview above it.

use crate::geom::{Insets, Rect, Size, SCREEN_HEIGHT, SCREEN_WIDTH};
use crate::layout_spec::TypesetSpec;
use crate::text::{Align, FamilyId, Paragraph, TextEngine, TextStyle};
use crate::theme::{Styles, CARD, INK, INK_2, PAPER};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};
use crate::widgets::GrayImage;
use aristotle_i18n::{tr, Msg};

/// Common English package and family names of Chinese fonts, mapped to the
/// standard Chinese name the Chinese UI shows. The keys are lowercase with
/// separators folded to spaces; a family whose normalized name starts with a
/// key on a word boundary takes the value, the longest key winning.
///
/// The app crate keeps the authoritative table in `fonts.rs`, next to the
/// `name` table parser; this copy exists because the UI crate cannot depend on
/// the app crate, and covers the fonts the panel can list.
const CHINESE_FONT_NAMES: &[(&str, &str)] = &[
    ("source han sans cn", "思源黑体"),
    ("source han sans sc", "思源黑体"),
    ("source han sans tw", "思源黑体（繁体）"),
    ("source han sans hk", "思源黑体（繁体）"),
    ("source han serif cn", "思源宋体"),
    ("source han serif sc", "思源宋体"),
    ("source han serif tw", "思源宋体（繁体）"),
    ("source han serif hk", "思源宋体（繁体）"),
    ("noto sans cjk sc", "思源黑体"),
    ("noto sans cjk tc", "思源黑体（繁体）"),
    ("noto sans cjk hk", "思源黑体（繁体）"),
    ("noto serif cjk sc", "思源宋体"),
    ("noto serif cjk tc", "思源宋体（繁体）"),
    ("noto serif cjk hk", "思源宋体（繁体）"),
    ("noto sans sc", "思源黑体"),
    ("noto sans tc", "思源黑体（繁体）"),
    ("noto sans hk", "思源黑体（繁体）"),
    ("noto serif sc", "思源宋体"),
    ("noto serif tc", "思源宋体（繁体）"),
    ("noto serif hk", "思源宋体（繁体）"),
    ("lxgw marker gothic", "霞鹜漫黑"),
    ("lxgw wenkai", "霞鹜文楷"),
    ("wenkai", "霞鹜文楷"),
    ("zhuque fangsong", "朱雀仿宋"),
    ("kinghwa oldsong", "京华老宋体"),
    ("sarasa gothic sc", "更纱黑体"),
    ("sarasa gothic tc", "更纱黑体（繁体）"),
    ("sarasa gothic", "更纱黑体"),
    ("smiley sans", "得意黑"),
    ("wenquanyi zen hei", "文泉驿正黑"),
    ("wenquanyi micro hei", "文泉驿微米黑"),
    ("alibaba puhuiti", "阿里巴巴普惠体"),
    ("alibaba sans", "阿里巴巴普惠体"),
    ("misans", "小米兰亭"),
    ("harmonyos sans sc", "鸿蒙黑体"),
    ("harmonyos sans tc", "鸿蒙黑体（繁体）"),
    ("harmonyos sans", "鸿蒙黑体"),
    ("fzshusong", "方正书宋"),
    ("fzfangsong", "方正仿宋"),
    ("fzkaiti", "方正楷体"),
    ("fzhei", "方正黑体"),
    ("fzsong", "方正宋体"),
    ("fzyasong", "方正雅宋"),
    ("hyqihei", "汉仪旗黑"),
    ("pingfang sc", "苹方"),
    ("pingfang tc", "苹方（繁体）"),
    ("pingfang", "苹方"),
    ("stsong", "华文宋体"),
    ("stkaiti", "华文楷体"),
    ("stfangsong", "华文仿宋"),
    ("stheiti", "华文黑体"),
    ("nsimsun", "新宋体"),
    ("simsun", "宋体"),
    ("simhei", "黑体"),
    ("simkai", "楷体"),
    ("simfang", "仿宋"),
    ("kaiti", "楷体"),
    ("fangsong", "仿宋"),
    ("songti", "宋体"),
    ("heiti", "黑体"),
    ("microsoft yahei", "微软雅黑"),
    ("microsoft jhenghei", "微软正黑体"),
    ("dengxian", "等线"),
];

/// Chinese names read from font files at scan time, keyed by the real family
/// name the engine uses. The app registers them when it scans the font list;
/// the names are a small, one-time catalog, so they are leaked to `&'static`
/// and the panel can return a borrowed label.
static FONT_DISPLAY_NAMES: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, &'static str>>,
> = std::sync::OnceLock::new();

fn font_display_names() -> &'static std::sync::Mutex<std::collections::HashMap<String, &'static str>>
{
    FONT_DISPLAY_NAMES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Record the Chinese name a font file declares for `family`.
///
/// The first name wins; the font list is scanned once per folder change, so a
/// later scan only repeats it. The value is leaked so [`display_font_name`]
/// can keep returning a borrowed `&str` to the UI.
pub fn register_font_display_name(family: &str, display: &str) {
    let family = family.trim();
    let display = display.trim();
    if family.is_empty() || display.is_empty() || family.eq_ignore_ascii_case(display) {
        return;
    }
    let mut names = font_display_names()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if names.contains_key(family) {
        return;
    }
    let display: &'static str = Box::leak(display.to_owned().into_boxed_str());
    names.insert(family.to_owned(), display);
}

/// Normalize a family name for the alias table: lowercase, with underscores,
/// hyphens and runs of whitespace folded to one space.
fn normalize_font_family(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_whitespace() || c == '_' || c == '-' {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out.trim_end().to_owned()
}

/// The standard Chinese name for a known English family, longest match on a
/// word boundary first.
fn chinese_font_name(name: &str) -> Option<&'static str> {
    let normalized = normalize_font_family(name);
    if normalized.is_empty() {
        return None;
    }
    let mut best: Option<(&'static str, &'static str)> = None;
    for &(key, chinese) in CHINESE_FONT_NAMES {
        let matches = normalized == key
            || normalized
                .strip_prefix(key)
                .is_some_and(|rest| rest.starts_with(' '));
        if matches && best.is_none_or(|(best, _)| key.len() > best.len()) {
            best = Some((key, chinese));
        }
    }
    best.map(|(_, chinese)| chinese)
}

/// Localized display name for a font (e.g. "Noto Sans SC" -> "思源黑体" in Chinese UI).
///
/// The underlying family name is what the engine and preferences use; only
/// the label changes. An unknown name is shown as-is rather than translated.
pub fn display_font_name(name: &str) -> &str {
    if aristotle_i18n::language().starts_with("zh") {
        if let Some(display) = font_display_names()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(name)
            .copied()
        {
            return display;
        }
        chinese_font_name(name).unwrap_or(name)
    } else {
        name
    }
}

/// Available body font sizes in pixels (9 legacy steps from 32 to 64).
pub const SIZES_PX: [i32; 9] = [32, 36, 40, 44, 48, 52, 56, 60, 64];

/// Font size stepper bounds in half-points (`12` = 6.0pt, `20` = 10.0pt, `72` = 36.0pt),
/// matching KOReader's 0.5pt fine adjustment precision with extended large-text ceiling.
pub const FONT_SIZE_MIN_HALF_PT: u16 = 12;
pub const FONT_SIZE_DEFAULT_HALF_PT: u16 = 20;
pub const FONT_SIZE_MAX_HALF_PT: u16 = 72;
pub const FONT_SIZE_STEP_HALF_PT: u16 = 1;

/// Legacy line spacing / pitch ratios (紧, 标准, 疏) kept for migrating old preferences.
pub const SPACING_RATIO: [f32; 3] = [1.4, 1.7, 2.0];

/// Legacy line spacing stepper bounds in tenths of an em (`0` = 0.0, `30` = 3.0).
pub const SPACING_MIN_TENTHS: u8 = 0;
pub const SPACING_DEFAULT_TENTHS: u8 = 17;
pub const SPACING_MAX_TENTHS: u8 = 30;

/// Line spacing stepper bounds in percent (`0` = 0%, `170` = 170%, `300` = 300%),
/// matching KOReader's `copt_line_spacing` unit (`%`) and 5% step precision.
pub const SPACING_MIN_PCT: u16 = 0;
pub const SPACING_DEFAULT_PCT: u16 = 170;
pub const SPACING_MAX_PCT: u16 = 300;
pub const SPACING_STEP_PCT: u16 = 5;

/// Legacy page margin options in pixels (宽, 标准, 窄).
pub const MARGINS_PX: [i32; 3] = [120, 88, 56];

/// Page margin stepper bounds in 300-DPI reference pixels (`0`..=`200`px, step `5`px),
/// matching KOReader's `copt_h_page_margins` pixel unit and 5px fine step.
pub const MARGIN_MIN_PX: u16 = 0;
pub const MARGIN_DEFAULT_PX: u16 = 60;
pub const MARGIN_MAX_PX: u16 = 200;
pub const MARGIN_STEP_PX: u16 = 5;

/// First-line indent stepper bounds in tenths of an em (`0` = 0.0em, `20` = 2.0em, `40` = 4.0em),
/// stepping by `0.5em` (`5` tenths).
pub const INDENT_MIN_TENTHS: u8 = 0;
pub const INDENT_DEFAULT_TENTHS: u8 = 20;
pub const INDENT_MAX_TENTHS: u8 = 40;
pub const INDENT_STEP_TENTHS: u8 = 5;

/// Legacy paragraph gap ratios (无: 0.0, 小: 0.3, 大: 0.6).
pub const GAP_RATIO: [f32; 3] = [0.0, 0.3, 0.6];

/// Paragraph gap stepper bounds in tenths of an em (`0` = 0.0em, `6` = 0.6em, `20` = 2.0em),
/// stepping by `0.1em` (`1` tenth).
pub const GAP_MIN_TENTHS: u8 = 0;
pub const GAP_DEFAULT_TENTHS: u8 = 6;
pub const GAP_MAX_TENTHS: u8 = 20;
pub const GAP_STEP_TENTHS: u8 = 1;

/// Letter spacing stepper bounds in hundredths of an em (`-10` = -0.10em, `0` = 0.00em,
/// `50` = +0.50em), stepping by `0.05em` (`5` hundredths).
pub const LETTER_SPACING_MIN_HUNDREDTHS: i16 = -10;
pub const LETTER_SPACING_DEFAULT_HUNDREDTHS: i16 = 0;
pub const LETTER_SPACING_MAX_HUNDREDTHS: i16 = 50;
pub const LETTER_SPACING_STEP_HUNDREDTHS: i16 = 5;

/// Number of font buttons shown per page in a font row.
pub const FONTS_PER_PAGE: usize = 3;

/// Action identifiers for typeset controls.
pub mod action {
    use crate::tree::ActionId;
    /// Close / collapse the typeset panel and return to reader.
    pub const COLLAPSE: ActionId = 600;
    /// Open the font transfer page.
    pub const ADD_FONT: ActionId = 601;
    /// CJK font selection base: `CJK_FONT_BASE + i`.
    pub const CJK_FONT_BASE: ActionId = 610;
    /// Latin font selection base: `LATIN_FONT_BASE + i`.
    pub const LATIN_FONT_BASE: ActionId = 630;
    /// Font size stepper: decrease by 0.5pt.
    pub const SIZE_DOWN: ActionId = 650;
    /// Font size stepper: increase by 0.5pt.
    pub const SIZE_UP: ActionId = 651;
    /// Line spacing stepper: decrease by 5%.
    pub const SPACING_DOWN: ActionId = 660;
    /// Line spacing stepper: increase by 5%.
    pub const SPACING_UP: ActionId = 661;
    /// Legacy margin selection base (kept for compatibility).
    pub const MARGIN_BASE: ActionId = 670;
    /// Page margin stepper: decrease by 5px.
    pub const MARGIN_DOWN: ActionId = 670;
    /// Page margin stepper: increase by 5px.
    pub const MARGIN_UP: ActionId = 671;
    /// Legacy first-line indent base (kept for compatibility).
    pub const INDENT_BASE: ActionId = 680;
    /// First-line indent stepper: decrease by 0.5em.
    pub const INDENT_DOWN: ActionId = 680;
    /// First-line indent stepper: increase by 0.5em.
    pub const INDENT_UP: ActionId = 681;
    /// Script conversion: `SCRIPT_BASE + i` (0: 简体, 1: 繁体).
    pub const SCRIPT_BASE: ActionId = 690;
    /// Legacy paragraph gap base (kept for compatibility).
    pub const GAP_BASE: ActionId = 700;
    /// Paragraph gap stepper: decrease by 0.1em.
    pub const GAP_DOWN: ActionId = 700;
    /// Paragraph gap stepper: increase by 0.1em.
    pub const GAP_UP: ActionId = 701;
    /// Punctuation trim: `TRIM_BASE + i` (0: 开, 1: 关).
    pub const TRIM_BASE: ActionId = 710;
    /// Page animation toggle: `ANIM_BASE + i` (0: 关, 1: 开).
    pub const ANIM_BASE: ActionId = 720;
    /// Page animation speed: `ANIM_SPEED_BASE + i` (0: 慢, 1: 标准, 2: 快).
    pub const ANIM_SPEED_BASE: ActionId = 730;
    /// Prev page of CJK fonts.
    pub const PREV_CJK_PAGE: ActionId = 740;
    /// Next page of CJK fonts.
    pub const NEXT_CJK_PAGE: ActionId = 741;
    /// Prev page of Latin fonts.
    pub const PREV_LATIN_PAGE: ActionId = 742;
    /// Next page of Latin fonts.
    pub const NEXT_LATIN_PAGE: ActionId = 743;

    /// 正文每行下方的引导线：0 无、1 实线、2 虚线（KO2-UNDERLINE-001）。
    pub const UNDERLINE_BASE: ActionId = 750;
    /// Fine typesetting: 0 on, 1 off (TYPE-102).
    pub const FINE_BASE: ActionId = 760;
    /// Font weight presets: `WEIGHT_BASE + i` (0 light 300, 1 normal 400,
    /// 2 bold 600).
    pub const WEIGHT_BASE: ActionId = 770;
    /// One step (25) lighter.
    pub const WEIGHT_DOWN: ActionId = 773;
    /// One step (25) heavier.
    pub const WEIGHT_UP: ActionId = 774;
    /// How wide the underline is: `UNDERLINE_SCOPE_BASE + i` (0 text only,
    /// 1 full line).
    pub const UNDERLINE_SCOPE_BASE: ActionId = 780;
    /// Writing direction: `WRITING_MODE_BASE + i` (0 横排 horizontal, 1 竖排
    /// vertical).
    pub const WRITING_MODE_BASE: ActionId = 790;
    /// Embedded book fonts in fine typesetting: `EMBEDDED_FONTS_BASE + i`
    /// (0 on / 允许, 1 off / 关闭).
    pub const EMBEDDED_FONTS_BASE: ActionId = 795;
    /// Screen orientation in reader/typeset: `ORIENTATION_BASE + i`
    /// (0 Portrait, 1 PortraitInverted, 2 LandscapeLeft, 3 LandscapeRight).
    pub const ORIENTATION_BASE: ActionId = 800;
    /// Fixed-layout fit mode: `FIT_MODE_BASE + i` (0 FitPage, 1 FitWidth, 2 FitHeight).
    pub const FIT_MODE_BASE: ActionId = 810;
    /// Fixed-layout page-turn direction: `PAGE_DIR_BASE + i` (0 LTR, 1 RTL manga).
    pub const PAGE_DIR_BASE: ActionId = 815;
    /// Fixed-layout fullscreen toggle: `FULLSCREEN_BASE + i` (0 on, 1 off).
    pub const FULLSCREEN_BASE: ActionId = 820;
    /// Fixed-layout auto-crop white margins: `AUTO_CROP_BASE + i` (0 on, 1 off).
    pub const AUTO_CROP_BASE: ActionId = 825;
    /// Fixed-layout landscape spread splitting: `SPLIT_SPREAD_BASE + i` (0 on, 1 off).
    pub const SPLIT_SPREAD_BASE: ActionId = 830;
    /// Fixed-layout night mode image preservation: `NIGHT_KEEP_IMG_BASE + i` (0 on, 1 off).
    pub const NIGHT_KEEP_IMG_BASE: ActionId = 835;
    /// High-contrast black-and-white mode: `BW_BASE + i` (0 on, 1 off).
    pub const BW_BASE: ActionId = 840;
    /// Letter spacing stepper: decrease by 0.05em.
    pub const LETTER_SPACING_DOWN: ActionId = 845;
    /// Letter spacing stepper: increase by 0.05em.
    pub const LETTER_SPACING_UP: ActionId = 846;
    /// Sub-menu tab selection base: `TAB_BASE + i` (0: 字体, 1: 间距, 2: 版式, 3: 辅助).
    pub const TAB_BASE: ActionId = 4190;
    /// Number of sub-menu tabs in the reflowable typeset sheet.
    pub const TAB_COUNT: usize = 4;
}

/// Sub-menu tab selection base (`action::TAB_BASE + i`).
pub const TAB_BASE: ActionId = action::TAB_BASE;
/// Number of sub-menu tabs in the reflowable typeset sheet.
pub const TAB_COUNT: usize = action::TAB_COUNT;

static ACTIVE_TAB: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LAST_CJK_FONT_PAGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
static LAST_LATIN_FONT_PAGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

/// Returns the number of pages in the CJK font row from the latest dynamic-width layout.
pub fn cjk_font_page_count(font_count: usize) -> usize {
    LAST_CJK_FONT_PAGES
        .load(std::sync::atomic::Ordering::Relaxed)
        .max(1)
        .min(font_count.max(1))
}

/// Returns the number of pages in the Latin font row from the latest dynamic-width layout.
pub fn latin_font_page_count(font_count: usize) -> usize {
    LAST_LATIN_FONT_PAGES
        .load(std::sync::atomic::Ordering::Relaxed)
        .max(1)
        .min(font_count.max(1))
}

/// Returns the active sub-menu tab index (`0..TAB_COUNT`).
pub fn active_tab() -> usize {
    ACTIVE_TAB
        .load(std::sync::atomic::Ordering::Relaxed)
        .min(TAB_COUNT - 1)
}

/// Sets the active sub-menu tab index (`0..TAB_COUNT`, clamped).
pub fn set_active_tab(tab: usize) {
    ACTIVE_TAB.store(tab.min(TAB_COUNT - 1), std::sync::atomic::Ordering::Relaxed);
}

/// Maps a tab button `ActionId` to its tab index (`0..TAB_COUNT`), if any.
pub fn tab_from_action(id: ActionId) -> Option<usize> {
    if id >= TAB_BASE && id < TAB_BASE + TAB_COUNT as ActionId {
        Some((id - TAB_BASE) as usize)
    } else {
        None
    }
}

/// A font family option in the typography sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontOption {
    pub name: String,
    pub sample_font: FamilyId,
}

/// Active letter spacing in hundredths of an em displayed by the typeset
/// stepper (`-10..=50`, step `5` = `0.05em`).
///
/// Stored atomically so the UI control can be wired without changing
/// `TypesetView`'s struct layout for callers that construct it explicitly.
static ACTIVE_LETTER_SPACING_HUNDREDTHS: std::sync::atomic::AtomicI16 =
    std::sync::atomic::AtomicI16::new(LETTER_SPACING_DEFAULT_HUNDREDTHS);

/// Update the letter spacing readout shown by the typeset stepper (`-10..=50`).
pub fn set_active_letter_spacing_hundredths(hundredths: i16) {
    ACTIVE_LETTER_SPACING_HUNDREDTHS.store(
        letter_spacing_hundredths_clamped(hundredths),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Read the active letter spacing displayed by the typeset stepper (`-10..=50`).
pub fn active_letter_spacing_hundredths() -> i16 {
    letter_spacing_hundredths_clamped(
        ACTIVE_LETTER_SPACING_HUNDREDTHS.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// The state of the typography panel and its preview.
#[derive(Clone, Debug, PartialEq)]
pub struct TypesetView {
    pub title: String,
    pub author: String,
    pub cjk_fonts: Vec<FontOption>,
    pub selected_cjk_font: usize,
    pub cjk_page: usize,
    pub latin_fonts: Vec<FontOption>,
    pub selected_latin_font: usize,
    pub latin_page: usize,
    pub size_index: usize,
    /// Body font size in half-points (`12..=38`, i.e., `6.0pt` to `19.0pt`).
    pub font_size_half_pt: u16,
    /// Legacy spacing preset index (0..3), kept in sync with `spacing_pct`.
    pub spacing_index: usize,
    /// Legacy line spacing in tenths of an em (`0..=30`), kept in sync with `spacing_pct`.
    pub spacing_tenths: u8,
    /// Line spacing in percent (`0..=300`, step `5%`, e.g., `170` = `170%`).
    pub spacing_pct: u16,
    /// Legacy margin preset index (0..3).
    pub margin_index: usize,
    /// Page margin in 300-DPI reference pixels (`0..=200`, step `5px`).
    pub margin_ref_px: u16,
    /// Legacy first-line indent preset index (0: 2 字, 1: 无).
    pub indent_index: usize,
    /// First-line indent in tenths of an em (`0..=40`, step `5` = `0.5em`).
    pub indent_tenths: u8,
    pub script_index: usize,
    /// Legacy paragraph gap preset index (0..3).
    pub gap_index: usize,
    /// Paragraph gap in tenths of an em (`0..=20`, step `1` = `0.1em`).
    pub gap_tenths: u8,
    /// 正文每行下方的引导线：0 无、1 实线、2 虚线。
    pub underline_index: usize,
    /// How wide that guide is: 0 under the text only, 1 across the whole
    /// text block.
    pub underline_scope: usize,
    /// Whether crengine's modern typesetting is on (TYPE-101, TYPE-102).
    pub fine_typesetting: bool,
    /// Whether fine-typeset books may use their own embedded `@font-face`
    /// fonts.
    pub embedded_fonts: bool,
    /// Whether the currently open book embeds `@font-face` fonts (locks font
    /// pickers when `fine_typesetting && embedded_fonts`).
    pub fine_locks_fonts: bool,
    /// Whether the currently open book's CSS sets body `line-height` (locks
    /// line spacing when `fine_typesetting`).
    pub fine_locks_spacing: bool,
    /// High-contrast black-and-white text enhancement for this book.
    pub bw_enhance: bool,
    /// The sample page drawn by the book engine for the settings in force.
    /// `None` falls back to the UI-drawn sample text.
    pub preview_image: Option<GrayImage>,
    /// Body text weight as a CSS `font-weight` number (100..=900).
    pub font_weight: u16,
    pub trim_index: usize,
    pub anim_enabled: bool,
    pub anim_speed: usize,
    /// 书写方向（writing direction）：0 横排（horizontal）、1 竖排（vertical）。
    pub writing_mode: usize,
    /// Screen orientation index (`0..=3`: Portrait / Inverted / LandscapeLeft / LandscapeRight).
    pub orientation: usize,
    /// When `true`, render the fixed-layout / comic (CBZ, PDF) sheet instead of
    /// reflowable typography controls.
    pub fixed_layout: bool,
    /// Fixed-layout fit mode index (`0`: FitPage, `1`: FitWidth, `2`: FitHeight).
    pub fit_mode: usize,
    /// Fixed-layout page-turn direction (`0`: LTR, `1`: RTL manga).
    pub page_direction: usize,
    /// Fixed-layout fullscreen mode (hide header/footer and margins).
    pub fullscreen: bool,
    /// Fixed-layout automatic white-margin cropping.
    pub auto_crop: bool,
    /// Fixed-layout automatic landscape two-page spread splitting.
    pub split_spread: bool,
    /// Keep fixed-layout artwork uninverted in night mode.
    pub keep_images_in_night: bool,
}

impl Default for TypesetView {
    fn default() -> Self {
        Self {
            title: "红楼梦".into(),
            author: "曹雪芹".into(),
            cjk_fonts: vec![FontOption {
                name: "思源黑体".into(),
                sample_font: FamilyId(0),
            }],
            selected_cjk_font: 0,
            cjk_page: 0,
            latin_fonts: vec![
                FontOption {
                    name: "Literata".into(),
                    sample_font: FamilyId(0),
                },
                FontOption {
                    name: "Charis".into(),
                    sample_font: FamilyId(0),
                },
                FontOption {
                    name: "Gentium".into(),
                    sample_font: FamilyId(0),
                },
            ],
            selected_latin_font: 0,
            latin_page: 0,
            size_index: 3, // 44 px (prototype default)
            font_size_half_pt: FONT_SIZE_DEFAULT_HALF_PT,
            spacing_index: 1, // 标准 (1.7)
            spacing_tenths: SPACING_DEFAULT_TENTHS,
            spacing_pct: SPACING_DEFAULT_PCT,
            margin_index: 1, // 标准 (88 px)
            margin_ref_px: MARGIN_DEFAULT_PX,
            indent_index: 0, // 2 字
            indent_tenths: INDENT_DEFAULT_TENTHS,
            script_index: 0, // 简体
            gap_index: 2,    // 大 (0.6)
            gap_tenths: GAP_DEFAULT_TENTHS,
            underline_index: 0, // 无
            underline_scope: 0, // 文字划线
            fine_typesetting: true,
            embedded_fonts: true,
            fine_locks_fonts: false,
            fine_locks_spacing: false,
            bw_enhance: false,
            preview_image: None,
            font_weight: WEIGHT_NORMAL,
            trim_index: 0, // 开
            anim_enabled: false,
            anim_speed: 1,   // 标准
            writing_mode: 0, // 横排
            orientation: 0,  // 正竖屏
            fixed_layout: false,
            fit_mode: 0,
            page_direction: 0,
            fullscreen: false,
            auto_crop: false,
            split_spread: false,
            keep_images_in_night: true,
        }
    }
}

/// Handles to key interactive nodes of the typeset screen.
pub struct TypesetIds {
    pub root: NodeId,
    pub collapse: NodeId,
    pub preview: NodeId,
}

/// The engine-rendered sample page: a grayscale picture scaled down to the
/// room the preview area has.
struct PreviewSample {
    image: GrayImage,
}

impl Widget for PreviewSample {
    fn measure(&mut self, c: Constraints, _text: &mut TextEngine) -> Size {
        self.image.fit(c.max.w, c.max.h)
    }

    fn paint(&self, rect: Rect, cx: &mut PaintCx) {
        let (iw, ih) = (self.image.width as i32, self.image.height as i32);
        if iw <= 0 || ih <= 0 || rect.w <= 0 || rect.h <= 0 {
            return;
        }
        if iw == rect.w && ih == rect.h {
            cx.painter.blit_gray(
                rect.x,
                rect.y,
                rect.w as u32,
                rect.h as u32,
                self.image.width as usize,
                &self.image.pixels,
            );
            return;
        }
        // Nearest-neighbour is right for e-ink: a smooth filter would invent
        // gray levels the panel does not have.
        let mut row = Vec::with_capacity(rect.w as usize);
        for y in 0..rect.h {
            row.clear();
            let sy = (y as i64 * ih as i64 / rect.h as i64).clamp(0, ih as i64 - 1) as usize;
            for x in 0..rect.w {
                let sx = (x as i64 * iw as i64 / rect.w as i64).clamp(0, iw as i64 - 1) as usize;
                row.push(self.image.pixels[sy * self.image.width as usize + sx]);
            }
            cx.painter
                .blit_gray(rect.x, rect.y + y, rect.w as u32, 1, rect.w as usize, &row);
        }
    }
}

// -----------------------------------------------------------------------------
// Pure conversion and mapping functions
// -----------------------------------------------------------------------------

/// Get pixel size for a font size index (0..9). Clamps to valid range.
pub fn size_px(index: usize) -> i32 {
    SIZES_PX[index.min(SIZES_PX.len() - 1)]
}

/// Find closest font size index for given pixel size.
pub fn size_index_from_px(px: i32) -> usize {
    SIZES_PX
        .iter()
        .enumerate()
        .min_by_key(|(_, &s)| (s - px).abs())
        .map(|(idx, _)| idx)
        .unwrap_or(3)
}

/// Step font size index down (`up` false) or up (`up` true), clamped to valid range.
pub fn size_index_stepped(index: usize, up: bool) -> usize {
    let clamped = index.min(SIZES_PX.len() - 1);
    if up {
        (clamped + 1).min(SIZES_PX.len() - 1)
    } else {
        clamped.saturating_sub(1)
    }
}

/// Clamp body font size in half-points to [`FONT_SIZE_MIN_HALF_PT`]..=[`FONT_SIZE_MAX_HALF_PT`].
pub fn font_size_half_pt_clamped(half_pt: u16) -> u16 {
    half_pt.clamp(FONT_SIZE_MIN_HALF_PT, FONT_SIZE_MAX_HALF_PT)
}

/// Step body font size in half-points by 0.5pt (`1` half-point) down or up, clamped.
pub fn font_size_half_pt_stepped(half_pt: u16, up: bool) -> u16 {
    let clamped = font_size_half_pt_clamped(half_pt);
    if up {
        clamped
            .saturating_add(FONT_SIZE_STEP_HALF_PT)
            .min(FONT_SIZE_MAX_HALF_PT)
    } else {
        clamped
            .saturating_sub(FONT_SIZE_STEP_HALF_PT)
            .max(FONT_SIZE_MIN_HALF_PT)
    }
}

/// Convert half-points to points (e.g. `20` -> `10.0`, `21` -> `10.5`).
pub fn font_size_pt_from_half_pt(half_pt: u16) -> f32 {
    font_size_half_pt_clamped(half_pt) as f32 / 2.0
}

/// Convert points to clamped half-points (e.g. `10.5` -> `21`).
pub fn font_size_half_pt_from_pt(pt: f32) -> u16 {
    font_size_half_pt_clamped((pt * 2.0).round().max(0.0) as u16)
}

/// Format body font size in half-points for display (e.g. `20` -> `"10.0pt"`, `21` -> `"10.5pt"`).
pub fn format_font_size_half_pt(half_pt: u16) -> String {
    let h = font_size_half_pt_clamped(half_pt);
    let whole = h / 2;
    let frac = if h % 2 == 1 { 5 } else { 0 };
    format!("{whole}.{frac}pt")
}

/// Convert half-points to 300-DPI reference pixels for live preview.
pub fn font_size_preview_px(half_pt: u16) -> i32 {
    (font_size_pt_from_half_pt(half_pt) * 300.0 / 72.0).round() as i32
}

/// Get line spacing multiplier for legacy spacing index (0: 紧, 1: 标准, 2: 疏).
pub fn spacing_ratio(index: usize) -> f32 {
    SPACING_RATIO[index.min(SPACING_RATIO.len() - 1)]
}

/// Clamp line spacing in tenths of an em to [`SPACING_MIN_TENTHS`]..=[`SPACING_MAX_TENTHS`].
pub fn spacing_tenths_clamped(tenths: u8) -> u8 {
    tenths.clamp(SPACING_MIN_TENTHS, SPACING_MAX_TENTHS)
}

/// Step line spacing in tenths of an em by 1 (`0.1`) down or up, clamped.
pub fn spacing_tenths_stepped(tenths: u8, up: bool) -> u8 {
    let clamped = spacing_tenths_clamped(tenths);
    if up {
        clamped.saturating_add(1).min(SPACING_MAX_TENTHS)
    } else {
        clamped.saturating_sub(1)
    }
}

/// Convert line spacing in tenths of an em to a float multiplier (e.g. `17` -> `1.7`).
pub fn spacing_ratio_from_tenths(tenths: u8) -> f32 {
    spacing_tenths_clamped(tenths) as f32 / 10.0
}

/// Format line spacing in tenths of an em for display (e.g. `17` -> `"1.7"`).
pub fn format_spacing_tenths(tenths: u8) -> String {
    let t = spacing_tenths_clamped(tenths);
    format!("{}.{}", t / 10, t % 10)
}

/// Clamp line spacing in percent to [`SPACING_MIN_PCT`]..=[`SPACING_MAX_PCT`].
pub fn spacing_pct_clamped(pct: u16) -> u16 {
    pct.clamp(SPACING_MIN_PCT, SPACING_MAX_PCT)
}

/// Step line spacing in percent by [`SPACING_STEP_PCT`] (5%) down or up, clamped.
pub fn spacing_pct_stepped(pct: u16, up: bool) -> u16 {
    let clamped = spacing_pct_clamped(pct);
    if up {
        clamped
            .saturating_add(SPACING_STEP_PCT)
            .min(SPACING_MAX_PCT)
    } else {
        clamped.saturating_sub(SPACING_STEP_PCT)
    }
}

/// Convert line spacing percentage to a float multiplier (e.g. `170` -> `1.7`).
pub fn spacing_ratio_from_pct(pct: u16) -> f32 {
    spacing_pct_clamped(pct) as f32 / 100.0
}

/// Format line spacing percentage for display (e.g. `170` -> `"170%"`).
pub fn format_spacing_pct(pct: u16) -> String {
    format!("{}%", spacing_pct_clamped(pct))
}

/// Get side margin in pixels for legacy margin index (0: 宽, 1: 标准, 2: 窄).
pub fn margin_px(index: usize) -> i32 {
    MARGINS_PX[index.min(MARGINS_PX.len() - 1)]
}

/// Find closest legacy margin index for given pixel margin.
pub fn margin_index_from_px(px: i32) -> usize {
    MARGINS_PX
        .iter()
        .enumerate()
        .min_by_key(|(_, &m)| (m - px).abs())
        .map(|(idx, _)| idx)
        .unwrap_or(1)
}

/// Clamp page margin in 300-DPI reference pixels to [`MARGIN_MIN_PX`]..=[`MARGIN_MAX_PX`].
pub fn margin_ref_px_clamped(px: u16) -> u16 {
    px.clamp(MARGIN_MIN_PX, MARGIN_MAX_PX)
}

/// Step page margin in 300-DPI reference pixels by [`MARGIN_STEP_PX`] (5px) down or up, clamped.
pub fn margin_ref_px_stepped(px: u16, up: bool) -> u16 {
    let clamped = margin_ref_px_clamped(px);
    if up {
        clamped.saturating_add(MARGIN_STEP_PX).min(MARGIN_MAX_PX)
    } else {
        clamped.saturating_sub(MARGIN_STEP_PX)
    }
}

/// Format page margin in reference pixels for display (e.g. `60` -> `"60px"`).
pub fn format_margin_ref_px(px: u16) -> String {
    format!("{}px", margin_ref_px_clamped(px))
}

/// Indent characters count (0: 2 字, 1: 无).
pub fn indent_chars(index: usize) -> usize {
    if index == 0 {
        2
    } else {
        0
    }
}

/// Clamp first-line indent in tenths of an em to [`INDENT_MIN_TENTHS`]..=[`INDENT_MAX_TENTHS`].
pub fn indent_tenths_clamped(tenths: u8) -> u8 {
    tenths.clamp(INDENT_MIN_TENTHS, INDENT_MAX_TENTHS)
}

/// Step first-line indent in tenths of an em by [`INDENT_STEP_TENTHS`] (0.5em) down or up, clamped.
pub fn indent_tenths_stepped(tenths: u8, up: bool) -> u8 {
    let clamped = indent_tenths_clamped(tenths);
    if up {
        clamped
            .saturating_add(INDENT_STEP_TENTHS)
            .min(INDENT_MAX_TENTHS)
    } else {
        clamped.saturating_sub(INDENT_STEP_TENTHS)
    }
}

/// Convert first-line indent in tenths of an em to a float em value (e.g. `20` -> `2.0`).
pub fn indent_em_from_tenths(tenths: u8) -> f32 {
    indent_tenths_clamped(tenths) as f32 / 10.0
}

/// Format first-line indent in tenths of an em for display (e.g. `20` -> `"2.0em"`).
pub fn format_indent_tenths(tenths: u8) -> String {
    let t = indent_tenths_clamped(tenths);
    format!("{}.{}em", t / 10, t % 10)
}

/// Whether script is traditional (0: 简体, 1: 繁体).
pub fn script_is_traditional(index: usize) -> bool {
    index == 1
}

/// Legacy paragraph gap ratio (0: 无 0.0, 1: 小 0.3, 2: 大 0.6).
pub fn gap_ratio(index: usize) -> f32 {
    GAP_RATIO[index.min(GAP_RATIO.len() - 1)]
}

/// Clamp paragraph gap in tenths of an em to [`GAP_MIN_TENTHS`]..=[`GAP_MAX_TENTHS`].
pub fn gap_tenths_clamped(tenths: u8) -> u8 {
    tenths.clamp(GAP_MIN_TENTHS, GAP_MAX_TENTHS)
}

/// Step paragraph gap in tenths of an em by [`GAP_STEP_TENTHS`] (0.1em) down or up, clamped.
pub fn gap_tenths_stepped(tenths: u8, up: bool) -> u8 {
    let clamped = gap_tenths_clamped(tenths);
    if up {
        clamped.saturating_add(GAP_STEP_TENTHS).min(GAP_MAX_TENTHS)
    } else {
        clamped.saturating_sub(GAP_STEP_TENTHS)
    }
}

/// Convert paragraph gap in tenths of an em to a float em value (e.g. `6` -> `0.6`).
pub fn gap_em_from_tenths(tenths: u8) -> f32 {
    gap_tenths_clamped(tenths) as f32 / 10.0
}

/// Format paragraph gap in tenths of an em for display (e.g. `6` -> `"0.6em"`).
pub fn format_gap_tenths(tenths: u8) -> String {
    let t = gap_tenths_clamped(tenths);
    format!("{}.{}em", t / 10, t % 10)
}

/// Clamp letter spacing in hundredths of an em to
/// [`LETTER_SPACING_MIN_HUNDREDTHS`]..=[`LETTER_SPACING_MAX_HUNDREDTHS`].
pub fn letter_spacing_hundredths_clamped(hundredths: i16) -> i16 {
    hundredths.clamp(LETTER_SPACING_MIN_HUNDREDTHS, LETTER_SPACING_MAX_HUNDREDTHS)
}

/// Step letter spacing in hundredths of an em by [`LETTER_SPACING_STEP_HUNDREDTHS`] (`0.05em`)
/// down or up, clamped to valid bounds.
pub fn letter_spacing_hundredths_stepped(hundredths: i16, up: bool) -> i16 {
    let clamped = letter_spacing_hundredths_clamped(hundredths);
    if up {
        clamped
            .saturating_add(LETTER_SPACING_STEP_HUNDREDTHS)
            .min(LETTER_SPACING_MAX_HUNDREDTHS)
    } else {
        clamped
            .saturating_sub(LETTER_SPACING_STEP_HUNDREDTHS)
            .max(LETTER_SPACING_MIN_HUNDREDTHS)
    }
}

/// Convert letter spacing in hundredths of an em to a float em value (e.g. `15` -> `0.15`).
pub fn letter_spacing_em_from_hundredths(hundredths: i16) -> f32 {
    f32::from(letter_spacing_hundredths_clamped(hundredths)) / 100.0
}

/// Format letter spacing in hundredths of an em for display (e.g. `0` -> `"0.00em"`,
/// `15` -> `"+0.15em"`, `-5` -> `"-0.05em"`).
pub fn format_letter_spacing_hundredths(hundredths: i16) -> String {
    let h = letter_spacing_hundredths_clamped(hundredths);
    let sign = if h > 0 {
        "+"
    } else if h < 0 {
        "-"
    } else {
        ""
    };
    let abs = h.unsigned_abs();
    format!("{sign}{}.{:02}em", abs / 100, abs % 100)
}

/// The guide under every line of body text (0: 无, 1: 实线, 2: 虚线).
pub fn underline_index(index: usize) -> usize {
    index.min(2)
}

/// The number of underline widths offered: text only and the full line.
pub const UNDERLINE_SCOPE_RANGE: usize = 2;

/// How wide the guide under a line of body text is (0: 文字划线, 1: 整行划线).
pub fn underline_scope_index(index: usize) -> usize {
    index.min(UNDERLINE_SCOPE_RANGE - 1)
}

/// Whether the guide spans the whole line instead of the text only.
pub fn underline_is_full_line(index: usize) -> bool {
    underline_scope_index(index) == 1
}

/// The writing direction in use (0: 横排, 1: 竖排), clamped to the two.
pub fn writing_mode_index(mode: usize) -> usize {
    mode.min(1)
}

/// The weights the three quick buttons set: light, normal and bold.
pub const WEIGHT_PRESETS: [u16; 3] = [WEIGHT_LIGHT, WEIGHT_NORMAL, WEIGHT_BOLD];

/// Body weights the engine takes, and the step of the two fine buttons.
pub const WEIGHT_MIN: u16 = 100;
pub const WEIGHT_LIGHT: u16 = 300;
pub const WEIGHT_NORMAL: u16 = 400;
pub const WEIGHT_BOLD: u16 = 600;
pub const WEIGHT_MAX: u16 = 900;
pub const WEIGHT_STEP: u16 = 25;

/// A weight inside the range the engine takes (100 to 900).
pub fn weight_clamped(weight: u16) -> u16 {
    weight.clamp(WEIGHT_MIN, WEIGHT_MAX)
}

/// The weight one step (25) lighter (`up` false) or heavier, at the ends of
/// the range.
pub fn weight_stepped(weight: u16, up: bool) -> u16 {
    let weight = weight_clamped(weight);
    if up {
        weight.saturating_add(WEIGHT_STEP).min(WEIGHT_MAX)
    } else {
        weight.saturating_sub(WEIGHT_STEP).max(WEIGHT_MIN)
    }
}

/// Whether the quick button at `index` is the weight in use. A weight between
/// the presets (say 450) lights none of them.
pub fn weight_preset_active(weight: u16, index: usize) -> bool {
    WEIGHT_PRESETS.get(index).is_some_and(|&w| w == weight)
}

/// Whether punctuation trim is enabled (0: 开, 1: 关).
pub fn trim_is_on(index: usize) -> bool {
    index == 0
}

/// Room kept around a row label, in reference pixels.
const LABEL_GUTTER: i32 = 24;

/// Room kept around a chip label, in reference pixels.
const CHIP_GUTTER: i32 = 24;

/// The least room a chip keeps between its label and its border, in
/// reference pixels.
const CHIP_MIN_PAD: i32 = 16;

/// The least room a row label keeps between its text and the edge of its
/// box, in reference pixels. It is generous because a label measured on a
/// coarse panel is rounded up to whole reference pixels.
const LABEL_MIN_PAD: i32 = 16;

/// Room left for the rounding of the density scaling, in reference pixels.
const BUDGET_SLACK: i32 = 4;

/// Gap between two chips of the same group, in reference pixels.
const CHIP_GAP: i32 = 10;

/// Measures text for the sheet.
///
/// The layout shapes text when it draws, but the sheet has to know how wide
/// a label is before it can share a row out. The widths come from the text
/// engine and are given in reference pixels, the unit the tree is built in.
struct Measure<'a> {
    text: &'a mut TextEngine,
    /// Native pixels per reference pixel.
    density: f32,
}

impl Measure<'_> {
    /// The width of `s` in reference pixels.
    ///
    /// A font that has no glyph for the text measures it as nothing, so the
    /// width falls back to a conservative estimate: wide characters take a
    /// full em and Latin letters five eighths of one.
    fn width(&mut self, s: &str, style: &TextStyle) -> i32 {
        let em = (style.size / self.density).ceil() as i32;
        let estimate = estimated_text_width(s, em);
        if !self.text.covers(s, style) {
            return estimate;
        }
        let native = self.text.measure(s, style);
        ((native / self.density).ceil() as i32).max(estimate)
    }
}

/// Whether `c` takes a full em in the UI font: the CJK scripts, Hangul and
/// the fullwidth forms.
fn is_wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD)
}

/// A conservative width for `text` at `em` reference pixels.
fn estimated_text_width(text: &str, em: i32) -> i32 {
    text.chars()
        .map(|c| {
            if is_wide(c) {
                em
            } else if c == ' ' {
                em * 3 / 10
            } else {
                em * 5 / 8
            }
        })
        .sum()
}

/// The widths a group of chips needs for its labels.
///
/// `hard` is the width every chip needs for its label and `pref` the width
/// it would like to have, both in reference pixels.
fn chip_group_widths<S: AsRef<str>>(
    m: &mut Measure,
    st: &Styles,
    names: &[S],
    selected: usize,
) -> (Vec<i32>, Vec<i32>) {
    let mut hard = Vec::new();
    let mut pref = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let mut style = st.font_xs();
        if i == selected {
            style = style.bold();
        }
        let w = m.width(name.as_ref(), &style);
        hard.push(w + CHIP_MIN_PAD);
        pref.push(w + CHIP_GUTTER);
    }
    (hard, pref)
}

/// The flex weights for a group of chips.
///
/// `hard` is the width every chip needs for its label and `pref` the width
/// it would like to have, both in reference pixels; `free` is the width the
/// group has. The chips share the group equally when an equal share is wide
/// enough for every label, and in the width of their labels when it is not,
/// so that no label runs over its neighbour. `None` means the group needs a
/// line of its own.
fn chip_weights(
    hard: &[i32],
    pref: &[i32],
    free: i32,
    slots: i32,
    allow_equal: bool,
) -> Option<Vec<u16>> {
    let n = hard.len();
    if n == 0 {
        return Some(Vec::new());
    }
    let equal = free / slots.max(1);
    if allow_equal && hard.iter().all(|&w| w <= equal) {
        return Some(vec![1; n]);
    }
    if pref.iter().sum::<i32>() + BUDGET_SLACK > free {
        return None;
    }
    Some(
        pref.iter()
            .map(|&w| w.clamp(1, u16::MAX as i32) as u16)
            .collect(),
    )
}

/// Gap between the two stacked lines of a compact row, in reference pixels.
const STACK_GAP: i32 = 12;

/// Chip styling properties: (border_width, border_color, bg_color, fg_color, is_bold).
pub fn chip_style(active: bool) -> (i32, u8, u8, u8, bool) {
    if active {
        (0, INK, INK, PAPER, true)
    } else {
        (2, INK, PAPER, INK, false)
    }
}

// -----------------------------------------------------------------------------
// UI Construction
// -----------------------------------------------------------------------------

/// Builds a styled chip button.
#[allow(clippy::too_many_arguments)]
fn chip_button(
    t: &mut Tree,
    st: &Styles,
    label: &str,
    action: ActionId,
    active: bool,
    width: Option<i32>,
    height: i32,
    flex: u16,
) -> NodeId {
    let (border_w, border_col, bg_col, fg_col, is_bold) = chip_style(active);
    let mut style = if is_bold {
        st.font_xs().bold()
    } else {
        st.font_xs()
    };
    style = style.gray(fg_col);

    let text = t.label(label, style);
    let center = t.align(0.5, 0.5, text);
    let mut node = Node::new(Kind::Fixed {
        w: width,
        h: Some(height),
    })
    .bg(bg_col)
    .border(border_w, border_col, 16)
    .action(action)
    .feedback(Feedback::Invert);

    if width.is_none() {
        node = node.flex(flex.max(1));
    }
    t.add(node, [center])
}

/// Unified bottom sheet / modal height: 46% of screen height in device pixels.
///
/// Keeps all reader bottom sheets (Typeset, Fixed Typeset, Translate, Dict)
/// anchored to a consistent sub-half-screen height across DPIs.
pub fn unified_sheet_height(screen_h: i32) -> i32 {
    (screen_h * 46 / 100).max(1)
}

/// Builds the minimalist horizontal tab bar with a 3px active underline,
/// 1px bottom hairline divider, and right-aligned `×` close button.
fn build_tab_bar(
    t: &mut Tree,
    st: &Styles,
    active: usize,
    tab_bar_h: i32,
    close_w: i32,
) -> (NodeId, NodeId) {
    let tab_labels = match aristotle_i18n::language() {
        lang if lang.starts_with("zh") => ["字体", "间距", "版式", "辅助"],
        lang if lang.starts_with("pl") => ["Czcionki", "Odstępy", "Układ", "Więcej"],
        _ => ["Fonts", "Spacing", "Layout", "More"],
    };
    let active = active.min(TAB_COUNT - 1);
    let inner_h = (tab_bar_h - 1).max(36);
    let label_h = (inner_h - 3).max(32);

    let mut row_children = Vec::with_capacity(TAB_COUNT + 2);
    for (i, label) in tab_labels.iter().enumerate() {
        let is_active = i == active;
        let style = if is_active {
            st.font_sm().bold().gray(INK)
        } else {
            st.font_sm().gray(INK_2)
        };
        let text = t.label(label, style);
        let centered = t.align(0.5, 0.5, text);
        let text_box = t.fixed(None, Some(label_h), Some(centered));
        let bar_col = if is_active { INK } else { CARD };
        let bar = t.add(
            Node::new(Kind::Fixed {
                w: None,
                h: Some(3),
            })
            .bg(bar_col),
            [],
        );
        let tab_col = t.add(
            Node::column(0)
                .cross(Cross::Stretch)
                .flex(1)
                .action(TAB_BASE + i as ActionId)
                .feedback(Feedback::Invert),
            [text_box, bar],
        );
        row_children.push(tab_col);
    }

    let close_text = t.label("×", st.font_base().bold().gray(INK));
    let close_center = t.align(0.5, 0.5, close_text);
    let close_btn = t.add(
        Node::new(Kind::Fixed {
            w: Some(close_w),
            h: Some(inner_h),
        })
        .action(action::COLLAPSE)
        .feedback(Feedback::Invert),
        [close_center],
    );
    row_children.push(close_btn);

    let tabs_row = t.add(Node::row(0).cross(Cross::Center), row_children);
    let divider = t.rule(1, INK_2);
    let tab_bar = t.add(Node::column(0).cross(Cross::Stretch), [tabs_row, divider]);
    (tab_bar, close_btn)
}

/// Builds a minimalist inline numeric stepper (`−  value  +`) without heavy boxes.
fn minimal_stepper(
    t: &mut Tree,
    st: &Styles,
    value_text: &str,
    down_action: ActionId,
    up_action: ActionId,
    step_btn_w: i32,
    value_w: i32,
    height: i32,
) -> NodeId {
    let step_btn = |t: &mut Tree, label: &str, act: ActionId| {
        let txt = t.label(label, st.font_sm().bold().gray(INK));
        let center = t.align(0.5, 0.5, txt);
        t.add(
            Node::new(Kind::Fixed {
                w: Some(step_btn_w),
                h: Some(height),
            })
            .action(act)
            .feedback(Feedback::Invert),
            [center],
        )
    };
    let val = t.label(value_text, st.font_xs().bold().gray(INK));
    let val_center = t.align(0.5, 0.5, val);
    let val_box = t.fixed(Some(value_w), Some(height), Some(val_center));
    let down = step_btn(t, "−", down_action);
    let up = step_btn(t, "+", up_action);
    let total_w = 2 * step_btn_w + value_w;
    let row = t.add(Node::row(0).cross(Cross::Center), [down, val_box, up]);
    t.add(
        Node::new(Kind::Fixed {
            w: Some(total_w),
            h: Some(height),
        })
        .bg(PAPER)
        .border(1, INK_2, 10),
        [row],
    )
}

/// Builds a pill toggle switch using `on_action` / `off_action`.
///
/// The visual pill stays proportional while the outer interactive node spans
/// the full row height and `120` ref px width for comfortable tapping.
fn toggle_switch(
    t: &mut Tree,
    st: &Styles,
    on: bool,
    on_action: ActionId,
    off_action: ActionId,
    height: i32,
) -> NodeId {
    let pill_h = (height * 60 / 100).clamp(56, 68);
    let pill_w = 120;
    let (bg, fg, label, act) = if on {
        (INK, PAPER, format!("{} ●", tr(Msg::TypesetOn)), off_action)
    } else {
        (
            PAPER,
            INK_2,
            format!("○ {}", tr(Msg::TypesetOff)),
            on_action,
        )
    };
    let txt = t.label(&label, st.font_xs().bold().gray(fg));
    let txt_center = t.align(0.5, 0.5, txt);
    let pill = t.add(
        Node::new(Kind::Fixed {
            w: Some(pill_w),
            h: Some(pill_h),
        })
        .bg(bg)
        .border(2, INK, pill_h / 2),
        [txt_center],
    );
    let pill_center = t.align(0.5, 0.5, pill);
    t.add(
        Node::new(Kind::Fixed {
            w: Some(pill_w),
            h: Some(height),
        })
        .action(act)
        .feedback(Feedback::Invert),
        [pill_center],
    )
}

/// Builds lightweight segmented choices inside a single subtle 1px container.
fn segmented_pills(
    t: &mut Tree,
    st: &Styles,
    names: &[&str],
    active_idx: usize,
    base_action: ActionId,
    weights: &[u16],
    height: i32,
) -> NodeId {
    let inner_h = (height - 8).max(32);
    let buttons: Vec<NodeId> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let active = i == active_idx;
            let (bg, fg, style) = if active {
                (INK, PAPER, st.font_xs().bold())
            } else {
                (PAPER, INK, st.font_xs())
            };
            let txt = t.label(name, style.gray(fg));
            let center = t.align(0.5, 0.5, txt);
            t.add(
                Node::new(Kind::Fixed {
                    w: None,
                    h: Some(inner_h),
                })
                .flex(weights.get(i).copied().unwrap_or(1).max(1))
                .bg(bg)
                .border(0, bg, 8)
                .action(base_action + i as ActionId)
                .feedback(Feedback::Invert),
                [center],
            )
        })
        .collect();
    let row = t.add(Node::row(8).cross(Cross::Center), buttons);
    let pad = t.pad(Insets::vh(4, 4), row);
    t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(height),
        })
        .flex(1)
        .bg(PAPER)
        .border(1, INK_2, 10),
        [pad],
    )
}

/// Greedily packs variable-width font chips into horizontal pages of width `avail_w`.
/// Guarantees at least one font per page even when a single name is wider than `avail_w`.
fn pack_font_pages(widths: &[i32], avail_w: i32, gap: i32) -> Vec<(usize, usize)> {
    if widths.is_empty() {
        return vec![(0, 0)];
    }
    let avail = avail_w.max(1);
    let mut pages = Vec::new();
    let mut start = 0;
    while start < widths.len() {
        let mut used = widths[start].min(avail);
        let mut end = start + 1;
        while end < widths.len() {
            let next_w = widths[end].min(avail);
            if used + gap + next_w <= avail {
                used += gap + next_w;
                end += 1;
            } else {
                break;
            }
        }
        pages.push((start, end));
        start = end;
    }
    pages
}

/// Computes the dynamic-width font page index containing `selected`,
/// matching the greedy packing in [`build_typeset_screen_for_size`] + [`compact_font_row`].
pub fn font_page_for_selection(
    text: &mut TextEngine,
    st: &Styles,
    size: Size,
    fonts: &[FontOption],
    selected: usize,
    localize: bool,
) -> usize {
    if fonts.len() <= 1 || selected >= fonts.len() {
        return 0;
    }
    let dpi = st.density.dpi() as f32;
    let spec = TypesetSpec::for_size(size, st.density);
    let compact = spec.compact;
    let landscape = size.w > size.h;
    let reference_width = (size.w as f32 * 300.0 / dpi).round() as i32;
    let natural_width = (reference_width - 2 * spec.sheet_pad_x).max(1);
    let content_width = if spec.max_content_w > 0 {
        natural_width.min(spec.max_content_w)
    } else {
        natural_width
    };
    let pad_x = ((reference_width - content_width) / 2).max(0);
    let mut m = Measure {
        text,
        density: dpi / 300.0,
    };
    let label_width = |m: &mut Measure, label: &str, regular: i32| -> i32 {
        let needed = m.width(label, &st.font_xs());
        if compact {
            (needed + LABEL_GUTTER).min(content_width / 2).max(1)
        } else {
            regular.max(needed + LABEL_MIN_PAD).min(content_width)
        }
    };
    let font_lw = label_width(&mut m, tr(Msg::MenuFontCjk), 88)
        .max(label_width(&mut m, tr(Msg::MenuFontLatin), 88));
    let strip_avail_w = (reference_width - pad_x * 2 - font_lw - 12).max(240);
    let chip_gap = 8;
    let nav_btn_w = if landscape { 80 } else { 92 };
    let bold_style = st.font_xs().bold();
    let chip_widths: Vec<i32> = fonts
        .iter()
        .map(|font| {
            let raw_name = if localize {
                display_font_name(&font.name)
            } else {
                font.name.as_str()
            };
            (m.width(raw_name, &bold_style) + 32).max(84)
        })
        .collect();
    let total_all_w: i32 =
        chip_widths.iter().sum::<i32>() + chip_gap * (chip_widths.len() as i32 - 1);
    let pages = if total_all_w <= strip_avail_w {
        vec![(0, fonts.len())]
    } else {
        let nav_overhead = nav_btn_w * 2 + 44 + chip_gap * 4;
        let avail = (strip_avail_w - nav_overhead).max(120);
        pack_font_pages(&chip_widths, avail, chip_gap)
    };
    pages
        .iter()
        .position(|&(start, end)| (start..end).contains(&selected))
        .unwrap_or(0)
}

/// Builds a compact 1-row font selector with content-sized boxes and inline `‹ 1/N ›` pagination.
#[allow(clippy::too_many_arguments)]
fn compact_font_row(
    t: &mut Tree,
    st: &Styles,
    m: &mut Measure,
    label_text: &str,
    label_w: i32,
    fonts: &[FontOption],
    selected: usize,
    page: usize,
    strip_avail_w: i32,
    page_store: &std::sync::atomic::AtomicUsize,
    localize: bool,
    font_base_action: ActionId,
    prev_action: ActionId,
    next_action: ActionId,
    nav_btn_w: i32,
    height: i32,
) -> NodeId {
    let lbl = t.label(label_text, st.font_xs().gray(INK_2));
    let lbl_align = t.align(0.0, 0.5, lbl);
    let lbl_box = t.fixed(Some(label_w), Some(height), Some(lbl_align));

    let chip_gap = 8;
    let bold_style = st.font_xs().bold();
    let chip_widths: Vec<i32> = fonts
        .iter()
        .map(|font| {
            let raw_name = if localize {
                display_font_name(&font.name)
            } else {
                font.name.as_str()
            };
            (m.width(raw_name, &bold_style) + 32).max(84)
        })
        .collect();

    let total_all_w: i32 = if chip_widths.is_empty() {
        0
    } else {
        chip_widths.iter().sum::<i32>() + chip_gap * (chip_widths.len() as i32 - 1)
    };
    let (multi, page_avail_w, pages) = if total_all_w <= strip_avail_w || fonts.len() <= 1 {
        (false, strip_avail_w.max(120), vec![(0, fonts.len())])
    } else {
        let nav_overhead = nav_btn_w * 2 + 44 + chip_gap * 4;
        let avail = (strip_avail_w - nav_overhead).max(120);
        let packed = pack_font_pages(&chip_widths, avail, chip_gap);
        (packed.len() > 1, avail, packed)
    };
    let total_pages = pages.len().max(1);
    page_store.store(total_pages, std::sync::atomic::Ordering::Relaxed);
    let page = page.min(total_pages - 1);
    let (start, end) = pages[page];
    let has_prev = multi && page > 0;
    let has_next = multi && page + 1 < total_pages;

    let mut strip_children = Vec::new();
    if multi {
        let fg = if has_prev { INK } else { INK_2 };
        let prev_txt = t.label("‹", st.font_sm().bold().gray(fg));
        let prev_center = t.align(0.5, 0.5, prev_txt);
        let mut prev_node = Node::new(Kind::Fixed {
            w: Some(nav_btn_w),
            h: Some(height),
        });
        if has_prev {
            prev_node = prev_node.action(prev_action).feedback(Feedback::Invert);
        }
        strip_children.push(t.add(prev_node, [prev_center]));
    }

    for (i, font) in fonts.iter().enumerate().skip(start).take(end - start) {
        let active = i == selected;
        let raw_name = if localize {
            display_font_name(&font.name)
        } else {
            font.name.as_str()
        };
        let (bg, border_w, border_col, fg, style) = if active {
            (INK, 0, INK, PAPER, st.font_xs().bold())
        } else {
            (PAPER, 1, INK_2, INK, st.font_xs())
        };
        let txt = t.label(raw_name, style.gray(fg));
        let center = t.align(0.5, 0.5, txt);
        let pad = t.pad(Insets::vh(0, 12), center);
        let chip_w = chip_widths[i].min(page_avail_w);
        strip_children.push(
            t.add(
                Node::new(Kind::Fixed {
                    w: Some(chip_w),
                    h: Some(height),
                })
                .bg(bg)
                .border(border_w, border_col, 10)
                .action(font_base_action + i as ActionId)
                .feedback(Feedback::Invert),
                [pad],
            ),
        );
    }

    strip_children.push(t.spacer(1));

    if multi {
        let pager = t.label(
            &format!("{}/{}", page + 1, total_pages),
            st.font_xs().gray(INK_2),
        );
        let pager_align = t.align(0.5, 0.5, pager);
        strip_children.push(t.fixed(Some(44), Some(height), Some(pager_align)));

        let fg = if has_next { INK } else { INK_2 };
        let next_txt = t.label("›", st.font_sm().bold().gray(fg));
        let next_center = t.align(0.5, 0.5, next_txt);
        let mut next_node = Node::new(Kind::Fixed {
            w: Some(nav_btn_w),
            h: Some(height),
        });
        if has_next {
            next_node = next_node.action(next_action).feedback(Feedback::Invert);
        }
        strip_children.push(t.add(next_node, [next_center]));
    }

    let strip = t.add(Node::row(chip_gap).cross(Cross::Center).flex(1), strip_children);
    t.add(Node::row(12).cross(Cross::Center), [lbl_box, strip])
}

/// Builds the typeset screen tree according to `ReaderTypeset.dc.html`.
///
/// This is the reference-panel variant; callers that know the panel's native
/// size use [`build_typeset_screen_for_size`].
pub fn build_typeset_screen(
    t: &mut Tree,
    text: &mut TextEngine,
    st: &Styles,
    v: &TypesetView,
) -> (NodeId, TypesetIds) {
    let size = Size::new(st.density.px(SCREEN_WIDTH), st.density.px(SCREEN_HEIGHT));
    build_typeset_screen_for_size(t, text, st, v, size)
}

/// Builds the typeset screen for a panel of `size` native pixels.
///
/// The rows of the sheet share the panel width, so every label and every
/// chip has to fit the share it is given. The widths of the labels are
/// measured with the text engine and budgeted in reference pixels; a chip
/// group that does not fit beside its label takes a line of its own.
pub fn build_typeset_screen_for_size(
    t: &mut Tree,
    text: &mut TextEngine,
    st: &Styles,
    v: &TypesetView,
    size: Size,
) -> (NodeId, TypesetIds) {
    if v.fixed_layout {
        return build_fixed_typeset_screen(t, text, st, v, size);
    }
    let dpi = st.density.dpi() as f32;
    // The tree will scale reference pixels by the density after the screen is
    // built (`Ui::set_tree_with`); the budget works on the reference width
    // the panel will have at that density.
    // The layout mode comes from the panel's family, not from its native
    // width: a 600 x 800 Kindle and a 758 x 1024 Paperwhite are the same
    // physical 6-inch page, and the reference-pixel layout is the same too.
    let spec = TypesetSpec::for_size(size, st.density);
    let compact = spec.compact;
    let reference_width = (size.w as f32 * 300.0 / dpi).round() as i32;
    let natural_width = (reference_width - 2 * spec.sheet_pad_x).max(1);
    let content_width = if spec.max_content_w > 0 {
        natural_width.min(spec.max_content_w)
    } else {
        natural_width
    };
    let pad_x = ((reference_width - content_width) / 2).max(0);
    let fonts_per_page = spec.fonts_per_page.max(1);
    let mut m = Measure {
        text,
        density: dpi / 300.0,
    };
    // The width of a row label. A narrow panel gives the label the room its
    // text needs; a reference panel keeps the width it has always had, as
    // long as its text fits in it.
    let label_width = |m: &mut Measure, label: &str, regular: i32| -> i32 {
        let needed = m.width(label, &st.font_xs());
        if compact {
            (needed + LABEL_GUTTER).min(content_width / 2).max(1)
        } else {
            regular.max(needed + LABEL_MIN_PAD).min(content_width)
        }
    };

    // 1. Top header (height 96, padding 0 88)
    let header_text = format!("{} · {}", v.author, v.title);
    let header_label = t.label(&header_text, st.font_xs().gray(INK_2));
    let header_align = t.align(0.0, 0.5, header_label);
    let header_pad = t.pad(Insets::vh(0, pad_x), header_align);
    let top_bar = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(spec.top_bar_h),
        })
        .action(action::COLLAPSE)
        .feedback(Feedback::None),
        [header_pad],
    );

    // 2. Middle preview area
    let preview_pad_px = if v.preview_image.is_some() {
        0
    } else {
        i32::from(margin_ref_px_clamped(v.margin_ref_px))
    };
    let preview_title = t.label(tr(Msg::TypesetPreviewTitle), st.font_xs().gray(INK_2));
    let gap_14 = t.gap_pixels(1, 14);

    let is_trad = script_is_traditional(v.script_index);
    let p1_text = if is_trad {
        "說話周瑞家的送了劉姥姥去後，便上來回王夫人話，誰知王夫人不在上房。問丫鬟們，方知往薛姨媽那邊說話兒去了。"
    } else {
        "话说周瑞家的送了刘姥姥去后，便上来回王夫人话，谁知王夫人不在上房。问丫鬟们，方知往薛姨妈那边说话儿去了。"
    };

    let preview_font = v
        .cjk_fonts
        .get(v.selected_cjk_font)
        .map(|f| f.sample_font)
        .unwrap_or(FamilyId(0));
    let font_px = font_size_preview_px(v.font_size_half_pt);
    let leading_ratio = spacing_ratio_from_pct(v.spacing_pct);

    let mut body_style = st.font_px(font_px).line_height(leading_ratio);
    body_style.family = preview_font;

    let indent_px = (font_px as f32) * indent_em_from_tenths(v.indent_tenths);

    let mut p1_para = Paragraph::plain(p1_text, body_style, Align::Justify);
    p1_para.style.indent = indent_px;
    p1_para.style.max_lines = Some(spec.preview_lines);
    let p1_node = t.text(p1_para);
    let sample_node = match &v.preview_image {
        Some(image) => {
            let image = t.custom(PreviewSample {
                image: image.clone(),
            });
            t.align(0.5, 0.0, image)
        }
        None => p1_node,
    };

    // A panel without a live preview has no room for both the sample and
    // every control: the sheet takes the screen, and the preview area is kept
    // as the empty part above it that closes the sheet.
    let preview_area = if !spec.preview || size.w > size.h {
        t.add(
            Node::column(0)
                .flex(1)
                .action(action::COLLAPSE)
                .feedback(Feedback::None),
            [],
        )
    } else {
        let preview_content = t.add(
            Node::column(0).cross(Cross::Stretch),
            [preview_title, gap_14, sample_node],
        );
        let preview_pad = t.pad(
            Insets::new(8, preview_pad_px, 0, preview_pad_px),
            preview_content,
        );
        t.add(
            Node::column(0)
                .flex(1)
                .action(action::COLLAPSE)
                .feedback(Feedback::None),
            [preview_pad],
        )
    };

    // 3. Bottom sheet (unified 46% screen height, 4 sub-menu tabs, comfortable touch targets)
    let reference_height = (size.h as f32 * 300.0 / dpi).round() as i32;
    let sheet_h_dev = unified_sheet_height(size.h);
    let sheet_h_ref = (sheet_h_dev as f32 * 300.0 / dpi).round() as i32;
    let landscape = size.w > size.h;
    let large_portrait = !landscape && reference_height >= 1600;

    let top_pad = if landscape {
        12
    } else if large_portrait {
        20
    } else {
        16
    };
    let bottom_pad = if landscape {
        14
    } else if large_portrait {
        24
    } else {
        20
    };
    let tab_bar_h = if landscape { 80 } else { 96 };
    let close_btn_w = if landscape { 88 } else { 100 };
    let row_gap_px = if landscape {
        14
    } else if large_portrait {
        22
    } else {
        18
    };
    let row_h = if landscape {
        // Reserve 44 ref px for the optional embedded-font hint in landscape.
        let avail = (sheet_h_ref - top_pad - bottom_pad - tab_bar_h - 4 * row_gap_px - 44) / 4;
        avail.clamp(72, 96)
    } else if large_portrait {
        106
    } else {
        96
    };
    let step_btn_w = if landscape { 80 } else { 96 };
    let font_nav_w = if landscape { 80 } else { 92 };
    let stepper_value_w = if compact { 96 } else { 104 };
    let col_gap = if compact { 16 } else { 24 };
    let tab = active_tab();

    let (tab_bar, collapse_btn) = build_tab_bar(t, st, tab, tab_bar_h, close_btn_w);

    let make_row_label = |t: &mut Tree, text: &str, width: i32| {
        let l = t.label(text, st.font_xs().gray(INK_2));
        let a = t.align(0.0, 0.5, l);
        t.fixed(Some(width), Some(row_h), Some(a))
    };

    let stepper_row_item =
        |t: &mut Tree, m: &mut Measure, label: &str, value: &str, down: ActionId, up: ActionId| {
            let lw = label_width(m, label, 88);
            let lbl = make_row_label(t, label, lw);
            let sp = t.spacer(1);
            let val_w = stepper_value_w.max(m.width(value, &st.font_xs().bold()) + 20);
            let stp = minimal_stepper(t, st, value, down, up, step_btn_w, val_w, row_h);
            t.add(Node::row(8).cross(Cross::Center).flex(1), [lbl, sp, stp])
        };

    let tab_rows: Vec<NodeId> = match tab {
        0 => {
            // Tab 0: 字体 (中/西文字体 + 字号/字重步进 + 书内字体开关 + 添加字体 + 精排提示)
            let cjk_lbl = tr(Msg::MenuFontCjk);
            let latin_lbl = tr(Msg::MenuFontLatin);
            let font_lw = label_width(&mut m, cjk_lbl, 88).max(label_width(&mut m, latin_lbl, 88));
            let _ = fonts_per_page;
            let reference_width = (size.w as f32 * 300.0 / dpi).round() as i32;
            let strip_avail_w = (reference_width - pad_x * 2 - font_lw - 12).max(240);
            let cjk_row = compact_font_row(
                t,
                st,
                &mut m,
                cjk_lbl,
                font_lw,
                &v.cjk_fonts,
                v.selected_cjk_font,
                v.cjk_page,
                strip_avail_w,
                &LAST_CJK_FONT_PAGES,
                true,
                action::CJK_FONT_BASE,
                action::PREV_CJK_PAGE,
                action::NEXT_CJK_PAGE,
                font_nav_w,
                row_h,
            );
            let latin_row = compact_font_row(
                t,
                st,
                &mut m,
                latin_lbl,
                font_lw,
                &v.latin_fonts,
                v.selected_latin_font,
                v.latin_page,
                strip_avail_w,
                &LAST_LATIN_FONT_PAGES,
                false,
                action::LATIN_FONT_BASE,
                action::PREV_LATIN_PAGE,
                action::NEXT_LATIN_PAGE,
                font_nav_w,
                row_h,
            );
            let size_item = stepper_row_item(
                t,
                &mut m,
                tr(Msg::MenuSize),
                &format_font_size_half_pt(v.font_size_half_pt),
                action::SIZE_DOWN,
                action::SIZE_UP,
            );
            let weight_item = stepper_row_item(
                t,
                &mut m,
                tr(Msg::TypesetWeight),
                &weight_clamped(v.font_weight).to_string(),
                action::WEIGHT_DOWN,
                action::WEIGHT_UP,
            );
            let size_weight_row = t.add(
                Node::row(col_gap).cross(Cross::Center),
                [size_item, weight_item],
            );

            let embed_lbl_text = tr(Msg::TypesetEmbeddedFonts);
            let embed_lw = label_width(&mut m, embed_lbl_text, 100);
            let embed_lbl = make_row_label(t, embed_lbl_text, embed_lw);
            let embed_switch = toggle_switch(
                t,
                st,
                v.embedded_fonts,
                action::EMBEDDED_FONTS_BASE,
                action::EMBEDDED_FONTS_BASE + 1,
                row_h,
            );
            let add_font_h = if landscape { row_h } else { row_h.max(96) };
            let add_font_text = tr(Msg::ReaderFontAdd);
            let add_font_w = 160.max(m.width(add_font_text, &st.font_xs().bold()) + 32);
            let add_lbl = t.label(add_font_text, st.font_xs().bold().gray(INK));
            let add_center = t.align(0.5, 0.5, add_lbl);
            let add_btn = t.add(
                Node::new(Kind::Fixed {
                    w: Some(add_font_w),
                    h: Some(add_font_h),
                })
                .bg(PAPER)
                .border(1, INK_2, 10)
                .action(action::ADD_FONT)
                .feedback(Feedback::Invert),
                [add_center],
            );
            let embed_sp = t.spacer(1);
            let embed_row = t.add(
                Node::row(12).cross(Cross::Center),
                [embed_lbl, embed_switch, embed_sp, add_btn],
            );

            let mut rows = vec![cjk_row, latin_row, size_weight_row, embed_row];
            if v.fine_typesetting && v.embedded_fonts {
                let hint_text = match aristotle_i18n::language() {
                    lang if lang.starts_with("zh") => "已使用书内字体，关闭可自定义",
                    _ => "Using book embedded fonts; turn off to customize",
                };
                let hint = t.label(hint_text, st.font_xs().gray(INK_2));
                rows.push(hint);
            }
            rows
        }
        1 => {
            // Tab 1: 间距 (行距 + 页边距 + 首行缩进 + 段间距 + 字距)
            let spacing_item = stepper_row_item(
                t,
                &mut m,
                tr(Msg::MenuSpacing),
                &format_spacing_pct(v.spacing_pct),
                action::SPACING_DOWN,
                action::SPACING_UP,
            );
            let margin_item = stepper_row_item(
                t,
                &mut m,
                tr(Msg::MenuMargins),
                &format_margin_ref_px(v.margin_ref_px),
                action::MARGIN_DOWN,
                action::MARGIN_UP,
            );
            let row1 = t.add(
                Node::row(col_gap).cross(Cross::Center),
                [spacing_item, margin_item],
            );

            let indent_item = stepper_row_item(
                t,
                &mut m,
                tr(Msg::TypesetIndent),
                &format_indent_tenths(v.indent_tenths),
                action::INDENT_DOWN,
                action::INDENT_UP,
            );
            let gap_item = stepper_row_item(
                t,
                &mut m,
                tr(Msg::TypesetGap),
                &format_gap_tenths(v.gap_tenths),
                action::GAP_DOWN,
                action::GAP_UP,
            );
            let row2 = t.add(
                Node::row(col_gap).cross(Cross::Center),
                [indent_item, gap_item],
            );

            let letter_text = match aristotle_i18n::language() {
                lang if lang.starts_with("zh") => "字距",
                lang if lang.starts_with("pl") => "Odstęp",
                _ => "Tracking",
            };
            let letter_item = stepper_row_item(
                t,
                &mut m,
                letter_text,
                &format_letter_spacing_hundredths(active_letter_spacing_hundredths()),
                action::LETTER_SPACING_DOWN,
                action::LETTER_SPACING_UP,
            );
            let empty_col = t.spacer(1);
            let row3 = t.add(
                Node::row(col_gap).cross(Cross::Center),
                [letter_item, empty_col],
            );
            vec![row1, row2, row3]
        }
        2 => {
            // Tab 2: 版式 (精排开关 + 黑白模式开关 + 排版方向 + 简繁转换 + 屏幕方向)
            let fine_lbl_text = tr(Msg::TypesetFine);
            let fine_lw = label_width(&mut m, fine_lbl_text, 88);
            let fine_lbl = make_row_label(t, fine_lbl_text, fine_lw);
            let fine_sw = toggle_switch(
                t,
                st,
                v.fine_typesetting,
                action::FINE_BASE,
                action::FINE_BASE + 1,
                row_h,
            );
            let fine_sp = t.spacer(1);
            let fine_col = t.add(
                Node::row(8).cross(Cross::Center).flex(1),
                [fine_lbl, fine_sp, fine_sw],
            );

            let bw_lbl_text = tr(Msg::TypesetBwEnhance);
            let bw_lw = label_width(&mut m, bw_lbl_text, 88);
            let bw_lbl = make_row_label(t, bw_lbl_text, bw_lw);
            let bw_sw = toggle_switch(
                t,
                st,
                v.bw_enhance,
                action::BW_BASE,
                action::BW_BASE + 1,
                row_h,
            );
            let bw_sp = t.spacer(1);
            let bw_col = t.add(
                Node::row(8).cross(Cross::Center).flex(1),
                [bw_lbl, bw_sp, bw_sw],
            );
            let row1 = t.add(Node::row(col_gap).cross(Cross::Center), [fine_col, bw_col]);

            let writing_text = tr(Msg::TypesetWritingMode);
            let writing_lw = label_width(&mut m, writing_text, 120);
            let writing_lbl = make_row_label(t, writing_text, writing_lw);
            let writing_names = [tr(Msg::TypesetHorizontal), tr(Msg::TypesetVertical)];
            let writing_seg = segmented_pills(
                t,
                st,
                &writing_names,
                writing_mode_index(v.writing_mode),
                action::WRITING_MODE_BASE,
                &[1, 1],
                row_h,
            );
            let row2 = t.add(
                Node::row(12).cross(Cross::Center),
                [writing_lbl, writing_seg],
            );

            let script_text = tr(Msg::TypesetScript);
            let script_lw = label_width(&mut m, script_text, 120);
            let script_lbl = make_row_label(t, script_text, script_lw);
            let script_names = [
                tr(Msg::TypesetScriptSimplified),
                tr(Msg::TypesetScriptTraditional),
            ];
            let script_seg = segmented_pills(
                t,
                st,
                &script_names,
                v.script_index.min(1),
                action::SCRIPT_BASE,
                &[1, 1],
                row_h,
            );
            let row3 = t.add(Node::row(12).cross(Cross::Center), [script_lbl, script_seg]);

            let orient_text = tr(Msg::DeviceSettingsHwOrientation);
            let orient_lw = label_width(&mut m, orient_text, 120);
            let orient_lbl = make_row_label(t, orient_text, orient_lw);
            let orient_names = if aristotle_i18n::language().starts_with("zh") {
                ["竖 0°", "倒 180°", "横 90°", "横 270°"]
            } else {
                ["0°", "180°", "90°", "270°"]
            };
            let orient_idx = v.orientation.min(orient_names.len() - 1);
            let orient_seg = segmented_pills(
                t,
                st,
                &orient_names,
                orient_idx,
                action::ORIENTATION_BASE,
                &[1, 1, 1, 1],
                row_h,
            );
            let row4 = t.add(Node::row(12).cross(Cross::Center), [orient_lbl, orient_seg]);
            vec![row1, row2, row3, row4]
        }
        _ => {
            // Tab 3: 辅助 (文字下划线样式/范围 + 添加字体入口)
            let underline_text = tr(Msg::TypesetUnderline);
            let underline_lw = label_width(&mut m, underline_text, 120);
            let underline_lbl = make_row_label(t, underline_text, underline_lw);
            let underline_names = [
                tr(Msg::TypesetUnderlineOff),
                tr(Msg::TypesetUnderlineSolid),
                tr(Msg::TypesetUnderlineDotted),
            ];
            let underline_seg = segmented_pills(
                t,
                st,
                &underline_names,
                underline_index(v.underline_index),
                action::UNDERLINE_BASE,
                &[1, 1, 1],
                row_h,
            );
            let row1 = t.add(
                Node::row(12).cross(Cross::Center),
                [underline_lbl, underline_seg],
            );

            let scope_text = tr(Msg::TypesetUnderlineScope);
            let scope_lw = label_width(&mut m, scope_text, 120);
            let scope_lbl = make_row_label(t, scope_text, scope_lw);
            let scope_names = [tr(Msg::TypesetScopeText), tr(Msg::TypesetScopeFull)];
            let scope_seg = segmented_pills(
                t,
                st,
                &scope_names,
                underline_scope_index(v.underline_scope),
                action::UNDERLINE_SCOPE_BASE,
                &[1, 1],
                row_h,
            );
            let row2 = t.add(Node::row(12).cross(Cross::Center), [scope_lbl, scope_seg]);

            let add_font_h = if landscape { row_h } else { row_h.max(96) };
            let add_font_text = tr(Msg::ReaderFontAdd);
            let add_lbl = t.label(add_font_text, st.font_xs().bold().gray(INK));
            let add_arrow = t.label("›", st.font_sm().bold().gray(INK_2));
            let add_sp = t.spacer(1);
            let add_inner = t.add(
                Node::row(8).cross(Cross::Center),
                [add_lbl, add_sp, add_arrow],
            );
            let add_pad = t.pad(Insets::vh(0, 16), add_inner);
            let row3 = t.add(
                Node::new(Kind::Fixed {
                    w: None,
                    h: Some(add_font_h),
                })
                .bg(PAPER)
                .border(1, INK_2, 10)
                .action(action::ADD_FONT)
                .feedback(Feedback::Invert),
                [add_pad],
            );
            vec![row1, row2, row3]
        }
    };

    let mut sheet_children = Vec::with_capacity(tab_rows.len() * 2 + 2);
    sheet_children.push(tab_bar);
    for row in tab_rows {
        sheet_children.push(t.gap(1, row_gap_px));
        sheet_children.push(row);
    }
    sheet_children.push(t.spacer(1));
    let sheet_content = t.add(
        Node::column(0).cross(Cross::Stretch).flex(1),
        sheet_children,
    );
    let sheet_pad = t.pad(
        Insets::new(top_pad, pad_x, bottom_pad, pad_x),
        sheet_content,
    );
    let sheet_pad_wrap = t.add(Node::column(0).cross(Cross::Stretch).flex(1), [sheet_pad]);
    let sheet_bg = t.add(
        Node::column(0).bg(CARD).top_border(0, CARD, 32).flex(1),
        [sheet_pad_wrap],
    );
    let sheet_node = t.fixed_pixels(None, Some(sheet_h_dev), Some(sheet_bg));

    // Full screen layout: column of [top_bar, preview_area, sheet_node]
    let root = t.add(
        Node::column(0).cross(Cross::Stretch).bg(PAPER),
        [top_bar, preview_area, sheet_node],
    );

    let ids = TypesetIds {
        root,
        collapse: collapse_btn,
        preview: preview_area,
    };

    (root, ids)
}

/// Builds the fixed-layout / comic (CBZ, PDF) settings bottom sheet.
///
/// Replaces reflowable typography controls with fit mode, page-turn direction
/// (LTR / RTL manga), fullscreen, auto-crop, landscape spread splitting,
/// night-mode artwork preservation, and per-book screen orientation.
fn build_fixed_typeset_screen(
    t: &mut Tree,
    text: &mut TextEngine,
    st: &Styles,
    v: &TypesetView,
    size: Size,
) -> (NodeId, TypesetIds) {
    let dpi = st.density.dpi() as f32;
    let spec = TypesetSpec::for_size(size, st.density);
    let compact = spec.compact;
    let compact_vert = compact
        || size.w > size.h
        || (size.h <= 1500 && !aristotle_i18n::language().starts_with("zh"));
    let reference_width = (size.w as f32 * 300.0 / dpi).round() as i32;
    let natural_width = (reference_width - 2 * spec.sheet_pad_x).max(1);
    let content_width = if spec.max_content_w > 0 {
        natural_width.min(spec.max_content_w)
    } else {
        natural_width
    };
    let pad_x = ((reference_width - content_width) / 2).max(0);
    let mut m = Measure {
        text,
        density: dpi / 300.0,
    };

    let label_width = |m: &mut Measure, label: &str, regular: i32| -> i32 {
        let needed = m.width(label, &st.font_xs());
        if compact {
            (needed + LABEL_GUTTER).min(content_width / 2).max(1)
        } else {
            regular.max(needed + LABEL_MIN_PAD).min(content_width)
        }
    };
    let chip_widths = |m: &mut Measure, label: &str, active: bool| -> (i32, i32) {
        let mut style = st.font_xs();
        if active {
            style = style.bold();
        }
        let w = m.width(label, &style);
        (w + CHIP_MIN_PAD, w + CHIP_GUTTER)
    };

    // 1. Top bar (book title, tap to collapse).
    let header_text = if v.author.is_empty() {
        v.title.clone()
    } else {
        format!("{} · {}", v.author, v.title)
    };
    let header_label = t.label(&header_text, st.font_xs().gray(INK_2));
    let header_align = t.align(0.0, 0.5, header_label);
    let header_pad = t.pad(Insets::vh(0, pad_x), header_align);
    let top_bar = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(spec.top_bar_h),
        })
        .action(action::COLLAPSE)
        .feedback(Feedback::None),
        [header_pad],
    );

    // 2. Empty tap-to-close area above the bottom sheet.
    let preview_area = t.add(
        Node::column(0)
            .flex(1)
            .action(action::COLLAPSE)
            .feedback(Feedback::None),
        [],
    );

    // 3. Sheet header: "漫画与版式" + "收起".
    let reference_height = (size.h as f32 * 300.0 / dpi).round() as i32;
    let sheet_h_dev = unified_sheet_height(size.h);
    let sheet_h_ref = (sheet_h_dev as f32 * 300.0 / dpi).round() as i32;
    let landscape = size.w > size.h;
    let large_portrait = !landscape && reference_height >= 1600;
    let fixed_top_pad = if landscape {
        12
    } else if large_portrait {
        18
    } else {
        12
    };
    let fixed_bottom_pad = if landscape {
        14
    } else if large_portrait {
        22
    } else {
        14
    };
    let hb = if landscape { 72 } else { 88 };
    let sheet_row_gap = if landscape { 14 } else { 20 };
    let chip_h = if landscape {
        let avail = (sheet_h_ref - fixed_top_pad - fixed_bottom_pad - hb - 5 * sheet_row_gap) / 5;
        avail.clamp(60, 88)
    } else if large_portrait {
        96
    } else {
        88
    };
    let header_h = if compact_vert {
        spec.font_header_h.min(34)
    } else {
        spec.font_header_h
    };

    let collapse_text = tr(Msg::TypesetCollapse);
    let collapse_btn = chip_button(t, st, collapse_text, action::COLLAPSE, false, None, hb, 1);
    let collapse_w = 140.max((chip_widths(&mut m, collapse_text, false).1 * 6 + 4) / 5);
    let collapse_fixed = t.fixed(Some(collapse_w), Some(hb), Some(collapse_btn));

    let sheet_title = t.label(tr(Msg::TypesetFixedTitle), st.font_base().bold());
    let header_spacer = t.spacer(1);
    let sheet_header_row = t.add(
        Node::row(0).cross(Cross::Center),
        [sheet_title, header_spacer, collapse_fixed],
    );

    let make_label = |t: &mut Tree, text: &str, width: i32| {
        let l = t.label(text, st.font_xs());
        let a = t.align(0.0, 0.5, l);
        t.fixed(Some(width), Some(chip_h), Some(a))
    };
    let make_stacked_label = |t: &mut Tree, text: &str| {
        let l = t.label(text, st.font_xs());
        let a = t.align(0.0, 0.5, l);
        t.fixed(None, Some(header_h), Some(a))
    };

    // Helper: single full-width label + chip group row (stacks on narrow panels).
    let build_choice_row = |t: &mut Tree,
                            m: &mut Measure,
                            label_text: &str,
                            regular_w: i32,
                            names: &[&str],
                            active: usize,
                            base_action: ActionId|
     -> NodeId {
        let lw = label_width(m, label_text, regular_w);
        let (hard, pref) = chip_group_widths(m, st, names, active);
        let gaps = CHIP_GAP * (names.len().saturating_sub(1) as i32);
        let beside_free = content_width - lw - 20 - gaps;
        let stacked =
            chip_weights(&hard, &pref, beside_free, names.len() as i32, !compact).is_none();
        let free = if stacked {
            content_width - gaps
        } else {
            beside_free
        };
        let weights = chip_weights(&hard, &pref, free, names.len() as i32, !compact)
            .unwrap_or_else(|| vec![1; names.len()]);
        let buttons: Vec<NodeId> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                chip_button(
                    t,
                    st,
                    name,
                    base_action + i as ActionId,
                    i == active,
                    None,
                    chip_h,
                    weights[i],
                )
            })
            .collect();
        let chips = t.add(Node::row(CHIP_GAP).flex(1), buttons);
        if stacked {
            let lbl = make_stacked_label(t, label_text);
            t.add(Node::column(8).cross(Cross::Stretch), [lbl, chips])
        } else {
            let lbl = make_label(t, label_text, lw);
            t.add(Node::row(20).cross(Cross::Center), [lbl, chips])
        }
    };

    // Helper: pair of boolean (On/Off) toggles sharing one row when both fit,
    // stacking vertically on narrow panels.
    let build_toggle_pair = |t: &mut Tree,
                             m: &mut Measure,
                             left_label: &str,
                             left_on: bool,
                             left_base: ActionId,
                             right_label: &str,
                             right_on: bool,
                             right_base: ActionId|
     -> NodeId {
        let on_off = [tr(Msg::TypesetOn), tr(Msg::TypesetOff)];
        let left_idx = if left_on { 0 } else { 1 };
        let right_idx = if right_on { 0 } else { 1 };
        let lw = label_width(m, left_label, 0);
        let rw = label_width(m, right_label, 0);
        let (l_hard, l_pref) = chip_group_widths(m, st, &on_off, left_idx);
        let (r_hard, r_pref) = chip_group_widths(m, st, &on_off, right_idx);

        let pair_gap = if compact { 10 } else { 16 };
        let lbl_gap = if compact { 8 } else { 12 };
        let cg = if compact { 8 } else { CHIP_GAP };
        let col_w = (content_width - pair_gap) / 2;
        let l_free = col_w - lw - lbl_gap - cg;
        let r_free = col_w - rw - lbl_gap - cg;
        let l_fit = chip_weights(&l_hard, &l_pref, l_free, 2, !compact);
        let r_fit = chip_weights(&r_hard, &r_pref, r_free, 2, !compact);

        if let (Some(lwts), Some(rwts)) = (l_fit, r_fit) {
            let mk_chips = |t: &mut Tree, base: ActionId, active: usize, wts: &[u16]| {
                let btns: Vec<NodeId> = on_off
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        chip_button(
                            t,
                            st,
                            name,
                            base + i as ActionId,
                            i == active,
                            None,
                            chip_h,
                            wts[i],
                        )
                    })
                    .collect();
                t.add(Node::row(cg).flex(1), btns)
            };
            let l_lbl = make_label(t, left_label, lw);
            let l_chips = mk_chips(t, left_base, left_idx, &lwts);
            let col_l = t.add(
                Node::row(lbl_gap).cross(Cross::Center).flex(1),
                [l_lbl, l_chips],
            );
            let r_lbl = make_label(t, right_label, rw);
            let r_chips = mk_chips(t, right_base, right_idx, &rwts);
            let col_r = t.add(
                Node::row(lbl_gap).cross(Cross::Center).flex(1),
                [r_lbl, r_chips],
            );
            t.add(Node::row(pair_gap).cross(Cross::Center), [col_l, col_r])
        } else {
            let mk_row =
                |t: &mut Tree, m: &mut Measure, lbl_text: &str, active: usize, base: ActionId| {
                    let lw = label_width(m, lbl_text, 160);
                    let (hard, pref) = chip_group_widths(m, st, &on_off, active);
                    let free = content_width - lw - 20 - CHIP_GAP;
                    let wts =
                        chip_weights(&hard, &pref, free, 2, !compact).unwrap_or_else(|| vec![1; 2]);
                    let btns: Vec<NodeId> = on_off
                        .iter()
                        .enumerate()
                        .map(|(i, name)| {
                            chip_button(
                                t,
                                st,
                                name,
                                base + i as ActionId,
                                i == active,
                                None,
                                chip_h,
                                wts[i],
                            )
                        })
                        .collect();
                    let chips = t.add(Node::row(CHIP_GAP).flex(1), btns);
                    let lbl = make_label(t, lbl_text, lw);
                    t.add(Node::row(20).cross(Cross::Center), [lbl, chips])
                };
            let row_l = mk_row(t, m, left_label, left_idx, left_base);
            let row_r = mk_row(t, m, right_label, right_idx, right_base);
            t.add(
                Node::column(STACK_GAP).cross(Cross::Stretch),
                [row_l, row_r],
            )
        }
    };

    // Row 1: 缩放 (适屏 / 适宽 / 适高).
    let fit_names = [
        tr(Msg::TypesetFitPage),
        tr(Msg::TypesetFitWidth),
        tr(Msg::TypesetFitHeight),
    ];
    let fit_row = build_choice_row(
        t,
        &mut m,
        tr(Msg::TypesetFitMode),
        140,
        &fit_names,
        v.fit_mode.min(2),
        action::FIT_MODE_BASE,
    );

    // Row 2: 翻页方向 (左 → 右 / 右 → 左 (日漫)).
    let dir_names = [tr(Msg::TypesetDirLtr), tr(Msg::TypesetDirRtl)];
    let dir_row = build_choice_row(
        t,
        &mut m,
        tr(Msg::TypesetPageDirection),
        140,
        &dir_names,
        v.page_direction.min(1),
        action::PAGE_DIR_BASE,
    );

    // Row 3: 全屏 + 自动裁边.
    let toggle_row_1 = build_toggle_pair(
        t,
        &mut m,
        tr(Msg::TypesetFullscreen),
        v.fullscreen,
        action::FULLSCREEN_BASE,
        tr(Msg::TypesetAutoCrop),
        v.auto_crop,
        action::AUTO_CROP_BASE,
    );

    // Row 4: 双页拆分 + 夜间原色.
    let toggle_row_2 = build_toggle_pair(
        t,
        &mut m,
        tr(Msg::TypesetSplitSpread),
        v.split_spread,
        action::SPLIT_SPREAD_BASE,
        tr(Msg::TypesetNightKeepImage),
        v.keep_images_in_night,
        action::NIGHT_KEEP_IMG_BASE,
    );

    // Row 5: 屏幕方向 (按书记忆).
    let orient_names = if aristotle_i18n::language().starts_with("zh") {
        ["竖 0°", "倒 180°", "横 90°", "横 270°"]
    } else {
        ["0°", "180°", "90°", "270°"]
    };
    let orient_row = build_choice_row(
        t,
        &mut m,
        tr(Msg::DeviceSettingsHwOrientation),
        140,
        &orient_names,
        v.orientation.min(3),
        action::ORIENTATION_BASE,
    );

    let g1 = t.gap(1, sheet_row_gap);
    let g2 = t.gap(1, sheet_row_gap);
    let g3 = t.gap(1, sheet_row_gap);
    let g4 = t.gap(1, sheet_row_gap);
    let g5 = t.gap(1, sheet_row_gap);
    let tail_sp = t.spacer(1);
    let sheet_content = t.add(
        Node::column(0).cross(Cross::Stretch).flex(1),
        [
            sheet_header_row,
            g1,
            fit_row,
            g2,
            dir_row,
            g3,
            toggle_row_1,
            g4,
            toggle_row_2,
            g5,
            orient_row,
            tail_sp,
        ],
    );
    let sheet_pad = t.pad(
        Insets::new(fixed_top_pad, pad_x, fixed_bottom_pad, pad_x),
        sheet_content,
    );
    let sheet_pad_wrap = t.add(Node::column(0).cross(Cross::Stretch).flex(1), [sheet_pad]);
    let sheet_bg = t.add(
        Node::column(0).bg(CARD).top_border(0, CARD, 32).flex(1),
        [sheet_pad_wrap],
    );
    let sheet_node = t.fixed_pixels(None, Some(sheet_h_dev), Some(sheet_bg));

    let root = t.add(
        Node::column(0).cross(Cross::Stretch).bg(PAPER),
        [top_bar, preview_area, sheet_node],
    );

    let ids = TypesetIds {
        root,
        collapse: collapse_btn,
        preview: preview_area,
    };

    (root, ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_TAB_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn add_font_is_a_visible_touch_target() {
        let _guard = TEST_TAB_LOCK.lock().unwrap();
        let prev = active_tab();
        set_active_tab(0);
        for lang in ["en", "zh"] {
            aristotle_i18n::with_language(lang, || {
                let mut tree = Tree::new();
                let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
                let (root, _) = build_typeset_screen(
                    &mut tree,
                    &mut text,
                    &Styles::new(FamilyId(0)),
                    &TypesetView::default(),
                );
                tree.set_root(root);
                let text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
                let mut ui = crate::ui::Ui::new(tree, text, 1264, 1680);
                ui.layout();
                let node = (0..ui.tree.len())
                    .map(|i| NodeId(i as u32))
                    .find(|&id| ui.tree.node(id).action == Some(action::ADD_FONT))
                    .unwrap();
                let rect = ui.tree.rect(node);
                assert!(rect.w >= 96 && rect.h >= 96 && ui.bounds().contains_rect(&rect));
            });
        }
        set_active_tab(prev);
    }

    #[test]
    fn test_size_mappings() {
        assert_eq!(SIZES_PX.len(), 9);
        assert_eq!(size_px(0), 32);
        assert_eq!(size_px(3), 44);
        assert_eq!(size_px(8), 64);
        assert_eq!(size_px(99), 64); // Clamped

        assert_eq!(size_index_from_px(32), 0);
        assert_eq!(size_index_from_px(44), 3);
        assert_eq!(size_index_from_px(64), 8);
        assert_eq!(size_index_from_px(42), 2); // 40 is closer than 44
    }

    #[test]
    fn test_spacing_mappings() {
        assert_eq!(SPACING_RATIO.len(), 3);
        assert_eq!(spacing_ratio(0), 1.4);
        assert_eq!(spacing_ratio(1), 1.7);
        assert_eq!(spacing_ratio(2), 2.0);
        assert_eq!(spacing_ratio(10), 2.0);
    }

    #[test]
    fn test_margin_mappings() {
        assert_eq!(MARGINS_PX.len(), 3);
        assert_eq!(margin_px(0), 120);
        assert_eq!(margin_px(1), 88);
        assert_eq!(margin_px(2), 56);
        assert_eq!(margin_px(5), 56);

        assert_eq!(margin_index_from_px(120), 0);
        assert_eq!(margin_index_from_px(88), 1);
        assert_eq!(margin_index_from_px(56), 2);
    }

    #[test]
    fn test_chinese_typeset_mappings() {
        assert_eq!(indent_chars(0), 2);
        assert_eq!(indent_chars(1), 0);

        assert!(!script_is_traditional(0));
        assert!(script_is_traditional(1));

        assert_eq!(gap_ratio(0), 0.0);
        assert_eq!(gap_ratio(1), 0.3);
        assert_eq!(gap_ratio(2), 0.6);

        assert!(trim_is_on(0));
        assert!(!trim_is_on(1));

        // Test preview indent calculations
        let font_px = 44;
        let indent_2 = (font_px as f32) * (indent_chars(0) as f32);
        assert_eq!(indent_2, 88.0);
        let indent_0 = (font_px as f32) * (indent_chars(1) as f32);
        assert_eq!(indent_0, 0.0);
    }

    #[test]
    fn test_weight_and_scope_mappings() {
        assert_eq!(WEIGHT_PRESETS, [300, 400, 600]);
        assert_eq!(weights(), [100, 400, 900]);
        assert_eq!(WEIGHT_STEP, 25);
        assert_eq!(weight_clamped(50), 100);
        assert_eq!(weight_clamped(1000), 900);
        // The stepper moves by 25 and stops at the ends of the range.
        assert_eq!(weight_stepped(400, true), 425);
        assert_eq!(weight_stepped(400, false), 375);
        assert_eq!(weight_stepped(890, true), 900);
        assert_eq!(weight_stepped(110, false), 100);
        assert_eq!(weight_stepped(900, true), 900);
        assert_eq!(weight_stepped(100, false), 100);
        // A quick button lights only for its own weight.
        assert!(weight_preset_active(300, 0));
        assert!(weight_preset_active(400, 1));
        assert!(weight_preset_active(600, 2));
        assert!(!weight_preset_active(425, 0));
        assert!(!weight_preset_active(425, 1));
        assert!(!weight_preset_active(400, 9));

        // The guide goes under the text unless the whole line is chosen.
        assert_eq!(underline_scope_index(0), 0);
        assert_eq!(underline_scope_index(1), 1);
        assert_eq!(underline_scope_index(9), 1);
        assert!(!underline_is_full_line(0));
        assert!(underline_is_full_line(1));
        assert!(underline_is_full_line(7));
        assert_eq!(UNDERLINE_SCOPE_RANGE, 2);
        assert_eq!(TypesetView::default().underline_scope, 0);
        assert!(TypesetView::default().fine_typesetting);
        assert_eq!(TypesetView::default().font_weight, WEIGHT_NORMAL);
    }

    #[test]
    fn test_koreader_stepper_precision_and_formatting() {
        // Font size: 0.5pt step, 6.0pt..=19.0pt
        assert_eq!(
            format_font_size_half_pt(FONT_SIZE_DEFAULT_HALF_PT),
            "10.0pt"
        );
        assert_eq!(font_size_half_pt_stepped(20, true), 21);
        assert_eq!(format_font_size_half_pt(21), "10.5pt");
        assert_eq!(font_size_half_pt_stepped(12, false), 12);
        assert_eq!(font_size_half_pt_stepped(72, true), 72);

        // Line spacing: 5% step, 0%..=300%
        assert_eq!(format_spacing_pct(SPACING_DEFAULT_PCT), "170%");
        assert_eq!(spacing_pct_stepped(170, true), 175);
        assert_eq!(spacing_pct_stepped(170, false), 165);
        assert_eq!(spacing_pct_stepped(0, false), 0);
        assert_eq!(spacing_pct_stepped(300, true), 300);

        // Page margins: 5px step, 0px..=200px
        assert_eq!(format_margin_ref_px(MARGIN_DEFAULT_PX), "60px");
        assert_eq!(margin_ref_px_stepped(60, true), 65);
        assert_eq!(margin_ref_px_stepped(60, false), 55);
        assert_eq!(margin_ref_px_stepped(0, false), 0);
        assert_eq!(margin_ref_px_stepped(200, true), 200);

        // First-line indent: 0.5em step, 0.0em..=4.0em
        assert_eq!(format_indent_tenths(INDENT_DEFAULT_TENTHS), "2.0em");
        assert_eq!(indent_tenths_stepped(20, true), 25);
        assert_eq!(format_indent_tenths(25), "2.5em");
        assert_eq!(indent_tenths_stepped(0, false), 0);
        assert_eq!(indent_tenths_stepped(40, true), 40);

        // Paragraph gap: 0.1em step, 0.0em..=2.0em
        assert_eq!(format_gap_tenths(GAP_DEFAULT_TENTHS), "0.6em");
        assert_eq!(gap_tenths_stepped(6, true), 7);
        assert_eq!(format_gap_tenths(7), "0.7em");
        assert_eq!(gap_tenths_stepped(0, false), 0);
        assert_eq!(gap_tenths_stepped(20, true), 20);

        // Letter spacing: 0.05em step, -0.10em..=+0.50em
        assert_eq!(
            format_letter_spacing_hundredths(LETTER_SPACING_DEFAULT_HUNDREDTHS),
            "0.00em"
        );
        assert_eq!(letter_spacing_hundredths_stepped(0, true), 5);
        assert_eq!(format_letter_spacing_hundredths(5), "+0.05em");
        assert_eq!(letter_spacing_hundredths_stepped(0, false), -5);
        assert_eq!(format_letter_spacing_hundredths(-5), "-0.05em");
        assert_eq!(letter_spacing_hundredths_stepped(-10, false), -10);
        assert_eq!(letter_spacing_hundredths_stepped(50, true), 50);
        assert!((letter_spacing_em_from_hundredths(25) - 0.25).abs() < 1e-6);
    }

    /// The ends of the weight range, for the clamping test.
    fn weights() -> [u16; 3] {
        [WEIGHT_MIN, WEIGHT_NORMAL, WEIGHT_MAX]
    }

    #[test]
    fn test_writing_mode_mapping() {
        // Two directions, whatever the stored setting holds.
        assert_eq!(writing_mode_index(0), 0);
        assert_eq!(writing_mode_index(1), 1);
        assert_eq!(writing_mode_index(7), 1);
        assert_eq!(action::WRITING_MODE_BASE, 790);
        assert_eq!(TypesetView::default().writing_mode, 0);
    }

    #[test]
    fn test_chip_style() {
        let (border_w, _border_col, bg_col, fg_col, is_bold) = chip_style(true);
        assert_eq!(border_w, 0);
        assert_eq!(bg_col, INK);
        assert_eq!(fg_col, PAPER);
        assert!(is_bold);

        let (border_w, border_col, bg_col, fg_col, is_bold) = chip_style(false);
        assert_eq!(border_w, 2);
        assert_eq!(border_col, INK);
        assert_eq!(bg_col, PAPER);
        assert_eq!(fg_col, INK);
        assert!(!is_bold);
    }

    #[test]
    fn test_build_typeset_screen_constructs_valid_tree() {
        let mut t = Tree::new();
        let st = Styles::new(FamilyId(0));
        let view = TypesetView::default();
        let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
        let (root, ids) = build_typeset_screen(&mut t, &mut text, &st, &view);
        assert_eq!(root, ids.root);
        assert!(!t.node(ids.collapse).children.is_empty());

        t.set_root(root);
        let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
        t.layout(crate::geom::Rect::new(0, 0, 1264, 1680), &mut text);

        let top_rect = t.rect(t.node(root).children[0]);
        let preview_rect = t.rect(ids.preview);
        let sheet_rect = t.rect(t.node(root).children[2]);

        assert_eq!(top_rect.h, 96);
        assert!(preview_rect.h > 300);
        assert_eq!(
            sheet_rect.h,
            unified_sheet_height(st.density.px(SCREEN_HEIGHT))
        );
        assert_eq!(top_rect.h + preview_rect.h + sheet_rect.h, 1680);
    }

    #[test]
    fn test_display_font_name() {
        aristotle_i18n::with_language("zh", || {
            for (name, chinese) in [
                ("Noto Sans SC", "思源黑体"),
                ("Noto Sans CJK SC", "思源黑体"),
                ("Source Han Sans CN", "思源黑体"),
                ("Source Han Serif CN", "思源宋体"),
                ("Noto Serif SC", "思源宋体"),
                ("LXGW WenKai Lite", "霞鹜文楷"),
                ("Zhuque Fangsong", "朱雀仿宋"),
                ("FZShuSong-Z01", "方正书宋"),
                ("PingFang SC", "苹方"),
                ("SimSun", "宋体"),
                ("SimHei", "黑体"),
                ("KaiTi", "楷体"),
                ("FangSong", "仿宋"),
                ("MiSans VF", "小米兰亭"),
                ("HarmonyOS Sans SC", "鸿蒙黑体"),
                ("KingHwa_OldSong", "京华老宋体"),
                ("霞鹜文楷", "霞鹜文楷"),
                ("Literata", "Literata"),
            ] {
                assert_eq!(display_font_name(name), chinese, "{name}");
            }
        });
        aristotle_i18n::with_language("en", || {
            assert_eq!(display_font_name("Noto Sans SC"), "Noto Sans SC");
            assert_eq!(display_font_name("LXGW WenKai Lite"), "LXGW WenKai Lite");
        });
    }

    #[test]
    fn test_display_font_name_uses_the_name_scanned_from_the_file() {
        assert_eq!(
            display_font_name("Private Foundry Face"),
            "Private Foundry Face"
        );
        register_font_display_name("Private Foundry Face", "私家字坊体");
        aristotle_i18n::with_language("zh", || {
            assert_eq!(display_font_name("Private Foundry Face"), "私家字坊体");
        });
        aristotle_i18n::with_language("en", || {
            assert_eq!(
                display_font_name("Private Foundry Face"),
                "Private Foundry Face"
            );
        });
    }

    #[test]
    fn test_tab_state_and_action_mapping() {
        let _guard = TEST_TAB_LOCK.lock().unwrap();
        let prev = active_tab();
        set_active_tab(0);
        assert_eq!(active_tab(), 0);
        set_active_tab(2);
        assert_eq!(active_tab(), 2);
        set_active_tab(99);
        assert_eq!(active_tab(), TAB_COUNT - 1);

        assert_eq!(tab_from_action(TAB_BASE), Some(0));
        assert_eq!(tab_from_action(TAB_BASE + 1), Some(1));
        assert_eq!(tab_from_action(TAB_BASE + 2), Some(2));
        assert_eq!(tab_from_action(TAB_BASE + 3), Some(3));
        assert_eq!(tab_from_action(TAB_BASE - 1), None);
        assert_eq!(tab_from_action(TAB_BASE + TAB_COUNT as ActionId), None);
        set_active_tab(prev);
    }

    #[test]
    fn test_reflowable_and_fixed_sheet_height_unified_46_percent() {
        let _guard = TEST_TAB_LOCK.lock().unwrap();
        let prev = active_tab();
        let screens = [
            (600_i32, 800_i32, 167_u16),
            (1072_i32, 1448_i32, 300_u16),
            (1264, 1680, 300),
        ];
        let view = TypesetView::default();
        let fixed_view = TypesetView {
            fixed_layout: true,
            ..TypesetView::default()
        };
        for (w, h, dpi) in screens {
            let screen = crate::geom::Screen::new(w as u32, h as u32, dpi).unwrap();
            let st = Styles::new(FamilyId(0)).with_density(screen.density);
            let expected_h = unified_sheet_height(h);
            for tab in 0..TAB_COUNT {
                set_active_tab(tab);
                let mut t = Tree::new();
                let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
                let (root, _) =
                    build_typeset_screen_for_size(&mut t, &mut text, &st, &view, Size::new(w, h));
                t.set_root(root);
                let mut layout_text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
                t.layout(Rect::new(0, 0, w, h), &mut layout_text);
                let sheet_rect = t.rect(t.node(root).children[2]);
                assert_eq!(
                    sheet_rect.h, expected_h,
                    "screen {w}x{h}@{dpi} tab {tab}: sheet height {} != unified {}",
                    sheet_rect.h, expected_h
                );
            }
            let mut t = Tree::new();
            let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
            let (root, _) =
                build_typeset_screen_for_size(&mut t, &mut text, &st, &fixed_view, Size::new(w, h));
            t.set_root(root);
            let mut layout_text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
            t.layout(Rect::new(0, 0, w, h), &mut layout_text);
            let sheet_rect = t.rect(t.node(root).children[2]);
            assert_eq!(
                sheet_rect.h, expected_h,
                "screen {w}x{h}@{dpi} fixed: sheet height {} != unified {}",
                sheet_rect.h, expected_h
            );
        }
        set_active_tab(prev);
    }

    #[test]
    fn test_dynamic_font_pagination_and_initial_page() {
        assert_eq!(
            pack_font_pages(&[120, 200, 350, 140, 140], 340, 8),
            vec![(0, 2), (2, 3), (3, 5)]
        );

        let _guard = TEST_TAB_LOCK.lock().unwrap();
        let prev = active_tab();
        set_active_tab(0);
        aristotle_i18n::with_language("zh", || {
            let size = Size::new(1072, 1448);
            let screen = crate::geom::Screen::new(1072, 1448, 300).unwrap();
            let st = Styles::new(FamilyId(0)).with_density(screen.density);
            let fonts: Vec<FontOption> = [
                "思源黑体",
                "霞鹜文楷屏幕阅读版特粗体",
                "方正新书宋简体增强超长字库名",
                "更纱黑体",
                "阿里巴巴普惠体3.0常规体",
                "朱雀仿宋",
            ]
            .into_iter()
            .map(|name| FontOption {
                name: name.to_string(),
                sample_font: FamilyId(0),
            })
            .collect();
            let bounds = Rect::new(0, 0, size.w, size.h);
            let mut pages_seen = Vec::new();
            for selected in 0..fonts.len() {
                let mut text = crate::text::TextEngine::new(crate::text::Fonts::embedded());
                let page = font_page_for_selection(&mut text, &st, size, &fonts, selected, true);
                pages_seen.push(page);
                let view = TypesetView {
                    cjk_fonts: fonts.clone(),
                    selected_cjk_font: selected,
                    cjk_page: page,
                    ..TypesetView::default()
                };
                let mut t = Tree::new();
                let (root, _) = build_typeset_screen_for_size(&mut t, &mut text, &st, &view, size);
                t.set_root(root);
                let mut layout_text =
                    crate::text::TextEngine::new(crate::text::Fonts::embedded());
                t.layout(bounds, &mut layout_text);
                let target_action = action::CJK_FONT_BASE + selected as ActionId;
                let node = (0..t.len())
                    .map(|i| NodeId(i as u32))
                    .find(|&id| t.node(id).action == Some(target_action))
                    .unwrap_or_else(|| {
                        panic!("selected font {selected} not rendered on initial page {page}")
                    });
                let rect = t.rect(node);
                assert!(
                    rect.w > 0 && rect.h > 0 && bounds.contains_rect(&rect),
                    "font {selected} chip {rect:?} overflows screen {bounds:?}"
                );
            }
            assert!(
                pages_seen.iter().copied().max().unwrap_or(0) >= 1,
                "expected multi-page packing for long font names, got {pages_seen:?}"
            );
        });
        set_active_tab(prev);
    }
}
