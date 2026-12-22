//! `Client::with_streamed_body`: the head comes back before the body has ended, and each part of the
//! body is readable before the server sends the next one. The servers here send a part only when the
//! test asks for it, so a reader that waits for more than it was sent hangs (and the guard fails it).

use super::*;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

const GUARD: Duration = Duration::from_secs(10);

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

struct Server {
    port: u16,
    send: mpsc::UnboundedSender<Vec<u8>>,
    request: mpsc::UnboundedReceiver<String>,
    closed: tokio::sync::oneshot::Receiver<()>,
}

/// One HTTP/1.1 connection: `head`, then each part as it is handed over; closed when `send` drops.
async fn serve(head: &str) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (send, mut parts) = mpsc::unbounded_channel::<Vec<u8>>();
    let (seen, request) = mpsc::unbounded_channel();
    let (gone, closed) = tokio::sync::oneshot::channel();
    let head = head.to_string();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await.unwrap();
        let _ = seen.send(String::from_utf8_lossy(&buf[..n]).into_owned());
        sock.write_all(head.as_bytes()).await.unwrap();
        loop {
            tokio::select! {
                part = parts.recv() => match part {
                    Some(part) => sock.write_all(&part).await.unwrap(),
                    None => return,
                },
                read = sock.read(&mut buf) => if !matches!(read, Ok(n) if n > 0) {
                    let _ = gone.send(());
                    return;
                },
            }
        }
    });
    Server { port, send, request, closed }
}

async fn open(server: &Server) -> Response {
    let client = Client::new().unwrap().with_streamed_body(GUARD);
    timeout(GUARD, client.get(&format!("http://127.0.0.1:{}/", server.port))).await.expect("the head").unwrap()
}

async fn next(stream: &mut BodyStream) -> Option<String> {
    let chunk = timeout(GUARD, stream.chunk()).await.expect("a part that was sent is readable").unwrap();
    chunk.map(|b| String::from_utf8(b.to_vec()).unwrap())
}

/// Reads until `want` has arrived (a part can arrive split).
async fn read_exactly(stream: &mut BodyStream, want: &str) {
    let mut got = String::new();
    while got.len() < want.len() {
        got.push_str(&next(stream).await.expect("more body"));
    }
    assert_eq!(got, want);
}

#[tokio::test]
async fn each_part_is_readable_before_the_next_is_sent() {
    for (framing, wrap) in [
        ("Transfer-Encoding: chunked\r\n", true),
        ("Content-Length: 22\r\n", false),
        ("Connection: close\r\n", false),
    ] {
        let server = serve(&format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{framing}\r\n")).await;
        let mut response = open(&server).await;
        assert_eq!(response.status, 200);
        assert!(response.body.is_empty());
        let mut stream = response.stream.take().expect("a stream");
        for part in ["data: one\n\n", "data: two\n\n"] {
            let bytes = if wrap { format!("{:x};ext=1\r\n{part}\r\n", part.len()) } else { part.to_string() };
            server.send.send(bytes.into_bytes()).unwrap();
            read_exactly(&mut stream, part).await;
        }
        if wrap {
            server.send.send(b"0\r\n\r\n".to_vec()).unwrap();
        }
        let Server { send, .. } = server;
        drop(send);
        assert_eq!(next(&mut stream).await, None, "{framing}");
        assert_eq!(next(&mut stream).await, None, "an ended stream stays ended");
    }
}

/// The bytes are node 25's zlib output, flushed after each part.
#[tokio::test]
async fn an_encoded_part_is_decoded_before_the_next_is_sent() {
    for (encoding, parts) in [
        ("gzip", ["1f8b08000000000000134a492c49b452c8cf4be5e202000000ffff", "4a01334bcaf3b9b800000000ffff", "0300a20d4a3f16000000"]),
        ("deflate", ["789c4a492c49b452c8cf4be5e202000000ffff", "4a01334bcaf3b9b800000000ffff", "0300520f06ad"]),
        ("deflate", ["4a492c49b452c8cf4be5e202000000ffff", "4a01334bcaf3b9b800000000ffff", "0300"]),
        ("br", ["0b0580646174613a206f6e650a0a", "5000805f5ae18dee4e11a24a04600b", "03"]),
    ] {
        let server = serve(&format!("HTTP/1.1 200 OK\r\nContent-Encoding: {encoding}\r\nConnection: close\r\n\r\n")).await;
        let mut response = open(&server).await;
        assert!(response.header("content-encoding").is_none(), "the bytes are decoded");
        let mut stream = response.stream.take().unwrap();
        for (part, want) in parts.iter().zip(["data: one\n\n", "data: two\n\n"]) {
            // The first bytes on their own: a decoder must not need a whole header in one read.
            let bytes = hex(part);
            server.send.send(bytes[..1].to_vec()).unwrap();
            server.send.send(bytes[1..].to_vec()).unwrap();
            read_exactly(&mut stream, want).await;
        }
        server.send.send(hex(parts[2])).unwrap();
        server.send.send(b"trailing".to_vec()).unwrap();
        let Server { send, .. } = server;
        drop(send);
        assert_eq!(next(&mut stream).await, None, "{encoding}: what follows the encoded data is ignored");
    }
}

#[tokio::test]
async fn a_zstd_body_is_not_asked_for_and_is_decoded_at_its_end() {
    let mut server = serve("HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nConnection: close\r\n\r\n").await;
    let mut stream = open(&server).await.stream.take().unwrap();
    let request = server.request.recv().await.unwrap();
    assert!(request.contains("Accept-Encoding: gzip, deflate, br\r\n"), "{request}");
    server.send.send(hex("28b52ffd2016b10000646174613a206f6e650a0a646174613a2074776f0a0a")).unwrap();
    let Server { send, .. } = server;
    drop(send);
    read_exactly(&mut stream, "data: one\n\ndata: two\n\n").await;
    assert_eq!(next(&mut stream).await, None);
}

#[tokio::test]
async fn a_body_cut_off_is_an_error() {
    for head in ["Content-Length: 50", "Transfer-Encoding: chunked"] {
        let server = serve(&format!("HTTP/1.1 200 OK\r\n{head}\r\n\r\n")).await;
        let mut stream = open(&server).await.stream.take().unwrap();
        server.send.send(b"5\r\nhello\r\n".to_vec()).unwrap();
        let Server { send, .. } = server;
        drop(send);
        let end = loop {
            match timeout(GUARD, stream.chunk()).await.unwrap() {
                Ok(Some(_)) => continue,
                end => break end,
            }
        };
        assert!(end.is_err(), "{head}: {end:?}");
        assert!(matches!(stream.chunk().await, Ok(None)), "and nothing after it");
    }
}

#[tokio::test]
async fn a_dropped_stream_closes_its_connection() {
    let server = serve("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").await;
    let stream = open(&server).await.stream.take().unwrap();
    drop(stream);
    timeout(GUARD, server.closed).await.expect("the server sees the close").unwrap();
}

#[tokio::test]
async fn a_response_without_a_body_ends_at_once() {
    let server = serve("HTTP/1.1 204 No Content\r\n\r\n").await;
    let mut stream = open(&server).await.stream.take().unwrap();
    assert_eq!(next(&mut stream).await, None);
}

/// The time limit is the head's: a body outlives it.
#[tokio::test]
async fn the_head_timeout_does_not_end_the_body() {
    let server = serve("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").await;
    let client = Client::new().unwrap().with_streamed_body(Duration::from_millis(300));
    let mut response = client.get(&format!("http://127.0.0.1:{}/", server.port)).await.unwrap();
    let mut stream = response.stream.take().unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    server.send.send(b"late".to_vec()).unwrap();
    read_exactly(&mut stream, "late").await;
}

#[tokio::test]
async fn an_h2_part_is_readable_before_the_next_is_sent_and_a_drop_resets_the_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (send, mut parts) = mpsc::unbounded_channel::<&'static str>();
    let (gone, reset) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let mut conn = h2::server::handshake(sock).await.unwrap();
        let (_req, mut respond) = conn.accept().await.unwrap().unwrap();
        tokio::spawn(async move { while conn.accept().await.is_some() {} });
        let mut body = respond.send_response(http::Response::new(()), false).unwrap();
        while let Some(part) = parts.recv().await {
            body.send_data(Bytes::from(part), false).unwrap();
        }
        let _ = gone.send(std::future::poll_fn(|cx| body.poll_reset(cx)).await.is_ok());
    });
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let url = Url::parse("https://example.com/").unwrap();
    let client = Client::new().unwrap().with_streamed_body(GUARD);
    let headers = HeaderMap::new();
    let response = timeout(GUARD, client.send_request_h2(tcp, &Method::GET, &url, &headers, &None)).await;
    let mut stream = response.expect("the head").unwrap().stream.take().unwrap();
    for part in ["data: one\n\n", "data: two\n\n"] {
        send.send(part).unwrap();
        read_exactly(&mut stream, part).await;
    }
    drop(send);
    drop(stream);
    assert!(timeout(GUARD, reset).await.expect("the server hears of it").unwrap());
}
