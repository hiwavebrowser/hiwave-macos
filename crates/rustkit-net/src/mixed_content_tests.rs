//! Mixed content against Chrome for Testing 148's answers
//! (docs/diagnostics/2026-12-21/mixed_content_cft148.json, tools/parity_oracle/mixed_content_log.mjs).

use super::*;
use crate::{InterceptAction, LoaderConfig, NetError, Request, ResourceLoader};
use serde_json::Value;
use std::sync::Arc;
use wiremock::{Match, Mock, MockServer, ResponseTemplate};

const PAGE: &str = "https://page.test/";

fn recorded() -> Value {
    let file: Value = serde_json::from_str(include_str!("../../../docs/diagnostics/2026-12-21/mixed_content_cft148.json")).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    file
}

fn u(url: &str) -> Url {
    Url::parse(url).unwrap()
}

fn destination(kind: &str) -> (RequestDestination, &'static str) {
    match kind {
        "script" => (RequestDestination::Script, "js"),
        "stylesheet" => (RequestDestination::Style, "css"),
        "img" | "srcset" => (RequestDestination::Image, "svg"),
        "video" => (RequestDestination::Video, "mp4"),
        "iframe" => (RequestDestination::Iframe, "html"),
        "fetch" => (RequestDestination::Fetch, ""),
        other => panic!("no destination for {other}"),
    }
}

/// What goes out for `url`: itself, its upgrade or nothing.
fn sent(document: &str, url: &str, destination: RequestDestination) -> Vec<String> {
    match mixed_content(&u(document), &u(url), destination, false) {
        MixedContent::Allowed => vec![u(url).to_string()],
        MixedContent::Upgraded(to) => vec![to.to_string()],
        MixedContent::Blocked => vec![],
    }
}

fn asked(row: &Value) -> Vec<String> {
    row.as_array().expect("a list").iter().map(|url| url.as_str().unwrap().to_string()).collect()
}

fn report(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} answers differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn each_kind_of_request_is_let_out_as_in_chrome() {
    let recorded = recorded();
    let kinds = [
        ("script", RequestDestination::Script, "k.js"),
        ("module script", RequestDestination::Script, "k.js"),
        ("made script", RequestDestination::Script, "k.js"),
        ("dynamic import", RequestDestination::Script, "k.js"),
        ("importScripts", RequestDestination::Script, "k.js"),
        ("stylesheet", RequestDestination::Style, "k.css"),
        ("made link", RequestDestination::Style, "k.css"),
        ("img", RequestDestination::Image, "k.svg"),
        ("made image", RequestDestination::Image, "k.svg"),
        ("background", RequestDestination::Image, "k.svg"),
        ("video poster", RequestDestination::Image, "k.svg"),
        ("video", RequestDestination::Video, "k.mp4"),
        ("audio", RequestDestination::Audio, "k.mp4"),
        ("font", RequestDestination::Font, "k.woff2"),
        ("iframe", RequestDestination::Iframe, "k.html"),
        ("fetch", RequestDestination::Fetch, "k"),
        ("fetch no-cors", RequestDestination::Fetch, "k"),
        ("beacon", RequestDestination::Fetch, "k"),
        ("eventsource", RequestDestination::Fetch, "k"),
        ("xhr", RequestDestination::Xhr, "k"),
    ];
    let mut wrong = Vec::new();
    for (kind, destination, file) in kinds {
        let (ours, chrome) = (sent(PAGE, &format!("http://a.test/{file}"), destination), asked(&recorded["kinds"][kind]));
        if ours != chrome {
            wrong.push(format!("{kind}: ours {ours:?}, Chrome {chrome:?}"));
        }
    }
    report(wrong);
}

#[test]
fn the_same_hosts_count_as_secure() {
    let mut wrong = Vec::new();
    for (host, row) in recorded()["hosts"].as_object().unwrap() {
        for kind in ["script", "img", "video"] {
            let (destination, ext) = destination(kind);
            let (ours, chrome) = (sent(PAGE, &format!("{host}/k.{ext}"), destination), asked(&row[kind]));
            // ftp: is refused here for its scheme, by the client. An address of a private network is Chrome's
            // local network permission's to decide; here no public page reaches one (`page_address_policy`).
            let elsewhere = ["ftp://a.test", "http://10.0.0.1", "http://[2001:db8::1]"].contains(&host.as_str());
            if ours != chrome && !elsewhere {
                wrong.push(format!("{host} {kind}: ours {ours:?}, Chrome {chrome:?}"));
            }
        }
    }
    report(wrong);
}

#[test]
fn only_https_documents_are_held_to_it() {
    let recorded = recorded();
    let mut wrong = Vec::new();
    for from in ["http://page.test/", "http://localhost:82/", "http://127.0.0.1:82/", "https://page.test/", "https://localhost:82/"] {
        let mut ours = sent(from, "http://a.test/k.js", RequestDestination::Script);
        ours.extend(sent(from, "http://a.test/k.svg", RequestDestination::Image));
        let mut chrome = asked(&recorded["pages"][from]);
        ours.sort();
        chrome.sort();
        if ours != chrome {
            wrong.push(format!("{from}: ours {ours:?}, Chrome {chrome:?}"));
        }
    }
    // Script in a frame with no address of its own is held to the page the frame is in: that page is the
    // container (`FetchPolicy::held_to`).
    for (frame, page) in [
        ("script in a data: frame", "https://page.test/"),
        ("script in a srcdoc frame", "https://page.test/"),
        ("script in a blob: frame", "https://page.test/"),
        ("script in a data: frame of an http page", "http://page.test/"),
    ] {
        let mut ours = sent(page, "http://a.test/f", RequestDestination::Fetch);
        ours.extend(sent(page, "http://a.test/x", RequestDestination::Xhr));
        ours.extend(sent(page, "http://a.test/m.js", RequestDestination::Script));
        let mut chrome = asked(&recorded["pages"][frame]);
        ours.sort();
        chrome.sort();
        if ours != chrome {
            wrong.push(format!("{frame}: ours {ours:?}, Chrome {chrome:?}"));
        }
    }
    report(wrong);
}

struct Original(String);

impl Match for Original {
    fn matches(&self, request: &wiremock::Request) -> bool {
        request.headers.get("x-original-url").is_some_and(|url| url == self.0.as_str())
    }
}

/// A loader whose every request goes to a stand-in for the network, which redirects as `redirects` says.
async fn network(redirects: &[(&str, &str)]) -> (MockServer, ResourceLoader) {
    let server = MockServer::start().await;
    for (from, to) in redirects {
        let answer = ResponseTemplate::new(302).insert_header("location", *to).insert_header("access-control-allow-origin", "*");
        Mock::given(Original(from.to_string())).respond_with(answer).with_priority(1).mount(&server).await;
    }
    let any = ResponseTemplate::new(200).insert_header("access-control-allow-origin", "*").set_body_string("x");
    Mock::given(wiremock::matchers::any()).respond_with(any).with_priority(9).mount(&server).await;
    let config = LoaderConfig { replay_proxy: Some(u(&server.uri())), ..LoaderConfig::default() };
    let loader = ResourceLoader::new(config).unwrap();
    (server, loader)
}

async fn reached(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests.iter().map(|r| r.headers["x-original-url"].to_str().unwrap().to_string()).collect()
}

fn asks(url: &str, destination: RequestDestination) -> Request {
    Request::get(u(url)).destination(destination).referrer(u(PAGE)).container(Container::Document(Some(u(PAGE))))
}

#[tokio::test]
async fn a_redirect_is_followed_as_far_as_in_chrome() {
    let recorded = recorded();
    let mut wrong = Vec::new();
    for (to, row) in recorded["redirects"].as_object().unwrap() {
        // Not the private address: see `the_same_hosts_count_as_secure`.
        if !to.contains("://") || to.contains("10.0.0.1") {
            continue;
        }
        for kind in ["script", "stylesheet", "img", "video", "iframe"] {
            let (destination, ext) = destination(kind);
            let (from, to) = (format!("https://a.test/r.{ext}"), u(&format!("{to}/k.{ext}")).to_string());
            let (server, loader) = network(&[(&from, &to)]).await;
            let result = loader.fetch(asks(&from, destination)).await;
            let ours = reached(&server).await;
            let chrome: Vec<String> = asked(&row[kind]).iter().map(|url| url.split('?').next().unwrap().to_string()).collect();
            if ours != chrome || result.is_ok() != (chrome.len() == 2) {
                wrong.push(format!("{from} to {to}: ours {ours:?} ({:?}), Chrome {chrome:?}", result.err()));
            }
        }
    }
    report(wrong);
}

#[tokio::test]
async fn a_blocked_request_never_leaves_and_an_upgraded_one_has_no_way_back() {
    let (server, loader) = network(&[]).await;
    for destination in [
        RequestDestination::Script,
        RequestDestination::Style,
        RequestDestination::Font,
        RequestDestination::Iframe,
        RequestDestination::Fetch,
        RequestDestination::Xhr,
        RequestDestination::Other,
    ] {
        let result = loader.fetch(asks("http://a.test/k", destination)).await;
        assert!(matches!(result, Err(NetError::MixedContent)), "{destination:?}: {:?}", result.err());
    }
    assert!(reached(&server).await.is_empty());
    let image = loader.fetch(asks("http://a.test/k.svg", RequestDestination::Image)).await.unwrap();
    assert_eq!(image.url.as_str(), "https://a.test/k.svg");
    assert_eq!(reached(&server).await, ["https://a.test/k.svg"]);
}

/// One from a `srcset` or a `<picture>` is not upgraded (Chrome's `img srcset` and `picture source`).
#[tokio::test]
async fn an_image_of_a_set_is_blocked() {
    let recorded = recorded();
    let (server, loader) = network(&[]).await;
    let mut request = asks("http://a.test/k.svg", RequestDestination::Image);
    request.image_set = true;
    assert!(matches!(loader.fetch(request).await, Err(NetError::MixedContent)));
    assert_eq!(reached(&server).await, asked(&recorded["kinds"]["img srcset"]));
    assert_eq!(asked(&recorded["kinds"]["picture source"]), Vec::<String>::new());
}

/// The same over a live connection, where the HTTP client follows the redirects: the target is refused before
/// its name is looked up, and the refusal keeps its own reason.
#[tokio::test]
async fn a_live_redirect_to_http_is_refused_as_mixed_content() {
    let server = MockServer::start().await;
    let to = |url: &str| ResponseTemplate::new(302).insert_header("location", url);
    Mock::given(wiremock::matchers::path("/away")).respond_with(to("http://a.test/k")).mount(&server).await;
    Mock::given(wiremock::matchers::path("/around")).respond_with(to("/away")).mount(&server).await;
    Mock::given(wiremock::matchers::path("/near")).respond_with(to("/k")).mount(&server).await;
    Mock::given(wiremock::matchers::path("/k")).respond_with(ResponseTemplate::new(200).set_body_string("k")).mount(&server).await;
    let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
    // No referrer: the address rules have loopback for its own pages only.
    let asks = |path: &str, destination| {
        let request = Request::get(u(&format!("{}{path}", server.uri()))).destination(destination);
        request.container(Container::Document(Some(u(PAGE))))
    };
    for destination in [RequestDestination::Script, RequestDestination::Style, RequestDestination::Font, RequestDestination::Iframe] {
        for path in ["/away", "/around"] {
            let result = loader.fetch(asks(path, destination)).await;
            assert!(matches!(result, Err(NetError::MixedContent)), "{path} {destination:?}: {:?}", result.err());
        }
        assert_eq!(loader.fetch(asks("/near", destination)).await.unwrap().bytes().await.unwrap(), "k");
    }
    // An image goes on, and fails for what it is: a name nobody answers to.
    let image = loader.fetch(asks("/away", RequestDestination::Image)).await;
    assert!(matches!(image, Err(NetError::HttpError(_))), "{:?}", image.err());
}

/// A cached response whose redirects passed over http answers no request they would have stopped.
#[tokio::test]
async fn a_cache_hit_is_held_to_its_redirects() {
    let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
    let start = u("https://start.invalid/k");
    let hop = |url: &str| (u(url), http::StatusCode::FOUND);
    let now = std::time::Instant::now();
    for (chain, end, script_may) in [
        (vec![], "https://start.invalid/k", true),
        (vec![hop("https://start.invalid/k")], "https://end.invalid/k", true),
        (vec![hop("https://start.invalid/k")], "http://end.invalid/k", false),
        (vec![hop("https://start.invalid/k"), hop("http://mid.invalid/k")], "https://end.invalid/k", false),
    ] {
        let cached = crate::CachedResponse {
            status: http::StatusCode::OK,
            headers: Default::default(),
            body: bytes::Bytes::from_static(b"x"),
            cached_at: now,
            expires_at: now + std::time::Duration::from_secs(600),
            size: 1,
            url: Some(u(end)),
            redirect_headers: vec![Default::default(); chain.len()],
            redirect_chain: chain.clone(),
            any_address: false,
            vary_headers: Vec::new(),
        };
        for cookies in [None, Some(rustkit_http::SiteAccess::CrossSite)] {
            loader.cache().put(crate::CacheKey::new(&start, "https://page.test", cookies), cached.clone());
        }
        for (destination, may) in [(RequestDestination::Script, script_may), (RequestDestination::Image, true)] {
            // Refused, it is loaded for itself, and `.invalid` has no server.
            let request = asks(start.as_str(), destination).cached_for("https://page.test");
            let answered = loader.fetch(request).await.is_ok_and(|r| r.from_cache);
            assert_eq!(answered, may, "{destination:?} by way of {chain:?} from {end}");
        }
    }
}

/// A new caller that forgets the document fails its first request, not a review.
#[tokio::test]
async fn a_request_that_does_not_say_who_it_is_for_is_refused() {
    let (server, loader) = network(&[]).await;
    for destination in [RequestDestination::Script, RequestDestination::Image, RequestDestination::Fetch, RequestDestination::Other] {
        for url in ["https://a.test/k", "http://a.test/k", "data:,x"] {
            let result = loader.fetch(Request::get(u(url)).destination(destination).referrer(u(PAGE))).await;
            assert!(matches!(result, Err(NetError::NoContainer)), "{url} {destination:?}: {:?}", result.err());
        }
    }
    assert!(reached(&server).await.is_empty());
    // A navigation has no document over it.
    let page = Request::get(u("http://a.test/")).destination(RequestDestination::Document).referrer(u(PAGE));
    assert!(loader.fetch(page).await.is_ok());
}

/// The shield is not shown a request that does not go out, and sees an upgraded one's https URL.
#[tokio::test]
async fn the_shield_sees_what_goes_out() {
    struct Sees(Arc<std::sync::Mutex<Vec<String>>>);
    impl crate::InterceptHandler for Sees {
        fn intercept(&self, request: &Request) -> InterceptAction {
            self.0.lock().unwrap().push(request.url.to_string());
            InterceptAction::Block
        }
    }
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut interceptor = crate::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(Sees(seen.clone())));
    let loader = ResourceLoader::with_interceptor(LoaderConfig::default(), Some(interceptor)).unwrap();
    assert!(loader.fetch(asks("http://a.test/k.js", RequestDestination::Script)).await.is_err());
    assert!(loader.fetch(asks("http://a.test/k.svg", RequestDestination::Image)).await.is_err());
    assert_eq!(*seen.lock().unwrap(), ["https://a.test/k.svg"]);
}
