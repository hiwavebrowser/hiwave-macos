//! WORKER-ANY-TIMEOUT: a dedicated worker's global scope is a
//! `DedicatedWorkerGlobalScope`, a `WorkerGlobalScope` and an `EventTarget`.
//! testharness.js picks its test environment by exactly those checks; with
//! none of the classes defined, a harness in a worker took the shell
//! environment, which never posts its results, so every `*.any.worker.html`
//! WPT page timed out waiting for them. Expected values from Chrome for
//! Testing 148.0.7778.216 running the same worker script.

use super::*;
use crate::script_net_tests::serve_routes;

const SCOPE_JS: &str = r#"var r = [];
r.push(typeof WorkerGlobalScope, typeof DedicatedWorkerGlobalScope, typeof EventTarget);
r.push(self instanceof DedicatedWorkerGlobalScope, self instanceof WorkerGlobalScope, self instanceof EventTarget);
r.push(Object.getPrototypeOf(self) === DedicatedWorkerGlobalScope.prototype);
r.push(Object.getPrototypeOf(DedicatedWorkerGlobalScope.prototype) === WorkerGlobalScope.prototype);
r.push(Object.getPrototypeOf(WorkerGlobalScope.prototype) === EventTarget.prototype);
try { new DedicatedWorkerGlobalScope(); r.push('constructed'); } catch (e) { r.push(e.name); }
try { new WorkerGlobalScope(); r.push('constructed'); } catch (e) { r.push(e.name); }
var et = new EventTarget(), heard = 0;
et.addEventListener('x', function () { heard++; });
et.dispatchEvent(new Event('x'));
r.push(heard);
r.push(Object.prototype.toString.call(self));
// testharness.js create_test_environment(), as published.
var env = ('document' in self) ? 'window'
    : ('DedicatedWorkerGlobalScope' in self && self instanceof DedicatedWorkerGlobalScope) ? 'dedicated'
    : ('WorkerGlobalScope' in self && self instanceof WorkerGlobalScope) ? 'worker' : 'shell';
r.push(env);
postMessage(r.join(','));
"#;

#[test]
fn a_dedicated_workers_scope_has_the_worker_scope_classes() {
    let server = serve_routes(vec![
        ("/", "text/html", "<!doctype html><title>w</title>".to_string()),
        ("/scope.js", "text/javascript", SCOPE_JS.to_string()),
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
            "window.log = []; var w = new Worker('/scope.js'); \
             w.onmessage = function (e) { log.push(e.data); }; w.onerror = function () { log.push('error'); };",
        )
        .expect("start the worker");
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_millis(1500) {
        rt.block_on(engine.pump_live(view, 16));
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    let out = engine.execute_script(view, "log.join('|')").expect("log");
    assert_eq!(
        out,
        "String(\"function,function,function,true,true,true,true,true,true,TypeError,TypeError,1,[object DedicatedWorkerGlobalScope],dedicated\")"
    );
}
