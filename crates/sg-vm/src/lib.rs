//! sg-vm: the interpreter (SG3, see docs/design/SG3-INTERPRETER.md).
//!
//! [`Vm`] runs verified bytecode against a [`Store`], the trait that stands between the interpreter and the heap and
//! object model. [`model`] is a store in safe code that moves everything on demand; it serves until the real one is
//! attached and stays as its test double. Native code, the built-in library included, works through a [`Scope`].
#![forbid(unsafe_code)]

mod convert;
mod host;
mod interp;
mod iterate;
mod jobs;
pub mod model;
mod numeric;
mod runtime;
mod scope;
mod store;
mod text_add;

pub use convert::{is_space, number_to_string, string_fits, string_to_number, to_int32, with_number_text, MAX_STRING_LENGTH};
pub use host::{Host, Side, Zone};
pub use interp::{intrinsic, Counts, Halt, Hint, NativeFn, Seen, Vm, FUEL};
pub use jobs::{Promises, Resume};
pub use scope::{Args, Local, Property, Scope};
pub use store::{index_of, names, Attrs, Callable, Class, Cursor, ErrorKind, Key, Kind, OutOfMemory, Own, Put, Room, Store, Word};

/// The deliberate fault that is switched on.
pub static FAULT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn fault(n: u32) -> bool {
    FAULT.load(std::sync::atomic::Ordering::Relaxed) == n
}
pub use store::{index_of, names, Attrs, BytesInfo, Callable, Class, Cursor, ErrorKind, Key, Kind, OutOfMemory, Own, Put, Room, Store, Word};
