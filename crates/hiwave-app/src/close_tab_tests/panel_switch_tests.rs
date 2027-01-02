//! One toolbar panel at a time: opening another, or the menu, closes the one that was open. A
//! notice that comes by itself does not.

use super::*;

/// The panels open after each of `steps` ran in the chrome.
fn open_after(steps: &[&str]) -> String {
    let app = App::with_tabs(1);
    for step in steps {
        app.chrome.eval(step).expect("step");
        app.end_turn();
    }
    app.chrome.read(
        "['shieldPanel', 'historyPanel', 'downloadsPanel'].filter(function (id) { return !document.getElementById(id).classList.contains('hidden'); }) \
         .concat(document.getElementById('rightSidebar').classList.contains('collapsed') ? [] : ['rightSidebar']).join(' ')",
    )
}

const SHIELD: &str = "document.getElementById('shieldBtn').click()";
const MENU: &str = "document.getElementById('toolbarMenuBtn').click()";
const PANELS: [(&str, &str); 3] = [
    (SHIELD, "shieldPanel"),
    ("toggleHistoryPanel()", "historyPanel"),
    ("toggleDownloadsPanel()", "downloadsPanel"),
];

#[test]
fn opening_a_panel_closes_the_one_before() {
    for (first, was) in PANELS {
        for (second, is) in PANELS.into_iter().filter(|(open, _)| *open != first) {
            assert_eq!(open_after(&[first, second]), is, "{was}, then {is}");
        }
    }
}

#[test]
fn the_menu_closes_an_open_panel() {
    for (open, was) in PANELS {
        assert_eq!(
            open_after(&[open, MENU]),
            "rightSidebar",
            "{was}, then the menu"
        );
    }
}

/// A notice bar makes room in the chrome as a panel does, and nobody asked for it.
#[test]
fn a_notice_leaves_an_open_panel_alone() {
    let notices = [
        ("hiwaveChrome.showCookieNotice('held')", "cookieNotice"),
        ("hiwaveChrome.showCrashNotice('failed')", "crashNotice"),
    ];
    for (open, panel) in PANELS {
        for (show, bar) in notices {
            let shown = format!(
                "{show}; if (document.getElementById('{bar}').classList.contains('hidden')) throw new Error('no notice')"
            );
            assert_eq!(open_after(&[open, &shown]), panel, "{panel}, then {bar}");
        }
    }
}
