// SPDX-License-Identifier: AGPL-3.0-or-later
//! Real `1264 × 1680 @ 300 DPI` rendering, PNG screenshot and centre-point
//! click hit-test verification of the Z-Library and System Update (OTA)
//! screens (QA-20261212-OTA-ZLIB-E2E-SIM).
//!
//! The four user screens are laid out with a real system CJK font, rendered
//! to the canvas, saved as PNG, and then every visible interactive action is
//! checked:
//!
//! 1. it lies inside the 1264 × 1680 panel,
//! 2. two actions never overlap (except a parent wrapping its own child),
//! 3. a tap at its centre hits a node with exactly that `ActionId`.
//!
//! Screenshots go to
//! `docs/tasks/QA-20261212-OTA-ZLIB-E2E-SIM/screenshots/`.

use aristotle_i18n::with_language;
use aristotle_ui::canvas::Canvas;
use aristotle_ui::geom::{Point, Rect, Screen, Size};
use aristotle_ui::screens::ota::{action as ota_action, Ota, OtaUi, Stage};
use aristotle_ui::screens::zlibrary::{
    self, action as zl_action, RowButton, ZLibraryBrowse, ZLibraryEntries, ZLibraryEntryView,
    ZLibraryLoginForm, ZLibraryRow, ZLibraryView,
};
use aristotle_ui::status::StatusLine;
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine, TextStyle};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{ActionId, Hit, NodeId, Tree};
use aristotle_ui::ui::Ui;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const W: u32 = 1264;
const H: u32 = 1680;
const DPI: u16 = 300;

fn panel_size() -> Size {
    Size::new(W as i32, H as i32)
}

fn panel_screen() -> Screen {
    Screen::new(W, H, DPI).expect("valid 1264x1680 @ 300 DPI screen")
}

fn screenshots_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/tasks/QA-20261212-OTA-ZLIB-E2E-SIM/screenshots")
}

/// Loads a real system CJK face as a fallback, so Han glyphs are drawn with
/// their own outlines instead of tofu boxes.
fn load_cjk_fonts() -> Fonts {
    let mut fonts = Fonts::embedded();
    // Songti first: in the current shaper STHeiti Medium.ttc draws the
    // full-width parentheses (U+FF08/U+FF09) as rotated, vertical forms,
    // which corrupts labels such as "墨阅 CF 边缘（Worker）".
    let candidates = [
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    ];
    let mut loaded = false;
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(face) = fonts.add_face(FontData::Shared(Arc::new(bytes))) {
                if let Some(family) = fonts.add_family("SystemCJK", [Some(face), None, None, None])
                {
                    fonts.add_fallback(family);
                    loaded = true;
                    break;
                }
            }
        }
    }
    assert!(
        loaded,
        "no system CJK font found; Chinese text would render as tofu"
    );
    fonts
}

fn text_engine() -> TextEngine {
    let mut engine = TextEngine::new(load_cjk_fonts());
    let style = TextStyle::new(FamilyId(0), 28.0);
    let sample = "中文字体测试 · 墨阅 CF 边缘（Worker）· 自定义线路 · 家庭网关 · \
                  三体 · 刘慈欣 · Dune · Frank Herbert · 深入理解计算机系统 · \
                  软件更新 · 下载更新 · 返回 · 今日剩余额度";
    assert!(
        engine.covers(sample, &style),
        "the CJK fallback does not cover {sample:?}: glyphs would be tofu"
    );
    assert!(
        engine.measure("中", &style) > 0.0,
        "the CJK fallback measured no width"
    );
    engine
}

fn status_line() -> StatusLine<'static> {
    StatusLine {
        clock: "21:38",
        battery: Some(0.86),
        charging: false,
    }
}

fn save_png(c: &Canvas, path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create screenshots directory");
    }
    let mut q = c.clone();
    q.quantize16();
    let file = std::fs::File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), q.width, q.height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&q.packed()))
        .expect("PNG encoding");
}

/// Every visible node that carries an action, in painting order.
fn collect_visible_actions(tree: &Tree) -> Vec<(NodeId, ActionId, Rect)> {
    fn walk(tree: &Tree, id: NodeId, out: &mut Vec<(NodeId, ActionId, Rect)>) {
        let node = tree.node(id);
        if node.hidden {
            return;
        }
        if let Some(action) = node.action {
            let rect = tree.rect(id);
            if rect.w > 0 && rect.h > 0 {
                out.push((id, action, rect));
            }
        }
        for &child in &node.children {
            walk(tree, child, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = tree.root() {
        walk(tree, root, &mut out);
    }
    out
}

fn is_ancestor(tree: &Tree, ancestor: NodeId, target: NodeId) -> bool {
    fn contains(tree: &Tree, current: NodeId, target: NodeId) -> bool {
        for &child in &tree.node(current).children {
            if child == target || contains(tree, child, target) {
                return true;
            }
        }
        false
    }
    contains(tree, ancestor, target)
}

fn centre(rect: Rect) -> Point {
    Point {
        x: rect.x + rect.w / 2,
        y: rect.y + rect.h / 2,
    }
}

/// In-bounds, non-overlapping, and a centre tap that resolves to exactly the
/// node's own action.
fn audit_actions(label: &str, tree: &Tree) -> Vec<(NodeId, ActionId, Rect)> {
    let actions = collect_visible_actions(tree);
    assert!(
        !actions.is_empty(),
        "{label}: expected at least one visible interactive action"
    );
    let size = panel_size();

    for &(id, action, rect) in &actions {
        assert!(
            rect.x >= 0 && rect.y >= 0 && rect.right() <= size.w && rect.bottom() <= size.h,
            "{label}: action {action} (node {id:?}) is out of bounds: {rect:?} in {size:?}"
        );
        let point = centre(rect);
        match tree.hit(point) {
            Hit::Target(hit_id) => {
                let hit_action = tree.node(hit_id).action;
                assert_eq!(
                    hit_action,
                    Some(action),
                    "{label}: centre tap {point:?} of action {action} ({rect:?}) hit node {hit_id:?} with action {hit_action:?}"
                );
            }
            other => panic!(
                "{label}: centre tap {point:?} of action {action} ({rect:?}) returned {other:?}"
            ),
        }
    }

    for i in 0..actions.len() {
        for j in (i + 1)..actions.len() {
            let (id1, action1, rect1) = actions[i];
            let (id2, action2, rect2) = actions[j];
            if is_ancestor(tree, id1, id2) || is_ancestor(tree, id2, id1) {
                continue;
            }
            let overlap_x = rect1.x < rect2.right() && rect2.x < rect1.right();
            let overlap_y = rect1.y < rect2.bottom() && rect2.y < rect1.bottom();
            assert!(
                !(overlap_x && overlap_y),
                "{label}: action {action1} ({rect1:?}) overlaps action {action2} ({rect2:?})"
            );
        }
    }

    actions
}

fn assert_action_present(
    label: &str,
    actions: &[(NodeId, ActionId, Rect)],
    expected: ActionId,
) -> Rect {
    let found: Vec<&(NodeId, ActionId, Rect)> = actions
        .iter()
        .filter(|(_, action, _)| *action == expected)
        .collect();
    assert!(
        !found.is_empty(),
        "{label}: expected action {expected} is not on the screen"
    );
    found[0].2
}

fn assert_png_size(path: &Path) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(bytes.len() > 8, "{} is empty", path.display());
    assert_eq!(&bytes[1..4], b"PNG", "{} is not a PNG", path.display());
    let width = u32::from_be_bytes(bytes[16..20].try_into().expect("IHDR width"));
    let height = u32::from_be_bytes(bytes[20..24].try_into().expect("IHDR height"));
    assert_eq!(
        (width, height),
        (W, H),
        "{} is {width}x{height}, expected {W}x{H}",
        path.display()
    );
}

fn render_and_audit(label: &str, file: &str, tree: Tree) -> (Tree, Vec<(NodeId, ActionId, Rect)>) {
    let mut ui = Ui::with_screen(tree, text_engine(), panel_screen());
    ui.layout();
    ui.render();
    let path = screenshots_dir().join(file);
    save_png(ui.screen(), &path);
    assert_png_size(&path);
    let actions = audit_actions(label, &ui.tree);
    eprintln!(
        "{label}: {} interactive actions audited, screenshot {}",
        actions.len(),
        path.display()
    );
    (ui.tree, actions)
}

#[test]
fn qa_renders_and_click_tests_the_zlibrary_and_ota_screens() {
    with_language("zh", || {
        let screen = panel_screen();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);

        // 1. Z-Library entry selector: the CF Worker edge entry, a user-added
        //    custom entry, and a public mirror, each a full-row tap target.
        {
            let entries = [
                ZLibraryEntryView {
                    name: "墨阅 CF 边缘（Worker）",
                    detail: "me.chen-cn.top · 边缘代理 · online, 38 ms",
                    selected: true,
                },
                ZLibraryEntryView {
                    name: "自定义线路 · 家庭网关",
                    detail: "192.168.1.20:8443 · HTTP · online, 6 ms",
                    selected: false,
                },
                ZLibraryEntryView {
                    name: "Z-Library 中文（1lib.sk）",
                    detail: "zh.1lib.sk · online, 318 ms",
                    selected: false,
                },
            ];
            let view = ZLibraryView::Entries(ZLibraryEntries {
                entries: &entries,
                loading: false,
                message: "",
            });
            let tree = zlibrary::build(&styles, panel_size(), &status_line(), &view);
            let (tree, actions) =
                render_and_audit("zlibrary_entries", "01_zlib_entries_list.png", tree);
            assert!(actions.len() >= 5, "entries screen actions: {actions:?}");
            assert_action_present("zlibrary_entries", &actions, zl_action::BACK);
            assert_action_present("zlibrary_entries", &actions, zl_action::REFRESH_ENTRIES);
            for slot in 0..entries.len() as ActionId {
                assert_action_present("zlibrary_entries", &actions, zl_action::ENTRY_BASE + slot);
            }
            assert_tap_returns("zlibrary_entries", &tree, zl_action::ENTRY_BASE);
        }

        // 2. Z-Library login form: URL switcher, "+ Add" custom entry button,
        //    email/password fields with the visibility toggle, sign-in and the
        //    QR input button, over the on-screen keyboard.
        {
            let mut form = ZLibraryLoginForm::with_email("reader@example.com");
            form.password = "moyue-reader".into();
            form.entry = Some("墨阅 CF 边缘（Worker）".into());
            form.entry_status = Some("online, 38 ms".into());
            form.active_field = aristotle_ui::screens::zlibrary::ZLibraryLoginField::Password;
            form.keyboard.committed = "moyue-reader".into();
            let view = ZLibraryView::Login(&form);
            let tree = zlibrary::build(&styles, panel_size(), &status_line(), &view);
            let (tree, actions) =
                render_and_audit("zlibrary_login", "02_zlib_login_form.png", tree);
            assert!(
                actions.len() >= 40,
                "login screen actions: {}",
                actions.len()
            );
            for action in [
                zl_action::BACK,
                zl_action::TOGGLE_URL_DROPDOWN,
                zl_action::REFRESH_ENTRIES,
                zl_action::OPEN_ADD_URL,
                zl_action::FOCUS_EMAIL,
                zl_action::FOCUS_PASSWORD,
                zl_action::TOGGLE_SHOW_PASSWORD,
                zl_action::LOGIN,
                zl_action::OPEN_LAN_QR,
            ] {
                assert_action_present("zlibrary_login", &actions, action);
            }
            assert_tap_returns("zlibrary_login", &tree, zl_action::LOGIN);
            assert_tap_returns("zlibrary_login", &tree, zl_action::OPEN_ADD_URL);
        }

        // 3. Z-Library search results: Chinese and English titles, authors,
        //    formats, download/open buttons, quota banner and the pager.
        {
            let rows = [
                ZLibraryRow {
                    title: "三体".into(),
                    subtitle: "刘慈欣 · EPUB · 1.4 MB".into(),
                    button: Some(RowButton::Download),
                    cover: None,
                },
                ZLibraryRow {
                    title: "Dune".into(),
                    subtitle: "Frank Herbert · EPUB · 2.2 MB".into(),
                    button: Some(RowButton::Download),
                    cover: None,
                },
                ZLibraryRow {
                    title: "深入理解计算机系统".into(),
                    subtitle: "Randal E. Bryant · PDF · 28.5 MB".into(),
                    button: Some(RowButton::Open),
                    cover: None,
                },
            ];
            let browse = ZLibraryBrowse {
                email: "reader@example.com",
                entry: "墨阅 CF 边缘（Worker）",
                quota: Some((8, 10)),
                query: "三体 Dune",
                search_input: None,
                busy: false,
                message: "",
                total: Some(42),
                rows: &rows,
                page_label: "2 / 5",
                can_prev: true,
                can_next: true,
            };
            let view = ZLibraryView::Browse(browse);
            let tree = zlibrary::build(&styles, panel_size(), &status_line(), &view);
            let (tree, actions) =
                render_and_audit("zlibrary_search", "03_zlib_search_results.png", tree);
            assert!(actions.len() >= 8, "search screen actions: {actions:?}");
            for action in [
                zl_action::BACK,
                zl_action::LOGOUT,
                zl_action::OPEN_SEARCH,
                zl_action::DOWNLOAD,
                zl_action::DOWNLOAD + 1,
                zl_action::OPEN + 2,
                zl_action::PREV_PAGE,
                zl_action::NEXT_PAGE,
            ] {
                assert_action_present("zlibrary_search", &actions, action);
            }
            assert_tap_returns("zlibrary_search", &tree, zl_action::DOWNLOAD);
        }

        // 4. System Update (OTA): installed version, server version and the
        //    action button that starts the download.
        {
            let ota = Ota {
                status: status_line(),
                current_version: "0.3.16".into(),
                remote_version: Some("0.3.17".into()),
                stage: Stage::Available,
                percent: 0,
                downloaded_bytes: 0,
                total_bytes: Some(58_720_256),
                message: None,
            };
            let mut text = text_engine();
            let (tree, _ids) = OtaUi::build_for_size(&mut text, &styles, &ota, panel_size());
            let (tree, actions) =
                render_and_audit("ota_update", "04_settings_ota_update.png", tree);
            assert!(actions.len() >= 3, "OTA screen actions: {actions:?}");
            assert_action_present("ota_update", &actions, ota_action::BACK);
            assert_action_present("ota_update", &actions, ota_action::PRIMARY);
            assert_tap_returns("ota_update", &tree, ota_action::PRIMARY);
        }

        let dir = screenshots_dir();
        for name in [
            "01_zlib_entries_list.png",
            "02_zlib_login_form.png",
            "03_zlib_search_results.png",
            "04_settings_ota_update.png",
        ] {
            assert_png_size(&dir.join(name));
        }
    });
}

/// The centre tap of an action must report that action.
fn assert_tap_returns(label: &str, tree: &Tree, expected: ActionId) {
    let actions = collect_visible_actions(tree);
    let found: Vec<&(NodeId, ActionId, Rect)> = actions
        .iter()
        .filter(|(_, action, _)| *action == expected)
        .collect();
    assert!(
        !found.is_empty(),
        "{label}: expected action {expected} not found in the tree"
    );
    for (_, _, rect) in found {
        let point = centre(*rect);
        match tree.hit(point) {
            Hit::Target(hit_id) => {
                let hit_action = tree.node(hit_id).action;
                assert_eq!(
                    hit_action,
                    Some(expected),
                    "{label}: tap at {point:?} expected action {expected}, got {hit_action:?}"
                );
            }
            other => panic!("{label}: tap at {point:?} expected Target({expected}), got {other:?}"),
        }
    }
}
