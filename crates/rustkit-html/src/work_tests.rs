//! The parser's work grows with its input, not with its square. Work is
//! counted, not timed: steps through the stack of open elements and the
//! formatting list, and nodes made and moved.

use crate::{parse, Namespace, ParseOptions, TreeSink};
use std::cell::Cell;

thread_local! {
    pub(crate) static STEPS: Cell<u64> = const { Cell::new(0) };
}

#[derive(Clone, Copy, Default)]
struct Links {
    parent: Option<usize>,
    before: Option<usize>,
    after: Option<usize>,
    first: Option<usize>,
    last: Option<usize>,
}

/// A tree of linked nodes, so its own work is one step a call.
struct Counted {
    nodes: Vec<Links>,
    /// The bytes of the attributes given to the elements made.
    attribute_bytes: usize,
}

impl Counted {
    fn add(&mut self) -> usize {
        self.nodes.push(Links::default());
        self.nodes.len() - 1
    }

    fn put(&mut self, parent: usize, before: Option<usize>, after: Option<usize>, node: usize) {
        assert!(self.nodes[node].parent.is_none(), "a node is attached twice");
        STEPS.with(|s| s.set(s.get() + 1));
        self.nodes[node] = Links { parent: Some(parent), before, after, ..self.nodes[node] };
        match before {
            Some(n) => self.nodes[n].after = Some(node),
            None => self.nodes[parent].first = Some(node),
        }
        match after {
            Some(n) => self.nodes[n].before = Some(node),
            None => self.nodes[parent].last = Some(node),
        }
    }

    /// The most ancestors a node has.
    fn depth(&self) -> usize {
        let (mut deepest, mut todo) = (0, vec![(0, 0)]);
        while let Some((node, depth)) = todo.pop() {
            deepest = deepest.max(depth);
            let mut child = self.nodes[node].first;
            while let Some(at) = child {
                todo.push((at, depth + 1));
                child = self.nodes[at].after;
            }
        }
        deepest
    }
}

impl TreeSink for Counted {
    type NodeId = usize;

    fn document(&mut self) -> usize {
        0
    }

    fn same_node(&self, a: &usize, b: &usize) -> bool {
        a == b
    }

    fn append_doctype(&mut self, _: String, _: String, _: String) {}

    fn create_element(&mut self, _: String, _: Namespace, attrs: Vec<(String, String)>) -> usize {
        self.attribute_bytes += attrs.iter().map(|(n, v)| n.len() + v.len()).sum::<usize>();
        self.add()
    }

    fn create_comment(&mut self, _: String) -> usize {
        self.add()
    }

    fn create_processing_instruction(&mut self, _: String, _: String) -> usize {
        self.add()
    }

    fn append(&mut self, parent: &usize, child: usize) {
        self.put(*parent, self.nodes[*parent].last, None, child);
    }

    fn insert_before(&mut self, sibling: &usize, child: usize) {
        let links = self.nodes[*sibling];
        self.put(links.parent.unwrap(), links.before, Some(*sibling), child);
    }

    fn append_text(&mut self, _: &usize, _: String) {}

    fn insert_text_before(&mut self, _: &usize, _: String) {}

    fn parent(&self, node: &usize) -> Option<usize> {
        self.nodes[*node].parent
    }

    fn detach(&mut self, node: &usize) {
        let links = self.nodes[*node];
        let Some(parent) = links.parent else { return };
        match links.before {
            Some(n) => self.nodes[n].after = links.after,
            None => self.nodes[parent].first = links.after,
        }
        match links.after {
            Some(n) => self.nodes[n].before = links.before,
            None => self.nodes[parent].last = links.before,
        }
        self.nodes[*node] = Links { parent: None, before: None, after: None, ..links };
    }

    fn reparent_children(&mut self, from: &usize, to: &usize) {
        while let Some(child) = self.nodes[*from].first {
            self.detach(&child);
            self.append(to, child);
        }
    }

    fn add_attrs_if_missing(&mut self, _: &usize, _: Vec<(String, String)>) {}
}

fn work(html: &str) -> (u64, Counted) {
    STEPS.with(|s| s.set(0));
    let options = ParseOptions { scripting: true, declarative_shadow_roots: false };
    let tree = parse(html, Counted { nodes: vec![Links::default()], attribute_bytes: 0 }, options);
    (STEPS.with(Cell::get), tree)
}

/// `n` `<b>`s of which no two are alike.
fn distinct(n: usize) -> String {
    (0..n).map(|i| format!("<b id=b{i}>")).collect()
}

type Shape = (&'static str, fn(usize) -> String);

const SHAPES: &[Shape] = &[
    ("div, then </h1>", |n| "<div>".repeat(n) + &"</h1>".repeat(n)),
    ("div, then </section>", |n| "<div>".repeat(n) + &"</section>".repeat(n)),
    ("div, then form", |n| "<div>".repeat(n) + &"<form>".repeat(n)),
    ("div, then </form>", |n| "<div>".repeat(n) + &"<form></form>".repeat(n)),
    ("div, then body", |n| "<div>".repeat(n) + &"<body>".repeat(n)),
    ("div, then </body>", |n| "<object>".to_string() + &"<div>".repeat(n) + &"</body>".repeat(n)),
    ("div in a table", |n| "<table>".to_string() + &"<div>".repeat(n)),
    ("i in tr under div", |n| "<div>".repeat(n) + "<table>" + &"<tr><i>x</i>".repeat(n)),
    ("h1 out of scope", |n| "<h1><object>".to_string() + &"<div>".repeat(n) + &"</h1>".repeat(n)),
    ("b around div, then </b>", |n| "<b>".to_string() + &"<div>".repeat(n) + &"</b>".repeat(n)),
    ("b out of scope", |n| "<b><object>".to_string() + &"<div>".repeat(n) + &"</b>".repeat(n)),
    ("div, then tables", |n| "<div>".repeat(n) + &"<table></table>".repeat(n)),
    ("div, then li", |n| "<div>".repeat(n) + &"<li></li>".repeat(n)),
    ("div, then dd", |n| "<div>".repeat(n) + &"<dd></dd>".repeat(n)),
    ("div, then p", |n| "<div>".repeat(n) + &"<p></p>".repeat(n)),
    ("div, then select", |n| "<div>".repeat(n) + &"<select><option></select>".repeat(n)),
    ("foo, then </bar>", |n| "<foo>".repeat(n) + &"</bar>".repeat(n)),
    ("foo, then </b>", |n| "<foo>".repeat(n) + &"</b>".repeat(n)),
    ("foo between b and div", |n| "<b><foo><div>".repeat(n) + &"</b>".repeat(n)),
    ("span between deep b and div", |n| "<b>".repeat(600) + &"<span>".repeat(n) + "<div>" + &"</b>".repeat(600)),
    ("span between distinct b and div", |n| distinct(600) + &"<span>".repeat(n) + "<div>" + &"</b>".repeat(600)),
    ("g, then </foo>", |n| "<svg>".to_string() + &"<g>".repeat(n) + &"</foo>".repeat(n)),
    ("a around div", |n| "<a><div>".repeat(n)),
    ("b and div, misnested", |n| "<b><div></b>".repeat(n)),
    ("form left open by div", |n| "<form><div></form>".repeat(n)),
    ("distinct b", distinct),
    ("distinct b, then </b>", |n| distinct(n) + "<p>x" + &"</b>".repeat(n)),
    ("distinct b, then </i>", |n| distinct(n) + &"</i>".repeat(n)),
    ("unlisted b under objects", |n| "<object>".repeat(n) + &"<b><b><b><b></b></b></b></b>".repeat(n)),
    ("a under objects", |n| "<object>".repeat(n) + &"<a>".repeat(n)),
    ("a around blocks under objects", |n| "<object>".repeat(n) + &"<a><div><div>".repeat(n)),
    ("template", |n| "<template>".repeat(n)),
    ("template, then </template>", |n| "<template>".repeat(n) + &"</template>".repeat(n)),
    ("distinct b, reopened", |n| "<div>".to_string() + &distinct(n) + "</div>" + &"<div>x</div>".repeat(n)),
    ("b with attributes, twice", |n| {
        let attrs: String = (0..n).map(|i| format!(" a{i}")).collect();
        format!("<b{attrs}><b{attrs}>")
    }),
];

/// The most steps a tag may take: a fixed bound inside the parser would pass a
/// test of growth alone. In the shapes that fill the formatting list a tag may
/// read all 512 of it twice, once for the Noah's Ark clause and once to find a
/// name: keep that 2 * 512, it is what the list is bounded for.
fn steps_a_tag(shape: &str) -> u64 {
    if shape.starts_with("distinct b") {
        2 * 512
    } else {
        40
    }
}

#[test]
fn work_grows_with_the_input() {
    const N: usize = 2_000;
    let mut wrong = Vec::new();
    for (name, shape) in SHAPES {
        let ((small, a), (large, b)) = (work(&shape(N)), work(&shape(8 * N)));
        println!("{name}: {small} to {large} steps, {} to {} nodes", a.nodes.len(), b.nodes.len());
        if large > 12 * small.max(N as u64) {
            wrong.push(format!("{name}: {small} steps, then {large} for 8 times the markup"));
        }
        let a_tag = large / shape(8 * N).matches('<').count().max(N) as u64;
        if a_tag > steps_a_tag(name) {
            wrong.push(format!("{name}: {a_tag} steps a tag"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// What the formatting elements are copied to stays in proportion to the
/// page, in elements and in bytes.
#[test]
fn copies_of_formatting_elements_are_bounded() {
    let html = format!("<div>{}</div>{}", distinct(1_000), "<div>x</div>".repeat(4_000));
    assert!(work(&html).1.nodes.len() < 300_000);
    let title = "x".repeat(1 << 20);
    for html in [
        format!("<div><b title={title}></div>{}", "<div>x</div>".repeat(1_000)),
        format!("<b title={title}>{}{}", "<div>".repeat(1_000), "</b>".repeat(1_000)),
    ] {
        assert!(work(&html).1.attribute_bytes < 64 << 20);
    }
}

#[test]
fn the_tree_is_never_deeper_than_the_open_elements_it_nests() {
    let wrong: Vec<_> = SHAPES
        .iter()
        .map(|(name, shape)| (*name, work(&shape(3_000)).1.depth()))
        .filter(|(_, depth)| *depth > 513)
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}
