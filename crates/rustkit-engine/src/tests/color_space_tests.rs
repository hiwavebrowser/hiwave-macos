//! The css-color-4 colour spaces, `color-mix()` in them, relative colours and
//! gradient interpolation (`in oklab`), against what Chromium paints
//! (`tools/parity_oracle/css_color_space_cases.json`, written by
//! `css_color_space_log.mjs --write`; no answer is typed by hand).

use super::*;
use rustkit_css::{Color, StopPosition};

fn cases(family: &str) -> Vec<(String, serde_json::Value)> {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/css_color_space_cases.json")).expect("cases");
    let cases = doc[family].as_array().expect("family");
    cases.iter().map(|c| (c["value"].as_str().expect("value").to_string(), c["chrome"].clone())).collect()
}

fn bytes(value: &serde_json::Value) -> Vec<f32> {
    value.as_array().expect("chrome").iter().map(|v| v.as_f64().expect("byte") as f32).collect()
}

/// `color` over white, as Chromium's screenshot shows it.
fn over_white(c: Color) -> [f32; 3] {
    [c.r, c.g, c.b].map(|v| v as f32 * c.a + 255.0 * (1.0 - c.a))
}

fn differs(ours: [f32; 3], chrome: &[f32], tolerance: f32) -> bool {
    ours.iter().zip(chrome).any(|(a, b)| (a - b).abs() > tolerance)
}

#[test]
fn colours_paint_as_in_chromium() {
    let mut wrong = Vec::new();
    for (value, chrome) in cases("colors") {
        let chrome = bytes(&chrome);
        assert_eq!(chrome.len(), 3, "no Chromium answer for {value}");
        let ours = over_white(parse_color(&value).unwrap_or(Color::TRANSPARENT));
        if differs(ours, &chrome, 1.0) {
            wrong.push(format!("{value}: chrome {chrome:?}, ours {ours:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The colour the painter gives `stops` at `t`: premultiplied sRGB between
/// two stops. The gradient is 101px long.
fn at(stops: &[rustkit_css::ColorStop], t: f32) -> [f32; 3] {
    let place = |i: usize| match stops[i].position {
        Some(StopPosition::Percent(p)) => p,
        Some(StopPosition::Pixels(px)) => px / 101.0,
        None if i == 0 => 0.0,
        None => i as f32 / (stops.len() - 1) as f32,
    };
    let last = stops.len() - 1;
    if t <= place(0) {
        return over_white(stops[0].color);
    }
    let Some(i) = (0..last).find(|&i| t < place(i + 1)) else {
        return over_white(stops[last].color);
    };
    let (a, b) = (stops[i].color, stops[i + 1].color);
    let f = (t - place(i)) / (place(i + 1) - place(i));
    let alpha = a.a + (b.a - a.a) * f;
    let channel = |x: u8, y: u8| {
        let (x, y) = (x as f32 * a.a, y as f32 * b.a);
        x + (y - x) * f + 255.0 * (1.0 - alpha)
    };
    [channel(a.r, b.r), channel(a.g, b.g), channel(a.b, b.b)]
}

#[test]
fn gradients_interpolate_in_the_named_space() {
    let mut wrong = Vec::new();
    for (value, chrome) in cases("gradients") {
        let stops = match parse_gradient(&value) {
            Some(rustkit_css::Gradient::Linear(g)) => g.stops,
            _ => Vec::new(),
        };
        let chrome = chrome.as_array().expect("points").iter().map(bytes).collect::<Vec<_>>();
        assert_eq!(chrome.len(), 5, "no Chromium answer for {value}");
        for (x, chrome) in [0.5, 25.5, 50.5, 75.5, 100.5].into_iter().zip(chrome) {
            let ours = if stops.is_empty() { [255.0; 3] } else { at(&stops, x / 101.0) };
            if differs(ours, &chrome, 3.0) {
                wrong.push(format!("{value} at {x}: chrome {chrome:?}, ours {ours:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The pairs of one gradient share a fixed number of added stops; a long list
/// keeps its own stops and gets none.
#[test]
fn a_long_stop_list_is_not_multiplied() {
    let count = |colors: usize| {
        let list = vec!["red"; colors].join(",");
        match parse_gradient(&format!("linear-gradient(to right in oklch, {list})")) {
            Some(rustkit_css::Gradient::Linear(g)) => g.stops.len(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(count(2), 129);
    assert_eq!(count(5), 513);
    assert!(count(100) <= 612, "{}", count(100));
    assert_eq!(count(2000), 2000);
}
