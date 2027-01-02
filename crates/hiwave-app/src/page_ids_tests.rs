//! The ids of shelf and cellar items in the app's own pages: whatever an id is, the page shows one item that has it.

use crate::webview_rustkit::RustKitView;
use rustkit_viewhost::Bounds;
use std::time::{Duration, Instant};

const ID: &str = r#"a"><i id="extra"></i>&amp;'<"#;

/// What `page` shows after `show`, an item's selector being `item`: `one` when that is one item with [`ID`], and nothing
/// that its text would make as markup.
fn shown(page: &str, show: &str, item: &str) -> String {
    let view = RustKitView::headless_content(Bounds::new(0, 0, 900, 700));
    crate::load_app_document(&view, &crate::html_with_bridge(page, "")).expect("the page");
    let deadline = Instant::now() + Duration::from_secs(20);
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    let id = serde_json::to_string(ID).unwrap().replace('<', "\\u003c");
    let read = format!(
        "(() => {{ const ids = [...document.querySelectorAll('{item}')].map(e => e.dataset.id); \
         if (!ids.length) return 'nothing'; \
         return ids.length === 1 && ids[0] === {id} && !document.getElementById('extra') ? 'one' : 'another' }})()"
    );
    loop {
        assert!(Instant::now() < deadline, "the page showed no item");
        let _ = view.wry_evaluate_script(show);
        std::thread::sleep(Duration::from_millis(50));
        view.process_events();
        let shown = view.read_for_test(&read);
        if !shown.contains("nothing") {
            return shown;
        }
    }
}

#[test]
fn an_items_id_is_text_in_the_shelf_and_in_the_cellar() {
    let item = serde_json::json!({
        "id": ID, "url": "https://a.test/", "title": "t", "workspace": "w", "added_at": 1, "originally_shelved": 1, "cellared_at": 1
    });
    let shelf = format!("hiwaveChrome.renderShelf({{ scope: 'workspace', items: [{item}], global_count: 1 }}); 0");
    let cellar = format!("window.postMessage({{ type: 'cellar_result', items: [{item}] }}, '*'); 0");
    let shelf = shown(crate::CHROME_HTML, &shelf, ".shelf-item");
    let cellar = shown(crate::SETTINGS_HTML, &cellar, ".cellar-item");
    assert!(shelf.contains("one") && cellar.contains("one"), "{shelf}, {cellar}");
}
