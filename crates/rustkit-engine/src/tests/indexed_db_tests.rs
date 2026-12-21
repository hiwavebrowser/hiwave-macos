//! IndexedDB, slice 1 (docs/design/SITE_STORAGE.md). Red until the API exists: `indexedDB` is
//! undefined on develop. Each test runs a script that ends by setting `window.__out`, and reads it
//! after live turns.

use super::*;
use crate::script_net_tests::serve_routes;
use std::time::{Duration, Instant};

/// Promise helpers every script gets: `req(r)` settles with a request, `done(t)` with a
/// transaction's `complete` (or rejects on `abort`/`error`), `open(name, version, upgrade)`.
const PRELUDE: &str = r#"
window.__log = [];
function req(r) { return new Promise(function (ok, no) { r.onsuccess = function () { ok(r.result); }; r.onerror = function (e) { e.preventDefault(); no(r.error); }; }); }
function done(t) { return new Promise(function (ok, no) { t.oncomplete = function () { ok(); }; t.onabort = function () { no(t.error || 'abort'); }; }); }
function open(name, version, upgrade) {
  var r = indexedDB.open(name, version);
  r.onupgradeneeded = function (e) { if (upgrade) upgrade(r.result, r.transaction, e); };
  return req(r);
}
function fresh(name) { return req(indexedDB.deleteDatabase(name)); }
function finish(p) { p.then(function (v) { window.__out = String(v); }, function (e) { window.__out = 'ERROR ' + (e && e.name || e); }); }
"#;

/// Loads a page running `PRELUDE` + `script`, runs live turns until `window.__out` is set.
fn run(script: &str) -> String {
    let page = format!("<!doctype html><body><script>{PRELUDE}\n{script}</script></body>");
    let server = serve_routes(vec![("/", "text/html", page)]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap()))
        .expect("load_url");
    let started = Instant::now();
    loop {
        let out = engine.execute_script(view, "typeof window.__out === 'string' ? window.__out : '#pending'").unwrap();
        let out = out.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&out).replace("\\\"", "\"");
        if out != "#pending" {
            return out;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "no result in 10 s");
        std::thread::sleep(Duration::from_millis(10));
        rt.block_on(engine.pump_live(view, 10));
    }
}

#[test]
fn indexed_db_is_exposed() {
    assert_eq!(run("window.__out = [typeof indexedDB, typeof IDBKeyRange, typeof IDBFactory].join()"), "object,function,function");
}

#[test]
fn open_fires_upgradeneeded_then_success_and_values_round_trip_as_structured_clones() {
    let out = run(r#"
finish(fresh('rt').then(function () {
  return open('rt', 1, function (db, tx) { __log.push('upgrade ' + db.version); db.createObjectStore('s'); });
}).then(function (db) {
  __log.push('success ' + db.version);
  var t = db.transaction('s', 'readwrite');
  t.objectStore('s').put({ d: new Date(5), m: new Map([[1, 'one']]), b: new Uint8Array([7, 8]), n: -0, nested: [[1, [2]]] }, 'k');
  return done(t).then(function () { return req(db.transaction('s').objectStore('s').get('k')); });
}).then(function (v) {
  return __log.join('|') + '|' + [v.d instanceof Date && v.d.getTime(), v.m.get(1), v.b instanceof Uint8Array && v.b.join('+'),
    Object.is(v.n, -0), JSON.stringify(v.nested)].join(',');
}));
"#);
    assert_eq!(out, "upgrade 1|success 1|5,one,7+8,true,[[1,[2]]]");
}

#[test]
fn keys_sort_by_type_then_value_with_utf16_strings_and_nested_arrays() {
    let out = run(r#"
finish(fresh('keys').then(function () { return open('keys', 1, function (db) { db.createObjectStore('s'); }); }).then(function (db) {
  var t = db.transaction('s', 'readwrite'), s = t.objectStore('s');
  [[2], [1, [3]], [1, [2]], 'b', '\uFFFF', '\uD800', '\uD83D\uDE00', new Date(1), 3, -Infinity, 0, new Uint8Array([1]).buffer].forEach(function (k, i) { s.put(i, k); });
  s.put('zero', -0);
  return done(t).then(function () { return req(db.transaction('s').objectStore('s').getAllKeys()); }).then(function (keys) {
    return keys.map(function (k) {
      if (k instanceof Date) return 'D' + k.getTime();
      if (k instanceof ArrayBuffer) return 'B' + new Uint8Array(k).join('');
      if (typeof k === 'string') return 'S' + Array.from({ length: k.length }, function (_, i) { return k.charCodeAt(i).toString(16); }).join('.');
      return JSON.stringify(k);
    }).join(' ');
  });
}));
"#);
    // -Infinity sorts first (JSON prints it null); -0 and 0 are one key; strings by UTF-16 code
    // unit, so the emoji's high surrogate (d83d) sorts before U+FFFF.
    assert_eq!(out, "null 0 3 D1 Sb Sd800 Sd83d.de00 Sffff B1 [1,[2]] [1,[3]] [2]");
}

#[test]
fn nan_and_other_invalid_keys_are_a_data_error() {
    let out = run(r#"
finish(fresh('bad').then(function () { return open('bad', 1, function (db) { db.createObjectStore('s'); }); }).then(function (db) {
  var s = db.transaction('s', 'readwrite').objectStore('s');
  return [NaN, [NaN], {}, null, undefined, [1, {}]].map(function (k) {
    try { s.put(1, k); return 'stored'; } catch (e) { return e.name; }
  }).join(',') + ' cmp:' + indexedDB.cmp(-0, 0);
}));
"#);
    assert_eq!(out, "DataError,DataError,DataError,DataError,DataError,DataError cmp:0");
}

#[test]
fn readwrite_transactions_run_in_creation_order_and_readers_see_a_stable_snapshot() {
    let out = run(r#"
finish(fresh('order').then(function () { return open('order', 1, function (db) { db.createObjectStore('s'); }); }).then(function (db) {
  var order = [];
  var a = db.transaction('s', 'readwrite'), b = db.transaction('s', 'readwrite');
  b.objectStore('s').put('b', 'k').onsuccess = function () { order.push('b'); };
  a.objectStore('s').put('a', 'k').onsuccess = function () { order.push('a'); };
  var reader = db.transaction('s', 'readonly');
  var seen = req(reader.objectStore('s').get('k'));
  return Promise.all([done(a), done(b), seen]).then(function (r) {
    return req(db.transaction('s').objectStore('s').get('k')).then(function (last) { return order.join('') + ' last=' + last + ' reader=' + r[2]; });
  });
}));
"#);
    // The reader was created after both writers, so it waits for them and sees their result.
    assert_eq!(out, "ab last=b reader=b");
}

#[test]
fn an_aborted_versionchange_restores_the_old_version_and_schema() {
    let out = run(r#"
finish(fresh('vc').then(function () { return open('vc', 1, function (db) { db.createObjectStore('kept'); }); }).then(function (db) {
  db.close();
  var r = indexedDB.open('vc', 2);
  r.onupgradeneeded = function () { r.result.createObjectStore('added'); r.result.deleteObjectStore('kept'); r.transaction.abort(); };
  return req(r).then(function () { return 'opened'; }, function (e) { return e.name; });
}).then(function (failed) {
  return open('vc').then(function (db) { return failed + ' v' + db.version + ' ' + Array.from(db.objectStoreNames).join(','); });
}));
"#);
    assert_eq!(out, "AbortError v1 kept");
}

#[test]
fn events_fire_in_request_order_with_complete_last() {
    let out = run(r#"
finish(fresh('ev').then(function () { return open('ev', 1, function (db) { db.createObjectStore('s', { autoIncrement: true }); }); }).then(function (db) {
  var t = db.transaction('s', 'readwrite'), s = t.objectStore('s'), seen = [];
  for (var i = 0; i < 5; i++) (function (i) { s.add(i).onsuccess = function (e) { seen.push(i + ':' + e.target.result); Promise.resolve().then(function () { seen.push('m' + i); }); }; })(i);
  return done(t).then(function () { return seen.join(' ') + ' complete'; });
}));
"#);
    assert_eq!(out, "0:1 m0 1:2 m1 2:3 m2 3:4 m3 4:5 m4 complete", "each success, then its microtasks, then the next");
}

#[test]
fn cursors_and_indexes_walk_in_key_order() {
    let out = run(r#"
finish(fresh('cur').then(function () { return open('cur', 1, function (db) {
  var s = db.createObjectStore('people', { keyPath: 'id' });
  s.createIndex('by_age', 'age');
  s.createIndex('by_tag', 'tags', { multiEntry: true });
}); }).then(function (db) {
  var t = db.transaction('people', 'readwrite'), s = t.objectStore('people');
  s.put({ id: 3, age: 30, tags: ['x', 'y'] }); s.put({ id: 1, age: 50, tags: ['y'] }); s.put({ id: 2, age: 40, tags: [] });
  return done(t).then(function () {
    var walked = [];
    return new Promise(function (ok) {
      var c = db.transaction('people').objectStore('people').index('by_age').openCursor(IDBKeyRange.lowerBound(35), 'prev');
      c.onsuccess = function () { var cur = c.result; if (!cur) return ok(walked.join(',')); walked.push(cur.key + '/' + cur.primaryKey); cur.continue(); };
    }).then(function (ages) {
      return req(db.transaction('people').objectStore('people').index('by_tag').getAllKeys('y')).then(function (ids) { return ages + ' y:' + ids.join(','); });
    });
  });
}));
"#);
    assert_eq!(out, "50/1,40/2 y:1,3");
}
