//! Canvas host contract shared by both runtime builds.
use rustkit_js::{JsRuntime, JsValue};

fn text(runtime: &mut JsRuntime, body: &str) -> String {
    match runtime.evaluate_with_host(body).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{body} evaluated to {other:?}"),
    }
}

/// `pixelsOut` makes the realm's own `Uint8ClampedArray` of exactly the
/// length asked for, from the slot when the slot holds that many bytes,
/// and empties the slot; it takes a whole number in range and nothing
/// else, whatever the page did to the global or its prototype.
#[test]
fn pixels_out_hands_the_slots_bytes_once_as_the_realms_own_array() {
    let mut runtime = JsRuntime::new().unwrap();
    let slot = runtime.pixel_slot();
    runtime
        .evaluate_script(
            "var Real = Uint8ClampedArray, ran = 0; Uint8ClampedArray = function () { ran++; }; \
             Real.prototype.constructor = function () { ran++; }; \
             Object.defineProperty(Real, Symbol.species, { get: function () { ran++; return Array; } });",
        )
        .unwrap();
    slot.put(vec![1, 2, 3, 250]);
    assert_eq!(
        text(&mut runtime, "var a = __rk.pixelsOut(4, false); return [a instanceof Real, Object.getPrototypeOf(a) === Real.prototype, a[0], a[1], a[2], a[3], a.length, ran].join();"),
        "true,true,1,2,3,250,4,0"
    );
    assert!(slot.take().is_none(), "the slot is emptied");
    // Nothing left, another length, or `fresh`: zeros, and the slot is emptied.
    assert_eq!(text(&mut runtime, "var a = __rk.pixelsOut(4, false); return [a[0], a[3], a.length].join();"), "0,0,4");
    slot.put(vec![9; 8]);
    assert_eq!(text(&mut runtime, "var a = __rk.pixelsOut(4, false); return [a[0], a.length].join();"), "0,4");
    assert!(slot.take().is_none());
    slot.put(vec![9; 4]);
    assert_eq!(text(&mut runtime, "var a = __rk.pixelsOut(4, true); return [a[0], a.length].join();"), "0,4");
    assert!(slot.take().is_none());
    assert_eq!(text(&mut runtime, "return String(__rk.pixelsOut(0, true).length);"), "0");
    for bad in ["-1", "1.5", "NaN", "Infinity", "'4'", "{ valueOf: function () { ran++; return 4; } }", "undefined", "16384 * 16384 * 4 + 1"] {
        slot.put(vec![9; 4]);
        assert_eq!(
            text(&mut runtime, &format!("try {{ __rk.pixelsOut({bad}, false); return 'made'; }} catch (e) {{ return e.name + ' ' + ran; }}")),
            "RangeError 0",
            "{bad}"
        );
        assert!(slot.take().is_none(), "{bad}: the slot is emptied");
    }
}

/// `pixelsIn` answers for a `Uint8ClampedArray` on a live buffer only,
/// reads no property of what it is given, and leaves a copy of exactly
/// the array's own bytes in the slot when asked to.
#[test]
fn pixels_in_reads_a_clamped_arrays_own_bytes_and_nothing_else() {
    let mut runtime = JsRuntime::new().unwrap();
    let slot = runtime.pixel_slot();
    runtime
        .evaluate_script(
            "var ran = 0, proto = Object.getPrototypeOf(Uint8ClampedArray.prototype); \
             ['length', 'byteLength', 'byteOffset', 'buffer'].forEach(function (k) { Object.defineProperty(proto, k, { get: function () { ran++; return 1; }, configurable: true }); }); \
             var whole = new Uint8ClampedArray([5, 6, 7, 8]), base = new ArrayBuffer(8), part = new Uint8ClampedArray(base, 2, 4); \
             new Uint8Array(base).set([0, 1, 2, 3, 4, 5, 6, 7]);",
        )
        .unwrap();
    assert_eq!(text(&mut runtime, "return [__rk.pixelsIn(whole, false), ran].join();"), "4,0");
    assert!(slot.take().is_none(), "nothing is kept unless asked");
    assert_eq!(text(&mut runtime, "return [__rk.pixelsIn(whole, true), ran].join();"), "4,0");
    assert_eq!(slot.take(), Some(vec![5, 6, 7, 8]));
    assert_eq!(text(&mut runtime, "return [__rk.pixelsIn(part, true), ran].join();"), "4,0");
    assert_eq!(slot.take(), Some(vec![2, 3, 4, 5]), "a view's own part of its buffer");
    for other in [
        "new Uint8Array(4)", "new Int8Array(4)", "new ArrayBuffer(4)", "new DataView(new ArrayBuffer(4))", "[1, 2, 3, 4]", "'abcd'", "4", "null", "undefined",
        "Object.create(whole)", "new Proxy(whole, {})", "{ length: 4, get buffer() { ran++; return whole.buffer; } }",
    ] {
        assert_eq!(text(&mut runtime, &format!("return [__rk.pixelsIn({other}, true), ran].join();")), "-2,0", "{other}");
        assert!(slot.take().is_none(), "{other}");
    }
    assert_eq!(
        text(&mut runtime, "var left = new ArrayBuffer(4), gone = new Uint8ClampedArray(left); left.transfer(); return [__rk.pixelsIn(gone, true), ran].join();"),
        "-1,0"
    );
    assert!(slot.take().is_none());
}

#[cfg(feature = "sg")]
#[test]
fn byte_handoffs_use_the_live_view_without_per_byte_roots() {
    let mut rt = JsRuntime::new().unwrap();
    assert_eq!(text(&mut rt, r#"
        var b = new ArrayBuffer(1048580);
        var a = new Uint8Array(b);
        a.set([65,66,67,68],2);
        var v = new Uint16Array(b,2,2);
        var d = new DataView(b,3,2);
        return [__rk.binaryDecode(v), __rk.base64Encode(d),
                __rk.binaryDecode(b).length, __rk.base64Encode({})].join();
    "#), "ABCD,QkM=,1048580,");
    assert_eq!(text(&mut rt, r#"
        var b = new ArrayBuffer(8), a = new Uint8Array(b), d = new DataView(b);
        b.transfer();
        return [__rk.binaryDecode(a), __rk.base64Encode(d)].join();
    "#), ",");
}
