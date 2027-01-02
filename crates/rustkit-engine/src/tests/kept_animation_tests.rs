//! What inherits from an element that animates is not kept: the animation ends in a frame that no build sees, and the
//! next build of a part of the page must not serve the animation's values.

use super::*;
use crate::restyle_plan::{
    built_elements_for_test,
    retained_mismatches_for_test, set_retained_styles_for_test, splice_mismatches_for_test, splices_for_test, RetainedStyles,
};

const CSS: &str = "p{color:rgb(0,0,0)}.g::before{content:'before '}.g::after{content:'after'}i{background-color:inherit}";

/// What is in the animated element. Where no other element shows its colour, its end is a frame without a build.
const INSIDE: [&str; 3] = [
    "<p id=p class=g>text<b id=b style='display:none'>hidden <u id=u>deeper</u></b></p>",
    "<p id=p>text<b id=b style='display:none'>hidden <u id=u>deeper</u></b></p>",
    "<p id=p class=g>text <i id=i>under it</i><b id=b style='display:none'>hidden <u id=u>deeper</u></b></p>",
];

/// What script reads of the heirs.
const ASK: &str = "[p, window.i, window.b, window.u].map(function (e) { return e ? [null, '::before', '::after'].map(function (q) {\
    var s = getComputedStyle(e, q); return s.color + s.backgroundColor + s.fontSize; }) : ''; }).join(' ') + w.offsetWidth";

/// The answers after each of `steps`, each step a task of its own, and how many parts were built alone.
fn answers(mode: RetainedStyles, inside: &str, steps: &[&str]) -> (Vec<String>, usize) {
    set_retained_styles_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, &format!("<!doctype html><style>{CSS}</style><body><div>{inside}</div><div id=w>w</div>")).expect("load");
    let before = splices_for_test().0;
    let mut said = Vec::new();
    for step in steps {
        let built = built_elements_for_test();
        engine.execute_script(view, step).expect("script");
        engine.flush_script_dom_writes(view, None).expect("flush");
        if !step.starts_with("w.style") {
            eprintln!("{mode:?} {step}: {} elements built", built_elements_for_test() - built);
            continue;
        }
        let painted: Vec<String> = engine.views[&view].display_list.as_ref().expect("painted").commands.iter().map(|c| format!("{c:?}")).collect();
        let read = engine.execute_script(view, ASK).expect("read");
        said.push(format!("{read}\n{}", painted.join("\n")));
    }
    let spliced = splices_for_test().0 - before;
    set_retained_styles_for_test(None);
    (said, spliced)
}

/// The colour comes, and goes again by each of the ways it can, with and without a read before the next write.
#[test]
fn what_inherits_from_an_animation_ends_with_it() {
    const COMES: [&str; 3] = [
        "a = p.animate([{backgroundColor:'rgb(0,0,255)'},{backgroundColor:'rgb(0,0,255)'}], {duration:100000})",
        "a = p.animate([{color:'rgb(255,0,0)'},{color:'rgb(255,0,0)'}], {duration:100000})",
        "a = p.parentNode.animate([{fontSize:'30px', color:'rgb(255,0,0)'},{fontSize:'30px', color:'rgb(255,0,0)'}], {duration:100000}); p.style.color = 'inherit'",
    ];
    let mut wrong = Vec::new();
    for inside in INSIDE {
        for comes in COMES {
            for goes in ["a.cancel()", "a.finish()"] {
                for between in ["0", "getComputedStyle(p, '::before').color", "p.style.paddingLeft = '1px'; p.offsetWidth; p.style.paddingLeft = ''"] {
                    let steps = ["w.style.width = '10px'; w.offsetWidth", comes, "w.style.width = '15px'", goes, between,
                        "w.style.width = '20px'", "w.style.width = '25px'; w.offsetWidth"];
                    compare(inside, &steps, &mut wrong);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n\n"));
}

fn compare(inside: &str, steps: &[&str], wrong: &mut Vec<String>) {
    let (whole, _) = answers(RetainedStyles::Off, inside, steps);
    let (kept, spliced) = answers(RetainedStyles::Boxes, inside, steps);
    assert!(spliced > 0, "nothing was built alone: {}", splices_for_test().1);
    for (turn, (whole, kept)) in whole.iter().zip(&kept).enumerate() {
        if whole != kept {
            wrong.push(format!("{inside}\n{}, turn {turn}:\n  whole {whole}\n  kept  {kept}", steps[1..5].join("\n")));
        }
    }
    if steps[4] != "0" {
        return;
    }
    let before = (splice_mismatches_for_test(), retained_mismatches_for_test());
    answers(RetainedStyles::BoxesVerify, inside, steps);
    let found = (splice_mismatches_for_test() - before.0, retained_mismatches_for_test() - before.1);
    if found != (0, 0) {
        wrong.push(format!("{inside}\n{}: {} boxes and {} styles are not what a whole build has", steps[1..5].join("\n"), found.0, found.1));
    }
}

/// What is painted, and what script reads of `a`, after `steps`: each a task of its own, and the time that passes after
/// it. Nothing is read between them: a read would build what a later step has to build.
fn end_of(mode: RetainedStyles, page: &str, steps: &[(&str, u64)]) -> (String, usize) {
    let time = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    set_retained_styles_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, &format!("<!doctype html>{page}<div id=w>w</div>")).expect("load");
    let before = splices_for_test().0;
    for (script, ms) in steps {
        engine.execute_script(view, script).expect("script");
        engine.flush_script_dom_writes(view, None).expect("flush");
        let mut left = *ms;
        while left > 0 {
            time.block_on(engine.pump_live(view, left.min(16)));
            left = left.saturating_sub(16);
        }
    }
    let painted: Vec<String> = engine.views[&view].display_list.as_ref().expect("painted").commands.iter().map(|c| format!("{c:?}")).collect();
    let read = engine.execute_script(view, "var s = getComputedStyle(a); s.opacity + s.color + s.backgroundColor + s.fill + getComputedStyle(a, '::before').color + getComputedStyle(a, '::after').color").expect("read");
    let spliced = splices_for_test().0 - before;
    set_retained_styles_for_test(None);
    (format!("{read}\n{}", painted.join("\n")), spliced)
}

/// `a` is restyled without a layout, which starts a transition or shows an animation. That ends in frames that build
/// nothing, and then another element is written.
#[test]
fn an_ended_animation_does_not_come_back_with_the_next_write() {
    const RED: &str = "window.m = a.animate([{color:'rgb(255,0,0)'},{color:'rgb(255,0,0)'}], {duration:1e8});";
    let shown = format!("{RED} a.style.backgroundColor = 'rgb(0,0,9)'");
    let root = "<style>#a{transition:color .2s}.dark #a{color:rgb(200,0,0)}</style><div id=a>menu</div>";
    let icon = "<style>#a{transition:fill .2s}.on{fill:rgb(200,0,0)}</style><svg width=20 height=20><path id=a d='M0 0h9v9z'/></svg>";
    let cases: [(&str, Vec<(&str, u64)>); 7] = [
        ("<style>#a{transition:opacity .2s}</style><div id=a>menu</div>", vec![("a.style.opacity = '0'", 320)]),
        ("<style>#a{transition:opacity .2s}</style><div id=a>menu</div>", vec![("a.style.opacity = '0'", 320), ("a.style.opacity = '1'", 320)]),
        ("<style>#a{transition:background-color .2s}</style><div id=a>menu <b>x</b></div>", vec![("a.style.backgroundColor = 'rgb(9,0,0)'", 320)]),
        ("<div id=a>menu</div>", vec![(shown.as_str(), 16), ("m.cancel()", 16)]),
        (root, vec![("document.documentElement.className = 'dark'", 320)]),
        (root, vec![("document.documentElement.className = 'dark'", 320), ("document.documentElement.className = ''", 320)]),
        (icon, vec![("a.setAttribute('class', 'on')", 320)]),
    ];
    let mut wrong = Vec::new();
    for (page, between) in cases {
        let mut steps = vec![("w.style.width = '10px'", 16)];
        steps.extend(between);
        steps.push(("w.style.width = '20px'", 0));
        let ((whole, _), (kept, spliced)) = (end_of(RetainedStyles::Off, page, &steps), end_of(RetainedStyles::Boxes, page, &steps));
        // An icon may build the page whole.
        if spliced == 0 && page != icon {
            wrong.push(format!("{page}: nothing was built alone: {}", splices_for_test().1));
        }
        if whole != kept {
            wrong.push(format!("{page}\n{steps:?}\nwhole {whole}\nkept  {kept}"));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n\n"));
}

/// An element that inherits a value from one animation and has another of its own, which does not inherit: what is under
/// it took the first. Green without the `|=` in `note_retained_animating` too: the element has no kept style while it
/// inherits from the animation, so the next build counts it as changed, and what is under it cascades.
#[test]
fn a_second_animation_hides_no_inherited_one() {
    let page = "<div id=g>text<div id=c style='display:contents'><b id=a style='display:none'>x</b><div id=s style='color:green'>s</div></div></div>";
    let one = "window.A = g.animate([{color:'red'},{color:'red'}], {duration:1e8});";
    let other = "window.B = c.animate([{backgroundColor:'blue'},{backgroundColor:'blue'}], {duration:1e8});";
    for start in [format!("{one}{other}"), format!("{other}{one}")] {
        let steps = [("w.style.width = '10px'", 16), (start.as_str(), 16), ("w.style.width = '15px'", 16), ("A.cancel(); B.cancel()", 16),
            ("s.style.width = '5px'", 0)];
        let ((whole, _), (kept, spliced)) = (end_of(RetainedStyles::Off, page, &steps), end_of(RetainedStyles::Boxes, page, &steps));
        assert!(spliced > 0, "nothing was built alone: {}", splices_for_test().1);
        eprintln!("KEPT-SECOND {start}: {spliced} builds of a part, last miss {}", splices_for_test().1);
        assert_eq!(kept, whole, "{start}");
    }
}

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
