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

/// Chrome 148: the widths of four containers beside floats and what their queries styled, after each write. Every
/// other write changes nothing of a float, and what holds the floats is then left out of the build.
#[test]
fn containers_beside_floats_answer_as_in_chrome_after_every_write() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/float_container_cases.json")).expect("cases");
    let text = |value: &serde_json::Value| value.as_str().expect("text").to_string();
    let html = format!("<!doctype html><style>{}</style><body>{}", text(&recorded["css"]), text(&recorded["body"]));
    let mut wrong = Vec::new();
    for mode in [RetainedStyles::Off, RetainedStyles::Boxes, RetainedStyles::BoxesVerify] {
        for in_task in [true, false] {
            let _kept = Kept::new(mode);
            let (spliced, mismatches) = (splices_for_test().0, splice_mismatches_for_test());
            let (mut engine, view) = load(&html);
            run(&mut engine, view, &text(&recorded["prelude"]));
            for (at, turn) in recorded["turns"].as_array().expect("turns").iter().enumerate() {
                let (write, chrome) = (text(&turn[0]), text(&turn[1]));
                let got = match in_task {
                    true => run(&mut engine, view, &format!("{write}; ask()")),
                    false => {
                        run(&mut engine, view, &write);
                        run(&mut engine, view, "ask()")
                    }
                };
                if got != chrome {
                    wrong.push(format!("{mode:?}, in the task: {in_task}, {at} {write}: {got}, Chrome {chrome}"));
                }
            }
            if splice_mismatches_for_test() != mismatches {
                wrong.push(format!("{mode:?}, in the task: {in_task}: a splice is not what the whole page builds"));
            }
            let spliced = splices_for_test().0 - spliced;
            assert!(mode == RetainedStyles::Off || spliced > 30, "{mode:?}: only {spliced} builds were partial");
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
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
