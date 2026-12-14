// SPDX-License-Identifier: AGPL-3.0-or-later
//! FB-05 QA simulation test:
//! - AC-1: Live status bar clock & battery updates with lightweight partial refresh (no GC16 flash).
//! - AC-2: Real page numbers (no empty / 0/0 / hardcoded 128/1046) & smooth remaining time,
//!   with no overlap or clipping at PW2 (758x1024@212dpi) and KO2 (1264x1680@300dpi).
//! - AC-3: Closing the reader menu requests a full GC16 de-ghosting refresh.
//! - AC-4: Simulated touch/click flow, waveform logs, and real PNG screenshots in
//!   `docs/tasks/FB-05/evidence/`.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aristotle_screen::{ReaderBarConfig, ReaderBarPreset};
use aristotle_ui::geom::{Density, Rect, Screen, Size};
use aristotle_ui::input::{Phase, TouchEvent};
use aristotle_ui::screens::reader::{Reader, Settings};
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{Kind, NodeId, Tree};
use aristotle_ui::ui::{Damage, Ui, UiEvent};
use aristotle_ui::waveform::Waveform;

#[derive(Clone, Copy)]
struct DeviceProfile {
    name: &'static str,
    prefix: &'static str,
    width: u32,
    height: u32,
    dpi: u16,
}

const KO2: DeviceProfile = DeviceProfile {
    name: "KO2 (1264x1680@300dpi)",
    prefix: "",
    width: 1264,
    height: 1680,
    dpi: 300,
};

const PW2: DeviceProfile = DeviceProfile {
    name: "PW2 (758x1024@212dpi)",
    prefix: "pw2_",
    width: 758,
    height: 1024,
    dpi: 212,
};

fn evidence_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/tasks/FB-05/evidence")
}

fn load_fonts() -> (Fonts, [FamilyId; 3]) {
    let mut fonts = Fonts::embedded();
    let candidates = [
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/PingFang.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(face) = fonts.add_face(FontData::Shared(Arc::new(bytes))) {
                if let Some(family) = fonts.add_family("CJK-QA", [Some(face), None, None, None]) {
                    fonts.add_fallback(family);
                    break;
                }
            }
        }
    }
    let fam = FamilyId(0);
    (fonts, [fam; 3])
}

fn save_gray_png(data: &[u8], w: u32, h: u32, stride: usize, path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create evidence dir");
    }
    let file = File::create(path).expect("create png");
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, w, h);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header().expect("png header");
    if stride == w as usize {
        png_writer.write_image_data(data).expect("png data");
    } else {
        let mut tight = Vec::with_capacity(w as usize * h as usize);
        for y in 0..h as usize {
            tight.extend_from_slice(&data[y * stride..y * stride + w as usize]);
        }
        png_writer.write_image_data(&tight).expect("png data");
    }
}

fn tap(ui: &mut Ui, x: i32, y: i32) -> Vec<UiEvent> {
    let mut events = ui.handle_touch(TouchEvent {
        phase: Phase::Down,
        id: 0,
        x,
        y,
        time_us: 0,
    });
    events.extend(ui.handle_touch(TouchEvent {
        phase: Phase::Up,
        id: 0,
        x,
        y,
        time_us: 60_000,
    }));
    events
}

fn node_text(tree: &Tree, id: NodeId) -> String {
    match &tree.node(id).kind {
        Kind::Text { para, .. } => para.text().to_string(),
        _ => panic!("expected text node {id:?}"),
    }
}

fn assert_non_overlapping_row(rects: &[(&str, Rect)], screen_w: i32, label: &str) {
    for (name, r) in rects {
        assert!(r.w > 0 && r.h > 0, "{label}: {name} has empty rect {r:?}");
        assert!(
            r.x >= 0 && r.right() <= screen_w,
            "{label}: {name} clipped horizontally: {r:?} (screen_w={screen_w})"
        );
    }
    for pair in rects.windows(2) {
        let (n1, r1) = pair[0];
        let (n2, r2) = pair[1];
        assert!(
            r1.right() <= r2.x,
            "{label}: {n1} ({r1:?}) overlaps {n2} ({r2:?})"
        );
    }
}

fn assert_bar_layout_clean(ui: &Ui, reader: &Reader, profile: DeviceProfile) {
    let w = profile.width as i32;
    let clock_r = ui.tree.rect(reader.header_clock);
    let bat_r = ui.tree.rect(reader.header_battery);
    let bat_pct_r = ui.tree.rect(reader.header_battery_pct);
    let ribbon_r = ui.tree.rect(reader.bookmark_ribbon);
    assert_non_overlapping_row(
        &[
            ("header_battery_pct", bat_pct_r),
            ("header_battery", bat_r),
            ("header_clock", clock_r),
            ("bookmark_ribbon", ribbon_r),
        ],
        w,
        &format!("{} header", profile.name),
    );

    let ch_r = ui.tree.rect(reader.footer_chapter);
    let rem_r = ui.tree.rect(reader.footer_remaining);
    assert_non_overlapping_row(
        &[("footer_chapter", ch_r), ("footer_remaining", rem_r)],
        w,
        &format!("{} footer row 1", profile.name),
    );

    let bar_r = ui.tree.rect(reader.footer_bar);
    let pct_r = ui.tree.rect(reader.footer_pct);
    let page_r = ui.tree.rect(reader.footer_page);
    assert_non_overlapping_row(
        &[
            ("footer_bar", bar_r),
            ("footer_pct", pct_r),
            ("footer_page", page_r),
        ],
        w,
        &format!("{} footer row 2", profile.name),
    );
}

fn format_damage(dmg: &[Damage]) -> String {
    dmg.iter()
        .map(|d| {
            format!(
                "{:?}@({},{},{}x{})",
                d.waveform, d.rect.x, d.rect.y, d.rect.w, d.rect.h
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn run_device_simulation(profile: DeviceProfile, log: &mut Vec<String>) {
    aristotle_i18n::set_language("zh");
    let cfg = ReaderBarConfig::for_preset(ReaderBarPreset::Full);
    assert!(cfg.shows_clock());
    assert!(cfg.shows_battery());

    let (fonts, families) = load_fonts();
    let mut text = TextEngine::new(fonts);
    let density = Density::new(profile.dpi).expect("valid dpi");
    let styles = Styles::new(families[0]).with_density(density);
    let size = Size::new(profile.width as i32, profile.height as i32);

    let (tree, mut reader) =
        Reader::build_for_size(&mut text, &styles, families, Settings::default(), size);
    let screen = Screen::new(profile.width, profile.height, profile.dpi).expect("valid screen");
    let mut ui = Ui::with_screen(tree, text, screen);
    let initial_dmg = ui.render();
    log.push(format!(
        "[{}] t0 initial render: {}",
        profile.name,
        format_damage(&initial_dmg)
    ));

    // Initial assertions: page number is not empty / 0/0 / hardcoded 128/1046.
    let page0 = node_text(&ui.tree, reader.footer_page);
    let rem0 = node_text(&ui.tree, reader.footer_remaining);
    let clock0 = node_text(&ui.tree, reader.header_clock);
    let bat0 = node_text(&ui.tree, reader.header_battery_pct);
    assert_eq!(clock0, "21:38");
    assert_eq!(bat0, "84%");
    assert!(
        page0.starts_with("1 / ") && !page0.contains("0 / 0") && page0 != "128 / 1046",
        "unexpected initial page label: {page0}"
    );
    assert!(
        !rem0.is_empty() && !rem0.contains("12 分钟"),
        "unexpected initial remaining: {rem0}"
    );
    assert_bar_layout_clean(&ui, &reader, profile);

    let out = evidence_dir();
    save_gray_png(
        &ui.screen().pixels,
        profile.width,
        profile.height,
        ui.screen().stride as usize,
        &out.join(format!("{}reader_bar_t0.png", profile.prefix)),
    );

    // Step 1: Advance clock & battery while staying on the reading page.
    let changed = reader.update_status(&mut ui.tree, "21:39", Some(67), true);
    assert!(changed, "status update should report changed=true");
    let status_dmg = ui.render();
    log.push(format!(
        "[{}] t1 clock/battery update (21:39, 67%+): {}",
        profile.name,
        format_damage(&status_dmg)
    ));
    assert!(!status_dmg.is_empty(), "status update must produce damage");
    assert!(
        status_dmg.iter().all(|d| d.waveform != Waveform::GC16),
        "status update must use lightweight partial refresh, not GC16: {status_dmg:?}"
    );
    assert_eq!(node_text(&ui.tree, reader.header_clock), "21:39");
    assert_eq!(node_text(&ui.tree, reader.header_battery_pct), "67%+");

    // Step 2: Simulate forward page turn (tap right side of body) + smooth speed update.
    reader.record_page_turn_duration(62.0);
    let turn_evs = tap(
        &mut ui,
        (profile.width * 3 / 4) as i32,
        (profile.height / 2) as i32,
    );
    for ev in turn_evs {
        reader.handle(&mut ui, ev);
    }
    let turn_dmg = ui.render();
    log.push(format!(
        "[{}] t1 after page turn (current={}): {}",
        profile.name,
        reader.current,
        format_damage(&turn_dmg)
    ));
    if reader.page_count() > 1 {
        assert_eq!(reader.current, 1);
        let page1 = node_text(&ui.tree, reader.footer_page);
        let rem1 = node_text(&ui.tree, reader.footer_remaining);
        assert_ne!(page1, page0, "page number must advance on turn");
        assert!(!rem1.is_empty(), "remaining time must remain non-empty");
    }
    assert_bar_layout_clean(&ui, &reader, profile);

    save_gray_png(
        &ui.screen().pixels,
        profile.width,
        profile.height,
        ui.screen().stride as usize,
        &out.join(format!("{}reader_bar_t1_updated.png", profile.prefix)),
    );

    // Step 3: Simulate tap to open reader menu.
    let open_evs = tap(
        &mut ui,
        (profile.width / 2) as i32,
        (profile.height * 5 / 100) as i32,
    );
    for ev in open_evs {
        reader.handle(&mut ui, ev);
    }
    assert!(
        reader.menu_open(),
        "menu should open after tapping top band"
    );
    let menu_open_dmg = ui.render();
    log.push(format!(
        "[{}] menu_open damage: {}",
        profile.name,
        format_damage(&menu_open_dmg)
    ));
    save_gray_png(
        &ui.screen().pixels,
        profile.width,
        profile.height,
        ui.screen().stride as usize,
        &out.join(format!("{}reader_menu_open.png", profile.prefix)),
    );

    // Step 4: Simulate tap in center of screen to close reader menu, verify GC16 de-ghosting.
    let close_evs = tap(
        &mut ui,
        (profile.width / 2) as i32,
        (profile.height / 2) as i32,
    );
    for ev in close_evs {
        reader.handle(&mut ui, ev);
    }
    assert!(!reader.menu_open(), "menu should close after center tap");
    let menu_close_dmg = ui.render();
    log.push(format!(
        "[{}] menu_closed damage: {}",
        profile.name,
        format_damage(&menu_close_dmg)
    ));
    assert!(
        menu_close_dmg.iter().any(|d| d.waveform == Waveform::GC16),
        "closing menu must request GC16 de-ghosting waveform, got: {menu_close_dmg:?}"
    );
    save_gray_png(
        &ui.screen().pixels,
        profile.width,
        profile.height,
        ui.screen().stride as usize,
        &out.join(format!("{}reader_menu_closed.png", profile.prefix)),
    );
}

#[test]
fn fb05_reader_bar_and_menu_deghost_simulation() {
    let mut log = Vec::new();
    run_device_simulation(KO2, &mut log);
    run_device_simulation(PW2, &mut log);

    let log_path = evidence_dir().join("sim_waveform.log");
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).expect("create evidence dir");
    }
    let mut f = File::create(&log_path).expect("create sim_waveform.log");
    for line in &log {
        writeln!(f, "{line}").expect("write log line");
        println!("{line}");
    }
}
