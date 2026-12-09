//! VAR-LAYER-CACHE: a `var()` in a declaration resolves against the element's custom-property
//! layer (`CustomProperties`), and most elements share their parent's layer (they declare no
//! `--*`). On microsoft a declaration with `var()` cost ~750 ns to apply against ~235 ns for one
//! without, nearly all of it the substitution (535 ns). The layer is immutable once built and
//! shared by `Arc`, so it keeps what each variable resolved to (or that it was invalid), by name:
//! the first element sharing the layer substitutes it, the rest reuse it. A fallback is never
//! cached, since it depends on the use site.
//!
//! These tests pin the count and the results that must not move: an ancestor's write gives its
//! descendants a new layer, cycles and unset variables still take the use site's fallback, and
//! registered properties (`inherits: false`, initial values) resolve as before.

use super::*;
use crate::script_net_tests::serve_routes;

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

fn load(page: &str) -> (Engine, EngineViewId, crate::script_net_tests::Server) {
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt().block_on(engine.load_url(view, url)).expect("load_url");
    (engine, view, server)
}

fn frame(engine: &mut Engine, view: EngineViewId) {
    rt().block_on(engine.pump_live(view, 17));
}

/// `getComputedStyle(sel)[prop]`, spaces removed.
fn computed(engine: &mut Engine, view: EngineViewId, sel: &str, prop: &str) -> String {
    let got = engine
        .execute_script(view, &format!("getComputedStyle(document.querySelector('{sel}')).{prop}"))
        .unwrap();
    let got = got.replace(' ', "");
    got.strip_prefix("String(\"").and_then(|g| g.strip_suffix("\")")).unwrap_or(&got).to_string()
}

/// The red counter: 200 paragraphs share one layer (none declares a `--*`), each with three
/// declarations that use `var()`. Each has its own inline style, so style sharing does not answer
/// them and each runs its cascade (68% of microsoft's cascades are not shared). Each variable is substituted once
/// for the layer, not once per use: 600 substitutions before, a handful after.
#[test]
fn elements_sharing_a_layer_substitute_each_variable_once() {
    let mut html = String::from(
        "<html><head><style>:root{--c:rgb(1,2,3);--d:rgb(4,5,6)}\
         p{color:var(--c);border-color:var(--d);background-color:var(--c)}</style></head><body>",
    );
    for i in 0..200 {
        html.push_str(&format!("<p style=\"width:{}px\">p{i}</p>", 100 + i));
    }
    html.push_str("</body></html>");
    let e = Engine::new(EngineConfig::default()).expect("engine");
    let d = Document::parse_html(&html).expect("parse");
    let before = var_substitutions_for_test();
    let cascades_before = cascades_for_test();
    let root = e.build_layout_from_document(&d, &[]);
    let substituted = var_substitutions_for_test() - before;
    let cascades = cascades_for_test() - cascades_before;
    let rgb = |r, g, b| Some(rustkit_css::Color::from_rgb(r, g, b));
    fn find<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
        if matches!(&b.box_type, rustkit_layout::BoxType::Text(t) if t.trim() == text) {
            return Some(b);
        }
        b.children.iter().find_map(|c| find(c, text))
    }
    for t in ["p0", "p117", "p199"] {
        let b = find(&root, t).expect("paragraph text");
        assert_eq!(Some(b.style.color), rgb(1, 2, 3), "{t}");
    }
    eprintln!("substitutions {substituted} over {cascades} cascades");
    assert!(cascades >= 200, "every paragraph was styled ({cascades})");
    assert!(
        substituted <= 10,
        "{substituted} substitutions for 200 elements sharing one layer: each variable should be \
         substituted once per layer"
    );
}

/// An unset variable is invalid at computed-value time once per layer, but each use keeps its own
/// fallback; with none, the declaration computes as `unset`.
#[test]
fn a_cached_unset_variable_keeps_each_use_sites_fallback() {
    let html = "<!doctype html><style>:root{--set:rgb(9,9,9)}\
                p{color:var(--gone, rgb(1,2,3));background-color:var(--gone, rgb(4,5,6));border-top-color:var(--set, rgb(7,7,7))}\
                p.b{color:var(--gone)}\
                p.c{color:var(--gone, var(--set))}</style>\
                <div style=\"color:rgb(50,60,70)\"><p id=a>a</p><p id=b class=b>b</p><p id=c class=c>c</p><p id=d>d</p></div>";
    let (mut e, v, _s) = load(html);
    for id in ["#a", "#d"] {
        assert_eq!(computed(&mut e, v, id, "color"), "rgb(1,2,3)", "{id}");
        assert_eq!(computed(&mut e, v, id, "backgroundColor"), "rgb(4,5,6)", "{id}");
        assert_eq!(computed(&mut e, v, id, "borderTopColor"), "rgb(9,9,9)", "{id}");
    }
    assert_eq!(computed(&mut e, v, "#b", "color"), "rgb(50,60,70)", "no fallback: unset, inherited");
    assert_eq!(computed(&mut e, v, "#c", "color"), "rgb(9,9,9)", "a fallback that is itself a var()");
}

/// A reference cycle makes both variables invalid; a use takes its fallback, on every element
/// sharing the layer.
#[test]
fn a_cycle_takes_the_fallback_on_every_element_sharing_the_layer() {
    let html = "<!doctype html><style>:root{--a:var(--b);--b:var(--a);--ok:rgb(3,3,3)}\
                p{color:var(--a, rgb(1,1,1));background-color:var(--b, var(--ok))}</style>\
                <p id=x>x</p><p id=y>y</p><div><p id=z>z</p></div>";
    let (mut e, v, _s) = load(html);
    for id in ["#x", "#y", "#z"] {
        assert_eq!(computed(&mut e, v, id, "color"), "rgb(1,1,1)", "{id}");
        assert_eq!(computed(&mut e, v, id, "backgroundColor"), "rgb(3,3,3)", "{id}");
    }
}

/// Registered properties: `inherits: false` gives a child the initial value though its parent
/// set one, and a value invalid for the syntax leaves the inherited one.
#[test]
fn registered_properties_resolve_as_before() {
    let html = "<!doctype html><style>\
                @property --r{syntax:'<color>';inherits:false;initial-value:rgb(9,9,9)}\
                @property --i{syntax:'<color>';inherits:true;initial-value:rgb(8,8,8)}\
                #p{--r:rgb(1,1,1);--i:rgb(2,2,2);color:var(--r);background-color:var(--i)}\
                #q{--i:10px}\
                .k{color:var(--r);background-color:var(--i)}</style>\
                <div id=p><p id=c1 class=k>c1</p><p id=c2 class=k>c2</p><div id=q><p id=c3 class=k>c3</p></div></div>";
    let (mut e, v, _s) = load(html);
    assert_eq!(computed(&mut e, v, "#p", "color"), "rgb(1,1,1)");
    assert_eq!(computed(&mut e, v, "#p", "backgroundColor"), "rgb(2,2,2)");
    for id in ["#c1", "#c2"] {
        assert_eq!(computed(&mut e, v, id, "color"), "rgb(9,9,9)", "{id}: inherits:false");
        assert_eq!(computed(&mut e, v, id, "backgroundColor"), "rgb(2,2,2)", "{id}: inherited");
    }
    assert_eq!(computed(&mut e, v, "#c3", "backgroundColor"), "rgb(2,2,2)", "an invalid value for the syntax is dropped: inherited");
}

/// An ancestor writes the token its descendants read: every descendant (direct, deep, beside a
/// sibling that overrides it) takes the new value, write after write, and takes the sheet's again
/// when the write is removed. A cache tied to anything but the exact layer (the name alone, or a
/// layer's address, which a new layer can reuse once the old one is dropped) answers the old value.
#[test]
fn descendants_re_resolve_when_an_ancestor_writes_a_token() {
    let html = "<!doctype html><style>#a{--c:rgb(0,0,1)}.dark{--c:rgb(0,0,2)}\
                p,span{color:var(--c)}#o{--c:rgb(5,5,5)}</style>\
                <div id=a><p id=p1>1</p><div><div><span id=deep>deep</span></div></div>\
                <section id=o><p id=p2>2</p></section><p id=p3>3</p></div><p id=out>out</p>";
    let (mut e, v, _s) = load(html);
    let check = |e: &mut Engine, want: &str, step: &str| {
        for id in ["#p1", "#deep", "#p3"] {
            assert_eq!(computed(e, v, id, "color"), want, "{step}: {id}");
        }
        assert_eq!(computed(e, v, "#p2", "color"), "rgb(5,5,5)", "{step}: the override stays");
        assert_eq!(computed(e, v, "#out", "color"), "rgb(0,0,0)", "{step}: outside the writer");
    };
    check(&mut e, "rgb(0,0,1)", "load");
    let a = "document.getElementById('a')";
    for n in 10..16 {
        e.execute_script(v, &format!("{a}.style.setProperty('--c', 'rgb({n},0,0)')")).unwrap();
        frame(&mut e, v);
        check(&mut e, &format!("rgb({n},0,0)"), &format!("write {n}"));
    }
    e.execute_script(v, &format!("{a}.style.removeProperty('--c')")).unwrap();
    frame(&mut e, v);
    check(&mut e, "rgb(0,0,1)", "removed");
    e.execute_script(v, &format!("{a}.classList.add('dark'); {a}.id = 'b'")).unwrap();
    frame(&mut e, v);
    check(&mut e, "rgb(0,0,2)", "class");
    // Back and forth between two values in one task each: the value read is the last one written.
    for n in 20..24 {
        e.execute_script(
            v,
            &format!("var w = document.getElementById('b'); w.style.setProperty('--c', 'rgb(1,1,1)'); w.style.setProperty('--c', 'rgb({n},1,1)')"),
        )
        .unwrap();
        frame(&mut e, v);
        check(&mut e, &format!("rgb({n},1,1)"), &format!("twice {n}"));
    }
}

/// Invalidation, in order on one page: a layer change (an ancestor's class swaps the token's
/// value), then `var()` changes with the layers they read kept (a use site switches to another
/// variable; a sheet edits the root's variable). Each read must follow. A cache kept beside the
/// declaration (by its text) misses the layer change; one kept by variable name alone, outside
/// the layer, misses the edit of the root's variable.
#[test]
fn a_layer_change_then_a_var_change_are_both_followed() {
    let html = "<!doctype html><style id=s>:root{--root:rgb(0,1,0)}#a{--c:rgb(0,0,1)}#a.k{--c:rgb(0,0,2)}\
                p{color:var(--c);background-color:var(--root)}</style>\
                <div id=a><p id=p1>1</p><div><p id=p2>2</p></div></div>";
    let (mut e, v, _s) = load(html);
    let both = |e: &mut Engine, prop: &str, want: &str, step: &str| {
        for id in ["#p1", "#p2"] {
            assert_eq!(computed(e, v, id, prop), want, "{step}: {id}");
        }
    };
    both(&mut e, "color", "rgb(0,0,1)", "load");
    both(&mut e, "backgroundColor", "rgb(0,1,0)", "load");
    // A layer change: #a's layer is rebuilt with the class's value.
    e.execute_script(v, "document.getElementById('a').classList.add('k')").unwrap();
    frame(&mut e, v);
    both(&mut e, "color", "rgb(0,0,2)", "class added");
    // A var() change at the use site: the same layers, another variable.
    e.execute_script(v, "document.getElementById('p1').style.color = 'var(--root)'").unwrap();
    frame(&mut e, v);
    assert_eq!(computed(&mut e, v, "#p1", "color"), "rgb(0,1,0)", "use site now reads --root");
    assert_eq!(computed(&mut e, v, "#p2", "color"), "rgb(0,0,2)", "the other use site is unchanged");
    // A var() change at the root: the sheet edits the variable every layer above inherits.
    e.execute_script(v, "document.getElementById('s').sheet.cssRules[0].style.setProperty('--root', 'rgb(0,3,0)')")
        .unwrap();
    frame(&mut e, v);
    assert_eq!(computed(&mut e, v, "#p1", "color"), "rgb(0,3,0)", "root edit: #p1");
    both(&mut e, "backgroundColor", "rgb(0,3,0)", "root edit");
    assert_eq!(computed(&mut e, v, "#p2", "color"), "rgb(0,0,2)", "root edit: #p2 still reads --c");
}
