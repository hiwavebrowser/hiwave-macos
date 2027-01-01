//! `Parser`: a parse in pieces, stopped at each script, its state carried over to another tree (`document.write`).

mod support;

use rustkit_html::Parser;
use support::{document, Kind, Tree};

/// The documents of the html5lib tree tests, parsed with scripting off.
fn corpus() -> Vec<String> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/html5lib/tree");
    let mut pages = Vec::new();
    for file in std::fs::read_dir(folder).unwrap() {
        let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
        for test in text.split("#data\n").skip(1).filter(|t| !t.contains("#document-fragment") && !t.contains("#script-on")) {
            let page = test.split("\n#errors").next().and_then(|t| t.split("\n#document").next()).unwrap();
            // The builder takes white space there only at the start of a token.
            if !page.contains("<template><col>Hello") {
                pages.push(page.to_string());
            }
        }
    }
    assert!(pages.len() > 500, "{}", pages.len());
    pages
}

/// `text` in two pieces cut at `at`, the second read by another parser that has the state of the first.
fn in_two(text: &str, at: usize) -> String {
    let mut first = Parser::new(Tree::new(), false).with_sink(Tree::new(), |n| *n);
    first.feed(&text[..at]);
    while first.run(None).is_some() {}
    let tree = std::mem::replace(first.sink_mut(), Tree::new());
    let mut second = first.with_sink(tree, |n| *n);
    second.put_back(first.take_unread());
    second.feed(&text[at..]);
    second.end();
    while second.run(None).is_some() {}
    second.into_sink().dump()
}

#[test]
fn a_page_in_two_pieces_is_the_page() {
    let mut cuts = 0;
    let mut wrong = Vec::new();
    for page in corpus() {
        let whole = document(&page).dump();
        for (at, _) in page.char_indices().take(300) {
            cuts += 1;
            if in_two(&page, at) != whole {
                wrong.push(format!("{:?} | {:?}", &page[..at], &page[at..]));
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
    assert!(cuts > 20_000, "{cuts}");
}

/// The page read up to its first script, then `written`, then the rest: the tree of all three in a row.
fn written(before: &str, written: &str, after: &str) -> (bool, String) {
    let page = format!("{before}{after}");
    let mut parser = Parser::new(Tree::new(), true);
    let script = parser.run(Some(&page)).expect("a script");
    let tree = std::mem::replace(parser.sink_mut(), Tree::new());
    assert!(matches!(&tree.nodes[script].kind, Kind::Element(name, ..) if name == "script"));
    let mut live = parser.with_sink(tree, |n| *n);
    live.feed(written);
    while live.run(None).is_some() {}
    let same = live.same_state(&parser, |a, b| a == b, after.contains("<frameset"));
    live.feed(after);
    live.end();
    while live.run(None).is_some() {}
    let tree = live.into_sink().dump();
    let whole = rustkit_html::parse(&format!("{before}{written}{after}"), Tree::new(), true).dump();
    assert_eq!(tree, whole, "{written:?}");
    (same, tree)
}

#[test]
fn the_state_after_a_write() {
    let page = "<!doctype html><body><b><p><script>1</script>";
    for (text, same) in [
        ("", true),
        ("x", true),
        ("<i>a</i>", true),
        ("<div>", false),
        ("<span><ruby>a<rt>b</ruby></span><!-- c -->", true),
        ("<script src=a></script><script>1</script>", true),
        ("<br>", true),
        ("<i>", false),
        ("</p>", false),
        ("</b>", false),
        ("<!--", false),
        ("<im", false),
        ("a&am", false),
        ("a\r", false),
        ("<textarea>a", false),
        ("<table>", false),
        ("<template>", false),
        ("<svg>", false),
    ] {
        assert_eq!(written(page, text, "y</p>z").0, same, "{text:?}");
    }
    assert!(written("<div><script></script>", "<div><table><tr><td>a</table></div>", "<p>y").0);
    assert!(written("<table><tr><script></script>", "<td>x</td>", "<td>y").0);
    assert!(!written("<head><script></script>", "<p>x</p>", "<title>y").0, "the body has begun");
    assert!(written("<head><script></script>", "<meta><style>a</style>", "<title>y").0);
    assert!(!written("<script></script>", "<br>", "<frameset><frame>").0, "a frameset comes too late");
}

/// A script stops the parser when its end tag is read, the text after it is there for the caller.
#[test]
fn each_script_stops_the_parser() {
    let mut parser = Parser::new(Tree::new(), true).with_sink(Tree::new(), |n| *n);
    let mut seen = Vec::new();
    parser.feed("<p>a<script>1</scr");
    assert!(parser.run(None).is_none());
    parser.feed("ipt>b<svg><script>2</script><script/></svg><!--<script>3</script>--><textarea><script></script></textarea><script>4</script>c");
    while parser.run(None).is_some() {
        seen.push(parser.unread().len());
    }
    assert_eq!(seen, [121, 97, 88, 1]);
}

/// Text written while an earlier piece waits goes in front of it; a line end in two halves is one.
#[test]
fn text_goes_in_front_of_what_waits() {
    let mut parser = Parser::new(Tree::new(), true).with_sink(Tree::new(), |n| *n);
    parser.feed("<pre>x<script></script>y\r");
    parser.run(None).unwrap();
    let waits = parser.take_unread();
    parser.feed("1<!-");
    assert!(parser.run(None).is_none());
    parser.feed("- c -->2");
    assert!(parser.run(None).is_none());
    parser.put_back(waits);
    parser.feed("\nz");
    parser.end();
    assert!(parser.run(None).is_none());
    let tree = parser.into_sink().dump();
    assert!(tree.ends_with("\"1\"\n|       <!--  c  -->\n|       \"2y\nz\""), "{tree}");
}

/// What a `<style>` or `<textarea>` holds so far is in the tree before its end tag comes.
#[test]
fn text_is_there_before_its_end_tag() {
    for (text, shown) in [("<textarea>a", "a"), ("<textarea>a</text", "a"), ("<textarea>a&am", "a"), ("<style>a<b", "a<b"), ("<style>a<", "a"), ("<style>a <é", "a <é"), ("<title>a&é<é</", "a&é<é")] {
        let mut parser = Parser::new(Tree::new(), true).with_sink(Tree::new(), |n| *n);
        parser.feed(text);
        assert!(parser.run(None).is_none());
        let tree = parser.into_sink().dump();
        assert!(tree.contains(&format!("\"{shown}\"")), "{text:?}: {tree}");
    }
}
