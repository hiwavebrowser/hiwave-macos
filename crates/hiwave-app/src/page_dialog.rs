//! The page's alert, confirm and prompt as a native sheet on the browser
//! window (DIALOGS-ALERT-CONFIRM-PROMPT). The page's script waits on the
//! content thread ([`rustkit_engine::PageEvent::Dialog`]); this side never
//! waits: the sheet is shown with `beginSheetModalForWindow:completionHandler:`,
//! its button is read on a later tick, and a dialog the page gave up on
//! (navigated, stopped, closed) is taken down.
//!
//! What the sheet says follows Chrome: "<host> says" ("This page says" for
//! an opaque origin), the message as plain text, OK (and Cancel for confirm
//! and prompt), and a text field with the default for prompt. Logs carry
//! the kind and lengths only, never the text.

use rustkit_engine::{DialogAnswer, DialogKind, DialogRequest};

/// The most of a message the sheet shows.
pub(crate) const MAX_MESSAGE_CHARS: usize = 2_000;

/// The sheet's title for a dialog from `origin` (as the engine gave it).
pub(crate) fn title(origin: &str) -> String {
    match url::Url::parse(origin).ok().and_then(|u| {
        let host = u.host_str()?.to_string();
        Some(match u.port() {
            Some(port) => format!("{host}:{port}"),
            None => host,
        })
    }) {
        Some(host) => format!("{host} says"),
        None => "This page says".to_string(),
    }
}

/// The message as the sheet shows it: at most [`MAX_MESSAGE_CHARS`].
pub(crate) fn shown_message(message: &str) -> String {
    message.chars().take(MAX_MESSAGE_CHARS).collect()
}

/// Whether the sheet has a Cancel button.
pub(crate) fn has_cancel(kind: DialogKind) -> bool {
    kind != DialogKind::Alert
}

/// The page's answer for the sheet's button (`first`: OK) and, for a
/// prompt, its field's text.
pub(crate) fn answer(kind: DialogKind, first: bool, field: Option<String>) -> DialogAnswer {
    match (kind, first) {
        (DialogKind::Alert, _) => DialogAnswer::Accept,
        (_, false) => DialogAnswer::Dismiss,
        (DialogKind::Prompt, true) => DialogAnswer::AcceptWith(field.unwrap_or_default()),
        (DialogKind::Confirm, true) => DialogAnswer::Accept,
    }
}

#[cfg(all(target_os = "macos", feature = "rustkit"))]
pub(crate) use sheet::pump;

#[cfg(all(target_os = "macos", feature = "rustkit"))]
mod sheet {
    use super::*;
    use crate::webview_rustkit::RustKitView;
    use cocoa::base::{id, nil};
    use cocoa::foundation::{NSPoint, NSRect, NSSize, NSString};
    use objc::{class, msg_send, sel, sel_impl};
    use rustkit_engine::DialogReply;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use tracing::info;

    /// `NSAlertFirstButtonReturn`.
    const FIRST_BUTTON: isize = 1000;

    struct Shown {
        kind: DialogKind,
        reply: DialogReply,
        alert: id,
        field: Option<id>,
        response: Rc<Cell<Option<isize>>>,
    }

    thread_local! {
        static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    }

    fn ns(text: &str) -> id {
        // SAFETY: a new autoreleased NSString on the main thread.
        unsafe { NSString::alloc(nil).init_str(text) }
    }

    /// Once a tick, on the window thread: finish the shown sheet (answered,
    /// or the page gave up on it), else show the view's next dialog.
    /// `wake` posts a loop turn when the sheet is answered.
    pub(crate) fn pump(view: &RustKitView, wake: &std::sync::Arc<dyn Fn() + Send + Sync>) {
        SHOWN.with(|shown| {
            let mut shown = shown.borrow_mut();
            if let Some(s) = shown.as_ref() {
                if s.reply.abandoned() {
                    info!(kind = ?s.kind, "Dialog taken down: the page stopped waiting");
                    // SAFETY: the alert is ours and its window is a sheet on the browser window.
                    unsafe {
                        let sheet: id = msg_send![s.alert, window];
                        let parent: id = msg_send![sheet, sheetParent];
                        if parent != nil {
                            let _: () = msg_send![parent, endSheet: sheet];
                        }
                    }
                } else if let Some(code) = s.response.get() {
                    // SAFETY: the field is the alert's accessory view, alive while the alert is.
                    let text = s.field.map(|field| unsafe {
                        let value: id = msg_send![field, stringValue];
                        let utf8: *const std::os::raw::c_char = msg_send![value, UTF8String];
                        if utf8.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(utf8)
                                .to_string_lossy()
                                .into_owned()
                        }
                    });
                    let answer = answer(s.kind, code == FIRST_BUTTON, text);
                    info!(kind = ?s.kind, ok = code == FIRST_BUTTON, "Dialog answered");
                    s.reply.answer(answer);
                } else {
                    return;
                }
                if let Some(s) = shown.take() {
                    // SAFETY: balanced with `new` in `show`.
                    unsafe {
                        let _: () = msg_send![s.alert, release];
                    }
                }
            }
            if let Some((request, reply)) = view.take_dialog() {
                match unsafe { show(view, &request, wake) } {
                    Some((alert, field, response)) => {
                        *shown = Some(Shown {
                            kind: request.kind,
                            reply,
                            alert,
                            field,
                            response,
                        });
                    }
                    None => reply.answer(DialogAnswer::Dismiss),
                }
            }
        });
    }

    /// Build the alert and begin it as a sheet on the view's window.
    ///
    /// # Safety
    /// Main thread only; `view`'s host view is in a window.
    unsafe fn show(
        view: &RustKitView,
        request: &DialogRequest,
        wake: &std::sync::Arc<dyn Fn() + Send + Sync>,
    ) -> Option<(id, Option<id>, Rc<Cell<Option<isize>>>)> {
        let host = view.host_view() as id;
        let window: id = msg_send![host, window];
        if window == nil {
            info!(kind = ?request.kind, "Dialog not shown: the view has no window");
            return None;
        }
        let alert: id = msg_send![class!(NSAlert), new];
        let _: () = msg_send![alert, setMessageText: ns(&title(&request.origin))];
        let _: () = msg_send![alert, setInformativeText: ns(&shown_message(&request.message))];
        let _: id = msg_send![alert, addButtonWithTitle: ns("OK")];
        if has_cancel(request.kind) {
            let _: id = msg_send![alert, addButtonWithTitle: ns("Cancel")];
        }
        let field = (request.kind == DialogKind::Prompt).then(|| {
            let field: id = msg_send![class!(NSTextField), alloc];
            let field: id = msg_send![field, initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 24.0))];
            let _: () = msg_send![field, setStringValue: ns(&request.default)];
            let _: () = msg_send![alert, setAccessoryView: field];
            let _: () = msg_send![field, autorelease];
            field
        });
        let response = Rc::new(Cell::new(None));
        let answered = response.clone();
        let wake = wake.clone();
        let handler = block::ConcreteBlock::new(move |code: isize| {
            answered.set(Some(code));
            wake();
        })
        .copy();
        let _: () = msg_send![alert, beginSheetModalForWindow: window completionHandler: &*handler];
        if let Some(field) = field {
            let sheet: id = msg_send![alert, window];
            let _: bool = msg_send![sheet, makeFirstResponder: field];
        }
        info!(kind = ?request.kind, message_len = request.message.len(), frame = request.frame, "Dialog shown");
        Some((alert, field, response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chrome's title: the host (with a port) "says"; an opaque origin is
    /// "This page".
    #[test]
    fn the_title_names_the_host() {
        assert_eq!(title("https://example.com"), "example.com says");
        assert_eq!(title("http://127.0.0.1:8000"), "127.0.0.1:8000 says");
        assert_eq!(title("null"), "This page says");
    }

    #[test]
    fn a_long_message_is_cut() {
        assert_eq!(
            shown_message(&"é".repeat(5_000)).chars().count(),
            MAX_MESSAGE_CHARS
        );
        assert_eq!(shown_message("short"), "short");
    }

    /// The buttons: OK on an alert accepts; Cancel cancels a confirm or a
    /// prompt; OK on a prompt gives its field's text.
    #[test]
    fn the_buttons_answer_as_in_chrome() {
        assert!(!has_cancel(DialogKind::Alert));
        assert!(has_cancel(DialogKind::Confirm) && has_cancel(DialogKind::Prompt));
        assert_eq!(answer(DialogKind::Alert, true, None), DialogAnswer::Accept);
        assert_eq!(
            answer(DialogKind::Confirm, true, None),
            DialogAnswer::Accept
        );
        assert_eq!(
            answer(DialogKind::Confirm, false, None),
            DialogAnswer::Dismiss
        );
        assert_eq!(
            answer(DialogKind::Prompt, true, Some("hi".into())),
            DialogAnswer::AcceptWith("hi".into())
        );
        assert_eq!(
            answer(DialogKind::Prompt, false, Some("hi".into())),
            DialogAnswer::Dismiss
        );
    }
}
