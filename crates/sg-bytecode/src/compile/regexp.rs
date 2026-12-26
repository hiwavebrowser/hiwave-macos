//! A regular expression in the program's text: its mistakes are the program's, found before any of it runs.
use super::{unsupported, CompileError, R};
use boa_ast::expression::RegExpLiteral;
use boa_ast::visitor::{VisitWith, Visitor};
use boa_ast::Script;
use boa_interner::Interner;
use sg_regexp::{check, Flags, Refused};
use std::ops::ControlFlow;

/// Checks every regular expression literal in `script` before compilation begins, so syntax errors inside unbuilt
/// constructs (such as `async` functions) still report early as `SyntaxError`.
pub(super) fn check_all(interner: &Interner, script: &Script) -> R {
    struct Check<'a>(&'a Interner);
    impl<'ast> Visitor<'ast> for Check<'_> {
        type BreakTy = CompileError;
        fn visit_reg_exp_literal(&mut self, node: &'ast RegExpLiteral) -> ControlFlow<CompileError> {
            match flags(self.0, node) {
                Ok(_) | Err(CompileError::Unsupported(_)) => ControlFlow::Continue(()),
                Err(err) => ControlFlow::Break(err),
            }
        }
    }
    match script.visit_with(&mut Check(interner)) {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(err) => Err(err),
    }
}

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
