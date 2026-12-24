//! The parser puts nodes before a table, and moves what a formatting element
//! holds, without looking at every sibling each time.

use super::{Document, CHILD_VISITS};

fn visits(html: &str) -> u64 {
    CHILD_VISITS.with(|v| v.set(0));
    Document::parse_html(html).unwrap();
    CHILD_VISITS.with(|v| v.get())
}

#[test]
fn child_lookups_grow_with_the_page() {
    let shapes: [(&str, fn(usize) -> String); 4] = [
        ("moved out of a table", |n| "<table>".to_string() + &"<i>x</i>".repeat(n)),
        ("children moved into a copy", |n| "<b><p>".to_string() + &"<br>".repeat(n) + "</b>"),
        ("b around div", |n| "<b>".to_string() + &"<div>".repeat(n) + &"</b>".repeat(n)),
        ("many copies in one block", |n| "<b><p></b></p>".repeat(n)),
    ];
    for (name, shape) in shapes {
        let (small, large) = (visits(&shape(1_000)), visits(&shape(8_000)));
        assert!(large <= 12 * small.max(1_000), "{name}: {small}, then {large} for 8 times the markup");
    }
}
