//! CSS3 cascade, selector matching, `@font-face` extraction, and Duokan extensions.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cssparser::{
    parse_important, parse_nth, AtRuleParser, BasicParseErrorKind, CowRcStr, DeclarationParser,
    ParseError, Parser, ParserInput, ParserState, QualifiedRuleParser, RuleBodyItemParser,
    RuleBodyParser, StyleSheetParser, Token,
};
use inkread_engine::LayoutSettings;

use crate::dom::{Dom, Kind, Node};

/// Maximum byte length parsed from a single stylesheet (linked, imported, inline, or user).
pub(crate) const MAX_CSS_BYTES_PER_SHEET: usize = 1024 * 1024;
/// Maximum total CSS bytes accumulated across all stylesheets in one chapter.
pub(crate) const MAX_TOTAL_CSS_BYTES: usize = 4 * 1024 * 1024;
/// Maximum `@import` nesting depth.
pub(crate) const MAX_IMPORT_DEPTH: usize = 8;
/// Maximum total stylesheets processed per chapter.
pub(crate) const MAX_STYLESHEETS: usize = 64;
/// Maximum qualified style rules stored per chapter.
pub(crate) const MAX_RULES: usize = 16_384;
/// Maximum `@font-face` declarations collected per chapter.
pub(crate) const MAX_FONT_FACES: usize = 128;
/// Maximum compound selector segments in a single complex selector.
pub(crate) const MAX_SELECTOR_COMPOUNDS: usize = 64;
/// Maximum nested `@media` recursion depth.
pub(crate) const MAX_MEDIA_DEPTH: usize = 8;
/// Maximum nested `:not`/`:is`/`:where` selector depth.
pub(crate) const MAX_SELECTOR_NESTING: usize = 4;
/// Clamp bound for resolved pixel lengths (margins/indent preserve negatives down to `-MAX_LENGTH_PX`).
pub(crate) const MAX_LENGTH_PX: f32 = 16_384.0;
/// Minimum computed font size in device pixels.
pub(crate) const MIN_FONT_SIZE_PX: f32 = 4.0;
/// Maximum computed font size in device pixels.
pub(crate) const MAX_FONT_SIZE_PX: f32 = 512.0;

/// Computed per-node styles and embedded `@font-face` declarations for a chapter.
#[derive(Debug, Clone, Default)]
pub(crate) struct Styles {
    pub(crate) nodes: Vec<Style>,
    pub(crate) faces: Vec<FontFace>,
}

/// Resolved `@font-face` descriptor referencing an archive-internal resource key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontFace {
    pub(crate) family: String,
    pub(crate) key: String,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
}

/// Computed style values for a single DOM node.
///
/// Box arrays (`margin`, `padding`, `border`) use CSS clockwise order `[top, right, bottom, left]`.
/// `bleed` uses `[left, right, top]`. `line_height` is resolved to device pixels.
#[derive(Debug, Clone)]
pub(crate) struct Style {
    pub(crate) display: Display,
    pub(crate) margin: [f32; 4],
    pub(crate) auto_margin: [bool; 2],
    pub(crate) padding: [f32; 4],
    pub(crate) border: [f32; 4],
    pub(crate) border_gray: [u8; 4],
    pub(crate) radius: f32,
    pub(crate) box_shadow: Option<Shadow>,
    pub(crate) text_shadow: Option<Shadow>,
    pub(crate) background: Option<u8>,
    pub(crate) background_image: Option<Arc<str>>,
    pub(crate) background_size: BackgroundSize,
    pub(crate) background_position: [f32; 2],
    pub(crate) background_repeat: [bool; 2],
    pub(crate) color: u8,
    pub(crate) align: Align,
    pub(crate) indent: f32,
    pub(crate) letter_spacing: f32,
    indent_rank: Option<u8>,
    pub(crate) line_height: f32,
    pub(crate) size: f32,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    pub(crate) families: Vec<String>,
    pub(crate) float: Float,
    pub(crate) initial_letter: f32,
    pub(crate) first_letter: Option<Box<Style>>,
    pub(crate) break_before: Break,
    pub(crate) break_after: Break,
    pub(crate) break_inside: Break,
    pub(crate) vertical: bool,
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
    pub(crate) width_auto: bool,
    pub(crate) height_auto: bool,
    pub(crate) width_pct: Option<f32>,
    pub(crate) max_width: Option<f32>,
    pub(crate) max_height: Option<f32>,
    pub(crate) bleed: [bool; 3], // left, right, top
    pub(crate) single: bool,
    pub(crate) preserve_space: bool,
    pub(crate) vertical_align: VerticalAlign,
    pub(crate) border_collapse: bool,
    pub(crate) border_spacing: f32,
    pub(crate) table_cell_border: f32,
    pub(crate) table_cell_padding: Option<f32>,
}

/// Box display mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    None,
    Inline,
    Block,
    Table,
    Row,
    Cell,
}

/// Inline text alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
    Justify,
}

/// Vertical alignment for table cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VerticalAlign {
    Top,
    Middle,
    Bottom,
}

/// Block/image floating mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Float {
    None,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Shadow {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) blur: f32,
    pub(crate) spread: f32,
    pub(crate) gray: u8,
}

impl Shadow {
    pub(crate) fn scale(&mut self, scale: f32) {
        self.x *= scale;
        self.y *= scale;
        self.blur *= scale;
        self.spread *= scale;
    }
}

#[derive(Clone, Copy, Debug)]
struct RawShadow {
    lengths: [LengthValue; 4],
    color: ColorValue,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Break {
    #[default]
    Auto,
    Page,
    Avoid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum BackgroundSize {
    #[default]
    Auto,
    Contain,
    Cover,
    Dimensions([Option<BackgroundLength>; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BackgroundLength {
    pub(crate) value: f32,
    pub(crate) relative: bool,
}

#[derive(Clone, Copy, Debug)]
enum RawBackgroundSize {
    Auto,
    Contain,
    Cover,
    Dimensions([Option<LengthValue>; 2]),
}

/// Compute cascaded styles for every node in `dom`, matching `dom.nodes` order.
pub(crate) fn compute(
    dom: &Dom,
    chapter_key: &str,
    settings: &LayoutSettings,
    viewport: (u32, u32),
    load: impl Fn(&str) -> Option<Vec<u8>>,
) -> Styles {
    compute_with_book_css(dom, chapter_key, &[], settings, viewport, false, load)
}

/// Compute cascaded styles with format-level book CSS shared across chapters.
///
/// `book_css` is the book's own stylesheet set in source flow order. It is
/// applied after the chapter's `<link>`/`<style>` sheets and before user CSS,
/// only while `embedded_styles` is enabled. The slices are borrowed, so a
/// format such as KF8 keeps one copy for the whole book instead of inlining
/// the same CSS into every chapter.
pub(crate) fn compute_with_book_css(
    dom: &Dom,
    chapter_key: &str,
    book_css: &[Arc<str>],
    settings: &LayoutSettings,
    viewport: (u32, u32),
    reader_css_defaults: bool,
    load: impl Fn(&str) -> Option<Vec<u8>>,
) -> Styles {
    if dom.nodes.is_empty() {
        return Styles::default();
    }

    let allow_embedded_fonts =
        settings.embedded_fonts && settings.fine_typesetting && settings.embedded_styles;
    let units = UnitContext::new(settings, viewport);

    let mut sheet_collector = Collector {
        rules: Vec::new(),
        faces: Vec::new(),
        visited_keys: HashSet::new(),
        total_css_bytes: 0,
        stylesheets_loaded: 0,
        next_order: 0,
        allow_embedded_fonts,
        units,
    };

    // 1. Built-in UA stylesheet (always first).
    sheet_collector.push_ua_rules();

    // 2. Book stylesheets (<link rel="stylesheet"> and <style>) in document order.
    if settings.embedded_styles {
        for (idx, node) in dom.nodes.iter().enumerate() {
            if sheet_collector.stylesheets_loaded >= MAX_STYLESHEETS
                || sheet_collector.rules.len() >= MAX_RULES
            {
                break;
            }
            match node.tag() {
                "link" => {
                    if is_stylesheet_link(node) {
                        if let Some(href) = node.attr("href") {
                            if let Some(key) = resolve_safe_key(chapter_key, href) {
                                sheet_collector.load_external_sheet(&key, Origin::Author, 0, &load);
                            }
                        }
                    }
                }
                "style" => {
                    let raw = dom.collect_text(idx, MAX_CSS_BYTES_PER_SHEET);
                    let cleaned = strip_style_wrappers(&raw);
                    sheet_collector.parse_sheet(cleaned, chapter_key, Origin::Author, 0, &load);
                }
                _ => {}
            }
        }

        // 2b. Format-level book CSS (KF8 CSS flows), kept in source flow order
        // after the chapter's own sheets. Borrowing avoids per-chapter copies.
        for css in book_css {
            if sheet_collector.stylesheets_loaded >= MAX_STYLESHEETS
                || sheet_collector.total_css_bytes >= MAX_TOTAL_CSS_BYTES
                || sheet_collector.rules.len() >= MAX_RULES
            {
                break;
            }
            let cleaned = strip_style_wrappers(css);
            sheet_collector.parse_sheet(cleaned, chapter_key, Origin::Author, 0, &load);
        }
    }

    // 3. User CSS always applies even when embedded styles are disabled.
    if let Some(user_css) = settings.user_css.as_deref() {
        if !user_css.trim().is_empty() {
            let origin = if reader_css_defaults && settings.fine_typesetting {
                Origin::Reader
            } else {
                Origin::User
            };
            sheet_collector.parse_sheet(user_css, chapter_key, origin, 0, &load);
        }
    }

    let index = RuleIndex::build(&sheet_collector.rules);
    let nodes = resolve_tree(
        dom,
        &sheet_collector.rules,
        &sheet_collector.faces,
        chapter_key,
        &index,
        settings,
        units,
        allow_embedded_fonts,
        reader_css_defaults && settings.fine_typesetting,
    );

    Styles {
        nodes,
        faces: sheet_collector.faces,
    }
}

#[derive(Clone, Copy)]
struct UnitContext {
    root_size: f32,
    px_scale: f32,
    pt_scale: f32,
    dpi: f32,
    viewport_w: f32,
    viewport_h: f32,
    weight_offset: i32,
    base_line_ratio: f32,
}

impl UnitContext {
    fn new(settings: &LayoutSettings, viewport: (u32, u32)) -> Self {
        let dpi = settings.dpi.clamp(72, 600) as f32;
        let (px_scale, pt_scale, eff_dpi) = if settings.fine_typesetting {
            (dpi / 96.0, dpi / 72.0, dpi)
        } else {
            (1.0, 96.0 / 72.0, 96.0)
        };
        let root_size = (settings.font_size_px as f32).clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        let weight_offset = i32::from(settings.font_weight) - 400;
        let base_line_ratio = (settings.line_spacing_percent as f32 / 100.0).clamp(0.0, 4.0);
        Self {
            root_size,
            px_scale,
            pt_scale,
            dpi: eff_dpi,
            viewport_w: viewport.0.max(1) as f32,
            viewport_h: viewport.1.max(1) as f32,
            weight_offset,
            base_line_ratio,
        }
    }

    fn resolve_length(&self, value: LengthValue, em_base: f32, pct_base: f32) -> f32 {
        let raw = match value {
            LengthValue::Px(v) => v * self.px_scale,
            LengthValue::Pt(v) => v * self.pt_scale,
            LengthValue::In(v) => v * self.dpi,
            LengthValue::Cm(v) => v * self.dpi / 2.54,
            LengthValue::Mm(v) => v * self.dpi / 25.4,
            LengthValue::Pc(v) => v * 12.0 * self.pt_scale,
            LengthValue::Q(v) => v * self.dpi / 101.6,
            LengthValue::Em(v) => v * em_base,
            LengthValue::Rem(v) => v * self.root_size,
            LengthValue::Ex(v) | LengthValue::Ch(v) => v * em_base * 0.5,
            LengthValue::Vw(v) => v * self.viewport_w / 100.0,
            LengthValue::Vh(v) => v * self.viewport_h / 100.0,
            LengthValue::Percent(frac) => frac * pct_base,
        };
        if raw.is_finite() {
            raw.clamp(-MAX_LENGTH_PX, MAX_LENGTH_PX)
        } else {
            0.0
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Ua,
    Reader,
    Author,
    User,
}

impl Origin {
    fn cascade_rank(self, important: bool) -> u8 {
        match (self, important) {
            (Origin::Ua, false) => 0,
            (Origin::Reader, false) => 2,
            (Origin::Author, false) => 3,
            (Origin::User, false) => 4,
            (Origin::Author, true) => 5,
            (Origin::Reader | Origin::User, true) => 6,
            (Origin::Ua, true) => 7,
        }
    }

    /// Rank for a declaration in a stylesheet rule.
    ///
    /// When `reader_css_defaults` is active (fine typesetting), bare tag-only
    /// author rules (e.g. `body { line-height: 1.7 }` or `p { margin: 0.6em 0 }`,
    /// with no class, id, attribute, pseudo-class, or inline specificity) yield to
    /// explicit reader typography declarations (`Origin::Reader`) for paragraph
    /// margins, text indent, line height, and letter spacing, while specific
    /// publisher selectors (`.poem`, `p.caption`, `#hero`, inline styles, and
    /// headings) still take precedence over reader defaults.
    fn rule_cascade_rank(
        self,
        decl: &Declaration,
        specificity: Specificity,
        reader_css_defaults: bool,
        allow_class_override: bool,
    ) -> u8 {
        if reader_css_defaults
            && self == Origin::Author
            && !decl.important
            && specificity.inline == 0
            && specificity.id == 0
            && (specificity.class_attr_pseudo == 0 || allow_class_override)
            && matches!(
                decl.prop,
                Property::MarginSide(0 | 2, _)
                    | Property::TextIndent(_)
                    | Property::LineHeight(_)
                    | Property::LetterSpacing(_)
            )
        {
            return 1;
        }
        self.cascade_rank(decl.important)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
struct Specificity {
    inline: u8,
    id: u16,
    class_attr_pseudo: u16,
    tag: u16,
}

impl Specificity {
    fn add_assign(&mut self, other: Specificity) {
        self.inline = self.inline.saturating_add(other.inline);
        self.id = self.id.saturating_add(other.id);
        self.class_attr_pseudo = self
            .class_attr_pseudo
            .saturating_add(other.class_attr_pseudo);
        self.tag = self.tag.saturating_add(other.tag);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CascadeKey {
    rank: u8,
    specificity: Specificity,
    order: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PseudoElement {
    #[default]
    None,
    FirstLetter,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttrOp {
    Exists,
    Exact,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Clone, Debug)]
struct AttrSelector {
    ns: Option<String>,
    name: String,
    op: AttrOp,
    value: String,
    case_insensitive: bool,
}

#[derive(Clone, Debug)]
enum PseudoClass {
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    NthChild(i32, i32),
    NthLastChild(i32, i32),
    NthOfType(i32, i32),
    NthLastOfType(i32, i32),
    Empty,
    Root,
    Link,
    Lang(String),
    Not(Vec<Selector>),
    Is(Vec<Selector>),
    Where(Vec<Selector>),
    Never,
}

#[derive(Clone, Debug, Default)]
struct CompoundSelector {
    tag: Option<String>,
    ids: Vec<String>,
    classes: Vec<String>,
    attrs: Vec<AttrSelector>,
    pseudos: Vec<PseudoClass>,
    pseudo_element: PseudoElement,
}

#[derive(Clone, Debug)]
struct Selector {
    /// Stored left-to-right; `combinators[i]` connects `compounds[i]` to `compounds[i + 1]`.
    compounds: Vec<CompoundSelector>,
    combinators: Vec<Combinator>,
    specificity: Specificity,
    pseudo_element: PseudoElement,
}

#[derive(Clone, Debug)]
struct StyleRule {
    selector: Selector,
    declarations: Vec<Declaration>,
    origin: Origin,
    order: u32,
}

#[derive(Clone, Debug)]
struct Declaration {
    prop: Property,
    important: bool,
}

#[derive(Clone, Copy, Debug)]
enum LengthValue {
    Px(f32),
    Pt(f32),
    In(f32),
    Cm(f32),
    Mm(f32),
    Pc(f32),
    Q(f32),
    Em(f32),
    Rem(f32),
    Ex(f32),
    Ch(f32),
    Vw(f32),
    Vh(f32),
    Percent(f32),
}

#[derive(Clone, Copy, Debug)]
enum ColorValue {
    Gray(u8),
    Transparent,
    CurrentColor,
}

#[derive(Clone, Copy, Debug)]
enum FontSizeValue {
    Length(LengthValue),
    Keyword(f32),
    Smaller,
    Larger,
    Inherit,
    Initial,
}

#[derive(Clone, Copy, Debug)]
enum FontWeightValue {
    Normal,
    Bold,
    Bolder,
    Lighter,
    Number(u16),
    Inherit,
    Initial,
}

#[derive(Clone, Copy, Debug)]
enum LineHeightValue {
    Normal,
    Number(f32),
    Length(LengthValue),
    Inherit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BorderStyleValue {
    None,
    Visible,
}

#[derive(Clone, Copy, Debug)]
enum LengthOrAuto {
    Auto,
    Length(LengthValue),
    Inherit,
    Initial,
}

#[derive(Clone, Copy, Debug)]
enum Inheritable<T> {
    Value(T),
    Inherit,
    Initial,
}

#[derive(Clone, Debug)]
enum Property {
    Display(Inheritable<Display>),
    MarginSide(usize, LengthOrAuto),
    PaddingSide(usize, LengthValue),
    BorderWidthSide(usize, LengthValue),
    BorderStyleSide(usize, BorderStyleValue),
    BorderColor(usize, Inheritable<ColorValue>),
    BorderRadius(LengthValue),
    BoxShadow(Inheritable<Option<RawShadow>>),
    TextShadow(Inheritable<Option<RawShadow>>),
    BackgroundColor(Inheritable<ColorValue>),
    BackgroundImage(Inheritable<Option<Arc<str>>>),
    BackgroundSize(Inheritable<RawBackgroundSize>),
    BackgroundPosition(Inheritable<[f32; 2]>),
    BackgroundRepeat(Inheritable<[bool; 2]>),
    Color(Inheritable<ColorValue>),
    TextAlign(Inheritable<Align>),
    TextIndent(Inheritable<LengthValue>),
    LetterSpacing(Inheritable<LengthValue>),
    Break(usize, Inheritable<Break>),
    LineHeight(LineHeightValue),
    FontSize(FontSizeValue),
    FontWeight(FontWeightValue),
    FontStyle(Inheritable<bool>),
    FontFamily(Inheritable<Vec<String>>),
    Float(Inheritable<Float>),
    InitialLetter(f32),
    WritingMode(Inheritable<bool>),
    Width(LengthOrAuto),
    Height(LengthOrAuto),
    MinWidth(LengthOrAuto),
    MaxWidth(LengthOrAuto),
    MinHeight(LengthOrAuto),
    MaxHeight(LengthOrAuto),
    Bleed([bool; 3]),
    Single(bool),
    PreserveSpace(Inheritable<bool>),
    VerticalAlign(Inheritable<VerticalAlign>),
    BorderCollapse(Inheritable<bool>),
    BorderSpacing(Inheritable<LengthValue>),
}

struct Collector {
    rules: Vec<StyleRule>,
    faces: Vec<FontFace>,
    visited_keys: HashSet<String>,
    total_css_bytes: usize,
    stylesheets_loaded: usize,
    next_order: u32,
    allow_embedded_fonts: bool,
    units: UnitContext,
}

impl Collector {
    fn next_order(&mut self) -> u32 {
        let current = self.next_order;
        self.next_order = self.next_order.saturating_add(1);
        current
    }

    fn push_ua_rules(&mut self) {
        let mut add = |tag: &str, decls: Vec<Property>| {
            let order = self.next_order();
            let selector = Selector {
                compounds: vec![CompoundSelector {
                    tag: Some(tag.to_owned()),
                    ..CompoundSelector::default()
                }],
                combinators: Vec::new(),
                specificity: Specificity {
                    inline: 0,
                    id: 0,
                    class_attr_pseudo: 0,
                    tag: 1,
                },
                pseudo_element: PseudoElement::None,
            };
            self.rules.push(StyleRule {
                selector,
                declarations: decls
                    .into_iter()
                    .map(|prop| Declaration {
                        prop,
                        important: false,
                    })
                    .collect(),
                origin: Origin::Ua,
                order,
            });
        };

        // Hidden metadata & non-rendered elements.
        for tag in [
            "head",
            "style",
            "script",
            "link",
            "meta",
            "title",
            "noscript",
            "template",
            "base",
            "param",
            "source",
            "track",
            "defs",
            "lineargradient",
            "radialgradient",
            "clippath",
            "mask",
            "col",
            "colgroup",
        ] {
            add(
                tag,
                vec![Property::Display(Inheritable::Value(Display::None))],
            );
        }

        // Standard HTML block containers.
        for tag in [
            "html",
            "body",
            "div",
            "section",
            "article",
            "aside",
            "header",
            "footer",
            "nav",
            "main",
            "figure",
            "figcaption",
            "details",
            "summary",
            "form",
            "fieldset",
            "legend",
            "tbody",
            "thead",
            "tfoot",
            "dl",
            "dd",
            "li",
        ] {
            add(
                tag,
                vec![Property::Display(Inheritable::Value(Display::Block))],
            );
        }

        add(
            "p",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(0.5))),
                Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(0.5))),
            ],
        );
        add(
            "figure",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::TextAlign(Inheritable::Value(Align::Center)),
                Property::TextIndent(Inheritable::Value(LengthValue::Em(0.0))),
            ],
        );
        add(
            "blockquote",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(0.6))),
                Property::MarginSide(1, LengthOrAuto::Length(LengthValue::Em(1.5))),
                Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(0.6))),
                Property::MarginSide(3, LengthOrAuto::Length(LengthValue::Em(1.5))),
            ],
        );
        for tag in ["ul", "ol"] {
            add(
                tag,
                vec![
                    Property::Display(Inheritable::Value(Display::Block)),
                    Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(0.5))),
                    Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(0.5))),
                    Property::PaddingSide(3, LengthValue::Em(1.5)),
                ],
            );
        }
        add(
            "hr",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(0.6))),
                Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(0.6))),
                Property::BorderWidthSide(0, LengthValue::Px(1.0)),
                Property::BorderStyleSide(0, BorderStyleValue::Visible),
                Property::BorderColor(0, Inheritable::Value(ColorValue::Gray(136))),
            ],
        );
        add(
            "center",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::TextAlign(Inheritable::Value(Align::Center)),
            ],
        );
        add(
            "address",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::FontStyle(Inheritable::Value(true)),
            ],
        );

        // Headings h1..h6.
        let headings = [
            ("h1", 2.0, 0.67),
            ("h2", 1.5, 0.75),
            ("h3", 1.17, 0.83),
            ("h4", 1.0, 1.0),
            ("h5", 0.83, 1.17),
            ("h6", 0.67, 1.33),
        ];
        for (tag, size_em, margin_em) in headings {
            add(
                tag,
                vec![
                    Property::Display(Inheritable::Value(Display::Block)),
                    Property::FontSize(FontSizeValue::Length(LengthValue::Em(size_em))),
                    Property::FontWeight(FontWeightValue::Bold),
                    Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(margin_em))),
                    Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(margin_em))),
                ],
            );
        }

        // Semantic emphasis and inline typography.
        for tag in ["b", "strong"] {
            add(tag, vec![Property::FontWeight(FontWeightValue::Bold)]);
        }
        add(
            "dt",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::FontWeight(FontWeightValue::Bold),
            ],
        );
        for tag in ["i", "em", "cite", "var", "dfn"] {
            add(tag, vec![Property::FontStyle(Inheritable::Value(true))]);
        }
        add(
            "small",
            vec![Property::FontSize(FontSizeValue::Length(LengthValue::Em(
                0.83,
            )))],
        );
        add(
            "big",
            vec![Property::FontSize(FontSizeValue::Length(LengthValue::Em(
                1.17,
            )))],
        );
        for tag in ["sub", "sup"] {
            add(
                tag,
                vec![Property::FontSize(FontSizeValue::Length(LengthValue::Em(
                    0.75,
                )))],
            );
        }
        add(
            "rt",
            vec![Property::FontSize(FontSizeValue::Length(LengthValue::Em(
                0.5,
            )))],
        );
        for tag in ["code", "kbd", "samp", "tt"] {
            add(
                tag,
                vec![Property::FontFamily(Inheritable::Value(vec![
                    "monospace".to_owned()
                ]))],
            );
        }
        add(
            "pre",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::FontFamily(Inheritable::Value(vec!["monospace".to_owned()])),
                Property::PreserveSpace(Inheritable::Value(true)),
                Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(0.6))),
                Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(0.6))),
            ],
        );

        // Tables.
        add(
            "table",
            vec![
                Property::Display(Inheritable::Value(Display::Table)),
                Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(0.5))),
                Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(0.5))),
                Property::TextIndent(Inheritable::Value(LengthValue::Px(0.0))),
            ],
        );
        add(
            "caption",
            vec![
                Property::Display(Inheritable::Value(Display::Block)),
                Property::TextAlign(Inheritable::Value(Align::Center)),
                Property::TextIndent(Inheritable::Value(LengthValue::Px(0.0))),
                Property::MarginSide(0, LengthOrAuto::Length(LengthValue::Em(0.3))),
                Property::MarginSide(2, LengthOrAuto::Length(LengthValue::Em(0.3))),
            ],
        );
        add(
            "tr",
            vec![Property::Display(Inheritable::Value(Display::Row))],
        );
        add(
            "td",
            vec![
                Property::Display(Inheritable::Value(Display::Cell)),
                Property::TextIndent(Inheritable::Value(LengthValue::Px(0.0))),
                Property::VerticalAlign(Inheritable::Value(VerticalAlign::Middle)),
                Property::PaddingSide(0, LengthValue::Em(0.25)),
                Property::PaddingSide(1, LengthValue::Em(0.4)),
                Property::PaddingSide(2, LengthValue::Em(0.25)),
                Property::PaddingSide(3, LengthValue::Em(0.4)),
            ],
        );
        add(
            "th",
            vec![
                Property::Display(Inheritable::Value(Display::Cell)),
                Property::FontWeight(FontWeightValue::Bold),
                Property::TextAlign(Inheritable::Value(Align::Center)),
                Property::TextIndent(Inheritable::Value(LengthValue::Px(0.0))),
                Property::VerticalAlign(Inheritable::Value(VerticalAlign::Middle)),
                Property::PaddingSide(0, LengthValue::Em(0.25)),
                Property::PaddingSide(1, LengthValue::Em(0.4)),
                Property::PaddingSide(2, LengthValue::Em(0.25)),
                Property::PaddingSide(3, LengthValue::Em(0.4)),
            ],
        );
    }

    fn load_external_sheet(
        &mut self,
        key: &str,
        origin: Origin,
        import_depth: usize,
        load: &impl Fn(&str) -> Option<Vec<u8>>,
    ) {
        if import_depth > MAX_IMPORT_DEPTH
            || self.stylesheets_loaded >= MAX_STYLESHEETS
            || self.total_css_bytes >= MAX_TOTAL_CSS_BYTES
            || self.rules.len() >= MAX_RULES
        {
            return;
        }
        if !self.visited_keys.insert(key.to_owned()) {
            return;
        }
        let Some(bytes) = load(key) else {
            return;
        };
        let text = decode_css_bytes(&bytes);
        self.parse_sheet(&text, key, origin, import_depth, load);
    }

    fn parse_sheet(
        &mut self,
        css: &str,
        base_key: &str,
        origin: Origin,
        import_depth: usize,
        load: &impl Fn(&str) -> Option<Vec<u8>>,
    ) {
        if self.stylesheets_loaded >= MAX_STYLESHEETS
            || self.total_css_bytes >= MAX_TOTAL_CSS_BYTES
            || self.rules.len() >= MAX_RULES
        {
            return;
        }
        let remain = MAX_TOTAL_CSS_BYTES.saturating_sub(self.total_css_bytes);
        let budget = remain.min(MAX_CSS_BYTES_PER_SHEET);
        let slice = truncate_utf8(css.strip_prefix('\u{FEFF}').unwrap_or(css), budget);
        if slice.trim().is_empty() {
            return;
        }
        self.stylesheets_loaded += 1;
        self.total_css_bytes += slice.len();

        let items = parse_stylesheet_items(slice, self.units, 0);
        self.ingest_items(items, base_key, origin, import_depth, load);
    }

    fn ingest_items(
        &mut self,
        items: Vec<SheetItem>,
        base_key: &str,
        origin: Origin,
        import_depth: usize,
        load: &impl Fn(&str) -> Option<Vec<u8>>,
    ) {
        for item in items {
            if self.rules.len() >= MAX_RULES {
                break;
            }
            match item {
                SheetItem::Import { href, media_ok } => {
                    if media_ok && import_depth < MAX_IMPORT_DEPTH {
                        if let Some(key) = resolve_safe_key(base_key, &href) {
                            self.load_external_sheet(&key, origin, import_depth + 1, load);
                        }
                    }
                }
                SheetItem::FontFace(raw) => {
                    if self.allow_embedded_fonts && self.faces.len() < MAX_FONT_FACES {
                        if let Some(face) = raw.resolve(base_key) {
                            self.faces.push(face);
                        }
                    }
                }
                SheetItem::Rule {
                    selectors,
                    mut declarations,
                } => {
                    resolve_background_urls(&mut declarations, base_key);
                    if declarations.is_empty() {
                        continue;
                    }
                    for selector in selectors {
                        if self.rules.len() >= MAX_RULES {
                            break;
                        }
                        if selector.pseudo_element == PseudoElement::Unsupported {
                            continue;
                        }
                        let order = self.next_order();
                        self.rules.push(StyleRule {
                            selector,
                            declarations: declarations.clone(),
                            origin,
                            order,
                        });
                    }
                }
                SheetItem::Nested(nested) => {
                    self.ingest_items(nested, base_key, origin, import_depth, load);
                }
            }
        }
    }
}

enum SheetItem {
    Import {
        href: String,
        media_ok: bool,
    },
    FontFace(RawFontFace),
    Rule {
        selectors: Vec<Selector>,
        declarations: Vec<Declaration>,
    },
    Nested(Vec<SheetItem>),
}

#[derive(Default)]
struct RawFontFace {
    family: Option<String>,
    urls: Vec<(String, Option<String>)>,
    weight: Option<u16>,
    italic: Option<bool>,
}

impl RawFontFace {
    fn resolve(self, base_key: &str) -> Option<FontFace> {
        let family = self.family?.trim().to_owned();
        if family.is_empty() {
            return None;
        }
        // Prefer TrueType/OpenType sources (directly supported by ttf-parser/rustybuzz).
        let mut best_key: Option<(u8, String)> = None;
        for (href, format_hint) in self.urls {
            let Some(key) = resolve_safe_key(base_key, &href) else {
                continue;
            };
            let priority = font_source_priority(&key, format_hint.as_deref());
            if best_key.as_ref().is_none_or(|(best, _)| priority > *best) {
                best_key = Some((priority, key));
            }
        }
        let (_, key) = best_key?;
        Some(FontFace {
            family,
            key,
            weight: self.weight.unwrap_or(400),
            italic: self.italic.unwrap_or(false),
        })
    }
}

fn font_source_priority(key: &str, format_hint: Option<&str>) -> u8 {
    if let Some(hint) = format_hint {
        let h = hint.to_ascii_lowercase();
        if h.contains("truetype") || h.contains("opentype") {
            return 4;
        }
        if h.contains("woff2") || h.contains("woff") {
            return 2;
        }
        if h.contains("embedded-opentype") || h.contains("svg") {
            return 1;
        }
    }
    let lower = key.to_ascii_lowercase();
    if lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc") {
        4
    } else if lower.ends_with(".woff") || lower.ends_with(".woff2") {
        2
    } else if lower.ends_with(".eot") || lower.ends_with(".svg") {
        1
    } else {
        3
    }
}

fn is_stylesheet_link(node: &Node) -> bool {
    let Some(rel) = node.attr("rel") else {
        return false;
    };
    let mut is_sheet = false;
    let mut is_alternate = false;
    for token in rel.split_ascii_whitespace() {
        if token.eq_ignore_ascii_case("stylesheet") {
            is_sheet = true;
        } else if token.eq_ignore_ascii_case("alternate") {
            is_alternate = true;
        }
    }
    if !is_sheet || is_alternate {
        return false;
    }
    if let Some(media) = node.attr("media") {
        let trimmed = media.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case("all")
            && !trimmed.eq_ignore_ascii_case("screen")
            && !trimmed.split(',').any(|part| {
                part.trim().eq_ignore_ascii_case("screen")
                    || part.trim().eq_ignore_ascii_case("all")
            })
        {
            return false;
        }
    }
    true
}

fn strip_style_wrappers(raw: &str) -> &str {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("<!--") {
        s = rest.trim();
        if let Some(body) = s.strip_suffix("-->") {
            s = body.trim();
        }
    }
    if let Some(rest) = s.strip_prefix("<![CDATA[") {
        s = rest.trim();
        if let Some(body) = s.strip_suffix("]]>") {
            s = body.trim();
        }
    }
    s
}

fn decode_css_bytes(bytes: &[u8]) -> String {
    let capped = &bytes[..bytes.len().min(MAX_CSS_BYTES_PER_SHEET)];
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(capped) {
        let (decoded, _, _) = enc.decode(&capped[bom_len..]);
        return decoded.into_owned();
    }
    if let Ok(utf8) = std::str::from_utf8(capped) {
        return utf8.to_owned();
    }
    let (decoded, _, _) = encoding_rs::GB18030.decode(capped);
    decoded.into_owned()
}

fn truncate_utf8(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

/// Resolve an archive-internal relative URL safely, rejecting external/network/file schemes.
fn resolve_safe_key(base_key: &str, raw_href: &str) -> Option<String> {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.starts_with("//") {
        return None;
    }
    // Strip query string and fragment before checking scheme and resolving archive key.
    let without_frag = trimmed.split('#').next().unwrap_or("");
    let clean = without_frag.split('?').next().unwrap_or("").trim();
    if clean.is_empty() {
        return None;
    }
    // Reject any URI scheme (http:, https:, file:, data:, ftp:, javascript:, etc.).
    let first_sep = clean.find(['/', '\\']).unwrap_or(clean.len());
    if clean[..first_sep].contains(':') {
        return None;
    }
    crate::format::resource_key(base_key, clean)
}

// ============================================================================
// Stylesheet & At-Rule Parsing (cssparser 0.35)
// ============================================================================

fn parse_stylesheet_items(css: &str, units: UnitContext, media_depth: usize) -> Vec<SheetItem> {
    let mut input = ParserInput::new(css);
    let mut parser = Parser::new(&mut input);
    let mut top = TopLevelParser { units, media_depth };
    let mut items = Vec::new();
    items.extend(StyleSheetParser::new(&mut parser, &mut top).flatten());
    items
}

struct TopLevelParser {
    units: UnitContext,
    media_depth: usize,
}

enum TopPrelude {
    Import { href: String, media_ok: bool },
    FontFace,
    Media(bool),
}

impl<'i> AtRuleParser<'i> for TopLevelParser {
    type Prelude = TopPrelude;
    type AtRule = SheetItem;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, ParseError<'i, Self::Error>> {
        if name.eq_ignore_ascii_case("import") {
            let href = parse_url_or_string(input).ok_or_else(|| input.new_custom_error(()))?;
            let media_slice = consume_rest_slice(input);
            let media_ok = eval_media_query_list(media_slice, self.units);
            Ok(TopPrelude::Import { href, media_ok })
        } else if name.eq_ignore_ascii_case("font-face") {
            Ok(TopPrelude::FontFace)
        } else if name.eq_ignore_ascii_case("media") {
            let media_slice = consume_rest_slice(input);
            let media_ok = eval_media_query_list(media_slice, self.units);
            Ok(TopPrelude::Media(media_ok))
        } else {
            Err(input.new_error(BasicParseErrorKind::AtRuleInvalid(name)))
        }
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        match prelude {
            TopPrelude::Import { href, media_ok } => Ok(SheetItem::Import { href, media_ok }),
            _ => Err(()),
        }
    }

    fn parse_block<'t>(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::AtRule, ParseError<'i, Self::Error>> {
        match prelude {
            TopPrelude::FontFace => {
                let mut face_parser = FontFaceDeclParser::default();
                for _ in RuleBodyParser::new(input, &mut face_parser) {}
                Ok(SheetItem::FontFace(face_parser.face))
            }
            TopPrelude::Media(matched) => {
                if !matched || self.media_depth >= MAX_MEDIA_DEPTH {
                    return Ok(SheetItem::Nested(Vec::new()));
                }
                let mut inner = TopLevelParser {
                    units: self.units,
                    media_depth: self.media_depth + 1,
                };
                let mut items = Vec::new();
                items.extend(StyleSheetParser::new(input, &mut inner).flatten());
                Ok(SheetItem::Nested(items))
            }
            TopPrelude::Import { .. } => Err(input.new_custom_error(())),
        }
    }
}

impl<'i> QualifiedRuleParser<'i> for TopLevelParser {
    type Prelude = Vec<Selector>;
    type QualifiedRule = SheetItem;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, ParseError<'i, Self::Error>> {
        let selectors = parse_selector_list(input, 0);
        if selectors.is_empty() {
            Err(input.new_custom_error(()))
        } else {
            Ok(selectors)
        }
    }

    fn parse_block<'t>(
        &mut self,
        selectors: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::QualifiedRule, ParseError<'i, Self::Error>> {
        let declarations = parse_declaration_block(input);
        Ok(SheetItem::Rule {
            selectors,
            declarations,
        })
    }
}

fn consume_rest_slice<'i>(input: &mut Parser<'i, '_>) -> &'i str {
    let start = input.position();
    while input.next().is_ok() {}
    input.slice_from(start).trim()
}

fn parse_url_or_string(input: &mut Parser<'_, '_>) -> Option<String> {
    input.skip_whitespace();
    match input.next().ok()? {
        Token::QuotedString(s) | Token::UnquotedUrl(s) => Some(s.as_ref().to_owned()),
        Token::Function(name) if name.eq_ignore_ascii_case("url") => input
            .parse_nested_block(|nested| {
                nested.skip_whitespace();
                match nested.next() {
                    Ok(Token::QuotedString(s)) | Ok(Token::UnquotedUrl(s)) => {
                        Ok(s.as_ref().to_owned())
                    }
                    _ => Err(nested.new_custom_error::<(), ()>(())),
                }
            })
            .ok(),
        _ => None,
    }
}

fn eval_media_query_list(raw: &str, units: UnitContext) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed
        .split(',')
        .any(|query| eval_media_query(query, units))
}

fn eval_media_query(query: &str, units: UnitContext) -> bool {
    let mut input = ParserInput::new(query);
    let mut parser = Parser::new(&mut input);
    let mut negated = false;
    let mut matched = true;

    while let Ok(token) = parser.next() {
        match token {
            Token::Ident(ident) => {
                let lower = ident.to_ascii_lowercase();
                match lower.as_str() {
                    "only" | "and" | "all" | "screen" | "amzn-kf8" => {}
                    "not" => negated = true,
                    "print" | "speech" | "aural" | "braille" | "tty" | "tv" | "amzn-mobi" => {
                        matched = false;
                    }
                    _ => {}
                }
            }
            Token::ParenthesisBlock => {
                let feature_ok = parser
                    .parse_nested_block(|nested| {
                        Ok::<bool, ParseError<'_, ()>>(eval_media_feature(nested, units))
                    })
                    .unwrap_or(true);
                matched &= feature_ok;
            }
            _ => {}
        }
    }

    if negated {
        !matched
    } else {
        matched
    }
}

fn eval_media_feature(input: &mut Parser<'_, '_>, units: UnitContext) -> bool {
    let Ok(name) = input.expect_ident().map(|s| s.to_ascii_lowercase()) else {
        return true;
    };
    if input.expect_colon().is_err() {
        return true;
    }
    match name.as_str() {
        "min-width" => parse_length_token(input).is_none_or(|len| {
            units.viewport_w >= units.resolve_length(len, units.root_size, units.viewport_w)
        }),
        "max-width" => parse_length_token(input).is_none_or(|len| {
            units.viewport_w <= units.resolve_length(len, units.root_size, units.viewport_w)
        }),
        "min-height" => parse_length_token(input).is_none_or(|len| {
            units.viewport_h >= units.resolve_length(len, units.root_size, units.viewport_h)
        }),
        "max-height" => parse_length_token(input).is_none_or(|len| {
            units.viewport_h <= units.resolve_length(len, units.root_size, units.viewport_h)
        }),
        "orientation" => match input.expect_ident() {
            Ok(v) if v.eq_ignore_ascii_case("portrait") => units.viewport_h >= units.viewport_w,
            Ok(v) if v.eq_ignore_ascii_case("landscape") => units.viewport_w > units.viewport_h,
            _ => true,
        },
        "prefers-color-scheme" => {
            !matches!(input.expect_ident(), Ok(v) if v.eq_ignore_ascii_case("dark"))
        }
        _ => true,
    }
}

// ============================================================================
// @font-face Descriptor Parser
// ============================================================================

#[derive(Default)]
struct FontFaceDeclParser {
    face: RawFontFace,
}

impl<'i> DeclarationParser<'i> for FontFaceDeclParser {
    type Declaration = ();
    type Error = ();

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
        _declaration_start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<'i, Self::Error>> {
        let (val_slice, _) = split_important(input);
        let mut pi = ParserInput::new(val_slice);
        let mut vp = Parser::new(&mut pi);

        if name.eq_ignore_ascii_case("font-family") {
            let families = parse_font_families(&mut vp);
            if let Some(first) = families.into_iter().next() {
                self.face.family = Some(first);
            }
        } else if name.eq_ignore_ascii_case("src") {
            self.face.urls = parse_font_face_src(&mut vp);
        } else if name.eq_ignore_ascii_case("font-weight") {
            if let Some(w) = parse_font_face_weight(&mut vp) {
                self.face.weight = Some(w);
            }
        } else if name.eq_ignore_ascii_case("font-style") {
            if let Ok(ident) = vp.expect_ident() {
                if ident.eq_ignore_ascii_case("italic") || ident.eq_ignore_ascii_case("oblique") {
                    self.face.italic = Some(true);
                } else if ident.eq_ignore_ascii_case("normal") {
                    self.face.italic = Some(false);
                }
            }
        }
        Ok(())
    }
}

impl<'i> AtRuleParser<'i> for FontFaceDeclParser {
    type Prelude = ();
    type AtRule = ();
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for FontFaceDeclParser {
    type Prelude = ();
    type QualifiedRule = ();
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, (), ()> for FontFaceDeclParser {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

fn parse_font_face_src(input: &mut Parser<'_, '_>) -> Vec<(String, Option<String>)> {
    let mut urls = Vec::new();
    let _ = input.parse_comma_separated::<_, _, ParseError<'_, ()>>(|item| {
        let mut href: Option<String> = None;
        let mut format_hint: Option<String> = None;
        while let Ok(token) = item.next() {
            match token {
                Token::UnquotedUrl(u) => {
                    href = Some(u.as_ref().to_owned());
                }
                Token::Function(func) if func.eq_ignore_ascii_case("url") => {
                    if let Ok(u) = item.parse_nested_block(|nested| {
                        nested.skip_whitespace();
                        match nested.next() {
                            Ok(Token::QuotedString(s)) | Ok(Token::UnquotedUrl(s)) => {
                                Ok(s.as_ref().to_owned())
                            }
                            _ => Err(nested.new_custom_error::<(), ()>(())),
                        }
                    }) {
                        href = Some(u);
                    }
                }
                Token::Function(func) if func.eq_ignore_ascii_case("format") => {
                    if let Ok(f) = item.parse_nested_block(|nested| {
                        nested.skip_whitespace();
                        match nested.next() {
                            Ok(Token::QuotedString(s)) | Ok(Token::Ident(s)) => {
                                Ok(s.as_ref().to_owned())
                            }
                            _ => Err(nested.new_custom_error::<(), ()>(())),
                        }
                    }) {
                        format_hint = Some(f);
                    }
                }
                _ => {}
            }
        }
        if let Some(u) = href {
            urls.push((u, format_hint));
        }
        Ok(())
    });
    urls
}

fn parse_font_face_weight(input: &mut Parser<'_, '_>) -> Option<u16> {
    match input.next().ok()? {
        Token::Ident(id) if id.eq_ignore_ascii_case("normal") => Some(400),
        Token::Ident(id) if id.eq_ignore_ascii_case("bold") => Some(700),
        Token::Number { value, .. } if value.is_finite() => {
            Some((value.round() as i32).clamp(100, 900) as u16)
        }
        _ => None,
    }
}

// ============================================================================
// Selector Parser
// ============================================================================

fn parse_selector_list(input: &mut Parser<'_, '_>, nesting: usize) -> Vec<Selector> {
    if nesting > MAX_SELECTOR_NESTING {
        return Vec::new();
    }
    let mut selectors = Vec::new();
    loop {
        let start = input.position();
        // Scan until next top-level comma or EOF.
        while let Ok(tok) = input.next() {
            if matches!(tok, Token::Comma) {
                let end = input.position();
                let raw = input.slice(start..end);
                let without_comma = raw.strip_suffix(',').unwrap_or(raw).trim();
                if let Some(sel) = parse_complex_selector(without_comma, nesting) {
                    selectors.push(sel);
                }
                break;
            }
        }
        if input.is_exhausted() {
            let raw = input.slice_from(start).trim();
            if !raw.is_empty() && !raw.ends_with(',') {
                if let Some(sel) = parse_complex_selector(raw, nesting) {
                    selectors.push(sel);
                }
            }
            break;
        }
    }
    selectors
}

fn parse_complex_selector(raw: &str, nesting: usize) -> Option<Selector> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut pi = ParserInput::new(trimmed);
    let mut input = Parser::new(&mut pi);

    let mut compounds = Vec::new();
    let mut combinators = Vec::new();

    input.skip_whitespace();
    let first = parse_compound_selector(&mut input, nesting)?;
    compounds.push(first);

    loop {
        let mut saw_space = false;
        let mut explicit_comb: Option<Combinator> = None;

        loop {
            let state = input.state();
            match input.next_including_whitespace() {
                Ok(Token::WhiteSpace(_)) => saw_space = true,
                Ok(Token::Delim('>')) => {
                    explicit_comb = Some(Combinator::Child);
                    input.skip_whitespace();
                    break;
                }
                Ok(Token::Delim('+')) => {
                    explicit_comb = Some(Combinator::NextSibling);
                    input.skip_whitespace();
                    break;
                }
                Ok(Token::Delim('~')) => {
                    explicit_comb = Some(Combinator::SubsequentSibling);
                    input.skip_whitespace();
                    break;
                }
                Ok(_) => {
                    input.reset(&state);
                    break;
                }
                Err(_) => break,
            }
        }

        if input.is_exhausted() {
            if explicit_comb.is_some() {
                return None;
            }
            break;
        }

        let comb = match explicit_comb {
            Some(c) => c,
            None if saw_space => Combinator::Descendant,
            None => return None,
        };

        if compounds.len() >= MAX_SELECTOR_COMPOUNDS {
            return None;
        }
        let next_compound = parse_compound_selector(&mut input, nesting)?;
        combinators.push(comb);
        compounds.push(next_compound);
    }

    let mut specificity = Specificity::default();
    let mut pseudo_element = PseudoElement::None;

    for (idx, compound) in compounds.iter().enumerate() {
        let is_last = idx + 1 == compounds.len();
        if compound.pseudo_element != PseudoElement::None {
            if !is_last {
                pseudo_element = PseudoElement::Unsupported;
            } else {
                pseudo_element = compound.pseudo_element;
            }
        }
        specificity.add_assign(compound_specificity(compound));
    }

    Some(Selector {
        compounds,
        combinators,
        specificity,
        pseudo_element,
    })
}

fn compound_specificity(compound: &CompoundSelector) -> Specificity {
    let mut spec = Specificity {
        inline: 0,
        id: compound.ids.len().min(u16::MAX as usize) as u16,
        class_attr_pseudo: (compound.classes.len() + compound.attrs.len()).min(u16::MAX as usize)
            as u16,
        tag: u16::from(compound.tag.is_some())
            + u16::from(compound.pseudo_element != PseudoElement::None),
    };
    for pseudo in &compound.pseudos {
        match pseudo {
            PseudoClass::Where(_) => {}
            PseudoClass::Not(list) | PseudoClass::Is(list) => {
                if let Some(max_inner) = list.iter().map(|s| s.specificity).max() {
                    spec.add_assign(max_inner);
                }
            }
            _ => {
                spec.class_attr_pseudo = spec.class_attr_pseudo.saturating_add(1);
            }
        }
    }
    spec
}

fn parse_compound_selector(input: &mut Parser<'_, '_>, nesting: usize) -> Option<CompoundSelector> {
    let mut compound = CompoundSelector::default();
    let mut any = false;

    // Optional type or universal selector at start of compound.
    let state = input.state();
    match input.next_including_whitespace() {
        Ok(Token::Ident(ident)) => {
            let ident_str = ident.as_ref().to_owned();
            // Handle optional namespace prefix like `epub|p` or `svg|image`.
            let after_ident = input.state();
            if matches!(input.next_including_whitespace(), Ok(Token::Delim('|'))) {
                match input.next_including_whitespace() {
                    Ok(Token::Ident(local)) => {
                        compound.tag = Some(local.to_ascii_lowercase());
                        any = true;
                    }
                    Ok(Token::Delim('*')) => {
                        any = true;
                    }
                    _ => return None,
                }
            } else {
                input.reset(&after_ident);
                compound.tag = Some(ident_str.to_ascii_lowercase());
                any = true;
            }
        }
        Ok(Token::Delim('*')) => {
            let after_star = input.state();
            if matches!(input.next_including_whitespace(), Ok(Token::Delim('|'))) {
                match input.next_including_whitespace() {
                    Ok(Token::Ident(local)) => {
                        compound.tag = Some(local.to_ascii_lowercase());
                    }
                    Ok(Token::Delim('*')) => {}
                    _ => return None,
                }
            } else {
                input.reset(&after_star);
            }
            any = true;
        }
        _ => {
            input.reset(&state);
        }
    }

    // Zero or more subclass selectors (#id, .class, [attr], :pseudo, ::pseudo-elem).
    loop {
        let before = input.state();
        match input.next_including_whitespace() {
            Ok(Token::IDHash(id)) | Ok(Token::Hash(id)) => {
                compound.ids.push(id.as_ref().to_owned());
                any = true;
            }
            Ok(Token::Delim('.')) => {
                let Ok(Token::Ident(cls)) = input.next_including_whitespace() else {
                    return None;
                };
                compound.classes.push(cls.as_ref().to_owned());
                any = true;
            }
            Ok(Token::SquareBracketBlock) => {
                let attr = input
                    .parse_nested_block(|nested| {
                        parse_attr_selector(nested)
                            .ok_or_else(|| nested.new_custom_error::<(), ()>(()))
                    })
                    .ok()?;
                compound.attrs.push(attr);
                any = true;
            }
            Ok(Token::Colon) => {
                let double = {
                    let s2 = input.state();
                    if matches!(input.next_including_whitespace(), Ok(Token::Colon)) {
                        true
                    } else {
                        input.reset(&s2);
                        false
                    }
                };
                match input.next_including_whitespace() {
                    Ok(Token::Ident(name)) => {
                        let lower = name.to_ascii_lowercase();
                        if double
                            || matches!(
                                lower.as_str(),
                                "first-letter" | "first-line" | "before" | "after"
                            )
                        {
                            compound.pseudo_element = if lower == "first-letter" {
                                PseudoElement::FirstLetter
                            } else {
                                PseudoElement::Unsupported
                            };
                        } else {
                            let pc = match lower.as_str() {
                                "first-child" => PseudoClass::FirstChild,
                                "last-child" => PseudoClass::LastChild,
                                "only-child" => PseudoClass::OnlyChild,
                                "first-of-type" => PseudoClass::FirstOfType,
                                "last-of-type" => PseudoClass::LastOfType,
                                "only-of-type" => PseudoClass::OnlyOfType,
                                "empty" => PseudoClass::Empty,
                                "root" => PseudoClass::Root,
                                "link" | "any-link" => PseudoClass::Link,
                                "visited" | "hover" | "active" | "focus" | "focus-visible"
                                | "focus-within" | "target" | "checked" | "disabled" => {
                                    PseudoClass::Never
                                }
                                _ => return None,
                            };
                            compound.pseudos.push(pc);
                        }
                        any = true;
                    }
                    Ok(Token::Function(func)) => {
                        let lower = func.to_ascii_lowercase();
                        if double {
                            let _ = input.parse_nested_block(|nested| {
                                while nested.next().is_ok() {}
                                Ok::<(), ParseError<'_, ()>>(())
                            });
                            compound.pseudo_element = PseudoElement::Unsupported;
                            any = true;
                        } else {
                            let pc = input
                                .parse_nested_block(|nested| {
                                    parse_functional_pseudo(&lower, nested, nesting)
                                        .ok_or_else(|| nested.new_custom_error::<(), ()>(()))
                                })
                                .ok()?;
                            compound.pseudos.push(pc);
                            any = true;
                        }
                    }
                    _ => return None,
                }
            }
            Ok(Token::WhiteSpace(_))
            | Ok(Token::Delim('>'))
            | Ok(Token::Delim('+'))
            | Ok(Token::Delim('~')) => {
                input.reset(&before);
                break;
            }
            Ok(_) => {
                return None;
            }
            Err(_) => break,
        }
    }

    any.then_some(compound)
}

fn parse_functional_pseudo(
    name: &str,
    input: &mut Parser<'_, '_>,
    nesting: usize,
) -> Option<PseudoClass> {
    match name {
        "nth-child" => {
            let (a, b) = parse_nth(input).ok()?;
            Some(PseudoClass::NthChild(a, b))
        }
        "nth-last-child" => {
            let (a, b) = parse_nth(input).ok()?;
            Some(PseudoClass::NthLastChild(a, b))
        }
        "nth-of-type" => {
            let (a, b) = parse_nth(input).ok()?;
            Some(PseudoClass::NthOfType(a, b))
        }
        "nth-last-of-type" => {
            let (a, b) = parse_nth(input).ok()?;
            Some(PseudoClass::NthLastOfType(a, b))
        }
        "not" => {
            let inner = parse_selector_list(input, nesting + 1);
            if inner.is_empty() {
                None
            } else {
                Some(PseudoClass::Not(inner))
            }
        }
        "is" | "matches" | "-webkit-any" => {
            let inner = parse_selector_list(input, nesting + 1);
            if inner.is_empty() {
                None
            } else {
                Some(PseudoClass::Is(inner))
            }
        }
        "where" => {
            let inner = parse_selector_list(input, nesting + 1);
            if inner.is_empty() {
                None
            } else {
                Some(PseudoClass::Where(inner))
            }
        }
        "lang" => {
            input.skip_whitespace();
            let lang = match input.next().ok()? {
                Token::Ident(s) | Token::QuotedString(s) => s.to_ascii_lowercase(),
                _ => return None,
            };
            Some(PseudoClass::Lang(lang))
        }
        _ => None,
    }
}

fn parse_attr_selector(input: &mut Parser<'_, '_>) -> Option<AttrSelector> {
    input.skip_whitespace();
    let mut ns: Option<String> = None;
    let name = match input.next().ok()? {
        Token::Delim('*') => {
            input.expect_delim('|').ok()?;
            ns = Some("*".to_owned());
            input.expect_ident().ok()?.as_ref().to_owned()
        }
        Token::Ident(first) => {
            let first_str = first.as_ref().to_owned();
            let state = input.state();
            if matches!(input.next_including_whitespace(), Ok(Token::Delim('|'))) {
                ns = Some(first_str.to_ascii_lowercase());
                input.expect_ident().ok()?.as_ref().to_owned()
            } else {
                input.reset(&state);
                first_str
            }
        }
        _ => return None,
    };

    input.skip_whitespace();
    if input.is_exhausted() {
        return Some(AttrSelector {
            ns,
            name,
            op: AttrOp::Exists,
            value: String::new(),
            case_insensitive: false,
        });
    }

    let op = match input.next().ok()? {
        Token::Delim('=') => AttrOp::Exact,
        Token::IncludeMatch => AttrOp::Includes,
        Token::DashMatch => AttrOp::DashMatch,
        Token::PrefixMatch => AttrOp::Prefix,
        Token::SuffixMatch => AttrOp::Suffix,
        Token::SubstringMatch => AttrOp::Substring,
        _ => return None,
    };

    input.skip_whitespace();
    let value = match input.next().ok()? {
        Token::Ident(s) | Token::QuotedString(s) => s.as_ref().to_owned(),
        _ => return None,
    };

    input.skip_whitespace();
    let mut case_insensitive = false;
    if let Ok(Token::Ident(flag)) = input.next() {
        if flag.eq_ignore_ascii_case("i") {
            case_insensitive = true;
        } else if !flag.eq_ignore_ascii_case("s") {
            return None;
        }
    }

    Some(AttrSelector {
        ns,
        name,
        op,
        value,
        case_insensitive,
    })
}

// ============================================================================
// Selector Indexing & Matching
// ============================================================================

struct RuleIndex {
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    universal: Vec<usize>,
}

impl RuleIndex {
    fn build(rules: &[StyleRule]) -> Self {
        let mut index = Self {
            by_id: HashMap::new(),
            by_class: HashMap::new(),
            by_tag: HashMap::new(),
            universal: Vec::new(),
        };
        for (rule_idx, rule) in rules.iter().enumerate() {
            let Some(last) = rule.selector.compounds.last() else {
                continue;
            };
            // Place each rule into exactly one bucket (most selective key first)
            // so candidate lookup has zero duplicate rule indices.
            if let Some(id) = last.ids.first() {
                index.by_id.entry(id.clone()).or_default().push(rule_idx);
            } else if let Some(cls) = last.classes.first() {
                index
                    .by_class
                    .entry(cls.clone())
                    .or_default()
                    .push(rule_idx);
            } else if let Some(tag) = last.tag.as_ref() {
                index.by_tag.entry(tag.clone()).or_default().push(rule_idx);
            } else {
                index.universal.push(rule_idx);
            }
        }
        index
    }

    fn candidates(&self, node: &Node, out: &mut Vec<usize>) {
        out.clear();
        out.extend_from_slice(&self.universal);
        if let Some(list) = self.by_tag.get(node.tag()) {
            out.extend_from_slice(list);
        }
        if let Some(id) = node.attr("id") {
            if let Some(list) = self.by_id.get(id) {
                out.extend_from_slice(list);
            }
        }
        if !self.by_class.is_empty() {
            let mut seen_classes: Vec<&str> = Vec::new();
            for cls in node.classes() {
                if seen_classes.contains(&cls) {
                    continue;
                }
                seen_classes.push(cls);
                if let Some(list) = self.by_class.get(cls) {
                    out.extend_from_slice(list);
                }
            }
        }
    }
}

fn matches_selector(dom: &Dom, node_idx: usize, selector: &Selector) -> bool {
    if selector.compounds.is_empty() || !dom.nodes[node_idx].is_element() {
        return false;
    }
    matches_compound_chain(dom, node_idx, selector, selector.compounds.len() - 1)
}

fn matches_compound_chain(
    dom: &Dom,
    node_idx: usize,
    selector: &Selector,
    compound_idx: usize,
) -> bool {
    if !matches_compound(dom, node_idx, &selector.compounds[compound_idx]) {
        return false;
    }
    if compound_idx == 0 {
        return true;
    }
    let prev_compound = compound_idx - 1;
    let combinator = selector.combinators[prev_compound];
    match combinator {
        Combinator::Child => {
            let Some(parent) = dom.nodes[node_idx].parent else {
                return false;
            };
            matches_compound_chain(dom, parent, selector, prev_compound)
        }
        Combinator::Descendant => {
            let mut cur = dom.nodes[node_idx].parent;
            while let Some(ancestor) = cur {
                if matches_compound_chain(dom, ancestor, selector, prev_compound) {
                    return true;
                }
                cur = dom.nodes[ancestor].parent;
            }
            false
        }
        Combinator::NextSibling => {
            let Some(prev_elem) = prev_element_sibling(dom, node_idx) else {
                return false;
            };
            matches_compound_chain(dom, prev_elem, selector, prev_compound)
        }
        Combinator::SubsequentSibling => {
            let mut cur = prev_element_sibling(dom, node_idx);
            while let Some(sib) = cur {
                if matches_compound_chain(dom, sib, selector, prev_compound) {
                    return true;
                }
                cur = prev_element_sibling(dom, sib);
            }
            false
        }
    }
}

fn matches_compound(dom: &Dom, node_idx: usize, compound: &CompoundSelector) -> bool {
    let node = &dom.nodes[node_idx];
    if !node.is_element() {
        return false;
    }
    if let Some(tag) = compound.tag.as_deref() {
        if node.tag() != tag {
            return false;
        }
    }
    for id in &compound.ids {
        if node.attr("id") != Some(id.as_str()) {
            return false;
        }
    }
    for cls in &compound.classes {
        if !node.has_class(cls) {
            return false;
        }
    }
    for attr in &compound.attrs {
        if !matches_attr(node, attr) {
            return false;
        }
    }
    for pseudo in &compound.pseudos {
        if !matches_pseudo(dom, node_idx, pseudo) {
            return false;
        }
    }
    true
}

fn matches_attr(node: &Node, sel: &AttrSelector) -> bool {
    let Kind::Element { attrs, .. } = &node.kind else {
        return false;
    };
    let val = match sel.ns.as_deref() {
        Some("*") => attrs
            .iter()
            .find(|(k, _)| {
                let local = k.rsplit(':').next().unwrap_or(k);
                local.eq_ignore_ascii_case(&sel.name)
            })
            .map(|(_, v)| v.as_str()),
        Some(prefix) => {
            let qualified = format!("{prefix}:{}", sel.name);
            node.attr(&qualified)
        }
        None => node.attr(&sel.name),
    };
    let Some(actual) = val else {
        return false;
    };
    match sel.op {
        AttrOp::Exists => true,
        AttrOp::Exact => eq_str(actual, &sel.value, sel.case_insensitive),
        AttrOp::Includes => {
            !sel.value.is_empty()
                && !sel.value.contains(char::is_whitespace)
                && actual
                    .split_ascii_whitespace()
                    .any(|word| eq_str(word, &sel.value, sel.case_insensitive))
        }
        AttrOp::DashMatch => {
            eq_str(actual, &sel.value, sel.case_insensitive)
                || (actual.len() > sel.value.len()
                    && actual.as_bytes().get(sel.value.len()) == Some(&b'-')
                    && eq_str(&actual[..sel.value.len()], &sel.value, sel.case_insensitive))
        }
        AttrOp::Prefix => {
            !sel.value.is_empty() && starts_with_str(actual, &sel.value, sel.case_insensitive)
        }
        AttrOp::Suffix => {
            !sel.value.is_empty() && ends_with_str(actual, &sel.value, sel.case_insensitive)
        }
        AttrOp::Substring => {
            !sel.value.is_empty() && contains_str(actual, &sel.value, sel.case_insensitive)
        }
    }
}

fn eq_str(a: &str, b: &str, ci: bool) -> bool {
    if ci {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn starts_with_str(hay: &str, needle: &str, ci: bool) -> bool {
    if ci {
        hay.len() >= needle.len()
            && hay.is_char_boundary(needle.len())
            && hay[..needle.len()].eq_ignore_ascii_case(needle)
    } else {
        hay.starts_with(needle)
    }
}

fn ends_with_str(hay: &str, needle: &str, ci: bool) -> bool {
    if ci {
        hay.len() >= needle.len()
            && hay.is_char_boundary(hay.len() - needle.len())
            && hay[hay.len() - needle.len()..].eq_ignore_ascii_case(needle)
    } else {
        hay.ends_with(needle)
    }
}

fn contains_str(hay: &str, needle: &str, ci: bool) -> bool {
    if ci {
        hay.to_ascii_lowercase()
            .contains(&needle.to_ascii_lowercase())
    } else {
        hay.contains(needle)
    }
}

fn matches_pseudo(dom: &Dom, node_idx: usize, pseudo: &PseudoClass) -> bool {
    match pseudo {
        PseudoClass::FirstChild => element_sibling_index(dom, node_idx, false).0 == 1,
        PseudoClass::LastChild => {
            let (pos, total) = element_sibling_index(dom, node_idx, false);
            pos > 0 && pos == total
        }
        PseudoClass::OnlyChild => element_sibling_index(dom, node_idx, false) == (1, 1),
        PseudoClass::FirstOfType => element_sibling_index(dom, node_idx, true).0 == 1,
        PseudoClass::LastOfType => {
            let (pos, total) = element_sibling_index(dom, node_idx, true);
            pos > 0 && pos == total
        }
        PseudoClass::OnlyOfType => element_sibling_index(dom, node_idx, true) == (1, 1),
        PseudoClass::NthChild(a, b) => {
            let (pos, _) = element_sibling_index(dom, node_idx, false);
            matches_an_plus_b(pos as i32, *a, *b)
        }
        PseudoClass::NthLastChild(a, b) => {
            let (pos, total) = element_sibling_index(dom, node_idx, false);
            pos > 0 && matches_an_plus_b((total - pos + 1) as i32, *a, *b)
        }
        PseudoClass::NthOfType(a, b) => {
            let (pos, _) = element_sibling_index(dom, node_idx, true);
            matches_an_plus_b(pos as i32, *a, *b)
        }
        PseudoClass::NthLastOfType(a, b) => {
            let (pos, total) = element_sibling_index(dom, node_idx, true);
            pos > 0 && matches_an_plus_b((total - pos + 1) as i32, *a, *b)
        }
        PseudoClass::Empty => dom.nodes[node_idx].children.is_empty(),
        PseudoClass::Root => dom.nodes[node_idx].parent.is_none(),
        PseudoClass::Link => {
            dom.nodes[node_idx].tag() == "a" && dom.nodes[node_idx].attr("href").is_some()
        }
        PseudoClass::Lang(target) => {
            let mut cur = Some(node_idx);
            while let Some(idx) = cur {
                if let Some(lang) = dom.nodes[idx]
                    .attr("lang")
                    .or_else(|| dom.nodes[idx].attr("xml:lang"))
                {
                    let lower = lang.trim().to_ascii_lowercase();
                    return lower == *target
                        || (lower.len() > target.len()
                            && lower.starts_with(target.as_str())
                            && lower.as_bytes().get(target.len()) == Some(&b'-'));
                }
                cur = dom.nodes[idx].parent;
            }
            false
        }
        PseudoClass::Not(list) => !list.iter().any(|s| matches_selector(dom, node_idx, s)),
        PseudoClass::Is(list) | PseudoClass::Where(list) => {
            list.iter().any(|s| matches_selector(dom, node_idx, s))
        }
        PseudoClass::Never => false,
    }
}

fn matches_an_plus_b(pos: i32, a: i32, b: i32) -> bool {
    if pos <= 0 {
        return false;
    }
    if a == 0 {
        return pos == b;
    }
    let diff = pos - b;
    if (diff > 0 && a < 0) || (diff < 0 && a > 0) {
        return false;
    }
    diff % a == 0
}

fn prev_element_sibling(dom: &Dom, node_idx: usize) -> Option<usize> {
    let parent = dom.nodes[node_idx].parent?;
    let siblings = &dom.nodes[parent].children;
    let pos = siblings.iter().position(|&c| c == node_idx)?;
    siblings[..pos]
        .iter()
        .rev()
        .copied()
        .find(|&c| dom.nodes[c].is_element())
}

fn element_sibling_index(dom: &Dom, node_idx: usize, same_type: bool) -> (usize, usize) {
    let Some(parent) = dom.nodes[node_idx].parent else {
        return (1, 1);
    };
    let tag = dom.nodes[node_idx].tag();
    let mut pos = 0usize;
    let mut total = 0usize;
    for &child in &dom.nodes[parent].children {
        if !dom.nodes[child].is_element() {
            continue;
        }
        if same_type && dom.nodes[child].tag() != tag {
            continue;
        }
        total += 1;
        if child == node_idx {
            pos = total;
        }
    }
    (pos, total)
}

// ============================================================================
// Declaration Parser
// ============================================================================

fn parse_declaration_block(input: &mut Parser<'_, '_>) -> Vec<Declaration> {
    let mut decl_parser = StyleDeclParser {
        declarations: Vec::new(),
    };
    for _ in RuleBodyParser::new(input, &mut decl_parser) {}
    decl_parser.declarations
}

fn parse_inline_declarations(raw: &str) -> Vec<Declaration> {
    let slice = truncate_utf8(raw, 64 * 1024);
    let mut pi = ParserInput::new(slice);
    let mut parser = Parser::new(&mut pi);
    parse_declaration_block(&mut parser)
}

struct StyleDeclParser {
    declarations: Vec<Declaration>,
}

impl<'i> DeclarationParser<'i> for StyleDeclParser {
    type Declaration = ();
    type Error = ();

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
        _declaration_start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<'i, Self::Error>> {
        let (val_slice, important) = split_important(input);
        if val_slice.is_empty() {
            return Ok(());
        }
        let prop_name = name.to_ascii_lowercase();
        parse_property(&prop_name, val_slice, important, &mut self.declarations);
        Ok(())
    }
}

impl<'i> AtRuleParser<'i> for StyleDeclParser {
    type Prelude = ();
    type AtRule = ();
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for StyleDeclParser {
    type Prelude = ();
    type QualifiedRule = ();
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, (), ()> for StyleDeclParser {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

/// Consume the declaration value up to the delimiter and strip trailing `!important`.
fn split_important<'i>(input: &mut Parser<'i, '_>) -> (&'i str, bool) {
    let start = input.position();
    loop {
        let before_tok = input.position();
        let state = input.state();
        match input.next() {
            Ok(Token::Delim('!')) => {
                input.reset(&state);
                if input.try_parse(parse_important).is_ok() && input.is_exhausted() {
                    return (input.slice(start..before_tok).trim(), true);
                }
                let _ = input.next();
            }
            Ok(_) => {}
            Err(_) => {
                return (input.slice_from(start).trim(), false);
            }
        }
    }
}

fn parse_property(name: &str, raw_value: &str, important: bool, out: &mut Vec<Declaration>) {
    let mut push = |prop: Property| out.push(Declaration { prop, important });
    let mut pi = ParserInput::new(raw_value);
    let mut input = Parser::new(&mut pi);

    match name {
        "display" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::Display(Inheritable::Inherit)),
                    "initial" | "unset" => push(Property::Display(Inheritable::Initial)),
                    "none" => push(Property::Display(Inheritable::Value(Display::None))),
                    "inline" | "inline-block" | "inline-flex" | "inline-grid" | "inline-table"
                    | "ruby" | "ruby-base" | "ruby-text" | "contents" => {
                        push(Property::Display(Inheritable::Value(Display::Inline)));
                    }
                    "block" | "list-item" | "flex" | "grid" | "flow-root" | "table-caption"
                    | "table-row-group" | "table-header-group" | "table-footer-group" => {
                        push(Property::Display(Inheritable::Value(Display::Block)));
                    }
                    "table" => push(Property::Display(Inheritable::Value(Display::Table))),
                    "table-row" => push(Property::Display(Inheritable::Value(Display::Row))),
                    "table-cell" => push(Property::Display(Inheritable::Value(Display::Cell))),
                    _ => {}
                }
            }
        }
        "margin" => {
            let vals = parse_four_sided_length_or_auto(&mut input);
            if let Some(sides) = vals {
                for (i, v) in sides.into_iter().enumerate() {
                    push(Property::MarginSide(i, v));
                }
            }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            let side = side_index(name);
            if let Some(v) = parse_length_or_auto(&mut input) {
                push(Property::MarginSide(side, v));
            }
        }
        "padding" => {
            if let Some(sides) = parse_four_sided_nonneg_length(&mut input) {
                for (i, v) in sides.into_iter().enumerate() {
                    push(Property::PaddingSide(i, v));
                }
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            let side = side_index(name);
            if let Some(v) = parse_nonneg_length(&mut input) {
                push(Property::PaddingSide(side, v));
            }
        }
        "border" => {
            parse_border_shorthand(&mut input, [true; 4], important, out);
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let mut mask = [false; 4];
            mask[side_index(name)] = true;
            parse_border_shorthand(&mut input, mask, important, out);
        }
        "border-width" => {
            if let Some(sides) = parse_four_sided_border_width(&mut input) {
                for (i, v) in sides.into_iter().enumerate() {
                    push(Property::BorderWidthSide(i, v));
                }
            }
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            let side = side_index(name);
            if let Some(v) = parse_border_width(&mut input) {
                push(Property::BorderWidthSide(side, v));
            }
        }
        "border-style" => {
            if let Some(sides) = parse_four_sided_border_style(&mut input) {
                for (i, v) in sides.into_iter().enumerate() {
                    push(Property::BorderStyleSide(i, v));
                }
            }
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            let side = side_index(name);
            if let Some(v) = parse_border_style(&mut input) {
                push(Property::BorderStyleSide(side, v));
            }
        }
        "border-color" => {
            let mut colors = Vec::new();
            while colors.len() < 4 && !input.is_exhausted() {
                let Some(color) = parse_color_component(&mut input) else {
                    break;
                };
                colors.push(color);
            }
            if let Some(sides) = expand_four(&colors).filter(|_| input.is_exhausted()) {
                for (side, color) in sides.into_iter().enumerate() {
                    push(Property::BorderColor(side, color));
                }
            }
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            if let Some(color) = parse_inheritable_color(raw_value) {
                push(Property::BorderColor(side_index(name), color));
            }
        }
        "border-radius"
        | "-webkit-border-radius"
        | "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => {
            if let Some(len) = parse_nonneg_length(&mut input) {
                push(Property::BorderRadius(len));
            }
        }
        "box-shadow" | "text-shadow" => {
            if let Some(shadow) = parse_shadow(&mut input, name == "box-shadow") {
                push(if name == "box-shadow" {
                    Property::BoxShadow(shadow)
                } else {
                    Property::TextShadow(shadow)
                });
            }
        }
        "background-color" => {
            if let Some(color) = parse_inheritable_color(raw_value) {
                push(Property::BackgroundColor(color));
            }
        }
        "background-image" => {
            if let Some(image) = parse_background_image(&mut input).filter(|_| input.is_exhausted())
            {
                push(Property::BackgroundImage(image));
            }
        }
        "background-size" => {
            if let Some(size) = parse_background_size(&mut input).filter(|_| input.is_exhausted()) {
                push(Property::BackgroundSize(size));
            }
        }
        "background-position" => {
            if let Some(position) =
                parse_background_position(&mut input).filter(|_| input.is_exhausted())
            {
                push(Property::BackgroundPosition(position));
            }
        }
        "background-repeat" => {
            if let Some(repeat) =
                parse_background_repeat(&mut input).filter(|_| input.is_exhausted())
            {
                push(Property::BackgroundRepeat(repeat));
            }
        }
        "background" => {
            if let Some(props) = parse_background_shorthand(&mut input) {
                for prop in props {
                    push(prop);
                }
            }
        }
        "color" => {
            if let Some(color) = parse_inheritable_color(raw_value) {
                push(Property::Color(color));
            }
        }
        "text-align" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::TextAlign(Inheritable::Inherit)),
                    "initial" | "unset" => push(Property::TextAlign(Inheritable::Initial)),
                    "left" | "start" => push(Property::TextAlign(Inheritable::Value(Align::Left))),
                    "center" => push(Property::TextAlign(Inheritable::Value(Align::Center))),
                    "right" | "end" => push(Property::TextAlign(Inheritable::Value(Align::Right))),
                    "justify" => push(Property::TextAlign(Inheritable::Value(Align::Justify))),
                    _ => {}
                }
            }
        }
        "text-indent" | "duokan-text-indent" | "-duokan-text-indent" | "-dk-text-indent" => {
            if let Some(v) = parse_inheritable_length(&mut input) {
                push(Property::TextIndent(v));
            }
        }
        "letter-spacing" => {
            if raw_value.eq_ignore_ascii_case("normal") || raw_value.eq_ignore_ascii_case("unset") {
                push(Property::LetterSpacing(Inheritable::Initial));
            } else if let Some(length) =
                parse_inheritable_length(&mut input).filter(|_| input.is_exhausted())
            {
                push(Property::LetterSpacing(length));
            }
        }
        "break-before" | "page-break-before" | "break-after" | "page-break-after"
        | "break-inside" | "page-break-inside" => {
            if let Ok(value) = input.expect_ident_cloned() {
                let side = if name.ends_with("before") {
                    0
                } else if name.ends_with("after") {
                    1
                } else {
                    2
                };
                let value = match value.to_ascii_lowercase().as_str() {
                    "inherit" => Some(Inheritable::Inherit),
                    "auto" | "initial" | "unset" => Some(Inheritable::Initial),
                    "avoid" | "avoid-page" => Some(Inheritable::Value(Break::Avoid)),
                    "page" | "always" | "left" | "right" | "recto" | "verso" if side != 2 => {
                        Some(Inheritable::Value(Break::Page))
                    }
                    _ => None,
                };
                if let Some(value) = value.filter(|_| input.is_exhausted()) {
                    push(Property::Break(side, value));
                }
            }
        }
        "line-height" => {
            if let Some(lh) = parse_line_height(&mut input) {
                push(Property::LineHeight(lh));
            }
        }
        "font-size" => {
            if let Some(fs) = parse_font_size(&mut input) {
                push(Property::FontSize(fs));
            }
        }
        "font-weight" => {
            if let Some(fw) = parse_font_weight(&mut input) {
                push(Property::FontWeight(fw));
            }
        }
        "font-style" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::FontStyle(Inheritable::Inherit)),
                    "initial" | "unset" | "normal" => {
                        push(Property::FontStyle(Inheritable::Value(false)));
                    }
                    "italic" | "oblique" => push(Property::FontStyle(Inheritable::Value(true))),
                    _ => {}
                }
            }
        }
        "font-family" => {
            let trimmed = raw_value.trim();
            if trimmed.eq_ignore_ascii_case("inherit") {
                push(Property::FontFamily(Inheritable::Inherit));
            } else if trimmed.eq_ignore_ascii_case("initial")
                || trimmed.eq_ignore_ascii_case("unset")
            {
                push(Property::FontFamily(Inheritable::Initial));
            } else {
                let families = parse_font_families(&mut input);
                if !families.is_empty() {
                    push(Property::FontFamily(Inheritable::Value(families)));
                }
            }
        }
        "font" => {
            parse_font_shorthand(&mut input, important, out);
        }
        "float" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::Float(Inheritable::Inherit)),
                    "initial" | "unset" | "none" => {
                        push(Property::Float(Inheritable::Value(Float::None)));
                    }
                    "left" => push(Property::Float(Inheritable::Value(Float::Left))),
                    "right" => push(Property::Float(Inheritable::Value(Float::Right))),
                    _ => {}
                }
            }
        }
        "initial-letter" | "-webkit-initial-letter" => {
            if let Ok(tok) = input.next() {
                match tok {
                    Token::Ident(id)
                        if id.eq_ignore_ascii_case("normal") || id.eq_ignore_ascii_case("none") =>
                    {
                        push(Property::InitialLetter(0.0));
                    }
                    Token::Number { value, .. } if value.is_finite() => {
                        push(Property::InitialLetter(value.clamp(0.0, 10.0)));
                    }
                    _ => {}
                }
            }
        }
        "writing-mode" | "-webkit-writing-mode" | "-epub-writing-mode" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::WritingMode(Inheritable::Inherit)),
                    "initial" | "unset" | "horizontal-tb" | "lr-tb" | "rl-tb" => {
                        push(Property::WritingMode(Inheritable::Value(false)));
                    }
                    "vertical-rl" | "vertical-lr" | "tb-rl" | "tb-lr" => {
                        push(Property::WritingMode(Inheritable::Value(true)));
                    }
                    _ => {}
                }
            }
        }
        "width" => {
            if let Some(v) = parse_nonneg_length_or_auto(&mut input) {
                push(Property::Width(v));
            }
        }
        "height" => {
            if let Some(v) = parse_nonneg_length_or_auto(&mut input) {
                push(Property::Height(v));
            }
        }
        "min-width" => {
            if let Some(v) = parse_nonneg_length_or_auto(&mut input) {
                push(Property::MinWidth(v));
            }
        }
        "max-width" => {
            if let Some(v) = parse_nonneg_length_or_auto(&mut input) {
                push(Property::MaxWidth(v));
            }
        }
        "min-height" => {
            if let Some(v) = parse_nonneg_length_or_auto(&mut input) {
                push(Property::MinHeight(v));
            }
        }
        "max-height" => {
            if let Some(v) = parse_nonneg_length_or_auto(&mut input) {
                push(Property::MaxHeight(v));
            }
        }
        "duokan-bleed" | "-duokan-bleed" | "-dk-bleed" => {
            if let Some(bleed) = parse_duokan_bleed(raw_value) {
                push(Property::Bleed(bleed));
            }
        }
        "duokan-image-single" | "-duokan-image-single" => {
            if let Some(single) = parse_duokan_single(raw_value) {
                push(Property::Single(single));
            }
        }
        "vertical-align" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::VerticalAlign(Inheritable::Inherit)),
                    "initial" | "unset" | "baseline" => {
                        push(Property::VerticalAlign(Inheritable::Initial));
                    }
                    "top" | "text-top" => {
                        push(Property::VerticalAlign(Inheritable::Value(
                            VerticalAlign::Top,
                        )));
                    }
                    "middle" => {
                        push(Property::VerticalAlign(Inheritable::Value(
                            VerticalAlign::Middle,
                        )));
                    }
                    "bottom" | "text-bottom" => {
                        push(Property::VerticalAlign(Inheritable::Value(
                            VerticalAlign::Bottom,
                        )));
                    }
                    _ => {}
                }
            }
        }
        "border-collapse" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::BorderCollapse(Inheritable::Inherit)),
                    "initial" | "unset" | "separate" => {
                        push(Property::BorderCollapse(Inheritable::Value(false)));
                    }
                    "collapse" => {
                        push(Property::BorderCollapse(Inheritable::Value(true)));
                    }
                    _ => {}
                }
            }
        }
        "border-spacing" => {
            if let Some(v) = parse_inheritable_length(&mut input) {
                push(Property::BorderSpacing(v));
            }
        }
        "white-space" => {
            if let Ok(ident) = input.expect_ident() {
                match ident.to_ascii_lowercase().as_str() {
                    "inherit" => push(Property::PreserveSpace(Inheritable::Inherit)),
                    "initial" | "unset" | "normal" | "nowrap" | "collapse" => {
                        push(Property::PreserveSpace(Inheritable::Value(false)));
                    }
                    "pre" | "pre-wrap" | "pre-line" | "break-spaces" => {
                        push(Property::PreserveSpace(Inheritable::Value(true)));
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn side_index(name: &str) -> usize {
    if name.contains("top") {
        0
    } else if name.contains("right") {
        1
    } else if name.contains("bottom") {
        2
    } else {
        3
    }
}

fn parse_length_token(input: &mut Parser<'_, '_>) -> Option<LengthValue> {
    input.skip_whitespace();
    match input.next().ok()? {
        Token::Dimension { value, unit, .. } if value.is_finite() => {
            match unit.to_ascii_lowercase().as_str() {
                "px" => Some(LengthValue::Px(*value)),
                "pt" => Some(LengthValue::Pt(*value)),
                "in" => Some(LengthValue::In(*value)),
                "cm" => Some(LengthValue::Cm(*value)),
                "mm" => Some(LengthValue::Mm(*value)),
                "pc" => Some(LengthValue::Pc(*value)),
                "q" => Some(LengthValue::Q(*value)),
                "em" => Some(LengthValue::Em(*value)),
                "rem" => Some(LengthValue::Rem(*value)),
                "ex" => Some(LengthValue::Ex(*value)),
                "ch" => Some(LengthValue::Ch(*value)),
                "vw" => Some(LengthValue::Vw(*value)),
                "vh" => Some(LengthValue::Vh(*value)),
                _ => None,
            }
        }
        Token::Percentage { unit_value, .. } if unit_value.is_finite() => {
            Some(LengthValue::Percent(*unit_value))
        }
        Token::Number { value, .. } if *value == 0.0 => Some(LengthValue::Px(0.0)),
        _ => None,
    }
}

fn parse_nonneg_length(input: &mut Parser<'_, '_>) -> Option<LengthValue> {
    let len = parse_length_token(input)?;
    let val = match len {
        LengthValue::Px(v)
        | LengthValue::Pt(v)
        | LengthValue::In(v)
        | LengthValue::Cm(v)
        | LengthValue::Mm(v)
        | LengthValue::Pc(v)
        | LengthValue::Q(v)
        | LengthValue::Em(v)
        | LengthValue::Rem(v)
        | LengthValue::Ex(v)
        | LengthValue::Ch(v)
        | LengthValue::Vw(v)
        | LengthValue::Vh(v)
        | LengthValue::Percent(v) => v,
    };
    (val >= 0.0).then_some(len)
}

fn parse_length_or_auto(input: &mut Parser<'_, '_>) -> Option<LengthOrAuto> {
    input.skip_whitespace();
    let state = input.state();
    if let Ok(Token::Ident(id)) = input.next() {
        return match id.to_ascii_lowercase().as_str() {
            "auto" | "none" => Some(LengthOrAuto::Auto),
            "inherit" => Some(LengthOrAuto::Inherit),
            "initial" | "unset" => Some(LengthOrAuto::Initial),
            _ => None,
        };
    }
    input.reset(&state);
    parse_length_token(input).map(LengthOrAuto::Length)
}

fn parse_nonneg_length_or_auto(input: &mut Parser<'_, '_>) -> Option<LengthOrAuto> {
    let val = parse_length_or_auto(input)?;
    match val {
        LengthOrAuto::Length(len) => {
            let num = match len {
                LengthValue::Px(v)
                | LengthValue::Pt(v)
                | LengthValue::In(v)
                | LengthValue::Cm(v)
                | LengthValue::Mm(v)
                | LengthValue::Pc(v)
                | LengthValue::Q(v)
                | LengthValue::Em(v)
                | LengthValue::Rem(v)
                | LengthValue::Ex(v)
                | LengthValue::Ch(v)
                | LengthValue::Vw(v)
                | LengthValue::Vh(v)
                | LengthValue::Percent(v) => v,
            };
            (num >= 0.0).then_some(LengthOrAuto::Length(len))
        }
        other => Some(other),
    }
}

fn parse_inheritable_length(input: &mut Parser<'_, '_>) -> Option<Inheritable<LengthValue>> {
    input.skip_whitespace();
    let state = input.state();
    if let Ok(Token::Ident(id)) = input.next() {
        return match id.to_ascii_lowercase().as_str() {
            "inherit" => Some(Inheritable::Inherit),
            "initial" | "unset" => Some(Inheritable::Initial),
            _ => None,
        };
    }
    input.reset(&state);
    parse_length_token(input).map(Inheritable::Value)
}

fn expand_four<T: Copy>(items: &[T]) -> Option<[T; 4]> {
    match items {
        [a] => Some([*a, *a, *a, *a]),
        [v, h] => Some([*v, *h, *v, *h]),
        [t, h, b] => Some([*t, *h, *b, *h]),
        [t, r, b, l] => Some([*t, *r, *b, *l]),
        _ => None,
    }
}

fn parse_four_sided_length_or_auto(input: &mut Parser<'_, '_>) -> Option<[LengthOrAuto; 4]> {
    let mut vals = Vec::new();
    while !input.is_exhausted() {
        vals.push(parse_length_or_auto(input)?);
        input.skip_whitespace();
    }
    expand_four(&vals)
}

fn parse_four_sided_nonneg_length(input: &mut Parser<'_, '_>) -> Option<[LengthValue; 4]> {
    let mut vals = Vec::new();
    while !input.is_exhausted() {
        vals.push(parse_nonneg_length(input)?);
        input.skip_whitespace();
    }
    expand_four(&vals)
}

fn parse_border_width(input: &mut Parser<'_, '_>) -> Option<LengthValue> {
    input.skip_whitespace();
    let state = input.state();
    if let Ok(Token::Ident(id)) = input.next() {
        return match id.to_ascii_lowercase().as_str() {
            "thin" => Some(LengthValue::Px(1.0)),
            "medium" => Some(LengthValue::Px(3.0)),
            "thick" => Some(LengthValue::Px(5.0)),
            _ => None,
        };
    }
    input.reset(&state);
    parse_nonneg_length(input)
}

fn parse_four_sided_border_width(input: &mut Parser<'_, '_>) -> Option<[LengthValue; 4]> {
    let mut vals = Vec::new();
    while !input.is_exhausted() {
        vals.push(parse_border_width(input)?);
        input.skip_whitespace();
    }
    expand_four(&vals)
}

fn parse_border_style(input: &mut Parser<'_, '_>) -> Option<BorderStyleValue> {
    input.skip_whitespace();
    let ident = input.expect_ident().ok()?;
    match ident.to_ascii_lowercase().as_str() {
        "none" | "hidden" => Some(BorderStyleValue::None),
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(BorderStyleValue::Visible)
        }
        _ => None,
    }
}

fn parse_four_sided_border_style(input: &mut Parser<'_, '_>) -> Option<[BorderStyleValue; 4]> {
    let mut vals = Vec::new();
    while !input.is_exhausted() {
        vals.push(parse_border_style(input)?);
        input.skip_whitespace();
    }
    expand_four(&vals)
}

fn parse_border_shorthand(
    input: &mut Parser<'_, '_>,
    sides: [bool; 4],
    important: bool,
    out: &mut Vec<Declaration>,
) {
    let mut width: Option<LengthValue> = None;
    let mut style: Option<BorderStyleValue> = None;
    let mut color: Option<ColorValue> = None;

    while !input.is_exhausted() {
        input.skip_whitespace();
        if input.is_exhausted() {
            break;
        }
        let state = input.state();
        if style.is_none() {
            if let Some(st) = parse_border_style(input) {
                style = Some(st);
                continue;
            }
            input.reset(&state);
        }
        if width.is_none() {
            if let Some(w) = parse_border_width(input) {
                width = Some(w);
                continue;
            }
            input.reset(&state);
        }
        // Try parsing one token or function as color.
        let tok_start = input.position();
        if input.next().is_ok() {
            let slice = input.slice_from(tok_start).trim();
            if color.is_none() {
                if let Some(c) = parse_color_value(slice) {
                    color = Some(c);
                    continue;
                }
            }
        } else {
            break;
        }
    }

    if width.is_none() && style.is_none() && color.is_none() {
        return;
    }

    let resolved_style = style.unwrap_or_else(|| {
        if matches!(width, Some(LengthValue::Px(v)) if v == 0.0) {
            BorderStyleValue::None
        } else if width.is_some() || color.is_some() {
            BorderStyleValue::Visible
        } else {
            BorderStyleValue::None
        }
    });
    let resolved_width = match (width, resolved_style) {
        (_, BorderStyleValue::None) => LengthValue::Px(0.0),
        (Some(w), BorderStyleValue::Visible) => w,
        (None, BorderStyleValue::Visible) => LengthValue::Px(3.0),
    };

    for (i, enabled) in sides.into_iter().enumerate() {
        if enabled {
            out.push(Declaration {
                prop: Property::BorderStyleSide(i, resolved_style),
                important,
            });
            out.push(Declaration {
                prop: Property::BorderWidthSide(i, resolved_width),
                important,
            });
            out.push(Declaration {
                prop: Property::BorderColor(
                    i,
                    Inheritable::Value(color.unwrap_or(ColorValue::CurrentColor)),
                ),
                important,
            });
        }
    }
}

fn parse_color_value(raw: &str) -> Option<ColorValue> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("transparent") {
        return Some(ColorValue::Transparent);
    }
    if trimmed.eq_ignore_ascii_case("currentcolor") {
        return Some(ColorValue::CurrentColor);
    }
    let parsed = csscolorparser::parse(trimmed).ok()?;
    let [r, g, b, a] = parsed.to_array();
    if a <= 0.001 {
        return Some(ColorValue::Transparent);
    }
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let blended = (lum * a + (1.0 - a)).clamp(0.0, 1.0);
    Some(ColorValue::Gray((blended * 255.0).round() as u8))
}

fn parse_color_component(input: &mut Parser<'_, '_>) -> Option<Inheritable<ColorValue>> {
    input.skip_whitespace();
    let start = input.position();
    let token = input.next().ok()?;
    if matches!(token, Token::Function(_)) {
        input
            .parse_nested_block(|inner| {
                while inner.next().is_ok() {}
                Ok::<(), ParseError<'_, ()>>(())
            })
            .ok()?;
    }
    parse_inheritable_color(input.slice_from(start))
}

fn parse_inheritable_color(raw: &str) -> Option<Inheritable<ColorValue>> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("inherit") {
        return Some(Inheritable::Inherit);
    }
    if trimmed.eq_ignore_ascii_case("initial") || trimmed.eq_ignore_ascii_case("unset") {
        return Some(Inheritable::Initial);
    }
    parse_color_value(trimmed).map(Inheritable::Value)
}

fn parse_shadow(
    input: &mut Parser<'_, '_>,
    box_shadow: bool,
) -> Option<Inheritable<Option<RawShadow>>> {
    if let Ok(value) = input.try_parse(css_wide) {
        return input.is_exhausted().then_some(value);
    }
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return input.is_exhausted().then_some(Inheritable::Value(None));
    }
    let mut lengths = [LengthValue::Px(0.0); 4];
    let mut count = 0;
    let mut color = None;
    while !input.is_exhausted() {
        if let Ok(length) = input.try_parse(|input| parse_length_token(input).ok_or(())) {
            *lengths.get_mut(count)? = length;
            count += 1;
        } else if color.is_none() {
            let Inheritable::Value(value) = parse_color_component(input)? else {
                return None;
            };
            color = Some(value);
        } else {
            return None;
        }
    }
    (count >= 2 && (box_shadow || count <= 3)).then_some(Inheritable::Value(Some(RawShadow {
        lengths,
        color: color.unwrap_or(ColorValue::CurrentColor),
    })))
}

fn resolve_background_urls(declarations: &mut Vec<Declaration>, base: &str) {
    declarations.retain_mut(|decl| {
        if let Property::BackgroundImage(Inheritable::Value(Some(href))) = &mut decl.prop {
            let Some(key) = resolve_safe_key(base, href) else {
                return false;
            };
            *href = Arc::from(key);
        }
        true
    });
}

fn css_wide<T>(input: &mut Parser<'_, '_>) -> Result<Inheritable<T>, ()> {
    let ident = input.expect_ident().map_err(|_| ())?;
    match ident.to_ascii_lowercase().as_str() {
        "inherit" => Ok(Inheritable::Inherit),
        "initial" | "unset" => Ok(Inheritable::Initial),
        _ => Err(()),
    }
}

fn parse_background_image(input: &mut Parser<'_, '_>) -> Option<Inheritable<Option<Arc<str>>>> {
    if let Ok(value) = input.try_parse(css_wide) {
        return Some(value);
    }
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Some(Inheritable::Value(None));
    }
    let url = input.expect_url().ok()?;
    Some(Inheritable::Value(Some(Arc::from(url.as_ref()))))
}

fn parse_background_size(input: &mut Parser<'_, '_>) -> Option<Inheritable<RawBackgroundSize>> {
    if let Ok(value) = input.try_parse(css_wide) {
        return Some(value);
    }
    let value = if input
        .try_parse(|input| input.expect_ident_matching("contain"))
        .is_ok()
    {
        RawBackgroundSize::Contain
    } else if input
        .try_parse(|input| input.expect_ident_matching("cover"))
        .is_ok()
    {
        RawBackgroundSize::Cover
    } else {
        let axis = |input: &mut Parser<'_, '_>| match parse_nonneg_length_or_auto(input) {
            Some(LengthOrAuto::Auto) => Ok(None),
            Some(LengthOrAuto::Length(length)) => Ok(Some(length)),
            _ => Err(()),
        };
        let x = axis(input).ok()?;
        let y = input.try_parse(axis).ok().flatten();
        if x.is_none() && y.is_none() {
            RawBackgroundSize::Auto
        } else {
            RawBackgroundSize::Dimensions([x, y])
        }
    };
    Some(Inheritable::Value(value))
}

fn parse_background_position(input: &mut Parser<'_, '_>) -> Option<Inheritable<[f32; 2]>> {
    if let Ok(value) = input.try_parse(css_wide) {
        return Some(value);
    }
    let axis = |input: &mut Parser<'_, '_>| match input.next() {
        Ok(Token::Percentage { unit_value, .. }) if unit_value.is_finite() => {
            Ok((None, *unit_value))
        }
        Ok(Token::Number { value, .. }) if *value == 0.0 => Ok((None, 0.0)),
        Ok(Token::Ident(ident)) => match ident.to_ascii_lowercase().as_str() {
            "left" => Ok((Some(0), 0.0)),
            "right" => Ok((Some(0), 1.0)),
            "top" => Ok((Some(1), 0.0)),
            "bottom" => Ok((Some(1), 1.0)),
            "center" => Ok((None, 0.5)),
            _ => Err(()),
        },
        _ => Err(()),
    };
    let (first, a) = input.try_parse(axis).ok()?;
    let second = input.try_parse(axis).ok();
    let position = match (first, second) {
        (Some(1), Some((Some(1), _))) | (Some(0), Some((Some(0), _))) => return None,
        (Some(1), Some((_, b))) | (None, Some((Some(0), b))) => [b, a],
        (_, Some((_, b))) => [a, b],
        (Some(1), None) => [0.5, a],
        (_, None) => [a, 0.5],
    };
    Some(Inheritable::Value(position))
}

fn parse_background_repeat(input: &mut Parser<'_, '_>) -> Option<Inheritable<[bool; 2]>> {
    if let Ok(value) = input.try_parse(css_wide) {
        return Some(value);
    }
    let repeat = |input: &mut Parser<'_, '_>| match input.expect_ident().map_err(|_| ())?.as_ref() {
        ident if ident.eq_ignore_ascii_case("repeat") => Ok(true),
        ident if ident.eq_ignore_ascii_case("no-repeat") => Ok(false),
        _ => Err(()),
    };
    let value = if input
        .try_parse(|input| input.expect_ident_matching("repeat-x"))
        .is_ok()
    {
        [true, false]
    } else if input
        .try_parse(|input| input.expect_ident_matching("repeat-y"))
        .is_ok()
    {
        [false, true]
    } else {
        let x = input.try_parse(repeat).ok()?;
        [x, input.try_parse(repeat).unwrap_or(x)]
    };
    Some(Inheritable::Value(value))
}

fn parse_background_shorthand(input: &mut Parser<'_, '_>) -> Option<[Property; 5]> {
    let mut image = Inheritable::Initial;
    let mut size = Inheritable::Initial;
    let mut position = Inheritable::Initial;
    let mut repeat = Inheritable::Initial;
    let mut color = Inheritable::Initial;
    if input
        .try_parse(|input| input.expect_ident_matching("inherit"))
        .is_ok()
        && input.is_exhausted()
    {
        image = Inheritable::Inherit;
        size = Inheritable::Inherit;
        position = Inheritable::Inherit;
        repeat = Inheritable::Inherit;
        color = Inheritable::Inherit;
    } else {
        while !input.is_exhausted() {
            if let Ok(value) = input.try_parse(|input| parse_background_image(input).ok_or(())) {
                image = value;
            } else if let Ok(value) =
                input.try_parse(|input| parse_background_repeat(input).ok_or(()))
            {
                repeat = value;
            } else if let Ok(value) =
                input.try_parse(|input| parse_background_position(input).ok_or(()))
            {
                position = value;
                if input.try_parse(|input| input.expect_delim('/')).is_ok() {
                    size = parse_background_size(input)?;
                }
            } else {
                let start = input.position();
                let token = input.next().ok()?.clone();
                if matches!(token, Token::Function(_)) {
                    input
                        .parse_nested_block(|inner| {
                            while inner.next().is_ok() {}
                            Ok::<(), ParseError<'_, ()>>(())
                        })
                        .ok()?;
                }
                if let Some(value) = parse_color_value(input.slice_from(start).trim()) {
                    color = Inheritable::Value(value);
                } else if !matches!(token, Token::Ident(ref ident) if ["scroll", "fixed", "local", "padding-box", "border-box", "content-box"].iter().any(|v| ident.eq_ignore_ascii_case(v)))
                {
                    return None;
                }
            }
        }
    }
    Some([
        Property::BackgroundImage(image),
        Property::BackgroundSize(size),
        Property::BackgroundPosition(position),
        Property::BackgroundRepeat(repeat),
        Property::BackgroundColor(color),
    ])
}

fn parse_line_height(input: &mut Parser<'_, '_>) -> Option<LineHeightValue> {
    input.skip_whitespace();
    let state = input.state();
    match input.next().ok()? {
        Token::Ident(id) if id.eq_ignore_ascii_case("normal") => Some(LineHeightValue::Normal),
        Token::Ident(id) if id.eq_ignore_ascii_case("inherit") => Some(LineHeightValue::Inherit),
        Token::Ident(id)
            if id.eq_ignore_ascii_case("initial") || id.eq_ignore_ascii_case("unset") =>
        {
            Some(LineHeightValue::Normal)
        }
        Token::Number { value, .. } if value.is_finite() && *value >= 0.0 => {
            Some(LineHeightValue::Number(*value))
        }
        _ => {
            input.reset(&state);
            parse_nonneg_length(input).map(LineHeightValue::Length)
        }
    }
}

fn parse_font_size(input: &mut Parser<'_, '_>) -> Option<FontSizeValue> {
    input.skip_whitespace();
    let state = input.state();
    if let Ok(Token::Ident(id)) = input.next() {
        return match id.to_ascii_lowercase().as_str() {
            "inherit" => Some(FontSizeValue::Inherit),
            "initial" | "unset" => Some(FontSizeValue::Initial),
            "xx-small" => Some(FontSizeValue::Keyword(0.6)),
            "x-small" => Some(FontSizeValue::Keyword(0.75)),
            "small" => Some(FontSizeValue::Keyword(0.89)),
            "medium" => Some(FontSizeValue::Keyword(1.0)),
            "large" => Some(FontSizeValue::Keyword(1.2)),
            "x-large" => Some(FontSizeValue::Keyword(1.5)),
            "xx-large" => Some(FontSizeValue::Keyword(2.0)),
            "xxx-large" => Some(FontSizeValue::Keyword(3.0)),
            "smaller" => Some(FontSizeValue::Smaller),
            "larger" => Some(FontSizeValue::Larger),
            _ => None,
        };
    }
    input.reset(&state);
    parse_nonneg_length(input).map(FontSizeValue::Length)
}

fn parse_font_weight(input: &mut Parser<'_, '_>) -> Option<FontWeightValue> {
    input.skip_whitespace();
    match input.next().ok()? {
        Token::Ident(id) => match id.to_ascii_lowercase().as_str() {
            "normal" => Some(FontWeightValue::Normal),
            "bold" => Some(FontWeightValue::Bold),
            "bolder" => Some(FontWeightValue::Bolder),
            "lighter" => Some(FontWeightValue::Lighter),
            "inherit" => Some(FontWeightValue::Inherit),
            "initial" | "unset" => Some(FontWeightValue::Initial),
            _ => None,
        },
        Token::Number { value, .. } if value.is_finite() && *value >= 1.0 && *value <= 1000.0 => {
            Some(FontWeightValue::Number(
                (value.round() as i32).clamp(100, 900) as u16,
            ))
        }
        _ => None,
    }
}

fn parse_font_families(input: &mut Parser<'_, '_>) -> Vec<String> {
    let mut families = Vec::new();
    let _ = input.parse_comma_separated::<_, _, ParseError<'_, ()>>(|item| {
        item.skip_whitespace();
        if let Ok(Token::QuotedString(s)) = item.try_parse(|p| match p.next() {
            Ok(Token::QuotedString(s)) => Ok(Token::QuotedString(s.clone())),
            _ => Err(p.new_custom_error::<(), ()>(())),
        }) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                families.push(trimmed.to_owned());
            }
            return Ok(());
        }
        let mut parts = Vec::new();
        while let Ok(tok) = item.next() {
            if let Token::Ident(id) = tok {
                parts.push(id.as_ref().to_owned());
            }
        }
        if !parts.is_empty() {
            families.push(parts.join(" "));
        }
        Ok(())
    });
    families
}

fn parse_font_shorthand(input: &mut Parser<'_, '_>, important: bool, out: &mut Vec<Declaration>) {
    let mut italic = false;
    let mut weight = FontWeightValue::Normal;
    let mut size: Option<FontSizeValue> = None;

    while !input.is_exhausted() {
        input.skip_whitespace();
        let state = input.state();
        if let Ok(Token::Ident(id)) = input.next() {
            let lower = id.to_ascii_lowercase();
            match lower.as_str() {
                "italic" | "oblique" => {
                    italic = true;
                    continue;
                }
                "bold" => {
                    weight = FontWeightValue::Bold;
                    continue;
                }
                "bolder" => {
                    weight = FontWeightValue::Bolder;
                    continue;
                }
                "lighter" => {
                    weight = FontWeightValue::Lighter;
                    continue;
                }
                "normal" | "small-caps" => continue,
                _ => {
                    input.reset(&state);
                }
            }
        } else {
            input.reset(&state);
            if let Ok(Token::Number { value, .. }) = input.next() {
                if value.is_finite() && *value >= 100.0 && *value <= 900.0 {
                    weight = FontWeightValue::Number(value.round() as u16);
                    continue;
                }
            }
            input.reset(&state);
        }

        if let Some(fs) = parse_font_size(input) {
            size = Some(fs);
            break;
        }
        return;
    }

    let Some(fs) = size else {
        return;
    };

    let mut line_height = LineHeightValue::Normal;
    input.skip_whitespace();
    let slash_state = input.state();
    if matches!(input.next(), Ok(Token::Delim('/'))) {
        if let Some(lh) = parse_line_height(input) {
            line_height = lh;
        }
    } else {
        input.reset(&slash_state);
    }

    let families = parse_font_families(input);

    out.push(Declaration {
        prop: Property::FontStyle(Inheritable::Value(italic)),
        important,
    });
    out.push(Declaration {
        prop: Property::FontWeight(weight),
        important,
    });
    out.push(Declaration {
        prop: Property::FontSize(fs),
        important,
    });
    out.push(Declaration {
        prop: Property::LineHeight(line_height),
        important,
    });
    if !families.is_empty() {
        out.push(Declaration {
            prop: Property::FontFamily(Inheritable::Value(families)),
            important,
        });
    }
}

fn parse_duokan_bleed(raw: &str) -> Option<[bool; 3]> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut bleed = [false; 3]; // left, right, top
    let mut recognized = false;

    for token in trimmed.split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '|') {
        let lower = token.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        match lower.as_str() {
            "none" => {
                bleed = [false, false, false];
                recognized = true;
            }
            "left" => {
                bleed[0] = true;
                recognized = true;
            }
            "right" => {
                bleed[1] = true;
                recognized = true;
            }
            "top" => {
                bleed[2] = true;
                recognized = true;
            }
            "leftright" | "rightleft" => {
                bleed[0] = true;
                bleed[1] = true;
                recognized = true;
            }
            "lefttop" | "topleft" => {
                bleed[0] = true;
                bleed[2] = true;
                recognized = true;
            }
            "righttop" | "topright" => {
                bleed[1] = true;
                bleed[2] = true;
                recognized = true;
            }
            "lefttopright" | "leftrighttop" | "topleftright" | "all" => {
                bleed = [true, true, true];
                recognized = true;
            }
            _ => {}
        }
    }

    recognized.then_some(bleed)
}

fn parse_duokan_single(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" | "on" | "single" => Some(true),
        "false" | "no" | "0" | "off" | "none" => Some(false),
        _ => None,
    }
}

// ============================================================================
// Cascade & Tree Resolution
// ============================================================================

#[derive(Clone, Copy)]
enum LineHeightSpec {
    Factor(f32),
    Pixels(f32),
}

#[derive(Clone, Default)]
struct CascadedProps {
    display: Option<(CascadeKey, Inheritable<Display>)>,
    margin: [Option<(CascadeKey, LengthOrAuto)>; 4],
    padding: [Option<(CascadeKey, LengthValue)>; 4],
    border_width: [Option<(CascadeKey, LengthValue)>; 4],
    border_style: [Option<(CascadeKey, BorderStyleValue)>; 4],
    border_color: [Option<(CascadeKey, Inheritable<ColorValue>)>; 4],
    border_radius: Option<(CascadeKey, LengthValue)>,
    box_shadow: Option<(CascadeKey, Inheritable<Option<RawShadow>>)>,
    text_shadow: Option<(CascadeKey, Inheritable<Option<RawShadow>>)>,
    background: Option<(CascadeKey, Inheritable<ColorValue>)>,
    background_image: Option<(CascadeKey, Inheritable<Option<Arc<str>>>)>,
    background_size: Option<(CascadeKey, Inheritable<RawBackgroundSize>)>,
    background_position: Option<(CascadeKey, Inheritable<[f32; 2]>)>,
    background_repeat: Option<(CascadeKey, Inheritable<[bool; 2]>)>,
    color: Option<(CascadeKey, Inheritable<ColorValue>)>,
    align: Option<(CascadeKey, Inheritable<Align>)>,
    indent: Option<(CascadeKey, Inheritable<LengthValue>)>,
    letter_spacing: Option<(CascadeKey, Inheritable<LengthValue>)>,
    breaks: [Option<(CascadeKey, Inheritable<Break>)>; 3],
    line_height: Option<(CascadeKey, LineHeightValue)>,
    font_size: Option<(CascadeKey, FontSizeValue)>,
    font_weight: Option<(CascadeKey, FontWeightValue)>,
    font_style: Option<(CascadeKey, Inheritable<bool>)>,
    font_family: Option<(CascadeKey, Inheritable<Vec<String>>)>,
    float: Option<(CascadeKey, Inheritable<Float>)>,
    initial_letter: Option<(CascadeKey, f32)>,
    vertical: Option<(CascadeKey, Inheritable<bool>)>,
    width: Option<(CascadeKey, LengthOrAuto)>,
    height: Option<(CascadeKey, LengthOrAuto)>,
    min_width: Option<(CascadeKey, LengthOrAuto)>,
    max_width: Option<(CascadeKey, LengthOrAuto)>,
    min_height: Option<(CascadeKey, LengthOrAuto)>,
    max_height: Option<(CascadeKey, LengthOrAuto)>,
    bleed: Option<(CascadeKey, [bool; 3])>,
    single: Option<(CascadeKey, bool)>,
    preserve_space: Option<(CascadeKey, Inheritable<bool>)>,
    vertical_align: Option<(CascadeKey, Inheritable<VerticalAlign>)>,
    border_collapse: Option<(CascadeKey, Inheritable<bool>)>,
    border_spacing: Option<(CascadeKey, Inheritable<LengthValue>)>,
}

fn set_if_wins<T>(slot: &mut Option<(CascadeKey, T)>, key: CascadeKey, value: T) {
    if slot.as_ref().is_none_or(|(prev, _)| key >= *prev) {
        *slot = Some((key, value));
    }
}

impl CascadedProps {
    fn apply_decl(
        &mut self,
        decl: &Declaration,
        key: CascadeKey,
        origin: Origin,
        allow_embedded_fonts: bool,
    ) {
        match &decl.prop {
            Property::Display(v) => set_if_wins(&mut self.display, key, *v),
            Property::MarginSide(s, v) => set_if_wins(&mut self.margin[*s], key, *v),
            Property::PaddingSide(s, v) => set_if_wins(&mut self.padding[*s], key, *v),
            Property::BorderWidthSide(s, v) => set_if_wins(&mut self.border_width[*s], key, *v),
            Property::BorderStyleSide(s, v) => set_if_wins(&mut self.border_style[*s], key, *v),
            Property::BorderColor(side, v) => set_if_wins(&mut self.border_color[*side], key, *v),
            Property::BorderRadius(v) => set_if_wins(&mut self.border_radius, key, *v),
            Property::BoxShadow(v) => set_if_wins(&mut self.box_shadow, key, *v),
            Property::TextShadow(v) => set_if_wins(&mut self.text_shadow, key, *v),
            Property::BackgroundColor(v) => set_if_wins(&mut self.background, key, *v),
            Property::BackgroundImage(v) => set_if_wins(&mut self.background_image, key, v.clone()),
            Property::BackgroundSize(v) => set_if_wins(&mut self.background_size, key, *v),
            Property::BackgroundPosition(v) => set_if_wins(&mut self.background_position, key, *v),
            Property::BackgroundRepeat(v) => set_if_wins(&mut self.background_repeat, key, *v),
            Property::Color(v) => set_if_wins(&mut self.color, key, *v),
            Property::TextAlign(v) => set_if_wins(&mut self.align, key, *v),
            Property::TextIndent(v) => set_if_wins(&mut self.indent, key, *v),
            Property::LetterSpacing(v) => set_if_wins(&mut self.letter_spacing, key, *v),
            Property::Break(slot, v) => set_if_wins(&mut self.breaks[*slot], key, *v),
            Property::LineHeight(v) => set_if_wins(&mut self.line_height, key, *v),
            Property::FontSize(v) => set_if_wins(&mut self.font_size, key, *v),
            Property::FontWeight(v) => set_if_wins(&mut self.font_weight, key, *v),
            Property::FontStyle(v) => set_if_wins(&mut self.font_style, key, *v),
            Property::FontFamily(v) => {
                // Respect `embedded_fonts` toggle: ignore book author font-family overrides when off.
                if origin != Origin::Author || allow_embedded_fonts {
                    set_if_wins(&mut self.font_family, key, v.clone());
                }
            }
            Property::Float(v) => set_if_wins(&mut self.float, key, *v),
            Property::InitialLetter(v) => set_if_wins(&mut self.initial_letter, key, *v),
            Property::WritingMode(v) => set_if_wins(&mut self.vertical, key, *v),
            Property::Width(v) => set_if_wins(&mut self.width, key, *v),
            Property::Height(v) => set_if_wins(&mut self.height, key, *v),
            Property::MinWidth(v) => set_if_wins(&mut self.min_width, key, *v),
            Property::MaxWidth(v) => set_if_wins(&mut self.max_width, key, *v),
            Property::MinHeight(v) => set_if_wins(&mut self.min_height, key, *v),
            Property::MaxHeight(v) => set_if_wins(&mut self.max_height, key, *v),
            Property::Bleed(v) => set_if_wins(&mut self.bleed, key, *v),
            Property::Single(v) => set_if_wins(&mut self.single, key, *v),
            Property::PreserveSpace(v) => set_if_wins(&mut self.preserve_space, key, *v),
            Property::VerticalAlign(v) => set_if_wins(&mut self.vertical_align, key, *v),
            Property::BorderCollapse(v) => set_if_wins(&mut self.border_collapse, key, *v),
            Property::BorderSpacing(v) => set_if_wins(&mut self.border_spacing, key, *v),
        }
    }
}

fn root_default_style(units: UnitContext) -> Style {
    Style {
        display: Display::Inline,
        margin: [0.0; 4],
        auto_margin: [false; 2],
        padding: [0.0; 4],
        border: [0.0; 4],
        border_gray: [0; 4],
        radius: 0.0,
        box_shadow: None,
        text_shadow: None,
        background: None,
        background_image: None,
        background_size: BackgroundSize::Auto,
        background_position: [0.0; 2],
        background_repeat: [true; 2],
        color: 0,
        align: Align::Left,
        indent: 0.0,
        letter_spacing: 0.0,
        indent_rank: None,
        line_height: (units.root_size * units.base_line_ratio).max(1.0),
        size: units.root_size,
        weight: 400,
        italic: false,
        families: Vec::new(),
        float: Float::None,
        initial_letter: 0.0,
        first_letter: None,
        break_before: Break::Auto,
        break_after: Break::Auto,
        break_inside: Break::Auto,
        vertical: false,
        width: None,
        height: None,
        width_auto: false,
        height_auto: false,
        width_pct: None,
        max_width: None,
        max_height: None,
        bleed: [false; 3],
        single: false,
        preserve_space: false,
        vertical_align: VerticalAlign::Top,
        border_collapse: false,
        border_spacing: 0.0,
        table_cell_border: 0.0,
        table_cell_padding: None,
    }
}

fn inherit_base(parent: &Style) -> Style {
    Style {
        display: Display::Inline,
        margin: [0.0; 4],
        auto_margin: [false; 2],
        padding: [0.0; 4],
        border: [0.0; 4],
        border_gray: [parent.color; 4],
        radius: 0.0,
        box_shadow: None,
        text_shadow: parent.text_shadow,
        background: None,
        background_image: None,
        background_size: BackgroundSize::Auto,
        background_position: [0.0; 2],
        background_repeat: [true; 2],
        color: parent.color,
        align: parent.align,
        indent: parent.indent,
        letter_spacing: parent.letter_spacing,
        indent_rank: parent.indent_rank,
        line_height: parent.line_height,
        size: parent.size,
        weight: parent.weight,
        italic: parent.italic,
        families: parent.families.clone(),
        float: Float::None,
        initial_letter: 0.0,
        first_letter: None,
        break_before: Break::Auto,
        break_after: Break::Auto,
        break_inside: Break::Auto,
        vertical: parent.vertical,
        width: None,
        height: None,
        width_auto: false,
        height_auto: false,
        width_pct: None,
        max_width: None,
        max_height: None,
        bleed: [false; 3],
        single: false,
        preserve_space: parent.preserve_space,
        vertical_align: VerticalAlign::Top,
        border_collapse: parent.border_collapse,
        border_spacing: parent.border_spacing,
        table_cell_border: parent.table_cell_border,
        table_cell_padding: parent.table_cell_padding,
    }
}

#[allow(clippy::too_many_arguments)]
fn is_non_body_tag(tag: &str) -> bool {
    matches!(
        tag,
        "h1" | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "figcaption"
            | "figure"
            | "pre"
            | "code"
            | "kbd"
            | "samp"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
            | "caption"
            | "dt"
            | "dd"
            | "li"
            | "header"
            | "footer"
            | "nav"
            | "aside"
            | "address"
            | "center"
    )
}

fn has_non_body_semantic_token(value: &str) -> bool {
    const TOKENS: &[&str] = &[
        "title",
        "subtitle",
        "heading",
        "header",
        "footer",
        "caption",
        "figcaption",
        "poem",
        "poetry",
        "verse",
        "stanza",
        "lyric",
        "quote",
        "blockquote",
        "epigraph",
        "motto",
        "dedication",
        "footnote",
        "endnote",
        "note",
        "zhushi",
        "copyright",
        "colophon",
        "author",
        "byline",
        "signature",
        "date",
        "letter",
        "salutation",
        "center",
        "right",
        "img",
        "image",
        "pic",
        "figure",
        "cover",
        "toc",
        "catalog",
        "dropcap",
        "initial",
        "callout",
        "infobox",
        "quotebox",
        "notebox",
        "tipbox",
        "sidebar",
        "ornament",
        "divider",
        "noindent",
        "first",
        "scene",
        "separator",
        // Common Chinese fine-typeset EPUB class abbreviations (Duokan/Sigil/WeRead).
        "bt",
        "fbt",
        "xbt",
        "dbt",
        "zbt",
        "yy",
        "yw",
        "kt",
        "fs",
        "ht",
        "zs",
        "jz",
        "sg",
        "sc",
        "tx",
        "tz",
        "yj",
        "ym",
        "zz",
        "bq",
        "tj",
        "xy",
    ];
    value.split_whitespace().any(|raw_token| {
        let token = raw_token.to_ascii_lowercase();
        if matches!(token.as_str(), "first-letter" | "duokan-image") {
            return true;
        }
        token.split(['-', '_']).any(|seg| {
            if seg.is_empty() {
                return false;
            }
            let base = seg.trim_end_matches(|c: char| c.is_ascii_digit());
            TOKENS.contains(&seg) || (!base.is_empty() && TOKENS.contains(&base))
        })
    })
}

fn is_non_body_node(dom: &Dom, node_idx: usize) -> bool {
    let mut cur = Some(node_idx);
    while let Some(idx) = cur {
        let node = &dom.nodes[idx];
        if matches!(node.tag(), "body" | "html") {
            break;
        }
        if is_non_body_tag(node.tag())
            || node.attr("class").is_some_and(has_non_body_semantic_token)
            || node.attr("id").is_some_and(has_non_body_semantic_token)
            || node
                .attr("epub:type")
                .is_some_and(has_non_body_semantic_token)
            || node.attr("role").is_some_and(has_non_body_semantic_token)
        {
            return true;
        }
        cur = node.parent;
    }
    false
}

fn selector_targets_non_body(selector: &Selector) -> bool {
    if selector.pseudo_element == PseudoElement::FirstLetter {
        return true;
    }
    selector.compounds.iter().any(|c| {
        c.tag.as_deref().is_some_and(is_non_body_tag)
            || c.classes.iter().any(|cls| has_non_body_semantic_token(cls))
            || c.ids.iter().any(|id| has_non_body_semantic_token(id))
            || c.pseudo_element == PseudoElement::FirstLetter
    })
}

fn is_absolute_length(len: LengthValue) -> bool {
    matches!(
        len,
        LengthValue::Px(_)
            | LengthValue::Pt(_)
            | LengthValue::Pc(_)
            | LengthValue::In(_)
            | LengthValue::Cm(_)
            | LengthValue::Mm(_)
            | LengthValue::Q(_)
    )
}

fn is_zero_length(len: LengthValue) -> bool {
    match len {
        LengthValue::Px(v)
        | LengthValue::Pt(v)
        | LengthValue::In(v)
        | LengthValue::Cm(v)
        | LengthValue::Mm(v)
        | LengthValue::Pc(v)
        | LengthValue::Q(v)
        | LengthValue::Em(v)
        | LengthValue::Rem(v)
        | LengthValue::Ex(v)
        | LengthValue::Ch(v)
        | LengthValue::Vw(v)
        | LengthValue::Vh(v)
        | LengthValue::Percent(v) => v.abs() < 1e-4,
    }
}

fn is_large_vertical_margin(len: LengthValue) -> bool {
    match len {
        LengthValue::Em(v) | LengthValue::Rem(v) => v >= 1.0,
        LengthValue::Px(v) => v >= 14.0,
        LengthValue::Pt(v) => v >= 10.0,
        LengthValue::Mm(v) => v >= 3.5,
        LengthValue::Cm(v) => v >= 0.35,
        LengthValue::In(v) => v >= 0.14,
        LengthValue::Pc(v) => v >= 0.85,
        LengthValue::Q(v) => v >= 14.0,
        LengthValue::Ex(v) | LengthValue::Ch(v) => v >= 2.0,
        LengthValue::Percent(v) => v >= 5.0,
        LengthValue::Vw(v) | LengthValue::Vh(v) => v >= 2.0,
    }
}

fn is_duokan_or_code_alias(family: &str) -> bool {
    let upper = family.to_ascii_uppercase();
    !crate::fonts::FontRegistry::family_aliases(family).is_empty()
        && !matches!(upper.as_str(), "SERIF" | "SANS-SERIF")
}

fn is_supported_font_alias(family: &str) -> bool {
    !crate::fonts::FontRegistry::family_aliases(family).is_empty()
}

fn rule_has_explicit_layout_override(
    rule: &StyleRule,
    faces: &[FontFace],
    allow_embedded_fonts: bool,
) -> bool {
    if rule.origin != Origin::Author || rule.selector.specificity.class_attr_pseudo == 0 {
        return false;
    }
    rule.declarations.iter().any(|decl| match &decl.prop {
        Property::TextAlign(Inheritable::Value(Align::Center | Align::Right)) => true,
        Property::TextIndent(Inheritable::Value(len)) => is_zero_length(*len),
        Property::MarginSide(0, LengthOrAuto::Length(len)) => is_large_vertical_margin(*len),
        Property::FontFamily(Inheritable::Value(families)) => families.iter().any(|fam| {
            is_duokan_or_code_alias(fam)
                || (allow_embedded_fonts
                    && faces.iter().any(|f| f.family.eq_ignore_ascii_case(fam)))
        }),
        _ => false,
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_tree(
    dom: &Dom,
    rules: &[StyleRule],
    faces: &[FontFace],
    chapter_key: &str,
    index: &RuleIndex,
    settings: &LayoutSettings,
    units: UnitContext,
    allow_embedded_fonts: bool,
    reader_css_defaults: bool,
) -> Vec<Style> {
    let default_root = root_default_style(units);
    let mut styles: Vec<Option<Style>> = vec![None; dom.nodes.len()];
    let mut lh_specs: Vec<LineHeightSpec> =
        vec![LineHeightSpec::Factor(units.base_line_ratio); dom.nodes.len()];
    let mut candidates = Vec::with_capacity(32);

    // Traverse in iterative pre-order so every parent is resolved before its children.
    let mut stack: Vec<usize> = dom
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(idx, node)| node.parent.is_none().then_some(idx))
        .rev()
        .collect();

    while let Some(node_idx) = stack.pop() {
        let node = &dom.nodes[node_idx];
        let (parent_style, parent_lh) = match node.parent {
            Some(p) => (styles[p].as_ref().unwrap_or(&default_root), lh_specs[p]),
            None => (&default_root, LineHeightSpec::Factor(units.base_line_ratio)),
        };

        let (computed, computed_lh) = match &node.kind {
            Kind::Text(_) => {
                let mut style = inherit_base(parent_style);
                style.line_height = match parent_lh {
                    LineHeightSpec::Factor(f) => (style.size * f).max(1.0),
                    LineHeightSpec::Pixels(px) => px.max(1.0),
                };
                (style, parent_lh)
            }
            Kind::Element { .. } => {
                let node_is_non_body = reader_css_defaults && is_non_body_node(dom, node_idx);
                let mut cascaded = CascadedProps::default();
                let mut initial = None;
                index.candidates(node, &mut candidates);
                for &rule_idx in &candidates {
                    let rule = &rules[rule_idx];
                    if !matches_selector(dom, node_idx, &rule.selector) {
                        continue;
                    }
                    let target = if rule.selector.pseudo_element == PseudoElement::FirstLetter {
                        initial.get_or_insert_with(CascadedProps::default)
                    } else {
                        &mut cascaded
                    };
                    let rule_non_body = node_is_non_body
                        || selector_targets_non_body(&rule.selector)
                        || rule_has_explicit_layout_override(rule, faces, allow_embedded_fonts);
                    let allow_class_override = reader_css_defaults && !rule_non_body;
                    for decl in &rule.declarations {
                        if reader_css_defaults
                            && rule.origin == Origin::Reader
                            && !decl.important
                            && node_is_non_body
                            && matches!(
                                decl.prop,
                                Property::TextIndent(_) | Property::MarginSide(0 | 2, _)
                            )
                        {
                            continue;
                        }
                        if reader_css_defaults
                            && rule.origin == Origin::Author
                            && !decl.important
                            && rule.selector.specificity.inline == 0
                            && rule.selector.specificity.id == 0
                            && !rule_non_body
                        {
                            match &decl.prop {
                                Property::FontSize(FontSizeValue::Length(len))
                                    if is_absolute_length(*len) =>
                                {
                                    continue;
                                }
                                Property::FontFamily(Inheritable::Value(families)) => {
                                    let has_declared_face = allow_embedded_fonts
                                        && families.iter().any(|fam| {
                                            faces
                                                .iter()
                                                .any(|face| face.family.eq_ignore_ascii_case(fam))
                                        });
                                    let has_supported_alias = families.iter().any(|fam| {
                                        is_duokan_or_code_alias(fam)
                                            || (rule.selector.specificity.class_attr_pseudo > 0
                                                && is_supported_font_alias(fam))
                                    });
                                    if !has_declared_face && !has_supported_alias {
                                        continue;
                                    }
                                }
                                _ => {}
                            }
                        }
                        let key = CascadeKey {
                            rank: rule.origin.rule_cascade_rank(
                                decl,
                                rule.selector.specificity,
                                reader_css_defaults,
                                allow_class_override,
                            ),
                            specificity: rule.selector.specificity,
                            order: rule.order,
                        };
                        target.apply_decl(decl, key, rule.origin, allow_embedded_fonts);
                    }
                }

                // Inline style="..." attribute (Author origin, inline specificity).
                if settings.embedded_styles {
                    if let Some(inline_css) = node.attr("style") {
                        let mut inline_decls = parse_inline_declarations(inline_css);
                        resolve_background_urls(&mut inline_decls, chapter_key);
                        for (i, decl) in inline_decls.iter().enumerate() {
                            let key = CascadeKey {
                                rank: Origin::Author.cascade_rank(decl.important),
                                specificity: Specificity {
                                    inline: 1,
                                    id: 0,
                                    class_attr_pseudo: 0,
                                    tag: 0,
                                },
                                order: u32::MAX.saturating_sub(inline_decls.len() as u32)
                                    + i as u32,
                            };
                            cascaded.apply_decl(decl, key, Origin::Author, allow_embedded_fonts);
                        }
                    }
                }

                let (mut style, lh) = compute_element_style(
                    node,
                    parent_style,
                    parent_lh,
                    &cascaded,
                    settings,
                    units,
                );
                if let Some(initial) = initial {
                    let (mut letter, _) =
                        compute_element_style(node, &style, lh, &initial, settings, units);
                    if letter.initial_letter > 1.0 {
                        letter.size = (letter.size * letter.initial_letter).min(MAX_FONT_SIZE_PX);
                        letter.line_height = letter.line_height.max(letter.size);
                        letter.float = Float::Left;
                    }
                    style.first_letter = Some(Box::new(letter));
                }
                if settings.embedded_styles && is_note_body(node) {
                    style.display = Display::None;
                }
                (style, lh)
            }
        };

        styles[node_idx] = Some(computed);
        lh_specs[node_idx] = computed_lh;

        for &child in node.children.iter().rev() {
            stack.push(child);
        }
    }

    styles
        .into_iter()
        .map(|style| {
            let mut style = style.unwrap_or_else(|| default_root.clone());
            // Inheritance and relative font weights above use the author weights.
            // Font matching and synthesis both consume this adjusted weight.
            let offset = |weight| (i32::from(weight) + units.weight_offset).clamp(100, 900) as u16;
            style.weight = offset(style.weight);
            if let Some(letter) = &mut style.first_letter {
                letter.weight = offset(letter.weight);
            }
            style
        })
        .collect()
}

fn is_note_body(node: &Node) -> bool {
    node.has_class_ignore_ascii_case("duokan-footnote-content")
        || node.has_class_ignore_ascii_case("duokan-footnote-item")
        || node.attr("epub:type").is_some_and(|value| {
            value
                .split_ascii_whitespace()
                .any(|ty| matches!(ty, "footnote" | "endnote"))
        })
        || matches!(node.attr("role"), Some("doc-footnote" | "doc-endnote"))
}

fn inherited_or<T>(value: Option<(CascadeKey, Inheritable<T>)>, inherited: T, default: T) -> T {
    match value.map(|(_, value)| value) {
        Some(Inheritable::Value(value)) => value,
        Some(Inheritable::Inherit) => inherited,
        Some(Inheritable::Initial) | None => default,
    }
}

fn compute_element_style(
    node: &Node,
    parent: &Style,
    parent_lh: LineHeightSpec,
    cascaded: &CascadedProps,
    settings: &LayoutSettings,
    units: UnitContext,
) -> (Style, LineHeightSpec) {
    let mut style = inherit_base(parent);

    // 1. Resolve font-size first so `em` on other properties uses this element's computed size.
    if let Some((_, fs)) = cascaded.font_size {
        let computed = match fs {
            FontSizeValue::Length(len) => units.resolve_length(len, parent.size, parent.size),
            FontSizeValue::Keyword(mult) => units.root_size * mult,
            FontSizeValue::Smaller => parent.size / 1.2,
            FontSizeValue::Larger => parent.size * 1.2,
            FontSizeValue::Inherit => parent.size,
            FontSizeValue::Initial => units.root_size,
        };
        if computed.is_finite() && computed > 0.0 {
            style.size = computed.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        }
    }

    let em = style.size;

    // 2. Resolve color before border-color / background-color so `currentColor` works.
    if let Some((_, color)) = cascaded.color {
        style.color = match color {
            Inheritable::Value(ColorValue::Gray(g)) => g,
            Inheritable::Value(ColorValue::Transparent) => 255,
            Inheritable::Value(ColorValue::CurrentColor) | Inheritable::Inherit => parent.color,
            Inheritable::Initial => 0,
        };
    }

    // 3. Display.
    if let Some((_, display)) = cascaded.display {
        style.display = match display {
            Inheritable::Value(d) => d,
            Inheritable::Inherit => parent.display,
            Inheritable::Initial => Display::Inline,
        };
    }

    // 4. Margins (preserve negative values).
    for side in 0..4 {
        if let Some((_, val)) = cascaded.margin[side] {
            style.margin[side] = match val {
                LengthOrAuto::Auto | LengthOrAuto::Initial => 0.0,
                LengthOrAuto::Inherit => parent.margin[side],
                LengthOrAuto::Length(len) => units.resolve_length(len, em, units.viewport_w),
            };
        }
    }

    for (index, side) in [3, 1].into_iter().enumerate() {
        style.auto_margin[index] = match cascaded.margin[side].map(|(_, value)| value) {
            Some(LengthOrAuto::Auto) => true,
            Some(LengthOrAuto::Inherit) => parent.auto_margin[index],
            _ => false,
        };
    }

    // 5. Padding (non-negative).
    for side in 0..4 {
        if let Some((_, len)) = cascaded.padding[side] {
            style.padding[side] = units.resolve_length(len, em, units.viewport_w).max(0.0);
        }
    }

    // 6. Borders & border color.
    for side in 0..4 {
        let bs = cascaded.border_style[side].map(|(_, s)| s);
        let bw = cascaded.border_width[side].map(|(_, w)| w);
        style.border[side] = match (bs, bw) {
            (Some(BorderStyleValue::None), _) => 0.0,
            (Some(BorderStyleValue::Visible), Some(w)) => {
                units.resolve_length(w, em, units.viewport_w).max(0.0)
            }
            (Some(BorderStyleValue::Visible), None) => (3.0 * units.px_scale).max(0.0),
            (None, _) => 0.0,
        };
    }
    style.border_gray = std::array::from_fn(|side| match cascaded.border_color[side] {
        Some((_, Inheritable::Value(ColorValue::Gray(gray)))) => gray,
        Some((_, Inheritable::Value(ColorValue::Transparent))) => 255,
        Some((_, Inheritable::Inherit)) => parent.border_gray[side],
        _ => style.color,
    });

    // 7. Background color.
    if let Some((_, bg)) = cascaded.background {
        style.background = match bg {
            Inheritable::Value(ColorValue::Gray(g)) => Some(g),
            Inheritable::Value(ColorValue::CurrentColor) => Some(style.color),
            Inheritable::Value(ColorValue::Transparent) | Inheritable::Initial => None,
            Inheritable::Inherit => parent.background,
        };
    }

    style.background_image = inherited_or(
        cascaded.background_image.clone(),
        parent.background_image.clone(),
        None,
    );
    style.background_position = inherited_or(
        cascaded.background_position,
        parent.background_position,
        [0.0; 2],
    );
    style.background_repeat = inherited_or(
        cascaded.background_repeat,
        parent.background_repeat,
        [true; 2],
    );
    style.background_size = match cascaded.background_size.map(|(_, value)| value) {
        Some(Inheritable::Inherit) => parent.background_size,
        Some(Inheritable::Value(RawBackgroundSize::Contain)) => BackgroundSize::Contain,
        Some(Inheritable::Value(RawBackgroundSize::Cover)) => BackgroundSize::Cover,
        Some(Inheritable::Value(RawBackgroundSize::Dimensions(dimensions))) => {
            BackgroundSize::Dimensions(dimensions.map(|length| {
                length.map(|length| match length {
                    LengthValue::Percent(value) => BackgroundLength {
                        value,
                        relative: true,
                    },
                    other => BackgroundLength {
                        value: units.resolve_length(other, em, em),
                        relative: false,
                    },
                })
            }))
        }
        _ => BackgroundSize::Auto,
    };
    style.break_before = inherited_or(cascaded.breaks[0], parent.break_before, Break::Auto);
    style.break_after = inherited_or(cascaded.breaks[1], parent.break_after, Break::Auto);
    style.break_inside = inherited_or(cascaded.breaks[2], parent.break_inside, Break::Auto);

    // 8. Width / Height (percentages resolve relative to viewport).
    let resolve_dim = |val: Option<(CascadeKey, LengthOrAuto)>,
                       parent_dim: Option<f32>,
                       pct_base: f32|
     -> Option<f32> {
        match val {
            Some((_, LengthOrAuto::Length(len))) => {
                Some(units.resolve_length(len, em, pct_base).max(0.0))
            }
            Some((_, LengthOrAuto::Inherit)) => parent_dim,
            Some((_, LengthOrAuto::Auto | LengthOrAuto::Initial)) | None => None,
        }
    };
    let mut width = resolve_dim(cascaded.width, parent.width, units.viewport_w);
    if let Some(ref mut w) = width {
        if let Some(max_w) = resolve_dim(cascaded.max_width, None, units.viewport_w) {
            *w = w.min(max_w);
        }
        if let Some(min_w) = resolve_dim(cascaded.min_width, None, units.viewport_w) {
            *w = w.max(min_w);
        }
    }
    style.width = width;
    style.width_auto = matches!(
        cascaded.width,
        Some((_, LengthOrAuto::Auto | LengthOrAuto::Initial))
    );
    style.width_pct = match cascaded.width {
        Some((_, LengthOrAuto::Length(LengthValue::Percent(frac)))) if frac > 0.0 => Some(frac),
        _ => None,
    };
    style.max_width = resolve_dim(cascaded.max_width, parent.max_width, units.viewport_w);

    let mut height = resolve_dim(cascaded.height, parent.height, units.viewport_h);
    if let Some(ref mut h) = height {
        if let Some(max_h) = resolve_dim(cascaded.max_height, None, units.viewport_h) {
            *h = h.min(max_h);
        }
        if let Some(min_h) = resolve_dim(cascaded.min_height, None, units.viewport_h) {
            *h = h.max(min_h);
        }
    }
    style.height = height;
    style.height_auto = matches!(
        cascaded.height,
        Some((_, LengthOrAuto::Auto | LengthOrAuto::Initial))
    );
    style.max_height = resolve_dim(cascaded.max_height, parent.max_height, units.viewport_h);

    // 9. Border radius (percentages resolve against width/height fallback to em).
    if let Some((_, rad)) = cascaded.border_radius {
        let rad_base = match (style.width, style.height) {
            (Some(w), Some(h)) => w.min(h),
            (Some(w), None) => w,
            (None, Some(h)) => h,
            (None, None) => em,
        };
        style.radius = units.resolve_length(rad, em, rad_base).max(0.0);
    }

    let resolve_shadow = |declaration: Option<(CascadeKey, Inheritable<Option<RawShadow>>)>,
                          inherited: Option<Shadow>,
                          default: Option<Shadow>| {
        match declaration.map(|(_, value)| value) {
            Some(Inheritable::Value(Some(raw))) => {
                let [x, y, blur, spread] = raw
                    .lengths
                    .map(|length| units.resolve_length(length, em, em));
                let gray = match raw.color {
                    ColorValue::Gray(gray) => gray,
                    ColorValue::CurrentColor => style.color,
                    ColorValue::Transparent => return None,
                };
                (blur >= 0.0).then_some(Shadow {
                    x: x.clamp(-128.0, 128.0),
                    y: y.clamp(-128.0, 128.0),
                    blur: blur.min(32.0),
                    spread: spread.clamp(-64.0, 64.0),
                    gray,
                })
            }
            Some(Inheritable::Inherit) => inherited,
            Some(Inheritable::Value(None) | Inheritable::Initial) => None,
            None => default,
        }
    };
    style.box_shadow = resolve_shadow(cascaded.box_shadow, parent.box_shadow, None);
    style.text_shadow =
        resolve_shadow(cascaded.text_shadow, parent.text_shadow, parent.text_shadow);

    // 10. Text align.
    if let Some((_, align)) = cascaded.align {
        style.align = match align {
            Inheritable::Value(a) => a,
            Inheritable::Inherit => parent.align,
            Inheritable::Initial => Align::Left,
        };
    }

    // 11. Text indent / duokan-text-indent (preserve negative values).
    let reader_rank = Origin::Reader.cascade_rank(false);
    if let Some((key, indent)) = cascaded.indent {
        let inherited_author =
            key.rank == reader_rank && parent.indent_rank.is_some_and(|rank| rank > reader_rank);
        if !inherited_author && !matches!(indent, Inheritable::Inherit) {
            style.indent_rank = Some(key.rank);
            style.indent = match indent {
                Inheritable::Value(len) => units.resolve_length(len, em, units.viewport_w),
                _ => 0.0,
            };
        }
    }

    if style.indent_rank == Some(reader_rank) && matches!(style.align, Align::Center | Align::Right)
    {
        style.indent = 0.0;
    }
    if parent.display == Display::Cell && node.tag() == "p" {
        let user_rank = Origin::User.cascade_rank(false);
        if matches!(style.indent_rank, Some(rank) if rank == reader_rank || rank == user_rank) {
            style.indent = 0.0;
        }
        let author_rank = Origin::Author.cascade_rank(false);
        if cascaded.margin[0].is_some_and(|(key, _)| key.rank < author_rank) {
            style.margin[0] = 0.0;
        }
        if cascaded.margin[2].is_some_and(|(key, _)| key.rank < author_rank) {
            style.margin[2] = 0.0;
        }
    }
    if let Some((_, spacing)) = cascaded.letter_spacing {
        style.letter_spacing = match spacing {
            Inheritable::Value(length) => units
                .resolve_length(length, em, em)
                .clamp(-em, MAX_LENGTH_PX),
            Inheritable::Inherit => parent.letter_spacing,
            Inheritable::Initial => 0.0,
        };
    }

    // 12. Line height (resolved to device pixels; unitless factors inherit as factors).
    let lh_spec = match cascaded.line_height {
        Some((_, LineHeightValue::Normal)) => LineHeightSpec::Factor(units.base_line_ratio),
        Some((_, LineHeightValue::Number(f))) => LineHeightSpec::Factor(f.clamp(0.0, 10.0)),
        Some((_, LineHeightValue::Length(len))) => {
            LineHeightSpec::Pixels(units.resolve_length(len, em, em).max(1.0))
        }
        Some((_, LineHeightValue::Inherit)) | None => parent_lh,
    };
    style.line_height = match lh_spec {
        LineHeightSpec::Factor(f) => (style.size * f).max(1.0),
        LineHeightSpec::Pixels(px) => px.max(1.0),
    };

    // 13. Font weight & style & families.
    if let Some((_, fw)) = cascaded.font_weight {
        style.weight = match fw {
            FontWeightValue::Normal | FontWeightValue::Initial => 400,
            FontWeightValue::Bold => 700,
            FontWeightValue::Bolder => parent.weight.saturating_add(200).min(900),
            FontWeightValue::Lighter => parent.weight.saturating_sub(200).max(100),
            FontWeightValue::Number(n) => n,
            FontWeightValue::Inherit => parent.weight,
        };
    }
    if let Some((_, italic)) = cascaded.font_style {
        style.italic = match italic {
            Inheritable::Value(v) => v,
            Inheritable::Inherit => parent.italic,
            Inheritable::Initial => false,
        };
    }
    if let Some((_, fam)) = &cascaded.font_family {
        style.families = match fam {
            Inheritable::Value(list) => list.clone(),
            Inheritable::Inherit => parent.families.clone(),
            Inheritable::Initial => Vec::new(),
        };
    }

    // 14. Float.
    if let Some((_, fl)) = cascaded.float {
        style.float = match fl {
            Inheritable::Value(f) => f,
            Inheritable::Inherit => parent.float,
            Inheritable::Initial => Float::None,
        };
    }

    if let Some((_, size)) = cascaded.initial_letter {
        style.initial_letter = size;
    }

    // 16. Writing mode (vertical-rl / vertical-lr).
    if let Some((_, vert)) = cascaded.vertical {
        style.vertical = match vert {
            Inheritable::Value(v) => v,
            Inheritable::Inherit => parent.vertical,
            Inheritable::Initial => false,
        };
    }

    // 17. Duokan bleed & single image.
    if let Some((_, bleed)) = cascaded.bleed {
        style.bleed = bleed;
    }
    if let Some((_, single)) = cascaded.single {
        style.single = single;
    } else if settings.embedded_styles
        && (node.has_class_ignore_ascii_case("duokan-image-single")
            || node.has_class_ignore_ascii_case("duokan-image-gallery-cell")
            || (parent.single && matches!(node.tag(), "img" | "svg" | "a" | "span")))
    {
        style.single = true;
    }
    if style.single {
        if cascaded.align.is_none() {
            style.align = Align::Center;
        }
        if cascaded.indent.is_none() {
            style.indent = 0.0;
        }
    }

    // 18. Whitespace preservation.
    if let Some((_, preserve)) = cascaded.preserve_space {
        style.preserve_space = match preserve {
            Inheritable::Value(v) => v,
            Inheritable::Inherit => parent.preserve_space,
            Inheritable::Initial => false,
        };
    }

    // 19. Table CSS properties and HTML presentational attributes.
    if let Some((_, va)) = cascaded.vertical_align {
        style.vertical_align = match va {
            Inheritable::Value(v) => v,
            Inheritable::Inherit => parent.vertical_align,
            Inheritable::Initial => VerticalAlign::Top,
        };
    }
    if let Some((_, bc)) = cascaded.border_collapse {
        style.border_collapse = match bc {
            Inheritable::Value(v) => v,
            Inheritable::Inherit => parent.border_collapse,
            Inheritable::Initial => false,
        };
    }
    if let Some((_, bs)) = cascaded.border_spacing {
        style.border_spacing = match bs {
            Inheritable::Value(len) => units.resolve_length(len, em, em).max(0.0),
            Inheritable::Inherit => parent.border_spacing,
            Inheritable::Initial => 0.0,
        };
    }

    let tag = node.tag();
    let author_rank = Origin::Author.cascade_rank(false);
    if tag == "table" {
        style.table_cell_border = 0.0;
        style.table_cell_padding = None;
        if let Some(raw_border) = node.attr("border") {
            let trimmed = raw_border.trim();
            let bw = if trimmed.is_empty() {
                Some(1.0)
            } else {
                trimmed
                    .trim_end_matches("px")
                    .parse::<f32>()
                    .ok()
                    .filter(|v| *v > 0.0)
            };
            if let Some(bw) = bw {
                let outer = (bw * units.px_scale).clamp(1.0, 12.0);
                for side in 0..4 {
                    if cascaded.border_style[side].is_none() {
                        style.border[side] = outer;
                    }
                }
                style.table_cell_border = (1.0 * units.px_scale).max(1.0);
            }
        }
        if let Some(cp) = node
            .attr("cellpadding")
            .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
            .filter(|v| *v >= 0.0)
        {
            style.table_cell_padding = Some((cp * units.px_scale).max(0.0));
        }
        if cascaded.border_spacing.is_none() {
            if let Some(cs) = node
                .attr("cellspacing")
                .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
                .filter(|v| *v >= 0.0)
            {
                style.border_spacing = (cs * units.px_scale).max(0.0);
            }
        }
        if let Some(align) = node.attr("align") {
            if align.trim().eq_ignore_ascii_case("center")
                && cascaded.margin[1].is_none()
                && cascaded.margin[3].is_none()
            {
                style.auto_margin = [true, true];
            }
        }
    }
    if matches!(
        tag,
        "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
    ) {
        if cascaded.background.is_none() {
            if let Some(ColorValue::Gray(g)) = node.attr("bgcolor").and_then(parse_color_value) {
                style.background = Some(g);
            }
        }
        if tag != "table" {
            let has_author_align = cascaded.align.is_some_and(|(k, _)| k.rank >= author_rank);
            if !has_author_align {
                if let Some(align) = node.attr("align") {
                    match align.trim().to_ascii_lowercase().as_str() {
                        "left" => style.align = Align::Left,
                        "center" => style.align = Align::Center,
                        "right" => style.align = Align::Right,
                        "justify" => style.align = Align::Justify,
                        _ => {}
                    }
                }
            }
            let has_author_va = cascaded
                .vertical_align
                .is_some_and(|(k, _)| k.rank >= author_rank);
            if !has_author_va {
                if let Some(valign) = node.attr("valign") {
                    match valign.trim().to_ascii_lowercase().as_str() {
                        "top" => style.vertical_align = VerticalAlign::Top,
                        "middle" | "center" => style.vertical_align = VerticalAlign::Middle,
                        "bottom" | "baseline" => style.vertical_align = VerticalAlign::Bottom,
                        _ => {}
                    }
                }
            }
        }
    }
    if matches!(tag, "table" | "td" | "th" | "col") && cascaded.width.is_none() {
        if let Some(raw_w) = node.attr("width").map(str::trim) {
            if let Some(pct_str) = raw_w.strip_suffix('%') {
                if let Ok(pct) = pct_str.trim().parse::<f32>() {
                    if pct > 0.0 {
                        let frac = (pct / 100.0).min(1.0);
                        style.width_pct = Some(frac);
                        style.width = Some(units.viewport_w * frac);
                    }
                }
            } else if let Ok(px) = raw_w.trim_end_matches("px").trim().parse::<f32>() {
                if px > 0.0 {
                    style.width = Some((px * units.px_scale).max(1.0));
                }
            }
        }
    }
    if matches!(tag, "td" | "th") {
        if let Some(cp) = parent.table_cell_padding {
            for side in 0..4 {
                let has_author_pad =
                    cascaded.padding[side].is_some_and(|(k, _)| k.rank >= author_rank);
                if !has_author_pad {
                    style.padding[side] = cp;
                }
            }
        }
        if parent.table_cell_border > 0.0 {
            for side in 0..4 {
                if cascaded.border_style[side].is_none() {
                    style.border[side] = parent.table_cell_border;
                }
            }
        }
    }

    (style, lh_spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::Dom;

    fn node_idx_by_id(dom: &Dom, id: &str) -> usize {
        dom.nodes
            .iter()
            .position(|n| n.attr("id") == Some(id))
            .expect("node id present")
    }

    #[test]
    fn fine_reader_defaults_yield_to_publisher_indent_and_first_letter() {
        let dom = Dom::html(r#"<style>
            .poem { text-indent: 0; }
            .cap::first-letter { float: left; font-size: 3em; margin-right: .2em; font-weight: bold; }
            </style>
            <p id="plain">Body</p><p id="poem" class="poem">Verse</p>
            <p id="cap" class="cap">Cap</p>
            <div class="poem"><p id="inherited">Inherited verse</p></div>"#).unwrap();
        let settings = LayoutSettings {
            fine_typesetting: true,
            user_css: Some("p { text-indent: 2em; }".into()),
            ..LayoutSettings::default()
        };
        let styles = compute_with_book_css(
            &dom,
            "chapter.xhtml",
            &[],
            &settings,
            (480, 640),
            true,
            |_| None,
        );
        let style = |id: &str| &styles.nodes[node_idx_by_id(&dom, id)];
        assert_eq!(style("plain").indent, style("plain").size * 2.0);
        assert_eq!(style("poem").indent, 0.0);
        assert_eq!(style("inherited").indent, 0.0);
        let cap = style("cap");
        let letter = cap.first_letter.as_ref().unwrap();
        assert_eq!(letter.size, cap.size * 3.0);
        assert!((letter.margin[1] - letter.size * 0.2).abs() < 0.01);
        assert_eq!(letter.weight, 700);
        assert_eq!(letter.float, Float::Left);
    }

    #[test]
    fn reader_weight_offsets_normal_bold_and_numeric_author_weights() {
        let dom = Dom::html(
            r#"<p id="normal" style="font-weight:400"><span id="inherited">regular</span> <b id="strong">bold</b><span id="custom" style="font-weight:500">medium</span></p>"#,
        ).unwrap();
        let settings = LayoutSettings {
            font_weight: 600,
            ..LayoutSettings::default()
        };
        let styles = compute(&dom, "chapter.xhtml", &settings, (480, 640), |_| None);
        assert_eq!(styles.nodes[node_idx_by_id(&dom, "normal")].weight, 600);
        let inherited = node_idx_by_id(&dom, "inherited");
        assert_eq!(styles.nodes[inherited].weight, 600);
        assert_eq!(styles.nodes[dom.nodes[inherited].children[0]].weight, 600);
        assert_eq!(styles.nodes[node_idx_by_id(&dom, "strong")].weight, 900);
        assert_eq!(styles.nodes[node_idx_by_id(&dom, "custom")].weight, 700);
    }

    #[test]
    fn ua_styles_apply_blocks_headings_and_emphasis() {
        let dom = Dom::html(
            r#"<html><head><title>T</title></head><body>
                <h1 id="h1">Heading</h1>
                <p id="p">Normal <strong id="st">bold</strong> <em id="em">italic</em></p>
                <pre id="pre">code</pre>
            </body></html>"#,
        )
        .unwrap();
        let settings = LayoutSettings::default();
        let styles = compute(&dom, "OEBPS/ch1.xhtml", &settings, (1200, 1600), |_| None);

        let head = dom.nodes.iter().position(|n| n.tag() == "head").unwrap();
        assert_eq!(styles.nodes[head].display, Display::None);

        let h1 = &styles.nodes[node_idx_by_id(&dom, "h1")];
        assert_eq!(h1.display, Display::Block);
        assert_eq!(h1.weight, 700);
        assert!((h1.size - 92.0).abs() < 0.01);

        let st = &styles.nodes[node_idx_by_id(&dom, "st")];
        assert_eq!(st.display, Display::Inline);
        assert_eq!(st.weight, 700);

        let em = &styles.nodes[node_idx_by_id(&dom, "em")];
        assert!(em.italic);

        let pre = &styles.nodes[node_idx_by_id(&dom, "pre")];
        assert_eq!(pre.display, Display::Block);
        assert!(pre.preserve_space);
    }

    #[test]
    fn selectors_specificity_and_important_cascade() {
        let dom = Dom::html(
            r#"<html><head><style>
                div p { color: #111111; text-align: left; }
                div > p.lead { color: #444444; text-align: center; }
                #hero { color: #888888; }
                p[data-role="quote"] { text-align: right !important; }
                p.lead, span.note { font-style: italic; }
                p::after { display: none; }
            </style></head><body>
                <div class="wrap">
                    <p id="hero" class="lead" data-role="quote" style="color: #cccccc; text-align: justify;">
                        Text <span id="sp" class="note">hi</span>
                    </p>
                </div>
            </body></html>"#,
        ).unwrap();
        let settings = LayoutSettings::default();
        let styles = compute(&dom, "ch1.xhtml", &settings, (1000, 1400), |_| None);

        let hero_idx = node_idx_by_id(&dom, "hero");
        let hero = &styles.nodes[hero_idx];
        // Inline style beats #id selector for normal color (#ccc -> 204).
        assert_eq!(hero.color, 204);
        // !important attribute selector beats inline normal text-align.
        assert_eq!(hero.align, Align::Right);
        assert!(hero.italic);
        // p::after { display: none } must NOT hide <p>.
        assert_eq!(hero.display, Display::Block);

        // Text child inherits color/align/italic from parent <p>.
        let text_child = dom.nodes[hero_idx].children[0];
        assert_eq!(styles.nodes[text_child].color, 204);
        assert_eq!(styles.nodes[text_child].align, Align::Right);
        assert!(styles.nodes[text_child].italic);

        let sp = &styles.nodes[node_idx_by_id(&dom, "sp")];
        assert!(sp.italic);
        assert_eq!(sp.color, 204);
    }

    #[test]
    fn units_dpi_negative_margins_and_viewport_percent() {
        let dom = Dom::html(
            r#"<html><head><style>
                #box {
                    font-size: 12pt;
                    margin: -10px 0 0 -2em;
                    width: 50%;
                    height: 25%;
                    border: 2px solid #808080;
                    border-radius: 8px;
                }
            </style></head><body><div id="box">x</div></body></html>"#,
        )
        .unwrap();
        let fine = LayoutSettings {
            dpi: 288, // px_scale = 3.0, pt_scale = 4.0
            fine_typesetting: true,
            ..LayoutSettings::default()
        };
        let styles = compute(&dom, "ch1.xhtml", &fine, (1000, 2000), |_| None);
        let b = &styles.nodes[node_idx_by_id(&dom, "box")];
        assert!((b.size - 48.0).abs() < 0.01); // 12pt * 288 / 72 = 48
        assert!((b.margin[0] - (-30.0)).abs() < 0.01); // -10px * 3 = -30
        assert!((b.margin[3] - (-96.0)).abs() < 0.01); // -2em * 48 = -96
        assert_eq!(b.width, Some(500.0));
        assert_eq!(b.height, Some(500.0));
        assert!((b.border[0] - 6.0).abs() < 0.01); // 2px * 3 = 6
        assert_eq!(b.border_gray, [128; 4]);
        assert!((b.radius - 24.0).abs() < 0.01);

        // Non-fine mode uses 96 DPI (px_scale = 1.0, pt_scale = 4/3).
        let legacy = LayoutSettings {
            dpi: 288,
            fine_typesetting: false,
            ..LayoutSettings::default()
        };
        let styles_legacy = compute(&dom, "ch1.xhtml", &legacy, (1000, 2000), |_| None);
        let bl = &styles_legacy.nodes[node_idx_by_id(&dom, "box")];
        assert!((bl.size - 16.0).abs() < 0.01);
        assert!((bl.margin[0] - (-10.0)).abs() < 0.01);
    }

    #[test]
    fn duokan_extensions_and_embedded_fonts_and_user_css() {
        let dom = Dom::html(
            r#"<html><head>
                <link rel="stylesheet" href="../Styles/book.css"/>
            </head><body>
                <p id="p1" class="dk">Paragraph</p>
                <div id="wrap" class="duokan-image-single"><img id="im" src="../Images/a.png"/></div>
            </body></html>"#,
        ).unwrap();
        let book_css = br#"
            @import "sub.css";
            @font-face {
                font-family: "CustomSerif";
                src: url("../Fonts/custom.ttf") format("truetype");
                font-weight: 700;
                font-style: italic;
            }
            p.dk {
                duokan-text-indent: 2em;
                duokan-bleed: lefttopright;
                font-family: "CustomSerif", "DK-SONGTI";
                initial-letter: 3;
                writing-mode: vertical-rl;
            }
        "#;
        let sub_css = b"p.dk { background-color: #dddddd; }";

        let loader = |key: &str| match key {
            "OEBPS/Styles/book.css" => Some(book_css.to_vec()),
            "OEBPS/Styles/sub.css" => Some(sub_css.to_vec()),
            _ => None,
        };

        let settings = LayoutSettings::default();
        let styles = compute(
            &dom,
            "OEBPS/Text/ch1.xhtml",
            &settings,
            (1200, 1600),
            loader,
        );
        assert_eq!(styles.faces.len(), 1);
        assert_eq!(styles.faces[0].family, "CustomSerif");
        assert_eq!(styles.faces[0].key, "OEBPS/Fonts/custom.ttf");
        assert_eq!(styles.faces[0].weight, 700);
        assert!(styles.faces[0].italic);

        let p1 = &styles.nodes[node_idx_by_id(&dom, "p1")];
        assert!((p1.indent - 92.0).abs() < 0.01); // 2em * 46
        assert_eq!(p1.bleed, [true, true, true]);
        assert_eq!(p1.background, Some(221));
        assert_eq!(p1.families, vec!["CustomSerif", "DK-SONGTI"]);
        assert!((p1.initial_letter - 3.0).abs() < 0.01);
        assert!(p1.vertical);

        let wrap = &styles.nodes[node_idx_by_id(&dom, "wrap")];
        let im = &styles.nodes[node_idx_by_id(&dom, "im")];
        assert!(wrap.single);
        assert!(im.single);

        // embedded_fonts requires BOTH fine_typesetting and embedded_styles.
        let no_fine = LayoutSettings {
            fine_typesetting: false,
            ..LayoutSettings::default()
        };
        let styles_nf = compute(&dom, "OEBPS/Text/ch1.xhtml", &no_fine, (1200, 1600), loader);
        assert!(styles_nf.faces.is_empty());
        assert!(styles_nf.nodes[node_idx_by_id(&dom, "p1")]
            .families
            .is_empty());

        // User CSS applies even when embedded_styles is false.
        let user_only = LayoutSettings {
            embedded_styles: false,
            user_css: Some("p.dk { text-align: center; duokan-text-indent: 1em; }".to_owned()),
            ..LayoutSettings::default()
        };
        let styles_u = compute(
            &dom,
            "OEBPS/Text/ch1.xhtml",
            &user_only,
            (1200, 1600),
            loader,
        );
        assert!(styles_u.faces.is_empty());
        let p1_u = &styles_u.nodes[node_idx_by_id(&dom, "p1")];
        assert_eq!(p1_u.align, Align::Center);
        assert!((p1_u.indent - 46.0).abs() < 0.01);
        assert_eq!(p1_u.bleed, [false, false, false]);
    }

    #[test]
    fn invalid_background_url_keeps_the_earlier_local_image() {
        let dom =
            Dom::html(r#"<link rel="stylesheet" href="../styles/book.css"><p id="p">Ink</p>"#)
                .unwrap();
        let settings = LayoutSettings::default();
        let styles = compute(
            &dom,
            "OPS/text/chapter.xhtml",
            &settings,
            (480, 640),
            |key| {
                (key == "OPS/styles/book.css").then(|| {
                    br#"
                p { background-image: url(../images/local.png); }
                p { background-image: url(https://example.invalid/remote.png); }
            "#
                    .to_vec()
                })
            },
        );
        assert_eq!(
            styles.nodes[node_idx_by_id(&dom, "p")]
                .background_image
                .as_deref(),
            Some("OPS/images/local.png"),
        );
    }

    #[test]
    fn external_urls_and_import_cycles_are_rejected() {
        let dom = Dom::html(
            r#"<html><head>
                <link rel="stylesheet" href="https://evil.example/leak.css"/>
                <link rel="stylesheet" href="a.css"/>
            </head><body><p id="p">hi</p></body></html>"#,
        )
        .unwrap();
        let a_css = br#"
            @import "b.css";
            @import "http://evil.example/bad.css";
            @font-face { font-family: "Leak"; src: url("https://evil.example/f.ttf"); }
            #p { color: #222222; }
        "#;
        let b_css = b"@import \"a.css\"; #p { font-weight: bold; }";

        let styles = compute(
            &dom,
            "OEBPS/ch1.xhtml",
            &LayoutSettings::default(),
            (800, 1000),
            |key| {
                assert!(
                    !key.contains("evil.example"),
                    "external URL must never be loaded"
                );
                match key {
                    "OEBPS/a.css" => Some(a_css.to_vec()),
                    "OEBPS/b.css" => Some(b_css.to_vec()),
                    _ => None,
                }
            },
        );
        assert!(styles.faces.is_empty());
        let p = &styles.nodes[node_idx_by_id(&dom, "p")];
        assert_eq!(p.color, 34);
        assert_eq!(p.weight, 700);
    }

    #[test]
    fn shared_book_css_keeps_flow_order_and_respects_embedded_styles() {
        let dom = Dom::html(
            r#"<html><head><style>p { text-align: left; color: #111111; }</style></head>
               <body><p id="p">text</p></body></html>"#,
        )
        .unwrap();
        let book_css = [
            Arc::<str>::from("p { text-align: center; color: #303030; }"),
            Arc::<str>::from("p { text-align: right; }"),
        ];
        let settings = LayoutSettings::default();
        let styles = compute_with_book_css(
            &dom,
            "ch1.xhtml",
            &book_css,
            &settings,
            (600, 800),
            false,
            |_| None,
        );
        let p = &styles.nodes[node_idx_by_id(&dom, "p")];
        // Shared flows apply after the chapter's own <style>, in flow order.
        assert_eq!(p.align, Align::Right);
        assert_eq!(p.color, 48);

        // embedded_styles=false must disable shared CSS just like chapter CSS.
        let disabled = LayoutSettings {
            embedded_styles: false,
            ..LayoutSettings::default()
        };
        let styles = compute_with_book_css(
            &dom,
            "ch1.xhtml",
            &book_css,
            &disabled,
            (600, 800),
            false,
            |_| None,
        );
        let p = &styles.nodes[node_idx_by_id(&dom, "p")];
        assert_eq!(p.align, Align::Left);
        assert_ne!(p.color, 48);

        // User CSS still cascades after shared book CSS.
        let user = LayoutSettings {
            user_css: Some("p { text-align: justify; }".to_owned()),
            ..LayoutSettings::default()
        };
        let styles = compute_with_book_css(
            &dom,
            "ch1.xhtml",
            &book_css,
            &user,
            (600, 800),
            false,
            |_| None,
        );
        assert_eq!(
            styles.nodes[node_idx_by_id(&dom, "p")].align,
            Align::Justify
        );
    }

    #[test]
    fn fine_typesetting_preserves_special_layouts_and_allows_fine_tuning() {
        let dom = Dom::html(
            r#"<html><head><style>
                @font-face { font-family: "BookTitleFont"; src: url("title.ttf"); }
                body { font-family: "SimSun", serif; font-size: 16px; line-height: 1.5; }
                p.zw, .content p { text-indent: 2em; margin-top: 0.2em; margin-bottom: 0.5em; line-height: 1.5; }
                h1.title { text-align: center; font-size: 1.6em; font-family: "BookTitleFont", serif; margin: 1em 0; }
                p.center { text-align: center; }
                .poem { margin-left: 2em; margin-top: 1em; margin-bottom: 1em; }
                blockquote { margin: 1em 2em; }
                figcaption { text-align: center; font-size: 0.9em; }
            </style></head><body>
                <h1 id="h1" class="title">第一章 精排标题</h1>
                <p id="p_center" class="center">居中题记</p>
                <div class="poem"><p id="p_poem">床前明月光</p></div>
                <blockquote><p id="p_quote">子曰：学而时习之。</p></blockquote>
                <figure><figcaption><p id="p_cap">图 1-1</p></figcaption></figure>
                <p id="p_zw" class="zw">这是正文第一段，带常见正文类名。</p>
                <div class="content"><p id="p_content">这是正文第二段，在内容容器内。</p></div>
            </body></html>"#,
        )
        .unwrap();

        let user_css = "body {\n    line-height: 2.00;\n    page-break-before: always;\n}\np {\n    text-indent: 0em;\n    line-height: 2.00;\n    margin-top: 0em;\n    margin-bottom: 1.2em;\n}";
        let settings = LayoutSettings {
            font_size_px: 48,
            fine_typesetting: true,
            embedded_styles: true,
            embedded_fonts: true,
            font_face: "Literata".to_owned(),
            fallback_font_faces: vec!["Noto Sans SC".to_owned()],
            user_css: Some(user_css.to_owned()),
            ..LayoutSettings::default()
        };
        let styles = compute_with_book_css(
            &dom,
            "ch1.xhtml",
            &[],
            &settings,
            (1072, 1448),
            true,
            |_| None,
        );
        let style = |id: &str| &styles.nodes[node_idx_by_id(&dom, id)];

        // Problem A: Special publisher layouts must be preserved (not indented or flattened).
        assert_eq!(style("h1").align, Align::Center);
        assert_eq!(
            style("h1").indent,
            0.0,
            "centered heading must not inherit indent"
        );
        assert!(
            style("h1").families.iter().any(|f| f == "BookTitleFont"),
            "heading @font-face must be preserved when embedded_fonts=true: {:?}",
            style("h1").families
        );
        assert_eq!(style("p_center").align, Align::Center);
        assert_eq!(style("p_center").indent, 0.0);
        assert_eq!(
            style("p_poem").indent,
            0.0,
            "poem <p> must not be forced to indent"
        );
        assert_eq!(
            style("p_quote").indent,
            0.0,
            "blockquote <p> must not be forced to indent"
        );
        assert_eq!(
            style("p_cap").indent,
            0.0,
            "figcaption <p> must not be forced to indent"
        );

        // Problem B: User fine-tuning controls must take effect on body paragraphs (even with .zw / .content p).
        let p_zw = style("p_zw");
        let p_content = style("p_content");
        assert!(
            (p_zw.size - 48.0).abs() < 0.1,
            "user font_size_px=48 must override body 16px: got {}",
            p_zw.size
        );
        assert!(
            (p_zw.line_height - p_zw.size * 2.0).abs() < 0.5,
            "user line-height 2.00 must apply to p.zw: got {} (size {})",
            p_zw.line_height,
            p_zw.size
        );
        assert!(
            (p_zw.margin[2] - p_zw.size * 1.2).abs() < 0.5,
            "user margin-bottom 1.2em must apply to p.zw: got {}",
            p_zw.margin[2]
        );
        assert_eq!(p_zw.indent, 0.0, "user text-indent 0em must apply to p.zw");
        assert!(
            (p_content.line_height - p_content.size * 2.0).abs() < 0.5,
            "user line-height 2.00 must apply to .content p: got {}",
            p_content.line_height
        );
        assert!(
            !p_zw
                .families
                .iter()
                .any(|f| f.eq_ignore_ascii_case("SimSun")),
            "non-embedded body font-family SimSun must yield to user font: {:?}",
            p_zw.families
        );

        // Now test changing indent to 2em and gap to 0em in fine mode.
        let user_css_indent2 = "body {\n    line-height: 1.60;\n    page-break-before: always;\n}\np {\n    text-indent: 2em;\n    line-height: 1.60;\n    margin-top: 0em;\n    margin-bottom: 0em;\n}";
        let settings2 = LayoutSettings {
            user_css: Some(user_css_indent2.to_owned()),
            ..settings
        };
        let styles2 = compute_with_book_css(
            &dom,
            "ch1.xhtml",
            &[],
            &settings2,
            (1072, 1448),
            true,
            |_| None,
        );
        let p_zw2 = &styles2.nodes[node_idx_by_id(&dom, "p_zw")];
        assert!(
            (p_zw2.indent - p_zw2.size * 2.0).abs() < 0.1,
            "user text-indent 2em must apply to p.zw: got {}",
            p_zw2.indent
        );
        assert!(
            p_zw2.margin[2].abs() < 0.1,
            "user margin-bottom 0em must apply to p.zw: got {}",
            p_zw2.margin[2]
        );
        // Special blocks must STILL remain unindented even when user indent is 2em!
        assert_eq!(styles2.nodes[node_idx_by_id(&dom, "p_poem")].indent, 0.0);
        assert_eq!(styles2.nodes[node_idx_by_id(&dom, "p_quote")].indent, 0.0);
        assert_eq!(styles2.nodes[node_idx_by_id(&dom, "p_cap")].indent, 0.0);
        assert_eq!(styles2.nodes[node_idx_by_id(&dom, "p_center")].indent, 0.0);
    }
}
