//! STR-8: `getBBox()`, `getTotalLength()` and `getPointAtLength()` on SVG shapes. The expected
//! numbers are Chrome for Testing 148.0.7778.216 on `str8_svg_geometry.html` (measured 2026-11-12
//! with `str8_svg_geometry_chrome.mjs`). Lengths of curved shapes are compared within 1.2%: Skia
//! measures a circle as 124.85 (analytic 125.66), a rounded rect as 282.43 (282.83) and an ellipse
//! as 133.38 (133.65), because its contour measure flattens curves to a tolerance; straight
//! geometry is exact.

use super::*;

const PAGE: &str = include_str!("../../../docs/diagnostics/2026-11-12/str8_svg_geometry.html");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-11-12/str8_svg_geometry_cft148.json");

fn measured() -> serde_json::Value {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html(PAGE).unwrap())).unwrap();
    let script = PAGE.split("<script>").nth(1).unwrap().split("</script>").next().unwrap();
    // A throw from the page's own script is the failure being pinned: report it.
    let run = b.evaluate(&format!("(function () {{ try {{ {script} return 'ok'; }} catch (e) {{ return 'threw: ' + e; }} }})()"));
    let status = match run {
        Ok(JsValue::String(s)) => s,
        other => panic!("{other:?}"),
    };
    assert_eq!(status, "ok", "the page's script ran to the end");
    match b.evaluate("document.getElementById('out').textContent").unwrap() {
        JsValue::String(s) => serde_json::from_str(&s).expect("json"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn svg_shape_geometry_is_what_chrome_148_measured() {
    let got = measured();
    let want: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    let mut wrong = Vec::new();
    for (key, w) in want.as_object().unwrap() {
        let g = &got[key];
        let (w, g): (Vec<f64>, Vec<f64>) = (
            w.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect(),
            g.as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default(),
        );
        let ok = w.len() == g.len()
            && w.iter().zip(&g).all(|(w, g)| {
                let tol = if key.starts_with("len:") { w.abs() * 0.012 } else if key.starts_with("pt:") { 1.0 } else { 0.05 };
                (w - g).abs() <= tol
            });
        if !ok {
            wrong.push(format!("{key}: got {g:?}, Chrome 148 {w:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), want.as_object().unwrap().len(), wrong.join("\n"));
}
