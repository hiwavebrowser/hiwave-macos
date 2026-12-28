//! `document.title` is the document's `<title>` element (HTML §3.1.3).
//!
//! It was a plain property of the page's `document`: reading it never saw
//! a `<title>` script changed, and setting it changed no element, so a
//! page that sets its title with none in the markup had no `<title>` at
//! all (a Next.js page does on every navigation: Speedometer's
//! NewsSite-Next was one element short of Chrome's document).
//!
//! Expected lines: docs/diagnostics/2026-11-12/document_title_cft148.txt,
//! `window.report()` of the page beside it in Chrome for Testing
//! 148.0.7778.216. One line there is Chrome's own, not the standard's:
//! set with no `<title>` and no `<head>`, the value is still read back.

use super::*;

const PAGE: &str = include_str!("../../../../docs/diagnostics/2026-11-12/document_title.html");
const CHROME: &str = include_str!("../../../../docs/diagnostics/2026-11-12/document_title_cft148.txt");

#[test]
fn document_title_reads_and_writes_the_title_element() {
    let mut engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let id = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
    engine.load_html(id, PAGE).expect("load_html");
    let out = engine.execute_script(id, "String(window.report())").expect("script");
    let got = out
        .strip_prefix("String(\"")
        .and_then(|s| s.strip_suffix("\")"))
        .map(|s| s.replace("\\n", "\n").replace("\\\"", "\"").replace("\\\\", "\\"))
        .unwrap_or(out);
    let got: Vec<&str> = got.lines().collect();
    let want: Vec<&str> = CHROME.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).collect();
    assert_eq!(got.len(), want.len(), "lines: {got:#?}");
    let wrong: Vec<String> = got.iter().zip(&want).filter(|(g, w)| g != w).map(|(g, w)| format!("got  {g}\n     want {w}")).collect();
    assert!(wrong.is_empty(), "the lines that differ from Chrome 148:\n{}", wrong.join("\n"));
}

/// A page whose markup has a `<title>` reads it, as before.
#[test]
fn a_title_in_the_markup_is_read() {
    let mut engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let id = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
    engine.load_html(id, "<html><head><title> From  markup </title></head><body></body></html>").expect("load_html");
    assert_eq!(engine.execute_script(id, "document.title").expect("script"), "String(\"From markup\")");
    assert_eq!(
        engine.execute_script(id, "document.title = 'changed'; document.querySelector('title').textContent + '|' + document.querySelectorAll('title').length").expect("script"),
        "String(\"changed|1\")"
    );
}

/// Following the title costs a page nothing unless a write touched a
/// `<title>`: the document is read for its title only after a script turn
/// whose writes insert, remove or change one. Before, every DOM-writing
/// turn of a page with no `<title>` walked the whole document.
#[test]
fn only_a_write_that_touches_a_title_reads_the_documents_title() {
    let mut engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let id = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
    let html = format!("<html><head></head><body>{}<div id=\"t\">0</div></body></html>", "<p>x</p>".repeat(5000));
    engine.load_html(id, &html).expect("load_html");
    let title = |engine: &Engine| engine.views.get(&id).and_then(|v| v.title.clone());
    assert_eq!(title(&engine), None);

    let before = title_reads();
    for i in 0..10 {
        let write = format!("document.getElementById('t').textContent = '{i}'; document.body.appendChild(document.createElement('i')); document.body.setAttribute('data-n', '{i}'); 0");
        engine.execute_script(id, &write).expect("script");
    }
    assert_eq!(title_reads() - before, 0, "a page with no title was read for one");

    // A title appears, changes, and goes: each is followed.
    let mut step = |engine: &mut Engine, script: &str| {
        engine.execute_script(id, script).expect("script");
        title(engine)
    };
    assert_eq!(step(&mut engine, "document.title = 'now'; 0"), Some("now".to_string()));
    assert_eq!(step(&mut engine, "document.querySelector('title').firstChild.data = 'its text'; 0"), Some("its text".to_string()));
    assert_eq!(step(&mut engine, "document.querySelector('title').appendChild(document.createTextNode(' grew')); 0"), Some("its text grew".to_string()));
    assert_eq!(step(&mut engine, "document.head.innerHTML = ''; 0"), None, "removed with its parent's children");
    assert_eq!(
        step(&mut engine, "window.d = document.createElement('div'); d.innerHTML = '<span><title>deep</title></span>'; document.body.appendChild(d); 0"),
        Some("deep".to_string()),
        "inserted inside a subtree"
    );
    assert_eq!(step(&mut engine, "d.remove(); 0"), None, "removed inside a subtree");
    // With none again, other writes cost nothing again.
    let before = title_reads();
    engine.execute_script(id, "document.getElementById('t').textContent = 'again'; 0").expect("script");
    assert_eq!(title_reads() - before, 0);
    assert_eq!(step(&mut engine, "document.head.innerHTML = '<meta charset=utf-8><title>parsed</title>'; 0"), Some("parsed".to_string()));
}

/// The title is told when the page is committed, not when its load ends: cnn.com's tab kept the last page's
/// title for as long as it loaded (over 30 s). And what a script makes of it while the page loads stays: the
/// end of the load does not put the markup's title back.
#[test]
fn a_loading_page_tells_its_title_at_the_commit() {
    use std::io::{Read, Write};
    let listener = crate::test_server::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let (kind, body) = if buf[..n].starts_with(b"GET /s.js") {
                ("text/javascript", "document.title = 'by script';")
            } else {
                ("text/html", "<title>markup</title><p>page</p><script src=/s.js></script>")
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let mut engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let id = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
    let events = Rc::new(std::cell::RefCell::new(engine.take_event_receiver().expect("events")));
    let titles = Rc::new(std::cell::RefCell::new(Vec::new()));
    let read = {
        let (events, titles) = (events.clone(), titles.clone());
        move || {
            while let Ok(event) = events.borrow_mut().try_recv() {
                if let EngineEvent::TitleChanged { title, .. } = event {
                    titles.borrow_mut().push(title);
                }
            }
        }
    };
    let before_scripts = Rc::new(std::cell::RefCell::new(None));
    let hook = {
        let (read, titles, before_scripts) = (read.clone(), titles.clone(), before_scripts.clone());
        move |phase: &str| {
            if phase == "script:0" {
                read();
                *before_scripts.borrow_mut() = Some(titles.borrow().clone());
            }
        }
    };
    nav_cancel::LOAD_PHASE_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let loaded = rt.block_on(engine.load_url(id, Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap()));
    nav_cancel::LOAD_PHASE_HOOK.with(|h| *h.borrow_mut() = None);
    loaded.expect("loads");
    read();
    assert_eq!(before_scripts.borrow().as_deref(), Some(&["markup".to_string()][..]), "told before the page's scripts ran");
    assert_eq!(titles.borrow().last().map(String::as_str), Some("by script"), "{:?}", titles.borrow());
}

/// A view that records every title it reports.
fn reporting(config: EngineConfig) -> (Engine, EngineViewId, impl FnMut() -> Vec<String>) {
    let mut engine = Engine::new_page(config, None, Arc::new(AtomicU64::new(0))).expect("engine");
    let id = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
    let mut events = engine.take_event_receiver().expect("events");
    let titles = move || {
        let mut titles = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let EngineEvent::TitleChanged { title, .. } = event {
                titles.push(title);
            }
        }
        titles
    };
    (engine, id, titles)
}

/// #2155 R2: from a titled page to one with no title that is loaded as inline HTML (`about:blank`), the view reports an
/// empty title, so the tab does not keep the old one. And the end of such a load reports what its scripts left.
#[test]
fn an_untitled_inline_page_reports_an_empty_title() {
    let (mut engine, id, mut titles) = reporting(EngineConfig::default());
    engine.load_html(id, "<title>first</title><p>page</p>").expect("load_html");
    assert_eq!(titles().last().map(String::as_str), Some("first"));
    engine.load_html(id, "<html><head></head><body></body></html>").expect("load_html");
    assert_eq!(titles().last().map(String::as_str), Some(""), "the old title is gone");
    engine.load_html(id, "<title>markup</title><script>document.title = 'by script';</script>").expect("load_html");
    assert_eq!(titles().last().map(String::as_str), Some("by script"));
}

/// Only the top document names the tab: a frame's own `<title>` and its script's `document.title` never do.
#[test]
fn a_frames_title_is_not_the_tabs() {
    let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let server = crate::script_net_tests::serve_routes(vec![
        ("/", "text/html", "<title>top</title><iframe src=/frame.html></iframe>".to_string()),
        (
            "/frame.html",
            "text/html",
            "<title>frame</title><script>document.title = 'frame script'; \
             setTimeout(function () { document.title = 'frame timer'; }, 10);</script>"
                .to_string(),
        ),
    ]);
    let (mut engine, id, mut titles) = reporting(config);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(id, Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap())).unwrap();
    let mut seen = titles();
    let started = std::time::Instant::now();
    // The frame has no document until its load has begun.
    let title = "String((document.querySelector('iframe').contentDocument || {}).title)";
    while !engine.execute_script(id, title).unwrap().contains("frame timer") && started.elapsed().as_secs() < 8 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.block_on(engine.pump_live(id, 20));
        seen.extend(titles());
    }
    // One more turn, for a title sent late.
    rt.block_on(engine.pump_live(id, 20));
    seen.extend(titles());
    let ran = engine.execute_script(id, title).expect("script");
    assert!(ran.contains("frame timer"), "the frame ran: {ran}");
    assert!(!seen.is_empty() && seen.iter().all(|title| title == "top"), "{seen:?}");
}
