//! A frame of an animation is placed on the boxes that are there, without a build (`check_frame_over`).

use super::*;
use crate::restyle_plan::{box_lookup_visits_for_test, set_retained_styles_for_test, RetainedStyles};

/// A block in an inline has the inline's colour, though its box stands beside the inline's and not in it: a frame of
/// the inline's animation reaches it, read in the animation's own task and painted after it.
#[test]
fn a_colour_that_an_inline_animates_reaches_the_block_it_is_split_around() {
    let to = |colour: &str| format!("s.animate([{{color:'{colour}'}},{{color:'{colour}'}}], {{duration:100000}})");
    let read = "getComputedStyle(d).color + getComputedStyle(s).color";
    for mode in [RetainedStyles::Off, RetainedStyles::Boxes] {
        for in_task in [true, false] {
            set_retained_styles_for_test(Some(mode));
            let mut engine = Engine::new(EngineConfig::default()).expect("engine");
            let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
            engine.load_html(view, "<!doctype html><body><div>x <span id=s>y<div id=d>z</div></span></div>").expect("load");
            let mut run = |script: &str| {
                let said = engine.execute_script(view, script).expect("script");
                engine.flush_script_dom_writes(view, None).expect("flush");
                said
            };
            run(&format!("{}; {read}", to("rgb(68, 9, 3)")));
            let now = match in_task {
                true => run(&format!("{}; {read}", to("rgb(89, 9, 3)"))),
                false => {
                    run(&to("rgb(89, 9, 3)"));
                    run(read)
                }
            };
            let list = engine.views[&view].display_list.as_ref().expect("painted");
            let painted = list.commands.iter().any(|c| format!("{c:?}").contains("r: 68"));
            set_retained_styles_for_test(None);
            assert!(now.contains("rgb(89, 9, 3)rgb(89, 9, 3)"), "{mode:?}, in the task: {in_task}: {now}");
            assert!(!painted, "{mode:?}, in the task: {in_task}: the first colour is still painted");
        }
    }
}

/// Many links that change colour together are looked through at once: one walk over the boxes, not one for each.
#[test]
fn a_frame_looks_once_for_all_the_inlines_that_change_colour() {
    for (inside, most) in [("link", 0), ("<b>link</b>", 6_000)] {
        let html = format!("<!doctype html><body>{}", format!("<p><a>{inside}</a></p>").repeat(400));
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        engine.load_html(view, &html).expect("load");
        let to = |colour: &str| {
            format!(
                "document.querySelectorAll('a').forEach(function (a) {{ a.animate([{{color:'{colour}'}},{{color:'{colour}'}}], {{duration:100000}}); }});\
                 getComputedStyle(document.querySelector('a')).color"
            )
        };
        engine.execute_script(view, &to("rgb(68, 9, 3)")).expect("script");
        engine.flush_script_dom_writes(view, None).expect("flush");
        let before = box_lookup_visits_for_test();
        let said = engine.execute_script(view, &to("rgb(89, 9, 3)")).expect("script");
        let visits = box_lookup_visits_for_test() - before;
        assert!(said.contains("rgb(89, 9, 3)"), "{said}");
        assert!(visits <= most, "{inside}: {visits} boxes looked at for 400 links");
    }
}
