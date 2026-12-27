//! Async functions, async arrows, async methods and `await`.
use super::*;
use boa_ast::expression::Await;
use boa_ast::function::{AsyncArrowFunction, AsyncFunctionDeclaration, AsyncFunctionExpression};

impl<'a> Body<'a, '_> {
    pub(super) fn async_declaration(&mut self, f: &AsyncFunctionDeclaration, d: u8) -> R {
        if f.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_fn(Some(f.name().sym()), false, false, f.parameters(), f.body(), f.scopes(), None, f.linear_span(), d)
    }

    pub(super) fn async_expression(&mut self, f: &AsyncFunctionExpression, name: Option<Sym>, d: u8) -> R {
        if f.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_fn(name, f.has_binding_identifier(), false, f.parameters(), f.body(), f.scopes(), f.name_scope(), f.linear_span(), d)
    }

    pub(super) fn async_arrow(&mut self, f: &AsyncArrowFunction, name: Option<Sym>, d: u8) -> R {
        if f.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_fn(name, false, true, f.parameters(), f.body(), f.scopes(), None, f.linear_span(), d)
    }

    #[allow(clippy::too_many_arguments)]
    fn async_fn(
        &mut self, name: Option<Sym>, named: bool, arrow: bool, params: &FormalParameterList, body: &FunctionBody,
        scopes: &FunctionScopes, name_scope: Option<&Scope>, span: LinearSpan, d: u8,
    ) -> R {
        let strict = self.flags.strict || body.strict();
        let flags = Flags { strict, arrow, async_fn: true, ..Flags::default() };
        self.function_in(Context::default(), name, "", named, flags, params, body, scopes, name_scope, Some(span), d)
    }

    /// The start of an async function: creates the promise and suspended state before parameter evaluation so any
    /// synchronous throw (including parameter defaults or destructuring) rejects the returned promise.
    pub(super) fn async_start(&mut self) -> R<Label> {
        let g = self.temp()?;
        self.async_ctx = Some(g);
        self.asm.emit(Op::Async { d: g });
        let start = self.asm.label();
        self.asm.bind(start);
        Ok(start)
    }

    /// The end of an async function: resolves with `undefined` on fall-through, and catches any uncaught exception
    /// thrown from `start` onward to reject the returned promise.
    pub(super) fn async_finish(&mut self, start: Label) -> R {
        let Some(g) = self.async_ctx else { return Ok(()) };
        let a = self.temp()?;
        self.undefined(a);
        let end = self.asm.label();
        self.asm.bind(end);
        self.asm.emit(Op::AsyncSettle { d: a, g, a, reject: 0 });
        self.asm.emit(Op::Return { a });
        let catch = self.asm.label();
        self.asm.bind(catch);
        self.asm.emit(Op::AsyncSettle { d: a, g, a, reject: 1 });
        self.asm.emit(Op::Return { a });
        self.asm.handler(start, end, catch, a);
        self.free(a);
        Ok(())
    }

    /// Emits `await a` into `d`.
    pub(super) fn emit_await(&mut self, a: u8, d: u8) -> R {
        let Some(g) = self.async_ctx else { return unsupported("await") };
        let tmp = self.temp()?;
        let on = self.asm.label();
        self.asm.jump(Op::Await { d: tmp, a, g, to: 0 }, on);
        self.asm.emit(Op::Return { a: tmp });
        self.asm.bind(on);
        self.asm.emit(Op::Resumed { d, m: tmp, g });
        self.free(tmp);
        Ok(())
    }

    /// `await e` into `d`.
    pub(super) fn await_(&mut self, aw: &Await, d: u8) -> R {
        let a = self.temp()?;
        self.expr_to(aw.target(), a)?;
        self.emit_await(a, d)?;
        self.free(a);
        Ok(())
    }

    /// `return a;` inside an async function or async generator.
    pub(super) fn async_return(&mut self, a: Option<u8>) -> R {
        let Some(g) = self.async_ctx else { return Ok(()) };
        let v = self.temp()?;
        match a {
            Some(a) => self.asm.emit(Op::Move { d: v, a }),
            None => self.undefined(v),
        }
        if self.flags.generator {
            self.emit_await(v, v)?;
            self.asm.emit(Op::Return { a: v });
        } else {
            self.asm.emit(Op::AsyncSettle { d: v, g, a: v, reject: 0 });
            self.asm.emit(Op::Return { a: v });
        }
        self.free(v);
        Ok(())
    }

    /// Compiles an object literal method or accessor definition onto `d`.
    pub(super) fn object_method(&mut self, m: &boa_ast::expression::literal::ObjectMethodDefinition, d: u8) -> R {
        if m.contains_direct_eval() {
            return unsupported("direct eval");
        }
        match m.kind() {
            MethodDefinitionKind::Ordinary
            | MethodDefinitionKind::Get
            | MethodDefinitionKind::Set
            | MethodDefinitionKind::Async
            | MethodDefinitionKind::AsyncGenerator => {}
            MethodDefinitionKind::Generator => return unsupported("generator"),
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
        self.number_key = is_number(m.name());
        let flags = Flags {
            strict: self.flags.strict || m.body().strict(),
            method: true,
            generator: matches!(m.kind(), MethodDefinitionKind::AsyncGenerator),
            async_fn: matches!(m.kind(), MethodDefinitionKind::Async | MethodDefinitionKind::AsyncGenerator),
            ..Flags::default()
        };
        self.function_in(Context::default(), literal, prefix, false, flags, m.parameters(), m.body(), m.scopes(), None, Some(m.linear_span()), a)?;
        if literal.is_none() {
            self.asm.emit(Op::NameFunction { f: a, k, kind });
        }
        self.asm.emit(match m.kind() {
            MethodDefinitionKind::Get => Op::DefineGetter { o: d, k, a },
            MethodDefinitionKind::Set => Op::DefineSetter { o: d, k, a },
            _ => Op::DefineElem { o: d, k, a },
        });
        Ok(())
    }

    /// Compiles a block's hoisted function and async function declarations and its body.
    pub(super) fn block_body(&mut self, list: &StatementList, scope: Option<&Scope>) -> R {
        let mut functions = Vec::new();
        let mut async_fns = Vec::new();
        let mut async_gens = Vec::new();
        for item in list.statements() {
            let StatementListItem::Declaration(d) = item else { continue };
            match &**d {
                Declaration::FunctionDeclaration(f) => functions.push(f),
                Declaration::AsyncFunctionDeclaration(a) => async_fns.push(a),
                Declaration::AsyncGeneratorDeclaration(g) => async_gens.push(g),
                Declaration::GeneratorDeclaration(_) => return unsupported("a generator declared in a block"),
                _ => {}
            }
        }
        if !functions.is_empty() && !self.flags.strict {
            return unsupported("a function in a block of sloppy code");
        }
        let analysed: Vec<&Scope> = scope.into_iter().collect();
        self.enter(&analysed, |f, s| {
            s.extend(functions.iter().map(|d| Decl { name: d.name().sym(), kind: Kind::Var, value: None }));
            s.extend(async_fns.iter().map(|d| Decl { name: d.name().sym(), kind: Kind::Var, value: None }));
            s.extend(async_gens.iter().map(|d| Decl { name: d.name().sym(), kind: Kind::Var, value: None }));
            f.lexical_decls(list, s);
        })?;
        for d in functions {
            let t = self.temp()?;
            self.closure_of(d, t)?;
            self.initialise(d.name().sym(), t)?;
            self.free(t);
        }
        for d in async_fns {
            let t = self.temp()?;
            self.async_declaration(d, t)?;
            self.initialise(d.name().sym(), t)?;
            self.free(t);
        }
        for d in async_gens {
            let t = self.temp()?;
            self.async_generator_declaration(d, t)?;
            self.initialise(d.name().sym(), t)?;
            self.free(t);
        }
        if let Some(has_await) = using::using_mode(list) {
            self.with_using_scope(has_await, |f| f.statements(list))
        } else {
            self.statements(list)
        }
    }
}
