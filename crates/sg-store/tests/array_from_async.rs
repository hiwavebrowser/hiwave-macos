//! End-to-end tests for `Array.fromAsync` (ECMA-262 §23.1.2.2): async iterables, sync iterables of promises,
//! array-likes, async/sync mapFn + thisArg, custom constructors, error rejection, and iterator closing.

use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::{Store, Vm};
use std::rc::Rc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile_script(source, 4 << 20).expect("compile")
}

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("array-from-async".into())
        .stack_size(16 << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("test panicked");
}

fn run_script(vm: &Vm<HeapStore>, source: &str) -> String {
    let main = vm.load(&compile_ok(source)).expect("load");
    let _ = vm.run(main).expect("run");
    vm.run_jobs().expect("run_jobs");
    let read = vm.load(&compile_ok("globalThis.__out")).expect("load read");
    let v = vm.run(read).expect("run read");
    vm.store.with_string(v, String::from_utf16_lossy)
}

#[test]
fn array_from_async_sync_iterable_async_iterable_array_like_map_and_close() {
    on_big_stack(|| {
        let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
        sg_builtins::install(&vm).expect("install builtins");

        let out = run_script(
            &vm,
            r#"
            globalThis.__out = '';
            (async () => {
                const res = [];
                // 1. Descriptor check.
                res.push(Array.fromAsync.length + ':' + Array.fromAsync.name);

                // 2. Sync iterable containing promises + sync mapFn.
                const a1 = await Array.fromAsync([Promise.resolve(1), 2, Promise.resolve(3)], (x, i) => x * 10 + i);
                res.push(a1.join(','));

                // 3. Async iterable + async mapFn + thisArg.
                const asyncIter = {
                    [Symbol.asyncIterator]() {
                        let n = 0;
                        return {
                            next() {
                                if (n >= 3) return Promise.resolve({ done: true, value: undefined });
                                const v = ++n;
                                return Promise.resolve({ done: false, value: v });
                            }
                        };
                    }
                };
                const a2 = await Array.fromAsync(
                    asyncIter,
                    async function (v, i) { return this.prefix + (v + i); },
                    { prefix: 'p' }
                );
                res.push(a2.join(','));

                // 4. Array-like of promises.
                const a3 = await Array.fromAsync({ length: 3, 0: Promise.resolve('a'), 1: 'b', 2: Promise.resolve('c') });
                res.push(a3.join(','));

                // 5. Custom constructor `this`.
                function Box(len) { this.constructedLen = len; }
                const b = await Array.fromAsync.call(Box, { length: 2, 0: 7, 1: 8 });
                res.push((b instanceof Box) + ':' + b.constructedLen + ':' + b[0] + ',' + b[1] + ':' + b.length);

                // 6. Synchronous invalid arguments reject (never throw synchronously).
                let badSync = 'ok';
                try {
                    const p = Array.fromAsync(null);
                    try { await p; badSync = 'resolved'; } catch (e) { badSync = e.constructor.name; }
                } catch (e) {
                    badSync = 'threw-sync';
                }
                res.push(badSync);

                // 7. Rejection during mapFn closes async iterator and preserves original error.
                let closed = false;
                const closable = {
                    [Symbol.asyncIterator]() {
                        let i = 0;
                        return {
                            next() { return Promise.resolve({ done: false, value: ++i }); },
                            return() { closed = true; return Promise.resolve({ done: true }); }
                        };
                    }
                };
                let errMsg = '';
                try {
                    await Array.fromAsync(closable, (v) => { if (v === 2) throw new Error('stop'); return v; });
                } catch (e) {
                    errMsg = e.message;
                }
                res.push(closed + ':' + errMsg);

                // 8. Sync iterator yielding a rejected promise closes sync iterator.
                let syncClosed = false;
                const syncClosable = {
                    [Symbol.iterator]() {
                        let i = 0;
                        return {
                            next() { return { done: false, value: i++ === 0 ? Promise.reject(new Error('boom')) : 1 }; },
                            return() { syncClosed = true; return { done: true }; }
                        };
                    }
                };
                let syncErr = '';
                try { await Array.fromAsync(syncClosable); } catch (e) { syncErr = e.message; }
                res.push(syncClosed + ':' + syncErr);

                globalThis.__out = res.join('|');
            })();
            "#,
        );
        assert_eq!(out, "1:fromAsync|10,21,32|p1,p3,p5|a,b,c|true:2:7,8:2|TypeError|true:stop|true:boom");
    });
}
