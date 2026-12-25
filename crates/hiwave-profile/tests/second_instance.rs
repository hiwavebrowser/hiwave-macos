//! Two HiWave processes on one profile: the second never writes, clears or deletes the first's
//! saved cookies, and says why.

use hiwave_profile::{CookieProfile, FixedKey, OpenFailure};
use rustkit_http::{CookieJar, CookieSource, SiteAccess};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

const DIR: &str = "SECOND_INSTANCE_DIR";
const WAIT: Duration = Duration::from_secs(5);

fn site() -> Url {
    Url::parse("https://example.com/").unwrap()
}

fn open(dir: &Path) -> (Arc<CookieJar>, Result<CookieProfile, OpenFailure>) {
    let jar = Arc::new(CookieJar::new());
    let profile = CookieProfile::open(&jar, dir, &FixedKey([7; 32]));
    (jar, profile)
}

/// Another process with the profile open and one cookie saved, until told to go.
struct First(Child);

impl First {
    fn start(dir: &Path) -> First {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "first_instance_child", "--nocapture", "--test-threads", "1"])
            .env(DIR, dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Kept open: libtest prints to it again when the child ends.
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("READY") {
            line.clear();
            assert_ne!(out.read_line(&mut line).unwrap(), 0, "the first instance did not start");
        }
        child.stdout = Some(out.into_inner());
        First(child)
    }

    fn quit(mut self) {
        self.0.stdin.take().unwrap().write_all(b"quit\n").unwrap();
        assert!(self.0.wait().unwrap().success());
    }

    fn crash(mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

/// A failed test leaves no child behind.
impl Drop for First {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_second_instance_leaves_the_firsts_cookies_alone() {
    let dir = tempfile::tempdir().unwrap();
    let first = First::start(dir.path());

    let (jar, second) = open(dir.path());
    let why = second.err().expect("the first instance has the file").to_string();
    assert!(why.contains("another HiWave"), "{why}");
    jar.set(&site(), "second=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("second=1"), "its cookies work in memory");

    first.quit();
    let (jar, profile) = open(dir.path());
    let profile = profile.expect("free once the first quit");
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("first=1"), "only the first instance's cookie was saved");
    assert!(profile.close(WAIT));
}

#[test]
fn the_second_instance_does_not_delete_the_file_under_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let first = First::start(dir.path());
    let error = hiwave_profile::turn_off(None, dir.path(), WAIT).expect_err("not deleted under the first");
    assert!(error.contains("another HiWave"), "{error}");
    hiwave_profile::clear_saved(None, None, dir.path(), WAIT).expect_err("nor cleared");
    assert!(dir.path().join("cookies.sqlite").exists());
    first.quit();
    hiwave_profile::delete_files(dir.path()).expect("free once the first quit");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// The second instance waits for the first in the background, as the app does after a quick quit
/// and reopen.
fn wait_for_the_file(jar: &Arc<CookieJar>, failure: OpenFailure) -> std::sync::mpsc::Receiver<Result<CookieProfile, String>> {
    let OpenFailure::InUse(waiting) = failure else { panic!("{failure}") };
    let (tx, rx) = std::sync::mpsc::channel();
    waiting.take_over_when_free(jar.clone(), Duration::from_millis(20), Default::default(), move |got| {
        let _ = tx.send(got);
    });
    rx
}

#[test]
fn the_file_is_taken_over_when_the_first_instance_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let first = First::start(dir.path());
    let (jar, second) = open(dir.path());
    let taken = wait_for_the_file(&jar, second.err().expect("in use"));
    jar.set(&site(), "second=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    std::thread::sleep(Duration::from_secs(1));
    assert!(taken.try_recv().is_err(), "the first instance still has it");
    first.quit();
    let profile = taken.recv_timeout(WAIT).expect("taken over").expect("usable");
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("first=1; second=1"), "signed in again");
    assert!(profile.close(WAIT));
    let (jar, _profile) = open(dir.path());
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("first=1; second=1"), "both were saved");
}

#[test]
fn a_first_instance_that_never_lets_go_is_waited_for_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let first = First::start(dir.path());
    let (jar, second) = open(dir.path());
    let taken = wait_for_the_file(&jar, second.err().expect("in use"));
    jar.set(&site(), "second=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    assert!(taken.recv_timeout(Duration::from_secs(2)).is_err());
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("second=1"), "works in memory meanwhile");
    drop(first);
}

#[test]
fn nothing_opens_the_file_while_it_is_being_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let (jar, profile) = open(dir.path());
    jar.set(&site(), "kept=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    assert!(profile.unwrap().close(WAIT));
    // Another copy is in the middle of its own open or delete.
    let busy = std::fs::File::open(dir.path()).unwrap();
    busy.lock().unwrap();
    hiwave_profile::delete_files(dir.path()).expect_err("waits its turn, then puts the delete off");
    assert!(matches!(open(dir.path()).1, Err(OpenFailure::InUse(_))));
    drop(busy);
    hiwave_profile::delete_files(dir.path()).expect("its turn");
}

#[test]
fn a_first_instance_that_was_killed_does_not_keep_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    First::start(dir.path()).crash();
    let (jar, profile) = open(dir.path());
    let _profile = profile.expect("the lock went with the process");
    assert_eq!(jar.header_for(&site(), false, SiteAccess::SameSite).as_deref(), Some("first=1"));
}

/// The first instance, in the child process the tests above start; does nothing when run directly.
#[test]
fn first_instance_child() {
    let Ok(dir) = std::env::var(DIR) else { return };
    let (jar, profile) = open(Path::new(&dir));
    let profile = profile.expect("profile");
    jar.set(&site(), "first=1; Max-Age=3600", CookieSource::Http, SiteAccess::SameSite);
    assert!(profile.flush(WAIT));
    println!("READY");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    assert!(profile.close(WAIT));
}
