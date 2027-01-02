//! `inherit`, `initial`, `unset`, `revert` and `all` for every property
//! (`css_wide`). `a { text-decoration: inherit }` kept the link underline and
//! `border-radius: inherit` did nothing: each keyword had its own list of
//! properties, and a property missing from it kept whatever it had.
//!
//! Both tests read the property names out of
//! `apply_style_property_with_weight` itself, so a new property without an arm
//! in `css_wide::copy` or a sample here fails them. `css_value_pages_tests`
//! compares pages with Chromium.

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
        "font-stretch" => "75%",
        "font-variation-settings" => "'wght' 650",
        "font-optical-sizing" => "none",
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
        "box-direction" => "reverse",
        "box-align" | "box-pack" => "center",
        "box-flex" => "2",
        "box-ordinal-group" => "3",
        "line-clamp" => "3",
        "container-type" => "inline-size",
        "container-name" => "box",
        "container" => "box / inline-size",
        "flex" => "2 3 40px",
        "flex-grow" | "flex-shrink" | "order" | "z-index" | "column-count" => "3",
        "flex-direction" => "column",
        "flex-wrap" => "wrap",
        "flex-flow" => "column wrap",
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
        "white-space" | "text-wrap" | "text-wrap-mode" => "nowrap",
        "white-space-collapse" => "preserve",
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
        "content" => "\"x\" counter(a)",
        "list-style" => "square inside url(a.png)",
        "list-style-type" => "square",
        "list-style-position" => "inside",
        "list-style-image" => "url(a.png)",
        "quotes" => "'a' 'b'",
        "counter-reset" | "counter-increment" | "counter-set" => "a 3",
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
    style.explicit_inherits = 0;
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

/// What a child takes of an animated property without asking is what the list of inherited properties says.
#[test]
fn the_inherited_animatable_properties_are_the_ones_a_child_takes() {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let initial = ComputedStyle::new();
    let (mut wrong, mut checked) = (Vec::new(), 0);
    for property in properties() {
        let [index] = animations::prop_indices(&property)[..] else { continue };
        if property == "text-decoration" {
            continue; // The shorthand: only its colour moves, which is in the list by its own name.
        }
        let mut set = initial.clone();
        engine.lctx.apply_style_property(&mut set, &property, sample(&property));
        let value = |style: &ComputedStyle| animations::prop_value(style, index);
        if value(&set) == value(&initial) {
            wrong.push(format!("{property}: the sample {:?} changes nothing", sample(&property)));
            continue;
        }
        checked += 1;
        if (value(&ComputedStyle::inherit_from(&set)) == value(&set)) != is_inherited_property(&property) {
            wrong.push(property);
        }
    }
    assert!(wrong.is_empty() && checked > 30, "{checked} checked, wrong: {wrong:?}");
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

/// A control keeps the UA's padding on a side nobody declared, so `revert`
/// takes the declaration back, not only the value.
#[test]
fn revert_undeclares_a_buttons_padding_and_border() {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let sheet = Stylesheet::parse("button{padding:20px;border:9px solid red} #t{padding:revert;border:revert}").expect("css");
    let declared = |id: &str| {
        let mut attributes = rustkit_dom::AttrMap::new();
        attributes.insert("id".into(), id.into());
        let style = engine.lctx.compute_style_for_element(
            "button", &attributes, std::slice::from_ref(&sheet), &HashMap::new(), &[], &[], SiblingContext::SOLE, None,
        );
        (style.padding_declared, style.border_declared)
    };
    assert_eq!(declared("u"), ([true; 4], [true; 4]));
    assert_eq!(declared("t"), ([false; 4], [false; 4]));
}

fn cascade(css: &str, parent: Option<&ComputedStyle>, tag: &str) -> ComputedStyle {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let sheet = Stylesheet::parse(css).expect("css");
    (*engine.lctx.compute_style_for_element(
        tag, &rustkit_dom::AttrMap::new(), &[sheet], &HashMap::new(), &[], &[], SiblingContext::SOLE, parent,
    )).clone()
}

/// Chrome for Testing 148.0.7778.216. Each invalid declaration leaves pre-line intact.
#[test]
fn modern_white_space_keywords_and_longhands() {
    use rustkit_css::WhiteSpace::*;
    for (value, expected) in [
        ("collapse", Normal), ("wrap", Normal), ("preserve", PreWrap),
        ("preserve nowrap", Pre), ("wrap preserve", PreWrap),
        ("preserve-breaks", PreLine), ("collapse nowrap", Nowrap),
        ("break-spaces wrap", BreakSpaces), ("wrap wrap", PreLine),
        ("pre wrap", PreLine), ("preserve-spaces", PreLine),
        ("pre;text-wrap-mode:wrap", PreWrap), ("pre-wrap;text-wrap:nowrap", Pre),
        ("nowrap;white-space-collapse:preserve", Pre),
        ("pre;white-space-collapse:initial", Nowrap),
        ("pre;text-wrap-mode:initial", PreWrap),
    ] {
        let style = cascade(&format!("div{{white-space:pre-line;white-space:{value}}}"), None, "div");
        assert_eq!(style.white_space, expected, "{value}");
    }
}

/// `all` covers `writing-mode` and leaves `direction` alone, also for the side
/// a flow-relative property lands on.
#[test]
fn all_and_initial_reset_the_flow_that_logical_sides_follow() {
    let px = rustkit_css::Length::Px;
    let vertical = cascade("div{writing-mode:vertical-rl}", None, "div");
    let kept = cascade("p{padding-inline-start:5px}", Some(&vertical), "p");
    assert_eq!((kept.padding_top, kept.padding_left), (px(5.0), rustkit_css::Length::Zero));
    let reset = cascade("p{all:initial;padding-inline-start:5px}", Some(&vertical), "p");
    assert_eq!(reset.padding_left, px(5.0));

    let rtl = cascade("div{direction:rtl}", None, "div");
    let all = cascade("p{all:initial;padding-inline-start:5px}", Some(&rtl), "p");
    assert_eq!(all.padding_right, px(5.0), "all leaves direction");
    let ltr = cascade("p{direction:initial;padding-inline-start:5px}", Some(&rtl), "p");
    assert_eq!(ltr.padding_left, px(5.0));
}

#[test]
fn important_keywords_win_over_later_normal_rules() {
    let parent = cascade("div{color:#123456;opacity:.5}", None, "div");
    let p = cascade(
        "p{color:inherit!important;opacity:inherit!important;margin:revert!important} p{color:red;opacity:1;margin:0}",
        Some(&parent),
        "p",
    );
    assert_eq!((p.color, p.opacity), (parent.color, 0.5));
    assert_eq!(p.margin_top, rustkit_css::Length::Em(1.0), "the UA's margin");
    let all = cascade("p{all:revert!important} p{display:inline;color:red}", Some(&parent), "p");
    assert_eq!((all.display, all.color), (rustkit_css::Display::Block, parent.color));
}

/// Chrome for Testing 148.0.7778.216, getComputedStyle on a block.
#[test]
fn overflow_axis_pairs_compute_after_the_cascade() {
    use rustkit_css::Overflow::{Auto, Clip, Hidden, Scroll, Visible};
    for (decl, x, y) in [
        ("overflow:hidden auto", Hidden, Auto),
        ("overflow:auto HIDDEN", Auto, Hidden),
        ("overflow:visible scroll", Auto, Scroll),
        ("overflow:clip auto", Hidden, Auto),
        ("overflow:clip visible", Clip, Visible),
        ("overflow:visible hidden;overflow-y:visible", Visible, Visible),
        ("overflow:overlay", Auto, Auto),
        ("overflow:hidden;overflow:auto wrong", Hidden, Hidden),
        ("overflow:auto;overflow:clip clip clip", Auto, Auto),
        ("overflow:hidden;overflow-x:nope", Hidden, Hidden),
        ("overflow-x:scroll;overflow-y:clip", Scroll, Hidden),
    ] {
        let style = cascade(&format!("div{{{decl}}}"), None, "div");
        assert_eq!((style.overflow_x, style.overflow_y), (x, y), "{decl}");
    }
}
