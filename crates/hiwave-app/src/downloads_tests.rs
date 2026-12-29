//! Downloads in the app: Settings' analytics export, and the Downloads list.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustkit_engine::download::DownloadEvent;
use rustkit_engine::PageDownload;
use rustkit_viewhost::Bounds;

use crate::state::{AppConfig, AppState, DownloadStatus, EmptiedTab};
use crate::webview_rustkit::RustKitView;

fn state_in(dir: &std::path::Path) -> AppState {
    AppState::new(AppConfig { data_dir: dir.join("data"), download_dir: dir.join("files"), ..Default::default() }).expect("state")
}

/// Settings > Export analytics said it exported and saved nothing.
#[test]
fn settings_analytics_export_saves_the_file() {
    let view = RustKitView::headless_content(Bounds::new(0, 0, 900, 700));
    crate::load_app_document(&view, &crate::html_with_bridge(crate::SETTINGS_HTML, "")).expect("settings.html");
    let deadline = Instant::now() + Duration::from_secs(20);
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    let mut files: Vec<PageDownload> = Vec::new();
    // What the app answers the page's export with; sent until the page is ready for it.
    let answer = r#"window.postMessage({ type: 'analytics_export_result', success: true, data: 'date,ads\n1,2\n', format: 'csv' }, '*'); 0"#;
    while files.is_empty() {
        assert!(Instant::now() < deadline, "the page asked to save nothing");
        let _ = view.wry_evaluate_script(answer);
        std::thread::sleep(Duration::from_millis(50));
        view.process_events();
        files = view.take_downloads();
    }
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    files.remove(0).start(dir.path().to_path_buf(), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap()));
    let path = loop {
        match rx.recv_timeout(Duration::from_secs(20)).expect("the save ends") {
            DownloadEvent::Completed { path, .. } => break path,
            DownloadEvent::Failed { error, .. } => panic!("{error}"),
            _ => {}
        }
    };
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("hiwave-analytics-") && name.ends_with(".csv"), "{name}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "date,ads\n1,2\n");
}

#[test]
fn the_list_follows_a_download_to_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_in(dir.path());
    let (a, b) = (dir.path().join("files/a.zip"), dir.path().join("files/b.zip"));
    state.download_started(71, "https://site.test/a", &a);
    state.download_started(72, "https://site.test/b", &b);
    state.download_progress(71, 25, Some(100));
    state.download_progress(72, 25, None);
    let list = state.downloads_snapshot();
    assert_eq!([list[0].file_name.as_str(), list[1].file_name.as_str()], ["b.zip", "a.zip"], "newest first");
    assert_eq!((list[1].progress, list[0].progress), (Some(0.25), None));
    assert_eq!(state.active_download_count(), 2);
    assert_eq!(state.running_download(list[0].id), Some(72));

    state.download_ended(71, crate::state::DownloadEnd::Completed(a.clone()));
    state.clear_download_history();
    let list = state.downloads_snapshot();
    assert_eq!(list.len(), 1, "what is still arriving stays listed");
    assert_eq!(list[0].file_name, "b.zip");

    state.download_failed(72, "https://site.test/b", "b.zip", "the disk is full".into());
    // One that never started is listed too.
    state.download_failed(73, &format!("https://site.test/{}", "x".repeat(9000)), "c.zip", "the server answered 404".into());
    let list = state.downloads_snapshot();
    assert_eq!(list.len(), 2);
    for (item, name, error) in [(&list[0], "c.zip", "the server answered 404"), (&list[1], "b.zip", "the disk is full")] {
        assert_eq!((item.file_name.as_str(), item.error.as_deref()), (name, Some(error)));
        assert_eq!(item.status, DownloadStatus::Failed);
        assert!(item.path.is_none(), "there is no file to open");
    }
    assert!(list[0].url.len() < 3000);
    assert_eq!((state.active_download_count(), state.running_download(list[1].id)), (0, None));
}

/// A download the last run did not finish is not listed as arriving for ever.
#[test]
fn a_download_cut_off_by_the_last_exit_failed() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_in(dir.path());
    let path = dir.path().join("files/a.zip");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "").unwrap();
    std::fs::write(dir.path().join("files/a.zip.hwdownload"), "half").unwrap();
    state.download_started(71, "https://site.test/a", &path);
    state.save_workspace_state().unwrap();

    let mut next = state_in(dir.path());
    next.load_workspace_state().unwrap();
    let list = next.downloads_snapshot();
    assert_eq!(list[0].status, DownloadStatus::Failed);
    assert!(list[0].path.is_none() && list[0].error.is_some());
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 0, "its partial file is gone");
}

/// One that ended as the app did, too late for the list, is whole.
#[test]
fn a_download_that_ended_with_the_app_is_listed_as_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_in(dir.path());
    let path = dir.path().join("files/a.zip");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "all of it").unwrap();
    state.download_started(71, "https://site.test/a", &path);
    state.save_workspace_state().unwrap();

    let mut next = state_in(dir.path());
    next.load_workspace_state().unwrap();
    let list = next.downloads_snapshot();
    assert_eq!((list[0].status.clone(), list[0].error.as_deref()), (DownloadStatus::Completed, None));
    assert_eq!(next.saved_download(list[0].id), Some(path.clone()));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "all of it");
}

/// Open and Show in Finder take a listed download, never a path, and only one that is whole.
#[test]
fn only_a_file_the_app_saved_can_be_opened() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_in(dir.path());
    let path = dir.path().join("files/a.zip");
    state.download_started(71, "https://site.test/a", &path);
    let id = state.downloads_snapshot()[0].id;
    assert_eq!(state.saved_download(id), None, "not while it arrives");
    state.download_ended(71, crate::state::DownloadEnd::Completed(path.clone()));
    assert_eq!(state.saved_download(id), Some(path));
    assert_eq!(state.saved_download(id + 1), None);
    assert!(serde_json::from_str::<crate::ipc::IpcMessage>(r#"{"cmd":"open_download","path":"/etc/passwd"}"#).is_err());
}

/// What becomes of a tab that has no page because its address is a file.
#[test]
fn a_tab_at_a_files_address_closes_or_goes_blank() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(Mutex::new(state_in(dir.path())));
    let url = url::Url::parse("https://site.test/a.zip").unwrap();
    let page = crate::open_page_tab(&state, "https://site.test/").unwrap();
    let opened = crate::open_page_tab(&state, url.as_str()).unwrap();
    let mut state = state.lock().unwrap();
    let new_tab = url::Url::parse(crate::NEW_TAB_URL).unwrap();
    assert_eq!(state.empty_tab(opened, &url.join("/other").unwrap()), None, "not the tab's address");
    assert_eq!(state.empty_tab(opened, &url), Some(EmptiedTab::Close { back_to: Some(page) }));
    assert_eq!(state.shell.get_tab(opened).unwrap().url, new_tab, "nothing asks for the file again");
    assert_eq!(state.empty_tab(opened, &url), None, "once");
    // One that showed a page before is not closed.
    state.shell.update_tab_url(opened, url.clone()).unwrap();
    state.set_tab_title(opened, "a page");
    assert_eq!(state.empty_tab(opened, &url), Some(EmptiedTab::Blank { shown: true }));
    // Nor is the only one.
    state.close_tab(page).unwrap();
    state.shell.update_tab_url(opened, url.clone()).unwrap();
    state.set_tab_title(opened, "");
    assert_eq!(state.empty_tab(opened, &url), Some(EmptiedTab::Blank { shown: true }));
}
