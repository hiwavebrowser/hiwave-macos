//! Tree construction, asserted on the walk of the finished tree.

mod support;

fn events_of(html: &str) -> Vec<String> {
    support::document(html).events()
}

#[test]
fn test_simple_document() {
    let html = "<html><head></head><body></body></html>";
    let result = events_of(html);
    
    assert!(result.contains(&"start:html".to_string()));
    assert!(result.contains(&"start:head".to_string()));
    assert!(result.contains(&"start:body".to_string()));
}

/// HTML §13.2.6.4.6 "after head", start tag `frameset`: insert the
/// element and switch to "in frameset". No body is implied, so the
/// frameset is a child of `html` (the document's body element, §3.1.3),
/// not of an implicit `<body>`.
#[test]
fn frameset_after_head_is_a_child_of_html_without_an_implied_body() {
    let html = "<html><head></head><frameset cols='*'><frame src='a'></frameset></html>";
    let result = events_of(html);
    assert!(
        !result.iter().any(|e| e == "start:body"),
        "a frameset document has no body: {:?}",
        result
    );
    let end_head = result.iter().position(|e| e == "end:head").expect("end:head");
    assert_eq!(result.get(end_head + 1).map(String::as_str), Some("start:frameset[cols=*]"));
    assert_eq!(result.get(end_head + 2).map(String::as_str), Some("start:frame[src=a]"));
}

#[test]
fn pre_drops_the_newline_right_after_its_start_tag_only() {
    // HTML §13.2.6.4.7: `<pre>\n`: the first LF is ignored; every later
    // one (and one after any other tag) is content.
    let tree = support::document("<pre>\nfirst\n\nthird\n</pre><div>\nx</div>");
    assert_eq!(tree.brief(), r#"html(head,body(pre("first\n\nthird\n"),div("\nx")))"#);
}

fn count(events: &[String], prefix: &str) -> usize {
    events.iter().filter(|e| e.starts_with(prefix)).count()
}

/// HTML §13.2.6.4.7 "in body", start tag `body`: a parse error; the
/// attributes go onto the existing body and NO element is created. A
/// nested second body kept the UA `margin: 8px` on gmail's sign-in page
/// (S11), pushing the page root to x=8.
#[test]
fn a_second_body_start_tag_creates_no_element() {
    let events = events_of("<body class=a><body class=b id=x>hello</body>");
    assert_eq!(count(&events, "start:body"), 1, "{:?}", events);
    let body = events.iter().position(|e| e.starts_with("start:body")).unwrap();
    assert_eq!(events[body], "start:body[class=a id=x]", "{:?}", events);
    // The text after the second tag lands in the one body.
    assert_eq!(events.get(body + 1).map(String::as_str), Some("text:hello"), "{:?}", events);
}

/// Same with the second body deep inside content and after `</body>`.
#[test]
fn a_second_body_start_tag_anywhere_creates_no_element() {
    for html in [
        "<html><head></head><body><div><p>a<body id=y>b</p></div></body></html>",
        "<html><body>a</body><body id=y>b</html>",
        "<body>a<table><tr><td><body id=y>b</td></tr></table>",
    ] {
        let events = events_of(html);
        assert_eq!(count(&events, "start:body"), 1, "{}: {:?}", html, events);
    }
}

/// HTML §13.2.6.4.7 "in body", start tag `html`: a parse error; the
/// attributes go onto the html element and no element is created. The
/// same rule is reached from "before head", "in head", "after head",
/// "after body" and "after after body".
#[test]
fn a_second_html_start_tag_creates_no_element() {
    for html in [
        "<html><body><html lang=en>x</body></html>",
        "<html><head><html lang=en></head><body>x</body></html>",
        "<html><html lang=en><head></head><body>x</body></html>",
        "<html><head></head><html lang=en><body>x</body></html>",
        "<html><body>x</body><html lang=en></html>",
        "<html><body>x</body></html><html lang=en>",
    ] {
        let events = events_of(html);
        assert_eq!(count(&events, "start:html"), 1, "{}: {:?}", html, events);
        assert_eq!(count(&events, "start:body"), 1, "{}: {:?}", html, events);
    }
}

/// "in frameset" and "after frameset" already route a start tag `html`
/// to "in body": it merges and creates nothing there either.
#[test]
fn a_second_html_start_tag_in_a_frameset_document_creates_no_element() {
    for html in [
        "<html><frameset><html lang=en><frame></frameset></html>",
        "<html><frameset></frameset><html lang=en></html>",
    ] {
        let events = events_of(html);
        assert_eq!(count(&events, "start:html"), 1, "{}: {:?}", html, events);
    }
}

#[test]
fn test_implicit_tags() {
    let html = "<p>Hello</p>";
    let result = events_of(html);
    
    // Should have implicit html, head, body
    assert!(result.contains(&"start:html".to_string()));
    assert!(result.contains(&"start:body".to_string()));
    assert!(result.contains(&"start:p".to_string()));
}

#[test]
fn test_doctype() {
    let html = "<!DOCTYPE html><html></html>";
    let result = events_of(html);
    
    assert!(result.contains(&"doctype:html".to_string()));
}

#[test]
fn test_nested_elements() {
    let html = "<div><span>text</span></div>";
    let result = events_of(html);
    
    assert!(result.contains(&"start:div".to_string()));
    assert!(result.contains(&"start:span".to_string()));
    assert!(result.contains(&"end:span".to_string()));
    assert!(result.contains(&"end:div".to_string()));
}

#[test]
fn test_void_elements() {
    let html = "<p>Line 1<br>Line 2</p>";
    let result = events_of(html);
    
    assert!(result.contains(&"start:br".to_string()));
    // br should not have an end tag
    assert!(!result.contains(&"end:br".to_string()));
}

#[test]
fn test_malformed_nesting() {
    let html = "<div><span></div></span>";
    let result = events_of(html);
    
    // Should recover gracefully
    assert!(!result.is_empty());
}

/// A raw-text element the "in head" rules opened from another mode
/// keeps its characters and its own end tag in every mode (the spec's
/// "text" insertion mode). Without the stack-depth guard, "in frameset"
/// dropped the text and ignored `</noframes>`, so the next `</frameset>`
/// closed the noframes and the frames landed inside it (#1120 / batch 76).
#[test]
fn noframes_in_a_frameset_keeps_its_text_and_end_tag() {
    let events = events_of(
        "<html><head></head><frameset cols='50%,50%'>\
         <noframes>Your browser does not support frames.</noframes>\
         <frame src='a.html'><frame src='b.html'></frameset></html>",
    );
    let start = events
        .iter()
        .position(|e| e == "start:noframes")
        .expect("noframes opens");
    assert_eq!(
        events.get(start + 1).map(String::as_str),
        Some("text:Your browser does not support frames."),
        "frameset mode must not drop noframes text: {:?}",
        events
    );
    assert_eq!(
        events.get(start + 2).map(String::as_str),
        Some("end:noframes"),
        "frameset mode must honour </noframes>: {:?}",
        events
    );
    let end = start + 2;
    assert_eq!(
        events.get(end + 1).map(String::as_str),
        Some("start:frame[src=a.html]"),
        "frames come after the closed noframes, not inside it: {:?}",
        events
    );
    let frames = events
        .iter()
        .filter(|e| e.starts_with("start:frame["))
        .count();
    assert_eq!(frames, 2, "{:?}", events);
    assert_eq!(count(&events, "end:noframes"), 1, "{:?}", events);
}

/// Same guard from "after frameset" and "after after frameset".
#[test]
fn noframes_after_a_frameset_keeps_its_text_and_end_tag() {
    for html in [
        "<html><frameset><frame src='a'></frameset><noframes>after <b>x</b></noframes></html>",
        "<html><frameset><frame src='a'></frameset></html><noframes>late</noframes>",
    ] {
        let events = events_of(html);
        let start = events
            .iter()
            .position(|e| e == "start:noframes")
            .unwrap_or_else(|| panic!("noframes opens in {html}: {events:?}"));
        let text = events.get(start + 1).map(String::as_str);
        assert!(
            text == Some("text:after <b>x</b>") || text == Some("text:late"),
            "noframes text kept ({html}): {:?}",
            events
        );
        assert_eq!(
            events.get(start + 2).map(String::as_str),
            Some("end:noframes"),
            "</noframes> kept ({html}): {:?}",
            events
        );
        // RAWTEXT: the `<b>` inside noframes is text, not an element.
        assert_eq!(count(&events, "start:b"), 0, "{html}: {:?}", events);
    }
}

/// A late `<style>` after `</head>` is put back into the head; its text
/// and end tag must stay with it. Without the guard the first character
/// implied a body inside the style (#1120 / earlier R1).
#[test]
fn a_style_after_head_keeps_its_text_and_end_tag_in_the_head() {
    let events = events_of(
        "<html><head><title>t</title></head><style>p{color:red}</style>\
         <body><p>x</p><div>d</div></body></html>",
    );
    assert!(
        events.iter().any(|e| e == "end:head"),
        "head still closes: {:?}",
        events
    );
    let style = events
        .iter()
        .position(|e| e == "start:style")
        .expect("style opens");
    assert_eq!(
        events.get(style + 1).map(String::as_str),
        Some("text:p{color:red}"),
        "style text must not imply a body: {:?}",
        events
    );
    assert_eq!(
        events.get(style + 2).map(String::as_str),
        Some("end:style"),
        "{:?}",
        events
    );
    // Body content is still body content.
    assert!(events.iter().any(|e| e == "start:p"), "{:?}", events);
    assert!(events.iter().any(|e| e == "start:div"), "{:?}", events);
}

/// `<noframes>` after `</head>` is the same raw-text path as `<style>`.
#[test]
fn a_noframes_after_head_keeps_its_text_in_the_head() {
    let events = events_of(
        "<html><head></head><noframes>n</noframes><body><p>x</p></body></html>",
    );
    let start = events
        .iter()
        .position(|e| e == "start:noframes")
        .expect("noframes");
    assert_eq!(
        events.get(start + 1).map(String::as_str),
        Some("text:n"),
        "{:?}",
        events
    );
    assert_eq!(
        events.get(start + 2).map(String::as_str),
        Some("end:noframes"),
        "{:?}",
        events
    );
}

/// Each `</b>` whose `<b>` is above a paragraph moves the paragraph's content
/// into a new `<b>`: that nests no deeper than anything else.
#[test]
fn end_tags_do_not_nest_a_paragraph_without_bound() {
    let open: String = (0..5000).map(|i| format!("<b id=b{i}>")).collect();
    let tree = support::document(&format!("{open}<p>x{}", "</b>".repeat(5000)));
    let (mut deepest, mut pending) = (0, vec![(0, 0)]);
    while let Some((node, depth)) = pending.pop() {
        deepest = deepest.max(depth);
        pending.extend(tree.nodes[node].children.iter().map(|c| (*c, depth + 1)));
    }
    assert!(deepest <= 1100, "{deepest} deep");
}

fn body_of(html: &str) -> String {
    let tree = support::document(&format!("<body>{html}"));
    tree.brief_of(tree.find("body").unwrap())
}

/// Chrome for Testing 148.0.7778.216 on the same markup.
#[test]
fn processing_instructions_as_chrome_148() {
    for (html, wanted) in [
        ("<?something>", "<?something >"),
        ("<?something good>", "<?something good>"),
        ("<?a$><?b$><?good?>", "<!--?a$-->,<!--?b$-->,<?good >"),
        ("<?hey   there?>", "<?hey there>"),
        ("<?hey?there>", "<?hey ?there>"),
        ("<?something ? >", "<?something ? >"),
        ("<?t d > ?>", "<?t d >,\" ?>\""),
        ("<?all-KINDS-of-CaSeS data>", "<?all-kinds-of-cases data>"),
        ("<?user_name data>", "<!--?user_name data-->"),
        ("<?xml version=1>", "<!--?xml version=1-->"),
        ("<?XML-stylesheet>", "<!--?XML-stylesheet-->"),
        ("<?1st>", "<!--?1st-->"),
        ("<?-a>", "<!--?-a-->"),
        ("<?lit$123456789$>", "<!--?lit$123456789$-->"),
        ("<?start", ""),
        ("<?start data", ""),
        ("<?", ""),
        ("<? ", "<!--? -->"),
        ("<?xml version", "<!--?xml version-->"),
        ("<table><tr><?something></tr></table>", "table(tbody(tr(<?something >)))"),
        ("<textarea><?something></textarea>", "textarea(\"<?something>\")"),
    ] {
        assert_eq!(body_of(html), wanted, "{html}");
    }
}

/// Where Chrome 148 is not the standard of today.
#[test]
fn cdata_and_search_as_chrome_148() {
    assert_eq!(body_of("<svg><![CDATA[x]]></svg>"), "svg(\"x\")");
    assert_eq!(body_of("<svg><title><![CDATA[x]]>"), "svg(title(<!--[CDATA[x]]-->))");
    assert_eq!(body_of("<math><mtext><![CDATA[x]]>"), "math(mtext(<!--[CDATA[x]]-->))");
    assert_eq!(body_of("<a><search>x</a>y"), "a(search(\"x\")),\"y\"");
    assert_eq!(support::fragment("<input><option>", "select").brief(), "input,option");
}

/// The copy of a formatting element has its attributes in the source's order.
#[test]
fn a_copied_formatting_element_keeps_the_order_of_its_attributes() {
    let tree = support::document("<p><b z=1 a=2 m=3>x</p>y");
    let orders: Vec<Vec<&str>> = tree
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            support::Kind::Element(name, _, attrs) if name == "b" => Some(attrs.iter().map(|a| a.0.as_str()).collect()),
            _ => None,
        })
        .collect();
    assert_eq!(orders, [["z", "a", "m"], ["z", "a", "m"]]);
}

/// Each text of the page, with the `href` of the link it is in.
fn links_of(html: &str) -> String {
    let tree = support::document(html);
    let link = |mut node: usize| loop {
        match &tree.nodes[node].kind {
            support::Kind::Element(name, _, attrs) if name == "a" => return attrs[0].1.clone(),
            _ => match tree.nodes[node].parent {
                Some(parent) => node = parent,
                None => return "-".to_string(),
            },
        }
    };
    let mut texts = Vec::new();
    let mut todo = vec![0];
    while let Some(node) = todo.pop() {
        if let support::Kind::Text(data) = &tree.nodes[node].kind {
            texts.push(format!("{data}:{}", link(node)));
        }
        todo.extend(tree.nodes[node].children.iter().rev());
    }
    texts.join(" ")
}

/// After its eight passes the adoption agency leaves a copy of the first link
/// open in the list, and only the first link itself is taken off it. Chrome
/// for Testing 148.0.7778.216 on the same markup.
#[test]
fn a_second_link_leaves_the_copy_of_the_first_listed() {
    let mut wrong = Vec::new();
    for (html, wanted) in [
        (
            "<a href=1>o<div*7><a href=2>in</a>t</div>t</div>t</div>t</div>t</div>t</div>t</div>t",
            "o:1 in:2 t:- t:- t:- t:- t:- t:- t:- t:-",
        ),
        (
            "<a href=1>o<div*8><a href=2>in</a>t</div>t</div>t</div>t</div>t</div>t</div>t</div>t</div>t",
            "o:1 in:2 t:1 t:1 t:1 t:1 t:1 t:1 t:1 t:1 t:1",
        ),
        (
            "<a href=1>o<div*9><a href=2>in</a>t</div>t</div>t</div>t</div>t</div>t</div>t</div>t</div>t</div>t",
            "o:1 in:2 t:1 t:1 t:1 t:1 t:1 t:1 t:1 t:1 t:1 t:1",
        ),
        (
            "<a href=1>o<div*8><a href=2>in</div>t</div>t</div>t<a href=3>in</a>t</div>t</div>t</a>t",
            "o:1 in:2 t:2 t:2 t:2 in:3 t:1 t:1 t:1 t:-",
        ),
        ("<a href=1>o<b>p<div*8><a href=2>in</a>t</div>t</b>t</div>t</div>t", "o:1 p:1 in:2 t:1 t:1 t:1 t:1 t:1"),
        ("<a href=1>o<div*17><a href=2>in</a>t<a href=3>in</a>t</div>t</div>t</div>t", "o:1 in:2 t:1 in:3 t:1 t:1 t:1 t:1"),
        ("<a href=1>o<div*8></a>t</div>t</div>t<a href=2>in</a>t</div>t", "o:1 t:1 t:1 t:1 in:2 t:- t:-"),
    ] {
        let (before, rest) = html.split_once("<div*").unwrap();
        let (count, after) = rest.split_once('>').unwrap();
        let got = links_of(&(before.to_string() + &"<div>".repeat(count.parse().unwrap()) + after));
        if got != wanted {
            wrong.push(format!("{html}\n  {got}\n  {wanted}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
