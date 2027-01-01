//! Modules: `import`, `export` and the two functions a module becomes.
//!
//! `setup` makes the environment of what others can reach (exports, and what a function inside uses) and returns the
//! module's code as a function. Everything else at the top level stays in that function's registers.
use super::*;
use crate::module::{Import, Indirect, Local, Module, Name, Wanted};
use boa_ast::declaration::{ExportDeclaration, ImportAttribute, ImportDeclaration, ImportKind, ReExportKind};
use boa_ast::function::{AsyncFunctionDeclaration, AsyncGeneratorDeclaration, GeneratorDeclaration};
use boa_ast::visitor::{VisitWith, Visitor};
use boa_ast::{ModuleItem, ModuleItemList};
use std::collections::hash_map::Entry;
use std::convert::Infallible;
use std::ops::ControlFlow;

/// Compiles `source` as a module; `stack` as for [`compile`].
pub fn compile_module(source: &str, stack: usize) -> R<Rc<Module>> {
    let mut interner = Interner::new();
    let mut parser = Parser::new(Source::from_bytes(source));
    parser.set_stack_budget(stack);
    let module = parser.parse_module(&Scope::new_global(), &mut interner).map_err(|e| {
        if e.is_stack_overflow() {
            CompileError::TooDeep
        } else {
            CompileError::Syntax(e.to_string())
        }
    })?;
    let has_eval = contains(&module, ContainsSymbol::DirectEval);
    let has_tla = module_has_tla(module.items());
    let unit = Unit::new(&mut interner, source);
    let mut parts = Parts {
        unit: &unit,
        module: Module { has_tla, text: unit.source.text(), ..Module::default() },
        requests: HashMap::new(),
        imports: HashMap::new(),
        exports: Vec::new(),
        outside: HashSet::new(),
        names: Vec::new(),
        functions: Vec::new(),
        has_eval,
    };
    parts.names.extend(var_declared_names(&module).into_iter().map(|name| (name, Kind::Var)));
    for item in module.items().items() {
        parts.item(item)?;
    }
    parts.export_imports();
    parts.members(module.items());
    if has_eval {
        parts.outside.extend(parts.names.iter().map(|(name, _)| *name));
    } else {
        let mut inside = Inside { depth: 0, names: &mut parts.outside };
        let _ = module.items().visit_with(&mut inside);
    }
    parts.compile(module.items().items())
}

/// A module-level function, generator, async function, or async generator hoisted on entry.
enum ModuleFn<'t> {
    Function(&'t FunctionDeclaration),
    Generator(&'t GeneratorDeclaration),
    Async(&'t AsyncFunctionDeclaration),
    AsyncGenerator(&'t AsyncGeneratorDeclaration),
}

/// What a module declares, imports and exports.
struct Parts<'a, 't> {
    unit: &'a Unit<'a>,
    module: Module,
    requests: HashMap<(Sym, Vec<(Name, Name)>), u32>,
    /// Where in `module.imports` the import with this local name is.
    imports: HashMap<Sym, u16>,
    /// The module's own bindings that are exported, each with the name it has outside.
    exports: Vec<(Sym, Sym)>,
    /// The bindings kept in the environment: the exported ones and those a function inside names.
    outside: HashSet<Sym>,
    names: Vec<(Sym, Kind)>,
    functions: Vec<(Sym, ModuleFn<'t>)>,
    has_eval: bool,
}

impl<'a, 't> Parts<'a, 't> {
    fn name(&self, name: Sym) -> Name {
        self.unit.interner.resolve_expect(name).utf16().into()
    }

    fn request(&mut self, specifier: Sym, attributes: &[ImportAttribute]) -> R<u32> {
        let mut attrs: Vec<(Name, Name)> = attributes
            .iter()
            .map(|a| (self.name(a.key()), self.name(a.value())))
            .collect();
        attrs.sort_by(|x, y| x.0.cmp(&y.0));
        if attrs.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(CompileError::Syntax("Duplicate import attribute key".to_owned()));
        }
        let key = (specifier, attrs.clone());
        if let Some(n) = self.requests.get(&key) {
            return Ok(*n);
        }
        let n = self.module.requests.len() as u32;
        self.requests.insert(key, n);
        let specifier = self.name(specifier);
        self.module.requests.push(specifier);
        self.module.request_attributes.push(attrs);
        Ok(n)
    }

    fn import(&mut self, request: u32, wanted: Wanted, local: Sym) -> R {
        let n = self.module.imports.len();
        if n >= usize::from(Module::IMPORTS) {
            return Err(CompileError::TooLarge);
        }
        self.imports.insert(local, n as u16);
        let local = self.name(local);
        self.module.imports.push(Import { request, wanted, local });
        Ok(())
    }

    /// Makes an import of its own of every `ns.name`, where `ns` is a namespace. One whose `ns` turns out to be another
    /// variable of that name is there without need. The object still serves those there is no room for.
    fn members(&mut self, items: &ModuleItemList) {
        let is_namespace = |n: &&u16| self.module.imports[usize::from(**n)].wanted == Wanted::Namespace;
        let namespaces = self.imports.iter().filter(|(_, n)| is_namespace(n)).map(|(name, _)| *name).collect();
        let mut members = Members { namespaces, found: Vec::new() };
        let _ = items.visit_with(&mut members);
        let unit = self.unit;
        let mut slots = unit.members.borrow_mut();
        for (namespace, name) in members.found {
            let n = self.module.imports.len();
            if n >= usize::from(Module::IMPORTS) {
                break;
            }
            if let Entry::Vacant(entry) = slots.entry((namespace, name)) {
                entry.insert(n as u16 * Module::IMPORT_SLOTS);
                let request = self.module.imports[usize::from(self.imports[&namespace])].request;
                let name = self.name(name);
                self.module.imports.push(Import { request, wanted: Wanted::Member(name.clone()), local: name });
            }
        }
    }

    fn import_declaration(&mut self, d: &ImportDeclaration) -> R {
        let request = self.request(d.specifier().sym(), d.attributes())?;
        if let Some(default) = d.default() {
            self.import(request, Wanted::Export(self.name(Sym::DEFAULT)), default.sym())?;
        }
        match d.kind() {
            ImportKind::DefaultOrUnnamed => Ok(()),
            ImportKind::Named { names } => {
                names.iter().try_for_each(|n| self.import(request, Wanted::Export(self.name(n.export_name())), n.binding().sym()))
            }
            ImportKind::Namespaced { binding } => self.import(request, Wanted::Namespace, binding.sym()),
            ImportKind::Source { .. } => unsupported("import source"),
        }
    }

    fn export(&mut self, name: Sym) {
        self.exports.push((name, name));
    }

    fn item(&mut self, item: &'t ModuleItem) -> R {
        match item {
            ModuleItem::ImportDeclaration(d) => self.import_declaration(d),
            ModuleItem::StatementListItem(StatementListItem::Statement(_)) => Ok(()),
            ModuleItem::StatementListItem(StatementListItem::Declaration(d)) => self.declaration(d),
            ModuleItem::ExportDeclaration(e) => match &**e {
                ExportDeclaration::ReExport { kind, specifier, attributes } => {
                    let request = self.request(specifier.sym(), attributes)?;
                    match kind {
                        ReExportKind::Namespaced { name: None } => self.module.stars.push(request),
                        ReExportKind::Namespaced { name: Some(name) } => {
                            let export = self.name(*name);
                            self.module.indirect.push(Indirect { export, request, wanted: Wanted::Namespace });
                        }
                        ReExportKind::Named { names } => {
                            for n in &**names {
                                let (export, wanted) = (self.name(n.alias()), Wanted::Export(self.name(n.private_name())));
                                self.module.indirect.push(Indirect { export, request, wanted });
                            }
                        }
                    }
                    Ok(())
                }
                ExportDeclaration::List(names) => {
                    self.exports.extend(names.iter().map(|n| (n.private_name(), n.alias())));
                    Ok(())
                }
                ExportDeclaration::VarStatement(v) => {
                    bound_names(v).into_iter().for_each(|name| self.export(name));
                    Ok(())
                }
                ExportDeclaration::Declaration(d) => {
                    bound_names(d).into_iter().for_each(|name| self.export(name));
                    self.declaration(d)
                }
                ExportDeclaration::DefaultFunctionDeclaration(f) => {
                    self.exports.push((f.name().sym(), Sym::DEFAULT));
                    self.function(f);
                    Ok(())
                }
                ExportDeclaration::DefaultClassDeclaration(c) => {
                    self.exports.push((c.name().sym(), Sym::DEFAULT));
                    self.names.push((c.name().sym(), Kind::Let));
                    Ok(())
                }
                // Nothing in the module can name this one.
                ExportDeclaration::DefaultAssignmentExpression(_) => {
                    self.exports.push((Sym::DEFAULT_EXPORT, Sym::DEFAULT));
                    self.names.push((Sym::DEFAULT_EXPORT, Kind::Let));
                    Ok(())
                }
                ExportDeclaration::DefaultGeneratorDeclaration(g) => {
                    self.exports.push((g.name().sym(), Sym::DEFAULT));
                    self.generator(g);
                    Ok(())
                }
                ExportDeclaration::DefaultAsyncFunctionDeclaration(a) => {
                    self.exports.push((a.name().sym(), Sym::DEFAULT));
                    self.async_fn(a);
                    Ok(())
                }
                ExportDeclaration::DefaultAsyncGeneratorDeclaration(g) => {
                    self.exports.push((g.name().sym(), Sym::DEFAULT));
                    self.async_generator(g);
                    Ok(())
                }
            },
        }
    }

    fn function(&mut self, f: &'t FunctionDeclaration) {
        self.names.push((f.name().sym(), Kind::Var));
        self.functions.push((f.name().sym(), ModuleFn::Function(f)));
    }

    fn generator(&mut self, g: &'t GeneratorDeclaration) {
        self.names.push((g.name().sym(), Kind::Var));
        self.functions.push((g.name().sym(), ModuleFn::Generator(g)));
    }

    fn async_fn(&mut self, a: &'t AsyncFunctionDeclaration) {
        self.names.push((a.name().sym(), Kind::Var));
        self.functions.push((a.name().sym(), ModuleFn::Async(a)));
    }

    fn async_generator(&mut self, g: &'t AsyncGeneratorDeclaration) {
        self.names.push((g.name().sym(), Kind::Var));
        self.functions.push((g.name().sym(), ModuleFn::AsyncGenerator(g)));
    }

    fn declaration(&mut self, d: &'t Declaration) -> R {
        match d {
            Declaration::FunctionDeclaration(f) => self.function(f),
            Declaration::GeneratorDeclaration(g) => self.generator(g),
            Declaration::AsyncFunctionDeclaration(a) => self.async_fn(a),
            Declaration::AsyncGeneratorDeclaration(g) => self.async_generator(g),
            Declaration::ClassDeclaration(c) => self.names.push((c.name().sym(), Kind::Let)),
            Declaration::Lexical(d) => {
                let kind = if d.is_const() { Kind::Const } else { Kind::Let };
                self.names.extend(bound_names(d).into_iter().map(|name| (name, kind)));
            }
        }
        Ok(())
    }

    /// `export {a}` of something imported passes it on: it is no binding of this module.
    fn export_imports(&mut self) {
        for (name, export) in std::mem::take(&mut self.exports) {
            if let Some(n) = self.imports.get(&name) {
                let Import { request, wanted, .. } = self.module.imports[usize::from(*n)].clone();
                let export = self.name(export);
                self.module.indirect.push(Indirect { export, request, wanted });
            } else {
                self.outside.insert(name);
                self.exports.push((name, export));
            }
        }
    }

    fn compile(mut self, items: &[ModuleItem]) -> R<Rc<Module>> {
        let unit = self.unit;
        let count = self.module.imports.len() as u16;
        let binding = |place, kind| Bound { kind, place, ready: false };
        let mut names: HashMap<Sym, Bound> =
            self.imports.iter().map(|(name, n)| (*name, binding(Place::Slot(n * Module::IMPORT_SLOTS), Kind::Import))).collect();
        names.insert(unit.own.meta, binding(Place::Slot(count * Module::IMPORT_SLOTS), Kind::Import));
        // `setup` is made in the environment of the imports, which its callee register stands for.
        let mut chain = vec![ScopeRec { function: 0, env: Some(0), names, private: HashMap::new(), id: 0, with_obj: false, eval_vars: false, var_scope: false, block_lex: false }];
        let strict = Flags { strict: true, ..Flags::default() };
        let (outside, functions) = (&self.outside, &self.functions);
        let declare = |kept: bool, s: &mut Vec<Decl>| {
            let mine = self.names.iter().filter(|(name, _)| outside.contains(name) == kept);
            s.extend(mine.map(|(name, kind)| Decl { name: *name, kind: *kind, value: None }));
        };
        let hoist = |f: &mut Body, kept: bool| -> R {
            for (name, d) in functions.iter().filter(|(name, _)| outside.contains(name) == kept) {
                let r = f.temp()?;
                match *d {
                    ModuleFn::Function(d) => f.closure_of(d, r)?,
                    ModuleFn::Generator(d) => f.generator_declaration(d, r)?,
                    ModuleFn::Async(d) => f.async_declaration(d, r)?,
                    ModuleFn::AsyncGenerator(d) => f.async_generator_declaration(d, r)?,
                }
                f.initialise(*name, r)?;
                f.free(r);
            }
            Ok(())
        };
        let has_eval = self.has_eval;
        let has_tla = self.module.has_tla;
        let code_flags = Flags { strict: true, async_fn: has_tla, ..Flags::default() };
        let slots: RefCell<HashMap<Sym, u16>> = RefCell::new(HashMap::new());
        self.module.setup = unit.function(&mut chain, String::new(), strict, 0, 0, |f| {
            f.enter_with(&|_| true, |_, s| declare(true, s))?;
            let mine = f.chain.last().into_iter().flat_map(|s| &s.names);
            *slots.borrow_mut() = mine.filter_map(|(name, b)| if let Place::Slot(slot) = b.place { Some((*name, slot)) } else { None }).collect();
            hoist(f, true)?;
            let code = f.nest(None, |unit, chain| {
                unit.function(chain, String::new(), code_flags, 0, 0, |f| {
                    // An attempt before this one may have passed the declarations.
                    f.chain.last_mut().into_iter().flat_map(|s| s.names.values_mut()).for_each(|b| b.ready = false);
                    f.module = true;
                    f.has_direct_eval = has_eval;
                    let async_start = if has_tla { Some(f.async_start()?) } else { None };
                    f.enter_with(&|_| false, |_, s| declare(false, s))?;
                    hoist(f, false)?;
                    if let Some(has_await) = module_using_mode(items) {
                        f.with_using_scope(has_await, |f| items.iter().try_for_each(|item| f.module_item(item)))?;
                    } else {
                        items.iter().try_for_each(|item| f.module_item(item))?;
                    }
                    if let Some(start) = async_start {
                        f.async_finish(start)?;
                    }
                    Ok(())
                })
            })?;
            let (d, env) = (f.temp()?, f.env());
            f.asm.emit(Op::Closure { d, f: code, env });
            f.asm.emit(Op::Return { a: d });
            Ok(())
        })?;
        let (slots, assigned) = (slots.into_inner(), unit.assigned.borrow());
        for (name, export) in &self.exports {
            let Some(slot) = slots.get(name) else { return unsupported("an export without a binding") };
            let export = self.name(*export);
            self.module.locals.push(Local { export, slot: *slot, fixed: !has_eval && !assigned.contains(name) });
        }
        Ok(Rc::new(self.module))
    }
}

impl Body<'_, '_> {
    fn module_item(&mut self, item: &ModuleItem) -> R {
        match item {
            ModuleItem::ImportDeclaration(_) => Ok(()),
            ModuleItem::StatementListItem(item) => self.item(item),
            ModuleItem::ExportDeclaration(e) => match &**e {
                ExportDeclaration::VarStatement(v) => self.variables(v.0.as_ref(), false),
                ExportDeclaration::Declaration(d) => self.declaration(d),
                ExportDeclaration::DefaultClassDeclaration(c) => self.class_declaration(c),
                ExportDeclaration::DefaultAssignmentExpression(e) => {
                    let t = self.temp()?;
                    self.default_value(e, Sym::DEFAULT, t)?;
                    self.initialise(Sym::DEFAULT_EXPORT, t)?;
                    self.free(t);
                    Ok(())
                }
                // The others have no code of their own, or were made on entry.
                _ => Ok(()),
            },
        }
    }

    /// Reads import `name`, whose first slot is `slot` in the environment of scope `i`.
    pub(super) fn load_import(&mut self, i: usize, slot: u16, name: Sym, d: Option<u8>) -> R<u8> {
        let d = self.or_temp(d)?;
        let ((env, depth), name) = (self.reach(i)?, self.name(name)?);
        self.asm.emit(Op::LoadImport { d, env, depth, slot, name });
        Ok(d)
    }

    /// Reads `ns.name` where `ns` is a namespace, without the object; `false` when this is something else.
    pub(super) fn load_member(&mut self, p: &SimplePropertyAccess, d: u8) -> R<bool> {
        let (Expression::Identifier(id), PropertyAccessField::Const(name)) = (p.target(), p.field()) else { return Ok(false) };
        let Some(slot) = self.unit.members.borrow().get(&(id.sym(), name.sym())).copied() else { return Ok(false) };
        let Some((i, Bound { kind: Kind::Import, .. })) = self.find(id.sym()) else { return Ok(false) };
        self.load_import(i, slot, name.sym(), Some(d))?;
        Ok(true)
    }

    pub(super) fn import_meta(&mut self, d: u8) -> R {
        let Some((i, Bound { place: Place::Slot(slot), .. })) = self.find(self.unit.own.meta) else { return unsupported("import.meta") };
        let (env, depth) = self.reach(i)?;
        self.asm.emit(Op::ImportMeta { d, env, depth, slot });
        Ok(())
    }

    pub(super) fn import_call(&mut self, call: &boa_ast::expression::ImportCall, d: u8) -> R {
        if call.phase() != boa_ast::expression::ImportPhase::Evaluation {
            return unsupported("import phase");
        }
        let a = self.expr(call.specifier())?;
        if let Some(opts) = call.options() {
            let b = self.expr(opts)?;
            self.asm.emit(Op::ImportCallWith { d, a, b });
        } else {
            self.asm.emit(Op::ImportCall { d, a });
        }
        Ok(())
    }
}

/// Collects every `ns.name` where `ns` is one of these names.
struct Members {
    namespaces: HashSet<Sym>,
    found: Vec<(Sym, Sym)>,
}

impl<'t> Visitor<'t> for Members {
    type BreakTy = Infallible;

    fn visit_simple_property_access(&mut self, node: &'t SimplePropertyAccess) -> ControlFlow<Infallible> {
        if let (Expression::Identifier(id), PropertyAccessField::Const(name)) = (node.target(), node.field()) {
            if self.namespaces.contains(&id.sym()) {
                self.found.push((id.sym(), name.sym()));
            }
        }
        node.visit_with(self)
    }
}

/// Collects every name that is written inside a function or a class. Some of them are that function's own, and a
/// binding of the module with such a name is kept in the environment without need, which costs a load and nothing else.
struct Inside<'n> {
    depth: usize,
    names: &'n mut HashSet<Sym>,
}

macro_rules! inside {
    ($($visit:ident: $node:ty),* $(,)?) => {
        $(fn $visit(&mut self, node: &'t $node) -> ControlFlow<Infallible> {
            self.depth += 1;
            let end = node.visit_with(self);
            self.depth -= 1;
            end
        })*
    };
}

impl<'t> Visitor<'t> for Inside<'_> {
    type BreakTy = Infallible;

    fn visit_identifier(&mut self, node: &'t Identifier) -> ControlFlow<Infallible> {
        if self.depth > 0 {
            self.names.insert(node.sym());
        }
        ControlFlow::Continue(())
    }

    /// Its own name is no use of it.
    fn visit_function_declaration(&mut self, node: &'t FunctionDeclaration) -> ControlFlow<Infallible> {
        self.depth += 1;
        let _ = node.parameters().visit_with(self);
        let end = node.body().visit_with(self);
        self.depth -= 1;
        end
    }

    inside! {
        visit_function_expression: FunctionExpression,
        visit_arrow_function: ArrowFunction,
        visit_class_declaration: ClassDeclaration,
        visit_class_expression: ClassExpression,
        visit_object_method_definition: boa_ast::expression::literal::ObjectMethodDefinition,
        visit_generator_declaration: boa_ast::function::GeneratorDeclaration,
        visit_generator_expression: boa_ast::function::GeneratorExpression,
        visit_async_function_declaration: boa_ast::function::AsyncFunctionDeclaration,
        visit_async_function_expression: boa_ast::function::AsyncFunctionExpression,
        visit_async_arrow_function: boa_ast::function::AsyncArrowFunction,
        visit_async_generator_declaration: boa_ast::function::AsyncGeneratorDeclaration,
        visit_async_generator_expression: boa_ast::function::AsyncGeneratorExpression,
    }
}

/// Returns `Some(has_await_using)` if any top-level declaration in `items` is `using` or `await using`.
fn module_using_mode(items: &[ModuleItem]) -> Option<bool> {
    let mut found = false;
    let mut has_await = false;
    for item in items {
        let ModuleItem::StatementListItem(StatementListItem::Declaration(d)) = item else { continue };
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

/// Returns whether a module body contains top-level `await`, `for await`, or `await using` outside nested functions.
fn module_has_tla(items: &ModuleItemList) -> bool {
    struct HasTla;

    impl<'t> Visitor<'t> for HasTla {
        type BreakTy = ();

        fn visit_await(&mut self, _: &'t boa_ast::expression::Await) -> ControlFlow<()> {
            ControlFlow::Break(())
        }

        fn visit_for_of_loop(&mut self, node: &'t ForOfLoop) -> ControlFlow<()> {
            if node.r#await() {
                return ControlFlow::Break(());
            }
            node.visit_with(self)
        }

        fn visit_lexical_declaration(&mut self, node: &'t LexicalDeclaration) -> ControlFlow<()> {
            if matches!(node, LexicalDeclaration::AwaitUsing(_)) {
                return ControlFlow::Break(());
            }
            node.visit_with(self)
        }

        fn visit_class_declaration(&mut self, node: &'t ClassDeclaration) -> ControlFlow<()> {
            visit_class_tla(self, node.super_ref(), node.elements())
        }

        fn visit_class_expression(&mut self, node: &'t ClassExpression) -> ControlFlow<()> {
            visit_class_tla(self, node.super_ref(), node.elements())
        }

        fn visit_object_method_definition(&mut self, node: &'t boa_ast::expression::literal::ObjectMethodDefinition) -> ControlFlow<()> {
            if let PropertyName::Computed(e) = node.name() {
                return e.visit_with(self);
            }
            ControlFlow::Continue(())
        }

        fn visit_function_declaration(&mut self, _: &'t FunctionDeclaration) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_function_expression(&mut self, _: &'t FunctionExpression) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_arrow_function(&mut self, _: &'t ArrowFunction) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_generator_declaration(&mut self, _: &'t GeneratorDeclaration) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_generator_expression(&mut self, _: &'t boa_ast::function::GeneratorExpression) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_async_function_declaration(&mut self, _: &'t AsyncFunctionDeclaration) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_async_function_expression(&mut self, _: &'t boa_ast::function::AsyncFunctionExpression) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_async_arrow_function(&mut self, _: &'t boa_ast::function::AsyncArrowFunction) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_async_generator_declaration(&mut self, _: &'t AsyncGeneratorDeclaration) -> ControlFlow<()> { ControlFlow::Continue(()) }
        fn visit_async_generator_expression(&mut self, _: &'t boa_ast::function::AsyncGeneratorExpression) -> ControlFlow<()> { ControlFlow::Continue(()) }
    }

    fn visit_class_tla<'t>(v: &mut HasTla, heritage: Option<&'t Expression>, elements: &'t [ClassElement]) -> ControlFlow<()> {
        if let Some(h) = heritage {
            h.visit_with(v)?;
        }
        for el in elements {
            match el {
                ClassElement::MethodDefinition(m) => {
                    if let ClassElementName::PropertyName(PropertyName::Computed(e)) = m.name() {
                        e.visit_with(v)?;
                    }
                }
                ClassElement::FieldDefinition(f) | ClassElement::StaticFieldDefinition(f) => {
                    if let PropertyName::Computed(e) = f.name() {
                        e.visit_with(v)?;
                    }
                }
                _ => {}
            }
        }
        ControlFlow::Continue(())
    }

    items.visit_with(&mut HasTla).is_break()
}
