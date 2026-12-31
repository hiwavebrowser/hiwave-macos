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
use crate::address_bar::{click_takes_keyboard, keyboard_after_step, on_focus_page, HistoryStep};
use crate::internal_nav_tests::RecordingContent;
use crate::ipc::{self, IpcMessage};
use crate::tab_shortcuts::{select_tab, TabShortcut};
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

fn bar_text(app: &App) -> String {
    app.chrome.read("document.getElementById('urlInput').value")
}

/// The chrome's `close_tab`/`activate_tab` since the last read, answered
/// as `handle_chrome_ipc` answers them: the IPC handler, then the
/// `UserEvent::ShowSelectedTab` arm for the tab it selected.
fn answer_selection(app: &App) -> RecordingContent {
    let content = RecordingContent::default();
    for msg in app.chrome.take_posted() {
        let response = ipc::commands::handle_message(&app.state, msg);
        crate::sync_tabs_to_chrome(&app.state, &app.chrome);
        if let ipc::IpcResponse::Success { data } = response {
            if let Some(id) = data["next_tab"].as_u64() {
                crate::show_selected_tab(&app.state, &content, &app.chrome, id);
            }
        }
    }
    app.end_turn();
    content
}

/// #1790 R1 (2): page A has the keyboard; Cmd+T, type `exa`, Cmd+W. As in
/// Chrome, page A is shown with the keyboard, and the bar shows A's URL,
/// not the typed text, and lets go of the focus.
#[test]
fn closing_a_new_tab_gives_the_keyboard_back_to_the_page() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    type_keys(&app, "exa");
    crate::close_active_tab(&app.chrome);
    let content = answer_selection(&app);
    assert_eq!(content.loads.borrow().as_slice(), ["url http://127.0.0.1/p0"], "page A is shown");
    assert!(!bar_focused(&app), "the address bar let go of the focus");
    assert_eq!(bar_text(&app), "http://127.0.0.1/p0", "the bar shows page A's URL");
    assert!(content.keyboard_taken.get() >= 1, "the page was given the window's keyboard");
}

/// The command palette's Close Tab shows the tab that is selected next, as Cmd+W does.
#[test]
fn the_palettes_close_tab_shows_the_next_tab() {
    let app = App::with_tabs(2);
    let response = ipc::commands::handle_message(&app.state, IpcMessage::ExecuteCommand { id: "close_tab".to_string() });
    let ipc::IpcResponse::Success { data } = response else { panic!("{response:?}") };
    let content = RecordingContent::default();
    for event in crate::command_action_events(data.get("result").expect("a result")) {
        if let crate::UserEvent::ShowSelectedTab(id) = event {
            crate::show_selected_tab(&app.state, &content, &app.chrome, id);
        }
    }
    assert_eq!(content.loads.borrow().as_slice(), ["url http://127.0.0.1/p0"], "the next tab's page");
}

/// The same with a switch (Cmd+1) instead of a close.
#[test]
fn switching_away_from_a_new_tab_gives_the_keyboard_back_to_the_page() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    type_keys(&app, "exa");
    select_tab(&app.state, &app.chrome, TabShortcut::Nth(1));
    let content = answer_selection(&app);
    assert_eq!(content.loads.borrow().as_slice(), ["url http://127.0.0.1/p0"], "page A is shown");
    assert!(!bar_focused(&app), "the address bar let go of the focus");
    assert_eq!(bar_text(&app), "http://127.0.0.1/p0", "the bar shows page A's URL");
    assert!(content.keyboard_taken.get() >= 1, "the page was given the window's keyboard");
}

/// Switching to a tab that is on the new tab page gives its bar the
/// keyboard, as a new tab does.
#[test]
fn switching_to_a_new_tab_page_gives_its_bar_the_keyboard() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    select_tab(&app.state, &app.chrome, TabShortcut::Nth(1));
    answer_selection(&app);
    app.chrome.keyboard_taken.set(0);
    select_tab(&app.state, &app.chrome, TabShortcut::Last);
    let content = answer_selection(&app);
    assert_eq!(content.loads.borrow().as_slice(), ["html about"], "the start page is shown");
    assert!(bar_focused(&app), "the new tab page's bar is focused");
    assert!(app.chrome.keyboard_taken.get() >= 1, "the chrome was given the window's keyboard");
    assert_eq!(content.keyboard_taken.get(), 0, "the page was not");
}

/// [`answer_selection`] where every selected tab is shown from its own
/// live view (MULTI-VIEW-TABS, flag on): nothing loads.
fn answer_selection_live(app: &App) -> RecordingContent {
    let content = RecordingContent::default();
    for msg in app.chrome.take_posted() {
        let response = ipc::commands::handle_message(&app.state, msg);
        crate::sync_tabs_to_chrome(&app.state, &app.chrome);
        if let ipc::IpcResponse::Success { data } = response {
            if let Some(id) = data["next_tab"].as_u64() {
                crate::show_selected_tab_view(&app.state, &content, &app.chrome, id, |_| true);
            }
        }
    }
    app.end_turn();
    content
}

/// MULTI-VIEW-TABS (R2 note 4 on #1842): with a view per tab, switching
/// (Cmd+1 or Ctrl+Tab) to a tab whose page is live loads nothing, and its
/// page gets the keyboard as a loaded one does; otherwise keys go nowhere
/// until a click.
#[test]
fn switching_to_a_live_tab_gives_its_page_the_keyboard() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    type_keys(&app, "exa");
    select_tab(&app.state, &app.chrome, TabShortcut::Nth(1));
    let content = answer_selection_live(&app);
    assert!(content.loads.borrow().is_empty(), "the live page is shown, not loaded");
    assert!(!bar_focused(&app), "the address bar let go of the focus");
    assert!(content.keyboard_taken.get() >= 1, "the page was given the window's keyboard");
}

/// A navigation as the event loop handles it (`UserEvent::Navigate`).
fn navigate(app: &App, url: &str, initiator: crate::NavInitiator) -> RecordingContent {
    let content = RecordingContent::default();
    let shown = crate::UnifiedContentWebView::RustKit(std::sync::Arc::new(crate::webview_rustkit::RustKitView::headless_content(
        rustkit_viewhost::Bounds::new(0, 0, 800, 600),
    )));
    let views = std::cell::RefCell::new(crate::tab_views::TabViews::new(false, None, std::sync::Arc::new(shown)));
    crate::on_navigate_event(&views, url.to_string(), initiator, &app.state, &content, &app.chrome);
    app.end_turn();
    content
}

/// Return in the address bar gives the page the keyboard, as in Chrome, so what is typed next reaches the field the
/// page marked `autofocus`. The bar lets go of the focus and shows where the tab is going.
#[test]
fn return_in_the_address_bar_gives_the_page_the_keyboard() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    type_keys(&app, "example.com");
    press_return(&app);
    let url = posted_navigations(&app).pop().expect("a navigation");
    let content = navigate(&app, &url, crate::NavInitiator::Browser);
    assert_eq!(content.loads.borrow().as_slice(), ["url https://example.com"]);
    assert_eq!(content.keyboard_taken.get(), 1, "the page was given the window's keyboard");
    assert!(!bar_focused(&app), "the address bar let go of the focus");
    assert_eq!(bar_text(&app), "https://example.com");
}

/// A page that goes somewhere by itself leaves the keyboard with the person typing in the address bar.
#[test]
fn a_pages_own_navigation_leaves_the_address_bar_alone() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    type_keys(&app, "exa");
    let content = navigate(&app, "https://example.org/next", crate::NavInitiator::Page);
    assert_eq!(content.loads.borrow().as_slice(), ["url https://example.org/next"]);
    assert_eq!(content.keyboard_taken.get(), 0, "the page was not given the keyboard");
    assert!(bar_focused(&app));
    assert_eq!(bar_text(&app), "exa", "what was typed stays");
}

/// The start page's address bar keeps the keyboard.
#[test]
fn going_to_the_start_page_leaves_the_keyboard_with_the_bar() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    let content = navigate(&app, crate::NEW_TAB_URL, crate::NavInitiator::Browser);
    assert_eq!(content.keyboard_taken.get(), 0);
    assert!(bar_focused(&app));
}

/// What the `focus_page` messages say that the chrome posted since the last read.
fn posted_focus_page(app: &App) -> Vec<u64> {
    let js = "window.__posted.splice(0).map(function (m) { return JSON.parse(m); })\
        .filter(function (m) { return m.cmd === 'focus_page'; }).map(function (m) { return m.moves; }).join()";
    app.chrome.read(js).split(',').filter(|n| !n.is_empty()).map(|n| n.parse().expect("a number")).collect()
}

/// A Back, Forward or Reload of the person's own that started, as the event loop ends it (`on_step_event`): how often
/// the page got the keyboard, the chrome's `focus_page` answered as the event loop answers it.
fn after_step(app: &App, step: HistoryStep) -> usize {
    let content = RecordingContent::default();
    posted_focus_page(app);
    keyboard_after_step(&app.state, &content, &app.chrome, step);
    app.end_turn();
    for moves in posted_focus_page(app) {
        on_focus_page(&content, moves);
    }
    content.keyboard_taken.get()
}

fn focus_bar_and_type(app: &App, text: &str) {
    app.chrome.eval(crate::FOCUS_ADDRESS_BAR_JS).expect("Cmd+L");
    type_keys(app, text);
    assert!(bar_focused(app));
}

/// Chrome 148, a real window (docs/diagnostics/2026-12-24/keyboard_after_load_cft148.json): the page hears the next key.
#[test]
fn a_step_gives_the_page_the_keyboard() {
    for step in [HistoryStep::Back, HistoryStep::Forward, HistoryStep::Reload] {
        let app = app_with_the_page_focused();
        assert_eq!(after_step(&app, step), 1, "{step:?}");
    }
}

/// With half an address typed: Reload takes the keyboard from the bar, Back and Forward leave it there. What was typed
/// is gone either way, and the next key replaces the URL the bar shows.
#[test]
fn a_step_with_half_an_address_typed() {
    for (step, to_page) in [(HistoryStep::Reload, 1), (HistoryStep::Back, 0), (HistoryStep::Forward, 0)] {
        let app = app_with_the_page_focused();
        focus_bar_and_type(&app, "zz");
        assert_eq!(after_step(&app, step), to_page, "{step:?}");
        assert_eq!(bar_focused(&app), to_page == 0, "{step:?}");
        assert_eq!(bar_text(&app), "http://127.0.0.1/p0", "{step:?}");
        if to_page == 0 {
            // The page arrives with its URL after the step.
            crate::chrome_url(&app.chrome, "http://127.0.0.1/before");
            app.end_turn();
            type_keys(&app, "b");
            assert_eq!(bar_text(&app), "b", "{step:?}");
        }
    }
}

#[test]
fn a_step_closes_the_find_bar() {
    for step in [HistoryStep::Back, HistoryStep::Forward, HistoryStep::Reload] {
        let app = app_with_the_page_focused();
        app.chrome.eval("openFindModal();").expect("Cmd+F");
        app.end_turn();
        type_keys(&app, "w");
        assert_eq!(app.chrome.read("findModalOpen + findInput.value"), "truew");
        assert_eq!(after_step(&app, step), 1, "{step:?}");
        assert_eq!(app.chrome.read("findModalOpen + findInput.value"), "false", "{step:?}");
    }
}

/// The start page's address bar keeps the keyboard.
#[test]
fn reloading_the_start_page_leaves_the_keyboard_with_the_bar() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    assert_eq!(after_step(&app, HistoryStep::Reload), 0);
    assert!(bar_focused(&app));
}

fn press_button(app: &App, button: &str) {
    let at = |side: &str, size: &str| -> f32 {
        let js = format!("(function (r) {{ return r.{side} + r.{size} / 2; }})(document.getElementById('{button}').getBoundingClientRect())");
        app.chrome.read(&js).parse().expect("a number")
    };
    let (x, y) = (at("left", "width"), at("top", "height"));
    assert!(!app.chrome.engine.borrow_mut().mouse_down_at_point(app.chrome.view, x, y), "{button}: the press is taken");
}

/// A click on the page as the event loop ends it (`dispatch_view_input`).
fn click_page(app: &App) {
    let content = RecordingContent::default();
    click_takes_keyboard(&content, false, &app.chrome);
    app.end_turn();
    assert_eq!(content.keyboard_taken.get(), 1);
}

/// The address bar has the keyboard, by Cmd+L or in a new tab, then the person clicks the page and presses the button:
/// the page hears the next key (#2334 R1).
#[test]
fn a_click_on_the_page_ends_the_address_bars_turn() {
    for (step, button) in [(HistoryStep::Back, "backBtn"), (HistoryStep::Forward, "forwardBtn")] {
        for by_new_tab in [false, true] {
            let app = app_with_the_page_focused();
            if by_new_tab {
                new_tab(&app);
            } else {
                focus_bar_and_type(&app, "zz");
            }
            click_page(&app);
            assert!(!bar_focused(&app), "{step:?}, new tab: {by_new_tab}");
            press_button(&app, button);
            assert_eq!(after_step(&app, step), 1, "{step:?}, new tab: {by_new_tab}");
        }
    }
}

/// A click on the chrome leaves the focus to the chrome's own page.
#[test]
fn a_click_on_the_chrome_leaves_the_address_bar_its_focus() {
    let app = app_with_the_page_focused();
    focus_bar_and_type(&app, "zz");
    click_takes_keyboard(&RecordingContent::default(), true, &app.chrome);
    assert!(bar_focused(&app));
}

#[test]
fn reloading_the_start_page_after_a_click_on_it_gives_it_the_keyboard() {
    let app = app_with_the_page_focused();
    new_tab(&app);
    click_page(&app);
    press_button(&app, "refreshBtn");
    assert_eq!(after_step(&app, HistoryStep::Reload), 1);
}

/// A press on Back, Forward or Reload takes the focus from nothing: the address bar still has it when the step asks.
#[test]
fn a_press_on_the_step_buttons_moves_no_focus() {
    for button in ["backBtn", "forwardBtn", "refreshBtn"] {
        let app = app_with_the_page_focused();
        focus_bar_and_type(&app, "zz");
        press_button(&app, button);
        assert!(bar_focused(&app), "{button}");
        assert_eq!(bar_text(&app), "zz", "{button}");
    }
}

#[test]
fn the_app_knows_focus_page() {
    let message = serde_json::from_str::<IpcMessage>(r#"{"cmd":"focus_page","moves":3}"#);
    assert!(matches!(message, Ok(IpcMessage::FocusPage { moves: 3 })), "{message:?}");
}

/// The chrome's answer can come late: a click, Cmd+L or Cmd+T in the meantime has the last word.
#[test]
fn a_step_answered_late_moves_nothing() {
    let app = app_with_the_page_focused();
    let content = RecordingContent::default();
    posted_focus_page(&app);
    keyboard_after_step(&app.state, &content, &app.chrome, HistoryStep::Back);
    app.end_turn();
    let asked = posted_focus_page(&app);
    crate::webview_rustkit::RustKitView::headless_content(rustkit_viewhost::Bounds::new(0, 0, 80, 60)).grab_keyboard();
    assert_eq!(asked.len(), 1);
    on_focus_page(&content, asked[0]);
    assert_eq!(content.keyboard_taken.get(), 0);
}
