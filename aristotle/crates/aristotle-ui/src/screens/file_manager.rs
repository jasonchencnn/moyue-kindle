// SPDX-License-Identifier: AGPL-3.0-or-later
//! Local file manager screen for viewing and deleting files on Kindle (`/mnt/us`)
//! and Kobo (`/mnt/onboard`).

use super::library::{page_of, status_line, StatusLine};
use crate::geom::{Insets, Size};
use crate::icons::Icon;
use crate::status::LoadingNodes;
use crate::text::{Align, Paragraph, TextEngine};
use crate::theme::{home_margin, Styles, CARD, INK, INK_MID, PAPER, RULE};
use crate::tree::{pages, ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};

pub mod action {
    use crate::tree::ActionId;
    pub const BACK: ActionId = 1;
    pub const UP_DIR: ActionId = 2;
    pub const PREV_PAGE: ActionId = 5;
    pub const NEXT_PAGE: ActionId = 6;
    pub const CONFIRM_DELETE: ActionId = 10;
    pub const CANCEL_DELETE: ActionId = 11;
    pub const CLOSE_DETAIL: ActionId = 12;
    /// `OPEN_BASE + i` opens directory `i` or views details for file `i`.
    pub const OPEN_BASE: ActionId = 100;
    /// `DELETE_BASE + i` requests delete confirmation for entry `i`.
    pub const DELETE_BASE: ActionId = 100_000;
}

/// One row in the local file manager directory listing.
#[derive(Clone, Debug)]
pub struct FileRow {
    pub name: String,
    pub is_dir: bool,
    pub size_label: String,
    pub protected: bool,
}

/// View data for the local file manager screen.
#[derive(Clone)]
pub struct FileManagerView<'a> {
    pub status: StatusLine<'a>,
    pub current_path: &'a str,
    pub can_go_up: bool,
    pub rows: &'a [FileRow],
    pub pending_delete: Option<&'a str>,
    pub detail: Option<&'a str>,
    pub message: Option<&'a str>,
}

/// Handles to dynamic nodes on the local file manager screen.
pub struct FileManagerUi {
    pub list: NodeId,
    pub pager_label: NodeId,
    pub prev: NodeId,
    pub next: NodeId,
    pub loading: LoadingNodes,
}

impl FileManagerUi {
    pub fn build(_text: &mut TextEngine, s: &Styles, v: &FileManagerView<'_>) -> (Tree, Self) {
        let zh = aristotle_i18n::language().starts_with("zh");
        let mut t = Tree::new();
        let bar = status_line(&mut t, s, &v.status);
        let status = t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar.root);

        let glyph = t.icon(Icon::ChevronLeft, 44, INK);
        let back = t.add(
            Node::new(Kind::MinSize(Size::new(72, 72)))
                .action(action::BACK)
                .feedback(Feedback::Invert),
            [glyph],
        );
        let title_text = if zh { "本地文件" } else { "Local Files" };
        let title = t.label(
            title_text,
            s.font_lg().bold().line_height(1.2).tracking(4.0),
        );
        let sp = t.spacer(1);
        let mut header_children = vec![back, title, sp];
        if v.can_go_up {
            let up_lbl = t.label(if zh { "上一级" } else { "Up" }, s.font_xs().bold());
            let up_pad = t.pad(Insets::vh(14, 24), up_lbl);
            let up_btn = t.add(
                Node::new(Kind::MinSize(Size::new(112, 68)))
                    .bg(CARD)
                    .border(2, INK, 16)
                    .action(action::UP_DIR)
                    .feedback(Feedback::Invert),
                [up_pad],
            );
            header_children.push(up_btn);
        }
        let header = t.add(Node::row(20).cross(Cross::Center), header_children);
        let header = t.fixed(None, Some(104), Some(header));
        let header = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);

        // Current path summary strip
        let path_p = Paragraph::plain(v.current_path, s.font_xs().gray(INK_MID), Align::Left);
        let path_node = t.text(path_p);
        let path_pad = t.pad(Insets::vh(12, 20), path_node);
        let path_bar = t.add(
            Node::new(Kind::MinSize(Size::new(0, 56)))
                .bg(CARD)
                .border(0, CARD, 14),
            [path_pad],
        );
        let path_wrap = t.pad(Insets::new(8, home_margin(), 10, home_margin()), path_bar);

        // Optional banner: delete confirmation, file detail, or status feedback
        let mut top_blocks = vec![status, header, path_wrap];
        if let Some(target) = v.pending_delete {
            let prompt = if zh {
                format!("确认永久删除「{target}」？此操作不可恢复。")
            } else {
                format!("Permanently delete \"{target}\"? This cannot be undone.")
            };
            let msg_node = t.text(Paragraph::plain(&prompt, s.font_sm().bold(), Align::Left));
            let cancel_btn = banner_button(
                &mut t,
                s,
                if zh { "取消" } else { "Cancel" },
                false,
                action::CANCEL_DELETE,
            );
            let confirm_btn = banner_button(
                &mut t,
                s,
                if zh { "确认删除" } else { "Delete" },
                true,
                action::CONFIRM_DELETE,
            );
            let btn_row = t.add(Node::row(16), [cancel_btn, confirm_btn]);
            let inner = t.add(Node::column(14), [msg_node, btn_row]);
            let card = t.add(
                Node::new(Kind::Padding(Insets::vh(18, 22)))
                    .bg(PAPER)
                    .border(2, INK, 18),
                [inner],
            );
            top_blocks.push(t.pad(Insets::new(0, home_margin(), 12, home_margin()), card));
        } else if let Some(detail) = v.detail {
            let msg_node = t.text(Paragraph::plain(detail, s.font_xs(), Align::Left));
            let close_btn = banner_button(
                &mut t,
                s,
                if zh { "关闭" } else { "Close" },
                false,
                action::CLOSE_DETAIL,
            );
            let inner = t.add(Node::column(12), [msg_node, close_btn]);
            let card = t.add(
                Node::new(Kind::Padding(Insets::vh(16, 22)))
                    .bg(CARD)
                    .border(2, INK, 18),
                [inner],
            );
            top_blocks.push(t.pad(Insets::new(0, home_margin(), 12, home_margin()), card));
        } else if let Some(msg) = v.message {
            let msg_node = t.text(Paragraph::plain(msg, s.font_xs().bold(), Align::Left));
            let card = t.add(
                Node::new(Kind::Padding(Insets::vh(14, 20)))
                    .bg(CARD)
                    .border(1, INK, 14),
                [msg_node],
            );
            top_blocks.push(t.pad(Insets::new(0, home_margin(), 10, home_margin()), card));
        }

        // Paginated directory rows
        let mut blocks = Vec::new();
        if v.rows.is_empty() {
            let empty_lbl = if zh { "此目录为空" } else { "This folder is empty" };
            let empty_node = t.text(Paragraph::plain(
                empty_lbl,
                s.font_sm().gray(INK_MID),
                Align::Center,
            ));
            blocks.push(t.pad(Insets::vh(48, 24), empty_node));
        } else {
            for (i, row) in v.rows.iter().enumerate() {
                let prefix = if row.is_dir {
                    if zh { "[目录] " } else { "[DIR] " }
                } else {
                    ""
                };
                let title_str = format!("{prefix}{}", row.name);
                let mut name_p = Paragraph::plain(&title_str, s.font_sm(), Align::Left);
                name_p.style.max_lines = Some(1);
                let name_node = t.text(name_p);

                let meta_text = if row.protected {
                    if zh {
                        format!("{} · 系统目录受保护", row.size_label)
                    } else {
                        format!("{} · Protected", row.size_label)
                    }
                } else {
                    row.size_label.clone()
                };
                let meta_node = t.label(&meta_text, s.font_xs().gray(INK_MID));
                let info_col = t.add(Node::column(4).flex(1), [name_node, meta_node]);
                let open_area = t.add(
                    Node::new(Kind::MinSize(Size::new(0, 72)))
                        .flex(1)
                        .action(action::OPEN_BASE + i as ActionId)
                        .feedback(Feedback::Invert),
                    [info_col],
                );

                let mut row_children = vec![open_area];
                if !row.protected {
                    let del_lbl = t.label(if zh { "删除" } else { "Del" }, s.font_xs().bold());
                    let del_pad = t.pad(Insets::vh(12, 18), del_lbl);
                    let del_btn = t.add(
                        Node::new(Kind::MinSize(Size::new(88, 64)))
                            .bg(PAPER)
                            .border(2, INK, 14)
                            .action(action::DELETE_BASE + i as ActionId)
                            .feedback(Feedback::Invert),
                        [del_pad],
                    );
                    row_children.push(del_btn);
                }

                let inner = t.add(Node::row(12).cross(Cross::Center), row_children);
                let padded = t.pad(Insets::vh(10, 18), inner);
                blocks.push(
                    t.add(
                        Node::new(Kind::MinSize(Size::new(0, 88)))
                            .bg(CARD)
                            .border(0, CARD, 16),
                        [padded],
                    ),
                );
            }
        }

        let list = t.add(pages(10).flex(1), blocks);
        let list_pad = t.pad(Insets::new(0, home_margin(), 12, home_margin()), list);
        let list_wrap = t.add(Node::column(0).flex(1), [list_pad]);
        top_blocks.push(list_wrap);

        // Bottom pager
        let prev_glyph = t.icon(Icon::ChevronLeft, 36, RULE);
        let prev_btn = t.add(
            Node::new(Kind::MinSize(Size::new(96, 72)))
                .bg(CARD)
                .border(0, CARD, 16)
                .action(action::PREV_PAGE)
                .feedback(Feedback::Invert),
            [prev_glyph],
        );
        let pager_label = t.text(Paragraph::plain("1 / 1", s.font_xs().gray(INK_MID), Align::Center));
        let pager_box = t.add(Node::column(0).flex(1), [pager_label]);
        let next_glyph = t.icon(Icon::ChevronRight, 36, INK);
        let next_btn = t.add(
            Node::new(Kind::MinSize(Size::new(96, 72)))
                .bg(CARD)
                .border(0, CARD, 16)
                .action(action::NEXT_PAGE)
                .feedback(Feedback::Invert),
            [next_glyph],
        );
        let pager = t.add(Node::row(16).cross(Cross::Center), [prev_btn, pager_box, next_btn]);
        let pager_pad = t.pad(Insets::new(8, home_margin(), 20, home_margin()), pager);
        let sep = t.add(Node::new(Kind::Fixed { w: None, h: Some(1) }).bg(RULE), []);
        top_blocks.push(sep);
        top_blocks.push(pager_pad);

        let root = t.add(Node::column(0).bg(PAPER), top_blocks);
        t.set_root(root);

        (
            t,
            Self {
                list,
                pager_label,
                prev: prev_glyph,
                next: next_glyph,
                loading: bar.loading,
            },
        )
    }

    pub fn sync_pager(&self, tree: &mut Tree) {
        let (page, total) = tree.page(self.list);
        let count = total.max(1);
        tree.set_text(self.pager_label, &page_of(page + 1, count));
        tree.set_icon_gray(self.prev, if page > 0 { INK } else { RULE });
        tree.set_icon_gray(self.next, if page + 1 < count { INK } else { RULE });
    }

    pub fn handle_pager(&self, tree: &mut Tree, action_id: ActionId) -> bool {
        let (page, total) = tree.page(self.list);
        match action_id {
            action::PREV_PAGE if page > 0 => {
                tree.set_page(self.list, page - 1);
                self.sync_pager(tree);
                true
            }
            action::NEXT_PAGE if page + 1 < total => {
                tree.set_page(self.list, page + 1);
                self.sync_pager(tree);
                true
            }
            _ => false,
        }
    }
}

fn banner_button(
    t: &mut Tree,
    s: &Styles,
    label: &str,
    primary: bool,
    id: ActionId,
) -> NodeId {
    let style = if primary {
        s.font_xs().bold().gray(PAPER)
    } else {
        s.font_xs().bold().gray(INK)
    };
    let txt = t.label(label, style);
    let pad = t.pad(Insets::vh(14, 24), txt);
    t.add(
        Node::new(Kind::MinSize(Size::new(0, 68)))
            .flex(1)
            .bg(if primary { INK } else { CARD })
            .border(if primary { 0 } else { 2 }, INK, 16)
            .action(id)
            .feedback(Feedback::Invert),
        [pad],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{FamilyId, Fonts};
    use crate::ui::Ui;

    #[test]
    fn file_manager_lays_out_cleanly() {
        let rows = vec![
            FileRow {
                name: "documents".into(),
                is_dir: true,
                size_label: "文件夹".into(),
                protected: false,
            },
            FileRow {
                name: "三体.epub".into(),
                is_dir: false,
                size_label: "1.8 MB".into(),
                protected: false,
            },
            FileRow {
                name: "system".into(),
                is_dir: true,
                size_label: "文件夹".into(),
                protected: true,
            },
        ];
        let view = FileManagerView {
            status: StatusLine {
                clock: "21:38",
                battery: Some(0.82),
                charging: false,
            },
            current_path: "/mnt/us",
            can_go_up: false,
            rows: &rows,
            pending_delete: None,
            detail: None,
            message: None,
        };
        for (w, h, dpi) in [(1264, 1680, 300), (600, 800, 167)] {
            let screen = aristotle_screen::Screen::new(w, h, dpi).unwrap();
            let mut text = TextEngine::new(Fonts::embedded());
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let (tree, ids) = FileManagerUi::build(&mut text, &styles, &view);
            let mut ui = Ui::with_screen(tree, text, screen);
            ui.layout();
            ids.sync_pager(&mut ui.tree);
            ui.render();
        }
    }
}
