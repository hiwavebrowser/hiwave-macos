//! PROFILE-PERSISTENCE phase 1, cookies (design:
//! docs/design/PROFILE_PERSISTENCE.md, #1841). A profile directory keeps
//! the jar's persistent cookies, encrypted, across a restart; a session
//! cookie never reaches disk. Suite: `cargo test -p hiwave-profile`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rustkit_http::{CookieJar, CookieSource};
use url::Url;

use crate::{CookieProfile, FixedKey, KeySource};

const FLUSH: Duration = Duration::from_secs(5);

fn site() -> Url {
    Url::parse("https://example.com/").unwrap()
}

fn key() -> FixedKey {
    FixedKey([7; 32])
}

struct NoKeychain;

impl KeySource for NoKeychain {
    fn key(&self) -> Result<[u8; 32], String> {
        Err("the Keychain refused".into())
    }
}

/// A jar with the profile in `dir` attached, as the app starts.
fn start(dir: &Path, key: &dyn KeySource) -> (Arc<CookieJar>, Option<CookieProfile>) {
    let jar = Arc::new(CookieJar::new());
    let profile = CookieProfile::attach(&jar, dir, key);
    (jar, profile)
}

fn set(jar: &CookieJar, header: &str) {
    jar.set(&site(), header, CookieSource::Http);
}

fn flush(profile: &Option<CookieProfile>) {
    assert!(profile.as_ref().expect("profile").flush(FLUSH), "the writer did not flush");
}

/// Every byte under `dir`: the database, its WAL and anything else.
fn raw_bytes(dir: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            all.extend(std::fs::read(path).unwrap());
        }
    }
    all
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn rows(dir: &Path) -> i64 {
    let conn = rusqlite::Connection::open(dir.join("cookies.sqlite")).unwrap();
    conn.query_row("SELECT count(*) FROM cookies", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_session_cookie_never_reaches_disk_and_a_persistent_one_is_encrypted() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &key());
    set(&jar, "sess=SESSION-VALUE-1234");
    set(&jar, "keep=PERSISTENT-VALUE-5678; Max-Age=3600");
    flush(&profile);
    let bytes = raw_bytes(dir.path());
    assert!(!contains(&bytes, "SESSION-VALUE-1234"), "a session cookie reached disk");
    assert!(!contains(&bytes, "PERSISTENT-VALUE-5678"), "a cookie value is on disk in plaintext");
    assert_eq!(rows(dir.path()), 1);
}

#[test]
fn a_restart_sends_the_persistent_cookie_and_not_the_session_one() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (jar, profile) = start(dir.path(), &key());
        set(&jar, "sess=1");
        set(&jar, "keep=2; Max-Age=3600");
        flush(&profile);
    }
    let (jar, _profile) = start(dir.path(), &key());
    assert_eq!(jar.header_for(&site(), false).as_deref(), Some("keep=2"));
}

#[test]
fn an_expired_row_is_not_restored_and_max_age_zero_deletes_a_row() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (jar, profile) = start(dir.path(), &key());
        set(&jar, "brief=1; Max-Age=1");
        set(&jar, "gone=1; Max-Age=3600");
        set(&jar, "gone=; Max-Age=0");
        flush(&profile);
        assert_eq!(rows(dir.path()), 1, "Max-Age=0 deleted its row");
    }
    std::thread::sleep(Duration::from_millis(1100));
    let (jar, _profile) = start(dir.path(), &key());
    assert_eq!(jar.header_for(&site(), false), None);
    assert_eq!(rows(dir.path()), 0, "the expired row was deleted at startup");
}

/// Privacy: a persistent cookie replaced by a session cookie of the same
/// key leaves no row, so nothing comes back after a restart.
#[test]
fn a_persistent_cookie_replaced_by_a_session_one_leaves_no_row() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (jar, profile) = start(dir.path(), &key());
        set(&jar, "id=old; Max-Age=3600");
        set(&jar, "id=new");
        flush(&profile);
        assert_eq!(rows(dir.path()), 0);
    }
    let (jar, _profile) = start(dir.path(), &key());
    assert_eq!(jar.header_for(&site(), false), None);
}

#[test]
fn eviction_past_the_cap_deletes_the_evicted_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &key());
    for i in 0..3001 {
        set(&jar, &format!("c{i}=1; Max-Age=3600"));
    }
    flush(&profile);
    assert_eq!(rows(dir.path()), 3000);
}

/// No Keychain: nothing is written at all (no plaintext fallback), and the
/// jar works in memory.
#[test]
fn without_the_keychain_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &NoKeychain);
    assert!(profile.is_none());
    set(&jar, "keep=1; Max-Age=3600");
    assert_eq!(jar.header_for(&site(), false).as_deref(), Some("keep=1"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "the profile directory stays empty");
}

/// Another key cannot read the rows: they are not restored, and are dropped.
#[test]
fn rows_under_another_key_are_not_restored() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (jar, profile) = start(dir.path(), &key());
        set(&jar, "keep=1; Max-Age=3600");
        flush(&profile);
    }
    let (jar, _profile) = start(dir.path(), &FixedKey([9; 32]));
    assert_eq!(jar.header_for(&site(), false), None);
    assert_eq!(rows(dir.path()), 0);
}

#[test]
fn a_corrupt_file_is_moved_aside_and_the_jar_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cookies.sqlite"), b"this is not a database, it is garbage of some length").unwrap();
    let (jar, profile) = start(dir.path(), &key());
    assert!(profile.is_some(), "a fresh file replaces the corrupt one");
    assert_eq!(jar.header_for(&site(), false), None);
    let aside: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("cookies.corrupt-") && n.ends_with(".sqlite"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    set(&jar, "keep=1; Max-Age=3600");
    flush(&profile);
    assert_eq!(rows(dir.path()), 1);
}

#[cfg(unix)]
#[test]
fn the_directory_and_file_are_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("profile");
    let (jar, profile) = start(&dir, &key());
    set(&jar, "keep=1; Max-Age=3600");
    flush(&profile);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("cookies.sqlite")), 0o600);
}
