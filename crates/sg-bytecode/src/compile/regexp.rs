//! A regular expression in the program's text: its mistakes are the program's, found before any of it runs.
use super::{unsupported, CompileError, R};
use boa_ast::expression::RegExpLiteral;
use boa_interner::Interner;
use sg_regexp::{check, Flags, Refused};

/// The flags as the instruction has them.
pub(super) fn flags(interner: &Interner, literal: &RegExpLiteral) -> R<i32> {
    let text = |name| interner.resolve_expect(name).utf16();
    let Some(flags) = Flags::parse(text(literal.flags())) else {
        return Err(CompileError::Syntax("Invalid regular expression flags".to_owned()));
    };
    match check(text(literal.pattern()), flags) {
        Ok(_) => Ok(flags.bits().into()),
        Err(Refused::NotBuilt) => unsupported("this regular expression"),
        Err(Refused::Syntax(wrong)) => {
            let letters: String = flags.letters().collect();
            let pattern = String::from_utf16_lossy(text(literal.pattern()));
            Err(CompileError::Syntax(format!("Invalid regular expression: /{pattern}/{letters}: {wrong}")))
        }
    }
}
