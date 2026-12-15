// SPDX-License-Identifier: AGPL-3.0-or-later
//! Unified Download Manager screen: tracks active, completed, failed, and
//! cancelled downloads across all channels (BookSource, Z-Library, Readest,
//! Jianguoyun, Moyue Cloud).

use aristotle_i18n::{tf, tr, Msg};

use super::icon_button;
use super::library::{status_line, RoundedBar, StatusLine};
use super::moyue::text as zh_en;
use crate::geom::{Insets, Size};
use crate::icons::Icon;
use crate::layout_spec::LibrarySpec;
use crate::status::LoadingNodes;
use crate::text::{Align, Paragraph, TextStyle};
use crate::theme::{home_margin, Styles, CARD, INK, INK_2, INK_3, INK_MID, PAPER};
use crate::tree::{ActionId, Cross, Feedback, Node, NodeId, Tree};

pub mod action {
    use crate::tree::ActionId;

    pub const BACK: ActionId = 1;
    pub const CLEAR_FINISHED: ActionId = 2;
    pub const PREV: ActionId = 3;
    pub const NEXT: ActionId = 4;

    pub const PAGE_ACTION_SLOTS: ActionId = 64;
    pub const CANCEL_BASE: ActionId = 76_000;
    pub const RETRY_BASE: ActionId = CANCEL_BASE + PAGE_ACTION_SLOTS;
    pub const OPEN_BASE: ActionId = RETRY_BASE + PAGE_ACTION_SLOTS;

    pub fn slot(id: ActionId, base: ActionId) -> Option<usize> {
        id.checked_sub(base)
            .filter(|offset| *offset < PAGE_ACTION_SLOTS)
            .map(|offset| offset as usize)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowStatus {
    Downloading,
    Admitting,
    Completed { can_open: bool },
    Failed,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct DownloadRow {
    pub title: String,
    pub channel_label: String,
    pub status_text: String,
    pub status: RowStatus,
    pub progress: Option<f32>,
}

pub struct DownloadsScreen<'a> {
    pub status: StatusLine<'a>,
    pub rows: &'a [DownloadRow],
    pub active_count: usize,
    pub completed_count: usize,
    pub failed_count: usize,
    pub has_finished: bool,
    pub page: usize,
    pub pages: usize,
}

pub struct DownloadsUi {
    pub loading: LoadingNodes,
}

const SUMMARY_H: i32 = 48;
const PAGER_H: i32 = 60;
const ROW_H: i32 = 136;
const ROW_GAP: i32 = 10;
const ACTION_BTN_W: i32 = 104;
const ACTION_BTN_H: i32 = 50;

pub fn rows_per_page(size: Size, s: &Styles) -> usize {
    let px = |v| s.density.px(v);
    let spec = LibrarySpec::for_size(size, s.density);
    let reserved = px(super::library::STATUS_H)
        + px(spec.header_h)
        + px(SUMMARY_H + 16)
        + px(PAGER_H + 24);
    ((size.h - reserved) / (px(ROW_H) + px(ROW_GAP))).clamp(1, action::PAGE_ACTION_SLOTS as i32)
        as usize
}

fn line(t: &mut Tree, text: &str, style: TextStyle) -> NodeId {
    let mut p = Paragraph::plain(text, style, Align::Left);
    p.style.max_lines = Some(1);
    t.text(p)
}

fn header_button(t: &mut Tree, s: &Styles, label: &str, id: ActionId) -> NodeId {
    let text = line(t, label, s.font_xs().bold().gray(INK));
    let padded = t.pad(Insets::vh(0, 16), text);
    let row = t.add(Node::row(0).cross(Cross::Center), [padded]);
    t.add(
        Node::new(crate::tree::Kind::Fixed {
            w: None,
            h: Some(48),
        })
        .bg(PAPER)
        .border(1, INK, 14)
        .action(id)
        .feedback(Feedback::Invert),
        [row],
    )
}

fn row_action_slot(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    id: Option<ActionId>,
    primary: bool,
) -> NodeId {
    let (gray, bg, bw, bc) = if id.is_none() {
        (INK_2, PAPER, 1, INK_3)
    } else if primary {
        (PAPER, INK, 0, 0)
    } else {
        (INK, PAPER, 1, INK)
    };
    let text = line(t, label, s.font_xs().bold().gray(gray));
    let centered = t.align(0.5, 0.5, text);
    let mut node = Node::column(0)
        .cross(Cross::Stretch)
        .bg(bg)
        .border(bw, bc, 12);
    if let Some(id) = id {
        node = node.action(id).feedback(Feedback::Invert);
    }
    let card = t.add(node, [centered]);
    t.fixed(Some(ACTION_BTN_W), Some(ACTION_BTN_H), Some(card))
}

fn pager_btn(t: &mut Tree, s: &Styles, label: &str, id: ActionId) -> NodeId {
    let text = line(t, label, s.font_xs().bold().gray(INK));
    let centered = t.align(0.5, 0.5, text);
    let card = t.add(
        Node::column(0)
            .cross(Cross::Stretch)
            .bg(CARD)
            .border(1, INK_3, 12)
            .action(id)
            .feedback(Feedback::Invert),
        [centered],
    );
    t.fixed(Some(128), Some(48), Some(card))
}

fn channel_badge(t: &mut Tree, s: &Styles, label: &str) -> NodeId {
    let text = line(t, label, s.font_xs().gray(INK_2));
    let padded = t.pad(Insets::vh(3, 10), text);
    t.add(
        Node::column(0)
            .cross(Cross::Center)
            .bg(PAPER)
            .border(1, INK_3, 8),
        [padded],
    )
}

fn download_row(t: &mut Tree, s: &Styles, row: &DownloadRow, slot: ActionId) -> NodeId {
    let title = line(t, &row.title, s.font_sm().bold().line_height(1.2));
    let title_wrap = t.add(Node::column(0).flex(1), [title]);
    let badge = channel_badge(t, s, &row.channel_label);
    let top_line = t.add(Node::row(10).cross(Cross::Center), [title_wrap, badge]);

    let status = line(
        t,
        &row.status_text,
        s.font_xs().gray(INK_MID).line_height(1.25),
    );
    let mut left_items = vec![top_line, status];
    if let Some(frac) = row.progress {
        let bar = t.custom(RoundedBar {
            value: frac.clamp(0.0, 1.0),
            height: 10,
            track_gray: PAPER,
        });
        left_items.push(bar);
    }
    let left_col = t.add(Node::column(6).flex(1).cross(Cross::Stretch), left_items);

    let action_node = match row.status {
        RowStatus::Downloading => row_action_slot(
            t,
            s,
            tr(Msg::CommonCancel),
            Some(action::CANCEL_BASE + slot),
            false,
        ),
        RowStatus::Admitting => row_action_slot(t, s, zh_en("入库中", "Adding"), None, false),
        RowStatus::Completed { can_open: true } => row_action_slot(
            t,
            s,
            tr(Msg::BooksourceOpen),
            Some(action::OPEN_BASE + slot),
            true,
        ),
        RowStatus::Completed { can_open: false } => {
            row_action_slot(t, s, zh_en("已完成", "Done"), None, false)
        }
        RowStatus::Failed | RowStatus::Cancelled => row_action_slot(
            t,
            s,
            zh_en("重试", "Retry"),
            Some(action::RETRY_BASE + slot),
            false,
        ),
    };

    let inner = t.add(
        Node::row(16).cross(Cross::Center),
        [left_col, action_node],
    );
    let padded = t.pad(Insets::vh(12, 18), inner);
    let card = t.add(
        Node::column(0).bg(CARD).border(1, INK_3, 16),
        [padded],
    );
    t.fixed(None, Some(ROW_H), Some(card))
}

pub fn build(s: &Styles, size: Size, screen: &DownloadsScreen<'_>) -> (Tree, DownloadsUi) {
    let mut t = Tree::new();
    let spec = LibrarySpec::for_size(size, s.density);
    let m = home_margin();

    // 1. Status bar
    let status = status_line(&mut t, s, &screen.status);
    let loading = status.loading;
    let status_bar = t.pad(Insets::new(0, m, 0, m), status.root);

    // 2. Header
    let back_btn = icon_button(&mut t, Icon::ArrowLeft, 44, action::BACK);
    let title = t.label(
        zh_en("下载管理", "Downloads"),
        s.font_lg().bold().line_height(1.2),
    );
    let mut header_children = vec![back_btn, title, t.spacer(1)];
    if screen.has_finished {
        header_children.push(header_button(
            &mut t,
            s,
            zh_en("清除已完成", "Clear Done"),
            action::CLEAR_FINISHED,
        ));
    }
    let header = t.add(Node::row(12).cross(Cross::Center), header_children);
    let header = t.fixed(None, Some(spec.header_h), Some(header));
    let header = t.pad(Insets::new(0, m, 0, m), header);

    // 3. Summary line
    let summary_text = if screen.active_count == 0
        && screen.completed_count == 0
        && screen.failed_count == 0
        && screen.rows.is_empty()
    {
        zh_en(
            "暂无下载任务（云书源、Z-Library、Readest、坚果云、墨阅云均在此统一管理）",
            "No downloads yet. Downloads from all channels appear here.",
        )
        .to_string()
    } else {
        format!(
            "{} {}  ·  {} {}  ·  {} {}",
            zh_en("进行中", "Active"),
            screen.active_count,
            zh_en("已完成", "Done"),
            screen.completed_count,
            zh_en("失败/取消", "Failed"),
            screen.failed_count
        )
    };
    let summary = line(&mut t, &summary_text, s.font_xs().gray(INK_MID));
    let summary = t.align(0.0, 0.5, summary);
    let summary = t.fixed(None, Some(SUMMARY_H), Some(summary));

    // 4. Body rows
    let mut body = vec![summary, t.gap(0, 6)];
    for (slot, row) in screen
        .rows
        .iter()
        .take(action::PAGE_ACTION_SLOTS as usize)
        .enumerate()
    {
        body.push(download_row(&mut t, s, row, slot as ActionId));
        body.push(t.gap(0, ROW_GAP));
    }
    body.push(t.spacer(1));

    // 5. Pager
    let left_pager = if screen.page > 0 {
        pager_btn(&mut t, s, tr(Msg::BooksourcePrevious), action::PREV)
    } else {
        t.fixed(Some(128), Some(48), None)
    };
    let page_label = tf!(
        Msg::LibraryPagerPageOf,
        page = screen.page + 1,
        count = screen.pages.max(1)
    );
    let page_node = line(&mut t, &page_label, s.font_xs().gray(INK_2));
    let page_centered = t.align(0.5, 0.5, page_node);
    let page_mid = t.add(Node::column(0).flex(1), [page_centered]);
    let right_pager = if screen.page + 1 < screen.pages {
        pager_btn(&mut t, s, tr(Msg::BooksourceNext), action::NEXT)
    } else {
        t.fixed(Some(128), Some(48), None)
    };
    let pager_row = t.add(
        Node::row(12).cross(Cross::Center),
        [left_pager, page_mid, right_pager],
    );
    body.push(t.fixed(None, Some(PAGER_H), Some(pager_row)));

    let body_col = t.add(Node::column(0).flex(1).cross(Cross::Stretch), body);
    let body_padded = t.add(
        Node::new(crate::tree::Kind::Padding(Insets::new(0, m, 16, m))).flex(1),
        [body_col],
    );

    let root = t.add(
        Node::column(0).cross(Cross::Stretch).bg(PAPER),
        [status_bar, header, body_padded],
    );
    t.set_root(root);
    (t, DownloadsUi { loading })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::text::{FamilyId, FontData, Fonts, TextEngine};
    use aristotle_screen::Density;

    fn make_fonts() -> Fonts {
        let mut fonts = Fonts::embedded();
        if let Ok(face) = fonts.add_face(FontData::Static(include_bytes!(
            "../../assets/test-fonts/CjkFixture-Regular.ttf"
        ))) {
            if let Some(cjk) = fonts.add_family("Noto Sans SC", [Some(face), None, None, None]) {
                fonts.add_fallback(cjk);
            }
        }
        fonts
    }

    #[test]
    fn downloads_lays_out_cleanly_at_all_device_sizes() {
        let mut text = TextEngine::new(make_fonts());
        let rows = vec![
            DownloadRow {
                title: "伪人指南 (第1-100章)".into(),
                channel_label: "云书源".into(),
                status_text: "正在下载 · 第 36/100 章".into(),
                status: RowStatus::Downloading,
                progress: Some(0.36),
            },
            DownloadRow {
                title: "诡秘之主".into(),
                channel_label: "云书源".into(),
                status_text: "正在入库...".into(),
                status: RowStatus::Admitting,
                progress: Some(1.0),
            },
            DownloadRow {
                title: "三体".into(),
                channel_label: "Z-Library".into(),
                status_text: "已完成".into(),
                status: RowStatus::Completed { can_open: true },
                progress: None,
            },
            DownloadRow {
                title: "流浪地球".into(),
                channel_label: "坚果云".into(),
                status_text: "下载失败：连接超时".into(),
                status: RowStatus::Failed,
                progress: None,
            },
        ];
        for (w, h, dpi) in [(600, 800, 167), (1072, 1448, 300), (1264, 1680, 300)] {
            let density = Density::new(dpi).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(density);
            let size = Size::new(w, h);
            let model = DownloadsScreen {
                status: StatusLine {
                    clock: "12:30",
                    battery: Some(0.85),
                    charging: false,
                },
                rows: &rows,
                active_count: 2,
                completed_count: 1,
                failed_count: 1,
                has_finished: true,
                page: 0,
                pages: 2,
            };
            let (mut tree, _ui) = build(&styles, size, &model);
            tree.set_density(density);
            tree.layout(Rect::new(0, 0, w, h), &mut text);
            for i in 0..tree.len() {
                let node = NodeId(i as u32);
                if let Some(id) = tree.node(node).action {
                    let rect = tree.rect(node);
                    assert!(
                        rect.w > 0
                            && rect.h > 0
                            && rect.x >= 0
                            && rect.y >= 0
                            && rect.right() <= w
                            && rect.bottom() <= h,
                        "downloads {w}x{h} act={id}: {rect:?}"
                    );
                }
            }
        }
    }

    fn save_png(c: &crate::canvas::Canvas, path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut q = c.clone();
        q.quantize16();
        let f = std::fs::File::create(path).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), q.width, q.height);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        e.write_header()
            .and_then(|mut w| w.write_image_data(&q.packed()))
            .unwrap();
    }

    #[test]
    fn render_downloads_screenshots() {
        let shots_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../docs/tasks/FIX-20261211-CLOUD-ZLIB-UI/screenshots");
        let rows = vec![
            DownloadRow {
                title: "伪人指南 (第1-100章)".into(),
                channel_label: "云书源".into(),
                status_text: "正在下载 · 第 36/100 章".into(),
                status: RowStatus::Downloading,
                progress: Some(0.36),
            },
            DownloadRow {
                title: "诡秘之主".into(),
                channel_label: "云书源".into(),
                status_text: "正在入库...".into(),
                status: RowStatus::Admitting,
                progress: Some(1.0),
            },
            DownloadRow {
                title: "三体".into(),
                channel_label: "Z-Library".into(),
                status_text: "已完成".into(),
                status: RowStatus::Completed { can_open: true },
                progress: None,
            },
            DownloadRow {
                title: "流浪地球".into(),
                channel_label: "坚果云".into(),
                status_text: "失败：连接超时".into(),
                status: RowStatus::Failed,
                progress: None,
            },
        ];
        aristotle_i18n::with_language("zh", || {
            for (name, w, h, dpi) in [
                ("downloads_ko2.png", 1264, 1680, 300),
                ("downloads_600x800.png", 600, 800, 167),
            ] {
                let profile = crate::geom::Screen::new(w, h, dpi).unwrap();
                let styles = Styles::new(FamilyId(0)).with_density(profile.density);
                let model = DownloadsScreen {
                    status: StatusLine {
                        clock: "14:30",
                        battery: Some(0.88),
                        charging: false,
                    },
                    rows: &rows,
                    active_count: 2,
                    completed_count: 1,
                    failed_count: 1,
                    has_finished: true,
                    page: 0,
                    pages: 2,
                };
                let (tree, _ui) = build(&styles, Size::new(w as i32, h as i32), &model);
                let mut ui =
                    crate::ui::Ui::with_screen(tree, TextEngine::new(make_fonts()), profile);
                ui.layout();
                ui.render();
                save_png(ui.screen(), &shots_dir.join(name));
            }
        });
    }
}
