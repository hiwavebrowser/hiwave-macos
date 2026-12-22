use super::*;
use crate::{CookieJar, CookieSource, SameSite};

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn page(from: &str) -> CookieSite {
    CookieSite::Navigation { from: Some(u(from)) }
}

fn documents(urls: &[&str]) -> CookieSite {
    let urls: Vec<Url> = urls.iter().map(|s| u(s)).collect();
    CookieSite::of_documents(urls.iter().map(Some))
}

const B: &str = "https://b.test/";

#[test]
fn a_request_that_does_not_say_who_asks_is_another_sites() {
    assert_eq!(CookieSite::default().access(&u(B), &Method::GET), SiteAccess::CrossSite);
    assert_eq!(crate::RedirectHooks::default().site, CookieSite::Unstated);
}

#[test]
fn a_top_level_load_by_who_started_it() {
    let get = |site: CookieSite| site.access(&u(B), &Method::GET);
    let post = |site: CookieSite| site.access(&u(B), &Method::POST);
    assert_eq!((get(CookieSite::User), post(CookieSite::User)), (SiteAccess::SameSite, SiteAccess::SameSite));
    for ours in ["https://b.test/x", "https://sub.b.test/", "blob:https://b.test/1-2"] {
        assert_eq!((get(page(ours)), post(page(ours))), (SiteAccess::SameSite, SiteAccess::SameSite), "{ours}");
    }
    // http and https are two sites; so are an opaque page and any other.
    for other in ["https://a.test/", "http://b.test/", "data:text/html,x", "about:blank"] {
        assert_eq!((get(page(other)), post(page(other))), (SiteAccess::Navigation, SiteAccess::UnsafeNavigation), "{other}");
    }
    assert_eq!(get(CookieSite::Navigation { from: None }), SiteAccess::Navigation);
    let nested = format!("{}https://b.test/1", "blob:".repeat(50_000));
    assert_eq!(get(page(&nested)), SiteAccess::Navigation, "a blob: in a blob: has no site");
}

#[test]
fn a_document_needs_every_document_above_it_to_be_ours() {
    let access = |chain: &[&str]| documents(chain).access(&u(B), &Method::GET);
    assert_eq!(access(&[B]), SiteAccess::SameSite);
    assert_eq!(access(&["https://sub.b.test/", B]), SiteAccess::SameSite);
    assert_eq!(access(&[B, "about:blank"]), SiteAccess::SameSite);
    for chain in [&["https://a.test/"][..], &["https://a.test/", B], &[B, "https://a.test/"], &[B, "https://a.test/", B], &[B, "data:text/html,x"], &["about:blank"], &[]] {
        assert_eq!(access(chain), SiteAccess::CrossSite, "{chain:?}");
    }
    assert_eq!(documents(&[B, "https://a.test/"]).top_page(), Some(&u(B)), "the page is known past another site's");
    assert_eq!(documents(&["data:text/html,x", B]).top_page(), None);
    assert_eq!(CookieSite::of_documents([Some(&u(B)), None]).access(&u(B), &Method::GET), SiteAccess::CrossSite);
}

#[test]
fn a_frames_document_needs_its_holders_and_its_asker_to_be_ours() {
    const A: &str = "https://a.test/";
    let access = |holders: &[&str], asker: Option<&str>| {
        let holders: Vec<Url> = holders.iter().map(|s| u(s)).collect();
        CookieSite::of_frame(holders.iter().map(Some), asker.map(u).as_ref()).access(&u(B), &Method::GET)
    };
    assert_eq!(access(&[B], Some(B)), SiteAccess::SameSite, "src on our page");
    assert_eq!(access(&[B], Some(A)), SiteAccess::CrossSite, "another site's frame on our page goes to our site");
    assert_eq!(access(&[B, A], Some(B)), SiteAccess::CrossSite, "our page sends a frame inside another site's");
    assert_eq!(access(&[A], Some(B)), SiteAccess::CrossSite, "our frame on another site's page");
    assert_eq!(access(&[B], Some("data:text/html,x")), SiteAccess::CrossSite, "an opaque asker");
    assert_eq!(access(&[B], None), SiteAccess::CrossSite, "an unknown asker");
}

fn kinds(jar: &CookieJar, url: &str, access: SiteAccess) {
    for c in ["strict=1; SameSite=Strict", "lax=1; SameSite=lax", "none=1; SameSite=None; Secure", "plain=1", "odd=1; SameSite=banana", "insecure=1; SameSite=None"] {
        jar.set(&u(url), c, CookieSource::Http, access);
    }
}

fn names(jar: &CookieJar, url: &str, access: SiteAccess) -> String {
    let header = jar.header_for(&u(url), false, access).unwrap_or_default();
    header.split("; ").filter_map(|c| c.split('=').next()).collect::<Vec<_>>().join(" ")
}

#[test]
fn each_kind_is_sent_as_its_access_allows() {
    let jar = CookieJar::new();
    kinds(&jar, B, SiteAccess::SameSite);
    assert_eq!(names(&jar, B, SiteAccess::SameSite), "strict lax none plain odd", "None without Secure is refused");
    assert_eq!(names(&jar, B, SiteAccess::Navigation), "lax none plain odd");
    assert_eq!(names(&jar, B, SiteAccess::UnsafeNavigation), "none plain odd", "new cookies without the attribute");
    assert_eq!(names(&jar, B, SiteAccess::CrossSite), "none");
}

#[test]
fn each_kind_is_kept_as_its_access_allows() {
    for (access, kept) in [(SiteAccess::Navigation, "strict lax none plain odd"), (SiteAccess::UnsafeNavigation, "strict lax none plain odd"), (SiteAccess::CrossSite, "none")] {
        let jar = CookieJar::new();
        kinds(&jar, B, access);
        assert_eq!(names(&jar, B, SiteAccess::SameSite), kept, "{access:?}");
    }
}

#[test]
fn a_restored_cookie_keeps_its_attribute_and_is_not_new() {
    let jar = CookieJar::new();
    let kept = |name: &str, same_site| crate::PersistentCookie {
        name: name.into(),
        value: "1".into(),
        domain: "b.test".into(),
        host_only: true,
        path: "/".into(),
        expires: std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
        secure: name == "none",
        http_only: false,
        same_site,
        created: 1,
    };
    let all = [("old", None), ("strict", Some(SameSite::Strict)), ("lax", Some(SameSite::Lax)), ("none", Some(SameSite::None)), ("bare", Some(SameSite::None))];
    jar.restore(all.into_iter().map(|(name, same_site)| kept(name, same_site)).collect());
    assert_eq!(names(&jar, B, SiteAccess::SameSite), "old strict lax none bare", "none is lost");
    assert_eq!(names(&jar, B, SiteAccess::Navigation), "old lax none bare");
    assert_eq!(names(&jar, B, SiteAccess::UnsafeNavigation), "none");
    assert_eq!(names(&jar, B, SiteAccess::CrossSite), "none", "None without Secure is not None");
}
