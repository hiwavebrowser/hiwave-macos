//! WINDOW-CLOSE: `window.close()` closes the page's tab only where Chrome 148 lets it
//! (`tools/parity_oracle/window_close_cases.json`): a tab a page opened, or one whose history
//! has a single entry. Otherwise nothing changes and the console says why.

use super::*;
use std::sync::{Arc, Mutex};

const REFUSED: &str = "Scripts may close only the windows that were opened by them.";

/// A page with `rights`, and the console lines it said. Its script replaces `console.warn`
/// (`warned`): the close lines go to the console as it was installed, not to the page's.
struct Page {
    bindings: DomBindings,
    said: Arc<Mutex<Vec<String>>>,
}

impl std::ops::Deref for Page {
    type Target = DomBindings;
    fn deref(&self) -> &DomBindings {
        &self.bindings
    }
}

fn page(rights: CloseRights) -> Page {
    let bindings = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let said = Arc::new(Mutex::new(Vec::new()));
    let to = said.clone();
    bindings.set_console_handler(Box::new(move |_, line, _, _| to.lock().unwrap().push(line.to_string())));
    bindings.set_document(Rc::new(Document::parse_html("<!doctype html><p>page</p>").unwrap())).unwrap();
    bindings.set_location(&Url::parse("https://site.test/").unwrap()).unwrap();
    bindings.set_close_rights(rights);
    bindings.evaluate("var warned = []; console.warn = function (m) { warned.push(String(m)); };").unwrap();
    Page { bindings, said }
}

/// The console lines since the last call; the page's own `console.warn` heard none of them.
fn said(page: &Page) -> String {
    page.flush_console();
    assert!(matches!(page.evaluate("warned.join('|')").unwrap(), JsValue::String(s) if s.is_empty()), "the page's warn");
    std::mem::take(&mut *page.said.lock().unwrap()).join("|")
}

/// `window.closed` straight after `close()`, and what the console was told.
fn close(page: &Page, before: &str) -> (bool, String) {
    let closed = page.evaluate(&format!("{before} window.close(); window.closed")).unwrap();
    (matches!(closed, JsValue::Boolean(true)), said(page))
}

#[test]
fn a_tab_a_page_opened_closes_however_long_its_history() {
    for before in ["", "history.pushState(1, '', '/two');"] {
        let b = page(CloseRights { opened_by_page: true, one_document: false });
        assert_eq!(close(&b, before), (true, String::new()), "{before:?}");
        assert!(b.take_close_request(), "{before:?}: the tab is asked to close");
        assert!(!b.take_close_request(), "{before:?}: once");
    }
}

#[test]
fn a_tab_the_person_opened_closes_only_with_one_entry() {
    let one = page(CloseRights { opened_by_page: false, one_document: true });
    assert_eq!(close(&one, ""), (true, String::new()), "one entry");
    assert!(one.take_close_request());

    // A second entry, of this document's own or another's: the tab stays and the console says why.
    for (rights, before) in [
        (CloseRights { opened_by_page: false, one_document: true }, "history.pushState(1, '', '/two');"),
        (CloseRights { opened_by_page: false, one_document: false }, ""),
    ] {
        let b = page(rights);
        assert_eq!(close(&b, before), (false, REFUSED.to_string()), "{rights:?} {before:?}");
        assert!(!b.take_close_request(), "{rights:?} {before:?}: not asked");
    }
}

#[test]
fn a_second_close_asks_nothing_more() {
    let b = page(CloseRights { opened_by_page: true, one_document: true });
    assert_eq!(close(&b, "window.close();"), (true, String::new()));
    assert!(b.take_close_request());
    assert!(!b.take_close_request());
}

/// The embedder keeps the tab after all (a window's last tab): `closed` is false again, and the
/// page may ask again.
#[test]
fn a_refused_close_leaves_the_page_open() {
    let b = page(CloseRights { opened_by_page: true, one_document: true });
    assert_eq!(close(&b, ""), (true, String::new()));
    assert!(b.take_close_request());
    b.close_refused("kept").unwrap();
    assert!(matches!(b.evaluate("window.closed").unwrap(), JsValue::Boolean(false)));
    assert_eq!(said(&b), "kept");
    assert_eq!(close(&b, ""), (true, String::new()));
    assert!(b.take_close_request(), "asked again");
}

/// Chrome 148: `closed` is the window's own getter, which a page's `var closed` does not
/// replace and a strict assignment throws on.
#[test]
fn a_pages_own_closed_does_not_replace_the_windows() {
    let b = page(CloseRights::default());
    let got = b
        .evaluate(
            "var closed = 5; var d = Object.getOwnPropertyDescriptor(window, 'closed'); \
             [closed, typeof d.get, typeof d.set, d.configurable, d.enumerable, \
              (function () { 'use strict'; try { window.closed = 1; return 'no throw'; } catch (e) { return e.name; } })()].join()",
        )
        .unwrap();
    assert!(matches!(&got, JsValue::String(s) if s == "false,function,undefined,true,true,TypeError"), "{got:?}");
}
