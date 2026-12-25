//! The work of finding where wrapped inlines are hit (`rustkit_layout::inline_hit_walks`): once for a layout,
//! in step with what they hold. The pointer moves after it look only at what is under the point.

use super::*;
use rustkit_layout::inline_hit_walks;

/// The boxes and lines looked at for the first hit test of a page, and for 20 more.
fn walks(body: String) -> (u64, u64) {
    // Its own thread with a large stack, as in `deep_relayout_cost_tests`.
    let run = move || {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
        engine.load_html(view, &format!("<!doctype html><body style='margin:0'>{body}")).expect("load_html");
        engine.relayout(view).expect("relayout");
        let hit = |i: usize| Engine::hit_at(&engine.views[&view], 5.0 + (i * 37 % 300) as f32, 5.0 + (i * 61 % 500) as f32);
        let before = inline_hit_walks();
        assert!(hit(0).is_some());
        let first = inline_hit_walks();
        (1..=20).for_each(|i| drop(hit(i)));
        (first - before, inline_hit_walks() - first)
    };
    std::thread::Builder::new().stack_size(64 << 20).spawn(run).unwrap().join().unwrap()
}

/// Lines higher than the font, so that every span reaches out of its box and is entered wherever the point is.
fn code(lines: usize) -> (u64, u64) {
    let line = "<span>let</span> <span>name</span> = <span>call</span>(<span>12</span>);\n";
    walks(format!("<pre style='margin:0;font:12px/1.5 monospace'><code>{}</code></pre>", line.repeat(lines)))
}

#[test]
fn a_pointer_move_over_a_long_code_block_does_not_look_at_every_span_again() {
    let ((at_100, moves_100), (at_200, moves_200)) = (code(100), code(200));
    assert!(at_100 >= 400, "the walk was not counted: {at_100}");
    assert!(moves_100 <= 200 && moves_100 == moves_200, "20 more hit tests: {moves_100} of 100 lines, {moves_200} of 200");
    assert!(at_200 <= at_100 * 5 / 2, "100 lines: {at_100}, 200 lines: {at_200}");
}

/// Each inline looks at everything in it, up to a number of levels.
#[test]
fn inlines_inside_each_other_do_not_cost_their_depth_times_what_they_hold() {
    let deep = |depth: usize| {
        let words = "word <i>word</i> ".repeat(100);
        walks(format!("<p style='margin:0;font:12px/18px sans-serif'>{}{words}{}</p>", "<b>".repeat(depth), "</b>".repeat(depth)))
    };
    let ((at_100, moves_100), (at_200, moves_200)) = (deep(100), deep(200));
    assert!(at_100 >= 200, "the walk was not counted: {at_100}");
    assert!(moves_100 <= 200 && moves_100 == moves_200, "20 more hit tests: {moves_100}, {moves_200}");
    assert!(at_200 <= at_100 * 5 / 4, "100 deep: {at_100}, 200 deep: {at_200}");
}
