//! From the parser's tree to bytecode.
//!
//! The parser's scope analysis says which bindings an inner function captures. Those live in heap environments, one
//! per scope that has any; every other binding is a register. Anything not built yet is `Unsupported`, never wrong code.
use crate::asm::{AsmError, Assembler, Label};
use crate::func::{Flags, Function};
use crate::op::{Imm, Op};
use crate::NEAR;
use boa_ast::declaration::{Binding, LexicalDeclaration, Variable};
use boa_ast::expression::access::{PrivatePropertyAccess, PropertyAccess, PropertyAccessField, SimplePropertyAccess};
use boa_ast::expression::literal::{ArrayLiteral, LiteralKind, ObjectLiteral, PropertyDefinition, TemplateElement};
use boa_ast::expression::operator::assign::{AssignOp, AssignTarget};
use boa_ast::expression::operator::binary::{ArithmeticOp, BinaryOp, BitwiseOp, LogicalOp, RelationalOp};
use boa_ast::expression::operator::unary::UnaryOp;
use boa_ast::expression::operator::update::{UpdateOp, UpdateTarget};
use boa_ast::expression::operator::{Assign, Binary, Update};
use boa_ast::expression::{Call, Identifier, Optional, OptionalOperationKind};
use boa_ast::function::{
    ClassDeclaration, ClassElement, ClassElementName, ClassExpression, ClassFieldDefinition, FormalParameterList, FunctionBody,
    FunctionDeclaration, FunctionExpression,
};
use boa_ast::pattern::{ArrayPattern, ArrayPatternElement, ObjectPattern, ObjectPatternElement, Pattern};
use boa_ast::property::{MethodDefinitionKind, PropertyName};
use boa_ast::operations::{
    bound_names, contains, lexically_declared_names, var_declared_names, var_scoped_declarations, ContainsSymbol, VarScopedDeclaration,
};
use boa_ast::scope::{FunctionScopes, Scope};
use boa_ast::statement::iteration::{ForInLoop, ForLoopInitializer, ForOfLoop, IterableLoopInitializer};
use boa_ast::statement::{Block, ForLoop, LabelledItem, Switch, Try};
use boa_ast::{Declaration, Expression, Spanned, Statement, StatementList, StatementListItem};
use boa_interner::{Interner, Sym};
use boa_parser::{Parser, Source};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// The program is not JavaScript: a `SyntaxError` with this message.
    Syntax(String),
    /// The program uses something the compiler does not have yet.
    Unsupported(&'static str),
    /// The source nests deeper than the stack budget allows: a `RangeError`, as V8 answers.
    TooDeep,
    /// One function needs more registers, constants or feedback slots than the format has.
    TooLarge,
}

type R<T = ()> = Result<T, CompileError>;

fn unsupported<T>(what: &'static str) -> R<T> {
    Err(CompileError::Unsupported(what))
}

/// Compiles `source` as an indirect `eval` would run it: `var` and functions are global, `let` and `const` are the
/// program's own. The parser may use `stack` bytes of the thread's stack; leave the compiler, which recurses over the
/// same tree, as much again.
pub fn compile(source: &str, stack: usize) -> R<Rc<Function>> {
    let syntax = |e: String| CompileError::Syntax(e);
    let mut interner = Interner::new();
    let mut parser = Parser::new(Source::from_bytes(source));
    parser.set_stack_budget(stack);
    let (mut script, _) = parser
        .parse_script_unanalyzed(&mut interner)
        .map_err(|e| if e.is_stack_overflow() { CompileError::TooDeep } else { syntax(e.to_string()) })?;
    // No identifier can be spelt this way, so these names are free for bindings of the compiler's own.
    let own = Own {
        new_target: interner.get_or_intern("%new.target"),
        fields: interner.get_or_intern("%fields"),
        keys: interner.get_or_intern("%keys"),
        this: interner.get_or_intern("%this"),
        class: interner.get_or_intern("%class"),
        home: interner.get_or_intern("%home"),
        methods: interner.get_or_intern("%methods"),
    };
    let global = Scope::new_global();
    let lexical = Scope::new(global.clone(), script.strict());
    let strict = script.strict();
    let vars = if strict { &lexical } else { &global };
    script.analyze_scope_eval(strict, vars, &lexical, &[], &interner).map_err(syntax)?;
    let unit = Unit { interner: &interner, own };
    let mut chain = Vec::new();
    unit.function(&mut chain, String::new(), Flags { strict, ..Flags::default() }, 0, 0, |f| {
        f.enter(&[&lexical], |f, s| {
            if strict {
                s.extend(var_declared_names(&script).into_iter().map(|n| Decl { name: n, kind: Kind::Var, value: None }));
            }
            f.lexical_decls(script.statements(), s);
        })?;
        // The global object gets the functions first and then the `var`s, each in the order written: a program can
        // list them.
        let functions = last_functions(var_scoped_declarations(&script))?;
        for d in &functions {
            let r = f.temp()?;
            f.closure_of(d, r)?;
            if strict {
                f.initialise(d.name().sym(), r)?;
            } else {
                let name = f.name(d.name().sym())?;
                f.asm.emit(Op::DeclareFunction { name, a: r });
            }
            f.free(r);
        }
        if !strict {
            let mut seen: HashSet<Sym> = functions.iter().map(|d| d.name().sym()).collect();
            for d in var_scoped_declarations(&script) {
                let VarScopedDeclaration::VariableDeclaration(d) = d else { continue };
                for name in bound_names(&d) {
                    if seen.insert(name) {
                        let name = f.name(name)?;
                        f.asm.emit(Op::DeclareVar { name });
                    }
                }
            }
        }
        f.statements(script.statements())
    })
}

/// The functions to create on entry: for each name, the last declaration.
fn last_functions(declarations: Vec<VarScopedDeclaration>) -> R<Vec<FunctionDeclaration>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for d in declarations.into_iter().rev() {
        match d {
            VarScopedDeclaration::VariableDeclaration(_) => {}
            VarScopedDeclaration::FunctionDeclaration(f) => {
                if seen.insert(f.name().sym()) {
                    out.push(f);
                }
            }
            VarScopedDeclaration::GeneratorDeclaration(_) => return unsupported("generator"),
            _ => return unsupported("async function"),
        }
    }
    out.reverse();
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Parameters, `var`s and functions: never uninitialised.
    Var,
    Let,
    Const,
    /// A function expression's own name: writing to it does nothing, or throws in strict code.
    SelfName,
    /// A class's private name (`#x`), by its description: kept apart from the variables, which it cannot clash with.
    Private,
}

#[derive(Clone, Copy)]
enum Place {
    Near(u8),
    Far(u16),
    /// A slot in the scope's environment.
    Slot(u16),
}

#[derive(Clone, Copy)]
struct Bound {
    kind: Kind,
    place: Place,
    /// Compilation has passed the declaration, so code after it in this function need not check for the hole.
    ready: bool,
}

/// A binding a scope is about to get. `value` is a register that already holds it.
struct Decl {
    name: Sym,
    kind: Kind,
    value: Option<u8>,
}

struct ScopeRec {
    function: usize,
    /// The register with this scope's environment, if any binding is captured.
    env: Option<u8>,
    names: HashMap<Sym, Bound>,
    /// The slots in this scope's environment of the private names a class declares here.
    private: HashMap<Sym, u16>,
    id: usize,
}

struct Target {
    labels: Vec<Sym>,
    /// A loop or `switch`: `break` without a label stops here.
    plain: bool,
    on_break: Label,
    on_continue: Option<Label>,
    /// A `try` with a `finally`: everything that leaves it runs that first.
    finally: Option<Finally>,
}

/// How control leaves a `try` other than by its end or an exception.
#[derive(Clone, Copy, PartialEq)]
enum Exit {
    /// With the value in the `finally`'s value register.
    Return,
    /// To a label of the target at this index.
    To(Label, usize),
}

struct Finally {
    /// Why the block is running: 0 the `try` ended, 1 it threw, 2 and up an index in `exits`.
    why: u8,
    /// The exception or the return value.
    value: u8,
    start: Label,
    exits: Vec<Exit>,
}

/// Names for what the compiler binds itself. Such a binding is kept in an environment, so that a function inside
/// finds it as it finds any variable.
#[derive(Clone, Copy)]
struct Own {
    /// `new.target`, in a function that reads it: an arrow function inside reads the same one.
    new_target: Sym,
    /// In a class: the function that gives a new object the class's fields.
    fields: Sym,
    /// In a class: an array of the computed keys of its fields, which are worked out once, when the class is made.
    keys: Sym,
    /// In the constructor of a class that extends: `this`, the hole until `super(...)` returns.
    this: Sym,
    /// In a class: its constructor, where `super` in a static member starts and whose prototype `super(...)` calls.
    class: Sym,
    /// In a class: its prototype object, where `super` in the other members starts.
    home: Sym,
    /// In a class: an array of its private methods and accessors, made once, which each new object is given.
    methods: Sym,
}

impl Own {
    fn has(&self, name: Sym) -> bool {
        [self.new_target, self.fields, self.keys, self.this, self.class, self.home, self.methods].contains(&name)
    }
}

/// Where `super.name` starts from.
#[derive(Clone, Copy, Default, PartialEq)]
enum Home {
    /// Not in a class's member.
    #[default]
    None,
    Prototype,
    Class,
}

/// What a class's member knows of its class. An arrow function inside it knows the same.
#[derive(Clone, Copy, Default)]
struct Context {
    home: Home,
    /// In the constructor of a class that extends: `this` is a binding, and `super(...)` may be called.
    bound_this: bool,
    /// That class has fields, which `super(...)` gives the object it returns.
    fields: bool,
}

struct Unit<'a> {
    interner: &'a Interner,
    own: Own,
}

/// A class declaration or expression.
struct ClassParts<'c> {
    name: Option<Sym>,
    /// The scope of the name's binding inside the class, when it has one.
    name_scope: Option<&'c Scope>,
    heritage: Option<&'c Expression>,
    constructor: Option<&'c FunctionExpression>,
    elements: &'c [ClassElement],
}

impl<'c> From<&'c ClassDeclaration> for ClassParts<'c> {
    fn from(c: &'c ClassDeclaration) -> Self {
        ClassParts { name: Some(c.name().sym()), name_scope: Some(c.name_scope()), heritage: c.super_ref(), constructor: c.constructor(), elements: c.elements() }
    }
}

impl<'c> From<&'c ClassExpression> for ClassParts<'c> {
    fn from(c: &'c ClassExpression) -> Self {
        // An anonymous class may have been given the name of what it is assigned to; that is no binding.
        ClassParts { name: c.name().map(|n| n.sym()), name_scope: c.name_scope(), heritage: c.super_ref(), constructor: c.constructor(), elements: c.elements() }
    }
}

/// What one attempt at a function learned for the next.
struct Attempt {
    /// Bindings something reads before their declaration, by scope number and name: they start as the hole.
    holes: HashSet<(usize, Sym)>,
    /// Use compare-and-branch.
    fuse: bool,
    /// Nested functions, in order. They do not depend on what changes between attempts.
    nested: Vec<Rc<Function>>,
}

struct Body<'a, 'b> {
    unit: &'a Unit<'a>,
    asm: Assembler,
    chain: &'b mut Vec<ScopeRec>,
    depth: usize,
    flags: Flags,
    try_: Attempt,
    retry: bool,
    next_nested: usize,
    next_scope: usize,
    /// Registers in use are `0..top`.
    top: usize,
    near: usize,
    far: u16,
    targets: Vec<Target>,
    /// Labels waiting for the statement they are on.
    labels: Vec<Sym>,
    /// Parameters whose defaults have not run yet.
    pending: HashSet<Sym>,
    /// Inside a `switch`, where compiling past a declaration does not mean running it.
    jumped_over: bool,
    /// `this` is read here or in an arrow function inside.
    uses_this: bool,
    /// A class's constructor, which starts by giving the new object the class's fields.
    fields_first: bool,
    ctx: Context,
    /// The constructor of a class that extends, itself: what it returns is checked.
    derived: bool,
}

/// How the names of a pattern take their values: as an assignment does, or as their declaration.
#[derive(Clone, Copy, PartialEq)]
enum Bind {
    Assign,
    Init,
}

/// A property of an object: both in registers, or the name a constant.
#[derive(Clone, Copy)]
enum Ref {
    Named(u8, u16),
    Keyed(u8, u8),
    /// An object and a private name.
    Private(u8, u8),
}

/// Locals past this many registers go to far registers, so expressions keep room.
const LOCAL_LIMIT: usize = 192;

impl From<AsmError> for CompileError {
    fn from(_: AsmError) -> Self {
        CompileError::TooLarge
    }
}

impl<'a> Unit<'a> {
    fn function(
        &'a self, chain: &mut Vec<ScopeRec>, name: String, flags: Flags, params: u8, length: u32,
        body: impl for<'b> Fn(&mut Body<'a, 'b>) -> R,
    ) -> R<Rc<Function>> {
        let mut attempt = Attempt { holes: HashSet::new(), fuse: true, nested: Vec::new() };
        let (scopes, depth) = (chain.len(), chain.last().map_or(0, |s| s.function + 1));
        loop {
            let mut f = Body {
                unit: self, asm: Assembler::new(), chain: &mut *chain, depth, flags, try_: attempt, retry: false, next_nested: 0, next_scope: 0,
                top: usize::from(params) + 2, near: usize::from(params) + 2, far: 0, targets: Vec::new(), labels: Vec::new(),
                pending: HashSet::new(), jumped_over: false, uses_this: false, fields_first: false,
                ctx: Context::default(), derived: false,
            };
            let done = body(&mut f);
            f.asm.emit(Op::ReturnUndefined {});
            let Body { asm, near, far, try_, retry, uses_this, flags: set, .. } = f;
            let flags = Flags { this: uses_this, arguments: set.arguments, mapped: set.mapped, new_target: set.new_target, rest: set.rest, ..flags };
            chain.truncate(scopes);
            attempt = try_;
            done?;
            if retry {
                continue;
            }
            match asm.finish() {
                Err(AsmError::JumpTooFar) if attempt.fuse => attempt.fuse = false,
                Err(e) => return Err(e.into()),
                Ok(f) => {
                    let length = u16::try_from(length).unwrap_or(u16::MAX);
                    return Ok(Rc::new(Function { name, params, length, flags, near: near as u16, far, ..f }));
                }
            }
        }
    }

    fn text(&self, name: Sym) -> String {
        String::from_utf16_lossy(self.interner.resolve_expect(name).utf16())
    }
}

/// Whether evaluating `e` can assign to a local. Calls cannot reach a register, so only syntax counts.
fn may_assign(e: &Expression) -> bool {
    match e {
        Expression::Literal(_) | Expression::Identifier(_) | Expression::This(_) => false,
        Expression::FunctionExpression(_) | Expression::ArrowFunction(_) => false,
        Expression::Parenthesized(p) => may_assign(p.expression()),
        Expression::Unary(u) => may_assign(u.target()),
        Expression::Binary(b) => may_assign(b.lhs()) || may_assign(b.rhs()),
        Expression::Call(c) => may_assign(c.function()) || c.args().iter().any(may_assign),
        Expression::New(n) => may_assign(n.constructor()) || n.arguments().iter().any(may_assign),
        Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
            may_assign(p.target()) || matches!(p.field(), PropertyAccessField::Expr(e) if may_assign(e))
        }
        _ => true,
    }
}

/// Whether [`Body::expr_to`] writes the destination only once, last: then it may be a variable the expression reads.
fn writes_last(e: &Expression) -> bool {
    match e {
        Expression::Literal(_) | Expression::Identifier(_) | Expression::Call(_) | Expression::Unary(_) => true,
        Expression::FunctionExpression(_) | Expression::ArrowFunction(_) | Expression::New(_) | Expression::This(_) => true,
        Expression::PropertyAccess(PropertyAccess::Simple(_)) => true,
        Expression::Parenthesized(p) => writes_last(p.expression()),
        Expression::Binary(b) => !matches!(b.op(), BinaryOp::Logical(_) | BinaryOp::Comma),
        _ => false,
    }
}

/// A function with no name of its own, which takes the name of what it is given to (`IsAnonymousFunctionDefinition`).
/// Where that name is written in the source the parser has already given it; this is for a key that is computed.
fn nameless_function(e: &Expression) -> bool {
    match e {
        Expression::FunctionExpression(f) => !f.has_binding_identifier(),
        Expression::ArrowFunction(_) => true,
        Expression::Parenthesized(p) => nameless_function(p.expression()),
        _ => false,
    }
}

/// Whether `e` runs the same in strict code as outside it: nothing in it assigns or deletes. A function in it is
/// compiled by its own mode.
fn same_when_strict(e: &Expression) -> bool {
    match e {
        Expression::Literal(_) | Expression::Identifier(_) | Expression::This(_) => true,
        Expression::FunctionExpression(_) | Expression::ArrowFunction(_) | Expression::ClassExpression(_) => true,
        Expression::Parenthesized(p) => same_when_strict(p.expression()),
        Expression::Conditional(c) => same_when_strict(c.condition()) && same_when_strict(c.if_true()) && same_when_strict(c.if_false()),
        Expression::ObjectLiteral(o) => o.properties().iter().all(|p| match p {
            PropertyDefinition::IdentifierReference(_) | PropertyDefinition::MethodDefinition(_) => true,
            PropertyDefinition::Property(PropertyName::Literal(_), e) => same_when_strict(e),
            PropertyDefinition::Property(PropertyName::Computed(k), e) => same_when_strict(k) && same_when_strict(e),
            _ => false,
        }),
        Expression::Unary(u) => u.op() != UnaryOp::Delete && same_when_strict(u.target()),
        Expression::Binary(b) => same_when_strict(b.lhs()) && same_when_strict(b.rhs()),
        Expression::Call(c) => same_when_strict(c.function()) && c.args().iter().all(same_when_strict),
        Expression::New(n) => same_when_strict(n.constructor()) && n.arguments().iter().all(same_when_strict),
        Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
            same_when_strict(p.target()) && !matches!(p.field(), PropertyAccessField::Expr(e) if !same_when_strict(e))
        }
        _ => false,
    }
}

fn small_int(e: &Expression) -> Option<i8> {
    match e {
        Expression::Literal(l) => match l.kind() {
            LiteralKind::Int(i) => i8::try_from(*i).ok(),
            _ => None,
        },
        Expression::Parenthesized(p) => small_int(p.expression()),
        _ => None,
    }
}

impl<'a> Body<'a, '_> {
    // ---- registers ----

    fn temp(&mut self) -> R<u8> {
        let r = u8::try_from(self.top).map_err(|_| CompileError::TooLarge)?;
        self.top += 1;
        self.near = self.near.max(self.top);
        debug_assert!(self.near <= NEAR);
        Ok(r)
    }

    /// Frees `r` and every register taken after it.
    fn free(&mut self, r: u8) {
        self.top = self.top.min(usize::from(r));
    }

    fn name(&mut self, name: Sym) -> R<u16> {
        Ok(self.asm.string(self.unit.interner.resolve_expect(name).utf16())?)
    }

    fn undefined(&mut self, d: u8) {
        self.asm.emit(Op::LoadImm { d, v: Imm::Undefined });
    }

    // ---- scopes ----

    /// The register whose environment a new closure or environment is inside.
    fn env(&self) -> u8 {
        let own = self.chain.iter().rev().take_while(|s| s.function == self.depth);
        own.filter_map(|s| s.env).next().unwrap_or(0)
    }

    /// Opens a scope. `analysed` are the parser's scopes for it: a name is captured if the first that has it says so.
    fn enter(&mut self, analysed: &[&Scope], declare: impl FnOnce(&mut Self, &mut Vec<Decl>)) -> R {
        let mut decls = Vec::new();
        declare(self, &mut decls);
        let (interner, own) = (self.unit.interner, self.unit.own);
        // The parser's scopes say which names a function inside uses. They know nothing of the compiler's own
        // bindings, which are kept in the environment in case a function inside reads them.
        let captured = |name: Sym| {
            own.has(name) || {
                let name = interner.resolve_expect(name).utf16().into();
                analysed.iter().find_map(|s| s.get_binding_reference(&name)).is_some_and(|b| !b.local())
            }
        };
        let mut names: HashMap<Sym, Bound> = HashMap::new();
        let mut slots = 0u16;
        let mut start: Vec<(&Decl, bool)> = Vec::new();
        let mut private: HashMap<Sym, u16> = HashMap::new();
        for d in &decls {
            if d.kind == Kind::Private {
                if let std::collections::hash_map::Entry::Vacant(e) = private.entry(d.name) {
                    slots = slots.checked_add(1).ok_or(CompileError::TooLarge)?;
                    e.insert(slots - 1);
                }
                continue;
            }
            // A later declaration of a name wins (`function (a, a)`), but `var a` for a parameter is the parameter.
            if d.value.is_none() && names.contains_key(&d.name) {
                continue;
            }
            // A register nothing has used yet is `undefined`: the frame starts that way.
            let mut clean = false;
            let place = if captured(d.name) {
                if let Some(Bound { place: Place::Slot(slot), .. }) = names.get(&d.name) {
                    Place::Slot(*slot)
                } else {
                    slots = slots.checked_add(1).ok_or(CompileError::TooLarge)?;
                    Place::Slot(slots - 1)
                }
            } else if let Some(r) = d.value {
                Place::Near(r)
            } else if self.top < LOCAL_LIMIT {
                clean = self.top >= self.near;
                Place::Near(self.temp()?)
            } else {
                clean = true;
                self.far = self.far.checked_add(1).ok_or(CompileError::TooLarge)?;
                Place::Far(self.far - 1)
            };
            names.insert(d.name, Bound { kind: d.kind, place, ready: false });
            start.push((d, clean));
        }
        let id = self.next_scope;
        self.next_scope += 1;
        let env = if slots > 0 {
            let outer = self.env();
            let d = self.temp()?;
            self.asm.emit(Op::NewEnv { d, outer, n: slots });
            Some(d)
        } else {
            None
        };
        for (d, clean) in start {
            let b = names[&d.name];
            if let Some(value) = d.value {
                if matches!(b.place, Place::Slot(_)) {
                    self.put(env, b.place, value);
                }
                continue;
            }
            // A new environment's slots start as the hole. Registers do only for a binding that needs it.
            let slot = matches!(b.place, Place::Slot(_));
            let v = if b.kind == Kind::Var { Imm::Undefined } else { Imm::Hole };
            let wanted = if b.kind == Kind::Var { slot || !clean } else { !slot && self.try_.holes.contains(&(id, d.name)) };
            if let (true, Place::Near(d)) = (wanted, b.place) {
                self.asm.emit(Op::LoadImm { d, v });
            } else if wanted {
                let r = self.temp()?;
                self.asm.emit(Op::LoadImm { d: r, v });
                self.put(env, b.place, r);
                self.free(r);
            }
        }
        self.chain.push(ScopeRec { function: self.depth, env, names, private, id });
        Ok(())
    }

    fn leave(&mut self) {
        self.chain.pop();
    }

    fn put(&mut self, env: Option<u8>, place: Place, a: u8) {
        match place {
            Place::Near(d) if d == a => {}
            Place::Near(d) => self.asm.emit(Op::Move { d, a }),
            Place::Far(r) => self.asm.emit(Op::StoreFar { r, a }),
            Place::Slot(slot) => self.asm.emit(Op::StoreEnv { env: env.unwrap_or(0), depth: 0, slot, a }),
        }
    }

    /// The scope index and binding of `name`; `None` for a global.
    fn find(&self, name: Sym) -> Option<(usize, Bound)> {
        self.chain.iter().enumerate().rev().find_map(|(i, s)| s.names.get(&name).map(|b| (i, *b)))
    }

    /// The private name `#name` of the nearest class that declares it, into `d`.
    fn private_name(&mut self, name: Sym, d: u8) -> R {
        let found = self.chain.iter().enumerate().rev().find_map(|(i, s)| s.private.get(&name).map(|slot| (i, *slot)));
        let Some((i, slot)) = found else { return unsupported("private name") };
        self.get(i, Place::Slot(slot), d)
    }

    /// `#name` as a string in `d`: what a function or class with no name of its own is named after.
    fn private_text(&mut self, name: Sym, d: u8) -> R {
        let text = self.unit.text(name);
        let text = if text.starts_with('#') { text } else { format!("#{text}") };
        let k = self.asm.string(&text.encode_utf16().collect::<Vec<u16>>())?;
        self.asm.emit(Op::LoadConst { d, k });
        Ok(())
    }

    /// The register and depth that reach scope `i`'s environment from here.
    fn reach(&self, i: usize) -> R<(u8, u8)> {
        let s = &self.chain[i];
        if s.function == self.depth {
            return Ok((s.env.unwrap_or(0), 0));
        }
        let between = self.chain[i + 1..].iter().filter(|s| s.function != self.depth && s.env.is_some()).count();
        Ok((0, u8::try_from(between).map_err(|_| CompileError::TooLarge)?))
    }

    /// Whether an access to this binding here can find it uninitialised.
    fn may_be_hole(&mut self, i: usize, name: Sym, b: Bound) -> R<bool> {
        if !matches!(b.kind, Kind::Let | Kind::Const) {
            let early = b.kind == Kind::Var && self.chain[i].function == self.depth && self.pending.contains(&name);
            return if early { unsupported("a parameter used before it is initialised") } else { Ok(false) };
        }
        let s = &self.chain[i];
        if s.function == self.depth && b.ready {
            return Ok(false);
        }
        if !matches!(b.place, Place::Slot(_)) && self.try_.holes.insert((s.id, name)) {
            self.retry = true;
        }
        Ok(true)
    }

    /// The binding's value: its own register, or loaded into a temporary.
    fn read(&mut self, name: Sym, d: Option<u8>) -> R<u8> {
        let Some((i, b)) = self.find(name) else {
            let d = self.or_temp(d)?;
            if self.unit.text(name) == "undefined" {
                self.undefined(d);
            } else {
                let (name, fb) = (self.name(name)?, self.asm.feedback()?);
                self.asm.emit(Op::LoadGlobal { d, name, fb });
            }
            return Ok(d);
        };
        let check = self.may_be_hole(i, name, b)?;
        // A hole is checked before it can reach a variable.
        let r = match b.place {
            Place::Near(r) => r,
            place => {
                let d = if check { self.temp()? } else { self.or_temp(d)? };
                self.get(i, place, d)?;
                d
            }
        };
        if check {
            let name = self.name(name)?;
            self.asm.emit(Op::CheckHole { a: r, name });
        }
        match d {
            Some(d) if d != r => {
                self.asm.emit(Op::Move { d, a: r });
                if !matches!(b.place, Place::Near(_)) {
                    self.free(r);
                }
                Ok(d)
            }
            _ => Ok(r),
        }
    }

    fn get(&mut self, i: usize, place: Place, d: u8) -> R {
        match place {
            Place::Near(a) => self.asm.emit(Op::Move { d, a }),
            Place::Far(r) => self.asm.emit(Op::LoadFar { d, r }),
            Place::Slot(slot) => {
                let (env, depth) = self.reach(i)?;
                self.asm.emit(Op::LoadEnv { d, env, depth, slot });
            }
        }
        Ok(())
    }

    fn or_temp(&mut self, d: Option<u8>) -> R<u8> {
        d.map_or_else(|| self.temp(), Ok)
    }

    /// Assigns register `a` to `name`.
    fn write(&mut self, name: Sym, a: u8) -> R {
        let Some((i, b)) = self.find(name) else {
            let (name, fb) = (self.name(name)?, self.asm.feedback()?);
            self.asm.emit(if self.flags.strict { Op::StoreGlobalStrict { name, a, fb } } else { Op::StoreGlobal { name, a, fb } });
            return Ok(());
        };
        if self.may_be_hole(i, name, b)? {
            let r = self.temp()?;
            self.get(i, b.place, r)?;
            let name = self.name(name)?;
            self.asm.emit(Op::CheckHole { a: r, name });
            self.free(r);
        }
        match b.kind {
            Kind::SelfName if !self.flags.strict => return Ok(()),
            Kind::SelfName | Kind::Const => {
                let name = self.name(name)?;
                self.asm.emit(Op::ThrowConst { name });
                return Ok(());
            }
            Kind::Var | Kind::Let | Kind::Private => {}
        }
        match b.place {
            Place::Slot(slot) => {
                let (env, depth) = self.reach(i)?;
                self.asm.emit(Op::StoreEnv { env, depth, slot, a });
            }
            place => self.put(None, place, a),
        }
        Ok(())
    }

    /// Runs `name`'s declaration: stores `a` without a check, and code from here on may skip its own.
    fn initialise(&mut self, name: Sym, a: u8) -> R {
        let Some((i, b)) = self.find(name) else { return self.write(name, a) };
        let env = self.chain[i].env;
        self.put(env, b.place, a);
        self.ready(name);
        Ok(())
    }

    fn ready(&mut self, name: Sym) {
        if let Some(b) = self.chain.iter_mut().rev().find_map(|s| s.names.get_mut(&name)) {
            b.ready = !self.jumped_over;
        }
    }

    /// The names a statement list declares with `let`, `const` or, in a block, as functions.
    fn lexical_decls(&self, list: &StatementList, out: &mut Vec<Decl>) {
        for item in list.statements() {
            let StatementListItem::Declaration(d) = item else { continue };
            match &**d {
                Declaration::Lexical(d) => {
                    let kind = if d.is_const() { Kind::Const } else { Kind::Let };
                    out.extend(bound_names(d).into_iter().map(|name| Decl { name, kind, value: None }));
                }
                Declaration::ClassDeclaration(c) => out.push(Decl { name: c.name().sym(), kind: Kind::Let, value: None }),
                _ => {}
            }
        }
    }

    // ---- functions ----

    fn closure_of(&mut self, d: &FunctionDeclaration, r: u8) -> R {
        if d.contains_direct_eval() {
            return unsupported("direct eval");
        }
        self.closure(Some(d.name().sym()), "", false, false, false, d.parameters(), d.body(), d.scopes(), None, r)
    }

    /// `prefix` goes before the name: `get ` or `set ` for an accessor.
    #[allow(clippy::too_many_arguments)]
    fn closure(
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
    fn function_in(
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
    fn nest(&mut self, make: impl FnOnce(&'a Unit<'a>, &mut Vec<ScopeRec>) -> R<Rc<Function>>) -> R<u16> {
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

    // ---- classes ----

    /// Evaluates a class into `d`. `given` is a register with the key that a class with no name is named after.
    fn class(&mut self, c: &ClassParts, given: Option<u8>, d: u8) -> R {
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
        let flags = Flags { strict: true, class: true, derived, ..Flags::default() };
        let in_constructor = Context { home: Home::Prototype, bound_this: derived, fields: has_fields };
        let name = c.name;
        let constructor = match c.constructor {
            Some(k) if k.contains_direct_eval() => return unsupported("direct eval"),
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
            })?,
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
            })?,
        };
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
        // Then the static fields and blocks, with the class as `this`. Each is a function of its own.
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
                            // The key is its argument: a function or class with no name is named after it.
                            let value = self.nest(|unit, chain| {
                                unit.function(chain, String::new(), method, 1, 0, |b| {
                                    b.ctx = Context { home: Home::Class, ..Context::default() };
                                    let t = b.temp()?;
                                    b.no_new_target(contains(init, ContainsSymbol::NewTarget))?;
                                    b.named_value(init, 2, t)?;
                                    b.asm.emit(Op::Return { a: t });
                                    Ok(())
                                })
                            })?;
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
                            let value = self.nest(|unit, chain| {
                                unit.function(chain, String::new(), method, 1, 0, |b| {
                                    b.ctx = Context { home: Home::Class, ..Context::default() };
                                    let t = b.temp()?;
                                    b.no_new_target(contains(init, ContainsSymbol::NewTarget))?;
                                    b.named_value(init, 2, t)?;
                                    b.asm.emit(Op::Return { a: t });
                                    Ok(())
                                })
                            })?;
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
        self.asm.emit(Op::Move { d, a: f });
        self.leave();
        self.top = top;
        self.flags.strict = outer_strict;
        Ok(())
    }

    /// The body of the function that gives a new object, its `this`, a class's fields.
    /// `given` are the class's private methods and accessors, as its `%methods` array holds them.
    fn fields(&mut self, elements: &[ClassElement], given: &[(Sym, bool)]) -> R {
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
    fn run_fields(&mut self, object: u8) -> R {
        let Some((i, b)) = self.find(self.unit.own.fields) else { return unsupported("class") };
        let (w, this) = (self.temp()?, self.temp()?);
        self.get(i, b.place, w)?;
        self.asm.emit(Op::Move { d: this, a: object });
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d: w, w, argc: 0, fb });
        self.free(w);
        Ok(())
    }

    /// `this` into `d`. In the constructor of a class that extends it is a binding, which `super(...)` fills.
    fn this_to(&mut self, d: u8) -> R {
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
    fn return_(&mut self, a: Option<u8>) -> R {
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
    fn parent_constructor(&mut self, d: u8) -> R {
        let Some((i, b)) = self.find(self.unit.own.class) else { return unsupported("super") };
        self.get(i, b.place, d)?;
        self.asm.emit(Op::ProtoOf { d, a: d });
        Ok(())
    }

    /// What follows `super(...)`: the object in register `a` is `this` from here on, and gets the class's fields.
    fn bind_this(&mut self, a: u8) -> R {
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
    fn super_call(&mut self, args: &[Expression], d: u8) -> R {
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
    fn super_reference(&mut self, field: &PropertyAccessField) -> R<(u8, u8, u8)> {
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
    fn no_new_target(&mut self, read: bool) -> R {
        let name = self.unit.own.new_target;
        if read {
            self.enter(&[], |_, s| s.push(Decl { name, kind: Kind::Var, value: None }))?;
        }
        Ok(())
    }

    /// Evaluates `e`, a value given to the key in register `k`: a function or class with no name of its own takes
    /// the key as its name.
    fn named_value(&mut self, e: &Expression, k: u8, d: u8) -> R {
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

    fn body(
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

    // ---- statements ----

    fn statements(&mut self, list: &StatementList) -> R {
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

    fn lexical(&mut self, d: &LexicalDeclaration) -> R {
        if matches!(d, LexicalDeclaration::Using(_) | LexicalDeclaration::AwaitUsing(_)) {
            return unsupported("using");
        }
        self.variables(d.variable_list().as_ref(), true)
    }

    fn variables(&mut self, list: &[Variable], lexical: bool) -> R {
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

    fn block(&mut self, b: &Block) -> R {
        self.scoped(b.statement_list(), b.scope())
    }

    fn scoped(&mut self, list: &StatementList, scope: Option<&Scope>) -> R {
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

    fn statement(&mut self, s: &Statement) -> R {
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
    fn labelled(&mut self, labels: Vec<Sym>, body: impl FnOnce(&mut Self) -> R) -> R {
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
    fn looped(&mut self, labels: Vec<Sym>, body: impl FnOnce(&mut Self, Label, Label, Label) -> R) -> R {
        let (top, end, next) = (self.asm.label(), self.asm.label(), self.asm.label());
        self.targets.push(Target { labels, plain: true, on_break: end, on_continue: Some(next), finally: None });
        body(self, top, end, next)?;
        self.targets.pop();
        self.asm.jump(Op::Loop { to: 0 }, top);
        self.asm.bind(end);
        Ok(())
    }

    fn for_loop(&mut self, labels: Vec<Sym>, s: &ForLoop) -> R {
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

    fn for_in(&mut self, labels: Vec<Sym>, s: &ForInLoop) -> R {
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
    fn for_of(&mut self, labels: Vec<Sym>, s: &ForOfLoop) -> R {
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

    fn switch(&mut self, labels: Vec<Sym>, s: &Switch) -> R {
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
    fn exit(&mut self, exit: Exit) {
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

    fn try_statement(&mut self, t: &Try) -> R {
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

    fn try_catch(&mut self, t: &Try) -> R {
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

    // ---- expressions ----

    /// The value of `e`: a variable's own register, or a new temporary.
    fn expr(&mut self, e: &Expression) -> R<u8> {
        match e {
            Expression::Parenthesized(p) => self.expr(p.expression()),
            Expression::Identifier(id) => self.read(id.sym(), None),
            _ => {
                let d = self.temp()?;
                self.expr_to(e, d)?;
                Ok(d)
            }
        }
    }

    /// As `expr`, for an operand that must keep its value while `later` is evaluated.
    fn operand(&mut self, e: &Expression, later: &Expression) -> R<u8> {
        let mut inner = e;
        while let Expression::Parenthesized(p) = inner {
            inner = p.expression();
        }
        if matches!(inner, Expression::Identifier(_)) && may_assign(later) {
            let d = self.temp()?;
            self.expr_to(e, d)?;
            return Ok(d);
        }
        self.expr(e)
    }

    /// Evaluates `e` and drops the value.
    fn effect(&mut self, e: &Expression) -> R {
        let top = self.top;
        match e {
            Expression::Parenthesized(p) => self.effect(p.expression())?,
            Expression::Update(u) => {
                self.update(u, None)?;
            }
            Expression::Assign(a) => self.assign(a, None)?,
            Expression::Binary(b) if b.op() == BinaryOp::Comma => {
                self.effect(b.lhs())?;
                self.effect(b.rhs())?;
            }
            _ => {
                self.expr(e)?;
            }
        }
        self.top = top;
        Ok(())
    }

    /// Evaluates `e` into `d`. Unless `writes_last(e)`, `d` may be written early and must not be a variable `e` reads.
    fn expr_to(&mut self, e: &Expression, d: u8) -> R {
        let top = self.top;
        match e {
            Expression::Parenthesized(p) => self.expr_to(p.expression(), d)?,
            Expression::Identifier(id) => {
                self.read(id.sym(), Some(d))?;
            }
            Expression::This(_) => self.this_to(d)?,
            Expression::Literal(l) => self.literal(l.kind(), d)?,
            Expression::FunctionExpression(f) => {
                if f.contains_direct_eval() {
                    return unsupported("direct eval");
                }
                self.closure(f.name().map(Identifier::sym), "", f.has_binding_identifier(), false, false, f.parameters(), f.body(), f.scopes(), f.name_scope(), d)?;
            }
            Expression::ArrowFunction(f) => {
                if f.contains_direct_eval() {
                    return unsupported("direct eval");
                }
                self.closure(f.name().map(Identifier::sym), "", false, true, false, f.parameters(), f.body(), f.scopes(), None, d)?;
            }
            Expression::TemplateLiteral(t) => self.template(t.elements(), d)?,
            Expression::Unary(u) => self.unary(u.op(), u.target(), d)?,
            Expression::Update(u) => {
                self.update(u, Some(d))?;
            }
            Expression::Binary(b) => self.binary(b, d)?,
            Expression::Assign(a) => self.assign(a, Some(d))?,
            Expression::Conditional(c) => {
                let (no, end) = (self.asm.label(), self.asm.label());
                self.branch(c.condition(), no, false)?;
                self.expr_to(c.if_true(), d)?;
                self.asm.jump(Op::Jump { to: 0 }, end);
                self.asm.bind(no);
                self.expr_to(c.if_false(), d)?;
                self.asm.bind(end);
            }
            Expression::Call(c) => self.call(c, d)?,
            Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                let r = self.reference(p, false, false)?;
                self.load(r, d)?;
            }
            Expression::PropertyAccess(PropertyAccess::Super(s)) => {
                let top = self.top;
                let (o, k, this) = self.super_reference(s.field())?;
                self.asm.emit(Op::GetWith { d, o, k, this });
                self.top = top;
            }
            Expression::SuperCall(s) => self.super_call(s.arguments(), d)?,
            Expression::PropertyAccess(PropertyAccess::Private(p)) => {
                let r = self.private_reference(p, false)?;
                self.load(r, d)?;
            }
            Expression::BinaryInPrivate(b) => {
                let o = self.expr(b.rhs())?;
                let k = self.temp()?;
                self.private_name(b.lhs().description(), k)?;
                self.asm.emit(Op::HasPrivate { d, o, k });
            }
            Expression::Optional(o) => self.optional(o, d)?,
            Expression::ArrayLiteral(a) => self.array_literal(a, d)?,
            Expression::ObjectLiteral(o) => self.object_literal(o, d)?,
            Expression::RegExpLiteral(_) => return unsupported("regular expression"),
            Expression::ClassExpression(c) => self.class(&ClassParts::from(&**c), None, d)?,
            Expression::New(n) => {
                let w = self.temp()?;
                self.expr_to(n.constructor(), w)?;
                // The window's `this`, which the call fills in.
                self.temp()?;
                let at = n.call().span().start();
                if Self::spreads(n.arguments()) {
                    let list = self.argument_list(n.arguments())?;
                    self.asm.position(at.line_number(), at.column_number());
                    self.asm.emit(Op::ConstructList { d, f: w, t: w, list });
                } else {
                    let argc = self.arguments(n.arguments())?;
                    self.asm.position(at.line_number(), at.column_number());
                    let fb = self.asm.feedback()?;
                    self.asm.emit(Op::Construct { d, w, argc, fb });
                }
            }
            Expression::NewTarget(_) => {
                // The function's own, or that of the function an arrow function is in.
                let Some((i, b)) = self.find(self.unit.own.new_target) else { return unsupported("new.target") };
                self.get(i, b.place, d)?;
            }
            Expression::GeneratorExpression(_) | Expression::Yield(_) => return unsupported("generator"),
            _ => return unsupported("expression"),
        }
        self.top = top;
        Ok(())
    }

    fn literal(&mut self, l: &LiteralKind, d: u8) -> R {
        let op = match l {
            LiteralKind::Int(i) => Op::LoadInt { d, i: *i },
            LiteralKind::Num(n) => return self.number(*n, d),
            LiteralKind::String(s) => Op::LoadConst { d, k: self.name(*s)? },
            LiteralKind::Bool(b) => Op::LoadImm { d, v: if *b { Imm::True } else { Imm::False } },
            LiteralKind::Null => Op::LoadImm { d, v: Imm::Null },
            LiteralKind::Undefined => Op::LoadImm { d, v: Imm::Undefined },
            LiteralKind::BigInt(_) => return unsupported("bigint"),
        };
        self.asm.emit(op);
        Ok(())
    }

    fn number(&mut self, n: f64, d: u8) -> R {
        let i = n as i32;
        let op = if f64::from(i) == n && !(i == 0 && n.is_sign_negative()) { Op::LoadInt { d, i } } else { Op::LoadConst { d, k: self.asm.double(n)? } };
        self.asm.emit(op);
        Ok(())
    }

    fn template(&mut self, elements: &[TemplateElement], d: u8) -> R {
        let first = matches!(elements.first(), Some(TemplateElement::String(_)));
        if !first {
            let k = self.asm.string(&[])?;
            self.asm.emit(Op::LoadConst { d, k });
        }
        for (i, element) in elements.iter().enumerate() {
            let t = if i == 0 && first { d } else { self.temp()? };
            match element {
                TemplateElement::String(s) => {
                    let k = self.name(*s)?;
                    self.asm.emit(Op::LoadConst { d: t, k });
                }
                TemplateElement::Expr(e) => {
                    self.expr_to(e, t)?;
                    self.asm.emit(Op::ToStr { d: t, a: t });
                }
            }
            if t != d {
                let fb = self.asm.feedback()?;
                self.asm.emit(Op::Add { d, a: d, b: t, fb });
                self.free(t);
            }
        }
        Ok(())
    }

    fn unary(&mut self, op: UnaryOp, e: &Expression, d: u8) -> R {
        match op {
            UnaryOp::Void => {
                self.effect(e)?;
                self.undefined(d);
                return Ok(());
            }
            UnaryOp::Delete => {
                let mut inner = e;
                while let Expression::Parenthesized(p) = inner {
                    inner = p.expression();
                }
                match inner {
                    Expression::PropertyAccess(PropertyAccess::Simple(p)) => match self.reference(p, false, false)? {
                        Ref::Named(o, name) => self.asm.emit(Op::DeleteProp { d, o, name }),
                        Ref::Keyed(o, k) => self.asm.emit(Op::DeleteElem { d, o, k }),
                        Ref::Private(..) => return unsupported("private name"),
                    },
                    Expression::PropertyAccess(_) => return unsupported("class"),
                    Expression::Identifier(_) => return unsupported("delete of a name"),
                    _ => {
                        self.effect(e)?;
                        self.asm.emit(Op::LoadImm { d, v: Imm::True });
                    }
                }
                return Ok(());
            }
            UnaryOp::TypeOf => {
                let mut inner = e;
                while let Expression::Parenthesized(p) = inner {
                    inner = p.expression();
                }
                if let Expression::Identifier(id) = inner {
                    if self.find(id.sym()).is_none() {
                        let (t, name, fb) = (self.temp()?, self.name(id.sym())?, self.asm.feedback()?);
                        self.asm.emit(Op::LoadGlobalOrUndefined { d: t, name, fb });
                        self.asm.emit(Op::TypeOf { d, a: t });
                        return Ok(());
                    }
                }
            }
            UnaryOp::Minus => {
                if let Expression::Literal(l) = e {
                    match l.kind() {
                        LiteralKind::Int(i) => return self.number(-f64::from(*i), d),
                        LiteralKind::Num(n) => return self.number(-n, d),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        let a = self.expr(e)?;
        let op = match op {
            UnaryOp::Minus => Op::Neg { d, a, fb: self.asm.feedback()? },
            UnaryOp::Tilde => Op::BitNot { d, a, fb: self.asm.feedback()? },
            UnaryOp::Plus => Op::ToNumber { d, a },
            UnaryOp::Not => Op::Not { d, a },
            UnaryOp::TypeOf => Op::TypeOf { d, a },
            UnaryOp::Void | UnaryOp::Delete => return unsupported("unary operator"),
        };
        self.asm.emit(op);
        Ok(())
    }

    fn update(&mut self, u: &Update, d: Option<u8>) -> R {
        let up = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::IncrementPre);
        let post = matches!(u.op(), UpdateOp::IncrementPost | UpdateOp::DecrementPost);
        let step = |d, a, fb| if up { Op::Inc { d, a, fb } } else { Op::Dec { d, a, fb } };
        let id = match u.target() {
            UpdateTarget::Identifier(id) => id,
            UpdateTarget::PropertyAccess(p @ (PropertyAccess::Simple(_) | PropertyAccess::Private(_))) => {
                let r = self.reference_of(p, false, true)?;
                let mut a = self.temp()?;
                self.load(r, a)?;
                let fb = self.asm.feedback()?;
                if let (true, Some(d)) = (post, d) {
                    self.asm.emit(Op::ToNumeric { d, a });
                    a = d;
                }
                let t = if let (false, Some(d)) = (post, d) { d } else { self.temp()? };
                self.asm.emit(step(t, a, fb));
                return self.store(r, t);
            }
            UpdateTarget::PropertyAccess(_) => return unsupported("super"),
        };
        let name = id.sym();
        let mut a = self.read(name, None)?;
        let fb = self.asm.feedback()?;
        if let (true, Some(d)) = (post, d) {
            self.asm.emit(Op::ToNumeric { d, a });
            a = d;
        }
        // In place when the variable is a register and nothing can stop the write.
        if let Some((_, Bound { place: Place::Near(r), kind: Kind::Var | Kind::Let, .. })) = self.find(name) {
            self.asm.emit(step(r, a, fb));
            if let (false, Some(d)) = (post, d) {
                self.asm.emit(Op::Move { d, a: r });
            }
            return Ok(());
        }
        let t = if let (false, Some(d)) = (post, d) { d } else { self.temp()? };
        self.asm.emit(step(t, a, fb));
        self.write(name, t)
    }

    fn arithmetic(&mut self, op: BinaryOp, d: u8, a: u8, b: u8) -> R {
        if let BinaryOp::Relational(op @ (RelationalOp::In | RelationalOp::InstanceOf)) = op {
            self.asm.emit(if op == RelationalOp::In { Op::In { d, k: a, o: b } } else { Op::InstanceOf { d, a, b } });
            return Ok(());
        }
        let fb = self.asm.feedback()?;
        self.asm.emit(match op {
            BinaryOp::Arithmetic(op) => match op {
                ArithmeticOp::Add => Op::Add { d, a, b, fb },
                ArithmeticOp::Sub => Op::Sub { d, a, b, fb },
                ArithmeticOp::Mul => Op::Mul { d, a, b, fb },
                ArithmeticOp::Div => Op::Div { d, a, b, fb },
                ArithmeticOp::Mod => Op::Mod { d, a, b, fb },
                ArithmeticOp::Exp => Op::Exp { d, a, b, fb },
            },
            BinaryOp::Bitwise(op) => match op {
                BitwiseOp::And => Op::BitAnd { d, a, b, fb },
                BitwiseOp::Or => Op::BitOr { d, a, b, fb },
                BitwiseOp::Xor => Op::BitXor { d, a, b, fb },
                BitwiseOp::Shl => Op::Shl { d, a, b, fb },
                BitwiseOp::Shr => Op::Shr { d, a, b, fb },
                BitwiseOp::UShr => Op::Ushr { d, a, b, fb },
            },
            BinaryOp::Relational(op) => match op {
                RelationalOp::Equal => Op::Eq { d, a, b, fb },
                RelationalOp::NotEqual => Op::Ne { d, a, b, fb },
                RelationalOp::StrictEqual => Op::StrictEq { d, a, b, fb },
                RelationalOp::StrictNotEqual => Op::StrictNe { d, a, b, fb },
                RelationalOp::LessThan => Op::Lt { d, a, b, fb },
                RelationalOp::LessThanOrEqual => Op::Le { d, a, b, fb },
                RelationalOp::GreaterThan => Op::Gt { d, a, b, fb },
                RelationalOp::GreaterThanOrEqual => Op::Ge { d, a, b, fb },
                RelationalOp::In | RelationalOp::InstanceOf => unreachable!("answered above"),
            },
            BinaryOp::Logical(_) | BinaryOp::Comma => return unsupported("operator"),
        });
        Ok(())
    }

    /// `d = a op rhs`, with a small constant in the instruction when it can be.
    fn arithmetic_with(&mut self, op: BinaryOp, d: u8, a: u8, rhs: &Expression) -> R {
        if let (BinaryOp::Arithmetic(op @ (ArithmeticOp::Add | ArithmeticOp::Sub)), Some(i)) = (op, small_int(rhs)) {
            let fb = self.asm.feedback()?;
            self.asm.emit(if op == ArithmeticOp::Add { Op::AddInt { d, a, i, fb } } else { Op::SubInt { d, a, i, fb } });
            return Ok(());
        }
        let b = self.expr(rhs)?;
        self.arithmetic(op, d, a, b)
    }

    fn binary(&mut self, b: &Binary, d: u8) -> R {
        match b.op() {
            BinaryOp::Comma => {
                self.effect(b.lhs())?;
                self.expr_to(b.rhs(), d)
            }
            BinaryOp::Logical(op) => {
                let end = self.asm.label();
                self.expr_to(b.lhs(), d)?;
                self.short_circuit(op, d, end);
                self.expr_to(b.rhs(), d)?;
                self.asm.bind(end);
                Ok(())
            }
            op => {
                let a = self.operand(b.lhs(), b.rhs())?;
                self.arithmetic_with(op, d, a, b.rhs())
            }
        }
    }

    /// Jumps to `end` when `a` is already the result.
    fn short_circuit(&mut self, op: LogicalOp, a: u8, end: Label) {
        let op = match op {
            LogicalOp::And => Op::JumpFalse { a, to: 0 },
            LogicalOp::Or => Op::JumpTrue { a, to: 0 },
            LogicalOp::Coalesce => Op::JumpNotNullish { a, to: 0 },
        };
        self.asm.jump(op, end);
    }

    fn assign(&mut self, a: &Assign, d: Option<u8>) -> R {
        let name = match a.lhs() {
            AssignTarget::Identifier(id) => id.sym(),
            AssignTarget::Access(p @ (PropertyAccess::Simple(_) | PropertyAccess::Private(_))) => return self.assign_property(p, a, d),
            AssignTarget::Access(PropertyAccess::Super(s)) if a.op() == AssignOp::Assign => {
                let top = self.top;
                let (o, k, this) = self.super_reference(s.field())?;
                let t = self.temp()?;
                self.expr_to(a.rhs(), t)?;
                self.asm.emit(Op::SetWith { o, k, a: t, this });
                if let Some(d) = d {
                    self.asm.emit(Op::Move { d, a: t });
                }
                self.top = top;
                return Ok(());
            }
            AssignTarget::Access(_) => return unsupported("super"),
            AssignTarget::Pattern(p) => {
                // The value is the whole right-hand side, whatever the pattern takes from it.
                let top = self.top;
                let t = self.temp()?;
                self.expr_to(a.rhs(), t)?;
                self.pattern(p, t, Bind::Assign)?;
                if let Some(d) = d {
                    self.asm.emit(Op::Move { d, a: t });
                }
                self.top = top;
                return Ok(());
            }
        };
        let op = match a.op() {
            AssignOp::Assign => {
                // Straight into the variable when nothing can stop or see the write.
                if let (None, Some((_, b @ Bound { place: Place::Near(r), .. }))) = (d, self.find(name)) {
                    let plain = b.kind == Kind::Var || b.kind == Kind::Let && b.ready;
                    if plain && writes_last(a.rhs()) {
                        return self.expr_to(a.rhs(), r);
                    }
                }
                let t = self.or_temp(d)?;
                self.expr_to(a.rhs(), t)?;
                return self.write(name, t);
            }
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                let t = self.or_temp(d)?;
                let end = self.asm.label();
                self.read(name, Some(t))?;
                let op = match a.op() {
                    AssignOp::BoolAnd => LogicalOp::And,
                    AssignOp::BoolOr => LogicalOp::Or,
                    _ => LogicalOp::Coalesce,
                };
                self.short_circuit(op, t, end);
                self.expr_to(a.rhs(), t)?;
                self.write(name, t)?;
                self.asm.bind(end);
                return Ok(());
            }
            op => compound(op),
        };
        let mut old = self.read(name, None)?;
        if may_assign(a.rhs()) && matches!(self.find(name), Some((_, Bound { place: Place::Near(_), .. }))) {
            let t = self.temp()?;
            self.asm.emit(Op::Move { d: t, a: old });
            old = t;
        }
        if let (None, Some((_, Bound { place: Place::Near(r), kind: Kind::Var | Kind::Let, .. }))) = (d, self.find(name)) {
            return self.arithmetic_with(op, r, old, a.rhs());
        }
        let t = self.or_temp(d)?;
        self.arithmetic_with(op, t, old, a.rhs())?;
        self.write(name, t)
    }

    fn call(&mut self, c: &Call, d: u8) -> R {
        let (w, this) = (self.temp()?, self.temp()?);
        let mut function = c.function();
        while let Expression::Parenthesized(p) = function {
            function = p.expression();
        }
        match function {
            Expression::Identifier(id) if self.unit.text(id.sym()) == "eval" => return unsupported("direct eval"),
            // A method: `this` is the object the function was read from.
            Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                self.expr_to(p.target(), this)?;
                self.member(p.field(), this, w)?;
            }
            // `super.m()`: the method is found above the class, and called on `this`.
            Expression::PropertyAccess(PropertyAccess::Super(s)) => {
                let (o, k, receiver) = self.super_reference(s.field())?;
                self.asm.emit(Op::GetWith { d: w, o, k, this: receiver });
                self.asm.emit(Op::Move { d: this, a: receiver });
                self.free(o);
            }
            // `o.#m()`: the method is read before the arguments are worked out.
            Expression::PropertyAccess(PropertyAccess::Private(p)) => {
                self.expr_to(p.target(), this)?;
                let k = self.temp()?;
                self.private_name(p.field().description(), k)?;
                self.asm.emit(Op::GetPrivate { d: w, o: this, k });
                self.free(k);
            }
            Expression::Optional(o) => self.optional_into(o, w, this)?,
            f => {
                self.expr_to(f, w)?;
                self.undefined(this);
            }
        }
        let at = c.span().start();
        if Self::spreads(c.args()) {
            let list = self.argument_list(c.args())?;
            self.asm.position(at.line_number(), at.column_number());
            self.asm.emit(Op::CallList { d, f: w, this, list });
            return Ok(());
        }
        let argc = self.arguments(c.args())?;
        self.asm.position(at.line_number(), at.column_number());
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d, w, argc, fb });
        Ok(())
    }

    /// `d = o.field`, with any register the key needs free again afterwards.
    fn member(&mut self, field: &PropertyAccessField, o: u8, d: u8) -> R {
        let top = self.top;
        let r = match field {
            PropertyAccessField::Const(id) => Ref::Named(o, self.name(id.sym())?),
            PropertyAccessField::Expr(e) => {
                let k = self.temp()?;
                self.expr_to(e, k)?;
                Ref::Keyed(o, k)
            }
        };
        self.load(r, d)?;
        self.top = top;
        Ok(())
    }

    /// Evaluates a call's arguments into the registers after its window's `this`, and returns how many.
    fn arguments(&mut self, args: &[Expression]) -> R<u8> {
        for e in args {
            let r = self.temp()?;
            self.expr_to(e, r)?;
        }
        u8::try_from(args.len()).map_err(|_| CompileError::TooLarge)
    }

    /// Whether one of a call's arguments is `...spread`: then they are passed as an array ([`Self::argument_list`]).
    fn spreads(args: &[Expression]) -> bool {
        args.iter().any(|e| matches!(e, Expression::Spread(_)))
    }

    /// Evaluates a call's arguments into a new array, and returns its register.
    fn argument_list(&mut self, args: &[Expression]) -> R<u8> {
        let list = self.temp()?;
        self.asm.emit(Op::NewArray { d: list });
        for e in args {
            self.element(e, list)?;
        }
        Ok(list)
    }

    /// Appends `e` to the array in `o`: its value, or every value of what it spreads.
    fn element(&mut self, e: &Expression, o: u8) -> R {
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

    // ---- patterns ----

    /// Gives the value in `item` to the head of a `for-in` or `for-of`. `declared`: the `let` or `const` names of
    /// this turn exist, and this is their declaration; before that, it is every other kind of head.
    fn head(&mut self, head: &IterableLoopInitializer, item: u8, declared: bool) -> R {
        use IterableLoopInitializer as Head;
        match (head, declared) {
            (Head::Identifier(id), false) => self.write(id.sym(), item),
            (Head::Var(v), false) => match v.binding() {
                Binding::Identifier(id) => self.write(id.sym(), item),
                Binding::Pattern(p) => self.pattern(p, item, Bind::Assign),
            },
            (Head::Pattern(p), false) => self.pattern(p, item, Bind::Assign),
            (Head::Let(b) | Head::Const(b), true) => match b {
                Binding::Identifier(id) => self.initialise(id.sym(), item),
                Binding::Pattern(p) => self.pattern(p, item, Bind::Init),
            },
            _ => Ok(()),
        }
    }

    fn bind(&mut self, name: Sym, a: u8, how: Bind) -> R {
        match how {
            Bind::Assign => self.write(name, a),
            Bind::Init => self.initialise(name, a),
        }
    }

    /// `v = init` when `v` is `undefined`.
    fn default(&mut self, init: Option<&Expression>, v: u8) -> R {
        let Some(init) = init else { return Ok(()) };
        let given = self.asm.label();
        self.asm.jump(Op::JumpNotUndefined { a: v, to: 0 }, given);
        self.expr_to(init, v)?;
        self.asm.bind(given);
        Ok(())
    }

    /// Takes the value in `value` apart. `value` is a register nothing in the pattern is a name for.
    fn pattern(&mut self, p: &Pattern, value: u8, how: Bind) -> R {
        let top = self.top;
        match p {
            Pattern::Object(o) => self.object_pattern(o, value, how)?,
            Pattern::Array(a) => self.array_pattern(a, value, how)?,
        }
        self.top = top;
        Ok(())
    }

    /// The property of `value` an element of an object pattern reads. Its key is noted for a rest property.
    fn pattern_key(&mut self, name: &PropertyName, value: u8, keys: Option<u8>) -> R<Ref> {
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
    fn object_pattern(&mut self, o: &ObjectPattern, value: u8, how: Bind) -> R {
        use ObjectPatternElement as E;
        self.asm.emit(Op::CheckObject { a: value });
        let keys = if o.has_rest() {
            let r = self.temp()?;
            self.asm.emit(Op::NewArray { d: r });
            r
        } else {
            0
        };
        let noted = o.has_rest().then_some(keys);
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
                    self.asm.emit(Op::CopyRest { d: v, a: value, keys });
                    self.bind(ident.sym(), v, how)?;
                }
                E::AssignmentRestPropertyAccess { access } => {
                    let to = self.reference_of(access, true, false)?;
                    let v = self.temp()?;
                    self.asm.emit(Op::CopyRest { d: v, a: value, keys });
                    self.store(to, v)?;
                }
            }
            self.top = top;
        }
        Ok(())
    }

    /// The iterator is closed when the pattern is done with it before it has finished: at the end, or when a
    /// default, a nested pattern or an assignment throws. What the iterator itself throws finishes it.
    fn array_pattern(&mut self, a: &ArrayPattern, value: u8, how: Bind) -> R {
        use ArrayPatternElement as E;
        let (iterator, next, done, thrown) = (self.temp()?, self.temp()?, self.temp()?, self.temp()?);
        self.asm.emit(Op::GetIterator { d: iterator, n: next, a: value });
        self.asm.emit(Op::LoadImm { d: done, v: Imm::False });
        let (start, stop, handler, rethrow, end) = (self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label(), self.asm.label());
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
        if !a.bindings().is_empty() {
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

    // ---- properties ----

    /// As `expr`, in a register that keeps its value whatever is evaluated next, when `risky` says that could assign.
    fn held(&mut self, e: &Expression, risky: bool) -> R<u8> {
        let mut inner = e;
        while let Expression::Parenthesized(p) = inner {
            inner = p.expression();
        }
        if risky && matches!(inner, Expression::Identifier(_)) {
            let d = self.temp()?;
            self.expr_to(e, d)?;
            return Ok(d);
        }
        self.expr(e)
    }

    /// Evaluates the object and key of a property access. `risky`: something evaluated before it is used may assign
    /// to variables. `twice`: it is read and then written, so its key is converted once here.
    fn reference(&mut self, p: &SimplePropertyAccess, risky: bool, twice: bool) -> R<Ref> {
        match p.field() {
            PropertyAccessField::Const(id) => Ok(Ref::Named(self.held(p.target(), risky)?, self.name(id.sym())?)),
            PropertyAccessField::Expr(e) => {
                let o = self.held(p.target(), risky || may_assign(e))?;
                let mut k = self.held(e, risky)?;
                if twice {
                    let t = self.temp()?;
                    self.asm.emit(Op::CheckObject { a: o });
                    self.asm.emit(Op::ToKey { d: t, a: k });
                    k = t;
                }
                Ok(Ref::Keyed(o, k))
            }
        }
    }

    /// The object and name of `o.#x`.
    fn private_reference(&mut self, p: &PrivatePropertyAccess, risky: bool) -> R<Ref> {
        let o = self.held(p.target(), risky)?;
        let k = self.temp()?;
        self.private_name(p.field().description(), k)?;
        Ok(Ref::Private(o, k))
    }

    /// As [`Body::reference`], for any property but one of `super`.
    fn reference_of(&mut self, p: &PropertyAccess, risky: bool, twice: bool) -> R<Ref> {
        match p {
            PropertyAccess::Simple(p) => self.reference(p, risky, twice),
            PropertyAccess::Private(p) => self.private_reference(p, risky),
            PropertyAccess::Super(_) => unsupported("super"),
        }
    }

    fn load(&mut self, r: Ref, d: u8) -> R {
        let fb = self.asm.feedback()?;
        self.asm.emit(match r {
            Ref::Named(o, name) => Op::GetProp { d, o, name, fb },
            Ref::Keyed(o, k) => Op::GetElem { d, o, k, fb },
            Ref::Private(o, k) => Op::GetPrivate { d, o, k },
        });
        Ok(())
    }

    fn store(&mut self, r: Ref, a: u8) -> R {
        let fb = self.asm.feedback()?;
        self.asm.emit(match r {
            Ref::Named(o, name) => Op::SetProp { o, name, a, fb },
            Ref::Keyed(o, k) => Op::SetElem { o, k, a, fb },
            Ref::Private(o, k) => Op::SetPrivate { o, k, a },
        });
        Ok(())
    }

    fn assign_property(&mut self, p: &PropertyAccess, a: &Assign, d: Option<u8>) -> R {
        let risky = may_assign(a.rhs());
        match a.op() {
            AssignOp::Assign => {
                let r = self.reference_of(p, risky, false)?;
                let t = self.or_temp(d)?;
                self.expr_to(a.rhs(), t)?;
                self.store(r, t)
            }
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                let r = self.reference_of(p, risky, true)?;
                let t = self.or_temp(d)?;
                let end = self.asm.label();
                self.load(r, t)?;
                let op = match a.op() {
                    AssignOp::BoolAnd => LogicalOp::And,
                    AssignOp::BoolOr => LogicalOp::Or,
                    _ => LogicalOp::Coalesce,
                };
                self.short_circuit(op, t, end);
                self.expr_to(a.rhs(), t)?;
                self.store(r, t)?;
                self.asm.bind(end);
                Ok(())
            }
            op => {
                let r = self.reference_of(p, risky, true)?;
                let old = self.temp()?;
                self.load(r, old)?;
                let t = self.or_temp(d)?;
                self.arithmetic_with(compound(op), t, old, a.rhs())?;
                self.store(r, t)
            }
        }
    }

    /// `a?.b`, `a?.[k]` and `a?.()`: `undefined` as soon as a link marked optional finds `undefined` or `null`.
    fn optional(&mut self, o: &Optional, d: u8) -> R {
        // A call window: the value so far, and the object it was read from.
        let (v, this) = (self.temp()?, self.temp()?);
        self.optional_into(o, v, this)?;
        self.asm.emit(Op::Move { d, a: v });
        Ok(())
    }

    /// The chain's value in `v` and, in the register after it, the object that value was read from (`undefined`
    /// when it was not read from one). The two are a call window: a chain that is then called, in parentheses or by
    /// a further chain, is called on that object.
    fn optional_into(&mut self, o: &Optional, v: u8, this: u8) -> R {
        let (short, end) = (self.asm.label(), self.asm.label());
        let mut target = o.target();
        while let Expression::Parenthesized(p) = target {
            target = p.expression();
        }
        match target {
            Expression::PropertyAccess(PropertyAccess::Simple(p)) => {
                self.expr_to(p.target(), this)?;
                self.member(p.field(), this, v)?;
            }
            Expression::PropertyAccess(PropertyAccess::Private(p)) => {
                self.expr_to(p.target(), this)?;
                let k = self.temp()?;
                self.private_name(p.field().description(), k)?;
                self.asm.emit(Op::GetPrivate { d: v, o: this, k });
                self.free(k);
            }
            Expression::PropertyAccess(_) => return unsupported("super"),
            Expression::Optional(inner) => self.optional_into(inner, v, this)?,
            e => {
                self.expr_to(e, v)?;
                self.undefined(this);
            }
        }
        for link in o.chain() {
            if link.shorted() {
                self.asm.jump(Op::JumpNullish { a: v, to: 0 }, short);
            }
            match link.kind() {
                OptionalOperationKind::SimplePropertyAccess { field } => {
                    self.asm.emit(Op::Move { d: this, a: v });
                    self.member(field, this, v)?;
                }
                OptionalOperationKind::PrivatePropertyAccess { field } => {
                    self.asm.emit(Op::Move { d: this, a: v });
                    let k = self.temp()?;
                    self.private_name(field.description(), k)?;
                    self.asm.emit(Op::GetPrivate { d: v, o: this, k });
                    self.free(k);
                }
                OptionalOperationKind::Call { args } => {
                    let top = self.top;
                    let argc = self.arguments(args)?;
                    let fb = self.asm.feedback()?;
                    self.asm.emit(Op::Call { d: v, w: v, argc, fb });
                    self.top = top;
                    self.undefined(this);
                }
            }
        }
        self.asm.jump(Op::Jump { to: 0 }, end);
        self.asm.bind(short);
        // Nothing can be called on `undefined`, so what the next register holds no longer matters.
        self.undefined(v);
        self.asm.bind(end);
        Ok(())
    }

    fn array_literal(&mut self, a: &ArrayLiteral, d: u8) -> R {
        self.asm.emit(Op::NewArray { d });
        for element in a.as_ref() {
            match element {
                None => self.asm.emit(Op::PushHole { o: d }),
                Some(e) => self.element(e, d)?,
            }
        }
        Ok(())
    }

    fn object_literal(&mut self, o: &ObjectLiteral, d: u8) -> R {
        self.asm.emit(Op::NewObject { d });
        for property in o.properties() {
            let top = self.top;
            match property {
                PropertyDefinition::IdentifierReference(id) => {
                    let a = self.read(id.sym(), None)?;
                    let (name, fb) = (self.name(id.sym())?, self.asm.feedback()?);
                    self.asm.emit(Op::DefineProp { o: d, name, a, fb });
                }
                PropertyDefinition::Property(PropertyName::Literal(id), e) if self.unit.text(id.sym()) == "__proto__" => {
                    let a = self.expr(e)?;
                    self.asm.emit(Op::SetProto { o: d, a });
                }
                PropertyDefinition::Property(PropertyName::Literal(id), e) => {
                    let a = self.temp()?;
                    self.expr_to(e, a)?;
                    let (name, fb) = (self.name(id.sym())?, self.asm.feedback()?);
                    self.asm.emit(Op::DefineProp { o: d, name, a, fb });
                }
                PropertyDefinition::Property(PropertyName::Computed(key), e) => {
                    let (k, a) = (self.temp()?, self.temp()?);
                    self.expr_to(key, k)?;
                    self.asm.emit(Op::ToKey { d: k, a: k });
                    self.named_value(e, k, a)?;
                    self.asm.emit(Op::DefineElem { o: d, k, a });
                }
                PropertyDefinition::MethodDefinition(m) => {
                    if m.contains_direct_eval() {
                        return unsupported("direct eval");
                    }
                    match m.kind() {
                        MethodDefinitionKind::Ordinary | MethodDefinitionKind::Get | MethodDefinitionKind::Set => {}
                        MethodDefinitionKind::Generator => return unsupported("generator"),
                        MethodDefinitionKind::Async | MethodDefinitionKind::AsyncGenerator => return unsupported("async function"),
                    }
                    let (k, a) = (self.temp()?, self.temp()?);
                    match m.name() {
                        PropertyName::Literal(id) => {
                            let name = self.name(id.sym())?;
                            self.asm.emit(Op::LoadConst { d: k, k: name });
                        }
                        PropertyName::Computed(key) => {
                            self.expr_to(key, k)?;
                            self.asm.emit(Op::ToKey { d: k, a: k });
                        }
                    }
                    let (prefix, kind) = match m.kind() {
                        MethodDefinitionKind::Get => ("get ", 1),
                        MethodDefinitionKind::Set => ("set ", 2),
                        _ => ("", 0),
                    };
                    let literal = m.name().literal().map(|id| id.sym());
                    self.closure(literal, prefix, false, false, true, m.parameters(), m.body(), m.scopes(), None, a)?;
                    if literal.is_none() {
                        self.asm.emit(Op::NameFunction { f: a, k, kind });
                    }
                    self.asm.emit(match m.kind() {
                        MethodDefinitionKind::Get => Op::DefineGetter { o: d, k, a },
                        MethodDefinitionKind::Set => Op::DefineSetter { o: d, k, a },
                        _ => Op::DefineElem { o: d, k, a },
                    });
                }
                PropertyDefinition::SpreadObject(e) => {
                    let top = self.top;
                    let a = self.expr(e)?;
                    self.asm.emit(Op::CopyProps { o: d, a });
                    self.top = top;
                }
                PropertyDefinition::CoverInitializedName(..) => return unsupported("expression"),
            }
            self.top = top;
        }
        Ok(())
    }

    // ---- conditions ----

    /// Jumps to `to` when the truth of `e` is `when`, and goes on otherwise.
    fn branch(&mut self, e: &Expression, to: Label, when: bool) -> R {
        let top = self.top;
        match e {
            Expression::Parenthesized(p) => self.branch(p.expression(), to, when)?,
            Expression::Unary(u) if u.op() == UnaryOp::Not => self.branch(u.target(), to, !when)?,
            Expression::Literal(l) if matches!(l.kind(), LiteralKind::Bool(_)) => {
                if *l.kind() == LiteralKind::Bool(when) {
                    self.asm.jump(Op::Jump { to: 0 }, to);
                }
            }
            Expression::Binary(b) => match b.op() {
                // `a && b` is false when either is; `a || b` is true when either is.
                BinaryOp::Logical(op @ (LogicalOp::And | LogicalOp::Or)) => {
                    let decides = op == LogicalOp::Or;
                    if decides == when {
                        self.branch(b.lhs(), to, when)?;
                        self.branch(b.rhs(), to, when)?;
                    } else {
                        let on = self.asm.label();
                        self.branch(b.lhs(), on, decides)?;
                        self.branch(b.rhs(), to, when)?;
                        self.asm.bind(on);
                    }
                }
                BinaryOp::Relational(op) if !matches!(op, RelationalOp::In | RelationalOp::InstanceOf) => {
                    let x = self.operand(b.lhs(), b.rhs())?;
                    let y = self.expr(b.rhs())?;
                    self.compare_branch(op, x, y, to, when)?;
                }
                _ => self.branch_on_value(e, to, when)?,
            },
            _ => self.branch_on_value(e, to, when)?,
        }
        self.top = top;
        Ok(())
    }

    fn branch_on_value(&mut self, e: &Expression, to: Label, when: bool) -> R {
        let a = self.expr(e)?;
        self.asm.jump(if when { Op::JumpTrue { a, to: 0 } } else { Op::JumpFalse { a, to: 0 } }, to);
        Ok(())
    }

    fn compare_branch(&mut self, op: RelationalOp, a: u8, b: u8, target: Label, when: bool) -> R {
        if !self.try_.fuse {
            let t = self.temp()?;
            self.arithmetic(BinaryOp::Relational(op), t, a, b)?;
            self.asm.jump(if when { Op::JumpTrue { a: t, to: 0 } } else { Op::JumpFalse { a: t, to: 0 } }, target);
            self.free(t);
            return Ok(());
        }
        let (to, fb) = (0, self.asm.feedback()?);
        let op = match (op, when) {
            (RelationalOp::Equal, true) | (RelationalOp::NotEqual, false) => Op::JumpEq { a, b, to, fb },
            (RelationalOp::Equal, false) | (RelationalOp::NotEqual, true) => Op::JumpNe { a, b, to, fb },
            (RelationalOp::StrictEqual, true) | (RelationalOp::StrictNotEqual, false) => Op::JumpStrictEq { a, b, to, fb },
            (RelationalOp::StrictEqual, false) | (RelationalOp::StrictNotEqual, true) => Op::JumpStrictNe { a, b, to, fb },
            (RelationalOp::LessThan, true) => Op::JumpLt { a, b, to, fb },
            (RelationalOp::LessThan, false) => Op::JumpNotLt { a, b, to, fb },
            (RelationalOp::LessThanOrEqual, true) => Op::JumpLe { a, b, to, fb },
            (RelationalOp::LessThanOrEqual, false) => Op::JumpNotLe { a, b, to, fb },
            (RelationalOp::GreaterThan, true) => Op::JumpGt { a, b, to, fb },
            (RelationalOp::GreaterThan, false) => Op::JumpNotGt { a, b, to, fb },
            (RelationalOp::GreaterThanOrEqual, true) => Op::JumpGe { a, b, to, fb },
            (RelationalOp::GreaterThanOrEqual, false) => Op::JumpNotGe { a, b, to, fb },
            (RelationalOp::In | RelationalOp::InstanceOf, _) => return unsupported("in"),
        };
        self.asm.jump(op, target);
        Ok(())
    }
}

/// The operator a compound assignment applies.
fn compound(op: AssignOp) -> BinaryOp {
    match op {
        AssignOp::Add => BinaryOp::Arithmetic(ArithmeticOp::Add),
        AssignOp::Sub => BinaryOp::Arithmetic(ArithmeticOp::Sub),
        AssignOp::Mul => BinaryOp::Arithmetic(ArithmeticOp::Mul),
        AssignOp::Div => BinaryOp::Arithmetic(ArithmeticOp::Div),
        AssignOp::Mod => BinaryOp::Arithmetic(ArithmeticOp::Mod),
        AssignOp::Exp => BinaryOp::Arithmetic(ArithmeticOp::Exp),
        AssignOp::And => BinaryOp::Bitwise(BitwiseOp::And),
        AssignOp::Or => BinaryOp::Bitwise(BitwiseOp::Or),
        AssignOp::Xor => BinaryOp::Bitwise(BitwiseOp::Xor),
        AssignOp::Shl => BinaryOp::Bitwise(BitwiseOp::Shl),
        AssignOp::Shr => BinaryOp::Bitwise(BitwiseOp::Shr),
        AssignOp::Ushr => BinaryOp::Bitwise(BitwiseOp::UShr),
        AssignOp::Assign | AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => unreachable!("not arithmetic"),
    }
}

#[allow(clippy::too_many_arguments)]
fn nested<'a>(
    unit: &'a Unit<'a>, chain: &mut Vec<ScopeRec>, name: String, flags: Flags, ctx: Context, self_name: Option<Sym>,
    params: &FormalParameterList, body: &FunctionBody, scopes: &FunctionScopes, name_scope: Option<&Scope>,
) -> R<Rc<Function>> {
    if params.as_ref().len() > LOCAL_LIMIT - 2 {
        return Err(CompileError::TooLarge);
    }
    unit.function(chain, name, flags, params.as_ref().len() as u8, params.length(), |f| {
        f.ctx = ctx;
        f.body(self_name, params, body, scopes, name_scope)
    })
}
