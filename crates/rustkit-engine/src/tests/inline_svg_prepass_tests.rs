//! LAT4b: the inline svg pre-pass before every build (`cache_svg_paint_styles`
//! and `cache_inline_svgs`). Each inline `<svg>` that `<use>`s a sprite
//! symbol walked the whole document to find it, twice per relayout (the
//! pre-pass and the box build), and the author paint styles re-read every
//! rule of every sheet. On a sprite-icon page that cost was paid by every
//! relayout, a hover restyle's included.
//!
//! The cost pins run on a reduced page shaped like the one LAT4 measured:
//! 20 sheets of 250 rules, 150 sprite icons, about 1.5k nodes. The
//! correctness pins check that what is cached follows the DOM: a symbol
//! changed after its first use, a symbol parsed or inserted after the
//! icon, nested `<use>`, `xlink:href`, a class rule, `currentColor`.

use super::*;

/// 20 sheets x 250 rules (of which 50 are svg paint rules), a hidden
/// sprite sheet of 30 symbols, 150 icons naming them, and filler.
fn reduced_page() -> String {
    let mut html = String::from("<!DOCTYPE html><html><head>");
    for sheet in 0..20 {
        html.push_str("<style>");
        for r in 0..250 {
            let n = sheet * 250 + r;
            if n % 100 == 0 {
                html.push_str(&format!(".k{} path{{fill:#00{:02x}00}}\n", n / 100, n % 256));
            } else {
                html.push_str(&format!(".c{n} {{color:#{:06x};margin-left:{}px}}\n", n * 37 % 0xffffff, n % 7));
            }
        }
        html.push_str("</style>");
    }
    html.push_str("</head><body>");
    html.push_str(r#"<svg style="display:none" xmlns="http://www.w3.org/2000/svg">"#);
    for k in 0..30 {
        html.push_str(&format!(
            r#"<symbol id="i{k}" viewBox="0 0 10 10"><path d="M0 0h{w}v10H0z"/></symbol>"#,
            w = 1 + k % 9
        ));
    }
    html.push_str("</svg>");
    for i in 0..150 {
        html.push_str(&format!(
            r##"<span class="c{i}"><svg class="k{}" width="10" height="10"><use href="#i{}"/></svg></span>"##,
            i % 50,
            i % 30
        ));
    }
    for i in 0..320 {
        html.push_str(&format!("<div class=\"c{}\"><p>row {i}</p></div>", i * 7));
    }
    html.push_str("</body></html>");
    html
}

fn view_with(html: &str, width: u32, height: u32) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width, height })
        .expect("view");
    engine.load_html(view, html).expect("load_html");
    (engine, view)
}

fn markup_builds() -> usize {
    INLINE_SVG_MARKUP_BUILDS.with(std::cell::Cell::get)
}

/// A relayout with nothing changed does no svg work worth the name: the
/// pre-pass is at most 2 ms (debug build) and serializes no svg.
#[test]
fn a_relayout_with_nothing_changed_redoes_no_inline_svg_work() {
    let html = reduced_page();
    let (mut engine, view) = view_with(&html, 800, 600);
    let nodes = engine.views[&view].document.as_ref().expect("document").root().subtree_len();
    assert!((1400..2200).contains(&nodes), "the reduced page has about 1.5k nodes: {nodes}");
    // One more to settle anything the load left (late caches).
    engine.relayout(view).expect("relayout");
    let mut svg_ms = Vec::new();
    let before = markup_builds();
    for _ in 0..3 {
        engine.relayout(view).expect("relayout");
        svg_ms.push(engine.relayout_stats(view).expect("view").last_svg_ms);
    }
    let builds = markup_builds() - before;
    eprintln!("LAT4b reduced page: {nodes} nodes, svg_ms per relayout {svg_ms:?}, markups built {builds}");
    assert_eq!(builds, 0, "no inline svg is serialized again when nothing changed");
    let best = svg_ms.iter().cloned().fold(f64::INFINITY, f64::min);
    assert!(best <= 2.0, "pre-build svg work with nothing changed: {svg_ms:?} ms (want <= 2)");
}

/// A pointer restyle (`:hover` on a paint property) does no svg work.
#[test]
fn a_hover_restyle_redoes_no_inline_svg_work() {
    let html = reduced_page().replace(
        "</head>",
        "<style>span:hover{background:#eee}</style></head>",
    );
    let (mut engine, view) = view_with(&html, 800, 600);
    engine.relayout(view).expect("relayout");
    let before = markup_builds();
    for x in [3.0, 25.0, 45.0, 3.0] {
        engine.mouse_move_at_point(view, x, 5.0);
        let _ = engine.relayout(view);
    }
    assert_eq!(markup_builds() - before, 0, "hover over icons serializes no svg");
}

/// The colours of the solid fills in the view's display list.
fn fills(engine: &Engine, view: EngineViewId) -> Vec<(u8, u8, u8)> {
    let list = engine.views[&view].display_list.as_ref().expect("display list");
    let mut out = Vec::new();
    for c in &list.commands {
        if let rustkit_layout::DisplayCommand::FillRect { color, .. }
        | rustkit_layout::DisplayCommand::FillPath { paint: rustkit_layout::PathPaint::Color(color), .. } = c
        {
            out.push((color.r, color.g, color.b));
        }
    }
    out
}

const BLUE: (u8, u8, u8) = (0, 0, 255);
const RED: (u8, u8, u8) = (255, 0, 0);

fn run(engine: &mut Engine, view: EngineViewId, script: &str) {
    engine.execute_script(view, script).expect("script");
    engine.relayout(view).expect("relayout");
}

#[test]
fn a_symbol_changed_after_its_first_use_paints_changed() {
    let (mut engine, view) = view_with(
        r##"<!DOCTYPE html><body><svg style="display:none"><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="#ff0000"/></symbol></svg><svg width="20" height="20"><use href="#s"/></svg></body>"##,
        200,
        100,
    );
    assert!(fills(&engine, view).contains(&RED), "{:?}", fills(&engine, view));
    run(&mut engine, view, "document.querySelector('#s rect').setAttribute('fill', '#0000ff')");
    let got = fills(&engine, view);
    assert!(got.contains(&BLUE) && !got.contains(&RED), "the edited symbol paints: {got:?}");
    // Its subtree changed too: a child added to the symbol paints.
    run(
        &mut engine,
        view,
        "var r = document.createElementNS('http://www.w3.org/2000/svg', 'rect'); r.setAttribute('width', '5'); r.setAttribute('height', '5'); r.setAttribute('fill', '#ff0000'); document.getElementById('s').appendChild(r)",
    );
    let got = fills(&engine, view);
    assert!(got.contains(&BLUE) && got.contains(&RED), "the added rect paints: {got:?}");
}

#[test]
fn a_use_names_a_symbol_parsed_after_it() {
    let (engine, view) = view_with(
        r##"<!DOCTYPE html><body><svg width="20" height="20"><use href="#s"/></svg><svg style="display:none"><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="#0000ff"/></symbol></svg></body>"##,
        200,
        100,
    );
    assert!(fills(&engine, view).contains(&BLUE), "{:?}", fills(&engine, view));
}

#[test]
fn a_use_names_a_symbol_script_inserts_later() {
    let (mut engine, view) = view_with(
        r##"<!DOCTYPE html><body><svg width="20" height="20"><use href="#s"/></svg><div id="late"></div></body>"##,
        200,
        100,
    );
    assert!(!fills(&engine, view).contains(&BLUE));
    run(
        &mut engine,
        view,
        r##"document.getElementById('late').innerHTML = '<svg style="display:none"><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="#0000ff"/></symbol></svg>'"##,
    );
    assert!(fills(&engine, view).contains(&BLUE), "{:?}", fills(&engine, view));
    // And a second element with the id earlier in the tree takes over.
    run(
        &mut engine,
        view,
        r##"document.body.insertAdjacentHTML('afterbegin', '<svg style="display:none"><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="#ff0000"/></symbol></svg>')"##,
    );
    let got = fills(&engine, view);
    assert!(got.contains(&RED) && !got.contains(&BLUE), "the first element with the id wins: {got:?}");
}

#[test]
fn a_nested_use_and_an_xlink_href_resolve() {
    let (mut engine, view) = view_with(
        r##"<!DOCTYPE html><body><svg style="display:none"><symbol id="inner" viewBox="0 0 10 10"><rect width="10" height="10" fill="#0000ff"/></symbol><symbol id="outer" viewBox="0 0 10 10"><use href="#inner"/></symbol><symbol id="x" viewBox="0 0 10 10"><rect width="10" height="10" fill="#ff0000"/></symbol></svg><svg width="20" height="20"><use href="#outer"/></svg><svg width="20" height="20"><use xlink:href="#x"/></svg></body>"##,
        200,
        100,
    );
    let got = fills(&engine, view);
    assert!(got.contains(&BLUE), "nested use: {got:?}");
    assert!(got.contains(&RED), "xlink:href: {got:?}");
    // The innermost symbol changes: the outer icon follows.
    run(&mut engine, view, "document.querySelector('#inner rect').setAttribute('fill', '#00ff00')");
    let got = fills(&engine, view);
    assert!(got.contains(&(0, 255, 0)) && !got.contains(&BLUE), "nested change: {got:?}");
}

#[test]
fn an_icon_follows_a_class_rule_when_its_class_changes() {
    let (mut engine, view) = view_with(
        r##"<!DOCTYPE html><style>.on{fill:#0000ff}</style><body><svg style="display:none"><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10"/></symbol></svg><svg id="icon" fill="#ff0000" width="20" height="20"><use href="#s"/></svg></body>"##,
        200,
        100,
    );
    assert!(fills(&engine, view).contains(&RED), "{:?}", fills(&engine, view));
    run(&mut engine, view, "document.getElementById('icon').classList.add('on')");
    let got = fills(&engine, view);
    assert!(got.contains(&BLUE) && !got.contains(&RED), "class added: {got:?}");
    run(&mut engine, view, "document.getElementById('icon').classList.remove('on')");
    let got = fills(&engine, view);
    assert!(got.contains(&RED) && !got.contains(&BLUE), "class removed: {got:?}");
}

#[test]
fn current_color_follows_the_parents_colour() {
    let (mut engine, view) = view_with(
        r##"<!DOCTYPE html><style>.b{color:#0000ff}</style><body><svg style="display:none"><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="currentColor"/></symbol></svg><span id="p" style="color:#ff0000"><svg width="20" height="20"><use href="#s"/></svg></span></body>"##,
        200,
        100,
    );
    assert!(fills(&engine, view).contains(&RED), "{:?}", fills(&engine, view));
    run(&mut engine, view, "var p = document.getElementById('p'); p.style.color = ''; p.className = 'b'");
    let got = fills(&engine, view);
    assert!(got.contains(&BLUE) && !got.contains(&RED), "currentColor follows: {got:?}");
}

/// A DOM change away from the icons (a script writes a text node) checks
/// each icon's own subtrees and serializes none of them.
#[test]
fn a_dom_change_elsewhere_serializes_no_icon() {
    let html = reduced_page().replace("<body>", "<body><p id=\"t\">0</p>");
    let (mut engine, view) = view_with(&html, 800, 600);
    engine.relayout(view).expect("relayout");
    let before = markup_builds();
    let relayouts = engine.relayout_stats(view).expect("view").relayouts;
    let mut svg_ms = Vec::new();
    for i in 1..4 {
        engine
            .execute_script(view, &format!("document.getElementById('t').textContent = '{i}'"))
            .expect("script");
        // The script's flush laid the page out.
        svg_ms.push(engine.relayout_stats(view).expect("view").last_svg_ms);
    }
    eprintln!("LAT4b reduced page, text change elsewhere: svg_ms per relayout {svg_ms:?}");
    assert_eq!(markup_builds() - before, 0, "no icon is serialized again");
    assert_eq!(engine.relayout_stats(view).expect("view").relayouts, relayouts + 3, "one relayout per script");
}

/// A paint rule keyed on an HTML ancestor's class (the kept per-element
/// styles must see the ancestor change), and one keyed on a sibling (no
/// per-element styles are kept then).
#[test]
fn paint_rules_on_an_ancestor_and_on_a_sibling_follow_changes() {
    let (mut engine, view) = view_with(
        r##"<!DOCTYPE html><style>.on rect{fill:#0000ff} .mark + svg rect{fill:#00ff00}</style><body><div id="a"><svg width="20" height="20"><rect width="10" height="10" fill="#ff0000"/></svg></div><div><i id="m"></i><svg width="20" height="20"><rect width="10" height="10" fill="#ff0000"/></svg></div></body>"##,
        200,
        100,
    );
    assert!(!fills(&engine, view).contains(&BLUE));
    run(&mut engine, view, "document.getElementById('a').className = 'on'");
    assert!(fills(&engine, view).contains(&BLUE), "ancestor class: {:?}", fills(&engine, view));
    run(&mut engine, view, "document.getElementById('a').className = ''");
    assert!(!fills(&engine, view).contains(&BLUE), "ancestor class removed: {:?}", fills(&engine, view));
    run(&mut engine, view, "document.getElementById('m').className = 'mark'");
    assert!(fills(&engine, view).contains(&(0, 255, 0)), "sibling class: {:?}", fills(&engine, view));
}

/// A form's default button is the first of its submit buttons, so a write on one button can make it another: no
/// element around the icon is written.
#[test]
fn an_icon_follows_the_default_button_of_its_form() {
    let (mut engine, view) = view_with(
        r##"<!DOCTYPE html><style>button{--c:#00ff00} button:default{--c:#0000ff}</style><body><form><button id="a">a</button><button><svg width="20" height="20"><rect width="10" height="10" style="fill:var(--c)"/></svg></button></form></body>"##,
        200,
        100,
    );
    assert!(!fills(&engine, view).contains(&BLUE), "{:?}", fills(&engine, view));
    run(&mut engine, view, "document.getElementById('a').type = 'button'");
    assert!(fills(&engine, view).contains(&BLUE), "the second is the default now: {:?}", fills(&engine, view));
    run(&mut engine, view, "document.getElementById('a').type = 'submit'");
    assert!(!fills(&engine, view).contains(&BLUE), "and no longer: {:?}", fills(&engine, view));
}

fn paint_computes() -> usize {
    SVG_PAINT_COMPUTES.with(std::cell::Cell::get)
}

/// SVG-PREPASS-CACHE: two documents laid out in turn (a page and its frame, Speedometer's runner
/// and a Complex-DOM workload) each keep their svg paint rules, so a DOM change in one that
/// touches no svg recomputes no svg element's paint style. The rules were kept in one slot: each
/// document's layout replaced the other's, the rules were read again as a new set, and every
/// element's kept style was dropped (Lit-Complex: 3,637 elements recomputed, ~385 ms, on every
/// relayout after a change; docs/diagnostics/2026-11-24/STRESS-SPEED-lit-complex.md).
#[test]
fn two_documents_laid_out_in_turn_each_keep_their_svg_paint_styles() {
    let page = reduced_page().replace("<body>", "<body><p id=\"t\">0</p>");
    let other = "<!DOCTYPE html><html><head><style>.o path{fill:#123456}</style></head><body>\
                 <svg class=\"o\" width=\"10\" height=\"10\"><path d=\"M0 0h10v10H0z\"/></svg></body></html>";
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let a = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view a");
    let b = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view b");
    engine.load_html(a, &page).expect("load a");
    engine.load_html(b, other).expect("load b");
    engine.relayout(a).expect("relayout a");
    engine.relayout(b).expect("relayout b");
    let before = paint_computes();
    for i in 1..4 {
        engine
            .execute_script(a, &format!("document.getElementById('t').textContent = '{i}'"))
            .expect("script");
        engine.relayout(b).expect("relayout b");
    }
    let computes = paint_computes() - before;
    assert_eq!(
        computes, 0,
        "a text change in one document, the other laid out between: {computes} svg paint styles computed again"
    );
}

fn selector_parses() -> usize {
    SVG_PAINT_SELECTOR_PARSES.with(std::cell::Cell::get)
}

/// SVG-PAINT-SELECTOR-CACHE: an svg element's author paint style is computed again after a DOM
/// change whenever a paint rule can read more than the element's ancestors (`:first-child` here,
/// as in the TodoMVC Complex-DOM pages). Each computation split every candidate rule's selector
/// list and computed each matching member's specificity from the text again, though the rules
/// were kept: 24-50% of the TodoMVC *-Complex-DOM workloads' CPU was `cache_svg_paint_styles`,
/// most of it `split_top_level_commas` and `selector_specificity_nested`
/// (findings OVERLAP-2026-12). The lists are now split, and the specificities computed, once per
/// kept rule set: a second relayout after a DOM change parses none.
#[test]
fn svg_paint_selectors_are_parsed_once_per_rule_set() {
    let mut html = String::from(
        "<!DOCTYPE html><html><head><style>\
         .k path:first-child, .k rect { fill: #00ff00 }\
         .k path:first-child, .m path { stroke: #0000ff }\
         </style></head><body><p id=\"t\">0</p>",
    );
    for i in 0..40 {
        html.push_str(&format!(
            r#"<svg class="k" width="10" height="10"><path d="M0 0h{w}v10H0z"/><path d="M0 0h1v1H0z"/></svg>"#,
            w = 1 + i % 9
        ));
    }
    html.push_str("</body></html>");
    let (mut engine, view) = view_with(&html, 800, 600);
    engine.relayout(view).expect("relayout");
    assert!(fills(&engine, view).contains(&(0, 255, 0)), "the paint rule applies: {:?}", fills(&engine, view));
    let (computes, parses) = (paint_computes(), selector_parses());
    run(&mut engine, view, "document.getElementById('t').textContent = '1'");
    let computes = paint_computes() - computes;
    let parses = selector_parses() - parses;
    assert!(computes >= 80, "the non-local rule recomputes every svg element: {computes}");
    assert_eq!(parses, 0, "{computes} svg paint styles computed again parsed {parses} selector lists/members");
    assert!(fills(&engine, view).contains(&(0, 255, 0)), "still painted: {:?}", fills(&engine, view));
}

const GREEN: (u8, u8, u8) = (0, 255, 0);

/// SVG-PAINT-SELECTOR-CACHE (#1627 R1): the cached selector members belong to the rule set they
/// were read from. A paint rule whose selector text is edited in place (same declarations, other
/// members), and a style element swapped for another, must each repaint from the new selectors, not
/// from members cached for the old ones.
#[test]
fn an_edited_or_swapped_paint_rule_repaints_from_its_new_selectors() {
    let (mut engine, view) = view_with(
        "<!DOCTYPE html><html><head><style id=\"s\">.k path:first-child, .k rect { fill: #00ff00 }</style>\
         </head><body>\
         <svg class=\"k\" width=\"10\" height=\"10\"><path d=\"M0 0h10v10H0z\"/></svg>\
         <svg class=\"m\" width=\"10\" height=\"10\"><path d=\"M0 0h9v10H0z\"/></svg>\
         </body></html>",
        200,
        100,
    );
    engine.relayout(view).expect("relayout");
    let got = fills(&engine, view);
    assert!(got.contains(&GREEN) && !got.contains(&RED), "first sheet: {got:?}");
    // Edited in place: other members, so the cached `.k path:first-child` must not match any more.
    run(&mut engine, view, "document.getElementById('s').textContent = '.m path:first-child, .q rect { fill: #ff0000 }'");
    let got = fills(&engine, view);
    assert!(got.contains(&RED) && !got.contains(&GREEN), "selector edited: {got:?}");
    // Swapped for a new style element with a third rule.
    run(
        &mut engine,
        view,
        "var s = document.getElementById('s'); var n = document.createElement('style'); \
         n.textContent = '.k path { fill: #0000ff }'; s.parentNode.replaceChild(n, s)",
    );
    let got = fills(&engine, view);
    assert!(got.contains(&BLUE) && !got.contains(&RED) && !got.contains(&GREEN), "sheet swapped: {got:?}");
}

/// The relayout log line says how many inline svgs the pre-pass looked at and how many it
/// serialized and parsed afresh (`svg_keys=` and `svg_markups=`), so a slow `svg_ms` can be told
/// from a cache that holds. Run by the engine suite (`cargo test -p rustkit-engine --lib
/// --features headless inline_svg_prepass`), the batch's headless engine stage.
#[test]
fn the_relayout_line_counts_the_svgs_looked_at_and_the_ones_serialized() {
    let html = reduced_page().replace("<body>", "<body><p id=\"t\">0</p>");
    let (mut engine, view) = view_with(&html, 800, 600);
    engine.relayout(view).expect("relayout");
    // Nothing changed: the pass is skipped whole.
    engine.relayout(view).expect("relayout");
    let idle = engine.relayout_stats(view).expect("view");
    assert_eq!((idle.last_svg_keys, idle.last_svg_markups), (0, 0), "an unchanged page looks at no svg");
    // A change away from the icons: svg_generation() does not move, so the pre-pass skips all icons.
    let before = markup_builds();
    engine.execute_script(view, "document.getElementById('t').textContent = '1'").expect("script");
    let away = engine.relayout_stats(view).expect("view");
    assert_eq!(away.last_svg_keys, 0, "unrelated DOM write skips SVG pre-pass: {}", away.last_svg_keys);
    assert_eq!(away.last_svg_markups, 0, "no icon is serialized");
    assert_eq!(markup_builds() - before, 0);
    // A class write on an ancestor of the icons moves svg_generation(): every svg is looked at, none serialized.
    engine.execute_script(view, "document.body.className = 'x'").expect("script");
    let ancestor = engine.relayout_stats(view).expect("view");
    assert!(ancestor.last_svg_keys >= 150, "each icon is looked at: {}", ancestor.last_svg_keys);
    assert_eq!(ancestor.last_svg_markups, 0, "no icon is serialized");
    assert_eq!(markup_builds() - before, 0);
    // A symbol edited: the icons that name it are serialized again, and the line counts them.
    let before = markup_builds();
    engine
        .execute_script(view, "document.getElementById('i3').firstChild.setAttribute('d', 'M0 0h9v9H0z')")
        .expect("script");
    let edited = engine.relayout_stats(view).expect("view");
    assert!(edited.last_svg_markups >= 1, "the icons naming the symbol are serialized again");
    assert_eq!(edited.last_svg_markups as usize, markup_builds() - before, "the line counts what was built");
}

/// 300 icons, each its own drawing.
const ICONS: &str = "<!DOCTYPE html><body><p id=t>0</p><div id=w></div><iframe id=f width=50 height=50></iframe><script>\
    var h = ''; for (var i = 1; i <= 300; i++) h += '<svg width=10 height=10><path d=\"M0 0h' + i + 'v5H0z\"/></svg>';\
    document.getElementById('w').innerHTML = h;</script></body>";

/// The parsed svgs are shared by every view, and past 256 some are given up when a frame goes or a
/// view navigates: none that a page still shows. The icons of a page whose iframe was removed went
/// missing at the next layout for a change away from them (no svg to look at, so none was parsed
/// again), hence the write to `#t`: one to an ancestor of the icons has them all looked at.
#[test]
fn icons_stay_when_a_frame_goes_and_when_another_view_navigates() {
    let config = EngineConfig { nested_contexts: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let bounds = Bounds { x: 0, y: 0, width: 800, height: 600 };
    let page = engine.create_headless_view(bounds).expect("view");
    let other = engine.create_headless_view(bounds).expect("view");
    engine.load_html(page, ICONS).expect("load");
    for _ in 0..4 {
        rt.block_on(engine.pump_live(page, 20));
    }
    assert_eq!(engine.views[&page].frames.len(), 1, "the page has its frame");
    let painted = |engine: &mut Engine, text: u32| {
        engine
            .execute_script(page, &format!("document.getElementById('t').textContent = '{text}'"))
            .expect("script");
        engine.relayout(page).expect("relayout");
        engine.views[&page].display_list.as_ref().map_or(0, |list| list.commands.len())
    };
    engine.execute_script(page, "document.getElementById('f').style.display = 'none'").expect("hide");
    let whole = painted(&mut engine, 700);
    assert!(whole >= 300, "each icon is painted: {whole} commands");

    engine.execute_script(page, "document.getElementById('f').remove()").expect("remove");
    for _ in 0..4 {
        rt.block_on(engine.pump_live(page, 20));
    }
    assert_eq!(engine.views[&page].frames.len(), 0, "the frame went");
    assert_eq!(painted(&mut engine, 690), whole, "after the frame went");

    let keys = |engine: &Engine| engine.lctx.svg_cache.borrow().len();
    for step in 0..8 {
        let html = ICONS.replace("i = 1; i <= 300", &format!("i = {0}; i <= {0} + 299", 1000 * (step + 1)));
        engine.load_html(other, &html).expect("load the other view");
        assert!(keys(&engine) >= 300);
        assert_eq!(painted(&mut engine, 680 - step), whole, "beside a view that navigated ({step})");
    }
    assert!(keys(&engine) <= 1_800, "what no view shows is given up: {} kept", keys(&engine));
}

/// A list painted again over a finished layout splices the parsed svgs in without a pass that
/// could parse them again: what a page does when only a frame of it drew something new. Its icons
/// must be there after another view navigated, and after its own frame did.
#[test]
fn icons_stay_in_a_repaint_without_layout_after_a_navigation() {
    let config = EngineConfig { nested_contexts: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let bounds = Bounds { x: 0, y: 0, width: 800, height: 600 };
    let page = engine.create_headless_view(bounds).expect("view");
    let other = engine.create_headless_view(bounds).expect("view");
    engine.load_html(page, ICONS).expect("load");
    for _ in 0..4 {
        rt.block_on(engine.pump_live(page, 20));
    }
    let icons = |engine: &Engine| {
        let list = engine.views[&page].display_list.as_ref().expect("a list");
        list.commands.iter().filter(|c| matches!(c, rustkit_layout::DisplayCommand::Image { .. })).count()
    };
    let painted = |engine: &Engine| engine.views[&page].display_list.as_ref().expect("a list").commands.len();
    assert!(engine.repaint_over_layout(page).expect("repaint"), "nothing else is pending");
    let whole = painted(&engine);
    assert!(whole >= 300 && icons(&engine) == 0, "every icon is spliced in: {whole} commands");

    engine.load_html(other, "<p>elsewhere</p>").expect("load the other view");
    assert!(engine.repaint_over_layout(page).expect("repaint"), "nothing else is pending");
    assert_eq!((painted(&engine), icons(&engine)), (whole, 0), "after another view navigated");

    engine
        .execute_script(page, "document.getElementById('f').srcdoc = '<p>next</p>'")
        .expect("navigate the frame");
    let before = engine.views[&page].relayout_stats.layouts_skipped;
    for _ in 0..12 {
        rt.block_on(engine.pump_live(page, 20));
    }
    assert!(engine.repaint_over_layout(page).expect("repaint"), "nothing else is pending");
    assert!(engine.views[&page].relayout_stats.layouts_skipped > before);
    assert_eq!(icons(&engine), 0, "after its own frame navigated");
}
