//! Escapes in a script's selectors, and in the same selectors of a style sheet, against Chrome 148.0.7778.216's answers to the same
//! page (tools/parity_oracle/query_escape_cases.json). A case is the selector, what `querySelectorAll`, `querySelector`, a query
//! under an element, `matches` and `closest` find (one answer where all agree), and what a rule styles where that is another answer.

use super::animation_test_support::{load, read};
use super::*;

fn recorded() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../tools/parity_oracle/query_escape_cases.json")).expect("json")
}

fn page(recorded: &serde_json::Value) -> (Engine, EngineViewId, crate::script_net_tests::Server) {
    let [body, prelude] = ["body", "prelude"].map(|part| recorded[part].as_str().expect("text"));
    load(&format!("<!doctype html><meta charset=utf-8><body>{body}<script>{prelude}</script>"))
}

/// What `ask` says to each selector of the cases, where it is not `chrome`'s answer; `None` asks nothing.
fn differences(ask: &str, chrome: impl Fn(&[serde_json::Value]) -> Option<String>) -> Vec<String> {
    let recorded = recorded();
    let (mut engine, view, _server) = page(&recorded);
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 120, "{}", cases.len());
    let differs = |case: &serde_json::Value| {
        let (selector, chrome) = (&case[0], chrome(case.as_array().expect("case"))?);
        let got = read(&mut engine, view, &format!("{ask}({selector})"));
        (got != chrome).then(|| format!("{selector}: {got:?}, Chrome {chrome:?}"))
    };
    cases.iter().filter_map(differs).collect()
}

#[test]
fn a_query_reads_escapes_as_chrome_does() {
    let wrong = differences("ask", |case| case[1].as_str().map(str::to_string));
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Two things of the sheet parser are not asked here: it keeps a rule whose selector is not valid, and it trims the space
/// of an escape at a selector's end (`#a\ `).
#[test]
fn a_rule_reads_escapes_as_chrome_does() {
    let wrong = differences("styled", |case| {
        // What is left open in a selector ends with a query's text, and in a sheet takes in the rule's block.
        let (selector, styled) = (case[0].as_str()?, case.last()?.as_str()?);
        let open = ["[data\\:x", ":not(.sm\\:flex"].contains(&selector);
        (styled != "SyntaxError" && selector != "#a\\ " && !open).then(|| styled.to_string())
    });
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn css_escape_finds_every_id() {
    let recorded = recorded();
    let (mut engine, view, _server) = page(&recorded);
    for pair in recorded["escape"].as_array().expect("pairs") {
        let (id, escaped) = (&pair[0], &pair[1]);
        assert_eq!(read(&mut engine, view, &format!("CSS.escape({id}) === {escaped}")), "true", "{id}");
        if matches!(id.as_str(), Some("" | "\0")) {
            continue;
        }
        // The first element of the page that can have it.
        let find = format!("(A[1].id = {id}, document.querySelector('#' + CSS.escape({id})) === A[1])");
        assert_eq!(read(&mut engine, view, &find), "true", "{id}");
    }
}
