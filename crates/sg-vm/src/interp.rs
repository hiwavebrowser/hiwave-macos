//! The loop, frames, calls and exceptions.
//!
//! The rule for everything here: a value read from a register is not used after a call that may collect. It is read
//! again.
//!
//! A call from JavaScript to JavaScript pushes a frame record and stays in the loop. Native code that calls back in
//! starts another run of the loop, which ends when its own first frame returns; only that uses the native stack.
use crate::async_fn::async_resume;
use crate::attached::Attached;
use crate::convert::{string_to_number, to_int32, with_number_text};
use crate::embed::RealmGuard;
use crate::host::{Around, Collate, Host, Retag};
use crate::jobs::{Promises, Resume};
use crate::numeric::Operator;
pub(crate) use crate::registers::intrinsic;
use crate::scope::{Args, Local, Scope};
use crate::store::{names, Attrs, CallIcSlot, Callable, Class, ErrorKind, Key, Kind, OutOfMemory, PropIcSlot, Store, Word};
use sg_bytecode::{verify, Const, Function, Imm, Op, VerifyError, NEAR};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

mod eval;
mod ic;
mod jit_host;
mod keyed_ways;
mod module;
mod noted;
mod origin;
mod realm;
mod template;
mod trace;
mod with;
use realm::sync_realm;
pub use module::{LoadedModule, ModuleId};
pub use origin::{ScriptOrigin, ThrowFrame, ThrowSite};
pub(crate) use origin::{ActiveCall, OriginGuard};
pub(crate) use trace::{Bridge, Site, Step};

/// Back-edges and calls between two looks at the interrupt word.
pub const FUEL: u32 = 4096;
/// Frames in one run of the loop before a call is a `RangeError`.
const MAX_FRAMES: usize = 10_000;
/// Registers kept free above every frame, for what the runtime roots while it works and for building the
/// `RangeError` when the stack is full.
pub(crate) const RESERVE: usize = 64;
/// Native stack a run of the loop may start in, until the host says how much its thread has.
const NATIVE_STACK: usize = 1 << 20;

/// Why a run ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
    /// An exception; the value is the store's pending one.
    Throw,
    /// The interrupt word named this turn. Nothing in the program can catch it.
    Interrupted,
    /// The program needs something not built yet.
    Unsupported(&'static str),
}

/// The operand types an instruction has seen, as bits. Two int32s with an int32 result leave nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen(pub u8);
impl Seen {
    pub const DOUBLE: u8 = 1;
    pub const STRING: u8 = 2;
    pub const OTHER: u8 = 4;
}

/// Work done, for the benchmarks. `ops` only in a counting run; `units` always: one for each back-edge and call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub units: u64,
    pub calls: u64,
    pub ops: Vec<u64>,
}

/// Back-edges / calls before a function tiers up to the ARM64 JIT.
const JIT_TIER_THRESHOLD: u32 = 8;

pub(crate) struct Loaded {
    pub(crate) f: Rc<Function>,
    /// Numbers of the nested functions.
    nested: Vec<u32>,
    consts: Vec<Loadable>,
    feedback: Vec<Cell<u8>>,
    /// 4-way polymorphic inline-cache buckets indexed by feedback slot (`0..f.feedback`),
    /// allocated lazily on first property/element IC write or JIT compilation.
    pub(crate) ic: OnceCell<Box<[Cell<PropIcSlot>]>>,
    /// 4-way polymorphic direct-call inline-cache buckets indexed by feedback slot (`0..f.feedback`),
    /// allocated lazily on first direct-call IC write or JIT compilation.
    pub(crate) call_ic: OnceCell<Box<[Cell<CallIcSlot>]>>,
    /// Compiled ARM64 machine code (lazily populated once `hotness >= JIT_TIER_THRESHOLD`).
    pub(crate) compiled: OnceCell<Option<sg_jit::CompiledFn>>,
    /// Whether this function is currently tracked in `Vm::populated_ics`.
    pub(crate) ic_populated: Cell<bool>,
    /// `Store::shape_epoch()` when `ic` was last validated.
    ic_epoch: Cell<u64>,
    /// Hotness counter (calls + loop back-edges) used to trigger JIT compilation / OSR.
    pub(crate) hotness: Cell<u32>,
    /// The function's name, interned.
    pub(crate) name: u32,
    pub(crate) origin: ScriptOrigin,
    pub(crate) id: u32,
}

#[derive(Clone, Copy)]
struct Loadable {
    /// The interned string.
    atom: u32,
    /// The property it names.
    key: Key,
    /// The global with this name, for the constants an instruction uses as one.
    global: u32,
}

/// Loaded functions by number. One is never moved or dropped while the `Vm` lives, so a frame can keep a plain
/// reference to its function while native code loads more. Each block is twice the size of the one before, and a
/// call finds its function with one load from here and one from the block.
struct Functions {
    blocks: [OnceCell<Box<[OnceCell<Loaded>]>>; 27],
    len: Cell<u32>,
}

impl Functions {
    const FIRST: u64 = 64;

    fn new() -> Self {
        Functions { blocks: std::array::from_fn(|_| OnceCell::new()), len: Cell::new(0) }
    }

    /// The block a number is in and its place there.
    #[inline(always)]
    fn place(n: u32) -> (usize, usize) {
        let i = u64::from(n) + Self::FIRST;
        let block = (63 - i.leading_zeros() - Self::FIRST.trailing_zeros()) as usize;
        (block, (i - (Self::FIRST << block)) as usize)
    }

    fn push(&self, mut loaded: Loaded) -> Result<u32, OutOfMemory> {
        let n = self.len.get();
        loaded.id = n;
        let (block, at) = Self::place(n);
        let slots = self.blocks[block].get_or_init(|| (0..Self::FIRST << block).map(|_| OnceCell::new()).collect());
        slots[at].set(loaded).map_err(|_| OutOfMemory)?;
        self.len.set(n.checked_add(1).ok_or(OutOfMemory)?);
        Ok(n)
    }

    #[inline(always)]
    fn get(&self, n: u32) -> &Loaded {
        let (block, at) = Self::place(n);
        self.blocks[block].get().and_then(|slots| slots[at].get()).expect("a loaded function")
    }

    fn iter(&self) -> impl Iterator<Item = &Loaded> {
        (0..self.len.get()).map(|n| self.get(n))
    }
}

/// A frame that goes on: a generator's, or one that compiled code left.
#[derive(Clone, Copy)]
pub(crate) struct GoingOn {
    pc: u32,
    /// The loop rounds it has left, or `None` for a new count.
    remaining: Option<u64>,
    /// The refuels left to the `finally` blocks of a script that is being stopped.
    stop_grace: Option<u32>,
}

impl GoingOn {
    pub(crate) fn at(pc: u32) -> Self {
        GoingOn { pc, remaining: None, stop_grace: None }
    }
}

/// How often a script that is being stopped may refuel in its `finally` blocks.
const STOP_GRACE: u32 = 64;

/// A stop's allowance, shared by every run of the VM while the stop stands: a refuel costs [`STOP_REFUEL`] of these
/// units, a run that begins or an interrupt a `finally` block takes costs one. So the blocks get the work they got
/// before (`STOP_GRACE` refuels) or some hundreds of short calls, and a loop of either kind ends.
const STOP_UNITS: u32 = STOP_GRACE * STOP_REFUEL;
const STOP_REFUEL: u32 = 16;

pub(super) struct Frame<'a> {
    pub(super) remaining: u64,
    pub(super) at: &'a Loaded,
    pub(super) pc: u32,
    pub(super) base: u32,
    pub(super) top: u32,
    pub(super) d: u8,
    pub(super) construct: bool,
    pub(super) realm: u16,
    pub(super) argc: u32,
}

/// Resets `Vm::stack` back to zero when the outermost host entry exits.
pub(crate) struct StackGuard<'a> {
    stack: &'a Cell<usize>,
    owned: bool,
}

impl Drop for StackGuard<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        if self.owned {
            self.stack.set(0);
        }
    }
}

/// Captures a stack trace on a VM-created `Error` at the throw site (`Vm::set_error_capture`).
pub type ErrorCapture<S> = for<'v> fn(&Scope<'v, S>, Local<'_>) -> Result<(), Halt>;

/// A function in native code. The arguments are the registers of the call window, so they are rooted; everything it
/// makes is rooted in `scope`, which ends when it returns.
pub type NativeFn<S> = for<'s, 'v> fn(&'s Scope<'v, S>, Args<'s>) -> Result<Local<'s>, Halt>;

struct Native<S: Store> {
    function: NativeFn<S>,
    /// The name it was made with, which its text shows whatever its `name` property holds later.
    name: Box<str>,
    constructor: bool,
    /// Its slot 0 is the function it stands for (a bound function).
    stands_for: bool,
}

pub struct Vm<S: Store> {
    pub store: S,
    #[cfg(debug_assertions)]
    pub(crate) owner: u64,
    /// What the program printed.
    output: RefCell<Vec<String>>,
    units: Cell<u64>,
    calls: Cell<u64>,
    ops: Box<[Cell<u64>]>,
    counting: Cell<bool>,
    /// What is left of a stop's allowance, in units ([`STOP_UNITS`]), once a run has begun to unwind for a stop: one amount for
    /// every run of this VM until the stop is withdrawn, so a run started from a `finally` block draws on it too.
    /// `None` while no stop is being unwound.
    stop_left: Cell<Option<u32>>,
    /// Whether the embedder's own code (an origin with no `withheld`) is kept from `Function.prototype.caller` and
    /// `.arguments`: see [`Vm::set_host_code_private`].
    host_code_private: Cell<bool>,
    natives: RefCell<Vec<Native<S>>>,
    functions: Functions,
    interrupt: Option<(Arc<AtomicU64>, u64)>,
    loop_limit: u64,
    /// What native code may spend before it looks at the interrupt word.
    pub(crate) fuel: Cell<u32>,
    /// Where `+` puts two texts together: empty between two uses, and never held across a call.
    pub(crate) joined: Cell<Vec<u16>>,
    /// Open scopes; only the innermost may root.
    pub(crate) scopes: Cell<u32>,
    /// How many private names classes have been given.
    pub(crate) private_names: Cell<u32>,
    /// What the hotness of a function starts from.
    jit_head_start: Cell<u32>,
    jit_helper_calls: Cell<u64>,
    jit_windows: Cell<u64>,
    /// The compiled frames whose helpers run now.
    jit_frames: sg_jit::LiveFrames<origin::Under>,
    /// The native stack's address where the outermost run began.
    stack: Cell<usize>,
    /// How far below it native code may still call back in.
    pub(crate) native_stack: usize,
    /// The native number of `Function.prototype[@@hasInstance]`, which `instanceof` need not call to know its answer.
    pub(crate) has_instance: Cell<u32>,
    /// The native number of `Function.prototype.call`, dispatched in-place from `dispatch_window` without native frame overhead.
    pub(crate) fn_call: Cell<u32>,
    /// Native numbers of `Function.prototype.bind` bound functions (constructor and non-constructor) for zero-copy dispatch.
    pub(crate) fn_bound_ctor: Cell<u32>,
    pub(crate) fn_bound_plain: Cell<u32>,
    pub(crate) proxy_apply: OnceCell<u32>,
    pub(crate) proxy_construct: OnceCell<u32>,
    pub(crate) around: Around,
    modules: RefCell<module::Modules>,
    pub(crate) promises: Cell<Promises<S>>,
    /// Where the next run of the loop starts, when it goes on with a frame that is in place.
    pub(crate) resuming: Cell<Option<GoingOn>>,
    pub(crate) resume: Cell<Resume<S>>,
    pub(crate) error_capture: Cell<Option<ErrorCapture<S>>>,
    pub(crate) dynamic_import: Cell<Option<crate::embed::DynamicImport<S>>>,
    pub(crate) dynamic_import_with: Cell<Option<crate::embed::DynamicImportWith<S>>>,
    pub(crate) module_stop: Cell<Option<fn(&Vm<S>) -> bool>>,
    pub(crate) running_jobs: Cell<bool>,
    pub(crate) attached: Attached,
    pub(crate) origin: origin::OriginState,
    /// Pinned `typeof` result strings (indexed by `type_of_index`), lazily populated on first use.
    typeof_strings: [Cell<u32>; 8],
    /// Pinned 1-unit ASCII strings (`0..128`), lazily populated on first `s[i]` read.
    pub(crate) ascii_strings: [Cell<u32>; 128],
    /// W^X executable code arena owned by this VM.
    jit: RefCell<sg_jit::JitArena>,
    /// Runtime kill switch for the ARM64 JIT (`HIWAVE_JS_JIT=0` disables).
    jit_enabled: Cell<bool>,
    /// Last `Store::shape_epoch()` synced across populated `Loaded.ic` tables.
    ic_epoch: Cell<u64>,
    /// IDs of `Loaded` functions whose `ic` currently holds at least one entry, so
    /// `clear_all_ics` only clears populated functions instead of scanning all loaded code.
    populated_ics: RefCell<Vec<u32>>,
    /// What `o[k]` with a string key found, by shape and atom, for every place at once.
    keyed_ways: keyed_ways::KeyedWays,
    /// Per-realm tagged template object indices in `intrinsic::TEMPLATES`, keyed by
    /// `(realm_id, loaded_id, template_place)` so shared `Loaded` functions stay realm-isolated.
    pub(crate) templates: RefCell<std::collections::HashMap<(u32, u32, usize), u32>>,
}

impl<S: Store> Vm<S> {
    /// A realm with its prototypes and the global object, and no library but `print`.
    pub fn new(store: S) -> Result<Self, OutOfMemory> {
        let vm = Vm {
            store,
            #[cfg(debug_assertions)]
            owner: crate::embed::next_owner(),
            output: RefCell::new(Vec::new()),
            units: Cell::new(0),
            calls: Cell::new(0),
            ops: (0..Op::NAMES.len()).map(|_| Cell::new(0)).collect(),
            counting: Cell::new(false),
            stop_left: Cell::new(None),
            host_code_private: Cell::new(false),
            natives: RefCell::new(Vec::new()),
            functions: Functions::new(),
            interrupt: None,
            loop_limit: u64::MAX,
            fuel: Cell::new(FUEL),
            joined: Cell::default(),
            scopes: Cell::new(0),
            private_names: Cell::new(0),
            jit_head_start: Cell::new(0),
            jit_helper_calls: Cell::new(0),
            jit_windows: Cell::new(0),
            jit_frames: sg_jit::LiveFrames::default(),
            stack: Cell::new(0),
            native_stack: NATIVE_STACK,
            has_instance: Cell::new(u32::MAX),
            fn_call: Cell::new(u32::MAX),
            fn_bound_ctor: Cell::new(u32::MAX),
            fn_bound_plain: Cell::new(u32::MAX),
            proxy_apply: OnceCell::new(),
            proxy_construct: OnceCell::new(),
            around: Around::default(),
            modules: RefCell::new(module::Modules::new()),
            promises: Cell::new(Promises::missing()),
            resuming: Cell::new(None),
            resume: Cell::new(async_resume::<S>),
            error_capture: Cell::new(None),
            dynamic_import: Cell::new(None),
            dynamic_import_with: Cell::new(None),
            module_stop: Cell::new(None),
            running_jobs: Cell::new(false),
            attached: Attached::default(),
            origin: origin::OriginState::default(),
            typeof_strings: std::array::from_fn(|_| Cell::new(u32::MAX)),
            ascii_strings: std::array::from_fn(|_| Cell::new(u32::MAX)),
            jit: RefCell::new(sg_jit::JitArena::new()),
            jit_enabled: Cell::new(sg_jit::jit_enabled_by_env()),
            ic_epoch: Cell::new(0),
            populated_ics: RefCell::new(Vec::new()),
            keyed_ways: keyed_ways::KeyedWays::new(),
            templates: RefCell::new(std::collections::HashMap::new()),
        };
        vm.init_realm(0, true).map_err(|_| OutOfMemory)?;
        Ok(vm)
    }

    /// Stops the program soon after `word` holds `turn` or `u64::MAX`. The same protocol as the Boa fork's.
    pub fn set_interrupt(&mut self, word: Arc<AtomicU64>, turn: u64) {
        self.interrupt = Some((word, turn));
    }

    /// Remove the old view's interrupt word, including a pending stop-all.
    pub fn clear_interrupt(&mut self) {
        self.interrupt = None;
    }

    /// Limit completed loop back-edges in each script invocation, independently of
    /// the interrupt polling interval. Native re-entry gets a new invocation too.
    pub fn set_loop_iteration_limit(&mut self, limit: u64) {
        self.loop_limit = limit;
    }

    /// How much of the thread's stack calls from native code back into the program may use, counted from where
    /// [`Vm::run`] is first called. Past it such a call is a `RangeError`. The host leaves room for what runs on top.
    pub fn set_native_stack(&mut self, bytes: usize) {
        self.native_stack = bytes;
    }

    /// What the clock and the time zone are asked of. Without one, a program that asks stops as unsupported.
    pub fn set_host(&mut self, host: Box<dyn Host>) {
        self.around.host = Some(host);
        self.zone_changed();
    }

    /// Says who knows the order of texts in a language. Without it a program that needs that stops.
    pub fn set_collate(&self, collate: Collate) {
        self.around.collate.set(Some(collate));
    }

    /// Supply UTF-16 segmentation from the host's locale data.
    pub fn set_segment(&self, segment: crate::Segment) {
        self.around.segment.set(Some(segment));
    }

    /// Installs the English sort provider for comparisons with options.
    pub fn set_sort_compare(&self, compare: crate::SortCompare) {
        self.around.sort_compare.set(Some(compare));
    }

    /// Says who knows the forms of language tags. Without it a program that needs one stops.
    pub fn set_retag(&self, retag: Retag) {
        self.around.retag.set(Some(retag));
    }

    /// Supplies Unicode normalization (`NFC`/`NFD`/`NFKC`/`NFKD`) from ICU4X data.
    pub fn set_normalize(&self, normalize: crate::Normalize) {
        self.around.normalize.set(Some(normalize));
    }

    /// The host calls this when the system's time zone has changed.
    pub fn zone_changed(&self) {
        self.around.forget();
    }

    /// Verifies `main` and everything in it, makes its constants and returns its number. `Err(None)` is out of memory.
    pub fn load(&self, main: &Rc<Function>) -> Result<u32, Option<VerifyError>> {
        self.load_with_origin(main, ScriptOrigin::default())
    }

    /// As [`Vm::load`], attaching `origin` to `main` and every nested function compiled within it.
    pub fn load_with_origin(&self, main: &Rc<Function>, origin: ScriptOrigin) -> Result<u32, Option<VerifyError>> {
        verify(main).map_err(Some)?;
        self.add(main, &origin).map_err(|_| None)
    }

    fn add(&self, f: &Rc<Function>, origin: &ScriptOrigin) -> Result<u32, OutOfMemory> {
        let mut consts = Vec::new();
        for k in &f.consts {
            consts.push(match k {
                Const::Str(s) => {
                    let atom = self.store.intern(s)?;
                    self.store.pin_atom(atom);
                    Loadable { atom, key: Key::of_units(s, |_| Ok(atom))?, global: u32::MAX }
                }
                Const::BigInt(limbs) => Loadable { atom: self.store.keep_bigint(false, limbs)?, key: Key::Index(0), global: u32::MAX },
                Const::Double(_) => Loadable { atom: 0, key: Key::Index(0), global: u32::MAX },
            });
        }
        for op in &f.code {
            if let Op::LoadGlobal { name, .. }
            | Op::LoadGlobalOrUndefined { name, .. }
            | Op::StoreGlobal { name, .. }
            | Op::StoreGlobalStrict { name, .. }
            | Op::DeclareVar { name }
            | Op::StoreGlobalVar { name, .. }
            | Op::DeclareFunction { name, .. }
            | Op::CheckGlobalLex { name }
            | Op::CheckGlobalVar { name, .. }
            | Op::DeclareGlobalLex { name, .. }
            | Op::InitGlobalLex { name, .. }
            | Op::DeleteGlobal { name, .. } = *op
            {
                let k = &mut consts[usize::from(name)];
                k.global = self.store.global(k.atom);
            }
        }
        let name = self.store.intern(&utf16(&f.name))?;
        self.store.pin_atom(name);
        // One more where the function has places past its last slot: what they have seen, all in one.
        let shared = usize::from(f.feedback == sg_bytecode::SHARED_FEEDBACK);
        let feedback = (0..usize::from(f.feedback) + shared).map(|_| Cell::new(0)).collect();
        let nested = f.functions.iter().map(|g| self.add(g, origin)).collect::<Result<Vec<_>, _>>()?;
        self.functions.push(Loaded { f: f.clone(), nested, consts, feedback, ic: OnceCell::new(), call_ic: OnceCell::new(), compiled: OnceCell::new(), ic_populated: Cell::new(false), ic_epoch: Cell::new(self.store.shape_epoch()), hotness: Cell::new(self.jit_head_start.get()), name, origin: origin.clone(), id: 0 })
    }

    #[inline(always)]
    pub(crate) fn loaded(&self, number: u32) -> &Loaded {
        self.functions.get(number)
    }

    /// What slot `fb` of the function called `name` has seen.
    pub fn seen(&self, name: &str, fb: u16) -> Option<Seen> {
        let f = self.functions.iter().find(|l| l.f.name == name)?;
        f.feedback.get(usize::from(fb)).map(|c| Seen(c.get()))
    }

    /// How many inline-cache slots of the function called `name` hold an entry, for tests.
    pub fn ics_filled(&self, name: &str) -> Option<usize> {
        let f = self.functions.iter().find(|l| l.f.name == name)?;
        Some(f.ic.get().map_or(0, |ic| ic.iter().filter(|slot| slot.get().entries[0].kind != sg_jit::IC_EMPTY).count()))
    }

    /// How many calls compiled code has made through the VM and not straight into compiled code, for tests.
    pub fn jit_helper_calls(&self) -> u64 {
        self.jit_helper_calls.get()
    }

    /// How many calls from native code went straight into compiled code, for tests.
    pub fn jit_windows(&self) -> u64 {
        self.jit_windows.get()
    }

    pub fn output(&self) -> Vec<String> {
        self.output.borrow().clone()
    }

    pub fn counts(&self) -> Counts {
        Counts { units: self.units.get(), calls: self.calls.get(), ops: if self.counting.get() { self.ops.iter().map(Cell::get).collect() } else { Vec::new() } }
    }

    /// Enables or disables per-opcode instruction counting on this VM. Counting runs everything in the interpreter:
    /// compiled code has no opcodes to count.
    pub fn set_counting(&self, on: bool) {
        self.counting.set(on);
    }

    /// With `on`, a function of the embedder's own code (loaded with an origin whose `withheld` is `None`) is to
    /// `Function.prototype.caller` and `.arguments` what a built-in is: never given as a caller, and a `TypeError`
    /// when the two are read of it. An embedder whose own scripts call the page's sets it, so that a function of
    /// the page's sees only functions and arguments of the page's own. Off by default: a program run alone has one
    /// kind of code.
    pub fn set_host_code_private(&self, on: bool) {
        self.host_code_private.set(on);
    }

    /// Whether code `id` is the embedder's own and kept private ([`Vm::set_host_code_private`]).
    pub(crate) fn is_private_code(&self, id: u32) -> bool {
        self.host_code_private.get() && self.loaded(id).origin.withheld.is_none()
    }

    /// Runs loaded program `main`: its `this` is the global object. May be called re-entrantly from native code.
    pub fn run(&self, main: u32) -> Result<S::V, Halt> {
        if self.stack.get() != 0 {
            if self.too_deep() {
                return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
            }
            self.charge(1)?;
        }
        let registers = self.store.registers();
        let base = self.store.top();
        debug_assert!(base >= intrinsic::FLOOR);
        if base + 2 + RESERVE > registers.len() {
            return Err(Halt::Unsupported("a register stack this small"));
        }
        // `main` closes over nothing, so its callee register stays `undefined`: an environment chain ends there.
        registers[base].set(S::V::undefined());
        registers[base + 1].set(registers[intrinsic::GLOBAL].get());
        self.store.set_top(base + 2);
        let _stack_guard = self.enter_stack();
        let result = self.execute(self.loaded(main), None, base, 0, false);
        self.store.set_top(base);
        result
    }

    /// Remembers where the native stack was when the host first came in, resetting on outermost exit.
    #[inline(always)]
    pub(crate) fn enter_stack(&self) -> StackGuard<'_> {
        let owned = self.stack.get() == 0;
        if owned {
            self.stack.set(stack_address());
        }
        StackGuard { stack: &self.stack, owned }
    }

    /// As `run`, counting every instruction from now on.
    pub fn run_counting(&self, main: u32) -> Result<S::V, Halt> {
        self.counting.set(true);
        self.run(main)
    }

    /// Calls what is in the window at `base`: the callee, `this`, then `argc` arguments, all below the stack's top.
    pub(crate) fn call_window(&self, base: usize, argc: usize, construct: bool) -> Result<S::V, Halt> {
        self.call_window_from(base, argc, construct, Bridge::Unknown)
    }

    pub(crate) fn call_window_from(&self, base: usize, argc: usize, construct: bool, bridge: Bridge) -> Result<S::V, Halt> {
        let _stack_guard = self.enter_stack();
        self.dispatch_window(base, argc, construct, bridge, None)
    }

    fn dispatch_window(&self, mut base: usize, mut argc: usize, construct: bool, bridge: Bridge, mut site: Option<(&Loaded, u16)>) -> Result<S::V, Halt> {
        loop {
            if self.too_deep() {
                return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
            }
            // A call no instruction made: by native code, a conversion or an accessor. The loop it starts has a budget
            // of its own, so work made only of such calls would never come to the interrupt word.
            self.charge(1)?;
            let callee = self.store.registers()[base].get();
            match self.store.callable(callee) {
                Some(Callable::Script { code, this, realm }) => {
                    if let Some((at, fb)) = site {
                        self.try_populate_call_ic(at, fb, code, realm, this.is_some());
                    }
                    let _guard = RealmGuard::enter(&self.store, u32::from(realm));
                    return self.call_script_window(self.loaded(code), this, base, argc, construct, bridge);
                }
                Some(Callable::Native { code: n, realm }) => {
                    if !construct {
                        if n == self.fn_call.get() && argc >= 1 {
                            let target = self.store.registers()[base + 1].get();
                            if self.store.callable(target).is_some() {
                                base += 1;
                                argc -= 1;
                                site = None;
                                continue;
                            }
                        } else if n == self.fn_bound_ctor.get() || n == self.fn_bound_plain.get() {
                            let first_args = self.store.slot(callee, 2);
                            if first_args.is_undefined() {
                                let target = self.store.slot(callee, 0);
                                let bound_this = self.store.slot(callee, 1);
                                let registers = self.store.registers();
                                registers[base].set(target);
                                registers[base + 1].set(bound_this);
                                site = None;
                                continue;
                            }
                        }
                    }
                    return self.invoke_native(n, realm, base, argc, construct, None);
                }
                None => {
                    let what = if construct { "not a constructor" } else { "not a function" };
                    return Err(self.unworded(ErrorKind::Type, what));
                }
            }
        }
    }

    /// The lowest address the native stack may reach before [`Vm::too_deep`] says so. Every platform's stack grows down.
    fn stack_limit(&self) -> usize {
        self.stack.get().saturating_sub(self.native_stack)
    }

    /// Whether native code is as deep as it may call back in.
    pub(crate) fn too_deep(&self) -> bool {
        let origin = self.stack.get();
        origin != 0 && origin.abs_diff(stack_address()) > self.native_stack
    }

    pub(crate) fn execute(&self, entry: &Loaded, this: Option<S::V>, base: usize, argc: usize, construct: bool) -> Result<S::V, Halt> {
        self.execute_from(entry, this, base, argc, construct, Bridge::Unknown)
    }

    fn execute_from(&self, entry: &Loaded, this: Option<S::V>, base: usize, argc: usize, construct: bool, bridge: Bridge) -> Result<S::V, Halt> {
        let _realm_guard = RealmGuard::enter(&self.store, self.store.active_realm());
        let _call_guard = self.origin.enter_calls(base as u32, entry.id, argc as u32, construct, bridge == Bridge::Method);
        let result = match (self.counting.get(), self.loop_limit != u64::MAX) {
            (true, true) => self.interpret::<true, true>(entry, this, base, argc, construct, bridge),
            (true, false) => self.interpret::<true, false>(entry, this, base, argc, construct, bridge),
            (false, true) => self.interpret::<false, true>(entry, this, base, argc, construct, bridge),
            (false, false) => self.interpret::<false, false>(entry, this, base, argc, construct, bridge),
        };
        // Compiled code, and the call of a native method that calls back, take the stack themselves.
        if matches!((result, bridge), (Err(Halt::Throw), Bridge::Unknown)) && self.pending_needs_stack() {
            self.capture_pending_stack();
        }
        result
    }

    /// Runs native code `n` on the window at `window`. `callee_realm`: the realm of the function in the window's
    /// first register, as [`Store::callable`] gave it with `n`.
    /// `place`: the function of the interpreter that calls, by its number, and at which instruction. Any other caller has
    /// noted itself.
    fn invoke_native(&self, n: u32, callee_realm: u32, window: usize, argc: usize, construct: bool, place: Option<(u32, u32)>) -> Result<S::V, Halt> {
        let (function, constructor) = {
            let natives = self.natives.borrow();
            let native = &natives[n as usize];
            (native.function, native.constructor)
        };
        let _frame = place.map(|(id, pc)| self.origin.enter_interpreted(id, pc));
        if construct && !constructor {
            let halt = self.unworded(ErrorKind::Type, "not a constructor");
            if halt == Halt::Throw && self.pending_needs_stack() {
                self.capture_pending_stack();
            }
            return Err(halt);
        }
        let _guard = RealmGuard::enter(&self.store, callee_realm);
        let scope = Scope::open(self);
        match function(&scope, Args::new(window, argc, construct)) {
            Ok(result) => Ok(scope.peek(result)),
            Err(Halt::Throw) => {
                drop(scope);
                if self.pending_needs_stack() {
                    self.capture_pending_stack();
                }
                Err(Halt::Throw)
            }
            Err(halt) => Err(halt),
        }
    }

    /// The number of this native code for [`Store::new_native`], registering it the first time. A function made
    /// many times over (a bound function, a resolver) takes one entry.
    pub(crate) fn native(&self, function: NativeFn<S>, name: &str, constructor: bool, stands_for: bool) -> u32 {
        let mut natives = self.natives.borrow_mut();
        let same = |n: &Native<S>| n.function as usize == function as usize && n.constructor == constructor && n.stands_for == stands_for && *n.name == *name;
        let found = natives.iter().position(same);
        let at = found.unwrap_or_else(|| {
            natives.push(Native { function, name: name.into(), constructor, stands_for });
            natives.len() - 1
        });
        if stands_for {
            if constructor {
                self.fn_bound_ctor.set(at as u32);
            } else {
                self.fn_bound_plain.set(at as u32);
            }
        }
        at as u32
    }

    /// The name a function in native code was made with; `None` for a program's function.
    pub(crate) fn native_name(&self, value: S::V) -> Option<String> {
        match self.store.callable(value) {
            Some(Callable::Native { code: n, .. }) => Some(self.natives.borrow()[n as usize].name.to_string()),
            _ => None,
        }
    }

    /// The function a bound function stands for (`[[BoundTargetFunction]]`).
    pub(crate) fn stands_for(&self, value: S::V) -> Option<S::V> {
        match self.store.callable(value) {
            Some(Callable::Native { code: n, .. }) if self.natives.borrow()[n as usize].stands_for => Some(self.store.slot(value, 0)),
            _ => None,
        }
    }

    /// `IsConstructor`.
    pub(crate) fn is_constructor(&self, value: S::V) -> bool {
        match self.store.callable(value) {
            Some(Callable::Native { code: n, .. }) => self.natives.borrow()[n as usize].constructor,
            Some(Callable::Script { code, .. }) => {
                let flags = self.loaded(code).f.flags;
                !flags.arrow && !flags.method && !flags.generator && !flags.async_fn
            }
            None => false,
        }
    }

    /// A scope for native code that runs outside any call: the library uses one to build the realm's objects.
    pub fn scope(&self) -> Scope<'_, S> {
        Scope::open(self)
    }

    pub(crate) fn print_line(&self, line: String) {
        self.output.borrow_mut().push(line);
    }

    /// Takes `units` from the budget shared by everything that is not the loop's own count, and looks at the
    /// interrupt word when it runs out.
    pub(crate) fn charge(&self, units: u32) -> Result<(), Halt> {
        let fuel = self.fuel.get();
        if fuel > units {
            self.fuel.set(fuel - units);
            return Ok(());
        }
        self.fuel.set(FUEL);
        if self.stopped() {
            return Err(Halt::Interrupted);
        }
        Ok(())
    }

    /// Whether the interrupt word names this turn.
    pub(crate) fn stopped(&self) -> bool {
        stopped(self.interrupt.as_ref())
    }

    /// Readies the window at `from` to be `next`'s frame and returns the frame's end: `this`, then `undefined` in
    /// every register that is not an argument.
    #[inline(always)]
    pub(super) fn prepare(&self, next: &Loaded, this: Option<S::V>, from: usize, argc: usize, construct: bool, frames: usize) -> Result<usize, Halt> {
        let registers = self.store.registers();
        let f = &*next.f;
        let end = from + f.frame_size();
        if frames >= MAX_FRAMES || end.max(from + NEAR) + RESERVE > registers.len() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        if f.flags.class && !construct {
            return Err(self.unworded(ErrorKind::Type, "Class constructor cannot be invoked without 'new'"));
        }
        if construct {
            // `new.target` came in the window's `this` register, which is about to hold the new object.
            if f.flags.new_target {
                registers[intrinsic::SCRATCH].set(registers[from + 1].get());
            }
            if f.flags.derived {
                // The object comes from `super(...)`. The code reads a binding of its own, never this register.
                registers[from + 1].set(S::V::hole());
            } else {
                self.receiver(f, from, true)?;
            }
            // What fails before this leaves it to the handler of the interpreter's loop: no plain call looks here.
            self.origin.aside.set(None);
        } else if let Some(this) = this {
            registers[from + 1].set(this);
        } else if f.flags.this && !f.flags.strict && !registers[from + 1].get().is_object() {
            self.receiver(f, from, false)?;
        }
        // Made while every argument is still there: the ones past the parameters are about to go.
        let (arguments, rest) = if f.flags.arguments || f.flags.rest {
            // Making the second may move the first.
            let cx = Scope::open(self);
            let arguments = if f.flags.arguments { Some(cx.root(self.arguments(f, from, argc)?)?) } else { None };
            let rest = if f.flags.rest { Some(self.rest(from, usize::from(f.params) - 1, argc)?) } else { None };
            (arguments.map(|a| cx.peek(a)), rest)
        } else {
            (None, None)
        };
        let given = argc.min(usize::from(f.params));
        for cell in &registers[from + given + 2..end] {
            cell.set(S::V::undefined());
        }
        if let Some(rest) = rest {
            registers[from + 1 + usize::from(f.params)].set(rest);
        }
        if let Some(arguments) = arguments {
            registers[from + 2 + usize::from(f.params)].set(arguments);
        }
        if construct && f.flags.new_target {
            registers[from + 2 + usize::from(f.params) + usize::from(f.flags.arguments)].set(registers[intrinsic::SCRATCH].get());
            registers[intrinsic::SCRATCH].set(S::V::undefined());
        }
        Ok(end)
    }

    /// Prepares a call frame, switching to `callee_realm` when crossing realms and restoring `caller_realm` on error.
    #[inline(always)]
    pub(super) fn prepare_in_realm(
        &self,
        callee_realm: u16,
        next: &Loaded,
        this: Option<S::V>,
        from: usize,
        argc: usize,
        construct: bool,
        depth: usize,
    ) -> Result<(usize, u16), Halt> {
        let caller_realm = self.store.active_realm() as u16;
        if callee_realm != caller_realm {
            realm::switch_realm_cold(&self.store, u32::from(callee_realm));
        }
        match self.prepare(next, this, from, argc, construct, depth) {
            Ok(end) => Ok((end, caller_realm)),
            Err(e) => {
                sync_realm(&self.store, caller_realm);
                Err(e)
            }
        }
    }

    /// The rest parameter of the call in the window at `from`: an array of the arguments from `first` on.
    #[inline(never)]
    fn rest(&self, from: usize, first: usize, argc: usize) -> Result<S::V, Halt> {
        let registers = self.store.registers();
        let cx = Scope::open(self);
        let array = cx.array()?;
        let cell = cx.cell(array)?;
        for i in first..argc {
            self.store.define_data(cell, Key::Index((i - first) as u32), Attrs::DATA, &registers[from + 2 + i]).map_err(OutOfMemory::halt)?;
        }
        Ok(cx.peek(array))
    }

    /// The arguments object of the call in the window at `from`. In a function whose object is mapped the
    /// instructions that follow say which elements are parameters ([`Op::MapArgument`]).
    ///
    /// Slot 0 is the environment the parameters are in and slot 1 an object from each shared index to its slot
    /// there; both stay `undefined` when nothing is shared.
    #[inline(never)]
    fn arguments(&self, f: &Function, from: usize, argc: usize) -> Result<S::V, Halt> {
        let registers = self.store.registers();
        let callee_or_thrower = if f.flags.mapped { &registers[from] } else { &registers[intrinsic::THROW_TYPE_ERROR] };
        if let Some(obj) = self
            .store
            .new_arguments(
                &registers[intrinsic::OBJECT_PROTO],
                callee_or_thrower,
                &registers[intrinsic::ARRAY_VALUES],
                f.flags.mapped,
                &registers[from + 2..from + 2 + argc],
            )
            .map_err(OutOfMemory::halt)?
        {
            return Ok(obj);
        }
        let cx = Scope::open(self);
        let object = cx.object_with(cx.at(intrinsic::OBJECT_PROTO), Class::Arguments, 2)?;
        let cell = cx.cell(object)?;
        for i in 0..argc {
            self.store.define_data(cell, Key::Index(i as u32), Attrs::DATA, &registers[from + 2 + i]).map_err(OutOfMemory::halt)?;
        }
        cx.define(object, names::LENGTH, cx.int(argc as i32), Attrs::HIDDEN)?;
        if f.flags.mapped {
            self.store.define_data(cell, names::CALLEE, Attrs::HIDDEN, &registers[from]).map_err(OutOfMemory::halt)?;
        } else {
            let thrower = cx.at(intrinsic::THROW_TYPE_ERROR);
            cx.define_accessor(object, names::CALLEE, thrower, thrower, Attrs::NONE)?;
        }
        cx.define(object, Key::ITERATOR, cx.at(intrinsic::ARRAY_VALUES), Attrs::HIDDEN)?;
        Ok(cx.peek(object))
    }

    /// The instructions that work on objects, properties and the global object, and the others that allocate. They
    /// are apart from the loop so that it stays small enough to keep its own state in registers.
    #[inline(never)]
    fn object_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        let store = &self.store;
        let registers = store.registers();
        macro_rules! get {
            ($a:expr) => {
                r[usize::from($a)].get()
            };
        }
        macro_rules! set {
            ($d:expr, $v:expr) => {{
                let v = $v;
                r[usize::from($d)].set(v)
            }};
        }
        macro_rules! ok {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => return Err(Failure::halt(e)),
                }
            };
        }
        match *op {
            Op::TypeOf { d, a } => {
                set!(d, ok!(self.typeof_string(get!(a))));
            }
            Op::Closure { d, f, env } => {
                let number = at.nested[usize::from(f)];
                let next = self.loaded(number);
                let this = next.f.flags.arrow.then(|| &r[1]);
                set!(d, ok!(store.new_function(number, &r[usize::from(env)], this, &registers[intrinsic::FUNCTION_PROTO])));
                ok!(self.furnish(&r[usize::from(d)], &next));
            }
            Op::LoadGlobal { .. }
            | Op::LoadGlobalOrUndefined { .. }
            | Op::StoreGlobal { .. }
            | Op::StoreGlobalStrict { .. }
            | Op::DeclareVar { .. }
            | Op::StoreGlobalVar { .. }
            | Op::DeclareFunction { .. }
            | Op::CheckGlobalLex { .. }
            | Op::CheckGlobalVar { .. }
            | Op::DeclareGlobalLex { .. }
            | Op::InitGlobalLex { .. }
            | Op::DeleteGlobal { .. } => ok!(self.global_op(op, r, at)),

            Op::NewObject { d } => set!(d, ok!(store.new_object(&registers[intrinsic::OBJECT_PROTO], Class::Ordinary, 0))),
            Op::LoadTemplate { d, t } => set!(d, ok!(self.template(at, usize::from(t)))),
            Op::NewArray { d } => set!(d, ok!(store.new_object(&registers[intrinsic::ARRAY_PROTO], Class::Array, 0))),
            Op::RegExp { d, source, flags } => set!(d, ok!(self.regexp_literal(at.consts[usize::from(source)].atom, flags))),
            Op::GetProp { d, o, name, fb: _ } => {
                let key = at.consts[usize::from(name)].key;
                set!(d, ok!(self.get(&r[usize::from(o)], key)));
            }
            Op::SetProp { o, name, a, fb: _ } | Op::SetPropStrict { o, name, a, fb: _ } => {
                let key = at.consts[usize::from(name)].key;
                let strict = at.f.flags.strict || matches!(*op, Op::SetPropStrict { .. });
                ok!(self.assign(&r[usize::from(o)], key, &r[usize::from(a)], strict));
            }
            Op::GetElem { d, o, k, fb: _ } => {
                let (object, key) = (&r[usize::from(o)], &r[usize::from(k)]);
                set!(d, match self.own_element(object.get(), key.get()) {
                    Some(v) => v,
                    None => ok!(self.get_element(object, key)),
                });
            }
            Op::SetElem { o, k, a, fb: _ } | Op::SetElemStrict { o, k, a, fb: _ } => {
                let (object, key, value) = (&r[usize::from(o)], &r[usize::from(k)], &r[usize::from(a)]);
                let strict = at.f.flags.strict || matches!(*op, Op::SetElemStrict { .. });
                if !self.save_primitive(object.get(), key.get(), value.get()) {
                    ok!(self.write_element(object, key, value, strict));
                }
            }
            Op::DefineProp { o, name, a, fb: _ } => {
                let key = at.consts[usize::from(name)].key;
                ok!(store.define_data(&r[usize::from(o)], key, Attrs::DATA, &r[usize::from(a)]));
            }
            Op::DefineElem { o, k, a } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(store.define_data(&r[usize::from(o)], key, Attrs::DATA, &r[usize::from(a)]));
            }
            Op::DefineGetter { o, k, a } | Op::DefineSetter { o, k, a } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(self.define_half(&r[usize::from(o)], key, &r[usize::from(a)], matches!(*op, Op::DefineGetter { .. })));
            }
            Op::NameFunction { f, k, kind } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(self.name_function(&r[usize::from(f)], key, kind));
            }
            Op::Inherit { f, proto, a } => ok!(self.inherit(&r[usize::from(f)], &r[usize::from(proto)], &r[usize::from(a)])),
            Op::ProtoOf { d, a } => set!(d, store.proto(get!(a))),
            Op::GetWith { d, o, k, this } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                let base = get!(o);
                if !base.is_object() {
                    return Err(self.unworded(ErrorKind::Type, "Cannot read properties of null"));
                }
                set!(d, ok!(self.get_from(base, key, &r[usize::from(this)])));
            }
            Op::SetWith { o, k, a, this } | Op::SetWithStrict { o, k, a, this } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                if !get!(o).is_object() {
                    return Err(self.unworded(ErrorKind::Type, "Cannot set properties of null"));
                }
                let strict = at.f.flags.strict || matches!(*op, Op::SetWithStrict { .. });
                if !ok!(self.set(&r[usize::from(o)], key, &r[usize::from(a)], &r[usize::from(this)])) && strict {
                    return Err(self.unworded(ErrorKind::Type, "Cannot assign to read only property"));
                }
            }
            Op::ConstructList { d, f, t, list } => set!(d, ok!(self.construct_list(&r[usize::from(f)], &r[usize::from(t)], &r[usize::from(list)]))),
            Op::CheckUnbound { a } => {
                if get!(a).kind() != Kind::Hole {
                    return Err(self.error(ErrorKind::Reference, "Super constructor may only be called once"));
                }
            }
            Op::Class { f, proto } => {
                let (f, proto) = (&r[usize::from(f)], &r[usize::from(proto)]);
                ok!(store.define_data(proto, names::CONSTRUCTOR, Attrs::HIDDEN, f));
                ok!(store.define_data(f, names::PROTOTYPE, Attrs::NONE, proto));
            }
            Op::DefineMember { o, k, a, kind } => {
                let key = ok!(self.to_key(&r[usize::from(k)]));
                ok!(self.define_member(&r[usize::from(o)], key, &r[usize::from(a)], kind));
            }
            Op::NewPrivate { d } => {
                let n = self.private_names.get();
                let Some(next) = n.checked_add(1).filter(|next| i32::try_from(*next).is_ok()) else {
                    return Err(Halt::Unsupported("too many private names"));
                };
                self.private_names.set(next);
                set!(d, S::V::int32(n as i32));
            }
            Op::GetPrivate { d, o, k } => set!(d, ok!(self.private_get(&r[usize::from(o)], get!(k)))),
            Op::SetPrivate { o, k, a } => ok!(self.private_set(&r[usize::from(o)], get!(k), &r[usize::from(a)])),
            Op::DefinePrivate { o, k, a, kind } => ok!(self.private_define(&r[usize::from(o)], get!(k), &r[usize::from(a)], kind == 0)),
            Op::DefinePrivateAccessor { o, k, g, s } => {
                ok!(self.private_define_accessor(&r[usize::from(o)], get!(k), &r[usize::from(g)], &r[usize::from(s)]));
            }
            Op::HasPrivate { d, o, k } => set!(d, S::V::bool(ok!(self.private_has(get!(o), get!(k))))),
            Op::SetProto { o, a } => {
                let proto = get!(a);
                if proto.is_object() || proto.kind() == Kind::Null {
                    store.set_proto(get!(o), proto);
                }
            }
            Op::Push { o, a } => {
                let n = store.length(get!(o));
                ok!(store.define_data(&r[usize::from(o)], Key::Index(n), Attrs::DATA, &r[usize::from(a)]));
            }
            Op::PushHole { o } => {
                let array = get!(o);
                store.set_length(array, store.length(array) + 1);
            }
            Op::DeleteProp { d, o, name } | Op::DeletePropStrict { d, o, name } => {
                let key = at.consts[usize::from(name)].key;
                let strict = at.f.flags.strict || matches!(*op, Op::DeletePropStrict { .. });
                set!(d, S::V::bool(ok!(self.delete_from(&r[usize::from(o)], key, strict))));
            }
            Op::DeleteElem { d, o, k } | Op::DeleteElemStrict { d, o, k } => {
                let object = &r[usize::from(o)];
                if object.get().is_nullish() {
                    return Err(self.error(ErrorKind::Type, "Cannot convert undefined or null to object"));
                }
                let key = ok!(self.to_key(&r[usize::from(k)]));
                let strict = at.f.flags.strict || matches!(*op, Op::DeleteElemStrict { .. });
                set!(d, S::V::bool(ok!(self.delete_from(object, key, strict))));
            }
            Op::In { d, k, o } => {
                if !get!(o).is_object() {
                    return Err(self.unworded(ErrorKind::Type, "Cannot use 'in' operator to search in a value that is not an object"));
                }
                let key = ok!(self.to_key(&r[usize::from(k)]));
                set!(d, S::V::bool(ok!(self.has(get!(o), key))));
            }
            Op::InstanceOf { d, a, b } => set!(d, S::V::bool(ok!(self.instance_of(&r[usize::from(a)], &r[usize::from(b)])))),
            Op::ToKey { d, a } => {
                let v = get!(a);
                set!(d, if v.is_object() { ok!(self.to_primitive(&r[usize::from(a)], Hint::String)) } else { v });
            }
            Op::ForInStart { d, a } => set!(d, ok!(self.for_in_start(&r[usize::from(a)]))),
            Op::MapArgument { a, env, index, slot } => {
                let key = Key::Index(u32::from(index));
                if store.own(get!(a), key).is_some() {
                    let mut map = store.slot(get!(a), 1);
                    if map.is_undefined() {
                        let params = u16::from(at.f.params);
                        map = ok!(store.new_env(&Cell::new(S::V::undefined()), params + 1));
                        store.env_set(map, 0, 0, S::V::int32(i32::from(params)));
                        store.set_slot(get!(a), 1, map);
                    }
                    store.env_set(map, 0, u16::from(index) + 1, S::V::int32(i32::from(slot)));
                    store.set_slot(get!(a), 0, get!(env));
                }
            }
            Op::ImportMeta { d, env, depth, slot } => set!(d, ok!(self.import_meta(&r[usize::from(env)], depth, slot))),
            Op::ImportCall { d, a } => set!(d, ok!(self.import_call_with(get!(a), None, at.origin.clone()))),
            Op::ImportCallWith { d, a, b } => set!(d, ok!(self.import_call_with(get!(a), Some(get!(b)), at.origin.clone()))),
            Op::NotBuilt {} => return Err(Halt::Unsupported(at.f.not_built.unwrap_or("a function that is not built"))),
            Op::EvalVarEnv { .. } | Op::HasOwnProp { .. } | Op::DeclareEvalVar { .. } => self.eval_op(op, r, at)?,
            Op::AddDisposable { stack, a, async_mode } => ok!(self.add_disposable(&r[usize::from(stack)], &r[usize::from(a)], async_mode != 0)),
            Op::DisposeSync { stack, err, why } => ok!(self.dispose_sync(&r[usize::from(stack)], &r[usize::from(err)], &r[usize::from(why)])),
            Op::DisposePop { d, o, mode, stack } => {
                if !ok!(self.dispose_pop(&r[usize::from(stack)], &r[usize::from(d)], &r[usize::from(o)], &r[usize::from(mode)])) {
                    set!(mode, S::V::int32(-1));
                }
            }
            Op::SuppressError { d, prev, new_err, has_err } => {
                set!(d, ok!(self.suppress_error(&r[usize::from(prev)], &r[usize::from(new_err)], &r[usize::from(has_err)])));
            }
            Op::CheckObject { a } => {
                let v = get!(a);
                if v.is_nullish() {
                    let message = if v.kind() == Kind::Null { "Cannot read properties of null" } else { "Cannot read properties of undefined" };
                    return Err(self.unworded(ErrorKind::Type, message));
                }
            }
            Op::ToObject { d, a } => set!(d, ok!(self.to_object(&r[usize::from(a)]))),
            Op::WithHas { d, o, name } => {
                let key = at.consts[usize::from(name)].key;
                set!(d, S::V::bool(ok!(self.with_has(&r[usize::from(o)], key))));
            }
            _ => return self.iteration_op(op, r),
        }
        Ok(())
    }

    /// The `this` of a frame that needs one made: a new object for a constructor, and for sloppy code the global
    /// object or a primitive's wrapper.
    #[inline(never)]
    fn receiver(&self, f: &Function, from: usize, construct: bool) -> Result<(), Halt> {
        let registers = self.store.registers();
        let this = &registers[from + 1];
        if construct {
            if f.flags.arrow || f.flags.method || f.flags.generator || f.flags.async_fn {
                return Err(self.unworded(ErrorKind::Type, "not a constructor"));
            }
            // The register holds `new.target` until now: `GetPrototypeFromConstructor` reads its `prototype`.
            let proto = self.construct_proto(this.get())?;
            this.set(if proto.is_object() { proto } else { registers[intrinsic::OBJECT_PROTO].get() });
            this.set(self.store.new_object(this, Class::Ordinary, 0).map_err(OutOfMemory::halt)?);
        } else if this.get().is_nullish() {
            this.set(registers[intrinsic::GLOBAL].get());
        } else {
            this.set(self.to_object(this)?);
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn interpret<const COUNT: bool, const BOUNDED: bool>(&self, entry: &Loaded, this: Option<S::V>, start: usize, argc: usize, construct: bool, bridge: Bridge) -> Result<S::V, Halt> {
        let store = &self.store;
        let registers = store.registers();
        let mut frames: Vec<Frame> = Vec::new();
        let mut at = entry;
        let resumed = self.resuming.take();
        let under = bridge.frames();
        let (mut pc, mut base) = (resumed.map_or(0, |on| on.pc as usize), start);
        let mut top = store.top().max(if resumed.is_some() { start + at.f.frame_size() } else { self.prepare(&at, this, base, argc, construct, under.saturating_sub(1))? });
        store.set_top(top);
        let mut constructing = construct;
        let mut cur_argc = argc as u32;
        // The code and the feedback slots are the function's, kept apart from it: the loop reads them at every
        // instruction, and `at` only where a function's constants or flags are wanted.
        self.sync_all_ics();
        let mut code: &[Op] = &at.f.code;
        let mut feedback: &[Cell<u8>] = &at.feedback;
        let mut r = window(registers, base);
        let mut remaining = resumed.and_then(|on| on.remaining).unwrap_or(self.loop_limit);
        let mut fuel = FUEL;
        let (mut refuels, mut calls) = (0u64, 0u64);
        let mut stop_grace: Option<u32> = resumed.and_then(|on| on.stop_grace);
        if stop_grace.is_some() {
            self.begin_stop();
        }
        if !self.draw_on_stop() {
            // The stop's allowance is gone: nothing more of the program runs until the stop is withdrawn.
            return Err(Halt::Interrupted);
        }
        let jit_regs = if !COUNT && self.jit_enabled.get() { store.value_registers() } else { None };
        let mut try_jit_entry = jit_regs.is_some() && resumed.is_none();

        macro_rules! get {
            ($a:expr) => {
                r[usize::from($a)].get()
            };
        }
        macro_rules! set {
            ($d:expr, $v:expr) => {{
                let v = $v;
                r[usize::from($d)].set(v)
            }};
        }
        macro_rules! see {
            ($fb:expr, $bits:expr) => {{
                let slot = &feedback[usize::from($fb)];
                slot.set(slot.get() | $bits)
            }};
        }
        macro_rules! leave {
            () => {{
                self.units.set(self.units.get() + refuels * u64::from(FUEL) + u64::from(FUEL - fuel));
                self.calls.set(self.calls.get() + calls);
            }};
        }
        'run: loop {
            // One instruction. `break 'op` leaves with what stopped it.
            let halt: Halt = 'op: {
                macro_rules! ok {
                    ($e:expr) => {
                        match $e {
                            Ok(v) => v,
                            Err(e) => break 'op Failure::halt(e),
                        }
                    };
                }
                macro_rules! charge {
                    () => {{
                        fuel -= 1;
                        if fuel == 0 {
                            fuel = FUEL;
                            refuels += 1;
                            if self.check_stop(&mut stop_grace) {
                                break 'op Halt::Interrupted;
                            }
                        }
                    }};
                }
                macro_rules! jump {
                    ($to:expr) => {
                        pc = pc.wrapping_add_signed(isize::from($to))
                    };
                }
                // Arithmetic: `$int` answers for two int32s when it can, `$double` for two doubles.
                macro_rules! arith {
                    ($op:ident, $d:expr, $a:expr, $b:expr, $fb:expr, $int:expr, $double:expr) => {{
                        let (a, b): (S::V, S::V) = ($a, $b);
                        let int = match (a.as_int32(), b.as_int32()) {
                            (Some(x), Some(y)) => $int(x, y),
                            _ => None,
                        };
                        if let Some(i) = int {
                            set!($d, S::V::int32(i));
                        } else {
                            see!($fb, seen(a, b));
                            if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
                                set!($d, S::V::from_f64($double(x, y)));
                            } else if let (Some(x), Some(y)) = (as_number(a), as_number(b)) {
                                set!($d, S::V::number($double(x, y)));
                            } else {
                                set!($d, ok!(self.arithmetic_at((at, pc), Operator::$op, a, b)));
                            }
                        }
                    }};
                }
                macro_rules! bits {
                    ($op:ident, $d:expr, $a:expr, $b:expr, $fb:expr, $f:expr) => {{
                        let (a, b) = (get!($a), get!($b));
                        let v = if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
                            $f(x, y)
                        } else {
                            see!($fb, seen(a, b));
                            match (as_number(a), as_number(b)) {
                                (Some(x), Some(y)) => $f(to_int32(x), to_int32(y)),
                                _ => ok!(self.arithmetic_at((at, pc), Operator::$op, a, b)),
                            }
                        };
                        set!($d, v);
                    }};
                }
                macro_rules! compare {
                    ($a:expr, $b:expr, $fb:expr, $op:tt, $slow:expr) => {{
                        let (a, b) = (get!($a), get!($b));
                        if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
                            x $op y
                        } else {
                            see!($fb, seen(a, b));
                            if let (Some(x), Some(y)) = (as_number(a), as_number(b)) { x $op y } else { ok!(self.relation_at((at, pc), a, b, $slow)) }
                        }
                    }};
                }
                macro_rules! equal {
                    ($a:expr, $b:expr, $fb:expr, $f:ident) => {{
                        let (a, b) = (get!($a), get!($b));
                        if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
                            x == y
                        } else {
                            see!($fb, seen(a, b));
                            if let (Some(x), Some(y)) = (as_number(a), as_number(b)) { x == y } else { ok!(self.$f((at, pc), a, b)) }
                        }
                    }};
                }

                if let (false, true, None, Some(val_regs)) = (COUNT, std::mem::take(&mut try_jit_entry), stop_grace, jit_regs) {
                    if let Some(step) = self.step_jit(&mut at, val_regs, &mut pc, &mut base, &mut top, &mut constructing, &mut cur_argc, &mut fuel, &mut refuels, &mut calls, BOUNDED, &mut remaining, &mut frames, bridge) {
                        match step {
                            ic::JitStep::Returned(v) => { leave!(); return Ok(v); }
                            ic::JitStep::Halt(h) => break 'op h,
                            ic::JitStep::Continue => { (code, feedback, r) = (&at.f.code, &at.feedback, window(registers, base)); continue 'run; }
                        }
                    }
                }

                // The operands are read where they are used: read here, they would all stay live in registers across
                // every arm's calls, and the loop would keep its own state on the stack instead.
                let op = &code[pc];
                pc += 1;
                if COUNT {
                    let n = &self.ops[op.index()];
                    n.set(n.get() + 1);
                }
                match *op {
                    Op::LoadInt { d, i } => set!(d, S::V::int32(i)),
                    Op::LoadConst { d, k } => set!(
                        d,
                        match at.f.consts[usize::from(k)] {
                            Const::Double(n) => S::V::from_f64(n),
                            Const::Str(_) | Const::BigInt(_) => store.atom(at.consts[usize::from(k)].atom),
                        }
                    ),
                    Op::LoadConstFar { d, k } => set!(
                        d,
                        match at.f.consts[k as usize] {
                            Const::Double(n) => S::V::from_f64(n),
                            Const::Str(_) | Const::BigInt(_) => store.atom(at.consts[k as usize].atom),
                        }
                    ),
                    Op::LoadImm { d, v } => set!(
                        d,
                        match v {
                            Imm::Undefined => S::V::undefined(),
                            Imm::Null => S::V::null(),
                            Imm::True => S::V::bool(true),
                            Imm::False => S::V::bool(false),
                            Imm::Hole => S::V::hole(),
                        }
                    ),
                    Op::Move { d, a } => set!(d, get!(a)),
                    Op::LoadFar { d, r: far } => set!(d, registers[base + usize::from(at.f.near) + usize::from(far)].get()),
                    Op::StoreFar { r: far, a } => registers[base + usize::from(at.f.near) + usize::from(far)].set(get!(a)),

                    Op::Add { d, a, b, fb } => {
                        let (x, y) = (get!(a), get!(b));
                        if x.kind() == Kind::String || y.kind() == Kind::String || x.is_object() || y.is_object() {
                            see!(fb, if x.is_object() || y.is_object() { Seen::OTHER } else { Seen::STRING });
                            set!(d, ok!(self.add_at((at, pc), x, y)));
                        } else {
                            arith!(Add, d, x, y, fb, i32::checked_add, |x: f64, y: f64| x + y);
                        }
                    }
                    Op::AddInt { d, a, i, fb } => {
                        let x = get!(a);
                        if x.kind() == Kind::String || x.is_object() {
                            see!(fb, if x.is_object() { Seen::OTHER } else { Seen::STRING });
                            set!(d, ok!(self.add_at((at, pc), x, S::V::int32(i.into()))));
                        } else {
                            arith!(Add, d, x, S::V::int32(i.into()), fb, i32::checked_add, |x: f64, y: f64| x + y);
                        }
                    }
                    Op::Sub { d, a, b, fb } => arith!(Sub, d, get!(a), get!(b), fb, i32::checked_sub, |x: f64, y: f64| x - y),
                    Op::SubInt { d, a, i, fb } => arith!(Sub, d, get!(a), S::V::int32(i.into()), fb, i32::checked_sub, |x: f64, y: f64| x - y),
                    Op::Inc { d, a, fb } => arith!(Inc, d, get!(a), S::V::int32(1), fb, i32::checked_add, |x: f64, y: f64| x + y),
                    Op::Dec { d, a, fb } => arith!(Dec, d, get!(a), S::V::int32(1), fb, i32::checked_sub, |x: f64, y: f64| x - y),
                    // A zero may be `-0`, which is a double.
                    Op::Mul { d, a, b, fb } => arith!(Mul, d, get!(a), get!(b), fb, |x: i32, y: i32| x.checked_mul(y).filter(|p| *p != 0), |x: f64, y: f64| x * y),
                    Op::Div { d, a, b, fb } => {
                        let exact = |x: i32, y: i32| (y != 0 && x != 0).then(|| x.checked_div(y)).flatten().filter(|q| q.wrapping_mul(y) == x);
                        arith!(Div, d, get!(a), get!(b), fb, exact, |x: f64, y: f64| x / y)
                    }
                    Op::Mod { d, a, b, fb } => {
                        let int = |x: i32, y: i32| (x >= 0 && y > 0).then(|| x % y);
                        arith!(Mod, d, get!(a), get!(b), fb, int, |x: f64, y: f64| x % y)
                    }
                    Op::Exp { d, a, b, fb } => arith!(Exp, d, get!(a), get!(b), fb, |_: i32, _: i32| None, power),
                    Op::BitAnd { d, a, b, fb } => bits!(BitAnd, d, a, b, fb, |x: i32, y: i32| S::V::int32(x & y)),
                    Op::BitOr { d, a, b, fb } => bits!(BitOr, d, a, b, fb, |x: i32, y: i32| S::V::int32(x | y)),
                    Op::BitXor { d, a, b, fb } => bits!(BitXor, d, a, b, fb, |x: i32, y: i32| S::V::int32(x ^ y)),
                    Op::Shl { d, a, b, fb } => bits!(Shl, d, a, b, fb, |x: i32, y: i32| S::V::int32(x.wrapping_shl(y as u32))),
                    Op::Shr { d, a, b, fb } => bits!(Shr, d, a, b, fb, |x: i32, y: i32| S::V::int32(x.wrapping_shr(y as u32))),
                    Op::Ushr { d, a, b, fb } => bits!(Ushr, d, a, b, fb, |x: i32, y: i32| S::V::number((x as u32).wrapping_shr(y as u32).into())),
                    Op::BitNot { d, a, fb } => {
                        // Not through `bits!`, which would turn the one operand into a number twice.
                        let a = get!(a);
                        let v = if let Some(x) = a.as_int32() { S::V::int32(!x) } else {
                            see!(fb, seen(a, a));
                            if let Some(x) = a.as_f64() { S::V::int32(!to_int32(x)) } else { ok!(self.unary_at((at, pc), Operator::BitNot, a)) }
                        };
                        set!(d, v);
                    }
                    Op::Neg { d, a, fb } => {
                        let a = get!(a);
                        if let Some(i) = a.as_int32().filter(|i| *i != 0).and_then(i32::checked_neg) {
                            set!(d, S::V::int32(i));
                        } else {
                            see!(fb, seen(a, a));
                            let v = match as_number(a) {
                                Some(x) => S::V::from_f64(-x),
                                None => ok!(self.unary_at((at, pc), Operator::Neg, a)),
                            };
                            set!(d, v);
                        }
                    }
                    Op::ToNumber { d, a } => {
                        let a = get!(a);
                        set!(d, if a.as_int32().is_some() || a.as_f64().is_some() { a } else { S::V::number(ok!(self.converted((at, pc), a, Self::number_of))) });
                    }
                    Op::ToNumeric { d, a } => {
                        let a = get!(a);
                        set!(d, if a.as_int32().is_some() || a.as_f64().is_some() { a } else { ok!(self.converted((at, pc), a, Self::numeric)) });
                    }
                    Op::ToStr { d, a } => {
                        let a = get!(a);
                        set!(d, if a.kind() == Kind::String { a } else { ok!(self.converted((at, pc), a, Self::string_of)) });
                    }
                    Op::Not { d, a } => set!(d, S::V::bool(!truthy(store, get!(a)))),

                    Op::Eq { d, a, b, fb } => set!(d, S::V::bool(equal!(a, b, fb, loose_equal_at))),
                    Op::Ne { d, a, b, fb } => set!(d, S::V::bool(!equal!(a, b, fb, loose_equal_at))),
                    Op::StrictEq { d, a, b, fb } => set!(d, S::V::bool(equal!(a, b, fb, strict_equal_at))),
                    Op::StrictNe { d, a, b, fb } => set!(d, S::V::bool(!equal!(a, b, fb, strict_equal_at))),
                    Op::Lt { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, <, Relation::Less))),
                    Op::Le { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, <=, Relation::LessEqual))),
                    Op::Gt { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, >, Relation::Greater))),
                    Op::Ge { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, >=, Relation::GreaterEqual))),

                    Op::Jump { to } => pc = to as usize,
                    Op::Loop { to } => {
                        if BOUNDED {
                            let Some(next) = remaining.checked_sub(1) else { break 'op Halt::Interrupted };
                            remaining = next;
                        }
                        charge!();
                        pc = to as usize;
                        if !COUNT && jit_regs.is_some() { try_jit_entry = true; }
                    }
                    Op::JumpTrue { a, to } => {
                        if truthy(store, get!(a)) {
                            pc = to as usize;
                        }
                    }
                    Op::JumpFalse { a, to } => {
                        if !truthy(store, get!(a)) {
                            pc = to as usize;
                        }
                    }
                    Op::JumpNullish { a, to } => {
                        if get!(a).is_nullish() {
                            pc = to as usize;
                        }
                    }
                    Op::JumpNotNullish { a, to } => {
                        if !get!(a).is_nullish() {
                            pc = to as usize;
                        }
                    }
                    Op::JumpNotUndefined { a, to } => {
                        if get!(a).kind() != Kind::Undefined {
                            pc = to as usize;
                        }
                    }
                    Op::ForInNext { d, a, to } => match ok!(self.for_in_next_at((at, pc), &r[usize::from(a)])) {
                        Some(key) => set!(d, key),
                        None => pc = to as usize,
                    },
                    Op::IteratorStep { d, i, n, to } => match ok!(self.iterator_step_at((at, pc), &r[usize::from(i)], &r[usize::from(n)])) {
                        Some(value) => set!(d, value),
                        None => pc = to as usize,
                    },
                    Op::JumpEq { a, b, to, fb } => if equal!(a, b, fb, loose_equal_at) { jump!(to) },
                    Op::JumpNe { a, b, to, fb } => if !equal!(a, b, fb, loose_equal_at) { jump!(to) },
                    Op::JumpStrictEq { a, b, to, fb } => if equal!(a, b, fb, strict_equal_at) { jump!(to) },
                    Op::JumpStrictNe { a, b, to, fb } => if !equal!(a, b, fb, strict_equal_at) { jump!(to) },
                    Op::JumpLt { a, b, to, fb } => if compare!(a, b, fb, <, Relation::Less) { jump!(to) },
                    Op::JumpNotLt { a, b, to, fb } => if !compare!(a, b, fb, <, Relation::Less) { jump!(to) },
                    Op::JumpLe { a, b, to, fb } => if compare!(a, b, fb, <=, Relation::LessEqual) { jump!(to) },
                    Op::JumpNotLe { a, b, to, fb } => if !compare!(a, b, fb, <=, Relation::LessEqual) { jump!(to) },
                    Op::JumpGt { a, b, to, fb } => if compare!(a, b, fb, >, Relation::Greater) { jump!(to) },
                    Op::JumpNotGt { a, b, to, fb } => if !compare!(a, b, fb, >, Relation::Greater) { jump!(to) },
                    Op::JumpGe { a, b, to, fb } => if compare!(a, b, fb, >=, Relation::GreaterEqual) { jump!(to) },
                    Op::JumpNotGe { a, b, to, fb } => if !compare!(a, b, fb, >=, Relation::GreaterEqual) { jump!(to) },

                    Op::Call { d, w, argc, fb: _ } | Op::Construct { d, w, argc, fb: _ } | Op::ConstructAs { d, w, argc, fb: _ } => {
                        charge!(); calls += 1;
                        let (construct, from) = (!matches!(*op, Op::Call { .. }), base + usize::from(w));
                        if matches!(*op, Op::Construct { .. }) { registers[from + 1].set(registers[from].get()); }
                        match store.callable(registers[from].get()) {
                            Some(Callable::Script { code: number, this, realm }) => {
                                let next = self.loaded(number);
                                if construct { self.origin.aside.set(Some((at.id, (pc as u32).wrapping_sub(1)))); }
                                let (call_base, end, caller_realm) = ok!(self.prepare_script_call(at.f.far, realm, next, this, from, top, usize::from(argc), construct, under + frames.len()));
                                frames.push(Frame { remaining: if BOUNDED { remaining } else { u64::MAX }, at: std::mem::replace(&mut at, next), pc: pc as u32, base: base as u32, top: top as u32, d, construct: constructing, realm: caller_realm, argc: cur_argc });
                                self.origin.push_call(call_base as u32, number, u32::from(argc), construct, pc as u32);
                                if BOUNDED { remaining = self.loop_limit; }
                                (pc, base, constructing, cur_argc) = (0, call_base, construct, u32::from(argc));
                                (code, feedback, r, top) = (&at.f.code, &at.feedback, window(registers, base), top.max(end));
                                store.set_top(top);
                                try_jit_entry = !COUNT && jit_regs.is_some();
                            }
                            Some(Callable::Native { code: n, realm }) => {
                                set!(d, ok!(self.invoke_native(n, realm, from, usize::from(argc), construct, Some((at.id, (pc as u32).wrapping_sub(1))))));
                            }
                            None => break 'op self.unworded(ErrorKind::Type, if construct { "not a constructor" } else { "not a function" }),
                        }
                    }
                    Op::Return { .. } | Op::ReturnUndefined {} | Op::ReturnDerived { .. } => {
                        let (v, refused) = match *op {
                            Op::Return { a } => (if constructing && !get!(a).is_object() { get!(1u8) } else { get!(a) }, None),
                            Op::ReturnUndefined {} => (if constructing { get!(1u8) } else { S::V::undefined() }, None),
                            Op::ReturnDerived { a, this } => Self::derived_return(get!(a), get!(this)),
                            _ => unreachable!(),
                        };
                        let Some(caller) = frames.pop() else {
                            leave!();
                            if stop_grace.is_some() { return Err(Halt::Interrupted); }
                            return match refused {
                                Some((kind, message)) => Err(self.error(kind, message)),
                                None => Ok(v),
                            };
                        };
                        self.origin.pop_call();
                        if BOUNDED { remaining = caller.remaining; }
                        (pc, base, top, constructing, cur_argc) = (caller.pc as usize, caller.base as usize, caller.top as usize, caller.construct, caller.argc);
                        store.set_top(top);
                        at = caller.at;
                        (code, feedback, r) = (&at.f.code, &at.feedback, window(registers, base));
                        if let Some((kind, message)) = refused {
                            let err = self.error(kind, message);
                            sync_realm(store, caller.realm);
                            break 'op err;
                        }
                        sync_realm(store, caller.realm);
                        set!(caller.d, v);
                    }
                    Op::Throw { a } => {
                        let thrown = get!(a);
                        if thrown.kind() == Kind::Hole && stop_grace.is_some() { break 'op Halt::Interrupted; }
                        self.origin.clear_throw();
                        store.set_pending(thrown);
                        break 'op Halt::Throw;
                    }
                    Op::ThrowConst { .. } => break 'op self.error(ErrorKind::Type, "Assignment to constant variable."),
                    Op::DeleteSuper {} => break 'op self.error(ErrorKind::Reference, "Unsupported reference to 'super'"),
                    Op::CheckHole { a, name } => {
                        if get!(a).kind() == Kind::Hole {
                            break 'op self.not_initialised(&at, name);
                        }
                    }

                    Op::NewEnv { d, outer, n } => set!(d, ok!(store.new_env(&r[usize::from(outer)], n))),
                    Op::CopyEnv { d, a } => set!(d, ok!(store.copy_env(&r[usize::from(a)]))),
                    Op::LoadEnv { d, env, depth, slot } => set!(d, store.env_get(get!(env), depth, slot)),
                    Op::StoreEnv { env, depth, slot, a } => store.env_set(get!(env), depth, slot, get!(a)),
                    Op::LoadImport { d, env, depth, slot, name } => {
                        let v = store.env_get(get!(env), depth, slot);
                        set!(d, if v.kind() == Kind::Hole { ok!(self.read_import(&r[usize::from(env)], depth, slot, &at, name)) } else { v });
                    }

                    Op::LoadGlobal { .. } | Op::LoadGlobalOrUndefined { .. } | Op::StoreGlobal { .. } | Op::StoreGlobalStrict { .. }
                    | Op::GetProp { .. } | Op::SetProp { .. } | Op::SetPropStrict { .. } | Op::DefineProp { .. } | Op::GetElem { .. } | Op::SetElem { .. } | Op::SetElemStrict { .. } => ok!(self.ic_op(op, r, at)),
                    // Everything about objects is out of the loop: see `object_op`.
                    Op::TypeOf { .. } | Op::Closure { .. } | Op::DeclareVar { .. } | Op::DeclareFunction { .. } | Op::CheckGlobalLex { .. }
                    | Op::CheckGlobalVar { .. } | Op::DeclareGlobalLex { .. } | Op::InitGlobalLex { .. } | Op::DeleteGlobal { .. } | Op::NewObject { .. } | Op::NewArray { .. }
                    | Op::RegExp { .. } | Op::LoadTemplate { .. } | Op::DefineElem { .. } | Op::DefineGetter { .. } | Op::DefineSetter { .. } | Op::NameFunction { .. }
                    | Op::Class { .. } | Op::ProtoOf { .. } | Op::CheckUnbound { .. } | Op::NewPrivate { .. } | Op::DefinePrivate { .. }
                    | Op::DefinePrivateAccessor { .. } | Op::HasPrivate { .. } | Op::SetProto { .. } | Op::Push { .. } | Op::PushHole { .. } | Op::CheckObject { .. }
                    | Op::MapArgument { .. } | Op::CheckIterResult { .. } | Op::SuppressError { .. } | Op::ImportMeta { .. } | Op::ToObject { .. } | Op::EvalVarEnv { .. }
                    | Op::HasOwnProp { .. } | Op::DeclareEvalVar { .. } | Op::NotBuilt {} => ok!(self.object_op(op, r, at)),
                    Op::GetPrivate { .. } | Op::SetPrivate { .. } => ok!(self.private_op((at, pc), op, r)),
                    Op::DefineMember { .. } => ok!(self.member_op((at, pc), op, r)),
                    Op::ToKey { a, .. } if !get!(a).is_object() => ok!(self.object_op(op, r, at)),
                    Op::ToKey { .. } | Op::StoreGlobalVar { .. } | Op::Inherit { .. } | Op::GetWith { .. } | Op::SetWith { .. } | Op::SetWithStrict { .. } | Op::ConstructList { .. } | Op::Spread { .. }
                    | Op::CopyProps { .. } | Op::CallList { .. } | Op::IteratorNext { .. } | Op::IteratorRest { .. } | Op::CopyRest { .. } | Op::DeleteProp { .. }
                    | Op::DeletePropStrict { .. } | Op::DeleteElem { .. } | Op::DeleteElemStrict { .. } | Op::In { .. } | Op::InstanceOf { .. } | Op::ForInStart { .. }
                    | Op::GetIterator { .. } | Op::GetAsyncIterator { .. } | Op::IteratorClose { .. } | Op::AddDisposable { .. } | Op::DisposeSync { .. }
                    | Op::DisposePop { .. } | Op::ImportCall { .. } | Op::ImportCallWith { .. } | Op::WithHas { .. } => ok!(self.object_op_noted((at, pc), op, r)),
                    Op::DirectEval { d, .. } | Op::DirectEvalList { d, .. } => {
                        charge!(); calls += 1;
                        if let Some((number, eval_base)) = ok!(self.prepare_direct_eval(op, base, top, &at)) {
                            let next = self.loaded(number);
                            let end = ok!(self.prepare_eval_frame(next, eval_base, top, under + frames.len()));
                            frames.push(Frame { remaining: if BOUNDED { remaining } else { u64::MAX }, at: std::mem::replace(&mut at, next), pc: pc as u32, base: base as u32, top: top as u32, d, construct: constructing, realm: store.active_realm() as u16, argc: cur_argc });
                            self.origin.push_call(eval_base as u32, number, 0, false, pc as u32);
                            if BOUNDED { remaining = self.loop_limit; }
                            (pc, base, constructing, cur_argc) = (0, eval_base, false, 0);
                            (code, feedback, r, top) = (&at.f.code, &at.feedback, window(registers, base), top.max(end));
                            store.set_top(top);
                        }
                    }
                    Op::Debugger {} => {}
                    Op::Generator { d, to } => ok!(self.generator_made(&at.f, base, d, to)),
                    Op::Suspend { g, to } => self.generator_kept(&at.f, base, g, to),
                    Op::Resumed { d, m, g } => ok!(self.generator_told(base, d, m, g)),
                    Op::Async { d } => ok!(self.async_made(base, d)),
                    Op::Await { .. } | Op::AsyncSettle { .. } => ok!(self.async_op((at, pc), op, base)),
                }
                continue 'run;
            };

            self.origin.aside.set(None);
            let interrupted = halt == Halt::Interrupted;
            if (!interrupted && halt != Halt::Throw) || (interrupted && (stop_grace == Some(0) || self.stop_left.get() == Some(0))) {
                leave!();
                return Err(halt);
            }
            if !interrupted {
                self.note_throw(Some((at.id, (pc as u32).saturating_sub(1))));
            }
            loop {
                if let Some(h) = if interrupted { at.f.finally_handler(pc - 1) } else { at.f.handler(pc - 1) } {
                    pc = h.target as usize;
                    store.set_top(top);
                    r[usize::from(h.value)].set(self.unwind_value(interrupted, &mut stop_grace));
                    break;
                }
                let Some(caller) = frames.pop() else {
                    leave!();
                    return Err(halt);
                };
                self.origin.pop_call();
                sync_realm(store, caller.realm);
                if BOUNDED { remaining = caller.remaining; }
                (pc, base, top, constructing, cur_argc) = (caller.pc as usize, caller.base as usize, caller.top as usize, caller.construct, caller.argc);
                store.set_top(top);
                at = caller.at;
                r = window(registers, base);
            }
            self.sync_all_ics();
            (code, feedback) = (&at.f.code, &at.feedback);
        }
    }

    fn derived_return(v: S::V, this: S::V) -> (S::V, Option<(ErrorKind, &'static str)>) {
        if v.is_object() {
            (v, None)
        } else if !v.is_undefined() {
            (v, Some((ErrorKind::Type, "Derived constructors may only return object or undefined")))
        } else if this.kind() == Kind::Hole {
            (v, Some((ErrorKind::Reference, "Must call super constructor in derived class before accessing 'this' or returning from derived constructor")))
        } else {
            (this, None)
        }
    }

    #[cold]
    fn unwind_value(&self, interrupted: bool, stop_grace: &mut Option<u32>) -> S::V {
        if interrupted {
            stop_grace.get_or_insert(STOP_GRACE);
            // An interrupt taken by a `finally` block while a stop stands is one unit of the stop's allowance.
            self.begin_stop();
            self.draw_on_stop();
            S::V::hole()
        } else {
            self.store.take_pending()
        }
    }

    #[cold]
    #[inline(never)]
    fn check_stop(&self, stop_grace: &mut Option<u32>) -> bool {
        if !stopped(self.interrupt.as_ref()) {
            // No stop stands (one that did was withdrawn: its allowance goes with it). A run unwinding for its
            // loop limit keeps a bound of its own.
            self.stop_left.set(None);
            return match stop_grace {
                Some(0) => true,
                Some(left) => {
                    *left -= 1;
                    false
                }
                None => false,
            };
        }
        // A stop stands. Until a run has begun to unwind for it, every run ends here; after that, every run of
        // this VM, begun before the stop or from one of its `finally` blocks, draws on the one allowance.
        match self.stop_left.get() {
            None => true,
            Some(left) if left < STOP_REFUEL => {
                // Not a refuel's worth left: the allowance is spent.
                self.stop_left.set(Some(0));
                true
            }
            Some(left) => {
                self.stop_left.set(Some(left - STOP_REFUEL));
                false
            }
        }
    }

    /// A run has begun to unwind for a stop that stands: the allowance starts, once.
    fn begin_stop(&self) {
        if self.stop_left.get().is_none() && stopped(self.interrupt.as_ref()) {
            self.stop_left.set(Some(STOP_UNITS));
        }
    }

    /// While a stop is being unwound, takes one unit of its allowance: for a run that begins (of the interpreter
    /// or of compiled code, however short) and for an interrupt a `finally` block takes. `false` when the
    /// allowance is spent and the stop still stands: the run is not to begin. One cell read while no stop is
    /// being unwound.
    pub(crate) fn draw_on_stop(&self) -> bool {
        let Some(left) = self.stop_left.get() else { return true };
        if !stopped(self.interrupt.as_ref()) {
            self.stop_left.set(None);
            return true;
        }
        if left == 0 {
            return false;
        }
        self.stop_left.set(Some(left - 1));
        true
    }

    /// Throws an error of `kind` whose message is `message`: Chrome's text for this place, word for word, with a
    /// program in a recorded list that shows it.
    #[cold]
    pub(crate) fn error(&self, kind: ErrorKind, message: &str) -> Halt {
        self.raise(kind, Some(message))
    }

    /// Throws an error of `kind` whose exact Chrome wording is not yet pinned. When [`Vm::allow_unworded_messages`]
    /// is false (bare-VM pinning tests), reading `message` stops as unsupported; when true (browser host), `ours` is
    /// installed as the error's `message` string so page error handlers and console logs never abort on `e.message`.
    #[cold]
    pub(crate) fn unworded(&self, kind: ErrorKind, ours: &str) -> Halt {
        self.raise(kind, self.around.allow_unworded_messages.get().then_some(ours))
    }

    /// A new error object of `kind`, as the pending exception, with `message` or with the marker of what is not built.
    #[cold]
    fn raise(&self, kind: ErrorKind, message: Option<&str>) -> Halt {
        self.origin.clear_throw();
        let cx = Scope::open(self);
        let made = (|| {
            let proto = cx.at(intrinsic::ERROR_PROTO + ErrorKind::ALL.iter().position(|k| *k == kind).unwrap_or(0));
            let error = cx.error_object(proto)?;
            match message {
                Some(message) => {
                    let text = cx.string(message)?;
                    cx.define(error, names::MESSAGE, text, Attrs::HIDDEN)?;
                    cx.set_slot(error, 2, text);
                }
                None => {
                    let absent = cx.at(intrinsic::NOT_BUILT);
                    cx.define_accessor(error, names::MESSAGE, absent, absent, Attrs::CONFIGURABLE)?;
                }
            }
            Ok(error)
        })();
        match made {
            Ok(error) => {
                self.store.set_pending(cx.peek(error));
                Halt::Throw
            }
            Err(halt) => halt,
        }
    }

    #[cold]
    fn error_named(&self, kind: ErrorKind, at: &Loaded, name: u16, what: &str) -> Halt {
        self.error(kind, &format!("{} {what}", Self::name_at(at, name)))
    }

    fn name_at(at: &Loaded, name: u16) -> String {
        match &at.f.consts[usize::from(name)] {
            Const::Str(s) => String::from_utf16_lossy(s),
            Const::Double(_) | Const::BigInt(_) => String::new(),
        }
    }

    /// A name read before its declaration ran, or `this` before `super()` returned.
    #[cold]
    fn not_initialised(&self, at: &Loaded, name: u16) -> Halt {
        let message = match Self::name_at(at, name).as_str() {
            "this" => "Must call super constructor in derived class before accessing 'this' or returning from derived constructor".to_owned(),
            name => format!("Cannot access '{name}' before initialization"),
        };
        self.error(ErrorKind::Reference, &message)
    }

    /// A new function's own properties: `length`, `name` and, if it can construct, `prototype`.
    #[inline(never)]
    fn furnish(&self, function: &Cell<S::V>, loaded: &Loaded) -> Result<(), Halt> {
        let f = &loaded.f.flags;
        let has_proto = !f.arrow && !f.method && !f.class;
        if !f.generator && !f.async_fn && self.store.furnish_function(function, loaded.f.length, loaded.name, has_proto.then(|| &self.store.registers()[intrinsic::OBJECT_PROTO])).map_err(OutOfMemory::halt)? {
            return Ok(());
        }
        let cx = Scope::open(self);
        let val = cx.cell(cx.int(loaded.f.length.into()))?;
        self.store.define_data(function, names::LENGTH, Attrs::CONFIGURABLE, val).map_err(OutOfMemory::halt)?;
        val.set(self.store.atom(loaded.name));
        self.store.define_data(function, names::NAME, Attrs::CONFIGURABLE, val).map_err(OutOfMemory::halt)?;
        if f.generator || f.async_fn {
            let f_loc = cx.root(function.get())?;
            return if f.generator && f.async_fn { self.furnish_async_generator(&cx, f_loc) } else if f.generator { self.furnish_generator(&cx, f_loc) } else { self.furnish_async(&cx, f_loc) };
        }
        if has_proto {
            let proto = cx.cell(cx.object()?)?;
            self.store.define_data(proto, names::CONSTRUCTOR, Attrs::HIDDEN, function).map_err(OutOfMemory::halt)?;
            self.store.define_data(function, names::PROTOTYPE, Attrs::WRITABLE, proto).map_err(OutOfMemory::halt)?;
        }
        Ok(())
    }

    /// A program's `var` (as `undefined`) or function on the global object. An indirect `eval`'s can be deleted.
    ///
    /// Whether the global object takes new keys is not asked (`CanDeclareGlobalVar`, `CanDeclareGlobalFunction`).
    /// No program can tell today: a realm runs one program, and its declarations are made before any of its code.
    /// The change that lets a second program run in a realm (an indirect `eval` is one) must add the check, for
    /// every name before any is made, with cases recorded in Chrome.
    #[inline(never)]
    fn declare(&self, global: &Cell<S::V>, key: Key, value: Option<&Cell<S::V>>, configurable: bool) -> Result<(), Halt> {
        let fresh = if configurable { Attrs::DATA } else { Attrs::WRITABLE.with(Attrs::ENUMERABLE) };
        let attrs = match self.store.own(global.get(), key) {
            Some(p) if !p.attrs.configurable() => p.attrs,
            // A built-in that is not there yet is a data property in V8, and the function takes its place.
            Some(p) if p.attrs.accessor() && p.value.bits() == self.store.registers()[intrinsic::NOT_BUILT].get().bits() => fresh,
            Some(p) if p.attrs.accessor() => {
                // V8 takes a getter or setter away before it puts the function there, so the name moves behind
                // the others, where a program that lists them finds it.
                self.store.remove(global.get(), key);
                fresh
            }
            _ => fresh,
        };
        let cx = Scope::open(self);
        let undefined = cx.cell(cx.undefined())?;
        self.store.define_data(global, key, attrs, value.unwrap_or(undefined)).map_err(OutOfMemory::halt)
    }
}

fn nothing<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Ok(cx.undefined())
}

fn values_not_built<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Err(Halt::Unsupported("Array.prototype.values"))
}

fn stack_not_built<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Err(Halt::Unsupported("an error's stack"))
}

fn not_built<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Err(Halt::Unsupported("a built-in that is not there yet"))
}

/// `%ThrowTypeError%`, which a strict function's `arguments.callee` has for getter and setter. Reading throws. So
/// does assigning by the specification, but Chrome 148 leaves an assignment in sloppy code without effect and
/// without an error, by a rule this engine does not know: given a value, the program stops.
fn throw_type_error<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if !args.is_empty() {
        return Err(Halt::Unsupported("assigning to a strict function's arguments.callee"));
    }
    Err(cx.type_error("'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them"))
}

/// `print(...args)` of the engine contract.
fn print<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let mut line = String::new();
    for i in 0..args.len() {
        if i > 0 {
            line.push(' ');
        }
        // `String(value)`, which describes a symbol where `ToString` throws.
        if cx.kind(args.get(i)) == Kind::Symbol {
            let description = cx.symbol_description(args.get(i))?;
            let inner = if cx.is_undefined(description) { String::new() } else { String::from_utf16_lossy(&cx.units(description)) };
            line.push_str(&format!("Symbol({inner})"));
            continue;
        }
        match cx.to_units(args.get(i)) {
            Ok(units) => line.push_str(&String::from_utf16_lossy(&units)),
            Err(Halt::Throw) => {
                cx.vm().store.take_pending();
                line.push_str("<unprintable>");
            }
            Err(halt) => return Err(halt),
        }
    }
    cx.vm().print_line(line);
    Ok(cx.undefined())
}

/// The registers an instruction can name. A `u8` cannot index out of an array of 256, so no access is checked.
#[inline(always)]
fn window<V>(registers: &[Cell<V>], base: usize) -> &[Cell<V>; NEAR] {
    registers[base..base + NEAR].try_into().expect("a slice of NEAR")
}

/// Where the native stack is now, to the nearest frame.
#[inline(never)]
fn stack_address() -> usize {
    let here = 0u8;
    std::hint::black_box(std::ptr::addr_of!(here)) as usize
}

#[cold]
#[inline(never)]
fn stopped(interrupt: Option<&(Arc<AtomicU64>, u64)>) -> bool {
    interrupt.is_some_and(|(word, turn)| {
        let value = word.load(Ordering::Relaxed);
        value != 0 && (value == *turn || value == u64::MAX)
    })
}

/// What an operation can fail with: a halt, or an allocation the heap refused.
pub(crate) trait Failure {
    fn halt(self) -> Halt;
}
impl Failure for Halt {
    fn halt(self) -> Halt {
        self
    }
}
impl Failure for OutOfMemory {
    #[cold]
    fn halt(self) -> Halt {
        Halt::Unsupported("out of memory")
    }
}

pub(crate) fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// An int32 or a double as a double: the operators' second-fastest path, for operands of both kinds.
#[inline(always)]
fn as_number<V: Word>(v: V) -> Option<f64> {
    match v.as_int32() {
        Some(i) => Some(i.into()),
        None => v.as_f64(),
    }
}

fn seen<V: Word>(a: V, b: V) -> u8 {
    let one = |v: V| match v.kind() {
        Kind::Int32 => 0,
        Kind::Double => Seen::DOUBLE,
        Kind::String => Seen::STRING,
        _ => Seen::OTHER,
    };
    match one(a) | one(b) {
        // Two int32s whose result was not one.
        0 => Seen::DOUBLE,
        bits => bits,
    }
}

pub(crate) fn truthy<S: Store>(store: &S, v: S::V) -> bool {
    match v.kind() {
        Kind::Bool => v.as_bool() == Some(true),
        Kind::Int32 => v.as_int32() != Some(0),
        Kind::Double => v.as_f64().is_some_and(|d| d != 0.0 && !d.is_nan()),
        Kind::Undefined | Kind::Null | Kind::Hole => false,
        Kind::String => store.with_string(v, |s| !s.is_empty()),
        Kind::BigInt => store.with_bigint(v, |_, limbs| !limbs.is_empty()),
        Kind::Symbol => true,
        Kind::Object => store.class(v) != Class::HtmlDda,
    }
}

impl<S: Store> Vm<S> {
    /// Pinned `typeof` string for `v`, allocating each of the 8 standard strings at most once per VM.
    fn typeof_string(&self, v: S::V) -> Result<S::V, Halt> {
        let (idx, text) = type_of_entry(&self.store, v);
        let handle = self.typeof_strings[idx].get();
        if handle != u32::MAX {
            return Ok(self.store.pinned(handle));
        }
        // The same string a literal of this text is, so that `typeof x === 'number'` compares one string with itself.
        let atom = self.store.intern(&utf16(text)).map_err(OutOfMemory::halt)?;
        self.store.pin_atom(atom);
        let s = self.store.atom(atom);
        self.typeof_strings[idx].set(self.store.pin(s));
        Ok(s)
    }

    /// Pinned 1-unit string for `unit`: ASCII units (`0..128`) are cached per VM for zero-allocation indexing.
    pub(crate) fn single_unit_string(&self, unit: u16) -> Result<S::V, Halt> {
        if unit < 128 {
            let slot = &self.ascii_strings[usize::from(unit)];
            let handle = slot.get();
            if handle != u32::MAX {
                return Ok(self.store.pinned(handle));
            }
            let s = self.store.new_string(&[unit]).map_err(OutOfMemory::halt)?;
            slot.set(self.store.pin(s));
            return Ok(s);
        }
        self.store.new_string(&[unit]).map_err(OutOfMemory::halt)
    }
}

const TYPEOF_NAMES: [&str; 8] = [
    "undefined",
    "boolean",
    "number",
    "string",
    "symbol",
    "bigint",
    "object",
    "function",
];

fn type_of_entry<S: Store>(store: &S, v: S::V) -> (usize, &'static str) {
    let idx = match v.kind() {
        Kind::Undefined | Kind::Hole => 0,
        Kind::Bool => 1,
        Kind::Int32 | Kind::Double => 2,
        Kind::String => 3,
        Kind::Symbol => 4,
        Kind::BigInt => 5,
        Kind::Null => 6,
        Kind::Object if store.class(v) == Class::HtmlDda => 0,
        Kind::Object => if store.callable(v).is_some() { 7 } else { 6 },
    };
    (idx, TYPEOF_NAMES[idx])
}

pub(crate) fn type_of<S: Store>(store: &S, v: S::V) -> &'static str {
    type_of_entry(store, v).1
}

/// What a primitive is as a number; `None` for what must be converted first or cannot be.
pub(crate) fn primitive_number<S: Store>(store: &S, v: S::V) -> Option<f64> {
    Some(match v.kind() {
        Kind::Int32 => v.as_int32().unwrap_or(0).into(),
        Kind::Double => v.as_f64().unwrap_or(f64::NAN),
        Kind::Undefined | Kind::Hole => f64::NAN,
        Kind::Null => 0.0,
        Kind::Bool => f64::from(u8::from(v.as_bool() == Some(true))),
        Kind::String => store.with_string(v, string_to_number),
        Kind::Symbol | Kind::BigInt | Kind::Object => return None,
    })
}

/// What a primitive is as a string; `None` as for [`primitive_number`].
pub(crate) fn primitive_units<S: Store>(store: &S, v: S::V) -> Option<Vec<u16>> {
    Some(match v.kind() {
        Kind::String => store.with_string(v, <[u16]>::to_vec),
        Kind::Int32 => utf16(&v.as_int32().unwrap_or(0).to_string()),
        Kind::Double => with_number_text(v.as_f64().unwrap_or(f64::NAN), |text| text.iter().map(|c| u16::from(*c)).collect()),
        Kind::Undefined | Kind::Hole => utf16("undefined"),
        Kind::Null => utf16("null"),
        Kind::Bool => utf16(if v.as_bool() == Some(true) { "true" } else { "false" }),
        Kind::Symbol | Kind::BigInt | Kind::Object => return None,
    })
}

/// `Number::exponentiate`, which differs from IEEE `pow` when the exponent is NaN or the base is ±1 and the exponent infinite.
pub(crate) fn power(a: f64, b: f64) -> f64 {
    if b.is_nan() || a.abs() == 1.0 && b.is_infinite() {
        f64::NAN
    } else {
        a.powf(b)
    }
}

/// The four comparisons, for the path that converts first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Relation {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

/// Which conversion `ToPrimitive` prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    Default,
    Number,
    String,
}
