//! A response body handed to a [`BodySink`] as it arrives (downloads).

use super::*;
use std::sync::Mutex;

/// Keeps what it is given, when `takes`.
struct Kept {
    takes: bool,
    head: Mutex<Vec<(String, u16)>>,
    bytes: Mutex<Vec<u8>>,
}

impl BodySink for Kept {
    fn begin(&self, url: &Url, status: StatusCode, _: &HeaderMap) -> bool {
        self.head.lock().unwrap().push((url.path().to_string(), status.as_u16()));
        self.takes && status.is_success()
    }
    fn write(&self, chunk: &[u8]) -> std::io::Result<()> {
        self.bytes.lock().unwrap().extend_from_slice(chunk);
        Ok(())
    }
}

/// A server that answers each connection with the next of `parts`, pausing between a part's pieces.
async fn serve(responses: Vec<Vec<Vec<u8>>>, pause: Duration) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        for pieces in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request).await;
            for piece in pieces {
                let _ = socket.write_all(&piece).await;
                tokio::time::sleep(pause).await;
            }
        }
    });
    base
}

async fn get(url: &str, takes: bool, timeout: Duration) -> (Result<Response, HttpError>, Arc<Kept>) {
    let sink = Arc::new(Kept { takes, head: Mutex::default(), bytes: Mutex::default() });
    let client = Client::builder().timeout(timeout).build().unwrap().with_body_sink(sink.clone());
    (client.get(url).await, sink)
}

const LONG: Duration = Duration::from_secs(10);

#[tokio::test]
async fn a_sink_that_takes_the_body_gets_all_of_it_in_every_framing() {
    let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3;x=y\r\nabc\r\n2\r\nde\r\n0\r\n\r\n".to_vec();
    let length = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nabcde and more".to_vec();
    let to_end = b"HTTP/1.1 200 OK\r\n\r\nabcde".to_vec();
    for response in [chunked, length, to_end] {
        let shown = String::from_utf8_lossy(&response).into_owned();
        let base = serve(vec![vec![response]], Duration::ZERO).await;
        let (answer, sink) = get(&base, true, LONG).await;
        let answer = answer.expect(&shown);
        assert_eq!(answer.body.len(), 0, "{shown}");
        assert_eq!(answer.encoded_body_size, 5, "{shown}");
        assert_eq!(*sink.bytes.lock().unwrap(), b"abcde", "{shown}");
    }
}

#[tokio::test]
async fn a_body_cut_short_is_an_error() {
    let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n".to_vec();
    let mid_chunk = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nabc".to_vec();
    let length = b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nabc".to_vec();
    for response in [chunked, mid_chunk, length] {
        let shown = String::from_utf8_lossy(&response).into_owned();
        let base = serve(vec![vec![response]], Duration::ZERO).await;
        assert!(get(&base, true, LONG).await.0.is_err(), "{shown}");
    }
}

#[tokio::test]
async fn a_body_the_sink_leaves_and_an_encoded_one_are_kept_as_usual() {
    let base = serve(vec![vec![b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc".to_vec()]], Duration::ZERO).await;
    let (answer, sink) = get(&base, false, LONG).await;
    assert_eq!(&answer.unwrap().body[..], b"abc");
    assert!(sink.bytes.lock().unwrap().is_empty());

    let base = serve(vec![vec![b"HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\nContent-Length: 3\r\n\r\nabc".to_vec()]], Duration::ZERO).await;
    let (answer, sink) = get(&base, true, LONG).await;
    assert_eq!(&answer.unwrap().body[..], b"abc");
    assert!(sink.head.lock().unwrap().is_empty(), "an encoded body is not offered");
}

#[tokio::test]
async fn the_sink_sees_the_last_hop_of_a_redirect() {
    let base = serve(
        vec![
            vec![b"HTTP/1.1 302 Found\r\nLocation: /end\r\nContent-Length: 2\r\n\r\nno".to_vec()],
            vec![b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes".to_vec()],
        ],
        Duration::ZERO,
    )
    .await;
    let (answer, sink) = get(&format!("{base}/start"), true, LONG).await;
    assert_eq!(answer.unwrap().url.path(), "/end");
    assert_eq!(*sink.head.lock().unwrap(), [("/start".to_string(), 302), ("/end".to_string(), 200)]);
    assert_eq!(*sink.bytes.lock().unwrap(), b"yes");
}

/// A transfer longer than the timeout goes on while bytes arrive, and ends when they stop.
#[tokio::test]
async fn the_timeout_is_for_a_stall_not_for_the_whole_transfer() {
    let head = b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n".to_vec();
    let mut pieces = vec![head.clone()];
    pieces.extend((0..8).map(|_| b"x".to_vec()));
    let base = serve(vec![pieces], Duration::from_millis(150)).await;
    let (answer, sink) = get(&base, true, Duration::from_millis(600)).await;
    answer.expect("a slow body arrives whole");
    assert_eq!(sink.bytes.lock().unwrap().len(), 8);

    let base = serve(vec![vec![head, b"x".to_vec(), Vec::new()]], Duration::from_secs(5)).await;
    let (answer, _) = get(&base, true, Duration::from_millis(300)).await;
    assert!(matches!(answer, Err(HttpError::Timeout)), "{answer:?}");
}

/// Runs `act` at the headers, then takes the body or refuses its first byte.
struct Acts<F> {
    act: F,
    keeps: bool,
}

impl<F: Fn() + Send + Sync> BodySink for Acts<F> {
    fn begin(&self, _: &Url, _: StatusCode, _: &HeaderMap) -> bool {
        (self.act)();
        true
    }
    fn write(&self, _: &[u8]) -> std::io::Result<()> {
        if self.keeps { Ok(()) } else { Err(std::io::Error::other("not wanted")) }
    }
}

/// A download's cookies are kept at its headers: also when it ends early, and never over a newer one.
#[tokio::test]
async fn cookies_are_kept_at_the_headers() {
    let answer = b"HTTP/1.1 200 OK\r\nSet-Cookie: a=sent\r\nContent-Length: 3\r\n\r\nabc".to_vec();
    for keeps in [true, false] {
        let base = serve(vec![vec![answer.clone()]], Duration::ZERO).await;
        let url = Url::parse(&base).unwrap();
        let jar = Arc::new(CookieJar::new());
        let (seen, at_headers) = (Arc::new(Mutex::new(None)), jar.clone());
        let (note, asked) = (seen.clone(), url.clone());
        let act = move || {
            *note.lock().unwrap() = at_headers.header_for(&asked, true, SiteAccess::SameSite);
            at_headers.set(&asked, "a=newer", CookieSource::Script, SiteAccess::SameSite);
        };
        let client = Client::builder().timeout(LONG).build().unwrap().with_cookies(Some(jar.clone())).with_body_sink(Arc::new(Acts { act, keeps }));
        let hooks = RedirectHooks { site: CookieSite::User, ..RedirectHooks::default() };
        assert_eq!(client.request_with_hooks(Method::GET, &base, HeaderMap::new(), None, hooks).await.is_ok(), keeps);
        assert_eq!(seen.lock().unwrap().as_deref(), Some("a=sent"), "whole: {keeps}");
        assert_eq!(jar.header_for(&url, true, SiteAccess::SameSite).as_deref(), Some("a=newer"), "whole: {keeps}");
    }
}

/// Which cookies a download may set follows who asked for it, as for a page.
#[tokio::test]
async fn a_downloads_cookies_follow_who_asked() {
    let answer = b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1\r\nSet-Cookie: s=1; SameSite=Strict\r\nContent-Length: 3\r\n\r\nabc".to_vec();
    let elsewhere = Url::parse("https://other.test/").unwrap();
    for (site, kept) in [
        (CookieSite::User, Some("a=1; s=1")),
        (CookieSite::Navigation { from: Some(elsewhere) }, Some("a=1; s=1")),
        (CookieSite::Unstated, None),
    ] {
        let base = serve(vec![vec![answer.clone()]], Duration::ZERO).await;
        let jar = Arc::new(CookieJar::new());
        let client = Client::builder().timeout(LONG).build().unwrap().with_cookies(Some(jar.clone())).with_body_sink(Arc::new(Acts { act: || (), keeps: true }));
        let hooks = RedirectHooks { site: site.clone(), ..RedirectHooks::default() };
        client.request_with_hooks(Method::GET, &base, HeaderMap::new(), None, hooks).await.expect("the body arrives");
        assert_eq!(jar.header_for(&Url::parse(&base).unwrap(), false, SiteAccess::SameSite).as_deref(), kept, "{site:?}");
    }
}

/// The time a sink takes to accept the body (the system asking for access to a folder) is not a stall.
#[tokio::test]
async fn a_sink_that_waits_before_it_takes_the_body_does_not_time_out() {
    let pieces = vec![b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n".to_vec(), b"x".to_vec()];
    let base = serve(vec![pieces], Duration::from_millis(100)).await;
    let act = || std::thread::sleep(Duration::from_millis(700));
    let client = Client::builder().timeout(Duration::from_millis(500)).build().unwrap().with_body_sink(Arc::new(Acts { act, keeps: true }));
    client.get(&base).await.expect("the body arrives");
}
