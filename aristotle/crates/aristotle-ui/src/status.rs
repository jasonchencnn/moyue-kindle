// SPDX-License-Identifier: AGPL-3.0-or-later
//! The status bar at the top of the screens: the slogan on the left, the
//! loading area in the middle and the wireless link with the battery on
//! the right, alongside the quick controls button.
//!
//! The bar is built with its screen. The Wi-Fi icon and loading area can be
//! updated in place. The loading area is empty while nothing loads and
//! stands in the room left by the slogan and battery.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::geom::{Rect, Size, MIN_TARGET};
use crate::icons::Icon;
use crate::text::{Align, Paragraph, TextStyle};
use crate::theme::INK;
use crate::tree::{Constraints, Cross, Kind, Node, NodeId, PaintCx, Refresh, Tree, Widget};
use crate::widgets::{Battery, ProgressBar};

use aristotle_i18n::{tr, Msg};
use aristotle_screen::WifiBadge;

/// Actions sent by the global status bar.
pub mod action {
    use crate::tree::ActionId;

    /// Open the global quick controls.
    // Keep global chrome below the Wi-Fi screen's dynamic row actions.
    pub const QUICK_PANEL: ActionId = 99;
}

static SHOW_BATTERY_PCT: AtomicBool = AtomicBool::new(true);
/// Encoded global top-bar wireless badge:
/// 0..=4 = Connected (3 is the preview default), 5 = Disconnected,
/// 6 = Off, 7 = Airplane.
static WIFI_BADGE: AtomicU8 = AtomicU8::new(3);

/// Set the wireless badge shown in the global top status bar.
pub fn set_wifi_badge(badge: WifiBadge) {
    let code = match badge {
        WifiBadge::Connected { signal } => signal.min(4),
        WifiBadge::Disconnected => 5,
        WifiBadge::Off => 6,
        WifiBadge::Airplane => 7,
    };
    WIFI_BADGE.store(code, Ordering::Relaxed);
}

/// Current wireless badge shown in the global top status bar.
pub fn wifi_badge() -> WifiBadge {
    match WIFI_BADGE.load(Ordering::Relaxed) {
        5 => WifiBadge::Disconnected,
        6 => WifiBadge::Off,
        7 => WifiBadge::Airplane,
        signal => WifiBadge::Connected { signal },
    }
}

/// Icon corresponding to a [`WifiBadge`] in the top status bar.
pub fn wifi_badge_icon(badge: WifiBadge) -> Icon {
    match badge {
        WifiBadge::Airplane => Icon::Airplane,
        WifiBadge::Off | WifiBadge::Disconnected => Icon::WifiOff,
        WifiBadge::Connected { .. } => Icon::Wifi,
    }
}

struct WifiIndicator(Icon);

impl Widget for WifiIndicator {
    fn measure(&mut self, c: Constraints, text: &mut crate::text::TextEngine) -> Size {
        let size = text.density().px(32);
        c.constrain(Size::new(size, size))
    }

    fn paint(&self, rect: Rect, cx: &mut PaintCx) {
        crate::icons::draw(cx.painter, self.0, rect, INK, 0.0);
    }
}

/// Update Wi-Fi indicators in an existing UI tree and mark changed icons for repaint.
pub fn update_wifi_badge(tree: &mut Tree, badge: WifiBadge) -> bool {
    let icon = wifi_badge_icon(badge);
    let mut changed = false;
    for i in 0..tree.len() as u32 {
        let id = NodeId(i);
        if let Some(indicator) = tree.widget_mut::<WifiIndicator>(id) {
            if indicator.0 != icon {
                indicator.0 = icon;
                tree.invalidate(id, Refresh::Auto);
                changed = true;
            }
        }
    }
    changed
}

/// Set whether the global top status bar displays the numeric battery
/// percentage alongside the battery icon.
pub fn set_show_battery_pct(show: bool) {
    SHOW_BATTERY_PCT.store(show, Ordering::Relaxed);
}

/// Whether the global top status bar currently displays the numeric battery
/// percentage.
pub fn show_battery_pct() -> bool {
    SHOW_BATTERY_PCT.load(Ordering::Relaxed)
}

/// The height of the status bar in reference pixels.
pub const STATUS_H: i32 = 88;

/// The gap between the line of text and the bar under it.
const BAR_GAP: i32 = 8;

/// The gap between the time and the slogan on the left.
const LEFT_GAP: i32 = 18;

/// The status line: the clock and the battery.
#[derive(Clone, Copy, Debug, Default)]
pub struct StatusLine<'a> {
    /// Wall-clock time, e.g. "21:38".
    pub clock: &'a str,
    /// Battery charge from 0 to 1, when known.
    pub battery: Option<f32>,
    pub charging: bool,
}

/// What stands on the left of the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// The slogan alone.
    Slogan,
    /// The time and then the slogan: the home screen without its clock card.
    TimeAndSlogan,
}

/// The slogan in brush script, as a coverage mask of [`SLOGAN`] pixels
/// (`assets/slogan.README.md` says where it comes from).
static SLOGAN_MASK: &[u8] = include_bytes!("../assets/slogan.mask");
/// The size of the slogan's picture.
pub const SLOGAN: (i32, i32) = (394, 48);

/// Resamples an 8-bit coverage mask to `dst_w x dst_h` with box averaging so
/// low-DPI or compact panels draw bitmap masks at the intended size.
pub(crate) fn scale_mask(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<u8> {
    let mut out = vec![0u8; dst_w * dst_h];
    for dy in 0..dst_h {
        let y0 = dy * src_h / dst_h;
        let y1 = ((dy + 1) * src_h).div_ceil(dst_h).min(src_h).max(y0 + 1);
        for dx in 0..dst_w {
            let x0 = dx * src_w / dst_w;
            let x1 = ((dx + 1) * src_w).div_ceil(dst_w).min(src_w).max(x0 + 1);
            let mut sum = 0u32;
            let mut count = 0u32;
            for sy in y0..y1 {
                let row = sy * src_w;
                for sx in x0..x1 {
                    sum += src[row + sx] as u32;
                    count += 1;
                }
            }
            out[dy * dst_w + dx] = (sum / count.max(1)) as u8;
        }
    }
    out
}

/// The slogan of the status bar, drawn from its picture.
struct SloganMark;

impl Widget for SloganMark {
    fn measure(&mut self, c: Constraints, text: &mut crate::text::TextEngine) -> Size {
        let d = text.density();
        c.constrain(Size {
            w: d.px(SLOGAN.0),
            h: d.px(SLOGAN.1),
        })
    }

    fn paint(&self, rect: Rect, cx: &mut PaintCx) {
        if rect.is_empty() {
            return;
        }
        if rect.w == SLOGAN.0 && rect.h == SLOGAN.1 {
            cx.painter.blend_mask(
                rect.x,
                rect.y,
                SLOGAN.0 as u32,
                SLOGAN.1 as u32,
                SLOGAN_MASK,
                INK,
            );
        } else {
            let scaled = scale_mask(
                SLOGAN_MASK,
                SLOGAN.0 as usize,
                SLOGAN.1 as usize,
                rect.w as usize,
                rect.h as usize,
            );
            cx.painter
                .blend_mask(rect.x, rect.y, rect.w as u32, rect.h as u32, &scaled, INK);
        }
    }
}

/// The existing Moyue brush-script mark, shared with transition screens.
pub fn brand_mark(tree: &mut Tree) -> NodeId {
    tree.custom(SloganMark)
}

/// The left of the status bar: the slogan, and the time before it when the
/// bar shows the time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftText {
    /// The time, when the bar shows one.
    pub time: Option<String>,
    /// The slogan.
    pub slogan: String,
}

/// The left of the status bar: the slogan alone, or the time and then the
/// slogan (the home screen without its clock card).
pub fn left_text(left: Left, clock: &str) -> LeftText {
    let slogan = tr(Msg::StatusSlogan).to_string();
    match left {
        Left::Slogan => LeftText { time: None, slogan },
        Left::TimeAndSlogan => LeftText {
            time: Some(clock.to_string()),
            slogan,
        },
    }
}

/// The share of the work done, as the loading area shows it: a whole
/// percent, rounded and clamped to 0..=100.
pub fn percent(fraction: f32) -> u8 {
    (fraction * 100.0).round().clamp(0.0, 100.0) as u8
}

/// What the status bar shows in the middle while something loads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loading {
    /// The line of text: "正在排版《红楼梦》".
    pub label: String,
    /// The share of the work done, when the engine reports one.
    pub percent: Option<u8>,
}

impl Loading {
    /// A loading with a share of the work done, as a whole percent.
    pub fn with_percent(label: impl Into<String>, percent: u8) -> Self {
        Self {
            label: label.into(),
            percent: Some(percent.min(100)),
        }
    }

    /// A loading with a share of the work done, as a fraction from 0 to 1.
    pub fn with_fraction(label: impl Into<String>, fraction: f32) -> Self {
        Self::with_percent(label, percent(fraction))
    }

    /// A loading without a share of the work done: the engine does not say
    /// how far it has come, so no bar is drawn.
    pub fn without_percent(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            percent: None,
        }
    }

    /// The line of text the loading area shows: the label, and the share
    /// when there is one.
    pub fn text(&self) -> String {
        match self.percent {
            Some(p) => format!("{} {}%", self.label, p),
            None => self.label.clone(),
        }
    }
}

/// The nodes of the loading area in the middle of the status bar.
#[derive(Clone, Copy, Debug)]
pub struct LoadingNodes {
    /// The area itself: hidden while nothing loads.
    pub area: NodeId,
    /// The line of text.
    pub text: NodeId,
    /// The progress bar: hidden when the engine reports no share.
    pub bar: NodeId,
}

/// The status bar of a screen.
#[derive(Clone, Copy, Debug)]
pub struct StatusBar {
    /// The bar: the band at the top of the screen.
    pub root: NodeId,
    /// The time on the left, when the bar shows one.
    pub time: Option<NodeId>,
    /// The battery icon on the right, when battery data is present.
    pub battery: Option<NodeId>,
    /// The battery percentage label on the right, when shown.
    pub battery_pct: Option<NodeId>,
    /// The loading area in the middle.
    pub loading: LoadingNodes,
}

/// Builds the status bar: the slogan on the left, the loading area in the
/// middle, the wireless link and the battery on the right.
///
/// `small` is the style of the small text of the bar: the slogan, the time
/// and the charge. The home screen has its own type scale and passes its
/// own; the other screens pass the theme's.
pub fn status_bar(t: &mut Tree, small: &TextStyle, line: &StatusLine<'_>, left: Left) -> StatusBar {
    status_bar_with_pct(t, small, line, left, show_battery_pct())
}

/// Like [`status_bar`], with an explicit `show_pct` flag (useful in tests and
/// previews so concurrent tests never depend on global state).
pub fn status_bar_with_pct(
    t: &mut Tree,
    small: &TextStyle,
    line: &StatusLine<'_>,
    left: Left,
    show_pct: bool,
) -> StatusBar {
    // The left: the slogan, and the time before it when the bar shows one.
    let left_text = left_text(left, line.clock);
    let mut time = None;
    let mut left_nodes = Vec::new();
    if let Some(clock) = left_text.time {
        let clock = t.label(&clock, small.clone());
        time = Some(clock);
        left_nodes.push(clock);
        left_nodes.push(t.gap(LEFT_GAP, 1));
    }
    let slogan = brand_mark(t);
    left_nodes.push(slogan);
    let left_row = t.add(Node::row(0).cross(Cross::Center), left_nodes);

    // The middle: the loading area, empty while nothing loads.
    let loading = loading_area(t, small);

    // Keep the battery at the right edge and the button available even without battery data.
    // Keep the quick-panel trigger flush with `STATUS_H` so its hit box never
    // overflows into the first row of buttons on screens below.
    let button = crate::screens::icon_button(t, Icon::PullDown, 34, action::QUICK_PANEL);
    let quick = t.fixed(Some(MIN_TARGET), Some(STATUS_H), Some(button));
    let mut right_nodes = vec![quick];
    let mut battery = None;
    let mut battery_pct = None;
    if let Some(level) = line.battery {
        let wifi = t.custom(WifiIndicator(wifi_badge_icon(wifi_badge())));
        let bat = t.custom(Battery {
            level,
            charging: line.charging,
        });
        battery = Some(bat);
        let g1 = t.gap(18, 1);
        if show_pct {
            let pct = t.label(&format!("{:.0}%", level * 100.0), small.clone());
            battery_pct = Some(pct);
            let g2 = t.gap(18, 1);
            right_nodes.extend([wifi, g1, pct, g2, bat]);
        } else {
            right_nodes.extend([wifi, g1, bat]);
        }
    }
    let right = t.add(Node::row(0).cross(Cross::Center), right_nodes);

    // The loading area stands in the room the slogan and the battery leave,
    // centred in it: showing and hiding it never moves them.
    let middle = t.add(
        Node::new(Kind::Align { x: 0.5, y: 0.5 }).flex(1),
        [loading.area],
    );
    // Measure the right group before the left and loading area so a narrow
    // screen cannot let the slogan squeeze the button or battery.
    let left_and_middle = t.add(
        Node::row(0).cross(Cross::Center).flex(1),
        [left_row, middle],
    );
    let row = t.add(Node::row(0).cross(Cross::Center), [left_and_middle, right]);
    let root = t.fixed(None, Some(STATUS_H), Some(row));
    StatusBar {
        root,
        time,
        battery,
        battery_pct,
        loading,
    }
}

/// Update the clock and battery widgets in an existing [`StatusBar`] in-place
/// with a lightweight partial refresh ([`Refresh::Auto`]), avoiding a full
/// screen rebuild or flash. Returns `true` if any displayed value changed.
pub fn update_status(
    tree: &mut Tree,
    bar: &StatusBar,
    clock: &str,
    battery: Option<f32>,
    charging: bool,
) -> bool {
    let mut changed = false;
    if let Some(time_id) = bar.time {
        if tree.contains(time_id) {
            let current = match &tree.node(time_id).kind {
                Kind::Text { para, .. } => para.text().to_string(),
                _ => String::new(),
            };
            if current != clock {
                tree.set_text(time_id, clock);
                changed = true;
            }
        }
    }
    if let Some(level) = battery {
        let clamped = level.clamp(0.0, 1.0);
        if let Some(bat_id) = bar.battery {
            if tree.contains(bat_id) {
                let mut bat_changed = false;
                if let Some(w) = tree.widget_mut::<Battery>(bat_id) {
                    if (w.level - clamped).abs() > 0.005 || w.charging != charging {
                        w.level = clamped;
                        w.charging = charging;
                        bat_changed = true;
                    }
                }
                if bat_changed {
                    tree.invalidate(bat_id, Refresh::Auto);
                    changed = true;
                }
            }
        }
        if let Some(pct_id) = bar.battery_pct {
            if tree.contains(pct_id) {
                let text = format!("{:.0}%", clamped * 100.0);
                let current = match &tree.node(pct_id).kind {
                    Kind::Text { para, .. } => para.text().to_string(),
                    _ => String::new(),
                };
                if current != text {
                    tree.set_text(pct_id, &text);
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Builds the loading area: a line of text and, under it, the progress
/// bar. The area is hidden until something loads.
fn loading_area(t: &mut Tree, small: &TextStyle) -> LoadingNodes {
    // One line only: a long title is shortened with an ellipsis.
    let mut para = Paragraph::plain("", small.clone(), Align::Center);
    para.style.max_lines = Some(1);
    let text = t.text(para);
    let bar = t.custom(ProgressBar::thin(0));
    t.set_hidden(bar, true);
    let area = t.add(
        Node::column(BAR_GAP).cross(Cross::Center).hidden(true),
        [text, bar],
    );
    LoadingNodes { area, text, bar }
}

/// Writes the loading into the status bar: the line of text, the bar and
/// whether the area is drawn at all. `None` empties the area.
///
/// Writing the same loading twice changes nothing, so this can be called
/// before every render. When something changes, the whole area goes out in
/// one update: the words and the bar are one picture.
pub fn set_loading(t: &mut Tree, nodes: &LoadingNodes, loading: Option<&Loading>) {
    // The ids come from the tree the screen was built with. A tree replaced
    // under the screen (the screensaver) leaves them stale: ignore them
    // rather than index out of bounds.
    if !t.contains(nodes.area) || !t.contains(nodes.text) || !t.contains(nodes.bar) {
        return;
    }
    let mut changed = false;

    // The words.
    if let Some(loading) = loading {
        let text = loading.text();
        let current = match &t.node(nodes.text).kind {
            Kind::Text { para, .. } => para.text().to_string(),
            _ => String::new(),
        };
        if current != text {
            t.set_text(nodes.text, &text);
            changed = true;
        }
    }

    // The bar: it stands only when the engine says how far it has come.
    let bar_hidden = t.node(nodes.bar).hidden;
    match loading.and_then(|l| l.percent) {
        Some(percent) => {
            let moved = match t.widget_mut::<ProgressBar>(nodes.bar) {
                Some(bar) if bar.percent != percent => {
                    bar.percent = percent;
                    true
                }
                _ => false,
            };
            if moved {
                changed = true;
            }
            if bar_hidden {
                t.set_hidden(nodes.bar, false);
                changed = true;
            }
        }
        None => {
            if !bar_hidden {
                t.set_hidden(nodes.bar, true);
                changed = true;
            }
        }
    }

    // The area itself: empty while nothing loads.
    let area_hidden = t.node(nodes.area).hidden;
    match (loading.is_some(), area_hidden) {
        (true, true) => {
            t.set_hidden(nodes.area, false);
            changed = true;
        }
        (false, false) => {
            t.set_hidden(nodes.area, true);
            changed = true;
        }
        _ => {}
    }

    if changed {
        t.invalidate(nodes.area, Refresh::Transient);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{FamilyId, FontData, Fonts, TextEngine};
    use crate::theme::Styles;

    /// The fonts of the test: Literata and the Chinese fixture behind it,
    /// so the Chinese words have real glyphs.
    fn fonts() -> Fonts {
        let mut f = Fonts::new();
        let literata = f
            .add_face(FontData::Static(include_bytes!(
                "../assets/fonts/Literata-Regular.ttf"
            )))
            .expect("Literata is valid");
        let cjk = f
            .add_face(FontData::Static(include_bytes!(
                "../assets/test-fonts/CjkFixture-Regular.ttf"
            )))
            .expect("the fixture is valid");
        let latin = f
            .add_family("Literata", [Some(literata), None, None, None])
            .expect("Literata has a regular face");
        let chinese = f
            .add_family("Noto Sans SC", [Some(cjk), None, None, None])
            .expect("the fixture has a regular face");
        f.add_fallback(chinese);
        let _ = latin;
        f
    }

    fn line() -> StatusLine<'static> {
        StatusLine {
            clock: "21:38",
            battery: Some(0.82),
            charging: false,
        }
    }

    /// The status bar of a screen, and the tree it is in.
    fn bar(left: Left) -> (Tree, StatusBar) {
        let mut t = Tree::new();
        let styles = Styles::new(FamilyId(0));
        let bar = status_bar(&mut t, &styles.font_xs(), &line(), left);
        (t, bar)
    }

    #[test]
    fn the_left_is_the_slogan_alone_without_a_clock() {
        let left = left_text(Left::Slogan, "21:38");
        assert_eq!(left.time, None);
        assert_eq!(left.slogan, tr(Msg::StatusSlogan));
    }

    #[test]
    fn the_left_keeps_the_time_before_the_slogan() {
        let left = left_text(Left::TimeAndSlogan, "21:38");
        assert_eq!(left.time.as_deref(), Some("21:38"));
        assert_eq!(left.slogan, tr(Msg::StatusSlogan));
    }

    #[test]
    fn the_loading_text_carries_the_share_when_there_is_one() {
        let l = Loading::with_percent("正在排版《红楼梦》", 45);
        assert_eq!(l.text(), "正在排版《红楼梦》 45%");
    }

    #[test]
    fn the_loading_text_is_the_label_alone_without_a_share() {
        let l = Loading::without_percent("正在打开《红楼梦》");
        assert_eq!(l.text(), "正在打开《红楼梦》");
    }

    #[test]
    fn the_share_is_a_whole_percent() {
        assert_eq!(percent(0.0), 0);
        assert_eq!(percent(0.456), 46);
        assert_eq!(percent(1.0), 100);
        assert_eq!(percent(1.4), 100);
        assert_eq!(percent(-0.2), 0);
    }

    #[test]
    fn the_share_never_passes_a_hundred() {
        assert_eq!(Loading::with_percent("x", 120).percent, Some(100));
    }

    #[test]
    fn the_loading_area_is_empty_until_something_loads() {
        let (t, bar) = bar(Left::Slogan);
        assert!(t.node(bar.loading.area).hidden);
        assert!(t.node(bar.loading.bar).hidden);
    }

    #[test]
    fn a_loading_shows_the_words_and_the_bar() {
        let (mut t, bar) = bar(Left::Slogan);
        set_loading(
            &mut t,
            &bar.loading,
            Some(&Loading::with_percent("正在排版《红楼梦》", 45)),
        );
        assert!(!t.node(bar.loading.area).hidden);
        assert!(!t.node(bar.loading.bar).hidden);
        let w = t
            .widget::<ProgressBar>(bar.loading.bar)
            .expect("the bar is there");
        assert_eq!(w.percent, 45);
        let Kind::Text { para, .. } = &t.node(bar.loading.text).kind else {
            panic!("the text is a text node");
        };
        assert_eq!(para.text(), "正在排版《红楼梦》 45%");
    }

    #[test]
    fn a_loading_without_a_share_shows_no_bar() {
        let (mut t, bar) = bar(Left::Slogan);
        set_loading(
            &mut t,
            &bar.loading,
            Some(&Loading::without_percent("正在打开《红楼梦》")),
        );
        assert!(!t.node(bar.loading.area).hidden);
        assert!(t.node(bar.loading.bar).hidden);
    }

    #[test]
    fn an_emptied_loading_area_hides_everything() {
        let (mut t, bar) = bar(Left::Slogan);
        set_loading(
            &mut t,
            &bar.loading,
            Some(&Loading::with_percent("正在排版《红楼梦》", 45)),
        );
        set_loading(&mut t, &bar.loading, None);
        assert!(t.node(bar.loading.area).hidden);
    }

    #[test]
    fn loading_nodes_of_a_replaced_tree_are_ignored() {
        let (t, bar) = bar(Left::Slogan);
        // The tree the ids belong to is gone (the screensaver replaced it):
        // writing through them must not index out of bounds.
        let mut other = Tree::new();
        other.gap(1, 1);
        assert!(!other.contains(bar.loading.area));
        set_loading(
            &mut other,
            &bar.loading,
            Some(&Loading::with_percent("正在排版《红楼梦》", 45)),
        );
        assert_eq!(other.len(), 1, "nothing was written into the new tree");
        assert!(t.node(bar.loading.area).hidden, "the old tree is untouched");
    }

    #[test]
    fn the_bar_lays_out_with_its_words() {
        let (mut t, bar) = bar(Left::Slogan);
        let mut text = TextEngine::new(fonts());
        set_loading(
            &mut t,
            &bar.loading,
            Some(&Loading::with_percent("正在排版《红楼梦》", 45)),
        );
        t.set_root(bar.root);
        t.layout(crate::geom::Rect::new(0, 0, 1264, 1680), &mut text);
        let area = t.rect(bar.loading.area);
        assert!(area.w > 0 && area.h > 0, "the area has a size");
        let line = t.rect(bar.loading.text);
        let track = t.rect(bar.loading.bar);
        assert!(line.w > 0, "the words are there");
        assert!(track.w > 0 && track.h > 0, "the bar is there");
        // The words stand above the bar, in the same column.
        assert!(line.bottom() <= track.y, "the words are above the bar");
    }

    #[test]
    fn wifi_badge_repaints_an_existing_status_bar() {
        let (mut tree, bar) = bar(Left::Slogan);
        let root = tree.add(Node::column(0).cross(Cross::Stretch), [bar.root]);
        tree.set_root(root);
        let mut ui = crate::ui::Ui::new(tree, TextEngine::new(fonts()), 1072, 1448);
        update_wifi_badge(&mut ui.tree, WifiBadge::Connected { signal: 4 });
        ui.render();

        for badge in [
            WifiBadge::Disconnected,
            WifiBadge::Connected { signal: 0 },
            WifiBadge::Airplane,
        ] {
            assert!(update_wifi_badge(&mut ui.tree, badge));
            let before = ui.screen().pixels.clone();
            let damage = ui.render();
            assert!(!damage.is_empty());
            let status_end = ui.tree.rect(bar.root).bottom();
            assert!(damage.iter().all(|d| d.rect.bottom() <= status_end));
            assert_ne!(ui.screen().pixels, before);
        }
        assert!(!update_wifi_badge(&mut ui.tree, WifiBadge::Airplane));
        assert!(ui.render().is_empty());
    }

    #[test]
    fn zero_signal_still_uses_the_connected_icon() {
        assert_eq!(
            wifi_badge_icon(WifiBadge::Connected { signal: 0 }),
            Icon::Wifi
        );
        assert_eq!(wifi_badge_icon(WifiBadge::Disconnected), Icon::WifiOff);
    }

    #[test]
    fn quick_controls_keep_a_nine_mm_target_with_or_without_battery() {
        use crate::geom::{min_target, Screen};
        use crate::tree::Hit;

        for (w, h, dpi) in [
            (600, 800, 167),
            (758, 1024, 212),
            (1264, 1680, 300),
            (600, 800, 300),
        ] {
            let profile = Screen::new(w, h, dpi).unwrap();
            let style = Styles::new(FamilyId(0))
                .with_density(profile.density)
                .font_xs();
            for battery in [Some(0.82), None] {
                let mut tree = Tree::new();
                let status = StatusLine { battery, ..line() };
                let bar =
                    status_bar_with_pct(&mut tree, &style, &status, Left::TimeAndSlogan, true);
                let root = tree.add(Node::column(0).cross(Cross::Stretch), [bar.root]);
                tree.set_root(root);
                let mut ui = crate::ui::Ui::with_screen(tree, TextEngine::new(fonts()), profile);
                ui.render();

                let quick = (0..ui.tree.len() as u32)
                    .map(NodeId)
                    .find(|&node| ui.tree.action(node) == Some(action::QUICK_PANEL))
                    .unwrap();
                let min = min_target(profile.density);
                let status_rect = ui.tree.rect(bar.root);
                let target = ui.tree.rect(quick);
                assert!(
                    target.w >= min,
                    "{w}x{h}/{dpi}: quick panel width {} < min {min}",
                    target.w
                );
                assert!(
                    target.h >= status_rect.h && target.bottom() <= status_rect.bottom(),
                    "{w}x{h}/{dpi}: quick panel {target:?} must fit inside status bar {status_rect:?}"
                );
                assert!(
                    ui.bounds().contains_rect(&target),
                    "{w}x{h}/{dpi}: {target:?}"
                );
                for x in [target.x, target.right() - 1] {
                    for y in [target.y, target.bottom() - 1] {
                        let hit = ui.tree.hit(crate::geom::Point { x, y });
                        assert!(matches!(hit, Hit::Target(node) if node == quick));
                    }
                }
            }
        }
    }

    #[test]
    fn battery_percentage_toggle_shows_or_hides_numeric_label_while_keeping_icon() {
        let style = Styles::new(FamilyId(0)).font_xs();
        let l = line();

        let mut t_on = Tree::new();
        let b_on = status_bar_with_pct(&mut t_on, &style, &l, Left::Slogan, true);
        let root_on = t_on.add(
            Node::column(0)
                .cross(Cross::Stretch)
                .bg(crate::theme::PAPER),
            [b_on.root],
        );
        t_on.set_root(root_on);
        let mut ui_on = crate::ui::Ui::new(t_on, TextEngine::new(fonts()), 1072, 1448);
        ui_on.render();

        let mut t_off = Tree::new();
        let b_off = status_bar_with_pct(&mut t_off, &style, &l, Left::Slogan, false);
        let root_off = t_off.add(
            Node::column(0)
                .cross(Cross::Stretch)
                .bg(crate::theme::PAPER),
            [b_off.root],
        );
        t_off.set_root(root_off);
        let mut ui_off = crate::ui::Ui::new(t_off, TextEngine::new(fonts()), 1072, 1448);
        ui_off.render();

        assert!(ui_off.tree.len() < ui_on.tree.len());
        let mut diff_px = 0usize;
        let mut right_ink_off = 0usize;
        for y in 0..STATUS_H as usize {
            for x in 700..1072 {
                let p_on = ui_on.screen().pixels[y * ui_on.screen().stride as usize + x];
                let p_off = ui_off.screen().pixels[y * ui_off.screen().stride as usize + x];
                if p_on != p_off {
                    diff_px += 1;
                }
                if x > 980 && p_off < 200 {
                    right_ink_off += 1;
                }
            }
        }
        assert!(
            diff_px > 50,
            "hiding percentage must change status bar pixels, got diff_px={diff_px}"
        );
        assert!(
            right_ink_off > 40,
            "battery icon must remain drawn when percentage text is hidden, got right_ink_off={right_ink_off}"
        );
    }

    #[test]
    fn update_status_updates_clock_and_battery_with_partial_damage() {
        let mut t = Tree::new();
        let styles = Styles::new(FamilyId(0));
        let line = StatusLine {
            clock: "21:38",
            battery: Some(0.82),
            charging: false,
        };
        let bar = status_bar_with_pct(&mut t, &styles.font_xs(), &line, Left::TimeAndSlogan, true);
        let root = t.add(Node::column(0), [bar.root]);
        t.set_root(root);
        let mut ui = crate::ui::Ui::new(t, TextEngine::new(fonts()), 1072, 1448);
        ui.render();

        assert!(!update_status(
            &mut ui.tree,
            &bar,
            "21:38",
            Some(0.82),
            false
        ));

        assert!(update_status(&mut ui.tree, &bar, "21:39", Some(0.64), true));
        let dmg = ui.render();
        assert!(!dmg.is_empty());
        assert!(
            dmg.iter()
                .all(|d| d.waveform != crate::waveform::Waveform::GC16
                    && d.rect.bottom() <= STATUS_H),
            "status update must stay partial inside the status bar: {dmg:?}"
        );
    }
}
