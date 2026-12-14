//! Lightweight HTML5/XHTML/TXT DOM with stable XPointer paths.

use std::collections::BTreeMap;

use inkread_engine::{Error, Result};
use roxmltree::{Document as XmlDocument, NodeType as XmlNodeType, ParsingOptions};
use scraper::{Html, Node as ScraperNode};

/// Maximum byte length accepted for a single chapter HTML/XHTML/TXT input.
pub(crate) const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
/// Maximum number of DOM nodes created for a single chapter.
pub(crate) const MAX_DOM_NODES: usize = 100_000;
/// Maximum element nesting depth preserved in the DOM tree.
pub(crate) const MAX_DOM_DEPTH: usize = 128;
/// Maximum number of attributes stored per element node.
pub(crate) const MAX_ATTRS_PER_NODE: usize = 64;
/// Maximum byte length stored for a single attribute value.
pub(crate) const MAX_ATTR_VALUE_BYTES: usize = 64 * 1024;

const NS_XLINK: &str = "http://www.w3.org/1999/xlink";
const NS_EPUB: &str = "http://www.idpf.org/2007/ops";
const NS_XML: &str = "http://www.w3.org/XML/1998/namespace";

/// Chapter-local DOM tree rooted at `<html>`, with `body` pointing to `<body>`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Dom {
    pub(crate) nodes: Vec<Node>,
    pub(crate) body: usize,
}

/// A single DOM node with parent/children indices and stable DocFragment-relative XPointer path.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub(crate) kind: Kind,
    pub(crate) children: Vec<usize>,
    pub(crate) parent: Option<usize>,
    pub(crate) path: String,
}

/// Payload of a DOM node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Element {
        tag: String,
        attrs: BTreeMap<String, String>,
    },
    Text(String),
}

impl Node {
    /// Element tag name in ASCII lowercase, or empty string for text nodes.
    pub(crate) fn tag(&self) -> &str {
        match &self.kind {
            Kind::Element { tag, .. } => tag.as_str(),
            Kind::Text(_) => "",
        }
    }

    /// Look up an attribute value by exact name first, then ASCII case-insensitive fallback.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        let Kind::Element { attrs, .. } = &self.kind else {
            return None;
        };
        if let Some(value) = attrs.get(name) {
            return Some(value.as_str());
        }
        attrs
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Whether this node is an element.
    pub(crate) fn is_element(&self) -> bool {
        matches!(self.kind, Kind::Element { .. })
    }

    /// Text payload if this is a text node.
    pub(crate) fn text(&self) -> Option<&str> {
        match &self.kind {
            Kind::Text(value) => Some(value.as_str()),
            Kind::Element { .. } => None,
        }
    }

    /// Iterate over ASCII whitespace-separated CSS class tokens on this element.
    pub(crate) fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or("").split_ascii_whitespace()
    }

    /// Check whether this element carries a CSS class token (ASCII case-sensitive).
    pub(crate) fn has_class(&self, class: &str) -> bool {
        self.classes().any(|token| token == class)
    }

    /// Check whether this element carries a CSS class token ignoring ASCII case.
    pub(crate) fn has_class_ignore_ascii_case(&self, class: &str) -> bool {
        self.classes()
            .any(|token| token.eq_ignore_ascii_case(class))
    }
}

impl Dom {
    /// Parse an HTML5 or XHTML chapter into a bounded DOM with stable XPointer paths.
    pub(crate) fn html(input: &str) -> Result<Self> {
        let input = chapter_input(input)?;
        let mut dom = match try_parse_xhtml(input)? {
            Some(dom) => dom,
            None => parse_html5(input)?,
        };
        ensure_body(&mut dom);
        assign_paths(&mut dom);
        Ok(dom)
    }

    /// Parse plain text into a DOM splitting paragraphs on newlines (`\n` / `\r\n`).
    pub(crate) fn text(input: &str) -> Result<Self> {
        let input = chapter_input(input)?;
        let mut dom = Self::default();
        let html = dom.push_element(None, "html".to_owned(), BTreeMap::new());
        let body = dom.push_element(Some(html), "body".to_owned(), BTreeMap::new());
        dom.body = body;

        for raw_line in input.split('\n') {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if line.trim().is_empty() {
                continue;
            }
            if dom.nodes.len() + 2 > MAX_DOM_NODES {
                return Err(dom_limit("节点数"));
            }
            let p = dom.push_element(Some(body), "p".to_owned(), BTreeMap::new());
            dom.push_text(p, line)?;
        }

        assign_paths(&mut dom);
        Ok(dom)
    }

    /// Collect all descendant text inside `root` iteratively in document order.
    pub(crate) fn collect_text(&self, root: usize, max_bytes: usize) -> String {
        let mut out = String::new();
        if root >= self.nodes.len() {
            return out;
        }
        let mut stack = vec![root];
        while let Some(idx) = stack.pop() {
            let node = &self.nodes[idx];
            match &node.kind {
                Kind::Text(value) => {
                    if out.len() >= max_bytes {
                        break;
                    }
                    let remain = max_bytes - out.len();
                    out.push_str(truncate_utf8(value, remain));
                }
                Kind::Element { .. } => {
                    for &child in node.children.iter().rev() {
                        stack.push(child);
                    }
                }
            }
        }
        out
    }

    fn push_element(
        &mut self,
        parent: Option<usize>,
        tag: String,
        attrs: BTreeMap<String, String>,
    ) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(Node {
            kind: Kind::Element { tag, attrs },
            children: Vec::new(),
            parent,
            path: String::new(),
        });
        if let Some(parent_idx) = parent {
            self.nodes[parent_idx].children.push(idx);
        }
        idx
    }

    fn push_text(&mut self, parent: usize, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        // Coalesce adjacent text nodes under the same parent for canonical XPointer indices.
        if let Some(&last_child) = self.nodes[parent].children.last() {
            if let Kind::Text(existing) = &mut self.nodes[last_child].kind {
                existing.push_str(text);
                return Ok(());
            }
        }
        if self.nodes.len() >= MAX_DOM_NODES {
            return Err(dom_limit("节点数"));
        }
        let idx = self.nodes.len();
        self.nodes.push(Node {
            kind: Kind::Text(text.to_owned()),
            children: Vec::new(),
            parent: Some(parent),
            path: String::new(),
        });
        self.nodes[parent].children.push(idx);
        Ok(())
    }
}

fn chapter_input(input: &str) -> Result<&str> {
    let input = strip_bom(input);
    if input.len() > MAX_INPUT_BYTES {
        return Err(dom_limit("输入字节数"));
    }
    Ok(input)
}

fn dom_limit(limit: &str) -> Error {
    Error::Open(format!("章节 DOM {limit}超过上限"))
}

fn check_element(nodes: usize, depth: usize, attributes: usize) -> Result<()> {
    if nodes >= MAX_DOM_NODES {
        return Err(dom_limit("节点数"));
    }
    if depth > MAX_DOM_DEPTH {
        return Err(dom_limit("嵌套层数"));
    }
    if attributes > MAX_ATTRS_PER_NODE {
        return Err(dom_limit("单节点属性数"));
    }
    Ok(())
}

fn attribute_value(value: &str) -> Result<String> {
    if value.len() > MAX_ATTR_VALUE_BYTES {
        return Err(dom_limit("属性值字节数"));
    }
    Ok(value.to_owned())
}

fn strip_bom(input: &str) -> &str {
    input.strip_prefix('\u{FEFF}').unwrap_or(input)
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

fn looks_like_xhtml(input: &str) -> bool {
    let probe = truncate_utf8(input.trim_start(), 2048);
    probe.starts_with("<?xml")
        || probe.contains("http://www.w3.org/1999/xhtml")
        || probe.contains("xmlns:epub=")
        || probe.contains("xmlns:xlink=")
}

/// Reject documents declaring DTD entities in the XML prolog before allowing DTD syntax.
fn contains_entity_decl(input: &str) -> bool {
    input
        .as_bytes()
        .windows(8)
        .any(|window| window.eq_ignore_ascii_case(b"<!ENTITY"))
}

fn try_parse_xhtml(input: &str) -> Result<Option<Dom>> {
    if !looks_like_xhtml(input) || contains_entity_decl(input) {
        return Ok(None);
    }
    let options = ParsingOptions {
        allow_dtd: true,
        nodes_limit: MAX_DOM_NODES as u32,
        entity_resolver: None,
    };
    let doc = match XmlDocument::parse_with_options(input, options) {
        Ok(doc) => doc,
        Err(roxmltree::Error::NodesLimitReached) => return Err(dom_limit("节点数")),
        Err(_) => return Ok(None),
    };
    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("html") {
        return Ok(None);
    }
    if !root
        .descendants()
        .any(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("body"))
    {
        return Ok(None);
    }

    let mut dom = Dom::default();
    let mut stack: Vec<(roxmltree::Node<'_, '_>, Option<usize>, usize, bool)> =
        vec![(root, None, 0, false)];

    while let Some((xml_node, parent_idx, depth, in_svg)) = stack.pop() {
        match xml_node.node_type() {
            XmlNodeType::Element => {
                check_element(dom.nodes.len(), depth, xml_node.attributes().len())?;
                let tag = xml_node.tag_name().name().to_ascii_lowercase();
                let next_svg = in_svg || tag == "svg";
                let mut attrs = BTreeMap::new();
                for attr in xml_node.attributes() {
                    let key = normalize_xml_attr_name(&xml_node, &attr, next_svg);
                    let value = attribute_value(attr.value())?;
                    attrs.insert(key, value);
                }
                let idx = dom.push_element(parent_idx, tag, attrs);
                let children: Vec<_> = xml_node.children().collect();
                for child in children.into_iter().rev() {
                    stack.push((child, Some(idx), depth + 1, next_svg));
                }
            }
            XmlNodeType::Text => {
                if let (Some(parent), Some(text)) = (parent_idx, xml_node.text()) {
                    dom.push_text(parent, text)?;
                }
            }
            _ => {}
        }
    }

    Ok(Some(dom))
}

fn normalize_xml_attr_name(
    node: &roxmltree::Node<'_, '_>,
    attr: &roxmltree::Attribute<'_, '_>,
    in_svg: bool,
) -> String {
    let local = attr.name();
    match attr.namespace() {
        Some(NS_XLINK) => format!("xlink:{}", local.to_ascii_lowercase()),
        Some(NS_EPUB) => format!("epub:{}", local.to_ascii_lowercase()),
        Some(NS_XML) => format!("xml:{}", local.to_ascii_lowercase()),
        Some(ns) => {
            if let Some(prefix) = node.lookup_prefix(ns).filter(|p| !p.is_empty()) {
                format!("{}:{}", prefix.to_ascii_lowercase(), local)
            } else if in_svg {
                local.to_owned()
            } else {
                local.to_ascii_lowercase()
            }
        }
        None => {
            if in_svg {
                local.to_owned()
            } else {
                local.to_ascii_lowercase()
            }
        }
    }
}

fn parse_html5(input: &str) -> Result<Dom> {
    let doc = Html::parse_document(input);
    let mut dom = Dom::default();
    let mut stack = Vec::new();

    let root_children: Vec<_> = doc.tree.root().children().collect();
    for child in root_children.into_iter().rev() {
        stack.push((child, None::<usize>, 0usize));
    }

    while let Some((node_ref, parent_idx, depth)) = stack.pop() {
        match node_ref.value() {
            ScraperNode::Element(elem) => {
                check_element(dom.nodes.len(), depth, elem.attrs.len())?;
                let tag = elem.name().to_ascii_lowercase();
                let mut attrs = BTreeMap::new();
                for (qual, value) in elem.attrs.iter() {
                    let key = normalize_html5_attr_name(
                        qual.ns.as_ref(),
                        qual.prefix.as_deref(),
                        qual.local.as_ref(),
                    );
                    let val = attribute_value(value.as_ref())?;
                    attrs.insert(key, val);
                }
                let idx = dom.push_element(parent_idx, tag, attrs);
                let children: Vec<_> = node_ref.children().collect();
                for child in children.into_iter().rev() {
                    stack.push((child, Some(idx), depth + 1));
                }
            }
            ScraperNode::Text(text) => {
                if let Some(parent) = parent_idx {
                    dom.push_text(parent, text)?;
                }
            }
            ScraperNode::Document | ScraperNode::Fragment => {
                let children: Vec<_> = node_ref.children().collect();
                for child in children.into_iter().rev() {
                    stack.push((child, parent_idx, depth));
                }
            }
            ScraperNode::Doctype(_)
            | ScraperNode::Comment(_)
            | ScraperNode::ProcessingInstruction(_) => {}
        }
    }

    Ok(dom)
}

fn normalize_html5_attr_name(ns: &str, prefix: Option<&str>, local: &str) -> String {
    if ns == NS_XLINK {
        return format!("xlink:{}", local.to_ascii_lowercase());
    }
    if ns == NS_EPUB {
        return format!("epub:{}", local.to_ascii_lowercase());
    }
    if ns == NS_XML {
        return format!("xml:{}", local.to_ascii_lowercase());
    }
    if let Some(prefix) = prefix.filter(|p| !p.is_empty()) {
        return format!("{}:{}", prefix.to_ascii_lowercase(), local);
    }
    local.to_owned()
}

fn ensure_body(dom: &mut Dom) {
    if dom.nodes.is_empty() {
        let html = dom.push_element(None, "html".to_owned(), BTreeMap::new());
        let body = dom.push_element(Some(html), "body".to_owned(), BTreeMap::new());
        dom.body = body;
        return;
    }

    // Prefer a direct <body> child of <html>, else any <body> element.
    let direct_body = dom.nodes[0]
        .children
        .iter()
        .copied()
        .find(|&idx| dom.nodes[idx].tag() == "body");
    if let Some(body) = direct_body {
        dom.body = body;
        return;
    }
    if let Some(body) = dom.nodes.iter().position(|node| node.tag() == "body") {
        dom.body = body;
        return;
    }
    if dom.nodes.len() < MAX_DOM_NODES {
        let body = dom.push_element(Some(0), "body".to_owned(), BTreeMap::new());
        dom.body = body;
    } else {
        dom.body = 0;
    }
}

/// Assign deterministic DocFragment-relative XPointer paths iteratively.
///
/// `dom.body` is assigned `"/body"`. Inside any parent element:
/// - A child element whose tag is unique among direct siblings gets `"{parent}/{tag}"`.
/// - Multiple direct siblings with the same tag get 1-based `"{parent}/{tag}[1]"`, etc.
/// - A sole direct text child gets `"{parent}/text()"`, and multiple get `"{parent}/text()[1]"`.
fn assign_paths(dom: &mut Dom) {
    if dom.nodes.is_empty() {
        return;
    }

    // Collect top-level roots (nodes with parent == None).
    let roots: Vec<usize> = dom
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(idx, node)| node.parent.is_none().then_some(idx))
        .collect();

    let mut stack = Vec::new();
    for root in roots {
        if root == dom.body {
            dom.nodes[root].path = "/body".to_owned();
        } else {
            let tag = dom.nodes[root].tag().to_owned();
            dom.nodes[root].path = format!("/{tag}");
        }
        stack.push(root);
    }

    while let Some(parent_idx) = stack.pop() {
        let parent_path = dom.nodes[parent_idx].path.clone();
        let children = dom.nodes[parent_idx].children.clone();
        if children.is_empty() {
            continue;
        }

        let mut tag_totals: BTreeMap<String, usize> = BTreeMap::new();
        let mut text_total = 0usize;
        for &child in &children {
            match &dom.nodes[child].kind {
                Kind::Element { tag, .. } => {
                    *tag_totals.entry(tag.clone()).or_insert(0) += 1;
                }
                Kind::Text(_) => {
                    text_total += 1;
                }
            }
        }

        let mut tag_seen: BTreeMap<String, usize> = BTreeMap::new();
        let mut text_seen = 0usize;
        let is_html_root = parent_idx == 0 && dom.nodes[parent_idx].tag() == "html";

        for &child in &children {
            match &dom.nodes[child].kind {
                Kind::Element { tag, .. } => {
                    let path = if child == dom.body {
                        "/body".to_owned()
                    } else if is_html_root && tag == "head" && tag_totals.get("head") == Some(&1) {
                        "/head".to_owned()
                    } else {
                        let count = tag_seen.entry(tag.clone()).or_insert(0);
                        *count += 1;
                        let total = tag_totals.get(tag).copied().unwrap_or(1);
                        if total == 1 {
                            format!("{parent_path}/{tag}")
                        } else {
                            format!("{parent_path}/{tag}[{count}]")
                        }
                    };
                    dom.nodes[child].path = path;
                    stack.push(child);
                }
                Kind::Text(_) => {
                    text_seen += 1;
                    let path = if text_total == 1 {
                        format!("{parent_path}/text()")
                    } else {
                        format!("{parent_path}/text()[{text_seen}]")
                    };
                    dom.nodes[child].path = path;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_paths_follow_xpointer_sibling_rules() {
        let html = r#"<!DOCTYPE html>
<html>
  <head><style>p { color: #111; }</style></head>
  <body>
    <h1>Title</h1>
    <p>Hello <span>world</span>!</p>
    <p>Second</p>
  </body>
</html>"#;
        let dom = Dom::html(html).unwrap();
        assert_eq!(dom.nodes[dom.body].path, "/body");

        let paths: Vec<(&str, &str)> = dom
            .nodes
            .iter()
            .map(|n| (n.tag(), n.path.as_str()))
            .collect();
        assert!(paths.contains(&("head", "/head")));
        assert!(paths.contains(&("style", "/head/style")));
        assert!(paths.contains(&("h1", "/body/h1")));
        assert!(paths.contains(&("", "/body/h1/text()")));
        assert!(paths.contains(&("p", "/body/p[1]")));
        assert!(paths.contains(&("", "/body/p[1]/text()[1]")));
        assert!(paths.contains(&("span", "/body/p[1]/span")));
        assert!(paths.contains(&("", "/body/p[1]/span/text()")));
        assert!(paths.contains(&("", "/body/p[1]/text()[2]")));
        assert!(paths.contains(&("p", "/body/p[2]")));
        assert!(paths.contains(&("", "/body/p[2]/text()")));
    }

    #[test]
    fn xhtml_preserves_self_closing_and_svg_xlink_and_epub_attrs() {
        let xhtml = r##"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml"
      xmlns:epub="http://www.idpf.org/2007/ops"
      xmlns:xlink="http://www.w3.org/1999/xlink">
  <head><link rel="stylesheet" href="../Styles/main.css"/></head>
  <body>
    <a id="anchor1"/>
    <p><a epub:type="noteref" href="#n1">1</a></p>
    <svg viewBox="0 0 800 1200" preserveAspectRatio="xMidYMid meet">
      <image width="800" height="1200" xlink:href="../Images/cover.jpg"/>
    </svg>
  </body>
</html>"##;
        let dom = Dom::html(xhtml).unwrap();
        assert_eq!(dom.nodes[dom.body].path, "/body");

        // Self-closing <a id="anchor1"/> must NOT swallow following <p>.
        let anchor = dom
            .nodes
            .iter()
            .find(|n| n.attr("id") == Some("anchor1"))
            .expect("anchor1 present");
        assert!(anchor.children.is_empty());

        let noteref = dom
            .nodes
            .iter()
            .find(|n| n.attr("epub:type") == Some("noteref"))
            .expect("epub:type preserved");
        assert_eq!(noteref.attr("href"), Some("#n1"));

        let svg = dom
            .nodes
            .iter()
            .find(|n| n.tag() == "svg")
            .expect("svg present");
        assert_eq!(svg.attr("viewBox"), Some("0 0 800 1200"));
        assert_eq!(svg.attr("viewbox"), Some("0 0 800 1200"));
        assert_eq!(svg.attr("preserveAspectRatio"), Some("xMidYMid meet"));

        let image = dom
            .nodes
            .iter()
            .find(|n| n.tag() == "image")
            .expect("image present");
        assert_eq!(image.attr("xlink:href"), Some("../Images/cover.jpg"));
        assert_eq!(image.attr("width"), Some("800"));
    }

    #[test]
    fn html5_fallback_preserves_svg_xlink_and_entities() {
        let html = r#"<!DOCTYPE html>
<html><body>
  <p>A&nbsp;B&mdash;C</p>
  <svg viewBox="0 0 100 200"><image xlink:href="pic.png" width="100" height="200"/></svg>
</body></html>"#;
        let dom = Dom::html(html).unwrap();
        let p_idx = dom
            .nodes
            .iter()
            .position(|n| n.tag() == "p")
            .expect("p present");
        assert_eq!(dom.collect_text(p_idx, 1024), "A\u{a0}B\u{2014}C");

        let svg = dom
            .nodes
            .iter()
            .find(|n| n.tag() == "svg")
            .expect("svg present");
        assert_eq!(svg.attr("viewBox"), Some("0 0 100 200"));

        let image = dom
            .nodes
            .iter()
            .find(|n| n.tag() == "image")
            .expect("image present");
        assert_eq!(image.attr("xlink:href"), Some("pic.png"));
    }

    #[test]
    fn text_dom_splits_paragraphs_and_assigns_stable_paths() {
        let single = Dom::text("Only one line").unwrap();
        assert_eq!(single.nodes[single.body].path, "/body");
        let p = single.nodes[single.body].children[0];
        assert_eq!(single.nodes[p].path, "/body/p");
        let t = single.nodes[p].children[0];
        assert_eq!(single.nodes[t].path, "/body/p/text()");

        let multi = Dom::text("First\r\n\r\nSecond\nThird\n").unwrap();
        let children = &multi.nodes[multi.body].children;
        assert_eq!(children.len(), 3);
        assert_eq!(multi.nodes[children[0]].path, "/body/p[1]");
        assert_eq!(multi.nodes[children[1]].path, "/body/p[2]");
        assert_eq!(multi.nodes[children[2]].path, "/body/p[3]");
    }

    #[test]
    fn deeply_nested_html_is_bounded_without_stack_overflow() {
        let mut html = String::from("<html><body>");
        for _ in 0..400 {
            html.push_str("<div>");
        }
        html.push_str("deep");
        for _ in 0..400 {
            html.push_str("</div>");
        }
        html.push_str("</body></html>");

        assert!(
            matches!(Dom::html(&html), Err(Error::Open(message)) if message.contains("嵌套层数"))
        );
    }
}
