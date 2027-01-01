//! A restyle without a layout puts boxes into the kept tree. The pointer, a pressed button or the focus can be elsewhere
//! then than when the tree was kept, and back again before the next build of a part.

use super::*;
use crate::kept_records::{FLOATS_MOVED, IGNORED, MOVED, PATCHED, SVG_MOVES};
use crate::restyle_plan::{last_restyle_miss_for_test, set_retained_styles_for_test, splices_for_test, RetainedStyles};

enum Step {
    Script(&'static str),
    Pointer(f32, f32),
    Press(f32, f32),
    Release(f32, f32),
    /// The window is dragged to a new size: the page is laid out at the next turn of the loop, and scripts can come first.
    Bounds(u32, u32),
    /// The user types into `a`.
    Type(&'static str),
    Wait(u64),
}
use Step::{Pointer, Press, Release, Script, Type, Wait};

const ON: Step = Pointer(10.0, 10.0);
const OFF: Step = Pointer(300.0, 250.0);
const W1: Step = Script("w.style.paddingLeft = '10px'");
/// Read in its task. After the pointer moved, a relayout builds the page whole (the key of its kept styles names the
/// state), but a read in a task builds into the kept tree.
const W2: Step = Script("w.style.paddingLeft = '20px'; w.offsetWidth");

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
            Step::Bounds(width, height) => engine.set_view_bounds(view, Bounds { x: 0, y: 0, width: *width, height: *height }).expect("bounds"),
            Type(text) => {
                let view = &engine.views[&view];
                let field = view.document.as_ref().unwrap().get_element_by_id("a").unwrap().id.raw();
                let mut states = view.lay.edit_states.borrow_mut();
                states.entry(field).or_insert_with(|| rustkit_dom::forms::TextEditState::with_value("")).insert_text(text);
            }
            Wait(ms) => animation_test_support::pump(&mut engine, view, *ms, 16),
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
        // The first press also moves the focus, which builds the page whole.
        (active, vec![ON, Press(10.0, 10.0), Release(10.0, 10.0), W1, Press(10.0, 10.0), A, Release(10.0, 10.0), W2]),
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

/// Each check for what no write is on record for, by what it says (`kept_records::outdated`): a page that comes out
/// right with it, and wrong without.
#[test]
fn without_any_one_check_a_page_comes_out_wrong() {
    const DOWN: Step = Press(10.0, 10.0);
    let cases: Vec<(&'static str, &str, Vec<Step>)> = vec![
        ("miss:hover", "<style>#a:hover{background-color:rgb(9,0,0)}</style><div id=a></div>", vec![OFF, W1, ON, W2]),
        ("miss:active", "<style>#a:active{background-color:rgb(9,0,0)}</style><div id=a></div>", vec![ON, W1, DOWN, W2]),
        ("miss:focus", "<style>#a:focus{background-color:rgb(9,0,0)}</style><div id=a tabindex=0></div>", vec![W1, Script("a.focus()"), W2]),
        ("miss:controls", "<input id=a>", vec![W1, Type("typed"), W2]),
        ("miss:viewport", "<style>@media (max-width:350px){#a{background-color:red}}</style><div id=a></div>", vec![W1, Step::Bounds(300, 300), W2]),
        (PATCHED, "<style>#a:hover{background-color:rgb(9,0,0)}</style><div id=a></div>", vec![OFF, W1, ON, Script("a.style.outlineColor = 'blue'"), OFF, W2]),
        (MOVED, "<style>#a{transition:background-color .2s}</style><div id=a></div>", vec![Script("a.style.backgroundColor = 'rgb(200,0,0)'"), Wait(320), W2]),
        (
            FLOATS_MOVED,
            "<style>.on i{float:left}.c{container-type:inline-size}@container (min-width:10px){#b{color:red}}</style><div id=a><i>f</i></div><div class=c><b id=b>b</b></div>",
            vec![W1, Script("a.className = 'on'; w.style.paddingLeft = '20px'; w.offsetWidth")],
        ),
    ];
    let mut wrong = Vec::new();
    for (check, page, steps) in cases {
        let whole = end_of(RetainedStyles::Off, page, &steps).0;
        let kept = end_of(RetainedStyles::Boxes, page, &steps).0;
        IGNORED.with(|ignored| ignored.set(check));
        let (without, spliced) = end_of(RetainedStyles::Boxes, page, &steps);
        IGNORED.with(|ignored| ignored.set(""));
        eprintln!("KEPT-CHECK {check}: right with it {}, without it {}, the last write built alone then {spliced}", kept == whole, without == whole);
        if kept != whole || without == whole {
            wrong.push(check);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// An svg's moving paint has a check too, and no page is known that needs it: each build of a part compares the markup that
/// was drawn. In the middle of a transition and after it.
#[test]
fn an_svg_in_a_transition_is_right_without_its_check_too() {
    const MOVING: &str = "<style>circle{fill:black;transition:fill .2s linear}</style><svg id=a><circle id=c cx=9 cy=9 r=9 /></svg>";
    const TURNS_RED: Step = Script("c.style.fill = 'rgb(200,0,0)'");
    for wait in [96, 320] {
        let steps = [W1, TURNS_RED, Wait(wait), W2];
        let whole = end_of(RetainedStyles::Off, MOVING, &steps).0;
        for ignored in ["", SVG_MOVES] {
            IGNORED.with(|i| i.set(ignored));
            let (kept, spliced) = end_of(RetainedStyles::Boxes, MOVING, &steps);
            IGNORED.with(|i| i.set(""));
            assert_eq!(kept, whole, "{wait} ms, without {ignored:?}");
            assert!(ignored.is_empty() || spliced, "the last write was not built alone");
        }
    }
}

/// A frame hears of a zoom before the page around it is laid out, and may write to that page and read it: still at the
/// old zoom, so the kept tree is not of another one (`kept_records::outdated` asserts it).
#[test]
fn a_frame_that_hears_of_a_zoom_reads_the_page_around_it_as_from_a_whole_build() {
    let html = "<!doctype html><style>@media (min-resolution:1.5dppx){#a{background-color:red}}</style><div id=a>a</div><div id=w>w</div><iframe id=f src=/f></iframe>";
    let read = |mode: RetainedStyles| {
        set_retained_styles_for_test(Some(mode));
        let server = crate::script_net_tests::serve_routes(vec![("/", "text/html", html.to_string()), ("/f", "text/html", "<!doctype html><p>f</p>".to_string())]);
        let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{}/", server.port)).expect("url"))).expect("load");
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            rt.block_on(engine.pump_live(view, 20));
        }
        let listens = "window.got = []; f.contentWindow.onresize = function () { w.style.paddingLeft = '20px'; got.push(w.offsetWidth + getComputedStyle(a).backgroundColor); }";
        for script in [listens, "w.style.paddingLeft = '10px'; w.offsetWidth"] {
            engine.execute_script(view, script).expect("script");
            engine.flush_script_dom_writes(view, None).expect("flush");
        }
        let before = splices_for_test().0;
        engine.set_view_zoom(view, 2.0).expect("zoom");
        let got = engine.execute_script(view, "got.join()").expect("read");
        let (after, why) = splices_for_test();
        set_retained_styles_for_test(None);
        eprintln!("KEPT-ZOOM {mode:?}: {got}, {} built alone, {why}", after - before);
        got
    };
    let whole = read(RetainedStyles::Off);
    assert!(whole.contains("rgb"), "the frame did not read: {whole}");
    assert_eq!(read(RetainedStyles::Boxes), whole);
}
