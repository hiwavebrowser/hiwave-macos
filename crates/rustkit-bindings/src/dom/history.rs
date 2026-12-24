//! What a page does to the tab's history, for the engine to pass on
//! (`DomBindings::take_history_changes`). The page's side is `web_history.js`.

use rustkit_js::{JsError, JsRuntime, JsValue};

use super::host::SharedDomHost;
use crate::{HistoryChange, HistoryEntry};

pub(super) fn install(runtime: &mut JsRuntime, host: &SharedDomHost) -> Result<(), JsError> {
    // `history(what, url, state)`: the page added ('push') or rewrote ('replace') an entry
    // of the tab's history, or went `what` entries along its own.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_history",
        3,
        Box::new(move |args| {
            let text = |i: usize| match args.get(i) {
                Some(JsValue::String(s)) => Some(s.clone()),
                _ => None,
            };
            let entry = HistoryEntry { url: text(1).unwrap_or_default(), state: text(2) };
            let change = match args.first() {
                Some(JsValue::Number(delta)) => HistoryChange::Moved(*delta as i32),
                Some(JsValue::String(what)) if what == "push" => HistoryChange::Push(entry),
                _ => HistoryChange::Replace(entry),
            };
            h.borrow_mut().history_changes.push(change);
            JsValue::Null
        }),
    )?;
    // `history_step(delta)`: `history.go()` to another document's entry.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_history_step",
        1,
        Box::new(move |args| {
            if let Some(JsValue::Number(delta)) = args.first() {
                h.borrow_mut().history_changes.push(HistoryChange::Step(*delta as i32));
            }
            JsValue::Null
        }),
    )?;
    // `navigate_withdraw()`: the addresses script asked for and the engine has not taken.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_navigate_withdraw",
        0,
        Box::new(move |_| {
            h.borrow_mut().withdraw_navigations();
            JsValue::Null
        }),
    )
}
