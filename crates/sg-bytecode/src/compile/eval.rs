//! Compilation of direct `eval(...)` calls and caller-scope direct `eval` scripts (ECMA-262 §13.3.6.1 / §19.2.1.3).
use super::*;
use crate::func::{EvalBinding, EvalBindingKind, EvalScope, EvalSite};

/// Compiles `source` as a direct `eval` running in `site`'s captured environment chain.
pub fn compile_direct_eval(source: &str, site: &EvalSite, stack: usize) -> R<Rc<Function>> {
    let syntax = |e: String| CompileError::Syntax(e);
    let mut interner = Interner::new();
    let mut parser = Parser::new(Source::from_bytes(source));
    parser.set_stack_budget(stack);
    parser.set_regexp_by_caller();
    let (mut script, _) = parser
        .parse_eval(site.in_function, &mut interner)
        .map_err(|e| if e.is_stack_overflow() { CompileError::TooDeep } else { syntax(e.to_string()) })?;
    regexp::check_all(&interner, &script)?;

    let eval_strict = site.strict || script.strict();
    let global = Scope::new_global();
    let lexical = Scope::new(global.clone(), eval_strict);
    let vars = if eval_strict { &lexical } else { &global };
    script.analyze_scope_eval(eval_strict, vars, &lexical, &[], &interner).map_err(syntax)?;

    let pre_scopes = intern_eval_scopes(&mut interner, &site.scopes);
    let var_decls = var_scoped_declarations(&script);
    if !eval_strict {
        check_sloppy_eval_conflicts(site, &pre_scopes, &var_decls, &interner)?;
    }

    let unit = Unit::new(&mut interner, source);
    let mut chain: Vec<ScopeRec> = pre_scopes
        .into_iter()
        .enumerate()
        .map(|(idx, (eval_vars, var_scope, names))| ScopeRec {
            function: 0,
            env: Some(0),
            names,
            private: HashMap::new(),
            id: idx,
            with_obj: false,
            eval_vars,
            var_scope,
        })
        .collect();

    let has_nested_eval = contains(&script, ContainsSymbol::DirectEval);
    let flags = Flags { strict: eval_strict, arrow: site.arrow, ..Flags::default() };
    let eval_in_fn = site.in_function;
    unit.function(&mut chain, String::new(), flags, 0, 0, |f| {
        f.has_direct_eval = has_nested_eval;
        f.enter(&[&lexical], |f, s| {
            if eval_strict {
                s.extend(var_declared_names(&script).into_iter().map(|n| Decl { name: n, kind: Kind::Var, value: None }));
            }
            f.lexical_decls(script.statements(), s);
        })?;
        if eval_strict {
            for d in &last_functions(var_scoped_declarations(&script))? {
                let r = f.temp()?;
                f.hoisted(d, r)?;
                f.initialise(d.name(), r)?;
                f.free(r);
            }
        } else if !eval_in_fn {
            emit_global_eval_decls(f, &var_decls)?;
        } else {
            emit_fn_eval_decls(f, &var_decls)?;
        }

        let result = f.temp()?;
        f.undefined(result);
        f.completion = Some(result);
        f.statements(script.statements())?;
        f.asm.emit(Op::Return { a: result });
        f.free(result);
        Ok(())
    })
}

fn intern_eval_scopes(interner: &mut Interner, scopes: &[EvalScope]) -> Vec<(bool, bool, HashMap<Sym, Bound>)> {
    scopes
        .iter()
        .map(|scope| {
            let mut names = HashMap::with_capacity(scope.bindings.len());
            for b in &scope.bindings {
                let sym = interner.get_or_intern(b.name.as_str());
                let kind = match b.kind {
                    EvalBindingKind::Var => Kind::Var,
                    EvalBindingKind::Let => Kind::Let,
                    EvalBindingKind::Const => Kind::Const,
                    EvalBindingKind::SelfName => Kind::SelfName,
                };
                names.insert(sym, Bound { kind, place: Place::Slot(b.slot), ready: false });
            }
            (scope.eval_vars, scope.var_scope, names)
        })
        .collect()
}

/// Sloppy direct `eval` var/lexical conflict check (ECMA-262 §19.2.1.3 step 6).
fn check_sloppy_eval_conflicts(
    site: &EvalSite,
    pre_scopes: &[(bool, bool, HashMap<Sym, Bound>)],
    var_decls: &[VarScopedDeclaration],
    interner: &Interner,
) -> R {
    let var_scope_idx = site.scopes.iter().rposition(|s| s.var_scope);
    let check_from = if site.in_function { var_scope_idx.unwrap_or(site.scopes.len()) } else { 0 };
    let mut lex_blocked: HashSet<Sym> = HashSet::new();
    for (_, _, names) in pre_scopes.iter().skip(check_from) {
        for (&sym, b) in names {
            if matches!(b.kind, Kind::Let | Kind::Const) {
                lex_blocked.insert(sym);
            }
        }
    }
    let check_sym = |sym: Sym| -> R {
        if lex_blocked.contains(&sym) {
            return Err(CompileError::Syntax(format!(
                "Identifier '{}' has already been declared",
                interner.resolve_expect(sym).utf8().unwrap_or("")
            )));
        }
        Ok(())
    };
    for d in var_decls {
        match d {
            VarScopedDeclaration::VariableDeclaration(v) => {
                for name in bound_names(v) {
                    check_sym(name)?;
                }
            }
            VarScopedDeclaration::FunctionDeclaration(f) => check_sym(f.name().sym())?,
            VarScopedDeclaration::GeneratorDeclaration(g) => check_sym(g.name().sym())?,
            VarScopedDeclaration::AsyncFunctionDeclaration(a) => check_sym(a.name().sym())?,
            _ => return unsupported("async generator"),
        }
    }
    Ok(())
}

/// Global sloppy direct `eval` declarations: check global lex clashes, then declare configurable globals.
fn emit_global_eval_decls(f: &mut Body<'_, '_>, var_decls: &[VarScopedDeclaration]) -> R {
    let mut checked = HashSet::new();
    for d in var_decls {
        match d {
            VarScopedDeclaration::VariableDeclaration(v) => {
                for name in bound_names(v) {
                    if checked.insert(name) {
                        let name = f.name(name)?;
                        f.asm.emit(Op::CheckGlobalVar { name, func: 0 });
                    }
                }
            }
            VarScopedDeclaration::FunctionDeclaration(fd) => {
                let name = f.name(fd.name().sym())?;
                f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
            }
            VarScopedDeclaration::GeneratorDeclaration(gd) => {
                let name = f.name(gd.name().sym())?;
                f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
            }
            VarScopedDeclaration::AsyncFunctionDeclaration(ad) => {
                let name = f.name(ad.name().sym())?;
                f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
            }
            _ => return unsupported("async generator"),
        }
    }
    let mut declared = HashSet::new();
    for d in var_decls {
        match d {
            VarScopedDeclaration::VariableDeclaration(v) => {
                for name in bound_names(v) {
                    if declared.insert(name) {
                        let name = f.name(name)?;
                        f.asm.emit(Op::DeclareVar { name });
                    }
                }
            }
            VarScopedDeclaration::FunctionDeclaration(_)
            | VarScopedDeclaration::GeneratorDeclaration(_)
            | VarScopedDeclaration::AsyncFunctionDeclaration(_) => {
                let h = hoisted_from(d)?;
                declared.insert(h.name());
                let r = f.temp()?;
                f.hoisted(&h, r)?;
                let name = f.name(h.name())?;
                f.asm.emit(Op::DeclareFunction { name, a: r });
                f.free(r);
            }
            _ => return unsupported("async generator"),
        }
    }
    Ok(())
}

/// Sloppy function direct `eval` declarations: update existing static var slots or define on `eval_vars`.
fn emit_fn_eval_decls(f: &mut Body<'_, '_>, var_decls: &[VarScopedDeclaration]) -> R {
    let var_scope_idx = f.chain.iter().rposition(|s| s.var_scope);
    let dyn_scope_idx = f.chain.iter().rposition(|s| s.eval_vars);
    let mut declared = HashSet::new();
    for d in var_decls {
        match d {
            VarScopedDeclaration::VariableDeclaration(v) => {
                for name in bound_names(v) {
                    let static_slot = var_scope_idx.and_then(|idx| match f.chain[idx].names.get(&name)?.place {
                        Place::Slot(slot) => Some((idx, slot)),
                        _ => None,
                    });
                    if declared.insert(name) && static_slot.is_none() {
                        if let Some(di) = dyn_scope_idx {
                            let obj = f.temp()?;
                            let (env, depth) = f.reach(di)?;
                            f.asm.emit(Op::LoadEnv { d: obj, env, depth, slot: 0 });
                            let key = f.name(name)?;
                            f.asm.emit(Op::DeclareEvalVar { o: obj, name: key });
                            f.free(obj);
                        }
                    }
                }
            }
            VarScopedDeclaration::FunctionDeclaration(_)
            | VarScopedDeclaration::GeneratorDeclaration(_)
            | VarScopedDeclaration::AsyncFunctionDeclaration(_) => {
                let h = hoisted_from(d)?;
                let sym = h.name();
                declared.insert(sym);
                let r = f.temp()?;
                f.hoisted(&h, r)?;
                let static_slot = var_scope_idx.and_then(|idx| match f.chain[idx].names.get(&sym)?.place {
                    Place::Slot(slot) => Some((idx, slot)),
                    _ => None,
                });
                if let Some((vi, slot)) = static_slot {
                    let (env, depth) = f.reach(vi)?;
                    f.asm.emit(Op::StoreEnv { env, depth, slot, a: r });
                } else if let Some(di) = dyn_scope_idx {
                    let obj = f.temp()?;
                    let (env, depth) = f.reach(di)?;
                    f.asm.emit(Op::LoadEnv { d: obj, env, depth, slot: 0 });
                    let key = f.name(sym)?;
                    f.asm.emit(Op::DeclareEvalVar { o: obj, name: key });
                    let fb = f.asm.feedback()?;
                    f.asm.emit(Op::SetProp { o: obj, name: key, a: r, fb });
                    f.free(obj);
                }
                f.free(r);
            }
            _ => return unsupported("async generator"),
        }
    }
    Ok(())
}

fn hoisted_from(d: &VarScopedDeclaration) -> R<Hoisted> {
    match d {
        VarScopedDeclaration::FunctionDeclaration(fd) => Ok(Hoisted::Function(fd.clone())),
        VarScopedDeclaration::GeneratorDeclaration(gd) => Ok(Hoisted::Generator(gd.clone())),
        VarScopedDeclaration::AsyncFunctionDeclaration(ad) => Ok(Hoisted::Async(ad.clone())),
        _ => unsupported("async generator"),
    }
}

impl Body<'_, '_> {
    pub(super) fn init_eval_flags(&mut self, params: &FormalParameterList, body: &FunctionBody) -> bool {
        let has_eval = contains(params, ContainsSymbol::DirectEval) || contains(body, ContainsSymbol::DirectEval);
        if has_eval {
            self.has_direct_eval = true;
            if !self.flags.arrow {
                self.uses_this = true;
            }
        }
        has_eval
    }

    pub(super) fn mark_var_scope(&mut self) {
        if !self.flags.arrow {
            if let Some(last) = self.chain.last_mut() {
                last.var_scope = true;
            }
        }
    }

    /// For sloppy non-arrow functions that contain direct `eval`, allocates the dynamic `var` object scope.
    pub(super) fn maybe_enter_eval_vars(&mut self, has_eval: bool) -> R {
        if !self.flags.strict && !self.flags.arrow && has_eval {
            let (outer, dyn_env) = (self.env(), self.temp()?);
            self.asm.emit(Op::EvalVarEnv { d: dyn_env, outer });
            let id = self.next_scope;
            self.next_scope += 1;
            self.chain.push(ScopeRec {
                function: self.depth,
                env: Some(dyn_env),
                names: HashMap::new(),
                private: HashMap::new(),
                id,
                with_obj: false,
                eval_vars: true,
                var_scope: false,
            });
        }
        Ok(())
    }

    /// Enclosing sloppy-eval `DynamicVars` scopes (innermost first) that lie above any static binding of `name`.
    pub(super) fn eval_vars_above(&self, name: Sym) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, s) in self.chain.iter().enumerate().rev() {
            if s.eval_vars {
                out.push(i);
            } else if s.names.contains_key(&name) {
                break;
            }
        }
        out
    }

    /// Snapshots all enclosing heap-backed scopes for a direct `eval(...)` call at this point.
    pub(super) fn snapshot_eval_site(&self) -> EvalSite {
        let mut scopes = Vec::new();
        for s in self.chain.iter() {
            if s.env.is_none() {
                continue;
            }
            let mut bindings = Vec::new();
            for (&sym, b) in &s.names {
                let Place::Slot(slot) = b.place else { continue };
                let kind = match b.kind {
                    Kind::Var => EvalBindingKind::Var,
                    Kind::Let => EvalBindingKind::Let,
                    Kind::Const => EvalBindingKind::Const,
                    Kind::SelfName => EvalBindingKind::SelfName,
                    Kind::Private | Kind::Import => continue,
                };
                bindings.push(EvalBinding {
                    name: self.unit.text(sym).to_owned(),
                    slot,
                    kind,
                });
            }
            bindings.sort_by_key(|b| b.slot);
            scopes.push(EvalScope {
                eval_vars: s.eval_vars,
                var_scope: s.var_scope,
                bindings,
            });
        }
        let in_function = self.depth > 0 || self.chain.iter().any(|s| s.var_scope);
        EvalSite {
            strict: self.flags.strict,
            in_function,
            arrow: self.flags.arrow,
            scopes,
        }
    }

    /// Emits a direct `eval(...)` call site (falling back to a normal call at runtime if `eval` was shadowed).
    pub(super) fn compile_direct_eval_call(&mut self, c: &Call, w: u8, this: u8, d: u8) -> R {
        self.callee(c.function(), w, this)?;
        let at = match c.function().flatten() {
            Expression::Identifier(id) => id.span().start(),
            _ => c.span().start(),
        };
        let site = self.asm.eval_site(self.snapshot_eval_site())?;
        let env = self.env();
        if Self::spreads(c.args()) {
            let list = self.argument_list(c.args())?;
            self.asm.position(at.line_number(), self.unit.source.column(at.line_number(), at.column_number()));
            self.asm.emit(Op::DirectEvalList { d, f: w, list, env, site });
            return Ok(());
        }
        let argc = self.arguments(c.args())?;
        self.asm.position(at.line_number(), self.unit.source.column(at.line_number(), at.column_number()));
        self.asm.emit(Op::DirectEval { d, w, argc, env, site });
        Ok(())
    }

    fn eval_resolve(&mut self, scopes: &[usize], name: Sym) -> R<(u8, u8)> {
        let obj = self.temp()?;
        let found = self.temp()?;
        self.asm.emit(Op::LoadImm { d: found, v: Imm::False });
        let done = self.asm.label();
        let key = self.name(name)?;
        for &i in scopes {
            let (env, depth) = self.reach(i)?;
            self.asm.emit(Op::LoadEnv { d: obj, env, depth, slot: 0 });
            self.asm.emit(Op::HasOwnProp { d: found, o: obj, name: key });
            self.asm.jump(Op::JumpTrue { a: found, to: 0 }, done);
        }
        self.asm.bind(done);
        Ok((obj, found))
    }

    fn eval_load(&mut self, obj: u8, found: u8, name: Sym, d: u8) -> R {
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

    fn eval_store(&mut self, obj: u8, found: u8, name: Sym, val: u8) -> R {
        let fallback = self.asm.label();
        let done = self.asm.label();
        let key = self.name(name)?;
        let fb = self.asm.feedback()?;
        self.asm.jump(Op::JumpFalse { a: found, to: 0 }, fallback);
        self.asm.emit(Op::SetProp { o: obj, name: key, a: val, fb });
        self.asm.jump(Op::Jump { to: 0 }, done);
        self.asm.bind(fallback);
        self.write_static(name, val)?;
        self.asm.bind(done);
        Ok(())
    }

    pub(super) fn eval_read(&mut self, name: Sym, d: Option<u8>) -> R<u8> {
        let scopes = self.eval_vars_above(name);
        if scopes.is_empty() {
            return self.read_static(name, d);
        }
        let d = self.or_temp(d)?;
        let top = self.top;
        let (obj, found) = self.eval_resolve(&scopes, name)?;
        self.eval_load(obj, found, name, d)?;
        self.top = top;
        Ok(d)
    }

    pub(super) fn eval_write(&mut self, name: Sym, a: u8) -> R {
        let scopes = self.eval_vars_above(name);
        if scopes.is_empty() {
            return self.write_static(name, a);
        }
        let top = self.top;
        let (obj, found) = self.eval_resolve(&scopes, name)?;
        self.eval_store(obj, found, name, a)?;
        self.top = top;
        Ok(())
    }

    pub(super) fn eval_typeof_ident(&mut self, name: Sym, d: u8) -> R<bool> {
        let scopes = self.eval_vars_above(name);
        if !scopes.is_empty() {
            let top = self.top;
            let (obj, found) = self.eval_resolve(&scopes, name)?;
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

    pub(super) fn eval_delete(&mut self, name: Sym, d: u8) -> R {
        let scopes = self.eval_vars_above(name);
        if scopes.is_empty() {
            return unsupported("delete of a name");
        }
        let top = self.top;
        let (obj, found) = self.eval_resolve(&scopes, name)?;
        let fallback = self.asm.label();
        let done = self.asm.label();
        let key = self.name(name)?;
        self.asm.jump(Op::JumpFalse { a: found, to: 0 }, fallback);
        self.asm.emit(Op::DeleteProp { d, o: obj, name: key });
        self.asm.jump(Op::Jump { to: 0 }, done);
        self.asm.bind(fallback);
        self.asm.emit(Op::LoadImm { d, v: if self.find(name).is_some() { Imm::False } else { Imm::True } });
        self.asm.bind(done);
        self.top = top;
        Ok(())
    }

    pub(super) fn try_eval_assign(&mut self, name: Sym, a: &Assign, d: Option<u8>) -> R<bool> {
        let scopes = self.eval_vars_above(name);
        if scopes.is_empty() {
            return Ok(false);
        }
        let top = self.top;
        let (obj, found) = self.eval_resolve(&scopes, name)?;
        let t = self.or_temp(d)?;
        match a.op() {
            AssignOp::Assign => {
                self.expr_to(a.rhs(), t)?;
                self.eval_store(obj, found, name, t)?;
            }
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                let end = self.asm.label();
                self.eval_load(obj, found, name, t)?;
                let op = match a.op() {
                    AssignOp::BoolAnd => LogicalOp::And,
                    AssignOp::BoolOr => LogicalOp::Or,
                    _ => LogicalOp::Coalesce,
                };
                self.short_circuit(op, t, end);
                self.expr_to(a.rhs(), t)?;
                self.eval_store(obj, found, name, t)?;
                self.asm.bind(end);
            }
            op => {
                let old = self.temp()?;
                self.eval_load(obj, found, name, old)?;
                self.arithmetic_with(compound(op), t, old, a.rhs())?;
                self.eval_store(obj, found, name, t)?;
            }
        }
        self.top = top;
        Ok(true)
    }

    pub(super) fn try_eval_update(&mut self, name: Sym, u: &Update, d: Option<u8>) -> R<bool> {
        let scopes = self.eval_vars_above(name);
        if scopes.is_empty() {
            return Ok(false);
        }
        let up = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::IncrementPre);
        let post = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::DecrementPost);
        let step = |d, a, fb| if up { Op::Inc { d, a, fb } } else { Op::Dec { d, a, fb } };
        let top = self.top;
        let (obj, found) = self.eval_resolve(&scopes, name)?;
        let mut a = self.temp()?;
        self.eval_load(obj, found, name, a)?;
        let fb = self.asm.feedback()?;
        if let (true, Some(d)) = (post, d) {
            self.asm.emit(Op::ToNumeric { d, a });
            a = d;
        }
        let t = if let (false, Some(d)) = (post, d) { d } else { self.temp()? };
        self.asm.emit(step(t, a, fb));
        self.eval_store(obj, found, name, t)?;
        self.top = top;
        Ok(true)
    }
}
