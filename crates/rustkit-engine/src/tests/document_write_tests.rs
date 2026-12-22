//! `document.write` from the page's parser-inserted scripts (issue #1317).
//! The values are Chrome for Testing 148.0.7778.216's on the same pages.

use crate::load_turns_tests::{html, serve, Fixture, Route};
use crate::{Engine, EngineConfig, EngineViewId};
use rustkit_viewhost::Bounds;

fn load(page: &str, routes: Vec<(&'static str, Route)>, script: &str) -> String {
    let mut all = vec![("/page", html(page))];
    all.extend(routes);
    let fixture: Fixture = serve(all);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view: EngineViewId =
        engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, fixture.url("/page"))).expect("load_url");
    let answer = engine.execute_script(view, script).expect("script runs");
    answer.strip_prefix("String(\"").and_then(|a| a.strip_suffix("\")")).unwrap_or(&answer).to_string()
}

fn script(body: &str, ms: u64) -> Route {
    ("text/javascript", body.as_bytes().to_vec(), ms)
}

/// The issue's case: written one character at a time, read at once.
#[test]
fn a_script_reads_what_it_wrote() {
    let page = "<!doctype html><body><script>for (const c of '<div id=\"written\">x&amp;y</div>') document.write(c); \
                window.immediate = document.getElementById('written') && document.getElementById('written').textContent;</script>\
                <script>window.next = document.getElementById('written').previousElementSibling.localName;</script>";
    assert_eq!(load(page, vec![], "immediate + '|' + next + '|' + document.body.lastElementChild.localName"), "x&y|script|script");
}

/// The local fallback for a library from a CDN, on many sites: the page's
/// next script finds what the written one made.
#[test]
fn a_written_external_script_runs_before_the_pages_next_script() {
    let page = "<!doctype html><body><script>window.log = []; window.lib || document.write('<script src=\"/lib.js\"><\\/script><b id=after>x</b>'); \
                log.push(String(document.getElementById('after')));</script>\
                <script>log.push(typeof lib, !!document.getElementById('after'));</script>\
                <script src=/ext.js></script>";
    let routes = vec![("/lib.js", script("window.lib = 1; log.push('lib', String(document.getElementById('after')));", 300)), ("/ext.js", script("log.push('ext');", 0))];
    assert_eq!(load(page, routes, "log.join()"), "null,lib,null,number,true,ext");
}

#[test]
fn written_scripts_nest() {
    let page = "<!doctype html><body><script>window.log = []; \
                document.write('<script>log.push(1); document.write(\"<i>in</i><script src=/a.js><\\\\/script>\"); log.push(2);<\\/script><b>out</b>'); log.push(3);</script>\
                <p>p</p><script>log.push(4);</script>";
    let routes = vec![("/a.js", script("log.push('a'); document.write('<u>u</u>');", 50))];
    assert_eq!(
        load(page, routes, "log.join() + '|' + [].map.call(document.body.children, function (e) { return e.localName; }).join()"),
        "1,2,3,a,4|script,script,i,script,u,b,p,script"
    );
}

#[test]
fn a_written_script_that_cannot_be_fetched_does_not_stop_the_page() {
    let page = "<!doctype html><body><script>window.log = []; document.write('<script src=\"http://127.0.0.1:1/gone.js\" onerror=\"log.push(1)\"><\\/script><b id=b></b>');</script>\
                <script>log.push(!!document.getElementById('b'));</script>";
    assert_eq!(load(page, vec![], "log.join()"), "1,true");
}

#[test]
fn a_deferred_script_writes_nothing() {
    let page = "<!doctype html><body><p id=main>m</p><script defer src=/d.js></script>";
    let routes = vec![("/d.js", script("document.write('<b id=w></b>');", 0))];
    assert_eq!(load(page, routes, "String(document.getElementById('w')) + !!document.getElementById('main')"), "nulltrue");
}
