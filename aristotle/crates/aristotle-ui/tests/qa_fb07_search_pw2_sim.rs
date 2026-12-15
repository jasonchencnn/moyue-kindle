// SPDX-License-Identifier: AGPL-3.0-or-later
//! FB-07 simulation, hit-test, layout audit, and PNG screenshot suite across
//! basic3 (600x800@167), pw2 (758x1024@212), pw4 (1072x1448@300),
//! ko2 (1264x1680@300), and scribe (1860x2480@300).

use aristotle_i18n::with_language;
use aristotle_ui::canvas::Canvas;
use aristotle_ui::geom::{min_target, Rect, Screen, Size};
use aristotle_ui::keyboard::{action as kb_action, InputMode, KeyboardState};
use aristotle_ui::screens::booksource_shelf::{
    self, action as bs_action, BookSourceTextInput, Row as BsRow, RowAction as BsRowAction,
    Shelf as BsShelf,
};
use aristotle_ui::screens::library::{Book, ChannelVisibility};
use aristotle_ui::screens::search::{
    action as search_action, alpha_bucket_index, build_search_screen_with_options, SearchIndex,
    SearchOutcome, SearchScreenOptions,
};
use aristotle_ui::screens::zlibrary::{
    self, action as zl_action, RowButton, ZLibraryBrowse, ZLibraryRow, ZLibrarySearchInput,
    ZLibraryView,
};
use aristotle_ui::status::StatusLine;
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine, TextStyle};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{ActionId, Hit, Kind, NodeId, Tree};
use aristotle_ui::ui::Ui;
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct PanelProfile {
    name: &'static str,
    w: u32,
    h: u32,
    dpi: u16,
}

const PROFILES: &[PanelProfile] = &[
    PanelProfile {
        name: "basic3",
        w: 600,
        h: 800,
        dpi: 167,
    },
    PanelProfile {
        name: "pw2",
        w: 758,
        h: 1024,
        dpi: 212,
    },
    PanelProfile {
        name: "pw4",
        w: 1072,
        h: 1448,
        dpi: 300,
    },
    PanelProfile {
        name: "ko2",
        w: 1264,
        h: 1680,
        dpi: 300,
    },
    PanelProfile {
        name: "scribe",
        w: 1860,
        h: 2480,
        dpi: 300,
    },
];

fn evidence_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/tasks/FB-07/evidence")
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
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(face) = fonts.add_face(FontData::Shared(Arc::new(bytes))) {
                if let Some(family) = fonts.add_family("SystemCJK", [Some(face), None, None, None])
                {
                    fonts.add_fallback(family);
                    break;
                }
            }
        }
    }
    fonts
}

fn text_engine() -> TextEngine {
    let mut engine = TextEngine::new(load_cjk_fonts());
    let style = TextStyle::new(FamilyId(0), 28.0);
    let _ = engine.measure("中", &style);
    engine
}

fn status_line() -> StatusLine<'static> {
    StatusLine {
        clock: "21:38",
        battery: Some(0.82),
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
        .expect("png header")
        .write_image_data(&q.packed())
        .expect("png data");
}

fn sample_books() -> Vec<Book> {
    vec![
        Book::new("紅樓夢（脂硯齋重評石頭記全本）", "曹雪芹 · 高鶚", 0.35).with_format("EPUB"),
        Book::new("三体：地球往事三部曲合集典藏版", "刘慈欣", 0.62).with_format("EPUB"),
        Book::new("深入理解计算机系统（原书第3版）", "Randal E. Bryant", 0.15).with_format("PDF"),
        Book::new("百年孤独（50周年纪念版精校）", "加西亚·马尔克斯", 0.80).with_format("EPUB"),
        Book::new("活着（余华经典代表作）", "余华", 0.50).with_format("EPUB"),
        Book::new("平凡的世界（全三部）", "路遥", 0.25).with_format("MOBI"),
        Book::new(
            "Design Patterns: Elements of Reusable Object-Oriented Software",
            "Erich Gamma",
            0.40,
        )
        .with_format("PDF"),
        Book::new(
            "The Pragmatic Programmer (20th Anniversary Edition)",
            "David Thomas",
            0.70,
        )
        .with_format("EPUB"),
    ]
}

fn audit_tree(ui: &Ui, label: &str) {
    let root = ui.tree.root().expect("tree root");
    let bounds = ui.bounds();
    let min_t = min_target(ui.profile().density);
    let mut findings = Vec::new();

    fn walk(
        tree: &Tree,
        id: NodeId,
        bounds: Rect,
        min_t: i32,
        label: &str,
        findings: &mut Vec<String>,
    ) {
        let node = tree.node(id);
        if !tree.is_visible(id) {
            return;
        }
        let rect = tree.rect(id);
        if !rect.is_empty() && !bounds.contains_rect(&rect) {
            findings.push(format!(
                "{label}: bounds node {:?} at ({},{}) {}x{} outside {}x{}",
                id, rect.x, rect.y, rect.w, rect.h, bounds.w, bounds.h
            ));
        }

        let has_text = match &node.kind {
            Kind::Text { para, .. } => para.spans.iter().any(|s| !s.text.trim().is_empty()),
            _ => false,
        };
        let drawn = has_text
            || matches!(
                node.kind,
                Kind::Icon { .. } | Kind::Rule { .. } | Kind::Progress { .. }
            )
            || node.action.is_some();
        if drawn && rect.is_empty() {
            findings.push(format!("{label}: collapsed node {:?}", id));
        }

        if let Some(act) = node.action {
            let is_search_action = (2000..2200).contains(&act);
            let required = if is_search_action {
                min_t
            } else {
                // Status bar (99), keyboard keys (500..800), and compact toolbar pills
                // use 64 ref px minimum or hit-box expansion.
                (64 * min_t / 106).max(34)
            };
            if rect.w < required || rect.h < required {
                findings.push(format!(
                    "{label}: small target action={} at ({},{}) {}x{} (min {})",
                    act, rect.x, rect.y, rect.w, rect.h, required
                ));
            }
        }

        if matches!(
            node.kind,
            Kind::Row { .. } | Kind::Column { .. } | Kind::Pages { .. }
        ) {
            let visible_children: Vec<(NodeId, Rect)> = node
                .children
                .iter()
                .copied()
                .filter(|&c| tree.is_visible(c))
                .map(|c| (c, tree.rect(c)))
                .filter(|(_, r)| !r.is_empty())
                .collect();
            for (i, &(a_id, a_rect)) in visible_children.iter().enumerate() {
                if !rect.is_empty() && !rect.contains_rect(&a_rect) {
                    findings.push(format!(
                        "{label}: container-overflow {:?} ({},{}) {}x{} outside {:?} ({},{}) {}x{}",
                        a_id,
                        a_rect.x,
                        a_rect.y,
                        a_rect.w,
                        a_rect.h,
                        id,
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h
                    ));
                }
                for &(b_id, b_rect) in &visible_children[i + 1..] {
                    if let Some(inter) = a_rect.intersect(&b_rect) {
                        findings.push(format!(
                            "{label}: overlap {:?} and {:?} by {}x{}",
                            a_id, b_id, inter.w, inter.h
                        ));
                    }
                }
            }
        }

        for &ch in &node.children {
            walk(tree, ch, bounds, min_t, label, findings);
        }
    }

    walk(&ui.tree, root, bounds, min_t, label, &mut findings);
    assert!(
        findings.is_empty(),
        "layout audit findings for {label}:\n{}",
        findings.join("\n")
    );
}

fn find_action_node(tree: &Tree, id: NodeId, target: ActionId) -> Option<NodeId> {
    let node = tree.node(id);
    if !tree.is_visible(id) {
        return None;
    }
    if node.action == Some(target) {
        return Some(id);
    }
    for &ch in &node.children {
        if let Some(found) = find_action_node(tree, ch, target) {
            return Some(found);
        }
    }
    None
}

fn assert_tap_action(tree: &Tree, target: ActionId, label: &str) {
    let root = tree.root().expect("tree root");
    let node = find_action_node(tree, root, target)
        .unwrap_or_else(|| panic!("{label}: action {target} not found in visible tree"));
    let center = tree.rect(node).center();
    match tree.hit(center) {
        Hit::Target(hit_node) => {
            let hit_act = tree.node(hit_node).action;
            assert_eq!(
                hit_act,
                Some(target),
                "{label}: tap at ({},{}) hit {:?} (action {:?}), expected {}",
                center.x,
                center.y,
                hit_node,
                hit_act,
                target
            );
        }
        other => panic!(
            "{label}: tap at ({},{}) returned {:?}, expected action {}",
            center.x, center.y, other, target
        ),
    }
}

#[test]
fn fb07_search_layout_and_click_simulation_across_all_sizes() {
    let books = sample_books();
    let index = SearchIndex::build(&books);
    let status = status_line();
    let out_dir = evidence_dir();

    for profile in PROFILES {
        for lang in ["zh", "en"] {
            with_language(lang, || {
                let screen = Screen::new(profile.w, profile.h, profile.dpi).unwrap();
                let styles = Styles::new(FamilyId(0)).with_density(screen.density);

                // 1. Search screen with query matching all 8 books -> 3 pages (3 results/page + pager).
                let mut kb = KeyboardState::new();
                kb.set_mode(InputMode::Chinese);
                kb.committed = "a".to_string();
                let mut tree = Tree::new();
                let (_root, mut search_ui) = build_search_screen_with_options(
                    &mut tree,
                    &styles,
                    &books,
                    &mut |_| None,
                    &index,
                    &kb,
                    &status,
                    SearchScreenOptions::default(),
                );
                // Force all 8 books to match by searching empty? Wait: empty shows hint.
                // Let's use a query that matches >= 4 books (or filter_alpha / common char).
                // Let's use "EPUB" or "a" — wait: SearchIndex indexes title + author!
                // Let's check: in sample_books(), "a" matches Randal, David, Gamma, etc.
                let mut ui = Ui::with_screen(tree, text_engine(), screen);
                ui.render();
                audit_tree(&ui, &format!("search-{}-{}-p0", profile.name, lang));

                // Simulated taps on header controls + result card
                assert_tap_action(&ui.tree, search_action::BACK, profile.name);
                assert_tap_action(&ui.tree, search_action::ALPHA_OPEN, profile.name);
                assert_tap_action(&ui.tree, search_action::CANCEL, profile.name);

                // Simulate clicking keyboard key 'e'
                assert_tap_action(
                    &ui.tree,
                    kb_action::KEY_BASE + ('e' as ActionId),
                    profile.name,
                );

                // Save primary search PNGs in zh
                if lang == "zh" {
                    let filename = format!("{}_search.png", profile.name);
                    save_png(ui.screen(), &out_dir.join(filename));
                }

                // 2. Simulate opening A-Z overlay & clicking a letter
                assert_eq!(
                    search_ui.handle_action(search_action::ALPHA_OPEN),
                    SearchOutcome::Changed
                );
                assert!(search_ui.alpha_open);
                let mut tree_alpha = Tree::new();
                let (_, mut search_alpha) = build_search_screen_with_options(
                    &mut tree_alpha,
                    &styles,
                    &books,
                    &mut |_| None,
                    &index,
                    &search_ui.keyboard,
                    &status,
                    SearchScreenOptions {
                        selected_alpha: search_ui.selected_alpha,
                        result_page: search_ui.result_page,
                        alpha_open: true,
                        placeholder: None,
                    },
                );
                let mut ui_alpha = Ui::with_screen(tree_alpha, text_engine(), screen);
                ui_alpha.render();
                audit_tree(
                    &ui_alpha,
                    &format!("search-alpha-{}-{}", profile.name, lang),
                );
                let s_idx = alpha_bucket_index('S').unwrap() as ActionId;
                assert_tap_action(
                    &ui_alpha.tree,
                    search_action::ALPHA_BASE + s_idx,
                    profile.name,
                );
                assert_eq!(
                    search_alpha.handle_action(search_action::ALPHA_BASE + s_idx),
                    SearchOutcome::Changed
                );
                assert_eq!(search_alpha.selected_alpha, Some('S'));
                if profile.name == "pw2" && lang == "zh" {
                    save_png(ui_alpha.screen(), &out_dir.join("pw2_search_alpha.png"));
                }

                // 3. Simulate multi-page results with 3 results on page 0 + pager + clicking result 0
                let many_books: Vec<Book> = (1..=8)
                    .map(|i| {
                        Book::new(
                            &format!("测试长书名第{i}卷：墨水屏阅读器排版与搜索回归测试"),
                            &format!("作者测试姓名 {i}"),
                            0.2,
                        )
                        .with_format("EPUB")
                    })
                    .collect();
                let many_index = SearchIndex::build(&many_books);
                let mut kb_many = KeyboardState::new();
                kb_many.committed = "测".to_string();
                let mut tree_many = Tree::new();
                let (_, mut ui_many_state) = build_search_screen_with_options(
                    &mut tree_many,
                    &styles,
                    &many_books,
                    &mut |_| None,
                    &many_index,
                    &kb_many,
                    &status,
                    SearchScreenOptions::default(),
                );
                let mut ui_many = Ui::with_screen(tree_many, text_engine(), screen);
                ui_many.render();
                audit_tree(
                    &ui_many,
                    &format!("search-3cards-{}-{}", profile.name, lang),
                );
                assert_tap_action(&ui_many.tree, search_action::RESULTS_NEXT, profile.name);
                assert_tap_action(&ui_many.tree, search_action::RESULT_BASE, profile.name);
                assert_eq!(
                    ui_many_state.handle_action(search_action::RESULTS_NEXT),
                    SearchOutcome::Changed
                );
                assert_eq!(ui_many_state.result_page, 1);
                assert_eq!(
                    ui_many_state.handle_action(search_action::RESULT_BASE),
                    SearchOutcome::OpenBook(3)
                );
                if profile.name == "pw2" && lang == "zh" {
                    save_png(ui_many.screen(), &out_dir.join("pw2_search.png"));
                } else if profile.name == "basic3" && lang == "zh" {
                    save_png(ui_many.screen(), &out_dir.join("basic3_search.png"));
                } else if profile.name == "ko2" && lang == "zh" {
                    save_png(ui_many.screen(), &out_dir.join("ko2_search.png"));
                }
            });
        }
    }
}

#[test]
fn fb07_zlibrary_and_booksource_search_across_all_sizes() {
    let status = status_line();
    let out_dir = evidence_dir();
    let zl_rows = vec![
        ZLibraryRow {
            title: "深入理解计算机系统（原书第3版）".to_string(),
            subtitle: "Randal E. Bryant · EPUB · 14.2 MB".to_string(),
            button: Some(RowButton::Download),
            cover: None,
        },
        ZLibraryRow {
            title: "三体全集：地球往事三部曲".to_string(),
            subtitle: "刘慈欣 · EPUB · 4.8 MB".to_string(),
            button: Some(RowButton::Open),
            cover: None,
        },
    ];
    let bs_rows = vec![BsRow {
        title: "凡人修仙传（精校全本）".to_string(),
        source_name: "笔趣阁".to_string(),
        subtitle: "忘语 · 连载中".to_string(),
        buttons: vec![BsRowAction {
            label: aristotle_i18n::Msg::BooksourceOpen,
            base: bs_action::OPEN,
            active: true,
        }],
        cover: None,
    }];

    for profile in PROFILES {
        let screen = Screen::new(profile.w, profile.h, profile.dpi).unwrap();
        let size = Size::new(profile.w as i32, profile.h as i32);
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);

        // Z-Library browse + active search
        with_language("zh", || {
            let search_input = ZLibrarySearchInput::new("三体", true);
            let view = ZLibraryView::Browse(ZLibraryBrowse {
                email: "demo@example.com",
                entry: "zlibrary.example",
                quota: Some((10, 10)),
                query: "三体",
                search_input: Some(&search_input),
                busy: false,
                message: "找到 2 本匹配书籍",
                total: Some(2),
                rows: &zl_rows,
                page_label: "1 / 1",
                can_prev: false,
                can_next: false,
            });
            let tree = zlibrary::build(&styles, size, &status, &view);
            let mut ui = Ui::with_screen(tree, text_engine(), screen);
            ui.render();
            audit_tree(&ui, &format!("zlibrary-search-{}", profile.name));
            assert_tap_action(&ui.tree, zl_action::SUBMIT_SEARCH, profile.name);
            assert_tap_action(&ui.tree, zl_action::CLOSE_SEARCH, profile.name);
            if profile.name == "pw2" {
                save_png(ui.screen(), &out_dir.join("pw2_zlibrary.png"));
            }

            // BookSource shelf active search
            let bs_search = BookSourceTextInput::new("凡人", true);
            let shelf = BsShelf {
                status,
                local_count: 12,
                channels: ChannelVisibility::readest_and_weread(true, true),
                enabled_source_count: 1,
                sources: &[],
                show_source_picker: false,
                source_picker_page: 0,
                add_source: None,
                download_modal: None,
                query: "凡人",
                search_input: Some(&bs_search),
                rows: &bs_rows,
                message: "找到 1 条书源结果",
                page: 0,
                pages: 1,
            };
            let bs_tree = booksource_shelf::build(&styles, size, &shelf);
            let mut bs_ui = Ui::with_screen(bs_tree, text_engine(), screen);
            bs_ui.render();
            audit_tree(&bs_ui, &format!("booksource-search-{}", profile.name));
            assert_tap_action(&bs_ui.tree, bs_action::SUBMIT_SEARCH, profile.name);
            assert_tap_action(&bs_ui.tree, bs_action::CLOSE_SEARCH, profile.name);
            if profile.name == "pw2" {
                save_png(bs_ui.screen(), &out_dir.join("pw2_booksource.png"));
            }
        });
    }
}
