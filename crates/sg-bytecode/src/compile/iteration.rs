//! The `for` loops, spread and the patterns of destructuring.
use super::*;

impl<'a> Body<'a, '_> {
    pub(super) fn for_loop(&mut self, labels: Vec<Sym>, s: &ForLoop) -> R {
        let mut fresh = None;
        let mut scoped = false;
        let mut init_using = None;
        match s.init() {
            None => {}
            Some(ForLoopInitializer::Expression(e)) => self.effect(e)?,
            Some(ForLoopInitializer::Var(v)) => self.variables(v.0.as_ref(), false)?,
            Some(ForLoopInitializer::Lexical(l)) => {
                let d = l.declaration();
                init_using = using::decl_using_mode(d);
                let kind = if d.is_const() || init_using.is_some() { Kind::Const } else { Kind::Let };
                self.enter(&[l.scope()], |_, s| s.extend(bound_names(d).into_iter().map(|name| Decl { name, kind, value: None })))?;
                scoped = true;
                if init_using.is_none() {
                    self.lexical(d)?;
                }
                // Each turn has its own bindings, which matters only when something captured them.
                fresh = self.chain.last().and_then(|s| s.env).filter(|_| kind == Kind::Let);
            }
        }
        let run_loop = |f: &mut Self| -> R {
            if let Some(ForLoopInitializer::Lexical(l)) = s.init().filter(|_| init_using.is_some()) {
                f.lexical(l.declaration())?;
            }
            if let Some(env) = fresh {
                f.asm.emit(Op::CopyEnv { d: env, a: env });
            }
            f.looped(labels, |f, top, end, next| {
                f.asm.bind(top);
                if let Some(e) = s.condition() {
                    f.branch(e, end, false)?;
                }
                f.statement(s.body())?;
                f.asm.bind(next);
                if let Some(env) = fresh {
                    f.asm.emit(Op::CopyEnv { d: env, a: env });
                }
                s.final_expr().map_or(Ok(()), |e| f.effect(e))
            })
        };
        if let Some(has_await) = init_using {
            self.with_using_scope(has_await, run_loop)?;
        } else {
            run_loop(self)?;
        }
        if scoped {
            self.leave();
        }
        Ok(())
    }

    pub(super) fn for_in(&mut self, labels: Vec<Sym>, s: &ForInLoop) -> R {
        use IterableLoopInitializer as Head;
        // A `let` or `const` in the head is a new variable every turn.
        let lexical = match s.initializer() {
            Head::Let(b) => Some((bound_names(b), Kind::Let)),
            Head::Const(b) => Some((bound_names(b), Kind::Const)),
            Head::Identifier(_) | Head::Access(PropertyAccess::Simple(_)) | Head::Pattern(_) => None,
            Head::Var(v) => {
                // `for (var k = v in o)`, which sloppy code may still write.
                if let (Binding::Identifier(id), Some(init)) = (v.binding(), v.init()) {
                    let t = self.temp()?;
                    self.expr_to(init, t)?;
                    self.initialise(id.sym(), t)?;
                    self.free(t);
                }
                None
            }
            Head::Access(_) => return unsupported("class"),
            Head::Using(_) | Head::AwaitUsing(_) => return unsupported("using"),
        };
        // The object is read where the head's name exists and holds nothing yet.
        let state = self.temp()?;
        let before: Vec<&Scope> = s.target_scope().into_iter().collect();
        if let Some((names, _)) = &lexical {
            self.enter(&before, |_, d| d.extend(names.iter().map(|&name| Decl { name, kind: Kind::Let, value: None })))?;
        }
        let object = self.temp()?;
        self.expr_to(s.target(), object)?;
        self.asm.emit(Op::ForInStart { d: state, a: object });
        self.free(object);
        if lexical.is_some() {
            self.leave();
        }
        self.looped(labels, |f, top, end, next| {
            f.asm.bind(top);
            let key = f.temp()?;
            f.asm.jump(Op::ForInNext { d: key, a: state, to: 0 }, end);
            let turn: Vec<&Scope> = s.scope().into_iter().collect();
            match s.initializer() {
                Head::Access(PropertyAccess::Simple(p)) => {
                    let r = f.reference(p, false, false)?;
                    f.store(r, key)?;
                }
                head => f.head(head, key, false)?,
            }
            if let Some((names, kind)) = &lexical {
                f.enter(&turn, |_, d| d.extend(names.iter().map(|&name| Decl { name, kind: *kind, value: None })))?;
                f.head(s.initializer(), key, true)?;
            }
            f.statement(s.body())?;
            if lexical.is_some() {
                f.leave();
            }
            f.asm.bind(next);
            Ok(())
        })
    }

    /// `for (head of iterable) body`. The iterator is closed whenever the loop is left before the iterator said it
    /// was done: by `break`, by `return`, by a jump to an outer label, and (whatever closing then does) by a throw.
    /// So the loop is a `try` whose `finally` is the closing. A `continue` to this loop does not leave it: it goes
    /// through the same exit, which finds that nothing is to be closed.
    pub(super) fn for_of(&mut self, labels: Vec<Sym>, s: &ForOfLoop) -> R {
        use IterableLoopInitializer as Head;
        if s.r#await() {
            return self.for_await_of(labels, s);
        }
        let (lexical, using_kind) = match s.initializer() {
            Head::Let(b) => (Some((bound_names(b), Kind::Let)), None),
            Head::Const(b) => (Some((bound_names(b), Kind::Const)), None),
            Head::Using(b) => (Some((bound_names(b), Kind::Const)), Some(false)),
            Head::AwaitUsing(b) => (Some((bound_names(b), Kind::Const)), Some(true)),
            Head::Identifier(_) | Head::Access(PropertyAccess::Simple(_) | PropertyAccess::Private(_)) | Head::Var(_) | Head::Pattern(_) => (None, None),
            Head::Access(PropertyAccess::Super(_)) => return unsupported("super"),
        };
        let (iterator, method, why, value) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        // The iterable is read where the head's name exists and holds nothing yet.
        let before: Vec<&Scope> = s.iterable_scope().into_iter().collect();
        if let Some((names, _)) = &lexical {
            self.enter(&before, |_, d| d.extend(names.iter().map(|&name| Decl { name, kind: Kind::Let, value: None })))?;
        }
        let iterable = self.temp()?;
        self.expr_to(s.iterable(), iterable)?;
        self.asm.emit(Op::GetIterator { d: iterator, n: method, a: iterable });
        self.free(iterable);
        if lexical.is_some() {
            self.leave();
        }
        let (top, end, next) = (self.asm.label(), self.asm.label(), self.asm.label());
        let (start, stop, handler, run) = (self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label());
        let own = self.targets.len();
        self.targets.push(Target { labels, plain: true, on_break: end, on_continue: Some(next), finally: None });
        self.targets.push(Target {
            labels: Vec::new(), plain: false, on_break: run, on_continue: None,
            finally: Some(Finally { why, value, start: run, exits: Vec::new() }),
        });
        self.asm.bind(top);
        let top_of_temps = self.top;
        let item = self.temp()?;
        // What `next` throws is not the loop's to close after: the step is outside the guarded part.
        self.asm.jump(Op::IteratorStep { d: item, i: iterator, n: method, to: 0 }, end);
        self.asm.bind(start);
        let turn: Vec<&Scope> = s.scope().into_iter().collect();
        match s.initializer() {
            Head::Access(p) => {
                let r = self.reference_of(p, false, false)?;
                self.store(r, item)?;
            }
            head => self.head(head, item, false)?,
        }
        if let Some((names, kind)) = &lexical {
            self.enter(&turn, |_, d| d.extend(names.iter().map(|&name| Decl { name, kind: *kind, value: None })))?;
            if let Some(is_await) = using_kind {
                self.with_using_scope(is_await, |f| {
                    let Some(&stack) = f.using_stacks.last() else { return unsupported("using") };
                    f.asm.emit(Op::AddDisposable { stack, a: item, async_mode: i8::from(is_await) });
                    f.head(s.initializer(), item, true)?;
                    f.statement(s.body())
                })?;
            } else {
                self.head(s.initializer(), item, true)?;
                self.statement(s.body())?;
            }
            self.leave();
        } else {
            self.statement(s.body())?;
        }
        self.top = top_of_temps;
        self.asm.bind(stop);
        self.asm.bind(next);
        self.asm.jump(Op::Loop { to: 0 }, top);
        self.asm.bind(handler);
        self.asm.handler(start, stop, handler, value);
        self.asm.emit(Op::LoadInt { d: why, i: 1 });
        self.asm.bind(run);
        let exits = self.targets.pop().and_then(|t| t.finally).map(|f| f.exits).unwrap_or_default();
        self.targets.pop();
        let n = self.temp()?;
        for (i, exit) in std::iter::once(None).chain(exits.into_iter().map(Some)).enumerate() {
            let other = self.asm.label();
            self.asm.emit(Op::LoadInt { d: n, i: i as i32 + 1 });
            self.compare_branch(RelationalOp::StrictEqual, why, n, other, false)?;
            match exit {
                None => {
                    self.asm.emit(Op::IteratorClose { i: iterator, quiet: 1 });
                    self.asm.emit(Op::Throw { a: value });
                }
                // The loop's own `continue`: it is not left.
                Some(Exit::To(label, target)) if target == own && label == next => self.asm.jump(Op::Loop { to: 0 }, top),
                Some(to @ Exit::To(..)) => {
                    self.asm.emit(Op::IteratorClose { i: iterator, quiet: 0 });
                    self.exit(to);
                }
                Some(Exit::Return) => {
                    self.asm.emit(Op::IteratorClose { i: iterator, quiet: 0 });
                    match self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map(|f| f.value) {
                        Some(outer) => {
                            self.asm.emit(Op::Move { d: outer, a: value });
                            self.exit(Exit::Return);
                        }
                        None => self.return_(Some(value))?,
                    }
                }
            }
            self.asm.bind(other);
        }
        self.asm.bind(end);
        Ok(())
    }

    /// `for await (head of iterable) body` inside an async function.
    fn for_await_of(&mut self, labels: Vec<Sym>, s: &ForOfLoop) -> R {
        use IterableLoopInitializer as Head;
        if self.async_ctx.is_none() {
            return unsupported("for await outside async function");
        }
        let lexical = match s.initializer() {
            Head::Let(b) => Some((bound_names(b), Kind::Let)),
            Head::Const(b) => Some((bound_names(b), Kind::Const)),
            Head::Identifier(_) | Head::Access(PropertyAccess::Simple(_) | PropertyAccess::Private(_)) | Head::Var(_) | Head::Pattern(_) => None,
            Head::Access(PropertyAccess::Super(_)) => return unsupported("super"),
            Head::Using(_) | Head::AwaitUsing(_) => return unsupported("using"),
        };
        let (iterator, method, sync, why, value) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        let before: Vec<&Scope> = s.iterable_scope().into_iter().collect();
        if let Some((names, _)) = &lexical {
            self.enter(&before, |_, d| d.extend(names.iter().map(|&name| Decl { name, kind: Kind::Let, value: None })))?;
        }
        let iterable = self.temp()?;
        self.expr_to(s.iterable(), iterable)?;
        self.asm.emit(Op::GetAsyncIterator { d: iterator, n: method, a: iterable, sync });
        self.free(iterable);
        if lexical.is_some() {
            self.leave();
        }
        let k_done = self.asm.string(&['d' as u16, 'o' as u16, 'n' as u16, 'e' as u16])?;
        let k_value = self.asm.string(&['v' as u16, 'a' as u16, 'l' as u16, 'u' as u16, 'e' as u16])?;
        let (top, end, next) = (self.asm.label(), self.asm.label(), self.asm.label());
        let (start, stop, handler, run) = (self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label());
        let own = self.targets.len();
        self.targets.push(Target { labels, plain: true, on_break: end, on_continue: Some(next), finally: None });
        self.targets.push(Target {
            labels: Vec::new(), plain: false, on_break: run, on_continue: None,
            finally: Some(Finally { why, value, start: run, exits: Vec::new() }),
        });
        self.asm.bind(top);
        let top_of_temps = self.top;
        let item = self.temp()?;
        let raw = self.temp()?;
        // Step outside the guarded body: a throw from `next()` or awaiting its promise does not close the iterator.
        let (w, this) = (self.temp()?, self.temp()?);
        self.asm.emit(Op::Move { d: w, a: method });
        self.asm.emit(Op::Move { d: this, a: iterator });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d: raw, w, argc: 0, fb });
        self.free(w);
        let got_res = self.asm.label();
        self.asm.jump(Op::JumpTrue { a: sync, to: 0 }, got_res);
        self.emit_await(raw, raw)?;
        self.asm.bind(got_res);
        self.asm.emit(Op::CheckIterResult { a: raw });
        let done_flag = self.temp()?;
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: done_flag, o: raw, name: k_done, fb });
        self.asm.jump(Op::JumpTrue { a: done_flag, to: 0 }, end);
        self.free(done_flag);
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: item, o: raw, name: k_value, fb });
        self.free(raw);
        self.asm.bind(start);
        let got_item = self.asm.label();
        self.asm.jump(Op::JumpFalse { a: sync, to: 0 }, got_item);
        self.emit_await(item, item)?;
        self.asm.bind(got_item);
        let turn: Vec<&Scope> = s.scope().into_iter().collect();
        match s.initializer() {
            Head::Access(p) => {
                let r = self.reference_of(p, false, false)?;
                self.store(r, item)?;
            }
            head => self.head(head, item, false)?,
        }
        if let Some((names, kind)) = &lexical {
            self.enter(&turn, |_, d| d.extend(names.iter().map(|&name| Decl { name, kind: *kind, value: None })))?;
            self.head(s.initializer(), item, true)?;
        }
        self.statement(s.body())?;
        if lexical.is_some() {
            self.leave();
        }
        self.top = top_of_temps;
        self.asm.bind(stop);
        self.asm.bind(next);
        self.asm.jump(Op::Loop { to: 0 }, top);
        self.asm.bind(handler);
        self.asm.handler(start, stop, handler, value);
        self.asm.emit(Op::LoadInt { d: why, i: 1 });
        self.asm.bind(run);
        let exits = self.targets.pop().and_then(|t| t.finally).map(|f| f.exits).unwrap_or_default();
        self.targets.pop();
        let n = self.temp()?;
        for (i, exit) in std::iter::once(None).chain(exits.into_iter().map(Some)).enumerate() {
            let other = self.asm.label();
            self.asm.emit(Op::LoadInt { d: n, i: i as i32 + 1 });
            self.compare_branch(RelationalOp::StrictEqual, why, n, other, false)?;
            match exit {
                None => {
                    self.emit_async_iterator_close(iterator, sync, true)?;
                    self.asm.emit(Op::Throw { a: value });
                }
                Some(Exit::To(label, target)) if target == own && label == next => self.asm.jump(Op::Loop { to: 0 }, top),
                Some(to @ Exit::To(..)) => {
                    self.emit_async_iterator_close(iterator, sync, false)?;
                    self.exit(to);
                }
                Some(Exit::Return) => {
                    self.emit_async_iterator_close(iterator, sync, false)?;
                    match self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map(|f| f.value) {
                        Some(outer) => {
                            self.asm.emit(Op::Move { d: outer, a: value });
                            self.exit(Exit::Return);
                        }
                        None => self.return_(Some(value))?,
                    }
                }
            }
            self.asm.bind(other);
        }
        self.asm.bind(end);
        Ok(())
    }

    /// Emits `AsyncIteratorClose(iterator)` (or sync `IteratorClose` when `sync` is true).
    pub(super) fn emit_async_iterator_close(&mut self, iterator: u8, sync: u8, quiet: bool) -> R {
        let top = self.top;
        let async_close = self.asm.label();
        let done_close = self.asm.label();
        self.asm.jump(Op::JumpFalse { a: sync, to: 0 }, async_close);
        self.asm.emit(Op::IteratorClose { i: iterator, quiet: i8::from(quiet) });
        self.asm.jump(Op::Jump { to: 0 }, done_close);
        self.asm.bind(async_close);
        let k_return = self.asm.string(&['r' as u16, 'e' as u16, 't' as u16, 'u' as u16, 'r' as u16, 'n' as u16])?;
        let ret = self.temp()?;
        let (c_start, c_stop, c_catch) = (self.asm.label(), self.asm.label(), self.asm.label());
        if quiet {
            self.asm.bind(c_start);
        }
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::GetProp { d: ret, o: iterator, name: k_return, fb });
        self.asm.jump(Op::JumpNullish { a: ret, to: 0 }, done_close);
        let raw = self.temp()?;
        let (w, this) = (self.temp()?, self.temp()?);
        self.asm.emit(Op::Move { d: w, a: ret });
        self.asm.emit(Op::Move { d: this, a: iterator });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d: raw, w, argc: 0, fb });
        self.free(w);
        self.emit_await(raw, raw)?;
        if !quiet {
            self.asm.emit(Op::CheckIterResult { a: raw });
        }
        if quiet {
            self.asm.bind(c_stop);
            self.asm.jump(Op::Jump { to: 0 }, done_close);
            self.asm.bind(c_catch);
            self.asm.handler(c_start, c_stop, c_catch, ret);
        }
        self.asm.bind(done_close);
        self.top = top;
        Ok(())
    }

    /// Whether one of a call's arguments is `...spread`: then they are passed as an array ([`Self::argument_list`]).
    pub(super) fn spreads(args: &[Expression]) -> bool {
        args.iter().any(|e| matches!(e, Expression::Spread(_)))
    }

    /// Evaluates a call's arguments into a new array, and returns its register.
    pub(super) fn argument_list(&mut self, args: &[Expression]) -> R<u8> {
        let list = self.temp()?;
        self.asm.emit(Op::NewArray { d: list });
        for e in args {
            self.element(e, list)?;
        }
        Ok(list)
    }

    /// Appends `e` to the array in `o`: its value, or every value of what it spreads.
    pub(super) fn element(&mut self, e: &Expression, o: u8) -> R {
        let top = self.top;
        match e {
            Expression::Spread(s) => {
                let a = self.expr(s.target())?;
                self.asm.emit(Op::Spread { o, a });
            }
            e => {
                let a = self.expr(e)?;
                self.asm.emit(Op::Push { o, a });
            }
        }
        self.top = top;
        Ok(())
    }

    /// Gives the value in `item` to the head of a `for-in` or `for-of`. `declared`: the `let` or `const` names of
    /// this turn exist, and this is their declaration; before that, it is every other kind of head.
    pub(super) fn head(&mut self, head: &IterableLoopInitializer, item: u8, declared: bool) -> R {
        use IterableLoopInitializer as Head;
        match (head, declared) {
            (Head::Identifier(id), false) => self.write(id.sym(), item),
            (Head::Var(v), false) => match v.binding() {
                Binding::Identifier(id) => self.write(id.sym(), item),
                Binding::Pattern(p) => self.pattern(p, item, Bind::Assign),
            },
            (Head::Pattern(p), false) => self.pattern(p, item, Bind::Assign),
            (Head::Let(b) | Head::Const(b) | Head::Using(b) | Head::AwaitUsing(b), true) => match b {
                Binding::Identifier(id) => self.initialise(id.sym(), item),
                Binding::Pattern(p) => self.pattern(p, item, Bind::Init),
            },
            _ => Ok(()),
        }
    }

    pub(super) fn bind(&mut self, name: Sym, a: u8, how: Bind) -> R {
        match how {
            Bind::Assign => self.write(name, a),
            Bind::Init => self.initialise(name, a),
        }
    }

    /// `v = init` when `v` is `undefined`.
    pub(super) fn default(&mut self, init: Option<&Expression>, v: u8) -> R {
        let Some(init) = init else { return Ok(()) };
        let given = self.asm.label();
        self.asm.jump(Op::JumpNotUndefined { a: v, to: 0 }, given);
        self.expr_to(init, v)?;
        self.asm.bind(given);
        Ok(())
    }

    /// Takes the value in `value` apart. `value` is a register nothing in the pattern is a name for.
    pub(super) fn pattern(&mut self, p: &Pattern, value: u8, how: Bind) -> R {
        let top = self.top;
        match p {
            Pattern::Object(o) => self.object_pattern(o, value, how)?,
            Pattern::Array(a) => self.array_pattern(a, value, how)?,
        }
        self.top = top;
        Ok(())
    }

    /// The property of `value` an element of an object pattern reads. Its key is noted for a rest property.
    pub(super) fn pattern_key(&mut self, name: &PropertyName, value: u8, keys: Option<u8>) -> R<Ref> {
        match name {
            PropertyName::Literal(id) => {
                let k = self.name(id.sym())?;
                if let Some(keys) = keys {
                    let t = self.temp()?;
                    self.asm.emit(Op::LoadConst { d: t, k });
                    self.asm.emit(Op::Push { o: keys, a: t });
                    self.free(t);
                }
                Ok(Ref::Named(value, k))
            }
            PropertyName::Computed(e) => {
                let k = self.temp()?;
                self.expr_to(e, k)?;
                self.asm.emit(Op::ToKey { d: k, a: k });
                if let Some(keys) = keys {
                    self.asm.emit(Op::Push { o: keys, a: k });
                }
                Ok(Ref::Keyed(value, k))
            }
        }
    }

    /// An element's order is: its key, the property it assigns to, the value, the default.
    pub(super) fn object_pattern(&mut self, o: &ObjectPattern, value: u8, how: Bind) -> R {
        use ObjectPatternElement as E;
        // Only an empty pattern, or one whose first key is computed, asks at once whether there is an object to take
        // apart. Any other finds out at its first read, after that element's target is worked out.
        let first_computed = match o.bindings().first() {
            None => true,
            // A number as key may have been written `0` or `[0]`, which the parser gives as one, and only the second
            // asks first. With a property as its target the two can be told apart: the target is worked out between.
            Some(E::AssignmentPropertyAccess { name, .. }) if is_number(name) => {
                return unsupported("a number as the first key of a pattern, with a property as its target");
            }
            Some(E::SingleName { name, .. } | E::AssignmentPropertyAccess { name, .. } | E::Pattern { name, .. }) => matches!(name, PropertyName::Computed(_)) && !is_number(name),
            Some(E::RestProperty { .. } | E::AssignmentRestPropertyAccess { .. }) => false,
        };
        if first_computed {
            self.asm.emit(Op::CheckObject { a: value });
        }
        // The rest may be a name or, in an assignment, a property.
        let has_rest = o.bindings().iter().any(|e| matches!(e, E::RestProperty { .. } | E::AssignmentRestPropertyAccess { .. }));
        let keys = if has_rest {
            let r = self.temp()?;
            self.asm.emit(Op::NewArray { d: r });
            r
        } else {
            0
        };
        let noted = has_rest.then_some(keys);
        for element in o.bindings() {
            let top = self.top;
            match element {
                E::SingleName { name, ident, default_init } => {
                    let from = self.pattern_key(name, value, noted)?;
                    let v = self.temp()?;
                    self.load(from, v)?;
                    self.default(default_init.as_ref(), v)?;
                    self.bind(ident.sym(), v, how)?;
                }
                E::AssignmentPropertyAccess { name, access, default_init } => {
                    let from = self.pattern_key(name, value, noted)?;
                    let to = self.reference_of(access, true, false)?;
                    let v = self.temp()?;
                    self.load(from, v)?;
                    self.default(default_init.as_ref(), v)?;
                    self.store(to, v)?;
                }
                E::Pattern { name, pattern, default_init } => {
                    let from = self.pattern_key(name, value, noted)?;
                    let v = self.temp()?;
                    self.load(from, v)?;
                    self.default(default_init.as_ref(), v)?;
                    self.pattern(pattern, v, how)?;
                }
                E::RestProperty { ident } => {
                    let v = self.temp()?;
                    self.asm.emit(Op::CheckObject { a: value });
                    self.asm.emit(Op::CopyRest { d: v, a: value, keys });
                    self.bind(ident.sym(), v, how)?;
                }
                E::AssignmentRestPropertyAccess { access } => {
                    let to = self.reference_of(access, true, false)?;
                    let v = self.temp()?;
                    self.asm.emit(Op::CheckObject { a: value });
                    self.asm.emit(Op::CopyRest { d: v, a: value, keys });
                    self.store(to, v)?;
                }
            }
            self.top = top;
        }
        Ok(())
    }

    /// The iterator is closed when the pattern is done with it before it has finished: at the end, when a
    /// default, a nested pattern or an assignment throws, or when a generator returns out of a `yield` inside it.
    /// What the iterator itself throws finishes it.
    pub(super) fn array_pattern(&mut self, a: &ArrayPattern, value: u8, how: Bind) -> R {
        use ArrayPatternElement as E;
        let (iterator, next, done, thrown) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        self.asm.emit(Op::GetIterator { d: iterator, n: next, a: value });
        self.asm.emit(Op::LoadImm { d: done, v: Imm::False });
        let (start, stop, handler, run, rethrow, end) = (self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label());
        let why = if self.generator.is_some() {
            let why = self.temp()?;
            self.targets.push(Target {
                labels: Vec::new(), plain: false, on_break: run, on_continue: None,
                finally: Some(Finally { why, value: thrown, start: run, exits: Vec::new() }),
            });
            Some(why)
        } else {
            None
        };
        self.asm.bind(start);
        for element in a.bindings() {
            let top = self.top;
            // The property an element assigns to is worked out before the iterator is asked.
            let to = match element {
                E::PropertyAccess { access, .. } | E::PropertyAccessRest { access } => Some(self.reference_of(access, true, false)?),
                _ => None,
            };
            let v = self.temp()?;
            self.asm.emit(match element {
                E::SingleNameRest { .. } | E::PropertyAccessRest { .. } | E::PatternRest { .. } => Op::IteratorRest { d: v, i: iterator, n: next, done },
                _ => Op::IteratorNext { d: v, i: iterator, n: next, done },
            });
            match element {
                E::Elision => {}
                E::SingleName { ident, default_init } => {
                    self.default(default_init.as_ref(), v)?;
                    self.bind(ident.sym(), v, how)?;
                }
                E::PropertyAccess { default_init, .. } => {
                    self.default(default_init.as_ref(), v)?;
                    if let Some(to) = to {
                        self.store(to, v)?;
                    }
                }
                E::Pattern { pattern, default_init } => {
                    self.default(default_init.as_ref(), v)?;
                    self.pattern(pattern, v, how)?;
                }
                E::SingleNameRest { ident } => self.bind(ident.sym(), v, how)?,
                E::PropertyAccessRest { .. } => {
                    if let Some(to) = to {
                        self.store(to, v)?;
                    }
                }
                E::PatternRest { pattern } => self.pattern(pattern, v, how)?,
            }
            self.top = top;
        }
        self.asm.bind(stop);
        self.asm.jump(Op::JumpTrue { a: done, to: 0 }, end);
        self.asm.emit(Op::IteratorClose { i: iterator, quiet: 0 });
        if let Some(why) = why {
            let exits = self.targets.pop().and_then(|t| t.finally).map(|f| f.exits).unwrap_or_default();
            if !a.bindings().is_empty() || !exits.is_empty() {
                self.asm.jump(Op::Jump { to: 0 }, end);
                self.asm.bind(handler);
                self.asm.handler(start, stop, handler, thrown);
                self.asm.emit(Op::LoadInt { d: why, i: 1 });
                self.asm.bind(run);
                let n = self.temp()?;
                for (i, exit) in std::iter::once(None).chain(exits.into_iter().map(Some)).enumerate() {
                    let other = self.asm.label();
                    let next_step = self.asm.label();
                    self.asm.emit(Op::LoadInt { d: n, i: i as i32 + 1 });
                    self.compare_branch(RelationalOp::StrictEqual, why, n, other, false)?;
                    match exit {
                        None => {
                            self.asm.jump(Op::JumpTrue { a: done, to: 0 }, next_step);
                            self.asm.emit(Op::IteratorClose { i: iterator, quiet: 1 });
                            self.asm.bind(next_step);
                            self.asm.emit(Op::Throw { a: thrown });
                        }
                        Some(Exit::Return) => {
                            self.asm.jump(Op::JumpTrue { a: done, to: 0 }, next_step);
                            self.asm.emit(Op::IteratorClose { i: iterator, quiet: 0 });
                            self.asm.bind(next_step);
                            match self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map(|f| f.value) {
                                Some(outer) => {
                                    self.asm.emit(Op::Move { d: outer, a: thrown });
                                    self.exit(Exit::Return);
                                }
                                None => self.return_(Some(thrown))?,
                            }
                        }
                        Some(to @ Exit::To(..)) => {
                            self.asm.jump(Op::JumpTrue { a: done, to: 0 }, next_step);
                            self.asm.emit(Op::IteratorClose { i: iterator, quiet: 0 });
                            self.asm.bind(next_step);
                            self.exit(to);
                        }
                    }
                    self.asm.bind(other);
                }
            }
        } else if !a.bindings().is_empty() {
            self.asm.jump(Op::Jump { to: 0 }, end);
            self.asm.bind(handler);
            self.asm.handler(start, stop, handler, thrown);
            self.asm.jump(Op::JumpTrue { a: done, to: 0 }, rethrow);
            self.asm.emit(Op::IteratorClose { i: iterator, quiet: 1 });
            self.asm.bind(rethrow);
            self.asm.emit(Op::Throw { a: thrown });
        }
        self.asm.bind(end);
        Ok(())
    }
}

/// How the names of a pattern take their values: as an assignment does, or as their declaration.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Bind {
    Assign,
    Init,
}

/// Stops at a parameter's pattern with an expression in it that reads a name, where the parameters have no
/// default of their own (`split`) to say that they hold expressions.
pub(super) fn closed_patterns(params: &FormalParameterList, split: bool) -> R {
    if !split && params.as_ref().iter().any(|p| matches!(p.variable().binding(), Binding::Pattern(pattern) if !pattern_is_closed(pattern))) {
        return unsupported("an expression that reads a name, inside a parameter's pattern");
    }
    Ok(())
}

/// Whether every default and computed key in `pattern` is [`closed`].
fn pattern_is_closed(pattern: &Pattern) -> bool {
    let key = |name: &PropertyName| !matches!(name, PropertyName::Computed(e) if !closed(e));
    let default = |init: &Option<Expression>| init.as_ref().is_none_or(closed);
    match pattern {
        Pattern::Object(o) => o.bindings().iter().all(|e| match e {
            ObjectPatternElement::SingleName { name, default_init, .. } => key(name) && default(default_init),
            ObjectPatternElement::Pattern { name, pattern, default_init } => key(name) && default(default_init) && pattern_is_closed(pattern),
            ObjectPatternElement::RestProperty { .. } => true,
            // In an assignment only, never a parameter.
            ObjectPatternElement::AssignmentPropertyAccess { .. } | ObjectPatternElement::AssignmentRestPropertyAccess { .. } => false,
        }),
        Pattern::Array(a) => a.bindings().iter().all(|e| match e {
            ArrayPatternElement::Elision | ArrayPatternElement::SingleNameRest { .. } => true,
            ArrayPatternElement::SingleName { default_init, .. } => default(default_init),
            ArrayPatternElement::Pattern { pattern, default_init } => default(default_init) && pattern_is_closed(pattern),
            ArrayPatternElement::PatternRest { pattern } => pattern_is_closed(pattern),
            ArrayPatternElement::PropertyAccess { .. } | ArrayPatternElement::PropertyAccessRest { .. } => false,
        }),
    }
}

/// Whether `e` reads no name and makes no function: literals, and arrays, objects and signs made of them.
fn closed(e: &Expression) -> bool {
    match e {
        Expression::Literal(_) => true,
        Expression::Parenthesized(p) => closed(p.expression()),
        Expression::Unary(u) => matches!(u.op(), UnaryOp::Minus | UnaryOp::Plus | UnaryOp::Not | UnaryOp::Void) && closed(u.target()),
        Expression::ArrayLiteral(a) => a.as_ref().iter().all(|e| e.as_ref().is_none_or(closed)),
        Expression::ObjectLiteral(o) => o.properties().iter().all(|p| match p {
            PropertyDefinition::Property(name, value) => !matches!(name, PropertyName::Computed(k) if !closed(k)) && closed(value),
            _ => false,
        }),
        _ => false,
    }
}
