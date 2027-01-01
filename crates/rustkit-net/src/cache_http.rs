//! HTTP cache integration for [`ResourceLoader`]: Vary-aware lookup, conditional `304 Not
//! Modified` revalidation, and RFC 9111 response storage.

use std::time::{Duration, Instant};

use http::{HeaderMap, HeaderValue, Method, StatusCode};
use mime::Mime;
use rustkit_http::{Client as HttpClient, HttpError, HEAD_MAX};
use tracing::debug;

use crate::cache::{
    cache_eligibility, capture_vary_headers, parse_cache_control, CacheKey, CacheLookup,
    CachedResponse, MAX_CACHEABLE_BODY_BYTES,
};
use crate::{hops_of, sends_cookies, vet_hop, NetError, Request, ResourceLoader, Response, ResponseBody};

pub(crate) enum CacheProbe {
    Hit(Response),
    Miss {
        key: Option<CacheKey>,
        revalidate: Option<CachedResponse>,
    },
}

/// Whether a stored response's `name` headers stay as they are when a 304 names them too: those that go with the
/// body it has, those of the connection, and a few more. As Chrome 148 does
/// (`tools/parity_oracle/revalidated_headers.json`).
fn stays_as_stored(name: &str) -> bool {
    const STAY: [&str; 20] = [
        "clear-site-data", "connection", "content-encoding", "content-length", "content-location", "content-md5", "content-range", "content-type",
        "etag", "keep-alive", "proxy-authenticate", "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade",
        "www-authenticate", "x-frame-options", "x-xss-protection",
    ];
    STAY.contains(&name) || name.starts_with("x-content-") || name.starts_with("x-webkit-")
}

/// A 304's headers take the place of the stored ones of their names, all lines of a name for all lines. A map holds
/// a limited number of names, as for a response's own.
fn update_stored_headers(stored: &mut HeaderMap, sent: &HeaderMap) -> Result<(), HttpError> {
    for name in sent.keys().filter(|name| !stays_as_stored(name.as_str())) {
        stored.remove(name);
        for value in sent.get_all(name) {
            stored.try_append(name.clone(), value.clone()).map_err(|_| HttpError::HeadersTooLarge(HEAD_MAX))?;
        }
    }
    Ok(())
}

impl ResourceLoader {
    /// Build effective request headers for `Vary` matching and check the HTTP cache for a fresh
    /// hit or a stale entry that can be revalidated with `If-None-Match` / `If-Modified-Since`.
    pub(crate) fn probe_http_cache(
        &self,
        request: &Request,
        client: &HttpClient,
        use_cache: bool,
        headers: &mut HeaderMap,
    ) -> (HeaderMap, CacheProbe) {
        let mut vary_req_headers = headers.clone();
        if !vary_req_headers.contains_key(http::header::ACCEPT_ENCODING) {
            vary_req_headers.insert(
                http::header::ACCEPT_ENCODING,
                HeaderValue::from_static(rustkit_http::accept_encoding_for(&request.url)),
            );
        }

        let origin = headers
            .get(http::header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let site = request
            .cache_site
            .as_deref()
            .filter(|_| use_cache && request.method == Method::GET);
        let Some(site) = site.filter(|_| self.cache.enabled()) else {
            return (
                vary_req_headers,
                CacheProbe::Miss {
                    key: None,
                    revalidate: None,
                },
            );
        };

        let cookies = (sends_cookies(request) && client.cookie_jar().is_some())
            .then(|| request.cookie_site.scope(&request.url, &request.method));
        let apart = cookies.as_ref().is_some_and(rustkit_http::CookieScope::apart);
        let key = CacheKey { apart, ..CacheKey::with_origin(&request.url, site, cookies.map(|scope| scope.access), origin) };
        let eligible_hit = |hit: &CachedResponse| {
            (hit.redirect_chain.is_empty() || client.follows_redirects())
                && (!hit.any_address || client.reaches_any_address())
                && hit.body.len() <= client.body_limit()
                && hops_of(hit).all(|hop| vet_hop(request, hop, self.interceptor.as_ref(), true).is_ok())
        };
        let mut revalidate = None;
        match self.cache.lookup_for_request(&key, &vary_req_headers) {
            CacheLookup::Hit(cached) if eligible_hit(&cached) => {
                debug!(url = %request.url, "Serving from cache");
                let content_type = cached
                    .headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<Mime>().ok());
                return (
                    vary_req_headers,
                    CacheProbe::Hit(Response {
                        request_id: request.id,
                        url: cached.url.unwrap_or_else(|| request.url.clone()),
                        status: cached.status,
                        headers: cached.headers,
                        content_type,
                        content_length: Some(cached.body.len() as u64),
                        from_cache: true,
                        encoded_body_size: None,
                        over_http2: false,
                        redirect_chain: cached.redirect_chain,
                        redirect_headers: cached.redirect_headers,
                        body: ResponseBody::Full(cached.body),
                    }),
                );
            }
            CacheLookup::Revalidate(stale)
                if eligible_hit(&stale)
                    && !headers.contains_key(http::header::IF_NONE_MATCH)
                    && !headers.contains_key(http::header::IF_MODIFIED_SINCE) =>
            {
                if let Some(etag) = stale.headers.get(http::header::ETAG).cloned() {
                    headers.insert(http::header::IF_NONE_MATCH, etag);
                }
                if let Some(lm) = stale.headers.get(http::header::LAST_MODIFIED).cloned() {
                    headers.insert(http::header::IF_MODIFIED_SINCE, lm);
                }
                revalidate = Some(stale);
            }
            _ => {}
        }

        (
            vary_req_headers,
            CacheProbe::Miss {
                key: Some(key),
                revalidate,
            },
        )
    }

    /// Merge a `304 Not Modified` response onto a revalidated cached entry and refresh its TTL. An entry it cannot be
    /// merged onto goes, and the request fails.
    pub(crate) fn apply_revalidation_304(
        &self,
        request: &Request,
        http_response: &rustkit_http::Response,
        mut stale: CachedResponse,
        cache_key: Option<CacheKey>,
        vary_req_headers: &HeaderMap,
    ) -> Result<Response, NetError> {
        if let Err(error) = update_stored_headers(&mut stale.headers, &http_response.headers) {
            if let Some(key) = &cache_key {
                self.cache.remove(key);
            }
            return Err(NetError::HttpError(error));
        }
        if let Some(key) = cache_key {
            let ttl = if self.cache.respects_cache_control() {
                parse_cache_control(&stale.headers).unwrap_or_else(|| self.cache.default_ttl())
            } else {
                self.cache.default_ttl()
            };
            if ttl > Duration::ZERO
                && cache_eligibility(self.cache.enabled(), vary_req_headers, &stale.headers).is_none()
            {
                stale.cached_at = Instant::now();
                stale.expires_at = stale.cached_at + ttl;
                stale.vary_headers = capture_vary_headers(vary_req_headers, &stale.headers);
                self.cache.put(key, stale.clone());
            } else {
                self.cache.remove(&key);
            }
        }
        let content_type = stale
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<Mime>().ok());
        Ok(Response {
            request_id: request.id,
            url: stale.url.unwrap_or_else(|| request.url.clone()),
            status: stale.status,
            headers: stale.headers,
            content_type,
            content_length: Some(stale.body.len() as u64),
            from_cache: true,
            encoded_body_size: None,
            over_http2: http_response.version == http::Version::HTTP_2,
            redirect_chain: stale.redirect_chain,
            redirect_headers: stale.redirect_headers,
            body: ResponseBody::Full(stale.body),
        })
    }

    /// Store an eligible GET response in the HTTP cache with its captured `Vary` headers.
    pub(crate) fn store_http_cache(
        &self,
        key: CacheKey,
        request: &Request,
        client: &HttpClient,
        http_response: &rustkit_http::Response,
        vary_req_headers: &HeaderMap,
    ) {
        let taken = http_response.body.is_empty() && http_response.encoded_body_size > 0;
        if taken {
            return;
        }
        let url = &http_response.url;
        let one_site = http_response
            .redirect_chain
            .iter()
            .map(|(hop, _)| hop)
            .chain([url])
            .all(|hop| rustkit_http::fetch_site::same_site(&request.url, hop));
        if !one_site
            || !http_response.status.is_success()
            || http_response.status == StatusCode::PARTIAL_CONTENT
            || http_response.body.len() > MAX_CACHEABLE_BODY_BYTES
        {
            return;
        }
        match cache_eligibility(self.cache.enabled(), &request.headers, &http_response.headers) {
            Some(reason) => {
                debug!(url = %url, ?reason, "Response not cacheable");
            }
            None => {
                let ttl = if self.cache.respects_cache_control() {
                    parse_cache_control(&http_response.headers)
                        .unwrap_or_else(|| self.cache.default_ttl())
                } else {
                    self.cache.default_ttl()
                };
                if ttl > Duration::ZERO {
                    let cached = CachedResponse {
                        status: http_response.status,
                        headers: http_response.headers.clone(),
                        body: http_response.body.clone(),
                        cached_at: Instant::now(),
                        expires_at: Instant::now() + ttl,
                        size: http_response.body.len(),
                        url: Some(url.clone()),
                        redirect_chain: http_response.redirect_chain.clone(),
                        redirect_headers: http_response.redirect_headers.clone(),
                        any_address: client.reaches_any_address(),
                        vary_headers: capture_vary_headers(vary_req_headers, &http_response.headers),
                    };
                    self.cache.put(key, cached);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_304_changes_the_stored_headers_it_changes_in_chrome() {
        let file: serde_json::Value = serde_json::from_str(include_str!("../../../tools/parity_oracle/revalidated_headers.json")).unwrap();
        assert_eq!(file["chrome"], "148.0.7778.216");
        let (mut wrong, mut ran) = (Vec::new(), 0);
        for row in file["rows"].as_array().unwrap() {
            let name: http::HeaderName = row[0].as_str().unwrap().parse().unwrap();
            let headers = |lines: &serde_json::Value| -> HeaderMap {
                lines.as_array().unwrap().iter().map(|v| (name.clone(), v.as_str().unwrap().parse().unwrap())).collect()
            };
            // Chrome fails a response with two of some, and gives a page or its cache none of some others.
            let (Some(chrome), false) = (row[3].as_str().or((row[1] == serde_json::json!([])).then_some("")), row[3] == "failed") else { continue };
            let mut stored = headers(&row[1]);
            update_stored_headers(&mut stored, &headers(&row[2])).unwrap();
            let ours: Vec<_> = stored.get_all(&name).iter().map(|v| v.to_str().unwrap()).collect();
            if ours.join(", ") != chrome {
                wrong.push(format!("{row}: ours {ours:?}"));
            }
            ran += 1;
        }
        assert!(ran >= 200, "the file has its rows ({ran})");
        assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn more_names_than_a_map_holds_are_an_error() {
        let many = |start: &str| -> HeaderMap {
            (0..20_000).map(|i| (format!("{start}-{i}").parse::<http::HeaderName>().unwrap(), HeaderValue::from_static("x"))).collect()
        };
        assert!(update_stored_headers(&mut many("a"), &many("b")).is_err());
    }
}
