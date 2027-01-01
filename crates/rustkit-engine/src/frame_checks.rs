//! What is asked before an iframe shows a document: the page's `frame-src`, on the request and each of its
//! redirects, and the response's `frame-ancestors` and `X-Frame-Options`, which every document above the frame has
//! to satisfy. A refused frame has no document and hears one
//! `load`, as a frame of another origin does, so the page cannot tell why.
//!
//! The expected answers are Chrome 148's (tools/parity_oracle/frame_load_cases.json); the matching is
//! `rustkit_net::frame_policy`'s.

use super::*;
use rustkit_net::frame_policy::{frame_embedding, FrameEmbedding};
use rustkit_net::security::Origin;
use rustkit_net::FrameSrc;

/// The iframe's own referrer policy (`None`: the page's holds). Chrome knows the four old names too, and trims nothing.
fn referrer_policy(attribute: &str) -> Option<ReferrerPolicy> {
    match attribute.to_ascii_lowercase().as_str() {
        "never" => Some(ReferrerPolicy::NoReferrer),
        "always" => Some(ReferrerPolicy::UnsafeUrl),
        "default" => Some(ReferrerPolicy::NoReferrerWhenDowngrade),
        "origin-when-crossorigin" => Some(ReferrerPolicy::OriginWhenCrossOrigin),
        name => name.parse().ok(),
    }
}

/// The values of a response's `name` headers. One with other bytes than text still counts.
pub(crate) fn values<'a>(headers: &'a http::HeaderMap, name: &str) -> Vec<Cow<'a, str>> {
    headers.get_all(name).iter().map(|value| String::from_utf8_lossy(value.as_bytes())).collect()
}

fn borrowed<'a>(values: &'a [Cow<'a, str>]) -> Vec<&'a str> {
    values.iter().map(|value| &**value).collect()
}

/// The request for the document of `frame`, which is to show `target`. `frame_src`: [`Engine::frame_src`] of the page.
pub(crate) fn document_request(
    page: &SubresourceReferrer,
    frame: &rustkit_bindings::FrameRequest,
    target: &Url,
    frame_src: &Option<Arc<FrameSrc>>,
) -> Request {
    let mut request = page.get_for(target.clone(), RequestDestination::Iframe);
    request.cache_site = rustkit_http::fetch_site::framed_site(request.cache_site.as_deref(), target);
    request.frame_src = frame_src.clone();
    if let Some(policy) = frame.referrer_policy.as_deref().and_then(referrer_policy) {
        request.referrer_policy = policy;
    }
    request
}

/// A document a frame is to show.
pub(crate) struct FrameDocument {
    pub(crate) markup: String,
    /// After redirects.
    pub(crate) url: Url,
    /// What its policies say of the frames in it.
    pub(crate) frame_src: Arc<FrameSrc>,
    pub(crate) headers: http::HeaderMap,
}

/// What is asked of an iframe's response before its body is read.
pub(crate) struct FrameAsk {
    /// The origin of the document the iframe is in.
    pub(crate) page: url::Origin,
    /// Those of it and the documents above it, when the frame may show a document of any origin.
    pub(crate) any: Option<Vec<Origin>>,
}

/// An iframe's response with its body, read where no page waits for it.
pub(crate) struct FrameResponse {
    url: Url,
    status: http::StatusCode,
    headers: http::HeaderMap,
    /// The frame may show it: every URL of the chain is the page's origin, or any origin will do.
    shown: bool,
    body: bytes::Bytes,
}

impl FrameResponse {
    /// The body of a document the frame may not show is left unread.
    pub(crate) async fn read(response: rustkit_net::Response, ask: FrameAsk) -> Self {
        let of_page = |url: &Url| ask.page == url.origin();
        let ours = response.redirect_chain.iter().all(|(url, _)| of_page(url)) && of_page(&response.url);
        let (url, status, headers) = (response.url.clone(), response.status, response.headers.clone());
        // Of another origin: refused before its body is in, so that the time until `load` does not tell its size.
        let reads = ours || ask.any.as_ref().is_some_and(|above| refusal(&url, &headers, above).is_none());
        let body = if reads { response.bytes().await.unwrap_or_default() } else { Default::default() };
        Self { url, status, headers, shown: ours || ask.any.is_some(), body }
    }
}

/// What came back for an iframe's URL.
pub(crate) enum FrameAnswer {
    Document(Box<FrameDocument>),
    /// No document: another origin's, no response, or one that was refused (its URL, and by what).
    Blank(Option<(Url, &'static str)>),
    /// Not a document (Chrome downloads it): the frame keeps its initial document and hears no `load`.
    Kept,
}

/// Why the response of `url` may not be shown in a frame under documents of the origins `above`, its page's first, if
/// it may not.
fn refusal(url: &Url, headers: &http::HeaderMap, above: &[Origin]) -> Option<&'static str> {
    let Some((parent, above)) = above.split_first() else { return Some("having no page") };
    let (csp, xfo) = (values(headers, "content-security-policy"), values(headers, "x-frame-options"));
    match frame_embedding(&Origin::from_url(url), parent, above, &borrowed(&csp), &borrowed(&xfo)) {
        FrameEmbedding::Allowed => None,
        FrameEmbedding::RefusedByFrameAncestors => Some("its frame-ancestors"),
        FrameEmbedding::RefusedByXFrameOptions => Some("its X-Frame-Options"),
    }
}

impl Engine {
    /// What the policies of view `id`'s document say of the frames in it: its response's, and its `<meta>`s' so far.
    pub(crate) fn frame_src(&self, id: EngineViewId) -> Arc<FrameSrc> {
        let view = self.views.get(&id);
        let of_response = view.and_then(|view| {
            let of_page = || {
                let policies = view.doc.script_policy.as_ref()?.response_policies();
                Some(Arc::new(FrameSrc::new(view.doc.url.as_ref()?, policies.iter().map(String::as_str))))
            };
            view.doc.frame_src.clone().or_else(of_page)
        });
        let of_response = of_response.unwrap_or_else(|| Arc::new(FrameSrc::new(&Url::parse("about:blank").expect("about:blank"), [])));
        let metas = view.and_then(|view| view.doc.document.as_ref()).map(|document| document.meta_policies()).unwrap_or_default();
        if metas.is_empty() {
            return of_response;
        }
        Arc::new((*of_response).clone().and(metas.iter().map(String::as_str)))
    }

    /// What the answer to an iframe's request for `target` is to it, under documents of the origins `above`. The
    /// document's URL is the response's, after redirects.
    pub(crate) fn frame_answer(
        &self,
        answer: Result<FrameResponse, rustkit_net::NetError>,
        target: &Url,
        above: &[Origin],
    ) -> FrameAnswer {
        let response = match answer {
            Ok(response) => response,
            Err(rustkit_net::NetError::FrameSrc) => return FrameAnswer::Blank(Some((target.clone(), "the page's frame-src"))),
            // No response to decide on: the loader refused a redirect, or the request failed.
            Err(_) => return FrameAnswer::Blank(None),
        };
        if !response.shown {
            return FrameAnswer::Blank(None);
        }
        let refused = refusal(&response.url, &response.headers, above).map(|why| (response.url.clone(), why));
        let FrameResponse { url, status, headers, body, .. } = response;
        let document = |markup: String, url: Url, headers: http::HeaderMap| {
            let frame_src = Arc::new(FrameSrc::new(&url, borrowed(&values(&headers, "content-security-policy"))));
            FrameAnswer::Document(Box::new(FrameDocument { markup, url, frame_src, headers }))
        };
        // No content: a blank document, whatever type it names.
        if matches!(status.as_u16(), 204 | 205) {
            return document(String::new(), url, headers);
        }
        if !status.is_success() {
            return if refused.is_some() { FrameAnswer::Blank(refused) } else { document(String::new(), url, headers) };
        }
        let kind = DocumentType::of(&headers, &body, |t| self.plays(t));
        if kind == DocumentType::File {
            return FrameAnswer::Kept;
        }
        if refused.is_some() {
            return FrameAnswer::Blank(refused);
        }
        let text = if kind.needs_text() { kind.text(&headers, &body) } else { String::new() };
        document(kind.markup(text, &url), url, headers)
    }

    /// Iframe `node` of view `id` shows no document: no window, one `load`, and for a refused one a line in the
    /// page's console. Whether it showed one before.
    pub(crate) fn leave_frame_blank(&mut self, id: EngineViewId, node: usize, refused: Option<(Url, &str)>) -> bool {
        let dropped = self.drop_frame(id, node);
        let Some(view) = self.views.get(&id) else { return dropped };
        let Some(page) = view.doc.live_bindings() else { return dropped };
        if dropped {
            let _ = page.detach_frame(node);
        }
        if let Some((url, why)) = refused {
            inspector_glue::console_error(page, &view.inspector, &format!("Refused to show '{url}' in a frame, by {why}."));
        }
        let _ = page.frame_loaded(node, false);
        dropped
    }
}
