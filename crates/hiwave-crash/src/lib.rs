//! Crash reports, kept on this computer (docs/design/CRASH_REPORTS.md).
//!
//! - A panic hook writes a report when any thread panics.
//! - On macOS a signal handler writes one when the process dies of a native crash.
//! - [`LogTail`] keeps the last log lines for both.
//!
//! A report holds no page content and no URLs: log text and panic messages are kept only where
//! they are the program's own literals ([`redact`]). `HIWAVE_CRASH_REPORT_FULL=1` keeps them whole,
//! for a developer's own runs. Nothing here opens a network connection.

mod frames;
mod log_tail;
#[cfg(target_os = "macos")]
mod native;
mod redact;
mod store;
mod time;

pub use log_tail::LogTail;
pub use store::Reports;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// What a report says about the build.
#[derive(Debug, Clone, Copy)]
pub struct Build {
    pub version: &'static str,
    /// The commit, when the build knows it.
    pub commit: Option<&'static str>,
}

impl Build {
    fn label(&self) -> String {
        format!("{} ({})", self.version, self.commit.unwrap_or("no commit recorded"))
    }
}

/// A page that panics again and again must not fill the disk: this many reports per run.
const MAX_PER_RUN: usize = 10;

struct Installed {
    dir: PathBuf,
    build: Build,
    started: Instant,
    /// Where this run has panicked: one report per place.
    seen: Mutex<Vec<String>>,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();
static WRITTEN: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// This thread has a panic report.
    static PANICKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `HIWAVE_CRASH_REPORT_FULL=1`: messages and log text whole.
pub(crate) fn full() -> bool {
    static FULL: OnceLock<bool> = OnceLock::new();
    *FULL.get_or_init(|| std::env::var("HIWAVE_CRASH_REPORT_FULL").is_ok_and(|v| v == "1"))
}

/// For checks on a screen that others use: a native crash ends the process with exit code `code`
/// after its report, not with the signal, so the system shows no crash window of its own.
pub fn end_crashes_with_exit(code: i32) {
    #[cfg(target_os = "macos")]
    native::exit_with(code);
    #[cfg(not(target_os = "macos"))]
    let _ = code;
}

/// Write reports to `dir` from here on. Call once, early in `main`, after [`Reports::open`] has
/// finished the last run's. The panic hook that was there still runs, first.
pub fn install(dir: &Path, build: Build) {
    let _ = full();
    redact::warm_up();
    let installed = Installed { dir: dir.to_path_buf(), build, started: Instant::now(), seen: Mutex::new(Vec::new()) };
    if INSTALLED.set(installed).is_err() {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        on_panic(info);
    }));
    #[cfg(target_os = "macos")]
    native::install(dir, &build);
}

/// A panic's message without what it may quote from a page or a person, for any other log.
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    redact::panic_message(payload, false)
}

fn on_panic(info: &std::panic::PanicHookInfo<'_>) {
    let Some(installed) = INSTALLED.get() else { return };
    let at = info
        .location()
        .map(|l| format!("{}:{}:{}", redact::source_path(l.file()), l.line(), l.column()))
        .unwrap_or_else(|| "unknown".into());
    // The second panic of an abort ("panic in a function that cannot unwind"): the first has the story.
    if at.contains("core/src/panicking.rs") && PANICKED.get() {
        return;
    }
    {
        let mut seen = installed.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.contains(&at) || WRITTEN.load(Ordering::Relaxed) >= MAX_PER_RUN {
            return;
        }
        seen.push(at.clone());
        WRITTEN.fetch_add(1, Ordering::Relaxed);
    }
    let thread = std::thread::current();
    let message = redact::panic_message(info.payload(), full());
    let mut text = store::header("a panic (a bug in HiWave's own code)", &installed.build.label());
    text += &format!("Thread:     {}\n", redact::thread_name(thread.name().unwrap_or("unnamed")));
    text += &format!("Where:      {at}\n");
    text += &format!("Message:    {message}\n");
    text += &format!("Running for {} s\n", installed.started.elapsed().as_secs());
    text += &frames::image_lines();
    text += "\nBacktrace\n";
    text += &frames::here();
    text += "\nLast log lines\n";
    text += &log_tail::text();
    if let Some(path) = store::write(&installed.dir, "panic", &text) {
        PANICKED.set(true);
        #[cfg(target_os = "macos")]
        native::panic_reported(&path);
        #[cfg(not(target_os = "macos"))]
        let _ = path;
    }
}
