//! A one-line text field shows its text only inside its padding, and while
//! it has the focus the text follows the caret. The numbers are Chrome
//! 148.0.7778.216's `scrollLeft`: a 20px Courier field (12.002 px a letter)
//! with 240 px of room and 60 letters. macOS only: other systems have
//! another Courier.
//!
//! The scroll is read from outside, as the input method does: how far the
//! caret's place in the window is from its place in the text.

use super::*;

const LETTER: f32 = 12.002;
/// The field's text starts here: 100 + 2 of border + 20 of padding.
const LEFT: f32 = 122.0;
const MIDDLE: f32 = 57.0;

fn page(script: &str) -> (Engine, EngineViewId) {
    let html = format!(
        "<html><body style='margin:0'><input id=f value='{}' style='position:absolute;left:100px;top:40px;width:284px;\
         box-sizing:border-box;padding:4px 20px;border:2px solid #0a0;font:20px Courier;outline:none'></body></html>",
        "abcdefghij".repeat(6)
    );
    let mut engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let view = engine.create_page_view(Bounds::new(0, 0, 700, 200)).expect("page view");
    engine.load_html(view, &html).expect("load");
    engine.execute_script(view, script).expect("script");
    engine.relayout(view).expect("relayout");
    (engine, view)
}

fn press(engine: &mut Engine, view: EngineViewId, x: f32) {
    engine.mouse_down_at_point(view, x, MIDDLE);
    engine.click_at_point(view, x, MIDDLE);
}

fn key(engine: &mut Engine, view: EngineViewId, code: u32, name: &str, times: usize) {
    for _ in 0..times {
        engine.handle_text_key(view, code, name, false, false, false);
        engine.relayout_for(view, RelayoutCause::Input).expect("relayout");
    }
}

fn caret(engine: &Engine, view: EngineViewId) -> usize {
    engine.edit_value_in(view, engine.focused_node(view).expect("focused").raw()).expect("edit state").1
}

/// How far the text is scrolled, px.
fn scrolled(engine: &mut Engine, view: EngineViewId) -> f32 {
    let shown = engine.text_input_state(view).expect("a focused field").caret.expect("a caret").x;
    LEFT + caret(engine, view) as f32 * LETTER - shown
}

fn expect(wrong: &mut Vec<String>, engine: &mut Engine, view: EngineViewId, what: &str, chrome: f32) {
    let got = scrolled(engine, view);
    if (got - chrome).abs() > 1.0 {
        wrong.push(format!("{what}: scrolled {got:.1}, Chrome {chrome}"));
    }
}

const LEFT_KEY: u32 = 0x25;
const RIGHT_KEY: u32 = 0x27;
const END: u32 = 0x23;
const BACK: u32 = 0x08;

#[test]
fn the_text_follows_the_caret_as_it_moves_and_types() {
    let mut wrong = Vec::new();
    let (mut e, v) = page("0");
    press(&mut e, v, LEFT + 1.0);
    expect(&mut wrong, &mut e, v, "a press at the start", 0.0);
    key(&mut e, v, RIGHT_KEY, "ArrowRight", 19);
    expect(&mut wrong, &mut e, v, "19 right", 0.0);
    key(&mut e, v, RIGHT_KEY, "ArrowRight", 1);
    expect(&mut wrong, &mut e, v, "20 right", 121.0);
    key(&mut e, v, RIGHT_KEY, "ArrowRight", 10);
    expect(&mut wrong, &mut e, v, "30 right", 121.0);
    key(&mut e, v, END, "End", 1);
    expect(&mut wrong, &mut e, v, "End", 480.0);
    key(&mut e, v, LEFT_KEY, "ArrowLeft", 20);
    expect(&mut wrong, &mut e, v, "End, 20 left", 480.0);
    key(&mut e, v, END, "End", 1);
    key(&mut e, v, BACK, "Backspace", 10);
    expect(&mut wrong, &mut e, v, "10 deleted at the end", 360.0);

    let (mut e, v) = page("0");
    press(&mut e, v, LEFT + 1.0);
    key(&mut e, v, RIGHT_KEY, "ArrowRight", 19);
    key(&mut e, v, 0x58, "X", 1);
    expect(&mut wrong, &mut e, v, "typed at 19", 1.0);
    key(&mut e, v, 0x58, "X", 4);
    expect(&mut wrong, &mut e, v, "typed four more", 49.0);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn script_focus_shows_the_caret_and_a_script_selection_moves_nothing() {
    let mut wrong = Vec::new();
    let (mut e, v) = page("f.setSelectionRange(60, 60); f.focus()");
    // The request is settled once the field has been drawn.
    e.relayout(v).expect("relayout");
    expect(&mut wrong, &mut e, v, "focus(), the caret at the end", 480.0);
    e.execute_script(v, "f.setSelectionRange(0, 0)").expect("script");
    e.relayout(v).expect("relayout");
    expect(&mut wrong, &mut e, v, "then the caret to 0 by script", 480.0);

    let (mut e, v) = page("f.onfocus = function () { f.select(); }");
    press(&mut e, v, LEFT + 80.0);
    // The caret of a selection is its start.
    expect(&mut wrong, &mut e, v, "a press, all selected by the focus handler", 0.0);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_press_lands_on_the_letter_that_is_seen() {
    let (mut e, v) = page("0");
    press(&mut e, v, LEFT + 1.0);
    key(&mut e, v, END, "End", 1);
    press(&mut e, v, LEFT + 5.0 * LETTER + 3.0);
    assert_eq!(caret(&e, v), 45, "3 px into the sixth letter shown, scrolled 480 px (Chrome 148: 45)");
    assert!((scrolled(&mut e, v) - 480.0).abs() <= 1.0, "the press scrolled nothing");
}

#[test]
fn a_field_left_shows_its_start_again() {
    let (mut e, v) = page("0");
    press(&mut e, v, LEFT + 1.0);
    key(&mut e, v, END, "End", 1);
    e.execute_script(v, "f.blur()").expect("script");
    e.relayout(v).expect("relayout");
    press(&mut e, v, LEFT + 5.0 * LETTER + 3.0);
    assert_eq!(caret(&e, v), 5, "the sixth letter shown is the sixth of the value");
}

#[test]
fn a_drag_past_the_edge_keeps_its_end_in_view() {
    let (mut e, v) = page("0");
    e.mouse_down_at_point(v, LEFT + 27.0, MIDDLE);
    e.mouse_move_at_point(v, LEFT + 260.0, MIDDLE);
    e.mouse_move_at_point(v, LEFT + 261.0, MIDDLE);
    let end: usize = read(&mut e, v, "f.selectionEnd").parse().expect("a number");
    // The caret the input method hears of is the selection's start.
    let right = end as f32 * LETTER - scrolled(&mut e, v);
    assert_eq!(caret(&e, v), 2, "the drag began after the second letter");
    assert!(right <= 241.0, "the dragged end {end} is {right:.1} px in, of 240");
}

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine.execute_script(view, &format!("String({expr})")).expect("script");
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

/// The dark columns of a 200x100 frame of a field at x 20..120 (1 px of
/// border, 10 of padding: its text shows in 31..109), and the dark rows.
fn ink(script: &str, extra: &str) -> (Vec<usize>, Vec<usize>) {
    let html = format!(
        "<html><body style='margin:0'><input id=f value='MMMMMMMMMMMMMMMMMMMMMMMM' style='position:absolute;left:20px;\
         top:20px;width:100px;height:30px;box-sizing:border-box;padding:0 10px;border:1px solid #fff;border-radius:0;\
         font:20px Courier;color:#000;background:#fff;outline:none;{extra}'></body></html>"
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    engine.load_html(view, &html).expect("load");
    engine.execute_script(view, script).expect("script");
    engine.relayout(view).expect("relayout");
    engine.relayout(view).expect("relayout");
    let commands = engine.views[&view].display_list.as_ref().expect("display list").commands.to_vec();
    let viewhost_id = engine.views[&view].viewhost_id;
    let path = std::env::temp_dir().join(format!("rustkit-field-{}-{:?}.ppm", std::process::id(), std::thread::current().id()));
    engine
        .presenter
        .as_mut()
        .expect("window presenter")
        .capture_commands(viewhost_id, (200, 100), path.to_str().unwrap(), &commands)
        .expect("capture");
    let ppm = std::fs::read(&path).expect("frame");
    let _ = std::fs::remove_file(&path);
    let at = ppm.len() - 200 * 100 * 3;
    let dark = |x: usize, y: usize| ppm[at + (y * 200 + x) * 3] < 200;
    (
        (0..200).filter(|x| (0..100).any(|y| dark(*x, y))).collect(),
        (0..100).filter(|y| (0..200).any(|x| dark(x, *y))).collect(),
    )
}

#[test]
fn long_text_is_cut_inside_the_field() {
    let mut wrong = Vec::new();
    for (what, script, extra) in [
        ("at rest", "0", ""),
        ("focused, the caret at the end", "f.setSelectionRange(24, 24); f.focus()", ""),
        ("a password", "f.type = 'password'", ""),
        ("a placeholder", "f.placeholder = f.value; f.value = ''", ""),
        ("text taller than the field", "0", "height:12px;top:44px;"),
    ] {
        let (columns, rows) = ink(script, extra);
        let (Some(first), Some(last)) = (columns.first(), columns.last()) else {
            wrong.push(format!("{what}: nothing drawn"));
            continue;
        };
        if *first < 31 || *last > 108 {
            wrong.push(format!("{what}: drawn in x {first}..={last}, the text's place is 31..=108"));
        }
        if !extra.is_empty() && (rows[0] < 45 || rows[rows.len() - 1] > 54) {
            wrong.push(format!("{what}: drawn in y {}..={}, inside the border is 45..=54", rows[0], rows[rows.len() - 1]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
