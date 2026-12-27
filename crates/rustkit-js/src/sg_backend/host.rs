//! Host object (`__rk`), registered native callbacks, DOM wrapper handles (`Scope::alloc_host`), console, and
//! synchronous script runner for the Striped Gorilla backend.

use super::convert::{from_sg_value, to_sg_value, Blobs, PixelSlot, Stash};
use crate::limits::ExecutionDeadline;
use crate::types::{
    ConsoleHandler, GroupFunction, HandleFunction, HostFunctionWithCaller, HostFunctionWithStack, JsValue, LogLevel,
};
use crate::{Modal, SyncNet};
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;
use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Class, ErrorKind, Halt, Key, Local, Scope};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

const B64_LOOSE: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub(crate) enum Callback {
    Plain { func: HostFunctionWithCaller },
    Stack { func: HostFunctionWithStack },
    Handle { func: HandleFunction },
    Group { func: GroupFunction },
}

/// Shared embedder state stored on `Vm::set_host_state` so native callbacks reach Rust closures without thread-locals.
pub(crate) struct SgHostState {
    pub(crate) callbacks: RefCell<HashMap<String, Callback>>,
    pub(crate) console_handler: RefCell<Option<Arc<ConsoleHandler>>>,
    pub(crate) console_buffer: RefCell<Vec<(LogLevel, String)>>,
    pub(crate) byte_stash: Stash,
    pub(crate) pixel_slot: PixelSlot,
    pub(crate) blobs: Blobs,
    pub(crate) sync_net: SyncNet,
    pub(crate) modal: Modal,
    pub(crate) deadline: Rc<ExecutionDeadline>,
}

fn check_deadline(state: &SgHostState) -> Result<(), Halt> {
    if let Some(at) = state.deadline.at.get() {
        if std::time::Instant::now() >= at {
            state.deadline.hit.set(true);
            return Err(Halt::Interrupted);
        }
    }
    Ok(())
}

/// Dispatches any registered `register_host_function` / `register_host_function_with_stack` / `register_handle_function`
/// / `register_group_function` by its native name.
pub(crate) fn dispatch_registered<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else {
        return Ok(cx.undefined());
    };
    check_deadline(state)?;
    let name = cx.native_name(args.callee()).unwrap_or_default();
    let cb = state.callbacks.borrow();
    let Some(entry) = cb.get(&name) else {
        return Ok(cx.undefined());
    };
    match entry {
        Callback::Plain { func } => {
            let func = func.clone();
            drop(cb);
            let given: Vec<JsValue> = args.iter().map(|a| from_sg_value(cx, a)).collect();
            let out = func(&given, None);
            to_sg_value(cx, out)
        }
        Callback::Stack { func } => {
            let func = func.clone();
            drop(cb);
            let given: Vec<JsValue> = args.iter().map(|a| from_sg_value(cx, a)).collect();
            let out = func(&given, Vec::new());
            to_sg_value(cx, out)
        }
        Callback::Handle { func } => {
            let func = func.clone();
            drop(cb);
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
            let func = func.clone();
            drop(cb);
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

pub(crate) fn html_dda_native<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    cx.object()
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
    let main = compile_script(&source, crate::SCRIPT_THREAD_STACK_SIZE / 2).map_err(|e| match e {
        sg_bytecode::CompileError::Syntax(msg) => cx.error(ErrorKind::Syntax, &msg),
        sg_bytecode::CompileError::TooDeep => cx.error(ErrorKind::Range, "Maximum call stack size exceeded"),
        sg_bytecode::CompileError::Unsupported(w) => Halt::Unsupported(w),
        sg_bytecode::CompileError::TooLarge => cx.error(ErrorKind::Range, "Script too large"),
    })?;
    let prog = cx.vm().load(&main).map_err(|_| cx.error(ErrorKind::Range, "Script load failed"))?;
    cx.run(prog)
}

fn console_call<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>, level: LogLevel) -> Result<Local<'s>, Halt> {
    let mut parts = Vec::with_capacity(args.len());
    for i in 0..args.len() {
        let s = cx.to_units(args.get(i)).map(|u| String::from_utf16_lossy(&u)).unwrap_or_default();
        parts.push(s);
    }
    let msg = parts.join(" ");
    if let Some(state) = cx.host_state::<SgHostState>() {
        if let Some(handler) = state.console_handler.borrow().as_ref() {
            handler(level, &msg);
        } else {
            state.console_buffer.borrow_mut().push((level, msg));
        }
    }
    Ok(cx.undefined())
}

fn c_log<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> { console_call(cx, args, LogLevel::Log) }
fn c_info<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> { console_call(cx, args, LogLevel::Info) }
fn c_warn<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> { console_call(cx, args, LogLevel::Warn) }
fn c_error<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> { console_call(cx, args, LogLevel::Error) }
fn c_debug<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> { console_call(cx, args, LogLevel::Debug) }

/// Hooks `console.{log,info,warn,error,debug}` on the active realm's `console` object to forward to `SgHostState`.
pub(crate) fn install_console(cx: &Scope<'_, HeapStore>) -> Result<(), Halt> {
    let global = cx.at(intrinsic::GLOBAL);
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
    Ok(())
}

// ---- `__rk` host object natives ----

fn rk_take_bytes<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let key = cx.to_number(args.get(0)).unwrap_or(0.0) as u64;
    let Some(vec) = state.byte_stash.borrow_mut().remove(&key) else {
        return Ok(cx.undefined());
    };
    let bytes = cx.take_bytes(vec)?;
    let ab_ctor = cx.get_named(cx.at(intrinsic::GLOBAL), "ArrayBuffer")?;
    let ab_proto = cx.get_named(ab_ctor, "prototype")?;
    let ab = cx.object_with(ab_proto, Class::ArrayBuffer, 1)?;
    cx.set_slot(ab, 0, bytes);
    Ok(ab)
}

fn rk_utf8_encode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let units = cx.to_units(args.get(0))?;
    let text = String::from_utf16_lossy(&units);
    let vec = text.into_bytes();
    let len = vec.len();
    let bytes = cx.take_bytes(vec)?;
    let ab_ctor = cx.get_named(cx.at(intrinsic::GLOBAL), "ArrayBuffer")?;
    let ab_proto = cx.get_named(ab_ctor, "prototype")?;
    let ab = cx.object_with(ab_proto, Class::ArrayBuffer, 1)?;
    cx.set_slot(ab, 0, bytes);
    let u8_ctor = cx.get_named(cx.at(intrinsic::GLOBAL), "Uint8Array")?;
    cx.construct(u8_ctor, &[ab, cx.int(0), cx.number(len as f64)])
}

fn rk_base64_decode<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let units = cx.to_units(args.get(0))?;
    let raw = String::from_utf16_lossy(&units);
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let Ok(vec) = B64_LOOSE.decode(cleaned.as_bytes()) else {
        return Ok(cx.null());
    };
    let len = vec.len();
    let bytes = cx.take_bytes(vec)?;
    let ab_ctor = cx.get_named(cx.at(intrinsic::GLOBAL), "ArrayBuffer")?;
    let ab_proto = cx.get_named(ab_ctor, "prototype")?;
    let ab = cx.object_with(ab_proto, Class::ArrayBuffer, 1)?;
    cx.set_slot(ab, 0, bytes);
    let u8_ctor = cx.get_named(cx.at(intrinsic::GLOBAL), "Uint8Array")?;
    cx.construct(u8_ctor, &[ab, cx.int(0), cx.number(len as f64)])
}

fn rk_net_sync<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return cx.string("") };
    let req = String::from_utf16_lossy(&cx.to_units(args.get(0))?);
    let handler = state.sync_net.borrow().clone();
    let answer = handler.map_or_else(String::new, |h| h(&req));
    cx.string(&answer)
}

fn rk_modal<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return cx.string("") };
    let kind = String::from_utf16_lossy(&cx.to_units(args.get(0))?);
    let body = String::from_utf16_lossy(&cx.to_units(args.get(1))?);
    let handler = state.modal.borrow().clone();
    let answer = handler.map_or_else(String::new, |h| h(&kind, &body));
    cx.string(&answer)
}

fn rk_noop<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Ok(cx.undefined())
}

/// Creates a null-prototype `__rk` host object for a realm, attaching `shared` and the core host byte/dialog natives.
pub(crate) fn create_host_object<'s>(cx: &'s Scope<'_, HeapStore>, shared: Local<'s>) -> Result<Local<'s>, Halt> {
    let host = cx.object_with(cx.null(), Class::Ordinary, 0)?;
    cx.define(host, cx.key("shared")?, shared, Attrs::DATA)?;
    let natives: [(&str, u32, sg_vm::NativeFn<HeapStore>); 6] = [
        ("takeBytes", 1, rk_take_bytes),
        ("utf8Encode", 1, rk_utf8_encode),
        ("base64Decode", 1, rk_base64_decode),
        ("netSync", 1, rk_net_sync),
        ("modal", 2, rk_modal),
        ("reportUnsupported", 2, rk_noop),
    ];
    for (name, len, func) in natives {
        let e = cx.child();
        let f = e.function(name, len, func)?;
        e.define(host, e.key(name)?, f, Attrs::DATA)?;
    }
    Ok(host)
}
