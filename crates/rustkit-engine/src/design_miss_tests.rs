//! MotionMark Design's shape (MotionMark 1.3.2 `tests/core/resources/design.js` on
//! `tests/text/design.html`, pinned in tools/stress/pins.json): clones of a 4 x 3 table of words,
//! absolutely positioned in a stage. Each frame writes `color` and `transform` on every shown clone;
//! the tune hides (`visibility: hidden`) or shows clones, and inserts new ones at the front of the
//! stage. On the Mac's real-window runs Design takes ~25-30 script-restyle misses per run, named
//! "style visibility / color" (Atlas, 11-17). This measures which relayouts take the paint-only
//! path (LPF1) and why the others do not.

use super::*;
use crate::script_net_tests::serve_routes;

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

/// Design's page: the stage, the template table, and `clones` clones of it; an animation-frame loop
/// that runs `tune` (with `n` the frame) and then Design's `animate` on the shown clones.
fn page(clones: usize, tune: &str) -> String {
    let words = [
        "σχέδιο", "umění", "suunnittelu", "design", "deseń", "искусство", "дизайн", "conception", "kunst",
        "konstruktion", "τέχνη", "diseño",
    ];
    let mut table = String::from("<table>");
    for row in 0..4 {
        table.push_str("<tr>");
        for col in 0..3 {
            table.push_str(&format!("<td>{}</td>", words[row * 3 + col]));
        }
        table.push_str("</tr>");
    }
    table.push_str("</table>");
    format!(
        "<!doctype html><style>body{{margin:0}} #stage{{position:relative;width:1280px;height:800px;\
         font-family:sans-serif;font-size:52px;background-color:#422E2C;overflow:hidden}} \
         #stage div{{width:80%;height:90%;position:absolute;text-align:center}} #template{{color:#FCFCFC}} \
         table{{position:relative;width:100%;height:100%}} td{{width:33%}} tr{{height:20%}}</style>\
         <div id=stage><div id=template style=\"left:128px;top:40px\">{table}</div></div>\
         <script>var stage = document.getElementById('stage'), template = document.getElementById('template'); \
         var els = [], shown = 0, n = 0; \
         function grow(k) {{ for (var i = 0; i < k; i++) {{ var c = template.cloneNode(true); c.removeAttribute('id'); \
           els.push(c); stage.insertBefore(c, stage.firstChild); }} shown = els.length; }} \
         grow({clones}); \
         requestAnimationFrame(function f() {{ if (window.WRITES) {{ n++; {tune} \
           for (var i = 0; i < shown; i++) {{ var e = els[i]; var c = (n * 7 + i * 13) % 256; \
             e.style.color = 'rgb(' + c + ',' + (255 - c) + ',128)'; \
             e.style.transform = 'translate(' + ((n + i) % 40) + 'px,' + ((n * 2 + i) % 30) + 'px)'; }} }} \
           requestAnimationFrame(f); }});</script>"
    )
}

fn load(page: &str) -> (Engine, EngineViewId, crate::script_net_tests::Server) {
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let config = EngineConfig {
        grid_frame_stamps: true,
        ..EngineConfig::default()
    };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine
        .create_headless_view(Bounds {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt().block_on(engine.load_url(view, url)).expect("load_url");
    engine.execute_script(view, "window.WRITES = true").expect("start");
    (engine, view, server)
}

/// Per frame: `hit` (the paint-only path served it), `miss:<why>`, or `none` (no relayout).
fn frames(page: &str, count: usize) -> Vec<String> {
    let (mut engine, view, _server) = load(page);
    let mut out = Vec::new();
    for _ in 0..count {
        let before = engine.relayout_stats(view).expect("view").clone();
        let miss_before = last_restyle_miss_for_test();
        rt().block_on(engine.pump_live(view, 17));
        let after = engine.relayout_stats(view).expect("view");
        let miss = last_restyle_miss_for_test();
        out.push(if after.script_restyles > before.script_restyles {
            "hit".to_string()
        } else if after.relayouts > before.relayouts {
            format!("miss:{}", if miss != miss_before { miss } else { format!("{miss} (same as before)") })
        } else {
            "none".to_string()
        });
    }
    out
}

fn tally(frames: &[String]) -> String {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for f in frames {
        *counts.entry(f.as_str()).or_insert(0) += 1;
    }
    counts.iter().map(|(k, v)| format!("{v} x {k}")).collect::<Vec<_>>().join("; ")
}

/// Prints `DESIGN-MISSES <tune>: <tally>` for Design's frames with no tune, a tune that hides and
/// shows a clone, and one that adds a clone (`--ignored --nocapture`).
#[test]
#[ignore]
fn measure_designs_paint_only_hits_and_misses() {
    let tunes = [
        ("animate only", ""),
        (
            "hide/show every 4th frame",
            "if (n % 4 == 0) { var h = els[shown - 1]; h.style.visibility = h.style.visibility == 'hidden' ? 'visible' : 'hidden'; }",
        ),
        ("show all visible again every 4th frame", "if (n % 4 == 0) { for (var i = 0; i < shown; i++) els[i].style.visibility = 'visible'; }"),
        ("add a clone every 8th frame", "if (n % 8 == 0) grow(1);"),
    ];
    for (name, tune) in tunes {
        set_retained_styles_for_test(Some(RetainedStyles::Off));
        let off = frames(&page(8, tune), 24);
        set_retained_styles_for_test(Some(RetainedStyles::Boxes));
        let boxes = frames(&page(8, tune), 24);
        set_retained_styles_for_test(None);
        eprintln!("DESIGN-MISSES {name} | off: {} | boxes: {}", tally(&off), tally(&boxes));
    }
}
