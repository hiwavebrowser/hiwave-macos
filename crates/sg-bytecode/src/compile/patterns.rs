//! Destructuring patterns.

use super::*;

impl<'a> Body<'a, '_> {
    /// Gives the value in `item` to the head of a `for-in` or `for-of`. `declared`: the `let` or `const` names of
    /// this turn exist, and this is their declaration; before that, it is every other kind of head.
    pub(super) fn head(&mut self, head: &IterableLoopInitializer, item: u8, declared: bool) -> R {
        use IterableLoopInitializer as Head;
        match (head, declared) {
            (Head::Identifier(id), false) => self.write(id.sym(), item),
            (Head::Var(v), false) => match v.binding() {
                Binding::Identifier(id) => self.write(id.sym(), item),
                Binding::Pattern(p) => self.pattern(p, item, Bind::Assign),
            },
            (Head::Pattern(p), false) => self.pattern(p, item, Bind::Assign),
            (Head::Let(b) | Head::Const(b), true) => match b {
                Binding::Identifier(id) => self.initialise(id.sym(), item),
                Binding::Pattern(p) => self.pattern(p, item, Bind::Init),
            },
            _ => Ok(()),
        }
    }

    pub(super) fn bind(&mut self, name: Sym, a: u8, how: Bind) -> R {
        match how {
            Bind::Assign => self.write(name, a),
            Bind::Init => self.initialise(name, a),
        }
    }

    /// `v = init` when `v` is `undefined`.
    pub(super) fn default(&mut self, init: Option<&Expression>, v: u8) -> R {
        let Some(init) = init else { return Ok(()) };
        let given = self.asm.label();
        self.asm.jump(Op::JumpNotUndefined { a: v, to: 0 }, given);
        self.expr_to(init, v)?;
        self.asm.bind(given);
        Ok(())
    }

    /// Takes the value in `value` apart. `value` is a register nothing in the pattern is a name for.
    pub(super) fn pattern(&mut self, p: &Pattern, value: u8, how: Bind) -> R {
        let top = self.top;
        match p {
            Pattern::Object(o) => self.object_pattern(o, value, how)?,
            Pattern::Array(a) => self.array_pattern(a, value, how)?,
        }
        self.top = top;
        Ok(())
    }

    /// The property of `value` an element of an object pattern reads. Its key is noted for a rest property.
    pub(super) fn pattern_key(&mut self, name: &PropertyName, value: u8, keys: Option<u8>) -> R<Ref> {
        match name {
            PropertyName::Literal(id) => {
                let k = self.name(id.sym())?;
                if let Some(keys) = keys {
                    let t = self.temp()?;
                    self.asm.emit(Op::LoadConst { d: t, k });
                    self.asm.emit(Op::Push { o: keys, a: t });
                    self.free(t);
                }
                Ok(Ref::Named(value, k))
            }
            PropertyName::Computed(e) => {
                let k = self.temp()?;
                self.expr_to(e, k)?;
                self.asm.emit(Op::ToKey { d: k, a: k });
                if let Some(keys) = keys {
                    self.asm.emit(Op::Push { o: keys, a: k });
                }
                Ok(Ref::Keyed(value, k))
            }
        }
    }

    /// An element's order is: its key, the property it assigns to, the value, the default.
    pub(super) fn object_pattern(&mut self, o: &ObjectPattern, value: u8, how: Bind) -> R {
        use ObjectPatternElement as E;
        self.asm.emit(Op::CheckObject { a: value });
        let keys = if o.has_rest() {
            let r = self.temp()?;
            self.asm.emit(Op::NewArray { d: r });
            r
        } else {
            0
        };
        let noted = o.has_rest().then_some(keys);
        for element in o.bindings() {
            let top = self.top;
            match element {
                E::SingleName { name, ident, default_init } => {
                    let from = self.pattern_key(name, value, noted)?;
                    let v = self.temp()?;
                    self.load(from, v)?;
                    self.default(default_init.as_ref(), v)?;
                    self.bind(ident.sym(), v, how)?;
                }
                E::AssignmentPropertyAccess { name, access, default_init } => {
                    let from = self.pattern_key(name, value, noted)?;
                    let to = self.reference_of(access, true, false)?;
                    let v = self.temp()?;
                    self.load(from, v)?;
                    self.default(default_init.as_ref(), v)?;
                    self.store(to, v)?;
                }
                E::Pattern { name, pattern, default_init } => {
                    let from = self.pattern_key(name, value, noted)?;
                    let v = self.temp()?;
                    self.load(from, v)?;
                    self.default(default_init.as_ref(), v)?;
                    self.pattern(pattern, v, how)?;
                }
                E::RestProperty { ident } => {
                    let v = self.temp()?;
                    self.asm.emit(Op::CopyRest { d: v, a: value, keys });
                    self.bind(ident.sym(), v, how)?;
                }
                E::AssignmentRestPropertyAccess { access } => {
                    let to = self.reference_of(access, true, false)?;
                    let v = self.temp()?;
                    self.asm.emit(Op::CopyRest { d: v, a: value, keys });
                    self.store(to, v)?;
                }
            }
            self.top = top;
        }
        Ok(())
    }

    /// The iterator is closed when the pattern is done with it before it has finished: at the end, or when a
    /// default, a nested pattern or an assignment throws. What the iterator itself throws finishes it.
    pub(super) fn array_pattern(&mut self, a: &ArrayPattern, value: u8, how: Bind) -> R {
        use ArrayPatternElement as E;
        let (iterator, next, done, thrown) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        self.asm.emit(Op::GetIterator { d: iterator, n: next, a: value });
        self.asm.emit(Op::LoadImm { d: done, v: Imm::False });
        let (start, stop, handler, rethrow, end) = (self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label());
        self.asm.bind(start);
        for element in a.bindings() {
            let top = self.top;
            // The property an element assigns to is worked out before the iterator is asked.
            let to = match element {
                E::PropertyAccess { access, .. } | E::PropertyAccessRest { access } => Some(self.reference_of(access, true, false)?),
                _ => None,
            };
            let v = self.temp()?;
            self.asm.emit(match element {
                E::SingleNameRest { .. } | E::PropertyAccessRest { .. } | E::PatternRest { .. } => Op::IteratorRest { d: v, i: iterator, n: next, done },
                _ => Op::IteratorNext { d: v, i: iterator, n: next, done },
            });
            match element {
                E::Elision => {}
                E::SingleName { ident, default_init } => {
                    self.default(default_init.as_ref(), v)?;
                    self.bind(ident.sym(), v, how)?;
                }
                E::PropertyAccess { default_init, .. } => {
                    self.default(default_init.as_ref(), v)?;
                    if let Some(to) = to {
                        self.store(to, v)?;
                    }
                }
                E::Pattern { pattern, default_init } => {
                    self.default(default_init.as_ref(), v)?;
                    self.pattern(pattern, v, how)?;
                }
                E::SingleNameRest { ident } => self.bind(ident.sym(), v, how)?,
                E::PropertyAccessRest { .. } => {
                    if let Some(to) = to {
                        self.store(to, v)?;
                    }
                }
                E::PatternRest { pattern } => self.pattern(pattern, v, how)?,
            }
            self.top = top;
        }
        self.asm.bind(stop);
        self.asm.jump(Op::JumpTrue { a: done, to: 0 }, end);
        self.asm.emit(Op::IteratorClose { i: iterator, quiet: 0 });
        if !a.bindings().is_empty() {
            self.asm.jump(Op::Jump { to: 0 }, end);
            self.asm.bind(handler);
            self.asm.handler(start, stop, handler, thrown);
            self.asm.jump(Op::JumpTrue { a: done, to: 0 }, rethrow);
            self.asm.emit(Op::IteratorClose { i: iterator, quiet: 1 });
            self.asm.bind(rethrow);
            self.asm.emit(Op::Throw { a: thrown });
        }
        self.asm.bind(end);
        Ok(())
    }
}
