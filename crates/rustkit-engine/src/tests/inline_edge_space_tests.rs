//! INLINE-EDGE-SPACES: a space at the edge of an inline box separates it from what is beside it
//! (css-text-3 §4.1.1). `<span>by </span>name` read "byname".
//!
//! `tools/parity_oracle/inline_edge_space_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 answers. Each page sets the markup (`#a`) beside the plain text it should read
//! as (`#b`): the answer is how many spaces wider `#a` is, its lines, and the first letter that is
//! elsewhere (`grid_flexible_row_log.mjs --file inline_edge_space_cases.json --write`).

use super::*;
use crate::hover_restyle_tests::{hover, last_miss, skipped};

fn engine_with(page: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(view, page).expect("load_html");
    (engine, view)
}

fn js(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let got = engine.execute_script(view, script).expect("script");
    got.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
}

#[test]
fn spaces_at_the_edges_of_inlines_are_where_chrome_has_them() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/inline_edge_space_cases.json"))
            .expect("case file");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let (name, chrome) = (case["name"].as_str().unwrap(), case["chrome_boxes"].as_str().unwrap());
        let (mut engine, view) = engine_with(case["html"].as_str().unwrap());
        let got = js(&mut engine, view, data["expr"].as_str().unwrap());
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

const PAGE: &str = "<!doctype html><style>body{margin:0;font:16px/20px Arial}p{margin:0}\
    .q::before{content:'z '}.pre{white-space:pre}.none{display:none}.box{display:inline-block}\
    .out{position:absolute}.left{float:left}</style>\
    <p><a id=a>\n one\n </a> <a id=b>two </a><a id=c> three</a>four<a id=d> </a><b id=e>five</b> </p>\
    <p>six <span id=f>seven </span><i id=g><u id=h> eight </u></i>nine <s id=i>ten</s> eleven</p>\
    <p>twelve <span id=j><em id=k> thirteen</em> </span></p>";

/// Where every letter is.
const LETTERS: &str = "(function () { var w = document.createTreeWalker(document.body, 4), g = document.createRange(), n, o = [];\
    while (n = w.nextNode()) for (var i = 0; i < n.data.length; i++) if (!/\\s/.test(n.data.charAt(i))) {\
    g.setStart(n, i); g.setEnd(n, i + 1); var r = g.getBoundingClientRect();\
    o.push(n.data.charAt(i) + Math.round(r.left * 10) + ',' + Math.round(r.top)); } return o.join(' '); })()";

/// Each write restyles or refills one inline of a laid-out page. The spaces around it are then
/// where a page loaded with that markup has them, and no splice differs from a full build.
#[test]
fn a_restyled_inline_has_the_spaces_a_fresh_page_has() {
    let writes = [
        "a.style.color='red'", "a.style.fontWeight='bold'", "b.style.color='red'", "c.style.padding='3px'",
        "d.style.color='red'", "d.style.padding='2px'", "d.style.padding=''", "e.style.letterSpacing='2px'",
        "a.className='q'", "a.className=''", "c.className='pre'", "c.className=''", "f.className='pre'",
        "f.style.fontSize='20px'", "h.style.fontWeight='bold'", "h.className='pre'", "g.className='q'", "h.className=''",
        "i.className='out'", "i.className=''", "i.className='left'", "i.className=''", "i.className='box'", "i.className=''",
        "e.className='none'", "e.className=''", "b.textContent='two'", "b.textContent='two '", "b.textContent=' '",
        "b.textContent=''", "b.textContent=' two '", "c.textContent='three'", "k.style.fontWeight='bold'",
        "k.className='pre'", "j.style.fontSize='20px'", "k.className=''", "k.textContent=' '", "k.textContent='x '",
    ];
    set_retained_styles_for_test(Some(RetainedStyles::BoxesVerify));
    let differences = splice_mismatches_for_test();
    let (mut engine, view) = engine_with(PAGE);
    // The first write keeps the box tree that the later ones build into.
    js(&mut engine, view, "document.getElementById('i').style.color='blue';1");
    let mut wrong = Vec::new();
    for write in writes {
        js(&mut engine, view, &format!("document.getElementById('{}'){};1", &write[..1], &write[1..]));
        let got = js(&mut engine, view, LETTERS);
        let markup = engine.execute_script(view, "encodeURIComponent(document.documentElement.outerHTML)").expect("script");
        let markup = markup.trim_start_matches("String(\"").trim_end_matches("\")").to_string();
        let (mut fresh, fresh_view) = engine_with("<!doctype html><body></body>");
        // Written as markup, so that both pages hold the same elements and texts.
        js(&mut fresh, fresh_view, &format!("document.documentElement.innerHTML=decodeURIComponent('{}').replace(/^<html[^>]*>|<\\/html>$/g,'');1", markup.replace('\'', "%27")));
        let want = js(&mut fresh, fresh_view, LETTERS);
        if got != want {
            wrong.push(format!("{write}:\n  restyled {got}\n  fresh    {want}"));
        }
    }
    set_retained_styles_for_test(None);
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), writes.len(), wrong.join("\n"));
    assert_eq!(splice_mismatches_for_test() - differences, 0, "no splice differs from a full build");
}

/// A link is often written with line breaks inside its tags. Its hover colour stays a repaint.
#[test]
fn a_hover_over_a_link_with_spaces_at_its_edges_skips_layout() {
    for link in ["\n one\n ", " <img width=20 height=20> ", "<i> </i>one <b> two </b> "] {
        let (mut engine, view) = engine_with(&format!(
            "<!doctype html><style>body{{margin:0;font:16px/20px Arial}}a:hover{{color:red}}</style>\
             <p style='margin:0'><a href='/x'>{link}</a></p><p>next</p>"
        ));
        hover(&mut engine, view, (8.0, 10.0));
        assert_eq!(skipped(&engine, view), 1, "{link:?}: {}", last_miss());
    }
}

/// A colour written by script to such a link is a repaint too: the box tree is not laid out again.
#[test]
fn a_colour_written_to_a_link_with_spaces_at_its_edges_skips_layout() {
    let (mut engine, view) = engine_with(PAGE);
    js(&mut engine, view, "document.getElementById('a').style.color='blue';1");
    for id in ["a", "b", "c", "f", "h", "k"] {
        let before = skipped(&engine, view);
        js(&mut engine, view, &format!("document.getElementById('{id}').style.color='red';1"));
        assert_eq!(skipped(&engine, view), before + 1, "{id}: {}", last_miss());
    }
}

/// An inline that held only a space has no box, but script reads its style: a restyle of what is
/// around it, by script or by the pointer, does not leave it at the old one.
#[test]
fn the_style_of_an_inline_dropped_with_its_space_follows_a_restyle() {
    let (mut engine, view) = engine_with(
        "<!doctype html><style>body{margin:0;font:16px/20px Arial}p{margin:0}a:hover{color:rgb(4, 5, 6)}</style>\
         <p>x <a id=a href='/x'><i id=z> </i>long link text</a></p><p id=q>next</p>",
    );
    let colour = "getComputedStyle(document.getElementById('z')).color";
    js(&mut engine, view, "document.getElementById('q').style.color='blue';1");
    for (write, want) in [("rgb(1, 2, 3)", "rgb(1, 2, 3)"), ("rgb(7, 8, 9)", "rgb(7, 8, 9)")] {
        js(&mut engine, view, &format!("document.getElementById('a').style.color='{write}';1"));
        assert_eq!(js(&mut engine, view, colour), want, "written by script");
    }
    js(&mut engine, view, "document.getElementById('a').style.color='';1");
    hover(&mut engine, view, (40.0, 10.0));
    assert_eq!(js(&mut engine, view, colour), "rgb(4, 5, 6)", "hovered");
}

/// A line laid out at two widths in turn, wrapped at the narrower one: in a flex row that a wrapper
/// with a percentage height has laid out twice. A link that starts with the space of the wrap costs no
/// more layouts than one after a text that ends with it. The layout memo (checked: each reuse is laid
/// out again and compared) leaves its letters in place.
#[test]
fn a_link_that_wraps_at_its_own_space_is_laid_out_no_more_often() {
    use rustkit_layout::layout_memo::{set_memo_min_subtree, set_memo_mode, MemoMode};
    set_memo_min_subtree(Some(1));
    for align in ["left", "center", "right"] {
        for depth in [1, 4] {
            let laid = |line: &str, mode: MemoMode| {
                let (open, close) = (
                    "<div style='display:flex;height:300px'><div style='flex:1'><div style='height:100%'>".repeat(depth),
                    "</div></div></div>".repeat(depth),
                );
                let page = format!(
                    "<!doctype html><style>body{{margin:0;font:16px/20px Arial;text-align:{align}}}</style><div style='width:100px'>{open}\
                     <div style='display:flex'><div style='flex:1'>{line}</div><div style='flex:1'>x</div></div>{close}</div>"
                );
                set_memo_mode(Some(mode));
                rustkit_layout::take_layout_visits();
                let (mut engine, view) = engine_with(&page);
                let visits = rustkit_layout::take_layout_visits();
                (js(&mut engine, view, LETTERS), visits)
            };
            let (own, before) = ("<a>aaaa</a><a> bbbb</a>", "<a>aaaa </a><a>bbbb</a>");
            let ((letters, visits), (_, most)) = (laid(own, MemoMode::On), laid(before, MemoMode::On));
            assert!(visits <= most, "{align}, {depth} levels: {visits} layouts for {most}");
            assert_eq!(letters, laid(own, MemoMode::Off).0, "{align}, {depth} levels");
            assert_eq!(letters, laid(own, MemoMode::Verify).0, "{align}, {depth} levels");
        }
    }
    set_memo_mode(None);
    set_memo_min_subtree(None);
}

/// A parent with thousands of blocks, white space between them, and inline boxes that hold only a
/// space and a box out of the flow: that box takes the place of its inline, unless the inline is
/// positioned, and everything keeps its order.
#[test]
fn spaces_between_thousands_of_blocks_go_and_the_rest_keeps_its_order() {
    const INLINE: usize = 100_000;
    const OUT: usize = 200_000;
    let boxed = |box_type: BoxType, display: rustkit_css::Display, id: usize, children: Vec<LayoutBox>| {
        let mut style = ComputedStyle::new();
        style.display = display;
        let mut b = LayoutBox::new(box_type, style);
        (b.node_id, b.children) = (Some(id), children);
        b
    };
    let space = || LayoutBox::new(BoxType::Text(" ".into()), ComputedStyle::new());
    let (mut children, mut stay, mut go) = (Vec::new(), Vec::new(), Vec::new());
    for id in 1..=4_000 {
        children.push(space());
        children.push(boxed(BoxType::Block, rustkit_css::Display::Block, id, Vec::new()));
        children.push(space());
        stay.push(id);
        if id % 3 == 0 {
            continue;
        }
        let mut out = boxed(BoxType::Block, rustkit_css::Display::Block, OUT + id, Vec::new());
        out.position = rustkit_layout::Position::Absolute;
        out.style.position = rustkit_css::Position::Absolute;
        let mut inline = boxed(BoxType::Inline, rustkit_css::Display::Inline, INLINE + id, vec![space(), out]);
        if id % 3 == 1 {
            stay.push(OUT + id);
            go.push(INLINE + id);
        } else {
            inline.position = rustkit_layout::Position::Relative;
            inline.style.position = rustkit_css::Position::Relative;
            stay.push(INLINE + id);
        }
        children.push(inline);
    }
    let mut parent = boxed(BoxType::Block, rustkit_css::Display::Block, 0, children);
    let dropped = crate::edge_spaces::settle(&mut parent);
    let ids = |boxes: &[LayoutBox]| boxes.iter().map(|b| b.node_id.unwrap_or(0)).collect::<Vec<_>>();
    assert_eq!(ids(&parent.children), stay);
    assert_eq!(ids(&dropped), go);
    for b in parent.children.iter().filter(|b| matches!(b.box_type, BoxType::Inline)) {
        assert_eq!(ids(&b.children), [b.node_id.unwrap_or(0) - INLINE + OUT], "a positioned inline keeps its box");
    }
}
