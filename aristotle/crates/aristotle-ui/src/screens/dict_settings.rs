// SPDX-License-Identifier: AGPL-3.0-or-later
//! The dictionary manager, opened from the settings: where the dictionaries
//! are kept, the way to scan the device for more, and the installed ones
//! with the default choice.
//!
//! The scan and the folder picker are the screen the books and fonts use
//! (`scan.rs`): this page only remembers where the reader was, and the app
//! brings them back here.

use super::library::{page_of, status_line, StatusLine};
use crate::geom::{Insets, Size};
use crate::icons::Icon;
use crate::status::LoadingNodes;
use crate::text::{Align, Paragraph, TextEngine};
use crate::theme::{home_margin, PanelLayout, Styles, CARD, INK, INK_MID, PAPER, RULE};
use crate::tree::{pages, ActionId, Cross, Feedback, Kind, Node, NodeId, Tree};
use aristotle_i18n::{tf, tr, Msg};

pub mod action {
    use crate::tree::ActionId;
    /// Back to the settings.
    pub const BACK: ActionId = 1;
    /// Open the folder picker for the dictionaries folder.
    pub const CHANGE_FOLDER: ActionId = 2;
    /// Scan the device for StarDict dictionaries.
    pub const SCAN_LOCAL: ActionId = 3;
    /// The previous page of the dictionary list.
    pub const PREV_PAGE: ActionId = 4;
    /// The next page of the dictionary list.
    pub const NEXT_PAGE: ActionId = 5;
    /// Open the large-model translation settings (DICT-002).
    pub const LLM_TRANSLATE: ActionId = 6;
    /// The dictionary rows; `DICT_ITEM + i` makes the `i`th dictionary the
    /// default one.
    pub const DICT_ITEM: ActionId = 1 << 24;
}

/// The height of the header, in reference pixels.
const HEADER_H: i32 = 112;
/// The size of the back button, in reference pixels: the 9 mm target, so
/// the finger hits it without the hit test having to widen it.
const BACK_SIZE: i32 = 106;
/// The height of one installed dictionary row.
const ROW_H: i32 = 128;
/// The gap between two dictionary rows.
const ROW_GAP: i32 = 12;

/// One installed dictionary, as the list shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DictItem<'a> {
    /// The file stem, e.g. "grc-pl".
    pub id: &'a str,
    /// The `.ifo`'s `bookname`.
    pub name: &'a str,
    /// The language pair ("grc–pl"), or the book name when the file name
    /// does not say.
    pub label: &'a str,
    /// Whether the lookup index was built.
    pub ready: bool,
    /// Whether this is the default dictionary.
    pub is_default: bool,
}

/// Everything the dictionary manager shows.
pub struct DictSettingsView<'a> {
    pub screen: Size,
    pub status: StatusLine<'a>,
    /// The dictionaries folder, as a path to show.
    pub folder: &'a str,
    pub dicts: &'a [DictItem<'a>],
    /// The large-model translation line: off, unfinished, or the supplier
    /// and model that answer (DICT-002).
    pub llm_summary: &'a str,
}

/// Handles to the nodes that change after the layout.
pub struct DictSettingsUi {
    pub root: NodeId,
    pub loading: LoadingNodes,
    /// The pages of the installed list; `None` when no dictionary is there.
    pub list: Option<NodeId>,
    /// The label between the pager buttons.
    pub pager: Option<NodeId>,
}

impl DictSettingsUi {
    /// Builds the screen for the panel `v.screen` names.
    pub fn build(_text: &mut TextEngine, s: &Styles, v: &DictSettingsView<'_>) -> (Tree, Self) {
        let compact = PanelLayout::for_size(v.screen, s.density) == PanelLayout::Compact;
        let mut t = Tree::new();
        let bar = status_line(&mut t, s, &v.status);
        let status = t.pad(Insets::new(0, home_margin(), 0, home_margin()), bar.root);

        // Header: back, title.
        let back_glyph = t.icon(Icon::ChevronLeft, 40, INK);
        let back = t.add(
            Node::new(Kind::MinSize(Size::new(BACK_SIZE, BACK_SIZE)))
                .action(action::BACK)
                .feedback(Feedback::Invert),
            [back_glyph],
        );
        let title = t.label(
            tr(Msg::DictSettingsTitle),
            s.font_lg().bold().line_height(1.2).tracking(4.0),
        );
        let header = t.add(Node::row(20).cross(Cross::Center), [back, title]);
        let header = t.pad(Insets::new(0, home_margin(), 0, home_margin()), header);
        let header = t.fixed(None, Some(HEADER_H), Some(header));

        // The dictionaries folder and the way to change it.
        let folder_label = t.label(tr(Msg::DictFolderLabel), s.font_xs().gray(INK_MID));
        let mut folder_par = Paragraph::plain(
            v.folder.to_string(),
            s.font_base().bold().line_height(1.25),
            Align::Left,
        );
        folder_par.style.max_lines = Some(1);
        let folder_text = t.text(folder_par);
        let folder_words = t.add(
            Node::column(4).cross(Cross::Start).flex(1),
            [folder_label, folder_text],
        );
        let change_label = t.label(tr(Msg::DictChangeFolder), s.font_sm());
        let change_pad = t.pad(Insets::vh(24, 20), change_label);
        let change = t.add(
            Node::new(Kind::MinSize(Size::new(BACK_SIZE, BACK_SIZE)))
                .bg(PAPER)
                .border(2, INK, 16)
                .action(action::CHANGE_FOLDER)
                .feedback(Feedback::Invert),
            [change_pad],
        );
        let folder_row = t.add(Node::row(16).cross(Cross::Center), [folder_words, change]);
        let folder_pad = t.pad(Insets::new(18, 24, 18, 24), folder_row);
        let folder_card = t.add(Node::column(0).bg(CARD).border(0, 0, 20), [folder_pad]);
        // Tall enough for the 9 mm "change" target inside its padding.
        let folder_card = t.fixed(None, Some(146), Some(folder_card));
        let folder_card = t.pad(Insets::new(0, home_margin(), 0, home_margin()), folder_card);

        // The large-model translation entry: the same value card as the
        // folder's, one tap into its settings (DICT-002).
        let llm_title = t.label(tr(Msg::TranslateLlmTitle), s.font_sm().bold().gray(INK));
        let mut llm_value = Paragraph::plain(
            v.llm_summary,
            s.font_xs().gray(INK_MID).line_height(1.2),
            Align::Left,
        );
        llm_value.style.max_lines = Some(1);
        let llm_value = t.text(llm_value);
        let llm_words = t.add(
            Node::column(4).cross(Cross::Start).flex(1),
            [llm_title, llm_value],
        );
        let llm_chevron = t.icon(Icon::ChevronRight, 34, INK_MID);
        let llm_row = t.add(Node::row(12).cross(Cross::Center), [llm_words, llm_chevron]);
        let llm_pad = t.pad(Insets::vh(14, 20), llm_row);
        let llm_inner = t.add(Node::column(0).bg(CARD).border(0, 0, 18), [llm_pad]);
        let llm_inner = t.pad(Insets::new(0, home_margin(), 0, home_margin()), llm_inner);
        let llm_card = t.add(
            Node::new(Kind::MinSize(Size::new(0, BACK_SIZE)))
                .action(action::LLM_TRANSLATE)
                .feedback(Feedback::Invert)
                .full_width_invert(true),
            [llm_inner],
        );

        // The black primary button: scan the device for dictionaries.
        let scan_text = t.label(tr(Msg::DictScanLocal), s.font_base().bold().gray(PAPER));
        let scan_align = t.align(0.5, 0.5, scan_text);
        let scan = t.add(
            Node::new(Kind::Fixed {
                w: None,
                h: Some(BACK_SIZE),
            })
            .bg(INK)
            .border(0, INK, 20)
            .action(action::SCAN_LOCAL)
            .feedback(Feedback::Invert),
            [scan_align],
        );
        let scan = t.pad(Insets::new(0, home_margin(), 0, home_margin()), scan);

        // The installed dictionaries.
        let installed = tf!(Msg::DictInstalled, count = v.dicts.len());
        let list_title = t.label(&installed, s.font_sm().bold().line_height(1.2));
        let list_title = t.pad(Insets::new(0, home_margin(), 0, home_margin()), list_title);

        let mut list = None;
        let mut pager = None;
        let list_body = if v.dicts.is_empty() {
            let mut hint_par = Paragraph::plain(
                tr(Msg::DictNone),
                s.font_sm().gray(INK_MID).line_height(1.35),
                Align::Left,
            );
            hint_par.style.max_lines = Some(6);
            let hint = t.text(hint_par);
            let hint_pad = t.pad(Insets::new(20, 24, 20, 24), hint);
            let card = t.add(Node::column(0).bg(CARD).border(0, 0, 20), [hint_pad]);
            t.add(Node::column(0).flex(1), [card])
        } else {
            let mut rows: Vec<NodeId> = Vec::new();
            for (i, dict) in v.dicts.iter().enumerate() {
                if i > 0 {
                    rows.push(t.gap(1, ROW_GAP));
                }
                rows.push(Self::dict_row(
                    &mut t,
                    s,
                    dict,
                    action::DICT_ITEM + i as ActionId,
                ));
            }
            let list_node = t.add(pages(0).flex(1), rows);
            list = Some(list_node);
            let list_wrap = t.pad(Insets::new(0, home_margin(), 0, home_margin()), list_node);
            let list_wrap = t.add(Node::column(0).flex(1), [list_wrap]);
            let (pager_row, pager_label) = Self::pager(&mut t, s);
            pager = Some(pager_label);
            t.add(Node::column(0).flex(1), [list_wrap, pager_row])
        };

        let gap_folder = t.gap(1, 8);
        let gap_llm = t.gap(1, 8);
        let gap_scan = t.gap(1, if compact { 12 } else { 24 });
        let gap_title = t.gap(1, 10);
        let body = t.add(
            Node::column(0),
            [
                folder_card,
                gap_folder,
                llm_card,
                gap_llm,
                scan,
                gap_scan,
                list_title,
                gap_title,
                list_body,
            ],
        );
        let body = t.add(Node::column(0).flex(1), [body]);
        let root = t.add(Node::column(0).bg(PAPER), [status, header, body]);
        t.set_root(root);
        (
            t,
            DictSettingsUi {
                root,
                loading: bar.loading,
                list,
                pager,
            },
        )
    }

    /// One installed dictionary: the book name, the language pair and the
    /// index state, the default mark, and the tap that makes it default.
    fn dict_row(t: &mut Tree, s: &Styles, dict: &DictItem<'_>, id: ActionId) -> NodeId {
        let mut name_par =
            Paragraph::plain(dict.name, s.font_sm().bold().line_height(1.2), Align::Left);
        name_par.style.max_lines = Some(1);
        let name = t.text(name_par);
        let status = if dict.ready {
            tr(Msg::DictStatusReady)
        } else {
            tr(Msg::DictStatusIndexing)
        };
        let sub = format!("{} · {status}", dict.label);
        let mut sub_par =
            Paragraph::plain(sub, s.font_xs().gray(INK_MID).line_height(1.2), Align::Left);
        sub_par.style.max_lines = Some(1);
        let sub = t.text(sub_par);
        let words = t.add(Node::column(4).cross(Cross::Start).flex(1), [name, sub]);

        let mut columns = vec![words];
        if dict.is_default {
            let badge = t.label(tr(Msg::DictDefaultBadge), s.font_xs().gray(INK));
            let badge_pad = t.pad(Insets::new(8, 14, 8, 14), badge);
            let badge_box = t.add(
                Node::new(Kind::MinSize(Size::new(0, 48)))
                    .bg(PAPER)
                    .border(2, INK, 12),
                [badge_pad],
            );
            columns.push(badge_box);
        }
        let row = t.add(Node::row(16).cross(Cross::Center), columns);
        let row_pad = t.pad(Insets::new(10, 20, 10, 20), row);
        let card = t.add(Node::column(0).bg(CARD).border(0, 0, 18), [row_pad]);
        let card = t.fixed(None, Some(ROW_H), Some(card));
        t.add(
            Node::new(Kind::MinSize(Size::new(0, ROW_H)))
                .action(id)
                .feedback(Feedback::Invert)
                .full_width_invert(true),
            [card],
        )
    }

    /// The page turner under the installed list: its row and the label in
    /// the middle, which carries the page number.
    fn pager(t: &mut Tree, s: &Styles) -> (NodeId, NodeId) {
        let prev = t.icon(Icon::ChevronLeft, 44, INK);
        let prev_pad = t.pad(Insets::all(22), prev);
        let prev_btn = t.add(
            Node::new(Kind::MinSize(Size::new(BACK_SIZE, BACK_SIZE)))
                .action(action::PREV_PAGE)
                .feedback(Feedback::Invert),
            [prev_pad],
        );
        let label = t.text(Paragraph::plain(
            page_of(1, 1),
            s.font_sm().line_height(1.3),
            Align::Center,
        ));
        let center = t.add(Node::column(0).cross(Cross::Center).flex(1), [label]);
        let next = t.icon(Icon::ChevronRight, 44, INK);
        let next_pad = t.pad(Insets::all(22), next);
        let next_btn = t.add(
            Node::new(Kind::MinSize(Size::new(BACK_SIZE, BACK_SIZE)))
                .action(action::NEXT_PAGE)
                .feedback(Feedback::Invert),
            [next_pad],
        );
        let row = t.add(
            Node::row(0).cross(Cross::Center),
            [prev_btn, center, next_btn],
        );
        let row = t.fixed(None, Some(BACK_SIZE), Some(row));
        let row = t.pad(Insets::new(0, home_margin(), 0, home_margin()), row);
        let gap = t.gap(1, 4);
        let rule = t.rule(1, RULE);
        (t.add(Node::column(0), [gap, rule, row]), label)
    }

    /// Writes the page the list is on and dims the buttons that cannot be
    /// used, once the layout has counted the pages.
    pub fn sync_pager(&self, t: &mut Tree) {
        let Some(list) = self.list else {
            return;
        };
        let Some(pager) = self.pager else {
            return;
        };
        let (page, count) = t.page(list);
        let count = count.max(1);
        t.set_text(pager, &page_of(page + 1, count));
    }

    /// Turns the installed list one page forward or back.
    pub fn handle_pager(&self, t: &mut Tree, id: ActionId) -> bool {
        let Some(list) = self.list else {
            return false;
        };
        let (page, count) = t.page(list);
        match id {
            action::PREV_PAGE if page > 0 => {
                t.set_page(list, page - 1);
                self.sync_pager(t);
                true
            }
            action::NEXT_PAGE if page + 1 < count => {
                t.set_page(list, page + 1);
                self.sync_pager(t);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Rect, SCREEN_HEIGHT, SCREEN_WIDTH};

    fn rows() -> Vec<DictItem<'static>> {
        vec![
            DictItem {
                id: "grc-pl",
                name: "Ancient Greek–Polish",
                label: "grc–pl",
                ready: true,
                is_default: true,
            },
            DictItem {
                id: "la-pl",
                name: "Latin–Polish",
                label: "la–pl",
                ready: false,
                is_default: false,
            },
        ]
    }

    fn view<'a>(dicts: &'a [DictItem<'a>]) -> DictSettingsView<'a> {
        DictSettingsView {
            screen: Size::new(SCREEN_WIDTH, SCREEN_HEIGHT),
            status: StatusLine {
                clock: "21:38",
                battery: Some(0.82),
                charging: false,
            },
            folder: "/mnt/us/dictionaries",
            dicts,
            llm_summary: "DeepSeek · deepseek-chat",
        }
    }

    #[test]
    fn the_manager_paints_the_folder_the_scan_and_the_list() {
        let mut text = TextEngine::new(crate::text::Fonts::embedded());
        let styles = Styles::new(crate::text::FamilyId(0));
        let dicts = rows();
        let (mut tree, ui) = DictSettingsUi::build(&mut text, &styles, &view(&dicts));
        tree.layout(Rect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT), &mut text);
        let mut canvas = crate::canvas::Canvas::new(SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        let mut painter =
            crate::canvas::Painter::new(&mut canvas, Rect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT));
        tree.paint(&mut painter, &mut text);
        let non_white = canvas.pixels.iter().filter(|&&p| p < 250).count();
        assert!(
            non_white > 100_000,
            "the dictionary manager rendered blank or collapsed: non_white={non_white}"
        );
        // The scan button, the folder button and one row are on the screen.
        let actions: Vec<ActionId> = (0..tree.len())
            .filter_map(|i| tree.node(NodeId(i as u32)).action)
            .collect();
        for wanted in [
            action::BACK,
            action::CHANGE_FOLDER,
            action::SCAN_LOCAL,
            action::LLM_TRANSLATE,
            action::DICT_ITEM,
        ] {
            assert!(actions.contains(&wanted), "action {wanted} is missing");
        }
        assert!(ui.list.is_some(), "the installed list is paged");
        assert!(ui.pager.is_some(), "the list has a pager");
    }

    #[test]
    fn an_empty_list_shows_the_hint_instead_of_a_pager() {
        aristotle_i18n::with_language("en", || {
            let mut text = TextEngine::new(crate::text::Fonts::embedded());
            let styles = Styles::new(crate::text::FamilyId(0));
            let (mut tree, ui) = DictSettingsUi::build(&mut text, &styles, &view(&[]));
            tree.layout(Rect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT), &mut text);
            assert!(ui.list.is_none());
            assert!(ui.pager.is_none());
            let hint = (0..tree.len()).any(|i| match &tree.node(NodeId(i as u32)).kind {
                crate::tree::Kind::Text { para, .. } => {
                    para.spans.iter().any(|s| s.text.contains("StarDict"))
                }
                _ => false,
            });
            assert!(hint, "the empty state names the StarDict files");
        });
    }
}
