// SPDX-License-Identifier: AGPL-3.0-or-later
//! Batch A full Kindle/Kobo screenshot & click audit at KO2 resolution (1264x1680).
//!
//! Covers:
//! 1. Home (`home.rs`)
//! 2. Library (`library.rs`: merged view, cloud filter, folders/shelves)
//! 3. Reader bars (`reader_bars.rs`) & Quick panel (`quick_panel.rs`)
//! 4. TOC (`toc.rs`), Search (`search.rs`), Quotes (`quotes.rs`), Book actions (`book_actions.rs`)
//! 5. Selection toolbar (`selection.rs`) & Translate popup (`translate.rs`)
//! 6. Cloud channels: Moyue/Readest (`cloud.rs`, `readest_login.rs`, `readest_status.rs`),
//!    WeRead (`weread_login.rs`, `weread_shelf.rs`), Jianguoyun (`jianguoyun_login.rs`,
//!    `jianguoyun_shelf.rs`), Cloud BookSource (`booksource_shelf.rs`), Z-Library (`zlibrary.rs`).

use aristotle_i18n::{tr, with_language, Msg};
use aristotle_screen::ReaderBarConfig;
use aristotle_ui::canvas::Canvas;
use aristotle_ui::geom::{Point, Rect, Screen, Size};
use aristotle_ui::keyboard::{InputMode, KeyboardState};
use aristotle_ui::nav::action as nav_action;
use aristotle_ui::screens::book_actions::{
    self, action as ba_action, ActionStep, BookActionInfo, BookShelfChoice,
};
use aristotle_ui::screens::booksource_shelf::{
    self, action as bs_action, Row as BsRow, RowAction, Shelf as BsShelf, SourceChoice,
};
use aristotle_ui::screens::cloud::{
    self, CloudBook, CloudBookState, CloudFilter, CloudView, MoyuePanel,
};
use aristotle_ui::screens::home::quotes::{QuoteCategory, QuoteItem, QuoteMode};
use aristotle_ui::screens::home::{
    action as home_action, ClockStyle, ClockText, Home, HomeUi, Stats,
};
use aristotle_ui::screens::jianguoyun_login::{
    self, action as jgy_login_action, JianguoyunLoginState,
};
use aristotle_ui::screens::jianguoyun_shelf::{
    action as jgy_shelf_action, JianguoyunDownloadState, JianguoyunEntry, JianguoyunFilter,
    JianguoyunReadingStatus, JianguoyunShelfView,
};
use aristotle_ui::screens::library::{
    action as lib_action, with_booksource_channel, with_moyue_channel, with_zlibrary_channel, Book,
    BookSource, ChannelVisibility, CoverMode, Filter, Item, Library, LibraryLayout, LibraryLens,
    LibraryOptions, Place, Shelf, View,
};
use aristotle_ui::screens::quick_panel::{
    self, action as qp_action, PowerConfirmation, QuickPanelState,
};
use aristotle_ui::screens::quotes::{action as quotes_action, QuoteCardItem, QuoteScreen, QuoteUi};
use aristotle_ui::screens::reader_bars::{action as rb_action, ReaderBarsUi, ReaderBarsView};
use aristotle_ui::screens::readest_login::{
    self, action as rl_action, ReadestLoginField, ReadestLoginState,
};
use aristotle_ui::screens::readest_status::{self, action as rs_action, ReadestStatusView};
use aristotle_ui::screens::search::{
    self, action as search_action, SearchIndex, SearchScreenOptions,
};
use aristotle_ui::screens::selection;
use aristotle_ui::screens::sheet::{self, Button as SheetButton, Place as SheetPlace};
use aristotle_ui::screens::toc::{self, action as toc_action, Contents, Entry as TocEntry};
use aristotle_ui::screens::translate::{self, action as tr_action, TranslateView};
use aristotle_ui::screens::weread_login::{
    self, action as wr_login_action, WereadLoginPhase, WereadLoginStage, WereadLoginState,
};
use aristotle_ui::screens::weread_shelf::{
    action as wr_shelf_action, WereadBook, WereadDownloadState, WereadFilter, WereadShelfView,
};
use aristotle_ui::screens::zlibrary::{
    self, action as zl_action, RowButton as ZlRowButton, ZLibraryBrowse, ZLibraryLoginForm,
    ZLibraryRow, ZLibrarySearchInput, ZLibraryShelfChrome, ZLibraryView,
};
use aristotle_ui::status::StatusLine;
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{ActionId, Hit, NodeId, Tree};
use aristotle_ui::ui::Ui;
use std::path::PathBuf;
use std::sync::Arc;

const W: u32 = 1264;
const H: u32 = 1680;
const DPI: u16 = 300;

fn ko2_size() -> Size {
    Size::new(W as i32, H as i32)
}

fn ko2_screen() -> Screen {
    Screen::new(W, H, DPI).expect("valid KO2 screen")
}

fn all_channels() -> ChannelVisibility {
    ChannelVisibility {
        readest: true,
        weread: true,
        jianguoyun: true,
    }
}

fn screenshots_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/tasks/AUDIT-20261211-EINK-FULL/batch-a/screenshots")
}

fn load_cjk_fonts() -> Fonts {
    let mut fonts = Fonts::embedded();
    let candidates = [
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/AssetsV2/com_apple_MobileAsset_Font8/53fe5be564086fefc7523ccd0a31200acf92e0e5.asset/AssetData/STHEITI.ttf",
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
        "No system CJK font found; Chinese glyphs would render as tofu boxes"
    );
    fonts
}

fn text_engine() -> TextEngine {
    let mut engine = TextEngine::new(load_cjk_fonts());
    let w = engine.measure("中", &aristotle_ui::text::TextStyle::new(FamilyId(0), 24.0));
    assert!(
        w > 0.0,
        "CJK glyph '中' measured width 0; fallback font not working"
    );
    engine
}

fn save_png(c: &Canvas, filename: &str) {
    let path = screenshots_dir().join(filename);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create screenshots dir");
    }
    let mut q = c.clone();
    q.quantize16();
    let f = std::fs::File::create(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), q.width, q.height);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .and_then(|mut w| w.write_image_data(&q.packed()))
        .expect("png encoding");
}

fn collect_visible_actions(tree: &Tree) -> Vec<(NodeId, ActionId, Rect)> {
    let mut out = Vec::new();
    fn walk(tree: &Tree, id: NodeId, out: &mut Vec<(NodeId, ActionId, Rect)>) {
        let node = tree.node(id);
        if node.hidden {
            return;
        }
        if let Some(act) = node.action {
            let r = tree.rect(id);
            if r.w > 0 && r.h > 0 {
                out.push((id, act, r));
            }
        }
        for &child in &node.children {
            walk(tree, child, out);
        }
    }
    if let Some(root) = tree.root() {
        walk(tree, root, &mut out);
    }
    out
}

fn is_ancestor(tree: &Tree, ancestor: NodeId, target: NodeId) -> bool {
    fn contains(tree: &Tree, current: NodeId, target: NodeId) -> bool {
        for &ch in &tree.node(current).children {
            if ch == target || contains(tree, ch, target) {
                return true;
            }
        }
        false
    }
    contains(tree, ancestor, target)
}

fn centre(r: Rect) -> Point {
    Point {
        x: r.x + r.w / 2,
        y: r.y + r.h / 2,
    }
}

fn assert_actions_valid(
    label: &str,
    tree: &Tree,
    check_disjoint: bool,
) -> Vec<(NodeId, ActionId, Rect)> {
    let actions = collect_visible_actions(tree);
    assert!(
        !actions.is_empty(),
        "{label}: expected at least one visible action"
    );
    let size = ko2_size();

    for &(id, act, r) in &actions {
        assert!(
            r.x >= 0 && r.y >= 0 && r.right() <= size.w && r.bottom() <= size.h,
            "{label}: action {act} (node {id:?}) out of bounds {r:?} in {size:?}"
        );
    }

    if check_disjoint {
        for i in 0..actions.len() {
            for j in (i + 1)..actions.len() {
                let (id1, a1, r1) = actions[i];
                let (id2, a2, r2) = actions[j];
                if is_ancestor(tree, id1, id2) || is_ancestor(tree, id2, id1) {
                    continue;
                }
                let overlap_x = r1.x < r2.right() && r2.x < r1.right();
                let overlap_y = r1.y < r2.bottom() && r2.y < r1.bottom();
                assert!(
                    !(overlap_x && overlap_y),
                    "{label}: actions {a1} ({r1:?}) and {a2} ({r2:?}) overlap"
                );
            }
        }
    }

    for &(id, act, r) in &actions {
        let pt = centre(r);
        match tree.hit(pt) {
            Hit::Target(hit_id) => {
                let hit_act = tree.node(hit_id).action.unwrap();
                if check_disjoint && hit_id != id && !is_ancestor(tree, id, hit_id) {
                    panic!(
                        "{label}: tapping center {pt:?} of action {act} ({r:?}) hit wrong node {hit_id:?} (action {hit_act})"
                    );
                }
            }
            other => {
                if check_disjoint {
                    panic!(
                        "{label}: tapping center {pt:?} of action {act} ({r:?}) returned {other:?}"
                    );
                }
            }
        }
    }

    actions
}

fn assert_tap_hits(label: &str, tree: &Tree, expected_action: ActionId) {
    let actions = collect_visible_actions(tree);
    let found = actions
        .iter()
        .find(|(_, act, _)| *act == expected_action)
        .unwrap_or_else(|| panic!("{label}: expected action {expected_action} not found in tree"));
    let pt = centre(found.2);
    match tree.hit(pt) {
        Hit::Target(hit_id) => {
            let hit_act = tree.node(hit_id).action;
            assert_eq!(
                hit_act,
                Some(expected_action),
                "{label}: tap at {pt:?} expected action {expected_action}, got {hit_act:?}"
            );
        }
        other => {
            panic!("{label}: tap at {pt:?} expected Target({expected_action}), got {other:?}")
        }
    }
}

fn render_and_audit(
    label: &str,
    filename: &str,
    tree: Tree,
    check_disjoint: bool,
) -> (Tree, Vec<(NodeId, ActionId, Rect)>) {
    let screen = ko2_screen();
    let mut ui = Ui::with_screen(tree, text_engine(), screen);
    ui.layout();
    ui.render();
    save_png(ui.screen(), filename);
    let actions = assert_actions_valid(label, &ui.tree, check_disjoint);
    (ui.tree, actions)
}

fn dummy_status<'a>() -> StatusLine<'a> {
    StatusLine {
        clock: "21:38",
        battery: Some(0.86),
        charging: false,
    }
}

#[test]
fn audit_01_home() {
    with_language("zh", || {
        let screen = ko2_screen();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let reading = Book::new("红楼梦", "曹雪芹", 0.42);
        let recent = vec![
            Book::new("三体", "刘慈欣", 0.78),
            Book::new("活着", "余华", 0.15),
            Book::new("百年孤独", "加西亚·马尔克斯", 0.05),
        ];
        let quote = QuoteItem {
            id: 1,
            text: "满纸荒唐言，一把辛酸泪。都云作者痴，谁解其中味？".into(),
            author: "曹雪芹".into(),
            source: "红楼梦".into(),
            category: QuoteCategory::Reading,
            is_original: false,
        };
        let clock_text = ClockText {
            time: "21:38".into(),
            date: "12月11日 星期五".into(),
            month_day: "12月11日".into(),
            weekday: "星期五".into(),
            lunar: "丙午年 十一月初二".into(),
            lunar_short: "十一月初二".into(),
            term: Some("大雪后四日".into()),
        };

        let home = Home {
            reading: Some(&reading),
            recent: &recent,
            status: dummy_status(),
            clock: ClockStyle::BigWeek,
            clock_text: clock_text.clone(),
            stats: Some(Stats {
                today_minutes: 45,
                streak_days: 12,
                week_hours: 6.5,
            }),
            quote: Some(&quote),
            pet: true,
            pet_kind: aristotle_ui::screens::home::pet::PetKind::FishingCat,
        };
        let mut text = text_engine();
        let (tree, _view) = HomeUi::build_for_size(&mut text, &styles, &home, ko2_size());
        let (tree, _) = render_and_audit("home_default", "01_home_default.png", tree, true);
        assert_tap_hits("home_default", &tree, home_action::RESUME);
        assert_tap_hits("home_default", &tree, home_action::ALL_BOOKS);
        assert_tap_hits("home_default", &tree, home_action::NEXT_QUOTE);
        assert_tap_hits("home_default", &tree, home_action::RECENT);
        assert_tap_hits("home_default", &tree, nav_action::TAB);
        assert_tap_hits("home_default", &tree, nav_action::TAB + 1);
        assert_tap_hits("home_default", &tree, nav_action::TAB + 2);

        let home_line = Home {
            clock: ClockStyle::Line,
            pet: false,
            ..home
        };
        let mut text = text_engine();
        let (tree, _) = HomeUi::build_for_size(&mut text, &styles, &home_line, ko2_size());
        let (tree, _) = render_and_audit("home_clock_line", "01_home_clock_line.png", tree, true);
        assert_tap_hits("home_clock_line", &tree, home_action::RESUME);
    });
}

#[test]
fn audit_02_library() {
    with_language("zh", || {
        let screen = ko2_screen();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let items = vec![
            Item::Book(Book::new("红楼梦", "曹雪芹", 0.42).with_source(BookSource::Local)),
            Item::Book(Book::new("三体全集", "刘慈欣", 0.78).with_source(BookSource::Readest)),
            Item::Book(Book::new("置身事内", "兰小欢", 0.31).with_source(BookSource::WeRead)),
            Item::Book(
                Book::new("人类简史", "尤瓦尔·赫拉利", 0.90).with_source(BookSource::Jianguoyun),
            ),
            Item::Book(Book::new("呐喊", "鲁迅", 1.0).with_source(BookSource::Local)),
            Item::Book(Book::new("围城", "钱钟书", 0.0).with_source(BookSource::Readest)),
        ];

        with_moyue_channel(|| {
            with_booksource_channel(true, || {
                with_zlibrary_channel(true, || {
                    let shelf = Shelf {
                        place: Place::Home {
                            view: View::Books,
                            filter: Filter::All,
                        },
                        hero: None,
                        items: &items,
                        sort: tr(Msg::LibrarySortRecent),
                        status: dummy_status(),
                        covers: CoverMode::Cards,
                        layout: LibraryLayout::Grid,
                        local_books_count: items.len(),
                    };
                    let mut text = text_engine();
                    let opts = LibraryOptions {
                        lens: LibraryLens::All,
                        ..Default::default()
                    };
                    let (tree, _) = Library::build_shelf_with_options(
                        &mut text,
                        &styles,
                        &shelf,
                        ko2_size(),
                        all_channels(),
                        opts,
                    );
                    let (tree, _) =
                        render_and_audit("library_merged", "02_library_merged.png", tree, true);
                    assert_tap_hits("library_merged", &tree, lib_action::SEARCH);
                    assert_tap_hits("library_merged", &tree, lib_action::CLOUD_LIBRARY);
                    assert_tap_hits("library_merged", &tree, lib_action::WEREAD_LIBRARY);
                    assert_tap_hits("library_merged", &tree, lib_action::JIANGUOYUN_LIBRARY);
                    assert_tap_hits("library_merged", &tree, bs_action::CHANNEL);
                    assert_tap_hits("library_merged", &tree, zl_action::CHANNEL);

                    // 2b. Cloud filter / Downloaded lens view
                    let cloud_items: Vec<Item> = items
                        .iter()
                        .filter(|it| matches!(it, Item::Book(b) if b.source == BookSource::Readest))
                        .cloned()
                        .collect();
                    let cloud_shelf = Shelf {
                        place: Place::Home {
                            view: View::Cloud,
                            filter: Filter::All,
                        },
                        items: &cloud_items,
                        layout: LibraryLayout::List,
                        ..shelf
                    };
                    let mut text = text_engine();
                    let (tree, _) = Library::build_shelf_with_options(
                        &mut text,
                        &styles,
                        &cloud_shelf,
                        ko2_size(),
                        all_channels(),
                        LibraryOptions {
                            lens: LibraryLens::Downloaded,
                            ..Default::default()
                        },
                    );
                    let (tree, _) = render_and_audit(
                        "library_cloud_filter",
                        "02_library_cloud_filter.png",
                        tree,
                        true,
                    );
                    assert_tap_hits("library_cloud_filter", &tree, lib_action::LENS);

                    // 2c. Folders / Shelves view
                    let folder_items = vec![
                        Item::Folder {
                            name: "古典文学".into(),
                            books: 14,
                            reading: 3,
                        },
                        Item::Folder {
                            name: "科幻小说".into(),
                            books: 8,
                            reading: 2,
                        },
                        Item::Folder {
                            name: "历史社科".into(),
                            books: 21,
                            reading: 5,
                        },
                    ];
                    let folder_shelf = Shelf {
                        place: Place::Home {
                            view: View::Folders,
                            filter: Filter::All,
                        },
                        items: &folder_items,
                        layout: LibraryLayout::List,
                        ..shelf
                    };
                    let mut text = text_engine();
                    let (tree, _) = Library::build_shelf_with_options(
                        &mut text,
                        &styles,
                        &folder_shelf,
                        ko2_size(),
                        all_channels(),
                        opts,
                    );
                    let (tree, _) =
                        render_and_audit("library_folders", "02_library_folders.png", tree, true);
                    assert_tap_hits("library_folders", &tree, lib_action::ITEM);
                });
            });
        });
    });
}

#[test]
fn audit_03_reader_bars_and_quick_panel() {
    with_language("zh", || {
        let screen = ko2_screen();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);

        // 3a. Reader bars
        let view = ReaderBarsView::sample(dummy_status(), ReaderBarConfig::default());
        let mut text = text_engine();
        let (tree, _ui) = ReaderBarsUi::build(&mut text, &styles, &view);
        let (tree, _) = render_and_audit("reader_bars", "03_reader_bars.png", tree, true);
        assert_tap_hits("reader_bars", &tree, rb_action::BACK);
        assert_tap_hits("reader_bars", &tree, rb_action::SHOW_HEADER);
        assert_tap_hits("reader_bars", &tree, rb_action::SHOW_FOOTER);

        // 3b. Quick panel (normal)
        let mut qp_tree = Tree::new();
        let state = QuickPanelState {
            frontlight_on: true,
            auto_brightness: false,
            brightness_step: 14,
            wifi_on: true,
            airplane_mode: false,
            bluetooth_on: true,
            ..Default::default()
        };
        let root = quick_panel::build_quick_panel(&mut qp_tree, &styles, &state);
        qp_tree.set_root(root);
        let (qp_tree, _) = render_and_audit("quick_panel", "03_quick_panel.png", qp_tree, false);
        assert_tap_hits("quick_panel", &qp_tree, qp_action::FRONTLIGHT);
        assert_tap_hits("quick_panel", &qp_tree, qp_action::WIFI);
        assert_tap_hits("quick_panel", &qp_tree, qp_action::BLUETOOTH);
        assert_tap_hits("quick_panel", &qp_tree, qp_action::SLEEP);
        assert_tap_hits("quick_panel", &qp_tree, qp_action::CLOSE);

        // 3c. Quick panel (poweroff confirmation)
        let mut qp_confirm_tree = Tree::new();
        let confirm_state = QuickPanelState {
            confirmation: Some(PowerConfirmation::Poweroff),
            ..state
        };
        let root = quick_panel::build_quick_panel(&mut qp_confirm_tree, &styles, &confirm_state);
        qp_confirm_tree.set_root(root);
        let (qp_confirm_tree, _) = render_and_audit(
            "quick_panel_confirm",
            "03_quick_panel_confirm.png",
            qp_confirm_tree,
            false,
        );
        assert_tap_hits(
            "quick_panel_confirm",
            &qp_confirm_tree,
            qp_action::POWEROFF_CONFIRM,
        );
        assert_tap_hits(
            "quick_panel_confirm",
            &qp_confirm_tree,
            qp_action::POWEROFF_CANCEL,
        );
    });
}

#[test]
fn audit_04_toc_search_quotes_book_actions() {
    with_language("zh", || {
        let screen = ko2_screen();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);

        // 4a. TOC
        let entry = |title: &str, depth: usize, index: usize| TocEntry {
            title: title.into(),
            depth,
            index,
            page: Some(index * 18 + 1),
        };
        let contents = Contents::new(
            vec![
                entry("第一回 甄士隐梦幻识通灵", 0, 0),
                entry("第二回 贾夫人仙逝扬州城", 0, 1),
                entry("第二节 冷子兴演说荣国府", 1, 2),
                entry("第三节 林黛玉抛父进京都", 1, 3),
                entry("第三回 托内兄如海荐西宾", 0, 4),
                entry("第四回 薄命女偏逢薄命郎", 0, 5),
            ],
            Some(2),
        );
        let mut toc_tree = Tree::new();
        let toc_ui = toc::build(&mut toc_tree, &styles, &contents, "目录", "暂无目录");
        toc_tree.set_root(toc_ui.root);
        let mut ui = Ui::with_screen(toc_tree, text_engine(), screen);
        ui.layout();
        toc_ui.sync(&mut ui.tree);
        ui.layout();
        ui.render();
        save_png(ui.screen(), "04_toc.png");
        assert_actions_valid("toc", &ui.tree, true);
        assert_tap_hits("toc", &ui.tree, toc_action::CLOSE);
        assert_tap_hits("toc", &ui.tree, toc_action::ITEM_BASE);
        assert_tap_hits("toc", &ui.tree, toc_action::TOGGLE_BASE + 1);

        // 4b. Search
        let books = vec![
            Book::new("红楼梦", "曹雪芹", 0.42),
            Book::new("红高粱家族", "莫言", 0.15),
            Book::new("三体", "刘慈欣", 0.78),
        ];
        let index = SearchIndex::build(&books);
        let mut kb = KeyboardState::new();
        kb.set_mode(InputMode::Chinese);
        kb.committed = "红".into();
        let mut search_tree = Tree::new();
        let (root, _search_ui) = search::build_search_screen_with_options(
            &mut search_tree,
            &styles,
            &books,
            &mut |_| None,
            &index,
            &kb,
            &dummy_status(),
            SearchScreenOptions::default(),
        );
        search_tree.set_root(root);
        let (search_tree, _) = render_and_audit("search", "04_search.png", search_tree, true);
        assert_tap_hits("search", &search_tree, search_action::BACK);
        assert_tap_hits("search", &search_tree, search_action::CANCEL);
        assert_tap_hits("search", &search_tree, search_action::RESULT_BASE);

        // 4c. Quotes
        let daily = QuoteItem {
            id: 1,
            text: "读书之法，在循序而渐进，熟读而精思。".into(),
            author: "朱熹".into(),
            source: "朱子语类".into(),
            category: QuoteCategory::Reading,
            is_original: false,
        };
        let q1 = QuoteItem {
            id: 2,
            text: "满纸荒唐言，一把辛酸泪。".into(),
            author: "曹雪芹".into(),
            source: "红楼梦".into(),
            category: QuoteCategory::Reading,
            is_original: false,
        };
        let q2 = QuoteItem {
            id: 3,
            text: "给岁月以文明，而不是给文明以岁月。".into(),
            author: "刘慈欣".into(),
            source: "三体".into(),
            category: QuoteCategory::Reading,
            is_original: false,
        };
        let qscreen = QuoteScreen {
            status: dummy_status(),
            tab: QuoteCategory::Reading,
            mode: QuoteMode::AllRandom,
            page: 1,
            total_pages: 2,
            reading_count: 12,
            mood_count: 5,
            daily_quote: &daily,
            page_quotes: vec![
                QuoteCardItem {
                    item: &q1,
                    is_favorite: true,
                    is_hidden: false,
                    can_delete: true,
                },
                QuoteCardItem {
                    item: &q2,
                    is_favorite: false,
                    is_hidden: false,
                    can_delete: false,
                },
            ],
            confirm_delete: None,
        };
        let mut text = text_engine();
        let (q_tree, _) = QuoteUi::build_for_size(&mut text, &styles, &qscreen, ko2_size());
        let (q_tree, _) = render_and_audit("quotes", "04_quotes.png", q_tree, true);
        assert_tap_hits("quotes", &q_tree, quotes_action::BACK);
        assert_tap_hits("quotes", &q_tree, quotes_action::ADD_QUOTE);

        // 4d. Book Actions
        let info = BookActionInfo {
            id: "b1".into(),
            title: "红楼梦".into(),
            author: "曹雪芹".into(),
            format: "EPUB".into(),
            size: "2.4 MB".into(),
            path: "文学/红楼梦.epub".into(),
            full_path: "/books/文学/红楼梦.epub".into(),
            progress: 0.42,
            finished: false,
            unread: false,
            read_secs: 7200,
            start_date: Some("2026-11-01".into()),
            cover: None,
        };
        let mut ba_tree = Tree::new();
        let sheet =
            book_actions::build_book_actions(&mut ba_tree, &styles, &info, ActionStep::Menu);
        ba_tree.set_root(sheet.root);
        let (ba_tree, _) = render_and_audit("book_actions", "04_book_actions.png", ba_tree, false);
        assert_tap_hits("book_actions", &ba_tree, ba_action::DETAILS);
        assert_tap_hits("book_actions", &ba_tree, ba_action::TOGGLE_FINISHED);
        assert_tap_hits("book_actions", &ba_tree, ba_action::DELETE_PROMPT);
        assert_tap_hits("book_actions", &ba_tree, ba_action::CANCEL);

        // 4e. Book Actions (Shelves step)
        let shelves = vec![
            BookShelfChoice {
                id: "s1".into(),
                name: "古典名著".into(),
                book_count: 5,
                contains: true,
            },
            BookShelfChoice {
                id: "s2".into(),
                name: "待读清单".into(),
                book_count: 3,
                contains: false,
            },
        ];
        let mut bas_tree = Tree::new();
        let sheet = book_actions::build_book_actions_with_shelves(
            &mut bas_tree,
            &styles,
            &info,
            ActionStep::Shelves,
            &shelves,
            0,
        );
        bas_tree.set_root(sheet.root);
        let (bas_tree, _) = render_and_audit(
            "book_actions_shelves",
            "04_book_actions_shelves.png",
            bas_tree,
            false,
        );
        assert_tap_hits("book_actions_shelves", &bas_tree, ba_action::CREATE_SHELF);
        assert_tap_hits("book_actions_shelves", &bas_tree, ba_action::BACK_TO_MENU);
    });
}

#[test]
fn audit_05_selection_and_translate() {
    with_language("zh", || {
        let screen = ko2_screen();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let available = sheet::available_width(&styles, W as i32);

        // 5a. Selection toolbar
        let buttons = vec![
            SheetButton {
                label: "高亮".into(),
                action: 101,
                width: 140,
            },
            SheetButton {
                label: "笔记".into(),
                action: 102,
                width: 140,
            },
            SheetButton {
                label: "词典".into(),
                action: 103,
                width: 140,
            },
            SheetButton {
                label: "翻译".into(),
                action: 104,
                width: 140,
            },
            SheetButton {
                label: "复制".into(),
                action: 105,
                width: 140,
            },
        ];
        let mut sel_tree = Tree::new();
        let sel = selection::build(
            &mut sel_tree,
            &styles,
            "满纸荒唐言，一把辛酸泪",
            &buttons,
            available,
            SheetPlace::Bottom,
        );
        sel_tree.set_root(sel.root);
        let (sel_tree, _) = render_and_audit("selection", "05_selection.png", sel_tree, false);
        assert_tap_hits("selection", &sel_tree, 101);
        assert_tap_hits("selection", &sel_tree, 104);
        assert_tap_hits("selection", &sel_tree, 105);

        // 5b. Translate popup
        let tr_view = TranslateView {
            title: "翻译",
            original_label: "原文",
            original: "To be, or not to be, that is the question.",
            translation: Some("生存还是毁灭，这是一个值得考虑的问题。"),
            origin: Some("DeepL 翻译"),
            status: None,
            buttons: vec![
                SheetButton {
                    label: "复制译文".into(),
                    action: 201,
                    width: 180,
                },
                SheetButton {
                    label: "关闭".into(),
                    action: 202,
                    width: 140,
                },
            ],
        };
        let mut tr_tree = Tree::new();
        let tr_ui = translate::build(
            &mut tr_tree,
            &styles,
            &tr_view,
            available,
            SheetPlace::Bottom,
            520,
        );
        tr_tree.set_root(tr_ui.root);
        let (tr_tree, _) = render_and_audit("translate", "05_translate.png", tr_tree, false);
        assert_tap_hits("translate", &tr_tree, tr_action::PREV);
        assert_tap_hits("translate", &tr_tree, tr_action::NEXT);
        assert_tap_hits("translate", &tr_tree, 201);
        assert_tap_hits("translate", &tr_tree, 202);
    });
}

#[test]
fn audit_06_cloud_channels() {
    with_language("zh", || {
        let screen = ko2_screen();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);

        // 6a. Moyue / Readest Cloud panel
        let mut b1 = CloudBook::new("三体全集", "刘慈欣", "EPUB");
        b1.hash = "c1".into();
        b1.progress = Some((78, 100));
        b1.state = CloudBookState::Downloaded;
        b1.downloaded = true;

        let mut b2 = CloudBook::new("置身事内", "兰小欢", "EPUB");
        b2.hash = "c2".into();
        b2.state = CloudBookState::NotDownloaded;

        let cloud_books = vec![b1, b2];
        let cloud_view = CloudView {
            status: dummy_status(),
            signed_in: true,
            book_count: 12,
            local_books_count: 18,
            last_sync: Some("2026-12-11 21:30"),
            offline: false,
            filter: CloudFilter::All,
            loading: false,
            message: None,
            books: &cloud_books,
        };
        let moyue_panel = MoyuePanel {
            origin_label: "me.chen-cn.top",
            account_email: Some("reader@moyue.app"),
            quota: Some((450 * 1024 * 1024, 2 * 1024 * 1024 * 1024)),
            pair_code: None,
            pair_loading: false,
            pair_message: None,
            syncing: false,
        };
        with_moyue_channel(|| {
            let (tree, _) = CloudView::build_moyue_panel(
                &styles,
                &cloud_view,
                all_channels(),
                None,
                &moyue_panel,
            );
            let (tree, _) = render_and_audit("cloud_moyue", "06_cloud_moyue.png", tree, true);
            assert_tap_hits("cloud_moyue", &tree, cloud::action::SYNC);
        });

        // 6b. Readest Login
        let mut rl_state = ReadestLoginState::new();
        rl_state.email = "reader@moyue.app".into();
        rl_state.password = "secret123".into();
        rl_state.active_field = ReadestLoginField::Password;
        rl_state.keyboard.committed = rl_state.password.clone();
        let mut rl_tree = Tree::new();
        let root = readest_login::build_readest_login_screen(
            &mut rl_tree,
            &styles,
            &rl_state,
            &dummy_status(),
        );
        rl_tree.set_root(root);
        let (rl_tree, _) = render_and_audit("readest_login", "06_readest_login.png", rl_tree, true);
        assert_tap_hits("readest_login", &rl_tree, rl_action::BACK);
        assert_tap_hits("readest_login", &rl_tree, rl_action::SUBMIT);

        // 6c. Readest Status
        let rs_view = ReadestStatusView {
            status: dummy_status(),
            email: Some("reader@moyue.app"),
            last_sync: Some("2026-12-11 21:30"),
            pending_count: 2,
            is_syncing: false,
            message: None,
            auto_push: true,
            api_base: "https://api.readest.com",
            supabase_url: "https://supabase.readest.com",
            anon_key_masked: "eyJ...89ab",
            show_restore_default: false,
        };
        let mut rs_tree = Tree::new();
        let root = readest_status::build_readest_status_screen(&mut rs_tree, &styles, &rs_view);
        rs_tree.set_root(root);
        let (rs_tree, _) =
            render_and_audit("readest_status", "06_readest_status.png", rs_tree, true);
        assert_tap_hits("readest_status", &rs_tree, rs_action::BACK);
        assert_tap_hits("readest_status", &rs_tree, rs_action::SYNC_NOW);
        assert_tap_hits("readest_status", &rs_tree, rs_action::LOGOUT);

        // 6d. WeRead Login
        let mut wr_login_state = WereadLoginState::new();
        wr_login_state.stage = WereadLoginStage::Eink;
        wr_login_state.phase = WereadLoginPhase::Waiting;
        let gen = wr_login_state.generation;
        wr_login_state.set_code(gen, "https://weread.qq.com/qr/demo");
        let mut wrl_tree = Tree::new();
        let (root, _) = weread_login::build_weread_login_screen(
            &mut wrl_tree,
            &styles,
            &wr_login_state,
            &dummy_status(),
        );
        wrl_tree.set_root(root);
        let (wrl_tree, _) = render_and_audit("weread_login", "06_weread_login.png", wrl_tree, true);
        assert_tap_hits("weread_login", &wrl_tree, wr_login_action::BACK);
        assert_tap_hits("weread_login", &wrl_tree, wr_login_action::REFRESH);

        // 6e. WeRead Shelf
        let wr_books = vec![
            WereadBook {
                id: "w1".into(),
                title: "置身事内".into(),
                format: "EPUB".into(),
                progress: Some(31),
                finished: false,
                archive: false,
                secret: false,
                download: WereadDownloadState::NotDownloaded,
                cover: None,
            },
            WereadBook {
                id: "w2".into(),
                title: "长安的荔枝".into(),
                format: "EPUB".into(),
                progress: Some(100),
                finished: true,
                archive: true,
                secret: false,
                download: WereadDownloadState::Downloaded,
                cover: None,
            },
        ];
        let wr_view = WereadShelfView {
            status: dummy_status(),
            signed_in: true,
            book_count: 24,
            local_books_count: 18,
            last_sync: Some("刚刚"),
            filter: WereadFilter::All,
            loading: false,
            message: None,
            page: 0,
            books: &wr_books,
        };
        let mut text = text_engine();
        let (wrs_tree, _) = WereadShelfView::build_for_width_with_channels(
            &mut text,
            &styles,
            &wr_view,
            W as i32,
            all_channels(),
        );
        let (wrs_tree, _) = render_and_audit("weread_shelf", "06_weread_shelf.png", wrs_tree, true);
        assert_tap_hits("weread_shelf", &wrs_tree, wr_shelf_action::SYNC);

        // 6f. Jianguoyun Login
        let mut jgy_login = JianguoyunLoginState::new();
        jgy_login.email = "reader@nutstore.com".into();
        jgy_login.password = "app-pass".into();
        let mut jgyl_tree = Tree::new();
        let root = jianguoyun_login::build_jianguoyun_login_screen(
            &mut jgyl_tree,
            &styles,
            &jgy_login,
            &dummy_status(),
        );
        jgyl_tree.set_root(root);
        let (jgyl_tree, _) = render_and_audit(
            "jianguoyun_login",
            "06_jianguoyun_login.png",
            jgyl_tree,
            true,
        );
        assert_tap_hits("jianguoyun_login", &jgyl_tree, jgy_login_action::BACK);
        assert_tap_hits("jianguoyun_login", &jgyl_tree, jgy_login_action::SUBMIT);

        // 6g. Jianguoyun Shelf
        let jgy_entries = vec![
            JianguoyunEntry::folder("/books/文学", "文学"),
            JianguoyunEntry {
                path: "/books/人类简史.epub".into(),
                name: "人类简史.epub".into(),
                is_dir: false,
                size: 4_120_000,
                format: "EPUB".into(),
                download: JianguoyunDownloadState::Downloaded,
                reading: Some(JianguoyunReadingStatus::Reading { percent: 90 }),
                cover: None,
            },
        ];
        let jgy_view = JianguoyunShelfView {
            status: dummy_status(),
            configured: true,
            account: Some("reader@nutstore.com"),
            current_dir: "/books",
            book_count: 15,
            local_books_count: 18,
            last_sync: Some("21:20"),
            filter: JianguoyunFilter::All,
            loading: false,
            message: None,
            entries: &jgy_entries,
        };
        let mut text = text_engine();
        let (jgys_tree, _) = JianguoyunShelfView::build_for_width_with_channels(
            &mut text,
            &styles,
            &jgy_view,
            W as i32,
            all_channels(),
        );
        let (jgys_tree, _) = render_and_audit(
            "jianguoyun_shelf",
            "06_jianguoyun_shelf.png",
            jgys_tree,
            true,
        );
        assert_tap_hits("jianguoyun_shelf", &jgys_tree, jgy_shelf_action::SYNC);

        // 6h. Cloud BookSource Shelf
        let bs_sources = vec![
            SourceChoice {
                name: "笔趣阁书源",
                detail: "本地 · 小说",
                enabled: true,
                is_local: true,
            },
            SourceChoice {
                name: "起点精选",
                detail: "云端 · 精选",
                enabled: false,
                is_local: false,
            },
        ];
        let bs_rows = vec![
            BsRow {
                title: "诡秘之主".into(),
                source_name: "笔趣阁书源".into(),
                subtitle: "爱潜水的乌贼 · 西方奇幻 · 已完结".into(),
                buttons: vec![RowAction {
                    label: Msg::CloudDownload,
                    base: bs_action::DOWNLOAD,
                    active: true,
                }],
                cover: None,
            },
            BsRow {
                title: "凡人修仙传".into(),
                source_name: "起点精选".into(),
                subtitle: "忘语 · 仙侠 · 已下载".into(),
                buttons: vec![RowAction {
                    label: Msg::ZlibraryOpen,
                    base: bs_action::OPEN,
                    active: true,
                }],
                cover: None,
            },
        ];
        with_moyue_channel(|| {
            with_booksource_channel(true, || {
                with_zlibrary_channel(true, || {
                    let bs_shelf = BsShelf {
                        status: dummy_status(),
                        local_count: 18,
                        channels: all_channels(),
                        enabled_source_count: 1,
                        sources: &bs_sources,
                        show_source_picker: false,
                        source_picker_page: 0,
                        add_source: None,
                        download_modal: None,
                        query: "诡秘",
                        search_input: None,
                        rows: &bs_rows,
                        message: "",
                        page: 0,
                        pages: 3,
                    };
                    let bs_tree = booksource_shelf::build(&styles, ko2_size(), &bs_shelf);
                    let (bs_tree, _) =
                        render_and_audit("booksource_shelf", "06_booksource_shelf.png", bs_tree, true);
                    assert_tap_hits("booksource_shelf", &bs_tree, bs_action::OPEN_SOURCE_PICKER);
                    assert_tap_hits("booksource_shelf", &bs_tree, bs_action::ADD_SOURCE);
                    assert_tap_hits("booksource_shelf", &bs_tree, bs_action::DOWNLOAD);
                });
            });
        });

        // 6i. Z-Library Login
        let zl_form = ZLibraryLoginForm::with_email("reader@zlibrary.sk");
        with_moyue_channel(|| {
            with_booksource_channel(true, || {
                with_zlibrary_channel(true, || {
                    let zl_login_tree = zlibrary::build_with_chrome(
                        &styles,
                        ko2_size(),
                        &dummy_status(),
                        &ZLibraryView::Login(&zl_form),
                        Some(ZLibraryShelfChrome {
                            local_count: 18,
                            channels: all_channels(),
                        }),
                    );
                    let (zl_login_tree, _) = render_and_audit(
                        "zlibrary_login",
                        "06_zlibrary_login.png",
                        zl_login_tree,
                        true,
                    );
                    assert_tap_hits("zlibrary_login", &zl_login_tree, zl_action::LOGIN);
                });
            });
        });

        // 6j. Z-Library Browse (with pager)
        let zl_rows = vec![
            ZLibraryRow {
                title: "The Art of Computer Programming".into(),
                subtitle: "Donald E. Knuth · EPUB · 14.2 MB".into(),
                button: Some(ZlRowButton::Download),
                cover: None,
            },
            ZLibraryRow {
                title: "深入理解计算机系统".into(),
                subtitle: "Randal E. Bryant · PDF · 28.5 MB".into(),
                button: Some(ZlRowButton::Open),
                cover: None,
            },
        ];
        let zl_browse = ZLibraryBrowse {
            email: "reader@zlibrary.sk",
            entry: "z-library.sk",
            quota: Some((8, 10)),
            query: "计算机",
            search_input: None,
            busy: false,
            message: "",
            total: Some(42),
            rows: &zl_rows,
            page_label: "1 / 5",
            can_prev: false,
            can_next: true,
        };
        with_moyue_channel(|| {
            with_booksource_channel(true, || {
                with_zlibrary_channel(true, || {
                    let zl_browse_tree = zlibrary::build_with_chrome(
                        &styles,
                        ko2_size(),
                        &dummy_status(),
                        &ZLibraryView::Browse(zl_browse),
                        Some(ZLibraryShelfChrome {
                            local_count: 18,
                            channels: all_channels(),
                        }),
                    );
                    let (zl_browse_tree, _) = render_and_audit(
                        "zlibrary_browse",
                        "06_zlibrary_browse.png",
                        zl_browse_tree,
                        true,
                    );
                    assert_tap_hits("zlibrary_browse", &zl_browse_tree, zl_action::NEXT_PAGE);
                    assert_tap_hits("zlibrary_browse", &zl_browse_tree, zl_action::DOWNLOAD);
                });
            });
        });

        // 6k. Z-Library Search Keyboard
        let zl_search_input = ZLibrarySearchInput::new("计算机", true);
        let zl_search_browse = ZLibraryBrowse {
            email: "reader@zlibrary.sk",
            entry: "z-library.sk",
            quota: Some((8, 10)),
            query: "计算机",
            search_input: Some(&zl_search_input),
            busy: false,
            message: "",
            total: Some(42),
            rows: &zl_rows,
            page_label: "1 / 5",
            can_prev: false,
            can_next: true,
        };
        with_moyue_channel(|| {
            with_booksource_channel(true, || {
                with_zlibrary_channel(true, || {
                    let zl_search_tree = zlibrary::build_with_chrome(
                        &styles,
                        ko2_size(),
                        &dummy_status(),
                        &ZLibraryView::Browse(zl_search_browse),
                        Some(ZLibraryShelfChrome {
                            local_count: 18,
                            channels: all_channels(),
                        }),
                    );
                    let (zl_search_tree, _) = render_and_audit(
                        "zlibrary_search",
                        "06_zlibrary_search.png",
                        zl_search_tree,
                        true,
                    );
                    assert_tap_hits("zlibrary_search", &zl_search_tree, zl_action::SUBMIT_SEARCH);
                    assert_tap_hits("zlibrary_search", &zl_search_tree, zl_action::CLOSE_SEARCH);
                });
            });
        });
    });
}
