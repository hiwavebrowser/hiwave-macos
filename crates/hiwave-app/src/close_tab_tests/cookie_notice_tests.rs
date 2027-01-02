//! COOKIE-LOCK: the bar that says another HiWave has the saved cookies.

use super::*;

fn bar(app: &App) -> String {
    app.chrome.read(
        "(function () { var b = document.getElementById('cookieNotice'); if (b.classList.contains('hidden')) return 'hidden'; \
         return Math.round(b.getBoundingClientRect().top - document.querySelector('.toolbar').getBoundingClientRect().bottom) + ' ' + b.textContent; })()",
    )
}

/// The view is as large as the window, so "below" is below the toolbar, not below the view.
#[test]
fn the_cookie_notice_is_right_under_the_toolbar_and_says_what_happened() {
    let app = App::with_tabs(1);
    assert_eq!(bar(&app), "hidden");
    for (what, says) in [("held", "Another HiWave window"), ("free", "are back")] {
        app.chrome.send_state("cookies", serde_json::json!(what).to_string());
        app.end_turn();
        let shown = bar(&app);
        let gap = shown.split_whitespace().next().and_then(|n| n.parse::<i32>().ok()).unwrap_or(-1);
        assert!((0..=12).contains(&gap) && shown.contains(says), "{what}: {shown}");
    }
    app.chrome.eval("document.getElementById('cookieNoticeClose').click()").unwrap();
    assert_eq!(bar(&app), "hidden");
}

/// The same bar for a list of blocked sites that could not be saved: it goes once that is saved, and then only it.
#[test]
fn the_notice_that_the_blocklist_is_not_saved_goes_when_it_is() {
    let app = App::with_tabs(1);
    let run = |script: &str| app.chrome.eval(script).unwrap();
    run("hiwaveChrome.showBlocklistUnsaved(true)");
    assert!(bar(&app).contains("could not be saved"), "{}", bar(&app));
    run("hiwaveChrome.showBlocklistUnsaved(false)");
    assert_eq!(bar(&app), "hidden");
    run("hiwaveChrome.showCookieNotice('held'); hiwaveChrome.showBlocklistUnsaved(false)");
    assert!(bar(&app).contains("Another HiWave window"));
    // It stands before the cookies' message, which comes back: once it is saved, and when it is closed.
    for ends in ["hiwaveChrome.showBlocklistUnsaved(false)", "document.getElementById('cookieNoticeClose').click()"] {
        run("hiwaveChrome.showBlocklistUnsaved(true); hiwaveChrome.showBlocklistUnsaved(true)");
        assert!(bar(&app).contains("could not be saved"));
        run(ends);
        assert!(bar(&app).contains("Another HiWave window"), "{ends}: {}", bar(&app));
    }
    run("document.getElementById('cookieNoticeClose').click()");
    assert_eq!(bar(&app), "hidden");
}
