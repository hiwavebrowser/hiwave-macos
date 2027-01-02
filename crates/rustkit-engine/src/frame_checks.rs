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

/// What came back for an iframe's URL.
pub(crate) enum FrameAnswer {
    /// The document's markup, its URL after redirects, and the policies of its response.
    Document(String, Url, Vec<String>),
    /// No document: another origin's, no response, or one that was refused (its URL, and by what).
    Blank(Option<(Url, &'static str)>),
    /// Not a document (Chrome downloads it): the frame keeps its initial document and hears no `load`.
    Kept,
}

/// Why `response` may not be shown in a frame under `ancestry` (the documents above it, its page first), if it may not.
fn refusal(response: &rustkit_net::Response, ancestry: &[Option<Url>]) -> Option<&'static str> {
    // A blank document has the origin of the one it is in, which is in the list itself.
    let above: Vec<Origin> = ancestry
        .iter()
        .filter(|url| url.as_ref().is_none_or(|url| url.scheme() != "about"))
        .map(|url| url.as_ref().map_or_else(|| Origin::Opaque(String::new()), Origin::from_url))
        .collect();
    let (parent, above) = above.split_first()?;
    let (csp, xfo) = (values(&response.headers, "content-security-policy"), values(&response.headers, "x-frame-options"));
    match frame_embedding(&Origin::from_url(&response.url), parent, above, &borrowed(&csp), &borrowed(&xfo)) {
        FrameEmbedding::Allowed => None,
        FrameEmbedding::RefusedByFrameAncestors => Some("its frame-ancestors"),
        FrameEmbedding::RefusedByXFrameOptions => Some("its X-Frame-Options"),
    }
}

impl Engine {
    /// What the policies of view `id`'s document say of the frames in it: its response's, and its `<meta>`s' so far.
    pub(crate) fn frame_src(&self, id: EngineViewId) -> Arc<FrameSrc> {
        let view = self.views.get(&id);
        let of_response = view.and_then(|view| view.doc.frame_src.clone()).unwrap_or_else(|| {
            // Without bindings nobody can say what the page's policies are: no frame then.
            let policies = view.and_then(|view| view.doc.live_bindings()).map_or_else(|| vec!["frame-src 'none'".into()], DomBindings::policies_it_came_with);
            let url = view.and_then(|view| view.doc.url.clone()).unwrap_or_else(|| Url::parse("about:blank").expect("about:blank"));
            Arc::new(FrameSrc::new(&url, policies.iter().map(String::as_str)))
        });
        let metas = view.and_then(|view| view.doc.document.as_ref()).map(|document| document.meta_policies()).unwrap_or_default();
        if metas.is_empty() {
            return of_response;
        }
        Arc::new((*of_response).clone().and(metas.iter().map(String::as_str)))
    }

    /// What the answer to an iframe's request for `target` is to it, under the documents of `ancestry`. The
    /// document's URL is the response's, after redirects; it is same-origin only when every URL of the chain is the
    /// page's origin (one that left and came back is not).
    pub(crate) async fn frame_answer(
        &self,
        answer: Result<rustkit_net::Response, rustkit_net::NetError>,
        target: &Url,
        ancestry: &[Option<Url>],
    ) -> FrameAnswer {
        let response = match answer {
            Ok(response) => response,
            Err(rustkit_net::NetError::FrameSrc) => return FrameAnswer::Blank(Some((target.clone(), "the page's frame-src"))),
            // No response to decide on: the loader refused a redirect, or the request failed.
            Err(_) => return FrameAnswer::Blank(None),
        };
        let page_origin = ancestry.first().and_then(|page| page.as_ref()).map(|page| page.origin());
        let ours = |url: &Url| page_origin.as_ref().is_some_and(|origin| *origin == url.origin());
        if response.redirect_chain.iter().any(|(url, _)| !ours(url)) || !ours(&response.url) {
            return FrameAnswer::Blank(None);
        }
        let (url, status) = (response.url.clone(), response.status);
        let policies: Vec<String> = values(&response.headers, "content-security-policy").into_iter().map(Cow::into_owned).collect();
        // No content: a blank document, whatever type it names.
        if matches!(status.as_u16(), 204 | 205) {
            return FrameAnswer::Document(String::new(), url, policies);
        }
        let refused = refusal(&response, ancestry).map(|why| (url.clone(), why));
        if !response.ok() {
            return if refused.is_some() { FrameAnswer::Blank(refused) } else { FrameAnswer::Document(String::new(), url, policies) };
        }
        let headers = response.headers.clone();
        let body = response.bytes().await.unwrap_or_default();
        let kind = DocumentType::of(&headers, &body, |t| self.plays(t));
        if kind == DocumentType::File {
            return FrameAnswer::Kept;
        }
        if refused.is_some() {
            return FrameAnswer::Blank(refused);
        }
        let text = if kind.needs_text() { kind.text(&headers, &body) } else { String::new() };
        FrameAnswer::Document(kind.markup(text, &url), url, policies)
    }

    /// Iframe `node` of view `id` shows no document: one `load`, and for a refused one a line in the page's console.
    pub(crate) fn leave_frame_blank(&self, id: EngineViewId, node: usize, refused: Option<(Url, &str)>) {
        let Some(view) = self.views.get(&id) else { return };
        let Some(page) = view.doc.live_bindings() else { return };
        if let Some((url, why)) = refused {
            inspector_glue::console_error(page, &view.inspector, &format!("Refused to show '{url}' in a frame, by {why}."));
        }
        let _ = page.frame_loaded(node, false);
    }
}
