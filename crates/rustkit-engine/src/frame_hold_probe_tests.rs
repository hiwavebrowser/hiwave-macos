//! MEM-SPEEDO local probe (not for merge): which frame-page feature keeps a
//! removed frame's document alive?
use super::*;
use crate::script_net_tests::serve_routes;
use std::collections::HashMap;
use std::rc::Weak;

fn held(child_script: &str) -> usize { held_with(child_script, REMOVE) }

const REMOVE: &str = "<!doctype html><body><script>
var n = 0;
function one() {
  if (n === 3) { window.finished = true; return; }
  n++;
  var f = document.createElement('iframe');
  f.onload = function () { setTimeout(function () { f.remove(); f = null; setTimeout(one, 0); }, 30); };
  f.src = '/child.html';
  document.body.appendChild(f);
}
one();
</script></body>";

// Speedometer's runner: one frame per iteration, navigated for each suite (frame.src again), with
// a Page wrapper holding the element and the onload set per suite.
const NAVIGATE: &str = "<!doctype html><body><script>
var n = 0, f = document.createElement('iframe'), page = { _frame: f };
document.body.insertBefore(f, document.body.firstChild);
function one() {
  if (n === 4) { f.remove(); window.finished = true; return; }
  n++;
  new Promise(function (resolve) {
    page._frame.onload = async function () { await Promise.resolve(page._frame.contentDocument.body.getBoundingClientRect()); resolve(); };
    page._frame.src = '/child.html?n=' + n;
  }).then(function () { setTimeout(one, 30); });
}
one();
</script></body>";

fn held_with(child_script: &str, page: &str) -> usize {
    let child = format!("<!doctype html><body><div id=c>child</div><input id=i><script>{child_script}</script></body>");
    let server = serve_routes(vec![("/", "text/html", page.to_string()), ("/child.html", "text/html", child)]);
    let mode = if page.contains("f.remove(); f = null") { "rm" } else { "nav" };
    let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let mut seen: HashMap<*const Document, Weak<Document>> = HashMap::new();
    for _ in 0..600 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.block_on(engine.pump_live_real(view, 20));
        for (id, v) in &engine.views {
            if *id != view {
                if let Some(doc) = v.document.as_ref() {
                    seen.entry(Rc::as_ptr(doc)).or_insert_with(|| Rc::downgrade(doc));
                }
            }
        }
        if engine.execute_script(view, "window.finished === true").unwrap() == "Boolean(true)" {
            break;
        }
    }
    for _ in 0..5 {
        rt.block_on(engine.pump_live_real(view, 20));
    }
    boa_gc::force_collect();
    boa_gc::force_collect();
    let live = seen.values().filter(|d| d.strong_count() > 0).count();
    eprintln!("HOLD {mode} {:>2}/{} {}", live, seen.len(), child_script.chars().take(90).collect::<String>());
    live
}

#[test]
fn probe_features() {
    let cases = [
        "1;",
        "setInterval(function () { window.t = 1; }, 10);",
        "setTimeout(function () { window.t = 1; }, 600000);",
        "(function loop() { requestAnimationFrame(loop); })();",
        "new MutationObserver(function () {}).observe(document.body, { childList: true, subtree: true });",
        "new ResizeObserver(function () {}).observe(document.body);",
        "new IntersectionObserver(function () {}).observe(document.body);",
        "new Promise(function () {}); Promise.resolve().then(function () { window.p = 1; });",
        "window.addEventListener('resize', function () {}); document.addEventListener('click', function () {});",
        "parent.addEventListener('message', function () {});",
        "document.getElementById('i').focus();",
        "var s = document.createElement('style'); s.textContent = '@keyframes k { from { opacity: 0 } to { opacity: 1 } } #c { animation: k 10s infinite; }'; document.head.appendChild(s);",
        "fetch('/child.html').then(function (r) { return r.text(); });",
        "var x = new XMLHttpRequest(); x.open('GET', '/child.html'); x.send();",
        "var mc = new MessageChannel(); mc.port1.onmessage = function () {}; mc.port2.postMessage(1);",
        "window.postMessage('hi', '*'); window.onmessage = function () {};",
        "try { localStorage.setItem('k', 'v'); } catch (e) {}",
        "history.pushState({}, '', '#x');",
        "document.getElementById('c').attachShadow({ mode: 'open' }).innerHTML = '<b>s</b>';",
        "customElements.define('x-e', class extends HTMLElement {}); document.body.appendChild(document.createElement('x-e'));",
        "queueMicrotask(function () {}); performance.mark('m'); console.log('x');",
        "var img = new Image(); img.src = '/child.html';",
        "document.getElementById('c').getBoundingClientRect(); getComputedStyle(document.body).color;",
        "var c = document.createElement('canvas'); c.getContext('2d').fillRect(0,0,1,1); document.body.appendChild(c);",
    ];
    for c in cases {
        held(c);
    }
}

const NAV_PLAIN: &str = "<!doctype html><body><script>
var n = 0, f = document.createElement('iframe');
document.body.appendChild(f);
f.onload = function () { if (n === 4) { f.remove(); window.finished = true; return; } n++; setTimeout(function () { f.src = '/child.html?n=' + n; }, 30); };
f.src = '/child.html?n=0';
</script></body>";

const NAV_NO_REMOVE: &str = "<!doctype html><body><script>
var n = 0, f = document.createElement('iframe');
document.body.appendChild(f);
f.onload = function () { if (n === 4) { window.finished = true; return; } n++; setTimeout(function () { f.src = '/child.html?n=' + n; }, 30); };
f.src = '/child.html?n=0';
</script></body>";

const NAV_LOCATION: &str = "<!doctype html><body><script>
var n = 0, f = document.createElement('iframe');
document.body.appendChild(f);
f.onload = function () { if (n === 4) { f.remove(); window.finished = true; return; } n++; setTimeout(function () { f.contentWindow.location.href = '/child.html?n=' + n; }, 30); };
f.src = '/child.html?n=0';
</script></body>";

fn nav_variant(onload_body: &str, blank_first: bool) -> String {
    format!("<!doctype html><body><script>
var n = 0, f = document.createElement('iframe');
{insert}
function one() {{
  if (n === 4) {{ f.remove(); window.finished = true; return; }}
  n++;
  f.onload = {onload_body};
  f.src = '/child.html?n=' + n;
  {insert_late}
}}
function next() {{ setTimeout(one, 30); }}
one();
</script></body>", insert = if blank_first { "document.body.appendChild(f);" } else { "" },
        insert_late = if blank_first { "" } else { "if (!f.parentNode) document.body.appendChild(f);" })
}

#[test]
fn probe_navigation_bisect() {
    for (label, body, blank) in [
        ("blank-first, sync onload", "function () { next(); }", true),
        ("late insert, sync onload", "function () { next(); }", false),
        ("blank-first, async onload", "async function () { await 0; next(); }", true),
        ("blank-first, onload reads contentDocument", "function () { f.contentDocument.body.getBoundingClientRect(); next(); }", true),
        ("blank-first, onload reads contentWindow", "function () { f.contentWindow.document; next(); }", true),
        ("late insert, onload reads contentDocument", "function () { f.contentDocument.body.getBoundingClientRect(); next(); }", false),
    ] {
        eprintln!("-- {label}");
        held_with("1;", &nav_variant(body, blank));
    }
}

#[test]
fn probe_navigation_bisect2() {
    for (label, body) in [
        ("contentDocument", "function () { f.contentDocument; next(); }"),
        ("contentDocument.body", "function () { f.contentDocument.body; next(); }"),
        ("child gBCR from child", "function () { f.contentWindow.eval('document.body.getBoundingClientRect()'); next(); }"),
        ("contentDocument.body.gBCR", "function () { f.contentDocument.body.getBoundingClientRect(); next(); }"),
        ("contentDocument.getElementById", "function () { f.contentDocument.getElementById('c'); next(); }"),
        ("contentDocument.body.textContent", "function () { f.contentDocument.body.textContent; next(); }"),
    ] {
        eprintln!("-- {label}");
        held_with("1;", &nav_variant(body, true));
    }
}

#[test]
fn probe_navigation_ic() {
    for (label, body) in [
        ("fresh function per access", "function () { (new Function('f', 'return f.contentDocument.body'))(f); next(); }"),
        ("same site", "function () { f.contentDocument.body; next(); }"),
        ("computed key, same site", "function () { var k = 'bo' + 'dy'; f.contentDocument[k]; next(); }"),
        ("Reflect.get", "function () { Reflect.get(f.contentDocument, 'body'); next(); }"),
    ] {
        eprintln!("-- {label}");
        held_with("1;", &nav_variant(body, true));
    }
}

#[test]
fn probe_navigation_plain() {
    eprintln!("-- plain src, then removed"); held_with("1;", NAV_PLAIN);
    eprintln!("-- plain src, kept"); held_with("1;", NAV_NO_REMOVE);
    eprintln!("-- location.href, then removed"); held_with("1;", NAV_LOCATION);
}

#[test]
fn probe_navigation() {
    for c in ["1;", "(function loop() { requestAnimationFrame(loop); })();", "window.addEventListener('resize', function () {});"] {
        held_with(c, NAVIGATE);
    }
}
