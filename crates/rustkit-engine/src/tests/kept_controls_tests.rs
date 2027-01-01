//! What script sets in a control is a write on record, and the kept tree stands. What the user types is not, and the
//! page is built whole, also when both come in one turn.

use super::*;
use crate::restyle_plan::{set_retained_styles_for_test, splices_for_test, RetainedStyles, HOLD_SCRIPT_FLUSH};

const CSS: &str = "body{margin:0;font:10px/10px monospace}#l{width:50px}#f{box-sizing:border-box;width:70px}\
                   #b:checked~#l{width:90px}#f:placeholder-shown{width:30px}";

struct Page {
    engine: Engine,
    view: EngineViewId,
}

impl Page {
    fn new(mode: RetainedStyles) -> Page {
        set_retained_styles_for_test(Some(mode));
        let html = format!(
            "<!doctype html><style>{CSS}</style><body><input type=checkbox id=b><input id=f placeholder=x>\
             <p id=l>label</p><main>{}</main></body>",
            "<span>rest </span>".repeat(300)
        );
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        engine.load_html(view, &html).expect("load");
        let mut page = Page { engine, view };
        page.run("window.B = document.getElementById('b'); window.ask = function () { return ['l', 'f'].map(function (i) { \
                  return document.getElementById(i).offsetWidth; }).join(); }; ask()");
        page
    }

    fn run(&mut self, script: &str) -> String {
        self.engine.execute_script(self.view, script).expect("script")
    }

    /// Typed text reaches the edit state the engine paints from, and no record of script's writes.
    fn types(&mut self, text: &str) {
        let view = &self.engine.views[&self.view];
        let field = view.document.as_ref().unwrap().get_element_by_id("f").unwrap().id.raw();
        let mut states = view.lay.edit_states.borrow_mut();
        states.entry(field).or_insert_with(|| rustkit_dom::forms::TextEditState::with_value("")).insert_text(text);
    }

    /// What `script` read, whether its one read was spliced, and why not.
    fn read(&mut self, script: &str) -> (String, usize, String) {
        let before = splices_for_test().0;
        let got = self.run(script);
        let (after, miss) = splices_for_test();
        (got, after - before, miss)
    }

    /// One turn: what `first` and `then` do with nothing published between them or after the second.
    fn turn(&mut self, mut first: impl FnMut(&mut Page), then: &str) -> (String, usize, String) {
        HOLD_SCRIPT_FLUSH.with(|h| h.set(true));
        first(self);
        let got = self.read(then);
        HOLD_SCRIPT_FLUSH.with(|h| h.set(false));
        got
    }

    fn publish(&mut self) {
        self.engine.flush_script_dom_writes(self.view, None).expect("flush");
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        HOLD_SCRIPT_FLUSH.with(|h| h.set(false));
        set_retained_styles_for_test(None);
    }
}

/// The widths of each turn, and how many of its reads were spliced.
fn turns(mode: RetainedStyles) -> Vec<(String, usize, String)> {
    let mut page = Page::new(mode);
    let mut out = Vec::new();
    // Script alone.
    out.push(page.turn(|_| (), "B.checked = true; ask()"));
    page.publish();
    // Script's write waits, the user types, script reads.
    out.push(page.turn(|page| { page.run("B.checked = false"); page.types("a"); }, "ask()"));
    // In the same turn again, and in the next.
    out.push(page.turn(|_| (), "B.checked = true; ask()"));
    page.publish();
    out.push(page.turn(|_| (), "B.checked = false; ask()"));
    page.publish();
    // The user types first.
    out.push(page.turn(|page| page.types("b"), "B.checked = true; ask()"));
    page.publish();
    out.push(page.turn(|_| (), "B.checked = false; ask()"));
    out
}

#[test]
fn what_the_user_types_beside_a_write_of_script_builds_the_page_whole() {
    let whole = turns(RetainedStyles::Off);
    let widths: Vec<&str> = whole.iter().map(|(got, ..)| got.as_str()).collect();
    let want = ["90,30", "50,70", "90,70", "50,70", "90,70", "50,70"].map(|w| format!("String(\"{w}\")"));
    assert_eq!(widths, want);
    let kept = turns(RetainedStyles::Boxes);
    assert_eq!(kept.iter().map(|(got, ..)| got.as_str()).collect::<Vec<_>>(), want, "{kept:?}");
    assert_eq!(kept.iter().map(|(_, spliced, _)| *spliced).collect::<Vec<_>>(), [1, 0, 1, 1, 0, 1], "{kept:?}");
    for typed in [1, 4] {
        assert_eq!(kept[typed].2, "miss:controls", "{kept:?}");
    }
    let mismatches = crate::restyle_plan::splice_mismatches_for_test();
    turns(RetainedStyles::BoxesVerify);
    assert_eq!(crate::restyle_plan::splice_mismatches_for_test(), mismatches);
}
