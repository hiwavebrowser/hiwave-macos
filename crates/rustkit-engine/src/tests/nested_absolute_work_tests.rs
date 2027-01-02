//! Boxes nested in themselves, in every combination of how each one is positioned and what it is
//! in: the layout work at 12 levels is about twice that at 6. Shapes picked by hand missed the
//! ones that doubled per level. Sticky boxes still do in some parents, as before the absolute
//! ones were left to the root: no more than develop's counts (`nested_absolute_work.json`, the
//! larger of Linux and macOS, which differ by the font).
#![cfg(feature = "headless")]

use super::*;

/// Wider than the view, so an auto width takes all the room there is.
const LONG: &str = "words that fill the room and then need a second line of it";

const BOXES: &[(&str, &str)] = &[
    ("absolute", "position:absolute;padding:1px"),
    ("absolute-left", "position:absolute;padding:1px;left:3px"),
    ("absolute-inset", "position:absolute;padding:1px;inset:2px"),
    ("absolute-inset-flex", "position:absolute;padding:1px;inset:2px;display:flex"),
    ("absolute-100%", "position:absolute;padding:1px;width:100%"),
    ("fixed", "position:fixed;padding:1px"),
    ("fixed-inset-flex", "position:fixed;padding:1px;inset:0;display:flex"),
    ("sticky", "position:sticky;top:0;padding:1px"),
];

/// `@` is where the parent's own `position` goes.
const PARENTS: &[(&str, &str, &str)] = &[
    ("block", "<div style='padding:1px;@'>", "</div>"),
    ("centred", "<div style='padding:1px;text-align:center;@'>", "</div>"),
    ("span", "<span style='@'>a ", "</span>"),
    ("wrapped-span", "<span style='@'>LONG ", "</span>"),
    ("inline-block", "<span style='display:inline-block;padding:1px;@'>a ", "</span>"),
    ("inline-block-in-span", "<span style='@'>LONG <b style='display:inline-block;padding:1px'>", "</b></span>"),
    ("flex-item", "<div style='display:flex'><div style='padding:1px;@'>", "</div></div>"),
    ("flex", "<div style='display:flex;justify-content:center;padding:1px;@'>", "</div>"),
    ("grid-item", "<div style='display:grid;grid-template-columns:1fr 1fr'><div style='padding:1px;@'><div>", "</div></div></div>"),
];

fn nested(style: &str, open: &str, close: &str, text: &str, leaf: &str, pairs: usize) -> String {
    let level = format!("<div style='{style}'>{text}{open}");
    format!("{}{leaf}{}", level.repeat(pairs), format!("{close}</div>").repeat(pairs)).replace("LONG", LONG)
}

fn view(engine: &mut Engine) -> EngineViewId {
    engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view")
}

fn cost_no_more_than_twice_as_much_at_twice_the_depth(kind: usize) {
    let before: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/nested_absolute_work.json")).expect("json");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = view(&mut engine);
    let mut visits = |html: &str| {
        rustkit_layout::take_layout_visits();
        engine.load_html(id, html).expect("load_html");
        rustkit_layout::take_layout_visits()
    };
    let (kind, style) = BOXES[kind];
    let mut over = Vec::new();
    for (parent, open, close) in PARENTS {
        let shapes: Vec<_> = [("", "", "text"), (", filled, over a fixed box", "LONG", "<i style='position:fixed'>x</i>")]
            .iter()
            .flat_map(|(filled, text, leaf)| {
                [("", ""), ("relative ", "position:relative")]
                    .map(|(own, position)| (format!("{kind} in a {own}{parent}{filled}"), open.replace('@', position), *text, *leaf))
            })
            .collect();
        // Four shapes to a page: one that doubles per level still takes the page over the limit.
        // The kind that has develop's counts keeps to them shape by shape.
        for page in shapes.chunks(if kind == "sticky" { 1 } else { 4 }) {
            let [half, all] = [3, 6].map(|pairs| {
                let boxes: String = page.iter().map(|(_, open, text, leaf)| nested(style, open, close, text, leaf, pairs)).collect();
                visits(&format!("<html><body>{boxes}</body></html>"))
            });
            let name = &page[0].0;
            println!("COUNTED {name}: {half} {all}");
            let most = (half * 5 / 2).max(before[name].as_u64().unwrap_or(0));
            if all > most {
                over.push(format!("{name} and {} more: {half} at 6 levels, {all} at 12, at most {most}", page.len() - 1));
            }
        }
    }
    assert!(over.is_empty(), "\n{}", over.join("\n"));
}

macro_rules! each_kind {
    ($($name:ident $kind:literal),*) => { $(
        mod $name {
            #[test]
            fn cost_no_more_than_twice_as_much_at_twice_the_depth() {
                super::cost_no_more_than_twice_as_much_at_twice_the_depth($kind);
            }
            #[test]
            fn are_laid_out_the_same_with_the_memo_off_and_on() {
                super::laid_out_the_same_with_the_memo_off_and_on($kind);
            }
        }
    )* };
}
each_kind!(
    nested_absolute_boxes 0, nested_absolute_boxes_with_a_left 1, nested_absolute_boxes_in_insets 2,
    nested_absolute_flex_boxes_in_insets 3, nested_absolute_boxes_of_full_width 4, nested_fixed_boxes 5,
    nested_fixed_flex_boxes_in_insets 6, nested_sticky_boxes 7
);

/// With the layout memo off, checked and on, the same boxes: a box restored while it waits for
/// its containing block must be laid out by it, and keep nothing from an earlier pass.
fn laid_out_the_same_with_the_memo_off_and_on(kind: usize) {
    use rustkit_layout::layout_memo::{set_memo_min_subtree, set_memo_mode, MemoMode};
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = view(&mut engine);
    let mut wrong = Vec::new();
    set_memo_min_subtree(Some(1));
    let (kind, style) = BOXES[kind];
    for (parent, open, close) in PARENTS {
        let html: String = ["", "position:relative"]
            .map(|position| nested(style, &open.replace('@', position), close, "LONG", "<i style='position:fixed'>x</i>", 2))
            .concat();
        // Checked mode asserts that each restore gives what laying out gives.
        let [off, checked, on] = [MemoMode::Off, MemoMode::Verify, MemoMode::On].map(|mode| {
            set_memo_mode(Some(mode));
            engine.load_html(id, &format!("<html><body>{html}</body></html>")).expect("load_html");
            let mut boxes = Vec::new();
            rects(engine.views[&id].layout.as_ref().expect("layout"), &mut boxes);
            boxes
        });
        if off != checked || off != on {
            wrong.push(format!("{kind} in a {parent}"));
        }
    }
    set_memo_mode(None);
    set_memo_min_subtree(None);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn rects(b: &rustkit_layout::LayoutBox, out: &mut Vec<[i64; 4]>) {
    let r = b.dimensions.border_box();
    out.push([r.x, r.y, r.width, r.height].map(|v| (v * 10.0).round() as i64));
    b.children.iter().for_each(|c| rects(c, out));
}
