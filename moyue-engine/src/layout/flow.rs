use std::collections::{HashMap, VecDeque};

use inkread_engine::Result;
use unicode_segmentation::UnicodeSegmentation;

use super::graphics;
use super::text::{
    allow_break, boundary_space, break_eligible, Atom, Floating, TextContext, TextLayout,
};
use super::{
    background_picture, Area, ChapterLayout, Config, Content, Decoration, Generation, Page,
    Position, Resources, Run,
};
use crate::css::{Align, Break, Display, Float, Style, Styles};
use crate::dom::{Dom, Kind};

#[derive(Clone, Copy)]
struct Column {
    x: f32,
    w: f32,
    top: f32,
    bottom: f32,
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct Cursor {
    page: usize,
    y: f32,
}

#[derive(Clone)]
struct FloatBox {
    page: usize,
    area: Area,
    side: Float,
}

struct Flow<'a> {
    resources: &'a Resources<'a>,
    config: &'a Config,
    dom: &'a Dom,
    styles: &'a Styles,
    base: &'a str,
    generation: Generation<'a>,
    pages: Vec<Page>,
    cursor: Cursor,
    vertical: Option<(usize, f32)>,
    floats: Vec<FloatBox>,
    list_ordinals: HashMap<usize, i64>,
    page_break_pending: bool,
    measuring: bool,
    links: Vec<String>,
    text: TextLayout,
}

pub(super) fn paginate(
    resources: &Resources<'_>,
    config: &Config,
    dom: &Dom,
    styles: &Styles,
    base: &str,
    generation: Generation<'_>,
) -> Result<ChapterLayout> {
    let area = config.area();
    let mut flow = Flow {
        resources,
        config,
        dom,
        styles,
        base,
        generation,
        pages: vec![Page::default()],
        cursor: Cursor { page: 0, y: area.y },
        vertical: None,
        floats: Vec::new(),
        list_ordinals: list_ordinals(dom, styles),
        page_break_pending: false,
        measuring: false,
        links: Vec::new(),
        text: TextLayout::default(),
    };
    let column = Column {
        x: area.x,
        w: area.w,
        top: area.y,
        bottom: area.y + area.h,
    };
    if !dom.nodes.is_empty() {
        flow.block(dom.body, column, None)?;
    }

    let mut node_starts = vec![None; dom.nodes.len()];
    for run in flow.pages.iter().flat_map(|page| &page.runs) {
        let mut node = Some(run.position.node as usize);
        while let Some(index) = node {
            if node_starts[index].is_some_and(|position| position <= run.position) {
                break;
            }
            node_starts[index] = Some(run.position);
            node = dom.nodes[index].parent;
        }
    }
    let anchors = dom
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(node, element)| {
            let id = element.attr("id").or_else(|| element.attr("name"))?;
            Some((
                id.to_owned(),
                node_starts[node].unwrap_or(Position {
                    node: node as u32,
                    offset: 0,
                }),
            ))
        })
        .collect::<HashMap<_, _>>();
    Ok(ChapterLayout {
        pages: flow.pages,
        paths: dom.nodes.iter().map(|node| node.path.clone()).collect(),
        node_starts,
        node_lengths: dom.nodes.iter().map(super::text_length).collect(),
        anchors,
        fonts: flow.text.fonts,
        links: flow.links,
    })
}

impl Flow<'_> {
    fn keep_page(&mut self) -> &mut Page {
        if self.pages.len() <= self.cursor.page {
            self.pages.resize_with(self.cursor.page + 1, Page::default);
        }
        &mut self.pages[self.cursor.page]
    }

    fn next_page(&mut self, column: Column) {
        self.floats.clear();
        self.vertical = None;
        self.page_break_pending = false;
        self.cursor = Cursor {
            page: self.cursor.page + 1,
            y: column.top,
        };
        self.keep_page();
    }

    fn apply_page_break(&mut self, column: Column, forced: bool) {
        if forced || std::mem::take(&mut self.page_break_pending) {
            let page = self.keep_page();
            if !page.runs.is_empty() || !page.boxes.is_empty() {
                self.next_page(column);
            }
        }
        self.page_break_pending = false;
    }

    fn fit_line(&mut self, column: Column, height: f32) {
        self.apply_page_break(column, false);
        if self.cursor.y + height > column.bottom && self.cursor.y > column.top + 0.5 {
            self.next_page(column);
        }
    }

    fn link(&mut self, node: usize, inherited: Option<u32>) -> Option<u32> {
        let entry = &self.dom.nodes[node];
        let Some(href) = entry
            .attr("href")
            .filter(|_| entry.tag() == "a")
            .map(str::trim)
            .filter(|href| !href.is_empty())
        else {
            return inherited;
        };
        let index = self
            .links
            .iter()
            .position(|stored| stored == href)
            .unwrap_or_else(|| {
                self.links.push(href.to_owned());
                self.links.len() - 1
            });
        Some(index as u32)
    }

    fn block(&mut self, node: usize, parent: Column, link: Option<u32>) -> Result<()> {
        self.generation.check()?;
        if self.measuring && self.cursor.page > 0 {
            return Ok(());
        }
        let style = &self.styles.nodes[node];
        if style.display == Display::None {
            return Ok(());
        }
        self.apply_page_break(parent, style.break_before == Break::Page);
        if !self.measuring
            && (style.single || style.break_inside == Break::Avoid || style.display == Display::Row)
            && self.cursor.y > parent.top + 0.5
            && self.keep_page().anchor().is_some()
        {
            let (height, fits) = self.measure_block(node, parent, link, false)?;
            if fits {
                let fits_current = self.cursor.y + height <= parent.bottom
                    && (self.floats.is_empty() || self.measure_block(node, parent, link, true)?.1);
                if !fits_current {
                    self.next_page(parent);
                }
            }
        }
        self.block_contents(node, parent, link)?;
        self.page_break_pending |= style.break_after == Break::Page;
        Ok(())
    }

    fn measure_block(
        &mut self,
        node: usize,
        column: Column,
        link: Option<u32>,
        at_current: bool,
    ) -> Result<(f32, bool)> {
        let start = self.cursor;
        let pages = std::mem::replace(&mut self.pages, vec![Page::default()]);
        let floats = std::mem::take(&mut self.floats);
        let vertical = self.vertical.take();
        let page_break = std::mem::take(&mut self.page_break_pending);
        self.cursor = Cursor {
            page: 0,
            y: if at_current { start.y } else { column.top },
        };
        if at_current {
            self.floats.extend(
                floats
                    .iter()
                    .filter(|float| float.page == start.page)
                    .cloned()
                    .map(|mut float| {
                        float.page = 0;
                        float
                    }),
            );
        }
        let y = self.cursor.y;
        self.measuring = true;
        let result = self.block_contents(node, column, link);
        let height = self.cursor.y - y;
        let fits = self.cursor.page == 0 && self.cursor.y <= column.bottom;
        self.measuring = false;
        self.cursor = start;
        self.pages = pages;
        self.floats = floats;
        self.vertical = vertical;
        self.page_break_pending = page_break;
        result.map(|()| (height, fits))
    }

    fn block_contents(&mut self, node: usize, parent: Column, link: Option<u32>) -> Result<()> {
        let style = &self.styles.nodes[node];
        let (column, bounds) = self.block_column(style, parent);
        if let Some(height) = style
            .height
            .filter(|height| *height <= column.bottom - column.top)
        {
            self.fit_line(column, height + style.margin[0] + style.margin[2]);
        }
        let start_page = self.cursor.page;
        let start_box = self.pages[start_page].boxes.len();
        if node != self.dom.body {
            self.keep_page().fallback.get_or_insert(Position {
                node: node as u32,
                offset: 0,
            });
        }
        let start_y = if style.bleed[2] && self.cursor.y <= parent.top + 0.5 {
            column.top
        } else {
            self.cursor.y + style.margin[0]
        };
        self.cursor.y = start_y + style.border[0] + style.padding[0];
        let link = self.link(node, link);
        let run_start = self.keep_page().runs.len();
        if style.display == Display::Row {
            self.table_row(node, column, link)?;
        } else {
            self.children(node, column, link)?;
        }
        if let Some(marker) = self.list_marker(node) {
            let first = self.pages[start_page..=self.cursor.page]
                .iter()
                .enumerate()
                .find_map(|(page, layout)| {
                    layout
                        .runs
                        .iter()
                        .skip(if page == 0 { run_start } else { 0 })
                        .find(|run| matches!(run.content, Content::Text { .. }))
                        .map(|run| (start_page + page, run.area))
                });
            if let Some((page, first)) = first {
                self.paint_list_marker(marker, node, page, column.x, first.y);
            }
        }
        self.cursor.y += style.padding[2] + style.border[2];
        if let Some(height) = style.height {
            if self.cursor.page == start_page {
                self.cursor.y = self
                    .cursor
                    .y
                    .max(start_y + height.min(column.bottom - column.top));
            }
        }

        if style.background.is_some()
            || style.background_image.is_some()
            || style.box_shadow.is_some()
            || style.border.iter().any(|width| *width > 0.0)
        {
            for index in start_page..=self.cursor.page {
                let begin = if index == start_page {
                    start_y
                } else {
                    column.top
                };
                let end = if index == self.cursor.page {
                    self.cursor.y
                } else {
                    column.bottom
                };
                if end > begin {
                    let insert = if index == start_page { start_box } else { 0 };
                    let mut border = style.border;
                    if index != start_page {
                        border[0] = 0.0;
                    }
                    if index != self.cursor.page {
                        border[2] = 0.0;
                    }
                    let area = Area {
                        x: bounds.x,
                        y: begin,
                        w: bounds.w,
                        h: end - begin,
                    };
                    self.pages[index].boxes.insert(
                        insert,
                        Decoration {
                            area,
                            background: style.background,
                            picture: background_picture(self.resources, style, area, false),
                            border,
                            border_gray: style.border_gray,
                            radius: style.radius,
                            shadow: style.box_shadow,
                        },
                    );
                }
            }
        }
        self.cursor.y = self.cursor.y.max(column.top) + style.margin[2];
        Ok(())
    }

    fn list_marker(&self, node: usize) -> Option<String> {
        let entry = &self.dom.nodes[node];
        if entry.tag() != "li" {
            return None;
        }
        let parent = &self.dom.nodes[entry.parent?];
        match parent.tag() {
            "ul" => Some("•".to_owned()),
            "ol" => self
                .list_ordinals
                .get(&node)
                .map(|ordinal| format!("{ordinal}.")),
            _ => None,
        }
    }

    fn paint_list_marker(&mut self, marker: String, node: usize, page: usize, edge: f32, y: f32) {
        let style = &self.styles.nodes[node];
        let ctx = TextContext {
            resources: self.resources,
            settings: &self.config.settings,
            faces: &self.styles.faces,
            initial: None,
        };
        let mut atoms = Vec::new();
        self.text
            .append(&ctx, &marker, style, node as u32, None, &mut atoms);
        let width: f32 = atoms.iter().map(|atom| atom.run.area.w).sum();
        let mut x = (edge - width - style.size * 0.28).max(0.0);
        for mut atom in atoms {
            atom.run.area.x = x;
            atom.run.area.y = y;
            atom.run.length = 0;
            x += atom.run.area.w;
            self.pages[page].runs.push(atom.run);
        }
    }

    fn block_column(&self, style: &Style, mut column: Column) -> (Column, Area) {
        let mut end = column.x + column.w;
        if style.bleed[0] {
            column.x = 0.0;
        }
        if style.bleed[1] {
            end = self.config.size.0 as f32;
        }
        if style.bleed[2] {
            column.top = 0.0;
        }
        let mut x = column.x + style.margin[3];
        let limit = (end - style.margin[1] - x).max(1.0);
        let extras = style.padding[1] + style.padding[3] + style.border[1] + style.border[3];
        let w = style
            .width
            .map_or(limit, |content| (content + extras).clamp(1.0, limit));
        if style.auto_margin[0] {
            x += (limit - w) / if style.auto_margin[1] { 2.0 } else { 1.0 };
        }
        column.x = x + style.padding[3] + style.border[3];
        column.w = (w - extras).max(1.0);
        (
            column,
            Area {
                x,
                w,
                ..Area::default()
            },
        )
    }

    fn children(&mut self, node: usize, column: Column, href: Option<u32>) -> Result<()> {
        let children = &self.dom.nodes[node].children;
        let mut atoms = Vec::new();
        let style = &self.styles.nodes[node];
        let fallback_initial = (style.initial_letter > 1.0 && !style.vertical).then(|| {
            let mut initial = style.clone();
            initial.size = (initial.size * initial.initial_letter).clamp(1.0, 512.0);
            initial.line_height = initial.size;
            initial.margin = [0.0; 4];
            initial.padding = [0.0; 4];
            initial.border = [0.0; 4];
            initial.float = Float::Left;
            initial
        });
        let initial = style.first_letter.as_deref().or(fallback_initial.as_ref());
        let mut first_group = true;
        let visible = children
            .iter()
            .copied()
            .filter(|&child| self.styles.nodes[child].display != Display::None);
        let mut siblings = visible.peekable();
        while let Some(child) = siblings.next() {
            let child_style = &self.styles.nodes[child];
            let element = &self.dom.nodes[child];
            let block_picture = child_style.single
                || child_style.float != Float::None
                || child_style.display == Display::Block
                || element.tag() == "math" && element.attr("display") == Some("block");
            if let Some(image) = block_picture
                .then(|| self.picture(child, column, href))
                .flatten()
            {
                self.lines(&mut atoms, style, column, initial)?;
                first_group = false;
                self.apply_page_break(column, child_style.break_before == Break::Page);
                self.block_image(image, child_style, column);
                self.page_break_pending |= child_style.break_after == Break::Page;
            } else if matches!(
                child_style.display,
                Display::Block | Display::Table | Display::Row | Display::Cell
            ) {
                self.lines(&mut atoms, style, column, initial)?;
                first_group = false;
                if child_style.vertical != style.vertical {
                    self.vertical = None;
                }
                if child_style.float == Float::None || child_style.vertical {
                    if !self.measuring && self.cursor.y > column.top + 0.5 {
                        let candidate = siblings.clone().find(|&next| {
                            self.dom.nodes[next]
                                .text()
                                .is_none_or(|text| !text.trim().is_empty())
                        });
                        if let Some(next) = candidate {
                            self.keep_adjacent_blocks(child, next, column, href)?;
                        }
                    }
                    self.block(child, column, href)?;
                } else {
                    self.float_block(child, column, href)?;
                }
            } else {
                self.inline(
                    child,
                    column,
                    href,
                    &mut atoms,
                    initial.filter(|_| first_group),
                );
            }
        }
        self.lines(&mut atoms, style, column, initial)
    }

    fn keep_adjacent_blocks(
        &mut self,
        first: usize,
        second: usize,
        column: Column,
        href: Option<u32>,
    ) -> Result<()> {
        let a = &self.styles.nodes[first];
        let b = &self.styles.nodes[second];
        if b.display == Display::Inline
            || b.float != Float::None
            || a.break_after == Break::Page
            || b.break_before == Break::Page
            || a.break_after != Break::Avoid && b.break_before != Break::Avoid
        {
            return Ok(());
        }
        let (one, first_fits) = self.measure_block(first, column, href, false)?;
        let (two, second_fits) = self.measure_block(second, column, href, false)?;
        let combined = one + two;
        if first_fits
            && second_fits
            && combined <= column.bottom - column.top
            && self.cursor.y + combined > column.bottom
        {
            self.next_page(column);
        }
        Ok(())
    }

    fn float_block(&mut self, node: usize, column: Column, href: Option<u32>) -> Result<()> {
        let style = &self.styles.nodes[node];
        let start = self.cursor;
        let w = style.width.unwrap_or(column.w * 0.45).clamp(1.0, column.w);
        let x = if style.float == Float::Right {
            column.x + column.w - w
        } else {
            column.x
        };
        let float_count = self.floats.len();
        self.block(node, Column { x, w, ..column }, href)?;
        if self.cursor.page == start.page {
            self.floats.truncate(float_count);
            self.floats.push(FloatBox {
                page: start.page,
                side: style.float,
                area: Area {
                    x,
                    y: start.y,
                    w,
                    h: (self.cursor.y - start.y).max(0.0),
                },
            });
            self.cursor = start;
        }
        Ok(())
    }

    fn table_row(&mut self, node: usize, column: Column, href: Option<u32>) -> Result<()> {
        let cells: Vec<_> = self.dom.nodes[node]
            .children
            .iter()
            .copied()
            .filter(|cell| self.styles.nodes[*cell].display == Display::Cell)
            .collect();
        if cells.is_empty() {
            return self.children(node, column, href);
        }
        let start = self.cursor;
        let w = column.w / cells.len() as f32;
        let mut end = start;
        for (index, cell) in cells.into_iter().enumerate() {
            self.cursor = start;
            self.block(
                cell,
                Column {
                    x: column.x + index as f32 * w,
                    w,
                    ..column
                },
                href,
            )?;
            if self.cursor > end {
                end = self.cursor;
            }
        }
        self.cursor = end;
        Ok(())
    }

    fn inline(
        &mut self,
        node: usize,
        column: Column,
        href: Option<u32>,
        atoms: &mut Vec<Atom>,
        initial: Option<&Style>,
    ) {
        let style = &self.styles.nodes[node];
        if style.display == Display::None {
            return;
        }
        match &self.dom.nodes[node].kind {
            Kind::Text(value) => {
                let converted = self.config.script.convert(value);
                let ctx = TextContext {
                    resources: self.resources,
                    settings: &self.config.settings,
                    faces: &self.styles.faces,
                    initial,
                };
                self.text
                    .append(&ctx, &converted, style, node as u32, href, atoms);
            }
            Kind::Element { tag, .. } => {
                let link = self.link(node, href).or(href);
                let start = atoms.len();
                if tag == "br" {
                    let ctx = TextContext {
                        resources: self.resources,
                        settings: &self.config.settings,
                        faces: &self.styles.faces,
                        initial: None,
                    };
                    let mut preserve = style.clone();
                    preserve.preserve_space = true;
                    self.text
                        .append(&ctx, "\n", &preserve, node as u32, link, atoms);
                } else if let Some(image) = self.picture(node, column, link) {
                    atoms.push(image);
                } else if tag == "ruby" && !style.vertical {
                    self.ruby(node, column, link, atoms, initial);
                } else if !matches!(tag.as_str(), "rp" | "rt") {
                    for &child in &self.dom.nodes[node].children {
                        self.inline(child, column, link, atoms, initial);
                    }
                }
                let parent_size = self.dom.nodes[node]
                    .parent
                    .map_or(style.size, |parent| self.styles.nodes[parent].size);
                let explicit_cap = ["dropcap", "duokan-dropcap"]
                    .iter()
                    .any(|class| self.dom.nodes[node].has_class_ignore_ascii_case(class));
                let oversized_initial = start == 0
                    && atoms.len() == 1
                    && atoms[0].value().graphemes(true).count() == 1
                    && style.size >= parent_size * 2.0;
                if !style.vertical
                    && (style.float != Float::None
                        || explicit_cap && style.size > parent_size
                        || oversized_initial && tag == "span")
                {
                    for atom in &mut atoms[start..] {
                        atom.floating = Some(Floating::Element(node));
                    }
                }
                let element = &self.dom.nodes[node];
                if !style.vertical && tag == "sup" {
                    for atom in &mut atoms[start..] {
                        atom.raise = atom.raise.max(style.size * 0.25);
                    }
                }
                let is_note = element
                    .attr("epub:type")
                    .or_else(|| element.attr("type"))
                    .is_some_and(|v| v.split_ascii_whitespace().any(|name| name == "noteref"))
                    || element.attr("role") == Some("doc-noteref")
                    || element.attr("class").is_some_and(|v| {
                        v.split_ascii_whitespace().any(|c| {
                            matches!(
                                c,
                                "noteref"
                                    | "note-ref"
                                    | "footnote"
                                    | "fn"
                                    | "fnref"
                                    | "zhushi"
                                    | "duokan-footnote"
                                    | "duokan-footnote-link"
                                    | "duokan-footnote-img"
                            )
                        })
                    });
                if is_note {
                    let mut start = start;
                    while start > 0 && atoms[start - 1].space() {
                        start -= 1;
                    }
                    for atom in &mut atoms[start..] {
                        atom.glue_left = true;
                        if matches!(atom.run.content, Content::Image(_)) {
                            atom.raise = style.size * 0.28;
                        }
                    }
                }
            }
        }
    }

    fn ruby(
        &mut self,
        node: usize,
        column: Column,
        href: Option<u32>,
        atoms: &mut Vec<Atom>,
        initial: Option<&Style>,
    ) {
        let mut base = atoms.len();
        for &child in &self.dom.nodes[node].children {
            if self.dom.nodes[child].tag() != "rt" {
                self.inline(child, column, href, atoms, initial);
                continue;
            }
            let annotation = atoms.len();
            if base == annotation || self.styles.nodes[child].display == Display::None {
                continue;
            }
            for &part in &self.dom.nodes[child].children {
                self.inline(part, column, href, atoms, None);
            }
            let base_width: f32 = atoms[base..annotation]
                .iter()
                .map(|atom| atom.run.area.w)
                .sum();
            let annotation_width: f32 =
                atoms[annotation..].iter().map(|atom| atom.run.area.w).sum();
            let extra = (annotation_width - base_width).max(0.0);
            atoms[annotation - 1].extra_width += extra;
            let mut offset = (base_width - annotation_width).max(0.0) * 0.5 - base_width - extra;
            for atom in &mut atoms[annotation..] {
                atom.ruby_offset = Some(offset);
                offset += atom.run.area.w;
            }
            for atom in &mut atoms[base + 1..] {
                atom.glue_left = true;
            }
            base = atoms.len();
        }
    }

    fn picture(&mut self, node: usize, column: Column, href: Option<u32>) -> Option<Atom> {
        if let Some(image) = self.image(node, column, href) {
            return Some(image);
        }
        let style = &self.styles.nodes[node];
        let ctx = TextContext {
            resources: self.resources,
            settings: &self.config.settings,
            faces: &self.styles.faces,
            initial: None,
        };
        let graphic = match self.dom.nodes[node].tag() {
            "svg" => graphics::svg(self.dom, node, &ctx, &mut self.text, style),
            "math" => graphics::math(self.dom, self.styles, node, &ctx, &mut self.text),
            _ => None,
        }?;
        let width = style.max_width.unwrap_or(column.w).min(column.w);
        let height = column.bottom - column.top;
        let height = style.max_height.unwrap_or(height).min(height);
        let scale = (width / graphic.width)
            .min(height / graphic.height)
            .clamp(0.0, 1.0);
        Some(Atom {
            run: Run {
                area: Area {
                    w: graphic.width * scale,
                    h: graphic.height * scale,
                    ..Area::default()
                },
                position: Position {
                    node: node as u32,
                    offset: 0,
                },
                length: 0,
                href,
                content: Content::Text {
                    value: String::new(),
                    face: None,
                    glyphs: Vec::new(),
                    size: style.size,
                    gray: style.color,
                    shadow: None,
                    weight: style.weight,
                    italic: false,
                    vertical: style.vertical,
                },
            },
            glue_left: false,
            ruby_offset: None,
            extra_width: 0.0,
            raise: 0.0,
            floating: None,
            graphic: Some(Box::new(graphic)),
        })
    }

    fn image(&self, node: usize, column: Column, href: Option<u32>) -> Option<Atom> {
        let element = &self.dom.nodes[node];
        let mut key = super::image_key(element, self.base);
        let mut attributes = element;
        if element.tag() == "svg" {
            let inner = element
                .children
                .iter()
                .copied()
                .find(|child| self.dom.nodes[*child].tag() == "image")?;
            attributes = &self.dom.nodes[inner];
            key = super::image_key(attributes, self.base);
        }
        let key = key?;
        let intrinsic = self
            .resources
            .images
            .dimensions(self.resources.book, &key)
            .unwrap_or((1, 1));
        let style = &self.styles.nodes[node];
        let numeric = |value: &str| value.trim_end_matches("px").parse::<f32>().ok();
        let [view_w, view_h] = element
            .attr("viewBox")
            .or_else(|| element.attr("viewbox"))
            .and_then(|value| {
                let mut values = value
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter(|part| !part.is_empty())
                    .skip(2);
                Some([numeric(values.next()?)?, numeric(values.next()?)?])
            })
            .unwrap_or([intrinsic.0 as f32, intrinsic.1 as f32]);
        let read = |attr| {
            element
                .attr(attr)
                .or_else(|| attributes.attr(attr))
                .and_then(numeric)
        };
        let width = style.width.or_else(|| read("width"));
        let height = style.height.or_else(|| read("height"));
        let ratio = (intrinsic.0.max(1) as f32) / (intrinsic.1.max(1) as f32);
        let w = width.or(height.map(|h| h * ratio)).unwrap_or(view_w);
        let h = height.or(width.map(|w| w / ratio)).unwrap_or(view_h);
        let figure = style.single
            || element
                .parent
                .is_some_and(|parent| self.dom.nodes[parent].tag() == "figure");
        let (w, h) = if figure {
            // Treat authored figure dimensions as bounds for the source image.
            let width = w.min(h * ratio);
            (width, width / ratio)
        } else {
            (w, h)
        };
        let available = column.w
            + if style.bleed[0] { column.x } else { 0.0 }
            + if style.bleed[1] {
                self.config.size.0 as f32 - column.x - column.w
            } else {
                0.0
            };
        let width_limit = style.max_width.map_or(available, |max| max.min(available));
        let height_limit = style.max_height.map_or(column.bottom - column.top, |max| {
            max.min(column.bottom - column.top)
        });
        let scale = (width_limit / w.max(1.0))
            .min(height_limit / h.max(1.0))
            .clamp(0.0, 1.0);
        Some(Atom {
            run: Run {
                area: Area {
                    w: (w * scale).max(1.0),
                    h: (h * scale).max(1.0),
                    ..Area::default()
                },
                position: Position {
                    node: node as u32,
                    offset: 0,
                },
                length: 0,
                href,
                content: Content::Image(key),
            },
            glue_left: false,
            ruby_offset: None,
            extra_width: 0.0,
            raise: 0.0,
            floating: None,
            graphic: None,
        })
    }

    fn block_image(&mut self, mut atom: Atom, style: &Style, column: Column) {
        if style.bleed[2] && self.cursor.y <= column.top + 0.5 {
            self.cursor.y = 0.0;
        }
        let height = atom.run.area.h + style.margin[0] + style.margin[2];
        self.fit_line(column, height);
        let left = if style.bleed[0] { 0.0 } else { column.x };
        let right = if style.bleed[1] {
            self.config.size.0 as f32
        } else {
            column.x + column.w
        };
        atom.run.area.x = if style.float == Float::Right || (style.bleed[1] && !style.bleed[0]) {
            right - atom.run.area.w
        } else if style.float == Float::Left || style.bleed[0] {
            left
        } else {
            left + (right - left - atom.run.area.w) / 2.0
        };
        atom.run.area.y = self.cursor.y + style.margin[0];
        if style.float == Float::None || style.single {
            self.cursor.y += height;
        } else {
            self.floats.push(FloatBox {
                page: self.cursor.page,
                area: atom.run.area,
                side: style.float,
            });
        }
        self.paint_atom(atom);
    }

    fn paint_atom(&mut self, mut atom: Atom) {
        if let Some(mut graphic) = atom.graphic.take() {
            let area = atom.run.area;
            let page = self.keep_page();
            page.fallback.get_or_insert(atom.run.position);
            graphic.place(area.x, area.y, area.w / graphic.width);
            page.boxes.append(&mut graphic.boxes);
            for mut run in graphic.runs {
                run.href = atom.run.href;
                self.paint(run);
            }
        } else {
            self.paint(atom.run);
        }
    }

    fn paint(&mut self, run: Run) {
        let page = self.keep_page();
        if page.start.is_none_or(|position| run.position < position) {
            page.start = Some(run.position);
        }
        page.runs.push(run);
    }

    fn lines(
        &mut self,
        atoms: &mut Vec<Atom>,
        style: &Style,
        column: Column,
        initial: Option<&Style>,
    ) -> Result<()> {
        if atoms.is_empty() {
            return Ok(());
        }
        if style.vertical {
            return self.vertical_lines(atoms, style, column);
        }
        let fine = self.config.settings.fine_typesetting;
        let mut first_line = true;
        let mut pending = VecDeque::from(std::mem::take(atoms));
        let mut line = Vec::new();
        while pending.front().is_some() || !line.is_empty() {
            self.generation.check()?;
            if self.measuring && self.cursor.page > 0 {
                break;
            }
            if line.is_empty() && !style.preserve_space {
                while pending
                    .front()
                    .is_some_and(|atom| atom.space() && !atom.value().contains(['\n', '\r']))
                {
                    pending.pop_front();
                }
                // Collapsed whitespace after a full-height image has no line box.
                if pending.front().is_none() {
                    break;
                }
            }
            self.fit_line(column, style.line_height);
            if line.is_empty() {
                while let Some(key) = pending.front().and_then(|atom| atom.floating) {
                    let floating = match key {
                        Floating::Initial => initial.unwrap_or(style),
                        Floating::Element(node) => &self.styles.nodes[node],
                    };
                    let mut group = Vec::new();
                    while pending
                        .front()
                        .is_some_and(|atom| atom.floating == Some(key))
                    {
                        group.extend(pending.pop_front());
                    }
                    let required = upcoming_line_height(&pending, style, column.w);
                    self.place_inline_float(group, floating, style, column, required);
                }
                if pending.front().is_none() {
                    break;
                }
            }
            let (mut x, right, float_bottom) = self.line_bounds(column, style.line_height);
            let indent = if first_line { style.indent } else { 0.0 };
            let left_excluded = x > column.x;
            let first = line.first().or_else(|| pending.front());
            let overhang = if left_excluded {
                first
                    .and_then(|atom: &Atom| self.text.ink_bounds(&atom.run, self.resources))
                    .map_or(0.0, |bounds| (-bounds[0]).max(0.0))
            } else {
                0.0
            };
            x = (x
                + overhang
                + if left_excluded {
                    indent.max(0.0)
                } else {
                    indent
                })
            .min(right - 1.0);
            let width = (right - x).max(1.0);
            if let Some(bottom) = float_bottom {
                if right - x < style.size
                    || first.is_some_and(|atom: &Atom| atom.run.area.w > width)
                {
                    self.cursor.y = bottom.max(self.cursor.y + 1.0);
                    continue;
                }
            }
            let mut total = 0.0;
            let mut split = 0;
            let mut overflow = false;
            let mut hard_break = None;
            for (index, atom) in line.iter().enumerate() {
                total += line_width(index.checked_sub(1).map(|i| &line[i]), atom, fine);
            }
            while let Some(next) = pending.front() {
                if next.floating.is_some() {
                    break;
                }
                if next.value().contains(['\n', '\r']) {
                    hard_break = pending.pop_front();
                    break;
                }
                let prev = line.last();
                let can_break = prev.is_some_and(|prev| allow_break(prev, next, fine));
                let advance = line_width(prev, next, fine);
                if can_break {
                    split = line.len();
                }
                if total + advance > width && !line.is_empty() && split != 0 {
                    overflow = true;
                    break;
                }
                if let Some(atom) = pending.pop_front() {
                    line.push(atom);
                }
                total += advance;
            }
            let count = if overflow { split } else { line.len() };
            let (height, ruby_height) = line_height(&line[..count], style);
            if self.cursor.y + height + ruby_height > column.bottom
                && self.cursor.y > column.top + 0.5
            {
                if let Some(atom) = hard_break.take() {
                    pending.push_front(atom);
                }
                for atom in line.drain(..).rev() {
                    pending.push_front(atom);
                }
                self.next_page(column);
                continue;
            }
            if overflow {
                let rest = line.split_off(split);
                self.paint_line(
                    std::mem::take(&mut line),
                    style,
                    Column {
                        x,
                        w: width,
                        ..column
                    },
                    false,
                );
                line = rest;
            } else {
                self.paint_line(
                    std::mem::take(&mut line),
                    style,
                    Column {
                        x,
                        w: width,
                        ..column
                    },
                    true,
                );
                if let Some(atom) = hard_break {
                    self.keep_page().fallback.get_or_insert(atom.run.position);
                }
            }
            first_line = false;
        }
        Ok(())
    }

    fn line_bounds(&self, column: Column, height: f32) -> (f32, f32, Option<f32>) {
        let (mut x, mut right) = (column.x, column.x + column.w);
        let mut bottom: Option<f32> = None;
        for float in &self.floats {
            let area = float.area;
            if float.page != self.cursor.page
                || self.cursor.y >= area.y + area.h
                || self.cursor.y + height <= area.y
                || area.x >= column.x + column.w
                || area.x + area.w <= column.x
            {
                continue;
            }
            if float.side == Float::Left {
                x = x.max(area.x + area.w);
            } else {
                right = right.min(area.x);
            }
            bottom = Some(bottom.map_or(area.y + area.h, |y| y.min(area.y + area.h)));
        }
        (x, right, bottom)
    }

    fn place_inline_float(
        &mut self,
        mut atoms: Vec<Atom>,
        style: &Style,
        paragraph: &Style,
        column: Column,
        required_line_height: f32,
    ) {
        while atoms.last().is_some_and(Atom::space) {
            atoms.pop();
        }
        if atoms.is_empty() {
            return;
        }
        let side = if style.float == Float::Right {
            Float::Right
        } else {
            Float::Left
        };
        let [top, right, bottom, left] = std::array::from_fn(|i| {
            (style.margin[i] + style.padding[i] + style.border[i]).max(0.0)
        });
        let clearance = 2.0;
        let content_limit = (column.w - left - right - clearance).max(1.0);
        let preferred = style
            .width
            .unwrap_or(content_limit)
            .min(content_limit)
            .max(1.0);
        let mut offsets = Vec::with_capacity(atoms.len());
        let mut advance: f32 = 0.0;
        let mut row_top: f32 = 0.0;
        let mut row_height = style.line_height;
        let mut min_x: f32 = 0.0;
        let mut min_y: f32 = 0.0;
        let mut max_x: f32 = 0.0;
        let mut max_y = style.line_height;
        for atom in &atoms {
            if advance > 0.0 && advance + atom.run.area.w > preferred && !atom.space() {
                row_top += row_height;
                row_height = style.line_height;
                advance = 0.0;
            }
            let y = row_top + (style.line_height - atom.run.area.h).max(0.0) * 0.45;
            offsets.push((advance, y));
            if let Some([left, top, right, bottom]) =
                self.text.ink_bounds(&atom.run, self.resources)
            {
                min_x = min_x.min(advance + left);
                min_y = min_y.min(y + top);
                max_x = max_x.max(advance + right);
                max_y = max_y.max(y + bottom);
            }
            if let Content::Text {
                shadow: Some(shadow),
                ..
            } = &atom.run.content
            {
                min_x = min_x.min(advance + shadow.x - shadow.blur * 0.25);
                max_x = max_x.max(advance + atom.run.area.w + shadow.x + shadow.blur * 0.25);
                min_y = min_y.min(y + shadow.y - shadow.blur * 0.25);
                max_y = max_y.max(y + atom.run.area.h + shadow.y + shadow.blur * 0.25);
            }
            advance += atom.run.area.w;
            row_height = row_height.max(atom.run.area.h);
            max_x = max_x.max(advance);
            max_y = max_y.max(row_top + row_height);
        }
        let content_width = (max_x - min_x).max(1.0);
        let content_height = (max_y - min_y).max(1.0);
        let scale = ((column.bottom - column.top - top - bottom) / content_height)
            .min((column.w - left - right - clearance) / content_width)
            .clamp(0.01, 1.0);
        let height = content_height * scale + top + bottom;
        let width = (content_width * scale + left + right + clearance).min(column.w);
        loop {
            self.fit_line(
                column,
                height.max(paragraph.line_height).max(required_line_height),
            );
            let (start, end, bottom) = self.line_bounds(column, height);
            if end - start >= width - 0.01 || bottom.is_none() {
                let edge = if side == Float::Right {
                    end - width
                } else {
                    start
                };
                let x = edge + left - min_x * scale
                    + if side == Float::Right { clearance } else { 0.0 };
                self.floats.push(FloatBox {
                    page: self.cursor.page,
                    side,
                    area: Area {
                        x: edge,
                        y: self.cursor.y,
                        w: width,
                        h: height,
                    },
                });
                for (mut atom, (dx, dy)) in atoms.into_iter().zip(offsets) {
                    atom.run.area.x = x + dx * scale;
                    atom.run.area.y = self.cursor.y + top + (dy - min_y) * scale;
                    atom.run.area.w *= scale;
                    atom.run.area.h *= scale;
                    if let Content::Text { size, shadow, .. } = &mut atom.run.content {
                        *size *= scale;
                        if let Some(shadow) = shadow {
                            shadow.scale(scale);
                        }
                    }
                    self.paint_atom(atom);
                }
                return;
            }
            if let Some(bottom) = bottom {
                self.cursor.y = bottom;
            }
        }
    }

    fn paint_line(&mut self, mut line: Vec<Atom>, style: &Style, column: Column, last: bool) {
        if !style.preserve_space {
            while line.last().is_some_and(Atom::space) {
                line.pop();
            }
        }
        let fine = self.config.settings.fine_typesetting;
        let (height, ruby_height) = line_height(&line, style);
        let mut width = 0.0;
        for (index, atom) in line.iter().enumerate() {
            width += line_width(index.checked_sub(1).map(|i| &line[i]), atom, fine);
        }
        let free = (column.w - width).max(0.0);
        let mut x = column.x
            + match style.align {
                Align::Center => free / 2.0,
                Align::Right => free,
                Align::Left | Align::Justify => 0.0,
            };
        let slots = line.iter().skip(1).filter(|atom| !atom.glue_left).count();
        let gap = if style.align == Align::Justify && !last && slots > 0 {
            free / slots as f32
        } else {
            0.0
        };
        let y = self.cursor.y;
        let start_x = x;
        let mut previous: Option<Atom> = None;
        let mut has_text = false;
        for mut atom in line {
            if let Some(offset) = atom.ruby_offset {
                atom.run.area.x = x + offset;
                atom.run.area.y = y + ruby_height - atom.run.area.h;
                self.paint(atom.run);
                continue;
            }
            if previous.is_some() && !atom.glue_left {
                x += gap;
            }
            let advance = line_width(previous.as_ref(), &atom, fine);
            x += advance - atom.run.area.w - atom.extra_width;
            atom.run.area.x = x;
            atom.run.area.y = y
                + ruby_height
                + ((height - atom.run.area.h).max(0.0) * 0.45 - atom.raise).max(0.0);
            x += atom.run.area.w + atom.extra_width;
            if let Some(prev) = previous.replace(atom) {
                if !prev.space() {
                    has_text |= matches!(prev.run.content, Content::Text { .. });
                    self.paint_atom(prev);
                }
            }
        }
        if let Some(prev) = previous.filter(|atom| !atom.space()) {
            has_text |= matches!(prev.run.content, Content::Text { .. });
            self.paint_atom(prev);
        }
        if has_text {
            self.keep_page().lines.push(Area {
                x: start_x,
                y: y + height + ruby_height - 1.0,
                w: (x - start_x).max(0.0),
                h: 1.0,
            });
        }
        self.cursor.y += height + ruby_height;
    }

    fn vertical_lines(
        &mut self,
        atoms: &mut Vec<Atom>,
        style: &Style,
        column: Column,
    ) -> Result<()> {
        let step = style.line_height.max(style.size).max(1.0);
        let column_width = step.min(column.w);
        for atom in atoms.iter_mut() {
            if matches!(atom.run.content, Content::Image(_)) && atom.run.area.w > column_width {
                atom.run.area.h *= column_width / atom.run.area.w;
                atom.run.area.w = column_width;
            }
        }
        let right = column.x + (column.w - step).max(0.0);
        let (mut page, mut x) = self.vertical.unwrap_or((self.cursor.page, right));
        let mut top = self.cursor.y.max(column.top);
        let mut pending = std::mem::take(atoms).into_iter().peekable();
        let mut line = Vec::new();
        while pending.peek().is_some() || !line.is_empty() {
            self.generation.check()?;
            if x < column.x {
                page += 1;
                x = right;
                top = column.top;
            }
            let height = (column.bottom - top).max(1.0);
            let mut advance = 0.0;
            let mut visible = None;
            for (index, atom) in line.iter().enumerate() {
                advance += vertical_advance(atom, style);
                if !atom.space() {
                    visible = Some(index);
                }
            }
            let mut split = 0;
            let mut emergency = 0;
            let mut hard_break = None;
            while let Some(next) = pending.peek() {
                self.generation.check()?;
                if next.value().contains(['\n', '\r']) {
                    hard_break = pending.next().map(|atom| atom.run.position);
                    break;
                }
                if !next.space() {
                    if let Some(index) = visible {
                        let prev: &Atom = &line[index];
                        if break_eligible(prev, next, true) {
                            if advance <= height {
                                emergency = line.len();
                                if allow_break(prev, next, true) || index + 1 < line.len() {
                                    split = line.len();
                                }
                            } else if split == 0 && emergency == 0 {
                                // An inseparable group taller than the viewport stays together.
                                emergency = line.len();
                            }
                        }
                    }
                    if advance + vertical_advance(next, style) > height && split.max(emergency) > 0
                    {
                        break;
                    }
                    visible = Some(line.len());
                } else if visible.is_none() {
                    pending.next();
                    continue;
                }
                advance += vertical_advance(next, style);
                line.push(pending.next().expect("pending vertical atom"));
            }
            let rest = if pending.peek().is_some() && hard_break.is_none() {
                let boundary = if split > 0 { split } else { emergency };
                line.split_off(boundary)
            } else {
                Vec::new()
            };
            self.cursor.page = page;
            self.paint_vertical_column(line, style, x, top, column_width, height);
            if let Some(position) = hard_break {
                self.keep_page().fallback.get_or_insert(position);
            }
            line = rest;
            x -= step;
            top = column.top;
        }
        self.vertical = Some((page, x));
        self.cursor.y = column.top;
        Ok(())
    }

    fn paint_vertical_column(
        &mut self,
        line: Vec<Atom>,
        style: &Style,
        x: f32,
        mut y: f32,
        step: f32,
        height: f32,
    ) {
        let occupied: f32 = line.iter().map(|atom| vertical_advance(atom, style)).sum();
        let scale = (height / occupied).min(1.0);
        for mut atom in line.into_iter().filter(|atom| !atom.space()) {
            let advance = vertical_advance(&atom, style) * scale;
            atom.run.area.x = x;
            atom.run.area.y = y;
            if let Content::Text { size, .. } = &mut atom.run.content {
                *size *= scale;
                atom.run.area.w = step;
                atom.run.area.h = advance;
                let page = self.keep_page();
                page.vertical = true;
                let guide_x = x + step - 1.0;
                if let Some(guide) = page.lines.last_mut().filter(|line| line.x == guide_x) {
                    guide.h = y + advance - guide.y;
                } else {
                    page.lines.push(Area {
                        x: guide_x,
                        y,
                        w: 1.0,
                        h: advance,
                    });
                }
            } else {
                atom.run.area.h *= scale;
            }
            y += advance;
            self.paint_atom(atom);
        }
    }
}

fn list_ordinals(dom: &Dom, styles: &Styles) -> HashMap<usize, i64> {
    let mut ordinals = HashMap::new();
    for list in dom.nodes.iter().filter(|node| node.tag() == "ol") {
        let reversed = list.attr("reversed").is_some();
        let items = list.children.iter().copied().filter(|&index| {
            dom.nodes[index].tag() == "li" && styles.nodes[index].display != Display::None
        });
        let mut ordinal = list
            .attr("start")
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| {
                if reversed {
                    items.clone().count() as i64
                } else {
                    1
                }
            });
        for item in items {
            if let Some(value) = dom.nodes[item]
                .attr("value")
                .and_then(|value| value.parse().ok())
            {
                ordinal = value;
            }
            ordinals.insert(item, ordinal);
            ordinal = ordinal.saturating_add(if reversed { -1 } else { 1 });
        }
    }
    ordinals
}

fn upcoming_line_height(pending: &VecDeque<Atom>, style: &Style, width: f32) -> f32 {
    let mut used = 0.0;
    let mut main = style.line_height.max(1.0);
    let mut ruby: f32 = 0.0;
    for atom in pending {
        if atom.floating.is_some() || atom.value().contains(['\r', '\n']) {
            break;
        }
        if atom.ruby_offset.is_some() {
            ruby = ruby.max(atom.run.area.h);
        } else {
            if used > 0.0 && !atom.glue_left && used + atom.run.area.w > width {
                break;
            }
            used += atom.run.area.w + atom.extra_width;
            main = main.max(atom.run.area.h);
        }
    }
    main + ruby
}

fn line_height(line: &[Atom], style: &Style) -> (f32, f32) {
    let height = line
        .iter()
        .filter(|atom| atom.ruby_offset.is_none())
        .map(|atom| atom.run.area.h)
        .fold(style.line_height.max(1.0), f32::max);
    let ruby = line
        .iter()
        .filter(|atom| atom.ruby_offset.is_some())
        .map(|atom| atom.run.area.h)
        .fold(0.0, f32::max);
    (height, ruby)
}

fn vertical_advance(atom: &Atom, style: &Style) -> f32 {
    if atom.space() {
        0.0
    } else if atom.graphic.is_some() || matches!(atom.run.content, Content::Image(_)) {
        atom.run.area.h.max(1.0)
    } else {
        let base = atom.run.area.w.max(style.size * 0.5);
        (base + style.letter_spacing).max(style.size * 0.25)
    }
}

fn line_width(previous: Option<&Atom>, next: &Atom, fine: bool) -> f32 {
    if next.ruby_offset.is_some() {
        return 0.0;
    }
    next.run.area.w
        + next.extra_width
        + if fine
            && !next.glue_left
            && previous.is_some_and(|previous| boundary_space(previous, next))
        {
            next.run.area.h * 0.14
        } else {
            0.0
        }
}
