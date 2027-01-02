//! The SVG reader answers however deeply a document nests its containers, on a thread with a small stack
//! (images are read on the network runtime's workers). Runs in `cargo test -p rustkit-svg`.

use rustkit_svg::{SvgDocument, SvgElement};

fn nested_groups(n: usize) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">{}<rect width=\"10\" height=\"10\"/>{}</svg>",
        "<g>".repeat(n),
        "</g>".repeat(n)
    )
}

fn parses_on_a_small_stack(svg: String) -> bool {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || SvgDocument::parse(&svg).is_ok())
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn containers_nested_at_a_sane_depth_are_read() {
    assert!(parses_on_a_small_stack(nested_groups(40)));
}

#[test]
fn deeply_nested_containers_get_an_answer() {
    // About 15 KB of `<g>`, with and without the closing tags: an answer, not the end of the process.
    let _ = parses_on_a_small_stack(nested_groups(5_000));
    let _ = parses_on_a_small_stack(format!("<svg>{}", "<g>".repeat(5_000)));
}

/// `chain` groups, each holding `inner` nested groups and then a `use` of the next one; the last holds a rect.
fn chained_uses(chain: usize, inner: usize) -> String {
    let mut defs = String::new();
    for i in 0..chain {
        let body = if i + 1 < chain { format!("<use href=\"#c{}\"/>", i + 1) } else { "<rect width=\"1\" height=\"1\"/>".into() };
        defs.push_str(&format!("<g id=\"c{i}\">{}{body}{}</g>", "<g>".repeat(inner), "</g>".repeat(inner)));
    }
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs>{defs}</defs><use href=\"#c0\"/></svg>")
}

/// How deep the tree nests, through groups and the instances of `use`; counted without a call per level.
fn tree_depth(root: &SvgElement) -> usize {
    let (mut deepest, mut todo) = (0, vec![(root, 1usize)]);
    while let Some((element, depth)) = todo.pop() {
        deepest = deepest.max(depth);
        match element {
            SvgElement::Group(g) => todo.extend(g.children.iter().map(|c| (c, depth + 1))),
            SvgElement::Use(u) => todo.extend(u.instance.iter().map(|i| (&**i, depth + 1))),
            _ => {}
        }
    }
    deepest
}

#[test]
fn a_use_within_the_depth_bound_is_instantiated() {
    // Three groups, a use at the bottom of each: the rect at the end of the chain is reached.
    let doc = SvgDocument::parse(&chained_uses(3, 3)).unwrap();
    let (mut rects, mut todo) = (0, vec![&doc.root]);
    while let Some(element) = todo.pop() {
        match element {
            SvgElement::Group(g) => todo.extend(g.children.iter()),
            SvgElement::Use(u) => todo.extend(u.instance.iter().map(|i| &**i)),
            SvgElement::Rect(_) => rects += 1,
            _ => {}
        }
    }
    assert!(rects >= 1, "the rect at the end of the chain");
}

#[test]
fn uses_nested_through_deep_groups_share_the_depth_bound() {
    // Each link of the chain is within the bound for containers and the chain is within the bound for uses;
    // together they nested 32 x 60 levels deep, and every pass over the tree takes a call per level.
    let depth = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| SvgDocument::parse(&chained_uses(32, 60)).map(|doc| tree_depth(&doc.root)).unwrap_or(0))
        .unwrap()
        .join()
        .unwrap();
    assert!(depth <= 200, "the tree is {depth} levels deep");
}

#[test]
fn a_hex_colour_that_is_not_ascii_is_no_colour() {
    // Three and six bytes after `#` that are not three and six characters.
    for fill in ["#\u{e9}1", "#\u{e9}\u{e9}\u{e9}", "#1\u{20ac}23"] {
        let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\" fill=\"{fill}\"/></svg>");
        assert!(SvgDocument::parse(&svg).is_ok(), "{fill:?}");
    }
}
