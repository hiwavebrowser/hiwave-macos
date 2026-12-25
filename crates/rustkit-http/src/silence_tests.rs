//! The client's timeout counts from the last byte that moved, in either direction.

use super::*;
use tokio::net::TcpStream;

const LIMIT: Duration = Duration::from_millis(600);

/// A server for one connection: `act` gets the socket once the first bytes of the request are in.
async fn serve<F, Fut>(act: F) -> String
where
    F: FnOnce(TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        socket.readable().await.unwrap();
        act(socket).await;
    });
    base
}

fn client() -> Client {
    Client::builder().timeout(LIMIT).build().unwrap()
}

#[tokio::test]
async fn a_body_that_keeps_arriving_may_take_longer_than_the_timeout() {
    let base = serve(|mut socket| async move {
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n").await.unwrap();
        for _ in 0..12 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            socket.write_all(b"x").await.unwrap();
        }
    })
    .await;
    let answer = client().get(&base).await.expect("all of it arrives");
    assert_eq!(&answer.body[..], b"xxxxxxxxxxxx");
}

#[tokio::test]
async fn an_upload_that_keeps_moving_may_take_longer_than_the_timeout() {
    const SIZE: usize = 24 << 20;
    let base = serve(|mut socket| async move {
        let mut buffer = vec![0u8; 1 << 20];
        let mut read = 0;
        while read < SIZE {
            let n = socket.read(&mut buffer).await.unwrap();
            read += n;
            // About 24 MiB in at least 1.2 s.
            tokio::time::sleep(Duration::from_micros(50 * n as u64 / 1024)).await;
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.unwrap();
    })
    .await;
    let answer = client().post(&base, Bytes::from(vec![b'x'; SIZE])).await.expect("answered");
    assert_eq!(&answer.body[..], b"ok");
}

#[tokio::test]
async fn silence_ends_the_request_before_and_within_the_answer() {
    for sent in [&b""[..], b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nxx"] {
        let base = serve(move |mut socket| async move {
            socket.write_all(sent).await.unwrap();
            tokio::time::sleep(Duration::from_secs(20)).await;
        })
        .await;
        let began = std::time::Instant::now();
        let answer = client().get(&base).await;
        assert!(matches!(answer, Err(HttpError::Timeout)), "{answer:?}");
        assert!(began.elapsed() >= LIMIT && began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    }
}
