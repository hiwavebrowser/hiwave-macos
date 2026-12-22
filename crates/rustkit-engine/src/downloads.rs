//! Files a page saves instead of showing: a link with `download`, and a navigation answered with an
//! attachment or a type there is no page for. The engine says what is to be saved
//! ([`Engine::take_downloads`]); the embedder says where ([`PageDownload::start`]).

use std::sync::{Arc, Mutex};

use http::{HeaderMap, HeaderValue, StatusCode};
use rustkit_net::download::{self, DownloadId, DownloadJob, DownloadSource, OnDownloadEvent};
use rustkit_net::download_name::is_download;

use super::*;

/// A navigation's response up to this size is read with the page's own request and saved from memory. A
/// larger one is asked for again as a download, which takes it to disk as it arrives and outlives the page.
const IN_HAND_MAX: u64 = 8 * 1024 * 1024;

/// A file a page asked to save. It holds the page's network (its cookies, the shield), so it can
/// still be fetched when the page is gone.
#[derive(Clone)]
pub struct PageDownload {
    job: DownloadJob,
    loader: Arc<ResourceLoader>,
    /// The URL whose navigation this answered; `None` for a `download` link.
    navigation: Option<Url>,
}

impl std::fmt::Debug for PageDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PageDownload({})", rustkit_net::origin_for_log(&self.job.url))
    }
}

impl PageDownload {
    /// The URL the page was asked to go to when it was answered with this file. A tab opened for it has
    /// nothing to show.
    pub fn navigation(&self) -> Option<&Url> {
        self.navigation.as_ref()
    }

    /// Save it into `dir`, on a thread of its own that calls `on_event`.
    pub fn start(self, dir: std::path::PathBuf, on_event: OnDownloadEvent) -> DownloadId {
        download::start(self.loader, self.job, dir, on_event)
    }
}

fn header<'a>(headers: &'a HeaderMap, name: http::HeaderName) -> Option<&'a [u8]> {
    headers.get(name).map(HeaderValue::as_bytes)
}

/// Whether a navigation answered with `headers` saves a file.
pub(crate) fn saves(status: StatusCode, headers: &HeaderMap) -> bool {
    let content_type = header(headers, http::header::CONTENT_TYPE).and_then(|v| std::str::from_utf8(v).ok());
    status.is_success() && is_download(header(headers, http::header::CONTENT_DISPOSITION), content_type)
}

/// Watches a navigation's response for a file too large to read as a page: it ends the request at the
/// headers, and [`Self::stopped`] says so.
#[derive(Default)]
pub(crate) struct LargeFile(Mutex<bool>);

impl LargeFile {
    pub(crate) fn stopped(&self) -> bool {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl rustkit_net::BodySink for LargeFile {
    fn begin(&self, _: &Url, status: StatusCode, headers: &HeaderMap) -> bool {
        let length = headers.get(http::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
        let large = length.is_some_and(|n| n > IN_HAND_MAX) && saves(status, headers);
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = large;
        large
    }

    fn write(&self, _: &[u8]) -> std::io::Result<()> {
        Err(std::io::Error::other("a file to save, not a page"))
    }
}

impl Engine {
    /// The files the page asked to save since the last call, oldest first.
    pub fn take_downloads(&mut self, id: EngineViewId) -> Vec<PageDownload> {
        let Some(view) = self.views.get(&id) else {
            return Vec::new();
        };
        let mut jobs: Vec<_> = view.downloads.take().into_iter().map(|(asked, job)| (Some(asked), job)).collect();
        let asked = view.live_bindings().map(|b| b.take_download_requests()).unwrap_or_default();
        if !asked.is_empty() {
            let from = self.subresource_referrer(id);
            jobs.extend(asked.into_iter().filter_map(|request| Some((None, link_job(request, &from)?))));
        }
        jobs.into_iter().map(|(navigation, job)| PageDownload { job, loader: Arc::clone(&self.loader), navigation }).collect()
    }

    /// Save what a navigation was answered with. The page stays (as for a 204).
    pub(crate) fn save_navigation(&mut self, id: EngineViewId, asked: Url, job: DownloadJob) {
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
                .header(http::HeaderName::from_static("sec-fetch-mode"), HeaderValue::from_static("navigate"));
            fetch.referrer.clone_from(&from.url);
            DownloadSource::Fetch(Box::new(fetch))
        }
    };
    let only_from = matches!(source, DownloadSource::Fetch(_)).then(|| url.origin());
    Some(DownloadJob { url, attribute: Some(request.name), only_from, headers, source })
}
