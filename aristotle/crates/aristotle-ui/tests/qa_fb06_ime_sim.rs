// SPDX-License-Identifier: AGPL-3.0-or-later
//! FB-06 QA simulation: Shuangpin (Xiaohe/Ziranma) + predictive association +
//! partial key-press refresh (zero full-screen flash) on PW2 and KO2 panels.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aristotle_ui::canvas::Canvas;
use aristotle_ui::geom::{Insets, Point, Rect, Screen};
use aristotle_ui::input::{Phase, TouchEvent};
use aristotle_ui::keyboard::{
    action, build_input_box, build_keyboard, handle_action, KeyboardState, PinyinScheme,
};
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{ActionId, Node, NodeId, Refresh, Tree};
use aristotle_ui::ui::{Damage, Ui, UiEvent};
use aristotle_ui::waveform::Waveform;

const PW2_W: u32 = 758;
const PW2_H: u32 = 1024;
const PW2_DPI: u16 = 212;

const KO2_W: u32 = 1264;
const KO2_H: u32 = 1680;
const KO2_DPI: u16 = 300;

fn task_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/tasks/FB-06")
}

fn evidence_dir() -> PathBuf {
    task_dir().join("evidence")
}

fn load_cjk_fonts() -> Fonts {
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
    fonts
}

fn save_canvas_png(canvas: &Canvas, path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create evidence dir");
    }
    let file = File::create(path).expect("create png");
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, canvas.width, canvas.height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header().expect("png header");
    png_writer
        .write_image_data(&canvas.pixels)
        .expect("png data");
}

fn build_ime_tree(styles: &Styles, state: &KeyboardState) -> Tree {
    let mut t = Tree::new();
    let input_box = build_input_box(
        &mut t,
        styles,
        &state.committed,
        &state.pinyin,
        "搜索书名 / 作者",
    );
    let input_pad = t.pad(
        Insets::new(
            styles.density.px(48),
            styles.density.px(24),
            styles.density.px(24),
            styles.density.px(24),
        ),
        input_box,
    );
    let spacer = t.spacer(1);
    let kb = build_keyboard(&mut t, styles, state, "搜索");
    let root = t.add(Node::column(0).bg(255), [input_pad, spacer, kb]);
    t.set_root(root);
    t
}

fn find_action_center(ui: &Ui, target: ActionId) -> Point {
    for i in 0..ui.tree.len() {
        let id = NodeId(i as u32);
        if ui.tree.node(id).action == Some(target) {
            let r = ui.tree.rect(id);
            return Point {
                x: r.x + r.w / 2,
                y: r.y + r.h / 2,
            };
        }
    }
    panic!("action {target} not found in UI tree");
}

fn format_damage(list: &[Damage], screen: Rect) -> String {
    if list.is_empty() {
        return "[] (no refresh)".to_string();
    }
    let screen_area = screen.area().max(1) as f64;
    let parts: Vec<String> = list
        .iter()
        .map(|d| {
            let pct = (d.rect.area() as f64 / screen_area) * 100.0;
            format!(
                "Rect({},{},{}x{})/{:?}({:.1}%)",
                d.rect.x, d.rect.y, d.rect.w, d.rect.h, d.waveform, pct
            )
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

fn assert_partial_no_flash(
    label: &str,
    down_dmg: &[Damage],
    up_dmg: &[Damage],
    minimal_dmg: &[Damage],
    screen: Rect,
) {
    assert!(
        down_dmg.is_empty(),
        "[{label}] touch-down should NOT trigger a flash/refresh, got: {down_dmg:?}"
    );
    for d in up_dmg {
        assert!(
            !d.waveform.is_flashing(),
            "[{label}] flashing waveform {:?} is forbidden on key press",
            d.waveform
        );
        assert_ne!(
            d.waveform,
            Waveform::GC16,
            "[{label}] GC16 full flash is forbidden on key press"
        );
        assert_ne!(
            d.rect, screen,
            "[{label}] dirty rect must not equal full screen {screen:?}"
        );
    }
    let minimal_area: i64 = minimal_dmg.iter().map(|d| d.rect.area()).sum();
    let ratio = minimal_area as f64 / screen.area().max(1) as f64;
    assert!(
        ratio < 0.60,
        "[{label}] minimal dirty area ratio {:.1}% is too large (minimal={minimal_dmg:?}, screen={screen:?})",
        ratio * 100.0
    );
}

struct ImeHarness {
    ui: Ui,
    styles: Styles,
    state: KeyboardState,
    time_us: u64,
    log: String,
    panel_name: &'static str,
}

impl ImeHarness {
    fn new(panel_name: &'static str, w: u32, h: u32, dpi: u16) -> Self {
        let profile = Screen::new(w, h, dpi).expect("valid screen");
        let styles = Styles::new(FamilyId(0)).with_density(profile.density);
        let state = KeyboardState::new();
        let tree = build_ime_tree(&styles, &state);
        let text = TextEngine::new(load_cjk_fonts());
        let mut ui = Ui::with_screen(tree, text, profile);
        let init_dmg = ui.render();

        let mut log = String::new();
        let _ = writeln!(
            log,
            "=== Panel: {panel_name} ({w}x{h} @ {dpi} DPI) ===\ninit render: {}",
            format_damage(&init_dmg, ui.bounds())
        );

        Self {
            ui,
            styles,
            state,
            time_us: 1_000_000,
            log,
            panel_name,
        }
    }

    fn tap_action(&mut self, step_label: &str, target: ActionId) -> (Vec<Damage>, Vec<Damage>) {
        let pt = find_action_center(&self.ui, target);
        self.time_us += 100_000;
        let _ = self.ui.handle_touch(TouchEvent {
            id: 0,
            phase: Phase::Down,
            x: pt.x,
            y: pt.y,
            time_us: self.time_us,
        });
        let down_dmg = self.ui.render();

        self.time_us += 60_000;
        let events = self.ui.handle_touch(TouchEvent {
            id: 0,
            phase: Phase::Up,
            x: pt.x,
            y: pt.y,
            time_us: self.time_us,
        });
        let fired = events
            .iter()
            .find_map(|ev| match *ev {
                UiEvent::Action { id, .. } => Some(id),
                _ => None,
            })
            .unwrap_or_else(|| {
                panic!(
                    "[{}] tap at {:?} did not fire action {target}",
                    self.panel_name, pt
                )
            });
        assert_eq!(fired, target);
        assert!(
            handle_action(&mut self.state, fired),
            "handle_action returned false for {fired}"
        );

        let new_tree = build_ime_tree(&self.styles, &self.state);
        self.ui.set_tree_with(new_tree, Refresh::Auto);
        let up_dmg = self.ui.render();
        let minimal_dmg = self.ui.minimal_damage().to_vec();

        let screen = self.ui.bounds();
        let _ = writeln!(
            self.log,
            "[{step_label}] action={target} at=({},{}) committed={:?} pinyin={:?} scheme={:?} assoc={} | down={} | up={} | minimal={}",
            pt.x,
            pt.y,
            self.state.committed,
            self.state.pinyin,
            self.state.scheme,
            self.state.is_showing_associations(),
            format_damage(&down_dmg, screen),
            format_damage(&up_dmg, screen),
            format_damage(&minimal_dmg, screen),
        );

        assert_partial_no_flash(step_label, &down_dmg, &up_dmg, &minimal_dmg, screen);
        (down_dmg, up_dmg)
    }

    fn save_shot(&self, filename: &str) {
        save_canvas_png(self.ui.screen(), &evidence_dir().join(filename));
    }
}

#[test]
fn fb06_shuangpin_association_and_partial_refresh_sim() {
    let mut full_log = String::new();

    // 1. PW2 simulation (758x1024 @ 212 DPI)
    let mut pw2 = ImeHarness::new("PW2", PW2_W, PW2_H, PW2_DPI);

    // Switch to Xiaohe Shuangpin
    pw2.tap_action("PW2: switch to Xiaohe", action::SCHEME_XIAOHE);
    assert_eq!(pw2.state.scheme, PinyinScheme::Xiaohe);

    // Type 'u' 'l' -> Xiaohe "shuang"
    pw2.tap_action("PW2: key 'u'", action::KEY_BASE + 'u' as ActionId);
    pw2.tap_action("PW2: key 'l'", action::KEY_BASE + 'l' as ActionId);
    assert_eq!(pw2.state.pinyin, "ul");
    assert!(
        pw2.state.all_candidates.contains(&'双'),
        "Xiaohe 'ul' must produce '双'"
    );
    pw2.save_shot("ime_shuangpin_pw2.png");

    // Pick '双'
    let shuang_idx = pw2
        .state
        .current_candidates()
        .iter()
        .position(|&c| c == '双')
        .expect("'双' should be on first candidate page");
    pw2.tap_action(
        "PW2: pick candidate '双'",
        action::CAND_BASE + shuang_idx as ActionId,
    );
    assert_eq!(pw2.state.committed, "双");
    assert!(
        pw2.state.is_showing_associations(),
        "Predictive associations must appear after committing '双'"
    );
    assert!(
        pw2.state.associations.iter().any(|s| s == "拼"),
        "Expected '拼' in associations after '双', got {:?}",
        pw2.state.associations
    );
    pw2.save_shot("ime_association_pw2.png");

    // Click association '拼' to commit "双拼" without typing pinyin
    let pin_idx = pw2
        .state
        .current_candidate_labels()
        .iter()
        .position(|s| s == "拼")
        .expect("'拼' should be on first association page");
    pw2.tap_action(
        "PW2: pick association '拼'",
        action::CAND_BASE + pin_idx as ActionId,
    );
    assert_eq!(pw2.state.committed, "双拼");

    // Typing a new letter switches back from association to pinyin candidates
    pw2.tap_action(
        "PW2: key 'v' (return to pinyin)",
        action::KEY_BASE + 'v' as ActionId,
    );
    assert!(!pw2.state.is_showing_associations());
    pw2.tap_action("PW2: key 's' (zhong)", action::KEY_BASE + 's' as ActionId);
    assert!(pw2.state.all_candidates.contains(&'中'));

    // Also verify Ziranma Shuangpin switch
    pw2.tap_action("PW2: switch to Ziranma", action::SCHEME_ZIRANMA);
    assert_eq!(pw2.state.scheme, PinyinScheme::Ziranma);
    pw2.tap_action("PW2: delete 's'", action::DELETE);
    pw2.tap_action("PW2: delete 'v'", action::DELETE);
    pw2.tap_action("PW2: Ziranma key 'u'", action::KEY_BASE + 'u' as ActionId);
    pw2.tap_action("PW2: Ziranma key 'd'", action::KEY_BASE + 'd' as ActionId);
    assert!(
        pw2.state.all_candidates.contains(&'双'),
        "Ziranma 'ud' must produce '双'"
    );

    full_log.push_str(&pw2.log);
    full_log.push('\n');

    // 2. KO2 simulation (1264x1680 @ 300 DPI)
    let mut ko2 = ImeHarness::new("KO2", KO2_W, KO2_H, KO2_DPI);
    ko2.tap_action("KO2: switch to Xiaohe", action::SCHEME_XIAOHE);
    ko2.tap_action("KO2: key 'v'", action::KEY_BASE + 'v' as ActionId);
    ko2.tap_action("KO2: key 's'", action::KEY_BASE + 's' as ActionId);
    assert!(
        ko2.state.all_candidates.contains(&'中'),
        "Xiaohe 'vs' must produce '中'"
    );
    ko2.save_shot("ime_shuangpin_ko2.png");

    let zhong_idx = ko2
        .state
        .current_candidates()
        .iter()
        .position(|&c| c == '中')
        .expect("'中' should be on first candidate page");
    ko2.tap_action(
        "KO2: pick candidate '中'",
        action::CAND_BASE + zhong_idx as ActionId,
    );
    assert_eq!(ko2.state.committed, "中");
    assert!(ko2.state.is_showing_associations());
    let guo_idx = ko2
        .state
        .current_candidate_labels()
        .iter()
        .position(|s| s == "国")
        .expect("'国' should be on first association page");
    ko2.tap_action(
        "KO2: pick association '国'",
        action::CAND_BASE + guo_idx as ActionId,
    );
    assert_eq!(ko2.state.committed, "中国");

    full_log.push_str(&ko2.log);

    // Write refresh log to docs/tasks/FB-06/test.log
    fs::create_dir_all(task_dir()).expect("create task dir");
    fs::write(task_dir().join("test.log"), &full_log).expect("write test.log");
}
