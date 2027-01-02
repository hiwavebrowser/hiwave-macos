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
mod listing;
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
pub use interp::{Counts, ErrorCapture, Halt, Hint, LoadedModule, ModuleId, NativeFn, ScriptOrigin, Seen, ThrowFrame, ThrowSite, Vm, FUEL};
pub use jobs::{Promises, Resume};
pub use listing::Listing;
pub use proxy::Refusal;
pub use registers::{intrinsic, is_agent_register, kept};
pub use scope::{Args, Local, Named, Property, Scope, ScriptFrame, StackFrame};
pub use store::{
    index_of, names, Attrs, BytesInfo, CallIc, CallIcSlot, Callable, Class, Cursor, ErrorKind, Key, Kind, Listed, OutOfMemory,
    Own, PropIc, PropIcSlot, Put, Room, ShapeNow, Store, Word, CALL_IC_LEXICAL, CALL_IC_NEEDS_THIS_OBJ, DESCRIPTOR_FIELDS,
    IC_ARRAY_LENGTH, IC_ELEM_DENSE, IC_ELEM_TYPED, IC_EMPTY, IC_FLAG_OVERFLOW, IC_FLAG_WRITABLE, IC_KEYED_OWN_INLINE, IC_KEYED_OWN_OVERFLOW,
    IC_OWN_INLINE, IC_OWN_OVERFLOW, IC_PROTO_DATA, IC_PROTO_GETTER, IC_PROTO_MISSING, IC_PROTO_SETTER,
    IC_STRING_LENGTH, IC_STRING_PROTO_DATA,
    IC_TRANSITION_INLINE, IC_TRANSITION_OVERFLOW, MOST_BYTES,
};
pub use sg_bytecode::DynamicFunctionKind;
pub use typed::View;
