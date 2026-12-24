//! Loading a page in a test the way the app does.
//!
//! The defaults of `EngineConfig` are not the app's values: with them a load runs 5 s of the page's timers ahead and waits
//! for what the page asks for after `load`. A page can be right that way and wrong in the app (#2243). A test of what a page
//! does takes one of these:
//!
//! - [`load`] with [`both`]: the same page with the defaults and as the app has it, when the test reads the engine itself;
//! - [`AppPage`]: the page on its content thread, with the app's own loop and real time, when script can tell what happened.
//!
//! Not covered: the system clipboard, the cookie jar the tabs share, the shield, AVFoundation's media players, the window.

use super::*;
use crate::script_net_tests::serve_routes;
use std::time::{Duration, Instant};

/// The engine's defaults, and the app's values.
pub(crate) fn both() -> [EngineConfig; 2] {
    [EngineConfig::default(), EngineConfig::as_the_app()]
}

/// Loads `url`. In an engine with the app's values the page then has live turns in real time, until it is quiet.
pub(crate) fn load(engine: &mut Engine, view: EngineViewId, url: Url) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    // One runtime for both: a request that leaves the load unanswered is still out on it.
    rt.block_on(async {
        engine.load_url(view, url).await.expect("load_url");
        if engine.config.post_load_requests_live {
            live_until_quiet(engine, view).await;
        }
    });
}

/// Live turns, one each 16 ms, until ten in a row had nothing to do and no timer is due within half a second. A page that
/// never rests gets 3 s in which no request is on its way. Panics when one still is after 30 s: the test would else fail on
/// what the page has not got yet.
async fn live_until_quiet(engine: &mut Engine, view: EngineViewId) {
    let start = Instant::now();
    let (mut last, mut idle_since, mut quiet) = (start, start, 0);
    while quiet < 10 && idle_since.elapsed() < Duration::from_secs(3) {
        tokio::time::sleep(Duration::from_millis(16)).await;
        let elapsed = last.elapsed().as_millis() as u64;
        last += Duration::from_millis(elapsed);
        let turn = engine.pump_live_real(view, elapsed).await;
        if turn.in_flight > 0 {
            assert!(start.elapsed() < Duration::from_secs(30), "{} requests of the page are still unanswered", turn.in_flight);
            idle_since = Instant::now();
        }
        let rests = turn.timers_ran == 0
            && turn.requests == 0
            && turn.in_flight == 0
            && !turn.relaid_out
            && turn.next_timer_ms.is_none_or(|ms| ms > 500);
        quiet = if rests { quiet + 1 } else { 0 };
    }
}

/// A page on a content thread of its own, with the app's values: loaded, scripted and timed as in a tab.
pub(crate) struct AppPage(ContentThread);

impl AppPage {
    /// Returns when the load is complete; the page lives on.
    pub(crate) fn open(url: Url) -> Self {
        let builder = EngineBuilder::new().with_config(EngineConfig::as_the_app());
        let page = ContentThread::spawn(builder, Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("content thread");
        let nav = page.navigate(url);
        let end = Instant::now() + Duration::from_secs(30);
        let complete = |e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, nav_id } if nav_id == nav);
        while !page.poll().into_iter().any(complete) {
            assert!(Instant::now() < end, "the load did not complete");
            std::thread::sleep(Duration::from_millis(5));
        }
        Self(page)
    }

    /// `expr` as the page's script has it, as a string.
    pub(crate) fn read(&self, expr: &str) -> String {
        let mut answer = self.0.eval(&format!("String({expr})"));
        let end = Instant::now() + Duration::from_secs(30);
        let value = loop {
            if let Ok(value) = answer.try_recv() {
                break value.expect("script");
            }
            assert!(Instant::now() < end, "no answer to {expr}");
            std::thread::sleep(Duration::from_millis(2));
        };
        value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
    }

    /// Waits for `expr` to be `want`; it fails after 10 s with what it was.
    pub(crate) fn until(&self, expr: &str, want: &str) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let now = self.read(expr);
            if now == want {
                return;
            }
            assert!(Instant::now() < end, "{expr} is {now:?}, not {want:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Three requests: from a script, from the `load` listener and from a timer after it.
const PAGE: &str = "<body><script>
var log = [], loaded = 0;
function ask(tag) { fetch('/' + tag).then(function (r) { return r.text(); }).then(function (t) { log.push(t); }); }
ask('script');
window.addEventListener('load', function () { loaded = performance.now(); ask('load'); });
setTimeout(function () { log.push(performance.now() - loaded < 5000 ? 'timer in time' : 'timer late'); ask('timer'); }, 300);
</script></body>";
const DONE: &str = "/load,/script,/timer,timer in time";

fn page_url() -> (crate::script_net_tests::Server, Url) {
    let server = serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    (server, url)
}

#[test]
fn a_page_has_its_late_requests_and_timers_answered_either_way() {
    for config in both() {
        let app = config.post_load_requests_live;
        let (_server, url) = page_url();
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
        load(&mut engine, view, url);
        let log = engine.execute_script(view, "log.slice().sort().join(',')").unwrap();
        assert_eq!(log, format!("String(\"{DONE}\")"), "as the app: {app}");
    }
}

#[test]
fn a_page_on_its_content_thread_does_the_same() {
    let (_server, url) = page_url();
    let page = AppPage::open(url);
    page.until("log.slice().sort().join(',')", DONE);
}
