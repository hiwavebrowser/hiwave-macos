//! A compiled function.
use crate::op::Op;
use std::fmt;
use std::rc::Rc;

/// A constant. Numbers that fit `LoadInt` are not here.
#[derive(Clone, Debug, PartialEq)]
pub enum Const {
    Double(f64),
    /// UTF-16 code units; lone surrogates are allowed.
    Str(Rc<[u16]>),
    /// A literal's value, which is never below zero: 64-bit limbs, the least significant first and the last not zero.
    BigInt(Rc<[u64]>),
}

/// One string of a tagged template: the constants that hold it as the language reads it, `None` when it has an escape
/// the language does not know, and as it was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub cooked: Option<u16>,
    pub raw: u16,
}

/// The most limbs a [`Const::BigInt`] has: `sg_bigint::MAX_LIMBS`, which `sg-vm` checks it to be.
pub const MAX_BIGINT_LIMBS: usize = (1 << 24) - 1;

/// A protected range. When something throws at `start <= pc < end`, the exception goes to register `value` and
/// control to `target`. Two ranges are apart, or one is inside the other and comes first in the list; `verify`
/// refuses anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handler {
    pub start: u32,
    pub end: u32,
    pub target: u32,
    pub value: u8,
    pub is_finally: bool,
}

/// Where the instructions from `pc` on came from. They are listed in the order of the code, one to an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub pc: u32,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub strict: bool,
    /// Has no `this` of its own and cannot be constructed.
    pub arrow: bool,
    /// Reads `this`, itself or in an arrow function inside it. Sloppy code that does gets its `this` made an object
    /// on entry.
    pub this: bool,
    /// A method or accessor of a literal or class: it cannot be constructed.
    pub method: bool,
    /// Uses `arguments`: the frame starts with the arguments object in the register after the parameters.
    pub arguments: bool,
    /// That object shares its elements with the parameters ([`crate::Op::MapArgument`]) and its `callee` is the
    /// function: sloppy code whose parameters are plain names. Otherwise `callee` throws.
    pub mapped: bool,
    /// A class's constructor: it cannot be called, only constructed, and its `prototype` is the class's.
    pub class: bool,
    /// The constructor of a class that extends: no object is made for it, and `this` is its own business.
    pub derived: bool,
    /// Reads `new.target`, itself or in an arrow function inside it: the frame starts with it (or `undefined` for a
    /// call) in the register after the parameters and the arguments object.
    pub new_target: bool,
    /// The last parameter is a rest parameter: the frame starts with an array of the arguments from its position
    /// on in its register.
    pub rest: bool,
    /// The value of a key that is a number, and without a name. It may have been written `5: ..`, which names it, or
    /// `[5]: ..`, which does not.
    pub number_key: bool,
    /// A generator function: a call makes a generator, and it cannot be constructed.
    pub generator: bool,
    /// An async function: a call returns a promise, and it cannot be constructed.
    pub async_fn: bool,
    /// A classic `<script>` entry function: top-level `var` and `function` declarations are non-configurable.
    pub script: bool,
}

/// Kind of a binding captured in a direct `eval` site's enclosing scope chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvalBindingKind {
    Var,
    Let,
    Const,
    SelfName,
    Import,
}

/// One statically known binding in an enclosing heap environment visible to direct `eval`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvalBinding {
    pub name: String,
    pub slot: u16,
    pub kind: EvalBindingKind,
}

/// One enclosing heap environment along the chain from a direct `eval` call site outward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvalScope {
    /// True if slot 0 of this environment holds a `with` object.
    pub with_obj: bool,
    /// True if slot 0 of this environment holds a sloppy function's dynamic `eval` var object.
    pub eval_vars: bool,
    /// True if this scope is the enclosing function's `VariableEnvironment`.
    pub var_scope: bool,
    /// True if this scope is a `Block` or `Switch` lexical scope whose function bindings block Annex B hoisting.
    pub block_lex: bool,
    /// Static bindings stored in this scope's heap `Env` slots.
    pub bindings: Vec<EvalBinding>,
    /// Private names (`#x` descriptions) stored in this scope's heap `Env` slots.
    pub private: Vec<(String, u16)>,
}

/// Static lexical/variable environment snapshot at a direct `eval(...)` call site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EvalSite {
    pub strict: bool,
    pub in_function: bool,
    pub arrow: bool,
    /// `0` = none, `1` = prototype (`super.x` via `%home`), `2` = class (`super.x` via `%class`).
    pub home: u8,
    /// True inside a derived class constructor (where `super(...)` is allowed and `this` is in `%this`).
    pub bound_this: bool,
    /// True when the enclosing derived class has instance fields to install after `super(...)`.
    pub fields: bool,
    /// True when `new.target` is syntactically permitted at the `eval` site.
    pub allow_new_target: bool,
    /// True inside a class field initializer or static initialization block (forbids `arguments`).
    pub in_field_init: bool,
    /// Enclosing heap environments ordered outermost to innermost, matching the runtime `Env` chain.
    pub scopes: Vec<EvalScope>,
}

/// The slot of every place past a function's last one, which is then `feedback - 1 == SHARED_FEEDBACK - 1`: a script
/// that carries its data as one literal, or a very long run of calls, has more places than a function has slots.
/// No table of caches has an entry at this number, so such a place remembers nothing and goes the long way each
/// time; only what was merely seen there (the kinds of numbers) is kept, in one entry for all of them.
pub const SHARED_FEEDBACK: u16 = u16::MAX;


/// Registers on entry: the callee in 0, `this` in 1, the parameters from 2, then `undefined`. A function that uses
/// `arguments` has that object next ([`Flags::arguments`]), and one that reads `new.target` has that after it
/// ([`Flags::new_target`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Function {
    /// One shared script and the byte range of this definition. Absent for synthetic functions.
    pub source: Option<(Rc<str>, u32, u32)>,
    pub name: String,
    /// Parameters that get a register. Arguments past them are dropped.
    pub params: u8,
    /// The spec's `length`.
    pub length: u16,
    pub flags: Flags,
    /// Registers instructions name, at most [`crate::NEAR`].
    pub near: u16,
    /// Registers only `LoadFar` and `StoreFar` name.
    pub far: u16,
    /// How many slots the function's places remember in: slots `0..feedback`. A function with more places than
    /// [`SHARED_FEEDBACK`] gives that number to every place past the last slot.
    pub feedback: u16,
    pub code: Vec<Op>,
    pub consts: Vec<Const>,
    pub functions: Vec<Rc<Function>>,
    /// The strings of each tagged template in the function ([`Op::LoadTemplate`]).
    pub templates: Vec<Box<[Part]>>,
    pub handlers: Vec<Handler>,
    pub positions: Vec<Position>,
    /// Static scope snapshots for direct `eval(...)` calls in this function ([`Op::DirectEval`]).
    pub eval_sites: Vec<EvalSite>,
    /// What the compiler does not have yet, for a function whose body it could not compile: its code is then one
    /// [`Op::NotBuilt`], so the program stops when the function is called and not before.
    pub not_built: Option<&'static str>,
}

impl Function {
    /// Registers a frame needs.
    pub fn frame_size(&self) -> usize {
        usize::from(self.near) + usize::from(self.far)
    }

    /// The source line and column of an instruction.
    pub fn position(&self, pc: usize) -> Option<Position> {
        let after = self.positions.partition_point(|p| p.pc as usize <= pc);
        after.checked_sub(1).map(|i| self.positions[i])
    }

    /// The handler that takes an exception thrown at `pc`: the innermost, which in verified code is the first.
    pub fn handler(&self, pc: usize) -> Option<Handler> {
        self.handlers.iter().copied().find(|h| (h.start as usize..h.end as usize).contains(&pc))
    }

    /// The innermost `finally` handler covering `pc`, used when unwinding an uncatchable stop.
    pub fn finally_handler(&self, pc: usize) -> Option<Handler> {
        self.handlers
            .iter()
            .copied()
            .find(|h| h.is_finally && (h.start as usize..h.end as usize).contains(&pc))
    }
}

/// The text form, without the nested functions.
impl fmt::Display for Function {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        crate::text::write(self, f)
    }
}
