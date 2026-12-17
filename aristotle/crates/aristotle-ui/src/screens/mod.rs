// SPDX-License-Identifier: AGPL-3.0-or-later
//! The screens: the home page, library and shelves, settings, the "mine"
//! page, the network screens (sync, catalogs), the screensaver, and the
//! reader page and menu.
//!
//! These are real trees built from the toolkit. The reader app feeds them
//! from the library index and the device; the desktop preview and the
//! tests feed them sample data.

pub mod about;
pub mod bluetooth_settings;
pub mod book_actions;
pub mod book_stats;
pub mod booksource_shelf;
pub mod calendar;
pub mod cloud;
pub mod coming_soon;
pub mod dict_settings;
pub mod downloads;
pub mod file_manager;
pub mod home;
pub mod jianguoyun_login;
pub mod jianguoyun_shelf;
pub mod key_settings;
pub mod library;
pub mod marks;
pub mod mine;
pub mod network;
pub mod ota;
pub mod pin_lock;
pub mod proxy_settings;
pub mod quick_panel;
pub mod quote_add;
pub mod quotes;
pub mod reader;
pub mod reader_bars;
pub mod readest_edit;
pub mod readest_login;
pub mod readest_status;
pub mod scan;
pub mod search;
pub mod selection;
pub mod settings;
pub mod sheet;
pub mod sleep;
pub mod sleep_images;
pub mod time_settings;
pub mod toc;
pub mod transition;
pub mod translate;
pub mod translate_settings;
pub mod tts_player;
pub mod tts_settings;
pub mod typeset;
pub mod weread_login;
pub mod weread_shelf;
pub mod wifi;
pub mod wifi_settings;
pub mod zlibrary;

use crate::geom::Insets;
use crate::icons::Icon;
use crate::text::TextStyle;
use crate::theme::INK;
use crate::tree::{ActionId, Kind, Node, NodeId, Tree};

/// An icon in a 9 mm square button that inverts while pressed.
pub fn icon_button(t: &mut Tree, icon: Icon, size: i32, action: ActionId) -> NodeId {
    let i = t.icon(icon, size, INK);
    t.button(Node::plain(), i, action)
}

/// A text button padded to at least 9 mm in both directions.
pub fn text_button(t: &mut Tree, label: &str, style: TextStyle, action: ActionId) -> NodeId {
    let l = t.label(label, style);
    let p = t.pad(Insets::vh(0, 24), l);
    t.button(Node::plain(), p, action)
}

/// A segmented control: equal cells in a rounded frame, the selected one
/// shown as an inverted pill. Cell `i` sends `first_action + i`.
pub fn segmented(
    t: &mut Tree,
    cells: Vec<NodeId>,
    selected: usize,
    first_action: ActionId,
) -> NodeId {
    let mut row = Vec::new();
    for (i, content) in cells.into_iter().enumerate() {
        let pill = t.add(
            Node::new(Kind::Align { x: 0.5, y: 0.5 })
                .border(0, INK, 12)
                .inverted(i == selected),
            [content],
        );
        let cell = t.add(
            Node::new(Kind::Padding(Insets::all(7)))
                .border(0, INK, 14)
                .action(first_action + i as ActionId),
            [pill],
        );
        row.push(
            t.add(
                Node::new(Kind::Fixed {
                    w: None,
                    h: Some(crate::geom::MIN_TARGET),
                })
                .flex(1),
                [cell],
            ),
        );
    }
    t.add(Node::row(0).border(3, INK, 18), row)
}

pub mod moyue;
