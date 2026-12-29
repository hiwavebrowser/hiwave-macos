//! sg-vm: the interpreter (SG3, see docs/design/SG3-INTERPRETER.md).
//!
//! [`Vm`] runs verified bytecode against a [`Store`], the trait that stands between the interpreter and the heap and
//! object model. [`model`] is a store in safe code that moves everything on demand; it serves until the real one is
//! attached and stays as its test double. Native code, the built-in library included, works through a [`Scope`].
#![forbid(unsafe_code)]

mod async_fn;
mod async_gen;
mod attached;
mod convert;
mod dispose;
mod elements;
mod embed;
mod generator;
mod host;
mod interp;
mod iterate;
mod jobs;
pub mod model;
mod numeric;
mod proxy;
mod regexp;
mod registers;
mod runtime;
mod scope;
mod store;
mod text_add;
pub mod typed;
mod word_value;

pub use generator::Sent;
pub use convert::{is_space, number_to_string, string_fits, string_to_number, to_int32, with_number_text, MAX_STRING_LENGTH};
pub use embed::{DynamicImport, DynamicImportWith, Persistent, RealmId};
pub use host::{Collate, Collation, Host, Normalize, Retag, Segment, Side, SortCompare, TagForm, Zone};
pub use interp::{Counts, ErrorCapture, Halt, Hint, ModuleId, NativeFn, ScriptOrigin, Seen, ThrowFrame, ThrowSite, Vm, FUEL};
pub use jobs::{Promises, Resume};
pub use proxy::Refusal;
pub use registers::{intrinsic, is_agent_register, kept};
pub use scope::{Args, Local, Property, Scope};
pub use store::{index_of, names, Attrs, BytesInfo, Callable, Class, Cursor, ErrorKind, Key, Kind, OutOfMemory, Own, Put, Room, Store, Word, MOST_BYTES};
pub use sg_bytecode::DynamicFunctionKind;
pub use typed::View;
