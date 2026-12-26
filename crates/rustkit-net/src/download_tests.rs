//! Downloads end to end over a loopback server.

use super::*;
use crate::LoaderConfig;
use std::sync::mpsc;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn job(url: &str, attribute: Option<&str>) -> DownloadJob {
    let url = Url::parse(url).unwrap();
    DownloadJob { source: DownloadSource::Fetch(Box::new(Request::unprompted(url.clone()))), url, attribute: attribute.map(str::to_string), only_from: None, headers: HeaderMap::new() }
}

/// Run `job` into `dir` to its end: all it reported.
fn run_job(job: DownloadJob, dir: &Path) -> Vec<DownloadEvent> {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let loader = Arc::new(ResourceLoader::new(LoaderConfig::default()).unwrap());
    start(loader, job, dir.to_path_buf(), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap()));
    ended(&rx)
}

fn ended(rx: &mpsc::Receiver<DownloadEvent>) -> Vec<DownloadEvent> {
    let mut seen = Vec::new();
    loop {
        let event = rx.recv_timeout(Duration::from_secs(20)).expect("the download ends");
        let last = matches!(event, DownloadEvent::Completed { .. } | DownloadEvent::Failed { .. } | DownloadEvent::Cancelled { .. } | DownloadEvent::Elsewhere { .. });
        seen.push(event);
        if last {
            return seen;
        }
    }
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

async fn serve(at: &str, response: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(path(at)).respond_with(response).mount(&server).await;
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_arrives_whole_under_its_name_and_marked_as_from_the_web() {
    let body = vec![7u8; 300_000];
    let server = serve("/f", ResponseTemplate::new(200).set_body_bytes(body.clone())).await;
    let dir = tempfile::tempdir().unwrap();
    let events = run_job(job(&format!("{}/f", server.uri()), Some("report.bin")), dir.path());
    let want = dir.path().join("report.bin");
    assert!(matches!(&events[0], DownloadEvent::Started { path, .. } if *path == want), "{events:?}");
    assert!(matches!(events.last(), Some(DownloadEvent::Completed { path, .. }) if *path == want), "{events:?}");
    assert_eq!(std::fs::read(&want).unwrap(), body);
    assert_eq!(listing(dir.path()), ["report.bin"], "no partial file is left");
    #[cfg(target_os = "macos")]
    {
        let mark = std::process::Command::new("/usr/bin/xattr").args(["-p", "com.apple.quarantine"]).arg(&want).output().unwrap();
        let mark = String::from_utf8(mark.stdout).unwrap();
        assert!(mark.starts_with("0081;") && mark.contains(";HiWave;"), "{mark:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_there_is_kept_and_the_new_one_is_numbered() {
    let server = serve("/f", ResponseTemplate::new(200).set_body_string("new")).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "old").unwrap();
    for _ in 0..2 {
        run_job(job(&format!("{}/f", server.uri()), Some("a.txt")), dir.path());
    }
    assert_eq!(listing(dir.path()), ["a (1).txt", "a (2).txt", "a.txt"]);
    assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "old");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_download_says_why_and_leaves_nothing() {
    let server = serve("/gone", ResponseTemplate::new(404).set_body_string("no such file")).await;
    let dir = tempfile::tempdir().unwrap();
    let events = run_job(job(&format!("{}/gone", server.uri()), Some("a.txt")), dir.path());
    let [DownloadEvent::Failed { name, error, .. }] = events.as_slice() else { panic!("{events:?}") };
    assert_eq!(name, "a.txt");
    assert!(error.contains("404"), "{error}");
    assert!(listing(dir.path()).is_empty());

    // The connection ends in the middle. The file is not asked for again.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/f", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicU64::new(0));
    let count = Arc::clone(&asked);
    std::thread::spawn(move || {
        while let Ok((mut socket, _)) = listener.accept() {
            if std::io::Read::read(&mut socket, &mut [0u8; 4096]).is_ok_and(|n| n > 0) {
                count.fetch_add(1, Ordering::SeqCst);
            }
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nonly this");
        }
    });
    let events = run_job(job(&url, Some("a.txt")), dir.path());
    assert!(matches!(events.last(), Some(DownloadEvent::Failed { .. })), "{events:?}");
    assert!(listing(dir.path()).is_empty(), "{:?}", listing(dir.path()));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_that_cannot_be_written_is_a_failure() {
    let server = serve("/f", ResponseTemplate::new(200).set_body_string("x")).await;
    let dir = tempfile::tempdir().unwrap();
    let not_a_dir = dir.path().join("file");
    std::fs::write(&not_a_dir, "").unwrap();
    let events = run_job(job(&format!("{}/f", server.uri()), None), &not_a_dir);
    assert!(matches!(events.as_slice(), [DownloadEvent::Failed { .. }]), "{events:?}");
}

#[test]
fn a_cancelled_download_stops_and_leaves_nothing() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/f", listener.local_addr().unwrap());
    let (close, closed) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = std::io::Read::read(&mut socket, &mut [0u8; 4096]);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nstart");
        let _ = closed.recv();
    });
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let loader = Arc::new(ResourceLoader::new(LoaderConfig::default()).unwrap());
    let id = start(loader, job(&url, Some("big.iso")), dir.path().to_path_buf(), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap()));
    assert!(matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(DownloadEvent::Started { .. })));
    assert_eq!(listing(dir.path()), ["big.iso", "big.iso.hwdownload"], "the name is held while it arrives");
    assert!(cancel(id.raw()));
    assert_eq!(ended(&rx), [DownloadEvent::Cancelled { id }]);
    assert!(listing(dir.path()).is_empty());
    assert!(!cancel(id.raw()), "it is over");
    drop(close);
}

/// A same-origin link whose URL redirects to another origin saves nothing, and does not ask there: the page
/// goes there, and an address that works once is still good. The same after a hop on the link's own origin.
#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_to_another_origin_is_not_saved() {
    let other = serve("/end", ResponseTemplate::new(200).set_body_string("theirs")).await;
    let end = format!("{}/end", other.uri());
    let server = serve("/go", ResponseTemplate::new(302).insert_header("Location", end.as_str())).await;
    Mock::given(path("/first")).respond_with(ResponseTemplate::new(302).insert_header("Location", "/go")).mount(&server).await;
    for (from, hops) in [("/go", 1), ("/first", 2)] {
        let before = server.received_requests().await.unwrap().len();
        let dir = tempfile::tempdir().unwrap();
        let mut asked = job(&format!("{}{from}", server.uri()), Some("mine.txt"));
        asked.only_from = Some(asked.url.origin());
        let events = run_job(asked, dir.path());
        assert!(matches!(events.as_slice(), [DownloadEvent::Elsewhere { url, .. }] if url.as_str() == end), "{from}: {events:?}");
        assert!(listing(dir.path()).is_empty(), "{from}");
        assert_eq!(server.received_requests().await.unwrap().len() - before, hops, "{from}");
        assert_eq!(other.received_requests().await.unwrap().len(), 0, "{from}: the other origin is left to the page");
    }
}

/// Two hops on the link's own origin are followed, each asked once.
#[tokio::test(flavor = "multi_thread")]
async fn redirects_on_the_same_origin_are_saved() {
    let server = serve("/end", ResponseTemplate::new(200).set_body_string("mine")).await;
    for (from, to) in [("/first", "/second"), ("/second", "/end")] {
        Mock::given(path(from)).respond_with(ResponseTemplate::new(302).insert_header("Location", to)).mount(&server).await;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut asked = job(&format!("{}/first", server.uri()), Some("mine.txt"));
    asked.only_from = Some(asked.url.origin());
    let events = run_job(asked, dir.path());
    assert!(matches!(events.last(), Some(DownloadEvent::Completed { .. })), "{events:?}");
    assert_eq!(std::fs::read_to_string(dir.path().join("mine.txt")).unwrap(), "mine");
    let asked: Vec<_> = server.received_requests().await.unwrap().iter().map(|r| r.url.path().to_string()).collect();
    assert_eq!(asked, ["/first", "/second", "/end"]);
}

#[test]
fn bytes_in_hand_are_saved_and_nothing_is_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(http::header::CONTENT_TYPE, "text/csv".parse().unwrap());
    let url = Url::parse("blob:https://site.test/0b9f").unwrap();
    let mut job = DownloadJob { url, attribute: Some("export".into()), only_from: None, headers, source: DownloadSource::Bytes(Bytes::from_static(b"a,b")) };
    run_job(job.clone(), dir.path());
    assert_eq!(std::fs::read(dir.path().join("export.csv")).unwrap(), b"a,b");
    job.source = DownloadSource::Bytes(Bytes::new());
    run_job(job.clone(), dir.path());
    assert_eq!(std::fs::read(dir.path().join("export (1).csv")).unwrap(), b"", "an empty file is a file");
    job.source = DownloadSource::Nothing("gone");
    assert!(matches!(run_job(job, dir.path()).as_slice(), [DownloadEvent::Failed { error, .. }] if error.contains("gone")));
}

/// A file put under the held name while the download ran is not replaced.
#[test]
fn a_file_that_takes_the_name_meanwhile_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut partial = Partial::create(dir.path(), "a.txt", None).unwrap();
    partial.write(b"new").unwrap();
    std::fs::write(dir.path().join("a.txt"), "theirs").unwrap();
    let path = partial.finish().unwrap();
    assert_eq!(path.file_name().unwrap(), "a (1).txt");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "theirs");

    let partial = Partial::create(dir.path(), "b.txt", None).unwrap();
    std::fs::write(dir.path().join("b.txt"), "theirs").unwrap();
    drop(partial);
    assert_eq!(listing(dir.path()), ["a (1).txt", "a.txt", "b.txt"], "nor removed by a failed one");
}

#[test]
fn what_an_interrupted_download_left_is_removed_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let (held, whole) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&held, "").unwrap();
    std::fs::write(dir.path().join("a.txt.hwdownload"), "half").unwrap();
    std::fs::write(&whole, "").unwrap();
    remove_partial(&held);
    remove_partial(&whole);
    assert_eq!(listing(dir.path()), ["b.txt"]);
}

fn zip(size: usize) -> ResponseTemplate {
    ResponseTemplate::new(200).insert_header("Content-Type", "application/zip").set_body_bytes(vec![b'z'; size])
}

fn nothing() -> Plays {
    Arc::new(|_| false)
}

fn loader() -> Arc<ResourceLoader> {
    Arc::new(ResourceLoader::new(LoaderConfig::default()).unwrap())
}

/// One request, small or large, GET or POST: the response the navigation got is the one saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_navigations_file_is_saved_from_its_own_response() {
    let server = serve("/once", zip(9_000_000)).await;
    let dir = tempfile::tempdir().unwrap();
    let url = Url::parse(&format!("{}/once", server.uri())).unwrap();
    for (n, request) in [Request::unprompted(url.clone()), Request::post(url.clone(), Bytes::from_static(b"order=1")).container(crate::Container::Browser)].into_iter().enumerate() {
        let Fetched::File(job) = fetch_document(loader(), request, nothing()).await else { panic!("a zip is a file") };
        // The page may take its time: nothing is written, and the connection waits.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(listing(dir.path()).len(), n);
        let events = run_job(job, dir.path());
        assert!(matches!(events.last(), Some(DownloadEvent::Completed { path, .. }) if path.metadata().unwrap().len() == 9_000_000), "{events:?}");
        assert_eq!(server.received_requests().await.unwrap().len(), n + 1, "asked once");
    }
    assert_eq!(listing(dir.path()), ["once (1).zip", "once.zip"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_returned_whole() {
    let server = serve("/p", ResponseTemplate::new(200).set_body_raw("<p>hi", "text/html")).await;
    let request = Request::unprompted(Url::parse(&format!("{}/p", server.uri())).unwrap());
    let Fetched::Response(response) = fetch_document(loader(), request, nothing()).await else { panic!("a page") };
    assert_eq!(response.unwrap().text().await.unwrap(), "<p>hi");
}

/// A server that sends a zip's headers and some of it, and says when its connection is closed.
fn slow_zip() -> (Url, mpsc::Receiver<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/slow.zip", listener.local_addr().unwrap())).unwrap();
    let (tell, closed) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = std::io::Read::read(&mut socket, &mut [0u8; 4096]);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: 1000\r\n\r\nPK");
        let _ = std::io::Read::read(&mut socket, &mut [0u8; 16]);
        let _ = tell.send(());
    });
    (url, closed)
}

const SOON: Duration = Duration::from_secs(5);

#[tokio::test(flavor = "multi_thread")]
async fn a_navigations_file_can_be_cancelled_or_never_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (url, closed) = slow_zip();
    let Fetched::File(job) = fetch_document(loader(), Request::unprompted(url), nothing()).await else { panic!("a file") };
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let id = start(loader(), job, dir.path().to_path_buf(), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap()));
    assert!(matches!(rx.recv_timeout(SOON), Ok(DownloadEvent::Started { .. })));
    assert!(cancel(id.raw()));
    assert_eq!(ended(&rx), [DownloadEvent::Cancelled { id }]);
    assert!(listing(dir.path()).is_empty());
    closed.recv_timeout(SOON).expect("the connection is closed");

    let (url, closed) = slow_zip();
    drop(fetch_document(loader(), Request::unprompted(url), nothing()).await);
    closed.recv_timeout(SOON).expect("a file nobody saves ends its request");
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_a_navigation_ends_its_request() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let (tell, closed) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        while std::io::Read::read(&mut socket, &mut [0u8; 4096]).is_ok_and(|n| n > 0) {}
        let _ = tell.send(());
    });
    let left = tokio::time::timeout(Duration::from_millis(300), fetch_document(loader(), Request::unprompted(url), nothing())).await;
    assert!(left.is_err(), "the server never answers");
    closed.recv_timeout(SOON).expect("the connection is closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_may_take_longer_to_answer_than_other_requests() {
    let late = || ResponseTemplate::new(200).set_body_raw("late", "text/html").set_delay(Duration::from_millis(1_500));
    let server = serve("/", late()).await;
    let url = Url::parse(&server.uri()).unwrap();
    let config = LoaderConfig { default_timeout: Duration::from_millis(500), ..LoaderConfig::default() };
    let loader = Arc::new(ResourceLoader::new(config).unwrap());
    let document = Request::unprompted(url.clone()).destination(crate::RequestDestination::Document);
    let Fetched::Response(answer) = fetch_document(loader.clone(), document, nothing()).await else { panic!("a page") };
    assert_eq!(answer.expect("answered").text().await.unwrap(), "late");
    let other = loader.fetch(Request::unprompted(url)).await;
    assert!(matches!(other, Err(NetError::HttpError(rustkit_http::HttpError::Timeout))), "{other:?}");
}

/// A film is handed over at its headers, with its redirects; one that cannot be played is a file.
#[tokio::test(flavor = "multi_thread")]
async fn media_the_page_plays_is_not_read_first() {
    let clip = serve("/clip", ResponseTemplate::new(200).set_body_raw(vec![0u8; 5_000_000], "video/mp4")).await;
    let end = format!("{}/clip", clip.uri());
    let go = serve("/go", ResponseTemplate::new(302).insert_header("Location", end.as_str())).await;
    let start = Url::parse(&format!("{}/go", go.uri())).unwrap();
    let plays: Plays = Arc::new(|t| t == "video/mp4");
    let Fetched::Response(response) = fetch_document(loader(), Request::unprompted(start.clone()), plays).await else { panic!("played, not saved") };
    let response = response.unwrap();
    assert_eq!((response.url.as_str(), response.redirect_chain.as_slice()), (end.as_str(), &[(start.clone(), StatusCode::FOUND)][..]));
    assert!(response.bytes().await.unwrap().is_empty());
    assert!(matches!(fetch_document(loader(), Request::unprompted(start), nothing()).await, Fetched::File(_)));
}

/// The thread that asks is not the page's: without this the page would only see a load that failed, and
/// nobody would replace it.
#[tokio::test]
#[should_panic(expected = "the filter broke")]
async fn a_panic_in_the_request_reaches_the_page_that_asked() {
    struct Breaks;
    impl crate::InterceptHandler for Breaks {
        fn intercept(&self, _: &Request) -> crate::InterceptAction {
            panic!("the filter broke")
        }
    }
    let mut interceptor = crate::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(Breaks));
    let loader = ResourceLoader::with_interceptor(LoaderConfig::default(), Some(interceptor)).unwrap();
    let _ = fetch_document(Arc::new(loader), Request::unprompted(Url::parse("http://page.test/").unwrap()), nothing()).await;
}
