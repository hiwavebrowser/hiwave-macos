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

#[test]
fn hitdump_boxes() {
    fn walk(b: &rustkit_layout::LayoutBox, depth: usize) {
        let (c, m) = (b.dimensions.content, b.dimensions.margin_box());
        let kind = format!("{:?}", b.box_type);
        println!(
            "{}{:.24} disp={:?} content={:.1},{:.1} {:.1}x{:.1} margin={:.1},{:.1} {:.1}x{:.1} lines={:?}",
            "  ".repeat(depth), kind, b.style.display, c.x, c.y, c.width, c.height, m.x, m.y, m.width, m.height,
            b.text_line_fragments().map(|l| l.iter().map(|r| (r.x, r.y, r.width, r.height)).collect::<Vec<_>>())
        );
        b.children.iter().for_each(|c| walk(c, depth + 1));
    }
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/link_hit_grid.json")).unwrap();
    let (mut engine, view) = super::wrapped_link_click_tests::page(data["css"].as_str().unwrap(), "x");
    let letters = "(function(){var p=document.getElementById('p'),o=[],w=document.createTreeWalker(p,4),n;while((n=w.nextNode())){for(var k=0;k<n.data.length;k++){if(n.data[k]!=='x')continue;var r=document.createRange();r.setStart(n,k);r.setEnd(n,k+1);var g=r.getClientRects()[0];if(g)o.push(g.left+','+g.top+'+'+g.height);}o.push('|');}return o.join(' ');})()";
    for name in [
        "one line: a line break", "wrapped: a line break", "wrapped: a small word", "wrapped: a big word", "wrapped: a moved icon",
        "wrapped: an inline-block with text", "wrapped, centred: a low icon first", "wrapped, centred: a low icon last",
        "wrapped, centred: a high icon last", "wrapped, centred: a wide icon last", "wrapped, centred: a span with margins last",
        "wrapped, centred: padding, a low icon first", "wrapped, centred: a small word",
    ] {
        let page = data["pages"].as_array().unwrap().iter().find(|p| p["name"] == name).unwrap();
        engine.execute_script(view, &format!("document.body.innerHTML = {}; 0", page["body"])).expect("body");
        println!("#### {name}\n{:?}\n{:?}", engine.execute_script(view, letters), engine.execute_script(view, data["rule"].as_str().unwrap()));
        walk(engine.views.get(&view).unwrap().layout.as_ref().unwrap(), 0);
    }
    panic!("dump");
}
