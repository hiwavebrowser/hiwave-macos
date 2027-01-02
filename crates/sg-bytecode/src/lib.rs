//! sg-bytecode: the instruction set, its text form and its verifier.
//!
//! An [`Op`] is a Rust enum of 8 bytes, so a slice of them is the code: every index is an instruction boundary, an
//! unknown opcode cannot exist, and the interpreter's `match` is exhaustive. [`verify`] checks what the type cannot:
//! registers, jump targets, table indices, how handlers nest and that control never runs off the end. What it
//! leaves to run time is listed with it.
#![forbid(unsafe_code)]

mod asm;
mod compile;
mod func;
mod module;
mod op;
mod text;
mod verify;

pub use asm::{AsmError, Assembler, Label};
pub use compile::{compile, compile_direct_eval, compile_dynamic_function, compile_module, compile_script, CompileError, DynamicFunctionKind};
pub use func::{Const, EvalBinding, EvalBindingKind, EvalScope, EvalSite, Flags, Function, Handler, Part, Position, MAX_BIGINT_LIMBS, SHARED_FEEDBACK};
pub use module::{Import, Indirect, Local, Module, Name, Wanted};
pub use op::{Imm, Op, Operand};
pub use text::{assemble, ParseError};
pub use verify::{verify, Fault, VerifyError};

/// Registers an instruction can name. A function with more locals keeps the rest in far registers.
pub const NEAR: usize = 256;
