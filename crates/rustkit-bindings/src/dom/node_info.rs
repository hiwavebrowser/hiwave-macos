use super::serialize::{is_html_element, noscript_is_raw, serialize_children, serialize_node};
use super::DomHost;
use rustkit_dom::{Document, Node, NodeId, NodeType};
use rustkit_js::JsValue;
use std::collections::HashMap;
use std::rc::Rc;

/// DOM-NODE-TABLE: what a wrapper's native handle owns: a pin on its node in the document (by
/// id, so it follows `replace_node_data`'s swap), released when the wrapper is collected.
pub(super) struct NodeHandle(pub(super) std::rc::Weak<Document>, pub(super) rustkit_dom::NodeId);

impl Drop for NodeHandle {
    fn drop(&mut self) {
        if let Some(document) = self.0.upgrade() {
            document.unpin(self.1);
        }
    }
}

pub(super) fn node_id(node: Option<Rc<Node>>) -> JsValue {
    node.map_or(JsValue::Null, |n| JsValue::Number(n.id.raw() as f64))
}

pub(super) fn id_list(nodes: impl IntoIterator<Item = Rc<Node>>) -> JsValue {
    let ids: Vec<String> = nodes.into_iter().map(|n| n.id.raw().to_string()).collect();
    JsValue::String(ids.join(" "))
}

/// A UTF-16 offset in a text node's data as the two character counts the
/// layout numbers a run by: the characters before it, and those characters
/// after white-space collapsing (each run of white space as one).
pub(super) fn text_offsets(data: &str, offset: usize) -> (usize, usize) {
    let (mut units, mut chars, mut collapsed, mut in_space) = (0, 0, 0, false);
    for c in data.chars() {
        if units >= offset {
            break;
        }
        units += c.len_utf16();
        chars += 1;
        let space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}');
        if !(space && in_space) {
            collapsed += 1;
        }
        in_space = space;
    }
    (chars, collapsed)
}

pub(super) fn number_arg(args: &[JsValue], index: usize) -> Option<f32> {
    match args.get(index) {
        Some(JsValue::Number(n)) if n.is_finite() => Some(*n as f32),
        _ => None,
    }
}

/// The deepest element whose published box contains the document point
/// `viewport + scroll`. A later node wins a tie.
pub(super) fn box_hit(host: &DomHost, x: f32, y: f32) -> Option<usize> {
    let document = host.document.as_ref()?;
    let px = x + host.scroll.0;
    let py = y + host.scroll.1;
    let mut best: Option<(usize, usize)> = None;
    for (&id, g) in &host.geometry {
        if g.width <= 0.0 || g.height <= 0.0 {
            continue;
        }
        if px < g.x || py < g.y || px >= g.x + g.width || py >= g.y + g.height {
            continue;
        }
        let mut depth = 0usize;
        let mut node = document.get_node(NodeId::new(id));
        while let Some(n) = node {
            depth += 1;
            node = n.parent();
        }
        let replace = match best {
            None => true,
            Some((d, _)) if depth > d => true,
            Some((d, prev)) if depth == d && id > prev => true,
            _ => false,
        };
        if replace {
            best = Some((depth, id));
        }
    }
    best.map(|(_, id)| id)
}

pub(super) fn string_arg(args: &[JsValue], index: usize) -> Option<&str> {
    match args.get(index) {
        Some(JsValue::String(s)) => Some(s),
        _ => None,
    }
}

/// `info(gen, id, field)`: one read of one node.
pub(super) fn node_info(
    node: &Rc<Node>,
    field: &str,
    templates: &HashMap<usize, Rc<Node>>,
    page: Option<&Rc<Document>>,
) -> JsValue {
    match field {
        "type" => JsValue::Number(match node.node_type {
            NodeType::Element { .. } => 1.0,
            NodeType::Text(_) => 3.0,
            NodeType::ProcessingInstruction { .. } => 7.0,
            NodeType::Comment(_) => 8.0,
            NodeType::Document => 9.0,
            NodeType::DocumentType { .. } => 10.0,
            NodeType::DocumentFragment => 11.0,
        }),
        "name" => JsValue::String(match &node.node_type {
            NodeType::Element { tag_name, .. } if is_html_element(node) => {
                tag_name.to_ascii_uppercase()
            }
            NodeType::Element { tag_name, .. } => tag_name.clone(),
            NodeType::Text(_) => "#text".to_string(),
            NodeType::Comment(_) => "#comment".to_string(),
            NodeType::Document => "#document".to_string(),
            NodeType::DocumentType { name, .. } => name.clone(),
            NodeType::ProcessingInstruction { target, .. } => target.clone(),
            NodeType::DocumentFragment => "#document-fragment".to_string(),
        }),
        "local" => match &node.node_type {
            NodeType::Element { tag_name, .. } => JsValue::String(tag_name.clone()),
            _ => JsValue::Null,
        },
        // DOM §4.4 textContent: null for documents and doctypes, the data
        // of character data, and the concatenated Text descendants of an
        // element (comments excluded).
        "text" => match &node.node_type {
            NodeType::Document | NodeType::DocumentType { .. } => JsValue::Null,
            NodeType::Text(data) | NodeType::Comment(data) => JsValue::String(data.clone()),
            NodeType::ProcessingInstruction { data, .. } => JsValue::String(data.clone()),
            NodeType::Element { .. } | NodeType::DocumentFragment => {
                JsValue::String(node.text_content())
            }
        },
        "parent" => node_id(node.parent()),
        "root" => {
            let mut root = node.clone();
            while let Some(up) = root.parent() {
                root = up;
            }
            node_id(Some(root))
        }
        // web_cssom.js: the lifetime of a <style>'s sheet (new children or
        // a move make a new one); a sheet's `disabled` belongs to one.
        "sheetGen" if page.is_some_and(|d| d.sheet_waits_for_parser(node.id) || d.link_sheet_needs_refresh(node)) => {
            JsValue::Null
        }
        "sheetGen" => JsValue::Number(node.sheet_generation() as f64),
        // web_net_bridge.js: the document's <meta name=referrer> policy, set when a valid one was
        // connected or changed and never reverted (META-REFERRER-STICKY); '' when none was set.
        "metaReferrer" => JsValue::String(node.meta_referrer_policy().unwrap_or("").to_string()),
        // web_forms.js: the generation of what can move a form control
        // (`rustkit_dom::form_generation`), for `form.elements`' cached walk.
        "formGen" => JsValue::Number(rustkit_dom::form_generation() as f64),
        // web_forms.js: whether any element in the node's tree has a `form` attribute
        // (a control naming its form by id), so `form.elements` walks the document only
        // then. A native walk: the page's selector matcher is not needed for it.
        "anyFormAttr" => {
            let mut root = node.clone();
            while let Some(parent) = root.parent() {
                root = parent;
            }
            let mut stack = vec![root];
            let mut any = false;
            while let Some(n) = stack.pop() {
                if n.get_attribute("form").is_some() {
                    any = true;
                    break;
                }
                stack.extend(n.children());
            }
            JsValue::Boolean(any)
        }
        // web_cssom.js: a `<link>`'s loaded sheet (LINK-STYLESHEET-CSSRULES):
        // its number, 0 for none, then its text, null when the sheet is
        // another origin's.
        "linkSheet" => JsValue::Number(page.and_then(|d| d.link_sheet(node)).map_or(0.0, |(serial, _)| serial as f64)),
        "linkSheetText" => match page.and_then(|d| d.link_sheet(node)) {
            Some((_, Some(text))) => JsValue::String(text.to_string()),
            _ => JsValue::Null,
        },
        "first" => node_id(node.first_child()),
        "last" => node_id(node.last_child()),
        "next" => node_id(node.next_sibling()),
        "prev" => node_id(node.previous_sibling()),
        "firstEl" => node_id(node.borrow_children().iter().find(|c| c.is_element()).cloned()),
        "lastEl" => node_id(node.borrow_children().iter().rev().find(|c| c.is_element()).cloned()),
        "childElCount" => JsValue::Number(
            node.borrow_children().iter().filter(|c| c.is_element()).count() as f64,
        ),
        "nextEl" => {
            let mut cur = node.next_sibling();
            while let Some(n) = cur {
                if n.is_element() {
                    return node_id(Some(n));
                }
                cur = n.next_sibling();
            }
            JsValue::Null
        }
        "prevEl" => {
            let mut cur = node.previous_sibling();
            while let Some(n) = cur {
                if n.is_element() {
                    return node_id(Some(n));
                }
                cur = n.previous_sibling();
            }
            JsValue::Null
        }
        "connected" => {
            let mut top = node.clone();
            while let Some(up) = top.parent().or_else(|| top.shadow_host()) {
                top = up;
            }
            JsValue::Boolean(matches!(top.node_type, NodeType::Document))
        }
        "children" => id_list(node.children()),
        // Space-separated (a name never holds whitespace), in the element's
        // own order.
        "attrNames" => match &node.node_type {
            NodeType::Element { attributes, .. } => {
                let names: Vec<&str> = attributes.keys().map(String::as_str).collect();
                JsValue::String(names.join(" "))
            }
            _ => JsValue::Null,
        },
        "innerHTML" => {
            let mut out = String::new();
            serialize_children(node, &mut out, templates, noscript_is_raw(node, page));
            JsValue::String(out)
        }
        "outerHTML" => {
            let mut out = String::new();
            serialize_node(node, &mut out, templates, noscript_is_raw(node, page));
            JsValue::String(out)
        }
        "content" => node_id(templates.get(&node.id.raw()).cloned()),
        // A doctype's own ids.
        "publicId" | "systemId" => match &node.node_type {
            NodeType::DocumentType { public_id, .. } if field == "publicId" => JsValue::String(public_id.clone()),
            NodeType::DocumentType { system_id, .. } => JsValue::String(system_id.clone()),
            _ => JsValue::Undefined,
        },
        // The NodeId of the node's Document node, 0 for the page's (HTML2).
        "owner" => JsValue::Number(node.owner_document_id() as f64),
        _ => JsValue::Undefined,
    }
}

/// Encode node type, off-tree flag, namespace kind, and tag name in a single value for `wrap(id)`:
/// - Elements return a compact string `<code_digit><tag_name>` where bit 0 is off-tree and bits 1..
///   encode namespace (0 = HTML/empty, 1 = SVG, 2 = other), avoiding 2 extra host calls (`ns` + `local`).
/// - Non-elements return `nodeType` (plus 256 when off the page's tree).
pub(super) fn node_wrap(node: &Rc<Node>, document: Option<&Rc<Document>>) -> JsValue {
    node.set_wrapped();
    let mut top = node.clone();
    while let Some(up) = top.parent().or_else(|| top.shadow_host()) {
        top = up;
    }
    let in_page = document.is_some_and(|d| Rc::ptr_eq(d.root(), &top));
    match &node.node_type {
        NodeType::Element { tag_name, namespace, .. } => {
            let ns_code = if namespace.is_empty() || namespace == "http://www.w3.org/1999/xhtml" {
                0u8
            } else if namespace == "http://www.w3.org/2000/svg" {
                2u8
            } else {
                4u8
            };
            let prefix = (b'0' + ns_code + u8::from(!in_page)) as char;
            let mut out = String::with_capacity(1 + tag_name.len());
            out.push(prefix);
            out.push_str(tag_name);
            JsValue::String(out)
        }
        _ => {
            let t = match node.node_type {
                NodeType::Element { .. } => 1.0,
                NodeType::Text(_) => 3.0,
                NodeType::ProcessingInstruction { .. } => 7.0,
                NodeType::Comment(_) => 8.0,
                NodeType::Document => 9.0,
                NodeType::DocumentType { .. } => 10.0,
                NodeType::DocumentFragment => 11.0,
            };
            JsValue::Number(if in_page { t } else { t + 256.0 })
        }
    }
}

/// DOM §6.2 `TreeWalker.prototype.nextNode()` when `filter === null`: walks in document order
/// within `root` starting after `cur`, returning the first node whose `NodeType` bit is set in
/// `what_to_show`, without wrapping skipped nodes in JS.
pub(super) fn tw_next(root: &Rc<Node>, cur: &Rc<Node>, what_to_show: u32) -> Option<Rc<Node>> {
    if what_to_show == 0 {
        return None;
    }
    let accepts = |n: &Node| -> bool {
        let bit: u32 = match n.node_type {
            NodeType::Element { .. } => 1 << 0,
            NodeType::Text(_) => 1 << 2,
            NodeType::ProcessingInstruction { .. } => 1 << 6,
            NodeType::Comment(_) => 1 << 7,
            NodeType::Document => 1 << 8,
            NodeType::DocumentType { .. } => 1 << 9,
            NodeType::DocumentFragment => 1 << 10,
        };
        (what_to_show & bit) != 0
    };
    let mut node = cur.clone();
    loop {
        while let Some(child) = node.first_child() {
            node = child;
            if accepts(&node) {
                return Some(node);
            }
        }
        let mut temp = Some(node);
        let next = loop {
            let Some(t) = temp else { return None };
            if t.id == root.id {
                return None;
            }
            if let Some(sibling) = t.next_sibling() {
                break sibling;
            }
            temp = t.parent();
        };
        node = next;
        if accepts(&node) {
            return Some(node);
        }
    }
}
