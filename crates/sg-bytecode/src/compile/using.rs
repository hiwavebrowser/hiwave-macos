//! `using` and `await using` declarations (Explicit Resource Management).
use super::*;

/// Returns `Some(has_await_using)` if any top-level declaration in `list` is `using` or `await using`.
pub(super) fn using_mode(list: &StatementList) -> Option<bool> {
    let mut found = false;
    let mut has_await = false;
    for item in list.statements() {
        let StatementListItem::Declaration(d) = item else { continue };
        let Declaration::Lexical(lex) = &**d else { continue };
        match lex {
            LexicalDeclaration::Using(_) => found = true,
            LexicalDeclaration::AwaitUsing(_) => {
                found = true;
                has_await = true;
            }
            _ => {}
        }
    }
    found.then_some(has_await)
}

/// Returns `Some(is_await)` for a `LexicalDeclaration` if it is `using` or `await using`.
pub(super) fn decl_using_mode(d: &LexicalDeclaration) -> Option<bool> {
    match d {
        LexicalDeclaration::Using(_) => Some(false),
        LexicalDeclaration::AwaitUsing(_) => Some(true),
        _ => None,
    }
}

impl<'a> Body<'a, '_> {
    /// Evaluates a `using` or `await using` variable list, registering each resource on the active disposal stack.
    pub(super) fn using_lexical(&mut self, list: &[Variable], async_mode: bool) -> R {
        let Some(&stack) = self.using_stacks.last() else {
            return unsupported("using");
        };
        for v in list {
            let Binding::Identifier(id) = v.binding() else {
                return unsupported("destructuring in using");
            };
            let Some(e) = v.init() else {
                return unsupported("using without initializer");
            };
            let t = self.temp()?;
            self.expr_to(e, t)?;
            self.asm.emit(Op::AddDisposable { stack, a: t, async_mode: i8::from(async_mode) });
            self.initialise(id.sym(), t)?;
            self.free(t);
        }
        Ok(())
    }

    /// Wraps `inner` in a disposal scope whose resources are released in LIFO order on every exit path.
    pub(super) fn with_using_scope(&mut self, has_await: bool, inner: impl FnOnce(&mut Self) -> R) -> R {
        if has_await && self.async_ctx.is_none() {
            return unsupported("await using outside async function");
        }
        let (stack, why, value) = (self.temp()?, self.temp()?, self.temp()?);
        self.asm.emit(Op::NewArray { d: stack });
        let (start, stop, handler, run, end) = (
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
        );
        self.targets.push(Target {
            labels: Vec::new(),
            plain: false,
            on_break: run,
            on_continue: None,
            finally: Some(Finally { why, value, start: run, exits: Vec::new() }),
        });
        self.using_stacks.push(stack);
        self.asm.bind(start);
        inner(self)?;
        self.asm.bind(stop);
        self.using_stacks.pop();
        let exits = self.targets.pop().and_then(|t| t.finally).map(|f| f.exits).unwrap_or_default();
        self.asm.emit(Op::LoadInt { d: why, i: 0 });
        self.asm.jump(Op::Jump { to: 0 }, run);
        self.asm.bind(handler);
        self.asm.handler(start, stop, handler, value);
        self.asm.emit(Op::LoadInt { d: why, i: 1 });
        self.asm.bind(run);
        if !has_await {
            self.asm.emit(Op::DisposeSync { stack, err: value, why });
        } else {
            self.emit_async_dispose(stack, value, why)?;
        }
        let n = self.temp()?;
        for (i, exit) in exits.into_iter().enumerate() {
            let other = self.asm.label();
            self.asm.emit(Op::LoadInt { d: n, i: i as i32 + 2 });
            self.compare_branch(RelationalOp::StrictEqual, why, n, other, false)?;
            match exit {
                Exit::Return => match self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map(|f| f.value) {
                    Some(outer) => {
                        self.asm.emit(Op::Move { d: outer, a: value });
                        self.exit(Exit::Return);
                    }
                    None => self.return_(Some(value))?,
                },
                to @ Exit::To(..) => self.exit(to),
            }
            self.asm.bind(other);
        }
        self.asm.bind(end);
        self.free(stack);
        Ok(())
    }

    fn emit_async_dispose(&mut self, stack: u8, value: u8, why: u8) -> R {
        let top = self.top;
        let has_err = self.temp()?;
        let one = self.temp()?;
        self.asm.emit(Op::LoadInt { d: one, i: 1 });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::StrictEq { d: has_err, a: why, b: one, fb });
        self.free(one);
        let (f, this_val, mode, raw, caught_err) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        let (d_top, d_done, d_ok) = (self.asm.label(), self.asm.label(), self.asm.label());
        self.asm.bind(d_top);
        self.asm.emit(Op::DisposePop { d: f, o: this_val, mode, stack });
        let neg = self.temp()?;
        self.asm.emit(Op::LoadInt { d: neg, i: 0 });
        self.compare_branch(RelationalOp::LessThan, mode, neg, d_done, true)?;
        self.free(neg);
        let (c_start, c_stop, c_catch, after_call, do_await, skip_call) = (
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
            self.asm.label(),
        );
        self.asm.bind(c_start);
        // mode == 0: sync `using` in an async block (call synchronously, no await)
        // mode == 1: async `Symbol.asyncDispose` (or nullish tick when `f` is undefined): call if not nullish, await result
        // mode == 2: sync `Symbol.dispose` fallback for `await using`: call synchronously, then await undefined
        self.undefined(raw);
        self.asm.jump(Op::JumpNullish { a: f, to: 0 }, skip_call);
        let (w, this_slot) = (self.temp()?, self.temp()?);
        self.asm.emit(Op::Move { d: w, a: f });
        self.asm.emit(Op::Move { d: this_slot, a: this_val });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d: raw, w, argc: 0, fb });
        self.free(w);
        self.asm.bind(skip_call);
        // Check mode: if mode == 0, skip await; if mode == 2, clear raw to undefined before awaiting.
        let m_cmp = self.temp()?;
        self.asm.emit(Op::LoadInt { d: m_cmp, i: 0 });
        self.compare_branch(RelationalOp::StrictEqual, mode, m_cmp, after_call, true)?;
        self.asm.emit(Op::LoadInt { d: m_cmp, i: 1 });
        self.compare_branch(RelationalOp::StrictEqual, mode, m_cmp, do_await, true)?;
        self.undefined(raw);
        self.asm.bind(do_await);
        self.free(m_cmp);
        self.emit_await(raw, raw)?;
        self.asm.bind(after_call);
        self.asm.bind(c_stop);
        self.asm.jump(Op::Loop { to: 0 }, d_top);
        self.asm.bind(c_catch);
        self.asm.handler(c_start, c_stop, c_catch, caught_err);
        self.asm.emit(Op::SuppressError { d: value, prev: value, new_err: caught_err, has_err });
        self.asm.emit(Op::LoadImm { d: has_err, v: Imm::True });
        self.asm.jump(Op::Loop { to: 0 }, d_top);
        self.asm.bind(d_done);
        self.asm.jump(Op::JumpFalse { a: has_err, to: 0 }, d_ok);
        self.asm.emit(Op::Throw { a: value });
        self.asm.bind(d_ok);
        self.top = top;
        Ok(())
    }
}
