//! Every hop of a redirect is put to the interceptor (the shield) before it is asked for, as an extension's
//! `webRequest.onBeforeRequest` hears of each: the hop's URL, the request's own type and document.

use crate::{
    BlockReason, Container, InterceptAction, InterceptHandler, LoaderConfig, NetError, Request, RequestDestination,
    RequestInterceptor, ResourceLoader,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use url::Url;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

type Heard = Arc<Mutex<Vec<(String, RequestDestination, Option<String>)>>>;

/// Blocks a path that holds `/ads/`, writes down what it is asked, and counts what it blocks.
struct Shield(Heard, Arc<AtomicUsize>);

impl InterceptHandler for Shield {
    fn intercept(&self, request: &Request) -> InterceptAction {
        let verdict = self.verdict(request);
        self.1.fetch_add(usize::from(!matches!(verdict, InterceptAction::Allow)), Ordering::Relaxed);
        verdict
    }

    fn judge(&self, request: &Request) -> InterceptAction {
        self.verdict(request)
    }
}

impl Shield {
    fn verdict(&self, request: &Request) -> InterceptAction {
        let page = request.referrer.as_ref().map(Url::to_string);
        self.0.lock().unwrap().push((request.url.path().to_string(), request.destination, page));
        match request.url.path().contains("/ads/") {
            true => InterceptAction::BlockedBy(BlockReason { list: "Test".into(), rule: Some("/ads/".into()) }),
            false => InterceptAction::Allow,
        }
    }
}

struct Site {
    server: MockServer,
    loader: ResourceLoader,
    heard: Heard,
    blocks: Arc<AtomicUsize>,
    page: Url,
}

/// `/a` leads to `/b`, `/b` to `/ads/pixel`; `/c` leads to `/fine`. `replayed`: through a replay proxy.
async fn site(replayed: bool) -> Site {
    let server = MockServer::start().await;
    for (from, to) in [("/a", "/b"), ("/b", "/ads/pixel"), ("/c", "/fine")] {
        Mock::given(path(from)).respond_with(ResponseTemplate::new(302).insert_header("location", to)).mount(&server).await;
    }
    for end in ["/ads/pixel", "/fine"] {
        Mock::given(path(end)).respond_with(ResponseTemplate::new(200).set_body_string("x")).mount(&server).await;
    }
    let (heard, blocks) = (Heard::default(), Arc::new(AtomicUsize::new(0)));
    let mut interceptor = RequestInterceptor::new();
    interceptor.add_handler(Arc::new(Shield(heard.clone(), blocks.clone())));
    let here = Url::parse(&server.uri()).unwrap();
    let (page, config) = match replayed {
        true => (Url::parse("http://page.test/").unwrap(), LoaderConfig { replay_proxy: Some(here), ..LoaderConfig::default() }),
        false => (here, LoaderConfig::default()),
    };
    let loader = ResourceLoader::with_interceptor(config, Some(interceptor)).unwrap();
    Site { server, loader, heard, blocks, page }
}

impl Site {
    async fn load(&self, from: &str, destination: RequestDestination) -> Result<crate::Response, NetError> {
        let request = Request::get(self.page.join(from).unwrap()).destination(destination);
        self.loader.fetch(request.referrer(self.page.clone()).container(Container::Document(Some(self.page.clone())))).await
    }

    async fn asked(&self) -> Vec<String> {
        self.server.received_requests().await.unwrap().iter().map(|r| r.url.path().to_string()).collect()
    }
}

const SUBRESOURCES: [RequestDestination; 6] = [
    RequestDestination::Image,
    RequestDestination::Script,
    RequestDestination::Style,
    RequestDestination::Font,
    RequestDestination::Video,
    RequestDestination::Iframe,
];

#[tokio::test]
async fn a_blocked_hop_is_never_asked_for() {
    for replayed in [false, true] {
        for destination in SUBRESOURCES {
            let site = site(replayed).await;
            match site.load("/a", destination).await {
                Err(NetError::Blocked(Some(reason))) => assert_eq!(reason.list, "Test"),
                other => panic!("{destination:?}, replayed {replayed}: {:?}", other.map(|r| r.url)),
            }
            assert_eq!(site.asked().await, ["/a", "/b"], "{destination:?}, replayed {replayed}");
        }
    }
}

#[tokio::test]
async fn each_hop_is_heard_once_with_the_requests_type_and_page() {
    for replayed in [false, true] {
        let site = site(replayed).await;
        site.load("/c", RequestDestination::Script).await.expect("nothing on the way is blocked");
        let page = Some(site.page.to_string());
        let hop = |path: &str| (path.to_string(), RequestDestination::Script, page.clone());
        assert_eq!(*site.heard.lock().unwrap(), [hop("/c"), hop("/fine")], "replayed {replayed}");
    }
}

/// Blocks `/fine` for a request that asks for JSON.
struct ByAccept;

impl InterceptHandler for ByAccept {
    fn intercept(&self, request: &Request) -> InterceptAction {
        let json = request.headers.get("accept").is_some_and(|accept| accept == "application/json");
        match json && request.url.path() == "/fine" {
            true => InterceptAction::Block,
            false => InterceptAction::Allow,
        }
    }
}

/// A handler that goes by the request's headers (the shield, by `Accept`) has them for a hop too.
#[tokio::test]
async fn a_hop_is_judged_with_the_requests_headers() {
    for replayed in [false, true] {
        for (accept, passes) in [("application/json", false), ("*/*", true)] {
            let mut site = site(replayed).await;
            let mut interceptor = RequestInterceptor::new();
            interceptor.add_handler(Arc::new(ByAccept));
            site.loader = ResourceLoader::with_interceptor(site.loader.config.clone(), Some(interceptor)).unwrap();
            let request = Request::get(site.page.join("/c").unwrap()).header(http::header::ACCEPT, http::HeaderValue::from_static(accept));
            let answer = site.loader.fetch(request.container(Container::Browser)).await;
            assert_eq!(answer.is_ok(), passes, "{accept}, replayed {replayed}");
            assert_eq!(site.asked().await.len(), 1 + usize::from(passes), "{accept}, replayed {replayed}");
        }
    }
}

fn cached(chain: &[&Url], end: Url) -> crate::CachedResponse {
    let now = std::time::Instant::now();
    crate::CachedResponse {
        status: http::StatusCode::OK,
        headers: Default::default(),
        body: bytes::Bytes::from_static(b"x"),
        cached_at: now,
        expires_at: now + std::time::Duration::from_secs(600),
        size: 1,
        url: Some(end),
        redirect_chain: chain.iter().map(|&url| (url.clone(), http::StatusCode::FOUND)).collect(),
        redirect_headers: vec![Default::default(); chain.len()],
        any_address: false,
        vary_headers: Vec::new(),
    }
}

const SITE: &str = "https://page.test";

/// Files `response` under `url` for [`SITE`], with cookies and without.
fn keep(site: &Site, url: &Url, response: crate::CachedResponse) {
    for cookies in [None, Some(rustkit_http::SiteAccess::CrossSite)] {
        site.loader.cache().put(crate::CacheKey::new(url, SITE, cookies), response.clone());
    }
}

/// Another request followed the redirects of a cached response, under rules that may have changed since.
#[tokio::test]
async fn a_cache_hit_is_put_to_its_hops() {
    let site = site(false).await;
    let start = Url::parse("https://start.invalid/k").unwrap();
    for (hop, end, may) in [("/fine", "/k", true), ("/ads/count", "/k", false), ("/fine", "/ads/k", false)] {
        let hop = start.join(hop).unwrap();
        keep(&site, &start, cached(&[&start, &hop], start.join(end).unwrap()));
        let request = Request::get(start.clone()).destination(RequestDestination::Script).container(Container::Browser).cached_for(SITE);
        // Refused, it is loaded for itself, and `.invalid` has no server.
        let answered = site.loader.fetch(request).await.is_ok_and(|r| r.from_cache);
        assert_eq!(answered, may, "by way of {hop} to {end}");
    }
}

/// A cached response refused for its hop is loaded for itself, and refused there: one block, not two.
#[tokio::test]
async fn a_hop_refused_in_the_cache_and_on_the_way_is_one_block() {
    let site = site(false).await;
    let (start, ad) = (site.page.join("/b").unwrap(), site.page.join("/ads/pixel").unwrap());
    keep(&site, &start, cached(&[&start], ad));
    let request = Request::get(start).destination(RequestDestination::Image).container(Container::Browser).cached_for(SITE);
    assert!(matches!(site.loader.fetch(request).await, Err(NetError::Blocked(Some(_)))));
    let heard: Vec<String> = site.heard.lock().unwrap().iter().map(|(path, ..)| path.clone()).collect();
    assert_eq!(heard, ["/b", "/ads/pixel", "/ads/pixel"], "the request, the cached hop, the live one");
    assert_eq!(site.asked().await, ["/b"]);
    assert_eq!(site.blocks.load(Ordering::Relaxed), 1);
}

/// Asking whether a kept response may be used is no request: a refusal there is no block.
#[tokio::test]
async fn asking_what_the_filter_permits_counts_nothing() {
    let site = site(false).await;
    let asks = |path: &str| Request::get(site.page.join(path).unwrap()).destination(RequestDestination::Image);
    assert!(site.loader.permits(&asks("/fine")));
    assert!(!site.loader.permits(&asks("/ads/pixel")));
    assert_eq!(site.blocks.load(Ordering::Relaxed), 0);
}
