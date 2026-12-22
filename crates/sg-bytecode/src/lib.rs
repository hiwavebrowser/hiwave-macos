//! sg-bytecode: the instruction set, its text form and its verifier (SG3, see docs/design/SG3-INTERPRETER.md).
//!
//! An [`Op`] is a Rust enum of 8 bytes, so a slice of them is the code: every index is an instruction boundary, an
//! unknown opcode cannot exist, and the interpreter's `match` is exhaustive. [`verify`] checks what the type cannot:
//! registers, jump targets, table indices and that control never runs off the end.
#![forbid(unsafe_code)]

mod asm;
mod compile;
mod func;
mod op;
mod text;
mod verify;

pub use asm::{AsmError, Assembler, Label};
pub use compile::{compile, CompileError};
pub use func::{Const, Flags, Function, Handler, Position};
pub use op::{Imm, Op, Operand};
pub use text::{assemble, ParseError};
pub use verify::{verify, Fault, VerifyError};

/// Registers an instruction can name. A function with more locals keeps the rest in far registers.
pub const NEAR: usize = 256;
