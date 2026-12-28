//! Classic `<script>` compilation (ECMAScript §16.1.7 GlobalDeclarationInstantiation):
//! top-level `let`, `const`, and `class` declarations live in the realm's global lexical table rather than in a
//! script-local register frame, so later `<script>`s in the same realm share them and redeclarations throw a
//! `SyntaxError` atomically before any binding is created.

use super::*;

/// Compiles `source` as a classic `<script>` whose top-level `let`, `const`, and `class` bindings are stored in the
/// realm's global lexical table and shared across scripts in that realm.
pub fn compile_script(source: &str, stack: usize) -> R<Rc<Function>> {
    let syntax = |e: String| CompileError::Syntax(e);
    let mut interner = Interner::new();
    let mut parser = Parser::new(Source::from_bytes(source));
    parser.set_stack_budget(stack);
    parser.set_regexp_by_caller();
    let (mut script, _) = parser
        .parse_script_unanalyzed(&mut interner)
        .map_err(|e| if e.is_stack_overflow() { CompileError::TooDeep } else { syntax(e.to_string()) })?;
    regexp::check_all(&interner, &script)?;
    let strict = script.strict();
    let global = Scope::new_global();
    script.analyze_scope(&global, &interner).map_err(|e| syntax(e.to_owned()))?;

    let mut unit = Unit::new(&mut interner, source);
    let mut lex_decls = Vec::new();
    for item in script.statements().statements() {
        let StatementListItem::Declaration(d) = item else { continue };
        match &**d {
            Declaration::Lexical(d) => {
                let is_const = d.is_const();
                for name in bound_names(d) {
                    unit.top_lex.insert(name);
                    lex_decls.push((name, is_const));
                }
            }
            Declaration::ClassDeclaration(c) => {
                let name = c.name().sym();
                unit.top_lex.insert(name);
                lex_decls.push((name, false));
            }
            _ => {}
        }
    }

    let mut chain = Vec::new();
    unit.function(&mut chain, String::new(), Flags { strict, script: true, ..Flags::default() }, 0, 0, |f| {
        let var_decls = var_scoped_declarations(&script);
        // 1. Atomic pre-checks (ECMAScript §16.1.7 steps 5-8): throw before creating any binding.
        for &(name, _) in &lex_decls {
            let name = f.name(name)?;
            f.asm.emit(Op::CheckGlobalLex { name });
        }
        let mut checked_vars = HashSet::new();
        for d in &var_decls {
            match d {
                VarScopedDeclaration::VariableDeclaration(d) => {
                    for name in bound_names(d) {
                        if checked_vars.insert(name) {
                            let name = f.name(name)?;
                            f.asm.emit(Op::CheckGlobalVar { name, func: 0 });
                        }
                    }
                }
                VarScopedDeclaration::FunctionDeclaration(d) => {
                    let name = f.name(d.name().sym())?;
                    f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
                }
                VarScopedDeclaration::GeneratorDeclaration(d) => {
                    let name = f.name(d.name().sym())?;
                    f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
                }
                VarScopedDeclaration::AsyncFunctionDeclaration(d) => {
                    let name = f.name(d.name().sym())?;
                    f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
                }
                VarScopedDeclaration::AsyncGeneratorDeclaration(d) => {
                    let name = f.name(d.name().sym())?;
                    f.asm.emit(Op::CheckGlobalVar { name, func: 1 });
                }
            }
        }

        // 2. Declare global lexical bindings in TDZ.
        for &(name, is_const) in &lex_decls {
            let name = f.name(name)?;
            f.asm.emit(Op::DeclareGlobalLex { name, immutable: i8::from(is_const) });
        }

        // 3. Declare global `var` and hoisted `function` bindings (global even in strict classic scripts).
        let mut declared = HashSet::new();
        for d in var_decls {
            match d {
                VarScopedDeclaration::VariableDeclaration(d) => {
                    for name in bound_names(&d) {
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
                    let d = match d {
                        VarScopedDeclaration::FunctionDeclaration(d) => Hoisted::Function(d),
                        VarScopedDeclaration::GeneratorDeclaration(d) => Hoisted::Generator(d),
                        VarScopedDeclaration::AsyncFunctionDeclaration(d) => Hoisted::Async(d),
                        VarScopedDeclaration::AsyncGeneratorDeclaration(d) => Hoisted::AsyncGenerator(d),
                        _ => unreachable!("matched above"),
                    };
                    declared.insert(d.name());
                    let r = f.temp()?;
                    f.hoisted(&d, r)?;
                    let name = f.name(d.name())?;
                    f.asm.emit(Op::DeclareFunction { name, a: r });
                    f.free(r);
                }
            }
        }
        if !strict {
            let annex_b = annex_b_function_declarations_names(&script);
            let blocked = f.unit.top_lex.clone();
            annex_b::emit_global_annex_b(f, &annex_b, &blocked, &mut declared)?;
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

impl Body<'_, '_> {
    /// These statements supply undefined when their selected body has no value.
    /// Empty blocks and declarations instead preserve the preceding value.
    pub(super) fn begin_completion(&mut self, statement: &Statement) {
        let Some(result) = self.completion else { return };
        if matches!(statement,
            Statement::If(_) | Statement::Try(_) | Statement::Switch(_) |
            Statement::WhileLoop(_) | Statement::DoWhileLoop(_) | Statement::ForLoop(_) |
            Statement::ForInLoop(_) | Statement::ForOfLoop(_) | Statement::With(_)
        ) {
            self.undefined(result);
        }
    }

    pub(super) fn expression_statement(&mut self, e: &Expression) -> R {
        let Some(result) = self.completion else { return self.effect(e) };
        let value = self.expr(e)?;
        if value != result {
            self.asm.emit(Op::Move { d: result, a: value });
        }
        self.free(value);
        Ok(())
    }
}
