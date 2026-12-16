use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use ab_glyph_rasterizer::{point, Point, Rasterizer};
use image::{ImageReader, RgbaImage};
use inkread_engine::{Error, RenderOptions, Result, Underline, UnderlineScope};
use inkread_platform::{GrayBuffer, Rect};

#[cfg(test)]
use crate::fonts::Face;
use crate::format::Book;
use crate::layout::{Area, ChapterLayout, Config, Content, Decoration, Page, Resources, Run};

/// Scaling mode for fixed-layout (CBZ/PDF) pages inside a viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixedFitMode {
    /// Scale proportionally so the full page fits within the viewport.
    #[default]
    FitPage,
    /// Scale proportionally to fill the viewport width (top-aligned if taller).
    FitWidth,
    /// Scale proportionally to fill the viewport height.
    FitHeight,
}

/// Horizontal half-page slice of a fixed-layout page when spread splitting is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixedSpreadHalf {
    /// Entire physical page.
    #[default]
    Full,
    /// Left half (`0..width/2`).
    Left,
    /// Right half (`width/2..width`).
    Right,
}

#[derive(Default)]
pub(crate) struct ImageStore(Mutex<Images>);

#[derive(Default)]
struct Images {
    dimensions: HashMap<String, Option<(u32, u32)>>,
    decoded: VecDeque<(String, Arc<RgbaImage>)>,
    decoded_bytes: usize,
}

const MAX_IMAGE_BYTES: u64 = 80 * 1024 * 1024;
const IMAGE_CACHE_BYTES: usize = 8 * 1024 * 1024;
const IMAGE_CACHE_ENTRIES: usize = 2;
const IMAGE_DIMENSIONS_ENTRIES: usize = 1024;
const IMAGE_CACHE_KEY_BYTES: usize = 1024;
const GLYPH_CACHE_BYTES: usize = 8 * 1024 * 1024;
const GLYPH_CACHE_ENTRIES: usize = 4096;
const MAX_MASK_SIDE: f32 = 2048.0;

fn image_reader(bytes: Vec<u8>) -> std::io::Result<ImageReader<Cursor<Vec<u8>>>> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(MAX_IMAGE_BYTES);
    reader.limits(limits);
    Ok(reader)
}

impl ImageStore {
    pub(crate) fn dimensions(&self, book: &Book, key: &str) -> Option<(u32, u32)> {
        if let Some(size) = self.0.lock().ok()?.dimensions.get(key) {
            return *size;
        }
        let size = book
            .resource(key)
            .ok()
            .and_then(|bytes| image_reader(bytes).ok())
            .and_then(|reader| reader.into_dimensions().ok());
        if key.len() <= IMAGE_CACHE_KEY_BYTES {
            let mut cache = self.0.lock().ok()?;
            if cache.dimensions.len() >= IMAGE_DIMENSIONS_ENTRIES {
                cache.dimensions.clear();
            }
            cache.dimensions.insert(key.to_owned(), size);
        }
        size
    }

    pub(crate) fn decode(&self, book: &Book, key: &str) -> Result<Arc<RgbaImage>> {
        let error = |detail: &dyn std::fmt::Display| {
            Error::Render(format!("图片 {key} 解码失败：{detail}"))
        };
        {
            let mut cache = self.0.lock().map_err(|err| error(&err))?;
            if let Some(image) = cache.get_decoded(key) {
                return Ok(image);
            }
        }
        let bytes = book.resource(key).map_err(|err| error(&err))?;
        let reader = image_reader(bytes).map_err(|err| error(&err))?;
        let image = reader.decode().map_err(|err| error(&err))?;
        if u64::from(image.width()) * u64::from(image.height()) * 4 > MAX_IMAGE_BYTES {
            return Err(error(&"RGBA 图片超过 80 MiB"));
        }
        let image = Arc::new(image.into_rgba8());
        let size = image.as_raw().len();
        if size <= IMAGE_CACHE_BYTES && key.len() <= IMAGE_CACHE_KEY_BYTES {
            let mut cache = self.0.lock().map_err(|err| error(&err))?;
            if let Some(current) = cache.get_decoded(key) {
                return Ok(current);
            }
            while cache.decoded_bytes + size > IMAGE_CACHE_BYTES
                || cache.decoded.len() >= IMAGE_CACHE_ENTRIES
            {
                let (_, evicted) = cache.decoded.pop_front().expect("image cache entry");
                cache.decoded_bytes -= evicted.as_raw().len();
            }
            cache.decoded_bytes += size;
            cache
                .decoded
                .push_back((key.to_owned(), Arc::clone(&image)));
        }
        Ok(image)
    }
}

impl Images {
    fn get_decoded(&mut self, key: &str) -> Option<Arc<RgbaImage>> {
        let index = self.decoded.iter().position(|(old, _)| old == key)?;
        let entry = self.decoded.remove(index)?;
        let image = Arc::clone(&entry.1);
        self.decoded.push_back(entry);
        Some(image)
    }
}

#[derive(Default)]
pub(crate) struct GlyphCache {
    masks: HashMap<GlyphKey, CachedMask>,
    bytes: usize,
    tick: u64,
}

struct CachedMask {
    mask: Mask,
    last_used: u64,
}

impl GlyphCache {
    fn evict_if_needed(&mut self, incoming_bytes: usize) {
        if self.bytes + incoming_bytes <= GLYPH_CACHE_BYTES
            && self.masks.len() < GLYPH_CACHE_ENTRIES
        {
            return;
        }
        let target_bytes = (GLYPH_CACHE_BYTES * 3 / 4).saturating_sub(incoming_bytes);
        let target_entries = GLYPH_CACHE_ENTRIES * 3 / 4;
        let mut order: Vec<(u64, GlyphKey)> = self
            .masks
            .iter()
            .map(|(&key, entry)| (entry.last_used, key))
            .collect();
        order.sort_unstable_by_key(|&(used, _)| used);
        for (_, key) in order {
            if self.bytes <= target_bytes && self.masks.len() < target_entries {
                break;
            }
            if let Some(removed) = self.masks.remove(&key) {
                self.bytes = self.bytes.saturating_sub(removed.mask.pixels.len());
            }
        }
        if self.bytes + incoming_bytes > GLYPH_CACHE_BYTES
            || self.masks.len() >= GLYPH_CACHE_ENTRIES
        {
            self.masks.clear();
            self.bytes = 0;
        }
    }

    fn mask_parsed(&mut self, font: &ttf_parser::Face<'_>, key: GlyphKey) -> Option<&Mask> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        if !self.masks.contains_key(&key) {
            let mask = rasterize_parsed(font, key.id, f32::from(key.size) / 16.0, key.slant)?;
            self.evict_if_needed(mask.pixels.len());
            self.bytes += mask.pixels.len();
            self.masks.insert(
                key,
                CachedMask {
                    mask,
                    last_used: tick,
                },
            );
        } else if let Some(entry) = self.masks.get_mut(&key) {
            entry.last_used = tick;
        }
        self.masks.get(&key).map(|entry| &entry.mask)
    }

    #[cfg(test)]
    fn mask(&mut self, font: &Face, key: GlyphKey) -> Option<&Mask> {
        let parsed = font.parsed()?;
        self.mask_parsed(&parsed, key)
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct GlyphKey {
    face: u64,
    id: u16,
    size: u16,
    slant: bool,
}

struct Mask {
    x: i32,
    y: i32,
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

struct Outline {
    rasterizer: Rasterizer,
    origin: Point,
    scale: f32,
    slant: f32,
    current: Point,
    start: Point,
    open: bool,
}

impl Outline {
    fn position(&self, x: f32, y: f32) -> Point {
        point(
            (x + y * self.slant) * self.scale - self.origin.x,
            -y * self.scale - self.origin.y,
        )
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.open {
            self.close();
        }
        self.current = self.position(x, y);
        self.start = self.current;
        self.open = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let next = self.position(x, y);
        self.rasterizer.draw_line(self.current, next);
        self.current = next;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let next = self.position(x, y);
        self.rasterizer
            .draw_quad(self.current, self.position(x1, y1), next);
        self.current = next;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let next = self.position(x, y);
        self.rasterizer.draw_cubic(
            self.current,
            self.position(x1, y1),
            self.position(x2, y2),
            next,
        );
        self.current = next;
    }

    fn close(&mut self) {
        if self.open {
            self.rasterizer.draw_line(self.current, self.start);
            self.current = self.start;
            self.open = false;
        }
    }
}

fn rasterize_parsed(font: &ttf_parser::Face<'_>, id: u16, size: f32, italic: bool) -> Option<Mask> {
    // ab_glyph_rasterizer drops segments with x < 0 on row 0 and wraps x >= width
    // into adjacent rows, which turns CFF/OTF glyphs (e.g. Source Han Sans / Noto Sans CJK)
    // into solid black blocks or clipped strokes when float rounding lands outside [0, width).
    const MASK_PAD: f32 = 2.0;
    let id = ttf_parser::GlyphId(id);
    let bounds = font.glyph_bounding_box(id)?;
    let scale = size / f32::from(font.units_per_em());
    let slant = if italic { 0.20 } else { 0.0 };
    let x_min =
        ((f32::from(bounds.x_min) + f32::from(bounds.y_min) * slant) * scale).floor() - MASK_PAD;
    let x_max =
        ((f32::from(bounds.x_max) + f32::from(bounds.y_max) * slant) * scale).ceil() + MASK_PAD;
    let y_min = (-f32::from(bounds.y_max) * scale).floor() - MASK_PAD;
    let y_max = (-f32::from(bounds.y_min) * scale).ceil() + MASK_PAD;
    // One mask can occupy at most 4 MiB of the 8 MiB cache.
    let width = (x_max - x_min).clamp(0.0, MAX_MASK_SIDE) as usize;
    let height = (y_max - y_min).clamp(0.0, MAX_MASK_SIDE) as usize;
    if width == 0 || height == 0 {
        return None;
    }
    let mut outline = Outline {
        rasterizer: Rasterizer::new(width, height),
        origin: point(x_min, y_min),
        scale,
        slant,
        current: point(0.0, 0.0),
        start: point(0.0, 0.0),
        open: false,
    };
    font.outline_glyph(id, &mut outline)?;
    if outline.open {
        ttf_parser::OutlineBuilder::close(&mut outline);
    }
    let mut pixels = vec![0; width * height];
    outline.rasterizer.for_each_pixel(|index, coverage| {
        pixels[index] = (coverage.clamp(0.0, 1.0) * 255.0).round() as u8;
    });
    Some(Mask {
        x: x_min as i32,
        y: y_min as i32,
        width,
        height,
        pixels,
    })
}

#[derive(Clone, Copy)]
struct WeightSynthesis {
    spread_x: i32,
    spread_y: i32,
    px_x: f32,
    px_y: f32,
    thin_scale: u32,
}

impl WeightSynthesis {
    fn for_glyph(requested: u16, face: u16, em: f32, force_bw: bool) -> Self {
        let delta = i32::from(requested) - i32::from(face);
        if delta >= 50 {
            let px_x = (em * delta as f32 / 4_800.0).clamp(0.65, 3.00);
            let px_y = (px_x * 0.78).clamp(0.45, 2.35);
            Self {
                spread_x: (px_x.ceil() as i32).clamp(1, 3),
                spread_y: (px_y.ceil() as i32).clamp(1, 3),
                px_x,
                px_y,
                thin_scale: 256,
            }
        } else if !force_bw && ((requested < 400 && delta <= -50) || delta <= -150) {
            let reduction = ((-delta) as f32 / 650.0).min(0.45);
            let thin_scale = ((1.0 - reduction) * 256.0).round().clamp(128.0, 255.0) as u32;
            Self {
                spread_x: 0,
                spread_y: 0,
                px_x: 0.0,
                px_y: 0.0,
                thin_scale,
            }
        } else {
            Self {
                spread_x: 0,
                spread_y: 0,
                px_x: 0.0,
                px_y: 0.0,
                thin_scale: 256,
            }
        }
    }

    fn is_identity(self) -> bool {
        self.spread_x == 0 && self.spread_y == 0 && self.thin_scale == 256
    }
}

/// Build a glyph coverage lookup table for black-and-white text mode.
///
/// On low-PPI e-ink screens (e.g. Kindle 8 at 167 PPI, where 10pt/9pt CJK em is
/// 21–23 px), unhinted area rasterization spreads subpixel strokes across
/// adjacent pixel rows at 35%–70% coverage, leaving text washed-out gray.
/// Snapping core stroke coverage (`>= 90`, matching the 0.3.17 `<= 165` e-ink
/// ink threshold) to pure black while keeping a smooth gamma ramp for edge
/// pixels restores crisp black stems without destroying anti-aliasing or
/// harming embedded photographic images (`Content::Image`).
fn bw_coverage_lut(force_bw: bool, dpi: u32, em: f32) -> Option<[u8; 256]> {
    if !force_bw {
        return None;
    }
    let mut lut = [0u8; 256];
    if dpi <= 212 || em <= 28.0 {
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = if i <= 16 {
                0
            } else if i >= 90 {
                255
            } else {
                let t = (i - 16) as f32 / (90 - 16) as f32;
                (t.powf(0.85) * 254.0).round().clamp(1.0, 254.0) as u8
            };
        }
    } else {
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = if i == 0 {
                0
            } else if i >= 220 {
                255
            } else {
                let t = i as f32 / 220.0;
                (t.powf(0.78) * 254.0).round().clamp(1.0, 254.0) as u8
            };
        }
    }
    Some(lut)
}

struct Canvas<'a> {
    buffer: &'a mut GrayBuffer,
    clip: Rect,
    stride: usize,
    /// Black-and-white text mode: every ink is painted pure black.
    ///
    /// Only stroke ink goes through [`Canvas::ink`]. Backgrounds, pictures
    /// and the glyph mask's own coverage keep their values, so anti-aliased
    /// edges stay a smooth ramp instead of being snapped to black or white.
    force_bw: bool,
}

impl<'a> Canvas<'a> {
    fn new(buffer: &'a mut GrayBuffer) -> Self {
        let clip = Rect::from_size(buffer.width() as i32, buffer.height() as i32);
        Self {
            stride: buffer.width() as usize,
            buffer,
            clip,
            force_bw: false,
        }
    }

    /// The ink a glyph or a border stroke is painted with.
    ///
    /// In black-and-white text mode a pale or coloured ink is drawn with pure
    /// black so it stays legible on e-ink.
    fn ink(&self, gray: u8) -> u8 {
        if self.force_bw {
            0
        } else {
            gray
        }
    }

    /// Background fill gray in black-and-white text mode.
    ///
    /// Pale callout/quote box tints (`>= 224`, e.g. `#EAEAEA`) are bleached to
    /// pure white `255` so 16-level e-ink screens stay clean, while darker
    /// backgrounds and embedded images (`Content::Image`) remain untouched.
    fn background(&self, gray: u8) -> u8 {
        if self.force_bw && gray >= 224 {
            255
        } else {
            gray
        }
    }

    fn blend(&mut self, x: i32, y: i32, source: u8, alpha: u8) {
        let pixel = &mut self.buffer.pixels_mut()[y as usize * self.stride + x as usize];
        let alpha = u16::from(alpha);
        *pixel =
            ((u16::from(*pixel) * (255 - alpha) + u16::from(source) * alpha + 127) / 255) as u8;
    }

    fn mask(
        &mut self,
        mask: &Mask,
        origin: (i32, i32),
        gray: u8,
        synth: WeightSynthesis,
        opacity: u8,
    ) {
        self.mask_with_lut(mask, origin, gray, synth, opacity, None);
    }

    fn mask_with_lut(
        &mut self,
        mask: &Mask,
        origin: (i32, i32),
        gray: u8,
        synth: WeightSynthesis,
        opacity: u8,
        coverage_lut: Option<&[u8; 256]>,
    ) {
        let (x, y) = (origin.0 + mask.x, origin.1 + mask.y);
        let clip = self.clip.intersection(&Rect::new(
            x,
            y,
            mask.width as i32 + synth.spread_x,
            mask.height as i32 + synth.spread_y,
        ));
        if clip.is_empty() {
            return;
        }
        let stride = self.stride;
        let pixels = self.buffer.pixels_mut();
        let col_start = (clip.x - x) as usize;
        let span = clip.width as usize;
        if synth.is_identity() && opacity == 255 {
            let source = u16::from(gray);
            for row in clip.y..clip.bottom() {
                let src_line = (row - y) as usize * mask.width + col_start;
                let dst_line = row as usize * stride + clip.x as usize;
                let src = &mask.pixels[src_line..src_line + span];
                let dst = &mut pixels[dst_line..dst_line + span];
                for (pixel, &raw_alpha) in dst.iter_mut().zip(src) {
                    let alpha = coverage_lut.map_or(raw_alpha, |lut| lut[usize::from(raw_alpha)]);
                    if alpha == 255 {
                        *pixel = gray;
                    } else if alpha != 0 {
                        let a = u16::from(alpha);
                        *pixel = ((u16::from(*pixel) * (255 - a) + source * a + 127) / 255) as u8;
                    }
                }
            }
            return;
        }
        let source = u16::from(gray);
        let mut x_weights = [0u32; 3];
        for (idx, w) in x_weights
            .iter_mut()
            .take(synth.spread_x as usize)
            .enumerate()
        {
            *w = ((synth.px_x - idx as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
        }
        let mut y_weights = [0u32; 3];
        for (idx, w) in y_weights
            .iter_mut()
            .take(synth.spread_y as usize)
            .enumerate()
        {
            *w = ((synth.px_y - idx as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
        }
        for row in clip.y..clip.bottom() {
            let mr = (row - y) as usize;
            let dst_line = row as usize * stride;
            for col in clip.x..clip.right() {
                let mc = (col - x) as usize;
                let mut alpha = if mr < mask.height && mc < mask.width {
                    mask.pixels[mr * mask.width + mc]
                } else {
                    0
                };
                if synth.spread_x > 0 && mr < mask.height {
                    let row_off = mr * mask.width;
                    for (idx, &w) in x_weights.iter().take(synth.spread_x as usize).enumerate() {
                        let k = idx + 1;
                        if mc >= k && mc - k < mask.width {
                            let sample = ((u32::from(mask.pixels[row_off + mc - k]) * w + 128) >> 8)
                                .min(255) as u8;
                            alpha = alpha.max(sample);
                        }
                    }
                }
                if synth.spread_y > 0 && mc < mask.width {
                    for (idx, &w) in y_weights.iter().take(synth.spread_y as usize).enumerate() {
                        let k = idx + 1;
                        if mr >= k && mr - k < mask.height {
                            let sample = ((u32::from(mask.pixels[(mr - k) * mask.width + mc]) * w
                                + 128)
                                >> 8)
                                .min(255) as u8;
                            alpha = alpha.max(sample);
                        }
                    }
                }
                if synth.thin_scale < 256 {
                    alpha = ((u32::from(alpha) * synth.thin_scale + 128) >> 8) as u8;
                }
                if let Some(lut) = coverage_lut {
                    alpha = lut[usize::from(alpha)];
                }
                if alpha != 0 {
                    let alpha = if opacity == 255 {
                        alpha
                    } else {
                        (u16::from(alpha) * u16::from(opacity) / 255) as u8
                    };
                    let pixel = &mut pixels[dst_line + col as usize];
                    if alpha == 255 {
                        *pixel = gray;
                    } else if alpha != 0 {
                        let a = u16::from(alpha);
                        *pixel = ((u16::from(*pixel) * (255 - a) + source * a + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    fn picture(&mut self, area: Area, image: &RgbaImage, invert: bool) {
        let rect = area.rect();
        let clip = self.clip.intersection(&rect);
        for y in clip.y..clip.bottom() {
            let iy = ((y - rect.y) as u64 * u64::from(image.height()) / rect.height as u64) as u32;
            for x in clip.x..clip.right() {
                let ix =
                    ((x - rect.x) as u64 * u64::from(image.width()) / rect.width as u64) as u32;
                let [r, g, b, a] = image.get_pixel(ix, iy).0;
                let value =
                    ((77 * u16::from(r) + 150 * u16::from(g) + 29 * u16::from(b)) >> 8) as u8;
                self.blend(x, y, if invert { 255 - value } else { value }, a);
            }
        }
    }

    fn decoration(&mut self, shape: &Decoration, picture: Option<(&RgbaImage, bool)>) {
        let area = shape.area;
        let [top, right, bottom, left] = shape.border;
        let radius = shape.radius.max(0.0).min(area.w.min(area.h) / 2.0);
        if let Some(shadow) = shape.shadow {
            self.box_shadow(area, radius, shadow);
        }
        let inner = Area {
            x: area.x + left,
            y: area.y + top,
            w: (area.w - left - right).max(0.0),
            h: (area.h - top - bottom).max(0.0),
        };
        let inner_radius = (radius - (top + right + bottom + left) / 4.0)
            .max(0.0)
            .min(inner.w.min(inner.h) / 2.0);
        let bounds = self.clip.intersection(&area.rect());
        let border = shape.border.iter().any(|v| *v > 0.0);
        if !border && radius == 0.0 && picture.is_none() {
            if let Some(gray) = shape.background {
                self.buffer.fill_rect(bounds, self.background(gray));
            }
            return;
        }
        let picture = shape.picture.as_ref().zip(picture);
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let outer = coverage(area, radius, px, py);
                let edge = if border {
                    (outer - coverage(inner, inner_radius, px, py)).max(0.0)
                } else {
                    0.0
                };
                if let Some(gray) = shape.background {
                    self.blend(x, y, self.background(gray), (outer * 255.0).round() as u8);
                }
                if let Some((picture, (image, invert))) = picture {
                    let tile = picture.tile;
                    let sample =
                        |value: f32, start: f32, length: f32, repeat: bool, dimension: u32| {
                            let t = (value - start) / length.max(1.0);
                            let t = if repeat { t.rem_euclid(1.0) } else { t };
                            (0.0..1.0)
                                .contains(&t)
                                .then_some((t * dimension as f32) as u32)
                        };
                    if let (Some(ix), Some(iy)) = (
                        sample(px, tile.x, tile.w, picture.repeat[0], image.width()),
                        sample(py, tile.y, tile.h, picture.repeat[1], image.height()),
                    ) {
                        let [r, g, b, alpha] = image.get_pixel(ix, iy).0;
                        let gray = ((77 * u16::from(r) + 150 * u16::from(g) + 29 * u16::from(b))
                            >> 8) as u8;
                        self.blend(
                            x,
                            y,
                            if invert { 255 - gray } else { gray },
                            (outer * f32::from(alpha)).round() as u8,
                        );
                    }
                }
                if edge > 0.0 {
                    let distances = [
                        py - area.y,
                        area.x + area.w - px,
                        area.y + area.h - py,
                        px - area.x,
                    ];
                    let mut nearest = f32::INFINITY;
                    let mut gray = shape.border_gray[0];
                    for (i, (distance, thickness)) in
                        distances.into_iter().zip(shape.border).enumerate()
                    {
                        if thickness > 0.0 && distance / thickness < nearest {
                            nearest = distance / thickness;
                            gray = shape.border_gray[i];
                        }
                    }
                    self.blend(x, y, self.ink(gray), (edge * 255.0).round() as u8);
                }
            }
        }
    }

    fn box_shadow(&mut self, area: Area, radius: f32, shadow: crate::css::Shadow) {
        if self.force_bw && shadow.gray >= 224 {
            return;
        }
        let spread = shadow.spread;
        let blur = shadow.blur;
        let shaded = Area {
            x: area.x + shadow.x - spread,
            y: area.y + shadow.y - spread,
            w: area.w + spread * 2.0,
            h: area.h + spread * 2.0,
        };
        if shaded.w <= 0.0 || shaded.h <= 0.0 {
            return;
        }
        let bounds = self.clip.intersection(
            &Area {
                x: shaded.x - blur,
                y: shaded.y - blur,
                w: shaded.w + blur * 2.0,
                h: shaded.h + blur * 2.0,
            }
            .rect(),
        );
        let shaded_radius = (radius + spread).max(0.0).min(shaded.w.min(shaded.h) * 0.5);
        for y in bounds.y..bounds.bottom() {
            for x in bounds.x..bounds.right() {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let distance = rounded_distance(shaded, shaded_radius, px, py);
                let alpha = (0.5 - distance / blur.max(1.0)).clamp(0.0, 1.0)
                    * (1.0 - coverage(area, radius, px, py));
                if alpha > 0.0 {
                    self.blend(x, y, shadow.gray, (alpha * 255.0).round() as u8);
                }
            }
        }
    }

    fn guide(&mut self, area: Area, options: &RenderOptions) {
        let bounds = self.clip.intersection(&area.rect());
        match options.underline {
            Underline::Off => {}
            Underline::Solid => self.buffer.fill_rect(bounds, options.underline_gray),
            Underline::Dotted if area.h > area.w => {
                for row in (bounds.y..bounds.bottom()).step_by(6) {
                    self.buffer.fill_rect(
                        Rect::new(bounds.x, row, bounds.width, (bounds.bottom() - row).min(3)),
                        options.underline_gray,
                    );
                }
            }
            Underline::Dotted => {
                for col in (bounds.x..bounds.right()).step_by(6) {
                    self.buffer.fill_rect(
                        Rect::new(col, bounds.y, (bounds.right() - col).min(3), bounds.height),
                        options.underline_gray,
                    );
                }
            }
        }
    }

    fn missing(&mut self, run: &Run, value: &str, size: f32, gray: u8) {
        let count = value.chars().count().max(1);
        let step = run.area.w / count as f32;
        for (index, c) in value.chars().enumerate() {
            if !c.is_whitespace() {
                let shape = Decoration {
                    area: Area {
                        x: run.area.x + step * (index as f32 + 0.1),
                        y: run.area.y + size * 0.16,
                        w: step * 0.8,
                        h: size * 0.72,
                    },
                    background: None,
                    picture: None,
                    border: [(size / 18.0).max(1.0); 4],
                    border_gray: [gray; 4],
                    radius: 0.0,
                    shadow: None,
                };
                self.decoration(&shape, None);
            }
        }
    }
}

fn coverage(area: Area, radius: f32, x: f32, y: f32) -> f32 {
    (0.5 - rounded_distance(area, radius, x, y)).clamp(0.0, 1.0)
}

fn rounded_distance(area: Area, radius: f32, x: f32, y: f32) -> f32 {
    let (half_w, half_h) = (area.w * 0.5, area.h * 0.5);
    if half_w <= 0.0 || half_h <= 0.0 {
        return f32::INFINITY;
    }
    let qx = (x - area.x - half_w).abs() - half_w + radius;
    let qy = (y - area.y - half_h).abs() - half_h + radius;
    let distance = if qx > 0.0 && qy > 0.0 {
        qx.hypot(qy)
    } else {
        qx.max(qy)
    };
    distance - radius
}

pub(crate) fn paint(
    resources: &Resources<'_>,
    config: &Config,
    chapter: &ChapterLayout,
    page: &Page,
    buffer: &mut GrayBuffer,
    options: &RenderOptions,
    glyph_cache: &mut GlyphCache,
) -> Result<()> {
    buffer.fill(255);
    if let Some(page) = page.fixed_pdf {
        if let Some(pdf) = resources.book.pdf() {
            if pdf.render_page(page, buffer)? {
                if options.invert_images {
                    for pixel in buffer.pixels_mut() {
                        *pixel = 255 - *pixel;
                    }
                }
                return Ok(());
            }
            buffer.fill(255);
        }
    }
    let mut canvas = Canvas::new(buffer);
    canvas.force_bw = config.settings.force_bw_text;
    for shape in &page.boxes {
        let picture = shape
            .picture
            .as_ref()
            .and_then(|picture| resources.images.decode(resources.book, &picture.key).ok());
        canvas.decoration(
            shape,
            picture
                .as_deref()
                .map(|image| (image, options.invert_images)),
        );
    }
    if options.underline != Underline::Off && !page.full_bleed {
        let zone = config.area();
        if options.underline_scope == UnderlineScope::TextOnly {
            for &line in &page.lines {
                canvas.guide(line, options);
            }
        } else if page.vertical {
            let mut xs: Vec<f32> = page.lines.iter().map(|line| line.x).collect();
            xs.sort_by(|a, b| b.total_cmp(a));
            let mut dedup: Vec<f32> = Vec::with_capacity(xs.len());
            for x in xs {
                if dedup.last().is_none_or(|prev| (prev - x).abs() > 2.0) {
                    dedup.push(x);
                }
            }
            let default_step = config
                .line_height()
                .max(config.settings.font_size_px as f32)
                .max(4.0);
            let step = median_positive_step(&dedup, true).unwrap_or(default_step);
            if dedup.is_empty() {
                let mut x = zone.x + zone.w - 1.0;
                while x >= zone.x {
                    canvas.guide(
                        Area {
                            x,
                            y: zone.y,
                            w: 1.0,
                            h: zone.h,
                        },
                        options,
                    );
                    x -= step;
                }
            } else {
                let hits_run_x = |x: f32| {
                    page.runs
                        .iter()
                        .any(|run| x >= run.area.x - 2.0 && x <= run.area.x + run.area.w + 2.0)
                };
                for &x in &dedup {
                    canvas.guide(
                        Area {
                            x,
                            y: zone.y,
                            w: 1.0,
                            h: zone.h,
                        },
                        options,
                    );
                }
                for pair in dedup.windows(2) {
                    let mut x = pair[0] - step;
                    while x > pair[1] + step * 0.9 {
                        if !hits_run_x(x) {
                            canvas.guide(
                                Area {
                                    x,
                                    y: zone.y,
                                    w: 1.0,
                                    h: zone.h,
                                },
                                options,
                            );
                        }
                        x -= step;
                    }
                }
                let mut x = *dedup.last().expect("non-empty") - step;
                while x >= zone.x {
                    if !hits_run_x(x) {
                        canvas.guide(
                            Area {
                                x,
                                y: zone.y,
                                w: 1.0,
                                h: zone.h,
                            },
                            options,
                        );
                    }
                    x -= step;
                }
            }
        } else {
            let mut ys: Vec<f32> = page.lines.iter().map(|line| line.y).collect();
            ys.sort_by(f32::total_cmp);
            let mut dedup: Vec<f32> = Vec::with_capacity(ys.len());
            for y in ys {
                if dedup.last().is_none_or(|prev| (y - prev).abs() > 2.0) {
                    dedup.push(y);
                }
            }
            let default_step = config.line_height().max(4.0);
            let step = median_positive_step(&dedup, false).unwrap_or(default_step);
            if dedup.is_empty() {
                let mut y = zone.y + step - 1.0;
                while y < zone.y + zone.h {
                    canvas.guide(
                        Area {
                            x: zone.x,
                            y,
                            w: zone.w,
                            h: 1.0,
                        },
                        options,
                    );
                    y += step;
                }
            } else {
                let hits_run_y = |y: f32| {
                    page.runs
                        .iter()
                        .any(|run| y >= run.area.y - 2.0 && y <= run.area.y + run.area.h + 2.0)
                };
                // Draw full-width rules aligned to each actual text line so rules
                // never cut through characters shifted by headings or paragraph gaps.
                for &y in &dedup {
                    canvas.guide(
                        Area {
                            x: zone.x,
                            y,
                            w: zone.w,
                            h: 1.0,
                        },
                        options,
                    );
                }
                // Fill wide blank gaps between paragraphs or headings only when
                // the synthetic rule sits cleanly outside every text/image run.
                for pair in dedup.windows(2) {
                    let mut y = pair[0] + step;
                    while y < pair[1] - step * 0.9 {
                        if !hits_run_y(y) {
                            canvas.guide(
                                Area {
                                    x: zone.x,
                                    y,
                                    w: zone.w,
                                    h: 1.0,
                                },
                                options,
                            );
                        }
                        y += step;
                    }
                }
                // Fill empty line slots below the last line to the bottom of the text box.
                let mut y = *dedup.last().expect("non-empty") + step;
                while y < zone.y + zone.h {
                    if !hits_run_y(y) {
                        canvas.guide(
                            Area {
                                x: zone.x,
                                y,
                                w: zone.w,
                                h: 1.0,
                            },
                            options,
                        );
                    }
                    y += step;
                }
            }
        }
    }
    let force_bw = config.settings.force_bw_text;
    let faces: Vec<Option<crate::fonts::SharedFace>> = chapter
        .fonts
        .iter()
        .map(|source| resources.fonts.face(source, resources.book))
        .collect();
    let mut parsed_faces: Vec<Option<ttf_parser::Face<'_>>> =
        (0..faces.len()).map(|_| None).collect();
    for run in &page.runs {
        match &run.content {
            Content::Text {
                value,
                face,
                glyphs,
                size,
                gray,
                shadow,
                italic,
                weight,
                vertical,
            } => {
                // Black-and-white text mode: a pale or coloured glyph is inked
                // pure black, but the rasterized mask still blends its coverage
                // into the page, so the glyph edges keep their anti-aliasing.
                let effective_gray = canvas.ink(*gray);
                let font_index = face.map(|index| index as usize);
                let Some(font) = font_index
                    .and_then(|index| faces.get(index))
                    .and_then(|entry| entry.as_deref())
                else {
                    canvas.missing(run, value, *size, effective_gray);
                    continue;
                };
                let font_index = font_index.expect("resolved font index");
                let slant = *italic && !font.italic;
                let em = size.clamp(1.0, 512.0);
                let coverage_lut = bw_coverage_lut(force_bw, config.settings.dpi, em);
                for glyph in glyphs {
                    let key = GlyphKey {
                        face: font.id,
                        id: glyph.id,
                        size: (em * 16.0).round() as u16,
                        slant,
                    };
                    let mask = if glyph_cache.masks.contains_key(&key) {
                        glyph_cache.tick = glyph_cache.tick.wrapping_add(1);
                        let tick = glyph_cache.tick;
                        let entry = glyph_cache.masks.get_mut(&key).expect("cached glyph");
                        entry.last_used = tick;
                        &entry.mask
                    } else {
                        let parsed = match parsed_faces[font_index].as_ref() {
                            Some(parsed) => parsed,
                            None => match font.parsed() {
                                Some(parsed) => parsed_faces[font_index].insert(parsed),
                                None => continue,
                            },
                        };
                        let Some(mask) = glyph_cache.mask_parsed(parsed, key) else {
                            continue;
                        };
                        mask
                    };
                    let (x, y) = if *vertical {
                        (run.area.x + run.area.w * 0.5, run.area.y)
                    } else {
                        (run.area.x, run.area.y + em * 0.86)
                    };
                    let origin = (
                        (x + em * glyph.x).round() as i32,
                        (y + em * glyph.y).round() as i32,
                    );
                    let synth = WeightSynthesis::for_glyph(*weight, font.weight, em, force_bw);
                    if let Some(shadow) = shadow {
                        if !force_bw {
                            let center = (
                                origin.0 + shadow.x.round() as i32,
                                origin.1 + shadow.y.round() as i32,
                            );
                            let radius = (shadow.blur * 0.25).round() as i32;
                            canvas.mask(
                                mask,
                                center,
                                shadow.gray,
                                synth,
                                if radius == 0 { 255 } else { 128 },
                            );
                            if radius > 0 {
                                for (dx, dy) in
                                    [(radius, 0), (-radius, 0), (0, radius), (0, -radius)]
                                {
                                    canvas.mask(
                                        mask,
                                        (center.0 + dx, center.1 + dy),
                                        shadow.gray,
                                        synth,
                                        40,
                                    );
                                }
                            }
                        }
                    }
                    canvas.mask_with_lut(
                        mask,
                        origin,
                        effective_gray,
                        synth,
                        255,
                        coverage_lut.as_ref(),
                    );
                }
            }
            Content::Image(key) => match resources.images.decode(resources.book, key) {
                Ok(image) => canvas.picture(run.area, &image, options.invert_images),
                Err(error) if resources.book.is_cbz() => return Err(error),
                Err(_) => {}
            },
        }
    }
    Ok(())
}

fn median_positive_step(coords: &[f32], descending: bool) -> Option<f32> {
    if coords.len() < 2 {
        return None;
    }
    let mut gaps: Vec<f32> = coords
        .windows(2)
        .filter_map(|w| {
            let d = if descending { w[0] - w[1] } else { w[1] - w[0] };
            (d >= 4.0).then_some(d)
        })
        .collect();
    if gaps.is_empty() {
        return None;
    }
    gaps.sort_by(f32::total_cmp);
    Some(gaps[gaps.len() / 2])
}

/// Convert an `RgbaImage` onto a white background as an 8-bit grayscale buffer.
pub(crate) fn rgba_to_gray(image: &RgbaImage) -> (u32, u32, Vec<u8>) {
    let (w, h) = (image.width(), image.height());
    let mut out = Vec::with_capacity((w as usize).saturating_mul(h as usize));
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        let lum = (77 * u16::from(r) + 150 * u16::from(g) + 29 * u16::from(b)) >> 8;
        let gray = if a == 255 {
            lum as u8
        } else {
            let alpha = u16::from(a);
            ((255 * (255 - alpha) + lum * alpha + 127) / 255) as u8
        };
        out.push(gray);
    }
    (w, h, out)
}

/// Render a fixed-layout 8-bit grayscale source image into `buffer`, applying
/// optional horizontal half-spread slicing, automatic white-margin cropping,
/// and fit-mode proportional scaling. Returns the rendered artwork bounds in
/// `buffer` coordinates.
pub(crate) fn paint_fixed_gray(
    src_w: u32,
    src_h: u32,
    src_pixels: &[u8],
    half: FixedSpreadHalf,
    fit: FixedFitMode,
    auto_crop: bool,
    buffer: &mut GrayBuffer,
) -> Rect {
    buffer.fill(255);
    let dst_w = buffer.width();
    let dst_h = buffer.height();
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Rect::new(0, 0, 0, 0);
    }
    let sw = src_w as usize;
    let sh = src_h as usize;
    if src_pixels.len() < sw.saturating_mul(sh) {
        return Rect::new(0, 0, 0, 0);
    }

    // 1. Horizontal spread slice bounds in source pixel coordinates.
    let (mut sx0, mut sx1) = match half {
        FixedSpreadHalf::Full => (0usize, sw),
        FixedSpreadHalf::Left => (0usize, (sw / 2).max(1).min(sw)),
        FixedSpreadHalf::Right => ((sw / 2).min(sw.saturating_sub(1)), sw),
    };
    let (mut sy0, mut sy1) = (0usize, sh);

    // 2. Optional white-margin auto-crop within the selected slice.
    if auto_crop && sx1 > sx0 && sy1 > sy0 {
        const INK_THRESHOLD: u8 = 245;
        let cw = sx1 - sx0;
        let ch = sy1 - sy0;
        let mut row_counts = vec![0u32; ch];
        let mut col_counts = vec![0u32; cw];
        let mut total_dark = 0u64;
        for (ry, row_count) in row_counts.iter_mut().enumerate() {
            let row = &src_pixels[(sy0 + ry) * sw + sx0..(sy0 + ry) * sw + sx1];
            let mut rc = 0u32;
            for (rx, &px) in row.iter().enumerate() {
                if px < INK_THRESHOLD {
                    rc += 1;
                    col_counts[rx] += 1;
                }
            }
            *row_count = rc;
            total_dark += u64::from(rc);
        }
        if total_dark > 0 {
            let min_hits = if total_dark >= 16 { 2 } else { 1 };
            let find = |counts: &[u32], thresh: u32| -> Option<(usize, usize)> {
                let first = counts.iter().position(|&c| c >= thresh)?;
                let last = counts.iter().rposition(|&c| c >= thresh)?;
                Some((first, last))
            };
            if let (Some((ry0, ry1)), Some((rx0, rx1))) = (
                find(&row_counts, min_hits).or_else(|| find(&row_counts, 1)),
                find(&col_counts, min_hits).or_else(|| find(&col_counts, 1)),
            ) {
                let pad_x = ((cw as f32 * 0.02).round() as usize).max(2);
                let pad_y = ((ch as f32 * 0.02).round() as usize).max(2);
                let nx0 = sx0 + rx0.saturating_sub(pad_x);
                let ny0 = sy0 + ry0.saturating_sub(pad_y);
                let nx1 = (sx0 + rx1 + 1 + pad_x).min(sx1);
                let ny1 = (sy0 + ry1 + 1 + pad_y).min(sy1);
                if nx1 > nx0 && ny1 > ny0 {
                    sx0 = nx0;
                    sy0 = ny0;
                    sx1 = nx1;
                    sy1 = ny1;
                }
            }
        }
    }

    let cw = (sx1 - sx0) as f32;
    let ch = (sy1 - sy0) as f32;
    let vp_w = dst_w as f32;
    let vp_h = dst_h as f32;
    let scale = match fit {
        FixedFitMode::FitPage => (vp_w / cw).min(vp_h / ch),
        FixedFitMode::FitWidth => vp_w / cw,
        FixedFitMode::FitHeight => vp_h / ch,
    };
    let out_w = (cw * scale).round().max(1.0) as i32;
    let out_h = (ch * scale).round().max(1.0) as i32;
    let ox = (dst_w as i32 - out_w) / 2;
    let oy = match fit {
        FixedFitMode::FitWidth if out_h > dst_h as i32 => 0,
        _ => (dst_h as i32 - out_h) / 2,
    };

    let clip_x0 = ox.max(0);
    let clip_y0 = oy.max(0);
    let clip_x1 = (ox + out_w).min(dst_w as i32);
    let clip_y1 = (oy + out_h).min(dst_h as i32);
    if clip_x1 <= clip_x0 || clip_y1 <= clip_y0 {
        return Rect::new(0, 0, 0, 0);
    }

    let stride = dst_w as usize;
    let dst = buffer.pixels_mut();
    let src_cw = (sx1 - sx0) as f32;
    let src_ch = (sy1 - sy0) as f32;
    for y in clip_y0..clip_y1 {
        let fy = ((y - oy) as f32 + 0.5) * src_ch / (out_h as f32) - 0.5;
        let fy = fy.clamp(0.0, (src_ch - 1.0).max(0.0));
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min((sy1 - sy0).saturating_sub(1));
        let wy = fy - y0 as f32;
        let row0 = (sy0 + y0) * sw + sx0;
        let row1 = (sy0 + y1) * sw + sx0;
        let dst_row = y as usize * stride;
        for x in clip_x0..clip_x1 {
            let fx = ((x - ox) as f32 + 0.5) * src_cw / (out_w as f32) - 0.5;
            let fx = fx.clamp(0.0, (src_cw - 1.0).max(0.0));
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min((sx1 - sx0).saturating_sub(1));
            let wx = fx - x0 as f32;
            let p00 = f32::from(src_pixels[row0 + x0]);
            let p10 = f32::from(src_pixels[row0 + x1]);
            let p01 = f32::from(src_pixels[row1 + x0]);
            let p11 = f32::from(src_pixels[row1 + x1]);
            let top = p00 + (p10 - p00) * wx;
            let bot = p01 + (p11 - p01) * wx;
            dst[dst_row + x as usize] = (top + (bot - top) * wy).round().clamp(0.0, 255.0) as u8;
        }
    }

    Rect::new(clip_x0, clip_y0, clip_x1 - clip_x0, clip_y1 - clip_y0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fonts::{BookFonts, FontSource},
        FontRegistry,
    };
    use image::{DynamicImage, ImageFormat, Rgba};

    #[test]
    fn decoded_images_and_dimensions_stay_bounded_during_sequential_access() {
        // Each image is just over half of the decoded cache budget.
        let mut png = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(1100, 1000, Rgba([1, 2, 3, 255])))
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        let images = ImageStore::default();
        let assets = (0..8)
            .map(|i| (format!("page{i}.png"), bytes.clone()))
            .collect();
        let book = Book::html_parts(
            String::new(),
            String::new(),
            Vec::new(),
            assets,
            Vec::new(),
            Vec::new(),
        );
        let mut previous = None::<std::sync::Weak<RgbaImage>>;
        for i in 0..8 {
            let key = format!("page{i}.png");
            assert_eq!(images.dimensions(&book, &key), Some((1100, 1000)));
            let decoded = images.decode(&book, &key).unwrap();
            assert!(Arc::ptr_eq(&decoded, &images.decode(&book, &key).unwrap()));
            assert!(previous
                .as_ref()
                .and_then(std::sync::Weak::upgrade)
                .is_none());
            previous = Some(Arc::downgrade(&decoded));
            let state = images.0.lock().unwrap();
            assert_eq!(state.decoded.len(), 1);
            assert_eq!(state.decoded_bytes, decoded.as_raw().len());
            assert!(state.decoded_bytes <= IMAGE_CACHE_BYTES);
        }
        for i in 0..IMAGE_DIMENSIONS_ENTRIES * 3 {
            assert_eq!(images.dimensions(&book, &format!("missing-{i}")), None);
            assert!(images.0.lock().unwrap().dimensions.len() <= IMAGE_DIMENSIONS_ENTRIES);
        }
        let long = "x".repeat(IMAGE_CACHE_KEY_BYTES + 1);
        assert_eq!(images.dimensions(&book, &long), None);
        assert!(!images.0.lock().unwrap().dimensions.contains_key(&long));
    }

    #[test]
    fn glyph_mask_budget_reclaims_space_under_large_size_churn() {
        let temp = tempfile::tempdir().unwrap();
        let font = temp.path().join("reader.ttf");
        std::fs::write(&font, include_bytes!("../tests/fixtures/ReaderBase.ttf")).unwrap();
        let mut registry = FontRegistry::empty();
        registry
            .register_font_file(font, 0, Some("Reader"))
            .unwrap();
        let fonts = BookFonts::new(Arc::new(registry));
        let book = Book::html_parts(
            String::new(),
            String::new(),
            Vec::new(),
            HashMap::new(),
            Vec::new(),
            Vec::new(),
        );
        let face = fonts.face(&FontSource::Registered(0), &book).unwrap();
        let id = face.parsed().unwrap().glyph_index('A').unwrap().0;
        let mut cache = GlyphCache::default();
        let mut previous = 0;
        let mut evictions = 0;
        for size in 450..=650 {
            let key = GlyphKey {
                face: face.id,
                id,
                size: size * 16,
                slant: false,
            };
            assert!(cache.mask(&face, key).is_some());
            assert!(cache.bytes > 0 && cache.bytes <= GLYPH_CACHE_BYTES);
            assert!(cache.masks.len() <= GLYPH_CACHE_ENTRIES);
            evictions += usize::from(cache.bytes < previous);
            previous = cache.bytes;
        }
        assert!(evictions > 0);
    }

    #[test]
    fn cff_cjk_glyphs_have_no_edge_bleed_or_black_blocks() {
        for fixture in [
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/NotoSansSC-subset.otf"
            ),
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/SourceHanSerifCN-subset.otf"
            ),
        ] {
            let bytes = std::fs::read(fixture).expect("read CFF CJK fixture");
            let face = ttf_parser::Face::parse(&bytes, 0).expect("parse CFF CJK fixture");
            let glyph_count = face.number_of_glyphs();
            let mut checked = 0usize;
            for gid in 1..glyph_count {
                if face.glyph_bounding_box(ttf_parser::GlyphId(gid)).is_none() {
                    continue;
                }
                for &size in &[16.0_f32, 20.0, 25.0, 30.0, 36.0, 40.0, 50.0, 64.0] {
                    for italic in [false, true] {
                        let mask = rasterize_parsed(&face, gid, size, italic)
                            .expect("glyph with bounding box should rasterize");
                        assert!(mask.width >= 4 && mask.height >= 4);
                        for x in 0..mask.width {
                            assert_eq!(
                                mask.pixels[x], 0,
                                "top border bleed gid={gid} size={size} italic={italic}"
                            );
                            assert_eq!(
                                mask.pixels[(mask.height - 1) * mask.width + x],
                                0,
                                "bottom border bleed gid={gid} size={size} italic={italic}"
                            );
                        }
                        for y in 0..mask.height {
                            assert_eq!(
                                mask.pixels[y * mask.width],
                                0,
                                "left border bleed gid={gid} size={size} italic={italic}"
                            );
                            assert_eq!(
                                mask.pixels[y * mask.width + (mask.width - 1)],
                                0,
                                "right border bleed gid={gid} size={size} italic={italic}"
                            );
                        }
                        assert!(
                            mask.pixels.iter().any(|&p| p > 0),
                            "empty glyph ink gid={gid} size={size} italic={italic}"
                        );
                        checked += 1;
                    }
                }
            }
            assert!(checked > 0);
        }
    }

    #[test]
    fn weight_synthesis_monotonically_increases_ink_coverage() {
        let em = 36.0_f32;
        let weights = [400u16, 500, 600, 700, 800];
        let synths: Vec<WeightSynthesis> = weights
            .iter()
            .map(|&w| WeightSynthesis::for_glyph(w, 400, em, false))
            .collect();

        // Check expected px_x progression at 300 DPI reading size (em = 36px).
        assert_eq!(synths[0].px_x, 0.0);
        assert!(synths[1].px_x >= 0.65, "500 px_x={}", synths[1].px_x);
        assert!(
            (1.40..=1.65).contains(&synths[2].px_x),
            "600 px_x={}",
            synths[2].px_x
        );
        assert!(
            (2.10..=2.40).contains(&synths[3].px_x),
            "700 px_x={}",
            synths[3].px_x
        );
        assert!(
            (2.70..=3.00).contains(&synths[4].px_x),
            "800 px_x={}",
            synths[4].px_x
        );

        // Rasterize a real glyph and verify actual ink coverage increases monotonically.
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/NotoSansSC-subset.otf"
        );
        let bytes = std::fs::read(fixture).expect("read NotoSansSC-subset.otf");
        let face = ttf_parser::Face::parse(&bytes, 0).expect("parse fixture");
        let gid = (1..face.number_of_glyphs())
            .find(|&g| face.glyph_bounding_box(ttf_parser::GlyphId(g)).is_some())
            .expect("at least one glyph");
        let mask = rasterize_parsed(&face, gid, em, false).expect("rasterize glyph");

        let mut inks = Vec::new();
        for synth in &synths {
            let mut buf = GrayBuffer::filled(64, 64, 255);
            {
                let mut canvas = Canvas::new(&mut buf);
                canvas.mask(&mask, (8, 8), 0, *synth, 255);
            }
            let ink: u64 = buf.pixels().iter().map(|&p| u64::from(255 - p)).sum();
            inks.push(ink);
        }
        for pair in inks.windows(2) {
            assert!(
                pair[1] > pair[0],
                "ink coverage must strictly increase: {inks:?}"
            );
        }
        // 700 bold should add substantial ink over 400 regular without solid-black blobbing.
        assert!(
            inks[3] * 100 > inks[0] * 120,
            "700 bold ink ({}) should be >20% heavier than 400 ({})",
            inks[3],
            inks[0]
        );
    }

    #[test]
    fn generate_bold_comparison_png() {
        let font_candidates = [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ];
        let Some(font_path) = font_candidates
            .iter()
            .find(|p| std::path::Path::new(p).exists())
        else {
            // Skip visual artifact generation on hosts without macOS CJK system fonts.
            return;
        };
        let bytes = std::fs::read(font_path).expect("read system CJK font");
        let face = ttf_parser::Face::parse(&bytes, 0).expect("parse system CJK font");

        let width = 1200u32;
        let row_h = 84u32;
        let rows: [(&str, u16); 7] = [
            ("400 Regular  ", 400),
            ("500 Medium   ", 500),
            ("600 SemiBold ", 600),
            ("700 Bold     ", 700),
            ("800 ExtraBold", 800),
            ("<b> tag (700)", 700),
            ("<strong>(700)", 700),
        ];
        let height = 60 + row_h * rows.len() as u32;
        let mut buf = GrayBuffer::filled(width, height, 255);
        let em = 36.0_f32;
        let sample = "墨阅繁饕赢 人工智能排版测试  The quick brown fox 12345";
        let units_per_em = f32::from(face.units_per_em());
        let scale = em / units_per_em;

        for (idx, (label, weight)) in rows.iter().enumerate() {
            let baseline_y = 64 + (idx as i32) * (row_h as i32);
            // Draw row label at weight 400.
            let mut pen_x = 24.0_f32;
            let label_synth = WeightSynthesis::for_glyph(400, 400, 22.0, false);
            let label_scale = 22.0 / units_per_em;
            for ch in label.chars() {
                if let Some(gid) = face.glyph_index(ch) {
                    if let Some(mask) = rasterize_parsed(&face, gid.0, 22.0, false) {
                        let mut canvas = Canvas::new(&mut buf);
                        canvas.mask(
                            &mask,
                            (pen_x.round() as i32, baseline_y),
                            0,
                            label_synth,
                            255,
                        );
                    }
                    let adv = face.glyph_hor_advance(gid).unwrap_or(500) as f32 * label_scale;
                    pen_x += adv;
                }
            }
            // Draw sample text with target WeightSynthesis.
            let synth = WeightSynthesis::for_glyph(*weight, 400, em, false);
            pen_x = 210.0_f32;
            for ch in sample.chars() {
                if let Some(gid) = face.glyph_index(ch) {
                    if let Some(mask) = rasterize_parsed(&face, gid.0, em, false) {
                        let mut canvas = Canvas::new(&mut buf);
                        canvas.mask(&mask, (pen_x.round() as i32, baseline_y), 0, synth, 255);
                    }
                    let adv = face.glyph_hor_advance(gid).unwrap_or(500) as f32 * scale;
                    pen_x += adv;
                }
            }
        }

        let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../docs/tasks/FIX-20261212-BOLD-AND-DICT-UX/artifacts");
        std::fs::create_dir_all(&out_dir).expect("create artifacts dir");
        let out_path = out_dir.join("bold_comparison.png");
        let img = image::GrayImage::from_raw(width, height, buf.pixels().to_vec())
            .expect("create GrayImage");
        img.save(&out_path).expect("save bold_comparison.png");
        assert!(
            std::fs::metadata(&out_path).expect("stat png").len() > 0,
            "bold_comparison.png must be non-empty"
        );
    }
}
