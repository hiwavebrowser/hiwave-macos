//! FORCED-LAYOUT-REUSE: a task that writes and then reads geometry builds
//! and lays out the document once. The read's forced layout builds it; the
//! relayout at the end of the task paints that tree instead of building the
//! same document again (census2x `elements-load-2x`, every mutate phase).
//!
//! The relayout still builds whenever something the forced build read has
//! changed since the read: a test per source below, each beside the same
//! task with nothing changed, which reuses (so each shows its own guard).
//! `verify` mode builds in full beside every reuse and compares the trees.
//!
//! Runs in: `cargo test -p rustkit-engine --lib --features headless forced_layout_reuse_tests`
//! (the headless engine suite, gate stage 1).

use super::*;
use crate::work_counters::{force_on_for_this_thread, work_counters, WorkCounters};

/// Forty rows, a fixed-width target, a control, a sticky bar and an element
/// scroller. Every rule a test below switches on is here from the start.
const PAGE: &str = "<!doctype html><html><head><style id=s>\
    body { margin: 0 } .row { height: 10px; margin: 1px } .alt .row { color: red }\
    #stick { position: sticky; top: 0; height: 10px }\
    #t { width: 100px; height: 10px }\
    @media (max-width: 350px) { #t { width: 53px } }\
    #t:hover { width: 54px }\
    #f { width: 100px } #f:focus { width: 55px }\
    #box { height: 30px; overflow: auto } #box div { height: 100px }\
    .tr { transition: width 1s linear }\
    @keyframes grow { to { width: 200px } } .an { animation: grow 1s linear 10s }\
    </style></head><body><div id=stick></div><div id=t></div><input id=f><div id=box><div></div></div>\
    <div id=list></div><div style='height: 2000px'></div>\
    <script>for (var i = 0; i < 40; i++) { var d = document.createElement('div'); d.className = 'row';\
      d.textContent = 'row ' + i; document.getElementById('list').appendChild(d); }</script>\
    </body></html>";

/// A write the forced read and the frame both build in full (a class on the
/// root restyles the document), then the read.
const WRITE_READ: &str = "document.documentElement.classList.toggle('alt'); window.__h = document.body.offsetHeight;";

/// The default path whatever the environment says: reuse on and incremental layout off (a suite
/// run with `RUSTKIT_INCREMENTAL_LAYOUT=verify` builds in full beside every reuse instead, which
/// these tests count as none).
fn default_modes() {
    forced_reuse::set_mode_for_test(Some(forced_reuse::Mode::On));
    incremental_layout::set_mode_for_test(Some(incremental_layout::Mode::Off));
}

fn engine_with(page: &str) -> (Engine, EngineViewId) {
    default_modes();
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, page).expect("load_html");
    (engine, view)
}

fn counted(engine: &mut Engine, view: EngineViewId, script: &str) -> WorkCounters {
    let before = work_counters().expect("counting is on");
    engine.execute_script(view, script).expect("script");
    work_counters().expect("counting is on").since(&before)
}

/// A number script reads from the view as laid out now.
fn number(engine: &mut Engine, view: EngineViewId, expr: &str) -> f64 {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    let text = value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value)
        .to_string();
    text.parse().unwrap_or_else(|_| panic!("{expr} read {value}"))
}

fn reuses(engine: &Engine, view: EngineViewId) -> u32 {
    engine.views.get(&view).unwrap().lay.forced_reuses.get()
}

/// The reuses of one task: `WRITE_READ`, then `after` in the same task.
fn task(engine: &mut Engine, view: EngineViewId, after: &str) -> u32 {
    let before = reuses(engine, view);
    engine.execute_script(view, &format!("{WRITE_READ}{after}")).expect("script");
    reuses(engine, view) - before
}

/// The reuses of `WRITE_READ` with `between` run after the task and before
/// its relayout.
fn held(engine: &mut Engine, view: EngineViewId, between: impl FnOnce(&mut Engine)) -> u32 {
    let before = reuses(engine, view);
    HOLD_SCRIPT_FLUSH.with(|h| h.set(true));
    let ran = engine.execute_script(view, WRITE_READ);
    HOLD_SCRIPT_FLUSH.with(|h| h.set(false));
    ran.expect("script");
    between(engine);
    engine.flush_script_dom_writes(view, None).expect("flush");
    reuses(engine, view) - before
}

fn width(engine: &mut Engine, view: EngineViewId, id: &str) -> f64 {
    number(engine, view, &format!("document.getElementById('{id}').getBoundingClientRect().width"))
}

#[test]
fn a_write_then_a_forced_read_then_the_frame_build_the_document_once() {
    let (mut engine, view) = engine_with(PAGE);
    force_on_for_this_thread(true);
    // What one build of this document restyles: a task that writes and does not read.
    let write_only = counted(&mut engine, view, "document.documentElement.classList.toggle('alt');");
    let write_read = counted(&mut engine, view, WRITE_READ);
    force_on_for_this_thread(false);
    assert_eq!(write_only.layout_passes, 1, "{write_only:?}");
    assert!(write_only.elements_restyled >= 40, "the whole document: {write_only:?}");
    assert_eq!(
        (write_read.layout_passes, write_read.elements_restyled),
        (1, write_only.elements_restyled),
        "the read's layout is the frame's: {write_read:?}"
    );
    assert_eq!(write_read.display_lists, 1, "{write_read:?}");
    // What is painted is the document as written: the second toggle took `alt` off again.
    assert_eq!(
        number(&mut engine, view, "document.documentElement.classList.contains('alt') ? 1 : 0"),
        0.0
    );
    let row_color = engine
        .execute_script(view, "getComputedStyle(document.querySelector('.row')).color")
        .unwrap();
    assert!(row_color.contains("rgb(0, 0, 0)"), "{row_color}");
}

#[test]
fn the_same_task_reuses_the_forced_tree_with_nothing_changed() {
    let (mut engine, view) = engine_with(PAGE);
    assert_eq!(task(&mut engine, view, ""), 1);
    assert_eq!(held(&mut engine, view, |_| {}), 1, "a flush after the task changes nothing");
}

#[test]
fn verify_finds_the_forced_tree_the_same_as_a_full_build() {
    let (mut engine, view) = engine_with(PAGE);
    forced_reuse::set_mode_for_test(Some(forced_reuse::Mode::Verify));
    let before = forced_reuse::differences();
    for write in [
        "document.documentElement.classList.toggle('alt');",
        "document.getElementById('list').appendChild(document.createElement('div')).className = 'row';",
        "document.querySelector('.row').textContent = 'longer text in the first row';",
        "document.getElementById('list').lastChild.remove();",
    ] {
        engine
            .execute_script(view, &format!("{write} window.__h = document.body.offsetHeight;"))
            .expect("script");
    }
    forced_reuse::set_mode_for_test(None);
    assert_eq!(forced_reuse::differences(), before);
    assert_eq!(reuses(&engine, view), 0, "verify paints the full build");
}

// One test per source the forced build reads: changed after the read, the frame builds.

#[test]
fn a_dom_write_after_the_read_is_built() {
    let (mut engine, view) = engine_with(PAGE);
    assert_eq!(task(&mut engine, view, "document.getElementById('t').style.width = '50px';"), 0);
    assert_eq!(width(&mut engine, view, "t"), 50.0);
}

#[test]
fn a_cssom_rule_inserted_after_the_read_is_built() {
    let (mut engine, view) = engine_with(PAGE);
    let insert = "var sh = document.getElementById('s').sheet; sh.insertRule('#t { width: 51px }', sh.cssRules.length);";
    assert_eq!(task(&mut engine, view, insert), 0);
    assert_eq!(width(&mut engine, view, "t"), 51.0);
}

#[test]
fn adopted_style_sheets_set_after_the_read_are_built() {
    let (mut engine, view) = engine_with(PAGE);
    let adopt = "var a = new CSSStyleSheet(); a.replaceSync('#t { width: 52px }'); document.adoptedStyleSheets = [a];";
    assert_eq!(task(&mut engine, view, adopt), 0);
    assert_eq!(width(&mut engine, view, "t"), 52.0);
}

#[test]
fn a_resize_after_the_read_is_built_with_its_media_queries() {
    let (mut engine, view) = engine_with(PAGE);
    let resized = held(&mut engine, view, |engine| {
        engine
            .resize_view(view, Bounds { x: 0, y: 0, width: 300, height: 300 })
            .expect("resize");
    });
    assert_eq!(resized, 0);
    assert_eq!(width(&mut engine, view, "t"), 53.0, "the (max-width: 350px) rule");
}

#[test]
fn web_fonts_installed_after_the_read_are_built() {
    const AHEM: &[u8] = include_bytes!("../../rustkit-text/tests/fixtures/Ahem.ttf");
    let (mut engine, view) = engine_with(PAGE);
    let fonts = held(&mut engine, view, |_| {
        let face = rustkit_layout::webfonts::WebFontFace {
            family: "ReuseFace".into(),
            weight: 400,
            italic: false,
            data: std::sync::Arc::new(AHEM.to_vec()),
        };
        rustkit_layout::webfonts::install("forced-reuse-test", &[face]);
    });
    assert_eq!(fonts, 0);
}

#[test]
fn an_image_that_arrives_after_the_read_is_built() {
    /// A 1x1 PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00,
        0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00,
        0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f, 0x0f, 0x00, 0x02, 0x87, 0x01, 0x80,
        0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let (mut engine, view) = engine_with(PAGE);
    let images = held(&mut engine, view, |engine| {
        let url = Url::parse("http://forced-reuse.invalid/dot.png").unwrap();
        engine
            .lctx
            .image_manager
            .insert_fetched(&url, Some("image/png"), PNG)
            .expect("a 1x1 png decodes");
    });
    assert_eq!(images, 0);
}

#[test]
fn a_transition_the_forced_build_started_is_built() {
    let (mut engine, view) = engine_with(PAGE);
    engine.execute_script(view, "document.getElementById('t').className = 'tr';").unwrap();
    let start = "document.getElementById('t').style.width = '60px'; window.__h = document.body.offsetHeight;";
    let before = reuses(&engine, view);
    engine.execute_script(view, start).unwrap();
    assert_eq!(reuses(&engine, view) - before, 0, "a transition runs");
}

#[test]
fn a_css_animation_waiting_out_its_delay_is_built() {
    // It starts on the clock alone, which may move between the read and the frame.
    let (mut engine, view) = engine_with(PAGE);
    engine.execute_script(view, "document.getElementById('t').className = 'an';").unwrap();
    assert_eq!(task(&mut engine, view, ""), 0);
}

#[test]
fn a_script_animation_started_after_the_read_is_built() {
    let (mut engine, view) = engine_with(PAGE);
    let animate = "document.getElementById('t').animate([{ opacity: 0 }, { opacity: 1 }], { duration: 1000 });";
    assert_eq!(task(&mut engine, view, animate), 0);
}

#[test]
fn a_hover_after_the_read_is_built() {
    let (mut engine, view) = engine_with(PAGE);
    // #t is the 100x10 box under the 10px sticky bar.
    let hovered = held(&mut engine, view, |engine| engine.mouse_move_at_point(view, 20.0, 15.0));
    assert_eq!(hovered, 0);
    assert_eq!(width(&mut engine, view, "t"), 54.0, "#t:hover");
}

#[test]
fn a_focus_moved_after_the_read_is_built() {
    let (mut engine, view) = engine_with(PAGE);
    // The border box: 100px of content and the control's own padding and border.
    let unfocused = width(&mut engine, view, "f");
    let relayouts = engine.relayout_stats(view).unwrap().relayouts;
    task(&mut engine, view, "document.getElementById('f').focus();");
    assert_eq!(width(&mut engine, view, "f"), unfocused - 45.0, "#f:focus, 55px of content");
    assert!(
        engine.relayout_stats(view).unwrap().relayouts >= relayouts + 2,
        "the task's relayout, then the focus's own"
    );
}

#[test]
fn a_window_scroll_after_the_read_is_built_with_the_sticky_bar_in_place() {
    let (mut engine, view) = engine_with(PAGE);
    assert_eq!(task(&mut engine, view, "window.scrollTo(0, 100);"), 0);
    assert_eq!(
        number(&mut engine, view, "document.getElementById('stick').getBoundingClientRect().top"),
        0.0,
        "sticky at the top of the scrolled viewport"
    );
}

#[test]
fn an_element_scroll_after_the_read_is_built() {
    let (mut engine, view) = engine_with(PAGE);
    assert_eq!(task(&mut engine, view, "document.getElementById('box').scrollTop = 30;"), 0);
}

#[test]
fn a_write_to_a_frames_document_after_the_read_is_built() {
    use crate::script_net_tests::serve_routes;
    let page = "<!doctype html><html><head><style>body { margin: 0 } .alt p { color: red }</style></head>\
        <body><p>parent</p><iframe id=fr src=/child.html></iframe></body></html>";
    let server = serve_routes(vec![
        ("/", "text/html", page.to_string()),
        ("/child.html", "text/html", "<!doctype html><body><div id=c>child</div></body>".to_string()),
    ]);
    default_modes();
    let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let loaded = "(function () { var d = document.getElementById('fr').contentDocument;\
        return d && d.getElementById('c') ? 1 : 0; })()";
    let started = std::time::Instant::now();
    while number(&mut engine, view, loaded) != 1.0 {
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "the frame never loaded");
        std::thread::sleep(std::time::Duration::from_millis(20));
        rt.block_on(engine.pump_live(view, 20));
    }
    assert_eq!(task(&mut engine, view, ""), 1, "the same task with the frame left alone");
    let child_write = "document.getElementById('fr').contentDocument.getElementById('c').textContent = 'written';";
    assert_eq!(task(&mut engine, view, child_write), 0);
}


#[test]
fn a_custom_element_defined_after_the_read_is_built() {
    // `:defined` is document state outside the tree (#1644 R1): a define after the read must not
    // leave the `:not(:defined)` rule painted.
    let page = "<!doctype html><html><head><style>body { margin: 0 }\
        x-a { display: block; width: 70px; height: 10px } x-a:not(:defined) { display: none }\
        </style></head><body><x-a id=x></x-a><p>text</p></body></html>";
    let (mut engine, view) = engine_with(page);
    assert_eq!(width(&mut engine, view, "x"), 0.0, "undefined: not displayed");
    let define = "customElements.define('x-a', class extends HTMLElement {});";
    assert_eq!(task(&mut engine, view, define), 0);
    assert_eq!(width(&mut engine, view, "x"), 70.0, "defined: displayed");
}
