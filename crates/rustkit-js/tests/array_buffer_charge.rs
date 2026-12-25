//! gc-buffer-bytes: what each way to make, resize, move and drop a buffer charges to the
//! collector (`boa_gc::external_bytes`, per thread, so these tests do not disturb each other).
//! Counted in whole MiB after a collection; compiled code is a few KiB on top.

use boa_engine::object::builtins::{JsArrayBuffer, JsSharedArrayBuffer};
use boa_engine::{Context, JsValue as BoaValue, Source, js_string};
use rustkit_js::JsRuntime;

const M: usize = 1 << 20;

/// The MiB charged above `base` once garbage is gone.
fn charged(base: usize) -> usize {
    boa_gc::force_collect();
    let over = boa_gc::external_bytes().saturating_sub(base);
    assert!(over % M < M / 4, "{over} bytes is not a whole number of MiB and a little code");
    over / M
}

fn settled() -> usize {
    boa_gc::force_collect();
    boa_gc::external_bytes()
}

#[test]
fn script_buffers_are_charged_while_they_live() {
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script("var M = 1 << 20, k = null;").unwrap();
    let base = settled();
    let cases = [
        ("k = new ArrayBuffer(M)", 1),
        ("k = new Uint8Array(M)", 1),
        ("k = new Float64Array(M / 8)", 1),
        ("k = [new ArrayBuffer(M)]; k.push(k[0].slice(0), new Uint8Array(k[0]))", 2),
        ("k = new Uint8Array(new Uint8Array(M))", 1),
        ("k = new SharedArrayBuffer(M)", 1),
        // Only the bytes in use: the reserve is not in memory yet, and a shrink frees nothing.
        ("k = new ArrayBuffer(M, { maxByteLength: 8 * M })", 1),
        ("k = new ArrayBuffer(M, { maxByteLength: 8 * M }); k.resize(3 * M)", 3),
        ("k = new ArrayBuffer(3 * M, { maxByteLength: 8 * M }); k.resize(M)", 3),
        // A transfer moves the charge with the bytes: the detached buffer keeps none.
        ("k = [new ArrayBuffer(M)]; k.push(k[0].transfer())", 1),
        ("k = [new ArrayBuffer(M)]; k.push(k[0].transfer(2 * M))", 2),
        ("k = [new ArrayBuffer(3 * M, { maxByteLength: 8 * M })]; k.push(k[0].transfer())", 3),
        ("k = [new ArrayBuffer(3 * M, { maxByteLength: 8 * M })]; k.push(k[0].transferToFixedLength(M))", 1),
        // A transfer that throws leaves the buffer and its charge.
        ("k = new ArrayBuffer(M, { maxByteLength: 2 * M }); try { k.transfer(4 * M) } catch (e) {}", 1),
    ];
    let mut wrong = Vec::new();
    for (script, want) in cases {
        rt.evaluate_script(&format!("{script}; 0")).unwrap();
        let got = charged(base);
        rt.evaluate_script("k = null").unwrap();
        let left = charged(base);
        if (got, left) != (want, 0) {
            wrong.push(format!("{script}: {got} MiB charged (want {want}), {left} left after it was dropped"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn bytes_the_host_hands_to_script_are_charged() {
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script("var k = null, text = 'x'.repeat(1 << 20), b64 = 'AAAA'.repeat(((1 << 20) + 2) / 3);").unwrap();
    rt.evaluate_with_host("0").unwrap();
    let base = settled();
    for (script, want) in [
        ("globalThis.k = __rk.takeBytes(7)", 1), // a response body: fetch, XHR, a socket's message
        ("globalThis.k = __rk.utf8Encode(text)", 1),
        ("globalThis.k = __rk.base64Decode(b64)", 1),
        ("globalThis.k = __rk.pixelsOut(1 << 20, true)", 1), // canvas pixels
    ] {
        rt.stash_bytes(7, vec![1; M]);
        rt.evaluate_with_host(script).unwrap();
        assert_eq!(charged(base), want, "{script}");
        rt.evaluate_script("k = null").unwrap();
        assert_eq!(charged(base), 0, "{script}, dropped");
        rt.drop_stashed_bytes(7);
    }
}

#[test]
fn a_buffer_the_host_detaches_gives_its_charge_back() {
    let mut context = Context::default();
    let base = settled();
    let buffer = JsArrayBuffer::new(M, &mut context).unwrap();
    assert_eq!(charged(base), 1);
    let block = buffer.detach(&BoaValue::undefined()).unwrap();
    assert_eq!(charged(base), 0, "the bytes are the host's now");
    let again = JsArrayBuffer::from_byte_block(block, &mut context).unwrap();
    assert_eq!(charged(base), 1);
    drop(again);
    assert_eq!(charged(base), 0);
}

/// Every thread charges and gives back its own objects on a shared block, and only those.
#[test]
fn a_shared_buffer_is_charged_on_each_thread_that_has_an_object_on_it() {
    let mut context = Context::default();
    let base = settled();
    let here = JsSharedArrayBuffer::new(M, &mut context).unwrap();
    assert_eq!(charged(base), 1);
    let sent = here.inner();
    let unused = here.inner();
    assert_eq!(charged(base), 1, "a handle on its way to another thread is not charged");
    std::thread::spawn(move || {
        let mut context = Context::default();
        let base = settled();
        let there = JsSharedArrayBuffer::from_buffer(sent, &mut context);
        assert_eq!(charged(base), 1);
        context.global_object().set(js_string!("s"), there, true, &mut context).unwrap();
        context.eval(Source::from_bytes("new Uint8Array(s)[0] = 1; s = null; 0")).unwrap();
        assert_eq!(charged(base), 0);
        let all = boa_gc::external_bytes();
        drop(unused);
        assert_eq!(boa_gc::external_bytes(), all);
    })
    .join()
    .unwrap();
    assert_eq!(charged(base), 1, "the other thread's drops are not this thread's");
    drop(here);
    assert_eq!(charged(base), 0);
}
