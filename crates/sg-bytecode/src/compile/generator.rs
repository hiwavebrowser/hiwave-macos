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
            Hoisted::Generator(g) => self.generator_declaration(g, r),
            Hoisted::Async(a) => self.async_declaration(a, r),
            Hoisted::AsyncGenerator(g) => self.async_generator_declaration(g, r),
        }
    }

    pub(super) fn generator_declaration(&mut self, g: &GeneratorDeclaration, d: u8) -> R {
        self.generator(Some(g.name().sym()), false, g.parameters(), g.body(), g.scopes(), None, g.linear_span(), d)
    }

    pub(super) fn async_generator_declaration(&mut self, g: &AsyncGeneratorDeclaration, d: u8) -> R {
        self.async_generator(Some(g.name().sym()), false, g.parameters(), g.body(), g.scopes(), None, g.linear_span(), d)
    }

    pub(super) fn async_generator_expression(&mut self, g: &AsyncGeneratorExpression, name: Option<Sym>, d: u8) -> R {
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

    /// `yield e` or `yield* e` into `d`. What follows a resumption by `return` is what a `return` statement here
    /// compiles to, so every `finally` around it runs.
    pub(super) fn yield_(&mut self, y: &Yield, d: u8) -> R {
        let Some(g) = self.generator else { return unsupported("generator") };
        if y.delegate() {
            return self.yield_star(y, g, d);
        }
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
        self.generator_return(d)?;
        self.asm.bind(next);
        self.free(a);
        Ok(())
    }

    /// Unwinds a generator `return(value)` through any enclosing `finally` blocks.
    fn generator_return(&mut self, value: u8) -> R {
        match self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map(|f| f.value) {
            Some(slot) => {
                self.asm.emit(Op::Move { d: slot, a: value });
                self.exit(Exit::Return);
                Ok(())
            }
            None => self.return_(Some(value)),
        }
    }

    /// Emits one `yield*` method call (`next`/`throw`/`return`), checks the result object, branches to `on_done`
    /// when `result.done` is truthy, otherwise loads `result.value` into `sent` and jumps to `do_yield`.
    #[allow(clippy::too_many_arguments)]
    fn emit_yield_star_step(
        &mut self,
        callee: u8,
        iterator: u8,
        sent: u8,
        raw: u8,
        tmp: u8,
        sync: Option<u8>,
        k_done: u16,
        k_value: u16,
        on_done: Label,
        do_yield: Label,
    ) -> R {
        let call_top = self.top;
        let (w, this, arg) = (self.temp()?, self.temp()?, self.temp()?);
        self.asm.emit(Op::Move { d: w, a: callee });
        self.asm.emit(Op::Move { d: this, a: iterator });
        self.asm.emit(Op::Move { d: arg, a: sent });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d: raw, w, argc: 1, fb });
        self.top = call_top;
        if let Some(sync) = sync {
            let got = self.asm.label();
            self.asm.jump(Op::JumpTrue { a: sync, to: 0 }, got);
            self.emit_await(raw, raw)?;
            self.asm.bind(got);
        }
        self.asm.emit(Op::CheckIterResult { a: raw });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: tmp, o: raw, name: k_done, fb });
        self.asm.jump(Op::JumpTrue { a: tmp, to: 0 }, on_done);
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: sent, o: raw, name: k_value, fb });
        self.asm.jump(Op::Jump { to: 0 }, do_yield);
        Ok(())
    }

    /// `yield* e` into `d` (ES2024 §15.5.5), handling both sync and async generators.
    fn yield_star(&mut self, y: &Yield, g: u8, d: u8) -> R {
        let saved_top = self.top;
        let is_async = self.flags.async_fn;
        let (iterator, next_method) = (self.temp()?, self.temp()?);
        let sync = if is_async { Some(self.temp()?) } else { None };
        let iterable = self.temp()?;
        match y.target() {
            Some(e) => self.expr_to(e, iterable)?,
            None => self.undefined(iterable),
        }
        if let Some(sync) = sync {
            self.asm.emit(Op::GetAsyncIterator { d: iterator, n: next_method, a: iterable, sync });
        } else {
            self.asm.emit(Op::GetIterator { d: iterator, n: next_method, a: iterable });
        }
        self.free(iterable);

        // kind: 0 = next, 1 = throw, 2 = return
        let (kind, sent, raw, tmp) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        self.asm.emit(Op::LoadInt { d: kind, i: 0 });
        self.undefined(sent);

        let k_done = self.asm.string(&['d' as u16, 'o' as u16, 'n' as u16, 'e' as u16])?;
        let k_value = self.asm.string(&['v' as u16, 'a' as u16, 'l' as u16, 'u' as u16, 'e' as u16])?;
        let k_throw = self.asm.string(&['t' as u16, 'h' as u16, 'r' as u16, 'o' as u16, 'w' as u16])?;
        let k_return = self.asm.string(&['r' as u16, 'e' as u16, 't' as u16, 'u' as u16, 'r' as u16, 'n' as u16])?;

        let (top, check_throw, do_return, do_yield, done_normal, done_return, no_throw, no_return) = (
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
        );

        self.asm.bind(top);

        // ---- Case 0: Normal (next) ----
        self.asm.emit(Op::LoadInt { d: tmp, i: 0 });
        self.compare_branch(RelationalOp::StrictEqual, kind, tmp, check_throw, false)?;
        self.emit_yield_star_step(next_method, iterator, sent, raw, tmp, sync, k_done, k_value, done_normal, do_yield)?;

        // ---- Case 1: Throw ----
        self.asm.bind(check_throw);
        self.asm.emit(Op::LoadInt { d: tmp, i: 1 });
        self.compare_branch(RelationalOp::StrictEqual, kind, tmp, do_return, false)?;
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: tmp, o: iterator, name: k_throw, fb });
        self.asm.jump(Op::JumpNullish { a: tmp, to: 0 }, no_throw);
        self.emit_yield_star_step(tmp, iterator, sent, raw, tmp, sync, k_done, k_value, done_normal, do_yield)?;

        self.asm.bind(no_throw);
        if let Some(sync) = sync {
            self.emit_async_iterator_close(iterator, sync, false)?;
        } else {
            self.asm.emit(Op::IteratorClose { i: iterator, quiet: 0 });
        }
        // Calling undefined raises a genuine TypeError in the active realm (iterator lacks a 'throw' method).
        let call_top = self.top;
        let (w, this) = (self.temp()?, self.temp()?);
        self.undefined(w);
        self.undefined(this);
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d: tmp, w, argc: 0, fb });
        self.top = call_top;

        // ---- Case 2: Return ----
        self.asm.bind(do_return);
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: tmp, o: iterator, name: k_return, fb });
        self.asm.jump(Op::JumpNullish { a: tmp, to: 0 }, no_return);
        self.emit_yield_star_step(tmp, iterator, sent, raw, tmp, sync, k_done, k_value, done_return, do_yield)?;

        self.asm.bind(no_return);
        self.generator_return(sent)?;

        self.asm.bind(done_return);
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: sent, o: raw, name: k_value, fb });
        if let Some(sync) = sync {
            let ready = self.asm.label();
            self.asm.jump(Op::JumpFalse { a: sync, to: 0 }, ready);
            self.emit_await(sent, sent)?;
            self.asm.bind(ready);
        }
        self.generator_return(sent)?;

        // ---- Yield inner value and resume into next / return / throw ----
        self.asm.bind(do_yield);
        if is_async {
            self.emit_await(sent, sent)?;
        }
        let (on, resume_start, resume_end, resume_catch, is_return_lbl) = (
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
        );
        self.asm.jump(Op::Suspend { g, to: 0 }, on);
        self.asm.emit(Op::Return { a: sent });
        self.asm.bind(on);
        self.asm.bind(resume_start);
        self.asm.emit(Op::Resumed { d: sent, m: tmp, g });
        self.asm.bind(resume_end);
        self.asm.jump(Op::JumpTrue { a: tmp, to: 0 }, is_return_lbl);
        self.asm.emit(Op::LoadInt { d: kind, i: 0 });
        self.asm.jump(Op::Loop { to: 0 }, top);
        self.asm.bind(is_return_lbl);
        self.asm.emit(Op::LoadInt { d: kind, i: 2 });
        self.asm.jump(Op::Loop { to: 0 }, top);
        self.asm.bind(resume_catch);
        self.asm.handler(resume_start, resume_end, resume_catch, sent);
        self.asm.emit(Op::LoadInt { d: kind, i: 1 });
        self.asm.jump(Op::Loop { to: 0 }, top);

        // ---- Inner iterator completed normally: yield* evaluates to raw.value ----
        self.asm.bind(done_normal);
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d, o: raw, name: k_value, fb });
        if let Some(sync) = sync {
            let ready = self.asm.label();
            self.asm.jump(Op::JumpFalse { a: sync, to: 0 }, ready);
            self.emit_await(d, d)?;
            self.asm.bind(ready);
        }
        self.top = saved_top;
        Ok(())
    }
}
