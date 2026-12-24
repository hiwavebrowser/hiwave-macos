//! `<a download>`: the host side of a link that saves its URL instead of opening it. Script's
//! `link.click()` (web_history.js) and a person's click (the engine) both ask here; the engine takes the
//! requests (`DomBindings::take_download_requests`) and the embedder saves the files.

use std::cell::RefCell;
use std::rc::Rc;

use rustkit_js::{JsError, JsRuntime, JsValue, RealmId};
use url::Url;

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
    /// The document's URL as the engine gave it, not as the page's script reads it.
    document: RefCell<Url>,
    blob: BlobReader,
}

impl SharedDownloads {
    pub(crate) fn take(&self) -> Vec<DownloadRequest> {
        self.0.waiting.take()
    }

    /// Queue the file. How many a page may save is the engine's to say.
    pub(crate) fn request(&self, url: &str, name: &str) {
        let this = &self.0;
        if this.waiting.borrow().len() >= MAX_WAITING {
            return;
        }
        let blob = url.starts_with("blob:").then(|| (this.blob)(url)).flatten();
        this.waiting.borrow_mut().push(DownloadRequest { url: url.into(), name: name.into(), blob });
    }

    pub(crate) fn set_document(&self, url: &Url) {
        self.0.document.replace(url.clone());
    }
}

/// `__rustkit_download_request(url, name)`: false when the link is to be followed instead.
pub(crate) fn install(runtime: &mut JsRuntime, realm: RealmId) -> Result<SharedDownloads, JsError> {
    let blobs = runtime.blob_urls(realm);
    let downloads = SharedDownloads(Rc::new(Downloads {
        waiting: RefCell::default(),
        document: RefCell::new(Url::parse("about:blank").expect("about:blank")),
        blob: Box::new(move |url| blobs.record(url)),
    }));
    let asked = downloads.clone();
    runtime.register_host_function(
        "__rustkit_download_request",
        2,
        Box::new(move |args| {
            let [JsValue::String(url), JsValue::String(name)] = args else {
                return JsValue::Boolean(true);
            };
            let Ok(to) = Url::parse(url) else { return JsValue::Boolean(true) };
            if !by_attribute(&asked.0.document.borrow(), &to) {
                return JsValue::Boolean(false);
            }
            asked.request(url, name);
            JsValue::Boolean(true)
        }),
    )?;
    Ok(downloads)
}
