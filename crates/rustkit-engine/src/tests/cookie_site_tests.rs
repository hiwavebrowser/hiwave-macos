//! `SameSite` cookies on top-level loads, by who started them (Chrome 148: tools/parity_oracle/samesite_cases.json).
//!
//! One loopback server is two sites, `127.0.0.1` (ours, which holds the cookies) and `localhost` (the other).
//! `/set` sets one cookie of each kind; `/echo` answers with the names it was sent. Runs in the engine headless
//! lib suite.

use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

const BLOCK: &str = "display:block;width:400px;height:300px;margin:0";
const KINDS: &str = "Set-Cookie: strict=1; SameSite=Strict; Path=/\r\nSet-Cookie: lax=1; SameSite=Lax; Path=/\r\n\
    Set-Cookie: none=1; SameSite=None; Secure; Path=/\r\nSet-Cookie: plain=1; Path=/\r\n";
const ALL: &str = "lax none plain strict";

fn body(path: &str, target: &str, cookies: &str) -> String {
    let html = match path {
        "/link" => format!(r#"<a href="{target}" style="{BLOCK}">l</a>"#),
        "/noref" => format!(r#"<a href="{target}" rel=noreferrer style="{BLOCK}">l</a>"#),
        "/tab" => format!(r#"<a href="{target}" target=_blank style="{BLOCK}">l</a>"#),
        "/get" => format!(r#"<form action="{target}"><button style="{BLOCK}">s</button></form>"#),
        "/post" => format!(r#"<form method=post action="{target}"><button style="{BLOCK}">s</button></form>"#),
        "/script" => format!("<script>location.href = '{target}';</script>"),
        "/field" => format!(r#"<form action="{target}"><input name=q autofocus style="{BLOCK}"></form>"#),
        // An identity provider's page that posts the answer back by itself (OAuth's `response_mode=form_post`).
        "/idp" => format!(r#"<form method=post action="{target}"><input type=hidden name=code value=1></form><script>document.forms[0].submit();</script>"#),
        "/refresh" => format!(r#"<meta http-equiv=refresh content="0;url={target}">"#),
        _ => format!("<pre id=r>{cookies}</pre>"),
    };
    format!("<!doctype html><body style=\"margin:0\">{html}")
}

fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut buf = [0u8; 4096];
                // The body too: a connection closed with some of it unread is reset.
                loop {
                    if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                        let length = String::from_utf8_lossy(&head[..end])
                            .lines()
                            .find_map(|l| l.split_once(": ").filter(|(n, _)| n.eq_ignore_ascii_case("content-length")))
                            .and_then(|(_, v)| v.trim().parse::<usize>().ok());
                        if head.len() >= end + 4 + length.unwrap_or(0) {
                            break;
                        }
                    }
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let url = Url::parse(&format!("http://x{}", head.split_whitespace().nth(1).unwrap_or("/"))).unwrap();
                let target = url.query_pairs().find(|(k, _)| k == "to").map(|(_, v)| v.to_string()).unwrap_or_default();
                let mut names: Vec<&str> = head
                    .lines()
                    .find_map(|l| l.split_once(": ").filter(|(n, _)| n.eq_ignore_ascii_case("cookie")))
                    .map(|(_, v)| v.split("; ").filter_map(|c| c.split('=').next()).collect())
                    .unwrap_or_default();
                names.sort();
                let (status, extra) = match url.path() {
                    "/302" => ("302 Found", format!("location: {target}\r\n")),
                    "/307" => ("307 Temporary Redirect", format!("location: {target}\r\n")),
                    "/set" => ("200 OK", KINDS.to_string()),
                    _ => ("200 OK", String::new()),
                };
                let body = body(url.path(), &target, &names.join(" "));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-type: text/html\r\ncache-control: no-store\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

struct Probe {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    port: u16,
}

impl Probe {
    /// A view whose jar holds our site's cookies.
    fn new() -> Self {
        let port = serve();
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let mut probe = Probe { engine, view, rt, port };
        probe.load(probe.ours("/set", ""));
        probe
    }
    fn at(&self, host: &str, path: &str, to: &str) -> Url {
        Url::parse_with_params(&format!("http://{host}:{}{path}", self.port), (!to.is_empty()).then_some(("to", to))).unwrap()
    }
    fn ours(&self, path: &str, to: &str) -> Url {
        self.at("127.0.0.1", path, to)
    }
    fn other(&self, path: &str, to: &str) -> Url {
        self.at("localhost", path, to)
    }
    fn load(&mut self, url: Url) {
        self.rt.block_on(self.engine.load_url(self.view, url)).expect("loads");
    }
    /// The navigation the page at `from` asks for, clicking its link or button when it has one.
    fn asked(&mut self, from: Url) -> Url {
        self.load(from);
        // Before the click, which drops a submission the page made already.
        let asked = self.engine.take_script_navigation(self.view);
        let clicked = asked.or_else(|| self.engine.click_at_point(self.view, 50.0, 50.0).navigate);
        for _ in 0..200 {
            let asked = clicked.clone().or_else(|| self.engine.take_script_navigation(self.view));
            if let Some(url) = asked {
                return Url::parse(&url).unwrap();
            }
            self.rt.block_on(async {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            });
            let _ = self.rt.block_on(self.engine.pump_live_real(self.view, 10));
        }
        panic!("the page asked for no navigation");
    }
    fn follow(&mut self, from: Url) -> String {
        let url = self.asked(from);
        self.load(url);
        self.sent()
    }
    /// The cookies `/echo` was sent.
    fn sent(&mut self) -> String {
        text(self.engine.execute_script(self.view, "document.getElementById('r').textContent").expect("reads"))
    }
}

/// The string a script's value prints as `String("...")`.
fn text(value: String) -> String {
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

#[test]
fn a_typed_address_and_our_own_pages_send_every_cookie() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    p.load(echo.clone());
    assert_eq!(p.sent(), ALL, "typed");
    for path in ["/link", "/noref", "/get", "/post", "/script", "/refresh"] {
        let from = p.ours(path, echo.as_str());
        assert_eq!(p.follow(from), ALL, "{path}");
    }
}

#[test]
fn another_sites_page_sends_all_but_strict_with_a_get() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    for path in ["/link", "/noref", "/get", "/script", "/refresh"] {
        let from = p.other(path, echo.as_str());
        assert_eq!(p.follow(from), "lax none plain", "{path}");
    }
}

#[test]
fn another_sites_form_post_sends_none_and_a_new_plain_cookie() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    let from = p.other("/post", echo.as_str());
    assert_eq!(p.follow(from), "none plain");
    // A 307 posts again; a 302 turns the POST into a GET.
    let (again, get) = (p.other("/307", echo.as_str()), p.other("/302", echo.as_str()));
    let from = p.other("/post", again.as_str());
    assert_eq!(p.follow(from), "none plain", "307");
    let from = p.other("/post", get.as_str());
    assert_eq!(p.follow(from), "lax none plain", "302");
}

/// A redirect does not make another site of a load the user started, nor ours of another site's.
#[test]
fn a_redirect_keeps_who_started_the_load() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    p.load(p.other("/302", echo.as_str()));
    assert_eq!(p.sent(), ALL, "typed, through another site");
    let through = p.ours("/302", echo.as_str());
    let from = p.other("/link", through.as_str());
    assert_eq!(p.follow(from), "lax none plain", "another site's link, through ours");
}

#[test]
fn a_reload_and_back_keep_who_started_the_load() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    let from = p.other("/link", echo.as_str());
    p.follow(from);
    p.rt.block_on(p.engine.reload(p.view)).unwrap();
    assert_eq!(p.sent(), "lax none plain", "reload after another site's link");
    p.load(p.other("/x", ""));
    p.rt.block_on(p.engine.go_back(p.view)).unwrap();
    assert_eq!(p.sent(), "lax none plain", "back to it");
    p.load(echo);
    p.rt.block_on(p.engine.reload(p.view)).unwrap();
    assert_eq!(p.sent(), ALL, "reload after a typed address");
}

/// Back and forward repeat the entry's own load, whichever site's page they leave.
#[test]
fn a_history_step_is_not_the_page_it_leaves() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    p.load(echo);
    p.load(p.other("/x", ""));
    p.rt.block_on(p.engine.go_back(p.view)).unwrap();
    assert_eq!(p.sent(), ALL, "back to a typed address from another site's page");
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    let from = p.other("/link", echo.as_str());
    p.follow(from);
    p.rt.block_on(p.engine.go_back(p.view)).unwrap();
    p.rt.block_on(p.engine.go_forward(p.view)).unwrap();
    assert_eq!(p.sent(), "lax none plain", "forward to what its link opened");
}

/// One address twice in a tab, from another site's link and typed: a load that repeats one of them is like that one.
#[test]
fn a_repeated_navigation_is_like_its_own_first_load() {
    for typed_first in [false, true] {
        let mut p = Probe::new();
        let echo = p.ours("/echo", "");
        let mut navs = Vec::new();
        for typed in [typed_first, !typed_first] {
            if typed {
                p.load(echo.clone());
            } else {
                let from = p.other("/link", echo.as_str());
                p.follow(from);
            }
            navs.push((p.engine.nav_id(p.view).unwrap(), if typed { ALL } else { "lax none plain" }));
            p.load(p.other("/x", ""));
        }
        for (nav_id, cookies) in navs {
            p.engine.next_load_by(p.view, LoadBy::Repeat(nav_id));
            p.load(echo.clone());
            assert_eq!(p.sent(), cookies, "typed first {typed_first}");
        }
        p.engine.next_load_by(p.view, LoadBy::Repeat(u64::MAX));
        p.load(echo);
        assert_eq!(p.sent(), "lax none plain", "one that is not remembered");
    }
}

/// A tab opened by a page is that page's, in the view that asked and in one of its own.
#[test]
fn a_new_tab_is_the_page_that_opened_it() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    for (from, sent) in [(p.other("/tab", echo.as_str()), "lax none plain"), (p.ours("/tab", echo.as_str()), ALL)] {
        p.load(from);
        // The press is the user activation a new tab needs.
        p.engine.mouse_down_at_point(p.view, 50.0, 50.0);
        p.engine.click_at_point(p.view, 50.0, 50.0);
        let open = p.engine.take_open_requests(p.view).pop().expect("a tab");
        let own = p.engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        p.engine.arm_opener(own, &open.url, open.from.clone());
        let asked = std::mem::replace(&mut p.view, own);
        p.engine.next_load_by(p.view, LoadBy::Page);
        p.load(echo.clone());
        assert_eq!(p.sent(), sent, "its own view");
        p.view = asked;
        p.engine.next_load_by(p.view, LoadBy::Page);
        p.load(echo.clone());
        assert_eq!(p.sent(), sent, "the view that asked");
    }
}

/// A page's load that nothing armed is an unknown page's; the user's own load is not the page's that armed the
/// same URL before it.
#[test]
fn the_embedder_says_who_asks() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    p.engine.next_load_by(p.view, LoadBy::Page);
    p.load(echo.clone());
    assert_eq!(p.sent(), "lax none plain");
    let from = p.other("/link", echo.as_str());
    let url = p.asked(from);
    p.engine.next_load_by(p.view, LoadBy::User);
    p.load(url);
    assert_eq!(p.sent(), ALL);
}

/// Script on our page reads and writes every kind, however the page was reached.
#[test]
fn document_cookie_is_the_pages_own() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    let from = p.other("/link", echo.as_str());
    p.follow(from);
    let read = p.engine.execute_script(p.view, "document.cookie = 'mine=1; SameSite=Strict; Path=/'; document.cookie.split('; ').map(function (c) { return c.split('=')[0]; }).sort().join(' ')").unwrap();
    assert_eq!(text(read), "lax mine none plain strict");
}

/// Signing in through another site: our page goes to the provider, which answers with a GET or a form POST.
#[test]
fn a_sign_in_round_trip_carries_its_cookie() {
    let mut p = Probe::new();
    let echo = p.ours("/echo", "");
    // The provider answers with a redirect: the state cookie may be Lax.
    let answer = p.other("/302", echo.as_str());
    let from = p.ours("/link", answer.as_str());
    let sent = p.follow(from);
    assert!(["lax", "none", "plain"].iter().all(|c| sent.contains(c)), "redirect: {sent}");
    // It answers with a form POST: the state cookie must be None, or new without the attribute.
    let provider = p.other("/idp", echo.as_str());
    let from = p.ours("/link", provider.as_str());
    let url = p.asked(from);
    let answer = p.asked(url);
    p.load(answer);
    assert_eq!(p.sent(), "none plain", "form POST");
    // And our answer to that POST is a redirect to the signed-in page.
    let home = p.ours("/302", echo.as_str());
    let from = p.other("/idp", home.as_str());
    assert_eq!(p.follow(from), "lax none plain", "form POST, then our redirect");
}
