//! GRID-LIMIT: a track list keeps a large `repeat()` as a repeat, so a style does not hold a copy
//! of every track, and a count past the limit is the limit.

use super::*;
use rustkit_css::TrackRepeat;

#[test]
fn a_large_repeat_is_kept_as_a_repeat() {
    let held = |value: &str| {
        let t = parse_grid_template(value).expect("parses");
        let counts: Vec<(u32, usize)> = t
            .repeats
            .iter()
            .map(|(_, r)| match r {
                TrackRepeat::Count(n, d) => (*n, d.len()),
                other => panic!("{other:?}"),
            })
            .collect();
        (t.tracks.len(), counts)
    };
    // Short ones are written out, as before.
    assert_eq!(held("repeat(12, 1fr)"), (12, vec![]));
    assert_eq!(held("repeat(3, 10px 20px) 1fr"), (7, vec![]));
    assert_eq!(held("repeat(20000, 1px)"), (0, vec![(10_000, 1)]));
    assert_eq!(held("repeat(5000, 1px 2px) 3px"), (1, vec![(5_000, 2)]));
    // Past `u32`: still the limit (Chrome 148 clamps too, it does not drop the declaration).
    assert_eq!(held("repeat(99999999999, 1px)"), (0, vec![(10_000, 1)]));
    assert_eq!(held("repeat(4000, 1px 1px 1px) repeat(9000, 2px)"), (0, vec![(4_000, 3), (9_000, 1)]));
}

#[test]
fn a_line_number_too_large_for_an_integer_is_still_a_line() {
    use rustkit_css::GridLine;
    assert_eq!(parse_grid_line("99999999999"), Some(GridLine::Number(i32::MAX)));
    assert_eq!(parse_grid_line("-99999999999"), Some(GridLine::Number(-i32::MAX)));
    assert_eq!(parse_grid_line("span 99999999999"), Some(GridLine::Span(i32::MAX as u32)));
}
