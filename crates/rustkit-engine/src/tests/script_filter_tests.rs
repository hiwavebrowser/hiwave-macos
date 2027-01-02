//! The shield's curated script filters, through the engine.
//!
//! Field report, 2026-12-20 (yahoo): the shield blocked AdShield's script host; the AdShield
//! bootstrap, an inline script Next.js inserts, then removed `<body>` and the page went blank.
//! The yahoo.com rule keeps that script from running there, and nowhere else.

use super::*;
use crate::script_net_tests::serve_routes;

/// Blocks `/ads/`, as the shield's lists block AdShield's script host.
struct BlockAds;

impl rustkit_net::InterceptHandler for BlockAds {
    fn intercept(&self, request: &rustkit_net::Request) -> rustkit_net::InterceptAction {
        if request.url.path().starts_with("/ads/") {
            rustkit_net::InterceptAction::Block
        } else {
            rustkit_net::InterceptAction::Allow
        }
    }
}

/// AdShield's shape: load a script from its host, and wipe the page when that fails.
const WIPE: &str = "const p=\"benji_as_bfa\"; var s = document.createElement('script'); s.src = '/ads/safe.min.js'; \
s.onerror = function () { setTimeout(function () { document.body.remove(); }, 0); }; document.head.appendChild(s);";

/// The bootstrap as the parser's own inline script.
fn parser_page() -> String {
    format!("<html><head><script>{WIPE}</script></head><body><p id=p>kept</p></body></html>")
}

/// The bootstrap as Next.js runs it: an inserted inline script, from a parser script that only
/// carries its text escaped (as yahoo's `self.__next_s` and flight data do), which must still run.
fn inserted_page() -> String {
    let escaped = WIPE.replace('"', "\\\"");
    format!(
        "<html><head><script>window.carrier = true; var t = document.createElement('script'); \
         t.textContent = \"{escaped}\"; document.head.appendChild(t);</script></head>\
         <body><p id=p>kept</p></body></html>"
    )
}

/// Loads `page` with `/ads/` blocked and the curated filters as if it were served from `site`,
/// runs live turns until the wipe would have run, and says whether `<body>` is still there.
fn body_survives(page: String, site: &'static str) -> (bool, Engine, EngineViewId) {
    let server = serve_routes(vec![("/", "text/html", page)]);
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(BlockAds));
    let mut engine = Engine::with_interceptor(EngineConfig::default(), Some(interceptor)).expect("engine");
    engine.set_script_filter(Some(Arc::new(move |_: &Url| hiwave_shield::script_filters::for_host(site))));
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap()))
        .expect("load_url");
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        rt.block_on(engine.pump_live(view, 20));
    }
    let alive = engine.execute_script(view, "document.body !== null").unwrap() == "Boolean(true)";
    (alive, engine, view)
}

#[test]
fn on_yahoo_the_adshield_bootstrap_does_not_run_and_the_body_survives() {
    let (alive, engine, view) = body_survives(parser_page(), "www.yahoo.com");
    assert!(alive, "parser script: {:#?}", engine.script_log(view));
    let (alive, mut engine, view) = body_survives(inserted_page(), "www.yahoo.com");
    assert!(alive, "inserted script: {:#?}", engine.script_log(view));
    assert_eq!(engine.execute_script(view, "window.carrier === true").unwrap(), "Boolean(true)");
}

/// WEATHER-ADBLOCK (2026-12-24, recorded page): weather.com's Admiral bootstrap tries its loader
/// script, and when that fails (the shield blocks it) puts a full-window "disable your
/// adblocker" overlay over the page. Its shape, with the name the running script has.
const ADMIRAL: &str = "var o=\"__apEarlyInstalled\"; var s = document.createElement('script'); s.src = '/ads/nvp.js'; \
s.onerror = function () { setTimeout(function () { var d = document.createElement('div'); d.id = 'wall'; \
document.body.appendChild(d); }, 0); }; document.head.appendChild(s);";

/// The bootstrap as Next.js inserts it, from flight data that carries its text escaped (weather.com's
/// `self.__next_f`), which must still run.
fn admiral_inserted_page() -> String {
    let escaped = ADMIRAL.replace('"', "\\\"");
    format!(
        "<html><head><script>window.carrier = true; var t = document.createElement('script'); \
         t.textContent = \"{escaped}\"; document.head.appendChild(t);</script></head>\
         <body><p id=p>kept</p></body></html>"
    )
}

/// Loads `page` as [`body_survives`] does and says whether Admiral's overlay went up.
fn admiral_wall(page: String, site: &'static str) -> (bool, Engine, EngineViewId) {
    let (_, mut engine, view) = body_survives(page, site);
    let wall = engine.execute_script(view, "document.getElementById('wall') !== null").unwrap() == "Boolean(true)";
    (wall, engine, view)
}

/// Run by the engine suite (`cargo test -p rustkit-engine --features headless --lib script_filter`).
#[test]
fn on_weather_com_the_admiral_bootstrap_does_not_run_and_no_wall_goes_up() {
    let (wall, mut engine, view) = admiral_wall(admiral_inserted_page(), "weather.com");
    assert!(!wall, "inserted script: {:#?}", engine.script_log(view));
    assert_eq!(engine.execute_script(view, "window.carrier === true").unwrap(), "Boolean(true)");
    let (wall, engine, view) = admiral_wall(admiral_inserted_page(), "www.example.com");
    assert!(wall, "the wall should go up off weather.com: {:#?}", engine.script_log(view));
}

#[test]
fn on_another_site_the_rule_does_nothing() {
    for page in [parser_page(), inserted_page()] {
        let (alive, engine, view) = body_survives(page, "www.example.com");
        assert!(!alive, "the wipe should run off yahoo: {:#?}", engine.script_log(view));
    }
}
