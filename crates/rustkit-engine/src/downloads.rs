//! Files a page saves instead of showing: a link with `download`, and a navigation answered with an
//! attachment or a type there is no page for. The engine says what is to be saved
//! ([`Engine::take_downloads`]); the embedder says where ([`PageDownload::start`]).

use std::sync::Arc;

use http::{HeaderMap, HeaderValue};
use rustkit_net::download::{self, DownloadId, DownloadJob, DownloadSource, OnDownloadEvent};

use super::*;

/// A file a page asked to save. It holds the page's network (its cookies, the shield), so it can
/// still be fetched when the page is gone.
#[derive(Clone)]
pub struct PageDownload {
    job: DownloadJob,
    loader: Arc<ResourceLoader>,
    /// The URL whose navigation this answered; `None` for a `download` link.
    navigation: Option<Url>,
    /// The view had no page when it was answered.
    no_page: bool,
    by_user: bool,
}

/// Who asked for the next load of a URL, as the embedder knows it ([`Engine::load_asked_by`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskedBy {
    /// The person: a typed address, the shelf, the tab they opened a link in.
    User,
    /// A `download` link that led to another origin and is followed instead. It counted as a file already.
    Link { by_user: bool },
}

impl std::fmt::Debug for PageDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PageDownload({})", rustkit_net::origin_for_log(&self.job.url))
    }
}

impl PageDownload {
    /// The URL the page was asked to go to when it was answered with this file.
    pub fn navigation(&self) -> Option<&Url> {
        self.navigation.as_ref()
    }

    /// Whether it came where a tab's page should have: the tab has nothing to show.
    pub fn leaves_no_page(&self) -> bool {
        self.no_page
    }

    /// Whether the person's click or key press asked for it, not the page alone.
    pub fn by_user(&self) -> bool {
        self.by_user
    }

    /// Save it into `dir`, on a thread of its own that calls `on_event`.
    pub fn start(self, dir: std::path::PathBuf, on_event: OnDownloadEvent) -> DownloadId {
        download::start(self.loader, self.job, dir, on_event)
    }
}

/// How many files a tab saves for one click or key press, and with none.
const PER_ACTIVATION: u32 = 10;
const UNASKED: u32 = 1;

impl Engine {
    /// Say who asked for `url`, right before it is loaded. A load nobody spoke for is the page's.
    pub fn load_asked_by(&self, id: EngineViewId, url: &Url, by: AskedBy) {
        if let Some(view) = self.views.get(&id) {
            view.asked_by.replace(Some((url.clone(), by)));
        }
    }

    /// Whether the tab may save one more file. Without the person a page gets one, as in Chrome, which then
    /// asks; there is no such question here, so the next is refused. Counted for the tab, whether a
    /// link or a navigation leads to the file, and across the documents it loads.
    pub(crate) fn may_save(&self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get(&id) else { return false };
        let (active, last) = view.live_bindings().map_or((false, 0), |b| (b.has_transient_activation(), b.last_activation()));
        let (since, saved) = view.saved_since.get();
        // A later activation than the one counted from starts the count again.
        let (since, saved) = if last > since { (last, 0) } else { (since, saved) };
        let may = saved < if active { PER_ACTIVATION } else { UNASKED };
        view.saved_since.set((since, saved + u32::from(may)));
        if !may {
            info!(?id, "Download refused: the page saved files without the user");
        }
        may
    }

    /// The files the page asked to save since the last call, oldest first.
    pub fn take_downloads(&mut self, id: EngineViewId) -> Vec<PageDownload> {
        let Some(view) = self.views.get(&id) else {
            return Vec::new();
        };
        let mut jobs: Vec<_> = view.downloads.take().into_iter().map(|(asked, job)| (Some(asked), job)).collect();
        let no_page = view.document.is_none();
        let mut by_user = false;
        let asked = view.live_bindings().map(|b| b.take_download_requests()).unwrap_or_default();
        if !asked.is_empty() {
            let from = self.subresource_referrer(id);
            by_user = self.views[&id].live_bindings().is_some_and(|b| b.has_transient_activation());
            let allowed: Vec<_> = asked.into_iter().filter(|_| self.may_save(id)).collect();
            jobs.extend(allowed.into_iter().filter_map(|request| Some((None, link_job(request, &from)?))));
        }
        jobs.into_iter().map(|(navigation, job)| PageDownload {
            no_page: no_page && navigation.is_some(),
            job,
            loader: Arc::clone(&self.loader),
            navigation,
            by_user,
        }).collect()
    }

    /// Save what a navigation was answered with. The page stays (as for a 204). `by`: who asked, when
    /// it was not the page: such a file is not one of those the page may save.
    pub(crate) fn save_navigation(&mut self, id: EngineViewId, asked: Url, job: DownloadJob, by: Option<AskedBy>) {
        if by.is_none() && !self.may_save(id) {
            if let Some(view) = self.views.get_mut(&id) {
                let _ = view.navigation.fail_navigation("a download the user did not ask for".into());
            }
            return;
        }
        info!(?id, url = %rustkit_net::origin_for_log(&job.url), "Navigation answered with a file to save; the page stays");
        if let Some(view) = self.views.get_mut(&id) {
            view.downloads.borrow_mut().push((asked, job));
            let _ = view.navigation.fail_navigation("a download".into());
        }
    }

    /// The `download` attribute of the link at a VIEWPORT point.
    pub(crate) fn download_name_at_point(&self, id: EngineViewId, viewport_x: f32, viewport_y: f32) -> Option<String> {
        let raw = self.element_at_point(id, viewport_x, viewport_y)?;
        self.element_chain(id, raw).into_iter().find_map(|n| {
            let node = self.node(id, n)?;
            let tag = node.tag_name()?;
            let link = (tag.eq_ignore_ascii_case("a") || tag.eq_ignore_ascii_case("area")) && node.get_attribute("href").is_some();
            link.then(|| node.get_attribute("download").map(str::to_string))
        })?
    }
}

/// What a link with `download` saves.
fn link_job(request: rustkit_bindings::DownloadRequest, from: &SubresourceReferrer) -> Option<DownloadJob> {
    let mut url = Url::parse(&request.url).ok()?;
    let mut headers = HeaderMap::new();
    let mut in_hand = |bytes: Vec<u8>, content_type: &str| {
        if let Ok(value) = HeaderValue::from_str(content_type) {
            headers.insert(http::header::CONTENT_TYPE, value);
        }
        DownloadSource::Bytes(bytes.into())
    };
    let source = match (url.scheme(), request.blob) {
        (_, Some((bytes, content_type))) => in_hand(bytes, &content_type),
        ("blob", None) => DownloadSource::Nothing("the page took the file back before it was saved"),
        ("data", None) => match rustkit_net::decode_data_url(url.as_str()) {
            Ok((content_type, bytes)) => {
                // The bytes are in hand; the list and the log do not need them again in the URL.
                url = Url::parse("data:").ok()?;
                in_hand(bytes, &content_type)
            }
            Err(_) => DownloadSource::Nothing("the data: URL could not be read"),
        },
        _ => {
            // Chrome 148 sends `Sec-Fetch-Dest: empty` with `Sec-Fetch-Mode: navigate`.
            let mut fetch = Request::get(url.clone())
                .referrer_policy(from.policy)
                // As the plain link: a top-level load of this page's, whatever site the file is on.
                .cookie_site(CookieSite::Navigation { from: from.cookie_site.asker().cloned() })
                .container(rustkit_net::Container::Document(from.document.clone()))
                .header(http::HeaderName::from_static("sec-fetch-mode"), HeaderValue::from_static("navigate"));
            fetch.referrer.clone_from(&from.url);
            DownloadSource::Fetch(Box::new(fetch))
        }
    };
    let only_from = matches!(source, DownloadSource::Fetch(_)).then(|| url.origin());
    Some(DownloadJob { url, attribute: Some(request.name), only_from, headers, source })
}
