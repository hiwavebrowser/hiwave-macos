//! SHEET-ADD-SCOPED-RESTYLE part A: the rule index is cached per sheet and
//! merged in document order, so a build after one sheet changed indexes that
//! sheet alone (docs/design/SHEET_ADD_SCOPED_RESTYLE.md). On the YouTube
//! replay each of the three sheets that arrive during the load rebuilt the
//! index of all ~19k rules (~160 ms each).
//!
//! Each case changes the page's sheets from script, then checks two things:
//! the cascade follows the change (`#t`'s size) and the build indexed only the
//! sheets whose selectors it had not indexed before. A sheet's index is a
//! function of its selectors alone, so a sheet that comes back (enabled again,
//! its media matching again, moved) is taken from the cache.
//!
//! The engine has no `@import`, so "an import inserted before an existing
//! sheet" is a new `<style>` inserted before one: the same change to the
//! sheet list (a new sheet ahead of existing ones, which all move).

use super::*;

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value)
        .to_string()
}

/// `#t` is 10px wide by sheet `a` and 5px high by sheet `b`; sheet `c` does
/// not style it.
const SHEETS: &str = "<style id=a>body{margin:0} #t{width:10px}</style>\
                      <style id=b>#t{height:5px} .q{color:red}</style>\
                      <style id=c>.z{color:blue} .z p{margin:1px}</style>";

fn page() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let html = format!("<html><head>{SHEETS}</head><body><div id=t></div></body></html>");
    engine.load_html(view, &html).expect("load_html");
    (engine, view)
}

fn size(engine: &mut Engine, view: EngineViewId) -> String {
    let w = read(engine, view, "document.getElementById('t').offsetWidth");
    let h = read(engine, view, "document.getElementById('t').offsetHeight");
    format!("{w}x{h}")
}

/// Runs each `(script, size)` step on one page in turn: after the script,
/// `#t` has `size` and the builds indexed `indexed` sheets. Returns what went
/// wrong.
fn steps(steps: &[(&str, &str, usize)]) -> Vec<String> {
    let (mut engine, view) = page();
    assert_eq!(size(&mut engine, view), "10x5", "the page as loaded");
    let mut wrong = Vec::new();
    for (script, want, want_indexed) in steps {
        let [_, before] = rule_index_sheets_for_test();
        engine.execute_script(view, script).expect("script");
        let got = size(&mut engine, view);
        let [_, after] = rule_index_sheets_for_test();
        let indexed = after - before;
        if got != *want || indexed != *want_indexed {
            wrong.push(format!(
                "{script}: #t {got} (want {want}), indexed {indexed} sheets (want {want_indexed})"
            ));
        }
    }
    wrong
}

const B: &str = "var b = document.getElementById('b');";

#[test]
fn insert_rule_and_delete_rule_index_the_changed_sheet_alone() {
    let wrong = steps(&[
        (&format!("{B} b.sheet.insertRule('#t{{height:7px}}', 1)"), "10x7", 1),
        (&format!("{B} b.sheet.deleteRule(1)"), "10x5", 0),
        (&format!("{B} b.sheet.deleteRule(0)"), "10x0", 1),
        (
            "document.getElementById('c').sheet.insertRule('#t{width:12px}', 0)",
            "12x0",
            1,
        ),
    ]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_disabled_or_removed_sheet_leaves_the_index_and_the_rest_is_kept() {
    let wrong = steps(&[
        (&format!("{B} b.sheet.disabled = true"), "10x0", 0),
        (&format!("{B} b.sheet.disabled = false"), "10x5", 0),
        (&format!("{B} b.remove()"), "10x0", 0),
        ("document.getElementById('c').remove()", "10x0", 0),
    ]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_sheets_media_change_keeps_the_index_in_step() {
    let wrong = steps(&[
        // Stops matching: the sheet keeps no rules.
        (&format!("{B} b.media = '(max-width: 100px)'"), "10x0", 0),
        // Matches again: the same selectors as before, from the cache.
        (&format!("{B} b.media = 'screen and (min-width: 100px)'"), "10x5", 0),
        (&format!("{B} b.removeAttribute('media')"), "10x5", 0),
        // `@media` inside a sheet, by CSSOM: a new selector list for it.
        (
            &format!("{B} b.sheet.insertRule('@media (min-width: 100px) {{ #t {{ height: 8px }} }}', 2)"),
            "10x8",
            1,
        ),
    ]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_sheet_inserted_before_others_and_a_reorder_merge_in_document_order() {
    let wrong = steps(&[
        // A new sheet ahead of `b`: `b` still comes later and wins.
        (
            &format!(
                "{B} var x = document.createElement('style'); x.id = 'x'; x.textContent = '#t{{height:9px}}'; \
                 document.head.insertBefore(x, b)"
            ),
            "10x5",
            1,
        ),
        // `b` moved ahead of it: now the new sheet wins. Nothing new to index.
        (
            &format!("{B} document.head.insertBefore(b, document.getElementById('a'))"),
            "10x9",
            0,
        ),
        // And the new sheet moved to the front: `b` wins again.
        (
            "document.head.insertBefore(document.getElementById('x'), document.head.firstChild)",
            "10x5",
            0,
        ),
    ]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
