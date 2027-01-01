//! What a frame's document has of its site's data: the cookies of its own URL, and the Storage areas of its origin
//! under the page's site (docs/design/SITE_STORAGE.md). An `about:` document has those of the document it is in, and
//! one whose iframe has left the page has none.
//! Expected answers: Chrome 148's (tools/parity_oracle/frame_site_data_cases.json).

use super::*;
use rustkit_storage::Partition;
use std::cell::Cell;

/// The Storage areas a frame's document was given.
#[derive(Debug)]
pub(crate) struct FrameStorage {
    tab: u64,
    partition: Partition,
    /// The document that writes, for the `storage` events of the others: 0 until it has a view.
    document: Rc<Cell<u64>>,
}

impl FrameStorage {
    /// The document is the one of the view with this storage key, and hears the others' writes from here on.
    pub(crate) fn belongs_to(&self, document: u64) {
        self.document.set(document);
        web_storage::show_in(web_storage::Caller { tab: self.tab, document }, &self.partition);
    }
}

impl Engine {
    /// Whether a `storage` event waits for the document of view `id` or of a frame in it: one written after that
    /// document's turn began.
    pub(crate) fn storage_events_wait(&self, id: EngineViewId) -> bool {
        let (mut views, mut documents) = (vec![id], Vec::new());
        while let Some(id) = views.pop() {
            let Some(view) = self.views.get(&id) else { continue };
            documents.push(view.storage_key());
            views.extend(view.frames.values().map(|frame| frame.view));
        }
        web_storage::any_has_events(&documents)
    }

    /// Who asks for cookies in the document at `target` in an iframe of view `id`.
    fn cookies_inside(&self, id: EngineViewId, target: &Url) -> CookieSite {
        let mut above = self.frame_ancestry_urls(id);
        above.reverse();
        self.name_no_opaque(id, &mut above);
        CookieSite::of_documents(above.iter().map(Option::as_ref).chain([Some(target)]))
    }

    /// Give `child`, the document at `target` in an iframe of view `id`, its cookies and site data, before its first
    /// script. `None`: it keeps its own Storage maps, as a page with no origin does.
    pub(crate) fn share_site_data(&self, id: EngineViewId, child: &DomBindings, target: &Url) -> Option<FrameStorage> {
        if child.opaque() {
            let _ = child.set_web_storage(Box::new(|_, _, _, _| rustkit_js::JsValue::Undefined));
            return None;
        }
        let above = self.frame_ancestry_urls(id);
        let url = match target.scheme() {
            "about" => above.iter().flatten().find(|url| url.scheme() != "about")?.clone(),
            _ => target.clone(),
        };
        let place = child.place();
        if let Some(jar) = self.loader.cookie_jar() {
            let (read, read_url, write_url) = (jar.clone(), url.clone(), url.clone());
            let (reads, writes) = (place.clone(), place.clone());
            let scope = self.cookies_inside(id, target).scope(&url, &http::Method::GET);
            let reach = scope.clone();
            let given = child.set_cookie_access(
                Box::new(move || match reads.left() {
                    true => String::new(),
                    false => read.header_for(&read_url, true, reach.clone()).unwrap_or_default(),
                }),
                Box::new(move |value| {
                    if !writes.left() {
                        jar.set(&write_url, value, rustkit_http::CookieSource::Script, scope.clone());
                    }
                }),
            );
            if let Err(e) = given {
                debug!(error = %e, "frames: the frame has no document.cookie");
            }
        }
        let mut partition = Partition::new(above.last()?.as_ref()?, &url)?;
        // The page's own site below another one's document has areas and channels of its own there.
        let own = Partition::top_level(&url).is_some_and(|own| own.top_site == partition.top_site);
        if own && self.cookies_inside(id, target).in_foreign_place() {
            partition.top_site.push_str(" cross-site");
            child.set_foreign_place();
        }
        // `sessionStorage` is the tab's: the top page's key.
        let mut top = id;
        while let Some((up, _)) = self.views.iter().find(|(_, view)| view.frames.values().any(|frame| frame.view == top)) {
            top = *up;
        }
        let storage = FrameStorage { tab: self.views.get(&top)?.storage_key(), partition, document: Rc::default() };
        let (tab, partition, document, page_url) = (storage.tab, storage.partition.clone(), storage.document.clone(), target.to_string());
        let given = child.set_web_storage(Box::new(move |area, op, key, value| {
            if place.left() {
                return rustkit_js::JsValue::Undefined;
            }
            let caller = web_storage::Caller { tab, document: document.get() };
            storage_call(caller, &partition, &page_url, area, op, key, value)
        }));
        if let Err(e) = given {
            debug!(error = %e, "frames: the frame has no site data");
            return None;
        }
        Some(storage)
    }
}
