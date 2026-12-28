//! Compilation of `with (expr) stmt` and unified dynamic (`with` + sloppy `eval` var) binding resolution.
use super::*;

impl Body<'_, '_> {
    /// Enclosing dynamic scopes (`with` objects and sloppy-eval `DynamicVars`, innermost to outermost)
    /// that lie inside any static lexical/var binding of `name`. Each pair is `(scope_index, is_with)`.
    pub(super) fn dynamic_scopes_above(&self, name: Sym) -> Vec<(usize, bool)> {
        let mut out = Vec::new();
        for (i, s) in self.chain.iter().enumerate().rev() {
            if s.with_obj || s.eval_vars {
                out.push((i, s.with_obj));
            } else if s.names.contains_key(&name) {
                break;
            }
        }
        out
    }

    pub(super) fn compile_with(&mut self, w: &boa_ast::statement::With) -> R {
        let top = self.top;
        let obj = self.temp()?;
        self.expr_to(w.expression(), obj)?;
        self.asm.emit(Op::ToObject { d: obj, a: obj });
        let outer = self.env();
        let env = self.temp()?;
        self.asm.emit(Op::NewEnv { d: env, outer, n: 1 });
        self.asm.emit(Op::StoreEnv { env, depth: 0, slot: 0, a: obj });
        let id = self.next_scope;
        self.next_scope += 1;
        self.chain.push(ScopeRec {
            function: self.depth,
            env: Some(env),
            names: HashMap::new(),
            private: HashMap::new(),
            id,
            with_obj: true,
            eval_vars: false,
            var_scope: false,
            block_lex: false,
        });
        let res = self.statement(w.statement());
        self.chain.pop();
        self.top = top;
        res
    }

    /// Resolves `name` across dynamic scopes (innermost first), returning `(obj, found)`:
    /// `found` is `true` and `obj` holds the owning `with` / `eval_vars` object if matched.
    fn with_resolve(&mut self, scopes: &[(usize, bool)], name: Sym) -> R<(u8, u8)> {
        let obj = self.temp()?;
        let found = self.temp()?;
        self.asm.emit(Op::LoadImm { d: found, v: Imm::False });
        let done = self.asm.label();
        let key = self.name(name)?;
        for &(i, is_with) in scopes {
            let (env, depth) = self.reach(i)?;
            self.asm.emit(Op::LoadEnv { d: obj, env, depth, slot: 0 });
            if is_with {
                self.asm.emit(Op::WithHas { d: found, o: obj, name: key });
            } else {
                self.asm.emit(Op::HasOwnProp { d: found, o: obj, name: key });
            }
            self.asm.jump(Op::JumpTrue { a: found, to: 0 }, done);
        }
        self.asm.bind(done);
        Ok((obj, found))
    }

    fn with_store(&mut self, obj: u8, found: u8, name: Sym, val: u8) -> R {
        let fallback = self.asm.label();
        let done = self.asm.label();
        let key = self.name(name)?;
        let fb = self.asm.feedback()?;
        self.asm.jump(Op::JumpFalse { a: found, to: 0 }, fallback);
        self.emit_set_prop(obj, key, val, fb);
        self.asm.jump(Op::Jump { to: 0 }, done);
        self.asm.bind(fallback);
        self.write_static(name, val)?;
        self.asm.bind(done);
        Ok(())
    }

    fn with_load(&mut self, obj: u8, found: u8, name: Sym, d: u8) -> R {
        let fallback = self.asm.label();
        let done = self.asm.label();
        let key = self.name(name)?;
        let fb = self.asm.feedback()?;
        self.asm.jump(Op::JumpFalse { a: found, to: 0 }, fallback);
        self.asm.emit(Op::GetProp { d, o: obj, name: key, fb });
        self.asm.jump(Op::Jump { to: 0 }, done);
        self.asm.bind(fallback);
        self.read_static(name, Some(d))?;
        self.asm.bind(done);
        Ok(())
    }

    pub(super) fn read(&mut self, name: Sym, d: Option<u8>) -> R<u8> {
        let scopes = self.dynamic_scopes_above(name);
        if !scopes.is_empty() {
            return self.with_read(&scopes, name, d);
        }
        self.read_static(name, d)
    }

    pub(super) fn write(&mut self, name: Sym, a: u8) -> R {
        let scopes = self.dynamic_scopes_above(name);
        if !scopes.is_empty() {
            return self.with_write(&scopes, name, a);
        }
        self.write_static(name, a)
    }

    pub(super) fn ident_callee(&mut self, name: Sym, w: u8, this: u8) -> R {
        let scopes = self.dynamic_scopes_above(name);
        if !scopes.is_empty() {
            return self.with_callee(&scopes, name, w, this);
        }
        self.read_static(name, Some(w))?;
        self.undefined(this);
        Ok(())
    }

    pub(super) fn typeof_ident(&mut self, name: Sym, d: u8) -> R<bool> {
        let scopes = self.dynamic_scopes_above(name);
        if !scopes.is_empty() {
            self.with_typeof(&scopes, name, d)?;
            return Ok(true);
        }
        if self.find(name).is_none() {
            let (t, key, fb) = (self.temp()?, self.name(name)?, self.asm.feedback()?);
            self.asm.emit(Op::LoadGlobalOrUndefined { d: t, name: key, fb });
            self.asm.emit(Op::TypeOf { d, a: t });
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn delete_ident(&mut self, name: Sym, d: u8) -> R {
        let scopes = self.dynamic_scopes_above(name);
        if !scopes.is_empty() {
            return self.with_delete(&scopes, name, d);
        }
        if self.find(name).is_some() {
            self.asm.emit(Op::LoadImm { d, v: Imm::False });
        } else {
            let key = self.name(name)?;
            self.asm.emit(Op::DeleteGlobal { d, name: key });
        }
        Ok(())
    }

    pub(super) fn try_with_assign(&mut self, name: Sym, a: &Assign, d: Option<u8>) -> R<bool> {
        let scopes = self.dynamic_scopes_above(name);
        if scopes.is_empty() {
            return Ok(false);
        }
        self.with_assign(&scopes, name, a, d)?;
        Ok(true)
    }

    pub(super) fn try_with_update(&mut self, name: Sym, u: &Update, d: Option<u8>) -> R<bool> {
        let scopes = self.dynamic_scopes_above(name);
        if scopes.is_empty() {
            return Ok(false);
        }
        self.with_update(&scopes, name, u, d)?;
        Ok(true)
    }

    pub(super) fn with_read(&mut self, scopes: &[(usize, bool)], name: Sym, d: Option<u8>) -> R<u8> {
        let d = self.or_temp(d)?;
        let top = self.top;
        let (obj, found) = self.with_resolve(scopes, name)?;
        self.with_load(obj, found, name, d)?;
        self.top = top;
        Ok(d)
    }

    pub(super) fn with_write(&mut self, scopes: &[(usize, bool)], name: Sym, a: u8) -> R {
        let top = self.top;
        let (obj, found) = self.with_resolve(scopes, name)?;
        self.with_store(obj, found, name, a)?;
        self.top = top;
        Ok(())
    }

    pub(super) fn with_callee(&mut self, scopes: &[(usize, bool)], name: Sym, w: u8, this: u8) -> R {
        let top = self.top;
        let obj = self.temp()?;
        let found = self.temp()?;
        let done = self.asm.label();
        let key = self.name(name)?;
        for &(i, is_with) in scopes {
            let next = self.asm.label();
            let (env, depth) = self.reach(i)?;
            self.asm.emit(Op::LoadEnv { d: obj, env, depth, slot: 0 });
            if is_with {
                self.asm.emit(Op::WithHas { d: found, o: obj, name: key });
            } else {
                self.asm.emit(Op::HasOwnProp { d: found, o: obj, name: key });
            }
            self.asm.jump(Op::JumpFalse { a: found, to: 0 }, next);
            let fb = self.asm.feedback()?;
            self.asm.emit(Op::GetProp { d: w, o: obj, name: key, fb });
            if is_with {
                self.asm.emit(Op::Move { d: this, a: obj });
            } else {
                self.undefined(this);
            }
            self.asm.jump(Op::Jump { to: 0 }, done);
            self.asm.bind(next);
        }
        self.read_static(name, Some(w))?;
        self.undefined(this);
        self.asm.bind(done);
        self.top = top;
        Ok(())
    }

    pub(super) fn with_typeof(&mut self, scopes: &[(usize, bool)], name: Sym, d: u8) -> R {
        let top = self.top;
        let (obj, found) = self.with_resolve(scopes, name)?;
        let val = self.temp()?;
        let fallback = self.asm.label();
        let done = self.asm.label();
        let key = self.name(name)?;
        let fb = self.asm.feedback()?;
        self.asm.jump(Op::JumpFalse { a: found, to: 0 }, fallback);
        self.asm.emit(Op::GetProp { d: val, o: obj, name: key, fb });
        self.asm.jump(Op::Jump { to: 0 }, done);
        self.asm.bind(fallback);
        if self.find(name).is_none() {
            let fb2 = self.asm.feedback()?;
            self.asm.emit(Op::LoadGlobalOrUndefined { d: val, name: key, fb: fb2 });
        } else {
            self.read_static(name, Some(val))?;
        }
        self.asm.bind(done);
        self.asm.emit(Op::TypeOf { d, a: val });
        self.top = top;
        Ok(())
    }

    pub(super) fn with_delete(&mut self, scopes: &[(usize, bool)], name: Sym, d: u8) -> R {
        let top = self.top;
        let (obj, found) = self.with_resolve(scopes, name)?;
        let fallback = self.asm.label();
        let done = self.asm.label();
        let key = self.name(name)?;
        self.asm.jump(Op::JumpFalse { a: found, to: 0 }, fallback);
        self.emit_delete_prop(d, obj, key);
        self.asm.jump(Op::Jump { to: 0 }, done);
        self.asm.bind(fallback);
        if self.find(name).is_some() {
            self.asm.emit(Op::LoadImm { d, v: Imm::False });
        } else {
            self.asm.emit(Op::DeleteGlobal { d, name: key });
        }
        self.asm.bind(done);
        self.top = top;
        Ok(())
    }

    pub(super) fn with_assign(&mut self, scopes: &[(usize, bool)], name: Sym, a: &Assign, d: Option<u8>) -> R {
        let top = self.top;
        // ResolveBinding runs BEFORE evaluating RHS (ECMA-262 §13.15.2).
        let (obj, found) = self.with_resolve(scopes, name)?;
        let t = self.or_temp(d)?;
        match a.op() {
            AssignOp::Assign => {
                self.expr_to(a.rhs(), t)?;
                self.with_store(obj, found, name, t)?;
            }
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                let end = self.asm.label();
                self.with_load(obj, found, name, t)?;
                let op = match a.op() {
                    AssignOp::BoolAnd => LogicalOp::And,
                    AssignOp::BoolOr => LogicalOp::Or,
                    _ => LogicalOp::Coalesce,
                };
                self.short_circuit(op, t, end);
                self.expr_to(a.rhs(), t)?;
                self.with_store(obj, found, name, t)?;
                self.asm.bind(end);
            }
            op => {
                let old = self.temp()?;
                self.with_load(obj, found, name, old)?;
                self.arithmetic_with(compound(op), t, old, a.rhs())?;
                self.with_store(obj, found, name, t)?;
            }
        }
        self.top = top;
        Ok(())
    }

    pub(super) fn with_update(&mut self, scopes: &[(usize, bool)], name: Sym, u: &Update, d: Option<u8>) -> R {
        let top = self.top;
        let up = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::IncrementPre);
        let post = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::DecrementPost);
        let (obj, found) = self.with_resolve(scopes, name)?;
        let mut a = self.temp()?;
        self.with_load(obj, found, name, a)?;
        let fb = self.asm.feedback()?;
        if let (true, Some(d)) = (post, d) {
            self.asm.emit(Op::ToNumeric { d, a });
            a = d;
        }
        let t = if let (false, Some(d)) = (post, d) { d } else { self.temp()? };
        self.asm.emit(if up { Op::Inc { d: t, a, fb } } else { Op::Dec { d: t, a, fb } });
        self.with_store(obj, found, name, t)?;
        self.top = top;
        Ok(())
    }
}
