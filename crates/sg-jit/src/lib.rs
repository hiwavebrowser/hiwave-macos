//! `sg-jit`: W^X ARM64 baseline + inline-cache JIT compiler for Striped Gorilla.
//!
//! Safety & security posture:
//! - Executable memory allocation is strictly isolated to [`mem::JitArena`] (`MAP_JIT` +
//!   `pthread_jit_write_protect_np` + `sys_icache_invalidate`; never RWX).
//! - Kill switch: `HIWAVE_JS_JIT=0` disables JIT compilation globally.
//! - `sg-vm` keeps `#![forbid(unsafe_code)]`: nothing here is an `unsafe fn`. Machine code still relies on its one
//!   caller, the VM, for what neither the types nor a check at entry give. That is listed under "The caller keeps" at
//!   [`compile_function`], [`CallIc::new`], [`JitHost`] and [`execute`].

#![deny(unsafe_op_in_unsafe_fn)]

pub mod arm64;
pub mod compile;
pub mod mem;
mod frames;
mod trampolines;

use sg_bytecode::Function;
use sg_value::Value;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;

pub use frames::{JitFrame, LiveFrames};
pub use mem::{JitArena, MemError};

/// Inline-cache kind tags shared between `sg-vm` and `sg-jit`.
pub const IC_EMPTY: u8 = 0;
pub const IC_OWN_INLINE: u8 = 1;
pub const IC_OWN_OVERFLOW: u8 = 2;
pub const IC_PROTO_DATA: u8 = 3;
pub const IC_TRANSITION_INLINE: u8 = 4;
pub const IC_ARRAY_LENGTH: u8 = 5;
pub const IC_ELEM_DENSE: u8 = 6;
pub const IC_TRANSITION_OVERFLOW: u8 = 7;
pub const IC_PROTO_GETTER: u8 = 8;
pub const IC_PROTO_SETTER: u8 = 9;
pub const IC_PROTO_MISSING: u8 = 10;
pub const IC_KEYED_OWN_INLINE: u8 = 11;
pub const IC_KEYED_OWN_OVERFLOW: u8 = 12;
/// The elements of a typed array of numbers, whatever its buffer has become.
pub const IC_ELEM_TYPED: u8 = 13;
/// A data property read on a primitive string: `shape` is the shape of the realm's `String.prototype`. Planted at
/// named sites only, because the entry does not say which name it is for.
pub const IC_STRING_PROTO_DATA: u8 = 14;
/// `length` of a primitive string. Planted at named sites only.
pub const IC_STRING_LENGTH: u8 = 15;

/// Inline-cache flag bits for [`PropIc::flags`].
pub const IC_FLAG_OVERFLOW: u8 = 1;
pub const IC_FLAG_WRITABLE: u8 = 2;

/// Fixed-size inline-cache entry stored per feedback slot on a loaded function (`#[repr(C)]`, 20 bytes).
///
/// Layout is `#[repr(C)]` so ARM64 JIT code can inspect `shape`, `p1_shape`, `to_shape`, `slot`,
/// `kind`, `flags`, and `hops` directly. Contains no heap pointers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PropIc {
    pub shape: u32,
    /// Expected `ShapeId` of `object[OFF_PROTO]` (with verified `ProtoId`) for `IC_PROTO_*` and `IC_TRANSITION_*`.
    pub p1_shape: u32,
    pub to_shape: u32,
    pub slot: u32,
    pub kind: u8,
    pub flags: u8,
    /// Prototype-chain hop count (`0..=15`) for `IC_PROTO_DATA` and `IC_PROTO_GETTER`.
    pub hops: u8,
    pub _pad: u8,
}

const _: () = assert!(std::mem::size_of::<PropIc>() == 20);

/// Number of polymorphic inline-cache ways per feedback slot.
pub const IC_WAYS: usize = 4;

/// 4-way polymorphic inline-cache bucket per feedback slot (`#[repr(C)]`, 80 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PropIcSlot {
    pub entries: [PropIc; IC_WAYS],
}

impl PropIcSlot {
    /// Inserts or updates `entry` in this 4-way bucket (replaces matching key,
    /// fills first empty, or rotates slot 0..3 so polymorphic OOP & DOM call sites stabilize).
    #[inline]
    pub fn insert(&mut self, entry: PropIc) {
        for e in &mut self.entries {
            if e.kind == IC_EMPTY
                || (e.shape == entry.shape
                    && e.p1_shape == entry.p1_shape
                    && e.kind == entry.kind
                    && (entry.kind < IC_KEYED_OWN_INLINE || e.to_shape == entry.to_shape))
            {
                *e = entry;
                return;
            }
        }
        self.entries[3] = self.entries[2];
        self.entries[2] = self.entries[1];
        self.entries[1] = self.entries[0];
        self.entries[0] = entry;
    }
}

const _: () = assert!(std::mem::size_of::<PropIcSlot>() == 80);

/// JIT execution exit codes (returned in `w0` and stored in `JitCtx::exit_kind`).
pub const EXIT_RETURN: u32 = 0;
pub const EXIT_THROW: u32 = 1;
pub const EXIT_INTERRUPTED: u32 = 2;
/// The function has an instruction that machine code does not do; nothing of it has been done.
pub const EXIT_BAILOUT: u32 = 3;
/// A host method panicked. Never a [`JitExit`]: [`execute`] raises the panic again.
pub(crate) const EXIT_PANIC: u32 = 4;
/// The host stops the run for good, for a reason that it keeps. The instruction may have been done in part, so nobody
/// does it again.
pub const EXIT_STOPPED: u32 = 5;

/// Returns whether the ARM64 JIT is enabled for this process.
///
/// Controlled by `HIWAVE_JS_JIT`: `"0"` / `"false"` / `"off"` disables it; otherwise enabled
/// on supported platforms (`macos` + `aarch64`).
pub fn jit_enabled_by_env() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return false;
        }
        match std::env::var("HIWAVE_JS_JIT") {
            Ok(v) => !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"),
            Err(_) => true,
        }
    })
}

/// Flag bits for [`CallIc::flags`].
pub const CALL_IC_LEXICAL: u8 = 1;
pub const CALL_IC_NEEDS_THIS_OBJ: u8 = 2;

/// Number of polymorphic ways per direct-call inline-cache slot.
pub const CALL_IC_WAYS: usize = 4;

/// Information for one entry of a direct JIT-to-JIT polymorphic call site (`#[repr(C)]`, 32 bytes).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct CallIc {
    /// Expected script function code ID (`u32::MAX` = empty / uncached).
    pub(crate) code_id: u32,
    /// Callee `Function::frame_size()` (number of near registers; always <= 256 for fast calls).
    pub(crate) frame_size: u16,
    /// Callee `Function::params` count (`Function::params` is `u8`).
    pub(crate) params: u8,
    /// Bit 0 (`CALL_IC_LEXICAL`): read receiver from closure; bit 1 (`CALL_IC_NEEDS_THIS_OBJ`): sloppy `this` must be object.
    pub(crate) flags: u8,
    /// Compiled native entry pointer for `pc = 0`.
    pub(crate) entry: *const u8,
    /// Pointer to callee's `PropIcSlot` slice (`Loaded.ic.as_ptr()`).
    pub(crate) ic_ptr: *const PropIcSlot,
    /// Pointer to callee's `CallIcSlot` slice (`Loaded.call_ic.as_ptr()`).
    pub(crate) call_ic_ptr: *const CallIcSlot,
}

const _: () = assert!(std::mem::size_of::<CallIc>() == 32);

impl CallIc {
    /// The entry for calls of `compiled`, a function with the number `code_id` and these caches; `lexical` if it takes
    /// its receiver from the closure.
    ///
    /// The caller keeps: `compiled`, `ic` and `call_ic` belong to the function `code_id`, and stay where they are as long
    /// as the slot that this goes into is in use, since the entry has their addresses. The VM never unloads a function.
    pub fn new(
        code_id: u32,
        compiled: &CompiledFn,
        ic: &[Cell<PropIcSlot>],
        call_ic: &[Cell<CallIcSlot>],
        lexical: bool,
    ) -> Self {
        compiled.check_caches(ic, call_ic);
        let lexical = if lexical { CALL_IC_LEXICAL } else { 0 };
        let needs_this_obj = if compiled.needs_this_obj { CALL_IC_NEEDS_THIS_OBJ } else { 0 };
        Self {
            code_id,
            frame_size: compiled.frame_size,
            params: compiled.params as u8,
            flags: lexical | needs_this_obj,
            entry: compiled.entry,
            ic_ptr: ic.as_ptr().cast(),
            call_ic_ptr: call_ic.as_ptr().cast(),
        }
    }

    pub const fn empty() -> Self {
        Self {
            code_id: u32::MAX,
            frame_size: 0,
            params: 0,
            flags: 0,
            entry: std::ptr::null(),
            ic_ptr: std::ptr::null(),
            call_ic_ptr: std::ptr::null(),
        }
    }
}

/// 4-way polymorphic direct-call inline-cache bucket per feedback slot (`#[repr(C)]`, 128 bytes = 1 cache line).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct CallIcSlot {
    pub entries: [CallIc; CALL_IC_WAYS],
}

const _: () = assert!(std::mem::size_of::<CallIcSlot>() == 128);

impl Default for CallIcSlot {
    fn default() -> Self {
        Self::empty()
    }
}

impl CallIcSlot {
    pub const fn empty() -> Self {
        Self { entries: [CallIc::empty(); CALL_IC_WAYS] }
    }

    /// Inserts or updates `entry` in this 4-way bucket (updates matching `code_id`, fills first empty,
    /// or rotates 0..3 so polymorphic call sites stabilize without thrashing).
    #[inline]
    pub fn insert(&mut self, entry: CallIc) {
        for e in &mut self.entries {
            if e.entry.is_null() || e.code_id == entry.code_id {
                *e = entry;
                return;
            }
        }
        self.entries[3] = self.entries[2];
        self.entries[2] = self.entries[1];
        self.entries[1] = self.entries[0];
        self.entries[0] = entry;
    }
}

/// Metadata for a compiled function residing in a [`JitArena`].
#[derive(Clone, Debug)]
pub struct CompiledFn {
    /// Where [`execute`] enters it: with the instructions that note the stack pointer.
    pub(crate) code: mem::Code,
    /// Where compiled code enters it, after those.
    pub(crate) entry: *const u8,
    /// How many cache slots of each kind its instructions name.
    pub(crate) feedback: usize,
    /// Byte offset from `entry` for each bytecode `pc` (`u32::MAX` if not an OSR entry).
    pub(crate) pc_offsets: Box<[u32]>,
    /// True if this function is eligible for fast direct JIT-to-JIT calls.
    pub fast_callable: bool,
    /// True if it has a `finally`, which also runs when a stop unwinds the function. The host does that, so compiled code
    /// calls such a function through it.
    pub has_finally: bool,
    /// True if callee is sloppy and accesses `this` (fast call requires `this` to be an object).
    pub needs_this_obj: bool,
    pub params: u16,
    pub frame_size: u16,
}

impl CompiledFn {
    /// Machine code reads its caches without a look at their length: this is it.
    #[inline]
    fn check_caches(&self, ic: &[Cell<PropIcSlot>], call_ic: &[Cell<CallIcSlot>]) {
        assert!(ic.len() >= self.feedback && call_ic.len() >= self.feedback, "too few cache slots");
    }

    /// Returns true if `pc` has a valid compiled code offset (suitable for OSR entry).
    #[inline]
    pub fn has_pc_entry(&self, pc: usize) -> bool {
        self.pc_offsets.get(pc).is_some_and(|&off| off != u32::MAX)
    }

    /// Byte offset from `pc = 0` for bytecode `pc`, if compiled.
    #[inline]
    pub fn pc_offset(&self, pc: usize) -> Option<u32> {
        self.pc_offsets.get(pc).copied().filter(|&off| off != u32::MAX)
    }
}

/// Outcome of executing a [`CompiledFn`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JitExit {
    /// Function executed `Return` / `ReturnUndefined` with raw NaN-boxed value `bits`.
    Return(u64),
    /// An exception was thrown at bytecode `pc` (pending value is in the store).
    Throw { pc: u32 },
    /// Execution was interrupted (watchdog or loop iteration limit) at bytecode `pc`.
    Interrupted { pc: u32 },
    /// JIT bailed out cleanly; interpreter should resume execution at bytecode `pc`.
    Bailout { pc: u32 },
    /// The host stopped the run.
    Stopped,
}

/// Runtime context shared between `sg-jit` ARM64 code and `extern "C"` slow-path trampolines.
#[repr(C)]
pub struct JitCtx {
    pub regs_base: *mut u64,
    pub regs_len: usize,
    pub host: *const c_void,
    pub helpers: *const JitHelpers,
    pub ic_ptr: *const PropIcSlot,
    pub call_ic_ptr: *const CallIcSlot,
    pub loaded_id: u32,
    /// Non-zero when the current frame was invoked via `new` (`construct == true`).
    pub constructing: u32,
    pub fuel: u32,
    /// Packed `SCRIPT` function tag for the active realm (`(active_realm << 2) | SCRIPT`),
    /// checked by direct `CallIc` fast paths so shared `Loaded` functions stay realm-isolated.
    pub expected_fn_tag: u32,
    pub depth: u32,
    /// The depth from which compiled code asks the host to make a call, for the number of frames or the native stack.
    pub depth_limit: u32,
    /// `depth` when `execute` entered: the frames above it were called straight from compiled code.
    pub entry_depth: u32,
    /// The stack pointer when `execute` entered. The machine code writes it.
    pub entry_sp: u64,
    pub remaining: u64,
    /// What `remaining` is for a frame that begins: `u64::MAX` without a limit.
    pub loop_limit: u64,
    pub refuels: u64,
    pub calls: u64,
    pub nursery_start: u64,
    pub nursery_end: u64,
    /// The active realm's `String.prototype`. Right for the whole of one `execute`: machine code calls directly only
    /// functions of the active realm, and a collection that moves it is followed by `sync_after_gc`.
    pub string_proto: u64,
    pub exit_kind: u32,
    pub exit_pc: u32,
    pub return_value: u64,
    pub frame_base: u32,
    pub frame_top: u32,
    /// The payload of the panic of `EXIT_PANIC`. Machine code does not touch it.
    pub panic: Option<Box<dyn std::any::Any + Send>>,
}

/// Vtable of `extern "C"` helper trampolines called by generated ARM64 code on slow paths.
#[repr(C)]
pub struct JitHelpers {
    pub refuel: extern "C" fn(*mut JitCtx, u32) -> u32,
    pub exec_op: extern "C" fn(*mut JitCtx, u32) -> u32,
    pub get_prop_slow: extern "C" fn(*mut JitCtx, u32, u32, u32, u32, u32) -> u32,
    pub set_prop_slow: extern "C" fn(*mut JitCtx, u32, u32, u32, u32, u32, u32) -> u32,
    pub get_elem_slow: extern "C" fn(*mut JitCtx, u32, u32, u32, u32, u32) -> u32,
    pub set_elem_slow: extern "C" fn(*mut JitCtx, u32, u32, u32, u32, u32, u32) -> u32,
    pub get_typed_elem: extern "C" fn(*mut JitCtx, u32, u32, u32) -> u32,
    pub set_typed_elem: extern "C" fn(*mut JitCtx, u32, u32, u32) -> u32,
    pub load_global: extern "C" fn(*mut JitCtx, u32, u32, u32, u32) -> u32,
    pub store_global: extern "C" fn(*mut JitCtx, u32, u32, u32, u32) -> u32,
    /// 0, or `EXIT_PANIC`; so do `store_env` and `write_barrier`.
    pub load_env: extern "C" fn(*mut JitCtx, u32, u32, u32, u32) -> u32,
    pub store_env: extern "C" fn(*mut JitCtx, u32, u32, u32, u32) -> u32,
    pub call_op: extern "C" fn(*mut JitCtx, u32, u32, u32, u32, u32) -> u32,
    pub call_getter: extern "C" fn(*mut JitCtx, u32, u32, u32, u64) -> u32,
    pub call_setter: extern "C" fn(*mut JitCtx, u32, u32, u32, u64) -> u32,
    pub define_prop_slow: extern "C" fn(*mut JitCtx, u32, u32, u32, u32, u32) -> u32,
    pub new_object: extern "C" fn(*mut JitCtx, u32, u32) -> u32,
    pub new_array: extern "C" fn(*mut JitCtx, u32, u32) -> u32,
    pub catch_throw: extern "C" fn(*mut JitCtx) -> u64,
    /// The atom's bits, or 0 to leave the frame.
    pub load_const_atom: extern "C" fn(*mut JitCtx, u32) -> u64,
    pub write_barrier: extern "C" fn(*mut JitCtx, u64, u32, u64) -> u32,
    /// 0 or 1, or 2 to leave the frame.
    pub truthy: extern "C" fn(*mut JitCtx, u64) -> u32,
    pub cmp_slow: extern "C" fn(*mut JitCtx, u32) -> u32,
    pub for_in_next: extern "C" fn(*mut JitCtx, u32, u32, u32) -> u32,
    pub iterator_step: extern "C" fn(*mut JitCtx, u32, u32, u32, u32) -> u32,
}

/// What `sg-vm::Vm<S>` does for compiled code, without `unsafe` of its own.
///
/// The caller keeps, in each method:
/// - what it writes to registers, and the bits it returns as a value, are values of the store that this `execute` runs on;
/// - a cache entry it fills is true of that store: its shapes, slots and functions exist, and entries go when they do;
/// - [`JitHost::jit_catch_throw`] answers 0, or the [`CompiledFn::pc_offset`] of an instruction of that same function,
///   plus 1: machine code goes on there;
/// - [`JitHost::jit_nursery_range`] is the nursery as it is now;
/// - [`JitHost::jit_string_proto`] is the active realm's `String.prototype`, or undefined.
pub trait JitHost {
    /// Refuels execution (interrupt check). Returns `0` to continue or `EXIT_INTERRUPTED`.
    fn jit_refuel(&self) -> u32;
    /// Syncs `store.set_top(top)` and executes the single bytecode instruction that `frame` is at.
    /// Returns `0` on success, `EXIT_THROW`, `EXIT_INTERRUPTED`, or `EXIT_STOPPED`, as every helper with a status.
    fn jit_exec_op(&self, frame: JitFrame<'_>) -> u32;
    /// Slow path for `GetProp`: performs full lookup and populates `Loaded.ic[fb]`.
    fn jit_get_prop_slow(&self, frame: JitFrame<'_>, d: u8, o: u8, name: u16, fb: u16) -> u32;
    /// Slow path for `SetProp` / `SetPropStrict`: performs full assign and populates `Loaded.ic[fb]`.
    #[allow(clippy::too_many_arguments)]
    fn jit_set_prop_slow(
        &self,
        frame: JitFrame<'_>,
        o: u8,
        name: u16,
        a: u8,
        fb: u16,
        strict: bool,
    ) -> u32;
    /// Slow path for `GetElem`.
    #[allow(clippy::too_many_arguments)]
    fn jit_get_elem_slow(&self, frame: JitFrame<'_>, d: u8, o: u8, k: u8, fb: u16) -> u32;
    /// Slow path for `SetElem` / `SetElemStrict`.
    #[allow(clippy::too_many_arguments)]
    fn jit_set_elem_slow(
        &self,
        frame: JitFrame<'_>,
        o: u8,
        k: u8,
        a: u8,
        fb: u16,
        strict: bool,
    ) -> u32;
    /// Executes `LoadGlobal` / `LoadGlobalOrUndefined`.
    fn jit_load_global(&self, frame: JitFrame<'_>, d: u8, name: u16, or_undef: bool) -> u32;
    /// Executes `StoreGlobal` / `StoreGlobalStrict`.
    fn jit_store_global(&self, frame: JitFrame<'_>, name: u16, a: u8, strict: bool) -> u32;
    /// Executes `LoadEnv`.
    fn jit_load_env(&self, base: u32, d: u8, env: u8, depth: u8, slot: u16);
    /// Executes `StoreEnv`.
    fn jit_store_env(&self, base: u32, env: u8, depth: u8, slot: u16, a: u8);
    /// `r[d] = r[o][r[k]]` for `IC_ELEM_TYPED`, where the key is an int32 that is not negative. `false`, and nothing is
    /// done, where the slow path has to see to it. Runs no code of the program and does not collect.
    fn jit_get_typed_elem(&self, base: u32, d: u8, o: u8, k: u8) -> bool;
    /// `r[o][r[k]] = r[a]`, as [`JitHost::jit_get_typed_elem`]. `false` also for a value whose conversion runs code.
    fn jit_set_typed_elem(&self, base: u32, o: u8, k: u8, a: u8) -> bool;
    /// Slow path for `Call` (`kind=0`), `Construct` (`kind=1`), `ConstructAs` (`kind=2`).
    /// Also populates `CallIc[fb]` when the callee is a fast-callable compiled script function.
    #[allow(clippy::too_many_arguments)]
    fn jit_call_op(&self, frame: JitFrame<'_>, d: u8, w: u8, argc: u8, fb: u16, kind: u8) -> u32;
    /// Fast path for `IC_PROTO_GETTER`: invokes cached accessor `getter_bits` with `this = r[o]`, storing into `r[d]`.
    #[allow(clippy::too_many_arguments)]
    fn jit_call_getter(&self, frame: JitFrame<'_>, d: u8, o: u8, getter_bits: u64) -> u32;
    /// Fast path for `IC_PROTO_SETTER`: invokes cached accessor `setter_bits` with `this = r[o]`, arg `r[a]`.
    #[allow(clippy::too_many_arguments)]
    fn jit_call_setter(&self, frame: JitFrame<'_>, o: u8, a: u8, setter_bits: u64) -> u32;
    /// Slow path for `DefineProp`: defines own data property and populates `Loaded.ic[fb]`.
    #[allow(clippy::too_many_arguments)]
    fn jit_define_prop_slow(&self, frame: JitFrame<'_>, o: u8, name: u16, a: u8, fb: u16) -> u32;
    /// Fast path for `Op::NewObject`: allocates a plain `{}` in the active realm and stores into `r[d]`.
    fn jit_new_object(&self, base: u32, top: u32, d: u8) -> u32;
    /// Fast path for `Op::NewArray`: allocates an empty `[]` in the active realm and stores into `r[d]`.
    fn jit_new_array(&self, base: u32, top: u32, d: u8) -> u32;
    /// Checks `loaded_id`'s exception handlers for `exit_pc`. If caught, stores the pending thrown value
    /// into the handler's register and returns `pc_offset(handler.target) + 1`; otherwise returns `0`.
    fn jit_catch_throw(&self, loaded_id: u32, exit_pc: u32, base: u32, top: u32) -> u64;
    /// Returns raw bits of interned constant `k` (String or BigInt atom) in `loaded_id`.
    fn jit_load_const_atom(&self, loaded_id: u32, k: u16) -> u64;
    /// Runs the generational GC write barrier for an old-to-young store performed by JIT code.
    fn jit_write_barrier(&self, obj_bits: u64, slot: u32, val_bits: u64);
    /// Evaluates JS `ToBoolean(val)` for non-trivial values (strings, BigInts, HtmlDda objects).
    fn jit_truthy(&self, val_bits: u64) -> bool;
    /// Slow path for comparison/equality ops: returns `0` = false, `1` = true, `2` (throw), `3` (interrupted), `4` (stopped).
    fn jit_cmp_slow(&self, frame: JitFrame<'_>) -> u32;
    /// Advances a `for-in` iterator; writes next key to `r[d]` and returns `0`, or `1` (done), `2` (throw), `3` (interrupted), `4` (stopped).
    fn jit_for_in_next(&self, frame: JitFrame<'_>, d: u8, a: u8) -> u32;
    /// Advances a `for-of` iterator; writes next value to `r[d]` and returns `0`, or `1` (done), `2` (throw), `3` (interrupted), `4` (stopped).
    fn jit_iterator_step(&self, frame: JitFrame<'_>, d: u8, i: u8, n: u8) -> u32;
    /// Returns current active nursery `[start, end)` after any helper that may have triggered GC,
    /// and synchronizes any VM-wide inline-cache epochs if shapes were swept.
    fn jit_nursery_range(&self) -> (u64, u64);
    /// The active realm's `String.prototype`, as value bits.
    fn jit_string_proto(&self) -> u64 {
        Value::undefined().bits()
    }
}

/// Compiles `func` into ARM64 machine code inside `arena`, returning `None` if the function
/// is ineligible (e.g. generator/async/direct-eval/too large), on unsupported targets, or when `arena` has no room left.
///
/// The caller keeps: `func` has passed [`sg_bytecode::verify`]. Machine code takes the numbers of registers, constants,
/// cache slots and jump targets in it as they are.
pub fn compile_function(arena: &mut JitArena, func: &Function) -> Option<CompiledFn> {
    compile::compile_function(arena, func)
}

/// Executes `compiled` starting at `entry_pc` (`0` for function entry, or a loop target for OSR).
///
/// All raw pointers stay within the stack lifetime of this call, `compiled` keeps its code mapped, and the lengths that
/// machine code relies on are checked here, once.
///
/// The caller keeps:
/// - `compiled`, `ic` and `call_ic` are those of the function `loaded_id`, and what the caches hold is true of the store
///   that `host` and `registers` belong to;
/// - the registers hold values of that store, and `nursery_range` is its nursery;
/// - `top` is not below the end of the frame, `base` and the function's frame size: what is above `top` can be written over.
///
/// `depth` is how many frames are under this one, `stack_limit` the address on the native stack below which compiled
/// code no longer calls compiled code itself but asks the host.
///
/// A panic of `host` goes on from here, after the machine code has left in the ordinary way.
#[allow(clippy::too_many_arguments)]
pub fn execute<H: JitHost>(
    compiled: &CompiledFn,
    host: &H,
    registers: &[Cell<Value>],
    ic: &[Cell<PropIcSlot>],
    call_ic: &[Cell<CallIcSlot>],
    loaded_id: u32,
    entry_pc: u32,
    base: u32,
    top: u32,
    constructing: bool,
    fuel: &mut u32,
    refuels: &mut u64,
    calls: &mut u64,
    loop_limit: u64,
    remaining: &mut u64,
    nursery_range: (u64, u64),
    depth: u32,
    stack_limit: usize,
    expected_fn_tag: u32,
) -> JitExit {
    let Some(&byte_off) = compiled.pc_offsets.get(entry_pc as usize) else {
        return JitExit::Bailout { pc: entry_pc };
    };
    if byte_off == u32::MAX {
        return JitExit::Bailout { pc: entry_pc };
    }
    // Registers have 8-bit numbers from `base`, or are below the end of the frame. A direct call checks its own frame.
    let end = base as usize + usize::from(compiled.frame_size).max(sg_bytecode::NEAR);
    assert!(end <= registers.len() && top as usize <= registers.len(), "a frame outside the registers");
    compiled.check_caches(ic, call_ic);
    const { assert!(std::mem::size_of::<Cell<Value>>() == 8) };
    const { assert!(std::mem::size_of::<Cell<PropIcSlot>>() == std::mem::size_of::<PropIcSlot>()) };
    const { assert!(std::mem::size_of::<Cell<CallIcSlot>>() == std::mem::size_of::<CallIcSlot>()) };

    let helpers = trampolines::make_helpers::<H>();
    let mut ctx = JitCtx {
        regs_base: registers.as_ptr().cast_mut().cast::<u64>(),
        regs_len: registers.len(),
        host: (host as *const H).cast::<c_void>(),
        helpers: &helpers,
        ic_ptr: ic.as_ptr().cast::<PropIcSlot>(),
        call_ic_ptr: call_ic.as_ptr().cast::<CallIcSlot>(),
        loaded_id,
        fuel: *fuel,
        depth,
        depth_limit: frames::depth_limit(depth, stack_limit),
        entry_depth: depth,
        entry_sp: 0,
        remaining: *remaining,
        loop_limit,
        refuels: 0,
        calls: 0,
        nursery_start: nursery_range.0,
        nursery_end: nursery_range.1,
        string_proto: host.jit_string_proto(),
        exit_kind: EXIT_RETURN,
        exit_pc: 0,
        return_value: Value::undefined().bits(),
        frame_base: base,
        frame_top: top,
        constructing: u32::from(constructing),
        expected_fn_tag,
        panic: None,
    };

    // Entry signature: extern "C" fn(ctx: *mut JitCtx, entry_off_bytes: u64) -> u32
    // SAFETY: `compiled.code` was emitted by `compile::compile_function` into `JitArena` memory that it keeps mapped,
    // following AAPCS64, with prologue saving x19-x28/fp/lr and dispatching to `entry + entry_off_bytes`
    // (which is a verified instruction boundary within the same function).
    let status = unsafe {
        let f: extern "C" fn(*mut JitCtx, u64) -> u32 = std::mem::transmute(compiled.code.start());
        f(&mut ctx, u64::from(byte_off))
    };

    *fuel = ctx.fuel;
    *refuels += ctx.refuels;
    *calls += ctx.calls;
    *remaining = ctx.remaining;

    // The machine code is off the stack and the caller has its counts: from here the panic unwinds Rust frames only.
    // It does not run the panic hook a second time.
    if let Some(payload) = ctx.panic {
        std::panic::resume_unwind(payload);
    }

    match status {
        EXIT_RETURN => JitExit::Return(ctx.return_value),
        EXIT_THROW => JitExit::Throw { pc: ctx.exit_pc },
        EXIT_INTERRUPTED => JitExit::Interrupted { pc: ctx.exit_pc },
        EXIT_BAILOUT => JitExit::Bailout { pc: ctx.exit_pc },
        _ => JitExit::Stopped,
    }
}
