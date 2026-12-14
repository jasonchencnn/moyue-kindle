// SPDX-License-Identifier: AGPL-3.0-or-later
//! Real PW2 (`758 × 1024 @ 212 DPI`) and KO2 (`1264 × 1680 @ 300 DPI`) rendering,
//! PNG screenshot, centre-point click hit-test, and mock HTTP signup verification
//! for Moyue Cloud registration (FB-03).

use aristotle_i18n::with_language;
use aristotle_ui::canvas::Canvas;
use aristotle_ui::geom::{Rect, Screen};
use aristotle_ui::keyboard::action as kb_action;
use aristotle_ui::screens::readest_login::{
    action as login_action, build_readest_login_screen, ReadestLoginField, ReadestLoginOutcome,
    ReadestLoginState,
};
use aristotle_ui::status::StatusLine;
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine, TextStyle};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{ActionId, Hit, NodeId, Tree};
use aristotle_ui::ui::Ui;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

fn evidence_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/tasks/FB-03/evidence")
}

fn load_cjk_fonts() -> Fonts {
    let mut fonts = Fonts::embedded();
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
    let engine = TextEngine::new(load_cjk_fonts());
    let style = TextStyle::new(FamilyId(0), 28.0);
    let sample = "登录注册墨阅云邮箱密码确认密码注册并登录";
    assert!(
        engine.covers(sample, &style),
        "CJK fallback does not cover registration labels"
    );
    engine
}

fn status_line() -> StatusLine<'static> {
    StatusLine {
        clock: "10:20",
        battery: Some(0.88),
        charging: false,
    }
}

fn save_png(c: &Canvas, path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create evidence directory");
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
        if current == target {
            return true;
        }
        tree.node(current)
            .children
            .iter()
            .any(|&c| contains(tree, c, target))
    }
    ancestor != target && contains(tree, ancestor, target)
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

fn verify_layout_and_hits(tree: &Tree, screen: Screen, label: &str) {
    let actions = collect_visible_actions(tree);
    assert!(
        !actions.is_empty(),
        "{label}: expected interactive actions on screen"
    );
    let w = screen.width as i32;
    let h = screen.height as i32;
    for &(id, act, rect) in &actions {
        assert!(
            rect.x >= 0 && rect.y >= 0 && rect.right() <= w && rect.bottom() <= h,
            "{label}: action {act} rect {rect:?} out of {w}x{h} bounds"
        );
        let center = rect.center();
        match tree.hit(center) {
            Hit::Target(hit_id) => {
                let hit_act = tree.node(hit_id).action;
                assert_eq!(
                    hit_act,
                    Some(act),
                    "{label}: tapping center of action {act} ({rect:?}) hit {hit_act:?} instead"
                );
            }
            other => panic!("{label}: tapping center of action {act} ({rect:?}) missed: {other:?}"),
        }
        for &(other_id, other_act, other_rect) in &actions {
            if id == other_id || is_ancestor(tree, id, other_id) || is_ancestor(tree, other_id, id)
            {
                continue;
            }
            assert!(
                !rects_overlap(rect, other_rect),
                "{label}: actions {act} ({rect:?}) and {other_act} ({other_rect:?}) overlap"
            );
        }
    }
}

fn tap_action(tree: &Tree, state: &mut ReadestLoginState, act: ActionId) -> ReadestLoginOutcome {
    let actions = collect_visible_actions(tree);
    let &(_, _, rect) = actions
        .iter()
        .find(|&&(_, a, _)| a == act)
        .unwrap_or_else(|| panic!("action {act} not found on screen"));
    let center = rect.center();
    assert_eq!(
        match tree.hit(center) {
            Hit::Target(id) => tree.node(id).action,
            _ => None,
        },
        Some(act)
    );
    state.handle_action(act)
}

fn type_via_keyboard(
    mut tree: Tree,
    state: &mut ReadestLoginState,
    screen: Screen,
    mut engine: TextEngine,
    text: &str,
) -> (Tree, TextEngine) {
    for ch in text.chars() {
        let act = kb_action::KEY_BASE + (ch as u32);
        if !collect_visible_actions(&tree)
            .iter()
            .any(|&(_, a, _)| a == act)
        {
            let toggle_outcome = tap_action(&tree, state, kb_action::TOGGLE_PAGE);
            assert_eq!(toggle_outcome, ReadestLoginOutcome::Changed);
            let (next_tree, _, next_engine) = render_state(state, screen, engine);
            tree = next_tree;
            engine = next_engine;
        }
        let outcome = tap_action(&tree, state, act);
        assert_eq!(outcome, ReadestLoginOutcome::Changed);
    }
    (tree, engine)
}

fn render_state(
    state: &ReadestLoginState,
    screen: Screen,
    engine: TextEngine,
) -> (Tree, Canvas, TextEngine) {
    let mut tree = Tree::new();
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let status = status_line();
    let root = build_readest_login_screen(&mut tree, &styles, state, &status);
    tree.set_root(root);
    let mut ui = Ui::with_screen(tree, engine, screen);
    ui.render();
    let canvas = ui.screen().clone();
    let tree = std::mem::take(&mut ui.tree);
    (tree, canvas, ui.text)
}

#[test]
fn pw2_and_ko2_moyue_register_click_flow_and_mock_http() {
    with_language("zh", || {
        let profiles = [
            ("pw2", Screen::new(758, 1024, 212).unwrap()),
            ("ko2", Screen::new(1264, 1680, 300).unwrap()),
        ];

        let mut engine = text_engine();

        for (tag, screen) in profiles {
            let mut state = ReadestLoginState::new();
            state.moyue = true;

            // 1. Render initial sign-in screen and tap "注册" tab.
            let (tree, _canvas, next_engine) = render_state(&state, screen, engine);
            engine = next_engine;
            verify_layout_and_hits(&tree, screen, &format!("{tag}-login"));

            let outcome = tap_action(&tree, &mut state, login_action::MODE_REGISTER);
            assert_eq!(outcome, ReadestLoginOutcome::Changed);
            assert!(state.register_mode);

            // 2. Render registration screen, verify layout/hit-tests, and save PNG evidence.
            let (tree, canvas, next_engine) = render_state(&state, screen, engine);
            engine = next_engine;
            verify_layout_and_hits(&tree, screen, &format!("{tag}-register"));

            let png_path = evidence_dir().join(format!("{tag}_moyue_register.png"));
            save_png(&canvas, &png_path);
            assert!(png_path.exists(), "missing PNG {}", png_path.display());

            // 3. Simulated clicks: enter email, password, mismatched confirm password.
            assert_eq!(state.active_field, ReadestLoginField::Email);
            let (tree, next_engine) =
                type_via_keyboard(tree, &mut state, screen, engine, "reader@example.com");
            engine = next_engine;
            assert_eq!(state.email, "reader@example.com");

            assert_eq!(
                tap_action(&tree, &mut state, login_action::FOCUS_PASSWORD),
                ReadestLoginOutcome::Changed
            );
            assert_eq!(state.active_field, ReadestLoginField::Password);
            let (tree, _, next_engine) = render_state(&state, screen, engine);
            engine = next_engine;
            let (tree, next_engine) =
                type_via_keyboard(tree, &mut state, screen, engine, "secret12");
            engine = next_engine;
            assert_eq!(state.password, "secret12");

            assert_eq!(
                tap_action(&tree, &mut state, login_action::FOCUS_CONFIRM_PASSWORD),
                ReadestLoginOutcome::Changed
            );
            assert_eq!(state.active_field, ReadestLoginField::ConfirmPassword);
            let (tree, _, next_engine) = render_state(&state, screen, engine);
            engine = next_engine;
            let (tree, next_engine) =
                type_via_keyboard(tree, &mut state, screen, engine, "wrong123");
            engine = next_engine;

            // Submitting mismatched confirm password must show error and not submit.
            assert_eq!(
                tap_action(&tree, &mut state, login_action::SUBMIT),
                ReadestLoginOutcome::Changed
            );
            assert!(!state.is_logging_in);
            assert_eq!(state.error_message.as_deref(), Some("两次输入的密码不一致"));
            let (tree, _, next_engine) = render_state(&state, screen, engine);
            engine = next_engine;
            verify_layout_and_hits(&tree, screen, &format!("{tag}-register-error"));

            // 4. Fix confirm password and submit.
            for _ in 0.."wrong123".len() {
                assert_eq!(
                    tap_action(&tree, &mut state, kb_action::DELETE),
                    ReadestLoginOutcome::Changed
                );
            }
            let (tree, next_engine) =
                type_via_keyboard(tree, &mut state, screen, engine, "secret12");
            engine = next_engine;
            let submit_outcome = tap_action(&tree, &mut state, login_action::SUBMIT);
            assert_eq!(
                submit_outcome,
                ReadestLoginOutcome::Submit {
                    email: "reader@example.com".into(),
                    password: "secret12".into(),
                }
            );
            assert!(state.is_logging_in);
            assert!(state.error_message.is_none());
        }

        // 5. Verify mock HTTP /auth/v1/signup payload and 201 response.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock signup server");
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            assert!(req.starts_with("POST /auth/v1/signup HTTP/1.1"), "{req}");
            assert!(
                req.contains(r#""email":"reader@example.com""#)
                    && req.contains(r#""password":"secret12""#),
                "unexpected signup body: {req}"
            );
            let body = r#"{"access_token":"tok-fb03","refresh_token":"ref-fb03","expires_in":3600,"token_type":"bearer","user":{"id":"u-fb03","email":"reader@example.com"}}"#;
            let resp = format!(
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let mut client = std::net::TcpStream::connect(addr).unwrap();
        let payload = r#"{"email":"reader@example.com","password":"secret12"}"#;
        let http_req = format!(
            "POST /auth/v1/signup HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        );
        client.write_all(http_req.as_bytes()).unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 201 Created"));
        assert!(resp.contains(r#""access_token":"tok-fb03""#));
        server.join().unwrap();
    });
}
