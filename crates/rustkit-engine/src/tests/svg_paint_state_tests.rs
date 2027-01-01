//! CH2.E19: `:hover`, `:active`, `:focus-within` and `:checked ~` on the
//! author rules that colour inline svg. The svg paint pass
//! (`cache_svg_paint_styles`) matched every rule against the DOM's own
//! attributes, with no pointer, focus or checkedness state, so
//! `button:hover svg path { fill: red }` never turned the icon red: the
//! RustKit chrome's toolbar icons kept their resting colour under the
//! pointer.
//!
//! Oracle (Chromium 143.0.7499.4, headless), on the page below: every path
//! is `rgb(0, 0, 0)` at rest; `#b1:hover` makes p1 `rgb(255, 0, 0)` and
//! leaving reverts it; focusing `#i` makes p2 `rgb(0, 128, 0)` and a blur
//! reverts it; checking `#cb` makes p3 `rgb(0, 0, 255)`; pressing `#b2`
//! makes p4 `rgb(255, 165, 0)`.
//!
//! A hover that changes only svg paint takes the pointer restyle's short
//! path (no layout), and paints what a full relayout paints.

use super::*;
use rustkit_layout::DisplayCommand;

const PAGE: &str = concat!(
    "<!doctype html><style>body{margin:0}",
    "button{display:block;width:60px;height:40px;padding:0;border:0;margin:0}",
    "svg path{fill:rgb(0,0,0)}",
    "#b1:hover svg path{fill:rgb(255,0,0)}",
    "#w:focus-within svg path{fill:rgb(0,128,0)}",
    "#cb:checked ~ label svg path{fill:rgb(0,0,255)}",
    "#b2:active svg path{fill:rgb(255,165,0)}",
    "</style>",
    "<button id=b1><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></button>",
    "<div id=w><input id=i><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></div>",
    "<input type=checkbox id=cb><label for=cb><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></label>",
    "<button id=b2><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></button>",
);

/// Inside `#b1`, and below everything.
const ON_B1: (f32, f32) = (30.0, 20.0);
const NOWHERE: (f32, f32) = (390.0, 290.0);

const BLACK: (u8, u8, u8) = (0, 0, 0);
const RED: (u8, u8, u8) = (255, 0, 0);
const GREEN: (u8, u8, u8) = (0, 128, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const ORANGE: (u8, u8, u8) = (255, 165, 0);

fn page(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, html).expect("load_html");
    (engine, view)
}

/// The fill colours the display list paints, in order, without the
/// page's own backgrounds: the svg paths' (each path a 20x20 square).
fn path_fills(engine: &Engine, view: EngineViewId) -> Vec<(u8, u8, u8)> {
    let list = engine.views[&view].display_list.as_ref().expect("a display list");
    let mut out = Vec::new();
    for c in &list.commands {
        let color = match c {
            DisplayCommand::FillPath { paint: rustkit_layout::PathPaint::Color(color), .. } => color,
            DisplayCommand::FillRect { color, rect } if rect.width == 20.0 && rect.height == 20.0 => color,
            DisplayCommand::SolidColor(color, rect) if rect.width == 20.0 && rect.height == 20.0 => color,
            _ => continue,
        };
        out.push((color.r, color.g, color.b));
    }
    out
}

fn skipped(engine: &Engine, view: EngineViewId) -> u32 {
    engine.relayout_stats(view).expect("view").layouts_skipped
}

fn list(engine: &Engine, view: EngineViewId) -> String {
    format!("{:?}", engine.views[&view].display_list.as_ref().expect("list").commands)
}

fn list_by_a_full_relayout(engine: &mut Engine, view: EngineViewId) -> String {
    engine.relayout(view).expect("relayout");
    list(engine, view)
}

#[test]
fn every_icon_is_black_at_rest() {
    let (engine, view) = page(PAGE);
    assert_eq!(path_fills(&engine, view), vec![BLACK; 4]);
}

/// `button:hover svg path`: red under the pointer, black again after.
#[test]
fn a_hover_rule_colours_the_icon_and_reverts() {
    let (mut engine, view) = page(PAGE);
    crate::hover_restyle_tests::hover(&mut engine, view, ON_B1);
    assert_eq!(path_fills(&engine, view), vec![RED, BLACK, BLACK, BLACK], "hovered");
    crate::hover_restyle_tests::hover(&mut engine, view, NOWHERE);
    assert_eq!(path_fills(&engine, view), vec![BLACK; 4], "left");
}

/// Only the custom property's selector mentions hover. Cached paint must
/// still follow that selector when the pointer enters and leaves.
#[test]
fn a_hovered_ancestor_changes_the_variable_used_by_a_paint_rule() {
    let html = PAGE.replace(
        "#b1:hover svg path{fill:rgb(255,0,0)}",
        "#b1:hover{--ink:red} #b1 svg path{fill:var(--ink,black)}",
    );
    let (mut engine, view) = page(&html);
    assert_eq!(path_fills(&engine, view), vec![BLACK; 4]);
    crate::hover_restyle_tests::hover(&mut engine, view, ON_B1);
    assert_eq!(path_fills(&engine, view), vec![RED, BLACK, BLACK, BLACK]);
    crate::hover_restyle_tests::hover(&mut engine, view, NOWHERE);
    assert_eq!(path_fills(&engine, view), vec![BLACK; 4]);
}

/// The hover that changes only the icon's colour is a paint-only restyle:
/// the layout is skipped (no miss to a full relayout), and the frame is
/// the one a full relayout paints.
#[test]
fn an_icon_hover_takes_the_short_restyle_path() {
    let (mut engine, view) = page(PAGE);
    let skip0 = skipped(&engine, view);
    crate::hover_restyle_tests::hover(&mut engine, view, ON_B1);
    assert_eq!(path_fills(&engine, view)[0], RED, "the hover coloured the icon");
    assert_eq!(skipped(&engine, view), skip0 + 1, "the hover skipped layout");
    let painted = list(&engine, view);
    assert_eq!(painted, list_by_a_full_relayout(&mut engine, view));
    let skip1 = skipped(&engine, view);
    crate::hover_restyle_tests::hover(&mut engine, view, NOWHERE);
    assert_eq!(skipped(&engine, view), skip1 + 1, "leaving skipped layout");
    let painted = list(&engine, view);
    assert_eq!(painted, list_by_a_full_relayout(&mut engine, view));
}

/// `:focus-within svg path`: green while the input has focus.
#[test]
fn a_focus_within_rule_colours_the_icon() {
    let (mut engine, view) = page(PAGE);
    engine.execute_script(view, "document.getElementById('i').focus()").unwrap();
    engine.relayout(view).expect("relayout");
    assert_eq!(path_fills(&engine, view), vec![BLACK, GREEN, BLACK, BLACK], "focused");
    engine.execute_script(view, "document.getElementById('i').blur()").unwrap();
    engine.relayout(view).expect("relayout");
    assert_eq!(path_fills(&engine, view), vec![BLACK; 4], "blurred");
}

/// `:checked ~ label svg path`: blue once the box is checked by script.
#[test]
fn a_checked_sibling_rule_colours_the_icon() {
    let (mut engine, view) = page(PAGE);
    engine.execute_script(view, "document.getElementById('cb').checked = true").unwrap();
    engine.relayout(view).expect("relayout");
    assert_eq!(path_fills(&engine, view), vec![BLACK, BLACK, BLUE, BLACK]);
}

/// `:active svg path`: orange while the button is pressed.
#[test]
fn an_active_rule_colours_the_icon_while_pressed() {
    let (mut engine, view) = page(PAGE);
    let at = {
        // #b2 is the last block: below the label's line.
        let layout = engine.views[&view].layout.clone().expect("layout");
        fn find(b: &LayoutBox, tag: &str, id: &str) -> Option<(f32, f32)> {
            if b.identity.as_ref().is_some_and(|i| i.tag == tag && i.selector.ends_with(id)) {
                return Some((b.dimensions.content.x + 5.0, b.dimensions.content.y + 5.0));
            }
            b.children.iter().find_map(|c| find(c, tag, id))
        }
        find(&layout, "button", "#b2").expect("the second button")
    };
    engine.mouse_move_at_point(view, at.0, at.1);
    engine.mouse_down_at_point(view, at.0, at.1);
    assert_eq!(path_fills(&engine, view), vec![BLACK, BLACK, BLACK, ORANGE], "pressed");
    engine.click_at_point(view, at.0, at.1);
}

/// HOVER-FULL-REBUILD: the svg paint map of a page whose paint rules read
/// siblings (`:checked ~`, so no per-element memo) was recomputed for
/// every svg element of the page on each hover, three times per pointer
/// restyle (the pre-pass and the two restyle builds): 55 ms a time on
/// ebay's 79 icons and 311 paint rules. With the DOM unchanged, only the
/// elements under one whose state marks changed (or under a later sibling
/// of one, for `~` and `+`) can take another paint.
#[test]
fn a_hover_recomputes_the_paint_of_the_icons_under_the_hovered_element_only() {
    let icons: String = (0..30)
        .map(|_| "<span><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></span>")
        .collect();
    // The body fills the view, so the pointer stays in it (and in the
    // root) as on a real page: only #b1 gains and loses the hover.
    let html = PAGE
        .replace("body{margin:0}", "body{margin:0;height:300px}")
        .replace("<button id=b2>", &format!("<div>{icons}</div><button id=b2>"));
    let (mut engine, view) = page(&html);
    // Into the page once: the root and the body take the hover.
    crate::hover_restyle_tests::hover(&mut engine, view, ON_B1);
    crate::hover_restyle_tests::hover(&mut engine, view, NOWHERE);
    let computes = || SVG_PAINT_COMPUTES.with(std::cell::Cell::get);
    let before = computes();
    crate::hover_restyle_tests::hover(&mut engine, view, ON_B1);
    let on = computes() - before;
    assert_eq!(path_fills(&engine, view)[0], RED, "the hover coloured the icon");
    let before = computes();
    crate::hover_restyle_tests::hover(&mut engine, view, NOWHERE);
    let off = computes() - before;
    assert_eq!(path_fills(&engine, view), vec![BLACK; 34], "left");
    // #b1's svg and path, a few times over: not the page's 68 svg elements.
    assert!(on <= 12 && off <= 12, "svg paint computes per hover: on {on}, off {off}");
}

/// `#h:hover ~ div svg path` reaches an icon under a later sibling of the
/// hovered element, and `+` the next one only: those are computed again.
#[test]
fn a_sibling_hover_rule_colours_the_icon_under_a_later_sibling() {
    let html = concat!(
        "<!doctype html><style>body{margin:0}",
        "#h{height:40px}svg path{fill:rgb(0,0,0)}",
        "#h:hover ~ div svg path{fill:rgb(255,0,0)}",
        "#h:hover + p svg path{fill:rgb(0,0,255)}",
        "</style><div id=h></div>",
        "<p><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></p>",
        "<div><span><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></span></div>",
    );
    let (mut engine, view) = page(html);
    assert_eq!(path_fills(&engine, view), vec![BLACK, BLACK], "at rest");
    crate::hover_restyle_tests::hover(&mut engine, view, (30.0, 20.0));
    assert_eq!(path_fills(&engine, view), vec![BLUE, RED], "hovered");
    let painted = list(&engine, view);
    assert_eq!(painted, list_by_a_full_relayout(&mut engine, view));
    crate::hover_restyle_tests::hover(&mut engine, view, NOWHERE);
    assert_eq!(path_fills(&engine, view), vec![BLACK, BLACK], "left");
}

/// `:has(:hover)` reads state below the element: every icon is computed
/// again, and the one under the matching ancestor turns red.
#[test]
fn a_has_hover_rule_still_colours_the_icon() {
    let html = concat!(
        "<!doctype html><style>body{margin:0}",
        "#h{height:40px}svg path{fill:rgb(0,0,0)}",
        "section:has(#h:hover) svg path{fill:rgb(255,0,0)}",
        "</style><section><div id=h></div>",
        "<p><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></p></section>",
    );
    let (mut engine, view) = page(html);
    assert_eq!(path_fills(&engine, view), vec![BLACK], "at rest");
    crate::hover_restyle_tests::hover(&mut engine, view, (30.0, 20.0));
    assert_eq!(path_fills(&engine, view), vec![RED], "hovered");
    crate::hover_restyle_tests::hover(&mut engine, view, NOWHERE);
    assert_eq!(path_fills(&engine, view), vec![BLACK], "left");
}

/// Two buttons whose icons take the hover in each way a paint rule or an
/// attribute can read it, and three icons that never change.
const READS: &str = concat!(
    "<!doctype html><style>body{margin:0;height:300px}",
    "button{display:block;width:60px;height:40px;padding:0;border:0;margin:0}",
    "svg path{fill:rgb(0,0,0)}",
    "RULES",
    "</style>",
    "<section><button id=b1><svg width=20 height=20><path d='M0 0H20V20H0Z' ATTR/></svg></button>",
    "<button id=b2><svg width=20 height=20><path d='M0 0H20V20H0Z' ATTR/></svg></button>",
    "<p><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg>",
    "<svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg>",
    "<svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></p></section>",
);

const ON_B2: (f32, f32) = (30.0, 60.0);

fn reads(rules: &str, attr: &str) -> String {
    READS.replace("RULES", rules).replace("ATTR", attr)
}

/// The page's rules by how the hover reaches the icon: a paint rule, a
/// custom property an attribute reads, one a paint rule reads, a later
/// sibling, `:has`.
fn ways() -> [(&'static str, String); 5] {
    [
        ("rule", reads("#b1:hover svg path{fill:rgb(255,0,0)}#b2:hover svg path{fill:rgb(0,0,255)}", "")),
        (
            "attribute",
            reads(
                "button{--ink:rgb(0,0,0)}#b1:hover{--ink:rgb(255,0,0)}#b2:hover{--ink:rgb(0,0,255)}",
                "fill='var(--ink)'",
            )
            .replace("svg path{fill:rgb(0,0,0)}", "p path{fill:rgb(0,0,0)}"),
        ),
        (
            "property",
            reads(
                "#b1:hover{--ink:rgb(255,0,0)}#b2:hover{--ink:rgb(0,0,255)}button svg path{fill:var(--ink,black)}",
                "",
            ),
        ),
        (
            "sibling",
            reads(
                "#b1:hover svg path{fill:rgb(255,0,0)}#b2:hover svg path{fill:rgb(0,0,255)}#b1:hover ~ p path{fill:rgb(0,128,0)}",
                "",
            ),
        ),
        (
            "has",
            reads(
                "#b1:hover svg path{fill:rgb(255,0,0)}#b2:hover svg path{fill:rgb(0,0,255)}section:has(#b2:hover) p path{fill:rgb(0,128,0)}",
                "",
            ),
        ),
    ]
}

/// What the page paints when nothing is kept from an earlier pass.
fn list_by_a_fresh_build(engine: &mut Engine, view: EngineViewId) -> String {
    engine.lctx.svg_prepass.replace(Default::default());
    engine.lctx.svg_paint_styles.replace(Default::default());
    crate::svg_prepass::clear_custom();
    list_by_a_full_relayout(engine, view)
}

/// SVG-PAINT-TWO-STATES: a pointer restyle asks for the paint map of the
/// new state, the old one and the new one again. Only one map was kept, so
/// each move of the pointer worked out three. Going back to the state before
/// works out none.
#[test]
fn a_hover_works_out_one_paint_map() {
    for (way, html) in ways() {
        let (mut engine, view) = page(&html);
        crate::hover_restyle_tests::hover(&mut engine, view, ON_B1);
        for (step, at, want) in [("b2", ON_B2, 1), ("away", NOWHERE, 1), ("b1", ON_B1, 1), ("back away", NOWHERE, 0)] {
            let skip = skipped(&engine, view);
            let before = SVG_PAINT_MAPS.with(std::cell::Cell::get);
            crate::hover_restyle_tests::hover(&mut engine, view, at);
            let maps = SVG_PAINT_MAPS.with(std::cell::Cell::get) - before;
            assert_eq!(skipped(&engine, view), skip + 1, "{way}, to {step}: the short path");
            assert_eq!(maps, want, "{way}, to {step}: paint maps worked out");
        }
    }
}

/// The picture after each move of the pointer is the one a build from
/// nothing gives. The path has more states than are kept, goes back to
/// earlier ones, and changes the document on the way.
#[test]
fn the_picture_after_a_hover_is_a_fresh_builds() {
    for (way, html) in ways() {
        let (mut engine, view) = page(&html);
        let mut icons = Vec::new();
        for (n, at) in [ON_B1, ON_B2, ON_B1, NOWHERE, ON_B2, NOWHERE, ON_B1, NOWHERE].into_iter().enumerate() {
            if n == 5 {
                let made = "var p=document.querySelector('p');p.insertBefore(p.lastElementChild,p.firstElementChild);\
                            document.getElementById('b1').setAttribute('title','t')";
                engine.execute_script(view, made).expect("script");
                engine.relayout(view).expect("relayout");
            }
            crate::hover_restyle_tests::hover(&mut engine, view, at);
            icons.push(path_fills(&engine, view)[..2].to_vec());
            let painted = list(&engine, view);
            if n % 2 == 1 {
                // Every other step only, so the steps between go on from what was kept.
                assert_eq!(painted, list_by_a_fresh_build(&mut engine, view), "{way}, step {n}");
            }
        }
        let (b1, b2, none) = (vec![RED, BLACK], vec![BLACK, BLUE], vec![BLACK, BLACK]);
        let want = [&b1, &b2, &b1, &none, &b2, &none, &b1, &none].map(Clone::clone);
        assert_eq!(icons, want, "{way}");
    }
}

/// With rules that read an icon's siblings: `(script, whether it changes what the rules read, the fill after it)`.
const BESIDE: &[(&str, bool, (u8, u8, u8))] = &[
    ("b.style.transform='translateX(3px)'", false, BLACK),
    ("b.setAttribute('aria-valuenow','3')", false, BLACK),
    ("b.className='other'", false, BLACK),
    ("b.firstChild.data='other'", false, BLACK),
    ("b.className='other on'", true, RED),
    ("b.style.setProperty('--x','3px')", false, RED),
    ("b.className='on'", false, RED),
    ("b.className=''", true, BLACK),
    ("b.className='a'", true, BLACK),
    ("b.className='A'", true, GREEN),
    ("b.className='A B'", false, GREEN),
    ("b.className='a B'", true, BLACK),
    ("b.className=''", true, BLACK),
    ("b.setAttribute('data-green','')", true, GREEN),
    ("b.removeAttribute('data-green')", true, BLACK),
    ("b.setAttribute('disabled','')", true, BLUE),
    ("b.removeAttribute('disabled')", true, BLACK),
    ("b.id='orange'", true, ORANGE),
    ("b.id='b'", true, BLACK),
    ("b.firstChild.data=''", true, BLACK),
    ("b.firstChild.data='text'", true, BLACK),
    ("b.after(document.createElement('i'))", true, BLACK),
];

/// The paint map is worked out again for a write that a rule could read, and for no other; what is painted is what
/// a build from nothing paints.
#[test]
fn a_write_no_paint_rule_reads_keeps_the_paint_map() {
    let html = "<!doctype html><style>body{margin:0}svg path{fill:rgb(0,0,0)}.on ~ p path{fill:rgb(255,0,0)}\
        [data-green=''] ~ p path,.A ~ p path{fill:rgb(0,128,0)}button:disabled ~ p path{fill:rgb(0,0,255)}\
        #orange ~ p path{fill:rgb(255,165,0)}</style>\
        <button id=b>text</button><p><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></p>";
    let (mut engine, view) = page(html);
    engine.execute_script(view, "var b=document.getElementById('b')").expect("script");
    for (script, read, fill) in BESIDE {
        let before = SVG_PAINT_MAPS.with(std::cell::Cell::get);
        engine.execute_script(view, script).expect("script");
        engine.relayout(view).expect("relayout");
        let maps = SVG_PAINT_MAPS.with(std::cell::Cell::get) - before;
        assert_eq!(maps > 0, *read, "{script}: paint maps worked out: {maps}");
        assert_eq!(path_fills(&engine, view), [*fill], "{script}");
        let painted = list(&engine, view);
        assert_eq!(painted, list_by_a_fresh_build(&mut engine, view), "{script}");
    }
}

/// `customElements.define()` writes to no element, and changes what `:defined` matches.
#[test]
fn a_definition_has_the_paint_map_worked_out_again() {
    for selector in ["p:has(x-b:defined) path", "x-b:defined ~ p path", "x-b:not(:defined) ~ p path"] {
        let html = format!(
            "<!doctype html><style>svg path{{fill:rgb(0,0,0)}}{selector}{{fill:rgb(0,128,0)}}</style>\
             <x-b id=a></x-b><p><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg><x-b id=b>text</x-b></p>"
        );
        let (mut engine, view) = page(&html);
        let (before, after) = if selector.contains(":not(") { (GREEN, BLACK) } else { (BLACK, GREEN) };
        assert_eq!(path_fills(&engine, view), [before], "{selector}");
        for script in ["customElements.define('x-b', class extends HTMLElement {})", "document.getElementById('b').title = 'x'"] {
            engine.execute_script(view, script).expect("script");
            engine.relayout(view).expect("relayout");
            assert_eq!(path_fills(&engine, view), [after], "{selector}: {script}");
        }
    }
}

/// One rule whose answer hangs on more than names: every write is followed.
#[test]
fn a_rule_that_cannot_be_told_by_names_follows_every_write() {
    let html = "<!doctype html><style>button:valid ~ p path{fill:rgb(255,0,0)}</style>\
        <button id=b>text</button><p><svg width=20 height=20><path d='M0 0H20V20H0Z'/></svg></p>";
    let (mut engine, view) = page(html);
    let before = SVG_PAINT_MAPS.with(std::cell::Cell::get);
    engine.execute_script(view, "document.getElementById('b').title='x'").expect("script");
    engine.relayout(view).expect("relayout");
    assert!(SVG_PAINT_MAPS.with(std::cell::Cell::get) > before);
}

/// A page whose rules reach its icons in every way the paint map knows, and `step()`, a random write to it.
const RANDOM: &str = r##"<!doctype html><meta charset=utf-8><style id=st>
body{margin:0;--c:rgb(9,9,9)}svg{width:20px;height:20px}path{fill:rgb(0,0,0)}
.a path{fill:rgb(1,0,0)}.a ~ .i path{fill:rgb(2,0,0)}[data-g] + .i path{fill:var(--c)}.i:nth-child(3) path{stroke:rgb(3,0,0)}
div:has(> .b) path{fill:rgb(4,0,0)}.i:has(.b:hover) path{fill:rgb(5,0,0)}#x ~ p path{fill:rgb(6,0,0)}:checked ~ p path{stroke:var(--c)}
button:disabled + * path{fill:rgb(7,0,0)}.i:empty + p path{fill:rgb(8,0,0)}.v{--c:rgb(0,1,0)}.b ~ *{--c:rgb(0,2,0)}[title=t] ~ p{--c:rgb(0,3,0)}
</style><div id=w><button>b</button><p class=i><svg><path d="M0 0h20v20H0z"/></svg></p><input type=checkbox>
<p class="i v"><svg><path fill="var(--c)" d="M0 0h20v20H0z"/><use href="#s1"/></svg></p><span class=b>t</span><p>q<svg><g><path d="M0 0h9v9H0z"/></g></svg></p></div>
<svg><symbol id=s1><path d="M0 0h5v5z"/></symbol><symbol id=s2><path d="M0 0h6v6z"/></symbol></svg>
<script>
var seed=1;function r(n){seed=(seed*1103515245+12345)%2147483648;return Math.floor(seed/65536)%n}
function of(a){return a[r(a.length)]}
var st=document.getElementById('st'),w=document.getElementById('w');
var rules=['.A ~ p path{fill:rgb(0,0,8)}','.B ~ p path{stroke:rgb(0,0,9)}','.c ~ p path{fill:rgb(0,0,1)}','.c path{fill:rgb(0,0,2)}','[data-h=x] + p path{fill:rgb(0,0,3)}','p:first-of-type{--c:rgb(0,0,4)}',
 '.i:not(.a,[title]) + p path{fill:rgb(0,0,5)}','@media (min-width:350px){.a + p path{fill:rgb(0,0,6)}}','button:valid ~ p path{stroke:rgb(0,0,7)}'];
var step=function(){
 var all=w.querySelectorAll('*'),e=of(all),h=w.children.length?of(w.children):w;
 switch(r(22)){
 case 0:case 1:case 2:h.classList.toggle(of(['a','A','b','c','i','v','zz']));break;
 case 3:e.classList.toggle(of(['a','b','B','c','q','r','zz']));break;
 case 4:case 5:var n=of(['data-g','data-h','title','aria-x','disabled','role']);h.hasAttribute(n)?h.removeAttribute(n):h.setAttribute(n,of(['x','t','']));break;
 case 6:h.style.setProperty(of(['--c','color','transform','left','fill']),of(['rgb(1,2,3)','none','3px']));break;
 case 7:w.style.setProperty(of(['--c','color']),'rgb('+r(9)+',2,3)');break;
 case 8:h.id=of(['x','y','']);break;
 case 9:for(var c of [].slice.call(h.childNodes))if(c.nodeType===3){c.data=of(['','one','two']);break}break;
 case 10:w.insertBefore(document.createElement(of(['p','i','button'])),h);break;
 case 11:var k=w.querySelector('.i');if(k)w.insertBefore(k.cloneNode(true),h);break;
 case 12:if(w.children.length>6)h.remove();break;
 case 13:w.append(h);break;
 case 14:st.sheet.insertRule(of(rules),st.sheet.cssRules.length);break;
 case 15:st.sheet.deleteRule(st.sheet.cssRules.length-1);break;
 case 16:var b=w.querySelector('input');if(b)b.checked=!b.checked;break;
 case 17:var u=w.querySelector('use');if(u)u.setAttribute('href',of(['#s1','#s2']));break;
 case 18:var s=new CSSStyleSheet();s.replaceSync(of(rules));document.adoptedStyleSheets=r(2)?[s]:[];break;
 case 20:case 21:h.className=h.className===h.className.toLowerCase()?h.className.toUpperCase():h.className.toLowerCase();break;
 case 19:e.setAttribute('style',of(['','color:rgb(4,4,4)','--c:rgb(5,5,5)','fill:rgb(6,6,6)']));break;
 }}
</script>"##;

/// After random writes, moves of the pointer and resizes, a paint map that was kept is the one worked out from nothing.
#[test]
fn a_kept_paint_map_is_what_would_be_worked_out_now() {
    crate::svg_prepass::KEPT_CHECKED.with(|c| c.set(Some((0, 0))));
    for seed in 1..=40 {
        let (mut engine, view) = page(RANDOM);
        engine.execute_script(view, &format!("seed={seed}*7919")).expect("script");
        for n in 0..25 {
            engine.execute_script(view, "step()").expect("script");
            if n % 4 == 3 {
                crate::hover_restyle_tests::hover(&mut engine, view, [ON_B1, (10.0, 60.0), NOWHERE][n % 3]);
            }
            engine.relayout(view).expect("relayout");
        }
        let painted = list(&engine, view);
        assert_eq!(painted, list_by_a_fresh_build(&mut engine, view), "seed {seed}");
    }
    let (kept, wrong) = crate::svg_prepass::KEPT_CHECKED.with(|c| c.take()).expect("counts");
    eprintln!("{kept} kept paint maps checked");
    assert_eq!(wrong, 0, "of {kept} kept paint maps");
    assert!(kept > 300, "{kept} kept paint maps: nothing was compared");
}
