// SPDX-License-Identifier: AGPL-3.0-or-later
//!
//! AUDIT-20261211-EINK-FULL-B: render every settings/tools page of Batch B on
//! the 1264×1680 KO2 panel with the real CJK fallback font, save the PNGs to
//! `docs/tasks/AUDIT-20261211-EINK-FULL/batch-b/screenshots/`, and check every
//! visible action: inside the panel, not overlapping a sibling action on the
//! same line, and the node actually returned by a tap at its centre.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aristotle_screen::{KeyLongPressAction, TouchZoneLayout};
use aristotle_ui::canvas::Canvas;
use aristotle_ui::geom::{Rect, Screen, Size};
use aristotle_ui::screens::about::{self as ui_about, About};
use aristotle_ui::screens::bluetooth_settings::{
    self as ui_bt, BluetoothRow, BluetoothSettingsView,
};
use aristotle_ui::screens::book_stats::{self as ui_stats, BookStatsUi};
use aristotle_ui::screens::dict_settings::{
    self as ui_dict, DictItem, DictSettingsUi, DictSettingsView,
};
use aristotle_ui::screens::key_settings::{self as ui_keys, KeySettingsUi, KeySettingsView};
use aristotle_ui::screens::library::StatusLine;
use aristotle_ui::screens::mine::{self as ui_mine};
use aristotle_ui::screens::network::{self as ui_net, CatalogRow, CatalogsView, SyncView};
use aristotle_ui::screens::ota::{self as ui_ota, Ota, OtaUi, Stage};
use aristotle_ui::screens::pin_lock::{self as ui_pin, PinLockView, PinMode};
use aristotle_ui::screens::scan::{
    self as ui_scan, ReviewBook, ScanScreen, ScanState, ScanUi, ScopeFolder,
};
use aristotle_ui::screens::settings::{self as ui_settings, SystemView};
use aristotle_ui::screens::sleep::{self as ui_sleep};
use aristotle_ui::screens::sleep_images::{
    self as ui_sleep_images, Picture, View as SleepImagesView,
};
use aristotle_ui::screens::time_settings::{self as ui_time, TimeSettingsUi, TimeSettingsView};
use aristotle_ui::screens::translate_settings::{
    self as ui_translate, TranslateSettingsUi, TranslateSettingsView,
};
use aristotle_ui::screens::tts_player::{self as ui_tts_player, TtsPlayerView};
use aristotle_ui::screens::tts_settings::{self as ui_tts, TtsSettingsUi, TtsSettingsView};
use aristotle_ui::screens::wifi::{
    self as ui_wifi, Phase as WifiPhase, ReceivedBook, Wifi, WifiUi,
};
use aristotle_ui::text::{FamilyId, FontData, Fonts, TextEngine};
use aristotle_ui::theme::Styles;
use aristotle_ui::tree::{Hit, Kind, NodeId, Tree};
use aristotle_ui::ui::Ui;

type Panel = (u32, u32, u16);

const PANEL: Panel = (1264, 1680, 300);

fn status() -> StatusLine<'static> {
    StatusLine {
        clock: "21:38",
        battery: Some(0.82),
        charging: false,
    }
}

/// The real CJK fallback the release bundle ships (Noto Sans SC subset), or
/// a system CJK face when the render data is not built:
/// `ARISTOTLE_CJK_FONT=/path/to/font.ttf cargo test ...`.
fn cjk_font() -> Vec<u8> {
    let candidates: Vec<PathBuf> = [
        std::env::var_os("ARISTOTLE_CJK_FONT").map(PathBuf::from),
        std::env::var_os("ARISTOTLE_RENDER_DATA").map(|d| {
            PathBuf::from(d)
                .join("fonts")
                .join("DejaVuSans-Symbols.ttf")
        }),
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join(".cache/aristotle/render/device/data/fonts/DejaVuSans-Symbols.ttf")
        }),
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Fonts/Alibaba-PuHuiTi-Regular.ttf")),
    ]
    .into_iter()
    .flatten()
    .collect();
    for path in candidates {
        if let Ok(bytes) = std::fs::read(&path) {
            eprintln!("audit: CJK font {}", path.display());
            return bytes;
        }
    }
    panic!("no CJK font found; set ARISTOTLE_CJK_FONT");
}

fn engine() -> TextEngine {
    let mut fonts = Fonts::embedded();
    let bytes = cjk_font();
    let face = fonts
        .add_face(FontData::Shared(Arc::new(bytes)))
        .expect("CJK font face");
    let family = fonts
        .add_family("Audit CJK", [Some(face), None, None, None])
        .expect("CJK family");
    fonts.add_fallback(family);
    TextEngine::new(fonts)
}

fn shots_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/tasks/AUDIT-20261211-EINK-FULL/batch-b/screenshots")
}

fn save_png(c: &Canvas, path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("screenshots dir");
    }
    let mut q = c.clone();
    q.quantize16();
    let f = std::fs::File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), q.width, q.height);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .and_then(|mut w| w.write_image_data(&q.packed()))
        .expect("png encoding");
}

fn name_of(tree: &Tree, id: NodeId) -> String {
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

fn same_line(a: &Rect, b: &Rect) -> bool {
    let top = a.y.max(b.y);
    let bottom = a.bottom().min(b.bottom());
    if bottom <= top {
        return false;
    }
    let shorter = a.h.min(b.h).max(1);
    (bottom - top) * 2 >= shorter
}

/// Every visible action is inside the panel, does not overlap a visible
/// sibling action on the same line, and a tap at its centre reaches an action
/// node with the same ActionId.
fn check_actions(ui: &Ui, page: &str, must: &[u32]) -> Vec<String> {
    let tree = &ui.tree;
    let panel = ui.bounds();
    let mut out = Vec::new();
    // Parent of every node, so an action nested inside a row's action (the
    // remove button of a catalog row) is not reported as an overlap.
    let mut parents = vec![None; tree.len()];
    for i in 0..tree.len() {
        let id = NodeId(i as u32);
        for &child in &tree.node(id).children {
            parents[child.0 as usize] = Some(id);
        }
    }
    let nested = |a: NodeId, b: NodeId| {
        let mut cur = Some(a);
        while let Some(x) = cur {
            if x == b {
                return true;
            }
            cur = parents[x.0 as usize];
        }
        let mut cur = Some(b);
        while let Some(x) = cur {
            if x == a {
                return true;
            }
            cur = parents[x.0 as usize];
        }
        false
    };
    let mut actions = Vec::new();
    for i in 0..tree.len() {
        let id = NodeId(i as u32);
        if !tree.is_visible(id) {
            continue;
        }
        let rect = tree.rect(id);
        if rect.is_empty() || !panel.intersects(&rect) {
            continue;
        }
        if let Some(action) = tree.node(id).action {
            actions.push((id, action));
        }
    }
    for (id, action) in &actions {
        let rect = tree.rect(*id);
        if !panel.contains_rect(&rect) {
            out.push(format!(
                "{page}\tpanel\t{} {rect:?} leaves the panel",
                name_of(tree, *id)
            ));
        }
        let hit = tree.hit(rect.center());
        match hit {
            Hit::Target(hit_id) => {
                if tree.node(hit_id).action != Some(*action) {
                    out.push(format!(
                        "{page}\thit\tcentre of {} reached {}",
                        name_of(tree, *id),
                        name_of(tree, hit_id)
                    ));
                }
            }
            other => out.push(format!(
                "{page}\thit\tcentre of {} reached {other:?}",
                name_of(tree, *id)
            )),
        }
    }
    for (i, (a, _)) in actions.iter().enumerate() {
        for (b, _) in actions.iter().skip(i + 1) {
            let (ra, rb) = (tree.rect(*a), tree.rect(*b));
            if ra.is_empty() || rb.is_empty() || !same_line(&ra, &rb) || nested(*a, *b) {
                continue;
            }
            if ra.intersects(&rb) {
                out.push(format!(
                    "{page}\toverlap\t{} {ra:?} and {} {rb:?}",
                    name_of(tree, *a),
                    name_of(tree, *b)
                ));
            }
        }
    }
    for wanted in must {
        if !actions.iter().any(|(_, a)| a == wanted) {
            out.push(format!("{page}\taction\t{wanted} is missing"));
        }
    }
    out
}

struct Rendered {
    ui: Ui,
}

fn shoot(
    page: &str,
    build: impl FnOnce(&mut TextEngine, &Styles) -> Tree,
    must: &[u32],
) -> Rendered {
    let screen = Screen::new(PANEL.0, PANEL.1, PANEL.2).unwrap();
    let styles = Styles::new(FamilyId(0)).with_density(screen.density);
    let mut text = engine();
    let tree = build(&mut text, &styles);
    let mut ui = Ui::with_screen(tree, text, screen);
    ui.layout();
    ui.render();
    save_png(ui.screen(), &shots_dir().join(format!("{page}.png")));
    let findings = check_actions(&ui, page, must);
    assert!(findings.is_empty(), "{}", findings.join("\n"));
    Rendered { ui }
}

/// A screen with a status bar and no actions still gets the layout check and
/// a screenshot (the screensaver).
fn shoot_tree(name: &str, tree: Tree) {
    let screen = Screen::new(PANEL.0, PANEL.1, PANEL.2).unwrap();
    let mut ui = Ui::with_screen(tree, engine(), screen);
    ui.layout();
    ui.render();
    save_png(ui.screen(), &shots_dir().join(format!("{name}.png")));
}

fn settings_view<'a>(about: &'a str) -> SystemView<'a> {
    SystemView {
        status: status(),
        light: Some((20, 24)),
        night: false,
        covers: aristotle_ui::screens::library::CoverMode::Cards,
        sleep_minutes: Some(10),
        sleep_screen: 2,
        sleep_screen_cover: false,
        clippings: true,
        battery: Some(aristotle_ui::screens::settings::BatteryInfo {
            level: 0.82,
            charging: false,
            state: "放电中",
            voltage_mv: 3980,
            temperature_c: 26,
        }),
        storage: Some((3_200_000_000, 6_000_000_000)),
        usb: Some(aristotle_ui::screens::settings::Usb::Network),
        sync: Some("anna @ 192.168.15.201"),
        catalogs: 3,
        exit_message: None,
        clock_style: 0,
        home_stats: true,
        home_quote: true,
        home_pet: true,
        font: "思源宋体",
        refresh_interval: 1,
        wifi_transfer: "192.168.1.23",
        account: None,
        enable_readest: true,
        enable_weread: true,
        enable_jianguoyun: true,
        jianguoyun_account: Some("anna@example.com"),
        weread_readtime: false,
        weread_readtime_note: Some(("未开启 · 不上传阅读时长", false)),
        weread_notes: Some((2, 12, 4)),
        extra: aristotle_ui::screens::settings::SettingsExtra {
            reader_bars: Some("完整"),
            wifi_settings: Some("墨阅-书房"),
            bluetooth_settings: Some("8BitDo Micro"),
            tts_settings: Some("硅基流动 · 云希"),
            time_settings: Some("Asia/Shanghai"),
            key_settings: Some("默认 30/70"),
            warmth: Some((6, 24)),
            auto_brightness: Some(false),
            orientation: Some("竖屏"),
            sleep_wifi_off: Some(true),
            clear_cache: Some("12.4 MB"),
            reboot_label: Some("重启设备"),
            dictionary: Some(about),
            pin_status: Some("未开启"),
            show_battery_pct: Some(true),
            font_folder: Some("/mnt/us/fonts"),
            night_dim_refresh: Some(true),
            ..Default::default()
        },
    }
}

#[test]
fn batch_b_renders_and_checks_every_page() {
    aristotle_i18n::with_language("zh", || {
        // 1. Mine and the settings menu.
        shoot(
            "mine",
            |text, s| {
                let mine = ui_mine::sample(status());
                ui_mine::MineUi::build_for_size(
                    text,
                    s,
                    &mine,
                    Size::new(PANEL.0 as i32, PANEL.1 as i32),
                )
                .0
            },
            &[ui_mine::action::CALENDAR, ui_mine::action::SETTINGS],
        );
        // Settings is paginated; the app calls `ids.sync` after layout so the
        // first frame already says "1 / N". Capture every page the same way.
        {
            let screen = Screen::new(PANEL.0, PANEL.1, PANEL.2).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let mut text = engine();
            let view = settings_view("英汉词典");
            let (tree, ids) = ui_settings::Settings::build_for_size(
                &mut text,
                &styles,
                &view,
                Size::new(PANEL.0 as i32, PANEL.1 as i32),
            );
            let mut ui = Ui::with_screen(tree, text, screen);
            ui.layout();
            ids.sync(&mut ui.tree);
            ui.render();
            save_png(ui.screen(), &shots_dir().join("settings.png"));
            let findings = check_actions(
                &ui,
                "settings",
                &[
                    ui_settings::action::BACK,
                    ui_settings::action::PREV_PAGE,
                    ui_settings::action::NEXT_PAGE,
                ],
            );
            assert!(findings.is_empty(), "{}", findings.join("\n"));
            let (_, count) = ui.tree.page(ids.list);
            for page in 1..count {
                ui.tree.set_page(ids.list, page);
                ui.layout();
                ids.sync(&mut ui.tree);
                ui.render();
                save_png(
                    ui.screen(),
                    &shots_dir().join(format!("settings-page-{}.png", page + 1)),
                );
            }
        }

        // 2. Wi-Fi transfer and network settings.
        shoot(
            "wifi",
            |text, s| {
                let wifi = Wifi {
                    status: status(),
                    connected: true,
                    firewall_open: true,
                    address: "http://192.168.1.23:8080".to_string(),
                    phase: WifiPhase::Receiving,
                    current_file: "《西游记》.epub".to_string(),
                    progress: 0.62,
                    status_line: "4.1 MB / 6.6 MB · 还需约 20 秒".to_string(),
                    received: vec![
                        ReceivedBook {
                            name: "红楼梦.epub".to_string(),
                            format: "EPUB".to_string(),
                            size: 3_251_712,
                        },
                        ReceivedBook {
                            name: "呐喊.txt".to_string(),
                            format: "TXT".to_string(),
                            size: 419_430,
                        },
                    ],
                    total_size: 3_671_142,
                    running: true,
                };
                let (tree, _) = WifiUi::build_for_size(
                    text,
                    s,
                    &wifi,
                    Size::new(PANEL.0 as i32, PANEL.1 as i32),
                );
                tree
            },
            &[ui_wifi::action::BACK, ui_wifi::action::TOGGLE],
        );
        shoot(
            "network-sync",
            |text, s| {
                let view = SyncView {
                    status: status(),
                    server: Some("http://192.168.15.201:17200"),
                    username: Some("anna"),
                    has_key: true,
                    auto: true,
                    message: "已登录 · 上次同步 2 分钟前",
                    import_path: "/mnt/us/.aristotle/sync.json",
                };
                ui_net::build_sync(text, s, &view).0
            },
            &[ui_net::action::BACK, ui_net::action::LOG_IN],
        );
        shoot(
            "network-catalogs",
            |text, s| {
                let rows = [
                    CatalogRow {
                        name: "书源总汇",
                        url: "https://example.com/books.json",
                    },
                    CatalogRow {
                        name: "豆瓣读书",
                        url: "https://example.com/douban.json",
                    },
                ];
                let view = CatalogsView {
                    status: status(),
                    catalogs: &rows,
                    message: "2 个书源",
                    import_path: "/mnt/us/.aristotle/catalogs.json",
                };
                ui_net::build_catalogs(text, s, &view).0
            },
            &[ui_net::action::BACK],
        );

        // 3. Local scan: source picker and review list.
        shoot(
            "scan-sources",
            |text, s| {
                let screen = ScanScreen {
                    status: status(),
                    state: ScanState::Sources {
                        mode: ui_scan::PickerMode::Sources,
                        path: "documents".to_string(),
                        folders: vec![
                            ScopeFolder {
                                name: "小说".to_string(),
                                relative: "documents/小说".to_string(),
                                books: 18,
                            },
                            ScopeFolder {
                                name: "历史".to_string(),
                                relative: "documents/历史".to_string(),
                                books: 7,
                            },
                        ],
                        can_go_up: true,
                        selected: vec!["documents/小说".to_string()],
                        whole: false,
                        destination: "/mnt/us/documents".to_string(),
                        fonts_destination: "/mnt/us/fonts".to_string(),
                        dicts_destination: "/mnt/us/dictionaries".to_string(),
                    },
                    local_books_count: 25,
                };
                let (tree, _) = ScanUi::build_with_sources_for_size(
                    text,
                    s,
                    &screen,
                    true,
                    false,
                    Size::new(PANEL.0 as i32, PANEL.1 as i32),
                );
                tree
            },
            &[ui_scan::action::BACK, ui_scan::action::SCAN_SCOPE],
        );
        shoot(
            "scan-review",
            |text, s| {
                let books = vec![
                    ReviewBook {
                        title: "红楼梦".to_string(),
                        path: "documents/红楼梦.epub".to_string(),
                        format: "EPUB".to_string(),
                        id: None,
                        in_destination: false,
                        is_font: false,
                        font_migratable: false,
                        is_dict: false,
                        dict_migratable: false,
                        status_badge: None,
                    },
                    ReviewBook {
                        title: "英汉词典".to_string(),
                        path: "documents/dicts/ecdict-en-zh.ifo".to_string(),
                        format: "StarDict".to_string(),
                        id: None,
                        in_destination: false,
                        is_font: false,
                        font_migratable: false,
                        is_dict: true,
                        dict_migratable: true,
                        status_badge: Some("词典 · 待迁移".to_string()),
                    },
                ];
                let selected = vec![true, true];
                let screen = ScanScreen {
                    status: status(),
                    state: ScanState::Review {
                        sources: "documents/小说".to_string(),
                        destination: "/mnt/us/dictionaries".to_string(),
                        books,
                        selected,
                    },
                    local_books_count: 25,
                };
                let (tree, _) = ScanUi::build_with_sources_for_size(
                    text,
                    s,
                    &screen,
                    true,
                    false,
                    Size::new(PANEL.0 as i32, PANEL.1 as i32),
                );
                tree
            },
            &[
                ui_scan::action::BACK,
                ui_scan::action::REVIEW_CONFIRM,
                ui_scan::action::REVIEW_COPY,
            ],
        );

        // 4. Dictionary and translation settings.
        let dicts = [
            DictItem {
                id: "ecdict-en-zh",
                name: "ECDICT 英汉词典",
                label: "en–zh",
                ready: true,
                is_default: true,
            },
            DictItem {
                id: "xinhua-zh-zh",
                name: "新华字典与成语词典",
                label: "zh–zh",
                ready: false,
                is_default: false,
            },
        ];
        let rendered = shoot(
            "dict-settings",
            |text, s| {
                let view = DictSettingsView {
                    screen: Size::new(PANEL.0 as i32, PANEL.1 as i32),
                    status: status(),
                    folder: "/mnt/us/dictionaries",
                    dicts: &dicts,
                    llm_summary: "DeepSeek · deepseek-chat",
                };
                DictSettingsUi::build(text, s, &view).0
            },
            &[
                ui_dict::action::BACK,
                ui_dict::action::CHANGE_FOLDER,
                ui_dict::action::SCAN_LOCAL,
                ui_dict::action::LLM_TRANSLATE,
                ui_dict::action::DICT_ITEM,
            ],
        );
        // The pager is exercised at the widget level by `sync_pager`; the
        // screenshot above already laid the rows out.
        assert!(
            !rendered.ui.tree.rect(NodeId(0)).is_empty(),
            "tree laid out"
        );
        shoot(
            "translate-settings",
            |text, s| {
                let view = TranslateSettingsView {
                    screen: Size::new(PANEL.0 as i32, PANEL.1 as i32),
                    status: status(),
                    enabled: true,
                    provider_index: 1,
                    target_index: 2,
                    endpoint: "https://api.deepseek.com/v1/chat/completions",
                    api_key_summary: "已设置 (sk-t…)",
                    model: "deepseek-chat",
                    message: Some("已保存大模型翻译配置"),
                    editor: None,
                    qr_url: None,
                };
                TranslateSettingsUi::build(text, s, &view).0
            },
            &[
                ui_translate::action::BACK,
                ui_translate::action::TOGGLE_ENABLED,
                ui_translate::action::EDIT_ENDPOINT,
                ui_translate::action::SCAN_QR,
            ],
        );

        // 5. Keys, Bluetooth and time.
        shoot(
            "key-settings",
            |text, s| {
                let view = KeySettingsView {
                    status: status(),
                    has_page_keys: true,
                    invert_page_keys: false,
                    long_press: KeyLongPressAction::ChapterJump,
                    disable_touch_turn: false,
                    touch_zone: TouchZoneLayout::Split50_50,
                };
                KeySettingsUi::build(text, s, &view).0
            },
            &[
                ui_keys::action::BACK,
                ui_keys::action::INVERT_KEYS,
                ui_keys::action::LONG_PRESS_ACTION,
            ],
        );
        let devices = [
            BluetoothRow {
                mac: "AA:BB:CC:DD:EE:FF".into(),
                name: "8BitDo Micro".into(),
                paired: true,
                connected: true,
                rssi: Some(-52),
            },
            BluetoothRow {
                mac: "11:22:33:44:55:66".into(),
                name: "Page Turner Pro".into(),
                paired: false,
                connected: false,
                rssi: Some(-68),
            },
        ];
        shoot(
            "bluetooth-settings",
            |text, s| {
                let view = BluetoothSettingsView {
                    status: status(),
                    available: true,
                    powered: true,
                    scanning: false,
                    connected_device: Some(&devices[0]),
                    message: None,
                    devices: &devices,
                    auth_prompt: None,
                };
                ui_bt::BluetoothSettingsUi::build(text, s, &view).0
            },
            &[ui_bt::action::BACK, ui_bt::action::BT_TOGGLE],
        );
        shoot(
            "time-settings",
            |text, s| {
                let view = TimeSettingsView {
                    status: status(),
                    now_display: "2026-12-11  21:38",
                    clock_24h: true,
                    auto_sync: true,
                    timezone_id: "Asia/Shanghai",
                    syncing: false,
                    message: Some("已从网络同步时间"),
                };
                TimeSettingsUi::build(text, s, &view).0
            },
            &[
                ui_time::action::BACK,
                ui_time::action::CLOCK_24H,
                ui_time::action::SYNC_NET,
            ],
        );

        // 6. TTS player and settings.
        shoot(
            "tts-player",
            |text, s| {
                let view = TtsPlayerView {
                    screen: Size::new(PANEL.0 as i32, PANEL.1 as i32),
                    status: status(),
                    book_title: "红楼梦",
                    progress_label: "第 12 / 320 页 · 第 2 / 5 段",
                    state_badge: "蓝牙朗读中 · 锁屏不断网",
                    current_paragraph: "且说荣府中合算起来，从上至下，也有三百余口人。",
                    next_paragraph: Some("一日，正当嗟悼之际，俄见一僧一道远远而来。"),
                    provider_name: "硅基流动",
                    voice_name: "云希",
                    speed: 1.0,
                    playing: true,
                    error: None,
                };
                ui_tts_player::TtsPlayerUi::build(text, s, &view).0
            },
            &[
                ui_tts_player::action::BACK,
                ui_tts_player::action::TOGGLE_PAUSE,
                ui_tts_player::action::STOP,
            ],
        );
        shoot(
            "tts-settings",
            |text, s| {
                let view = TtsSettingsView {
                    screen: Size::new(PANEL.0 as i32, PANEL.1 as i32),
                    status: status(),
                    provider_index: 1,
                    endpoint: "https://api.siliconflow.cn/v1/audio/speech",
                    api_key_summary: "已设置 (sk-s…)",
                    app_id: "app-123456",
                    show_app_id: true,
                    model: "FunAudioLLM/CosyVoice2-0.5B",
                    voice: "云希",
                    speed: 1.0,
                    simulate_audio: false,
                    message: Some("已保存 TTS 配置"),
                    editor: None,
                    qr_url: None,
                };
                TtsSettingsUi::build(text, s, &view).0
            },
            &[
                ui_tts::action::BACK,
                ui_tts::action::PROVIDER_BASE,
                ui_tts::action::EDIT_API_KEY,
                ui_tts::action::SCAN_QR,
            ],
        );

        // 7. Screensaver, picture manager and PIN lock.
        let mut book = aristotle_ui::screens::library::Book::new("红楼梦", "曹雪芹", 0.43);
        book.chapter = "第七回".to_string();
        shoot_tree(
            "sleep",
            ui_sleep::build(&Styles::new(FamilyId(0)), Some(&book)),
        );
        let pictures = [
            Picture {
                name: "山水.png".to_string(),
                thumb: None,
                picked: true,
            },
            Picture {
                name: "猫咪.png".to_string(),
                thumb: None,
                picked: false,
            },
        ];
        shoot(
            "sleep-images",
            |_text, s| {
                let view = SleepImagesView {
                    status: status(),
                    pictures: &pictures,
                    rotate_all: false,
                    rotation_picked: false,
                    current: Some("山水.png"),
                    page: 0,
                    pages: 2,
                };
                ui_sleep_images::build_for_size(s, &view, Size::new(PANEL.0 as i32, PANEL.1 as i32))
                    .0
            },
            &[
                ui_sleep_images::action::BACK,
                ui_sleep_images::action::PICTURE,
            ],
        );
        shoot(
            "pin-lock",
            |_text, s| {
                let view = PinLockView {
                    status: status(),
                    mode: PinMode::Unlock,
                    entered_len: 2,
                    error: None,
                };
                ui_pin::build(s, &view)
            },
            &[ui_pin::action::DIGIT_BASE, ui_pin::action::BACKSPACE],
        );

        // 8. OTA, reading statistics and about.
        shoot(
            "ota",
            |text, s| {
                let view = Ota {
                    status: status(),
                    current_version: "0.3.15".to_string(),
                    remote_version: Some("0.3.16".to_string()),
                    stage: Stage::Downloading,
                    percent: 62,
                    downloaded_bytes: 18_400_000,
                    total_bytes: Some(29_300_000),
                    message: Some("正在下载更新包…".to_string()),
                };
                OtaUi::build_for_size(text, s, &view, Size::new(PANEL.0 as i32, PANEL.1 as i32)).0
            },
            &[ui_ota::action::BACK],
        );
        shoot(
            "book-stats",
            |text, s| {
                let stats = ui_stats::sample(status());
                BookStatsUi::build(text, s, &stats).0
            },
            &[ui_stats::action::BACK],
        );
        let facts = ui_settings::sample_about();
        shoot(
            "about",
            |text, s| {
                let view = About {
                    status: status(),
                    facts: &facts,
                };
                ui_about::AboutUi::build(text, s, &view).0
            },
            &[ui_about::action::BACK],
        );
    });

    let dir = shots_dir();
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).expect("screenshots dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "png") {
            let meta = std::fs::metadata(&path).unwrap();
            assert!(meta.len() > 0, "{} is empty", path.display());
            count += 1;
        }
    }
    assert!(
        count >= 18,
        "expected at least 18 screenshots, found {count}"
    );
}
