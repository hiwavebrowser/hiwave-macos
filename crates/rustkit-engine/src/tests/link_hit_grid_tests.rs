//! Which element a click hits, every 5 px across and 2.5 px down, on and around a link of 32 shapes
//! (text, icons, pictures, spans with margins, padding and borders), on one line and wrapped, against
//! Chrome 148 (`tools/parity_oracle/link_hit_grid_log.mjs`). A page with a `gap` is not as in Chrome yet, for
//! that reason; where the layout draws something elsewhere, a click must still land on what is drawn.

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
        let (right, drawn) = (page["chrome"] == got.as_str(), say("rule"));
        // Points of a gap page that may miss what is drawn there; none given: a gap of the hit test itself.
        let off = page["off"].as_u64().map(|off| format!("{off} "));
        match page["gap"].as_str() {
            Some(why) if right => right_now.push(format!("{} ({why})", page["name"])),
            Some(_) if off.as_deref().is_none_or(|off| drawn.starts_with(off)) => {}
            None if right => {}
            _ => wrong.push(format!("{}\n  chrome {}\n  here   {got}\n  {drawn}", page["name"], page["chrome"].as_str().unwrap())),
        }
        println!("{} | {got} | {drawn}", page["name"]);
    }
    assert!(wrong.is_empty(), "{} of {} pages wrong\n{}", wrong.len(), pages.len(), wrong.join("\n"));
    assert!(right_now.is_empty(), "as in Chrome now, no longer gaps: {}", right_now.join("; "));
}
