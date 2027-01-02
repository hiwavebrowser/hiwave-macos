//! A build of some elements only leaves the others out, and one of those can hold a float that narrows a size
//! container after it, whose queries then answer otherwise. What was left out must count as it did when it was built.

use super::*;
use crate::restyle_plan::{set_retained_styles_for_test, splice_mismatches_for_test, splices_for_test, RetainedStyles};

/// This thread's builds keep box trees in a mode until this is dropped.
struct Kept;

impl Kept {
    fn new(mode: RetainedStyles) -> Self {
        set_retained_styles_for_test(Some(mode));
        Kept
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        set_retained_styles_for_test(None);
    }
}

fn load(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, html).expect("load");
    (engine, view)
}

fn run(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let raw = engine.execute_script(view, script).expect("script");
    raw.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&raw).to_string()
}

/// Containers beside floats, and elements whose queries always hold where the container's size is known.
const PAGE: &str = "<!doctype html><style>body{margin:0;font:10px/10px monospace}p{margin:0;height:10px}#w{width:400px}
    .c{display:flow-root;container-type:inline-size}.s{display:flow-root;container-type:size;height:20px}
    .f{float:left;width:100px;height:45px}.g{float:right;width:60px;height:45px}
    .o{overflow:hidden}.k{contain:layout}.e{display:contents}.h{display:none}.r{display:flow-root}.l{clear:left}
    .b::before{content:'';float:left;width:80px;height:45px}.a::after{content:'';float:left;width:80px;height:45px}
    @container (min-width:1px){.q{z-index:7}}@container (min-width:330px){.n{float:left;width:50px;height:45px}}</style>
    <body><div id=w><div id=s1><div id=s2><b id=x>x</b></div></div><div id=m class=c><p id=q1 class=q>t</p></div><div id=n><div id=z class=c><p id=q2 class=q>t</p></div><i id=y>y</i></div><div id=v class=c><p id=q3 class=q>t</p><u id=u>u</u></div><div id=t class=c><p id=q4 class=q>t</p></div></div>";

const ASK: &str = "window.N = {}; [].forEach.call(document.querySelectorAll('[id]'), function (e) { N[e.id] = e; });
    window.ask = function () { return ['m', 'z', 'v', 't'].map(function (k) { return N[k].offsetWidth; })
        .concat(['q1', 'q2', 'q3', 'q4'].map(function (k) { return getComputedStyle(N[k]).zIndex; })).join(' '); };";

/// Every other write changes nothing of a float, and what holds the floats is then left out of the build.
const TURNS: [&str; 74] = [
    "0",
    "N.q4.style.color = 'red'",
    "N.x.className = 'f'",
    "N.q4.style.color = 'green'",
    "N.q1.textContent = 'u'",
    "N.q2.style.height = '11px'",
    "N.s2.className = 'o'",
    "N.q4.style.height = '11px'",
    "N.s2.className = 'e'",
    "N.q4.style.height = '12px'",
    "N.s2.className = 'k'",
    "N.q4.style.height = '13px'",
    "N.s2.className = 'r'",
    "N.q1.style.height = '12px'",
    "N.s2.className = ''",
    "N.q1.style.height = '13px'",
    "N.s1.className = 'o'",
    "N.q3.style.height = '12px'",
    "N.s1.className = 'e'",
    "N.q3.style.height = '13px'",
    "N.s1.className = 'h'",
    "N.q3.style.height = '14px'",
    "N.x.className = ''",
    "N.s1.className = ''",
    "N.q3.style.height = '15px'",
    "N.s2.className = 'b'",
    "N.q3.style.height = '16px'",
    "N.s2.className = 'a'",
    "N.q2.style.height = '12px'",
    "N.s2.className = ''",
    "N.x.className = 'f'; N.x.remove()",
    "N.q2.style.height = '13px'",
    "N.s2.append(N.x)",
    "N.q2.style.height = '14px'",
    "N.x.className = 'g'",
    "N.q4.style.height = '14px'",
    "N.m.className = 'c l'",
    "N.q4.style.height = '15px'",
    "N.m.className = 'c'; N.x.className = ''",
    "N.y.className = 'f'",
    "N.q4.style.height = '16px'",
    "N.q2.textContent = 'v'",
    "N.n.className = 'o'",
    "N.q4.style.height = '17px'",
    "N.n.className = ''",
    "N.q2.style.height = '15px'",
    "N.m.className = 'c f'",
    "N.q4.style.height = '18px'",
    "N.m.className = 'c'; N.y.className = ''",
    "N.q1.style.height = '14px'",
    "N.q4.style.height = '10px'",
    "N.q3.style.height = '10px'",
    "N.w.style.width = '300px'",
    "N.q3.style.height = '11px'",
    "N.w.style.width = '440px'",
    "N.q3.style.height = '12px'",
    "N.u.className = 'n'",
    "N.w.style.width = '300px'",
    "N.q4.style.height = '11px'",
    "N.v.className = ''",
    "N.q4.style.height = '12px'",
    "N.w.style.width = '440px'",
    "N.q4.style.height = '13px'",
    "N.v.className = 'c s'",
    "N.q4.style.height = '14px'",
    "N.w.append(N.s1)",
    "N.q4.style.height = '15px'",
    "N.w.insertBefore(N.s1, N.m)",
    "N.q4.style.height = '16px'",
    "N.s1.innerHTML = '<b><b class=g>t</b></b>'",
    "N.q4.style.height = '17px'",
    "N.s1.textContent = ''",
    "N.q4.style.height = '18px'",
    "N.m.className = 'c'; N.x.className = 'f'",
];

/// A float leaves the size of the containers after it unknown, whichever elements a build makes.
#[test]
fn containers_beside_floats_answer_as_in_a_whole_build_after_every_write() {
    let read = |mode: RetainedStyles, in_task: bool| -> Vec<String> {
        let _kept = Kept::new(mode);
        let (spliced, mismatches) = (splices_for_test().0, splice_mismatches_for_test());
        let (mut engine, view) = load(PAGE);
        run(&mut engine, view, ASK);
        let mut turn = |write: &str| match in_task {
            true => run(&mut engine, view, &format!("{write}; ask()")),
            false => {
                run(&mut engine, view, write);
                run(&mut engine, view, "ask()")
            }
        };
        let answers = TURNS.iter().map(|write| turn(write)).collect();
        assert_eq!(splice_mismatches_for_test(), mismatches, "{mode:?}, in the task: {in_task}");
        let spliced = splices_for_test().0 - spliced;
        assert!(mode == RetainedStyles::Off || spliced > 30, "{mode:?}: only {spliced} builds were partial");
        answers
    };
    for in_task in [true, false] {
        let whole = read(RetainedStyles::Off, in_task);
        for known in ["400 400 400 400 7 7 7 7", "300 300 300 400 auto auto auto auto", "400 400 300 300 7 7 auto auto"] {
            assert!(whole.iter().any(|answer| answer == known), "{known} is not among {whole:?}");
        }
        for mode in [RetainedStyles::Boxes, RetainedStyles::BoxesVerify] {
            for ((write, whole), kept) in TURNS.iter().zip(&whole).zip(read(mode, in_task)) {
                assert_eq!(&kept, whole, "{mode:?}, in the task: {in_task}, {write}");
            }
        }
    }
}

/// A container that a `cq*` unit asked is measured also while a float leaves its size unknown to the queries. What its
/// queries say under it must follow the float, though no measured size moved and nothing under it was written.
#[test]
fn a_container_that_a_unit_asked_follows_the_floats_before_it() {
    let page = "<!doctype html><style>body{margin:0;font:10px/10px monospace}#w{width:400px}.c{container-type:inline-size}.f{float:left}\
        .b::before{content:'';float:left;width:80px;height:45px}i{display:block;width:10cqw}@container (min-width:1px){.q{z-index:7}}</style>\
        <body><div id=w><b id=x>x</b><div id=p><div id=s class=c><p id=q class=q>t</p><i>i</i></div></div><u id=u>u</u></div>";
    let ask = "getComputedStyle(document.getElementById('q')).zIndex";
    let answers = |mode, in_task: bool| -> Vec<String> {
        let _kept = Kept::new(mode);
        let (mut engine, view) = load(page);
        run(&mut engine, view, "window.N = {}; [].forEach.call(document.querySelectorAll('[id]'), function (e) { N[e.id] = e; })");
        let writes = [
            "0", "N.p.className = 'b'", "N.u.style.height = '1px'", "N.p.className = ''", "N.u.style.height = '2px'",
            "N.x.className = 'f'", "N.u.style.height = '3px'", "N.x.className = ''", "N.p.className = 'b'; N.u.style.height = '4px'", "N.p.className = ''",
        ];
        writes.iter().map(|write| match in_task {
            true => run(&mut engine, view, &format!("{write}; {ask}")),
            false => {
                run(&mut engine, view, write);
                run(&mut engine, view, ask)
            }
        }).collect()
    };
    for in_task in [true, false] {
        let whole = answers(RetainedStyles::Off, in_task);
        assert!(whole.iter().any(|z| z == "7") && whole.iter().any(|z| z == "auto"), "{whole:?}");
        for mode in [RetainedStyles::Boxes, RetainedStyles::BoxesVerify] {
            assert_eq!(answers(mode, in_task), whole, "{mode:?}, in the task: {in_task}");
        }
    }
}

/// Elements before the one written are not built, though the page has containers and a float among them.
#[test]
fn a_write_behind_many_siblings_builds_only_what_was_written() {
    let _kept = Kept::new(RetainedStyles::Boxes);
    let html = format!(
        "<!doctype html><style>.c{{container-type:inline-size}}.f{{float:left;width:9px;height:9px}}\
         @container (min-width:1px){{p{{z-index:7}}}}</style><body>{}<div class=f>f</div>\
         <div class=c id=r><p>t</p></div>{}</body>",
        "<div class=c><p>t</p></div>".repeat(300),
        "<div class=c><p>t</p></div>".repeat(300),
    );
    let (mut engine, view) = load(&html);
    run(&mut engine, view, "window.r = document.getElementById('r'); r.style.height = '20px'; r.offsetHeight");
    for height in 21..25 {
        let (spliced, passes) = (splices_for_test().0, engine.views[&view].lay.container_passes.get());
        let read = run(&mut engine, view, &format!("r.style.height = '{height}px'; r.offsetHeight"));
        assert!(read.contains(&height.to_string()), "{read}");
        assert_eq!(splices_for_test().0, spliced + 1, "{}", splices_for_test().1);
        assert_eq!(engine.views[&view].lay.container_passes.get(), passes, "no container's answer changed");
        let built = engine.views[&view].lay.last_build_elements.get();
        assert!(built < 10, "the read built {built} elements");
    }
}

/// Frame after frame of writes that change the layout: each builds from the tree the one before it kept.
#[test]
fn a_long_row_of_layout_writes_keeps_the_box_tree() {
    let _kept = Kept::new(RetainedStyles::Boxes);
    let html = format!("<!doctype html><body><div id=a>a</div>{}</body>", "<p>t</p>".repeat(50));
    let (mut engine, view) = load(&html);
    run(&mut engine, view, "document.getElementById('a').style.height = '9px'");
    let before = splices_for_test().0;
    for height in 10..40 {
        run(&mut engine, view, &format!("document.getElementById('a').style.height = '{height}px'"));
        assert_eq!(splices_for_test().0, before + height - 9, "at {height}: {}", splices_for_test().1);
    }
}

/// Four containers in each other, each as wide as the one around it lets it be: a new width of the outer one takes more
/// layouts than one relayout makes, and the next relayout goes on. The tree that is kept in between answers by sizes of
/// before, so nothing may be built alone into it.
#[test]
fn a_tree_whose_containers_had_not_settled_is_not_kept() {
    let page = "<!doctype html><style>body{margin:0}#r{display:flex;width:500px}#x{width:300px;height:5px}.c{container-type:inline-size}\
        #a{flex:1}#b,#c,#d{width:100px}#e{width:10px;height:10px}@container (min-width:300px){#b,#c,#d{width:300px}#e{width:77px}}</style>\
        <div id=r><div id=x></div><div id=a class=c><div id=b class=c><div id=c class=c><div id=d class=c><div id=e></div></div></div></div></div></div><p id=w>w</p>";
    let widths = "['a', 'b', 'c', 'd', 'e'].map(function (k) { return document.getElementById(k).offsetWidth; }).join()";
    let of = |mode, steps: &[&str]| {
        let _kept = Kept::new(mode);
        let (mut engine, view) = load(page);
        for step in steps {
            run(&mut engine, view, step);
        }
        run(&mut engine, view, widths)
    };
    let narrow = "document.getElementById('x').style.width = '50px'";
    let narrow_and_read = "document.getElementById('x').style.width = '50px'; document.body.offsetHeight";
    let other = ["document.getElementById('w').style.width = '9px'", "document.getElementById('w').style.width = '8px'"];
    let mut wrong = Vec::new();
    for steps in [vec!["0", narrow, other[0]], vec!["0", narrow, other[0], other[1]], vec!["0", narrow_and_read, other[0]], vec!["0", narrow_and_read]] {
        let (whole, kept) = (of(RetainedStyles::Off, &steps), of(RetainedStyles::Boxes, &steps));
        eprintln!("KEPT-UNSETTLED {steps:?}: whole {whole}, kept {kept}");
        if whole != kept {
            wrong.push(format!("{steps:?}: whole {whole}, kept {kept}"));
        }
    }
    assert_eq!(of(RetainedStyles::Off, &["0", narrow, other[0], other[1]]), "450,300,300,300,77", "the page settles in the end");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
