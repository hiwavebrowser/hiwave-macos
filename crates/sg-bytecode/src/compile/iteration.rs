//! The `for` loops and spread.
use super::*;

impl<'a> Body<'a, '_> {
    pub(super) fn for_loop(&mut self, labels: Vec<Sym>, s: &ForLoop) -> R {
        let mut fresh = None;
        let mut scoped = false;
        match s.init() {
            None => {}
            Some(ForLoopInitializer::Expression(e)) => self.effect(e)?,
            Some(ForLoopInitializer::Var(v)) => self.variables(v.0.as_ref(), false)?,
            Some(ForLoopInitializer::Lexical(l)) => {
                let d = l.declaration();
                let kind = if d.is_const() { Kind::Const } else { Kind::Let };
                self.enter(&[l.scope()], |_, s| s.extend(bound_names(d).into_iter().map(|name| Decl { name, kind, value: None })))?;
                scoped = true;
                self.lexical(d)?;
                // Each turn has its own bindings, which matters only when something captured them.
                fresh = self.chain.last().and_then(|s| s.env).filter(|_| kind == Kind::Let);
            }
        }
        if let Some(env) = fresh {
            self.asm.emit(Op::CopyEnv { d: env, a: env });
        }
        self.looped(labels, |f, top, end, next| {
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
        })?;
        if scoped {
            self.leave();
        }
        Ok(())
    }

    pub(super) fn for_in(&mut self, labels: Vec<Sym>, s: &ForInLoop) -> R {
        use IterableLoopInitializer as Head;
        // A `let` or `const` in the head is a new variable every turn.
        let lexical = match s.initializer() {
            Head::Let(Binding::Identifier(id)) => Some((id.sym(), Kind::Let)),
            Head::Const(Binding::Identifier(id)) => Some((id.sym(), Kind::Const)),
            Head::Identifier(_) | Head::Access(PropertyAccess::Simple(_)) => None,
            Head::Var(v) => {
                let Binding::Identifier(id) = v.binding() else { return unsupported("destructuring") };
                // `for (var k = v in o)`, which sloppy code may still write.
                if let Some(init) = v.init() {
                    let t = self.temp()?;
                    self.expr_to(init, t)?;
                    self.initialise(id.sym(), t)?;
                    self.free(t);
                }
                None
            }
            Head::Access(_) => return unsupported("class"),
            Head::Let(_) | Head::Const(_) | Head::Pattern(_) => return unsupported("destructuring"),
            Head::Using(_) | Head::AwaitUsing(_) => return unsupported("using"),
        };
        // The object is read where the head's name exists and holds nothing yet.
        let state = self.temp()?;
        let before: Vec<&Scope> = s.target_scope().into_iter().collect();
        if let Some((name, _)) = lexical {
            self.enter(&before, |_, d| d.push(Decl { name, kind: Kind::Let, value: None }))?;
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
                Head::Identifier(id) => f.write(id.sym(), key)?,
                Head::Var(v) => f.write(bound_names(v)[0], key)?,
                Head::Access(PropertyAccess::Simple(p)) => {
                    let r = f.reference(p, false, false)?;
                    f.store(r, key)?;
                }
                _ => {}
            }
            if let Some((name, kind)) = lexical {
                f.enter(&turn, |_, d| d.push(Decl { name, kind, value: None }))?;
                f.initialise(name, key)?;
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
            return unsupported("async function");
        }
        let lexical = match s.initializer() {
            Head::Let(Binding::Identifier(id)) => Some((id.sym(), Kind::Let)),
            Head::Const(Binding::Identifier(id)) => Some((id.sym(), Kind::Const)),
            Head::Identifier(_) | Head::Access(PropertyAccess::Simple(_) | PropertyAccess::Private(_)) => None,
            Head::Var(v) => {
                let Binding::Identifier(_) = v.binding() else { return unsupported("destructuring") };
                None
            }
            Head::Access(PropertyAccess::Super(_)) => return unsupported("super"),
            Head::Let(_) | Head::Const(_) | Head::Pattern(_) => return unsupported("destructuring"),
            Head::Using(_) | Head::AwaitUsing(_) => return unsupported("using"),
        };
        let (iterator, method, why, value) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        // The iterable is read where the head's name exists and holds nothing yet.
        let before: Vec<&Scope> = s.iterable_scope().into_iter().collect();
        if let Some((name, _)) = lexical {
            self.enter(&before, |_, d| d.push(Decl { name, kind: Kind::Let, value: None }))?;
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
            Head::Identifier(id) => self.write(id.sym(), item)?,
            Head::Var(v) => self.write(bound_names(v)[0], item)?,
            Head::Access(p) => {
                let r = self.reference_of(p, false, false)?;
                self.store(r, item)?;
            }
            _ => {}
        }
        if let Some((name, kind)) = lexical {
            self.enter(&turn, |_, d| d.push(Decl { name, kind, value: None }))?;
            self.initialise(name, item)?;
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
}
