//! How many images a page loads at once, and what ends an image's load.
//!
//! Chrome for Testing 148.0.7778.216, measured on loopback over HTTP/1.1: six images at once from each host and 72
//! from twelve hosts together; an image that answers after 15 s loads; while an image is out the window's `load`
//! waits for it. This engine's `load` waits one subresource budget and then goes on, and the image is shown when it
//! arrives.
//!
//! The hosts are names behind a stand-in replay proxy, which answers by the request's `x-original-url`.

use super::*;
use crate::image_budget_tests::PNG;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;

/// `/` and `/next` are the pages; `/ok*` is an image; `/slow*` one after 150 ms; `/hang*` one after [`Hosts::release`];
/// `/silent*` never answers; `/drip*` sends its bytes over about 1.6 s; `/bytes<n>.png` and `.svg` are an image and
/// what follows it, `n` bytes together.
struct Hosts {
    port: u16,
    asked: Arc<Mutex<Vec<Url>>>,
    released: Arc<AtomicBool>,
    /// Requests held at `/hang*` whose client went away.
    left: Arc<AtomicUsize>,
}

impl Hosts {
    fn serve(page: String, next: String) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let hosts = Hosts {
            port: listener.local_addr().unwrap().port(),
            asked: Arc::default(),
            released: Arc::default(),
            left: Arc::default(),
        };
        let (asked, released, left) = (hosts.asked.clone(), hosts.released.clone(), hosts.left.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (page, next) = (page.clone(), next.clone());
                let (asked, released, left) = (asked.clone(), released.clone(), left.clone());
                std::thread::spawn(move || answer(stream, &page, &next, &asked, &released, &left));
            }
        });
        hosts
    }

    fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
    }

    /// How many requests `host` got for a path that starts with `path`.
    fn asked(&self, host: &str, path: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|url| url.host_str() == Some(host) && url.path().starts_with(path)).count()
    }
}

fn answer(
    mut stream: std::net::TcpStream,
    page: &str,
    next: &str,
    asked: &Mutex<Vec<Url>>,
    released: &AtomicBool,
    left: &AtomicUsize,
) {
    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf).unwrap_or(0);
    let head = String::from_utf8_lossy(&buf[..n]).to_string();
    let original = head.lines().filter_map(|l| l.split_once(": ")).find(|(n, _)| n.eq_ignore_ascii_case("x-original-url"));
    let Some(url) = original.and_then(|(_, url)| Url::parse(url.trim()).ok()) else { return };
    let path = url.path().to_string();
    asked.lock().unwrap().push(url);
    let filled: Vec<u8>;
    let (kind, body) = match path.as_str() {
        "/" => ("text/html", page.as_bytes()),
        "/next" => ("text/html", next.as_bytes()),
        path if path.starts_with("/bytes") => {
            let (size, name) = path["/bytes".len()..].split_once('.').expect("bytes<n>.<type>");
            let (kind, image) = if name == "svg" { ("image/svg+xml", SVG) } else { ("image/png", PNG) };
            let mut bytes = image.to_vec();
            bytes.resize(size.parse().expect("a size"), b' ');
            filled = bytes;
            (kind, &filled[..])
        }
        _ => ("image/png", PNG),
    };
    if path.starts_with("/slow") {
        std::thread::sleep(Duration::from_millis(150));
    }
    if path.starts_with("/hang") || path.starts_with("/silent") {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(10)));
        let end = Instant::now() + Duration::from_secs(60);
        while path.starts_with("/silent") || !released.load(Ordering::SeqCst) {
            match stream.read(&mut buf) {
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                _ => {
                    left.fetch_add(1, Ordering::SeqCst);
                    return;
                }
            }
            if Instant::now() > end {
                return;
            }
        }
    }
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    if !path.starts_with("/drip") {
        let _ = stream.write_all(body);
        return;
    }
    for piece in body.chunks(body.len().div_ceil(8)) {
        std::thread::sleep(Duration::from_millis(200));
        let _ = stream.write_all(piece);
    }
}

fn images(urls: impl IntoIterator<Item = String>) -> String {
    urls.into_iter().map(|url| format!("<img src='{url}'>")).collect()
}

fn page_of(body: &str) -> String {
    format!(
        "<html><body><script>window.log=[];['load','error'].forEach(function(t){{document.addEventListener(t,function(e){{\
         window.log.push(t+' '+new URL(e.target.src).pathname)}},true)}});\
         window.addEventListener('load',function(){{window.log.push('window')}});</script>{body}</body></html>"
    )
}

struct Page {
    engine: Engine,
    view: EngineViewId,
    hosts: Hosts,
    rt: tokio::runtime::Runtime,
    took: Duration,
}

impl Page {
    /// Loads `http://page.test/`; its images may take `budget_ms` of the load, and a request ends after `silence_ms`
    /// without a byte.
    fn load(body: &str, next: &str, budget_ms: u64, silence_ms: u64) -> Self {
        let hosts = Hosts::serve(page_of(body), page_of(next));
        let config = EngineConfig {
            subresource_budget_ms: budget_ms,
            network_silence_ms: silence_ms,
            post_load_requests_live: true,
            replay_proxy: Some(Url::parse(&format!("http://127.0.0.1:{}/", hosts.port)).unwrap()),
            ..EngineConfig::default()
        };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let mut page = Page { engine, view, hosts, rt, took: Duration::ZERO };
        page.go("http://page.test/");
        page
    }

    fn go(&mut self, url: &str) {
        let began = Instant::now();
        self.rt.block_on(self.engine.load_url(self.view, Url::parse(url).unwrap())).expect("load_url");
        self.took = began.elapsed();
    }

    /// Live turns until `done` or 10 s; whether it was.
    fn turns_until(&mut self, done: impl Fn(&mut Self) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            self.rt.block_on(self.engine.pump_live(self.view, 16));
            if done(self) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// Live turns for `time`.
    fn turns_for(&mut self, time: Duration) {
        let end = Instant::now() + time;
        self.turns_until(|_| Instant::now() >= end);
    }

    fn log(&mut self) -> String {
        self.engine.execute_script(self.view, "window.log.join('|')").unwrap()
    }

    fn heard(&mut self, event: &str) -> usize {
        self.log().matches(event).count()
    }
}

const LONG_MS: u64 = 60_000;

#[test]
fn six_images_load_at_once_from_each_host() {
    let of = |host: &str| images((0..20).map(|i| format!("http://{host}/hang{i}.png")));
    let mut page = Page::load(&(of("a.test") + &of("b.test")), "", 200, LONG_MS);
    page.turns_until(|p| p.hosts.asked("a.test", "/hang") >= 6 && p.hosts.asked("b.test", "/hang") >= 6);
    page.turns_for(Duration::from_millis(400));
    assert_eq!((page.hosts.asked("a.test", "/hang"), page.hosts.asked("b.test", "/hang")), (6, 6));
    page.hosts.release();
    assert!(page.turns_until(|p| p.heard("load /hang") == 40), "{}", page.log());
}

#[test]
fn a_host_that_does_not_answer_leaves_the_others_their_images() {
    let body = images((0..30).map(|i| format!("http://a.test/hang{i}.png")))
        + &images((0..12).map(|i| format!("http://b.test/ok{i}.png")));
    let mut page = Page::load(&body, "", 200, LONG_MS);
    assert!(page.took < Duration::from_secs(3), "the load waited: {:?}", page.took);
    assert!(page.turns_until(|p| p.heard("load /ok") == 12), "{}", page.log());
    assert_eq!(page.heard("window"), 1, "{}", page.log());
    assert_eq!(page.heard("/hang"), 0, "{}", page.log());
}

#[test]
fn every_image_of_a_slow_host_loads_however_long_the_queue() {
    let body = images((0..56).map(|i| format!("http://a.test/slow{i}.png")));
    let mut page = Page::load(&body, "", 100, LONG_MS);
    assert!(page.turns_until(|p| p.heard("load /slow") == 56), "{}", page.log());
}

#[test]
fn an_image_that_keeps_arriving_loads_however_long_it_takes() {
    let mut page = Page::load(&images(["http://a.test/drip.png".into()]), "", 200, 1_000);
    assert!(page.turns_until(|p| p.heard("/drip") == 1), "{}", page.log());
    let log = page.log();
    assert!(log.contains("window|load /drip.png"), "after the window's load, which did not wait for it: {log}");
}

#[test]
fn an_image_whose_host_falls_silent_hears_error_and_the_next_gets_its_place() {
    let body = images((0..6).map(|i| format!("http://a.test/silent{i}.png"))) + &images(["http://a.test/ok.png".into()]);
    let mut page = Page::load(&body, "", 200, 1_000);
    assert!(page.turns_until(|p| p.heard("error /silent") == 6 && p.heard("load /ok.png") == 1), "{}", page.log());
    let complete = page.engine.execute_script(page.view, "document.images[0].complete").unwrap();
    assert_eq!(complete, "Boolean(true)");
}

#[test]
fn a_new_page_is_not_held_up_by_the_images_of_the_last() {
    let body = images((0..10).map(|i| format!("http://page.test/hang{i}.png")));
    let next = images((0..10).map(|i| format!("http://page.test/ok{i}.png")));
    let mut page = Page::load(&body, &next, 200, LONG_MS);
    page.turns_until(|p| p.hosts.asked("page.test", "/hang") >= 6);
    page.go("http://page.test/next");
    assert!(page.turns_until(|p| p.heard("load /ok") == 10), "{}", page.log());
    assert!(page.turns_until(|p| p.hosts.left.load(Ordering::SeqCst) == p.hosts.asked("page.test", "/hang")), "requests of the last page are still out");
}

#[test]
fn an_image_larger_than_the_limit_hears_error() {
    let max = 64 * 1024 * 1024;
    let body = images([format!("http://a.test/bytes{max}.png"), format!("http://a.test/bytes{}.png", max + 1)])
        + &images([format!("http://b.test/bytes{}.svg", max + 1), "http://b.test/bytes100.svg".into()]);
    let mut page = Page::load(&body, "", 200, LONG_MS);
    assert!(page.turns_until(|p| p.heard(" /bytes") == 4), "{}", page.log());
    let over = [format!("error /bytes{}.png", max + 1), format!("error /bytes{}.svg", max + 1)];
    assert!(over.iter().all(|event| page.log().contains(event)), "{}", page.log());
    assert_eq!(page.heard("load /bytes"), 2, "{}", page.log());
}
