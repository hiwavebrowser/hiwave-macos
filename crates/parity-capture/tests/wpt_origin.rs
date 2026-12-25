use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::mpsc;

#[test]
fn wpt_refuses_foreign_origin_before_replay() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (sent, requests) = mpsc::channel();
    let url = format!("http://{}/page", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let path = request.split_whitespace().nth(1).unwrap_or("").to_owned();
            sent.send(path.clone()).unwrap();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() { break; }
            }
            let body = if path == "/page" {
                "<script src='/local.js'></script><script src='http://example.invalid/foreign.js'></script><script>function add_completion_callback(){};globalThis.__hiwaveWptResult='ok'</script>"
            } else { "" };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }
    });
    let result = Command::new(env!("CARGO_BIN_EXE_parity-capture"))
        .args(["--wpt", "--url", &url]).output().unwrap();
    assert!(result.status.success(), "{:?}", result);
    let paths: Vec<_> = requests.try_iter().collect();
    assert!(paths.iter().any(|p| p == "/page"));
    assert!(paths.iter().any(|p| p == "/local.js"));
    assert!(!paths.iter().any(|p| p == "/foreign.js"));
}

/// With a replay proxy the page may be on any host: all of it is asked of the proxy, by its own URL.
#[test]
fn wpt_asks_the_proxy_for_every_host() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (sent, requests) = mpsc::channel();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(&stream);
            let mut original = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() { break; }
                if let Some(url) = line.to_ascii_lowercase().strip_prefix("x-original-url: ") { original = url.trim().to_owned(); }
            }
            let body = if original.ends_with("/page") {
                "<script src='https://www1.wpt.invalid:8444/other.js'></script><script>function add_completion_callback(){};globalThis.__hiwaveWptResult='ok'</script>"
            } else { "" };
            sent.send(original).unwrap();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }
    });
    let run = |proxy: &str| {
        Command::new(env!("CARGO_BIN_EXE_parity-capture"))
            .args(["--wpt", "--url", "https://wpt.invalid:8443/page", "--replay-proxy", proxy]).output().unwrap()
    };
    let result = run(&proxy);
    assert!(result.status.success(), "{:?}", result);
    let asked: Vec<_> = requests.try_iter().collect();
    assert!(asked.iter().any(|url| url == "https://wpt.invalid:8443/page"), "{asked:?}");
    assert!(asked.iter().any(|url| url == "https://www1.wpt.invalid:8444/other.js"), "{asked:?}");
    assert!(!run("http://proxy.invalid:1").status.success(), "a proxy off this machine");
}

/// WPT's socket server has a port of its own: the page reaches it, and hears the answer after its load.
#[test]
fn a_wpt_page_reaches_its_socket_server_on_another_port() {
    let answer = |listener: TcpListener, body: String| {
        let (sent, requests) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() { break; }
                }
                let _ = sent.send(request);
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        requests
    };
    let (pages, sockets) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
    let url = format!("http://{}/page", pages.local_addr().unwrap());
    let socket = format!("ws://{}/s", sockets.local_addr().unwrap());
    answer(pages, format!("<script>function add_completion_callback(){{}};new WebSocket('{socket}').onerror=e=>{{globalThis.__hiwaveWptResult=e.type}}</script>"));
    // No handshake's answer: the page hears `error`, whether or not anybody was asked.
    let asked = answer(sockets, String::new());
    let result = Command::new(env!("CARGO_BIN_EXE_parity-capture")).args(["--wpt", "--url", &url]).output().unwrap();
    assert!(String::from_utf8_lossy(&result.stdout).contains("WPT_ENCODED error"), "{result:?}");
    assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["GET /s HTTP/1.1\r\n"]);
}
