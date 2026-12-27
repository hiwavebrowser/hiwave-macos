use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::Vm;

fn run_sync(source: &str) -> String {
    let store = HeapStore::new(1 << 20, 0);
    let vm = Vm::new(store).unwrap();
    sg_builtins::install(&vm).unwrap();
    let main = compile_script(source, 4 << 20).unwrap();
    let prog = vm.load(&main).unwrap();
    let cx = vm.scope();
    let out = cx.run(prog).unwrap();
    String::from_utf16_lossy(&cx.to_units(out).unwrap())
}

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
fn sync_using_lifo_early_exits_nullish_for_of_and_suppressed_error() {
    let out = run_sync(
        r#"
        const log = [];
        const res = (name, err) => ({
            [Symbol.dispose]() {
                log.push("d:" + name);
                if (err) throw new Error(err);
            }
        });
        {
            using a = res("a");
            using b = null;
            using c = undefined;
            using d = res("d");
            log.push("body");
        }
        function earlyRet() {
            using x = res("ret");
            return 42;
        }
        const rv = earlyRet();
        for (using item of [res("f1"), res("f2")]) {
            log.push("turn");
        }
        let supInfo = "";
        try {
            using e1 = res("e1", "disp1");
            using e2 = res("e2", "disp2");
            throw new Error("bodyErr");
        } catch (e) {
            supInfo = [
                e instanceof SuppressedError,
                e.error.message,
                e.suppressed instanceof SuppressedError,
                e.suppressed.error.message,
                e.suppressed.suppressed.message,
            ].join(":");
        }
        let nonObjErr = "";
        try { { using bad = 123; } } catch (e) { nonObjErr = e.name; }
        let reassignErr = "";
        try { { using ro = res("ro"); ro = null; } } catch (e) { reassignErr = e.name; }
        [log.join(","), rv, supInfo, nonObjErr, reassignErr].join("|");
        "#,
    );
    assert_eq!(
        out,
        "body,d:d,d:a,d:ret,turn,d:f1,turn,d:f2,d:e2,d:e1,d:ro|42|true:disp1:true:disp2:bodyErr|TypeError|TypeError"
    );
}

#[test]
fn await_using_lifo_sync_fallback_nullish_tick_and_suppressed_error() {
    let out = run_async(
        r#"
        const log = [];
        {
            await using a = {
                async [Symbol.asyncDispose]() {
                    await Promise.resolve();
                    log.push("async:a");
                }
            };
            using syncInAsync = {
                [Symbol.dispose]() {
                    log.push("sync:mid");
                }
            };
            await using fallback = {
                [Symbol.dispose]() {
                    log.push("fallback:b");
                }
            };
            await using empty = null;
            log.push("body");
        }
        let sup = "";
        try {
            await using x = {
                [Symbol.asyncDispose]() { return Promise.reject(new Error("asyncDisp")); }
            };
            throw new Error("asyncBody");
        } catch (e) {
            sup = [e instanceof SuppressedError, e.error.message, e.suppressed.message].join(":");
        }
        return [log.join(","), sup].join("|");
        "#,
    );
    assert_eq!(out, "body,fallback:b,sync:mid,async:a|true:asyncDisp:asyncBody");
}
