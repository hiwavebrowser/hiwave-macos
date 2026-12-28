//! Real crashes: each runs this test binary again as a child that dies of one, and the next
//! "launch" (this process) reads the report.
#![cfg(target_os = "macos")]

use hiwave_crash::{Build, LogTail, Reports};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus};
use tracing_subscriber::prelude::*;

const HOW: &str = "HIWAVE_CRASH_TEST_HOW";
const DIR: &str = "HIWAVE_CRASH_TEST_DIR";
const SECRET: &str = "https://bank.example/account?token=hunter2";

fn crash(how: &str, dir: &Path) -> (ExitStatus, String) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture", "--test-threads", "1"])
        .env(HOW, how)
        .env(DIR, dir)
        .env("CRASH_TEST_SECRET", SECRET)
        .output()
        .unwrap();
    (out.status, String::from_utf8_lossy(&out.stderr).into_owned())
}

/// The one report the crash left.
fn report(dir: &Path) -> String {
    let reports = Reports::open(dir);
    assert!(reports.unnoticed(), "the next launch has something to say");
    let mut all = reports.read_all();
    assert_eq!(all.len(), 1, "one crash, one report: {all:#?}");
    let text = all.pop().unwrap();
    for leak in ["bank.example", "hunter2", "/Users/", "/home/"] {
        assert!(!text.contains(leak), "{leak} is in the report:\n{text}");
    }
    assert!(text.contains("9.8.7 (abc1234)"), "{text}");
    assert!(text.contains("Loading") && text.contains("status=404"), "the last log lines: {text}");
    text
}

#[test]
fn a_bad_memory_access_leaves_a_report_with_names_and_still_kills_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _) = crash("segv", dir.path());
    assert!(matches!(status.signal(), Some(libc::SIGSEGV | libc::SIGBUS)), "{status:?}");
    let text = report(dir.path());
    assert!(text.contains("a native crash, SIG"), "{text}");
    assert!(text.contains("bad_access") && text.contains("crash_child"), "{text}");
}

#[test]
fn a_stack_overflow_leaves_a_report_and_rusts_own_message() {
    let dir = tempfile::tempdir().unwrap();
    let (status, stderr) = crash("overflow", dir.path());
    assert!(status.signal().is_some(), "{status:?}");
    assert!(stderr.contains("has overflowed its stack"), "{stderr}");
    assert!(report(dir.path()).contains("recurse"), "the frames name the function");
}

#[test]
fn an_abort_leaves_a_report() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _) = crash("abort", dir.path());
    assert_eq!(status.signal(), Some(libc::SIGABRT));
    assert!(report(dir.path()).contains("SIGABRT"));
}

#[test]
fn a_signal_sent_from_outside_still_kills_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _) = crash("kill", dir.path());
    assert_eq!(status.signal(), Some(libc::SIGSEGV));
    report(dir.path());
}

#[test]
fn a_crash_can_end_in_an_exit_code_with_its_report_written() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _) = crash("segv_exit", dir.path());
    assert_eq!((status.code(), status.signal()), (Some(86), None));
    assert!(report(dir.path()).contains("bad_access"));
}

#[test]
fn a_panic_leaves_a_report_without_the_message_and_the_process_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _) = crash("panic", dir.path());
    assert!(status.success(), "a caught panic does not end the process");
    let text = report(dir.path());
    assert!(text.contains("tests/crashes.rs:"), "{text}");
    assert!(text.contains("panics_with_a_url"), "{text}");
    assert!(!text.contains("quit"), "{text}");
}

#[test]
fn the_same_panic_again_and_again_is_one_report() {
    let dir = tempfile::tempdir().unwrap();
    assert!(crash("panics", dir.path()).0.success());
    report(dir.path());
}

#[test]
fn a_panic_that_aborts_is_one_report_that_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _) = crash("panic_abort", dir.path());
    assert!(status.signal().is_some(), "{status:?}");
    assert!(report(dir.path()).contains("could not go on after this panic and quit"));
}

#[inline(never)]
fn bad_access() {
    let at = std::hint::black_box(0x10usize) as *mut u32;
    // SAFETY: none; this is the crash under test.
    unsafe { at.write_volatile(1) };
    std::hint::black_box(());
}

#[inline(never)]
#[allow(unconditional_recursion)]
fn recurse(n: u64) -> u64 {
    let pad = std::hint::black_box([n; 64]);
    recurse(n + 1) + pad[(n % 64) as usize]
}

#[inline(never)]
fn panics_with_a_url(url: &str) {
    panic!("cannot load {url}");
}

extern "C" fn cannot_unwind() {
    panics_with_a_url(&std::env::var("CRASH_TEST_SECRET").unwrap());
}

/// One crash, in the child process the tests above start; does nothing when run directly.
#[test]
fn crash_child() {
    let (Ok(how), Ok(dir)) = (std::env::var(HOW), std::env::var(DIR)) else { return };
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(LogTail)).unwrap();
    tracing_log::LogTracer::init().unwrap();
    hiwave_crash::install(Path::new(&dir), Build { version: "9.8.7", commit: Some("abc1234") });
    let secret = std::env::var("CRASH_TEST_SECRET").unwrap();
    tracing::info!(url = %secret, status = 404, "Loading {secret}");
    log::warn!("Loading {secret} again");
    match how.as_str() {
        "segv" => bad_access(),
        "segv_exit" => {
            hiwave_crash::end_crashes_with_exit(86);
            bad_access();
        }
        "overflow" => {
            std::hint::black_box(recurse(1));
        }
        "abort" => std::process::abort(),
        // SAFETY: sends this process a signal.
        "kill" => unsafe {
            libc::kill(libc::getpid(), libc::SIGSEGV);
            std::thread::sleep(std::time::Duration::from_secs(5));
        },
        "panic" => assert!(std::panic::catch_unwind(|| panics_with_a_url(&secret)).is_err()),
        "panics" => {
            for _ in 0..50 {
                assert!(std::panic::catch_unwind(|| panics_with_a_url(&secret)).is_err());
            }
        }
        "panic_abort" => cannot_unwind(),
        other => unreachable!("{other}"),
    }
}
