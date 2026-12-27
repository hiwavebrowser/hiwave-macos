use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::Vm;

fn run_str(source: &str) -> String {
    let store = HeapStore::new(1 << 20, 0);
    let vm = Vm::new(store).unwrap();
    sg_builtins::install(&vm).unwrap();
    let main = compile_script(source, 4 << 20).unwrap();
    let prog = vm.load(&main).unwrap();
    let cx = vm.scope();
    let out = cx.run(prog).unwrap();
    String::from_utf16_lossy(&cx.to_units(out).unwrap())
}

#[test]
fn bigint64_and_biguint64_basics_wrapping_and_errors() {
    let out = run_str(
        r#"
        const i64 = new BigInt64Array(4);
        i64[0] = 0n;
        i64[1] = -1n;
        i64[2] = (1n << 63n) - 1n;
        i64[3] = 1n << 63n; // wraps to -2^63

        const u64 = new BigUint64Array(i64.buffer);
        const mixedErr = (() => {
            try { i64[0] = 1; return "ok"; } catch (e) { return e.name; }
        })();
        const ctorMixErr = (() => {
            try { new BigInt64Array(new Uint8Array(2)); return "ok"; } catch (e) { return e.name; }
        })();
        const setMixErr = (() => {
            try { i64.set(new Int32Array(1)); return "ok"; } catch (e) { return e.name; }
        })();
        const copyCross = new BigUint64Array(i64);
        [
            BigInt64Array.BYTES_PER_ELEMENT,
            BigUint64Array.BYTES_PER_ELEMENT,
            i64[0], i64[1], i64[2], i64[3],
            u64[1], u64[3],
            copyCross[1],
            mixedErr, ctorMixErr, setMixErr,
            Object.prototype.toString.call(i64),
            Object.prototype.toString.call(u64),
        ].join("|");
        "#,
    );
    assert_eq!(
        out,
        "8|8|0|-1|9223372036854775807|-9223372036854775808|18446744073709551615|9223372036854775808|18446744073709551615|TypeError|TypeError|TypeError|[object BigInt64Array]|[object BigUint64Array]"
    );
}

#[test]
fn bigint_typed_array_methods_sort_fill_with_reverse_and_atomics() {
    let out = run_str(
        r#"
        const a = BigInt64Array.of(5n, -10n, 0n, 9223372036854775807n, -9223372036854775808n);
        const sorted = a.toSorted();
        const desc = a.toSorted((x, y) => (x < y ? 1n : x > y ? -1n : 0n));
        const rev = sorted.toReversed();
        const w = sorted.with(2, 42n);
        const filled = new BigUint64Array(3).fill(-1n);
        const u = BigUint64Array.of(10n, 2n, 18446744073709551615n, 0n).sort();
        const at = new BigInt64Array(2);
        Atomics.store(at, 0, 100n);
        const oldAdd = Atomics.add(at, 0, -30n);
        const oldCmp = Atomics.compareExchange(at, 0, 70n, 999n);
        [
            sorted.join(","),
            desc.join(","),
            rev[0],
            w[2],
            filled.join(","),
            u.join(","),
            oldAdd,
            oldCmp,
            Atomics.load(at, 0),
        ].join("|");
        "#,
    );
    assert_eq!(
        out,
        "-9223372036854775808,-10,0,5,9223372036854775807|9223372036854775807,5,0,-10,-9223372036854775808|9223372036854775807|42|18446744073709551615,18446744073709551615,18446744073709551615|0,2,10,18446744073709551615|100|70|999"
    );
}

#[test]
fn dataview_get_set_bigint64_and_biguint64_endianness() {
    let out = run_str(
        r#"
        const buf = new ArrayBuffer(16);
        const dv = new DataView(buf);
        dv.setBigInt64(0, -1n, false);
        dv.setBigUint64(8, 0x0102030405060708n, true);
        const be = dv.getBigInt64(0, false);
        const le = dv.getBigUint64(8, true);
        const asBe = dv.getBigUint64(8, false);
        const bytes = Array.from(new Uint8Array(buf, 8, 8)).join(",");
        [be, le.toString(16), asBe.toString(16), bytes].join("|");
        "#,
    );
    assert_eq!(out, "-1|102030405060708|807060504030201|8,7,6,5,4,3,2,1");
}
