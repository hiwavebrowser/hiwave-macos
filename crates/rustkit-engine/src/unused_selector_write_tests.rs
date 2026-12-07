//! UNUSED-SELECTOR-WRITES (CNN-FORCED-LAYOUT-44S): a write that only a
//! selector could see, to a name no selector of the page uses, changes
//! nothing a layout shows, so a layout read after it does not build the
//! tree. cnn's analytics tagger writes `data-zion-processed` and
//! `data-zjs-*` (and a per-zone `*-observer` class) between `innerText` and
//! `offsetTop` reads: 220 full builds of 2.5k elements, 27 s of its load.
//!
//! The names are the ones the engine's own restyle model already treats as
//! selector-only (`DirtySet::attribute`): `data-*`, `aria-*` and class
//! tokens. Every other attribute (presentational hints, form state, `id`)
//! still forces the read, as before.

use super::*;

fn engine_with(page: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, page).expect("load");
    (engine, view)
}

fn eval(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let got = engine.execute_script(view, script).expect("script");
    got.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
}

/// Forced builds `script` caused (the LAT22 probe's count of reasons).
fn builds(engine: &mut Engine, view: EngineViewId, script: &str) -> (usize, String) {
    engine.views[&view].lay.forced_build_reasons.borrow_mut().clear();
    let got = eval(engine, view, script);
    let n = engine.views[&view].lay.forced_build_reasons.borrow().values().sum::<u32>() as usize;
    (n, got)
}

const PAGE: &str = "<!doctype html><html><head><style>\
    body{margin:0} .zone{height:20px} [data-used]{height:33px} .used{height:44px}\
    .p:has([data-y]){height:40px} .c{display:inline-block;font:16px monospace} .c::after{content:attr(data-label)}\
    </style></head><body>\
    <div class=zone id=z1><span class=label>one</span></div><div class=zone id=z2><span class=label>two</span></div>\
    <div class=p id=p><i id=k></i></div><span class=c id=c></span></body></html>";

#[test]
fn writes_to_names_no_selector_uses_do_not_force_a_layout_read() {
    let (mut engine, view) = engine_with(PAGE);
    // cnn's loop: read, tag with private attributes and an unused class, read the next.
    let (n, got) = builds(
        &mut engine,
        view,
        "var out=[];document.querySelectorAll('.zone').forEach(function(z,i){\
         out.push(z.querySelector('.label').innerText);\
         z.setAttribute('data-zion-processed','true');z.setAttribute('data-zjs-action','click');\
         z.setAttribute('aria-roledescription','zone');z.classList.add('zone-'+(i+1)+'-observer');\
         out.push(z.offsetTop);});out.join(',')",
    );
    assert_eq!(got, "one,0,two,20");
    assert_eq!(n, 0, "writes to unused data-*/aria-*/class names built the tree {n} times");
}

#[test]
fn writes_to_names_a_selector_uses_still_force_the_read() {
    let (mut engine, view) = engine_with(PAGE);
    let (n, got) = builds(
        &mut engine,
        view,
        "var z=document.getElementById('z1');var a=z.offsetHeight;z.setAttribute('data-used','');var b=z.offsetHeight;\
         z.removeAttribute('data-used');z.classList.add('used');var c=z.offsetHeight;\
         z.classList.remove('used');z.setAttribute('title','t');var d=z.offsetHeight;[a,b,c,d].join(',')",
    );
    assert_eq!(got, "20,33,44,20");
    assert!(n >= 3, "a used attribute, a used class and a `title` each force the read ({n} builds)");
}

#[test]
fn a_sheet_added_after_an_unused_write_still_restyles() {
    let (mut engine, view) = engine_with(PAGE);
    let got = eval(
        &mut engine,
        view,
        "var z=document.getElementById('z2');z.setAttribute('data-late','1');var a=z.offsetHeight;\
         var s=document.createElement('style');s.textContent='[data-late]{height:55px} .late-class{width:7px}';\
         document.head.appendChild(s);var b=z.offsetHeight;\
         z.classList.add('late-class');var c=z.offsetWidth;\
         var ss=document.styleSheets[1];ss.insertRule('[data-later]{height:66px}',ss.cssRules.length);z.setAttribute('data-later','');var d=z.offsetHeight;\
         [a,b,c,d].join(',')",
    );
    assert_eq!(got, "20,55,7,66");
}

#[test]
fn a_has_selector_and_attr_content_still_see_the_write() {
    let (mut engine, view) = engine_with(PAGE);
    let got = eval(
        &mut engine,
        view,
        "var p=document.getElementById('p');var a=p.offsetHeight;document.getElementById('k').setAttribute('data-y','1');\
         [a,p.offsetHeight].join(',')",
    );
    assert_eq!(got, "0,40");
    // `content: attr(data-label)` reads the attribute: the write is not selector-only. (RustKit
    // does not draw `attr()` content yet, ATTR-CONTENT: Chrome's span widens, ours stays 0, so
    // this checks the read is forced, not the width.)
    let (n, _) = builds(
        &mut engine,
        view,
        "var c=document.getElementById('c');c.offsetWidth;c.setAttribute('data-label','WWWW');c.offsetWidth",
    );
    assert!(n >= 1, "a write to an attribute an attr() reads forced no build");
}

#[test]
fn a_class_write_inside_a_shadow_tree_still_forces_the_read() {
    let (mut engine, view) = engine_with(
        "<!doctype html><body style=margin:0><div id=h></div><script>\
         var r=document.getElementById('h').attachShadow({mode:'open'});\
         r.innerHTML='<style>.on{height:30px}</style><div id=in></div>';</script></body>",
    );
    let got = eval(
        &mut engine,
        view,
        "var d=document.getElementById('h').shadowRoot.getElementById('in');var a=d.offsetHeight;\
         d.className='on';[a,d.offsetHeight].join(',')",
    );
    assert_eq!(got, "0,30");
}

