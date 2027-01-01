//! HTTP response caching for RustKit.
//!
//! Provides a memory cache for HTTP responses with LRU eviction.

use bytes::Bytes;
use http::{HeaderMap, StatusCode};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};
use tracing::{debug, info, trace};
use url::Url;

/// Cache configuration.
#[derive(Debug, Clone)]
pub struct CacheConfig {
    /// Maximum cache size in bytes.
    pub max_size_bytes: usize,
    /// Default TTL for cached entries.
    pub default_ttl: Duration,
    /// Whether to respect Cache-Control headers.
    pub respect_cache_control: bool,
    /// Master switch. False means nothing is stored or served at all.
    ///
    /// Private browsing and deterministic tests both need this and neither
    /// had it: MemoryCache was unconditional, so the only way to not have a
    /// cache was to not have a ResourceLoader.
    pub enabled: bool,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_size_bytes: 50 * 1024 * 1024, // 50 MB
            default_ttl: Duration::from_secs(300), // 5 minutes
            respect_cache_control: true,
            enabled: true,
        }
    }
}

/// A cached HTTP response.
#[derive(Debug, Clone)]
pub struct CachedResponse {
    /// Response status code.
    pub status: StatusCode,
    /// Response headers.
    pub headers: HeaderMap,
    /// Response body.
    pub body: Bytes,
    /// When this entry was cached.
    pub cached_at: Instant,
    /// When this entry expires.
    pub expires_at: Instant,
    /// Size of this entry in bytes.
    pub size: usize,
    /// Where the body was served from in the end (`None`: the URL asked for), and the redirects on the way: a
    /// hit says whose response it is, as the first answer did.
    pub url: Option<Url>,
    pub redirect_chain: Vec<(Url, StatusCode)>,
    pub redirect_headers: Vec<HeaderMap>,
    /// Loaded by a client free to connect anywhere (a navigation). A restricted one loads for itself.
    pub any_address: bool,
    /// RFC 9111 §4.1: nominating request headers named in the response's `Vary` header
    /// `(lowercase_header_name, normalized_request_value)` captured when this entry was stored.
    pub vary_headers: Vec<(String, Option<String>)>,
}

impl CachedResponse {
    /// Check if this entry is expired.
    pub fn is_expired(&self) -> bool {
        Instant::now() >= self.expires_at
    }
    
    /// Get the remaining TTL.
    pub fn remaining_ttl(&self) -> Duration {
        self.expires_at.saturating_duration_since(Instant::now())
    }

    /// True when this cached response carries a validator (`ETag` or `Last-Modified`) suitable for
    /// conditional revalidation (`If-None-Match` / `If-Modified-Since`).
    pub fn has_validator(&self) -> bool {
        self.headers.contains_key(http::header::ETAG)
            || self.headers.contains_key(http::header::LAST_MODIFIED)
    }

    /// Check whether `incoming_headers` satisfy every `Vary` header recorded when this entry was
    /// stored (RFC 9111 §4.1).
    pub fn matches_vary(&self, incoming_headers: &HeaderMap) -> bool {
        self.vary_headers.iter().all(|(name, stored)| {
            let current = combined_list(incoming_headers, name);
            current.as_deref() == stored.as_deref()
        })
    }
}

/// Outcome of a request-aware cache lookup.
#[derive(Debug, Clone)]
pub enum CacheLookup {
    /// Fresh entry matching `Vary`.
    Hit(CachedResponse),
    /// Stale entry matching `Vary` that has an `ETag` or `Last-Modified` validator for conditional
    /// `304 Not Modified` revalidation.
    Revalidate(CachedResponse),
    /// No usable entry.
    Miss,
}

/// Cache key for HTTP requests.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct CacheKey {
    /// Request URL.
    pub url: String,
    /// Request method (only GET is cacheable).
    pub method: String,
    /// The top-level page's site, marked for a frame of another site ([`rustkit_http::fetch_site::framed_site`]):
    /// what one site loaded is not another's.
    pub site: String,
    /// Which cookies went out, by their `SameSite`; `None` for a request that sends none.
    pub cookies: Option<rustkit_http::SiteAccess>,
    /// Only partitioned ones did ([`rustkit_http::CookieScope::apart`]).
    pub apart: bool,
    /// The request's `Origin` header for CORS requests (`None` for no-cors / non-CORS requests),
    /// keeping CORS and no-cors responses strictly partitioned.
    pub origin: Option<String>,
}

impl CacheKey {
    pub fn new(url: &Url, site: &str, cookies: Option<rustkit_http::SiteAccess>) -> Self {
        Self::with_origin(url, site, cookies, None)
    }

    pub fn with_origin(
        url: &Url,
        site: &str,
        cookies: Option<rustkit_http::SiteAccess>,
        origin: Option<String>,
    ) -> Self {
        Self {
            url: url.to_string(),
            method: "GET".to_string(),
            site: site.to_string(),
            cookies,
            apart: false,
            origin,
        }
    }
}

/// Memory cache entry with lock-free atomic LRU tracking.
struct CacheEntry {
    response: CachedResponse,
    last_accessed: AtomicU64,
}

#[derive(Default)]
struct AtomicCacheStats {
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
    insertions: AtomicU64,
    total_bytes_served: AtomicU64,
}

/// Memory cache for HTTP responses.
pub struct MemoryCache {
    entries: RwLock<HashMap<CacheKey, CacheEntry>>,
    config: CacheConfig,
    current_size: AtomicUsize,
    access_seq: AtomicU64,
    stats: AtomicCacheStats,
}

impl std::fmt::Debug for MemoryCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryCache")
            .field("size_bytes", &self.current_size.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// Cache statistics.
#[derive(Debug, Clone, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub insertions: u64,
    pub total_bytes_served: u64,
}

impl CacheStats {
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f64 / total as f64
        }
    }
}

impl MemoryCache {
    /// Create a new memory cache with default configuration.
    pub fn new() -> Self {
        Self::with_config(CacheConfig::default())
    }
    
    /// Create a new memory cache with custom configuration.
    pub fn with_config(config: CacheConfig) -> Self {
        info!(
            max_size_mb = config.max_size_bytes / 1024 / 1024,
            default_ttl_secs = config.default_ttl.as_secs(),
            "Memory cache initialized"
        );
        
        Self {
            entries: RwLock::new(HashMap::new()),
            config,
            current_size: AtomicUsize::new(0),
            access_seq: AtomicU64::new(1),
            stats: AtomicCacheStats::default(),
        }
    }
    
    /// The TTL to apply when a response carries no usable `Cache-Control`.
    ///
    /// Exposed because the cache owns this policy and the loader has to ask
    /// for it. Before 2026-07-29 the loader instead reached for
    /// `LoaderConfig::default_timeout` — a NETWORK REQUEST TIMEOUT — so every
    /// header-less response was cached for 30s while `CacheConfig::default_ttl`
    /// (300s) was logged at startup and read by nothing.
    pub fn default_ttl(&self) -> Duration {
        self.config.default_ttl
    }

    /// Whether this cache is switched on at all.
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Whether `Cache-Control` should be honoured.
    ///
    /// Also previously unread: the flag existed, defaulted to true, and no
    /// code path consulted it, so setting it false changed nothing.
    pub fn respects_cache_control(&self) -> bool {
        self.config.respect_cache_control
    }

    /// Get a cached response under a shared read lock (lock-free atomic LRU touch + stats).
    pub fn get(&self, key: &CacheKey) -> Option<CachedResponse> {
        let mut remove_expired = false;
        {
            let entries = self.entries.read().ok()?;
            if let Some(entry) = entries.get(key) {
                if !entry.response.is_expired() {
                    let seq = self.access_seq.fetch_add(1, Ordering::Relaxed);
                    entry.last_accessed.store(seq, Ordering::Relaxed);
                    self.stats.hits.fetch_add(1, Ordering::Relaxed);
                    self.stats
                        .total_bytes_served
                        .fetch_add(entry.response.body.len() as u64, Ordering::Relaxed);
                    debug!(
                        url = %key.url,
                        size = entry.response.size,
                        remaining_ttl_secs = entry.response.remaining_ttl().as_secs(),
                        "Cache hit"
                    );
                    return Some(entry.response.clone());
                }
                remove_expired = true;
            }
        }
        if remove_expired {
            trace!(url = %key.url, "Cache entry expired");
            if let Ok(mut entries) = self.entries.write() {
                if entries.get(key).is_some_and(|e| e.response.is_expired()) {
                    if let Some(removed) = entries.remove(key) {
                        self.current_size.fetch_sub(removed.response.size, Ordering::Relaxed);
                    }
                }
            }
        }
        self.stats.misses.fetch_add(1, Ordering::Relaxed);
        trace!(url = %key.url, "Cache miss");
        None
    }

    /// Look up a cached entry for `key`, verifying RFC 9111 `Vary` headers against
    /// `incoming_headers`. Stale entries carrying an `ETag` or `Last-Modified` validator are
    /// returned as [`CacheLookup::Revalidate`] so the caller can issue a conditional request.
    pub fn lookup_for_request(&self, key: &CacheKey, incoming_headers: &HeaderMap) -> CacheLookup {
        let mut remove_expired = false;
        {
            let Ok(entries) = self.entries.read() else {
                return CacheLookup::Miss;
            };
            if let Some(entry) = entries.get(key) {
                if !entry.response.matches_vary(incoming_headers) {
                    self.stats.misses.fetch_add(1, Ordering::Relaxed);
                    return CacheLookup::Miss;
                }
                if !entry.response.is_expired() {
                    let seq = self.access_seq.fetch_add(1, Ordering::Relaxed);
                    entry.last_accessed.store(seq, Ordering::Relaxed);
                    self.stats.hits.fetch_add(1, Ordering::Relaxed);
                    self.stats
                        .total_bytes_served
                        .fetch_add(entry.response.body.len() as u64, Ordering::Relaxed);
                    return CacheLookup::Hit(entry.response.clone());
                }
                if entry.response.has_validator() {
                    self.stats.misses.fetch_add(1, Ordering::Relaxed);
                    return CacheLookup::Revalidate(entry.response.clone());
                }
                remove_expired = true;
            }
        }
        if remove_expired {
            if let Ok(mut entries) = self.entries.write() {
                if entries
                    .get(key)
                    .is_some_and(|e| e.response.is_expired() && !e.response.has_validator())
                {
                    if let Some(removed) = entries.remove(key) {
                        self.current_size.fetch_sub(removed.response.size, Ordering::Relaxed);
                    }
                }
            }
        }
        self.stats.misses.fetch_add(1, Ordering::Relaxed);
        CacheLookup::Miss
    }
    
    /// Store a response in the cache.
    pub fn put(&self, key: CacheKey, response: CachedResponse) {
        // Check if response is too large
        if response.size > self.config.max_size_bytes / 2 {
            debug!(
                url = %key.url,
                size = response.size,
                "Response too large to cache"
            );
            return;
        }
        
        // Evict if needed
        self.evict_if_needed(response.size);
        
        // Insert
        if let Ok(mut entries) = self.entries.write() {
            let size = response.size;
            let seq = self.access_seq.fetch_add(1, Ordering::Relaxed);
            if let Some(old) = entries.insert(
                key.clone(),
                CacheEntry {
                    response,
                    last_accessed: AtomicU64::new(seq),
                },
            ) {
                self.current_size.fetch_sub(old.response.size, Ordering::Relaxed);
            }
            self.current_size.fetch_add(size, Ordering::Relaxed);
            self.stats.insertions.fetch_add(1, Ordering::Relaxed);
            debug!(url = %key.url, size, "Cached response");
        }
    }
    
    /// Evict entries to make room for a new entry.
    fn evict_if_needed(&self, needed: usize) {
        let mut entries = match self.entries.write() {
            Ok(e) => e,
            Err(_) => return,
        };
        
        let current = self.current_size.load(Ordering::Relaxed);
        
        if current + needed <= self.config.max_size_bytes {
            return;
        }
        
        // Collect entries sorted by last access sequence
        let mut by_access: Vec<_> = entries
            .iter()
            .map(|(k, v)| (k.clone(), v.last_accessed.load(Ordering::Relaxed), v.response.size))
            .collect();
        
        by_access.sort_by_key(|(_k, accessed, _size)| *accessed);
        
        let mut freed = 0;
        let mut to_remove = Vec::new();
        
        for (key, _accessed, size) in by_access {
            if current + needed - freed <= self.config.max_size_bytes {
                break;
            }
            
            to_remove.push(key);
            freed += size;
        }
        
        for key in &to_remove {
            entries.remove(key);
        }
        
        self.current_size.fetch_sub(freed, Ordering::Relaxed);
        self.stats.evictions.fetch_add(to_remove.len() as u64, Ordering::Relaxed);
        
        if !to_remove.is_empty() {
            debug!(evicted = to_remove.len(), freed_bytes = freed, "Evicted cache entries");
        }
    }
    
    /// Remove a specific entry from the cache.
    pub fn remove(&self, key: &CacheKey) -> bool {
        if let Ok(mut entries) = self.entries.write() {
            if let Some(entry) = entries.remove(key) {
                self.current_size.fetch_sub(entry.response.size, Ordering::Relaxed);
                return true;
            }
        }
        false
    }
    
    /// Remove `url`'s entries, every site's.
    pub fn remove_url(&self, url: &Url) {
        let keys: Vec<CacheKey> = match self.entries.read() {
            Ok(entries) => entries.keys().filter(|key| key.url == url.as_str()).cloned().collect(),
            Err(_) => return,
        };
        for key in keys {
            self.remove(&key);
        }
    }

    /// Clear all cached entries.
    pub fn clear(&self) {
        if let Ok(mut entries) = self.entries.write() {
            entries.clear();
        }
        self.current_size.store(0, Ordering::Relaxed);
        info!("Cache cleared");
    }
    
    /// Get current cache size in bytes.
    pub fn size(&self) -> usize {
        self.current_size.load(Ordering::Relaxed)
    }
    
    /// Get number of cached entries.
    pub fn len(&self) -> usize {
        self.entries.read().map(|e| e.len()).unwrap_or(0)
    }
    
    /// Check if cache is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    
    /// Get cache statistics.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.stats.hits.load(Ordering::Relaxed),
            misses: self.stats.misses.load(Ordering::Relaxed),
            evictions: self.stats.evictions.load(Ordering::Relaxed),
            insertions: self.stats.insertions.load(Ordering::Relaxed),
            total_bytes_served: self.stats.total_bytes_served.load(Ordering::Relaxed),
        }
    }
    
    /// Prune expired entries.
    pub fn prune_expired(&self) -> usize {
        let mut entries = match self.entries.write() {
            Ok(e) => e,
            Err(_) => return 0,
        };
        
        let now = Instant::now();
        let expired: Vec<_> = entries
            .iter()
            .filter(|(_k, v)| v.response.expires_at <= now)
            .map(|(k, v)| (k.clone(), v.response.size))
            .collect();
        
        let count = expired.len();
        let mut freed = 0;
        
        for (key, size) in expired {
            entries.remove(&key);
            freed += size;
        }
        
        self.current_size.fetch_sub(freed, Ordering::Relaxed);
        
        if count > 0 {
            debug!(pruned = count, freed_bytes = freed, "Pruned expired entries");
        }
        
        count
    }
}

impl Default for MemoryCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Why a response may not be cached, or None if it may.
///
/// Eligibility is decided BEFORE any TTL question. A response can carry a
/// perfectly good `max-age` and still be ineligible — that is the distinction
/// the loader previously did not draw at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ineligible {
    /// The cache is switched off (private browsing, tests).
    Disabled,
    /// The request carried credentials. Caching it risks serving one user's
    /// authenticated response to another context.
    Credentialed,
    /// `Cache-Control: private` — not for a cache shared across contexts.
    MarkedPrivate,
    /// The response varies on request headers this cache does not key on.
    /// Refusing is the conservative choice: honouring `Vary` properly means
    /// folding the named headers into the key, which is a key-shape change.
    VariesOnRequestHeaders(String),
    /// The request asked for a byte range: its answer is part of the resource, and
    /// the key (the URL) does not say which part. Stored, it would answer a later
    /// request for the whole resource, or for another range, with the wrong bytes.
    Ranged,
    /// Streaming audio/video responses (`video/*`, `audio/*`): never pinned in the
    /// process-global in-memory HTTP cache.
    MediaStream,
}

/// RFC 9110 §5.3: repeated field lines are one comma-separated list. Empty
/// lines add nothing. `HeaderMap::get` would keep only the first line.
fn combined_list(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut parts = Vec::new();
    for value in headers.get_all(name) {
        let Ok(text) = value.to_str() else { continue };
        let text = text.trim();
        if !text.is_empty() {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

/// Extract nominating request headers required by a response's `Vary` header (RFC 9111 §4.1).
pub fn capture_vary_headers(
    request_headers: &HeaderMap,
    response_headers: &HeaderMap,
) -> Vec<(String, Option<String>)> {
    let Some(vary) = combined_list(response_headers, "vary") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for field in vary.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = field.to_ascii_lowercase();
        if out.iter().any(|(n, _)| n == &lower) {
            continue;
        }
        let val = combined_list(request_headers, &lower);
        out.push((lower, val));
    }
    out
}

/// Single responses larger than this (e.g. streamed video/audio segments or large
/// downloads) bypass the in-memory HTTP cache so they cannot evict hot subresources or
/// remain pinned in process memory after navigating away.
pub const MAX_CACHEABLE_BODY_BYTES: usize = 4 << 20;

/// Decide whether a response may be stored at all.
///
/// `Vary: *` and `Vary: Cookie` (whose value is injected at the transport layer after cache
/// lookup) remain ineligible; all other `Vary` headers (e.g. `Accept-Encoding`, `Accept`,
/// `Accept-Language`, `Origin`) are captured via [`capture_vary_headers`] and matched on lookup.
/// Media streams (`video/*`, `audio/*`) are also excluded so MSE segments fetched via
/// `200 OK` XHR/fetch do not fill and pin the 50 MiB process-global HTTP memory cache.
pub fn cache_eligibility(
    enabled: bool,
    request_headers: &HeaderMap,
    response_headers: &HeaderMap,
) -> Option<Ineligible> {
    if !enabled {
        return Some(Ineligible::Disabled);
    }
    if request_headers.contains_key("authorization") {
        return Some(Ineligible::Credentialed);
    }
    if request_headers.contains_key("range") {
        return Some(Ineligible::Ranged);
    }
    if let Some(ct) = combined_list(response_headers, "content-type") {
        let mime = ct.split(';').next().unwrap_or("").trim();
        if mime.len() >= 6
            && (mime[..6].eq_ignore_ascii_case("video/")
                || mime[..6].eq_ignore_ascii_case("audio/"))
        {
            return Some(Ineligible::MediaStream);
        }
    }
    if let Some(cc) = combined_list(response_headers, "cache-control") {
        if cc.split(',').any(|d| d.trim().eq_ignore_ascii_case("private")) {
            return Some(Ineligible::MarkedPrivate);
        }
    }
    if let Some(vary) = combined_list(response_headers, "vary") {
        for field in vary.split(',').map(str::trim) {
            if field == "*" || field.eq_ignore_ascii_case("cookie") {
                return Some(Ineligible::VariesOnRequestHeaders(vary));
            }
        }
    }
    None
}

/// The longest a response is kept by its own word: what RFC 9111 §1.2.2 gives a delta-seconds value too large to
/// hold. (Chromium 148 cuts it to its largest `TimeDelta`, net/http/http_response_headers.cc.)
const MAX_AGE_LIMIT_SECS: u64 = 1 << 31;

/// Parse Cache-Control header to determine TTL.
pub fn parse_cache_control(headers: &HeaderMap) -> Option<Duration> {
    let cc = combined_list(headers, "cache-control")?;

    // Check for no-store or no-cache
    if cc.contains("no-store") || cc.contains("no-cache") {
        return Some(Duration::ZERO);
    }

    // Look for max-age
    for directive in cc.split(',') {
        let directive = directive.trim();
        if directive.starts_with("max-age=") {
            let age = &directive[8..];
            if !age.is_empty() && age.bytes().all(|b| b.is_ascii_digit()) {
                // More digits than a u64 holds is past the limit too.
                let secs = age.parse::<u64>().unwrap_or(MAX_AGE_LIMIT_SECS);
                return Some(Duration::from_secs(secs.min(MAX_AGE_LIMIT_SECS)));
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;
    
    #[test]
    fn a_max_age_has_a_limit() {
        let limit = 1 << 31;
        for (value, seconds) in [
            ("max-age=600", Some(600)),
            ("public, max-age=2147483648", Some(limit)),
            ("max-age=2147483649", Some(limit)),
            ("max-age=18446744073709551615", Some(limit)),
            ("max-age=99999999999999999999999", Some(limit)),
            ("max-age=-1", None),
            ("max-age=1e3", None),
            ("max-age=", None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("cache-control", HeaderValue::from_static(value));
            assert_eq!(parse_cache_control(&headers), seconds.map(Duration::from_secs), "{value}");
        }
    }

    #[test]
    fn test_cache_put_get() {
        let cache = MemoryCache::new();
        let key = CacheKey::new(&Url::parse("https://example.com/test.css").unwrap(), "https://example.com", None);
        
        let response = CachedResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body: Bytes::from("body content"),
            cached_at: Instant::now(),
            expires_at: Instant::now() + Duration::from_secs(300),
            size: 12,
            url: None,
            redirect_chain: Vec::new(),
            redirect_headers: Vec::new(),
            any_address: false,
            vary_headers: Vec::new(),
        };
        
        cache.put(key.clone(), response);
        
        let cached = cache.get(&key);
        assert!(cached.is_some());
        assert_eq!(cached.unwrap().body, Bytes::from("body content"));
    }
    
    #[test]
    fn test_cache_expiration() {
        let cache = MemoryCache::new();
        let key = CacheKey::new(&Url::parse("https://example.com/expired.css").unwrap(), "https://example.com", None);
        
        let response = CachedResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body: Bytes::from("expired"),
            cached_at: Instant::now() - Duration::from_secs(10),
            expires_at: Instant::now() - Duration::from_secs(5), // Already expired
            size: 7,
            url: None,
            redirect_chain: Vec::new(),
            redirect_headers: Vec::new(),
            any_address: false,
            vary_headers: Vec::new(),
        };
        
        cache.put(key.clone(), response);
        
        // Should not return expired entry
        let cached = cache.get(&key);
        assert!(cached.is_none());
    }
    
    #[test]
    fn test_parse_cache_control() {
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", HeaderValue::from_static("max-age=3600"));
        
        let ttl = parse_cache_control(&headers);
        assert_eq!(ttl, Some(Duration::from_secs(3600)));
        
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", HeaderValue::from_static("no-store"));
        
        let ttl = parse_cache_control(&headers);
        assert_eq!(ttl, Some(Duration::ZERO));
    }
    
    #[test]
    fn test_vary_accept_encoding_is_eligible_and_vary_star_is_refused() {
        let mut resp = HeaderMap::new();
        resp.insert("vary", HeaderValue::from_static("Accept-Encoding"));
        assert_eq!(
            cache_eligibility(true, &HeaderMap::new(), &resp),
            None,
            "Vary: Accept-Encoding is cacheable when nominating headers are captured"
        );

        let mut star = HeaderMap::new();
        star.insert("vary", HeaderValue::from_static("*"));
        assert!(matches!(
            cache_eligibility(true, &HeaderMap::new(), &star),
            Some(Ineligible::VariesOnRequestHeaders(_))
        ));
    }

    #[test]
    fn test_credentialed_requests_are_not_cached() {
        let mut req = HeaderMap::new();
        req.insert("authorization", HeaderValue::from_static("Bearer secret"));
        assert_eq!(
            cache_eligibility(true, &req, &HeaderMap::new()),
            Some(Ineligible::Credentialed)
        );
    }

    #[test]
    fn test_cache_control_private_is_not_cached() {
        let mut resp = HeaderMap::new();
        resp.insert("cache-control", HeaderValue::from_static("private, max-age=600"));
        assert_eq!(
            cache_eligibility(true, &HeaderMap::new(), &resp),
            Some(Ineligible::MarkedPrivate)
        );
        // A perfectly good max-age does NOT rescue it — eligibility is decided
        // before freshness.
        assert!(parse_cache_control(&resp).is_some());
    }

    /// RFC 9110 §5.3: two Cache-Control lines are one list. A proxy that appends
    /// `private` after the origin's `max-age` must still keep the response out of
    /// the cache. Suite: `cargo test -p rustkit-net --lib`.
    #[test]
    fn a_private_directive_on_a_later_cache_control_line_is_not_cached() {
        let mut resp = HeaderMap::new();
        resp.append("cache-control", HeaderValue::from_static("max-age=600"));
        resp.append("cache-control", HeaderValue::from_static("private"));
        assert_eq!(
            cache_eligibility(true, &HeaderMap::new(), &resp),
            Some(Ineligible::MarkedPrivate)
        );
    }

    /// `no-store` on a later Cache-Control line still forbids storing.
    /// Suite: `cargo test -p rustkit-net --lib`.
    #[test]
    fn a_no_store_directive_on_a_later_cache_control_line_has_zero_ttl() {
        let mut resp = HeaderMap::new();
        resp.append("cache-control", HeaderValue::from_static("max-age=600"));
        resp.append("cache-control", HeaderValue::from_static("no-store"));
        assert_eq!(parse_cache_control(&resp), Some(Duration::ZERO));
    }

    /// A Vary on a later line still makes the response ineligible.
    /// Suite: `cargo test -p rustkit-net --lib`.
    #[test]
    fn a_vary_on_a_later_line_is_not_cached() {
        let mut resp = HeaderMap::new();
        resp.append("vary", HeaderValue::from_static(""));
        resp.append("vary", HeaderValue::from_static("Cookie"));
        assert_eq!(
            cache_eligibility(true, &HeaderMap::new(), &resp),
            Some(Ineligible::VariesOnRequestHeaders("Cookie".into()))
        );
    }

    #[test]
    fn test_vary_accept_language_matches_same_and_rejects_different_request_header() {
        let cache = MemoryCache::new();
        let key = CacheKey::new(&Url::parse("https://example.com/lang.js").unwrap(), "https://example.com", None);
        let mut req_en = HeaderMap::new();
        req_en.insert("accept-language", HeaderValue::from_static("en-US"));
        let mut resp = HeaderMap::new();
        resp.insert("vary", HeaderValue::from_static("Accept-Language"));
        assert_eq!(cache_eligibility(true, &req_en, &resp), None);

        let vary_headers = capture_vary_headers(&req_en, &resp);
        cache.put(
            key.clone(),
            CachedResponse {
                status: StatusCode::OK,
                headers: resp,
                body: Bytes::from("english"),
                cached_at: Instant::now(),
                expires_at: Instant::now() + Duration::from_secs(300),
                size: 7,
                url: None,
                redirect_chain: Vec::new(),
                redirect_headers: Vec::new(),
                any_address: false,
                vary_headers,
            },
        );
        assert!(matches!(cache.lookup_for_request(&key, &req_en), CacheLookup::Hit(_)));

        let mut req_fr = HeaderMap::new();
        req_fr.insert("accept-language", HeaderValue::from_static("fr-FR"));
        assert!(matches!(cache.lookup_for_request(&key, &req_fr), CacheLookup::Miss));
    }

    #[test]
    fn test_disabled_cache_stores_nothing() {
        assert_eq!(
            cache_eligibility(false, &HeaderMap::new(), &HeaderMap::new()),
            Some(Ineligible::Disabled)
        );
        let off = MemoryCache::with_config(CacheConfig { enabled: false, ..CacheConfig::default() });
        assert!(!off.enabled());
    }

    #[test]
    fn test_a_ranged_request_is_not_cached() {
        let mut request = HeaderMap::new();
        request.insert("range", "bytes=0-99".parse().unwrap());
        assert_eq!(cache_eligibility(true, &request, &HeaderMap::new()), Some(Ineligible::Ranged));
    }

    #[test]
    fn test_ordinary_response_is_eligible() {
        let mut resp = HeaderMap::new();
        resp.insert("cache-control", HeaderValue::from_static("max-age=600"));
        assert_eq!(cache_eligibility(true, &HeaderMap::new(), &resp), None);
    }

    #[test]
    fn test_default_ttl_is_the_caches_own_policy() {
        // REGRESSION: default_ttl had three references — declaration, default
        // value, and a startup log line — and was read by no code path. The
        // loader fell back to LoaderConfig::default_timeout (30s, a network
        // timeout) instead. The accessor is what makes the field real.
        let cache = MemoryCache::new();
        assert_eq!(cache.default_ttl(), Duration::from_secs(300));

        let custom = MemoryCache::with_config(CacheConfig {
            default_ttl: Duration::from_secs(42),
            ..CacheConfig::default()
        });
        assert_eq!(custom.default_ttl(), Duration::from_secs(42));
    }

    #[test]
    fn test_respect_cache_control_is_readable() {
        // REGRESSION: this flag had exactly two references, both in its own
        // declaration. Setting it false changed nothing anywhere.
        assert!(MemoryCache::new().respects_cache_control());

        let off = MemoryCache::with_config(CacheConfig {
            respect_cache_control: false,
            ..CacheConfig::default()
        });
        assert!(!off.respects_cache_control());
    }

    #[test]
    fn test_no_store_is_not_cacheable() {
        // Guards the behaviour that IS correct today, so a refactor of the
        // TTL path cannot quietly lose it: no-store/no-cache map to ZERO,
        // and the loader stores only when ttl > ZERO.
        let mut headers = HeaderMap::new();
        headers.insert("cache-control", HeaderValue::from_static("no-store"));
        assert_eq!(parse_cache_control(&headers), Some(Duration::ZERO));

        headers.insert("cache-control", HeaderValue::from_static("no-cache"));
        assert_eq!(parse_cache_control(&headers), Some(Duration::ZERO));
    }

    #[test]
    fn test_cache_stats() {
        let cache = MemoryCache::new();
        let key = CacheKey::new(&Url::parse("https://example.com/stats.css").unwrap(), "https://example.com", None);
        
        // Miss
        let _ = cache.get(&key);
        
        // Put
        let response = CachedResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body: Bytes::from("stats"),
            cached_at: Instant::now(),
            expires_at: Instant::now() + Duration::from_secs(300),
            size: 5,
            url: None,
            redirect_chain: Vec::new(),
            redirect_headers: Vec::new(),
            any_address: false,
            vary_headers: Vec::new(),
        };
        cache.put(key.clone(), response);
        
        // Hit
        let _ = cache.get(&key);
        
        let stats = cache.stats();
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.insertions, 1);
        assert_eq!(stats.hits, 1);
    }

    #[test]
    fn media_stream_responses_are_cache_ineligible() {
        let req = HeaderMap::new();
        for ct in ["video/mp4", "VIDEO/webm; codecs=\"vp9\"", "audio/mp4", "audio/mpeg"] {
            let mut res = HeaderMap::new();
            res.insert("content-type", HeaderValue::from_str(ct).unwrap());
            assert_eq!(
                cache_eligibility(true, &req, &res),
                Some(Ineligible::MediaStream),
                "expected {ct} to bypass MemoryCache"
            );
        }
        let mut js = HeaderMap::new();
        js.insert("content-type", HeaderValue::from_static("text/javascript"));
        assert_eq!(cache_eligibility(true, &req, &js), None);
    }
}

