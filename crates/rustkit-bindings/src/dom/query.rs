use rustkit_dom::{Document, Node, NodeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The elements under `node` a query asks the matcher about, in document
/// order, into `out`: all of them while `inside`, else only those under an
/// element whose id is `anchor`. With `first`, stops at the first match and
/// answers true.
pub(super) fn query_walk(
    node: &Rc<Node>,
    anchor: Option<&str>,
    inside: bool,
    first: bool,
    test: &dyn Fn(&Rc<Node>) -> bool,
    out: &mut Vec<Rc<Node>>,
) -> bool {
    for child in node.borrow_children().iter() {
        let element = child.is_element();
        if element && inside && test(child) {
            out.push(child.clone());
            if first {
                return true;
            }
        }
        let child_inside = inside || (element && anchor.is_some_and(|id| has_id_like(child, id)));
        if query_walk(child, anchor, child_inside, first, test, out) {
            return true;
        }
    }
    false
}

/// A bare `#id` selector with no combinators, escapes, classes, attributes, or pseudo-classes.
pub(super) fn exact_id_selector(selector: &str) -> Option<&str> {
    let rest = css_trim(selector).strip_prefix('#')?;
    is_simple_ident(rest).then_some(rest)
}

/// Without CSS's white space around it. U+000B and a no-break space are none: a selector with one is wrong, or another name.
fn css_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\u{c}'])
}

#[inline]
fn is_simple_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes[1..].iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Fast-path parsed simple selector (`tag`, `.class`, `tag.class`, `#id`, `[attr]`, `[attr=val]`,
/// `tag[attr]`, `tag[attr=val]`) for non-quirks documents.
pub(super) enum SimpleSelector<'a> {
    Tag(&'a str),
    Class(&'a str),
    TagClass(&'a str, &'a str),
    Id(&'a str),
    HasAttr(&'a str),
    AttrEq(&'a str, &'a str),
    TagHasAttr(&'a str, &'a str),
    TagAttrEq(&'a str, &'a str, &'a str),
}

#[inline]
fn is_simple_lower_attr(s: &str) -> bool {
    is_simple_ident(s) && !s.bytes().any(|b| b.is_ascii_uppercase())
}

fn parse_simple_attr_bracket(bracketed: &str) -> Option<(&str, Option<&str>)> {
    let inner = css_trim(bracketed.strip_prefix('[')?.strip_suffix(']')?);
    if let Some((attr, raw_val)) = inner.split_once('=') {
        let attr = css_trim(attr);
        if !is_simple_lower_attr(attr) {
            return None;
        }
        let raw_val = css_trim(raw_val);
        let val = if let Some(v) = raw_val.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            if v.contains(['"', '\\', ']']) {
                return None;
            }
            v
        } else if let Some(v) = raw_val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            if v.contains(['\'', '\\', ']']) {
                return None;
            }
            v
        } else if is_simple_ident(raw_val) {
            raw_val
        } else {
            return None;
        };
        return Some((attr, Some(val)));
    }
    is_simple_lower_attr(inner).then_some((inner, None))
}

pub(super) fn parse_simple_selector(selector: &str) -> Option<SimpleSelector<'_>> {
    let s = css_trim(selector);
    if let Some(id) = s.strip_prefix('#') {
        return is_simple_ident(id).then_some(SimpleSelector::Id(id));
    }
    if let Some(cls) = s.strip_prefix('.') {
        return is_simple_ident(cls).then_some(SimpleSelector::Class(cls));
    }
    if s.starts_with('[') && s.ends_with(']') {
        let (attr, val) = parse_simple_attr_bracket(s)?;
        return Some(match val {
            Some(v) => SimpleSelector::AttrEq(attr, v),
            None => SimpleSelector::HasAttr(attr),
        });
    }
    if let Some((tag, rest)) = s.split_once('[') {
        if !tag.is_empty() && is_simple_ident(tag) && rest.ends_with(']') {
            let (attr, val) = parse_simple_attr_bracket(&s[tag.len()..])?;
            return Some(match val {
                Some(v) => SimpleSelector::TagAttrEq(tag, attr, v),
                None => SimpleSelector::TagHasAttr(tag, attr),
            });
        }
    }
    if let Some((tag, cls)) = s.split_once('.') {
        return (is_simple_ident(tag) && is_simple_ident(cls)).then_some(SimpleSelector::TagClass(tag, cls));
    }
    is_simple_ident(s).then_some(SimpleSelector::Tag(s))
}

#[inline]
fn has_class_exact(node: &Node, wanted: &str) -> bool {
    node.get_attribute("class").is_some_and(|classes| {
        classes.split(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')).any(|tok| tok == wanted)
    })
}

#[inline]
fn has_value(node: &Node, name: &str, wanted: &str) -> bool {
    node.get_attribute(name)
        .is_some_and(|v| v == wanted || (v.eq_ignore_ascii_case(wanted) && rustkit_dom::value_ignores_case(name)))
}

#[inline]
fn matches_tag(node: &Node, wanted: &str) -> bool {
    match &node.node_type {
        rustkit_dom::NodeType::Element { tag_name, namespace, .. } => {
            if namespace.is_empty() || namespace == "http://www.w3.org/1999/xhtml" {
                tag_name.eq_ignore_ascii_case(wanted)
            } else {
                tag_name == wanted
            }
        }
        _ => false,
    }
}

fn query_simple_walk(
    scope: &Rc<Node>,
    simple: &SimpleSelector<'_>,
    first: bool,
    out: &mut Vec<Rc<Node>>,
) -> bool {
    for child in scope.borrow_children().iter() {
        if child.is_element() {
            let hit = match simple {
                SimpleSelector::Tag(t) => matches_tag(child, t),
                SimpleSelector::Class(c) => has_class_exact(child, c),
                SimpleSelector::TagClass(t, c) => matches_tag(child, t) && has_class_exact(child, c),
                SimpleSelector::Id(id) => child.get_attribute("id") == Some(*id),
                SimpleSelector::HasAttr(a) => child.get_attribute(a).is_some(),
                SimpleSelector::AttrEq(a, v) => has_value(child, a, v),
                SimpleSelector::TagHasAttr(t, a) => matches_tag(child, t) && child.get_attribute(a).is_some(),
                SimpleSelector::TagAttrEq(t, a, v) => matches_tag(child, t) && has_value(child, a, v),
            };
            if hit {
                out.push(child.clone());
                if first {
                    return true;
                }
            }
        }
        if query_simple_walk(child, simple, first, out) {
            return true;
        }
    }
    false
}

/// Fast-path `querySelector` / `querySelectorAll` for bare ASCII `tag`, `.class`, `tag.class`,
/// and `#id` selectors in non-quirks documents. Returns `None` if the selector requires full CSS
/// matching.
pub(super) fn try_simple_selector_collect(
    document: &Document,
    scope: &Rc<Node>,
    selector: &str,
    first: bool,
) -> Option<Vec<Rc<Node>>> {
    if document.quirks_mode() == rustkit_dom::QuirksMode::Quirks {
        return None;
    }
    let simple = parse_simple_selector(selector)?;
    if first {
        if let SimpleSelector::Id(id) = simple {
            if let Some(hit) = document.get_element_by_id(id) {
                if hit.get_attribute("id") == Some(id) && super::serialize::is_descendant(&hit, scope) {
                    return Some(vec![hit]);
                }
            }
        }
    }
    let mut found = Vec::new();
    query_simple_walk(scope, &simple, first, &mut found);
    Some(found)
}

/// Walk only `scope`'s descendants (without cloning per-node child `Vec`s) for `getElementsByTagName`
/// or `getElementsByClassName`.
pub(super) fn collect_by_tag_or_class(scope: &Rc<Node>, is_tag: bool, arg: &str) -> Vec<Rc<Node>> {
    let mut under = Vec::new();
    let wanted: Vec<&str> = if is_tag { Vec::new() } else { arg.split_whitespace().collect() };
    if !is_tag && wanted.is_empty() {
        return under;
    }
    let mut stack: Vec<Rc<Node>> = scope.borrow_children().iter().rev().cloned().collect();
    while let Some(n) = stack.pop() {
        stack.extend(n.borrow_children().iter().rev().cloned());
        let hit = n.is_element()
            && if is_tag {
                arg == "*" || n.tag_name().is_some_and(|t| t.eq_ignore_ascii_case(arg))
            } else {
                n.get_attribute("class")
                    .is_some_and(|c| wanted.iter().all(|w| c.split_whitespace().any(|cls| cls == *w)))
            };
        if hit {
            under.push(n);
        }
    }
    under
}

/// The id a selector is anchored to: `#id` then a descendant or child
/// combinator (`#a p`, `#a > p .b`), so every match is under an element
/// with that id. None for anything else: a list, a sibling combinator after
/// the id, a compound with more than the id (`#a.b p`), an escape in it.
pub(super) fn query_id_anchor(selector: &str) -> Option<&str> {
    let s = css_trim(selector);
    if s.contains(',') {
        return None;
    }
    let rest = s.strip_prefix('#')?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(rest.len());
    let (id, after) = rest.split_at(end);
    if id.is_empty() || id.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let combinator = after.trim_start();
    if combinator.is_empty() || after.len() == combinator.len() && !combinator.starts_with('>') {
        return None;
    }
    (!combinator.starts_with(['+', '~', '|'])).then_some(id)
}

/// Does `node`'s id equal `id`, ignoring ASCII case? A superset of what
/// matches (quirks-mode documents compare ids that way): the matcher still
/// decides each element.
pub(super) fn has_id_like(node: &Rc<Node>, id: &str) -> bool {
    node.get_attribute("id").is_some_and(|v| v.eq_ignore_ascii_case(id))
}

/// Is `node` in `document`'s tree? Removed nodes stay in the Document's
/// node table (their wrappers keep working), so tables that predate the
/// removal, like the id index, need this check.
pub(super) fn is_connected(node: &Rc<Node>, document: &Document) -> bool {
    let root = document.root().id;
    let mut current = Some(node.clone());
    while let Some(n) = current {
        if n.id == root {
            return true;
        }
        current = n.parent();
    }
    false
}

/// The first element in tree order whose id is `id`.
pub(super) fn first_with_id(document: &Document, id: &str) -> Option<Rc<Node>> {
    let mut found = None;
    document.traverse(|n| {
        if found.is_none() && n.get_attribute("id") == Some(id) {
            found = Some(n.clone());
        }
    });
    found
}

/// A document's named-access index: each id, and each name on an embed/form/img/object, to its
/// element NodeIds in tree order; `true` where an iframe/frame carries the name (and no id says it).
/// Stored by `NodeId` (not `Weak<Node>`) so `replace_node_data` on non-id/name attributes (e.g.
/// `class`, `style`) keeps hitting the swapped `Node` without rebuilding the index.
type NamedIndex = HashMap<String, (Vec<NodeId>, bool)>;

thread_local! {
    /// How many times named access on the Window walked a whole document (WINDOW-NAMED-INDEX).
    static NAMED_WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The last index built: for which document root (held weakly so its address cannot be reused
    /// by a new document while cached), at which `named_generation()`.
    static NAMED_INDEX: RefCell<Option<(std::rc::Weak<Node>, u64, NamedIndex)>> = const { RefCell::new(None) };
}

/// Named access on the Window object (HTML §7.2.2.3): the elements whose id is `name`, or whose
/// name is `name` on an embed, form, img or object, in tree order, and whether an iframe/frame
/// carries the name. WINDOW-NAMED-INDEX: answered from an index of the whole document built in
/// one walk and kept until any named-access DOM state on this thread changes (`named_generation`),
/// so a page that reads missing globals (or the engine's own dispatch, before STRESS-SPEED's fix)
/// no longer walks the document per read. The answers are the walk's: same matches, same order.
pub(super) fn named_lookup(document: &Document, name: &str) -> (Vec<Rc<Node>>, bool) {
    let root = document.root();
    let gen = rustkit_dom::named_generation();
    NAMED_INDEX.with(|cell| {
        let mut slot = cell.borrow_mut();
        if !matches!(&*slot, Some((r, g, _)) if std::ptr::eq(r.as_ptr(), Rc::as_ptr(root)) && *g == gen) {
            NAMED_WALKS.with(|w| w.set(w.get() + 1));
            let mut index = NamedIndex::new();
            document.traverse(|n| {
                let Some(tag) = n.tag_name() else { return };
                let is = |names: &[&str]| names.iter().any(|k| tag.eq_ignore_ascii_case(k));
                let id = n.get_attribute("id").filter(|v| !v.is_empty());
                if let Some(id) = id {
                    index.entry(id.to_string()).or_default().0.push(n.id);
                }
                if let Some(nm) = n.get_attribute("name").filter(|v| !v.is_empty() && Some(*v) != id) {
                    if is(&["embed", "form", "img", "object"]) {
                        index.entry(nm.to_string()).or_default().0.push(n.id);
                    } else if is(&["iframe", "frame"]) {
                        index.entry(nm.to_string()).or_default().1 = true;
                    }
                }
            });
            *slot = Some((Rc::downgrade(root), gen, index));
        }
        match slot.as_ref().and_then(|(_, _, index)| index.get(name)) {
            Some((ids, frame)) => (ids.iter().filter_map(|&id| document.get_node(id)).collect(), *frame),
            None => (Vec::new(), false),
        }
    })
}

/// This thread's count of named-access document walks (a test's count).
#[cfg(test)]
pub(crate) fn named_walks() -> u64 {
    NAMED_WALKS.with(|w| w.get())
}
