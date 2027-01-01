//! Requests do not depend on the thread that asked: an HTTP/2 server on this machine, and pages' threads
//! that are held, or end. The limits are wide: a held thread is held for three times the client's limit.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use std::time::Instant;

use tokio::runtime::{Builder, Runtime};
use tokio_rustls::rustls;
use tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use tokio_rustls::rustls::pki_types::{CertificateDer, UnixTime};
use tokio_rustls::rustls::sign::{CertifiedKey, Signer, SigningKey};
use tokio_rustls::rustls::{DigitallySignedStruct, SignatureAlgorithm, SignatureScheme};

use super::*;

pub(crate) const LIMIT: Duration = Duration::from_secs(1);
const HELD: Duration = Duration::from_secs(3);
pub(crate) const BIG: usize = 8 << 20;

/// TLS without a certificate: the server signs with nothing and the client believes it. What is tested
/// here is who drives a connection, and the repository needs no key for that.
#[derive(Debug)]
struct Unsigned;

const SCHEME: SignatureScheme = SignatureScheme::ECDSA_NISTP256_SHA256;

impl Signer for Unsigned {
    fn sign(&self, _message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        Ok(vec![0; 64])
    }
    fn scheme(&self) -> SignatureScheme {
        SCHEME
    }
}

impl SigningKey for Unsigned {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        offered.contains(&SCHEME).then(|| Box::new(Unsigned) as Box<dyn Signer>)
    }
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ECDSA
    }
}

impl rustls::server::ResolvesServerCert for Unsigned {
    fn resolve(&self, _hello: rustls::server::ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::new(CertifiedKey::new(vec![CertificateDer::from(vec![0u8; 8])], Arc::new(Unsigned))))
    }
}

impl ServerCertVerifier for Unsigned {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SCHEME]
    }
}

/// What the server saw, in order.
#[derive(Clone, Default)]
pub(crate) struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    pub(crate) fn note(&self, what: String) {
        self.0.lock().unwrap().push(what);
    }
    fn has(&self, what: &str) -> bool {
        self.times(what) > 0
    }
    pub(crate) fn times(&self, what: &str) -> usize {
        self.0.lock().unwrap().iter().filter(|seen| *seen == what).count()
    }
    /// Waits for it with this thread alone: no page runs meanwhile.
    pub(crate) fn wait(&self, what: &str) {
        let end = Instant::now() + Duration::from_secs(10);
        while !self.has(what) {
            assert!(Instant::now() < end, "no {what:?} in {:?}", self.0.lock().unwrap());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// An HTTP/2 server on threads of its own.
pub(crate) struct Server {
    pub(crate) base: String,
    pub(crate) seen: Seen,
    /// One for each connection so far.
    dead: Arc<Mutex<Vec<Arc<Dead>>>>,
    _threads: Runtime,
}

impl Server {
    /// The other side is gone, and nothing says so.
    pub(crate) fn die(&self) {
        self.dead.lock().unwrap().iter().for_each(|dead| dead.is.store(true, Ordering::SeqCst));
    }

    /// The server reads again what came meanwhile.
    pub(crate) fn revive(&self) {
        self.dead.lock().unwrap().iter().for_each(|dead| {
            dead.is.store(false, Ordering::SeqCst);
            dead.parked.lock().unwrap().drain(..).for_each(Waker::wake);
        });
    }
}

/// While it is set, the server neither reads nor writes on the connection.
#[derive(Default)]
struct Dead {
    is: AtomicBool,
    parked: Mutex<Vec<Waker>>,
}

impl Dead {
    fn parks(&self, cx: &Context<'_>) -> bool {
        let mut parked = self.parked.lock().unwrap();
        let is = self.is.load(Ordering::SeqCst);
        if is {
            parked.push(cx.waker().clone());
        }
        is
    }
}

/// A socket that can go dead.
struct Socket(tokio::net::TcpStream, Arc<Dead>);

impl tokio::io::AsyncRead for Socket {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> Poll<io::Result<()>> {
        if self.1.parks(cx) {
            return Poll::Pending;
        }
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for Socket {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        if self.1.parks(cx) {
            return Poll::Pending;
        }
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// TLS for a server that speaks `protocol`.
pub(crate) fn tls(protocol: &[u8]) -> tokio_rustls::TlsAcceptor {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut config = rustls::ServerConfig::builder().with_no_client_auth().with_cert_resolver(Arc::new(Unsigned));
    config.alpn_protocols = vec![protocol.to_vec()];
    tokio_rustls::TlsAcceptor::from(Arc::new(config))
}

pub(crate) fn server() -> Server {
    let threads = Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let tls = tls(b"h2");
    let listener = threads.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let base = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let seen = Seen::default();
    let dead = Arc::new(Mutex::new(Vec::new()));
    let (noted, sockets) = (seen.clone(), dead.clone());
    threads.spawn(async move {
        let connections = AtomicUsize::new(0);
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let dead = Arc::new(Dead::default());
            sockets.lock().unwrap().push(dead.clone());
            let (tls, seen, id) = (tls.clone(), noted.clone(), connections.fetch_add(1, Ordering::SeqCst) + 1);
            tokio::spawn(async move {
                let mut connection = h2::server::handshake(tls.accept(Socket(socket, dead)).await.unwrap()).await.unwrap();
                while let Some(Ok((request, answer))) = connection.accept().await {
                    tokio::spawn(serve(request, answer, seen.clone(), id));
                }
            });
        }
    });
    Server { base, seen, dead, _threads: threads }
}

async fn serve(request: http::Request<h2::RecvStream>, mut answer: h2::server::SendResponse<Bytes>, seen: Seen, id: usize) {
    let path = request.uri().path().to_string();
    seen.note(format!("{} {path}", request.method()));
    let head = http::Response::builder().header("set-cookie", "a=1; SameSite=None; Secure").body(()).unwrap();
    let body = match path.as_str() {
        "/never" => {
            let _ = std::future::poll_fn(|cx| answer.poll_reset(cx)).await;
            return seen.note("reset /never".into());
        }
        "/late" => {
            tokio::time::sleep(LIMIT / 2).await;
            Bytes::from_static(b"late")
        }
        "/refused" if id == 1 => return answer.send_reset(h2::Reason::REFUSED_STREAM),
        "/big" => Bytes::from(vec![b'x'; BIG]),
        _ => Bytes::from(format!("c{id}")),
    };
    if let Ok(mut stream) = answer.send_response(head, false) {
        let _ = stream.send_data(body, true);
    }
}

pub(crate) fn client() -> Client {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Unsigned))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let client = Client::builder().timeout(LIMIT).build().unwrap();
    *client.tls_connector.lock().unwrap() = Some(TlsConnector::from(Arc::new(config)));
    client
}

/// A page's thread, as the app has one: it runs only while this test lets it.
pub(crate) fn page() -> Runtime {
    Builder::new_current_thread().enable_all().build().unwrap()
}

pub(crate) fn text(answer: Result<Response, HttpError>) -> String {
    answer.expect("an answer").text().unwrap()
}

/// A GET and a POST of another page are answered, over connection `c1`, while this thread does nothing.
fn others_are_answered(server: &Server, client: &Client) {
    let others = Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    let began = Instant::now();
    let asked: Vec<_> = (0..4)
        .map(|i| {
            let (client, url) = (client.clone(), format!("{}/now", server.base));
            others.spawn(async move { if i % 2 == 0 { client.get(&url).await } else { client.post(&url, Bytes::from_static(b"x")).await } })
        })
        .collect();
    std::thread::sleep(HELD.saturating_sub(began.elapsed()));
    for answer in asked {
        assert!(answer.is_finished(), "a request waited for the held thread");
        assert_eq!(text(others.block_on(answer).unwrap()), "c1");
    }
}

#[test]
fn requests_go_on_while_the_thread_that_connected_is_held() {
    let (server, client, page) = (server(), client(), page());
    assert_eq!(text(page.block_on(client.get(&format!("{}/now", server.base)))), "c1");
    others_are_answered(&server, &client);
}

#[test]
fn a_held_thread_does_not_hold_up_a_handshake() {
    let (server, client, page) = (server(), client(), page());
    let (asking, url) = (client.clone(), format!("{}/now", server.base));
    let first = page.spawn(async move { asking.get(&url).await });
    // As far as the connection's first step, and no further.
    page.block_on(tokio::task::yield_now());
    others_are_answered(&server, &client);
    assert_eq!(text(page.block_on(first).unwrap()), "c1", "its own answer waited for it");
}

#[test]
fn a_connection_outlives_the_page_that_opened_it() {
    let (server, client) = (server(), client());
    let page = page();
    assert_eq!(text(page.block_on(client.get(&format!("{}/now", server.base)))), "c1");
    drop(page);
    others_are_answered(&server, &client);
}

#[test]
fn bodies_arrive_while_their_page_is_held() {
    let (server, client, page) = (server(), client(), page());
    assert_eq!(text(page.block_on(client.get(&format!("{}/now", server.base)))), "c1");
    let unread: Vec<_> = (0..3)
        .map(|_| {
            let (client, url) = (client.clone(), format!("{}/big", server.base));
            page.spawn(async move { client.get(&url).await })
        })
        .collect();
    page.block_on(tokio::task::yield_now());
    others_are_answered(&server, &client);
    // Held for longer than the limit, and what came meanwhile is still the answer.
    for body in unread {
        assert_eq!(page.block_on(body).unwrap().expect("an answer that was there").body.len(), BIG);
    }
}

#[test]
fn a_request_nobody_waits_for_ends_at_the_server_at_once() {
    let (server, client, page) = (server(), client(), page());
    let (asking, url) = (client.clone(), format!("{}/never", server.base));
    let request = page.spawn(async move { asking.with_timeout(Duration::from_secs(60)).get(&url).await });
    page.block_on(tokio::task::yield_now());
    server.seen.wait("GET /never");
    request.abort();
    page.block_on(tokio::task::yield_now());
    server.seen.wait("reset /never");
}

#[test]
fn a_dropped_request_keeps_no_cookies_and_a_finished_one_does() {
    let (server, page) = (server(), page());
    let jar = Arc::new(CookieJar::new());
    let client = client().with_cookies(Some(jar.clone()));
    let url = format!("{}/late", server.base);
    let kept = |jar: &CookieJar| jar.header_for(&Url::parse(&url).unwrap(), false, SiteAccess::SameSite);
    let (asking, late) = (client.clone(), url.clone());
    let request = page.spawn(async move { asking.get(&late).await });
    page.block_on(tokio::task::yield_now());
    server.seen.wait("GET /late");
    request.abort();
    page.block_on(async { tokio::time::sleep(LIMIT).await });
    assert_eq!(kept(&jar), None);
    assert_eq!(text(page.block_on(client.get(&url))), "late");
    assert_eq!(kept(&jar).as_deref(), Some("a=1"));
}

/// A sink that notes the threads it is called on, and the cookies there are when the head comes.
struct Threads {
    of: Mutex<Vec<std::thread::ThreadId>>,
    jar: Arc<CookieJar>,
    cookies: Mutex<Option<String>>,
}

impl BodySink for Threads {
    fn begin(&self, url: &Url, _status: StatusCode, _headers: &HeaderMap) -> bool {
        *self.cookies.lock().unwrap() = self.jar.header_for(url, false, SiteAccess::SameSite);
        self.of.lock().unwrap().push(std::thread::current().id());
        true
    }
    fn write(&self, _chunk: &[u8]) -> std::io::Result<()> {
        self.of.lock().unwrap().push(std::thread::current().id());
        Ok(())
    }
}

#[test]
fn a_sink_is_called_on_its_callers_thread_and_finds_the_cookies_kept() {
    let (server, page) = (server(), page());
    let jar = Arc::new(CookieJar::new());
    let sink = Arc::new(Threads { of: Mutex::default(), jar: jar.clone(), cookies: Mutex::default() });
    let client = client().with_cookies(Some(jar));
    let saving = client.clone().with_body_sink(sink.clone());
    page.block_on(saving.get(&format!("{}/big", server.base))).unwrap();
    let threads = sink.of.lock().unwrap();
    assert!(threads.len() > 1 && threads.iter().all(|t| *t == std::thread::current().id()));
    assert_eq!(sink.cookies.lock().unwrap().as_deref(), Some("a=1"));
    drop(page);
    others_are_answered(&server, &client);
}

/// A resolver with a fault.
struct Panics;

impl Resolve for Panics {
    fn resolve<'a>(&'a self, _host: &'a str, _port: u16) -> ResolveFuture<'a> {
        panic!("a fault in the resolver")
    }
}

#[test]
fn a_panic_goes_on_in_the_caller() {
    let client = client().with_resolver(Arc::new(Panics));
    let page = page();
    let request = page.spawn(async move { client.get("http://name.test/").await });
    let end = page.block_on(request).unwrap_err();
    assert_eq!(end.into_panic().downcast_ref::<&str>(), Some(&"a fault in the resolver"));
}
