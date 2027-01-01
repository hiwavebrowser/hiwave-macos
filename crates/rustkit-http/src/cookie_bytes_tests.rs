//! Cookies with bytes beyond ASCII, over HTTP/1.1 and HTTP/2: what goes back to the server and what `document.cookie` reads, each
//! beside another cookie, against Chrome for Testing 148.0.7778.216 (docs/diagnostics/2027-01-01/header_bytes). Run by the
//! crate's own suite.

use std::sync::Mutex;

use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};

use super::network_tests::{client, tls};
use super::*;

/// The recording. In what the server sent and got a character is a byte, in what a script read it is a character.
fn recorded() -> Value {
    serde_json::from_str(include_str!("../../../docs/diagnostics/2027-01-01/header_bytes/cft148.json")).unwrap()
}

fn bytes(text: &str) -> Vec<u8> {
    text.chars().map(|c| c as u8).collect()
}

/// The `Cookie` a request came with.
type Came = Arc<Mutex<Option<Vec<u8>>>>;

/// Answers `/set/<n>` with the `n`th of `cookies`, and notes the `Cookie` of every request.
struct Site {
    cookies: Vec<Vec<u8>>,
    came: Came,
}

impl Site {
    fn answer(&self, path: &str, cookie: Option<&[u8]>) -> Option<&[u8]> {
        *self.came.lock().unwrap() = cookie.map(<[u8]>::to_vec);
        path.strip_prefix("/set/").map(|n| &self.cookies[n.parse::<usize>().unwrap()][..])
    }

    async fn http1(self: Arc<Self>, mut socket: TcpStream) {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            assert_ne!(socket.read_buf(&mut head).await.unwrap(), 0);
        }
        let mut lines = head.split(|b| *b == b'\n').map(|line| line.trim_ascii_end());
        let asked = String::from_utf8(lines.next().unwrap().to_vec()).unwrap();
        let cookie = lines.find_map(|line| line.strip_prefix(b"Cookie: "));
        let mut answer = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n".to_vec();
        if let Some(set) = self.answer(asked.split(' ').nth(1).unwrap(), cookie) {
            answer.extend([&b"Set-Cookie: "[..], set, b"\r\n"].concat());
        }
        answer.extend(b"\r\n");
        socket.write_all(&answer).await.unwrap();
    }

    async fn http2(self: Arc<Self>, socket: TcpStream, tls: tokio_rustls::TlsAcceptor) {
        let mut connection = h2::server::handshake(tls.accept(socket).await.unwrap()).await.unwrap();
        while let Some(Ok((request, mut answer))) = connection.accept().await {
            let cookie = request.headers().get("cookie").map(HeaderValue::as_bytes);
            let mut head = http::Response::builder();
            if let Some(set) = self.answer(request.uri().path(), cookie) {
                head = head.header("set-cookie", HeaderValue::from_bytes(set).unwrap());
            }
            answer.send_response(head.body(()).unwrap(), true).unwrap();
        }
    }
}

/// A server of `cookies`, and what came.
async fn site(is_h2: bool, cookies: Vec<Vec<u8>>) -> (String, Came) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("{}://localhost:{}", if is_h2 { "https" } else { "http" }, listener.local_addr().unwrap().port());
    let site = Arc::new(Site { cookies, came: Came::default() });
    let (came, tls) = (site.came.clone(), tls(b"h2"));
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let site = site.clone();
            match is_h2 {
                true => drop(tokio::spawn(site.http2(socket, tls.clone()))),
                false => drop(tokio::spawn(site.http1(socket))),
            }
        }
    });
    (base, came)
}

/// A request the user makes: every cookie may go.
async fn get(client: &Client, url: &str) -> Result<Response, HttpError> {
    let hooks = RedirectHooks { site: CookieSite::User, ..RedirectHooks::default() };
    client.request_with_hooks(Method::GET, url, HeaderMap::new(), None, hooks).await
}

/// A jar with another cookie in it, which is always the first to go.
fn jar(at: &Url) -> Arc<CookieJar> {
    let jar = Arc::new(CookieJar::new());
    jar.set(at, "other=1", CookieSource::Script, SiteAccess::SameSite);
    jar
}

fn beside_other(cookie: &[u8]) -> Vec<u8> {
    if cookie.is_empty() { b"other=1".to_vec() } else { [&b"other=1; "[..], cookie].concat() }
}

/// The other cookie alone arrives: without that, no difference below says anything.
async fn the_other_arrives(base: &str, came: &Came, at: &Url) {
    get(&client().with_cookies(Some(jar(at))), &format!("{base}/cookie")).await.unwrap();
    assert_eq!(came.lock().unwrap().take().as_deref(), Some(&b"other=1"[..]));
}

/// The differences between what went to the server and what it got in Chrome, `theirs`, and of what a script reads.
fn differences(name: &str, came: &Came, jar: &CookieJar, at: &Url, theirs: &Value) -> Option<String> {
    let sent: Value = serde_json::from_str(theirs["sent"].as_str().unwrap()).unwrap();
    let sent = beside_other(&bytes(sent.as_str().unwrap_or_default()));
    // Chrome gives a script nothing at all when a cookie it may read is not UTF-8.
    let script = match std::str::from_utf8(&sent) {
        Err(_) if !name.contains("HttpOnly") => String::new(),
        _ => String::from_utf8(beside_other(theirs["script"].as_str().unwrap().as_bytes())).unwrap(),
    };
    let ours = came.lock().unwrap().take();
    let read = jar.header_for(at, true, SiteAccess::SameSite).unwrap_or_default();
    (ours.as_deref() != Some(&sent[..]) || read != script).then(|| {
        let ours = ours.map(|cookie| cookie.escape_ascii().to_string());
        format!("{name}: sent {ours:?}, Chrome {}; a script reads {read:?}, in Chrome {script:?}", sent.escape_ascii())
    })
}

/// Cookies of a server.
async fn set_by_a_server(version: &str) {
    let recorded = recorded();
    let cases = recorded["cookies"].as_object().unwrap();
    let cookies = cases.values().map(|cookie| bytes(&format!("{}; Path=/", cookie.as_str().unwrap()))).collect();
    let (base, came) = site(version == "HTTP/2", cookies).await;
    let at = Url::parse(&base).unwrap();
    the_other_arrives(&base, &came, &at).await;
    let mut wrong = Vec::new();
    for (n, name) in cases.keys().enumerate() {
        let jar = jar(&at);
        let client = client().with_cookies(Some(jar.clone()));
        if let Err(error) = get(&client, &format!("{base}/set/{n}")).await {
            wrong.push(format!("{name}: {error}"));
            continue;
        }
        get(&client, &format!("{base}/cookie")).await.unwrap();
        wrong.extend(differences(name, &came, &jar, &at, &recorded[version]["cookies"][name]));
    }
    assert!(wrong.is_empty(), "{version}: {} differ\n{}", wrong.len(), wrong.join("\n"));
}

/// Cookies of a script.
async fn set_by_a_script(version: &str) {
    let recorded = recorded();
    let (base, came) = site(version == "HTTP/2", Vec::new()).await;
    let at = Url::parse(&base).unwrap();
    the_other_arrives(&base, &came, &at).await;
    let mut wrong = Vec::new();
    for (cookie, theirs) in recorded[version]["written"].as_object().unwrap() {
        let jar = jar(&at);
        jar.set(&at, cookie.as_str(), CookieSource::Script, SiteAccess::SameSite);
        get(&client().with_cookies(Some(jar.clone())), &format!("{base}/cookie")).await.unwrap();
        wrong.extend(differences(cookie, &came, &jar, &at, theirs));
    }
    assert!(wrong.is_empty(), "{version}: {} differ\n{}", wrong.len(), wrong.join("\n"));
}

#[tokio::test]
async fn a_servers_cookies_go_back_as_they_came_over_http_1() {
    set_by_a_server("HTTP/1.1").await;
}

#[tokio::test]
async fn a_servers_cookies_go_back_as_they_came_over_http_2() {
    set_by_a_server("HTTP/2").await;
}

#[tokio::test]
async fn a_scripts_cookies_go_with_the_others_over_http_1() {
    set_by_a_script("HTTP/1.1").await;
}

#[tokio::test]
async fn a_scripts_cookies_go_with_the_others_over_http_2() {
    set_by_a_script("HTTP/2").await;
}

/// Each ASCII control character, alone in each place of a cookie's line, is taken or refused as in Chrome
/// (`controls148.json`). NUL, CR and LF from a server are left out: they end or break the answer's header, not the cookie.
#[test]
fn control_characters_in_a_cookie_are_as_in_chrome() {
    let recorded: Value =
        serde_json::from_str(include_str!("../../../docs/diagnostics/2027-01-01/header_bytes/controls148.json")).unwrap();
    let at = Url::parse("http://a.test/page").unwrap();
    let (mut wrong, mut seen) = (Vec::new(), 0);
    for (version, source) in [("HTTP/1.1", CookieSource::Script), ("HTTP/1.1", CookieSource::Http), ("HTTP/2", CookieSource::Script)] {
        let found = &recorded[version][if source == CookieSource::Script { "script" } else { "server" }];
        for (place, line) in recorded["places"].as_object().unwrap() {
            for same in found[place].as_array().unwrap() {
                for code in same["codes"].as_array().unwrap().iter().map(|code| code.as_u64().unwrap() as u8) {
                    if source == CookieSource::Http && matches!(code, 0 | b'\r' | b'\n') {
                        continue;
                    }
                    let jar = jar(&at);
                    jar.set(&at, line.as_str().unwrap().replace('C', &char::from(code).to_string()), source, SiteAccess::SameSite);
                    let ours = jar.header_for(&at, false, SiteAccess::SameSite);
                    seen += 1;
                    if ours.as_deref() != same["outcome"].as_str() {
                        wrong.push(format!("{source:?} {place} {code}: {ours:?}, in Chrome {}", same["outcome"]));
                    }
                }
            }
        }
    }
    assert_eq!(seen, 9 * (33 + 30 + 33));
    assert!(wrong.is_empty(), "{} differ\n{}", wrong.len(), wrong.join("\n"));
}

/// Nor does a saved one come back: its key is among the ones to drop.
#[test]
fn a_saved_cookie_with_a_control_character_is_left_out() {
    let at = Url::parse("http://a.test/").unwrap();
    for code in (0..32).chain([127]) {
        for (name, value) in [([b'a', code], [b'1', b'1']), ([b'a', b'a'], [b'1', code])] {
            let jar = CookieJar::new();
            let saved = PersistentCookie {
                name: name.to_vec(),
                value: value.to_vec(),
                domain: "a.test".into(),
                host_only: true,
                path: "/".into(),
                expires: std::time::SystemTime::now() + Duration::from_secs(60),
                secure: false,
                http_only: false,
                same_site: None,
                created: 1,
            };
            let dropped = jar.restore(vec![saved]);
            assert_eq!(dropped.len(), 1, "{code}");
            assert_eq!(jar.header_for(&at, false, SiteAccess::SameSite), None, "{code}");
        }
    }
}

/// What keeps a line end out of a request's head is the type of a header's value: both heads, and HTTP/2, take nothing else
/// from a page, a server or the saved cookies.
#[test]
fn a_headers_value_holds_no_control_character_but_the_tab() {
    for byte in 0..=255u8 {
        let taken = HeaderValue::from_bytes(&[b'x', byte, b'y']);
        assert_eq!(taken.is_ok(), byte == b'\t' || !byte.is_ascii_control(), "{byte}");
        if let Ok(value) = taken {
            let mut head = Vec::new();
            write_header(&mut head, "X-A", &value);
            assert_eq!(head, [&b"X-A: x"[..], &[byte], b"y\r\n"].concat());
        }
    }
}
