// SPDX-License-Identifier: AGPL-3.0-or-later
//!
//! Host-side geometry tests for the narrow panels.
//!
//! Two rules hold on every screen, at every size:
//!
//! * two controls on one line never overlap, and
//! * no control sticks out of the box that holds it.
//!
//! The panels are the five screen families the home screen is laid out for,
//! from the 6-inch Kindle 10 (600 x 800 at 167 DPI) to the 10-inch Scribe
//! (1860 x 2480 at 300 DPI), plus the 7-inch reference panel (1264 x 1680 at
//! 300 DPI), so a fix for one family cannot quietly break another.

use aristotle_i18n::{tr, Msg};
use aristotle_ui::geom::{Rect, Screen, Size};
use aristotle_ui::icons::Icon;
use aristotle_ui::keyboard::{self as keyboard, KeyboardState};
use aristotle_ui::layout_spec::{HomeSpec, LibrarySpec, MineSpec};
use aristotle_ui::screens::book_actions::{self as book_actions, ActionStep, BookActionInfo};
use aristotle_ui::screens::home::{
    self as home_screen, ClockStyle, ClockText, Home, HomeUi, Stats,
};
use aristotle_ui::screens::icon_button;
use aristotle_ui::screens::library::{
    self as library_screen, CoverMode, Filter, Item, LibraryLayout, Place, Shelf, StatusLine, View,
};
use aristotle_ui::screens::mine as mine_screen;
use aristotle_ui::screens::ota as ota_screen;
use aristotle_ui::screens::reader::{Reader, Settings};
use aristotle_ui::screens::scan::{self as scan_screen, ScanScreen, ScanState};
use aristotle_ui::screens::selection as selection_screen;
use aristotle_ui::screens::settings::{self as settings_screen, BatteryInfo, SystemView, Usb};
use aristotle_ui::screens::sheet::{self, Button};
use aristotle_ui::screens::time_settings::{TimeSettingsUi, TimeSettingsView};
use aristotle_ui::screens::toc as toc_screen;
use aristotle_ui::screens::translate as translate_screen;
use aristotle_ui::screens::typeset::{self as typeset_screen, TypesetView};
use aristotle_ui::screens::weread_shelf as weread_screen;
use aristotle_ui::text::{Align, FamilyId, FontData, Fonts, Paragraph, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{pages, Kind, Node, NodeId, Tree};
use aristotle_ui::ui::Ui;

type Panel = (&'static str, u32, u32, u16);

/// The panels the narrow-screen rules are checked on: one of every
/// `ScreenProfile`, plus the 7-inch reference panel.
const PANELS: [Panel; 5] = [
    ("kindle10-167", 600, 800, 167),
    ("pw2-212", 758, 1024, 212),
    ("pw4-300", 1072, 1448, 300),
    ("oasis2-300", 1264, 1680, 300),
    ("scribe-300", 1860, 2480, 300),
];

/// The panels the task asks for: the two narrow ones, the 6-inch high-DPI
/// one, the 7-inch one and the 10-inch one.
const CHECKED: [&str; 5] = [
    "kindle10-167",
    "pw2-212",
    "pw4-300",
    "oasis2-300",
    "scribe-300",
];

const LANGUAGES: [&str; 3] = ["zh", "en", "pl"];

fn status() -> StatusLine<'static> {
    StatusLine {
        clock: "21:38",
        battery: Some(0.82),
        charging: false,
    }
}

/// A text engine with the UI font, plus the CJK font when the host has one.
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

fn styles(screen: Screen) -> Styles {
    Styles::new(FamilyId(0)).with_density(screen.density)
}

/// The quotation the home screen shows in these tests: the first one of the
/// reference screenshot.
fn quote_sample() -> home_screen::quotes::QuoteItem {
    home_screen::quotes::QuoteItem {
        id: 1,
        text: "春江潮水连海平，海上明月共潮生。".into(),
        author: "张若虚".into(),
        source: "春江花月夜".into(),
        category: home_screen::quotes::QuoteCategory::Reading,
        is_original: false,
    }
}

/// What the clock card says on the reference day.
fn clock_text() -> ClockText {
    ClockText {
        time: "21:38".into(),
        date: "11月4日 星期三".into(),
        month_day: "11月4日".into(),
        weekday: "星期三".into(),
        lunar: "丙午年 九月廿六".into(),
        lunar_short: "九月廿六".into(),
        term: Some("立冬前三日".into()),
    }
}

/// The home screen of `screen`, with the statistics and the quotation under
/// the switches, laid out the way the app lays it out.
fn home_ui(screen: Screen, stats: bool, quote: bool, clock: ClockStyle) -> (Ui, HomeUi) {
    let size = Size::new(screen.width as i32, screen.height as i32);
    let st = styles(screen);
    let mut text = engine();
    let books = library_screen::sample_books();
    let q = quote_sample();
    let home = Home {
        status: status(),
        clock,
        clock_text: clock_text(),
        reading: books.first(),
        stats: stats.then_some(Stats {
            today_minutes: 23,
            streak_days: 5,
            week_hours: 3.2,
        }),
        recent: &books[1..],
        quote: quote.then_some(&q),
        pet: true,
        pet_kind: aristotle_ui::screens::home::pet::PetKind::FishingCat,
    };
    let (tree, ids) = HomeUi::build_for_size(&mut text, &st, &home, size);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    ids.place_pet(&mut ui.tree);
    (ui, ids)
}

/// The visible blocks of the home screen's content area, top to bottom: the
/// reading card, the statistics, the books opened lately and the quotation.
/// The gaps and the elastic spacers between them are left out.
fn home_blocks(ui: &Ui, ids: &HomeUi) -> Vec<Rect> {
    let tree = &ui.tree;
    let mut out: Vec<Rect> = tree
        .node(ids.content)
        .children
        .iter()
        .filter_map(|&id| {
            let node = tree.node(id);
            let rect = tree.rect(id);
            if node.flex > 0 || rect.is_empty() || !tree.is_visible(id) {
                return None;
            }
            let drawn = !node.children.is_empty() || matches!(node.kind, Kind::Text { .. });
            drawn.then_some(rect)
        })
        .collect();
    out.sort_by_key(|r| r.y);
    out
}

/// The finding a home screen raises with the geometry of its blocks: a block
/// that leaves the content area, a block that collapsed, or a gap between
/// two blocks wider than `max_gap`.
fn home_findings(ui: &Ui, ids: &HomeUi, screen: &str, max_gap: i32) -> Vec<String> {
    let mut out = Vec::new();
    let content = ui.tree.rect(ids.content);
    let blocks = home_blocks(ui, ids);
    if blocks.len() < 2 {
        out.push(format!(
            "{screen}\tblocks\tonly {} block(s) in the content area",
            blocks.len()
        ));
    }
    for (i, r) in blocks.iter().enumerate() {
        if r.is_empty() {
            out.push(format!("{screen}\tcollapsed\tblock {i} at {r:?}"));
        }
        if !content.contains_rect(r) {
            out.push(format!(
                "{screen}\toutside\tblock {i} {r:?} leaves the content {content:?}"
            ));
        }
    }
    for pair in blocks.windows(2) {
        let gap = pair[1].y - pair[0].bottom();
        if gap < 0 {
            out.push(format!(
                "{screen}\toverlap\tblocks {pair:?} overlap by {:?}",
                -gap
            ));
        }
        if gap > max_gap {
            out.push(format!(
                "{screen}\tgap\t{:?} and {:?} stand {gap} px apart (max {max_gap})",
                pair[0], pair[1]
            ));
        }
    }
    out
}

/// Every screen the rules are checked on, built for one panel.
fn screens(screen: Screen) -> Vec<(String, Ui)> {
    let size = Size::new(screen.width as i32, screen.height as i32);
    let st = styles(screen);
    let mut out: Vec<(String, Ui)> = Vec::new();

    // The home page, with its clock card, statistics and quotation.
    {
        let (ui, _ids) = home_ui(screen, true, true, ClockStyle::BigLunar);
        out.push(("home".into(), ui));
    }

    // The reader typeset sheet.
    {
        let mut tree = Tree::new();
        let view = TypesetView::default();
        let mut text = engine();
        let (root, _) =
            typeset_screen::build_typeset_screen_for_size(&mut tree, &mut text, &st, &view, size);
        tree.set_root(root);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("typeset".into(), ui));
    }

    // The reader page itself.
    {
        let mut text = engine();
        let settings = Settings {
            light: 0.0,
            ..Settings::default()
        };
        let (tree, _r) = Reader::build_for_size(
            &mut text,
            &st,
            [FamilyId(0), FamilyId(0), FamilyId(0)],
            settings,
            size,
        );
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("reader".into(), ui));
    }

    // The "mine" page.
    {
        let mut text = engine();
        let mine = mine_screen::sample(status());
        let (tree, _ids) = mine_screen::MineUi::build_for_size(&mut text, &st, &mine, size);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("mine".into(), ui));
    }

    // The software update page, with a package on its way.
    {
        let mut text = engine();
        let ota = ota_screen::Ota {
            status: status(),
            current_version: "0.3.2".into(),
            remote_version: Some("0.3.3".into()),
            stage: ota_screen::Stage::Downloading,
            percent: 42,
            downloaded_bytes: 5_600_000,
            total_bytes: Some(13_500_000),
            message: None,
        };
        let (tree, _ids) = ota_screen::OtaUi::build_for_size(&mut text, &st, &ota, size);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("ota".into(), ui));
    }

    // The software update page, with the package ready to install.
    {
        let mut text = engine();
        let ota = ota_screen::Ota {
            status: status(),
            current_version: "0.3.2".into(),
            remote_version: Some("0.3.3".into()),
            stage: ota_screen::Stage::ReadyToApply,
            percent: 100,
            downloaded_bytes: 13_500_000,
            total_bytes: Some(13_500_000),
            message: None,
        };
        let (tree, _ids) = ota_screen::OtaUi::build_for_size(&mut text, &st, &ota, size);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("ota-ready".into(), ui));
    }

    // The software update page, after a failure.
    {
        let mut text = engine();
        let ota = ota_screen::Ota {
            status: status(),
            current_version: "0.3.2".into(),
            remote_version: Some("0.3.3".into()),
            stage: ota_screen::Stage::Failed,
            percent: 0,
            downloaded_bytes: 0,
            total_bytes: Some(13_500_000),
            message: Some("The package's SHA-256 is 0000, expected aaaa".into()),
        };
        let (tree, _ids) = ota_screen::OtaUi::build_for_size(&mut text, &st, &ota, size);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("ota-failed".into(), ui));
    }

    // The settings page.
    {
        let mut text = engine();
        let view = SystemView {
            status: status(),
            light: Some((8, 20)),
            night: false,
            covers: CoverMode::Cards,
            sleep_minutes: Some(15),
            sleep_screen: 0,
            sleep_screen_cover: false,
            clippings: true,
            battery: Some(BatteryInfo {
                level: 0.82,
                charging: false,
                state: "Discharging",
                voltage_mv: 3950,
                temperature_c: 31,
            }),
            storage: Some((2 * 1024 * 1024 * 1024, 8 * 1024 * 1024 * 1024)),
            usb: Some(Usb::Storage { minutes_left: 12 }),
            sync: Some("21:30"),
            catalogs: 3,
            exit_message: None,
            clock_style: 0,
            home_stats: true,
            home_quote: true,
            home_pet: true,
            font: "Noto Sans SC",
            refresh_interval: 15,
            wifi_transfer: "off",
            account: Some("reader@example.com"),
            enable_readest: true,
            enable_weread: true,
            enable_jianguoyun: true,
            jianguoyun_account: Some("anna@example.com"),
            weread_readtime: false,
            weread_readtime_note: None,
            weread_notes: Some((2, 12, 4)),
            extra: Default::default(),
        };
        let (tree, _ids) = settings_screen::Settings::build_for_size(&mut text, &st, &view, size);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("settings".into(), ui));
    }

    // The library shelf, in its list layout.
    {
        let mut text = engine();
        let books = library_screen::sample_books();
        let items: Vec<Item> = books.iter().cloned().map(Item::Book).collect();
        let shelf = Shelf {
            place: Place::Home {
                view: View::Books,
                filter: Filter::All,
            },
            hero: None,
            items: &items,
            sort: "Recently opened",
            status: status(),
            covers: CoverMode::Cards,
            layout: LibraryLayout::List,
            local_books_count: books.len(),
        };
        let (tree, _ids) =
            library_screen::Library::build_shelf_for_size(&mut text, &st, &shelf, size);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("library".into(), ui));
    }

    // The WeRead shelf.
    {
        let mut text = engine();
        let books = vec![weread_book("Silent People", "EPUB", 0.43)];
        let view = weread_screen::WereadShelfView {
            status: status(),
            signed_in: true,
            book_count: books.len(),
            local_books_count: 128,
            last_sync: Some("21:30"),
            filter: weread_screen::WereadFilter::All,
            loading: false,
            message: None,
            page: 0,
            books: &books,
        };
        let (tree, shelf) =
            weread_screen::WereadShelfView::build_for_width(&mut text, &st, &view, size.w);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        shelf.sync(&mut ui.tree);
        out.push(("weread-shelf".into(), ui));
    }

    // The book actions sheet.
    {
        let mut tree = Tree::new();
        let info = BookActionInfo {
            id: "sample".into(),
            title: "Dream of the Red Chamber".into(),
            author: "Cao Xueqin".into(),
            path: "文学/红楼梦.epub".into(),
            full_path: "/mnt/us/books/dream.epub".into(),
            format: "EPUB".into(),
            size: "2.4 MB".into(),
            progress: 0.43,
            finished: false,
            unread: false,
            read_secs: 3600,
            start_date: Some("2026-11-01".into()),
            cover: None,
        };
        let sheet = book_actions::build_book_actions(&mut tree, &st, &info, ActionStep::Menu);
        tree.set_root(sheet.root);
        let mut ui = Ui::with_screen(tree, engine(), screen);
        ui.layout();
        out.push(("book-actions".into(), ui));
    }

    // The sheet of actions under a selection.
    {
        let mut tree = Tree::new();
        let mut text = engine();
        let st = styles(screen);
        let size = Size::new(screen.width as i32, screen.height as i32);
        let available = sheet::available_width(&st, size.w);
        let items = [
            (tr(Msg::ReaderHighlight), 1003),
            (tr(Msg::ReaderDictionary), 1005),
            (tr(Msg::ReaderGloss), 1006),
            (tr(Msg::ReaderTranslate), 1012),
            (tr(Msg::ReaderTranslateSentence), 1013),
            (tr(Msg::CommonCancel), 1008),
        ];
        let buttons: Vec<Button> = items
            .iter()
            .map(|(label, action)| Button::new(&mut text, &st, label, *action))
            .collect();
        let s = selection_screen::build(
            &mut tree,
            &st,
            tr(Msg::ReaderSelection),
            &buttons,
            available,
            sheet::Place::Bottom,
        );
        tree.set_root(s.root);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("selection".into(), ui));
    }

    // The translation sheet, with a translation in it.
    {
        let mut tree = Tree::new();
        let mut text = engine();
        let st = styles(screen);
        let size = Size::new(screen.width as i32, screen.height as i32);
        let available = sheet::available_width(&st, size.w);
        let close = Button::new(&mut text, &st, tr(Msg::CommonClose), 1008);
        let view = translate_screen::TranslateView {
            title: tr(Msg::ReaderTranslateTitle),
            original_label: tr(Msg::ReaderTranslateOriginal),
            original: "The quick brown fox jumps over the lazy dog.",
            translation: Some("敏捷的棕色狐狸跳过懒狗。"),
            origin: Some("Edge"),
            status: None,
            buttons: vec![close],
        };
        let sheet = translate_screen::build(
            &mut tree,
            &st,
            &view,
            available,
            sheet::Place::Bottom,
            typeset_screen::unified_sheet_height(size.h),
        );
        tree.set_root(sheet.root);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("translate".into(), ui));
    }

    // The dictionary popup: five buttons and the pager.
    {
        let mut tree = Tree::new();
        let mut text = engine();
        let st = styles(screen);
        let size = Size::new(screen.width as i32, screen.height as i32);
        let available = sheet::available_width(&st, size.w);
        let items = [
            (tr(Msg::ReaderUnhighlight), 1004),
            (tr(Msg::CommonMore), 1010),
            (tr(Msg::ReaderTranslate), 1012),
            (tr(Msg::ReaderTranslateSentence), 1013),
            (tr(Msg::CommonClose), 1008),
        ];
        let buttons: Vec<Button> = items
            .iter()
            .map(|(label, action)| Button::new(&mut text, &st, label, *action))
            .collect();
        let prev = icon_button(&mut tree, Icon::ChevronLeft, 40, 1001);
        let pager = tree.label("", st.small());
        let next = icon_button(&mut tree, Icon::ChevronRight, 40, 1002);
        let foot = sheet::foot(&mut tree, &st, &buttons, available, vec![prev, pager, next]);
        let mut para = Paragraph::plain("mori".to_string(), st.title(), Align::Left);
        para.style.max_lines = Some(1);
        let title = tree.text(para);
        let title = tree.add(Node::column(0).flex(1), [title]);
        let head = tree.add(Node::row(10), [title]);
        let head = tree.fixed(None, Some(aristotle_ui::geom::MIN_TARGET), Some(head));
        let sense = tree.label("The root of the tree.", st.item_regular());
        let body = tree.add(pages(8), [sense]);
        let content = sheet::content(&mut tree, vec![head, body, foot]);
        let content = tree.add(Node::column(0).flex(1), [content]);
        let s = sheet::layer(
            &mut tree,
            content,
            sheet::Place::Bottom,
            Some(typeset_screen::unified_sheet_height(size.h)),
        );
        tree.set_root(s.root);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("dict-popup".into(), ui));
    }

    // The table of contents, with one group open.
    {
        let mut tree = Tree::new();
        let contents = toc_contents();
        let l = toc_screen::build(&mut tree, &st, &contents, "目录", "这本书没有目录。");
        tree.set_root(l.root);
        let mut ui = Ui::with_screen(tree, engine(), screen);
        ui.layout();
        l.sync(&mut ui.tree);
        ui.layout();
        out.push(("toc".into(), ui));
    }

    // The empty library onboarding screen (with all cloud channels visible).
    {
        let mut text = engine();
        let scan = ScanScreen {
            status: status(),
            state: ScanState::Empty,
            local_books_count: 0,
        };
        let (tree, _ids) = scan_screen::ScanUi::build_with_channels_for_size(
            &mut text,
            &st,
            &scan,
            library_screen::ChannelVisibility {
                readest: true,
                weread: true,
                jianguoyun: true,
            },
            size,
        );
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        out.push(("scan-empty".into(), ui));
    }

    // The time & timezone settings screen.
    {
        let mut text = engine();
        let view = TimeSettingsView {
            status: status(),
            now_display: "2026-11-25  10:30",
            clock_24h: true,
            auto_sync: true,
            timezone_id: "Asia/Shanghai",
            syncing: false,
            message: None,
        };
        let (tree, ids) = TimeSettingsUi::build(&mut text, &st, &view);
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        ids.sync_pager(&mut ui.tree);
        out.push(("time-settings".into(), ui));
    }

    out
}

/// A book with three chapters, the second one holding two sections: the
/// reader is in one of the sections, so that group is open.
fn toc_contents() -> toc_screen::Contents {
    let entry = |title: &str, depth: usize, index: usize| toc_screen::Entry {
        title: title.into(),
        depth,
        index,
        page: Some(index * 12),
    };
    toc_screen::Contents::new(
        vec![
            entry("第一章 起始", 0, 0),
            entry("第二章 展开的组", 0, 1),
            entry("第二节 子目录", 1, 2),
            entry("第三节 子目录", 1, 3),
            entry("第三章 折叠的组", 0, 4),
        ],
        Some(2),
    )
}

fn weread_book(title: &str, format: &str, progress: f64) -> weread_screen::WereadBook {
    weread_screen::WereadBook {
        id: title.to_string(),
        title: title.to_string(),
        format: format.to_string(),
        progress: Some((progress * 100.0) as i64),
        finished: false,
        archive: false,
        secret: false,
        download: weread_screen::WereadDownloadState::NotDownloaded,
        cover: None,
    }
}

// -----------------------------------------------------------------------------
// The core pages of UI-P1: library grid, mine, typeset and settings
// -----------------------------------------------------------------------------

/// A library shelf in the grid layout, the way the app builds it.
fn grid_ui(screen: Screen) -> (Ui, library_screen::Library) {
    let size = Size::new(screen.width as i32, screen.height as i32);
    let st = styles(screen);
    let mut text = engine();
    let books = library_screen::sample_books();
    let items: Vec<Item> = books.iter().cloned().map(Item::Book).collect();
    let shelf = Shelf {
        place: Place::Home {
            view: View::Books,
            filter: Filter::All,
        },
        hero: None,
        items: &items,
        sort: "Recently opened",
        status: status(),
        covers: CoverMode::Cards,
        layout: LibraryLayout::Grid,
        local_books_count: books.len(),
    };
    let (tree, lib) = library_screen::Library::build_shelf_for_size(&mut text, &st, &shelf, size);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    lib.sync(&mut ui.tree);
    (ui, lib)
}

fn mine_ui(screen: Screen) -> (Ui, mine_screen::MineUi) {
    let size = Size::new(screen.width as i32, screen.height as i32);
    let st = styles(screen);
    let mut text = engine();
    let mine = mine_screen::sample(status());
    let (tree, ids) = mine_screen::MineUi::build_for_size(&mut text, &st, &mine, size);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    (ui, ids)
}

fn typeset_ui(screen: Screen) -> Ui {
    let size = Size::new(screen.width as i32, screen.height as i32);
    let st = styles(screen);
    let mut text = engine();
    let mut tree = Tree::new();
    let view = TypesetView::default();
    let (root, _) =
        typeset_screen::build_typeset_screen_for_size(&mut tree, &mut text, &st, &view, size);
    tree.set_root(root);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    ui
}

fn settings_ui(screen: Screen) -> (Ui, settings_screen::Settings) {
    let size = Size::new(screen.width as i32, screen.height as i32);
    let st = styles(screen);
    let mut text = engine();
    let view = SystemView {
        status: status(),
        light: Some((8, 24)),
        night: false,
        covers: CoverMode::Cards,
        sleep_minutes: Some(15),
        sleep_screen: 4,
        sleep_screen_cover: false,
        clippings: true,
        battery: Some(BatteryInfo {
            level: 0.82,
            charging: false,
            state: "Discharging",
            voltage_mv: 3950,
            temperature_c: 31,
        }),
        storage: Some((2 * 1024 * 1024 * 1024, 8 * 1024 * 1024 * 1024)),
        usb: Some(Usb::Storage { minutes_left: 12 }),
        sync: Some("21:30"),
        catalogs: 3,
        exit_message: None,
        clock_style: 0,
        home_stats: true,
        home_quote: true,
        home_pet: true,
        font: "Noto Sans SC",
        refresh_interval: 15,
        wifi_transfer: "off",
        account: Some("reader@example.com"),
        enable_readest: true,
        enable_weread: true,
        enable_jianguoyun: true,
        jianguoyun_account: Some("anna@example.com"),
        weread_readtime: false,
        weread_readtime_note: None,
        weread_notes: Some((2, 12, 4)),
        extra: Default::default(),
    };
    let (tree, ids) = settings_screen::Settings::build_for_size(&mut text, &st, &view, size);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    ids.sync(&mut ui.tree);
    (ui, ids)
}

/// Visible controls and text that were laid out at zero size: the layout
/// collapsed somewhere above them.
fn collapsed_findings(ui: &Ui, screen: &str) -> Vec<String> {
    let tree = &ui.tree;
    let mut parents = vec![None; tree.len()];
    for i in 0..tree.len() {
        for &child in &tree.node(NodeId(i as u32)).children {
            parents[child.0 as usize] = Some(NodeId(i as u32));
        }
    }
    fn shown(tree: &Tree, parents: &[Option<NodeId>], id: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(node) = at {
            if !tree.is_visible(node) {
                return false;
            }
            at = parents[node.0 as usize];
        }
        true
    }
    let mut out = Vec::new();
    for i in 0..tree.len() {
        let id = NodeId(i as u32);
        if !shown(tree, &parents, id) {
            continue;
        }
        let node = tree.node(id);
        let drawn = node.action.is_some()
            || match &node.kind {
                Kind::Text { para, .. } => para.spans.iter().any(|s| !s.text.trim().is_empty()),
                _ => false,
            };
        if drawn && tree.rect(id).is_empty() {
            out.push(format!("{screen}\tcollapsed\t{}", name(tree, id)));
        }
    }
    out
}

fn node_with_action(ui: &Ui, action: u32) -> Option<NodeId> {
    (0..ui.tree.len())
        .map(|i| NodeId(i as u32))
        .find(|id| ui.tree.node(*id).action == Some(action) && !ui.tree.rect(*id).is_empty())
}

// -----------------------------------------------------------------------------
// The checks
// -----------------------------------------------------------------------------

/// What a node is called in a finding.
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

/// True when two rectangles stand on the same line: their vertical spans
/// overlap by more than half of the shorter one.
fn same_line(a: &Rect, b: &Rect) -> bool {
    let top = a.y.max(b.y);
    let bottom = a.bottom().min(b.bottom());
    if bottom <= top {
        return false;
    }
    let overlap = bottom - top;
    let shorter = a.h.min(b.h).max(1);
    overlap * 2 >= shorter
}

/// The nodes that are controls or labels: the things a finger has to hit and
/// the eye has to read.
fn is_control(tree: &Tree, id: NodeId) -> bool {
    let node = tree.node(id);
    node.action.is_some() || matches!(node.kind, Kind::Text { .. })
}

/// Findings for one screen: overlapping controls on one line, and controls
/// that stick out of the box that holds them.
fn findings(ui: &Ui, screen: &str) -> Vec<String> {
    let tree = &ui.tree;
    let mut out = Vec::new();
    let Some(root) = tree.root() else {
        return out;
    };

    // Overlapping siblings.
    fn walk(tree: &Tree, id: NodeId, screen: &str, out: &mut Vec<String>) {
        let node = tree.node(id);
        // A stack puts its children on top of each other on purpose.
        let stacked = matches!(node.kind, Kind::Stack);
        let children: Vec<NodeId> = node
            .children
            .iter()
            .copied()
            .filter(|&c| tree.is_visible(c))
            .collect();
        if !stacked {
            for (i, &a) in children.iter().enumerate() {
                for &b in children.iter().skip(i + 1) {
                    if !is_control(tree, a) || !is_control(tree, b) {
                        continue;
                    }
                    let ra = tree.rect(a);
                    let rb = tree.rect(b);
                    if ra.is_empty() || rb.is_empty() {
                        continue;
                    }
                    if !same_line(&ra, &rb) {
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
        }
        for &child in &children {
            walk(tree, child, screen, out);
        }
    }
    walk(tree, root, screen, &mut out);

    // Controls on the panel.
    let panel = Rect::new(0, 0, ui.bounds().w, ui.bounds().h);
    fn panel_walk(tree: &Tree, id: NodeId, panel: &Rect, screen: &str, out: &mut Vec<String>) {
        let node = tree.node(id);
        let rect = tree.rect(id);
        if node.action.is_some() && !rect.is_empty() && !panel.contains_rect(&rect) {
            out.push(format!(
                "{screen}\tpanel\t{} {rect:?} leaves the panel {panel:?}",
                name(tree, id)
            ));
        }
        for &child in &node.children {
            panel_walk(tree, child, panel, screen, out);
        }
    }
    panel_walk(tree, root, &panel, screen, &mut out);

    // Controls outside the box that holds them.
    fn bounds_walk(
        tree: &Tree,
        id: NodeId,
        parent: Option<Rect>,
        screen: &str,
        out: &mut Vec<String>,
    ) {
        let node = tree.node(id);
        let rect = tree.rect(id);
        if node.action.is_some() && !rect.is_empty() {
            if let Some(parent) = parent {
                if !parent.contains_rect(&rect) {
                    out.push(format!(
                        "{screen}\toutside\t{} {rect:?} leaves its box {parent:?}",
                        name(tree, id)
                    ));
                }
            }
        }
        for &child in &node.children {
            bounds_walk(tree, child, Some(rect), screen, out);
        }
    }
    bounds_walk(tree, root, None, screen, &mut out);

    // Text that does not fit the box it is drawn in. A word longer than its
    // box cannot be broken, so it is drawn over its neighbour.
    fn text_walk(
        tree: &Tree,
        id: NodeId,
        parent: Option<Rect>,
        screen: &str,
        out: &mut Vec<String>,
    ) {
        if !tree.is_visible(id) {
            return;
        }
        let node = tree.node(id);
        let rect = tree.rect(id);
        if let Kind::Text { cache, .. } = &node.kind {
            if let (Some((_, layout)), Some(parent)) = (cache, parent) {
                if !layout.lines.is_empty()
                    && !parent.is_empty()
                    && layout.width > parent.w as f32 + 0.5
                {
                    let text: String = match &node.kind {
                        Kind::Text { para, .. } => {
                            para.spans.iter().map(|s| s.text.as_str()).collect()
                        }
                        _ => String::new(),
                    };
                    out.push(format!(
                        "{screen}\ttext\t{text:?} is {} wide in a box {} wide",
                        layout.width.ceil(),
                        parent.w
                    ));
                }
            }
        }
        for &child in &node.children {
            text_walk(tree, child, Some(rect), screen, out);
        }
    }
    text_walk(tree, root, None, screen, &mut out);

    out
}

#[test]
fn narrow_panels_have_no_overlapping_controls() {
    let mut all = Vec::new();
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (name, w, h, dpi) in PANELS {
                if !CHECKED.contains(&name) {
                    continue;
                }
                let screen = Screen::new(w, h, dpi).unwrap();
                for (screen_name, ui) in screens(screen) {
                    for finding in findings(&ui, &format!("{name}/{lang}/{screen_name}")) {
                        all.push(finding);
                    }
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

#[test]
fn landscape_ko2_has_no_overlapping_or_offscreen_controls() {
    let mut all = Vec::new();
    aristotle_i18n::with_language("zh", || {
        let screen = Screen::new(1680, 1264, 300).unwrap();
        let size = Size::new(1680, 1264);
        let st = styles(screen);
        for (screen_name, ui) in screens(screen) {
            for finding in findings(&ui, &format!("ko2-landscape/zh/{screen_name}")) {
                all.push(finding);
            }
        }
        // Also audit Home (with clock + reading + stats + recent + quote) and Library Grid.
        {
            let mut text = engine();
            let books = library_screen::sample_books();
            let quote = aristotle_ui::screens::home::quotes::QuoteItem {
                id: 1,
                text: "春江潮水连海平，海上明月共潮生。".into(),
                author: "张若虚".into(),
                source: "春江花月夜".into(),
                category: aristotle_ui::screens::home::quotes::QuoteCategory::Reading,
                is_original: false,
            };
            let home = aristotle_ui::screens::home::Home {
                status: status(),
                clock: aristotle_ui::screens::home::ClockStyle::default(),
                clock_text: aristotle_ui::screens::home::ClockText {
                    time: "19:35".into(),
                    date: "2026年11月24日".into(),
                    month_day: "11月24日".into(),
                    weekday: "星期二".into(),
                    lunar: "农历十月十五".into(),
                    lunar_short: "十月十五".into(),
                    term: None,
                },
                reading: books.first(),
                stats: Some(aristotle_ui::screens::home::Stats {
                    today_minutes: 15,
                    streak_days: 3,
                    week_hours: 2.5,
                }),
                recent: &books,
                quote: Some(&quote),
                pet: true,
                pet_kind: aristotle_ui::screens::home::pet::PetKind::FishingCat,
            };
            let (tree, _ids) =
                aristotle_ui::screens::home::HomeUi::build_for_size(&mut text, &st, &home, size);
            let mut ui = Ui::with_screen(tree, text, screen);
            ui.layout();
            for finding in findings(&ui, "ko2-landscape/zh/home") {
                all.push(finding);
            }
        }
        {
            let mut text = engine();
            let books = library_screen::sample_books();
            let items: Vec<Item> = books.iter().cloned().map(Item::Book).collect();
            let shelf = Shelf {
                place: Place::Home {
                    view: View::Books,
                    filter: Filter::All,
                },
                hero: None,
                items: &items,
                sort: "Recently opened",
                status: status(),
                covers: CoverMode::Cards,
                layout: LibraryLayout::Grid,
                local_books_count: books.len(),
            };
            let (tree, _ids) =
                library_screen::Library::build_shelf_for_size(&mut text, &st, &shelf, size);
            let mut ui = Ui::with_screen(tree, text, screen);
            ui.layout();
            for finding in findings(&ui, "ko2-landscape/zh/library-grid") {
                all.push(finding);
            }
        }
    });
    assert!(
        all.is_empty(),
        "{} landscape finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The widest vertical gap the default home screen may show between two
/// blocks, in native pixels.
fn max_home_gap(name: &str) -> i32 {
    match name {
        // The 10-inch page may breathe more than a 6-inch one, but not the
        // 861 px dead band it had.
        "scribe-300" => 240,
        _ => 80,
    }
}

/// The five screen families, portrait, with the default home screen: no
/// block leaves the content area, no two blocks overlap, and the gaps stay
/// inside the budget of the family. The quotation of a Paperwhite 3 lands
/// on the normal bottom margin instead of floating above a dead band.
#[test]
fn the_home_fits_every_screen_family() {
    let mut all = Vec::new();
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (name, w, h, dpi) in PANELS {
                let screen = Screen::new(w, h, dpi).unwrap();
                let (ui, ids) = home_ui(screen, true, true, ClockStyle::BigLunar);
                let label = format!("{name}/{lang}/home");
                all.extend(findings(&ui, &label));
                all.extend(home_findings(&ui, &ids, &label, max_home_gap(name)));

                // The quotation sits on the normal bottom margin above the
                // navigation bar, not somewhere in the middle of the page.
                let spec = HomeSpec::for_size(Size::new(w as i32, h as i32), screen.density);
                let nav = ui.tree.rect(ids.nav);
                let last = *home_blocks(&ui, &ids)
                    .last()
                    .expect("the quotation is the last block");
                let margin = nav.y - last.bottom();
                let want = screen.density.px(spec.bottom_pad);
                if (margin - want).abs() > 1 {
                    all.push(format!(
                        "{label}\tbottom\tthe quotation is {margin} px above the bar, want {want}"
                    ));
                }
            }
        });
    }
    assert!(
        all.is_empty(),
        "{} home finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The default home screen plus every switch: no statistics, no quotation,
/// neither, and no clock card. No block may leave the content area or
/// collapse, at any of the five sizes.
#[test]
fn the_home_keeps_its_blocks_with_every_switch() {
    let variants = [
        (true, true, ClockStyle::BigLunar, "default"),
        (false, true, ClockStyle::BigLunar, "no-stats"),
        (true, false, ClockStyle::BigLunar, "no-quote"),
        (false, false, ClockStyle::BigLunar, "no-stats-no-quote"),
        (true, true, ClockStyle::Off, "clock-off"),
        (true, true, ClockStyle::Line, "clock-line"),
        (true, true, ClockStyle::BigWeek, "clock-week"),
    ];
    let mut all = Vec::new();
    aristotle_i18n::with_language("zh", || {
        for (name, w, h, dpi) in PANELS {
            let screen = Screen::new(w, h, dpi).unwrap();
            for (stats, quote, clock, variant) in variants {
                let (ui, ids) = home_ui(screen, stats, quote, clock);
                let label = format!("{name}/zh/home-{variant}");
                all.extend(findings(&ui, &label));
                // The switch variants only have to stay inside the page; the
                // gap budget is the default screen's rule.
                all.extend(home_findings(&ui, &ids, &label, i32::MAX));
            }
        }
    });
    assert!(
        all.is_empty(),
        "{} home switch finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The same five families held sideways: every card and the navigation bar
/// fit the shorter page, with no overlap and nothing off the panel.
#[test]
fn the_home_fits_every_screen_family_sideways() {
    let mut all = Vec::new();
    aristotle_i18n::with_language("zh", || {
        for (name, w, h, dpi) in PANELS {
            let screen = Screen::new(h, w, dpi).unwrap();
            let (ui, ids) = home_ui(screen, true, true, ClockStyle::BigLunar);
            let label = format!("{name}-landscape/zh/home");
            all.extend(findings(&ui, &label));
            all.extend(home_findings(&ui, &ids, &label, i32::MAX));
            // The content area must end above the navigation bar.
            let nav = ui.tree.rect(ids.nav);
            let content = ui.tree.rect(ids.content);
            if content.bottom() > nav.y {
                all.push(format!(
                    "{label}\tbottom\tthe content {content:?} runs under the bar at {}",
                    nav.y
                ));
            }
        }
    });
    assert!(
        all.is_empty(),
        "{} landscape home finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The four core pages of UI-P1 on the five panels: no control overlaps its
/// neighbour, leaves its box or the panel, no text runs over its box, and
/// nothing collapses.
#[test]
fn the_core_pages_hold_every_panel() {
    let mut all = Vec::new();
    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (name, w, h, dpi) in PANELS {
                let screen = Screen::new(w, h, dpi).unwrap();
                let label = |page: &str| format!("{name}/{lang}/{page}");
                let (ui, _lib) = grid_ui(screen);
                all.extend(findings(&ui, &label("library-grid")));
                all.extend(collapsed_findings(&ui, &label("library-grid")));
                let (ui, _mine) = mine_ui(screen);
                all.extend(findings(&ui, &label("mine")));
                all.extend(collapsed_findings(&ui, &label("mine")));
                let ui = typeset_ui(screen);
                all.extend(findings(&ui, &label("typeset")));
                all.extend(collapsed_findings(&ui, &label("typeset")));
                let (ui, ids) = settings_ui(screen);
                let (_, pages) = ui.tree.page(ids.list);
                all.extend(findings(&ui, &label("settings")));
                all.extend(collapsed_findings(&ui, &label("settings")));
                for page in 1..pages {
                    // Rebuild the page and audit it too.
                    let (mut page_ui, page_ids) = settings_ui(screen);
                    page_ui.tree.set_page(page_ids.list, page);
                    page_ui.layout();
                    page_ids.sync(&mut page_ui.tree);
                    let page_label = label(&format!("settings-p{page}"));
                    all.extend(findings(&page_ui, &page_label));
                    all.extend(collapsed_findings(&page_ui, &page_label));
                }
            }
        });
    }
    assert!(
        all.is_empty(),
        "{} core-page finding(s):\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The library grid holds the number of columns its family asks for, and the
/// Paperwhite 3's gutter converges instead of the 167 px ditch a fixed card
/// used to leave. The last row keeps air above the pager.
#[test]
fn the_library_grid_follows_its_spec() {
    for (name, w, h, dpi) in PANELS {
        let screen = Screen::new(w, h, dpi).unwrap();
        let size = Size::new(w as i32, h as i32);
        let spec = LibrarySpec::for_size(size, screen.density);
        let available = w as i32 - 2 * screen.density.px(90);
        let grid = spec.grid(available, false);
        assert_eq!(
            grid.columns, spec.columns,
            "{name}: the page shows {} columns, the spec asks for {}",
            grid.columns, spec.columns
        );

        let (ui, lib) = grid_ui(screen);
        let visible: Vec<Rect> = lib
            .rows
            .iter()
            .map(|id| ui.tree.rect(*id))
            .filter(|r| !r.is_empty())
            .collect();
        let first_y = visible.iter().map(|r| r.y).min().expect("a first row");
        let mut first: Vec<Rect> = visible.iter().copied().filter(|r| r.y == first_y).collect();
        first.sort_by_key(|r| r.x);
        assert_eq!(
            first.len(),
            grid.columns,
            "{name}: {} covers on the first row, want {}",
            first.len(),
            grid.columns
        );

        for pair in first.windows(2) {
            let gap = pair[1].x - pair[0].right();
            let max_gap = screen.density.px(spec.max_gap);
            assert!(
                gap <= max_gap,
                "{name}: columns stand {gap} px apart (max {max_gap})"
            );
            assert!(gap >= 1, "{name}: covers touch: {pair:?}");
        }
        // The page stays inside the grid area and clear of the pager.
        let list = ui.tree.rect(lib.list);
        assert!(
            visible.iter().all(|r| list.contains_rect(r)),
            "{name}: a cover leaves the grid area {list:?}"
        );
        let jump = node_with_action(&ui, library_screen::action::JUMP)
            .map(|id| ui.tree.rect(id))
            .expect("the pager");
        let bottom = visible.iter().map(|r| r.bottom()).max().unwrap();
        assert!(
            jump.y - bottom >= screen.density.px(8),
            "{name}: the grid ends {} px above the pager",
            jump.y - bottom
        );

        // The Paperwhite 3 and 4 keep two rows on a page, six covers.
        if name == "pw4-300" {
            let rows = visible
                .iter()
                .map(|r| r.y)
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            assert_eq!(rows, 2, "pw4-300: {rows} rows of covers on the page");
        }
    }
}

/// Every settings control keeps the smallest finger-sized button on the
/// Kindle 10, whose 167 DPI panel used to leave the frontlight and warmth
/// steppers at 35 x 40 native pixels.
#[test]
fn the_kindle10_settings_controls_are_touch_targets() {
    aristotle_i18n::with_language("zh", || {
        let screen = Screen::new(600, 800, 167).unwrap();
        let (ui, ids) = settings_ui(screen);
        let (_, pages) = ui.tree.page(ids.list);
        let min = screen.density.px(64);
        let mut findings = Vec::new();
        for page in 0..pages {
            let (mut ui, page_ids) = settings_ui(screen);
            ui.tree.set_page(page_ids.list, page);
            ui.layout();
            page_ids.sync(&mut ui.tree);
            for i in 0..ui.tree.len() {
                let id = NodeId(i as u32);
                let Some(action) = ui.tree.node(id).action else {
                    continue;
                };
                let r = ui.tree.rect(id);
                if r.is_empty() {
                    continue;
                }
                if r.w < min || r.h < min {
                    findings.push(format!(
                        "page {page}: action {action} is {}x{} (min {min})",
                        r.w, r.h
                    ));
                }
            }
        }
        assert!(
            findings.is_empty(),
            "{} settings target(s) too small:\n{}",
            findings.len(),
            findings.join("\n")
        );
    });
}

/// The 10-inch "mine" page spends its height on taller rows instead of
/// collecting it in one white band above the foot: the band falls from the
/// 668 px it had to at most 280 px, and the rows stay full touch targets.
#[test]
fn the_scribe_mine_leaves_no_white_band_above_the_foot() {
    let screen = Screen::new(1860, 2480, 300).unwrap();
    let (ui, ids) = mine_ui(screen);
    let foot = node_with_action(&ui, mine_screen::action::RETURN_KINDLE)
        .map(|id| ui.tree.rect(id))
        .expect("the foot button");
    let last = ids
        .rows
        .iter()
        .map(|id| ui.tree.rect(*id))
        .filter(|r| !r.is_empty())
        .max_by_key(|r| r.bottom())
        .expect("entry rows");
    let band = foot.y - last.bottom();
    assert!(
        band >= 0 && band <= screen.density.px(280),
        "scribe: {band} px of white paper above the foot"
    );
    let spec = MineSpec::for_size(
        Size::new(screen.width as i32, screen.height as i32),
        screen.density,
    );
    assert_eq!(spec.stats_columns, 4, "scribe: four statistics in a row");
    assert!(
        spec.fill_entries,
        "scribe: the entries take the spare height"
    );
    let min_row = screen.density.px(MINE_ROW_MIN);
    for id in &ids.rows {
        let r = ui.tree.rect(*id);
        assert!(r.h >= min_row, "scribe: entry row {r:?} is too short");
        assert!(
            r.bottom() <= foot.y,
            "scribe: entry row {r:?} runs under the foot at {}",
            foot.y
        );
    }
}

/// The smallest entry row of the "mine" page, in reference pixels.
const MINE_ROW_MIN: i32 = 106;

/// The Kindle 10's 167 DPI candidate bar used to lay its keys out at their
/// natural 28 x 36 px, under the 36 px touch target. Every candidate that
/// opens the IME now keeps a floor of 64 reference pixels on both axes.
#[test]
fn the_kindle10_candidate_keys_are_touch_targets() {
    aristotle_i18n::with_language("zh", || {
        let screen = Screen::new(600, 800, 167).unwrap();
        let st = styles(screen);
        let mut state = KeyboardState::new();
        for c in "hong".chars() {
            state.press_key(c);
        }
        let mut tree = Tree::new();
        let root = keyboard::build_keyboard(&mut tree, &st, &state, "搜索");
        tree.set_root(root);
        let text = engine();
        let mut ui = Ui::with_screen(tree, text, screen);
        ui.layout();
        let min = screen.density.px(64);
        let mut count = 0;
        let mut findings = Vec::new();
        for i in 0..ui.tree.len() {
            let id = NodeId(i as u32);
            let Some(action) = ui.tree.node(id).action else {
                continue;
            };
            if !(keyboard::action::CAND_BASE
                ..keyboard::action::CAND_BASE + KeyboardState::DEFAULT_CANDS_PER_PAGE as u32 * 2)
                .contains(&action)
            {
                continue;
            }
            count += 1;
            let r = ui.tree.rect(id);
            if r.w < min || r.h < min {
                findings.push(format!("action {action} is {}x{} (min {min})", r.w, r.h));
            }
        }
        assert!(count > 0, "no candidate key was laid out");
        assert!(
            findings.is_empty(),
            "{} candidate key(s) too small:\n{}",
            findings.len(),
            findings.join("\n")
        );
    });
}

/// The two six-inch low/mid-DPI profiles use a 3 x 2 grid (six books per
/// page), matching the 6-inch high-DPI profile.
#[test]
fn the_narrow_library_shows_two_rows_of_three() {
    for (name, w, h, dpi) in PANELS {
        if name != "kindle10-167" && name != "pw2-212" {
            continue;
        }
        let screen = Screen::new(w, h, dpi).unwrap();
        let (ui, lib) = grid_ui(screen);
        let visible: Vec<Rect> = lib
            .rows
            .iter()
            .map(|id| ui.tree.rect(*id))
            .filter(|r| !r.is_empty())
            .collect();
        assert_eq!(
            visible.len(),
            6,
            "{name}: {} covers on one page, want 6",
            visible.len()
        );
        let rows: std::collections::BTreeSet<i32> = visible.iter().map(|r| r.y).collect();
        assert_eq!(
            rows.len(),
            2,
            "{name}: {} rows of covers, want 2",
            rows.len()
        );
        for y in rows {
            let count = visible.iter().filter(|r| r.y == y).count();
            assert_eq!(count, 3, "{name}: a row has {count} covers at y={y}");
        }
        let list = ui.tree.rect(lib.list);
        assert!(
            visible.iter().all(|r| list.contains_rect(r)),
            "{name}: a cover leaves the grid area {list:?}"
        );
        // The two rows stop clear of the pager: the foot of the page is not
        // one white band.
        let pager = node_with_action(&ui, library_screen::action::JUMP)
            .map(|id| ui.tree.rect(id))
            .expect("the pager");
        let bottom = visible.iter().map(|r| r.bottom()).max().unwrap();
        assert!(
            pager.y - bottom >= screen.density.px(8),
            "{name}: the grid ends {} px above the pager",
            pager.y - bottom
        );
    }
}

/// Reflowable Typeset Tabs 0–3, Fixed-layout Typeset, Translate, and Dict-popup
/// all share the unified 46% screen height on K8, PW3/KV, and KO2, and adjacent
/// interactive rows in Typeset have zero vertical hitbox overlap after `expand_to`.
#[test]
fn typeset_and_bottom_sheets_share_unified_height_with_no_hitbox_overlap() {
    let target_panels = [
        ("kindle10-167", 600_u32, 800_u32, 167_u16),
        ("pw4-300", 1072, 1448, 300),
        ("oasis2-300", 1264, 1680, 300),
    ];

    fn collect_interactive_rects(tree: &Tree, id: NodeId, out: &mut Vec<(NodeId, Rect)>) {
        if !tree.is_visible(id) {
            return;
        }
        let node = tree.node(id);
        let rect = tree.rect(id);
        if node.action.is_some() && !rect.is_empty() {
            out.push((id, rect));
        }
        for &child in &node.children {
            collect_interactive_rects(tree, child, out);
        }
    }

    let prev_tab = typeset_screen::active_tab();
    let mut failures = Vec::new();

    for lang in LANGUAGES {
        aristotle_i18n::with_language(lang, || {
            for (name, w, h, dpi) in target_panels {
                let screen = Screen::new(w, h, dpi).unwrap();
                let expected_h = typeset_screen::unified_sheet_height(h as i32);
                let min_target = aristotle_ui::geom::min_target(screen.density);
                let size = Size::new(w as i32, h as i32);
                let st = styles(screen);

                // Check translate and dict-popup sheet heights from `screens(screen)`.
                for (sname, ui) in screens(screen) {
                    if sname == "translate" || sname == "dict-popup" {
                        let root = ui.tree.root().unwrap();
                        let sheet_id = ui.tree.node(root).children[1];
                        let sheet_h = ui.tree.rect(sheet_id).h;
                        if sheet_h != expected_h {
                            failures.push(format!(
                                "{name}/{lang}/{sname}: height {sheet_h} != unified {expected_h}"
                            ));
                        }
                    }
                }

                // Check Reflowable Typeset Tabs 0–3 (including Tab 0 with hint) & Fixed-layout.
                let mut cases: Vec<(String, usize, TypesetView)> = (0..typeset_screen::TAB_COUNT)
                    .map(|tab| (format!("typeset-tab{tab}"), tab, TypesetView::default()))
                    .collect();
                cases.push((
                    "typeset-tab0-hint".into(),
                    0,
                    TypesetView {
                        fine_typesetting: true,
                        embedded_fonts: true,
                        ..TypesetView::default()
                    },
                ));
                cases.push((
                    "typeset-fixed".into(),
                    0,
                    TypesetView {
                        fixed_layout: true,
                        ..TypesetView::default()
                    },
                ));

                for (case_name, tab, view) in cases {
                    typeset_screen::set_active_tab(tab);
                    let mut tree = Tree::new();
                    let mut text = engine();
                    let (root, _) = typeset_screen::build_typeset_screen_for_size(
                        &mut tree, &mut text, &st, &view, size,
                    );
                    tree.set_root(root);
                    let mut ui = Ui::with_screen(tree, text, screen);
                    ui.layout();

                    let label = format!("{name}/{lang}/{case_name}");
                    failures.extend(findings(&ui, &label));
                    failures.extend(collapsed_findings(&ui, &label));

                    let sheet_id = ui.tree.node(root).children[2];
                    let sheet_rect = ui.tree.rect(sheet_id);
                    if sheet_rect.h != expected_h {
                        failures.push(format!(
                            "{label}: sheet height {} != unified {expected_h}",
                            sheet_rect.h
                        ));
                    }

                    // Verify zero vertical hitbox overlap between controls on distinct rows.
                    let mut controls = Vec::new();
                    collect_interactive_rects(&ui.tree, sheet_id, &mut controls);
                    for (i, &(id_a, ra)) in controls.iter().enumerate() {
                        let exp_a = ra.expand_to(min_target);
                        for &(id_b, rb) in controls.iter().skip(i + 1) {
                            // Only compare controls on distinct vertical rows.
                            if ra.bottom() <= rb.y || rb.bottom() <= ra.y {
                                let exp_b = rb.expand_to(min_target);
                                if exp_a.intersects(&exp_b) {
                                    failures.push(format!(
                                        "{label}: vertical hitbox overlap between {:?} ({ra:?} -> {exp_a:?}) and {:?} ({rb:?} -> {exp_b:?})",
                                        ui.tree.node(id_a).action,
                                        ui.tree.node(id_b).action,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        });
    }
    typeset_screen::set_active_tab(prev_tab);
    assert!(
        failures.is_empty(),
        "{} typeset/sheet geometry finding(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
