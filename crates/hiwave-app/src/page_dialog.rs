//! The page's alert, confirm and prompt as a native sheet on the view's
//! window (DIALOGS-ALERT-CONFIRM-PROMPT): the tab's page on the browser
//! window, a RustKit panel (Settings) on its own window. The page's script waits on the
//! content thread ([`rustkit_engine::PageEvent::Dialog`]); this side never
//! waits: the sheet is shown with `beginSheetModalForWindow:completionHandler:`,
//! its button is read on a later tick, and a dialog the page gave up on
//! (navigated, stopped, closed) is taken down.
//!
//! What the sheet says follows Chrome: "<host> says" ("This page says" for
//! an opaque origin, "An embedded page at <host> says" for a frame of
//! another origin), the message as plain text, OK (and Cancel for confirm
//! and prompt), and a text field with the default for prompt. Logs carry
//! the kind and lengths only, never the text.

use rustkit_engine::{DialogAnswer, DialogKind, DialogRequest};

/// The most of a message the sheet shows.
pub(crate) const MAX_MESSAGE_CHARS: usize = 2_000;

/// The sheet's title for a dialog from `origin` (as the engine gave it).
/// `embedded`: the dialog comes from a frame of another origin than the
/// tab's page, which Chrome names "An embedded page at <host> says".
pub(crate) fn title(origin: &str, embedded: bool) -> String {
    match url::Url::parse(origin).ok().and_then(|u| {
        let host = u.host_str()?.to_string();
        Some(match u.port() {
            Some(port) => format!("{host}:{port}"),
            None => host,
        })
    }) {
        Some(host) if embedded => format!("An embedded page at {host} says"),
        Some(host) => format!("{host} says"),
        None => "This page says".to_string(),
    }
}

/// Whether a dialog is from a frame of another origin than `page`, the
/// tab's page URL.
pub(crate) fn embedded(request: &DialogRequest, page: Option<&str>) -> bool {
    let page = page
        .and_then(|page| url::Url::parse(page).ok())
        .map(|page| page.origin().ascii_serialization());
    request.frame && page.as_deref() != Some(request.origin.as_str())
}

/// The checkbox Chrome offered against a page that keeps showing dialogs.
pub(crate) const SUPPRESS_LABEL: &str = "Don't allow this page to show more dialogs";

/// One view's dialogs on its current page (#1838 R2): from the second
/// dialog the sheet offers [`SUPPRESS_LABEL`]; once checked, the page's
/// further dialogs are cancelled at once without a sheet, until the view
/// is on another page. A `for (;;) alert(1)` then costs the user two
/// clicks, not the window.
#[derive(Debug, Default)]
pub(crate) struct PageDialogs {
    page: Option<String>,
    shown: u32,
    suppressed: bool,
}

impl PageDialogs {
    /// Start over if the view is on another page than last time.
    pub(crate) fn on_page(&mut self, page: Option<&str>) {
        if self.page.as_deref() != page {
            *self = PageDialogs {
                page: page.map(str::to_string),
                ..PageDialogs::default()
            };
        }
    }

    /// Whether the page's dialogs are cancelled without a sheet.
    pub(crate) fn suppressed(&self) -> bool {
        self.suppressed
    }

    /// A sheet is shown; whether it offers the checkbox.
    pub(crate) fn note_shown(&mut self) -> bool {
        self.shown += 1;
        self.shown > 1
    }

    /// The user checked the box.
    pub(crate) fn suppress(&mut self) {
        self.suppressed = true;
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

/// The question before a page is left, if `kind` is one: its title and the button that leaves. The page chose to
/// ask; the words are the browser's, as in Chrome.
pub(crate) fn leave_texts(kind: DialogKind) -> Option<(&'static str, &'static str)> {
    match kind {
        DialogKind::Leave => Some(("Leave site?", "Leave")),
        DialogKind::Reload => Some(("Reload site?", "Reload")),
        _ => None,
    }
}

/// What the sheet says: its title, its message, its OK button and its
/// Cancel button, if any.
pub(crate) fn texts(
    request: &DialogRequest,
    embedded: bool,
) -> (String, String, &'static str, Option<&'static str>) {
    if let Some((title, ok)) = leave_texts(request.kind) {
        return (title.into(), "Changes you made may not be saved.".into(), ok, Some("Cancel"));
    }
    (
        title(&request.origin, embedded),
        shown_message(&request.message),
        "OK",
        has_cancel(request.kind).then_some("Cancel"),
    )
}

/// The page's answer for the sheet's button (`first`: OK) and, for a
/// prompt, its field's text.
pub(crate) fn answer(kind: DialogKind, first: bool, field: Option<String>) -> DialogAnswer {
    match (kind, first) {
        (DialogKind::Alert, _) => DialogAnswer::Accept,
        (_, false) => DialogAnswer::Dismiss,
        (DialogKind::Prompt, true) => DialogAnswer::AcceptWith(field.unwrap_or_default()),
        (DialogKind::Confirm | DialogKind::Leave | DialogKind::Reload, true) => DialogAnswer::Accept,
    }
}

#[cfg(target_os = "macos")]
pub(crate) use sheet::{pump, shows};

#[cfg(target_os = "macos")]
// objc 0.2's `msg_send!` tests `feature = "cargo-clippy"`, which this
// toolchain no longer knows (as in rustkit-viewhost's macos_accessibility.rs).
#[allow(unexpected_cfgs)]
mod sheet {
    use super::*;
    use crate::webview::IWebContent as _;
    use crate::webview_rustkit::RustKitView;
    use cocoa::base::{id, nil};
    use cocoa::foundation::{NSPoint, NSRect, NSSize, NSString};
    use objc::{class, msg_send, sel, sel_impl};
    use rustkit_engine::DialogReply;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;
    use tracing::info;

    /// `NSAlertFirstButtonReturn`.
    const FIRST_BUTTON: isize = 1000;
    /// `NSControlStateValueOn`.
    const CHECKED: isize = 1;

    /// A sheet on a window. The alert (+1 from `new`) is held until its
    /// completion handler has run, answered or ended, so AppKit never calls
    /// into a released alert.
    struct Shown {
        /// The host view of the RustKit view whose page asked.
        host: isize,
        kind: DialogKind,
        reply: DialogReply,
        alert: id,
        field: Option<id>,
        checkbox: bool,
        response: Rc<Cell<Option<isize>>>,
        /// `endSheet:` was sent: the page gave up on it.
        ended: bool,
    }

    thread_local! {
        static SHOWN: RefCell<Vec<Shown>> = const { RefCell::new(Vec::new()) };
        static PAGES: RefCell<HashMap<isize, PageDialogs>> = RefCell::new(HashMap::new());
    }

    /// An NSString the autorelease pool of this event-loop turn frees.
    fn ns(text: &str) -> id {
        // SAFETY: main thread, inside the event loop's autorelease pool;
        // `init_str` returns +1, balanced by the autorelease.
        unsafe {
            let string = NSString::alloc(nil).init_str(text);
            msg_send![string, autorelease]
        }
    }

    fn read_string(value: id) -> String {
        // SAFETY: `value` is an NSString or nil.
        unsafe {
            if value == nil {
                return String::new();
            }
            let utf8: *const std::os::raw::c_char = msg_send![value, UTF8String];
            if utf8.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(utf8)
                    .to_string_lossy()
                    .into_owned()
            }
        }
    }

    /// Once a tick, on the window thread, for each RustKit view that has a
    /// window (the tab's page and the panels: Settings asks `confirm()`):
    /// finish every shown sheet (answered, or its page gave up on it: a
    /// closed tab's too), then show `view`'s next dialog on `view`'s own
    /// window. `wake` posts a loop turn when a sheet is answered.
    pub(crate) fn pump(view: &RustKitView, wake: &std::sync::Arc<dyn Fn() + Send + Sync>) {
        finish();
        let host = view.host_view();
        if SHOWN.with(|shown| shown.borrow().iter().any(|s| s.host == host)) {
            return;
        }
        let Some((request, reply)) = view.take_dialog() else {
            return;
        };
        let page = view.get_url().map(|url| url.to_string());
        // The page's silenced dialogs do not silence the browser's own question.
        let leaving = leave_texts(request.kind).is_some();
        let checkbox = if leaving { Some(false) } else { PAGES.with(|pages| {
            let mut pages = pages.borrow_mut();
            let dialogs = pages.entry(host).or_default();
            dialogs.on_page(page.as_deref());
            (!dialogs.suppressed()).then(|| dialogs.note_shown())
        }) };
        let Some(checkbox) = checkbox else {
            info!(kind = ?request.kind, "Dialog cancelled: the user stopped this page's dialogs");
            reply.answer(DialogAnswer::Dismiss);
            return;
        };
        let embedded = embedded(&request, page.as_deref());
        // SAFETY: main thread; the view's host view is alive.
        match unsafe { show(host, &request, embedded, checkbox, wake) } {
            Some((alert, field, response)) => SHOWN.with(|shown| {
                shown.borrow_mut().push(Shown {
                    host,
                    kind: request.kind,
                    reply,
                    alert,
                    field,
                    checkbox,
                    response,
                    ended: false,
                })
            }),
            None if leaving => reply.answer(DialogAnswer::Accept),
            None => reply.answer(DialogAnswer::Dismiss),
        }
    }

    /// Whether a dialog of `view`'s page is on the screen.
    pub(crate) fn shows(view: &RustKitView) -> bool {
        let host = view.host_view();
        SHOWN.with(|shown| shown.borrow().iter().any(|s| s.host == host))
    }

    fn finish() {
        SHOWN.with(|shown| {
            shown.borrow_mut().retain_mut(|s| {
                if let Some(code) = s.response.get() {
                    if !s.ended {
                        // SAFETY: the alert and its accessory field are alive until the release below.
                        let text = s
                            .field
                            .map(|field| read_string(unsafe { msg_send![field, stringValue] }));
                        let stop = s.checkbox
                            && unsafe {
                                let button: id = msg_send![s.alert, suppressionButton];
                                let state: isize = msg_send![button, state];
                                state == CHECKED
                            };
                        if stop {
                            PAGES.with(|pages| {
                                pages.borrow_mut().entry(s.host).or_default().suppress()
                            });
                        }
                        info!(kind = ?s.kind, ok = code == FIRST_BUTTON, stop, "Dialog answered");
                        s.reply.answer(answer(s.kind, code == FIRST_BUTTON, text));
                    }
                    // SAFETY: balanced with `new` in `show`; the completion handler has run.
                    unsafe {
                        let _: () = msg_send![s.alert, release];
                    }
                    return false;
                }
                if s.reply.abandoned() && !s.ended {
                    info!(kind = ?s.kind, "Dialog taken down: the page stopped waiting");
                    s.ended = true;
                    // SAFETY: the alert is ours and its window is a sheet on a browser window.
                    unsafe {
                        let sheet: id = msg_send![s.alert, window];
                        let parent: id = msg_send![sheet, sheetParent];
                        if parent != nil {
                            let _: () = msg_send![parent, endSheet: sheet];
                        }
                    }
                }
                true
            })
        });
    }

    /// Build the alert and begin it as a sheet on `host`'s window.
    ///
    /// # Safety
    /// Main thread only; `host` is a live NSView.
    unsafe fn show(
        host: isize,
        request: &DialogRequest,
        embedded: bool,
        checkbox: bool,
        wake: &std::sync::Arc<dyn Fn() + Send + Sync>,
    ) -> Option<(id, Option<id>, Rc<Cell<Option<isize>>>)> {
        let host = host as id;
        if host == nil {
            return None;
        }
        let window: id = msg_send![host, window];
        if window == nil {
            info!(kind = ?request.kind, "Dialog not shown: the view has no window");
            return None;
        }
        let (title, message, ok, cancel) = texts(request, embedded);
        let alert: id = msg_send![class!(NSAlert), new];
        let _: () = msg_send![alert, setMessageText: ns(&title)];
        let _: () = msg_send![alert, setInformativeText: ns(&message)];
        let _: id = msg_send![alert, addButtonWithTitle: ns(ok)];
        if let Some(cancel) = cancel {
            let _: id = msg_send![alert, addButtonWithTitle: ns(cancel)];
        }
        if checkbox {
            let _: () = msg_send![alert, setShowsSuppressionButton: true];
            let button: id = msg_send![alert, suppressionButton];
            let _: () = msg_send![button, setTitle: ns(SUPPRESS_LABEL)];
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
        info!(kind = ?request.kind, message_len = request.message.len(), frame = request.frame, embedded, checkbox, "Dialog shown");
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
        assert_eq!(title("https://example.com", false), "example.com says");
        assert_eq!(title("http://127.0.0.1:8000", false), "127.0.0.1:8000 says");
        assert_eq!(title("null", false), "This page says");
    }

    #[test]
    fn the_question_before_leaving_is_in_the_browsers_words() {
        let request = |kind| DialogRequest { kind, message: "mine".into(), default: String::new(), origin: "https://a.test".into(), frame: false };
        let (title, message, ok, cancel) = texts(&request(DialogKind::Leave), false);
        assert_eq!((title.as_str(), message.as_str(), ok, cancel), ("Leave site?", "Changes you made may not be saved.", "Leave", Some("Cancel")));
        assert_eq!(texts(&request(DialogKind::Reload), false).0, "Reload site?");
        assert_eq!(answer(DialogKind::Leave, true, None), DialogAnswer::Accept);
        assert_eq!(answer(DialogKind::Reload, false, None), DialogAnswer::Dismiss);
    }

    /// #1838 R2: Chrome names a frame of another origin "An embedded page
    /// at <host> says"; a same-origin frame is the page's own host.
    #[test]
    fn an_embedded_pages_dialog_says_so() {
        assert_eq!(
            title("https://ads.example", true),
            "An embedded page at ads.example says"
        );
        let request = |origin: &str, frame: bool| DialogRequest {
            kind: DialogKind::Alert,
            message: String::new(),
            default: String::new(),
            origin: origin.to_string(),
            frame,
        };
        let page = Some("https://news.example/a?b=1");
        assert!(embedded(&request("https://ads.example", true), page));
        assert!(!embedded(&request("https://news.example", true), page));
        assert!(!embedded(&request("https://news.example", false), page));
        assert_eq!(
            texts(&request("https://ads.example", true), true).0,
            "An embedded page at ads.example says"
        );
    }

    /// #1838 R2: a page that keeps showing dialogs gets the checkbox from
    /// its second; checked, its dialogs stop until the view is on another
    /// page.
    #[test]
    fn a_page_that_keeps_asking_can_be_stopped() {
        let mut dialogs = PageDialogs::default();
        dialogs.on_page(Some("https://loop.example/"));
        assert!(!dialogs.note_shown(), "the first dialog has no checkbox");
        dialogs.on_page(Some("https://loop.example/"));
        assert!(dialogs.note_shown(), "the second has");
        dialogs.suppress();
        dialogs.on_page(Some("https://loop.example/"));
        assert!(dialogs.suppressed());
        dialogs.on_page(Some("https://other.example/"));
        assert!(!dialogs.suppressed(), "another page starts over");
        assert!(!dialogs.note_shown());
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
