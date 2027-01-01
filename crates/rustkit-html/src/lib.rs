//! # RustKit HTML
//!
//! HTML parser for the RustKit browser engine: the tokenizer (HTML §13.2.5)
//! and tree construction (§13.2.6) of the HTML Standard, as Chrome 148 has
//! them. The tree is built through a [`TreeSink`].
//!
//! ```ignore
//! let sink = parse("<p>Hello", MySink::new(), true);
//! let sink = parse_fragment("<td>x", MySink::new(), FragmentContext::new("tr"), true);
//! ```

pub mod entities;
pub mod foreign;
mod open_elements;
pub mod tokenizer;
pub mod tree_builder;
#[cfg(test)]
mod work_tests;

pub use foreign::Namespace;
pub use tree_builder::{FragmentContext, Parser, QuirksMode, Unread};

/// Makes the nodes the parser asks for and puts them in the tree.
///
/// A node given to `append` or `insert_before` is never in a tree already.
pub trait TreeSink {
    /// A handle on a node.
    type NodeId: Clone;

    /// The document node. In a fragment parse, the parent of the fragment's
    /// top-level nodes.
    fn document(&mut self) -> Self::NodeId;

    fn same_node(&self, a: &Self::NodeId, b: &Self::NodeId) -> bool;

    /// Append a doctype to the document. A missing identifier is empty.
    fn append_doctype(&mut self, name: String, public_id: String, system_id: String);

    /// The document's mode, once its first token is known.
    fn set_quirks_mode(&mut self, _mode: QuirksMode) {}

    /// A new element in no tree. Names are in the case `namespace` gives
    /// them; an attribute such as `xlink:href` keeps its whole name.
    fn create_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> Self::NodeId;

    fn create_comment(&mut self, data: String) -> Self::NodeId;

    fn create_processing_instruction(&mut self, target: String, data: String) -> Self::NodeId;

    fn append(&mut self, parent: &Self::NodeId, child: Self::NodeId);

    /// Put `child` before `sibling`, which has a parent.
    fn insert_before(&mut self, sibling: &Self::NodeId, child: Self::NodeId);

    /// Append text, joined to the text node that is `parent`'s last child if
    /// there is one.
    fn append_text(&mut self, parent: &Self::NodeId, text: String);

    /// Put text before `sibling`, joined to the text node just before it if
    /// there is one.
    fn insert_text_before(&mut self, sibling: &Self::NodeId, text: String);

    /// A token was read, with so many bytes of input behind it (`Parser::run`). What it makes comes next.
    fn at(&mut self, _left: usize) {}

    /// The token just read begins a text, which `append_text` or `insert_text_before` gives when it is whole.
    fn begin_text(&mut self) {}

    fn parent(&self, node: &Self::NodeId) -> Option<Self::NodeId>;

    /// Take `node` out of its tree, if it is in one.
    fn detach(&mut self, node: &Self::NodeId);

    /// Move `from`'s children to the end of `to`.
    fn reparent_children(&mut self, from: &Self::NodeId, to: &Self::NodeId);

    /// Add each of `attrs` that `target` does not have (a second `<html>` or
    /// `<body>` start tag, §13.2.6.4.7).
    fn add_attrs_if_missing(&mut self, target: &Self::NodeId, attrs: Vec<(String, String)>);
}

/// Parse a document. `scripting` is the scripting flag (HTML §13.2.4.5): on
/// for a document whose scripts run, where `<noscript>` holds raw text.
pub fn parse<S: TreeSink>(html: &str, sink: S, scripting: bool) -> S {
    tree_builder::TreeBuilder::new(sink, scripting).parse(html)
}

/// [`parse`] for the document of an iframe's `srcdoc`, which is in no-quirks mode whatever its doctype, or without one.
pub fn parse_srcdoc<S: TreeSink>(html: &str, sink: S, scripting: bool) -> S {
    let mut builder = tree_builder::TreeBuilder::new(sink, scripting);
    builder.srcdoc = true;
    builder.parse(html)
}

/// Parse a fragment (§13.4), what `innerHTML` does: `html` as the contents
/// of the `context` element, whose document has this `scripting` flag.
pub fn parse_fragment<S: TreeSink>(html: &str, sink: S, context: FragmentContext, scripting: bool) -> S {
    if let Some((tag, text)) = simple_fragment(html, &context) {
        let mut sink = sink;
        let mut parent = sink.document();
        if let Some(name) = tag {
            let child = sink.create_element(name.to_owned(), Namespace::Html, Vec::new());
            sink.append(&parent, child.clone());
            parent = child;
        }
        if !text.is_empty() {
            sink.append_text(&parent, text.to_owned());
        }
        return sink;
    }
    tree_builder::TreeBuilder::new_fragment(sink, context, scripting).parse(html)
}

/// Recognize the entire input before touching the sink. Only ordinary in-body
/// contexts and literal text, optionally inside one attribute-free wrapper.
fn simple_fragment<'a>(html: &'a str, context: &FragmentContext) -> Option<(Option<&'a str>, &'a str)> {
    if context.namespace != Namespace::Html
        || !matches!(context.name.as_str(), "body" | "div" | "span" | "section" | "main" | "li" | "ul" | "ol" | "p")
    {
        return None;
    }
    let (tag, text) = if let Some(rest) = html.strip_prefix('<') {
        let (name, body) = rest.split_once('>')?;
        if !matches!(name, "div" | "span" | "p" | "li" | "label" | "button") {
            return None;
        }
        let body = body.strip_suffix('>')?.strip_suffix(name)?.strip_suffix("</")?;
        (Some(name), body)
    } else {
        (None, html)
    };
    if text.bytes().any(|b| matches!(b, b'<' | b'&' | b'\r' | 0)) {
        return None;
    }
    Some((tag, text))
}
