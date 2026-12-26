//! `Host` and `:authority` name the port unless it is the scheme's own, as Chrome for Testing 148.0.7778.216 writes them
//! (tools/parity_oracle/host_header_log.mjs). Each expectation is checked against that recording too.

use super::*;
use crate::addr::ResolveFuture;
use std::net::SocketAddr;
use std::sync::Mutex;
use tokio::net::{TcpListener, TcpStream};

const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-24/host_header_cft148.json");

type Seen = Arc<Mutex<Vec<String>>>;

/// An HTTP/1.1 server that keeps every `Host` it gets; `?to=<url>` answers with a redirect there.
async fn http1(ip: &str) -> (u16, Seen) {
    let l = TcpListener::bind((ip, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let (r, mut w) = s.split();
            let mut lines = BufReader::new(r).lines();
            let first = lines.next_line().await.unwrap().unwrap_or_default();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.is_empty() {
                    break;
                }
                if let Some(host) = line.strip_prefix("Host: ") {
                    log.lock().unwrap().push(host.to_string());
                }
            }
            let to = first.split_once("?to=").and_then(|(_, t)| t.split_once(' ')).map(|(t, _)| t);
            let head = to.map_or("200 OK".to_string(), |to| format!("302 Found\r\nLocation: {to}"));
            let _ = w.write_all(format!("HTTP/1.1 {head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
        }
    });
    (port, seen)
}

/// Every name leads to one local port, whatever port was asked for.
struct Names(u16);

impl Resolve for Names {
    fn resolve<'a>(&'a self, _: &'a str, _: u16) -> ResolveFuture<'a> {
        Box::pin(async move { Ok(vec![SocketAddr::from(([127, 0, 0, 1], self.0))]) })
    }
}

/// Chrome's recorded answer for `case` is `want`, with the ports written as in the recording.
fn chrome_sent(case: &str, version: &str, want: &[&str]) {
    let want: Vec<String> = want.iter().map(|h| format!("[\"{version}\",\"{h}\"]")).collect();
    let line = format!("\"{case}\": [{}]", want.join(","));
    assert!(CHROME.contains(&line), "not in the recording: {line}");
}

/// (case, URL, the hosts sent); `{H}` and `{T}` are the two servers' ports.
const HTTP1: &[(&str, &str, &[&str])] = &[
    ("default_port", "http://plain.test/", &["plain.test"]),
    ("default_port_written", "http://plain.test:80/", &["plain.test"]),
    ("other_port", "http://127.0.0.1:{H}/", &["127.0.0.1:{H}"]),
    ("other_port_name", "http://localhost:{H}/", &["localhost:{H}"]),
    ("https_port_on_http", "http://moved.test:443/", &["moved.test:443"]),
    ("ipv6_other_port", "http://[::1]:{H}/", &["[::1]:{H}"]),
    ("ipv6_long_form", "http://[0:0:0:0:0:0:0:1]:{H}/", &["[::1]:{H}"]),
    ("user_name", "http://me:secret@127.0.0.1:{H}/", &["127.0.0.1:{H}"]),
    ("redirect_same_port", "http://127.0.0.1:{H}/?to=/b", &["127.0.0.1:{H}", "127.0.0.1:{H}"]),
    ("redirect_other_port", "http://127.0.0.1:{H}/?to=http://127.0.0.1:{T}/", &["127.0.0.1:{H}", "127.0.0.1:{T}"]),
    ("redirect_to_default_port", "http://127.0.0.1:{H}/?to=http://plain.test/", &["127.0.0.1:{H}", "plain.test"]),
    ("redirect_from_default_port", "http://plain.test/?to=http://127.0.0.1:{T}/", &["plain.test", "127.0.0.1:{T}"]),
];

/// Runs the cases as page requests, or as downloads (which follow no redirect themselves).
async fn http1_cases(download: bool) {
    let mut wrong = Vec::new();
    for (case, url, want) in HTTP1 {
        chrome_sent(case, "HTTP/1.1", want);
        let (h, seen) = http1(if case.starts_with("ipv6") { "::1" } else { "127.0.0.1" }).await;
        let (t, seen_t) = http1("127.0.0.1").await;
        let ports = |s: &str| s.replace("{H}", &h.to_string()).replace("{T}", &t.to_string());
        let client = Client::new().unwrap().with_resolver(Arc::new(Names(h)));
        let mut want: Vec<String> = want.iter().map(|w| ports(w)).collect();
        if download {
            client.get_streaming(&ports(url)).await.unwrap();
            want.truncate(1);
        } else {
            client.get(&ports(url)).await.unwrap();
        }
        let mut got = seen.lock().unwrap().clone();
        got.extend(seen_t.lock().unwrap().clone());
        if got != want {
            wrong.push(format!("{case}: sent {got:?}, Chrome {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn http1_host_names_the_port_unless_it_is_the_schemes_own() {
    http1_cases(false).await;
}

#[tokio::test]
async fn a_downloads_host_names_the_port_too() {
    http1_cases(true).await;
}

/// A caller's own `Host` still wins.
#[tokio::test]
async fn a_callers_host_is_sent_as_given() {
    let (port, seen) = http1("127.0.0.1").await;
    let mut headers = HeaderMap::new();
    headers.insert("host", HeaderValue::from_static("given.test"));
    let url = format!("http://127.0.0.1:{port}/");
    Client::new().unwrap().request(Method::GET, &url, headers, None).await.unwrap();
    assert_eq!(*seen.lock().unwrap(), ["given.test"]);
}

/// HTTP/2 over plain TCP: the branch needs TLS to be reached through `request`, so it is driven directly.
#[tokio::test]
async fn http2_authority_is_the_host_and_a_port_other_than_443() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let mut conn = h2::server::handshake(s).await.unwrap();
            while let Some(Ok((req, mut respond))) = conn.accept().await {
                log.lock().unwrap().push(req.uri().authority().map_or(String::new(), |a| a.to_string()));
                respond.send_response(http::Response::new(()), true).unwrap();
            }
        }
    });
    let mut wrong = Vec::new();
    for (case, url, want) in [
        ("h2_default_port", "https://plain.test/", "plain.test"),
        ("h2_other_port", "https://127.0.0.1:{S}/", "127.0.0.1:{S}"),
        ("h2_user_name", "https://me:secret@127.0.0.1:{S}/", "127.0.0.1:{S}"),
        ("h2_ipv6", "https://[::1]:{S}/", "[::1]:{S}"),
    ] {
        chrome_sent(case, "HTTP/2", &[want]);
        let ports = |s: &str| s.replace("{S}", &port.to_string());
        let url = Url::parse(&ports(url)).unwrap();
        let client = Client::new().unwrap();
        for download in [false, true] {
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let sent = if download {
                client.h2_download(tcp, &url).await.map(|_| ())
            } else {
                client.send_request_h2(tcp, &Method::GET, &url, &HeaderMap::new(), &None).await.map(|_| ())
            };
            let got = seen.lock().unwrap().pop();
            if sent.is_err() || got.as_deref() != Some(&ports(want)) {
                wrong.push(format!("{case} (download: {download}): sent {got:?} ({sent:?}), Chrome {:?}", ports(want)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// TLS starts for a name and for both kinds of address, for a request and for a WebSocket: the server gets a ClientHello (a handshake record, type 22).
#[tokio::test]
async fn tls_starts_for_a_name_and_for_an_address_of_either_kind() {
    for (host, web_socket) in ["plain.test", "127.0.0.1", "[::1]"].into_iter().flat_map(|h| [(h, false), (h, true)]) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tcp = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        let (mut server, _) = l.accept().await.unwrap();
        let first = tokio::spawn(async move { server.read_u8().await.ok() });
        let client = Client::new().unwrap();
        let error = match web_socket {
            false => client.connect_tls(host, "", tcp).await.map(|_| ()).unwrap_err(),
            true => client.connect_tls_http1(host, tcp).await.map(|_| ()).unwrap_err(),
        };
        assert_eq!(first.await.unwrap(), Some(22), "{host}, for a WebSocket: {web_socket}: {error}");
    }
}
