// SPDX-License-Identifier: AGPL-3.0-or-later
//!
//! Geometry tests for the dictionary manager (`DICT-001`): the page must lay
//! out on the 7-inch 300 DPI panel and on the 6-inch 167 DPI one without a
//! control leaving the screen or its own card, without two controls
//! overlapping, and with every tap target at least 9 mm.
//!
//! Three lists are laid out: empty (the hint), one dictionary, and more than
//! a page of them, which also exercises the pager.

use aristotle_ui::geom::{min_target, Rect, Screen, Size};
use aristotle_ui::screens::dict_settings::{action, DictItem, DictSettingsUi, DictSettingsView};
use aristotle_ui::screens::library::StatusLine;
use aristotle_ui::screens::scan as scan_screen;
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{Kind, NodeId, Tree};
use aristotle_ui::ui::Ui;

type Panel = (&'static str, u32, u32, u16);

/// The two panels the task names: the 7-inch 300 DPI reference and the
/// 6-inch 167 DPI Kindle 10, where space is tightest.
const PANELS: [Panel; 2] = [
    ("kindle10-167", 600, 800, 167),
    ("oasis2-300", 1264, 1680, 300),
];

const LANGUAGES: [&str; 3] = ["zh", "en", "pl"];

fn status() -> StatusLine<'static> {
    StatusLine {
        clock: "21:38",
        battery: Some(0.82),
        charging: false,
    }
}

fn engine() -> TextEngine {
    let mut fonts = Fonts::embedded();
    if let Some(dir) = std::env::var_os("ARISTOTLE_RENDER_DATA") {
        let path = std::path::PathBuf::from(dir).join("fonts/DejaVuSans-Symbols.ttf");
        if let Ok(bytes) = std::fs::read(path) {
            let face = fonts
                .add_face(FontData::Shared(std::sync::Arc::new(bytes)))
                .expect("configured CJK font");
            let family = fonts
                .add_family("Noto Sans SC", [Some(face), None, None, None])
                .expect("configured CJK family");
            fonts.add_fallback(family);
        }
    }
    TextEngine::new(fonts)
}

fn names(count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("Dictionary number {i} with a long name"))
        .collect()
}

fn dictionaries<'a>(names: &'a [String], ready: bool) -> Vec<DictItem<'a>> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| DictItem {
            id: "xx-yy",
            name: name.as_str(),
            label: "en–zh",
            ready: ready && i % 2 == 0,
            is_default: i == 0,
        })
        .collect()
}

fn ui_for(screen: Screen, dicts: &[DictItem<'_>]) -> Ui {
    let mut text = engine();
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let size = Size::new(screen.width as i32, screen.height as i32);
    let view = DictSettingsView {
        screen: size,
        status: status(),
        folder: "/mnt/us/dictionaries",
        dicts,
        llm_summary: "DeepSeek · deepseek-chat",
    };
    let (tree, handles) = DictSettingsUi::build(&mut text, &styles, &view);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    handles.sync_pager(&mut ui.tree);
    ui.layout();
    ui
}

fn name(tree: &Tree, id: NodeId) -> String {
    let node = tree.node(id);
    let mut out = match &node.kind {
        Kind::Text { para, .. } => {
            let text: String = para.spans.iter().map(|s| s.text.as_str()).collect();
            let text = text.trim().replace(['\n', '\t'], " ");
            if text.is_empty() {
                "text".to_string()
            } else {
                format!("text {text:?}")
            }
        }
        Kind::Icon { icon, .. } => format!("icon {icon:?}"),
        _ => "box".to_string(),
    };
    if let Some(action) = node.action {
        out.push_str(&format!(" action={action}"));
    }
    out
}

/// Two rectangles stand on the same line when their vertical spans overlap
/// by more than half of the shorter one.
fn same_line(a: &Rect, b: &Rect) -> bool {
    let top = a.y.max(b.y);
    let bottom = a.bottom().min(b.bottom());
    if bottom <= top {
        return false;
    }
    let shorter = a.h.min(b.h).max(1);
    (bottom - top) * 2 >= shorter
}

fn is_control(tree: &Tree, id: NodeId) -> bool {
    let node = tree.node(id);
    node.action.is_some() || matches!(node.kind, Kind::Text { .. })
}

/// Everything wrong with one laid-out page: overlapping controls, controls
/// outside their card or the panel, and text wider than its box; with
/// `min_targets`, tap targets under 9 mm too.
fn findings(ui: &Ui, screen: &str, min_targets: bool) -> Vec<String> {
    let tree = &ui.tree;
    let mut out = Vec::new();
    let Some(root) = tree.root() else {
        return out;
    };
    let panel = Rect::new(0, 0, ui.bounds().w, ui.bounds().h);
    let min = min_target(ui.profile().density);

    #[allow(clippy::too_many_arguments)]
    fn walk(
        tree: &Tree,
        id: NodeId,
        parent: Option<Rect>,
        panel: &Rect,
        min: i32,
        min_targets: bool,
        screen: &str,
        out: &mut Vec<String>,
    ) {
        let node = tree.node(id);
        let rect = tree.rect(id);
        if node.action.is_some() && !rect.is_empty() {
            if !panel.contains_rect(&rect) {
                out.push(format!(
                    "{screen}\tpanel\t{} {rect:?} leaves the panel",
                    name(tree, id)
                ));
            }
            if let Some(parent) = parent {
                if !parent.contains_rect(&rect) {
                    out.push(format!(
                        "{screen}\touter\t{} {rect:?} leaves its box {parent:?}",
                        name(tree, id)
                    ));
                }
            }
            if min_targets && (rect.w < min || rect.h < min) {
                out.push(format!(
                    "{screen}\ttarget\t{} {rect:?} is smaller than {min}",
                    name(tree, id)
                ));
            }
        }
        if let Kind::Text { cache, .. } = &node.kind {
            if let (Some((_, layout)), Some(parent)) = (cache, parent) {
                if !layout.lines.is_empty()
                    && !parent.is_empty()
                    && layout.width > parent.w as f32 + 0.5
                {
                    out.push(format!(
                        "{screen}\ttext\t{} is {} wide in a box {} wide",
                        name(tree, id),
                        layout.width.ceil(),
                        parent.w
                    ));
                }
            }
        }
        let children: Vec<NodeId> = node
            .children
            .iter()
            .copied()
            .filter(|&c| tree.is_visible(c))
            .collect();
        for (i, &a) in children.iter().enumerate() {
            for &b in children.iter().skip(i + 1) {
                if !is_control(tree, a) || !is_control(tree, b) {
                    continue;
                }
                let (ra, rb) = (tree.rect(a), tree.rect(b));
                if ra.is_empty() || rb.is_empty() || !same_line(&ra, &rb) {
                    continue;
                }
                if ra.intersects(&rb) {
                    out.push(format!(
                        "{screen}\toverlap\t{} {ra:?} and {} {rb:?}",
                        name(tree, a),
                        name(tree, b)
                    ));
                }
            }
        }
        for child in children {
            walk(
                tree,
                child,
                Some(rect),
                panel,
                min,
                min_targets,
                screen,
                out,
            );
        }
    }
    walk(tree, root, None, &panel, min, min_targets, screen, &mut out);
    out
}

#[test]
fn the_dictionary_manager_lays_out_on_both_panels() {
    let mut all = Vec::new();
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (panel, w, h, dpi) in PANELS {
                let screen = Screen::new(w, h, dpi).unwrap();
                let long = names(9);
                let short = names(1);
                let cases: [(&str, Vec<DictItem<'_>>); 3] = [
                    ("empty", Vec::new()),
                    ("one", dictionaries(&short, true)),
                    ("page", dictionaries(&long, true)),
                ];
                for (case, dicts) in cases {
                    let ui = ui_for(screen, &dicts);
                    all.extend(findings(&ui, &format!("{panel}/{lang}/{case}"), true));
                }
            }
        });
    }
    assert!(
        all.is_empty(),
        "{} finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The source picker of a dictionary scan: the dictionaries folder card,
/// the whole-store choice and the folder rows, with the words in the
/// current language.
fn dict_scan_sources(screen: Screen) -> Ui {
    dict_scan_sources_with(screen, "/mnt/us/dictionaries")
}

fn dict_scan_sources_with(screen: Screen, dicts_destination: &str) -> Ui {
    let mut text = engine();
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let size = Size::new(screen.width as i32, screen.height as i32);
    let folders: Vec<scan_screen::ScopeFolder> = (0..6)
        .map(|i| scan_screen::ScopeFolder {
            name: format!("Folder {i}"),
            relative: format!("documents/Folder {i}"),
            books: i,
        })
        .collect();
    let state = scan_screen::ScanState::Sources {
        mode: scan_screen::PickerMode::Sources,
        path: "documents".into(),
        folders,
        can_go_up: true,
        selected: vec!["documents/Folder 1".into()],
        whole: false,
        destination: "/mnt/us/documents/墨阅书库".into(),
        fonts_destination: "/mnt/us/fonts".into(),
        dicts_destination: dicts_destination.into(),
    };
    let model = scan_screen::ScanScreen {
        status: status(),
        state,
        local_books_count: 0,
    };
    let (tree, _view) = scan_screen::ScanUi::build_for_size(&mut text, &styles, &model, size);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    ui
}

/// Every word drawn on the page, in reading order.
fn text_of(tree: &Tree) -> String {
    (0..tree.len())
        .filter_map(|i| match &tree.node(NodeId(i as u32)).kind {
            Kind::Text { para, .. } => Some(
                para.spans
                    .iter()
                    .map(|s| s.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_dictionary_scan_source_picker_lays_out_on_both_panels() {
    let mut all = Vec::new();
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (panel, w, h, dpi) in PANELS {
                let screen = Screen::new(w, h, dpi).unwrap();
                let ui = dict_scan_sources(screen);
                // The scan screen keeps its own button sizes (the hit test
                // widens them to 9 mm), so the target rule is not applied.
                all.extend(findings(
                    &ui,
                    &format!("{panel}/{lang}/dict-sources"),
                    false,
                ));
                let actions: Vec<_> = (0..ui.tree.len())
                    .filter_map(|i| ui.tree.node(NodeId(i as u32)).action)
                    .collect();
                for wanted in [
                    scan_screen::action::DICT_DEST_CHOOSE,
                    scan_screen::action::SCAN_SCOPE,
                ] {
                    assert!(
                        actions.contains(&wanted),
                        "{panel}/{lang}: action {wanted} is missing from the dictionary scan"
                    );
                }
                // The card names the folder, and the rows are there: the
                // page did not collapse into a blank list.
                assert!(
                    text_of(&ui.tree).contains("/mnt/us/dictionaries"),
                    "{panel}/{lang}: the dictionary folder card shows the folder"
                );
                assert!(
                    actions.iter().any(|a| *a >= scan_screen::action::SCOPE_ITEM
                        && *a < scan_screen::action::SOURCE_ITEM),
                    "{panel}/{lang}: the folder rows are on the page"
                );
                // A book scan must not grow the dictionary card: on a
                // 600 x 800 panel it would squeeze the folder list.
                let book = dict_scan_sources_with(screen, "");
                let book_actions: Vec<_> = (0..book.tree.len())
                    .filter_map(|i| book.tree.node(NodeId(i as u32)).action)
                    .collect();
                assert!(
                    !book_actions.contains(&scan_screen::action::DICT_DEST_CHOOSE),
                    "{panel}/{lang}: a book scan shows no dictionary folder card"
                );
                assert!(
                    !text_of(&book.tree).contains("/mnt/us/dictionaries"),
                    "{panel}/{lang}: a book scan never names a dictionaries folder"
                );
            }
        });
    }
    assert!(
        all.is_empty(),
        "{} finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

#[test]
fn the_dictionary_list_and_its_pager_are_on_the_page() {
    aristotle_i18n::with_language("en", || {
        for (panel, w, h, dpi) in PANELS {
            let screen = Screen::new(w, h, dpi).unwrap();
            let long = names(9);
            let dicts = dictionaries(&long, false);
            let mut text = engine();
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let view = DictSettingsView {
                screen: Size::new(w as i32, h as i32),
                status: status(),
                folder: "/mnt/us/dictionaries",
                dicts: &dicts,
                llm_summary: "未启用",
            };
            let (tree, handles) = DictSettingsUi::build(&mut text, &styles, &view);
            let mut ui = Ui::with_screen(tree, text, screen);
            ui.layout();
            handles.sync_pager(&mut ui.tree);
            ui.layout();
            let list = handles.list.expect("the list is paged");
            let pager = handles.pager.expect("the list has a pager");
            let (_, pages) = ui.tree.page(list);
            assert!(pages >= 2, "{panel}: nine rows take more than one page");
            let actions: Vec<_> = (0..ui.tree.len())
                .filter_map(|i| {
                    let id = NodeId(i as u32);
                    ui.tree.node(id).action.map(|a| (id, a))
                })
                .collect();
            for wanted in [
                action::BACK,
                action::CHANGE_FOLDER,
                action::SCAN_LOCAL,
                action::LLM_TRANSLATE,
                action::DICT_ITEM,
                action::PREV_PAGE,
                action::NEXT_PAGE,
            ] {
                assert!(
                    actions.iter().any(|(_, a)| *a == wanted),
                    "{panel}: action {wanted} is missing"
                );
            }
            // The large-model translation card is on the page, with its
            // summary, and the installed list keeps a page of its own.
            assert!(
                text_of(&ui.tree).contains("未启用"),
                "{panel}: the LLM translation summary is on the page"
            );
            let pager_rect = ui.tree.rect(pager);
            assert!(!pager_rect.is_empty(), "{panel}: the pager has no box");
            // The pager says which page of how many.
            let text: String = match &ui.tree.node(pager).kind {
                Kind::Text { para, .. } => para.spans.iter().map(|s| s.text.as_str()).collect(),
                _ => String::new(),
            };
            assert!(
                text.contains(&format!("1 / {pages}")),
                "{panel}: the pager reads {text:?} kind={:?} pages={pages}",
                match &ui.tree.node(pager).kind {
                    Kind::Text { para, .. } => format!(
                        "text {:?}",
                        para.spans
                            .iter()
                            .map(|s| s.text.clone())
                            .collect::<Vec<_>>()
                    ),
                    _ => "other".to_string(),
                }
            );
        }
    });
}
