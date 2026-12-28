//! End-to-end JS `ArrayBuffer` / `Uint8Array` tests for externally borrowed, non-transferable bytes on `HeapStore`.

use sg_bytecode::compile_script;
use sg_store::{BorrowedSpan, HeapStore};
use sg_vm::{Attrs, Class, Store, Vm};
use std::rc::Rc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile_script(source, 4 << 20).expect("compile")
}

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("borrowed-bytes".into())
        .stack_size(16 << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("test panicked");
}

fn eval_text(vm: &Vm<HeapStore>, source: &str) -> String {
    let f = compile_ok(source);
    let main = vm.load(&f).expect("load");
    let v = vm.run(main).expect("run");
    vm.store.with_string(v, String::from_utf16_lossy)
}

#[test]
fn js_array_buffer_shares_borrowed_memory_blocks_transfer_and_detaches_on_guard_drop() {
    on_big_stack(|| {
        let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
        sg_builtins::install(&vm).expect("install builtins");

        let mut backing = vec![0u8; 64];
        backing[0] = 11;
        backing[1] = 22;

        // SAFETY: `backing` stays pinned in place and outlives `guard`; no Rust slice coexists with JS execution.
        let (span, guard) = unsafe { BorrowedSpan::new(backing.as_mut_ptr(), backing.len()) };

        // Construct a real JS ArrayBuffer whose slot 0 is the borrowed bytes object and expose it as `globalThis.buf`.
        let ab = vm.run(vm.load(&compile_ok("new ArrayBuffer(0)")).unwrap()).unwrap();
        {
            let cx = vm.scope();
            let ab_local = cx.root_value(ab).unwrap();
            let bytes = HeapStore::borrow_bytes(&cx, span).unwrap();
            cx.set_slot(ab_local, 0, bytes);
            assert_eq!(cx.class(ab_local), Class::ArrayBuffer);
            let global = cx.at(sg_vm::intrinsic::GLOBAL);
            cx.define(global, cx.key("buf").unwrap(), ab_local, Attrs::DATA).unwrap();
        }

        // JS reads initial bytes, writes new bytes, and verifies transfer/transferToFixedLength throw TypeError.
        assert_eq!(
            eval_text(
                &vm,
                "const view = new Uint8Array(buf); \
                 globalThis.view = view; \
                 const initial = view[0] + ',' + view[1]; \
                 view[2] = 42; \
                 view[3] = 99; \
                 let t1 = '', t2 = ''; \
                 try { buf.transfer(); } catch (e) { t1 = e.constructor.name; } \
                 try { buf.transferToFixedLength(); } catch (e) { t2 = e.constructor.name; } \
                 [initial, buf.byteLength, buf.detached, t1, t2].join('|');"
            ),
            "11,22|64|false|TypeError|TypeError"
        );
        assert_eq!(&backing[2..4], &[42, 99]);

        // External write is immediately visible to the existing JS Uint8Array view.
        backing[4] = 123;
        assert_eq!(eval_text(&vm, "String(view[4])"), "123");

        // Dropping the guard and backing storage detaches the JS buffer immediately without touching `vm`.
        drop(guard);
        drop(backing);

        assert_eq!(
            eval_text(
                &vm,
                "let ctorErr = ''; \
                 try { new Uint8Array(buf); } catch (e) { ctorErr = e.constructor.name; } \
                 [buf.byteLength, buf.detached, view.length, String(view[0]), ctorErr].join('|');"
            ),
            "0|true|0|undefined|TypeError"
        );
    });
}
