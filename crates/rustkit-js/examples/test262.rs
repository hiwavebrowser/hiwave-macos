//! test262 runner for Striped Gorilla.
//!
//! Matches the exact CLI and output protocol of `examples/test262.rs` so `scripts/test262.py`
//! can drive both Boa and Striped Gorilla identically over the pinned tc39/test262 suite.
//!
//!   cargo run --release -p rustkit-js --example test262 -- \
//!     --root third_party/test262 --list files.txt

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sg_bytecode::{compile_direct_eval, compile_module, compile_script, CompileError, EvalSite};
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Class, ErrorKind, Halt, Host, Key, Local, ModuleId, Persistent, RealmId, Scope, Side, Vm, Zone};

const ALL: u64 = u64::MAX;
const COMPILE_STACK: usize = 16 * 1024 * 1024;
const INITIAL_HEAP: usize = 1 << 20;

#[derive(Default, Debug)]
struct Meta {
    includes: Vec<String>,
    flags: Vec<String>,
    negative: Option<(String, String)>,
}

impl Meta {
    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|f| f == flag)
    }
}

fn yaml_list(lines: &[&str], at: usize, rest: &str) -> Vec<String> {
    let rest = rest.trim();
    let mut out = Vec::new();
    if rest.starts_with('[') {
        let mut text = rest.to_string();
        let mut i = at + 1;
        while !text.contains(']') && i < lines.len() {
            text.push_str(lines[i]);
            i += 1;
        }
        let inner = text.trim_start_matches('[').split(']').next().unwrap_or("");
        for item in inner.split(',') {
            let item = item.trim().trim_matches(|c| c == '"' || c == '\'');
            if !item.is_empty() {
                out.push(item.to_string());
            }
        }
    } else {
        for line in &lines[at + 1..] {
            let t = line.trim();
            if let Some(item) = t.strip_prefix("- ") {
                out.push(item.trim().trim_matches(|c| c == '"' || c == '\'').to_string());
            } else if !t.is_empty() {
                break;
            }
        }
    }
    out
}

fn parse_meta(source: &str) -> Meta {
    let mut meta = Meta::default();
    let Some(start) = source.find("/*---") else { return meta };
    let Some(len) = source[start..].find("---*/") else { return meta };
    let block = &source[start + 5..start + len];
    let lines: Vec<&str> = block.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("includes:") {
            meta.includes = yaml_list(&lines, i, rest);
        } else if let Some(rest) = line.strip_prefix("flags:") {
            meta.flags = yaml_list(&lines, i, rest);
        } else if line.starts_with("negative:") {
            let (mut phase, mut kind) = (String::new(), String::new());
            for sub in &lines[i + 1..] {
                if !(sub.starts_with(' ') || sub.starts_with('\t')) && !sub.trim().is_empty() {
                    break;
                }
                let t = sub.trim();
                if let Some(v) = t.strip_prefix("phase:") {
                    phase = v.trim().to_string();
                } else if let Some(v) = t.strip_prefix("type:") {
                    kind = v.trim().to_string();
                }
            }
            meta.negative = Some((phase, kind));
        }
    }
    meta
}

#[derive(Default)]
struct Printed {
    complete: bool,
    failure: Option<String>,
}

thread_local! {
    static PRINTED: RefCell<Printed> = RefCell::new(Printed::default());
}

struct TestHost;

impl Host for TestHost {
    fn tracks_rejections(&self) -> bool {
        false
    }

    fn now(&self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0)
    }

    fn zone(&self, _: i64, _: Side) -> Option<Zone> {
        Some(Zone {
            offset: 0,
            name: Rc::from("Coordinated Universal Time"),
            from: i64::MIN,
            until: i64::MAX,
        })
    }

    fn locale(&self) -> Option<&str> {
        Some("en-US")
    }
}

fn short(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(160).collect()
}

fn map_compile_halt(cx: &Scope<'_, HeapStore>, err: CompileError) -> Halt {
    match err {
        CompileError::Syntax(msg) => cx.error(ErrorKind::Syntax, &msg),
        CompileError::TooDeep => cx.error(ErrorKind::Range, "Maximum call stack size exceeded"),
        CompileError::Unsupported(what) => Halt::Unsupported(what),
        CompileError::TooLarge => cx.error(ErrorKind::Range, "Script too large"),
    }
}

fn compile_error_info(err: &CompileError) -> (&'static str, String) {
    match err {
        CompileError::Syntax(msg) => ("SyntaxError", format!("SyntaxError: {msg}")),
        CompileError::TooDeep => ("RangeError", "RangeError: Maximum call stack size exceeded".to_owned()),
        CompileError::Unsupported(w) => ("Unsupported", format!("Unsupported: {w}")),
        CompileError::TooLarge => ("RangeError", "RangeError: Script too large".to_owned()),
    }
}

fn host_print<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let text = if args.is_empty() {
        String::from("undefined")
    } else {
        String::from_utf16_lossy(&cx.to_units(args.get(0))?)
    };
    PRINTED.with(|p| {
        let mut p = p.borrow_mut();
        if text == "Test262:AsyncTestComplete" {
            p.complete = true;
        } else if let Some(why) = text.strip_prefix("Test262:AsyncTestFailure:") {
            p.failure.get_or_insert_with(|| why.to_string());
        }
    });
    Ok(cx.undefined())
}

fn host_eval<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if args.is_empty() {
        return Ok(cx.undefined());
    }
    let first = args.get(0);
    if !cx.is_string(first) {
        return Ok(first);
    }
    let source = String::from_utf16_lossy(&cx.units(first));
    let main = compile_direct_eval(&source, &EvalSite::default(), COMPILE_STACK)
        .map_err(|e| map_compile_halt(cx, e))?;
    let prog = cx
        .vm()
        .load(&main)
        .map_err(|_| cx.error(ErrorKind::Range, "Script load failed"))?;
    cx.run(prog)
}

fn host_string_normalize<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let this = args.this();
    if cx.is_nullish(this) {
        return Err(cx.type_error("String.prototype.normalize called on null or undefined"));
    }
    let units = cx.to_units(this)?;
    let form = if cx.is_undefined(args.get(0)) {
        "NFC".to_owned()
    } else {
        String::from_utf16_lossy(&cx.to_units(args.get(0))?)
    };
    match sg_intl::normalize(&form, &units) {
        Some(out) => cx.string_units(&out),
        None => Err(cx.range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD.")),
    }
}

struct PendingImport {
    promise: Persistent,
    base_dir: PathBuf,
    specifier: String,
    is_json: bool,
}

struct HostState {
    realms: RefCell<Vec<RealmId>>,
    base_dir: PathBuf,
    loaded: RefCell<HashMap<(PathBuf, bool), ModuleId>>,
    pending: RefCell<VecDeque<PendingImport>>,
}

fn js_escape_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn validate_static_attrs(attrs: &[(sg_bytecode::Name, sg_bytecode::Name)]) -> Result<bool, (String, String)> {
    let mut is_json = false;
    for (k, v) in attrs {
        let ks = String::from_utf16_lossy(k);
        let vs = String::from_utf16_lossy(v);
        if ks != "type" {
            return Err(("SyntaxError".to_owned(), format!("Unsupported import attribute '{ks}'")));
        }
        if vs == "json" {
            is_json = true;
        } else {
            return Err(("SyntaxError".to_owned(), format!("Unsupported import type '{vs}'")));
        }
    }
    Ok(is_json)
}

fn load_module_graph_into(
    vm: &Vm<HeapStore>,
    path: &Path,
    source: Option<&str>,
    is_json: bool,
    loaded: &mut HashMap<(PathBuf, bool), ModuleId>,
    visiting: &mut HashSet<(PathBuf, bool)>,
) -> Result<ModuleId, (String, String)> {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let key = (canon.clone(), is_json);
    if let Some(&id) = loaded.get(&key) {
        return Ok(id);
    }
    let text = match source {
        Some(s) => s.to_owned(),
        None => std::fs::read_to_string(&canon).map_err(|e| ("TypeError".to_owned(), format!("module read: {e}")))?,
    };
    let module_src = if is_json {
        format!("export default JSON.parse({});", js_escape_string(&text))
    } else {
        text
    };
    let compiled = compile_module(&module_src, COMPILE_STACK).map_err(|e| {
        let (name, desc) = compile_error_info(&e);
        (name.to_owned(), desc)
    })?;
    let url = canon.to_string_lossy();
    let id = vm
        .add_module(compiled, &url)
        .map_err(|_| ("RangeError".to_owned(), "module verify failed".to_owned()))?;
    loaded.insert(key.clone(), id);
    if !visiting.insert(key) {
        return Ok(id);
    }
    let base_dir = canon.parent().unwrap_or_else(|| Path::new("."));
    let reqs = vm.module_requests(id);
    let req_attrs = vm.module_request_attributes(id);
    for (i, req) in reqs.into_iter().enumerate() {
        let child_json = match req_attrs.get(i) {
            Some(a) => validate_static_attrs(a)?,
            None => false,
        };
        let spec = String::from_utf16_lossy(&req);
        let child_path = base_dir.join(&spec);
        let child_id = load_module_graph_into(vm, &child_path, None, child_json, loaded, visiting)?;
        vm.set_module(id, i, child_id);
    }
    Ok(id)
}

fn parse_dynamic_import_attrs<'s>(
    cx: &'s Scope<'_, HeapStore>,
    options: Option<Local<'s>>,
) -> Result<bool, Halt> {
    let Some(opts) = options else { return Ok(false) };
    if cx.is_undefined(opts) {
        return Ok(false);
    }
    if !cx.is_object(opts) {
        return Err(cx.type_error("import() options must be an object"));
    }
    let with_val = cx.get_named(opts, "with")?;
    if cx.is_undefined(with_val) {
        return Ok(false);
    }
    if !cx.is_object(with_val) {
        return Err(cx.type_error("import() options.with must be an object"));
    }
    let mut is_json = false;
    let mut unsupported_attr: Option<String> = None;
    for key in cx.own_keys(with_val)? {
        if matches!(key, Key::Symbol(_)) {
            continue;
        }
        let Some((attrs, ..)) = cx.own(with_val, key)? else { continue };
        if !attrs.enumerable() {
            continue;
        }
        let val = cx.get(with_val, key)?;
        if !cx.is_string(val) {
            return Err(cx.type_error("import attribute value must be a string"));
        }
        let k_str = String::from_utf16_lossy(&cx.units(cx.key_value(key)?));
        let v_str = String::from_utf16_lossy(&cx.units(val));
        if k_str == "type" && v_str == "json" {
            is_json = true;
        } else {
            unsupported_attr.get_or_insert_with(|| format!("{k_str}={v_str}"));
        }
    }
    if let Some(bad) = unsupported_attr {
        return Err(cx.type_error(&format!("Unsupported import attribute: {bad}")));
    }
    Ok(is_json)
}

fn host_dynamic_import_with<'s>(
    cx: &'s Scope<'_, HeapStore>,
    specifier: Local<'s>,
    options: Option<Local<'s>>,
) -> Result<Local<'s>, Halt> {
    let promise = sg_builtins::new_promise(cx)?;
    let spec_str = match cx.to_units(specifier) {
        Ok(u) => String::from_utf16_lossy(&u),
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            sg_builtins::reject_promise(cx, promise, reason)?;
            return Ok(promise);
        }
        Err(halt) => return Err(halt),
    };
    let is_json = match parse_dynamic_import_attrs(cx, options) {
        Ok(flag) => flag,
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            sg_builtins::reject_promise(cx, promise, reason)?;
            return Ok(promise);
        }
        Err(halt) => return Err(halt),
    };
    let Some(state) = cx.host_state::<HostState>() else {
        let _ = cx.type_error("dynamic import unavailable");
        let reason = cx.caught()?;
        sg_builtins::reject_promise(cx, promise, reason)?;
        return Ok(promise);
    };
    let base_dir = cx
        .vm()
        .current_origin()
        .filter(|o| !o.name.is_empty())
        .and_then(|o| Path::new(o.name.as_ref()).parent().map(Path::to_path_buf))
        .unwrap_or_else(|| state.base_dir.clone());
    let pinned = cx.pin(promise);
    state.pending.borrow_mut().push_back(PendingImport {
        promise: pinned,
        base_dir,
        specifier: spec_str,
        is_json,
    });
    let drain = cx.function("", 0, drain_dynamic_import)?;
    sg_builtins::queue_call(cx, drain)?;
    Ok(promise)
}

fn drain_dynamic_import<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    let item = cx
        .host_state::<HostState>()
        .and_then(|s| s.pending.borrow_mut().pop_front());
    let Some(PendingImport { promise, base_dir, specifier, is_json }) = item else {
        return Ok(cx.undefined());
    };
    let p = cx.pinned(promise)?;
    cx.vm().unpin(promise);
    let child_path = base_dir.join(&specifier);
    let loaded_id = {
        let Some(state) = cx.host_state::<HostState>() else {
            return Ok(cx.undefined());
        };
        let mut loaded = state.loaded.borrow_mut();
        let mut visiting = HashSet::new();
        load_module_graph_into(cx.vm(), &child_path, None, is_json, &mut loaded, &mut visiting)
    };
    let id = match loaded_id {
        Ok(id) => id,
        Err((kind_name, msg)) => {
            if kind_name == "Unsupported" {
                return Err(Halt::Unsupported("dynamic import module"));
            }
            let kind = match kind_name.as_str() {
                "SyntaxError" => ErrorKind::Syntax,
                "RangeError" => ErrorKind::Range,
                _ => ErrorKind::Type,
            };
            let _ = cx.error(kind, &msg);
            let reason = cx.caught()?;
            sg_builtins::reject_promise(cx, p, reason)?;
            return Ok(cx.undefined());
        }
    };
    match cx.vm().link(id).and_then(|()| cx.vm().evaluate(id)) {
        Ok(()) => {
            let ns = cx.module_namespace(id)?;
            sg_builtins::resolve_promise(cx, p, ns)?;
        }
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            sg_builtins::reject_promise(cx, p, reason)?;
        }
        Err(halt) => return Err(halt),
    }
    Ok(cx.undefined())
}

fn host_create_realm<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    let vm = cx.vm();
    let realm = vm.new_realm()?;
    let idx = if let Some(state) = cx.host_state::<HostState>() {
        let mut list = state.realms.borrow_mut();
        let i = list.len();
        list.push(realm);
        i
    } else {
        0
    };
    let pinned = vm.with_realm(realm, || {
        sg_builtins::install(vm)?;
        sg_builtins::install_shared_array_buffer(vm)?;
        sg_builtins::install_shadow_realm(vm)?;
        let child = vm.scope();
        let host = install_realm_host(&child, idx)?;
        Ok(child.pin(host))
    })?;
    let local = cx.pinned(pinned)?;
    vm.unpin(pinned);
    Ok(local)
}

fn host_eval_script<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let this = args.this();
    let target = cx
        .get_named(this, "__sg_realm_id__")
        .ok()
        .and_then(|v| cx.to_number(v).ok())
        .and_then(|n| cx.host_state::<HostState>().and_then(|s| s.realms.borrow().get(n as usize).copied()))
        .unwrap_or_else(|| cx.vm().active_realm());
    let source = if args.is_empty() {
        String::new()
    } else {
        String::from_utf16_lossy(&cx.to_units(args.get(0))?)
    };
    let vm = cx.vm();
    let pinned = vm.with_realm(target, || {
        let child = vm.scope();
        let main = compile_script(&source, COMPILE_STACK).map_err(|e| map_compile_halt(&child, e))?;
        let prog = vm
            .load(&main)
            .map_err(|_| child.error(ErrorKind::Range, "Script load failed"))?;
        let val = child.run(prog)?;
        Ok(child.pin(val))
    })?;
    let local = cx.pinned(pinned)?;
    vm.unpin(pinned);
    Ok(local)
}

fn host_detach_buffer<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let arg = args.get(0);
    if !cx.is_object(arg) || cx.class(arg) != Class::ArrayBuffer {
        return Err(cx.type_error("detachArrayBuffer: not an ArrayBuffer"));
    }
    let bytes = cx.slot(arg, 0)?;
    if !cx.bytes_info(bytes).detached {
        let _ = cx.transfer_bytes(bytes, 0, None)?;
    }
    Ok(cx.null())
}

fn host_gc<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    cx.vm().collect();
    Ok(cx.undefined())
}

fn delete_not_built(cx: &Scope<'_, HeapStore>, obj: Local, not_built: Local) -> Result<(), Halt> {
    for key in cx.own_keys(obj)? {
        let c = cx.child();
        if matches!(c.own(obj, key)?, Some((attrs, getter, _)) if attrs.accessor() && c.same(getter, not_built)) {
            let _ = c.delete(obj, key)?;
        }
    }
    Ok(())
}

fn install_realm_host<'s>(cx: &'s Scope<'_, HeapStore>, realm_idx: usize) -> Result<Local<'s>, Halt> {
    let global = cx.at(intrinsic::GLOBAL);
    let not_built = cx.at(intrinsic::NOT_BUILT);
    delete_not_built(cx, global, not_built)?;
    let proto_key = cx.key("prototype")?;
    for key in cx.own_keys(global)? {
        let c = cx.child();
        let Ok(val) = c.get(global, key) else { continue };
        if !c.is_object(val) || c.same(val, global) {
            continue;
        }
        delete_not_built(&c, val, not_built)?;
        if c.has_own(val, proto_key)? {
            if let Ok(proto) = c.get(val, proto_key) {
                if c.is_object(proto) {
                    delete_not_built(&c, proto, not_built)?;
                }
            }
        }
    }

    let eval_fn = cx.function("eval", 1, host_eval)?;
    cx.keep(sg_vm::kept::EVAL, eval_fn);
    cx.define(global, cx.key("eval")?, eval_fn, Attrs::HIDDEN)?;

    let str_proto = cx.at(intrinsic::STRING_PROTO);
    if cx.is_object(str_proto) {
        let norm_fn = cx.function("normalize", 0, host_string_normalize)?;
        cx.define(str_proto, cx.key("normalize")?, norm_fn, Attrs::HIDDEN)?;
    }

    let print_fn = cx.function("print", 1, host_print)?;
    cx.define(global, cx.key("print")?, print_fn, Attrs::HIDDEN)?;

    let host = cx.object()?;
    let f_create = cx.function("createRealm", 0, host_create_realm)?;
    let f_eval = cx.function("evalScript", 1, host_eval_script)?;
    let f_detach = cx.function("detachArrayBuffer", 1, host_detach_buffer)?;
    let f_gc = cx.function("gc", 0, host_gc)?;
    cx.define(host, cx.key("createRealm")?, f_create, Attrs::HIDDEN)?;
    cx.define(host, cx.key("evalScript")?, f_eval, Attrs::HIDDEN)?;
    cx.define(host, cx.key("detachArrayBuffer")?, f_detach, Attrs::HIDDEN)?;
    cx.define(host, cx.key("gc")?, f_gc, Attrs::HIDDEN)?;
    cx.define(host, cx.key("global")?, global, Attrs::HIDDEN)?;
    cx.define(host, cx.key("__sg_realm_id__")?, cx.number(realm_idx as f64), Attrs::NONE)?;
    cx.define(global, cx.key("$262")?, host, Attrs::HIDDEN)?;
    Ok(host)
}

fn describe_halt(vm: &Vm<HeapStore>, halt: Halt) -> (String, String) {
    match halt {
        Halt::Throw => {
            let cx = vm.scope();
            let Ok(err) = cx.caught() else {
                return ("(caught failed)".to_owned(), "(caught failed)".to_owned());
            };
            let ctor_name = if cx.is_object(err) {
                cx.get_named(err, "constructor")
                    .ok()
                    .filter(|c| cx.is_object(*c))
                    .and_then(|c| cx.get_named(c, "name").ok())
                    .filter(|n| cx.is_string(*n))
                    .map(|n| String::from_utf16_lossy(&cx.units(n)))
            } else {
                None
            };
            let name = ctor_name.unwrap_or_else(|| "(not an error object)".to_owned());
            let text = cx
                .to_units(err)
                .map(|u| String::from_utf16_lossy(&u))
                .unwrap_or_else(|_| name.clone());
            (name.clone(), short(&format!("{name}: {text}")))
        }
        Halt::Interrupted => ("Interrupted".to_owned(), "Interrupted".to_owned()),
        Halt::Unsupported(what) => ("Unsupported".to_owned(), short(&format!("Unsupported: {what}"))),
    }
}

enum Outcome {
    Pass,
    Fail(String),
    Timeout,
}

struct Runner {
    root: PathBuf,
    harness: HashMap<String, String>,
    word: Arc<AtomicU64>,
    deadline: Arc<AtomicU64>,
    epoch: Instant,
    timeout: Duration,
}

impl Runner {
    fn harness_file(&mut self, name: &str) -> Result<String, String> {
        if let Some(text) = self.harness.get(name) {
            return Ok(text.clone());
        }
        let path = self.root.join("harness").join(name);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("harness {name}: {e}"))?;
        self.harness.insert(name.to_string(), text.clone());
        Ok(text)
    }

    fn interrupted(&self) -> bool {
        self.word.load(Ordering::Relaxed) == ALL
    }

    fn run_one(&mut self, path: &Path, source: &str, meta: &Meta, strict: bool) -> Outcome {
        PRINTED.with(|p| *p.borrow_mut() = Printed::default());
        self.word.store(0, Ordering::Relaxed);
        let stop_at = self.epoch.elapsed() + self.timeout;
        self.deadline.store(stop_at.as_millis() as u64, Ordering::Relaxed);
        let outcome = self.run_inner(path, source, meta, strict);
        self.deadline.store(0, Ordering::Relaxed);
        if self.interrupted() {
            return Outcome::Timeout;
        }
        outcome
    }

    fn run_inner(&mut self, path: &Path, source: &str, meta: &Meta, strict: bool) -> Outcome {
        let is_module = meta.has("module");
        let raw = meta.has("raw");
        let is_async = meta.has("async");

        let store = HeapStore::new(INITIAL_HEAP, 0);
        let mut vm = match Vm::new(store) {
            Ok(vm) => vm,
            Err(_) => return Outcome::Fail("vm init: out of memory".to_owned()),
        };
        vm.set_host(Box::new(TestHost));
        vm.set_allow_global_names(true);
        vm.set_allow_unworded_messages(true);
        vm.set_interrupt(self.word.clone(), ALL);
        vm.set_dynamic_import_with(host_dynamic_import_with);
        sg_intl::install(&vm);
        if let Err(h) = sg_builtins::install(&vm) {
            return Outcome::Fail(format!("builtins: {}", describe_halt(&vm, h).1));
        }
        if let Err(h) = sg_builtins::install_shared_array_buffer(&vm) {
            return Outcome::Fail(format!("sab: {}", describe_halt(&vm, h).1));
        }
        if let Err(h) = sg_builtins::install_shadow_realm(&vm) {
            return Outcome::Fail(format!("shadow realm: {}", describe_halt(&vm, h).1));
        }
        let main_realm = vm.main_realm();
        let base_dir = path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        vm.set_host_state(HostState {
            realms: RefCell::new(vec![main_realm]),
            base_dir,
            loaded: RefCell::new(HashMap::new()),
            pending: RefCell::new(VecDeque::new()),
        });
        {
            let cx = vm.scope();
            if let Err(h) = install_realm_host(&cx, 0) {
                return Outcome::Fail(format!("host: {}", describe_halt(&vm, h).1));
            }
        }

        if !raw {
            let mut files = vec!["assert.js".to_string(), "sta.js".to_string()];
            if is_async {
                files.push("doneprintHandle.js".to_string());
            }
            files.extend(meta.includes.iter().cloned());
            for name in files {
                let text = match self.harness_file(&name) {
                    Ok(text) => text,
                    Err(e) => return Outcome::Fail(e),
                };
                let main = match compile_script(&text, COMPILE_STACK) {
                    Ok(m) => m,
                    Err(e) => return Outcome::Fail(format!("harness {name}: {}", compile_error_info(&e).1)),
                };
                let prog = match vm.load(&main) {
                    Ok(p) => p,
                    Err(_) => return Outcome::Fail(format!("harness {name}: verify failed")),
                };
                let res = {
                    let cx = vm.scope();
                    cx.run(prog).map(|_| ())
                };
                if let Err(h) = res {
                    return Outcome::Fail(format!("harness {name} threw {}", describe_halt(&vm, h).1));
                }
            }
        }

        let text = if strict && !raw && !is_module {
            format!("\"use strict\";\n{source}")
        } else {
            source.to_string()
        };
        let negative = meta.negative.as_ref();

        if is_module {
            let root_id = {
                let mut visiting = HashSet::new();
                let mut loaded = HashMap::new();
                let res = load_module_graph_into(&vm, path, Some(&text), false, &mut loaded, &mut visiting);
                if let Ok(id) = res {
                    let cx = vm.scope();
                    if let Some(state) = cx.host_state::<HostState>() {
                        state.loaded.borrow_mut().extend(loaded);
                    }
                    Ok(id)
                } else {
                    res
                }
            };
            let root_id = match root_id {
                Ok(id) => id,
                Err((name, desc)) => {
                    return match negative {
                        Some((phase, kind)) if phase == "parse" && *kind == name => Outcome::Pass,
                        Some((phase, kind)) if phase == "resolution" && *kind == name => Outcome::Pass,
                        Some((phase, kind)) => Outcome::Fail(format!("expected {kind} in phase {phase}, got {desc}")),
                        None => Outcome::Fail(format!("parse: {desc}")),
                    };
                }
            };
            if let Some((phase, kind)) = negative.filter(|(p, _)| p == "parse") {
                return match vm.link(root_id) {
                    Ok(()) => Outcome::Fail(format!("expected {kind} at {phase}, linked without error")),
                    Err(h) => {
                        let (name, desc) = describe_halt(&vm, h);
                        if name == *kind {
                            Outcome::Pass
                        } else {
                            Outcome::Fail(format!("expected {kind} at {phase}, got {desc}"))
                        }
                    }
                };
            }
            let thrown = match vm.link(root_id).and_then(|()| vm.evaluate(root_id)).and_then(|()| vm.run_jobs()) {
                Ok(()) => None,
                Err(h) => Some(h),
            };
            return self.finish(&vm, negative, thrown, is_async);
        }

        let main = match compile_script(&text, COMPILE_STACK) {
            Ok(m) => m,
            Err(e) => {
                let (name, desc) = compile_error_info(&e);
                return match negative {
                    Some((phase, kind)) if phase == "parse" && *kind == name => Outcome::Pass,
                    Some((phase, kind)) => Outcome::Fail(format!("expected {kind} in phase {phase}, parse failed with {desc}")),
                    None => Outcome::Fail(format!("parse: {desc}")),
                };
            }
        };
        if let Some((phase, kind)) = negative.filter(|(p, _)| p == "parse") {
            return Outcome::Fail(format!("expected {kind} at {phase}, parsed without error"));
        }
        let prog = match vm.load(&main) {
            Ok(p) => p,
            Err(_) => return Outcome::Fail("verify failed".to_owned()),
        };
        let thrown = {
            let run_res = {
                let cx = vm.scope();
                cx.run(prog).map(|_| ())
            };
            match run_res {
                Ok(()) => vm.run_jobs().err(),
                Err(h) => Some(h),
            }
        };
        self.finish(&vm, negative, thrown, is_async)
    }

    fn finish(
        &self,
        vm: &Vm<HeapStore>,
        negative: Option<&(String, String)>,
        thrown: Option<Halt>,
        is_async: bool,
    ) -> Outcome {
        if self.interrupted() || matches!(thrown, Some(Halt::Interrupted)) {
            return Outcome::Timeout;
        }
        match (negative, thrown) {
            (Some((phase, kind)), Some(h)) => {
                let (name, desc) = describe_halt(vm, h);
                if name == *kind {
                    Outcome::Pass
                } else {
                    Outcome::Fail(format!("expected {kind} in phase {phase}, got {desc}"))
                }
            }
            (Some((phase, kind)), None) => Outcome::Fail(format!("expected {kind} in phase {phase}, no error")),
            (None, Some(h)) => Outcome::Fail(describe_halt(vm, h).1),
            (None, None) => {
                if !is_async {
                    return Outcome::Pass;
                }
                PRINTED.with(|p| {
                    let p = p.borrow();
                    if let Some(why) = &p.failure {
                        Outcome::Fail(short(&format!("async failure: {why}")))
                    } else if p.complete {
                        Outcome::Pass
                    } else {
                        Outcome::Fail("async test did not print its completion line".to_owned())
                    }
                })
            }
        }
    }
}

fn main() {
    let mut root = PathBuf::from("third_party/test262");
    let mut list = None;
    let mut timeout = Duration::from_secs(10);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => root = PathBuf::from(args.next().expect("--root DIR")),
            "--list" => list = Some(args.next().expect("--list FILE")),
            "--timeout-ms" => {
                timeout = Duration::from_millis(args.next().and_then(|n| n.parse().ok()).expect("--timeout-ms N"));
            }
            other => panic!("unknown argument {other}"),
        }
    }
    let root = root.canonicalize().unwrap_or_else(|e| panic!("--root {}: {e}", root.display()));
    let list = std::fs::read_to_string(list.expect("--list FILE")).expect("the list file");
    let files: Vec<String> = list.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();

    let word = Arc::new(AtomicU64::new(0));
    let deadline = Arc::new(AtomicU64::new(0));
    let epoch = Instant::now();
    {
        let (word, deadline) = (word.clone(), deadline.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(50));
            let at = deadline.load(Ordering::Relaxed);
            if at != 0 && epoch.elapsed().as_millis() as u64 >= at {
                word.store(ALL, Ordering::Relaxed);
            }
        });
    }

    let worker = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(move || {
            let mut runner = Runner { root, harness: HashMap::new(), word, deadline, epoch, timeout };
            let out = std::io::stdout();
            for file in files {
                {
                    let mut out = out.lock();
                    writeln!(out, "START\t{file}").ok();
                    out.flush().ok();
                }
                let path = runner.root.join(&file);
                let path = path.canonicalize().unwrap_or(path);
                let source = match std::fs::read_to_string(&path) {
                    Ok(source) => source,
                    Err(e) => {
                        println!("RESULT\t{file}\t-\tFAIL\tcannot read: {e}");
                        continue;
                    }
                };
                let meta = parse_meta(&source);
                let modes: &[(&str, bool)] = if meta.has("raw") {
                    &[("raw", false)]
                } else if meta.has("module") {
                    &[("module", true)]
                } else if meta.has("onlyStrict") {
                    &[("strict", true)]
                } else if meta.has("noStrict") {
                    &[("sloppy", false)]
                } else {
                    &[("sloppy", false), ("strict", true)]
                };
                for (mode, strict) in modes {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        runner.run_one(&path, &source, &meta, *strict)
                    }));
                    let (status, why) = match outcome {
                        Ok(Outcome::Pass) => ("PASS", String::new()),
                        Ok(Outcome::Fail(why)) => ("FAIL", why),
                        Ok(Outcome::Timeout) => ("TIMEOUT", String::new()),
                        Err(_) => ("PANIC", String::new()),
                    };
                    let mut out = out.lock();
                    writeln!(out, "RESULT\t{file}\t{mode}\t{status}\t{why}").ok();
                    out.flush().ok();
                }
            }
        });
    worker.expect("spawn").join().expect("the worker thread");
}
