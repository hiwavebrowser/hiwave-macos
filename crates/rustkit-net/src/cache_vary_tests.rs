//! Integration tests for `Vary`-aware caching, CORS `Origin`-partitioned caching,
//! and conditional `ETag` / `304 Not Modified` revalidation.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use http::{HeaderValue, StatusCode};
use url::Url;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request as WireRequest, Respond, ResponseTemplate};

use crate::frame_policy::frame_embedding;
use crate::{CacheConfig, FrameSrc, LoaderConfig, MemoryCache, Origin, Request, ResourceLoader};

#[tokio::test]
async fn vary_accept_encoding_hits_cache_and_cors_is_origin_partitioned() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/app.js"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("cache-control", "public, max-age=600")
                .insert_header("vary", "Accept-Encoding")
                .set_body_string("console.log('cached');"),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/font.woff2"))
        .and(header("origin", "https://site-a.test"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("cache-control", "public, max-age=600")
                .insert_header("access-control-allow-origin", "https://site-a.test")
                .insert_header("vary", "Origin, Accept-Encoding")
                .set_body_string("font-for-a"),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/font.woff2"))
        .and(header("origin", "https://site-b.test"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("cache-control", "public, max-age=600")
                .insert_header("access-control-allow-origin", "https://site-b.test")
                .insert_header("vary", "Origin, Accept-Encoding")
                .set_body_string("font-for-b"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
    let js_url = Url::parse(&format!("{}/app.js", server.uri())).unwrap();
    let r1 = loader.fetch(Request::unprompted(js_url.clone()).cached_for("https://site-a.test")).await.unwrap();
    assert!(!r1.from_cache);
    let r2 = loader.fetch(Request::unprompted(js_url).cached_for("https://site-a.test")).await.unwrap();
    assert!(r2.from_cache, "Vary: Accept-Encoding response must be served from cache");

    let font_url = Url::parse(&format!("{}/font.woff2", server.uri())).unwrap();
    let fa1 = loader
        .fetch(
            Request::unprompted(font_url.clone())
                .cached_for("https://site-a.test")
                .header(http::header::ORIGIN, HeaderValue::from_static("https://site-a.test")),
        )
        .await
        .unwrap();
    assert!(!fa1.from_cache);
    assert_eq!(fa1.text().await.unwrap(), "font-for-a");

    let fa2 = loader
        .fetch(
            Request::unprompted(font_url.clone())
                .cached_for("https://site-a.test")
                .header(http::header::ORIGIN, HeaderValue::from_static("https://site-a.test")),
        )
        .await
        .unwrap();
    assert!(fa2.from_cache, "same-origin CORS repeat fetch must hit cache");
    assert_eq!(fa2.text().await.unwrap(), "font-for-a");

    // Different Origin on same cache_site must miss and fetch its own ACAO response.
    let fb1 = loader
        .fetch(
            Request::unprompted(font_url)
                .cached_for("https://site-a.test")
                .header(http::header::ORIGIN, HeaderValue::from_static("https://site-b.test")),
        )
        .await
        .unwrap();
    assert!(!fb1.from_cache);
    assert_eq!(fb1.text().await.unwrap(), "font-for-b");
}

#[tokio::test]
async fn conditional_etag_304_revalidates_stale_entry_without_redownloading_body() {
    struct EtagResponder {
        hits: Arc<AtomicUsize>,
    }

    impl Respond for EtagResponder {
        fn respond(&self, request: &WireRequest) -> ResponseTemplate {
            self.hits.fetch_add(1, Ordering::SeqCst);
            if request
                .headers
                .get("if-none-match")
                .and_then(|v| v.to_str().ok())
                == Some("\"v1\"")
            {
                ResponseTemplate::new(304)
                    .insert_header("etag", "\"v1\"")
                    .insert_header("cache-control", "public, max-age=600")
            } else {
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"v1\"")
                    .insert_header("cache-control", "public, max-age=1")
                    .set_body_string("heavy-payload-body")
            }
        }
    }

    let server = MockServer::start().await;
    let hits = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/bundle.js"))
        .respond_with(EtagResponder { hits: Arc::clone(&hits) })
        .mount(&server)
        .await;

    let cache = Arc::new(MemoryCache::with_config(CacheConfig {
        default_ttl: Duration::from_secs(1),
        ..CacheConfig::default()
    }));
    let loader = ResourceLoader::new(LoaderConfig {
        http_cache: Some(cache),
        ..LoaderConfig::default()
    })
    .unwrap();
    let url = Url::parse(&format!("{}/bundle.js", server.uri())).unwrap();

    let first = loader
        .fetch(Request::unprompted(url.clone()).cached_for("https://site.test"))
        .await
        .unwrap();
    assert!(!first.from_cache);
    assert_eq!(first.text().await.unwrap(), "heavy-payload-body");

    // Wait for max-age=1 to expire so next request sends If-None-Match.
    tokio::time::sleep(Duration::from_millis(1100)).await;

    let revalidated = loader
        .fetch(Request::unprompted(url.clone()).cached_for("https://site.test"))
        .await
        .unwrap();
    assert_eq!(revalidated.status, StatusCode::OK);
    assert!(revalidated.from_cache, "304 Not Modified must serve cached body");
    assert_eq!(revalidated.text().await.unwrap(), "heavy-payload-body");
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    // The 304 refreshed max-age=600, so the third request must hit cache with zero network calls.
    let third = loader
        .fetch(Request::unprompted(url).cached_for("https://site.test"))
        .await
        .unwrap();
    assert!(third.from_cache);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

/// What a 304 repeats is stored whole: a header of several lines stays one.
#[tokio::test]
async fn several_lines_of_a_header_stay_several_after_a_304() {
    let server = MockServer::start().await;
    let policies = |response: ResponseTemplate| {
        response.append_header("content-security-policy", "frame-ancestors 'none'").append_header("content-security-policy", "img-src *")
    };
    let answer = policies(ResponseTemplate::new(304)).insert_header("cache-control", "max-age=600");
    Mock::given(method("GET")).and(header("if-none-match", "\"v1\"")).respond_with(answer).expect(1).mount(&server).await;
    let first = policies(ResponseTemplate::new(200)).insert_header("etag", "\"v1\"").insert_header("cache-control", "max-age=1");
    Mock::given(method("GET")).respond_with(first).expect(1).mount(&server).await;

    let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
    let url = Url::parse(&format!("{}/page", server.uri())).unwrap();
    // The first answer, the 304, and what was stored with it.
    for (round, cached) in [("first", false), ("asked again", true), ("stored", true)] {
        let response = loader.fetch(Request::unprompted(url.clone()).cached_for("https://site.test")).await.unwrap();
        let lines: Vec<_> = response.headers.get_all("content-security-policy").iter().collect();
        assert_eq!(lines, ["frame-ancestors 'none'", "img-src *"], "{round}");
        assert_eq!(response.from_cache, cached, "{round}");
        if !cached {
            tokio::time::sleep(Duration::from_millis(1100)).await;
        }
    }
}

/// A document asked for again and not modified is shown in a frame, or not, by what it has after the 304: Chrome for
/// Testing 148.0.7778.216's answers for a page that asks twice (tools/parity_oracle/frame_load_cases.json).
#[tokio::test]
async fn a_frame_is_shown_by_the_headers_a_304_leaves() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../../../tools/parity_oracle/frame_load_cases.json")).unwrap();
    let case = file["cases"].as_array().unwrap().iter().find(|case| case["name"] == "response: asked again, and not modified (304)").unwrap();
    let server = MockServer::start().await;
    let template = |route: &serde_json::Value| {
        let mut answer = ResponseTemplate::new(route["status"].as_u64().unwrap_or(200) as u16);
        for (name, value) in route["headers"].as_object().unwrap() {
            for value in value.as_array().cloned().unwrap_or_else(|| vec![value.clone()]) {
                answer = answer.append_header(name.as_str(), value.as_str().unwrap());
            }
        }
        answer
    };
    let expected: Vec<&str> = case["expect"].as_str().unwrap().split("; ").collect();
    assert_eq!(expected.len(), 11);
    let documents: Vec<String> = (0..expected.len()).map(|n| format!("/f{n}.html")).collect();
    for document in &documents {
        let route = &case["routes"][document];
        let again = Mock::given(method("GET")).and(path(document.as_str())).and(header("if-none-match", "\"1\""));
        again.respond_with(template(&route["again"])).expect(1).mount(&server).await;
        Mock::given(method("GET")).and(path(document.as_str())).respond_with(template(route)).expect(1).mount(&server).await;
    }
    let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
    let mut ours = vec![String::new(); documents.len()];
    for round in 0..2 {
        for (document, ours) in documents.iter().zip(&mut ours) {
            let url = Url::parse(&format!("{}{document}", server.uri())).unwrap();
            let response = loader.fetch(Request::unprompted(url.clone()).cached_for("https://site.test")).await.unwrap();
            assert_eq!(response.from_cache, round == 1, "{document}");
            let of = |name: &str| -> Vec<&str> { response.headers.get_all(name).iter().map(|value| value.to_str().unwrap()).collect() };
            let (policies, page) = (of("content-security-policy"), Origin::from_url(&url));
            let shown = frame_embedding(&page, &page, &[], &policies, &of("x-frame-options")).is_allowed();
            // The last one has a frame of its own.
            let inner = FrameSrc::new(&url, policies.iter().copied()).allows(&url.join("/in.html").unwrap(), false);
            let text = match (shown, document == "/f10.html") {
                (false, _) => "none",
                (true, false) => "shown",
                (true, true) => if inner { "inner shown" } else { "inner blank" },
            };
            ours.push_str(if round == 0 { ": 1" } else { ", then 1" });
            ours.push_str(text);
        }
        if round == 0 {
            tokio::time::sleep(Duration::from_millis(1100)).await;
        }
    }
    for (expected, ours) in expected.iter().zip(&ours) {
        assert!(expected.ends_with(ours.as_str()), "chrome {expected}, ours{ours}");
    }
}
