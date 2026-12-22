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

/// The pictures after `next` replaces page A, each with when it came
/// (from the moment the page had its document), until blue or `limit`.
fn pictures(next: &str, hold: Duration, limit: Duration) -> Vec<(&'static str, Duration)> {
    let base = server();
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
    view.wry_load_url(&format!("{base}{next}")).unwrap();
    while view.content.as_ref().unwrap().committed_nav() == first {
        assert!(Instant::now() < deadline, "{next} did not come");
        assert_eq!(picture(&view), "green", "cleared before the next page was there");
        turn(&view);
    }
    let started = Instant::now();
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
