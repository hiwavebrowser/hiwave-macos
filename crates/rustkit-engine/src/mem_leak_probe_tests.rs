//! MEM-SPEEDO local probe (not for merge): is a removed iframe's realm
//! collected? Uses the frames_stage2 harness.

use super::*;
use crate::script_net_tests::serve_routes;

fn run(page: &str) -> String {
    let routes = vec![
        ("/", "text/html", page.to_string()),
        ("/child.html", "text/html", "<!doctype html><body><div id=c>child</div><script>window.big = new Array(100000).fill(1);</script></body>".to_string()),
    ];
    let server = serve_routes(routes);
    let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    for _ in 0..400 {
        rt.block_on(engine.pump_live(view, 20));
        if engine.execute_script(view, "window.finished === true").unwrap() == "Boolean(true)" {
            break;
        }
    }
    for _ in 0..5 {
        rt.block_on(engine.pump_live(view, 20));
    }
    let frames: usize = engine.views.values().map(|v| v.frames.len()).sum();
    format!("finished={} views={} frames={} {}", engine.execute_script(view, "window.finished").unwrap(),
        engine.views.len(), frames, rustkit_js::mem_diag::line(true))
}

const LOOP: &str = "<!doctype html><body><script>
var n = 0;
function one() {
  if (n === 5) { window.finished = true; return; }
  n++;
  var f = document.createElement('iframe');
  f.onload = function () { HOLD; f.remove(); f = null; setTimeout(one, 0); };
  f.src = '/child.html';
  document.body.appendChild(f);
}
var kept = [];
one();
</script></body>";

#[test]
fn probe_removed_frames_hold_nothing() {
    eprintln!("PROBE none: {}", run(&LOOP.replace("HOLD;", "")));
}

#[test]
fn probe_removed_frames_parent_holds_window() {
    eprintln!("PROBE window: {}", run(&LOOP.replace("HOLD;", "kept.push(f.contentWindow);")));
}

#[test]
fn probe_removed_frames_parent_holds_document() {
    eprintln!("PROBE document: {}", run(&LOOP.replace("HOLD;", "kept.push(f.contentDocument);")));
}
