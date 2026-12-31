//! Where in the source an instruction stands, as Chrome 148 places an error made there: a property at its name, a call
//! at the called name, `throw`, `delete`, `in` and `=` at the word itself
//! (`docs/diagnostics/2026-12-30/js_error_positions`).

use super::*;

/// The place of `c`, a call of `function` (no parentheses around it): the called name, or the `(` when there is none.
/// The parser's span of a call starts at the `(`.
pub(super) fn called_at(function: &Expression, c: &Call) -> boa_ast::Position {
    match function {
        Expression::Identifier(id) => id.span().start(),
        Expression::PropertyAccess(PropertyAccess::Simple(p)) => match p.field() {
            PropertyAccessField::Const(id) => id.span().start(),
            PropertyAccessField::Expr(_) => c.span().start(),
        },
        _ => c.span().start(),
    }
}

/// The part of `e` that is written first.
fn leftmost(mut e: &Expression) -> &Expression {
    loop {
        e = match e {
            Expression::Call(c) => c.function(),
            Expression::TaggedTemplate(t) => t.tag(),
            Expression::PropertyAccess(PropertyAccess::Simple(p)) => p.target(),
            Expression::PropertyAccess(PropertyAccess::Private(p)) => p.target(),
            Expression::Optional(o) => o.target(),
            Expression::Binary(b) => b.lhs(),
            Expression::Conditional(c) => c.condition(),
            _ => return e,
        };
    }
}

impl Body<'_, '_> {
    /// Records the source position of `e` for stack traces and error locations.
    pub(super) fn mark(&mut self, e: &Expression) {
        self.mark_at(e.span().start());
    }

    pub(super) fn mark_at(&mut self, at: boa_ast::Position) {
        self.asm.position(at.line_number(), self.unit.source.column(at.line_number(), at.column_number()));
    }

    /// What comes next is placed at `token`, which stands before `e`; at `e` when something else does.
    pub(super) fn mark_before(&mut self, e: &Expression, token: &str) {
        let at = leftmost(e).span().start();
        match self.unit.source.before(at.line_number(), at.column_number(), token) {
            Some((line, column)) => self.asm.position(line, column),
            None => self.mark(e),
        }
    }

    /// A property is read where its name, or the `[` before its key, stands.
    pub(super) fn mark_field(&mut self, field: &PropertyAccessField) {
        match field {
            PropertyAccessField::Const(id) => self.mark_at(id.span().start()),
            PropertyAccessField::Expr(e) => self.mark_before(e, "["),
        }
    }

    /// The operators that refuse what stands after them.
    pub(super) fn mark_operator(&mut self, op: BinaryOp, rhs: &Expression) {
        match op {
            BinaryOp::Relational(RelationalOp::In) => self.mark_before(rhs, "in"),
            BinaryOp::Relational(RelationalOp::InstanceOf) => self.mark_before(rhs, "instanceof"),
            _ => {}
        }
    }
}
