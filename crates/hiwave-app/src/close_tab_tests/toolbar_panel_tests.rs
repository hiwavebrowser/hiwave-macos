//! The shield, history and downloads panels open right under the toolbar, where the person can see
//! and press them. The chrome's view is as large as the window, so a panel placed from the view's
//! height is below the window.

use super::*;

/// The app in a window-sized view, after `open` ran in its chrome.
fn with_open_panel(open: &str) -> App {
    let app = App::with_tabs(1);
    let view = app.chrome.view;
    app.chrome.engine.borrow_mut().resize_view(view, Bounds::new(0, 0, 1280, 800)).expect("resize");
    app.chrome.eval(open).expect("open");
    app.end_turn();
    app
}

fn assert_under_the_toolbar(open: &str, panel: &str, press: &str) {
    let app = with_open_panel(open);
    let seen = app.chrome.read(&format!(
        "(function () {{ var p = document.getElementById('{panel}'), r = p.getBoundingClientRect(), b = document.getElementById('{press}').getBoundingClientRect(); \
         var gap = r.top - document.querySelector('.toolbar').getBoundingClientRect().bottom; \
         var at = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2); \
         return [gap >= 0 && gap <= 12, r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight, at && at.id].join(' ') + ' at ' + [r.left, r.top, r.right, r.bottom].map(Math.round); }})()"
    ));
    assert!(seen.starts_with(&format!("true true {press} ")), "under the toolbar, inside the window, pressed: {seen}");
}

#[test]
fn the_shield_panel_is_under_the_toolbar() {
    assert_under_the_toolbar("document.getElementById('shieldBtn').click()", "shieldPanel", "shieldGlobalBtn");
}

#[test]
fn the_history_panel_is_under_the_toolbar() {
    assert_under_the_toolbar("toggleHistoryPanel()", "historyPanel", "historySearch");
}

#[test]
fn the_downloads_panel_is_under_the_toolbar() {
    assert_under_the_toolbar("toggleDownloadsPanel()", "downloadsPanel", "clearDownloadsBtn");
}

/// A panel added beside the toolbar, and not in it, would be placed from the window again.
#[test]
fn no_panel_is_placed_from_the_window() {
    let app = with_open_panel("0");
    let loose = app.chrome.read(
        "Array.prototype.filter.call(document.querySelectorAll('.chrome-main > *'), function (e) { e.classList.remove('hidden'); return getComputedStyle(e).position === 'absolute'; }).map(function (e) { return e.id; }).join(' ')",
    );
    assert_eq!(loose, "", "these belong in the toolbar");
}
