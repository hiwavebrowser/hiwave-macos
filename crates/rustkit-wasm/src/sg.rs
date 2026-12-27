//! Striped Gorilla (`sg-*`) WebAssembly host bindings on `wasmi` (WASM W5a + W5b).
//!
//! Ownership mirrors `boa.rs`: each realm's [`SgWasmRealm`] is owned by `SgRuntime`, dropped and
//! unpinned when the realm drops. Native functions keep only the realm's integer `id` in slot 0
//! (never rooting the realm from inside the GC heap), and imported JS callables / `convert` are
//! pinned via `Persistent` handles released in [`SgWasmRealm::release`].

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use sg_bigint::BigInt;
use sg_store::{BorrowedGuard, BorrowedSpan, HeapStore};
use sg_vm::{kept, Args, Attrs, Class, ErrorKind, Halt, Hint, Key, Kind, Local, NativeFn, Persistent, Scope, Vm};
use wasmi::{AsContext, AsContextMut, TrapCode, ValType};

use super::{
    export_func_indices, kind_name, trap_message, val_type, Limits, FUEL_SLICE, MAX_NESTING,
    MAX_REALM_MEMORY, PAGE,
};

type Caller = wasmi::Caller<'static, SgHostData>;

thread_local! {
    static NEXT_REALM: Cell<u64> = const { Cell::new(1) };
    static REALMS: RefCell<HashMap<u64, Weak<SgWasmRealm>>> = RefCell::new(HashMap::new());
    static CALLERS: RefCell<HashMap<u64, Vec<*mut Caller>>> = RefCell::new(HashMap::new());
}

enum PendingError {
    Throw(Persistent),
    Halt(Halt),
}

pub struct SgHostData {
    realm: u64,
    imports: Vec<Persistent>,
    vms: Vec<*const Vm<HeapStore>>,
    pending: Option<PendingError>,
    panic: Option<Box<dyn Any + Send>>,
    limits: Limits,
}

struct MemoryEntry {
    memory: wasmi::Memory,
    view: Option<(Persistent, BorrowedGuard)>,
}

impl MemoryEntry {
    fn invalidate(&mut self, vm: Option<&Vm<HeapStore>>) {
        if let Some((handle, guard)) = self.view.take() {
            guard.detach();
            if let Some(vm) = vm {
                vm.unpin(handle);
            }
        }
    }
}

/// One SG realm's WebAssembly state.
///
/// `memories` is declared before `store` so every `BorrowedGuard` drops (detaching its JS
/// `ArrayBuffer`) before `wasmi::Store` frees linear memory.
pub struct SgWasmRealm {
    id: u64,
    engine: wasmi::Engine,
    memories: RefCell<Vec<MemoryEntry>>,
    store: RefCell<wasmi::Store<SgHostData>>,
    modules: RefCell<Vec<(wasmi::Module, HashMap<String, u32>)>>,
    funcs: RefCell<Vec<wasmi::Func>>,
    memory_ids: RefCell<HashMap<String, usize>>,
    memory_bytes: Cell<usize>,
    tables: RefCell<Vec<wasmi::Table>>,
    globals: RefCell<Vec<wasmi::Global>>,
    func_ids: RefCell<HashMap<String, usize>>,
    convert: Cell<Option<Persistent>>,
}

impl SgWasmRealm {
    pub fn new() -> Rc<Self> {
        let engine = super::engine();
        let id = NEXT_REALM.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        let data = SgHostData {
            realm: id,
            imports: Vec::new(),
            vms: Vec::new(),
            pending: None,
            panic: None,
            limits: Limits { allocated: 0 },
        };
        let mut store = wasmi::Store::new(&engine, data);
        store.limiter(|data| &mut data.limits);
        let realm = Rc::new(Self {
            id,
            engine,
            store: RefCell::new(store),
            modules: RefCell::default(),
            funcs: RefCell::default(),
            memories: RefCell::default(),
            memory_ids: RefCell::default(),
            memory_bytes: Cell::new(0),
            tables: RefCell::default(),
            globals: RefCell::default(),
            func_ids: RefCell::default(),
            convert: Cell::new(None),
        });
        REALMS.with(|r| r.borrow_mut().insert(id, Rc::downgrade(&realm)));
        realm
    }

    /// Unpins every SG `Persistent` handle and detaches borrowed memory views before teardown.
    pub fn release(&self, vm: &Vm<HeapStore>) {
        if let Ok(mut memories) = self.memories.try_borrow_mut() {
            for entry in memories.iter_mut() {
                entry.invalidate(Some(vm));
            }
        }
        if let Some(h) = self.convert.take() {
            vm.unpin(h);
        }
        if let Ok(mut store) = self.store.try_borrow_mut() {
            let data = store.data_mut();
            for h in data.imports.drain(..) {
                vm.unpin(h);
            }
            if let Some(PendingError::Throw(h)) = data.pending.take() {
                vm.unpin(h);
            }
        }
    }

    fn top_caller(&self) -> Option<*mut Caller> {
        CALLERS.with(|c| c.borrow().get(&self.id).and_then(|v| v.last().copied()))
    }

    fn with_store<R>(&self, f: impl FnOnce(&mut dyn StoreLike) -> R) -> R {
        match self.top_caller() {
            // SAFETY: pointer is a live `Caller` pushed by `push_caller` on this thread and popped on drop.
            Some(caller) => f(unsafe { &mut *caller }),
            None => f(&mut *self.store.borrow_mut()),
        }
    }
}

impl Drop for SgWasmRealm {
    fn drop(&mut self) {
        for entry in self.memories.get_mut().iter_mut() {
            entry.invalidate(None);
        }
        let _ = REALMS.try_with(|r| {
            if let Ok(mut map) = r.try_borrow_mut() {
                map.remove(&self.id);
            }
        });
        let _ = CALLERS.try_with(|c| {
            if let Ok(mut map) = c.try_borrow_mut() {
                map.remove(&self.id);
            }
        });
    }
}

trait StoreLike {
    fn ctx(&mut self) -> wasmi::StoreContextMut<'_, SgHostData>;
}

impl StoreLike for wasmi::Store<SgHostData> {
    fn ctx(&mut self) -> wasmi::StoreContextMut<'_, SgHostData> {
        self.as_context_mut()
    }
}

impl StoreLike for Caller {
    fn ctx(&mut self) -> wasmi::StoreContextMut<'_, SgHostData> {
        self.as_context_mut()
    }
}

fn realm_from_callee(cx: &Scope<'_, HeapStore>, callee: Local) -> Result<Rc<SgWasmRealm>, Halt> {
    let id = cx.to_number(cx.slot(callee, 0)?)? as u64;
    let found = REALMS.with(|r| r.borrow().get(&id).and_then(Weak::upgrade));
    found.ok_or_else(|| cx.type_error("WebAssembly: the realm has gone"))
}

fn wasm_error(cx: &Scope<'_, HeapStore>, kind: &str, message: impl std::fmt::Display) -> Halt {
    match cx.string(&format!("\u{1}wasm\u{1}{kind}\u{1}{message}")) {
        Ok(s) => cx.throw(s),
        Err(h) => h,
    }
}

fn overflow(cx: &Scope<'_, HeapStore>) -> Halt {
    cx.range_error("Maximum call stack size exceeded")
}

fn func_id(realm: &SgWasmRealm, func: wasmi::Func) -> usize {
    let key = format!("{func:?}");
    if let Some(id) = realm.func_ids.borrow().get(&key) {
        return *id;
    }
    let mut funcs = realm.funcs.borrow_mut();
    funcs.push(func);
    let id = funcs.len() - 1;
    realm.func_ids.borrow_mut().insert(key, id);
    id
}

fn register_memory(realm: &SgWasmRealm, memory: wasmi::Memory) -> usize {
    let mut ids = realm.memory_ids.borrow_mut();
    *ids.entry(format!("{memory:?}")).or_insert_with(|| {
        let mut memories = realm.memories.borrow_mut();
        let id = memories.len();
        memories.push(MemoryEntry { memory, view: None });
        id
    })
}

/// Borrows the exact live `ArrayBuffer` or `TypedArray` slice; rejects `DataView` with `TypeError`,
/// and treats detached buffers/views as `&[]` (matching Chrome 148).
fn with_module_bytes<T>(
    cx: &Scope<'_, HeapStore>,
    value: Local,
    who: &str,
    read: impl FnOnce(&[u8]) -> T,
) -> Result<T, Halt> {
    let invalid = || cx.type_error(&format!("{who}: Argument 0 must be a buffer source"));
    if !cx.is_object(value) {
        return Err(invalid());
    }
    let class = cx.class(value);
    if class != Class::ArrayBuffer && class.element_size().is_none() {
        return Err(invalid());
    }
    let mut read = Some(read);
    match HeapStore::with_buffer_source(cx, value, |bytes| read.take().expect("once")(bytes))? {
        Some(out) => Ok(out),
        None => Ok(read.take().expect("once")(&[])),
    }
}

fn to_bigint64(cx: &Scope<'_, HeapStore>, value: Local) -> Result<i64, Halt> {
    let prim = cx.to_primitive(value, Hint::Number)?;
    match cx.kind(prim) {
        Kind::BigInt => Ok(cx.with_bigint(prim, |r, _| {
            let low = r.limbs().first().copied().unwrap_or(0);
            if r.is_negative() { low.wrapping_neg() as i64 } else { low as i64 }
        })),
        Kind::Bool => Ok(i64::from(cx.to_boolean(prim))),
        Kind::String => {
            let bi = cx
                .parse_bigint(prim)?
                .ok_or_else(|| cx.error(ErrorKind::Syntax, "Cannot convert string to a BigInt"))?;
            let r = bi.as_ref();
            let low = r.limbs().first().copied().unwrap_or(0);
            Ok(if r.is_negative() { low.wrapping_neg() as i64 } else { low as i64 })
        }
        _ => Err(cx.type_error("Cannot convert value to a BigInt")),
    }
}

fn to_wasm(cx: &Scope<'_, HeapStore>, value: Local, ty: ValType) -> Result<wasmi::Val, Halt> {
    Ok(match ty {
        ValType::I32 => wasmi::Val::I32(cx.to_int32(value)?),
        ValType::I64 => wasmi::Val::I64(to_bigint64(cx, value)?),
        ValType::F32 => wasmi::Val::F32((cx.to_number(value)? as f32).into()),
        ValType::F64 => wasmi::Val::F64(cx.to_number(value)?.into()),
        _ => return Err(cx.type_error("WebAssembly: reference values arrive in W1 phase 3")),
    })
}

fn to_js<'s>(cx: &'s Scope<'_, HeapStore>, value: &wasmi::Val) -> Result<Local<'s>, Halt> {
    match value {
        wasmi::Val::I32(v) => Ok(cx.int(*v)),
        wasmi::Val::I64(v) => cx.bigint(Ok(BigInt::from(*v))),
        wasmi::Val::F32(v) => Ok(cx.number(f64::from(f32::from(*v)))),
        wasmi::Val::F64(v) => Ok(cx.number(f64::from(*v))),
        _ => Err(cx.type_error("WebAssembly: reference values arrive in W1 phase 3")),
    }
}

fn to_string_utf8(cx: &Scope<'_, HeapStore>, value: Local) -> Result<String, Halt> {
    Ok(String::from_utf16_lossy(&cx.to_units(value)?))
}

fn make_array<'s>(cx: &'s Scope<'_, HeapStore>, items: &[Local<'s>]) -> Result<Local<'s>, Halt> {
    let arr = cx.array()?;
    for (i, &item) in items.iter().enumerate() {
        cx.define(arr, Key::Index(i as u32), item, Attrs::DATA)?;
    }
    Ok(arr)
}

fn with_vm_pushed<R>(
    ctx: &mut wasmi::StoreContextMut<'_, SgHostData>,
    vm: *const Vm<HeapStore>,
    f: impl FnOnce(&mut wasmi::StoreContextMut<'_, SgHostData>) -> R,
) -> R {
    ctx.data_mut().vms.push(vm);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut *ctx)));
    ctx.data_mut().vms.pop();
    match outcome {
        Ok(r) => r,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

struct PopCaller {
    realm: u64,
    raw: *mut Caller,
}

fn push_caller(realm: u64, raw: *mut Caller) -> PopCaller {
    CALLERS.with(|c| c.borrow_mut().entry(realm).or_default().push(raw));
    PopCaller { realm, raw }
}

impl Drop for PopCaller {
    fn drop(&mut self) {
        let _ = CALLERS.try_with(|c| {
            if let Ok(mut map) = c.try_borrow_mut() {
                if let Some(v) = map.get_mut(&self.realm) {
                    if let Some(at) = v.iter().rposition(|p| *p == self.raw) {
                        v.remove(at);
                    }
                }
            }
        });
    }
}

fn raise_host_panic(data: &mut SgHostData) {
    if let Some(payload) = data.panic.take() {
        std::panic::resume_unwind(payload);
    }
}

fn take_pending_halt(cx: &Scope<'_, HeapStore>, pending: PendingError) -> Halt {
    match pending {
        PendingError::Throw(handle) => {
            let val = cx.pinned(handle);
            cx.vm().unpin(handle);
            match val {
                Ok(v) => cx.throw(v),
                Err(h) => h,
            }
        }
        PendingError::Halt(h) => h,
    }
}

fn stash_halt(cx: &Scope<'_, HeapStore>, halt: Halt) -> PendingError {
    match halt {
        Halt::Throw => match cx.caught() {
            Ok(v) => PendingError::Throw(cx.pin(v)),
            Err(h) => PendingError::Halt(h),
        },
        other => PendingError::Halt(other),
    }
}

enum Stop {
    Wasm(wasmi::Error),
    Interrupted,
}

fn run_in_slices(
    ctx: &mut wasmi::StoreContextMut<'_, SgHostData>,
    func: wasmi::Func,
    params: &[wasmi::Val],
    results: &mut [wasmi::Val],
    vm_ptr: *const Vm<HeapStore>,
) -> Result<(), Stop> {
    ctx.set_fuel(FUEL_SLICE).map_err(Stop::Wasm)?;
    let mut call = func.call_resumable(&mut *ctx, params, results).map_err(Stop::Wasm)?;
    loop {
        match call {
            wasmi::ResumableCall::Finished => return Ok(()),
            wasmi::ResumableCall::HostTrap(trap) => return Err(Stop::Wasm(trap.into_host_error())),
            wasmi::ResumableCall::OutOfFuel(paused) => {
                // SAFETY: `vm_ptr` is the active `Vm` executing this native call on the current thread.
                let vm = unsafe { &*vm_ptr };
                if vm.scope().charge(sg_vm::FUEL).is_err() {
                    return Err(Stop::Interrupted);
                }
                ctx.set_fuel(FUEL_SLICE).map_err(Stop::Wasm)?;
                call = paused.resume(&mut *ctx, results).map_err(Stop::Wasm)?;
            }
        }
    }
}

fn call_func<'s>(
    cx: &'s Scope<'_, HeapStore>,
    realm: &SgWasmRealm,
    func: wasmi::Func,
    call_args: &[Local<'s>],
) -> Result<Local<'s>, Halt> {
    let ty = realm.with_store(|s| func.ty(s.ctx()));
    let mut params = Vec::with_capacity(ty.params().len());
    for (i, p) in ty.params().iter().enumerate() {
        let arg = call_args.get(i).copied().unwrap_or_else(|| cx.undefined());
        params.push(to_wasm(cx, arg, *p)?);
    }
    let mut results: Vec<wasmi::Val> = ty.results().iter().map(|t| wasmi::Val::default_for_ty(*t)).collect();
    let mut panicked = None;
    let vm_ptr = cx.vm() as *const Vm<HeapStore>;
    let outcome = realm.with_store(|s| {
        let mut ctx = s.ctx();
        if ctx.data().vms.len() >= MAX_NESTING {
            return Err((None, Some(PendingError::Halt(overflow(cx)))));
        }
        let r = with_vm_pushed(&mut ctx, vm_ptr, |ctx| run_in_slices(ctx, func, &params, &mut results, vm_ptr));
        panicked = ctx.data_mut().panic.take();
        r.map_err(|e| match e {
            Stop::Wasm(e) => (Some(e), ctx.data_mut().pending.take()),
            Stop::Interrupted => (None, Some(PendingError::Halt(Halt::Interrupted))),
        })
    });
    if let Some(payload) = panicked {
        std::panic::resume_unwind(payload);
    }
    match outcome {
        Ok(()) => match results.len() {
            0 => Ok(cx.undefined()),
            1 => to_js(cx, &results[0]),
            _ => {
                let mut out = Vec::with_capacity(results.len());
                for r in &results {
                    out.push(to_js(cx, r)?);
                }
                make_array(cx, &out)
            }
        },
        Err((_, Some(pending))) => Err(take_pending_halt(cx, pending)),
        Err((Some(e), None)) => match e.as_trap_code() {
            Some(TrapCode::StackOverflow) => Err(overflow(cx)),
            Some(code) => Err(wasm_error(cx, "RuntimeError", trap_message(code))),
            None => Err(wasm_error(cx, "RuntimeError", e)),
        },
        Err((None, None)) => Err(wasm_error(cx, "RuntimeError", "trap")),
    }
}

fn host_func(ctx: wasmi::StoreContextMut<'_, SgHostData>, ty: wasmi::FuncType, index: usize) -> wasmi::Func {
    let result_types: Vec<ValType> = ty.results().to_vec();
    wasmi::Func::new(ctx, ty, move |mut caller, params, results| {
        let vm_ptr = *caller
            .data()
            .vms
            .last()
            .ok_or_else(|| wasmi::Error::new("WebAssembly: no JS call in progress"))?;
        let import_handle = caller.data().imports[index];
        let realm = caller.data().realm;
        // SAFETY: `vm_ptr` was pushed by the active `call_func`/`instantiate` on this thread.
        let vm = unsafe { &*vm_ptr };
        let cx = vm.scope();
        let converted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), Halt> {
            let func = cx.pinned(import_handle)?;
            let mut js_args = Vec::with_capacity(params.len());
            for p in params {
                js_args.push(to_js(&cx, p)?);
            }
            let raw = (&mut caller as *mut wasmi::Caller<'_, SgHostData>).cast::<Caller>();
            let live = push_caller(realm, raw);
            let returned = cx.call(func, cx.undefined(), &js_args);
            drop(live);
            let value = returned?;
            match result_types.len() {
                0 => Ok(()),
                1 => {
                    results[0] = to_wasm(&cx, value, result_types[0])?;
                    Ok(())
                }
                n => {
                    if !cx.is_object(value) {
                        return Err(cx.type_error("multi-value import must return an array"));
                    }
                    for (i, &ty) in result_types.iter().enumerate().take(n) {
                        let elem = cx.get(value, Key::Index(i as u32))?;
                        results[i] = to_wasm(&cx, elem, ty)?;
                    }
                    Ok(())
                }
            }
        }));
        match converted {
            Ok(Ok(())) => Ok(()),
            Ok(Err(halt)) => {
                caller.data_mut().pending = Some(stash_halt(&cx, halt));
                Err(wasmi::Error::new("js"))
            }
            Err(payload) => {
                caller.data_mut().panic = Some(payload);
                Err(wasmi::Error::new("panic"))
            }
        }
    })
}

// ---- Native entrypoints exposed to `web_wasm.js` ----

fn n_validate<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let ok = with_module_bytes(cx, args.get(0), "WebAssembly.validate()", |b| super::validate(&realm.engine, b))?;
    Ok(cx.boolean(ok))
}

fn n_compile<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let compiled = with_module_bytes(cx, args.get(0), "WebAssembly.Module()", |bytes| {
        wasmi::Module::new(&realm.engine, bytes).map(|m| (m, export_func_indices(bytes)))
    })?;
    let module = compiled.map_err(|e| wasm_error(cx, "CompileError", e))?;
    let mut modules = realm.modules.borrow_mut();
    modules.push(module);
    Ok(cx.number((modules.len() - 1) as f64))
}

fn n_reflect<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let id = cx.to_uint32(args.get(0))? as usize;
    let imports = cx.to_boolean(args.get(1));
    let module = realm
        .modules
        .borrow()
        .get(id)
        .map(|m| m.0.clone())
        .ok_or_else(|| cx.type_error("no such module"))?;
    let out = cx.array()?;
    if imports {
        for (i, imp) in module.imports().enumerate() {
            let row = make_array(cx, &[cx.string(imp.module())?, cx.string(imp.name())?, cx.string(kind_name(imp.ty()))?])?;
            cx.define(out, Key::Index(i as u32), row, Attrs::DATA)?;
        }
    } else {
        for (i, exp) in module.exports().enumerate() {
            let row = make_array(cx, &[cx.string(exp.name())?, cx.string(kind_name(exp.ty()))?])?;
            cx.define(out, Key::Index(i as u32), row, Attrs::DATA)?;
        }
    }
    Ok(out)
}

enum ExternHandle {
    Table(wasmi::Table),
    Global(wasmi::Global),
}

fn link_imports(
    cx: &Scope<'_, HeapStore>,
    realm: &SgWasmRealm,
    module: &wasmi::Module,
    by_name: &HashMap<(String, String), Local<'_>>,
    ctx: &mut wasmi::StoreContextMut<'_, SgHostData>,
    linker: &mut wasmi::Linker<SgHostData>,
) -> Result<(), Halt> {
    for import in module.imports() {
        let key = (import.module().to_string(), import.name().to_string());
        let value = by_name.get(&key).copied().unwrap_or_else(|| cx.undefined());
        match import.ty() {
            wasmi::ExternType::Func(ty) => {
                if !cx.is_callable(value) {
                    return Err(wasm_error(cx, "LinkError", format!("Import \"{}\" \"{}\": function import requires a callable", key.0, key.1)));
                }
                let index = ctx.data().imports.len();
                ctx.data_mut().imports.push(cx.pin(value));
                let func = host_func(ctx.as_context_mut(), ty.clone(), index);
                linker.define(&key.0, &key.1, func).map_err(|e| wasm_error(cx, "LinkError", e))?;
            }
            wasmi::ExternType::Memory(_) => {
                let n = cx.to_number(value).unwrap_or(-1.0);
                let mem = (n >= 0.0).then_some(n as usize).and_then(|id| realm.memories.borrow().get(id).map(|e| e.memory));
                let Some(mem) = mem else {
                    return Err(wasm_error(cx, "LinkError", format!("Import \"{}\" \"{}\": memory import must be a WebAssembly.Memory object", key.0, key.1)));
                };
                linker.define(&key.0, &key.1, mem).map_err(|e| wasm_error(cx, "LinkError", e))?;
            }
            wasmi::ExternType::Table(_) => {
                let n = cx.to_number(value).unwrap_or(-1.0);
                let tbl = (n >= 0.0).then_some(n as usize).and_then(|id| realm.tables.borrow().get(id).copied());
                let Some(tbl) = tbl else {
                    return Err(wasm_error(cx, "LinkError", format!("Import \"{}\" \"{}\": table import requires a WebAssembly.Table", key.0, key.1)));
                };
                linker.define(&key.0, &key.1, tbl).map_err(|e| wasm_error(cx, "LinkError", e))?;
            }
            wasmi::ExternType::Global(ty) => {
                if !cx.is_object(value) {
                    return Err(cx.type_error("invalid global import"));
                }
                let tag = to_string_utf8(cx, cx.get(value, Key::Index(0))?)?;
                let payload = cx.get(value, Key::Index(1))?;
                let global = if tag == "G" {
                    let id = cx.to_number(payload).unwrap_or(-1.0);
                    realm.globals.borrow().get(id as usize).copied().ok_or_else(|| cx.type_error("no such global"))?
                } else {
                    if ty.mutability().is_mut() {
                        return Err(wasm_error(cx, "LinkError", format!("Import \"{}\" \"{}\": imported mutable global must be a WebAssembly.Global object", key.0, key.1)));
                    }
                    let content = ty.content();
                    let ok = match content {
                        ValType::I64 => cx.kind(payload) == Kind::BigInt,
                        ValType::I32 | ValType::F32 | ValType::F64 => matches!(cx.kind(payload), Kind::Int32 | Kind::Double),
                        _ => false,
                    };
                    if !ok {
                        return Err(wasm_error(cx, "LinkError", format!("Import \"{}\" \"{}\": global import must be a number, valid Wasm reference, or WebAssembly.Global object", key.0, key.1)));
                    }
                    let v = to_wasm(cx, payload, content)?;
                    wasmi::Global::new(ctx.as_context_mut(), v, wasmi::Mutability::Const)
                };
                linker.define(&key.0, &key.1, global).map_err(|e| wasm_error(cx, "LinkError", e))?;
            }
        }
    }
    Ok(())
}

fn n_instantiate<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let id = cx.to_uint32(args.get(0))? as usize;
    let (module, indices) = realm
        .modules
        .borrow()
        .get(id)
        .cloned()
        .ok_or_else(|| cx.type_error("no such module"))?;
    let given = args.get(1);
    if !cx.is_object(given) {
        return Err(cx.type_error("imports"));
    }
    let len = cx.to_uint32(cx.get_named(given, "length")?)?;
    let mut by_name = HashMap::new();
    for i in 0..len {
        let row = cx.get(given, Key::Index(i))?;
        let m = to_string_utf8(cx, cx.get(row, Key::Index(0))?)?;
        let name = to_string_utf8(cx, cx.get(row, Key::Index(1))?)?;
        let val = cx.get(row, Key::Index(2))?;
        by_name.insert((m, name), val);
    }
    let vm_ptr = cx.vm() as *const Vm<HeapStore>;
    #[allow(clippy::type_complexity)]
    let linked: Result<(Vec<(wasmi::Func, String, usize, u32)>, Vec<(String, wasmi::Memory)>, Vec<(String, &'static str, ExternHandle)>), Halt> =
        realm.with_store(|s| {
            let mut ctx = s.ctx();
            let mut linker = <wasmi::Linker<SgHostData>>::new(&realm.engine);
            link_imports(cx, &realm, &module, &by_name, &mut ctx, &mut linker)?;
            let started = with_vm_pushed(&mut ctx, vm_ptr, |ctx| {
                let _ = ctx.set_fuel(u64::MAX);
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| linker.instantiate_and_start(&mut *ctx, &module)));
                let _ = ctx.set_fuel(FUEL_SLICE);
                res.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            });
            raise_host_panic(ctx.data_mut());
            let instance = started.map_err(|e| match ctx.data_mut().pending.take() {
                Some(pending) => take_pending_halt(cx, pending),
                None => match e.as_trap_code() {
                    Some(code) => wasm_error(cx, "RuntimeError", trap_message(code)),
                    None => wasm_error(cx, "LinkError", e),
                },
            })?;
            let (mut funcs, mut mems, mut others) = (Vec::new(), Vec::new(), Vec::new());
            for export in module.exports() {
                if let Some(f) = instance.get_func(ctx.as_context(), export.name()) {
                    let arity = f.ty(ctx.as_context()).params().len();
                    let index = indices.get(export.name()).copied().unwrap_or(0);
                    funcs.push((f, export.name().to_string(), arity, index));
                } else if let Some(m) = instance.get_memory(ctx.as_context(), export.name()) {
                    mems.push((export.name().to_string(), m));
                } else if let Some(t) = instance.get_table(ctx.as_context(), export.name()) {
                    others.push((export.name().to_string(), "table", ExternHandle::Table(t)));
                } else if let Some(g) = instance.get_global(ctx.as_context(), export.name()) {
                    others.push((export.name().to_string(), "global", ExternHandle::Global(g)));
                }
            }
            Ok((funcs, mems, others))
        });
    let (funcs, mems, others) = linked?;
    let rows = cx.array()?;
    let mut idx = 0u32;
    for (name, kind, handle) in others {
        let eid = match handle {
            ExternHandle::Table(t) => {
                let mut tables = realm.tables.borrow_mut();
                let k = format!("{t:?}");
                tables.iter().position(|x| format!("{x:?}") == k).unwrap_or_else(|| { tables.push(t); tables.len() - 1 })
            }
            ExternHandle::Global(g) => {
                let mut globals = realm.globals.borrow_mut();
                let k = format!("{g:?}");
                globals.iter().position(|x| format!("{x:?}") == k).unwrap_or_else(|| { globals.push(g); globals.len() - 1 })
            }
        };
        let row = make_array(cx, &[cx.string(&name)?, cx.string(kind)?, cx.number(eid as f64)])?;
        cx.define(rows, Key::Index(idx), row, Attrs::DATA)?;
        idx += 1;
    }
    for (name, mem) in mems {
        let mid = register_memory(&realm, mem);
        let row = make_array(cx, &[cx.string(&name)?, cx.string("memory")?, cx.number(mid as f64)])?;
        cx.define(rows, Key::Index(idx), row, Attrs::DATA)?;
        idx += 1;
    }
    for (func, name, arity, fi) in funcs {
        let fid = func_id(&realm, func);
        let row = make_array(cx, &[cx.string(&name)?, cx.number(fid as f64), cx.number(arity as f64), cx.number(fi as f64)])?;
        cx.define(rows, Key::Index(idx), row, Attrs::DATA)?;
        idx += 1;
    }
    Ok(rows)
}

fn n_set_convert<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let val = args.get(0);
    if let Some(old) = realm.convert.take() {
        cx.vm().unpin(old);
    }
    if cx.is_callable(val) {
        realm.convert.set(Some(cx.pin(val)));
    }
    Ok(cx.undefined())
}

fn sg_exported_func<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let callee = args.callee();
    let realm = realm_from_callee(cx, callee)?;
    let fid = cx.to_uint32(cx.slot(callee, 1)?)? as usize;
    let func = realm
        .funcs
        .borrow()
        .get(fid)
        .copied()
        .ok_or_else(|| cx.type_error("no such function"))?;
    let call_args: Vec<Local<'s>> = args.iter().collect();
    match call_func(cx, &realm, func, &call_args) {
        Ok(v) => Ok(v),
        Err(Halt::Throw) => {
            let thrown = cx.caught()?;
            if cx.is_string(thrown) {
                if let Some(conv_h) = realm.convert.get() {
                    let conv = cx.pinned(conv_h)?;
                    let converted = cx.call(conv, cx.undefined(), &[thrown])?;
                    return Err(cx.throw(converted));
                }
            }
            Err(cx.throw(thrown))
        }
        Err(other) => Err(other),
    }
}

fn n_make_export<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let fid = cx.to_uint32(args.get(0))?;
    let arity = cx.to_uint32(args.get(1))?;
    let name = to_string_utf8(cx, args.get(2))?;
    let f = cx.closure(&name, arity, sg_exported_func, false, 2)?;
    cx.set_slot(f, 0, cx.number(realm.id as f64));
    cx.set_slot(f, 1, cx.number(fid as f64));
    Ok(f)
}

fn n_call<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let fid = cx.to_uint32(args.get(0))? as usize;
    let func = realm.funcs.borrow().get(fid).copied().ok_or_else(|| cx.type_error("no such function"))?;
    let list = args.get(1);
    if !cx.is_object(list) {
        return Err(cx.type_error("arguments must be an array"));
    }
    let len = cx.to_uint32(cx.get_named(list, "length")?)?;
    let mut call_args = Vec::with_capacity(len as usize);
    for i in 0..len {
        call_args.push(cx.get(list, Key::Index(i))?);
    }
    call_func(cx, &realm, func, &call_args)
}

fn n_memory_new<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let initial = cx.to_uint32(args.get(0))?;
    let max_n = cx.to_number(args.get(1))?;
    let maximum = (max_n >= 0.0).then_some(max_n as u32);
    let len = (initial as usize)
        .checked_mul(PAGE)
        .ok_or_else(|| cx.range_error("WebAssembly.Memory(): could not allocate memory"))?;
    if realm.memory_bytes.get().saturating_add(len) > MAX_REALM_MEMORY {
        return Err(cx.range_error("WebAssembly.Memory(): could not allocate memory"));
    }
    let maximum = if initial == 0 { Some(0) } else { maximum };
    let ty = wasmi::MemoryType::new(initial, maximum);
    let mem = realm
        .with_store(|s| wasmi::Memory::new(s.ctx(), ty))
        .map_err(|e| cx.range_error(&format!("WebAssembly.Memory(): {e}")))?;
    realm.memory_bytes.set(realm.memory_bytes.get() + len);
    Ok(cx.number(register_memory(&realm, mem) as f64))
}

fn n_memory_buffer<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let id = cx.to_uint32(args.get(0))? as usize;
    let memory = {
        let entries = realm.memories.borrow();
        let entry = entries.get(id).ok_or_else(|| cx.type_error("no such memory"))?;
        if let Some((handle, _)) = &entry.view {
            return cx.pinned(*handle);
        }
        entry.memory
    };
    if realm.with_store(|s| memory.size(s.ctx()) == 0 && memory.ty(s.ctx()).maximum() != Some(0)) {
        return Err(cx.type_error("WebAssembly.Memory.buffer: growable empty memory has no stable buffer"));
    }
    let (ptr, size) = realm.with_store(|s| {
        let ctx = s.ctx();
        (memory.data_ptr(&ctx), memory.size(&ctx) as usize * PAGE)
    });
    // SAFETY: `realm.store` owns the allocation and `Limits` refuses to relocate populated memories
    // (empty memories reach here only with maximum == 0). `SgWasmRealm::release` and `Drop` detach
    // every `BorrowedGuard` before `realm.store` drops. No Rust slice into wasmi memory is held
    // across JS or wasmi calls.
    let (span, guard) = unsafe { BorrowedSpan::new(ptr, size) };
    let bytes = HeapStore::borrow_bytes(cx, span)?;
    let buffer = cx.object_with(cx.at(kept::BUFFER), Class::ArrayBuffer, 1)?;
    cx.set_slot(buffer, 0, bytes);
    let handle = cx.pin(buffer);
    realm.memories.borrow_mut()[id].view = Some((handle, guard));
    Ok(buffer)
}

fn n_memory_grow<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let id = cx.to_uint32(args.get(0))? as usize;
    let delta = cx.to_number(args.get(1))?.trunc();
    if !(0.0..=f64::from(u32::MAX)).contains(&delta) {
        return Err(cx.type_error("WebAssembly.Memory.grow(): invalid delta"));
    }
    let mem = realm.memories.borrow().get(id).map(|e| e.memory).ok_or_else(|| cx.type_error("no such memory"))?;
    let pages = realm.with_store(|s| mem.size(s.ctx()));
    if delta == 0.0 {
        realm.memories.borrow_mut()[id].invalidate(Some(cx.vm()));
        return Ok(cx.number(pages as f64));
    }
    Err(cx.range_error("WebAssembly.Memory.grow(): Unable to grow instance memory (WASM W1: no grow; W2)"))
}

fn n_table_new<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let initial = cx.to_uint32(args.get(0))?;
    let max_n = cx.to_number(args.get(1))?;
    let maximum = (max_n >= 0.0).then_some(max_n as u32);
    let ty = wasmi::TableType::new(wasmi::RefType::Func, initial, maximum);
    let tbl = realm
        .with_store(|s| wasmi::Table::new(s.ctx(), ty, wasmi::Ref::Func(wasmi::Nullable::Null)))
        .map_err(|e| cx.range_error(&format!("WebAssembly.Table(): {e}")))?;
    let mut tables = realm.tables.borrow_mut();
    tables.push(tbl);
    Ok(cx.number((tables.len() - 1) as f64))
}

fn n_table_op<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let id = cx.to_uint32(args.get(0))? as usize;
    let op = to_string_utf8(cx, args.get(1))?;
    let table = realm.tables.borrow().get(id).copied().ok_or_else(|| cx.type_error("no such table"))?;
    let size = realm.with_store(|s| table.size(s.ctx()));
    match op.as_str() {
        "length" => Ok(cx.number(size as f64)),
        "get" => {
            let i = u64::from(cx.to_uint32(args.get(2))?);
            if i >= size {
                return Err(cx.range_error("WebAssembly.Table.get(): invalid address"));
            }
            let r = realm.with_store(|s| table.get(s.ctx(), i)).ok_or_else(|| cx.type_error("no ref"))?;
            let func = match r {
                wasmi::Ref::Func(f) => Option::<wasmi::Func>::from(f),
                _ => return Err(cx.type_error("WebAssembly: externref arrives later in W1 phase 3")),
            };
            let Some(func) = func else { return Ok(cx.null()) };
            let fid = func_id(&realm, func);
            let arity = realm.with_store(|s| func.ty(s.ctx()).params().len());
            make_array(cx, &[cx.number(fid as f64), cx.number(arity as f64)])
        }
        "set" => {
            let i = u64::from(cx.to_uint32(args.get(2))?);
            if i >= size {
                return Err(cx.range_error("WebAssembly.Table.set(): invalid address"));
            }
            let fid = cx.to_number(args.get(3)).unwrap_or(-1.0);
            let r = if fid < 0.0 {
                wasmi::Ref::Func(wasmi::Nullable::Null)
            } else {
                let func = realm.funcs.borrow().get(fid as usize).copied().ok_or_else(|| cx.type_error("no such function"))?;
                wasmi::Ref::Func(wasmi::Nullable::Val(func))
            };
            realm
                .with_store(|s| table.set(s.ctx(), i, r))
                .map_err(|e| cx.type_error(&format!("WebAssembly.Table.set(): {e}")))?;
            Ok(cx.undefined())
        }
        "grow" => {
            let delta = u64::from(cx.to_uint32(args.get(2))?);
            realm
                .with_store(|s| table.grow(s.ctx(), delta, wasmi::Ref::Func(wasmi::Nullable::Null)))
                .map(|old| cx.number(old as f64))
                .map_err(|_| cx.range_error("WebAssembly.Table.grow(): failed to grow table"))
        }
        _ => Err(cx.type_error("unknown table op")),
    }
}

fn n_global_new<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let ty_s = to_string_utf8(cx, args.get(0))?;
    let ty = val_type(&ty_s).ok_or_else(|| cx.type_error("WebAssembly.Global(): value type"))?;
    let mutability = if cx.to_boolean(args.get(1)) { wasmi::Mutability::Var } else { wasmi::Mutability::Const };
    let val_arg = args.get(2);
    let value = if cx.is_undefined(val_arg) {
        wasmi::Val::default_for_ty(ty)
    } else {
        to_wasm(cx, val_arg, ty)?
    };
    let global = realm.with_store(|s| wasmi::Global::new(s.ctx(), value, mutability));
    let mut globals = realm.globals.borrow_mut();
    globals.push(global);
    Ok(cx.number((globals.len() - 1) as f64))
}

fn n_global_op<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let realm = realm_from_callee(cx, args.callee())?;
    let id = cx.to_uint32(args.get(0))? as usize;
    let op = to_string_utf8(cx, args.get(1))?;
    let global = realm.globals.borrow().get(id).copied().ok_or_else(|| cx.type_error("no such global"))?;
    let ty = realm.with_store(|s| global.ty(s.ctx()));
    if op == "get" {
        let v = realm.with_store(|s| global.get(s.ctx()));
        return to_js(cx, &v);
    }
    if !ty.mutability().is_mut() {
        return Err(cx.type_error("WebAssembly.Global.value: Can't set the value of an immutable global."));
    }
    let v = to_wasm(cx, args.get(2), ty.content())?;
    realm
        .with_store(|s| global.set(s.ctx(), v))
        .map_err(|e| cx.type_error(&e.to_string()))?;
    Ok(cx.undefined())
}

/// Builds the natives object consumed by [`crate::PRELUDE`] (`web_wasm.js`) for SG realm `realm`.
pub fn sg_natives<'s>(cx: &'s Scope<'_, HeapStore>, realm: &Rc<SgWasmRealm>) -> Result<Local<'s>, Halt> {
    let obj = cx.object()?;
    let id_val = cx.number(realm.id as f64);
    let entries: [(&str, u32, NativeFn<HeapStore>); 14] = [
        ("tableNew", 2, n_table_new),
        ("tableOp", 4, n_table_op),
        ("globalNew", 3, n_global_new),
        ("globalOp", 3, n_global_op),
        ("memoryNew", 2, n_memory_new),
        ("memoryBuffer", 1, n_memory_buffer),
        ("memoryGrow", 2, n_memory_grow),
        ("validate", 1, n_validate),
        ("compile", 1, n_compile),
        ("reflect", 2, n_reflect),
        ("instantiate", 2, n_instantiate),
        ("call", 2, n_call),
        ("setConvert", 1, n_set_convert),
        ("makeExport", 3, n_make_export),
    ];
    for (name, len, func) in entries {
        let each = cx.child();
        let f = each.closure(name, len, func, false, 1)?;
        each.set_slot(f, 0, id_val);
        each.define(obj, each.key(name)?, f, Attrs::DATA)?;
    }
    Ok(obj)
}
