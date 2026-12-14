// SPDX-License-Identifier: AGPL-3.0-or-later
//! The first screen of the app.
//!
//! The layout is the one of the prototype in `docs/ui/prototype-v2`, and
//! the screenshot `docs/ui/prototype-v2/reference/home.png` is the
//! yardstick: the clock card, the card of the book being read with the
//! desk cat fishing from it, the three statistics, the books opened lately
//! and the quotation of the day.
//!
//! Everything the screen shows is read once, when it is built: the books of
//! the library, the statistics of today, the quotation and the lunar
//! calendar. Nothing here keeps a timer or a thread alive; the clock ticks
//! by the app changing one word of the tree, which touches one small
//! rectangle of the screen.

use super::library::{Book, StatusLine};
use crate::geom::{Insets, Rect, Size};
use crate::icons::Icon;
use crate::layout_spec::{HomeSpec, HomeType, RecentSpec};
use crate::status::{self, LoadingNodes, StatusBar};
use crate::text::{Align, Paragraph, TextEngine, TextStyle};
use crate::theme::{home_margin, Styles, CARD_BG, INK, INK_2, PAPER, RULE};
use crate::tree::{
    ActionId, Constraints, Cross, Feedback, Kind, Node, NodeId, PaintCx, Tree, Widget,
};
use crate::widgets::Cover;
use aristotle_i18n::{tf, tr, Msg};

use crate::theme_render::{self, PreparedPage, RenderedPage, Variables};

pub mod lunar;
pub mod pet;
pub mod quotes;

pub mod action {
    use crate::tree::ActionId;
    /// The card of the book being read.
    pub const RESUME: ActionId = 1;
    /// The cell that leads to the whole library.
    pub const ALL_BOOKS: ActionId = 2;
    /// `RECENT + i` opens the `i`-th book of the recent row.
    pub const RECENT: ActionId = 10;
    /// The button that asks for another quotation.
    pub const NEXT_QUOTE: ActionId = 20;
    /// The desk pet: tapping it cycles through the built-in desk pets.
    pub const PET: ActionId = 21;
}

/// The side of the dots that show the page of the recent block.
const DOT: i32 = 12;
/// How many books the recent block shows on one page.
pub const RECENT_PER_PAGE: usize = 3;
/// How many pages of recent books the home screen holds.
pub const RECENT_PAGES: usize = 3;
/// How many books the recent block holds at most.
pub const RECENT_BOOKS: usize = RECENT_PER_PAGE * RECENT_PAGES;

/// How the clock card looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClockStyle {
    /// A big time on the left, the date and the lunar calendar on the
    /// right. The default.
    #[default]
    BigLunar,
    /// A big time on the left, the weekday big on the right.
    BigWeek,
    /// One line: the time on the left, the date on the right.
    Line,
    /// No clock card: the status bar shows the time instead.
    Off,
}

impl ClockStyle {
    /// Every style, in the order the settings offer them.
    pub const ALL: [ClockStyle; 4] = [
        ClockStyle::BigLunar,
        ClockStyle::BigWeek,
        ClockStyle::Line,
        ClockStyle::Off,
    ];
}

/// What the clock card says.
#[derive(Clone, Debug, Default)]
pub struct ClockText {
    /// "21:38".
    pub time: String,
    /// "11月4日 星期三".
    pub date: String,
    /// "11月4日".
    pub month_day: String,
    /// "星期三".
    pub weekday: String,
    /// "丙午年 九月廿六".
    pub lunar: String,
    /// The lunar month and day alone: "九月廿六".
    pub lunar_short: String,
    /// "立冬前三日", when a solar term is within a week.
    pub term: Option<String>,
}

/// The three numbers of the statistics row.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Minutes read today.
    pub today_minutes: u32,
    /// Days read in a row.
    pub streak_days: u32,
    /// Hours read this week.
    pub week_hours: f32,
}

/// What the home screen shows.
pub struct Home<'a> {
    /// The book being read.
    pub reading: Option<&'a Book>,
    /// The books opened most recently, at most [`RECENT_BOOKS`] of them.
    pub recent: &'a [Book],
    /// The facts of the status bar.
    pub status: StatusLine<'a>,
    /// The style of the clock card.
    pub clock: ClockStyle,
    /// What the clock card says.
    pub clock_text: ClockText,
    /// The statistics, when the row of them is on.
    pub stats: Option<Stats>,
    /// The quotation, when the card of it is on.
    pub quote: Option<&'a quotes::QuoteItem>,
    /// Whether the desk pet is shown on the reading card.
    pub pet: bool,
    /// Which desk pet illustration is shown when [`Self::pet`] is on.
    pub pet_kind: pet::PetKind,
}

/// The words of the quotation card.
pub struct QuoteNodes {
    /// The quotation itself.
    pub text: NodeId,
    /// The line under it: the author and the book.
    pub byline: NodeId,
    /// The words of the mark the app's own quotations carry.
    pub mark: NodeId,
    /// The box around the mark.
    pub mark_box: NodeId,
}

/// Handles to the nodes of the home screen.
pub struct HomeUi {
    /// The card of the book being read, when there is one.
    pub card: Option<NodeId>,
    /// The dark "Continue reading >" button inside the reading card, used to
    /// anchor the desk pet snugly onto its top edge.
    pub continue_btn: Option<NodeId>,
    /// The area the blocks of the screen live in.
    pub content: NodeId,
    /// The navigation bar at the foot of the screen.
    pub nav: NodeId,
    /// The desk pet, when it is on.
    pub pet: Option<NodeId>,
    /// The stack slot holding the positioned tap target for the desk pet.
    pet_hit: Option<NodeId>,
    /// The time of the clock card, when there is one.
    pub clock: Option<NodeId>,
    /// The time in the status bar, when the clock card is off.
    pub status_time: Option<NodeId>,
    /// The words of the quotation card.
    pub quote: Option<QuoteNodes>,
    /// The cells of the recent block, in the order the books come.
    pub recent: Vec<NodeId>,
    /// The pages of the recent block.
    pub recent_pages: NodeId,
    /// The dots that show which page of the recent block is up.
    pub dots: Vec<NodeId>,
    /// The loading area in the middle of the status line, hidden.
    pub loading: LoadingNodes,
    /// Panel density used to scale the desk cat on compact/low-DPI panels.
    density: crate::geom::Density,
    themed: Option<RenderedPage>,
}

impl HomeUi {
    /// Builds the home screen.
    ///
    /// `screen_w` is the width of the panel in its own pixels. The clock
    /// card needs it to know whether the date and the solar term fit on
    /// one line: a language with longer words needs a second line.
    pub fn build(text: &mut TextEngine, s: &Styles, home: &Home, screen_w: i32) -> (Tree, Self) {
        let est_h = (screen_w as i64 * 4 / 3) as i32;
        Self::build_for_size(text, s, home, Size::new(screen_w, est_h))
    }

    /// Builds the home screen for a panel of `size` native pixels.
    ///
    /// The sizes come from the [`HomeSpec`] of the panel: six-inch panels
    /// get the prototype's roomy rhythm, the 7-inch flagship the reference
    /// look, the 10-inch one a table of its own, and a panel held sideways
    /// the tight landscape table.
    pub fn build_for_size(
        text: &mut TextEngine,
        s: &Styles,
        home: &Home,
        size: Size,
    ) -> (Tree, Self) {
        let spec = HomeSpec::for_size(size, s.density);
        let ty = Type::new(s, &spec.ty);
        let mut t = Tree::new();
        let screen_w = size.w;

        // The status bar: the slogan on the left, the loading area in the
        // middle and the wireless link with the charge and its battery on
        // the right. It stands above the padded area of the blocks, the way
        // the prototype has it: the bar is 88 px tall and the blocks start
        // `top_pad` below it.
        let bar = status_bar(&mut t, &ty, &home.status, home.clock);
        let status_time = bar.time;
        let status = t.add(
            Node::new(Kind::Padding(Insets::new(
                0,
                home_margin(),
                0,
                home_margin(),
            ))),
            [bar.root],
        );

        // The clock card, when there is one.
        let mut inner = Vec::new();
        let clock = match home.clock {
            ClockStyle::Off => None,
            style => {
                let (card, time) = clock_card(
                    &mut t,
                    text,
                    s,
                    &ty,
                    style,
                    &home.clock_text,
                    screen_w,
                    spec,
                );
                inner.push(card);
                Some(time)
            }
        };

        // The blocks of the screen: the card of the book being read, the
        // statistics, the books opened lately and the quotation.
        let mut blocks = Vec::new();
        let mut card = None;
        let mut continue_btn = None;
        if let Some(b) = home.reading {
            let (c, btn) = reading_card(&mut t, text, s, &ty, b, spec);
            blocks.push(c);
            card = Some(c);
            continue_btn = Some(btn);
        } else {
            // Nothing to continue: the screen says so rather than leaving a
            // hole where the card would be.
            let hint = t.text(Paragraph::plain(
                tr(Msg::HomeNoReading),
                ty.meta.clone().gray(INK_2),
                Align::Left,
            ));
            blocks.push(hint);
        }
        if let Some(st) = home.stats {
            blocks.push(stats_row(&mut t, &ty, st, spec));
        }
        let recent = recent_block(&mut t, s, &ty, home.recent, spec);
        blocks.push(recent.block);
        let quote = home.quote.map(|q| quote_card(&mut t, &ty, q, spec));

        // The blocks stand apart. The spare height is shared by the gaps
        // instead of collecting above the quotation: every gap keeps its
        // minimum and then breathes by its weight, so a Paperwhite 3 has
        // four even gaps rather than one 200 px band. Without the quotation
        // the gaps that remain take a share too, and the space under the
        // last block does as well, so the screen does not end in a single
        // dead band under the books.
        let gap_weight = if quote.is_some() {
            spec.gap_weight
        } else {
            spec.open_gap_weight
        };
        let mut content_children = Vec::new();
        for &block in &blocks {
            content_children.push(t.gap(0, spec.block_gap));
            if gap_weight > 0 {
                content_children.push(t.spacer(gap_weight));
            }
            content_children.push(block);
        }
        let quote_nodes = match quote {
            Some((node, nodes)) => {
                content_children.push(t.gap(0, spec.quote_gap));
                if spec.quote_weight > 0 {
                    content_children.push(t.spacer(spec.quote_weight));
                }
                content_children.push(node);
                Some(nodes)
            }
            None => {
                if spec.tail_weight > 0 {
                    content_children.push(t.spacer(spec.tail_weight));
                }
                None
            }
        };
        let content = t.add(Node::column(0).flex(1), content_children);

        // The clock card and the blocks share the padded area between the
        // status bar and the navigation bar.
        inner.push(content);
        let inner = t.add(Node::column(0).flex(1), inner);
        let inner = t.add(
            Node::new(Kind::Padding(Insets::new(
                spec.top_pad,
                home_margin(),
                spec.bottom_pad,
                home_margin(),
            )))
            .flex(1),
            [inner],
        );
        let nav = crate::nav::build(&mut t, s, crate::nav::Tab::Home);
        let main = t.add(Node::column(0), [status, inner, nav.root]);

        // The desk pet draws over the whole screen: the main figure on the
        // reading card and its optional accessory in the right margin. A
        // dedicated positioned hit slot sits above it so tapping the pet hits
        // `action::PET` without falling through to `action::RESUME`.
        let (pet_node, pet_hit) = if home.pet {
            let p = t.custom(pet::Pet::with_kind(home.pet_kind));
            let hit = t.add(Node::new(Kind::Stack), []);
            (Some(p), Some(hit))
        } else {
            (None, None)
        };
        let root = match (pet_node, pet_hit) {
            (Some(p), Some(hit)) => t.add(Node::new(Kind::Stack), [main, p, hit]),
            _ => main,
        };
        t.set_root(root);
        (
            t,
            HomeUi {
                card,
                continue_btn,
                content,
                nav: nav.root,
                pet: pet_node,
                pet_hit,
                clock,
                status_time,
                quote: quote_nodes,
                recent: recent.cells,
                recent_pages: recent.pages,
                dots: recent.dots,
                loading: bar.loading,
                density: s.density,
                themed: None,
            },
        )
    }

    /// Builds the native home, or replaces its visual layout with a prepared theme.
    pub fn build_with_theme(
        text: &mut TextEngine,
        styles: &Styles,
        home: &Home<'_>,
        size: Size,
        theme: Option<(&PreparedPage, &Variables)>,
    ) -> (Tree, Self) {
        let (mut tree, mut view) = Self::build_for_size(text, styles, home, size);
        if let Some((page, vars)) = theme {
            use crate::nav::{action::TAB, Tab};
            let book = |id: crate::tree::ActionId| {
                home.recent.get(id.saturating_sub(action::RECENT) as usize)
            };
            let themed = page.compose(
                &mut tree,
                vars,
                |id| match id {
                    action::RESUME => home.reading.is_some(),
                    action::NEXT_QUOTE => home.quote.is_some(),
                    action::ALL_BOOKS => true,
                    id if (TAB..TAB + 3).contains(&id) => true,
                    id => book(id).is_some(),
                },
                |t, id, font| {
                    if id == action::NEXT_QUOTE {
                        return theme_render::native_icon(t, Icon::Refresh);
                    }
                    let label = match id {
                        action::RESUME => home.reading.map_or("", |b| b.title.as_str()),
                        action::ALL_BOOKS => tr(Msg::HomeAllBooks),
                        id if (TAB..TAB + 3).contains(&id) => Tab::ALL[(id - TAB) as usize].label(),
                        id => book(id).map_or("", |b| b.title.as_str()),
                    };
                    theme_render::native_label(t, label, font)
                },
            );
            tree.set_root(themed.root);
            view.pet = None;
            view.pet_hit = None;
            view.themed = Some(themed);
        }
        (tree, view)
    }

    /// Updates the dynamic text in the active theme.
    pub fn update_theme(&self, tree: &mut Tree, vars: &Variables) {
        if let Some(themed) = &self.themed {
            themed.update(tree, vars);
        }
    }

    /// Fills the dots of the recent block after its page has changed.
    pub fn sync(&self, t: &mut Tree) {
        let (page, _) = t.page(self.recent_pages);
        for (i, &dot) in self.dots.iter().enumerate() {
            t.set_bg(dot, if i == page { INK } else { RULE });
        }
    }

    /// Puts the desk cat where the laid-out screen says it goes. The tree
    /// has to be laid out first: the cat hangs from the reading card and
    /// the fish bites in the navigation bar.
    ///
    /// The cat sits on the card of the book being read, so a library with
    /// nothing to continue has no cat, no line and no fish.
    pub fn place_pet(&self, t: &mut Tree) {
        let Some(id) = self.pet else { return };
        let content = t.rect(self.content);
        let nav = t.rect(self.nav);
        let card_rect = self.card.map(|c| t.rect(c));
        let btn_rect = self.continue_btn.map(|b| t.rect(b));
        let mine_right = mine_content_right(t, nav, self.density);
        let hit_rect = {
            let Some(widget) = t.widget_mut::<pet::Pet>(id) else {
                return;
            };
            match card_rect {
                Some(card_rect) => {
                    widget.active = true;
                    widget.geometry = match btn_rect {
                        Some(btn) if !btn.is_empty() => pet::Geometry::for_card_kind_anchored(
                            widget.kind,
                            content,
                            card_rect,
                            btn,
                            nav.right(),
                            nav,
                            mine_right,
                            self.density,
                        ),
                        _ => pet::Geometry::for_card_kind(
                            widget.kind,
                            content,
                            card_rect,
                            nav.right(),
                            nav.y,
                            self.density,
                        ),
                    };
                    widget.hit_rect()
                }
                None => {
                    widget.active = false;
                    Rect::default()
                }
            }
        };
        self.sync_pet_hit(t, hit_rect);
    }

    /// Switches the desk pet to `kind`, recalculates its geometry and tap
    /// target, and invalidates the pet overlay so old and new regions repaint
    /// without ghosting.
    pub fn set_pet_kind(&self, t: &mut Tree, kind: pet::PetKind) {
        let Some(id) = self.pet else { return };
        {
            let Some(widget) = t.widget_mut::<pet::Pet>(id) else {
                return;
            };
            widget.kind = kind;
        }
        self.place_pet(t);
        t.invalidate(id, crate::tree::Refresh::Auto);
    }

    fn sync_pet_hit(&self, t: &mut Tree, hit_rect: Rect) {
        let Some(slot) = self.pet_hit else { return };
        if hit_rect.is_empty() {
            t.set_children(slot, Vec::new());
            t.set_hidden(slot, true);
            return;
        }
        t.set_hidden(slot, false);
        let screen = t.rect(slot);
        let clipped = if screen.is_empty() {
            hit_rect
        } else {
            hit_rect.intersect(&screen).unwrap_or_default()
        };
        let mut target_node = Node::plain().action(action::PET).feedback(Feedback::None);
        target_node.rect = clipped;
        let target = t.add(target_node, []);
        let mut pos_node = Node::new(Kind::Positioned(hit_rect));
        pos_node.rect = if screen.is_empty() { hit_rect } else { screen };
        let positioned = t.add(pos_node, [target]);
        t.set_children(slot, vec![positioned]);
    }

    /// Changes the time the clock card shows. Only the word changes, so
    /// only the rectangle of that word goes out.
    pub fn set_time(&self, t: &mut Tree, time: &str) {
        if let Some(node) = self.clock {
            t.set_text(node, time);
        }
        if let Some(node) = self.status_time {
            t.set_text(node, time);
        }
    }

    /// Changes the quotation, and the line under it.
    pub fn set_quote(&self, t: &mut Tree, q: &quotes::QuoteItem, brand: &str) {
        let Some(nodes) = &self.quote else { return };
        t.set_text(nodes.text, &format!("「{}」", q.text));
        if q.is_original {
            t.set_text(nodes.byline, "");
            t.set_text(nodes.mark, brand);
            t.set_hidden(nodes.mark_box, false);
        } else {
            t.set_text(nodes.byline, &format!("—— {}{}", q.author, q.source));
            t.set_text(nodes.mark, "");
            t.set_hidden(nodes.mark_box, true);
        }
    }
}

/// The type of the home screen, in the prototype's pixels.
struct Type {
    /// The big time of the clock card: 160 px.
    clock: TextStyle,
    /// The time of the one-line clock: 96 px.
    clock_line: TextStyle,
    /// The weekday of the "big weekday" clock: 56 px.
    weekday: TextStyle,
    /// The title of the book being read: 64 px.
    book: TextStyle,
    /// A number of the statistics row: 48 px.
    number: TextStyle,
    /// A section title, a date: 40 px.
    section: TextStyle,
    /// A date that is not a title: 40 px.
    date: TextStyle,
    /// The quotation: 40 px.
    quote: TextStyle,
    /// The lunar calendar: 36 px.
    lunar: TextStyle,
    /// The words on a black button: 36 px.
    button: TextStyle,
    /// A line of metadata: 34 px.
    meta: TextStyle,
    /// The title of a book in the recent row: 34 px.
    recent: TextStyle,
    /// A percentage: 40 px.
    percent: TextStyle,
    /// A small label: 32 px.
    small: TextStyle,
    /// The words of a chip: 32 px.
    chip: TextStyle,
}

impl Type {
    fn new(s: &Styles, t: &HomeType) -> Self {
        let make = |size: f32, lh: f32, bold: bool| {
            // The sizes are the prototype's, in reference pixels.
            let st = TextStyle::new(s.family, size)
                .at_density(s.density)
                .line_height(lh);
            if bold {
                st.bold()
            } else {
                st
            }
        };
        Type {
            clock: make(t.clock, t.clock_lh, false),
            clock_line: make(t.clock_line, t.clock_line_lh, true),
            weekday: make(t.weekday, t.weekday_lh, true),
            book: make(t.book, t.book_lh, true),
            number: make(t.number, t.number_lh, true),
            section: make(t.section, t.section_lh, true),
            date: make(t.date, t.date_lh, false),
            quote: make(t.quote, t.quote_lh, false),
            lunar: make(t.lunar, t.lunar_lh, false),
            button: make(t.button, t.button_lh, true),
            meta: make(t.meta, t.meta_lh, false),
            recent: make(t.recent, t.recent_lh, true),
            percent: make(t.percent, t.percent_lh, true),
            small: make(t.small, t.small_lh, false),
            chip: make(t.chip, t.chip_lh, false),
        }
    }
}

/// The status bar: the slogan on the left, the loading area in the middle
/// and the wireless link with the battery on the right.
///
/// The bar of the home screen is its own: it has its own type scale, and
/// the time stands on the left when the clock card is off.
fn status_bar(t: &mut Tree, ty: &Type, line: &StatusLine, clock: ClockStyle) -> StatusBar {
    let left = if clock == ClockStyle::Off {
        status::Left::TimeAndSlogan
    } else {
        status::Left::Slogan
    };
    status::status_bar(t, &ty.small, line, left)
}

/// The clock card. Its style decides what stands on the right of the
/// time: the date and the lunar calendar, the weekday, or the date alone.
///
/// The date, the lunar calendar and the solar term stand on two lines, the
/// solar term beside the calendar, as the prototype has them. A language
/// with longer words than the Chinese needs a third line: the term then
/// stands below the calendar, and the card grows by the height of the
/// term.
#[allow(clippy::too_many_arguments)]
fn clock_card(
    t: &mut Tree,
    engine: &mut TextEngine,
    s: &Styles,
    ty: &Type,
    style: ClockStyle,
    text: &ClockText,
    screen_w: i32,
    spec: &HomeSpec,
) -> (NodeId, NodeId) {
    let clock = &spec.clock;
    let time = match style {
        ClockStyle::Line => t.label(&text.time, ty.clock_line.clone()),
        _ => t.label(&text.time, ty.clock.clone()),
    };

    let right = match style {
        ClockStyle::BigLunar => {
            let date = t.label(&text.date, ty.section.clone());
            let mut term_row = None;
            if let Some(term) = &text.term {
                let chip = chip(t, ty, term, spec.chip_pad_x, spec.chip_pad_y);
                term_row = Some(chip);
            }
            // The term stands beside the calendar when the two fit on one
            // line, and below it when they do not.
            let beside = term_row
                .as_ref()
                .map(|_| {
                    let d = s.density;
                    let time_w = engine.measure(&text.time, &ty.clock).ceil() as i32;
                    // The card's own padding, and the two gaps of the row
                    // that holds the time and the date.
                    let room = screen_w
                        - 2 * d.px(home_margin())
                        - 2 * d.px(clock.pad_x)
                        - time_w
                        - 2 * d.px(clock.gap);
                    let lunar_w = engine.measure(&text.lunar, &ty.lunar).ceil() as i32;
                    let term_w = text
                        .term
                        .as_ref()
                        .map(|term| {
                            engine.measure(term, &ty.chip).ceil() as i32 + 2 * d.px(spec.chip_pad_x)
                        })
                        .unwrap_or(0);
                    lunar_w + d.px(clock.term_gap) + term_w <= room
                })
                .unwrap_or(false);
            match term_row {
                None => {
                    let lunar = t.label(&text.lunar, ty.lunar.clone());
                    t.add(Node::column(clock.col_gap).cross(Cross::End), [date, lunar])
                }
                Some(chip) if beside => {
                    let lunar = t.label(&text.lunar, ty.lunar.clone());
                    let g = t.gap(clock.term_gap, 1);
                    let row = t.add(Node::row(0).cross(Cross::Center), [lunar, g, chip]);
                    t.add(Node::column(clock.col_gap).cross(Cross::End), [date, row])
                }
                Some(chip) => {
                    let lunar = t.label(&text.lunar, ty.lunar.clone());
                    t.add(
                        Node::column(clock.col_gap).cross(Cross::End),
                        [date, lunar, chip],
                    )
                }
            }
        }
        ClockStyle::BigWeek => {
            let weekday = t.label(&text.weekday, ty.weekday.clone());
            let date = t.label(&text.month_day, ty.date.clone());
            t.add(
                Node::column(clock.weekday_gap).cross(Cross::End),
                [weekday, date],
            )
        }
        ClockStyle::Line => {
            let mut line = text.date.clone();
            if !text.lunar_short.is_empty() {
                line.push_str(" · ");
                line.push_str(&text.lunar_short);
            }
            t.label(&line, ty.date.clone())
        }
        ClockStyle::Off => unreachable!("the clock card is not built when it is off"),
    };

    let (padding, radius, gap) = match style {
        ClockStyle::Line => (
            Insets::vh(clock.line_pad_y, clock.line_pad_x),
            clock.line_radius,
            clock.line_gap,
        ),
        _ => (
            Insets::vh(clock.pad_y, clock.pad_x),
            clock.radius,
            clock.gap,
        ),
    };
    let fill = t.spacer(1);
    let row = t.add(Node::row(gap).cross(Cross::Center), [time, fill, right]);
    let card = t.add(
        Node::new(Kind::Padding(padding))
            .bg(CARD_BG)
            .border(0, CARD_BG, radius),
        [row],
    );
    (card, time)
}

/// A small outlined label, the way the prototype marks the card.
fn chip(t: &mut Tree, ty: &Type, text: &str, pad_x: i32, pad_y: i32) -> NodeId {
    let label = t.label(text, ty.chip.clone());
    t.add(
        Node::new(Kind::Padding(Insets::vh(pad_y, pad_x)))
            .bg(PAPER)
            .border(2, INK, 16),
        [label],
    )
}

/// The card of the book being read: the cover, the title, where it
/// stopped, how far it has come, and the way back into it.
/// Returns `(card_node, continue_button_node)`.
fn reading_card(
    t: &mut Tree,
    text: &mut TextEngine,
    s: &Styles,
    ty: &Type,
    b: &Book,
    spec: &HomeSpec,
) -> (NodeId, NodeId) {
    let r = &spec.reading;

    // The chip that says what the card is.
    let chip = chip(
        t,
        ty,
        tr(Msg::HomeReadingNow),
        spec.chip_pad_x,
        spec.chip_pad_y,
    );

    // The title of the book.
    let mut tp = Paragraph::plain(&b.title, ty.book.clone(), Align::Left);
    tp.style.max_lines = Some(2);
    let title = t.text(tp);
    let title = t.pad(Insets::new(r.title_gap, 0, 0, 0), title);

    // The author and the chapter on one line, as the prototype has it.
    let mut sub = b.author.clone();
    if !b.chapter.is_empty() {
        if !sub.is_empty() {
            sub.push_str(" · ");
        }
        sub.push_str(&b.chapter);
    }
    let mut sp = Paragraph::plain(&sub, ty.meta.clone().gray(INK_2), Align::Left);
    sp.style.max_lines = Some(1);
    let sub = t.text(sp);
    let sub = t.pad(Insets::new(r.sub_gap, 0, 0, 0), sub);

    let head = t.add(Node::column(0).cross(Cross::Start), [chip, title, sub]);
    // What is left of the book, when the statistics can say: whole hours,
    // at least one, the way the prototype writes it.
    let head = match b.minutes_left {
        Some(minutes) => {
            let hours = ((minutes + 30) / 60).max(1);
            let left = t.label(
                &tf!(Msg::HomeLeftHours, hours = hours),
                ty.meta.clone().gray(INK_2),
            );
            let left = t.pad(Insets::new(r.left_gap, 0, 0, 0), left);
            t.add(Node::column(0).cross(Cross::Start), [head, left])
        }
        None => head,
    };

    // How far the book has come: the bar and the number, side by side.
    let pct = (b.progress * 100.0).floor();
    let bar = t.custom(Bar {
        value: b.progress,
        height: r.bar_h,
        track: PAPER,
    });
    let bar = t.add(Node::column(0).flex(1), [bar]);
    let number = t.label(&format!("{pct:.0}%"), ty.percent.clone());
    let g = t.gap(r.pct_gap, 1);
    let where_ = t.add(Node::row(0).cross(Cross::Center), [bar, g, number]);

    // The title at the top of the column, the bar at its foot.
    let fill = t.spacer(1);
    let info = t.add(Node::column(0), [head, fill, where_]);
    // The column takes the room the card has left over.
    let info = t.add(
        Node::new(Kind::Fixed {
            w: None,
            h: Some(r.h),
        })
        .flex(1),
        [info],
    );

    // The cover, standing in the middle of the card.
    let cover = Cover::new(&b.title, &b.author, s.family)
        .with_mark(b.mark())
        .with_source_tag(b.source.label())
        .with_image(b.cover.clone());
    let cover = t.custom(cover);
    let cover = t.fixed(Some(r.cover_w), Some(r.cover_h), Some(cover));

    // The button that goes back into the book, in the corner of the card.
    // Its column is as wide as the button, so the words of a language
    // with longer words stay on one line.
    let (button_fixed, button_inner, button_w) = resume_button(t, text, s, ty, spec);
    let spacer = t.spacer(1);
    let button_col = t.add(Node::column(0).cross(Cross::End), [spacer, button_fixed]);
    let button_col = t.add(
        Node::new(Kind::Fixed {
            w: Some(r.button_col.max(button_w)),
            h: Some(r.h),
        }),
        [button_col],
    );

    // The cover stands in the middle of the card, the other two columns
    // fill its height.
    let row = t.add(
        Node::row(r.row_gap).cross(Cross::Center),
        [cover, info, button_col],
    );
    let row = t.fixed(None, Some(r.h), Some(row));

    // The card is a light gray box with round corners, and the whole of
    // it opens the book.
    let card = t.add(
        Node::new(Kind::Padding(Insets::all(r.pad)))
            .bg(CARD_BG)
            .border(0, CARD_BG, r.radius)
            .action(action::RESUME)
            .feedback(Feedback::Invert),
        [row],
    );
    (card, button_inner)
}

/// The black button that goes back into the book being read. It returns
/// `(fixed_wrapper, dark_button_node, ref_width)`.
fn resume_button(
    t: &mut Tree,
    text: &mut TextEngine,
    s: &Styles,
    ty: &Type,
    spec: &HomeSpec,
) -> (NodeId, NodeId, i32) {
    let r = &spec.reading;
    let label = tr(Msg::HomeContinue);
    let style = ty.button.clone().gray(PAPER);
    // `text.measure` returns native pixels at `s.density`; convert back to
    // reference pixels before passing into `Tree::fixed`, which scales once.
    let native_w = text.measure(label, &style).ceil() as i32;
    let ref_w = (native_w as f32 * 300.0 / s.density.dpi() as f32).ceil() as i32;
    let words = t.label(label, style);
    let chevron = t.icon(Icon::ChevronRight, 28, PAPER);
    let g = t.gap(12, 1);
    let row = t.add(Node::row(0).cross(Cross::Center), [words, g, chevron]);
    let row = t.align(0.5, 0.5, row);
    let button = t.add(
        Node::new(Kind::Padding(Insets::vh(0, r.button_pad_x)))
            .bg(INK)
            .border(0, INK, 20)
            .action(action::RESUME)
            .feedback(Feedback::Invert),
        [row],
    );
    // The words, the gap, the chevron and the padding on both sides.
    let width = ref_w + 12 + 28 + 2 * r.button_pad_x;
    (
        t.fixed(Some(width), Some(r.button_h), Some(button)),
        button,
        width,
    )
}

/// Finds the rightmost pixel edge of the bottom nav bar's `Mine` tab icon and
/// label so the bottom-right pet cameo never overlaps it.
fn mine_content_right(t: &Tree, nav: Rect, density: crate::geom::Density) -> i32 {
    let mut right = 0;
    let mine_label = tr(Msg::NavMine);
    for i in 0..t.len() {
        let id = NodeId(i as u32);
        let r = t.rect(id);
        if r.is_empty() || r.y < nav.y {
            continue;
        }
        match &t.node(id).kind {
            Kind::Icon {
                icon: Icon::User, ..
            } => right = right.max(r.right()),
            Kind::Text { para, .. } if para.text() == mine_label => right = right.max(r.right()),
            _ => {}
        }
    }
    if right > 0 {
        right
    } else {
        let dpi_scale = density.dpi() as f32 / 300.0;
        nav.x + (nav.w * 5 / 6) + (26.0 * dpi_scale).round() as i32
    }
}

/// The row of three statistics: what was read today, the days in a row
/// and the hours of the week.
fn stats_row(t: &mut Tree, ty: &Type, stats: Stats, spec: &HomeSpec) -> NodeId {
    let today = stat_card(
        t,
        ty,
        tr(Msg::HomeStatToday),
        &format!("{}", stats.today_minutes),
        tr(Msg::HomeStatMinutes),
        spec,
    );
    let streak = stat_card(
        t,
        ty,
        tr(Msg::HomeStatStreak),
        &format!("{}", stats.streak_days),
        tr(Msg::HomeStatDays),
        spec,
    );
    let week = stat_card(
        t,
        ty,
        tr(Msg::HomeStatWeek),
        &format!("{:.1}", stats.week_hours),
        tr(Msg::HomeStatHours),
        spec,
    );
    let row = t.add(
        Node::row(spec.stats.gap).cross(Cross::Start),
        [today, streak, week],
    );
    t.fixed(None, None, Some(row))
}

/// One of the three statistics.
fn stat_card(
    t: &mut Tree,
    ty: &Type,
    label: &str,
    number: &str,
    unit: &str,
    spec: &HomeSpec,
) -> NodeId {
    let s = &spec.stats;
    let label = t.label(label, ty.small.clone().gray(INK_2));
    let number = t.label(number, ty.number.clone());
    let unit = t.label(unit, ty.small.clone());
    let g = t.gap(s.col_gap, 1);
    let value = t.add(Node::row(0).cross(Cross::End), [number, g, unit]);
    let col = t.add(
        Node::column(s.inner_gap).cross(Cross::Start),
        [label, value],
    );
    t.add(
        Node::new(Kind::Padding(Insets::vh(s.pad_y, s.pad_x)))
            .bg(CARD_BG)
            .border(0, CARD_BG, s.radius)
            .flex(1),
        [col],
    )
}

/// The nodes of the block of the books opened lately.
pub struct RecentBlock {
    /// The block itself: the heading and the pages of books.
    pub block: NodeId,
    /// The pages of the block.
    pub pages: NodeId,
    /// The cells of the books, in the order the books come.
    pub cells: Vec<NodeId>,
    /// The dots that show which page is up.
    pub dots: Vec<NodeId>,
}

/// The block of the books opened lately: the heading with the way into the
/// whole library, the books three to a page, and the dots that show which
/// page is up.
fn recent_block(
    t: &mut Tree,
    s: &Styles,
    ty: &Type,
    books: &[Book],
    spec: &HomeSpec,
) -> RecentBlock {
    let r = &spec.recent;
    // The heading, and the way into the whole library.
    let title = t.label(tr(Msg::HomeRecent), ty.section.clone());
    let fill = t.spacer(1);
    let all = t.label(tr(Msg::HomeAllBooks), ty.meta.clone());
    let chevron = t.icon(Icon::ChevronRight, 28, INK);
    let g = t.gap(8, 1);
    let all = t.add(Node::row(0).cross(Cross::Center), [all, g, chevron]);
    // The action node fills the heading, so the visible target is the full
    // 64 px while the words and chevron stay at their old place (QA-101 P2-1).
    let all = t.add(
        Node::new(Kind::MinSize(Size::new(0, 64)))
            .action(action::ALL_BOOKS)
            .feedback(Feedback::Invert),
        [all],
    );
    let heading = t.add(Node::row(0).cross(Cross::Center), [title, fill, all]);
    // The link is 64 px tall, so the heading is too.
    let heading = t.fixed(None, Some(r.heading_h), Some(heading));

    // The books, `per_page` to a page.
    let mut cells = Vec::new();
    let mut rows = Vec::new();
    for page in books.chunks(r.per_page) {
        let mut row = Vec::new();
        for b in page {
            let i = cells.len();
            let cell = recent_cell(t, s, ty, b, i, r);
            cells.push(cell);
            row.push(cell);
        }
        // A short page keeps its places: the empty cells take the room of
        // the books that are not there.
        for _ in page.len()..r.per_page {
            row.push(t.spacer(1));
        }
        let row = t.add(Node::row(r.row_gap).cross(Cross::Start), row);
        rows.push(t.fixed(None, Some(r.cover_h), Some(row)));
    }
    let pages_node = t.add(crate::tree::pages(0), rows.clone());
    // One row to a page: the block is as tall as a row of books.
    let books_row = t.fixed(None, Some(r.cover_h), Some(pages_node));

    // The dots, one for every page.
    let dots: Vec<NodeId> = (0..rows.len())
        .map(|i| {
            t.add(
                Node::new(Kind::Fixed {
                    w: Some(DOT),
                    h: Some(DOT),
                })
                .bg(if i == 0 { INK } else { RULE }),
                [],
            )
        })
        .collect();

    // The heading stands above the books.
    let gap = t.gap(0, r.heading_gap);
    let mut children = vec![heading, gap, books_row];
    // The dots show which page is up, but only when there is more than
    // one: a single page has nothing to point at.
    if dots.len() > 1 {
        let gap = t.gap(0, r.dots_gap);
        let row = t.add(Node::row(12), dots.clone());
        let row = t.add(Node::column(0).cross(Cross::Center), [row]);
        children.push(gap);
        children.push(row);
    }
    let block = t.add(Node::column(0), children);

    RecentBlock {
        block,
        pages: pages_node,
        cells,
        dots,
    }
}

/// One book of the recent block: its cover, its title, and how far it has
/// come.
fn recent_cell(t: &mut Tree, s: &Styles, ty: &Type, b: &Book, i: usize, r: &RecentSpec) -> NodeId {
    let cover = Cover::new(&b.title, &b.author, s.family)
        .with_mark(b.mark())
        .with_source_tag(b.source.label())
        .with_image(b.cover.clone());
    let cover = t.custom(cover);
    let cover = t.fixed(Some(r.cover_w), Some(r.cover_h), Some(cover));

    let mut tp = Paragraph::plain(&b.title, ty.recent.clone(), Align::Left);
    tp.style.max_lines = Some(1);
    let title = t.text(tp);
    let pct = (b.progress * 100.0).floor();
    let bar = t.custom(Bar {
        value: b.progress,
        height: r.bar_h,
        track: CARD_BG,
    });
    let bar = t.add(Node::column(0).flex(1), [bar]);
    let pct = t.label(&format!("{pct:.0}%"), ty.small.clone());
    let g = t.gap(r.pct_gap, 1);
    let line = t.add(Node::row(0).cross(Cross::Center), [bar, g, pct]);

    let info = t.add(Node::column(r.info_gap).cross(Cross::Start), [title, line]);
    let cell = t.add(Node::row(r.cell_gap).cross(Cross::Center), [cover, info]);
    t.add(
        Node::new(Kind::Padding(Insets::all(0)))
            .action(action::RECENT + i as ActionId)
            .feedback(Feedback::Invert)
            .flex(1),
        [cell],
    )
}

/// The card of the quotation of the day.
fn quote_card(
    t: &mut Tree,
    ty: &Type,
    q: &quotes::QuoteItem,
    spec: &HomeSpec,
) -> (NodeId, QuoteNodes) {
    let qs = &spec.quote;
    let mut qp = Paragraph::plain(format!("「{}」", q.text), ty.quote.clone(), Align::Left);
    qp.style.max_lines = Some(qs.lines);
    let text = t.text(qp);

    // The line under the quotation: the author and the book, or the mark
    // of the quotations the app wrote itself. It stands at the right of
    // the card, as the prototype has it.
    let byline_text = if q.is_original {
        String::new()
    } else {
        format!("—— {}{}", q.author, q.source)
    };
    let byline = t.add(
        Node::new(Kind::Text {
            para: Paragraph::plain(&byline_text, ty.small.clone().gray(INK_2), Align::Right),
            cache: None,
        })
        .flex(1),
        [],
    );
    let mark_label = t.label(tr(Msg::HomeQuoteBrand), ty.small.clone().bold().gray(PAPER));
    let mark_box = t.add(
        Node::new(Kind::Padding(Insets::vh(qs.mark_pad_y, qs.mark_pad_x)))
            .bg(INK)
            .border(0, INK, 16)
            .hidden(!q.is_original),
        [mark_label],
    );
    // The byline takes the room the mark does not, so the words of the
    // mark stand at the very right of the card.
    let byline_row = t.add(Node::row(0).cross(Cross::Center), [byline, mark_box]);
    let words = t.add(
        Node::column(qs.text_gap).cross(Cross::Start),
        [text, byline_row],
    );
    let words = t.add(Node::column(0).flex(1), [words]);

    // The button that asks for another quotation.
    let icon = t.icon(Icon::Refresh, qs.icon, INK);
    let icon = t.align(0.5, 0.5, icon);
    let button = t.add(
        Node::new(Kind::Padding(Insets::all(0)))
            .bg(PAPER)
            .border(2, INK, 20)
            .action(action::NEXT_QUOTE)
            .feedback(Feedback::Invert),
        [icon],
    );
    let button = t.fixed(Some(qs.button), Some(qs.button), Some(button));

    let row = t.add(Node::row(qs.row_gap).cross(Cross::Start), [words, button]);
    let card = t.add(
        Node::new(Kind::Padding(Insets::vh(qs.pad_y, qs.pad_x)))
            .bg(CARD_BG)
            .border(0, CARD_BG, qs.radius),
        [row],
    );
    (
        card,
        QuoteNodes {
            text,
            byline,
            mark: mark_label,
            mark_box,
        },
    )
}

/// The progress bar of the prototype: a light track with a black fill,
/// both rounded.
pub struct Bar {
    /// How far the book has come, 0 to 1.
    pub value: f32,
    /// The height of the bar.
    pub height: i32,
    /// The gray of the track.
    pub track: u8,
}

impl Widget for Bar {
    fn measure(&mut self, c: Constraints, _text: &mut TextEngine) -> Size {
        c.constrain(Size::new(c.max.w, self.height))
    }

    fn paint(&self, r: Rect, cx: &mut PaintCx) {
        let p = &mut *cx.painter;
        let radius = self.height as f32 / 2.0;
        p.fill_round_rect(r, radius, self.track);
        let w = (r.w as f32 * self.value.clamp(0.0, 1.0)).round() as i32;
        if w > 0 {
            p.fill_round_rect(Rect::new(r.x, r.y, w, self.height), radius, INK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::geom::{Point, Screen};
    use crate::text::{FamilyId, FontData, Fonts, TextEngine};
    use crate::tree::Hit;
    use crate::ui::Ui;
    use std::path::{Path, PathBuf};

    /// The fonts of the test: Literata and the Chinese fixture behind it,
    /// so the Chinese words have real glyphs.
    fn fonts() -> Fonts {
        let mut f = Fonts::new();
        let literata = f
            .add_face(FontData::Static(include_bytes!(
                "../../assets/fonts/Literata-Regular.ttf"
            )))
            .expect("Literata is valid");
        let cjk = f
            .add_face(FontData::Static(include_bytes!(
                "../../assets/test-fonts/CjkFixture-Regular.ttf"
            )))
            .expect("the fixture is valid");
        let latin = f
            .add_family("Literata", [Some(literata), None, None, None])
            .expect("Literata has a regular face");
        let chinese = f
            .add_family("Noto Sans SC", [Some(cjk), None, None, None])
            .expect("the fixture has a regular face");
        f.add_fallback(chinese);
        // The fixture carries only a small subset of characters. Add a host
        // CJK fallback when available so exported reference PNGs render full
        // Chinese text cleanly.
        for path in [
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
        ] {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let Ok(face) = f.add_face(FontData::Shared(std::sync::Arc::new(bytes))) else {
                continue;
            };
            if let Some(family) = f.add_family("Test CJK", [Some(face), None, None, None]) {
                f.add_fallback(family);
                break;
            }
        }
        let _ = latin;
        f
    }

    /// The screen the reference screenshot was taken on: a Kindle Oasis 2.
    const W: u32 = 1264;
    const H: u32 = 1680;
    const DPI: u16 = 300;

    /// The home screen of the reference screenshot: the clock card, the
    /// book being read, the statistics and the quotation.
    fn sample<'a>(books: &'a [Book]) -> Home<'a> {
        Home {
            reading: Some(&books[0]),
            recent: &books[1..],
            status: StatusLine {
                clock: "21:38",
                battery: Some(0.82),
                charging: false,
            },
            clock: ClockStyle::BigLunar,
            clock_text: ClockText {
                time: "21:38".into(),
                date: "11月4日 星期三".into(),
                month_day: "11月4日".into(),
                weekday: "星期三".into(),
                lunar: "丙午年 九月廿六".into(),
                lunar_short: "九月廿六".into(),
                term: Some("立冬前三日".into()),
            },
            stats: Some(Stats {
                today_minutes: 23,
                streak_days: 5,
                week_hours: 3.2,
            }),
            quote: Some(&quotes::QUOTES[0]),
            pet: true,
            pet_kind: pet::PetKind::FishingCat,
        }
    }

    fn books() -> Vec<Book> {
        let mut reading = Book::new("红楼梦", "曹雪芹", 0.43);
        reading.chapter = "第七回".into();
        vec![
            reading,
            Book::new("西游记", "吴承恩", 0.68),
            Book::new("呐喊", "鲁迅", 0.15),
            Book::new("傲慢与偏见", "简·奥斯汀", 0.91),
        ]
    }

    fn build_at(home: &Home, size: Size, dpi: u16) -> (Ui, HomeUi) {
        let profile = Screen::new(size.w as u32, size.h as u32, dpi).expect("the panel is valid");
        let mut text = TextEngine::new(fonts());
        let styles = Styles::new(FamilyId(0)).with_density(profile.density);
        let (tree, ids) = HomeUi::build_for_size(&mut text, &styles, home, size);
        let mut ui = Ui::with_screen(tree, text, profile);
        ui.layout();
        ids.place_pet(&mut ui.tree);
        (ui, ids)
    }

    fn build(home: &Home) -> (Ui, HomeUi) {
        build_at(home, Size::new(W as i32, H as i32), DPI)
    }

    /// The reading card draws the book's own cover whenever the model has
    /// one. A flat mid-gray cover is easy to find on the screen: the
    /// generated card is black or white, and antialiased type never covers
    /// 60 000 pixels.
    #[test]
    fn the_reading_card_draws_the_book_cover_it_is_given() {
        let mut books = books();
        books[0].cover = Some(crate::widgets::GrayImage::new(
            200,
            300,
            vec![128; 200 * 300],
        ));
        let home = sample(&books);
        let (mut ui, _) = build(&home);
        ui.render();
        let c = ui.screen();
        let mut gray = 0;
        for y in 0..c.height as i32 {
            for x in 0..c.width as i32 {
                gray += usize::from(c.get(x, y) == 128);
            }
        }
        assert!(
            gray > 50_000,
            "the card did not draw the cover: {gray} pixels of its gray"
        );
    }

    #[test]
    fn a_new_minute_draws_the_clock_again_and_nothing_else() {
        let books = books();
        let home = sample(&books);
        let (mut ui, ids) = build(&home);
        ui.render();

        // The minute turns: the time of the clock card changes.
        ids.set_time(&mut ui.tree, "21:39");
        ui.layout();
        let damage = ui.render();
        assert!(!damage.is_empty(), "the new minute changed nothing");
        for d in &damage {
            // The word of the time, not the whole clock card and certainly
            // not the whole screen.
            assert!(
                d.rect.h < 200 && d.rect.w < 600,
                "the damage is bigger than the time: {:?}",
                d.rect
            );
        }
    }

    #[test]
    fn the_clock_card_stands_at_the_top_of_the_screen() {
        let books = books();
        let home = sample(&books);
        let (ui, ids) = build(&home);
        let clock = ids.clock.expect("the clock card is there");
        let time = ui.tree.rect(clock);
        // The card is 88 px from the side and 28 px below the status bar;
        // its own padding of 40 px holds the time.
        assert_eq!(time.x, 128);
        assert!(time.y >= 144 && time.y <= 150, "the time is at {time:?}");
        // The card ends before the reading card starts.
        assert!(time.bottom() <= 310, "the time is at {time:?}");
    }

    #[test]
    fn the_navigation_bar_stays_at_the_foot_of_the_screen() {
        let books = books();
        let home = sample(&books);
        let (ui, ids) = build(&home);
        let nav = ui.tree.rect(ids.nav);
        assert_eq!(nav.y, 1528);
        assert_eq!(nav.h, 152);
    }

    #[test]
    fn the_reading_card_fills_its_place() {
        let books = books();
        let home = sample(&books);
        let (ui, ids) = build(&home);
        let card = ids.card.expect("the card is there");
        let r = ui.tree.rect(card);
        // The card of the book being read: 432 px tall, the prototype's.
        assert_eq!(r.h, 432);
        assert_eq!(r.x, 88);
        assert_eq!(r.w, 1088);
    }

    #[test]
    fn the_quotation_turns_to_the_next_one() {
        let books = books();
        let home = sample(&books);
        let (mut ui, ids) = build(&home);
        ui.render();
        let next = quotes::next(0);
        ids.set_quote(&mut ui.tree, &quotes::QUOTES[next], "墨阅");
        let q = ids.quote.as_ref().expect("the quotation card is there");
        let Kind::Text { para, .. } = &ui.tree.node(q.text).kind else {
            panic!("the quotation is a text node");
        };
        assert_eq!(para.text(), format!("「{}」", quotes::QUOTES[next].text));
    }

    #[test]
    fn the_quotation_card_is_the_only_thing_drawn_again() {
        let books = books();
        let home = sample(&books);
        let (mut ui, ids) = build(&home);
        ui.render();
        let q = ids.quote.as_ref().expect("the quotation card is there");
        // Latin words, so the test does not need the Chinese font.
        ui.tree.set_text(q.text, "A different quotation altogether");
        ui.layout();
        let damage = ui.render();
        assert!(!damage.is_empty(), "the new quotation changed nothing");
        for d in &damage {
            // The card of the quotation is 158 px tall and stands at the
            // foot of the screen.
            assert!(
                d.rect.y >= 1330 && d.rect.bottom() <= 1500,
                "the damage is outside the quotation card: {:?}",
                d.rect
            );
        }
    }

    #[test]
    fn the_clock_styles_are_four() {
        assert_eq!(ClockStyle::ALL.len(), 4);
        assert_eq!(ClockStyle::default(), ClockStyle::BigLunar);
    }

    #[test]
    fn the_cat_sits_where_the_prototype_puts_it() {
        let books = books();
        let home = sample(&books);
        let (mut ui, ids) = build(&home);
        let id = ids.pet.expect("the pet is there");
        let btn = ui
            .tree
            .rect(ids.continue_btn.expect("continue button is there"));
        let pet = ui.tree.widget_mut::<pet::Pet>(id).expect("the pet widget");
        assert!(pet.active);
        let delta = pet.geometry.cat.bottom() - btn.y;
        assert!(
            (-2..=6).contains(&delta),
            "FishingCat bottom {} should sit flush on Continue reading button top {} (delta={delta})",
            pet.geometry.cat.bottom(),
            btn.y
        );
        assert!(pet.geometry.line.h > 0, "FishingCat line should be visible");
        assert!(
            pet.geometry.fish.right() <= 1264,
            "FishingCat fish should stay on screen"
        );
    }

    #[test]
    fn fb16_all_four_pets_bind_button_and_avoid_overlaps_on_three_screens() {
        let screens = [
            ("KO2", 1264, 1680, 300),
            ("PW4", 1072, 1448, 300),
            ("PW2", 758, 1024, 212),
        ];
        for (name, w, h, dpi) in screens {
            let books = books();
            let home = sample(&books);
            let (mut ui, ids) = build_at(&home, Size::new(w, h), dpi);
            let card_rect = ui.tree.rect(ids.card.expect("card is present"));
            let btn_rect = ui
                .tree
                .rect(ids.continue_btn.expect("continue_btn is present"));
            let (_, mine_right) = find_mine_icon_and_content_right(&ui.tree)
                .unwrap_or_else(|| panic!("{name}: Mine tab not found"));
            let pet_id = ids.pet.expect("pet is present");

            // Find Reading now chip & book title rects to verify zero overlap.
            let reading_now_label = tr(Msg::HomeReadingNow);
            let mut left_info_right = card_rect.x + card_rect.w / 2;
            for i in 0..ui.tree.len() {
                let nid = NodeId(i as u32);
                if let Kind::Text { para, .. } = &ui.tree.node(nid).kind {
                    let txt = para.text();
                    if txt == reading_now_label || txt == books[0].title {
                        let r = ui.tree.rect(nid);
                        if r.y >= card_rect.y && r.bottom() <= card_rect.bottom() {
                            left_info_right = left_info_right.max(r.right());
                        }
                    }
                }
            }

            for kind in pet::PetKind::ALL {
                ids.set_pet_kind(&mut ui.tree, kind);
                ui.layout();
                let widget = ui.tree.widget::<pet::Pet>(pet_id).expect("pet widget");
                let g = widget.geometry;

                // 1. Bottom flush with Continue reading button top edge [-2, +6].
                let delta = g.cat.bottom() - btn_rect.y;
                assert!(
                    (-2..=6).contains(&delta),
                    "{name} {kind:?}: main bottom {} vs btn.y {} (delta={delta})",
                    g.cat.bottom(),
                    btn_rect.y
                );

                // 2. Zero overlap with left title / Reading now / cover, and never
                //    covers button label text (hit rect ends at or above btn.y).
                assert!(
                    g.cat.x >= left_info_right - 4,
                    "{name} {kind:?}: main {:?} overlaps left book info (right={left_info_right})",
                    g.cat
                );
                assert!(
                    widget.hit_rect().bottom() <= btn_rect.y,
                    "{name} {kind:?}: hit_rect {:?} enters button {:?}",
                    widget.hit_rect(),
                    btn_rect
                );

                // 3. Cameo clear of Mine icon/label and inside screen bounds.
                assert!(
                    g.fish.x > mine_right && g.fish.right() <= w && g.fish.bottom() <= h,
                    "{name} {kind:?}: cameo {:?} overlaps mine_right={mine_right} or leaves {w}x{h}",
                    g.fish
                );

                // 4. Tap routing: pet -> PET, button -> RESUME, quote -> NEXT_QUOTE.
                let hit = widget.hit_rect();
                let pet_pt = Point {
                    x: hit.x + hit.w / 2,
                    y: hit.y + hit.h / 2,
                };
                let Hit::Target(pet_node) = ui.tree.hit(pet_pt) else {
                    panic!("{name} {kind:?}: pet center missed");
                };
                assert_eq!(ui.tree.node(pet_node).action, Some(action::PET));

                let btn_pt = Point {
                    x: btn_rect.x + btn_rect.w / 2,
                    y: btn_rect.y + btn_rect.h / 2,
                };
                let Hit::Target(btn_node) = ui.tree.hit(btn_pt) else {
                    panic!("{name} {kind:?}: button center missed");
                };
                assert_eq!(ui.tree.node(btn_node).action, Some(action::RESUME));

                let q_btn = (0..ui.tree.len())
                    .map(|i| NodeId(i as u32))
                    .find(|&id| ui.tree.node(id).action == Some(action::NEXT_QUOTE))
                    .expect("NEXT_QUOTE button");
                let qr = ui.tree.rect(q_btn);
                let q_pt = Point {
                    x: qr.x + qr.w / 2,
                    y: qr.y + qr.h / 2,
                };
                let Hit::Target(q_node) = ui.tree.hit(q_pt) else {
                    panic!("{name} {kind:?}: quote button missed");
                };
                assert_eq!(ui.tree.node(q_node).action, Some(action::NEXT_QUOTE));
            }
        }
    }

    #[test]
    fn export_fb16_qa_screenshots() {
        let out_dir =
            PathBuf::from("/Volumes/jasonchen/MyVault/Projects/readest墨水屏/_control/qa/FB-16");
        let jobs: [(&str, i32, i32, u16, pet::PetKind); 6] = [
            ("ko2_pet_cat.png", 1264, 1680, 300, pet::PetKind::FishingCat),
            ("ko2_pet_totoro.png", 1264, 1680, 300, pet::PetKind::Totoro),
            ("ko2_pet_owl.png", 1264, 1680, 300, pet::PetKind::ScholarOwl),
            ("ko2_pet_crane.png", 1264, 1680, 300, pet::PetKind::InkCrane),
            ("pw2_pet_totoro.png", 758, 1024, 212, pet::PetKind::Totoro),
            ("pw4_pet_owl.png", 1072, 1448, 300, pet::PetKind::ScholarOwl),
        ];
        let books = books();
        for (file, w, h, dpi, kind) in jobs {
            let mut home = sample(&books);
            home.pet = true;
            home.pet_kind = kind;
            let (mut ui, _) = build_at(&home, Size::new(w, h), dpi);
            ui.render();
            let path = out_dir.join(file);
            save_png(ui.screen(), &path)
                .unwrap_or_else(|e| panic!("failed to save {}: {e}", path.display()));
        }
    }

    #[test]
    fn without_a_book_to_continue_there_is_no_cat() {
        let books = books();
        let mut home = sample(&books);
        home.reading = None;
        let (mut ui, ids) = build(&home);
        let id = ids.pet.expect("the pet is there");
        let pet = ui.tree.widget_mut::<pet::Pet>(id).expect("the pet widget");
        assert!(
            !pet.active,
            "the cat sits on the card of the book being read"
        );
    }

    #[test]
    fn tapping_the_desk_pet_hits_pet_action_without_stealing_resume_or_quote() {
        for (name, w, h, dpi) in [("KO2", 1264, 1680, 300), ("PW2", 758, 1024, 212)] {
            let books = books();
            let home = sample(&books);
            let (mut ui, ids) = build_at(&home, Size::new(w, h), dpi);
            let pet_id = ids.pet.expect("the pet is there");
            let hit_rect = ui
                .tree
                .widget::<pet::Pet>(pet_id)
                .expect("the pet widget")
                .hit_rect();
            assert!(!hit_rect.is_empty(), "{name}: pet hit_rect is empty");

            let pet_center = Point {
                x: hit_rect.x + hit_rect.w / 2,
                y: hit_rect.y + hit_rect.h / 2,
            };
            let Hit::Target(node) = ui.tree.hit(pet_center) else {
                panic!("{name}: pet center {pet_center:?} did not hit a target");
            };
            assert_eq!(
                ui.tree.node(node).action,
                Some(action::PET),
                "{name}: pet center should hit action::PET, not RESUME"
            );

            // The reading card's cover area still hits RESUME.
            let card = ui.tree.rect(ids.card.expect("the card is there"));
            let cover_pt = Point {
                x: card.x + 24,
                y: card.y + 24,
            };
            let Hit::Target(cover_node) = ui.tree.hit(cover_pt) else {
                panic!("{name}: reading card cover {cover_pt:?} did not hit a target");
            };
            assert_eq!(
                ui.tree.node(cover_node).action,
                Some(action::RESUME),
                "{name}: cover area should still hit action::RESUME"
            );

            // The Continue reading button hits RESUME.
            let btn_rect = find_continue_btn_rect(&ui.tree)
                .unwrap_or_else(|| panic!("{name}: Continue reading button not found"));
            let btn_center = Point {
                x: btn_rect.x + btn_rect.w / 2,
                y: btn_rect.y + btn_rect.h / 2,
            };
            let Hit::Target(btn_hit) = ui.tree.hit(btn_center) else {
                panic!("{name}: Continue reading button {btn_center:?} did not hit a target");
            };
            assert_eq!(
                ui.tree.node(btn_hit).action,
                Some(action::RESUME),
                "{name}: Continue reading button should hit action::RESUME"
            );

            // The bottom quote card's refresh button still hits NEXT_QUOTE.
            let q_btn = (0..ui.tree.len())
                .map(|i| NodeId(i as u32))
                .find(|&id| ui.tree.node(id).action == Some(action::NEXT_QUOTE))
                .unwrap_or_else(|| panic!("{name}: NEXT_QUOTE button not found"));
            let q_rect = ui.tree.rect(q_btn);
            let q_center = Point {
                x: q_rect.x + q_rect.w / 2,
                y: q_rect.y + q_rect.h / 2,
            };
            let Hit::Target(q_hit) = ui.tree.hit(q_center) else {
                panic!("{name}: quote refresh button {q_center:?} did not hit a target");
            };
            assert_eq!(
                ui.tree.node(q_hit).action,
                Some(action::NEXT_QUOTE),
                "{name}: quote refresh button should still hit action::NEXT_QUOTE"
            );

            ui.render();
        }
    }

    #[test]
    fn cycling_all_four_desk_pets_updates_hit_rect_without_panic() {
        for (name, w, h, dpi) in [("KO2", 1264, 1680, 300), ("PW2", 758, 1024, 212)] {
            let books = books();
            let home = sample(&books);
            let (mut ui, ids) = build_at(&home, Size::new(w, h), dpi);
            ui.render();

            let mut cur = pet::PetKind::FishingCat;
            for _ in 0..pet::PetKind::COUNT {
                cur = cur.next();
                ids.set_pet_kind(&mut ui.tree, cur);
                ui.layout();
                let damage = ui.render();
                assert!(
                    !damage.is_empty(),
                    "{name}: switching to {cur:?} produced no damage"
                );

                let pet_id = ids.pet.expect("the pet is there");
                let widget = ui.tree.widget::<pet::Pet>(pet_id).expect("the pet widget");
                assert_eq!(widget.kind, cur);
                let hit_rect = widget.hit_rect();
                assert!(
                    !hit_rect.is_empty(),
                    "{name}: {cur:?} produced an empty hit_rect"
                );
                assert!(
                    hit_rect.x >= 0
                        && hit_rect.y >= 0
                        && hit_rect.right() <= w
                        && hit_rect.bottom() <= h,
                    "{name}: {cur:?} hit_rect {hit_rect:?} is out of screen bounds {w}x{h}"
                );
                let center = Point {
                    x: hit_rect.x + hit_rect.w / 2,
                    y: hit_rect.y + hit_rect.h / 2,
                };
                let Hit::Target(node) = ui.tree.hit(center) else {
                    panic!("{name}: {cur:?} center {center:?} did not hit a target");
                };
                assert_eq!(
                    ui.tree.node(node).action,
                    Some(action::PET),
                    "{name}: {cur:?} center did not hit action::PET"
                );
            }
            assert_eq!(cur, pet::PetKind::FishingCat);
        }
    }

    /// Locates the dark "Continue reading >" button node inside the reading card.
    fn find_continue_btn_rect(tree: &Tree) -> Option<Rect> {
        (0..tree.len()).map(|i| NodeId(i as u32)).find_map(|id| {
            let n = tree.node(id);
            if n.action == Some(action::RESUME) && n.bg == Some(INK) {
                Some(tree.rect(id))
            } else {
                None
            }
        })
    }

    /// Locates the rightmost edge of the `Mine` tab's icon and label inside the
    /// bottom nav bar so `zone_c_nav_right` never overlaps the `Mine` label.
    fn find_mine_icon_and_content_right(tree: &Tree) -> Option<(Rect, i32)> {
        let icon_rect = (0..tree.len()).map(|i| NodeId(i as u32)).find_map(|id| {
            let n = tree.node(id);
            if matches!(
                n.kind,
                Kind::Icon {
                    icon: Icon::User,
                    ..
                }
            ) {
                Some(tree.rect(id))
            } else {
                None
            }
        })?;
        let mine_label = tr(Msg::NavMine);
        let label_right = (0..tree.len())
            .map(|i| NodeId(i as u32))
            .find_map(|id| match &tree.node(id).kind {
                Kind::Text { para, .. } if para.text() == mine_label => Some(tree.rect(id).right()),
                _ => None,
            })
            .unwrap_or(icon_rect.right());
        Some((icon_rect, icon_rect.right().max(label_right)))
    }

    fn draw_dashed_rect(
        canvas: &mut Canvas,
        rect: Rect,
        dash: i32,
        gap: i32,
        thickness: i32,
        gray: u8,
    ) {
        if rect.w <= 0 || rect.h <= 0 || thickness <= 0 {
            return;
        }
        let step = (dash + gap).max(1);
        let x0 = rect.x;
        let y0 = rect.y;
        let x1 = rect.right();
        let y1 = rect.bottom();

        let mut x = x0;
        while x < x1 {
            let seg = dash.min(x1 - x);
            canvas.fill(Rect::new(x, y0, seg, thickness), gray);
            canvas.fill(Rect::new(x, (y1 - thickness).max(y0), seg, thickness), gray);
            x += step;
        }
        let mut y = y0;
        while y < y1 {
            let seg = dash.min(y1 - y);
            canvas.fill(Rect::new(x0, y, thickness, seg), gray);
            canvas.fill(Rect::new((x1 - thickness).max(x0), y, thickness, seg), gray);
            y += step;
        }
    }

    fn glyph_5x7(ch: char) -> [u8; 7] {
        match ch {
            'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
            'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
            'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
            'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
            'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
            'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
            'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
            'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
            'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
            'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
            '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
            _ => [0x00; 7],
        }
    }

    fn draw_tag(canvas: &mut Canvas, x: i32, y: i32, label: &str, scale: i32) {
        let char_w = 6 * scale;
        let pad = 3 * scale;
        let w = label.chars().count() as i32 * char_w - scale + 2 * pad;
        let h = 7 * scale + 2 * pad;
        let max_x = (canvas.width as i32 - w).max(0);
        let max_y = (canvas.height as i32 - h).max(0);
        let bx = x.clamp(0, max_x);
        let by = y.clamp(0, max_y);
        canvas.fill(Rect::new(bx, by, w, h), PAPER);
        draw_dashed_rect(canvas, Rect::new(bx, by, w, h), w, 0, 1, INK);
        for (i, ch) in label.chars().enumerate() {
            let bits = glyph_5x7(ch);
            let gx = bx + pad + i as i32 * char_w;
            for (row, &mask) in bits.iter().enumerate() {
                for col in 0..5 {
                    if (mask & (1 << (4 - col))) != 0 {
                        canvas.fill(
                            Rect::new(
                                gx + col * scale,
                                by + pad + row as i32 * scale,
                                scale,
                                scale,
                            ),
                            INK,
                        );
                    }
                }
            }
        }
    }

    fn rect_json(r: Rect) -> String {
        format!(
            r#"{{"x": {}, "y": {}, "w": {}, "h": {}, "right": {}, "bottom": {}}}"#,
            r.x,
            r.y,
            r.w,
            r.h,
            r.right(),
            r.bottom()
        )
    }

    /// Renders pet-free home screens at KO2, PW4 and PW2 resolutions, overlays
    /// clear dashed reference boxes for pet safe zones, and exports the PNGs
    /// together with `zones_metrics.json`.
    #[test]
    fn export_pet_safe_zone_maps() {
        let primary = std::env::var_os("FB13_ZONES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(
                    "/Volumes/jasonchen/MyVault/Projects/readest墨水屏/_control/qa/FB-14/zones",
                )
            });
        let fallback =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/tasks/FB-13/zones");

        let targets: [(&str, &str, i32, i32, u16); 3] = [
            ("ko2", "ko2_blank_zones.png", 1264, 1680, 300),
            ("pw4", "pw4_blank_zones.png", 1072, 1448, 300),
            ("pw2", "pw2_blank_zones.png", 758, 1024, 212),
        ];

        let mut entries = Vec::new();
        for (key, file, w, h, dpi) in targets {
            let books = books();
            let mut home = sample(&books);
            home.pet = false;
            let (mut ui, ids) = build_at(&home, Size::new(w, h), dpi);
            ui.render();

            let reading_card_rect = ui.tree.rect(ids.card.expect("reading card is present"));
            let continue_btn_rect = find_continue_btn_rect(&ui.tree)
                .unwrap_or_else(|| panic!("{key}: continue button not found"));
            let nav_rect = ui.tree.rect(ids.nav);
            let (mine_icon_rect, mine_content_right) = find_mine_icon_and_content_right(&ui.tree)
                .unwrap_or_else(|| panic!("{key}: Mine icon not found"));

            // Zone A: directly above the Continue reading button, bottom flush
            // with `continue_btn.y`, top flush with `reading_card.y`. Starts at
            // `continue_btn.x` so it stays clear of the book title/chip on the
            // left while gently overflowing the card's right edge.
            let right_margin = (w - reading_card_rect.right()).max(0);
            let right_overflow = (right_margin / 3).min(36);
            let zone_a_x = continue_btn_rect.x;
            let zone_a_right = (reading_card_rect.right() + right_overflow).min(w);
            let zone_a_w = (zone_a_right - zone_a_x).max(0);
            let zone_a_above_btn = Rect::new(
                zone_a_x,
                reading_card_rect.y,
                zone_a_w,
                (continue_btn_rect.y - reading_card_rect.y).max(0),
            );

            // Zone B: vertical right-margin corridor from reading_card.right()
            // to screen_w, spanning reading_card.y..nav.y.
            let zone_b_right_margin = Rect::new(
                reading_card_rect.right(),
                reading_card_rect.y,
                (w - reading_card_rect.right()).max(0),
                (nav_rect.y - reading_card_rect.y).max(0),
            );

            // Zone C: bottom-right easter egg area inside nav bar, clear of
            // the Mine icon/label to screen_w, y in nav.y..screen_h.
            let zone_c_x = (mine_content_right + 6).min(w);
            let zone_c_nav_right = Rect::new(
                zone_c_x,
                nav_rect.y,
                (w - zone_c_x).max(0),
                (h - nav_rect.y).max(0),
            );

            assert!(!zone_a_above_btn.is_empty(), "{key}: zone_a is empty");
            assert!(!zone_b_right_margin.is_empty(), "{key}: zone_b is empty");
            assert!(!zone_c_nav_right.is_empty(), "{key}: zone_c is empty");

            // Draw clear reference outlines onto a cloned framebuffer.
            let mut annotated = ui.screen().clone();
            let scale = if dpi >= 300 { 2 } else { 1 };
            let line_w = if dpi >= 300 { 3 } else { 2 };

            // Reading card outline (mid-gray dashed).
            draw_dashed_rect(&mut annotated, reading_card_rect, 10, 6, line_w, 0x70);
            draw_tag(
                &mut annotated,
                reading_card_rect.x + 8,
                reading_card_rect.y + 8,
                "CARD",
                scale,
            );

            // Continue button outline (dark solid halo outside the button).
            let btn_halo = Rect::new(
                (continue_btn_rect.x - 3).max(0),
                (continue_btn_rect.y - 3).max(0),
                continue_btn_rect.w + 6,
                continue_btn_rect.h + 6,
            );
            draw_dashed_rect(
                &mut annotated,
                btn_halo,
                btn_halo.w.max(btn_halo.h),
                0,
                line_w,
                0x20,
            );
            draw_tag(
                &mut annotated,
                continue_btn_rect.x,
                (continue_btn_rect.bottom() + 4).min(h - 24),
                "BTN",
                scale,
            );

            // Zone A (above Continue button).
            draw_dashed_rect(&mut annotated, zone_a_above_btn, 12, 6, line_w, 0x20);
            draw_tag(
                &mut annotated,
                zone_a_above_btn.x + 6,
                zone_a_above_btn.y + 6,
                "ZONE_A",
                scale,
            );

            // Zone B (right margin corridor).
            draw_dashed_rect(&mut annotated, zone_b_right_margin, 8, 6, line_w, 0x30);
            draw_tag(
                &mut annotated,
                zone_b_right_margin.x + 4,
                zone_b_right_margin.y + zone_b_right_margin.h / 2,
                "ZONE_B",
                scale,
            );

            // Zone C (bottom-right nav bar).
            draw_dashed_rect(&mut annotated, zone_c_nav_right, 6, 5, line_w, 0x30);
            draw_tag(
                &mut annotated,
                zone_c_nav_right.x + 6,
                zone_c_nav_right.y + 6,
                "ZONE_C",
                scale,
            );

            let out_path = primary.join(file);
            if let Err(error) = save_png(&annotated, &out_path) {
                let fallback_path = fallback.join(file);
                eprintln!(
                    "FB-13: {key}: cannot write {} ({error}); wrote {} instead",
                    out_path.display(),
                    fallback_path.display()
                );
                save_png(&annotated, &fallback_path)
                    .unwrap_or_else(|e| panic!("{}: {e}", fallback_path.display()));
            }

            entries.push(format!(
                concat!(
                    "  \"{key}\": {{\n",
                    "    \"screen\": {{\"w\": {w}, \"h\": {h}, \"dpi\": {dpi}}},\n",
                    "    \"reading_card_rect\": {reading_card},\n",
                    "    \"continue_btn_rect\": {continue_btn},\n",
                    "    \"nav_rect\": {nav},\n",
                    "    \"mine_icon_rect\": {mine_icon},\n",
                    "    \"zone_a_above_btn\": {zone_a},\n",
                    "    \"zone_b_right_margin\": {zone_b},\n",
                    "    \"zone_c_nav_right\": {zone_c}\n",
                    "  }}"
                ),
                key = key,
                w = w,
                h = h,
                dpi = dpi,
                reading_card = rect_json(reading_card_rect),
                continue_btn = rect_json(continue_btn_rect),
                nav = rect_json(nav_rect),
                mine_icon = rect_json(mine_icon_rect),
                zone_a = rect_json(zone_a_above_btn),
                zone_b = rect_json(zone_b_right_margin),
                zone_c = rect_json(zone_c_nav_right),
            ));
        }

        let json_text = format!("{{\n{}\n}}", entries.join(",\n"));
        eprintln!("FB-13 zones_metrics.json:\n{json_text}");

        let json_path = primary.join("zones_metrics.json");
        let write_primary = json_path
            .parent()
            .map(std::fs::create_dir_all)
            .transpose()
            .and_then(|_| std::fs::write(&json_path, format!("{json_text}\n")));
        if let Err(error) = write_primary {
            let fallback_path = fallback.join("zones_metrics.json");
            eprintln!(
                "FB-13: cannot write {} ({error}); wrote {} instead",
                json_path.display(),
                fallback_path.display()
            );
            if let Some(parent) = fallback_path.parent() {
                std::fs::create_dir_all(parent)
                    .unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
            }
            std::fs::write(&fallback_path, format!("{json_text}\n"))
                .unwrap_or_else(|e| panic!("{}: {e}", fallback_path.display()));
        }
    }

    fn save_png(c: &Canvas, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut q = c.clone();
        q.quantize16();
        let file = std::fs::File::create(path)?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), q.width, q.height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&q.packed()))
            .map_err(std::io::Error::other)
    }
}
