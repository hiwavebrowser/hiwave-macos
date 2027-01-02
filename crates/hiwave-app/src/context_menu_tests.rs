//! The context menu the app adds to a web page (`ui/context_menu.js`, in the builds that have no native one).

use crate::webview_rustkit::RustKitView;
use rustkit_viewhost::Bounds;
use std::time::{Duration, Instant};

#[test]
fn the_selected_text_is_text_in_the_menu() {
    let view = RustKitView::headless_content(Bounds::new(0, 0, 900, 700));
    crate::load_app_document(&view, "<html><head></head><body><p id=p>text</p></body></html>").expect("a page");
    let deadline = Instant::now() + Duration::from_secs(20);
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    let _ = view.wry_evaluate_script(crate::CONTEXT_MENU_HELPER);
    let shown = view.read_for_test(
        "(() => { const text = '<i id=extra>a</i> & b'; window.getSelection = () => ({ toString: () => text }); \
         const posted = []; window.ipc = { postMessage: (m) => posted.push(JSON.parse(m)) }; \
         const open = () => document.getElementById('p').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); \
         open(); open(); \
         const items = [...document.querySelectorAll('.hiwave-context-menu-item')]; \
         const search = items.filter(i => i.dataset.action === 'search_selection'); \
         if (items.length !== 8 || search.length !== 1) return 'items: ' + items.length; \
         if (document.getElementById('extra')) return 'markup'; \
         const label = search[0].lastElementChild.textContent; \
         if (label !== 'Search \"' + text + '\"') return 'label: ' + label; \
         search[0].click(); \
         return posted.length === 1 && posted[0].url.endsWith(encodeURIComponent(text)) ? 'as it should be' : 'posted: ' + JSON.stringify(posted) })()",
    );
    assert!(shown.contains("as it should be"), "{shown}");
}
