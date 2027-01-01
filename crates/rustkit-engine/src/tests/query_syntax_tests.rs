//! Which selectors a script's query takes and which it throws for, against Chrome 148.0.7778.216's answers to the same
//! (docs/diagnostics/2026-12-31/invalid_selectors: `record.mjs` asks querySelector, querySelectorAll, matches and closest).

use super::*;
use crate::selector_syntax::{is_selector_list, tokens};

const RECORD: &str = include_str!("../../../../docs/diagnostics/2026-12-31/invalid_selectors/cft148.json");

fn cases() -> Vec<(String, bool)> {
    let record: serde_json::Value = serde_json::from_str(RECORD).unwrap();
    assert_eq!(record["chrome"], "148.0.7778.216");
    let cases = record["cases"].as_array().unwrap();
    cases.iter().map(|case| (case[0].as_str().unwrap().to_owned(), case[1].as_bool().unwrap())).collect()
}

/// Deeper than the engine goes (`SELECTOR_NESTING_CAP`), which Chrome takes.
fn is_deep(selector: &str) -> bool {
    selector.matches('(').count() > SelectorMatcher::SELECTOR_NESTING_CAP
}

#[test]
fn a_query_throws_for_every_selector_chrome_throws_for() {
    let cases = cases();
    assert!(cases.len() > 3600, "{}", cases.len());
    let taken: Vec<_> = cases.iter().filter(|(s, valid)| !valid && SelectorMatcher::query_selector_prepared(s).valid).map(|(s, _)| s).collect();
    assert!(taken.is_empty(), "{} taken: {taken:#?}", taken.len());
}

#[test]
fn the_grammar_takes_every_selector_chrome_takes() {
    let refused: Vec<_> = cases().into_iter().filter(|(s, valid)| *valid && !is_deep(s) && !is_selector_list(s)).map(|(s, _)| s).collect();
    assert!(refused.is_empty(), "{} refused: {refused:#?}", refused.len());
}

/// Selectors that end early, with every character that means something in one: an answer each, whatever it is.
#[test]
fn a_selector_cut_anywhere_has_an_answer() {
    for (selector, _) in cases().iter().filter(|(s, _)| s.len() < 80) {
        for (at, _) in selector.char_indices() {
            for end in ["", "-->", "<!--", "\\", "\"", "(", "[", "/*", "|", "é", "\r\n", "\\\r\n"] {
                is_selector_list(&format!("{}{end}", &selector[..at]));
                is_selector_list(&format!("{end}{}", &selector[at..]));
            }
        }
    }
}

/// A token goes past a character at least, so a text has no more tokens than characters, and `:is()`, which reads whatever is in
/// it, comes to its end. The texts are random, from the pieces that mean something to the tokenizer.
#[test]
fn a_text_has_no_more_tokens_than_characters() {
    const PIECES: [&str; 40] = [
        "-->", "<!--", "--", "-", ">", "<", "!", "(", ")", "[", "]", "{", "}", ":is(", ":where(", ":not(", "a", "é", "1", ".", "+", "%", "#", "\\", "\"", "'",
        "\n", "\r", "\r\n", "\u{c}", " ", "/*", "*/", "/", "*", ",", "|", "=", "\0", ":",
    ];
    let mut random = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = |below: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % below as u64) as usize
    };
    for piece in PIECES {
        assert!(tokens(piece) <= piece.chars().count(), "{piece:?}");
    }
    for _ in 0..100_000 {
        let text: String = (0..next(12)).map(|_| PIECES[next(PIECES.len())]).collect();
        assert!(tokens(&text) <= text.chars().count(), "{text:?}");
        is_selector_list(&text);
        is_selector_list(&format!(":is({text}"));
    }
}

/// What a page's querySelectorAll finds, where the white space around a selector or an escape in it decides that.
#[test]
fn a_query_finds_what_chrome_finds() {
    let record: serde_json::Value = serde_json::from_str(RECORD).unwrap();
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    engine.load_html(view, "<!doctype html><body></body>").expect("loads");
    let script = format!(
        "var box = document.createElement('div'); box.innerHTML = {}; \
         encodeURIComponent(JSON.stringify({}.map(function (q) {{ var s = q[0]; \
         try {{ return [s, [].map.call(box.querySelectorAll(s), function (e) {{ return e.getAttribute('n'); }}).join()]; }} \
         catch (e) {{ return [s, e.name]; }} }})))",
        record["fixture"], record["finds"]
    );
    let answer = engine.execute_script(view, &script).expect("script runs");
    let text = answer.trim_start_matches("String(\"").trim_end_matches("\")");
    let pair = format!("v={text}");
    let (_, text) = url::form_urlencoded::parse(pair.as_bytes()).next().expect("a value");
    let ours: serde_json::Value = serde_json::from_str(&text).expect("json");
    let theirs = record["finds"].as_array().unwrap();
    let wrong: Vec<_> = ours.as_array().unwrap().iter().zip(theirs).filter(|(ours, theirs)| ours != theirs).collect();
    assert!(wrong.is_empty() && theirs.len() > 35, "ours, Chrome's: {wrong:#?}");
}
