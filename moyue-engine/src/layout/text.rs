use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;

use super::{Area, Content, Glyph, Position, Resources, Run};
use crate::css::{FontFace, Style};
use crate::fonts::{Face, FontSource, SharedFace};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Floating {
    Element(usize),
    Initial,
}

pub(super) struct Atom {
    pub(super) run: Run,
    pub(super) glue_left: bool,
    pub(super) ruby_offset: Option<f32>,
    pub(super) extra_width: f32,
    pub(super) raise: f32,
    pub(super) floating: Option<Floating>,
    pub(super) graphic: Option<Box<super::graphics::Graphic>>,
}

impl Atom {
    pub(super) fn value(&self) -> &str {
        match &self.run.content {
            Content::Image(_) => "",
            Content::Text { value, .. } => value,
        }
    }

    pub(super) fn space(&self) -> bool {
        !self.value().is_empty() && self.value().chars().all(char::is_whitespace)
    }
}

#[derive(Clone)]
struct Shape {
    face: Option<u32>,
    glyphs: Vec<Glyph>,
    width: f32,
}

#[derive(Hash, PartialEq, Eq)]
struct StackCacheKey {
    families: Vec<String>,
    weight: u16,
    italic: bool,
    cjk: bool,
}

#[derive(Default)]
pub(super) struct TextLayout {
    pub(super) fonts: Vec<FontSource>,
    stacks: Vec<Vec<FontSource>>,
    stack_ids: HashMap<Vec<FontSource>, u32>,
    style_stacks: HashMap<StackCacheKey, u32>,
    loaded_faces: HashMap<FontSource, Option<SharedFace>>,
    shapes: HashMap<(u32, bool), HashMap<String, Shape>>,
    shape_entries: usize,
}

pub(crate) fn cjk(c: char) -> bool {
    matches!(c,
        '\u{2e80}'..='\u{a4cf}' | '\u{f900}'..='\u{faff}' |
        '\u{20000}'..='\u{323af}' | '\u{ff00}'..='\u{ffef}' |
        '\u{ac00}'..='\u{d7af}'
    )
}

pub(super) fn no_line_start(c: char) -> bool {
    "，。？！：；、）】》〉」』〕”’…—％．！？,.!?;:%)]}".contains(c)
}

pub(super) fn no_line_end(c: char) -> bool {
    "（【《〈「『〔“‘([{".contains(c)
}

fn is_ascii_open_bracket(c: char) -> bool {
    matches!(c, '(' | '[' | '{')
}

fn is_ascii_close_bracket(c: char) -> bool {
    matches!(c, ')' | ']' | '}')
}

/// Only left-half fullwidth stop/pause marks should be lightly compressed;
/// CJK brackets (`（）「」『』【】《》〈〉〔〕`) keep full advance so their glyphs
/// never overlap or crowd adjacent Hanzi.
fn is_squeezable_cjk_stop(c: char) -> bool {
    matches!(c, '，' | '。' | '、' | '：' | '；' | '．')
}

pub(super) fn boundary_space(previous: &Atom, next: &Atom) -> bool {
    let left = previous.value().chars().next_back();
    let right = next.value().chars().next();
    match (left, right) {
        (Some(l), Some(r)) => {
            let cjk_latin = !no_line_end(l)
                && !no_line_start(l)
                && ((cjk(l) && r.is_ascii_alphanumeric()) || (l.is_ascii_alphanumeric() && cjk(r)));
            let cjk_ascii_bracket = (cjk(l)
                && !no_line_end(l)
                && !no_line_start(l)
                && is_ascii_open_bracket(r))
                || (is_ascii_close_bracket(l) && cjk(r) && !no_line_end(r) && !no_line_start(r));
            cjk_latin || cjk_ascii_bracket
        }
        _ => false,
    }
}

pub(super) fn break_eligible(previous: &Atom, next: &Atom, fine: bool) -> bool {
    if next.glue_left || next.ruby_offset.is_some() {
        return false;
    }
    let left = previous.value().chars().next_back();
    let right = next.value().chars().next();
    !fine || (!left.is_some_and(no_line_end) && !right.is_some_and(no_line_start))
}

pub(super) fn allow_break(previous: &Atom, next: &Atom, fine: bool) -> bool {
    if !break_eligible(previous, next, fine) {
        return false;
    }
    let left = previous.value().chars().next_back();
    let right = next.value().chars().next();
    previous.ruby_offset.is_some()
        || previous.space()
        || next.space()
        || previous.value().is_empty()
        || next.value().is_empty()
        || left.is_some_and(|c| cjk(c) || c == '-')
        || right.is_some_and(cjk)
        || left.zip(right).is_some_and(|(l, r)| {
            let mut pair = String::with_capacity(8);
            pair.push(l);
            pair.push(r);
            let can_break =
                unicode_linebreak::linebreaks(&pair).any(|(offset, _)| offset == l.len_utf8());
            can_break
        })
}

pub(super) struct TextContext<'a> {
    pub(super) resources: &'a Resources<'a>,
    pub(super) settings: &'a inkread_engine::LayoutSettings,
    pub(super) faces: &'a [FontFace],
    pub(super) initial: Option<&'a Style>,
}

impl TextLayout {
    fn stack_id(&mut self, ctx: &TextContext<'_>, style: &Style, cjk: bool) -> u32 {
        let key = StackCacheKey {
            families: style.families.clone(),
            weight: style.weight,
            italic: style.italic,
            cjk,
        };
        if let Some(&id) = self.style_stacks.get(&key) {
            return id;
        }
        let stack = ctx
            .resources
            .fonts
            .stack(style, ctx.settings, ctx.faces, cjk);
        let id = if let Some(&id) = self.stack_ids.get(&stack) {
            id
        } else {
            let id = self.stacks.len() as u32;
            self.stack_ids.insert(stack.clone(), id);
            self.stacks.push(stack);
            id
        };
        if self.style_stacks.len() < 1024 {
            self.style_stacks.insert(key, id);
        }
        id
    }

    fn load_face(&mut self, ctx: &TextContext<'_>, source: &FontSource) -> Option<SharedFace> {
        if let Some(cached) = self.loaded_faces.get(source) {
            return cached.clone();
        }
        let face = ctx.resources.fonts.face(source, ctx.resources.book);
        if self.loaded_faces.len() < 256 {
            self.loaded_faces.insert(source.clone(), face.clone());
        }
        face
    }

    pub(super) fn append(
        &mut self,
        ctx: &TextContext<'_>,
        value: &str,
        style: &Style,
        node: u32,
        href: Option<u32>,
        atoms: &mut Vec<Atom>,
    ) {
        let mut latin_stack = None;
        let mut cjk_stack = None;
        let mut cjk_warmed = false;
        let mut chunks = value.graphemes(true).peekable();
        let mut offset = 0;
        while let Some(grapheme) = chunks.next() {
            let mut word = grapheme.to_owned();
            let first = grapheme.chars().next().unwrap_or(' ');
            let is_word = |value: &str| {
                value
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() && !cjk(c))
            };
            let initial = ctx
                .initial
                .filter(|_| atoms.is_empty() && !first.is_whitespace());
            if initial.is_some() && no_line_end(first) {
                while let Some(next) =
                    chunks.next_if(|next| next.chars().next().is_some_and(|c| !c.is_whitespace()))
                {
                    word.push_str(next);
                    if !next.chars().next().is_some_and(no_line_end) {
                        break;
                    }
                }
            }
            if !style.vertical && is_word(grapheme) && initial.is_none() {
                while chunks.peek().is_some_and(|chunk| is_word(chunk)) {
                    if let Some(chunk) = chunks.next() {
                        word.push_str(chunk);
                    }
                }
            }
            let length = word.chars().count() as u32;
            let position = Position { node, offset };
            offset += length;
            if first.is_whitespace() {
                if !style.preserve_space && atoms.last().is_none_or(Atom::space) {
                    continue;
                }
                if !style.preserve_space || !matches!(first, '\n' | '\r' | '\t') {
                    word.replace_range(.., " ");
                }
            }
            let is_cjk = cjk(first);
            let active_style = initial.unwrap_or(style);
            let stack_id = if initial.is_some() {
                self.stack_id(ctx, active_style, is_cjk)
            } else if is_cjk {
                *cjk_stack.get_or_insert_with(|| self.stack_id(ctx, active_style, true))
            } else {
                *latin_stack.get_or_insert_with(|| self.stack_id(ctx, active_style, false))
            };
            // Warm the primary face's single-char metric cache once per paragraph on first CJK miss,
            // avoiding repeated ttf_parser::Face::parse calls on large CFF/OTF CJK fonts.
            if is_cjk
                && !active_style.vertical
                && !cjk_warmed
                && self
                    .shapes
                    .get(&(stack_id, false))
                    .and_then(|map| map.get(&word))
                    .is_none()
            {
                cjk_warmed = true;
                if let Some(source) = self.stacks[stack_id as usize].first().cloned() {
                    if let Some(face) = self.load_face(ctx, &source) {
                        face.warm_chars(value.chars().filter(|&c| cjk(c)));
                    }
                }
            }
            let mut shape = self.shape(ctx, stack_id, &word, active_style.vertical);
            let size = active_style.size.clamp(1.0, 512.0);
            if ctx.settings.fine_typesetting
                && !active_style.vertical
                && is_cjk
                && is_squeezable_cjk_stop(first)
            {
                shape.width *= 0.7;
            }
            let spacing = if active_style.vertical {
                0.0
            } else {
                active_style.letter_spacing
            };
            if spacing != 0.0 {
                // Shape with normal kerning, then distribute spacing at grapheme boundaries.
                let grapheme_count = word.graphemes(true).count();
                let em_spacing = spacing / size;
                for (i, glyph) in shape.glyphs.iter_mut().enumerate() {
                    glyph.x += i.min(grapheme_count.saturating_sub(1)) as f32 * em_spacing;
                }
                shape.width = (shape.width + grapheme_count as f32 * em_spacing).max(0.0);
            }
            let width = if word == "\t" {
                size * 2.0
            } else {
                shape.width * size
            };
            atoms.push(Atom {
                run: Run {
                    position,
                    length,
                    href,
                    area: Area {
                        w: width,
                        h: size,
                        ..Area::default()
                    },
                    content: Content::Text {
                        value: word,
                        face: shape.face,
                        glyphs: shape.glyphs,
                        size,
                        gray: active_style.color,
                        shadow: active_style.text_shadow,
                        weight: active_style.weight,
                        italic: active_style.italic,
                        vertical: active_style.vertical,
                    },
                },
                glue_left: false,
                ruby_offset: None,
                extra_width: 0.0,
                raise: 0.0,
                graphic: None,
                floating: initial
                    .filter(|style| style.float != crate::css::Float::None)
                    .map(|_| Floating::Initial),
            });
        }
    }

    pub(super) fn ink_bounds(&self, run: &Run, resources: &Resources<'_>) -> Option<[f32; 4]> {
        let Content::Text {
            face: Some(face),
            glyphs,
            size,
            italic,
            weight,
            ..
        } = &run.content
        else {
            return None;
        };
        let face = resources
            .fonts
            .face(self.fonts.get(*face as usize)?, resources.book)?;
        let font = face.parsed()?;
        let scale = *size / f32::from(font.units_per_em());
        let slant = if *italic && !face.italic { 0.20 } else { 0.0 };
        let delta = i32::from(*weight) - i32::from(face.weight);
        let (spread_x, spread_y) = if delta >= 50 {
            let px_x = (*size * delta as f32 / 12_000.0).clamp(0.45, 3.0);
            let px_y = (px_x * 0.65).clamp(0.30, 2.0);
            (px_x.ceil().clamp(1.0, 3.0), px_y.ceil().clamp(1.0, 2.0))
        } else {
            (0.0, 0.0)
        };
        glyphs
            .iter()
            .filter_map(|glyph| {
                let bounds = font.glyph_bounding_box(ttf_parser::GlyphId(glyph.id))?;
                let x = glyph.x * size;
                let y = (0.86 + glyph.y) * size;
                Some([
                    x + (f32::from(bounds.x_min) + f32::from(bounds.y_min) * slant) * scale,
                    y - f32::from(bounds.y_max) * scale,
                    x + (f32::from(bounds.x_max) + f32::from(bounds.y_max) * slant) * scale
                        + spread_x,
                    y - f32::from(bounds.y_min) * scale + spread_y,
                ])
            })
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
    }

    fn shape(
        &mut self,
        ctx: &TextContext<'_>,
        stack_id: u32,
        value: &str,
        vertical: bool,
    ) -> Shape {
        if let Some(shape) = self
            .shapes
            .get(&(stack_id, vertical))
            .and_then(|map| map.get(value))
        {
            return shape.clone();
        }
        let mut chars = value.chars();
        let single_char = match (chars.next(), chars.next()) {
            (Some(c), None) if !vertical && !c.is_control() && c != '\u{200d}' => Some(c),
            _ => None,
        };
        let shaped = vertical || ctx.settings.fine_typesetting && value.chars().count() > 1;
        let mut shape = Shape {
            face: None,
            glyphs: Vec::new(),
            width: if value.chars().all(char::is_whitespace) {
                0.30
            } else {
                value
                    .graphemes(true)
                    .map(|g| {
                        if g.chars().next().is_some_and(cjk) {
                            1.0
                        } else {
                            0.58
                        }
                    })
                    .sum()
            },
        };
        let stack_len = self.stacks[stack_id as usize].len();
        let mut matched = None;
        for index in 0..stack_len {
            let source = self.stacks[stack_id as usize][index].clone();
            let Some(face) = self.load_face(ctx, &source) else {
                continue;
            };
            if let Some(c) = single_char {
                if let Some((glyph_id, advance)) = face.lookup_or_warm_char(c) {
                    matched = Some((
                        source,
                        vec![crate::fonts::ShapedGlyph {
                            id: glyph_id,
                            advance,
                            x: 0.0,
                            y: 0.0,
                        }],
                    ));
                    break;
                }
                continue;
            }
            if let Some(parsed) = face.parsed() {
                if Face::supports_parsed(&parsed, value) {
                    let glyphs = if shaped {
                        face.shape(value, vertical)
                    } else {
                        Face::simple_parsed(&parsed, value)
                    };
                    matched = Some((source, glyphs));
                    break;
                }
            }
        }
        if let Some((source, glyphs)) = matched {
            if !glyphs.is_empty() {
                let index = self
                    .fonts
                    .iter()
                    .position(|entry| entry == &source)
                    .unwrap_or_else(|| {
                        self.fonts.push(source);
                        self.fonts.len() - 1
                    });
                shape.face = Some(index as u32);
                shape.width = 0.0;
                for glyph in glyphs {
                    shape.glyphs.push(Glyph {
                        id: glyph.id,
                        x: if vertical {
                            glyph.x
                        } else {
                            shape.width + glyph.x
                        },
                        y: if vertical {
                            shape.width - glyph.y
                        } else {
                            -glyph.y
                        },
                    });
                    shape.width += glyph.advance;
                }
            }
        }
        // Cap the transient cache for chapters with large unique vocabularies.
        if self.shape_entries < 4096 {
            self.shapes
                .entry((stack_id, vertical))
                .or_default()
                .insert(value.to_owned(), shape.clone());
            self.shape_entries += 1;
        }
        shape
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;
    use std::sync::Arc;

    use inkread_engine::{LayoutSettings, Margins};

    use super::*;
    use crate::fonts::{BookFonts, FontRegistry};
    use crate::format::Book;
    use crate::layout::{self, Config, Generation};
    use crate::render::ImageStore;

    #[test]
    fn cjk_and_ascii_brackets_preserve_clear_spacing_without_overlap() {
        let mut fonts = FontRegistry::default();
        fonts
            .register_font(
                include_bytes!("../../tests/fixtures/NotoSansSC-subset.otf").to_vec(),
                0,
                Some("Noto Sans SC"),
            )
            .unwrap();
        let fonts = BookFonts::new(Arc::new(fonts));
        let images = ImageStore::default();
        let font_size = 40u32;
        let settings = LayoutSettings {
            font_size_px: font_size,
            line_spacing_percent: 160,
            fine_typesetting: true,
            margins: Margins {
                left: 20,
                right: 20,
                top: 20,
                bottom: 20,
            },
            ..LayoutSettings::default()
        };
        let config = Config {
            settings: settings.clone(),
            size: (1200, 800),
            reader_css_defaults: false,
            script: crate::ScriptConversion::None,
        };
        let generation = AtomicU64::new(0);
        let gen = Generation {
            value: 0,
            current: &generation,
        };

        let cjk_pairs = [
            ('（', '）'),
            ('「', '」'),
            ('『', '』'),
            ('【', '】'),
            ('《', '》'),
            ('〈', '〉'),
            ('〔', '〕'),
        ];
        let min_bracket_width = font_size as f32 * 0.90;
        for (open, close) in cjk_pairs {
            let html =
                format!(r#"<p style="margin:0;text-indent:0">测试{open}正文{close}世界</p>"#);
            let book = Book::html_parts(
                String::new(),
                String::new(),
                vec![("chapter.html".to_owned(), html)],
                HashMap::new(),
                Vec::new(),
                Vec::new(),
            );
            let resources = Resources {
                book: &book,
                fonts: &fonts,
                images: &images,
            };
            let layout = layout::chapter(&resources, &config, 0, gen).unwrap();
            let text_runs: Vec<_> = layout.pages[0]
                .runs
                .iter()
                .filter_map(|run| match &run.content {
                    Content::Text { value, .. } => Some((value.as_str(), run)),
                    Content::Image(_) => None,
                })
                .collect();
            assert_eq!(
                text_runs.len(),
                8,
                "expected 8 runs for 测试{open}正文{close}世界"
            );
            let prev = text_runs[1].1;
            let open_run = text_runs[2].1;
            let inside_first = text_runs[3].1;
            let inside_last = text_runs[4].1;
            let close_run = text_runs[5].1;
            let after = text_runs[6].1;

            // Brackets must NOT be aggressively squeezed to 0.7em.
            assert!(
                open_run.area.w >= min_bracket_width,
                "opening bracket {open} width {} was squeezed below {min_bracket_width}",
                open_run.area.w
            );
            assert!(
                close_run.area.w >= min_bracket_width,
                "closing bracket {close} width {} was squeezed below {min_bracket_width}",
                close_run.area.w
            );
            // Adjacent run areas must never overlap.
            assert!(open_run.area.x >= prev.area.x + prev.area.w - 0.01);
            assert!(inside_first.area.x >= open_run.area.x + open_run.area.w - 0.01);
            assert!(close_run.area.x >= inside_last.area.x + inside_last.area.w - 0.01);
            assert!(after.area.x >= close_run.area.x + close_run.area.w - 0.01);

            // When real glyph outlines are available from host/registered fonts, verify ink bounds
            // also have strict positive horizontal clearance (zero overlap or sticking).
            let probe = TextLayout {
                fonts: layout.fonts.clone(),
                ..TextLayout::default()
            };
            if let (Some(open_ink), Some(next_ink)) = (
                probe.ink_bounds(open_run, &resources),
                probe.ink_bounds(inside_first, &resources),
            ) {
                let open_ink_right = open_run.area.x + open_ink[2];
                let next_ink_left = inside_first.area.x + next_ink[0];
                assert!(
                    next_ink_left > open_ink_right,
                    "opening bracket {open} ink ({open_ink_right}) overlaps/sticks to next Hanzi ({next_ink_left})"
                );
            }
            if let (Some(close_ink), Some(after_ink)) = (
                probe.ink_bounds(close_run, &resources),
                probe.ink_bounds(after, &resources),
            ) {
                let close_ink_right = close_run.area.x + close_ink[2];
                let after_ink_left = after.area.x + after_ink[0];
                assert!(
                    after_ink_left > close_ink_right + font_size as f32 * 0.12,
                    "closing bracket {close} ink ({close_ink_right}) too close to following Hanzi ({after_ink_left})"
                );
            }
        }

        // Verify English/ASCII brackets adjacent to Hanzi get natural outside breathing space in fine mode.
        let mut legacy_config = config.clone();
        legacy_config.settings.fine_typesetting = false;
        for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
            let html =
                format!(r#"<p style="margin:0;text-indent:0">测试{open}正文{close}世界</p>"#);
            let book = Book::html_parts(
                String::new(),
                String::new(),
                vec![("chapter.html".to_owned(), html)],
                HashMap::new(),
                Vec::new(),
                Vec::new(),
            );
            let resources = Resources {
                book: &book,
                fonts: &fonts,
                images: &images,
            };
            let fine_layout = layout::chapter(&resources, &config, 0, gen).unwrap();
            let legacy_layout = layout::chapter(&resources, &legacy_config, 0, gen).unwrap();
            fn extract(layout: &layout::ChapterLayout) -> Vec<(&str, Area)> {
                layout.pages[0]
                    .runs
                    .iter()
                    .filter_map(|run| match &run.content {
                        Content::Text { value, .. } => Some((value.as_str(), run.area)),
                        Content::Image(_) => None,
                    })
                    .collect()
            }
            let fine_runs = extract(&fine_layout);
            let legacy_runs = extract(&legacy_layout);
            assert_eq!(fine_runs.len(), 8);
            assert_eq!(legacy_runs.len(), 8);
            let fine_before_gap = fine_runs[2].1.x - (fine_runs[1].1.x + fine_runs[1].1.w);
            let fine_after_gap = fine_runs[6].1.x - (fine_runs[5].1.x + fine_runs[5].1.w);
            assert!(
                fine_before_gap > 1.0,
                "ASCII {open} should have outside breathing gap after Hanzi, got {fine_before_gap}"
            );
            assert!(
                fine_after_gap > 1.0,
                "ASCII {close} should have outside breathing gap before Hanzi, got {fine_after_gap}"
            );
            assert!(fine_runs[6].1.x > legacy_runs[6].1.x);
        }
    }
}
