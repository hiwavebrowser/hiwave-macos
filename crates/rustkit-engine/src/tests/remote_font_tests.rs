use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The requests the font server holds, and the most it held at once.
#[derive(Default)]
struct Held {
    open: usize,
    most: usize,
    /// A request waited [`GIVES_UP`] for others: from then on none waits.
    gave_up: bool,
}

/// How long the server holds a request for others to join it. Only a loader that never
/// has [`TOGETHER`] requests out waits this long.
const GIVES_UP: Duration = Duration::from_secs(10);

/// The requests that must be out at once. Eight faces of one delay each had to be in
/// within four delays, which takes more than two at a time.
const TOGETHER: usize = 3;

/// Hold every request until [`TOGETHER`] were open at once, one thread per connection.
fn holding_font_server() -> (u16, Arc<(Mutex<Held>, Condvar)>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = Arc::new((Mutex::new(Held::default()), Condvar::new()));
    let shared = held.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let held = shared.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                {
                    let (state, joined) = &*held;
                    let mut now = state.lock().unwrap();
                    now.open += 1;
                    now.most = now.most.max(now.open);
                    joined.notify_all();
                    let (mut now, wait) = joined
                        .wait_timeout_while(now, GIVES_UP, |s| s.most < TOGETHER && !s.gave_up)
                        .unwrap();
                    now.gave_up |= wait.timed_out();
                    now.open -= 1;
                    joined.notify_all();
                }
                let body = b"not-a-real-font";
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: font/ttf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
            });
        }
    });
    (port, held)
}

#[test]
fn remote_web_fonts_are_fetched_concurrently() {
    // YouTube declares 135 faces; fetched one at a time they took 23s of
    // a 31s load (real-site board LOADS budget: 30s). Counted at the server,
    // not timed: a loaded machine is slow with the fetches side by side too.
    const FACES: usize = 8;
    let (port, held) = holding_font_server();

    let (mut css, mut text) = (String::new(), String::new());
    for i in 0..FACES {
        css.push_str(&format!(
            "@font-face {{ font-family: f{i}; src: url(http://127.0.0.1:{port}/f{i}.ttf); }}\n"
        ));
        text.push_str(&format!("<p style='font-family: f{i}'>x</p>"));
    }
    let html = format!("<html><head><style>{css}</style></head><body>{text}</body></html>");

    // The server's hold ends first, so a loader that asks for one at a time is told by the count.
    let config = EngineConfig { subresource_budget_ms: 60_000, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 })
        .expect("view");
    engine.load_html(view, &html).expect("load");
    // load_html leaves the page at about:blank, and the private-address
    // vet lets a page with no http(s) origin reach public addresses only:
    // every face would be denied, not fetched. Serve the page from the
    // font host, so its fetches are same-origin loopback.
    engine.views.get_mut(&view).expect("view").url =
        Some(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let loaded = rt.block_on(engine.load_wanted_web_fonts(view));

    let most = held.0.lock().unwrap().most;
    assert!(
        most >= TOGETHER,
        "at most {most} of {FACES} faces were asked for at once: fetched sequentially"
    );
    assert_eq!(loaded, (FACES, FACES), "every face should be fetched");
}
