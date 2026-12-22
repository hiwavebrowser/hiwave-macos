//! What the interpreter asks of values and of the heap.
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Double,
    Int32,
    Undefined,
    Null,
    Bool,
    Hole,
    String,
    Symbol,
    BigInt,
    Object,
}

/// A value (SG1 section 3). Copied freely; one that points into the heap is stale after the next allocation.
pub trait Word: Copy {
    fn from_f64(d: f64) -> Self;
    fn int32(i: i32) -> Self;
    fn undefined() -> Self;
    fn null() -> Self;
    fn bool(b: bool) -> Self;
    fn hole() -> Self;
    fn bits(self) -> u64;
    fn kind(self) -> Kind;
    fn as_int32(self) -> Option<i32>;
    fn as_f64(self) -> Option<f64>;
    fn as_bool(self) -> Option<bool>;

    /// The int32 form when it is exact, so `-0` stays a double.
    fn number(d: f64) -> Self {
        let i = d as i32;
        if f64::from(i) == d && !(i == 0 && d.is_sign_negative()) {
            Self::int32(i)
        } else {
            Self::from_f64(d)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Type,
    Reference,
    Range,
}

impl ErrorKind {
    pub fn name(self) -> &'static str {
        match self {
            ErrorKind::Type => "TypeError",
            ErrorKind::Reference => "ReferenceError",
            ErrorKind::Range => "RangeError",
        }
    }
}

/// What calling an object runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Callable<V> {
    /// Function `code` of the program. An arrow function brings the `this` it was created with.
    Script { code: u32, this: Option<V> },
    Native(u32),
}

/// The heap and object model as the interpreter sees them.
///
/// Methods that return `Result<_, OutOfMemory>` may collect, and a collection may move everything. They take what
/// they need as cells of the register stack, which the collector rewrites; every other value a caller holds is stale
/// afterwards. The other methods never collect.
pub trait Store {
    type V: Word;

    /// The register stack. The collector reads and rewrites the part below `top`, so all of that must be valid.
    fn registers(&self) -> &[Cell<Self::V>];
    fn set_top(&self, top: usize);

    fn new_string(&self, units: &[u16]) -> Result<Self::V, OutOfMemory>;
    /// `env` holds an environment, or a function that stands for the one it closed over.
    fn new_function(&self, code: u32, env: &Cell<Self::V>, this: Option<&Cell<Self::V>>) -> Result<Self::V, OutOfMemory>;
    fn new_native(&self, native: u32) -> Result<Self::V, OutOfMemory>;
    fn new_error(&self, kind: ErrorKind, message: &str) -> Result<Self::V, OutOfMemory>;
    /// `slots` holes inside `outer` (as `env` above).
    fn new_env(&self, outer: &Cell<Self::V>, slots: u16) -> Result<Self::V, OutOfMemory>;
    fn copy_env(&self, env: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;

    /// Reads a string's code units.
    fn with_string<R>(&self, string: Self::V, f: impl FnOnce(&[u16]) -> R) -> R;
    fn callable(&self, object: Self::V) -> Option<Callable<Self::V>>;
    /// The `name` of an error object.
    fn error_name(&self, object: Self::V) -> Option<String>;
    fn env_get(&self, env: Self::V, depth: u8, slot: u16) -> Self::V;
    fn env_set(&self, env: Self::V, depth: u8, slot: u16, value: Self::V);

    /// Keeps a string for good (a constant of loaded code) and returns its number.
    fn pin_string(&self, units: &[u16]) -> Result<u32, OutOfMemory>;
    fn pinned(&self, string: u32) -> Self::V;

    /// The number of the global called `name`; its value is the hole until something defines it.
    fn global(&self, name: &[u16]) -> u32;
    fn global_get(&self, global: u32) -> Self::V;
    fn global_set(&self, global: u32, value: Self::V);

    /// The exception on its way to a handler.
    fn set_pending(&self, value: Self::V);
    fn take_pending(&self) -> Self::V;
}
