use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::Vm;

fn run_async(source: &str) -> String {
    let store = HeapStore::new(1 << 20, 0);
    let vm = Vm::new(store).unwrap();
    sg_builtins::install(&vm).unwrap();
    let wrapped = format!("var __out = ''; (async () => {{ __out = String(await (async () => {{\n{source}\n}})()); }})();");
    let main = compile_script(&wrapped, 4 << 20).unwrap();
    let prog = vm.load(&main).unwrap();
    {
        let cx = vm.scope();
        cx.run(prog).unwrap();
    }
    vm.run_jobs().unwrap();
    let read = compile_script("__out", 4 << 20).unwrap();
    let prog = vm.load(&read).unwrap();
    let cx = vm.scope();
    let out = cx.run(prog).unwrap();
    String::from_utf16_lossy(&cx.to_units(out).unwrap())
}

#[test]
fn for_await_async_iterable_and_sync_iterable_of_promises() {
    let out = run_async(
        r#"
        const custom = {
            [Symbol.asyncIterator]() {
                let i = 0;
                return {
                    next() {
                        i++;
                        return Promise.resolve(i <= 3 ? { value: i * 10, done: false } : { value: undefined, done: true });
                    }
                };
            }
        };
        const a = [];
        for await (const x of custom) a.push(x);

        const b = [];
        for await (const y of [Promise.resolve(1), 2, Promise.resolve(3)]) b.push(y);

        // Per-iteration `let` closure capture
        const fns = [];
        for await (let z of [Promise.resolve("p"), Promise.resolve("q")]) {
            fns.push(() => z);
        }
        return [a.join(","), b.join(","), fns.map(f => f()).join(",")].join("|");
        "#,
    );
    assert_eq!(out, "10,20,30|1,2,3|p,q");
}

#[test]
fn for_await_closes_iterator_on_break_return_and_throw() {
    let out = run_async(
        r#"
        const log = [];
        function make(tag, closeThrows) {
            let i = 0;
            return {
                [Symbol.asyncIterator]() {
                    return {
                        next() {
                            i++;
                            return Promise.resolve({ value: i, done: false });
                        },
                        return() {
                            log.push("close:" + tag);
                            if (closeThrows) return Promise.reject(new Error("close-err"));
                            return Promise.resolve({ value: undefined, done: true });
                        }
                    };
                }
            };
        }
        for await (const x of make("break", false)) {
            if (x === 2) break;
        }
        async function earlyReturn() {
            for await (const x of make("ret", false)) {
                if (x === 1) return "done";
            }
        }
        const retVal = await earlyReturn();
        let caught = "";
        try {
            for await (const x of make("throw", true)) {
                throw new Error("body-err");
            }
        } catch (e) {
            caught = e.message;
        }
        // Sync iterator whose awaited item rejects must close sync iterator.
        let syncClosed = false;
        const syncIter = {
            [Symbol.iterator]() {
                return {
                    next() { return { value: Promise.reject(new Error("item-rej")), done: false }; },
                    return() { syncClosed = true; return { value: undefined, done: true }; }
                };
            }
        };
        let syncCaught = "";
        try {
            for await (const x of syncIter) {}
        } catch (e) {
            syncCaught = e.message;
        }
        return [log.join(","), retVal, caught, syncClosed, syncCaught].join("|");
        "#,
    );
    assert_eq!(out, "close:break,close:ret,close:throw|done|body-err|true|item-rej");
}

#[test]
fn for_await_errors_on_non_object_result_and_rejected_next() {
    let out = run_async(
        r#"
        let badRes = "";
        try {
            for await (const x of { [Symbol.asyncIterator]() { return { next() { return Promise.resolve(42); } }; } }) {}
        } catch (e) { badRes = e.name; }

        let nextClosed = false;
        let nextErr = "";
        try {
            for await (const x of {
                [Symbol.asyncIterator]() {
                    return {
                        next() { return Promise.reject(new RangeError("next-fail")); },
                        return() { nextClosed = true; return Promise.resolve({ done: true }); }
                    };
                }
            }) {}
        } catch (e) { nextErr = e.name + ":" + e.message; }

        return [badRes, nextClosed, nextErr].join("|");
        "#,
    );
    assert_eq!(out, "TypeError|false|RangeError:next-fail");
}
