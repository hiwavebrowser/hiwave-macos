//! SG `WebAssembly.Memory.buffer` live-sharing and lifetime tests (W5c Part 2).
//!
//! Mirrors `memory_sync.rs` on `sg-vm` + `sg-store` (`HeapStore::borrow_bytes` + `BorrowedGuard`),
//! runnable both natively and under Miri (`-Zmiri-tree-borrows -Zmiri-disable-isolation`).

use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::{Attrs, Store, Vm};
use std::rc::Rc;

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("wasm-memory-sg".into())
        .stack_size(16 << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("test panicked");
}

fn setup() -> (Vm<HeapStore>, Rc<rustkit_wasm::SgWasmRealm>) {
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    sg_builtins::install(&vm).expect("builtins");
    let realm = rustkit_wasm::SgWasmRealm::new();
    {
        let cx = vm.scope();
        let natives = rustkit_wasm::sg_natives(&cx, &realm).expect("natives");
        let global = cx.at(sg_vm::intrinsic::GLOBAL);
        cx.define(global, cx.key("W").expect("key"), natives, Attrs::DATA).expect("define W");
    }
    (vm, realm)
}

fn eval_str(vm: &Vm<HeapStore>, src: &str) -> String {
    let f = compile_script(src, 4 << 20).expect("compile");
    let main = vm.load(&f).expect("load");
    let v = vm.run(main).expect("run");
    vm.store.with_string(v, String::from_utf16_lossy)
}

/// (module (import "m" "mem" (memory 1)) (func (export "load") (param i32) (result i32)
///   local.get 0 i32.load8_u))
const LOAD: &str = "0,97,115,109,1,0,0,0, 1,6,1,0x60,1,0x7f,1,0x7f, 2,10,1,1,0x6d,3,0x6d,0x65,0x6d,2,0,1, \
    3,2,1,0, 7,8,1,4,0x6c,0x6f,0x61,0x64,0,0, 10,9,1,7,0,0x20,0,0x2d,0,0,0x0b";

/// (module (import "m" "mem" (memory 1)) (func (export "store") (param i32 i32)
///   local.get 0 local.get 1 i32.store8))
const STORE: &str = "0,97,115,109,1,0,0,0, 1,6,1,0x60,2,0x7f,0x7f,0, 2,10,1,1,0x6d,3,0x6d,0x65,0x6d,2,0,1, \
    3,2,1,0, 7,9,1,5,0x73,0x74,0x6f,0x72,0x65,0,0, 10,11,1,9,0,0x20,0,0x20,1,0x3a,0,0,0x0b";

/// (module (import "m" "mem" (memory 1)) (import "m" "f" (func (param i32)))
///   (func (export "run") (result i32)
///     i32.const 0  i32.const 7  i32.store8
///     i32.const 0  call 0
///     i32.const 1  i32.load8_u))
const RUN: &str = "0,97,115,109,1,0,0,0, 1,9,2,0x60,1,0x7f,0,0x60,0,1,0x7f, \
    2,16,2,1,0x6d,3,0x6d,0x65,0x6d,2,0,1,1,0x6d,1,0x66,0,0, 3,2,1,1, 7,7,1,3,0x72,0x75,0x6e,0,1, \
    10,20,1,18,0,0x41,0,0x41,7,0x3a,0,0,0x41,0,0x10,0,0x41,1,0x2d,0,0,0x0b";

/// (module (import "m" "mem" (memory 0)) (func (export "grow") (result i32) i32.const 1 memory.grow))
const GROW: &str = "0,97,115,109,1,0,0,0, 1,5,1,0x60,0,1,0x7f, 2,10,1,1,0x6d,3,0x6d,0x65,0x6d,2,0,0, \
    3,2,1,0, 7,8,1,4,0x67,0x72,0x6f,0x77,0,0, 10,8,1,6,0,0x41,1,0x40,0,0x0b";

#[test]
fn script_write_is_seen_by_wasm() {
    on_big_stack(|| {
        let (vm, realm) = setup();
        let out = eval_str(
            &vm,
            &format!(
                r#"
            const bytes = new Uint8Array([{LOAD}]).buffer;
            const memId = W.memoryNew(1, -1), buf = W.memoryBuffer(memId);
            const rows = W.instantiate(W.compile(bytes), [["m", "mem", memId]]);
            const load = rows.find(r => r[0] === "load");
            const before = W.call(load[1], [0]);
            new Uint8Array(buf)[0] = 42;
            const after = W.call(load[1], [0]);
            String(before * 1000 + after);
            "#
            ),
        );
        assert_eq!(out, "42");
        realm.release(&vm);
    });
}

#[test]
fn wasm_write_is_seen_by_script() {
    on_big_stack(|| {
        let (vm, realm) = setup();
        let out = eval_str(
            &vm,
            &format!(
                r#"
            const bytes = new Uint8Array([{STORE}]).buffer;
            const memId = W.memoryNew(1, -1), buf = W.memoryBuffer(memId);
            const rows = W.instantiate(W.compile(bytes), [["m", "mem", memId]]);
            const store = rows.find(r => r[0] === "store");
            W.call(store[1], [5, 77]);
            const seen = new Uint8Array(buf)[5];
            W.call(store[1], [5, 78]);
            String(seen * 1000 + new Uint8Array(buf)[5]);
            "#
            ),
        );
        assert_eq!(out, "77078");
        realm.release(&vm);
    });
}

#[test]
fn an_import_sees_wasms_write_and_wasm_sees_the_imports() {
    on_big_stack(|| {
        let (vm, realm) = setup();
        let out = eval_str(
            &vm,
            &format!(
                r#"
            const bytes = new Uint8Array([{RUN}]).buffer;
            const memId = W.memoryNew(1, -1), buf = W.memoryBuffer(memId);
            const view = new Uint8Array(buf);
            const f = () => {{ if (view[0] !== 7) throw new Error("import saw " + view[0]); view[1] = 9; }};
            const rows = W.instantiate(W.compile(bytes), [["m", "mem", memId], ["m", "f", f]]);
            String(W.call(rows.find(r => r[0] === "run")[1], []));
            "#
            ),
        );
        assert_eq!(out, "9");
        realm.release(&vm);
    });
}

#[test]
fn the_buffer_reads_as_detached_once_the_realm_is_gone_and_script_cannot_transfer_it() {
    on_big_stack(|| {
        let (vm, realm) = setup();
        let out = eval_str(
            &vm,
            r#"
            globalThis.buf = W.memoryBuffer(W.memoryNew(2, -1));
            let threw = "";
            try { buf.transfer(); } catch (e) { threw = e.constructor.name; }
            threw + ":" + buf.byteLength;
            "#,
        );
        assert_eq!(out, "TypeError:131072");
        realm.release(&vm);
        drop(realm);
        let after = eval_str(
            &vm,
            r#"
            const view = () => { try { new Uint8Array(buf); return 'ok'; } catch (e) { return e.constructor.name; } };
            buf.byteLength + ':' + view();
            "#,
        );
        assert_eq!(after, "0:TypeError");
    });
}

#[test]
fn a_memory_with_no_pages_cannot_be_grown_by_wasm_so_its_buffer_stays_the_memory() {
    on_big_stack(|| {
        let (vm, realm) = setup();
        let out = eval_str(
            &vm,
            &format!(
                r#"
            const bytes = new Uint8Array([{GROW}]).buffer;
            const memId = W.memoryNew(0, -1), buf = W.memoryBuffer(memId);
            const rows = W.instantiate(W.compile(bytes), [["m", "mem", memId]]);
            const grown = W.call(rows.find(r => r[0] === "grow")[1], []);
            grown + ":" + buf.byteLength + ":" + W.memoryGrow(memId, 0);
            "#
            ),
        );
        assert_eq!(out, "-1:0:0");
        realm.release(&vm);
    });
}
