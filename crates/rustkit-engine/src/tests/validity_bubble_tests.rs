//! The message at an invalid control (validity_bubble.rs), through the engine's user-input entry points, and
//! what a report does to the page (events, focus, scrolling) as in Chrome for Testing 148.0.7778.216
//! (docs/diagnostics/2026-12-21/form_report.html, form_report_cft148.json).

use super::*;

const PAGE: &str = r#"<!DOCTYPE html><html><body style="margin:0;height:3000px">
<form id="f"><input id="a" type="email" required style="position:absolute;left:10px;top:10px;width:150px;height:20px;margin:0">
<button id="go" style="position:absolute;left:10px;top:100px;width:100px;height:30px">Go</button></form>
<input id="other" style="position:absolute;left:400px;top:10px;width:100px;height:20px">
<script>var sent = 0; f.onsubmit = function (e) { sent++; e.preventDefault(); };</script></body></html>"#;

const REPORT: &str = include_str!("../../../../docs/diagnostics/2026-12-21/form_report.html");
const CHROME: &str = include_str!("../../../../docs/diagnostics/2026-12-21/form_report_cft148.json");

fn page(html: &str) -> Option<(Engine, EngineViewId)> {
    page_with(html, EngineConfig::default())
}

fn page_with(html: &str, config: EngineConfig) -> Option<(Engine, EngineViewId)> {
    let mut engine = match Engine::new(config) {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("Skipping test: no engine ({e:?})");
            return None;
        }
    };
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, html).expect("load_html");
    Some((engine, id))
}

fn click(engine: &mut Engine, id: EngineViewId, x: f32, y: f32) {
    engine.mouse_down_at_point(id, x, y);
    engine.click_at_point(id, x, y);
}

fn pump(engine: &mut Engine, id: EngineViewId) -> LivePump {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.pump_live(id, 16))
}

/// The text the bubble shows, its lines joined; empty when there is none.
fn shown(engine: &Engine, id: EngineViewId) -> String {
    let view = &engine.views[&id];
    let list = view.display_list.clone().expect("display list");
    let from = list.commands.len() - view.lay.select_popup_painted.get();
    let lines = list.commands.iter().skip(from).filter_map(|c| match c {
        rustkit_layout::DisplayCommand::Text { text, .. } if text != "!" => Some(text.clone()),
        _ => None,
    });
    lines.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_stopped_submission_says_why_and_follows_the_typing() {
    let Some((mut engine, id)) = page(PAGE) else { return };
    click(&mut engine, id, 50.0, 115.0);
    assert_eq!(shown(&engine, id), "Please fill out this field.");
    engine.handle_text_key(id, 0x58, "x", false, false, false);
    assert_eq!(shown(&engine, id), "Please include an '@' in the email address. 'x' is missing an '@'.");
    for key in ["@", "y"] {
        engine.handle_text_key(id, 0, key, false, false, false);
    }
    assert_eq!(shown(&engine, id), "", "it is valid now");
    click(&mut engine, id, 50.0, 115.0);
    assert_eq!(engine.execute_script(id, "String(sent)").unwrap(), "String(\"1\")");
    assert_eq!(shown(&engine, id), "");
}

#[test]
fn it_goes_when_the_focus_does_and_when_its_time_is_up() {
    let Some((mut engine, id)) = page(PAGE) else { return };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    engine.execute_script(id, "f.reportValidity()").unwrap();
    assert_eq!(shown(&engine, id), "Please fill out this field.");
    engine.relayout(id).unwrap();
    assert_eq!(shown(&engine, id), "Please fill out this field.", "a relayout keeps it");
    click(&mut engine, id, 450.0, 20.0);
    rt.block_on(engine.pump_live(id, 16));
    assert_eq!(shown(&engine, id), "");

    engine.execute_script(id, "f.reportValidity()").unwrap();
    assert_ne!(shown(&engine, id), "");
    std::thread::sleep(std::time::Duration::from_millis(5100));
    rt.block_on(engine.pump_live(id, 16));
    assert_eq!(shown(&engine, id), "");
}

#[test]
fn a_report_focuses_and_scrolls_as_in_chrome() {
    let Some((mut engine, id)) = page(REPORT) else { return };
    let got = engine.execute_script(id, "run().join('\\n')").unwrap();
    let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).replace("\\n", "\n");
    let chrome: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    let want: Vec<&str> = chrome["log"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert_eq!(got.lines().collect::<Vec<_>>(), want);
}

#[test]
fn it_follows_a_click_a_pick_and_script() {
    let html = r#"<!DOCTYPE html><body style="margin:0">
<input id="c" type="checkbox" required style="position:absolute;left:10px;top:10px;width:20px;height:20px;margin:0">
<select id="s" required style="position:absolute;left:10px;top:100px"><option value="">Choose</option><option>One</option></select>
<input id="t" required style="position:absolute;left:10px;top:200px"></body>"#;
    let Some((mut engine, id)) = page(html) else { return };
    engine.execute_script(id, "c.reportValidity()").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "Please check this box if you want to proceed.");
    click(&mut engine, id, 20.0, 20.0);
    pump(&mut engine, id);
    assert_eq!(engine.execute_script(id, "String(c.checked)").unwrap(), "String(\"true\")");
    assert_eq!(shown(&engine, id), "", "a click");

    engine.execute_script(id, "s.reportValidity()").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "Please select an item in the list.");
    let select = engine.views[&id].document.as_ref().unwrap().get_element_by_id("s").unwrap().id.raw();
    assert!(engine.pick_select_option(id, select, 1));
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "", "a pick");

    engine.execute_script(id, "t.reportValidity()").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "Please fill out this field.");
    engine.execute_script(id, "t.value = 'x'").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "", "script");
}

#[test]
fn a_custom_elements_and_a_buttons_message_stay_until_they_are_valid() {
    let html = r#"<!DOCTYPE html><body><x-field id="x" tabindex="0" style="display:block;width:100px;height:20px"></x-field>
<input id="other"><button id="b">Send</button><script>
customElements.define('x-field', class extends HTMLElement {
  static get formAssociated() { return true; }
  constructor() { super(); this.inner = this.attachInternals(); this.inner.setValidity({ customError: true }, 'Its own'); }
});</script></body>"#;
    let Some((mut engine, id)) = page(html) else { return };
    engine.execute_script(id, "x.inner.reportValidity()").unwrap();
    assert_eq!(shown(&engine, id), "Its own");
    engine.execute_script(id, "other.value = 'a'").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "Its own");
    engine.execute_script(id, "x.inner.setValidity({}); other.value = 'b'").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "");

    engine.execute_script(id, "b.setCustomValidity('Not now'); b.reportValidity()").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "Not now");
    engine.execute_script(id, "b.blur()").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "");
}

#[test]
fn it_goes_with_its_control_and_with_its_page() {
    let Some((mut engine, id)) = page(PAGE) else { return };
    engine.execute_script(id, "f.reportValidity()").unwrap();
    assert_ne!(shown(&engine, id), "");
    engine.execute_script(id, "a.remove()").unwrap();
    pump(&mut engine, id);
    assert_eq!(shown(&engine, id), "");
    assert!(engine.views[&id].lay.validity_bubble.borrow().is_none());

    let Some((mut engine, id)) = page(PAGE) else { return };
    engine.execute_script(id, "f.reportValidity()").unwrap();
    assert_ne!(shown(&engine, id), "");
    engine.load_html(id, PAGE).expect("load_html");
    assert_eq!(shown(&engine, id), "");
    assert!(engine.views[&id].lay.validity_bubble.borrow().is_none());
}

/// An idle page's loop is told when the bubble's time is up, however many reports there were.
#[test]
fn a_turn_says_when_the_time_is_up() {
    let Some((mut engine, id)) = page(PAGE) else { return };
    assert_eq!(pump(&mut engine, id).next_timer_ms, None);
    engine.execute_script(id, "for (var i = 0; i < 50; i++) f.reportValidity()").unwrap();
    let next = pump(&mut engine, id).next_timer_ms.expect("a wake");
    assert!((1..=5001).contains(&next), "{next}");
    engine.execute_script(id, "a.setCustomValidity('x'.repeat(100000)); a.reportValidity()").unwrap();
    let next = pump(&mut engine, id).next_timer_ms.expect("a wake");
    assert!((5001..=30001).contains(&next), "{next}");
    engine.execute_script(id, "a.blur()").unwrap();
    assert_eq!(pump(&mut engine, id).next_timer_ms, None);
}

/// Checking the control again keeps to the live stop, after typing and in a turn.
#[test]
fn a_check_that_does_not_end_is_stopped_and_the_bubble_goes() {
    let config = || EngineConfig {
        script_budget_ms: 300,
        interrupt_scripts_at_budget: true,
        // The stop is never below the turn's allowance (5 s by default), so both are set, with
        // room for the steps before the loop on a busy machine.
        live_turn_budget_ms: 1_500,
        live_script_stop_ms: Some(1_500),
        // Only the stop may end the loop: at the default limit a fast machine ends it there first, and the
        // record reads `Threw` (as in vm_interrupt_tests).
        script_loop_iteration_limit: u64::MAX / 2,
        ..EngineConfig::default()
    };
    let html = "<!DOCTYPE html><body><input id=\"a\" pattern=\"(a|a)*b\" value=\"c\"></body>";
    let long = "a.value = 'a'.repeat(60)";
    let endless = "a.getAttribute = function (name) { \
                     if (name === 'pattern') for (;;); \
                     return Element.prototype.getAttribute.call(this, name); }";
    for (script, typed) in [(long, false), (endless, true)] {
        let Some((mut engine, id)) = page_with(html, config()) else { return };
        engine.execute_script(id, "a.reportValidity()").unwrap();
        pump(&mut engine, id);
        assert_eq!(shown(&engine, id), "Please match the requested format.", "{script}");
        engine.execute_script(id, script).unwrap();
        let stops = |engine: &Engine| {
            engine.views[&id].script_log.iter().filter(|r| r.outcome == ScriptOutcome::OverBudget).count()
        };
        assert_eq!(stops(&engine), 0, "{script}");
        if typed {
            engine.handle_text_key(id, 0x58, "x", false, false, false);
        } else {
            pump(&mut engine, id);
        }
        assert_eq!(stops(&engine), 1, "{script}: {:#?}", engine.views[&id].script_log);
        assert_eq!(shown(&engine, id), "", "{script}");
        assert_eq!(engine.execute_script(id, "String(1 + 1)").unwrap(), "String(\"2\")", "{script}");
    }
}

/// The field shows what was typed; script and the form have the domain in ASCII, as in Chrome 148.
#[test]
fn a_typed_address_with_a_non_ascii_domain_submits_in_ascii() {
    let html = "<!DOCTYPE html><body><form id=\"f\" action=\"http://x.test/go\"><input id=\"a\" name=\"a\" type=\"email\"></form></body>";
    let Some((mut engine, id)) = page(html) else { return };
    engine.execute_script(id, "a.focus()").unwrap();
    for key in "me@exämple.de".chars() {
        engine.handle_text_key(id, 0, &key.to_string(), false, false, false);
    }
    assert_eq!(engine.execute_script(id, "a.value + ' ' + f.reportValidity()").unwrap(), "String(\"me@xn--exmple-cua.de true\")");
    assert_eq!(shown(&engine, id), "");
    let document = engine.views[&id].document.clone().unwrap();
    let field = document.get_element_by_id("a").unwrap().id.raw();
    assert_eq!(engine.views[&id].lay.edit_states.borrow()[&field].value(), "me@exämple.de");
    engine.views.get_mut(&id).unwrap().url = Some(Url::parse("http://x.test/").unwrap());
    let sent = engine.form_submission(id, &document.get_element_by_id("f").unwrap(), None).expect("a submission");
    assert_eq!(sent.url, "http://x.test/go?a=me%40xn--exmple-cua.de");
}

/// At a control in a fixed box, the bubble is held to the window with it.
#[test]
fn it_stays_at_a_control_in_a_fixed_box_when_the_page_scrolls() {
    use rustkit_layout::DisplayCommand as C;
    let html = r#"<!DOCTYPE html><body style="margin:0;height:3000px"><input id="p" required style="position:absolute;left:10px;top:700px">
<div style="position:fixed;left:100px;top:200px"><input id="a" required style="position:absolute;left:0;top:0;width:150px;height:20px;margin:0"></div></body>"#;
    let Some((mut engine, id)) = page(html) else { return };
    // The bubble's white box, and whether the page's scroll moves it.
    let place = |engine: &Engine| {
        let view = &engine.views[&id];
        let list = view.display_list.clone().unwrap();
        let from = list.commands.len() - view.lay.select_popup_painted.get();
        let bubble = &list.commands[from..];
        let rect = bubble.iter().find_map(|c| match c {
            C::RoundedRect { color, rect, .. } if *color == rustkit_css::Color::WHITE => Some((rect.x, rect.y)),
            _ => None,
        });
        let held = matches!(bubble.first(), Some(C::PushViewportFixed)) && matches!(bubble.last(), Some(C::PopViewportFixed));
        (rect.expect("a bubble"), held)
    };
    engine.execute_script(id, "a.reportValidity()").unwrap();
    let (at, held) = place(&engine);
    // Below the field, 26 px high with its padding and border, and the arrow.
    assert_eq!(at.1, 234.0);
    assert!(held);
    // A wheel's delta: negative scrolls down.
    engine.scroll_view(id, 0.0, -300.0).unwrap();
    assert_eq!(engine.views[&id].scroll_offset.1, 300.0);
    engine.relayout(id).unwrap();
    assert_eq!(place(&engine), (at, true));
    engine.execute_script(id, "p.reportValidity()").unwrap();
    assert!(!place(&engine).1, "a control in the page moves with it");
}
