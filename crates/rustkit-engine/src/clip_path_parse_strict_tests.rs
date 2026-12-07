//! CLIP-PATH-PARSE-STRICT: an invalid `clip-path` value is dropped, in an
//! element's `style` and in a style sheet, as Chrome for Testing
//! 148.0.7778.216 drops it. The engine kept any text: `style['clip-path'] =
//! 'inset()'` stuck, and a later invalid declaration replaced a valid one in
//! the cascade. The table is Chrome's: 1 where `style['clip-path']` reads
//! back non-empty after the assignment (the value is valid), 0 where it
//! reads "".

use super::*;

const PAGE: &str = r#"<!doctype html><style>#k{clip-path:circle(5px)} #k{clip-path:inset()}</style><div id=k></div><div id=m style="clip-path: circle(4px); clip-path: inset()"></div><div id=n></div>"#;

const VALUES: &str = r#"['inset()', 'inset(10px)', 'inset(10%)', 'inset(1px 2px 3px 4px round 5px)', 'inset(10px round)', 'inset(a)', 'circle()', 'circle(50%)', 'circle(10px at 20px 30px)', 'circle(closest-side)', 'circle(-5px)', 'circle(10px 20px)',
 'ellipse()', 'ellipse(10px 20px)', 'ellipse(10px)', 'ellipse(10px 20px at center)', 'polygon()', 'polygon(0 0)', 'polygon(0 0, 10px 0, 10px 10px)', 'polygon(evenodd, 0 0, 1px 1px, 2px 0)', 'polygon(0 0 0)',
 'url(#c)', 'url(a.svg#c)', 'border-box', 'padding-box', 'content-box', 'margin-box', 'fill-box', 'stroke-box', 'view-box', 'circle(5px) border-box', 'border-box circle(5px)', 'circle(5px) circle(5px)', 'none', 'auto', 'bogus', 'path("M0 0 L10 10 Z")', 'path(evenodd, "M0 0 L1 1")', 'path("")', 'path(x)', 'xywh(1px 2px 3px 4px)', 'rect(1px 2px 3px 4px)', 'rect(1px, 2px, 3px, 4px)', 'shape(from 0 0, line to 10px 10px)', 'inset(10px) url(#a)', 'CIRCLE(10PX)', 'circle(calc(10px + 5%))', 'inset(-10px)']"#;

const CHROME: &str = r#"inset()=0;inset(10px)=1;inset(10%)=1;inset(1px 2px 3px 4px round 5px)=1;inset(10px round)=0;inset(a)=0;circle()=1;circle(50%)=1;circle(10px at 20px 30px)=1;circle(closest-side)=1;circle(-5px)=0;circle(10px 20px)=0;ellipse()=1;ellipse(10px 20px)=1;ellipse(10px)=0;ellipse(10px 20px at center)=1;polygon()=0;polygon(0 0)=1;polygon(0 0, 10px 0, 10px 10px)=1;polygon(evenodd, 0 0, 1px 1px, 2px 0)=1;polygon(0 0 0)=0;url(#c)=1;url(a.svg#c)=1;border-box=1;padding-box=1;content-box=1;margin-box=1;fill-box=1;stroke-box=1;view-box=1;circle(5px) border-box=1;border-box circle(5px)=1;circle(5px) circle(5px)=0;none=1;auto=0;bogus=0;path("M0 0 L10 10 Z")=1;path(evenodd, "M0 0 L1 1")=1;path("")=0;path(x)=0;xywh(1px 2px 3px 4px)=1;rect(1px 2px 3px 4px)=1;rect(1px, 2px, 3px, 4px)=0;shape(from 0 0, line to 10px 10px)=1;inset(10px) url(#a)=0;CIRCLE(10PX)=1;circle(calc(10px + 5%))=1;inset(-10px)=1"#;

fn engine_with_page() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, PAGE).expect("load");
    (engine, view)
}

fn read(engine: &mut Engine, view: EngineViewId, js: &str) -> String {
    let v = engine.execute_script(view, js).expect("script");
    // The value comes back in Rust's Debug spelling: quotes escaped.
    v.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&v).replace("\\\"", "\"")
}

#[test]
fn an_invalid_clip_path_in_style_is_not_kept() {
    let (mut engine, view) = engine_with_page();
    let got = read(
        &mut engine,
        view,
        &format!(
            "String({VALUES}.map(function (v) {{ var d = document.createElement('div'); d.style['clip-path'] = v; \
             return v + '=' + (d.style['clip-path'] ? 1 : 0); }}).join(';'))"
        ),
    );
    let wrong: Vec<String> = CHROME
        .split(';')
        .zip(got.split(';'))
        .filter(|(c, g)| c != g)
        .map(|(c, g)| format!("chrome {c} here {g}"))
        .collect();
    assert!(wrong.is_empty() && CHROME.split(';').count() == got.split(';').count(), "{}\n{got}", wrong.join("\n"));
}

#[test]
fn an_invalid_clip_path_does_not_replace_a_valid_one() {
    let (mut engine, view) = engine_with_page();
    let got = read(
        &mut engine,
        view,
        "(function () { var n = document.getElementById('n'); \
         n.style.cssText = 'clip-path: polygon(0px 0px, 1px 1px, 2px 0px); clip-path: auto'; \
         var r = [getComputedStyle(document.getElementById('k')).clipPath, document.getElementById('m').style.clipPath, n.style.clipPath]; \
         var d = document.createElement('div'); d.style.clipPath = 'circle(3px)'; d.style.clipPath = 'inset()'; r.push(d.style.clipPath); \
         d.style.setProperty('clip-path', 'bogus'); r.push(d.style.clipPath); d.style.webkitClipPath = 'inset()'; r.push(d.style.clipPath); \
         return String(r.join('|')); })()",
    );
    // Chrome: the same, with its own spelling of the polygon's zeros.
    assert_eq!(got, "circle(5px)|circle(4px)|polygon(0px 0px, 1px 1px, 2px 0px)|circle(3px)|circle(3px)|circle(3px)");
}
