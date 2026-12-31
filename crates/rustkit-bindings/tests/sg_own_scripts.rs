//! Replays HiWave's full page setup scripts and a representative DOM workload on Striped Gorilla (real `sg-bytecode`,
//! `sg-vm`, `sg-store`, `sg-builtins`, and `sg-intl`, with zero engine stand-ins), using recorded host answers from a
//! live `DomBindings` setup.
use rustkit_bindings::DomBindings;
use rustkit_js::tape::{self, Entry};
use rustkit_js::{JsRuntime, JsValue};
use sg_bytecode::{compile, CompileError};
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Class, Halt, Key, Local, Scope, Store, Vm, Word};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

type Out<'s> = Result<Local<'s>, Halt>;

thread_local! {
    static ANSWERS: RefCell<VecDeque<(String, Vec<JsValue>, JsValue)>> = const { RefCell::new(VecDeque::new()) };
    static MISSING: RefCell<String> = const { RefCell::new(String::new()) };
    static OTHER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn on_script_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    rustkit_js::spawn_script_thread("sg-own-scripts", f).expect("thread").join().expect("engine panicked")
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
        _ if cx.is_object(v) && cx.class(v) == Class::Array => JsValue::Array,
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
        JsValue::Boolean(true) if cx.is_object(last) => cx.object_with(last, Class::Ordinary, 0),
        JsValue::Boolean(true) => cx.object_with(cx.null(), Class::Ordinary, 0),
        _ => Ok(cx.null()),
    }
}

fn dda<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    cx.object()
}

fn nothing<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Ok(cx.undefined())
}

fn stops<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Err(missing(cx.native_name(args.callee()).unwrap_or_default()))
}

const GLOBALS: &[&str] = &[
    "Object", "Function", "Array", "Number", "parseFloat", "parseInt", "Boolean", "String", "Symbol", "Date", "Promise",
    "RegExp", "Error", "AggregateError", "EvalError", "RangeError", "ReferenceError", "SyntaxError", "TypeError",
    "URIError", "JSON", "Math", "Intl", "ArrayBuffer", "Atomics", "Uint8Array", "Int8Array", "Uint16Array",
    "Int16Array", "Uint32Array", "Int32Array", "BigUint64Array", "BigInt64Array", "Uint8ClampedArray", "Float32Array",
    "Float64Array", "DataView", "Map", "BigInt", "Set", "Iterator", "WeakMap", "WeakSet", "Proxy", "Reflect",
    "FinalizationRegistry", "WeakRef", "decodeURI", "decodeURIComponent", "encodeURI", "encodeURIComponent", "escape",
    "unescape", "eval", "isFinite", "isNaN", "console", "Temporal", "SuppressedError", "DisposableStack",
    "AsyncDisposableStack", "Float16Array", "WebAssembly",
];

/// Replaces each `NOT_BUILT` accessor with a named sentinel so any remaining gap identifies itself cleanly.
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
            c.define_accessor(
                global,
                c.key(name)?,
                c.function(name, 0, stops::<S>)?,
                c.function(name, 1, nothing::<S>)?,
                Attrs::CONFIGURABLE,
            )?;
            continue;
        }
        if ["Infinity", "NaN", "undefined", "globalThis"].contains(name) {
            continue;
        }
        let built = c.get_named(global, name)?;
        if !c.is_object(built) {
            continue;
        }
        let proto = if c.is_callable(built) && c.has_own(built, c.key("prototype")?)? {
            c.get_named(built, "prototype")?
        } else {
            c.undefined()
        };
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
                    e.define_accessor(
                        object,
                        key,
                        e.function(&full, 0, stops::<S>)?,
                        e.function(&full, 1, nothing::<S>)?,
                        Attrs::CONFIGURABLE,
                    )?;
                    all.push(full);
                }
            }
        }
    }
    Ok(all)
}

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

fn recorded() -> (String, Vec<Entry>) {
    let mut runtime = JsRuntime::new().unwrap();
    let host = match runtime.evaluate_with_host(
        "return Object.getOwnPropertyNames(__rk).map(function (k) { return k + ':' + typeof __rk[k]; }).join()",
    ) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{other:?}"),
    };
    tape::start();
    let page = DomBindings::new(runtime).unwrap();
    let html = "<html><body><div id=a class='x y'><p>one</p><p>two</p></div><input id=i></body></html>";
    page.set_document(Rc::new(rustkit_dom::Document::parse_html(html).unwrap())).unwrap();
    for script in PAGE {
        let _ = page.evaluate(script);
    }
    (host, tape::stop())
}

fn host_function(text: &str) -> String {
    format!("this.__own = (function (__rk, __a, __realm) {{\n{text}\n}})")
}

fn why(e: CompileError) -> String {
    match e {
        CompileError::Unsupported(what) => what.to_owned(),
        other => format!("{other:?}"),
    }
}

struct Utc;

impl sg_vm::Host for Utc {
    fn now(&self) -> f64 {
        1.7e12
    }

    fn zone(&self, _: i64, _: sg_vm::Side) -> Option<sg_vm::Zone> {
        Some(sg_vm::Zone { offset: 0, name: "Coordinated Universal Time".into(), from: i64::MIN, until: i64::MAX })
    }

    fn locale(&self) -> Option<&str> {
        Some("en-US")
    }

    fn time_zone_id(&self) -> Option<&str> {
        Some("UTC")
    }
}

struct Reached {
    total: u32,
    ran: u32,
    threw: u32,
    stopped: u32,
    compile_stops: u32,
    notes: Vec<String>,
}

fn play<S: Store>(vm: &Vm<S>, host_names: &str, tape: &[Entry]) -> Result<Reached, Halt> {
    sg_builtins::install(vm)?;
    sg_intl::install(vm);
    // As the browser's runtime sets up its VM (rustkit-js, sg_backend/mod.rs).
    vm.set_allow_global_names(true);
    vm.set_allow_unworded_messages(true);
    let _absent = name_what_is_missing(vm)?;
    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        // `eval` is the runtime's, not the engine's (sg_backend/host.rs): a script may keep it, and a call stops by name.
        cx.define(global, cx.key("eval")?, cx.function("eval", 1, stops::<S>)?, Attrs::HIDDEN)?;
        sg_builtins::install_dom_exception(&cx)?;
        let host = cx.object_with(cx.null(), Class::Ordinary, 0)?;
        for entry in host_names.split(',') {
            let e = cx.child();
            let (name, kind) = entry.split_once(':').unwrap();
            let value = match kind {
                "function" => e.function(&format!("the host's {name}"), 0, stops::<S>)?,
                "object" => e.object_with(e.null(), Class::Ordinary, 0)?,
                _ => e.undefined(),
            };
            e.define(host, e.key(name)?, value, Attrs::DATA)?;
        }
        cx.define(global, cx.key("__host")?, host, Attrs::HIDDEN)?;
    }

    let mut reached = Reached { total: 0, ran: 0, threw: 0, stopped: 0, compile_stops: 0, notes: Vec::new() };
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
                reached.total += 1;
                let number = reached.total;
                let answers: VecDeque<_> = tape[at + 1..]
                    .iter()
                    .take_while(|e| !matches!(e, Entry::Script { .. }))
                    .filter_map(|e| match e {
                        Entry::Answer { name, args, value } => Some((name.clone(), args.clone(), value.clone())),
                        _ => None,
                    })
                    .collect();
                ANSWERS.with(|a| *a.borrow_mut() = answers);
                OTHER.with(|o| o.borrow_mut().clear());
                let shown: String = text
                    .trim_start()
                    .lines()
                    .find(|l| !l.trim_start().starts_with("//") && !l.trim().is_empty())
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(70)
                    .collect();
                let source = if *with_host { host_function(text) } else { text.clone() };
                drop(cx);
                let end = (|| {
                    let main = compile(&source, rustkit_js::SCRIPT_THREAD_STACK_SIZE / 2)
                        .map_err(|e| format!("STOP compile: {}", why(e)))?;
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
                let how = if *kept { "kept " } else if *with_host { "host " } else { "" };
                match &end {
                    Ok(_) => reached.ran += 1,
                    Err(e) if e.starts_with("THROW") => {
                        reached.threw += 1;
                        reached.notes.push(format!("#{number} {how}({}B): {e} | {shown}", text.len()));
                    }
                    Err(e) => {
                        if e.starts_with("STOP compile:") {
                            reached.compile_stops += 1;
                        }
                        reached.stopped += 1;
                        reached.notes.push(format!("#{number} {how}({}B): {e} | {shown}", text.len()));
                    }
                }
            }
        }
    }
    Ok(reached)
}

#[test]
fn browser_setup_and_page_replay_on_real_sg() {
    on_script_thread(|| {
        let (host, tape) = recorded();
        let answers = tape.iter().filter(|e| matches!(e, Entry::Answer { .. })).count();
        let mut vm = Vm::new(HeapStore::new(1 << 17, 0)).unwrap();
        vm.set_host(Box::new(Utc));
        vm.set_native_stack(rustkit_js::SCRIPT_THREAD_STACK_SIZE / 8 * 3);
        let reached = play(&vm, &host, &tape).unwrap_or_else(|h| {
            panic!("replay harness halted: {h:?} {}", MISSING.with(|m| m.borrow().clone()))
        });
        eprintln!(
            "SG_OWN_SCRIPTS total={} answers={answers} ran={} threw={} stopped={} compile_stops={}",
            reached.total, reached.ran, reached.threw, reached.stopped, reached.compile_stops
        );
        for note in &reached.notes {
            eprintln!("SG_OWN_SCRIPTS   {note}");
        }
        assert_eq!(reached.compile_stops, 0, "every browser setup & page script must compile cleanly on SG");
        assert_eq!(
            reached.ran,
            reached.total,
            "every script the browser's runtime ran must run on real SG too:\n{}",
            reached.notes.join("\n")
        );
        assert!(reached.total >= 79, "the tape lost scripts: {}", reached.total);
        assert!(answers >= 40, "the tape holds {answers} host answers: the runtime no longer records them");
    });
}
