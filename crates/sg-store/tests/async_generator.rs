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
fn async_generator_declaration_expression_methods_yield_await_and_queue() {
    let out = run_async(
        r#"
        async function* gen(x) {
            const a = await Promise.resolve(x + 1);
            const sent = yield Promise.resolve(a * 10);
            yield sent + 1;
            return Promise.resolve("done");
        }
        const g = gen(2);
        // Concurrent queued requests before awaiting first!
        const p1 = g.next();
        const p2 = g.next(5);
        const p3 = g.next();
        const p4 = g.next();
        const [r1, r2, r3, r4] = await Promise.all([p1, p2, p3, p4]);

        const obj = {
            async *m() { yield 100; }
        };
        class C {
            async *items() { yield 200; }
        }
        const expr = async function* () { yield 300; };
        const e1 = (await obj.m().next()).value;
        const e2 = (await new C().items().next()).value;
        const e3 = (await expr().next()).value;
        return [
            r1.value, r1.done,
            r2.value, r2.done,
            r3.value, r3.done,
            r4.value === undefined, r4.done,
            g[Symbol.asyncIterator]() === g,
            Object.prototype.toString.call(g),
            e1, e2, e3,
        ].join("|");
        "#,
    );
    assert_eq!(out, "30|false|6|false|done|true|true|true|true|[object AsyncGenerator]|100|200|300");
}

#[test]
fn async_generator_return_throw_finally_and_bad_receiver() {
    let out = run_async(
        r#"
        const log = [];
        async function* withFinally() {
            try {
                yield 1;
                yield 2;
            } finally {
                log.push("fin");
            }
        }
        const g1 = withFinally();
        const a1 = await g1.next();
        const a2 = await g1.return(Promise.resolve(99));
        const a3 = await g1.next();

        async function* catchThrow() {
            try {
                yield "ok";
            } catch (e) {
                return "caught:" + e.message;
            }
        }
        const g2 = catchThrow();
        await g2.next();
        const t1 = await g2.throw(new Error("boom"));

        // Incompatible receiver rejects promise rather than throwing synchronously.
        let badRecv = "";
        try {
            await g1.next.call({});
        } catch (e) {
            badRecv = e.name;
        }
        return [a1.value, a2.value, a2.done, a3.done, log.join(","), t1.value, t1.done, badRecv].join("|");
        "#,
    );
    assert_eq!(out, "1|99|true|true|fin|caught:boom|true|TypeError");
}
