//! `Cross-Origin-Resource-Policy` (Fetch §3.7): a response says which other origins may load it with a `no-cors`
//! request, and one that says no is a network error for the page.
//!
//! Every response of a chain is judged, each redirect included. A CORS request and a navigation are exempt (a
//! frame too: only a page with `Cross-Origin-Embedder-Policy`, which this engine does not have, asks it of its
//! frames). A value that is not one of the three, a list or a header sent twice counts as none. Chrome for Testing
//! 148.0.7778.216: docs/diagnostics/2026-12-21/resource_policy_cft148.json.

use http::HeaderMap;
use url::Url;

use crate::{fetch_metadata, NetError, Request, Response};

/// Refuses `response` when it, or a redirect that led to it, does not let `request`'s document load it. A request
/// that names no document (`initiator`) is the app's own.
pub(crate) fn check(request: &Request, response: &Response) -> Result<(), NetError> {
    let Some(initiator) = request.initiator.as_ref().filter(|_| fetch_metadata::mode(request) == "no-cors") else {
        return Ok(());
    };
    let redirects = response.redirect_chain.iter().map(|(url, _)| url).zip(&response.redirect_headers);
    match redirects.chain([(&response.url, &response.headers)]).all(|(url, headers)| allows(initiator, url, headers)) {
        true => Ok(()),
        false => Err(NetError::ResourcePolicy),
    }
}

fn allows(initiator: &Url, url: &Url, headers: &HeaderMap) -> bool {
    let mut values = headers.get_all("cross-origin-resource-policy").iter();
    let (Some(value), None) = (values.next(), values.next()) else { return true };
    let same_origin = || initiator.origin().is_tuple() && initiator.origin() == url.origin();
    match value.as_bytes().trim_ascii() {
        b"same-origin" => same_origin(),
        // The site without its scheme; an https response is still not for an http page.
        b"same-site" => {
            same_origin()
                || (rustkit_http::fetch_site::same_site_any_scheme(initiator, url)
                    && (initiator.scheme() == "https" || url.scheme() == "http"))
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{policy::RequestMode, LoaderConfig, RequestDestination, ResourceLoader};
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    const PIN: &str = include_str!("../../../docs/diagnostics/2026-12-21/resource_policy_cft148.json");

    fn at(url: &str) -> Url {
        Url::parse(url).unwrap()
    }

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append("cross-origin-resource-policy", value.parse().unwrap());
        }
        headers
    }

    /// Every value and host of the Chrome record, for an image, a script, a sheet and a no-cors `fetch()`.
    #[test]
    fn each_value_lets_through_what_chrome_does() {
        let pin: serde_json::Value = serde_json::from_str(PIN).unwrap();
        assert_eq!(pin["browser"], "148.0.7778.216");
        let page = at("http://a.site.test:81/page");
        let mut judged = 0;
        for (case, chrome) in pin["corp"].as_object().unwrap() {
            let [value, host, kind] = case.split(' ').collect::<Vec<_>>()[..] else { panic!("{case}") };
            if matches!(kind, "frame" | "cors") {
                continue;
            }
            let sent: &[&str] = match value {
                "none" => &[],
                "upper" => &["Same-Origin"],
                "list" => &["same-origin, same-origin"],
                "two" => &["same-origin", "same-origin"],
                "padded" => &[" same-origin "],
                other => &[other],
            };
            assert_eq!(allows(&page, &at(&format!("http://{host}:81/x")), &headers(sent)), chrome != "error", "{case}");
            judged += 1;
        }
        assert_eq!(judged, 108);
    }

    #[test]
    fn a_site_is_judged_with_its_schemes() {
        let site = headers(&["same-site"]);
        assert!(allows(&at("https://a.site.test/"), &at("http://b.site.test/x"), &site));
        assert!(!allows(&at("http://a.site.test/"), &at("https://b.site.test/x"), &site));
        assert!(!allows(&at("about:blank"), &at("http://b.site.test/x"), &site));
        assert!(!allows(&at("about:blank"), &at("http://b.site.test/x"), &headers(&["same-origin"])));
        assert!(allows(&at("about:blank"), &at("http://b.site.test/x"), &headers(&["cross-origin"])));
    }

    /// Through the loader: `127.0.0.1` and `localhost` are two sites on one server.
    #[tokio::test]
    async fn a_refused_response_is_a_network_error_for_a_no_cors_request() {
        let server = MockServer::start().await;
        let (own, other) = (server.uri(), server.uri().replace("127.0.0.1", "localhost"));
        let refusing = |status| ResponseTemplate::new(status).insert_header("cross-origin-resource-policy", "same-origin");
        Mock::given(path("/x")).respond_with(refusing(200)).mount(&server).await;
        Mock::given(path("/open")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        Mock::given(path("/hop")).respond_with(refusing(302).insert_header("location", format!("{own}/open"))).mount(&server).await;
        let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
        let page = at(&own);
        let asks = |url: String, destination| {
            let mut request = Request::get(at(&url)).destination(destination);
            request.initiator = Some(page.clone());
            request
        };
        let refused = |result: Result<Response, NetError>| match result {
            Ok(_) => false,
            Err(NetError::ResourcePolicy) => true,
            Err(e) => panic!("{e}"),
        };
        use RequestDestination::*;
        // Twice: the second may come from the memory cache.
        for _ in 0..2 {
            assert!(refused(loader.fetch(asks(format!("{other}/x"), Image)).await));
            assert!(!refused(loader.fetch(asks(format!("{own}/x"), Image)).await));
        }
        assert!(refused(loader.fetch(asks(format!("{other}/hop"), Image)).await), "the redirect refuses");
        assert!(!refused(loader.fetch(asks(format!("{own}/hop"), Image)).await));
        assert!(!refused(loader.fetch(asks(format!("{other}/x"), Iframe)).await), "a frame is a navigation");
        let mut cors = asks(format!("{other}/x"), Script);
        cors.mode = Some(RequestMode::Cors);
        assert!(!refused(loader.fetch(cors).await), "a CORS request has its own check");
        assert!(!refused(loader.fetch(Request::get(at(&format!("{other}/x"))).destination(Image)).await), "the app's own");
    }
}
