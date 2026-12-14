mod flow;
mod graphics;
mod text;
pub(crate) use text::cjk;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use inkread_engine::{Error, LayoutSettings, Result};
use serde::{Deserialize, Serialize};

use crate::dom::Dom;
use crate::fonts::{BookFonts, FontSource};
use crate::format::{Book, Chapter};
use crate::render::ImageStore;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Position {
    pub(crate) node: u32,
    pub(crate) offset: u32,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Area {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

impl Area {
    pub(crate) fn rect(self) -> inkread_engine::Rect {
        inkread_engine::Rect::new(
            self.x.floor() as i32,
            self.y.floor() as i32,
            ((self.x + self.w).ceil() - self.x.floor()) as i32,
            ((self.y + self.h).ceil() - self.y.floor()) as i32,
        )
    }

    pub(crate) fn fit(self, size: (u32, u32)) -> Self {
        let w = size.0.max(1) as f32;
        let h = size.1.max(1) as f32;
        let factor = (self.w / w).min(self.h / h);
        let (w, h) = (w * factor, h * factor);
        Self {
            x: self.x + (self.w - w) / 2.0,
            y: self.y + (self.h - h) / 2.0,
            w,
            h,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Page {
    pub(crate) start: Option<Position>,
    pub(crate) fallback: Option<Position>,
    pub(crate) boxes: Vec<Decoration>,
    pub(crate) runs: Vec<Run>,
    pub(crate) lines: Vec<Area>,
    #[serde(skip)]
    pub(crate) fixed_pdf: Option<u32>,
    pub(crate) full_bleed: bool,
    pub(crate) vertical: bool,
}

impl Page {
    pub(crate) fn anchor(&self) -> Option<Position> {
        self.start.or(self.fallback)
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Decoration {
    pub(crate) area: Area,
    pub(crate) background: Option<u8>,
    pub(crate) picture: Option<BackgroundPicture>,
    pub(crate) border: [f32; 4],
    pub(crate) border_gray: [u8; 4],
    pub(crate) radius: f32,
    pub(crate) shadow: Option<crate::css::Shadow>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct BackgroundPicture {
    pub(crate) key: String,
    pub(crate) tile: Area,
    pub(crate) repeat: [bool; 2],
}

fn background_picture(
    resources: &Resources<'_>,
    style: &crate::css::Style,
    area: Area,
    fullscreen: bool,
) -> Option<BackgroundPicture> {
    use crate::css::BackgroundSize;

    let key = style.background_image.as_ref()?;
    let size = resources.images.dimensions(resources.book, key)?;
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let (width, height) = match style.background_size {
        BackgroundSize::Contain => {
            let scale = (area.w / w).min(area.h / h);
            (w * scale, h * scale)
        }
        BackgroundSize::Cover => {
            let scale = (area.w / w).max(area.h / h);
            (w * scale, h * scale)
        }
        BackgroundSize::Dimensions([width, height]) => {
            let resolve = |length: crate::css::BackgroundLength, available| {
                if length.relative {
                    length.value * available
                } else {
                    length.value
                }
            };
            let width = width.map(|length| resolve(length, area.w));
            let height = height.map(|length| resolve(length, area.h));
            (
                width
                    .or_else(|| height.map(|value| value * w / h))
                    .unwrap_or(w),
                height
                    .or_else(|| width.map(|value| value * h / w))
                    .unwrap_or(h),
            )
        }
        BackgroundSize::Auto if fullscreen => {
            let scale = (area.w / w).min(area.h / h);
            (w * scale, h * scale)
        }
        BackgroundSize::Auto => (w, h),
    };
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let position = if fullscreen && style.background_size == BackgroundSize::Auto {
        [0.5, 0.5]
    } else {
        style.background_position
    };
    Some(BackgroundPicture {
        key: key.to_string(),
        tile: Area {
            x: area.x + (area.w - width) * position[0],
            y: area.y + (area.h - height) * position[1],
            w: width,
            h: height,
        },
        repeat: if fullscreen {
            [false; 2]
        } else {
            style.background_repeat
        },
    })
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Run {
    pub(crate) area: Area,
    pub(crate) position: Position,
    pub(crate) length: u32,
    pub(crate) href: Option<u32>,
    pub(crate) content: Content,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Content {
    Image(String),
    Text {
        value: String,
        face: Option<u32>,
        glyphs: Vec<Glyph>,
        size: f32,
        gray: u8,
        shadow: Option<crate::css::Shadow>,
        weight: u16,
        italic: bool,
        vertical: bool,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Glyph {
    pub(crate) id: u16,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ChapterLayout {
    pub(crate) pages: Vec<Page>,
    pub(crate) paths: Vec<String>,
    pub(crate) node_starts: Vec<Option<Position>>,
    pub(crate) node_lengths: Vec<u32>,
    pub(crate) anchors: HashMap<String, Position>,
    pub(crate) fonts: Vec<FontSource>,
    pub(crate) links: Vec<String>,
}

impl ChapterLayout {
    pub(crate) fn page_at(&self, position: Position) -> u32 {
        if let Some(page) = self.pages.iter().position(|page| {
            page.runs.iter().any(|run| {
                run.position.node == position.node
                    && run.position.offset <= position.offset
                    && (run.position.offset == position.offset
                        || position.offset < run.position.offset.saturating_add(run.length))
            })
        }) {
            return page as u32;
        }
        // Decorative or wholly empty pages may not have a source position.
        self.pages
            .iter()
            .enumerate()
            .filter_map(|(page, layout)| layout.anchor().map(|start| (page, start)))
            .filter(|(_, start)| *start <= position)
            .max_by_key(|(_, start)| *start)
            .map_or(0, |(page, _)| page as u32)
    }

    pub(crate) fn resolve_anchor_pages(&self) -> HashMap<String, u32> {
        if self.anchors.is_empty() {
            return HashMap::new();
        }
        let mut wanted_nodes = std::collections::HashSet::with_capacity(self.anchors.len());
        for position in self.anchors.values() {
            wanted_nodes.insert(position.node);
        }
        let mut runs_by_node: HashMap<u32, Vec<(u32, u32, u32)>> = HashMap::new();
        let mut page_starts: Vec<(Position, u32)> = Vec::with_capacity(self.pages.len());
        for (page_idx, page) in self.pages.iter().enumerate() {
            let page_num = page_idx as u32;
            if let Some(start) = page.anchor() {
                page_starts.push((start, page_num));
            }
            for run in &page.runs {
                if wanted_nodes.contains(&run.position.node) {
                    runs_by_node.entry(run.position.node).or_default().push((
                        run.position.offset,
                        run.length,
                        page_num,
                    ));
                }
            }
        }
        self.anchors
            .iter()
            .map(|(id, &position)| {
                let page = runs_by_node
                    .get(&position.node)
                    .and_then(|runs| {
                        runs.iter().find_map(|&(offset, length, page_num)| {
                            (offset <= position.offset
                                && (offset == position.offset
                                    || position.offset < offset.saturating_add(length)))
                            .then_some(page_num)
                        })
                    })
                    .unwrap_or_else(|| {
                        page_starts
                            .iter()
                            .copied()
                            .filter(|&(start, _)| start <= position)
                            .max_by_key(|&(start, _)| start)
                            .map_or(0, |(_, page_num)| page_num)
                    });
                (id.clone(), page)
            })
            .collect()
    }

    pub(crate) fn pointer(&self, chapter: usize, position: Position) -> String {
        let base = chapter_pointer(chapter);
        match self.paths.get(position.node as usize) {
            Some(path) if !path.is_empty() => format!("{base}{path}.{}", position.offset),
            _ => base,
        }
    }
}

pub(crate) fn chapter_pointer(chapter: usize) -> String {
    format!("/body/DocFragment[{}]", chapter + 1)
}

#[derive(Clone)]
pub(crate) struct Config {
    pub(crate) settings: LayoutSettings,
    pub(crate) size: (u32, u32),
    pub(crate) reader_css_defaults: bool,
    pub(crate) script: crate::ScriptConversion,
}

impl Config {
    pub(crate) fn area(&self) -> Area {
        let margins = self.settings.margins;
        let (width, height) = self.size;
        let left = margins.left.min(width / 3);
        let right = margins.right.min(width / 3);
        let top = margins.top.min(height / 3);
        let bottom = margins.bottom.min(height / 3);
        Area {
            x: left as f32,
            y: top as f32,
            w: (width - left - right) as f32,
            h: (height - top - bottom) as f32,
        }
    }

    pub(crate) fn viewport(&self) -> Area {
        Area {
            x: 0.0,
            y: 0.0,
            w: self.size.0 as f32,
            h: self.size.1 as f32,
        }
    }

    pub(crate) fn line_height(&self) -> f32 {
        (self.settings.font_size_px as f32 * self.settings.line_spacing_percent as f32 / 100.0)
            .max(1.0)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Generation<'a> {
    pub(crate) value: u64,
    pub(crate) current: &'a AtomicU64,
}

impl Generation<'_> {
    pub(crate) fn check(self) -> Result<()> {
        if self.current.load(Ordering::Acquire) == self.value {
            Ok(())
        } else {
            Err(Error::Engine("排版已取消".into()))
        }
    }
}

pub(crate) struct Resources<'a> {
    pub(crate) book: &'a Book,
    pub(crate) fonts: &'a BookFonts,
    pub(crate) images: &'a ImageStore,
}

pub(crate) fn chapter(
    resources: &Resources<'_>,
    config: &Config,
    index: usize,
    generation: Generation<'_>,
) -> Result<ChapterLayout> {
    generation.check()?;
    let book = resources.book;
    let item = book
        .spine
        .get(index)
        .ok_or_else(|| Error::PageOutOfRange(index.to_string()))?;
    let mut pdf = None;
    let dom = match book.load(index)? {
        Chapter::Image(key) => {
            return Ok(image_page(resources, config, key));
        }
        Chapter::Pdf(page) => {
            pdf = Some(page);
            let value = book
                .pdf()
                .ok_or_else(|| Error::Engine("PDF 后端不存在".into()))?
                .page_text(page)?;
            if value.trim().is_empty() {
                Dom::text(&format!("PDF page {}", page + 1))?
            } else {
                Dom::text(&value)?
            }
        }
        Chapter::Text(value) => Dom::text(&value)?,
        Chapter::Html(value) => Dom::html(&value)?,
    };
    generation.check()?;
    let styles = crate::css::compute_with_book_css(
        &dom,
        &item.key,
        &book.styles,
        &config.settings,
        config.size,
        config.reader_css_defaults,
        |key| {
            if generation.check().is_ok() {
                book.resource(key).ok()
            } else {
                None
            }
        },
    );
    let fullscreen = item.fullscreen
        || dom.nodes.iter().any(|node| {
            node.tag() == "meta"
                && node.attr("name").is_some_and(|name| {
                    matches!(name, "duokan-page-fullscreen" | "duokan-page-fitwindow")
                })
        });
    let cover_only = dom.collect_text(dom.body, 1024).trim().is_empty();
    let cover_background = dom.nodes.iter().enumerate().find_map(|(index, node)| {
        let style = &styles.nodes[index];
        style.background_image.as_ref()?;
        let root = index == dom.body || node.tag() == "html";
        let cover = node.has_class_ignore_ascii_case("cover")
            || node
                .attr("id")
                .is_some_and(|id| id.eq_ignore_ascii_case("cover"));
        let viewport = style.height.is_some_and(|h| h >= config.area().h)
            || style.width.is_some_and(|w| w >= config.viewport().w);
        (fullscreen || cover_only && (root || cover || viewport)).then_some(style)
    });
    if fullscreen || cover_background.is_some() {
        let mut layout = if let Some(key) = dom
            .nodes
            .iter()
            .filter_map(|node| image_key(node, &item.key))
            .find(|key| resources.images.dimensions(resources.book, key).is_some())
        {
            Some(image_page(resources, config, key))
        } else if let Some(style) = cover_background {
            let area = config.viewport();
            background_picture(resources, style, area, true).map(|picture| ChapterLayout {
                pages: vec![Page {
                    full_bleed: true,
                    boxes: vec![Decoration {
                        area,
                        background: style.background,
                        picture: Some(picture),
                        border: [0.0; 4],
                        border_gray: [0; 4],
                        radius: 0.0,
                        shadow: None,
                    }],
                    fallback: Some(Position {
                        node: dom.body as u32,
                        offset: 0,
                    }),
                    ..Page::default()
                }],
                paths: Vec::new(),
                node_starts: Vec::new(),
                node_lengths: Vec::new(),
                anchors: HashMap::new(),
                fonts: Vec::new(),
                links: Vec::new(),
            })
        } else {
            None
        };
        if let Some(layout) = &mut layout {
            layout.paths = dom.nodes.iter().map(|node| node.path.clone()).collect();
            layout.node_lengths = dom.nodes.iter().map(text_length).collect();
            layout.node_starts = vec![None; dom.nodes.len()];
            layout.anchors = dom
                .nodes
                .iter()
                .filter_map(|element| {
                    element
                        .attr("id")
                        .map(|id| (id.to_owned(), Position::default()))
                })
                .collect();
        }
        if let Some(layout) = layout {
            return Ok(layout);
        }
    }
    let mut result = flow::paginate(resources, config, &dom, &styles, &item.key, generation)?;
    if let Some(pdf) = pdf {
        let mut fit = config.clone();
        for _ in 0..4 {
            if result.pages.len() <= 1 || fit.settings.font_size_px <= 4 {
                break;
            }
            let factor = 0.92 / (result.pages.len() as f32).sqrt();
            fit.settings.font_size_px =
                (fit.settings.font_size_px as f32 * factor).floor().max(4.0) as u32;
            let styles = crate::css::compute(&dom, &item.key, &fit.settings, fit.size, |_| None);
            result = flow::paginate(resources, &fit, &dom, &styles, &item.key, generation)?;
        }
        fit_pdf_page(&mut result, &fit, pdf);
    }
    Ok(result)
}

fn fit_pdf_page(layout: &mut ChapterLayout, config: &Config, pdf: u32) {
    if layout.pages.len() > 1 {
        // Explicit user styles can still overflow at the smallest fallback
        // size. Fit the slices into the viewport and keep every text position.
        let zone = config.area();
        let scale = 1.0 / layout.pages.len() as f32;
        let mut fixed = Page::default();
        for (index, mut page) in layout.pages.drain(..).enumerate() {
            let position = |area: &mut Area| {
                area.x = zone.x + zone.w * (1.0 - scale) * 0.5 + (area.x - zone.x) * scale;
                area.y = zone.y + (zone.h * index as f32 + area.y - zone.y) * scale;
                area.w *= scale;
                area.h *= scale;
            };
            for decoration in &mut page.boxes {
                position(&mut decoration.area);
                decoration.border = decoration.border.map(|edge| edge * scale);
                decoration.radius *= scale;
                if let Some(shadow) = &mut decoration.shadow {
                    shadow.scale(scale);
                }
                if let Some(picture) = &mut decoration.picture {
                    position(&mut picture.tile);
                }
            }
            for run in &mut page.runs {
                position(&mut run.area);
                if let Content::Text { size, shadow, .. } = &mut run.content {
                    *size *= scale;
                    if let Some(shadow) = shadow {
                        shadow.scale(scale);
                    }
                }
            }
            page.lines.iter_mut().for_each(position);
            fixed.start = fixed.start.or(page.start);
            fixed.fallback = fixed.fallback.or(page.fallback);
            fixed.boxes.append(&mut page.boxes);
            fixed.runs.append(&mut page.runs);
            fixed.lines.append(&mut page.lines);
        }
        layout.pages.push(fixed);
    }
    layout.pages[0].fixed_pdf = Some(pdf);
}

fn image_page(resources: &Resources<'_>, config: &Config, key: String) -> ChapterLayout {
    let area = config.viewport();
    let area = resources
        .images
        .dimensions(resources.book, &key)
        .map_or(area, |size| area.fit(size));
    ChapterLayout {
        pages: vec![Page {
            full_bleed: true,
            runs: vec![Run {
                area,
                position: Position::default(),
                length: 0,
                href: None,
                content: Content::Image(key),
            }],
            ..Page::default()
        }],
        paths: Vec::new(),
        node_starts: Vec::new(),
        node_lengths: Vec::new(),
        anchors: HashMap::new(),
        fonts: Vec::new(),
        links: Vec::new(),
    }
}

pub(super) fn text_length(node: &crate::dom::Node) -> u32 {
    node.text().map_or(0, |value| value.chars().count() as u32)
}

pub(crate) fn image_key(node: &crate::dom::Node, base: &str) -> Option<String> {
    let href = match node.tag() {
        "img" => node.attr("src"),
        "image" => node.attr("href").or_else(|| node.attr("xlink:href")),
        _ => None,
    }?;
    crate::format::resource_key(base, href)
}
