//! A response's head is bytes, not text (RFC 9110 §5.5): a value may have any byte but the control ones, and one that
//! is not UTF-8 takes nothing from the response, as in Chrome 148.

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A server that answers every connection with `reply`, and its URL.
async fn serve(reply: &'static [u8]) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.read(&mut [0u8; 4096]).await;
            let _ = stream.write_all(reply).await;
        }
    });
    url
}

#[tokio::test]
async fn a_header_may_have_bytes_that_are_not_utf_8() {
    let url = serve(
        b"HTTP/1.1 200 D\xe9j\xe0 vu\r\nX-One: caf\xe9 \r\nX-Two:\t\xc3\xa9\xff\r\nX-\xe9: no name\r\nX-Three: a\x01b\r\nX-Last: z\r\nContent-Length: 2\r\n\r\nok",
    )
    .await;
    let client = Client::new().unwrap();
    let whole = client.get(&url).await.expect("a response");
    assert_eq!((whole.status.as_u16(), &whole.body[..]), (200, &b"ok"[..]));
    let streamed = client.get_streaming(&url).await.expect("a streamed response");
    assert_eq!((streamed.status.as_u16(), streamed.content_length), (200, Some(2)));
    for headers in [&whole.headers, &streamed.headers] {
        let value = |name: &str| headers.get(name).map(HeaderValue::as_bytes);
        assert_eq!(value("x-one"), Some(&b"caf\xe9"[..]), "without the space");
        assert_eq!(value("x-two"), Some(&b"\xc3\xa9\xff"[..]));
        assert_eq!(value("x-three"), None, "a control character");
        assert_eq!(value("x-last"), Some(&b"z"[..]), "what follows is read");
        assert_eq!(headers.len(), 4, "{headers:?}");
    }
}

#[tokio::test]
async fn a_chunked_body_may_have_them_in_its_trailers() {
    let url = serve(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2;x=\xe9\r\nok\r\n0\r\nX-End: \xe9\r\n\r\n").await;
    assert_eq!(&Client::new().unwrap().get(&url).await.expect("a response").body[..], b"ok");
}
