//! Functions: closures, a function's own body, `this`, `return` and `super`.

use super::*;

impl<'a> Body<'a, '_> {
    pub(super) fn closure_of(&mut self, d: &FunctionDeclaration, r: u8) -> R {
        if d.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.closure(Some(d.name().sym()), "", false, false, false, d.parameters(), d.body(), d.scopes(), None, r)
    }

    /// `prefix` goes before the name: `get ` or `set ` for an accessor.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn closure(
        &mut self, name: Option<Sym>, prefix: &str, named: bool, arrow: bool, method: bool, params: &FormalParameterList, body: &FunctionBody,
        scopes: &FunctionScopes, name_scope: Option<&Scope>, d: u8,
    ) -> R {
        let strict = self.flags.strict || body.strict();
        // An arrow function is part of the member it is in. Anything else is on its own.
        let ctx = if arrow { self.ctx } else { Context::default() };
        self.function_in(ctx, name, prefix, named, Flags { strict, arrow, method, ..Flags::default() }, params, body, scopes, name_scope, d)
    }

    /// A closure, as [`Body::closure`], that knows `ctx` of the class it is in.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn function_in(
        &mut self, ctx: Context, name: Option<Sym>, prefix: &str, named: bool, flags: Flags, params: &FormalParameterList, body: &FunctionBody,
        scopes: &FunctionScopes, name_scope: Option<&Scope>, d: u8,
    ) -> R {
        let f = self.nest(|unit, chain| {
            let text = name.map(|n| format!("{prefix}{}", unit.text(n))).unwrap_or_default();
            let self_name = name.filter(|_| named);
            nested(unit, chain, text, flags, ctx, self_name, params, body, scopes, name_scope)
        })?;
        let env = self.env();
        self.asm.emit(Op::Closure { d, f, env });
        Ok(())
    }

    /// The next function inside this one, which `make` compiles the first time: later attempts at this function
    /// find it made.
    pub(super) fn nest(&mut self, make: impl FnOnce(&'a Unit<'a>, &mut Vec<ScopeRec>) -> R<Rc<Function>>) -> R<u16> {
        let index = self.next_nested;
        self.next_nested += 1;
        if index == self.try_.nested.len() {
            let f = make(self.unit, self.chain)?;
            self.try_.nested.push(f);
        }
        // An arrow function's `this` is this function's.
        let inner = self.try_.nested[index].flags;
        self.uses_this |= inner.arrow && inner.this;
        Ok(self.asm.function(self.try_.nested[index].clone())?)
    }


    /// `this` into `d`. In the constructor of a class that extends it is a binding, which `super(...)` fills.
    pub(super) fn this_to(&mut self, d: u8) -> R {
        if !self.ctx.bound_this {
            self.uses_this = true;
            self.asm.emit(Op::Move { d, a: 1 });
            return Ok(());
        }
        let Some((i, b)) = self.find(self.unit.own.this) else { return unsupported("super") };
        // The hole is checked before it can reach a variable.
        let t = self.temp()?;
        self.get(i, b.place, t)?;
        let name = self.asm.string(&"this".encode_utf16().collect::<Vec<u16>>())?;
        self.asm.emit(Op::CheckHole { a: t, name });
        self.asm.emit(Op::Move { d, a: t });
        self.free(t);
        Ok(())
    }

    /// `return a;`, or `return;`. A constructor that extends returns an object, or `this` once it has one.
    pub(super) fn return_(&mut self, a: Option<u8>) -> R {
        if !self.derived {
            self.asm.emit(a.map_or(Op::ReturnUndefined {}, |a| Op::Return { a }));
            return Ok(());
        }
        let Some((i, b)) = self.find(self.unit.own.this) else { return unsupported("super") };
        let (v, this) = (self.temp()?, self.temp()?);
        match a {
            Some(a) => self.asm.emit(Op::Move { d: v, a }),
            None => self.undefined(v),
        }
        self.get(i, b.place, this)?;
        self.asm.emit(Op::ReturnDerived { a: v, this });
        self.free(v);
        Ok(())
    }

    /// The constructor `super(...)` calls: the prototype of the class's own, as it is now.
    pub(super) fn parent_constructor(&mut self, d: u8) -> R {
        let Some((i, b)) = self.find(self.unit.own.class) else { return unsupported("super") };
        self.get(i, b.place, d)?;
        self.asm.emit(Op::ProtoOf { d, a: d });
        Ok(())
    }

    /// What follows `super(...)`: the object in register `a` is `this` from here on, and gets the class's fields.
    pub(super) fn bind_this(&mut self, a: u8) -> R {
        let Some((i, Bound { place: Place::Slot(slot), .. })) = self.find(self.unit.own.this) else { return unsupported("super") };
        let t = self.temp()?;
        self.get(i, Place::Slot(slot), t)?;
        self.asm.emit(Op::CheckUnbound { a: t });
        self.free(t);
        let (env, depth) = self.reach(i)?;
        self.asm.emit(Op::StoreEnv { env, depth, slot, a });
        if self.ctx.fields {
            self.run_fields(a)?;
        }
        Ok(())
    }

    /// `super(args)` into `d`.
    pub(super) fn super_call(&mut self, args: &[Expression], d: u8) -> R {
        if !self.ctx.bound_this {
            return unsupported("super");
        }
        let Some((i, b)) = self.find(self.unit.own.new_target) else { return unsupported("super") };
        let top = self.top;
        let (w, target) = (self.temp()?, self.temp()?);
        self.parent_constructor(w)?;
        self.get(i, b.place, target)?;
        if Self::spreads(args) {
            let list = self.argument_list(args)?;
            self.asm.emit(Op::ConstructList { d: w, f: w, t: target, list });
        } else {
            let argc = self.arguments(args)?;
            let fb = self.asm.feedback()?;
            self.asm.emit(Op::ConstructAs { d: w, w, argc, fb });
        }
        self.bind_this(w)?;
        self.asm.emit(Op::Move { d, a: w });
        self.top = top;
        Ok(())
    }

    /// The three registers of `super.name` or `super[key]`: the object the search starts at, the key, and `this`.
    /// They are the last three taken, in that order.
    pub(super) fn super_reference(&mut self, field: &PropertyAccessField) -> R<(u8, u8, u8)> {
        let own = self.unit.own;
        let home = match self.ctx.home {
            Home::None => return unsupported("super"),
            Home::Prototype => own.home,
            Home::Class => own.class,
        };
        let Some((i, b)) = self.find(home) else { return unsupported("super") };
        let (o, k, this) = (self.temp()?, self.temp()?, self.temp()?);
        self.this_to(this)?;
        match field {
            PropertyAccessField::Const(id) => {
                let name = self.name(id.sym())?;
                self.asm.emit(Op::LoadConst { d: k, k: name });
            }
            PropertyAccessField::Expr(e) => self.expr_to(e, k)?,
        }
        self.get(i, b.place, o)?;
        self.asm.emit(Op::ProtoOf { d: o, a: o });
        Ok((o, k, this))
    }

    /// In a field's value `new.target` is `undefined`, whatever function the class is in.
    pub(super) fn no_new_target(&mut self, read: bool) -> R {
        let name = self.unit.own.new_target;
        if read {
            self.enter(&[], |_, s| s.push(Decl { name, kind: Kind::Var, value: None }))?;
        }
        Ok(())
    }

    /// Evaluates `e`, a value given to the key in register `k`: a function or class with no name of its own takes
    /// the key as its name.
    pub(super) fn named_value(&mut self, e: &Expression, k: u8, d: u8) -> R {
        let mut inner = e;
        while let Expression::Parenthesized(p) = inner {
            inner = p.expression();
        }
        match inner {
            // A class has its name before its static members are made, and one of them may be a `name`.
            Expression::ClassExpression(c) if c.name().is_none() => self.class(&ClassParts::from(&**c), Some(k), d),
            _ => {
                self.expr_to(e, d)?;
                if nameless_function(e) {
                    self.asm.emit(Op::NameFunction { f: d, k, kind: 0 });
                }
                Ok(())
            }
        }
    }

    pub(super) fn body(
        &mut self, self_name: Option<Sym>, params: &FormalParameterList, body: &FunctionBody, scopes: &FunctionScopes,
        name_scope: Option<&Scope>,
    ) -> R {
        let split = params.has_expressions();
        let vars = var_declared_names(body);
        let functions = last_functions(var_scoped_declarations(body))?;
        // `arguments` is the object unless the name is a parameter's, or (with no default expressions) a function's
        // or a `let`'s in the body; an arrow function reads the one outside it.
        let named = |n: Sym| n == Sym::ARGUMENTS;
        let hidden = params.as_ref().iter().any(|p| bound_names(p.variable()).into_iter().any(named))
            || (!split && (functions.iter().any(|d| named(d.name().sym())) || lexically_declared_names(body).into_iter().any(named)));
        // Beside default expressions a body `var arguments` is a new variable that starts as the object, so the
        // object is wanted even when no code names the parameters' own `arguments`.
        let wanted = scopes.arguments_object_accessed() || (split && vars.iter().copied().any(named));
        let object = if !self.flags.arrow && !hidden && wanted {
            // The frame starts with it in the register after the parameters.
            let r = self.temp()?;
            debug_assert_eq!(usize::from(r), params.as_ref().len() + 2);
            self.flags.arguments = true;
            self.flags.mapped = !self.flags.strict && params.is_simple();
            Some(r)
        } else {
            None
        };
        // `new.target` is read here or in an arrow function inside: the frame has it in the next register.
        let target = if !self.flags.arrow && (self.derived || contains(params, ContainsSymbol::NewTarget) || contains(body, ContainsSymbol::NewTarget)) {
            let r = self.temp()?;
            self.flags.new_target = true;
            Some(r)
        } else {
            None
        };
        let (new_target, this_name, bound_this) = (self.unit.own.new_target, self.unit.own.this, self.derived);
        if self.fields_first {
            self.uses_this = true;
            self.run_fields(1)?;
        }
        let mut analysed: Vec<&Scope> = [scopes.lexical_scope(), scopes.parameters_scope(), scopes.parameters_eval_scope(), Some(scopes.function_scope())]
            .into_iter()
            .flatten()
            .collect();
        let outer = if split { analysed.split_off(usize::from(scopes.lexical_scope().is_some()) + usize::from(scopes.parameters_scope().is_some())) } else { Vec::new() };
        let mut param_names = Vec::new();
        let mut from_patterns: Vec<Sym> = Vec::new();
        for (i, p) in params.as_ref().iter().enumerate() {
            // The frame starts with the rest of the arguments, as an array, in this parameter's register.
            self.flags.rest |= p.is_rest_param();
            match p.variable().binding() {
                Binding::Identifier(id) => param_names.push(Decl { name: id.sym(), kind: Kind::Var, value: Some(2 + i as u8) }),
                // The names of a pattern are variables of their own, with nothing in them until the pattern runs.
                Binding::Pattern(_) => {
                    let names = bound_names(p.variable());
                    param_names.extend(names.iter().map(|&name| Decl { name, kind: Kind::Let, value: None }));
                    from_patterns.extend(names);
                }
            }
        }
        let locals = |f: &mut Self, s: &mut Vec<Decl>| {
            s.extend(vars.iter().map(|&name| Decl { name, kind: Kind::Var, value: None }));
            f.lexical_decls(body.statement_list(), s);
        };
        // A function expression's name is outside everything else, so any other binding of the name hides it.
        let hides = |n: Sym| param_names.iter().any(|d| d.name == n) || (!split && (vars.contains(&n) || lexically_declared_names(body).contains(&n)));
        let own = self_name.filter(|n| !hides(*n)).map(|name| Decl { name, kind: Kind::SelfName, value: Some(0) });
        let mut scopes_for_params = if split { outer } else { analysed.clone() };
        scopes_for_params.extend(name_scope);
        self.pending = params.as_ref().iter().flat_map(|p| bound_names(p.variable())).filter(|_| split).collect();
        let shared: Vec<Sym> = param_names.iter().map(|d| d.name).filter(|_| self.flags.mapped).collect();
        self.enter(&scopes_for_params, |f, s| {
            s.extend(own);
            s.extend(object.map(|r| Decl { name: Sym::ARGUMENTS, kind: Kind::Var, value: Some(r) }));
            s.extend(target.map(|r| Decl { name: new_target, kind: Kind::Var, value: Some(r) }));
            // The hole until `super(...)` returns.
            s.extend(bound_this.then_some(Decl { name: this_name, kind: Kind::Let, value: None }));
            s.extend(param_names);
            if !split {
                locals(f, s);
            }
        })?;
        // An argument that was passed and its parameter are one variable: the parameter's, in the environment. Of
        // parameters with one name the last is the variable.
        for (i, &name) in shared.iter().enumerate() {
            if shared[i + 1..].contains(&name) {
                continue;
            }
            let (Some(a), Some((scope, Bound { place: Place::Slot(slot), .. }))) = (object, self.find(name)) else {
                return unsupported("arguments");
            };
            let Some(env) = self.chain[scope].env else { return unsupported("arguments") };
            self.asm.emit(Op::MapArgument { a, env, index: i as u8, slot });
        }
        for (i, p) in params.as_ref().iter().enumerate().filter(|_| !split) {
            if let Binding::Pattern(pattern) = p.variable().binding() {
                self.pattern(pattern, 2 + i as u8, Bind::Init)?;
            }
        }
        if split {
            for (i, p) in params.as_ref().iter().enumerate() {
                let r = 2 + i as u8;
                if let Binding::Pattern(pattern) = p.variable().binding() {
                    if let Some(init) = p.init() {
                        let given = self.asm.label();
                        self.asm.jump(Op::JumpNotUndefined { a: r, to: 0 }, given);
                        self.expr_to(init, r)?;
                        self.asm.bind(given);
                    }
                    self.pattern(pattern, r, Bind::Init)?;
                    for name in bound_names(p.variable()) {
                        self.pending.remove(&name);
                    }
                    continue;
                }
                let name = bound_names(p.variable())[0];
                if let Some(init) = p.init() {
                    let given = self.asm.label();
                    self.asm.jump(Op::JumpNotUndefined { a: r, to: 0 }, given);
                    let t = self.temp()?;
                    self.expr_to(init, t)?;
                    self.initialise(name, t)?;
                    self.free(t);
                    self.asm.bind(given);
                }
                self.pending.remove(&name);
            }
            // The body's `var`s are new bindings; one named as a parameter starts with its value.
            let copies: Vec<(Sym, usize, Bound)> = vars.iter().filter_map(|&n| self.find(n).filter(|(i, _)| self.chain[*i].function == self.depth).map(|(i, b)| (n, i, b))).collect();
            self.enter(&analysed, locals)?;
            for (name, i, b) in copies.into_iter().filter(|(n, _, b)| b.kind == Kind::Var || from_patterns.contains(n)) {
                let t = self.temp()?;
                self.get(i, b.place, t)?;
                self.initialise(name, t)?;
                self.free(t);
            }
        }
        for d in functions {
            let t = self.temp()?;
            self.closure_of(&d, t)?;
            self.initialise(d.name().sym(), t)?;
            self.free(t);
        }
        self.statements(body.statement_list())
    }
}
