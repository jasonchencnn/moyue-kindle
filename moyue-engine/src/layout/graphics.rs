use super::text::{TextContext, TextLayout};
use super::{Area, Content, Decoration, Run};
use crate::css::{Style, Styles, MAX_LENGTH_PX};
use crate::dom::{Dom, Node};

/// Primitives in the local coordinate system of an inline graphic.
#[derive(Default)]
pub(super) struct Graphic {
    pub(super) width: f32,
    pub(super) height: f32,
    baseline: f32,
    pub(super) boxes: Vec<Decoration>,
    pub(super) runs: Vec<Run>,
}

impl Graphic {
    pub(super) fn place(&mut self, x: f32, y: f32, scale: f32) {
        let transform = |area: &mut Area| {
            area.x = x + area.x * scale;
            area.y = y + area.y * scale;
            area.w *= scale;
            area.h *= scale;
        };
        for shape in &mut self.boxes {
            transform(&mut shape.area);
            shape.radius *= scale;
        }
        for run in &mut self.runs {
            transform(&mut run.area);
            if let Content::Text { size, shadow, .. } = &mut run.content {
                *size *= scale;
                if let Some(shadow) = shadow {
                    shadow.scale(scale);
                }
            }
        }
    }

    fn append(&mut self, mut item: Self, x: f32, y: f32) {
        item.place(x, y, 1.0);
        self.boxes.append(&mut item.boxes);
        self.runs.append(&mut item.runs);
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, gray: u8, radius: f32) {
        if w > 0.0 && h > 0.0 {
            self.boxes.push(Decoration {
                area: Area { x, y, w, h },
                background: Some(gray),
                picture: None,
                border: [0.0; 4],
                border_gray: [gray; 4],
                radius,
                shadow: None,
            });
        }
    }

    fn text(
        ctx: &TextContext<'_>,
        layout: &mut TextLayout,
        style: &Style,
        source: u32,
        value: &str,
    ) -> Self {
        let mut atoms = Vec::new();
        layout.append(ctx, value, style, source, None, &mut atoms);
        let mut graphic = Self {
            height: style.size,
            baseline: style.size * 0.86,
            ..Self::default()
        };
        for mut atom in atoms {
            atom.run.area.x = graphic.width;
            graphic.width += atom.run.area.w;
            graphic.runs.push(atom.run);
        }
        graphic
    }

    fn row(items: Vec<Self>) -> Self {
        let baseline = items.iter().map(|item| item.baseline).fold(0.0, f32::max);
        let descent = items
            .iter()
            .map(|item| item.height - item.baseline)
            .fold(0.0, f32::max);
        let mut row = Self {
            height: baseline + descent,
            baseline,
            ..Self::default()
        };
        for item in items {
            let (width, y) = (item.width, baseline - item.baseline);
            row.append(item, row.width, y);
            row.width += width;
        }
        row
    }
}

fn number(value: &str) -> Option<f32> {
    let value = value.trim().trim_end_matches("px").parse::<f32>().ok()?;
    value
        .is_finite()
        .then(|| value.clamp(-MAX_LENGTH_PX, MAX_LENGTH_PX))
}

fn attribute(node: &Node, name: &str) -> f32 {
    node.attr(name).and_then(number).unwrap_or(0.0)
}

pub(super) fn svg(
    dom: &Dom,
    node: usize,
    ctx: &TextContext<'_>,
    layout: &mut TextLayout,
    style: &Style,
) -> Option<Graphic> {
    let element = &dom.nodes[node];
    let view_box = element.attr("viewBox").and_then(|value| {
        let mut parts = value
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|part| !part.is_empty());
        Some([
            number(parts.next()?)?,
            number(parts.next()?)?,
            number(parts.next()?)?,
            number(parts.next()?)?,
        ])
    });
    let w = style
        .width
        .or_else(|| element.attr("width").and_then(number));
    let h = style
        .height
        .or_else(|| element.attr("height").and_then(number));
    let [left, top, natural_w, natural_h] =
        view_box.unwrap_or([0.0, 0.0, w.unwrap_or(300.0), h.unwrap_or(150.0)]);
    if natural_w <= 0.0 || natural_h <= 0.0 {
        return None;
    }
    let width = w
        .or(h.map(|h| h * natural_w / natural_h))
        .unwrap_or(natural_w);
    let height = h
        .or(w.map(|w| w * natural_h / natural_w))
        .unwrap_or(natural_h);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let mut graphic = Graphic {
        width,
        height,
        baseline: height,
        ..Graphic::default()
    };
    let mut stack = vec![(node, gray_fill(element, Some(style.color)))];
    while let Some((index, fill)) = stack.pop() {
        let element = &dom.nodes[index];
        let attr = |name| attribute(element, name);
        match (element.tag(), fill) {
            ("svg" | "g" | "a", _) => {
                stack.extend(
                    element
                        .children
                        .iter()
                        .rev()
                        .map(|&child| (child, gray_fill(&dom.nodes[child], fill))),
                );
            }
            ("rect", Some(gray)) => {
                graphic.rect(
                    attr("x"),
                    attr("y"),
                    attr("width"),
                    attr("height"),
                    gray,
                    attr("rx").max(0.0),
                );
            }
            ("circle", Some(gray)) => {
                let r = attr("r");
                graphic.rect(attr("cx") - r, attr("cy") - r, 2.0 * r, 2.0 * r, gray, r);
            }
            ("text", Some(gray)) => {
                let mut letter = style.clone();
                letter.color = gray;
                letter.size = element
                    .attr("font-size")
                    .and_then(number)
                    .unwrap_or(16.0)
                    .clamp(1.0, 512.0);
                letter.letter_spacing = 0.0;
                let value = dom.collect_text(index, 4096);
                let source = element
                    .children
                    .iter()
                    .copied()
                    .find(|&i| dom.nodes[i].text().is_some())
                    .unwrap_or(index);
                let label = Graphic::text(ctx, layout, &letter, source as u32, value.trim());
                let align = match element.attr("text-anchor") {
                    Some("middle") => 0.5,
                    Some("end") => 1.0,
                    _ => 0.0,
                };
                let (x, y) = (attr("x") - label.width * align, attr("y") - label.baseline);
                graphic.append(label, x, y);
            }
            _ => {}
        }
    }
    if graphic.boxes.is_empty() && graphic.runs.is_empty() {
        return None;
    }
    let scale = (width / natural_w).min(height / natural_h);
    graphic.place(
        (width - natural_w * scale) * 0.5 - left * scale,
        (height - natural_h * scale) * 0.5 - top * scale,
        scale,
    );
    Some(graphic)
}

fn gray_fill(node: &Node, inherited: Option<u8>) -> Option<u8> {
    let css = node.attr("style").and_then(|style| {
        style
            .split(';')
            .filter_map(|declaration| declaration.split_once(':'))
            .filter(|(name, _)| name.trim().eq_ignore_ascii_case("fill"))
            .map(|(_, value)| value.trim())
            .next_back()
    });
    match css.or_else(|| node.attr("fill")) {
        Some("none") => None,
        Some(value) => csscolorparser::parse(value)
            .ok()
            .map(|color| {
                let [r, g, b, _] = color.to_rgba8();
                ((77 * u16::from(r) + 150 * u16::from(g) + 29 * u16::from(b)) >> 8) as u8
            })
            .or(inherited),
        None => inherited,
    }
}

pub(super) fn math(
    dom: &Dom,
    styles: &Styles,
    node: usize,
    ctx: &TextContext<'_>,
    layout: &mut TextLayout,
) -> Option<Graphic> {
    let graphic = math_box(dom, styles, node, ctx, layout, 1.0);
    (graphic.width > 0.0).then_some(graphic)
}

fn math_box(
    dom: &Dom,
    styles: &Styles,
    node: usize,
    ctx: &TextContext<'_>,
    layout: &mut TextLayout,
    scale: f32,
) -> Graphic {
    let element = &dom.nodes[node];
    let style = &styles.nodes[node];
    if let Some(value) = element.text() {
        if value.trim().is_empty() {
            return Graphic::default();
        }
        let mut style = style.clone();
        style.size = (style.size * scale).max(4.0);
        return Graphic::text(ctx, layout, &style, node as u32, value.trim());
    }
    let nodes = element
        .children
        .iter()
        .copied()
        .filter(|&i| dom.nodes[i].is_element());
    let em = style.size * scale;
    let mut children = nodes.clone();
    match (element.tag(), children.next(), children.next()) {
        ("mfrac", Some(a), Some(b)) => {
            let above = math_box(dom, styles, a, ctx, layout, scale * 0.85);
            let below = math_box(dom, styles, b, ctx, layout, scale * 0.85);
            let width = above.width.max(below.width) + em * 0.30;
            let bar = above.height + em * 0.1;
            let mut item = Graphic {
                width,
                height: bar + em * 0.16 + below.height,
                baseline: bar + em * 0.32,
                ..Graphic::default()
            };
            let (ax, bx) = ((width - above.width) * 0.5, (width - below.width) * 0.5);
            item.append(above, ax, 0.0);
            item.rect(0.0, bar, width, (em * 0.06).max(1.0), style.color, 0.0);
            item.append(below, bx, bar + em * 0.16);
            item
        }
        ("msup" | "msub", Some(a), Some(b)) => {
            let base = math_box(dom, styles, a, ctx, layout, scale);
            let script = math_box(dom, styles, b, ctx, layout, scale * 0.68);
            let upper = element.tag() == "msup";
            let by = if upper {
                (script.height - base.baseline * 0.5).max(0.0)
            } else {
                0.0
            };
            let sy = if upper { 0.0 } else { base.baseline * 0.82 };
            let mut item = Graphic {
                width: base.width + script.width,
                height: (by + base.height).max(sy + script.height),
                baseline: by + base.baseline,
                ..Graphic::default()
            };
            let sx = base.width;
            item.append(base, 0.0, by);
            item.append(script, sx, sy);
            item
        }
        ("msqrt", _, _) => {
            let inner = Graphic::row(
                nodes
                    .map(|id| math_box(dom, styles, id, ctx, layout, scale))
                    .collect(),
            );
            let mut sign_style = style.clone();
            sign_style.size = (inner.height * 1.13).max(em);
            let sign = Graphic::text(ctx, layout, &sign_style, node as u32, "√");
            let shift = (sign.baseline - inner.baseline).max(em * 0.08);
            let x = sign.width;
            let mut item = Graphic {
                width: x + inner.width,
                height: (shift + inner.height).max(sign.height),
                baseline: shift + inner.baseline,
                ..Graphic::default()
            };
            item.rect(
                x,
                shift - em * 0.06,
                inner.width,
                (em * 0.06).max(1.0),
                style.color,
                0.0,
            );
            item.append(sign, 0.0, 0.0);
            item.append(inner, x, shift);
            item
        }
        ("annotation" | "annotation-xml", _, _) => Graphic::default(),
        _ => {
            let items = element
                .children
                .iter()
                .map(|&id| math_box(dom, styles, id, ctx, layout, scale))
                .collect();
            Graphic::row(items)
        }
    }
}
