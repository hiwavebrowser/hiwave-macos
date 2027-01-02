//! PROFILE-PERSISTENCE phase 1 (design: docs/design/PROFILE_PERSISTENCE.md,
//! #1841): what the jar tells its owner to keep on disk, and the jar it
//! rebuilds from that. A session cookie (no `Expires`, no `Max-Age`) is
//! never reported for writing, and replacing a persistent one with it
//! removes the kept row. Suite: `cargo test -p rustkit-http --lib`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use url::Url;

use crate::cookies::{CookieChange, CookieKey, PersistentCookie};
use crate::{CookieJar, CookieSource, SiteAccess};

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

/// A jar whose changes the test reads.
fn observed() -> (CookieJar, Arc<Mutex<Vec<CookieChange>>>) {
    let jar = CookieJar::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    jar.set_observer(Box::new(move |change| sink.lock().unwrap().push(change)));
    (jar, seen)
}

fn key(name: &str, domain: &str, path: &str) -> CookieKey {
    CookieKey { name: name.into(), domain: domain.into(), path: path.into() }
}

fn kept(name: &str, value: &str, expires: SystemTime, created: u64) -> PersistentCookie {
    PersistentCookie {
        name: name.into(),
        value: value.into(),
        domain: "example.com".into(),
        host_only: true,
        path: "/".into(),
        expires,
        secure: false,
        http_only: false,
        same_site: None,
        created,
    }
}

fn hour() -> SystemTime {
    SystemTime::now() + Duration::from_secs(3600)
}

#[test]
fn a_session_cookie_is_never_reported_and_a_persistent_one_is() {
    let (jar, seen) = observed();
    let u = url("https://example.com/");
    jar.set(&u, "session=1", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "kept=2; Max-Age=3600; Secure; HttpOnly", CookieSource::Http, SiteAccess::SameSite);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "{seen:?}");
    let CookieChange::Upsert(c) = &seen[0] else { panic!("{seen:?}") };
    assert_eq!((&c.name[..], &c.value[..], c.domain.as_str(), c.path.as_str()), (&b"kept"[..], &b"2"[..], "example.com", "/"));
    assert!(c.host_only && c.secure && c.http_only);
    assert!(c.expires > SystemTime::now() + Duration::from_secs(3500));
}

/// Privacy: a persistent cookie replaced by a session cookie of the same
/// name, domain and path loses its row; the session value is never
/// reported.
#[test]
fn a_persistent_cookie_replaced_by_a_session_one_is_removed() {
    let (jar, seen) = observed();
    let u = url("https://example.com/");
    jar.set(&u, "id=old; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "id=secret-session", CookieSource::Http, SiteAccess::SameSite);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[1], CookieChange::Remove(key("id", "example.com", "/")));
    assert!(!format!("{seen:?}").contains("secret-session"));
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("id=secret-session"));
}

#[test]
fn max_age_zero_and_a_past_expires_are_removals() {
    let (jar, seen) = observed();
    let u = url("https://example.com/");
    jar.set(&u, "a=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "b=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "a=; Max-Age=0", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "b=; Expires=Thu, 01 Jan 1970 00:00:00 GMT", CookieSource::Http, SiteAccess::SameSite);
    let seen = seen.lock().unwrap();
    assert_eq!(&seen[2..], [CookieChange::Remove(key("a", "example.com", "/")), CookieChange::Remove(key("b", "example.com", "/"))]);
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite), None);
}

/// A removal of a cookie the jar never had, or a session one, is not reported.
#[test]
fn removing_a_session_cookie_reports_nothing() {
    let (jar, seen) = observed();
    let u = url("https://example.com/");
    jar.set(&u, "s=1", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "s=; Max-Age=0", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "never=; Max-Age=0", CookieSource::Http, SiteAccess::SameSite);
    assert!(seen.lock().unwrap().is_empty(), "{:?}", seen.lock().unwrap());
}

#[test]
fn restore_brings_back_live_cookies_in_their_order_and_skips_expired_ones() {
    let (jar, seen) = observed();
    let u = url("https://example.com/");
    jar.restore(vec![
        kept("second", "2", hour(), 20),
        kept("gone", "x", SystemTime::now() - Duration::from_secs(1), 5),
        kept("first", "1", hour(), 10),
    ]);
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("first=1; second=2"));
    assert!(seen.lock().unwrap().is_empty(), "a restore is not a change to write back");
    // A cookie set after the restore comes after the restored ones.
    jar.set(&u, "third=3", CookieSource::Http, SiteAccess::SameSite);
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("first=1; second=2; third=3"));
}

/// A restored cookie that expires later is swept as a removal.
#[test]
fn an_expired_cookie_swept_out_is_a_removal() {
    let (jar, seen) = observed();
    let u = url("https://example.com/");
    jar.restore(vec![kept("brief", "1", SystemTime::now() + Duration::from_millis(300), 1)]);
    std::thread::sleep(Duration::from_millis(400));
    jar.set(&u, "other=1", CookieSource::Http, SiteAccess::SameSite);
    assert_eq!(*seen.lock().unwrap(), [CookieChange::Remove(key("brief", "example.com", "/"))]);
}

/// The 3,000 cap evicts the oldest; an evicted persistent cookie is a removal.
#[test]
fn eviction_past_the_cap_removes_the_evicted_rows() {
    let (jar, seen) = observed();
    for i in 0..3001 {
        let u = url(&format!("https://s{}.test/", i / 100));
        jar.set(&u, &format!("c{i}=1; Max-Age=3600"), CookieSource::Http, SiteAccess::SameSite);
    }
    let seen = seen.lock().unwrap();
    let removed: Vec<_> = seen.iter().filter(|c| matches!(c, CookieChange::Remove(_))).collect();
    assert_eq!(removed, [&CookieChange::Remove(key("c0", "s0.test", "/"))]);
}

/// A jar with no observer (every engine the tools build) reports to no one.
#[test]
fn a_jar_without_an_observer_still_works() {
    let jar = CookieJar::new();
    let u = url("https://example.com/");
    jar.set(&u, "a=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("a=1"));
}

/// #1844 R2: what the cap leaves out at restore is named, so the owner
/// deletes it rather than keep a row that never comes back.
#[test]
fn restore_names_what_the_cap_left_out() {
    let jar = CookieJar::new();
    let cookies = (0..3001u64)
        .map(|i| PersistentCookie { domain: format!("s{}.test", i / 100), ..kept(&format!("c{i}"), "1", hour(), i + 1) })
        .collect();
    assert_eq!(jar.restore(cookies), [key("c0", "s0.test", "/")]);
    assert_eq!(jar.restore(vec![kept("one", "1", hour(), 9000)]), [key("c1", "s0.test", "/")]);
}

/// CLEAR-DATA-COOKIES (R1 6302569261 on #1843): clearing the jar tells its
/// owner to drop every kept cookie, so none comes back on the next launch.
/// A session cookie was never kept, so it is not reported.
#[test]
fn clear_removes_every_persistent_cookie_from_the_owner() {
    let (jar, seen) = observed();
    let u = url("https://example.com/");
    jar.set(&u, "p=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "s=1", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&url("https://example.com/a/"), "q=1; Max-Age=3600; Path=/a", CookieSource::Http, SiteAccess::SameSite);
    seen.lock().unwrap().clear();
    jar.clear();
    let mut removed = seen.lock().unwrap().clone();
    removed.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    assert_eq!(
        removed,
        [CookieChange::Remove(key("p", "example.com", "/")), CookieChange::Remove(key("q", "example.com", "/a"))]
    );
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite), None);
}

/// A saved cookie whose name promises what it does not keep is left out, and its owner told to drop it.
#[test]
fn restore_leaves_out_a_name_whose_promise_is_not_kept() {
    let jar = CookieJar::new();
    let good = PersistentCookie { secure: true, ..kept("__Host-a", "1", hour(), 1) };
    let bad = PersistentCookie { host_only: false, ..good.clone() };
    let other = kept("plain", "1", hour(), 2);
    let nameless = kept("", "x=y", hour(), 3);
    assert_eq!(jar.restore(vec![bad, other.clone(), nameless]), [key("__Host-a", "example.com", "/")]);
    assert_eq!(jar.header_for(&url("https://example.com/"), false, SiteAccess::SameSite).as_deref(), Some("plain=1; x=y"), "nothing else is lost");
    assert!(jar.restore(vec![good, other]).is_empty());
    assert_eq!(jar.header_for(&url("https://example.com/"), false, SiteAccess::SameSite).as_deref(), Some("__Host-a=1; plain=1; x=y"));
}

/// The jar after a late restore of `saved`, and what its owner was told to change on disk.
fn restored_late(jar: &CookieJar, saved: Vec<PersistentCookie>) -> Vec<CookieChange> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    jar.restore_late(saved, Box::new(move |c| sink.lock().unwrap().push(c)));
    let changes = seen.lock().unwrap().clone();
    changes
}

/// COOKIE-LOCK: the saved cookies come after pages used the jar. What this run did wins; the rest
/// comes back.
#[test]
fn a_late_restore_keeps_what_this_run_set_and_deleted() {
    let jar = CookieJar::new();
    let u = url("https://example.com/");
    jar.await_saved();
    jar.set(&u, "login=new; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "out=; Max-Age=0", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&u, "now-session=1", CookieSource::Http, SiteAccess::SameSite);
    let saved = ["login", "out", "now-session", "theme"];
    let changes = restored_late(&jar, saved.iter().zip(5000..).map(|(n, i)| kept(n, "saved", hour(), i)).collect());
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("theme=saved; login=new; now-session=1"));
    for gone in ["login", "out", "now-session"] {
        assert!(changes.contains(&CookieChange::Remove(key(gone, "example.com", "/"))), "{gone}: {changes:?}");
    }
    let written: Vec<_> = changes.iter().filter_map(|c| match c { CookieChange::Upsert(c) => Some((&c.name[..], &c.value[..])), _ => None }).collect();
    assert_eq!(written, [(&b"login"[..], &b"new"[..])], "written after its old row is removed");
    assert!(matches!(changes.last(), Some(CookieChange::Upsert(_))));
}

/// COOKIE-LOCK: a script does not get to replace a saved `HttpOnly` cookie, nor plain http a
/// `Secure` one, by being early.
#[test]
fn a_late_restore_protects_http_only_and_secure_cookies() {
    let jar = CookieJar::new();
    jar.await_saved();
    jar.set(&url("https://example.com/"), "sid=script; Max-Age=3600", CookieSource::Script, SiteAccess::SameSite);
    jar.set(&url("http://example.com/"), "tok=plain; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    let mut sid = kept("sid", "saved", hour(), 1);
    sid.http_only = true;
    let mut tok = kept("tok", "saved", hour(), 2);
    tok.secure = true;
    let changes = restored_late(&jar, vec![sid, tok]);
    assert_eq!(jar.header_for(&url("https://example.com/"), false, SiteAccess::SameSite).as_deref(), Some("sid=saved; tok=saved"));
    assert_eq!(changes, [], "the file already matches");
}

/// COOKIE-LOCK: a late restore ends as if the saved cookie had been there from the start, whatever a server and a
/// script set or deleted over http and https meanwhile.
#[test]
fn a_late_restore_ends_as_an_early_one() {
    let writes: Vec<_> = ["http", "https"]
        .iter()
        .flat_map(|scheme| [CookieSource::Http, CookieSource::Script].map(|source| (*scheme, source)))
        .flat_map(|(scheme, source)| [false, true].map(|delete| (scheme, source, delete)))
        .collect();
    let mut different = Vec::new();
    for case in 0..4 * 8usize.pow(3) {
        let (secure, http_only) = (case & 1 != 0, case & 2 != 0);
        let steps = [case / 4 % 8, case / 32 % 8, case / 256].map(|i| writes[i]);
        let saved = PersistentCookie { secure, http_only, ..kept("a", "saved", hour(), 1) };
        let (early, late) = (CookieJar::new(), CookieJar::new());
        early.restore(vec![saved.clone()]);
        late.await_saved();
        for (i, (scheme, source, delete)) in steps.iter().enumerate() {
            let set = if *delete { "a=; Max-Age=0".to_string() } else { format!("a={i}; Max-Age=3600") };
            for jar in [&early, &late] {
                jar.set(&url(&format!("{scheme}://example.com/")), &set, *source, SiteAccess::SameSite);
            }
        }
        restored_late(&late, vec![saved]);
        let [early, late] = [early, late].map(|jar| jar.header_for(&url("https://example.com/"), false, SiteAccess::SameSite));
        if early != late {
            different.push(format!("secure {secure}, http_only {http_only}, {steps:?}: early {early:?}, late {late:?}"));
        }
    }
    assert!(different.is_empty(), "{} differ, the first: {:#?}", different.len(), &different[..different.len().min(5)]);
}

/// COOKIE-LOCK: clearing cookies before the saved ones could be read clears those too.
#[test]
fn a_clear_before_a_late_restore_leaves_no_saved_cookie() {
    let jar = CookieJar::new();
    let u = url("https://example.com/");
    jar.await_saved();
    jar.clear();
    jar.set(&u, "after=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    let changes = restored_late(&jar, vec![kept("old", "saved", hour(), 1)]);
    assert_eq!(jar.header_for(&u, false, SiteAccess::SameSite).as_deref(), Some("after=1"));
    assert_eq!(changes[0], CookieChange::Remove(key("old", "example.com", "/")));
    jar.set(&u, "later=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    assert_eq!(changes.len(), 2);
}

/// A cookie plain http set before the saved ones could be read does not stand beside a saved `Secure` one: not for
/// the parent domain, nor on a deeper path. A page over https, and another name, are not affected.
#[test]
fn a_late_restore_leaves_no_http_cookie_beside_a_secure_one() {
    let jar = CookieJar::new();
    jar.await_saved();
    let http = url("http://www.example.com/shop/");
    jar.set(&http, "tok=parent; Domain=example.com; Path=/; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&http, "tok=deeper; Path=/shop", CookieSource::Http, SiteAccess::SameSite);
    jar.set(&http, "other=1; Path=/", CookieSource::Http, SiteAccess::SameSite);
    let https = url("https://www.example.com/shop/");
    jar.set(&https, "sid=new; Domain=example.com; Path=/", CookieSource::Http, SiteAccess::SameSite);
    let secure = |name: &str| PersistentCookie { secure: true, domain: "www.example.com".into(), ..kept(name, "saved", hour(), 1) };
    let changes = restored_late(&jar, vec![secure("tok"), secure("sid")]);
    let sent = jar.header_for(&https, false, SiteAccess::SameSite).unwrap_or_default();
    let mut sent: Vec<&str> = sent.split("; ").collect();
    sent.sort();
    assert_eq!(sent, ["other=1", "sid=new", "sid=saved", "tok=saved"]);
    assert_eq!(changes, [], "none of it reaches the file");

    // One that has expired protects nothing.
    let jar = CookieJar::new();
    jar.await_saved();
    jar.set(&http, "tok=mine; Path=/shop", CookieSource::Http, SiteAccess::SameSite);
    restored_late(&jar, vec![PersistentCookie { expires: SystemTime::now() - Duration::from_secs(1), ..secure("tok") }]);
    assert_eq!(jar.header_for(&https, false, SiteAccess::SameSite).as_deref(), Some("tok=mine"));
}

/// A saved cookie whose name promises what it does not keep is left out of a late restore too.
#[test]
fn a_late_restore_leaves_out_a_name_whose_promise_is_not_kept() {
    let jar = CookieJar::new();
    jar.await_saved();
    let changes = restored_late(&jar, vec![kept("__Host-a", "1", hour(), 1), kept("plain", "1", hour(), 2)]);
    assert_eq!(jar.header_for(&url("https://example.com/"), false, SiteAccess::SameSite).as_deref(), Some("plain=1"));
    assert_eq!(changes, [CookieChange::Remove(key("__Host-a", "example.com", "/"))]);
}
