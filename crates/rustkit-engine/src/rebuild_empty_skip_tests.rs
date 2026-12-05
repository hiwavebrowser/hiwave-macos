//! REBUILD-EMPTY-SKIP: a relayout that script writes alone asked for, whose dirty set is empty (a
//! `data-*` write no selector reads), builds nothing and keeps the last layout, with
//! `RUSTKIT_INCREMENTAL_LAYOUT` off (the default). Run by the engine unit suite
//! (`cargo test -p rustkit-engine --lib rebuild_empty_skip_tests`).
use super::*;
use crate::incremental_layout::{set_mode_for_test, Mode};

struct ModeGuard;
impl ModeGuard {
    fn set(mode: Mode) -> Self {
        set_mode_for_test(Some(mode));
        ModeGuard
    }
}
impl Drop for ModeGuard {
    fn drop(&mut self) {
        set_mode_for_test(None);
    }
}

const HTML: &str = "<html><head><style>p{margin:0 0 8px} .on{color:red}</style></head><body><div><p id=t>one</p><p>two</p></div></body></html>";

/// Load `HTML`, run `script`, and return (builds the script's relayout ran, relayouts skipped, whether the
/// published layout is the same allocation as before, frame generation moved).
fn run(mode: Mode, script: &str) -> (u32, u32, bool, bool) {
    run_page(mode, HTML, script)
}

fn run_page(mode: Mode, html: &str, script: &str) -> (u32, u32, bool, bool) {
    let _mode = ModeGuard::set(mode);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, html).expect("load_html");
    let (builds, tree, frame) = {
        let v = engine.views.get(&view).expect("view");
        (v.lay.layout_builds.get(), v.layout.clone().expect("laid out"), v.frame_generation)
    };
    engine.execute_script(view, script).expect("script");
    let v = engine.views.get(&view).expect("view");
    (
        v.lay.layout_builds.get() - builds,
        v.lay.empty_skips.get(),
        Rc::ptr_eq(&tree, v.layout.as_ref().expect("laid out")),
        v.frame_generation != frame,
    )
}

/// A `data-*` write nothing reads: no build, the same layout, no new frame.
#[test]
fn a_write_nothing_reads_builds_nothing_with_the_flag_off() {
    let (builds, skips, same, frame) =
        run(Mode::Off, "document.getElementById('t').setAttribute('data-tick', '1');");
    assert_eq!((builds, skips, same, frame), (0, 1, true, false));
}

/// A write that restyles (a class a rule reads) or changes text is built as before.
#[test]
fn a_write_that_restyles_or_changes_text_still_builds() {
    let (builds, skips, _, frame) = run(Mode::Off, "document.getElementById('t').className = 'on';");
    assert!(builds >= 1 && skips == 0 && frame, "class: builds={builds} skips={skips} frame={frame}");
    let (builds, skips, _, frame) = run(Mode::Off, "document.getElementById('t').firstChild.data = 'changed';");
    assert!(builds >= 1 && skips == 0 && frame, "text: builds={builds} skips={skips} frame={frame}");
}

/// A resize builds (its own cause), and the write after it keeps that layout, not the one before: the kept
/// layout is the resized one.
#[test]
fn a_write_nothing_reads_after_a_resize_keeps_the_resized_layout() {
    let _mode = ModeGuard::set(Mode::Off);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, HTML).expect("load_html");
    engine.resize_view(view, Bounds { x: 0, y: 0, width: 500, height: 300 }).expect("resize");
    let skips = engine.views.get(&view).expect("view").lay.empty_skips.get();
    engine
        .execute_script(view, "document.getElementById('t').setAttribute('data-tick', '1');")
        .expect("script");
    let v = engine.views.get(&view).expect("view");
    assert_eq!(v.lay.empty_skips.get(), skips + 1);
    assert_eq!(v.laid_with.as_ref().map(|w| w.size), Some((500, 300)));
}

/// A custom element defined after the layout changes `:defined`, which no record in the mutation log shows:
/// the define marks the page with no record, so the relayout is built, not skipped (the layout it paints has
/// the `x-a:not(:defined)` rule off).
#[test]
fn a_custom_element_define_is_built_not_skipped() {
    let _mode = ModeGuard::set(Mode::Off);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine
        .load_html(
            view,
            "<html><head><style>x-a{display:block;width:70px;height:10px} x-a:not(:defined){display:none}</style></head><body><x-a id=x></x-a><p>t</p></body></html>",
        )
        .expect("load_html");
    let (builds, skips) = {
        let lay = &engine.views.get(&view).expect("view").lay;
        (lay.layout_builds.get(), lay.empty_skips.get())
    };
    engine
        .execute_script(view, "customElements.define('x-a', class extends HTMLElement {});")
        .expect("script");
    let lay = &engine.views.get(&view).expect("view").lay;
    assert_eq!(lay.empty_skips.get(), skips, "the define was skipped");
    assert!(lay.layout_builds.get() > builds, "the define was not built");
}

/// A skipped relayout does not carry stale geometry into a later size change: the resize builds, and the
/// layout is the new size's.
#[test]
fn a_size_change_after_a_skipped_write_builds() {
    let _mode = ModeGuard::set(Mode::Off);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, HTML).expect("load_html");
    engine
        .execute_script(view, "document.getElementById('t').setAttribute('data-tick', '1');")
        .expect("script");
    let (builds, skips) = {
        let lay = &engine.views.get(&view).expect("view").lay;
        (lay.layout_builds.get(), lay.empty_skips.get())
    };
    assert_eq!(skips, 1, "the write was skipped");
    engine.resize_view(view, Bounds { x: 0, y: 0, width: 250, height: 300 }).expect("resize");
    let v = engine.views.get(&view).expect("view");
    assert!(v.lay.layout_builds.get() > builds, "the resize was not built");
    assert_eq!(v.lay.empty_skips.get(), skips, "the resize was skipped");
    assert_eq!(v.laid_with.as_ref().map(|w| w.size), Some((250, 300)));
    let root = v.layout.as_ref().expect("laid out");
    assert!(root.dimensions.content.width <= 250.5, "laid out at the old width: {}", root.dimensions.content.width);
}

const PAINT_HTML: &str = "<html><head><style>p{margin:0} #s{width:200px;height:100px;overflow:auto} #s div{height:600px}</style></head><body><div id=s><div>tall</div></div><canvas id=c width=50 height=50></canvas><p id=t>one</p></body></html>";

/// R1 on #1669, blocker 1: an element scroll in the same task as an unread write is still painted (develop
/// builds and so draws a new frame; the skip must not lose it).
#[test]
fn an_element_scroll_with_an_unread_write_still_paints_a_frame() {
    let (_, skips, _, frame) = run_page(
        Mode::Off,
        PAINT_HTML,
        "document.getElementById('s').scrollTop = 40; document.getElementById('t').setAttribute('data-tick', '1');",
    );
    assert!(skips == 0 && frame, "skips={skips} new frame={frame}");
}

/// R1 on #1669, blocker 1: canvas pixels drawn in the same task as an unread write are painted.
#[test]
fn a_canvas_draw_with_an_unread_write_still_paints_a_frame() {
    let (_, skips, _, frame) = run_page(
        Mode::Off,
        PAINT_HTML,
        "document.getElementById('c').getContext('2d').fillRect(0, 0, 20, 20);          document.getElementById('t').setAttribute('data-tick', '1');",
    );
    assert!(skips == 0 && frame, "skips={skips} new frame={frame}");
}

#[test]
/// A sweep (Talos's yahoo mover on #1669: a placeholder swapped for content, never drawn): in every
/// task shape below the list the page shows is the list a full relayout paints. None was stale at
/// `1590ec380`; the shapes are the ones the skip, the forced-tree adoption and the repaint paths touch.
fn stale_layout_scenarios() {
    let html = "<html><head><style>p{margin:0 0 8px} #box{width:200px;border:1px solid red} .real{height:60px;background:green} .ph{height:10px;background:#ccc}</style></head><body><div id=box><div class=ph id=ph>placeholder</div></div><p id=t>after</p></body></html>";
    let swap = "var b=document.getElementById('box'); b.innerHTML='<div class=real id=real>real content</div>';";
    let data = "document.getElementById('t').setAttribute('data-tick','1');";
    let read = "void document.getElementById('box').offsetHeight;";
    let cases: Vec<(&str, Vec<String>)> = vec![
        ("swap+data", vec![format!("{swap}{data}")]),
        ("swap+read+data", vec![format!("{swap}{read}{data}")]),
        ("swap+read", vec![format!("{swap}{read}")]),
        ("swap | data", vec![swap.to_string(), data.to_string()]),
        ("swap+read | data", vec![format!("{swap}{read}"), data.to_string()]),
        ("read+swap+data", vec![format!("{read}{swap}{data}")]),
        ("swap+read+data | data", vec![format!("{swap}{read}{data}"), data.to_string()]),
        ("swap+read+swapback+data", vec![format!("{swap}{read}document.getElementById('box').innerHTML='<div class=ph>placeholder</div>';{data}")]),
        ("write+gcs+data", vec![format!("document.getElementById('ph').className='real'; void getComputedStyle(document.getElementById('ph')).height;{data}")]),
        ("write+read+write+data", vec![format!("document.getElementById('ph').className='real'; {read} document.getElementById('ph').textContent='real content'; {data}")]),
        ("append+read+data", vec![format!("var d=document.createElement('div'); d.className='real'; document.getElementById('box').appendChild(d); {read}{data}")]),
        ("display none swap+data", vec![format!("var b=document.getElementById('box'); b.style.display='none'; {read} b.style.display=''; {swap}{data}")]),
    ];
    for (name, tasks) in cases {
        let _mode = ModeGuard::set(Mode::Off);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        engine.load_html(view, html).expect("load_html");
        for t in &tasks {
            engine.execute_script(view, t).expect("script");
        }
        let shown = format!("{:?}", engine.views[&view].display_list.as_ref().unwrap().commands);
        let skips = engine.views[&view].lay.empty_skips.get();
        engine.relayout(view).expect("relayout");
        let fresh = format!("{:?}", engine.views[&view].display_list.as_ref().unwrap().commands);
        assert_eq!(shown, fresh, "CASE {name}: skips={skips}: the list shown is stale");
    }
}

#[test]
fn no_task_shape_leaves_a_stale_list_after_timers()
{
    stale_timer_scenarios();
}

fn stale_timer_scenarios() {
    let html = "<html><head><style>p{margin:0 0 8px} #box{width:200px;border:1px solid red} .real{height:60px;background:green} .ph{height:10px;background:#ccc}</style></head><body><div id=box><div class=ph id=ph>placeholder</div></div><p id=t>after</p></body></html>";
    let swap = "document.getElementById('box').innerHTML='<div class=real id=real>real content</div>';";
    let data = "document.getElementById('t').setAttribute('data-tick','1');";
    let read = "void document.getElementById('box').offsetHeight;";
    let sc = "document.documentElement.scrollTop=0;";
    let html = "<html><head><style>p{margin:0 0 8px} #s{width:200px;height:80px;overflow:auto;white-space:nowrap} #box{display:inline-block;width:500px;border:1px solid red} .real{height:60px;background:green} .ph{height:10px;background:#ccc}</style></head><body><div id=s><div id=box><div class=ph id=ph>placeholder</div></div></div><canvas id=c width=40 height=40></canvas><p id=t>after</p></body></html>";
    let cases: Vec<(&str, String)> = vec![
        ("io swap+data", format!("new IntersectionObserver(function(){{{swap}{data}}}).observe(document.getElementById('t'));")),
        ("io data | timer swap", format!("new IntersectionObserver(function(){{{data}}}).observe(document.getElementById('box')); setTimeout(function(){{{swap}}},30);")),
        ("ric swap+data", format!("requestIdleCallback(function(){{{swap}{data}}});")),
        ("hidden toggle", "document.getElementById('box').hidden=true; setTimeout(function(){document.getElementById('box').hidden=false; document.getElementById('t').setAttribute('data-tick','1');},30);".to_string()),
        ("shadow swap", format!("var h=document.getElementById('box'); var r=h.attachShadow({{mode:'open'}}); r.innerHTML='<div class=ph>x</div>'; setTimeout(function(){{r.innerHTML='<div style=\"height:60px;background:green\">real</div>'; {data}}},30);")),
        ("class toggle ph->real after read", format!("setTimeout(function(){{ {read} document.getElementById('ph').className='real'; {data} }},10);")),
        ("style write then data", format!("setTimeout(function(){{ document.getElementById('ph').style.height='60px'; {data} }},10);")),
        ("attr hidden swap", format!("setTimeout(function(){{ document.getElementById('ph').setAttribute('hidden',''); {data} }},10);")),
        ("scroll+swap+data", format!("setTimeout(function(){{document.getElementById('s').scrollLeft=100;{swap}{data}}},10);")),
        ("scroll+data | swap+data", format!("setTimeout(function(){{document.getElementById('s').scrollLeft=100;{data}}},10); setTimeout(function(){{{swap}{data}}},40);")),
        ("swap | scroll+data", format!("setTimeout(function(){{{swap}}},10); setTimeout(function(){{document.getElementById('s').scrollLeft=100;{data}}},40);")),
        ("canvas+swap+data", format!("setTimeout(function(){{document.getElementById('c').getContext('2d').fillRect(0,0,9,9);{swap}{data}}},10);")),
        ("swap+canvas+data", format!("setTimeout(function(){{{swap}document.getElementById('c').getContext('2d').fillRect(0,0,9,9);{data}}},10);")),
        ("swap+scroll+read+data", format!("setTimeout(function(){{{swap}document.getElementById('s').scrollLeft=100;{read}{data}}},10);")),
        ("timer swap+data", format!("setTimeout(function(){{{swap}{data}}},10);")),
        ("timer swap+data x2", format!("setTimeout(function(){{{swap}{data}}},10); setTimeout(function(){{{data}}},50);")),
        ("timer swap+data", format!("setTimeout(function(){{{swap}{data}}},10);")),
        ("timer swap+read+data", format!("setTimeout(function(){{{swap}{read}{data}}},10);")),
        ("timer read | timer swap+data", format!("setTimeout(function(){{{read}{data}}},10); setTimeout(function(){{{swap}{data}}},30);")),
        ("timer data x3 | swap", format!("setInterval(function(){{{data}}},5); setTimeout(function(){{{swap}}},40);")),
        ("timer swap | interval data", format!("setTimeout(function(){{{swap}}},10); setInterval(function(){{{data}}},7);")),
        ("raf swap+data", format!("requestAnimationFrame(function(){{{swap}{data}}});")),
        ("raf read | timer swap", format!("requestAnimationFrame(function(){{{read}{data}}}); setTimeout(function(){{{swap}}},30);")),
        ("promise swap+data", format!("setTimeout(function(){{Promise.resolve().then(function(){{{swap}{read}}}).then(function(){{{data}}});}},10);")),
        ("timer swap+scroll+data", format!("setTimeout(function(){{{swap}{sc}window.scrollTo(0,0);{data}}},10);")),
        ("mo swap", format!("new MutationObserver(function(){{{read}{data}}}).observe(document.getElementById('t'),{{attributes:true}}); setTimeout(function(){{{data}{swap}}},10);")),
        ("ro swap", format!("new ResizeObserver(function(){{{data}}}).observe(document.getElementById('box')); setTimeout(function(){{{swap}}},10);")),
    ];
    for (name, script) in cases {
        let _mode = ModeGuard::set(Mode::Off);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        engine.load_html(view, html).expect("load_html");
        engine.execute_script(view, &script).expect("script");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for _ in 0..12 {
            rt.block_on(engine.pump_live(view, 20));
        }
        let shown = format!("{:?}", engine.views[&view].display_list.as_ref().unwrap().commands);
        let skips = engine.views[&view].lay.empty_skips.get();
        let has_real = engine.execute_script(view, "String(!!document.getElementById('real'))").unwrap();
        engine.relayout(view).expect("relayout");
        let fresh = format!("{:?}", engine.views[&view].display_list.as_ref().unwrap().commands);
        assert_eq!(shown, fresh, "CASE {name}: skips={skips} real={has_real}: the list shown is stale");
    }
}

/// Talos's yahoo mover on #1669 (forced_reuse=hit 2 -> 29, the widget's child never appended): a
/// forced layout, then a write that changes the box (a child, a style) in the same task, then a read
/// or an observer. What the page reads and what an observer fires on is the DOM as written, never the
/// tree the forced layout built before the write. Run by the engine unit suite
/// (`cargo test -p rustkit-engine --lib rebuild_empty_skip_tests`).
#[test]
fn a_write_after_a_forced_layout_is_seen_by_the_next_read_and_observer() {
    let html = "<html><head><style>body{margin:0} #box{width:200px;border:1px solid red} .real{height:60px;background:green} .ph{height:10px;background:#ccc}</style></head><body><div id=box><div class=ph id=ph>placeholder</div></div><p id=t>after</p></body></html>";
    let read = "document.getElementById('box').offsetHeight";
    let cases: Vec<(&str, String, &str)> = vec![
        ("child_list", format!("var a={read}; var d=document.createElement('div'); d.className='real'; document.getElementById('box').appendChild(d); var b={read}; return a+'>'+b"), "12>72"),
        ("style", format!("var a={read}; document.getElementById('ph').style.height='60px'; var b={read}; return a+'>'+b"), "12>62"),
        ("body child_list", "var a=document.body.offsetHeight; var d=document.createElement('div'); d.style.height='50px'; document.body.appendChild(d); var b=document.body.offsetHeight; return a+'>'+b".to_string(), "?"),
        ("read, write, read, write, read", format!("var a={read}; document.getElementById('ph').style.height='30px'; var b={read}; document.getElementById('ph').style.height='60px'; var c={read}; return a+'>'+b+'>'+c"), "12>32>62"),
    ];
    for (name, script, want) in cases {
        for timer in [false, true] {
            let _mode = ModeGuard::set(Mode::Off);
            let mut engine = Engine::new(EngineConfig::default()).expect("engine");
            let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
            engine.load_html(view, html).expect("load_html");
            let got = if timer {
                engine
                    .execute_script(view, &format!("window.__r=''; setTimeout(function(){{window.__r=(function(){{{script}}})();}},10);"))
                    .expect("script");
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                for _ in 0..6 {
                    rt.block_on(engine.pump_live(view, 20));
                }
                engine.execute_script(view, "String(window.__r)").expect("read").to_string()
            } else {
                engine.execute_script(view, &format!("String((function(){{{script}}})())")).expect("script").to_string()
            };
            let got = got.trim_start_matches("String(\"").trim_end_matches("\")").to_string();
            if want != "?" {
                assert_eq!(got, want, "CASE {name} timer={timer}: the read after the write saw an older tree");
            } else {
                let (a, b) = got.split_once('>').expect("a>b");
                // 50px child + the last <p>'s 16px bottom margin, which no longer collapses out through the body.
                assert_eq!(b.parse::<i32>().unwrap() - a.parse::<i32>().unwrap(), 66, "CASE {name} timer={timer}: got {got}");
            }
        }
    }
}

/// The observer half of the same shape: a read forces a layout, the task then writes a child, and a
/// ResizeObserver on the container must report the new size (the box the page ends up with).
#[test]
fn a_resize_observer_fires_for_a_write_after_a_forced_layout() {
    let html = "<html><head><style>body{margin:0} #box{width:200px} .real{height:60px;background:green} .ph{height:10px;background:#ccc}</style></head><body><div id=box><div class=ph id=ph>placeholder</div></div><p id=t>after</p></body></html>";
    let write = "var d=document.createElement('div'); d.className='real'; document.getElementById('box').appendChild(d);";
    let cases = [
        ("read+append", format!("void document.getElementById('box').offsetHeight; {write}")),
        ("read+append+read", format!("void document.getElementById('box').offsetHeight; {write} void document.getElementById('box').offsetHeight;")),
        ("read+append+data", format!("void document.getElementById('box').offsetHeight; {write} document.getElementById('t').setAttribute('data-x','1');")),
        ("append+read+data", format!("{write} void document.getElementById('box').offsetHeight; document.getElementById('t').setAttribute('data-x','1');")),
    ];
    for (name, task) in cases {
        let _mode = ModeGuard::set(Mode::Off);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        engine.load_html(view, html).expect("load_html");
        engine
            .execute_script(
                view,
                &format!("window.__ro=[]; new ResizeObserver(function(es){{window.__ro.push(Math.round(es[0].contentRect.height));}}).observe(document.getElementById('box')); setTimeout(function(){{{task}}},30);"),
            )
            .expect("script");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for _ in 0..8 {
            rt.block_on(engine.pump_live(view, 20));
        }
        let got = engine.execute_script(view, "window.__ro.join(',')").expect("read").to_string();
        assert!(got.ends_with("70\")"), "CASE {name}: the observer saw {got}, not the 70px box the page has");
    }
}

/// A write the mutation log has no record of (here a shadow tree's) must not be taken for "no change":
/// after a forced layout, the read that follows sees the box the write made.
#[test]
fn an_unrecorded_write_after_a_forced_layout_is_seen() {
    let html = "<html><head><style>body{margin:0}</style></head><body><div id=h></div><p id=t>after</p></body></html>";
    let cases = [
        ("shadow child", "var h=document.getElementById('h'); var r=h.attachShadow({mode:'open'}); r.innerHTML='<div style=\"height:10px\"></div>'; var a=h.offsetHeight; r.innerHTML='<div style=\"height:60px\"></div>'; return a+'>'+h.offsetHeight;", "10>60"),
        ("shadow style", "var h=document.getElementById('h'); var r=h.attachShadow({mode:'open'}); r.innerHTML='<div id=i style=\"height:10px\"></div>'; var a=h.offsetHeight; r.getElementById('i').style.height='60px'; return a+'>'+h.offsetHeight;", "10>60"),
        ("custom element", "customElements.define('x-w', class extends HTMLElement{connectedCallback(){this.attachShadow({mode:'open'}).innerHTML='<div style=\"height:10px\"></div>';}}); var h=document.getElementById('h'); h.innerHTML='<x-w id=w></x-w>'; var a=h.offsetHeight; var w=document.getElementById('w'); w.shadowRoot.innerHTML='<div style=\"height:60px\"></div>'; return a+'>'+h.offsetHeight;", "10>60"),
    ];
    for (name, script, want) in cases {
        let _mode = ModeGuard::set(Mode::Off);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        engine.load_html(view, html).expect("load_html");
        let got = engine.execute_script(view, &format!("String((function(){{{script}}})())")).expect("script").to_string();
        assert!(got.contains(want), "CASE {name}: got {got}, want {want}");
    }
}

/// Atlas #2668: a task whose relayout is skipped (an unread `data-*` write) must still deliver what an
/// observer registered in it reports: the initial IntersectionObserver and ResizeObserver entries, and
/// the same again in a task after the page is idle. Run by the engine unit suite.
#[test]
fn a_skipped_relayout_still_delivers_observer_callbacks() {
    let html = "<html><head><style>body{margin:0} #box{width:200px;height:40px;background:#ccc}</style></head><body><div id=box></div><p id=t>after</p></body></html>";
    let data = "document.getElementById('t').setAttribute('data-tick','1');";
    let cases = [
        ("io then data, one task", format!("window.__n=[]; new IntersectionObserver(function(es){{__n.push('io:'+es[0].isIntersecting);}}).observe(document.getElementById('box')); {data}")),
        ("ro then data, one task", format!("window.__n=[]; new ResizeObserver(function(es){{__n.push('ro:'+Math.round(es[0].contentRect.height));}}).observe(document.getElementById('box')); {data}")),
        ("io, data in a later timer", format!("window.__n=[]; new IntersectionObserver(function(es){{__n.push('io:'+es[0].isIntersecting);}}).observe(document.getElementById('box')); setTimeout(function(){{{data}}},30);")),
        ("ro, data in a later timer", format!("window.__n=[]; new ResizeObserver(function(es){{__n.push('ro:'+Math.round(es[0].contentRect.height));}}).observe(document.getElementById('box')); setTimeout(function(){{{data}}},30);")),
        ("observe in a timer, data in the same task", format!("window.__n=[]; setTimeout(function(){{ new IntersectionObserver(function(es){{__n.push('io:'+es[0].isIntersecting);}}).observe(document.getElementById('box')); new ResizeObserver(function(es){{__n.push('ro:'+Math.round(es[0].contentRect.height));}}).observe(document.getElementById('box')); {data} }},30);")),
        ("observe, then style via data attr after idle", format!("window.__n=[]; new ResizeObserver(function(es){{__n.push('ro:'+Math.round(es[0].contentRect.height));}}).observe(document.getElementById('box')); setTimeout(function(){{{data}}},30); setTimeout(function(){{{data}}},80);")),
    ];
    for (name, script) in cases {
        let _mode = ModeGuard::set(Mode::Off);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        engine.load_html(view, html).expect("load_html");
        engine.execute_script(view, &script).expect("script");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for _ in 0..10 {
            rt.block_on(engine.pump_live(view, 20));
        }
        let got = engine.execute_script(view, "__n.join(',')").expect("read").to_string();
        let skips = engine.views[&view].lay.empty_skips.get();
        assert!(skips >= 1, "CASE {name}: no relayout was skipped, so the case does not test the skip");
        let want = if name.contains("observe in a timer") { "io:true" } else if name.starts_with("io") { "io:true" } else { "ro:40" };
        assert!(got.contains(want), "CASE {name}: skips={skips}: the observer reported {got:?}, wanted {want}");
        if name.contains("observe in a timer") {
            assert!(got.contains("ro:40"), "CASE {name}: skips={skips}: {got:?}");
        }
    }
}
