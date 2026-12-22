//! sg-vm: the interpreter (SG3, see docs/design/SG3-INTERPRETER.md).
//!
//! [`Vm`] runs verified bytecode against a [`Store`], the trait that stands between the interpreter and the heap and
//! object model. [`model`] is a store in safe code that moves everything on demand; it serves until the real one is
//! attached and stays as its test double.
#![forbid(unsafe_code)]

mod convert;
mod interp;
pub mod model;
mod store;

pub use convert::{number_to_string, string_to_number, to_int32};
pub use interp::{Counts, Halt, Program, Seen, Vm, FUEL};
pub use store::{Callable, ErrorKind, Kind, OutOfMemory, Store, Word};
