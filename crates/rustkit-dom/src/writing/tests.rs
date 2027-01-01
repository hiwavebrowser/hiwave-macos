use super::*;

/// `<script>` ends where the page's first script does; `rest` is behind it.
struct Page {
    doc: Rc<Document>,
    writing: Writing,
    script: NodeId,
}

fn page(before: &str, rest: &str) -> Page {
    let text = format!("{before}<script>1</script>{rest}");
    let doc = Rc::new(Document::parse_html_scripted(&text, true).unwrap());
    let script = scripts(&doc)[before.matches("<script").count()];
    Page { writing: Writing::new(doc.clone(), text, Rc::new(|n| n.clone())), doc, script }
}

fn all(doc: &Document) -> Vec<Rc<Node>> {
    let mut nodes = Vec::new();
    doc.traverse(|n| nodes.push(n.clone()));
    nodes
}

fn scripts(doc: &Document) -> Vec<NodeId> {
    all(doc).iter().filter(|n| n.tag_name() == Some("script")).map(|n| n.id).collect()
}

fn dump(node: &Rc<Node>) -> String {
    let inner = || node.children().iter().map(dump).collect::<Vec<_>>().join(" ");
    match &node.node_type {
        NodeType::Element { tag_name, attributes, .. } => {
            let mut attributes: Vec<_> = attributes.iter().map(|(n, v)| format!(" {n}={v}")).collect();
            attributes.sort();
            format!("<{tag_name}{}>({})", attributes.concat(), inner())
        }
        NodeType::Text(text) => format!("{text:?}"),
        NodeType::Comment(text) => format!("<!--{text}-->"),
        NodeType::ProcessingInstruction { target, data } => format!("<?{target} {data}>"),
        NodeType::DocumentType { name, .. } => format!("<!{name}>"),
        _ => inner(),
    }
}

impl Page {
    /// The page's first script writes each of `texts`; no script that is written or comes later does.
    fn writes(&mut self, texts: &[&str]) -> &mut Self {
        let level = self.writing.enter(self.script);
        for text in texts {
            assert!(self.writing.write(text));
            while self.writing.go_on() != Stop::Used {}
        }
        self.writing.leave(level);
        self
    }

    /// The page goes on, and each script `writes` tells of writes one text.
    fn goes_on(&mut self, writes: &[(NodeId, &str)]) -> String {
        let first = self.script.raw();
        let all = scripts(&self.doc);
        for script in all.into_iter().filter(|s| s.raw() > first) {
            if self.writing.read_rest() {
                break;
            }
            self.writes_from(script, writes);
        }
        while self.writing.reads_rest() || self.writing.read_rest() {
            let Stop::Script(script) = self.writing.go_on() else { break };
            self.writing.settle(false);
            self.writes_from(script, writes);
        }
        self.writing.settle(true);
        dump(self.doc.root())
    }

    fn writes_from(&mut self, script: NodeId, writes: &[(NodeId, &str)]) {
        let level = self.writing.enter(script);
        if let Some((_, text)) = writes.iter().find(|(s, _)| *s == script) {
            assert!(self.writing.write(text));
            while self.writing.go_on() != Stop::Used {}
        }
        self.writing.leave(level);
    }

    /// All scripts of the page have run.
    fn ends(&mut self) -> String {
        while self.writing.go_on() != Stop::Used {}
        if self.writing.read_rest() {
            while self.writing.go_on() != Stop::Used {
                self.writing.settle(false);
            }
            self.writing.settle(true);
        }
        dump(self.doc.root())
    }
}

fn parsed(text: &str) -> String {
    dump(Document::parse_html_scripted(text, true).unwrap().root())
}

const TEXTS: [&str; 34] = [
    "", "x", "<b>x</b>", "<b>", "</b>", "<p>", "</p>", "<div>x", "</div>", "<!-- c -->", "<!--", "<b id=w", "<b title=\"", "&am", "a\r", "<br>",
    "<table><tr><td>", "<td>x", "</table>", "<li>", "<textarea>", "<style>a{}</style>", "<style>", "<script></script>", "<script src=a></script>y",
    "<svg><g>", "<select><option>", "<template><i>", "<body class=w>", "<html lang=w>", "</body>", "<title>t</title>", "<i><b><p>", "<a href=1>",
];

/// Whatever is written, wherever the script is: the tree is the one of the page with that text in it, and what was made
/// anew are only nodes that the page did not have.
#[test]
fn the_tree_is_that_of_the_text_with_what_was_written_in_it() {
    let befores = [
        "", "<!doctype html>", "<head>", "<title>t</title>", "<body>", "<p>a", "<div><b>a", "<table><tr>", "<table><tr><td>a", "<ul><li>a", "<b><p>",
        "<svg>", "<body><i>a</i>b", "<a href=1>", "<div><a href=1><b>",
    ];
    let rests = [
        "", "b", "<p id=a>b</p>c", "</b>b</p>c</div>d", "<title>u</title></head><body class=c id=b>b", "--> <p>c", "</textarea>b<!-- c -->", "&lt;b\nc",
        " id=v>t</b>b", "<b>b<p>c</b>d</p>e", "<td>b<td>c</table>d", "b<tr><td>c</table>", "\nb", "p;b", "</script></style>b", "\" x>b</b>c", "<li>b<li>c</ul>",
        "<template><p>b</template>c", "<a href=2>b</a>c", "<script>2</script>b<script>3</script>", "<frameset><frame></frameset>",
    ];
    let mut wrong = Vec::new();
    for before in befores {
        for rest in rests {
            // The frameset takes the place of the body, and the script with it.
            if before != "" && rest.starts_with("<frameset") && !before.contains("<head") && !before.contains("doctype") {
                continue;
            }
            for text in TEXTS {
                // The attributes of a second `<body>` are on the body before its tag is reached, and stay there.
                if rest.contains("<body") && before != "" && !before.contains("title") && !before.contains("<head") && !before.contains("doctype") {
                    continue;
                }
                let whole = parsed(&format!("{before}<script>1</script>{text}{rest}"));
                let letters: Vec<String> = text.chars().map(String::from).collect();
                let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
                for pieces in [&[text][..], &letters] {
                    let tree = page(before, rest).writes(pieces).ends();
                    if tree != whole {
                        wrong.push(format!("{before:?} {text:?} {rest:?} in {}:\n  {tree}\n  {whole}", pieces.len()));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong[..wrong.len().min(20)].join("\n"));
}

/// Two scripts write, the second one also while the rest of the page is read again.
#[test]
fn the_tree_when_two_scripts_write() {
    let rests = ["<p>a</p>", "b<p>c", "</b>d", "</div>e<i>f</i>", "<td>g</table>"];
    let mut wrong = Vec::new();
    for before in ["<body>", "<div><b>a", "<table><tr><td>a"] {
        for first in TEXTS {
            for second in TEXTS {
                for rest in rests {
                    let whole = parsed(&format!("{before}<script>1</script>{first}{rest}<script>2</script>{second}{rest}"));
                    let mut page = page(before, &format!("{rest}<script>2</script>{rest}"));
                    let later = scripts(&page.doc)[1];
                    let tree = page.writes(&[first]).goes_on(&[(later, second)]);
                    // What the first one writes can swallow the second.
                    let whole = if page.writing.is_swallowed(later) || !tree.contains("(\"2\")") { parsed(&format!("{before}<script>1</script>{first}{rest}<script>2</script>{rest}")) } else { whole };
                    if tree != whole {
                        wrong.push(format!("{before:?} {first:?} {rest:?} {second:?}:\n  {tree}\n  {whole}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of them:\n{}", wrong.len(), wrong[..wrong.len().min(20)].join("\n"));
}

/// The nodes behind the script keep what earlier scripts did to them, wherever the page puts them now.
#[test]
fn nodes_of_the_page_stay_the_same_nodes() {
    let rest = "<p id=a>b</p><ul><li>c<li>d</ul><!--e--><b>f<p>g</b>h</p><template><i>j</i></template>";
    for text in ["<div>", "x", "<i>", "</p><div><div>", "<b>"] {
        let mut page = page("<body><p>a</p>", rest);
        let of_page = |doc: &Document| all(doc).iter().filter(|n| n.id.raw() < doc.parsed_until.get()).map(|n| n.id.raw()).collect::<HashSet<_>>();
        let before = of_page(&page.doc);
        let p = page.doc.get_element_by_id("a").unwrap();
        page.writes(&[text]).ends();
        assert_eq!(of_page(&page.doc), before, "{text:?}");
        assert!(Rc::ptr_eq(&page.doc.get_element_by_id("a").unwrap(), &p), "{text:?}");
    }
}

/// What is written and has an id of its own is not noted as sharing it.
#[test]
fn a_written_id_is_noted_once() {
    let mut page = page("<body>", "<p id=a>b</p>");
    page.writes(&["<p id=w>"]).ends();
    assert!(page.doc.get_element_by_id("w").is_some());
    assert!(page.doc.shared_ids.borrow().is_empty(), "{:?}", page.doc.shared_ids.borrow().keys());
}

/// What scripts did to nodes behind the script that writes is not undone: moved, removed, given other text and children.
#[test]
fn what_a_script_did_to_the_page_stays() {
    let mut page = page("<body><hr>", "<p id=a>b</p><p id=c>d</p><p id=e>f</p><p id=g>h</p>");
    let id = |id: &str| page.doc.get_element_by_id(id).unwrap();
    let (moved, removed, changed) = (id("a"), id("c"), id("e"));
    all(&page.doc).iter().find(|n| n.tag_name() == Some("hr")).unwrap().append_child({
        moved.remove_from_parent();
        moved
    });
    removed.remove_from_parent();
    drop(removed);
    page.doc.replace_node_data(changed.first_child().unwrap().id, NodeType::Text("new".into()));
    changed.append_child(page.doc.create_node(NodeType::Comment("own".into())));
    let tree = page.writes(&["<div>x"]).ends();
    let text = "<script>(\"1\")";
    assert_eq!(tree, format!("<html>(<head>() <body>(<hr>(<p id=a>(\"b\")) {text} <div>(\"x\" <p id=e>(\"new\" <!--own-->) <p id=g>(\"h\"))))"));
}

/// A script of the page that took a node from its parent: the node stays, whatever becomes of the parent.
#[test]
fn a_node_whose_parent_is_gone_stays_where_a_script_put_it() {
    for written in ["<div>", "<!--"] {
        let mut page = page("<body><hr>", "<ul><li id=a>b</ul><ol><li id=c>d<b>e</b></ol>--><p>f");
        let id = |id: &str| page.doc.get_element_by_id(id).unwrap();
        let (a, c) = (id("a"), id("c"));
        let (list, other) = (a.parent().unwrap(), c.parent().unwrap());
        a.remove_from_parent();
        page.doc.body().unwrap().first_child().unwrap().append_child(a);
        // This one is freed.
        c.remove_from_parent();
        other.remove_from_parent();
        page.doc.body().unwrap().first_child().unwrap().append_child(c);
        let freed = other.id;
        drop((list, other));
        // As the bindings do when a turn ends.
        page.doc.clear_nursery();
        drop(crate::take_detached());
        assert!(page.doc.get_node(freed).is_none());
        let tree = page.writes(&[written]).ends();
        assert!(tree.contains("<hr>(<li id=a>(\"b\") <li id=c>(\"d\" <b>(\"e\")))"), "{written} {tree}");
        // Each once: the text of a comment has them too, without their children's brackets.
        assert_eq!((tree.matches("<li id=a>(").count(), tree.matches("<li id=c>(").count()), (1, 1), "{written} {tree}");
    }
}

fn dump_shadow(node: &Rc<Node>) -> String {
    let inner = node.children().iter().map(dump_shadow).collect::<Vec<_>>().join(" ");
    let shadow = node.shadow_root().map(|root| format!("#{}", dump_shadow(&root))).unwrap_or_default();
    match &node.node_type {
        NodeType::Element { tag_name, .. } => format!("<{tag_name}>{shadow}({inner})"),
        NodeType::Text(text) => format!("{text:?}"),
        NodeType::Comment(text) => format!("<!--{text}-->"),
        _ => format!("({inner})"),
    }
}

/// What the page has in a `<template shadowrootmode>` is in the shadow root, before the rest is read again and after.
#[test]
fn shadow_roots_of_the_page_keep_their_nodes() {
    const ROOT: &str = "<template shadowrootmode=open>";
    let rests = [
        format!("<x-a>{ROOT}<p>b</p><slot></slot></template><i>c</i></x-a>d"),
        format!("<x-a>{ROOT}b<x-b>{ROOT}<p>c<b>d</b></p><!--e--></template>f</x-b>g</template></x-a>h"),
        format!("<x-a>{ROOT}<p>b</p>--><p>c</p></template></x-a>d"),
        format!("<x-a>{ROOT}<table><tr><td>b</table>c</template>{ROOT}d</template></x-a>"),
        format!("<x-a>{ROOT}<b><p>b</b>c</p></template>d</b>e</x-a>"),
    ];
    let whole = |text: &str| dump_shadow(Document::parse_html_scripted(text, true).unwrap().root());
    for rest in &rests {
        for text in ["", "x", "<div>", "<b>", "<p>", "<ul><li>", "</body>", "<i><b><p>"] {
            // With the templates still held by the parse, and with none.
            for freed in [false, true] {
                let mut page = page("<body>", rest);
                if freed {
                    page.doc.clear_nursery();
                }
                page.writes(&[text]).ends();
                let whole = whole(&format!("<body><script>1</script>{text}{rest}"));
                assert_eq!(dump_shadow(page.doc.root()), whole, "{freed} {text:?} {rest}");
            }
        }
    }
    // The comment takes in the host, and what is behind the comment stands in the page.
    let mut page = page("<body>", &rests[2]);
    page.writes(&["<!--"]).ends();
    assert_eq!(dump_shadow(page.doc.root()), whole(&format!("<body><script>1</script><!--{}", rests[2])));
}

/// Only the template that became the root stands for it: not a second one, nor one that asks for no root.
#[test]
fn a_template_that_is_no_shadow_root_keeps_its_nodes() {
    const ROOT: &str = "<template shadowrootmode=open>";
    // `</b>` takes the second template out and puts it into another `<b>`, in the `<div>` that now stands behind the first.
    let mut page = page("<body>", &format!("<div>{ROOT}A</template>{ROOT}B</template></b>x</div>"));
    page.writes(&["<b>"]).ends();
    let tree = dump_shadow(page.doc.root());
    assert!(tree.ends_with("<b>() <div>#(\"A\")(<b>(<template>(\"B\")) \"x\"))))"), "{tree}");

    for attached in [false, true] {
        for freed in [false, true] {
            let rest = match attached {
                false => format!("<x-a>{ROOT}A</template>{ROOT}B</template>c</x-a>"),
                true => "<x-a><template shadowrootmode=no>B</template>c</x-a>".to_string(),
            };
            let mut page = self::page("<body>", &rest);
            let host = all(&page.doc).into_iter().find(|n| n.tag_name() == Some("x-a")).unwrap();
            if attached {
                let init = crate::ShadowRootInit { mode: crate::ShadowRootMode::Open, delegates_focus: false, manual_slot_assignment: false };
                page.doc.attach_shadow(&host, init).unwrap().append_child(page.doc.create_node(NodeType::Text("A".into())));
            }
            // A script takes out the template that is no root.
            host.first_child().unwrap().remove_from_parent();
            if freed {
                page.doc.clear_nursery();
                drop(crate::take_detached());
            }
            page.writes(&["<i>"]).ends();
            let tree = dump_shadow(page.doc.root());
            assert!(tree.ends_with("<i>(<x-a>#(\"A\")(\"c\")))))"), "{attached} {freed} {tree}");
        }
    }
}

/// An open element that a script took out holds the scripts behind it. (Templates: the recorded pages.)
#[test]
fn a_script_in_an_element_that_was_taken_out_is_not_in_the_document() {
    let mut page = page("<body>", "<script>2</script></div><script>3</script>");
    let level = page.writing.enter(page.script);
    page.writing.write("<div>");
    page.writing.go_on();
    let written = page.doc.body().unwrap().children()[1].clone();
    assert_eq!(written.tag_name(), Some("div"));
    written.remove_from_parent();
    page.writing.leave(level);
    assert!(page.writing.read_rest());
    let places: Vec<bool> = (0..2).map(|_| matches!(page.writing.go_on(), Stop::Script(_)) && page.writing.place_is_connected()).collect();
    assert_eq!(places, [false, true]);
}

/// A comment left open: the page has no such script any more, and says so.
#[test]
fn a_script_in_a_comment_is_swallowed() {
    let mut page = page("<body>", "<script>2</script>--><script>3</script>b");
    let scripts = scripts(&page.doc);
    page.writes(&["<!--"]);
    assert!(page.writing.read_rest());
    assert_eq!(page.writing.go_on(), Stop::Script(scripts[2]));
    page.writing.settle(false);
    assert!(page.writing.is_swallowed(scripts[1]) && !page.writing.is_swallowed(scripts[2]));
    assert!(page.doc.get_node(scripts[1]).is_none_or(|n| n.parent().is_none()));
    let level = page.writing.enter(scripts[2]);
    assert!(page.writing.write("<i>"));
    assert_eq!(page.writing.go_on(), Stop::Used);
    page.writing.leave(level);
    assert!(page.ends().ends_with("<script>(\"3\") <i>(\"b\")))"), "{}", dump(page.doc.root()));
}

/// Text behind a script that has to be fetched waits, and what that script writes goes before it.
#[test]
fn a_written_script_that_is_waited_for() {
    let mut page = page("<body>", "c");
    let level = page.writing.enter(page.script);
    assert!(page.writing.write("<script src=a></script><b>1"));
    let Stop::Script(first) = page.writing.go_on() else { panic!("no script") };
    page.writing.block(first);
    assert!(page.writing.write("</b>2"));
    assert_eq!(page.writing.go_on(), Stop::Used);
    assert_eq!(page.writing.unread(), "<b>1</b>2");
    page.writing.leave(level);
    let level = page.writing.enter(first);
    assert!(page.writing.write("<i>0</i>"));
    assert_eq!(page.writing.go_on(), Stop::Used);
    page.writing.leave(level);
    assert!(page.ends().ends_with("<script src=a>() <i>(\"0\") <b>(\"1\") \"2c\"))"), "{}", dump(page.doc.root()));
}

/// A script that is stopped in the middle of its writes: `leave` puts all that waits back in its order.
#[test]
fn scripts_that_never_leave() {
    let mut page = page("<body>", "c");
    let level = page.writing.enter(page.script);
    for n in ["1", "2", "3"] {
        assert!(page.writing.write(&format!("<script></script>{n}")));
        let Stop::Script(script) = page.writing.go_on() else { panic!("no script") };
        page.writing.enter(script);
    }
    page.writing.leave(level);
    assert!(page.ends().ends_with("\"321c\"))"), "{}", dump(page.doc.root()));
    assert!(!page.writing.has_place());
}

/// 21 writes inside each other, as in Chrome, and then none before the outermost is done.
#[test]
fn writes_inside_writes_have_an_end() {
    let mut page = page("<body>", "c");
    let level = page.writing.enter(page.script);
    let mut depth = 0;
    while page.writing.write("<script></script>") {
        depth += 1;
        let Stop::Script(script) = page.writing.go_on() else { panic!("no script") };
        page.writing.enter(script);
        assert!(depth < 100);
    }
    assert_eq!(depth, 21);
    page.writing.leave(level + 1);
    assert!(page.writing.write("x"));
}

/// Two scripts of the page write: the text is read again once, as far as each.
#[test]
fn a_later_script_writes_too() {
    let mut page = page("<body>", "a<script>2</script>b<script>3</script>c");
    let scripts = scripts(&page.doc);
    page.writes(&["1"]);
    assert!(!page.writing.read_rest());
    assert!(!page.writing.has_place() && !page.writing.write("no"));
    page.script = scripts[2];
    page.writes(&["3<p>"]);
    assert!(page.ends().ends_with("<script>(\"1\") \"1a\" <script>(\"2\") \"b\" <script>(\"3\") \"3\" <p>(\"c\")))"), "{}", dump(page.doc.root()));
}

/// What is done to the tree, for observers, and the nodes that came.
#[test]
fn changes_are_told() {
    let mut page = page("<body>", "c");
    let level = page.writing.enter(page.script);
    page.writing.write("");
    page.writing.watch(true);
    page.writing.write("<p>a<b>");
    page.writing.go_on();
    let (changes, arrived) = page.writing.take_changes();
    let made: Vec<usize> = changes.iter().map(|c| match c { Written::Node { node, .. } => *node, _ => 0 }).collect();
    assert_eq!((made.len(), &arrived[..]), (3, &made[..1]));
    let rest = page.doc.get_node(page.script).unwrap().parent().unwrap().last_child().unwrap().id.raw();
    assert_eq!(changes[0], Written::Node { parent: page.doc.body().unwrap().id.raw(), node: made[0], previous: Some(page.script.raw()), next: Some(rest) });
    page.writing.write("</b></p>");
    page.writing.write("d");
    page.writing.write("e");
    page.writing.go_on();
    page.writing.leave(level);
    let (changes, arrived) = page.writing.take_changes();
    assert_eq!((changes.len(), arrived.len()), (1, 1));
}

/// The text is kept for as long as a script can write, and no longer.
#[test]
fn the_text_is_let_go() {
    let mut page = page("<body>", "c");
    assert!(page.writing.kept() > 0);
    page.writing.end();
    assert_eq!(page.writing.kept(), 0);
    page.writing.enter(page.script);
    assert!(!page.writing.write("x"));
}

/// Many nodes before, behind and in what is written: the work grows with their number, not with its square.
#[test]
fn long_pages_take_no_longer_than_they_are_long() {
    let many = "<li>a".repeat(20_000);
    let mut page = page(&format!("<ul>{many}"), &format!("{many}</ul>"));
    let began = std::time::Instant::now();
    page.writes(&[&many, "<div>"]).ends();
    assert_eq!(all(&page.doc).iter().filter(|n| n.tag_name() == Some("li")).count(), 60_000);
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
}

/// As Chrome cuts it, so that many small writes do not copy all that was written before each time.
#[test]
fn long_text_is_cut_into_nodes() {
    let lengths = |writes: &[&str]| {
        let mut page = page("<body>", "<i>");
        page.writes(writes);
        let body = page.doc.body().unwrap();
        let texts = body.children().into_iter().filter_map(|n| match &n.node_type {
            NodeType::Text(text) => Some(text.encode_utf16().count()),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    assert_eq!(lengths(&["0123456\u{1f600}9"; 20_000]), [65_530, 65_530, 65_530, 3_410]);
    assert_eq!(lengths(&[&"x".repeat(60_000), &"x".repeat(10_000), &"x".repeat(200_000), "xxx"]), [60_000, 10_000, 65_536, 65_536, 65_536, 3_395]);
}

/// Each write to a text node makes it another `Rc`; the one before is not kept until the script is over.
#[test]
fn the_text_before_a_write_is_let_go() {
    let mut page = page("<body>", "<i>");
    page.writing.enter(scripts(&page.doc)[0]);
    let mut text = |more: &str| {
        page.writing.write(more);
        page.writing.go_on();
        Rc::downgrade(&page.doc.body().unwrap().children()[1])
    };
    let (first, second, third) = (text("a"), text("b"), text("c"));
    assert_eq!((first.upgrade().is_none(), second.upgrade().is_none()), (true, true));
    assert_eq!(third.upgrade().unwrap().text_content(), "abc");
}
