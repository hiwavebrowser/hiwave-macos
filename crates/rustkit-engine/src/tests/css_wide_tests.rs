//! `inherit`, `initial`, `unset`, `revert` and `all` for every property
//! (`css_wide`). `a { text-decoration: inherit }` kept the link underline and
//! `border-radius: inherit` did nothing: each keyword had its own list of
//! properties, and a property missing from it kept whatever it had.
//!
//! The first two tests read the property names out of
//! `apply_style_property_with_weight` itself, so a new property without an arm
//! in `css_wide::copy` or a sample here fails them. The last compares pages
//! with Chromium's answers (`tools/parity_oracle/css_wide_cases.json`, written
//! by `declaration_list_log.mjs --write`).

use super::css_wide::{copy, CssWide, CssWideScope, ALL_PROPERTIES};
use super::*;

/// Every property name with an arm in the declaration `match`.
fn properties() -> Vec<String> {
    let source = include_str!("../style_apply.rs");
    let body = source.split("\n        match property {\n").nth(1).expect("the declaration match");
    let mut names = Vec::new();
    for line in body.lines() {
        // Arms sit at twelve spaces; everything inside one is deeper.
        let Some(arm) = line.strip_prefix("            ").filter(|l| l.starts_with(['"', '|'])) else {
            continue;
        };
        let arm = arm.split("=>").next().unwrap_or_default();
        names.extend(arm.split('"').skip(1).step_by(2).map(str::to_string));
    }
    // The guarded arm: `mask` and its longhands.
    names.extend(
        ["mask", "mask-image", "mask-size", "mask-position", "mask-repeat", "mask-origin", "mask-clip"]
            .map(str::to_string),
    );
    assert!(names.len() > 150, "found only {} arms", names.len());
    names
}

/// A value of `property` that is not its initial one.
fn sample(property: &str) -> &'static str {
    match property.trim_start_matches("-webkit-") {
        "color" | "background-color" | "border-color" | "outline-color" | "text-decoration-color"
        | "text-fill-color" | "border-top-color" | "border-right-color" | "border-bottom-color"
        | "border-left-color" => "#123456",
        "background" => "#123 linear-gradient(red, blue) no-repeat 3px 4px / 5px 6px",
        "background-image" | "mask" | "mask-image" => "linear-gradient(red, blue)",
        "background-size" | "mask-size" => "5px 6px",
        "background-position" | "mask-position" => "3px 4px",
        "background-repeat" | "mask-repeat" => "no-repeat",
        "background-origin" | "mask-origin" | "background-clip" | "mask-clip" => "content-box",
        "font" => "italic 700 20px/30px Courier",
        "font-size" => "20px",
        "font-weight" => "700",
        "font-family" => "Courier",
        "font-style" => "italic",
        "line-height" => "30px",
        "margin" | "padding" | "border-radius" => "1px 2px 3px 4px",
        "inset" => "1px 2px 3px 4px",
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => "5px dotted #123456",
        "border-style" | "border-top-style" | "border-right-style" | "border-bottom-style"
        | "border-left-style" => "dotted",
        "border-width" | "border-top-width" | "border-right-width" | "border-bottom-width"
        | "border-left-width" => "5px",
        "outline" => "5px dotted #123456",
        "outline-style" => "dotted",
        "display" => "grid",
        "box-orient" => "vertical",
        "line-clamp" => "3",
        "container-type" => "inline-size",
        "container-name" => "box",
        "container" => "box / inline-size",
        "flex" => "2 3 40px",
        "flex-grow" | "flex-shrink" | "order" | "z-index" | "column-count" => "3",
        "flex-direction" => "column",
        "flex-wrap" => "wrap",
        "justify-content" | "align-items" | "align-content" | "align-self" | "justify-items"
        | "justify-self" | "place-items" | "place-self" | "place-content" => "center",
        "gap" | "grid-gap" => "5px 6px",
        "aspect-ratio" => "3 / 2",
        "border-spacing" => "5px 6px",
        "border-collapse" => "collapse",
        "vertical-align" => "middle",
        "text-align" => "center",
        "box-shadow" => "0 0 5px red",
        "writing-mode" => "vertical-rl",
        "columns" => "100px",
        "opacity" => "0.5",
        "clip-path" => "inset(1px)",
        "clip" => "rect(1px, 2px, 3px, 4px)",
        "filter" => "grayscale(1)",
        "backdrop-filter" => "blur(5px)",
        "will-change" => "transform",
        "isolation" => "isolate",
        "mix-blend-mode" => "multiply",
        "perspective" => "100px",
        "transform-style" => "preserve-3d",
        "content-visibility" => "auto",
        "view-transition-name" => "box",
        "contain" => "paint",
        "object-fit" => "cover",
        "object-position" => "3px 4px",
        "position" => "relative",
        "float" => "left",
        "clear" => "both",
        "visibility" => "hidden",
        "cursor" => "pointer",
        "pointer-events" => "none",
        "overflow" | "overflow-x" | "overflow-y" => "hidden",
        "scrollbar-width" => "thin",
        "scrollbar-color" => "red blue",
        "font-smoothing" | "font-smooth" => "antialiased",
        "text-rendering" => "geometricPrecision",
        "appearance" => "none",
        "text-overflow" => "ellipsis",
        "text-decoration" | "text-decoration-line" => "underline",
        "text-decoration-style" => "wavy",
        "text-transform" => "uppercase",
        "white-space" => "nowrap",
        "word-break" => "break-all",
        "word-wrap" | "overflow-wrap" => "anywhere",
        "line-break" => "strict",
        "grid-template-columns" | "grid-template-rows" => "10px 20px",
        "grid-template-areas" => "\"a b\"",
        "grid-template" => "\"a b\" 10px / 10px 20px",
        "grid-area" => "1 / 2 / 3 / 4",
        "grid-column" | "grid-row" => "1 / 2",
        "grid-column-start" | "grid-column-end" | "grid-row-start" | "grid-row-end" => "2",
        "grid-auto-flow" => "column",
        "transform" | "translate" => match property {
            "translate" => "5px",
            _ => "translate(5px)",
        },
        "transform-origin" => "1px 2px",
        "rotate" => "5deg",
        "scale" => "2",
        "transition" => "opacity 2s linear 1s",
        "transition-property" => "opacity",
        "transition-timing-function" | "animation-timing-function" => "linear",
        "animation" => "spin 2s linear 1s 3 reverse both paused",
        "animation-name" => "spin",
        "animation-iteration-count" => "3",
        "animation-direction" => "reverse",
        "animation-fill-mode" => "both",
        "animation-play-state" => "paused",
        "box-sizing" => "border-box",
        "content" => "\"x\"",
        p if p.ends_with("-duration") || p.ends_with("-delay") => "2s",
        // Every length left: sizes, insets, one side, one corner, spacing.
        _ => "7px",
    }
}

/// The style without the flags that say who declared what.
fn values(style: &ComputedStyle) -> ComputedStyle {
    let mut style = style.clone();
    style.padding_v_declared = false;
    style.border_v_declared = false;
    style.line_height_declared = false;
    style.padding_declared = [false; 4];
    style.border_declared = [false; 4];
    style.size_declared = [false; 2];
    // A `none` side keeps its width until the cascade ends.
    zero_width_of_borderless_sides(&mut style);
    style
}

/// The transition and animation longhands act on the items there are, so
/// with none they make items that do nothing: not compared as whole styles.
fn is_item_longhand(property: &str) -> bool {
    property.starts_with("transition-") || property.starts_with("animation-")
}

#[test]
fn every_property_takes_every_css_wide_keyword() {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let ctx = &engine.lctx;
    let mut wrong = Vec::new();
    for property in properties() {
        let property = property.as_str();
        let mut initial = ComputedStyle::new();
        ctx.apply_css_wide(&mut initial, None, property, CssWide::Initial);
        let mut set = initial.clone();
        ctx.apply_style_property(&mut set, property, sample(property));
        if values(&set) == values(&initial) {
            wrong.push(format!("{property}: the sample {:?} changes nothing; add one", sample(property)));
            continue;
        }
        if !copy(&mut initial.clone(), &set, property, true) {
            wrong.push(format!("{property}: no arm in css_wide::copy"));
            continue;
        }
        let mut child = initial.clone();
        ctx.apply_cascaded(&mut child, Some(&set), property, "inherit");
        if values(&child) != values(&set) && !is_item_longhand(property) {
            wrong.push(format!("{property}: inherit"));
        }
        let mut back = set.clone();
        ctx.apply_cascaded(&mut back, Some(&ComputedStyle::new()), property, "initial");
        if values(&back) != values(&initial) && !is_item_longhand(property) {
            wrong.push(format!("{property}: initial"));
        }
        let mut unset = initial.clone();
        ctx.apply_cascaded(&mut unset, Some(&set), property, "unset");
        let expected = if is_inherited_property(property) { &set } else { &initial };
        if values(&unset) != values(expected) && !is_item_longhand(property) {
            wrong.push(format!("{property}: unset"));
        }
        // `revert`: `set` is the UA's, and the author reset it.
        let _border = BorderStyleDeclaredScope::enter("div");
        let _scope = CssWideScope::enter();
        note_ua_border_sides(&set);
        CssWideScope::note_ua(&set);
        let mut reverted = set.clone();
        ctx.apply_cascaded(&mut reverted, None, property, "initial");
        ctx.apply_cascaded(&mut reverted, None, property, "revert");
        if values(&reverted) != values(&set) && !is_item_longhand(property) {
            wrong.push(format!("{property}: revert"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// `all` reaches every property: set each one, and `all: initial` undoes it.
#[test]
fn all_reaches_every_property() {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let ctx = &engine.lctx;
    let mut initial = ComputedStyle::new();
    ctx.apply_css_wide(&mut initial, None, "all", CssWide::Initial);
    let mut wrong = Vec::new();
    for property in properties() {
        let mut style = initial.clone();
        ctx.apply_style_property(&mut style, &property, sample(&property));
        ctx.apply_cascaded(&mut style, None, "all", "initial");
        if values(&style) != values(&initial) {
            wrong.push(property);
        }
    }
    assert!(wrong.is_empty(), "missing from ALL_PROPERTIES: {wrong:?}");
    for property in ALL_PROPERTIES {
        assert!(copy(&mut initial.clone(), &initial, property, false), "{property} is no property");
    }
}

/// The cases of one `tools/parity_oracle` file, each a page and a script read.
#[cfg(feature = "headless")]
pub(crate) fn assert_cases_match_chromium(cases: &str) {
    let doc: serde_json::Value = serde_json::from_str(cases).expect("cases");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut wrong = Vec::new();
    for case in doc["cases"].as_array().expect("cases") {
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
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[cfg(feature = "headless")]
#[test]
fn css_wide_keywords_match_chromium() {
    assert_cases_match_chromium(include_str!("../../../../tools/parity_oracle/css_wide_cases.json"));
}
