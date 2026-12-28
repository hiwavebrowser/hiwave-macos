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
    if site.strict {
        parser.set_strict();
    }
    let (mut script, _) = parser
        .parse_eval(true, &mut interner)
        .map_err(|e| if e.is_stack_overflow() { CompileError::TooDeep } else { syntax(e.to_string()) })?;
    regexp::check_all(&interner, &script)?;

    let pre_scopes = intern_eval_scopes(&mut interner, &site.scopes);
    check_eval_early_errors(&script, site, &pre_scopes)?;

    let eval_strict = site.strict || script.strict();
    let global = Scope::new_global();
    let lexical = Scope::new(global.clone(), eval_strict);
    let vars = if eval_strict { &lexical } else { &global };
    script.analyze_scope_eval(eval_strict, vars, &lexical, &[], &interner).map_err(syntax)?;

    let var_decls = var_scoped_declarations(&script);
    let eval_blocked = eval_lex_blockers(site, &pre_scopes, &script);
    if !eval_strict {
        check_sloppy_eval_conflicts(&eval_blocked, &var_decls, &interner)?;
    }

    let unit = Unit::new(&mut interner, source);
    let mut chain: Vec<ScopeRec> = pre_scopes
        .into_iter()
        .enumerate()
        .map(|(idx, (with_obj, eval_vars, var_scope, block_lex, names, private))| ScopeRec {
            function: 0,
            env: Some(0),
            names,
            private,
            id: idx,
            with_obj,
            eval_vars,
            var_scope,
            block_lex,
        })
        .collect();

    let has_nested_eval = contains(&script, ContainsSymbol::DirectEval);
    let flags = Flags { strict: eval_strict, arrow: site.arrow, ..Flags::default() };
    let eval_in_fn = site.in_function;
    let eval_ctx = Context {
        home: match site.home {
            1 => Home::Prototype,
            2 => Home::Class,
            _ => Home::None,
        },
        bound_this: site.bound_this,
        fields: site.fields,
        in_field_init: site.in_field_init,
    };
    let annex_b = if eval_strict { Vec::new() } else { annex_b_function_declarations_names(&script) };
    unit.function(&mut chain, String::new(), flags, 0, 0, |f| {
        f.ctx = eval_ctx;
        f.has_direct_eval = has_nested_eval;
        f.eval_in_fn = eval_in_fn;
        f.fn_var_scope = if eval_in_fn { f.chain.iter().rposition(|s| s.var_scope) } else { None };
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
            emit_global_eval_decls(f, &var_decls, &annex_b, &eval_blocked)?;
        } else {
            emit_fn_eval_decls(f, &var_decls, &annex_b, &eval_blocked)?;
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

type PreScope = (bool, bool, bool, bool, HashMap<Sym, Bound>, HashMap<Sym, u16>);

fn check_eval_early_errors(script: &boa_ast::Script, site: &EvalSite, pre_scopes: &[PreScope]) -> R {
    if !site.allow_new_target && contains(script, ContainsSymbol::NewTarget) {
        return Err(CompileError::Syntax("new.target expression is not allowed here".to_owned()));
    }
    if site.home == 0 && contains(script, ContainsSymbol::SuperProperty) {
        return Err(CompileError::Syntax("'super' keyword unexpected here".to_owned()));
    }
    if !site.bound_this && contains(script, ContainsSymbol::SuperCall) {
        return Err(CompileError::Syntax("super() call is only valid in derived class constructors".to_owned()));
    }
    if site.in_field_init && boa_ast::operations::contains_arguments(script) {
        return Err(CompileError::Syntax("'arguments' is not allowed in class field initializer".to_owned()));
    }
    let private_syms: Vec<Sym> = pre_scopes.iter().flat_map(|s| s.5.keys().copied()).collect();
    if !boa_ast::operations::all_private_identifiers_valid(script, private_syms) {
        return Err(CompileError::Syntax("Private field must be declared in an enclosing class".to_owned()));
    }
    Ok(())
}

fn intern_eval_scopes(interner: &mut Interner, scopes: &[EvalScope]) -> Vec<PreScope> {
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
                    EvalBindingKind::Import => Kind::Import,
                };
                names.insert(sym, Bound { kind, place: Place::Slot(b.slot), ready: false });
            }
            let mut private = HashMap::with_capacity(scope.private.len());
            for (name, slot) in &scope.private {
                private.insert(interner.get_or_intern(name.as_str()), *slot);
            }
            (scope.with_obj, scope.eval_vars, scope.var_scope, scope.block_lex, names, private)
        })
        .collect()
}

/// Collects lexical names between `var_scope` and the `eval` site (plus `eval`'s own top-level lexicals).
fn eval_lex_blockers(
    site: &EvalSite,
    pre_scopes: &[PreScope],
    script: &boa_ast::Script,
) -> HashSet<Sym> {
    let var_scope_idx = site.scopes.iter().rposition(|s| s.var_scope);
    let check_from = if site.in_function { var_scope_idx.unwrap_or(site.scopes.len()) } else { 0 };
    let mut lex_blocked: HashSet<Sym> = lexically_declared_names(script).into_iter().collect();
    for (_, _, _, block_lex, names, _) in pre_scopes.iter().skip(check_from) {
        for (&sym, b) in names {
            if *block_lex || matches!(b.kind, Kind::Let | Kind::Const) {
                lex_blocked.insert(sym);
            }
        }
    }
    lex_blocked
}

/// Sloppy direct `eval` var/lexical conflict check (ECMA-262 §19.2.1.3 step 6).
fn check_sloppy_eval_conflicts(
    lex_blocked: &HashSet<Sym>,
    var_decls: &[VarScopedDeclaration],
    interner: &Interner,
) -> R {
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
            VarScopedDeclaration::AsyncGeneratorDeclaration(ag) => check_sym(ag.name().sym())?,
        }
    }
    Ok(())
}

/// Global sloppy direct `eval` declarations: check global lex clashes, then declare configurable globals.
fn emit_global_eval_decls(
    f: &mut Body<'_, '_>,
    var_decls: &[VarScopedDeclaration],
    annex_b: &[Sym],
    blocked: &HashSet<Sym>,
) -> R {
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
            VarScopedDeclaration::AsyncGeneratorDeclaration(ag) => {
                let name = f.name(ag.name().sym())?;
                f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
            }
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
            | VarScopedDeclaration::AsyncFunctionDeclaration(_)
            | VarScopedDeclaration::AsyncGeneratorDeclaration(_) => {
                let h = hoisted_from(d)?;
                declared.insert(h.name());
                let r = f.temp()?;
                f.hoisted(&h, r)?;
                let name = f.name(h.name())?;
                f.asm.emit(Op::DeclareFunction { name, a: r });
                f.free(r);
            }
        }
    }
    annex_b::emit_global_annex_b(f, annex_b, blocked, &mut declared)?;
    Ok(())
}

/// Sloppy function direct `eval` declarations: update existing static var slots or define on `eval_vars`.
fn emit_fn_eval_decls(
    f: &mut Body<'_, '_>,
    var_decls: &[VarScopedDeclaration],
    annex_b: &[Sym],
    blocked: &HashSet<Sym>,
) -> R {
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
            | VarScopedDeclaration::AsyncFunctionDeclaration(_)
            | VarScopedDeclaration::AsyncGeneratorDeclaration(_) => {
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
        }
    }
    annex_b::emit_fn_eval_annex_b(f, annex_b, blocked, &mut declared)?;
    Ok(())
}

fn hoisted_from(d: &VarScopedDeclaration) -> R<Hoisted> {
    match d {
        VarScopedDeclaration::FunctionDeclaration(fd) => Ok(Hoisted::Function(fd.clone())),
        VarScopedDeclaration::GeneratorDeclaration(gd) => Ok(Hoisted::Generator(gd.clone())),
        VarScopedDeclaration::AsyncFunctionDeclaration(ad) => Ok(Hoisted::Async(ad.clone())),
        VarScopedDeclaration::AsyncGeneratorDeclaration(ag) => Ok(Hoisted::AsyncGenerator(ag.clone())),
        VarScopedDeclaration::VariableDeclaration(_) => unsupported("var hoisting"),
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
        if let Some(idx) = self.chain.len().checked_sub(1) {
            self.chain[idx].var_scope = true;
            self.fn_var_scope = Some(idx);
        }
    }

    /// For sloppy functions that contain direct `eval`, allocates the dynamic `var` object scope.
    pub(super) fn maybe_enter_eval_vars(&mut self, has_eval: bool) -> R {
        if !self.flags.strict && has_eval {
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
                block_lex: false,
            });
        }
        Ok(())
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
                    Kind::Import => EvalBindingKind::Import,
                    Kind::Private => continue,
                };
                bindings.push(EvalBinding {
                    name: self.unit.text(sym).to_owned(),
                    slot,
                    kind,
                });
            }
            bindings.sort_by_key(|b| b.slot);
            let mut private: Vec<(String, u16)> = s
                .private
                .iter()
                .map(|(&sym, &slot)| (self.unit.text(sym).to_owned(), slot))
                .collect();
            private.sort_by_key(|&(_, slot)| slot);
            scopes.push(EvalScope {
                with_obj: s.with_obj,
                eval_vars: s.eval_vars,
                var_scope: s.var_scope,
                block_lex: s.block_lex,
                bindings,
                private,
            });
        }
        let in_function = self.depth > 0 || self.chain.iter().any(|s| s.var_scope);
        let allow_new_target = in_function || self.find(self.unit.own.new_target).is_some();
        let home = match self.ctx.home {
            Home::None => 0,
            Home::Prototype => 1,
            Home::Class => 2,
        };
        EvalSite {
            strict: self.flags.strict,
            in_function,
            arrow: self.flags.arrow,
            home,
            bound_this: self.ctx.bound_this,
            fields: self.ctx.fields,
            allow_new_target,
            in_field_init: self.ctx.in_field_init,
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
        if self.uses_list(c.args()) {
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
}
