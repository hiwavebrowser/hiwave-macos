//! Expressions.

use super::*;

impl<'a> Body<'a, '_> {
    /// The value of `e`: a variable's own register, or a new temporary.
    pub(super) fn expr(&mut self, e: &Expression) -> R<u8> {
        match e {
            Expression::Parenthesized(p) => self.expr(p.expression()),
            Expression::Identifier(id) => self.read(id.sym(), None),
            _ => {
                let d = self.temp()?;
                self.expr_to(e, d)?;
                Ok(d)
            }
        }
    }

    /// As `expr`, for an operand that must keep its value while `later` is evaluated.
    pub(super) fn operand(&mut self, e: &Expression, later: &Expression) -> R<u8> {
        let mut inner = e;
        while let Expression::Parenthesized(p) = inner {
            inner = p.expression();
        }
        if matches!(inner, Expression::Identifier(_)) && may_assign(later) {
            let d = self.temp()?;
            self.expr_to(e, d)?;
            return Ok(d);
        }
        self.expr(e)
    }

    /// Evaluates `e` and drops the value.
    pub(super) fn effect(&mut self, e: &Expression) -> R {
        let top = self.top;
        match e {
            Expression::Parenthesized(p) => self.effect(p.expression())?,
            Expression::Update(u) => {
                self.update(u, None)?;
            }
            Expression::Assign(a) => self.assign(a, None)?,
            Expression::Binary(b) if b.op() == BinaryOp::Comma => {
                self.effect(b.lhs())?;
                self.effect(b.rhs())?;
            }
            _ => {
                self.expr(e)?;
            }
        }
        self.top = top;
        Ok(())
    }

    /// Evaluates `e` into `d`. Unless `writes_last(e)`, `d` may be written early and must not be a variable `e` reads.
    pub(super) fn expr_to(&mut self, e: &Expression, d: u8) -> R {
        let top = self.top;
        match e {
            Expression::Parenthesized(p) => self.expr_to(p.expression(), d)?,
            Expression::Identifier(id) => {
                self.read(id.sym(), Some(d))?;
            }
            Expression::This(_) => self.this_to(d)?,
            Expression::Literal(l) => self.literal(l.kind(), d)?,
            Expression::FunctionExpression(f) => {
                if f.contains_direct_eval() {
                    return unsupported("direct eval");
                }
                self.closure(f.name().map(Identifier::sym), "", f.has_binding_identifier(), false, false, f.parameters(), f.body(), f.scopes(), f.name_scope(), d)?;
            }
            Expression::ArrowFunction(f) => {
                if f.contains_direct_eval() {
                    return unsupported("direct eval");
                }
                self.closure(f.name().map(Identifier::sym), "", false, true, false, f.parameters(), f.body(), f.scopes(), None, d)?;
            }
            Expression::TemplateLiteral(t) => self.template(t.elements(), d)?,
            Expression::Unary(u) => self.unary(u.op(), u.target(), d)?,
            Expression::Update(u) => {
                self.update(u, Some(d))?;
            }
            Expression::Binary(b) => self.binary(b, d)?,
            Expression::Assign(a) => self.assign(a, Some(d))?,
            Expression::Conditional(c) => {
                let (no, end) = (self.asm.label(), self.asm.label());
                self.branch(c.condition(), no, false)?;
                self.expr_to(c.if_true(), d)?;
                self.asm.jump(Op::Jump { to: 0 }, end);
                self.asm.bind(no);
                self.expr_to(c.if_false(), d)?;
                self.asm.bind(end);
            }
            Expression::Call(c) => self.call(c, d)?,
            Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                let r = self.reference(p, false, false)?;
                self.load(r, d)?;
            }
            Expression::PropertyAccess(PropertyAccess::Super(s)) => {
                let top = self.top;
                let (o, k, this) = self.super_reference(s.field())?;
                self.asm.emit(Op::GetWith { d, o, k, this });
                self.top = top;
            }
            Expression::SuperCall(s) => self.super_call(s.arguments(), d)?,
            Expression::PropertyAccess(PropertyAccess::Private(p)) => {
                let r = self.private_reference(p, false)?;
                self.load(r, d)?;
            }
            Expression::BinaryInPrivate(b) => {
                let o = self.expr(b.rhs())?;
                let k = self.temp()?;
                self.private_name(b.lhs().description(), k)?;
                self.asm.emit(Op::HasPrivate { d, o, k });
            }
            Expression::Optional(o) => self.optional(o, d)?,
            Expression::ArrayLiteral(a) => self.array_literal(a, d)?,
            Expression::ObjectLiteral(o) => self.object_literal(o, d)?,
            Expression::RegExpLiteral(_) => return unsupported("regular expression"),
            Expression::ClassExpression(c) => self.class(&ClassParts::from(&**c), None, d)?,
            Expression::New(n) => {
                let w = self.temp()?;
                self.expr_to(n.constructor(), w)?;
                // The window's `this`, which the call fills in.
                self.temp()?;
                let at = n.call().span().start();
                if Self::spreads(n.arguments()) {
                    let list = self.argument_list(n.arguments())?;
                    self.asm.position(at.line_number(), at.column_number());
                    self.asm.emit(Op::ConstructList { d, f: w, t: w, list });
                } else {
                    let argc = self.arguments(n.arguments())?;
                    self.asm.position(at.line_number(), at.column_number());
                    let fb = self.asm.feedback()?;
                    self.asm.emit(Op::Construct { d, w, argc, fb });
                }
            }
            Expression::NewTarget(_) => {
                // The function's own, or that of the function an arrow function is in.
                let Some((i, b)) = self.find(self.unit.own.new_target) else { return unsupported("new.target") };
                self.get(i, b.place, d)?;
            }
            Expression::GeneratorExpression(_) | Expression::Yield(_) => return unsupported("generator"),
            _ => return unsupported("expression"),
        }
        self.top = top;
        Ok(())
    }

    pub(super) fn literal(&mut self, l: &LiteralKind, d: u8) -> R {
        let op = match l {
            LiteralKind::Int(i) => Op::LoadInt { d, i: *i },
            LiteralKind::Num(n) => return self.number(*n, d),
            LiteralKind::String(s) => Op::LoadConst { d, k: self.name(*s)? },
            LiteralKind::Bool(b) => Op::LoadImm { d, v: if *b { Imm::True } else { Imm::False } },
            LiteralKind::Null => Op::LoadImm { d, v: Imm::Null },
            LiteralKind::Undefined => Op::LoadImm { d, v: Imm::Undefined },
            LiteralKind::BigInt(_) => return unsupported("bigint"),
        };
        self.asm.emit(op);
        Ok(())
    }

    pub(super) fn number(&mut self, n: f64, d: u8) -> R {
        let i = n as i32;
        let op = if f64::from(i) == n && !(i == 0 && n.is_sign_negative()) { Op::LoadInt { d, i } } else { Op::LoadConst { d, k: self.asm.double(n)? } };
        self.asm.emit(op);
        Ok(())
    }

    pub(super) fn template(&mut self, elements: &[TemplateElement], d: u8) -> R {
        let first = matches!(elements.first(), Some(TemplateElement::String(_)));
        if !first {
            let k = self.asm.string(&[])?;
            self.asm.emit(Op::LoadConst { d, k });
        }
        for (i, element) in elements.iter().enumerate() {
            let t = if i == 0 && first { d } else { self.temp()? };
            match element {
                TemplateElement::String(s) => {
                    let k = self.name(*s)?;
                    self.asm.emit(Op::LoadConst { d: t, k });
                }
                TemplateElement::Expr(e) => {
                    self.expr_to(e, t)?;
                    self.asm.emit(Op::ToStr { d: t, a: t });
                }
            }
            if t != d {
                let fb = self.asm.feedback()?;
                self.asm.emit(Op::Add { d, a: d, b: t, fb });
                self.free(t);
            }
        }
        Ok(())
    }

    pub(super) fn unary(&mut self, op: UnaryOp, e: &Expression, d: u8) -> R {
        match op {
            UnaryOp::Void => {
                self.effect(e)?;
                self.undefined(d);
                return Ok(());
            }
            UnaryOp::Delete => {
                let mut inner = e;
                while let Expression::Parenthesized(p) = inner {
                    inner = p.expression();
                }
                match inner {
                    Expression::PropertyAccess(PropertyAccess::Simple(p)) => match self.reference(p, false, false)? {
                        Ref::Named(o, name) => self.asm.emit(Op::DeleteProp { d, o, name }),
                        Ref::Keyed(o, k) => self.asm.emit(Op::DeleteElem { d, o, k }),
                        Ref::Private(..) => return unsupported("private name"),
                    },
                    Expression::PropertyAccess(_) => return unsupported("class"),
                    Expression::Identifier(_) => return unsupported("delete of a name"),
                    _ => {
                        self.effect(e)?;
                        self.asm.emit(Op::LoadImm { d, v: Imm::True });
                    }
                }
                return Ok(());
            }
            UnaryOp::TypeOf => {
                let mut inner = e;
                while let Expression::Parenthesized(p) = inner {
                    inner = p.expression();
                }
                if let Expression::Identifier(id) = inner {
                    if self.find(id.sym()).is_none() {
                        let (t, name, fb) = (self.temp()?, self.name(id.sym())?, self.asm.feedback()?);
                        self.asm.emit(Op::LoadGlobalOrUndefined { d: t, name, fb });
                        self.asm.emit(Op::TypeOf { d, a: t });
                        return Ok(());
                    }
                }
            }
            UnaryOp::Minus => {
                if let Expression::Literal(l) = e {
                    match l.kind() {
                        LiteralKind::Int(i) => return self.number(-f64::from(*i), d),
                        LiteralKind::Num(n) => return self.number(-n, d),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        let a = self.expr(e)?;
        let op = match op {
            UnaryOp::Minus => Op::Neg { d, a, fb: self.asm.feedback()? },
            UnaryOp::Tilde => Op::BitNot { d, a, fb: self.asm.feedback()? },
            UnaryOp::Plus => Op::ToNumber { d, a },
            UnaryOp::Not => Op::Not { d, a },
            UnaryOp::TypeOf => Op::TypeOf { d, a },
            UnaryOp::Void | UnaryOp::Delete => return unsupported("unary operator"),
        };
        self.asm.emit(op);
        Ok(())
    }

    pub(super) fn update(&mut self, u: &Update, d: Option<u8>) -> R {
        let up = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::IncrementPre);
        let post = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::DecrementPost);
        let step = |d, a, fb| if up { Op::Inc { d, a, fb } } else { Op::Dec { d, a, fb } };
        let id = match u.target() {
            UpdateTarget::Identifier(id) => id,
            UpdateTarget::PropertyAccess(p @ (PropertyAccess::Simple(_) | PropertyAccess::Private(_))) => {
                let r = self.reference_of(p, false, true)?;
                let mut a = self.temp()?;
                self.load(r, a)?;
                let fb = self.asm.feedback()?;
                if let (true, Some(d)) = (post, d) {
                    self.asm.emit(Op::ToNumeric { d, a });
                    a = d;
                }
                let t = if let (false, Some(d)) = (post, d) { d } else { self.temp()? };
                self.asm.emit(step(t, a, fb));
                return self.store(r, t);
            }
            UpdateTarget::PropertyAccess(_) => return unsupported("super"),
        };
        let name = id.sym();
        let mut a = self.read(name, None)?;
        let fb = self.asm.feedback()?;
        if let (true, Some(d)) = (post, d) {
            self.asm.emit(Op::ToNumeric { d, a });
            a = d;
        }
        // In place when the variable is a register and nothing can stop the write.
        if let Some((_, Bound { place: Place::Near(r), kind: Kind::Var | Kind::Let, .. })) = self.find(name) {
            self.asm.emit(step(r, a, fb));
            if let (false, Some(d)) = (post, d) {
                self.asm.emit(Op::Move { d, a: r });
            }
            return Ok(());
        }
        let t = if let (false, Some(d)) = (post, d) { d } else { self.temp()? };
        self.asm.emit(step(t, a, fb));
        self.write(name, t)
    }

    pub(super) fn arithmetic(&mut self, op: BinaryOp, d: u8, a: u8, b: u8) -> R {
        if let BinaryOp::Relational(op @ (RelationalOp::In | RelationalOp::InstanceOf)) = op {
            self.asm.emit(if op == RelationalOp::In { Op::In { d, k: a, o: b } } else { Op::InstanceOf { d, a, b } });
            return Ok(());
        }
        let fb = self.asm.feedback()?;
        self.asm.emit(match op {
            BinaryOp::Arithmetic(op) => match op {
                ArithmeticOp::Add => Op::Add { d, a, b, fb },
                ArithmeticOp::Sub => Op::Sub { d, a, b, fb },
                ArithmeticOp::Mul => Op::Mul { d, a, b, fb },
                ArithmeticOp::Div => Op::Div { d, a, b, fb },
                ArithmeticOp::Mod => Op::Mod { d, a, b, fb },
                ArithmeticOp::Exp => Op::Exp { d, a, b, fb },
            },
            BinaryOp::Bitwise(op) => match op {
                BitwiseOp::And => Op::BitAnd { d, a, b, fb },
                BitwiseOp::Or => Op::BitOr { d, a, b, fb },
                BitwiseOp::Xor => Op::BitXor { d, a, b, fb },
                BitwiseOp::Shl => Op::Shl { d, a, b, fb },
                BitwiseOp::Shr => Op::Shr { d, a, b, fb },
                BitwiseOp::UShr => Op::Ushr { d, a, b, fb },
            },
            BinaryOp::Relational(op) => match op {
                RelationalOp::Equal => Op::Eq { d, a, b, fb },
                RelationalOp::NotEqual => Op::Ne { d, a, b, fb },
                RelationalOp::StrictEqual => Op::StrictEq { d, a, b, fb },
                RelationalOp::StrictNotEqual => Op::StrictNe { d, a, b, fb },
                RelationalOp::LessThan => Op::Lt { d, a, b, fb },
                RelationalOp::LessThanOrEqual => Op::Le { d, a, b, fb },
                RelationalOp::GreaterThan => Op::Gt { d, a, b, fb },
                RelationalOp::GreaterThanOrEqual => Op::Ge { d, a, b, fb },
                RelationalOp::In | RelationalOp::InstanceOf => unreachable!("answered above"),
            },
            BinaryOp::Logical(_) | BinaryOp::Comma => return unsupported("operator"),
        });
        Ok(())
    }

    /// `d = a op rhs`, with a small constant in the instruction when it can be.
    pub(super) fn arithmetic_with(&mut self, op: BinaryOp, d: u8, a: u8, rhs: &Expression) -> R {
        if let (BinaryOp::Arithmetic(op @ (ArithmeticOp::Add | ArithmeticOp::Sub)), Some(i)) = (op, small_int(rhs)) {
            let fb = self.asm.feedback()?;
            self.asm.emit(if op == ArithmeticOp::Add { Op::AddInt { d, a, i, fb } } else { Op::SubInt { d, a, i, fb } });
            return Ok(());
        }
        let b = self.expr(rhs)?;
        self.arithmetic(op, d, a, b)
    }

    pub(super) fn binary(&mut self, b: &Binary, d: u8) -> R {
        match b.op() {
            BinaryOp::Comma => {
                self.effect(b.lhs())?;
                self.expr_to(b.rhs(), d)
            }
            BinaryOp::Logical(op) => {
                let end = self.asm.label();
                self.expr_to(b.lhs(), d)?;
                self.short_circuit(op, d, end);
                self.expr_to(b.rhs(), d)?;
                self.asm.bind(end);
                Ok(())
            }
            op => {
                let a = self.operand(b.lhs(), b.rhs())?;
                self.arithmetic_with(op, d, a, b.rhs())
            }
        }
    }

    /// Jumps to `end` when `a` is already the result.
    pub(super) fn short_circuit(&mut self, op: LogicalOp, a: u8, end: Label) {
        let op = match op {
            LogicalOp::And => Op::JumpFalse { a, to: 0 },
            LogicalOp::Or => Op::JumpTrue { a, to: 0 },
            LogicalOp::Coalesce => Op::JumpNotNullish { a, to: 0 },
        };
        self.asm.jump(op, end);
    }

    pub(super) fn assign(&mut self, a: &Assign, d: Option<u8>) -> R {
        let name = match a.lhs() {
            AssignTarget::Identifier(id) => id.sym(),
            AssignTarget::Access(p @ (PropertyAccess::Simple(_) | PropertyAccess::Private(_))) => return self.assign_property(p, a, d),
            AssignTarget::Access(PropertyAccess::Super(s)) if a.op() == AssignOp::Assign => {
                let top = self.top;
                let (o, k, this) = self.super_reference(s.field())?;
                let t = self.temp()?;
                self.expr_to(a.rhs(), t)?;
                self.asm.emit(Op::SetWith { o, k, a: t, this });
                if let Some(d) = d {
                    self.asm.emit(Op::Move { d, a: t });
                }
                self.top = top;
                return Ok(());
            }
            AssignTarget::Access(_) => return unsupported("super"),
            AssignTarget::Pattern(p) => {
                // The value is the whole right-hand side, whatever the pattern takes from it.
                let top = self.top;
                let t = self.temp()?;
                self.expr_to(a.rhs(), t)?;
                self.pattern(p, t, Bind::Assign)?;
                if let Some(d) = d {
                    self.asm.emit(Op::Move { d, a: t });
                }
                self.top = top;
                return Ok(());
            }
        };
        let op = match a.op() {
            AssignOp::Assign => {
                // Straight into the variable when nothing can stop or see the write.
                if let (None, Some((_, b @ Bound { place: Place::Near(r), .. }))) = (d, self.find(name)) {
                    let plain = b.kind == Kind::Var || b.kind == Kind::Let && b.ready;
                    if plain && writes_last(a.rhs()) {
                        return self.expr_to(a.rhs(), r);
                    }
                }
                let t = self.or_temp(d)?;
                self.expr_to(a.rhs(), t)?;
                return self.write(name, t);
            }
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                let t = self.or_temp(d)?;
                let end = self.asm.label();
                self.read(name, Some(t))?;
                let op = match a.op() {
                    AssignOp::BoolAnd => LogicalOp::And,
                    AssignOp::BoolOr => LogicalOp::Or,
                    _ => LogicalOp::Coalesce,
                };
                self.short_circuit(op, t, end);
                self.expr_to(a.rhs(), t)?;
                self.write(name, t)?;
                self.asm.bind(end);
                return Ok(());
            }
            op => compound(op),
        };
        let mut old = self.read(name, None)?;
        if may_assign(a.rhs()) && matches!(self.find(name), Some((_, Bound { place: Place::Near(_), .. }))) {
            let t = self.temp()?;
            self.asm.emit(Op::Move { d: t, a: old });
            old = t;
        }
        if let (None, Some((_, Bound { place: Place::Near(r), kind: Kind::Var | Kind::Let, .. }))) = (d, self.find(name)) {
            return self.arithmetic_with(op, r, old, a.rhs());
        }
        let t = self.or_temp(d)?;
        self.arithmetic_with(op, t, old, a.rhs())?;
        self.write(name, t)
    }

    pub(super) fn call(&mut self, c: &Call, d: u8) -> R {
        let (w, this) = (self.temp()?, self.temp()?);
        let mut function = c.function();
        while let Expression::Parenthesized(p) = function {
            function = p.expression();
        }
        match function {
            Expression::Identifier(id) if self.unit.text(id.sym()) == "eval" => return unsupported("direct eval"),
            // A method: `this` is the object the function was read from.
            Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                self.expr_to(p.target(), this)?;
                self.member(p.field(), this, w)?;
            }
            // `super.m()`: the method is found above the class, and called on `this`.
            Expression::PropertyAccess(PropertyAccess::Super(s)) => {
                let (o, k, receiver) = self.super_reference(s.field())?;
                self.asm.emit(Op::GetWith { d: w, o, k, this: receiver });
                self.asm.emit(Op::Move { d: this, a: receiver });
                self.free(o);
            }
            // `o.#m()`: the method is read before the arguments are worked out.
            Expression::PropertyAccess(PropertyAccess::Private(p)) => {
                self.expr_to(p.target(), this)?;
                let k = self.temp()?;
                self.private_name(p.field().description(), k)?;
                self.asm.emit(Op::GetPrivate { d: w, o: this, k });
                self.free(k);
            }
            Expression::Optional(o) => self.optional_into(o, w, this)?,
            f => {
                self.expr_to(f, w)?;
                self.undefined(this);
            }
        }
        let at = c.span().start();
        if Self::spreads(c.args()) {
            let list = self.argument_list(c.args())?;
            self.asm.position(at.line_number(), at.column_number());
            self.asm.emit(Op::CallList { d, f: w, this, list });
            return Ok(());
        }
        let argc = self.arguments(c.args())?;
        self.asm.position(at.line_number(), at.column_number());
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d, w, argc, fb });
        Ok(())
    }

    /// `d = o.field`, with any register the key needs free again afterwards.
    pub(super) fn member(&mut self, field: &PropertyAccessField, o: u8, d: u8) -> R {
        let top = self.top;
        let r = match field {
            PropertyAccessField::Const(id) => Ref::Named(o, self.name(id.sym())?),
            PropertyAccessField::Expr(e) => {
                let k = self.temp()?;
                self.expr_to(e, k)?;
                Ref::Keyed(o, k)
            }
        };
        self.load(r, d)?;
        self.top = top;
        Ok(())
    }

    /// Evaluates a call's arguments into the registers after its window's `this`, and returns how many.
    pub(super) fn arguments(&mut self, args: &[Expression]) -> R<u8> {
        for e in args {
            let r = self.temp()?;
            self.expr_to(e, r)?;
        }
        u8::try_from(args.len()).map_err(|_| CompileError::TooLarge)
    }

    /// Whether one of a call's arguments is `...spread`: then they are passed as an array ([`Self::argument_list`]).
    pub(super) fn spreads(args: &[Expression]) -> bool {
        args.iter().any(|e| matches!(e, Expression::Spread(_)))
    }

    /// Evaluates a call's arguments into a new array, and returns its register.
    pub(super) fn argument_list(&mut self, args: &[Expression]) -> R<u8> {
        let list = self.temp()?;
        self.asm.emit(Op::NewArray { d: list });
        for e in args {
            self.element(e, list)?;
        }
        Ok(list)
    }

    /// Appends `e` to the array in `o`: its value, or every value of what it spreads.
    pub(super) fn element(&mut self, e: &Expression, o: u8) -> R {
        let top = self.top;
        match e {
            Expression::Spread(s) => {
                let a = self.expr(s.target())?;
                self.asm.emit(Op::Spread { o, a });
            }
            e => {
                let a = self.expr(e)?;
                self.asm.emit(Op::Push { o, a });
            }
        }
        self.top = top;
        Ok(())
    }
}
