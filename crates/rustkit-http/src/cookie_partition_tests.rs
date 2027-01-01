//! Partitioned cookies against Chrome for Testing 148.0.7778.216 (tools/parity_oracle/cookie_partition_log.mjs).

use super::*;
use crate::CookieSite;
use http::Method;
use serde_json::Value;

const A: &str = "https://a.test/";
const B: &str = "https://b.test/b";
const C: &str = "https://c.test/";
const PARTITIONED: &str = "; Path=/; Secure; SameSite=None; Partitioned";

fn cases() -> Value {
    serde_json::from_str(include_str!("../../../tools/parity_oracle/cookie_partition_cases.json")).unwrap()
}

/// What a request to `to` reaches, made in the last of `documents`.
fn scope_to(to: &str, documents: &[&str]) -> CookieScope {
    let documents: Vec<Url> = documents.iter().map(|url| Url::parse(url).unwrap()).collect();
    // `data:` stands for a sandboxed document, whose origin is opaque.
    CookieSite::of_documents(documents.iter().map(Some)).scope(&Url::parse(to).unwrap(), &Method::GET)
}

/// The same for the document of a frame in the last of `holders`, sent there by `asker`.
fn scope_of_frame(holders: &[&str], asker: &str) -> CookieScope {
    let holders: Vec<Url> = holders.iter().map(|url| Url::parse(url).unwrap()).collect();
    CookieSite::of_frame(holders.iter().map(Some), Url::parse(asker).ok().as_ref()).scope(&Url::parse(B).unwrap(), &Method::GET)
}

fn place(name: &str) -> CookieScope {
    let top = |from: &str, method| CookieSite::Navigation { from: Url::parse(from).ok() }.scope(&Url::parse(B).unwrap(), &method);
    match name {
        "page b" => CookieSite::User.scope(&Url::parse(B).unwrap(), &Method::GET),
        "page b, from a link on a" => top(A, Method::GET),
        "page b, from a form POST on a" => top(A, Method::POST),
        "image in page b" => scope_to(B, &[B]),
        "image in page sub.b" => scope_to(B, &["https://sub.b.test/"]),
        "image in a srcdoc frame of page b" => scope_to(B, &[B, "about:srcdoc"]),
        "image in a sandboxed srcdoc frame of page b" => scope_to(B, &[B, "data:,"]),
        "image in page a" | "fetch in page a" | "WebSocket in page a" => scope_to(B, &[A]),
        "image in frame a in page b" => scope_to(B, &[B, A]),
        "image in frame b in page a" => scope_to(B, &[A, B]),
        "image in frame c in page a" => scope_to(B, &[A, C]),
        "image in frame b in frame a in page b" => scope_to(B, &[B, A, B]),
        "frame b in page b" | "sandboxed frame b in page b" | "page b sends its frame a to b" => scope_of_frame(&[B], B),
        "frame a in page b goes to b by itself" => scope_of_frame(&[B], A),
        "frame b in page a" | "sandboxed frame b in page a" | "frame b in page a, through a redirect by c" => scope_of_frame(&[A], A),
        "frame b in page sub.a" => scope_of_frame(&["https://sub.a.test/"], "https://sub.a.test/"),
        "frame b in page c" => scope_of_frame(&[C], C),
        "frame b in the http page a" => scope_of_frame(&["http://a.test/"], "http://a.test/"),
        "frame b in frame c in page a" => scope_of_frame(&[A, C], C),
        "frame b in frame a in page b" => scope_of_frame(&[B, A], A),
        other => panic!("{other}"),
    }
}

fn set(jar: &CookieJar, scope: &CookieScope, cookie: &str) {
    jar.set(&Url::parse(B).unwrap(), cookie, CookieSource::Http, scope.clone());
}

fn sent(jar: &CookieJar, scope: &CookieScope) -> String {
    jar.header_for(&Url::parse(B).unwrap(), false, scope.clone()).unwrap_or_default()
}

fn names(header: &str) -> Vec<&str> {
    header.split("; ").filter_map(|c| c.split('=').next()).filter(|name| !name.is_empty()).collect()
}

fn apart(name: &str) -> bool {
    place(name).apart()
}

/// Chrome puts a `Partitioned` cookie of a page's own in a partition too. Here the attribute changes nothing for those
/// places: they share the site's common cookies, and no other place sees them.
#[test]
fn a_cookie_is_seen_from_its_own_partition_only() {
    let cases = cases();
    let places: Vec<&str> = cases["places"].as_object().unwrap().keys().map(String::as_str).collect();
    assert!(places.iter().filter(|name| apart(name)).count() == 13 && places.len() > 20);
    let jar = CookieJar::new();
    for (n, name) in places.iter().enumerate() {
        set(&jar, &place(name), &format!("p{n}=1{PARTITIONED}"));
    }
    for name in &places {
        let header = sent(&jar, &place(name));
        let mut seen: Vec<&str> = names(&header).iter().map(|n| places[n[1..].parse::<usize>().unwrap()]).collect();
        seen.sort_unstable();
        let chrome = cases["places"][name].as_array().unwrap().iter().filter_map(Value::as_str);
        let expected: Vec<&str> = if apart(name) { chrome.filter(|n| apart(n)).collect() } else { places.iter().copied().filter(|n| !apart(n)).collect() };
        assert_eq!(seen, expected, "{name}");
    }
}

#[test]
fn a_partition_takes_what_another_sites_frame_may_set() {
    let cases = cases();
    for (attributes, by) in cases["attributes"].as_object().unwrap() {
        let jar = CookieJar::new();
        set(&jar, &place("frame b in page a"), &format!("x=1; Path=/{attributes}"));
        let mut expected = by["set by frame b in page a"].clone();
        // Ours and not Chrome's: a cookie without the attribute stays in the partition too.
        if attributes == "; Secure; SameSite=None" {
            expected = serde_json::json!(["frame b in page a"]);
        }
        let all = ["page b", "frame b in page a", "frame b in page c", "frame b in frame a in page b"];
        let seen: Vec<&str> = all.into_iter().filter(|p| !sent(&jar, &place(p)).is_empty()).collect();
        assert_eq!(serde_json::json!(seen), expected, "{attributes}");
    }
}

/// A page, its frames of its own site and what they load: nothing of theirs is partitioned, so the jar is as it was.
#[test]
fn a_page_without_another_sites_frame_has_no_partition() {
    let user = [CookieSite::User, CookieSite::Unstated, CookieSite::Navigation { from: None }, CookieSite::Navigation { from: Url::parse(A).ok() }];
    for to in [A, B] {
        let to = Url::parse(to).unwrap();
        for method in [Method::GET, Method::POST] {
            assert!(user.iter().all(|site| !site.scope(&to, &method).apart()));
        }
    }
    for documents in [&[B][..], &[B, B], &[B, "https://sub.b.test/"], &[B, "about:blank"], &[B, "about:srcdoc", B], &["data:,"], &["about:blank"], &["data:,", "about:srcdoc"]] {
        for to in [A, B, "http://b.test/"] {
            assert!(!scope_to(to, documents).apart(), "{to} in {documents:?}");
        }
    }
    assert!(!scope_of_frame(&[B, B], B).apart() && !scope_of_frame(&[B], A).apart());
    // The attribute is as if it were not there, for the page's file too.
    let told = |cookie: &str| {
        let (jar, told) = (CookieJar::new(), std::sync::Arc::new(Mutex::new(Vec::new())));
        let log = told.clone();
        jar.set_observer(Box::new(move |change| log.lock().unwrap().push(change)));
        set(&jar, &place("page b"), cookie);
        set(&jar, &place("image in page a"), cookie);
        let told = told.lock().unwrap().iter().map(|change| match change {
            CookieChange::Upsert(kept) => (CookieKey { name: kept.name.clone(), domain: kept.domain.clone(), path: kept.path.clone() }, kept.value.clone()),
            CookieChange::Remove(key) => (key.clone(), "removed".into()),
        }).collect::<Vec<_>>();
        (sent(&jar, &place("page b")), sent(&jar, &place("image in page a")), told)
    };
    let with = told(&format!("x=1; Max-Age=600{PARTITIONED}"));
    assert_eq!(with, told("x=1; Max-Age=600; Path=/; Secure; SameSite=None"));
    assert_eq!(with.2.len(), 2);
}

/// How many cookies named `prefix` and a number are sent, and the first and last of them.
fn kept(jar: &CookieJar, from: &str, prefix: &str) -> Value {
    let header = sent(jar, &place(from));
    let numbers: Vec<u32> = names(&header).iter().filter_map(|name| name.strip_prefix(prefix)?.parse().ok()).collect();
    serde_json::json!({ "count": numbers.len(), "first": numbers.iter().min(), "last": numbers.iter().max() })
}

#[test]
fn a_partition_keeps_its_newest_cookies() {
    let limits = &cases()["limits"];
    let jar = CookieJar::new();
    let fill = |jar: &CookieJar, from: &str, prefix: &str, total: u32, length: usize| {
        (0..total).for_each(|n| set(jar, &place(from), &format!("{prefix}{n}={}{PARTITIONED}", "v".repeat(length))));
    };
    for total in [170, 180, 190, 200] {
        fill(&jar, "frame b in page a", "n", total, 1);
        assert_eq!(kept(&jar, "frame b in page a", "n"), limits[format!("{total} small cookies in one partition")], "{total}");
    }
    fill(&jar, "frame b in page c", "n", 20, 1);
    assert_eq!(kept(&jar, "frame b in page c", "n"), limits["another partition of the same site, 20"]);
    assert_eq!(kept(&jar, "frame b in page a", "n"), limits["the first one after that"]);
    let jar = CookieJar::new();
    for total in [8, 10, 12, 20] {
        fill(&jar, "frame b in page a", "k", total, 1020);
        assert_eq!(kept(&jar, "frame b in page a", "k"), limits[format!("{total} cookies of about 1 KiB in one partition")], "{total}");
    }
}

#[test]
fn a_script_sees_its_documents_partition() {
    let jar = CookieJar::new();
    for (n, documents) in [&[B][..], &[A, B], &[B, B], &[B, A, B]].into_iter().enumerate() {
        jar.set(&Url::parse(B).unwrap(), &format!("s{n}=1{PARTITIONED}"), CookieSource::Script, scope_to(B, documents));
    }
    let reads = |documents: &[&str]| jar.header_for(&Url::parse(B).unwrap(), true, scope_to(B, documents)).unwrap();
    assert_eq!((reads(&[B]), reads(&[A, B])), ("s0=1; s2=1".to_string(), "s1=1".to_string()), "page b; frame b in page a");
    assert_eq!((reads(&[B, B]), reads(&[B, A, B])), ("s0=1; s2=1".to_string(), "s3=1".to_string()), "frame b in page b; frame b in frame a in page b");
    // Nor over what the server keeps to itself.
    let frame = place("frame b in page a");
    set(&jar, &frame, "h=1; Path=/; Secure; SameSite=None; HttpOnly");
    jar.set(&Url::parse(B).unwrap(), "h=2; Path=/; Secure; SameSite=None", CookieSource::Script, frame.clone());
    assert_eq!((reads(&[A, B]), sent(&jar, &frame)), ("s1=1".to_string(), "s1=1; h=1".to_string()));
}

/// Ours: an embed has the cookies of the page it is on, and no others of its site.
#[test]
fn another_sites_frame_is_apart_from_what_its_site_set_when_visited() {
    let (jar, page, frame) = (CookieJar::new(), place("page b"), place("frame b in page a"));
    set(&jar, &page, "account=1; Path=/; Secure; SameSite=None");
    assert_eq!(sent(&jar, &frame), "");
    set(&jar, &frame, "account=2; Path=/; Secure; SameSite=None");
    set(&jar, &frame, "lax=1; Path=/; Secure");
    assert_eq!((sent(&jar, &page), sent(&jar, &frame)), ("account=1".into(), "account=2".into()));
    assert_eq!(sent(&jar, &place("image in frame b in page a")), "account=2", "nor what the frame loads");
    assert_eq!(sent(&jar, &place("frame b in page c")), "");
    assert_eq!(sent(&jar, &place("image in page a")), "account=1", "a page's own loads are as they were");
}

#[test]
fn a_frame_in_a_page_without_a_site_has_no_cookies() {
    let jar = CookieJar::new();
    let framed = scope_to(B, &["data:,", B]);
    set(&jar, &place("page b"), "x=1; Path=/; Secure; SameSite=None");
    set(&jar, &framed, "y=1; Path=/; Secure; SameSite=None");
    assert!(framed.apart());
    assert_eq!((sent(&jar, &framed), sent(&jar, &place("page b"))), ("".into(), "x=1".into()));
}

/// "Clear browsing data", also while the saved cookies are still awaited.
#[test]
fn clearing_reaches_every_partition() {
    let jar = CookieJar::new();
    jar.await_saved();
    let everywhere = ["page b", "frame b in page a", "frame b in page c", "frame b in frame a in page b"];
    for name in everywhere {
        set(&jar, &place(name), "x=1; Path=/; Secure; SameSite=None; Max-Age=600");
        assert_eq!(sent(&jar, &place(name)), "x=1");
    }
    jar.clear();
    jar.restore_late(Vec::new(), Box::new(|_| {}));
    assert!(everywhere.iter().all(|name| sent(&jar, &place(name)).is_empty()));
}

/// Ours: an embed of many pages pushes out its own cookies, and never those of the sites visited.
#[test]
fn an_embed_has_a_limit_over_all_pages() {
    let jar = CookieJar::new();
    set(&jar, &place("page b"), "visited=1; Path=/; Secure; SameSite=None");
    let on = |n: usize| {
        let page = format!("https://page{n}.test/");
        scope_of_frame(&[page.as_str()], &page)
    };
    set(&jar, &place("frame b in page a"), &format!("first=1{PARTITIONED}"));
    jar.set(&Url::parse(C).unwrap(), &format!("other=1{PARTITIONED}"), CookieSource::Http, scope_to(C, &[A, C]));
    for n in 0..MAX_PARTITIONED_PER_SITE {
        set(&jar, &on(n), &format!("x=1{PARTITIONED}"));
    }
    assert_eq!(sent(&jar, &place("frame b in page a")), "", "the oldest is out");
    assert_eq!((sent(&jar, &on(0)), sent(&jar, &on(MAX_PARTITIONED_PER_SITE - 1))), ("x=1".into(), "x=1".into()));
    assert_eq!(sent(&jar, &place("page b")), "visited=1");
    assert_eq!(jar.header_for(&Url::parse(C).unwrap(), false, scope_to(C, &[A, C])).as_deref(), Some("other=1"), "another site's is not counted");
}

/// Until the file has a place for the page's site, none is told: it would come back as a cookie of every page.
#[test]
fn a_partitioned_cookie_is_not_told_to_the_owner() {
    let jar = CookieJar::new();
    let told = std::sync::Arc::new(Mutex::new(Vec::new()));
    let log = told.clone();
    jar.set_observer(Box::new(move |change| log.lock().unwrap().push(change)));
    let frame = place("frame b in page a");
    for cookie in ["x=1; Max-Age=600", "x=2; Max-Age=600", "x=; Max-Age=0", "y=1; Max-Age=600"] {
        set(&jar, &frame, &format!("{cookie}; Path=/; Secure; SameSite=None"));
    }
    assert_eq!(sent(&jar, &frame), "y=1");
    jar.clear();
    assert!(told.lock().unwrap().is_empty());
}
