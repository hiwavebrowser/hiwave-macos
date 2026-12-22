//! No message claims a success that did not happen: the app's answers, and what the pages show for them.

use super::*;
use crate::import::converter::ImportTab;
use crate::state::{AppConfig, CellarItem};

fn state_in(dir: &std::path::Path) -> AppState {
    AppState::new(AppConfig { data_dir: dir.join("data"), download_dir: dir.join("files"), ..Default::default() }).expect("state")
}

/// From now on nothing can be saved: a file is where the data directory was.
fn break_saving(state: &AppState) {
    std::fs::remove_dir_all(&state.config.data_dir).unwrap();
    std::fs::write(&state.config.data_dir, "").unwrap();
}

fn backup(urls: &[&str]) -> String {
    let tabs: Vec<Value> = urls.iter().map(|url| json!({ "url": url, "title": "t", "locked": false })).collect();
    let mut backup = serde_json::to_value(HiWaveExport::new()).unwrap();
    backup["workspaces"] = json!([{ "name": "Trip", "tabs": tabs }]);
    backup.to_string()
}

fn error(answer: &Value) -> &str {
    assert_eq!(answer["success"], json!(false), "{answer}");
    answer["error"].as_str().unwrap_or_else(|| panic!("no reason: {answer}"))
}

#[test]
fn a_backup_import_says_what_did_not_come_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_in(dir.path());
    let whole = import_backup(&mut state, &backup(&["https://a.test/", "https://b.test/"]), false);
    assert_eq!((&whole["success"], &whole["tabs_created"], &whole["workspaces_created"]), (&json!(true), &json!(2), &json!(1)));
    assert!(whole.get("error").is_none());

    let part = import_backup(&mut state, &backup(&["https://c.test/", "no address", "nor this"]), false);
    let said = error(&part);
    assert!(said.contains("0 workspaces and 1 tab,") && said.contains("no address") && said.contains("1 problem more"), "{said}");

    assert!(error(&import_backup(&mut state, "{ not json", false)).contains("Not a HiWave backup"));

    break_saving(&state);
    assert!(error(&import_backup(&mut state, &backup(&["https://d.test/"]), false)).contains("Failed to save"));
}

#[test]
fn a_bookmark_import_says_what_did_not_come_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_in(dir.path());
    let tab = |url: &str| ImportTab { title: "t".into(), url: url.into() };
    let folder = |urls: &[&str]| vec![ImportWorkspace { name: "Bar".into(), tabs: urls.iter().map(|u| tab(u)).collect() }];

    let whole = import_bookmarks(&mut state, &folder(&["https://a.test/"]));
    assert_eq!((&whole["success"], &whole["stats"]["tabs_created"]), (&json!(true), &json!(1)));

    // One with no address came in as an empty tab, counted as imported.
    let before = state.shell.list_tabs(None).len();
    let said = import_bookmarks(&mut state, &folder(&["https://b.test/", "not an address"]));
    assert!(error(&said).contains("1 tab. 1 bookmark had no address"), "{said}");
    assert_eq!(state.shell.list_tabs(None).len(), before + 1);

    assert_eq!(error(&import_bookmarks(&mut state, &[])), "No bookmarks found to import");
    break_saving(&state);
    assert!(error(&import_bookmarks(&mut state, &folder(&["https://c.test/"]))).contains("could not be saved"));
}

#[test]
fn a_cellar_restore_that_was_not_saved_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_in(dir.path());
    let item = |id: &str| CellarItem {
        id: id.into(), url: "https://a.test/".into(), title: None, workspace: "Default".into(), originally_shelved: 1, cellared_at: 2,
    };
    state.cellar = vec![item("one"), item("two")];
    assert_eq!(restore_from_cellar(&mut state, "one")["success"], json!(true));
    assert!(error(&restore_from_cellar(&mut state, "one")).contains("no longer in the cellar"));
    break_saving(&state);
    assert!(error(&restore_from_cellar(&mut state, "two")).contains("could not be saved"));
}

#[cfg(target_os = "macos")]
mod pages {
    use rustkit_engine::{Engine, EngineConfig, EngineViewId};
    use rustkit_viewhost::Bounds;

    struct Page(Engine, EngineViewId);

    impl Page {
        fn open(html: &str) -> Page {
            let mut engine = Engine::new(EngineConfig::default()).expect("engine");
            let view = engine.create_headless_view(Bounds::new(0, 0, 900, 700)).expect("view");
            engine.load_html(view, html).expect("page");
            Page(engine, view)
        }
        fn eval(&mut self, js: &str) -> String {
            let value = self.0.execute_script(self.1, js).expect("script");
            value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
        }
        fn turns(&mut self) {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            for _ in 0..4 {
                rt.block_on(self.0.pump_live(self.1, 17));
            }
        }
    }

    /// Every answer Settings turns into a "done": shown as done only when it says `success: true`.
    #[test]
    fn settings_shows_success_only_for_a_confirmed_one() {
        let mut page = Page::open(crate::SETTINGS_HTML);
        for (kind, status) in [
            ("import_result", "importStatus"),
            ("import_data_result", "backupStatus"),
            ("cellar_restore_result", "cellarStatus"),
            ("cellar_cleared", "cellarStatus"),
            ("analytics_settings_updated", "analyticsStatus"),
            ("analytics_data_cleared", "analyticsStatus"),
        ] {
            for (rest, class, text) in [
                ("success: true", "success", ""),
                ("success: false, error: 'the disk is full'", "error", "the disk is full"),
                ("workspaces_created: 1, errors: ['x']", "error", ""),
            ] {
                page.eval(&format!("document.getElementById('{status}').className = 'status'; window.postMessage({{ type: '{kind}', {rest} }}, '*'); 0"));
                page.turns();
                let shown = page.eval(&format!("var s = document.getElementById('{status}'); s.className + '|' + s.textContent"));
                assert!(shown.starts_with(&format!("status show {class}|")) && shown.contains(text), "{kind} {{ {rest} }}: {shown}");
            }
        }
    }

    /// The clipboard refuses, both ways.
    const NO_CLIPBOARD: &str = "navigator.clipboard.writeText = function () { return Promise.reject(new Error('refused')); }; \
        document.execCommand = function () { return false; }; 0";
    const CLIPBOARD: &str = "navigator.clipboard.writeText = function () { return Promise.resolve(); }; 0";

    #[test]
    fn the_report_says_copied_only_when_it_is() {
        let mut page = Page::open(crate::REPORT_HTML);
        page.eval("window.said = []; window.alert = function (m) { said.push(m); }; currentShareText = 'stats'; 0");
        for (clipboard, copied) in [(NO_CLIPBOARD, false), (CLIPBOARD, true)] {
            page.eval(clipboard);
            page.eval("said.length = 0; document.getElementById('shareModal').classList.add('active'); copyShareText(); 0");
            page.turns();
            let said = page.eval("said.join('|')");
            assert_eq!(said.starts_with("Stats copied"), copied, "{said}");
            // Not copied: the text stays open, to copy by hand.
            assert_eq!(page.eval("String(document.getElementById('shareModal').classList.contains('active'))"), (!copied).to_string());
        }
    }

    #[test]
    fn the_inspector_says_copied_only_when_it_is() {
        let mut page = Page::open(crate::INSPECTOR_HTML);
        page.eval("window.hiwaveInspector.setElementStyles({ detailsText: 'div#a' }); 0");
        for (clipboard, label) in [(NO_CLIPBOARD, "Not copied"), (CLIPBOARD, "Copied")] {
            page.eval(clipboard);
            page.eval("document.getElementById('copy-details-btn').click(); 0");
            page.turns();
            assert_eq!(page.eval("document.getElementById('copy-details-btn').textContent"), label);
        }
    }
}
