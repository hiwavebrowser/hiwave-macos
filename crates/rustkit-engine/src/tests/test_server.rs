//! The listener of a test's own web server. Its accept loop ends with the test; with `std::net::TcpListener` the
//! thread waits for the next connection until the whole suite is done, one more for every server.

use std::cell::RefCell;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Use it as `std::net::TcpListener`: `bind`, `local_addr`, and `incoming` in a thread of the server's own.
/// `incoming` ends when the thread that called `bind` does: a test's own thread, or a helper's if that made the server.
pub(crate) struct TcpListener {
    /// Never closed: the port stays taken, so no later test gets it and finds this test's answers in a cache.
    socket: &'static std::net::TcpListener,
    stopped: Arc<AtomicBool>,
}

struct Stop {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
}

impl Drop for Stop {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        // The loop waits in `accept`: this wakes it.
        let _ = TcpStream::connect(self.address);
    }
}

thread_local! {
    static SERVERS: RefCell<Vec<Stop>> = const { RefCell::new(Vec::new()) };
}

impl TcpListener {
    pub(crate) fn bind(address: &str) -> std::io::Result<Self> {
        let socket: &'static _ = Box::leak(Box::new(std::net::TcpListener::bind(address)?));
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = Stop { address: socket.local_addr()?, stopped: stopped.clone() };
        SERVERS.with(|servers| servers.borrow_mut().push(stop));
        Ok(Self { socket, stopped })
    }

    pub(crate) fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    pub(crate) fn incoming(&self) -> impl Iterator<Item = std::io::Result<TcpStream>> + '_ {
        self.socket.incoming().take_while(|_| !self.stopped.load(Ordering::SeqCst))
    }
}

#[test]
fn a_servers_thread_ends_with_its_test_and_the_port_stays_taken() {
    use std::io::{Read, Write};
    let (alive, ended) = std::sync::mpsc::channel::<()>();
    // This thread stands for the test's.
    let address = std::thread::spawn(move || {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let _alive = alive;
            for mut stream in listener.incoming().flatten() {
                let _ = stream.write_all(b"served");
            }
        });
        for _ in 0..2 {
            let mut got = String::new();
            TcpStream::connect(address).unwrap().read_to_string(&mut got).unwrap();
            assert_eq!(got, "served");
        }
        address
    })
    .join()
    .unwrap();
    let end = ended.recv_timeout(std::time::Duration::from_secs(30));
    assert_eq!(end, Err(std::sync::mpsc::RecvTimeoutError::Disconnected), "the server's thread still runs");
    assert!(std::net::TcpListener::bind(address).is_err(), "the port is free again");
}
