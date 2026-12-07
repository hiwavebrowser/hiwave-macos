//! WORKER-ATOB-BTOA: what a dedicated worker's global scope has, against
//! Chrome for Testing 148.0.7778.216 running the same script: the type of
//! each name, and a use of the small ones (base64, structuredClone, URL,
//! TextEncoder/TextDecoder, crypto, performance). WPT's
//! `workers/Worker-base64.any.worker.html` failed on the missing
//! `atob`/`btoa` once its results reached the page. Not here yet (bigger
//! than this row): fetch, Request, Response, Headers, Blob,
//! AbortController, AbortSignal, MessageChannel and MessagePort.

use super::*;
use crate::script_net_tests::serve_routes;

const GLOBALS_JS: &str = r#"var names = ['atob', 'btoa', 'structuredClone', 'queueMicrotask', 'setTimeout', 'setInterval', 'clearTimeout', 'clearInterval',
  'URL', 'URLSearchParams', 'TextEncoder', 'TextDecoder', 'crypto', 'Crypto', 'performance',
  'EventTarget', 'Event', 'DOMException', 'reportError',
  'setTimeout', 'Promise', 'console', 'location', 'navigator', 'importScripts', 'close', 'postMessage', 'isSecureContext', 'origin', 'btoa'];
var r = names.map(function (n) { return n + ':' + typeof self[n]; });
function t(name, f) { try { r.push(name + '=' + f()); } catch (e) { r.push(name + '!' + e.name); } }
t('btoa', function () { return btoa('hiÿ'); });
t('atob', function () { return atob(' aGk = '); });
t('atobBad', function () { return atob('a'); });
t('btoaWide', function () { return btoa('Ā'); });
t('clone', function () { var o = { a: [1, { b: 2 }] }, c = structuredClone(o); return JSON.stringify(c).replace(/"/g, "'") + (c !== o); });
t('url', function () { return new URL('../x?y=1#z', 'http://a.test/p/q').href; });
t('enc', function () { return Array.from(new TextEncoder().encode('é')).join('.'); });
t('dec', function () { return new TextDecoder().decode(new Uint8Array([0xc3, 0xa9])); });
t('rand', function () { var a = crypto.getRandomValues(new Uint8Array(4)); return a.length + ':' + (a instanceof Uint8Array); });
t('uuid', function () { return typeof crypto.randomUUID === 'function' ? crypto.randomUUID().length : 'none'; });
t('now', function () { var n = performance.now(); return (typeof n) + ':' + (n >= 0) + ':' + typeof performance.timeOrigin; });
postMessage(r.join(' '));
"#;

#[test]
fn a_workers_global_scope_has_what_chromes_has() {
    let server = serve_routes(vec![
        ("/", "text/html", "<!doctype html><title>w</title>".to_string()),
        ("/globals.js", "text/javascript", GLOBALS_JS.to_string()),
    ]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 })
        .expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    engine
        .execute_script(
            view,
            "window.log = []; var w = new Worker('/globals.js'); \
             w.onmessage = function (e) { log.push(e.data); }; w.onerror = function (e) { log.push('error:' + e.message); };",
        )
        .expect("start the worker");
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_millis(1500) {
        rt.block_on(engine.pump_live(view, 16));
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    let out = engine.execute_script(view, "log.join('|')").expect("log");
    let got = out.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&out);
    let chrome = "atob:function btoa:function structuredClone:function queueMicrotask:function setTimeout:function setInterval:function clearTimeout:function clearInterval:function URL:function URLSearchParams:function TextEncoder:function TextDecoder:function crypto:object Crypto:function performance:object EventTarget:function Event:function DOMException:function reportError:function setTimeout:function Promise:function console:object location:object navigator:object importScripts:function close:function postMessage:function isSecureContext:boolean origin:string btoa:function btoa=aGn/ atob=hi atobBad!InvalidCharacterError btoaWide!InvalidCharacterError clone={'a':[1,{'b':2}]}true url=http://a.test/x?y=1#z enc=195.169 dec=é rand=4:true uuid=36 now=number:true:number";
    let missing: Vec<String> = chrome
        .split(' ')
        .zip(got.split(' ').chain(std::iter::repeat("")))
        .filter(|(c, g)| c != g)
        .map(|(c, g)| format!("chrome {c} here {g}"))
        .collect();
    assert!(missing.is_empty(), "{}\nwhole: {got}", missing.join("\n"));
}
