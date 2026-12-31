//! OBSERVER-TICK-SKIP: the observer tick skips its reads when nothing it reads changed, so
//! everything that moves a target without script touching the observer must still wake it:
//! CSS transitions and keyframe animations on `transform` and `top`, an iframe resized by
//! script, a target removed and put back at the same geometry. Expected logs are Chrome for
//! Testing 148.0.7778.216 (`obs_tx.mjs`, `obs_tx2.mjs`: IntersectionObserver
//! `true:1,false:0` for a moved-away target, `true:1,false:0,true:1` for remove and re-insert,
//! ResizeObserver heights `100,150` for an iframe resized by script). Run by
//! `cargo test -p rustkit-engine --lib --features headless observer_tick_skip_tests`
//! (batch gate stage 1).

use super::*;
use crate::script_net_tests::serve_routes;

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

fn load(page: &str) -> (Engine, EngineViewId, crate::script_net_tests::Server) {
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt().block_on(engine.load_url(view, url)).expect("load_url");
    (engine, view, server)
}

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

fn pump(engine: &mut Engine, view: EngineViewId, total: u64, step: u64) {
    let rt = rt();
    let mut t = 0;
    while t < total {
        rt.block_on(engine.pump_live(view, step));
        t += step;
    }
}

const BASE: &str = "body{margin:0;height:2000px}#t{position:absolute;left:0;top:0;width:100px;height:100px;\
background:red}";
const OBSERVE: &str = "<script>window.log=[];new IntersectionObserver(function(es){es.forEach(function(e){\
log.push(e.isIntersecting+':'+e.intersectionRatio)})}).observe(document.getElementById('t'));</script>";

/// The target moves out of the viewport by `change` (a class toggle) with no script reading
/// anything: the observer still reports it.
fn moved_away(style: &str, change: &str) -> String {
    let page = format!("<!doctype html><style>{BASE}{style}</style><div id=t></div>{OBSERVE}");
    let (mut engine, view, _server) = load(&page);
    pump(&mut engine, view, 100, 16);
    engine.execute_script(view, change).unwrap();
    pump(&mut engine, view, 700, 16);
    read(&mut engine, view, "log.join()")
}

#[test]
fn a_transform_transition_that_leaves_the_viewport_is_reported() {
    let style = "#t.go{transform:translateY(900px);transition:transform .3s linear}";
    assert_eq!(moved_away(style, "document.getElementById('t').className='go'"), "true:1,false:0");
}

#[test]
fn a_top_transition_that_leaves_the_viewport_is_reported() {
    let style = "#t.go{top:900px;transition:top .3s linear}";
    assert_eq!(moved_away(style, "document.getElementById('t').className='go'"), "true:1,false:0");
}

#[test]
fn a_keyframe_animation_that_leaves_the_viewport_is_reported() {
    let style = "@keyframes mv{to{transform:translateY(900px)}}#t.go{animation:mv .3s linear forwards}";
    assert_eq!(moved_away(style, "document.getElementById('t').className='go'"), "true:1,false:0");
}

#[test]
fn a_target_removed_and_put_back_at_the_same_place_reports_both_changes() {
    let page = format!("<!doctype html><style>{BASE}</style><div id=t></div>{OBSERVE}");
    let (mut engine, view, _server) = load(&page);
    pump(&mut engine, view, 100, 16);
    engine
        .execute_script(
            view,
            "var t=document.getElementById('t'),p=t.parentNode;p.removeChild(t);setTimeout(function(){p.appendChild(t)},100);",
        )
        .unwrap();
    pump(&mut engine, view, 500, 16);
    assert_eq!(read(&mut engine, view, "log.join()"), "true:1,false:0,true:1");
}

#[test]
fn an_iframe_resized_by_script_is_reported_to_a_resize_observer() {
    let page = format!(
        "<!doctype html><style>{BASE}</style><iframe id=t style='position:absolute;left:0;top:0;width:100px;\
height:100px'></iframe><script>window.ro=[];new ResizeObserver(function(es){{es.forEach(function(e){{\
ro.push(e.contentRect.height)}})}}).observe(document.getElementById('t'));</script>"
    );
    let (mut engine, view, _server) = load(&page);
    pump(&mut engine, view, 100, 16);
    engine.execute_script(view, "document.getElementById('t').style.height='150px'").unwrap();
    pump(&mut engine, view, 200, 16);
    assert_eq!(read(&mut engine, view, "ro.join()"), "100,150");
}

#[test]
fn an_idle_page_with_observers_reads_no_rectangles() {
    let page = format!(
        "<!doctype html><style>{BASE}</style><div id=t></div>{OBSERVE}<script>\
new ResizeObserver(function(){{}}).observe(document.getElementById('t'));</script>"
    );
    let (mut engine, view, _server) = load(&page);
    pump(&mut engine, view, 200, 16);
    engine
        .execute_script(
            view,
            "window.reads=0;var r0=Element.prototype.getBoundingClientRect;\
Element.prototype.getBoundingClientRect=function(){reads++;return r0.apply(this,arguments)};\
var c0=window.getComputedStyle;window.getComputedStyle=function(){reads++;return c0.apply(this,arguments)};1",
        )
        .unwrap();
    rustkit_js::set_host_call_timing(true);
    let before = observed();
    pump(&mut engine, view, 320, 16);
    assert_eq!(observed() - before, 0, "nothing moved: no target is read");
    rustkit_js::set_host_call_timing(false);
    assert_eq!(read(&mut engine, view, "reads"), "0", "nothing moved: no target is read");
}

/// The observers' reads of a target so far (`__rk.observedBox`), one host call each.
fn observed() -> u64 {
    rustkit_js::host_call_rows().iter().filter(|r| r.op == "observed").map(|r| r.calls).sum()
}

/// The host calls of a scroll on a page that observes 200 elements in a hidden part, each `depth`
/// elements below its top: all of them, and the observer's reads.
fn calls_of_a_scroll(depth: usize) -> (u64, u64) {
    let page = format!(
        "<!doctype html><style>{BASE}</style><div id=t></div><div id=h style='display:none'></div>{OBSERVE}<script>\
var io=new IntersectionObserver(function(){{}});for(var i=0;i<200;i++){{var p=document.getElementById('h');\
for(var d=0;d<{depth};d++)p=p.appendChild(document.createElement('div'));io.observe(p)}}</script>"
    );
    let (mut engine, view, _server) = load(&page);
    pump(&mut engine, view, 200, 16);
    rustkit_js::set_host_call_timing(true);
    let (before, reads) = (rustkit_js::host_call_totals(), observed());
    engine.execute_script(view, "scrollTo(0,500);1").unwrap();
    pump(&mut engine, view, 100, 16);
    let calls = (rustkit_js::host_call_totals().since(&before).calls, observed() - reads);
    rustkit_js::set_host_call_timing(false);
    assert_eq!(read(&mut engine, view, "log.join()"), "true:1,false:0", "the scroll was reported");
    calls
}

/// OBSERVER-ONE-CALL: a page with many hidden targets (a page kept in the document under another) pays
/// for each of them at every layout and scroll.
#[test]
fn a_target_costs_a_tick_one_host_call_however_deep_it_is_hidden() {
    let (shallow, reads) = calls_of_a_scroll(1);
    assert_eq!(reads, 201, "one read of each target");
    let (deep, deep_reads) = calls_of_a_scroll(40);
    assert_eq!(deep_reads, 201);
    assert!(deep <= shallow + 10, "{deep} host calls for targets 40 deep, {shallow} for targets 1 deep");
    assert!(shallow <= 201 + 100, "{shallow} host calls for 201 targets");
}

/// Of a page with 50 targets, script observes one more: the timer's tick and the engine's after it
/// read that one, not the 51 twice.
#[test]
fn one_more_target_is_one_read() {
    let page = format!(
        "<!doctype html><style>{BASE}</style><div id=t></div>{OBSERVE}<script>window.seen=0;\
var io=new IntersectionObserver(function(es){{seen+=es.length}});for(var i=0;i<50;i++)\
io.observe(document.body.appendChild(document.createElement('i')));\
var last=document.body.appendChild(document.createElement('b'));</script>"
    );
    let (mut engine, view, _server) = load(&page);
    pump(&mut engine, view, 200, 16);
    assert_eq!(read(&mut engine, view, "seen"), "50");
    rustkit_js::set_host_call_timing(true);
    let before = observed();
    engine.execute_script(view, "io.observe(last);1").unwrap();
    pump(&mut engine, view, 100, 16);
    let reads = observed() - before;
    rustkit_js::set_host_call_timing(false);
    assert_eq!(read(&mut engine, view, "seen"), "51", "the new target is reported");
    assert_eq!(reads, 1);
}

#[test]
fn a_resize_target_observed_on_a_still_page_is_reported() {
    let page = format!(
        "<!doctype html><style>{BASE}</style><div id=t></div>{OBSERVE}<script>window.ro=[];\
var r=new ResizeObserver(function(es){{es.forEach(function(e){{ro.push(e.target.id+e.contentRect.width)}})}});\
r.observe(document.getElementById('t'));</script><p id=p style='width:70px'></p>"
    );
    let (mut engine, view, _server) = load(&page);
    pump(&mut engine, view, 200, 16);
    engine.execute_script(view, "r.observe(document.getElementById('p'));1").unwrap();
    pump(&mut engine, view, 100, 16);
    assert_eq!(read(&mut engine, view, "ro.join()"), "t100,p70");
}
