//! Async functions, async arrows, async methods and `await`.
use super::*;
use boa_ast::expression::Await;
use boa_ast::function::{AsyncArrowFunction, AsyncFunctionDeclaration, AsyncFunctionExpression};

impl<'a> Body<'a, '_> {
    pub(super) fn async_declaration(&mut self, f: &AsyncFunctionDeclaration, d: u8) -> R {
        if f.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_fn(Some(f.name().sym()), false, false, f.parameters(), f.body(), f.scopes(), None, d)
    }

    pub(super) fn async_expression(&mut self, f: &AsyncFunctionExpression, name: Option<Sym>, d: u8) -> R {
        if f.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_fn(name, f.has_binding_identifier(), false, f.parameters(), f.body(), f.scopes(), f.name_scope(), d)
    }

    pub(super) fn async_arrow(&mut self, f: &AsyncArrowFunction, name: Option<Sym>, d: u8) -> R {
        if f.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.async_fn(name, false, true, f.parameters(), f.body(), f.scopes(), None, d)
    }

    #[allow(clippy::too_many_arguments)]
    fn async_fn(
        &mut self, name: Option<Sym>, named: bool, arrow: bool, params: &FormalParameterList, body: &FunctionBody,
        scopes: &FunctionScopes, name_scope: Option<&Scope>, d: u8,
    ) -> R {
        let strict = self.flags.strict || body.strict();
        let flags = Flags { strict, arrow, async_fn: true, ..Flags::default() };
        self.function_in(Context::default(), name, "", named, flags, params, body, scopes, name_scope, d)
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

    /// `await e` into `d`.
    pub(super) fn await_(&mut self, aw: &Await, d: u8) -> R {
        let Some(g) = self.async_ctx else { return unsupported("await") };
        let a = self.temp()?;
        self.expr_to(aw.target(), a)?;
        let on = self.asm.label();
        self.asm.jump(Op::Await { d: a, a, g, to: 0 }, on);
        self.asm.emit(Op::Return { a });
        self.asm.bind(on);
        self.asm.emit(Op::Resumed { d, m: a, g });
        self.free(a);
        Ok(())
    }
}
