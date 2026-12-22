//! What a page's sheets left in the thread's selector and rule caches goes once the next page has
//! loaded, except what that page uses too.
use super::*;
use crate::rule_index::{rule_index_sheets_for_test, sheet_caches_for_test};

const RULES: usize = 500;

fn engine_and_view() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    (engine, view)
}

/// A sheet of `RULES` rules, each `.name<i> p, .name<i>::before`.
fn sheet(name: &str) -> String {
    let rules: String = (0..RULES).map(|i| format!(".{name}{i} p, .{name}{i}::before {{ color: red }}")).collect();
    format!("<style>{rules}</style>")
}

fn load(engine: &mut Engine, view: EngineViewId, head: &str) {
    engine.load_html(view, &format!("<html><head>{head}</head><body><p>x</p></body></html>")).expect("load");
}

#[test]
fn a_loaded_page_releases_what_only_the_last_page_used() {
    let (mut engine, view) = engine_and_view();
    load(&mut engine, view, "");
    let empty = sheet_caches_for_test();
    load(&mut engine, view, &sheet("a"));
    let one = sheet_caches_for_test();
    assert!(one.0 >= empty.0 + RULES && one.1 >= empty.1 + RULES && one.2 >= empty.2 + RULES, "{empty:?} -> {one:?}");
    for name in ["b", "c", "d"] {
        load(&mut engine, view, &sheet(name));
        assert_eq!(sheet_caches_for_test(), one, "one page's worth after {name}");
    }
    load(&mut engine, view, "");
    assert_eq!(sheet_caches_for_test(), empty, "nothing of a page with sheets is left on one without");
}

/// The next page of a site finds its sheet indexed.
#[test]
fn a_sheet_the_next_page_links_too_is_not_indexed_again() {
    let (mut engine, view) = engine_and_view();
    let shared = sheet("s");
    load(&mut engine, view, &format!("{shared}{}", sheet("a")));
    let [_, indexed] = rule_index_sheets_for_test();
    load(&mut engine, view, &format!("{shared}{}", sheet("b")));
    load(&mut engine, view, &format!("{shared}{}", sheet("c")));
    let [_, after] = rule_index_sheets_for_test();
    assert_eq!(after - indexed, 2, "only the two sheets that differ");
}
