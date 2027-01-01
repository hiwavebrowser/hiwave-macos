//! An animation or a transition ends in a frame that builds nothing. What script reads and what is painted then is the
//! element as it is without it.

use super::*;
use crate::restyle_plan::{set_retained_styles_for_test, RetainedStyles};

/// What script reads of `a` after `steps`, each given its time in frames, and what is painted.
fn end_of(mode: RetainedStyles, page: &str, steps: &[(&str, u64)]) -> (String, String) {
    set_retained_styles_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, &format!("<!doctype html>{page}<div id=w>w</div>")).expect("load");
    for (script, ms) in steps {
        engine.execute_script(view, script).expect("script");
        engine.flush_script_dom_writes(view, None).expect("flush");
        animation_test_support::pump(&mut engine, view, *ms, 16);
    }
    let painted: Vec<String> = engine.views[&view].display_list.as_ref().expect("painted").commands.iter().map(|c| format!("{c:?}")).collect();
    let ask = "var s = getComputedStyle(a); [s.opacity, s.color, s.backgroundColor, getComputedStyle(a, '::before').color, getComputedStyle(a, '::after').color].join('|')";
    let read = engine.execute_script(view, ask).expect("read");
    set_retained_styles_for_test(None);
    (read, painted.join("\n"))
}

/// An element without a box reads what a frame made of its animation, too, in every mode.
#[test]
fn an_element_without_a_box_reads_the_frame() {
    let mut wrong = Vec::new();
    for page in ["<div id=a style='display:contents'>menu</div>", "<div id=a style='display:none'>menu</div>"] {
        for mode in [RetainedStyles::Off, RetainedStyles::Boxes] {
            for end in ["m.cancel()", "m.finish()"] {
                let start = "window.m = a.animate([{backgroundColor:'rgb(9,0,0)',opacity:0.5},{backgroundColor:'rgb(9,0,0)',opacity:0.5}], {duration:1e8})";
                let (read, _) = end_of(mode, page, &[(start, 16), ("w.style.width = '10px'", 16), (end, 16)]);
                if !read.contains("1|rgb(0, 0, 0)|rgba(0, 0, 0, 0)|") {
                    wrong.push(format!("{page} {mode:?} {end}: {read}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A pseudo-element that takes its element's colour reads what a frame made of it, in every mode. One with a colour of
/// its own keeps it.
#[test]
fn a_pseudo_element_reads_the_frame_of_its_element() {
    let page = "<style>#a{transition:color .2s}#a::before{content:'b'}#a::after{content:'c';color:rgb(0,0,7)}</style><div id=a>menu</div>";
    for mode in [RetainedStyles::Off, RetainedStyles::Boxes] {
        let (read, _) = end_of(mode, page, &[("a.style.color = 'rgb(200,0,0)'", 320)]);
        assert!(read.contains("|rgb(200, 0, 0)|rgba(0, 0, 0, 0)|rgb(200, 0, 0)|rgb(0, 0, 7)"), "{mode:?}: {read}");
    }
}

/// The last frame of a transition paints the value itself, not one that a rounding made of it.
#[test]
fn a_transition_ends_at_its_very_end_value() {
    let page = "<style>#a{transition:opacity .2s linear}</style><div id=a>menu</div>";
    let (_, painted) = end_of(RetainedStyles::Off, page, &[("a.style.opacity = '0.4'", 320)]);
    assert!(painted.contains("PushOpacity(0.4)"), "{painted}");
}

/// A pseudo-element's colour may be the element's because it inherits it, or only look like it. Read and painted in the
/// middle of a transition and after it, each time as after a build of the whole page at that moment.
#[test]
fn a_pseudo_element_of_the_same_colour_by_itself_keeps_it() {
    set_retained_styles_for_test(Some(RetainedStyles::Off));
    let (mut wrong, mut own_colours) = (Vec::new(), Vec::new());
    for own in ["color:black", "color:rgb(0,0,0)", "color:initial", "color:inherit", "color:currentcolor", "color:unset", "color:nonsense", "color:black;color:inherit", "all:initial;content:'b'", ""] {
        let page = format!(
            "<!doctype html><style>#a{{color:black;transition:color .2s linear}}#a::before{{content:'b';{own}}}#a::after{{content:'c'}}</style><div id=a>menu</div>"
        );
        let shows = |engine: &mut Engine, view: EngineViewId| {
            let ask = "[null, '::before', '::after'].map(function (p) { return getComputedStyle(a, p).color; }).join('|')";
            let painted: Vec<String> = engine.views[&view].display_list.as_ref().expect("painted").commands.iter().map(|c| format!("{c:?}")).collect();
            format!("{}\n{}", engine.execute_script(view, ask).expect("read"), painted.join("\n"))
        };
        for (when, ms) in [("half-way", 96), ("after it", 320)] {
            let mut engine = Engine::new(EngineConfig::default()).expect("engine");
            let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
            engine.load_html(view, &page).expect("load");
            engine.execute_script(view, "a.style.color = 'rgb(200,0,0)'").expect("script");
            engine.flush_script_dom_writes(view, None).expect("flush");
            let builds = engine.views[&view].lay.layout_builds.get();
            animation_test_support::pump(&mut engine, view, ms, 16);
            let built = engine.views[&view].lay.layout_builds.get() - builds;
            let frames = shows(&mut engine, view);
            engine.relayout(view).expect("relayout");
            let whole = shows(&mut engine, view);
            if frames != whole {
                wrong.push(format!("{own:?} {when}, {built} builds:\n{frames}\nwhole {whole}"));
            }
            own_colours.push(format!("{own:?} {when}, {built} builds: {}", whole.lines().next().unwrap_or_default()));
        }
    }
    set_retained_styles_for_test(None);
    eprintln!("{}", own_colours.join("\n"));
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n\n"));
}
