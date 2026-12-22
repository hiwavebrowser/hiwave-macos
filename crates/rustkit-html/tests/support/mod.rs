//! A plain tree for the parser's tests, printed in the format of the
//! html5lib tree-construction tests.
#![allow(dead_code)]

use rustkit_html::{parse, parse_fragment, FragmentContext, Namespace, ParseOptions, TreeSink};

pub enum Kind {
    Document,
    Doctype(String, String, String),
    Element(String, Namespace, Vec<(String, String)>),
    Text(String),
    Comment(String),
    Instruction(String, String),
}

pub struct Node {
    pub kind: Kind,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

pub struct Tree {
    pub nodes: Vec<Node>,
}

pub fn document(html: &str) -> Tree {
    parse(html, Tree::new(), ParseOptions::default())
}

pub fn fragment(html: &str, context: &str) -> Tree {
    parse_fragment(html, Tree::new(), FragmentContext::new(context), ParseOptions::default())
}

impl Tree {
    pub fn new() -> Self {
        Self { nodes: vec![Node { kind: Kind::Document, parent: None, children: vec![] }] }
    }

    fn add(&mut self, kind: Kind) -> usize {
        self.nodes.push(Node { kind, parent: None, children: vec![] });
        self.nodes.len() - 1
    }

    fn attach(&mut self, parent: usize, at: usize, child: usize) {
        assert!(self.nodes[child].parent.is_none(), "a node is attached twice");
        self.nodes[parent].children.insert(at, child);
        self.nodes[child].parent = Some(parent);
    }

    fn put_text(&mut self, parent: usize, at: usize, text: String) {
        assert!(!text.is_empty(), "an empty text node");
        if let Some(before) = at.checked_sub(1).map(|i| self.nodes[parent].children[i]) {
            if let Kind::Text(data) = &mut self.nodes[before].kind {
                data.push_str(&text);
                return;
            }
        }
        let node = self.add(Kind::Text(text));
        self.attach(parent, at, node);
    }

    fn place_before(&self, sibling: usize) -> (usize, usize) {
        let parent = self.nodes[sibling].parent.expect("a sibling in a tree");
        let at = self.nodes[parent].children.iter().position(|c| *c == sibling).unwrap();
        (parent, at)
    }

    /// The html5lib dump of the document's (or fragment's) children.
    pub fn dump(&self) -> String {
        let mut lines = Vec::new();
        self.dump_into(0, 0, &mut lines);
        lines.join("\n")
    }

    fn dump_into(&self, node: usize, depth: usize, lines: &mut Vec<String>) {
        let indent = format!("| {}", "  ".repeat(depth));
        for &child in &self.nodes[node].children {
            match &self.nodes[child].kind {
                Kind::Document => unreachable!(),
                Kind::Doctype(name, public, system) if public.is_empty() && system.is_empty() => {
                    lines.push(format!("{indent}<!DOCTYPE {name}>"));
                }
                Kind::Doctype(name, public, system) => {
                    lines.push(format!("{indent}<!DOCTYPE {name} \"{public}\" \"{system}\">"));
                }
                Kind::Text(data) => lines.push(format!("{indent}\"{data}\"")),
                Kind::Comment(data) => lines.push(format!("{indent}<!-- {data} -->")),
                Kind::Instruction(target, data) => lines.push(format!("{indent}<?{target} {data}>")),
                Kind::Element(name, namespace, attrs) => {
                    let prefix = match namespace {
                        Namespace::Html => "",
                        Namespace::Svg => "svg ",
                        Namespace::MathMl => "math ",
                    };
                    lines.push(format!("{indent}<{prefix}{name}>"));
                    let mut attrs: Vec<_> = attrs
                        .iter()
                        .map(|(n, v)| match n.as_str() {
                            // §13.2.6.5 "adjust foreign attributes".
                            "xlink:actuate" | "xlink:arcrole" | "xlink:href" | "xlink:role" | "xlink:show"
                            | "xlink:title" | "xlink:type" | "xml:lang" | "xml:space" | "xmlns:xlink"
                                if *namespace != Namespace::Html =>
                            {
                                (n.replacen(':', " ", 1), v)
                            }
                            "xmlns" if *namespace != Namespace::Html => ("xmlns xmlns".to_string(), v),
                            _ => (n.clone(), v),
                        })
                        .collect();
                    attrs.sort();
                    for (n, v) in attrs {
                        lines.push(format!("{indent}  {n}=\"{v}\""));
                    }
                    if name == "template" && *namespace == Namespace::Html {
                        lines.push(format!("{indent}  content"));
                        self.dump_into(child, depth + 2, lines);
                    } else {
                        self.dump_into(child, depth + 1, lines);
                    }
                }
            }
        }
    }

    /// The tree on one line: `div(p("a"),br)`. Comments are `<!--a-->`.
    pub fn brief(&self) -> String {
        self.brief_of(0)
    }

    pub fn brief_of(&self, node: usize) -> String {
        let parts: Vec<String> = self.nodes[node]
            .children
            .iter()
            .map(|c| match &self.nodes[*c].kind {
                Kind::Document => unreachable!(),
                Kind::Doctype(name, ..) => format!("<!{name}>"),
                Kind::Text(data) => format!("{data:?}"),
                Kind::Comment(data) => format!("<!--{data}-->"),
                Kind::Instruction(target, data) => format!("<?{target} {data}>"),
                Kind::Element(name, ..) if self.nodes[*c].children.is_empty() => name.clone(),
                Kind::Element(name, ..) => format!("{name}({})", self.brief_of(*c)),
            })
            .collect();
        parts.join(",")
    }

    /// The first element named `name`, in tree order.
    pub fn find(&self, name: &str) -> Option<usize> {
        fn search(tree: &Tree, node: usize, name: &str) -> Option<usize> {
            tree.nodes[node].children.iter().find_map(|c| {
                matches!(&tree.nodes[*c].kind, Kind::Element(n, ..) if n == name).then_some(*c).or_else(|| search(tree, *c, name))
            })
        }
        search(self, 0, name)
    }

    /// The tree as the events of a walk: `start:a[href=x]`, `text:`, `end:`.
    pub fn events(&self) -> Vec<String> {
        let mut events = Vec::new();
        self.events_into(0, &mut events);
        events
    }

    fn events_into(&self, node: usize, events: &mut Vec<String>) {
        const VOID: [&str; 14] =
            ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
        for &child in &self.nodes[node].children {
            match &self.nodes[child].kind {
                Kind::Document => unreachable!(),
                Kind::Doctype(name, ..) => events.push(format!("doctype:{name}")),
                Kind::Text(data) if data.trim().is_empty() => {}
                Kind::Text(data) => events.push(format!("text:{}", data.trim())),
                Kind::Comment(data) => events.push(format!("comment:{data}")),
                Kind::Instruction(target, _) => events.push(format!("instruction:{target}")),
                Kind::Element(name, _, attrs) => {
                    let list: Vec<String> =
                        attrs.iter().map(|(k, v)| if v.is_empty() { k.clone() } else { format!("{k}={v}") }).collect();
                    events.push(if list.is_empty() {
                        format!("start:{name}")
                    } else {
                        format!("start:{name}[{}]", list.join(" "))
                    });
                    self.events_into(child, events);
                    if !VOID.contains(&name.as_str()) {
                        events.push(format!("end:{name}"));
                    }
                }
            }
        }
    }
}

impl TreeSink for Tree {
    type NodeId = usize;

    fn document(&mut self) -> usize {
        0
    }

    fn same_node(&self, a: &usize, b: &usize) -> bool {
        a == b
    }

    fn append_doctype(&mut self, name: String, public_id: String, system_id: String) {
        let node = self.add(Kind::Doctype(name, public_id, system_id));
        self.append(&0, node);
    }

    fn create_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> usize {
        self.add(Kind::Element(name, namespace, attrs))
    }

    fn create_comment(&mut self, data: String) -> usize {
        self.add(Kind::Comment(data))
    }

    fn create_processing_instruction(&mut self, target: String, data: String) -> usize {
        self.add(Kind::Instruction(target, data))
    }

    fn append(&mut self, parent: &usize, child: usize) {
        let at = self.nodes[*parent].children.len();
        self.attach(*parent, at, child);
    }

    fn insert_before(&mut self, sibling: &usize, child: usize) {
        let (parent, at) = self.place_before(*sibling);
        self.attach(parent, at, child);
    }

    fn append_text(&mut self, parent: &usize, text: String) {
        let at = self.nodes[*parent].children.len();
        self.put_text(*parent, at, text);
    }

    fn insert_text_before(&mut self, sibling: &usize, text: String) {
        let (parent, at) = self.place_before(*sibling);
        self.put_text(parent, at, text);
    }

    fn parent(&self, node: &usize) -> Option<usize> {
        self.nodes[*node].parent
    }

    fn detach(&mut self, node: &usize) {
        if let Some(parent) = self.nodes[*node].parent.take() {
            self.nodes[parent].children.retain(|c| c != node);
        }
    }

    fn reparent_children(&mut self, from: &usize, to: &usize) {
        for child in std::mem::take(&mut self.nodes[*from].children) {
            self.nodes[child].parent = Some(*to);
            self.nodes[*to].children.push(child);
        }
    }

    fn add_attrs_if_missing(&mut self, target: &usize, attrs: Vec<(String, String)>) {
        let Kind::Element(_, _, own) = &mut self.nodes[*target].kind else { panic!("not an element") };
        for (name, value) in attrs {
            if !own.iter().any(|(n, _)| *n == name) {
                own.push((name, value));
            }
        }
    }
}
