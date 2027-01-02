//! The messages of the settings page and of the command palette, sent as those pages send them, through the
//! handlers of their views: each does something, and the shelf in the sidebar follows what Settings does to it.

use std::cell::RefCell;

use serde_json::{json, Value};

use super::App;
use crate::tab_close_lifecycle::{import_state_data, EventSender};
use crate::{ShelfScope, UserEvent};

#[derive(Default)]
struct Sent(RefCell<Vec<UserEvent>>);

impl EventSender for Sent {
    fn send_event(&self, event: UserEvent) -> bool {
        self.0.borrow_mut().push(event);
        true
    }
}

fn names(events: &[UserEvent]) -> Vec<String> {
    events.iter().map(|e| format!("{e:?}")).collect()
}

fn from_settings(app: &App, message: Value) -> Vec<UserEvent> {
    let sent = Sent::default();
    crate::handle_settings_ipc(&message.to_string(), &sent, &app.state);
    sent.0.into_inner()
}

fn from_palette(app: &App, message: Value) -> Vec<UserEvent> {
    let sent = Sent::default();
    crate::handle_shelf_ipc(&message.to_string(), &sent, &app.state);
    sent.0.into_inner()
}

fn urls(app: &App) -> Vec<String> {
    app.state.lock().unwrap().shell.list_tabs(None).iter().map(|t| t.url.to_string()).collect()
}

const REPORT: &str = "hiwave://report";

/// "View Report" in Settings opens the report as the sidebar's button does, and Settings makes way for it.
#[test]
fn view_report_in_settings_opens_the_report_in_a_tab() {
    let message = json!({ "cmd": "create_tab", "url": REPORT });
    let (app, sidebar) = (App::with_tabs(1), Sent::default());
    crate::handle_chrome_ipc(&message.to_string(), &sidebar, &app.state);
    let mut expected = names(&sidebar.0.into_inner());
    expected.push("CloseSettings".to_string());

    let app = App::with_tabs(1);
    assert_eq!(names(&from_settings(&app, message)), expected);
    assert_eq!(crate::internal_nav_tests::active_tab_url(&app.state), REPORT);
    assert_eq!(urls(&app).len(), 2);
}

/// The report is the one page Settings can open.
#[test]
fn settings_opens_no_other_page() {
    let app = App::with_tabs(1);
    let before = urls(&app);
    for url in [
        json!(null),
        json!("https://a.test/"),
        json!("hiwave://settings"),
        json!("hiwave://report?x"),
        json!("hiwave://report/"),
        json!(" hiwave://report"),
        json!("HIWAVE://report"),
        json!("javascript:1"),
    ] {
        let events = from_settings(&app, json!({ "cmd": "create_tab", "url": url }));
        assert!(events.is_empty(), "{url}: {events:?}");
        assert_eq!(urls(&app), before, "{url}");
    }
}

/// Each message settings.html sends, with the values it gives, leads to an event.
#[test]
fn every_message_of_the_settings_page_does_something() {
    let messages = [
        json!({ "cmd": "add_to_focus_blocklist", "domain": "a.test" }),
        json!({ "cmd": "clear_analytics_data" }),
        json!({ "cmd": "clear_browsing_data", "history": true, "downloads": true, "shelf": true, "cookies": true }),
        json!({ "cmd": "clear_cellar" }),
        json!({ "cmd": "close_settings" }),
        json!({ "cmd": "create_tab", "url": REPORT }),
        json!({ "cmd": "delete_credential", "id": 1 }),
        json!({ "cmd": "export_analytics_data", "format": "json" }),
        json!({ "cmd": "export_data", "include_settings": true, "include_workspaces": true }),
        json!({ "cmd": "get_all_credentials" }),
        json!({ "cmd": "get_analytics_settings" }),
        json!({ "cmd": "get_browser_profiles", "browser": "chrome" }),
        json!({ "cmd": "get_cellar" }),
        json!({ "cmd": "get_focus_mode_config" }),
        json!({ "cmd": "get_settings" }),
        json!({ "cmd": "get_vault_status" }),
        json!({ "cmd": "import_bookmarks", "browser": "chrome", "profile_path": "/p" }),
        json!({ "cmd": "import_data", "data": "{}", "replace": true }),
        json!({ "cmd": "lock_vault" }),
        json!({ "cmd": "pick_import_file" }),
        json!({ "cmd": "remove_from_focus_blocklist", "domain": "a.test" }),
        json!({ "cmd": "restore_from_cellar", "id": "cellar-1" }),
        json!({ "cmd": "save_credential", "url": "https://a.test", "username": "u", "password": "p" }),
        json!({ "cmd": "save_export_to_file", "data": "{}", "suggested_name": "n.json" }),
        json!({ "cmd": "save_focus_mode_config", "config": {} }),
        json!({ "cmd": "save_settings", "settings": {} }),
        json!({ "cmd": "set_shield_site_exception", "site": "a.test", "allowed": false }),
        json!({ "cmd": "unlock_vault", "password": "p" }),
        json!({ "cmd": "update_analytics_settings", "enabled": true, "retention_days": 90, "weekly_report": true, "report_day": "monday" }),
    ];
    let page = include_str!("../ui/settings.html");
    let mut sent: Vec<&str> = page.split("sendIpc('").skip(1).filter_map(|rest| rest.split('\'').next()).collect();
    sent.sort_unstable();
    sent.dedup();
    let listed: Vec<&str> = messages.iter().filter_map(|m| m["cmd"].as_str()).collect();
    assert_eq!(listed, sent, "the messages of settings.html: list a new one above, in order");

    let app = App::with_tabs(1);
    let unanswered: Vec<&Value> = messages.iter().filter(|m| from_settings(&app, (*m).clone()).is_empty()).collect();
    assert!(unanswered.is_empty(), "sent, and nothing done: {unanswered:?}");
}

/// The palette's commands, as it lists them when it opens, each run as a click on it does.
#[test]
fn every_palette_command_leads_to_an_event() {
    let listed = from_palette(&App::with_tabs(0), json!({ "cmd": "search_commands", "query": "" }));
    let [UserEvent::ShowCommands(listed)] = listed.as_slice() else { panic!("{listed:?}") };
    let listed: Vec<Value> = serde_json::from_str(listed).expect("the commands");
    assert!(!listed.is_empty());
    let nothing_done: Vec<&Value> = listed
        .iter()
        .filter(|command| {
            let events = from_palette(&App::with_tabs(2), json!({ "cmd": "execute_command", "id": command["id"] }));
            assert!(matches!(events.first(), Some(UserEvent::CollapseShelf)), "{command}: {events:?}");
            events.len() == 1
        })
        .map(|command| &command["id"])
        .collect();
    assert!(nothing_done.is_empty(), "run, and nothing done: {nothing_done:?}");
}

/// "New Workspace" and "Toggle Focus Mode" do what the sidebar's do.
#[test]
fn the_palettes_new_workspace_and_focus_mode_are_the_sidebars() {
    let app = App::with_tabs(1);
    let run = |id: &str| names(&from_palette(&app, json!({ "cmd": "execute_command", "id": id })));
    assert_eq!(run("new_workspace"), ["CollapseShelf", "SyncWorkspaces"]);
    assert_eq!(app.state.lock().unwrap().shell.list_workspaces().len(), 2);
    for active in [true, false] {
        assert_eq!(run("focus_mode"), ["CollapseShelf", "ToggleFocusMode"]);
        assert_eq!(app.state.lock().unwrap().focus_mode.active, active);
    }
}

/// What Settings does to the shelf shows in the sidebar's list, which stays on the workspace or on all of them.
#[test]
fn the_shelf_list_follows_settings() {
    for scope in ["workspace", "all"] {
        let app = App::with_tabs(1);
        let workspace = app.state.lock().unwrap().shell.get_active_workspace().map(|w| w.name.clone()).expect("a workspace");
        app.state.lock().unwrap().cellar.push(crate::state::CellarItem {
            id: "cellar-1".to_string(),
            url: "https://a.test/".to_string(),
            title: None,
            workspace: workspace.clone(),
            originally_shelved: 0,
            cellared_at: 0,
        });
        crate::sync_shelf_to_chrome(&app.state, &app.chrome, ShelfScope::from_option(Some(scope)));
        app.end_turn();
        let list = || app.chrome.read("shelfScope + ' ' + shelfItems.length");
        assert_eq!(list(), format!("{scope} 0"));

        after(&app, json!({ "cmd": "restore_from_cellar", "id": "cellar-1" }));
        assert_eq!(list(), format!("{scope} 1"), "restored from the cellar");
        after(&app, json!({ "cmd": "clear_browsing_data", "history": false, "downloads": false, "shelf": true }));
        assert_eq!(list(), format!("{scope} 0"), "cleared");
        let item = json!({ "id": "shelf-1", "url": "https://b.test/", "title": null, "workspace": &workspace, "added_at": 0 });
        let export = json!({ "version": "1.0", "exported_at": 0, "workspaces": [], "shelf": { workspace: [item] } });
        after(&app, json!({ "cmd": "import_data", "data": export.to_string(), "replace": false }));
        assert_eq!(list(), format!("{scope} 1"), "imported");
    }
}

/// The settings page's message as the event loop goes on with it, up to what the chrome asks for and gets.
fn after(app: &App, message: Value) {
    let mut events = std::collections::VecDeque::from(from_settings(app, message));
    while let Some(event) = events.pop_front() {
        match event {
            UserEvent::ImportStateData { data, replace } => {
                let sent = Sent::default();
                let answer = import_state_data(&app.state, &sent, data, replace);
                assert_eq!(answer["success"], true, "{answer}");
                events.extend(sent.0.into_inner());
            }
            UserEvent::SyncWorkspaces | UserEvent::SyncTabs => {}
            UserEvent::RestoreFromCellar { id } => {
                app.state.lock().unwrap().restore_from_cellar(&id).expect("the item");
            }
            UserEvent::ClearBrowsingData { shelf: true, .. } => app.state.lock().unwrap().clear_shelf(),
            UserEvent::EvaluateScript(script) => crate::ChromeUi::eval(&app.chrome, &script).expect("the chrome's script"),
            other => panic!("{other:?}"),
        }
    }
    let posted = app.chrome.read("JSON.stringify(window.__posted.splice(0))").replace("\\\"", "\"").replace("\\\\", "\\");
    for body in serde_json::from_str::<Vec<String>>(&posted).expect("posted messages") {
        let asked = Sent::default();
        crate::handle_chrome_ipc(&body, &asked, &app.state);
        for event in asked.0.into_inner() {
            if let UserEvent::SyncShelf(scope) = event {
                crate::sync_shelf_to_chrome(&app.state, &app.chrome, scope);
            }
        }
    }
    app.end_turn();
}
