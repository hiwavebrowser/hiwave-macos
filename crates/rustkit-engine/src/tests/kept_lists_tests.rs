//! Children that come, go and move: a build over the kept box tree builds what came and leaves the other children's
//! boxes, and every box is where Chrome has it.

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

/// The answers after each of `turns`, and whether every splice was what the whole page builds.
fn answers(mode: RetainedStyles, in_task: bool, html: &str, prelude: &str, writes: &[String]) -> (Vec<String>, bool) {
    let _kept = Kept::new(mode);
    let mismatches = splice_mismatches_for_test();
    let (mut engine, view) = load(html);
    run(&mut engine, view, prelude);
    let said = writes.iter().map(|write| match in_task {
        true => run(&mut engine, view, &format!("{write}; ask()")),
        false => {
            run(&mut engine, view, write);
            run(&mut engine, view, "ask()")
        }
    });
    let said = said.collect();
    (said, splice_mismatches_for_test() == mismatches)
}

/// The first element whose box differs.
fn difference(ours: &str, theirs: &str) -> Option<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (ours.split(' ').collect(), theirs.split(' ').collect());
    let first = a.iter().zip(&b).position(|(a, b)| a != b).or((a.len() != b.len()).then(|| a.len().min(b.len())))?;
    Some(format!("element {first}: {:?}, not {:?}", a.get(first), b.get(first)))
}

/// Chrome 148: the box of every element after each write, with the read in the write's task and in a later one. On a
/// system with other fonts than the recording's, only the kept boxes are compared, with whole builds.
#[test]
fn boxes_are_where_chrome_has_them_after_children_come_go_and_move() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/kept_list_cases.json")).expect("cases");
    let text = |value: &serde_json::Value| value.as_str().expect("text").to_string();
    let html = format!("<!doctype html><style>{}</style><body>{}", text(&recorded["css"]), text(&recorded["body"]));
    let turns = recorded["turns"].as_array().expect("turns");
    let (writes, chrome): (Vec<String>, Vec<String>) = turns.iter().map(|turn| (text(&turn[0]), text(&turn[1]))).unzip();
    let prelude = text(&recorded["prelude"]);
    let mut wrong = Vec::new();
    for in_task in [true, false] {
        let whole = answers(RetainedStyles::Off, in_task, &html, &prelude, &writes).0;
        let mut compare = |what: &str, got: &[String], with: &[String]| {
            for ((write, got), with) in writes.iter().zip(got).zip(with) {
                wrong.extend(difference(got, with).map(|d| format!("{what}, in the task: {in_task}, {write}: {d}")));
            }
        };
        if cfg!(target_os = "macos") {
            compare("whole builds with Chrome", &whole, &chrome);
        }
        for mode in [RetainedStyles::Boxes, RetainedStyles::BoxesVerify] {
            let (kept, same) = answers(mode, in_task, &html, &prelude, &writes);
            compare(&format!("{mode:?}"), &kept, &whole);
            assert!(same, "{mode:?}, in the task: {in_task}: a splice is not what the whole page builds");
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// A child that comes into a list of blocks is built alone, one that goes builds nothing, in body as well.
#[test]
fn the_other_children_of_a_list_are_not_built_again() {
    let _kept = Kept::new(RetainedStyles::Boxes);
    let html = format!(
        "<!doctype html><style>.r{{height:9px}}</style><body><div id=a>{}</div>{}</body>",
        "<div class=r><b>t</b></div>".repeat(300),
        "<div class=r><b>t</b></div>".repeat(300)
    );
    let (mut engine, view) = load(&html);
    let new = "var n = document.createElement('div'); n.className = 'r'; n.innerHTML = '<b>n</b>';";
    for list in ["document.getElementById('a')", "document.body"] {
        run(&mut engine, view, &format!("window.L = {list}; L.firstChild.style.height = '10px'; L.offsetHeight"));
        for (write, most) in [
            (format!("{new} L.append(n)"), 6),
            (format!("{new} L.insertBefore(n, L.children[150])"), 6),
            ("L.children[20].remove()".to_string(), 0),
            ("L.append(L.children[30])".to_string(), 6),
            (format!("L.children[3].remove(); {new} L.children[9].before(n)"), 6),
        ] {
            let (built, spliced) = (built_elements_for_test(), splices_for_test().0);
            run(&mut engine, view, &format!("{write}; L.offsetHeight"));
            let built = built_elements_for_test() - built;
            assert!(splices_for_test().0 > spliced, "{list}: {write}: {}", splices_for_test().1);
            assert!(built <= most, "{list}: {write}: built {built} elements");
        }
    }
}

/// What does not fit beside the boxes that are there builds its parent, and nothing above it.
#[test]
fn a_child_that_needs_its_siblings_builds_its_parent() {
    let _kept = Kept::new(RetainedStyles::Boxes);
    let html = format!(
        "<!doctype html><body><div id=a><p>1</p><p>2</p></div>{}</body>",
        "<div><b>t</b></div>".repeat(300)
    );
    let (mut engine, view) = load(&html);
    run(&mut engine, view, "window.A = document.getElementById('a'); A.style.width = '90px'; A.offsetHeight");
    for (write, now) in [
        ("A.append(document.createElement('span')); A.lastChild.textContent = 'inline'", "3"),
        ("A.append(document.createElement('li'))", "4"),
        ("A.append('text')", "5"),
    ] {
        let built = built_elements_for_test();
        let children = run(&mut engine, view, &format!("{write}; A.offsetHeight; String(A.childNodes.length)"));
        let built = built_elements_for_test() - built;
        assert_eq!(children, now);
        assert!(built < 20, "{write}: built {built} elements, {}", splices_for_test().1);
    }
}
