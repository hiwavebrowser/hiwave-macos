//! `WebSocket` through a real load and the live loop, against a loopback server on the page's own port
//! that speaks raw frames when the test says so. Chrome 148's orders: websocket_cft148.json.

use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const GUARD: Duration = Duration::from_secs(20);

fn text(engine: &mut Engine, view: EngineViewId, js: &str) -> String {
    let shown = engine.execute_script(view, js).unwrap();
    shown.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&shown).to_string()
}

/// A socket the page asked for, its handshake not yet answered.
struct Asked {
    head: String,
    sock: TcpStream,
}

impl Asked {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|l| l.split_once(": ").filter(|(n, _)| *n == name).map(|(_, v)| v))
    }

    /// Shake hands; `first` goes out with the answer.
    fn accept(&mut self, first: &[u8]) {
        // The key's answer, computed by the page's own peer: rustkit_http checks it against RFC 6455's.
        let accept = rustkit_http::websocket::accept_for(self.header("Sec-WebSocket-Key").unwrap());
        let head = format!("HTTP/1.1 101 x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
        self.sock.write_all(&[head.as_bytes(), first].concat()).unwrap();
    }

    fn say(&mut self, s: &str) {
        self.sock.write_all(&message(s)).unwrap();
    }
}

fn message(s: &str) -> Vec<u8> {
    assert!(s.len() < 126);
    [&[0x81, s.len() as u8], s.as_bytes()].concat()
}

/// The next frame the page sent, once it is all here: `(first byte, payload)`; `None` when it hung up.
fn frame(p: &mut Page, sock: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    sock.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
    let started = Instant::now();
    let mut take = |n: usize| -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut byte = [0];
        while out.len() < n {
            match sock.read(&mut byte) {
                Ok(0) => return None,
                Ok(_) => out.push(byte[0]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    assert!(started.elapsed() < GUARD, "no frame came");
                    p.turn();
                }
                Err(_) => return None,
            }
        }
        Some(out)
    };
    let head = take(2)?;
    assert!(head[1] >= 0x80 && head[1] & 0x7f < 126, "short and masked");
    let key = take(4)?;
    let payload = take(usize::from(head[1] & 0x7f))?;
    Some((head[0], payload.iter().zip(key.iter().cycle()).map(|(b, k)| b ^ k).collect()))
}

struct Site {
    port: u16,
    asked: Receiver<Asked>,
}

/// What the server has at a path: the status line's end, more headers, and the markup.
type Answer = (String, String, String);

fn site(pages: std::collections::HashMap<String, Answer>) -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (send, asked) = channel();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let mut sock = sock.unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && matches!(sock.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            if head.contains("Upgrade: websocket") {
                if send.send(Asked { head, sock }).is_err() {
                    return;
                }
            } else if !head.is_empty() {
                let other = ("200 OK".to_string(), String::new(), "<p>next</p>".to_string());
                let (status, headers, body) = head.split(' ').nth(1).and_then(|path| pages.get(path)).unwrap_or(&other);
                let _ = write!(sock, "HTTP/1.1 {status}\r\nContent-Type: text/html\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len());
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

/// Loads a page that logs what its sockets hear.
fn page_with(headers: &str, markup: &str, script: &str) -> Page {
    page_in(true, headers, markup, script)
}

fn page_in(web_socket: bool, headers: &str, markup: &str, script: &str) -> Page {
    page_of(
        web_socket,
        headers,
        &format!(
            r#"{markup}<body><script>
var log = [];
function hear(ws) {{
  ws.onopen = function () {{ log.push('open:' + ws.readyState); }};
  ws.onerror = function () {{ log.push('error:' + ws.readyState); }};
  ws.onmessage = function (e) {{ log.push(e.data); }};
  ws.onclose = function (e) {{ log.push('close:' + [ws.readyState, e.code, e.reason, e.wasClean].join()); }};
  return ws;
}}
{script}
</script>"#
        ),
    )
}

fn page_of(web_socket: bool, headers: &str, markup: &str) -> Page {
    // Said, not the default: these tests are for the feature, whichever way it ships.
    let config = EngineConfig { web_socket, ..EngineConfig::default() };
    page_from(config, [("/".to_string(), ("200 OK".to_string(), headers.to_string(), markup.to_string()))].into())
}

fn page_from(config: EngineConfig, pages: std::collections::HashMap<String, Answer>) -> Page {
    let site = site(pages);
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", site.port)).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load");
    Page { engine, view, rt, site }
}

fn page(script: &str) -> Page {
    page_with("", "", script)
}

impl Page {
    fn asked(&mut self) -> Asked {
        let started = Instant::now();
        loop {
            if let Ok(asked) = self.site.asked.try_recv() {
                return asked;
            }
            assert!(started.elapsed() < GUARD, "no socket was asked for; log {}", self.log());
            self.turn();
        }
    }
    fn turn(&mut self) -> LivePump {
        let turn = self.rt.block_on(self.engine.pump_live(self.view, 16));
        std::thread::sleep(Duration::from_millis(3));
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

#[test]
fn switched_off_a_page_has_fetch_and_no_websocket() {
    let mut p = page_in(false, "", "", "log.push(typeof WebSocket, typeof fetch);");
    assert_eq!(p.log(), "undefined function");
}

/// The load ends while the socket is still shaking hands; then messages both ways, and an idle socket
/// asks for no turns.
#[test]
fn a_socket_opened_by_the_load_talks_after_it() {
    let mut p = page("var ws = hear(new WebSocket('/chat', ['a', 'b']));");
    let mut s = p.asked();
    let port = p.site.port;
    assert!(s.head.starts_with("GET /chat HTTP/1.1\r\n"), "{}", s.head);
    assert_eq!(s.header("Host"), Some(format!("127.0.0.1:{port}").as_str()));
    assert_eq!(s.header("Origin"), Some(format!("http://127.0.0.1:{port}").as_str()));
    assert_eq!(s.header("Sec-WebSocket-Protocol"), Some("a, b"));
    assert_eq!(s.header("Sec-WebSocket-Extensions"), None);
    // Neither of the two asked for was chosen: refused.
    s.accept(b"");
    p.wait_log("error:3 close:3,1006,,false");

    let mut p = page("var ws = hear(new WebSocket('/chat'));");
    let mut s = p.asked();
    s.accept(&message("hello"));
    p.wait_log("open:1 hello");
    p.run("ws.send('hi \\u20ac'); ws.send(new Uint8Array([1, 2]))");
    assert_eq!(frame(&mut p, &mut s.sock), Some((0x81, "hi \u{20ac}".as_bytes().to_vec())));
    assert_eq!(frame(&mut p, &mut s.sock), Some((0x82, vec![1, 2])));
    let started = Instant::now();
    while text(&mut p.engine, p.view, "String(ws.bufferedAmount)") != "0" {
        assert!(started.elapsed() < GUARD);
        p.turn();
    }
    p.turn();
    assert_eq!(p.turn().in_flight, 0, "an idle socket is not work");
}

/// An answer sent from `onmessage` leaves in the turn that delivered the message.
#[test]
fn an_answer_leaves_in_the_same_turn() {
    let mut p = page("var ws = hear(new WebSocket('/s')); ws.onmessage = function (e) { log.push(e.data); ws.send('re:' + e.data); };");
    let mut s = p.asked();
    s.accept(b"");
    p.wait_log("open:1");
    s.say("a");
    let started = Instant::now();
    while p.turn().requests == 0 {
        assert!(started.elapsed() < GUARD);
    }
    // No further turn runs.
    s.sock.set_read_timeout(Some(GUARD)).unwrap();
    let mut got = [0; 10];
    s.sock.read_exact(&mut got).unwrap();
    assert_eq!(got[0], 0x81);
}

/// A hidden page's timers are held back; a message, like every other task, is not.
#[test]
fn a_hidden_page_hears_its_messages() {
    let mut p = page("var ws = hear(new WebSocket('/s'));");
    let mut s = p.asked();
    s.accept(b"");
    p.wait_log("open:1");
    p.engine.set_page_hidden(p.view, true);
    assert_eq!(text(&mut p.engine, p.view, "document.visibilityState"), "hidden");
    s.say("a");
    let started = Instant::now();
    while p.turn().requests == 0 {
        assert!(started.elapsed() < GUARD);
    }
    assert_eq!(p.log(), "open:1 a");
}

#[test]
fn both_ways_of_closing() {
    let mut p = page("var ws = hear(new WebSocket('/s'));");
    let mut s = p.asked();
    s.accept(b"");
    p.wait_log("open:1");
    p.run("ws.close(3001, 'mine')");
    assert_eq!(frame(&mut p, &mut s.sock), Some((0x88, b"\x0b\xb9mine".to_vec())));
    s.sock.write_all(b"\x88\x06\x0b\xb9mine").unwrap();
    drop(s);
    p.wait_log("open:1 close:3,3001,mine,true");

    let mut p = page("var ws = hear(new WebSocket('/s'));");
    let mut s = p.asked();
    s.accept(&[message("last"), b"\x88\x05\x03\xe8bye".to_vec()].concat());
    assert_eq!(frame(&mut p, &mut s.sock), Some((0x88, b"\x03\xe8bye".to_vec())));
    drop(s);
    p.wait_log("open:1 last close:3,1000,bye,true");
}

#[test]
fn a_lost_connection_and_a_broken_one() {
    let mut p = page("var ws = hear(new WebSocket('/s'));");
    let mut s = p.asked();
    s.accept(b"");
    p.wait_log("open:1");
    drop(s);
    p.wait_log("open:1 close:3,1006,,false");

    let mut p = page("var ws = hear(new WebSocket('/s'));");
    p.asked().accept(b"\x83\x00");
    p.wait_log("open:1 error:3 close:3,1006,,false");
}

/// As Chrome does, the server is told that the page went away (1001).
#[test]
fn a_navigation_closes_the_pages_sockets() {
    let mut p = page("var ws = hear(new WebSocket('/s'));");
    let mut s = p.asked();
    s.accept(b"");
    p.wait_log("open:1");
    let next = Url::parse(&format!("http://127.0.0.1:{}/next", p.site.port)).unwrap();
    p.rt.block_on(p.engine.load_url(p.view, next)).expect("load");
    assert_eq!(frame(&mut p, &mut s.sock), Some((0x88, vec![0x03, 0xe9])));
    assert_eq!(frame(&mut p, &mut s.sock), None);
}

#[test]
fn a_closed_view_closes_its_sockets() {
    let mut p = page("var ws = hear(new WebSocket('/s'));");
    let mut s = p.asked();
    s.accept(b"");
    p.wait_log("open:1");
    p.engine.destroy_view(p.view).unwrap();
    s.sock.set_read_timeout(Some(GUARD)).unwrap();
    let mut got = [0; 8];
    s.sock.read_exact(&mut got).unwrap();
    assert_eq!(got[..2], [0x88, 0x82]);
}

/// The page's CSP, from its header or its markup: `error`, no `close`, and nothing on the network.
#[test]
fn connect_src_is_enforced() {
    let refused = "connect-src 'none'; upgrade-insecure-requests";
    let script = "var ws = hear(new WebSocket('/s'));";
    for mut p in [
        page_with(&format!("Content-Security-Policy: {refused}\r\n"), "", script),
        page_with("", &format!(r#"<meta http-equiv="Content-Security-Policy" content="{refused}">"#), script),
    ] {
        p.wait_log("error:3");
        assert!(p.site.asked.try_recv().is_err());
    }
    let mut p = page_with("Content-Security-Policy: default-src 'none'; connect-src 'self'\r\n", "", script);
    let mut s = p.asked();
    s.accept(b"");
    p.wait_log("open:1");
}

/// Where our answer is another one, with ours. The frames of a page's markup are asked for when its scripts have run;
/// and a frame is not led elsewhere by its `location` yet: it keeps its document, which keeps its policies.
const DIFFERENT: [(&str, &str); 6] = [
    ("a blank frame of the markup before a script's meta", "error"),
    ("a framed page its page with a meta sends to about:blank", "open"),
    ("a framed page with a meta its page sends to about:blank", "error"),
    ("a framed page a sibling with a meta sends to about:blank", "open"),
    ("a framed page with a meta a sibling sends to about:blank", "error"),
    ("a blank frame its page sends to about:blank after a meta", "open"),
];

/// Which policies a document's sockets are held to, as Chrome 148 takes them
/// (tools/parity_oracle/meta_connect_src_log.mjs): a page's, a framed page's and a blank frame's.
#[test]
fn sockets_are_held_to_their_own_documents_policies() {
    let file: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/meta_connect_src_cases.json")).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let (cases, mut wrong) = (file["cases"].as_array().unwrap(), Vec::new());
    assert!(cases.len() >= 70);
    let answer = |page: &serde_json::Value| -> Answer {
        let of = |name: &str| page[name].as_str().unwrap_or_default();
        let headers = page["headers"].as_object().into_iter().flatten().map(|(name, value)| format!("{name}: {}\r\n", value.as_str().unwrap()));
        let markup = format!("<!DOCTYPE html><html><head>{}</head><body>{}</body></html>", of("head"), of("body"));
        (format!("{} x", page["status"].as_u64().unwrap_or(200)), headers.collect(), markup)
    };
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let frames = case["frames"].as_object().into_iter().flatten().map(|(path, page)| (path.clone(), answer(page)));
        let config = EngineConfig { web_socket: true, nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut p = page_from(config, frames.chain([("/".to_string(), answer(case))]).collect());
        let turns = |p: &mut Page| (0..12).for_each(|_| drop(p.turn()));
        turns(&mut p);
        for script in case["run"].as_array().into_iter().flatten() {
            p.engine.execute_script(p.view, script.as_str().unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
            turns(&mut p);
        }
        let (from, then) = (case["window"].as_str().unwrap_or("window"), case["then"].as_str().unwrap_or_default());
        let from = serde_json::to_string(from).unwrap();
        let open = format!(
            "var log = []; var ws = new ((0, eval)({from}).WebSocket)('ws://' + location.host + '/s'); ws.onerror = function () {{ log.push('error'); }}; {then}"
        );
        p.engine.execute_script(p.view, &open).unwrap_or_else(|e| panic!("{name}: {e}"));
        let started = Instant::now();
        let ours = loop {
            p.turn();
            if p.site.asked.try_recv().is_ok() {
                break "open";
            }
            if p.log() == "error" {
                break "error";
            }
            assert!(started.elapsed() < GUARD, "{name}");
        };
        let want = DIFFERENT.iter().find(|(case, _)| *case == name).map_or_else(|| case["expect"].as_str().unwrap(), |(_, ours)| ours);
        if ours != want {
            wrong.push(format!("{name}: want {want}, ours {ours}"));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// More than one turn takes: all of it arrives, in order.
#[test]
fn a_burst_arrives_whole_and_in_order() {
    let mut p = page("var n = 0, wrong = 0; var ws = new WebSocket('/s'); ws.onmessage = function (e) { if (e.data !== String(n)) wrong++; n++; };");
    let mut s = p.asked();
    s.accept(b"");
    let all: Vec<u8> = (0..5000).flat_map(|i| message(&i.to_string())).collect();
    let mut sock = s.sock.try_clone().unwrap();
    let writer = std::thread::spawn(move || sock.write_all(&all).unwrap());
    let started = Instant::now();
    while text(&mut p.engine, p.view, "n + ',' + wrong") != "5000,0" {
        assert!(started.elapsed() < GUARD, "{}", text(&mut p.engine, p.view, "n + ',' + wrong"));
        let turn = p.turn();
        assert!(turn.requests <= web_sockets::ITEMS_PER_TURN + 1);
    }
    writer.join().unwrap();
}
