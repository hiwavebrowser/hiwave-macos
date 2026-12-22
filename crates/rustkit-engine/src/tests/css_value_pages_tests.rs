//! Pages compared with Chromium's answers. Each case in a
//! `tools/parity_oracle/*_cases.json` file is a page and a script read;
//! `declaration_list_log.mjs <file> --write` stores what the pinned Chromium
//! says, and no answer is typed by hand.

use super::*;

fn assert_cases_match_chromium(cases: &str) {
    let doc: serde_json::Value = serde_json::from_str(cases).expect("cases");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut wrong = Vec::new();
    let cases = doc["cases"].as_array().expect("cases");
    for case in cases {
        let text = |key: &str| case[key].as_str().expect("text").to_string();
        assert!(!text("chrome").is_empty(), "no Chromium answer for {}", text("name"));
        let view = engine
            .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
            .expect("view");
        engine.load_html(view, &text("html")).expect("load");
        let ours = engine.execute_script(view, &text("expr")).expect("script");
        let chrome = format!("String({:?})", text("chrome"));
        if ours != chrome {
            wrong.push(format!("{}\n  chrome {chrome}\n  ours   {ours}", text("name")));
        }
        engine.destroy_view(view).expect("destroy");
    }
    assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// Unitless `calc()` in `line-height`, `em` and `%` inherited as lengths, and
/// lengths past what layout can hold.
#[test]
fn css_calc_numbers_match_chromium() {
    assert_cases_match_chromium(include_str!("../../../../tools/parity_oracle/css_calc_number_cases.json"));
}

/// The math functions, in properties that take a length, a number, a number or
/// a percentage, and a colour channel; and what happens where types meet.
#[test]
fn css_math_functions_match_chromium() {
    assert_cases_match_chromium(include_str!("../../../../tools/parity_oracle/css_math_function_cases.json"));
}

/// Math functions where a number, an integer, an angle or a time goes.
#[test]
fn css_math_properties_match_chromium() {
    assert_cases_match_chromium(include_str!("../../../../tools/parity_oracle/css_math_property_cases.json"));
}

/// The same without Chromium's answers: each reads as the value written out.
#[test]
fn a_math_function_reads_as_what_it_comes_to() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    let mut wrong = Vec::new();
    for (property, math, plain) in [
        ("z-index", "calc(2 + 3)", "5"),
        ("order", "max(1, 2)", "2"),
        ("flex-grow", "calc(1 / 2)", "0.5"),
        ("flex", "calc(1 + 1) 1 10px", "2 1 10px"),
        ("font-weight", "calc(100 * 3)", "300"),
        ("column-count", "calc(1 + 2)", "3"),
        ("aspect-ratio", "calc(1 / 2)", "0.5"),
        ("aspect-ratio", "calc(8 * 2) / 9", "16 / 9"),
        ("scale", "calc(1 / 2) max(1, 3)", "0.5 3"),
        ("rotate", "calc(1turn / 4)", "90deg"),
        ("transform", "rotate(asin(1))", "rotate(90deg)"),
        ("transition-duration", "calc(1s / 2)", "0.5s"),
        ("transition", "opacity calc(1s / 2) linear", "opacity 0.5s linear"),
        ("animation-delay", "calc(-1s * 2)", "-2s"),
        ("animation-iteration-count", "calc(1 + 1)", "2"),
    ] {
        let html = format!(
            "<!doctype html><style>#a{{{property}:{math}}}#b{{{property}:{plain}}}</style><div id=a></div><div id=b></div><div id=c></div>"
        );
        engine.load_html(view, &html).expect("load");
        let read = format!(
            "['a','b','c'].map(i => {{ const s = getComputedStyle(document.getElementById(i)); \
             return ['{property}','flex-grow','transition-duration'].map(p => s.getPropertyValue(p)).join(); }}).join('|')"
        );
        let out = engine.execute_script(view, &read).expect("script");
        let parts: Vec<&str> = out.trim_start_matches("String(\"").trim_end_matches("\")").split('|').collect();
        if parts[0] != parts[1] || parts[1] == parts[2] {
            wrong.push(format!("{property}: {math} (math|plain|unset) {out}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `unset` after `font` takes the parent's line height, not `font`'s `normal`,
/// and a viewport unit with no viewport is no value at all.
#[test]
fn line_height_unset_inherits_and_needs_a_viewport_for_vw() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut bare = ComputedStyle::new();
    engine.lctx.apply_style_property(&mut bare, "line-height", "30px");
    engine.lctx.apply_style_property(&mut bare, "line-height", "5vw");
    assert_eq!(bare.line_height, rustkit_css::LineHeight::Px(30.0));

    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    let html = "<!doctype html><div style='line-height:33px'><p id=t style='font:12px Arial;line-height:unset'>x</p></div>";
    engine.load_html(view, html).expect("load");
    let read = engine.execute_script(view, "getComputedStyle(document.getElementById('t')).lineHeight").expect("script");
    assert_eq!(read, "String(\"33px\")");

    // A pseudo-element starts from its element's line height and gets it back.
    let html = "<!doctype html><style>#t{line-height:33px}#t::before{content:'a';font:12px Arial;line-height:unset}\
                #t::after{content:'b';font:12px Arial}</style><p id=t>x</p>";
    engine.load_html(view, html).expect("load");
    let read = engine
        .execute_script(view, "['::before','::after'].map(p => getComputedStyle(document.getElementById('t'), p).lineHeight).join()")
        .expect("script");
    assert_eq!(read, "String(\"33px,normal\")");
}
