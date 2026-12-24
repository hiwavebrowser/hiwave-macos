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

mod classes;
mod expressions;
mod functions;
mod patterns;
mod properties;
mod statements;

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

/// What a class declares that decides how it is made.
struct Shape {
    /// An object the class makes is given something where its fields are: fields, or private methods.
    has_fields: bool,
    /// A field has a computed key.
    keyed: bool,
    /// The private names the class declares.
    private: Vec<Sym>,
    /// An object the class makes is given private methods.
    private_methods: bool,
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
