// SPDX-License-Identifier: AGPL-3.0-or-later
//! Transition frames outside the app's interactive lifetime.

use aristotle_hal::framebuffer::{Framebuffer, Waveform};
use aristotle_render::plato_core::anyhow::{format_err, Error};
use aristotle_ui::geom::Screen;
use aristotle_ui::screens::transition::{self, Stage};
use aristotle_ui::text::{FamilyId, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::Refresh;
use aristotle_ui::ui::Ui;

use crate::panel::{Content, Panel};
use crate::Args;

/// Shows a transition using the current UI fonts and panel refresh policy.
pub fn show(panel: &mut Panel, ui: &mut Ui, stage: Stage, refresh: Refresh) -> Result<(), Error> {
    let styles = Styles::new(FamilyId(0)).with_density(ui.text.density());
    ui.set_tree_with(transition::build(&styles, stage), refresh);
    let damage = ui.render();
    panel.present(ui, &damage, Content::Chrome)?;
    Ok(())
}

/// Draw one frame while the launcher still owns the panel.
pub fn run(args: &Args, value: &str) -> Result<(), Error> {
    let stage =
        Stage::parse(value).ok_or_else(|| format_err!("unknown transition stage {value}"))?;
    let prefs = std::fs::read(args.library.join(crate::prefs::Prefs::FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let language = args
        .lang
        .as_deref()
        .or_else(|| prefs.as_ref()?.get("language")?.as_str())
        .unwrap_or("zh");
    aristotle_i18n::set_language(language);
    let mut fb = Framebuffer::open("/dev/fb0")?;
    let geometry = fb.geometry();
    let dpi = aristotle_hal::platform::detect_kobo()
        .ok()
        .flatten()
        .map(|id| id.model.dpi())
        .or_else(|| {
            aristotle_hal::platform::Platform::model()
                .ok()
                .map(|m| m.dpi())
        })
        .unwrap_or(300);
    let profile =
        Screen::new(geometry.width, geometry.height, dpi).map_err(|e| format_err!("{e}"))?;
    let styles = Styles::new(FamilyId(0)).with_density(profile.density);
    let fonts = crate::ui_fonts(&args.data.join("serif"), &args.data.join("fonts"))?;
    let mut ui = Ui::with_screen(
        transition::build(&styles, stage),
        TextEngine::new(fonts),
        profile,
    );
    ui.render();
    let canvas = ui.screen();
    let rect = fb.full_screen();
    fb.blit(&canvas.pixels, canvas.stride as usize, rect);
    let marker = fb.update(rect, Waveform::GCK16, true)?;
    fb.wait(marker)?;
    Ok(())
}
