//! `document.write` from a script the parser is running (HTML §8.4.3): the
//! markup goes into the parser's input right after the script.
//!
//! The engine parses a whole document before it runs the scripts, so what
//! follows the script is in the tree already. The writer is a tree builder
//! that goes on inside the elements the script is in, and puts what it adds to
//! one of those before the part of it that follows the script. If the markup
//! leaves an element open (or closes one the script is in), what follows the
//! script then moves to where the parser would have put it.

use crate::{Document, DocumentSink, Node, NodeId, NodeType};
use rustkit_html::{Namespace, OpenElement, ParseOptions, TagAttrs, TreeBuilder, TreeSink};
use std::rc::Rc;

/// An element the script is in, its name, and its child after the script.
type Edge = (NodeId, String, Option<NodeId>);

/// Nodes by id: a script that runs between two writes may replace a node's
/// data, which makes a new `Node`.
struct WriteSink {
    inner: DocumentSink<Rc<Document>>,
    /// The elements the script is in, innermost first.
    edges: Vec<Edge>,
}

impl WriteSink {
    fn node(&self, id: &NodeId) -> Option<Rc<Node>> {
        self.inner.doc.get_node(*id)
    }

    /// The child of `parent` that new children go before.
    fn edge(&self, parent: &NodeId) -> Option<Rc<Node>> {
        let (_, _, next) = self.edges.iter().find(|(id, ..)| id == parent)?;
        self.node(next.as_ref()?).filter(|n| n.parent().is_some_and(|p| p.id == *parent))
    }
}

impl TreeSink for WriteSink {
    type NodeId = NodeId;

    fn document(&mut self) -> NodeId {
        self.inner.root.id
    }

    fn same_node(&self, a: &NodeId, b: &NodeId) -> bool {
        a == b
    }

    fn append_doctype(&mut self, _name: String, _public_id: String, _system_id: String) {}

    fn create_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> NodeId {
        self.inner.create_element(name, namespace, attrs).id
    }

    fn create_comment(&mut self, data: String) -> NodeId {
        self.inner.create_comment(data).id
    }

    fn create_processing_instruction(&mut self, target: String, data: String) -> NodeId {
        self.inner.create_processing_instruction(target, data).id
    }

    fn append(&mut self, parent: &NodeId, child: NodeId) {
        let (Some(to), Some(child)) = (self.node(parent), self.node(&child)) else { return };
        match self.edge(parent) {
            Some(next) => to.insert_before(child, next),
            None => to.append_child(child),
        }
    }

    fn insert_before(&mut self, sibling: &NodeId, child: NodeId) {
        if let (Some(sibling), Some(child)) = (self.node(sibling), self.node(&child)) {
            self.inner.insert_before(&sibling, child);
        }
    }

    fn append_text(&mut self, parent: &NodeId, text: String) {
        let Some(to) = self.node(parent) else { return };
        match self.edge(parent) {
            Some(next) => self.inner.insert_text_before(&next, text),
            None => self.inner.append_text(&to, text),
        }
    }

    fn insert_text_before(&mut self, sibling: &NodeId, text: String) {
        if let Some(sibling) = self.node(sibling) {
            self.inner.insert_text_before(&sibling, text);
        }
    }

    fn parent(&self, node: &NodeId) -> Option<NodeId> {
        self.node(node)?.parent().map(|p| p.id)
    }

    fn detach(&mut self, node: &NodeId) {
        if let Some(node) = self.node(node) {
            node.remove_from_parent();
        }
    }

    fn reparent_children(&mut self, from: &NodeId, to: &NodeId) {
        if let (Some(from), Some(to)) = (self.node(from), self.node(to)) {
            self.inner.reparent_children(&from, &to);
        }
    }

    fn attach_declarative_shadow(&mut self, host: &NodeId, attrs: &TagAttrs) -> Option<NodeId> {
        let host = self.node(host)?;
        self.inner.attach_declarative_shadow(&host, attrs).map(|root| root.id)
    }

    fn add_attrs_if_missing(&mut self, target: &NodeId, attrs: Vec<(String, String)>) {
        if let Some(target) = self.node(target) {
            self.inner.add_attrs_if_missing(&target, attrs);
            self.inner.apply_attr_merges();
        }
    }
}

/// Parses what one parser-inserted script writes.
pub struct DocumentWriter {
    document: Rc<Document>,
    edges: Vec<Edge>,
    builder: TreeBuilder<WriteSink>,
    /// Input after a written script that is running: it waits behind what
    /// that script writes.
    waiting: Vec<String>,
}

impl DocumentWriter {
    /// A writer at the end tag of `script`. `None` when the script is not in
    /// the document's tree, so that no parser is at it.
    pub fn new(document: &Rc<Document>, script: &Rc<Node>) -> Option<Self> {
        let mut edges = Vec::new();
        let mut open = Vec::new();
        let mut at = script.clone();
        while let Some(parent) = at.parent() {
            if Rc::ptr_eq(&parent, document.root()) {
                break;
            }
            let NodeType::Element { tag_name, namespace, attributes } = &parent.node_type else { return None };
            edges.push((parent.id, tag_name.clone(), at.next_sibling().map(|n| n.id)));
            open.push(OpenElement {
                node: parent.id,
                name: tag_name.clone(),
                namespace: Namespace::from_uri(namespace)?,
                attrs: attributes.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            });
            at = parent;
        }
        open.reverse();
        if open.first().is_none_or(|e| e.name != "html") {
            return None;
        }
        // The body is entered at its start if the script is in the head.
        let body = document.body().filter(|b| b.tag_name() == Some("body") && !edges.iter().any(|(id, ..)| *id == b.id));
        if let Some(body) = &body {
            edges.push((body.id, "body".to_string(), body.first_child().map(|n| n.id)));
        }
        let mut inner = DocumentSink::new(document.clone(), document.root().clone());
        // Script may hold these nodes, so they are made as script's are.
        inner.page = false;
        let options = ParseOptions { scripting: document.scripting(), declarative_shadow_roots: true };
        let head = document.head().map(|h| h.id);
        let sink = WriteSink { inner, edges: edges.clone() };
        let builder = TreeBuilder::resume(sink, open, head, body.map(|b| b.id), document.quirks_mode(), options);
        Some(Self { document: document.clone(), edges, builder, waiting: Vec::new() })
    }

    /// Add markup to the input.
    pub fn write(&mut self, text: &str) {
        self.builder.tokenizer().feed(text);
    }

    /// Parse up to the end of the next script, which is answered.
    pub fn run(&mut self) -> Option<NodeId> {
        self.builder.run()
    }

    /// A written script starts: the input after it waits.
    pub fn enter_script(&mut self) {
        let unread = self.builder.tokenizer().take_unread();
        self.waiting.push(unread);
    }

    /// It has ended: the input after it goes on behind what it wrote.
    pub fn leave_script(&mut self) {
        if let Some(unread) = self.waiting.pop() {
            self.builder.tokenizer().feed(&unread);
        }
    }

    /// The script the writer belongs to has ended.
    pub fn finish(mut self) {
        while !self.waiting.is_empty() {
            self.leave_script();
        }
        // A script that was not run to its end leaves nothing to wait for.
        while self.builder.run().is_some() {}
        self.builder.end_resumed();
        let edges = std::mem::take(&mut self.edges);
        self.builder.close_implied(|open| edges.iter().any(|(id, ..)| id == open));
        self.move_what_follows(&edges);
        // Text the script wrote and the text after the script are one.
        let first = edges.first().and_then(|(_, _, next)| self.document.get_node((*next)?));
        if let Some((next, NodeType::Text(after))) = first.as_ref().map(|n| (n, &n.node_type)) {
            if let Some((last, NodeType::Text(wrote))) = next.previous_sibling().as_ref().map(|n| (n, &n.node_type)) {
                self.document.replace_node_data(last.id, NodeType::Text(format!("{wrote}{after}")));
                next.remove_from_parent();
            }
        }
    }

    /// Put what follows the script where the parser is now. The source after
    /// the script ends the elements the script is in one by one, so each
    /// one's part goes to the current node and then its end tag is processed,
    /// until the parser is back where it was without the script.
    fn move_what_follows(&mut self, edges: &[Edge]) {
        for (parent, name, next) in edges {
            // The body stays where it is.
            if name == "html" {
                continue;
            }
            let Some(current) = self.builder.open_nodes().last().copied() else { return };
            if *parent == current {
                return;
            }
            let mut next = next.and_then(|id| self.document.get_node(id)).filter(|n| n.parent().is_some_and(|p| p.id == *parent));
            while let Some(node) = next {
                next = node.next_sibling();
                node.remove_from_parent();
                match &node.node_type {
                    NodeType::Text(text) => self.builder.sink().append_text(&current, text.clone()),
                    _ => self.builder.sink().append(&current, node.id),
                }
            }
            if name != "body" {
                self.builder.end_tag(name);
            }
        }
    }
}
