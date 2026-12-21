//! The shield breakage notice in chrome.html: "<site> may not work with ad blocking. [Allow on this
//! site] [Keep blocking]", non-modal, as text. Run on a headless RustKit chrome view.

use super::App;
use crate::ChromeUi;

impl App {
    fn notice_hidden(&self) -> bool {
        self.chrome.read("document.getElementById('shieldNotice').classList.contains('hidden')") == "true"
    }

    /// The commands (and sites) the chrome posted since the last call, as `cmd site` lines.
    fn take_notice_answers(&self) -> Vec<String> {
        let joined = self.chrome.read(
            "window.__posted.splice(0).map(function (m) { return JSON.parse(m); }).filter(function (m) { return m.cmd === 'set_shield_site_exception' || m.cmd === 'shield_notice_keep_blocking'; }).map(function (m) { return encodeURIComponent(m.cmd + ' ' + m.site + (m.allowed === true ? ' allowed' : '')); }).join(' ')",
        );
        joined.split(' ').filter(|s| !s.is_empty()).map(|s| urlencoding::decode(s).expect("utf-8").into_owned()).collect()
    }
}

#[test]
fn the_notice_names_the_site_and_keep_blocking_answers_and_closes_it() {
    let app = App::with_tabs(1);
    assert!(app.notice_hidden());
    crate::show_shield_notice(&app.chrome, "yahoo.com");
    app.end_turn();
    assert!(!app.notice_hidden());
    assert_eq!(app.chrome.read("document.getElementById('shieldNoticeText').textContent"), "yahoo.com may not work with ad blocking.");
    app.chrome.eval("document.getElementById('shieldNoticeKeep').click()").unwrap();
    assert_eq!(app.take_notice_answers(), vec!["shield_notice_keep_blocking yahoo.com".to_string()]);
    assert!(app.notice_hidden());
}

#[test]
fn allow_on_this_site_asks_for_the_exception() {
    let app = App::with_tabs(1);
    crate::show_shield_notice(&app.chrome, "yahoo.com");
    app.chrome.eval("document.getElementById('shieldNoticeAllow').click()").unwrap();
    assert_eq!(app.take_notice_answers(), vec!["set_shield_site_exception yahoo.com allowed".to_string()]);
    assert!(app.notice_hidden());
}

/// A site name is shown as text: markup in it is not parsed.
#[test]
fn the_site_is_text_not_markup() {
    let app = App::with_tabs(1);
    crate::show_shield_notice(&app.chrome, "<img src=x onerror=1>");
    assert_eq!(app.chrome.read("document.getElementById('shieldNotice').getElementsByTagName('img').length"), "0");
}

/// The bar is about the page it was shown on: a navigation hides it, a re-sent same URL does not.
#[test]
fn a_navigation_hides_the_notice() {
    let app = App::with_tabs(1);
    crate::chrome_url(&app.chrome, "https://www.yahoo.com/");
    app.end_turn();
    crate::show_shield_notice(&app.chrome, "yahoo.com");
    crate::chrome_url(&app.chrome, "https://www.yahoo.com/");
    app.end_turn();
    assert!(!app.notice_hidden(), "same page");
    crate::chrome_url(&app.chrome, "https://news.example/");
    app.end_turn();
    assert!(app.notice_hidden());
}

#[test]
fn a_tab_switch_hides_the_notice() {
    let app = App::with_tabs(2);
    crate::show_shield_notice(&app.chrome, "127.0.0.1");
    app.end_turn();
    assert!(!app.notice_hidden());
    let other = app.background_tab();
    app.handle(crate::ipc::IpcMessage::ActivateTab { id: other.to_string() });
    app.end_turn();
    assert!(app.notice_hidden());
}
