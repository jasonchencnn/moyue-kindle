// SPDX-License-Identifier: AGPL-3.0-or-later
//! Prepared decoration layers and native action bindings for theme v2 pages.

use std::collections::HashMap;
use std::io;
use std::rc::Rc;

use zeno::{Fill, PathData, Transform};

use crate::canvas::{Canvas, Painter};
use crate::geom::{Density, Rect, Screen};
use crate::text::{layout_paragraph, ui_hyphenator, Align, Paragraph, TextEngine, TextStyle};
use crate::theme::{Styles, INK};
use crate::theme_v2::{
    self, Appearance, CoverFrame, DecorationContent, Layout, LibraryCard, LineStyle, Page,
    ThemePackageV2,
};
use crate::tree::{ActionId, Kind, Node, NodeId, Tree, Widget};

/// Live values substituted into theme labels and decorations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Variables {
    /// Local calendar date.
    pub date: String,
    /// Battery percentage, including its percent sign.
    pub battery: String,
    /// Total books in the on-device library.
    pub book_count: String,
    /// Reading time recorded today.
    pub reading_today: String,
    /// Current quotation.
    pub quote: String,
    /// Current book title.
    pub book_title: String,
}

/// Expands known placeholders once, preserving unrecognized placeholders and
/// limiting the result to 512 characters for display.
pub fn substitute(template: &str, vars: &Variables) -> String {
    let mut out = String::new();
    let mut remaining = 512;
    let mut append = |value: &str| {
        for ch in value.chars().take(remaining) {
            out.push(ch);
            remaining -= 1;
        }
        remaining > 0
    };
    let mut rest = template;
    while let Some((before, tail)) = rest.split_once("{{") {
        if !append(before) {
            return out;
        }
        let Some((key, after)) = tail.split_once("}}") else {
            append("{{");
            rest = tail;
            break;
        };
        let value = match key.trim() {
            "date" => &vars.date,
            "battery" => &vars.battery,
            "book_count" => &vars.book_count,
            "reading_today" => &vars.reading_today,
            "quote" => &vars.quote,
            "book_title" => &vars.book_title,
            _ => {
                append("{{");
                append(&tail[..key.len() + 2]);
                rest = after;
                continue;
            }
        };
        if !append(value) {
            return out;
        }
        rest = after;
    }
    append(rest);
    out
}

/// A decoded asset in grayscale with one opacity byte per pixel.
pub struct GrayAsset {
    /// Image width.
    pub width: u32,
    /// Image height.
    pub height: u32,
    /// Row-major (gray, opacity) pixels.
    pub pixels: Vec<[u8; 2]>,
}

/// Cached grayscale pixels with transparency, independent of screen damage.
pub struct BakedLayer {
    rect: Rect,
    black: Canvas,
    transmission: Vec<u8>,
}

impl BakedLayer {
    fn bake(rect: Rect, mut paint: impl FnMut(&mut Painter)) -> Self {
        let mut black = Canvas::new(rect.w as u32, rect.h as u32);
        let mut white = black.clone();
        black.pixels.fill(0);
        for canvas in [&mut black, &mut white] {
            let clip = canvas.bounds();
            paint(&mut Painter::new(canvas, clip));
        }
        let transmission = white
            .pixels
            .iter()
            .zip(&black.pixels)
            .map(|(&w, &b)| w.saturating_sub(b))
            .collect();
        Self {
            rect,
            black,
            transmission,
        }
    }

    fn draw(&self, painter: &mut Painter, rect: Rect) {
        let Some(clip) = rect.intersect(&painter.clip) else {
            return;
        };
        let stride = self.black.stride as usize;
        let mut row = Vec::new();
        for y in clip.y..clip.bottom() {
            let offset = (y - rect.y) as usize * stride + (clip.x - rect.x) as usize;
            let end = offset + clip.w as usize;
            let gray = &self.black.pixels[offset..end];
            let transmission = &self.transmission[offset..end];
            let Some(start) = transmission.iter().position(|&t| t != 255) else {
                continue;
            };
            let end = transmission
                .iter()
                .rposition(|&t| t != 255)
                .unwrap_or(start)
                + 1;
            let x = clip.x + start as i32;
            let gray = &gray[start..end];
            let transmission = &transmission[start..end];
            let pixels = if transmission.iter().all(|&t| t == 0) {
                gray
            } else {
                row.clear();
                row.extend(
                    gray.iter()
                        .zip(transmission)
                        .enumerate()
                        .map(|(i, (&g, &t))| {
                            let under = u16::from(painter.canvas.get(x + i as i32, y));
                            g.saturating_add(((under * u16::from(t) + 127) / 255) as u8)
                        }),
                );
                &row
            };
            painter.blit_gray(x, y, pixels.len() as u32, 1, pixels.len(), pixels);
        }
    }
}

struct Bitmap {
    layer: Rc<BakedLayer>,
    offset: (i32, i32),
}

impl Bitmap {
    fn cropped(layer: Rc<BakedLayer>, visible: Rect) -> Self {
        Self {
            offset: (layer.rect.x - visible.x, layer.rect.y - visible.y),
            layer,
        }
    }
}

impl Widget for Bitmap {
    fn measure(&mut self, c: crate::tree::Constraints, _: &mut TextEngine) -> crate::geom::Size {
        c.max
    }

    fn paint(&self, rect: Rect, cx: &mut crate::tree::PaintCx<'_, '_>) {
        let full = Rect::new(
            rect.x + self.offset.0,
            rect.y + self.offset.1,
            self.layer.rect.w,
            self.layer.rect.h,
        );
        self.layer.draw(cx.painter, full);
    }
}

fn style(global: &Appearance, local: &Appearance) -> Appearance {
    Appearance {
        gray: local.gray.or(global.gray),
        fill_gray: local.fill_gray.or(global.fill_gray),
        corner_style: local.corner_style.or(global.corner_style),
        stroke_width: local.stroke_width.or(global.stroke_width),
        corner_radius: local.corner_radius.or(global.corner_radius),
        font_size: local.font_size.or(global.font_size),
        line_style: local.line_style.or(global.line_style),
    }
}

fn gray(style: &Appearance) -> u8 {
    style.gray.unwrap_or(0) * 17
}

fn font(st: &Styles, style: &Appearance) -> TextStyle {
    st.font_px(i32::from(style.font_size.unwrap_or(24).clamp(8, 128)))
        .gray(gray(style))
}

fn local_rect(rect: Rect, bounds: Rect) -> Rect {
    Rect::new(rect.x - bounds.x, rect.y - bounds.y, rect.w, rect.h)
}

fn draw_svg(p: &mut Painter, rect: Rect, path: &str, gray: u8, stroke: i32) {
    let commands: Vec<_> = path.commands().collect();
    if commands.is_empty() {
        return;
    }
    let b = zeno::bounds(&commands, Fill::NonZero, None);
    let inset = stroke.min(rect.w.min(rect.h) / 2) as f32;
    let w = (rect.w as f32 - 2.0 * inset).max(1.0);
    let h = (rect.h as f32 - 2.0 * inset).max(1.0);
    let scale = (w / b.width().max(0.001)).min(h / b.height().max(0.001));
    let transform = Transform::scale(scale, scale).then_translate(
        rect.x as f32 + (rect.w as f32 - b.width() * scale) / 2.0 - b.min.x * scale,
        rect.y as f32 + (rect.h as f32 - b.height() * scale) / 2.0 - b.min.y * scale,
    );
    if matches!(commands.last(), Some(zeno::Command::Close)) || stroke == 0 {
        if !b.is_empty() {
            p.fill_path(&commands, Some(transform), gray);
        }
    } else {
        p.stroke_path(&commands, stroke as f32, Some(transform), gray);
    }
}

fn draw_image(p: &mut Painter, rect: Rect, asset: &GrayAsset) {
    let aw = i64::from(asset.width);
    let ah = i64::from(asset.height);
    let w = i64::from(rect.w);
    let h = i64::from(rect.h);
    let dw = w.min((h * aw / ah).max(1)) as i32;
    let dh = h.min((w * ah / aw).max(1)) as i32;
    let x = rect.x + (rect.w - dw) / 2;
    let y = rect.y + (rect.h - dh) / 2;
    for dy in 0..dh {
        let sy = dy as usize * asset.height as usize / dh as usize;
        let mut row = Vec::with_capacity(dw as usize);
        for dx in 0..dw {
            let sx = dx as usize * asset.width as usize / dw as usize;
            let [g, a] = asset.pixels[sy * asset.width as usize + sx];
            let under = u16::from(p.canvas.get(x + dx, y + dy));
            row.push(
                ((u16::from(g) * u16::from(a) + under * u16::from(255 - a) + 127) / 255) as u8,
            );
        }
        p.blit_gray(x, y + dy, dw as u32, 1, dw as usize, &row);
    }
}

pub(crate) fn draw_rule(p: &mut Painter, rect: Rect, width: i32, gray: u8, pattern: LineStyle) {
    if rect.is_empty() {
        return;
    }
    let (length, cross, vertical) = if rect.w >= rect.h {
        (rect.w, rect.h, false)
    } else {
        (rect.h, rect.w, true)
    };
    let width = width.min(cross);
    let mut segment = |start: i32, offset: i32, run: i32| {
        let area = if vertical {
            Rect::new(rect.x + offset, rect.y + start, width, run)
        } else {
            Rect::new(rect.x + start, rect.y + offset, run, width)
        };
        p.fill_rect(area, gray);
    };
    let mid = (cross - width) / 2;
    match pattern {
        LineStyle::Dashed | LineStyle::Dotted => {
            let run = if pattern == LineStyle::Dashed {
                width * 4
            } else {
                width
            };
            for start in (0..length).step_by((run + 2 * width) as usize) {
                segment(start, mid, run.min(length - start));
            }
        }
        LineStyle::Double if cross >= width * 3 => {
            segment(0, mid - width, length);
            segment(0, mid + width, length);
        }
        LineStyle::HandDrawn => {
            for (i, start) in (0..length).step_by((width * 4) as usize).enumerate() {
                segment(
                    start,
                    mid.saturating_sub((i % 2) as i32).max(0),
                    (width * 4).min(length - start),
                );
            }
        }
        _ => segment(0, mid, length),
    }
}

fn draw_frame(p: &mut Painter, rect: Rect, style: &Appearance, density: Density) {
    let width = style
        .stroke_px(density)
        .unwrap_or(2)
        .min(rect.w.min(rect.h));
    let radius = density.px(i32::from(style.corner_radius.unwrap_or(0))) as f32;
    let pattern = style.line_style.unwrap_or(LineStyle::Solid);
    match pattern {
        LineStyle::Solid | LineStyle::Double => {
            p.stroke_round_rect(rect, radius, width as f32, gray(style));
            if pattern == LineStyle::Double {
                let inner = Rect::new(
                    rect.x + 2 * width,
                    rect.y + 2 * width,
                    rect.w - 4 * width,
                    rect.h - 4 * width,
                );
                if !inner.is_empty() {
                    p.stroke_round_rect(
                        inner,
                        (radius - 2.0 * width as f32).max(0.0),
                        width as f32,
                        gray(style),
                    );
                }
            }
        }
        _ => {
            for edge in [
                Rect::new(rect.x, rect.y, rect.w, width),
                Rect::new(rect.x, rect.bottom() - width, rect.w, width),
                Rect::new(rect.x, rect.y, width, rect.h),
                Rect::new(rect.right() - width, rect.y, width, rect.h),
            ] {
                draw_rule(p, edge, width, gray(style), pattern);
            }
        }
    }
}

enum Drawable {
    Svg(String),
    Image(Rc<GrayAsset>),
    Text(Paragraph),
    Line,
    Frame,
}

struct Decoration {
    rect: Rect,
    drawable: Drawable,
    style: Appearance,
}

impl Decoration {
    fn paint(&self, p: &mut Painter, origin: Rect, density: Density, text: &mut TextEngine) {
        let r = local_rect(self.rect, origin);
        let clip = p.clip;
        let Some(clipped) = clip.intersect(&r) else {
            return;
        };
        p.clip = clipped;
        match &self.drawable {
            Drawable::Svg(path) => draw_svg(
                p,
                r,
                path,
                gray(&self.style),
                self.style.stroke_px(density).unwrap_or(2),
            ),
            Drawable::Image(asset) => draw_image(p, r, asset),
            Drawable::Text(para) => {
                let layout = layout_paragraph(
                    text,
                    para,
                    r.w as f32,
                    ui_hyphenator(aristotle_i18n::language()),
                );
                layout.draw(
                    text,
                    p,
                    r.x as f32,
                    r.y as f32 + ((r.h as f32 - layout.height) / 2.0).max(0.0),
                );
            }
            Drawable::Line => draw_rule(
                p,
                r,
                self.style.stroke_px(density).unwrap_or(2),
                gray(&self.style),
                self.style.line_style.unwrap_or(LineStyle::Solid),
            ),
            Drawable::Frame => draw_frame(p, r, &self.style, density),
        }
        p.clip = clip;
    }
}

enum LayerItem {
    Baked(Rc<BakedLayer>, Option<ActionId>),
    Dynamic(Rect, String, TextStyle, Option<ActionId>),
}

/// Prepared chrome for one page and orientation.
pub struct PreparedPage {
    screen: Screen,
    card: Option<LibraryCard>,
    tokens: Appearance,
    underlay: Vec<LayerItem>,
    slots: Vec<PreparedSlot>,
    overlay: Vec<LayerItem>,
}

struct PreparedSlot {
    action: ActionId,
    rect: Rect,
    label: Option<String>,
    chrome: Rc<BakedLayer>,
    font: TextStyle,
    icon: bool,
}

/// A theme package's prepared pages, with static layers shared across tree rebuilds.
pub struct PreparedTheme(Vec<(Page, Rc<PreparedPage>)>);

impl PreparedTheme {
    /// Validates the package and bakes the supplied page layers.
    /// The host loads PNGs through `asset`, which keeps decoding out of the UI toolkit.
    pub fn prepare(
        package: &ThemePackageV2,
        screen: Screen,
        st: &Styles,
        text: &mut TextEngine,
        mut asset: impl FnMut(&str) -> io::Result<GrayAsset>,
    ) -> io::Result<Self> {
        theme_v2::validate_theme(package, screen).map_err(io::Error::other)?;
        let mut pages = Vec::new();
        let mut pixels_left = 20 * 1024 * 1024;
        for (page, landscape, layout) in package.layouts() {
            let short = screen.width.min(screen.height);
            let long = screen.width.max(screen.height);
            let (width, height) = if landscape {
                (long, short)
            } else {
                (short, long)
            };
            let screen = Screen {
                width,
                height,
                ..screen
            };
            let mut baker = Baker {
                st,
                text,
                screen,
                tokens: &package.tokens,
                asset: &mut asset,
                pixels_left,
            };
            pages.push((page, Rc::new(baker.prepare(page, layout)?)));
            pixels_left = baker.pixels_left;
        }
        Ok(Self(pages))
    }

    /// Paints the supplied pages off-screen, including both native power prompts.
    pub fn preflight(&self, styles: &Styles, text: &mut TextEngine) -> io::Result<()> {
        use crate::screens::{home, library, quick_panel, reader};

        let book = library::Book::new("Book title", "Author", 0.5);
        let books = vec![book.clone(); home::RECENT_BOOKS];
        let vars = Variables {
            date: "2026-12-05".into(),
            battery: "80%".into(),
            book_count: "10".into(),
            reading_today: "20 min".into(),
            quote: "A quiet reading day".into(),
            book_title: book.title.clone(),
        };
        for (page, screen, layout) in self.pages() {
            let r = Rect::new(0, 0, screen.width as i32, screen.height as i32);
            let mut canvas = Canvas::new(screen.width, screen.height);
            let mut paint = |mut tree: Tree, text: &mut TextEngine| {
                tree.set_density(screen.density);
                tree.layout(r, text);
                tree.paint(&mut Painter::new(&mut canvas, r), text);
            };
            if page == Page::Home {
                let view = home::Home {
                    reading: Some(&book),
                    recent: &books,
                    status: crate::status::StatusLine {
                        clock: "",
                        battery: None,
                        charging: false,
                    },
                    clock: home::ClockStyle::Off,
                    clock_text: home::ClockText::default(),
                    stats: None,
                    quote: home::quotes::QUOTES.first(),
                    pet: false,
                    pet_kind: home::pet::PetKind::FishingCat,
                };
                let (tree, _) = home::HomeUi::build_with_theme(
                    text,
                    styles,
                    &view,
                    r.size(),
                    Some((layout, &vars)),
                );
                paint(tree, text);
            } else if page == Page::Library {
                let items = library::sample_items(&books, library::View::Books);
                let shelf = library::Shelf {
                    place: library::Place::Home {
                        view: library::View::Books,
                        filter: library::Filter::All,
                    },
                    hero: None,
                    items: &items,
                    sort: "",
                    status: crate::status::StatusLine {
                        clock: "",
                        battery: None,
                        charging: false,
                    },
                    covers: library::CoverMode::Cards,
                    layout: library::LibraryLayout::Grid,
                    local_books_count: books.len(),
                };
                let theme = PageTheme {
                    page: layout.clone(),
                    vars: vars.clone(),
                };
                let (tree, _) = library::Library::build_shelf_with_theme(
                    text,
                    styles,
                    &shelf,
                    r.size(),
                    Default::default(),
                    Default::default(),
                    Some((&theme, None)),
                );
                paint(tree, text);
            } else if page == Page::Reader {
                let theme = PageTheme {
                    page: layout.clone(),
                    vars: vars.clone(),
                };
                let mut tree = Tree::new();
                let spec = reader::MenuSpec {
                    title: &book.title,
                    ..Default::default()
                };
                let mut menu = reader::build_menu(&mut tree, styles, &spec, &Default::default());
                tree.set_hidden(menu.root, false);
                tree.set_root(menu.root);
                tree.set_density(screen.density);
                tree.layout(r, text);
                menu.apply_theme(&mut tree, &theme, screen.density);
                paint(tree, text);
                let margins = layout.reader_margins(&vars, text, r.h / 10, r.h / 10);
                margins.paint(&mut Painter::new(&mut canvas, r));
            } else {
                for confirmation in [
                    None,
                    Some(quick_panel::PowerConfirmation::Reboot),
                    Some(quick_panel::PowerConfirmation::Poweroff),
                ] {
                    let mut tree = Tree::new();
                    tree.set_quick_panel_theme(Some(PageTheme {
                        page: layout.clone(),
                        vars: vars.clone(),
                    }));
                    let state = quick_panel::QuickPanelState {
                        confirmation,
                        ..Default::default()
                    };
                    let root = quick_panel::build_quick_panel(&mut tree, styles, &state);
                    tree.set_root(root);
                    paint(tree, text);
                }
            }
        }
        Ok(())
    }

    /// Gets the prepared layout for exactly this page and screen geometry.
    pub fn page(&self, page: Page, screen: Screen) -> Option<Rc<PreparedPage>> {
        self.0
            .iter()
            .find_map(|(key, p)| (*key == page && p.screen == screen).then(|| p.clone()))
    }

    /// Iterates the supplied layouts with their preflight geometry.
    pub fn pages(&self) -> impl Iterator<Item = (Page, Screen, &Rc<PreparedPage>)> {
        self.0
            .iter()
            .map(|(page, layout)| (*page, layout.screen, layout))
    }
}

struct Baker<'a, F> {
    st: &'a Styles,
    text: &'a mut TextEngine,
    screen: Screen,
    tokens: &'a Appearance,
    asset: &'a mut F,
    pixels_left: u64,
}

impl<F: FnMut(&str) -> io::Result<GrayAsset>> Baker<'_, F> {
    fn bake(
        &mut self,
        rect: Rect,
        paint: impl Fn(&mut Painter, &mut TextEngine),
    ) -> io::Result<Rc<BakedLayer>> {
        self.pixels_left = self
            .pixels_left
            .checked_sub(rect.w as u64 * rect.h as u64)
            .ok_or_else(|| io::Error::other("theme exceeds the baked layer pixel budget"))?;
        Ok(Rc::new(BakedLayer::bake(rect, |p| paint(p, self.text))))
    }

    fn layer(&mut self, items: &[theme_v2::Decoration], clip: Rect) -> io::Result<Vec<LayerItem>> {
        let mut layer = Vec::new();
        let mut run = Vec::new();
        let mut assets = HashMap::<&str, Rc<GrayAsset>>::new();
        let mut image_pixels_left: usize = 8 * 1024 * 1024;
        for item in items {
            let rect = theme_v2::resolve_slot_rect(&item.placement, self.screen)
                .map_err(io::Error::other)?;
            let Some(visible) = rect.intersect(&clip) else {
                continue;
            };
            let style = style(self.tokens, &item.style);
            if let DecorationContent::Text { text } = &item.content {
                if text.contains("{{") {
                    self.flush(&mut run, &mut layer, None, clip)?;
                    layer.push(LayerItem::Dynamic(
                        visible,
                        text.clone(),
                        font(self.st, &style),
                        item.action,
                    ));
                    continue;
                }
            }
            if item.action.is_some() {
                self.flush(&mut run, &mut layer, None, clip)?;
            }
            let drawable = match &item.content {
                DecorationContent::Svg { path } => Drawable::Svg(path.clone()),
                DecorationContent::Image { asset } => {
                    let decoded = match assets.entry(asset) {
                        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            let decoded = (self.asset)(asset)?;
                            if decoded.width == 0
                                || decoded.height == 0
                                || u64::from(decoded.width) * u64::from(decoded.height)
                                    != decoded.pixels.len() as u64
                            {
                                return Err(io::Error::other("invalid grayscale theme asset"));
                            }
                            image_pixels_left = image_pixels_left
                                .checked_sub(decoded.pixels.len())
                                .ok_or_else(|| {
                                    io::Error::other("theme layer exceeds the decoded image budget")
                                })?;
                            entry.insert(Rc::new(decoded))
                        }
                    };
                    Drawable::Image(decoded.clone())
                }
                DecorationContent::Text { text } => Drawable::Text(Paragraph::plain(
                    substitute(text, &Variables::default()),
                    font(self.st, &style),
                    Align::Center,
                )),
                DecorationContent::Line => Drawable::Line,
                DecorationContent::Frame => Drawable::Frame,
            };
            run.push(Decoration {
                rect,
                drawable,
                style,
            });
            if item.action.is_some() {
                self.flush(&mut run, &mut layer, item.action, clip)?;
            }
        }
        self.flush(&mut run, &mut layer, None, clip)?;
        Ok(layer)
    }

    fn flush(
        &mut self,
        run: &mut Vec<Decoration>,
        layer: &mut Vec<LayerItem>,
        action: Option<ActionId>,
        clip: Rect,
    ) -> io::Result<()> {
        let Some(rect) = run
            .iter()
            .filter_map(|d| d.rect.intersect(&clip))
            .reduce(|a, b| a.union(&b))
        else {
            return Ok(());
        };
        let density = self.screen.density;
        let bitmap = self.bake(rect, |p, text| {
            for item in run.iter() {
                item.paint(p, rect, density, text);
            }
        })?;
        layer.push(LayerItem::Baked(bitmap, action));
        run.clear();
        Ok(())
    }

    fn prepare(&mut self, page: Page, layout: &Layout) -> io::Result<PreparedPage> {
        let bounds = Rect::new(0, 0, self.screen.width as i32, self.screen.height as i32);
        let bands = crate::screens::reader::menu_bands(bounds);
        let clips = if page == Page::Reader {
            &bands[..]
        } else {
            std::slice::from_ref(&bounds)
        };
        let mut underlay = Vec::new();
        let mut overlay = Vec::new();
        for &clip in clips {
            underlay.extend(self.layer(&layout.underlay, clip)?);
            overlay.extend(self.layer(&layout.overlay, clip)?);
        }
        let mut slots = Vec::new();
        let density = self.screen.density;
        for slot in &layout.slots {
            let Some(placement) = slot.placement.as_ref().filter(|_| !slot.hidden) else {
                continue;
            };
            let rect =
                theme_v2::resolve_slot_rect(placement, self.screen).map_err(io::Error::other)?;
            let style = style(self.tokens, &slot.style);
            let font = font(self.st, &style);
            let chrome = self.bake(rect, |p, _| {
                let r = Rect::new(0, 0, rect.w, rect.h);
                if matches!(page, Page::Library | Page::Reader) {
                    let paper = style.fill_gray.map_or(255, |gray| gray * 17);
                    let radius = density.px(i32::from(style.corner_radius.unwrap_or(0)));
                    p.fill_round_rect(r, radius as f32, paper);
                }
                draw_frame(p, r, &style, density);
                if let Some(path) = &slot.svg_path {
                    let side = r.w.min(r.h).min(density.px(46));
                    let x = if slot.label.is_some() {
                        (r.w - side - density.px(24)).max(0) / 8
                    } else {
                        (r.w - side) / 2
                    };
                    draw_svg(
                        p,
                        Rect::new(x, (r.h - side) / 2, side, side),
                        path,
                        gray(&style),
                        style.stroke_px(density).unwrap_or(2),
                    );
                }
            })?;
            slots.push(PreparedSlot {
                action: slot.action,
                rect,
                label: slot.label.clone(),
                chrome,
                font,
                icon: slot.svg_path.is_some(),
            });
        }
        Ok(PreparedPage {
            screen: self.screen,
            card: layout.card.clone().map(|mut card| {
                card.style = style(self.tokens, &card.style);
                card
            }),
            tokens: self.tokens.clone(),
            underlay,
            slots,
            overlay,
        })
    }
}

/// A prepared layout and the current values of its dynamic labels.
#[derive(Clone)]
pub struct PageTheme {
    /// Shared, geometry-specific layout.
    pub page: Rc<PreparedPage>,
    /// Current values for dynamic labels.
    pub vars: Variables,
}

impl Tree {
    /// Supplies the theme for the next quick-panel mount or update.
    pub fn set_quick_panel_theme(&mut self, theme: Option<PageTheme>) -> bool {
        let unchanged = match (&self.quick_theme, &theme) {
            (Some(old), Some(new)) => Rc::ptr_eq(&old.page, &new.page) && old.vars == new.vars,
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            self.quick_theme = theme;
        }
        !unchanged
    }
}

pub(crate) struct RenderedPage {
    pub root: NodeId,
    pub slots: Vec<(ActionId, NodeId)>,
    dynamic: Vec<(NodeId, String)>,
}

impl RenderedPage {
    pub fn update(&self, tree: &mut Tree, vars: &Variables) {
        for (node, template) in &self.dynamic {
            tree.set_text(*node, &substitute(template, vars));
        }
    }
}

/// Noninteractive reader decoration baked only inside the layout's margins.
#[derive(Default)]
pub struct ReaderMargins(Vec<BakedLayer>);

impl ReaderMargins {
    /// Whether this layout has any visible margin decoration.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The changed rectangles in screen pixels.
    pub fn rects(&self) -> impl Iterator<Item = Rect> + '_ {
        self.0.iter().map(|layer| layer.rect)
    }

    /// Blends decorations into a reading page, preserving its body pixels.
    pub fn paint(&self, painter: &mut Painter) {
        for layer in &self.0 {
            layer.draw(painter, layer.rect);
        }
    }
}

impl PreparedPage {
    /// The optional repeated book-card template.
    pub fn library_card(&self) -> Option<&LibraryCard> {
        self.card.as_ref()
    }

    /// Whether a rendered page matches this layout's screen dimensions.
    pub fn fits(&self, width: u32, height: u32) -> bool {
        (self.screen.width, self.screen.height) == (width, height)
    }

    pub(crate) fn screen_rect(&self) -> Rect {
        Rect::new(0, 0, self.screen.width as i32, self.screen.height as i32)
    }

    pub(crate) fn tokens(&self) -> &Appearance {
        &self.tokens
    }

    /// Bakes passive ornaments into the intersection of the reader menu
    /// bands and the margins reserved by the current book layout.
    pub fn reader_margins(
        &self,
        vars: &Variables,
        text: &mut TextEngine,
        top_margin: i32,
        bottom_margin: i32,
    ) -> ReaderMargins {
        let screen = Rect::new(0, 0, self.screen.width as i32, self.screen.height as i32);
        let [top, bottom] = crate::screens::reader::menu_bands(screen);
        let top = Rect::new(top.x, top.y, top.w, top.h.min(top_margin.max(0)));
        let height = bottom.h.min(bottom_margin.max(0));
        let bottom = Rect::new(bottom.x, bottom.bottom() - height, bottom.w, height);
        let mut layers = Vec::new();
        for clip in [top, bottom] {
            let elements: Vec<_> = self
                .underlay
                .iter()
                .chain(&self.overlay)
                .filter_map(|item| {
                    let rect = match item {
                        LayerItem::Baked(bitmap, None) => bitmap.rect,
                        LayerItem::Dynamic(rect, _, _, None) => *rect,
                        _ => return None,
                    };
                    Some((item, rect.intersect(&clip)?))
                })
                .collect();
            if let Some(rect) = elements
                .iter()
                .map(|(_, rect)| *rect)
                .reduce(|a, b| a.union(&b))
            {
                let layer = BakedLayer::bake(rect, |p| {
                    for (item, _) in &elements {
                        match item {
                            LayerItem::Baked(bitmap, _) => {
                                bitmap.draw(p, local_rect(bitmap.rect, rect))
                            }
                            LayerItem::Dynamic(area, template, font, _) => Decoration {
                                rect: *area,
                                drawable: Drawable::Text(Paragraph::plain(
                                    substitute(template, vars),
                                    font.clone(),
                                    Align::Center,
                                )),
                                style: Appearance::default(),
                            }
                            .paint(p, rect, self.screen.density, text),
                        }
                    }
                });
                if layer.transmission.iter().any(|&alpha| alpha != 255) {
                    layers.push(layer);
                }
            }
        }
        ReaderMargins(layers)
    }

    pub(crate) fn targets(&self) -> impl Iterator<Item = (ActionId, Rect)> + '_ {
        self.slots
            .iter()
            .map(|slot| (slot.action, slot.rect))
            .chain(self.overlay.iter().filter_map(|item| match item {
                LayerItem::Baked(bitmap, action) => Some(((*action)?, bitmap.rect)),
                LayerItem::Dynamic(rect, _, _, action) => Some(((*action)?, *rect)),
            }))
    }

    pub(crate) fn content_bounds(&self) -> Option<Rect> {
        self.underlay
            .iter()
            .chain(&self.overlay)
            .map(|item| match item {
                LayerItem::Baked(bitmap, _) => bitmap.rect,
                LayerItem::Dynamic(rect, ..) => *rect,
            })
            .chain(self.slots.iter().map(|slot| slot.rect))
            .reduce(|a, b| a.union(&b))
    }

    pub(crate) fn compose(
        &self,
        t: &mut Tree,
        vars: &Variables,
        mut available: impl FnMut(ActionId) -> bool,
        native_content: impl FnMut(&mut Tree, ActionId, TextStyle) -> NodeId,
    ) -> RenderedPage {
        self.compose_with_native(t, vars, None, None, |id, _| available(id), native_content)
    }

    pub(crate) fn compose_with_native(
        &self,
        t: &mut Tree,
        vars: &Variables,
        native: Option<NodeId>,
        paint_bands: Option<[Rect; 2]>,
        mut available: impl FnMut(ActionId, Rect) -> bool,
        mut native_content: impl FnMut(&mut Tree, ActionId, TextStyle) -> NodeId,
    ) -> RenderedPage {
        let mut dynamic = Vec::new();
        let mut slots = Vec::new();
        let visible = |rect: Rect| match paint_bands {
            Some(bands) => bands.iter().find_map(|band| rect.intersect(band)),
            None => Some(rect),
        };
        let mut layer = |t: &mut Tree, items: &[LayerItem], dynamic: &mut Vec<_>| {
            let mut children = Vec::new();
            for item in items {
                let (rect, action) = match item {
                    LayerItem::Baked(bitmap, action) => (bitmap.rect, *action),
                    LayerItem::Dynamic(rect, _, _, action) => (*rect, *action),
                };
                let Some(crop) = visible(rect) else {
                    continue;
                };
                let content = match item {
                    LayerItem::Baked(bitmap, _) => t.custom(Bitmap::cropped(bitmap.clone(), crop)),
                    LayerItem::Dynamic(_, template, font, _) => {
                        label(t, template, font.clone(), vars, dynamic)
                    }
                };
                let enabled = action.filter(|&id| available(id, rect));
                if native.is_some() && action.is_some() && enabled.is_none() {
                    continue;
                }
                children.push(position(t, rect, crop, [content], enabled, false).0);
            }
            t.add(Node::new(Kind::Stack), children)
        };
        let underlay = layer(t, &self.underlay, &mut dynamic);
        let overlay = layer(t, &self.overlay, &mut dynamic);
        let mut controls = Vec::new();
        for slot in &self.slots {
            if !available(slot.action, slot.rect) {
                continue;
            }
            let Some(crop) = visible(slot.rect) else {
                continue;
            };
            let bitmap = t.custom(Bitmap::cropped(slot.chrome.clone(), crop));
            let content = if let Some(template) = &slot.label {
                Some(label(t, template, slot.font.clone(), vars, &mut dynamic))
            } else if slot.icon {
                None
            } else {
                Some(native_content(t, slot.action, slot.font.clone()))
            };
            let (placed, node) = position(
                t,
                slot.rect,
                crop,
                [bitmap].into_iter().chain(content),
                Some(slot.action),
                true,
            );
            controls.push(placed);
            slots.push((slot.action, node));
        }
        let controls = t.add(Node::new(Kind::Stack), controls);
        let root = t.add(
            Node::new(Kind::Stack),
            [underlay]
                .into_iter()
                .chain(native)
                .chain([controls, overlay]),
        );
        RenderedPage {
            root,
            slots,
            dynamic,
        }
    }
}

fn label(
    t: &mut Tree,
    template: &str,
    font: TextStyle,
    vars: &Variables,
    dynamic: &mut Vec<(NodeId, String)>,
) -> NodeId {
    let text = t.text(Paragraph::plain(
        substitute(template, vars),
        font,
        Align::Center,
    ));
    if template.contains("{{") {
        dynamic.push((text, template.to_owned()));
    }
    t.align(0.5, 0.5, text)
}

fn position(
    t: &mut Tree,
    rect: Rect,
    paint: Rect,
    children: impl IntoIterator<Item = NodeId>,
    action: Option<ActionId>,
    slot: bool,
) -> (NodeId, NodeId) {
    let mut node = Node::new(Kind::Stack);
    node.action = action;
    node.slot = action.filter(|_| slot);
    node.hit_passthrough = action.is_none();
    let node = if paint == rect {
        t.add(node, children)
    } else {
        node.feedback = crate::tree::Feedback::None;
        let content = t.add(Node::new(Kind::Stack), children);
        let clipped = t.positioned(local_rect(paint, rect), content);
        t.add(node, [clipped])
    };
    (t.positioned(rect, node), node)
}

/// Wraps a cover in the selected frame, preserving its outer layout box.
pub(crate) fn framed_cover(t: &mut Tree, cover: NodeId, card: &LibraryCard) -> NodeId {
    let frame = card.frame();
    let padding = match frame {
        CoverFrame::None => return cover,
        CoverFrame::Spine => crate::geom::Insets::new(0, 0, 0, 18),
        CoverFrame::Stamp => crate::geom::Insets::all(10),
        CoverFrame::Polaroid => crate::geom::Insets::new(10, 10, 26, 10),
        CoverFrame::Shadow => crate::geom::Insets::new(0, 6, 6, 0),
    };
    let chrome = t.custom(CoverMat {
        frame,
        appearance: card.style.clone(),
        radius: card.radius,
    });
    let photo = t.pad(padding, cover);
    t.add(Node::new(Kind::Stack), [chrome, photo])
}

struct CoverMat {
    frame: CoverFrame,
    appearance: Appearance,
    radius: Option<f32>,
}

impl Widget for CoverMat {
    fn measure(&mut self, c: crate::tree::Constraints, _: &mut TextEngine) -> crate::geom::Size {
        c.constrain(crate::geom::Size::new(0, 0))
    }

    fn paint(&self, r: Rect, cx: &mut crate::tree::PaintCx) {
        let p = &mut cx.painter;
        let ink = gray(&self.appearance);
        let paper = self.appearance.fill_gray.map_or(245, |g| g * 17);
        let radius = match self.appearance.corner_style {
            Some(theme_v2::CornerStyle::Square | theme_v2::CornerStyle::Chamfer) => 0.0,
            _ => self
                .radius
                .unwrap_or(f32::from(self.appearance.corner_radius.unwrap_or(4))),
        };
        p.fill_round_rect(
            r,
            radius,
            if self.frame == CoverFrame::Shadow {
                ink
            } else {
                paper
            },
        );
        match self.frame {
            CoverFrame::Spine => {
                let w = (r.w / 12).clamp(2, 12);
                p.fill_rect(Rect::new(r.x, r.y, w, r.h), ink);
                p.fill_rect(Rect::new(r.x + w, r.y, 2, r.h), 160);
            }
            CoverFrame::Stamp => {
                let step = (r.w / 10).clamp(5, 16);
                for x in (r.x..r.right()).step_by(step as usize) {
                    for y in [r.y, r.bottom() - 3] {
                        p.fill_round_rect(Rect::new(x, y, 4, 3), 1.5, ink);
                    }
                }
                for y in (r.y..r.bottom()).step_by(step as usize) {
                    for x in [r.x, r.right() - 3] {
                        p.fill_round_rect(Rect::new(x, y, 3, 4), 1.5, ink);
                    }
                }
            }
            CoverFrame::Polaroid => {
                let width = self.appearance.stroke_px(cx.text.density()).unwrap_or(2);
                p.stroke_round_rect(r, radius, width as f32, ink);
            }
            CoverFrame::None | CoverFrame::Shadow => {}
        }
    }
}

pub(crate) fn native_controls(t: &Tree, root: NodeId) -> HashMap<ActionId, NodeId> {
    fn collect(t: &Tree, id: NodeId, controls: &mut HashMap<ActionId, NodeId>) {
        let node = t.node(id);
        if let Some(action) = node.action {
            controls.entry(action).or_insert(id);
        }
        for &child in &node.children {
            collect(t, child, controls);
        }
    }
    let mut controls = HashMap::new();
    collect(t, root, &mut controls);
    controls
}

pub(crate) fn keeps_native_targets(
    tree: &Tree,
    controls: &HashMap<ActionId, NodeId>,
    density: Density,
    action: ActionId,
    rect: Rect,
) -> bool {
    controls.iter().all(|(&id, &node)| {
        let native = tree.rect(node);
        native.is_empty()
            || !rect.intersects(&native.expand_to(crate::geom::min_target(density)))
            || (id == action && rect.contains_rect(&native))
    })
}

pub(crate) fn native_control(t: &mut Tree, node: NodeId, font: TextStyle) -> NodeId {
    enum Content {
        Text(String),
        Icon(crate::icons::Icon),
    }
    fn content(t: &Tree, id: NodeId) -> Option<Content> {
        let node = t.node(id);
        match &node.kind {
            Kind::Text { para, .. } => Some(Content::Text(
                para.spans.iter().map(|span| span.text.as_str()).collect(),
            )),
            Kind::Icon { icon, .. } => Some(Content::Icon(*icon)),
            Kind::Custom(_) if t.widget::<crate::widgets::BookmarkRibbon>(id).is_some() => {
                Some(Content::Icon(crate::icons::Icon::Bookmark))
            }
            _ => node.children.iter().find_map(|&child| content(t, child)),
        }
    }
    match content(t, node) {
        Some(Content::Text(text)) => native_label(t, &text, font),
        Some(Content::Icon(icon)) => native_icon(t, icon),
        None => t.gap(0, 0),
    }
}

pub(crate) fn native_label(t: &mut Tree, text: &str, font: TextStyle) -> NodeId {
    let text = t.text(Paragraph::plain(text, font, Align::Center));
    t.align(0.5, 0.5, text)
}

pub(crate) fn native_icon(t: &mut Tree, icon: crate::icons::Icon) -> NodeId {
    let icon = t.icon(icon, 34, INK);
    t.align(0.5, 0.5, icon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Point;
    use crate::screens::{home, quick_panel};
    use crate::text::{FamilyId, Fonts};
    use crate::theme_v2::{Anchor, Decoration, PageLayouts, Pages, Placement, Slot};
    use crate::tree::Hit;

    fn engine() -> TextEngine {
        TextEngine::new(Fonts::embedded())
    }

    fn place(x: u16, y: u16, width: u16, height: u16) -> Placement {
        Placement {
            anchor: Anchor::TopLeft,
            x,
            y,
            width,
            height,
        }
    }

    fn decor(placement: Placement, content: DecorationContent, gray: u8) -> Decoration {
        Decoration {
            placement,
            content,
            action: None,
            style: Appearance {
                gray: Some(gray),
                ..Appearance::default()
            },
        }
    }

    fn slot(action: ActionId, placement: Option<Placement>) -> Slot {
        Slot {
            action,
            placement,
            hidden: false,
            label: None,
            svg_path: None,
            style: Appearance::default(),
        }
    }

    fn render(tree: &mut Tree, text: &mut TextEngine, screen: Screen) -> Canvas {
        tree.set_density(screen.density);
        let mut canvas = Canvas::new(screen.width, screen.height);
        let r = canvas.bounds();
        tree.layout(r, text);
        tree.paint(&mut Painter::new(&mut canvas, r), text);
        canvas
    }

    fn action_at(tree: &Tree, x: i32, y: i32) -> Option<(ActionId, Rect)> {
        match tree.hit(Point { x, y }) {
            Hit::Target(id) => Some((tree.node(id).action?, tree.rect(id))),
            _ => None,
        }
    }

    #[test]
    fn library_theme_prepares_the_published_card_template() {
        let screen = Screen::new(600, 800, 167).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let package = ThemePackageV2 {
            schema_version: 2,
            tokens: Appearance::default(),
            pages: Pages {
                library: Some(PageLayouts {
                    portrait: Layout {
                        card: Some(theme_v2::LibraryCard {
                            layout: Some(theme_v2::CardLayout::Grid4),
                            frame: Some(theme_v2::CoverFrame::Stamp),
                            ..Default::default()
                        }),
                        ..Layout::default()
                    },
                    landscape: None,
                }),
                ..Pages::default()
            },
        };
        let prepared =
            PreparedTheme::prepare(&package, screen, &styles, &mut engine(), |_| unreachable!())
                .unwrap();
        let page = prepared.page(Page::Library, screen).unwrap();
        let card = page.library_card().unwrap();
        assert_eq!(card.columns(), 4);
        assert_eq!(card.frame(), theme_v2::CoverFrame::Stamp);
    }

    #[test]
    fn library_card_layouts_keep_real_book_hits_and_native_fallback_pixels() {
        use crate::geom::min_target;
        use crate::screens::library::{self, action, Library};
        use theme_v2::{CardColumns, CoverFrame, LibraryCard};
        let books = library::sample_books();
        let items = library::sample_items(&books, library::View::Books);
        let shelf = library::Shelf {
            place: library::Place::Home {
                view: library::View::Books,
                filter: library::Filter::All,
            },
            hero: None,
            items: &items,
            sort: "",
            status: crate::status::StatusLine {
                clock: "12:00",
                battery: None,
                charging: false,
            },
            covers: library::CoverMode::Photos,
            layout: library::LibraryLayout::List,
            local_books_count: books.len(),
        };
        for (width, height, dpi) in [(600, 800, 167), (800, 600, 167), (1264, 1680, 300)] {
            let screen = Screen::new(width, height, dpi).unwrap();
            let styles = Styles::new(FamilyId(0)).with_density(screen.density);
            let mut text = engine();
            let size = crate::geom::Size::new(width as i32, height as i32);
            let channels = library::ChannelVisibility::default();
            let (mut native, _) = Library::build_shelf_with_options(
                &mut text,
                &styles,
                &shelf,
                size,
                channels,
                Default::default(),
            );
            let (mut fallback, _) = Library::build_shelf_with_theme(
                &mut text,
                &styles,
                &shelf,
                size,
                channels,
                Default::default(),
                None,
            );
            assert_eq!(
                render(&mut native, &mut text, screen),
                render(&mut fallback, &mut text, screen)
            );

            for (cols, frame) in [
                (1, CoverFrame::Polaroid),
                (2, CoverFrame::Spine),
                (3, CoverFrame::None),
                (4, CoverFrame::Stamp),
            ] {
                let layout = Layout {
                    card: Some(LibraryCard {
                        columns: Some(CardColumns::Count(cols)),
                        frame: Some(frame),
                        gap: Some(48.0),
                        ..LibraryCard::default()
                    }),
                    underlay: vec![decor(place(0, 0, 40, 40), DecorationContent::Frame, 2)],
                    overlay: vec![decor(place(0, 350, 1000, 60), DecorationContent::Frame, 1)],
                    ..Layout::default()
                };
                let package = ThemePackageV2 {
                    schema_version: 2,
                    tokens: Appearance::default(),
                    pages: Pages {
                        library: Some(PageLayouts {
                            portrait: layout.clone(),
                            landscape: Some(layout),
                        }),
                        ..Pages::default()
                    },
                };
                let prepared = PreparedTheme::prepare(
                    &package,
                    screen,
                    &styles,
                    &mut text,
                    |_| unreachable!(),
                )
                .unwrap();
                let theme = PageTheme {
                    page: prepared.page(Page::Library, screen).unwrap(),
                    vars: Variables::default(),
                };
                let (mut tree, library) = Library::build_shelf_with_theme(
                    &mut text,
                    &styles,
                    &shelf,
                    size,
                    channels,
                    Default::default(),
                    Some((&theme, None)),
                );
                let canvas = render(&mut tree, &mut text, screen);
                assert_ne!(canvas.get(0, 0), 255);
                let mut first_y = None;
                let mut first_row = 0;
                for node in (0..tree.len()).map(|i| NodeId(i as u32)) {
                    let Some(id) = tree.node(node).action else {
                        continue;
                    };
                    let rect = tree.rect(node);
                    if !(action::ITEM..action::ITEM + action::PAGE_ACTION_SLOTS).contains(&id)
                        || rect.is_empty()
                    {
                        continue;
                    }
                    let min = min_target(screen.density);
                    assert!(
                        rect.w >= min && rect.h >= min,
                        "{screen:?} {cols}: {rect:?}"
                    );
                    assert!(canvas.bounds().contains_rect(&rect));
                    let point = rect.center();
                    assert_eq!(action_at(&tree, point.x, point.y), Some((id, rect)));
                    assert!(library.item_index(id).is_some());
                    if rect.y == *first_y.get_or_insert(rect.y) {
                        first_row += 1;
                    }
                }
                assert_eq!(first_row, usize::from(cols), "{screen:?}");
            }
        }
    }

    #[test]
    fn library_cover_frames_have_distinct_pixels() {
        let screen = Screen::new(300, 400, 300).unwrap();
        let mut text = engine();
        let mut frames = Vec::new();
        for frame in [
            CoverFrame::None,
            CoverFrame::Spine,
            CoverFrame::Stamp,
            CoverFrame::Polaroid,
        ] {
            let mut tree = Tree::new();
            let photo = tree.add(Node::plain().bg(160), []);
            let card = LibraryCard {
                frame: Some(frame),
                ..LibraryCard::default()
            };
            let cover = framed_cover(&mut tree, photo, &card);
            let fixed = tree.fixed(Some(160), Some(220), Some(cover));
            let root = tree.align(0.5, 0.5, fixed);
            tree.set_root(root);
            let canvas = render(&mut tree, &mut text, screen);
            assert!(!frames.contains(&canvas), "duplicate {frame:?} frame");
            frames.push(canvas);
        }
    }

    #[test]
    fn reader_layers_stay_out_of_the_body_and_cannot_capture_page_turns() {
        use crate::screens::reader;
        let screen = Screen::new(600, 800, 167).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let mut text = engine();
        let mut package = ThemePackageV2 {
            schema_version: 2,
            tokens: Appearance::default(),
            pages: Pages {
                reader: Some(PageLayouts {
                    portrait: Layout {
                        underlay: vec![decor(place(0, 20, 200, 70), DecorationContent::Frame, 0)],
                        slots: vec![slot(
                            reader::action::CONTENTS,
                            Some(place(0, 880, 200, 110)),
                        )],
                        overlay: vec![decor(place(0, 480, 200, 70), DecorationContent::Line, 0)],
                        ..Layout::default()
                    },
                    landscape: None,
                }),
                ..Pages::default()
            },
        };
        let prepare = |pkg, text| {
            PreparedTheme::prepare(pkg, screen, &styles, text, |_| unreachable!()).unwrap()
        };
        let prepared = prepare(&package, &mut text);
        let page = prepared.page(Page::Reader, screen).unwrap();
        let mut tree = Tree::new();
        let body = tree.add(Node::new(Kind::Stack).bg(220), []);
        let controls = page.compose(
            &mut tree,
            &Variables::default(),
            |_| true,
            |t, _, font| native_label(t, "Contents", font),
        );
        let root = tree.add(Node::new(Kind::Stack), [body, controls.root]);
        tree.set_root(root);
        let canvas = render(&mut tree, &mut text, screen);
        assert_eq!(canvas.get(40, 400), 220);
        assert_ne!(canvas.get(40, 16), 220);
        assert_eq!(action_at(&tree, 20, 400), None);
        assert_eq!(
            reader::zone_at(canvas.bounds(), Point { x: 20, y: 400 }),
            reader::Zone::Prev
        );
        assert_eq!(
            reader::zone_at(canvas.bounds(), Point { x: 500, y: 400 }),
            reader::Zone::Next
        );
        let (action, rect) = action_at(&tree, 55, 735).unwrap();
        assert_eq!(action, reader::action::CONTENTS);
        assert!(reader::zones(canvas.bounds())[3].1.contains_rect(&rect));
        let margins = page.reader_margins(&Variables::default(), &mut text, 28, 28);
        let mut canvas = Canvas::new(600, 800);
        canvas.pixels.fill(220);
        margins.paint(&mut Painter::new(&mut canvas, Rect::new(0, 0, 600, 800)));
        assert_ne!(canvas.get(40, 16), 220);
        assert_eq!(canvas.get(0, 36), 220);
        package.pages.reader.as_mut().unwrap().portrait.slots[0].placement =
            Some(place(0, 400, 200, 110));
        assert!(theme_v2::validate_theme(&package, screen).is_err());
    }

    #[test]
    fn reader_menu_chrome_stays_on_native_bars_and_progress_is_live() {
        use crate::screens::reader;
        let screen = Screen::new(1072, 1448, 300).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let layout = Layout {
            underlay: vec![decor(place(150, 20, 300, 150), DecorationContent::Frame, 0)],
            slots: vec![slot(
                reader::action::CONTENTS,
                Some(place(120, 0, 220, 110)),
            )],
            ..Layout::default()
        };
        let package = ThemePackageV2 {
            schema_version: 2,
            tokens: Appearance {
                gray: Some(1),
                ..Default::default()
            },
            pages: Pages {
                reader: Some(PageLayouts {
                    portrait: layout,
                    landscape: None,
                }),
                ..Pages::default()
            },
        };
        let mut text = engine();
        let prepared =
            PreparedTheme::prepare(&package, screen, &styles, &mut text, |_| unreachable!())
                .unwrap();
        let theme = PageTheme {
            page: prepared.page(Page::Reader, screen).unwrap(),
            vars: Variables::default(),
        };
        let mut tree = Tree::new();
        let spec = reader::MenuSpec {
            title: "Book title",
            ..Default::default()
        };
        let mut menu = reader::build_menu(&mut tree, &styles, &spec, &Default::default());
        let body = tree.add(Node::new(Kind::Stack).bg(220), []);
        let root = tree.add(Node::new(Kind::Stack), [body, menu.root]);
        tree.set_root(root);
        tree.set_hidden(menu.root, false);
        let native = render(&mut tree, &mut text, screen);
        let top = tree.rect(menu.top).bottom() as usize;
        let bottom = tree.rect(menu.sheet).y as usize;
        menu.apply_theme(&mut tree, &theme, screen.density);
        let empty = render(&mut tree, &mut text, screen);
        menu.set_progress(&mut tree, 0.75);
        let progress = render(&mut tree, &mut text, screen);
        let stride = native.stride as usize;
        assert_eq!(
            &progress.pixels[top * stride..bottom * stride],
            &native.pixels[top * stride..bottom * stride],
        );
        assert_eq!(progress.get(400, 1443), 17);
        assert_eq!(empty.get(400, 1443), 210);
        assert_eq!(
            action_at(&tree, 150, 50).map(|(id, _)| id),
            Some(reader::action::BACK),
            "the themed Contents target must leave the native Back button accessible",
        );
        tree.set_hidden(menu.root, true);
        let quiet = render(&mut tree, &mut text, screen);
        assert!(quiet.pixels.iter().all(|&pixel| pixel == 220));
        assert_eq!(action_at(&tree, 150, 50), None);
    }

    #[test]
    fn three_layers_share_cached_bitmaps_and_keep_dynamic_overlay_in_order() {
        let screen = Screen::new(600, 800, 167).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let mut text = engine();
        let mut control = slot(home::action::ALL_BOOKS, Some(place(100, 200, 240, 116)));
        control.label = Some("{{book_title}}".into());
        let thick = Placement {
            height: 20,
            ..place(100, 200, 240, 116)
        };
        let face = ThemePackageV2 {
            schema_version: 2,
            tokens: Appearance::default(),
            pages: Pages {
                home: Some(PageLayouts {
                    portrait: Layout {
                        underlay: vec![decor(
                            thick,
                            DecorationContent::Image {
                                asset: "assets/background.png".into(),
                            },
                            0,
                        )],
                        slots: vec![control],
                        overlay: vec![
                            decor(thick, DecorationContent::Line, 10),
                            decor(
                                place(100, 320, 400, 90),
                                DecorationContent::Text {
                                    text: "{{quote}}".into(),
                                },
                                0,
                            ),
                            decor(
                                place(100, 440, 240, 80),
                                DecorationContent::Svg {
                                    path: "M 0 0 L 50 30 L 100 0".into(),
                                },
                                0,
                            ),
                        ],
                        ..Layout::default()
                    },
                    landscape: None,
                }),
                ..Pages::default()
            },
        };
        let prepared = PreparedTheme::prepare(&face, screen, &styles, &mut text, |_| {
            Ok(GrayAsset {
                width: 24,
                height: 2,
                pixels: vec![[34, 255]; 48],
            })
        })
        .unwrap();
        let page = prepared.page(Page::Home, screen).unwrap();
        assert!(Rc::ptr_eq(
            &page,
            &prepared.page(Page::Home, screen).unwrap()
        ));
        assert!(matches!(
            page.underlay.as_slice(),
            [LayerItem::Baked(_, None)]
        ));
        assert!(matches!(
            page.overlay.as_slice(),
            [
                LayerItem::Baked(_, None),
                LayerItem::Dynamic(..),
                LayerItem::Baked(_, None)
            ]
        ));
        let view = home::Home {
            reading: None,
            recent: &[],
            status: crate::status::StatusLine {
                clock: "12:00",
                battery: None,
                charging: false,
            },
            clock: home::ClockStyle::Off,
            clock_text: home::ClockText::default(),
            stats: None,
            quote: None,
            pet: false,
            pet_kind: home::pet::PetKind::FishingCat,
        };
        let size = crate::geom::Size::new(600, 800);
        let (mut native, _) = home::HomeUi::build_for_size(&mut text, &styles, &view, size);
        let (mut disabled, _) =
            home::HomeUi::build_with_theme(&mut text, &styles, &view, size, None);
        assert_eq!(
            render(&mut native, &mut text, screen),
            render(&mut disabled, &mut text, screen)
        );
        let mut vars = Variables {
            quote: "ABC".into(),
            book_title: "Library".into(),
            ..Default::default()
        };
        let (mut tree, themed) =
            home::HomeUi::build_with_theme(&mut text, &styles, &view, size, Some((&page, &vars)));
        let old = render(&mut tree, &mut text, screen);
        assert_eq!(old.get(95, 165), 170); // Foreground line above the bitmap and button.
        assert_eq!(old.get(95, 168), 34); // Background image visible through the slot.
        let Hit::Target(target) = tree.hit(Point { x: 95, y: 165 }) else {
            panic!("decoration covered slot")
        };
        assert_eq!(tree.node(target).slot, Some(home::action::ALL_BOOKS));
        assert_eq!(tree.node(target).action, Some(home::action::ALL_BOOKS));
        vars.quote = "XYZ".into();
        themed.update_theme(&mut tree, &vars);
        let new = render(&mut tree, &mut text, screen);
        assert!(new.diff_bounds(&old, Rect::new(60, 256, 223, 51)).is_some());
        assert_eq!(old.get(95, 165), new.get(95, 165));
        assert_eq!(
            substitute("{{ quote }} / {{unknown}} / {{", &vars),
            "XYZ / {{unknown}} / {{"
        );
    }

    #[test]
    fn native_quick_safety_targets_survive_theme_and_confirmation() {
        use quick_panel::action::*;
        let screen = Screen::new(600, 800, 167).unwrap();
        let styles = Styles::new(FamilyId(0)).with_density(screen.density);
        let mut text = engine();
        let slots = theme_v2::QUICK_PANEL_ACTIONS
            .into_iter()
            .map(|id| {
                if id == REBOOT {
                    slot(id, Some(place(150, 450, 200, 116)))
                } else {
                    Slot {
                        hidden: !theme_v2::is_locked_quick_action(id),
                        ..slot(id, None)
                    }
                }
            })
            .collect();
        let package = ThemePackageV2 {
            schema_version: 2,
            tokens: Appearance::default(),
            pages: Pages {
                quick_panel: Some(PageLayouts {
                    portrait: Layout {
                        underlay: vec![decor(place(0, 0, 1000, 420), DecorationContent::Frame, 8)],
                        slots,
                        overlay: vec![decor(place(100, 470, 420, 114), DecorationContent::Line, 4)],
                        ..Layout::default()
                    },
                    landscape: None,
                }),
                ..Pages::default()
            },
        };
        let prepared =
            PreparedTheme::prepare(&package, screen, &styles, &mut text, |_| unreachable!())
                .unwrap();
        let page = prepared.page(Page::QuickPanel, screen).unwrap();
        let state = quick_panel::QuickPanelState::default();
        let build = |state, page: Option<&Rc<PreparedPage>>, text: &mut TextEngine| {
            let mut tree = Tree::new();
            tree.set_quick_panel_theme(page.map(|p| PageTheme {
                page: p.clone(),
                vars: Variables::default(),
            }));
            let root = tree.add(Node::plain().bg(102), []);
            tree.set_root(root);
            let panel = quick_panel::build_quick_panel(&mut tree, &styles, &state);
            tree.attach_overlay(panel);
            let canvas = render(&mut tree, text, screen);
            (tree, canvas)
        };
        let (native, native_pixels) = build(state, None, &mut text);
        let (themed, themed_pixels) = build(state, Some(&page), &mut text);
        assert_ne!(native_pixels, themed_pixels);
        assert_eq!(themed_pixels.get(20, 300), 255);
        assert_eq!(themed_pixels.get(20, 750), 102);
        let close = action_at(&native, 530, 48).unwrap();
        assert_eq!(close.0, CLOSE);
        assert_eq!(action_at(&themed, 530, 48), Some(close));
        assert_eq!(action_at(&themed, 590, 790).map(|v| v.0), Some(DISMISS));
        assert_eq!(action_at(&themed, 130, 390).map(|v| v.0), Some(REBOOT));
        for confirmation in [
            quick_panel::PowerConfirmation::Reboot,
            quick_panel::PowerConfirmation::Poweroff,
        ] {
            let state = quick_panel::QuickPanelState {
                confirmation: Some(confirmation),
                ..state
            };
            let (native, native_pixels) = build(state, None, &mut text);
            let (themed, themed_pixels) = build(state, Some(&page), &mut text);
            assert_eq!(native_pixels, themed_pixels);
            for x in [150, 460] {
                let old = action_at(&native, x, 120).unwrap();
                assert!(theme_v2::is_locked_quick_action(old.0));
                assert_eq!(action_at(&themed, x, 120), Some(old));
            }
        }
    }
}
