//! Controls a new user touches that did nothing or said something untrue: the sidebar's mode, Settings'
//! New Tab URL and version, and how long analytics are kept.

use std::sync::{Arc, Mutex};

use rustkit_engine::{Engine, EngineConfig};
use rustkit_viewhost::Bounds;

use crate::ipc::commands::handle_message;
use crate::ipc::{IpcMessage, IpcResponse};
use crate::state::{AppConfig, AppState};
use crate::{NavInitiator, UserEvent};

fn state_in(dir: &std::path::Path) -> AppState {
    AppState::new(AppConfig { data_dir: dir.to_path_buf(), download_dir: dir.join("files"), ..Default::default() }).expect("state")
}

fn data(response: IpcResponse) -> serde_json::Value {
    match response {
        IpcResponse::Success { data } => data,
        IpcResponse::Error { message } => panic!("{message}"),
    }
}

#[test]
fn a_new_tab_opens_the_page_settings_names() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(Mutex::new(state_in(dir.path())));
    for (setting, opens) in [
        ("", None),
        ("  ", None),
        ("https://start.test/a?b", Some("https://start.test/a?b")),
        (" start.test ", Some("https://start.test/")),
        ("localhost:8080", Some("https://localhost:8080/")),
        ("file:///etc/passwd", None),
        ("javascript:alert(1)", None),
        ("hiwave://report", None),
    ] {
        state.lock().unwrap().user_settings.new_tab_url = setting.into();
        let made = data(handle_message(&state, IpcMessage::CreateTab { url: None }));
        assert_eq!(made["load"].as_str(), opens, "{setting:?}");
        let tab = state.lock().unwrap().shell.get_active_tab().map(|t| t.url.to_string());
        assert_eq!(tab.as_deref(), Some(opens.unwrap_or("hiwave://newtab")), "{setting:?}");
        // The palette's New Tab is the same tab.
        let ran = data(handle_message(&state, IpcMessage::ExecuteCommand { id: "new_tab".into() }));
        let shown = crate::command_action_events(&ran["result"]).pop();
        match (opens, shown) {
            (Some(url), Some(UserEvent::Navigate(to, NavInitiator::Browser))) => assert_eq!(to, url),
            (None, Some(UserEvent::NewTab)) => {}
            (_, other) => panic!("{setting:?}: {other:?}"),
        }
    }
    // A tab asked for with a URL is that URL's.
    state.lock().unwrap().user_settings.new_tab_url = "https://start.test/".into();
    let made = data(handle_message(&state, IpcMessage::CreateTab { url: Some("https://b.test/".into()) }));
    assert!(made["load"].is_null());
}

#[test]
fn the_sidebars_mode_is_the_saved_one() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(Mutex::new(state_in(dir.path())));
    data(handle_message(&state, IpcMessage::SetMode { mode: "zen".into() }));
    assert!(matches!(handle_message(&state, IpcMessage::SetMode { mode: "nonsense".into() }), IpcResponse::Error { .. }));
    let saved = state_in(dir.path());
    assert_eq!(saved.user_settings.default_mode, "zen");

    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 1280, 700)).expect("view");
    // The app gives the chrome its bridge; without it the page's script stops half way.
    engine.set_app_owned(view, true);
    engine.load_html(view, crate::CHROME_HTML).expect("chrome");
    let mut shown = |js: &str| engine.execute_script(view, js).expect("script");
    let read = "document.getElementById('modeSelector').value + '|' + document.getElementById('modeDescription').textContent";
    assert!(shown(read).contains("balanced|"), "the default, until the app says");
    shown(&crate::show_mode_js(&saved));
    assert!(shown(read).contains("zen|Unused tabs go to the shelf"), "{}", shown(read));
}

#[test]
fn settings_names_the_version_that_runs() {
    let page = crate::about_version::settings_html();
    assert!(page.contains(&format!("HiWave v{}", env!("CARGO_PKG_VERSION"))));
    assert!(!page.contains("v0.1.0"));

    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 720, 680)).expect("view");
    engine.load_html(view, page).expect("settings");
    let shown = engine
        .execute_script(view, "['theme', 'analyticsWeeklyReport', 'analyticsReportDay', 'newTabUrl'].map(function (id) { \
            return document.getElementById(id).getBoundingClientRect().height > 0; }).join()")
        .expect("script");
    assert!(shown.contains("false,false,false,true"), "a setting nothing reads is hidden: {shown}");
}
