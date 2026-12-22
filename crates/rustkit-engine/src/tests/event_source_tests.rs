//! `EventSource` through a real load and the live loop, against a loopback server that sends a part of
//! a stream only when the test says so.

use super::*;
use crate::error_page_script_tests::engine;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

/// The string `js` evaluates to.
fn text(engine: &mut Engine, view: EngineViewId, js: &str) -> String {
    let shown = engine.execute_script(view, js).unwrap();
    let inner = shown.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&shown);
    inner.replace("\\n", "\n")
}

const HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
const GUARD: Duration = Duration::from_secs(20);

/// A connection to a path other than `/`: its request head and the socket, for the test to answer.
struct Asked {
    head: String,
    sock: TcpStream,
}

impl Asked {
    fn send(&mut self, text: &str) {
        self.sock.write_all(text.as_bytes()).unwrap();
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
    /// The page's side hung up.
    fn closed(&mut self) -> bool {
        self.sock.set_read_timeout(Some(GUARD)).unwrap();
        matches!(self.sock.read(&mut [0u8; 16]), Ok(0) | Err(_))
    }
}

struct Site {
    port: u16,
    asked: Receiver<Asked>,
}

fn site(page: &str) -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (send, asked): (Sender<Asked>, _) = channel();
    let (page, send) = (page.to_string(), StdMutex::new(send));
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let mut sock = sock.unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && matches!(sock.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            if head.starts_with("GET / ") || head.starts_with("GET /next ") {
                let body = if head.starts_with("GET / ") { page.as_str() } else { "<p>next</p>" };
                let _ = write!(sock, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            } else if !head.is_empty() && send.lock().unwrap().send(Asked { head, sock }).is_err() {
                return;
            }
        }
    });
    Site { port, asked }
}

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    site: Site,
}

/// Loads a page that logs what its sources hear: `<event>:<readyState>[:<data>:<lastEventId>]`.
fn page(script: &str) -> Page {
    let site = site(&format!(
        r#"<body><script>
var log = [];
function hear(es, name) {{
  name = name || '';
  es.onopen = function () {{ log.push(name + 'open:' + es.readyState); }};
  es.onerror = function () {{ log.push(name + 'error:' + es.readyState); }};
  es.onmessage = function (e) {{ log.push(name + 'message:' + es.readyState + ':' + e.data + ':' + e.lastEventId); }};
  return es;
}}
{script}
</script>"#
    ));
    let (mut engine, view, rt) = engine();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", site.port)).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load");
    Page { engine, view, rt, site }
}

impl Page {
    fn asked(&mut self) -> Asked {
        let started = Instant::now();
        loop {
            if let Ok(asked) = self.site.asked.try_recv() {
                return asked;
            }
            assert!(started.elapsed() < GUARD, "no request came; log {}", self.log());
            self.turn();
        }
    }
    fn turn(&mut self) -> LivePump {
        let turn = self.rt.block_on(self.engine.pump_live(self.view, 16));
        std::thread::sleep(Duration::from_millis(5));
        turn
    }
    fn log(&mut self) -> String {
        text(&mut self.engine, self.view, "log.join(' ')")
    }
    fn wait_log(&mut self, want: &str) {
        let started = Instant::now();
        while self.log() != want {
            assert!(started.elapsed() < GUARD, "log {:?}, want {want:?}", self.log());
            self.turn();
        }
    }
    fn run(&mut self, script: &str) {
        self.engine.execute_script(self.view, script).unwrap();
    }
}

/// The load ends while the stream is open, and each event is heard while the server still holds it.
#[test]
fn events_arrive_while_the_stream_is_open_and_the_load_does_not_wait_for_it() {
    let mut p = page("var es = hear(new EventSource('/s'));");
    let mut s = p.asked();
    assert_eq!(s.header("accept").as_deref(), Some("text/event-stream"));
    assert_eq!(s.header("cache-control").as_deref(), Some("no-cache"));
    assert_eq!(s.header("last-event-id"), None);
    s.send(HEAD);
    p.wait_log("open:1");
    s.send("id: 1\ndata: a\n\n");
    p.wait_log("open:1 message:1:a:1");
    s.send("data: b\nda");
    s.send("ta: c\n\n");
    p.wait_log("open:1 message:1:a:1 message:1:b\nc:1");
    // An idle open stream asks for no turns.
    p.turn();
    assert_eq!(p.turn().in_flight, 0);
}

#[test]
fn a_stream_that_ends_is_opened_again_with_its_last_event_id_after_its_retry_time() {
    let mut p = page("var es = hear(new EventSource('/s'));");
    let mut s = p.asked();
    s.send(HEAD);
    s.send("retry: 300\nid: \u{e9}7\ndata: a\n\ndata: cut off");
    let ended = Instant::now();
    drop(s);
    let mut s = p.asked();
    assert!(ended.elapsed() >= Duration::from_millis(280), "{:?}", ended.elapsed());
    assert_eq!(s.header("last-event-id").as_deref(), Some("\u{e9}7"), "{}", s.head);
    p.wait_log("open:1 message:1:a:\u{e9}7 error:0");
    s.send(HEAD);
    s.send("data: b\n\n");
    p.wait_log("open:1 message:1:a:\u{e9}7 error:0 open:1 message:1:b:\u{e9}7");
}

#[test]
fn an_answer_that_is_no_event_stream_ends_the_source() {
    for answer in [
        "HTTP/1.1 404 Not Found\r\nContent-Type: text/event-stream\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 204 No Content\r\nContent-Type: text/event-stream\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9\r\n\r\ndata: x\n\n",
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=windows-1252\r\nContent-Length: 9\r\n\r\ndata: x\n\n",
    ] {
        let mut p = page("var es = hear(new EventSource('/s'));");
        let mut s = p.asked();
        s.send(answer);
        p.wait_log("error:2");
    }
}

/// `retry: 0` does not spin: the reconnections are at least 100 ms apart.
#[test]
fn a_zero_retry_time_has_a_floor() {
    let mut p = page("var es = hear(new EventSource('/s'));");
    let started = Instant::now();
    for _ in 0..4 {
        let mut s = p.asked();
        s.send(HEAD.replace("event-stream", "event-stream; charset=\"UTF-8\"").as_str());
        s.send("retry: 0\n\n");
    }
    assert!(started.elapsed() >= Duration::from_millis(290), "{:?}", started.elapsed());
    assert!(!p.log().contains(":2"), "{}", p.log());
}

/// A connection that fails before it answers is tried again.
#[test]
fn a_dropped_connection_is_tried_again() {
    let mut p = page("var es = hear(new EventSource('/s'));");
    drop(p.asked());
    let mut s = p.asked();
    s.send(HEAD);
    p.wait_log("error:0 open:1");
}

/// What the policy refuses it refuses again: no retry. (A page served from loopback may reach its own
/// port only; CORS itself is tested on the policy, rustkit-net `policy.rs`.)
#[test]
fn a_refused_origin_ends_the_source() {
    let far = site("");
    let mut p = page(&format!("var es = hear(new EventSource('http://127.0.0.1:{}/s'));", far.port));
    p.wait_log("error:2");
    assert!(far.asked.try_recv().is_err());
}

#[test]
fn close_ends_the_connection_and_nothing_more_is_heard() {
    let mut p = page("var es = hear(new EventSource('/s'));");
    let mut s = p.asked();
    s.send(HEAD);
    p.wait_log("open:1");
    s.send("data: a\n\ndata: b\n\n");
    p.run("es.onmessage = function (e) { log.push(e.data); es.close(); log.push('closed:' + es.readyState); }");
    p.wait_log("open:1 a closed:2");
    for _ in 0..10 {
        p.turn();
    }
    p.wait_log("open:1 a closed:2");
    assert!(s.closed());
}

#[test]
fn a_navigation_and_window_stop_close_the_connection() {
    let mut p = page("var es = hear(new EventSource('/s'));");
    let mut s = p.asked();
    s.send(HEAD);
    p.wait_log("open:1");
    p.run("window.stop()");
    p.wait_log("open:1 error:2");
    assert!(s.closed());

    let mut p = page("var es = hear(new EventSource('/s'));");
    let mut s = p.asked();
    s.send(HEAD);
    p.wait_log("open:1");
    let next = Url::parse(&format!("http://127.0.0.1:{}/next", p.site.port)).unwrap();
    p.rt.block_on(p.engine.load_url(p.view, next)).expect("load");
    assert!(s.closed());
}

/// A page that does not listen fast enough slows its server: the queue is bounded.
#[test]
fn a_flood_is_held_back_and_loses_nothing() {
    let mut p = page("var n = 0, last = ''; var es = new EventSource('/s'); es.onmessage = function (e) { n++; last = e.data.slice(0, 5); };");
    let mut s = p.asked();
    s.sock.set_write_timeout(Some(Duration::from_millis(700))).unwrap();
    s.send(HEAD);
    // No turn runs: 1 MiB events until the socket takes no more. The queue holds 32 MiB, the rest is
    // the parser's and the sockets' buffers.
    let event = |i: usize| format!("data: {i:05}{}\n\n", "x".repeat(1 << 20));
    let mut sent = 0;
    while sent < 200 {
        let bytes = event(sent).into_bytes();
        let mut at = 0;
        while at < bytes.len() {
            match s.sock.write(&bytes[at..]) {
                Ok(n) => at += n,
                Err(_) => break,
            }
        }
        if at < bytes.len() {
            // Blocked: now the page listens, and the rest of this event goes through.
            assert!((20..80).contains(&sent), "held back after {sent} MiB");
            let rest = bytes[at..].to_vec();
            let mut sock = s.sock.try_clone().unwrap();
            sock.set_write_timeout(None).unwrap();
            let writer = std::thread::spawn(move || sock.write_all(&rest).unwrap());
            let want = format!("{} {sent:05}", sent + 1);
            let started = Instant::now();
            while text(&mut p.engine, p.view, "n + ' ' + last") != want {
                assert!(started.elapsed() < Duration::from_secs(60), "{} of {want}", text(&mut p.engine, p.view, "n + ' ' + last"));
                p.turn();
            }
            writer.join().unwrap();
            return;
        }
        sent += 1;
    }
    panic!("the server was never held back");
}
