//! Dispatch, register-access, encoding, call and budget-check spikes for docs/design/SG3-INTERPRETER.md.
//! Std only: `rustc --edition 2021 -O -C codegen-units=1 dispatch.rs && ./dispatch`. Not part of any crate.
//! `./dispatch tail <workload>` runs only the tail-call variant (it overflows the stack where the compiler keeps the calls).
use std::cell::Cell;
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

// ---- values: the SG1 NaN-boxing, int32 and double only ----
type V = u64;
const T_INT: u64 = 0xFFF1;
#[inline(always)]
fn int(i: i32) -> V {
    (T_INT << 48) | u64::from(i as u32)
}
#[inline(always)]
fn is_int(v: V) -> bool {
    v >> 48 == T_INT
}
#[inline(always)]
fn as_int(v: V) -> i32 {
    v as u32 as i32
}
#[inline(always)]
fn dbl(d: f64) -> V {
    if d.is_nan() { 0x7FF8_0000_0000_0000 } else { d.to_bits() }
}
#[inline(always)]
fn is_dbl(v: V) -> bool {
    v < 0xFFF1 << 48
}
#[inline(always)]
fn num(v: V) -> f64 {
    if is_int(v) { f64::from(as_int(v)) } else { f64::from_bits(v) }
}
macro_rules! arith {
    ($name:ident, $slow:ident, $checked:ident, $op:tt, $zero_ok:expr) => {
        #[inline(always)]
        fn $name(a: V, b: V) -> V {
            if is_int(a) && is_int(b) {
                if let Some(r) = as_int(a).$checked(as_int(b)) {
                    // A zero product may be -0.
                    if $zero_ok || r != 0 { return int(r); }
                }
            } else if is_dbl(a) && is_dbl(b) {
                return dbl(f64::from_bits(a) $op f64::from_bits(b));
            }
            $slow(a, b)
        }
        #[cold]
        #[inline(never)]
        fn $slow(a: V, b: V) -> V {
            let d = num(a) $op num(b);
            let i = d as i32;
            if f64::from(i) == d && !(i == 0 && d.is_sign_negative()) { int(i) } else { dbl(d) }
        }
    };
}
arith!(add, add_slow, checked_add, +, true);
arith!(sub, sub_slow, checked_sub, -, true);
arith!(mul, mul_slow, checked_mul, *, false);
#[inline(always)]
fn lt(a: V, b: V) -> bool {
    if is_int(a) && is_int(b) { as_int(a) < as_int(b) } else { num(a) < num(b) }
}
#[inline(always)]
fn to_i32(v: V) -> i32 {
    if is_int(v) { as_int(v) } else { num(v) as i64 as i32 }
}

// ---- register bytecode, 4 bytes an instruction ----
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
enum Op {
    LoadI { d: u8, i: i16 },
    LoadK { d: u8, k: u8 },
    Move { d: u8, a: u8 },
    Add { d: u8, a: u8, b: u8 },
    Sub { d: u8, a: u8, b: u8 },
    Mul { d: u8, a: u8, b: u8 },
    And { d: u8, a: u8, b: u8 },
    Shr { d: u8, a: u8, b: u8 },
    AddI { d: u8, a: u8, i: i8 },
    JLt { a: u8, b: u8, o: i8 },
    JGe { a: u8, b: u8, o: i8 },
    Lt { d: u8, a: u8, b: u8 },
    JTrue { a: u8, o: i16 },
    JFalse { a: u8, o: i16 },
    JZero { a: u8, o: i16 },
    /// A back-edge: the budget is charged here.
    Loop { o: i16 },
    Call { d: u8, f: u8, args: u8 },
    Ret { a: u8 },
}
const _: () = assert!(std::mem::size_of::<Op>() == 4);
use Op::*;

struct Prog {
    name: &'static str,
    fns: Vec<Vec<Op>>,
    acc: Vec<Vec<A>>,
    k: Vec<V>,
}

struct Frame {
    f: usize,
    pc: usize,
    base: usize,
    d: u8,
}

// ---- register access ----
trait Regs<'a>: Copy {
    fn at(stack: &'a [Cell<V>], base: usize) -> Self;
    fn get(self, r: u8) -> V;
    fn set(self, r: u8, v: V);
}
/// `stack[base + r]`: a bounds check each time.
#[derive(Clone, Copy)]
struct Checked<'a>(&'a [Cell<V>], usize);
impl<'a> Regs<'a> for Checked<'a> {
    #[inline(always)]
    fn at(s: &'a [Cell<V>], base: usize) -> Self {
        Checked(s, base)
    }
    #[inline(always)]
    fn get(self, r: u8) -> V {
        self.0[self.1 + r as usize].get()
    }
    #[inline(always)]
    fn set(self, r: u8, v: V) {
        self.0[self.1 + r as usize].set(v)
    }
}
/// A window of exactly 256 cells: a `u8` cannot be out of range, so safe code has no check.
#[derive(Clone, Copy)]
struct Window<'a>(&'a [Cell<V>; 256]);
impl<'a> Regs<'a> for Window<'a> {
    #[inline(always)]
    fn at(s: &'a [Cell<V>], base: usize) -> Self {
        Window(s[base..base + 256].try_into().unwrap())
    }
    #[inline(always)]
    fn get(self, r: u8) -> V {
        self.0[r as usize].get()
    }
    #[inline(always)]
    fn set(self, r: u8, v: V) {
        self.0[r as usize].set(v)
    }
}
#[derive(Clone, Copy)]
struct Raw<'a>(*const Cell<V>, std::marker::PhantomData<&'a ()>);
impl<'a> Regs<'a> for Raw<'a> {
    #[inline(always)]
    fn at(s: &'a [Cell<V>], base: usize) -> Self {
        assert!(base + 256 <= s.len());
        // SAFETY: in range by the assert.
        Raw(unsafe { s.as_ptr().add(base) }, std::marker::PhantomData)
    }
    #[inline(always)]
    fn get(self, r: u8) -> V {
        // SAFETY: 256 cells follow the pointer.
        unsafe { (*self.0.add(r as usize)).get() }
    }
    #[inline(always)]
    fn set(self, r: u8, v: V) {
        // SAFETY: as in `get`.
        unsafe { (*self.0.add(r as usize)).set(v) }
    }
}

// ---- budget checks at a back-edge and a call ----
static WORD: AtomicU64 = AtomicU64::new(0);
struct B;
impl B {
    const NONE: u8 = 0;
    const FUEL: u8 = 1;
    const ATOMIC: u8 = 2;
    const COUNT: u8 = 3;
}
#[cold]
#[inline(never)]
fn refuel() -> u32 {
    assert_eq!(WORD.load(Ordering::Relaxed), 0);
    4096
}

#[inline(always)]
fn off(pc: usize, o: isize) -> usize {
    pc.wrapping_add_signed(o)
}

/// The `match` loop. `BUDGET`: `B::*`. `UNCHECKED`: fetch without a bounds check. `NATIVE`: a call recurses in Rust.
#[inline(never)]
fn run_match<'a, R: Regs<'a>, const BUDGET: u8, const UNCHECKED: bool, const NATIVE: bool>(
    p: &Prog, stack: &'a [Cell<V>], entry: usize, base0: usize, ops: &mut u64,
) -> V {
    let (mut f, mut pc, mut base) = (entry, 0usize, base0);
    let mut code: &[Op] = &p.fns[f];
    let mut r = R::at(stack, base);
    let mut frames: Vec<Frame> = if NATIVE { Vec::new() } else { Vec::with_capacity(64) };
    let mut fuel = 4096u32;
    macro_rules! charge {
        () => {
            if BUDGET == B::FUEL {
                fuel -= 1;
                if fuel == 0 { fuel = refuel(); }
            } else if BUDGET == B::ATOMIC && WORD.load(Ordering::Relaxed) != 0 {
                return 0;
            }
        };
    }
    loop {
        let op = if UNCHECKED {
            // SAFETY: every program ends in `Ret` and every jump lands inside it.
            unsafe { *code.get_unchecked(pc) }
        } else {
            code[pc]
        };
        pc += 1;
        if BUDGET == B::COUNT { *ops += 1; }
        match op {
            LoadI { d, i } => r.set(d, int(i.into())),
            LoadK { d, k } => r.set(d, p.k[k as usize]),
            Move { d, a } => r.set(d, r.get(a)),
            Add { d, a, b } => r.set(d, add(r.get(a), r.get(b))),
            Sub { d, a, b } => r.set(d, sub(r.get(a), r.get(b))),
            Mul { d, a, b } => r.set(d, mul(r.get(a), r.get(b))),
            And { d, a, b } => r.set(d, int(to_i32(r.get(a)) & to_i32(r.get(b)))),
            Shr { d, a, b } => r.set(d, int(to_i32(r.get(a)) >> (to_i32(r.get(b)) & 31))),
            AddI { d, a, i } => r.set(d, add(r.get(a), int(i.into()))),
            JLt { a, b, o } => if lt(r.get(a), r.get(b)) { pc = off(pc, o.into()) },
            JGe { a, b, o } => if !lt(r.get(a), r.get(b)) { pc = off(pc, o.into()) },
            Lt { d, a, b } => r.set(d, (0xFFF4 << 48) | u64::from(lt(r.get(a), r.get(b)))),
            JTrue { a, o } => if r.get(a) & 1 == 1 { pc = off(pc, o.into()) },
            JFalse { a, o } => if r.get(a) & 1 == 0 { pc = off(pc, o.into()) },
            JZero { a, o } => if to_i32(r.get(a)) == 0 { pc = off(pc, o.into()) },
            Loop { o } => { charge!(); pc = off(pc, o.into()) }
            Call { d, f: g, args } => {
                charge!();
                if NATIVE {
                    let v = run_match::<R, BUDGET, UNCHECKED, NATIVE>(p, stack, g.into(), base + args as usize, ops);
                    r.set(d, v);
                } else {
                    frames.push(Frame { f, pc, base, d });
                    f = g.into();
                    pc = 0;
                    base += args as usize;
                    code = &p.fns[f];
                    r = R::at(stack, base);
                }
            }
            Ret { a } => {
                let v = r.get(a);
                let Some(fr) = frames.pop() else { return v };
                (f, pc, base) = (fr.f, fr.pc, fr.base);
                code = &p.fns[f];
                r = R::at(stack, base);
                r.set(fr.d, v);
            }
        }
    }
}

// ---- the same ops as 32-bit words: a function table, called or tail-called ----
fn word(op: Op) -> u32 {
    let w = |t: u8, a: u8, b: u8, c: u8| u32::from_le_bytes([t, a, b, c]);
    let j = |t: u8, a: u8, o: i16| { let [x, y] = o.to_le_bytes(); w(t, a, x, y) };
    match op {
        LoadI { d, i } => j(0, d, i), LoadK { d, k } => w(1, d, k, 0), Move { d, a } => w(2, d, a, 0),
        Add { d, a, b } => w(3, d, a, b), Sub { d, a, b } => w(4, d, a, b), Mul { d, a, b } => w(5, d, a, b),
        And { d, a, b } => w(6, d, a, b), Shr { d, a, b } => w(7, d, a, b), AddI { d, a, i } => w(8, d, a, i as u8),
        JLt { a, b, o } => w(9, a, b, o as u8), JGe { a, b, o } => w(10, a, b, o as u8), Lt { d, a, b } => w(11, d, a, b),
        JTrue { a, o } => j(12, a, o), JFalse { a, o } => j(13, a, o), JZero { a, o } => j(14, a, o),
        Loop { o } => j(15, 0, o), Call { d, f, args } => w(16, d, f, args), Ret { a } => w(17, a, 0, 0),
    }
}
#[inline(always)]
fn wa(w: u32) -> u8 { (w >> 8) as u8 }
#[inline(always)]
fn wb(w: u32) -> u8 { (w >> 16) as u8 }
#[inline(always)]
fn wc(w: u32) -> u8 { (w >> 24) as u8 }
#[inline(always)]
fn wo(w: u32) -> isize { (w as i32 >> 16) as isize }

struct Words<'a> {
    fns: Vec<Vec<u32>>,
    k: &'a [V],
}
struct St<'a> {
    p: &'a Words<'a>,
    stack: &'a [Cell<V>],
    frames: Vec<Frame>,
    f: usize,
    base: usize,
    fuel: u32,
    // Only the function-table loop keeps these in memory; the tail-call variant passes them.
    pc: usize,
    code: &'a [u32],
    r: &'a [Cell<V>; 256],
}
fn window(s: &[Cell<V>], base: usize) -> &[Cell<V>; 256] {
    s[base..base + 256].try_into().unwrap()
}
impl St<'_> {
    #[inline(always)]
    fn charge(&mut self) {
        self.fuel -= 1;
        if self.fuel == 0 { self.fuel = refuel(); }
    }
}

/// One handler body for both tables. `$r`: registers, `$w`: the word, `$pc`: the next pc.
macro_rules! bodies {
    ($m:ident) => {
        $m!(h_loadi, |st, r, w, pc| r[wa(w) as usize].set(int(wo(w) as i32)));
        $m!(h_loadk, |st, r, w, pc| r[wa(w) as usize].set(st.p.k[wb(w) as usize]));
        $m!(h_move, |st, r, w, pc| r[wa(w) as usize].set(r[wb(w) as usize].get()));
        $m!(h_add, |st, r, w, pc| r[wa(w) as usize].set(add(r[wb(w) as usize].get(), r[wc(w) as usize].get())));
        $m!(h_sub, |st, r, w, pc| r[wa(w) as usize].set(sub(r[wb(w) as usize].get(), r[wc(w) as usize].get())));
        $m!(h_mul, |st, r, w, pc| r[wa(w) as usize].set(mul(r[wb(w) as usize].get(), r[wc(w) as usize].get())));
        $m!(h_and, |st, r, w, pc| r[wa(w) as usize].set(int(to_i32(r[wb(w) as usize].get()) & to_i32(r[wc(w) as usize].get()))));
        $m!(h_shr, |st, r, w, pc| r[wa(w) as usize].set(int(to_i32(r[wb(w) as usize].get()) >> (to_i32(r[wc(w) as usize].get()) & 31))));
        $m!(h_addi, |st, r, w, pc| r[wa(w) as usize].set(add(r[wb(w) as usize].get(), int((wc(w) as i8).into()))));
        $m!(h_jlt, |st, r, w, pc| if lt(r[wa(w) as usize].get(), r[wb(w) as usize].get()) { pc = off(pc, (wc(w) as i8).into()) });
        $m!(h_jge, |st, r, w, pc| if !lt(r[wa(w) as usize].get(), r[wb(w) as usize].get()) { pc = off(pc, (wc(w) as i8).into()) });
        $m!(h_lt, |st, r, w, pc| r[wa(w) as usize].set((0xFFF4 << 48) | u64::from(lt(r[wb(w) as usize].get(), r[wc(w) as usize].get()))));
        $m!(h_jtrue, |st, r, w, pc| if r[wa(w) as usize].get() & 1 == 1 { pc = off(pc, wo(w)) });
        $m!(h_jfalse, |st, r, w, pc| if r[wa(w) as usize].get() & 1 == 0 { pc = off(pc, wo(w)) });
        $m!(h_jzero, |st, r, w, pc| if to_i32(r[wa(w) as usize].get()) == 0 { pc = off(pc, wo(w)) });
        $m!(h_loop, |st, r, w, pc| { st.charge(); pc = off(pc, wo(w)) });
    };
}

mod table {
    use super::*;
    type H = for<'a> fn(&mut St<'a>, u32) -> bool;
    macro_rules! h {
        ($name:ident, |$st:ident, $r:ident, $w:ident, $pc:ident| $body:expr) => {
            #[allow(unused_variables, unused_mut, unused_assignments)]
            fn $name(st: &mut St, $w: u32) -> bool {
                let $r = st.r;
                let mut $pc = st.pc;
                { let $st = &mut *st; $body; }
                st.pc = $pc;
                false
            }
        };
    }
    bodies!(h);
    fn h_call(st: &mut St, w: u32) -> bool {
        st.charge();
        st.frames.push(Frame { f: st.f, pc: st.pc, base: st.base, d: wa(w) });
        st.f = wb(w).into();
        st.base += wc(w) as usize;
        st.pc = 0;
        st.code = &st.p.fns[st.f];
        st.r = window(st.stack, st.base);
        false
    }
    fn h_ret(st: &mut St, w: u32) -> bool {
        let v = st.r[wa(w) as usize].get();
        let Some(fr) = st.frames.pop() else { st.r[0].set(v); return true };
        (st.f, st.pc, st.base) = (fr.f, fr.pc, fr.base);
        st.code = &st.p.fns[st.f];
        st.r = window(st.stack, st.base);
        st.r[fr.d as usize].set(v);
        false
    }
    static T: [H; 256] = {
        let mut t: [H; 256] = [h_ret; 256];
        let l: [H; 17] = [h_loadi, h_loadk, h_move, h_add, h_sub, h_mul, h_and, h_shr, h_addi, h_jlt, h_jge, h_lt, h_jtrue, h_jfalse, h_jzero, h_loop, h_call];
        let mut i = 0;
        while i < 17 { t[i] = l[i]; i += 1; }
        t
    };
    #[inline(never)]
    pub fn run(st: &mut St) -> V {
        loop {
            let w = st.code[st.pc];
            st.pc += 1;
            if T[(w & 255) as usize](st, w) { return st.r[0].get(); }
        }
    }
}

mod tail {
    use super::*;
    type H = for<'a, 'b> fn(&'b mut St<'a>, &'a [u32], usize, &'a [Cell<V>; 256], u32) -> V;
    macro_rules! go {
        ($st:expr, $code:expr, $pc:expr, $r:expr) => {{
            let w = $code[$pc];
            return T[(w & 255) as usize]($st, $code, $pc + 1, $r, w);
        }};
    }
    macro_rules! h {
        ($name:ident, |$st:ident, $r:ident, $w:ident, $pc:ident| $body:expr) => {
            #[allow(unused_mut, clippy::needless_return)]
            fn $name<'a>($st: &mut St<'a>, code: &'a [u32], mut $pc: usize, $r: &'a [Cell<V>; 256], $w: u32) -> V {
                $body;
                go!($st, code, $pc, $r)
            }
        };
    }
    bodies!(h);
    fn h_call<'a>(st: &mut St<'a>, _: &'a [u32], pc: usize, _: &'a [Cell<V>; 256], w: u32) -> V {
        st.charge();
        st.frames.push(Frame { f: st.f, pc, base: st.base, d: wa(w) });
        st.f = wb(w).into();
        st.base += wc(w) as usize;
        let p = st.p;
        let code: &'a [u32] = &p.fns[st.f];
        let r = window(st.stack, st.base);
        go!(st, code, 0, r)
    }
    fn h_ret<'a>(st: &mut St<'a>, _: &'a [u32], _: usize, r: &'a [Cell<V>; 256], w: u32) -> V {
        let v = r[wa(w) as usize].get();
        let Some(fr) = st.frames.pop() else { return v };
        (st.f, st.base) = (fr.f, fr.base);
        let p = st.p;
        let code: &'a [u32] = &p.fns[st.f];
        let r = window(st.stack, st.base);
        r[fr.d as usize].set(v);
        go!(st, code, fr.pc, r)
    }
    static T: [H; 256] = {
        let mut t: [H; 256] = [h_ret; 256];
        let l: [H; 17] = [h_loadi, h_loadk, h_move, h_add, h_sub, h_mul, h_and, h_shr, h_addi, h_jlt, h_jge, h_lt, h_jtrue, h_jfalse, h_jzero, h_loop, h_call];
        let mut i = 0;
        while i < 17 { t[i] = l[i]; i += 1; }
        t
    };
    #[inline(never)]
    pub fn run(st: &mut St) -> V {
        let (code, r) = (st.code, st.r);
        go!(st, code, 0, r)
    }
}

// ---- the same ops as variable-length bytes (operands read one at a time) ----
fn bytes(code: &[Op]) -> Vec<u8> {
    let len = |o: &Op| match o { Loop { .. } | Move { .. } | LoadK { .. } => 3, Ret { .. } => 2, _ => 4 };
    let mut at = vec![0usize];
    for o in code { at.push(at.last().unwrap() + len(o)); }
    let mut out = Vec::new();
    for (i, o) in code.iter().enumerate() {
        let to = |o: isize| (at[(i as isize + 1 + o) as usize] as isize - at[i + 1] as isize) as i16;
        let [t, a, b, c] = word(*o).to_le_bytes();
        match *o {
            JLt { o, .. } | JGe { o, .. } => out.extend([t, a, b, i8::try_from(to(o.into())).unwrap() as u8]),
            JTrue { o, .. } | JFalse { o, .. } | JZero { o, .. } => { let [x, y] = to(o.into()).to_le_bytes(); out.extend([t, a, x, y]) }
            Loop { o } => { let [x, y] = to(o.into()).to_le_bytes(); out.extend([t, x, y]) }
            Move { .. } | LoadK { .. } => out.extend([t, a, b]),
            Ret { .. } => out.extend([t, a]),
            _ => out.extend([t, a, b, c]),
        }
    }
    out
}
#[inline(never)]
fn run_bytes(fns: &[Vec<u8>], k: &[V], stack: &[Cell<V>]) -> V {
    let (mut f, mut pc, mut base) = (0usize, 0usize, 0usize);
    let mut code: &[u8] = &fns[0];
    let mut r = window(stack, 0);
    let mut frames: Vec<Frame> = Vec::with_capacity(64);
    let mut fuel = 4096u32;
    macro_rules! u { () => {{ let x = code[pc]; pc += 1; x }}; }
    macro_rules! g { () => { r[u!() as usize].get() }; }
    macro_rules! o16 { () => {{ let (x, y) = (u!(), u!()); i16::from_le_bytes([x, y]) }}; }
    macro_rules! charge { () => { fuel -= 1; if fuel == 0 { fuel = refuel(); } }; }
    loop {
        match u!() {
            0 => { let d = u!(); let i = o16!(); r[d as usize].set(int(i.into())) }
            1 => { let d = u!(); let i = u!(); r[d as usize].set(k[i as usize]) }
            2 => { let d = u!(); let v = g!(); r[d as usize].set(v) }
            3 => { let d = u!(); let (a, b) = (g!(), g!()); r[d as usize].set(add(a, b)) }
            4 => { let d = u!(); let (a, b) = (g!(), g!()); r[d as usize].set(sub(a, b)) }
            5 => { let d = u!(); let (a, b) = (g!(), g!()); r[d as usize].set(mul(a, b)) }
            6 => { let d = u!(); let (a, b) = (g!(), g!()); r[d as usize].set(int(to_i32(a) & to_i32(b))) }
            7 => { let d = u!(); let (a, b) = (g!(), g!()); r[d as usize].set(int(to_i32(a) >> (to_i32(b) & 31))) }
            8 => { let d = u!(); let a = g!(); let i = u!() as i8; r[d as usize].set(add(a, int(i.into()))) }
            9 => { let (a, b) = (g!(), g!()); let o = u!() as i8; if lt(a, b) { pc = off(pc, o.into()) } }
            10 => { let (a, b) = (g!(), g!()); let o = u!() as i8; if !lt(a, b) { pc = off(pc, o.into()) } }
            11 => { let d = u!(); let (a, b) = (g!(), g!()); r[d as usize].set((0xFFF4 << 48) | u64::from(lt(a, b))) }
            12 => { let a = g!(); let o = o16!(); if a & 1 == 1 { pc = off(pc, o.into()) } }
            13 => { let a = g!(); let o = o16!(); if a & 1 == 0 { pc = off(pc, o.into()) } }
            14 => { let a = g!(); let o = o16!(); if to_i32(a) == 0 { pc = off(pc, o.into()) } }
            15 => { let o = o16!(); charge!(); pc = off(pc, o.into()) }
            16 => {
                let (d, g, args) = (u!(), u!(), u!());
                charge!();
                frames.push(Frame { f, pc, base, d });
                (f, pc, base) = (g.into(), 0, base + args as usize);
                code = &fns[f];
                r = window(stack, base);
            }
            _ => {
                let v = g!();
                let Some(fr) = frames.pop() else { return v };
                (f, pc, base) = (fr.f, fr.pc, fr.base);
                code = &fns[f];
                r = window(stack, base);
                r[fr.d as usize].set(v);
            }
        }
    }
}

// ---- 8 bytes an instruction: a feedback slot on arithmetic and compares, 32-bit jumps, `undefined` in a new frame ----
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
enum W8 {
    LoadI { d: u8, i: i32 },
    LoadK { d: u8, k: u16 },
    Move { d: u8, a: u8 },
    Add { d: u8, a: u8, b: u8, fb: u16 },
    Sub { d: u8, a: u8, b: u8, fb: u16 },
    Mul { d: u8, a: u8, b: u8, fb: u16 },
    And { d: u8, a: u8, b: u8, fb: u16 },
    Shr { d: u8, a: u8, b: u8, fb: u16 },
    AddI { d: u8, a: u8, i: i8, fb: u16 },
    JLt { a: u8, b: u8, o: i16, fb: u16 },
    JGe { a: u8, b: u8, o: i16, fb: u16 },
    Lt { d: u8, a: u8, b: u8, fb: u16 },
    JTrue { a: u8, to: u32 },
    JFalse { a: u8, to: u32 },
    JZero { a: u8, to: u32 },
    Loop { to: u32 },
    Call { d: u8, args: u8, argc: u8, f: u16 },
    Ret { a: u8 },
}
const _: () = assert!(std::mem::size_of::<W8>() == 8);
fn wide(code: &[Op]) -> Vec<W8> {
    code.iter().enumerate().map(|(pc, op)| {
        let fb = pc as u16;
        let to = |o: isize| off(pc + 1, o) as u32;
        match *op {
            LoadI { d, i } => W8::LoadI { d, i: i.into() }, LoadK { d, k } => W8::LoadK { d, k: k.into() }, Move { d, a } => W8::Move { d, a },
            Add { d, a, b } => W8::Add { d, a, b, fb }, Sub { d, a, b } => W8::Sub { d, a, b, fb }, Mul { d, a, b } => W8::Mul { d, a, b, fb },
            And { d, a, b } => W8::And { d, a, b, fb }, Shr { d, a, b } => W8::Shr { d, a, b, fb }, AddI { d, a, i } => W8::AddI { d, a, i, fb },
            JLt { a, b, o } => W8::JLt { a, b, o: o.into(), fb }, JGe { a, b, o } => W8::JGe { a, b, o: o.into(), fb }, Lt { d, a, b } => W8::Lt { d, a, b, fb },
            JTrue { a, o } => W8::JTrue { a, to: to(o.into()) }, JFalse { a, o } => W8::JFalse { a, to: to(o.into()) }, JZero { a, o } => W8::JZero { a, to: to(o.into()) },
            Loop { o } => W8::Loop { to: to(o.into()) }, Call { d, f, args } => W8::Call { d, args, argc: 1, f: f.into() }, Ret { a } => W8::Ret { a },
        }
    }).collect()
}
/// How type feedback is recorded: not at all, on every pass, or only off the int32 path.
const FB_NONE: u8 = 0;
const FB_ALWAYS: u8 = 1;
const FB_NOT_INT: u8 = 2;
#[inline(never)]
fn run_wide<const FB: u8, const FILL: bool>(fns: &[Vec<W8>], k: &[V], stack: &[Cell<V>], feedback: &[Vec<Cell<u8>>]) -> V {
    let (mut f, mut pc, mut base) = (0usize, 0usize, 0usize);
    let mut code: &[W8] = &fns[0];
    let mut fbs: &[Cell<u8>] = &feedback[0];
    let mut r = window(stack, 0);
    let mut frames: Vec<Frame> = Vec::with_capacity(64);
    let mut fuel = 4096u32;
    macro_rules! g { ($a:expr) => { r[$a as usize].get() }; }
    macro_rules! charge { () => { fuel -= 1; if fuel == 0 { fuel = refuel(); } }; }
    macro_rules! note { ($fb:expr, $a:expr, $b:expr) => {
        if FB == FB_ALWAYS {
            let c = &fbs[$fb as usize];
            c.set(c.get() | if is_int($a) && is_int($b) { 1 } else { 2 });
        } else if FB == FB_NOT_INT && !(is_int($a) && is_int($b)) {
            let c = &fbs[$fb as usize];
            c.set(c.get() | 2);
        }
    }; }
    macro_rules! bin { ($d:expr, $a:expr, $b:expr, $fb:expr, $f:expr) => {{ let (a, b) = (g!($a), g!($b)); note!($fb, a, b); r[$d as usize].set($f(a, b)) }}; }
    loop {
        let op = code[pc];
        pc += 1;
        match op {
            W8::LoadI { d, i } => r[d as usize].set(int(i)),
            W8::LoadK { d, k: i } => r[d as usize].set(k[i as usize]),
            W8::Move { d, a } => r[d as usize].set(g!(a)),
            W8::Add { d, a, b, fb } => bin!(d, a, b, fb, add),
            W8::Sub { d, a, b, fb } => bin!(d, a, b, fb, sub),
            W8::Mul { d, a, b, fb } => bin!(d, a, b, fb, mul),
            W8::And { d, a, b, fb } => bin!(d, a, b, fb, |a, b| int(to_i32(a) & to_i32(b))),
            W8::Shr { d, a, b, fb } => bin!(d, a, b, fb, |a, b| int(to_i32(a) >> (to_i32(b) & 31))),
            W8::AddI { d, a, i, fb } => { let a = g!(a); note!(fb, a, int(0)); r[d as usize].set(add(a, int(i.into()))) }
            W8::JLt { a, b, o, fb } => { let (a, b) = (g!(a), g!(b)); note!(fb, a, b); if lt(a, b) { pc = off(pc, o.into()) } }
            W8::JGe { a, b, o, fb } => { let (a, b) = (g!(a), g!(b)); note!(fb, a, b); if !lt(a, b) { pc = off(pc, o.into()) } }
            W8::Lt { d, a, b, fb } => bin!(d, a, b, fb, |a, b| (0xFFF4 << 48) | u64::from(lt(a, b))),
            W8::JTrue { a, to } => if g!(a) & 1 == 1 { pc = to as usize },
            W8::JFalse { a, to } => if g!(a) & 1 == 0 { pc = to as usize },
            W8::JZero { a, to } => if to_i32(g!(a)) == 0 { pc = to as usize },
            W8::Loop { to } => { charge!(); pc = to as usize }
            W8::Call { d, args, argc, f: g } => {
                charge!();
                frames.push(Frame { f, pc, base, d });
                (f, pc, base) = (g.into(), 0, base + args as usize);
                code = &fns[f];
                fbs = &feedback[f];
                r = window(stack, base);
                // Everything the collector may scan holds a value: registers past the arguments start as `undefined`.
                if FILL { for c in &r[argc as usize..8] { c.set(0xFFF2 << 48); } }
            }
            W8::Ret { a } => {
                let v = g!(a);
                let Some(fr) = frames.pop() else { return v };
                (f, pc, base) = (fr.f, fr.pc, fr.base);
                code = &fns[f];
                fbs = &feedback[f];
                r = window(stack, base);
                r[fr.d as usize].set(v);
            }
        }
    }
}

// ---- the same loop where no value can be written back: numbers by typed setters, the rest register to register ----
#[derive(Clone, Copy)]
struct Typed<'a>(&'a [Cell<V>; 256]);
impl<'a> Typed<'a> {
    #[inline(always)]
    fn at(s: &'a [Cell<V>], base: usize) -> Self {
        Typed(window(s, base))
    }
    #[inline(always)]
    fn get(self, r: u8) -> V {
        self.0[r as usize].get()
    }
    #[inline(always)]
    fn set_int(self, r: u8, i: i32) {
        self.0[r as usize].set(int(i));
    }
    #[inline(always)]
    fn set_dbl(self, r: u8, d: f64) {
        self.0[r as usize].set(dbl(d));
    }
    #[inline(always)]
    fn set_bool(self, r: u8, b: bool) {
        self.0[r as usize].set((0xFFF4 << 48) | u64::from(b));
    }
    #[inline(always)]
    fn copy(self, to: u8, from: u8) {
        self.0[to as usize].set(self.0[from as usize].get());
    }
    /// The return value, from the callee's window to the caller's.
    #[inline(always)]
    fn copy_out(self, caller: Typed, to: u8, from: u8) {
        caller.0[to as usize].set(self.0[from as usize].get());
    }
    #[cold]
    #[inline(never)]
    fn set_number(self, r: u8, d: f64) {
        let i = d as i32;
        if f64::from(i) == d && !(i == 0 && d.is_sign_negative()) { self.set_int(r, i) } else { self.set_dbl(r, d) }
    }
}
/// `mark`: a call also raises the mark below which the collector scans the stack.
#[inline(never)]
fn run_typed<const MARK: bool>(p: &Prog, stack: &[Cell<V>], mark: &Cell<usize>) -> V {
    let (mut f, mut pc, mut base) = (0usize, 0usize, 0usize);
    let mut code: &[Op] = &p.fns[0];
    let mut r = Typed::at(stack, 0);
    let mut frames: Vec<Frame> = Vec::with_capacity(64);
    let mut fuel = 4096u32;
    macro_rules! charge { () => { fuel -= 1; if fuel == 0 { fuel = refuel(); } }; }
    macro_rules! arith { ($d:expr, $a:expr, $b:expr, $checked:ident, $op:tt, $zero_ok:expr) => {{
        let (a, b): (V, V) = ($a, $b);
        let i = if is_int(a) && is_int(b) { as_int(a).$checked(as_int(b)).filter(|i| $zero_ok || *i != 0) } else { None };
        if let Some(i) = i { r.set_int($d, i) }
        else if is_dbl(a) && is_dbl(b) { r.set_dbl($d, f64::from_bits(a) $op f64::from_bits(b)) }
        else { r.set_number($d, num(a) $op num(b)) }
    }}; }
    loop {
        let op = code[pc];
        pc += 1;
        match op {
            LoadI { d, i } => r.set_int(d, i.into()),
            LoadK { d, k } => { let v = p.k[k as usize]; if is_int(v) { r.set_int(d, as_int(v)) } else { r.set_dbl(d, num(v)) } }
            Move { d, a } => r.copy(d, a),
            Add { d, a, b } => arith!(d, r.get(a), r.get(b), checked_add, +, true),
            Sub { d, a, b } => arith!(d, r.get(a), r.get(b), checked_sub, -, true),
            Mul { d, a, b } => arith!(d, r.get(a), r.get(b), checked_mul, *, false),
            And { d, a, b } => r.set_int(d, to_i32(r.get(a)) & to_i32(r.get(b))),
            Shr { d, a, b } => r.set_int(d, to_i32(r.get(a)) >> (to_i32(r.get(b)) & 31)),
            AddI { d, a, i } => arith!(d, r.get(a), int(i.into()), checked_add, +, true),
            JLt { a, b, o } => if lt(r.get(a), r.get(b)) { pc = off(pc, o.into()) },
            JGe { a, b, o } => if !lt(r.get(a), r.get(b)) { pc = off(pc, o.into()) },
            Lt { d, a, b } => r.set_bool(d, lt(r.get(a), r.get(b))),
            JTrue { a, o } => if r.get(a) & 1 == 1 { pc = off(pc, o.into()) },
            JFalse { a, o } => if r.get(a) & 1 == 0 { pc = off(pc, o.into()) },
            JZero { a, o } => if to_i32(r.get(a)) == 0 { pc = off(pc, o.into()) },
            Loop { o } => { charge!(); pc = off(pc, o.into()) }
            Call { d, f: g, args } => {
                charge!();
                frames.push(Frame { f, pc, base, d });
                (f, pc, base) = (g.into(), 0, base + args as usize);
                code = &p.fns[f];
                r = Typed::at(stack, base);
                if MARK && base + 256 > mark.get() { mark.set(base + 256); }
            }
            Ret { a } => {
                let Some(fr) = frames.pop() else { return r.get(a) };
                (f, pc, base) = (fr.f, fr.pc, fr.base);
                code = &p.fns[f];
                let caller = Typed::at(stack, base);
                r.copy_out(caller, fr.d, a);
                r = caller;
            }
        }
    }
}

// ---- registers plus an accumulator, 4 bytes an instruction ----
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
enum A {
    LdaI(i16),
    LdaK(u8),
    Ldar(u8),
    Star(u8),
    AAdd(u8),
    ASub(u8),
    AMul(u8),
    AAnd(u8),
    AShrI(u8),
    AAddI(i8),
    ALt(u8),
    AJTrue(i16),
    AJFalse(i16),
    AJZero(i16),
    ALoop(i16),
    ACall { f: u8, args: u8 },
    ARet,
}
use A::*;
#[inline(never)]
fn run_acc<const COUNT: bool>(p: &Prog, stack: &[Cell<V>], ops: &mut u64) -> V {
    let (mut f, mut pc, mut base) = (0usize, 0usize, 0usize);
    let mut code: &[A] = &p.acc[0];
    let mut r = window(stack, 0);
    let mut frames: Vec<Frame> = Vec::with_capacity(64);
    let mut fuel = 4096u32;
    let mut acc: V = 0;
    macro_rules! g { ($a:expr) => { r[$a as usize].get() }; }
    macro_rules! charge { () => { fuel -= 1; if fuel == 0 { fuel = refuel(); } }; }
    loop {
        let op = code[pc];
        pc += 1;
        if COUNT { *ops += 1; }
        match op {
            LdaI(i) => acc = int(i.into()),
            LdaK(k) => acc = p.k[k as usize],
            Ldar(a) => acc = g!(a),
            Star(a) => r[a as usize].set(acc),
            AAdd(b) => acc = add(g!(b), acc),
            ASub(b) => acc = sub(g!(b), acc),
            AMul(b) => acc = mul(g!(b), acc),
            AAnd(b) => acc = int(to_i32(g!(b)) & to_i32(acc)),
            AShrI(b) => acc = int(to_i32(acc) >> (b & 31)),
            AAddI(i) => acc = add(acc, int(i.into())),
            ALt(b) => acc = (0xFFF4 << 48) | u64::from(lt(g!(b), acc)),
            AJTrue(o) => if acc & 1 == 1 { pc = off(pc, o.into()) },
            AJFalse(o) => if acc & 1 == 0 { pc = off(pc, o.into()) },
            AJZero(o) => if to_i32(acc) == 0 { pc = off(pc, o.into()) },
            ALoop(o) => { charge!(); pc = off(pc, o.into()) }
            ACall { f: g, args } => {
                charge!();
                frames.push(Frame { f, pc, base, d: 0 });
                (f, pc, base) = (g.into(), 0, base + args as usize);
                code = &p.acc[f];
                r = window(stack, base);
            }
            ARet => {
                let Some(fr) = frames.pop() else { return acc };
                (f, pc, base) = (fr.f, fr.pc, fr.base);
                code = &p.acc[f];
                r = window(stack, base);
            }
        }
    }
}

// ---- workloads ----
/// `for (i = 0; i < n; i++) c = (a + b) * c - i` with n = k[0] (goes to doubles).
fn arith(fused: bool) -> Prog {
    // r0 a, r1 b, r2 c, r3 i, r4 t, r5 n
    let mut code = vec![LoadI { d: 0, i: 1 }, LoadI { d: 1, i: 2 }, LoadI { d: 2, i: 0 }, LoadI { d: 3, i: 0 }, LoadK { d: 5, k: 0 }];
    let body = [Add { d: 4, a: 0, b: 1 }, Mul { d: 4, a: 4, b: 2 }, Sub { d: 2, a: 4, b: 3 }, AddI { d: 3, a: 3, i: 1 }];
    if fused {
        code.push(JGe { a: 3, b: 5, o: 5 });
        code.extend(body);
        code.push(Loop { o: -6 });
    } else {
        code.extend([Lt { d: 6, a: 3, b: 5 }, JFalse { a: 6, o: 5 }]);
        code.extend(body);
        code.push(Loop { o: -7 });
    }
    code.push(Ret { a: 2 });
    let acc = vec![
        LdaI(1), Star(0), LdaI(2), Star(1), LdaI(0), Star(2), LdaI(0), Star(3), LdaK(0), Star(5),
        // while (i < n)
        Ldar(5), ALt(3), AJFalse(9), Ldar(1), AAdd(0), Star(4), Ldar(2), AMul(4), Star(4), Ldar(3), ASub(4), Star(2),
        Ldar(3), AAddI(1), Star(3), ALoop(-16), Ldar(2), ARet,
    ];
    // The jump over the body: from after AJFalse (index 13) to `Ldar(2)` (index 26).
    let mut acc = acc;
    acc[12] = AJFalse(13);
    Prog { name: if fused { "arith" } else { "arith-unfused" }, fns: vec![code], acc: vec![acc], k: vec![int(20_000_000)] }
}
/// `fib(n) = n < 2 ? n : fib(n - 1) + fib(n - 2)`, fib(32).
fn fib() -> Prog {
    let main = vec![LoadI { d: 1, i: 32 }, Call { d: 0, f: 1, args: 1 }, Ret { a: 0 }];
    // r0 n, r1 two, r2 x, r3 arg
    let f = vec![
        LoadI { d: 1, i: 2 }, JGe { a: 0, b: 1, o: 1 }, Ret { a: 0 },
        AddI { d: 3, a: 0, i: -1 }, Call { d: 2, f: 1, args: 3 },
        AddI { d: 3, a: 0, i: -2 }, Call { d: 3, f: 1, args: 3 },
        Add { d: 2, a: 2, b: 3 }, Ret { a: 2 },
    ];
    let amain = vec![LdaI(32), Star(1), ACall { f: 1, args: 1 }, ARet];
    let af = vec![
        LdaI(2), ALt(0), AJFalse(2), Ldar(0), ARet,
        Ldar(0), AAddI(-1), Star(3), ACall { f: 1, args: 3 }, Star(2),
        Ldar(0), AAddI(-2), Star(3), ACall { f: 1, args: 3 }, AAdd(2), ARet,
    ];
    Prog { name: "fib", fns: vec![main, f], acc: vec![amain, af], k: vec![] }
}
/// One Mandelbrot point that never escapes, 20M turns of `t = x*x - y*y + a; y = 2*x*y + b; x = t` with an escape test.
fn mandel() -> Prog {
    // r0 x r1 y r2 a r3 b r4 i r5 n r6 four r7 t r8 u r9 two
    let mut code = vec![
        LoadK { d: 0, k: 1 }, LoadK { d: 1, k: 1 }, LoadK { d: 2, k: 2 }, LoadK { d: 3, k: 3 }, LoadI { d: 4, i: 0 },
        LoadK { d: 5, k: 0 }, LoadK { d: 6, k: 4 }, LoadK { d: 9, k: 5 },
    ];
    code.extend([
        JGe { a: 4, b: 5, o: 13 },
        Mul { d: 7, a: 0, b: 0 }, Mul { d: 8, a: 1, b: 1 }, Add { d: 10, a: 7, b: 8 }, JLt { a: 6, b: 10, o: 9 },
        Sub { d: 7, a: 7, b: 8 }, Add { d: 7, a: 7, b: 2 }, Mul { d: 8, a: 9, b: 0 }, Mul { d: 8, a: 8, b: 1 }, Add { d: 1, a: 8, b: 3 },
        Move { d: 0, a: 7 }, AddI { d: 4, a: 4, i: 1 }, Loop { o: -13 }, Ret { a: 4 }, Ret { a: 4 },
    ]);
    code[8] = JGe { a: 4, b: 5, o: 12 };
    code[12] = JLt { a: 6, b: 10, o: 8 };
    let mut acc = vec![
        LdaK(1), Star(0), LdaK(1), Star(1), LdaK(2), Star(2), LdaK(3), Star(3), LdaI(0), Star(4), LdaK(0), Star(5), LdaK(4), Star(6), LdaK(5), Star(9),
    ];
    let head = acc.len();
    acc.extend([
        Ldar(5), ALt(4), AJFalse(0),
        Ldar(0), AMul(0), Star(7), Ldar(1), AMul(1), Star(8), AAdd(7), ALt(6), AJTrue(0),
        Ldar(8), ASub(7), AAdd(2), Star(7), Ldar(0), AMul(9), AMul(1), AAdd(3), Star(1), Ldar(7), Star(0), Ldar(4), AAddI(1), Star(4),
    ]);
    acc.push(ALoop(head as i16 - acc.len() as i16 - 1));
    let end = acc.len() as i16;
    acc.extend([Ldar(4), ARet]);
    acc[head + 2] = AJFalse(end - head as i16 - 3);
    acc[head + 11] = AJTrue(end - head as i16 - 12);
    Prog {
        name: "mandel", fns: vec![code], acc: vec![acc],
        k: vec![int(10_000_000), dbl(0.0), dbl(-0.1), dbl(0.1), dbl(4.0), dbl(2.0)],
    }
}
/// Collatz steps for 1..300_000: short unpredictable branches on ints (doubles past 2^31).
fn collatz() -> Prog {
    // r0 n r1 lim r2 steps r3 x r4 one r5 t r6 three
    let code = vec![
        LoadI { d: 0, i: 1 }, LoadK { d: 1, k: 0 }, LoadI { d: 2, i: 0 }, LoadI { d: 4, i: 1 }, LoadI { d: 6, i: 3 },
        JGe { a: 0, b: 1, o: 13 }, // -> Ret
        Move { d: 3, a: 0 },
        JGe { a: 4, b: 3, o: 9 }, // while (1 < x)
        And { d: 5, a: 3, b: 4 }, JZero { a: 5, o: 3 },
        Mul { d: 3, a: 3, b: 6 }, AddI { d: 3, a: 3, i: 1 }, Loop { o: 1 },
        Shr { d: 3, a: 3, b: 4 },
        AddI { d: 2, a: 2, i: 1 }, Loop { o: -9 },
        Move { d: 3, a: 3 },
        AddI { d: 0, a: 0, i: 1 }, Loop { o: -14 }, Ret { a: 2 },
    ];
    let acc = vec![
        LdaI(1), Star(0), LdaK(0), Star(1), LdaI(0), Star(2), LdaI(1), Star(4), LdaI(3), Star(6),
        Ldar(1), ALt(0), AJFalse(22), Ldar(0), Star(3), // 10..14
        Ldar(3), ALt(4), AJFalse(13), // 15..17
        Ldar(4), AAnd(3), AJZero(5), // 18..20
        Ldar(3), AMul(6), AAddI(1), Star(3), ALoop(3), // 21..25
        Ldar(3), AShrI(1), Star(3), // 26..28
        Ldar(2), // 29
        AAddI(1), // 30
        Star(2), ALoop(-18), // 31,32
        Ldar(0), AAddI(1), Star(0), ALoop(-27), // 33..36
        Ldar(2), ARet, // 37,38
    ];
    let mut acc = acc;
    acc[12] = AJFalse(24); // 13 + 24 = 37
    acc[17] = AJFalse(15); // 18 + 15 = 33
    Prog { name: "collatz", fns: vec![code], acc: vec![acc], k: vec![int(300_000)] }
}

fn main() {
    let progs = [arith(true), arith(false), fib(), mandel(), collatz()];
    let stack: Vec<Cell<V>> = (0..1 << 16).map(|_| Cell::new(int(0))).collect();
    let args: Vec<String> = std::env::args().collect();
    let words: Vec<Words> = progs.iter().map(|p| Words { fns: p.fns.iter().map(|f| f.iter().map(|o| word(*o)).collect()).collect(), k: &p.k }).collect();
    fn st<'a>(w: &'a Words<'a>, stack: &'a [Cell<V>]) -> St<'a> {
        St { p: w, stack, frames: Vec::with_capacity(64), f: 0, base: 0, fuel: 4096, pc: 0, code: &w.fns[0], r: window(stack, 0) }
    }
    if args.get(1).map(String::as_str) == Some("tail") {
        let i = progs.iter().position(|p| p.name == args[2]).expect("workload");
        println!("{:#x}", tail::run(&mut st(&words[i], &stack)));
        return;
    }
    let with_tail = args.iter().any(|a| a == "with-tail");
    let runs = 11;
    for (pi, p) in progs.iter().enumerate() {
        let (mut n, mut na) = (0, 0);
        let want = run_match::<Window, { B::COUNT }, false, false>(p, &stack, 0, 0, &mut n);
        assert_eq!(want, run_acc::<true>(p, &stack, &mut na), "{}", p.name);
        let by: Vec<Vec<u8>> = p.fns.iter().map(|f| bytes(f)).collect();
        println!("{}: result {:#x}, {} register instructions, {} accumulator instructions ({:.2}x)", p.name, want, n, na, na as f64 / n as f64);
        let wd: Vec<Vec<W8>> = p.fns.iter().map(|f| wide(f)).collect();
        let fb: Vec<Vec<Cell<u8>>> = p.fns.iter().map(|f| vec![Cell::new(0); f.len()]).collect();
        let mark = Cell::new(0usize);
        let (wd, fb, mark) = (&wd[..], &fb[..], &mark);
        let mut vs: Vec<(&str, u64, Box<dyn FnMut() -> V + '_>)> = vec![];
        let s = &stack[..];
        macro_rules! m { ($label:expr, $r:ty, $b:expr, $u:expr, $n:expr) => { vs.push(($label, n, Box::new(move || run_match::<$r, { $b }, $u, $n>(black_box(p), s, 0, 0, &mut 0)))) }; }
        m!("match, window (safe), fuel", Window, B::FUEL, false, false);
        m!("match, window (safe), no budget", Window, B::NONE, false, false);
        m!("match, window (safe), atomic load", Window, B::ATOMIC, false, false);
        m!("match, stack[base + r] (safe), fuel", Checked, B::FUEL, false, false);
        m!("match, raw registers and fetch, fuel", Raw, B::FUEL, true, false);
        m!("match, window (safe), calls recurse", Window, B::FUEL, false, true);
        let w = &words[pi];
        vs.push(("function table (safe), fuel", n, Box::new(move || table::run(black_box(&mut st(w, s))))));
        if with_tail { vs.push(("tail calls (safe), fuel", n, Box::new(move || tail::run(black_box(&mut st(w, s)))))); }
        vs.push(("variable-length bytes (safe), fuel", n, Box::new(|| run_bytes(black_box(&by), &p.k, s))));
        vs.push(("accumulator, match, window, fuel", na, Box::new(move || run_acc::<false>(black_box(p), s, &mut 0))));
        vs.push(("8 bytes, no feedback", n, Box::new(move || run_wide::<FB_NONE, false>(black_box(wd), &p.k, s, fb))));
        vs.push(("8 bytes, feedback every time", n, Box::new(move || run_wide::<FB_ALWAYS, false>(black_box(wd), &p.k, s, fb))));
        vs.push(("8 bytes, feedback off the int path", n, Box::new(move || run_wide::<FB_NOT_INT, false>(black_box(wd), &p.k, s, fb))));
        vs.push(("8 bytes, the same, frames filled", n, Box::new(move || run_wide::<FB_NOT_INT, true>(black_box(wd), &p.k, s, fb))));
        vs.push(("match, typed window, fuel", n, Box::new(move || run_typed::<false>(black_box(p), s, mark))));
        vs.push(("match, typed window, scan mark, fuel", n, Box::new(move || run_typed::<true>(black_box(p), s, mark))));
        let mut t = vec![vec![]; vs.len()];
        for _ in 0..runs {
            for (i, (label, _, f)) in vs.iter_mut().enumerate() {
                let at = Instant::now();
                let got = black_box(f());
                t[i].push(at.elapsed().as_secs_f64());
                assert_eq!(got, want, "{} {}", p.name, label);
            }
        }
        let first = { let mut x = t[0].clone(); x.sort_by(f64::total_cmp); x[runs / 2] };
        for (i, (label, n, _)) in vs.iter().enumerate() {
            t[i].sort_by(f64::total_cmp);
            let mid = t[i][runs / 2];
            println!("  {label:<38} {:8.1} ms  {:5.2} ns/instruction  {:5.2}x  (min {:.1}, max {:.1})", mid * 1e3, mid * 1e9 / *n as f64, mid / first, t[i][0] * 1e3, t[i][runs - 1] * 1e3);
        }
    }
}
