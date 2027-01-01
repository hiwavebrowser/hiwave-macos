//! Which sockets a page may open. Chrome 148's answers: docs/diagnostics/2026-12-21/websocket_cft148.json
//! (`csp`, `secure`, `handshakes`).

use super::*;
use crate::{InterceptHandler, LoaderConfig, RequestInterceptor};
use rustkit_http::{CookieJar, CookieSource, SiteAccess};
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const GUARD: Duration = Duration::from_secs(20);

fn u(url: &str) -> Url {
    Url::parse(url).unwrap()
}

#[test]
fn connect_src_matches_sockets_as_chrome_does() {
    let table = [
        // page, source, socket, allowed
        ("http://127.0.0.1:81/", "'none'", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "'self'", "ws://127.0.0.1:81/ws", true),
        ("http://127.0.0.1:81/", "'self'", "ws://127.0.0.1:82/ws", false),
        ("http://127.0.0.1:81/", "*", "ws://127.0.0.1:81/ws", true),
        ("http://127.0.0.1:81/", "ws:", "ws://127.0.0.1:81/ws", true),
        ("http://127.0.0.1:81/", "wss:", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "http:", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "https:", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "ws://127.0.0.1:81", "ws://127.0.0.1:81/ws", true),
        ("http://127.0.0.1:81/", "http://127.0.0.1:81", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "wss://127.0.0.1:81", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "127.0.0.1:81", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "127.0.0.1:*", "ws://127.0.0.1:81/ws", false),
        ("http://127.0.0.1:81/", "ws://127.0.0.1:81/ws", "ws://127.0.0.1:81/ws", true),
        ("http://127.0.0.1:81/", "ws://127.0.0.1:81/other", "ws://127.0.0.1:81/ws", false),
        ("https://page.test/", "'self'", "wss://page.test/", true),
        ("https://page.test/", "*", "wss://page.test/", true),
        ("https://page.test/", "https:", "wss://page.test/", false),
        ("https://page.test/", "wss:", "wss://page.test/", true),
        ("https://page.test/", "ws:", "wss://page.test/", true),
        ("https://page.test/", "page.test", "wss://page.test/", false),
        ("https://page.test/", "https://page.test", "wss://page.test/", false),
        ("https://page.test/", "wss://page.test", "wss://page.test/", true),
        ("https://page.test/", "*.test", "wss://page.test/", false),
        // From the CSP3 matching rules, not recorded.
        ("https://page.test/", "wss://*.page.test", "wss://chat.page.test/x", true),
        ("https://page.test/", "wss://*.page.test", "wss://page.test/x", false),
        ("https://page.test/", "wss://*.page.test", "wss://evilpage.test/x", false),
        ("https://page.test/", "WSS://Chat.page.test/A/", "wss://chat.page.test/A/b", true),
        ("https://page.test/", "wss://chat.page.test/A/", "wss://chat.page.test/a/b", false),
        ("https://page.test/", "wss://chat.page.test", "wss://chat.page.test:444/", false),
        ("https://page.test/", "wss://chat.page.test:*", "wss://chat.page.test:444/", true),
        ("https://page.test/", "wss://[::1]:9", "wss://[::1]:9/", true),
    ];
    for (page, source, socket, allowed) in table {
        let policy = ConnectSrc::new([format!("img-src 'none'; Connect-Src {source}; font-src x").as_str()]);
        assert_eq!(policy.allows(&u(page), &u(socket)), allowed, "{page}: {source} for {socket}");
    }
}

#[test]
fn every_policy_must_allow_and_default_src_stands_in() {
    let allows = |policies: &[&str]| ConnectSrc::new(policies.iter().copied()).allows(&u("https://a.test/"), &u("wss://b.test/"));
    assert!(allows(&[]));
    assert!(allows(&["script-src 'none'; upgrade-insecure-requests"]));
    assert!(!allows(&["default-src 'self'"]));
    assert!(allows(&["default-src 'none'; connect-src wss:"]));
    // Another character takes its directive away, not the others of its policy.
    assert!(!allows(&["connect-src 'self'; report-uri /\u{fffd}"]));
    assert!(allows(&["connect-src 'self' \u{fffd}"]));
    assert!(!allows(&["connect-src wss:", "connect-src 'self'"]));
    assert!(!allows(&["connect-src wss:, connect-src 'self'"]));
    assert!(!allows(&["connect-src"]));
}

#[test]
fn what_never_reaches_the_network() {
    let check = |page: &str, socket: &str| FetchPolicy::for_page(u(page), None).check_web_socket(&u(socket), &ConnectSrc::default()).map(|u| u.to_string());
    assert_eq!(check("https://a.test/", "ws://b.test/"), Err(Denial::MixedContent));
    assert_eq!(check("https://a.test/", "ws://10.0.0.1/"), Err(Denial::MixedContent));
    assert_eq!(check("https://a.test/", "ws://printer.local/"), Err(Denial::MixedContent));
    // A frame with an http URL is held to the https page around it.
    let framed = FetchPolicy::for_page(u("http://b.test/"), None).held_to(Some(u("https://a.test/")));
    assert_eq!(framed.check_web_socket(&u("ws://b.test/"), &ConnectSrc::default()), Err(Denial::MixedContent));
    assert_eq!(check("https://a.test/", "wss://b.test/x"), Ok("https://b.test/x".into()));
    assert_eq!(check("https://a.test/", "ws://127.0.0.1:81/"), Ok("http://127.0.0.1:81/".into()));
    assert_eq!(check("https://a.test/", "ws://localhost:81/"), Ok("http://localhost:81/".into()));
    assert_eq!(check("http://a.test/", "ws://b.test/"), Ok("http://b.test/".into()));
    assert!(matches!(check("http://a.test/", "http://b.test/"), Err(Denial::Scheme(_))));
    for port in [1, 22, 25, 6667, 10080] {
        assert!(matches!(check("http://a.test/", &format!("ws://b.test:{port}/")), Err(Denial::Network(_))), "{port}");
    }
    let page = FetchPolicy::for_page(u("https://a.test/"), None);
    for socket in ["wss://b.test/", "wss://b.test:25/"] {
        assert_eq!(page.check_web_socket(&u(socket), &ConnectSrc::new(["connect-src 'self'"])), Err(Denial::Csp));
    }
}

struct Server {
    listener: TcpListener,
    port: u16,
}

async fn server() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    Server { listener, port }
}

impl Server {
    fn url(&self) -> Url {
        u(&format!("ws://127.0.0.1:{}/s", self.port))
    }
    async fn asked(&self) -> (TcpStream, String) {
        let (mut sock, _) = tokio::time::timeout(GUARD, self.listener.accept()).await.expect("a connection").unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(sock.read_u8().await.unwrap());
        }
        (sock, String::from_utf8(head).unwrap())
    }
    async fn nobody(&self) -> bool {
        tokio::time::timeout(Duration::from_millis(150), self.listener.accept()).await.is_err()
    }
}

type Told = Arc<Mutex<Option<Result<(), Denial>>>>;

fn start(policy: &Arc<FetchPolicy>, loader: &Arc<ResourceLoader>, url: Url) -> (Handle, Told) {
    start_under(ConnectSrc::default(), policy, loader, url)
}

fn start_under(connect_src: ConnectSrc, policy: &Arc<FetchPolicy>, loader: &Arc<ResourceLoader>, url: Url) -> (Handle, Told) {
    let told = Told::default();
    let tell = told.clone();
    let (handle, connection) = policy.clone().start_web_socket(
        loader.clone(),
        WebSocketRequest { url, protocols: Vec::new(), connect_src },
        Arc::new(|| {}),
        move |how| *tell.lock().unwrap() = Some(how.map_err(Clone::clone)),
    );
    tokio::spawn(connection);
    (handle, told)
}

async fn first(handle: &mut Handle) -> Incoming {
    let wait = async {
        loop {
            if let Some(item) = handle.next() {
                return item;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::time::timeout(GUARD, wait).await.expect("an item in time")
}

fn loader_with(config: LoaderConfig, interceptor: Option<RequestInterceptor>) -> Arc<ResourceLoader> {
    Arc::new(ResourceLoader::with_interceptor(config, interceptor).unwrap())
}

fn allow_loopback(mut policy: FetchPolicy) -> Arc<FetchPolicy> {
    policy.address_override = Some(AddressPolicy::Any);
    Arc::new(policy)
}

/// The same reach as a fetch(): a public page gets no private address, a page of this computer its own
/// port only. Only a test host's loader says otherwise.
#[tokio::test]
async fn private_addresses_are_the_pages_own_origin_only() {
    let s = server().await;
    let l = loader_with(LoaderConfig::default(), None);
    let own = format!("http://127.0.0.1:{}/", s.port);
    for page in ["http://a.test/", "http://127.0.0.1:1/"] {
        let (mut handle, told) = start(&Arc::new(FetchPolicy::for_page(u(page), None)), &l, s.url());
        assert_eq!(first(&mut handle).await, Incoming::failure());
        assert!(matches!(*told.lock().unwrap(), Some(Err(Denial::PrivateNetwork(_)))), "{page}");
        assert!(s.nobody().await, "{page}: a connection was made");
    }
    let (_handle, _) = start(&Arc::new(FetchPolicy::for_page(u(&own), None)), &l, s.url());
    let (_, head) = s.asked().await;
    assert!(head.contains(&format!("\r\nOrigin: http://127.0.0.1:{}\r\n", s.port)), "{head}");
    let test_host = loader_with(LoaderConfig { any_loopback_web_socket: true, ..LoaderConfig::default() }, None);
    let (_handle, _) = start(&Arc::new(FetchPolicy::for_page(u("http://127.0.0.1:1/"), None)), &test_host, s.url());
    s.asked().await;
}

/// Names that answer with the server's own address, alone or beside a public one.
struct Names;

impl rustkit_http::Resolve for Names {
    fn resolve<'a>(&'a self, host: &'a str, port: u16) -> rustkit_http::ResolveFuture<'a> {
        let ips: &[&str] = match host {
            "private.test" => &["127.0.0.1"],
            "mixed.test" => &["93.184.216.34", "127.0.0.1"],
            "mapped.test" => &["::ffff:127.0.0.1"],
            _ => &[],
        };
        let out = ips.iter().map(|ip| std::net::SocketAddr::new(ip.parse().unwrap(), port)).collect();
        Box::pin(async move { Ok(out) })
    }
}

/// However the address is written, and whatever name leads to it. The control: the same server is
/// reached by its own page.
#[tokio::test]
async fn no_spelling_and_no_name_reaches_another_servers_port() {
    let s = server().await;
    let l = Arc::new(ResourceLoader::new(LoaderConfig::default()).unwrap().with_resolver(Arc::new(Names)));
    let hosts = [
        "127.0.0.1", "127.1", "2130706433", "0x7f000001", "0177.0.0.1", "127.0.0.2", "0.0.0.0", "localhost", "LOCALHOST.", "a.localhost",
        "[::1]", "[::]", "[::ffff:127.0.0.1]", "[::ffff:7f00:1]", "10.0.0.1", "192.168.1.1", "169.254.169.254", "private.test", "mixed.test",
        "mapped.test",
    ];
    for page in ["http://a.test/", "http://127.0.0.1:1/", "http://localhost:1/"] {
        let policy = Arc::new(FetchPolicy::for_page(u(page), None));
        for host in hosts {
            let (mut handle, told) = start(&policy, &l, u(&format!("ws://{host}:{}/s", s.port)));
            assert_eq!(first(&mut handle).await, Incoming::failure(), "{page}: {host}");
            let how = told.lock().unwrap().clone();
            assert!(matches!(how, Some(Err(Denial::PrivateNetwork(_)))), "{page}: {host}: {how:?}");
        }
    }
    assert!(s.nobody().await, "a connection was made");
    let own = Arc::new(FetchPolicy::for_page(u(&format!("http://127.0.0.1:{}/", s.port)), None));
    let (_handle, _) = start(&own, &l, s.url());
    s.asked().await;
}

/// A handshake answered with a redirect ends there: its target is never asked.
#[tokio::test]
async fn a_redirect_leads_nowhere() {
    let (s, other) = (server().await, server().await);
    let own = Arc::new(FetchPolicy::for_page(u(&format!("http://127.0.0.1:{}/", s.port)), None));
    let (mut handle, _) = start(&own, &loader_with(LoaderConfig::default(), None), s.url());
    let (mut sock, _) = s.asked().await;
    let answer = format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/\r\nContent-Length: 0\r\n\r\n", other.port);
    sock.write_all(answer.as_bytes()).await.unwrap();
    assert_eq!(first(&mut handle).await, Incoming::failure());
    assert!(other.nobody().await && s.nobody().await);
}

#[tokio::test]
async fn cookies_go_to_the_pages_own_origin_only() {
    let s = server().await;
    let jar = Arc::new(CookieJar::default());
    jar.set(&u(&format!("http://127.0.0.1:{}/", s.port)), "c=1", CookieSource::Http, SiteAccess::SameSite);
    let l = loader_with(LoaderConfig { cookie_jar: Some(jar), ..LoaderConfig::default() }, None);
    let own = format!("http://127.0.0.1:{}/", s.port);
    // The last: the page's own origin, but in a frame on another site's page.
    for (page, top, sent) in [(own.clone(), None, true), ("http://a.test/".into(), None, false), (own, Some("http://a.test/"), false)] {
        let (url, top) = (u(&page), top.map(u));
        let site = CookieSite::of_documents(top.iter().chain([&url]).map(Some));
        let (_handle, _) = start(&allow_loopback(FetchPolicy::for_page(url.clone(), None).with_cookie_site(site)), &l, s.url());
        let (_, head) = s.asked().await;
        assert_eq!(head.contains("Cookie: c=1"), sent, "{page}: {head}");
        assert!(head.contains(&format!("\r\nOrigin: {}\r\n", u(&page).origin().ascii_serialization())), "{head}");
    }
}

struct Watch(Arc<Mutex<Vec<(String, RequestDestination, Option<Url>)>>>);

impl InterceptHandler for Watch {
    fn intercept(&self, request: &Request) -> InterceptAction {
        self.0.lock().unwrap().push((request.url.to_string(), request.destination, request.referrer.clone()));
        InterceptAction::Block
    }
}

#[tokio::test]
async fn the_shield_judges_a_socket_as_a_websocket() {
    let s = server().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut interceptor = RequestInterceptor::new();
    interceptor.add_handler(Arc::new(Watch(seen.clone())));
    let l = loader_with(LoaderConfig::default(), Some(interceptor));
    let (mut handle, told) = start(&allow_loopback(FetchPolicy::for_page(u("http://a.test/"), None)), &l, s.url());
    assert_eq!(first(&mut handle).await, Incoming::failure());
    assert_eq!(*told.lock().unwrap(), Some(Err(Denial::Shield(None))));
    assert_eq!(*seen.lock().unwrap(), [(s.url().to_string(), RequestDestination::WebSocket, Some(u("http://a.test/")))]);
    assert!(s.nobody().await);
}

/// Refused before any lookup or connection, not failed on the way.
fn refused_for_the_replay(told: &Told) -> bool {
    matches!(&*told.lock().unwrap(), Some(Err(Denial::Network(why))) if why.contains("no WebSocket in a replay"))
}

#[tokio::test]
async fn a_replayed_page_and_a_csp_refusal_reach_no_server() {
    let s = server().await;
    let own = format!("http://127.0.0.1:{}/", s.port);
    let replay = loader_with(LoaderConfig { replay_proxy: Some(u("http://127.0.0.1:9/")), ..LoaderConfig::default() }, None);
    let page = Arc::new(FetchPolicy::for_page(u(&own), None));
    // Its own port and another one of this computer, which only a test host's loader lets it reach.
    for url in [s.url(), u("ws://127.0.0.1:8/"), u("ws://203.0.113.1/")] {
        let (mut handle, told) = start(&page, &replay, url.clone());
        assert_eq!(first(&mut handle).await, Incoming::failure());
        assert!(refused_for_the_replay(&told), "{url}: {told:?}");
    }
    let (mut handle, _) = start_under(ConnectSrc::new(["connect-src 'none'"]), &page, &loader_with(LoaderConfig::default(), None), s.url());
    assert_eq!(first(&mut handle).await, Incoming::Blocked);
    assert!(s.nobody().await);
}

/// parity-capture's `--wpt`: the page's own server is the replay proxy, and the socket server has another port.
#[tokio::test]
async fn a_test_hosts_page_reaches_its_socket_server_beside_a_replay_proxy() {
    let s = server().await;
    let config = LoaderConfig { replay_proxy: Some(u("http://127.0.0.1:1/")), any_loopback_web_socket: true, ..LoaderConfig::default() };
    let l = Arc::new(ResourceLoader::new(config).unwrap().with_resolver(Arc::new(Names)));
    let page = Arc::new(FetchPolicy::for_page(u("http://127.0.0.1:1/"), None));
    // This computer's own addresses only, and by their own names: no other one, and no name that leads here.
    for host in ["203.0.113.1", "10.0.0.1", "192.168.1.1", "169.254.169.254", "0.0.0.0", "a.test", "private.test", "mixed.test"] {
        let (mut handle, told) = start(&page, &l, u(&format!("ws://{host}:{}/s", s.port)));
        assert_eq!(first(&mut handle).await, Incoming::failure(), "{host}");
        assert!(refused_for_the_replay(&told), "{host}: {told:?}");
    }
    assert!(s.nobody().await);
    let (_handle, _) = start(&page, &l, s.url());
    s.asked().await;
}

#[tokio::test]
async fn a_page_has_so_many_sockets_and_a_closed_one_makes_room() {
    let s = server().await;
    let mut policy = FetchPolicy::for_page(u(&format!("http://127.0.0.1:{}/", s.port)), None);
    // Not the process's places, which the other tests use too; and both ends are files of this process.
    policy.sockets.all = Arc::new(Semaphore::new(2 * MAX_SOCKETS_PER_PAGE));
    #[cfg(unix)]
    crate::raise_open_file_limit().unwrap();
    let policy = Arc::new(policy);
    let l = loader_with(LoaderConfig::default(), None);
    let mut open = Vec::new();
    for _ in 0..MAX_SOCKETS_PER_PAGE {
        open.push((start(&policy, &l, s.url()).0, s.asked().await));
    }
    let (mut over, told) = start(&policy, &l, s.url());
    assert_eq!(first(&mut over).await, Incoming::failure());
    assert_eq!(*told.lock().unwrap(), Some(Err(Denial::BudgetExhausted)));
    open.pop();
    let wait = async {
        while policy.sockets.slots.available_permits() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(GUARD, wait).await.expect("its place is free again");
    let (_handle, _) = start(&policy, &l, s.url());
    s.asked().await;
}

/// Two pages share what the process has: the refused socket fails as a connection does, whichever page asks.
#[tokio::test]
async fn all_pages_together_have_so_many_sockets() {
    let s = server().await;
    let all = Arc::new(Semaphore::new(3));
    let page = || {
        let mut policy = FetchPolicy::for_page(u(&format!("http://127.0.0.1:{}/", s.port)), None);
        policy.sockets.all = all.clone();
        Arc::new(policy)
    };
    let (one, two) = (page(), page());
    let l = loader_with(LoaderConfig::default(), None);
    let mut open = Vec::new();
    for policy in [&one, &one, &two] {
        open.push((start(policy, &l, s.url()).0, s.asked().await));
    }
    for policy in [&one, &two] {
        let (mut over, told) = start(policy, &l, s.url());
        assert_eq!(first(&mut over).await, Incoming::failure());
        assert_eq!(*told.lock().unwrap(), Some(Err(Denial::BudgetExhausted)));
    }
    assert!(s.nobody().await, "a refused socket makes no connection");
    // The first page closes one: its place is the second page's to take.
    open.remove(0);
    let wait = async {
        while all.available_permits() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(GUARD, wait).await.expect("its place is free again");
    let (_handle, _) = start(&two, &l, s.url());
    s.asked().await;
}

#[test]
fn sockets_leave_most_of_the_open_files() {
    assert_eq!(places_within(Some(256)), 64);
    assert_eq!(places_within(Some(10_240)), MAX_SOCKETS);
    assert_eq!(places_within(Some(u64::MAX)), MAX_SOCKETS);
    assert_eq!(places_within(None), MAX_SOCKETS);
    let (one, two) = (PageSockets::default(), PageSockets::default());
    assert!(Arc::ptr_eq(&one.all, &two.all), "one count for the process");
}

/// The page's policy is cancelled (a navigation): a handshake still out ends.
#[tokio::test]
async fn a_cancelled_page_opens_nothing() {
    let s = server().await;
    let policy = Arc::new(FetchPolicy::for_page(u(&format!("http://127.0.0.1:{}/", s.port)), None));
    let (mut handle, _) = start(&policy, &loader_with(LoaderConfig::default(), None), s.url());
    let (mut sock, _) = s.asked().await;
    policy.cancel();
    assert_eq!(first(&mut handle).await, Incoming::failure());
    let _ = sock.write_all(b"x").await;
    assert!(tokio::time::timeout(GUARD, sock.read_u8()).await.unwrap().is_err());
}
