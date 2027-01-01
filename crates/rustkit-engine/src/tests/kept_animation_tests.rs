//! What inherits from an element that animates is not kept: the animation ends in a frame that no build sees, and the
//! next build of a part of the page must not serve the animation's values.

use super::*;
use crate::restyle_plan::{set_retained_styles_for_test, splice_mismatches_for_test, splices_for_test, RetainedStyles};

const PAGE: &str = "<!doctype html><style>p{color:rgb(0,0,0)}p::before{content:'before '}p::after{content:'after'}\
    i{background-color:inherit}</style>\
    <body><div><p id=p>text <i id=i>under it</i><b id=b style='display:none'>hidden <u id=u>deeper</u></b></p></div><div id=w>w</div>";

/// What script reads of the heirs, and every colour that is painted.
const ASK: &str = "[getComputedStyle(p).color, getComputedStyle(p, '::before').color, getComputedStyle(p, '::after').color,\
    getComputedStyle(i).color, getComputedStyle(i).backgroundColor, getComputedStyle(b).color, getComputedStyle(u).color, w.offsetWidth].join(' ')";

/// The answers after each of `steps`, each step a task of its own, and how many parts were built alone.
fn answers(mode: RetainedStyles, steps: &[&str]) -> (Vec<String>, usize) {
    set_retained_styles_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, PAGE).expect("load");
    let before = splices_for_test().0;
    let mut said = Vec::new();
    for step in steps {
        engine.execute_script(view, step).expect("script");
        engine.flush_script_dom_writes(view, None).expect("flush");
        if !step.starts_with("w.style") {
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
        "a = i.parentNode.parentNode.animate([{fontSize:'30px', color:'rgb(255,0,0)'},{fontSize:'30px', color:'rgb(255,0,0)'}], {duration:100000}); p.style.color = 'inherit'",
    ];
    let mut wrong = Vec::new();
    for comes in COMES {
        for goes in ["a.cancel()", "a.finish()"] {
            for between in ["0", "b.offsetWidth", "i.style.paddingLeft = '1px'; p.offsetWidth; i.style.paddingLeft = ''"] {
                let steps = ["w.style.width = '10px'; w.offsetWidth", comes, "w.style.width = '15px'", goes, between,
                    "w.style.width = '20px'", "w.style.width = '25px'; w.offsetWidth"];
                let (whole, _) = answers(RetainedStyles::Off, &steps);
                let (kept, spliced) = answers(RetainedStyles::Boxes, &steps);
                assert!(spliced > 0, "nothing was built alone: {}", splices_for_test().1);
                for (turn, (whole, kept)) in whole.iter().zip(&kept).enumerate() {
                    if whole != kept {
                        wrong.push(format!("{comes}\n{goes}; {between}; turn {turn}:\n  whole {whole}\n  kept  {kept}"));
                    }
                }
                let before = splice_mismatches_for_test();
                answers(RetainedStyles::BoxesVerify, &steps);
                assert_eq!(splice_mismatches_for_test(), before, "{goes}; {between}");
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n\n"));
}
