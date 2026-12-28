//! Iterative compilation of left-nested binary and postfix expression chains.
//!
//! Left-nested chains (`1+1+...`, `o.a.a...`, `f()()...`, `o.f().a...`) can reach
//! thousands of links within the parser's stack budget. Compiling them iteratively
//! keeps both Rust stack depth and VM temporary register usage O(1) instead of O(N).

use super::*;
use crate::func::Part;
use boa_ast::expression::TaggedTemplate;

enum PostfixStep<'a> {
    Member(&'a SimplePropertyAccess),
    Call(&'a Call),
    MethodCall(&'a SimplePropertyAccess, &'a Call),
    Tag(&'a TaggedTemplate),
    MethodTag(&'a SimplePropertyAccess, &'a TaggedTemplate),
}

fn unwrap_parens(mut e: &Expression) -> &Expression {
    while let Expression::Parenthesized(p) = e {
        e = p.expression();
    }
    e
}

fn is_plain_binary(op: BinaryOp) -> bool {
    !matches!(op, BinaryOp::Comma | BinaryOp::Logical(_))
}

impl Body<'_, '_> {
    /// Iterative `effect` for left-nested comma chains (`a, b, c, ...`).
    pub(super) fn comma_effect(&mut self, b: &Binary) -> R {
        let mut items = vec![b.rhs()];
        let mut cur = unwrap_parens(b.lhs());
        while let Expression::Binary(inner) = cur {
            if inner.op() != BinaryOp::Comma {
                break;
            }
            items.push(inner.rhs());
            cur = unwrap_parens(inner.lhs());
        }
        self.effect(cur)?;
        for item in items.into_iter().rev() {
            self.effect(item)?;
        }
        Ok(())
    }

    /// Iterative binary compilation for left-nested comma, logical, and arithmetic/relational chains.
    pub(super) fn binary_chain(&mut self, b: &Binary, d: u8) -> R {
        match b.op() {
            BinaryOp::Comma => {
                let mut rest = vec![b.rhs()];
                let mut cur = unwrap_parens(b.lhs());
                while let Expression::Binary(inner) = cur {
                    if inner.op() != BinaryOp::Comma {
                        break;
                    }
                    rest.push(inner.rhs());
                    cur = unwrap_parens(inner.lhs());
                }
                self.effect(cur)?;
                let last = rest.remove(0);
                for mid in rest.into_iter().rev() {
                    self.effect(mid)?;
                }
                self.expr_to(last, d)
            }
            BinaryOp::Logical(op) => {
                let mut rest = vec![b.rhs()];
                let mut cur = unwrap_parens(b.lhs());
                while let Expression::Binary(inner) = cur {
                    if inner.op() != BinaryOp::Logical(op) {
                        break;
                    }
                    rest.push(inner.rhs());
                    cur = unwrap_parens(inner.lhs());
                }
                let end = self.asm.label();
                self.expr_to(cur, d)?;
                for rhs in rest.into_iter().rev() {
                    self.short_circuit(op, d, end);
                    self.expr_to(rhs, d)?;
                }
                self.asm.bind(end);
                Ok(())
            }
            op => {
                let mut spine = vec![(op, b.rhs())];
                let mut cur = unwrap_parens(b.lhs());
                while let Expression::Binary(inner) = cur {
                    if !is_plain_binary(inner.op()) {
                        break;
                    }
                    spine.push((inner.op(), inner.rhs()));
                    cur = unwrap_parens(inner.lhs());
                }
                if spine.len() == 1 {
                    let a = self.operand(b.lhs(), b.rhs())?;
                    return self.arithmetic_with(op, d, a, b.rhs());
                }
                let top = self.top;
                let acc = self.temp()?;
                self.expr_to(cur, acc)?;
                for (step_op, rhs) in spine.into_iter().rev() {
                    let step_top = self.top;
                    self.arithmetic_with(step_op, acc, acc, rhs)?;
                    self.top = step_top;
                }
                self.asm.emit(Op::Move { d, a: acc });
                self.top = top;
                Ok(())
            }
        }
    }

    /// Tries to compile a left-nested chain of member accesses, calls, and tagged templates iteratively.
    /// Returns `Ok(true)` if handled as a multi-step chain, or `Ok(false)` to fall back to the single-step path.
    pub(super) fn try_postfix_chain(&mut self, root: &Expression, d: u8) -> R<bool> {
        let mut steps = Vec::new();
        let mut cur = root;
        loop {
            cur = unwrap_parens(cur);
            match cur {
                Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                    steps.push(PostfixStep::Member(p));
                    cur = p.target();
                }
                Expression::Call(c) => {
                    let f = unwrap_parens(c.function());
                    match f {
                        Expression::Identifier(_)
                        | Expression::PropertyAccess(PropertyAccess::Super(_) | PropertyAccess::Private(_))
                        | Expression::Optional(_) => break,
                        Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                            steps.push(PostfixStep::MethodCall(p, c));
                            cur = p.target();
                        }
                        _ => {
                            steps.push(PostfixStep::Call(c));
                            cur = f;
                        }
                    }
                }
                Expression::TaggedTemplate(t) => {
                    let f = unwrap_parens(t.tag());
                    match f {
                        Expression::Identifier(_)
                        | Expression::PropertyAccess(PropertyAccess::Super(_) | PropertyAccess::Private(_))
                        | Expression::Optional(_) => break,
                        Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                            steps.push(PostfixStep::MethodTag(p, t));
                            cur = p.target();
                        }
                        _ => {
                            steps.push(PostfixStep::Tag(t));
                            cur = f;
                        }
                    }
                }
                _ => break,
            }
        }
        if steps.len() <= 1 {
            return Ok(false);
        }
        let top = self.top;
        let acc = self.temp()?;
        self.expr_to(cur, acc)?;
        for step in steps.into_iter().rev() {
            let step_top = self.top;
            match step {
                PostfixStep::Member(p) => {
                    self.mark(p);
                    self.member(p.field(), acc, acc)?;
                }
                PostfixStep::Call(c) => {
                    self.mark(c);
                    let (w, this) = (self.temp()?, self.temp()?);
                    self.asm.emit(Op::Move { d: w, a: acc });
                    self.undefined(this);
                    self.emit_call_args(c, c.span().start(), w, this, acc)?;
                }
                PostfixStep::MethodCall(p, c) => {
                    self.mark(c);
                    let (w, this) = (self.temp()?, self.temp()?);
                    self.asm.emit(Op::Move { d: this, a: acc });
                    self.member(p.field(), this, w)?;
                    self.emit_call_args(c, p.field().span().start(), w, this, acc)?;
                }
                PostfixStep::Tag(t) => {
                    self.mark(t);
                    let (w, this) = (self.temp()?, self.temp()?);
                    self.asm.emit(Op::Move { d: w, a: acc });
                    self.undefined(this);
                    self.emit_tag_args(t, w, acc)?;
                }
                PostfixStep::MethodTag(p, t) => {
                    self.mark(t);
                    let (w, this) = (self.temp()?, self.temp()?);
                    self.asm.emit(Op::Move { d: this, a: acc });
                    self.member(p.field(), this, w)?;
                    self.emit_tag_args(t, w, acc)?;
                }
            }
            self.top = step_top;
        }
        self.asm.emit(Op::Move { d, a: acc });
        self.top = top;
        Ok(true)
    }

    fn emit_call_args(&mut self, c: &Call, at: boa_ast::Position, w: u8, this: u8, d: u8) -> R {
        if Self::spreads(c.args()) {
            let list = self.argument_list(c.args())?;
            self.asm.position(at.line_number(), self.unit.source.column(at.line_number(), at.column_number()));
            self.asm.emit(Op::CallList { d, f: w, this, list });
            return Ok(());
        }
        let argc = self.arguments(c.args())?;
        self.asm.position(at.line_number(), self.unit.source.column(at.line_number(), at.column_number()));
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d, w, argc, fb });
        Ok(())
    }

    fn emit_tag_args(&mut self, t: &TaggedTemplate, w: u8, d: u8) -> R {
        let strings = self.temp()?;
        let parts = t.cookeds().iter().zip(t.raws());
        let parts = parts
            .map(|(cooked, raw)| Ok(Part { cooked: cooked.map(|s| self.name(s)).transpose()?, raw: self.name(*raw)? }))
            .collect::<R<Box<[Part]>>>()?;
        let place = self.asm.template(parts)?;
        self.asm.emit(Op::LoadTemplate { d: strings, t: place });
        let argc = self.arguments(t.exprs())?.checked_add(1).ok_or(CompileError::TooLarge)?;
        let at = t.span().start();
        self.asm.position(at.line_number(), self.unit.source.column(at.line_number(), at.column_number()));
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d, w, argc, fb });
        Ok(())
    }
}
