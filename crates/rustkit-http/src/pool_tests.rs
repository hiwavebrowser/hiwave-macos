//! Unit tests for HTTP/1.1 keep-alive pooling, stale-socket retry, DNS caching/singleflight,
//! and address-policy isolation.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use crate::pool::{H2Lookup, PolicyTag, PoolKey};
use crate::{AddressPolicy, Client, ConnectionPool, Resolve, ResolveFuture};

async fn read_one_http_request<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> Option<String> {
    let mut first = String::new();
    let n = reader.read_line(&mut first).await.ok()?;
    if n == 0 {
        return None;
    }
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await.ok()?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
    }
    Some(first)
}

#[tokio::test]
async fn http1_keep_alive_reuses_a_single_tcp_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);

    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stream);
                while let Some(req_line) = read_one_http_request(&mut reader).await {
                    let body = format!("ok:{req_line}");
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    if reader.get_mut().write_all(resp.as_bytes()).await.is_err() {
                        break;
                    }
                    let _ = reader.get_mut().flush().await;
                }
            });
        }
    });

    let client = Client::new().unwrap();
    for i in 0..5 {
        let r = client
            .get(&format!("http://127.0.0.1:{port}/item/{i}"))
            .await
            .expect("request");
        assert_eq!(r.status, http::StatusCode::OK);
        assert!(r.text().unwrap().contains(&format!("/item/{i}")));
    }

    assert_eq!(
        accepts.load(Ordering::SeqCst),
        1,
        "five sequential HTTP/1.1 keep-alive requests must reuse one TCP connection"
    );
    server.abort();
}

#[tokio::test]
async fn stale_idle_http1_connection_retries_transparently_for_get() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);

    let server = tokio::spawn(async move {
        // First connection serves one response with keep-alive, then silently closes the socket
        // after a short pause so the client holds a stale pooled connection.
        let (stream, _) = listener.accept().await.unwrap();
        accepts_srv.fetch_add(1, Ordering::SeqCst);
        let mut reader = BufReader::new(stream);
        let _ = read_one_http_request(&mut reader).await;
        let _ = reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: keep-alive\r\n\r\nfirst")
            .await;
        let _ = reader.get_mut().flush().await;
        drop(reader);

        // Second connection serves the retried GET cleanly.
        let (stream, _) = listener.accept().await.unwrap();
        accepts_srv.fetch_add(1, Ordering::SeqCst);
        let mut reader = BufReader::new(stream);
        let _ = read_one_http_request(&mut reader).await;
        let _ = reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nsecond")
            .await;
        let _ = reader.get_mut().flush().await;
    });

    let client = Client::new().unwrap();
    let first = client.get(&format!("http://127.0.0.1:{port}/1")).await.unwrap();
    assert_eq!(first.text().unwrap(), "first");

    // Let the server FIN reach the pooled socket.
    tokio::time::sleep(Duration::from_millis(30)).await;

    let second = client.get(&format!("http://127.0.0.1:{port}/2")).await.unwrap();
    assert_eq!(second.text().unwrap(), "second");
    assert_eq!(accepts.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn dns_cache_coalesces_concurrent_lookups_and_caches_answer() {
    struct SlowCountingResolver {
        calls: AtomicUsize,
        ip: IpAddr,
    }

    impl Resolve for SlowCountingResolver {
        fn resolve<'a>(&'a self, _host: &'a str, port: u16) -> ResolveFuture<'a> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let ip = self.ip;
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                Ok(vec![SocketAddr::new(ip, port)])
            })
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stream);
                while read_one_http_request(&mut reader).await.is_some() {
                    let _ = reader
                        .get_mut()
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok")
                        .await;
                    let _ = reader.get_mut().flush().await;
                }
            });
        }
    });

    let resolver = Arc::new(SlowCountingResolver {
        calls: AtomicUsize::new(0),
        ip: "127.0.0.1".parse().unwrap(),
    });
    let client = Client::new()
        .unwrap()
        .with_resolver(resolver.clone())
        .with_connection_pool(Arc::new(ConnectionPool::new()));

    // 8 concurrent requests to the same hostname must coalesce into 1 DNS lookup.
    let futs = (0..8).map(|i| {
        let c = client.clone();
        async move { c.get(&format!("http://coalesce.test:{port}/{i}")).await.unwrap().status }
    });
    let statuses = futures::future::join_all(futs).await;
    assert!(statuses.iter().all(|s| *s == http::StatusCode::OK));
    assert_eq!(
        resolver.calls.load(Ordering::SeqCst),
        1,
        "concurrent lookups to the same host must singleflight into 1 resolver call"
    );

    // Policy check still runs on cached DNS answers: PublicOnly must deny loopback even when cached!
    let restricted = client.clone().with_address_policy(AddressPolicy::PublicOnly);
    let denied = restricted.get(&format!("http://coalesce.test:{port}/denied")).await;
    assert!(
        matches!(denied, Err(crate::HttpError::AddressDenied(_))),
        "PublicOnly must deny cached loopback addresses: {denied:?}"
    );
    server.abort();
}

#[tokio::test]
async fn public_or_origin_and_loopback_port_policies_reuse_pooled_connections() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);

    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stream);
                while read_one_http_request(&mut reader).await.is_some() {
                    let _ = reader
                        .get_mut()
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok")
                        .await;
                    let _ = reader.get_mut().flush().await;
                }
            });
        }
    });

    let base = Client::new().unwrap();
    let ip: IpAddr = "127.0.0.1".parse().unwrap();

    // Simulate `ResourceLoader::fetch_limited` cloning the client and re-applying
    // `AddressPolicy::PublicOrOrigin` per subresource: all requests must share 1 TCP socket.
    for i in 0..4 {
        let c = base
            .clone()
            .with_address_policy(AddressPolicy::PublicOrOrigin { ip: Some(ip), port });
        let r = c.get(&format!("http://127.0.0.1:{port}/sub/{i}")).await.unwrap();
        assert_eq!(r.status, http::StatusCode::OK);
    }
    assert_eq!(accepts.load(Ordering::SeqCst), 1, "PublicOrOrigin must share pooled connections");

    // `LoopbackPort(port)` has its own PolicyTag so it dials once and then reuses across clones.
    for i in 0..4 {
        let c = base.clone().with_address_policy(AddressPolicy::LoopbackPort(port));
        let r = c.get(&format!("http://127.0.0.1:{port}/replay/{i}")).await.unwrap();
        assert_eq!(r.status, http::StatusCode::OK);
    }
    assert_eq!(accepts.load(Ordering::SeqCst), 2, "LoopbackPort must reuse its own pooled connections");

    // Wrong port is still denied cleanly.
    let wrong = base
        .clone()
        .with_address_policy(AddressPolicy::LoopbackPort(port.wrapping_add(1)));
    let denied = wrong.get(&format!("http://127.0.0.1:{port}/wrong")).await;
    assert!(matches!(denied, Err(crate::HttpError::AddressDenied(_))));

    server.abort();
}

#[tokio::test]
async fn a_handshake_that_ends_before_it_is_waited_for_still_wakes() {
    let pool = Arc::new(ConnectionPool::new());
    let key = PoolKey::new("https", "one.test", 443, PolicyTag::Any);
    let H2Lookup::Connect(guard) = pool.lookup_or_connect_h2(&key) else { panic!("the first connects") };
    let H2Lookup::Wait(ended) = pool.lookup_or_connect_h2(&key) else { panic!("the second waits") };
    drop(guard);
    tokio::time::timeout(Duration::from_secs(5), ended).await.expect("woken");
}
