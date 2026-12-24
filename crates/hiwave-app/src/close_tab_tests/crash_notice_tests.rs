//! CRASH-REPORTS: after a crash the chrome shows one quiet bar, and its buttons do what they say.

use super::*;
use hiwave_crash::Reports;

fn posted(app: &App) -> String {
    app.chrome.read("window.__posted.splice(0).join(' ')")
}

fn bar_is_shown(app: &App) -> bool {
    app.chrome.read("!document.getElementById('crashNotice').classList.contains('hidden')") == "true"
}

/// An app whose last run left a report, told to its chrome.
fn after_a_crash() -> (App, Reports) {
    let app = App::with_tabs(1);
    let dir = crate::crash_reports::dir(&app.state.lock().unwrap().config.data_dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("crash-20260101-000000-1-panic.txt"), "report text").unwrap();
    let reports = Reports::open(&dir);
    crate::crash_reports::announce(&reports, &app.chrome);
    app.end_turn();
    let _ = posted(&app);
    (app, reports)
}

#[test]
fn no_crash_no_notice() {
    let app = App::with_tabs(1);
    let dir = crate::crash_reports::dir(&app.state.lock().unwrap().config.data_dir);
    crate::crash_reports::announce(&Reports::open(&dir), &app.chrome);
    app.end_turn();
    assert!(!bar_is_shown(&app));
}

#[test]
fn the_notice_comes_once_and_show_opens_the_report_in_a_tab() {
    let (app, reports) = after_a_crash();
    assert!(bar_is_shown(&app));
    assert!(!reports.unnoticed(), "the next start says nothing about this one");
    app.chrome.eval("document.getElementById('crashNoticeShow').click()").unwrap();
    let sent = posted(&app);
    assert!(sent.contains("create_tab") && sent.contains("hiwave://crash-report"), "{sent}");
    assert!(!bar_is_shown(&app));
    assert_eq!(reports.read_all(), ["report text"], "showing keeps the report");
}

#[test]
fn delete_deletes_the_report() {
    let (app, reports) = after_a_crash();
    app.chrome.eval("document.getElementById('crashNoticeDelete').click()").unwrap();
    let sent = posted(&app);
    assert!(sent.contains("delete_crash_reports"), "{sent}");
    assert!(!bar_is_shown(&app));
    app.handle(serde_json::from_str(r#"{"cmd":"delete_crash_reports"}"#).unwrap());
    assert!(reports.read_all().is_empty());
}

#[test]
fn a_page_cannot_open_the_report() {
    assert!(crate::is_internal_page_url(crate::CRASH_REPORT_URL));
}

/// The view is as large as the window, so "below" is below the toolbar, not below the view.
#[test]
fn the_notice_is_right_under_the_toolbar() {
    let (app, _reports) = after_a_crash();
    let gap = app.chrome.read(
        "Math.round(document.getElementById('crashNotice').getBoundingClientRect().top - document.querySelector('.toolbar').getBoundingClientRect().bottom)",
    );
    assert!((0..=12).contains(&gap.parse::<i32>().unwrap_or(-1)), "{gap} px under the toolbar");
}

/// Both notices at once: the crash one under the toolbar, the cookie one below it, neither covered.
#[test]
fn two_notices_have_a_row_each() {
    let (app, _reports) = after_a_crash();
    app.chrome.send_state("cookies", "\"held\"".into());
    app.end_turn();
    let edges = app.chrome.read(
        "['crashNotice', 'cookieNotice'].map(function (id) { var r = document.getElementById(id).getBoundingClientRect(); return Math.round(r.top) + ' ' + Math.round(r.bottom); }).join(' ')",
    );
    let edge: Vec<i32> = edges.split(' ').filter_map(|n| n.parse().ok()).collect();
    assert!(edge.len() == 4 && edge[0] < edge[1] && edge[1] < edge[2] && edge[2] < edge[3], "{edges}");
}

/// A press on the middle of each button, where the screen shows it, reaches that button. The bar
/// is below the test view's 120 px, so the view is made as large as a window first.
#[test]
fn the_notices_buttons_are_where_they_look() {
    let (app, _reports) = after_a_crash();
    let view = app.chrome.view;
    app.chrome.engine.borrow_mut().resize_view(view, Bounds::new(0, 0, 1280, 800)).expect("resize");
    app.end_turn();
    let hits = app.chrome.read(
        "['crashNoticeShow', 'crashNoticeDelete', 'crashNoticeClose'].map(function (id) { var r = document.getElementById(id).getBoundingClientRect(); \
         var at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return at && at.id === id && r.right < innerWidth ? 'ok' : id + ':' + Math.round(r.left) + ',' + Math.round(r.top) + ':' + (at && (at.id || at.className)); }).join(' ')",
    );
    assert_eq!(hits, "ok ok ok");
}
