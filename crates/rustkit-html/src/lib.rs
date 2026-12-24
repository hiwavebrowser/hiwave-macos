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
pub use tokenizer::TagAttrs;
pub use tree_builder::{FragmentContext, QuirksMode};

/// How a document or fragment is parsed.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParseOptions {
    /// The scripting flag (HTML §13.2.4.5): on for a document whose scripts
    /// run, where `<noscript>` holds raw text.
    pub scripting: bool,
    /// `<template shadowrootmode>` attaches a shadow root: on for a page and
    /// for `setHTMLUnsafe`, off for `innerHTML` and `DOMParser`.
    pub declarative_shadow_roots: bool,
}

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

    fn parent(&self, node: &Self::NodeId) -> Option<Self::NodeId>;

    /// Take `node` out of its tree, if it is in one.
    fn detach(&mut self, node: &Self::NodeId);

    /// Move `from`'s children to the end of `to`.
    fn reparent_children(&mut self, from: &Self::NodeId, to: &Self::NodeId);

    /// Attach the shadow root a `<template shadowrootmode>` with these
    /// attributes asks for to `host`, and answer it: the template's content
    /// goes there and the template is not made. `None`: `host` takes no
    /// (or no other) shadow root, and the template is an ordinary one.
    fn attach_declarative_shadow(&mut self, _host: &Self::NodeId, _attrs: &TagAttrs) -> Option<Self::NodeId> {
        None
    }

    /// Add each of `attrs` that `target` does not have (a second `<html>` or
    /// `<body>` start tag, §13.2.6.4.7).
    fn add_attrs_if_missing(&mut self, target: &Self::NodeId, attrs: Vec<(String, String)>);
}

/// Parse a document.
pub fn parse<S: TreeSink>(html: &str, sink: S, options: ParseOptions) -> S {
    tree_builder::TreeBuilder::new(sink, options).parse(html)
}

/// Parse a fragment (§13.4), what `innerHTML` does: `html` as the contents
/// of the `context` element.
pub fn parse_fragment<S: TreeSink>(html: &str, sink: S, context: FragmentContext, options: ParseOptions) -> S {
    tree_builder::TreeBuilder::new_fragment(sink, context, options).parse(html)
}
