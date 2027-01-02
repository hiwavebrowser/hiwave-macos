//! Adapter to connect hiwave-shield to rustkit-net's request interception.
//! Its own crate so a headless run (`parity-capture --shield`) installs the
//! same interceptor as the app (dev-tools T2); it was `hiwave-app`'s
//! `shield_adapter` module.
//!
//! This module bridges the gap between the ad blocking engine (hiwave-shield)
//! and RustKit's network layer (rustkit-net), allowing sub-resource requests
//! to be filtered by the shield.
//!
//! Note: The main hiwave-shield uses Brave's adblock engine which is not Send+Sync.
//! For RustKit's async network layer, we use a simple domain-based filter that
//! mirrors the most common blocking rules. Full adblock filtering still happens
//! at the navigation level.


use hiwave_shield::ResourceType as ShieldResourceType;
use hiwave_shield::{BlockedSites, SiteExceptions};
use url::Url;
use rustkit_net::{BlockReason, InterceptAction, InterceptHandler, Request, RequestDestination};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tracing::{debug, trace};

/// Thread-safe adapter that implements rustkit-net's InterceptHandler.
pub struct ShieldInterceptHandler {
    /// Whether blocking is enabled.
    enabled: Arc<AtomicBool>,
    /// Requests blocked on this view's current page: a committed top-level page starts it again.
    blocked_count: Arc<AtomicU64>,
    /// Per-destination attempted/blocked census.
    census: Arc<ShieldCensus>,
    /// Callback to notify when a request is blocked (for UI updates).
    on_blocked: Option<Box<dyn Fn(&str) + Send + Sync>>,
    /// Sites the user allowed (the app's list, shared by every view).
    exceptions: Option<SiteExceptions>,
    /// Sites the user blocked (the app's list, shared by every view).
    blocked_sites: BlockedSites,
    /// The site of this view's committed top-level page (`top_level_committed`).
    top_site: RwLock<Option<String>>,
}

impl ShieldInterceptHandler {
    /// Create a new shield intercept handler with default blocked domains.
    pub fn new() -> Self {
        // Kick the background engine build immediately so the
        // allow-until-ready window starts closing at construction, not at
        // the first request.
        let _ = shield_worker();
        Self {
            enabled: Arc::new(AtomicBool::new(true)),
            blocked_count: Arc::new(AtomicU64::new(0)),
            census: Arc::new(ShieldCensus::default()),
            on_blocked: None,
            exceptions: None,
            blocked_sites: BlockedSites::new(),
            top_site: RwLock::new(None),
        }
    }

    /// Create with a shared counter for tracking blocked requests.
    pub fn with_counter(blocked_count: Arc<AtomicU64>) -> Self {
        // Production constructor (webview_rustkit path): start closing the
        // pending window here too, not only in new().
        let _ = shield_worker();
        Self {
            enabled: Arc::new(AtomicBool::new(true)),
            blocked_count,
            census: Arc::new(ShieldCensus::default()),
            on_blocked: None,
            exceptions: None,
            blocked_sites: BlockedSites::new(),
            top_site: RwLock::new(None),
        }
    }

    /// Create with a shared counter and a shared on/off switch: the Settings "shield" switch, which
    /// turns blocking off and on in a live view (SHIELD-SETTING-UNWIRED).
    pub fn with_counter_and_switch(blocked_count: Arc<AtomicU64>, enabled: Arc<AtomicBool>) -> Self {
        Self {
            enabled,
            ..Self::with_counter(blocked_count)
        }
    }

    /// Allow every request of a page whose top-level site is in `exceptions` (per-site shield
    /// exceptions). The list is shared: the app's edits reach a live view.
    pub fn with_site_exceptions(mut self, exceptions: SiteExceptions) -> Self {
        self.exceptions = Some(exceptions);
        self
    }

    /// Block every request to a site in `sites`, a page's own navigation aside. The list is shared: the
    /// app's edits reach a live view.
    pub fn with_blocked_sites(mut self, sites: BlockedSites) -> Self {
        self.blocked_sites = sites;
        self
    }

    /// The site the user blocked that `url` is on.
    fn blocked_by_the_user(&self, url: &Url) -> Option<String> {
        hiwave_shield::site_of_url(url).filter(|site| self.blocked_sites.contains_site(site))
    }

    /// The site of this view's committed top-level page, if it is a web page.
    pub fn top_site(&self) -> Option<String> {
        self.top_site.read().ok().and_then(|s| s.clone())
    }

    /// Whether the page this view shows is on a site the user excepted.
    fn page_is_excepted(&self) -> bool {
        let Some(exceptions) = &self.exceptions else { return false };
        self.top_site().is_some_and(|site| exceptions.contains_site(&site))
    }

    /// Set whether blocking is enabled.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    /// Get the blocked request count.
    pub fn blocked_count(&self) -> u64 {
        self.blocked_count.load(Ordering::Relaxed)
    }

    /// Get the counter Arc for sharing.
    pub fn counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.blocked_count)
    }

    /// Test-only census snapshot: (attempted, blocked) per destination.
    #[cfg(test)]
    fn census_snapshot(&self) -> [(u64, u64); 8] {
        self.census.snapshot()
    }

    /// Set a callback to be called when a request is blocked. It is handed the FULL URL, for
    /// in-process use (a counter, a UI badge); a callback must not log it, as the shield's own log
    /// lines carry the host only (the standing rule: logs carry shapes, never bodies).
    pub fn with_on_blocked<F>(mut self, callback: F) -> Self
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.on_blocked = Some(Box::new(callback));
        self
    }

    /// What the interim floor says about `request` while the filter lists are still building: the
    /// built-in defaults (SH2), the same rules the compiled engine carries as its own, so a request
    /// is judged the same before and after the lists are ready.
    fn pending_floor(&self, request: &Request) -> Option<BlockReason> {
        static FLOOR: std::sync::OnceLock<hiwave_shield::AdBlocker> = std::sync::OnceLock::new();
        let engine = FLOOR.get_or_init(hiwave_shield::AdBlocker::new);
        let source = first_party(request);
        engine
            .check(&request.url, &source, dest_to_shield(request.destination))
            .map(|found| BlockReason { list: "domain-floor".into(), rule: found.rule })
    }

    /// Convert HTTP method and URL to a shield ResourceType.
    #[allow(dead_code)]
    fn guess_resource_type(request: &Request) -> ShieldResourceType {
        let url_str = request.url.as_str().to_lowercase();
        let path = request.url.path().to_lowercase();

        // Check file extension
        if path.ends_with(".js") || path.ends_with(".mjs") {
            return ShieldResourceType::Script;
        }
        if path.ends_with(".css") {
            return ShieldResourceType::Stylesheet;
        }
        if path.ends_with(".png")
            || path.ends_with(".jpg")
            || path.ends_with(".jpeg")
            || path.ends_with(".gif")
            || path.ends_with(".webp")
            || path.ends_with(".svg")
            || path.ends_with(".ico")
        {
            return ShieldResourceType::Image;
        }
        if path.ends_with(".woff")
            || path.ends_with(".woff2")
            || path.ends_with(".ttf")
            || path.ends_with(".otf")
            || path.ends_with(".eot")
        {
            return ShieldResourceType::Font;
        }
        if path.ends_with(".mp4")
            || path.ends_with(".webm")
            || path.ends_with(".mp3")
            || path.ends_with(".ogg")
        {
            return ShieldResourceType::Media;
        }

        // Check common ad/tracker patterns in URL
        if url_str.contains("/pixel")
            || url_str.contains("/beacon")
            || url_str.contains("/track")
            || url_str.contains("/analytics")
            || url_str.contains("/collect")
        {
            return ShieldResourceType::Xhr;
        }

        // Check Accept header for hints
        if let Some(accept) = request.headers.get("accept") {
            if let Ok(accept_str) = accept.to_str() {
                if accept_str.contains("application/json")
                    || accept_str.contains("application/xml")
                {
                    return ShieldResourceType::Xhr;
                }
                if accept_str.contains("image/") {
                    return ShieldResourceType::Image;
                }
                if accept_str.contains("text/css") {
                    return ShieldResourceType::Stylesheet;
                }
            }
        }

        ShieldResourceType::Other
    }
}

impl InterceptHandler for ShieldInterceptHandler {
    fn top_level_committed(&self, url: &Url) {
        // The badge counts the shown page's blocks. Not at the request: a load that fails leaves
        // the old page shown.
        self.blocked_count.store(0, Ordering::Relaxed);
        if let Ok(mut site) = self.top_site.write() {
            *site = hiwave_shield::site_of_url(url);
        }
    }

    fn intercept(&self, request: &Request) -> InterceptAction {
        trace!(host = %rustkit_net::origin_for_log(&request.url), "Shield checking request");

        // Privacy pin 2026-09-29: interception happens BEFORE bytes; the
        // census counts every attempt per destination so "blocked" is a
        // measured quantity, not an inference from failures.
        self.census.attempted(request.destination);
        self.intercept_hop(request)
    }

    /// The verdict, which a redirect's target gets without being counted as another attempt.
    fn intercept_hop(&self, request: &Request) -> InterceptAction {
        let verdict = self.judge(request);
        if let InterceptAction::BlockedBy(reason) = &verdict {
            let dest = request.destination;
            self.census.blocked(dest);
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            debug!(host = %rustkit_net::origin_for_log(&request.url), ?dest, list = %reason.list, "Shield blocked request");
            if let Some(ref callback) = self.on_blocked {
                callback(request.url.as_str());
            }
        }
        verdict
    }

    /// The verdict alone: no block is counted or reported.
    fn judge(&self, request: &Request) -> InterceptAction {
        let dest = request.destination;

        // Global kill-switch (debugging): HIWAVE_SHIELD_OFF=1 wins over
        // everything, read once per process.
        static KILL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let killed = *KILL.get_or_init(|| std::env::var("HIWAVE_SHIELD_OFF").is_ok());
        if killed || !self.enabled.load(Ordering::Relaxed) {
            return InterceptAction::Allow;
        }

        // TOP-LEVEL DOCUMENTS ARE NEVER BLOCKED. EasyList carries rules that
        // match ad-tech hosts a user may still navigate to on purpose; the
        // shield's job is protecting a page's subresource graph, not
        // refusing navigations. (Per-site deny of navigations is product
        // policy above this layer, not a filter-list outcome.)
        if dest == RequestDestination::Document {
            return InterceptAction::Allow;
        }

        // The user blocked the site it goes to: that comes before every list and its exceptions, and
        // before what the user allowed for the page's site.
        if let Some(site) = self.blocked_by_the_user(&request.url) {
            return InterceptAction::BlockedBy(BlockReason { list: USER_LIST.into(), rule: Some(site) });
        }

        // The user allowed this page's site: everything else it loads goes through, iframes included.
        if self.page_is_excepted() {
            return InterceptAction::Allow;
        }

        // First party = the document that made the request (see `first_party`).
        let source = first_party(request);

        // Which list and rule blocked it (dev-tools T2: the event log's
        // `failure.blocked_by`); the floor names itself and its domain.
        let blocked = match shared_block(&request.url, &source, dest_to_shield(dest)) {
            Some(verdict) => verdict.map(|found| BlockReason { list: found.list, rule: found.rule }),
            None => {
                // PENDING FLOOR (Prometheus R1 on this PR): while EasyList is
                // still compiling/downloading, the interim domain list keeps
                // blocking — the pre-PR tip protected from the FIRST
                // subresource and this PR must never lower that, not even
                // for a measured window (and a failed init-thread spawn must
                // not mean permanent allow). The census still counts the
                // window so the upgrade's coverage delta stays a number.
                self.census.engine_pending.fetch_add(1, Ordering::Relaxed);
                self.pending_floor(request)
            }
        };

        blocked.map_or(InterceptAction::Allow, InterceptAction::BlockedBy)
    }
}


/// The list a block by the user's own list of sites is named for.
pub const USER_LIST: &str = "user-blocklist";

/// The ONE filter engine per process, built asynchronously on a one-shot init thread and then
/// published into a lock-free [`std::sync::OnceLock`] for direct parallel matching on every
/// caller thread.
///
/// With `adblock`'s default `single-thread` feature disabled, `hiwave_shield::AdBlocker` is
/// `Send + Sync`. Building EasyList/EasyPrivacy (~60k rules) still runs once off-path on a
/// one-shot background thread (which exits as soon as compilation finishes), and while it is
/// building callers get `None` and fall back to the built-in `FLOOR`. Once ready, every network
/// request checks `&Url` directly in parallel with zero channel hops, zero Mutex contention,
/// zero `Url::parse` round-trips, and zero blocking of Tokio worker threads.
static SHARED_ENGINE: std::sync::OnceLock<Arc<hiwave_shield::AdBlocker>> =
    std::sync::OnceLock::new();

/// Ensures the one-shot background engine builder has been started.
static BUILD_STARTED: std::sync::Once = std::sync::Once::new();

/// The worker's engine is built (see [`shield_worker`]).
static READY: AtomicBool = AtomicBool::new(false);

/// The worker builds its engine naming matched rules (see [`name_matched_rules`]).
static NAME_RULES: AtomicBool = AtomicBool::new(false);

/// The shield's curated script filters for a document's URL (`hiwave_shield::script_filters`),
/// as the engine asks for them; none while `switch` (the shield's on/off) is
/// off, or on a site in `exceptions`.
pub fn script_filter(
    switch: Option<Arc<AtomicBool>>,
    exceptions: Option<SiteExceptions>,
) -> Arc<dyn Fn(&Url) -> Vec<String> + Send + Sync> {
    Arc::new(move |url: &Url| {
        // The user allowed the page's site: its scripts run as its requests go through.
        if exceptions.as_ref().is_some_and(|sites| sites.allows_page(url)) {
            return Vec::new();
        }
        if switch.as_ref().is_some_and(|on| !on.load(Ordering::Relaxed)) {
            return Vec::new();
        }
        hiwave_shield::script_filters::for_url(url)
    })
}

/// Build the filter engine so a block names its rule and list (the event
/// log's `failure.blocked_by`). The rule text costs about 9 MB, so only a
/// tool that reports it asks (parity-capture `--shield`); call it before
/// the first request or [`wait_until_ready`]. Without it a block from the
/// filter lists names no rule.
pub fn name_matched_rules() {
    NAME_RULES.store(true, Ordering::Release);
}

/// Wait up to `timeout` for the filter engine to be built, starting its
/// build if nothing has yet. True when it is ready: until then every
/// request is judged by the pending floor (`list = "domain-floor"`), so a
/// run that must measure EasyList waits here first.
pub fn wait_until_ready(timeout: std::time::Duration) -> bool {
    let _ = shield_worker();
    let until = std::time::Instant::now() + timeout;
    while !READY.load(Ordering::Acquire) {
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    true
}

fn shield_worker() -> Option<&'static Arc<hiwave_shield::AdBlocker>> {
    BUILD_STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("shield-filter-init".into())
            .spawn(|| {
                let engine = if NAME_RULES.load(Ordering::Acquire) {
                    hiwave_shield::AdBlocker::with_filter_lists_naming_rules()
                } else {
                    hiwave_shield::AdBlocker::with_filter_lists()
                };
                let _ = SHARED_ENGINE.set(Arc::new(engine));
                READY.store(true, Ordering::Release);
                tracing::info!("shield filter engine ready");
            });
    });
    if !READY.load(Ordering::Acquire) {
        return None;
    }
    SHARED_ENGINE.get()
}

/// Check directly against the shared lock-free engine; `None` means "floor decides" (still
/// building), `Some(None)` allowed, `Some(Some(_))` blocked by that rule.
fn shared_block(
    url: &Url,
    source: &Url,
    rt: hiwave_shield::ResourceType,
) -> Option<Option<hiwave_shield::BlockMatch>> {
    let engine = shield_worker()?;
    Some(engine.check(url, source, rt))
}

/// Map the loader's fetch destination onto adblock-rust's resource type.
fn dest_to_shield(dest: RequestDestination) -> hiwave_shield::ResourceType {
    use hiwave_shield::ResourceType as R;
    match dest {
        RequestDestination::Document => R::Document,
        RequestDestination::Iframe => R::Subdocument,
        RequestDestination::Style => R::Stylesheet,
        RequestDestination::Script => R::Script,
        RequestDestination::Image => R::Image,
        RequestDestination::Font => R::Font,
        RequestDestination::Other => R::Other,
        RequestDestination::Video | RequestDestination::Audio => R::Media,
        // Filter lists key script requests on `$xmlhttprequest`; fetch() is
        // the same class of request.
        RequestDestination::Fetch | RequestDestination::Xhr => R::Xhr,
        RequestDestination::WebSocket => R::WebSocket,
    }
}

/// Per-destination attempted/blocked counters — the census the privacy pin
/// requires so the board can separate "tracker blocked" (working as
/// intended) from "site failed".
#[derive(Default)]
pub struct ShieldCensus {
    attempted: [AtomicU64; 8],
    blocked: [AtomicU64; 8],
    /// Requests that passed unchecked while the filter engine was still
    /// building at startup (the allow-until-ready window).
    pub engine_pending: AtomicU64,
}

impl ShieldCensus {
    fn idx(dest: RequestDestination) -> usize {
        match dest {
            RequestDestination::Document => 0,
            RequestDestination::Style => 1,
            RequestDestination::Script => 2,
            RequestDestination::Image => 3,
            RequestDestination::Font => 4,
            // Media counts with Other, where it was before it had destinations of its own; so do sockets.
            RequestDestination::Other
            | RequestDestination::Iframe
            | RequestDestination::Video
            | RequestDestination::Audio
            | RequestDestination::WebSocket => 5,
            RequestDestination::Fetch => 6,
            RequestDestination::Xhr => 7,
        }
    }
    fn attempted(&self, d: RequestDestination) {
        self.attempted[Self::idx(d)].fetch_add(1, Ordering::Relaxed);
    }
    fn blocked(&self, d: RequestDestination) {
        self.blocked[Self::idx(d)].fetch_add(1, Ordering::Relaxed);
    }
    /// (attempted, blocked) per destination, in enum order.
    pub fn snapshot(&self) -> [(u64, u64); 8] {
        std::array::from_fn(|i| {
            (
                self.attempted[i].load(Ordering::Relaxed),
                self.blocked[i].load(Ordering::Relaxed),
            )
        })
    }
}

impl Default for ShieldInterceptHandler {
    fn default() -> Self {
        Self::new()
    }
}

/// Create a request interceptor with the default shield handler.
pub fn create_shield_interceptor() -> rustkit_net::RequestInterceptor {
    let handler = ShieldInterceptHandler::new();
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(handler));
    interceptor
}

/// Create a request interceptor with a shared counter.
pub fn create_shield_interceptor_with_counter(
    counter: Arc<AtomicU64>,
) -> rustkit_net::RequestInterceptor {
    let handler = ShieldInterceptHandler::with_counter(counter);
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(handler));
    interceptor
}

/// Create a request interceptor with a shared counter and a shared on/off switch.
pub fn create_shield_interceptor_with_switch(
    counter: Arc<AtomicU64>,
    enabled: Arc<AtomicBool>,
) -> rustkit_net::RequestInterceptor {
    let handler = ShieldInterceptHandler::with_counter_and_switch(counter, enabled);
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(handler));
    interceptor
}

/// The content view's interceptor: a shared counter, the Settings on/off switch, the per-site
/// exception list and the sites the user blocked.
pub fn create_shield_interceptor_for_view(
    counter: Arc<AtomicU64>,
    enabled: Arc<AtomicBool>,
    exceptions: SiteExceptions,
    blocked_sites: BlockedSites,
) -> rustkit_net::RequestInterceptor {
    let handler = ShieldInterceptHandler::with_counter_and_switch(counter, enabled)
        .with_site_exceptions(exceptions)
        .with_blocked_sites(blocked_sites);
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(handler));
    interceptor
}

/// Create a request interceptor with a blocked callback.
pub fn create_shield_interceptor_with_callback<F>(
    on_blocked: F,
) -> rustkit_net::RequestInterceptor
where
    F: Fn(&str) + Send + Sync + 'static,
{
    let handler = ShieldInterceptHandler::new().with_on_blocked(on_blocked);
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(handler));
    interceptor
}

/// The first party a request is judged against: the document that made it, which the loader
/// carries as the referrer (the document's URL, whatever its referrer policy sends as a header).
/// A request with none (a view loaded without a URL) gets an opaque first party that matches no
/// site, so every third-party rule applies to it, as for a document whose origin is opaque.
/// Judging it against its own URL made it first-party to itself and turned the `$third-party`
/// defaults off there (R1 on #1132).
fn first_party(request: &Request) -> Url {
    match &request.referrer {
        Some(referrer) => referrer.clone(),
        None => Url::parse("https://opaque.invalid/").expect("a constant URL"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::Method;
    use rustkit_net::RequestId;
    use url::Url;

    fn test_request(url_str: &str) -> Request {
        test_request_with(url_str, RequestDestination::Other, None)
    }

    fn test_request_with(
        url_str: &str,
        destination: RequestDestination,
        referrer: Option<&str>,
    ) -> Request {
        Request {
            id: RequestId::new(),
            url: Url::parse(url_str).unwrap(),
            method: Method::GET,
            headers: Default::default(),
            body: None,
            timeout: None,
            credentials: Default::default(),
            referrer: referrer.map(|r| Url::parse(r).unwrap()),
            referrer_policy: Default::default(),
            destination,
            mode: None,
            container: Default::default(),
            image_set: false,
            blob: None,
            is_replay_proxied: false,
            cache_site: None,
            frame_src: None,
            cookie_site: Default::default(),
            user_activation: false,
        }
    }

    /// EasyList's `$websocket` rules judge a page's sockets, and `$xmlhttprequest` ones do not.
    #[test]
    fn a_socket_is_judged_as_a_websocket() {
        assert!(matches!(dest_to_shield(RequestDestination::WebSocket), ShieldResourceType::WebSocket));
    }

    #[test]
    fn test_resource_type_detection() {
        let js_req = test_request("https://example.com/script.js");
        assert!(matches!(
            ShieldInterceptHandler::guess_resource_type(&js_req),
            ShieldResourceType::Script
        ));

        let css_req = test_request("https://example.com/style.css");
        assert!(matches!(
            ShieldInterceptHandler::guess_resource_type(&css_req),
            ShieldResourceType::Stylesheet
        ));

        let img_req = test_request("https://example.com/image.png");
        assert!(matches!(
            ShieldInterceptHandler::guess_resource_type(&img_req),
            ShieldResourceType::Image
        ));

        let track_req = test_request("https://example.com/pixel/track");
        assert!(matches!(
            ShieldInterceptHandler::guess_resource_type(&track_req),
            ShieldResourceType::Xhr
        ));
    }

    #[test]
    fn dest_to_shield_covers_every_fetch_destination() {
        // A missing arm would fail to compile; pin the adblock strings the
        // EasyList `$type` options expect — including Fetch/Xhr → xmlhttprequest.
        assert!(matches!(
            dest_to_shield(RequestDestination::Document),
            hiwave_shield::ResourceType::Document
        ));
        assert!(matches!(
            dest_to_shield(RequestDestination::Style),
            hiwave_shield::ResourceType::Stylesheet
        ));
        assert!(matches!(
            dest_to_shield(RequestDestination::Script),
            hiwave_shield::ResourceType::Script
        ));
        assert!(matches!(
            dest_to_shield(RequestDestination::Image),
            hiwave_shield::ResourceType::Image
        ));
        assert!(matches!(
            dest_to_shield(RequestDestination::Font),
            hiwave_shield::ResourceType::Font
        ));
        assert!(matches!(
            dest_to_shield(RequestDestination::Other),
            hiwave_shield::ResourceType::Other
        ));
        assert!(matches!(
            dest_to_shield(RequestDestination::Fetch),
            hiwave_shield::ResourceType::Xhr
        ));
        assert!(matches!(
            dest_to_shield(RequestDestination::Xhr),
            hiwave_shield::ResourceType::Xhr
        ));
    }

    /// A frame's document is what the lists call `$subdocument`: such a rule applies to it, and one for another type or
    /// one that leaves frames out does not.
    #[test]
    fn a_frames_document_is_filtered_as_a_subdocument() {
        let shield = hiwave_shield::AdBlocker::with_rules(&[
            "||frames-only.example^$subdocument",
            "||no-frames.example^$~subdocument",
            "||other-only.example^$other",
            "||every-type.example^",
            "@@||allowed.example/embed^$subdocument",
            "||allowed.example^",
        ]);
        let page = Url::parse("https://news.example/").unwrap();
        let blocked = |url: &str, dest| shield.should_block(&Url::parse(url).unwrap(), &page, dest_to_shield(dest));
        use RequestDestination as D;
        assert!(blocked("https://frames-only.example/ad", D::Iframe));
        assert!(!blocked("https://frames-only.example/ad", D::Script));
        assert!(!blocked("https://no-frames.example/player", D::Iframe));
        assert!(blocked("https://no-frames.example/player", D::Script));
        assert!(!blocked("https://other-only.example/x", D::Iframe));
        assert!(blocked("https://every-type.example/x", D::Iframe));
        assert!(!blocked("https://allowed.example/embed", D::Iframe), "an exception for frames");
        assert!(blocked("https://allowed.example/embed", D::Script));
    }

    #[test]
    fn top_level_documents_are_never_blocked() {
        // EasyList carries host rules that match ad-tech origins a user may
        // still navigate to. The interceptor must refuse to block Document
        // even when the host is on the domain floor / EasyList.
        let handler = ShieldInterceptHandler::new();
        let action = handler.intercept(&test_request_with(
            "https://doubleclick.net/",
            RequestDestination::Document,
            None,
        ));
        assert!(matches!(action, InterceptAction::Allow));
        assert_eq!(handler.blocked_count(), 0);
        let census = handler.census_snapshot();
        assert_eq!(census[0].0, 1, "document attempts are still counted");
        assert_eq!(census[0].1, 0, "documents must never enter blocked");
    }

    #[test]
    fn known_tracker_subresources_are_blocked() {
        // Deterministic regardless of EasyList readiness: the pending floor
        // is the compiled engine's own defaults (SH2), so both paths agree.
        // Either path must Block before bytes.
        let handler = ShieldInterceptHandler::new();
        let action = handler.intercept(&test_request_with(
            "https://doubleclick.net/pagead.js",
            RequestDestination::Script,
            Some("https://news.example/"),
        ));
        // Before the lists are ready: the floor and the default rule it shares with the engine. Once ready,
        // with no `name_matched_rules()` (these tests never call it), two
        // lists name neither list nor rule; with no lists on disk the engine
        // is the defaults, one list that names its rule.
        match action {
            InterceptAction::BlockedBy(reason) => assert!(
                reason.list == "domain-floor" && reason.rule.as_deref() == Some("||doubleclick.net^$third-party")
                    || reason.list == hiwave_shield::UNATTRIBUTED && reason.rule.is_none()
                    || reason.list == "HiWave defaults" && reason.rule.as_deref() == Some("||doubleclick.net^$third-party"),
                "{reason:?}"
            ),
            other => panic!("not blocked with a reason: {other:?}"),
        }
        assert_eq!(handler.blocked_count(), 1);
        let census = handler.census_snapshot();
        assert_eq!(census[2].0, 1, "script attempted");
        assert_eq!(census[2].1, 1, "script blocked");
    }

    /// SH1, end to end through the app's own worker and the lists on disk: once the engine is
    /// READY (the test waits for it, bounded, instead of racing it) the bare floor host is still
    /// blocked, which the lists alone did not do (EasyList names `ad.doubleclick.net`, not the
    /// bare host), and what a captcha or a login needs is still allowed.
    #[test]
    fn the_ready_engine_still_blocks_the_bare_floor_host_and_allows_captchas_and_logins() {
        let source = Url::parse("https://news.example/").unwrap();
        let ask = |url: &str, rt: hiwave_shield::ResourceType| {
            let url = Url::parse(url).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
            loop {
                if let Some(verdict) = shared_block(&url, &source, rt) {
                    return verdict;
                }
                assert!(std::time::Instant::now() < deadline, "the filter engine never became ready: {url}");
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        };
        use hiwave_shield::ResourceType as R;
        // A list really loaded (Prometheus #1058 nit 1): `READY` is also set when no list was on
        // disk and the engine fell back to the built-in rules alone, which would make the rest of
        // this test prove nothing. `track.adform.net` is blocked by EasyList and by no built-in
        // rule, so when the lists are cached it must be blocked here. (Nothing cached: say so.)
        let cached = dirs::data_local_dir()
            .map(|d| d.join("hiwave").join("filter-lists").join("easylist.txt"))
            .is_some_and(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 100_000));
        if cached {
            assert!(ask("https://track.adform.net/x.js", R::Script).is_some(), "EasyList is cached, so the engine must have loaded it");
        } else {
            eprintln!("NOTE: no cached EasyList: this run proves the defaults-only fallback, not the union");
        }
        assert!(ask("https://doubleclick.net/pagead.js", R::Script).is_some(), "the bare floor host is blocked");
        assert!(ask("https://www.google.com/recaptcha/api2/aframe", R::Subdocument).is_none(), "a captcha frame is allowed");
        assert!(ask("https://www.google.com/recaptcha/api2/anchor?k=1", R::Subdocument).is_none(), "the reCAPTCHA anchor is allowed");
        assert!(ask("https://hcaptcha.com/1/api.js", R::Script).is_none(), "hCaptcha is allowed");
        assert!(ask("https://connect.facebook.net/en_US/sdk.js", R::Script).is_none(), "the Facebook SDK is allowed");
        assert!(ask("https://news.example/app.js", R::Script).is_none(), "a first-party script is allowed");
    }

    #[test]
    fn subdomain_of_a_blocked_host_is_blocked_by_the_floor() {
        let handler = ShieldInterceptHandler::new();
        let blocked = |url: &str| {
            handler
                .pending_floor(&test_request_with(url, RequestDestination::Script, Some("https://news.example/")))
                .is_some()
        };
        assert!(blocked("https://secure.adnxs.com/a.js"));
        assert!(blocked("https://ADNXS.COM/a.js"));
        assert!(!blocked("https://not-adnxs.com/a.js"));
        assert!(!blocked("https://example.com/a.js"));
    }

    #[test]
    fn benign_subresources_are_allowed() {
        let handler = ShieldInterceptHandler::new();
        let action = handler.intercept(&test_request_with(
            "https://example.com/app.js",
            RequestDestination::Script,
            Some("https://example.com/"),
        ));
        assert!(matches!(action, InterceptAction::Allow));
        assert_eq!(handler.blocked_count(), 0);
    }

    #[test]
    fn disabled_handler_allows_even_known_trackers() {
        let handler = ShieldInterceptHandler::new();
        handler.set_enabled(false);
        let action = handler.intercept(&test_request_with(
            "https://doubleclick.net/pagead.js",
            RequestDestination::Script,
            Some("https://news.example/"),
        ));
        assert!(matches!(action, InterceptAction::Allow));
        assert_eq!(handler.blocked_count(), 0);
        let census = handler.census_snapshot();
        assert_eq!(census[2].0, 1, "attempts still counted while disabled");
        assert_eq!(census[2].1, 0);
    }

    /// A redirect's target gets the same verdict as a request, and the census counts the request once.
    #[test]
    fn a_redirect_hop_is_judged_but_is_no_new_attempt() {
        let handler = ShieldInterceptHandler::new();
        let page = Some("https://news.example/");
        let ask = |url: &str| test_request_with(url, RequestDestination::Image, page);
        assert!(matches!(handler.intercept(&ask("https://news.example/out?to=ad")), InterceptAction::Allow));
        assert!(matches!(handler.intercept_hop(&ask("https://news.example/again")), InterceptAction::Allow));
        assert!(matches!(handler.intercept_hop(&ask("https://doubleclick.net/pixel.gif")), InterceptAction::BlockedBy(_)));
        // A cached response's hop: judged, and counted where the request is refused for good.
        assert!(matches!(handler.judge(&ask("https://doubleclick.net/pixel.gif")), InterceptAction::BlockedBy(_)));
        assert_eq!(handler.census_snapshot()[3], (1, 1));
        assert_eq!(handler.blocked_count(), 1);
    }

    /// An exception holds for where a redirect leads as for where it starts: the page's site decides.
    #[test]
    fn a_redirect_on_an_excepted_site_may_lead_to_a_tracker() {
        let (handler, exceptions) = excepting(&["yahoo.com"]);
        let hop = test_request_with("https://doubleclick.net/pixel.gif", RequestDestination::Image, Some("https://www.yahoo.com/"));
        handler.top_level_committed(&Url::parse("https://www.yahoo.com/").unwrap());
        assert!(matches!(handler.intercept_hop(&hop), InterceptAction::Allow));
        exceptions.remove("yahoo.com");
        assert!(matches!(handler.intercept_hop(&hop), InterceptAction::BlockedBy(_)));
    }

    /// SHIELD-SETTING-UNWIRED: the switch a view's handler is built with is the Settings switch, so
    /// turning it off (or back on) reaches a handler that is already intercepting.
    #[test]
    fn a_shared_switch_turns_a_live_handler_off_and_on() {
        let switch = Arc::new(AtomicBool::new(true));
        let handler = ShieldInterceptHandler::with_counter_and_switch(Arc::new(AtomicU64::new(0)), switch.clone());
        let tracker = || {
            test_request_with(
                "https://doubleclick.net/pagead.js",
                RequestDestination::Script,
                Some("https://news.example/"),
            )
        };
        assert!(matches!(handler.intercept(&tracker()), InterceptAction::BlockedBy(_)), "on: blocked");
        switch.store(false, Ordering::Relaxed);
        assert!(matches!(handler.intercept(&tracker()), InterceptAction::Allow), "off: allowed");
        switch.store(true, Ordering::Relaxed);
        assert!(matches!(handler.intercept(&tracker()), InterceptAction::BlockedBy(_)), "on again: blocked");
        assert_eq!(handler.blocked_count(), 2);
    }

    /// SH2: the pending floor and the compiled defaults say the same thing about the same request,
    /// so a page does not behave differently before and after the filter lists are ready.
    #[test]
    fn the_pending_floor_agrees_with_the_defaults_engine() {
        let handler = ShieldInterceptHandler::new();
        let defaults = hiwave_shield::AdBlocker::new();
        let page = "https://news.example/";
        let cases = [
            ("https://mixpanel.com/lib.js", "https://mixpanel.com/"),
            ("https://mixpanel.com/lib.js", page),
            ("https://connect.facebook.net/en_US/sdk.js", page),
            ("https://www.criteo.com/ads.js", page),
            ("https://static.criteo.com/sync", page),
            ("https://www.googletagmanager.com/gtm.js?id=GTM-1", page),
            ("https://doubleclick.net/pagead.js", page),
            ("https://example.com/app.js", page),
        ];
        let mut differ = Vec::new();
        for (url, source) in cases {
            let request = test_request_with(url, RequestDestination::Script, Some(source));
            let floor = handler.pending_floor(&request).is_some();
            let engine = defaults
                .check(&Url::parse(url).unwrap(), &Url::parse(source).unwrap(), hiwave_shield::ResourceType::Script)
                .is_some();
            if floor != engine {
                differ.push(format!("{url} from {source}: floor {floor}, defaults engine {engine}"));
            }
        }
        assert!(differ.is_empty(), "{}", differ.join("
"));
    }

    /// A request with no first party (a view loaded without a URL passes no referrer) is judged
    /// against an opaque first party that matches no site, so every `$third-party` default applies
    /// (R1 LOW on #1132). It was judged against its own URL, which made it first-party to itself and
    /// turned every default off there.
    #[test]
    fn a_request_with_no_first_party_still_meets_the_third_party_defaults() {
        let handler = ShieldInterceptHandler::new();
        for url in ["https://doubleclick.net/pagead.js", "https://mixpanel.com/lib.js"] {
            let request = test_request_with(url, RequestDestination::Script, None);
            assert!(handler.pending_floor(&request).is_some(), "{url} with no first party was allowed");
        }
        let own = test_request_with("https://mixpanel.com/lib.js", RequestDestination::Script, Some("https://mixpanel.com/"));
        assert!(handler.pending_floor(&own).is_none(), "a site's own script was blocked");
    }

    fn excepting(sites: &[&str]) -> (ShieldInterceptHandler, SiteExceptions) {
        let exceptions = SiteExceptions::from_sites(sites.iter().copied());
        let handler = ShieldInterceptHandler::with_counter(Arc::new(AtomicU64::new(0)))
            .with_site_exceptions(exceptions.clone());
        (handler, exceptions)
    }

    fn blocked(handler: &ShieldInterceptHandler, url: &str, dest: RequestDestination, referrer: &str) -> bool {
        !matches!(handler.intercept(&test_request_with(url, dest, Some(referrer))), InterceptAction::Allow)
    }

    /// Per-site exceptions key on the TOP-LEVEL page: on an excepted site every subresource is
    /// allowed, an ad iframe's own requests included (their referrer is the iframe, not the page).
    /// The same tracker on any other page stays blocked.
    #[test]
    fn an_excepted_top_level_site_allows_its_whole_page_and_nothing_else() {
        let (handler, _) = excepting(&["yahoo.com"]);
        let tracker = "https://doubleclick.net/pagead.js";
        handler.top_level_committed(&Url::parse("https://www.yahoo.com/").unwrap());
        assert_eq!(handler.top_site().as_deref(), Some("yahoo.com"));
        assert!(!blocked(&handler, tracker, RequestDestination::Script, "https://www.yahoo.com/"));
        assert!(!blocked(&handler, tracker, RequestDestination::Script, "https://ads.adnxs.com/frame.html"), "in an ad iframe");
        assert!(!blocked(&handler, "https://ads.adnxs.com/frame.html", RequestDestination::Iframe, "https://www.yahoo.com/"));
        assert_eq!(handler.blocked_count(), 0);

        handler.top_level_committed(&Url::parse("https://news.example/").unwrap());
        assert!(blocked(&handler, tracker, RequestDestination::Script, "https://news.example/"));
        // A page iframing the excepted site is not excepted: only the top-level page counts.
        assert!(blocked(&handler, tracker, RequestDestination::Script, "https://www.yahoo.com/embed"));
    }

    /// A redirect to another site moves the page to that site: the engine reports the URL it
    /// committed, after redirects.
    #[test]
    fn the_committed_url_decides_not_the_requested_one() {
        let (handler, _) = excepting(&["yahoo.com"]);
        handler.top_level_committed(&Url::parse("https://www.yahoo.com/").unwrap());
        handler.top_level_committed(&Url::parse("https://news.example/landing").unwrap());
        assert!(blocked(&handler, "https://doubleclick.net/a.js", RequestDestination::Script, "https://news.example/landing"));
        handler.top_level_committed(&Url::parse("data:text/html,x").unwrap());
        assert_eq!(handler.top_site(), None, "a data: page is on no site");
        assert!(blocked(&handler, "https://doubleclick.net/a.js", RequestDestination::Script, "https://news.example/"));
    }

    /// The engine commits about:blank for an internal page (new tab, error page): the excepted
    /// site before it must not carry over.
    #[test]
    fn an_internal_page_after_an_excepted_site_is_blocked_again() {
        let (handler, _) = excepting(&["yahoo.com"]);
        handler.top_level_committed(&Url::parse("https://www.yahoo.com/").unwrap());
        assert!(!blocked(&handler, "https://doubleclick.net/a.js", RequestDestination::Script, "https://www.yahoo.com/"));
        handler.top_level_committed(&Url::parse("about:blank").unwrap());
        assert_eq!(handler.top_site(), None);
        assert!(blocked(&handler, "https://doubleclick.net/a.js", RequestDestination::Script, "about:blank"));
    }

    /// The list is the app's: adding or removing a site reaches a view that is already open.
    #[test]
    fn a_live_view_follows_edits_to_the_shared_list() {
        let (handler, exceptions) = excepting(&[]);
        handler.top_level_committed(&Url::parse("https://www.bbc.co.uk/news").unwrap());
        let tracker = "https://doubleclick.net/a.js";
        assert!(blocked(&handler, tracker, RequestDestination::Script, "https://www.bbc.co.uk/news"));
        exceptions.add("bbc.co.uk");
        assert!(!blocked(&handler, tracker, RequestDestination::Script, "https://www.bbc.co.uk/news"));
        exceptions.add("itv.co.uk");
        exceptions.remove("bbc.co.uk");
        assert!(blocked(&handler, tracker, RequestDestination::Script, "https://www.bbc.co.uk/news"));
    }

    /// An excepted site gets no script filter: the shield is off for the page as a whole. The list and the
    /// switch are the app's own, so the next page follows an edit of either.
    #[test]
    fn a_page_on_an_excepted_site_has_no_script_filter() {
        let (switch, exceptions) = (Arc::new(AtomicBool::new(true)), SiteExceptions::from_sites(["example.com"]));
        let filter = script_filter(Some(switch.clone()), Some(exceptions.clone()));
        let filtered = |url: &str| !filter(&Url::parse(url).unwrap()).is_empty();
        let (page, news) = ("https://www.yahoo.com/", "https://news.yahoo.com/story");
        assert!(filtered(page) && filtered(news), "another site's exception changes nothing");
        exceptions.add("yahoo.com");
        assert!(!filtered(page) && !filtered(news), "excepted, subdomains too");
        exceptions.remove("yahoo.com");
        assert!(filtered(page), "no longer excepted");
        switch.store(false, Ordering::Relaxed);
        assert!(!filtered(page), "the shield is off");
    }

    /// A site the user blocked: nothing of it is loaded into any page, whatever a list or the user allows
    /// there. Its subdomains are the same site; a name that only ends alike is not.
    #[test]
    fn a_site_the_user_blocked_is_loaded_into_no_page() {
        let (switch, sites) = (Arc::new(AtomicBool::new(true)), BlockedSites::new());
        let exceptions = SiteExceptions::from_sites(["allowed.example"]);
        let handler = ShieldInterceptHandler::with_counter_and_switch(Arc::new(AtomicU64::new(0)), switch.clone())
            .with_site_exceptions(exceptions)
            .with_blocked_sites(sites.clone());
        use RequestDestination::*;
        let page = "https://news.example/";
        handler.top_level_committed(&Url::parse(page).unwrap());
        let of_the_site = ["https://blocked.test/a", "https://cdn.a.blocked.test/a", "http://BLOCKED.test:8080/a", "wss://live.blocked.test/a"];
        for url in of_the_site {
            assert!(!blocked(&handler, url, Script, page), "{url}: not blocked yet");
        }
        // What the app stores is what the user's tab showed.
        assert_eq!(sites.add("https://www.blocked.test/some/page"), Some(("blocked.test".into(), true)));
        for url in of_the_site {
            for dest in [Iframe, Style, Script, Image, Font, Other, Video, Audio, Fetch, Xhr, WebSocket] {
                assert!(blocked(&handler, url, dest, page), "{url} as {dest:?}");
                assert!(matches!(handler.intercept_hop(&test_request_with(url, dest, Some(page))), InterceptAction::BlockedBy(_)), "a redirect to {url}");
            }
            assert!(!blocked(&handler, url, Document, page), "{url}: a page the user goes to is shown");
        }
        for url in ["https://notblocked.test/a", "https://blocked.test.example/a", "https://blocked.example/a", "data:text/plain,blocked.test"] {
            assert!(!blocked(&handler, url, Script, page), "{url}");
        }
        let InterceptAction::BlockedBy(reason) = handler.intercept(&test_request_with(of_the_site[1], Script, Some(page))) else { panic!() };
        assert_eq!((reason.list.as_str(), reason.rule.as_deref()), (USER_LIST, Some("blocked.test")));

        // Before the filter lists' exceptions, and on a page whose site the user allowed.
        sites.add("segment.com");
        assert!(blocked(&handler, "https://cdn.segment.com/analytics-next/bundles/x.js", Script, page));
        handler.top_level_committed(&Url::parse("https://allowed.example/").unwrap());
        assert!(blocked(&handler, of_the_site[0], Script, "https://allowed.example/"));
        assert!(!blocked(&handler, "https://doubleclick.net/a.js", Script, "https://allowed.example/"), "the rest is allowed there");

        sites.remove("blocked.test");
        assert!(!blocked(&handler, of_the_site[0], Script, page), "unblocked, in a view that is open");
        sites.add("blocked.test");
        switch.store(false, Ordering::Relaxed);
        assert!(!blocked(&handler, of_the_site[0], Script, page), "the shield is off");
    }

    /// The hook travels through rustkit-net's interceptor to the shield handler.
    #[test]
    fn the_interceptor_hands_the_commit_to_the_shield() {
        let (handler, _) = excepting(&["127.0.0.1"]);
        let handler = Arc::new(handler);
        let mut interceptor = rustkit_net::RequestInterceptor::new();
        interceptor.add_handler(handler.clone());
        interceptor.top_level_committed(&Url::parse("http://127.0.0.1:8000/").unwrap());
        assert_eq!(handler.top_site().as_deref(), Some("127.0.0.1"));
        assert!(!blocked(&handler, "https://doubleclick.net/a.js", RequestDestination::Script, "http://127.0.0.1:8000/"));
        interceptor.top_level_committed(&Url::parse("http://localhost:8000/").unwrap());
        assert!(blocked(&handler, "https://doubleclick.net/a.js", RequestDestination::Script, "http://localhost:8000/"));
    }

    /// The count is the shown page's: only a committed top-level page starts it again, not the
    /// navigation's request and not an iframe's document.
    #[test]
    fn a_committed_page_starts_the_blocked_count_again() {
        let handler = ShieldInterceptHandler::with_counter(Arc::new(AtomicU64::new(0)));
        let page = Some("https://news.example/");
        let ad = test_request_with("https://doubleclick.net/a.js", RequestDestination::Script, page);
        let _ = handler.intercept(&ad);
        let _ = handler.intercept(&ad);
        let _ = handler.intercept(&test_request_with("https://news.example/f", RequestDestination::Iframe, page));
        let next = Url::parse("https://other.example/").unwrap();
        let _ = handler.intercept(&test_request_with(next.as_str(), RequestDestination::Document, page));
        assert_eq!(handler.blocked_count(), 2, "the old page is still shown");
        handler.top_level_committed(&next);
        assert_eq!(handler.blocked_count(), 0);
    }

    #[test]
    fn adblocker_is_send_and_sync_for_lock_free_parallel_matching() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<hiwave_shield::AdBlocker>();
    }
}
