//! Two and more elements with one id, over turns of writes: `getElementById`, `#id` and `querySelectorAll` find what Chrome
//! 148.0.7778.216 finds (tools/parity_oracle/shared_id_cases.json).

use super::animation_test_support::{load, read};
use super::*;

#[test]
fn the_first_element_of_an_id_is_the_first_in_the_tree() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/shared_id_cases.json")).expect("json");
    let [body, prelude] = ["body", "prelude"].map(|part| recorded[part].as_str().expect("text"));
    let (mut engine, view, _server) = load(&format!("<!doctype html><body>{body}<script>{prelude}</script>"));
    let mut wrong = Vec::new();
    for turn in recorded["turns"].as_array().expect("turns") {
        let chrome = turn[1].as_str().expect("text");
        let got = read(&mut engine, view, &format!("((0, eval)({}), ask())", turn[0]));
        if got != chrome {
            wrong.push(format!("{}: {got}, Chrome {chrome}", turn[0]));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
