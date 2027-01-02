//! The in-tree engine against what Chrome for Testing 148.0.7778.216 printed for the same programs, recorded in
//! `tests/chrome148/` by `tools/sg/oracle/record.py`: written programs, then generated ones.
//! Run by `cargo test -p sg-engine --test sg_chrome148`.
//!
//! One file per family of lists, each with its programs and tests; a new family adds its file and one `mod` line
//! here, in alphabetical order. Every part of the library has its file already. This file has what they share.
//!
//! **Which store a test runs on.** The browser keeps its objects in `sg_store::HeapStore`. Only that store has shapes,
//! inline caches, packed arrays, lists made from a shape, and machine code. [`SgEngine::new`] and
//! [`SgEngine::with_stress`] use `sg_vm::model::Model`, which has none of these: a test of its own on them says nothing
//! of the browser's short ways. The recorded lists run on both stores, through [`as_chrome`] and the functions beside it.
use sg_engine::{SgEngine, REGISTERS};
use sg_store::HeapStore;
use sg_vm::{model::Model, Store};

mod arguments;
mod array;
mod assign_runs;
mod async_fn;
mod atomics;
mod bigint;
mod buffer;
mod builtins;
mod classes;
mod console;
mod constants;
mod dataview;
mod date;
mod destructuring;
mod disposable;
mod early;
mod errors;
mod escapes;
mod for_in;
mod functions;
mod generated;
mod generators;
mod global;
mod index_writes;
mod intl;
mod iteration;
mod iterator;
mod json;
mod large;
mod keyed;
mod limits;
mod listing;
mod map;
mod math;
mod modules;
mod names;
mod not_built;
mod number;
mod objects;
mod programs;
mod promise;
mod proxy;
mod reflect;
mod regexp;
mod reviewed;
mod second_pass;
mod set;
mod string;
mod string_warm;
mod symbols;
mod tagged;
mod typed;
mod typed_methods;
mod typeof_strings;
mod vm_messages;
mod weak;
mod when_called;

fn on_script_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    sg_engine::spawn_script_thread("sg-chrome148", f).expect("thread").join().expect("engine panicked")
}

/// Unrecorded programs must give the same result when every allocation moves the heap.
fn same(programs: Vec<String>) {
    let bad = on_script_thread(move || {
        let mut bad = Vec::new();
        for source in programs {
            let want = SgEngine::with_stress(0).try_run(&source).expect("generated program").render();
            let got = in_simple_store(1).try_run(&source).map(|o| o.render());
            if got.as_deref() != Ok(&want) {
                bad.push(format!("--- program\n{source}\n--- ordinary\n{want}--- stress\n{got:?}\n"));
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{} differ; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
}

/// The line that starts a recorded answer: the FNV-1a hash of the program it answers.
const CASE: &str = "==== sg-case ";

fn fnv64(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// What Chrome for Testing 148.0.7778.216 printed for each program of `list`, from `tests/chrome148/<list>.txt`, which
/// `tools/sg/oracle/record.py` writes. An entry is for one source: a program that changed has to be recorded again.
fn recorded(list: &str) -> Vec<(u64, String)> {
    let path = recorded_path(list);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}; run tools/sg/oracle/record.py"));
    let mut cases: Vec<(u64, String)> = Vec::new();
    for line in text.split_inclusive('\n') {
        match line.strip_prefix(CASE) {
            Some(hash) => cases.push((u64::from_str_radix(hash.trim_end(), 16).expect("a hash"), String::new())),
            None => cases.last_mut().expect("a case line first").1.push_str(line),
        }
    }
    cases
}

fn recorded_path(file: &str) -> String {
    format!("{}/tests/chrome148/{file}.txt", env!("CARGO_MANIFEST_DIR"))
}

/// The engine's answer must be Chrome's on both stores, with the heap moving never and at every allocation, or on the
/// browser's store at some where the list is not one of [`SHORT_WAYS`]. With `SG_CORPUS_DIR`
/// set the programs are written there instead, for the recorder.
fn as_chrome(list: &str, programs: Vec<String>) {
    against_chrome(list, programs, |want, got| want == got);
}

/// Whether `got` is `want` but for the last digits of its numbers: the same words, and where two differ both are
/// finite numbers of one sign (a zero and a negative zero are not) within a few units in the last place of each
/// other. An infinity or a NaN agrees only with its own text.
fn near(want: &str, got: &str) -> bool {
    let (want, got): (Vec<&str>, Vec<&str>) = (want.split([' ', '\n']).collect(), got.split([' ', '\n']).collect());
    want.len() == got.len()
        && want.iter().zip(&got).all(|(a, b)| {
            a == b
                || matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(x), Ok(y))
                    if x.is_finite() && y.is_finite() && x.is_sign_negative() == y.is_sign_negative() && (x - y).abs() <= 4.0 * f64::EPSILON * x.abs().max(y.abs()))
        })
}

#[test]
fn near_takes_last_digits_and_nothing_else() {
    assert!(near("sin 0.5984721441039564 x", "sin 0.5984721441039565 x"));
    assert!(near("Infinity -Infinity NaN -0 0", "Infinity -Infinity NaN -0 0"));
    for (want, got) in [
        ("Infinity", "1.5"),
        ("1.5", "Infinity"),
        ("-Infinity", "-1e300"),
        ("-1e300", "-Infinity"),
        ("Infinity", "-Infinity"),
        ("0", "-0"),
        ("-0", "0"),
        ("NaN", "1"),
        ("1", "NaN"),
        ("NaN", "Infinity"),
        ("1", "1.0000001"),
        ("1", "-1"),
        ("1 2", "1"),
        ("a", "1"),
    ] {
        assert!(!near(want, got), "{want} against {got}");
    }
}

/// As [`as_chrome`], with `agree` to say whether an answer is as good as the recorded one.
fn against_chrome(list: &str, programs: Vec<String>, agree: fn(&str, &str) -> bool) {
    against_recorded(list, list, programs, agree);
}

/// As [`against_chrome`], with the answers read from `tests/chrome148/<file>.txt`.
fn against_recorded(list: &str, file: &str, programs: Vec<String>, agree: fn(&str, &str) -> bool) {
    against_recorded_at(list, file, programs.clone(), agree, &[0, 1], in_simple_store);
    let stresses = if about_a_short_way(list) { &[0, 1] } else { &[0, NOW_AND_THEN] };
    against_recorded_in_browsers_store(list, file, programs, agree, stresses);
}

/// On the store of the browser. Where there is machine code, each list runs a second time with every function compiled at
/// its first call: most programs are too short to come to that by themselves. Only a list about a short way collects then.
fn against_recorded_in_browsers_store(list: &str, file: &str, programs: Vec<String>, agree: fn(&str, &str) -> bool, stresses: &'static [u32]) {
    against_recorded_at(list, file, programs.clone(), agree, stresses, in_browsers_store);
    if MACHINE_CODE {
        let stresses = if about_a_short_way(list) { stresses } else { &[0] };
        against_recorded_at(list, file, programs, agree, stresses, |stress| in_browsers_store(stress).compiling_at_first_call());
    }
}

const MACHINE_CODE: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

#[test]
fn a_short_program_can_run_as_machine_code() {
    let made = on_script_thread(|| {
        [false, true].map(|at_first_call| {
            let engine = if at_first_call { in_browsers_store(0).compiling_at_first_call() } else { in_browsers_store(0) };
            let program = "function first(a) { return a[0]; } print(first([1]), first(new Uint8Array(1)));";
            assert_eq!(engine.try_run_modules(&[("m.js", program)]).as_deref(), Ok("1 0\n# ok\n"));
            engine.machine_code() > 0
        })
    });
    assert_eq!(made, [false, MACHINE_CODE]);
}

fn about_a_short_way(list: &str) -> bool {
    SHORT_WAYS.iter().any(|start| list.starts_with(start))
}

/// How the lists start that are about a short way of the browser's store, or about what one of them has to know: those
/// run there with a collection at every allocation too.
const SHORT_WAYS: &[&str] = &["ARRAY", "ASSIGNED", "DESCRIBED", "FOR_IN", "INDEX", "KEYED", "LISTED", "PROXIED", "REGEXP", "STRING_WARM", "TYPED"];

/// The other lists collect at each allocation of this number there: every one would take most of the suite's time.
const NOW_AND_THEN: u32 = 17;

/// The engine on the store of the browser, which moves the heap before each `stress`th allocation, and with 0 when it
/// has grown. It does so from the program's start on: the library is built the same way each time, and building it under
/// collections would take longer than most programs. `global.rs` has the list that builds it so. What the library builds
/// only when a program asks for it is built under them here too.
fn in_browsers_store(stress: u32) -> SgEngine<HeapStore> {
    let store = HeapStore::with_seed(REGISTERS, stress, 1);
    store.hold_stress();
    let engine = SgEngine::over(store);
    engine.store().begin_stress();
    engine
}

/// The same on the simple store.
fn in_simple_store(stress: u32) -> SgEngine {
    let store = Model::new(REGISTERS, stress);
    store.hold_stress();
    let engine = SgEngine::over(store);
    engine.store().begin_stress();
    engine
}

/// How often each store has collected so far.
fn collections_of_browsers(store: &HeapStore) -> u64 {
    let counted = store.counters();
    counted.collections_young + counted.collections_old
}

#[test]
fn collections_begin_with_the_program() {
    on_script_thread(|| {
        let program = [("m.js", "var a = []; for (var i = 0; i < 50; i++) a.push({ i }); print(a.length);")];
        let (simple, browsers) = (in_simple_store(1), in_browsers_store(1));
        let bare = (Model::new(REGISTERS, 1).collections(), collections_of_browsers(&HeapStore::with_seed(REGISTERS, 1, 1)));
        let built = (simple.store().collections(), collections_of_browsers(browsers.store()));
        assert_eq!(built, bare, "the library was built without any");
        assert_eq!(simple.try_run_modules(&program).as_deref(), Ok("50\n# ok\n"));
        assert_eq!(browsers.try_run_modules(&program).as_deref(), Ok("50\n# ok\n"));
        let ran = (simple.store().collections(), collections_of_browsers(browsers.store()));
        assert!(ran.0 > built.0 + 50 && ran.1 > built.1 + 50, "one at every allocation: {built:?}, then {ran:?}");
    });
}

/// As [`as_chrome`], with the heap moving never only: for a list whose programs are too long to run with a
/// collection at every allocation (long strings). Such a list says less; keep it for what cannot be said shorter.
fn as_chrome_unmoved(list: &str, programs: Vec<String>) {
    against_recorded_at(list, list, programs.clone(), |want, got| want == got, &[0], in_simple_store);
    against_recorded_in_browsers_store(list, list, programs, |want, got| want == got, &[0]);
}

/// What a list needs from its host, on either store.
trait Prepared: Clone + Send + 'static {
    fn prepare<S: Store>(&self, engine: &mut SgEngine<S>);
}

/// As [`as_chrome`], with the engines prepared by `how`.
fn as_chrome_prepared(list: &str, programs: Vec<String>, how: impl Prepared) {
    let browsers = how.clone();
    as_chrome_in(list, programs.clone(), move |stress| {
        let mut engine = in_simple_store(stress);
        how.prepare(&mut engine);
        engine
    });
    as_chrome_in(list, programs, move |stress| {
        let mut engine = in_browsers_store(stress);
        browsers.prepare(&mut engine);
        engine
    });
}

/// As [`as_chrome`], in the engines `engine` makes, told how often the heap is to move.
fn as_chrome_in<S: Store + 'static>(list: &str, programs: Vec<String>, engine: impl Fn(u32) -> SgEngine<S> + Send + 'static) {
    against_recorded_at(list, list, programs, |want, got| want == got, &[0, 1], engine);
}

/// As [`against_recorded`], at each of `stresses`: 0 never moves the heap, 1 moves it at every allocation. `engine`
/// makes an engine for one of them.
fn against_recorded_at<S: Store + 'static>(
    list: &str, file: &str, programs: Vec<String>, agree: fn(&str, &str) -> bool, stresses: &'static [u32],
    engine: impl Fn(u32) -> SgEngine<S> + Send + 'static,
) {
    if let Ok(dir) = std::env::var("SG_CORPUS_DIR") {
        let json = serde_json::to_string(&programs).expect("json");
        std::fs::write(format!("{dir}/{list}.json"), json).expect("the corpus directory");
        return;
    }
    let cases = recorded(file);
    assert_eq!(cases.len(), programs.len(), "{list}: programs were added or removed; run tools/sg/oracle/record.py {list}");
    let name = list.to_owned();
    let bad = on_script_thread(move || {
        let mut bad = Vec::new();
        for (source, (hash, want)) in programs.into_iter().zip(cases) {
            if fnv64(&source) != hash {
                bad.push(format!("--- changed since it was recorded; run tools/sg/oracle/record.py {name}\n{source}\n"));
                continue;
            }
            if !compiles_alike(&source) {
                bad.push(format!("--- compiled twice, this is not the same code\n{source}\n"));
            }
            for &stress in stresses {
                let got = engine(stress).try_run(&source).map(|o| o.render());
                if !got.as_deref().is_ok_and(|got| agree(&want, got)) {
                    bad.push(format!("--- stress {stress}\n{source}\n--- chrome\n{want}--- sg\n{got:?}\n"));
                }
            }
        }
        bad
    });
    let store = store_name::<S>();
    assert!(bad.is_empty(), "{list}: {} differ on {store}; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
}

/// Whether a program is the same code each time it is compiled. A table whose order is another one each time it is made
/// would show here when that order reaches the code.
fn compiles_alike(source: &str) -> bool {
    [sg_bytecode::compile, sg_bytecode::compile_script].into_iter().all(|compile| {
        let first = compile(source, 1 << 20);
        (0..3).all(|_| {
            let again = compile(source, 1 << 20);
            // A constant that is not a number does not equal itself, and is written like itself.
            again == first || format!("{again:?}") == format!("{first:?}")
        })
    })
}

fn store_name<S>() -> &'static str {
    std::any::type_name::<S>().rsplit("::").next().unwrap_or_default()
}

/// A program this engine does not answer as Chrome does, for a reason a list does not go into.
struct Gap {
    program: &'static str,
    /// What it answers instead, as `render` gives it, or the reason it stops for.
    engine: Result<&'static str, &'static str>,
    why: &'static str,
}

/// Each of `gaps` after `help`: the engine must answer what the gap says, and Chrome's recorded answer must be another
/// one. A gap that was closed fails here, and its program then belongs in a list that is [`as_chrome`].
fn known_gaps(list: &str, help: &str, gaps: &'static [Gap]) {
    let programs: Vec<String> = gaps.iter().map(|gap| format!("{help}{}", gap.program)).collect();
    if std::env::var("SG_CORPUS_DIR").is_ok() {
        return as_chrome(list, programs);
    }
    let cases = recorded(list);
    assert_eq!(cases.len(), programs.len(), "{list}: programs were added or removed; run tools/sg/oracle/record.py {list}");
    on_script_thread(move || {
        for ((gap, source), (hash, chrome)) in gaps.iter().zip(programs).zip(cases) {
            assert_eq!(fnv64(&source), hash, "changed since it was recorded: {source}");
            assert_ne!(gap.engine, Ok(chrome.as_str()), "no gap: {}", gap.why);
            for stress in [0, 1] {
                let simple = in_simple_store(stress).try_run(&source);
                let browsers = in_browsers_store(stress).try_run(&source);
                let compiled = in_browsers_store(stress).compiling_at_first_call().try_run(&source);
                for (store, got) in [("Model", simple), ("HeapStore", browsers), ("HeapStore, compiled at the first call", compiled)] {
                    let got = got.map(|o| o.render());
                    let got = got.as_deref().map_err(String::as_str);
                    assert_eq!(got, gap.engine, "{store}, stress {stress}, {}\n{source}\n--- chrome\n{chrome}", gap.why);
                }
            }
        }
    });
}

/// As [`as_chrome`], for a list the engine does not answer in full yet: a program may stop as unsupported, with
/// the heap moving never and at every allocation alike, and one that answers must give Chrome's answer. Gives how
/// many programs answer, for the caller to hold to a number.
fn as_chrome_or_stopped(list: &str, programs: Vec<String>) -> usize {
    if std::env::var("SG_CORPUS_DIR").is_ok() {
        as_chrome(list, programs);
        return 0;
    }
    let answered = as_chrome_or_stopped_in(list, programs.clone(), in_simple_store);
    assert_eq!(as_chrome_or_stopped_in(list, programs, in_browsers_store), answered, "{list}: the stores answer different numbers of programs");
    answered
}

fn as_chrome_or_stopped_in<S: Store + 'static>(list: &str, programs: Vec<String>, engine: fn(u32) -> SgEngine<S>) -> usize {
    let cases = recorded(list);
    assert_eq!(cases.len(), programs.len(), "{list}: programs were added or removed; run tools/sg/oracle/record.py {list}");
    let name = list.to_owned();
    let (answered, bad) = on_script_thread(move || {
        let (mut answered, mut bad) = (0, Vec::new());
        for (source, (hash, want)) in programs.into_iter().zip(cases) {
            if fnv64(&source) != hash {
                bad.push(format!("--- changed since it was recorded; run tools/sg/oracle/record.py {name}\n{source}\n"));
                continue;
            }
            let still = engine(0).try_run(&source).map(|o| o.render());
            let moving = engine(1).try_run(&source).map(|o| o.render());
            match (&still, &moving) {
                (Ok(a), Ok(b)) if *a == want && *b == want => answered += 1,
                (Err(_), Err(_)) => {}
                _ => bad.push(format!("--- {source}\n--- chrome\n{want}--- sg, still\n{still:?}\n--- sg, moving\n{moving:?}\n")),
            }
        }
        (answered, bad)
    });
    let store = store_name::<S>();
    assert!(bad.is_empty(), "{list}: {} differ on {store}; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
    answered
}

/// What a program of the library's lists starts with: `q` gives a value as text, `w` a property's attributes, `a` its
/// value and attributes, and `t` prints what a function answers or throws.
const SHOW: &str = "function q(v, d) { d = d || 0; if (typeof v === 'string') return \"'\" + v + \"'\"; if (typeof v === 'symbol') return v.toString(); \
     if (typeof v === 'function') return 'fn ' + v.name; if (v === 0 && 1 / v < 0) return '-0'; if (v === null || typeof v !== 'object') return '' + v; \
     if (d > 3) return '...'; var s, i, k, p; \
     if (Array.isArray(v)) { s = '['; for (i = 0; i < v.length; i++) s += (i ? ', ' : '') + (i in v ? q(v[i], d + 1) : '-'); return s + ']'; } \
     if (Error.isError(v)) return v.name + '(' + v.message + ')'; \
     k = Object.getOwnPropertyNames(v).concat(Object.getOwnPropertySymbols(v)); s = Object.getPrototypeOf(v) === null ? 'null{' : '{'; for (i = 0; i < k.length; \
     i++) { p = Object.getOwnPropertyDescriptor(v, k[i]); \
     s += (i ? ', ' : '') + (typeof k[i] === 'symbol' ? k[i].toString() : k[i]) + ': ' + ('value' in p ? q(p.value, d + 1) : 'accessor'); } return s + '}'; } \
     function w(o, k) { var p = Object.getOwnPropertyDescriptor(o, k); \
     return p ? (p.writable ? 'w' : '-') + (p.enumerable ? 'e' : '-') + (p.configurable ? 'c' : '-') : 'none'; } \
     function a(o, k) { var p = Object.getOwnPropertyDescriptor(o, k); \
     return p ? ('value' in p ? q(p.value) : 'get ' + q(p.get) + ' set ' + q(p.set)) + ' ' + w(o, k) : 'none'; } \
     function t(f) { try { print(q(f())); } catch (e) { print(Error.isError(e) ? e.name + ': ' + e.message : 'thrown ' + q(e)); } }\n";

/// Each of `programs` after [`SHOW`].
fn showing(programs: &[&str]) -> Vec<String> {
    programs.iter().map(|p| format!("{SHOW}{p}")).collect()
}

/// Each of `programs` must stop as unsupported, with the heap moving never and at every allocation: an answer is a
/// failure, whatever it says.
fn must_stop(programs: &'static [&'static str]) {
    let bad = on_script_thread(move || {
        let mut bad = Vec::new();
        for source in programs {
            for stress in [0, 1] {
                if let Ok(outcome) = in_simple_store(stress).try_run(source) {
                    bad.push(format!("--- stress {stress}: answered\n{source}\n--- sg\n{}", outcome.render()));
                }
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{} answered; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
}
