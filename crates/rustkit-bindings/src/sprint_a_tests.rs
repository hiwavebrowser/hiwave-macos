//! Sprint A regression tests: HTML §8.6 4ms nested-timer clamp, IndexedDB 3.0 surface,
//! navigator.serviceWorker/storage/webkitTemporaryStorage, DOMTokenList iterators,
//! HTMLDialogElement.showModal/show/close, and MessagePort transferable support.

use super::*;

fn bound() -> DomBindings {
    let doc = Rc::new(
        Document::parse_html("<!doctype html><div id=a class='one two'></div><dialog id=d></dialog>")
            .unwrap(),
    );
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(doc).unwrap();
    b
}

fn ev(b: &DomBindings, code: &str) -> String {
    match b.evaluate(code).unwrap() {
        rustkit_js::JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn nested_zero_delay_timers_clamp_to_4ms_after_depth_5() {
    let b = bound();
    b.evaluate("var n = 0; function tick() { n++; setTimeout(tick, 0); } setTimeout(tick, 0);")
        .unwrap();
    // Over 100ms of virtual time: 5 initial 0ms ticks + floor(100/4) = ~30 ticks max (not thousands).
    b.run_timers(100, 5000).unwrap();
    let count: u32 = ev(&b, "String(n)").parse().unwrap();
    assert!(
        (25..=32).contains(&count),
        "expected ~30 clamped ticks in 100ms, got {count}"
    );
}

#[test]
fn indexeddb_open_upgrade_put_get_index_and_delete_work() {
    let b = bound();
    b.evaluate(
        "var log = []; \
         var req = indexedDB.open('appdb', 1); \
         req.onupgradeneeded = function (e) { \
             var db = e.target.result; \
             var s = db.createObjectStore('items', { keyPath: 'id', autoIncrement: true }); \
             s.createIndex('byName', 'name', { unique: false }); \
         }; \
         req.onsuccess = function (e) { \
             var db = e.target.result; \
             var tx = db.transaction('items', 'readwrite'); \
             var s = tx.objectStore('items'); \
             s.put({ name: 'alpha' }); \
             s.put({ name: 'beta' }); \
             tx.oncomplete = function () { \
                 var rtx = db.transaction('items', 'readonly'); \
                 rtx.objectStore('items').index('byName').get('beta').onsuccess = function (ev) { \
                     log.push('got:' + ev.target.result.name + ':' + ev.target.result.id); \
                 }; \
                 rtx.objectStore('items').count().onsuccess = function (ev) { \
                     log.push('count:' + ev.target.result); \
                 }; \
             }; \
         };",
    )
    .unwrap();
    b.run_timers(50, 200).unwrap();
    assert_eq!(ev(&b, "log.join(',')"), "got:beta:2,count:2");
}

#[test]
fn navigator_service_worker_and_storage_surfaces_exist() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "[navigator.serviceWorker.controller, typeof navigator.serviceWorker.register, \
              typeof navigator.storage.estimate, typeof navigator.webkitTemporaryStorage.queryUsageAndQuota].join(',')"
        ),
        ",function,function,function"
    );
    b.evaluate(
        "var qres = ''; \
         navigator.webkitTemporaryStorage.queryUsageAndQuota(function (u, q) { qres = u + '/' + q; });",
    )
    .unwrap();
    assert_eq!(ev(&b, "qres"), "0/1073741824");
}

#[test]
fn dom_token_list_iterators_and_dialog_methods_work() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var cl = document.getElementById('a').classList; \
             [Array.from(cl.values()).join('|'), Array.from(cl.keys()).join('|'), \
              Array.from(cl.entries()).map(function (e) { return e[0] + ':' + e[1]; }).join('|')].join(';')"
        ),
        "one|two;0|1;0:one|1:two"
    );
    assert_eq!(
        ev(
            &b,
            "var d = document.getElementById('d'); \
             d.showModal(); var o1 = d.open; d.close('ok'); \
             [o1, d.open, d.returnValue].join(',')"
        ),
        "true,false,ok"
    );
}
