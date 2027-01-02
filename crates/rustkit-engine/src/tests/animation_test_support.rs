//! Shared headless animation and transition fixtures.

use super::{Bounds, Engine, EngineConfig, EngineViewId, Url};
use crate::script_net_tests::serve_routes;

pub(super) fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

pub(super) fn load(page: &str) -> (Engine, EngineViewId, crate::script_net_tests::Server) {
    load_at(page, 800, 600)
}

pub(super) fn load_at(
    page: &str,
    width: u32,
    height: u32,
) -> (Engine, EngineViewId, crate::script_net_tests::Server) {
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds::new(0, 0, width, height))
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt().block_on(engine.load_url(view, url)).expect("load_url");
    (engine, view, server)
}

pub(super) fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine
        .execute_script(view, &format!("String({expr})"))
        .unwrap();
    value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value)
        .to_string()
}

/// Advance the live page in steps of virtual time.
pub(super) fn pump(engine: &mut Engine, view: EngineViewId, total: u64, step: u64) {
    let rt = rt();
    let mut t = 0;
    while t < total {
        rt.block_on(engine.pump_live(view, step));
        t += step;
    }
}

/// The oracle's page: `#h` 100x50, 16px text, a gradient background that
/// does not repeat, `transition: all 100ms linear`, and `css` after.
pub(super) fn page(css: &str) -> String {
    format!(
        "<!doctype html><style>body{{margin:0}}\
#h{{width:100px;height:50px;font:16px sans-serif;background:linear-gradient(red,blue) no-repeat;\
transition:all 100ms linear}}{css}</style><div id=h>text</div>\
<script>var h=document.getElementById('h');window.log=[];\
['transitionrun','transitionstart','transitionend','transitioncancel'].forEach(function(t){{\
h.addEventListener(t,function(e){{log.push(e.type.slice(10)+':'+e.propertyName)}})}});</script>"
    )
}

pub(super) fn computed(engine: &mut Engine, view: EngineViewId, prop: &str) -> String {
    read(
        engine,
        view,
        &format!("getComputedStyle(h).getPropertyValue('{prop}')"),
    )
}

/// `read` at 50 ms; the transitions running (sorted); after the end, the
/// events (sorted) and `read`'s end value.
pub(super) fn run_case(css: &str, read_prop: &str) -> (String, Vec<String>, Vec<String>, String) {
    let (mut engine, view, _server) = load(&page(css));
    engine
        .execute_script(
            view,
            &format!("h.classList.add('on');getComputedStyle(h).getPropertyValue('{read_prop}')"),
        )
        .unwrap();
    pump(&mut engine, view, 50, 10);
    let mid = computed(&mut engine, view, read_prop);
    let mut names: Vec<String> = read(
        &mut engine,
        view,
        "h.getAnimations().map(function(a){return a.transitionProperty}).join()",
    )
    .split(',')
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .collect();
    names.sort();
    pump(&mut engine, view, 100, 10);
    let mut events: Vec<String> = read(&mut engine, view, "log.join()")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    events.sort();
    let end = computed(&mut engine, view, read_prop);
    (mid, names, events, end)
}

/// Chrome 148's midpoint and end; `props` transition, each firing run,
/// start and end once.
pub(super) fn check(css: &str, read_prop: &str, props: &[&str], chrome_mid: &str, chrome_end: &str) {
    let (mid, names, events, end) = run_case(css, read_prop);
    assert_eq!(mid, chrome_mid, "{css}: {read_prop} at 50 ms");
    let mut want: Vec<String> = props.iter().map(|p| p.to_string()).collect();
    want.sort();
    assert_eq!(names, want, "{css}: the transitions running");
    let mut want_events: Vec<String> = props
        .iter()
        .flat_map(|p| [format!("end:{p}"), format!("run:{p}"), format!("start:{p}")])
        .collect();
    want_events.sort();
    assert_eq!(events, want_events, "{css}: the events");
    assert_eq!(end, chrome_end, "{css}: {read_prop} at the end");
}

/// Chrome 148 starts no transition: the value is the end value at once.
pub(super) fn check_discrete(css: &str, read_prop: &str, chrome_end: &str) {
    let (mid, names, events, end) = run_case(css, read_prop);
    assert_eq!(
        (mid.as_str(), names.len(), events.len()),
        (chrome_end, 0, 0),
        "{css}: no transition"
    );
    assert_eq!(end, chrome_end, "{css}");
}
