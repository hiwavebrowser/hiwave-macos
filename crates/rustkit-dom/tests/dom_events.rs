//! DOM events: creation, propagation and default prevention.

use rustkit_dom::events::{DomEvent, Event};
use rustkit_dom::FocusEventData;

/// Test DOM event creation.
#[test]
fn test_dom_event_creation() {
    // Click event
    let click = Event::new("click", true, true);
    assert_eq!(click.event_type, "click");
    assert!(click.bubbles);
    assert!(click.cancelable);
    assert!(!click.is_trusted);

    // Trusted event
    let trusted = Event::new_trusted("mousedown", true, true);
    assert!(trusted.is_trusted);

    // Focus event (doesn't bubble)
    let focus = DomEvent::focus("focus", FocusEventData::default());
    assert!(!focus.event().bubbles);

    // Focusin event (bubbles)
    let focusin = DomEvent::focus("focusin", FocusEventData::default());
    assert!(focusin.event().bubbles);
}

/// Test event propagation control.
#[test]
fn test_event_propagation() {
    let event = Event::new("click", true, true);

    // Initially not stopped
    assert!(!event.propagation_stopped());
    assert!(!event.immediate_propagation_stopped());

    // Stop propagation
    event.stop_propagation();
    assert!(event.propagation_stopped());
    assert!(!event.immediate_propagation_stopped());

    // New event for immediate stop
    let event2 = Event::new("click", true, true);
    event2.stop_immediate_propagation();
    assert!(event2.propagation_stopped());
    assert!(event2.immediate_propagation_stopped());
}

/// Test prevent default.
#[test]
fn test_prevent_default() {
    // Cancelable event
    let cancelable = Event::new("click", true, true);
    assert!(!cancelable.default_prevented());
    cancelable.prevent_default();
    assert!(cancelable.default_prevented());

    // Non-cancelable event
    let non_cancelable = Event::new("load", false, false);
    non_cancelable.prevent_default();
    assert!(!non_cancelable.default_prevented());
}
