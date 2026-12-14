// SPDX-License-Identifier: AGPL-3.0-or-later
//! Theme package schema and layout validation shared by import and rendering.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use zeno::{Command, PathData};

use crate::geom::{min_target, Density, Rect, Screen};
use crate::nav::action::TAB;
use crate::screens::{home, library, quick_panel, reader};
use crate::tree::ActionId;

const MAX_PATH_BYTES: usize = 4096;
const MAX_PATH_COMMANDS: usize = 256;
const MAX_LAYOUT_ELEMENTS: usize = 128;

/// A v2 package with global tokens and layouts for the pages it customizes.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThemePackageV2 {
    /// Must be 2.
    pub schema_version: u32,
    /// Global appearance defaults.
    #[serde(default)]
    pub tokens: Appearance,
    /// Pages omitted from the package use their native layouts.
    pub pages: Pages,
}

/// Pages eligible for customization.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Pages {
    /// Home screen.
    pub home: Option<PageLayouts>,
    /// Book library.
    pub library: Option<PageLayouts>,
    /// Reader chrome.
    pub reader: Option<PageLayouts>,
    /// Quick controls.
    pub quick_panel: Option<PageLayouts>,
}

impl Pages {
    /// Keeps only layouts selected by the caller.
    pub fn retain(&mut self, mut selected: impl FnMut(Page) -> bool) {
        for (page, layout) in [
            (Page::Home, &mut self.home),
            (Page::Library, &mut self.library),
            (Page::Reader, &mut self.reader),
            (Page::QuickPanel, &mut self.quick_panel),
        ] {
            if !selected(page) {
                *layout = None;
            }
        }
    }
}

/// Independent configurations for upright and rotated screens.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PageLayouts {
    /// Upright layout.
    pub portrait: Layout,
    /// Optional rotated layout. When absent, the rotated page stays native.
    #[serde(default)]
    pub landscape: Option<Layout>,
}

/// The three drawable layers on a page, in paint order.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Layout {
    /// Non-interactive background elements.
    pub underlay: Vec<Decoration>,
    /// Controls bound to the page's native actions.
    pub slots: Vec<Slot>,
    /// Foreground elements, optionally interactive.
    pub overlay: Vec<Decoration>,
    /// Optional repeated library card.
    #[serde(alias = "card_template", skip_serializing_if = "Option::is_none")]
    pub card: Option<LibraryCard>,
    /// Optional studio declaration of the protected reader content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safe_content_zone: Option<ReaderSafeZone>,
}

/// Library card sizing and appearance shared by the studio and service.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct LibraryCard {
    /// Studio layout preset.
    pub layout: Option<CardLayout>,
    /// Service column count (including list mode).
    pub columns: Option<CardColumns>,
    /// Service frame name.
    pub frame: Option<CoverFrame>,
    /// Studio frame name.
    pub frame_style: Option<CoverFrame>,
    /// Gutter in reference pixels.
    pub gap: Option<f32>,
    /// Frame radius in reference pixels.
    pub radius: Option<f32>,
    /// Cover width divided by cover height.
    pub cover_ratio: Option<f32>,
    /// Whether to show progress and status.
    pub show_progress: Option<bool>,
    /// Whether to show a separate title.
    pub show_title: Option<bool>,
    /// Whether to show the author.
    pub show_author: Option<bool>,
    /// Card appearance overrides.
    pub style: Appearance,
}

impl LibraryCard {
    /// Number of columns, with one meaning list mode.
    pub fn columns(&self) -> usize {
        self.columns
            .map(CardColumns::count)
            .or_else(|| self.layout.map(CardLayout::count))
            .unwrap_or(3)
    }

    /// Resolved cover ornament.
    pub fn frame(&self) -> CoverFrame {
        self.frame.or(self.frame_style).unwrap_or_default()
    }
}

/// Named studio layouts.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CardLayout {
    /// Two columns.
    #[serde(rename = "grid_2", alias = "grid-2", alias = "2-column")]
    Grid2,
    /// Three columns.
    #[serde(rename = "grid_3", alias = "grid-3", alias = "3-column")]
    Grid3,
    /// Four columns.
    #[serde(rename = "grid_4", alias = "grid-4", alias = "4-column")]
    Grid4,
    /// Single-column list.
    List,
}

impl CardLayout {
    fn count(self) -> usize {
        match self {
            Self::Grid2 => 2,
            Self::Grid3 => 3,
            Self::Grid4 => 4,
            Self::List => 1,
        }
    }
}

/// Wire representations of a card's column count.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum CardColumns {
    /// Numeric column count.
    Count(u8),
    /// Named count, including `list`.
    Named(CardLayout),
}

impl CardColumns {
    fn count(self) -> usize {
        match self {
            Self::Count(count) => count.into(),
            Self::Named(layout) => layout.count(),
        }
    }
}

/// Cover frame ornament.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverFrame {
    /// No frame.
    #[default]
    #[serde(alias = "borderless")]
    None,
    /// Bound spine at the left.
    Spine,
    /// Stamp perforations.
    #[serde(alias = "perforated")]
    Stamp,
    /// Instant-photo mat.
    #[serde(alias = "instant")]
    Polaroid,
    /// Hard drop shadow (service preset).
    Shadow,
}

/// Studio marker for the immutable reader content zone.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReaderSafeZone {
    top_ratio: f32,
    bottom_ratio: f32,
    locked: bool,
}

/// A native control and its optional theme overrides.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    /// Page-local action.
    pub action: ActionId,
    /// Position and dimensions. Must be absent for protected quick controls.
    #[serde(default)]
    pub placement: Option<Placement>,
    /// Whether to suppress the control.
    #[serde(default)]
    pub hidden: bool,
    /// Optional custom label.
    #[serde(default)]
    pub label: Option<String>,
    /// Optional SVG icon path.
    #[serde(default)]
    pub svg_path: Option<String>,
    /// Optional style overrides.
    #[serde(default)]
    pub style: Appearance,
}

/// A background or foreground ornament.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Decoration {
    /// Placement of the ornament, also its touch target when bound.
    pub placement: Placement,
    /// Its image, path, text or shape.
    pub content: DecorationContent,
    /// Optional action, available only on the overlay.
    #[serde(default)]
    pub action: Option<ActionId>,
    /// Optional style overrides.
    #[serde(default)]
    pub style: Appearance,
}

/// Supported drawable content. SVGs and images fit the placement uniformly.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecorationContent {
    /// SVG path data.
    Svg {
        /// The SVG `d` attribute.
        path: String,
    },
    /// A package PNG.
    Image {
        /// Package-relative path, under `assets/`.
        asset: String,
    },
    /// Text, optionally containing supported dynamic placeholders.
    Text {
        /// Text template.
        text: String,
    },
    /// A line.
    Line,
    /// A rectangular frame.
    Frame,
}

/// The position of a rectangle's chosen anchor in its parent.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    /// The point on the rectangle aligned to `(x, y)`.
    pub anchor: Anchor,
    /// Horizontal position as thousandths of the parent width.
    pub x: u16,
    /// Vertical position as thousandths of the parent height.
    pub y: u16,
    /// Width in reference pixels at 300 DPI.
    pub width: u16,
    /// Height in reference pixels at 300 DPI.
    pub height: u16,
}

/// The nine alignment points on a rectangle.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// Top-left corner.
    TopLeft,
    /// Midpoint of the top edge.
    Top,
    /// Top-right corner.
    TopRight,
    /// Midpoint of the left edge.
    Left,
    /// Center of the rectangle.
    Center,
    /// Midpoint of the right edge.
    Right,
    /// Bottom-left corner.
    BottomLeft,
    /// Midpoint of the bottom edge.
    Bottom,
    /// Bottom-right corner.
    BottomRight,
}

impl Anchor {
    fn offset(self, width: i32, height: i32) -> (i32, i32) {
        use Anchor::*;
        match self {
            TopLeft => (0, 0),
            Top => (width / 2, 0),
            TopRight => (width, 0),
            Left => (0, height / 2),
            Center => (width / 2, height / 2),
            Right => (width, height / 2),
            BottomLeft => (0, height),
            Bottom => (width / 2, height),
            BottomRight => (width, height),
        }
    }
}

/// Appearance overrides. Lengths use the same reference pixels as placements.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Appearance {
    /// Gray level from 0 (black) to 15 (white).
    pub gray: Option<u8>,
    /// Optional paper gray for a card mat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_gray: Option<u8>,
    /// Optional studio corner treatment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner_style: Option<CornerStyle>,
    /// Width of a visible stroke.
    #[serde(deserialize_with = "reference_px")]
    pub stroke_width: Option<u16>,
    /// Corner radius.
    #[serde(deserialize_with = "reference_px")]
    pub corner_radius: Option<u16>,
    /// Font size.
    #[serde(deserialize_with = "reference_px")]
    pub font_size: Option<u16>,
    /// Stroke pattern.
    pub line_style: Option<LineStyle>,
}

fn reference_px<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u16>, D::Error> {
    Option::<f64>::deserialize(deserializer)?
        .map(|value| {
            if (0.0..=f64::from(u16::MAX)).contains(&value) {
                Ok(value.round() as u16)
            } else {
                Err(serde::de::Error::custom("invalid reference pixel value"))
            }
        })
        .transpose()
}

impl Appearance {
    /// Converts a visible stroke to device pixels with a two-pixel floor.
    pub fn stroke_px(&self, density: Density) -> Option<i32> {
        self.stroke_width
            .map(|width| density.px(i32::from(width)).max(2))
    }
}

/// Studio corner treatments.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerStyle {
    /// Rounded corners.
    Round,
    /// Right-angle corners.
    Square,
    /// Chamfered corners.
    Chamfer,
}

/// Supported line treatments.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
    /// Solid line.
    Solid,
    /// Dashed line.
    Dashed,
    /// Double line.
    Double,
    /// Dotted line.
    Dotted,
    /// Hand-drawn outline.
    #[serde(alias = "hand")]
    HandDrawn,
}

/// The page determines which action IDs can be bound by a theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// Home screen.
    Home,
    /// Book library.
    Library,
    /// Reader chrome.
    Reader,
    /// Quick controls.
    QuickPanel,
}

impl Page {
    /// The pages in theme selection order.
    pub const ALL: [Self; 4] = [Self::Home, Self::Library, Self::Reader, Self::QuickPanel];

    /// The portrait and optional landscape layout for this page.
    pub fn layouts(self, pages: &Pages) -> Option<&PageLayouts> {
        match self {
            Self::Home => pages.home.as_ref(),
            Self::Library => pages.library.as_ref(),
            Self::Reader => pages.reader.as_ref(),
            Self::QuickPanel => pages.quick_panel.as_ref(),
        }
    }
}

// Only stable actions from the themeable page itself. Unbounded library item
// IDs and actions belonging to nested dialogs are unavailable.
const HOME_ACTIONS: &[ActionId] = &[
    home::action::RESUME,
    home::action::ALL_BOOKS,
    home::action::NEXT_QUOTE,
    TAB,
    TAB + 1,
    TAB + 2,
];

const LIBRARY_ACTIONS: &[ActionId] = &[
    library::action::RESUME,
    library::action::SEARCH,
    library::action::SORT,
    library::action::PREV_PAGE,
    library::action::NEXT_PAGE,
    library::action::JUMP,
    library::action::BACK,
    library::action::TOGGLE_LAYOUT,
    library::action::WIFI_TRANSFER,
    library::action::CLOUD_LIBRARY,
    library::action::SCAN,
    library::action::SHELF_CREATE,
    library::action::SHELF_MANAGE_BOOKS,
    library::action::FILTER,
    library::action::VIEW,
    library::action::VIEW + 1,
    library::action::VIEW + 2,
    library::action::VIEW + 3,
    library::action::VIEW + 4,
    TAB,
    TAB + 1,
    TAB + 2,
];

const READER_ACTIONS: &[ActionId] = &[
    reader::action::BACK,
    reader::action::CONTENTS,
    reader::action::BOOKMARK,
    reader::action::PREV_CHAPTER,
    reader::action::NEXT_CHAPTER,
    reader::action::TYPESET,
    reader::action::SEARCH,
    reader::action::MARKS,
    reader::action::GOTO,
    reader::action::MENU,
    reader::action::BARS,
    reader::action::TTS_TOGGLE,
    reader::action::LIGHT,
    reader::action::FONT,
    reader::action::FONT_LIST,
    reader::action::SIZE_DOWN,
    reader::action::SIZE_UP,
    reader::action::SPACING,
    reader::action::MARGINS,
    reader::action::LIGHT_DOWN,
    reader::action::LIGHT_UP,
    reader::action::LIGHT_SET,
    reader::action::NIGHT,
    reader::action::PULL_SYNC,
    reader::action::PUSH_SYNC,
];

/// Complete action set required in a quick-panel layout.
pub const QUICK_PANEL_ACTIONS: [ActionId; 18] = {
    use quick_panel::action::*;
    [
        FRONTLIGHT,
        AUTO_BRIGHTNESS,
        BRIGHTNESS_SET,
        BRIGHTNESS_DOWN,
        BRIGHTNESS_UP,
        WIFI,
        AIRPLANE,
        BLUETOOTH,
        SLEEP,
        REBOOT,
        REBOOT_CONFIRM,
        REBOOT_CANCEL,
        POWEROFF,
        POWEROFF_CONFIRM,
        POWEROFF_CANCEL,
        ROTATE,
        CLOSE,
        DISMISS,
    ]
};

/// Whether the action can be bound on this page.
pub fn allows_action(page: Page, id: ActionId) -> bool {
    let actions = match page {
        Page::Home => {
            return HOME_ACTIONS.contains(&id)
                || (home::action::RECENT..home::action::RECENT + home::RECENT_BOOKS as ActionId)
                    .contains(&id);
        }
        Page::Library => LIBRARY_ACTIONS,
        Page::Reader => READER_ACTIONS,
        Page::QuickPanel => &QUICK_PANEL_ACTIONS,
    };
    actions.contains(&id)
}

/// Whether the renderer must keep the native control and draw it above theme
/// decorations. The backdrop and power-confirmation views keep native hit ordering.
pub fn is_locked_quick_action(id: ActionId) -> bool {
    use quick_panel::action::*;
    matches!(
        id,
        CLOSE | DISMISS | REBOOT_CONFIRM | REBOOT_CANCEL | POWEROFF_CONFIRM | POWEROFF_CANCEL
    )
}

/// A package failed its structural or geometric validation.
#[derive(Debug, PartialEq, Eq)]
pub struct ThemeError(String);

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for ThemeError {}

fn invalid(reason: impl Into<String>) -> ThemeError {
    ThemeError(reason.into())
}

fn bounds(screen: Screen) -> Result<Rect, ThemeError> {
    Screen::new(screen.width, screen.height, screen.density.dpi()).map_err(invalid)?;
    Ok(Rect::new(0, 0, screen.width as i32, screen.height as i32))
}

/// Resolves a slot's physical size and its anchored position on the screen.
/// Rejects empty, out-of-range and overhanging rectangles.
pub fn resolve_slot_rect(placement: &Placement, screen: Screen) -> Result<Rect, ThemeError> {
    let parent = bounds(screen)?;
    let Placement {
        anchor,
        x,
        y,
        width,
        height,
    } = *placement;
    if x > 1000 || y > 1000 || width == 0 || height == 0 {
        return Err(invalid("invalid relative position or physical size"));
    }

    let width = screen.density.px(i32::from(width));
    let height = screen.density.px(i32::from(height));
    let (dx, dy) = anchor.offset(width, height);
    let x = (parent.w * i32::from(x) + 500) / 1000;
    let y = (parent.h * i32::from(y) + 500) / 1000;
    let rect = Rect::new(x - dx, y - dy, width, height);
    if parent.contains_rect(&rect) {
        Ok(rect)
    } else {
        Err(invalid("element is outside the screen"))
    }
}

/// Checks a package-relative PNG name and returns its portable basename.
pub fn asset_file_name(path: &str) -> Option<&str> {
    let name = path.strip_prefix("assets/")?;
    let stem = name.strip_suffix(".png")?;
    (!stem.is_empty()
        && stem.len() <= 96
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    .then_some(name)
}

impl ThemePackageV2 {
    /// Visits all supplied layouts, in portrait/landscape order per page.
    pub fn layouts(&self) -> impl Iterator<Item = (Page, bool, &Layout)> {
        Page::ALL
            .into_iter()
            .filter_map(|page| Some((page, page.layouts(&self.pages)?)))
            .flat_map(|(page, layouts)| {
                [(page, false, &layouts.portrait)]
                    .into_iter()
                    .chain(layouts.landscape.iter().map(move |l| (page, true, l)))
            })
    }

    /// All PNG references in the supplied layouts, in package order.
    pub fn asset_paths(&self) -> impl Iterator<Item = &str> {
        self.layouts().flat_map(|(_, _, layout)| {
            layout
                .underlay
                .iter()
                .chain(&layout.overlay)
                .filter_map(|item| match &item.content {
                    DecorationContent::Image { asset } => Some(asset.as_str()),
                    _ => None,
                })
        })
    }
}

/// Validates structure, action bindings and geometry on both the smallest
/// supported device and the current device, in each supplied orientation.
pub fn validate_theme(theme: &ThemePackageV2, current: Screen) -> Result<(), ThemeError> {
    if theme.schema_version != 2 {
        return Err(invalid("unsupported theme schema version"));
    }
    if theme.layouts().next().is_none() {
        return Err(invalid("theme has no page layouts"));
    }
    bounds(current)?;
    validate_appearance(&theme.tokens)?;
    let smallest = Screen::new(600, 800, 167).map_err(invalid)?;
    for (page, landscape, layout) in theme.layouts() {
        let validate = || {
            validate_layout(page, layout)?;
            for screen in [smallest, current] {
                let short = screen.width.min(screen.height);
                let long = screen.width.max(screen.height);
                let (width, height) = if landscape {
                    (long, short)
                } else {
                    (short, long)
                };
                validate_geometry(
                    page,
                    layout,
                    Screen {
                        width,
                        height,
                        ..screen
                    },
                )?;
            }
            Ok::<(), ThemeError>(())
        };
        validate().map_err(|err| {
            let orientation = if landscape { "landscape" } else { "portrait" };
            invalid(format!("{page:?} {orientation}: {err}"))
        })?;
    }
    Ok(())
}

fn validate_layout(page: Page, layout: &Layout) -> Result<(), ThemeError> {
    if let Some(card) = &layout.card {
        let columns = card.columns();
        if page != Page::Library
            || !(1..=4).contains(&columns)
            || card.layout.is_some_and(|mode| mode.count() != columns)
            || card
                .frame
                .zip(card.frame_style)
                .is_some_and(|(a, b)| a != b)
            || card.gap.is_some_and(|n| !(0.0..=48.0).contains(&n))
            || card.radius.is_some_and(|n| !(0.0..=48.0).contains(&n))
            || card.cover_ratio.is_some_and(|n| !(0.3..=1.0).contains(&n))
        {
            return Err(invalid("invalid library card template"));
        }
        validate_appearance(&card.style)?;
    }
    if let Some(zone) = &layout.safe_content_zone {
        if page != Page::Reader
            || !zone.locked
            || zone.top_ratio != 0.12
            || zone.bottom_ratio != 0.88
        {
            return Err(invalid("reader content zone must stay locked"));
        }
    }
    if layout.underlay.len() + layout.slots.len() + layout.overlay.len() > MAX_LAYOUT_ELEMENTS {
        return Err(invalid("too many layout elements"));
    }
    let mut quick_actions = HashSet::new();
    for slot in &layout.slots {
        if !allows_action(page, slot.action) {
            return Err(invalid(format!(
                "action {} is not available on this page",
                slot.action
            )));
        }
        if page == Page::QuickPanel && !quick_actions.insert(slot.action) {
            return Err(invalid(format!("duplicate quick action {}", slot.action)));
        }
        if page == Page::QuickPanel && is_locked_quick_action(slot.action) {
            if slot.hidden
                || slot.placement.is_some()
                || slot.label.is_some()
                || slot.svg_path.is_some()
                || slot.style != Appearance::default()
            {
                return Err(invalid(format!(
                    "quick action {} must keep its native control",
                    slot.action
                )));
            }
        } else if !slot.hidden && slot.placement.is_none() {
            return Err(invalid(format!(
                "missing placement for action {}",
                slot.action
            )));
        }
        validate_appearance(&slot.style)?;
        if let Some(path) = &slot.svg_path {
            validate_path(path)?;
        }
    }
    if page == Page::QuickPanel && quick_actions.len() != QUICK_PANEL_ACTIONS.len() {
        return Err(invalid("quick panel must map all 18 actions"));
    }

    for (item, overlay) in layout
        .underlay
        .iter()
        .map(|item| (item, false))
        .chain(layout.overlay.iter().map(|item| (item, true)))
    {
        if let Some(id) = item.action {
            if !overlay
                || !allows_action(page, id)
                || (page == Page::QuickPanel && is_locked_quick_action(id))
            {
                return Err(invalid(format!("decoration cannot bind action {id}")));
            }
        }
        validate_appearance(&item.style)?;
        match &item.content {
            DecorationContent::Svg { path } => validate_path(path)?,
            DecorationContent::Image { asset } if asset_file_name(asset).is_none() => {
                return Err(invalid("invalid PNG asset reference"));
            }
            _ => (),
        }
    }

    if page == Page::Home {
        let entry = |id| [home::action::ALL_BOOKS, TAB + 1, TAB + 2].contains(&id);
        if !layout.slots.iter().any(|s| !s.hidden && entry(s.action))
            && !layout.overlay.iter().any(|d| d.action.is_some_and(entry))
        {
            return Err(invalid("home must keep a library or settings entry"));
        }
    }
    Ok(())
}

fn validate_geometry(page: Page, layout: &Layout, screen: Screen) -> Result<(), ThemeError> {
    let parent = bounds(screen)?;
    let min = min_target(screen.density);
    let mut targets = Vec::new();
    if page == Page::QuickPanel {
        let close = native_quick_close(parent.w, screen.density);
        // Leave a usable corner of the native dismissal backdrop uncovered.
        let dismiss = Rect::new(parent.w - min, parent.h - min, min, min);
        if !parent.contains_rect(&close)
            || !parent.contains_rect(&dismiss)
            || close.intersects(&dismiss)
        {
            return Err(invalid("native quick controls do not fit"));
        }
        targets.extend([close, dismiss]);
    }
    let mut validate = |placement, action| {
        let rect = resolve_slot_rect(placement, screen)?;
        if let Some(id) = action {
            if rect.w < min || rect.h < min {
                return Err(invalid(format!(
                    "action {id} has a touch target smaller than 9mm"
                )));
            }
            if page == Page::Reader
                && !reader::zones(parent)
                    .iter()
                    .any(|(zone, band)| *zone == reader::Zone::Menu && band.contains_rect(&rect))
            {
                return Err(invalid(format!("reader action {id} leaves the menu bands")));
            }
            if targets.iter().any(|target| rect.intersects(target)) {
                return Err(invalid(format!(
                    "action {id} overlaps another touch target"
                )));
            }
            targets.push(rect);
        }
        Ok(())
    };
    for slot in &layout.slots {
        if let Some(placement) = &slot.placement {
            validate(placement, (!slot.hidden).then_some(slot.action))?;
        }
    }
    for decoration in layout.underlay.iter().chain(&layout.overlay) {
        validate(&decoration.placement, decoration.action)?;
    }
    Ok(())
}

fn native_quick_close(width: i32, density: Density) -> Rect {
    // Mirrors quick_panel's native header, including centered card rounding.
    let pad = density.px(12);
    let card_width = density.px(960).min(width - 2 * pad);
    let right = (width + card_width + 1) / 2 - pad;
    let min = min_target(density);
    Rect::new(right - min, density.px(8) + pad, min, min)
}

fn validate_appearance(appearance: &Appearance) -> Result<(), ThemeError> {
    if appearance
        .gray
        .into_iter()
        .chain(appearance.fill_gray)
        .any(|gray| gray > 15)
    {
        return Err(invalid("gray level must be in 0..=15"));
    }
    Ok(())
}

fn validate_path(path: &str) -> Result<(), ThemeError> {
    let start = path.trim_start_matches([' ', '\t', '\n', '\r', '\x0c']);
    if path.len() > MAX_PATH_BYTES || !start.starts_with(['M', 'm']) || path.contains('\0') {
        return Err(invalid("invalid SVG path length or starting command"));
    }
    validate_path_arguments(start)?;
    zeno::validate_svg(path).map_err(|pos| invalid(format!("invalid SVG path at byte {pos}")))?;
    for (i, command) in path.commands().enumerate() {
        if i >= MAX_PATH_COMMANDS {
            return Err(invalid("too many expanded SVG path commands"));
        }
        let safe = |p: zeno::Point| p.x.abs() <= 32_768.0 && p.y.abs() <= 32_768.0;
        let valid = match command {
            Command::MoveTo(p) | Command::LineTo(p) => safe(p),
            Command::QuadTo(c, p) => safe(c) && safe(p),
            Command::CurveTo(c1, c2, p) => safe(c1) && safe(c2) && safe(p),
            Command::Close => true,
        };
        if !valid {
            return Err(invalid("SVG coordinate exceeds the safe bounds"));
        }
    }
    Ok(())
}

// Zeno can silently stop after consuming a partial final argument group.
// Check the groups and raw numeric range before asking zeno to expand arcs.
fn validate_path_arguments(mut rest: &str) -> Result<(), ThemeError> {
    let mut groups = 0;
    while let Some((&command, tail)) = rest.as_bytes().split_first() {
        let arity = match command.to_ascii_lowercase() {
            b'z' => 0,
            b'h' | b'v' => 1,
            b'm' | b'l' | b't' => 2,
            b's' | b'q' => 4,
            b'c' => 6,
            b'a' => 7,
            _ => return Err(invalid("unknown SVG path command")),
        };
        rest = std::str::from_utf8(tail)
            .map_err(|_| invalid("SVG path must use ASCII commands"))?
            .trim_start_matches(svg_space);
        loop {
            for argument in 0..arity {
                if arity == 7 && argument < 2 && rest.starts_with('-') {
                    return Err(invalid("negative SVG arc radius"));
                }
                if arity == 7 && matches!(argument, 3 | 4) {
                    match rest.as_bytes().first() {
                        Some(b'0' | b'1') => rest = &rest[1..],
                        _ => return Err(invalid("invalid SVG arc flag")),
                    }
                } else {
                    rest = read_svg_number(rest)?;
                }
                rest = rest.trim_start_matches(svg_space);
                if let Some(after_comma) = rest.strip_prefix(',') {
                    rest = after_comma.trim_start_matches(svg_space);
                    if rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
                        return Err(invalid("misplaced SVG argument separator"));
                    }
                }
            }
            groups += 1;
            if groups > MAX_PATH_COMMANDS {
                return Err(invalid("too many SVG path commands"));
            }
            if arity == 0 || rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_alphabetic())
            {
                break;
            }
        }
    }
    Ok(())
}

fn svg_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn read_svg_number(input: &str) -> Result<&str, ThemeError> {
    let unsigned = input.strip_prefix(['-', '+']).unwrap_or(input);
    let whole = unsigned.trim_start_matches(|c: char| c.is_ascii_digit());
    let fraction = whole.strip_prefix('.').map_or(whole, |s| {
        s.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    let number = &input[..input.len() - fraction.len()];
    match number.parse::<f32>() {
        Ok(value) if value.abs() <= 32_768.0 => Ok(fraction),
        _ => Err(invalid("missing or out-of-range SVG path argument")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current() -> Screen {
        Screen::new(1072, 1448, 300).unwrap()
    }

    fn at(x: u16, y: u16) -> Placement {
        Placement {
            anchor: Anchor::Center,
            x,
            y,
            width: 106,
            height: 106,
        }
    }

    fn slot(action: ActionId, placement: Option<Placement>) -> Slot {
        Slot {
            action,
            placement,
            hidden: false,
            label: None,
            svg_path: None,
            style: Appearance::default(),
        }
    }

    fn page(portrait: Layout) -> Option<PageLayouts> {
        Some(PageLayouts {
            portrait,
            landscape: None,
        })
    }

    fn home_theme() -> ThemePackageV2 {
        ThemePackageV2 {
            schema_version: 2,
            tokens: Appearance::default(),
            pages: Pages {
                home: page(Layout {
                    slots: vec![slot(home::action::ALL_BOOKS, Some(at(500, 500)))],
                    ..Layout::default()
                }),
                ..Pages::default()
            },
        }
    }

    #[test]
    fn anchors_and_strokes_resolve_at_both_densities() {
        let small = Screen::new(600, 800, 167).unwrap();
        let placement = Placement {
            anchor: Anchor::BottomRight,
            ..at(1000, 1000)
        };
        assert_eq!(
            resolve_slot_rect(&placement, small),
            Ok(Rect::new(541, 741, 59, 59))
        );
        assert_eq!(
            resolve_slot_rect(&placement, current()),
            Ok(Rect::new(966, 1342, 106, 106))
        );
        let style = Appearance {
            stroke_width: Some(3),
            ..Appearance::default()
        };
        assert_eq!(style.stroke_px(small.density), Some(2));
        assert_eq!(style.stroke_px(current().density), Some(3));
        assert!(resolve_slot_rect(&at(1001, 999), small).is_err());
        assert!(resolve_slot_rect(&at(0, 0), small).is_err());
    }

    #[test]
    fn checks_minimum_and_current_geometry_and_each_orientation() {
        let mut theme = home_theme();
        assert!(validate_theme(&theme, current()).is_ok());
        assert!(validate_theme(&theme, Screen::new(1448, 1072, 300).unwrap()).is_ok());
        assert!(validate_theme(&theme, Screen::new(120, 200, 600).unwrap()).is_err());
        let home = theme.pages.home.as_mut().unwrap();
        home.landscape = Some(home.portrait.clone());
        home.landscape.as_mut().unwrap().slots[0].placement = Some(at(0, 0));
        assert!(validate_theme(&theme, current())
            .unwrap_err()
            .to_string()
            .contains("landscape"));

        theme.pages.home.as_mut().unwrap().landscape = None;
        let layout = &mut theme.pages.home.as_mut().unwrap().portrait;
        layout.slots[0].placement.as_mut().unwrap().width = 105;
        assert!(validate_theme(&theme, current())
            .unwrap_err()
            .to_string()
            .contains("9mm"));
        theme.pages.home.as_mut().unwrap().portrait.slots[0].placement = Some(at(500, 500));
        let layout = &mut theme.pages.home.as_mut().unwrap().portrait;
        layout
            .slots
            .push(slot(home::action::RESUME, Some(at(598, 500))));
        assert!(validate_theme(&theme, current())
            .unwrap_err()
            .to_string()
            .contains("overlaps"));
    }

    #[test]
    fn enforces_page_action_and_reader_content_boundaries() {
        let mut theme = home_theme();
        theme.schema_version = 1;
        assert!(validate_theme(&theme, current()).is_err());
        theme.schema_version = 2;
        theme.pages.home.as_mut().unwrap().portrait.slots[0].action = quick_panel::action::WIFI;
        assert!(validate_theme(&theme, current()).is_err());
        theme.pages.home.as_mut().unwrap().portrait.slots[0].action = home::action::RESUME;
        assert!(validate_theme(&theme, current()).is_err());

        theme.pages.home = None;
        theme.pages.reader = page(Layout {
            overlay: vec![Decoration {
                placement: Placement {
                    anchor: Anchor::Top,
                    ..at(500, 0)
                },
                content: DecorationContent::Text {
                    text: "{{date}}".into(),
                },
                action: Some(reader::action::MENU),
                style: Appearance::default(),
            }],
            ..Layout::default()
        });
        assert!(validate_theme(&theme, current()).is_ok());
        let decoration = &mut theme.pages.reader.as_mut().unwrap().portrait.overlay[0];
        decoration.placement.y = 500;
        assert!(validate_theme(&theme, current()).is_err());
        theme.pages.reader.as_mut().unwrap().portrait.overlay[0].action = None;
        assert!(validate_theme(&theme, current()).is_ok());
    }

    #[test]
    fn quick_panel_requires_all_actions_and_preserves_every_protected_control() {
        let mut next = 0;
        let slots = QUICK_PANEL_ACTIONS
            .iter()
            .map(|&id| {
                let placement = if is_locked_quick_action(id) {
                    None
                } else {
                    let placement = at(100 + next % 4 * 250, 220 + next / 4 * 160);
                    next += 1;
                    Some(placement)
                };
                slot(id, placement)
            })
            .collect::<Vec<_>>();
        let mut theme = ThemePackageV2 {
            schema_version: 2,
            tokens: Appearance::default(),
            pages: Pages {
                quick_panel: page(Layout {
                    slots: slots.clone(),
                    ..Layout::default()
                }),
                ..Pages::default()
            },
        };
        assert!(validate_theme(&theme, current()).is_ok());
        for i in (0..slots.len()).filter(|&i| is_locked_quick_action(slots[i].action)) {
            theme.pages.quick_panel.as_mut().unwrap().portrait.slots[i].hidden = true;
            assert!(validate_theme(&theme, current()).is_err());
            let candidate = &mut theme.pages.quick_panel.as_mut().unwrap().portrait.slots[i];
            candidate.hidden = false;
            candidate.placement = Some(at(500, 800));
            assert!(validate_theme(&theme, current()).is_err());
            theme.pages.quick_panel.as_mut().unwrap().portrait.slots[i].placement = None;

            theme.pages.quick_panel.as_mut().unwrap().portrait.slots[i].label =
                Some("Cancel".into());
            assert!(validate_theme(&theme, current()).is_err());
            theme.pages.quick_panel.as_mut().unwrap().portrait.slots[i].label = None;
        }
        theme
            .pages
            .quick_panel
            .as_mut()
            .unwrap()
            .portrait
            .slots
            .pop();
        assert!(validate_theme(&theme, current()).is_err());
    }

    #[test]
    fn reserved_quick_close_matches_the_native_header() {
        use crate::text::{FamilyId, Fonts, TextEngine};
        use crate::theme::Styles;
        use crate::tree::{NodeId, Tree};
        use crate::ui::Ui;

        for (w, h, dpi) in [(600, 800, 167), (1072, 1448, 300), (1449, 1072, 300)] {
            let screen = Screen::new(w, h, dpi).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let mut tree = Tree::new();
            let panel = quick_panel::build_quick_panel(&mut tree, &styles, &Default::default());
            tree.set_root(panel);
            let mut ui = Ui::with_screen(tree, TextEngine::new(Fonts::embedded()), screen);
            ui.render();
            let close = (0..ui.tree.len() as u32)
                .map(NodeId)
                .find(|&id| ui.tree.node(id).action == Some(quick_panel::action::CLOSE))
                .unwrap();
            assert_eq!(
                ui.tree.rect(close),
                native_quick_close(w as i32, screen.density)
            );
        }
    }

    #[test]
    fn svg_validation_rejects_malformed_large_and_implicit_command_streams() {
        assert!(validate_path("M0 0 L5 5 10 5 Z").is_ok());
        assert!(validate_path("M0 0 L5 5 ").is_ok());
        for path in [
            "",
            "M0",
            "M0 0 L0",
            "M0 0? L5 5",
            "M0 0\0",
            "M100000000 0 L1 1",
        ] {
            assert!(validate_path(path).is_err(), "accepted path {path:?}");
        }
        assert!(validate_path(&format!("M0 0 L{}", "1 1 ".repeat(MAX_PATH_COMMANDS))).is_err());
        assert!(validate_path(&format!("M0 0{}", " ".repeat(MAX_PATH_BYTES))).is_err());
    }
}
