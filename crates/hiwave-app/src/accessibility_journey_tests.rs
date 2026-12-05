//! CH3.A8: the Settings journey through the accessibility tree, on the
//! pages the app ships (`ui/settings.html`, `ui/chrome.html`), each on a
//! headless content-thread view loaded as the app loads it (app-owned, with
//! the bridge). The tree and the actions take the same path the window's
//! AX glue does: `PageCmd::SetAccessibility`, `PageEvent::Accessibility`
//! harvested by the view, `PageInput::Accessibility` for a press.
//!
//! What this does not cover: the NSAccessibility objects themselves and
//! their screen frames (the real-window check b11 does).

use crate::webview_rustkit::RustKitView;
use rustkit_viewhost::{AxAction, AxChecked, AxNode, AxRole as Role, AxSnapshot, Bounds};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(30);

/// `html` loaded into an app-owned view as the panel or chrome is, with
/// its tree coming.
fn app_page(html: &str, bounds: Bounds) -> RustKitView {
    let view = RustKitView::headless_content(bounds);
    crate::load_app_document(&view, html).expect("load");
    let deadline = Instant::now() + WAIT;
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    view.set_accessibility(true);
    view
}

fn settings_page() -> RustKitView {
    app_page(
        &crate::html_with_bridge(crate::SETTINGS_HTML, ""),
        Bounds::new(0, 0, 720, 680),
    )
}

/// The chrome as the app loads it, with no client listening yet.
fn chrome_unasked() -> RustKitView {
    let view = RustKitView::headless_content(Bounds::new(0, 0, 1200, 800));
    crate::load_app_document(&view, &crate::chrome_html_with_bridge()).expect("load");
    let deadline = Instant::now() + WAIT;
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    view
}

/// The chrome with its sidebar open (the app opens it at startup when
/// `sidebar_default_open` is on, the default).
fn chrome() -> RustKitView {
    let view = app_page(
        &crate::chrome_html_with_bridge(),
        Bounds::new(0, 0, 1200, 800),
    );
    view.read_for_test("document.getElementById('sidebar').classList.remove('collapsed'); 'ok'");
    view
}

/// The view's newest tree once `ready` takes it.
fn tree_when(
    view: &RustKitView,
    what: &str,
    ready: impl Fn(&AxSnapshot) -> bool,
) -> Arc<AxSnapshot> {
    let deadline = Instant::now() + WAIT;
    loop {
        view.process_events();
        if let Some(tree) = view.accessibility_tree() {
            if ready(&tree) {
                return tree;
            }
        }
        assert!(
            Instant::now() < deadline,
            "no tree with {what}: {:#?}",
            view.accessibility_tree()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn text<'a>(tree: &'a AxSnapshot, value: &str) -> Option<&'a AxNode> {
    tree.find(|n| n.role == Role::StaticText && n.value.as_deref() == Some(value))
}

fn named<'a>(tree: &'a AxSnapshot, role: Role, name: &str) -> Option<&'a AxNode> {
    tree.find(|n| n.role == role && n.name == name)
}

/// What b11 looks for: a checkbox right of the label, centres within 30 px.
fn checkbox_on_row_of<'a>(tree: &'a AxSnapshot, label: &AxNode) -> Vec<&'a AxNode> {
    let mid = label.rect.y + label.rect.height / 2.0;
    tree.find_all(|n| {
        n.role == Role::Checkbox
            && n.rect.x > label.rect.x
            && (n.rect.y + n.rect.height / 2.0 - mid).abs() < 30.0
    })
}

fn sidebar_toggle(tree: &AxSnapshot) -> Option<(u64, Option<AxChecked>)> {
    let label = text(tree, "Sidebar Open on Startup")?;
    let row = checkbox_on_row_of(tree, label);
    (row.len() == 1).then(|| (row[0].id, row[0].checked))
}

/// IPC bodies the page posts until one holds `needle`.
fn ipc_with(view: &RustKitView, needle: &str) -> String {
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    loop {
        view.process_events();
        for message in view.take_ipc_messages() {
            if message.contains(needle) {
                return message;
            }
            seen.push(message);
        }
        assert!(
            Instant::now() < deadline,
            "no message with {needle}; got {seen:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_settings_page_shows_the_sidebar_toggle_on_its_labels_row_and_a_press_flips_it() {
    let view = settings_page();
    let tree = tree_when(&view, "the sidebar toggle", |t| sidebar_toggle(t).is_some());
    let label = text(&tree, "Sidebar Open on Startup").unwrap();
    let (toggle, checked) = sidebar_toggle(&tree).unwrap();
    assert_eq!(checked, Some(AxChecked::True), "the page's default");
    let node = tree.get(toggle).unwrap();
    assert!(
        node.rect.width >= 20.0 && node.rect.height >= 10.0,
        "the toggle's box: {:?}",
        node.rect
    );
    assert!(
        node.rect.x > label.rect.x + label.rect.width,
        "right of the label: {:?} {:?}",
        node.rect,
        label.rect
    );
    assert!(node.focusable && node.is_pressable());

    view.accessibility_action(AxAction::Press(toggle));
    tree_when(&view, "the toggle off", |t| {
        t.get(toggle).and_then(|n| n.checked) == Some(AxChecked::False)
    });
    view.accessibility_action(AxAction::Press(toggle));
    tree_when(&view, "the toggle on again", |t| {
        t.get(toggle).and_then(|n| n.checked) == Some(AxChecked::True)
    });
}

#[test]
fn a_press_on_save_settings_posts_the_flipped_setting_and_the_reply_shows_settings_saved() {
    let view = settings_page();
    let tree = tree_when(&view, "the toggle and Save Settings", |t| {
        sidebar_toggle(t).is_some() && named(t, Role::Button, "Save Settings").is_some()
    });
    let (toggle, _) = sidebar_toggle(&tree).unwrap();
    let save = named(&tree, Role::Button, "Save Settings").unwrap().id;
    assert!(
        text(&tree, "Settings saved!").is_none(),
        "nothing saved yet"
    );

    view.accessibility_action(AxAction::Press(toggle));
    tree_when(&view, "the toggle off", |t| {
        t.get(toggle).and_then(|n| n.checked) == Some(AxChecked::False)
    });
    view.take_ipc_messages();
    view.accessibility_action(AxAction::Press(save));
    let body = ipc_with(&view, r#""cmd":"save_settings""#);
    let message: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(
        message["settings"]["sidebar_default_open"], false,
        "the flipped toggle is in the save"
    );

    // The window's answer to a written file (`save_settings_reply`).
    view.read_for_test("window.postMessage({type: 'settings_saved', ok: true}, '*'); 'ok'");
    tree_when(&view, "'Settings saved!'", |t| {
        text(t, "Settings saved!").is_some()
    });
}

#[test]
fn the_chromes_settings_item_is_a_button_named_settings_and_a_press_opens_settings() {
    let view = chrome();
    let tree = tree_when(&view, "a Settings button", |t| {
        named(t, Role::Button, "Settings").is_some()
    });
    let settings = named(&tree, Role::Button, "Settings").unwrap();
    assert!(!settings.rect.is_empty(), "{:?}", settings.rect);
    assert!(
        settings.children.is_empty(),
        "a button's content is its name, not children"
    );
    assert!(named(&tree, Role::Button, "Analytics Report").is_some());
    view.take_ipc_messages();
    view.accessibility_action(AxAction::Press(settings.id));
    ipc_with(&view, r#""cmd":"open_settings""#);
}

#[test]
fn after_cmd_l_the_focused_node_is_the_address_bars_text_field() {
    let view = chrome();
    let tree = tree_when(&view, "the address bar", |t| {
        t.find(|n| n.role == Role::TextBox).is_some()
    });
    let field = tree
        .find(|n| n.role == Role::TextBox && n.focusable && !n.rect.is_empty())
        .expect("the address bar is a focusable text field")
        .id;
    assert_ne!(tree.focused, Some(field), "nothing focused it yet");
    // What the window does for Cmd+L (the Focus Address Bar menu item).
    view.read_for_test(crate::FOCUS_ADDRESS_BAR_JS);
    let tree = tree_when(&view, "the address bar focused", |t| t.focused.is_some());
    let focused = tree.get(tree.focused.unwrap()).unwrap();
    assert_eq!(
        (focused.id, focused.role),
        (field, Role::TextBox),
        "{focused:#?}"
    );
}

/// Real-window a8 on 0e039c5ab: after Cmd+L, the chrome's first
/// question came before any tree of its own and was answered by the empty
/// view. The question builds the tree there and then: the address bar's
/// text field, focused.
#[test]
fn a_first_question_after_cmd_l_is_answered_from_a_tree_built_then() {
    let view = chrome_unasked();
    view.read_for_test(crate::FOCUS_ADDRESS_BAR_JS);
    view.process_events();
    let tree = view
        .accessibility_tree_now(Duration::from_secs(5))
        .expect("a tree built for the question");
    let focused = tree
        .focused
        .and_then(|id| tree.get(id))
        .expect("a focused node");
    assert_eq!(focused.role, Role::TextBox, "{focused:#?}");
    assert!(
        focused.focusable && !focused.rect.is_empty(),
        "{focused:#?}"
    );
}

/// R1 (ff74142c1): the window asks the page only when its tree is not of
/// the page's current generation. With nothing changed the generation
/// holds and the page answers from the tree it built; the Cmd+L focus
/// moves it, and the tree built then carries it.
#[test]
fn the_pages_generation_holds_while_nothing_changes_and_moves_with_the_focus() {
    let view = chrome_unasked();
    let first = view
        .accessibility_tree_now(Duration::from_secs(5))
        .expect("a tree");
    let generation = view.accessibility_generation().unwrap();
    assert_eq!(first.generation, generation);
    let again = view
        .accessibility_tree_now(Duration::from_secs(5))
        .expect("a tree");
    assert_eq!(view.accessibility_generation(), Some(generation));
    assert!(
        Arc::ptr_eq(&first, &again),
        "nothing changed: the same tree"
    );

    view.read_for_test(crate::FOCUS_ADDRESS_BAR_JS);
    let deadline = Instant::now() + WAIT;
    while view.accessibility_generation() == Some(generation) {
        assert!(
            Instant::now() < deadline,
            "the focus did not move the generation"
        );
        view.process_events();
        std::thread::sleep(Duration::from_millis(5));
    }
    let moved = view
        .accessibility_tree_now(Duration::from_secs(5))
        .expect("a tree");
    assert!(moved.generation > generation);
    let focused = moved.focused.and_then(|id| moved.get(id)).expect("focused");
    assert_eq!(focused.role, Role::TextBox);
}

#[test]
fn tab_and_shift_tab_reach_settings_and_enter_and_space_open_it() {
    let view = chrome();
    let tree = tree_when(&view, "a Settings button", |t| {
        named(t, Role::Button, "Settings").is_some()
    });
    let settings = named(&tree, Role::Button, "Settings").unwrap().id;
    let report = named(&tree, Role::Button, "Analytics Report").unwrap().id;
    let tab = |shift: bool| {
        view.handle_text_key(0x09, "", false, shift, false);
    };
    let focused = |view: &RustKitView| {
        view.process_events();
        view.accessibility_tree().and_then(|t| t.focused)
    };
    // Tab through the chrome's controls until the focus is on Settings; the
    // tree follows the focus at each step.
    let mut steps = 0;
    while focused(&view) != Some(settings) {
        assert!(
            steps < 80,
            "80 Tabs did not reach Settings (focus on {:?})",
            focused(&view)
        );
        let before = focused(&view);
        tab(false);
        let deadline = Instant::now() + WAIT;
        while focused(&view) == before {
            assert!(
                Instant::now() < deadline,
                "a Tab did not move the focus from {before:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        steps += 1;
    }
    tab(true);
    tree_when(&view, "Shift-Tab back to Analytics Report", |t| {
        t.focused == Some(report)
    });
    tab(false);
    tree_when(&view, "Tab forward to Settings", |t| {
        t.focused == Some(settings)
    });

    view.take_ipc_messages();
    view.handle_text_key(0x0D, "", false, false, false);
    ipc_with(&view, r#""cmd":"open_settings""#);
    view.handle_text_key(0x20, " ", false, false, false);
    ipc_with(&view, r#""cmd":"open_settings""#);
    tree_when(&view, "the focus still on Settings", |t| {
        t.focused == Some(settings)
    });
}
