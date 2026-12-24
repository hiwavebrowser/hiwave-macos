//! What the view shows between a page and the next one: the old picture for a
//! moment, then nothing, then the new page. Headless content views on a local
//! server. Run by `cargo test -p hiwave-app --bin hiwave left_page_tests`.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use super::*;

/// `/a` is green. `/sheet?<ms>` is blue and waits that long for its style sheet.
fn server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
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
                let (name, wait) = path.split_once('?').unwrap_or((&path, "0"));
                let block = |colour: &str| format!("<body style='margin:0'><div style='width:200px;height:100px;background:{colour}'></div></body>");
                let (kind, body) = match name {
                    "/a" => ("text/html", format!("<!doctype html>{}", block("#00ff00"))),
                    "/sheet" => ("text/html", format!("<!doctype html><link rel=stylesheet href='/css?{wait}'>{}", block("#0000ff"))),
                    _ => {
                        std::thread::sleep(Duration::from_millis(wait.parse().unwrap_or(0)));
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

/// How page A is left.
#[derive(Clone, Copy, PartialEq)]
enum Leave {
    /// From the browser's UI, the page untouched.
    Untouched,
    /// The same after a press on the page.
    Pressed,
    /// The page's script leaves, the page untouched.
    Script,
}

/// [`pictures_of`] a page of A's own origin, A untouched.
fn pictures(next: &str, hold: Duration, limit: Duration) -> Vec<(&'static str, Duration)> {
    let base = server();
    pictures_of(&base, &format!("{base}{next}"), Leave::Untouched, hold, limit)
}

/// The pictures after `next` replaces page A of `base`, each with when it
/// came (from the moment the page had its document), until blue or `limit`.
fn pictures_of(base: &str, next: &str, leave: Leave, hold: Duration, limit: Duration) -> Vec<(&'static str, Duration)> {
    let view = RustKitView::headless_content(Bounds::new(0, 0, 400, 300));
    view.picture_hold.set(hold);
    let turn = |view: &RustKitView| {
        let wait = view.process_events();
        view.render();
        std::thread::sleep(Duration::from_millis(4));
        wait
    };
    view.wry_load_url(&format!("{base}/a")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while picture(&view) != "green" || view.page_loading() {
        assert!(Instant::now() < deadline, "page A");
        turn(&view);
    }
    let first = view.content.as_ref().unwrap().committed_nav();
    if leave == Leave::Pressed {
        view.mouse_down_at_point(20.0, 20.0);
        view.click_at_point(20.0, 20.0);
    }
    let mut next = next.to_string();
    if leave == Leave::Script {
        view.wry_evaluate_script(&format!("location.href = '{next}'")).unwrap();
        next = loop {
            assert!(Instant::now() < deadline, "the script did not leave");
            turn(&view);
            if let Some((url, _)) = view.take_script_navigation() {
                break url;
            }
        };
    }
    view.wry_load_url(&next).unwrap();
    while view.content.as_ref().unwrap().committed_nav() == first {
        assert!(Instant::now() < deadline, "{next} did not come");
        assert_eq!(picture(&view), "green", "cleared before the next page was there");
        turn(&view);
    }
    let started = Instant::now();
    turn(&view);
    let mut seen = vec![(picture(&view), Duration::ZERO)];
    while started.elapsed() < limit && seen.last().unwrap().0 != "blue" {
        let wait = turn(&view);
        let now = picture(&view);
        if now == "green" {
            assert!(wait.is_some(), "nothing would wake the window to clear it");
        }
        if now != seen.last().unwrap().0 {
            seen.push((now, started.elapsed()));
        }
    }
    seen
}

#[test]
fn a_page_that_does_not_draw_leaves_the_view_empty() {
    let hold = Duration::from_millis(300);
    let seen = pictures("/sheet?20000", hold, Duration::from_secs(3));
    let names: Vec<_> = seen.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["green", "blank"], "{seen:?}");
    assert!(seen[1].1 >= hold / 2 && seen[1].1 < Duration::from_millis(1500), "{seen:?}");
}

#[test]
fn a_page_that_draws_soon_has_no_blank_frame_before_it() {
    let seen = pictures("/sheet?200", Duration::from_secs(5), Duration::from_secs(10));
    assert!(seen.iter().all(|(name, _)| *name != "blank"), "{seen:?}");
    assert_eq!(seen.last().unwrap().0, "blue", "{seen:?}");
}

#[test]
fn a_page_that_draws_late_replaces_the_empty_view() {
    let seen = pictures("/sheet?1500", Duration::from_millis(200), Duration::from_secs(15));
    let names: Vec<_> = seen.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["green", "blank", "blue"], "{seen:?}");
}

/// Chrome 148 (`Navigator::DidNavigate`): the old picture stays for a page of
/// the same origin, or when the person has used the page they leave.
#[test]
fn another_origins_page_takes_an_untouched_pages_picture_away_at_once() {
    for leave in [Leave::Script, Leave::Untouched] {
        let (base, other) = (server(), server());
        let seen = pictures_of(&base, &format!("{other}/sheet?700"), leave, Duration::from_secs(5), Duration::from_secs(10));
        let names: Vec<_> = seen.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["blank", "blue"], "{seen:?}");
    }
}

#[test]
fn another_origins_page_replaces_the_picture_of_a_page_the_person_used() {
    let (base, other) = (server(), server());
    let seen = pictures_of(&base, &format!("{other}/sheet?700"), Leave::Pressed, Duration::from_secs(5), Duration::from_secs(10));
    let names: Vec<_> = seen.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["green", "blue"], "{seen:?}");
}

#[test]
fn a_script_that_goes_to_the_same_origin_keeps_the_picture() {
    let base = server();
    let seen = pictures_of(&base, &format!("{base}/sheet?700"), Leave::Script, Duration::from_secs(5), Duration::from_secs(10));
    let names: Vec<_> = seen.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["green", "blue"], "{seen:?}");
}
