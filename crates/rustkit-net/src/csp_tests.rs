//! `csp` against Chrome for Testing 148's answers (docs/diagnostics/2026-12-21/csp_fetch_cft148.json).

use super::*;
use http::HeaderValue;
use serde_json::Value;

const RECORDED: &str = include_str!("../../../docs/diagnostics/2026-12-21/csp_fetch_cft148.json");

fn recorded(section: &str) -> Vec<Value> {
    let file: Value = serde_json::from_str(RECORDED).expect("the recording");
    assert_eq!(file["chrome"], "148.0.7778.216");
    file[section].as_array().expect("a section").clone()
}

fn u(url: &str) -> Url {
    Url::parse(url).unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn csp(page: &str, headers: &[(&'static str, &str)]) -> Csp {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.append(*name, HeaderValue::from_bytes(value.as_bytes()).unwrap());
    }
    Csp::from_headers(&u(page), &map)
}

fn allows(csp: &Csp, directive: FetchDirective, url: &str, redirected: bool, element: &ElementFetch) -> bool {
    csp.check(directive, &u(url), redirected, element).is_ok()
}

fn report(wrong: Vec<String>, rows: usize) {
    assert!(wrong.is_empty(), "{} of {rows} answers differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_source_matches_the_urls_chrome_matches() {
    let urls = recorded("urls");
    let rows = recorded("match");
    assert!(rows.len() > 200 && urls.len() > 20);
    let mut wrong = Vec::new();
    for row in &rows {
        let (page, source, chrome) = (text(&row[0]), text(&row[1]), text(&row[2]));
        let policy = csp(page, &[("content-security-policy", &format!("connect-src {source}"))]);
        for (url, chrome) in urls.iter().zip(chrome.chars()) {
            let url = match text(url) {
                "blob:SELF" => format!("blob:{page}0-0-0"),
                url => url.to_string(),
            };
            let ours = allows(&policy, FetchDirective::Connect, &url, false, &ElementFetch::default());
            if ours != (chrome == '1') {
                wrong.push(format!("{page} connect-src {source}: {url}: ours {ours}"));
            }
        }
    }
    report(wrong, rows.len() * urls.len());
}

/// `frame-src` and `form-action` upgrade a scheme and a port together; `connect-src` does not need to.
#[test]
fn navigations_match_ports_as_chrome_does() {
    let file: Value = serde_json::from_str(include_str!("../../../docs/diagnostics/2026-12-23/csp_ports_cft148.json")).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let (urls, rows) = (file["urls"].as_array().unwrap(), file["rows"].as_array().unwrap());
    let ours = |page: &str, name: &str, sources: &str, url: &str, redirected| {
        let policy = csp(page, &[("content-security-policy", &format!("{name} {sources}"))]);
        match name {
            "connect-src" => allows(&policy, FetchDirective::Connect, url, redirected, &ElementFetch::default()),
            "frame-src" => allows(&policy, FetchDirective::Frame, url, redirected, &ElementFetch::default()),
            _ => policy.policies()[0].list(&[name]).unwrap().names(&u(url), redirected, &u(page), Ports::Paired),
        }
    };
    let mut wrong = Vec::new();
    for row in rows {
        let (name, page, source) = (text(&row[0]), text(&row[1]), text(&row[2]));
        for (url, chrome) in urls.iter().map(text).zip(text(&row[3]).chars()) {
            if ours(page, name, source, url, false) != (chrome == '1') {
                wrong.push(format!("{page} {name} {source}: {url}: Chrome {chrome}"));
            }
        }
    }
    for row in file["redirects"].as_array().unwrap() {
        let (name, source) = (text(&row[0]), text(&row[1]));
        if ours("http://page.test/", name, source, "https://a.test/x", true) == (row[2] == true) {
            wrong.push(format!("{name} {source}: redirected to https://a.test/x: Chrome refuses: {}", row[2]));
        }
    }
    assert_eq!(rows.len(), 276);
    report(wrong, rows.len() * urls.len());
}

#[test]
fn a_redirects_target_is_matched_without_its_path() {
    let rows = recorded("redirects");
    let mut wrong = Vec::new();
    for row in &rows {
        let (name, source, first) = (text(&row[0]), text(&row[1]), u(text(&row[2])));
        let refused = !row[3].as_array().expect("violations").is_empty();
        let directive = match name {
            "connect-src" => FetchDirective::Connect,
            "img-src" => FetchDirective::Img,
            _ => FetchDirective::ScriptElem,
        };
        let policy = csp("http://page.test/", &[("content-security-policy", &format!("{name} {source}"))]);
        let to = first.query_pairs().find(|(k, _)| k == "to").expect("a target").1.to_string();
        let none = ElementFetch::default();
        let ours = !allows(&policy, directive, first.as_str(), false, &none) || !allows(&policy, directive, &to, true, &none);
        if ours != refused {
            wrong.push(format!("{name} {source}: {first}: ours refuses: {ours}"));
        }
    }
    assert!(rows.len() >= 18);
    report(wrong, rows.len());
}

const HASH: &str = "sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=";
const OTHER: &str = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

#[test]
fn nonces_integrity_and_strict_dynamic_answer_as_in_chrome() {
    let rows = recorded("scripts");
    assert!(rows.len() > 300);
    let mut wrong = Vec::new();
    for row in &rows {
        let (name, list, kind, chrome) = (text(&row[0]), text(&row[1]), text(&row[2]), row[3] == 1);
        // `document.write` is a parser: its script is parser-inserted.
        let by_script = matches!(kind, "made" | "made-nonce" | "made-module" | "import()" | "worker");
        let element = ElementFetch {
            nonce: match kind {
                "nonce" | "nonce-module" | "nonce-link" | "made-nonce" => "n1",
                "wrong-nonce" => "n2",
                _ => "",
            }
            .into(),
            integrity: match kind {
                "integrity" | "integrity-link" => HASH.into(),
                "integrity-two" => format!("{HASH} {OTHER}"),
                "integrity-other" => OTHER.into(),
                _ => String::new(),
            },
            parser_inserted: !by_script,
            in_force: None,
        };
        let (directive, url) = match kind {
            "worker" => (FetchDirective::Worker, "http://page.test/s.js"),
            _ if kind.contains("link") => (FetchDirective::StyleElem, "http://a.test/s.css"),
            _ => (FetchDirective::ScriptElem, "http://a.test/s.js"),
        };
        let ours = allows(&csp("http://page.test/", &[("content-security-policy", &format!("{name} {list}"))]), directive, url, false, &element);
        if ours != chrome {
            wrong.push(format!("{name} {list}: {kind}: ours {ours}"));
        }
    }
    report(wrong, rows.len());
}

/// The rows whose policies are all in headers; the engine's tests run the ones with a `<meta>`.
#[test]
fn headers_are_parsed_as_in_chrome() {
    let rows: Vec<Value> = recorded("parse").into_iter().filter(|row| row[2] == "").collect();
    assert!(rows.len() >= 14);
    let mut wrong = Vec::new();
    for row in &rows {
        let mut headers = Vec::new();
        for (name, values) in row[1].as_object().expect("headers") {
            let name = match name.as_str() {
                "Content-Security-Policy" => "content-security-policy",
                "Content-Security-Policy-Report-Only" => "content-security-policy-report-only",
                _ => continue,
            };
            match values {
                Value::Array(values) => headers.extend(values.iter().map(|v| (name, text(v)))),
                value => headers.push((name, text(value))),
            }
        }
        let policy = csp("http://page.test/", &headers);
        let ours: Vec<u8> = ["http://a.test/p", "http://b.test/p"]
            .iter()
            .map(|url| allows(&policy, FetchDirective::Connect, url, false, &ElementFetch::default()) as u8)
            .collect();
        if serde_json::json!(ours) != row[3] {
            wrong.push(format!("{}: ours {ours:?}, Chrome {}", row[0], row[3]));
        }
    }
    report(wrong, rows.len());
}

/// The directive a request answers to: refused by each of its chain set to `'none'`, by no other.
#[test]
fn each_kind_of_request_answers_to_chromes_directives() {
    let rows = recorded("kinds");
    let kinds = [
        ("fetch", FetchDirective::Connect),
        ("img", FetchDirective::Img),
        ("video", FetchDirective::Media),
        ("font", FetchDirective::Font),
        ("style", FetchDirective::StyleElem),
        ("script", FetchDirective::ScriptElem),
        ("worker", FetchDirective::Worker),
        ("iframe", FetchDirective::Frame),
        ("object", FetchDirective::Object),
    ];
    let names = ["default-src", "script-src", "script-src-elem", "style-src", "style-src-elem", "child-src", "frame-src", "worker-src", "connect-src", "img-src", "media-src", "font-src", "object-src", "manifest-src"];
    let mut wrong = Vec::new();
    for (kind, directive) in kinds {
        for name in names {
            let chrome = rows
                .iter()
                .find(|row| row[0] == kind && row[1] == name)
                .is_some_and(|row| row[2].as_array().is_some_and(|v| v.iter().any(|v| text(v).starts_with(directive.name()))));
            let policy = csp("http://page.test/", &[("content-security-policy", &format!("{name} 'none'"))]);
            let ours = !allows(&policy, directive, "http://a.test/k", false, &ElementFetch::default());
            if ours != chrome {
                wrong.push(format!("{kind} under {name} 'none': ours refuses: {ours}"));
            }
        }
    }
    report(wrong, kinds.len() * names.len());
}

#[test]
fn markup_before_a_meta_is_not_held_to_it() {
    let policy = csp("http://page.test/", &[("content-security-policy", "script-src a.test b.test")]);
    policy.add_meta("script-src b.test; sandbox; frame-ancestors 'none'; report-uri /r");
    let check = |url: &str, in_force| {
        policy.check(FetchDirective::ScriptElem, &u(url), false, &ElementFetch { in_force, ..Default::default() }).is_ok()
    };
    assert!(check("http://a.test/", Some(1)));
    assert!(!check("http://a.test/", None));
    assert!(!check("http://c.test/", Some(1)));
    let names: Vec<String> = policy.policies()[1].directives.iter().map(|(n, _)| n.clone()).collect();
    assert_eq!(names, ["script-src"]);
}

#[test]
fn an_inherited_policy_is_a_copy() {
    let parent = csp("http://page.test/", &[("content-security-policy", "script-src 'self' a.test")]);
    let child = parent.inherited();
    parent.add_meta("script-src 'none'");
    let allowed = |csp: &Csp, url: &str| csp.check(FetchDirective::ScriptElem, &u(url), false, &ElementFetch::default()).is_ok();
    // `'self'` is still the creator's origin, and the creator's later policy is not the child's.
    assert!(allowed(&child, "http://page.test/s.js") && allowed(&child, "http://a.test/"));
    assert!(!allowed(&child, "http://b.test/"));
    child.add_meta("script-src a.test");
    assert!(!allowed(&child, "http://page.test/s.js") && allowed(&child, "http://a.test/"));
    assert_eq!((parent.len(), child.len()), (2, 2));
}

#[test]
fn frame_ancestors_is_every_enforced_policys_to_refuse() {
    let says = |headers: &[(&'static str, &str)], ancestors: &[&str]| {
        let ancestors: Vec<Option<Url>> = ancestors.iter().map(|a| Url::parse(a).ok()).collect();
        csp("http://page.test/", headers).frame_ancestors(&ancestors)
    };
    let (enforced, reported) = ("content-security-policy", "content-security-policy-report-only");
    assert_eq!(says(&[(enforced, "img-src 'none'"), (reported, "frame-ancestors 'none'")], &["http://a.test/"]), None);
    assert_eq!(says(&[(enforced, "frame-ancestors a.test")], &["http://a.test/deep/page?q"]), Some(true));
    assert_eq!(says(&[(enforced, "frame-ancestors a.test")], &["http://a.test/", "http://b.test/"]), Some(false));
    assert_eq!(says(&[(enforced, "frame-ancestors *, frame-ancestors b.test")], &["http://a.test/"]), Some(false));
    assert_eq!(says(&[(enforced, "frame-ancestors *")], &["opaque"]), Some(false));
}

mod loading {
    use super::*;
    use crate::{LoaderConfig, NetError, Request, ResourceLoader};
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn server() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(path("/go/there.js")).respond_with(ResponseTemplate::new(302).insert_header("location", "http://localhost:1/x.js")).mount(&server).await;
        Mock::given(path("/go/near.js")).respond_with(ResponseTemplate::new(302).insert_header("location", "/end.js")).mount(&server).await;
        let end = ResponseTemplate::new(200).insert_header("cache-control", "max-age=600").set_body_string("end");
        Mock::given(path("/end.js")).respond_with(end).mount(&server).await;
        server
    }

    fn script(server: &MockServer, at: &str, policy: &str) -> Request {
        let page = u(&server.uri());
        // No referrer: the cache keeps nothing a page of a private address asked for.
        let mut request = Request::get(page.join(at).unwrap()).destination(RequestDestination::Script).container(crate::Container::Document(Some(page.clone())));
        request.csp = Some(CspContext::new(Arc::new(csp(page.as_str(), &[("content-security-policy", policy)]))));
        request
    }

    fn run(test: impl std::future::Future<Output = ()>) {
        tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(test);
    }

    fn refused(result: Result<crate::Response, NetError>) -> bool {
        matches!(result, Err(NetError::Csp(Violation { directive: FetchDirective::ScriptElem })))
    }

    #[test]
    fn a_refused_request_is_not_sent() {
        run(async {
            let server = server().await;
            let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
            assert!(refused(loader.fetch(script(&server, "/end.js", "script-src a.test")).await));
            assert_eq!(server.received_requests().await.unwrap().len(), 0);
            // Nor answered from the cache, once it is there.
            loader.fetch(script(&server, "/end.js", "script-src 'self'")).await.unwrap();
            assert!(loader.fetch(script(&server, "/end.js", "script-src 'self'")).await.unwrap().from_cache);
            assert!(refused(loader.fetch(script(&server, "/end.js", "script-src a.test")).await));
        });
    }

    #[test]
    fn a_refused_redirect_is_not_followed() {
        run(async {
            let server = server().await;
            let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
            assert!(refused(loader.fetch(script(&server, "/go/there.js", "script-src 'self'")).await));
            // The redirect's own path is compared, its target's is not.
            let listed = format!("script-src {}/go/", server.uri());
            assert_eq!(loader.fetch(script(&server, "/go/near.js", &listed)).await.unwrap().bytes().await.unwrap(), "end");
        });
    }

    #[test]
    fn a_navigation_is_held_to_no_fetch_directive() {
        run(async {
            let server = server().await;
            let loader = ResourceLoader::new(LoaderConfig::default()).unwrap();
            let request = script(&server, "/end.js", "default-src 'none'").destination(RequestDestination::Document);
            assert!(loader.fetch(request).await.is_ok());
        });
    }
}
