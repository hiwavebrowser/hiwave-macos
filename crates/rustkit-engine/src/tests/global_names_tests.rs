//! The names of a page's global object are among those Chrome 148 has there (tools/parity_oracle/global_names.json,
//! recorded in a page of a local server). A script that looks for a name Chrome lacks must not find it.

use super::animation_test_support::load;
use super::*;
use std::collections::BTreeSet;

#[test]
fn a_page_has_no_global_name_that_chrome_lacks() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/global_names.json")).expect("json");
    let chrome: BTreeSet<&str> = recorded["names"].as_array().expect("names").iter().filter_map(|n| n.as_str()).collect();
    let (mut engine, view, _server) = load("<!doctype html><body></body>");
    let ours = engine.execute_script(view, "Object.getOwnPropertyNames(window).join(' ')").expect("runs");
    let ours: BTreeSet<&str> = ours.trim_start_matches("String(\"").trim_end_matches("\")").split(' ').collect();
    assert!(ours.len() > 300, "{} names", ours.len());
    println!("Chrome alone: {:?}", chrome.difference(&ours).collect::<Vec<_>>());
    let alone: Vec<_> = ours.difference(&chrome).collect();
    assert!(alone.is_empty(), "{alone:?}");
}
