// SPDX-License-Identifier: AGPL-3.0-or-later
//! FB-04 QA simulation: dictionary popup display, dictionary switching via
//! simulated touch clicks, IPA phonetic glyph coverage, layout bounds checks,
//! and real PNG screenshot capture for both PW2 (758x1024@212dpi) and KO2
//! (1264x1680@300dpi).

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aristotle_ui::canvas::{Canvas, Painter};
use aristotle_ui::geom::{pt, Density, Insets, Point, Rect, Screen, MIN_TARGET};
use aristotle_ui::icons::Icon;
use aristotle_ui::input::{Phase, TouchEvent};
use aristotle_ui::screens::sheet::{self, Button as SheetButton};
use aristotle_ui::text::{Align, FamilyId, FontData, Fonts, Paragraph, TextEngine, TextStyle};
use aristotle_ui::theme::{margin, Styles, INK};
use aristotle_ui::tree::{pages, ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};
use aristotle_ui::ui::{Ui, UiEvent};

const ACT_PREV_DICT: ActionId = 1098;
const ACT_NEXT_DICT: ActionId = 1099;
const ACT_CANCEL: ActionId = 1008;
const ACT_HIGHLIGHT: ActionId = 1003;

#[derive(Clone, Debug)]
struct DictEntrySim {
    dict_name: &'static str,
    headword: &'static str,
    phonetic: &'static str,
    definition: &'static str,
}

const TEST_DICTS: [DictEntrySim; 2] = [
    DictEntrySim {
        dict_name: "牛津高阶英汉双解",
        headword: "phonetics",
        phonetic: "/ˈfəʊnətɪks/  [θɪŋk]  /ˈeksəmpəl/  [ˈrɪðəm]",
        definition: "n. 语音学；发音系统。IPA 符号校验：ˈ ˌ ː ə ɪ ʊ ɔ ɑ æ ŋ θ ð ʃ ʒ。The study and classification of speech sounds.",
    },
    DictEntrySim {
        dict_name: "柯林斯高阶词典",
        headword: "phonetics",
        phonetic: "/fəˈnetɪks/  [ˈθɪŋkɪŋ]  /ɪɡˈzɑːmpəl/  [ˈrɪðəm]",
        definition: "N-UNCOUNT 语音学（研究人类语言发音与听觉特征的学科）。例句：She studied phonetics /ˈfəʊnətɪks/ at university.",
    },
];

fn evidence_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/tasks/FB-04/evidence")
}

fn load_ipa_and_cjk_fonts() -> Fonts {
    let mut fonts = Fonts::embedded();

    // 1. Prefer bundled DejaVuSans-Symbols.ttf if available (same as Kindle device).
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("ARISTOTLE_RENDER_DATA") {
        candidates.push(PathBuf::from(dir).join("fonts/DejaVuSans-Symbols.ttf"));
    }
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(
            PathBuf::from(home)
                .join(".cache/aristotle/render/device/data/fonts/DejaVuSans-Symbols.ttf"),
        );
    }
    // 2. Host IPA + CJK fallbacks (macOS / Linux).
    for p in [
        "/System/Library/Fonts/LucidaGrande.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/Library/Fonts/Arial Unicode.ttf",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ] {
        candidates.push(PathBuf::from(p));
    }

    let mut loaded = 0usize;
    for path in candidates {
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(face) = fonts.add_face(FontData::Shared(Arc::new(bytes))) {
                let name = format!("FB04-Fallback-{loaded}");
                if let Some(family) = fonts.add_family(&name, [Some(face), None, None, None]) {
                    fonts.add_fallback(family);
                    loaded += 1;
                }
            }
        }
    }
    fonts
}

fn save_gray_png(data: &[u8], w: u32, h: u32, path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create evidence dir");
    }
    let file = File::create(path).expect("create png");
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, w, h);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header().expect("png header");
    png_writer.write_image_data(data).expect("png data");
}

struct BuiltDictPopup {
    root: NodeId,
    sheet: NodeId,
    prev_btn: NodeId,
    next_btn: NodeId,
    banner_node: NodeId,
    ipa_node: NodeId,
    def_node: NodeId,
    body_node: NodeId,
    action_bar_node: NodeId,
    banner_text: String,
}

fn build_dict_popup(
    t: &mut Tree,
    st: &Styles,
    dicts: &[DictEntrySim],
    active: usize,
    screen_w: i32,
    popup_h: i32,
) -> BuiltDictPopup {
    let entry = &dicts[active];
    let m = margin();
    let banner_text = format!(
        "当前词典：{} ({}/{})",
        entry.dict_name,
        active + 1,
        dicts.len()
    );

    // Row 1: Headword title (read-only when dict_nav is used, natural height)
    let mut title = Paragraph::plain(entry.headword, st.title(), Align::Left);
    title.style.max_lines = Some(1);
    let title = t.text(title);
    let title = t.add(Node::column(0).flex(1), [title]);
    let head = t.add(Node::row(10), [title]);

    // Row 2: Dedicated dictionary banner + prev/next switcher buttons
    let make_arrow = |t: &mut Tree, icon: Icon, id: ActionId| {
        let node = t.icon(icon, 30, INK);
        let center = t.align(0.5, 0.5, node);
        let button = Node::new(Kind::Fixed {
            w: Some(MIN_TARGET),
            h: Some(MIN_TARGET),
        })
        .border(2, INK, 12)
        .action(id)
        .feedback(Feedback::Invert);
        t.add(button, [center])
    };
    let prev_btn = make_arrow(t, Icon::ChevronLeft, ACT_PREV_DICT);
    let next_btn = make_arrow(t, Icon::ChevronRight, ACT_NEXT_DICT);
    let mut name_p = Paragraph::plain(banner_text.clone(), st.ui_bold(), Align::Center);
    name_p.style.max_lines = Some(1);
    let banner_node = t.text(name_p);
    let name_col = t.add(Node::column(0).flex(1).cross(Cross::Center), [banner_node]);
    let dict_bar = t.add(Node::row(10), [prev_btn, name_col, next_btn]);
    let dict_bar = t.fixed(None, Some(MIN_TARGET), Some(dict_bar));

    // Row 3: Phonetic + definition body (paged & clipped inside flex(1) container)
    let body_style = TextStyle::new(st.family, pt(9.0))
        .at_density(st.density)
        .line_height(1.32);
    let ipa_p = Paragraph::plain(entry.phonetic, body_style.clone(), Align::Left);
    let def_p = Paragraph::plain(entry.definition, body_style, Align::Left);
    let ipa_node = t.text(ipa_p);
    let def_node = t.text(def_p);
    let body_node = t.add(pages(8), [ipa_node, def_node]);
    let body = t.add(Node::column(0).flex(1), [body_node]);

    // Row 4: Footer buttons
    let buttons = vec![
        SheetButton {
            label: "高亮".into(),
            action: ACT_HIGHLIGHT,
            width: 140,
        },
        SheetButton {
            label: "关闭".into(),
            action: ACT_CANCEL,
            width: 140,
        },
    ];
    let available = sheet::available_width(st, screen_w);
    let foot = sheet::buttons(t, st, &buttons, available);
    let action_bar_node = foot;

    let content = t.add(
        Node::column(10).cross(Cross::Stretch),
        [head, dict_bar, body, foot],
    );
    let content = t.pad(Insets::new(12, m, 12, m), content);
    let content = t.add(Node::column(0).flex(1), [content]);
    let rule = t.rule(3, INK);
    let sheet = t.add(Node::column(0).bg(255), [rule, content]);
    let sheet = t.fixed_pixels(None, Some(popup_h), Some(sheet));
    let fill = t.spacer(1);
    let root = t.add(Node::column(0), [fill, sheet]);

    BuiltDictPopup {
        root,
        sheet,
        prev_btn,
        next_btn,
        banner_node,
        ipa_node,
        def_node,
        body_node,
        action_bar_node,
        banner_text,
    }
}

fn simulate_tap(ui: &mut Ui, pt: Point, t_ms: u64) -> Vec<UiEvent> {
    let mut events = Vec::new();
    events.extend(ui.handle_touch(TouchEvent {
        id: 1,
        phase: Phase::Down,
        x: pt.x,
        y: pt.y,
        time_us: t_ms * 1000,
    }));
    events.extend(ui.handle_touch(TouchEvent {
        id: 1,
        phase: Phase::Up,
        x: pt.x,
        y: pt.y,
        time_us: (t_ms + 40) * 1000,
    }));
    events
}

fn run_device_scenario(
    device_name: &str,
    w: u32,
    h: u32,
    dpi: u16,
    before_png: &str,
    after_png: &str,
    logs: &mut Vec<String>,
) {
    let density = Density::new(dpi).expect("valid dpi");
    let screen = Screen::new(w, h, dpi).expect("valid screen");
    let fonts = load_ipa_and_cjk_fonts();
    let mut ui = Ui::with_screen(Tree::new(), TextEngine::new(fonts), screen);
    let st = Styles::new(FamilyId(0)).with_density(density);

    // AC-2: Verify IPA glyph coverage with fallback chain.
    let body_style = TextStyle::new(st.family, pt(9.0)).at_density(density);
    let ipa_sample = "/ˈeksəmpəl/ [ˈrɪðəm] /ˈfəʊnətɪks/ [θɪŋk] ˈ ˌ ː ə ɪ ʊ ɔ ɑ æ ŋ θ ð ʃ ʒ";
    let covered = ui.text.covers(ipa_sample, &body_style);
    logs.push(format!(
        "[{device_name} {w}x{h}@{dpi}dpi] IPA glyph coverage check: covered={covered} sample=\"{ipa_sample}\""
    ));
    assert!(
        covered,
        "[{device_name}] IPA symbols must be covered by primary/fallback fonts without tofu"
    );

    // Match real device popup height: overlay::POPUP_H (700 ref px at 300dpi),
    // capped under half the screen height so the selected word remains visible.
    let popup_h = density.px(700).min((h as i32 * 49) / 100);
    let mut active = 0usize;

    // 1. Initial lookup popup (Dictionary 1/2)
    let built_before = build_dict_popup(&mut ui.tree, &st, &TEST_DICTS, active, w as i32, popup_h);
    ui.tree.set_root(built_before.root);
    ui.tree
        .layout(Rect::new(0, 0, w as i32, h as i32), &mut ui.text);

    let sheet_rect = ui.tree.rect(built_before.sheet);
    let prev_rect = ui.tree.rect(built_before.prev_btn);
    let next_rect = ui.tree.rect(built_before.next_btn);
    let banner_rect = ui.tree.rect(built_before.banner_node);
    let body_rect = ui.tree.rect(built_before.body_node);
    let action_bar_rect = ui.tree.rect(built_before.action_bar_node);
    let min_gap = density.px(8).max(4);

    // Geometry assertions: inside screen, non-overlapping
    assert!(sheet_rect.x >= 0 && sheet_rect.y >= 0);
    assert!(sheet_rect.x + sheet_rect.w <= w as i32);
    assert!(sheet_rect.y + sheet_rect.h <= h as i32);
    assert!(prev_rect.w > 0 && prev_rect.h > 0);
    assert!(next_rect.w > 0 && next_rect.h > 0);
    assert!(
        prev_rect.x + prev_rect.w <= banner_rect.x,
        "[{device_name}] prev_btn overlaps banner: prev={prev_rect:?} banner={banner_rect:?}"
    );
    assert!(
        banner_rect.x + banner_rect.w <= next_rect.x,
        "[{device_name}] banner overlaps next_btn: banner={banner_rect:?} next={next_rect:?}"
    );
    assert!(
        body_rect.y + body_rect.h + min_gap <= action_bar_rect.y,
        "[{device_name}] BEFORE switch: body overlaps action bar: body_bottom={} + gap={} > action_top={}",
        body_rect.y + body_rect.h,
        min_gap,
        action_bar_rect.y
    );

    let mut canvas_before = Canvas::new(w, h);
    let full_rect = Rect::new(0, 0, w as i32, h as i32);
    {
        let mut painter = Painter::new(&mut canvas_before, full_rect);
        ui.tree.paint(&mut painter, &mut ui.text);
    }
    let pixels_before = canvas_before.pixels.clone();
    let before_path = evidence_dir().join(before_png);
    save_gray_png(&pixels_before, w, h, &before_path);
    logs.push(format!(
        "[{device_name}] BEFORE switch: banner=\"{}\" phonetic=\"{}\" next_btn={next_rect:?} saved={}",
        built_before.banner_text,
        TEST_DICTS[active].phonetic,
        before_path.display()
    ));

    // 2. Simulate user click on NEXT_DICT button center
    let click_pt = Point {
        x: next_rect.x + next_rect.w / 2,
        y: next_rect.y + next_rect.h / 2,
    };
    let events = simulate_tap(&mut ui, click_pt, 1000);
    logs.push(format!(
        "[{device_name}] Simulated click at ({}, {}) -> events={events:?}",
        click_pt.x, click_pt.y
    ));
    assert!(
        events.iter().any(|e| matches!(
            e,
            UiEvent::Action {
                id: ACT_NEXT_DICT,
                ..
            }
        )),
        "[{device_name}] clicking NEXT_DICT must emit Action({ACT_NEXT_DICT}), got {events:?}"
    );

    // 3. Switch to Dictionary 2/2 and re-render
    active = (active + 1) % TEST_DICTS.len();
    assert_eq!(active, 1);
    ui.tree = Tree::new();
    let built_after = build_dict_popup(&mut ui.tree, &st, &TEST_DICTS, active, w as i32, popup_h);
    ui.tree.set_root(built_after.root);
    ui.tree
        .layout(Rect::new(0, 0, w as i32, h as i32), &mut ui.text);

    assert_eq!(built_after.banner_text, "当前词典：柯林斯高阶词典 (2/2)");
    let after_prev = ui.tree.rect(built_after.prev_btn);
    let after_next = ui.tree.rect(built_after.next_btn);
    let after_banner = ui.tree.rect(built_after.banner_node);
    let after_body = ui.tree.rect(built_after.body_node);
    let after_action_bar = ui.tree.rect(built_after.action_bar_node);
    assert!(after_prev.x + after_prev.w <= after_banner.x);
    assert!(after_banner.x + after_banner.w <= after_next.x);
    assert!(
        after_body.y + after_body.h + min_gap <= after_action_bar.y,
        "[{device_name}] AFTER switch: body overlaps action bar: body_bottom={} + gap={} > action_top={}",
        after_body.y + after_body.h,
        min_gap,
        after_action_bar.y
    );

    let mut canvas_after = Canvas::new(w, h);
    {
        let mut painter = Painter::new(&mut canvas_after, full_rect);
        ui.tree.paint(&mut painter, &mut ui.text);
    }
    let pixels_after = canvas_after.pixels.clone();
    let after_path = evidence_dir().join(after_png);
    save_gray_png(&pixels_after, w, h, &after_path);

    // Assert BOTH phonetic line and definition body text are rendered on page 1
    // (non-white ink pixels in the definition region below the phonetic line).
    let after_ipa = ui.tree.rect(built_after.ipa_node);
    let after_def = ui.tree.rect(built_after.def_node);
    assert!(
        after_def.h > 0 && after_def.y >= after_ipa.y + after_ipa.h,
        "[{device_name}] AFTER switch: definition node must be laid out below phonetic on page 1: ipa={after_ipa:?} def={after_def:?} body={after_body:?}"
    );
    let def_y0 = after_def.y.max(after_body.y).max(0) as u32;
    let def_y1 = (after_def.y + after_def.h)
        .min(after_body.y + after_body.h)
        .min(h as i32)
        .max(0) as u32;
    let def_x0 = after_body.x.max(0) as u32;
    let def_x1 = (after_body.x + after_body.w).min(w as i32).max(0) as u32;
    let mut def_ink_pixels = 0usize;
    for y in def_y0..def_y1 {
        let row = &pixels_after[(y * w) as usize..((y + 1) * w) as usize];
        def_ink_pixels += row[def_x0 as usize..def_x1 as usize]
            .iter()
            .filter(|&&px| px < 240)
            .count();
    }
    assert!(
        def_ink_pixels > 100,
        "[{device_name}] AFTER switch: definition text region must contain rendered ink (not blank!), got def_ink_pixels={def_ink_pixels} in rect ({def_x0},{def_y0})..({def_x1},{def_y1})"
    );

    let diff_pixels = pixels_before
        .iter()
        .zip(pixels_after.iter())
        .filter(|(a, b)| a != b)
        .count();
    logs.push(format!(
        "[{device_name}] AFTER switch: banner=\"{}\" phonetic=\"{}\" def_ink_pixels={def_ink_pixels} diff_pixels={diff_pixels} saved={}",
        built_after.banner_text,
        TEST_DICTS[active].phonetic,
        after_path.display()
    ));
    assert!(
        diff_pixels > 500,
        "[{device_name}] switching dictionary must visually update popup (diff_pixels={diff_pixels})"
    );
}

#[test]
fn fb04_dict_popup_switch_and_ipa_render_pw2_and_ko2() {
    let mut logs = Vec::new();
    run_device_scenario(
        "KO2",
        1264,
        1680,
        300,
        "dict_before_switch.png",
        "dict_after_switch.png",
        &mut logs,
    );
    run_device_scenario(
        "PW2",
        758,
        1024,
        212,
        "pw2_dict_before_switch.png",
        "pw2_dict_after_switch.png",
        &mut logs,
    );

    let log_path = evidence_dir().join("sim.log");
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).expect("create evidence dir");
    }
    fs::write(&log_path, logs.join("\n") + "\n").expect("write sim.log");
}

#[test]
fn fb04_long_definition_never_overlaps_action_bar_across_devices() {
    let long_dicts = [DictEntrySim {
        dict_name: "牛津高阶英汉双解",
        headword: "phonetics",
        phonetic: "/ˈfəʊnətɪks/  [θɪŋk]  /ˈeksəmpəl/",
        definition: "n. 语音学；发音系统。第一行释义用于测试长文本在低分屏上不会溢出。第二行释义继续延伸以触发多行换行。第三行释义包含例句：She studied phonetics /ˈfəʊnətɪks/ at university. 第四行释义验证底部按钮区完全独立无遮挡。第五行释义确保 Pages 严格裁剪超出视口的文本。第六行释义继续填充。",
    }];

    for (name, w, h, dpi) in [
        ("KO2", 1264u32, 1680u32, 300u16),
        ("PW2", 758, 1024, 212),
        ("basic3", 600, 800, 167),
    ] {
        let density = Density::new(dpi).expect("valid dpi");
        let screen = Screen::new(w, h, dpi).expect("valid screen");
        let fonts = load_ipa_and_cjk_fonts();
        let mut ui = Ui::with_screen(Tree::new(), TextEngine::new(fonts), screen);
        let st = Styles::new(FamilyId(0)).with_density(density);
        let popup_h = density.px(700).min((h as i32 * 49) / 100);
        let built = build_dict_popup(&mut ui.tree, &st, &long_dicts, 0, w as i32, popup_h);
        ui.tree.set_root(built.root);
        ui.tree
            .layout(Rect::new(0, 0, w as i32, h as i32), &mut ui.text);

        let body_rect = ui.tree.rect(built.body_node);
        let action_rect = ui.tree.rect(built.action_bar_node);
        let min_gap = density.px(8).max(4);
        assert!(
            body_rect.y + body_rect.h + min_gap <= action_rect.y,
            "[{name}] long definition body overlaps action bar: body_bottom={} + gap={} > action_top={}",
            body_rect.y + body_rect.h,
            min_gap,
            action_rect.y
        );

        let mut canvas = Canvas::new(w, h);
        let full_rect = Rect::new(0, 0, w as i32, h as i32);
        {
            let mut painter = Painter::new(&mut canvas, full_rect);
            ui.tree.paint(&mut painter, &mut ui.text);
        }
        // Verify the vertical gap band between body_rect.bottom() and action_rect.top()
        // contains no painted ink (all pixels == 255), proving strict clipping.
        let y_start = (body_rect.y + body_rect.h).max(0) as u32;
        let y_end = action_rect.y.min(h as i32).max(0) as u32;
        for y in y_start..y_end {
            let row = &canvas.pixels[(y * w) as usize..((y + 1) * w) as usize];
            assert!(
                row.iter().all(|&px| px == 255),
                "[{name}] ink leaked into gap row y={y} between body_bottom={y_start} and action_top={y_end}"
            );
        }
    }
}
