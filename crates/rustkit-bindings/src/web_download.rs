//! `<a download>`: the host side of a link that saves its URL instead of opening it. Script's
//! `link.click()` (web_history.js) and a person's click (the engine) both ask here; the engine takes the
//! requests (`DomBindings::take_download_requests`) and the embedder saves the files.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rustkit_js::{JsError, JsRuntime, JsValue, RealmId};
use tracing::info;
use url::Url;

use crate::dom::editing::EditContext;

/// The most files a page may have waiting for the embedder.
const MAX_WAITING: usize = 10;

/// A file the page asked to save ([`crate::DomBindings::take_download_requests`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadRequest {
    pub url: String,
    /// The `download` attribute: a name the page would like, not one to use as it is.
    pub name: String,
    /// What a `blob:` URL stood for when it was asked, and its type: a page revokes the URL right
    /// after the click. `None` for any other URL, and for a `blob:` with nothing behind it.
    pub blob: Option<(Vec<u8>, String)>,
}

/// Whether a link from `document` to `target` with a `download` attribute saves it: `blob:`, `data:`
/// and the document's own origin. Another origin's link is followed as if it had no attribute, so a
/// page cannot save someone else's answer under a name of its own (Chrome 148).
pub fn by_attribute(document: &Url, target: &Url) -> bool {
    match target.scheme() {
        "blob" | "data" => true,
        "http" | "https" => document.origin() == target.origin(),
        _ => false,
    }
}

type BlobReader = Box<dyn Fn(&str) -> Option<(Vec<u8>, String)>>;

/// The page's requests not yet taken.
#[derive(Clone)]
pub(crate) struct SharedDownloads(Rc<Downloads>);

struct Downloads {
    waiting: RefCell<Vec<DownloadRequest>>,
    /// The page saved a file on its own, with no person's click or key press since.
    saved_unasked: Cell<bool>,
    edit: Rc<EditContext>,
    blob: BlobReader,
}

impl SharedDownloads {
    pub(crate) fn take(&self) -> Vec<DownloadRequest> {
        self.0.waiting.take()
    }

    /// Queue the file. A page with no user activation gets one, as in Chrome, which asks the person
    /// before a second; there is no such question here, so the second is refused.
    pub(crate) fn request(&self, url: &str, name: &str) {
        let this = &self.0;
        let asked = this.edit.has_activation();
        if (!asked && this.saved_unasked.get()) || this.waiting.borrow().len() >= MAX_WAITING {
            info!("Download refused: the page already saved a file without the user");
            return;
        }
        this.saved_unasked.set(!asked);
        let blob = url.starts_with("blob:").then(|| (this.blob)(url)).flatten();
        this.waiting.borrow_mut().push(DownloadRequest { url: url.into(), name: name.into(), blob });
    }
}

/// `__rustkit_download_request(document, url, name)`: false when the link is to be followed instead.
pub(crate) fn install(runtime: &mut JsRuntime, realm: RealmId, edit: &Rc<EditContext>) -> Result<SharedDownloads, JsError> {
    let downloads = SharedDownloads(Rc::new(Downloads {
        waiting: RefCell::default(),
        saved_unasked: Cell::new(false),
        edit: Rc::clone(edit),
        blob: Box::new(runtime.blob_reader(realm)),
    }));
    let asked = downloads.clone();
    runtime.register_host_function(
        "__rustkit_download_request",
        3,
        Box::new(move |args| {
            let [JsValue::String(document), JsValue::String(url), JsValue::String(name)] = args else {
                return JsValue::Boolean(true);
            };
            let (Ok(from), Ok(to)) = (Url::parse(document), Url::parse(url)) else {
                return JsValue::Boolean(true);
            };
            if !by_attribute(&from, &to) {
                return JsValue::Boolean(false);
            }
            asked.request(url, name);
            JsValue::Boolean(true)
        }),
    )?;
    Ok(downloads)
}
