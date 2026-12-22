use rustkit_dom::{Document, Node, NodeType, ShadowRootMode};
use std::collections::HashMap;
use std::rc::Rc;

pub(super) fn is_html_element(node: &Node) -> bool {
    matches!(&node.node_type, NodeType::Element { namespace, .. }
        if namespace.is_empty() || namespace == "http://www.w3.org/1999/xhtml")
}

/// Is `node` an HTML element that is not in foreign content by its ancestors.
pub(super) fn is_in_html_content(node: &Node) -> bool {
    if !is_html_element(node) {
        return false;
    }
    let mut up = node.parent();
    while let Some(ancestor) = up {
        match ancestor.tag_name().map(str::to_ascii_lowercase).as_deref() {
            Some("foreignobject") => return true,
            Some("svg") | Some("math") => return false,
            _ => {}
        }
        up = ancestor.parent();
    }
    true
}

/// Is `node` a descendant of `scope` (not `scope` itself)?
pub(super) fn is_descendant(node: &Rc<Node>, scope: &Rc<Node>) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.id == scope.id {
            return true;
        }
        current = parent.parent();
    }
    false
}

/// HTML void elements: serialized with no end tag and no children.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

/// Elements whose Text children serialize unescaped, wherever they are.
/// `noscript` is one more only where scripting is on for the node
/// (`noscript_is_raw`).
const RAW_TEXT_ELEMENTS: &[&str] = &["style", "script", "xmp", "iframe", "noembed", "noframes", "plaintext"];

/// Whether a `<noscript>` under `node` writes its text children as they
/// are (HTML §13.3: when scripting is enabled for the node). That is when
/// the node's document is the page's own and the page runs script, in the
/// tree or not (HTML2, Chrome for Testing 148). Its text is escaped like
/// any other when its document is one `DOMParser` or `createHTMLDocument`
/// made, or a template's contents, and when no path has given the node a
/// document (`Node::owner_document_id`, which follows the node through
/// creation, insertion, adoption, import, cloning and data writes).
pub(super) fn noscript_is_raw(node: &Rc<Node>, page: Option<&Rc<Document>>) -> bool {
    let Some(page) = page.filter(|d| d.scripting()) else {
        return false;
    };
    // Only a node positively of the page's own document: one of another
    // document, or one no path has given a document, is escaped.
    node.owner_document_id() == page.root().id.raw()
}

/// The shadow roots `getHTML()` writes, as declarative ones.
pub(super) struct ShadowRoots {
    /// Every serializable one.
    pub serializable: bool,
    /// These, by node id.
    pub listed: Vec<usize>,
}

/// `node`'s shadow root as a `<template shadowrootmode>`, if `shadows` asks
/// for it (HTML §13.3, with its order of the attributes).
fn write_shadow_root(
    node: &Rc<Node>,
    out: &mut String,
    templates: &HashMap<usize, Rc<Node>>,
    raw_noscript: bool,
    shadows: &ShadowRoots,
) {
    let Some(root) = node.shadow_root() else { return };
    let Some(init) = root.shadow_root_init() else { return };
    if !(shadows.serializable && init.serializable || shadows.listed.contains(&root.id.raw())) {
        return;
    }
    out.push_str(match init.mode {
        ShadowRootMode::Open => "<template shadowrootmode=\"open\"",
        ShadowRootMode::Closed => "<template shadowrootmode=\"closed\"",
    });
    for (on, name) in [
        (init.delegates_focus, "shadowrootdelegatesfocus"),
        (init.serializable, "shadowrootserializable"),
        (init.clonable, "shadowrootclonable"),
    ] {
        if on {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"\"");
        }
    }
    out.push('>');
    serialize_children(&root, out, templates, raw_noscript, Some(shadows));
    out.push_str("</template>");
}

/// HTML §13.3 "serializing HTML fragments" for one node (`outerHTML`).
/// Attributes come out in the element's own order (the order they were
/// written or set in), as Chrome writes them.
///
/// `raw_noscript`: `noscript_is_raw` for this tree.
/// `shadows`: the shadow roots to write.
pub(super) fn serialize_node(
    node: &Rc<Node>,
    out: &mut String,
    templates: &HashMap<usize, Rc<Node>>,
    raw_noscript: bool,
    shadows: Option<&ShadowRoots>,
) {
    match &node.node_type {
        NodeType::Element {
            tag_name,
            attributes,
            ..
        } => {
            out.push('<');
            out.push_str(tag_name);
            for (name, value) in attributes.iter() {
                out.push(' ');
                out.push_str(name);
                out.push_str("=\"");
                escape_into(value, true, out);
                out.push('"');
            }
            out.push('>');
            if !VOID_ELEMENTS.contains(&tag_name.as_str()) {
                serialize_children(node, out, templates, raw_noscript, shadows);
                out.push_str("</");
                out.push_str(tag_name);
                out.push('>');
            }
        }
        NodeType::Text(data) => {
            let raw = node
                .parent()
                // HTML elements only: an SVG or MathML `style`, `script`
                // or `noscript` writes its text escaped (Chrome for Testing 148).
                .filter(|p| is_html_element(p))
                .and_then(|p| p.tag_name().map(|t| RAW_TEXT_ELEMENTS.contains(&t) || (raw_noscript && t == "noscript")))
                .unwrap_or(false);
            if raw {
                out.push_str(data);
            } else {
                escape_into(data, false, out);
            }
        }
        NodeType::Comment(data) => {
            out.push_str("<!--");
            out.push_str(data);
            out.push_str("-->");
        }
        NodeType::ProcessingInstruction { target, data } => {
            out.push_str("<?");
            out.push_str(target);
            out.push(' ');
            out.push_str(data);
            out.push('>');
        }
        NodeType::DocumentType { name, .. } => {
            out.push_str("<!DOCTYPE ");
            out.push_str(name);
            out.push('>');
        }
        NodeType::Document | NodeType::DocumentFragment => serialize_children(node, out, templates, raw_noscript, shadows),
    }
}

/// The children of `node`, serialized (`innerHTML`); a template's are
/// its content's children.
pub(super) fn serialize_children(
    node: &Rc<Node>,
    out: &mut String,
    templates: &HashMap<usize, Rc<Node>>,
    raw_noscript: bool,
    shadows: Option<&ShadowRoots>,
) {
    if let Some(shadows) = shadows {
        write_shadow_root(node, out, templates, raw_noscript, shadows);
    }
    // A template's contents are in an inert document: scripting is off.
    let (source, raw_noscript) = match templates.get(&node.id.raw()) {
        Some(contents) => (contents, false),
        None => (node, raw_noscript),
    };
    for child in source.children() {
        serialize_node(&child, out, templates, raw_noscript, shadows);
    }
}

/// HTML §13.3 "escaping a string": `&`, NBSP, `<` and `>` always, and `"`
/// in attribute mode. (`<`/`>` in attribute values too, as Chrome 138+ does.)
pub(super) fn escape_into(s: &str, attribute: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}
