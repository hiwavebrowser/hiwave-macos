//! Input events: mouse, keyboard and focus.

use rustkit_core::{
    FocusEvent, FocusEventType, InputEvent, KeyCode, KeyEvent, KeyEventType, KeyboardState,
    Modifiers, MouseButton, MouseEvent, MouseEventType, MouseState, Point,
};

/// Test basic input event types.
#[test]
fn test_input_event_types() {
    // Mouse event
    let mouse = MouseEvent::new(MouseEventType::MouseDown, Point::new(100.0, 200.0))
        .with_button(MouseButton::Primary)
        .with_click_count(1);

    assert_eq!(mouse.event_type, MouseEventType::MouseDown);
    assert_eq!(mouse.position.x, 100.0);
    assert_eq!(mouse.position.y, 200.0);
    assert_eq!(mouse.button, MouseButton::Primary);
    assert_eq!(mouse.click_count, 1);

    // Key event
    let key = KeyEvent::new(KeyEventType::KeyDown, KeyCode::KeyA, Modifiers::new());
    assert_eq!(key.event_type, KeyEventType::KeyDown);
    assert_eq!(key.key_code, KeyCode::KeyA);
    assert_eq!(key.key, "a");
    assert_eq!(key.code, "KeyA");

    // Key with shift
    let key_shift = KeyEvent::new(
        KeyEventType::KeyDown,
        KeyCode::KeyA,
        Modifiers::new().with_shift(),
    );
    assert_eq!(key_shift.key, "A");

    // Focus event
    let focus = FocusEvent::new(FocusEventType::Focus);
    assert_eq!(focus.event_type, FocusEventType::Focus);
}

/// Test keyboard state tracking.
#[test]
fn test_keyboard_state() {
    let mut state = KeyboardState::new();

    // Press 'A' - first press is not repeat
    assert!(!state.key_down(KeyCode::KeyA));
    assert!(state.is_pressed(KeyCode::KeyA));

    // Press 'A' again - this is a repeat
    assert!(state.key_down(KeyCode::KeyA));

    // Release 'A'
    state.key_up(KeyCode::KeyA);
    assert!(!state.is_pressed(KeyCode::KeyA));

    // Press Shift - should update modifiers
    state.key_down(KeyCode::ShiftLeft);
    assert!(state.modifiers().shift);

    // Press Ctrl
    state.key_down(KeyCode::ControlLeft);
    assert!(state.modifiers().ctrl);
    assert!(state.modifiers().shift);

    // Release Shift
    state.key_up(KeyCode::ShiftLeft);
    assert!(!state.modifiers().shift);
    assert!(state.modifiers().ctrl);
}

/// Test mouse state tracking.
#[test]
fn test_mouse_state() {
    let mut state = MouseState::new();

    // Update position
    state.set_position(Point::new(100.0, 200.0));
    assert_eq!(state.position.x, 100.0);
    assert_eq!(state.position.y, 200.0);

    // Press primary button
    state.button_down(MouseButton::Primary);
    assert!(state.is_pressed(MouseButton::Primary));
    assert_eq!(state.buttons, 1);

    // Press secondary button
    state.button_down(MouseButton::Secondary);
    assert!(state.is_pressed(MouseButton::Secondary));
    assert_eq!(state.buttons, 3); // 1 + 2

    // Release primary
    state.button_up(MouseButton::Primary);
    assert!(!state.is_pressed(MouseButton::Primary));
    assert!(state.is_pressed(MouseButton::Secondary));
    assert_eq!(state.buttons, 2);
}

/// Test key code conversion.
#[test]
fn test_key_code_conversion() {
    // Letter keys
    assert_eq!(KeyCode::from_vk(0x41), KeyCode::KeyA);
    assert_eq!(KeyCode::from_vk(0x5A), KeyCode::KeyZ);

    // Numbers
    assert_eq!(KeyCode::from_vk(0x30), KeyCode::Digit0);
    assert_eq!(KeyCode::from_vk(0x39), KeyCode::Digit9);

    // Function keys
    assert_eq!(KeyCode::from_vk(0x70), KeyCode::F1);
    assert_eq!(KeyCode::from_vk(0x7B), KeyCode::F12);

    // Special keys
    assert_eq!(KeyCode::from_vk(0x1B), KeyCode::Escape);
    assert_eq!(KeyCode::from_vk(0x0D), KeyCode::Enter);
    assert_eq!(KeyCode::from_vk(0x09), KeyCode::Tab);
    assert_eq!(KeyCode::from_vk(0x08), KeyCode::Backspace);
    assert_eq!(KeyCode::from_vk(0x20), KeyCode::Space);

    // Arrow keys
    assert_eq!(KeyCode::from_vk(0x25), KeyCode::ArrowLeft);
    assert_eq!(KeyCode::from_vk(0x26), KeyCode::ArrowUp);
    assert_eq!(KeyCode::from_vk(0x27), KeyCode::ArrowRight);
    assert_eq!(KeyCode::from_vk(0x28), KeyCode::ArrowDown);

    // Unknown key
    assert_eq!(KeyCode::from_vk(0xFF), KeyCode::Unknown);
}

/// Test mouse button masks.
#[test]
fn test_mouse_button_masks() {
    assert_eq!(MouseButton::Primary.button_mask(), 1);
    assert_eq!(MouseButton::Secondary.button_mask(), 2);
    assert_eq!(MouseButton::Auxiliary.button_mask(), 4);
    assert_eq!(MouseButton::Back.button_mask(), 8);
    assert_eq!(MouseButton::Forward.button_mask(), 16);
}

/// Test modifier key combinations.
#[test]
fn test_modifier_combinations() {
    let mods = Modifiers::new().with_ctrl().with_shift();
    assert!(mods.ctrl);
    assert!(mods.shift);
    assert!(!mods.alt);
    assert!(!mods.meta);
    assert!(mods.any());

    let empty = Modifiers::new();
    assert!(empty.none());
    assert!(!empty.any());
}

/// Test input event wrapper.
#[test]
fn test_input_event_wrapper() {
    let mouse = MouseEvent::new(MouseEventType::MouseMove, Point::new(10.0, 20.0));
    let input = InputEvent::Mouse(mouse);
    assert!(matches!(input, InputEvent::Mouse(_)));

    let key = KeyEvent::new(KeyEventType::KeyDown, KeyCode::Enter, Modifiers::new());
    let input = InputEvent::Key(key);
    assert!(matches!(input, InputEvent::Key(_)));

    let focus = FocusEvent::new(FocusEventType::Focus);
    let input = InputEvent::Focus(focus);
    assert!(matches!(input, InputEvent::Focus(_)));
}
