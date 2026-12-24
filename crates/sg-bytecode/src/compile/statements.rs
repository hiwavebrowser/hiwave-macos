//! Statements.

use super::*;

impl<'a> Body<'a, '_> {
    pub(super) fn statements(&mut self, list: &StatementList) -> R {
        list.statements().iter().try_for_each(|item| match item {
            StatementListItem::Statement(s) => self.statement(s),
            StatementListItem::Declaration(d) => match &**d {
                // Created on entry to the function or block.
                Declaration::FunctionDeclaration(_) => Ok(()),
                Declaration::Lexical(d) => self.lexical(d),
                Declaration::ClassDeclaration(c) => {
                    let t = self.temp()?;
                    self.class(&ClassParts::from(&**c), None, t)?;
                    self.initialise(c.name().sym(), t)?;
                    self.free(t);
                    Ok(())
                }
                Declaration::GeneratorDeclaration(_) => unsupported("generator"),
                _ => unsupported("async function"),
            },
        })
    }

    pub(super) fn lexical(&mut self, d: &LexicalDeclaration) -> R {
        if matches!(d, LexicalDeclaration::Using(_) | LexicalDeclaration::AwaitUsing(_)) {
            return unsupported("using");
        }
        self.variables(d.variable_list().as_ref(), true)
    }

    pub(super) fn variables(&mut self, list: &[Variable], lexical: bool) -> R {
        for v in list {
            let name = match v.binding() {
                Binding::Identifier(id) => id.sym(),
                Binding::Pattern(p) => {
                    let Some(e) = v.init() else { return unsupported("destructuring") };
                    let t = self.temp()?;
                    self.expr_to(e, t)?;
                    self.pattern(p, t, if lexical { Bind::Init } else { Bind::Assign })?;
                    self.free(t);
                    continue;
                }
            };
            match v.init() {
                None if !lexical => {}
                None => {
                    let t = self.temp()?;
                    self.undefined(t);
                    self.initialise(name, t)?;
                    self.free(t);
                }
                Some(e) => {
                    // Straight into the register, unless the value reads the variable it is for.
                    let direct = match self.find(name) {
                        Some((i, Bound { place: Place::Near(r), .. })) if writes_last(e) && !(lexical && self.try_.holes.contains(&(self.chain[i].id, name))) => Some(r),
                        _ => None,
                    };
                    if let Some(r) = direct {
                        self.expr_to(e, r)?;
                        self.ready(name);
                    } else {
                        let t = self.temp()?;
                        self.expr_to(e, t)?;
                        if lexical { self.initialise(name, t)? } else { self.write(name, t)? }
                        self.free(t);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn block(&mut self, b: &Block) -> R {
        self.scoped(b.statement_list(), b.scope())
    }

    pub(super) fn scoped(&mut self, list: &StatementList, scope: Option<&Scope>) -> R {
        let top = self.top;
        let functions: Vec<&FunctionDeclaration> = list
            .statements()
            .iter()
            .filter_map(|i| match i {
                StatementListItem::Declaration(d) => match &**d {
                    Declaration::FunctionDeclaration(f) => Some(f),
                    _ => None,
                },
                StatementListItem::Statement(_) => None,
            })
            .collect();
        if !functions.is_empty() && !self.flags.strict {
            return unsupported("a function in a block of sloppy code");
        }
        let analysed: Vec<&Scope> = scope.into_iter().collect();
        self.enter(&analysed, |f, s| {
            s.extend(functions.iter().map(|d| Decl { name: d.name().sym(), kind: Kind::Var, value: None }));
            f.lexical_decls(list, s);
        })?;
        for d in functions {
            let t = self.temp()?;
            self.closure_of(d, t)?;
            self.initialise(d.name().sym(), t)?;
            self.free(t);
        }
        self.statements(list)?;
        self.leave();
        self.top = top;
        Ok(())
    }

    pub(super) fn statement(&mut self, s: &Statement) -> R {
        let labels = std::mem::take(&mut self.labels);
        let top = self.top;
        let done = match s {
            Statement::Empty => Ok(()),
            Statement::Debugger => {
                self.asm.emit(Op::Debugger {});
                Ok(())
            }
            Statement::Expression(e) => self.effect(e),
            Statement::Var(v) => self.variables(v.0.as_ref(), false),
            Statement::Block(b) => self.labelled(labels, |f| f.block(b)),
            Statement::If(s) => self.labelled(labels, |f| {
                let (no, end) = (f.asm.label(), f.asm.label());
                f.branch(s.cond(), no, false)?;
                f.statement(s.body())?;
                if let Some(other) = s.else_node() {
                    f.asm.jump(Op::Jump { to: 0 }, end);
                    f.asm.bind(no);
                    f.statement(other)?;
                } else {
                    f.asm.bind(no);
                }
                f.asm.bind(end);
                Ok(())
            }),
            Statement::WhileLoop(s) => self.looped(labels, |f, top, end, next| {
                f.asm.bind(top);
                f.branch(s.condition(), end, false)?;
                f.statement(s.body())?;
                f.asm.bind(next);
                Ok(())
            }),
            Statement::DoWhileLoop(s) => self.looped(labels, |f, top, end, next| {
                f.asm.bind(top);
                f.statement(s.body())?;
                f.asm.bind(next);
                f.branch(s.cond(), end, false)
            }),
            Statement::ForLoop(s) => self.for_loop(labels, s),
            Statement::Switch(s) => self.switch(labels, s),
            Statement::Break(b) => {
                let found = self.targets.iter().rposition(|t| b.label().map_or(t.plain, |l| t.labels.contains(&l)));
                let Some(i) = found else { return unsupported("break target") };
                self.exit(Exit::To(self.targets[i].on_break, i));
                Ok(())
            }
            Statement::Continue(c) => {
                let found = self.targets.iter().enumerate().rev().filter(|(_, t)| c.label().is_none_or(|l| t.labels.contains(&l)));
                let Some((i, to)) = found.filter_map(|(i, t)| Some((i, t.on_continue?))).next() else { return unsupported("continue target") };
                self.exit(Exit::To(to, i));
                Ok(())
            }
            Statement::Return(r) if self.targets.iter().any(|t| t.finally.is_some()) => {
                let value = self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map_or(0, |f| f.value);
                let t = self.temp()?;
                match r.target() {
                    None => self.undefined(t),
                    Some(e) => self.expr_to(e, t)?,
                }
                self.asm.emit(Op::Move { d: value, a: t });
                self.exit(Exit::Return);
                Ok(())
            }
            Statement::Return(r) => {
                match r.target() {
                    None => self.return_(None)?,
                    Some(e) => {
                        let a = self.expr(e)?;
                        self.return_(Some(a))?;
                    }
                }
                Ok(())
            }
            Statement::Labelled(l) => {
                self.labels = labels;
                self.labels.push(l.label());
                match l.item() {
                    LabelledItem::Statement(s) => self.statement(s),
                    LabelledItem::FunctionDeclaration(_) => unsupported("a labelled function"),
                }
            }
            Statement::Throw(t) => {
                let a = self.expr(t.target())?;
                self.asm.emit(Op::Throw { a });
                Ok(())
            }
            Statement::Try(t) => self.labelled(labels, |f| f.try_statement(t)),
            Statement::ForInLoop(s) => self.for_in(labels, s),
            Statement::ForOfLoop(s) => self.for_of(labels, s),
            Statement::With(_) => unsupported("with"),
        };
        self.top = top;
        done
    }

    /// A statement that only `break label` can leave early.
    pub(super) fn labelled(&mut self, labels: Vec<Sym>, body: impl FnOnce(&mut Self) -> R) -> R {
        if labels.is_empty() {
            return body(self);
        }
        let end = self.asm.label();
        self.targets.push(Target { labels, plain: false, on_break: end, on_continue: None, finally: None });
        body(self)?;
        self.targets.pop();
        self.asm.bind(end);
        Ok(())
    }

    /// `body` is given the labels for the top (which it binds), the way out, and `continue` (which it binds).
    pub(super) fn looped(&mut self, labels: Vec<Sym>, body: impl FnOnce(&mut Self, Label, Label, Label) -> R) -> R {
        let (top, end, next) = (self.asm.label(), self.asm.label(), self.asm.label());
        self.targets.push(Target { labels, plain: true, on_break: end, on_continue: Some(next), finally: None });
        body(self, top, end, next)?;
        self.targets.pop();
        self.asm.jump(Op::Loop { to: 0 }, top);
        self.asm.bind(end);
        Ok(())
    }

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
    /// So the loop is a `try` whose `finally` is the closing, and which `continue` to this loop passes straight
    /// through.
    pub(super) fn for_of(&mut self, labels: Vec<Sym>, s: &ForOfLoop) -> R {
        use IterableLoopInitializer as Head;
        if s.r#await() {
            return unsupported("async function");
        }
        let lexical = match s.initializer() {
            Head::Let(b) => Some((bound_names(b), Kind::Let)),
            Head::Const(b) => Some((bound_names(b), Kind::Const)),
            Head::Identifier(_) | Head::Access(PropertyAccess::Simple(_) | PropertyAccess::Private(_)) | Head::Var(_) | Head::Pattern(_) => None,
            Head::Access(PropertyAccess::Super(_)) => return unsupported("super"),
            Head::Using(_) | Head::AwaitUsing(_) => return unsupported("using"),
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

    pub(super) fn switch(&mut self, labels: Vec<Sym>, s: &Switch) -> R {
        let v = self.temp()?;
        self.expr_to(s.val(), v)?;
        let analysed: Vec<&Scope> = s.scope().into_iter().collect();
        self.enter(&analysed, |f, d| s.cases().iter().for_each(|c| f.lexical_decls(c.body(), d)))?;
        if s.cases().iter().flat_map(|c| c.body().statements()).any(|i| matches!(i, StatementListItem::Declaration(d) if !matches!(**d, Declaration::Lexical(_) | Declaration::ClassDeclaration(_)))) {
            return unsupported("a function in a switch");
        }
        // A case can be reached without passing the declarations in the cases above it.
        let outer = std::mem::replace(&mut self.jumped_over, true);
        let end = self.asm.label();
        let starts: Vec<Label> = s.cases().iter().map(|_| self.asm.label()).collect();
        for (case, &start) in s.cases().iter().zip(&starts) {
            if let Some(e) = case.condition() {
                let top = self.top;
                let b = self.expr(e)?;
                self.compare_branch(RelationalOp::StrictEqual, v, b, start, true)?;
                self.top = top;
            }
        }
        let default = s.cases().iter().position(|c| c.is_default()).map_or(end, |i| starts[i]);
        self.asm.jump(Op::Jump { to: 0 }, default);
        self.targets.push(Target { labels, plain: true, on_break: end, on_continue: None, finally: None });
        for (case, &start) in s.cases().iter().zip(&starts) {
            self.asm.bind(start);
            self.statements(case.body())?;
        }
        self.targets.pop();
        self.asm.bind(end);
        self.jumped_over = outer;
        self.leave();
        Ok(())
    }

    /// Leaves by way of every `finally` between here and where `exit` goes. A return value is in the innermost one's register.
    pub(super) fn exit(&mut self, exit: Exit) {
        let outermost = if let Exit::To(_, i) = exit { i } else { 0 };
        if let Some(f) = self.targets[outermost..].iter_mut().rev().find_map(|t| t.finally.as_mut()) {
            let n = f.exits.iter().position(|e| *e == exit).unwrap_or_else(|| {
                f.exits.push(exit);
                f.exits.len() - 1
            });
            self.asm.emit(Op::LoadInt { d: f.why, i: n as i32 + 2 });
            self.asm.jump(Op::Jump { to: 0 }, f.start);
        } else if let Exit::To(label, _) = exit {
            self.asm.jump(Op::Jump { to: 0 }, label);
        }
    }

    pub(super) fn try_statement(&mut self, t: &Try) -> R {
        let Some(finally) = t.finally() else { return self.try_catch(t) };
        let (why, value) = (self.temp()?, self.temp()?);
        let (start, stop, handler, run) = (self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label());
        self.targets.push(Target {
            labels: Vec::new(), plain: false, on_break: run, on_continue: None,
            finally: Some(Finally { why, value, start: run, exits: Vec::new() }),
        });
        self.asm.bind(start);
        if t.catch().is_some() { self.try_catch(t)? } else { self.block(t.block())? }
        self.asm.bind(stop);
        let exits = self.targets.pop().and_then(|t| t.finally).map(|f| f.exits).unwrap_or_default();
        self.asm.emit(Op::LoadInt { d: why, i: 0 });
        self.asm.jump(Op::Jump { to: 0 }, run);
        self.asm.bind(handler);
        self.asm.handler(start, stop, handler, value);
        self.asm.emit(Op::LoadInt { d: why, i: 1 });
        self.asm.bind(run);
        self.block(finally.block())?;
        // Go on with whatever the block interrupted.
        let n = self.temp()?;
        for (i, exit) in std::iter::once(None).chain(exits.into_iter().map(Some)).enumerate() {
            let next = self.asm.label();
            self.asm.emit(Op::LoadInt { d: n, i: i as i32 + 1 });
            self.compare_branch(RelationalOp::StrictEqual, why, n, next, false)?;
            match exit {
                None => self.asm.emit(Op::Throw { a: value }),
                Some(to @ Exit::To(..)) => self.exit(to),
                Some(Exit::Return) => match self.targets.iter().rev().find_map(|t| t.finally.as_ref()).map(|f| f.value) {
                    Some(outer) => {
                        self.asm.emit(Op::Move { d: outer, a: value });
                        self.exit(Exit::Return);
                    }
                    None => self.return_(Some(value))?,
                },
            }
            self.asm.bind(next);
        }
        Ok(())
    }

    pub(super) fn try_catch(&mut self, t: &Try) -> R {
        let Some(catch) = t.catch() else { return unsupported("try") };
        let (start, stop, handler, end) = (self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label());
        let value = self.temp()?;
        self.asm.bind(start);
        self.block(t.block())?;
        self.asm.bind(stop);
        self.asm.jump(Op::Jump { to: 0 }, end);
        self.asm.bind(handler);
        // Inner `try` statements were added while the block was compiled, so they come first.
        self.asm.handler(start, stop, handler, value);
        match catch.parameter() {
            Some(Binding::Pattern(p)) => {
                let names = bound_names(p);
                self.enter(&[catch.scope()], |_, s| s.extend(names.iter().map(|&name| Decl { name, kind: Kind::Let, value: None })))?;
                self.pattern(p, value, Bind::Init)?;
            }
            parameter => {
                let name = match parameter {
                    Some(Binding::Identifier(id)) => Some(id.sym()),
                    _ => None,
                };
                self.enter(&[catch.scope()], |_, s| s.extend(name.map(|name| Decl { name, kind: Kind::Var, value: Some(value) })))?;
            }
        }
        self.block(catch.block())?;
        self.leave();
        self.asm.bind(end);
        Ok(())
    }
}
