//! The cookie jar (RFC 6265 §5): what `Set-Cookie` and `document.cookie`
//! store, and the `Cookie` header each request carries.
//!
//! In memory, shared by every client cloned from the one that made it. Its
//! owner may keep the persistent cookies across runs (PROFILE-PERSISTENCE:
//! [`CookieJar::restore`], [`CookieJar::set_observer`]); session cookies
//! are gone with the process. A `Domain` attribute naming a public suffix
//! (`co.uk`, `github.io`) is refused, so one site cannot set cookies for its
//! siblings. A `__Host-`, `__Secure-` or `__Http-` name is kept only as those promise
//! ([`keeps_prefix`]). `SameSite` is held on every read and write ([`SiteAccess`]).
//!
//! A `Partitioned` cookie, and every cookie of another site's frame, is kept for the page it was set on
//! ([`crate::same_site::Partition`]) and is not told to the owner: it lives for the run.

use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use std::time::{Duration, SystemTime};

use url::Url;

use crate::same_site::{CookieScope, Partition, SiteAccess};

/// Most cookies the jar keeps; past it the least recently set go first.
const MAX_COOKIES: usize = 3000;
/// Most cookies kept for a single registrable site before evicting its oldest
/// down to [`PURGE_COOKIES_PER_SITE`] (Chrome 148: 180 -> 150).
const MAX_COOKIES_PER_SITE: usize = 180;
const PURGE_COOKIES_PER_SITE: usize = 150;
/// The same for one site's cookies in one partition, which go one by one, and their bytes, names and values together
/// (Chrome 148).
const MAX_COOKIES_PER_PARTITION: usize = 180;
const MAX_BYTES_PER_PARTITION: usize = 10 * 1024;
/// Most partitioned cookies, apart from [`MAX_COOKIES`], and of them one site's over all its partitions: a site that is
/// embedded in many others pushes out its own first.
const MAX_PARTITIONED: usize = 3000;
const MAX_PARTITIONED_PER_SITE: usize = 1000;
/// Largest name plus value kept (RFC 6265 §6.1 asks for at least 4096).
const MAX_COOKIE_BYTES: usize = 4096;
/// The longest `Max-Age` kept, in seconds (100 years): a larger one is this long.
const MAX_AGE_SECS: u64 = 3_153_600_000;

/// How long a cookie set without `SameSite` goes with another site's top-level
/// POST (Chrome 148: sign-in pages that answer with a form POST).
const UNSET_POST_GRACE: Duration = Duration::from_secs(120);

/// A cookie's `SameSite` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

#[derive(Debug, Clone)]
struct Cookie {
    name: String,
    value: String,
    /// Lowercase, without a leading dot.
    domain: String,
    host_only: bool,
    path: String,
    expires: Option<SystemTime>,
    secure: bool,
    http_only: bool,
    /// `None` when not given, or not one of the three values.
    same_site: Option<SameSite>,
    /// Given with `Partitioned`.
    partitioned: bool,
    /// Set order, for the Cookie header's tie-break and eviction.
    created: u64,
    /// When it was set, for [`UNSET_POST_GRACE`]; `None` when restored.
    set_at: Option<SystemTime>,
}

/// Who is writing a cookie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookieSource {
    /// A response's `Set-Cookie`.
    Http,
    /// `document.cookie = ...`: may not set or replace an `HttpOnly` one.
    Script,
}

/// A persistent cookie (one with `Expires` or `Max-Age`) as its owner
/// keeps it on disk (PROFILE-PERSISTENCE). A session cookie is never one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistentCookie {
    pub name: String,
    pub value: String,
    /// Lowercase, without a leading dot.
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub expires: SystemTime,
    pub secure: bool,
    pub http_only: bool,
    /// `None` when not given; never the same thing as [`SameSite::None`].
    pub same_site: Option<SameSite>,
    /// Set order: the `Cookie` header's tie-break and eviction.
    pub created: u64,
}

/// A cookie's identity in the jar (RFC 6265 §5.3 step 11).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CookieKey {
    pub name: String,
    pub domain: String,
    pub path: String,
}

/// What changed in the jar that its owner keeps on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieChange {
    /// A persistent cookie was set: keep it (replacing any with its key).
    Upsert(PersistentCookie),
    /// The cookie with this key is gone, or is now a session cookie: drop
    /// any kept copy.
    Remove(CookieKey),
}

/// Told each [`CookieChange`], in order, under the jar's lock: it must
/// only queue (no I/O).
pub type CookieObserver = Box<dyn Fn(CookieChange) + Send + Sync>;

#[derive(Default)]
struct Observer(Option<CookieObserver>);

impl std::fmt::Debug for Observer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Observer(set)" } else { "Observer(none)" })
    }
}

/// What this run did while the saved cookies could not be read yet ([`CookieJar::await_saved`]).
#[derive(Debug, Default)]
struct Meanwhile {
    /// Every cookie was forgotten: no saved one comes back.
    cleared: bool,
    /// The cookies set or deleted, and for each kind of write there was, whether it was a server's and
    /// whether it was over a secure connection: what [`CookieJar::set`] asks before it replaces an existing cookie.
    touched: std::collections::HashMap<CookieKey, std::collections::HashSet<(bool, bool)>>,
}

#[derive(Debug, Default)]
struct CookieStore {
    /// Cookies partitioned by registrable site (`cookie_site(&c.domain)`), keeping lookups
    /// (`header_for`) and per-site eviction O(site_cookies) instead of scanning all 3000 cookies.
    by_site: HashMap<String, Vec<Cookie>>,
    total: usize,
    counter: u64,
    partitioned: Partitioned,
}

/// The partitioned cookies, by registrable site and then by partition.
#[derive(Debug, Default)]
struct Partitioned(HashMap<String, HashMap<Partition, Vec<Cookie>>>);

impl Partitioned {
    fn get(&self, site: &str, partition: &Partition) -> &[Cookie] {
        self.0.get(site).and_then(|of| of.get(partition)).map_or(&[], Vec::as_slice)
    }

    /// Store `cookie`, or remove the one it replaces if it has expired. `number`: its place in the set order if it is new.
    fn set(&mut self, partition: Partition, mut cookie: Cookie, source: CookieSource, now: SystemTime, number: u64) {
        let site = cookie_site(&cookie.domain).to_owned();
        let list = self.0.entry(site.clone()).or_default().entry(partition).or_default();
        list.retain(Cookie::live_at(now));
        cookie.created = number;
        if let Some(at) = list.iter().position(|old| old.key() == cookie.key()) {
            if list[at].http_only && source == CookieSource::Script {
                return;
            }
            cookie.created = list.remove(at).created;
        }
        if Cookie::live_at(now)(&cookie) {
            list.push(cookie);
        }
        let mut bytes: usize = list.iter().map(Cookie::bytes).sum();
        while list.len() > MAX_COOKIES_PER_PARTITION || bytes > MAX_BYTES_PER_PARTITION {
            let Some(oldest) = list.iter().enumerate().min_by_key(|(_, c)| c.created).map(|(at, _)| at) else { break };
            bytes -= list.remove(oldest).bytes();
        }
        self.trim(Some(&site), MAX_PARTITIONED_PER_SITE);
        self.trim(None, MAX_PARTITIONED);
    }

    /// Keep the newest `most` cookies, of `site` or of all.
    fn trim(&mut self, site: Option<&str>, most: usize) {
        let counted = |of: &str| site.is_none_or(|site| site == of);
        let lists = || self.0.iter().filter(|(of, _)| counted(of)).flat_map(|(_, partitions)| partitions.values());
        let count: usize = lists().map(Vec::len).sum();
        if count > most {
            let mut numbers: Vec<u64> = lists().flatten().map(|c| c.created).collect();
            let (_, last_out, _) = numbers.select_nth_unstable(count - most - 1);
            let last_out = *last_out;
            for (_, partitions) in self.0.iter_mut().filter(|(of, _)| counted(of)) {
                partitions.values_mut().for_each(|list| list.retain(|c| c.created > last_out));
            }
        }
        self.0.retain(|_, partitions| {
            partitions.retain(|_, list| !list.is_empty());
            !partitions.is_empty()
        });
    }
}

impl CookieStore {
    fn clear(&mut self) {
        self.by_site.clear();
        self.total = 0;
        self.partitioned = Partitioned::default();
    }

    fn iter(&self) -> impl Iterator<Item = &Cookie> {
        self.by_site.values().flat_map(|v| v.iter())
    }

    fn retain_all<F>(&mut self, mut keep: F)
    where
        F: FnMut(&Cookie) -> bool,
    {
        let mut total = 0usize;
        self.by_site.retain(|_, list| {
            list.retain(|c| keep(c));
            total += list.len();
            !list.is_empty()
        });
        self.total = total;
    }

    fn evict_site(&mut self, site: &str) -> Vec<Cookie> {
        let Some(list) = self.by_site.get_mut(site) else {
            return Vec::new();
        };
        if list.len() <= MAX_COOKIES_PER_SITE {
            return Vec::new();
        }
        list.sort_by_key(|c| c.created);
        let drop_count = list.len() - PURGE_COOKIES_PER_SITE;
        let removed: Vec<Cookie> = list.drain(..drop_count).collect();
        self.total = self.total.saturating_sub(removed.len());
        removed
    }

    fn evict_global_excess(&mut self) -> Vec<Cookie> {
        if self.total <= MAX_COOKIES {
            return Vec::new();
        }
        let excess = self.total - MAX_COOKIES;
        let mut ages: Vec<u64> = self.iter().map(|c| c.created).collect();
        ages.select_nth_unstable(excess);
        let cutoff = ages[excess];
        let mut removed = Vec::with_capacity(excess);
        let mut left = excess;
        let mut total = 0usize;
        self.by_site.retain(|_, list| {
            let mut kept = Vec::with_capacity(list.len());
            for c in list.drain(..) {
                if left > 0 && c.created < cutoff {
                    removed.push(c);
                    left -= 1;
                } else {
                    kept.push(c);
                }
            }
            *list = kept;
            total += list.len();
            !list.is_empty()
        });
        // Tie-break if multiple cookies shared `cutoff` (only possible after restore_late shifts).
        if left > 0 {
            total = 0;
            self.by_site.retain(|_, list| {
                let mut kept = Vec::with_capacity(list.len());
                for c in list.drain(..) {
                    if left > 0 && c.created == cutoff {
                        removed.push(c);
                        left -= 1;
                    } else {
                        kept.push(c);
                    }
                }
                *list = kept;
                total += list.len();
                !list.is_empty()
            });
        }
        self.total = total;
        removed
    }
}

#[derive(Debug, Default)]
pub struct CookieJar {
    inner: RwLock<CookieStore>,
    /// `Some` while the saved cookies are awaited. Locked after `inner`.
    meanwhile: Mutex<Option<Meanwhile>>,
    /// PROFILE-PERSISTENCE: who keeps the persistent cookies (none in the
    /// tools and tests).
    observer: Mutex<Observer>,
}

impl CookieJar {
    pub fn new() -> Self {
        Self::default()
    }

    /// PROFILE-PERSISTENCE: put back the persistent cookies kept from an
    /// earlier run, before any page uses the jar. Expired ones are skipped.
    /// Not reported to the observer. Returns the keys of the ones left out,
    /// for the owner to drop too: past the 3,000 cap (the oldest), or with a
    /// name whose promise they do not keep.
    pub fn restore(&self, cookies: Vec<PersistentCookie>) -> Vec<CookieKey> {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        Self::put_back(&mut guard, cookies)
    }

    fn put_back(store: &mut CookieStore, cookies: Vec<PersistentCookie>) -> Vec<CookieKey> {
        let now = SystemTime::now();
        let mut dropped = Vec::new();
        let mut touched_sites = std::collections::HashSet::new();
        for kept in cookies.into_iter().filter(|c| c.expires > now) {
            if !keeps_prefix(&kept.name, &kept.value, kept.secure, kept.http_only, kept.host_only && kept.path == "/") {
                dropped.push(CookieKey { name: kept.name, domain: kept.domain, path: kept.path });
                continue;
            }
            let site = cookie_site(&kept.domain).to_owned();
            let list = store.by_site.entry(site.clone()).or_default();
            let before = list.len();
            list.retain(|c| !(c.name == kept.name && c.domain == kept.domain && c.path == kept.path));
            store.total = store.total.saturating_sub(before - list.len());
            store.counter = store.counter.max(kept.created);
            list.push(Cookie {
                name: kept.name,
                value: kept.value,
                domain: kept.domain,
                host_only: kept.host_only,
                path: kept.path,
                expires: Some(kept.expires),
                secure: kept.secure,
                http_only: kept.http_only,
                same_site: kept.same_site,
                partitioned: false,
                created: kept.created,
                set_at: None,
            });
            store.total += 1;
            if list.len() > MAX_COOKIES_PER_SITE {
                touched_sites.insert(site);
            }
        }
        for site in touched_sites {
            for evicted in store.evict_site(&site) {
                if evicted.persistent() {
                    dropped.push(evicted.key());
                }
            }
        }
        for evicted in store.evict_global_excess() {
            if evicted.persistent() {
                dropped.push(evicted.key());
            }
        }
        dropped
    }

    /// COOKIE-LOCK: the saved cookies exist but cannot be read yet (another HiWave is closing).
    /// Remember what this run does until [`Self::restore_late`] brings them.
    pub fn await_saved(&self) {
        let _inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        self.meanwhile.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Meanwhile::default);
    }

    /// The saved cookies, read after pages already used the jar. What this run set or deleted since
    /// [`Self::await_saved`] wins over a saved cookie of the same key, under the rules of
    /// [`Self::set`]: a script does not replace an `HttpOnly` one, nor plain http a `Secure` one.
    /// `observer` hears from here on, first what makes the file match the jar.
    pub fn restore_late(&self, saved: Vec<PersistentCookie>, observer: CookieObserver) {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let store = &mut *guard;
        let meanwhile = self.meanwhile.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        let ours = |c: &PersistentCookie, key: &CookieKey| {
            meanwhile.cleared
                || meanwhile
                    .touched
                    .get(key)
                    .is_some_and(|writes| writes.iter().any(|(server, secure)| (!c.http_only || *server) && (!c.secure || *secure)))
        };
        // The jar stays locked until the observer is in place, so no change is missed.
        // The saved ones were set first: their numbers stay the lowest.
        let last_saved = saved.iter().map(|c| c.created).max().unwrap_or(0);
        let partitioned = store.partitioned.0.values_mut().flat_map(HashMap::values_mut).flatten();
        for cookie in store.by_site.values_mut().flatten().chain(partitioned) {
            cookie.created += last_saved;
        }
        store.counter += last_saved;
        let (kept, replaced): (Vec<_>, Vec<_>) =
            saved.into_iter().map(|c| (CookieKey { name: c.name.clone(), domain: c.domain.clone(), path: c.path.clone() }, c))
                .partition(|(key, c)| !ours(c, key));
        let mut changes: Vec<CookieChange> = replaced.into_iter().map(|(key, _)| CookieChange::Remove(key)).collect();
        let kept_keys: std::collections::HashSet<&CookieKey> = kept.iter().map(|(k, _)| k).collect();
        store.retain_all(|c| !kept_keys.contains(&c.key()));
        // Nor does one plain http set meanwhile stand in for a saved `Secure` one.
        let now = SystemTime::now();
        store.retain_all(|c| {
            let over_http = meanwhile.touched.get(&c.key()).is_some_and(|writes| writes.iter().all(|(_, secure)| !secure));
            !(over_http && kept.iter().any(|(key, saved)| saved.secure && saved.expires > now && stands_in(&c.key(), key)))
        });
        changes.extend(store.iter().filter_map(|c| c.kept()).map(CookieChange::Upsert));
        let evicted = Self::put_back(store, kept.into_iter().map(|(_, c)| c).collect());
        changes.extend(evicted.into_iter().map(CookieChange::Remove));
        let mut slot = self.observer.lock().unwrap_or_else(|e| e.into_inner());
        for change in changes {
            observer(change);
        }
        slot.0 = Some(observer);
    }

    /// PROFILE-PERSISTENCE: report every change to persistent cookies to
    /// `observer` from here on.
    pub fn set_observer(&self, observer: CookieObserver) {
        self.observer.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(observer);
    }

    /// Store one `Set-Cookie` value (or a `document.cookie` assignment)
    /// received for `url` by who `scope` says. One that is malformed or not
    /// allowed there changes nothing.
    pub fn set(&self, url: &Url, header: &str, source: CookieSource, scope: impl Into<CookieScope>) {
        let now = SystemTime::now();
        let scope = scope.into();
        let Some(cookie) = parse(url, header, source).filter(|c| c.may_be_set(scope.access)) else { return };
        if scope.apart || cookie.partitioned {
            if let Some(partition) = scope.partition {
                let mut store = self.inner.write().unwrap_or_else(|e| e.into_inner());
                store.counter += 1;
                let number = store.counter;
                store.partitioned.set(partition, cookie, source, now, number);
            }
            return;
        }
        let mut set_at = Some(now);
        let site = cookie_site(&cookie.domain).to_owned();
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let store = &mut *guard;
        let same = |c: &Cookie| c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path;
        // Plain http sets no cookie that could stand in for a Secure one (RFC 6265bis §5.7 step 16).
        // Any cookie that could stand in for `cookie` shares its registrable site bucket.
        if !is_secure(url)
            && store
                .by_site
                .get(&site)
                .is_some_and(|list| list.iter().any(|c| c.secure && c.expires.is_none_or(|e| e > now) && stands_in(&cookie.key(), &c.key())))
        {
            return;
        }
        let mut created = None;
        if let Some(old) = store
            .by_site
            .get(&site)
            .and_then(|list| list.iter().find(|c| same(c) && c.expires.is_none_or(|e| e > now)))
        {
            // A replacement keeps the old one's place (§5.3 step 11).
            created = Some(old.created);
            // Nor does the same value again make it new (Chrome 148).
            if old.value == cookie.value {
                set_at = old.set_at;
            }
            if old.http_only && source == CookieSource::Script {
                return;
            }
        }
        if let Some(meanwhile) = self.meanwhile.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            meanwhile.touched.entry(cookie.key()).or_default().insert((source == CookieSource::Http, is_secure(url)));
        }
        // PROFILE-PERSISTENCE: what the owner must change on disk, told
        // under this lock so changes to one key arrive in order.
        let observer = self.observer.lock().unwrap_or_else(|e| e.into_inner());
        let observer = observer.0.as_ref();
        let mut changes = Vec::new();
        let mut replaced_persistent = false;
        if let Some(list) = store.by_site.get_mut(&site) {
            replaced_persistent = list.iter().any(|c| same(c) && c.persistent());
            let before = list.len();
            list.retain(|c| {
                if same(c) {
                    return false;
                }
                let live = c.expires.is_none_or(|e| e > now);
                if !live && observer.is_some() {
                    changes.push(CookieChange::Remove(c.key()));
                }
                live
            });
            store.total = store.total.saturating_sub(before - list.len());
            if list.is_empty() {
                store.by_site.remove(&site);
            }
        }
        if cookie.expires.is_some_and(|e| e <= now) {
            if replaced_persistent {
                changes.push(CookieChange::Remove(cookie.key()));
            }
            notify(observer, changes);
            return;
        }
        store.counter += 1;
        let cookie = Cookie { created: created.unwrap_or(store.counter), set_at, ..cookie };
        if observer.is_some() {
            if let Some(kept) = cookie.kept() {
                changes.push(CookieChange::Upsert(kept));
            } else if replaced_persistent {
                // A session cookie never reaches disk, and the persistent
                // one it replaced must not come back after a restart.
                changes.push(CookieChange::Remove(cookie.key()));
            }
        }
        store.by_site.entry(site.clone()).or_default().push(cookie);
        store.total += 1;
        for evicted in store.evict_site(&site) {
            if evicted.persistent() && observer.is_some() {
                changes.push(CookieChange::Remove(evicted.key()));
            }
        }
        for evicted in store.evict_global_excess() {
            if evicted.persistent() && observer.is_some() {
                changes.push(CookieChange::Remove(evicted.key()));
            }
        }
        notify(observer, changes);
    }

    /// Forget every cookie (clearing browsing data). The owner is told to
    /// drop each persistent one, under the lock as [`Self::set`] does, so
    /// none comes back on the next launch (R1 6302569261 on #1843).
    pub fn clear(&self) {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let store = &mut *guard;
        if let Some(meanwhile) = self.meanwhile.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            *meanwhile = Meanwhile { cleared: true, ..Meanwhile::default() };
        }
        let observer = self.observer.lock().unwrap_or_else(|e| e.into_inner());
        let observer = observer.0.as_ref();
        let changes = if observer.is_some() {
            store.iter().filter(|c| c.persistent()).map(|c| CookieChange::Remove(c.key())).collect()
        } else {
            Vec::new()
        };
        store.clear();
        notify(observer, changes);
    }

    /// The `Cookie` header for a request to `url`, or `None` with nothing
    /// to send. `for_script` leaves out `HttpOnly` ones (`document.cookie`);
    /// `scope` is who asks.
    pub fn header_for(&self, url: &Url, for_script: bool, scope: impl Into<CookieScope>) -> Option<String> {
        let scope = scope.into();
        let host = url.host_str()?.to_ascii_lowercase();
        let site = cookie_site(&host);
        let secure = is_secure(url);
        let now = SystemTime::now();
        let store = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let partitioned = scope.partition.as_ref().map_or(&[][..], |partition| store.partitioned.get(site, partition));
        let others = store.by_site.get(site).filter(|_| !scope.apart).map_or(&[][..], Vec::as_slice);
        let mut matching: Vec<&Cookie> = others
            .iter()
            .chain(partitioned)
            .filter(|c| c.expires.is_none_or(|e| e > now))
            .filter(|c| if c.host_only { host == c.domain } else { domain_matches(&host, &c.domain) })
            .filter(|c| path_matches(url.path(), &c.path))
            .filter(|c| !c.secure || secure)
            .filter(|c| !(for_script && c.http_only))
            .filter(|c| c.may_be_sent(scope.access, now))
            .collect();
        if matching.is_empty() {
            return None;
        }
        // Longer paths first, then the earlier set (§5.4 step 2).
        matching.sort_by(|a, b| b.path.len().cmp(&a.path.len()).then(a.created.cmp(&b.created)));
        Some(
            matching
                .iter()
                .map(|c| if c.name.is_empty() { c.value.clone() } else { format!("{}={}", c.name, c.value) })
                .collect::<Vec<_>>()
                .join("; "),
        )
    }
}

impl SameSite {
    /// The attribute's value, in any case.
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Strict, Self::Lax, Self::None].into_iter().find(|s| s.as_str().eq_ignore_ascii_case(value))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Lax => "lax",
            Self::None => "none",
        }
    }
}

/// The registrable site key for per-site cookie bounds, or the domain itself
/// when it has no public suffix (e.g. `localhost` or an IP literal).
fn cookie_site(domain: &str) -> &str {
    let trimmed = domain.trim_end_matches('.');
    psl::domain_str(trimmed).unwrap_or(trimmed)
}

fn notify(observer: Option<&CookieObserver>, changes: Vec<CookieChange>) {
    if let Some(observer) = observer {
        changes.into_iter().for_each(observer);
    }
}

impl Cookie {
    /// PROFILE-PERSISTENCE: set with `Expires` or `Max-Age`. A session
    /// cookie (neither) ends with the process and never reaches disk.
    fn persistent(&self) -> bool {
        self.expires.is_some()
    }

    fn live_at(now: SystemTime) -> impl Fn(&Cookie) -> bool {
        move |c| c.expires.is_none_or(|e| e > now)
    }

    fn bytes(&self) -> usize {
        self.name.len() + self.value.len()
    }

    /// `SameSite` for a request with `access`. One without the attribute is
    /// `Lax`, but for its first two minutes goes with a top-level POST too.
    fn may_be_sent(&self, access: SiteAccess, now: SystemTime) -> bool {
        match (access, self.same_site) {
            (SiteAccess::SameSite, _) => true,
            // `None` without Secure is refused when set; one restored so is not `None`.
            (_, Some(SameSite::None)) if self.secure => true,
            (SiteAccess::Navigation, same_site) => same_site != Some(SameSite::Strict),
            (SiteAccess::UnsafeNavigation, None) => {
                self.set_at.and_then(|at| now.duration_since(at).ok()).is_some_and(|age| age <= UNSET_POST_GRACE)
            }
            _ => false,
        }
    }

    /// Whether a response to (or a script with) `access` may set it: a
    /// top-level load any, another site's request only `None`.
    fn may_be_set(&self, access: SiteAccess) -> bool {
        match self.same_site {
            Some(SameSite::None) => self.secure,
            _ => access != SiteAccess::CrossSite,
        }
    }

    fn key(&self) -> CookieKey {
        CookieKey { name: self.name.clone(), domain: self.domain.clone(), path: self.path.clone() }
    }

    /// What the owner keeps of it: a persistent cookie only.
    fn kept(&self) -> Option<PersistentCookie> {
        Some(PersistentCookie {
            name: self.name.clone(),
            value: self.value.clone(),
            domain: self.domain.clone(),
            host_only: self.host_only,
            path: self.path.clone(),
            expires: self.expires?,
            secure: self.secure,
            http_only: self.http_only,
            same_site: self.same_site,
            created: self.created,
        })
    }
}

/// https, or a loopback host (as browsers treat `http://localhost`).
fn is_secure(url: &Url) -> bool {
    url.scheme() == "https"
        || matches!(url.host(), Some(url::Host::Domain("localhost")))
        || matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
        || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
}

/// On the public suffix list (or an unlisted top-level name, by its `*` rule).
fn is_public_suffix(domain: &str) -> bool {
    psl::suffix_str(domain) == Some(domain)
}

fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
            && host.parse::<std::net::IpAddr>().is_err())
}

/// Whether a cookie with key `new` could be sent in place of, or before, the one with key `old` (RFC 6265bis §5.7
/// step 16): one name, either domain in the other, and a path at or under the old one's.
fn stands_in(new: &CookieKey, old: &CookieKey) -> bool {
    new.name == old.name
        && (domain_matches(&old.domain, &new.domain) || domain_matches(&new.domain, &old.domain))
        && path_matches(&new.path, &old.path)
}

/// Whether a cookie keeps what its name promises (RFC 6265bis §4.1.3, in any
/// case): `__Secure-` is Secure; `__Host-` is Secure and `of_host` (no
/// `Domain`, and `Path=/`); `__Http-` is Secure and HttpOnly, and
/// `__Host-Http-` all of these. A cookie without a name may not look like one.
fn keeps_prefix(name: &str, value: &str, secure: bool, http_only: bool, of_host: bool) -> bool {
    let lower = if name.is_empty() { value } else { name }.to_ascii_lowercase();
    let is = |prefix: &str| lower.starts_with(prefix);
    let (host_http, host) = (is("__host-http-"), is("__host-"));
    let http = host_http || is("__http-");
    if name.is_empty() {
        return !(host || http || is("__secure-"));
    }
    (secure || !(host || http || is("__secure-"))) && (of_host || !host) && (http_only || !http)
}

/// RFC 6265 §5.1.4.
fn path_matches(request: &str, cookie: &str) -> bool {
    request == cookie
        || (request.starts_with(cookie)
            && (cookie.ends_with('/') || request.as_bytes().get(cookie.len()) == Some(&b'/')))
}

/// The directory of the request path (§5.1.4 default-path).
fn default_path(url: &Url) -> String {
    let path = url.path();
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => path[..i].into(),
    }
}

/// RFC 6265 §5.2, for `url`.
fn parse(url: &Url, header: &str, source: CookieSource) -> Option<Cookie> {
    let host = url.host_str()?.to_ascii_lowercase();
    let mut parts = header.split(';');
    let pair = parts.next()?;
    let (name, value) = match pair.split_once('=') {
        Some((n, v)) => (n.trim(), v.trim()),
        None => ("", pair.trim()),
    };
    // Without a name, a `=` in the value would read back as a name (Chrome 148 refuses it).
    if (name.is_empty() && (value.is_empty() || value.contains('='))) || name.len() + value.len() > MAX_COOKIE_BYTES {
        return None;
    }
    if name.chars().chain(value.chars()).any(|c| c.is_control()) {
        return None;
    }
    let mut cookie = Cookie {
        name: name.into(),
        value: value.into(),
        domain: host.clone(),
        host_only: true,
        path: default_path(url),
        expires: None,
        secure: false,
        http_only: false,
        same_site: None,
        partitioned: false,
        created: 0,
        set_at: None,
    };
    let mut max_age = None;
    let (mut domain, mut root_given) = (None, false);
    for attr in parts {
        let (key, val) = match attr.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (attr.trim(), ""),
        };
        match key.to_ascii_lowercase().as_str() {
            "expires" => {
                if let Ok(when) = httpdate::parse_http_date(val) {
                    cookie.expires = Some(when);
                }
            }
            "max-age" => {
                if let Ok(secs) = val.parse::<i64>() {
                    max_age = Some(secs);
                }
            }
            // The last one counts; an empty one is none.
            "domain" => domain = (!val.is_empty()).then_some(val),
            "path" if val.starts_with('/') => {
                cookie.path = val.into();
                root_given = val == "/";
            }
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            "samesite" => cookie.same_site = SameSite::parse(val),
            "partitioned" => cookie.partitioned = true,
            _ => {}
        }
    }
    // Max-Age wins over Expires (§5.3 step 3).
    if let Some(secs) = max_age {
        cookie.expires = Some(match secs {
            s if s <= 0 => SystemTime::UNIX_EPOCH,
            s => SystemTime::now() + Duration::from_secs((s as u64).min(MAX_AGE_SECS)),
        });
    }
    if let Some(val) = domain {
        let domain = val.strip_prefix('.').unwrap_or(val).to_ascii_lowercase();
        if domain.is_empty() || !domain_matches(&host, &domain) {
            return None;
        }
        // A public suffix is no cookie's domain: refused, unless it is the
        // host itself, which keeps it host-only (§5.3 step 5).
        if !is_public_suffix(&domain) {
            cookie.domain = domain;
            cookie.host_only = false;
        } else if domain != host {
            return None;
        }
    }
    if cookie.http_only && source == CookieSource::Script {
        return None;
    }
    if (cookie.secure && !is_secure(url)) || (cookie.partitioned && !cookie.secure) {
        return None;
    }
    if !keeps_prefix(&cookie.name, &cookie.value, cookie.secure, cookie.http_only, domain.is_none() && root_given) {
        return None;
    }
    Some(cookie)
}

#[cfg(test)]
#[path = "cookie_partition_tests.rs"]
mod partition_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn a_cookie_goes_back_to_its_host_and_path() {
        let jar = CookieJar::new();
        jar.set(&url("https://a.example.com/shop/cart"), "sid=1", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&url("https://a.example.com/"), "lang=en; Path=/", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&url("https://a.example.com/shop/x"), false, SiteAccess::SameSite).as_deref(), Some("sid=1; lang=en"));
        assert_eq!(jar.header_for(&url("https://a.example.com/other"), false, SiteAccess::SameSite).as_deref(), Some("lang=en"));
        assert_eq!(jar.header_for(&url("https://b.example.com/shop/x"), false, SiteAccess::SameSite), None, "host-only");
        assert_eq!(jar.header_for(&url("https://a.example.com/shopping"), false, SiteAccess::SameSite).as_deref(), Some("lang=en"));
    }

    #[test]
    fn a_domain_cookie_reaches_subdomains_and_a_foreign_domain_is_refused() {
        let jar = CookieJar::new();
        jar.set(&url("https://www.example.com/"), "a=1; Domain=.example.com", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&url("https://www.example.com/"), "b=2; Domain=other.com", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&url("https://www.example.com/"), "c=3; Domain=com", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&url("https://api.example.com/"), false, SiteAccess::SameSite).as_deref(), Some("a=1"));
        assert_eq!(jar.header_for(&url("https://other.com/"), false, SiteAccess::SameSite), None);
    }

    #[test]
    fn a_public_suffix_is_no_cookies_domain() {
        let jar = CookieJar::new();
        jar.set(&url("https://a.co.uk/"), "sid=x; Domain=co.uk", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&url("https://x.github.io/"), "sid=y; Domain=.github.io", CookieSource::Script, SiteAccess::SameSite);
        for site in ["https://bank.co.uk/", "https://a.co.uk/", "https://y.github.io/", "https://x.github.io/"] {
            assert_eq!(jar.header_for(&url(site), false, SiteAccess::SameSite), None, "{site}");
        }
        // The suffix's own host keeps it, host-only.
        jar.set(&url("https://github.io/"), "own=1; Domain=github.io", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&url("https://github.io/"), false, SiteAccess::SameSite).as_deref(), Some("own=1"));
        assert_eq!(jar.header_for(&url("https://x.github.io/"), false, SiteAccess::SameSite), None);
        // A registrable domain under a suffix still works.
        jar.set(&url("https://www.shop.co.uk/"), "ok=1; Domain=shop.co.uk", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&url("https://api.shop.co.uk/"), false, SiteAccess::SameSite).as_deref(), Some("ok=1"));
    }

    #[test]
    fn expiry_replacement_secure_and_http_only() {
        let jar = CookieJar::new();
        let u = url("https://example.com/");
        jar.set(&u, "a=1", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "a=2", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "gone=1; Max-Age=0", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "old=1; Expires=Thu, 01 Jan 1970 00:00:01 GMT", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "s=1; Secure", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "h=1; HttpOnly", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("a=2; s=1; h=1"));
        assert_eq!(jar.header_for(&url("http://example.com/"), false, SiteAccess::SameSite).as_deref(), Some("a=2; h=1"));
        // Script sees and writes around HttpOnly, never over it.
        jar.set(&u, "h=evil", CookieSource::Script, SiteAccess::SameSite);
        jar.set(&u, "x=1; HttpOnly", CookieSource::Script, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&u, true, SiteAccess::SameSite).as_deref(), Some("a=2; s=1"));
        assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("a=2; s=1; h=1"));
        // Deleting by expiry.
        jar.set(&u, "a=; Max-Age=-1", CookieSource::Script, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&u, true, SiteAccess::SameSite).as_deref(), Some("s=1"));
    }

    #[test]
    fn http_cannot_set_or_replace_a_secure_cookie_except_on_loopback() {
        let jar = CookieJar::new();
        jar.set(&url("http://example.com/"), "s=1; Secure", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&url("https://example.com/"), false, SiteAccess::SameSite), None);
        jar.set(&url("http://127.0.0.1:8000/"), "s=1; Secure", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&url("http://127.0.0.1:8000/"), false, SiteAccess::SameSite).as_deref(), Some("s=1"));
    }

    #[test]
    fn path_without_a_slash_control_chars_and_oversized_names_are_refused() {
        let jar = CookieJar::new();
        let u = url("https://example.com/shop/cart");
        // Path must start with `/` (§5.2.4); otherwise the default path stays.
        jar.set(&u, "a=1; Path=shop", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(
            jar.header_for(&url("https://example.com/shop/x"), false, SiteAccess::SameSite).as_deref(),
            Some("a=1")
        );
        assert_eq!(
            jar.header_for(&url("https://example.com/other"), false, SiteAccess::SameSite),
            None,
            "default path is /shop, not Path=shop"
        );
        // Control characters inside name or value are refused (§5.2).
        // A leading/trailing newline is trimmed before the check; mid-string is not.
        jar.set(&u, "ba\nd=1", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "ok=has\u{1}x", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(
            jar.header_for(&url("https://example.com/shop/x"), false, SiteAccess::SameSite).as_deref(),
            Some("a=1")
        );
        // Name+value over the 4096-byte floor is dropped.
        let huge = format!("n={}", "x".repeat(MAX_COOKIE_BYTES));
        jar.set(&u, &huge, CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(
            jar.header_for(&url("https://example.com/shop/x"), false, SiteAccess::SameSite).as_deref(),
            Some("a=1")
        );
    }

    /// CLEAR-DATA-COOKIES. Suite: `cargo test -p rustkit-http --lib`.
    #[test]
    fn clear_forgets_every_cookie() {
        let jar = CookieJar::new();
        let u = url("https://example.com/");
        jar.set(&u, "a=1", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "h=1; HttpOnly", CookieSource::Http, SiteAccess::SameSite);
        jar.clear();
        assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite), None);
        jar.set(&u, "b=2", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("b=2"), "the jar still takes new ones");
    }

    /// MULTI-VIEW-TABS: every tab's engine shares one jar, so a panic on one
    /// page thread while it holds the lock must not break every later
    /// request in every tab. Suite: `cargo test -p rustkit-http --lib`
    /// (develop-compile).
    #[test]
    fn a_poisoned_jar_keeps_working() {
        let jar = std::sync::Arc::new(CookieJar::new());
        let u = url("https://example.com/");
        jar.set(&u, "before=1", CookieSource::Http, SiteAccess::SameSite);
        let held = std::sync::Arc::clone(&jar);
        let _ = std::thread::spawn(move || {
            let _guard = held.inner.write().unwrap();
            panic!("a page thread panics while holding the jar");
        })
        .join();
        assert!(jar.inner.is_poisoned());
        jar.set(&u, "after=2", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("before=1; after=2"));
    }

    /// Chrome 148 (samesite_cases.json `grace`): a cookie without the attribute goes with another site's POST for
    /// two minutes; the same value again does not start them over, another value does.
    #[test]
    fn a_cookie_without_the_attribute_is_new_for_two_minutes() {
        let u = url("https://b.test/");
        let aged = |secs: u64| {
            let jar = CookieJar::new();
            jar.set(&u, "a=1", CookieSource::Http, SiteAccess::SameSite);
            jar.inner
                .write()
                .unwrap()
                .iter_mut()
                .next()
                .unwrap()
                .set_at = Some(SystemTime::now() - Duration::from_secs(secs));
            jar
        };
        let sent = |jar: &CookieJar| jar.header_for(&u, false, SiteAccess::UnsafeNavigation);
        assert_eq!(sent(&aged(110)).as_deref(), Some("a=1"));
        let jar = aged(130);
        assert_eq!(sent(&jar), None);
        jar.set(&u, "a=1", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(sent(&jar), None, "the same value again");
        jar.set(&u, "a=2", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(sent(&jar).as_deref(), Some("a=2"), "another value");
    }

    /// The largest `Max-Age` a header can hold is a long life, not an overflow.
    #[test]
    fn a_huge_max_age_is_kept() {
        let jar = CookieJar::new();
        let u = url("https://example.com/");
        jar.set(&u, "a=1; Max-Age=9223372036854775807", CookieSource::Http, SiteAccess::SameSite);
        jar.set(&u, "b=2; Max-Age=9223372036854775807", CookieSource::Script, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("a=1; b=2"));
        jar.set(&u, "a=; Max-Age=-9223372036854775808", CookieSource::Http, SiteAccess::SameSite);
        assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("b=2"));
    }

    /// `Domain=.` names no domain, also for a host written with its trailing dot.
    #[test]
    fn a_domain_of_a_dot_is_refused() {
        let jar = CookieJar::new();
        for attributes in ["Domain=.", "Domain=..", "Domain=a.example.com.; Domain=.", "Domain=.; Secure; Path=/"] {
            jar.set(&url("https://a.example.com./"), &format!("a=1; {attributes}"), CookieSource::Http, SiteAccess::SameSite);
        }
        assert_eq!(jar.header_for(&url("https://other.test./"), false, SiteAccess::SameSite), None);
        assert_eq!(jar.header_for(&url("https://a.example.com./"), false, SiteAccess::SameSite), None);
    }

    #[test]
    fn per_site_cap_evicts_oldest_within_site_and_keeps_other_sites() {
        let jar = CookieJar::new();
        let other = url("https://keep.example/");
        jar.set(&other, "session=alive; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);

        let a = url("https://a.flood.test/");
        let b = url("https://b.flood.test/");
        for i in 0..3500 {
            let target = if i % 2 == 0 { &a } else { &b };
            jar.set(target, &format!("k{i}=v{i}; Max-Age=3600"), CookieSource::Http, SiteAccess::SameSite);
        }

        // Another site's cookie survives intact despite 3,500 writes on flood.test.
        assert_eq!(
            jar.header_for(&other, false, SiteAccess::SameSite).as_deref(),
            Some("session=alive")
        );
        // flood.test stays within the 180-per-site cap and keeps its newest entries.
        let count = jar
            .inner
            .read()
            .unwrap()
            .by_site
            .get("flood.test")
            .map_or(0, Vec::len);
        assert!(count <= MAX_COOKIES_PER_SITE, "expected <= {MAX_COOKIES_PER_SITE}, got {count}");
        assert!(count >= PURGE_COOKIES_PER_SITE, "expected >= {PURGE_COOKIES_PER_SITE}, got {count}");
        let latest_b = jar.header_for(&b, false, SiteAccess::SameSite).unwrap_or_default();
        assert!(latest_b.contains("k3499=v3499"), "newest cookie kept: {latest_b}");
        let latest_a = jar.header_for(&a, false, SiteAccess::SameSite).unwrap_or_default();
        assert!(!latest_a.contains("k0=v0"), "oldest cookie evicted");
    }

    #[test]
    fn per_site_eviction_reports_removed_persistent_cookies() {
        let jar = CookieJar::new();
        let removed = std::sync::Arc::new(std::sync::Mutex::new(Vec::<CookieKey>::new()));
        let sink = removed.clone();
        jar.set_observer(Box::new(move |change| {
            if let CookieChange::Remove(key) = change {
                sink.lock().unwrap().push(key);
            }
        }));
        let u = url("https://cap.test/");
        for i in 0..=MAX_COOKIES_PER_SITE {
            jar.set(&u, &format!("c{i}=1; Max-Age=3600"), CookieSource::Http, SiteAccess::SameSite);
        }
        let evicted = removed.lock().unwrap();
        assert_eq!(
            evicted.len(),
            MAX_COOKIES_PER_SITE + 1 - PURGE_COOKIES_PER_SITE,
            "observer notified for every evicted persistent cookie"
        );
        assert_eq!(evicted[0].name, "c0");
    }
}
