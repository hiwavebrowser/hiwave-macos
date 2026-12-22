//! The loop, frames, calls and exceptions.
//!
//! The rule for everything here: a value read from a register is not used after a call that may collect. It is read
//! again.
use crate::convert::{number_to_string, string_to_number, to_int32};
use crate::store::{Callable, ErrorKind, Kind, OutOfMemory, Store, Word};
use sg_bytecode::{verify, Const, Function, Imm, Op, VerifyError, NEAR};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Back-edges and calls between two looks at the interrupt word.
pub const FUEL: u32 = 4096;
/// Frames before a call is a `RangeError`.
const MAX_FRAMES: usize = 10_000;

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

struct Loaded {
    f: Rc<Function>,
    /// Program numbers of the nested functions.
    nested: Vec<u32>,
    consts: Vec<Loadable>,
    feedback: Vec<Cell<u8>>,
}

struct Loadable {
    /// The number in the store of a string constant, or a double's place in `f.consts`.
    pinned: u32,
    /// The global with this name.
    global: u32,
}

/// Verified code, linked to a store.
pub struct Program {
    functions: Vec<Loaded>,
}

impl Program {
    /// Verifies `main` and everything in it and makes its constants. `Err(None)` is out of memory.
    pub fn load<S: Store>(store: &S, main: &Rc<Function>) -> Result<Program, Option<VerifyError>> {
        verify(main).map_err(Some)?;
        let mut functions = Vec::new();
        add(store, main, &mut functions).map_err(|_| None)?;
        Ok(Program { functions })
    }

    /// What slot `fb` of the function called `name` has seen.
    pub fn seen(&self, name: &str, fb: u16) -> Option<Seen> {
        let f = self.functions.iter().find(|l| l.f.name == name)?;
        f.feedback.get(usize::from(fb)).map(|c| Seen(c.get()))
    }
}

fn add<S: Store>(store: &S, f: &Rc<Function>, out: &mut Vec<Loaded>) -> Result<u32, OutOfMemory> {
    let number = out.len();
    let mut consts = Vec::new();
    for k in &f.consts {
        consts.push(match k {
            Const::Str(s) => Loadable { pinned: store.pin_string(s)?, global: store.global(s) },
            Const::Double(_) => Loadable { pinned: 0, global: 0 },
        });
    }
    let feedback = (0..f.feedback).map(|_| Cell::new(0)).collect();
    out.push(Loaded { f: f.clone(), nested: Vec::new(), consts, feedback });
    let nested = f.functions.iter().map(|g| add(store, g, out)).collect::<Result<_, _>>()?;
    out[number].nested = nested;
    Ok(number as u32)
}

struct Frame {
    function: u32,
    pc: u32,
    base: u32,
    top: u32,
    d: u8,
}

/// The arguments are the registers of the call window, so they stay rooted.
type Native<S> = fn(&S, &mut Vec<String>, &[Cell<<S as Store>::V>]) -> Result<<S as Store>::V, Halt>;

pub struct Vm<S: Store> {
    pub store: S,
    /// What the program printed.
    pub output: Vec<String>,
    pub counts: Counts,
    natives: Vec<Native<S>>,
    interrupt: Option<(Arc<AtomicU64>, u64)>,
}

impl<S: Store> Vm<S> {
    pub fn new(store: S) -> Result<Self, OutOfMemory> {
        let set = |name: &str, v| store.global_set(store.global(&utf16(name)), v);
        let print = store.new_native(0)?;
        set("print", print);
        set("undefined", S::V::undefined());
        set("NaN", S::V::from_f64(f64::NAN));
        set("Infinity", S::V::from_f64(f64::INFINITY));
        Ok(Vm { store, output: Vec::new(), counts: Counts::default(), natives: vec![print_native::<S>], interrupt: None })
    }

    /// Stops the program soon after `word` holds `turn` or `u64::MAX`. The same protocol as the Boa fork's.
    pub fn set_interrupt(&mut self, word: Arc<AtomicU64>, turn: u64) {
        self.interrupt = Some((word, turn));
    }

    pub fn run(&mut self, program: &Program) -> Result<S::V, Halt> {
        self.enter::<false>(program)
    }

    /// As `run`, counting every instruction.
    pub fn run_counting(&mut self, program: &Program) -> Result<S::V, Halt> {
        self.counts.ops.resize(Op::NAMES.len(), 0);
        self.enter::<true>(program)
    }

    fn enter<const COUNT: bool>(&mut self, program: &Program) -> Result<S::V, Halt> {
        let (code, registers) = (&program.functions[0], self.store.registers());
        let size = code.f.frame_size();
        if registers.len() < size.max(NEAR) {
            return Err(Halt::Unsupported("a register stack this small"));
        }
        registers[..size].iter().for_each(|r| r.set(S::V::undefined()));
        self.store.set_top(size);
        // `main` closes over nothing, so register 0 stays `undefined`: an environment chain ends there.
        let mut fuel = FUEL;
        let mut refuels = 0;
        let result = self.interpret::<COUNT>(program, &mut fuel, &mut refuels);
        self.counts.units += refuels * u64::from(FUEL) + u64::from(FUEL - fuel);
        self.store.set_top(0);
        result
    }

    #[allow(clippy::too_many_lines)]
    fn interpret<const COUNT: bool>(&mut self, program: &Program, spare: &mut u32, refuels: &mut u64) -> Result<S::V, Halt> {
        let Vm { store, output, counts, natives, interrupt } = self;
        let store: &S = store;
        let registers = store.registers();
        let mut frames: Vec<Frame> = Vec::new();
        let (mut function, mut pc, mut base) = (0u32, 0usize, 0usize);
        let mut top = program.functions[0].f.frame_size();
        let mut at = &program.functions[0];
        let mut code: &[Op] = &at.f.code;
        let mut r = window(registers, 0);
        let mut fuel = *spare;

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
                let slot = &at.feedback[usize::from($fb)];
                slot.set(slot.get() | $bits)
            }};
        }
        'run: loop {
            // One instruction. `break 'op` leaves with what stopped it.
            let halt: Halt = 'op: {
                macro_rules! ok {
                    ($e:expr) => {
                        match $e {
                            Ok(v) => v,
                            Err(e) => break 'op Halt::from_error(e, store),
                        }
                    };
                }
                macro_rules! charge {
                    () => {{
                        fuel -= 1;
                        if fuel == 0 {
                            fuel = FUEL;
                            *refuels += 1;
                            if stopped(interrupt.as_ref()) {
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
                    ($d:expr, $a:expr, $b:expr, $fb:expr, $int:expr, $double:expr) => {{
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
                            } else {
                                let x = ok!(to_number(store, a));
                                let y = ok!(to_number(store, b));
                                set!($d, S::V::number($double(x, y)));
                            }
                        }
                    }};
                }
                macro_rules! bits {
                    ($d:expr, $a:expr, $b:expr, $fb:expr, $f:expr) => {{
                        let (a, b) = (get!($a), get!($b));
                        let (x, y) = if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
                            (x, y)
                        } else {
                            see!($fb, seen(a, b));
                            (to_int32(ok!(to_number(store, a))), to_int32(ok!(to_number(store, b))))
                        };
                        set!($d, $f(x, y));
                    }};
                }
                macro_rules! compare {
                    ($a:expr, $b:expr, $fb:expr, $op:tt, $slow:expr) => {{
                        let (a, b) = (get!($a), get!($b));
                        if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
                            x $op y
                        } else {
                            see!($fb, seen(a, b));
                            if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) { x $op y } else { ok!($slow(store, a, b)) }
                        }
                    }};
                }
                macro_rules! equal {
                    ($a:expr, $b:expr, $fb:expr, $f:expr) => {{
                        let (a, b) = (get!($a), get!($b));
                        if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
                            x == y
                        } else {
                            see!($fb, seen(a, b));
                            ok!($f(store, a, b))
                        }
                    }};
                }

                let op = code[pc];
                pc += 1;
                if COUNT {
                    counts.ops[op.index()] += 1;
                }
                match op {
                    Op::LoadInt { d, i } => set!(d, S::V::int32(i)),
                    Op::LoadConst { d, k } => set!(
                        d,
                        match at.f.consts[usize::from(k)] {
                            Const::Double(n) => S::V::from_f64(n),
                            Const::Str(_) => store.pinned(at.consts[usize::from(k)].pinned),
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
                        if x.kind() == Kind::String || y.kind() == Kind::String {
                            see!(fb, Seen::STRING);
                            set!(d, ok!(concat(store, x, y)));
                        } else {
                            arith!(d, x, y, fb, i32::checked_add, |x: f64, y: f64| x + y);
                        }
                    }
                    Op::AddInt { d, a, i, fb } => {
                        let x = get!(a);
                        if x.kind() == Kind::String {
                            see!(fb, Seen::STRING);
                            set!(d, ok!(concat(store, x, S::V::int32(i.into()))));
                        } else {
                            arith!(d, x, S::V::int32(i.into()), fb, i32::checked_add, |x: f64, y: f64| x + y);
                        }
                    }
                    Op::Sub { d, a, b, fb } => arith!(d, get!(a), get!(b), fb, i32::checked_sub, |x: f64, y: f64| x - y),
                    Op::SubInt { d, a, i, fb } => arith!(d, get!(a), S::V::int32(i.into()), fb, i32::checked_sub, |x: f64, y: f64| x - y),
                    Op::Inc { d, a, fb } => arith!(d, get!(a), S::V::int32(1), fb, i32::checked_add, |x: f64, y: f64| x + y),
                    Op::Dec { d, a, fb } => arith!(d, get!(a), S::V::int32(1), fb, i32::checked_sub, |x: f64, y: f64| x - y),
                    // A zero may be `-0`, which is a double.
                    Op::Mul { d, a, b, fb } => arith!(d, get!(a), get!(b), fb, |x: i32, y: i32| x.checked_mul(y).filter(|p| *p != 0), |x: f64, y: f64| x * y),
                    Op::Div { d, a, b, fb } => {
                        let exact = |x: i32, y: i32| (y != 0 && x != 0).then(|| x.checked_div(y)).flatten().filter(|q| q.wrapping_mul(y) == x);
                        arith!(d, get!(a), get!(b), fb, exact, |x: f64, y: f64| x / y)
                    }
                    Op::Mod { d, a, b, fb } => {
                        let int = |x: i32, y: i32| (x >= 0 && y > 0).then(|| x % y);
                        arith!(d, get!(a), get!(b), fb, int, |x: f64, y: f64| x % y)
                    }
                    Op::Exp { d, a, b, fb } => arith!(d, get!(a), get!(b), fb, |_: i32, _: i32| None, power),
                    Op::BitAnd { d, a, b, fb } => bits!(d, a, b, fb, |x: i32, y: i32| S::V::int32(x & y)),
                    Op::BitOr { d, a, b, fb } => bits!(d, a, b, fb, |x: i32, y: i32| S::V::int32(x | y)),
                    Op::BitXor { d, a, b, fb } => bits!(d, a, b, fb, |x: i32, y: i32| S::V::int32(x ^ y)),
                    Op::Shl { d, a, b, fb } => bits!(d, a, b, fb, |x: i32, y: i32| S::V::int32(x.wrapping_shl(y as u32))),
                    Op::Shr { d, a, b, fb } => bits!(d, a, b, fb, |x: i32, y: i32| S::V::int32(x.wrapping_shr(y as u32))),
                    Op::Ushr { d, a, b, fb } => bits!(d, a, b, fb, |x: i32, y: i32| S::V::number((x as u32).wrapping_shr(y as u32).into())),
                    Op::BitNot { d, a, fb } => bits!(d, a, a, fb, |x: i32, _: i32| S::V::int32(!x)),
                    Op::Neg { d, a, fb } => {
                        let a = get!(a);
                        if let Some(i) = a.as_int32().filter(|i| *i != 0).and_then(i32::checked_neg) {
                            set!(d, S::V::int32(i));
                        } else {
                            see!(fb, seen(a, a));
                            set!(d, S::V::from_f64(-ok!(to_number(store, a))));
                        }
                    }
                    Op::ToNumber { d, a } | Op::ToNumeric { d, a } => {
                        let a = get!(a);
                        set!(d, if a.as_int32().is_some() || a.as_f64().is_some() { a } else { S::V::number(ok!(to_number(store, a))) });
                    }
                    Op::ToStr { d, a } => {
                        let a = get!(a);
                        if a.kind() == Kind::String {
                            set!(d, a);
                        } else {
                            let units = ok!(to_units(store, a));
                            set!(d, ok!(store.new_string(&units)));
                        }
                    }
                    Op::Not { d, a } => set!(d, S::V::bool(!truthy(store, get!(a)))),
                    Op::TypeOf { d, a } => {
                        let name = type_of(store, get!(a));
                        set!(d, ok!(store.new_string(&utf16(name))));
                    }

                    Op::Eq { d, a, b, fb } => set!(d, S::V::bool(equal!(a, b, fb, loose_equal))),
                    Op::Ne { d, a, b, fb } => set!(d, S::V::bool(!equal!(a, b, fb, loose_equal))),
                    Op::StrictEq { d, a, b, fb } => set!(d, S::V::bool(equal!(a, b, fb, strict_equal))),
                    Op::StrictNe { d, a, b, fb } => set!(d, S::V::bool(!equal!(a, b, fb, strict_equal))),
                    Op::Lt { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, <, less))),
                    Op::Le { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, <=, less_equal))),
                    Op::Gt { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, >, greater))),
                    Op::Ge { d, a, b, fb } => set!(d, S::V::bool(compare!(a, b, fb, >=, greater_equal))),

                    Op::Jump { to } => pc = to as usize,
                    Op::Loop { to } => {
                        charge!();
                        pc = to as usize;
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
                        if matches!(get!(a).kind(), Kind::Undefined | Kind::Null) {
                            pc = to as usize;
                        }
                    }
                    Op::JumpNotNullish { a, to } => {
                        if !matches!(get!(a).kind(), Kind::Undefined | Kind::Null) {
                            pc = to as usize;
                        }
                    }
                    Op::JumpNotUndefined { a, to } => {
                        if get!(a).kind() != Kind::Undefined {
                            pc = to as usize;
                        }
                    }
                    Op::JumpEq { a, b, to, fb } => if equal!(a, b, fb, loose_equal) { jump!(to) },
                    Op::JumpNe { a, b, to, fb } => if !equal!(a, b, fb, loose_equal) { jump!(to) },
                    Op::JumpStrictEq { a, b, to, fb } => if equal!(a, b, fb, strict_equal) { jump!(to) },
                    Op::JumpStrictNe { a, b, to, fb } => if !equal!(a, b, fb, strict_equal) { jump!(to) },
                    Op::JumpLt { a, b, to, fb } => if compare!(a, b, fb, <, less) { jump!(to) },
                    Op::JumpNotLt { a, b, to, fb } => if !compare!(a, b, fb, <, less) { jump!(to) },
                    Op::JumpLe { a, b, to, fb } => if compare!(a, b, fb, <=, less_equal) { jump!(to) },
                    Op::JumpNotLe { a, b, to, fb } => if !compare!(a, b, fb, <=, less_equal) { jump!(to) },
                    Op::JumpGt { a, b, to, fb } => if compare!(a, b, fb, >, greater) { jump!(to) },
                    Op::JumpNotGt { a, b, to, fb } => if !compare!(a, b, fb, >, greater) { jump!(to) },
                    Op::JumpGe { a, b, to, fb } => if compare!(a, b, fb, >=, greater_equal) { jump!(to) },
                    Op::JumpNotGe { a, b, to, fb } => if !compare!(a, b, fb, >=, greater_equal) { jump!(to) },

                    Op::Closure { d, f, env } => {
                        let number = at.nested[usize::from(f)];
                        let this = program.functions[number as usize].f.flags.arrow.then(|| &r[1]);
                        set!(d, ok!(store.new_function(number, &r[usize::from(env)], this)));
                    }
                    Op::Call { d, w, argc, fb: _ } => {
                        charge!();
                        counts.calls += 1;
                        match store.callable(get!(w)) {
                            Some(Callable::Script { code: number, this }) => {
                                let next = &program.functions[number as usize];
                                let from = base + usize::from(w);
                                // The caller's registers above the window stay below `top`: they are scanned again
                                // when the callee returns, so they must not go stale meanwhile.
                                let end = from + next.f.frame_size();
                                if frames.len() >= MAX_FRAMES || end.max(from + NEAR) > registers.len() {
                                    break 'op throw(store, ErrorKind::Range, "Maximum call stack size exceeded");
                                }
                                frames.push(Frame { function, pc: pc as u32, base: base as u32, top: top as u32, d });
                                (function, pc, base) = (number, 0, from);
                                at = next;
                                code = &at.f.code;
                                r = window(registers, base);
                                if let Some(this) = this {
                                    r[1].set(this);
                                }
                                let given = argc.min(at.f.params);
                                for cell in &r[usize::from(given) + 2..usize::from(at.f.near)] {
                                    cell.set(S::V::undefined());
                                }
                                if at.f.far > 0 {
                                    registers[base + usize::from(at.f.near)..end].iter().for_each(|c| c.set(S::V::undefined()));
                                }
                                top = top.max(end);
                                store.set_top(top);
                            }
                            Some(Callable::Native(n)) => {
                                let first = usize::from(w) + 2;
                                set!(d, ok!(natives[n as usize](store, output, &r[first..first + usize::from(argc)])));
                            }
                            None => break 'op throw(store, ErrorKind::Type, "not a function"),
                        }
                    }
                    Op::Return { .. } | Op::ReturnUndefined {} => {
                        let v = if let Op::Return { a } = op { get!(a) } else { S::V::undefined() };
                        let Some(caller) = frames.pop() else {
                            *spare = fuel;
                            return Ok(v);
                        };
                        (function, pc, base, top) = (caller.function, caller.pc as usize, caller.base as usize, caller.top as usize);
                        store.set_top(top);
                        at = &program.functions[function as usize];
                        code = &at.f.code;
                        r = window(registers, base);
                        set!(caller.d, v);
                    }
                    Op::Throw { a } => {
                        store.set_pending(get!(a));
                        break 'op Halt::Throw;
                    }
                    Op::ThrowConst { name } => break 'op throw_named(store, ErrorKind::Type, at, name, "is constant"),
                    Op::CheckHole { a, name } => {
                        if get!(a).kind() == Kind::Hole {
                            break 'op throw_named(store, ErrorKind::Reference, at, name, "is not initialized");
                        }
                    }

                    Op::NewEnv { d, outer, n } => set!(d, ok!(store.new_env(&r[usize::from(outer)], n))),
                    Op::CopyEnv { d, a } => set!(d, ok!(store.copy_env(&r[usize::from(a)]))),
                    Op::LoadEnv { d, env, depth, slot } => set!(d, store.env_get(get!(env), depth, slot)),
                    Op::StoreEnv { env, depth, slot, a } => store.env_set(get!(env), depth, slot, get!(a)),

                    Op::LoadGlobal { d, name, fb: _ } => {
                        let v = store.global_get(at.consts[usize::from(name)].global);
                        if v.kind() == Kind::Hole {
                            break 'op throw_named(store, ErrorKind::Reference, at, name, "is not defined");
                        }
                        set!(d, v);
                    }
                    Op::LoadGlobalOrUndefined { d, name, fb: _ } => {
                        let v = store.global_get(at.consts[usize::from(name)].global);
                        set!(d, if v.kind() == Kind::Hole { S::V::undefined() } else { v });
                    }
                    Op::StoreGlobal { name, a, fb: _ } | Op::StoreGlobalStrict { name, a, fb: _ } => {
                        let strict = matches!(op, Op::StoreGlobalStrict { .. });
                        let global = at.consts[usize::from(name)].global;
                        if read_only(at, name) {
                            if strict {
                                break 'op throw_named(store, ErrorKind::Type, at, name, "is read-only");
                            }
                        } else if strict && store.global_get(global).kind() == Kind::Hole {
                            break 'op throw_named(store, ErrorKind::Reference, at, name, "is not defined");
                        } else {
                            store.global_set(global, get!(a));
                        }
                    }
                    Op::DeclareVar { name } => {
                        let global = at.consts[usize::from(name)].global;
                        if store.global_get(global).kind() == Kind::Hole {
                            store.global_set(global, S::V::undefined());
                        }
                    }
                    Op::DeclareFunction { name, a } => {
                        if read_only(at, name) {
                            break 'op throw_named(store, ErrorKind::Type, at, name, "cannot be redefined");
                        }
                        store.global_set(at.consts[usize::from(name)].global, get!(a));
                    }
                    Op::Debugger {} => {}
                }
                continue 'run;
            };

            // Unwind to a handler. A stop has none.
            *spare = fuel;
            if halt != Halt::Throw {
                return Err(halt);
            }
            loop {
                if let Some(h) = at.f.handler(pc - 1) {
                    pc = h.target as usize;
                    r[usize::from(h.value)].set(store.take_pending());
                    break;
                }
                let Some(caller) = frames.pop() else { return Err(halt) };
                (function, pc, base, top) = (caller.function, caller.pc as usize, caller.base as usize, caller.top as usize);
                store.set_top(top);
                at = &program.functions[function as usize];
                r = window(registers, base);
            }
            code = &at.f.code;
        }
    }
}

/// The registers an instruction can name. A `u8` cannot index out of an array of 256, so no access is checked.
#[inline(always)]
fn window<V>(registers: &[Cell<V>], base: usize) -> &[Cell<V>; NEAR] {
    registers[base..base + NEAR].try_into().expect("a slice of NEAR")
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
trait Failure {
    fn halt<S: Store>(self, store: &S) -> Halt;
}
impl Failure for Halt {
    fn halt<S: Store>(self, _: &S) -> Halt {
        self
    }
}
impl Failure for OutOfMemory {
    fn halt<S: Store>(self, _: &S) -> Halt {
        Halt::Unsupported("out of memory")
    }
}
impl Halt {
    #[cold]
    fn from_error<S: Store>(e: impl Failure, store: &S) -> Halt {
        e.halt(store)
    }
}

#[cold]
fn throw<S: Store>(store: &S, kind: ErrorKind, message: &str) -> Halt {
    match store.new_error(kind, message) {
        Ok(v) => {
            store.set_pending(v);
            Halt::Throw
        }
        Err(e) => e.halt(store),
    }
}

#[cold]
fn throw_named<S: Store>(store: &S, kind: ErrorKind, at: &Loaded, name: u16, what: &str) -> Halt {
    let name = match &at.f.consts[usize::from(name)] {
        Const::Str(s) => String::from_utf16_lossy(s),
        Const::Double(_) => String::new(),
    };
    throw(store, kind, &format!("{name} {what}"))
}

/// The global object's three properties that cannot be written.
fn read_only(at: &Loaded, name: u16) -> bool {
    match &at.f.consts[usize::from(name)] {
        Const::Str(s) => ["undefined", "NaN", "Infinity"].iter().any(|n| n.encode_utf16().eq(s.iter().copied())),
        Const::Double(_) => false,
    }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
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

fn truthy<S: Store>(store: &S, v: S::V) -> bool {
    match v.kind() {
        Kind::Bool => v.as_bool() == Some(true),
        Kind::Int32 => v.as_int32() != Some(0),
        Kind::Double => v.as_f64().is_some_and(|d| d != 0.0 && !d.is_nan()),
        Kind::Undefined | Kind::Null | Kind::Hole => false,
        Kind::String => store.with_string(v, |s| !s.is_empty()),
        Kind::Symbol | Kind::BigInt | Kind::Object => true,
    }
}

fn type_of<S: Store>(store: &S, v: S::V) -> &'static str {
    match v.kind() {
        Kind::Bool => "boolean",
        Kind::Int32 | Kind::Double => "number",
        Kind::Undefined | Kind::Hole => "undefined",
        Kind::Null => "object",
        Kind::String => "string",
        Kind::Symbol => "symbol",
        Kind::BigInt => "bigint",
        Kind::Object => if store.callable(v).is_some() { "function" } else { "object" },
    }
}

#[inline(never)]
fn to_number<S: Store>(store: &S, v: S::V) -> Result<f64, Halt> {
    Ok(match v.kind() {
        Kind::Int32 => v.as_int32().unwrap_or(0).into(),
        Kind::Double => v.as_f64().unwrap_or(f64::NAN),
        Kind::Undefined => f64::NAN,
        Kind::Null => 0.0,
        Kind::Bool => f64::from(u8::from(v.as_bool() == Some(true))),
        Kind::String => store.with_string(v, string_to_number),
        _ => return Err(Halt::Unsupported("an object as a number")),
    })
}

fn to_units<S: Store>(store: &S, v: S::V) -> Result<Vec<u16>, Halt> {
    Ok(match v.kind() {
        Kind::String => store.with_string(v, <[u16]>::to_vec),
        Kind::Int32 => utf16(&v.as_int32().unwrap_or(0).to_string()),
        Kind::Double => utf16(&number_to_string(v.as_f64().unwrap_or(f64::NAN))),
        Kind::Undefined => utf16("undefined"),
        Kind::Null => utf16("null"),
        Kind::Bool => utf16(if v.as_bool() == Some(true) { "true" } else { "false" }),
        _ => return Err(Halt::Unsupported("an object as a string")),
    })
}

fn concat<S: Store>(store: &S, a: S::V, b: S::V) -> Result<S::V, Halt> {
    let mut units = to_units(store, a)?;
    units.extend(to_units(store, b)?);
    store.new_string(&units).map_err(|e| e.halt(store))
}

/// `Number::exponentiate`, which differs from IEEE `pow` when the exponent is NaN or the base is ±1 and the exponent infinite.
fn power(a: f64, b: f64) -> f64 {
    if b.is_nan() || a.abs() == 1.0 && b.is_infinite() {
        f64::NAN
    } else {
        a.powf(b)
    }
}

fn strict_equal<S: Store>(store: &S, a: S::V, b: S::V) -> Result<bool, Halt> {
    let number = |v: S::V| matches!(v.kind(), Kind::Int32 | Kind::Double);
    if number(a) && number(b) {
        return Ok(to_number(store, a)? == to_number(store, b)?);
    }
    if a.kind() == Kind::String && b.kind() == Kind::String {
        return Ok(a.bits() == b.bits() || store.with_string(a, |a| store.with_string(b, |b| a == b)));
    }
    Ok(a.bits() == b.bits())
}

fn loose_equal<S: Store>(store: &S, a: S::V, b: S::V) -> Result<bool, Halt> {
    let (x, y) = (a.kind(), b.kind());
    let nullish = |k| matches!(k, Kind::Undefined | Kind::Null);
    if nullish(x) || nullish(y) {
        return Ok(nullish(x) && nullish(y));
    }
    if x == y || x == Kind::Int32 && y == Kind::Double || x == Kind::Double && y == Kind::Int32 {
        return strict_equal(store, a, b);
    }
    // Different types of primitive are compared as numbers.
    Ok(to_number(store, a)? == to_number(store, b)?)
}

fn both_strings<S: Store, R>(store: &S, a: S::V, b: S::V, f: impl FnOnce(&[u16], &[u16]) -> R) -> Option<R> {
    (a.kind() == Kind::String && b.kind() == Kind::String).then(|| store.with_string(a, |a| store.with_string(b, |b| f(a, b))))
}

fn less<S: Store>(store: &S, a: S::V, b: S::V) -> Result<bool, Halt> {
    match both_strings(store, a, b, |a, b| a < b) {
        Some(answer) => Ok(answer),
        None => Ok(to_number(store, a)? < to_number(store, b)?),
    }
}

fn less_equal<S: Store>(store: &S, a: S::V, b: S::V) -> Result<bool, Halt> {
    match both_strings(store, a, b, |a, b| a <= b) {
        Some(answer) => Ok(answer),
        None => Ok(to_number(store, a)? <= to_number(store, b)?),
    }
}

fn greater<S: Store>(store: &S, a: S::V, b: S::V) -> Result<bool, Halt> {
    less(store, b, a)
}

fn greater_equal<S: Store>(store: &S, a: S::V, b: S::V) -> Result<bool, Halt> {
    less_equal(store, b, a)
}

/// `print(...args)` of the engine contract.
fn print_native<S: Store>(store: &S, output: &mut Vec<String>, args: &[Cell<S::V>]) -> Result<S::V, Halt> {
    let mut line = String::new();
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            line.push(' ');
        }
        line.push_str(&String::from_utf16_lossy(&to_units(store, a.get())?));
    }
    output.push(line);
    Ok(S::V::undefined())
}
