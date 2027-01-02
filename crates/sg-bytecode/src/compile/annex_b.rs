//! Block/switch function declarations and Annex B.3.2 sloppy-mode hoisting into the enclosing `VariableEnvironment`.
use super::*;
use boa_ast::operations::var_declared_names;
use boa_ast::visitor::NodeRef;

enum BlockFn<'ast> {
    Function(&'ast FunctionDeclaration),
    Generator(&'ast boa_ast::function::GeneratorDeclaration),
    Async(&'ast boa_ast::function::AsyncFunctionDeclaration),
    AsyncGenerator(&'ast boa_ast::function::AsyncGeneratorDeclaration),
}

impl BlockFn<'_> {
    fn name(&self) -> Sym {
        match self {
            BlockFn::Function(d) => d.name().sym(),
            BlockFn::Generator(d) => d.name().sym(),
            BlockFn::Async(d) => d.name().sym(),
            BlockFn::AsyncGenerator(d) => d.name().sym(),
        }
    }
}

/// Unwraps nested `Statement::Labelled` down to a `LabelledItem::FunctionDeclaration`, if any.
pub(super) fn labelled_fn(mut s: &Statement) -> Option<&FunctionDeclaration> {
    while let Statement::Labelled(l) = s {
        match l.item() {
            LabelledItem::FunctionDeclaration(f) => return Some(f),
            LabelledItem::Statement(inner) => s = inner,
        }
    }
    None
}

/// Collects direct function/generator/async/labelled-function declarations from block or switch statement lists.
fn collect_block_fns<'ast>(lists: &[&'ast StatementList]) -> Vec<BlockFn<'ast>> {
    let mut out = Vec::new();
    for list in lists {
        for item in list.statements() {
            match item {
                StatementListItem::Declaration(d) => match &**d {
                    Declaration::FunctionDeclaration(f) => out.push(BlockFn::Function(f)),
                    Declaration::GeneratorDeclaration(g) => out.push(BlockFn::Generator(g)),
                    Declaration::AsyncFunctionDeclaration(a) => out.push(BlockFn::Async(a)),
                    Declaration::AsyncGeneratorDeclaration(ag) => out.push(BlockFn::AsyncGenerator(ag)),
                    _ => {}
                },
                StatementListItem::Statement(s) => {
                    if let Some(f) = labelled_fn(s) {
                        out.push(BlockFn::Function(f));
                    }
                }
            }
        }
    }
    out
}

/// Declares global Annex B.3.2.2 / B.3.2.3 hoisted function bindings (`Op::DeclareVar`) for each unblocked name.
pub(super) fn emit_global_annex_b(
    f: &mut Body<'_, '_>,
    names: &[Sym],
    blocked: &HashSet<Sym>,
    declared: &mut HashSet<Sym>,
) -> R {
    for &name in names {
        if blocked.contains(&name) || !declared.insert(name) {
            continue;
        }
        let key = f.name(name)?;
        f.asm.emit(Op::DeclareVar { name: key });
    }
    Ok(())
}

/// Declares function-scope direct `eval` Annex B.3.2.3 bindings on `eval_vars` when not already statically bound.
pub(super) fn emit_fn_eval_annex_b(
    f: &mut Body<'_, '_>,
    names: &[Sym],
    blocked: &HashSet<Sym>,
    declared: &mut HashSet<Sym>,
) -> R {
    let var_scope_idx = f.chain.iter().rposition(|s| s.var_scope);
    let dyn_scope_idx = f.chain.iter().rposition(|s| s.eval_vars);
    for &name in names {
        if blocked.contains(&name) || !declared.insert(name) {
            continue;
        }
        let has_static = var_scope_idx.is_some_and(|idx| f.chain[idx].names.contains_key(&name));
        if !has_static {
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
    Ok(())
}

/// The `var` names of a program or a function's body, in an order that its source alone decides: that of its symbols,
/// which the parser numbers as it meets them. A function may be compiled several times, with the functions inside it
/// kept from the first time, and those know its variables by slot: the slots must come out the same each time.
pub(super) fn var_names<'n, N>(node: &'n N) -> Vec<Sym>
where
    &'n N: Into<NodeRef<'n>>,
{
    let mut names: Vec<Sym> = var_declared_names(node).into_iter().collect();
    names.sort_unstable();
    names
}

impl Body<'_, '_> {
    /// Collects function `var` names plus non-strict Annex B.3.2.1 hoisted block-function names, each once and in the
    /// order of [`var_names`], recording formal-parameter and `arguments` blockers on `self`.
    pub(super) fn function_vars(&mut self, params: &FormalParameterList, body: &FunctionBody, hidden: bool) -> Vec<Sym> {
        let mut vars = var_names(body);
        if self.flags.strict {
            return vars;
        }
        for p in params.as_ref() {
            self.annex_b_blocked.extend(bound_names(p.variable()));
        }
        if !self.flags.arrow && !hidden {
            self.annex_b_blocked.insert(Sym::ARGUMENTS);
        }
        let body_lex: HashSet<Sym> = lexically_declared_names(body).into_iter().collect();
        for name in annex_b_function_declarations_names(body) {
            if !self.annex_b_blocked.contains(&name) && !body_lex.contains(&name) {
                vars.push(name);
            }
        }
        vars.sort_unstable();
        vars.dedup();
        vars
    }

    /// Enters a `Block` or `Switch` lexical scope and instantiates all direct function-like declarations in it.
    pub(super) fn enter_block_decls(&mut self, analysed: &[&Scope], lists: &[&StatementList]) -> R {
        let fns = collect_block_fns(lists);
        self.enter(analysed, |f, s| {
            s.extend(fns.iter().map(|d| Decl { name: d.name(), kind: Kind::Var, value: None }));
            for list in lists {
                f.lexical_decls(list, s);
            }
        })?;
        if let Some(last) = self.chain.last_mut() {
            last.block_lex = true;
        }
        for d in fns {
            let t = self.temp()?;
            match d {
                BlockFn::Function(f) => self.closure_of(f, t)?,
                BlockFn::Generator(g) => self.generator_declaration(g, t)?,
                BlockFn::Async(a) => self.async_declaration(a, t)?,
                BlockFn::AsyncGenerator(ag) => self.async_generator_declaration(ag, t)?,
            }
            self.initialise(d.name(), t)?;
            self.free(t);
        }
        Ok(())
    }

    /// Returns whether any scope in `self.chain[start..end]` lexically shadows `name` for Annex B.3.2 hoisting.
    fn annex_b_shadowed(&self, start: usize, end: usize, name: Sym) -> bool {
        for s in &self.chain[start..end] {
            if s.block_lex {
                if s.names.contains_key(&name) {
                    return true;
                }
            } else if matches!(s.names.get(&name).map(|b| b.kind), Some(Kind::Let | Kind::Const)) {
                return true;
            }
        }
        false
    }

    /// Annex B.3.2 runtime evaluation of a block/switch `FunctionDeclaration`: copies the block binding's current
    /// value into the enclosing `VariableEnvironment` unless strict or lexically/parameter-blocked.
    pub(super) fn annex_b_copy(&mut self, name: Sym, end: boa_ast::Position) -> R {
        if self.flags.strict || self.module {
            return Ok(());
        }
        let Some(cur) = self.chain.len().checked_sub(1) else {
            return Ok(());
        };
        if !self.chain[cur].block_lex || self.annex_b_blocked.contains(&name) {
            return Ok(());
        }
        if !self.eval_in_fn && self.fn_var_scope.is_none() && self.unit.top_lex.contains(&name) {
            return Ok(());
        }
        let start = self.fn_var_scope.unwrap_or(0);
        if self.annex_b_shadowed(start, cur, name) {
            return Ok(());
        }
        let Some(&cur_bound) = self.chain[cur].names.get(&name) else {
            return Ok(());
        };
        let t = self.temp()?;
        self.get(cur, cur_bound.place, t)?;
        if let Some(vi) = self.fn_var_scope {
            if let Some(&vb) = self.chain[vi].names.get(&name) {
                match vb.place {
                    Place::Slot(slot) => {
                        let (env, depth) = self.reach(vi)?;
                        self.asm.emit(Op::StoreEnv { env, depth, slot, a: t });
                    }
                    place => self.put(None, place, t),
                }
            } else if self.eval_in_fn {
                if let Some(di) = self.chain.iter().rposition(|s| s.eval_vars) {
                    let obj = self.temp()?;
                    let (env, depth) = self.reach(di)?;
                    self.asm.emit(Op::LoadEnv { d: obj, env, depth, slot: 0 });
                    let key = self.name(name)?;
                    let fb = self.asm.feedback()?;
                    self.asm.emit(Op::SetProp { o: obj, name: key, a: t, fb });
                    self.free(obj);
                }
            }
        } else {
            let key = self.name(name)?;
            // The global may have a setter by now.
            self.mark_at(end);
            self.asm.emit(Op::StoreGlobalVar { name: key, a: t });
        }
        self.free(t);
        Ok(())
    }
}
