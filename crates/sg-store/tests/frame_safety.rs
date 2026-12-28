//! Regression tests for VM call-frame register isolation, post-call `var` initialization,
//! and GC rooting across direct `eval` frame preparation.

use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Halt, Local, Scope, Store, Vm};

fn stub_eval<'s, S: Store>(_cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    Ok(args.get(0))
}

fn run_script<S: Store>(store: S, source: &str) -> Vec<String> {
    let mut vm = Vm::new(store).expect("empty heap has room");
    sg_builtins::install(&vm).expect("builtins fit empty heap");
    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        let eval_fn = cx.function("eval", 1, stub_eval::<S>).expect("eval fn");
        cx.define(global, cx.key("eval").expect("eval key"), eval_fn, Attrs::DATA)
            .expect("define eval");
        cx.keep(sg_vm::kept::EVAL, eval_fn);
    }
    vm.set_native_stack(1 << 20);
    let main = compile_script(source, 1 << 20).unwrap_or_else(|e| panic!("compile failed: {e:?}"));
    let program = vm.load(&main).expect("valid bytecode");
    vm.run(program).unwrap_or_else(|e| panic!("run failed: {e:?}"));
    vm.output()
}

fn far_locals_source(n: usize) -> String {
    let mut src = String::from(
        "function makeEnv(seed) {\n\
           let c0 = seed, c1 = seed + 1, c2 = seed + 2, c3 = seed + 3;\n\
           let f = () => c0 + c1 + c2 + c3;\n\
           return f();\n\
         }\n\
         class Box {\n\
           constructor(v) { let cap = v; this.get = () => cap; }\n\
         }\n\
         function big() {\n",
    );
    for i in 0..n {
        src.push_str(&format!("  var v{i} = {i};\n"));
    }
    src.push_str(
        "  v195 = { tag: 'obj' };\n\
           v196 = 'propKey';\n\
           v200 = { a: 1 };\n\
           v205 = 'otherKey';\n\
           var r1 = makeEnv(10);\n\
           var b = new Box(77);\n\
           v195.prop = r1;\n\
           var target = {};\n\
           target[v196] = b.get();\n\
           v200.next = target[v196];\n\
           target[v205] = v195.prop + v209;\n\
           print(v0, v190, v195.prop, target.propKey, v200.next, target.otherKey, v209);\n\
         }\n\
         big();\n",
    );
    src
}

#[test]
fn far_registers_survive_script_calls_and_constructs() {
    let src = far_locals_source(210);
    let expected = vec!["0 190 46 77 77 255 209".to_owned()];
    assert_eq!(run_script(HeapStore::new(1 << 14, 0), &src), expected);
    assert_eq!(run_script(HeapStore::new(1 << 14, 1), &src), expected);
}

#[test]
fn far_registers_survive_construct_as_and_callee_throws() {
    let mut src = String::from(
        "function makeEnvAndThrow() {\n\
           let a = 1, b = 2;\n\
           let f = () => a + b;\n\
           throw new Error('boom:' + f());\n\
         }\n\
         class Base { constructor(x) { let cap = x; this.read = () => cap; } }\n\
         class Derived extends Base {\n\
           constructor(x) {\n",
    );
    for i in 0..205 {
        src.push_str(&format!("    var v{i} = {i};\n"));
    }
    src.push_str(
        "    v196 = { ok: false };\n\
             v197 = 'dyn';\n\
             super(x);\n\
             try { makeEnvAndThrow(); } catch (e) { v196.err = e.message; }\n\
             v196.ok = true;\n\
             this[v197] = v196.err + ':' + v204;\n\
           }\n\
         }\n\
         var d = new Derived(12);\n\
         print(d.read(), d.dyn);\n",
    );
    let expected = vec!["12 boom:3:204".to_owned()];
    assert_eq!(run_script(HeapStore::new(1 << 14, 0), &src), expected);
    assert_eq!(run_script(HeapStore::new(1 << 14, 1), &src), expected);
}

#[test]
fn split_param_default_call_does_not_leak_env_into_body_vars() {
    let src = "\
        function makeEnv() {\n\
          let x = 1, y = 2;\n\
          let f = () => x + y;\n\
          return f();\n\
        }\n\
        function f(a = makeEnv()) {\n\
          var v0, v1, v2, v3, v4, v5, v6, v7;\n\
          var all = [v0, v1, v2, v3, v4, v5, v6, v7];\n\
          print(a, all.map(x => typeof x).join(','));\n\
        }\n\
        f();\n";
    let expected = vec!["3 undefined,undefined,undefined,undefined,undefined,undefined,undefined,undefined".to_owned()];
    assert_eq!(run_script(HeapStore::new(1 << 14, 0), src), expected);
    assert_eq!(run_script(HeapStore::new(1 << 14, 1), src), expected);
}

#[test]
fn class_field_initializer_call_does_not_leak_env_into_constructor_vars() {
    let src = "\
        function makeEnv() {\n\
          let a = 5, b = 6;\n\
          let f = () => a + b;\n\
          return f();\n\
        }\n\
        class C {\n\
          field = makeEnv();\n\
          constructor() {\n\
            var v0, v1, v2, v3, v4, v5, v6, v7;\n\
            var all = [v0, v1, v2, v3, v4, v5, v6, v7];\n\
            this.out = this.field + ':' + all.map(x => typeof x).join(',');\n\
          }\n\
        }\n\
        print(new C().out);\n";
    let expected = vec!["11:undefined,undefined,undefined,undefined,undefined,undefined,undefined,undefined".to_owned()];
    assert_eq!(run_script(HeapStore::new(1 << 14, 0), src), expected);
    assert_eq!(run_script(HeapStore::new(1 << 14, 1), src), expected);
}

#[test]
fn direct_eval_with_primitive_this_stays_rooted_under_gc_stress() {
    let src = "\
        function runEval(k) {\n\
          var captured = 'ok:' + k;\n\
          return eval('this.valueOf() + \"|\" + captured + \"|\" + typeof this');\n\
        }\n\
        function runEvalInWith(obj, k) {\n\
          with (obj) {\n\
            return eval('this.valueOf() + \"|\" + tag + \"|\" + k');\n\
          }\n\
        }\n\
        print(runEval.call('hi', 1));\n\
        print(runEval.call(42, 2));\n\
        print(runEval.call(true, 3));\n\
        print(runEvalInWith.call('prim', { tag: 'W' }, 9));\n";
    let expected = vec![
        "hi|ok:1|object".to_owned(),
        "42|ok:2|object".to_owned(),
        "true|ok:3|object".to_owned(),
        "prim|W|9".to_owned(),
    ];
    assert_eq!(run_script(HeapStore::new(1 << 14, 1), src), expected);
}

#[test]
fn high_arity_calls_and_constructs_compile_and_run_via_list_fallback() {
    let mut args = String::new();
    for i in 1..=300 {
        if i > 1 {
            args.push(',');
        }
        args.push_str(&i.to_string());
    }
    let src = format!(
        "function sum() {{ var t = 0; for (var i = 0; i < arguments.length; i++) t += arguments[i]; return arguments.length + ':' + t; }}\n\
         var obj = {{ tag: 'M', sum: function() {{ return this.tag + ':' + sum.apply(null, arguments); }} }};\n\
         class Base {{ constructor() {{ this.n = arguments.length; this.last = arguments[arguments.length - 1]; }} }}\n\
         class Sub extends Base {{ constructor() {{ super({args}); }} }}\n\
         print(sum({args}));\n\
         print(obj.sum({args}));\n\
         print(obj?.sum({args}));\n\
         var b = new Base({args});\n\
         print(b.n + ':' + b.last);\n\
         var s = new Sub();\n\
         print(s.n + ':' + s.last);\n"
    );
    let expected = vec![
        "300:45150".to_owned(),
        "M:300:45150".to_owned(),
        "M:300:45150".to_owned(),
        "300:300".to_owned(),
        "300:300".to_owned(),
    ];
    assert_eq!(run_script(HeapStore::new(1 << 14, 0), &src), expected);
}
