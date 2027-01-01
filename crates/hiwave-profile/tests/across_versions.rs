//! One saved-cookies file, opened in turn by this HiWave and an earlier one: no login is lost going up or back.
//!
//! `one_step` is run by scripts/profile_across_versions.sh, which builds it into both versions and passes one
//! directory between them.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hiwave_profile::{CookieProfile, FixedKey};
use rustkit_http::{CookieJar, CookieSource, SiteAccess};
use url::Url;

const KEY: FixedKey = FixedKey([7; 32]);
const YEARS: &str = "; Max-Age=3153600000";

/// Site, name, attributes, and whether the name keeps its own rule (`__Host-` and the like).
const COOKIES: [(&str, &str, &str, bool); 13] = [
    ("https://example.com/", "sid", "; Path=/; Secure; HttpOnly", true),
    ("https://example.com/", "plain", "", true),
    ("https://example.com/", "strict", "; SameSite=Strict", true),
    ("https://example.com/", "lax", "; SameSite=Lax", true),
    ("https://example.com/", "none", "; SameSite=None; Secure", true),
    ("https://example.com/", "wide", "; Domain=example.com", true),
    ("https://example.com/", "__Host-good", "; Secure; Path=/", true),
    ("https://example.com/", "__Secure-good", "; Secure", true),
    ("https://example.com/", "__Host-bad", "; Path=/", false),
    ("https://example.com/", "__Secure-bad", "", false),
    ("https://example.com/", "__Http-bad", "; Secure", false),
    ("https://www.shop.co.uk/", "cart", "; Domain=shop.co.uk", true),
    ("http://127.0.0.1/", "local", "", true),
];

fn open(dir: &Path) -> (Arc<CookieJar>, CookieProfile) {
    let jar = Arc::new(CookieJar::new());
    let profile = CookieProfile::attach(&jar, dir, &KEY).expect("the file opens");
    (jar, profile)
}

fn set_all(dir: &Path, value: &str) {
    let (jar, profile) = open(dir);
    for (site, name, attributes, _) in COOKIES {
        let header = format!("{name}={value}{attributes}{YEARS}");
        jar.set(&Url::parse(site).unwrap(), &header, CookieSource::Http, SiteAccess::SameSite);
    }
    assert!(profile.flush(Duration::from_secs(10)), "written");
}

fn check(dir: &Path, value: &str, bad: bool) {
    check_with(dir, value, bad, "shop.co.uk");
}

/// What `dir`'s file gives a new run, against every cookie at `value`; `bad` ones too, or none of them. `shop` is the
/// site of `cart` in that file.
fn check_with(dir: &Path, value: &str, bad: bool, shop: &str) {
    let (jar, _profile) = open(dir);
    let mut got: Vec<String> = Vec::new();
    let named = |site: &str| site.replace("shop.co.uk", shop);
    for site in ["https://example.com/", "https://www.shop.co.uk/", "http://127.0.0.1/"].map(named) {
        let header = jar.header_for(&Url::parse(&site).unwrap(), false, SiteAccess::SameSite).unwrap_or_default();
        got.extend(header.split("; ").filter(|c| !c.is_empty()).map(|c| format!("{site} {c}")));
    }
    let mut want: Vec<String> =
        COOKIES.iter().filter(|c| c.3 || bad).map(|(site, name, ..)| format!("{} {name}={value}", named(site))).collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);
}

#[test]
#[ignore = "run by scripts/profile_across_versions.sh"]
fn one_step() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let (dir, value) = (var("ACROSS_DIR"), var("ACROSS_VALUE"));
    match var("ACROSS_STEP").as_str() {
        "set" => set_all(Path::new(&dir), &value),
        "check" => check(Path::new(&dir), &value, true),
        "check-without-bad" => check(Path::new(&dir), &value, false),
        other => panic!("no step {other}"),
    }
}

/// The file V1.7.0 wrote (its log not yet folded in) opens here with every login but the names that break their own rule.
#[test]
fn a_file_from_v1_7_0_keeps_its_cookies() {
    let dir = tempfile::tempdir().unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v1_7_0");
    for file in ["cookies.sqlite", "cookies.sqlite-wal"] {
        std::fs::copy(from.join(file), dir.path().join(file)).unwrap();
    }
    check(dir.path(), "1", false);
    check(dir.path(), "1", false);
}

/// The file V1.8.0 wrote, closed as it closes it.
#[test]
fn a_file_from_v1_8_0_keeps_its_cookies() {
    let dir = tempfile::tempdir().unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v1_8_0/cookies.sqlite");
    std::fs::copy(from, dir.path().join("cookies.sqlite")).unwrap();
    for _ in 0..2 {
        check_with(dir.path(), "1", false, "made-up-shop.co.uk");
    }
}
