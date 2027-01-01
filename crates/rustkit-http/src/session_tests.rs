//! Connections that have ended or gone dead, and which requests are sent again. What a server saw is
//! counted in each test: a request that may have been acted on is there once.

use tokio::net::TcpListener;

use super::network_tests::{client, page, server, text, tls, Seen, LIMIT};
use super::*;
use crate::pool::{PolicyTag, PoolKey};
use crate::session::{Check, Driven, Session};

/// A client that asks a connection whether it lives after 300 ms of silence, and gives it 700 ms.
fn asking() -> Client {
    let check = Check { after: Duration::from_millis(300), within: Duration::from_millis(700) };
    client().with_connection_pool(Arc::new(ConnectionPool::with_check(check))).with_timeout(Duration::from_secs(20))
}

async fn send(client: &Client, method: Method, url: &str) -> Result<Response, HttpError> {
    client.request(method, url, HeaderMap::new(), None).await
}

fn rest(ms: u64) -> tokio::time::Sleep {
    tokio::time::sleep(Duration::from_millis(ms))
}

/// Runs a test in a thread of its own: one that stands still is a failure with a name, and not a suite without an end.
fn in_time(test: impl FnOnce() + Send + 'static) {
    let (done, waited) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        test();
        let _ = done.send(());
    });
    if waited.recv_timeout(Duration::from_secs(60)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
        panic!("the test stands still: not done after 60 s");
    }
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

fn block_on(test: impl std::future::Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(test);
}

#[test]
fn a_request_the_server_refused_is_sent_once_more() {
    in_time(|| {
        for method in [Method::GET, Method::POST, Method::DELETE] {
            let (server, client) = (server(), client());
            let url = format!("{}/refused", server.base);
            assert_eq!(text(page().block_on(send(&client, method.clone(), &url))), "c2");
            assert_eq!(server.seen.times(&format!("{method} /refused")), 2);
        }
    });
}

#[test]
fn a_post_after_a_silence_goes_out_on_a_connection_that_lives() {
    in_time(|| {
        let (server, client) = (server(), asking());
        let now = format!("{}/now", server.base);
        page().block_on(async {
            assert_eq!(text(client.get(&now).await), "c1");
            rest(500).await;
            assert_eq!(text(send(&client, Method::POST, &now).await), "c1");
            assert_eq!(server.seen.times("POST /now"), 1);
        });
    });
}

#[test]
fn a_slow_answer_is_no_dead_connection() {
    in_time(|| {
        let (server, client) = (server(), asking());
        page().block_on(async {
            assert_eq!(text(client.get(&format!("{}/now", server.base)).await), "c1");
            rest(500).await;
            let (never, late) = (format!("{}/never", server.base), format!("{}/late", server.base));
            let waiting = tokio::time::timeout(Duration::from_secs(3), client.get(&never));
            assert!(waiting.await.is_err(), "it has no answer");
            assert_eq!(text(client.get(&late).await), "late");
            assert_eq!(text(client.get(&format!("{}/now", server.base)).await), "c1");
        });
    });
}

#[test]
fn a_connection_a_request_timed_out_on_takes_no_new_ones() {
    in_time(|| {
        let (server, client) = (server(), client());
        let now = format!("{}/now", server.base);
        page().block_on(async {
            assert_eq!(text(client.get(&now).await), "c1");
            server.die();
            assert!(matches!(client.get(&now).await, Err(HttpError::Timeout)));
            assert_eq!(text(client.get(&now).await), "c2");
        });
    });
}

#[test]
fn a_timeout_on_a_connection_that_lives_changes_nothing() {
    in_time(|| {
        let (server, client) = (server(), client());
        let now = format!("{}/now", server.base);
        page().block_on(async {
            assert_eq!(text(client.get(&now).await), "c1");
            let never = format!("{}/never", server.base);
            let others = async {
                for _ in 0..8 {
                    rest(LIMIT.as_millis() as u64 / 5).await;
                    assert_eq!(text(client.get(&now).await), "c1");
                }
            };
            let (timed_out, ()) = tokio::join!(client.get(&never), others);
            assert!(matches!(timed_out, Err(HttpError::Timeout)));
        });
    });
}

/// A sink that waits for this test before it takes a body.
struct Waits(std::sync::Mutex<std::sync::mpsc::Receiver<()>>, Seen);

impl BodySink for Waits {
    fn begin(&self, _: &Url, _: StatusCode, _: &HeaderMap) -> bool {
        self.1.note("waits".into());
        let _ = self.0.lock().unwrap().recv();
        true
    }
    fn write(&self, chunk: &[u8]) -> std::io::Result<()> {
        self.1.note(format!("{}", chunk.len()));
        Ok(())
    }
}

#[test]
fn downloads_that_wait_for_their_sinks_leave_room_for_others() {
    in_time(|| {
        let (server, client, page) = (server(), client(), page());
        let now = format!("{}/now", server.base);
        assert_eq!(text(page.block_on(client.get(&now))), "c1");
        let downloads: Vec<_> = (0..3)
            .map(|_| {
                let (go, wait) = std::sync::mpsc::channel();
                let seen = Seen::default();
                let sink = Arc::new(Waits(std::sync::Mutex::new(wait), seen.clone()));
                let (client, big) = (client.clone().with_body_sink(sink), format!("{}/big", server.base));
                let thread = std::thread::spawn(move || super::network_tests::page().block_on(client.get(&big)).map(|r| r.encoded_body_size));
                (go, seen, thread)
            })
            .collect();
        downloads.iter().for_each(|(_, seen, _)| seen.wait("waits"));
        // Time for the three streams to fill.
        std::thread::sleep(LIMIT / 2);
        for _ in 0..3 {
            assert_eq!(text(page.block_on(client.get(&now))), "c1");
        }
        for (go, _, thread) in downloads {
            go.send(()).unwrap();
            assert_eq!(thread.join().unwrap().unwrap(), super::network_tests::BIG as u64);
        }
    });
}

/// What a server does with the first request on each connection, by its number.
#[derive(Clone, Copy, PartialEq)]
enum First {
    /// Closes the connection.
    Close,
    /// Says GOAWAY, and that it has acted on no stream.
    GoAway,
    /// Reads on, and says nothing any more. Its first PING is answered so late, if at all.
    Silent(Pong),
    /// Says GOAWAY, and that it has acted on this one. Closes the connection.
    Taken,
    /// Waits for one more, and says that it has acted on the first of the two.
    TakenOneOfTwo,
}

#[derive(Clone, Copy, PartialEq)]
enum Pong {
    Nothing,
    /// Another frame in time, and the answer never.
    OtherBytes,
    /// Another frame in time, and the answer when the client no longer waits for it.
    Late,
    /// Another frame in time, and the answer after the third request. Later ones are answered at once.
    AfterTheThird,
}

fn frame(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = (payload.len() as u32).to_be_bytes()[1..].to_vec();
    frame.extend([kind, flags]);
    frame.extend(stream.to_be_bytes());
    frame.extend(payload);
    frame
}

/// An HTTP/2 server by hand: connection `n` answers `answered[n]` requests, then does `then` to the next one.
async fn by_hand(answered: &'static [usize], then: First) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("https://localhost:{}/", listener.local_addr().unwrap().port());
    (base, accept(listener, answered, then))
}

/// [`by_hand`], from now on.
fn accept(listener: TcpListener, answered: &'static [usize], then: First) -> Seen {
    let (seen, tls) = (Seen::default(), tls(b"h2"));
    let noted = seen.clone();
    tokio::spawn(async move {
        for connection in 0.. {
            let (socket, _) = listener.accept().await.unwrap();
            let (seen, tls) = (noted.clone(), tls.clone());
            tokio::spawn(async move {
                let Ok(mut socket) = tls.accept(socket).await else { return };
                let mut preface = [0u8; 24];
                socket.read_exact(&mut preface).await.unwrap();
                socket.write_all(&frame(4, 0, 0, &[])).await.unwrap();
                let (mut pings, mut taken, mut owed) = (0, None, None);
                let mut left = answered.get(connection).copied().unwrap_or(usize::MAX);
                let mut head = [0u8; 9];
                while socket.read_exact(&mut head).await.is_ok() {
                    let mut payload = vec![0; u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize];
                    socket.read_exact(&mut payload).await.unwrap();
                    let stream = u32::from_be_bytes([head[5], head[6], head[7], head[8]]);
                    match head[3] {
                        4 if head[4] & 1 == 0 => socket.write_all(&frame(4, 1, 0, &[])).await.unwrap(),
                        6 if head[4] & 1 == 0 => {
                            pings += 1;
                            let First::Silent(pong @ (Pong::OtherBytes | Pong::Late | Pong::AfterTheThird)) = then else {
                                continue;
                            };
                            if pings > 1 {
                                if pong == Pong::AfterTheThird {
                                    seen.note("another PING".into());
                                    socket.write_all(&frame(6, 1, 0, &payload)).await.unwrap();
                                }
                                continue;
                            }
                            rest(300).await;
                            socket.write_all(&frame(4, 0, 0, &[])).await.unwrap();
                            if pong == Pong::Late {
                                rest(600).await;
                                socket.write_all(&frame(6, 1, 0, &payload)).await.unwrap();
                            }
                            owed = Some(payload);
                        }
                        1 => {
                            seen.note(format!("request on {connection}"));
                            if left == 0 {
                                let last = match then {
                                    First::Silent(_) => continue,
                                    First::TakenOneOfTwo if taken.is_none() => {
                                        taken = Some(stream);
                                        continue;
                                    }
                                    First::Close => None,
                                    First::GoAway => Some(0),
                                    First::Taken => Some(stream),
                                    First::TakenOneOfTwo => taken,
                                };
                                if let Some(last) = last {
                                    let payload = [last.to_be_bytes(), [0; 4]].concat();
                                    socket.write_all(&frame(7, 0, 0, &payload)).await.unwrap();
                                }
                                return socket.shutdown().await.unwrap();
                            }
                            left = left.saturating_sub(1);
                            // `:status: 200` is entry 8 of HPACK's table.
                            socket.write_all(&frame(1, 5, stream, &[0x88])).await.unwrap();
                            if then == First::Silent(Pong::AfterTheThird) && seen.times("request on 0") == 3 {
                                let payload = owed.take().expect("a PING came");
                                socket.write_all(&frame(6, 1, 0, &payload)).await.unwrap();
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    seen
}

#[test]
fn a_request_the_server_says_it_did_not_act_on_is_sent_once_more() {
    in_time(|| block_on(async {
        for method in [Method::GET, Method::POST, Method::PUT] {
            let (base, seen) = by_hand(&[1], First::GoAway).await;
            let client = client();
            client.get(&base).await.unwrap();
            assert!(send(&client, method, &base).await.is_ok());
            assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (2, 1));
        }
    }));
}

#[test]
fn a_dead_connection_is_found_out_and_replaced() {
    in_time(|| block_on(async {
        let (base, seen) = by_hand(&[1], First::Silent(Pong::Nothing)).await;
        let client = asking();
        client.get(&base).await.unwrap();
        rest(500).await;
        // The GET goes out with the PING and once more after it. A POST waits for the answer, and goes out once.
        let (post, other, get) = tokio::join!(send(&client, Method::POST, &base), send(&client, Method::POST, &base), client.get(&base));
        assert!(post.is_ok() && other.is_ok() && get.is_ok());
        assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (2, 3));
    }));
}

#[test]
fn a_late_answer_to_a_ping_or_none_does_not_end_the_asking() {
    in_time(|| block_on(async {
        for pong in [Pong::OtherBytes, Pong::Late] {
            let (base, seen) = by_hand(&[2], First::Silent(pong)).await;
            let client = asking();
            client.get(&base).await.unwrap();
            rest(500).await;
            // It goes out with the PING; other bytes come, and no answer to the PING in time.
            client.get(&base).await.unwrap();
            rest(1500).await;
            assert!(send(&client, Method::POST, &base).await.is_ok());
            assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (2, 1));
        }
    }));
}

#[test]
fn a_post_goes_out_at_the_first_sign_of_life() {
    in_time(|| block_on(async {
        let (base, seen) = by_hand(&[], First::Silent(Pong::OtherBytes)).await;
        let check = Check { after: Duration::from_millis(300), within: Duration::from_secs(20) };
        let client = client().with_connection_pool(Arc::new(ConnectionPool::with_check(check))).with_timeout(Duration::from_secs(30));
        client.get(&base).await.unwrap();
        rest(500).await;
        // Other bytes come after 300 ms, and the answer to the PING never.
        let began = std::time::Instant::now();
        assert!(send(&client, Method::POST, &base).await.is_ok());
        assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
        assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (2, 0));
    }));
}

#[test]
fn a_connection_can_be_asked_again_after_an_answer_that_came_late() {
    in_time(|| block_on(async {
        let (base, seen) = by_hand(&[], First::Silent(Pong::AfterTheThird)).await;
        let client = asking();
        client.get(&base).await.unwrap();
        rest(500).await;
        client.get(&base).await.unwrap();
        rest(1500).await;
        // Asked for the second time, and the first PING is without its answer still.
        client.get(&base).await.unwrap();
        rest(500).await;
        assert!(send(&client, Method::POST, &base).await.is_ok());
        assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (4, 0));
        assert_eq!(seen.times("another PING"), 1);
    }));
}

/// A connection of HTTP/2 without TLS, with small buffers, to a server that gives room for any body and
/// reads 16 KiB of it each `pause` ms. It says nothing after its first frames.
async fn slow(pause: u64, check: Check) -> (Session, h2::client::Connection<exchange::Connection, Bytes>) {
    let small = || {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_send_buffer_size(128 * 1024).unwrap();
        socket.set_recv_buffer_size(128 * 1024).unwrap();
        socket
    };
    let socket = small();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(1).unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let room = (1u32 << 30).to_be_bytes();
        socket.write_all(&frame(4, 0, 0, &[&[0, 4][..], &room[..]].concat())).await.unwrap();
        socket.write_all(&frame(8, 0, 0, &room)).await.unwrap();
        let mut some = vec![0; 16 * 1024];
        while socket.read_exact(&mut some).await.is_ok() {
            rest(pause).await;
        }
    });
    let stream = exchange::Connection::new(small().connect(address).await.unwrap());
    let pulse = stream.pulse();
    let (sender, connection) = h2_client_builder().handshake(stream).await.unwrap();
    (Session::new(sender, pulse, check), connection)
}

/// The session in a pool, and what its driver holds, as where a connection is made: a driver that ends tells who waits.
fn driven(session: &Session, check: Check) -> (Arc<ConnectionPool>, Driven) {
    let pool = Arc::new(ConnectionPool::with_check(check));
    let key = PoolKey::new("https", "localhost", 443, PolicyTag::Any);
    pool.put_h2(key.clone(), session.clone());
    (Arc::clone(&pool), Driven { pool, key, line: Arc::clone(&session.line) })
}

#[test]
fn a_server_that_reads_an_upload_slowly_is_alive() {
    in_time(|| block_on(async {
        // The PING is behind more than the server reads within the time for an answer: 4 MiB take it 25 s. On Linux the
        // full socket takes bytes again every 1.4 s.
        let check = Check { after: Duration::ZERO, within: Duration::from_secs(4) };
        let (session, connection) = slow(100, check).await;
        let driven = driven(&session, check).1;
        let driver = tokio::spawn(async move { crate::session::drive(connection, &driven.line).await });
        let mut sender = session.sender.clone().ready().await.unwrap();
        let request = http::Request::post("https://localhost/").body(()).unwrap();
        let (_answer, mut body) = sender.send_request(request, false).unwrap();
        body.send_data(Bytes::from(vec![b'x'; 4 << 20]), true).unwrap();
        rest(500).await;
        for _ in 0..2 {
            assert!(session.line.about_to_send(&Method::POST).await.is_ok());
        }
        assert!(!driver.is_finished());
        driver.abort();
    }));
}

#[test]
fn a_driver_that_panics_leaves_nobody_waiting() {
    in_time(|| block_on(async {
        let check = Check { after: Duration::ZERO, within: Duration::from_secs(5) };
        let (session, _connection) = slow(0, check).await;
        let (pool, driven) = driven(&session, check);
        let driver = async move {
            let _driven = driven;
            rest(100).await;
            panic!("on purpose");
        };
        let (driver, waited) = tokio::join!(tokio::spawn(driver), session.line.about_to_send(&Method::POST));
        assert!(driver.is_err() && waited.is_err());
        assert!(pool.h2_sessions().is_empty());
    }));
}

#[test]
fn a_request_the_server_acted_on_is_not_repeated() {
    in_time(|| block_on(async {
        let (base, seen) = by_hand(&[1], First::Taken).await;
        let client = client();
        client.get(&base).await.unwrap();
        assert!(send(&client, Method::POST, &base).await.is_err());
        assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (2, 0));
    }));
}

#[test]
fn of_two_requests_the_one_the_server_did_not_act_on_is_repeated() {
    in_time(|| block_on(async {
        let (base, seen) = by_hand(&[1], First::TakenOneOfTwo).await;
        let client = client();
        client.get(&base).await.unwrap();
        let (one, other) = tokio::join!(send(&client, Method::POST, &base), send(&client, Method::POST, &base));
        assert!(one.is_ok() != other.is_ok(), "one of them");
        assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (3, 1));
    }));
}

#[test]
fn it_is_sent_once_more_and_not_twice() {
    in_time(|| block_on(async {
        let (base, seen) = by_hand(&[1, 0, 0], First::GoAway).await;
        let client = client();
        client.get(&base).await.unwrap();
        assert!(client.get(&base).await.is_err());
        assert_eq!((seen.times("request on 1"), seen.times("request on 2")), (1, 0));
    }));
}

#[test]
fn a_connection_that_ends_without_an_answer_repeats_what_changes_nothing() {
    in_time(|| block_on(async {
        for (method, again) in [(Method::GET, 1), (Method::HEAD, 1), (Method::POST, 0), (Method::PUT, 0), (Method::DELETE, 0)] {
            let (base, seen) = by_hand(&[1], First::Close).await;
            let client = client();
            client.get(&base).await.unwrap();
            assert_eq!(send(&client, method.clone(), &base).await.is_ok(), again == 1, "{method}");
            assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (2, again), "{method}");
        }
    }));
}

#[test]
fn one_that_waits_for_a_handshake_makes_its_own_when_the_first_gives_up() {
    in_time(|| block_on(async {
        // Connections are taken by the system, and nobody speaks to them yet.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("https://localhost:{}/", listener.local_addr().unwrap().port());
        let client = client().with_timeout(Duration::from_secs(20));
        let ask = || {
            let (client, base) = (client.clone(), base.clone());
            tokio::spawn(async move { client.get(&base).await })
        };
        let first = ask();
        rest(200).await;
        let second = ask();
        rest(200).await;
        first.abort();
        rest(200).await;
        let seen = accept(listener, &[], First::Close);
        let answer = tokio::time::timeout(Duration::from_secs(10), second).await.expect("it does not wait for the first");
        assert!(answer.unwrap().is_ok());
        assert_eq!(seen.times("request on 1"), 1);
    }));
}

/// The time of day goes ahead by this on every connection of `client`, as after a sleep, or back.
fn time_of_day(client: &Client, ahead: bool, by: Duration) {
    let h2 = client.pool.h2_sessions();
    assert!(!h2.is_empty());
    h2.iter().for_each(|session| session.line.pulse.time_of_day(ahead, by));
}

fn sleep(client: &Client, time: Duration) {
    time_of_day(client, true, time);
}

#[test]
fn a_clock_that_was_set_back_makes_no_connection_look_fresh() {
    in_time(|| {
        let (server, client) = (server(), asking());
        let now = format!("{}/now", server.base);
        page().block_on(async {
            assert_eq!(text(client.get(&now).await), "c1");
            server.die();
            rest(100).await;
            time_of_day(&client, false, Duration::from_secs(3600));
            rest(500).await;
            let answer = tokio::time::timeout(Duration::from_secs(5), client.get(&now));
            assert_eq!(text(answer.await.expect("it is asked whether it lives")), "c2");
        });
    });
}

#[test]
fn a_clock_that_was_set_ahead_costs_one_connection() {
    in_time(|| {
        let (server, client) = (server(), client());
        let now = format!("{}/now", server.base);
        page().block_on(async {
            assert_eq!(text(client.get(&now).await), "c1");
            rest(100).await;
            time_of_day(&client, true, Duration::from_secs(3600));
            for answer in futures::future::join_all((0..12).map(|_| client.get(&now))).await {
                assert_eq!(text(answer), "c2");
            }
        });
    });
}

#[test]
fn after_a_sleep_a_new_request_gets_a_new_connection() {
    in_time(|| {
        // A short sleep: the connection is asked first. A long one: it is not used again.
        for (asleep, within) in [(30, 3000), (3600, 600)] {
            let (server, client) = (server(), asking());
            let now = format!("{}/now", server.base);
            page().block_on(async {
                assert_eq!(text(client.get(&now).await), "c1");
                server.die();
                rest(100).await;
                sleep(&client, Duration::from_secs(asleep));
                let answer = tokio::time::timeout(Duration::from_millis(within), client.get(&now));
                assert_eq!(text(answer.await.expect("within the limit")), "c2", "asleep for {asleep} s");
            });
        }
    });
}

#[test]
fn asking_for_a_connection_is_no_sign_that_it_lives() {
    in_time(|| {
        let (server, client) = (server(), client());
        let now = format!("{}/now", server.base);
        page().block_on(async {
            assert_eq!(text(client.get(&now).await), "c1");
            server.die();
            rest(100).await;
            sleep(&client, Duration::from_secs(119));
            // Each of these looks the connection up.
            for _ in 0..3 {
                let _ = tokio::time::timeout(Duration::from_millis(50), client.get(&now)).await;
            }
            sleep(&client, Duration::from_secs(2));
            assert_eq!(text(client.get(&now).await), "c2");
        });
    });
}

/// An HTTP/1.1 server whose first connection answers once. Then it closes: at once, or when the next
/// request is there.
async fn closes(at_once: bool) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let seen = Seen::default();
    let noted = seen.clone();
    tokio::spawn(async move {
        for connection in 0.. {
            let (socket, _) = listener.accept().await.unwrap();
            let seen = noted.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(socket);
                let mut left = if connection == 0 { 1 } else { usize::MAX };
                let mut line = String::new();
                while reader.read_line(&mut line).await.is_ok_and(|n| n > 0) {
                    if line == "\r\n" {
                        seen.note(format!("request on {connection}"));
                        if left == 0 {
                            return;
                        }
                        left -= 1;
                        reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.unwrap();
                        if left == 0 && at_once {
                            return;
                        }
                    }
                    line.clear();
                }
            });
        }
    });
    (base, seen)
}

#[test]
fn an_idle_connection_that_was_closed_is_not_written_to() {
    in_time(|| block_on(async {
        for method in [Method::GET, Method::POST] {
            let (base, seen) = closes(true).await;
            let client = client();
            client.get(&base).await.unwrap();
            rest(300).await;
            assert!(send(&client, method, &base).await.is_ok());
            assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (1, 1));
        }
    }));
}

#[test]
fn what_was_written_to_an_idle_connection_is_repeated_if_it_changes_nothing() {
    in_time(|| block_on(async {
        for (method, again) in [(Method::GET, 1), (Method::POST, 0), (Method::PUT, 0), (Method::DELETE, 0)] {
            let (base, seen) = closes(false).await;
            let client = client();
            client.get(&base).await.unwrap();
            assert_eq!(send(&client, method.clone(), &base).await.is_ok(), again == 1, "{method}");
            assert_eq!((seen.times("request on 0"), seen.times("request on 1")), (2, again), "{method}");
        }
    }));
}
