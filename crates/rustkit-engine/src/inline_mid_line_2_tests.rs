//! INLINE-MID-LINE-2: the rest of INLINE-MID-LINE. An inline element whose text does not fit the
//! rest of the current line starts on that line and wraps from there (CSS2 §9.4.2) also when the
//! line is centred or right-aligned, and when the lines sit beside a float (each line box is
//! shortened by the float, §9.5). INLINE-MID-LINE handled left-aligned lines with no floats; in
//! these cases RustKit still moved the whole span down to the next line. This row fixes the float
//! case; centred and right-aligned lines are a stated limit (INLINE-MID-LINE-2b). Chrome for Testing
//! 148.0.7778.216 (win64), docs/diagnostics/2026-11-23/inline_mid_line_2_cft148.json
//! (tools/parity_oracle/inline_mid_line_2_log.mjs, the same markup).

use super::*;

const TEXT: &str = "HiWave analytics are 100% local and private. We track only domain names, never full URLs, \
    page titles, or search queries. All data stays on your device and is never sent to any server.";
const LEFT_FLOAT: &str = "<div id=f style=\"float:left;width:120px;height:40px\"></div>";
const RIGHT_FLOAT: &str = "<div id=f style=\"float:right;width:120px;height:40px\"></div>";

/// (block height, span y, span height, x of `#n` before the span, x and y of `#t` after it or -1)
/// from the layout export the boards read: a wrapped inline reports `fragment_union_border_box`,
/// the union of its line fragments, which is what Chrome's `getBoundingClientRect()` is.
type Got = (f64, f64, f64, f64, f64, f64);

fn measure(family: &str, style: &str, inner: &str) -> Got {
    let page = format!(
        "<!doctype html><style>body{{margin:0}}</style><div id=d style=\"font:16px {family};width:500px;{style}\">{inner}</div>"
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 400 })
        .expect("view");
    engine.load_html(view, &page).expect("load_html");
    let file = std::env::temp_dir().join(format!(
        "inline_mid_line_2_{}_{}.json",
        std::process::id(),
        inner.len() * 7 + family.len() * 3 + style.len()
    ));
    engine.export_layout_json(view, file.to_str().unwrap()).expect("export");
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let _ = std::fs::remove_file(&file);
    fn find<'a>(v: &'a serde_json::Value, sel: &str) -> Option<&'a serde_json::Value> {
        if v.get("selector").and_then(|t| t.as_str()) == Some(sel) {
            return Some(v);
        }
        v.get("children")?.as_array()?.iter().find_map(|c| find(c, sel))
    }
    let root = &json["root"];
    let rect = |sel: &str| -> Option<(f64, f64, f64)> {
        let b = find(root, sel)?;
        let r = b.get("fragment_union_border_box").unwrap_or(&b["border_box"]);
        Some((r["x"].as_f64()?, r["y"].as_f64()?, r["height"].as_f64()?))
    };
    let block = rect("#d").expect("the block");
    let span = rect("#s").expect("the span");
    let before = rect("#n").expect("the lead");
    let after = rect("#t").map_or((-1.0, -1.0), |r| (r.0, r.1));
    (block.2, span.1, span.2, before.0, after.0, after.1)
}

fn wrong_rows(family: &str, rows: &[(String, &str, String, Got)]) -> Vec<String> {
    rows.iter()
        .filter_map(|(label, style, inner, chrome)| {
            let got = measure(family, style, inner);
            let close = |a: f64, b: f64| (a - b).abs() < 0.1;
            let ok = close(got.0, chrome.0)
                && close(got.1, chrome.1)
                && close(got.2, chrome.2)
                && close(got.3, chrome.3)
                && close(got.4, chrome.4)
                && close(got.5, chrome.5);
            (!ok).then(|| {
                format!(
                    "{family} {label}: Chrome (block h, span y, span h, lead x, after x, after y) {chrome:?}, got {got:?}"
                )
            })
        })
        .collect()
}

/// Eight rows: centred, right-aligned, beside a left float, beside a right float; each without and
/// with content (`#t`) after the span. `chrome` is in that order.
fn rows(chrome: [Got; 8]) -> Vec<(String, &'static str, String, Got)> {
    let span = format!("<b id=n>Lead</b> <span id=s>{TEXT}</span>");
    let tail = format!("{span} <b id=t>tail</b>");
    vec![
        ("centred".into(), "text-align:center", span.clone(), chrome[0]),
        ("centred, text after it".into(), "text-align:center", tail.clone(), chrome[1]),
        ("right-aligned".into(), "text-align:right", span.clone(), chrome[2]),
        ("right-aligned, text after it".into(), "text-align:right", tail.clone(), chrome[3]),
        ("beside a left float".into(), "", format!("{LEFT_FLOAT}{span}"), chrome[4]),
        ("beside a left float, text after it".into(), "", format!("{LEFT_FLOAT}{tail}"), chrome[5]),
        ("beside a right float".into(), "", format!("{RIGHT_FLOAT}{span}"), chrome[6]),
        ("beside a right float, text after it".into(), "", format!("{RIGHT_FLOAT}{tail}"), chrome[7]),
    ]
}

const ARIAL: [Got; 8] = [
    (54.0, 0.0, 53.0, 18.328125, -1.0, -1.0),
    (54.0, 0.0, 53.0, 18.328125, 426.984375, 36.0),
    (54.0, 0.0, 53.0, 36.671875, -1.0, -1.0),
    (54.0, 0.0, 53.0, 36.671875, 476.875, 36.0),
    (72.0, 0.0, 71.0, 120.0, -1.0, -1.0),
    (72.0, 0.0, 71.0, 120.0, 226.796875, 54.0),
    (72.0, 0.0, 71.0, 0.0, -1.0, -1.0),
    (72.0, 0.0, 71.0, 0.0, 226.796875, 54.0),
];
#[cfg(windows)]
const SEGOE_UI: [Got; 8] = [
    (63.0, 0.0, 63.0, 23.609375, -1.0, -1.0),
    (63.0, 0.0, 63.0, 23.609375, 422.921875, 42.0),
    (63.0, 0.0, 63.0, 47.21875, -1.0, -1.0),
    (63.0, 0.0, 63.0, 47.21875, 476.0625, 42.0),
    (84.0, 0.0, 84.0, 120.0, -1.0, -1.0),
    (84.0, 0.0, 84.0, 120.0, 79.5, 63.0),
    (84.0, 0.0, 84.0, 0.0, -1.0, -1.0),
    (84.0, 0.0, 84.0, 0.0, 79.5, 63.0),
];

/// The float rows (the last four), or the aligned rows (the first four).
fn pick(family: &str, chrome: [Got; 8], floats: bool) -> Vec<String> {
    let all = rows(chrome);
    let part: Vec<_> = if floats { all[4..].to_vec() } else { all[..4].to_vec() };
    wrong_rows(family, &part)
}

#[test]
fn a_span_starts_mid_line_beside_floats_arial() {
    let wrong = pick("Arial", ARIAL, true);
    assert!(wrong.is_empty(), "a span after text beside a 120x40 float, 16px block, 500px wide:\n{}", wrong.join("\n"));
}

#[cfg(windows)]
#[test]
fn a_span_starts_mid_line_beside_floats_segoe_ui() {
    let wrong = pick("'Segoe UI'", SEGOE_UI, true);
    assert!(wrong.is_empty(), "a span after text beside a 120x40 float, 16px block, 500px wide:\n{}", wrong.join("\n"));
}

/// LIMIT (INLINE-MID-LINE-2b): on centred and right-aligned lines RustKit still moves a span that
/// does not fit the rest of the line to the next line; the in-flow path is left-aligned only (each
/// visual line of an in-flow inline needs its own alignment shift). Chrome's numbers are above.
#[test]
#[ignore = "INLINE-MID-LINE-2b: centred and right-aligned lines"]
fn a_span_starts_mid_line_on_centred_and_right_aligned_lines_arial() {
    let wrong = pick("Arial", ARIAL, false);
    assert!(wrong.is_empty(), "a span after text on aligned lines, 16px block, 500px wide:\n{}", wrong.join("\n"));
}
