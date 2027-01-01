//! PROFILE-PERSISTENCE phase 1, cookies (design:
//! docs/design/PROFILE_PERSISTENCE.md, #1841). A profile directory keeps
//! the jar's persistent cookies, encrypted, across a restart; a session
//! cookie never reaches disk. Suite: `cargo test -p hiwave-profile`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rustkit_http::{CookieJar, CookieScope, CookieSite, CookieSource, SiteAccess};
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
    jar.set(&site(), header, CookieSource::Http, SiteAccess::SameSite);
}

/// One of 25 registrable sites: 3,001 cookies over them stay under the cap of 180 a site (cookies.rs).
fn one_of_many_sites(i: u64) -> String {
    format!("site{}.test", i % 25)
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

/// The rows on disk, read from a copy: an open profile holds the file's lock.
fn rows(dir: &Path) -> i64 {
    let copy = tempfile::tempdir().unwrap();
    for name in ["cookies.sqlite", "cookies.sqlite-wal"] {
        if dir.join(name).exists() {
            std::fs::copy(dir.join(name), copy.path().join(name)).unwrap();
        }
    }
    let conn = rusqlite::Connection::open(copy.path().join("cookies.sqlite")).unwrap();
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
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("keep=2"));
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
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite), None);
    assert_eq!(rows(dir.path()), 0, "the expired row was deleted at startup");
}

/// CLEAR-DATA-COOKIES (R1 6302569261 on #1843): clearing the jar deletes
/// the kept rows, so a restart restores nothing.
#[test]
fn a_clear_leaves_nothing_to_restore() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (jar, profile) = start(dir.path(), &key());
        set(&jar, "keep=1; Max-Age=3600");
        set(&jar, "sess=1");
        flush(&profile);
        assert_eq!(rows(dir.path()), 1);
        jar.clear();
        flush(&profile);
        assert_eq!(rows(dir.path()), 0, "the clear deleted the kept row");
    }
    let (jar, _profile) = start(dir.path(), &key());
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite), None);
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
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite), None);
}

#[test]
fn eviction_past_the_cap_deletes_the_evicted_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &key());
    for i in 0..3001 {
        let url = Url::parse(&format!("https://{}/", one_of_many_sites(i))).unwrap();
        jar.set(&url, &format!("c{i}=1; Max-Age=3600"), CookieSource::Http, SiteAccess::SameSite);
    }
    flush(&profile);
    assert_eq!(rows(dir.path()), 3000);
}

/// A site past its own cap of 180 keeps its 150 newest (Chrome 148), on disk too; another site keeps its cookie.
#[test]
fn eviction_past_the_cap_of_one_site_deletes_the_evicted_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &key());
    let other = Url::parse("https://other.test/").unwrap();
    jar.set(&other, "old=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    for i in 0..180 {
        set(&jar, &format!("c{i}=1; Max-Age=3600"));
    }
    flush(&profile);
    assert_eq!(rows(dir.path()), 181, "at the cap nothing goes");
    set(&jar, "c180=1; Max-Age=3600");
    flush(&profile);
    assert_eq!(rows(dir.path()), 151);
    let kept = jar.header_for(&site(), false, SiteAccess::SameSite).unwrap();
    let kept: Vec<&str> = kept.split("; ").collect();
    assert!(kept.contains(&"c31=1") && kept.contains(&"c180=1") && !kept.contains(&"c30=1"), "{kept:?}");
    assert_eq!(jar.header_for(&other, false, SiteAccess::SameSite).as_deref(), Some("old=1"));
}

/// No Keychain: nothing is written at all (no plaintext fallback), and the
/// jar works in memory.
#[test]
fn without_the_keychain_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &NoKeychain);
    assert!(profile.is_none());
    set(&jar, "keep=1; Max-Age=3600");
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("keep=1"));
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
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite), None);
    assert_eq!(rows(dir.path()), 0);
}

#[test]
fn a_corrupt_file_is_moved_aside_and_the_jar_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cookies.sqlite"), b"this is not a database, it is garbage of some length").unwrap();
    let (jar, profile) = start(dir.path(), &key());
    assert!(profile.is_some(), "a fresh file replaces the corrupt one");
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite), None);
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

/// #1844 R2: a file from a newer HiWave (schema 2) is not corrupt. An older
/// build leaves it exactly as it is, keeps cookies in memory for the run,
/// and moves nothing aside: running an older build must not wipe logins.
#[test]
fn a_newer_schema_leaves_the_file_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cookies.sqlite");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (2);
             CREATE TABLE cookies_v2 (anything BLOB);
             INSERT INTO cookies_v2 VALUES (x'0102');",
        )
        .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let (jar, profile) = start(dir.path(), &key());
    assert!(profile.is_none(), "nothing is kept this run");
    set(&jar, "keep=1; Max-Age=3600");
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("keep=1"), "the jar works in memory");
    assert_eq!(std::fs::read(&path).unwrap(), before, "the newer file is untouched");
    let names: Vec<String> =
        std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["cookies.sqlite"], "nothing moved aside or added");
}

/// #1844 R2: a file that cannot be opened (here a directory in its place,
/// standing for an I/O error) is not corrupt either: left alone.
#[test]
fn a_file_that_cannot_be_opened_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("cookies.sqlite")).unwrap();
    let (_jar, profile) = start(dir.path(), &key());
    assert!(profile.is_none());
    assert!(dir.path().join("cookies.sqlite").is_dir(), "left in place");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing moved aside");
}

/// #1844 R2 nit: a batch that fails to write makes the flush say so.
#[test]
fn a_failed_write_makes_the_flush_fail() {
    let dir = tempfile::tempdir().unwrap();
    saved_by_an_earlier_run(dir.path());
    rusqlite::Connection::open(dir.path().join("cookies.sqlite"))
        .unwrap()
        .execute_batch("CREATE TRIGGER refuse BEFORE INSERT ON cookies WHEN NEW.name = 'b' BEGIN SELECT RAISE(ABORT, 'no'); END;")
        .unwrap();
    let (jar, profile) = start(dir.path(), &key());
    set(&jar, "a=1; Max-Age=3600");
    flush(&profile);
    set(&jar, "b=1; Max-Age=3600");
    assert!(!profile.as_ref().unwrap().flush(FLUSH), "the write failed, so the flush did");
}

/// SameSite survives a restart, and a row written before it was kept reads as "not given", never as `None`.
#[test]
fn same_site_is_kept_across_a_restart() {
    use rustkit_http::SameSite;
    let dir = tempfile::tempdir().unwrap();
    {
        let (jar, profile) = start(dir.path(), &key());
        for (name, attribute) in [("s", "; SameSite=Strict"), ("l", "; samesite=LAX"), ("n", "; SameSite=None; Secure"), ("plain", ""), ("odd", "; SameSite=banana")] {
            set(&jar, &format!("{name}=1; Max-Age=3600{attribute}"));
        }
        flush(&profile);
    }
    let read = || {
        let mut store = crate::Store::open(dir.path(), &[7; 32]).unwrap();
        let mut all: Vec<_> = store.load().0.into_iter().map(|c| (c.name, c.same_site)).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    let kept = |name: &str, same_site| (name.to_string(), same_site);
    assert_eq!(
        read(),
        [kept("l", Some(SameSite::Lax)), kept("n", Some(SameSite::None)), kept("odd", None), kept("plain", None), kept("s", Some(SameSite::Strict))]
    );
    let file = rusqlite::Connection::open(dir.path().join("cookies.sqlite")).unwrap();
    file.execute("UPDATE cookies SET same_site = NULL WHERE name = 's'", []).unwrap();
    // The profile wants the file to itself.
    file.close().unwrap();
    assert_eq!(read()[4], kept("s", None));
}

/// #1844 R2 nit: rows past the jar's 3,000 cap at restore (the oldest) are
/// deleted from the file, not left to come back.
#[test]
fn rows_past_the_cap_at_restore_are_deleted() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut store = crate::Store::open(dir.path(), &[7; 32]).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(3600);
        let changes: Vec<_> = (0..3001u64)
            .map(|i| {
                rustkit_http::CookieChange::Upsert(rustkit_http::PersistentCookie {
                    name: format!("c{i}"),
                    value: "1".into(),
                    domain: one_of_many_sites(i),
                    host_only: true,
                    path: "/".into(),
                    expires: later,
                    secure: false,
                    http_only: false,
                    same_site: None,
                    created: i + 1,
                })
            })
            .collect();
        store.apply(&changes).unwrap();
    }
    assert_eq!(rows(dir.path()), 3001);
    let (jar, _profile) = start(dir.path(), &key());
    assert_eq!(rows(dir.path()), 3000, "the evicted row was deleted");
    let oldest = Url::parse(&format!("https://{}/", one_of_many_sites(0))).unwrap();
    let kept = jar.header_for(&oldest, false, SiteAccess::SameSite).unwrap();
    assert!(!kept.split("; ").any(|c| c == "c0=1"), "the oldest went: {kept}");
    assert!(kept.split("; ").any(|c| c == "c25=1"), "the site's next one stays: {kept}");
}

/// #1844 R2 nit: SQLite's side files are private too.
#[cfg(unix)]
#[test]
fn the_wal_file_is_private_and_there_is_no_shared_memory_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &key());
    set(&jar, "keep=1; Max-Age=3600");
    flush(&profile);
    let wal = std::fs::metadata(dir.path().join("cookies.sqlite-wal")).expect("the log");
    assert_eq!(wal.permissions().mode() & 0o777, 0o600);
    assert!(!dir.path().join("cookies.sqlite-shm").exists(), "one process only: nothing to share");
}

/// A profile with one saved cookie, closed again, as a previous run leaves it.
fn saved_by_an_earlier_run(dir: &Path) {
    let (jar, profile) = start(dir, &key());
    set(&jar, "keep=1; Max-Age=3600");
    flush(&profile);
    assert!(profile.unwrap().close(FLUSH));
}

/// R2 6449632789: with no key this run the saved cookies cannot be reached, so a clear must not
/// report them cleared.
#[test]
fn a_clear_when_the_key_was_refused_reports_the_saved_cookies() {
    let dir = tempfile::tempdir().unwrap();
    saved_by_an_earlier_run(dir.path());
    let jar = Arc::new(CookieJar::new());
    let why = CookieProfile::open(&jar, dir.path(), &NoKeychain).err().expect("no key").to_string();
    let error = crate::clear_saved(None, Some(&why), dir.path(), FLUSH).err().expect("still on disk");
    assert!(error.contains("key"), "{error}");
    assert_eq!(rows(dir.path()), 1, "left as it was");
}

#[test]
fn a_clear_when_the_file_would_not_open_reports_the_saved_cookies() {
    let dir = tempfile::tempdir().unwrap();
    saved_by_an_earlier_run(dir.path());
    rusqlite::Connection::open(dir.path().join("cookies.sqlite"))
        .unwrap()
        .execute_batch("INSERT INTO schema_version (version) VALUES (2)")
        .unwrap();
    let jar = Arc::new(CookieJar::new());
    let why = CookieProfile::open(&jar, dir.path(), &key()).err().expect("a newer schema").to_string();
    assert!(crate::clear_saved(None, Some(&why), dir.path(), FLUSH).is_err());
}

/// Keeping cookies is off and an earlier delete failed: the files are still there. A clear deletes
/// them now, and reports it when it cannot.
#[cfg(unix)]
#[test]
fn a_clear_after_a_failed_delete_deletes_the_files_or_reports_them() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    saved_by_an_earlier_run(dir.path());
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let blocked = crate::clear_saved(None, None, dir.path(), FLUSH);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(blocked.is_err(), "the file could not be deleted, so it is not cleared");
    crate::clear_saved(None, None, dir.path(), FLUSH).expect("deleted now");
    assert!(!dir.path().join("cookies.sqlite").exists());
}

/// The attached store confirms the clear: no row, no name in any byte of the files, and no damaged
/// copy moved aside earlier.
#[test]
fn a_clear_of_the_attached_store_leaves_no_saved_cookie_anywhere() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cookies.sqlite"), b"this is not a database, it is garbage of some length").unwrap();
    let (jar, profile) = start(dir.path(), &key());
    for n in 0..40 {
        set(&jar, &format!("SAVEDNAME{n}x=1; Max-Age=3600"));
    }
    flush(&profile);
    assert!(contains(&raw_bytes(dir.path()), "SAVEDNAME1"));
    jar.clear();
    crate::clear_saved(profile.as_ref(), None, dir.path(), FLUSH).expect("cleared");
    assert_eq!(rows(dir.path()), 0);
    assert!(!contains(&raw_bytes(dir.path()), "SAVEDNAME"), "a cookie name is still in the files");
    let names: Vec<String> =
        std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.starts_with("cookies.corrupt-")), "the damaged copy still holds cookies: {names:?}");
}

/// Turning cookies off: the files are deleted only after the writer has written everything and
/// closed the file. A writer that cannot finish leaves them, to be deleted at the next start.
#[test]
fn turning_off_keeps_the_files_until_the_writer_has_finished() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = start(dir.path(), &key());
    // More than the writer can finish in no time at all.
    for n in 0..2_000 {
        set(&jar, &format!("c{n}=1; Max-Age=3600"));
    }
    jar.set_observer(Box::new(|_| {}));
    let result = crate::turn_off(profile, dir.path(), Duration::ZERO);
    assert!(result.is_err(), "the writer was still writing");
    assert!(dir.path().join("cookies.sqlite").exists(), "deleted under the writer");

    // The writer finishes on its own and lets the file go.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let (jar, profile) = loop {
        let (jar, profile) = start(dir.path(), &key());
        if profile.is_some() {
            break (jar, profile);
        }
        assert!(std::time::Instant::now() < deadline, "the first writer never closed the file");
        std::thread::sleep(Duration::from_millis(20));
    };
    jar.set_observer(Box::new(|_| {}));
    crate::turn_off(profile, dir.path(), FLUSH).expect("the writer finished");
    assert!(!dir.path().join("cookies.sqlite").exists());
}

/// Every row of the closed file, its value opened: written twice, a file differs in the values' random nonces only.
fn saved(dir: &Path) -> Vec<rustkit_http::PersistentCookie> {
    let Ok(mut store) = crate::Store::open(dir, &key().key().unwrap()) else { panic!("the file opens") };
    let (mut rows, dropped) = store.load();
    assert_eq!(dropped, 0);
    rows.sort_by_key(|row| row.created);
    rows
}

/// A page's cookies and those of its own site's frames reach the file as they do without the page being known; those
/// of a frame with another site's document leave nothing in it.
#[test]
fn only_another_sites_frame_changes_what_the_file_gets() {
    let url = |url: &str| Url::parse(url).unwrap();
    let get = http::Method::GET;
    let scopes = |documents: &[&str]| {
        let documents: Vec<Url> = documents.iter().map(|d| url(d)).collect();
        CookieSite::of_documents(documents.iter().map(Some)).scope(&site(), &get)
    };
    let until = "; Path=/; Expires=Fri, 01 Jan 2100 00:00:00 GMT";
    let written = |scope: CookieScope, embed: Option<CookieScope>| {
        let dir = tempfile::tempdir().unwrap();
        let (jar, profile) = start(dir.path(), &key());
        for cookie in ["a=1", "b=2; Secure; SameSite=None; Partitioned", "c=3; HttpOnly", "a=4; SameSite=Strict"] {
            jar.set(&site(), &format!("{cookie}{until}"), CookieSource::Http, scope.clone());
            if let Some(embed) = &embed {
                jar.set(&site(), &format!("embedded=5{until}; Secure; SameSite=None"), CookieSource::Http, embed.clone());
            }
        }
        jar.set(&site(), "c=; Max-Age=0", CookieSource::Http, scope.clone());
        flush(&profile);
        jar.set_observer(Box::new(|_| {}));
        drop(profile);
        assert!(!contains(&raw_bytes(dir.path()), "embedded"));
        saved(dir.path())
    };
    let before = written(SiteAccess::SameSite.into(), None);
    assert_eq!(before.len(), 2, "{before:?}");
    let embed = scopes(&["https://other.test/", "https://example.com/"]);
    assert!(embed.apart());
    for page in [&["https://example.com/"][..], &["https://example.com/", "https://example.com/"], &["https://example.com/", "about:srcdoc"]] {
        assert_eq!(written(scopes(page), None), before, "{page:?}");
        assert_eq!(written(scopes(page), Some(embed.clone())), before, "{page:?}, beside an embed");
    }
}
