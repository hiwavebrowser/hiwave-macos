//! Which element a click hits, every 5 px across and 2.5 px down, on and around a link of 32 shapes
//! (text, icons, pictures, spans with margins, padding and borders), on one line and wrapped, against
//! Chrome 148 (`tools/parity_oracle/link_hit_grid_log.mjs`).

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "the test font's height is known on macOS only")]
fn a_click_on_and_around_a_link_lands_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/link_hit_grid.json")).unwrap();
    let (mut engine, view) = super::wrapped_link_click_tests::page(data["css"].as_str().unwrap(), "x");
    let (mut wrong, mut right_now) = (Vec::new(), Vec::new());
    let pages = data["pages"].as_array().unwrap();
    for page in pages {
        engine.execute_script(view, &format!("document.body.innerHTML = {}; 0", page["body"])).expect("body");
        let mut say = |script: &str| {
            let got = engine.execute_script(view, data[script].as_str().unwrap()).expect(script);
            got.trim_start_matches("String(").trim_end_matches(')').trim_matches('"').to_string()
        };
        let got = say("ask");
        match (page["chrome"] == got.as_str(), page["gap"].as_str()) {
            (false, None) => wrong.push(format!(
                "{}\n  chrome {}\n  here   {got}\n  {}",
                page["name"],
                page["chrome"].as_str().unwrap(),
                say("rule")
            )),
            (true, Some(why)) => right_now.push(format!("{} ({why})", page["name"])),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{} of {} pages wrong\n{}", wrong.len(), pages.len(), wrong.join("\n"));
    assert!(right_now.is_empty(), "as in Chrome now, no longer gaps: {}", right_now.join("; "));
}
