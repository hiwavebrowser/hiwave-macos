//! A restyle without a layout puts boxes into the kept tree. The pointer, a pressed button or the focus can be elsewhere
//! then than when the tree was kept, and back again before the next build of a part.

use super::*;
use crate::restyle_plan::{last_restyle_miss_for_test, set_retained_styles_for_test, splices_for_test, RetainedStyles};

enum Step {
    Script(&'static str),
    Pointer(f32, f32),
    Press(f32, f32),
    Release(f32, f32),
}
use Step::{Pointer, Press, Release, Script};

const ON: Step = Pointer(10.0, 10.0);
const OFF: Step = Pointer(300.0, 250.0);

/// What is painted and what script reads of `a` and `b` after `steps`, each settled by itself, with nothing read between
/// them, and whether the last one was a build of a part.
fn end_of(mode: RetainedStyles, page: &str, steps: &[Step]) -> (String, bool) {
    set_retained_styles_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let html = format!("<!doctype html><style>body{{margin:0}}#a{{width:40px;height:40px}}</style>{page}<div id=w>w</div>");
    engine.load_html(view, &html).expect("load");
    let (mut before, mut short) = (0, String::new());
    for step in steps {
        before = splices_for_test().0;
        match step {
            Script(script) => {
                engine.execute_script(view, script).expect("script");
                engine.flush_script_dom_writes(view, None).expect("flush");
            }
            Pointer(x, y) => engine.mouse_move_at_point(view, *x, *y),
            Press(x, y) => {
                engine.mouse_down_at_point(view, *x, *y);
            }
            Release(x, y) => engine.release_at_point(view, *x, *y),
        }
        short += &format!("{}; ", last_restyle_miss_for_test());
    }
    let spliced = splices_for_test().0 > before;
    let painted: Vec<String> = engine.views[&view].display_list.as_ref().expect("painted").commands.iter().map(|c| format!("{c:?}")).collect();
    let ask = "[a, window.b || a].map(function (e) { var s = getComputedStyle(e); return s.backgroundColor + s.color; }).join()";
    let read = engine.execute_script(view, ask).expect("read");
    set_retained_styles_for_test(None);
    eprintln!("KEPT-POINTER {mode:?} {page} last spliced {spliced}, {}, misses {short}", splices_for_test().1);
    (format!("{read}\n{}", painted.join("\n")), spliced)
}

#[test]
fn a_state_that_came_and_went_leaves_nothing_in_the_kept_tree() {
    const W1: Step = Script("w.style.width = '10px'");
    const W2: Step = Script("w.style.width = '20px'");
    const A: Step = Script("a.style.outlineColor = 'blue'");
    const B: Step = Script("b.style.outlineColor = 'blue'");
    let hover = "<style>#a:hover{background-color:rgb(9,0,0)}</style><div id=a></div>";
    let active = "<style>#a:active{background-color:rgb(9,0,0)}</style><div id=a></div>";
    let focus = "<style>#a:focus{background-color:rgb(9,0,0)}</style><div id=a tabindex=0></div>";
    let sibling = "<style>#a:hover ~ #b{background-color:rgb(9,0,0)}</style><div id=a></div><div id=b>b</div>";
    let child = "<style>#a:hover{color:rgb(9,0,0)}</style><div id=a><div id=b>b</div></div>";
    let cases: Vec<(&str, Vec<Step>)> = vec![
        (hover, vec![OFF, W1, ON, A, OFF, W2]),
        (hover, vec![ON, W1, OFF, A, ON, W2]),
        (active, vec![ON, W1, Press(10.0, 10.0), A, Release(10.0, 10.0), W2]),
        (active, vec![ON, Press(10.0, 10.0), W1, Release(10.0, 10.0), A, Press(10.0, 10.0), W2]),
        (focus, vec![Script("a.focus()"), Script("a.blur()"), W1, Script("a.focus()"), A, Script("a.blur()"), W2]),
        (focus, vec![Script("a.focus()"), W1, Script("a.blur()"), A, Script("a.focus()"), W2]),
        (sibling, vec![OFF, W1, ON, B, OFF, W2]),
        (child, vec![OFF, W1, ON, B, OFF, W2]),
    ];
    let (mut wrong, count) = (Vec::new(), cases.len());
    for (at, (page, steps)) in cases.into_iter().enumerate() {
        let (whole, _) = end_of(RetainedStyles::Off, page, &steps);
        let (kept, spliced) = end_of(RetainedStyles::Boxes, page, &steps);
        if whole != kept {
            wrong.push(format!("{at} {page}\nwhole {whole}\nkept  {kept}"));
        }
        if !spliced {
            wrong.push(format!("{at} {page}: the last write was not built alone: {}", splices_for_test().1));
        }
    }
    assert!(wrong.is_empty(), "{} of {count} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
}
