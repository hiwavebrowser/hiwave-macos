//! After a navigation one document and one realm are alive, whatever the page left behind held:
//! exact counts (`rustkit_flight::live`), so one page kept is a failure at any page size.
//!
//! Each page uses one thing that outlives the script that made it. It is left once it has gone
//! idle, and once while its load is still waiting for a script the server holds back.

use super::*;
use crate::script_net_tests::serve_routes;
use rustkit_flight::live::{on_this_thread, What};

/// What a page may hold on to, by name.
const HOLDERS: &[(&str, &str)] = &[
    ("nothing", ""),
    ("a timer", "setTimeout(function () { document.title = 'late'; }, 60000); setInterval(function () { document.title += 1; }, 10);"),
    ("a frame callback", "(function f() { document.body.title = 'f'; requestAnimationFrame(f); })();"),
    ("an idle callback", "requestIdleCallback(function () { document.title = 'idle'; }, { timeout: 60000 });"),
    ("a listener", "window.addEventListener('scroll', function () { document.title = 's'; }); document.addEventListener('click', console.log);"),
    ("observers", "new MutationObserver(console.log).observe(document, { subtree: true, childList: true }); \
        new ResizeObserver(console.log).observe(document.body); new IntersectionObserver(console.log).observe(document.body);"),
    ("a fetch in flight", "fetch('/gate-fetch').then(function (r) { document.title = r.status; });"),
    ("a fetch aborted", "var c = new AbortController(); fetch('/gate-abort', { signal: c.signal }).catch(function (e) { document.title = e.name; }); c.abort();"),
    ("an XHR in flight", "var x = new XMLHttpRequest(); x.open('GET', '/gate-xhr'); x.onload = function () { document.title = x.status; }; x.send();"),
    ("an image in flight", "var i = new Image(); i.onload = i.onerror = function () { document.title = 'image'; }; i.src = '/gate-image.png';"),
    ("a script in flight", "var s = document.createElement('script'); s.src = '/gate-script.js'; s.onload = function () { document.title = 's'; }; document.head.appendChild(s);"),
    ("a sheet in flight", "var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/gate-sheet.css'; l.onload = function () { document.title = 'l'; }; document.head.appendChild(l);"),
    ("a promise", "window.p = new Promise(function () {}); p.then(function () { document.title = 'p'; }); Promise.reject(new Error('r'));"),
    ("a waiting async function", "(async function () { await new Promise(function (r) { window.r = r; }); document.title = 'a'; })();"),
    ("a worker", "window.w = new Worker(URL.createObjectURL(new Blob(['setInterval(function () { postMessage(1); }, 5)']))); w.onmessage = function () { document.title = 'w'; };"),
    ("a message channel", "window.m = new MessageChannel(); m.port1.onmessage = function () { m.port2.postMessage(1); document.title = 'm'; }; m.port2.postMessage(1);"),
    ("a broadcast channel", "window.b = new BroadcastChannel('b'); b.onmessage = function () { document.title = 'b'; };"),
    ("a canvas", "var k = document.createElement('canvas'); document.body.appendChild(k); k.getContext('2d').fillRect(0, 0, 9, 9); k.toBlob(function () { document.title = 'k'; });"),
    ("a detached tree", "var d = document.createElement('div'); d.innerHTML = '<p><b>x</b></p>'; window.d = d; d.firstChild.owner = d;"),
    ("a shadow tree", "var h = document.createElement('div'); document.body.appendChild(h); h.attachShadow({ mode: 'open' }).innerHTML = '<slot></slot><p>s</p>';"),
    ("a custom element", "customElements.define('x-y', class extends HTMLElement { connectedCallback() { this.t = setInterval(() => { this.title = 't'; }, 9); } }); document.body.appendChild(document.createElement('x-y'));"),
    ("an animation", "document.body.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 60000, iterations: Infinity }).onfinish = function () { document.title = 'n'; };"),
    ("a parsed document", "window.q = new DOMParser().parseFromString('<p>q</p>', 'text/html'); window.i = document.implementation.createHTMLDocument('i');"),
    ("a frame", "var f = document.createElement('iframe'); f.srcdoc = '<p>f</p>'; document.body.appendChild(f);"),
    ("weak references", "window.wr = new WeakRef(document.body); window.fr = new FinalizationRegistry(console.log); fr.register(document.body, 1); new WeakMap().set(document, document.body);"),
    ("a stopped script", "setTimeout(function () { var a = []; for (;;) { a.push(document); if (a.length > 1e4) { a = []; } } }, 0);"),
];

const NEXT: &str = "<html><body><p>next</p></body></html>";

fn left_alive(holder: &str, mid_load: bool) -> (i64, i64) {
    let held = if mid_load { "<script src='/gate-parser.js'></script>" } else { "" };
    let page = format!("<html><head></head><body><p>one</p><script>{holder}</script>{held}</body></html>");
    let server = serve_routes(vec![("/", "text/html", page), ("/next", "text/html", NEXT.into())]);
    // The last case's engine is dropped; what its page left on the collector's heap goes now.
    for _ in 0..2 {
        boa_gc::force_collect();
    }
    let before = (on_this_thread(What::Document), on_this_thread(What::Realm));
    let config = EngineConfig {
        script_budget_ms: 200,
        interrupt_scripts_at_budget: true,
        live_script_stop_ms: Some(200),
        timer_horizon_ms: LIVE_TIMER_HORIZON_MS,
        post_load_requests_live: true,
        ..EngineConfig::default()
    };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let url = |path: &str| Url::parse(&format!("http://127.0.0.1:{}{path}", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        // A load the server holds back never finishes: it is dropped, as a new navigation does.
        let _ = tokio::time::timeout(std::time::Duration::from_millis(400), engine.load_url_yielding(view, url("/"))).await;
        for _ in 0..4 {
            engine.pump_live(view, 16).await;
        }
        engine.load_url(view, url("/next")).await.expect("next load");
        for _ in 0..4 {
            engine.pump_live(view, 16).await;
        }
    });
    for _ in 0..2 {
        boa_gc::force_collect();
    }
    rt.block_on(engine.pump_live(view, 16));
    (on_this_thread(What::Document) - before.0, on_this_thread(What::Realm) - before.1)
}

/// The counts see a page that is kept: without it, a count stuck at one would pass every case.
#[test]
fn a_page_someone_keeps_is_counted() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let before = on_this_thread(What::Document);
    engine.load_html(view, NEXT).expect("first load");
    let kept = engine.views[&view].document.clone();
    engine.load_html(view, NEXT).expect("next load");
    boa_gc::force_collect();
    assert_eq!(on_this_thread(What::Document) - before, 2, "the page shown and the page kept");
    drop(kept);
    boa_gc::force_collect();
    assert_eq!(on_this_thread(What::Document) - before, 1);
}

fn one_page_is_alive(mid_load: bool) {
    let kept: Vec<String> = HOLDERS
        .iter()
        .filter_map(|(name, script)| {
            let alive = left_alive(script, mid_load);
            (alive != (1, 1)).then(|| format!("{name}: {} documents, {} realms", alive.0, alive.1))
        })
        .collect();
    assert!(kept.is_empty(), "alive after leaving a page with\n  {}", kept.join("\n  "));
}

#[test]
fn a_page_left_idle_is_released_whatever_it_held() {
    one_page_is_alive(false);
}

#[test]
fn a_page_left_while_loading_is_released_whatever_it_held() {
    one_page_is_alive(true);
}
