//! KEYFRAMES-FONT-SIZE-EM: a `@keyframes` animation's values are the
//! element's computed values, so its descendants inherit them and resolve
//! `em`, `%` and `var()` against them. RustKit animated `body`'s own
//! `font-size` but an `em`-sized child kept the base size.
//!
//! Each case pins the animation at a fixed time (`paused` with a negative
//! delay). Expected rows from Chrome for Testing 148.0.7778.216:
//! `id:font-size:line-height:color:width:height`, the box from
//! `getBoundingClientRect`, the rest from `getComputedStyle`.

use super::*;

const PAGE: &str = "<!doctype html><html><head><style>\
    @property --r { syntax: '<length>'; inherits: true; initial-value: 0px; }\
    @keyframes a { from { color: rgb(0, 0, 0); font-size: 16px; line-height: 20px; --w: 100px; --r: 100px; }\
    to { color: rgb(200, 0, 0); font-size: 24px; line-height: 40px; --w: 300px; --r: 300px; } }\
    body { margin: 0; animation: a 2s linear DELAY paused; }\
    div { margin: 0; }\
    </style></head><body>\
    <div id=em style='font-size:1em;width:10em;height:2em'></div>\
    <div id=pct style='font-size:50%;width:10em;height:1em'></div>\
    <div id=lh><span>x</span></div>\
    <div id=col>x</div>\
    <div id=w style='width:var(--w);height:5px'></div>\
    <div id=r style='width:var(--r);height:5px'></div>\
    <div id=nest><div><p id=deep style='margin:0;width:5em;height:1em'>x</p></div></div>\
    </body></html>";

const ROWS: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var s = getComputedStyle(e), r = e.getBoundingClientRect();\
    return [e.id, s.fontSize, s.lineHeight, s.color.replace(/ /g, ''),\
    Math.round(r.width * 1000) / 1000, Math.round(r.height * 1000) / 1000].join(':');\
    }).join(' ')";

fn rows(delay: &str) -> Vec<String> {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 1280, 800)).expect("headless view");
    engine.load_html(id, &PAGE.replace("DELAY", delay)).expect("load_html");
    let value = engine.execute_script(id, ROWS).expect("script");
    let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
    got.split(' ').map(str::to_string).collect()
}

#[test]
fn descendants_inherit_and_resolve_against_animated_values() {
    let mut wrong = Vec::new();
    for (delay, chrome) in [
        (
            "-0.5s",
            "em:18px:25px:rgb(50,0,0):180:36 pct:9px:25px:rgb(50,0,0):90:9 lh:18px:25px:rgb(50,0,0):1280:25 \
             col:18px:25px:rgb(50,0,0):1280:25 w:18px:25px:rgb(50,0,0):100:5 r:18px:25px:rgb(50,0,0):150:5 \
             nest:18px:25px:rgb(50,0,0):1280:18 deep:18px:25px:rgb(50,0,0):90:18",
        ),
        (
            "-1.5s",
            "em:22px:35px:rgb(150,0,0):220:44 pct:11px:35px:rgb(150,0,0):110:11 lh:22px:35px:rgb(150,0,0):1280:35 \
             col:22px:35px:rgb(150,0,0):1280:35 w:22px:35px:rgb(150,0,0):300:5 r:22px:35px:rgb(150,0,0):250:5 \
             nest:22px:35px:rgb(150,0,0):1280:22 deep:22px:35px:rgb(150,0,0):110:22",
        ),
    ] {
        for (ours, want) in rows(delay).iter().zip(chrome.split_whitespace()) {
            if ours != want {
                wrong.push(format!("at {delay}: {ours}, Chrome {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "animated values not inherited as in Chrome:\n{}", wrong.join("\n"));
}
