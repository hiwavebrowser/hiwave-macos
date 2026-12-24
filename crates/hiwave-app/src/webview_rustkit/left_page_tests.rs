//! What the view shows between a page and the next one: the old picture for a
//! moment, then nothing, then the new page. Headless content views on a local
//! server. Run by `cargo test -p hiwave-app --bin hiwave left_page_tests`.
//!
//! No test here depends on how fast the machine is: the next page draws when
//! the test lets its style sheet go, and the hold ends when the test says so.
//! The one deadline is for a page that never answers.

use std::io::{Read, Write};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::*;

/// Holds the style sheet back until [`Sheet::send`].
#[derive(Clone, Default)]
struct Sheet(Arc<(Mutex<bool>, Condvar)>);

impl Sheet {
    fn send(&self) {
        *self.0 .0.lock().unwrap() = true;
        self.0 .1.notify_all();
    }

    fn wait(&self) {
        let _sent = self.0 .1.wait_while(self.0 .0.lock().unwrap(), |sent| !*sent).unwrap();
    }
}

/// `/a` is green. `/next` is blue and cannot draw before its style sheet.
fn server(sheet: &Sheet) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let sheet = sheet.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let sheet = sheet.clone();
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut buf = [0u8; 2048];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let path = String::from_utf8_lossy(&request).split_whitespace().nth(1).unwrap_or("").to_string();
                let block = |colour: &str| format!("<body style='margin:0'><div style='width:200px;height:100px;background:{colour}'></div></body>");
                let (kind, body) = match path.as_str() {
                    "/a" => ("text/html", format!("<!doctype html>{}", block("#00ff00"))),
                    "/next" => ("text/html", format!("<!doctype html><link rel=stylesheet href=/css>{}", block("#0000ff"))),
                    _ => {
                        sheet.wait();
                        ("text/css", "p { color: red }".to_string())
                    }
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    base
}

fn picture(view: &RustKitView) -> &'static str {
    let list = view.latest_commit.borrow().as_ref().and_then(|c| c.list.clone());
    let drawn = list.map(|list| format!("{:?}", list.commands)).unwrap_or_default();
    match (drawn.contains("r: 0, g: 255, b: 0"), drawn.contains("r: 0, g: 0, b: 255")) {
        (true, _) => "green",
        (_, true) => "blue",
        _ => "blank",
    }
}

/// A turn of the event loop. How long it may sleep.
fn turn(view: &RustKitView) -> Option<Duration> {
    let wait = view.process_events();
    view.render();
    std::thread::sleep(Duration::from_millis(2));
    wait
}

/// Turns until `done` has an answer.
fn until<T>(view: &RustKitView, what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(answer) = done() {
            return answer;
        }
        assert!(Instant::now() < deadline, "never: {what}");
        turn(view);
    }
}

/// How page A is left.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leave {
    /// From the browser's UI, the page untouched.
    Untouched,
    /// The same after a press on the page.
    Pressed,
    /// The page's script leaves, the page untouched.
    Script,
}

/// Longer than any test: the hold ends by [`Left::time_is_up`] alone.
const NEVER: Duration = Duration::from_secs(3600);

/// A view whose page A has been replaced by a page that cannot draw yet.
struct Left {
    view: RustKitView,
    sheet: Sheet,
}

impl Left {
    fn new(leave: Leave, same_origin: bool) -> Self {
        let sheet = Sheet::default();
        let base = server(&sheet);
        let mut next = format!("{}/next", if same_origin { base.clone() } else { server(&sheet) });
        let view = RustKitView::headless_content(Bounds::new(0, 0, 400, 300));
        assert_eq!(view.picture_hold.replace(NEVER), Duration::from_secs(4));
        view.wry_load_url(&format!("{base}/a")).unwrap();
        until(&view, "page A", || (picture(&view) == "green" && !view.page_loading()).then_some(()));
        if leave == Leave::Pressed {
            // The page must hear the press first: one still queued when a load is asked for is dropped.
            view.wry_evaluate_script("addEventListener('pointerdown', () => { window.heard = 'heard' })").unwrap();
            view.mouse_down_at_point(20.0, 20.0);
            let mut said = view.eval_answer("String(window.heard)");
            let said = until(&view, "the page heard the press", || said.try_recv().ok());
            assert!(said.as_ref().is_ok_and(|said| said.contains("heard")), "{said:?}");
        }
        if leave == Leave::Script {
            view.wry_evaluate_script(&format!("location.href = '{next}'")).unwrap();
            next = until(&view, "the script left", || view.take_script_navigation()).0;
        }
        let page_a = view.content.as_ref().unwrap().committed_nav();
        view.wry_load_url(&next).unwrap();
        until(&view, "the next page took over", || {
            let there = view.content.as_ref().unwrap().committed_nav() != page_a;
            assert!(there || picture(&view) == "green", "cleared before the next page was there");
            there.then_some(())
        });
        turn(&view);
        Self { view, sheet }
    }

    /// As when the hold's time has passed.
    fn time_is_up(&self) {
        assert!(self.view.clear_at.replace(Some(Instant::now())).is_some(), "the picture is not held");
    }

    /// The next page may draw: the pictures from now until it has.
    fn draw(&self) -> Vec<&'static str> {
        let mut seen = vec![picture(&self.view)];
        self.sheet.send();
        until(&self.view, "the next page drew", || {
            let now = picture(&self.view);
            if seen.last() != Some(&now) {
                seen.push(now);
            }
            (now == "blue").then_some(())
        });
        seen
    }
}

#[test]
fn a_page_that_draws_late_replaces_the_empty_view() {
    let asked = Instant::now();
    let left = Left::new(Leave::Untouched, true);
    assert_eq!(picture(&left.view), "green");
    let at = left.view.clear_at.get().expect("the picture is held for a time");
    assert!(at >= asked + NEVER && at <= Instant::now() + NEVER, "the hold runs from the commit");
    // Nothing else would wake the window to clear it, and a turn does not start the time again.
    assert!(turn(&left.view).is_some_and(|wait| wait <= NEVER));
    assert_eq!(left.view.clear_at.get(), Some(at));
    left.time_is_up();
    turn(&left.view);
    assert_eq!(picture(&left.view), "blank");
    assert_eq!(left.draw(), ["blank", "blue"]);
}

/// Chrome 148 (`Navigator::DidNavigate`): the old picture stays for a page of
/// the same origin, or when the person has used the page they leave.
#[test]
fn a_page_of_the_same_origin_replaces_the_picture_with_no_blank_between() {
    for leave in [Leave::Untouched, Leave::Script] {
        assert_eq!(Left::new(leave, true).draw(), ["green", "blue"], "{leave:?}");
    }
}

#[test]
fn another_origins_page_takes_an_untouched_pages_picture_away_at_once() {
    for leave in [Leave::Untouched, Leave::Script] {
        assert_eq!(Left::new(leave, false).draw(), ["blank", "blue"], "{leave:?}");
    }
}

#[test]
fn another_origins_page_replaces_the_picture_of_a_page_the_person_used() {
    assert_eq!(Left::new(Leave::Pressed, false).draw(), ["green", "blue"]);
}
