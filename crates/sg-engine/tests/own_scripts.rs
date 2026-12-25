//! The browser's own page scripts on the in-tree engine: which of them compile, and how far a page's setup runs when
//! the browser's functions answer what they answered the other engine.
use rustkit_bindings::DomBindings;
use rustkit_js::tape::{self, Entry};
use rustkit_js::{JsRuntime, JsValue};
use sg_bytecode::{compile, CompileError, Function, REGEXP_AS_GLOBAL};
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Halt, Key, Local, Scope, Store, Vm, Word};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::Ordering;

/// Shown also when the test passes.
macro_rules! say {
    ($($t:tt)*) => {{
        use std::io::Write;
        writeln!(std::io::stderr(), $($t)*).unwrap()
    }};
}

type Out<'s> = Result<Local<'s>, Halt>;

thread_local! {
    static ANSWERS: RefCell<VecDeque<(String, Vec<JsValue>, JsValue)>> = const { RefCell::new(VecDeque::new()) };
    static MISSING: RefCell<String> = const { RefCell::new(String::new()) };
    static OTHER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn on_script_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    rustkit_js::spawn_script_thread("own-scripts", f).expect("thread").join().expect("engine panicked")
}

fn missing(what: String) -> Halt {
    MISSING.with(|m| *m.borrow_mut() = what);
    Halt::Unsupported("see MISSING")
}

fn value_of<S: Store>(cx: &Scope<'_, S>, v: Local) -> JsValue {
    match cx.type_of(v) {
        "undefined" => JsValue::Undefined,
        "boolean" => JsValue::Boolean(cx.to_boolean(v)),
        "number" => JsValue::Number(cx.to_number(v).unwrap_or(f64::NAN)),
        "string" => JsValue::String(String::from_utf16_lossy(&cx.units(v))),
        "function" => JsValue::Function,
        _ if cx.is_array(v) => JsValue::Array,
        "object" if !cx.is_object(v) => JsValue::Null,
        _ => JsValue::Object,
    }
}

fn local_of<'s, S: Store>(cx: &'s Scope<'_, S>, v: &JsValue) -> Out<'s> {
    Ok(match v {
        JsValue::Null => cx.null(),
        JsValue::Boolean(b) => cx.boolean(*b),
        JsValue::Number(n) => cx.number(*n),
        JsValue::String(s) => cx.string(s)?,
        _ => cx.undefined(),
    })
}

fn next(name: &str, args: Vec<JsValue>) -> Result<JsValue, Halt> {
    let Some((wanted, given, value)) = ANSWERS.with(|a| a.borrow_mut().pop_front()) else {
        return Err(missing(format!("no answer left for {name}{args:?}")));
    };
    if wanted != name {
        return Err(missing(format!("{name}{args:?} called where the other engine called {wanted}{given:?}")));
    }
    let (a, b) = (format!("{args:?}"), format!("{given:?}"));
    if a != b {
        OTHER.with(|o| o.borrow_mut().push(format!("{name}: {:.120} for {:.120}", a, b)));
    }
    Ok(value)
}

fn answer<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let name = cx.native_name(args.callee()).unwrap_or_default();
    let given = args.iter().map(|a| value_of(cx, a)).collect();
    local_of(cx, &next(&name, given)?)
}

fn handle<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let name = cx.native_name(args.callee()).unwrap_or_default();
    let given: Vec<JsValue> = args.iter().map(|a| value_of(cx, a)).collect();
    let last = if args.is_empty() { cx.null() } else { args.get(args.len() - 1) };
    match next(&name, given)? {
        JsValue::Boolean(true) if cx.is_object(last) => cx.object_with(last, sg_vm::Class::Ordinary, 0),
        JsValue::Boolean(true) => cx.object_with(cx.null(), sg_vm::Class::Ordinary, 0),
        _ => Ok(cx.null()),
    }
}

fn dda<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    cx.object()
}

fn nothing<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Ok(cx.undefined())
}

fn first<'s, S: Store>(_: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(args.get(0))
}

fn a_regexp<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    cx.get_named(cx.at(intrinsic::GLOBAL), "__regexp")
}

fn stops<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Err(missing(cx.native_name(args.callee()).unwrap_or_default()))
}

/// Gives each built-in that is not there yet a getter that says which it is.
fn name_what_is_missing<S: Store>(vm: &Vm<S>) -> Result<Vec<String>, Halt> {
    let cx = vm.scope();
    let mut all = Vec::new();
    let absent = |cx: &Scope<'_, S>, object: Local, name: &str| -> Result<bool, Halt> {
        let c = cx.child();
        let key = c.key(name)?;
        Ok(matches!(c.own(object, key)?, Some((attrs, getter, _)) if attrs.accessor() && c.same(getter, c.at(intrinsic::NOT_BUILT))))
    };
    for name in GLOBALS {
        let c = cx.child();
        let global = c.at(intrinsic::GLOBAL);
        if absent(&c, global, name)? {
            all.push((*name).to_owned());
            c.define_accessor(global, c.key(name)?, c.function(name, 0, stops::<S>)?, c.function(name, 1, nothing::<S>)?, Attrs::CONFIGURABLE)?;
            continue;
        }
        if ["Infinity", "NaN", "undefined", "globalThis"].contains(name) {
            continue;
        }
        let built = c.get_named(global, name)?;
        if !c.is_object(built) {
            continue;
        }
        let proto = if c.is_callable(built) && c.has_own(built, c.key("prototype")?)? { c.get_named(built, "prototype")? } else { c.undefined() };
        for (object, under) in [(built, (*name).to_owned()), (proto, format!("{name}.prototype"))] {
            if !c.is_object(object) {
                continue;
            }
            for key in c.own_keys(object)? {
                let e = c.child();
                let text = match key {
                    Key::Symbol(_) => String::from_utf16_lossy(&e.units(e.symbol_description(e.key_value(key)?)?)),
                    _ => String::from_utf16_lossy(&e.units(e.to_string(e.key_value(key)?)?)),
                };
                if matches!(e.own(object, key)?, Some((attrs, getter, _)) if attrs.accessor() && e.same(getter, e.at(intrinsic::NOT_BUILT))) {
                    let full = format!("{under}.{text}");
                    e.define_accessor(object, key, e.function(&full, 0, stops::<S>)?, e.function(&full, 1, nothing::<S>)?, Attrs::CONFIGURABLE)?;
                    all.push(full);
                }
            }
        }
    }
    Ok(all)
}

const GLOBALS: &[&str] = &[
    "Object", "Function", "Array", "Number", "parseFloat", "parseInt", "Boolean", "String", "Symbol", "Date", "Promise", "RegExp",
    "Error", "AggregateError", "EvalError", "RangeError", "ReferenceError", "SyntaxError", "TypeError", "URIError", "JSON", "Math",
    "Intl", "ArrayBuffer", "Atomics", "Uint8Array", "Int8Array", "Uint16Array", "Int16Array", "Uint32Array", "Int32Array",
    "BigUint64Array", "BigInt64Array", "Uint8ClampedArray", "Float32Array", "Float64Array", "DataView", "Map", "BigInt", "Set",
    "Iterator", "WeakMap", "WeakSet", "Proxy", "Reflect", "FinalizationRegistry", "WeakRef", "decodeURI", "decodeURIComponent",
    "encodeURI", "encodeURIComponent", "escape", "unescape", "eval", "isFinite", "isNaN", "console", "Temporal", "SuppressedError",
    "DisposableStack", "AsyncDisposableStack", "Float16Array", "WebAssembly",
];

/// What a page's setup, and then a small page, gave the engine, and the names on the host object before any of it.
fn recorded() -> (String, Vec<Entry>) {
    let mut runtime = JsRuntime::new().unwrap();
    let host = match runtime.evaluate_with_host("return Object.getOwnPropertyNames(__rk).map(function (k) { return k + ':' + typeof __rk[k]; }).join()") {
        Ok(JsValue::String(s)) => s,
        other => panic!("{other:?}"),
    };
    tape::start();
    let page = DomBindings::new(runtime).unwrap();
    let html = "<html><body><div id=a class='x y'><p>one</p><p>two</p></div><input id=i></body></html>";
    page.set_document(Rc::new(rustkit_dom::Document::parse_html(html).unwrap())).unwrap();
    for script in PAGE {
        let got = page.evaluate(script);
        say!("PAGE other engine {:?} {script}", got.map_err(|e| e.to_string()));
    }
    (host, tape::stop())
}

/// A page's work, a line a script. The number of answers each takes is in the output.
const PAGE: &[&str] = &[
    "document.getElementById('a').id",
    "var a = document.getElementById('a'); 1",
    "a.id",
    "a.className",
    "a.getAttribute('class')",
    "a.setAttribute('title', 't')",
    "a.firstChild === a.childNodes[0]",
    "a.nodeType",
    "a.firstChild.textContent",
    "a.firstChild.textContent = 'three'",
    "a.classList.add('z')",
    "a.style.color = 'red'",
    "var d = document.createElement('div'); 1",
    "a.appendChild(d) === d",
    "a.removeChild(d) === d",
    "a.innerHTML = '<b>x</b>'",
    "a.querySelector('b').tagName",
    "var n = 0; a.addEventListener('click', function () { n++; }); 1",
    "a.dispatchEvent(new Event('click')); n",
    "a.offsetWidth",
];

fn why(e: CompileError) -> String {
    match e {
        CompileError::Unsupported(what) => what.to_owned(),
        other => format!("{other:?}"),
    }
}

fn not_built(f: &Function, all: &mut BTreeMap<&'static str, u32>, functions: &mut u32) {
    *functions += 1;
    if let Some(what) = f.not_built {
        *all.entry(what).or_default() += 1;
    }
    f.functions.iter().for_each(|g| not_built(g, all, functions));
}

fn host_function(text: &str) -> String {
    format!("this.__own = (function (__rk, __a, __realm) {{\n{text}\n}})")
}

fn each_file_compiles_by_itself() {
    on_script_thread(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustkit-bindings/src");
        let mut files: Vec<(String, String)> = Vec::new();
        let read = |dir: &str| {
            let mut found: Vec<_> = std::fs::read_dir(root.join(dir)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "js")).collect();
            found.sort();
            found
        };
        for path in read(".").into_iter().chain(read("dom")) {
            files.push((path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&path).unwrap()));
        }
        files.push(("dom/js/01-09".into(), read("dom/js").iter().map(|p| std::fs::read_to_string(p).unwrap()).collect()));
        for stand_in in [false, true] {
            REGEXP_AS_GLOBAL.store(stand_in, Ordering::Relaxed);
            let (mut whole, mut stubs) = (0, 0);
            for (name, text) in &files {
                match compile(&host_function(text), rustkit_js::SCRIPT_THREAD_STACK_SIZE / 2) {
                    Err(e) => say!("FILE regexp={stand_in} {name} {} bytes: stops: {}", text.len(), why(e)),
                    Ok(main) => {
                        let (mut all, mut functions) = (BTreeMap::new(), 0);
                        not_built(&main, &mut all, &mut functions);
                        whole += u32::from(all.is_empty());
                        stubs += all.values().sum::<u32>();
                        say!("FILE regexp={stand_in} {name} {} bytes, {functions} functions: {all:?}", text.len());
                    }
                }
            }
            say!("FILES regexp={stand_in}: {} units, {whole} whole, {stubs} functions not built", files.len());
        }
    });
}

struct Utc;

impl sg_vm::Host for Utc {
    fn now(&self) -> f64 {
        1.7e12
    }

    fn zone(&self, _: i64, _: sg_vm::Side) -> Option<sg_vm::Zone> {
        Some(sg_vm::Zone { offset: 0, name: "Coordinated Universal Time".into(), from: i64::MIN, until: i64::MAX })
    }
}

struct Reached {
    ran: u32,
    threw: u32,
    stopped: u32,
}

fn play<S: Store>(vm: &Vm<S>, host_names: &str, tape: &[Entry], label: &str, stand_ins: bool) -> Result<Reached, Halt> {
    sg_builtins::install(vm)?;
    let absent = name_what_is_missing(vm)?;
    say!("PLAY {label} absent: {}", absent.join(" "));
    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        let host = cx.object_with(cx.null(), sg_vm::Class::Ordinary, 0)?;
        for entry in host_names.split(',') {
            let e = cx.child();
            let (name, kind) = entry.split_once(':').unwrap();
            let value = match kind {
                "function" => e.function(&format!("the host's {name}"), 0, stops::<S>)?,
                "object" => e.object_with(e.null(), sg_vm::Class::Ordinary, 0)?,
                _ => e.undefined(),
            };
            e.define(host, e.key(name)?, value, Attrs::DATA)?;
        }
        cx.define(global, cx.key("__host")?, host, Attrs::HIDDEN)?;
        let console = cx.object()?;
        for name in ["log", "info", "warn", "error", "debug"] {
            let e = cx.child();
            e.define(console, e.key(name)?, e.function(name, 0, nothing::<S>)?, Attrs::HIDDEN)?;
        }
        cx.define(global, cx.key("console")?, console, Attrs::HIDDEN)?;
        if stand_ins {
            let regexp = cx.object()?;
            // Reading a method is fine, as our scripts do while they are set up; calling it stops.
            for name in ["test", "exec", "toString"] {
                let e = cx.child();
                e.define(regexp, e.key(name)?, e.function(&format!("RegExp.prototype.{name}"), 0, stops::<S>)?, Attrs::HIDDEN)?;
            }
            for name in ["source", "flags", "global"] {
                let e = cx.child();
                e.define_accessor(regexp, e.key(name)?, e.function(&format!("RegExp.prototype.{name}"), 0, stops::<S>)?, e.function(name, 1, nothing::<S>)?, Attrs::CONFIGURABLE)?;
            }
            for (i, name) in Key::WELL_KNOWN.iter().enumerate() {
                if ["match", "matchAll", "replace", "search", "split"].contains(name) {
                    let e = cx.child();
                    e.define(regexp, Key::Symbol(i as u32), e.function(&format!("RegExp.prototype[{name}]"), 0, stops::<S>)?, Attrs::HIDDEN)?;
                }
            }
            let constructor = cx.constructor("RegExp", 2, a_regexp::<S>)?;
            cx.define(constructor, cx.key("prototype")?, regexp, Attrs::NONE)?;
            cx.define(regexp, cx.key("constructor")?, constructor, Attrs::HIDDEN)?;
            cx.define(global, cx.key("RegExp")?, constructor, Attrs::HIDDEN)?;
            cx.define(global, cx.key("__regexp")?, regexp, Attrs::HIDDEN)?;
            // The rest is there and stops the program once it is called.
            for name in ["Intl", "eval"] {
                let e = cx.child();
                e.define(global, e.key(name)?, e.constructor(name, 0, stops::<S>)?, Attrs::HIDDEN)?;
            }
            let array = cx.get_named(global, "Array")?;
            cx.define(array, cx.key("fromAsync")?, cx.function("Array.fromAsync", 1, stops::<S>)?, Attrs::HIDDEN)?;
            // `new Proxy(target, handler)` is the target: enough to see what comes after it.
            cx.define(global, cx.key("Proxy")?, cx.constructor("Proxy", 2, first::<S>)?, Attrs::HIDDEN)?;
        }
    }
    let mut reached = Reached { ran: 0, threw: 0, stopped: 0 };
    let mut number = 0;
    for (at, entry) in tape.iter().enumerate() {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        let host = cx.get_named(global, "__host")?;
        match entry {
            Entry::Answer { .. } => {}
            Entry::Function { name, length, kind } => {
                let f = match *kind {
                    "handle" => cx.function(name, *length as u32, handle::<S>)?,
                    "dda" => cx.function(name, 0, dda::<S>)?,
                    "plain" | "stack" => cx.function(name, *length as u32, answer::<S>)?,
                    _ => cx.function(name, *length as u32, stops::<S>)?,
                };
                cx.define(global, cx.key(name)?, f, Attrs::HIDDEN)?;
            }
            Entry::Slots { shared, names } => {
                let on = if *shared { cx.get_named(host, "shared")? } else { host };
                for name in names {
                    let e = cx.child();
                    if !e.has_own(on, e.key(name)?)? {
                        e.define(on, e.key(name)?, e.undefined(), Attrs::DATA)?;
                    }
                }
            }
            Entry::Symbols(names) => {
                for name in names {
                    let e = cx.child();
                    e.define(host, e.key(name)?, e.symbol(e.string(name)?)?, Attrs::DATA)?;
                }
            }
            Entry::Global(name, value) => cx.define(global, cx.key(name)?, local_of(&cx, value)?, Attrs::DATA)?,
            Entry::Script { text, host: with_host, args, kept } => {
                number += 1;
                let answers: VecDeque<_> = tape[at + 1..]
                    .iter()
                    .take_while(|e| !matches!(e, Entry::Script { .. }))
                    .filter_map(|e| match e {
                        Entry::Answer { name, args, value } => Some((name.clone(), args.clone(), value.clone())),
                        _ => None,
                    })
                    .collect();
                let asked = answers.len();
                ANSWERS.with(|a| *a.borrow_mut() = answers);
                OTHER.with(|o| o.borrow_mut().clear());
                let shown = text.trim_start().lines().find(|l| !l.trim_start().starts_with("//") && !l.trim().is_empty()).unwrap_or("").trim();
                let shown: String = shown.chars().take(70).collect();
                let source = if *with_host { host_function(text) } else { text.clone() };
                drop(cx);
                let end = (|| {
                    let main = compile(&source, rustkit_js::SCRIPT_THREAD_STACK_SIZE / 2).map_err(|e| format!("STOP compile: {}", why(e)))?;
                    let program = vm.load(&main).map_err(|e| format!("STOP bad bytecode {e:?}"))?;
                    let say = |halt: Halt| match halt {
                        Halt::Unsupported("see MISSING") => format!("STOP {}", MISSING.with(|m| m.borrow().clone())),
                        Halt::Unsupported(what) => format!("STOP {what}"),
                        Halt::Interrupted => "STOP interrupted".to_owned(),
                        Halt::Throw => {
                            let cx = vm.scope();
                            let Ok(e) = cx.caught() else { return "THROW".into() };
                            let text = cx.to_units(e).map(|u| String::from_utf16_lossy(&u));
                            format!("THROW {}", text.unwrap_or_else(|h| format!("{h:?}")))
                        }
                    };
                    let given = vm.run(program).map(|v| format!("{:?}", v.kind())).map_err(say)?;
                    if *with_host {
                        let cx = vm.scope();
                        let go = || {
                            let global = cx.at(intrinsic::GLOBAL);
                            let f = cx.get_named(global, "__own")?;
                            let list = cx.array()?;
                            for (i, a) in args.iter().enumerate() {
                                cx.define(list, Key::Index(i as u32), cx.string(a)?, Attrs::DATA)?;
                            }
                            cx.call(f, cx.undefined(), &[cx.get_named(global, "__host")?, list, cx.int(0)]).map(|_| ())
                        };
                        let result = go();
                        drop(cx);
                        result.map_err(say)?;
                    }
                    vm.run_jobs().map_err(say)?;
                    Ok::<String, String>(given)
                })();
                let left = ANSWERS.with(|a| a.borrow().len());
                let how = if *kept { "kept " } else if *with_host { "host " } else { "" };
                match &end {
                    Ok(_) => reached.ran += 1,
                    Err(e) if e.starts_with("THROW") => reached.threw += 1,
                    Err(_) => reached.stopped += 1,
                }
                say!("PLAY {label} {number} {how}{} bytes, {asked} answers, {left} unused: {} | {shown}", text.len(), end.map_or_else(|e| e, |given| format!("ran, {given}")));
                OTHER.with(|o| o.borrow().iter().take(3).for_each(|o| say!("PLAY {label} {number}   asked other: {o}")));
            }
        }
    }
    Ok(reached)
}

fn a_pages_setup_runs_with_recorded_answers() {
    on_script_thread(|| {
        let (host, tape) = recorded();
        let count = |f: &dyn Fn(&Entry) -> bool| tape.iter().filter(|e| f(e)).count();
        say!(
            "TAPE {} scripts, {} functions, {} answers; host object: {host}",
            count(&|e| matches!(e, Entry::Script { .. })),
            count(&|e| matches!(e, Entry::Function { .. })),
            count(&|e| matches!(e, Entry::Answer { .. })),
        );
        for (label, stand_ins) in [("as-it-is", false), ("stand-ins", true)] {
            REGEXP_AS_GLOBAL.store(stand_ins, Ordering::Relaxed);
            let mut vm = Vm::new(HeapStore::new(1 << 17, 0)).unwrap();
            vm.set_host(Box::new(Utc));
            vm.set_native_stack(rustkit_js::SCRIPT_THREAD_STACK_SIZE / 8 * 3);
            let r = play(&vm, &host, &tape, label, stand_ins).map_err(|h| format!("{h:?} {}", MISSING.with(|m| m.borrow().clone())));
            match r {
                Ok(r) => say!("PLAY {label} END: {} ran, {} threw, {} stopped", r.ran, r.threw, r.stopped),
                Err(e) => say!("PLAY {label} END: the harness itself stopped: {e}"),
            }
        }
    });
}

/// One after the other: the compiler's stand-in for regular expressions is a setting of the process.
#[test]
fn the_browsers_own_scripts() {
    each_file_compiles_by_itself();
    a_pages_setup_runs_with_recorded_answers();
}
