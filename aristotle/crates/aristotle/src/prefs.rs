// SPDX-License-Identifier: AGPL-3.0-or-later
//! Preferences: the menu's typography steps (mapped onto aristotle-render's
//! [`Style`]), the page-turn waveform, night mode, library covers and view,
//! the screensaver delay, the UI language and whether highlights go to
//! `My Clippings.txt`.
//!
//! Stored as `reader.json` in the library data directory. They are global,
//! not per book: a reader sets a comfortable size once. Unknown or missing
//! fields fall back to the defaults, so the file can grow, and a file from
//! an older version keeps its values. The frontlight is not stored here: the
//! LM3695 keeps its level, and the app reads it back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aristotle_i18n::{tf, tr, Msg};
use aristotle_render::style::{
    CjkScript, FitMode, FixedLayout, PageDirection, Style, Underline, UnderlineScope,
};
use aristotle_ui::screens::library::{CoverMode, LibraryLayout, View};
use aristotle_ui::screens::reader::Settings;
use serde::{Deserialize, Serialize};

use crate::fonts;

/// Body sizes in points for the menu's nine size steps. Step 3 is 10 pt,
/// the default chosen for Literata (`docs/reader.md`). The
/// steps match the UI prototype's pixel sizes (32 to 64 px at 300 DPI).
pub const FONT_PT: [f32; 9] = [7.5, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0];
/// Line heights in ems for tight, normal and loose. Normal is the 1.3 em
/// the renderer was tuned with.
pub const LINE_HEIGHT: [f32; 3] = [1.2, 1.3, 1.5];
/// Side margins in whole millimetres (Plato takes whole millimetres).
/// Normal is the renderer's default 5 mm.
pub const MARGIN_MM: [i32; 3] = [3, 5, 8];

/// The stock reader's page-turn waveform (mode 9, a full update of the
/// whole screen). Measured 503 ms from tap to page on the device.
pub const STOCK_TURN: u32 = 9;
/// DU4 (mode 7): 317 ms in the same measurement, four gray levels. Offered
/// as an option for readers who prefer speed.
pub const DU4_TURN: u32 = 7;

/// How night mode inverts the screen (`docs/ui-framework.md`, "Night mode").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NightMethod {
    /// Our pixels are inverted before they reach the framebuffer: the UI
    /// canvas by `Ui::set_night`, book pages in the copy to the framebuffer.
    #[default]
    Software,
    /// The framebuffer keeps day pixels and every update asks the PXP to
    /// invert (`EPDC_FLAG_ENABLE_INVERSION`).
    Hardware,
}

/// Library covers, as stored.
///
/// The default is the books' own covers: a fresh install shows them. A
/// `reader.json` from before that default says "none", and [`Prefs::load`]
/// moves it to "photos" once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Covers {
    None,
    Cards,
    #[default]
    Photos,
}

impl Covers {
    pub fn mode(self) -> CoverMode {
        match self {
            Covers::None => CoverMode::None,
            Covers::Cards => CoverMode::Cards,
            Covers::Photos => CoverMode::Photos,
        }
    }

    pub fn from_mode(m: CoverMode) -> Covers {
        match m {
            CoverMode::None => Covers::None,
            CoverMode::Cards => Covers::Cards,
            CoverMode::Photos => Covers::Photos,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepScreen {
    #[default]
    LastScreen,
    BookCover,
    CoverQuote,
    CoverClip,
    /// A picture of the reader's own, out of the `screensavers/` folder.
    CustomImage,
}

/// How the home screen quotation of the day is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuoteMode {
    #[default]
    AllRandom,
    FavoritesRandom,
    Fixed,
}

impl From<QuoteMode> for aristotle_ui::screens::home::quotes::QuoteMode {
    fn from(m: QuoteMode) -> Self {
        match m {
            QuoteMode::AllRandom => aristotle_ui::screens::home::quotes::QuoteMode::AllRandom,
            QuoteMode::FavoritesRandom => {
                aristotle_ui::screens::home::quotes::QuoteMode::FavoritesRandom
            }
            QuoteMode::Fixed => aristotle_ui::screens::home::quotes::QuoteMode::Fixed,
        }
    }
}

impl From<aristotle_ui::screens::home::quotes::QuoteMode> for QuoteMode {
    fn from(m: aristotle_ui::screens::home::quotes::QuoteMode) -> Self {
        match m {
            aristotle_ui::screens::home::quotes::QuoteMode::AllRandom => QuoteMode::AllRandom,
            aristotle_ui::screens::home::quotes::QuoteMode::FavoritesRandom => {
                QuoteMode::FavoritesRandom
            }
            aristotle_ui::screens::home::quotes::QuoteMode::Fixed => QuoteMode::Fixed,
        }
    }
}

/// The layout of the library screen: list or 3x2 grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    List,
    Grid,
}

impl Layout {
    pub fn mode(self) -> LibraryLayout {
        match self {
            Layout::List => LibraryLayout::List,
            Layout::Grid => LibraryLayout::Grid,
        }
    }
}

/// Per-book fixed-layout / comic preferences and screen orientation override.
///
/// Missing fields fall back to format defaults (e.g. CBZ defaults to
/// fullscreen + spread splitting, and honours `ComicInfo.xml` `<Manga>` for
/// right-to-left page turns).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookFixedPrefs {
    /// Fit mode index (`0`: FitPage, `1`: FitWidth, `2`: FitHeight).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<usize>,
    /// Page-turn direction index (`0`: LTR, `1`: RTL manga).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<usize>,
    /// Fullscreen toggle (hide header, footer and margins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen: Option<bool>,
    /// Automatic white-margin cropping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_crop: Option<bool>,
    /// Landscape two-page spread splitting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_spread: Option<bool>,
    /// Keep fixed-layout artwork uninverted in night mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_images_in_night: Option<bool>,
    /// Per-book screen orientation index (`0..=3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<usize>,
}

/// Per-book typography overrides, keyed by the book hash.
///
/// Every field is optional so a `reader.json` written by an older build, or
/// a book that only ever changed one control, still loads: a missing field
/// falls back to the global preference.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookTypeset {
    /// Latin reading font family name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_latin: Option<String>,
    /// Prepared directory of that family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_latin_dir: Option<String>,
    /// UI face index of that family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_latin_ui: Option<usize>,
    /// CJK reading font family name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_cjk: Option<String>,
    /// Prepared directory of that family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_cjk_dir: Option<String>,
    /// UI face index of that family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_cjk_ui: Option<usize>,
    /// Body font size in half-points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_half_pt: Option<u16>,
    /// Line spacing in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing_pct: Option<u16>,
    /// Page margin in 300-DPI reference pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_ref_px: Option<u16>,
    /// First-line indent in tenths of an em.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cjk_indent_tenths: Option<u8>,
    /// Paragraph gap in tenths of an em.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cjk_gap_tenths: Option<u8>,
    /// Extra letter/character spacing in hundredths of an em (`-10..=50`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing_hundredths: Option<i16>,
    /// CJK script conversion index (`0` simplified, `1` traditional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cjk_script: Option<usize>,
    /// Writing direction (`0` horizontal, `1` vertical).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writing_mode: Option<usize>,
    /// Whether fine typesetting is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_typesetting: Option<bool>,
    /// Whether embedded book fonts are allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_fonts: Option<bool>,
    /// Body text weight (`100..=900`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<u16>,
    /// Text guide style index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<usize>,
    /// Text guide span index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline_scope: Option<usize>,
    /// High-contrast black-and-white mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bw_enhance: Option<bool>,
}

fn default_latin_font() -> String {
    fonts::DEFAULT_LATIN.into()
}

fn default_cjk_font() -> String {
    fonts::DEFAULT_CJK.into()
}

/// The reader's own large-model translation service, as the settings
/// screen or the phone's form left it.
///
/// A `reader.json` from before it existed has none of these fields, and
/// the default is disabled: the free Edge and MyMemory services keep
/// answering, the way they always did.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateLlmPrefs {
    /// Whether the reader's own service answers instead of the free ones.
    pub enabled: bool,
    /// The supplier preset: `0` = 硅基流动, `1` = DeepSeek, `2` = OpenAI,
    /// `3` = the reader's own.
    pub provider_index: usize,
    /// The address of the service.
    pub endpoint: String,
    /// The key, when the service wants one.
    pub api_key: String,
    /// The model to ask for.
    pub model: String,
    /// The language to translate into: `auto`, `zh-Hans` or `en`.
    pub target: String,
}

impl std::fmt::Debug for TranslateLlmPrefs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslateLlmPrefs")
            .field("enabled", &self.enabled)
            .field("provider_index", &self.provider_index)
            .field("endpoint", &self.endpoint)
            .field("api_key", &"[REDACTED]")
            .field("model", &self.model)
            .field("target", &self.target)
            .finish()
    }
}

impl Default for TranslateLlmPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            provider_index: 0,
            endpoint: aristotle_net::translate::default_endpoint().to_string(),
            api_key: String::new(),
            model: aristotle_net::translate::default_model().to_string(),
            target: "auto".into(),
        }
    }
}

impl TranslateLlmPrefs {
    /// Change the service address without sending the old key to it.
    pub fn set_endpoint(&mut self, endpoint: String) {
        if self.endpoint.trim() != endpoint.trim() {
            self.api_key.clear();
        }
        self.endpoint = endpoint;
    }

    /// Whether the reader's own service has everything it needs to answer.
    pub fn is_ready(&self) -> bool {
        self.enabled && !self.endpoint.trim().is_empty() && !self.model.trim().is_empty()
    }

    /// The request the translation service makes.
    ///
    /// The reader's own service when it is ready, with the longer timeouts
    /// a large model needs; the free services otherwise. The target
    /// language is the reader's choice either way: it is what the settings
    /// screen offers, and `None` lets the text decide.
    pub fn to_translate_config(&self) -> aristotle_net::translate::Config {
        use aristotle_net::translate::{llm_timeouts, Backend, Config, Custom};

        let target = match self.target.trim() {
            "" | "auto" => None,
            other => Some(other.to_string()),
        };
        if !self.is_ready() {
            return Config {
                backend: Backend::Auto,
                target,
                custom: None,
                ..Config::default()
            };
        }
        Config {
            backend: Backend::Custom,
            target,
            custom: Some(Custom {
                endpoint: self.endpoint.trim().to_string(),
                api_key: self.api_key.trim().to_string(),
                model: self.model.trim().to_string(),
            }),
            timeouts: llm_timeouts(),
            ..Config::default()
        }
    }

    /// The name of the preset the reader picked.
    pub fn provider_name(&self) -> &'static str {
        match self
            .provider_index
            .min(aristotle_net::translate::PRESETS - 1)
        {
            0 => tr(Msg::TranslateLlmPresetSiliconflow),
            1 => tr(Msg::TranslateLlmPresetDeepseek),
            2 => tr(Msg::TranslateLlmPresetOpenai),
            _ => tr(Msg::TranslateLlmPresetCustom),
        }
    }

    /// The line the dictionary manager shows: off, unfinished, or the
    /// supplier and the model that answer.
    pub fn summary(&self) -> String {
        if !self.enabled {
            return tr(Msg::TranslateLlmSummaryOff).to_string();
        }
        if self.endpoint.trim().is_empty() || self.model.trim().is_empty() {
            return tr(Msg::TranslateLlmSummaryIncomplete).to_string();
        }
        let model = short_text(self.model.trim(), 24);
        tf!(
            Msg::TranslateLlmSummaryOn,
            provider = self.provider_name(),
            model = model
        )
    }

    /// The mask of the key for its value card: the first characters, never
    /// the whole key.
    pub fn api_key_summary(&self) -> String {
        let key = self.api_key.trim();
        if key.is_empty() {
            return tr(Msg::TranslateLlmApiKeyEmpty).to_string();
        }
        let prefix: String = key.chars().take(4).collect();
        tf!(Msg::TranslateLlmApiKeySet, prefix = prefix)
    }
}

/// Cuts a text to `max` characters in the middle, so both the head and the
/// tail of a model name stay readable in a value card.
fn short_text(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max || max < 6 {
        return s.to_string();
    }
    let head = max / 2;
    let tail = max - head - 1;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub size: usize,
    /// Fine-grained body font size in half-points (`12..=38`, i.e. `6.0pt` to `19.0pt`,
    /// step `0.5pt`). `None` preserves legacy `size` index (`FONT_PT[size]`).
    #[serde(default)]
    pub font_size_half_pt: Option<u16>,
    pub spacing: usize,
    /// Legacy fine-grained line height in tenths of an em (`0..=30`, i.e. `0.0` to `3.0`).
    /// `None` preserves legacy `spacing` index (`LINE_HEIGHT[spacing]`).
    #[serde(default)]
    pub line_height_tenths: Option<u8>,
    /// Fine-grained line spacing in percent (`0..=300`, step `5%`, matching KOReader).
    /// `None` falls back to `line_height_tenths`, then legacy `spacing`.
    #[serde(default)]
    pub line_spacing_pct: Option<u16>,
    pub margins: usize,
    /// Fine-grained page margin in 300-DPI reference pixels (`0..=200`, step `5px`,
    /// matching KOReader). `None` preserves legacy `margins` index (`MARGIN_MM[margins]`).
    #[serde(default)]
    pub margin_ref_px: Option<u16>,
    /// EPDC waveform mode for page turns.
    pub turn_mode: u32,
    pub night: bool,
    pub night_method: NightMethod,
    pub covers: Covers,
    /// Whether the one-time move of [`Prefs::covers`] has run: a library
    /// whose file said "none" when the default became "photos" is moved to
    /// photos once, and a reader who then picks "none" again keeps it.
    ///
    /// A `reader.json` from before the move has no such field. The field's
    /// own default keeps that `false` even though [`Prefs::default`] (a
    /// fresh install, with nothing to move) is `true`.
    #[serde(default = "covers_not_migrated")]
    pub covers_migrated: bool,
    /// Minutes without a touch before the screensaver; 0 is never.
    pub sleep_minutes: u32,
    pub sleep_screen: SleepScreen,
    /// The picture the screensaver shows when the sleep screen is
    /// [`SleepScreen::CustomImage`]: the file name inside the
    /// `screensavers/` folder.
    ///
    /// `None` means the rotation: the screensaver walks through the
    /// folder's pictures, in the order of their file names. A file
    /// written before the custom sleep screen keeps its meaning: the
    /// field is simply absent.
    #[serde(default)]
    pub sleep_image: Option<String>,
    /// Where the rotation stands: the number of times the screensaver
    /// has moved on to the next picture.
    ///
    /// Not stored in a file that was written before the custom sleep
    /// screen: the field is simply absent, and the rotation starts
    /// again at its first picture.
    #[serde(default)]
    pub sleep_image_turn: usize,
    /// Library view: 0 books, 1 folders, 2 series.
    pub library_view: usize,
    /// Library layout: list or 3x2 grid.
    #[serde(default)]
    pub library_layout: Layout,
    /// Index into `shelf::SORTS`.
    pub sort: usize,
    /// The UI language, a locale code of `aristotle-i18n` ("en", "pl",
    /// "zh").
    ///
    /// A file written before Chinese was the default keeps English: only
    /// a fresh install starts in Chinese.
    #[serde(default = "legacy_language")]
    pub language: String,
    /// The minutes of reading the daily goal asks for. The bar under
    /// "today" on the "mine" screen fills up to it.
    #[serde(default = "default_daily_goal")]
    pub daily_goal_minutes: u32,
    /// Whether the Readest cloud library and reader sync buttons are enabled.
    #[serde(default = "default_true")]
    pub enable_readest: bool,
    /// Automatically upload local book files as well as their progress.
    #[serde(default)]
    pub auto_sync_to_moyue_cloud: bool,
    /// Automatically push progress regardless of where a book came from.
    #[serde(default)]
    pub auto_sync_any_source_progress_to_moyue_cloud: bool,
    /// Whether the WeRead library and reader sync buttons are enabled.
    ///
    /// Off by default: WeRead's risk control makes the channel unreliable,
    /// so it stays hidden until the reader turns it on in Settings. A
    /// `reader.json` from before the switch existed has no field and reads
    /// as off as well; the switch only hides the channel, it never signs the
    /// reader out.
    #[serde(default)]
    pub enable_weread: bool,
    /// Whether the upgrade to the opt-in WeRead channel default has run.
    #[serde(default = "weread_not_migrated")]
    pub weread_default_off_migrated: bool,
    /// Whether the Nutstore (Jianguoyun) library and reader sync buttons are
    /// enabled.
    ///
    /// A `reader.json` written before the channel existed has no such field
    /// and gets the default, on: the switch only hides the channel, it never
    /// signs the reader out.
    #[serde(default = "default_true")]
    pub enable_jianguoyun: bool,
    /// Whether the Cloud BookSource channel is shown.
    #[serde(default = "default_true")]
    pub enable_booksource: bool,
    /// Whether the Z-Library channel is shown.
    #[serde(default = "default_true")]
    pub enable_zlibrary: bool,
    /// Whether reading time is uploaded to WeRead (§14.5/§14.6). Off by
    /// default: the switch is the privacy red line, and turning it on never
    /// backfills the statistics already on the card.
    #[serde(default)]
    pub weread_readtime: bool,
    /// Append new highlights to the library root's `My Clippings.txt`, as
    /// the stock reader does. Off, highlights stay in the library index and
    /// the Markdown notes, and the user's file is never written.
    pub clippings: bool,
    /// The Latin reading font's family name: [`fonts::DEFAULT_LATIN`] or a family from
    /// the user's fonts folder (`fonts.rs`).
    #[serde(alias = "font", default = "default_latin_font")]
    pub font_latin: String,
    /// Where Plato loads [`Prefs::font_latin`] from, once the app has prepared
    /// it; `None` reads in Literata. Not stored: found again at each start.
    #[serde(skip)]
    pub font_dir: Option<String>,
    /// The UI's family for drawing the Latin font's name in the menu.
    #[serde(skip)]
    pub font_ui: usize,
    /// The CJK reading font's family name: [`fonts::DEFAULT_CJK`] or a family from
    /// the user's fonts folder (`fonts.rs`).
    #[serde(default = "default_cjk_font")]
    pub font_cjk: String,
    /// Where Plato loads [`Prefs::font_cjk`] from, once the app has prepared
    /// it; `None` reads in Noto Sans SC. Not stored: found again at each start.
    #[serde(skip)]
    pub font_cjk_dir: Option<String>,
    /// The UI's family for drawing the CJK font's name in the menu.
    #[serde(skip)]
    pub font_cjk_ui: usize,
    /// The style of the clock card of the home screen: an index into
    /// `aristotle_ui::screens::home::ClockStyle::ALL`.
    #[serde(default)]
    pub clock_style: u8,
    /// Whether the home screen shows the row of statistics.
    #[serde(default = "yes")]
    pub home_stats: bool,
    /// Whether the home screen shows the quotation of the day.
    #[serde(default = "yes")]
    pub home_quote: bool,
    /// Whether the desk pet is shown on the reading card.
    #[serde(default = "yes")]
    pub home_pet: bool,
    /// Selected desk pet index into `aristotle_ui::screens::home::pet::PetKind::ALL`.
    #[serde(default)]
    pub home_pet_index: usize,
    /// Briefly dim the frontlight during flashing full refreshes in night mode.
    #[serde(default = "yes")]
    pub night_dim_refresh: bool,
    /// Full refresh interval: 0: 每页, 1: 每 10 页, 2: 每 30 页
    #[serde(default = "default_refresh_interval")]
    pub refresh_interval: u8,
    /// How the home screen quotation of the day is chosen.
    #[serde(default)]
    pub quote_mode: QuoteMode,
    /// Quotations the reader has favorited, by their 1-based id.
    #[serde(default)]
    pub favorite_quotes: BTreeSet<u32>,
    /// Quotations the reader has hidden from the random pool, by their 1-based id.
    #[serde(default)]
    pub hidden_quotes: BTreeSet<u32>,
    /// The quotation to show when [`Prefs::quote_mode`] is [`QuoteMode::Fixed`].
    #[serde(default)]
    pub fixed_quote_id: Option<u32>,
    /// CJK first-line indent: 0: 2 字, 1: 无
    #[serde(default)]
    pub cjk_indent: usize,
    /// Fine-grained CJK first-line indent in tenths of an em (`0..=40`, step `0.5em`).
    /// `None` preserves legacy `cjk_indent` index.
    #[serde(default)]
    pub cjk_indent_tenths: Option<u8>,
    /// CJK script conversion: 0: 简体, 1: 繁体
    #[serde(default)]
    pub cjk_script: usize,
    /// CJK paragraph gap: 0: 无, 1: 小, 2: 大
    #[serde(default = "default_cjk_gap")]
    pub cjk_gap: usize,
    /// Fine-grained CJK paragraph gap in tenths of an em (`0..=20`, step `0.1em`).
    /// `None` preserves legacy `cjk_gap` index.
    #[serde(default)]
    pub cjk_gap_tenths: Option<u8>,
    /// Fine-grained extra letter/character spacing in hundredths of an em
    /// (`-10..=50`, step `5` = `0.05em`). `None` defaults to `0` (`0.00em`).
    #[serde(default)]
    pub letter_spacing_hundredths: Option<i16>,
    /// CJK punctuation trim: true: 开, false: 关
    #[serde(default = "yes")]
    pub cjk_trim: bool,
    /// The physical folder an explicit import moves books into (UX-112).
    /// `None` means the default, `墨阅书库` beside the app's own library
    /// folder. The folder is created only when a confirmed import runs.
    #[serde(default)]
    pub library_destination: Option<PathBuf>,
    /// The designated folder for user reading fonts (`.ttf`, `.otf`, `.ttc`).
    /// `None` means the platform default (`/mnt/us/fonts` on Kindle,
    /// `/mnt/onboard/fonts` on Kobo, or `--fonts` from the CLI).
    #[serde(default)]
    pub fonts_destination: Option<PathBuf>,
    /// The designated folder for StarDict dictionaries, where a local scan
    /// imports complete sets. `None` means the platform default
    /// (`/mnt/us/dictionaries` on Kindle, `<scan root>/dictionaries`
    /// elsewhere).
    #[serde(default)]
    pub dictionaries_destination: Option<PathBuf>,
    /// The guide under every line of body text: 0: 无, 1: 实线, 2: 虚线.
    ///
    /// A render option, not a typographic one: it never changes the layout
    /// of the book, only the way a page is drawn.
    #[serde(default)]
    pub underline: usize,
    /// How wide that guide is: 0 under the text only, 1 across the whole
    /// text block. A render option like the guide itself (TYPE-102).
    #[serde(default)]
    pub underline_scope: usize,
    /// crengine's modern typesetting: W3C box model, HarfBuzz shaping,
    /// hanging punctuation and the rest of it (TYPE-101).
    ///
    /// A `reader.json` from before it existed has no such field and gets
    /// the default, on: the modern layout is the one to read in.
    #[serde(default = "yes")]
    pub fine_typesetting: bool,
    /// Whether fine-typeset books may use their own embedded `@font-face`
    /// fonts. A `reader.json` from before it existed defaults to `true`.
    #[serde(default = "yes")]
    pub embedded_fonts: bool,
    /// Body text weight as a CSS `font-weight` number, 100 to 900; 400 is
    /// normal (TYPE-101). A file from before it existed gets 400.
    #[serde(default = "default_font_weight")]
    pub font_weight: u16,
    /// The writing direction: 0 horizontal (left to right), 1 vertical (top
    /// to bottom, right to left) (VERT-101).
    ///
    /// A `reader.json` from before it existed has no such field and reads
    /// horizontally, the way it always did.
    #[serde(default)]
    pub writing_mode: usize,
    /// High-contrast black-and-white text enhancement for faint or coloured
    /// text on e-ink. A render option, per book like the rest of the
    /// typography; a `reader.json` from before it existed reads as off.
    #[serde(default)]
    pub bw_enhance: bool,
    /// Reader header and footer ("bars") configuration.
    #[serde(default)]
    pub reader_bars: ReaderBarPrefs,
    /// Whether wall-clock times use 24-hour format (default: true).
    #[serde(default = "yes")]
    pub clock_24h: bool,
    /// Whether to automatically calibrate timezone and network time when online (default: true).
    #[serde(default = "yes")]
    pub auto_time_sync: bool,
    /// User-selected IANA timezone id (e.g. `"Asia/Shanghai"`).
    #[serde(default)]
    pub timezone: Option<String>,
    /// Fallback clock offset in seconds when the device denies RTC writes.
    #[serde(default)]
    pub clock_offset_secs: i64,
    /// Invert hardware page-turn buttons (forward <-> back).
    #[serde(default)]
    pub invert_page_keys: bool,
    /// Index into [`aristotle_screen::KeyLongPressAction::ALL`].
    #[serde(default)]
    pub page_key_long_press: usize,
    /// Disable touch page turns in the reader (anti-accidental-touch mode).
    #[serde(default)]
    pub disable_touch_turn: bool,
    /// Index into [`aristotle_screen::TouchZoneLayout::ALL`].
    #[serde(default)]
    pub touch_zone_layout: usize,
    /// Warm frontlight step `0..=24` on dual-tone hardware.
    #[serde(default)]
    pub warmth: u32,
    /// Ambient-light auto-brightness toggle on ALS hardware.
    #[serde(default)]
    pub auto_brightness: bool,
    /// Index into [`aristotle_screen::Orientation::ALL`].
    #[serde(default)]
    pub orientation: usize,
    /// Wi-Fi state to restore when leaving the app's airplane mode.
    #[serde(default)]
    pub airplane_wifi_before: Option<bool>,
    /// Turn Wi-Fi off automatically when entering sleep to save battery.
    #[serde(default = "yes")]
    pub sleep_wifi_off: bool,
    /// Preferred StarDict dictionary name, if selected.
    #[serde(default)]
    pub default_dictionary: Option<String>,
    /// Salted hash of the optional 4-digit app PIN lock.
    #[serde(default)]
    pub app_pin_hash: Option<String>,
    /// Whether the global status bar displays the battery percentage number.
    #[serde(default = "yes")]
    pub show_battery_pct: bool,
    /// Bluetooth AI audiobook (TTS) configuration.
    #[serde(default)]
    pub tts: crate::tts::TtsPrefs,
    /// The reader's own large-model translation service (DICT-002).
    #[serde(default)]
    pub translate_llm: TranslateLlmPrefs,
    /// Global HTTP / SOCKS5 proxy configuration.
    #[serde(default)]
    pub network_proxy: aristotle_net::ProxyConfig,
    /// Optional custom Z-Library entry URL (e.g. a self-hosted Worker or private mirror).
    #[serde(default)]
    pub zlibrary_custom_entry: String,
    /// Per-book fixed-layout / comic settings and screen orientation, keyed by book id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub book_fixed: BTreeMap<String, BookFixedPrefs>,
    /// Per-book typography (fonts, size, spacing, margins, writing direction,
    /// fine typesetting and black-and-white mode), keyed by book hash.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub book_typeset: BTreeMap<String, BookTypeset>,
}

/// Compute a deterministic salted hash for a local 4-digit app PIN.
pub fn hash_pin(pin: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for round in 0u8..16 {
        for &b in b"moyue-pin-v1:"
            .iter()
            .chain(pin.as_bytes())
            .chain(&[round])
        {
            h1 ^= b as u64;
            h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
            h2 = h2.wrapping_mul(0x0000_0100_0000_01b3) ^ (b as u64).rotate_left(7);
        }
    }
    format!("{h1:016x}{h2:016x}")
}

/// Verify a candidate PIN against the stored hash.
pub fn verify_pin(pin: &str, stored_hash: &str) -> bool {
    hash_pin(pin) == stored_hash
}

/// Serde-serializable persistence wrapper for [`aristotle_screen::ReaderBarConfig`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReaderBarPrefs {
    pub preset: String,
    pub show_header: bool,
    pub show_footer: bool,
    pub header_slots: [String; 3],
    pub footer_slots: [String; 3],
    pub show_progress_bar: bool,
    pub show_dividers: bool,
    pub show_bookmark_ribbon: bool,
    pub compact: bool,
}

impl Default for ReaderBarPrefs {
    fn default() -> Self {
        Self::from_config(aristotle_screen::ReaderBarConfig::default())
    }
}

impl ReaderBarPrefs {
    /// Convert from the canonical [`aristotle_screen::ReaderBarConfig`].
    pub fn from_config(c: aristotle_screen::ReaderBarConfig) -> Self {
        Self {
            preset: c.preset.as_str().to_string(),
            show_header: c.show_header,
            show_footer: c.show_footer,
            header_slots: c.header_slots.map(|i| i.as_str().to_string()),
            footer_slots: c.footer_slots.map(|i| i.as_str().to_string()),
            show_progress_bar: c.show_progress_bar,
            show_dividers: c.show_dividers,
            show_bookmark_ribbon: c.show_bookmark_ribbon,
            compact: c.compact,
        }
    }

    /// Convert into [`aristotle_screen::ReaderBarConfig`], defaulting unknown keys safely.
    pub fn to_config(&self) -> aristotle_screen::ReaderBarConfig {
        use aristotle_screen::{BarItem, ReaderBarConfig, ReaderBarPreset};
        ReaderBarConfig {
            preset: ReaderBarPreset::parse(&self.preset),
            show_header: self.show_header,
            show_footer: self.show_footer,
            header_slots: [
                BarItem::parse(&self.header_slots[0]),
                BarItem::parse(&self.header_slots[1]),
                BarItem::parse(&self.header_slots[2]),
            ],
            footer_slots: [
                BarItem::parse(&self.footer_slots[0]),
                BarItem::parse(&self.footer_slots[1]),
                BarItem::parse(&self.footer_slots[2]),
            ],
            show_progress_bar: self.show_progress_bar,
            show_dividers: self.show_dividers,
            show_bookmark_ribbon: self.show_bookmark_ribbon,
            compact: self.compact,
        }
    }
}

fn default_cjk_gap() -> usize {
    2
}

fn default_refresh_interval() -> u8 {
    1
}

/// The page interval the setting index offers: every page, ten, thirty, or
/// off (`0`, manual full refresh only).
pub fn refresh_interval_pages(index: u8) -> u32 {
    match index {
        0 => 1,
        1 => 10,
        2 => 30,
        3 => 0,
        _ => 30,
    }
}

/// A `reader.json` written before [`Prefs::covers`] defaulted to the books'
/// own covers has no marker, so it is read as not migrated yet. See
/// [`Prefs::covers_migrated`].
fn covers_not_migrated() -> bool {
    false
}

fn weread_not_migrated() -> bool {
    false
}

/// The default of a setting that is on unless the user turns it off.
fn yes() -> bool {
    true
}

/// Normal weight: the weight every reader had before the setting existed.
fn default_font_weight() -> u16 {
    aristotle_ui::screens::typeset::WEIGHT_NORMAL
}

/// The UI language of a `reader.json` written before Chinese existed: it
/// has no `language` field, and the reader it belonged to spoke English.
fn legacy_language() -> String {
    "en".into()
}

/// The daily reading goal: half an hour, as the prototype.
fn default_daily_goal() -> u32 {
    30
}

fn default_true() -> bool {
    true
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            size: 3,
            font_size_half_pt: None,
            spacing: 1,
            line_height_tenths: None,
            line_spacing_pct: None,
            margins: 1,
            margin_ref_px: None,
            turn_mode: STOCK_TURN,
            night: false,
            night_method: NightMethod::Software,
            covers: Covers::Photos,
            covers_migrated: true,
            sleep_minutes: 10,
            sleep_screen: SleepScreen::LastScreen,
            sleep_image: None,
            sleep_image_turn: 0,
            library_view: 0,
            library_layout: Layout::List,
            sort: 0,
            language: "zh".into(),
            daily_goal_minutes: default_daily_goal(),
            clippings: true,
            enable_readest: true,
            auto_sync_to_moyue_cloud: false,
            auto_sync_any_source_progress_to_moyue_cloud: false,
            enable_weread: false,
            weread_default_off_migrated: true,
            enable_jianguoyun: true,
            enable_booksource: true,
            enable_zlibrary: true,
            weread_readtime: false,
            font_latin: fonts::DEFAULT_LATIN.into(),
            font_dir: None,
            font_ui: 0,
            font_cjk: fonts::DEFAULT_CJK.into(),
            font_cjk_dir: None,
            font_cjk_ui: 0,
            clock_style: 0,
            home_stats: true,
            home_quote: true,
            home_pet: true,
            home_pet_index: 0,
            night_dim_refresh: true,
            refresh_interval: 1,
            quote_mode: QuoteMode::AllRandom,
            favorite_quotes: BTreeSet::new(),
            hidden_quotes: BTreeSet::new(),
            fixed_quote_id: None,
            cjk_indent: 0,
            cjk_indent_tenths: None,
            cjk_script: 0,
            cjk_gap: 2,
            cjk_gap_tenths: None,
            letter_spacing_hundredths: None,
            cjk_trim: true,
            library_destination: None,
            fonts_destination: None,
            dictionaries_destination: None,
            underline: 0,
            underline_scope: 0,
            fine_typesetting: true,
            embedded_fonts: true,
            font_weight: aristotle_ui::screens::typeset::WEIGHT_NORMAL,
            writing_mode: 0,
            reader_bars: ReaderBarPrefs::default(),
            clock_24h: true,
            auto_time_sync: true,
            timezone: None,
            clock_offset_secs: 0,
            invert_page_keys: false,
            page_key_long_press: 0,
            disable_touch_turn: false,
            touch_zone_layout: 0,
            warmth: 0,
            auto_brightness: false,
            orientation: 0,
            airplane_wifi_before: None,
            sleep_wifi_off: true,
            default_dictionary: None,
            app_pin_hash: None,
            show_battery_pct: true,
            tts: crate::tts::TtsPrefs::default(),
            translate_llm: TranslateLlmPrefs::default(),
            network_proxy: aristotle_net::ProxyConfig::default(),
            zlibrary_custom_entry: String::new(),
            book_fixed: BTreeMap::new(),
            book_typeset: BTreeMap::new(),
            bw_enhance: false,
        }
    }
}

impl Prefs {
    pub const FILE: &'static str = "reader.json";

    /// Load from `dir`, or the defaults if there is no readable file.
    ///
    /// Apply pending default migrations and persist their markers together.
    pub fn load(dir: &Path) -> Prefs {
        let Ok(data) = std::fs::read(dir.join(Self::FILE)) else {
            return Prefs::default();
        };
        let Ok(prefs) = serde_json::from_slice::<Prefs>(&data) else {
            return Prefs::default();
        };
        let mut prefs = prefs.clamped();
        let covers_migrated = prefs.migrate_covers();
        let weread_migrated = prefs.migrate_weread_default_off();
        if covers_migrated || weread_migrated {
            // Best effort: a failed write only means the move is tried again
            // next start, with the same result.
            let _ = prefs.save(dir);
        }
        prefs
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        aristotle_library::index::write_atomic(&dir.join(Self::FILE), &data)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }

    /// Moves a "none" cover setting to "photos" once, for a `reader.json`
    /// written before that was the default. Returns whether the file needs
    /// writing back. "cards" is a choice of its own and stays.
    fn migrate_covers(&mut self) -> bool {
        if self.covers_migrated {
            return false;
        }
        if self.covers == Covers::None {
            self.covers = Covers::Photos;
        }
        self.covers_migrated = true;
        true
    }

    /// Make WeRead opt-in once for preferences written before the marker.
    fn migrate_weread_default_off(&mut self) -> bool {
        if self.weread_default_off_migrated {
            return false;
        }
        self.enable_weread = false;
        self.weread_default_off_migrated = true;
        true
    }

    /// Enabling file sync also enables progress sync.
    pub fn set_moyue_auto(&mut self, enabled: bool) {
        self.auto_sync_to_moyue_cloud = enabled;
        if enabled {
            self.auto_sync_any_source_progress_to_moyue_cloud = true;
        }
    }

    /// Disabling progress sync also disables full sync.
    pub fn set_moyue_progress_auto(&mut self, enabled: bool) {
        self.auto_sync_any_source_progress_to_moyue_cloud = enabled;
        if !enabled {
            self.auto_sync_to_moyue_cloud = false;
        }
    }

    fn clamped(mut self) -> Prefs {
        if self.auto_sync_to_moyue_cloud {
            self.set_moyue_auto(true);
        }
        self.size = self.size.min(FONT_PT.len() - 1);
        if let Some(half_pt) = self.font_size_half_pt {
            self.font_size_half_pt = Some(
                aristotle_ui::screens::typeset::font_size_half_pt_clamped(half_pt),
            );
        }
        self.spacing = self.spacing.min(LINE_HEIGHT.len() - 1);
        if let Some(tenths) = self.line_height_tenths {
            self.line_height_tenths = Some(aristotle_ui::screens::typeset::spacing_tenths_clamped(
                tenths,
            ));
        }
        if let Some(pct) = self.line_spacing_pct {
            self.line_spacing_pct = Some(aristotle_ui::screens::typeset::spacing_pct_clamped(pct));
        }
        self.margins = self.margins.min(MARGIN_MM.len() - 1);
        if let Some(px) = self.margin_ref_px {
            self.margin_ref_px = Some(aristotle_ui::screens::typeset::margin_ref_px_clamped(px));
        }
        self.library_view = self.library_view.min(View::ALL.len() - 1);
        self.sort = self.sort.min(crate::shelf::SORTS.len() - 1);
        self.daily_goal_minutes = self.daily_goal_minutes.clamp(1, 600);
        self.clock_style = self
            .clock_style
            .min(aristotle_ui::screens::home::ClockStyle::ALL.len() as u8 - 1);
        if self.font_latin.trim().is_empty() {
            self.font_latin = fonts::DEFAULT_LATIN.into();
        }
        if self.font_cjk.trim().is_empty() {
            self.font_cjk = fonts::DEFAULT_CJK.into();
        }
        self.cjk_indent = self.cjk_indent.min(1);
        if let Some(tenths) = self.cjk_indent_tenths {
            self.cjk_indent_tenths = Some(aristotle_ui::screens::typeset::indent_tenths_clamped(
                tenths,
            ));
        }
        self.cjk_script = self.cjk_script.min(1);
        self.cjk_gap = self.cjk_gap.min(2);
        if let Some(tenths) = self.cjk_gap_tenths {
            self.cjk_gap_tenths = Some(aristotle_ui::screens::typeset::gap_tenths_clamped(tenths));
        }
        if let Some(hundredths) = self.letter_spacing_hundredths {
            self.letter_spacing_hundredths =
                Some(aristotle_ui::screens::typeset::letter_spacing_hundredths_clamped(hundredths));
        }
        self.underline = self.underline.min(2);
        self.underline_scope = self.underline_scope.min(1);
        self.font_weight = aristotle_ui::screens::typeset::weight_clamped(self.font_weight);
        // Only 0 and 1 are writing modes: anything else reads horizontally,
        // as `WritingMode::from_index` does (VERT-101 S1).
        self.writing_mode =
            aristotle_render::style::WritingMode::from_index(self.writing_mode).index();
        self.page_key_long_press =
            aristotle_screen::KeyLongPressAction::from_index(self.page_key_long_press).index();
        self.touch_zone_layout =
            aristotle_screen::TouchZoneLayout::from_index(self.touch_zone_layout).index();
        self.warmth = self.warmth.min(aristotle_hal::power::LIGHT_STEPS);
        self.orientation = aristotle_screen::Orientation::from_index(self.orientation).index();
        for entry in self.book_fixed.values_mut() {
            if let Some(fit) = entry.fit {
                entry.fit = Some(FitMode::from_index(fit).index());
            }
            if let Some(dir) = entry.direction {
                entry.direction = Some(PageDirection::from_index(dir).index());
            }
            if let Some(orient) = entry.orientation {
                entry.orientation = Some(aristotle_screen::Orientation::from_index(orient).index());
            }
        }
        if !aristotle_i18n::locales()
            .iter()
            .any(|l| l.code == self.language)
        {
            self.language = Prefs::default().language;
        }
        self
    }

    /// The guide under every line of body text.
    pub fn underline(&self) -> Underline {
        Underline::from_index(self.underline.min(2))
    }

    /// How wide that guide is: under the text only, or across the whole
    /// text block.
    pub fn underline_scope(&self) -> UnderlineScope {
        UnderlineScope::from_index(self.underline_scope.min(1))
    }

    /// Effective fixed-layout / comic settings for `book_id`, combining any
    /// per-book overrides with sensible format defaults.
    ///
    /// CBZ comics default to fullscreen + landscape spread splitting and
    /// respect `ComicInfo.xml` `<Manga>` for right-to-left page turns; PDFs
    /// default to standard chrome and single-page LTR until toggled.
    pub fn fixed_layout_for(
        &self,
        book_id: &str,
        format: aristotle_library::Format,
        manga_rtl: bool,
    ) -> FixedLayout {
        let is_cbz = format == aristotle_library::Format::Cbz;
        let saved = self.book_fixed.get(book_id);
        FixedLayout {
            fit: saved
                .and_then(|b| b.fit)
                .map(FitMode::from_index)
                .unwrap_or(FitMode::FitPage),
            direction: saved
                .and_then(|b| b.direction)
                .map(PageDirection::from_index)
                .unwrap_or(if is_cbz && manga_rtl {
                    PageDirection::Rtl
                } else {
                    PageDirection::Ltr
                }),
            fullscreen: saved.and_then(|b| b.fullscreen).unwrap_or(is_cbz),
            auto_crop: saved.and_then(|b| b.auto_crop).unwrap_or(false),
            split_spread: saved.and_then(|b| b.split_spread).unwrap_or(is_cbz),
            keep_images_in_night: saved.and_then(|b| b.keep_images_in_night).unwrap_or(true),
        }
    }

    /// Effective screen orientation index (`0..=3`) for `book_id`, falling
    /// back to the global orientation preference when the book has no override.
    pub fn orientation_for_book(&self, book_id: &str) -> usize {
        self.book_fixed
            .get(book_id)
            .and_then(|b| b.orientation)
            .map(|i| aristotle_screen::Orientation::from_index(i).index())
            .unwrap_or_else(|| aristotle_screen::Orientation::from_index(self.orientation).index())
    }

    /// The current typography as a per-book snapshot.
    pub fn typeset_snapshot(&self) -> BookTypeset {
        BookTypeset {
            font_latin: Some(self.font_latin.clone()),
            font_latin_dir: self.font_dir.clone(),
            font_latin_ui: Some(self.font_ui),
            font_cjk: Some(self.font_cjk.clone()),
            font_cjk_dir: self.font_cjk_dir.clone(),
            font_cjk_ui: Some(self.font_cjk_ui),
            font_size_half_pt: Some(self.font_size_half_pt()),
            line_spacing_pct: Some(self.spacing_pct()),
            margin_ref_px: Some(self.margin_ref_px()),
            cjk_indent_tenths: Some(self.cjk_indent_tenths()),
            cjk_gap_tenths: Some(self.cjk_gap_tenths()),
            letter_spacing_hundredths: Some(self.letter_spacing_hundredths()),
            cjk_script: Some(self.cjk_script.min(1)),
            writing_mode: Some(
                aristotle_render::style::WritingMode::from_index(self.writing_mode).index(),
            ),
            fine_typesetting: Some(self.fine_typesetting),
            embedded_fonts: Some(self.embedded_fonts),
            font_weight: Some(self.font_weight),
            underline: Some(self.underline.min(2)),
            underline_scope: Some(self.underline_scope.min(1)),
            bw_enhance: Some(self.bw_enhance),
        }
    }

    /// Remember the typography in force for `book_id`.
    pub fn remember_book_typeset(&mut self, book_id: &str) {
        if book_id.is_empty() {
            return;
        }
        self.book_typeset
            .insert(book_id.to_string(), self.typeset_snapshot());
    }

    /// Load `book_id`'s own typography over the globals.
    ///
    /// Returns whether the book had a saved snapshot. A missing field keeps
    /// the current global value, so an older snapshot still applies.
    pub fn apply_book_typeset(&mut self, book_id: &str) -> bool {
        let Some(saved) = self.book_typeset.get(book_id).cloned() else {
            return false;
        };
        if let Some(v) = saved.font_latin {
            self.font_latin = v;
            // A snapshot that names a font owns its directory too: clearing
            // it must not leave the previous book's user font in force.
            self.font_dir = saved.font_latin_dir;
        }
        if let Some(v) = saved.font_latin_ui {
            self.font_ui = v;
        }
        if let Some(v) = saved.font_cjk {
            self.font_cjk = v;
            self.font_cjk_dir = saved.font_cjk_dir;
        }
        if let Some(v) = saved.font_cjk_ui {
            self.font_cjk_ui = v;
        }
        if let Some(v) = saved.font_size_half_pt {
            self.font_size_half_pt =
                Some(aristotle_ui::screens::typeset::font_size_half_pt_clamped(v));
        }
        if let Some(v) = saved.line_spacing_pct {
            self.line_spacing_pct = Some(aristotle_ui::screens::typeset::spacing_pct_clamped(v));
        }
        if let Some(v) = saved.margin_ref_px {
            self.margin_ref_px = Some(aristotle_ui::screens::typeset::margin_ref_px_clamped(v));
        }
        if let Some(v) = saved.cjk_indent_tenths {
            self.cjk_indent_tenths = Some(aristotle_ui::screens::typeset::indent_tenths_clamped(v));
        }
        if let Some(v) = saved.cjk_gap_tenths {
            self.cjk_gap_tenths = Some(aristotle_ui::screens::typeset::gap_tenths_clamped(v));
        }
        if let Some(v) = saved.letter_spacing_hundredths {
            self.letter_spacing_hundredths =
                Some(aristotle_ui::screens::typeset::letter_spacing_hundredths_clamped(v));
        }
        if let Some(v) = saved.cjk_script {
            self.cjk_script = v.min(1);
        }
        if let Some(v) = saved.writing_mode {
            self.writing_mode = aristotle_render::style::WritingMode::from_index(v).index();
        }
        if let Some(v) = saved.fine_typesetting {
            self.fine_typesetting = v;
        }
        if let Some(v) = saved.embedded_fonts {
            self.embedded_fonts = v;
        }
        if let Some(v) = saved.font_weight {
            self.font_weight = v.clamp(
                aristotle_ui::screens::typeset::WEIGHT_MIN,
                aristotle_ui::screens::typeset::WEIGHT_MAX,
            );
        }
        if let Some(v) = saved.underline {
            self.underline = v.min(2);
        }
        if let Some(v) = saved.underline_scope {
            self.underline_scope = v.min(1);
        }
        if let Some(v) = saved.bw_enhance {
            self.bw_enhance = v;
        }
        true
    }

    /// Current body font size in half-points (`12..=38`, step `0.5pt`) for the typeset stepper.
    pub fn font_size_half_pt(&self) -> u16 {
        self.font_size_half_pt.unwrap_or_else(|| {
            aristotle_ui::screens::typeset::font_size_half_pt_from_pt(
                FONT_PT[self.size.min(FONT_PT.len() - 1)],
            )
        })
    }

    /// Current line spacing in tenths of an em (`0..=30`) for legacy callers.
    pub fn spacing_tenths(&self) -> u8 {
        self.line_height_tenths.unwrap_or_else(|| {
            (aristotle_ui::screens::typeset::spacing_ratio(self.spacing) * 10.0).round() as u8
        })
    }

    /// Current line spacing in percent (`0..=300`, step `5%`) for the typeset stepper.
    pub fn spacing_pct(&self) -> u16 {
        self.line_spacing_pct
            .or_else(|| self.line_height_tenths.map(|t| u16::from(t) * 10))
            .unwrap_or_else(|| {
                (aristotle_ui::screens::typeset::spacing_ratio(self.spacing) * 100.0).round() as u16
            })
    }

    /// Current page margin in 300-DPI reference pixels (`0..=200`, step `5px`) for the typeset stepper.
    pub fn margin_ref_px(&self) -> u16 {
        self.margin_ref_px.unwrap_or_else(|| {
            let mm = MARGIN_MM[self.margins.min(MARGIN_MM.len() - 1)];
            let snapped = ((mm as f32 * 300.0 / 25.4) / 5.0).round().max(0.0) as u16 * 5;
            aristotle_ui::screens::typeset::margin_ref_px_clamped(snapped)
        })
    }

    /// Current CJK first-line indent in tenths of an em (`0..=40`, step `0.5em`).
    pub fn cjk_indent_tenths(&self) -> u8 {
        self.cjk_indent_tenths.unwrap_or_else(|| {
            (aristotle_ui::screens::typeset::indent_chars(self.cjk_indent) as u8) * 10
        })
    }

    /// Current CJK paragraph gap in tenths of an em (`0..=20`, step `0.1em`).
    pub fn cjk_gap_tenths(&self) -> u8 {
        self.cjk_gap_tenths.unwrap_or_else(|| {
            (aristotle_ui::screens::typeset::gap_ratio(self.cjk_gap) * 10.0).round() as u8
        })
    }

    /// Current extra letter spacing in hundredths of an em (`-10..=50`, step `0.05em`).
    pub fn letter_spacing_hundredths(&self) -> i16 {
        self.letter_spacing_hundredths
            .map(aristotle_ui::screens::typeset::letter_spacing_hundredths_clamped)
            .unwrap_or(aristotle_ui::screens::typeset::LETTER_SPACING_DEFAULT_HUNDREDTHS)
    }

    /// The page style for these preferences.
    pub fn style(&self) -> Style {
        let p = self.clone().clamped();
        let mut s = Style::pw4();
        s.font_size = p
            .font_size_half_pt
            .map(aristotle_ui::screens::typeset::font_size_pt_from_half_pt)
            .unwrap_or(FONT_PT[p.size]);
        s.line_height = p
            .line_spacing_pct
            .map(aristotle_ui::screens::typeset::spacing_ratio_from_pct)
            .or_else(|| {
                p.line_height_tenths
                    .map(aristotle_ui::screens::typeset::spacing_ratio_from_tenths)
            })
            .unwrap_or(LINE_HEIGHT[p.spacing]);
        if let Some(ref_px) = p.margin_ref_px {
            s.margin_px_override = Some(i32::from(ref_px));
            s.margin_mm = (f32::from(ref_px) * 25.4 / 300.0).round() as i32;
        } else {
            s.margin_mm = MARGIN_MM[p.margins];
            s.margin_px_override = None;
        }
        s.font_family = p.font_latin.clone();
        s.cjk_font_family = p.font_cjk.clone();
        s.cjk_font_dir = p.font_cjk_dir.clone();
        s.cjk_indent = aristotle_ui::screens::typeset::indent_chars(p.cjk_indent);
        s.cjk_indent_em = p
            .cjk_indent_tenths
            .map(aristotle_ui::screens::typeset::indent_em_from_tenths);
        s.cjk_gap = p
            .cjk_gap_tenths
            .map(aristotle_ui::screens::typeset::gap_em_from_tenths)
            .unwrap_or_else(|| aristotle_ui::screens::typeset::gap_ratio(p.cjk_gap));
        s.letter_spacing = aristotle_ui::screens::typeset::letter_spacing_em_from_hundredths(
            p.letter_spacing_hundredths(),
        );
        s.cjk_script = CjkScript::from_index(p.cjk_script);
        s.fine_typesetting = p.fine_typesetting;
        s.embedded_fonts = p.embedded_fonts;
        s.font_weight = p.font_weight;
        s.writing_mode = aristotle_render::style::WritingMode::from_index(p.writing_mode);
        s.bw_enhance = p.bw_enhance;
        s.apply_bar_config(p.reader_bars.to_config());
        if let Some(dir) = p.font_dir.filter(|_| p.font_latin != fonts::DEFAULT_LATIN) {
            s.font_dir = dir;
        }
        s
    }

    /// The Latin reading font in use: [`Prefs::font_latin`] once prepared, else
    /// Literata.
    pub fn font_latin_in_use(&self) -> &str {
        match self.font_dir {
            Some(_) => &self.font_latin,
            None => fonts::DEFAULT_LATIN,
        }
    }

    /// The CJK reading font in use: [`Prefs::font_cjk`] once prepared, else
    /// Noto Sans SC.
    pub fn font_cjk_in_use(&self) -> &str {
        match self.font_cjk_dir {
            Some(_) => &self.font_cjk,
            None => fonts::DEFAULT_CJK,
        }
    }

    /// The reading font in use (alias for Latin font).
    #[allow(dead_code)]
    pub fn font_in_use(&self) -> &str {
        self.font_latin_in_use()
    }

    /// How many page turns go between two full flashes, from the setting:
    /// every page, every ten, or every thirty.
    pub fn refresh_pages(&self) -> u32 {
        refresh_interval_pages(self.refresh_interval)
    }

    /// The menu's view of these preferences, with the frontlight level
    /// (0 to 1).
    pub fn menu_settings(&self, light: f32) -> Settings {
        Settings {
            size: self.size,
            spacing: self.spacing,
            margins: self.margins,
            light,
            night: self.night,
            family: self.font_ui,
            cjk_family: self.font_cjk_ui,
        }
    }

    /// Take the typography steps from the menu.
    pub fn apply(&mut self, s: &Settings) {
        self.size = s.size;
        self.spacing = s.spacing;
        self.margins = s.margins;
        *self = self.clone().clamped();
    }

    /// The screensaver delay as the settings screen offers it.
    pub fn sleep(&self) -> Option<u32> {
        (self.sleep_minutes > 0).then_some(self.sleep_minutes)
    }

    pub fn set_sleep(&mut self, minutes: Option<u32>) {
        self.sleep_minutes = minutes.unwrap_or(0);
    }

    /// The library place to open at start.
    pub fn view(&self) -> View {
        View::ALL[self.library_view.min(View::ALL.len() - 1)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aristotle_ui::screens::settings::SLEEP_MINUTES;

    #[test]
    fn per_book_typeset_survives_reload_and_does_not_leak_between_books() {
        let mut prefs = Prefs::default();
        prefs.font_size_half_pt = Some(20);
        prefs.writing_mode = 0;
        prefs.fine_typesetting = true;
        prefs.font_latin = "User Serif".into();
        prefs.font_dir = Some("/fonts/user-serif".into());
        prefs.remember_book_typeset("book-a");

        prefs.font_size_half_pt = Some(30);
        prefs.writing_mode = 1;
        prefs.fine_typesetting = false;
        prefs.bw_enhance = true;
        prefs.font_latin = "Literata".into();
        prefs.font_dir = None;
        prefs.remember_book_typeset("book-b");

        let json = serde_json::to_string(&prefs).unwrap();
        let mut reloaded: Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(reloaded.book_typeset.len(), 2);

        // Book A comes back with its own size, direction and fine setting.
        reloaded.font_size_half_pt = Some(12);
        reloaded.writing_mode = 0;
        reloaded.bw_enhance = false;
        assert!(reloaded.apply_book_typeset("book-a"));
        assert_eq!(reloaded.font_size_half_pt, Some(20));
        assert_eq!(reloaded.writing_mode, 0);
        assert!(reloaded.fine_typesetting);
        assert!(!reloaded.bw_enhance);
        assert_eq!(reloaded.font_dir.as_deref(), Some("/fonts/user-serif"));

        // Book B keeps black-and-white mode and the vertical direction.
        assert!(reloaded.apply_book_typeset("book-b"));
        assert_eq!(reloaded.font_size_half_pt, Some(30));
        assert_eq!(reloaded.writing_mode, 1);
        assert!(!reloaded.fine_typesetting);
        assert!(reloaded.bw_enhance);
        // Book B's default face clears A's prepared font directory.
        assert!(reloaded.font_dir.is_none());

        // A book never opened has no entry and keeps the globals.
        assert!(!reloaded.apply_book_typeset("book-c"));
        assert_eq!(reloaded.font_size_half_pt, Some(30));
    }

    #[test]
    fn black_and_white_mode_reaches_the_render_style() {
        let mut prefs = Prefs::default();
        assert!(!prefs.style().bw_enhance);
        prefs.bw_enhance = true;
        assert!(prefs.style().bw_enhance);
    }

    #[test]
    fn letter_spacing_and_cjk_script_persist_clamp_and_map_to_style() {
        // Older reader.json without letter_spacing_hundredths defaults cleanly to 0.00em.
        let old: Prefs = serde_json::from_str(r#"{"size":3}"#).unwrap().clamped();
        assert_eq!(old.letter_spacing_hundredths, None);
        assert_eq!(old.letter_spacing_hundredths(), 0);
        assert!((old.style().letter_spacing - 0.0).abs() < 1e-6);
        assert_eq!(old.style().cjk_script, CjkScript::Simplified);

        // Out-of-range values are clamped.
        let high: Prefs = serde_json::from_str(r#"{"letter_spacing_hundredths":999}"#)
            .unwrap()
            .clamped();
        assert_eq!(high.letter_spacing_hundredths, Some(50));
        assert!((high.style().letter_spacing - 0.50).abs() < 1e-6);

        let low: Prefs = serde_json::from_str(r#"{"letter_spacing_hundredths":-999}"#)
            .unwrap()
            .clamped();
        assert_eq!(low.letter_spacing_hundredths, Some(-10));
        assert!((low.style().letter_spacing + 0.10).abs() < 1e-6);

        // Round-trip + per-book BookTypeset isolation.
        let mut prefs = Prefs::default();
        prefs.letter_spacing_hundredths = Some(25);
        prefs.cjk_script = 1;
        prefs.remember_book_typeset("book-ls");
        assert!((prefs.style().letter_spacing - 0.25).abs() < 1e-6);
        assert_eq!(prefs.style().cjk_script, CjkScript::Traditional);

        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains(r#""letter_spacing_hundredths":25"#), "{json}");
        let mut reloaded: Prefs = serde_json::from_str(&json).unwrap();
        reloaded.letter_spacing_hundredths = Some(0);
        reloaded.cjk_script = 0;
        assert!(reloaded.apply_book_typeset("book-ls"));
        assert_eq!(reloaded.letter_spacing_hundredths, Some(25));
        assert_eq!(reloaded.cjk_script, 1);
        assert!((reloaded.style().letter_spacing - 0.25).abs() < 1e-6);
        assert_eq!(reloaded.style().cjk_script, CjkScript::Traditional);
    }

    #[test]
    fn moyue_sync_defaults_off_and_linked_preferences_survive_reload() {
        let dir = crate::testdir("moyue-prefs");
        let mut prefs = Prefs::load(&dir);
        assert!(!prefs.auto_sync_to_moyue_cloud);
        assert!(!prefs.auto_sync_any_source_progress_to_moyue_cloud);

        prefs.set_moyue_progress_auto(true);
        assert!(!prefs.auto_sync_to_moyue_cloud);
        prefs.set_moyue_progress_auto(false);
        prefs.set_moyue_auto(true);
        prefs.save(&dir).unwrap();
        let mut prefs = Prefs::load(&dir);
        assert!(prefs.auto_sync_to_moyue_cloud);
        assert!(prefs.auto_sync_any_source_progress_to_moyue_cloud);

        prefs.set_moyue_auto(false);
        assert!(prefs.auto_sync_any_source_progress_to_moyue_cloud);
        prefs.set_moyue_auto(true);
        prefs.set_moyue_progress_auto(false);
        prefs.save(&dir).unwrap();
        let prefs = Prefs::load(&dir);
        assert!(!prefs.auto_sync_to_moyue_cloud);
        assert!(!prefs.auto_sync_any_source_progress_to_moyue_cloud);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn moyue_sync_normalizes_legacy_or_inconsistent_preferences() {
        let old = serde_json::from_str::<Prefs>(r#"{"size":3}"#)
            .unwrap()
            .clamped();
        assert!(!old.auto_sync_to_moyue_cloud);
        assert!(!old.auto_sync_any_source_progress_to_moyue_cloud);
        let inconsistent = serde_json::from_str::<Prefs>(
            r#"{"auto_sync_to_moyue_cloud":true,"auto_sync_any_source_progress_to_moyue_cloud":false}"#,
        ).unwrap().clamped();
        assert!(inconsistent.auto_sync_to_moyue_cloud);
        assert!(inconsistent.auto_sync_any_source_progress_to_moyue_cloud);
    }

    /// Whether `minutes` is one of the delays the settings screen offers.
    fn offered_sleep(minutes: Option<u32>) -> bool {
        SLEEP_MINUTES.contains(&minutes)
    }

    #[test]
    fn defaults_are_the_renderer_defaults() {
        let s = Prefs::default().style();
        let d = Style::pw4();
        assert_eq!(s.font_size, d.font_size);
        assert_eq!(s.line_height, d.line_height);
        assert_eq!(s.margin_mm, d.margin_mm);
        let p = Prefs::default();
        assert_eq!(p.turn_mode, 9);
        assert!(!p.night);
        assert_eq!(
            p.covers,
            Covers::Photos,
            "a fresh install shows the books' own covers"
        );
        assert!(
            p.clippings,
            "highlights go to My Clippings.txt, as on stock"
        );
        assert!(offered_sleep(p.sleep()));
    }

    #[test]
    fn steps_follow_the_menu_tables() {
        use aristotle_ui::screens::reader::{MARGINS, SIZES, SPACING};
        assert_eq!(FONT_PT.len(), SIZES.len());
        assert_eq!(LINE_HEIGHT.len(), SPACING.len());
        assert_eq!(MARGIN_MM.len(), MARGINS.len());
        // Points grow with the step, like the prototype's pixel sizes.
        assert!(FONT_PT.windows(2).all(|w| w[0] < w[1]));
        let mut p = Prefs::default();
        p.apply(&Settings {
            size: 8,
            spacing: 2,
            margins: 0,
            ..Settings::default()
        });
        let s = p.style();
        assert_eq!((s.font_size, s.line_height, s.margin_mm), (15.0, 1.5, 3));
    }

    #[test]
    fn file_round_trip_and_bad_values() {
        let dir = crate::testdir("prefs");
        assert_eq!(Prefs::load(&dir), Prefs::default());
        assert!(
            !Prefs::default().weread_readtime,
            "the WeRead reading-time switch is off by default"
        );
        let p = Prefs {
            size: 4,
            spacing: 0,
            margins: 2,
            turn_mode: DU4_TURN,
            night: true,
            night_method: NightMethod::Hardware,
            covers: Covers::Cards,
            covers_migrated: true,
            sleep_minutes: 30,
            sleep_screen: SleepScreen::BookCover,
            sleep_image: None,
            sleep_image_turn: 0,
            library_view: 1,
            library_layout: Layout::Grid,
            sort: 2,
            language: "pl".into(),
            daily_goal_minutes: 45,
            clippings: false,
            enable_readest: true,
            enable_weread: true,
            weread_default_off_migrated: true,
            enable_jianguoyun: true,
            enable_booksource: true,
            enable_zlibrary: false,
            weread_readtime: true,
            font_latin: "Gentium Book".into(),
            font_dir: None,
            font_ui: 0,
            font_cjk: fonts::DEFAULT_CJK.into(),
            font_cjk_dir: None,
            font_cjk_ui: 0,
            clock_style: 0,
            home_stats: true,
            home_quote: true,
            home_pet: true,
            home_pet_index: 0,
            night_dim_refresh: true,
            refresh_interval: 1,
            quote_mode: QuoteMode::AllRandom,
            favorite_quotes: BTreeSet::new(),
            hidden_quotes: BTreeSet::new(),
            fixed_quote_id: None,
            cjk_indent: 0,
            cjk_indent_tenths: None,
            cjk_script: 0,
            cjk_gap: 2,
            cjk_gap_tenths: None,
            letter_spacing_hundredths: None,
            cjk_trim: true,
            library_destination: None,
            fonts_destination: None,
            dictionaries_destination: Some(PathBuf::from("/mnt/us/dictionaries")),
            underline: 0,
            underline_scope: 0,
            fine_typesetting: true,
            embedded_fonts: true,
            font_weight: 400,
            writing_mode: 0,
            ..Prefs::default()
        };
        p.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), p);
        assert_eq!(
            Prefs::load(&dir).dictionaries_destination,
            Some(PathBuf::from("/mnt/us/dictionaries")),
            "the dictionaries folder is kept across restarts"
        );
        std::fs::write(dir.join(Prefs::FILE), br#"{"size": 99, "future": 1}"#).unwrap();
        let q = Prefs::load(&dir);
        assert_eq!(q.size, FONT_PT.len() - 1);
        assert_eq!(
            q.dictionaries_destination, None,
            "a reader.json from before the dictionaries manager falls back to the default folder"
        );
        assert_eq!(q.turn_mode, STOCK_TURN);
        assert!(!q.night);
        // A file from before Chinese has no language field, so it stays
        // English; a language that is not embedded falls back to the
        // default, which is Chinese.
        assert_eq!(q.language, "en");
        std::fs::write(dir.join(Prefs::FILE), br#"{"language": "xx"}"#).unwrap();
        assert_eq!(Prefs::load(&dir).language, "zh");
    }

    #[test]
    fn a_fresh_install_speaks_chinese_and_older_files_stay_english() {
        assert_eq!(Prefs::default().language, "zh");
        let dir = crate::testdir("prefs-language");
        // No file at all: a fresh install.
        assert_eq!(Prefs::load(&dir).language, "zh");
        // A file from before Chinese: no language field, so English.
        std::fs::write(dir.join(Prefs::FILE), br#"{"size": 3}"#).unwrap();
        assert_eq!(Prefs::load(&dir).language, "en");
        // A file that names a language keeps it.
        for code in ["en", "pl", "zh"] {
            std::fs::write(
                dir.join(Prefs::FILE),
                format!(r#"{{"language": "{code}"}}"#).as_bytes(),
            )
            .unwrap();
            assert_eq!(Prefs::load(&dir).language, code);
        }
    }

    #[test]
    fn legacy_weread_opt_in_is_reset_once_and_saved() {
        let dir = crate::testdir("prefs-weread-migration");
        let file = dir.join(Prefs::FILE);
        std::fs::write(&file, r#"{"enable_weread":true}"#).unwrap();

        let mut migrated = Prefs::load(&dir);
        assert!(!migrated.enable_weread);
        assert!(migrated.weread_default_off_migrated);
        assert!(migrated.enable_zlibrary);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["enable_weread"], false);
        assert_eq!(saved["weread_default_off_migrated"], true);

        migrated.enable_weread = true;
        migrated.save(&dir).unwrap();
        let saved = std::fs::read(&file).unwrap();
        let reloaded = Prefs::load(&dir);
        assert!(reloaded.enable_weread);
        assert!(reloaded.weread_default_off_migrated);
        assert_eq!(std::fs::read(&file).unwrap(), saved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_weread_channel_is_off_until_the_reader_turns_it_on() {
        // WeRead's risk control blocks the client, so the channel is opt-in:
        // a fresh install has it off, and so does a `reader.json` written
        // before the switch existed.
        assert!(
            !Prefs::default().enable_weread,
            "the WeRead channel is off by default"
        );
        assert!(Prefs::default().weread_default_off_migrated);
        assert!(Prefs::default().enable_zlibrary);
        let old: Prefs = serde_json::from_str(r#"{"size":3,"enable_readest":false}"#).unwrap();
        assert!(
            !old.enable_weread,
            "a file without the field reads as off, not as the old default"
        );
        assert!(!old.enable_readest, "the older field keeps its value");

        // Turning it on in Settings is kept: the field is stored and read
        // back, and the other channels are untouched.
        for enabled in [true, false] {
            let prefs = Prefs {
                enable_weread: enabled,
                ..Prefs::default()
            };
            let encoded = serde_json::to_string(&prefs).unwrap();
            assert!(
                encoded.contains(&format!(r#""enable_weread":{enabled}"#)),
                "{encoded}"
            );
            let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded.enable_weread, enabled);
            assert!(decoded.enable_readest);
        }

        // The choice is written to `reader.json` and read back at the next
        // start.
        let dir = crate::testdir("prefs-weread");
        let on = Prefs {
            enable_weread: true,
            ..Prefs::default()
        };
        on.save(&dir).unwrap();
        assert!(Prefs::load(&dir).enable_weread);
        Prefs::default().save(&dir).unwrap();
        assert!(!Prefs::load(&dir).enable_weread);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_nutstore_switch_is_on_for_old_files_and_round_trips() {
        // A `reader.json` from before the Nutstore channel existed has no
        // field: the channel is on, and hiding it is the reader's choice.
        let old: Prefs = serde_json::from_str(r#"{"size":3,"enable_readest":false}"#).unwrap();
        assert!(
            old.enable_jianguoyun,
            "the Nutstore library is on by default"
        );
        assert!(!old.enable_readest, "the older field keeps its value");
        assert!(Prefs::default().enable_jianguoyun);

        for enabled in [true, false] {
            let prefs = Prefs {
                enable_jianguoyun: enabled,
                ..Prefs::default()
            };
            let encoded = serde_json::to_string(&prefs).unwrap();
            assert!(
                encoded.contains(&format!(r#""enable_jianguoyun":{enabled}"#)),
                "{encoded}"
            );
            let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded.enable_jianguoyun, enabled);
        }
    }

    #[test]
    fn sleep_screen_defaults_for_old_files_and_persists_all_choices() {
        let old: Prefs = serde_json::from_str(r#"{"sleep_minutes":30}"#).unwrap();
        assert_eq!(old.sleep_screen, SleepScreen::LastScreen);
        assert_eq!(old.sleep_minutes, 30);
        let legacy_cover: Prefs = serde_json::from_str(r#"{"sleep_screen":"book_cover"}"#).unwrap();
        assert_eq!(legacy_cover.sleep_screen, SleepScreen::BookCover);
        for mode in [
            SleepScreen::LastScreen,
            SleepScreen::BookCover,
            SleepScreen::CoverQuote,
            SleepScreen::CoverClip,
            SleepScreen::CustomImage,
        ] {
            let prefs = Prefs {
                sleep_screen: mode,
                ..Prefs::default()
            };
            let encoded = serde_json::to_string(&prefs).unwrap();
            let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded.sleep_screen, mode);
        }
    }

    #[test]
    fn a_file_from_before_the_custom_sleep_screen_still_loads() {
        // The two new fields are simply absent from an older file: the
        // sleep screen stays as it was, the rotation starts at its first
        // picture and no picture is picked.
        let old: Prefs = serde_json::from_str(r#"{"sleep_screen":"cover_quote"}"#).unwrap();
        assert_eq!(old.sleep_screen, SleepScreen::CoverQuote);
        assert_eq!(old.sleep_image, None);
        assert_eq!(old.sleep_image_turn, 0);
    }

    #[test]
    fn the_picked_picture_and_the_turn_are_kept() {
        let prefs = Prefs {
            sleep_screen: SleepScreen::CustomImage,
            sleep_image: Some("sunset.jpg".into()),
            sleep_image_turn: 3,
            ..Prefs::default()
        };
        let encoded = serde_json::to_string(&prefs).unwrap();
        assert!(
            encoded.contains(r#""sleep_screen":"custom_image""#),
            "{encoded}"
        );
        assert!(
            encoded.contains(r#""sleep_image":"sunset.jpg""#),
            "{encoded}"
        );
        assert!(encoded.contains(r#""sleep_image_turn":3"#), "{encoded}");
        let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.sleep_screen, SleepScreen::CustomImage);
        assert_eq!(decoded.sleep_image.as_deref(), Some("sunset.jpg"));
        assert_eq!(decoded.sleep_image_turn, 3);
        // A rotation without a picked picture: the folder is walked
        // through in the order of the file names.
        let rotation: Prefs = serde_json::from_str(r#"{"sleep_image_turn":7}"#).unwrap();
        assert_eq!(rotation.sleep_image, None);
        assert_eq!(rotation.sleep_image_turn, 7);
    }

    #[test]
    fn settings_persist_as_readable_json() {
        let dir = crate::testdir("prefs-json");
        let mut p = Prefs {
            night: true,
            covers: Covers::Photos,
            ..Prefs::default()
        };
        p.set_sleep(None);
        p.save(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join(Prefs::FILE)).unwrap();
        assert!(text.contains(r#""night": true"#), "{text}");
        assert!(text.contains(r#""night_method": "software""#), "{text}");
        assert!(text.contains(r#""covers": "photos""#), "{text}");
        assert!(text.contains(r#""clippings": true"#), "{text}");
        let q = Prefs::load(&dir);
        assert_eq!(q.sleep(), None, "never is kept");
        assert_eq!(q.covers.mode(), CoverMode::Photos);
        assert_eq!(q.library_layout, Layout::List);
        p.library_layout = Layout::Grid;
        p.save(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join(Prefs::FILE)).unwrap();
        assert!(text.contains(r#""library_layout": "grid""#), "{text}");
        let q = Prefs::load(&dir);
        assert_eq!(q.library_layout, Layout::Grid);
        // An older file without the new fields keeps its typography and
        // gets the defaults for the rest.
        std::fs::write(
            dir.join(Prefs::FILE),
            br#"{"size": 3, "spacing": 2, "margins": 0, "turn_mode": 7}"#,
        )
        .unwrap();
        let old = Prefs::load(&dir);
        assert_eq!((old.size, old.turn_mode), (3, 7));
        assert_eq!(old.sleep_minutes, Prefs::default().sleep_minutes);
        assert_eq!(old.night_method, NightMethod::Software);
        assert!(old.clippings, "a file from before the switch keeps writing");
        // Out-of-range library choices are clamped.
        std::fs::write(dir.join(Prefs::FILE), br#"{"library_view": 9, "sort": 9}"#).unwrap();
        let q = Prefs::load(&dir);
        assert_eq!(q.view(), View::Series);
        assert_eq!(q.sort, crate::shelf::SORTS.len() - 1);
    }

    #[test]
    fn reading_font() {
        let dir = crate::testdir("prefs-font");
        let mut p = Prefs::default();
        assert_eq!(p.font_latin, "Literata");
        assert_eq!(p.font_cjk, "Noto Sans SC");
        assert_eq!(p.style().font_family, "Literata");
        assert_eq!(p.style().cjk_font_family, "Noto Sans SC");
        // Chosen but not prepared (the files are gone): Literata.
        p.font_latin = "Charis".into();
        assert_eq!(p.style().font_dir, Style::pw4().font_dir);
        assert_eq!(p.font_latin_in_use(), "Literata");
        p.font_dir = Some("/data/reading-fonts/Charis-0123".into());
        let s = p.style();
        assert_eq!(
            (s.font_family.as_str(), s.font_dir.as_str()),
            ("Charis", "/data/reading-fonts/Charis-0123")
        );
        assert_eq!(p.font_latin_in_use(), "Charis");
        // Stored by name; the folder is found again at start.
        p.save(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join(Prefs::FILE)).unwrap();
        assert!(text.contains(r#""font_latin": "Charis""#), "{text}");
        assert!(text.contains(r#""font_cjk": "Noto Sans SC""#), "{text}");
        assert!(!text.contains("reading-fonts"), "{text}");
        let q = Prefs::load(&dir);
        assert_eq!(
            (q.font_latin.as_str(), q.font_dir.as_deref()),
            ("Charis", None)
        );
        assert_eq!(
            (q.font_cjk.as_str(), q.font_cjk_dir.as_deref()),
            ("Noto Sans SC", None)
        );
        // Older files with "font" deserialize to font_latin and default font_cjk.
        std::fs::write(dir.join(Prefs::FILE), br#"{"size": 3, "font": "Charis"}"#).unwrap();
        let migrated = Prefs::load(&dir);
        assert_eq!(migrated.font_latin, "Charis");
        assert_eq!(migrated.font_cjk, "Noto Sans SC");
        std::fs::write(dir.join(Prefs::FILE), br#"{"font": " "}"#).unwrap();
        assert_eq!(Prefs::load(&dir).font_latin, "Literata");
        std::fs::write(dir.join(Prefs::FILE), br#"{"font_cjk": " "}"#).unwrap();
        assert_eq!(Prefs::load(&dir).font_cjk, "Noto Sans SC");
    }

    #[test]
    fn cover_modes_round_trip() {
        for m in CoverMode::ALL {
            assert_eq!(Covers::from_mode(m).mode(), m);
        }
    }

    #[test]
    fn covers_default_to_photos_and_an_old_none_moves_once() {
        let dir = crate::testdir("prefs-covers");
        // A fresh install has no file at all and shows the books' covers.
        assert_eq!(Prefs::default().covers, Covers::Photos);
        assert!(Prefs::default().covers_migrated);
        assert_eq!(Prefs::load(&dir).covers, Covers::Photos);

        // A file from before the default changed says "none": it is moved to
        // photos, and the move is written down with the setting.
        std::fs::write(dir.join(Prefs::FILE), br#"{"covers": "none"}"#).unwrap();
        let p = Prefs::load(&dir);
        assert_eq!(p.covers, Covers::Photos);
        assert!(p.covers_migrated);
        let saved: Prefs =
            serde_json::from_slice(&std::fs::read(dir.join(Prefs::FILE)).unwrap()).unwrap();
        assert!(saved.covers_migrated, "the marker is saved");
        assert_eq!(saved.covers, Covers::Photos);

        // A reader who picks "none" after the move keeps it.
        let mut p = p;
        p.covers = Covers::None;
        p.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir).covers, Covers::None);

        // "cards" is a choice of its own: untouched, marker and all.
        std::fs::write(dir.join(Prefs::FILE), br#"{"covers": "cards"}"#).unwrap();
        let p = Prefs::load(&dir);
        assert_eq!(p.covers, Covers::Cards);
        assert!(p.covers_migrated);
        assert_eq!(Prefs::load(&dir).covers, Covers::Cards);

        // The three choices of the prototype are still offered.
        assert_eq!(CoverMode::ALL.len(), 3);
    }

    #[test]
    fn quote_preferences_round_trip() {
        let dir = crate::testdir("prefs-quotes");
        let mut p = Prefs::default();
        assert_eq!(p.quote_mode, QuoteMode::AllRandom);
        assert!(p.favorite_quotes.is_empty());
        assert!(p.hidden_quotes.is_empty());
        assert_eq!(p.fixed_quote_id, None);

        p.quote_mode = QuoteMode::FavoritesRandom;
        p.favorite_quotes.insert(1);
        p.favorite_quotes.insert(19);
        p.hidden_quotes.insert(5);
        p.fixed_quote_id = Some(42);
        p.save(&dir).unwrap();

        let text = std::fs::read_to_string(dir.join(Prefs::FILE)).unwrap();
        assert!(
            text.contains(r#""quote_mode": "favorites_random""#),
            "{text}"
        );
        assert!(text.contains(r#""favorite_quotes": ["#), "{text}");
        assert!(text.contains(r#""hidden_quotes": ["#), "{text}");
        assert!(text.contains(r#""fixed_quote_id": 42"#), "{text}");

        let loaded = Prefs::load(&dir);
        assert_eq!(loaded.quote_mode, QuoteMode::FavoritesRandom);
        assert!(loaded.favorite_quotes.contains(&1));
        assert!(loaded.favorite_quotes.contains(&19));
        assert!(loaded.hidden_quotes.contains(&5));
        assert_eq!(loaded.fixed_quote_id, Some(42));

        // An older file without quote fields gets defaults
        std::fs::write(dir.join(Prefs::FILE), br#"{"size": 3}"#).unwrap();
        let old = Prefs::load(&dir);
        assert_eq!(old.quote_mode, QuoteMode::AllRandom);
        assert!(old.favorite_quotes.is_empty());
        assert!(old.hidden_quotes.is_empty());
        assert_eq!(old.fixed_quote_id, None);
    }

    #[test]
    fn refresh_interval_maps_to_pages() {
        assert_eq!(refresh_interval_pages(0), 1);
        assert_eq!(refresh_interval_pages(1), 10);
        assert_eq!(refresh_interval_pages(2), 30);
        assert_eq!(refresh_interval_pages(3), 0);
        // Older files and unknown values fall back to the default interval.
        assert_eq!(refresh_interval_pages(9), 30);
        let mut p = Prefs::default();
        assert_eq!(p.refresh_pages(), 10);
        p.refresh_interval = 0;
        assert_eq!(p.refresh_pages(), 1);
        p.refresh_interval = 3;
        assert_eq!(p.refresh_pages(), 0);
    }

    #[test]
    fn writing_mode_defaults_to_horizontal_for_an_older_file() {
        // A reader.json from before VERT-101 has no writing_mode: it reads
        // horizontally, as it always did.
        let old: Prefs = serde_json::from_str(r#"{"size":3,"underline":1}"#).unwrap();
        assert_eq!(old.writing_mode, 0);
        assert_eq!(
            old.style().writing_mode,
            aristotle_render::style::WritingMode::Horizontal
        );
        assert_eq!(Prefs::default().writing_mode, 0);

        // It round-trips, and a value out of range reads horizontally.
        let prefs = Prefs {
            writing_mode: 1,
            ..Prefs::default()
        };
        let encoded = serde_json::to_string(&prefs).unwrap();
        assert!(encoded.contains(r#""writing_mode":1"#), "{encoded}");
        let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.writing_mode, 1);
        assert_eq!(
            decoded.style().writing_mode,
            aristotle_render::style::WritingMode::VerticalRtl
        );
        // Out of range reads horizontally, like `WritingMode::from_index`.
        let wild = Prefs {
            writing_mode: 7,
            ..Prefs::default()
        };
        let wild = wild.clamped();
        assert_eq!(wild.writing_mode, 0);
        assert_eq!(wild.style().writing_mode.index(), 0);
    }

    #[test]
    fn new_typography_settings_default_for_an_older_file() {
        // A reader.json from before TYPE-102 has none of the three fields:
        // the modern layout stays on, the weight is normal and the guide
        // follows the text, as a fresh install.
        let old: Prefs = serde_json::from_str(r#"{"size":3,"underline":1}"#).unwrap();
        assert!(old.fine_typesetting, "fine typesetting is on by default");
        assert_eq!(old.font_weight, 400);
        assert_eq!(old.underline_scope, 0);
        assert_eq!(old.underline, 1, "the older fields keep their values");
        assert!(Prefs::default().fine_typesetting);
        assert_eq!(Prefs::default().font_weight, 400);
        assert_eq!(Prefs::default().underline_scope, 0);

        // All three round-trip through the file.
        let prefs = Prefs {
            fine_typesetting: false,
            font_weight: 600,
            underline_scope: 1,
            ..Prefs::default()
        };
        let encoded = serde_json::to_string(&prefs).unwrap();
        assert!(encoded.contains(r#""fine_typesetting":false"#), "{encoded}");
        assert!(encoded.contains(r#""font_weight":600"#), "{encoded}");
        assert!(encoded.contains(r#""underline_scope":1"#), "{encoded}");
        let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
        assert_eq!(
            (
                decoded.fine_typesetting,
                decoded.font_weight,
                decoded.underline_scope
            ),
            (false, 600, 1)
        );
    }

    #[test]
    fn weight_and_scope_are_clamped_and_reach_the_page() {
        let mut p = Prefs::default();
        // The engine takes 100 to 900; a file outside that is clamped.
        for (written, kept) in [
            (50u16, 100u16),
            (99, 100),
            (400, 400),
            (901, 900),
            (2000, 900),
        ] {
            let file = format!(r#"{{"font_weight":{written},"underline_scope":7}}"#);
            let read: Prefs = serde_json::from_str(&file).unwrap();
            let q = read.clamped();
            assert_eq!(q.font_weight, kept, "font_weight {written}");
            assert_eq!(q.underline_scope, 1, "underline_scope is clamped to 1");
        }
        // The weight goes to the renderer, the scope to the book.
        let style = p.style();
        assert_eq!(style.font_weight, 400);
        assert!(style.fine_typesetting);
        p.font_weight = 300;
        p.fine_typesetting = false;
        let style = p.style();
        assert_eq!(style.font_weight, 300);
        assert!(!style.fine_typesetting);
        assert_eq!(p.underline_scope(), UnderlineScope::TextOnly);
        p.underline_scope = 1;
        assert_eq!(p.underline_scope(), UnderlineScope::FullLine);
        p.underline_scope = 9;
        assert_eq!(p.underline_scope(), UnderlineScope::FullLine);
    }

    #[test]
    fn style_maps_cjk_indent_and_gap() {
        let mut p = Prefs::default();
        // Defaults: cjk_indent: 0 (2 字), cjk_gap: 2 (0.6 大)
        let s = p.style();
        assert_eq!(s.cjk_indent, 2);
        assert!((s.cjk_gap - 0.6).abs() < 1e-4);

        // cjk_indent: 1 (无), cjk_gap: 0 (无 0.0)
        p.cjk_indent = 1;
        p.cjk_gap = 0;
        let s = p.style();
        assert_eq!(s.cjk_indent, 0);
        assert!((s.cjk_gap - 0.0).abs() < 1e-4);

        // cjk_gap: 1 (小 0.3)
        p.cjk_gap = 1;
        let s = p.style();
        assert!((s.cjk_gap - 0.3).abs() < 1e-4);
    }

    #[test]
    fn book_fixed_prefs_round_trip_and_defaults() {
        // Older reader.json without book_fixed loads cleanly.
        let old: Prefs = serde_json::from_str(r#"{"size":3}"#).unwrap();
        assert!(old.book_fixed.is_empty());

        // CBZ defaults: fullscreen + split_spread + Manga RTL auto-detected.
        let cbz_rtl = old.fixed_layout_for("b1", aristotle_library::Format::Cbz, true);
        assert!(cbz_rtl.fullscreen);
        assert!(cbz_rtl.split_spread);
        assert_eq!(cbz_rtl.direction, PageDirection::Rtl);
        assert!(cbz_rtl.keep_images_in_night);

        // PDF defaults: non-fullscreen, non-split, LTR.
        let pdf_def = old.fixed_layout_for("b2", aristotle_library::Format::Pdf, false);
        assert!(!pdf_def.fullscreen);
        assert!(!pdf_def.split_spread);
        assert_eq!(pdf_def.direction, PageDirection::Ltr);

        // Per-book overrides round-trip and clamp out-of-range values.
        let mut prefs = Prefs::default();
        prefs.book_fixed.insert(
            "b1".into(),
            BookFixedPrefs {
                fit: Some(1),
                direction: Some(0),
                fullscreen: Some(false),
                auto_crop: Some(true),
                split_spread: Some(false),
                keep_images_in_night: Some(false),
                orientation: Some(2),
            },
        );
        let encoded = serde_json::to_string(&prefs).unwrap();
        let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
        let fl = decoded.fixed_layout_for("b1", aristotle_library::Format::Cbz, true);
        assert_eq!(fl.fit, FitMode::FitWidth);
        assert_eq!(fl.direction, PageDirection::Ltr);
        assert!(!fl.fullscreen);
        assert!(fl.auto_crop);
        assert!(!fl.split_spread);
        assert!(!fl.keep_images_in_night);
        assert_eq!(decoded.orientation_for_book("b1"), 2);
        assert_eq!(decoded.orientation_for_book("other"), 0);
    }

    #[test]
    fn translate_llm_starts_off_and_falls_back_to_the_free_services() {
        aristotle_i18n::with_language("en", || {
            let prefs = TranslateLlmPrefs::default();
            assert!(!prefs.enabled);
            assert_eq!(prefs.provider_index, 0);
            assert_eq!(prefs.endpoint, aristotle_net::translate::default_endpoint());
            assert_eq!(prefs.model, aristotle_net::translate::default_model());
            assert_eq!(prefs.target, "auto");
            assert_eq!(prefs.summary(), "Off");

            let config = prefs.to_translate_config();
            assert_eq!(config.backend, aristotle_net::translate::Backend::Auto);
            assert!(config.custom.is_none());
            assert!(config.target.is_none(), "auto lets the text decide");
            assert_eq!(
                config.timeouts,
                aristotle_net::translate::Config::default().timeouts
            );
        });
    }

    #[test]
    fn a_ready_translate_llm_becomes_the_readers_own_service() {
        let prefs = TranslateLlmPrefs {
            enabled: true,
            provider_index: 1,
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            api_key: "  sk-test  ".into(),
            model: " deepseek-chat ".into(),
            target: "en".into(),
        };
        let config = prefs.to_translate_config();
        assert_eq!(config.backend, aristotle_net::translate::Backend::Custom);
        let custom = config.custom.expect("the custom service is set");
        assert_eq!(
            custom.endpoint, "https://api.deepseek.com/v1/chat/completions",
            "the stored value is trimmed"
        );
        assert_eq!(custom.api_key, "sk-test");
        assert_eq!(custom.model, "deepseek-chat");
        assert_eq!(config.target.as_deref(), Some("en"));
        assert_eq!(config.timeouts, aristotle_net::translate::llm_timeouts());
    }

    #[test]
    fn an_unfinished_translate_llm_stays_on_the_free_services() {
        for prefs in [
            TranslateLlmPrefs {
                enabled: true,
                endpoint: "  ".into(),
                ..TranslateLlmPrefs::default()
            },
            TranslateLlmPrefs {
                enabled: true,
                model: String::new(),
                ..TranslateLlmPrefs::default()
            },
            TranslateLlmPrefs {
                enabled: false,
                ..TranslateLlmPrefs::default()
            },
        ] {
            let config = prefs.to_translate_config();
            assert_eq!(config.backend, aristotle_net::translate::Backend::Auto);
            assert!(config.custom.is_none());
        }
        // Disabled but complete: still the free services.
        let disabled = TranslateLlmPrefs {
            enabled: false,
            endpoint: "https://api.deepseek.com/v1".into(),
            model: "deepseek-chat".into(),
            ..TranslateLlmPrefs::default()
        };
        assert_eq!(
            disabled.to_translate_config().backend,
            aristotle_net::translate::Backend::Auto
        );
    }

    #[test]
    fn the_translate_llm_summary_names_the_state() {
        aristotle_i18n::with_language("en", || {
            let mut prefs = TranslateLlmPrefs::default();
            assert_eq!(prefs.summary(), "Off");

            prefs.enabled = true;
            prefs.endpoint.clear();
            assert_eq!(prefs.summary(), "Not configured yet");

            prefs.endpoint = "https://api.deepseek.com/v1/chat/completions".into();
            prefs.provider_index = 1;
            prefs.model = "deepseek-chat".into();
            assert_eq!(prefs.summary(), "DeepSeek · deepseek-chat");
            assert_eq!(prefs.provider_name(), "DeepSeek");

            // A long model name keeps its head and tail in the line.
            prefs.model = "Qwen/Qwen2.5-72B-Instruct-AWQ-very-long".into();
            let summary = prefs.summary();
            assert!(summary.starts_with("DeepSeek · Qwen/"), "{summary}");
            assert!(summary.ends_with("very-long"), "{summary}");
            assert!(summary.chars().count() < 60, "{summary}");
        });
    }

    #[test]
    fn the_translate_llm_key_is_masked() {
        aristotle_i18n::with_language("en", || {
            let mut prefs = TranslateLlmPrefs::default();
            assert_eq!(prefs.api_key_summary(), "Not set (tap to enter)");
            prefs.api_key = "sk-1234567890".into();
            let summary = prefs.api_key_summary();
            assert!(summary.contains("sk-1"), "{summary}");
            assert!(!summary.contains("67890"), "the whole key is never shown");
            assert!(!format!("{prefs:?}").contains("sk-1234567890"));
            prefs.set_endpoint(prefs.endpoint.clone());
            assert_eq!(prefs.api_key, "sk-1234567890");
            prefs.set_endpoint("https://other.example.com/v1".into());
            assert!(prefs.api_key.is_empty());
        });
    }

    #[test]
    fn translate_llm_round_trips_and_an_old_file_gets_the_defaults() {
        let prefs = Prefs {
            translate_llm: TranslateLlmPrefs {
                enabled: true,
                provider_index: 2,
                endpoint: "https://api.openai.com/v1/chat/completions".into(),
                api_key: "sk-openai".into(),
                model: "gpt-4o-mini".into(),
                target: "zh-Hans".into(),
            },
            ..Prefs::default()
        };
        let encoded = serde_json::to_string(&prefs).unwrap();
        let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.translate_llm, prefs.translate_llm);

        // A reader.json written before DICT-002 has no translate_llm: the
        // free translation keeps working.
        let old: Prefs = serde_json::from_str(r#"{"size":3,"sleep_minutes":30}"#).unwrap();
        assert_eq!(old.sleep_minutes, 30);
        assert_eq!(old.translate_llm, TranslateLlmPrefs::default());
        assert!(!old.translate_llm.enabled);
    }

    #[test]
    fn network_proxy_and_zlibrary_entry_round_trip_and_default_on_old_prefs() {
        let old: Prefs = serde_json::from_str(r#"{"size":3,"sleep_minutes":30}"#).unwrap();
        assert!(!old.network_proxy.enabled);
        assert!(old.network_proxy.url.is_empty());
        assert_eq!(
            old.network_proxy.scope,
            aristotle_net::ProxyScope::ExternalOnly
        );
        assert!(old.zlibrary_custom_entry.is_empty());

        let prefs = Prefs {
            network_proxy: aristotle_net::ProxyConfig {
                enabled: true,
                url: "socks5://192.168.1.10:1080".into(),
                scope: aristotle_net::ProxyScope::All,
            },
            zlibrary_custom_entry: "https://zlib.example.com".into(),
            ..Prefs::default()
        };
        let encoded = serde_json::to_string(&prefs).unwrap();
        let decoded: Prefs = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.network_proxy, prefs.network_proxy);
        assert_eq!(decoded.zlibrary_custom_entry, "https://zlib.example.com");
    }
}
