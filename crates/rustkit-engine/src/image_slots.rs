//! The places a page's images load in: some for each host, and some for the page as a whole, so a host that does
//! not answer holds its own places and leaves the others theirs.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use url::Url;

/// Chrome's number of HTTP/1.1 connections to one host (148, measured).
pub(crate) const PER_HOST: usize = 6;

/// For a host that has answered over HTTP/2. With HTTP/2 connection pooling/multiplexing active,
/// many concurrent streams share a single TCP+TLS socket.
pub(crate) const PER_HTTP2_HOST: usize = 64;

/// All hosts of a page and its frames together. Chrome's limit is the browser's, about 256.
pub(crate) const PER_PAGE: usize = 128;

/// Hosts remembered before those with no load out are dropped.
const HOSTS_KEPT: usize = 256;

struct Host {
    free: Arc<Semaphore>,
    http2: AtomicBool,
}

pub(crate) struct ImageSlots {
    page: Arc<Semaphore>,
    hosts: Mutex<HashMap<url::Origin, Arc<Host>>>,
}

/// A place taken; free again when dropped.
pub(crate) struct ImageSlot {
    host: Arc<Host>,
    _of_host: OwnedSemaphorePermit,
    _of_page: OwnedSemaphorePermit,
}

impl Default for ImageSlots {
    fn default() -> Self {
        Self { page: Arc::new(Semaphore::new(PER_PAGE)), hosts: Mutex::default() }
    }
}

impl ImageSlots {
    fn host(&self, url: &Url) -> Arc<Host> {
        let mut hosts = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        if hosts.len() >= HOSTS_KEPT {
            hosts.retain(|_, host| Arc::strong_count(host) > 1);
        }
        let new = || Arc::new(Host { free: Arc::new(Semaphore::new(PER_HOST)), http2: AtomicBool::new(false) });
        hosts.entry(url.origin()).or_insert_with(new).clone()
    }

    /// Waits for a place for `url`, the host's before the page's: what waits for its host holds nothing of the page's.
    /// `None` for a URL that needs no connection.
    pub(crate) async fn take(&self, url: &Url) -> Option<ImageSlot> {
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host = self.host(url);
        let of_host = host.free.clone().acquire_owned().await.ok()?;
        let of_page = self.page.clone().acquire_owned().await.ok()?;
        Some(ImageSlot { host, _of_host: of_host, _of_page: of_page })
    }
}

impl ImageSlot {
    /// The host has answered over HTTP/2: it has more places from now on.
    pub(crate) fn answered_over_http2(&self) {
        if !self.host.http2.swap(true, Ordering::Relaxed) {
            self.host.free.add_permits(PER_HTTP2_HOST - PER_HOST);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;

    fn url(host: usize) -> Url {
        Url::parse(&format!("https://h{host}.test/a.png")).unwrap()
    }

    /// The places `count` images of `host` get at once.
    fn taken(slots: &ImageSlots, host: usize, count: usize) -> Vec<ImageSlot> {
        (0..count).filter_map(|_| slots.take(&url(host)).now_or_never().flatten()).collect()
    }

    #[test]
    fn a_host_has_its_own_places_and_more_over_http2() {
        let slots = ImageSlots::default();
        let probe = PER_HTTP2_HOST + 16;
        let first = taken(&slots, 1, probe);
        assert_eq!(first.len(), PER_HOST);
        assert_eq!(taken(&slots, 2, probe).len(), PER_HOST, "another host has its own");
        first[0].answered_over_http2();
        first[1].answered_over_http2();
        assert_eq!(taken(&slots, 1, probe).len(), PER_HTTP2_HOST - PER_HOST);
        drop(first);
        assert_eq!(taken(&slots, 1, probe).len(), PER_HTTP2_HOST, "each comes back");
    }

    #[test]
    fn a_page_has_a_total_and_no_place_is_lost_when_hosts_are_forgotten() {
        let slots = ImageSlots::default();
        let held: Vec<_> = (0..40).flat_map(|host| taken(&slots, host, 10)).collect();
        assert_eq!(held.len(), PER_PAGE);
        assert!(slots.take(&Url::parse("blob:https://a.test/1").unwrap()).now_or_never().is_some(), "needs no place");
        drop(held);
        for host in 0..3 * HOSTS_KEPT {
            assert_eq!(taken(&slots, host, 1).len(), 1);
        }
        assert!(slots.hosts.lock().unwrap().len() <= HOSTS_KEPT);
        let held: Vec<_> = (0..40).flat_map(|host| taken(&slots, host, 10)).collect();
        assert_eq!(held.len(), PER_PAGE);
    }
}
