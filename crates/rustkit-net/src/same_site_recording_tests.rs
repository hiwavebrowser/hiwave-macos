//! The jar's `SameSite` rules against Chrome 148's recording (tools/parity_oracle/samesite_log.mjs): each case is
//! who asks and how; what is sent, kept and read must be Chrome's. The two minutes are rustkit-http's own test, and
//! which caller states what is the engine's. Suite: `cargo test -p rustkit-net --lib`.

use http::Method;
use rustkit_http::{CookieJar, CookieSite, CookieSource, SiteAccess};
use url::Url;

const A: &str = "https://a.test/page";
const SUB: &str = "https://sub.b.test/page";
const B: &str = "https://b.test/page";
const PLAIN: &str = "http://b.test/page";
const OPAQUE: &str = "data:text/html,sandboxed";

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn page(from: &str) -> CookieSite {
    CookieSite::Navigation { from: Some(u(from)) }
}

fn documents(chain: &[&str]) -> CookieSite {
    let chain: Vec<Url> = chain.iter().map(|s| u(s)).collect();
    CookieSite::of_documents(chain.iter().map(Some))
}

fn frame(holders: &[&str], asker: &str) -> CookieSite {
    let holders: Vec<Url> = holders.iter().map(|s| u(s)).collect();
    CookieSite::of_frame(holders.iter().map(Some), Some(&u(asker)))
}

/// Who asks in a `sends` case, and the method of the hop that reaches b.test. `None`: not `SameSite`'s to say.
fn case(name: &str) -> Option<(CookieSite, Method)> {
    let get = |site| Some((site, Method::GET));
    let post = |site| Some((site, Method::POST));
    match name {
        "typed address" | "reload after a typed address" | "typed address that redirects here from another site"
        | "back by script from another site to a typed page" => get(CookieSite::User),
        "link, same site" | "location set by script, same site" | "window.open, same site" => get(page(SUB)),
        "link, same origin" | "link on our page through another site" | "reload by the page after a link from another site"
        | "link in a frame on another site to the top" => get(page(B)),
        "link, other site" | "link in a new tab, other site" | "link with noreferrer, other site"
        | "location set by script, other site" | "window.open, other site" | "form GET, other site" | "meta refresh, other site"
        | "opened window sent on by its opener, other site" | "link on another site through our site"
        | "reload after a link from another site" | "back to a page reached from another site"
        | "back by script from another site to a page reached from there" | "form POST on another site through a 303"
        | "link in another site's frame on our page to the top" => get(page(A)),
        "form POST, other site" | "form POST in a new tab, other site" | "form POST on another site through a 307"
        | "reload after a form POST from another site" => post(page(A)),
        "form POST, same site" => post(page(SUB)),
        "link from the http page of the same host" => get(page(PLAIN)),
        "form POST from the http page of the same host" => post(page(PLAIN)),
        "link on a sandboxed page of our own" => get(page(OPAQUE)),
        "link on a blob page of our own" => get(page("blob:https://b.test/1-2-3")),
        "image, same origin" | "image on our page through another site" | "fetch without a referrer, same origin"
        | "WebSocket, same origin" | "fetch in a worker, same origin" | "fetch in a shared worker, same origin" => get(documents(&[B])),
        "image, same site" | "fetch with credentials, same site" | "XHR with credentials, same site"
        | "EventSource with credentials, same site" | "WebSocket, same site" | "fetch in a worker, same site" => get(documents(&[SUB])),
        "sendBeacon, same site" => post(documents(&[SUB])),
        "sendBeacon, other site" => post(documents(&[A])),
        "image, other site" | "script element, other site" | "style sheet, other site" | "fetch with credentials, other site"
        | "image on another site through our site" | "fetch without a referrer, other site" | "fetch no-cors, other site"
        | "XHR with credentials, other site" | "EventSource with credentials, other site" | "WebSocket, other site"
        | "fetch in a worker, other site" => get(documents(&[A])),
        "image on the http page of the same host" => get(documents(&[PLAIN])),
        "image in a same-origin frame of another site page" | "fetch in a same-origin frame of another site page"
        | "WebSocket, same-origin frame of another site page" => get(documents(&[A, B])),
        "image in a frame of another site, page of ours" => get(documents(&[B, A])),
        "image in b in a in b" => get(documents(&[B, A, B])),
        "image, sandboxed page of our own" => get(documents(&[B, OPAQUE])),
        "frame, other site" => get(frame(&[A], A)),
        "frame, same site" => get(frame(&[SUB], SUB)),
        "frame b in a in b" => get(frame(&[B, A], A)),
        "link inside a frame, other site page" => get(frame(&[A], B)),
        "other site's frame on our page navigates itself here" | "our page sends another site's frame here" => get(frame(&[B], A)),
        "our page sends a frame inside another site's frame here" => get(frame(&[B, A], B)),
        // No request was made; the credentials mode sends none.
        "form POST inside a frame, other site page" | "fetch default credentials, same site" => None,
        other => panic!("a case with no rule: {other}"),
    }
}

fn set_all(jar: &CookieJar, source: CookieSource, access: SiteAccess) {
    let kinds = ["strict=1; SameSite=Strict", "lax=1; SameSite=Lax", "none=1; SameSite=None; Secure", "plain=1", "odd=1; SameSite=banana", "insecure=1; SameSite=None"];
    for kind in kinds {
        jar.set(&u(B), &format!("{kind}; Path=/"), source, access);
    }
}

fn names(jar: &CookieJar, script: bool, access: SiteAccess) -> Vec<String> {
    let header = jar.header_for(&u(B), script, access).unwrap_or_default();
    let mut names: Vec<String> = header.split("; ").filter_map(|c| c.split('=').next()).filter(|n| !n.is_empty()).map(str::to_string).collect();
    names.sort();
    names
}

#[test]
fn the_jar_sends_keeps_and_reads_what_chrome_does() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/samesite_cases.json")).unwrap();
    let of = |group: &str| -> Vec<(String, Vec<String>)> {
        let cases = recorded[group].as_object().unwrap().iter();
        cases.map(|(name, v)| (name.clone(), serde_json::from_value::<Option<Vec<String>>>(v.clone()).unwrap().unwrap_or_default())).collect()
    };
    let mut wrong = Vec::new();
    let mut check = |name: &str, chrome: &[String], ours: Vec<String>| {
        if ours != chrome {
            wrong.push(format!("{name}: Chrome {chrome:?}, ours {ours:?}"));
        }
    };
    let jar = CookieJar::new();
    set_all(&jar, CookieSource::Http, SiteAccess::SameSite);
    let mut judged = 0;
    for (name, chrome) in of("sends") {
        let Some((site, method)) = case(&name) else { continue };
        judged += 1;
        check(&name, &chrome, names(&jar, false, site.access(&u(B), &method)));
    }
    assert!(judged >= 71, "{judged} judged");
    for (name, chrome) in of("keeps") {
        let (site, method, source) = match name.as_str() {
            "top-level response" => (CookieSite::User, Method::GET, CookieSource::Http),
            "image on another site" => (documents(&[A]), Method::GET, CookieSource::Http),
            "image on our own site" => (documents(&[SUB]), Method::GET, CookieSource::Http),
            "frame on another site" => (frame(&[A], A), Method::GET, CookieSource::Http),
            "link from another site" => (page(A), Method::GET, CookieSource::Http),
            "form POST from another site" => (page(A), Method::POST, CookieSource::Http),
            "script in a frame on another site" => (documents(&[A, B]), Method::GET, CookieSource::Script),
            "script in the page" => (documents(&[B]), Method::GET, CookieSource::Script),
            other => panic!("a case with no rule: {other}"),
        };
        let jar = CookieJar::new();
        set_all(&jar, source, site.access(&u(B), &method));
        check(&name, &chrome, names(&jar, false, SiteAccess::SameSite));
    }
    for (name, chrome) in of("script_reads") {
        let site = match name.as_str() {
            "page" | "page reached from another site" => documents(&[B]),
            "frame on another site" => documents(&[A, B]),
            "frame b in a in b" => documents(&[B, A, B]),
            other => panic!("a case with no rule: {other}"),
        };
        check(&name, &chrome, names(&jar, true, site.script_access(&u(B))));
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
