// SPDX-License-Identifier: AGPL-3.0-or-later
//! The UI driver: turns tree changes into minimal damage with waveform
//! hints, and touch events into actions.
//!
//! # Damage
//!
//! Each [`Ui::render`] works in three steps:
//!
//! 1. **Candidates.** Every node that changed (set_text, set_progress, a
//!    custom widget invalidated, a press) contributes its rectangle, and
//!    every painting node whose rectangle moved, appeared or disappeared
//!    during layout contributes both its old and new rectangle.
//! 2. **Repaint.** Each candidate region is repainted from the tree into
//!    the canvas, clipped to the region.
//! 3. **Tighten.** The repainted region is compared with what the panel
//!    already shows (`front`). Only the bounding box of pixels that really
//!    differ becomes damage; an identical repaint produces none.
//!
//! The waveform of each damage rectangle follows from why it changed:
//! A2 for transient press feedback, DU when the new pixels are pure black
//! and white, GL16 when they contain grays (anti-aliased text), and a
//! full-screen GC16 for new screens, night-mode switches and every n-th page
//! turn, to clear ghosting.
//!
//! A2 is only an acknowledgement. Pixels it showed are remembered until
//! the next render that settles the screen (one with any non-A2 damage),
//! and that render adds them as one GLKW16 rectangle (mode 9): a full-mode cleaning
//! update, because A2 over gray anti-aliased text leaves residue that a
//! partial DU or GL16 update would skip (`docs/benchmarks.md`, "Page-turn
//! strategy experiment"). [`Ui::request_clean_refresh`] (a new page of a
//! list) and [`Ui::render_clean`] (popup pages) ask for GLKW16 directly.
//!
//! 4. **Coalesce.** The minimal rectangles are then merged for transport
//!    according to [`Coalesce`]. On the stock PW4 driver, which runs one
//!    update at a time and takes about as long for a small region as for a
//!    large one, the default sends one A2 update for feedback and one update
//!    for everything else. The minimal rectangles stay available through
//!    [`Ui::minimal_damage`] for drivers that can run updates in parallel.
//!
//! # Device hand-off
//!
//! ```text
//! for d in ui.render() {
//!     ui.screen().blit_into(d.rect, fb_pixels, fb_stride);
//!     display.damage(hal_rect(d.rect), Waveform(d.waveform.mode()), &[]);
//! }
//! ```
//!
//! `Display` coalesces whatever arrives while the panel is busy, so the UI
//! never waits for the panel.

use crate::canvas::{Canvas, Painter};
use crate::geom::{Point, Rect};
use crate::input::{Direction, Gesture, GestureConfig, GestureRecognizer, TouchEvent};
use crate::screens::quick_panel::{QuickPanelState, QuickPanelView};
use crate::text::TextEngine;
use crate::theme::Styles;
use crate::tree::{ActionId, Feedback, Hit, NodeId, Refresh, Tree};
use crate::waveform::Waveform;

/// A rectangle to send to the panel, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damage {
    pub rect: Rect,
    pub waveform: Waveform,
}

/// How minimal damage rectangles are merged before they are sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coalesce {
    /// Send every minimal rectangle.
    None,
    /// Merge same-waveform rectangles that overlap or nearly touch
    /// ([`merge`]).
    Nearby,
    /// One update for A2 feedback and one for everything else, with the
    /// most faithful waveform. Right for the stock PW4 driver: updates run
    /// strictly one after another and cost a whole waveform each, so two
    /// small GL16 updates take twice as long as one covering both, and
    /// GL16 leaves unchanged pixels alone.
    Single,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    /// A node with an action was tapped.
    Action {
        id: ActionId,
        node: NodeId,
        at: Point,
    },
    /// A node with an action was held.
    LongAction {
        id: ActionId,
        node: NodeId,
        at: Point,
    },
    /// A tap on nothing actionable; the screen decides (reader tap zones).
    Tap(Point),
    LongPress(Point),
    Swipe(Direction),
}

pub struct Ui {
    profile: crate::geom::Screen,
    pub tree: Tree,
    pub text: TextEngine,
    /// What the panel should show: the tree painted, inverted in night mode.
    canvas: Canvas,
    /// What the panel shows now, as far as we know.
    front: Canvas,
    screen: Rect,
    night: bool,
    /// Every n-th page turn is a full GC16 refresh. Six follows KOReader's
    /// default; the PW4's REAGL-era panel ghosts little, so it can go up.
    pub full_refresh_every: u32,
    pages_since_full: u32,
    full_pending: bool,
    gestures: GestureRecognizer,
    swipe_tracker: GestureRecognizer,
    pressed: Option<NodeId>,
    quick_panel: Option<QuickPanelView>,
    quick_panel_state: Option<(Styles, QuickPanelState)>,
    snapshot: Vec<Rect>,
    /// Repaint the whole screen and diff it on the next render.
    repaint_all: Option<Refresh>,
    pub coalesce: Coalesce,
    minimal: Vec<Damage>,
    /// What A2 showed and no cleaning update has covered since.
    fast: Option<Rect>,
    /// Send the whole screen with GLKW16 on the next render.
    clean_pending: bool,
    /// The least faithful waveform the next render may use for settled
    /// (non-A2) damage.
    floor: Option<Waveform>,
}

impl Ui {
    pub fn new(tree: Tree, text: TextEngine, width: u32, height: u32) -> Self {
        Self::with_screen(
            tree,
            text,
            crate::geom::Screen::new(width, height, aristotle_screen::REFERENCE_DPI)
                .expect("valid screen"),
        )
    }

    pub fn with_screen(mut tree: Tree, mut text: TextEngine, profile: crate::geom::Screen) -> Self {
        let (width, height) = (profile.width, profile.height);
        tree.set_density(profile.density);
        text.density = profile.density;
        let gestures = GestureConfig::for_density(profile.density);
        Self {
            profile,
            tree,
            text,
            canvas: Canvas::new(width, height),
            front: Canvas::new(width, height),
            screen: Rect::new(0, 0, width as i32, height as i32),
            night: false,
            full_refresh_every: 6,
            pages_since_full: 0,
            full_pending: true,
            gestures: GestureRecognizer::new(gestures),
            swipe_tracker: GestureRecognizer::new(gestures),
            pressed: None,
            quick_panel: None,
            quick_panel_state: None,
            snapshot: Vec::new(),
            repaint_all: None,
            coalesce: Coalesce::Single,
            minimal: Vec::new(),
            fast: None,
            clean_pending: false,
            floor: None,
        }
    }

    pub fn profile(&self) -> crate::geom::Screen {
        self.profile
    }

    /// The pixels the panel should show after the last render.
    pub fn screen(&self) -> &Canvas {
        &self.front
    }

    pub fn bounds(&self) -> Rect {
        self.screen
    }

    /// Resize the logical UI canvas (e.g. when switching between portrait and
    /// landscape orientations). Keeps the panel DPI unchanged and marks the
    /// next render as a full refresh.
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.profile.width == width && self.profile.height == height {
            return;
        }
        if let Ok(profile) = crate::geom::Screen::new(width, height, self.profile.density.dpi()) {
            self.profile = profile;
            self.canvas = Canvas::new(width, height);
            self.front = Canvas::new(width, height);
            self.screen = Rect::new(0, 0, width as i32, height as i32);
            self.pressed = None;
            self.snapshot.clear();
            self.tree.needs_layout = true;
            self.fast = None;
            self.full_pending = true;
            self.repaint_all = Some(Refresh::Full);
        }
    }

    /// Replaces the whole screen, e.g. going from the library to a book.
    /// A context switch gets a flashing GC16, which also clears ghosting.
    pub fn set_tree(&mut self, tree: Tree) -> Tree {
        self.set_tree_with(tree, Refresh::Full)
    }

    /// Replaces the tree and refreshes as `refresh` says. With
    /// `Refresh::Auto` the whole screen is repainted but only the pixels
    /// that differ are sent, so rebuilding a screen from scratch (say, after
    /// changing a library filter) costs no more than the visible change.
    pub fn set_tree_with(&mut self, mut tree: Tree, refresh: Refresh) -> Tree {
        tree.set_density(self.profile.density);
        self.pressed = None;
        match refresh {
            Refresh::Full => self.full_pending = true,
            Refresh::Clean => self.clean_pending = true,
            other => self.repaint_all = Some(other),
        }
        let old = std::mem::replace(&mut self.tree, tree);
        self.tree.needs_layout = true;
        self.quick_panel = None;
        self.sync_quick_panel();
        self.ensure_layout();
        self.snapshot = self.tree.snapshot();
        old
    }

    /// Mount, update, or hide the quick panel while preserving the screen beneath it.
    /// A screen rebuild also rebuilds the open panel.
    pub fn set_quick_panel(&mut self, styles: &Styles, state: Option<QuickPanelState>) {
        self.quick_panel_state = state.map(|state| (styles.clone(), state));
        self.sync_quick_panel();
        self.floor = Some(Waveform::GLKW16);
    }

    /// The active quick controls, if the panel is open.
    pub fn quick_panel_state(&self) -> Option<QuickPanelState> {
        self.quick_panel_state.as_ref().map(|(_, state)| *state)
    }

    fn sync_quick_panel(&mut self) {
        if let Some((styles, state)) = &self.quick_panel_state {
            let view = self.quick_panel.get_or_insert_with(|| {
                let view = QuickPanelView::build(&mut self.tree, styles);
                self.tree.attach_overlay(view.root);
                view
            });
            self.tree.set_hidden(view.root, false);
            view.update(&mut self.tree, state);
        } else if let Some(view) = &self.quick_panel {
            self.tree.set_hidden(view.root, true);
        }
    }

    pub fn night(&self) -> bool {
        self.night
    }

    /// Night mode inverts the final pixels rather than restyling widgets,
    /// so every screen supports it and anti-aliasing stays correct.
    pub fn set_night(&mut self, on: bool) {
        if self.night != on {
            self.night = on;
            self.full_pending = true;
        }
    }

    pub fn request_full_refresh(&mut self) {
        self.full_pending = true;
    }

    /// Send the whole screen with one GLKW16 update on the next render: a
    /// new page of a list, clean like a book page and without a flash.
    pub fn request_clean_refresh(&mut self) {
        self.clean_pending = true;
    }

    /// [`Ui::render`], with every settled change sent as GLKW16: a change
    /// that replaces most of a gray area (a popup's next page) and must
    /// not leave the old text behind.
    pub fn render_clean(&mut self) -> Vec<Damage> {
        self.floor = Some(Waveform::GLKW16);
        self.render()
    }

    /// Whether pixels shown with A2 still wait for their cleaning update.
    pub fn has_fast_residue(&self) -> bool {
        self.fast.is_some()
    }

    /// Lays out the tree if anything changed since the last layout. Call it
    /// before reading node rectangles or page counts.
    pub fn layout(&mut self) {
        self.ensure_layout();
    }

    fn ensure_layout(&mut self) {
        if self.tree.needs_layout {
            self.tree.layout(self.screen, &mut self.text);
        }
    }

    /// The minimal damage of the last render, before coalescing.
    pub fn minimal_damage(&self) -> &[Damage] {
        &self.minimal
    }

    /// Repaints what changed and returns the damage to send, A2 feedback
    /// first.
    pub fn render(&mut self) -> Vec<Damage> {
        self.ensure_layout();
        let now = self.tree.snapshot();
        let mut regions: Vec<(Rect, Refresh)> = Vec::new();
        // Nodes added since the last render have no old rectangle.
        for (i, new) in now.iter().enumerate() {
            let old = self.snapshot.get(i).copied().unwrap_or_default();
            if old != *new {
                regions.push((old, Refresh::Auto));
                regions.push((*new, Refresh::Auto));
            }
        }
        self.snapshot = now;
        if let Some(refresh) = self.repaint_all.take() {
            regions.push((self.screen, refresh));
        }
        let changes = std::mem::take(&mut self.tree.changes);
        let mut rects = Vec::new();
        for ch in changes {
            rects.clear();
            self.tree.rects_of(ch.node, &mut rects);
            regions.extend(rects.iter().map(|r| (*r, ch.refresh)));
            if ch.refresh == Refresh::Page {
                self.pages_since_full += 1;
                if self.pages_since_full >= self.full_refresh_every {
                    self.full_pending = true;
                }
            }
        }
        let floor = self.floor.take();
        if self.full_pending || self.clean_pending {
            let waveform = if self.full_pending {
                self.pages_since_full = 0;
                Waveform::GC16
            } else {
                Waveform::GLKW16
            };
            self.full_pending = false;
            self.clean_pending = false;
            self.fast = None;
            self.repaint(self.screen);
            self.front.copy_from(&self.canvas, self.screen);
            self.minimal = vec![Damage {
                rect: self.screen,
                waveform,
            }];
            return self.minimal.clone();
        }

        // Feedback first: where regions overlap, the first one processed
        // claims the changed pixels, and a press must stay A2. Within a
        // class, larger regions first, so a panel claims its changes as one
        // box before the labels on it are looked at.
        regions.sort_by_key(|(rect, r)| {
            let class = match r {
                Refresh::Transient => 0,
                Refresh::Full => 1,
                Refresh::Clean => 2,
                Refresh::Page => 3,
                Refresh::Auto => 4,
            };
            (class, std::cmp::Reverse(rect.area()))
        });
        let mut damage = Vec::new();
        for (rect, refresh) in regions {
            let Some(r) = rect.intersect(&self.screen) else {
                continue;
            };
            self.repaint(r);
            let tight = match refresh {
                Refresh::Full | Refresh::Clean => Some(r),
                _ => self.canvas.diff_bounds(&self.front, r),
            };
            let Some(t) = tight else { continue };
            let waveform = match refresh {
                Refresh::Transient => Waveform::A2,
                Refresh::Full => Waveform::GC16,
                Refresh::Clean => Waveform::GLKW16,
                Refresh::Auto | Refresh::Page => {
                    if self.canvas.is_bilevel(t) {
                        Waveform::DU
                    } else {
                        Waveform::GL16
                    }
                }
            };
            let waveform = match floor {
                Some(f) if waveform != Waveform::A2 => waveform.max(f),
                _ => waveform,
            };
            self.front.copy_from(&self.canvas, t);
            damage.push(Damage { rect: t, waveform });
        }
        // A2 is only the acknowledgement: the first settled update after it
        // also cleans what it showed.
        let fast = damage
            .iter()
            .filter(|d| d.waveform == Waveform::A2)
            .map(|d| d.rect)
            .reduce(|a, b| a.union(&b));
        if damage.iter().any(|d| d.waveform != Waveform::A2) {
            if let Some(r) = self.fast.take() {
                self.repaint(r);
                self.front.copy_from(&self.canvas, r);
                damage.push(Damage {
                    rect: r,
                    waveform: Waveform::GLKW16,
                });
            }
        }
        if let Some(r) = fast {
            self.fast = Some(self.fast.map_or(r, |f| f.union(&r)));
        }
        // Regions overlap (a sheet and the labels on it), so drop rectangles
        // already covered by an equal or more faithful one.
        let covered = |i: usize, a: &Damage| {
            damage.iter().enumerate().any(|(j, b)| {
                j != i
                    && b.waveform.fidelity() >= a.waveform.fidelity()
                    && b.rect.intersect(&a.rect) == Some(a.rect)
                    && (b.rect != a.rect || j < i)
            })
        };
        let damage: Vec<Damage> = damage
            .iter()
            .enumerate()
            .filter(|(i, d)| !covered(*i, d))
            .map(|(_, d)| *d)
            .collect();
        self.minimal = damage.clone();
        let mut out = match self.coalesce {
            Coalesce::None => damage,
            Coalesce::Nearby => merge(damage),
            Coalesce::Single => single(&damage),
        };
        out.sort_by_key(|d| (d.waveform != Waveform::A2, d.rect.area()));
        out
    }

    fn repaint(&mut self, r: Rect) {
        let mut p = Painter::new(&mut self.canvas, r);
        self.tree.paint(&mut p, &mut self.text);
        if self.night {
            p.invert_rect(r);
        }
    }

    /// Gesture thresholds. A screen whose long press does something drastic
    /// (quitting the app) can ask for a longer hold here.
    pub fn gesture_config_mut(&mut self) -> &mut GestureConfig {
        &mut self.gestures.config
    }

    /// Forget any touch in progress, e.g. after the app handled the raw
    /// events itself for a while and hands them back to the UI.
    pub fn reset_gestures(&mut self) {
        let config = self.gestures.config;
        self.gestures = GestureRecognizer::new(config);
        self.swipe_tracker = GestureRecognizer::new(self.swipe_tracker.config);
        self.release();
    }

    /// Microseconds until [`Ui::tick`] has work (a pending long press).
    pub fn next_deadline(&self, now_us: u64) -> Option<u64> {
        self.gestures.next_deadline(now_us)
    }

    pub fn tick(&mut self, now_us: u64) -> Vec<UiEvent> {
        let mut out = Vec::new();
        if let Some(g) = self.gestures.tick(now_us) {
            self.on_gesture(g, &mut out);
        }
        out
    }

    pub fn handle_touch(&mut self, ev: TouchEvent) -> Vec<UiEvent> {
        self.handle_touch_with_swipe(ev).0
    }

    /// Handle normal UI input and return the recognized swipe with its origin
    /// alongside the existing direction-only screen event.
    pub fn handle_touch_with_swipe(&mut self, ev: TouchEvent) -> (Vec<UiEvent>, Option<Gesture>) {
        let mut out = Vec::new();
        let mut swipe = None;
        for g in self.gestures.feed(ev) {
            if matches!(g, Gesture::Swipe { .. }) {
                swipe = Some(g);
            }
            self.on_gesture(g, &mut out);
        }
        (out, swipe)
    }

    /// Observe a swipe while another input handler owns taps and holds.
    pub fn track_swipe(&mut self, ev: TouchEvent) -> Option<Gesture> {
        self.swipe_tracker
            .feed(ev)
            .into_iter()
            .find(|g| matches!(g, Gesture::Swipe { .. }))
    }

    fn release(&mut self) -> Option<NodeId> {
        let id = self.pressed.take()?;
        if self.tree.node(id).pressed {
            self.tree.set_pressed(id, false);
            self.tree.invalidate(id, Refresh::Auto);
        }
        Some(id)
    }

    fn on_gesture(&mut self, g: Gesture, out: &mut Vec<UiEvent>) {
        self.ensure_layout();
        match g {
            Gesture::Press(p) => {
                if let Hit::Target(id) = self.tree.hit(p) {
                    self.pressed = Some(id);
                    // The node under the finger may want a hold of its own.
                    self.gestures.set_hold(self.tree.node(id).hold_us());
                    if self.tree.feedback(id) != Feedback::None {
                        self.tree.set_pressed(id, true);
                        self.tree.invalidate(id, Refresh::Transient);
                    }
                }
            }
            Gesture::Cancel => {
                self.gestures.set_hold(None);
                self.release();
            }
            Gesture::Tap(p) => {
                self.gestures.set_hold(None);
                match self.release() {
                    Some(node) => {
                        if let Some(id) = self.tree.action(node) {
                            out.push(UiEvent::Action { id, node, at: p });
                        }
                    }
                    None => {
                        if self.tree.hit(p) == Hit::Nothing {
                            out.push(UiEvent::Tap(p));
                        }
                    }
                }
            }
            Gesture::LongPress(p) => {
                self.gestures.set_hold(None);
                match self.release() {
                    Some(node) => {
                        if let Some(id) = self.tree.action(node) {
                            out.push(UiEvent::LongAction { id, node, at: p });
                        }
                    }
                    None => {
                        if self.tree.hit(p) == Hit::Nothing {
                            out.push(UiEvent::LongPress(p));
                        }
                    }
                }
            }
            Gesture::Swipe { dir, .. } => {
                self.gestures.set_hold(None);
                out.push(UiEvent::Swipe(dir));
            }
        }
    }
}

/// One rectangle for A2 feedback and one for the rest; see
/// [`Coalesce::Single`].
pub fn single(damage: &[Damage]) -> Vec<Damage> {
    let mut fast: Option<Damage> = None;
    let mut rest: Option<Damage> = None;
    for d in damage {
        let slot = if d.waveform == Waveform::A2 {
            &mut fast
        } else {
            &mut rest
        };
        *slot = Some(match *slot {
            None => *d,
            Some(s) => Damage {
                rect: s.rect.union(&d.rect),
                waveform: s.waveform.max(d.waveform),
            },
        });
    }
    fast.into_iter().chain(rest).collect()
}

/// Merges damage rectangles with the same waveform when they overlap or
/// when their union wastes little area (at most 25 % more than the two
/// parts). Fewer, slightly larger updates beat many small ones because the
/// driver runs one update at a time (`docs/ui-framework.md`, "E-ink rendering"). Rectangles
/// with different waveforms stay apart, so a fast A2 highlight is never
/// slowed down by a GL16 neighbour.
pub fn merge(mut damage: Vec<Damage>) -> Vec<Damage> {
    loop {
        let mut merged = false;
        'outer: for i in 0..damage.len() {
            for j in i + 1..damage.len() {
                let (a, b) = (damage[i], damage[j]);
                if a.waveform != b.waveform {
                    continue;
                }
                let u = a.rect.union(&b.rect);
                let cheap = u.area() * 4 <= (a.rect.area() + b.rect.area()) * 5;
                if a.rect.intersects(&b.rect) || cheap {
                    damage[i].rect = u;
                    damage.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            return damage;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Insets;
    use crate::input::Phase;
    use crate::text::{FamilyId, Fonts, TextStyle};
    use crate::tree::{progress, Kind, Node};

    fn ui(build: impl FnOnce(&mut Tree)) -> Ui {
        let mut t = Tree::new();
        build(&mut t);
        let mut ui = Ui::new(t, TextEngine::new(Fonts::embedded()), 600, 800);
        let first = ui.render();
        assert_eq!(
            first,
            vec![Damage {
                rect: Rect::new(0, 0, 600, 800),
                waveform: Waveform::GC16
            }]
        );
        ui
    }

    fn style() -> TextStyle {
        TextStyle::new(FamilyId(0), 40.0)
    }

    #[test]
    fn quick_panel_survives_rebuild_and_dismiss_restores_underlay() {
        use crate::screens::quick_panel::action;

        let underlay = |t: &mut Tree, gray| {
            let root = t.add(Node::plain().bg(gray).action(1), []);
            t.set_root(root);
        };
        let mut ui = ui(|t| underlay(t, 188));
        let styles = Styles::new(FamilyId(0));
        let state = QuickPanelState::default();
        ui.set_quick_panel(&styles, Some(state));
        assert_eq!(ui.render()[0].waveform, Waveform::GLKW16);
        let mounted = ui.tree.len();
        let point = Point { x: 500, y: 700 };
        assert!(matches!(ui.tree.hit(point), Hit::Target(node)
            if ui.tree.action(node) == Some(action::DISMISS)));

        for _ in 0..2 {
            ui.set_quick_panel(&styles, None);
            assert_eq!(ui.render()[0].waveform, Waveform::GLKW16);
            assert!(matches!(ui.tree.hit(point), Hit::Target(node)
                if ui.tree.action(node) == Some(1)));
            ui.set_quick_panel(&styles, Some(state));
            ui.render();
            assert_eq!(ui.tree.len(), mounted);
        }
        let mut next = Tree::new();
        underlay(&mut next, 147);
        ui.set_tree_with(next, Refresh::Auto);
        ui.render();
        assert!(matches!(ui.tree.hit(point), Hit::Target(node)
            if ui.tree.action(node) == Some(action::DISMISS)));

        ui.set_quick_panel(&styles, None);
        ui.render();
        let expected = self::ui(|t| underlay(t, 147));
        assert_eq!(ui.screen(), expected.screen());
    }

    #[test]
    fn tracked_swipe_retains_origin_and_preserves_screen_event() {
        let mut ui = ui(|t| {
            let root = t.add(Node::plain(), []);
            t.set_root(root);
        });
        let from = Point { x: 200, y: 80 };
        let to = Point { x: 210, y: 320 };
        let event = |phase, at: Point, time_us| TouchEvent {
            phase,
            id: 0,
            x: at.x,
            y: at.y,
            time_us,
        };
        ui.handle_touch(event(Phase::Down, from, 0));
        ui.handle_touch(event(Phase::Move, to, 30_000));
        let (events, swipe) = ui.handle_touch_with_swipe(event(Phase::Up, to, 60_000));
        assert_eq!(events, vec![UiEvent::Swipe(Direction::Down)]);
        let down = Some(Gesture::Swipe {
            dir: Direction::Down,
            from,
            to,
        });
        assert_eq!(swipe, down);
        ui.track_swipe(event(Phase::Down, from, 100_000));
        assert!(ui.tick(700_000).is_empty());
        assert_eq!(ui.track_swipe(event(Phase::Up, from, 710_000)), None);
        ui.track_swipe(event(Phase::Down, from, 800_000));
        ui.track_swipe(event(Phase::Move, to, 830_000));
        assert_eq!(ui.track_swipe(event(Phase::Up, to, 860_000)), down);
    }

    #[test]
    fn nothing_changed_means_no_damage() {
        let mut label = NodeId(0);
        let mut u = ui(|t| {
            label = t.label("Hello", style());
            let root = t.pad(Insets::all(50), label);
            t.set_root(root);
        });
        assert!(u.render().is_empty());
        u.tree.set_text(label, "Hello");
        assert!(u.render().is_empty());
    }

    #[test]
    fn text_change_damages_only_the_text_with_gl16() {
        let mut label = NodeId(0);
        let mut u = ui(|t| {
            label = t.label("Page 12", style());
            let other = t.label("Static", style());
            let col = t.add(Node::column(20), [other, label]);
            let root = t.pad(Insets::all(50), col);
            t.set_root(root);
        });
        let before = u.tree.rect(label);
        u.tree.set_text(label, "Page 13");
        let d = u.render();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].waveform, Waveform::GL16);
        // Only the changed digit, within the label.
        assert!(before.intersect(&d[0].rect) == Some(d[0].rect));
        assert!(
            d[0].rect.w < before.w / 3,
            "{:?} vs {:?}",
            d[0].rect,
            before
        );
    }

    #[test]
    fn progress_step_is_a_thin_du_strip() {
        let mut bar = NodeId(0);
        let mut u = ui(|t| {
            bar = t.add(progress(0.40, 12), []);
            let root = t.pad(Insets::all(50), bar);
            t.set_root(root);
        });
        u.tree.set_progress(bar, 0.41);
        let d = u.render();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].waveform, Waveform::DU);
        assert!(d[0].rect.w <= 8, "{:?}", d[0].rect);
        assert!(d[0].rect.h <= 6);
    }

    #[test]
    fn press_is_a2_and_release_restores_with_an_action() {
        let mut btn = NodeId(0);
        let mut u = ui(|t| {
            let l = t.label("Open", style());
            btn = t.button(Node::new(Kind::Spacer).border(3, 0, 12), l, 42);
            let root = t.align(0.5, 0.5, btn);
            t.set_root(root);
        });
        let c = u.tree.rect(btn).center();
        let touch = |phase, ms: u64| TouchEvent {
            phase,
            id: 0,
            x: c.x,
            y: c.y,
            time_us: ms * 1000,
        };
        assert!(u.handle_touch(touch(Phase::Down, 0)).is_empty());
        let d = u.render();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].waveform, Waveform::A2);
        assert!(u.tree.rect(btn).intersect(&d[0].rect) == Some(d[0].rect));
        let pressed = d[0].rect;
        let ev = u.handle_touch(touch(Phase::Up, 80));
        assert!(matches!(ev[..], [UiEvent::Action { id: 42, .. }]));
        let d = u.render();
        assert_eq!(d.len(), 1);
        // A2 crushed the label's gray edges: the restore cleans everything
        // A2 showed with one full-mode GLKW16 update, not a partial GL16.
        assert_eq!(d[0].waveform, Waveform::GLKW16);
        assert!(d[0].rect.intersect(&pressed) == Some(pressed));
        assert!(!u.has_fast_residue());
        // Cleaned once: nothing is left to send.
        assert!(u.render().is_empty());
    }

    #[test]
    fn a_node_can_ask_for_a_shorter_hold() {
        let mut btn = NodeId(0);
        let mut u = ui(|t| {
            let l = t.label("Open", style());
            // The book's actions open as fast as the reader's long press,
            // while the screen keeps its own, longer hold.
            btn = t.button(Node::new(Kind::Spacer).border(3, 0, 12).hold_ms(500), l, 42);
            let root = t.align(0.5, 0.5, btn);
            t.set_root(root);
        });
        u.gesture_config_mut().long_press_us = 1_000_000;
        let c = u.tree.rect(btn).center();
        assert!(u
            .handle_touch(TouchEvent {
                phase: Phase::Down,
                id: 0,
                x: c.x,
                y: c.y,
                time_us: 0,
            })
            .is_empty());
        // The node's hold, not the screen's.
        assert!(u.tick(400_000).is_empty());
        let ev = u.tick(500_000);
        assert!(matches!(ev[..], [UiEvent::LongAction { id: 42, .. }]));
    }

    #[test]
    fn a_node_without_a_hold_keeps_the_screen_threshold() {
        let mut btn = NodeId(0);
        let mut u = ui(|t| {
            let l = t.label("Open", style());
            btn = t.button(Node::new(Kind::Spacer).border(3, 0, 12), l, 42);
            let root = t.align(0.5, 0.5, btn);
            t.set_root(root);
        });
        u.gesture_config_mut().long_press_us = 1_000_000;
        let c = u.tree.rect(btn).center();
        u.handle_touch(TouchEvent {
            phase: Phase::Down,
            id: 0,
            x: c.x,
            y: c.y,
            time_us: 0,
        });
        assert!(u.tick(500_000).is_empty());
        let ev = u.tick(1_000_000);
        assert!(matches!(ev[..], [UiEvent::LongAction { id: 42, .. }]));
    }

    #[test]
    fn a2_waits_for_the_settling_update_and_a_flash_forgets_it() {
        let mut btn = NodeId(0);
        let mut u = ui(|t| {
            let l = t.label("Open", style());
            btn = t.button(Node::new(Kind::Spacer).border(3, 0, 12), l, 42);
            let root = t.align(0.5, 0.5, btn);
            t.set_root(root);
        });
        let c = u.tree.rect(btn).center();
        u.handle_touch(TouchEvent {
            phase: Phase::Down,
            id: 0,
            x: c.x,
            y: c.y,
            time_us: 0,
        });
        assert_eq!(u.render()[0].waveform, Waveform::A2);
        // Nothing settled yet: no cleaning while the finger is down.
        assert!(u.render().is_empty());
        assert!(u.has_fast_residue());
        u.request_full_refresh();
        assert_eq!(u.render()[0].waveform, Waveform::GC16);
        assert!(!u.has_fast_residue(), "a flash cleans everything");
    }

    #[test]
    fn clean_requests_use_glkw16() {
        let mut label = NodeId(0);
        let mut u = ui(|t| {
            label = t.label("Page 1", style());
            let root = t.pad(Insets::all(50), label);
            t.set_root(root);
        });
        u.tree.set_text(label, "Page 2");
        let d = u.render_clean();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].waveform, Waveform::GLKW16);
        u.tree.set_text(label, "Page 3");
        assert_eq!(u.render()[0].waveform, Waveform::GL16, "only once");
        u.request_clean_refresh();
        assert_eq!(
            u.render(),
            vec![Damage {
                rect: Rect::new(0, 0, 600, 800),
                waveform: Waveform::GLKW16
            }]
        );
        let mut next = Tree::new();
        let l = next.label("Next screen", style());
        let root = next.pad(Insets::all(50), l);
        next.set_root(root);
        u.set_tree_with(next, Refresh::Clean);
        assert_eq!(
            u.render(),
            vec![Damage {
                rect: Rect::new(0, 0, 600, 800),
                waveform: Waveform::GLKW16
            }]
        );
    }

    #[test]
    fn press_feedback_covers_the_whole_target() {
        // A button with no background or border: only its label paints,
        // but the A2 inversion must cover the full 9 mm target.
        let mut btn = NodeId(0);
        let mut u = ui(|t| {
            let l = t.label("A", style());
            btn = t.button(Node::plain(), l, 1);
            let root = t.align(0.5, 0.5, btn);
            t.set_root(root);
        });
        let r = u.tree.rect(btn);
        assert_eq!((r.w, r.h), (106, 106));
        let c = r.center();
        u.handle_touch(TouchEvent {
            phase: Phase::Down,
            id: 0,
            x: c.x,
            y: c.y,
            time_us: 0,
        });
        let d = u.render();
        assert_eq!(
            d,
            vec![Damage {
                rect: r,
                waveform: Waveform::A2
            }]
        );
    }

    #[test]
    fn tap_outside_targets_is_reported_for_zones() {
        let mut u = ui(|t| {
            let l = t.label("Text", style());
            t.set_root(l);
        });
        let ev = u.handle_touch(TouchEvent {
            phase: Phase::Down,
            id: 0,
            x: 500,
            y: 400,
            time_us: 0,
        });
        assert!(ev.is_empty());
        let ev = u.handle_touch(TouchEvent {
            phase: Phase::Up,
            id: 0,
            x: 500,
            y: 400,
            time_us: 50_000,
        });
        assert_eq!(ev, vec![UiEvent::Tap(Point { x: 500, y: 400 })]);
        assert!(u.render().is_empty(), "no feedback for zone taps");
    }

    #[test]
    fn every_nth_page_turn_is_full_gc16() {
        let mut body = NodeId(0);
        let mut u = ui(|t| {
            body = t.label("1", style());
            let root = t.pad(Insets::all(50), body);
            t.set_root(root);
        });
        u.full_refresh_every = 3;
        let mut kinds = Vec::new();
        for page in 2..=7 {
            u.tree.set_text(body, &page.to_string());
            u.tree.invalidate(body, Refresh::Page);
            let d = u.render();
            kinds.push(d.iter().map(|d| d.waveform).collect::<Vec<_>>());
        }
        assert_eq!(kinds[0], vec![Waveform::GL16]);
        assert_eq!(kinds[1], vec![Waveform::GL16]);
        assert_eq!(kinds[2], vec![Waveform::GC16]);
        assert_eq!(kinds[5], vec![Waveform::GC16]);
    }

    #[test]
    fn showing_an_overlay_damages_only_its_bars() {
        let mut overlay = NodeId(0);
        let mut u = ui(|t| {
            let page = t.label("Page text", style());
            let top = t.add(
                Node::new(Kind::Fixed {
                    w: None,
                    h: Some(100),
                })
                .bg(255)
                .border(2, 0, 0),
                [],
            );
            let gap = t.spacer(1);
            let bottom = t.add(
                Node::new(Kind::Fixed {
                    w: None,
                    h: Some(200),
                })
                .bg(255)
                .border(2, 0, 0),
                [],
            );
            overlay = t.add(Node::column(0).hidden(true), [top, gap, bottom]);
            let root = t.add(Node::new(Kind::Stack), [page, overlay]);
            t.set_root(root);
        });
        u.tree.set_hidden(overlay, false);
        let sent = u.render();
        let d = u.minimal_damage().to_vec();
        let total: i64 = d.iter().map(|d| d.rect.area()).sum();
        assert_eq!(d.len(), 2, "{d:?}");
        assert!(total <= 600 * 300, "middle of the screen untouched: {d:?}");
        // Pure black-and-white bars go out with DU...
        assert!(d.iter().all(|d| d.waveform == Waveform::DU));
        // ...as one update spanning both, for the one-at-a-time driver.
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].rect, d[0].rect.union(&d[1].rect));
        assert_eq!(sent[0].waveform, Waveform::DU);
        u.tree.set_hidden(overlay, true);
        u.render();
        assert_eq!(u.minimal_damage().len(), 2);
    }

    #[test]
    fn night_mode_inverts_with_a_full_refresh() {
        let mut u = ui(|t| {
            let l = t.label("Text", style());
            t.set_root(l);
        });
        assert_eq!(u.screen().get(599, 799), 255);
        u.set_night(true);
        let d = u.render();
        assert_eq!(d[0].waveform, Waveform::GC16);
        assert_eq!(u.screen().get(599, 799), 0);
    }

    #[test]
    fn single_keeps_feedback_apart() {
        let d = |x, y, w, h, wf| Damage {
            rect: Rect::new(x, y, w, h),
            waveform: wf,
        };
        let out = single(&[
            d(0, 0, 10, 10, Waveform::DU),
            d(500, 500, 10, 10, Waveform::GL16),
            d(100, 100, 50, 50, Waveform::A2),
        ]);
        assert_eq!(
            out,
            vec![
                d(100, 100, 50, 50, Waveform::A2),
                d(0, 0, 510, 510, Waveform::GL16)
            ]
        );
    }

    #[test]
    fn merge_rules() {
        let d = |x, y, w, h, wf| Damage {
            rect: Rect::new(x, y, w, h),
            waveform: wf,
        };
        // Adjacent same-waveform rects merge.
        let m = merge(vec![
            d(0, 0, 100, 50, Waveform::GL16),
            d(0, 52, 100, 50, Waveform::GL16),
        ]);
        assert_eq!(m, vec![d(0, 0, 100, 102, Waveform::GL16)]);
        // Far apart: the union would waste area, so they stay separate.
        let m = merge(vec![
            d(0, 0, 50, 50, Waveform::DU),
            d(500, 500, 50, 50, Waveform::DU),
        ]);
        assert_eq!(m.len(), 2);
        // Different waveforms never merge, even when overlapping.
        let m = merge(vec![
            d(0, 0, 100, 100, Waveform::A2),
            d(50, 50, 100, 100, Waveform::GL16),
        ]);
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn resize_updates_logical_bounds_and_buffers_for_landscape_rotation() {
        let mut tree = Tree::new();
        let r = tree.gap(10, 10);
        tree.set_root(r);
        let mut ui = Ui::new(tree, TextEngine::new(Fonts::embedded()), 1072, 1448);
        assert_eq!(ui.bounds(), Rect::new(0, 0, 1072, 1448));

        ui.resize(1448, 1072);
        assert_eq!(ui.bounds(), Rect::new(0, 0, 1448, 1072));
        assert_eq!(ui.profile().width, 1448);
        assert_eq!(ui.profile().height, 1072);
        assert_eq!(ui.screen().width, 1448);
        assert_eq!(ui.screen().height, 1072);
    }
}
