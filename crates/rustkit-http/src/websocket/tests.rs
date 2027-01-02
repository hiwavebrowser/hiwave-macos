//! The handshake and the open connection, against a loopback server that sends what each test says.
//! What Chrome 148 does is in docs/diagnostics/2026-12-21/websocket_cft148.json.

use super::*;
use crate::SiteAccess;
use tokio::net::{TcpListener, TcpStream};

const GUARD: Duration = Duration::from_secs(20);

struct Server {
    listener: TcpListener,
    url: Url,
}

async fn server() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("ws://{}/chat?a=b", listener.local_addr().unwrap())).unwrap();
    Server { listener, url }
}

impl Server {
    /// The next connection and its request's head.
    async fn accept(&self) -> (TcpStream, String) {
        let (mut sock, _) = tokio::time::timeout(GUARD, self.listener.accept()).await.expect("a connection").unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(sock.read_u8().await.unwrap());
        }
        (sock, String::from_utf8(head).unwrap())
    }

    async fn upgraded(&self) -> TcpStream {
        let (mut sock, head) = self.accept().await;
        sock.write_all(answer(&head).as_bytes()).await.unwrap();
        sock
    }
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| l.split_once(": ").filter(|(n, _)| *n == name).map(|(_, v)| v))
}

fn answer(head: &str) -> String {
    let accept = accept_for(header(head, "Sec-WebSocket-Key").unwrap());
    format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n")
}

/// A client frame, unmasked: `(first byte, payload)`.
async fn frame_from(sock: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let read = async {
        let first = sock.read_u8().await.ok()?;
        let second = sock.read_u8().await.ok()?;
        assert!(second & 0x80 != 0, "a client frame is masked");
        let len = match second & 0x7f {
            126 => usize::from(sock.read_u16().await.ok()?),
            127 => sock.read_u64().await.ok()? as usize,
            n => usize::from(n),
        };
        let mut key = [0; 4];
        sock.read_exact(&mut key).await.ok()?;
        let mut payload = vec![0; len];
        sock.read_exact(&mut payload).await.ok()?;
        frame::mask(&mut payload, key, 0);
        Some((first, payload))
    };
    tokio::time::timeout(GUARD, read).await.expect("a frame in time")
}

fn budget() -> Arc<Budget> {
    Budget::new(64 * 1024 * 1024)
}

fn start_with(server: &Server, protocols: &[&str], budget: Arc<Budget>) -> Handle {
    let (handle, line) = line(budget, Arc::new(|| {}));
    let (url, protocols) = (server.url.clone(), protocols.iter().map(|p| p.to_string()).collect::<Vec<_>>());
    tokio::spawn(line.run(async move {
        let client = Client::new().unwrap();
        let ask = Handshake { url: &url, origin: "http://page.test", protocols: &protocols, accept_language: "en-US", site: &CookieSite::Unstated };
        client.open_websocket(&ask).await.map_err(|_| Incoming::failure())
    }));
    handle
}

fn start(server: &Server) -> Handle {
    start_with(server, &[], budget())
}

async fn next(handle: &mut Handle) -> Incoming {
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

fn open() -> Incoming {
    Incoming::Open { protocol: String::new() }
}

fn closed(code: u16, reason: &str) -> Incoming {
    Incoming::Closed { code, reason: reason.into(), clean: true, failed: false }
}

#[test]
fn rfc_6455_accept_example() {
    assert_eq!(accept_for("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

#[test]
fn websocket_urls_stand_for_http_urls() {
    let of = |u: &str| http_url(&Url::parse(u).unwrap()).map(|u| u.to_string());
    assert_eq!(of("ws://a.test/x?y").as_deref(), Some("http://a.test/x?y"));
    assert_eq!(of("wss://a.test:444/").as_deref(), Some("https://a.test:444/"));
    assert_eq!(of("https://a.test/"), None);
}

/// Chrome 148's header lines, in its order, without the extension this client does not have.
#[tokio::test]
async fn the_request_is_chromes_without_extensions() {
    let s = server().await;
    let _handle = start_with(&s, &["a", "b"], budget());
    let (_, head) = s.accept().await;
    let names: Vec<_> = head.lines().skip(1).filter_map(|l| l.split_once(": ")).map(|(n, _)| n).collect();
    let want = [
        "Host", "Connection", "Pragma", "Cache-Control", "User-Agent", "Upgrade", "Origin", "Sec-WebSocket-Version", "Accept-Encoding",
        "Accept-Language", "Sec-WebSocket-Key", "Sec-WebSocket-Protocol",
    ];
    assert_eq!(names, want);
    assert!(head.starts_with("GET /chat?a=b HTTP/1.1\r\n"));
    assert_eq!(header(&head, "Host"), Some(&s.url[url::Position::BeforeHost..url::Position::AfterPort]));
    assert_eq!(header(&head, "Origin"), Some("http://page.test"));
    assert_eq!(header(&head, "User-Agent"), Some(crate::default_user_agent().as_str()));
    assert_eq!(header(&head, "Sec-WebSocket-Protocol"), Some("a, b"));
    let key = base64::engine::general_purpose::STANDARD.decode(header(&head, "Sec-WebSocket-Key").unwrap()).unwrap();
    assert_eq!(key.len(), 16);
}

#[tokio::test]
async fn which_answers_open_a_connection() {
    let swap = |from: &'static str, to: &'static str| move |a: String| a.replace(from, to);
    type Change = Box<dyn Fn(String) -> String>;
    let cases: Vec<(&str, bool, Change)> = vec![
        ("ok", true, Box::new(|a| a)),
        ("upgrade-case", true, Box::new(swap("websocket", "WebSocket"))),
        ("connection-list", true, Box::new(swap("Connection: Upgrade", "Connection: keep-alive, upgrade"))),
        ("status-101-http10", true, Box::new(swap("HTTP/1.1", "HTTP/1.0"))),
        ("accept-space", true, Box::new(swap("Accept: ", "Accept:    "))),
        ("no-accept", false, Box::new(swap("Sec-WebSocket-Accept", "X-Accept"))),
        ("bad-accept", false, Box::new(swap("Accept: ", "Accept: A"))),
        ("accept-twice", false, Box::new(|a| a.replace("\r\n\r\n", "\r\nSec-WebSocket-Accept: x\r\n\r\n"))),
        ("no-upgrade", false, Box::new(swap("Upgrade: websocket\r\n", ""))),
        ("upgrade-other", false, Box::new(swap("websocket", "h2c"))),
        ("upgrade-twice", false, Box::new(swap("Connection:", "Upgrade: websocket\r\nConnection:"))),
        ("no-connection", false, Box::new(swap("Connection: Upgrade\r\n", ""))),
        ("status-200", false, Box::new(swap("101 Switching Protocols", "200 OK"))),
        ("status-302", false, Box::new(swap("101 Switching Protocols", "302 Found\r\nLocation: /"))),
        ("interim-100", false, Box::new(|a| format!("HTTP/1.1 100 Continue\r\n\r\n{a}"))),
        ("extension", false, Box::new(swap("Connection:", "Sec-WebSocket-Extensions: permessage-deflate\r\nConnection:"))),
        ("extension-empty", false, Box::new(swap("Connection:", "Sec-WebSocket-Extensions:\r\nConnection:"))),
        ("protocol-unasked", false, Box::new(swap("Connection:", "Sec-WebSocket-Protocol: zz\r\nConnection:"))),
        ("protocol-empty", false, Box::new(swap("Connection:", "Sec-WebSocket-Protocol:\r\nConnection:"))),
        ("nothing", false, Box::new(|_| String::new())),
        ("endless-head", false, Box::new(|_| format!("HTTP/1.1 101 x\r\nX: {}", "y".repeat(MAX_HEAD)))),
    ];
    let s = server().await;
    for (name, opens, change) in cases {
        let mut handle = start(&s);
        let (mut sock, head) = s.accept().await;
        let _ = sock.write_all(change(answer(&head)).as_bytes()).await;
        if !opens {
            let _ = sock.shutdown().await;
        }
        assert_eq!(next(&mut handle).await, if opens { open() } else { Incoming::failure() }, "{name}");
    }
}

#[tokio::test]
async fn the_subprotocol_is_one_of_those_asked_for() {
    let s = server().await;
    for (back, want) in [(Some("b"), Some("b")), (Some("B"), None), (Some("a, b"), None), (Some("c"), None), (None, None)] {
        let mut handle = start_with(&s, &["a", "b"], budget());
        let (mut sock, head) = s.accept().await;
        let line = back.map(|p| format!("\r\nSec-WebSocket-Protocol: {p}\r\n\r\n")).unwrap_or("\r\n\r\n".into());
        sock.write_all(answer(&head).replace("\r\n\r\n", &line).as_bytes()).await.unwrap();
        let want = want.map_or(Incoming::failure(), |p| Incoming::Open { protocol: p.into() });
        assert_eq!(next(&mut handle).await, want, "{back:?}");
    }
}

#[tokio::test]
async fn cookies_go_and_come_as_for_the_http_url() {
    // Asked by the page itself, and by another site's: a cookie without `SameSite` is not for that one (Chrome 148,
    // samesite_cases.json "WebSocket, other site"), neither to send nor to keep.
    for ours in [true, false] {
        let s = server().await;
        let jar = Arc::new(crate::CookieJar::default());
        let page = http_url(&s.url).unwrap();
        jar.set(&page, "c=1; HttpOnly", CookieSource::Http, SiteAccess::SameSite);
        let client = Client::new().unwrap().with_cookies(Some(jar.clone()));
        let url = s.url.clone();
        let other = Url::parse("http://other.test/").unwrap();
        let site = CookieSite::of_documents([Some(if ours { &page } else { &other })]);
        let asking = tokio::spawn(async move {
            let ask = Handshake { url: &url, origin: "null", protocols: &[], accept_language: "en", site: &site };
            client.open_websocket(&ask).await.map(|_| ())
        });
        let (mut sock, head) = s.accept().await;
        assert_eq!(header(&head, "Cookie"), ours.then_some("c=1"));
        sock.write_all(answer(&head).replace("\r\n\r\n", "\r\nSet-Cookie: w=5\r\n\r\n").as_bytes()).await.unwrap();
        asking.await.unwrap().unwrap();
        assert_eq!(jar.header_for(&page, true, SiteAccess::SameSite).as_deref(), ours.then_some("w=5"));
    }
}

/// A cookie's bytes beyond ASCII go and come as they are, and nothing else ends its line either.
#[tokio::test]
async fn a_cookies_bytes_are_left_as_they_are() {
    let page = Url::parse("http://a.test/").unwrap();
    let ask = Handshake { url: &page, origin: "o\r\nX: 1", protocols: &["p\nY: 1".into()], accept_language: "e\0n", site: &CookieSite::User };
    let head = request_head("x", &ask, &page, "k", Some(HeaderValue::from_bytes(b"a=\xe9; b=\xc3\xa9").unwrap()));
    let head = head.escape_ascii().to_string();
    for line in [r"Cookie: a=\xe9; b=\xc3\xa9", "Origin: oX: 1", "Accept-Language: en", "Sec-WebSocket-Protocol: pY: 1"] {
        assert!(head.contains(&format!(r"\r\n{line}\r\n")), "{line} in {head}");
    }
    let (_, headers, early) = read_head(&mut &b"HTTP/1.1 101 x\r\nSet-Cookie: a=\xe9; Path=/\r\n\r\nrest"[..]).await.unwrap();
    assert_eq!(headers.get("set-cookie").unwrap().as_bytes(), b"a=\xe9; Path=/");
    assert_eq!(early, b"rest");
}

#[tokio::test]
async fn frames_right_behind_the_head_are_heard() {
    let s = server().await;
    let mut handle = start(&s);
    let (mut sock, head) = s.accept().await;
    sock.write_all(&[answer(&head).as_bytes(), b"\x81\x02hi"].concat()).await.unwrap();
    assert_eq!(next(&mut handle).await, open());
    assert_eq!(next(&mut handle).await, Incoming::Text("hi".into()));
}

#[tokio::test]
async fn messages_go_out_in_order_and_a_ping_is_answered() {
    let s = server().await;
    let mut handle = start(&s);
    let mut sock = s.upgraded().await;
    assert_eq!(next(&mut handle).await, open());
    let big = vec![5u8; 200_000];
    handle.command(Command::Text("é".into()));
    handle.command(Command::Binary(big.clone()));
    handle.command(Command::Text(String::new()));
    assert_eq!(frame_from(&mut sock).await, Some((0x81, "é".as_bytes().to_vec())));
    assert_eq!(frame_from(&mut sock).await, Some((0x82, big)));
    assert_eq!(frame_from(&mut sock).await, Some((0x81, vec![])));
    sock.write_all(b"\x89\x04ping").await.unwrap();
    assert_eq!(frame_from(&mut sock).await, Some((0x8a, b"ping".to_vec())));
    assert_eq!(handle.take_sent(), 200_002);
    assert_eq!(handle.take_sent(), 0);
}

#[tokio::test]
async fn the_page_closes() {
    let s = server().await;
    let mut handle = start(&s);
    let mut sock = s.upgraded().await;
    assert_eq!(next(&mut handle).await, open());
    handle.command(Command::Text("last".into()));
    handle.command(Command::Close { code: Some(3001), reason: "why é".into() });
    assert_eq!(frame_from(&mut sock).await, Some((0x81, b"last".to_vec())));
    assert_eq!(frame_from(&mut sock).await, Some((0x88, [&[0x0b, 0xb9][..], "why é".as_bytes()].concat())));
    // A message still on its way is not heard; the close's code and reason are the server's.
    sock.write_all(b"\x81\x04late\x88\x05\x03\xe8bye").await.unwrap();
    drop(sock);
    assert_eq!(next(&mut handle).await, Incoming::Closing);
    assert_eq!(next(&mut handle).await, closed(1000, "bye"));
}

#[tokio::test]
async fn the_server_closes() {
    let s = server().await;
    for (body, code, reason) in [(&b"\x03\xe8bye"[..], 1000, "bye"), (b"", 1005, "")] {
        let mut handle = start(&s);
        let mut sock = s.upgraded().await;
        assert_eq!(next(&mut handle).await, open());
        sock.write_all(&[&[0x81, 1, b'1', 0x88, body.len() as u8][..], body].concat()).await.unwrap();
        assert_eq!(next(&mut handle).await, Incoming::Text("1".into()));
        assert_eq!(next(&mut handle).await, Incoming::Closing);
        assert_eq!(frame_from(&mut sock).await, Some((0x88, body.to_vec())), "its own Close comes back");
        drop(sock);
        assert_eq!(next(&mut handle).await, closed(code, reason));
    }
}

/// The server says Close and keeps the connection: 2 s, as Chrome.
#[tokio::test]
async fn a_server_that_does_not_hang_up_is_hung_up_on() {
    let s = server().await;
    let mut handle = start(&s);
    let mut sock = s.upgraded().await;
    sock.write_all(b"\x88\x02\x03\xe8").await.unwrap();
    assert_eq!(next(&mut handle).await, open());
    assert_eq!(next(&mut handle).await, Incoming::Closing);
    let began = std::time::Instant::now();
    assert_eq!(next(&mut handle).await, closed(1000, ""));
    assert!(began.elapsed() > Duration::from_millis(1500), "{:?}", began.elapsed());
    assert!(frame_from(&mut sock).await.is_some());
    assert_eq!(frame_from(&mut sock).await, None, "the connection is gone");
}

#[tokio::test]
async fn a_lost_connection_is_not_a_failed_one() {
    let s = server().await;
    let mut handle = start(&s);
    let mut sock = s.upgraded().await;
    sock.write_all(b"\x81\x05he").await.unwrap();
    assert_eq!(next(&mut handle).await, open());
    drop(sock);
    assert_eq!(next(&mut handle).await, Incoming::lost());
}

#[tokio::test]
async fn a_server_that_breaks_the_protocol_is_told_and_dropped() {
    let s = server().await;
    let mut handle = start(&s);
    let mut sock = s.upgraded().await;
    sock.write_all(b"\x81\x01a\x83\x00\x81\x01b").await.unwrap();
    assert_eq!(next(&mut handle).await, open());
    assert_eq!(next(&mut handle).await, Incoming::Text("a".into()));
    assert_eq!(next(&mut handle).await, Incoming::failure());
    assert_eq!(frame_from(&mut sock).await, Some((0x88, b"\x03\xeaUnknown opcode".to_vec())));
    assert_eq!(frame_from(&mut sock).await, None);
}

#[tokio::test]
async fn closed_before_it_opened() {
    let s = server().await;
    let mut handle = start(&s);
    let (mut sock, _) = s.accept().await;
    handle.command(Command::Close { code: None, reason: String::new() });
    assert_eq!(next(&mut handle).await, Incoming::failure());
    assert!(tokio::time::timeout(GUARD, sock.read_u8()).await.unwrap().is_err(), "the connection is gone");
}

#[tokio::test]
async fn a_page_that_leaves_says_so() {
    let s = server().await;
    let mut handle = start(&s);
    let mut sock = s.upgraded().await;
    assert_eq!(next(&mut handle).await, open());
    drop(handle);
    assert_eq!(frame_from(&mut sock).await, Some((0x88, vec![0x03, 0xe9])));
    assert_eq!(frame_from(&mut sock).await, None);
    // Still shaking hands: just gone.
    let handle = start(&s);
    let (mut sock, _) = s.accept().await;
    drop(handle);
    assert!(tokio::time::timeout(GUARD, sock.read_u8()).await.unwrap().is_err());
}

/// A page that leaves while its server reads nothing: the connection does not outlive it by more than
/// the time a last frame gets.
#[tokio::test]
async fn a_server_that_reads_nothing_does_not_keep_the_connection() {
    let s = server().await;
    let budget = budget();
    let mut handle = start_with(&s, &[], budget);
    let mut sock = s.upgraded().await;
    assert_eq!(next(&mut handle).await, open());
    handle.command(Command::Binary(vec![0; 64 * 1024 * 1024]));
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(handle);
    tokio::time::sleep(LINGER + Duration::from_secs(1)).await;
    let mut read = 0;
    let mut buffer = vec![0; CHUNK];
    while let Ok(n) = tokio::time::timeout(GUARD, sock.read(&mut buffer)).await.expect("the connection ended") {
        if n == 0 {
            break;
        }
        read += n;
    }
    assert!(read < 64 * 1024 * 1024, "it was cut off");
}

/// A page that takes nothing: the socket stops being read, and what is held stays bounded.
#[tokio::test]
async fn a_page_that_does_not_listen_slows_its_server() {
    let s = server().await;
    let budget = budget();
    let mut handle = start_with(&s, &[], budget.clone());
    let mut sock = s.upgraded().await;
    let message = [&[0x82, 127][..], &65536u64.to_be_bytes(), &[1; 65536]].concat();
    let mut sent = 0;
    while let Ok(done) = tokio::time::timeout(Duration::from_secs(1), sock.write_all(&message)).await {
        done.unwrap();
        sent += 1;
        assert!(sent < 4096, "nothing held the server back");
    }
    assert!(budget.used() <= (QUEUE_KIB + 256) * 1024, "{} bytes held", budget.used());
    // The page listens again, and hears all of them.
    assert_eq!(next(&mut handle).await, open());
    for _ in 0..sent {
        assert_eq!(next(&mut handle).await, Incoming::Binary(vec![1; 65536]));
    }
    drop(handle);
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(sock);
    let wait = async { while budget.used() > 0 { tokio::time::sleep(Duration::from_millis(10)).await } };
    tokio::time::timeout(GUARD, wait).await.expect("everything held was given back");
}

/// Connections that share a budget cannot hold more than it together, whole messages or not.
#[tokio::test]
async fn unfinished_messages_share_one_budget() {
    let s = server().await;
    let budget = Budget::new(1024 * 1024);
    let part = [&[0x02, 127][..], &700_000u64.to_be_bytes(), &[0; 700_000]].concat();
    let (mut a, mut b) = (start_with(&s, &[], budget.clone()), start_with(&s, &[], budget.clone()));
    let (mut one, mut two) = (s.upgraded().await, s.upgraded().await);
    let _ = tokio::join!(one.write_all(&part), two.write_all(&part));
    let mut ends = Vec::new();
    let wait = async {
        while ends.is_empty() {
            ends.extend([a.next(), b.next()].into_iter().flatten().filter(|i| *i != open()));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(GUARD, wait).await.expect("one of them is over");
    assert!(ends.iter().all(|end| *end == Incoming::failure()), "{ends:?}");
    assert!(budget.used() <= 1024 * 1024);
}
