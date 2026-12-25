//! A script over the size limit is not run, its element hears `error`, and the log and the page's console name it.
//! The limits here are small ones; what a page gets is pinned by [`the_limits_a_page_gets`].

use super::*;
use crate::inspector_engine_tests::{inspected_engine, records, runtime, serve, Route, TestServer};

const LIMITS: ScriptSizeLimits = ScriptSizeLimits { script: 4096, page: 8192, large: 1024 };

/// A script of `bytes` that says it ran.
fn script(name: &str, bytes: usize) -> String {
    let code = format!("ran('{name}');//");
    format!("{code}{}", "x".repeat(bytes - code.len()))
}

const START: &str = "<!doctype html><script>var log = []; function ran(s) { log.push('ran ' + s); } \
function heard(e) { log.push(e.type + ' ' + e.target.id); }</script>";

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    server: TestServer,
}

impl Page {
    fn load(body: &str, routes: Vec<Route>) -> Self {
        let mut routes = routes;
        routes.push(Route::html("/", format!("{START}{body}")));
        routes.push(Route::html("/next", format!("{START}{body}")));
        let server = serve(routes);
        let config = EngineConfig { script_size_limits: LIMITS, nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let (engine, view) = inspected_engine(config);
        let mut page = Page { engine, view, rt: runtime(), server };
        page.go("/");
        page
    }

    fn go(&mut self, path: &str) {
        self.rt.block_on(self.engine.load_url(self.view, self.server.url(path))).expect("load_url");
    }

    /// The page's log once it has `lines` lines, or after two seconds.
    fn log(&mut self, lines: usize) -> String {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let log = self.engine.execute_script(self.view, "log.join(', ')").unwrap();
            if log.split(", ").count() >= lines || std::time::Instant::now() > until {
                return log.trim_start_matches("String(\"").trim_end_matches("\")").to_string();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.rt.block_on(self.engine.pump_live(self.view, 20));
        }
    }

    /// The errors on the page's console, without the server's address.
    fn errors(&self) -> Vec<String> {
        console_errors(&self.engine, self.view, self.server.port)
    }
}

fn console_errors(engine: &Engine, view: EngineViewId, port: u16) -> Vec<String> {
    let records = records(engine, view);
    let message = |record: &InspectorRecord| match &record.event {
        InspectorEvent::Console { level: inspector::ConsoleLevel::Error, message, .. } => {
            Some(message.replace(&format!("http://127.0.0.1:{port}"), ""))
        }
        _ => None,
    };
    records.iter().filter_map(message).collect()
}

fn over(place: &str) -> String {
    format!("Script not run: {place} has 4097 bytes, and a script may have 4096")
}

fn sizes() -> Vec<Route> {
    let route = |path, body| Route::ok(path, "text/javascript", body);
    vec![route("/fits.js", script("fits", 4096)), route("/over.js", script("over", 4097))]
}

#[test]
fn the_limits_a_page_gets() {
    const MIB: usize = 1024 * 1024;
    let limits = EngineConfig::default().script_size_limits;
    assert_eq!((limits.script, limits.page, limits.large), (24 * MIB, 48 * MIB, 4 * MIB));
}

#[test]
fn a_script_of_the_markup_over_the_limit_is_skipped_and_says_so() {
    let page = "<script src=/fits.js onload=heard(event) id=a></script><script src=/over.js onload=heard(event) onerror=heard(event) id=b></script>\
        <script type=module src=/over.js onload=heard(event) onerror=heard(event) id=c></script><script>ran('last')</script>";
    let mut page = Page::load(page, sizes());
    assert_eq!(page.log(5), "ran fits, load a, error b, ran last, error c");
    assert_eq!(page.errors(), [over("/over.js"), over("/over.js")]);
}

/// An inline script has no `error` event of its own.
#[test]
fn an_inline_script_over_the_limit_is_skipped_and_says_so() {
    let inline = |bytes, id: &str| format!("<script id={id} onerror=heard(event)>{}</script>", script(id, bytes));
    let body = format!("{}{}<script>ran('last')</script>", inline(4096, "a"), inline(4097, "b"));
    let mut page = Page::load(&body, Vec::new());
    assert_eq!(page.log(2), "ran a, ran last");
    assert_eq!(page.errors(), [over("inline#3")]);

    // The same document without a URL.
    let (mut engine, view) = inspected_engine(EngineConfig { script_size_limits: LIMITS, ..EngineConfig::default() });
    engine.load_html(view, &format!("{START}{body}")).unwrap();
    assert_eq!(engine.execute_script(view, "log.join(', ')").unwrap(), "String(\"ran a, ran last\")");
    assert_eq!(console_errors(&engine, view, 0), [over("inline#3")]);
}

const INSERT: &str = "function insert(src, id) { var s = document.createElement('script'); s.id = id; s.async = false; \
s.onload = s.onerror = heard; s.src = src; document.body.appendChild(s); }";

#[test]
fn an_inserted_script_over_the_limit_is_skipped_and_says_so() {
    let page = format!("<body><script>{INSERT} insert('/over.js', 'a'); insert('/fits.js', 'b');</script>");
    let mut page = Page::load(&page, sizes());
    assert_eq!(page.log(3), "error a, ran fits, load b");
    assert_eq!(page.errors(), [over("/over.js")]);
}

/// A page that replaced `console.error` still has the engine's line, and none of its own code ran for it.
#[test]
fn the_console_line_does_not_go_through_the_page() {
    let mut page = Page::load("<script>console.error = function (s) { ran('console.error'); };</script><script src=/over.js></script>", sizes());
    assert_eq!(page.log(1), "");
    assert_eq!(page.errors(), [over("/over.js")]);
}

#[test]
fn a_frames_script_over_the_limit_is_skipped_and_says_so() {
    let frame = format!(
        "<!doctype html><script>var log = parent.log, ran = parent.ran, heard = parent.heard;</script><script src=/over.js id=a onerror=heard(event)></script>\
         <script>{}</script><script src=/fits.js></script><script>ran('last')</script>",
        script("inline", 4097)
    );
    let mut routes = sizes();
    routes.push(Route::html("/frame", frame));
    let mut page = Page::load("<iframe src=/frame></iframe>", routes);
    assert_eq!(page.log(3), "error a, ran fits, ran last");
    assert_eq!(page.errors(), [over("/over.js"), over("frame-inline#3")]);
}

/// Three scripts that each fit, over the limit together: the third does not run, wherever it is, and small ones do.
#[test]
fn a_pages_large_scripts_are_held_to_a_limit_together() {
    let route = |path, body| Route::ok(path, "text/javascript", body);
    let routes = || {
        vec![
            route("/1.js", script("one", 3000)),
            route("/2.js", script("two", 3000)),
            route("/3.js", script("three", 3000)),
            route("/small.js", script("small", 1024)),
            Route::html("/frame2", "<!doctype html><script>var ran = parent.ran;</script><script src=/2.js></script>"),
            Route::html("/frame3", "<!doctype html><script>var ran = parent.ran, heard = parent.heard;</script><script src=/3.js id=f onerror=heard(event)></script>"),
        ]
    };
    let together = "Script not run: /3.js has 3000 bytes, and a page's large scripts may have 8192 together, of which 6000 have run";

    let small = "<script src=/small.js></script>".repeat(4);
    let mut page = Page::load(&format!("<script src=/1.js></script><script src=/2.js></script><script src=/3.js id=c onerror=heard(event)></script>{small}"), routes());
    let all = "ran one, ran two, error c, ran small, ran small, ran small, ran small";
    assert_eq!(page.log(7), all, "in the markup");
    assert_eq!(page.errors(), [together]);
    // The next document starts at nothing.
    page.go("/next");
    assert_eq!(page.log(7), all, "the next document");

    let inserted = format!("<body><script src=/1.js></script><script src=/2.js></script><script>{INSERT} insert('/3.js', 'c'); insert('/small.js', 'd');</script>");
    let mut page = Page::load(&inserted, routes());
    assert_eq!(page.log(5), "ran one, ran two, error c, ran small, load d", "inserted");
    assert_eq!(page.errors(), [together]);

    // A frame's count for its page, until the frame is gone.
    let mut page = Page::load(&format!("<body><script>{INSERT}</script><script src=/1.js></script><iframe id=i src=/frame2></iframe>"), routes());
    assert_eq!(page.log(2), "ran one, ran two", "a frame's");
    page.engine.execute_script(page.view, "document.getElementById('i').src = '/frame3'").unwrap();
    assert_eq!(page.log(3), "ran one, ran two, ran three", "the frame's next document");
    page.engine.execute_script(page.view, "insert('/2.js', 'g')").unwrap();
    assert_eq!(page.log(4), "ran one, ran two, ran three, error g", "after the frame's");
}

#[derive(Clone, Default)]
struct Captured(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A warning in the log for each script not run, without the query of its address.
#[test]
fn the_log_names_a_script_that_was_not_run() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let routes = vec![Route::ok("/over.js", "text/javascript", script("over", 4097))];
        Page::load("<script src='/over.js?k=1'></script>", routes);
    });
    let log = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = log.lines().filter(|line| line.contains("Script not run")).collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert!(lines[0].contains("WARN") && lines[0].contains("/over.js has 4097 bytes") && !lines[0].contains("k=1"), "{log}");
}
