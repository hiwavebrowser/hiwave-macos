//! RustKit WebView adapter for HiWave macOS
//!
//! This module provides the RustKit engine as the default WebView backend for content rendering.
//! It wraps `rustkit_engine::Engine` and provides a WRY-like interface.


mod tab_history;

pub(crate) use tab_history::tab_closed;
use tab_history::{Entry, TabHistories};

use super::shield_adapter::create_shield_interceptor_for_view;
use super::webview::IWebContent;
use hiwave_core::{HiWaveError, HiWaveResult};
use rustkit_engine::{
    connect, content_thread_enabled, ContentThread, DialogAnswer, DialogReply, DialogRequest, EngineBuilder, EngineViewId, FrameCommit,
    LoadBy, LoadState, PageCmd, PageEndpoint, PageEvent, PageFailure, PageHandle, PageInput, WindowSurface,
};
use rustkit_viewhost::Bounds;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::window::Window;
use tao::rwh_06::HasWindowHandle;
use tokio::sync::oneshot;
use tracing::{debug, error, info, warn};
use url::Url;

/// Shortest gap between two turns of the live loop that a page's timers can
/// ask for (an animation loop asks for 16ms; a `setTimeout(f, 0)` chain
/// asks for none).
const MIN_LIVE_TURN: Duration = Duration::from_millis(4);

/// How soon the loop turns again while a page's XHR or `fetch` is out.
/// Nothing wakes the loop when that answer comes, so it looks. An inserted
/// script's fetch is not one of these: its completion posts `LiveTurn`.
const LIVE_REQUEST_POLL: Duration = Duration::from_millis(10);

/// A RustKit-based WebView that implements IWebContent.
///
/// With `HIWAVE_CONTENT_THREAD` unset, the window talks to the page through
/// a [`PageHandle`] and drains it on this thread. With the variable set,
/// the page is built on the content thread and this view only sends
/// commands, presents commits, and never waits for a load or a script.
///
/// # Thread Safety
///
/// This type is NOT Send or Sync. All operations must be performed on the main thread.
/// What the browser chrome has not been told yet about the page on
/// screen (CH2.E9): the committed URL (after any redirect), the title, and
/// load start and end. Taken by [`RustKitView::take_chrome_updates`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ChromeUpdates {
    /// The URL the page committed, when it changed. Only web and file
    /// URLs: a document the app loads itself (New Tab, about) keeps the
    /// address the app gave it.
    pub url: Option<String>,
    /// The document title, when it changed.
    pub title: Option<String>,
    /// A load started since the last take.
    pub started: bool,
    /// The load state now, when it changed: `Some(false)` once it ended.
    pub loading: Option<bool>,
    /// The URL of a load that completed since the last take (history).
    pub finished: Option<String>,
    /// The last load asked for has replaced the document, or ended without
    /// doing so: an address shown while it was pending is over.
    pub settled: bool,
    /// Where Back and Forward lead may have changed.
    pub history: bool,
}

/// PAGE-RECOVERY: what the view told its page thread that a new thread must
/// hear again, and what happened to the old ones.
#[derive(Default)]
struct Recovery {
    bounds: Cell<Option<Bounds>>,
    /// The app's own page in an app-owned view, loaded again after a failure.
    app_page: RefCell<Option<String>>,
    /// The page that failed: what Reload loads while its error page shows.
    failed_url: RefCell<Option<String>>,
    /// The page asked for, until it is on screen or its load has ended. `current_url` cannot say:
    /// a loading page reports the address of the document it has not replaced yet.
    asked_url: RefCell<Option<String>>,
    /// The latest restarts. A page that fails again and again is left alone.
    restarts: RefCell<Vec<Instant>>,
    /// An app-owned view was restarted: the app sends its state again.
    restarted: Cell<bool>,
}

/// This many restarts within [`RESTART_WINDOW`], then the view stays as it
/// is until the person loads something.
const RESTARTS_MAX: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(60);

/// The page shown in place of one that failed. `url` is the failed page's.
fn failed_page_html(failure: PageFailure, url: Option<&str>) -> String {
    let (title, text) = match failure {
        PageFailure::Crashed => (
            "This page stopped working",
            "Something went wrong in HiWave while it was showing this page. Your other tabs are not affected.",
        ),
        PageFailure::Hung => (
            "This page stopped responding",
            "HiWave closed it so that you can go on. Your other tabs are not affected.",
        ),
    };
    // Only what a page may open itself; anything else is reloaded from the toolbar.
    let reload = url
        .filter(|u| Url::parse(u).is_ok_and(|u| matches!(u.scheme(), "http" | "https")))
        .map(|u| {
            // A JSON string, with nothing in it that could end the script element.
            let target = serde_json::Value::from(u).to_string().replace('<', "\\u003c");
            format!(
                "<button id=\"reload\" autofocus>Reload</button><script>document.getElementById('reload')\
                 .addEventListener('click', function () {{ location.replace({target}); }});</script>"
            )
        })
        .unwrap_or_default();
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"UTF-8\"><title>{title}</title><style>\
         body{{margin:0;padding:96px 24px;background:#fff;color:#1f2937;font:16px -apple-system,sans-serif;text-align:center}}\
         h1{{font-size:24px;font-weight:600}}p{{max-width:480px;margin:16px auto 24px;line-height:1.5;color:#4b5563}}\
         button{{padding:8px 20px;border:1px solid #0891b2;border-radius:6px;background:#0891b2;color:#fff;font-size:14px}}\
         </style></head><body><h1>{title}</h1><p>{text}</p>{reload}</body></html>"
    )
}

pub struct RustKitView {
    /// Commands in, events out. Applied by [`Self::submit`] on this thread.
    /// `None` when the page runs on the content thread.
    handle: Option<PageHandle>,
    /// Owns the engine and applies the handle's commands. `None` on the
    /// content-thread path: that engine is constructed on the other thread.
    /// Shared with the load in progress ([`PendingLoad`]), which holds it
    /// mutably until the load ends; every other call finds it busy and
    /// does nothing meanwhile.
    endpoint: Option<Rc<RefCell<PageEndpoint>>>,
    /// The page, when `HIWAVE_CONTENT_THREAD` is set. The window does not
    /// join it.
    content: Option<ContentThread>,
    /// PAGE-RECOVERY: what a replacement for a failed page thread needs.
    recovery: Recovery,
    /// NSView, GPU surface and renderer. Created on this thread, and only
    /// when the page is on the content thread. The flag-off engine still
    /// owns its own presenter.
    surface: Option<RefCell<WindowSurface>>,
    /// Navigation the window has asked for. Older events are dropped.
    accepted_nav: Cell<u64>,
    /// A navigation the page decided on, harvested from events:
    /// url, replace, whether the user activated it, and the document's
    /// navigation id. `take_script_navigation` drops a copy whose id is
    /// older than [`Self::accepted_nav`]: harvest pulls the event out of
    /// the queue, so [`stale`] never sees it again.
    script_nav: RefCell<Option<(String, bool, bool, u64)>>,
    /// What asked for the navigation the last take returned, for the log
    /// (NAV-FORMS): `kind=... frames=...`, empty for the user's own.
    script_nav_initiator: RefCell<String>,
    /// The tabs the page asked to open, harvested on the content-thread path with the
    /// navigation id they came from, until taken (WINDOW-OPEN).
    open_requests: RefCell<Vec<(rustkit_engine::OpenRequest, u64)>>,
    /// WINDOW-CLOSE: the page asked to close its tab (the asking document's navigation id),
    /// harvested on the content-thread path until taken; and the tab rights last sent to the page.
    close_asked: Cell<Option<u64>>,
    close_rights: Cell<Option<rustkit_engine::CloseRights>>,
    /// The files the page asked to save, until taken.
    downloads: RefCell<Vec<rustkit_engine::PageDownload>>,
    /// The initiator of the navigation `script_nav` holds, until it is taken.
    harvested_initiator: RefCell<String>,
    /// Newest commit whose navigation is still the one on screen.
    latest_commit: RefCell<Option<FrameCommit>>,
    /// Dirty flag for the content-thread render path: true when a new commit
    /// arrived, the picture was emptied, or a previous present failed so
    /// `render()` avoids cloning `FrameCommit` and re-checking on idle wakes.
    needs_present: Cell<bool>,
    /// When the picture of a document the page has left is cleared, if its
    /// next one has not drawn by then ([`Self::clear_left_page`]).
    clear_at: Cell<Option<Instant>>,
    picture_hold: Cell<Duration>,
    window_scroll: RefCell<rustkit_engine::WindowScroll>,
    wheel_mark: Cell<Option<rustkit_engine::InputMark>>,
    /// The view's region when it is stacked over another view (CH3.A3b,
    /// the RustKit chrome over the page): `None` for every other view.
    region: RefCell<Option<rustkit_viewhost::FrameRegion>>,
    /// Drawn as a transparent surface (CH3.A3c): its region is a hit
    /// region only, so a frame with an open drop-down can make the whole
    /// view hit without covering the page (CH2.E6b).
    transparent: Cell<bool>,
    /// The view ID within the engine. `None` after [`PageCmd::Close`].
    view_id: Option<EngineViewId>,
    /// The app's tab whose page this view shows ([`Self::set_storage_tab`]).
    page_tab: Cell<Option<u64>>,
    /// The view was emptied for another tab and no page has come since: the
    /// earlier page's accessibility tree, sent late, is not kept.
    emptied: Cell<bool>,
    /// Current URL (cached).
    current_url: RefCell<Option<String>>,
    /// Current title (cached).
    current_title: RefCell<Option<String>>,
    /// What the chrome has not been told yet (CH2.E9).
    chrome_updates: RefCell<ChromeUpdates>,
    /// What the page posted on `window.ipc`, in order (CH2.E9).
    ipc_inbox: RefCell<Vec<String>>,
    /// What an internal page ([`Self::load_internal_page`]) posted, with
    /// its navigation id, in order.
    internal_reads: RefCell<Vec<(u64, String)>>,
    /// DIALOGS: the page's alert, confirm or prompt the window has not
    /// answered (content thread only: the page's script waits on it). One
    /// at a time: a newer one replaces it, and dropping the reply cancels.
    dialog: RefCell<Option<(DialogRequest, DialogReply)>>,
    /// CH3.A7: the app owns this view (its chrome, a panel), so the
    /// documents it loads with `load_html_internal` get the app bridge.
    /// A content view never does.
    app_owned: Cell<bool>,
    /// Device px per point the page was last told of.
    backing: Cell<f64>,
    /// What the page was last told about being shown ([`Self::set_page_visible`]).
    visible: RefCell<bool>,
    /// Loading state.
    loading: RefCell<bool>,
    /// Whether a page element held focus, as the content thread last
    /// reported it (`PageEvent::Focused`). With the page on its own thread,
    /// the window cannot ask and wait for the answer.
    page_focused: std::cell::Cell<bool>,
    /// Whether that focused element is a text field, from the page's last
    /// `PageEvent::TextFocused` (the editing chords go to the page only
    /// then).
    page_text_focused: std::cell::Cell<bool>,
    /// Counter for blocked requests (shared with shield).
    #[allow(dead_code)]
    blocked_counter: Option<Arc<AtomicU64>>,
    /// Where the tab on screen has been, and every other tab shown here.
    history: RefCell<TabHistories>,
    /// The view was asked to load a URL.
    navigated: Cell<bool>,
    /// The next `wry_load_url` replaces the current history entry instead
    /// of adding one: the page's script asked for a replace navigation
    /// (`take_script_navigation`).
    replace_next: Cell<bool>,
    /// The page clock: the instant the live loop has run the page's timers
    /// up to. Reset when a page finishes loading.
    live_clock: Cell<Instant>,
    /// The earliest the next live turn may start: the last one's end plus as
    /// long as it took, so the window gets its turn in between.
    next_turn_at: Cell<Option<Instant>>,
    /// Runtime the live loop's network turns block on. `None` if it could
    /// not be built: the page then gets no timers or late fetches, as before.
    live_runtime: Option<tokio::runtime::Runtime>,
    /// The content `NSView`. Kept outside the engine so a load can move the
    /// frame while `engine` is borrowed.
    host_view: isize,
    /// Set once Close has been asked. Later commands are dropped.
    closed: Cell<bool>,
    /// Where the page let a right press through (CH2.E4,
    /// `PageEvent::ContextMenu`): the browser's menu goes there. Taken by
    /// [`RustKitView::take_context_menu`].
    context_menu: Cell<Option<(f32, f32)>>,
    /// The load in progress, polled a slice at a time by the event loop
    /// ([`RustKitView::step_load`]).
    pending_load: RefCell<Option<PendingLoad>>,
    /// Bounds set while a load held the engine, applied when it ends.
    pending_bounds: Cell<Option<Bounds>>,
    /// A panel attached or detached while a load held the engine, asked
    /// again when it ends (#803 review (2)): the page never heard it, so
    /// it recorded nothing and nothing watched it.
    pending_attach: Cell<Option<bool>>,
    /// The view's Inspector and devtools counters, taken once at build:
    /// both live as long as the view, so a console read needs no borrow of
    /// the endpoint a load is holding.
    devtools_page: Option<(Arc<rustkit_engine::Inspector>, Arc<rustkit_engine::DevtoolsCounters>)>,
    /// CH3.A8: the page sends its accessibility tree (an assistive client
    /// asked the view within the listen window), and the newest one.
    accessibility_on: Cell<bool>,
    accessibility: RefCell<Option<Arc<rustkit_viewhost::AxSnapshot>>>,
    /// Events the flag-off page published, kept for the tests.
    #[cfg(test)]
    seen_events: RefCell<Vec<PageEvent>>,
}

/// A content load the event loop drives: `Engine::load_url` as a future on
/// the live runtime, polled for at most [`LOAD_SLICE`] per wake.
///
/// Until 2026-10-19 the load ran to its end inside tao's event handler
/// (`block_on`), and the window took no click, key or chrome message for
/// as long as the page's network and scripts took (20 s on ebay). A nested
/// run loop pumped from inside the load (#739 as split from #720) re-enters
/// tao's handler lock from `drawRect:` and still dispatches no `NSEvent`.
/// Returning to tao between slices does neither. M4 (#730) replaces this
/// with the page's own thread.
struct PendingLoad {
    future: std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>,
    /// Cancels the load without the engine (M3b): Stop, or a new load.
    canceller: Option<rustkit_engine::NavCanceller>,
    started: Instant,
}

/// The longest one poll of a pending load may wait on the network before
/// the event loop takes its next event. Script that runs inside the poll
/// is not cut by it; the script budgets bound that.
const LOAD_SLICE: Duration = Duration::from_millis(8);

/// How long the page before may stay on screen once the next one has replaced
/// it and has not drawn. Chrome 148 goes blank after about 4 s (3.8 s on the
/// same site, 4.2 s across sites, with a style sheet that took 9 s).
const PICTURE_HOLD: Duration = Duration::from_secs(4);

/// How long a load that was cancelled may take to unwind before it is
/// dropped where it stands.
const CANCEL_UNWIND: Duration = Duration::from_secs(2);

/// The longest the script of one turn after the load may run: the timer
/// callbacks and response handlers of one pass of the live loop, or the
/// listeners of one input event. Until 2026-10-12 there was no limit, and a
/// callback that did not end held the window for good.
///
/// It is per event, not per action: a click is `mousedown`, `mouseup` and
/// `click`, each with its own budget, and a resize has one of its own ahead
/// of the turn's.
///
/// 5 s is the figure the thread-ownership design recommends (its open
/// question 2); it is the owner's to set. It bounds the freeze and does not
/// remove it: the script still runs on the window's thread.
///
/// Since 2026-11-21 it is the turn's **allowance** only (how much script a
/// turn runs before it yields to rendering: frame pacing, unchanged). A
/// script still running is stopped at [`rustkit_engine::LIVE_SCRIPT_STOP_MS`]
/// (30 s, the owner's decision of that day; a Chrome-style "page unresponsive"
/// prompt is a later row), not here.
const LIVE_TURN_BUDGET_MS: u64 = 5_000;

/// The stress harness's variable for a longer budget (tools/stress/run.py,
/// which starts the app with it for a suite run and records it in the run's
/// `engine_flags`). Chrome has no such stop, and a benchmark's long
/// end-of-test computation used to die at 5 s (now the 30 s stop); a run
/// that wants to see what comes after it raises the budget, which raises the
/// stop with it, and its score says so.
///
/// It is honoured only together with the console log switch
/// ([`STRESS_MARKER_ENV`], which the harness always starts the app with and
/// a normal launch does not have), and only as a whole number of
/// milliseconds from 1 to five minutes. Otherwise the budget is
/// [`LIVE_TURN_BUDGET_MS`]: one stray variable changes nothing, and an app
/// started normally is unchanged.
const STRESS_TURN_BUDGET_ENV: &str = "HIWAVE_STRESS_TURN_BUDGET_MS";
const STRESS_TURN_BUDGET_MAX_MS: u64 = 300_000;
/// The harness's own marker on every app it starts: the console and
/// request log it reads the run from (`NET_LOG_ENV` in run.py).
const STRESS_MARKER_ENV: &str = "HIWAVE_CONSOLE_LOG";

/// The live turn's budget: `raw` is the budget variable's value and
/// `marker` the console log switch's, each if set.
fn live_turn_budget_ms(raw: Option<&str>, marker: Option<&str>) -> u64 {
    if !marker.is_some_and(|marker| !marker.is_empty() && marker != "0") {
        return LIVE_TURN_BUDGET_MS;
    }
    raw.filter(|raw| !raw.is_empty() && raw.len() <= 8 && raw.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|ms| (1..=STRESS_TURN_BUDGET_MAX_MS).contains(ms))
        .unwrap_or(LIVE_TURN_BUDGET_MS)
}

/// Subdirectory under `AppConfig::data_dir` where the browsing profile lives
/// (`~/Library/Application Support/hiwave/profile/`, PROFILE-PERSISTENCE #1841).
const PROFILE_SUBDIR: &str = "profile";
/// Bounded wait for the cookie profile writer thread on exit (#1844).
#[cfg(not(test))]
const COOKIE_FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

/// Whether this launch should attach the on-disk cookie profile.
/// Returns `false` when the user turned off `persist_cookies` in Settings, or
/// when running under an unattended test/benchmark harness (`HIWAVE_TEST_HOOKS`
/// or `HIWAVE_TEST_SIDEBAR` present, regardless of value — covering
/// `tools/real_window/driver.py`, `tools/stress/run.py`,
/// `tools/latency/lat14_session.py`, `scripts/gate/stages.py`, and
/// `scripts/hand-session.sh` in both debug and release builds) so harnesses stay
/// deterministic and never raise a macOS login-Keychain prompt (#1841, #2096).
fn should_attach_cookie_profile(
    persist_cookies: bool,
    test_hooks_env: Option<&str>,
    test_sidebar_env: Option<&str>,
) -> bool {
    persist_cookies && test_hooks_env.is_none() && test_sidebar_env.is_none()
}

/// [`should_attach_cookie_profile`] for this process; the real-window checks' own key allows it too.
#[cfg(not(test))]
fn attaches_cookie_profile(persist_cookies: bool) -> bool {
    let var = |name: &str| std::env::var(name).ok();
    (persist_cookies && test_cookie_key().is_some())
        || should_attach_cookie_profile(
            persist_cookies,
            var("HIWAVE_TEST_HOOKS").as_deref(),
            var("HIWAVE_TEST_SIDEBAR").as_deref(),
        )
}

/// Remove the on-disk cookie database, its SQLite sidecar files (`-wal`, `-shm`) and damaged
/// copies moved aside. False when one stayed.
#[cfg_attr(not(test), allow(dead_code))]
fn delete_cookie_profile_files(data_dir: &std::path::Path) -> bool {
    match hiwave_profile::delete_files(&data_dir.join(PROFILE_SUBDIR)) {
        Ok(()) => true,
        Err(e) => {
            warn!(error = %e, "profile: could not remove cookie file");
            false
        }
    }
}

/// The one cookie jar every content view's engine uses (MULTI-VIEW-TABS,
/// R2 on #1828): with an engine per tab, a jar per engine would keep a login
/// in its own tab and lose it on close or discard.
#[cfg(not(test))]
fn content_cookie_jar() -> Arc<rustkit_net::CookieJar> {
    static JAR: std::sync::OnceLock<Arc<rustkit_net::CookieJar>> = std::sync::OnceLock::new();
    Arc::clone(JAR.get_or_init(|| Arc::new(rustkit_net::CookieJar::new())))
}

/// Process-wide partitioned HTTP cache shared across content views/tabs (isolated in tests).
fn content_http_cache() -> Arc<rustkit_net::MemoryCache> {
    if cfg!(test) {
        return Arc::new(rustkit_net::MemoryCache::new());
    }
    static CACHE: std::sync::OnceLock<Arc<rustkit_net::MemoryCache>> = std::sync::OnceLock::new();
    Arc::clone(CACHE.get_or_init(|| Arc::new(rustkit_net::MemoryCache::new())))
}

/// Process-wide HTTP/2 + HTTP/1.1 connection pool and DNS cache shared across content views/tabs.
fn content_connection_pool() -> Arc<rustkit_net::ConnectionPool> {
    if cfg!(test) {
        return Arc::new(rustkit_net::ConnectionPool::new());
    }
    static POOL: std::sync::OnceLock<Arc<rustkit_net::ConnectionPool>> = std::sync::OnceLock::new();
    Arc::clone(POOL.get_or_init(|| Arc::new(rustkit_net::ConnectionPool::new())))
}

/// The process-lifetime persistent cookie profile attached to
/// [`content_cookie_jar`] (PROFILE-PERSISTENCE phase 1, #1844).
#[cfg(not(test))]
fn cookie_profile_slot() -> &'static std::sync::Mutex<Option<hiwave_profile::CookieProfile>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<hiwave_profile::CookieProfile>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

/// Why saved cookies exist that this run cannot reach: the profile would not open (no Keychain
/// key, a file that would not open) or a delete was put off. A clear then reports it.
#[cfg(not(test))]
static COOKIES_UNREACHABLE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(not(test))]
fn set_cookies_unreachable(why: Option<String>) {
    *COOKIES_UNREACHABLE.lock().unwrap_or_else(|e| e.into_inner()) = why;
}

/// COOKIE-LOCK: another HiWave has the saved cookies, most often one that is still closing. This is
/// the wait for it to let go.
#[cfg(not(test))]
#[derive(Default)]
struct CookieWait {
    /// Stops the wait under way, when there is one.
    stop: Option<Arc<AtomicBool>>,
    /// Told when a wait that had been shown to the user ended with the cookies taken over.
    shown: Option<Box<dyn FnOnce() + Send>>,
}

#[cfg(not(test))]
static COOKIE_WAIT: std::sync::Mutex<CookieWait> = std::sync::Mutex::new(CookieWait { stop: None, shown: None });
#[cfg(not(test))]
static COOKIE_WAIT_OVER: std::sync::Condvar = std::sync::Condvar::new();

#[cfg(not(test))]
fn cookie_wait() -> std::sync::MutexGuard<'static, CookieWait> {
    COOKIE_WAIT.lock().unwrap_or_else(|e| e.into_inner())
}

/// How often the file is tried while another HiWave has it.
#[cfg(not(test))]
const COOKIE_WAIT_PAUSE: Duration = Duration::from_millis(100);

/// Take the saved cookies over once the other HiWave lets go. Lock order: the slot, then the wait.
#[cfg(not(test))]
fn wait_for_cookie_profile(waiting: hiwave_profile::Waiting, data_dir: std::path::PathBuf) {
    let stop = Arc::new(AtomicBool::new(false));
    cookie_wait().stop = Some(stop.clone());
    let stopped = stop.clone();
    waiting.take_over_when_free(content_cookie_jar(), COOKIE_WAIT_PAUSE, stop, move |taken| {
        let mut slot = cookie_profile_slot().lock().unwrap_or_else(|e| e.into_inner());
        if stopped.load(Ordering::Acquire) {
            // Keeping cookies was turned off at this moment: its delete was put off to the next start.
            return;
        }
        let shown = {
            let mut wait = cookie_wait();
            wait.stop = None;
            wait.shown.take()
        };
        match taken {
            Ok(profile) => {
                *slot = Some(profile);
                set_cookies_unreachable(None);
                // That HiWave had the site data too, and let go of it before the cookies.
                let _ = apply_site_storage(&data_dir, true);
                if let Some(tell) = shown {
                    tell();
                }
            }
            Err(why) => {
                warn!(error = %why, "profile: saved cookies cannot be used this run");
                set_cookies_unreachable(Some(why));
            }
        }
        COOKIE_WAIT_OVER.notify_all();
    });
}

/// Run `then(true)` at once when no other HiWave has the saved cookies. Otherwise run it when they
/// are taken over, or `then(false)` after `limit`, on another thread; `freed` is then called if
/// they are taken over later. The first page waits for this, so that it is not shown signed out.
#[cfg(not(test))]
pub(crate) fn when_cookies_are_ready(
    limit: Duration,
    then: impl FnOnce(bool) + Send + 'static,
    freed: impl FnOnce() + Send + 'static,
) {
    if cookie_wait().stop.is_none() {
        return then(true);
    }
    std::thread::spawn(move || {
        let (mut wait, _) = COOKIE_WAIT_OVER
            .wait_timeout_while(cookie_wait(), limit, |wait| wait.stop.is_some())
            .unwrap_or_else(|e| e.into_inner());
        let ready = wait.stop.is_none();
        if !ready {
            wait.shown = Some(Box::new(freed));
        }
        drop(wait);
        then(ready);
    });
}

/// The real-window checks' own cookie key (`HIWAVE_TEST_COOKIE_KEY=1`), so that a check on a
/// throwaway profile can keep cookies without the login Keychain. Never in a shipped build.
#[cfg(not(test))]
fn test_cookie_key() -> Option<hiwave_profile::FixedKey> {
    let asked = cfg!(any(debug_assertions, feature = "test-hooks")) && std::env::var("HIWAVE_TEST_COOKIE_KEY").is_ok_and(|v| v == "1");
    asked.then_some(hiwave_profile::FixedKey([7; 32]))
}

/// Attach the profile to the shared jar, recording why when it cannot be. Answers what Settings
/// must tell the user then.
#[cfg(not(test))]
fn attach_cookie_profile(slot: &mut Option<hiwave_profile::CookieProfile>, data_dir: &std::path::Path) -> Option<String> {
    const IN_USE: &str = "Another HiWave window has the saved cookies. Cookies are kept in memory here until it closes.";
    if slot.is_some() {
        return None;
    }
    if cookie_wait().stop.is_some() {
        return Some(IN_USE.into());
    }
    let jar = content_cookie_jar();
    let dir = data_dir.join(PROFILE_SUBDIR);
    let opened = match test_cookie_key() {
        Some(key) => hiwave_profile::CookieProfile::open(&jar, &dir, &key),
        None => hiwave_profile::CookieProfile::open(&jar, &dir, &hiwave_profile::KeychainKey),
    };
    match opened {
        Ok(profile) => {
            *slot = Some(profile);
            set_cookies_unreachable(None);
            None
        }
        Err(failure) => {
            let why = failure.to_string();
            set_cookies_unreachable(Some(why.clone()));
            match failure {
                hiwave_profile::OpenFailure::InUse(waiting) => {
                    wait_for_cookie_profile(waiting, data_dir.to_path_buf());
                    Some(IN_USE.into())
                }
                hiwave_profile::OpenFailure::Other(_) => {
                    Some(format!("Cookies are kept in memory only until HiWave restarts ({why})."))
                }
            }
        }
    }
}

/// Whether the saved cookies and site data are taken over as soon as another HiWave lets go of them.
#[cfg(not(test))]
pub(crate) fn waits_for_profile() -> bool {
    cookie_wait().stop.is_some()
}

/// Give up the wait for another HiWave's cookie file, if one is under way. Call with the slot held.
#[cfg(not(test))]
fn stop_cookie_wait() {
    let mut wait = cookie_wait();
    wait.shown = None;
    if let Some(stop) = wait.stop.take() {
        stop.store(true, Ordering::Release);
    }
    COOKIE_WAIT_OVER.notify_all();
}

/// Keeping cookies is off: stop the writer and delete the files once it has finished. Answers
/// the notice for Settings when the delete is put off to the next start.
#[cfg(not(test))]
fn turn_off_cookie_profile(data_dir: &std::path::Path) -> Option<String> {
    let profile = {
        let mut slot = cookie_profile_slot().lock().unwrap_or_else(|e| e.into_inner());
        stop_cookie_wait();
        content_cookie_jar().set_observer(Box::new(|_| {}));
        slot.take()
    };
    match hiwave_profile::turn_off(profile, &data_dir.join(PROFILE_SUBDIR), COOKIE_FLUSH_TIMEOUT) {
        Ok(()) => {
            set_cookies_unreachable(None);
            None
        }
        Err(why) => {
            warn!(error = %why, "profile: saved cookies stay until the next start");
            set_cookies_unreachable(Some(format!("{why}; they will be deleted the next time HiWave starts")));
            Some(format!("Saved cookies will be deleted the next time HiWave starts ({why})."))
        }
    }
}

/// Attach `hiwave-profile` to the shared content cookie jar before the first
/// content engine is created, restoring persistent cookies from
/// `<data_dir>/profile/cookies.sqlite` and streaming changes to the writer
/// thread. If `persist_cookies` is false (Settings toggle), skips attach and
/// deletes any stored cookie file; if running under an unattended test/bench
/// harness, leaves cookies memory-only without touching the Keychain or disk.
#[cfg(not(test))]
pub(crate) fn init_cookie_profile(data_dir: &std::path::Path, persist_cookies: bool) {
    let test_hooks = std::env::var("HIWAVE_TEST_HOOKS").ok();
    let test_sidebar = std::env::var("HIWAVE_TEST_SIDEBAR").ok();
    let _ = apply_site_storage(data_dir, persist_cookies);
    if !persist_cookies {
        if test_hooks.is_none() && test_sidebar.is_none() {
            let _ = turn_off_cookie_profile(data_dir);
        }
        return;
    }
    if !attaches_cookie_profile(persist_cookies) {
        return;
    }
    let mut slot = cookie_profile_slot().lock().unwrap_or_else(|e| e.into_inner());
    let _ = attach_cookie_profile(&mut slot, data_dir);
}

/// Apply a runtime change to the Settings `persist_cookies` toggle: turning it
/// off detaches the writer and removes stored cookie files from disk; turning
/// it back on re-attaches the profile (when not in an unattended harness).
/// Answers what Settings must tell the user when that did not fully happen.
#[cfg(not(test))]
pub(crate) fn set_cookie_persistence_enabled(data_dir: &std::path::Path, persist_cookies: bool) -> Option<String> {
    let test_hooks = std::env::var("HIWAVE_TEST_HOOKS").ok();
    let test_sidebar = std::env::var("HIWAVE_TEST_SIDEBAR").ok();
    let notice = {
        // The wait for another HiWave's files ends first: it must not open what is turned off here.
        let _slot = (!persist_cookies).then(|| cookie_profile_slot().lock().unwrap_or_else(|e| e.into_inner()));
        if !persist_cookies {
            stop_cookie_wait();
        }
        apply_site_storage(data_dir, persist_cookies)
    };
    if persist_cookies {
        if attaches_cookie_profile(true) {
            let mut slot = cookie_profile_slot().lock().unwrap_or_else(|e| e.into_inner());
            return join_notices(notice, attach_cookie_profile(&mut slot, data_dir));
        }
        return notice;
    }
    if test_hooks.is_some() || test_sidebar.is_some() {
        return notice;
    }
    join_notices(notice, turn_off_cookie_profile(data_dir))
}

#[cfg(not(test))]
fn join_notices(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    }
}

/// SITE-STORAGE: where `localStorage` is kept, in the profile directory.
#[cfg(not(test))]
const SITE_STORAGE_SUBDIR: &str = "site-storage";

/// SITE-STORAGE: site data follows the cookie setting ("Keep cookies and site data"). On, and not
/// under an unattended harness: `localStorage` is kept in `<data_dir>/profile/site-storage`.
/// Off: memory only, and the saved files are deleted (the user asked) once nothing has them open.
/// Answers what the user must be told when that did not happen as asked: storage kept in memory
/// only, or a delete put off to the next start (each start with the setting off tries again).
#[cfg(not(test))]
fn apply_site_storage(data_dir: &std::path::Path, persist: bool) -> Option<String> {
    let harness = std::env::var("HIWAVE_TEST_HOOKS").is_ok() || std::env::var("HIWAVE_TEST_SIDEBAR").is_ok();
    let dir = data_dir.join(PROFILE_SUBDIR).join(SITE_STORAGE_SUBDIR);
    if persist && !harness {
        if let Err(error) = rustkit_engine::set_site_storage_dir(Some(&dir)) {
            warn!(%error, "site storage: localStorage stays in memory this run");
            return Some(format!("Site data is kept in memory only until HiWave restarts ({error})."));
        }
        return None;
    }
    let deferred = "Saved site data will be deleted the next time HiWave starts";
    if let Err(error) = rustkit_engine::set_site_storage_dir(None) {
        // Still open: deleting the files under the writer could leave a damaged copy behind.
        warn!(%error, "site storage: the saved file stays until the next start");
        return Some(format!("{deferred} ({error})."));
    }
    if persist || harness {
        return None;
    }
    match rustkit_engine::delete_site_storage(&dir) {
        Ok(()) => None,
        Err(error) => {
            warn!(%error, "site storage: the saved files stay until the next start");
            Some(format!("{deferred} ({error})."))
        }
    }
}

/// "Clear browsing data" for cookies: empty the jar every tab shares, then delete the saved ones.
/// Reported cleared only once the store on disk confirms it (`hiwave_profile::clear_saved`).
#[cfg(not(test))]
pub(crate) fn clear_saved_cookies(data_dir: &std::path::Path) -> Result<(), String> {
    content_cookie_jar().clear();
    content_http_cache().clear();
    if std::env::var("HIWAVE_TEST_HOOKS").is_ok() || std::env::var("HIWAVE_TEST_SIDEBAR").is_ok() {
        // An unattended harness keeps cookies in memory only and never touches the profile.
        return Ok(());
    }
    let slot = cookie_profile_slot().lock().unwrap_or_else(|e| e.into_inner());
    let unreachable = COOKIES_UNREACHABLE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let result = hiwave_profile::clear_saved(slot.as_ref(), unreachable.as_deref(), &data_dir.join(PROFILE_SUBDIR), COOKIE_FLUSH_TIMEOUT);
    if result.is_ok() && slot.is_none() {
        set_cookies_unreachable(None);
    }
    result
}

/// Before the process exits: write what is pending and close the cookie file, so that a HiWave
/// started right away finds it free. Bounded to [`COOKIE_FLUSH_TIMEOUT`]. The second call, on
/// `Event::LoopDestroyed` after the main window's `CloseRequested`, finds nothing left to do.
#[cfg(not(test))]
pub(crate) fn close_profile_on_exit() {
    // The wait ends before the site data closes, which it could open again.
    let profile = {
        let mut slot = cookie_profile_slot().lock().unwrap_or_else(|e| e.into_inner());
        stop_cookie_wait();
        slot.take()
    };
    // Closed, not only flushed: a quick restart then gets the file at once. Before the cookies' file: who waits for
    // that one takes both.
    if !rustkit_engine::close_site_storage() {
        warn!("site storage: localStorage writes did not finish before exit");
    }
    if let Some(profile) = profile {
        if !profile.close(COOKIE_FLUSH_TIMEOUT) {
            warn!("profile: the cookie file did not close cleanly before exit");
        }
    }
}

/// In tests each builder gets a jar of its own: tests run in parallel and
/// every local test server is `127.0.0.1` (cookies ignore the port). A test
/// that wants views to share one passes it ([`RustKitView::headless_in_jar`]).
#[cfg(test)]
fn content_cookie_jar() -> Arc<rustkit_net::CookieJar> {
    Arc::new(rustkit_net::CookieJar::new())
}

#[cfg(test)]
pub(crate) fn init_cookie_profile(_data_dir: &std::path::Path, _persist_cookies: bool) {}

#[cfg(test)]
pub(crate) fn set_cookie_persistence_enabled(_data_dir: &std::path::Path, _persist_cookies: bool) -> Option<String> {
    None
}

#[cfg(test)]
pub(crate) fn clear_saved_cookies(_data_dir: &std::path::Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
pub(crate) fn close_profile_on_exit() {}

#[cfg(test)]
pub(crate) fn when_cookies_are_ready(_limit: Duration, then: impl FnOnce(bool) + Send + 'static, _freed: impl FnOnce() + Send + 'static) {
    then(true);
}

/// The builder for an app-owned page (chrome, shelf, Inspector, settings):
/// no shared cookie jar. Its engine keeps a jar of its own, empty, so a
/// request from a page with no URL (same-origin by default) never carries
/// the user's site cookies (R2 on #1842).
fn app_engine_builder() -> EngineBuilder {
    let disabled_cache = Arc::new(rustkit_net::MemoryCache::with_config(
        rustkit_net::CacheConfig {
            enabled: false,
            max_size_bytes: 0,
            ..Default::default()
        },
    ));
    content_engine_builder().http_cache(disabled_cache)
}

/// The builder for a web content view: [`content_engine_builder`] with the
/// cookie jar every tab shares.
fn content_view_builder() -> EngineBuilder {
    content_engine_builder()
        .cookie_jar(content_cookie_jar())
        .http_cache(content_http_cache())
        .connection_pool(content_connection_pool())
}

/// EVERYDAY-TASKS (D2): the replay proxy `raw` names, when it is a loopback http URL with a port and
/// no credentials (develop's `tools/replay/server.py` on this machine). Anything else is no proxy.
#[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
fn replay_proxy_url(raw: Option<&str>) -> Option<url::Url> {
    let url = url::Url::parse(raw?).ok()?;
    let loopback = match url.host()? {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(d) => d.eq_ignore_ascii_case("localhost"),
    };
    (url.scheme() == "http" && loopback && url.port().is_some() && url.username().is_empty() && url.password().is_none())
        .then_some(url)
}

/// The real-window leg's replay proxy (EVERYDAY-TASKS D2): `HIWAVE_REPLAY_PROXY`, read only in a
/// `test-hooks` build. A shipped build does not contain this reader or the variable's name at all.
#[cfg(feature = "test-hooks")]
fn replay_proxy_from_env() -> Option<url::Url> {
    let raw = std::env::var("HIWAVE_REPLAY_PROXY").ok()?;
    let url = replay_proxy_url(Some(&raw));
    if url.is_some() {
        warn!("Replay proxy on (test-hooks): every content load is served from a recording");
    } else {
        warn!("Replay proxy refused: not a loopback http URL with a port");
    }
    url
}

/// The engine builder for content views, before the shield is attached.
fn content_engine_builder() -> EngineBuilder {
    let turn_budget = live_turn_budget_ms(
        std::env::var(STRESS_TURN_BUDGET_ENV).ok().as_deref(),
        std::env::var(STRESS_MARKER_ENV).ok().as_deref(),
    );
    if turn_budget != LIVE_TURN_BUDGET_MS {
        warn!(budget_ms = turn_budget, default_ms = LIVE_TURN_BUDGET_MS, "Live turn budget raised for a stress run");
    }
    // The settings of every page in the app are in one place, which tests of a page's behaviour use too;
    // here is only what a test must not have.
    let builder = EngineBuilder::new().with_config(rustkit_engine::EngineConfig::as_the_app());
    // MEDIA-AVF step 3: media players on the main-thread host (AppKit's main thread
    // drains its queue).
    #[cfg(target_os = "macos")]
    let builder = builder.avfoundation_media(true);
    #[cfg(feature = "test-hooks")]
    let builder = builder.replay_proxy(replay_proxy_from_env());
    builder
        .live_turn_budget_ms(turn_budget)
        // Copy, cut and paste use the system clipboard (CH2.E3).
        .system_clipboard(!cfg!(test))
}

/// `HIWAVE_RENDER_EVERY_WAKE=1`: draw at every wake of the event loop,
/// changed or not (see [`RustKitView::render`]).
fn render_every_wake() -> bool {
    static EVERY_WAKE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *EVERY_WAKE.get_or_init(|| std::env::var("HIWAVE_RENDER_EVERY_WAKE").is_ok_and(|v| v == "1"))
}

/// What a content view's shield shares with the app: the Settings "shield" switch and the per-site
/// exception list. The blocked-request counter is each view's own.
#[derive(Clone)]
pub struct ContentShield {
    pub switch: Arc<AtomicBool>,
    pub exceptions: hiwave_shield::SiteExceptions,
}

thread_local! {
    static KEYBOARD_MOVES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How often the app gave the keyboard to a view of its window: a click, a shortcut, a load. An answer that comes late
/// compares it.
pub(crate) fn keyboard_moves() -> u64 {
    KEYBOARD_MOVES.with(std::cell::Cell::get)
}

impl RustKitView {
    /// An app-owned page's view (chrome, shelf, Inspector, settings): no
    /// shield, no shared cookie jar.
    pub fn new(window: &Window, bounds: Bounds) -> HiWaveResult<Self> {
        Self::build(window, bounds, app_engine_builder(), None)
    }

    /// A web content view: the shield, counting into its counter and
    /// reading the Settings "shield" switch on every request, so turning it
    /// off reaches this view while it is open (SHIELD-SETTING-UNWIRED), and
    /// the cookie jar every tab shares.
    pub fn content(window: &Window, bounds: Bounds, shield: ContentShield) -> HiWaveResult<Self> {
        Self::build(window, bounds, content_view_builder(), Some(shield))
    }

    fn build(
        window: &Window,
        bounds: Bounds,
        builder: EngineBuilder,
        shield: Option<ContentShield>,
    ) -> HiWaveResult<Self> {
        let blocked_counter = shield.as_ref().map(|_| Arc::new(AtomicU64::new(0)));
        info!("Creating RustKit view");

        // Get raw window handle from TAO window
        let raw_handle = window.window_handle()
            .map_err(|e| HiWaveError::WebView(format!("Failed to get window handle: {}", e)))?
            .as_raw();

        // Add the shield interceptor if a counter is provided.
        let mut builder = builder;

        // Add shield interceptor if counter is provided
        let counter_clone = blocked_counter.clone();
        if let Some((shield, counter)) = shield.zip(blocked_counter) {
            info!("RustKit engine with shield ad-blocking enabled");
            let filter = hiwave_shield_intercept::script_filter(Some(shield.switch.clone()), Some(shield.exceptions.clone()));
            let interceptor = create_shield_interceptor_for_view(counter, shield.switch, shield.exceptions);
            builder = builder.request_interceptor(interceptor);
            builder = builder.script_filter(filter);
        }

        let (handle, endpoint, content, surface, host_view, view_id) = if content_thread_enabled() {
            // The surface is created here, on the window thread. The page
            // engine is created on the content thread, inside spawn.
            let surface = WindowSurface::attach(raw_handle, bounds)
                .map_err(|e| hiwave_core::HiWaveError::WebView(e.to_string()))?;
            let host_view = surface.raw_view();
            rustkit_viewhost::clip_raw_view(host_view);
            let thread = ContentThread::spawn(builder, bounds).map_err(|e| {
                hiwave_core::HiWaveError::WebView(format!("content thread did not start: {e:?}"))
            })?;
            info!("RustKit view created on the content thread");
            (
                None,
                None,
                Some(thread),
                Some(RefCell::new(surface)),
                host_view,
                None,
            )
        } else {
            let mut engine = builder
                .build()
                .map_err(|e| hiwave_core::HiWaveError::WebView(e.to_string()))?;
            let view_id = engine
                .create_view(raw_handle, bounds)
                .map_err(|e| hiwave_core::HiWaveError::WebView(e.to_string()))?;
            let host_view = engine.host_view_raw(view_id);
            let (handle, endpoint) = connect(engine, view_id);
            rustkit_viewhost::clip_raw_view(host_view);
            info!(?view_id, "RustKit view created");
            (
                Some(handle),
                Some(Rc::new(RefCell::new(endpoint))),
                None,
                None,
                host_view,
                Some(view_id),
            )
        };

        let view = Self::from_parts(handle, endpoint, content, surface, view_id, counter_clone, host_view);
        // The first document is laid out at the display's scale, not laid out twice.
        view.set_bounds_internal(bounds)?;
        info!(scale = view.backing.get(), width = bounds.width, height = bounds.height, "Display scale (size in points)");
        Ok(view)
    }

    /// A flag-off content view with no window (tests).
    #[cfg(test)]
    pub(crate) fn headless(bounds: Bounds) -> Self {
        let mut engine = content_view_builder().build().expect("engine (no GPU?)");
        let view_id = engine.create_headless_view(bounds).expect("headless view");
        let (handle, endpoint) = connect(engine, view_id);
        Self::from_parts(
            Some(handle),
            Some(Rc::new(RefCell::new(endpoint))),
            None,
            None,
            Some(view_id),
            None,
            0,
        )
    }

    /// A content view on the content thread, with no window (tests). There
    /// is no surface, so nothing is presented.
    #[cfg(test)]
    pub(crate) fn headless_content(bounds: Bounds) -> Self {
        let thread = ContentThread::spawn(content_view_builder(), bounds).expect("content thread");
        Self::from_parts(None, None, Some(thread), None, None, None, 0)
    }

    /// A headless view (content thread or inline) whose engine uses `jar`:
    /// tests that check one jar across tab views.
    #[cfg(test)]
    pub(crate) fn headless_in_jar(bounds: Bounds, jar: Arc<rustkit_net::CookieJar>, content_thread: bool) -> Self {
        let builder = content_engine_builder().cookie_jar(jar);
        if content_thread {
            return Self::headless_content_with(builder, bounds);
        }
        let mut engine = builder.build().expect("engine (no GPU?)");
        let view_id = engine.create_headless_view(bounds).expect("headless view");
        let (handle, endpoint) = connect(engine, view_id);
        Self::from_parts(Some(handle), Some(Rc::new(RefCell::new(endpoint))), None, None, Some(view_id), None, 0)
    }

    /// The newest frame the page published to this content-thread view, as (navigation
    /// generation, generation); `None` before the first or on the inline path (tests: VT2's
    /// hidden page publishes none).
    #[cfg(test)]
    pub(crate) fn published_frame_for_test(&self) -> Option<(u64, u64)> {
        self.harvest();
        self.latest_commit.borrow().as_ref().map(|c| (c.nav_generation, c.generation))
    }

    /// The viewport the newest published frame was laid out for, in CSS pixels (tests: VT2's
    /// first frame after showing a page that was resized while hidden).
    #[cfg(test)]
    pub(crate) fn published_size_for_test(&self) -> Option<(u32, u32)> {
        self.harvest();
        self.latest_commit.borrow().as_ref().map(|c| c.laid_out_for)
    }

    /// [`Self::headless_content`] on `builder`: the app's content builder
    /// with a test's own budget and stop (#1612: the H19 pins check the stop
    /// logic at 2 s, not the wall-clock 30 s).
    #[cfg(test)]
    pub(crate) fn headless_content_with(builder: EngineBuilder, bounds: Bounds) -> Self {
        let thread = ContentThread::spawn(builder, bounds).expect("content thread");
        Self::from_parts(None, None, Some(thread), None, None, None, 0)
    }

    fn from_parts(
        handle: Option<PageHandle>,
        endpoint: Option<Rc<RefCell<PageEndpoint>>>,
        content: Option<ContentThread>,
        surface: Option<RefCell<WindowSurface>>,
        view_id: Option<EngineViewId>,
        counter_clone: Option<Arc<AtomicU64>>,
        host_view: isize,
    ) -> Self {
        let inline_mode = content.is_none();
        let devtools_page = endpoint.as_ref().and_then(|endpoint| {
            let endpoint = endpoint.borrow();
            Some((endpoint.inspector()?, endpoint.devtools_counters()))
        });
        Self {
            devtools_page,
            handle,
            endpoint,
            content,
            surface,
            recovery: Recovery::default(),
            accepted_nav: Cell::new(0),
            script_nav: RefCell::new(None),
            script_nav_initiator: RefCell::new(String::new()),
            open_requests: RefCell::new(Vec::new()),
            close_asked: Cell::new(None),
            close_rights: Cell::new(None),
            downloads: RefCell::default(),
            harvested_initiator: RefCell::new(String::new()),
            latest_commit: RefCell::new(None),
            needs_present: Cell::new(false),
            clear_at: Cell::new(None),
            picture_hold: Cell::new(PICTURE_HOLD),
            window_scroll: RefCell::default(),
            wheel_mark: Cell::new(None),
            region: RefCell::new(None),
            transparent: Cell::new(false),
            view_id,
            page_tab: Cell::new(None),
            emptied: Cell::new(false),
            current_url: RefCell::new(None),
            current_title: RefCell::new(None),
            chrome_updates: RefCell::new(ChromeUpdates::default()),
            ipc_inbox: RefCell::new(Vec::new()),
            internal_reads: RefCell::new(Vec::new()),
            dialog: RefCell::new(None),
            app_owned: Cell::new(false),
            backing: Cell::new(1.0),
            visible: RefCell::new(true),
            loading: RefCell::new(false),
            page_focused: std::cell::Cell::new(false),
            page_text_focused: std::cell::Cell::new(false),
            blocked_counter: counter_clone,
            history: RefCell::default(),
            navigated: Cell::new(false),
            replace_next: Cell::new(false),
            live_clock: Cell::new(Instant::now()),
            next_turn_at: Cell::new(None),
            // Only inline mode (`HIWAVE_CONTENT_THREAD=0`) polls a window-thread Tokio runtime;
            // content-thread views own their own runtime on the page thread.
            live_runtime: if inline_mode {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| warn!(error = %e, "No runtime for the live loop; page timers will not run"))
                    .ok()
            } else {
                None
            },
            host_view,
            closed: Cell::new(false),
            context_menu: Cell::new(None),
            pending_load: RefCell::new(None),
            pending_bounds: Cell::new(None),
            pending_attach: Cell::new(None),
            accessibility_on: Cell::new(false),
            accessibility: RefCell::new(None),
            #[cfg(test)]
            seen_events: RefCell::new(Vec::new()),
        }
    }

    fn is_open(&self) -> bool {
        !self.closed.get()
    }

    /// Queue `cmd` and apply it on this thread. Events are taken and
    /// dropped: `current_title` and `loading` stay as they were when the
    /// view held the engine and never read its events.
    ///
    /// While a load holds the endpoint ([`PendingLoad`]) the command is
    /// dropped, as the engine calls were before the protocol (#743): a
    /// command queued behind the load would run against the new page.
    fn submit(&self, cmd: PageCmd) {
        if !self.is_open() {
            return;
        }
        if let Some(thread) = &self.content {
            thread.enqueue(cmd);
            return;
        }
        let Ok(mut endpoint) = self
            .endpoint
            .as_ref()
            .expect("inline page endpoint")
            .try_borrow_mut()
        else {
            return;
        };
        let handle = self.handle.as_ref().expect("inline page handle");
        handle.send(cmd);
        endpoint.drain(self.live_runtime.as_ref());
        drop(endpoint);
        self.drop_events();
    }

    /// CLEAR-DATA-COOKIES: forget every cookie the content engine holds.
    /// Queued even while an inline load holds the page (its next safe
    /// point applies it): a clear the user asked for is never dropped.
    /// Whether the clear was sent (false with no open page), so the
    /// settings page reports only what was cleared (R1 nit on #1843).
    pub fn clear_cookies(&self) -> bool {
        if !self.is_open() {
            return false;
        }
        if let Some(thread) = &self.content {
            thread.enqueue(PageCmd::ClearCookies);
            return true;
        }
        let Some(handle) = self.handle.as_ref() else { return false };
        handle.send(PageCmd::ClearCookies);
        let Ok(mut endpoint) = self.endpoint.as_ref().expect("inline page endpoint").try_borrow_mut() else {
            return true;
        };
        endpoint.drain(self.live_runtime.as_ref());
        drop(endpoint);
        self.drop_events();
        true
    }

    /// Take what the flag-off page published since the last call.
    fn drop_events(&self) {
        let Some(handle) = self.handle.as_ref() else { return };
        let events = handle.drain_events();
        for event in &events {
            match event {
                // A Cmd chord the page did not claim goes on to the menu (CH2.E3).
                PageEvent::KeyEquivalentDone { token, claimed } => {
                    rustkit_viewhost::finish_key_equivalent(*token, *claimed);
                }
                // Deliver window.ipc and internal-read events on the inline
                // (`HIWAVE_CONTENT_THREAD=0`) path as well so app-owned chrome
                // and panel views stay functional now that WRY is retired.
                PageEvent::Ipc { payload, .. } => {
                    self.ipc_inbox.borrow_mut().push(payload.clone());
                }
                PageEvent::InternalRead { payload, nav_id } => {
                    self.internal_reads.borrow_mut().push((*nav_id, payload.clone()));
                }
                PageEvent::Download(file) => self.downloads.borrow_mut().push(file.clone()),
                PageEvent::LoadState { state: LoadState::Committed, nav_id } => {
                    self.history.borrow_mut().shown.brought_by(*nav_id);
                }
                _ => self.pointer_event(event),
            }
        }
        #[cfg(test)]
        self.seen_events.borrow_mut().extend(events);
        #[cfg(not(test))]
        drop(events);
    }

    /// Send a command that answers on a oneshot. The answer is ready when
    /// this returns, because [`Self::submit`] drains on this thread.
    fn ask<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> PageCmd) -> Option<T> {
        let (tx, mut rx) = oneshot::channel();
        self.submit(make(tx));
        rx.try_recv().ok()
    }

    /// One turn of the live loop for the page (call this in the event
    /// loop): run the timers that came due since the last turn, answer the
    /// page's network requests, and lay out what they changed.
    ///
    /// Returns how long the event loop may sleep before the next turn;
    /// `None` when the page has no timer set and only input needs to wake it.
    ///
    /// Until 2026-10-03 this was an empty function: after the load nothing
    /// ran a page's timers or delivered a fetch, so late content never
    /// showed and a `setTimeout` set by a click never fired (Z lane I0).
    pub fn process_events(&self) -> Option<Duration> {
        if !self.is_open() {
            return None;
        }
        self.follow_display();
        if self.content.is_some() {
            // The content thread pumps itself. This thread only reads what
            // the page has already published.
            self.harvest();
            return self.clear_left_page();
        }
        self.live_runtime.as_ref()?;
        let started = Instant::now();
        // Too soon after the last turn: the event loop asks for one before
        // and one after the input of each wake, and until #727's second
        // hold both ran, back to back, with no window turn between them.
        if let Some(at) = self.next_turn_at.get().filter(|at| *at > started) {
            return Some(at - started);
        }
        // Whole milliseconds only; the remainder stays on the clock for the
        // next turn, so frequent turns do not slow the page's time.
        let elapsed_ms = started.duration_since(self.live_clock.get()).as_millis() as u64;
        self.live_clock
            .set(self.live_clock.get() + Duration::from_millis(elapsed_ms));

        let turn = self
            .ask(|reply| PageCmd::PumpLive { elapsed_ms, reply })
            .unwrap_or_default();
        if turn.timers_ran > 0 || turn.requests > 0 {
            debug!(?turn, "Live turn");
        }
        let took = started.elapsed();
        self.next_turn_at.set(Some(Instant::now() + took));
        // A page that keeps the loop busy gets at most half of it: the next
        // turn waits at least as long as this one took.
        let timer = turn.next_timer_ms.map(Duration::from_millis);
        let next = if turn.in_flight > 0 {
            Some(timer.map_or(LIVE_REQUEST_POLL, |t| t.min(LIVE_REQUEST_POLL)))
        } else {
            timer
        };
        next.map(|wait| wait.max(started.elapsed()).max(MIN_LIVE_TURN))
    }

    /// Render the view if its frame would differ from the one on screen
    /// (call this in the event loop).
    ///
    /// The loop wakes for every mouse move and every message from the
    /// browser's own UI. Until 2026-10-08 each wake executed the page's
    /// whole display list (2.2 million commands on the Wikipedia portal),
    /// which held a core long after a page had loaded. A frame is still
    /// drawn again once it is a second old. `HIWAVE_RENDER_EVERY_WAKE=1`
    /// is the old behaviour, for telling a stale frame from a wrong one.
    pub fn render(&self) {
        rustkit_viewhost::clip_raw_view(self.host_view);
        if self.content.is_some() {
            self.harvest();
            let _ = self.clear_left_page();
            if self.needs_present.replace(false) || render_every_wake() {
                self.present_latest();
            }
            return;
        }
        // The live turn lays out a resized view; without a live runtime
        // there is no turn, so the frame does it (`flush_pending_resize`
        // inside [`PageCmd::Render`]).
        self.submit(PageCmd::Render { every: render_every_wake() });
    }

    /// Go back in the tab's history. Whether there was anywhere to go.
    pub fn nav_back(&self) -> bool {
        self.step_history(-1)
    }

    /// Go forward in the tab's history.
    pub fn nav_forward(&self) -> bool {
        self.step_history(1)
    }

    fn step_history(&self, delta: isize) -> bool {
        let step = self.history.borrow().shown.step(delta, *self.loading.borrow());
        let Some((entry, url)) = step else { return false };
        *self.current_url.borrow_mut() = Some(url.to_string());
        let by = LoadBy::repeating(self.history.borrow().shown.load_of(entry));
        self.load_entry(entry, &url, by);
        true
    }

    /// Load `url`, asked for by `by`, and, once its page is there, put it in the tab's history.
    fn load_entry(&self, entry: Entry, url: &Url, by: LoadBy) {
        self.navigated.set(true);
        if self.content.is_some() {
            self.load_url_blocking(url.as_str(), by);
            self.history.borrow_mut().shown.expect(self.accepted_nav.get(), entry, url.clone());
        } else {
            // Flag off the address does not wait for its page. The page says which load brought it (`drop_events`);
            // what the one before it said is read first.
            self.cancel_load();
            self.drop_events();
            self.history.borrow_mut().shown.apply_unseen(entry, url.clone());
            self.load_url_blocking(url.as_str(), by);
        }
        self.chrome_updates.borrow_mut().history = true;
    }

    /// Whether this view was sent to any URL yet.
    pub fn has_navigated(&self) -> bool {
        self.navigated.get()
    }

    /// A load answered with a file to save is no page: Reload, Back and Forward would ask for the file again.
    /// With a page on screen the content thread has already said so (`PageEvent::Url`).
    fn undo_load(&self, file: &rustkit_engine::PageDownload) {
        let Some(asked) = file.navigation() else { return };
        let is_last = self.current_url.borrow().as_deref().is_some_and(|url| Url::parse(url).is_ok_and(|url| url == *asked));
        if !is_last {
            return;
        }
        let mut history = self.history.borrow_mut();
        history.shown.undo_unseen();
        self.current_url.replace(history.shown.current().filter(|_| !file.leaves_no_page()).map(Url::to_string));
        self.chrome_updates.borrow_mut().history = true;
    }

    /// Reload the current page.
    pub fn nav_reload(&self) -> bool {
        let failed = self.recovery.failed_url.borrow().clone();
        let url = failed.or_else(|| self.current_url.borrow().clone());
        match url {
            Some(u) => {
                // PAGE-RECOVERY: the error page is `about:blank`; this is the address the person sees.
                *self.current_url.borrow_mut() = Some(u.clone());
                let load = Url::parse(&u).ok().and_then(|url| self.history.borrow().shown.load_again(&url));
                self.load_url_blocking(&u, LoadBy::repeating(load));
                let url = Url::parse(&u).map(String::from).unwrap_or(u);
                self.history.borrow_mut().shown.asked_again(self.accepted_nav.get(), &url);
                self.chrome_updates.borrow_mut().history = true;
                true
            }
            None => false,
        }
    }

    /// The user made `event` on this view (LAT1c: input-to-present
    /// latency, from the native event's time). Called before the event
    /// is delivered.
    pub fn note_input(&self, event: &rustkit_viewhost::InputEvent) {
        let kind = rustkit_engine::InputClass::of(&event.kind);
        if self.content.is_some() && !self.app_owned.get() && kind == rustkit_engine::InputClass::Wheel {
            // scroll_at gives the mark to exactly one presenter.
            self.wheel_mark.set(Some(rustkit_engine::InputMark { at: event.at, seq: event.seq, kind }));
        } else {
            self.submit(PageCmd::NoteInput { at: event.at, seq: event.seq, kind });
        }
    }

    /// Who asked for `url`, queued ahead of its load as [`Self::set_storage_tab`] is.
    pub fn load_asked_by(&self, url: &str, by: rustkit_engine::AskedBy) {
        if let Ok(url) = Url::parse(url) {
            self.submit_queued(PageCmd::LoadAskedBy { url, by });
        }
    }

    /// #1839 R2: the next page loaded here is the app's tab `tab`'s
    /// (`PageCmd::SetStorageTab`), so its `sessionStorage` is that tab's.
    /// Queued ahead of the load that shows the tab.
    ///
    /// Never dropped (#1839 R1): an inline page busy with a load gets it on
    /// its channel, and [`Self::load_url_blocking`] applies it before the
    /// tab's own load starts.
    ///
    /// A view that showed another tab is emptied: its picture here, its
    /// document before the page reads anything sent after this. Whether the
    /// view was not this tab's until now.
    pub fn set_storage_tab(&self, tab: u64) -> bool {
        let before = self.page_tab.replace(Some(tab));
        self.submit_queued(PageCmd::SetStorageTab { tab });
        if let Some(before) = before.filter(|before| *before != tab) {
            self.history.borrow_mut().switch(before, tab);
            self.chrome_updates.borrow_mut().history = true;
            let mut latest = self.latest_commit.borrow_mut();
            *latest = latest.take().map(|frame| frame.emptied());
            self.needs_present.set(true);
            self.emptied.set(true);
            *self.accessibility.borrow_mut() = None;
            if let Some(id) = self.input_view().filter(|_| self.accessibility_on.get()) {
                rustkit_viewhost::set_accessibility_tree(id, None);
            }
        } else if before.is_none() {
            self.history.borrow_mut().enter(tab);
        }
        before != Some(tab)
    }

    /// Unload the current document and blank the presented frame (used when closing the
    /// last open tab so its DOM, JS runtime, video players, and GPU textures drop at once).
    /// Until the next navigation nothing its page says is heard, but for a file it sent to save.
    pub fn unload_to_blank(&self) {
        let _ = self.stop_load();
        if let Some(tab) = self.page_tab.take() {
            self.history.borrow_mut().leave(tab);
        }
        self.submit_queued(PageCmd::EmptyView);
        if let Some(thread) = &self.content {
            // The id the next navigation will have ([`Self::unloaded`]).
            self.accepted_nav.set(thread.last_nav_id() + 1);
        }
        self.recovery.failed_url.borrow_mut().take();
        self.recovery.asked_url.borrow_mut().take();
        // What the page said already is dropped here, not by the next page's first turn.
        self.harvest();
        drop(self.dialog.take());
        self.context_menu.set(None);
        self.page_focused.set(false);
        self.page_text_focused.set(false);
        self.mirror_text_input(None);
        self.pointer_event(&PageEvent::Cursor("default".to_string()));
        self.pointer_event(&PageEvent::Tooltip(None));
        let mut latest = self.latest_commit.borrow_mut();
        *latest = latest.take().map(|frame| frame.emptied());
        drop(latest);
        self.needs_present.set(true);
        self.emptied.set(true);
        *self.loading.borrow_mut() = false;
        *self.current_url.borrow_mut() = None;
        *self.current_title.borrow_mut() = None;
        *self.accessibility.borrow_mut() = None;
        if let Some(id) = self.input_view().filter(|_| self.accessibility_on.get()) {
            rustkit_viewhost::set_accessibility_tree(id, None);
        }
        let mut updates = self.chrome_updates.borrow_mut();
        updates.url = Some(String::new());
        updates.title = Some(String::new());
        updates.loading = Some(false);
        updates.history = true;
    }

    /// Whether the page was unloaded ([`Self::unload_to_blank`]) and no navigation asked for since. Content thread only.
    fn unloaded(&self) -> bool {
        self.content.as_ref().is_some_and(|thread| thread.last_nav_id() < self.accepted_nav.get())
    }

    /// The app's tab whose page this view shows, once it has loaded one.
    pub fn page_tab(&self) -> Option<u64> {
        self.page_tab.get()
    }

    /// Route OS keyboard delivery to the content view (first responder). Away from the chrome, the address bar must let
    /// go of the focus too (`address_bar::bar_lets_go`).
    pub fn grab_keyboard(&self) {
        KEYBOARD_MOVES.with(|n| n.set(n.get() + 1));
        if let Some(surface) = &self.surface {
            surface.borrow().grab_keyboard();
            return;
        }
        self.submit(PageCmd::GrabKeyboard);
    }

    /// Deliver a key to the focused form control, if any.
    ///
    /// Returns true when the control consumed it (value or caret changed),
    /// which tells the caller NOT to fall back to scrolling.
    pub fn handle_text_key(
        &self,
        key_code: u32,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        self.handle_text_key_with(key_code, key, (ctrl, shift, alt, false))
    }

    /// [`Self::handle_text_key`] with Cmd told apart from Ctrl: `mods` is (ctrl, shift, alt, meta).
    pub fn handle_text_key_with(&self, key_code: u32, key: &str, mods: (bool, bool, bool, bool)) -> bool {
        let (ctrl, shift, alt, meta) = mods;
        if self.content.is_some() {
            // The page scrolls an unhandled key itself. Returning before
            // the reply arrives tells the window not to scroll as well.
            let (reply, _rx) = oneshot::channel();
            self.submit(PageCmd::Input(PageInput::TextKey {
                key_code,
                key: key.to_string(),
                ctrl,
                shift,
                alt,
                meta,
                reply,
            }));
            return true;
        }
        self.ask(|reply| {
            PageCmd::Input(PageInput::TextKey {
                key_code,
                key: key.to_string(),
                ctrl,
                shift,
                alt,
                meta,
                reply,
            })
        })
        .unwrap_or(false)
    }

    /// A key was released: the page hears `keyup`.
    /// A macOS Cmd chord (CH2.E3): the page hears its keydown first. The
    /// page answers whether it claimed `token`; one it did not goes on to
    /// the main menu (`rustkit_viewhost::finish_key_equivalent`), when the
    /// answer arrives.
    pub fn handle_command_key(&self, key_code: u32, key: &str, shift: bool, alt: bool, token: u64) {
        self.submit(PageCmd::Input(PageInput::CommandKey {
            key_code,
            key: key.to_string(),
            shift,
            alt,
            token,
        }));
    }

    /// The input method's marked or committed text (CH2.E3).
    pub fn ime_input(&self, input: rustkit_viewhost::ImeInput) {
        self.submit(PageCmd::Input(PageInput::Ime(input)));
    }

    /// An Edit menu item in the focused text field (CH2.E3).
    pub fn edit_command(&self, command: rustkit_engine::EditCommand) {
        self.submit(PageCmd::Input(PageInput::Edit(command)));
    }

    pub fn handle_key_up(&self, key_code: u32, key: &str, ctrl: bool, shift: bool, alt: bool) {
        self.submit(PageCmd::Input(PageInput::KeyUp {
            key_code,
            key: key.to_string(),
            ctrl,
            shift,
            alt,
        }));
    }

    /// A dead key with no text field to compose in: the page hears it by name and place, and nothing is typed.
    pub fn handle_dead_key(&self, code: &'static str, up: bool, mods: (bool, bool, bool)) {
        self.submit(PageCmd::Input(PageInput::DeadKey { code, up, mods }));
    }

    /// Enter in the focused field: the page hears `keydown` and `submit`,
    /// and this is the URL to navigate to when its form submits. `None`
    /// when there is no form, a listener cancelled, or the form is not a
    /// GET.
    pub fn form_submit_url(&self, mods: (bool, bool, bool, bool)) -> Option<String> {
        if self.content.is_some() {
            // Enter is a key. The page submits the focused form and emits
            // NavigateRequested; this does not wait for that URL.
            return None;
        }
        let (ctrl, shift, alt, meta) = mods;
        self.ask(|reply| PageCmd::Input(PageInput::FormSubmit { ctrl, shift, alt, meta, reply }))
            .flatten()
    }

    /// What the chrome must be told since the last call (CH2.E9).
    /// Filled from the content thread's events, so only with the page on
    /// its own thread (the default); flag off the events are dropped.
    pub fn take_chrome_updates(&self) -> ChromeUpdates {
        if self.content.is_some() {
            self.harvest();
        }
        std::mem::take(&mut *self.chrome_updates.borrow_mut())
    }

    /// How many requests the shield has blocked on the page this view shows
    /// (the shield badge). 0 on a view with no shield.
    pub fn blocked_on_page(&self) -> u64 {
        self.blocked_counter.as_ref().map_or(0, |n| n.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// A headless content view with the shield a real one has (tests).
    #[cfg(test)]
    pub(crate) fn headless_shielded(bounds: Bounds, shield: ContentShield) -> Self {
        let counter = Arc::new(AtomicU64::new(0));
        let interceptor = create_shield_interceptor_for_view(counter.clone(), shield.switch, shield.exceptions);
        let mut view = Self::headless_content_with(content_view_builder().request_interceptor(interceptor), bounds);
        view.blocked_counter = Some(counter);
        view
    }

    /// The viewhost id the input of this view's NSView is tagged with.
    /// Content thread only (the flag-off engine owns its host view).
    pub fn input_view(&self) -> Option<rustkit_viewhost::ViewId> {
        self.surface.as_ref().map(|surface| surface.borrow().viewhost_id())
    }

    /// CH3.A7: make this an app-owned view (the chrome, the shelf, the
    /// Inspector, the settings page): the documents the app loads into it
    /// from now on get `window.ipc` and `window.hiwaveChrome`. Call it
    /// before the first load. A web content view is never marked.
    pub fn set_app_owned(&self) {
        self.app_owned.set(true);
        // CH3.A8: the app's own pages serve an accessibility tree, and a
        // client's question is answered from one the page builds for it
        // (the first question has no tree sent yet to answer from).
        if let Some(id) = self.input_view() {
            rustkit_viewhost::enable_accessibility(id);
            if let Some(thread) = &self.content {
                rustkit_viewhost::set_accessibility_source(
                    id,
                    Some(Box::new(thread.accessibility_source())),
                );
            }
        }
        if let Some(thread) = &self.content {
            thread.set_app_owned(true);
        } else {
            self.submit(PageCmd::SetAppOwned { owned: true });
        }
    }

    /// Tell the page whether it is shown (`PageCmd::SetVisible`): false while the window is
    /// minimised or hidden, true when it shows again. The page starts out shown, and the command
    /// goes only when the answer changes. Returns whether it went.
    pub fn set_page_visible(&self, visible: bool) -> bool {
        if *self.visible.borrow() == visible || !self.is_open() {
            return false;
        }
        *self.visible.borrow_mut() = visible;
        if let Some(thread) = &self.content {
            thread.enqueue(PageCmd::SetVisible { visible });
        } else {
            self.submit(PageCmd::SetVisible { visible });
        }
        true
    }

    /// MULTI-VIEW-TABS: show this tab's page view or hide it behind the
    /// shown one. The `NSView` is hidden (no input, no drawing) and the page
    /// hears `SetVisible`. A view with no `NSView` (tests) only hears it.
    /// Hidden, the page also loses the window's focus: its held input is
    /// released and it hears `blur` (`PageInput::TabFocus`).
    ///
    /// Both commands are queued even while an inline load holds the page
    /// (R2 on #1842): the load's next safe point applies them, where
    /// [`Self::submit`] would drop them.
    pub fn set_tab_shown(&self, shown: bool) {
        rustkit_viewhost::set_raw_view_hidden(self.host_view, !shown);
        if !self.is_open() {
            return;
        }
        // Chrome 148 (hidden_tab_cft148.json): hidden, `blur` then `visibilitychange`; shown,
        // `visibilitychange` then `focus`.
        if !shown {
            self.submit_queued(PageCmd::Input(PageInput::TabFocus { focused: false }));
        }
        if *self.visible.borrow() != shown {
            *self.visible.borrow_mut() = shown;
            self.submit_queued(PageCmd::SetVisible { visible: shown });
        }
        if shown {
            self.submit_queued(PageCmd::Input(PageInput::TabFocus { focused: true }));
        }
    }

    /// [`Self::submit`] that never drops: an inline page busy with a load
    /// gets the command on its channel, read at the load's next safe point.
    fn submit_queued(&self, cmd: PageCmd) {
        if let Some(thread) = &self.content {
            thread.enqueue(cmd);
            return;
        }
        let Some(handle) = self.handle.as_ref() else { return };
        handle.send(cmd);
        let Ok(mut endpoint) = self.endpoint.as_ref().expect("inline page endpoint").try_borrow_mut() else {
            return;
        };
        endpoint.drain(self.live_runtime.as_ref());
        drop(endpoint);
        self.drop_events();
    }

    /// What [`Self::set_page_visible`] last told the page (true until it is called). Tests only.
    #[cfg(test)]
    pub fn page_visible(&self) -> bool {
        *self.visible.borrow()
    }

    /// Whether [`Self::set_app_owned`] made this an app-owned view.
    pub fn is_app_owned(&self) -> bool {
        self.app_owned.get()
    }

    /// The messages the page posted with `window.ipc.postMessage` since
    /// the last call, oldest first (CH2.E9). Works on both the content thread
    /// and the inline (`HIWAVE_CONTENT_THREAD=0`) path. The app must hand
    /// these to its command handler only for a view showing the app's own
    /// documents (chrome, shelf): a web page can post here too.
    pub fn take_ipc_messages(&self) -> Vec<String> {
        if self.content.is_some() {
            self.harvest();
        } else {
            self.drop_events();
        }
        std::mem::take(&mut *self.ipc_inbox.borrow_mut())
    }

    /// Where the page's own script asked to go since the last call
    /// (`location.href = url`, `link.click()`, `form.submit()`, a submit
    /// from a timer). The caller navigates.
    /// A reload, `location.replace()` or a meta refresh replaces the
    /// current history entry when it is loaded, as in Chrome.
    /// The URL, and whether the user activated the navigation (a click or
    /// a form submit) rather than the page's script.
    pub fn take_script_navigation(&self) -> Option<(String, bool)> {
        // A take that finds nothing leaves no older navigation's initiator behind.
        self.script_nav_initiator.borrow_mut().clear();
        if self.content.is_some() {
            self.harvest();
            let (url, replace, from_user, nav_id) = self.script_nav.borrow_mut().take()?;
            let initiator = std::mem::take(&mut *self.harvested_initiator.borrow_mut());
            // The event loop harvests before it takes (`process_events`,
            // `render`). A URL-bar load or New Tab can start in between and
            // only then is this copy older than the navigation on screen.
            if stale_nav(self.accepted_nav.get(), nav_id) {
                return None;
            }
            self.replace_next.set(replace);
            *self.script_nav_initiator.borrow_mut() = initiator;
            return Some((url, from_user));
        }
        let (url, replace, initiator) =
            self.ask(|reply| PageCmd::Input(PageInput::TakeNavigation { reply }))??;
        self.replace_next.set(replace);
        *self.script_nav_initiator.borrow_mut() = initiator;
        Some((url, false))
    }

    /// The tabs the page asked to open since the last call, oldest first (WINDOW-OPEN:
    /// `window.open`, a link or form with another target). The caller opens each as a
    /// new, focused tab. A request from a document the view has since left is dropped.
    /// WINDOW-OPEN: this view's next load of `url` sends `post` (a form's POST to the new tab
    /// this view is, VIEW-PER-TAB).
    pub fn arm_open_post(&self, url: &str, post: rustkit_engine::OpenPost) {
        self.submit(PageCmd::ArmOpenPost { url: url.to_string(), post });
    }

    /// WINDOW-OPEN: this view's next load of `url` is a tab the page at `from` opened (VIEW-PER-TAB).
    pub fn arm_opener(&self, url: &str, from: Option<Url>) {
        self.submit(PageCmd::ArmOpener { url: url.to_string(), from });
    }

    /// WINDOW-OPEN: forget a POST this view armed for `url`: its new tab loads in another view.
    pub fn disarm_open_post(&self, url: &str) {
        self.submit(PageCmd::DisarmOpenPost { url: url.to_string() });
    }

    /// The files the page asked to save since the last call, oldest first.
    pub fn take_downloads(&self) -> Vec<rustkit_engine::PageDownload> {
        if self.content.is_some() {
            self.harvest();
        }
        let files = self.downloads.take();
        for file in &files {
            self.undo_load(file);
        }
        files
    }

    pub fn take_open_requests(&self) -> Vec<rustkit_engine::OpenRequest> {
        if self.content.is_some() {
            self.harvest();
            let accepted = self.accepted_nav.get();
            return std::mem::take(&mut *self.open_requests.borrow_mut())
                .into_iter()
                .filter(|(_, nav_id)| !stale_nav(accepted, *nav_id))
                .map(|(r, _)| r)
                .collect();
        }
        self.ask(|reply| PageCmd::Input(PageInput::TakeOpenRequests { reply }))
            .unwrap_or_default()
    }

    /// WINDOW-CLOSE: what the page may do with its tab's `window.close()`: `opened_by_page`, and
    /// whether the tab has been on one document only (its history here). Sent when it changes.
    pub fn set_close_rights(&self, opened_by_page: bool) -> rustkit_engine::CloseRights {
        let one_document = self.history.borrow().shown.len() <= 1;
        let rights = rustkit_engine::CloseRights { opened_by_page, one_document };
        if self.close_rights.get() != Some(rights) && self.is_open() {
            self.close_rights.set(Some(rights));
            self.submit_queued(PageCmd::SetCloseRights(rights));
        }
        rights
    }

    /// WINDOW-CLOSE: whether the page asked to close its tab since the last call.
    pub fn take_close_request(&self) -> bool {
        if self.content.is_some() {
            self.harvest();
            // Harvested on an earlier pass: a load since (the URL bar, a shared view's next tab) outdates it.
            return self.close_asked.take().is_some_and(|nav_id| !stale_nav(self.accepted_nav.get(), nav_id));
        }
        self.ask(|reply| PageCmd::Input(PageInput::TakeCloseRequest { reply })).unwrap_or(false)
    }

    /// WINDOW-CLOSE: the tab stays open after its page asked to close it; the page's console says `why`.
    pub fn close_refused(&self, why: &str) {
        self.submit_queued(PageCmd::CloseRefused(why.to_string()));
    }

    /// What asked for the navigation [`Self::take_script_navigation`] last
    /// returned, for the log: `kind=... frames=...` (NAV-FORMS), on both the
    /// same-thread and the content-thread path; empty for the user's own and
    /// after a take that returned nothing.
    pub fn script_navigation_initiator(&self) -> String {
        self.script_nav_initiator.borrow().clone()
    }

    /// Whether a content element currently holds focus.
    pub fn has_focused_element(&self) -> bool {
        if self.content.is_some() {
            // The reply would come too late for this key. Answer from the
            // page's last report, and ask again so focus that a script moved
            // is known by the next key.
            let (reply, _rx) = oneshot::channel();
            self.submit(PageCmd::Input(PageInput::HasFocus { reply }));
            self.harvest();
            return self.page_focused.get();
        }
        self.ask(|reply| PageCmd::Input(PageInput::HasFocus { reply }))
            .unwrap_or(false)
    }

    /// Whether the focused content element is a text field: a text
    /// input, a textarea or editable content. Not a link, a button or a
    /// `<select>`, whose Cmd chords stay menu shortcuts.
    pub fn has_focused_text_control(&self) -> bool {
        if self.content.is_some() {
            // As has_focused_element: the page's last report, and ask again.
            let (reply, _rx) = oneshot::channel();
            self.submit(PageCmd::Input(PageInput::HasTextFocus { reply }));
            self.harvest();
            return self.page_focused.get() && self.page_text_focused.get();
        }
        self.ask(|reply| PageCmd::Input(PageInput::HasTextFocus { reply }))
            .unwrap_or(false)
    }

    /// Rebuild layout and repaint after an edit changed a control's value.
    pub fn relayout(&self) {
        self.submit(PageCmd::Relayout);
    }

    /// Focus whatever focusable element sits at these viewport coordinates,
    /// clearing focus when nothing focusable is there. Returns the focused
    /// element's tag name.
    pub fn focus_at_point(&self, x: f32, y: f32) -> Option<String> {
        if self.content.is_some() {
            // The page reports what it focused as PageEvent::Focused, which
            // has_focused_element reads. The tag is only logged.
            let (reply, _rx) = oneshot::channel();
            self.submit(PageCmd::Input(PageInput::FocusAt { x, y, reply }));
            return None;
        }
        self.ask(|reply| PageCmd::Input(PageInput::FocusAt { x, y, reply }))
            .flatten()
    }

    /// Deliver a mouse press at viewport coordinates to the page
    /// (`mousedown`).
    pub fn mouse_down_at_point(&self, x: f32, y: f32) {
        self.mouse_down_with(x, y, 1, false);
    }

    /// A press that is the `clicks`-th of a multi-click (AppKit's
    /// `clickCount`: 2 selects a word and fires `dblclick` on release),
    /// with Shift held or not (CH2.E4).
    pub fn mouse_down_with(&self, x: f32, y: f32, clicks: u32, shift: bool) {
        self.submit(PageCmd::Input(PageInput::MouseDown { x, y, clicks, shift }));
    }

    /// A secondary-button press: the page's `contextmenu`. A press the page
    /// lets through comes back from [`Self::take_context_menu`] (CH2.E4).
    pub fn secondary_down(&self, x: f32, y: f32) {
        self.submit(PageCmd::Input(PageInput::SecondaryDown { x, y }));
    }

    /// The secondary button's release (the menu did not take it).
    pub fn secondary_up(&self, x: f32, y: f32) {
        self.submit(PageCmd::Input(PageInput::SecondaryUp { x, y }));
    }

    /// Deliver a pointer move to viewport coordinates to the page (the
    /// over/out/enter/leave events when the element under it changed, then
    /// `pointermove` and `mousemove`).
    pub fn mouse_move_at_point(&self, x: f32, y: f32) {
        self.submit(PageCmd::Input(PageInput::MouseMove { x, y }));
    }

    /// Tell the page the pointer left the view.
    pub fn mouse_leave(&self) {
        self.submit(PageCmd::Input(PageInput::MouseLeave));
    }

    /// Deliver a mouse release at viewport coordinates to the page
    /// (`mouseup`, `click`), then report the click's default actions: what
    /// it focused and the link to follow unless a listener cancelled it.
    pub fn click_at_point(&self, x: f32, y: f32) -> rustkit_engine::ClickOutcome {
        if self.content.is_some() {
            // The link, if the page allows it, arrives as
            // NavigateRequested and is taken by `take_script_navigation`.
            // The outcome's navigate is left empty so the caller does not
            // load the same URL twice.
            let (reply, _rx) = oneshot::channel();
            self.submit(PageCmd::Input(PageInput::Click { x, y, reply }));
            return rustkit_engine::ClickOutcome::default();
        }
        self.ask(|reply| PageCmd::Input(PageInput::Click { x, y, reply }))
            .unwrap_or_default()
    }

    /// Resolve a click at viewport coordinates to a link URL, if any.
    pub fn link_at_point(&self, x: f32, y: f32) -> Option<String> {
        self.ask(|reply| PageCmd::Input(PageInput::LinkAt { x, y, reply }))
            .flatten()
    }

    /// Scroll the view by a wheel delta in physical pixels.
    ///
    /// Returns true if the scroll offset changed (a re-render is needed).
    /// Wheel events that reach the tao window loop are exactly the ones the
    /// UI-frame WebView did not consume, i.e. the pointer was over content.
    pub fn scroll_by(&self, delta_x: f32, delta_y: f32) -> bool {
        if self.content.is_some() {
            // The page scrolls on its own thread and publishes the moved
            // frame as a commit. Report a change so the caller presents it.
            let (reply, _rx) = oneshot::channel();
            self.submit(PageCmd::Input(PageInput::Scroll {
                dx: delta_x,
                dy: delta_y,
                reply,
            }));
            return true;
        }
        self.ask(|reply| {
            PageCmd::Input(PageInput::Scroll {
                dx: delta_x,
                dy: delta_y,
                reply,
            })
        })
        .unwrap_or(false)
    }

    /// A wheel over a point of the content view: the box under it may take it.
    /// Like `scroll_by` on the page thread: true, and the commit shows it.
    /// `gesture`: a step of a gesture (a trackpad's scroll), which stays on
    /// what the gesture began on; a wheel on its own does not. `began`: the
    /// platform says a gesture begins here (a new scroll sequence).
    pub fn scroll_at(&self, x: f32, y: f32, delta_x: f32, delta_y: f32, gesture: bool, began: bool) -> bool {
        if self.content.is_some() {
            self.harvest();
            let mark = self.wheel_mark.take();
            let window = if gesture && !self.app_owned.get() && self.surface.is_some() {
                self.latest_commit.borrow_mut().as_mut()
                    .filter(|frame| !stale_nav(self.accepted_nav.get(), frame.nav_generation))
                    .map(|frame| self.window_scroll.borrow_mut().step(
                        frame, (x, y), (delta_x, delta_y), began, mark,
                    ))
            } else {
                self.window_scroll.borrow_mut().end();
                None
            };
            let moved = window.is_some_and(|s| s.moved());
            if !moved {
                if let Some(mark) = mark {
                    self.submit(PageCmd::NoteInput { at: mark.at, seq: mark.seq, kind: mark.kind });
                }
            }
            // Queue adoption ahead of the next click. Drawing uses the
            // list already held here, even when the page is stuck in JS.
            self.submit(PageCmd::Input(PageInput::ScrollAt {
                x, y, dx: delta_x, dy: delta_y, gesture, began, window,
            }));
            if moved {
                self.present_latest();
            }
            return true;
        }
        self.scroll_by(delta_x, delta_y)
    }

    /// Load HTML content directly.
    pub fn load_html_internal(&self, html: &str) -> HiWaveResult<()> {
        self.load_html_doc(html, false)
    }

    /// Load one of the app's own pages (the report page) into this web
    /// content view. That document gets a `window.ipc` whose messages come
    /// back from [`Self::take_internal_reads`]; the app answers the ones it
    /// serves with [`Self::answer_internal_read`]. Only the app calls this,
    /// with a document it built itself.
    pub fn load_internal_page(&self, html: &str) -> HiWaveResult<()> {
        self.load_html_doc(html, true)
    }

    /// What the internal page posted since the last call, oldest first,
    /// each with the navigation id of the document that posted it.
    pub fn take_internal_reads(&self) -> Vec<(u64, String)> {
        if self.content.is_some() {
            self.harvest();
        } else {
            self.drop_events();
        }
        std::mem::take(&mut *self.internal_reads.borrow_mut())
    }

    /// Answer a read of navigation `nav_id`. The page drops it unless it
    /// still shows that internal page.
    pub fn answer_internal_read(&self, nav_id: u64, response_json: String) {
        if let Some(thread) = &self.content {
            thread.answer_internal_read(nav_id, response_json);
        } else {
            self.submit(PageCmd::AnswerInternalRead { nav_id, response_json });
        }
    }

    /// The page's answer to `script`, waiting for it on either path. Tests only.
    #[cfg(test)]
    pub(crate) fn read_for_test(&self, script: &str) -> String {
        let Some(thread) = &self.content else {
            return self.execute_script_sync(script).unwrap_or_default();
        };
        let mut rx = thread.eval(script);
        let deadline = Instant::now() + crate::EVENT_LIMIT;
        loop {
            if let Ok(answer) = rx.try_recv() {
                return answer.unwrap_or_default();
            }
            assert!(Instant::now() < deadline, "the page did not answer {script}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn load_html_doc(&self, html: &str, internal_page: bool) -> HiWaveResult<()> {
        self.cancel_load();
        self.revive();
        self.recovery.failed_url.borrow_mut().take();
        self.recovery.asked_url.borrow_mut().take();
        if self.app_owned.get() {
            *self.recovery.app_page.borrow_mut() = Some(html.to_string());
        }
        if let Some(thread) = &self.content {
            let _rx = if internal_page {
                thread.load_internal_page(html)
            } else {
                thread.load_html(html)
            };
            // Events the old page sent before this (a script navigation just
            // before New Tab) are stale from here, as after `navigate`.
            // Drop one harvest already copied out of the queue; `stale`
            // only filters what is still queued.
            self.accepted_nav.set(thread.last_nav_id());
            let _ = self.script_nav.borrow_mut().take();
            // The new document has nothing focused until it says otherwise.
            self.page_focused.set(false);
            self.page_text_focused.set(false);
            self.live_clock.set(Instant::now());
            return Ok(());
        }
        if self.view_id.is_some() {
            match self.ask(|reply| PageCmd::LoadHtml {
                html: html.to_string(),
                nav_id: 0,
                internal_page,
                reply,
            }) {
                Some(Ok(())) => {}
                Some(Err(e)) => return Err(hiwave_core::HiWaveError::WebView(e)),
                None => {
                    return Err(hiwave_core::HiWaveError::WebView(
                        "page did not answer LoadHtml".to_string(),
                    ))
                }
            }
        }
        self.live_clock.set(Instant::now());
        Ok(())
    }

    /// Set the bounds of the view.
    ///
    /// The view and its surface take the size now; the layout and the
    /// page's `resize` event come once, on this turn's live step, however
    /// many sizes a drag delivered since the last one (H9: every size laid
    /// the page out in full before the next was read).
    pub fn set_bounds_internal(&self, bounds: Bounds) -> HiWaveResult<()> {
        if !self.is_open() {
            return Ok(());
        }
        let scale = self.live_backing();
        self.backing.set(scale);
        self.recovery.bounds.set(Some(bounds));
        if let Some(thread) = &self.content {
            if let Some(surface) = &self.surface {
                surface
                    .borrow_mut()
                    .resize(bounds)
                    .map_err(|e| hiwave_core::HiWaveError::WebView(e.to_string()))?;
            }
            thread.resize(bounds, scale);
            // The page lays out when it next yields. Until then the last
            // commit is drawn at the new size: top-left, canvas colour in
            // the area the old layout does not cover.
            self.present_latest();
            return Ok(());
        }
        if self.is_loading() {
            // A load holds the engine: the size waits for its end.
            self.pending_bounds.set(Some(bounds));
            return Ok(());
        }
        match self.ask(|reply| PageCmd::Resize {
            bounds,
            scale,
            reply,
        }) {
            Some(Ok(())) => Ok(()),
            Some(Err(e)) => Err(hiwave_core::HiWaveError::WebView(e)),
            None => Err(hiwave_core::HiWaveError::WebView(
                "page did not answer Resize".to_string(),
            )),
        }
    }

    /// Device px per point of the display this view's window is on.
    fn live_backing(&self) -> f64 {
        #[cfg(feature = "test-hooks")]
        if let Some(scale) = std::env::var("HIWAVE_TEST_BACKING").ok().and_then(|v| v.parse().ok()) {
            return scale;
        }
        #[cfg(target_os = "macos")]
        if let Some(scale) = rustkit_viewhost::raw_view_backing_scale(self.host_view) {
            return scale;
        }
        self.backing.get()
    }

    /// The window moved to a display of another scale: the page is laid out and drawn for it.
    fn follow_display(&self) {
        let (from, to) = (self.backing.get(), self.live_backing());
        if to != from {
            if let Some(bounds) = self.recovery.bounds.get() {
                info!(from, to, width = bounds.width, height = bounds.height, "Display scale changed (size in points)");
                let _ = self.set_bounds_internal(bounds);
            }
        }
    }

    /// Get the current title.
    pub fn title(&self) -> Option<String> {
        self.current_title.borrow().clone()
    }

    /// Load HTML content (WRY compatibility method).
    pub fn wry_load_html(&self, html: &str) -> Result<(), String> {
        self.load_html_internal(html)
            .map_err(|e| format!("Failed to load HTML: {}", e))
    }

    /// [`Self::wry_load_url_by`] the user.
    #[cfg(test)]
    pub fn wry_load_url(&self, url: &str) -> Result<(), String> {
        self.wry_load_url_by(url, crate::NavInitiator::Browser)
    }

    /// Load `url`, asked for by `by`.
    pub(crate) fn wry_load_url_by(&self, url: &str, by: crate::NavInitiator) -> Result<(), String> {
        let parsed = Url::parse(url).map_err(|e| format!("Invalid URL: {}", e))?;

        // Update cached URL
        *self.current_url.borrow_mut() = Some(url.to_string());
        let entry = self.history.borrow().shown.entry_for(&parsed, self.replace_next.take());
        self.load_entry(entry, &parsed, by.load_by());
        Ok(())
    }

    /// Evaluate script (WRY compatibility method).
    pub fn wry_evaluate_script(&self, script: &str) -> Result<(), String> {
        self.execute_script_sync(script);
        Ok(())
    }

    /// The tab's mute: every media element on the page.
    pub fn mute_media(&self, muted: bool) {
        let script = crate::tab_views::mute_script(muted);
        match &self.content {
            Some(thread) if muted => thread.mute(&script),
            _ => drop(self.execute_script_sync(&script)),
        }
    }

    /// Set bounds (WRY compatibility method).
    pub fn wry_set_bounds(&self, rect: crate::Rect) -> Result<(), String> {
        use rustkit_viewhost::Bounds;
        let bounds = Bounds::new(
            rect.position.to_logical::<f64>(1.0).x as i32,
            rect.position.to_logical::<f64>(1.0).y as i32,
            rect.size.to_logical::<f64>(1.0).width as u32,
            rect.size.to_logical::<f64>(1.0).height as u32,
        );
        self.set_bounds_internal(bounds)
            .map_err(|e| format!("Failed to set bounds: {}", e))
    }

    /// The host `NSView`'s pointer (0 when there is none): for stacking
    /// and the chrome's region (CH3.A3).
    pub fn host_view_raw(&self) -> isize {
        self.host_view
    }

    /// Get the view ID.
    pub fn view_id(&self) -> Option<EngineViewId> {
        self.view_id
    }

    /// Start loading a URL. On the content thread the command is queued and
    /// this returns at once. Flag off, the event loop drives the load
    /// ([`Self::step_load`]); a load already in progress is cancelled first.
    /// Without a live runtime the load runs to its end here, as before.
    fn load_url_blocking(&self, url: &str, by: LoadBy) {
        let parsed = match Url::parse(url) {
            Ok(u) => u,
            Err(e) => {
                error!(error = %e, url = url, "Invalid URL");
                return;
            }
        };
        self.cancel_load();
        self.revive();
        self.recovery.failed_url.borrow_mut().take();
        *self.recovery.asked_url.borrow_mut() = Some(url.to_string());
        self.chrome_updates.borrow_mut().settled = false;

        if let Some(thread) = &self.content {
            // Signal cancel and the interrupt before the command is queued.
            let nav_id = thread.navigate_by(parsed, by);
            self.accepted_nav.set(nav_id);
            // Same as New Tab: a script navigation already harvested from
            // the page being replaced must not be taken on the next turn.
            let _ = self.script_nav.borrow_mut().take();
            self.page_focused.set(false);
            self.page_text_focused.set(false);
            *self.loading.borrow_mut() = true;
            self.live_clock.set(Instant::now());
            return;
        }
        let Some(endpoint) = self.endpoint.as_ref().filter(|_| self.is_open()) else { return };
        // The load before this one has ended, and with it its hold on the
        // page: apply what was queued meanwhile (a tab switch's
        // `SetStorageTab`, #1839 R1) before the new document binds. The new
        // load takes the endpoint directly and would not read it first.
        if let Ok(mut idle) = endpoint.try_borrow_mut() {
            idle.drain(self.live_runtime.as_ref());
            drop(idle);
            self.drop_events();
        }

        if self.live_runtime.is_none() {
            // Returns after DOMContentLoaded when an inserted script is still
            // arriving. Live turns (`process_events`) run the chain one script
            // at a time and send PageLoaded at the end. A page with no inserted
            // script still finishes inside this call. `nav_id` 0 lets the engine
            // allocate the id its cancel path reads.
            self.submit(PageCmd::Navigate {
                url: parsed,
                nav_id: 0,
                by,
            });
            // The new page's clock starts now: the time the load took is not
            // time its timers have waited.
            self.live_clock.set(Instant::now());
            return;
        }

        let canceller = endpoint
            .try_borrow()
            .ok()
            .and_then(|endpoint| endpoint.nav_canceller());
        let endpoint = Rc::clone(endpoint);
        let future = Box::pin(async move {
            let Ok(mut endpoint) = endpoint.try_borrow_mut() else {
                warn!("Load not started: the engine is busy");
                return;
            };
            // `nav_id` 0 lets the engine allocate the id its cancel path
            // reads.
            endpoint.navigate(parsed, 0, by).await;
        });
        *self.pending_load.borrow_mut() = Some(PendingLoad {
            future,
            canceller,
            started: Instant::now(),
        });
        // The first slice runs now: a page that answers at once loads in
        // the same wake, as it did when the load blocked.
        self.step_load();
    }

    /// Whether a load is in progress on this thread (flag off).
    pub fn is_loading(&self) -> bool {
        self.pending_load.borrow().is_some()
    }

    /// Whether the page is loading, as the chrome's spinner shows it: a load
    /// the event loop drives, or one the content thread last reported.
    pub fn page_loading(&self) -> bool {
        self.is_loading() || *self.loading.borrow()
    }

    /// Poll the load in progress for at most [`LOAD_SLICE`] (call this in
    /// the event loop). Returns true while the load goes on: the caller
    /// returns to tao and wakes again soon. Always false on the content
    /// thread, which loads on its own.
    pub fn step_load(&self) -> bool {
        let Some(runtime) = self.live_runtime.as_ref() else { return false };
        let done = {
            let mut slot = self.pending_load.borrow_mut();
            let Some(load) = slot.as_mut() else { return false };
            runtime
                .block_on(async { tokio::time::timeout(LOAD_SLICE, load.future.as_mut()).await })
                .is_ok()
        };
        if !done {
            return true;
        }
        if let Some(load) = self.pending_load.borrow_mut().take() {
            debug!(ms = load.started.elapsed().as_millis() as u64, "Load finished");
        }
        self.load_ended();
        false
    }

    /// Stop the load in progress (the user's Stop). Returns whether there
    /// was one.
    ///
    /// On the content thread the interrupt is stored before this returns,
    /// including while the page is not reading commands.
    ///
    /// Flag off, a load that yielded after `DOMContentLoaded` has no future
    /// here any more, but the engine still finishes it from the live turns:
    /// that one is stopped in the engine, and its `load` never fires (#727
    /// R1 H2).
    pub fn stop_load(&self) -> bool {
        if let Some(thread) = &self.content {
            thread.stop();
            self.page_did_not_come();
            return self.loading.replace(false);
        }
        if self.is_loading() {
            self.cancel_load();
            return true;
        }
        if !self.load_tail_open() {
            return false;
        }
        let _ = self.ask(|reply| PageCmd::Stop { reply });
        true
    }

    /// The load on its way is over: where Back and Forward lead goes by the
    /// page on screen again.
    fn page_did_not_come(&self) {
        if self.history.borrow().shown.waits() {
            self.chrome_updates.borrow_mut().history = true;
        }
    }

    /// Whether a flag-off load yielded after `DOMContentLoaded` and its
    /// tail is still open.
    fn load_tail_open(&self) -> bool {
        self.endpoint
            .as_ref()
            .and_then(|endpoint| endpoint.try_borrow().ok().map(|e| e.load_tail_open()))
            .unwrap_or(false)
    }

    /// Cancel the load in progress, if any, and let it unwind: a cancelled
    /// load ends at its next wait. One that has not ended within
    /// [`CANCEL_UNWIND`] is dropped where it stands.
    fn cancel_load(&self) {
        let Some(mut load) = self.pending_load.borrow_mut().take() else { return };
        if let Some(canceller) = load.canceller.as_ref() {
            canceller.cancel_current();
        }
        if let Some(runtime) = self.live_runtime.as_ref() {
            if runtime
                .block_on(async { tokio::time::timeout(CANCEL_UNWIND, load.future.as_mut()).await })
                .is_err()
            {
                warn!("A cancelled load did not end; dropped");
            }
        }
        drop(load);
        self.load_ended();
    }

    /// After a load, finished or cancelled: the size set meanwhile, and a
    /// page clock that starts now (the time the load took is not time its
    /// timers have waited).
    fn load_ended(&self) {
        if let Some(bounds) = self.pending_bounds.take() {
            if let Err(e) = self.set_bounds_internal(bounds) {
                debug!(error = %e, "bounds after the load failed");
            }
        }
        self.drop_events();
        self.live_clock.set(Instant::now());
        if let Some(on) = self.pending_attach.take() {
            let _ = self.devtools_ask(rustkit_engine::DevtoolsQuery::Attach(on));
        }
    }

    /// Run `script` and hand back its answer on a receiver, on either path:
    /// the content thread answers after the page's current turn; the inline
    /// page answers before this returns. A closed receiver: no answer.
    pub fn eval_answer(&self, script: &str) -> oneshot::Receiver<Result<String, String>> {
        if let Some(thread) = &self.content {
            return thread.eval(script);
        }
        let (tx, rx) = oneshot::channel();
        if let Some(answer) = self.ask(|reply| PageCmd::Eval { script: script.to_string(), reply }) {
            let _ = tx.send(answer);
        }
        rx
    }

    /// Execute JavaScript synchronously on the flag-off path. The content
    /// thread queues the script and returns `None` without waiting.
    pub fn execute_script_sync(&self, script: &str) -> Option<String> {
        if self.content.is_some() {
            let _rx = self.content.as_ref().unwrap().eval(script);
            return None;
        }
        match self.ask(|reply| PageCmd::Eval {
            script: script.to_string(),
            reply,
        }) {
            Some(Ok(result)) => Some(result),
            Some(Err(e)) => {
                debug!(error = %e, "Script execution failed");
                None
            }
            None => None,
        }
    }

    // The developer tools (`devtools_panel`): on-demand, bounded questions
    // about the page's last committed DOM and layout, answered on the
    // page's own thread, and console reads, answered by the devtools thread
    // from the view's Inspector without the page (T6a). Nothing here waits
    // for the answer.

    /// Ask a developer-tools question. The answer arrives on the receiver:
    /// from the devtools thread for a console read; otherwise before this
    /// returns on the same-thread path, after the page's current turn on
    /// the content thread. A closed receiver means no answer (a closed
    /// view, or a load holding the same-thread page).
    pub fn devtools_ask(&self, query: rustkit_engine::DevtoolsQuery) -> oneshot::Receiver<rustkit_engine::DevtoolsAnswer> {
        if let Some(thread) = self.content.as_ref().filter(|_| self.is_open()) {
            return thread.devtools_ask(query);
        }
        let page = self
            .endpoint
            .as_ref()
            .filter(|_| self.is_open())
            .and_then(|endpoint| endpoint.try_borrow().ok().and_then(|e| Some((e.inspector()?, e.devtools_counters()))));
        // Not `page`: a load holding the endpoint must not drop the read.
        let held = self.devtools_page.as_ref().filter(|_| self.is_open());
        if let (rustkit_engine::DevtoolsQuery::Console { since }, Some((inspector, counters))) = (&query, held) {
            // The answer arrives on the devtools thread, after this returns:
            // the window is woken for it as on the content thread (#803
            // review (1)), or an idle page's line waits for an unrelated wake.
            return rustkit_engine::devtools_ask_console(Arc::clone(inspector), *since, Some(Arc::clone(counters)));
        }
        // An open panel is woken when the view records (T6b). A load holding
        // the endpoint drops the command, so it is asked again at the end.
        if let rustkit_engine::DevtoolsQuery::Attach(on) = query {
            match &page {
                Some((inspector, counters)) => rustkit_engine::devtools_watch(inspector, counters, on),
                None if self.endpoint.is_some() && self.is_open() => self.pending_attach.set(Some(on)),
                None => {}
            }
        }
        let (reply, rx) = oneshot::channel();
        self.submit(PageCmd::Devtools { query, reply });
        rx
    }

    /// The view's Inspector, for reads that need not ask the page. Only
    /// its atomic [`watermark`](rustkit_engine::Inspector::watermark) is
    /// read on the window thread: sinks run under its lock.
    pub fn devtools_inspector(&self) -> Option<std::sync::Arc<rustkit_engine::Inspector>> {
        if !self.is_open() {
            return None;
        }
        if let Some(thread) = self.content.as_ref() {
            return thread.devtools_inspector();
        }
        self.devtools_page.as_ref().map(|(inspector, _)| Arc::clone(inspector))
    }

    /// An error line in the page's console from the browser (as Chrome
    /// logs a navigation it does not follow), not run as page script.
    /// Without a console (none recorded yet) only the app log has it.
    pub fn report_console_error(&self, message: &str) {
        if let Some(inspector) = self.devtools_inspector() {
            inspector.console(rustkit_engine::ConsoleLevel::Error, message, None);
        }
    }

    /// Run the console's `code` in the page: the value, or the error. A
    /// page that reaches it at or past `deadline` cancels it (T6c).
    pub fn devtools_eval(&self, code: &str, deadline: std::time::Instant) -> oneshot::Receiver<Result<String, String>> {
        let (reply, rx) = oneshot::channel();
        self.submit(PageCmd::DevtoolsEval { script: code.to_string(), deadline, reply });
        rx
    }
}

impl Drop for RustKitView {
    fn drop(&mut self) {
        self.cancel_load();
        if self.closed.replace(true) {
            return;
        }
        if let Some(id) = self.input_view() {
            rustkit_viewhost::retire_accessibility(id);
        }
        if let Some(thread) = &self.content {
            thread.shutdown();
            self.view_id = None;
            return;
        }
        if self.view_id.is_some() {
            // `submit` refuses a closed view. Close still has to be applied
            // on this thread, and it must not wait on a content thread.
            if let Some(handle) = &self.handle {
                handle.send(PageCmd::Close);
                if let Some(endpoint) = &self.endpoint {
                    endpoint.borrow_mut().drain(self.live_runtime.as_ref());
                }
            }
            self.view_id = None;
        }
    }
}

impl RustKitView {
    /// PAGE-RECOVERY: when this view's page thread has panicked or hangs,
    /// give the view a new one that shows what happened and offers Reload.
    /// The other views have their own threads and go on. An unloaded view stays empty: its next
    /// load gives it the new thread ([`Self::revive`]).
    fn recover(&self) {
        if self.unloaded() {
            return;
        }
        if let Some(failure) = self.content.as_ref().and_then(|thread| thread.failure()) {
            self.replace_failed(failure);
        }
    }

    fn replace_failed(&self, failure: PageFailure) {
        if !self.is_open() {
            return;
        }
        let recent = {
            let mut restarts = self.recovery.restarts.borrow_mut();
            restarts.retain(|at| at.elapsed() < RESTART_WINDOW);
            restarts.len()
        };
        let asked = self.recovery.asked_url.borrow().clone();
        // The tab is at the page that failed, not at the one before it: Back and Reload go by that.
        if asked.as_deref().and_then(|url| Url::parse(url).ok()).is_some_and(|url| self.history.borrow_mut().shown.broke(&url)) {
            self.chrome_updates.borrow_mut().history = true;
        }
        let url = self.recovery.failed_url.borrow().clone();
        let url = url.or(asked).or_else(|| self.current_url.borrow().clone());
        if recent >= RESTARTS_MAX || !self.restart_page(failure) {
            // Left alone. Its load is over; said once, though every wake finds the failed thread.
            let asked = self.recovery.asked_url.borrow_mut().take().is_some();
            if self.loading.replace(false) || asked {
                self.chrome_updates.borrow_mut().loading = Some(false);
                self.settle_on_failed(url.as_deref());
            }
            *self.recovery.failed_url.borrow_mut() = url;
            return;
        }
        if self.app_owned.get() {
            let page = self.recovery.app_page.borrow().clone();
            if let Some(html) = page {
                let _ = self.load_html_doc(&html, false);
                self.recovery.restarted.set(true);
            }
            return;
        }
        let _ = self.load_html_doc(&failed_page_html(failure, url.as_deref()), false);
        self.settle_on_failed(url.as_deref());
        *self.recovery.failed_url.borrow_mut() = url;
    }

    /// The address bar shows the page that failed; an address still pending is over.
    fn settle_on_failed(&self, url: Option<&str>) {
        let mut updates = self.chrome_updates.borrow_mut();
        updates.settled = true;
        if let Some(url) = url.filter(|u| Url::parse(u).is_ok_and(|u| shown_in_address_bar(&u))) {
            updates.url = Some(url.to_string());
        }
    }

    /// A new page thread in place of the failed one, told what the old one
    /// knew about the window. The page itself is empty.
    fn restart_page(&self, failure: PageFailure) -> bool {
        let Some(thread) = &self.content else { return false };
        self.recovery.restarts.borrow_mut().push(Instant::now());
        let bounds = self.recovery.bounds.get().unwrap_or(Bounds::new(0, 0, 800, 600));
        if let Err(e) = thread.restart(bounds) {
            error!(error = ?e, "The page's thread could not be started again");
            return false;
        }
        warn!(?failure, app_owned = self.app_owned.get(), "Page failed; its view has a new page thread");
        // Every load after this has a newer id than anything the old page sent.
        self.accepted_nav.set(thread.last_nav_id());
        *self.loading.borrow_mut() = false;
        self.chrome_updates.borrow_mut().loading = Some(false);
        let _ = self.dialog.borrow_mut().take();
        self.context_menu.set(None);
        // WINDOW-CLOSE: the new page thread knows no rights; the next turn sends them.
        self.close_rights.set(None);
        self.close_asked.set(None);
        self.ipc_inbox.borrow_mut().clear();
        self.internal_reads.borrow_mut().clear();
        self.backing.set(self.live_backing());
        thread.resize(bounds, self.backing.get());
        if self.app_owned.get() {
            thread.set_app_owned(true);
        }
        if let Some(tab) = self.page_tab.get() {
            thread.enqueue(PageCmd::SetStorageTab { tab });
        }
        if !*self.visible.borrow() {
            thread.enqueue(PageCmd::SetVisible { visible: false });
        }
        if self.accessibility_on.get() {
            thread.enqueue(PageCmd::SetAccessibility { on: true });
        }
        true
    }

    /// Before the person's own load: a page that failed gets its new thread
    /// now, however often it has failed.
    fn revive(&self) {
        if let Some(failure) = self.content.as_ref().and_then(|thread| thread.failure()) {
            self.restart_page(failure);
        }
    }

    /// Whether this app-owned view was restarted since the last call: its
    /// page is new and the app's state must be sent again.
    pub fn take_restarted(&self) -> bool {
        self.recovery.restarted.take()
    }

    fn harvest(&self) {
        let Some(thread) = &self.content else {
            return;
        };
        self.recover();
        let (accepted, unloaded) = (self.accepted_nav.get(), self.unloaded());
        for event in thread.poll() {
            if stale(accepted, unloaded, &event) {
                continue;
            }
            match event {
                PageEvent::Commit(mut commit) => {
                    // A commit the window has not drawn yet hands its
                    // inputs on to this one (LAT1c).
                    let mut latest = self.latest_commit.borrow_mut();
                    if let Some(older) = latest.as_mut() {
                        commit.absorb_undrawn(older);
                    }
                    self.window_scroll.borrow_mut().reconcile(&mut commit);
                    *latest = Some(commit);
                    self.needs_present.set(true);
                }
                PageEvent::Title { text, .. } => {
                    self.chrome_updates.borrow_mut().title = Some(text.clone());
                    *self.current_title.borrow_mut() = Some(text);
                }
                PageEvent::Url { url, .. } => {
                    if shown_in_address_bar(&url) {
                        self.chrome_updates.borrow_mut().url = Some(url.to_string());
                    }
                    *self.current_url.borrow_mut() = Some(url.to_string());
                }
                PageEvent::LoadState { state, nav_id } => {
                    if !matches!(state, LoadState::Started) {
                        self.recovery.asked_url.borrow_mut().take();
                    }
                    if state == LoadState::Committed {
                        // Its `Url` came just before.
                        let url = self.current_url.borrow().as_deref().and_then(|url| Url::parse(url).ok());
                        if url.is_some_and(|url| self.history.borrow_mut().shown.arrived(nav_id, &url)) {
                            self.chrome_updates.borrow_mut().history = true;
                        }
                    }
                    if matches!(state, LoadState::Complete | LoadState::Failed { .. }) {
                        self.page_did_not_come();
                    }
                    let mut updates = self.chrome_updates.borrow_mut();
                    match &state {
                        LoadState::Started => {
                            updates.started = true;
                            updates.loading = Some(true);
                            updates.settled = false;
                        }
                        LoadState::Committed => {
                            updates.settled = true;
                            self.emptied.set(false);
                        }
                        LoadState::Complete => {
                            updates.loading = Some(false);
                            updates.settled = true;
                            let url = self.current_url.borrow().clone();
                            if let Some(url) = url.filter(|u| Url::parse(u).is_ok_and(|u| shown_in_address_bar(&u))) {
                                updates.finished = Some(url);
                            }
                        }
                        LoadState::Failed { .. } => {
                            updates.loading = Some(false);
                            updates.settled = true;
                        }
                    }
                    *self.loading.borrow_mut() = matches!(state, LoadState::Started | LoadState::Committed);
                }
                PageEvent::NavigateRequested {
                    url,
                    replace,
                    from_user,
                    nav_id,
                    initiator,
                } => {
                    *self.script_nav.borrow_mut() = Some((url, replace, from_user, nav_id));
                    *self.harvested_initiator.borrow_mut() = initiator;
                }
                PageEvent::OpenTab { url, opener, initiator, post, from, nav_id } => {
                    self.open_requests
                        .borrow_mut()
                        .push((rustkit_engine::OpenRequest { url, opener, initiator, post, from }, nav_id));
                }
                PageEvent::CloseRequested { nav_id } => self.close_asked.set(Some(nav_id)),
                PageEvent::Download(file) => self.downloads.borrow_mut().push(file),
                PageEvent::Focused(focused) => self.page_focused.set(focused),
                PageEvent::TextFocused(text) => self.page_text_focused.set(text),
                PageEvent::Ipc { payload, .. } => self.ipc_inbox.borrow_mut().push(payload),
                PageEvent::InternalRead { payload, nav_id } => {
                    self.internal_reads.borrow_mut().push((nav_id, payload))
                }
                PageEvent::KeyEquivalentDone { token, claimed } => {
                    rustkit_viewhost::finish_key_equivalent(token, claimed);
                }
                PageEvent::TextInput(state) => self.mirror_text_input(state),
                PageEvent::Accessibility(tree) => self.keep_accessibility(tree),
                PageEvent::Cursor(_) | PageEvent::Tooltip(_) | PageEvent::ContextMenu { .. } => {
                    self.pointer_event(&event)
                }
                PageEvent::Dialog { request, reply } => self.page_dialog(request, reply),
                PageEvent::Unresponsive | PageEvent::Closed => {}
            }
        }
    }

    /// DIALOGS: a dialog the page asked for. The test hook answers it at
    /// once ([`test_dialog_answer`]); otherwise it waits for the window.
    fn page_dialog(&self, request: DialogRequest, reply: DialogReply) {
        if let Some(answer) = test_dialog_answer() {
            info!(kind = ?request.kind, answer = answer_word(&answer), "Dialog auto-answered (test hook)");
            reply.answer(answer);
            return;
        }
        // #1838 R2: a view with no window to show the sheet on (a headless
        // view) cancels at once, as before dialogs were shown; the page never
        // waits on a dialog nobody can see.
        if self.host_view == 0 {
            info!(kind = ?request.kind, "Dialog cancelled: the view has no window");
            reply.answer(DialogAnswer::Dismiss);
            return;
        }
        info!(kind = ?request.kind, message_len = request.message.len(), frame = request.frame, "Dialog waiting for the window");
        *self.dialog.borrow_mut() = Some((request, reply));
    }

    /// DIALOGS: whether the page has a dialog the window has not shown.
    pub fn dialog_waiting(&self) -> bool {
        self.dialog.borrow().is_some()
    }

    /// DIALOGS: the page's dialog the window has not shown, while the page
    /// still waits on it (one it gave up on is dropped here).
    pub fn take_dialog(&self) -> Option<(DialogRequest, DialogReply)> {
        self.dialog.borrow_mut().take().filter(|(_, reply)| !reply.abandoned())
    }

    /// CH3.A8: once a turn, keep the page's accessibility tree coming
    /// while an assistive client listens to this view, and stop it once the
    /// client has been quiet for the listen window. With nobody listening
    /// this is one map lookup; the page builds nothing.
    pub fn sync_accessibility(&self) {
        let Some(id) = self.input_view() else { return };
        self.set_accessibility(rustkit_viewhost::accessibility_wanted(id));
    }

    /// Start (`on`) or stop the page's accessibility trees. Stopping drops
    /// the tree the view answers from: an answer from a stale tree would
    /// be wrong, an empty view is only late.
    pub fn set_accessibility(&self, on: bool) {
        if self.accessibility_on.get() == on || !self.is_open() {
            return;
        }
        self.accessibility_on.set(on);
        self.submit(PageCmd::SetAccessibility { on });
        if !on {
            self.accessibility.borrow_mut().take();
            if let Some(id) = self.input_view() {
                rustkit_viewhost::set_accessibility_tree(id, None);
            }
        }
    }

    /// The newest accessibility tree the page sent (the tests read it; the
    /// window hands it to the view host as it arrives).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn accessibility_tree(&self) -> Option<Arc<rustkit_viewhost::AxSnapshot>> {
        self.harvest();
        self.accessibility.borrow().clone()
    }

    /// The tree to answer a client's question from now, waiting at most
    /// `wait`: one the page builds for it, else the newest one it sent.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn accessibility_tree_now(&self, wait: Duration) -> Option<Arc<rustkit_viewhost::AxSnapshot>> {
        use rustkit_viewhost::AccessibilitySource;
        let built = self
            .content
            .as_ref()
            .and_then(|thread| thread.accessibility_source().build(wait));
        built.or_else(|| self.accessibility.borrow().clone())
    }

    /// The page's accessibility generation now (the tests read it).
    #[cfg(test)]
    pub fn accessibility_generation(&self) -> Option<u64> {
        use rustkit_viewhost::AccessibilitySource;
        self.content
            .as_ref()
            .map(|thread| thread.accessibility_source().generation())
    }

    /// Do what an assistive client asked of a node (CH3.A8): through the
    /// page's own activation and focus paths, so its listeners run.
    pub fn accessibility_action(&self, action: rustkit_viewhost::AxAction) {
        self.submit(PageCmd::Input(PageInput::Accessibility(action)));
    }

    fn keep_accessibility(&self, tree: Arc<rustkit_viewhost::AxSnapshot>) {
        if !self.accessibility_on.get() || self.emptied.get() {
            return;
        }
        // Never an older tree over a newer one (the view host drops it too).
        if self
            .accessibility
            .borrow()
            .as_ref()
            .is_some_and(|held| tree.generation < held.generation)
        {
            return;
        }
        if let Some(id) = self.input_view() {
            rustkit_viewhost::set_accessibility_tree(id, Some(tree.clone()));
        }
        *self.accessibility.borrow_mut() = Some(tree);
    }

    /// Keep the page's text-input state where the content view's input
    /// method can read it synchronously (CH2.E3).
    fn mirror_text_input(&self, state: Option<rustkit_engine::TextInputState>) {
        let Some(surface) = &self.surface else {
            return;
        };
        let mirror = state.map(|s| rustkit_viewhost::TextInputMirror {
            marked: s.marked,
            selected: s.selected,
            caret: s.caret.map(|c| (c.x as f64, c.y as f64, c.height as f64)),
        });
        rustkit_viewhost::set_text_input_state(surface.borrow().viewhost_id(), mirror);
    }

    /// What the pointer is over (CH2.E4): the cursor and the tooltip go to
    /// the content view at once; a context menu waits for the event loop.
    fn pointer_event(&self, event: &PageEvent) {
        match event {
            #[cfg(target_os = "macos")]
            PageEvent::Cursor(css) => rustkit_viewhost::set_view_cursor(self.host_view, css),
            #[cfg(target_os = "macos")]
            PageEvent::Tooltip(title) => rustkit_viewhost::set_view_tooltip(self.host_view, title.as_deref()),
            PageEvent::ContextMenu { x, y } => self.context_menu.set(Some((*x, *y))),
            _ => {}
        }
    }

    /// Where the page let a right press through since the last call: the
    /// browser shows its context menu there (CH2.E4).
    pub fn take_context_menu(&self) -> Option<(f32, f32)> {
        self.harvest();
        self.context_menu.take()
    }

    /// The content `NSView`, for a native menu shown over it.
    pub fn host_view(&self) -> isize {
        self.host_view
    }

    /// The picture on screen may outlive its document for `picture_hold`, so
    /// a page that draws soon replaces it without a blank frame between. Not
    /// if the next page may not keep it (`ContentThread::cleared_nav`).
    /// After that the view is empty until the new page draws. How long until
    /// then, while the old picture is held.
    fn clear_left_page(&self) -> Option<Duration> {
        let thread = self.content.as_ref()?;
        let current = thread.committed_nav();
        let mut latest = self.latest_commit.borrow_mut();
        if latest.as_ref().is_none_or(|frame| frame.document >= current) {
            self.clear_at.set(None);
            return None;
        }
        let now = Instant::now();
        let at = self.clear_at.get().unwrap_or(now + self.picture_hold.get());
        let kept = latest.as_ref().is_some_and(|frame| frame.document >= thread.cleared_nav());
        if kept && now < at {
            self.clear_at.set(Some(at));
            return Some(at - now);
        }
        self.clear_at.set(None);
        *latest = latest.take().map(|frame| rustkit_engine::FrameCommit { document: current, ..frame.emptied() });
        self.needs_present.set(true);
        None
    }

    fn present_latest(&self) {
        let _ = self.clear_left_page();
        self.needs_present.set(false);
        let Some(commit) = self.latest_commit.borrow().clone() else {
            return;
        };
        let Some(surface) = &self.surface else {
            return;
        };
        let presented = surface.borrow_mut().present_commit(&commit);
        // Measured (or counted `no_frame`) by that call: a redraw of this
        // commit (a resize) must not measure its inputs again (LAT1c).
        if let Some(latest) = self.latest_commit.borrow_mut().as_mut() {
            latest.presented();
        }
        // The presenter reports the first failure and the recovery. Logging
        // every retry here would block the window on console output.
        if presented.is_err() {
            self.needs_present.set(true);
            return;
        }
        // The region follows the frame just presented, on this same turn.
        self.apply_region(&commit);
    }

    /// Stack this view over the views below it as a *region* (CH3.A3b,
    /// `trench/chrome/A3-composition.md`): the view is shown and hit only
    /// in the `width` x `height` window less `hole`, plus the boxes its own
    /// frames paint over the hole. Called on every layout; the region is
    /// applied at once against the frame on screen.
    pub fn compose_region(&self, width: f64, height: f64, hole: rustkit_viewhost::RegionRect) {
        self.region
            .borrow_mut()
            .get_or_insert_with(rustkit_viewhost::FrameRegion::default)
            .lay_out(width, height, Some(hole));
        let commit = self.latest_commit.borrow().clone();
        match commit {
            Some(commit) => self.apply_region(&commit),
            // Before the first frame: the window less the hole.
            None => self.set_region(rustkit_viewhost::compose_region(width, height, Some(hole), &[])),
        }
    }

    /// Draw this view as a transparent surface (CH3.A3c, the alpha route):
    /// its layer is not opaque, its frames clear to (0, 0, 0, 0) with
    /// premultiplied colour, and its region (`compose_region`) is its hit
    /// region only, not a mask, so its pixels decide what covers the view
    /// below. The frame on screen is drawn again at once.
    pub fn set_transparent(&self, transparent: bool) {
        self.transparent.set(transparent);
        if let Some(surface) = &self.surface {
            if let Err(error) = surface.borrow_mut().set_transparent(transparent) {
                warn!(%error, "transparent surface not cleared");
            }
        }
        #[cfg(target_os = "macos")]
        rustkit_viewhost::set_raw_view_transparent(self.host_view, transparent);
        self.present_latest();
    }

    /// Whether this view's frame on screen paints anything over its hole
    /// (an open chrome popup over the page).
    pub fn region_has_overlays(&self) -> bool {
        self.region.borrow().as_ref().is_some_and(|r| !r.overlays().is_empty())
    }

    /// Derive the region from `commit`, the frame on screen, and apply it,
    /// when the view has a region and the frame (or the layout) is new.
    fn apply_region(&self, commit: &FrameCommit) {
        let mut slot = self.region.borrow_mut();
        let Some(region) = slot.as_mut() else {
            return;
        };
        let before = region.overlays().to_vec();
        let frame = commit.generation ^ (commit.nav_generation << 40);
        // An open `<select>` drop-down takes every press (CH2.E6b): the
        // whole view is hit while it is open. Only on the alpha route, where
        // the region is not a mask: an opaque chrome masked to the whole
        // window would hide the page.
        let modal = commit.modal_popup && self.transparent.get();
        let next = region.present(frame, modal, |hole| {
            let Some(list) = commit.list.as_deref() else {
                return Vec::new();
            };
            let within = rustkit_engine::PaintRect::new(hole.x as f32, hole.y as f32, hole.width as f32, hole.height as f32);
            rustkit_engine::painted_boxes(list, commit.scroll_offset, within)
                .into_iter()
                .map(|r| {
                    // Whole points, outward: a fringe pixel is the box's.
                    let (x0, y0) = (r.x.floor() as f64, r.y.floor() as f64);
                    let (x1, y1) = ((r.x + r.width).ceil() as f64, (r.y + r.height).ceil() as f64);
                    rustkit_viewhost::RegionRect::new(x0, y0, x1 - x0, y1 - y0)
                })
                .collect()
        });
        let Some(next) = next else {
            return;
        };
        if region.overlays() != before.as_slice() {
            let rects = region.overlays().to_vec();
            info!(count = rects.len(), ?rects, "RustKit chrome overlays");
        }
        drop(slot);
        self.set_region(next);
    }

    fn set_region(&self, region: Vec<rustkit_viewhost::RegionRect>) {
        #[cfg(target_os = "macos")]
        rustkit_viewhost::set_raw_view_region(self.host_view, Some(region));
        #[cfg(not(target_os = "macos"))]
        let _ = region;
    }
}

/// A URL the address bar and the tab model take from the page. Documents
/// the app loads itself (New Tab, about, report) commit as `about:` or
/// `data:` URLs, and their tab keeps the address the app gave it.
fn shown_in_address_bar(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "file")
}

/// DIALOGS test hook, for the real-window checks: with
/// `HIWAVE_TEST_HOOKS=1`, `HIWAVE_TEST_DIALOG_ANSWERS` answers the page's
/// dialogs in order, so automation never shows, clicks or dismisses a real
/// one: a comma list of `accept`, `dismiss` or `accept:<text>` (a prompt's
/// text; no commas). Past the list, or with an unknown word, `dismiss`.
/// Unset (the default): `None`, and the window shows the dialog. Not in
/// release builds (as the other hooks), where it is always `None`.
#[cfg(not(any(debug_assertions, feature = "test-hooks")))]
fn test_dialog_answer() -> Option<DialogAnswer> {
    None
}

#[cfg(any(debug_assertions, feature = "test-hooks"))]
fn test_dialog_answer() -> Option<DialogAnswer> {
    use std::sync::Mutex;
    static ANSWERS: std::sync::OnceLock<Option<Mutex<std::collections::VecDeque<String>>>> = std::sync::OnceLock::new();
    let answers = ANSWERS.get_or_init(|| {
        let hooks = std::env::var("HIWAVE_TEST_HOOKS").is_ok_and(|v| v == "1");
        let list = std::env::var("HIWAVE_TEST_DIALOG_ANSWERS").ok().filter(|_| hooks)?;
        Some(Mutex::new(list.split(',').map(str::to_string).collect()))
    });
    let word = answers.as_ref()?.lock().ok()?.pop_front().unwrap_or_default();
    Some(parse_dialog_answer(&word))
}

#[cfg_attr(not(any(debug_assertions, feature = "test-hooks")), allow(dead_code))]
fn parse_dialog_answer(word: &str) -> DialogAnswer {
    match word.trim() {
        "accept" => DialogAnswer::Accept,
        w if w.starts_with("accept:") => DialogAnswer::AcceptWith(w["accept:".len()..].to_string()),
        _ => DialogAnswer::Dismiss,
    }
}

/// The answer's kind for a log line (never a prompt's text).
fn answer_word(answer: &DialogAnswer) -> &'static str {
    match answer {
        DialogAnswer::Accept => "accept",
        DialogAnswer::AcceptWith(_) => "accept-with-text",
        DialogAnswer::Dismiss => "dismiss",
    }
}

/// Whether `event` comes from a document the view has left. One that names no navigation does when the page was
/// `unloaded` and no other is on its way.
fn stale(accepted: u64, unloaded: bool, event: &PageEvent) -> bool {
    let nav_id = match event {
        PageEvent::Title { nav_id, .. }
        | PageEvent::Url { nav_id, .. }
        | PageEvent::LoadState { nav_id, .. }
        | PageEvent::NavigateRequested { nav_id, .. }
        | PageEvent::OpenTab { nav_id, .. }
        | PageEvent::CloseRequested { nav_id }
        | PageEvent::Ipc { nav_id, .. }
        | PageEvent::InternalRead { nav_id, .. } => *nav_id,
        PageEvent::Commit(commit) => commit.nav_generation,
        // Asked for before the page was left: the person still wants the file, and the menu waits for the chord.
        PageEvent::Download(_) | PageEvent::KeyEquivalentDone { .. } => 0,
        PageEvent::Focused(_)
        | PageEvent::TextFocused(_)
        | PageEvent::TextInput(_)
        | PageEvent::Accessibility(_)
        | PageEvent::Cursor(_)
        | PageEvent::Tooltip(_)
        | PageEvent::ContextMenu { .. }
        | PageEvent::Dialog { .. }
        | PageEvent::Unresponsive
        | PageEvent::Closed => return unloaded,
    };
    stale_nav(accepted, nav_id)
}

/// A navigation id of 0 is not tied to a document (focus, cursor). Any
/// other id older than the one the window has accepted is a late result.
fn stale_nav(accepted: u64, nav_id: u64) -> bool {
    nav_id != 0 && nav_id < accepted
}

// ============================================================================
// IWebContent Implementation
// ============================================================================

impl IWebContent for RustKitView {
    fn navigate(&mut self, url: &Url) -> HiWaveResult<()> {
        self.wry_load_url_by(url.as_str(), crate::NavInitiator::Browser).map_err(hiwave_core::HiWaveError::WebView)
    }

    fn execute_script(&self, script: &str) -> HiWaveResult<String> {
        self.execute_script_sync(script)
            .ok_or_else(|| hiwave_core::HiWaveError::WebView("Script execution failed".to_string()))
    }

    fn get_url(&self) -> Option<Url> {
        // Return cached URL
        if let Some(url) = self.current_url.borrow().clone() {
            return Url::parse(&url).ok();
        }
        None
    }

    fn can_go_back(&self) -> bool {
        self.history.borrow().shown.step(-1, *self.loading.borrow()).is_some()
    }

    fn can_go_forward(&self) -> bool {
        self.history.borrow().shown.step(1, *self.loading.borrow()).is_some()
    }

    fn go_back(&mut self) -> HiWaveResult<()> {
        self.nav_back().then_some(()).ok_or_else(|| hiwave_core::HiWaveError::WebView("Cannot go back".to_string()))
    }

    fn go_forward(&mut self) -> HiWaveResult<()> {
        self.nav_forward().then_some(()).ok_or_else(|| hiwave_core::HiWaveError::WebView("Cannot go forward".to_string()))
    }

    fn reload(&mut self) -> HiWaveResult<()> {
        self.nav_reload().then_some(()).ok_or_else(|| hiwave_core::HiWaveError::WebView("No URL to reload".to_string()))
    }
}

#[cfg(test)]
mod left_page_tests;

#[cfg(test)]
mod window_page_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EVENT_LIMIT, HELD_LIMIT};

    // EVERYDAY-TASKS real-window leg (D2): the replay proxy a test-hooks build reads from the environment
    // is loopback http only: a recording is served from this machine, never through a remote host.
    // The reader itself is compiled only with `test-hooks`; the parser is plain and tested here.
    #[test]
    fn the_replay_proxy_is_a_loopback_http_url_only() {
        for ok in ["http://127.0.0.1:8080", "http://127.0.0.1:61234/", "http://localhost:9000", "http://[::1]:9000"] {
            assert!(super::replay_proxy_url(Some(ok)).is_some(), "{ok}");
        }
        for bad in [
            None,
            Some(""),
            Some("not a url"),
            Some("https://127.0.0.1:8080"),
            Some("http://10.0.0.5:8080"),
            Some("http://proxy.example:8080"),
            Some("http://127.0.0.1"),
            Some("http://user:pw@127.0.0.1:8080"),
        ] {
            assert!(super::replay_proxy_url(bad).is_none(), "{bad:?}");
        }
    }

    /// #1838 R2: an app page on a content thread (a panel: Settings' "Clear
    /// data" asks `confirm()`) gets its dialog answered or taken down, never
    /// left waiting. With no window to show it on (this headless view), the
    /// answer is a cancel at once.
    #[test]
    fn a_panels_confirm_is_answered() {
        use std::time::{Duration, Instant};
        let view = RustKitView::headless_content(Bounds::new(0, 0, 400, 300));
        view.set_app_owned();
        view.load_html_internal(
            "<!doctype html><script>setTimeout(function () { \
               window.ipc.postMessage(JSON.stringify({ cmd: 'answered', value: String(confirm('Delete?')) })); }, 0);</script>",
        )
        .unwrap();
        let deadline = Instant::now() + EVENT_LIMIT;
        let mut got = Vec::new();
        while !got.iter().any(|m: &String| m.contains("answered")) {
            assert!(Instant::now() < deadline, "the panel's confirm() never returned: {got:?}");
            if !view.step_load() {
                view.process_events();
            }
            got.extend(view.take_ipc_messages());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(got.iter().any(|m| m.contains(r#""value":"false""#)), "{got:?}");
    }

    /// The real-window test hook's words (`HIWAVE_TEST_DIALOG_ANSWERS`).
    #[test]
    fn the_dialog_test_hook_reads_its_words() {
        assert_eq!(parse_dialog_answer("accept"), DialogAnswer::Accept);
        assert_eq!(parse_dialog_answer(" dismiss"), DialogAnswer::Dismiss);
        assert_eq!(parse_dialog_answer("accept:hi there"), DialogAnswer::AcceptWith("hi there".into()));
        assert_eq!(parse_dialog_answer("accept:"), DialogAnswer::AcceptWith(String::new()));
        assert_eq!(parse_dialog_answer("ok"), DialogAnswer::Dismiss);
        assert_eq!(parse_dialog_answer(""), DialogAnswer::Dismiss);
    }

    #[test]
    fn content_views_get_the_live_script_budget() {
        let builder = content_engine_builder();
        assert_eq!(builder.config().script_budget_ms, 15_000);
        // A content view runs no timer ahead of real time after `load`
        // (TOPLEVEL-CLOCK-REAL): with the engine's 5 s horizon, 2.5 s of a
        // top-level page's timed work after `load` ran in 1 ms of real time
        // in the app and performance.now() jumped with it, where Chrome
        // waits each timer out. Captures keep the 5 s horizon (the board's
        // settle; `EngineConfig::for_parity_testing`).
        assert_eq!(builder.config().timer_horizon_ms, rustkit_engine::LIVE_TIMER_HORIZON_MS);
        assert_eq!(rustkit_engine::LIVE_TIMER_HORIZON_MS, 0);
        assert_eq!(rustkit_engine::EngineConfig::for_parity_testing().timer_horizon_ms, 5_000);
        assert_eq!(rustkit_engine::EngineConfig::default().script_budget_ms, 5_000);
    }

    /// The stress harness's variable raises the budget only beside the harness's marker (the
    /// console log switch), and only up to five minutes; anything else leaves 5 s.
    #[test]
    fn the_live_turn_budget_is_five_seconds_unless_a_stress_run_set_it() {
        assert_eq!(live_turn_budget_ms(None, None), 5_000);
        assert_eq!(live_turn_budget_ms(None, Some("1")), 5_000);
        // The variable alone, as a stray one in a user's environment would be: unchanged.
        for marker in [None, Some(""), Some("0")] {
            assert_eq!(live_turn_budget_ms(Some("60000"), marker), 5_000, "{marker:?}");
        }
        // With the marker: raised.
        assert_eq!(live_turn_budget_ms(Some("60000"), Some("1")), 60_000);
        assert_eq!(live_turn_budget_ms(Some("60000"), Some("/tmp/console.jsonl")), 60_000);
        assert_eq!(live_turn_budget_ms(Some("1"), Some("1")), 1);
        assert_eq!(live_turn_budget_ms(Some("300000"), Some("1")), 300_000);
        for unchanged in ["", "0", "300001", "3600000", "-5", "60s", " 60000", "6e4", "999999999"] {
            assert_eq!(live_turn_budget_ms(Some(unchanged), Some("1")), 5_000, "{unchanged:?}");
        }
    }

    /// R2 on #1842: an app-owned page (chrome, shelf, Inspector, settings)
    /// has no URL, so a request from it counts as same-origin; with the
    /// content jar it would send and store the user's site cookies. App pages
    /// get none (their engine keeps its own, empty jar); web content views get
    /// the shared one.
    #[test]
    fn app_views_do_not_get_the_content_jar() {
        assert!(app_engine_builder().config().cookie_jar.is_none(), "an app page has no shared jar");
        assert!(content_view_builder().config().cookie_jar.is_some(), "a content view has the shared jar");
    }

    #[test]
    fn should_attach_cookie_profile_respects_setting_and_unattended_lanes() {
        // Normal user launch with persist_cookies=true attaches.
        assert!(should_attach_cookie_profile(true, None, None));
        // Settings toggle off never attaches.
        assert!(!should_attach_cookie_profile(false, None, None));
        // Every unattended harness sets HIWAVE_TEST_HOOKS (0 or 1) and/or HIWAVE_TEST_SIDEBAR.
        assert!(!should_attach_cookie_profile(true, Some("1"), None));
        assert!(!should_attach_cookie_profile(true, Some("0"), None));
        assert!(!should_attach_cookie_profile(true, Some("0"), Some("closed")));
        assert!(!should_attach_cookie_profile(true, Some("0"), Some("open")));
        assert!(!should_attach_cookie_profile(true, None, Some("closed")));
        assert!(!should_attach_cookie_profile(true, None, Some("open")));
    }

    #[test]
    fn delete_cookie_profile_files_removes_db_and_sidecars() {
        let dir = tempfile::tempdir().expect("tempdir");
        let profile_dir = dir.path().join(PROFILE_SUBDIR);
        std::fs::create_dir_all(&profile_dir).unwrap();
        for name in ["cookies.sqlite", "cookies.sqlite-wal", "cookies.sqlite-shm"] {
            std::fs::write(profile_dir.join(name), b"data").unwrap();
        }
        delete_cookie_profile_files(dir.path());
        for name in ["cookies.sqlite", "cookies.sqlite-wal", "cookies.sqlite-shm"] {
            assert!(!profile_dir.join(name).exists(), "{name} should be deleted");
        }
    }

    /// PROFILE-PERSISTENCE phase 1 wiring: attaching `CookieProfile` to a
    /// content view's jar persists `Max-Age` cookies (and not session cookies)
    /// under `<data_dir>/profile/cookies.sqlite`, restores them into a fresh
    /// jar, and removes them from disk when `clear_cookies()` runs.
    #[test]
    fn cookie_profile_persists_across_restarts_and_clears_from_disk() {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                let mut cookie = String::from("none");
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Cookie: ").or_else(|| line.strip_prefix("cookie: ")) {
                        cookie = v.trim().to_string();
                    }
                }
                let mut stream = stream;
                let (extra, body) = if request_line.starts_with("GET /set-persist") {
                    (
                        "Set-Cookie: stay=yes; Max-Age=3600; Path=/\r\n",
                        "<title>set-persist</title><p id=c>set</p>".to_string(),
                    )
                } else if request_line.starts_with("GET /set-session") {
                    (
                        "Set-Cookie: temp=no; Path=/\r\n",
                        "<title>set-session</title><p id=c>set</p>".to_string(),
                    )
                } else {
                    let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_string();
                    ("", format!("<title>{path}</title><p id=c>{cookie}</p>"))
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        let load_and_echo = |view: &RustKitView, url: &str, title: &str| -> String {
            view.wry_load_url(url).expect("load");
            let deadline = Instant::now() + EVENT_LIMIT;
            while view.step_load() {
                assert!(Instant::now() < deadline, "page did not load");
            }
            loop {
                let raw = view.read_for_test("String(document.title)");
                let cur = raw
                    .strip_prefix("String(")
                    .and_then(|r| r.strip_suffix(')'))
                    .unwrap_or(&raw)
                    .trim_matches('"');
                if cur == title {
                    break;
                }
                assert!(Instant::now() < deadline, "title did not reach {title}, got {cur}");
                std::thread::sleep(Duration::from_millis(20));
            }
            let raw = view.read_for_test("String(document.getElementById('c').textContent)");
            raw.strip_prefix("String(")
                .and_then(|r| r.strip_suffix(')'))
                .unwrap_or(&raw)
                .trim_matches('"')
                .to_string()
        };

        let dir = tempfile::tempdir().expect("tempdir");
        let profile_dir = dir.path().join(PROFILE_SUBDIR);
        let key = hiwave_profile::FixedKey([0x5Au8; 32]);
        let base = format!("http://127.0.0.1:{port}");
        let bounds = Bounds::new(0, 0, 800, 600);

        // Run 1: set both a persistent cookie and a session cookie, then flush.
        {
            let jar = Arc::new(rustkit_net::CookieJar::new());
            let profile = hiwave_profile::CookieProfile::attach(&jar, &profile_dir, &key)
                .expect("profile attached");
            let view = RustKitView::headless_in_jar(bounds, Arc::clone(&jar), true);
            load_and_echo(&view, &format!("{base}/set-persist"), "set-persist");
            load_and_echo(&view, &format!("{base}/set-session"), "set-session");
            assert_eq!(load_and_echo(&view, &format!("{base}/echo0"), "/echo0"), "stay=yes; temp=no");
            assert!(profile.flush(EVENT_LIMIT), "flush 1");
        }
        assert!(profile_dir.join("cookies.sqlite").is_file(), "cookies.sqlite created");

        // Run 2 (simulated restart): only the persistent cookie comes back; clear_cookies() wipes disk too.
        {
            let jar = Arc::new(rustkit_net::CookieJar::new());
            let profile = hiwave_profile::CookieProfile::attach(&jar, &profile_dir, &key)
                .expect("profile re-attached");
            let view = RustKitView::headless_in_jar(bounds, Arc::clone(&jar), true);
            assert_eq!(load_and_echo(&view, &format!("{base}/echo1"), "/echo1"), "stay=yes");
            assert!(view.clear_cookies(), "clear_cookies sent");
            assert_eq!(load_and_echo(&view, &format!("{base}/echo2"), "/echo2"), "none");
            assert!(profile.flush(EVENT_LIMIT), "flush 2");
        }

        // Run 3 (simulated restart after clear): cookies stay cleared.
        {
            let jar = Arc::new(rustkit_net::CookieJar::new());
            let _profile = hiwave_profile::CookieProfile::attach(&jar, &profile_dir, &key)
                .expect("profile re-attached after clear");
            let view = RustKitView::headless_in_jar(bounds, Arc::clone(&jar), true);
            assert_eq!(load_and_echo(&view, &format!("{base}/echo3"), "/echo3"), "none");
        }
    }

    #[test]
    fn content_views_get_a_budget_for_script_after_the_load() {
        let config = content_engine_builder().config().clone();
        assert!(config.interrupt_scripts_at_budget);
        // The turn's allowance (frame pacing) is unchanged; a running script
        // is stopped at 30 s (owner, 2026-11-21).
        assert_eq!(config.live_turn_budget_ms, 5_000);
        assert_eq!(config.live_script_stop_ms, Some(30_000));
    }

    /// Every setting of the app's page engine, by value: `EngineConfig::as_the_app` is shared with tests, so a change
    /// there is a change of the app. The clipboard is the system's only outside tests.
    #[test]
    fn the_app_s_settings_are_these() {
        let expected = rustkit_engine::EngineConfig {
            user_agent: rustkit_engine::identity::user_agent().to_string(),
            javascript_enabled: true,
            cookies_enabled: true,
            script_budget_ms: 15_000,
            timer_horizon_ms: 0,
            interrupt_scripts_at_budget: true,
            script_loop_iteration_limit: u64::MAX,
            live_turn_budget_ms: 5_000,
            live_script_stop_ms: Some(30_000),
            follows_script_navigation: true,
            post_load_requests_live: true,
            nested_contexts: true,
            webassembly: true,
            system_clipboard: false,
            ..rustkit_engine::EngineConfig::default()
        };
        assert_eq!(format!("{:?}", content_engine_builder().config()), format!("{expected:?}"));
    }

    #[test]
    fn content_views_follow_a_page_s_own_navigation() {
        assert!(content_engine_builder().config().follows_script_navigation);
        assert!(!rustkit_engine::EngineConfig::default().follows_script_navigation);
    }

    #[test]
    fn content_views_leave_requests_after_load_to_the_live_loop() {
        assert!(content_engine_builder().config().post_load_requests_live);
        assert!(!rustkit_engine::EngineConfig::default().post_load_requests_live);
    }

    /// A server that answers every request with `body` after `delay`.
    fn slow_server(delay: Duration, body: &'static str) -> String {
        slow_server_that_tells(delay, body).0
    }

    /// How long a server stays silent that a test must not wait for. Under the network's 30 s (`NET_LIMIT`),
    /// whatever the tests' own limits are.
    const SILENT_FOR: Duration = Duration::from_secs(20);
    /// `rustkit_net`'s time limit for a request: one that runs into it ends with no answer too.
    const NET_LIMIT: Duration = Duration::from_secs(30);

    /// [`slow_server`], and whether it has begun an answer yet: what ended before that did not wait for it.
    fn slow_server_that_tells(delay: Duration, body: &'static str) -> (String, Arc<std::sync::atomic::AtomicBool>) {
        use std::io::{Read, Write};
        assert!(delay < NET_LIMIT, "the request would time out before the answer, and look like one that nobody waited for");
        let answered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tells = Arc::clone(&answered);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let tells = Arc::clone(&tells);
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 2048];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    std::thread::sleep(delay);
                    tells.store(true, std::sync::atomic::Ordering::SeqCst);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                });
            }
        });
        (format!("http://127.0.0.1:{port}/"), answered)
    }

    fn view() -> RustKitView {
        RustKitView::headless(Bounds::new(0, 0, 400, 300))
    }

    /// The page is told when it stops being shown and when it shows again, once per change, on
    /// both kinds of view (the page thread and the flag-off inline page), and it keeps running.
    #[test]
    fn the_page_is_told_when_it_is_hidden_and_shown_once_per_change() {
        for (kind, view) in [("inline", view()), ("content thread", RustKitView::headless_content(Bounds::new(0, 0, 400, 300)))] {
            assert!(view.page_visible(), "{kind}: a page starts out shown");
            assert!(!view.set_page_visible(true), "{kind}: shown again is no change");
            assert!(view.set_page_visible(false), "{kind}: hiding is sent");
            assert!(!view.page_visible(), "{kind}");
            assert!(!view.set_page_visible(false), "{kind}: hidden twice is sent once");
            assert!(view.set_page_visible(true), "{kind}: showing is sent");
            assert!(view.page_visible(), "{kind}");
        }
    }

    /// #739 / the owner's item 4: the window took no click while a page loaded,
    /// because the load ran to its end inside the event handler.
    #[test]
    fn a_slow_load_gives_the_event_loop_back_at_once() {
        let url = slow_server(Duration::from_millis(2_000), "<title>slow</title><p>late</p>");
        let view = view();
        view.wry_load_url(&url).unwrap();
        // The load goes on only when the event loop steps it, so a call that waited for it left it ended.
        assert!(view.is_loading(), "the load held its caller until it ended");
    }

    #[test]
    fn a_load_driven_a_slice_at_a_time_finishes() {
        let url = slow_server(Duration::from_millis(300), "<title>slow</title><p>late</p>");
        let view = view();
        view.wry_load_url(&url).unwrap();
        assert!(view.is_loading());
        let deadline = Instant::now() + HELD_LIMIT;
        let mut slices = 0;
        while view.step_load() {
            slices += 1;
            assert!(Instant::now() < deadline, "the load never finished");
        }
        assert!(slices > 1, "the 300 ms wait was not split into slices");
        let title = view.execute_script_sync("document.title").unwrap_or_default();
        assert!(title.contains("slow"), "document.title = {title:?}");
    }

    #[test]
    fn engine_calls_during_a_load_do_nothing_and_do_not_panic() {
        let url = slow_server(Duration::from_millis(1_000), "<p>x</p>");
        let view = view();
        view.wry_load_url(&url).unwrap();
        assert!(view.is_loading());
        assert!(!view.scroll_by(0.0, -40.0));
        view.render();
        assert_eq!(view.process_events(), None);
        let _ = view.click_at_point(10.0, 10.0);
        assert_eq!(view.execute_script_sync("1"), None);
        // A size set meanwhile waits for the load's end.
        view.set_bounds_internal(Bounds::new(0, 0, 500, 300)).unwrap();
        assert!(view.pending_bounds.get().is_some());
        while view.step_load() {}
        assert!(view.pending_bounds.get().is_none());
    }

    #[test]
    fn a_panel_attached_during_a_load_is_watched_once_it_ends() {
        // #803 review (2): the load holds the endpoint, so the attach could
        // neither watch the view nor reach the page. An idle page then never
        // woke the panel for its console.
        let url = slow_server(Duration::from_millis(600), "<p>x</p>");
        let view = view();
        view.wry_load_url(&url).unwrap();
        assert!(view.is_loading());
        let _ = view.devtools_ask(rustkit_engine::DevtoolsQuery::Attach(true));
        assert_eq!(view.pending_attach.get(), Some(true), "the load did not hold the engine");
        while view.step_load() {}
        assert_eq!(view.pending_attach.get(), None);
        let counters = view.endpoint.as_ref().unwrap().borrow().devtools_counters();
        // What the page recorded before: the panel reads it.
        std::thread::sleep(Duration::from_millis(300));
        let _ = view.devtools_ask(rustkit_engine::DevtoolsQuery::Console { since: 0 });
        std::thread::sleep(Duration::from_millis(300));
        let from = counters.read().window_wakes;
        let _ = view.execute_script_sync("console.log('after the load'); 1");
        let deadline = Instant::now() + EVENT_LIMIT;
        while counters.read().window_wakes == from && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(counters.read().window_wakes > from, "a console line after the load never woke the panel");
    }

    #[test]
    fn a_console_read_during_a_same_thread_load_is_answered() {
        // #803 R1 (Prometheus, non-blocking): the load holds the endpoint, so
        // the read could not reach the Inspector and fell through to a page
        // command, which a load drops. The panel's console went quiet for the
        // whole load.
        let view = view();
        view.load_html_internal("<p>x</p>").unwrap();
        let _ = view.devtools_ask(rustkit_engine::DevtoolsQuery::Attach(true));
        let _ = view.execute_script_sync("console.log('before the load'); 1");
        let url = slow_server(Duration::from_millis(1_000), "<p>y</p>");
        view.wry_load_url(&url).unwrap();
        assert!(view.is_loading());
        let mut rx = view.devtools_ask(rustkit_engine::DevtoolsQuery::Console { since: 0 });
        let deadline = Instant::now() + EVENT_LIMIT;
        let answer = loop {
            match rx.try_recv() {
                Ok(answer) => break answer,
                Err(oneshot::error::TryRecvError::Empty) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("no console answer during the load: {e:?}"),
            }
        };
        assert!(view.is_loading(), "answered only after the load");
        let rustkit_engine::DevtoolsAnswer::Console(console) = answer else { panic!("{answer:?}") };
        assert!(!console.entries.is_empty(), "the line from before the load is missing");
        while view.step_load() {}
    }

    #[test]
    fn a_console_read_on_the_same_thread_path_wakes_the_window() {
        // #803 review (1): the answer arrives on the devtools thread after
        // the ask returns; with no wake an idle page's line waited for an
        // unrelated one.
        let view = view();
        view.load_html_internal("<p>x</p>").unwrap();
        let _ = view.devtools_ask(rustkit_engine::DevtoolsQuery::Attach(true));
        let _ = view.execute_script_sync("console.log('one'); 1");
        let counters = view.endpoint.as_ref().unwrap().borrow().devtools_counters();
        // The watch's own wake for the unread line comes first.
        std::thread::sleep(Duration::from_millis(300));
        let from = counters.read().window_wakes;
        let mut rx = view.devtools_ask(rustkit_engine::DevtoolsQuery::Console { since: 0 });
        let deadline = Instant::now() + EVENT_LIMIT;
        let answer = loop {
            match rx.try_recv() {
                Ok(answer) => break answer,
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("no console answer: {e:?}"),
            }
        };
        let rustkit_engine::DevtoolsAnswer::Console(console) = answer else { panic!("{answer:?}") };
        assert!(!console.entries.is_empty(), "the line is missing");
        // The wake is posted just after the answer is sent.
        let deadline = Instant::now() + EVENT_LIMIT;
        while counters.read().window_wakes == from && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(counters.read().window_wakes - from, 1, "the answer posted no window wake");
    }

    #[test]
    fn a_hung_scripts_held_console_lines_reach_the_panel_while_it_runs() {
        // #810 review: a hot loop past the live cap, then a hang. The calls
        // over the cap waited for the script's end and the panel showed
        // nothing. The panel's line comes from `console_held` (what `pump`
        // reads) and the devtools thread wakes the window for it.
        let view = view();
        view.load_html_internal("<p>x</p>").unwrap();
        let _ = view.devtools_ask(rustkit_engine::DevtoolsQuery::Attach(true));
        let inspector = view.devtools_inspector().expect("no inspector");
        let counters = view.endpoint.as_ref().unwrap().borrow().devtools_counters();
        std::thread::sleep(Duration::from_millis(300));
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let done = done.clone();
            std::thread::spawn(move || {
                // The panel's line and the window wakes, from the moment a
                // held count is first seen while the script still runs.
                let mut seen: Option<(Option<String>, u64)> = None;
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    let held = inspector.console_held();
                    if held > 0 {
                        let line = rustkit_engine::devtools_held_text(held);
                        let wakes = counters.read().window_wakes;
                        match &mut seen {
                            None => seen = Some((line, wakes)),
                            Some((_, first)) if wakes > *first => return Some(line),
                            Some(_) => {}
                        }
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                None
            })
        };
        // Two bursts in the same cap second: the second changes the held
        // count well after the reader has seen the first, so the wake it
        // waits for cannot have been posted before it looked.
        let _ = view.execute_script_sync(
            "for (let i = 0; i < 300; i++) console.log(i); \
             let t = Date.now(); while (Date.now() - t < 300) {} \
             for (let i = 0; i < 50; i++) console.log('b' + i); \
             t = Date.now(); while (Date.now() - t < 2000) {} 1",
        );
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        let line = reader.join().unwrap().expect("no window wake while the script held console lines");
        let line = line.expect("no line");
        assert!(line.ends_with(" console lines held by a running script"), "{line}");
    }

    #[test]
    fn stop_cancels_a_slow_load_without_waiting_for_it() {
        let (url, answered) = slow_server_that_tells(SILENT_FOR, "<p>never</p>");
        let view = view();
        view.wry_load_url(&url).unwrap();
        assert!(view.is_loading());
        let started = Instant::now();
        assert!(view.stop_load());
        assert!(!view.is_loading());
        println!("stop took {:?}", started.elapsed());
        assert!(!answered.load(std::sync::atomic::Ordering::SeqCst), "the stop waited for the server's answer");
        assert!(!view.stop_load(), "nothing left to stop");
    }

    /// A page whose inserted `/a.js` is answered after `delay`; the page
    /// itself at once. `load` marks `window.loadFired`.
    fn yielding_server(delay: Duration) -> String {
        use std::io::{Read, Write};
        const PAGE: &str = "<script>window.addEventListener('load', function () { window.loadFired = true; });\
var s = document.createElement('script'); s.src = '/a.js'; document.head.appendChild(s);</script>";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 2048];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let (kind, body) = if request.starts_with(b"GET /a.js") {
                        std::thread::sleep(delay);
                        ("text/javascript", "window.aRan = true;")
                    } else {
                        ("text/html", PAGE)
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        format!("http://127.0.0.1:{port}/")
    }

    /// #727 R1 H2: a load that yielded after `DOMContentLoaded` is finished
    /// by the live turns. Stop used to find no `pending_load`, log "nothing
    /// loading" and let the tail run its script, fire `load` and send
    /// `PageLoaded`.
    #[test]
    fn stop_ends_a_load_that_yielded_while_an_inserted_script_fetches() {
        let url = yielding_server(Duration::from_millis(1_500));
        let view = view();
        view.wry_load_url(&url).unwrap();
        let deadline = Instant::now() + HELD_LIMIT;
        while view.step_load() {
            assert!(Instant::now() < deadline, "the load never yielded");
        }
        assert!(!view.is_loading());
        assert!(view.load_tail_open(), "the load did not yield: it waited out /a.js");
        assert!(view.stop_load(), "Stop found nothing to stop");
        assert!(!view.load_tail_open());
        // Past the time /a.js is answered.
        let until = Instant::now() + Duration::from_millis(2_500);
        while Instant::now() < until {
            view.process_events();
            std::thread::sleep(Duration::from_millis(30));
        }
        let fired = view
            .execute_script_sync("String(window.loadFired) + ',' + String(window.aRan)")
            .unwrap_or_default();
        assert!(!fired.contains("true"), "the stopped load went on: {fired}");
        view.drop_events();
        let events = view.seen_events.borrow();
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, .. })),
            "a stopped load sent PageLoaded"
        );
        assert!(
            events.iter().any(|e| matches!(
                e,
                PageEvent::LoadState { state: LoadState::Failed { error }, .. } if error == "stopped"
            )),
            "the navigation was not ended as stopped"
        );
        drop(events);
        assert!(!view.stop_load(), "nothing left to stop");
    }

    /// #727 Atlas hold, item 2: a live turn is followed by a window turn.
    /// The event loop asks for a turn twice per wake (before and after the
    /// input it drains), so a page whose interval spins ran two turns back
    /// to back and the window took no event between them.
    /// The 200 ms hold spins in `spin()` calls: Boa's loop limit (row JS1) counts per call frame, so a bare loop's length depended on Boa's speed.
    /// The hold is `< 202`: Date.now() has 1 ms granularity, so the hold needs a margin above the 200 ms bound.
    /// The second call counts only if it ended before the next turn may start: a machine that stood still
    /// for that long lets the interval run rightly, so the test asks again.
    #[test]
    fn a_slow_live_turn_is_not_followed_at_once_by_another() {
        let url = slow_server(Duration::ZERO, "<p>x</p>");
        let view = view();
        view.wry_load_url(&url).unwrap();
        while view.step_load() {}
        view.execute_script_sync(
            "function spin(){var x=0;for(var i=0;i<20000;i++){x+=i;}return x;} window.n = 0; setInterval(function () { window.n++; var t = Date.now(); while (Date.now() - t < 202) { spin(); } }, 100);",
        );
        let runs = || view.execute_script_sync("String(window.n)").unwrap_or_default();
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(105));
            let first = Instant::now();
            view.process_events();
            assert!(first.elapsed() >= Duration::from_millis(200), "the interval did not run");
            let next = view.next_turn_at.get().expect("the turn set when the next one may start");
            assert!(
                next.duration_since(first) >= Duration::from_millis(400),
                "a 200 ms turn left the window less than 200 ms: the next turn may start {:?} after it began",
                next.duration_since(first)
            );
            let after_first = runs();
            // The first turn's 200 ms put the interval due again.
            let wait = view.process_events();
            let answered = Instant::now();
            let after_second = runs();
            if answered >= next {
                continue;
            }
            assert_eq!(after_second, after_first, "two turns ran back to back");
            assert!(
                wait.is_some_and(|w| w >= next - answered),
                "the loop was not told to give the window a turn first: {wait:?}, {:?} left",
                next - answered
            );
            return;
        }
        panic!("in ten tries the second call never ended before the next turn was due");
    }

    /// #727 Atlas hold, item 3: a click that comes after a live turn the
    /// watchdog stopped (cnn's Agree landed in a 5.03 s turn) reaches its
    /// listener.
    /// The spin calls `spin()`: Boa's loop limit (row JS1) counts per call frame, so the live stop, not the iteration cap, ends it.
    #[test]
    fn a_click_after_a_stopped_live_turn_reaches_its_listener() {
        let url = slow_server(
            Duration::ZERO,
            "<body style='margin:0'><div style='width:300px;height:200px'></div></body>",
        );
        let view = view();
        view.wry_load_url(&url).unwrap();
        while view.step_load() {}
        view.execute_script_sync(
            "function spin(){var x=0;for(var i=0;i<20000;i++){x+=i;}return x;} window.clicks = 0; document.addEventListener('click', function () { window.clicks++; });\
             setTimeout(function () { while (true) { spin(); } }, 1);",
        );
        std::thread::sleep(Duration::from_millis(5));
        let turn = Instant::now();
        view.process_events();
        assert!(turn.elapsed() >= Duration::from_secs(1), "the spin did not run");
        view.mouse_down_at_point(10.0, 10.0);
        let _ = view.click_at_point(10.0, 10.0);
        let clicks = view.execute_script_sync("String(window.clicks)").unwrap_or_default();
        assert!(clicks.contains('1'), "the click was lost: clicks = {clicks}");
    }

    #[test]
    fn a_new_load_replaces_the_one_in_progress() {
        let (slow, answered) = slow_server_that_tells(SILENT_FOR, "<title>old</title>");
        let fast = slow_server(Duration::ZERO, "<title>new</title>");
        let view = view();
        view.wry_load_url(&slow).unwrap();
        view.wry_load_url(&fast).unwrap();
        while view.step_load() {}
        assert!(!answered.load(std::sync::atomic::Ordering::SeqCst), "the new load waited for the old one's answer");
        let title = view.execute_script_sync("document.title").unwrap_or_default();
        assert!(title.contains("new"), "document.title = {title:?}");
    }

    /// `/start` redirects (302) to `/final`, which has a title.
    fn redirect_server() -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 2048];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let path = String::from_utf8_lossy(&request)
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_string();
                    if path == "/start" {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        return;
                    }
                    let body = "<title>final</title><p>here</p>";
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                });
            }
        });
        format!("http://127.0.0.1:{port}/")
    }

    /// CH2.E9: on macOS nothing read the page's URL, title or load events,
    /// so the address bar kept the typed URL after a redirect and the tab
    /// never learned its title or that the load had ended.
    #[test]
    fn content_thread_the_chrome_is_told_the_committed_url_title_and_load_end() {
        let view = content_view();
        let base = redirect_server();
        load_and_settle(&view, &format!("{base}start"));
        let updates = view.take_chrome_updates();
        let committed = format!("{base}final");
        assert_eq!(updates.url.as_deref(), Some(committed.as_str()), "{updates:?}");
        assert_eq!(updates.title.as_deref(), Some("final"), "{updates:?}");
        assert!(updates.started, "{updates:?}");
        assert_eq!(updates.loading, Some(false), "{updates:?}");
        assert_eq!(updates.finished.as_deref(), Some(committed.as_str()), "{updates:?}");
        assert_eq!(view.take_chrome_updates(), ChromeUpdates::default(), "reported twice");
    }

    /// CH2.E9: the chrome's `window.ipc.postMessage` reaches the window.
    #[test]
    fn content_thread_the_window_takes_what_the_page_posts_on_window_ipc() {
        let view = content_view();
        // The chrome's view is app-owned (CH3.A7).
        view.set_app_owned();
        view.load_html_internal(
            "<p>chrome</p><script>window.ipc.postMessage(JSON.stringify({cmd: 'navigate', url: 'https://example.com/'}));\
             window.ipc.postMessage({cmd: 'get_version'});</script>",
        )
        .unwrap();
        let deadline = Instant::now() + EVENT_LIMIT;
        let mut got = Vec::new();
        while got.len() < 2 {
            assert!(Instant::now() < deadline, "the window got {got:?}");
            wake(&view);
            got.extend(view.take_ipc_messages());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            got,
            vec![
                r#"{"cmd":"navigate","url":"https://example.com/"}"#.to_string(),
                r#"{"cmd":"get_version"}"#.to_string(),
            ]
        );
    }

    /// CH3.A9: a chrome command (`set_tabs` here, `sendIpc('create_tab')`
    /// for Cmd+T) is a script for the chrome's own content thread, and
    /// what the chrome's script posts back is what the window acts on. The
    /// round trip must not wait on the page's thread, held here by a script
    /// that does not yield (i0a_spin's shape): the chrome has answered ten
    /// commands and the page still not its one. That it does not wait on the
    /// chrome thread's own idle wait either (up to 50 ms, so Cmd+T took 2-47
    /// ms longer than on the WebKit chrome) is the engine's
    /// `a_command_ends_the_threads_idle_wait`. The times are printed.
    #[test]
    fn content_thread_a_chrome_command_is_answered_while_the_page_is_held() {
        fn committed(view: &RustKitView) {
            let deadline = Instant::now() + EVENT_LIMIT;
            while view.latest_commit.borrow().is_none() {
                assert!(Instant::now() < deadline, "the document never committed");
                wake(view);
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let page = content_view();
        page.load_html_internal("<p>page</p>").unwrap();
        committed(&page);
        let chrome = content_view();
        chrome.set_app_owned();
        chrome
            .load_html_internal(
                "<div id=tabs></div><script>window.setTabs = function (n) { \
                 document.getElementById('tabs').textContent = 'tabs ' + n; \
                 window.ipc.postMessage('set_tabs ' + n); };</script>",
            )
            .unwrap();
        committed(&chrome);
        let _ = chrome.take_ipc_messages();
        // The page's thread is held by a script that never yields; what is asked behind it is answered
        // only once the script has ended.
        let _held = page.content.as_ref().unwrap().eval("while (true) { Date.now(); }");
        let mut behind = page.content.as_ref().unwrap().eval("1");
        let mut took = Vec::new();
        // Each command right after the last answer: the moment the chrome
        // thread has just gone idle.
        for n in 0..10 {
            let sent = Instant::now();
            let _ = chrome.execute_script_sync(&format!("setTabs({n})"));
            let want = format!("set_tabs {n}");
            loop {
                if chrome.take_ipc_messages().contains(&want) {
                    break;
                }
                assert!(sent.elapsed() < Duration::from_secs(60), "the chrome never answered {want}");
                std::thread::sleep(Duration::from_millis(1));
            }
            took.push(sent.elapsed().as_millis());
        }
        println!("chrome round trips (ms) while the page is held: {took:?}");
        assert_still_held(&mut behind, "the chrome's round trips");
    }

    /// CH3.A7: a page is not told about the app bridge. Its own script
    /// reads `typeof window.ipc` and `typeof window.hiwaveChrome` while it
    /// loads; Chromium 143 answers `undefined,undefined`.
    const BRIDGE_PROBE: &str = "<script>document.title = \
        typeof window.ipc + ',' + typeof window.hiwaveChrome;</script>";

    #[test]
    fn content_thread_a_web_document_sees_no_app_bridge() {
        let view = content_view();
        assert!(!view.is_app_owned(), "a content view is not app-owned");
        view.load_html_internal(BRIDGE_PROBE).unwrap();
        let deadline = Instant::now() + EVENT_LIMIT;
        while view.latest_commit.borrow().is_none() {
            assert!(Instant::now() < deadline, "the document never committed");
            wake(&view);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut rx = view.devtools_eval("document.title", Instant::now() + EVENT_LIMIT);
        let title = loop {
            assert!(Instant::now() < deadline, "the page never answered");
            if let Ok(answer) = rx.try_recv() {
                break answer;
            }
            wake(&view);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(
            title.as_deref().is_ok_and(|t| t.contains("undefined,undefined")),
            "{title:?}"
        );
        assert!(view.take_ipc_messages().is_empty());
    }

    #[test]
    fn a_flag_off_web_document_sees_no_app_bridge() {
        let view = view();
        assert!(!view.is_app_owned());
        view.load_html_internal(BRIDGE_PROBE).unwrap();
        assert_eq!(
            view.execute_script_sync("document.title").as_deref(),
            Some(r#"String("undefined,undefined")"#)
        );
    }

    #[test]
    fn a_flag_off_app_owned_view_keeps_the_bridge() {
        let view = view();
        view.set_app_owned();
        assert!(view.is_app_owned());
        view.load_html_internal(BRIDGE_PROBE).unwrap();
        assert_eq!(
            view.execute_script_sync("document.title").as_deref(),
            Some(r#"String("object,object")"#)
        );
    }

    #[test]
    fn a_flag_off_app_owned_view_delivers_ipc_and_internal_reads() {
        // Inline mode (HIWAVE_CONTENT_THREAD=0) must still deliver window.ipc
        // messages from app-owned chrome/panel views now that WRY is retired.
        let chrome = view();
        chrome.set_app_owned();
        chrome
            .load_html_internal(
                r#"<script>window.ipc.postMessage('{"cmd":"get_sidebar_width"}');</script>"#,
            )
            .unwrap();
        assert_eq!(
            chrome.take_ipc_messages(),
            vec![r#"{"cmd":"get_sidebar_width"}"#.to_string()]
        );
        assert!(chrome.take_ipc_messages().is_empty());

        // Non-app-owned inline views must still deliver internal-page reads
        // via take_internal_reads() while keeping take_ipc_messages() empty.
        let content = view();
        content
            .load_internal_page(
                r#"<script>window.ipc.postMessage('{"cmd":"read_report"}');</script>"#,
            )
            .unwrap();
        let reads = content.take_internal_reads();
        assert_eq!(reads.len(), 1, "{reads:?}");
        assert_eq!(reads[0].1, r#"{"cmd":"read_report"}"#);
        assert!(content.take_ipc_messages().is_empty());
    }

    /// A document the app loads itself keeps the address the app gave it.
    #[test]
    fn content_thread_an_app_document_reports_no_url() {
        let view = content_view();
        view.load_html_internal("<title>New Tab</title><p>x</p>").unwrap();
        let deadline = Instant::now() + EVENT_LIMIT;
        while view.latest_commit.borrow().is_none() {
            assert!(Instant::now() < deadline, "the document never committed");
            wake(&view);
            std::thread::sleep(Duration::from_millis(5));
        }
        let updates = view.take_chrome_updates();
        assert_eq!(updates.url, None, "{updates:?}");
        assert_eq!(updates.title.as_deref(), Some("New Tab"), "{updates:?}");
    }

    /// Answers every request with `body` at once and logs its path and
    /// when it arrived.
    fn logging_server(body: &'static str) -> (String, Arc<std::sync::Mutex<Vec<(String, Instant)>>>) {
        use std::io::{Read, Write};
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&log);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let seen = Arc::clone(&seen);
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 2048];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let path = String::from_utf8_lossy(&request)
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_string();
                    seen.lock().unwrap().push((path, Instant::now()));
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                });
            }
        });
        (format!("http://127.0.0.1:{port}/"), log)
    }

    /// The event loop's wake, as `MainEventsCleared` does it: the load's
    /// slice, or the live turn and a frame.
    fn wake(view: &RustKitView) {
        if !view.step_load() {
            view.process_events();
            view.render();
        }
    }

    /// Wake the view until its load has ended (either path).
    fn load_and_settle(view: &RustKitView, url: &str) {
        let mark = log_mark();
        view.wry_load_url(url).unwrap();
        let started = Instant::now();
        let deadline = started + HELD_LIMIT;
        loop {
            wake(view);
            let loading = if view.content.is_some() { *view.loading.borrow() } else { view.is_loading() };
            let committed = view.latest_commit.borrow().is_some();
            if !loading && (view.content.is_none() || committed) {
                return;
            }
            if Instant::now() >= deadline {
                // Say where it stalled: the path, the two load flags, and every thread's log since
                // the load began (the page thread may never have been built, so no thread filter).
                let lines: Vec<String> = captured_log().lock().unwrap().get(mark..).unwrap_or_default()
                    .iter().map(|(thread, line)| format!("{thread:?} {line}")).collect();
                let tail = lines.len().saturating_sub(60);
                panic!(
                    "the load never ended: {} path, loading={loading}, committed={committed}, after {:?}; \
                     {} log lines since the load began, last {}:\n{}",
                    if view.content.is_some() { "content-thread" } else { "in-process" },
                    started.elapsed(),
                    lines.len(),
                    lines.len() - tail,
                    lines[tail..].concat()
                );
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The page's answer to `script`, on either path.
    fn read(view: &RustKitView, script: &str) -> String {
        read_within(view, script, EVENT_LIMIT)
    }

    /// `read`, waiting up to `wait` for the answer (a page that is still
    /// spinning answers only once the live stop ends the spin).
    fn read_within(view: &RustKitView, script: &str, wait: Duration) -> String {
        let Some(thread) = &view.content else {
            return view.execute_script_sync(script).unwrap_or_default();
        };
        let mut rx = thread.eval(script);
        let deadline = Instant::now() + wait;
        loop {
            if let Ok(answer) = rx.try_recv() {
                return answer.unwrap_or_default();
            }
            assert!(Instant::now() < deadline, "the page did not answer {script}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `behind` was asked of a page whose thread is held by a script, so the page answers it only once the
    /// script has ended: with no answer yet, `what` did not wait for the page.
    fn assert_still_held(behind: &mut oneshot::Receiver<Result<String, String>>, what: &str) {
        let answer = behind.try_recv();
        assert!(
            matches!(answer, Err(oneshot::error::TryRecvError::Empty)),
            "{what} lasted until the page's script had ended: {answer:?}"
        );
    }

    /// Set a page timer whose callback never ends by itself, and wake the view, as the event loop does,
    /// until it runs: it says so in the console, which is read without the page. Then wake the view fifty
    /// times more, and the page is still held: no wake waited for it. Returns a question asked behind the
    /// callback, for [`assert_still_held`].
    /// The callback calls `spin()`: Boa's loop limit (row JS1) counts per call frame, so the live stop
    /// (30 s, LIVE_SCRIPT_STOP_MS), not the iteration cap, ends it.
    fn spin_the_page(view: &RustKitView) -> oneshot::Receiver<Result<String, String>> {
        // The console keeps the lines of earlier documents, so each spin has a line of its own. It keeps a
        // string's length, not its text (`inspector.rs`), so the length is what tells them apart.
        static SPINS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1_000);
        let length = SPINS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let line = format!("<string len={length}>");
        let _ = view.devtools_ask(rustkit_engine::DevtoolsQuery::Attach(true));
        let _ = read(view, &format!(
            "function spin(){{var x=0;for(var i=0;i<20000;i++){{x+=i;}}return x;}} \
             setTimeout(function () {{ console.log('x'.repeat({length})); while (true) {{ spin(); }} }}, 30); 'armed'"
        ));
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut asked = view.devtools_ask(rustkit_engine::DevtoolsQuery::Console { since: 0 });
        loop {
            assert!(Instant::now() < deadline, "the page's timer never ran");
            wake(view);
            std::thread::sleep(Duration::from_millis(2));
            match asked.try_recv() {
                Ok(rustkit_engine::DevtoolsAnswer::Console(console))
                    if console.entries.iter().any(|e| e.message == line) =>
                {
                    break;
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
                _ => asked = view.devtools_ask(rustkit_engine::DevtoolsQuery::Console { since: 0 }),
            }
        }
        let mut behind = view.content.as_ref().expect("a page with a thread").eval("1");
        let mut wakes: Vec<Duration> = (0..50)
            .map(|_| {
                std::thread::sleep(Duration::from_millis(2));
                let woke = Instant::now();
                wake(view);
                woke.elapsed()
            })
            .collect();
        wakes.sort_unstable();
        println!("the window's wakes while the page spins: median {:?}, longest {:?}", wakes[25], wakes[49]);
        assert_still_held(&mut behind, "the window's wakes");
        behind
    }

    const SPIN_PAGE: &str = "<body style='margin:0'><div style='width:300px;height:200px'></div>\
<script>window.clicks = 0; document.addEventListener('click', function () { window.clicks++; });</script></body>";

    /// M4 acceptance (Atlas 22:05, 10-21): with a page script spinning, the
    /// URL bar's navigation takes effect at once. The page's thread sends the
    /// request, so the script has to end first, and this one never ends by
    /// itself: either the navigation stops it or, 30 s in, the live stop does.
    /// The page logs a stop before it takes the next command, so when the new
    /// page is requested the log says which it was. How long the request took
    /// is printed, not judged: the machine has a part in it.
    #[test]
    fn content_thread_a_url_bar_navigation_ends_a_spinning_page_script_and_is_requested() {
        // The subscriber is in place before the content thread starts.
        let _ = captured_log();
        let view = content_view();
        let (base, log) = logging_server(SPIN_PAGE);
        load_and_settle(&view, &base);
        let mark = log_mark();
        let _behind = spin_the_page(&view);
        let at = Instant::now();
        view.wry_load_url(&format!("{base}next")).unwrap();
        let taken = at.elapsed();
        let requested = loop {
            if let Some(when) = log.lock().unwrap().iter().find(|(path, _)| path == "/next").map(|(_, when)| *when) {
                break when.saturating_duration_since(at);
            }
            assert!(at.elapsed() < Duration::from_secs(90), "the new page was never requested");
            wake(&view);
            std::thread::sleep(Duration::from_millis(1));
        };
        let page_log = view_log(&view, mark);
        let stops = budget_stops(&page_log);
        println!("navigation taken in {taken:?}, page requested in {requested:?}, stops logged {stops:?}");
        // The spin is a timer's callback. With no line for it the log would say nothing about how it ended.
        assert!(stops.iter().any(|(source, _)| source == "timers"), "the log has no line for the end of the page's timer: {page_log}");
        assert!(
            stops.iter().all(|(_, ran_ms)| *ran_ms < rustkit_engine::LIVE_SCRIPT_STOP_MS),
            "the navigation waited until the live stop ended the page's script: {page_log}"
        );
    }

    /// M4 acceptance: with a page script spinning, a click is taken by the
    /// window while the script still runs, and the page hears it once the
    /// spin is stopped: queued, never dropped. All five must be heard.
    fn a_click_is_taken_while_a_page_script_spins_and_is_not_dropped(view: RustKitView) {
        let (base, _log) = logging_server(SPIN_PAGE);
        load_and_settle(&view, &base);
        let mut behind = spin_the_page(&view);
        let taken: Vec<Duration> = (0..5)
            .map(|_| {
                let at = Instant::now();
                view.mouse_down_at_point(10.0, 10.0);
                let _ = view.click_at_point(10.0, 10.0);
                view.render();
                at.elapsed()
            })
            .collect();
        println!("clicks taken in {taken:?}");
        // Heard only once the live stop ends the spin: it is still running.
        assert_still_held(&mut behind, "taking the clicks");
        // The live stop (30 s, LIVE_SCRIPT_STOP_MS) ends the spin; then the
        // listener runs. The read queues behind the spin, so it waits past it.
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            wake(&view);
            let left = deadline.saturating_duration_since(Instant::now());
            let heard = read_within(&view, "String(window.clicks)", left);
            if heard.contains('5') {
                break;
            }
            assert!(Instant::now() < deadline, "of five clicks the page heard {heard}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn content_thread_a_click_is_taken_while_a_page_script_spins_and_is_not_dropped() {
        a_click_is_taken_while_a_page_script_spins_and_is_not_dropped(content_view());
    }

    /// Independent R1 on #730, SHOULD-FIX 3: with the page on its own
    /// thread, the window's focus and scroll questions used to be asked
    /// and read back at once, so they always missed. A focused field then
    /// looked unfocused and Backspace or the arrows were dropped.
    #[test]
    fn content_thread_the_window_learns_a_click_focused_a_field_and_a_scroll_reports_a_change() {
        let view = content_view();
        let (base, _log) = logging_server(
            "<body style='margin:0'><input id=f style='width:200px;height:40px'>\
<div style='height:3000px'></div></body>",
        );
        load_and_settle(&view, &base);
        let _ = view.focus_at_point(20.0, 20.0);
        let deadline = Instant::now() + EVENT_LIMIT;
        while !view.has_focused_element() {
            assert!(Instant::now() < deadline, "the window never learned the field was focused");
            wake(&view);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(read(&view, "document.activeElement.id").contains('f'));
        assert!(view.scroll_by(0.0, -200.0), "a scroll reported no change");
        let deadline = Instant::now() + EVENT_LIMIT;
        while !read(&view, "String(window.scrollY > 0)").contains("true") {
            assert!(Instant::now() < deadline, "the page never scrolled");
            wake(&view);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// #764 re-cut: the Inspector's questions borrowed an engine the window
    /// no longer has once the page runs on its own thread (the shipped
    /// default). They are asked through the page protocol and answered
    /// without the window waiting.
    #[test]
    fn content_thread_the_inspector_gets_the_dom_tree_and_an_element() {
        use rustkit_engine::{DevtoolsAnswer, DevtoolsQuery};
        let view = content_view();
        let (base, _log) = logging_server("<body><p id=hello class=greeting>hi</p></body>");
        load_and_settle(&view, &base);
        let answer = |query| {
            let mut rx = view.devtools_ask(query);
            let deadline = Instant::now() + EVENT_LIMIT;
            loop {
                match rx.try_recv() {
                    Ok(answer) => return answer,
                    Err(_) => assert!(Instant::now() < deadline, "the Inspector was never answered"),
                }
                wake(&view);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let DevtoolsAnswer::Tree(Some(tree)) = answer(DevtoolsQuery::DomTree { root: None, reveal: None }) else {
            panic!("no DOM tree");
        };
        fn find(node: &rustkit_engine::DevtoolsNode) -> Option<usize> {
            if node.id.as_deref() == Some("hello") {
                return Some(node.node_id);
            }
            node.children.iter().find_map(find)
        }
        let node = find(&tree).expect("the tree has #hello");
        let DevtoolsAnswer::Element(Some(element)) = answer(DevtoolsQuery::Element(node)) else {
            panic!("no element");
        };
        assert_eq!((element.tag.as_str(), element.classes.clone()), ("p", vec!["greeting".to_string()]));
    }

    /// #730 delta R1 NIT: a new document starts with nothing focused. The
    /// window kept the old page's answer until the page next reported, so
    /// the first key on the new page went to the page instead of the window.
    #[test]
    fn content_thread_a_new_document_starts_with_no_focused_field() {
        let view = content_view();
        let (base, _log) = logging_server(
            "<body style='margin:0'><input id=f style='width:200px;height:40px'></body>",
        );
        load_and_settle(&view, &base);
        focus_the_field(&view);
        view.load_url_blocking(&base, LoadBy::User);
        assert!(!view.page_focused.get(), "a navigation kept the old page's focused field");
        load_and_settle(&view, &base);
        focus_the_field(&view);
        view.load_html_internal("<body><p>new tab</p></body>").unwrap();
        assert!(!view.page_focused.get(), "New Tab kept the old page's focused field");
    }

    fn focus_the_field(view: &RustKitView) {
        let _ = view.focus_at_point(20.0, 20.0);
        let deadline = Instant::now() + EVENT_LIMIT;
        while !view.has_focused_element() {
            assert!(Instant::now() < deadline, "the window never learned the field was focused");
            wake(view);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Independent R1 on #730, NIT 4: a script navigation the old page
    /// sent just before New Tab replaced it must not pull the new tab page
    /// away.
    #[test]
    fn content_thread_a_script_navigation_from_the_page_a_new_tab_replaced_is_dropped() {
        let view = content_view();
        let (base, _log) = logging_server("<body><p>old</p></body>");
        load_and_settle(&view, &base);
        let _ = view.content.as_ref().unwrap().eval(&format!("location.href = '{base}elsewhere'; 'sent'"));
        view.load_html_internal("<body><p>new tab</p></body>").unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            wake(&view);
            assert!(
                view.take_script_navigation().is_none(),
                "the replaced page's navigation pulled the new tab away"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// `MainEventsCleared` harvests in `process_events` and `render`, then
    /// takes on the next wake. A URL-bar load or New Tab in that gap used
    /// to leave the copy in `script_nav`, and the next take followed the
    /// page the user had just left.
    fn harvest_script_navigation(view: &RustKitView, needle: &str) {
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            view.process_events();
            let buffered = view.script_nav.borrow().clone();
            if let Some((url, _, _, _)) = buffered.as_ref() {
                assert!(url.contains(needle), "harvested {url}, wanted {needle}");
                return;
            }
            assert!(Instant::now() < deadline, "the page never asked to navigate");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn content_thread_a_harvested_script_navigation_is_taken_while_that_page_is_current() {
        let view = content_view();
        let (base, _log) = logging_server("<body><p>old</p></body>");
        load_and_settle(&view, &base);
        let _ = read(&view, &format!("location.href = '{base}elsewhere'; 'sent'"));
        harvest_script_navigation(&view, "elsewhere");
        let taken = view.take_script_navigation();
        assert!(
            taken.as_ref().is_some_and(|(url, from_user)| url.contains("elsewhere") && !*from_user),
            "the page's own navigation was dropped: {taken:?}"
        );
    }

    #[test]
    fn content_thread_a_harvested_script_navigation_does_not_override_new_tab() {
        let view = content_view();
        let (base, _log) = logging_server("<body><p>old</p></body>");
        load_and_settle(&view, &base);
        let _ = read(&view, &format!("location.href = '{base}elsewhere'; 'sent'"));
        harvest_script_navigation(&view, "elsewhere");
        view.load_html_internal("<body><p>new tab</p></body>").unwrap();
        assert!(
            view.take_script_navigation().is_none(),
            "a script navigation harvested before New Tab pulled the new tab away"
        );
    }

    #[test]
    fn content_thread_a_harvested_script_navigation_does_not_override_a_url_bar_load() {
        let view = content_view();
        let (base, _log) = logging_server("<body><p>old</p></body>");
        load_and_settle(&view, &base);
        let _ = read(&view, &format!("location.href = '{base}elsewhere'; 'sent'"));
        harvest_script_navigation(&view, "elsewhere");
        view.load_url_blocking(&format!("{base}typed"), LoadBy::User);
        let taken = view.take_script_navigation();
        assert!(
            taken.is_none(),
            "a script navigation harvested before the URL bar overrode it: {taken:?}"
        );
    }

    /// Whether the view holds a close its page asked for, harvested and not yet taken.
    fn close_waiting(view: &RustKitView) -> bool {
        view.close_asked.get().is_some()
    }

    /// WINDOW-CLOSE (R2 on #2417): a close the page asked for, harvested before a URL-bar load (or
    /// a tab's address in a shared view) moved the view on, closes nothing: the tab now shows
    /// another page. Run by `cargo test -p hiwave-app --features rustkit --bin hiwave close_request`.
    #[test]
    fn content_thread_a_harvested_close_request_does_not_close_the_page_loaded_after_it() {
        let view = content_view();
        let (base, _log) = logging_server("<body><p>old</p></body>");
        load_and_settle(&view, &base);
        view.set_close_rights(true);
        assert_eq!(read(&view, "close(); String(closed)"), r#"String("true")"#);
        let deadline = Instant::now() + EVENT_LIMIT;
        while !close_waiting(&view) {
            assert!(Instant::now() < deadline, "the page never asked to close");
            view.process_events();
            std::thread::sleep(Duration::from_millis(5));
        }
        view.load_url_blocking(&format!("{base}typed"), LoadBy::User);
        assert!(!view.take_close_request(), "a close harvested before the URL bar's load");
    }

    /// WINDOW-CLOSE (R2 on #2417): a page thread started again hears its tab's rights anew; it
    /// would keep the defaults (a tab the person opened, more than one entry) for good. Run by
    /// `cargo test -p hiwave-app --features rustkit --bin hiwave close_request`.
    #[test]
    fn a_restarted_page_is_sent_its_close_request_rights_again() {
        let base = slow_server(Duration::ZERO, "<p>fine</p>");
        let view = breakable_view();
        load_and_settle(&view, &base);
        view.set_close_rights(true);
        view.replace_failed(PageFailure::Crashed);
        load_and_settle(&view, &base);
        view.set_close_rights(true);
        assert_eq!(read(&view, "close(); String(closed)"), r#"String("true")"#, "the restarted page knows a page opened its tab");
        assert!(wake_while(&view, EVENT_LIMIT, close_waiting).is_some(), "close_request: never asked");
        assert!(view.take_close_request());
    }

    /// NAV-FORMS (R1 on #1820): the "Script navigation" log line names what
    /// asked, on both paths: the same-thread view the app runs by default
    /// (no HIWAVE_CONTENT_THREAD) and the content thread. A take that finds
    /// nothing leaves no older navigation's initiator behind. Run by
    /// `cargo test -p hiwave-app --features rustkit --bin hiwave initiator`.
    #[test]
    fn a_script_navigation_names_its_initiator_on_both_paths() {
        for (kind, view) in [("same thread", view()), ("content thread", content_view())] {
            let (base, _log) =
                logging_server("<body><script>function goElsewhere(){ location.href = 'elsewhere'; }</script></body>");
            load_and_settle(&view, &base);
            let _ = read(&view, "goElsewhere(); 'sent'");
            let deadline = Instant::now() + EVENT_LIMIT;
            let url = loop {
                wake(&view);
                if let Some((url, _)) = view.take_script_navigation() {
                    break url;
                }
                assert!(Instant::now() < deadline, "{kind}: the page never asked to navigate");
                std::thread::sleep(Duration::from_millis(5));
            };
            assert!(url.ends_with("/elsewhere"), "{kind}: {url}");
            let initiator = view.script_navigation_initiator();
            assert!(
                initiator.starts_with("kind=assign frames=goElsewhere@"),
                "{kind}: initiator {initiator:?}"
            );
            assert!(view.take_script_navigation().is_none(), "{kind}: taken twice");
            assert_eq!(view.script_navigation_initiator(), "", "{kind}: a stale initiator stayed");
        }
    }

    /// WINDOW-OPEN: a person's click that calls `window.open`, and one on a
    /// `target=_blank` link, reach the app as tabs to open, on both paths: the
    /// same-thread view the app runs by default and the content thread. Neither
    /// navigates the page itself. Run by
    /// `cargo test -p hiwave-app --features rustkit --bin hiwave open_request`.
    #[test]
    fn an_open_request_reaches_the_app_on_both_paths() {
        for (kind, view) in [("same thread", view()), ("content thread", content_view())] {
            let (base, _log) = logging_server(
                "<body style=\"margin:0\"><button style=\"display:block;width:200px;height:40px\" \
                 onclick=\"window.open('popup.html')\">open</button>\
                 <a href=\"next.html\" target=\"_blank\" style=\"display:block;width:200px;height:40px\">next</a></body>",
            );
            load_and_settle(&view, &base);
            for (x, y, want, opener) in [(20.0, 20.0, "/popup.html", true), (20.0, 60.0, "/next.html", false)] {
                view.mouse_down_at_point(x, y);
                let outcome = view.click_at_point(x, y);
                assert!(outcome.navigate.is_none(), "{kind}: the page itself navigated to {:?}", outcome.navigate);
                let deadline = Instant::now() + EVENT_LIMIT;
                let opened = loop {
                    wake(&view);
                    let opened = view.take_open_requests();
                    if !opened.is_empty() {
                        break opened;
                    }
                    assert!(Instant::now() < deadline, "{kind}: no tab requested for {want}");
                    std::thread::sleep(Duration::from_millis(5));
                };
                assert_eq!(opened.len(), 1, "{kind}: {opened:?}");
                assert!(opened[0].url.ends_with(want), "{kind}: {opened:?}");
                assert_eq!(opened[0].opener, opener, "{kind}: {opened:?}");
                assert!(view.take_script_navigation().is_none(), "{kind}: the page navigated itself too");
            }
        }
    }

    #[test]
    fn a_buffered_navigation_is_stale_once_a_newer_id_is_accepted() {
        assert!(!stale_nav(4, 4), "the document on screen is still current");
        assert!(!stale_nav(4, 0), "an id of 0 is not a document");
        assert!(stale_nav(4, 3), "an older document's request is stale");
    }

    fn content_view() -> RustKitView {
        RustKitView::headless_content(Bounds::new(0, 0, 400, 300))
    }

    #[test]
    fn content_views_stop_a_script_that_outruns_the_budget() {
        assert!(content_engine_builder().config().interrupt_scripts_at_budget);
        // The engine's default (parity-capture, the board) lets it run on.
        assert!(!rustkit_engine::EngineConfig::default().interrupt_scripts_at_budget);
    }

    // ── H19: the script budget stops a runaway script, and the page recovers ──
    //
    // Real window, batch 44 (develop 28c79bff): `h19_spin` and `i0a_script`
    // read as "a script that never ends is never stopped, and the page never
    // comes back". These run the production content view (the content
    // thread and `content_engine_builder`, the path the owner runs) and keep the
    // two claims apart: first the watchdog (the budget is armed, a spin is
    // stopped, and the log says why), then recovery after the stop.

    /// The app's log lines, as the app's own subscriber would write them,
    /// each with the thread that wrote it. One subscriber for the test
    /// binary, and the crate's tests run in parallel: every content view's
    /// page logs on its own thread, so a test reads only its view's lines
    /// (batch 46: counted unscoped, a sibling's `source=timers` stops were
    /// read as this view's).
    fn captured_log() -> &'static CapturedLog {
        static LOG: std::sync::OnceLock<&'static CapturedLog> = std::sync::OnceLock::new();
        LOG.get_or_init(|| {
            let log: &'static CapturedLog = Box::leak(Box::new(std::sync::Mutex::new(Vec::new())));
            struct Line(&'static CapturedLog);
            impl std::io::Write for Line {
                fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                    let text = String::from_utf8_lossy(buf).into_owned();
                    self.0.lock().unwrap().push((std::thread::current().id(), text));
                    Ok(buf.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            let subscriber = tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .with_writer(move || Line(log))
                .finish();
            let _ = tracing::subscriber::set_global_default(subscriber);
            log
        })
    }

    type CapturedLog = std::sync::Mutex<Vec<(std::thread::ThreadId, String)>>;

    /// Where the captured log ends now.
    fn log_mark() -> usize {
        captured_log().lock().unwrap().len()
    }

    /// The thread `view`'s page runs on, once the content thread has built it.
    fn page_thread(view: &RustKitView) -> std::thread::ThreadId {
        let thread = view.content.as_ref().expect("a content view");
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            if let Some(id) = thread.page_thread() {
                return id;
            }
            assert!(Instant::now() < deadline, "the content thread never built its page");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// What `view`'s page logged from `mark` on, and nothing another view's did.
    fn view_log(view: &RustKitView, mark: usize) -> String {
        let page = page_thread(view);
        let log = captured_log().lock().unwrap();
        log.get(mark..)
            .unwrap_or_default()
            .iter()
            .filter(|(thread, _)| *thread == page)
            .map(|(_, line)| line.as_str())
            .collect()
    }

    /// Wake the view until `done` holds or `limit` passes; how long it took.
    fn wake_while(view: &RustKitView, limit: Duration, mut done: impl FnMut(&RustKitView) -> bool) -> Option<Duration> {
        let started = Instant::now();
        while started.elapsed() < limit {
            wake(view);
            if done(view) {
                return Some(started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    fn loading(view: &RustKitView) -> bool {
        *view.loading.borrow()
    }

    /// h19_spin.html's script: nested `forEach` callbacks (no loop
    /// statement, so the loop-iteration limit never counts it) with a host
    /// call every 4096.
    const H19_PAGE: &str = "<body style='margin:0;background:#fff'><p id=p>spin</p>\
<div style='width:200px;height:100px;background:#00ff00'></div>\
<script>var spun = 0; var row = new Array(100000).fill(0);\
row.forEach(function () { row.forEach(function () { spun++; if (spun % 4096 === 0) { document.getElementById('p'); } }); });</script>\
<script>window.after = true;</script></body>";

    /// The bare loop: no host call, no callback, one loop statement.
    const PURE_SPIN_PAGE: &str = "<body style='margin:0'><p id=p>spin</p>\
<script>window.first = true; while (true) {}</script>\
<script>window.after = true;</script></body>";

    /// The same shape with no host call at all: pure JavaScript, and still
    /// no loop statement. Only the watchdog's interrupt word can stop it.
    const PURE_CALLBACK_SPIN_PAGE: &str = "<body style='margin:0'><p id=p>spin</p>\
<script>var spun = 0; var row = new Array(100000).fill(0);\
row.forEach(function () { row.forEach(function () { spun++; }); });</script>\
<script>window.after = true;</script></body>";

    /// The H19 pins' load budget and live stop (#1612): the app's content
    /// builder with a 500 ms budget and a 2 s stop. The pins check the stop
    /// logic, not the 30 s: at 30 s each pin cost 30 s of the gate's app
    /// stage, and in parallel debug runs a bare `while (true)` reached the 1G
    /// loop-iteration limit (~28 s) before the stop. One pin keeps the real
    /// 30 s, run alone (`content_thread_the_real_30_s_live_stop_...`).
    const PIN_BUDGET_MS: u64 = 500;
    const PIN_STOP_MS: u64 = 2_000;

    fn short_stop_view() -> RustKitView {
        RustKitView::headless_content_with(
            content_engine_builder().script_budget_ms(PIN_BUDGET_MS).live_script_stop_ms(PIN_STOP_MS),
            Bounds::new(0, 0, 400, 300),
        )
    }

    /// Load `page` on a content view with the pins' short stop
    /// ([`short_stop_view`]) and wake it until the load has ended.
    fn load_spin(page: &'static str) -> (RustKitView, Duration, String) {
        // The subscriber is in place before the content thread starts.
        let _ = captured_log();
        load_spin_on(short_stop_view(), page)
    }

    /// Load `page` on `view` and wake it until the load has ended. Returns
    /// the view, how long the load took and the log it wrote.
    fn load_spin_on(view: RustKitView, page: &'static str) -> (RustKitView, Duration, String) {
        let _ = captured_log();
        let mark = log_mark();
        let (base, _log) = logging_server(page);
        let started = Instant::now();
        view.wry_load_url(&base).unwrap();
        // `loading` is set by the thread's first event; give it a moment.
        let _ = wake_while(&view, Duration::from_millis(300), |_| false);
        let ended = wake_while(&view, Duration::from_secs(60), |v| !loading(v));
        assert!(ended.is_some(), "the load never ended: {}", view_log(&view, mark));
        let log = view_log(&view, mark);
        (view, started.elapsed(), log)
    }

    /// `Script stopped at the live stop source=… elapsed_ms=…` (or `… at the
    /// stop grace`, `… at the script budget`: the engine names the stop since
    /// #1612): the line the real-window driver reads.
    fn budget_stops(log: &str) -> Vec<(String, u64)> {
        log.lines()
            .filter(|line| {
                ["live stop", "stop grace", "script budget"]
                    .iter()
                    .any(|kind| line.contains(&format!("Script stopped at the {kind} ")))
            })
            .map(|line| {
                let field = |name: &str| {
                    line.split_whitespace()
                        .find_map(|word| word.strip_prefix(name))
                        .unwrap_or_default()
                        .to_string()
                };
                (field("source="), field("elapsed_ms=").parse().unwrap_or(0))
            })
            .collect()
    }

    /// [`budget_stops`] of the page's scripts only. Once a load script has
    /// been stopped, every lifecycle step after it (`event:*`, the load's
    /// `timers`) runs with the 50 ms stop grace (#1612: a load pays the 30 s
    /// live stop once), and one the page
    /// thread is held in past that (heavy machine load: #1015, #1034) logs
    /// a stop of its own. That is a claim about the step, not the script
    /// (T44).
    fn script_stops(log: &str) -> Vec<(String, u64)> {
        budget_stops(log)
            .into_iter()
            .filter(|(source, _)| !source.starts_with("event:") && source != "timers")
            .collect()
    }

    /// Stage 1 (watchdog): h19_spin.html's script, during the load, on the
    /// content thread with the app's builder. A started load script is
    /// stopped at the live stop, not at the load budget (load budget fix B,
    /// owner 2026-12-02, #1612), and the log names it and how long it ran.
    /// The pins' 2 s stop past a 500 ms budget ([`short_stop_view`]).
    #[test]
    fn content_thread_a_load_script_that_never_ends_is_stopped_at_the_live_stop_and_logged() {
        let (_view, took, log) = load_spin(H19_PAGE);
        let stops = script_stops(&log);
        assert_eq!(stops.len(), 1, "{log}");
        assert_eq!(stops[0].0, "inline#1", "{log}");
        assert!((PIN_STOP_MS..PIN_STOP_MS + 3_000).contains(&stops[0].1), "stopped after {} ms", stops[0].1);
        assert!(log.contains("Script stopped at the live stop source=inline#1"), "{log}");
        assert!(took < Duration::from_secs(20), "the load took {took:?}");
    }

    /// The same, at the app's real 30 s live stop past its 15 s budget. Run
    /// alone, not in the parallel app stage (30 s of wall clock):
    /// `cargo test -p hiwave-app --features rustkit -- --ignored content_thread_the_real_30_s_live_stop`.
    /// H19_PAGE's spin makes host calls and has no loop statement, so the
    /// loop-iteration limit cannot end it first.
    #[test]
    #[ignore = "the real 30 s live stop: run alone with --ignored (#1612)"]
    fn content_thread_the_real_30_s_live_stop_ends_a_load_script_that_never_ends() {
        let _ = captured_log();
        let (_view, took, log) = load_spin_on(content_view(), H19_PAGE);
        let stops = script_stops(&log);
        assert_eq!(stops.len(), 1, "{log}");
        assert_eq!(stops[0].0, "inline#1", "{log}");
        assert!((30_000..32_000).contains(&stops[0].1), "stopped after {} ms", stops[0].1);
        assert!(took < Duration::from_secs(45), "the load took {took:?}");
    }

    /// Stage 1: pure JavaScript, no host call and no loop statement (so
    /// neither the deadline's host-call check nor the loop limit can end
    /// it): the watchdog stops it at the live stop (#1612; the pins' 2 s).
    #[test]
    fn content_thread_a_pure_js_spin_with_no_host_call_is_stopped_at_the_live_stop() {
        let (view, took, log) = load_spin(PURE_CALLBACK_SPIN_PAGE);
        let stops = script_stops(&log);
        assert_eq!(stops.len(), 1, "{log}");
        assert!((PIN_STOP_MS..PIN_STOP_MS + 3_000).contains(&stops[0].1), "stopped after {} ms", stops[0].1);
        assert!(took < Duration::from_secs(20), "the load took {took:?}");
        // The page still runs script once the load is over.
        assert_eq!(read(&view, "String(typeof window.spun)"), r#"String("number")"#);
    }

    /// Stage 1: a bare `while (true) {}`. The 10M loop-iteration count that
    /// used to end it first is gone (JS1; the app has no such limit now), so
    /// the live stop (the pins' 2 s; 30 s in the app, #1612) ends it, and the log says so
    /// (until H19 nothing in the log said why the load just took longer).
    #[test]
    fn content_thread_a_bare_while_true_in_a_load_script_is_stopped_and_the_log_says_why() {
        let _ = assert_bare_spin_stopped_and_said(PURE_SPIN_PAGE, "inline#1");
    }

    /// T44: the same bare loop, with a `load` listener that outlives the
    /// 50 ms stop grace (`rustkit_js::control::STOP_GRACE`) a lifecycle step
    /// gets once the loop has been stopped (a load pays the 30 s live stop
    /// once, #1612). The step's own stop line
    /// (`source=event:load`) is the one a page thread held past 50 ms in
    /// that step writes under heavy machine load (#1015 at load ~20, #1034
    /// at 29): it is not a second line about the loop.
    #[test]
    fn content_thread_a_bare_while_true_is_logged_once_when_a_lifecycle_step_is_stopped_too() {
        let log = assert_bare_spin_stopped_and_said(PURE_SPIN_THEN_HELD_LOAD_PAGE, "inline#2");
        // The fixture did hold the step: its own line is there.
        let steps = budget_stops(&log);
        assert!(steps.iter().any(|(source, _)| source == "event:load"), "{log}");
    }

    /// [`PURE_SPIN_PAGE`] after a script that holds `load` for 200 ms.
    const PURE_SPIN_THEN_HELD_LOAD_PAGE: &str = "<body style='margin:0'><p id=p>spin</p>\
<script>addEventListener('load', function () { var t = Date.now(); while (Date.now() - t < 200) {} });</script>\
<script>window.first = true; while (true) {}</script>\
<script>window.after = true;</script></body>";

    /// Loads `page`, whose script `source` is a bare `while (true) {}`, and
    /// checks the budget ended it and exactly one log line says so. The line
    /// is written on the page thread before the load ends, so it is waited
    /// for (bounded) rather than read once; a lifecycle step's own stop is
    /// not a line about the script ([`script_stops`]).
    fn assert_bare_spin_stopped_and_said(page: &'static str, source: &str) -> String {
        let mark = log_mark();
        let (view, took, _) = load_spin(page);
        assert!(took < Duration::from_secs(20), "the load took {took:?}");
        let _ = wake_while(&view, EVENT_LIMIT, |v| !script_stops(&view_log(v, mark)).is_empty());
        let log = view_log(&view, mark);
        let why = script_stops(&log);
        assert_eq!(why.len(), 1, "not one line says why the script ended:\n{log}");
        assert_eq!(why[0].0, source, "{log}");
        assert_eq!(read(&view, "String(window.first)"), r#"String("true")"#);
        log
    }

    /// Stage 1, after the load: a timer's bare `while (true) {}` is ended,
    /// and the log says why.
    #[test]
    fn content_thread_a_bare_while_true_in_a_timer_is_stopped_and_the_log_says_why() {
        let (view, _took, _log) = load_spin(SPIN_PAGE);
        let mark = log_mark();
        let _ = read(&view, "setTimeout(function () { while (true) {} }, 30); 'armed'");
        // The live stop is 30 s (owner, 2026-11-21).
        let said = wake_while(&view, Duration::from_secs(45), |v| {
            let log = view_log(v, mark);
            log.contains("Script stopped at the loop-iteration limit") || !budget_stops(&log).is_empty()
        });
        assert!(said.is_some(), "no line says why the timer ended:\n{}", view_log(&view, mark));
    }

    /// i0a_spin.html on the content thread, without the driver's Cmd+T (the
    /// new tab is loaded into the same content view, so the page it was
    /// measuring is gone). The page ticks; a timer then starts a spin the
    /// live stop (30 s) stops, and a timer due in the same turn asks
    /// for `/asked`.
    const RECOVERY_PAGE: &str = "<body style='margin:0;background:#fff'><p id=p>alive</p>\
<div style='width:200px;height:100px;background:#00ff00'></div>\
<script>\
window.ticks = 0; window.answered = 0; window.stopped_at = -1;\
setInterval(function () { window.ticks++; }, 50);\
window.go = function () {\
  setTimeout(function () { var x = new XMLHttpRequest(); x.open('GET', '/asked');\
    x.onload = function () { document.getElementById('p'); window.answered++; }; x.send(); }, 300);\
  setTimeout(function () { var spun = 0; var row = new Array(100000).fill(0);\
    row.forEach(function () { row.forEach(function () { spun++; if (spun % 4096 === 0) { document.getElementById('p'); } }); }); }, 300);\
};\
</script></body>";

    /// Loads [`RECOVERY_PAGE`], starts the spin and wakes the view until the
    /// live stop has stopped it. Returns the view, the log mark at the
    /// stop and the green frame it showed before.
    fn spin_and_stop() -> (RustKitView, Arc<std::sync::Mutex<Vec<(String, Instant)>>>, usize) {
        let _ = captured_log();
        let mark = log_mark();
        let view = content_view();
        let (base, requests) = logging_server(RECOVERY_PAGE);
        load_and_settle(&view, &base);
        let ticking = wake_while(&view, EVENT_LIMIT, |v| read(v, "String(window.ticks > 3)").contains("true"));
        assert!(ticking.is_some(), "the loaded page never ticked");
        assert!(green_frame(&view), "the page's frame is not green before the spin");
        let _ = read(&view, "window.go(); 'armed'");
        // The live stop is 30 s (owner, 2026-11-21).
        let stopped = wake_while(&view, Duration::from_secs(45), |v| {
            budget_stops(&view_log(v, mark)).iter().any(|(source, _)| source == "timers")
        });
        assert!(stopped.is_some(), "the spin was never stopped:\n{}", view_log(&view, mark));
        // One stop, one reason: the error that unwinds a budget stop reads
        // as the loop limit's and must not be logged as one.
        let _ = wake_while(&view, Duration::from_millis(300), |_| false);
        let log = view_log(&view, mark);
        assert!(!log.contains("Script stopped at the loop-iteration limit"), "{log}");
        (view, requests, log_mark())
    }

    /// The latest frame the window holds draws the page's green box.
    fn green_frame(view: &RustKitView) -> bool {
        let commit = view.latest_commit.borrow().clone();
        let Some(list) = commit.and_then(|commit| commit.list) else {
            return false;
        };
        format!("{:?}", list.commands).contains("r: 0, g: 255, b: 0")
    }

    /// Stage 2 (recovery): after the stop, the page's interval runs again.
    #[test]
    fn content_thread_after_a_budget_stop_a_fresh_timer_callback_runs() {
        let (view, _requests, _mark) = spin_and_stop();
        let before: u64 = read_within(&view, "String(window.ticks)", HELD_LIMIT).trim_start_matches("String(\"").trim_end_matches("\")").parse().unwrap();
        let ticked = wake_while(&view, HELD_LIMIT, |v| {
            let now: u64 = read_within(v, "String(window.ticks)", HELD_LIMIT).trim_start_matches("String(\"").trim_end_matches("\")").parse().unwrap_or(0);
            now >= before + 3
        });
        assert!(ticked.is_some(), "the page never ticked again after the stop (ticks {before})");
    }

    /// Stage 2: the request asked in the stopped turn is answered to the page.
    #[test]
    fn content_thread_after_a_budget_stop_the_request_made_in_the_stopped_turn_completes() {
        let (view, requests, mark) = spin_and_stop();
        let answered = wake_while(&view, HELD_LIMIT, |v| read_within(v, "String(window.answered)", HELD_LIMIT).contains("1"));
        let asked = requests.lock().unwrap().iter().filter(|(path, _)| path == "/asked").count();
        assert!(answered.is_some(), "asked {asked}, onload never ran:\n{}", view_log(&view, mark));
    }

    /// Stage 2: the window keeps the last good frame (the green box); no
    /// blank commit replaces it after the stop.
    #[test]
    fn content_thread_after_a_budget_stop_the_last_good_frame_stays_visible() {
        let (view, _requests, _mark) = spin_and_stop();
        let _ = wake_while(&view, Duration::from_secs(1), |_| false);
        assert!(green_frame(&view), "the frame after the stop does not draw the page");
    }

    /// PAGE-RECOVERY: a request handler that breaks the page thread the way a
    /// bug in page code does: a panic at `/panic`, no return at `/hang`.
    /// While `hold` is set the page is still loading when it breaks.
    #[derive(Default)]
    struct Breaks {
        hold: Arc<std::sync::atomic::AtomicBool>,
    }

    impl rustkit_net::InterceptHandler for Breaks {
        fn intercept(&self, request: &rustkit_net::Request) -> rustkit_net::InterceptAction {
            match request.url.path() {
                "/panic" => {
                    while self.hold.load(std::sync::atomic::Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    panic!("page code panics (test)")
                }
                "/hang" => std::thread::sleep(Duration::from_secs(20)),
                _ => {}
            }
            rustkit_net::InterceptAction::Allow
        }
    }

    fn breakable_view() -> RustKitView {
        breakable_view_with(Breaks::default())
    }

    fn breakable_view_with(breaks: Breaks) -> RustKitView {
        let mut interceptor = rustkit_net::RequestInterceptor::new();
        interceptor.add_handler(Arc::new(breaks));
        RustKitView::headless_content_with(content_view_builder().request_interceptor(interceptor), Bounds::new(0, 0, 400, 300))
    }

    /// Turn the loop until the page's body text has `want`. A page that does not answer is asked
    /// again: its thread may be dead, or new.
    fn wait_for_text(view: &RustKitView, want: &str) {
        let started = Instant::now();
        let mut last = String::from("no answer");
        while started.elapsed() < Duration::from_secs(15) {
            let mut answer = view.eval_answer("document.body ? document.body.textContent : ''");
            for _ in 0..100 {
                wake(view);
                if let Ok(answer) = answer.try_recv() {
                    last = format!("{answer:?}");
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if last.contains(want) {
                return;
            }
        }
        panic!("no {want:?} after 15 s; the page's last answer: {last}");
    }

    #[test]
    fn a_tab_whose_page_panicked_can_still_go_somewhere_else() {
        let base = slow_server(Duration::ZERO, "<p>fine</p>");
        let view = breakable_view();
        view.wry_load_url(&format!("{base}panic")).unwrap();
        for _ in 0..200 {
            wake(&view);
            std::thread::sleep(Duration::from_millis(5));
        }
        view.wry_load_url(&base).unwrap();
        wait_for_text(&view, "fine");
    }

    #[test]
    fn a_page_that_panics_shows_what_happened_and_the_other_tab_lives_on() {
        let base = slow_server(Duration::ZERO, "<p>fine</p>");
        let (broken, other) = (breakable_view(), breakable_view());
        load_and_settle(&other, &base);
        let _ = read(&other, "window.kept = 'kept'");
        let url = format!("{base}panic");
        broken.wry_load_url(&url).unwrap();
        wait_for_text(&broken, "This page stopped working");
        assert!(!broken.page_loading(), "the spinner stops");
        let shown = broken.take_chrome_updates();
        assert_eq!((shown.url.as_deref(), shown.settled), (Some(url.as_str()), true), "the bar shows the page that failed");
        assert_eq!(broken.recovery.restarts.borrow().len(), 1, "one failure, one new thread");
        assert!(read(&other, "window.kept").contains("kept"), "the other tab's page is the same document");
        // The toolbar's Reload asks for the page that failed, not for the error page.
        assert!(broken.nav_reload());
        assert_eq!(broken.recovery.failed_url.borrow().as_deref(), None);
        // The old error page has the same text: the new one is there when the view has failed again.
        assert!(wake_while(&broken, Duration::from_secs(15), |v| v.recovery.failed_url.borrow().is_some()).is_some());
        wait_for_text(&broken, "This page stopped working");
        // The button on the page asks for the same page, in the same history entry.
        let _ = read(&broken, "document.getElementById('reload').click()");
        let asked = (0..400).find_map(|_| {
            wake(&broken);
            std::thread::sleep(Duration::from_millis(5));
            broken.take_script_navigation()
        });
        assert_eq!(asked.map(|(url, _)| url), Some(url));
        assert!(broken.replace_next.get());
    }

    /// A page says whose document is on screen while it loads: the one before it. The window has
    /// heard that when the page breaks, as it has whenever a load takes longer than one wake.
    fn break_once_the_page_before_was_named(view: &RustKitView, hold: &std::sync::atomic::AtomicBool, before: &str) {
        let heard = wake_while(view, Duration::from_secs(15), |v| v.current_url.borrow().as_deref() == Some(before));
        assert!(heard.is_some(), "the loading page named {before}: {:?}", view.current_url.borrow());
        hold.store(false, std::sync::atomic::Ordering::Release);
        assert!(wake_while(view, Duration::from_secs(15), |v| v.recovery.failed_url.borrow().is_some()).is_some());
        wait_for_text(view, "This page stopped working");
    }

    #[test]
    fn a_page_that_breaks_while_it_loads_is_named_and_not_the_page_before_it() {
        let base = slow_server(Duration::ZERO, "<p>fine</p>");
        let breaks = Breaks::default();
        let hold = Arc::clone(&breaks.hold);
        let view = breakable_view_with(breaks);
        load_and_settle(&view, &base);
        let url = format!("{base}panic");
        hold.store(true, std::sync::atomic::Ordering::Release);
        view.wry_load_url(&url).unwrap();
        assert_eq!(view.current_url.borrow().as_deref(), Some(url.as_str()));
        break_once_the_page_before_was_named(&view, &hold, &base);
        assert_eq!(view.take_chrome_updates().url.as_deref(), Some(url.as_str()), "the bar");
        assert_eq!(view.recovery.failed_url.borrow().as_deref(), Some(url.as_str()), "what Reload loads");
    }

    /// The error page stands in for the page that never came, in the tab's history too: Back leads
    /// to the page before it, and Reload does not take that page's entry.
    #[test]
    fn back_from_the_error_page_leads_to_the_page_before_it() {
        let base = slow_server(Duration::ZERO, "<p>fine</p>");
        let breaks = Breaks::default();
        let hold = Arc::clone(&breaks.hold);
        let view = breakable_view_with(breaks);
        load_and_settle(&view, &base);
        hold.store(true, std::sync::atomic::Ordering::Release);
        view.wry_load_url(&format!("{base}panic")).unwrap();
        assert_eq!(view.history.borrow().shown.paths(), (vec!["/"], 0), "on its way");
        break_once_the_page_before_was_named(&view, &hold, &base);
        assert_eq!(view.history.borrow().shown.paths(), (vec!["/", "/panic"], 1), "its error page is on screen");
        // The page's own Reload button replaces the entry on screen.
        let _ = view.take_chrome_updates();
        let _ = read(&view, "document.getElementById('reload').click()");
        let asked = wake_while(&view, Duration::from_secs(15), |v| v.script_nav.borrow().is_some()).and_then(|_| view.take_script_navigation());
        view.wry_load_url(&asked.expect("the button asks for the page").0).unwrap();
        assert!(wake_while(&view, Duration::from_secs(15), |v| v.recovery.failed_url.borrow().is_some()).is_some());
        assert_eq!(view.history.borrow().shown.paths(), (vec!["/", "/panic"], 1), "after Reload");
        assert!(view.nav_back());
        wait_for_text(&view, "fine");
        assert!(wake_while(&view, Duration::from_secs(15), |v| v.history.borrow().shown.paths().1 == 0).is_some());
        assert_eq!(view.history.borrow().shown.paths(), (vec!["/", "/panic"], 0), "after Back");
    }

    #[test]
    fn the_error_page_of_a_failed_reload_still_has_its_button() {
        let base = slow_server(Duration::ZERO, "<p>fine</p>");
        let breaks = Breaks::default();
        let hold = Arc::clone(&breaks.hold);
        let view = breakable_view_with(breaks);
        let url = format!("{base}panic");
        view.wry_load_url(&url).unwrap();
        wait_for_text(&view, "This page stopped working");
        hold.store(true, std::sync::atomic::Ordering::Release);
        assert!(view.nav_reload());
        break_once_the_page_before_was_named(&view, &hold, "about:blank");
        let _ = read(&view, "document.getElementById('reload').click()");
        let asked = wake_while(&view, Duration::from_secs(15), |v| v.script_nav.borrow().is_some()).and_then(|_| view.take_script_navigation());
        assert_eq!(asked.map(|(url, _)| url), Some(url));
    }

    #[test]
    fn a_hung_page_is_replaced_without_waiting_for_it() {
        let base = slow_server(Duration::ZERO, "<p>fine</p>");
        let view = breakable_view();
        load_and_settle(&view, &base);
        view.wry_load_url(&format!("{base}hang")).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        view.replace_failed(PageFailure::Hung);
        wait_for_text(&view, "This page stopped responding");
        assert!(started.elapsed() < Duration::from_secs(10));
        view.wry_load_url(&base).unwrap();
        wait_for_text(&view, "fine");
    }

    #[test]
    fn a_page_that_fails_every_time_is_left_alone_until_the_person_loads_something() {
        let view = breakable_view();
        for _ in 0..RESTARTS_MAX + 3 {
            view.replace_failed(PageFailure::Crashed);
        }
        assert_eq!(view.recovery.restarts.borrow().len(), RESTARTS_MAX);
        // Left alone, the view still knows what Reload loads.
        let url = format!("{}panic", slow_server(Duration::ZERO, "<p>fine</p>"));
        view.wry_load_url(&url).unwrap();
        assert!(wake_while(&view, Duration::from_secs(15), |v| v.content.as_ref().unwrap().failure().is_some()).is_some());
        wake(&view);
        // The load is over: the spinner stops and the bar keeps the address, said once.
        assert!(!view.page_loading(), "the spinner stops");
        let shown = view.take_chrome_updates();
        assert_eq!((shown.loading, shown.settled, shown.url.as_deref()), (Some(false), true, Some(url.as_str())));
        wake(&view);
        assert_eq!(view.take_chrome_updates().loading, None, "said once");
        *view.current_url.borrow_mut() = Some("https://before.example/".into());
        wake(&view);
        assert_eq!(view.recovery.restarts.borrow().len(), RESTARTS_MAX);
        assert_eq!(view.recovery.failed_url.borrow().as_deref(), Some(url.as_str()));
    }

    #[test]
    fn the_failed_pages_address_cannot_leave_its_script() {
        let html = failed_page_html(PageFailure::Crashed, Some("https://a.example/?q=</script><script>alert(1)</script>'\"\\"));
        assert_eq!(html.matches("</script>").count(), 1, "{html}");
        assert!(!failed_page_html(PageFailure::Crashed, Some("hiwave://report")).contains("<script"));
        assert!(!failed_page_html(PageFailure::Hung, None).contains("<button"));
    }

    #[test]
    fn an_app_owned_view_loads_its_page_again_and_says_so() {
        let view = RustKitView::headless_content_with(app_engine_builder(), Bounds::new(0, 0, 400, 300));
        view.set_app_owned();
        view.load_html_internal("<p>app page</p>").unwrap();
        wait_for_text(&view, "app page");
        let _ = read(&view, "document.body.textContent = 'old'");
        view.replace_failed(PageFailure::Crashed);
        wait_for_text(&view, "app page");
        assert!(read(&view, "typeof window.ipc").contains("object"), "still the app's page");
        assert!(view.take_restarted() && !view.take_restarted());
    }

    /// The browser's own `hiwave://` pages open from its UI only. Each way a
    /// page can start a navigation, to `hiwave://report`: what the page asks
    /// the window for goes to the app's handler as the event loop sends it
    /// (`NavInitiator::Page`), and the tab keeps its page, as Chrome keeps
    /// a page for each of these with `chrome://settings`.
    mod internal_nav {
        use super::*;
        use crate::internal_nav_tests::{active_tab_url, state_with_tab, RecordingChrome};
        use crate::{navigate_content, NavInitiator, NavOutcome};

        /// What the page asked the window to load within `wait`, taken as
        /// the event loop takes it.
        fn requested(view: &RustKitView, wait: Duration) -> Option<String> {
            let deadline = Instant::now() + wait;
            loop {
                wake(view);
                if let Some((url, _)) = view.take_script_navigation() {
                    return Some(url);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// Load `body` (it shows `stay-marker`), run `act`, and hand what the
        /// page asks for to the app as a page-started navigation. With
        /// `reaches_app` the page's request must reach the app (so the
        /// app's check is what keeps the page); without, the engine itself
        /// sends nothing: `location`, a scripted `click()` and a meta
        /// refresh request http(s) URLs only (`web_history.js`), and the
        /// app's check stands behind that.
        fn page_stays(body: &'static str, act: impl Fn(&RustKitView), reaches_app: bool) {
            let view = content_view();
            let (base, log) = logging_server(body);
            load_and_settle(&view, &base);
            let (state, _dir) = state_with_tab(&base);
            let chrome = RecordingChrome::default();
            act(&view);
            let asked = requested(&view, if reaches_app { EVENT_LIMIT } else { Duration::from_secs(2) });
            if reaches_app {
                assert!(
                    asked.as_deref().is_some_and(|u| u.to_ascii_lowercase().starts_with("hiwave:")),
                    "the page's request did not reach the app: {asked:?}"
                );
            } else {
                assert_eq!(asked, None, "the page's request reached the app");
            }
            if let Some(url) = asked {
                let outcome = navigate_content(url.clone(), NavInitiator::Page, &state, &view, &chrome);
                assert_eq!(outcome, NavOutcome::Refused, "{url} was followed");
            }
            // Anything the handler started has had time to land.
            assert_eq!(requested(&view, Duration::from_millis(500)), None, "a second request");
            assert!(read(&view, "location.href").contains(&base), "the page left: {}", read(&view, "location.href"));
            assert!(read(&view, "document.body.textContent").contains("stay-marker"), "the page's document was replaced");
            assert_eq!(active_tab_url(&state), base, "the tab's URL changed");
            assert!(!chrome.told_url(), "the address bar was told a new URL");
            assert_eq!(log.lock().unwrap().len(), 1, "the page was loaded again");
        }

        fn script(js: &'static str) -> impl Fn(&RustKitView) {
            move |view| {
                let _ = read(view, &format!("{js}; 'ran'"));
            }
        }

        #[test]
        fn a_location_assignment_to_an_internal_page_is_refused() {
            page_stays("<p>stay-marker</p>", script("location.href = 'hiwave://report'"), false);
        }

        #[test]
        fn location_assign_to_an_internal_page_is_refused() {
            page_stays("<p>stay-marker</p>", script("location.assign('hiwave://report')"), false);
        }

        #[test]
        fn location_replace_to_an_internal_page_is_refused() {
            page_stays("<p>stay-marker</p>", script("location.replace('hiwave://report')"), false);
        }

        #[test]
        fn a_user_click_on_a_link_to_an_internal_page_is_refused() {
            page_stays(
                "<body style='margin:0'><a href='hiwave://report' style='display:block;height:100px'>stay-marker</a></body>",
                |view| {
                    view.mouse_down_at_point(10.0, 10.0);
                    let _ = view.click_at_point(10.0, 10.0);
                },
                true,
            );
        }

        #[test]
        fn a_scripted_click_on_a_link_to_an_internal_page_is_refused() {
            page_stays(
                "<a id=a href='hiwave://report'>stay-marker</a>",
                script("document.getElementById('a').click()"),
                false,
            );
        }

        #[test]
        fn enter_in_a_form_that_submits_to_an_internal_page_is_refused() {
            page_stays(
                "<body style='margin:0'><form action='hiwave://report'><input id=f name=q value=x \
style='width:200px;height:40px'></form><p>stay-marker</p></body>",
                |view| {
                    let _ = view.focus_at_point(20.0, 20.0);
                    let deadline = Instant::now() + EVENT_LIMIT;
                    while !view.has_focused_element() {
                        assert!(Instant::now() < deadline, "the field never took focus");
                        wake(view);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    let _ = view.handle_text_key(0x0D, "\r", false, false, false);
                },
                true,
            );
        }

        #[test]
        fn form_submit_to_an_internal_page_is_refused() {
            page_stays(
                "<form id=f action='hiwave://report'><input name=q value=x></form><p>stay-marker</p>",
                script("document.getElementById('f').submit()"),
                true,
            );
        }

        #[test]
        fn a_meta_refresh_to_an_internal_page_is_refused() {
            page_stays(
                "<meta http-equiv=refresh content='0;url=hiwave://report'><p>stay-marker</p>",
                |_| {},
                false,
            );
        }

        /// RustKit has no `window.open` yet; nothing reaches the app. The
        /// WebKit fallback's new-window handler checks the same way.
        #[test]
        fn window_open_of_an_internal_page_opens_nothing() {
            page_stays(
                "<p>stay-marker</p>",
                script("try { window.open && window.open('hiwave://report'); } catch (e) {}"),
                false,
            );
        }

        /// A frame's `src` is the engine's (a cross-origin `src` is not
        /// fetched); it never becomes a navigation of the tab.
        #[test]
        fn an_iframe_of_an_internal_page_does_not_navigate_the_tab() {
            page_stays("<iframe src='hiwave://report'></iframe><p>stay-marker</p>", |_| {}, false);
        }

        /// Chrome's console line for the refusal, in the page's console.
        #[test]
        fn the_refusal_is_logged_to_the_pages_console() {
            let view = content_view();
            let (base, _log) = logging_server("<p>stay-marker</p>");
            load_and_settle(&view, &base);
            let _ = view.devtools_ask(rustkit_engine::DevtoolsQuery::Attach(true));
            let (state, _dir) = state_with_tab(&base);
            let chrome = RecordingChrome::default();
            let outcome = navigate_content("hiwave://report".into(), NavInitiator::Page, &state, &view, &chrome);
            assert_eq!(outcome, NavOutcome::Refused);
            let deadline = Instant::now() + EVENT_LIMIT;
            loop {
                wake(&view);
                let mut rx = view.devtools_ask(rustkit_engine::DevtoolsQuery::Console { since: 0 });
                let answer = loop {
                    match rx.try_recv() {
                        Ok(answer) => break Some(answer),
                        Err(oneshot::error::TryRecvError::Empty) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(_) => break None,
                    }
                };
                if let Some(rustkit_engine::DevtoolsAnswer::Console(console)) = answer {
                    if let Some(entry) =
                        console.entries.iter().find(|e| e.message.starts_with("Not allowed to load local resource"))
                    {
                        assert_eq!(entry.level, "error");
                        return;
                    }
                }
                assert!(Instant::now() < deadline, "no console line for the refused navigation");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}
