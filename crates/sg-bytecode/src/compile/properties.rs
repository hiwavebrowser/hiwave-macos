//! Property references, literals, optional chains and conditions.

use super::*;

impl<'a> Body<'a, '_> {
    /// As `expr`, in a register that keeps its value whatever is evaluated next, when `risky` says that could assign.
    pub(super) fn held(&mut self, e: &Expression, risky: bool) -> R<u8> {
        let mut inner = e;
        while let Expression::Parenthesized(p) = inner {
            inner = p.expression();
        }
        if risky && matches!(inner, Expression::Identifier(_)) {
            let d = self.temp()?;
            self.expr_to(e, d)?;
            return Ok(d);
        }
        self.expr(e)
    }

    /// Evaluates the object and key of a property access. `risky`: something evaluated before it is used may assign
    /// to variables. `twice`: it is read and then written, so its key is converted once here.
    pub(super) fn reference(&mut self, p: &SimplePropertyAccess, risky: bool, twice: bool) -> R<Ref> {
        match p.field() {
            PropertyAccessField::Const(id) => Ok(Ref::Named(self.held(p.target(), risky)?, self.name(id.sym())?)),
            PropertyAccessField::Expr(e) => {
                let o = self.held(p.target(), risky || may_assign(e))?;
                let mut k = self.held(e, risky)?;
                if twice {
                    let t = self.temp()?;
                    self.asm.emit(Op::CheckObject { a: o });
                    self.asm.emit(Op::ToKey { d: t, a: k });
                    k = t;
                }
                Ok(Ref::Keyed(o, k))
            }
        }
    }

    /// The object and name of `o.#x`.
    pub(super) fn private_reference(&mut self, p: &PrivatePropertyAccess, risky: bool) -> R<Ref> {
        let o = self.held(p.target(), risky)?;
        let k = self.temp()?;
        self.private_name(p.field().description(), k)?;
        Ok(Ref::Private(o, k))
    }

    /// As [`Body::reference`], for any property but one of `super`.
    pub(super) fn reference_of(&mut self, p: &PropertyAccess, risky: bool, twice: bool) -> R<Ref> {
        match p {
            PropertyAccess::Simple(p) => self.reference(p, risky, twice),
            PropertyAccess::Private(p) => self.private_reference(p, risky),
            PropertyAccess::Super(_) => unsupported("super"),
        }
    }

    pub(super) fn load(&mut self, r: Ref, d: u8) -> R {
        let fb = self.asm.feedback()?;
        self.asm.emit(match r {
            Ref::Named(o, name) => Op::GetProp { d, o, name, fb },
            Ref::Keyed(o, k) => Op::GetElem { d, o, k, fb },
            Ref::Private(o, k) => Op::GetPrivate { d, o, k },
        });
        Ok(())
    }

    pub(super) fn store(&mut self, r: Ref, a: u8) -> R {
        let fb = self.asm.feedback()?;
        self.asm.emit(match r {
            Ref::Named(o, name) => Op::SetProp { o, name, a, fb },
            Ref::Keyed(o, k) => Op::SetElem { o, k, a, fb },
            Ref::Private(o, k) => Op::SetPrivate { o, k, a },
        });
        Ok(())
    }

    pub(super) fn assign_property(&mut self, p: &PropertyAccess, a: &Assign, d: Option<u8>) -> R {
        let risky = may_assign(a.rhs());
        match a.op() {
            AssignOp::Assign => {
                let r = self.reference_of(p, risky, false)?;
                let t = self.or_temp(d)?;
                self.expr_to(a.rhs(), t)?;
                self.store(r, t)
            }
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                let r = self.reference_of(p, risky, true)?;
                let t = self.or_temp(d)?;
                let end = self.asm.label();
                self.load(r, t)?;
                let op = match a.op() {
                    AssignOp::BoolAnd => LogicalOp::And,
                    AssignOp::BoolOr => LogicalOp::Or,
                    _ => LogicalOp::Coalesce,
                };
                self.short_circuit(op, t, end);
                self.expr_to(a.rhs(), t)?;
                self.store(r, t)?;
                self.asm.bind(end);
                Ok(())
            }
            op => {
                let r = self.reference_of(p, risky, true)?;
                let old = self.temp()?;
                self.load(r, old)?;
                let t = self.or_temp(d)?;
                self.arithmetic_with(compound(op), t, old, a.rhs())?;
                self.store(r, t)
            }
        }
    }

    /// `a?.b`, `a?.[k]` and `a?.()`: `undefined` as soon as a link marked optional finds `undefined` or `null`.
    pub(super) fn optional(&mut self, o: &Optional, d: u8) -> R {
        // A call window: the value so far, and the object it was read from.
        let (v, this) = (self.temp()?, self.temp()?);
        self.optional_into(o, v, this)?;
        self.asm.emit(Op::Move { d, a: v });
        Ok(())
    }

    /// The chain's value in `v` and, in the register after it, the object that value was read from (`undefined`
    /// when it was not read from one). The two are a call window: a chain that is then called, in parentheses or by
    /// a further chain, is called on that object.
    pub(super) fn optional_into(&mut self, o: &Optional, v: u8, this: u8) -> R {
        let (short, end) = (self.asm.label(), self.asm.label());
        let mut target = o.target();
        while let Expression::Parenthesized(p) = target {
            target = p.expression();
        }
        match target {
            Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                self.expr_to(p.target(), this)?;
                self.member(p.field(), this, v)?;
            }
            Expression::PropertyAccess(PropertyAccess::Private(p)) => {
                self.expr_to(p.target(), this)?;
                let k = self.temp()?;
                self.private_name(p.field().description(), k)?;
                self.asm.emit(Op::GetPrivate { d: v, o: this, k });
                self.free(k);
            }
            Expression::PropertyAccess(_) => return unsupported("super"),
            Expression::Optional(inner) => self.optional_into(inner, v, this)?,
            e => {
                self.expr_to(e, v)?;
                self.undefined(this);
            }
        }
        for link in o.chain() {
            if link.shorted() {
                self.asm.jump(Op::JumpNullish { a: v, to: 0 }, short);
            }
            match link.kind() {
                OptionalOperationKind::SimplePropertyAccess { field } => {
                    self.asm.emit(Op::Move { d: this, a: v });
                    self.member(field, this, v)?;
                }
                OptionalOperationKind::PrivatePropertyAccess { field } => {
                    self.asm.emit(Op::Move { d: this, a: v });
                    let k = self.temp()?;
                    self.private_name(field.description(), k)?;
                    self.asm.emit(Op::GetPrivate { d: v, o: this, k });
                    self.free(k);
                }
                OptionalOperationKind::Call { args } => {
                    let top = self.top;
                    let argc = self.arguments(args)?;
                    let fb = self.asm.feedback()?;
                    self.asm.emit(Op::Call { d: v, w: v, argc, fb });
                    self.top = top;
                    self.undefined(this);
                }
            }
        }
        self.asm.jump(Op::Jump { to: 0 }, end);
        self.asm.bind(short);
        // Nothing can be called on `undefined`, so what the next register holds no longer matters.
        self.undefined(v);
        self.asm.bind(end);
        Ok(())
    }

    pub(super) fn array_literal(&mut self, a: &ArrayLiteral, d: u8) -> R {
        self.asm.emit(Op::NewArray { d });
        for element in a.as_ref() {
            match element {
                None => self.asm.emit(Op::PushHole { o: d }),
                Some(e) => self.element(e, d)?,
            }
        }
        Ok(())
    }

    pub(super) fn object_literal(&mut self, o: &ObjectLiteral, d: u8) -> R {
        self.asm.emit(Op::NewObject { d });
        for property in o.properties() {
            let top = self.top;
            match property {
                PropertyDefinition::IdentifierReference(id) => {
                    let a = self.read(id.sym(), None)?;
                    let (name, fb) = (self.name(id.sym())?, self.asm.feedback()?);
                    self.asm.emit(Op::DefineProp { o: d, name, a, fb });
                }
                PropertyDefinition::Property(PropertyName::Literal(id), e) if self.unit.text(id.sym()) == "__proto__" => {
                    let a = self.expr(e)?;
                    self.asm.emit(Op::SetProto { o: d, a });
                }
                PropertyDefinition::Property(PropertyName::Literal(id), e) => {
                    let a = self.temp()?;
                    self.expr_to(e, a)?;
                    let (name, fb) = (self.name(id.sym())?, self.asm.feedback()?);
                    self.asm.emit(Op::DefineProp { o: d, name, a, fb });
                }
                PropertyDefinition::Property(PropertyName::Computed(key), e) => {
                    let (k, a) = (self.temp()?, self.temp()?);
                    self.expr_to(key, k)?;
                    self.asm.emit(Op::ToKey { d: k, a: k });
                    self.named_value(e, k, a)?;
                    self.asm.emit(Op::DefineElem { o: d, k, a });
                }
                PropertyDefinition::MethodDefinition(m) => {
                    if m.contains_direct_eval() {
                        return unsupported("direct eval");
                    }
                    match m.kind() {
                        MethodDefinitionKind::Ordinary | MethodDefinitionKind::Get | MethodDefinitionKind::Set => {}
                        MethodDefinitionKind::Generator => return unsupported("generator"),
                        MethodDefinitionKind::Async | MethodDefinitionKind::AsyncGenerator => return unsupported("async function"),
                    }
                    let (k, a) = (self.temp()?, self.temp()?);
                    match m.name() {
                        PropertyName::Literal(id) => {
                            let name = self.name(id.sym())?;
                            self.asm.emit(Op::LoadConst { d: k, k: name });
                        }
                        PropertyName::Computed(key) => {
                            self.expr_to(key, k)?;
                            self.asm.emit(Op::ToKey { d: k, a: k });
                        }
                    }
                    let (prefix, kind) = match m.kind() {
                        MethodDefinitionKind::Get => ("get ", 1),
                        MethodDefinitionKind::Set => ("set ", 2),
                        _ => ("", 0),
                    };
                    let literal = m.name().literal().map(|id| id.sym());
                    self.closure(literal, prefix, false, false, true, m.parameters(), m.body(), m.scopes(), None, a)?;
                    if literal.is_none() {
                        self.asm.emit(Op::NameFunction { f: a, k, kind });
                    }
                    self.asm.emit(match m.kind() {
                        MethodDefinitionKind::Get => Op::DefineGetter { o: d, k, a },
                        MethodDefinitionKind::Set => Op::DefineSetter { o: d, k, a },
                        _ => Op::DefineElem { o: d, k, a },
                    });
                }
                PropertyDefinition::SpreadObject(e) => {
                    let top = self.top;
                    let a = self.expr(e)?;
                    self.asm.emit(Op::CopyProps { o: d, a });
                    self.top = top;
                }
                PropertyDefinition::CoverInitializedName(..) => return unsupported("expression"),
            }
            self.top = top;
        }
        Ok(())
    }

    // ---- conditions ----

    /// Jumps to `to` when the truth of `e` is `when`, and goes on otherwise.
    pub(super) fn branch(&mut self, e: &Expression, to: Label, when: bool) -> R {
        let top = self.top;
        match e {
            Expression::Parenthesized(p) => self.branch(p.expression(), to, when)?,
            Expression::Unary(u) if u.op() == UnaryOp::Not => self.branch(u.target(), to, !when)?,
            Expression::Literal(l) if matches!(l.kind(), LiteralKind::Bool(_)) => {
                if *l.kind() == LiteralKind::Bool(when) {
                    self.asm.jump(Op::Jump { to: 0 }, to);
                }
            }
            Expression::Binary(b) => match b.op() {
                // `a && b` is false when either is; `a || b` is true when either is.
                BinaryOp::Logical(op @ (LogicalOp::And | LogicalOp::Or)) => {
                    let decides = op == LogicalOp::Or;
                    if decides == when {
                        self.branch(b.lhs(), to, when)?;
                        self.branch(b.rhs(), to, when)?;
                    } else {
                        let on = self.asm.label();
                        self.branch(b.lhs(), on, decides)?;
                        self.branch(b.rhs(), to, when)?;
                        self.asm.bind(on);
                    }
                }
                BinaryOp::Relational(op) if !matches!(op, RelationalOp::In | RelationalOp::InstanceOf) => {
                    let x = self.operand(b.lhs(), b.rhs())?;
                    let y = self.expr(b.rhs())?;
                    self.compare_branch(op, x, y, to, when)?;
                }
                _ => self.branch_on_value(e, to, when)?,
            },
            _ => self.branch_on_value(e, to, when)?,
        }
        self.top = top;
        Ok(())
    }

    pub(super) fn branch_on_value(&mut self, e: &Expression, to: Label, when: bool) -> R {
        let a = self.expr(e)?;
        self.asm.jump(if when { Op::JumpTrue { a, to: 0 } } else { Op::JumpFalse { a, to: 0 } }, to);
        Ok(())
    }

    pub(super) fn compare_branch(&mut self, op: RelationalOp, a: u8, b: u8, target: Label, when: bool) -> R {
        if !self.try_.fuse {
            let t = self.temp()?;
            self.arithmetic(BinaryOp::Relational(op), t, a, b)?;
            self.asm.jump(if when { Op::JumpTrue { a: t, to: 0 } } else { Op::JumpFalse { a: t, to: 0 } }, target);
            self.free(t);
            return Ok(());
        }
        let (to, fb) = (0, self.asm.feedback()?);
        let op = match (op, when) {
            (RelationalOp::Equal, true) | (RelationalOp::NotEqual, false) => Op::JumpEq { a, b, to, fb },
            (RelationalOp::Equal, false) | (RelationalOp::NotEqual, true) => Op::JumpNe { a, b, to, fb },
            (RelationalOp::StrictEqual, true) | (RelationalOp::StrictNotEqual, false) => Op::JumpStrictEq { a, b, to, fb },
            (RelationalOp::StrictEqual, false) | (RelationalOp::StrictNotEqual, true) => Op::JumpStrictNe { a, b, to, fb },
            (RelationalOp::LessThan, true) => Op::JumpLt { a, b, to, fb },
            (RelationalOp::LessThan, false) => Op::JumpNotLt { a, b, to, fb },
            (RelationalOp::LessThanOrEqual, true) => Op::JumpLe { a, b, to, fb },
            (RelationalOp::LessThanOrEqual, false) => Op::JumpNotLe { a, b, to, fb },
            (RelationalOp::GreaterThan, true) => Op::JumpGt { a, b, to, fb },
            (RelationalOp::GreaterThan, false) => Op::JumpNotGt { a, b, to, fb },
            (RelationalOp::GreaterThanOrEqual, true) => Op::JumpGe { a, b, to, fb },
            (RelationalOp::GreaterThanOrEqual, false) => Op::JumpNotGe { a, b, to, fb },
            (RelationalOp::In | RelationalOp::InstanceOf, _) => return unsupported("in"),
        };
        self.asm.jump(op, target);
        Ok(())
    }
}
