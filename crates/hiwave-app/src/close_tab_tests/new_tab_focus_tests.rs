//! NEWTAB-URL-NO-LOAD: a new tab's address bar has the keyboard.
//!
//! In Chrome 148, Cmd+T (and the + button) opens a tab on the New Tab page
//! with the omnibox focused, so a URL typed straight away goes into the
//! omnibox and Return loads it. HiWave's new tab left the keyboard where
//! it was: after a click on the page, the typed URL went to the start page
//! in the content view and nothing loaded. The first tab's bar only worked
//! because a click on the chrome gives it the keyboard.
//!
//! These run the app's new-tab handler (`open_new_tab_page`, the
//! `UserEvent::NewTab` arm) on chrome.html with the page holding the
//! keyboard, then type through the engine's key path and read what the
//! chrome posted.

use super::App;
use crate::internal_nav_tests::RecordingContent;
use crate::ipc::IpcMessage;
use crate::ChromeUi;

fn bar_focused(app: &App) -> bool {
    app.chrome.read("document.activeElement === document.getElementById('urlInput')") == "true"
}

fn type_keys(app: &App, text: &str) {
    for ch in text.chars() {
        let s = ch.to_string();
        app.chrome.engine.borrow_mut().handle_text_key(app.chrome.view, 0, &s, false, false, false);
    }
}

/// Return as the page protocol delivers it (`PageInput::TextKey`): Enter's
/// keydown is `submit_focused_form`'s, then the key itself.
fn press_return(app: &App) {
    let mut engine = app.chrome.engine.borrow_mut();
    if engine.submit_focused_form(app.chrome.view).is_none() {
        engine.handle_text_key(app.chrome.view, 0x0D, "", false, false, false);
    }
}

/// The URLs of the `navigate` messages the chrome posted since the last read.
fn posted_navigations(app: &App) -> Vec<String> {
    let json = app.chrome.read("JSON.stringify(window.__posted.splice(0))");
    let json = json.replace("\\\"", "\"").replace("\\\\", "\\");
    let posted: Vec<String> = serde_json::from_str(&json).expect("posted messages");
    posted
        .iter()
        .filter_map(|m| serde_json::from_str::<serde_json::Value>(m).ok())
        .filter(|v| v.get("cmd").and_then(|c| c.as_str()) == Some("navigate"))
        .filter_map(|v| v.get("url").and_then(|u| u.as_str()).map(str::to_string))
        .collect()
}

/// A tab on a page that has the keyboard (the person clicked into it):
/// the chrome's bar is not focused and the chrome was never given the keyboard.
fn app_with_the_page_focused() -> App {
    let app = App::with_tabs(1);
    app.chrome.eval("document.getElementById('urlInput').blur();").expect("blur");
    assert!(!bar_focused(&app));
    app.chrome.keyboard_taken.set(0);
    posted_navigations(&app);
    app
}

/// Cmd+T as the app runs it: the chrome's `create_tab`, then the
/// `UserEvent::NewTab` arm.
fn new_tab(app: &App) -> RecordingContent {
    app.handle(IpcMessage::CreateTab { url: None });
    let content = RecordingContent::default();
    crate::open_new_tab_page(&app.state, &content, &app.chrome);
    app.end_turn();
    content
}

/// The new tab shows the start page, and its address bar is focused and
/// holds the window's keyboard (Chrome: the omnibox is focused).
#[test]
fn a_new_tab_gives_its_address_bar_the_keyboard() {
    let app = app_with_the_page_focused();
    let content = new_tab(&app);
    assert_eq!(content.loads.borrow().as_slice(), ["html about"], "the start page loaded");
    assert!(bar_focused(&app), "the new tab's address bar is focused");
    assert!(app.chrome.keyboard_taken.get() >= 1, "the chrome was given the window's keyboard");
}

/// The row's case: Cmd+T, type a URL with no click, Return: the chrome
/// posts `navigate` with the typed URL. The keys go straight to the chrome's
/// engine, so this proves the focus half; the keyboard half (the window's
/// first responder, `take_keyboard`) is the counter in the test above and
/// the real-window check `n1_cmd_t_typed_url`.
#[test]
fn a_url_typed_after_a_new_tab_is_navigated() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    type_keys(&app, "example.com");
    press_return(&app);
    assert_eq!(posted_navigations(&app), ["example.com"], "Return posted the typed URL");
}

/// #1790 R1 (1): the command palette's New Tab (`execute_command` `new_tab`,
/// from the chrome's or the shelf's palette) opens a tab as Cmd+T does: the
/// app syncs the strip and runs the `UserEvent::NewTab` arm, so the new
/// tab's address bar has the keyboard.
#[test]
fn the_palettes_new_tab_gives_its_address_bar_the_keyboard() {
    let app = app_with_the_page_focused();
    let response = crate::ipc::commands::handle_message(&app.state, IpcMessage::ExecuteCommand { id: "new_tab".to_string() });
    let crate::ipc::IpcResponse::Success { data } = response else { panic!("{response:?}") };
    let events = crate::command_action_events(data.get("result").expect("a result"));
    let names: Vec<String> = events.iter().map(|e| format!("{e:?}")).collect();
    assert_eq!(names, ["SyncTabs", "SyncWorkspaces", "NewTab"], "the palette's events");
    crate::sync_tabs_to_chrome(&app.state, &app.chrome);
    let content = RecordingContent::default();
    crate::open_new_tab_page(&app.state, &content, &app.chrome);
    app.end_turn();
    assert_eq!(content.loads.borrow().as_slice(), ["html about"], "the start page loaded");
    assert!(bar_focused(&app), "the new tab's address bar is focused");
    assert!(app.chrome.keyboard_taken.get() >= 1, "the chrome was given the window's keyboard");
}
