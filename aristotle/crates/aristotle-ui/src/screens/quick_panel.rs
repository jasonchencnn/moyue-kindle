// SPDX-License-Identifier: AGPL-3.0-or-later
//! Top-aligned quick controls rendered over any screen. The application
//! supplies the current device state and applies actions to the hardware.

use std::rc::Rc;

use aristotle_i18n::{tr, Msg};
use aristotle_screen::device_prefs::Orientation;

use super::icon_button;
use crate::geom::{Insets, Rect, MIN_TARGET};
use crate::icons::Icon;
use crate::text::{Align, Paragraph};
use crate::theme::{Styles, INK, PAPER};
use crate::theme_render::{self, PreparedPage, RenderedPage, Variables};
use crate::tree::{ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};
use crate::widgets::Slider;

/// Quick controls' action IDs.
pub mod action {
    use crate::tree::ActionId;

    /// Toggle the frontlight.
    pub const FRONTLIGHT: ActionId = 70_001;
    /// Toggle automatic brightness.
    pub const AUTO_BRIGHTNESS: ActionId = 70_002;
    /// Set brightness from the tap's x coordinate.
    pub const BRIGHTNESS_SET: ActionId = 70_003;
    /// Decrease brightness by one step.
    pub const BRIGHTNESS_DOWN: ActionId = 70_004;
    /// Increase brightness by one step.
    pub const BRIGHTNESS_UP: ActionId = 70_005;
    /// Toggle Wi-Fi.
    pub const WIFI: ActionId = 70_006;
    /// Toggle airplane mode.
    pub const AIRPLANE: ActionId = 70_007;
    /// Toggle Bluetooth.
    pub const BLUETOOTH: ActionId = 70_008;
    /// Request sleep.
    pub const SLEEP: ActionId = 70_009;
    /// Ask to restart.
    pub const REBOOT: ActionId = 70_010;
    /// Confirm restart.
    pub const REBOOT_CONFIRM: ActionId = 70_011;
    /// Cancel restart.
    pub const REBOOT_CANCEL: ActionId = 70_012;
    /// Ask to shut down.
    pub const POWEROFF: ActionId = 70_013;
    /// Confirm shutdown.
    pub const POWEROFF_CONFIRM: ActionId = 70_014;
    /// Cancel shutdown.
    pub const POWEROFF_CANCEL: ActionId = 70_015;
    /// Rotate the screen clockwise.
    pub const ROTATE: ActionId = 70_016;
    /// Close from the panel header.
    pub const CLOSE: ActionId = 70_017;
    /// Close by tapping outside the card.
    pub const DISMISS: ActionId = 70_018;
}

/// Highest frontlight setting on the panel's 0–24 scale.
pub const MAX_BRIGHTNESS_STEP: u8 = 24;

/// Device values and pending power confirmation shown by the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuickPanelState {
    /// Whether the frontlight is on.
    pub frontlight_on: bool,
    /// Whether brightness adjusts automatically.
    pub auto_brightness: bool,
    /// Frontlight level from zero to [`MAX_BRIGHTNESS_STEP`].
    pub brightness_step: u8,
    /// Whether Wi-Fi is enabled.
    pub wifi_on: bool,
    /// Whether airplane mode is enabled.
    pub airplane_mode: bool,
    /// Whether Bluetooth is enabled.
    pub bluetooth_on: bool,
    /// Hide Bluetooth controls on hardware without a Bluetooth radio.
    pub hide_bluetooth: bool,
    /// Current screen orientation.
    pub orientation: Orientation,
    /// Power prompt to show, if any.
    pub confirmation: Option<PowerConfirmation>,
    /// Whether the last device action failed.
    pub action_failed: bool,
}

/// The power prompt awaiting the user's decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerConfirmation {
    /// Ask to restart the device.
    Reboot,
    /// Ask to shut down the device.
    Poweroff,
}

/// A power command the application may dispatch to the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerCommand {
    /// Put the device to sleep.
    Sleep,
    /// Restart the device.
    Reboot,
    /// Shut down the device.
    Poweroff,
}

impl QuickPanelState {
    /// Whether holding this control should open Bluetooth settings.
    pub fn opens_bluetooth_settings_on_hold(&self, id: ActionId) -> bool {
        !self.hide_bluetooth && self.confirmation.is_none() && id == action::BLUETOOTH
    }

    /// Process a power or dismissal action. Rebuild the card if confirmation
    /// changes. Dispatch a power command only when this returns one.
    pub fn handle_power_action(&mut self, id: ActionId) -> Option<PowerCommand> {
        use action::*;
        match (self.confirmation, id) {
            (None, REBOOT) => self.confirmation = Some(PowerConfirmation::Reboot),
            (None, POWEROFF) => self.confirmation = Some(PowerConfirmation::Poweroff),
            (None, SLEEP) => return Some(PowerCommand::Sleep),
            (Some(PowerConfirmation::Reboot), REBOOT_CONFIRM) => {
                self.confirmation = None;
                return Some(PowerCommand::Reboot);
            }
            (Some(PowerConfirmation::Poweroff), POWEROFF_CONFIRM) => {
                self.confirmation = None;
                return Some(PowerCommand::Poweroff);
            }
            (Some(PowerConfirmation::Reboot), REBOOT_CANCEL)
            | (Some(PowerConfirmation::Poweroff), POWEROFF_CANCEL)
            | (_, CLOSE | DISMISS) => self.confirmation = None,
            _ => (),
        }
        None
    }
}

/// Resolve a slider tap using the laid-out rectangle of the brightness action.
pub fn brightness_step_at(rect: Rect, x: i32) -> u8 {
    Slider::step_at(rect, x, u32::from(MAX_BRIGHTNESS_STEP)) as u8
}

/// Move one frontlight step in the requested direction, within 0–24.
pub fn step_brightness(step: u8, increase: bool) -> u8 {
    let step = step.min(MAX_BRIGHTNESS_STEP);
    if increase {
        (step + 1).min(MAX_BRIGHTNESS_STEP)
    } else {
        step.saturating_sub(1)
    }
}

/// Advance the fixed orientation by 90° clockwise. Auto returns to upright.
pub fn rotate_clockwise(orientation: Orientation) -> Orientation {
    match orientation {
        Orientation::Auto | Orientation::LandscapeLeft => Orientation::Portrait,
        Orientation::Portrait => Orientation::LandscapeRight,
        Orientation::LandscapeRight => Orientation::PortraitInverted,
        Orientation::PortraitInverted => Orientation::LandscapeLeft,
    }
}

/// Build the fullscreen overlay with a top-aligned card and a dismissible
/// backdrop. Attach it to the existing tree with [`Tree::attach_overlay`].
pub fn build_quick_panel(t: &mut Tree, st: &Styles, state: &QuickPanelState) -> NodeId {
    let mut view = QuickPanelView::build(t, st);
    view.update(t, state);
    view.root
}

/// Nodes updated in place while the panel is mounted on a screen.
pub(crate) struct QuickPanelView {
    pub root: NodeId,
    native: NodeId,
    themed: Option<ThemedPanel>,
    title: NodeId,
    brightness: NodeId,
    slider: NodeId,
    orientation: NodeId,
    toggles: [NodeId; 5],
    controls: NodeId,
    reboot: NodeId,
    poweroff: NodeId,
    last: Option<QuickPanelState>,
}

impl QuickPanelView {
    pub fn build(t: &mut Tree, st: &Styles) -> Self {
        let close = icon_button(t, Icon::Close, 34, action::CLOSE);
        let title = t.label(tr(Msg::QuickPanelTitle), st.font_sm());
        let aligned_title = t.add(Node::new(Kind::Align { x: 0.0, y: 0.5 }).flex(1), [title]);
        let brightness = t.label("", st.font_xs());
        let header = t.add(
            Node::row(8).cross(Cross::Center),
            [aligned_title, brightness, close],
        );
        let header = t.fixed(None, Some(MIN_TARGET), Some(header));

        let (controls, slider, orientation, toggles) = controls(t, st);
        let reboot = confirm_power(t, st, PowerConfirmation::Reboot);
        let poweroff = confirm_power(t, st, PowerConfirmation::Poweroff);
        let body = t.add(Node::column(8), [header, controls, reboot, poweroff]);
        let native = backdrop(t, body);
        let root = t.add(Node::new(Kind::Stack), [native]);
        Self {
            root,
            native,
            themed: None,
            title,
            brightness,
            slider,
            orientation,
            toggles,
            controls,
            reboot,
            poweroff,
            last: None,
        }
    }

    pub fn update(&mut self, t: &mut Tree, state: &QuickPanelState) {
        let root = if let Some(theme) = t
            .quick_theme
            .clone()
            .filter(|_| state.confirmation.is_none() && !state.action_failed)
        {
            let new_page = self
                .themed
                .as_ref()
                .is_none_or(|panel| !Rc::ptr_eq(&panel.page, &theme.page));
            if new_page {
                self.themed = Some(ThemedPanel::build(t, theme.page, &theme.vars));
            }
            if let Some(panel) = &self.themed {
                panel.update(t, state, &theme.vars);
                panel.root
            } else {
                self.native
            }
        } else {
            self.native
        };
        if t.node(self.root).children.as_slice() != [root] {
            t.set_children(self.root, vec![root]);
            t.invalidate(self.root, crate::tree::Refresh::Auto);
        }
        if self.last == Some(*state) {
            return;
        }
        self.last = Some(*state);
        let brightness = state.brightness_step.min(MAX_BRIGHTNESS_STEP);
        t.set_text(
            self.title,
            tr(if state.action_failed {
                Msg::QuickPanelError
            } else {
                Msg::QuickPanelTitle
            }),
        );
        t.set_text(
            self.brightness,
            &format!(
                "{} {brightness}/{MAX_BRIGHTNESS_STEP}",
                tr(Msg::QuickPanelBrightness)
            ),
        );
        t.set_hidden(self.brightness, state.confirmation.is_some());
        t.set_hidden(self.controls, state.confirmation.is_some());
        t.set_hidden(
            self.reboot,
            state.confirmation != Some(PowerConfirmation::Reboot),
        );
        t.set_hidden(
            self.poweroff,
            state.confirmation != Some(PowerConfirmation::Poweroff),
        );

        let slider = t
            .widget_mut::<Slider>(self.slider)
            .expect("quick panel slider");
        slider.value = f32::from(brightness) / f32::from(MAX_BRIGHTNESS_STEP);
        t.invalidate(self.slider, crate::tree::Refresh::Auto);
        t.set_text(self.orientation, orientation_label(state.orientation));
        t.set_hidden(self.toggles[4], state.hide_bluetooth);
        for (node, active) in self.toggles.into_iter().zip([
            state.frontlight_on,
            state.auto_brightness,
            state.wifi_on,
            state.airplane_mode,
            state.bluetooth_on,
        ]) {
            t.set_inverted(node, active);
        }
    }
}

fn orientation_label(orientation: Orientation) -> &'static str {
    tr(match orientation {
        Orientation::Auto => Msg::QuickPanelAuto,
        Orientation::Portrait => Msg::QuickPanelPortrait,
        Orientation::PortraitInverted => Msg::QuickPanelInverted,
        Orientation::LandscapeLeft => Msg::QuickPanelLandscapeLeft,
        Orientation::LandscapeRight => Msg::QuickPanelLandscape,
    })
}

struct ThemedPanel {
    page: Rc<PreparedPage>,
    root: NodeId,
    rendered: RenderedPage,
    slider: Option<NodeId>,
    orientation: Option<NodeId>,
}

impl ThemedPanel {
    fn build(t: &mut Tree, page: Rc<PreparedPage>, vars: &Variables) -> Self {
        use action::*;

        let mut slider = None;
        let mut orientation = None;
        let rendered = page.compose(
            t,
            vars,
            |id| !crate::theme_v2::is_locked_quick_action(id),
            |t, id, font| {
                let msg = match id {
                    FRONTLIGHT => Msg::QuickPanelFrontlight,
                    AUTO_BRIGHTNESS => Msg::QuickPanelAutoBrightness,
                    WIFI => Msg::QuickPanelWifi,
                    AIRPLANE => Msg::QuickPanelAirplane,
                    BLUETOOTH => Msg::QuickPanelBluetooth,
                    SLEEP => Msg::QuickPanelSleep,
                    REBOOT => Msg::QuickPanelReboot,
                    POWEROFF => Msg::QuickPanelPoweroff,
                    BRIGHTNESS_DOWN => return theme_render::native_icon(t, Icon::Minus),
                    BRIGHTNESS_UP => return theme_render::native_icon(t, Icon::Plus),
                    BRIGHTNESS_SET => {
                        let node = t.custom(Slider::new(0.0));
                        slider = Some(node);
                        return node;
                    }
                    ROTATE => {
                        let label = t.text(Paragraph::plain("", font, Align::Center));
                        orientation = Some(label);
                        return t.align(0.5, 0.5, label);
                    }
                    _ => return t.spacer(0),
                };
                theme_render::native_label(t, tr(msg), font)
            },
        );

        // Build the same top-aligned header geometry as the native CLOSE
        // button. The white backing keeps the icon legible over decorations.
        let close = icon_button(t, Icon::Close, 34, CLOSE);
        t.set_bg(close, PAPER);
        let filler = t.spacer(1);
        let row = t.add(Node::row(8).cross(Cross::Center), [filler, close]);
        let row = t.fixed(None, Some(MIN_TARGET), Some(row));
        let top = top_aligned(t, row, false);
        let dismiss = dismissal_backdrop(t);
        let surface = page.content_bounds().map(|rect| {
            // Only the panel's content area masks the screen beneath it.
            // Empty space still hits the native dismissal backdrop.
            let mut surface = Node::plain().bg(PAPER);
            surface.hit_passthrough = true;
            let surface = t.add(surface, []);
            t.positioned(rect, surface)
        });
        let root = t.add(
            Node::new(Kind::Stack),
            [dismiss]
                .into_iter()
                .chain(surface)
                .chain([rendered.root, top]),
        );
        Self {
            page,
            root,
            rendered,
            slider,
            orientation,
        }
    }

    fn update(&self, t: &mut Tree, state: &QuickPanelState, vars: &Variables) {
        use action::*;

        self.rendered.update(t, vars);
        for &(id, node) in &self.rendered.slots {
            if id == BLUETOOTH {
                t.set_hidden(node, state.hide_bluetooth);
            }
            let active = match id {
                FRONTLIGHT => state.frontlight_on,
                AUTO_BRIGHTNESS => state.auto_brightness,
                WIFI => state.wifi_on,
                AIRPLANE => state.airplane_mode,
                BLUETOOTH => state.bluetooth_on,
                _ => continue,
            };
            t.set_inverted(node, active);
        }
        if let Some(node) = self.slider {
            if let Some(slider) = t.widget_mut::<Slider>(node) {
                let value = f32::from(state.brightness_step.min(MAX_BRIGHTNESS_STEP))
                    / f32::from(MAX_BRIGHTNESS_STEP);
                if slider.value != value {
                    slider.value = value;
                    t.invalidate(node, crate::tree::Refresh::Auto);
                }
            }
        }
        if let Some(node) = self.orientation {
            t.set_text(node, orientation_label(state.orientation));
        }
    }
}

fn backdrop(t: &mut Tree, body: NodeId) -> NodeId {
    let top = top_aligned(t, body, true);
    let backdrop = dismissal_backdrop(t);
    t.add(Node::new(Kind::Stack), [backdrop, top])
}

fn top_aligned(t: &mut Tree, body: NodeId, native_card: bool) -> NodeId {
    let mut card = Node::new(Kind::Padding(Insets::all(12)));
    if native_card {
        card = card.bg(PAPER).border(3, INK, 18);
    }
    let card = t.add(card, [body]);
    let card = t.fixed(Some(960), None, Some(card));
    let card = t.pad(Insets::new(8, 12, 0, 12), card);
    t.align(0.5, 0.0, card)
}

fn dismissal_backdrop(t: &mut Tree) -> NodeId {
    // Cover the status line behind the card so cropped fragments of the
    // clock and battery do not show in the margins.
    let strip = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(crate::status::STATUS_H),
        })
        .bg(PAPER),
        [],
    );
    t.add(
        Node::column(0)
            .action(action::DISMISS)
            .feedback(Feedback::None),
        [strip],
    )
}

fn controls(t: &mut Tree, st: &Styles) -> (NodeId, NodeId, NodeId, [NodeId; 5]) {
    use action::*;

    let (frontlight, _) = tile(t, st, Msg::QuickPanelFrontlight, Icon::Sun, FRONTLIGHT);
    let (auto, _) = tile(
        t,
        st,
        Msg::QuickPanelAutoBrightness,
        Icon::SunSmall,
        AUTO_BRIGHTNESS,
    );
    let (rotate, orientation) = tile(t, st, Msg::QuickPanelPortrait, Icon::RotateCw, ROTATE);
    let light = t.add(Node::row(8), [frontlight, auto, rotate]);
    let light = t.fixed(None, Some(MIN_TARGET), Some(light));

    let down = icon_button(t, Icon::Minus, 34, BRIGHTNESS_DOWN);
    let up = icon_button(t, Icon::Plus, 34, BRIGHTNESS_UP);
    let slider = t.custom(Slider::new(0.0));
    let slider_target = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(MIN_TARGET),
        })
        .flex(1)
        .action(BRIGHTNESS_SET)
        .feedback(Feedback::None),
        [slider],
    );
    let brightness = t.add(Node::row(8).cross(Cross::Center), [down, slider_target, up]);

    let (wifi, _) = tile(t, st, Msg::QuickPanelWifi, Icon::Wifi, WIFI);
    let (airplane, _) = tile(t, st, Msg::QuickPanelAirplane, Icon::Airplane, AIRPLANE);
    let (bluetooth, _) = tile(t, st, Msg::QuickPanelBluetooth, Icon::Bluetooth, BLUETOOTH);
    let wireless = t.add(Node::row(8), [wifi, airplane, bluetooth]);
    let wireless = t.fixed(None, Some(MIN_TARGET), Some(wireless));

    let (sleep, _) = tile(t, st, Msg::QuickPanelSleep, Icon::Moon, SLEEP);
    let (reboot, _) = tile(t, st, Msg::QuickPanelReboot, Icon::Refresh, REBOOT);
    let (poweroff, _) = tile(t, st, Msg::QuickPanelPoweroff, Icon::Power, POWEROFF);
    let power = t.add(Node::row(8), [sleep, reboot, poweroff]);
    let power = t.fixed(None, Some(MIN_TARGET), Some(power));
    let controls = t.add(Node::column(8), [light, brightness, wireless, power]);
    (
        controls,
        slider,
        orientation,
        [frontlight, auto, wifi, airplane, bluetooth],
    )
}

fn tile(t: &mut Tree, st: &Styles, label: Msg, icon: Icon, action: ActionId) -> (NodeId, NodeId) {
    let icon = t.icon(icon, 34, INK);
    let label = t.label(tr(label), st.font_xs());
    let content = t.add(Node::column(2).cross(Cross::Center), [icon, label]);
    let button = t.button(Node::plain().flex(1).border(2, INK, 12), content, action);
    (button, label)
}

fn confirm_power(t: &mut Tree, st: &Styles, prompt: PowerConfirmation) -> NodeId {
    let (question, label, cancel, confirm) = match prompt {
        PowerConfirmation::Reboot => (
            tr(Msg::QuickPanelRebootQuestion),
            tr(Msg::QuickPanelRebootConfirm),
            action::REBOOT_CANCEL,
            action::REBOOT_CONFIRM,
        ),
        PowerConfirmation::Poweroff => (
            tr(Msg::QuickPanelPoweroffQuestion),
            tr(Msg::QuickPanelPoweroffConfirm),
            action::POWEROFF_CANCEL,
            action::POWEROFF_CONFIRM,
        ),
    };
    let question = t.text(Paragraph::plain(question, st.font_sm(), Align::Center));
    let cancel_label = t.label(tr(Msg::CommonCancel), st.font_xs());
    let confirm_label = t.label(label, st.font_xs());
    let cancel = t.button(
        Node::plain().flex(1).border(2, INK, 12),
        cancel_label,
        cancel,
    );
    let confirm = t.button(
        Node::plain().flex(1).border(3, INK, 12),
        confirm_label,
        confirm,
    );
    let buttons = t.add(Node::row(8), [cancel, confirm]);
    t.add(Node::column(8), [question, buttons])
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{min_target, Density, Point, Rect, Screen};
    use crate::input::{Phase, TouchEvent};
    use crate::text::{FamilyId, FontData, Fonts, TextEngine};
    use crate::tree::Hit;
    use crate::ui::{Ui, UiEvent};

    const UNDERLAY: ActionId = 1;

    fn layout(width: i32, height: i32, dpi: u16, state: QuickPanelState) -> Ui {
        let density = Density::new(dpi).unwrap();
        let mut fonts = Fonts::embedded();
        let face = fonts
            .add_face(FontData::Static(include_bytes!(
                "../../assets/test-fonts/CjkFixture-Regular.ttf"
            )))
            .unwrap();
        let cjk = fonts
            .add_family("Fixture", [Some(face), None, None, None])
            .unwrap();
        fonts.add_fallback(cjk);
        let st = Styles::new(FamilyId(0)).with_density(density);
        let mut tree = Tree::new();
        let underlay = tree.add(Node::plain().action(UNDERLAY), []);
        tree.set_root(underlay);
        let panel = build_quick_panel(&mut tree, &st, &state);
        tree.attach_overlay(panel);
        let profile = Screen::new(width as u32, height as u32, dpi).unwrap();
        let mut ui = Ui::with_screen(tree, TextEngine::new(fonts), profile);
        ui.render();
        ui
    }

    #[test]
    fn controls_fit_at_supported_densities_and_mask_closes() {
        let cases = [
            (600, 800, 167),
            (758, 1024, 212),
            (1264, 1680, 300),
            (600, 800, 300),
            (800, 600, 300),
        ];
        for lang in ["zh", "en", "pl"] {
            aristotle_i18n::with_language(lang, || {
                for (w, h, dpi) in cases {
                    for (confirmation, expected) in [
                        (
                            None,
                            &[
                                action::CLOSE,
                                action::FRONTLIGHT,
                                action::AUTO_BRIGHTNESS,
                                action::ROTATE,
                                action::BRIGHTNESS_DOWN,
                                action::BRIGHTNESS_SET,
                                action::BRIGHTNESS_UP,
                                action::WIFI,
                                action::AIRPLANE,
                                action::BLUETOOTH,
                                action::SLEEP,
                                action::REBOOT,
                                action::POWEROFF,
                            ][..],
                        ),
                        (
                            Some(PowerConfirmation::Reboot),
                            &[action::CLOSE, action::REBOOT_CANCEL, action::REBOOT_CONFIRM][..],
                        ),
                        (
                            Some(PowerConfirmation::Poweroff),
                            &[
                                action::CLOSE,
                                action::POWEROFF_CANCEL,
                                action::POWEROFF_CONFIRM,
                            ][..],
                        ),
                    ] {
                        let ui = layout(
                            w,
                            h,
                            dpi,
                            QuickPanelState {
                                confirmation,
                                ..QuickPanelState::default()
                            },
                        );
                        let (tree, screen) = (&ui.tree, ui.bounds());
                        let density = ui.profile().density;
                        let min = min_target(density);
                        let card_padding = Point {
                            x: w / 2,
                            y: density.px(13),
                        };
                        assert!(matches!(tree.hit(card_padding), Hit::Blocked));
                        let mut targets = Vec::new();
                        for i in 0..tree.len() as u32 {
                            let node = NodeId(i);
                            let Some(id) = tree.node(node).action else {
                                continue;
                            };
                            if id == UNDERLAY
                                || !tree.is_visible(node)
                                || tree.rect(node).is_empty()
                            {
                                continue;
                            }
                            let rect = tree.rect(node);
                            if id == action::DISMISS {
                                assert_eq!(rect, screen);
                                let corner = Point { x: w - 1, y: h - 1 };
                                assert!(
                                    matches!(tree.hit(corner), Hit::Target(target) if target == node)
                                );
                                continue;
                            }
                            assert!(
                                screen.contains_rect(&rect),
                                "{w}x{h}/{dpi} action {id}: {rect:?}"
                            );
                            assert!(
                                rect.w >= min && rect.h >= min,
                                "{w}x{h}/{dpi} action {id}: {rect:?}"
                            );
                            assert!(
                                matches!(tree.hit(rect.center()), Hit::Target(target) if target == node)
                            );
                            assert!(targets.iter().all(|(_, other)| !rect.intersects(other)));
                            targets.push((id, rect));
                        }
                        let mut ids: Vec<_> = targets.into_iter().map(|(id, _)| id).collect();
                        ids.sort_unstable();
                        let mut expected = expected.to_vec();
                        expected.sort_unstable();
                        assert_eq!(ids, expected);
                    }
                }
            });
        }
    }

    #[test]
    fn bluetooth_tile_distinguishes_tap_from_settings_hold() {
        let state = QuickPanelState::default();
        let mut ui = layout(1264, 1680, 300, state);
        let tile = (0..ui.tree.len() as u32)
            .map(NodeId)
            .find(|&node| ui.tree.action(node) == Some(action::BLUETOOTH))
            .unwrap();
        let at = ui.tree.rect(tile).center();
        let down = TouchEvent {
            phase: Phase::Down,
            id: 0,
            x: at.x,
            y: at.y,
            time_us: 1_000_000,
        };
        let lift = |time_us| TouchEvent {
            phase: Phase::Up,
            time_us,
            ..down
        };

        ui.handle_touch(down);
        assert!(matches!(
            ui.handle_touch(lift(1_100_000)).as_slice(),
            [UiEvent::Action {
                id: action::BLUETOOTH,
                ..
            }]
        ));
        ui.handle_touch(TouchEvent {
            time_us: 2_000_000,
            ..down
        });
        assert!(matches!(
            ui.tick(2_650_000).as_slice(),
            [UiEvent::LongAction { id, .. }] if state.opens_bluetooth_settings_on_hold(*id)
        ));
        assert!(ui.handle_touch(lift(2_700_000)).is_empty());

        let hidden_state = QuickPanelState {
            hide_bluetooth: true,
            ..QuickPanelState::default()
        };
        assert!(!hidden_state.opens_bluetooth_settings_on_hold(action::BLUETOOTH));
        let hidden_ui = layout(1264, 1680, 300, hidden_state);
        assert!(
            !(0..hidden_ui.tree.len() as u32)
                .map(NodeId)
                .any(|node| hidden_ui.tree.action(node) == Some(action::BLUETOOTH)
                    && hidden_ui.tree.is_visible(node)),
            "Bluetooth tile must be hidden on hardware without Bluetooth"
        );
    }

    #[test]
    fn power_requires_matching_confirmation_and_clears_on_dismiss() {
        let mut state = QuickPanelState::default();
        assert_eq!(state.handle_power_action(action::REBOOT_CONFIRM), None);
        assert_eq!(state.handle_power_action(action::POWEROFF_CONFIRM), None);
        assert_eq!(state.handle_power_action(action::REBOOT), None);
        assert_eq!(state.confirmation, Some(PowerConfirmation::Reboot));
        assert_eq!(state.handle_power_action(action::POWEROFF_CONFIRM), None);
        assert_eq!(state.handle_power_action(action::SLEEP), None);
        assert_eq!(
            state.handle_power_action(action::REBOOT_CONFIRM),
            Some(PowerCommand::Reboot)
        );
        assert_eq!(state.handle_power_action(action::REBOOT_CONFIRM), None);
        assert_eq!(state.handle_power_action(action::POWEROFF), None);
        assert_eq!(state.handle_power_action(action::POWEROFF_CANCEL), None);
        assert_eq!(state.confirmation, None);
        assert_eq!(state.handle_power_action(action::POWEROFF), None);
        assert_eq!(state.handle_power_action(action::DISMISS), None);
        assert_eq!(state.handle_power_action(action::POWEROFF_CONFIRM), None);
        assert_eq!(state.handle_power_action(action::POWEROFF), None);
        assert_eq!(
            state.handle_power_action(action::POWEROFF_CONFIRM),
            Some(PowerCommand::Poweroff)
        );
        assert_eq!(
            state.handle_power_action(action::SLEEP),
            Some(PowerCommand::Sleep)
        );
    }

    #[test]
    fn brightness_stays_within_twenty_four_steps() {
        let rect = Rect::new(40, 20, 300, 106);
        assert_eq!(brightness_step_at(rect, -10), 0);
        assert_eq!(brightness_step_at(rect, rect.center().x), 12);
        assert_eq!(brightness_step_at(rect, 340), 24);
        assert_eq!(step_brightness(0, false), 0);
        assert_eq!(step_brightness(12, false), 11);
        assert_eq!(step_brightness(12, true), 13);
        assert_eq!(step_brightness(u8::MAX, true), 24);
        assert_eq!(step_brightness(u8::MAX, false), 23);
    }

    fn save_png(c: &crate::canvas::Canvas, path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut q = c.clone();
        q.quantize16();
        let f = std::fs::File::create(path).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), q.width, q.height);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        e.write_header()
            .and_then(|mut w| w.write_image_data(&q.packed()))
            .unwrap();
    }

    #[test]
    fn render_quick_panel_bluetooth_adaptation_screenshots() {
        let shots_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../docs/tasks/FIX-20261215-MODAL-KEYS-BT/screenshots");

        aristotle_i18n::with_language("zh", || {
            let ko2 = layout(
                1264,
                1680,
                300,
                QuickPanelState {
                    hide_bluetooth: false,
                    wifi_on: true,
                    bluetooth_on: true,
                    ..QuickPanelState::default()
                },
            );
            save_png(ko2.screen(), &shots_dir.join("ko2_quick_panel_with_bt.png"));

            let pw3 = layout(
                1072,
                1448,
                300,
                QuickPanelState {
                    hide_bluetooth: true,
                    wifi_on: true,
                    ..QuickPanelState::default()
                },
            );
            save_png(pw3.screen(), &shots_dir.join("pw3_quick_panel_no_bt.png"));

            let (tree, screen) = (&pw3.tree, pw3.bounds());
            let min = min_target(pw3.profile().density);
            let tile_rect = |action_id: ActionId| {
                let nodes: Vec<NodeId> = (0..tree.len() as u32)
                    .map(NodeId)
                    .filter(|&node| {
                        tree.action(node) == Some(action_id)
                            && tree.is_visible(node)
                            && !tree.rect(node).is_empty()
                    })
                    .collect();
                assert_eq!(
                    nodes.len(),
                    1,
                    "expected one visible tile for action {action_id}"
                );
                let rect = tree.rect(nodes[0]);
                assert!(
                    screen.contains_rect(&rect),
                    "action {action_id} lies outside the screen: {rect:?}"
                );
                assert!(rect.w > 0, "action {action_id} has no width: {rect:?}");
                assert!(
                    rect.h >= min,
                    "action {action_id} is shorter than {min}: {rect:?}"
                );
                rect
            };

            let wifi = tile_rect(action::WIFI);
            let airplane = tile_rect(action::AIRPLANE);
            assert!(
                !wifi.intersects(&airplane),
                "Wi-Fi {wifi:?} overlaps Airplane {airplane:?}"
            );
            assert!(
                !(0..tree.len() as u32)
                    .map(NodeId)
                    .any(|node| tree.action(node) == Some(action::BLUETOOTH)
                        && tree.is_visible(node)),
                "Bluetooth tile must be hidden when hide_bluetooth is true"
            );
        });
    }

    #[test]
    fn rotation_cycles_clockwise_and_can_leave_auto() {
        let mut current = Orientation::Portrait;
        for expected in [
            Orientation::LandscapeRight,
            Orientation::PortraitInverted,
            Orientation::LandscapeLeft,
            Orientation::Portrait,
        ] {
            current = rotate_clockwise(current);
            assert_eq!(current, expected);
        }
        assert_eq!(rotate_clockwise(Orientation::Auto), Orientation::Portrait);
    }
}
