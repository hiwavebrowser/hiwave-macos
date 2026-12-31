//! Host object (`__rk`), registered native callbacks, DOM wrapper handles (`Scope::alloc_host`), console, and
//! synchronous script runner for the Striped Gorilla backend.

use super::convert::{from_sg_value, to_sg_value, Blobs, PixelSlot, Stash};
use super::events::{dynamic_eval_origin, page_frames, SgDiag};
use super::module::SgModuleHost;
use crate::limits::ExecutionDeadline;
use crate::types::{
    GroupFunction, HandleFunction, HostFunctionWithCaller, HostFunctionWithStack, JsValue, LogLevel, ScriptPosition,
};
use crate::{filtered, outside_script, Modal, ScriptFilter, SyncNet};
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;
use sg_bytecode::{compile_direct_eval, compile_script, EvalSite};
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Class, ErrorKind, Halt, Key, Local, Persistent, Scope, ScriptOrigin, ThrowSite};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const B64_LOOSE: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub(crate) enum Callback {
    Plain { func: HostFunctionWithCaller },
    /// As `Plain`, for a function that asks where the page called it from.
    Caller { func: HostFunctionWithCaller },
    Stack { func: HostFunctionWithStack },
    Handle { func: HandleFunction },
    Group { func: GroupFunction },
}

/// Shared embedder state stored on `Vm::set_host_state` so native callbacks reach Rust closures without thread-locals.
pub(crate) struct SgHostState {
    /// Private symbol attached to each registered native function, holding its GC-owned `Rc<Callback>`.
    pub(crate) callback_sym: Persistent,
    pub(crate) host_reentry_limit: Cell<usize>,
    pub(crate) host_reentry_depth: Cell<usize>,
    pub(crate) console_state: super::console::SgConsoleState,
    pub(crate) total_parses: Rc<Cell<u64>>,
    pub(crate) byte_stash: Stash,
    pub(crate) next_stash_key: Cell<u64>,
    pub(crate) pixel_slot: PixelSlot,
    pub(crate) blobs: Blobs,
    pub(crate) modules: Rc<RefCell<SgModuleHost>>,
    pub(crate) sync_net: SyncNet,
    pub(crate) modal: Modal,
    pub(crate) script_filter: ScriptFilter,
    pub(crate) deadline: Rc<ExecutionDeadline>,
    pub(crate) diag: Rc<SgDiag>,
}

fn check_deadline(state: &SgHostState) -> Result<(), Halt> {
    if let Some(at) = state.deadline.at.get() {
        let now = std::time::Instant::now();
        if now >= at {
            state.deadline.hit.set(true);
            if state.deadline.late.get().is_none() {
                state.deadline.late.set(Some(now.saturating_duration_since(at)));
            }
            crate::limits::note_deadline_trip();
            return Err(Halt::Interrupted);
        }
    }
    Ok(())
}

pub(crate) fn make_callback_sym(cx: &Scope<'_, HeapStore>) -> Result<Persistent, Halt> {
    let desc = cx.string("__rk_cb")?;
    let sym = cx.private_symbol(desc)?;
    Ok(cx.pin(sym))
}

pub(crate) fn attach_global_callback(
    cx: &Scope<'_, HeapStore>,
    name: &str,
    length: usize,
    cb: Rc<Callback>,
) -> Result<(), Halt> {
    let global = cx.at(intrinsic::GLOBAL);
    let f = cx.function(name, length as u32, dispatch_registered)?;
    let sym_handle = cx.host_state::<SgHostState>().expect("SgHostState installed").callback_sym;
    let sym = cx.pinned(sym_handle)?;
    let sym_key = cx.to_key(sym)?;
    let holder = cx.alloc_host(cx.null(), Class::Ordinary, 0, Box::new(cb))?;
    cx.define(f, sym_key, holder, Attrs::NONE)?;
    let key = cx.key(name)?;
    cx.define(global, key, f, Attrs::HIDDEN)
}

/// Where the page's innermost code stands, if it is in a named script.
fn page_position(cx: &Scope<'_, HeapStore>) -> Option<ScriptPosition> {
    let site = cx.current_page_site().filter(|site| !site.origin.name.is_empty())?;
    Some(ScriptPosition { path: site.origin.name.to_string(), line: site.line, column: site.column })
}

/// Dispatches any registered `register_host_function` / `register_host_function_with_stack` / `register_handle_function`
/// / `register_group_function` using the GC-owned `Rc<Callback>` attached to the callee under `callback_sym`.
pub(crate) fn dispatch_registered<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else {
        return Ok(cx.undefined());
    };
    check_deadline(state)?;
    let sym = cx.pinned(state.callback_sym)?;
    let key = cx.to_key(sym)?;
    let holder = cx.get(args.callee(), key)?;
    let Some(entry) = cx
        .with_host_data(holder, |any| any.downcast_ref::<Rc<Callback>>().cloned())
        .flatten()
    else {
        return Ok(cx.undefined());
    };
    match &*entry {
        Callback::Plain { func } => {
            let given: Vec<JsValue> = args.iter().map(|a| from_sg_value(cx, a)).collect();
            let out = func(&given, None);
            to_sg_value(cx, out)
        }
        Callback::Caller { func } => {
            let given: Vec<JsValue> = args.iter().map(|a| from_sg_value(cx, a)).collect();
            let out = func(&given, page_position(cx));
            to_sg_value(cx, out)
        }
        Callback::Stack { func } => {
            let given: Vec<JsValue> = args.iter().map(|a| from_sg_value(cx, a)).collect();
            // The frames are walked here, for the functions that ask for them, and nowhere else.
            let out = func(&given, page_frames(&cx.vm().current_frames(), true).0);
            to_sg_value(cx, out)
        }
        Callback::Handle { func } => {
            let proto = if args.is_empty() {
                cx.null()
            } else {
                let last = args.get(args.len() - 1);
                if cx.is_object(last) { last } else { cx.null() }
            };
            let given: Vec<JsValue> = args.iter().map(|a| from_sg_value(cx, a)).collect();
            match func(&given) {
                Some(payload) => cx.alloc_host(proto, Class::Ordinary, 0, payload),
                None => Ok(cx.null()),
            }
        }
        Callback::Group { func } => {
            let n = args.len();
            if n < 4 {
                return Ok(cx.null());
            }
            let (table, tokens, slot, existing) = (args.get(n - 4), args.get(n - 3), args.get(n - 2), args.get(n - 1));
            if !cx.is_object(table) || !cx.is_object(tokens) {
                return Ok(cx.null());
            }
            let Ok(slot_key) = cx.to_key(slot) else { return Ok(cx.null()) };
            let converted: Vec<JsValue> = (0..n - 4).map(|i| from_sg_value(cx, args.get(i))).collect();
            let groups = func(&converted);
            let made = cx.array()?;
            let mut made_len = 0u32;
            let (k_root, k_ws, k_n, k_by_id, k_r, k_tok) = (
                cx.key("root")?,
                cx.key("ws")?,
                cx.key("n")?,
                cx.key("byId")?,
                cx.key("r")?,
                cx.key("tok")?,
            );
            for group in groups {
                let g = cx.child();
                let key_val = g.number(group.key as f64);
                let gkey = Key::Index(group.key);
                let mut token = None;
                let existing_tok = g.get(tokens, gkey)?;
                if !g.is_undefined(existing_tok) && g.is_callable(existing) {
                    let found = g.call(existing, g.undefined(), &[key_val])?;
                    if g.is_object(found) {
                        token = Some(found);
                    }
                }
                let fresh = token.is_none();
                let token = match token {
                    Some(t) => t,
                    None => {
                        let t = g.object_with(g.null(), Class::Ordinary, 0)?;
                        g.define(t, k_root, key_val, Attrs::DATA)?;
                        g.define(t, k_ws, g.object_with(g.null(), Class::Ordinary, 0)?, Attrs::DATA)?;
                        g.define(t, k_n, g.int(0), Attrs::DATA)?;
                        g.define(t, k_by_id, g.null(), Attrs::DATA)?;
                        let r = g.alloc_host(g.null(), Class::Ordinary, 0, group.payload)?;
                        g.define(t, k_r, r, Attrs::DATA)?;
                        t
                    }
                };
                let ws = g.get(token, k_ws)?;
                if !g.is_object(ws) {
                    continue;
                }
                let by_id = g.get(token, k_by_id)?;
                let has_by_id = g.is_object(by_id);
                let mut count = g.to_number(g.get(token, k_n)?).unwrap_or(0.0) as u32;
                for member_id in group.members {
                    let m = g.child();
                    let mkey = Key::Index(member_id);
                    let member = m.get(table, mkey)?;
                    if !m.is_object(member) {
                        continue;
                    }
                    let record = m.get(member, slot_key)?;
                    if !m.is_object(record) {
                        continue;
                    }
                    m.set(record, k_tok, token)?;
                    m.define(ws, Key::Index(count), member, Attrs::DATA)?;
                    count += 1;
                    if has_by_id {
                        m.define(by_id, mkey, member, Attrs::DATA)?;
                    }
                    m.delete(table, mkey)?;
                }
                g.define(token, k_n, g.number(count as f64), Attrs::DATA)?;
                if fresh {
                    g.define(made, Key::Index(made_len), key_val, Attrs::DATA)?;
                    g.define(made, Key::Index(made_len + 1), token, Attrs::DATA)?;
                    made_len += 2;
                }
            }
            Ok(made)
        }
    }
}

/// Test-only re-entry probe (`__rk_reenter`): calls global `__rk_step(n)` up to `host_reentry_limit`,
/// recording native stack usage in `REENTRY_USED`.
pub(crate) fn reentry_probe_native<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else {
        return Ok(cx.undefined());
    };
    let depth = state.host_reentry_depth.get();
    if depth >= state.host_reentry_limit.get() {
        return Err(cx.range_error("Maximum host re-entry depth exceeded"));
    }
    crate::limits::record_reentry_stack(depth == 0);
    struct DepthGuard<'a>(&'a Cell<usize>, usize);
    impl Drop for DepthGuard<'_> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }
    state.host_reentry_depth.set(depth + 1);
    let _guard = DepthGuard(&state.host_reentry_depth, depth);
    let global = cx.at(intrinsic::GLOBAL);
    let step = cx.get_named(global, "__rk_step")?;
    if !cx.is_callable(step) {
        return Err(cx.type_error("__rk_step is not a function"));
    }
    cx.call(step, cx.undefined(), &[args.get(0)])
}

pub(crate) fn html_dda_native<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    cx.html_dda(html_all_call)
}

// As in the existing binding, indexed and named lookups use item and namedItem.
fn html_all_call<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Ok(cx.null())
}

/// Synchronous classic script runner for `document.write` (runs in the current realm).
pub(crate) fn script_runner_native<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if let Some(state) = cx.host_state::<SgHostState>() {
        check_deadline(state)?;
    }
    if args.is_empty() {
        return Ok(cx.undefined());
    }
    let units = cx.to_units(args.get(0))?;
    let source = String::from_utf16_lossy(&units);
    note_parse(cx);
    let main = compile_script(&source, crate::limits::native_stack_budget()).map_err(|e| match e {
        sg_bytecode::CompileError::Syntax(msg) => cx.error(ErrorKind::Syntax, &msg),
        sg_bytecode::CompileError::TooDeep => cx.error(ErrorKind::Range, "Maximum call stack size exceeded"),
        sg_bytecode::CompileError::Unsupported(w) => Halt::Unsupported(w),
        sg_bytecode::CompileError::TooLarge => cx.error(ErrorKind::Range, "Script too large"),
    })?;
    let prog = cx.vm().load(&main).map_err(|_| cx.error(ErrorKind::Range, "Script load failed"))?;
    cx.run(prog)
}

fn note_parse(cx: &Scope<'_, HeapStore>) {
    if let Some(state) = cx.host_state::<SgHostState>() {
        state.total_parses.set(state.total_parses.get().wrapping_add(1));
    }
}

fn c_log<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    super::console::console_log_level(cx, args, LogLevel::Log)
}
fn c_info<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    super::console::console_log_level(cx, args, LogLevel::Info)
}
fn c_warn<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    super::console::console_log_level(cx, args, LogLevel::Warn)
}
fn c_error<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    super::console::console_log_level(cx, args, LogLevel::Error)
}
fn c_debug<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    super::console::console_log_level(cx, args, LogLevel::Debug)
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

fn global_function_ctor<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let n = args.len();
    let (params, body) = if n == 0 {
        (String::new(), String::new())
    } else {
        let mut ps = Vec::with_capacity(n - 1);
        for i in 0..n - 1 {
            ps.push(String::from_utf16_lossy(&cx.to_units(args.get(i))?));
        }
        let body = String::from_utf16_lossy(&cx.to_units(args.get(n - 1))?);
        (ps.join(","), body)
    };
    let wrapped = format!("(function anonymous({params}\n) {{\n{body}\n}})");
    note_parse(cx);
    let origin = dynamic_eval_origin(cx);
    let main = compile_script(&wrapped, crate::limits::native_stack_budget()).map_err(|e| match e {
        sg_bytecode::CompileError::Syntax(msg) => cx.error(ErrorKind::Syntax, &msg),
        sg_bytecode::CompileError::TooDeep => cx.error(ErrorKind::Range, "Maximum call stack size exceeded"),
        sg_bytecode::CompileError::Unsupported(w) => Halt::Unsupported(w),
        sg_bytecode::CompileError::TooLarge => cx.error(ErrorKind::Range, "Script too large"),
    })?;
    let prog = cx
        .vm()
        .load_with_origin(&main, origin)
        .map_err(|_| cx.error(ErrorKind::Range, "Script load failed"))?;
    cx.run(prog)
}

fn global_eval<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if args.is_empty() {
        return Ok(cx.undefined());
    }
    let first = args.get(0);
    if !cx.is_string(first) {
        return Ok(first);
    }
    let source = String::from_utf16_lossy(&cx.units(first));
    note_parse(cx);
    let origin = dynamic_eval_origin(cx);
    let main = compile_direct_eval(&source, &EvalSite::default(), crate::limits::native_stack_budget()).map_err(|e| match e {
        sg_bytecode::CompileError::Syntax(msg) => cx.error(ErrorKind::Syntax, &msg),
        sg_bytecode::CompileError::TooDeep => cx.error(ErrorKind::Range, "Maximum call stack size exceeded"),
        sg_bytecode::CompileError::Unsupported(w) => Halt::Unsupported(w),
        sg_bytecode::CompileError::TooLarge => cx.error(ErrorKind::Range, "Script too large"),
    })?;
    let prog = cx
        .vm()
        .load_with_origin(&main, origin)
        .map_err(|_| cx.error(ErrorKind::Range, "Script load failed"))?;
    cx.run(prog)
}

fn string_normalize<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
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
    match sg_intl::normalize_bounded(&form, &units, sg_vm::MAX_STRING_LENGTH) {
        sg_intl::NormalizeResult::Ok(out) => cx.string_units(&out),
        sg_intl::NormalizeResult::TooLong => Err(cx.range_error("Invalid string length")),
        sg_intl::NormalizeResult::BadForm => Err(cx.range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD.")),
    }
}

/// Hooks `console` methods on the active realm and removes standalone `NOT_BUILT` sentinel accessors on `globalThis`
/// and built-in objects/prototypes so browser scripts and pages can feature-detect optional/polyfilled APIs cleanly.
pub(crate) fn install_console(cx: &Scope<'_, HeapStore>) -> Result<(), Halt> {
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
    let console = cx.get_named(global, "console")?;
    let console = if cx.is_object(console) { console } else {
        let obj = cx.object()?;
        cx.define(global, cx.key("console")?, obj, Attrs::HIDDEN)?;
        obj
    };
    let entries: [(&str, sg_vm::NativeFn<HeapStore>); 5] = [
        ("log", c_log),
        ("info", c_info),
        ("warn", c_warn),
        ("error", c_error),
        ("debug", c_debug),
    ];
    for (name, func) in entries {
        let e = cx.child();
        let f = e.function(name, 0, func)?;
        e.define(console, e.key(name)?, f, Attrs::HIDDEN)?;
    }
    let extra: [(&str, sg_vm::NativeFn<HeapStore>); 14] = [
        ("assert", super::console::c_assert),
        ("clear", super::console::c_noop),
        ("count", super::console::c_count),
        ("countReset", super::console::c_count_reset),
        ("dir", super::console::c_dir),
        ("dirxml", super::console::c_dirxml),
        ("group", super::console::c_group),
        ("groupCollapsed", super::console::c_group),
        ("groupEnd", super::console::c_noop),
        ("table", super::console::c_table),
        ("time", super::console::c_time),
        ("timeEnd", super::console::c_time_end),
        ("timeLog", super::console::c_time_log),
        ("trace", super::console::c_trace),
    ];
    for (name, func) in extra {
        let e = cx.child();
        let f = e.function(name, 0, func)?;
        e.define(console, e.key(name)?, f, Attrs::HIDDEN)?;
    }
    let eval_fn = cx.function("eval", 1, global_eval)?;
    cx.keep(sg_vm::kept::EVAL, eval_fn);
    cx.define(global, cx.key("eval")?, eval_fn, Attrs::HIDDEN)?;
    let fn_proto = cx.at(intrinsic::FUNCTION_PROTO);
    if cx.is_object(fn_proto) {
        let fn_ctor = cx.constructor("Function", 1, global_function_ctor)?;
        cx.define(fn_ctor, cx.key("prototype")?, fn_proto, Attrs::NONE)?;
        cx.define(fn_proto, cx.key("constructor")?, fn_ctor, Attrs::HIDDEN)?;
        cx.define(global, cx.key("Function")?, fn_ctor, Attrs::HIDDEN)?;
    }
    let str_ctor = cx.get_named(global, "String")?;
    if cx.is_object(str_ctor) {
        let str_proto = cx.get_named(str_ctor, "prototype")?;
        if cx.is_object(str_proto) {
            let norm = cx.function("normalize", 0, string_normalize)?;
            cx.define(str_proto, cx.key("normalize")?, norm, Attrs::HIDDEN)?;
        }
    }
    Ok(())
}

// ---- `__rk` host object natives ----

fn rk_take_bytes<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let key = cx.to_number(args.get(0)).unwrap_or(0.0) as u64;
    let Some(vec) = state.byte_stash.borrow_mut().remove(&key) else {
        return Ok(cx.undefined());
    };
    sg_builtins::host_buffer(cx, vec)
}

fn rk_stash_bytes<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.null()) };
    let Some(bytes) = read_bytes_from(cx, args.get(0))? else { return Ok(cx.null()) };
    let key = state.next_stash_key.get();
    state.next_stash_key.set(key.wrapping_add(1));
    state.byte_stash.borrow_mut().insert(key, bytes);
    Ok(cx.number(key as f64))
}

fn read_bytes_from<'s>(cx: &'s Scope<'_, HeapStore>, value: Local<'s>) -> Result<Option<Vec<u8>>, Halt> {
    HeapStore::with_buffer_source(cx, value, <[u8]>::to_vec)
}

fn make_u8_array<'s>(cx: &'s Scope<'_, HeapStore>, vec: Vec<u8>) -> Result<Local<'s>, Halt> {
    sg_builtins::host_byte_array(cx, vec, false)
}

fn rk_utf8_encode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let units = cx.to_units(args.get(0))?;
    make_u8_array(cx, String::from_utf16_lossy(&units).into_bytes())
}

fn rk_utf8_decode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let bytes = read_bytes_from(cx, args.get(0))?.unwrap_or_default();
    let finish = cx.to_boolean(args.get(1));
    let mut text = String::new();
    let mut used = 0usize;
    let mut malformed = false;
    let mut rest = bytes.as_slice();
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                used += rest.len();
                break;
            }
            Err(err) => {
                let good = err.valid_up_to();
                if good > 0 {
                    text.push_str(std::str::from_utf8(&rest[..good]).unwrap_or_default());
                    used += good;
                }
                match err.error_len() {
                    Some(bad) => {
                        malformed = true;
                        text.push('\u{FFFD}');
                        used += bad;
                        rest = &rest[good + bad..];
                    }
                    None => {
                        if finish {
                            malformed = true;
                            text.push('\u{FFFD}');
                            used += rest.len() - good;
                        }
                        break;
                    }
                }
            }
        }
    }
    let t = cx.string(&text)?;
    let u = cx.number(used as f64);
    let m = cx.boolean(malformed);
    cx.array_of(&[t, u, m])
}

fn rk_binary_decode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let units = HeapStore::with_buffer_source(cx, args.get(0), |bytes| {
        bytes.iter().copied().map(u16::from).collect::<Vec<_>>()
    })?;
    cx.string_units(units.as_deref().unwrap_or_default())
}

fn rk_binary_encode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let units = cx.to_units(args.get(0))?;
    let mut out = Vec::with_capacity(units.len());
    for u in units {
        if u > 0xFF {
            return Ok(cx.null());
        }
        out.push(u as u8);
    }
    make_u8_array(cx, out)
}

fn rk_base64_decode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let units = cx.to_units(args.get(0))?;
    let raw = String::from_utf16_lossy(&units);
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let Ok(vec) = B64_LOOSE.decode(cleaned.as_bytes()) else {
        return Ok(cx.null());
    };
    make_u8_array(cx, vec)
}

fn rk_base64_encode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let encoded = HeapStore::with_buffer_source(cx, args.get(0), |bytes| STANDARD.encode(bytes))?;
    cx.string(encoded.as_deref().unwrap_or_default())
}

fn rk_blob_url<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let realm = cx.to_number(args.get(0)).unwrap_or(0.0) as usize;
    let blob = if args.len() > 1 && !cx.is_undefined(args.get(1)) {
        let Some(bytes) = read_bytes_from(cx, args.get(1))? else {
            return Err(cx.type_error("expected a buffer"));
        };
        let mime = if args.len() > 2 && cx.is_string(args.get(2)) {
            String::from_utf16_lossy(&cx.units(args.get(2)))
        } else {
            String::new()
        };
        Some((bytes, mime))
    } else {
        None
    };
    let (url, done) = state.blobs.borrow_mut().make(realm, blob);
    let url_val = cx.string(&url)?;
    let done_val = cx.boolean(done);
    cx.array_of(&[url_val, done_val])
}

fn rk_blob_get<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let realm = cx.to_number(args.get(0)).unwrap_or(0.0) as usize;
    if !cx.is_string(args.get(1)) {
        return Err(cx.type_error("expected a string"));
    }
    let url = String::from_utf16_lossy(&cx.units(args.get(1)));
    let name = url.split('#').next().unwrap_or(&url);
    let found = state.blobs.borrow().get(realm, name).map(|r| (r.bytes.clone(), r.mime.clone()));
    let Some((bytes, mime)) = found else { return Ok(cx.undefined()) };
    let buf = sg_builtins::host_buffer(cx, bytes)?;
    let mime_val = cx.string(&mime)?;
    cx.array_of(&[buf, mime_val])
}

fn rk_blob_revoke<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if let Some(state) = cx.host_state::<SgHostState>() {
        if cx.is_string(args.get(1)) {
            let realm = cx.to_number(args.get(0)).unwrap_or(0.0) as usize;
            let url = String::from_utf16_lossy(&cx.units(args.get(1)));
            state.blobs.borrow_mut().revoke(realm, url.split('#').next().unwrap_or(&url));
        }
    }
    Ok(cx.undefined())
}

fn rk_pixels_out<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let held = cx.host_state::<SgHostState>().and_then(|state| state.pixel_slot.take());
    let length = match cx.kind(args.get(0)) {
        sg_vm::Kind::Int32 | sg_vm::Kind::Double => cx.to_number(args.get(0))?,
        _ => -1.0,
    };
    const MAX_PIXEL_BYTES: f64 = (16384 * 16384 * 4) as f64;
    if !(0.0..=MAX_PIXEL_BYTES).contains(&length) || length.fract() != 0.0 {
        return Err(cx.range_error("not a pixel length"));
    }
    let len = length as usize;
    let fresh = cx.to_boolean(args.get(1));
    if let Some(data) = held.filter(|bytes| !fresh && bytes.len() == len) {
        sg_builtins::host_byte_array(cx, data, true)
    } else {
        sg_builtins::blank_pixels(cx, len as u64)
    }
}

fn rk_pixels_in<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let value = args.get(0);
    if !cx.is_object(value) || cx.class(value) != Class::Uint8ClampedArray {
        return Ok(cx.int(-2));
    }
    let Some(view) = cx.view(value) else { return Ok(cx.int(-1)) };
    if cx.to_boolean(args.get(1)) {
        if let Some(state) = cx.host_state::<SgHostState>() {
            let Some(bytes) = read_bytes_from(cx, value)? else { return Ok(cx.int(-1)) };
            state.pixel_slot.put(bytes);
        }
    }
    Ok(cx.number(view.length as f64))
}

fn rk_run_document_script<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if !cx.is_string(args.get(0)) {
        return Err(cx.type_error("document text must be a string"));
    }
    let text = String::from_utf16_lossy(&cx.units(args.get(0)));
    if let Some(state) = cx.host_state::<SgHostState>() {
        if filtered(&state.script_filter, &text) {
            return Ok(cx.undefined());
        }
    }
    let doc_origin = ScriptOrigin { name: Rc::from(""), withheld: Some(false) };
    let main = compile_script(&text, crate::limits::native_stack_budget()).map_err(|e| {
        let halt = match e {
            sg_bytecode::CompileError::Syntax(msg) => cx.error(ErrorKind::Syntax, &msg),
            sg_bytecode::CompileError::TooDeep => cx.error(ErrorKind::Range, "Maximum call stack size exceeded"),
            sg_bytecode::CompileError::Unsupported(w) => Halt::Unsupported(w),
            sg_bytecode::CompileError::TooLarge => cx.error(ErrorKind::Range, "Script too large"),
        };
        cx.set_throw_site(Some(ThrowSite { origin: doc_origin.clone(), line: 0, column: 0 }));
        halt
    })?;
    let prog = cx
        .vm()
        .load_with_origin(&main, doc_origin)
        .map_err(|_| cx.error(ErrorKind::Range, "Script load failed"))?;
    cx.run(prog)
}

fn rk_compile_document_function<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if !cx.is_string(args.get(0)) || !cx.is_string(args.get(1)) {
        return Err(cx.type_error("document text must be a string"));
    }
    let params = String::from_utf16_lossy(&cx.units(args.get(0)));
    let body = String::from_utf16_lossy(&cx.units(args.get(1)));
    let wrapped = format!("(function({params}) {{\n{body}\n}})");
    let doc_origin = ScriptOrigin { name: Rc::from(""), withheld: Some(false) };
    let main = compile_script(&wrapped, crate::limits::native_stack_budget()).map_err(|e| {
        let halt = match e {
            sg_bytecode::CompileError::Syntax(msg) => cx.error(ErrorKind::Syntax, &msg),
            sg_bytecode::CompileError::TooDeep => cx.error(ErrorKind::Range, "Maximum call stack size exceeded"),
            sg_bytecode::CompileError::Unsupported(w) => Halt::Unsupported(w),
            sg_bytecode::CompileError::TooLarge => cx.error(ErrorKind::Range, "Script too large"),
        };
        cx.set_throw_site(Some(ThrowSite { origin: doc_origin.clone(), line: 0, column: 0 }));
        halt
    })?;
    let prog = cx
        .vm()
        .load_with_origin(&main, doc_origin)
        .map_err(|_| cx.error(ErrorKind::Range, "Script load failed"))?;
    cx.run(prog)
}

fn rk_net_sync<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.null()) };
    let Some(handler) = state.sync_net.borrow().clone() else { return Ok(cx.null()) };
    let req = if cx.is_string(args.get(0)) {
        String::from_utf16_lossy(&cx.units(args.get(0)))
    } else {
        String::new()
    };
    let answer = outside_script(&state.deadline, || handler(&req));
    if state.deadline.interrupted() {
        state.deadline.hit.set(true);
        crate::limits::note_deadline_trip();
        return Err(Halt::Interrupted);
    }
    check_deadline(state)?;
    cx.charge(1)?;
    cx.string(&answer)
}

fn rk_modal<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.null()) };
    let Some(handler) = state.modal.borrow().clone() else { return Ok(cx.null()) };
    let realm = cx.to_number(args.get(0)).unwrap_or(0.0) as usize;
    let origin = state.blobs.borrow().origin_of(realm).to_owned();
    let body = if cx.is_string(args.get(1)) {
        String::from_utf16_lossy(&cx.units(args.get(1)))
    } else {
        String::new()
    };
    let answer = outside_script(&state.deadline, || handler(&origin, &body));
    cx.string(&answer)
}

fn rk_report_error<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let value = args.get(0);
    let for_the_page = cx.kind(args.get(1)) == sg_vm::Kind::Bool && cx.to_boolean(args.get(1));
    let (site, frames) = if for_the_page {
        (cx.current_page_site(), cx.vm().current_frames())
    } else {
        (cx.take_throw_site(), cx.vm().take_throw_frames())
    };
    state.diag.handle_reported_error(cx, value, site.as_ref(), &frames, &state.deadline);
    Ok(cx.undefined())
}

fn rk_unsupported<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    if cx.is_string(args.get(0)) && cx.is_string(args.get(1)) {
        let iface = String::from_utf16_lossy(&cx.units(args.get(0)));
        let member = String::from_utf16_lossy(&cx.units(args.get(1)));
        state.diag.record_unsupported(&iface, &member, page_position(cx));
    }
    Ok(cx.undefined())
}

/// Creates a null-prototype `__rk` host object for a realm, attaching `shared` and all host byte/blob/dialog natives.
pub(crate) fn create_host_object<'s>(cx: &'s Scope<'_, HeapStore>, shared: Local<'s>) -> Result<Local<'s>, Halt> {
    let host = cx.object_with(cx.null(), Class::Ordinary, 0)?;
    cx.define(host, cx.key("shared")?, shared, Attrs::DATA)?;
    let natives: [(&str, u32, sg_vm::NativeFn<HeapStore>); 19] = [
        ("takeBytes", 1, rk_take_bytes),
        ("stashBytes", 1, rk_stash_bytes),
        ("utf8Encode", 1, rk_utf8_encode),
        ("utf8Decode", 2, rk_utf8_decode),
        ("binaryDecode", 1, rk_binary_decode),
        ("binaryEncode", 1, rk_binary_encode),
        ("base64Decode", 1, rk_base64_decode),
        ("base64Encode", 1, rk_base64_encode),
        ("blobUrl", 3, rk_blob_url),
        ("blobGet", 2, rk_blob_get),
        ("blobRevoke", 2, rk_blob_revoke),
        ("pixelsOut", 2, rk_pixels_out),
        ("pixelsIn", 2, rk_pixels_in),
        ("runDocumentScript", 1, rk_run_document_script),
        ("compileDocumentFunction", 2, rk_compile_document_function),
        ("netSync", 1, rk_net_sync),
        ("modal", 2, rk_modal),
        ("reportError", 1, rk_report_error),
        ("unsupported", 2, rk_unsupported),
    ];
    for (name, len, func) in natives {
        let e = cx.child();
        let f = e.function(name, len, func)?;
        e.define(host, e.key(name)?, f, Attrs::DATA)?;
    }
    // FLIGHT-RECORDER: the bindings' timers call it when it is there.
    if rustkit_flight::on() {
        cx.define(host, cx.key("fr")?, cx.function("fr", 4, rk_flight)?, Attrs::DATA)?;
    }
    Ok(host)
}

/// `fr(kind, a, b, now)`: one event of the script side's, at its virtual clock. A kind of no event only sets the clock.
fn rk_flight<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let number = |i| cx.to_number(args.get(i));
    if matches!(cx.kind(args.get(3)), sg_vm::Kind::Int32 | sg_vm::Kind::Double) {
        rustkit_flight::set_virtual_ms(number(3)?);
    }
    if let Some(kind) = rustkit_flight::Kind::from_index(number(0)? as u16) {
        rustkit_flight::record(kind, number(1)? as u64, number(2)? as u64, "script");
    }
    Ok(cx.undefined())
}
