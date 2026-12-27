//! Generator functions and `yield`.
use super::*;
use boa_ast::expression::Yield;
use boa_ast::function::{AsyncFunctionDeclaration, AsyncGeneratorDeclaration, AsyncGeneratorExpression, GeneratorDeclaration, GeneratorExpression};

/// A function a scope creates on entry.
pub(super) enum Hoisted {
    Function(FunctionDeclaration),
    Generator(GeneratorDeclaration),
    Async(AsyncFunctionDeclaration),
    AsyncGenerator(AsyncGeneratorDeclaration),
}

impl Hoisted {
    pub(super) fn name(&self) -> Sym {
        match self {
            Hoisted::Function(f) => f.name().sym(),
            Hoisted::Generator(g) => g.name().sym(),
            Hoisted::Async(a) => a.name().sym(),
            Hoisted::AsyncGenerator(g) => g.name().sym(),
        }
    }
}

impl<'a> Body<'a, '_> {
    pub(super) fn hoisted(&mut self, d: &Hoisted, r: u8) -> R {
        match d {
            Hoisted::Function(f) => self.closure_of(f, r),
            Hoisted::Generator(g) if g.contains_direct_eval() => unsupported("direct eval"),
            Hoisted::Generator(g) => self.generator(Some(g.name().sym()), false, g.parameters(), g.body(), g.scopes(), None, g.linear_span(), r),
            Hoisted::Async(a) => self.async_declaration(a, r),
            Hoisted::AsyncGenerator(g) => self.async_generator_declaration(g, r),
        }
    }

    pub(super) fn async_generator_declaration(&mut self, g: &AsyncGeneratorDeclaration, d: u8) -> R {
        if g.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_generator(Some(g.name().sym()), false, g.parameters(), g.body(), g.scopes(), None, g.linear_span(), d)
    }

    pub(super) fn async_generator_expression(&mut self, g: &AsyncGeneratorExpression, name: Option<Sym>, d: u8) -> R {
        if g.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_generator(name, g.has_binding_identifier(), g.parameters(), g.body(), g.scopes(), g.name_scope(), g.linear_span(), d)
    }

    #[allow(clippy::too_many_arguments)]
    fn async_generator(
        &mut self, name: Option<Sym>, named: bool, params: &FormalParameterList, body: &FunctionBody, scopes: &FunctionScopes,
        name_scope: Option<&Scope>, span: LinearSpan, d: u8,
    ) -> R {
        let strict = self.flags.strict || body.strict();
        let flags = Flags { strict, generator: true, async_fn: true, ..Flags::default() };
        self.function_in(Context::default(), name, "", named, flags, params, body, scopes, name_scope, Some(span), d)
    }

    pub(super) fn generator_expression(&mut self, g: &GeneratorExpression, name: Option<Sym>, d: u8) -> R {
        if g.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.generator(name, g.has_binding_identifier(), g.parameters(), g.body(), g.scopes(), g.name_scope(), g.linear_span(), d)
    }

    #[allow(clippy::too_many_arguments)]
    fn generator(
        &mut self, name: Option<Sym>, named: bool, params: &FormalParameterList, body: &FunctionBody, scopes: &FunctionScopes,
        name_scope: Option<&Scope>, span: LinearSpan, d: u8,
    ) -> R {
        let strict = self.flags.strict || body.strict();
        let flags = Flags { strict, generator: true, ..Flags::default() };
        self.function_in(Context::default(), name, "", named, flags, params, body, scopes, name_scope, Some(span), d)
    }

    /// The start of a generator function's own code: the parameters are bound and the declarations made, as the call
    /// does them, and the rest waits for the first `next`.
    pub(super) fn generator_start(&mut self) -> R {
        let g = self.temp()?;
        self.generator = Some(g);
        let on = self.asm.label();
        self.asm.jump(Op::Generator { d: g, to: 0 }, on);
        self.asm.emit(Op::Return { a: g });
        self.asm.bind(on);
        Ok(())
    }

    /// `yield e` into `d`. What follows a resumption by `return` is what a `return` statement here compiles to, so
    /// every `finally` around it runs.
    pub(super) fn yield_(&mut self, y: &Yield, d: u8) -> R {
        if y.delegate() {
            return unsupported("yield*");
        }
        let Some(g) = self.generator else { return unsupported("generator") };
        let a = self.temp()?;
        match y.target() {
            Some(e) => self.expr_to(e, a)?,
            None => self.undefined(a),
        }
        if self.flags.async_fn {
            self.emit_await(a, a)?;
        }
        let (on, next) = (self.asm.label(), self.asm.label());
        self.asm.jump(Op::Suspend { g, to: 0 }, on);
        self.asm.emit(Op::Return { a });
        self.asm.bind(on);
        self.asm.emit(Op::Resumed { d, m: a, g });
        self.asm.jump(Op::JumpFalse { a, to: 0 }, next);
        match self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map(|f| f.value) {
            Some(value) => {
                self.asm.emit(Op::Move { d: value, a: d });
                self.exit(Exit::Return);
            }
            None => self.return_(Some(d))?,
        }
        self.asm.bind(next);
        self.free(a);
        Ok(())
    }
}
