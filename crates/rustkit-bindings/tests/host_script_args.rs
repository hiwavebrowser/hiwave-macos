//! IDLE-GROWTH follow-up: the engine's own scripts carry the values that change from call to call
//! (node ids, coordinates, times, ids, URLs, payloads) in `__a`, not in their text, so each is
//! compiled once per realm. A body with a value written into it was compiled again for every
//! value: the mouse moving, each media frame's status, each network response. Each compile leaves
//! malloc the collector does not count. Warmed up, a second round of calls with new values
//! compiles nothing.

use rustkit_bindings::{
    DomBindings, KeyboardEventBindingData, LifecycleTarget, MouseEventBindingData, NetDelivery,
};
use rustkit_dom::Document;
use rustkit_js::JsRuntime;
use std::rc::Rc;

fn mouse(i: usize) -> MouseEventBindingData {
    let f = i as f64 + 0.5;
    MouseEventBindingData {
        client_x: f,
        client_y: f + 1.0,
        screen_x: f + 2.0,
        screen_y: f + 3.0,
        offset_x: f,
        offset_y: f,
        button: 0,
        buttons: (i % 2) as u16,
        ctrl_key: i % 3 == 0,
        alt_key: false,
        shift_key: i % 2 == 0,
        meta_key: false,
        movement_x: f,
        movement_y: -f,
        related_target: if i % 2 == 0 { None } else { Some(i) },
        detail: if i % 2 == 0 { None } else { Some(i as u32) },
    }
}

/// One call of every engine entry point whose script took a value, with values from `i`.
fn round(b: &DomBindings, i: usize) {
    let node = 1000 + i;
    let _ = b.frame_size(node);
    let _ = b.frame_loaded(node, i % 2 == 0);
    let _ = b.frame_holds_window(node);
    let _ = b.fire_media_event(node, Some("play"), Some("{}"));
    let _ = b.set_media_time(node, i as f64 * 0.04);
    let _ = b.mse_detach(i as u32);
    let _ = b.mse_status(i as u32, i as f64 * 0.04, true);
    let _ = b.mse_decode_error(i as u32);
    let _ = b.build_media_controls(node);
    b.notify_element_scrolled(node);
    let _ = b.fire_script_event(node, if i % 2 == 0 { "load" } else { "error" });
    let _ = b.fire_image_error(node);
    let _ = b.fire_image_load(node, i as u32, i as u32 + 1, "");
    let _ = b.fire_image_gave_up(node);
    let _ = b.fire_mouse_event(node, "mousemove", &mouse(i));
    let _ = b.fire_drag_event(node, "dragover", &mouse(i), "copy");
    let key = KeyboardEventBindingData {
        key: "a".into(),
        code: "KeyA".into(),
        repeat: i % 2 == 0,
        ctrl_key: false,
        alt_key: false,
        shift_key: false,
        meta_key: false,
        location: 0,
    };
    let _ = b.fire_key_event(Some(node), "keydown", &key);
    let _ = b.fire_wheel_event(node, &mouse(i), i as f64, -(i as f64), i % 2 == 0);
    let _ = b.wheel_blocks(node);
    let _ = b.set_focus(Some(node));
    let _ = b.edit_key(node, "insertText", "x");
    let _ = b.fire_input_event(node, Some("x"));
    let _ = b.pick_option(node, i);
    let _ = b.implicit_submit(node);
    let _ = b.fire_lifecycle_event(
        LifecycleTarget::Document,
        if i % 2 == 0 {
            "DOMContentLoaded"
        } else {
            "visibilitychange"
        },
    );
    let _ = b.run_timers(i as u64, 16);
    let _ = b.run_timers_for_frame(i as u64, 16, 8);
    let _ = b.run_timers_for_virtual_frame(i as u64, 16, 8);
    let _ = b.advance_timers_for(
        i as u64,
        16,
        Some(std::time::Duration::from_millis(1 + i as u64)),
    );
    let _ = b.turn_frame_at(i as u64);
    let _ = b.fire_transition_event(node, None, "transitionend", "opacity", i as f32 * 0.1);
    let _ = b.fire_animation_event(
        node,
        Some("::before"),
        "animationend",
        "spin",
        i as f32 * 0.1,
    );
    let _ = b.deliver_net_response(i as u64, NetDelivery::Error(format!("reason {i}")));
    let _ = b.fail_pending_net_requests(&format!("reason {i}"));
    let _ = b.shelve_net_request(i as u64);
    let _ =
        b.set_location(&url::Url::parse(&format!("https://example.test/p{i}?q={i}#h{i}")).unwrap());
}

#[test]
fn the_engines_scripts_compile_once_whatever_values_they_carry() {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(
        Document::parse_html("<!DOCTYPE html><html><body></body></html>").unwrap(),
    ))
    .unwrap();
    for i in 0..3 {
        round(&b, i);
    }
    let warm = b.host_script_compiles();
    for i in 3..23 {
        round(&b, i);
    }
    assert_eq!(
        b.host_script_compiles() - warm,
        0,
        "20 rounds with new values compiled the engine's scripts again"
    );
}
