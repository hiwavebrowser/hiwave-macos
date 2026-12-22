//! The command palette: Cmd+K opened Find on Page instead, and of its four commands three did nothing
//! the user could see (Close Tab closed the tab behind the tab strip's back).

use std::sync::{Arc, Mutex};

use rustkit_engine::{Engine, EngineConfig};
use rustkit_viewhost::Bounds;

use crate::ipc::commands::handle_message;
use crate::ipc::{IpcMessage, IpcResponse};
use crate::state::{AppConfig, AppState};
use crate::UserEvent;

fn data(response: IpcResponse) -> serde_json::Value {
    match response {
        IpcResponse::Success { data } => data,
        IpcResponse::Error { message } => panic!("{message}"),
    }
}

#[test]
fn every_command_the_palette_lists_does_something() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig { data_dir: dir.path().to_path_buf(), download_dir: dir.path().join("files"), ..Default::default() };
    let state = Arc::new(Mutex::new(AppState::new(config).expect("state")));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 1280, 700)).expect("view");
    engine.set_app_owned(view, true);
    engine.load_html(view, crate::CHROME_HTML).expect("chrome");

    let listed = data(handle_message(&state, IpcMessage::SearchCommands { query: String::new() }));
    let listed = listed.as_array().unwrap();
    assert!(listed.len() >= 15, "{listed:?}");
    for command in listed {
        let id = command["id"].as_str().unwrap();
        assert!(!command["shortcut"].as_str().unwrap_or("").contains("Mod"), "{command}");
        let ran = data(handle_message(&state, IpcMessage::ExecuteCommand { id: id.into() }));
        let events = crate::command_action_events(&ran["result"]);
        assert!(!events.is_empty(), "{id}: the app does nothing for {}", ran["result"]);
        for event in events {
            if let UserEvent::AskChrome { script, .. } = event {
                engine.execute_script(view, &script).unwrap_or_else(|e| panic!("{id}: {script}: {e}"));
            }
        }
    }
}

/// Find by typing part of a name.
#[test]
fn the_palette_finds_a_command_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig { data_dir: dir.path().to_path_buf(), download_dir: dir.path().join("files"), ..Default::default() };
    let state = Arc::new(Mutex::new(AppState::new(config).expect("state")));
    for (typed, id) in [("sett", "settings"), ("shield", "toggle_shield"), ("find", "find"), ("back", "go_back")] {
        let found = data(handle_message(&state, IpcMessage::SearchCommands { query: typed.into() }));
        assert_eq!(found[0]["id"], id, "{typed}: {found}");
    }
}
