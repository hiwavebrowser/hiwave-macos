//! Classes and their fields.

use super::*;

impl<'a> Body<'a, '_> {
    /// Evaluates a class into `d`. `given` is a register with the key that a class with no name is named after.
    pub(super) fn class(&mut self, c: &ClassParts, given: Option<u8>, d: u8) -> R {
        let Shape { has_fields, keyed, private, private_methods } = Self::class_shape(c)?;
        // All of a class is strict code. What this function runs of it (the keys) is compiled so, but an assignment
        // or a `delete` that fails goes by the function's own mode when it runs.
        let outer_strict = self.flags.strict;
        let neutral = |e: &ClassElement| match e {
            ClassElement::MethodDefinition(m) => !matches!(m.name(), ClassElementName::PropertyName(PropertyName::Computed(k)) if !same_when_strict(k)),
            ClassElement::FieldDefinition(f) | ClassElement::StaticFieldDefinition(f) => !matches!(f.name(), PropertyName::Computed(k) if !same_when_strict(k)),
            _ => true,
        };
        let all_neutral = c.elements.iter().all(neutral) && c.heritage.is_none_or(same_when_strict);
        if !outer_strict && !all_neutral {
            return unsupported("a class's computed key in sloppy code");
        }
        self.flags.strict = true;
        let (top, own) = (self.top, self.unit.own);
        // The name's binding inside the class cannot be assigned to, and is not ready until the class is made.
        let bound = c.name.filter(|_| c.name_scope.is_some());
        let analysed: Vec<&Scope> = c.name_scope.into_iter().collect();
        self.enter(&analysed, |_, s| {
            s.extend(bound.map(|name| Decl { name, kind: Kind::Const, value: None }));
            s.extend(has_fields.then_some(Decl { name: own.fields, kind: Kind::Var, value: None }));
            s.extend(keyed.then_some(Decl { name: own.keys, kind: Kind::Var, value: None }));
            s.push(Decl { name: own.class, kind: Kind::Var, value: None });
            s.push(Decl { name: own.home, kind: Kind::Var, value: None });
            s.extend(private_methods.then_some(Decl { name: own.methods, kind: Kind::Var, value: None }));
            s.extend(private.iter().map(|name| Decl { name: *name, kind: Kind::Private, value: None }));
        })?;
        // Each private name is new every time the class is made.
        if let Some(scope) = self.chain.last() {
            let (env, mut slots): (Option<u8>, Vec<u16>) = (scope.env, scope.private.values().copied().collect());
            slots.sort_unstable();
            let t = self.temp()?;
            for slot in slots {
                self.asm.emit(Op::NewPrivate { d: t });
                self.put(env, Place::Slot(slot), t);
            }
            self.free(t);
        }
        // The parent is worked out first, where the class's own name is not ready yet.
        let derived = c.heritage.is_some();
        let parent = match c.heritage {
            Some(e) => {
                let r = self.temp()?;
                self.expr_to(e, r)?;
                Some(r)
            }
            None => None,
        };
        let (proto, f) = (self.temp()?, self.temp()?);
        self.asm.emit(Op::NewObject { d: proto });
        let constructor = self.class_constructor(c, derived, has_fields)?;
        let env = self.env();
        self.asm.emit(Op::Closure { d: f, f: constructor, env });
        self.asm.emit(Op::Class { f, proto });
        if let Some(a) = parent {
            self.asm.emit(Op::Inherit { f, proto, a });
        }
        self.initialise(own.class, f)?;
        self.initialise(own.home, proto)?;
        if let Some(k) = given {
            self.asm.emit(Op::NameFunction { f, k, kind: 0 });
        }
        let keys = if keyed {
            let r = self.temp()?;
            self.asm.emit(Op::NewArray { d: r });
            self.initialise(own.keys, r)?;
            Some(r)
        } else {
            None
        };
        let methods = if private_methods {
            let r = self.temp()?;
            self.asm.emit(Op::NewArray { d: r });
            self.initialise(own.methods, r)?;
            Some(r)
        } else {
            None
        };
        let given = self.class_members(c, f, proto, keys, methods)?;
        if has_fields {
            let t = self.temp()?;
            let elements = c.elements;
            let method = Flags { strict: true, method: true, ..Flags::default() };
            let fields = self.nest(|unit, chain| {
                unit.function(chain, String::new(), method, 0, 0, |b| {
                    b.ctx = Context { home: Home::Prototype, ..Context::default() };
                    b.fields(elements, &given)
                })
            })?;
            let env = self.env();
            self.asm.emit(Op::Closure { d: t, f: fields, env });
            self.initialise(own.fields, t)?;
            self.free(t);
        }
        if let Some(name) = bound {
            self.initialise(name, f)?;
        }
        self.class_statics(c, f, keys)?;
        self.asm.emit(Op::Move { d, a: f });
        self.leave();
        self.top = top;
        self.flags.strict = outer_strict;
        Ok(())
    }

    /// What a class declares that decides how it is made, or the reason it cannot be compiled.
    fn class_shape(c: &ClassParts) -> R<Shape> {
        let (mut has_fields, mut keyed) = (false, false);
        // The private names the class declares, and whether an object it makes is given private methods.
        let (mut private, mut private_methods): (Vec<Sym>, bool) = (Vec::new(), false);
        for e in c.elements {
            match e {
                ClassElement::MethodDefinition(m) => {
                    if m.contains_direct_eval() {
                        return unsupported("direct eval");
                    }
                    if let ClassElementName::PrivateName(name) = m.name() {
                        private.push(name.description());
                        private_methods |= !m.is_static();
                    }
                    match m.kind() {
                        MethodDefinitionKind::Ordinary | MethodDefinitionKind::Get | MethodDefinitionKind::Set => {}
                        MethodDefinitionKind::Generator => return unsupported("generator"),
                        MethodDefinitionKind::Async | MethodDefinitionKind::AsyncGenerator => return unsupported("async function"),
                    }
                }
                ClassElement::FieldDefinition(f) | ClassElement::StaticFieldDefinition(f) => {
                    has_fields |= matches!(e, ClassElement::FieldDefinition(_));
                    keyed |= matches!(f.name(), PropertyName::Computed(_));
                }
                ClassElement::PrivateFieldDefinition(f) => {
                    private.push(f.name().description());
                    has_fields = true;
                }
                ClassElement::PrivateStaticFieldDefinition(f) => private.push(f.name().description()),
                ClassElement::StaticBlock(_) => {}
            }
        }
        // Private methods are given to a new object where its fields are, before them.
        has_fields |= private_methods;
        Ok(Shape { has_fields, keyed, private, private_methods })
    }

    /// The class's constructor: the one written, or the one a class has when none is.
    fn class_constructor(&mut self, c: &ClassParts, derived: bool, has_fields: bool) -> R<u16> {
        let (name, own) = (c.name, self.unit.own);
        let flags = Flags { strict: true, class: true, derived, ..Flags::default() };
        let in_constructor = Context { home: Home::Prototype, bound_this: derived, fields: has_fields };
        match c.constructor {
            Some(k) if k.contains_direct_eval() => unsupported("direct eval"),
            Some(k) => self.nest(|unit, chain| {
                let (params, text) = (k.parameters(), name.map(|n| unit.text(n)).unwrap_or_default());
                if params.as_ref().len() > LOCAL_LIMIT - 2 {
                    return Err(CompileError::TooLarge);
                }
                unit.function(chain, text, flags, params.as_ref().len() as u8, params.length(), |b| {
                    (b.ctx, b.derived, b.fields_first) = (in_constructor, derived, has_fields && !derived);
                    b.body(None, params, k.body(), k.scopes(), None)?;
                    // Reaching the end is `return;`.
                    b.return_(None)
                })
            }),
            None => self.nest(|unit, chain| {
                let text = name.map(|n| unit.text(n)).unwrap_or_default();
                unit.function(chain, text, flags, 0, 0, |b| {
                    (b.ctx, b.derived) = (in_constructor, derived);
                    if !derived {
                        b.uses_this = has_fields;
                        return if has_fields { b.run_fields(1) } else { Ok(()) };
                    }
                    // `constructor(...args) { super(...args); }`: the frame starts with the arguments object and
                    // then `new.target`.
                    let (list, target) = (b.temp()?, b.temp()?);
                    (b.flags.arguments, b.flags.new_target) = (true, true);
                    b.enter(&[], |_, s| {
                        s.push(Decl { name: own.new_target, kind: Kind::Var, value: Some(target) });
                        s.push(Decl { name: own.this, kind: Kind::Let, value: None });
                    })?;
                    let (w, made) = (b.temp()?, b.temp()?);
                    b.parent_constructor(w)?;
                    b.asm.emit(Op::ConstructList { d: made, f: w, t: target, list });
                    b.bind_this(made)?;
                    b.return_(None)
                })
            }),
        }
    }

    /// Defines the methods and accessors of the class in `f`, whose prototype is in `proto`, and works out every
    /// computed key, in the order written. `keys` and `methods` are the arrays the class keeps, when it has them.
    fn class_members(&mut self, c: &ClassParts, f: u8, proto: u8, keys: Option<u8>, methods: Option<u8>) -> R<Vec<(Sym, bool)>> {
        // What each new object is given from that array, in its order: a name, and whether it is an accessor (two
        // functions) or a method (one).
        let mut given: Vec<(Sym, bool)> = Vec::new();
        let mut paired: HashSet<Sym> = HashSet::new();
        // Methods and accessors are defined, and every computed key is worked out, in the order written.
        for e in c.elements {
            let top = self.top;
            match e {
                ClassElement::MethodDefinition(m) if matches!(m.name(), ClassElementName::PrivateName(_)) => {
                    let ClassElementName::PrivateName(name) = m.name() else { continue };
                    let name = name.description();
                    let ctx = Context { home: if m.is_static() { Home::Class } else { Home::Prototype }, ..Context::default() };
                    let method = Flags { strict: true, method: true, ..Flags::default() };
                    let hash = if self.unit.text(name).starts_with('#') { "" } else { "#" };
                    let (k, g, s) = (self.temp()?, self.temp()?, self.temp()?);
                    let accessor = !matches!(m.kind(), MethodDefinitionKind::Ordinary);
                    if !accessor {
                        self.function_in(ctx, Some(name), hash, false, method, m.parameters(), m.body(), m.scopes(), None, g)?;
                    } else if paired.insert(name) {
                        // The getter and the setter of one name make one accessor, wherever each is written.
                        for (kind, prefix, d) in [(MethodDefinitionKind::Get, "get ", g), (MethodDefinitionKind::Set, "set ", s)] {
                            let half = c.elements.iter().find_map(|e| match e {
                                ClassElement::MethodDefinition(m) if m.kind() == kind => match m.name() {
                                    ClassElementName::PrivateName(n) if n.description() == name => Some(m),
                                    _ => None,
                                },
                                _ => None,
                            });
                            match half {
                                Some(m) => {
                                    let prefix = format!("{prefix}{hash}");
                                    self.function_in(ctx, Some(name), &prefix, false, method, m.parameters(), m.body(), m.scopes(), None, d)?;
                                }
                                None => self.undefined(d),
                            }
                        }
                    } else {
                        self.top = top;
                        continue;
                    }
                    match (m.is_static(), methods) {
                        (true, _) => {
                            self.private_name(name, k)?;
                            self.asm.emit(if accessor { Op::DefinePrivateAccessor { o: f, k, g, s } } else { Op::DefinePrivate { o: f, k, a: g, kind: 1 } });
                        }
                        (false, Some(methods)) => {
                            self.asm.emit(Op::Push { o: methods, a: g });
                            if accessor {
                                self.asm.emit(Op::Push { o: methods, a: s });
                            }
                            given.push((name, accessor));
                        }
                        (false, None) => return unsupported("class"),
                    }
                }
                ClassElement::MethodDefinition(m) => {
                    let ClassElementName::PropertyName(key) = m.name() else { return unsupported("private name") };
                    let (k, a) = (self.temp()?, self.temp()?);
                    let literal = match key {
                        PropertyName::Literal(id) => {
                            let name = self.name(id.sym())?;
                            self.asm.emit(Op::LoadConst { d: k, k: name });
                            Some(id.sym())
                        }
                        PropertyName::Computed(key) => {
                            self.expr_to(key, k)?;
                            self.asm.emit(Op::ToKey { d: k, a: k });
                            None
                        }
                    };
                    let (prefix, kind) = match m.kind() {
                        MethodDefinitionKind::Get => ("get ", 1),
                        MethodDefinitionKind::Set => ("set ", 2),
                        _ => ("", 0),
                    };
                    let ctx = Context { home: if m.is_static() { Home::Class } else { Home::Prototype }, ..Context::default() };
                    let method = Flags { strict: true, method: true, ..Flags::default() };
                    self.function_in(ctx, literal, prefix, false, method, m.parameters(), m.body(), m.scopes(), None, a)?;
                    if literal.is_none() {
                        self.asm.emit(Op::NameFunction { f: a, k, kind });
                    }
                    self.asm.emit(Op::DefineMember { o: if m.is_static() { f } else { proto }, k, a, kind });
                }
                ClassElement::FieldDefinition(field) | ClassElement::StaticFieldDefinition(field) => {
                    if let (PropertyName::Computed(key), Some(keys)) = (field.name(), keys) {
                        let k = self.temp()?;
                        self.expr_to(key, k)?;
                        self.asm.emit(Op::ToKey { d: k, a: k });
                        self.asm.emit(Op::Push { o: keys, a: k });
                    }
                }
                _ => {}
            }
            self.top = top;
        }
        Ok(given)
    }

    /// The static fields and blocks of the class in `f`, with the class as `this`. Each is a function of its own.
    fn class_statics(&mut self, c: &ClassParts, f: u8, keys: Option<u8>) -> R {
        let mut computed = 0;
        for e in c.elements {
            let top = self.top;
            let method = Flags { strict: true, method: true, ..Flags::default() };
            match e {
                ClassElement::FieldDefinition(field) => computed += i32::from(matches!(field.name(), PropertyName::Computed(_))),
                ClassElement::StaticFieldDefinition(field) => {
                    let (k, w, this, key) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
                    match (field.name(), keys) {
                        (PropertyName::Literal(id), _) => {
                            let name = self.name(id.sym())?;
                            self.asm.emit(Op::LoadConst { d: k, k: name });
                        }
                        (PropertyName::Computed(_), Some(keys)) => {
                            self.asm.emit(Op::LoadInt { d: w, i: computed });
                            let fb = self.asm.feedback()?;
                            self.asm.emit(Op::GetElem { d: k, o: keys, k: w, fb });
                            computed += 1;
                        }
                        (PropertyName::Computed(_), None) => return unsupported("class"),
                    }
                    match field.initializer() {
                        None => self.undefined(w),
                        Some(init) => {
                            let value = self.static_value(init)?;
                            let env = self.env();
                            self.asm.emit(Op::Closure { d: w, f: value, env });
                            self.asm.emit(Op::Move { d: this, a: f });
                            self.asm.emit(Op::Move { d: key, a: k });
                            let fb = self.asm.feedback()?;
                            self.asm.emit(Op::Call { d: w, w, argc: 1, fb });
                        }
                    }
                    self.asm.emit(Op::DefineMember { o: f, k, a: w, kind: 3 });
                }
                ClassElement::PrivateStaticFieldDefinition(field) => {
                    let name = field.name().description();
                    let (k, w, this, key) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
                    match field.initializer() {
                        None => self.undefined(w),
                        Some(init) => {
                            let value = self.static_value(init)?;
                            let env = self.env();
                            self.asm.emit(Op::Closure { d: w, f: value, env });
                            self.asm.emit(Op::Move { d: this, a: f });
                            self.private_text(name, key)?;
                            let fb = self.asm.feedback()?;
                            self.asm.emit(Op::Call { d: w, w, argc: 1, fb });
                        }
                    }
                    self.private_name(name, k)?;
                    self.asm.emit(Op::DefinePrivate { o: f, k, a: w, kind: 0 });
                }
                ClassElement::StaticBlock(block) => {
                    let (w, this) = (self.temp()?, self.temp()?);
                    let none = FormalParameterList::default();
                    let in_class = Context { home: Home::Class, ..Context::default() };
                    let run = self.nest(|unit, chain| nested(unit, chain, String::new(), method, in_class, None, &none, block.statements(), block.scopes(), None))?;
                    let env = self.env();
                    self.asm.emit(Op::Closure { d: w, f: run, env });
                    self.asm.emit(Op::Move { d: this, a: f });
                    let fb = self.asm.feedback()?;
                    self.asm.emit(Op::Call { d: w, w, argc: 0, fb });
                }
                _ => {}
            }
            self.top = top;
        }
        Ok(())
    }

    /// The function that gives a static field its value. The key is its argument: a function or class with no
    /// name is named after it.
    fn static_value(&mut self, init: &Expression) -> R<u16> {
        let method = Flags { strict: true, method: true, ..Flags::default() };
        self.nest(|unit, chain| {
            unit.function(chain, String::new(), method, 1, 0, |b| {
                b.ctx = Context { home: Home::Class, ..Context::default() };
                let t = b.temp()?;
                b.no_new_target(contains(init, ContainsSymbol::NewTarget))?;
                b.named_value(init, 2, t)?;
                b.asm.emit(Op::Return { a: t });
                Ok(())
            })
        })
    }

    /// The body of the function that gives a new object, its `this`, a class's fields.
    /// `given` are the class's private methods and accessors, as its `%methods` array holds them.
    pub(super) fn fields(&mut self, elements: &[ClassElement], given: &[(Sym, bool)]) -> R {
        let reads_target = |e: &ClassElement| match e {
            ClassElement::FieldDefinition(f) => f.initializer().is_some_and(|i| contains(i, ContainsSymbol::NewTarget)),
            ClassElement::PrivateFieldDefinition(f) => f.initializer().is_some_and(|i| contains(i, ContainsSymbol::NewTarget)),
            _ => false,
        };
        self.no_new_target(elements.iter().any(reads_target))?;
        self.uses_this = true;
        if !given.is_empty() {
            let top = self.top;
            let Some((i, b)) = self.find(self.unit.own.methods) else { return unsupported("class") };
            let (list, at, k, g, s) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?, self.temp()?);
            self.get(i, b.place, list)?;
            let mut n = 0;
            for (name, accessor) in given {
                self.private_name(*name, k)?;
                for d in if *accessor { vec![g, s] } else { vec![g] } {
                    self.asm.emit(Op::LoadInt { d: at, i: n });
                    let fb = self.asm.feedback()?;
                    self.asm.emit(Op::GetElem { d, o: list, k: at, fb });
                    n += 1;
                }
                self.asm.emit(if *accessor { Op::DefinePrivateAccessor { o: 1, k, g, s } } else { Op::DefinePrivate { o: 1, k, a: g, kind: 1 } });
            }
            self.top = top;
        }
        let mut computed = 0;
        for e in elements {
            if let ClassElement::PrivateFieldDefinition(field) = e {
                let top = self.top;
                let (k, v) = (self.temp()?, self.temp()?);
                let name = field.name().description();
                match field.initializer() {
                    None => self.undefined(v),
                    Some(init) => {
                        self.private_text(name, k)?;
                        self.named_value(init, k, v)?;
                    }
                }
                self.private_name(name, k)?;
                self.asm.emit(Op::DefinePrivate { o: 1, k, a: v, kind: 0 });
                self.top = top;
                continue;
            }
            let (field, is_static): (&ClassFieldDefinition, bool) = match e {
                ClassElement::FieldDefinition(f) => (f, false),
                ClassElement::StaticFieldDefinition(f) => (f, true),
                _ => continue,
            };
            let top = self.top;
            let (k, v) = (self.temp()?, self.temp()?);
            match field.name() {
                PropertyName::Literal(_) if is_static => {}
                PropertyName::Literal(id) => {
                    let name = self.name(id.sym())?;
                    self.asm.emit(Op::LoadConst { d: k, k: name });
                }
                PropertyName::Computed(_) => {
                    if !is_static {
                        let Some((i, b)) = self.find(self.unit.own.keys) else { return unsupported("class") };
                        self.get(i, b.place, k)?;
                        self.asm.emit(Op::LoadInt { d: v, i: computed });
                        let fb = self.asm.feedback()?;
                        self.asm.emit(Op::GetElem { d: k, o: k, k: v, fb });
                    }
                    computed += 1;
                }
            }
            if !is_static {
                match field.initializer() {
                    None => self.undefined(v),
                    Some(init) => self.named_value(init, k, v)?,
                }
                self.asm.emit(Op::DefineMember { o: 1, k, a: v, kind: 3 });
            }
            self.top = top;
        }
        Ok(())
    }

    /// The function the class keeps gives the new object, in register `object`, its fields.
    pub(super) fn run_fields(&mut self, object: u8) -> R {
        let Some((i, b)) = self.find(self.unit.own.fields) else { return unsupported("class") };
        let (w, this) = (self.temp()?, self.temp()?);
        self.get(i, b.place, w)?;
        self.asm.emit(Op::Move { d: this, a: object });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d: w, w, argc: 0, fb });
        self.free(w);
        Ok(())
    }
}
