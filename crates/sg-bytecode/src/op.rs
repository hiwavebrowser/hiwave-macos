//! The instruction set. One table defines the enum, its operands' roles, and the text form.

/// The values with no payload that [`Op::LoadImm`] loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Imm {
    Undefined,
    Null,
    True,
    False,
    /// The mark of an uninitialised binding. Never a value a program can see.
    Hole,
}

impl Imm {
    pub const ALL: [Imm; 5] = [Imm::Undefined, Imm::Null, Imm::True, Imm::False, Imm::Hole];

    pub fn name(self) -> &'static str {
        match self {
            Imm::Undefined => "undefined",
            Imm::Null => "null",
            Imm::True => "true",
            Imm::False => "false",
            Imm::Hole => "hole",
        }
    }
}

/// The Rust type of each operand role.
#[allow(dead_code)]
mod kind {
    /// A register written.
    pub type W = u8;
    /// A register read.
    pub type R = u8;
    /// The first register of a call window: callee, `this`, then the arguments.
    pub type Window = u8;
    /// Arguments in a call window, `this` not counted.
    pub type Argc = u8;
    /// Environments to walk outwards.
    pub type Depth = u8;
    pub type Int8 = i8;
    pub type Imm = super::Imm;
    /// An index in the constant pool.
    pub type K = u16;
    /// An index in the constant pool that holds a string.
    pub type Name = u16;
    /// An index in the constant pool past the 65,536 a [`K`] reaches.
    pub type FarK = u32;
    /// An index in the function's nested functions.
    pub type Fun = u16;
    /// An index in the function's tagged templates.
    pub type Tpl = u16;
    /// A slot in an environment, or a count of them.
    pub type Slot = u16;
    /// A register past the 256 an instruction can name.
    pub type Far = u16;
    /// A feedback slot.
    pub type Fb = u16;
    /// A jump, relative to the next instruction.
    pub type Rel = i16;
    pub type Int32 = i32;
    /// A jump to an instruction index.
    pub type To = u32;
}

/// An operand with its role.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operand {
    W(u8),
    R(u8),
    Window(u8),
    Argc(u8),
    Depth(u8),
    Int8(i8),
    Imm(Imm),
    K(u16),
    Name(u16),
    FarK(u32),
    Fun(u16),
    Tpl(u16),
    Slot(u16),
    Far(u16),
    Fb(u16),
    Rel(i16),
    Int32(i32),
    To(u32),
}

macro_rules! ops {
    ($($(#[$doc:meta])* $name:ident { $($field:ident: $kind:ident),* })*) => {
        /// One instruction.
        #[derive(Clone, Copy, Debug, PartialEq)]
        #[repr(u8)]
        pub enum Op {
            $($(#[$doc])* $name { $($field: kind::$kind),* },)*
        }

        impl Op {
            /// Every mnemonic, in opcode order.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($name)),*];

            /// The position of this mnemonic in `NAMES`.
            pub fn index(self) -> usize {
                enum Index { $($name),* }
                match self {
                    $(Op::$name { .. } => Index::$name as usize,)*
                }
            }

            pub fn name(self) -> &'static str {
                match self {
                    $(Op::$name { .. } => stringify!($name),)*
                }
            }

            /// Calls `f` with each operand, in the order the text form writes them.
            pub fn operands(self, mut f: impl FnMut(Operand)) {
                let _ = &mut f;
                match self {
                    $(Op::$name { $($field),* } => { $(f(Operand::$kind($field));)* })*
                }
            }

            /// The instruction `name` with operands from `next`, which is given each role by name. `None` for an
            /// unknown name or when `next` has no operand of that role.
            pub(crate) fn build(name: &str, mut next: impl FnMut(&'static str) -> Option<Operand>) -> Option<Op> {
                let _ = &mut next;
                match name {
                    $(stringify!($name) => {
                        $(let Some(Operand::$kind($field)) = next(stringify!($kind)) else { return None };)*
                        Some(Op::$name { $($field),* })
                    })*
                    _ => None,
                }
            }
        }
    };
}

ops! {
    LoadInt { d: W, i: Int32 }
    LoadConst { d: W, k: K }
    LoadImm { d: W, v: Imm }
    Move { d: W, a: R }
    LoadFar { d: W, r: Far }
    StoreFar { r: Far, a: R }

    // Arithmetic. The feedback slot collects the operand types seen, except int32 with an int32 result.
    Add { d: W, a: R, b: R, fb: Fb }
    Sub { d: W, a: R, b: R, fb: Fb }
    Mul { d: W, a: R, b: R, fb: Fb }
    Div { d: W, a: R, b: R, fb: Fb }
    Mod { d: W, a: R, b: R, fb: Fb }
    Exp { d: W, a: R, b: R, fb: Fb }
    BitAnd { d: W, a: R, b: R, fb: Fb }
    BitOr { d: W, a: R, b: R, fb: Fb }
    BitXor { d: W, a: R, b: R, fb: Fb }
    Shl { d: W, a: R, b: R, fb: Fb }
    Shr { d: W, a: R, b: R, fb: Fb }
    Ushr { d: W, a: R, b: R, fb: Fb }
    /// `a + i`: `Add` with a small constant on the right.
    AddInt { d: W, a: R, i: Int8, fb: Fb }
    /// `a - i`: not `AddInt` of `-i`, which would concatenate a string.
    SubInt { d: W, a: R, i: Int8, fb: Fb }
    /// `++` and `--`: `ToNumeric`, then one more or one less.
    Inc { d: W, a: R, fb: Fb }
    Dec { d: W, a: R, fb: Fb }
    Neg { d: W, a: R, fb: Fb }
    BitNot { d: W, a: R, fb: Fb }
    /// Unary plus.
    ToNumber { d: W, a: R }
    /// The old value of a postfix `++`.
    ToNumeric { d: W, a: R }
    /// A template's substitution: `ToString`, where a symbol throws.
    ToStr { d: W, a: R }
    Not { d: W, a: R }
    TypeOf { d: W, a: R }

    Eq { d: W, a: R, b: R, fb: Fb }
    Ne { d: W, a: R, b: R, fb: Fb }
    StrictEq { d: W, a: R, b: R, fb: Fb }
    StrictNe { d: W, a: R, b: R, fb: Fb }
    Lt { d: W, a: R, b: R, fb: Fb }
    Le { d: W, a: R, b: R, fb: Fb }
    Gt { d: W, a: R, b: R, fb: Fb }
    Ge { d: W, a: R, b: R, fb: Fb }

    /// Forward only.
    Jump { to: To }
    /// A back-edge. The budget is charged here and in `Call`, and nowhere else.
    Loop { to: To }
    JumpTrue { a: R, to: To }
    JumpFalse { a: R, to: To }
    JumpNullish { a: R, to: To }
    JumpNotNullish { a: R, to: To }
    JumpNotUndefined { a: R, to: To }
    // Compare and branch in one. `Not` forms because `!(a < b)` is not `a >= b` when either is NaN.
    JumpEq { a: R, b: R, to: Rel, fb: Fb }
    JumpNe { a: R, b: R, to: Rel, fb: Fb }
    JumpStrictEq { a: R, b: R, to: Rel, fb: Fb }
    JumpStrictNe { a: R, b: R, to: Rel, fb: Fb }
    JumpLt { a: R, b: R, to: Rel, fb: Fb }
    JumpLe { a: R, b: R, to: Rel, fb: Fb }
    JumpGt { a: R, b: R, to: Rel, fb: Fb }
    JumpGe { a: R, b: R, to: Rel, fb: Fb }
    JumpNotLt { a: R, b: R, to: Rel, fb: Fb }
    JumpNotLe { a: R, b: R, to: Rel, fb: Fb }
    JumpNotGt { a: R, b: R, to: Rel, fb: Fb }
    JumpNotGe { a: R, b: R, to: Rel, fb: Fb }

    // `env` below is a register that holds an environment, or a function (register 0), which stands for the one it
    // closed over.
    /// A function object from nested function `f`. An arrow function also keeps this frame's `this`.
    Closure { d: W, f: Fun, env: R }
    /// Calls the function at `w` with `this` at `w + 1` and `argc` arguments after it.
    Call { d: W, w: Window, argc: Argc, fb: Fb }
    Return { a: R }
    /// `Return` from a constructor that extends: an object as it is, `this` for `undefined` (a `ReferenceError` if
    /// that is still the hole, `super(...)` never having run), and a `TypeError` for anything else. The error is
    /// thrown where the constructor was called from: no handler of its own sees it.
    ReturnDerived { a: R, this: R }
    ReturnUndefined { }
    Throw { a: R }
    /// The `TypeError` of an assignment to constant `name`.
    ThrowConst { name: Name }
    /// Throws the `ReferenceError` of `name` if `a` holds the hole.
    CheckHole { a: R, name: Name }

    /// A new environment of `n` holes inside the one in `outer`.
    NewEnv { d: W, outer: R, n: Slot }
    /// A new environment with the same outer one and the same values: a `for` loop's next turn.
    CopyEnv { d: W, a: R }
    LoadEnv { d: W, env: R, depth: Depth, slot: Slot }
    StoreEnv { env: R, depth: Depth, slot: Slot, a: R }
    /// A module's import, whose [`crate::Module::IMPORT_SLOTS`] slots begin at `slot`. The first has the value, or the hole
    /// while the exporting module may still change it: then it is read there, and one that has none yet throws a
    /// ReferenceError with `name`.
    LoadImport { d: W, env: R, depth: Depth, slot: Slot, name: Name }
    /// `import.meta`, which `slot` keeps once it is made.
    ImportMeta { d: W, env: R, depth: Depth, slot: Slot }
    /// Dynamic `import(a)`, returning a Promise for the module's namespace object.
    ImportCall { d: W, a: R }
    /// Dynamic `import(a, b)` with options argument, returning a Promise for the module's namespace object.
    ImportCallWith { d: W, a: R, b: R }
    /// What a `for (key in a)` loop keeps between turns. `undefined` for `null` and `undefined`, which have no
    /// keys.
    ForInStart { d: W, a: R }
    /// The loop's next key, as a string; with no key left, a jump.
    ForInNext { d: W, a: R, to: To }

    /// What a `for (x of a)` loop reads from: `a[Symbol.iterator]()` in `d` and that object's `next` in `n`. A
    /// `TypeError` if `a` has no such method or it does not give an object.
    GetIterator { d: W, n: W, a: R }
    /// What a `for await (x of a)` loop reads from: `a[Symbol.asyncIterator]()` if present (with `sync = false`),
    /// falling back to `a[Symbol.iterator]()` (with `sync = true`).
    GetAsyncIterator { d: W, n: W, a: R, sync: W }
    /// Throws a `TypeError` if `a` is not an object (used by async iterator steps and closes).
    CheckIterResult { a: R }
    /// Calls `n` on iterator `i`: the next value, or a jump when the iterator says it is done. A `TypeError` if the
    /// call does not give an object.
    IteratorStep { d: W, i: R, n: R, to: To }
    /// Tells iterator `i` that nothing more will be asked of it, by calling its `return` if it has one. With
    /// `quiet` 0 the loop is leaving in good order: what the call throws is thrown, and so is a `TypeError` if it
    /// does not give an object. With `quiet` 1 the loop is already throwing: whatever the call does is dropped.
    IteratorClose { i: R, quiet: Int8 }
    /// Adds `a` to the disposable stack array `stack` (`async_mode = 0` for `using`, `1` for `await using`).
    AddDisposable { stack: R, a: R, async_mode: Int8 }
    /// Disposes all resources in `stack` synchronously in LIFO order; if `why == 1`, suppresses secondary throws
    /// against `err` with `SuppressedError` and rethrows the resulting error.
    DisposeSync { stack: R, err: R, why: R }
    /// Pops the last `(method, value, mode)` triple from `stack` into `(d, o, mode)`, setting `mode = -1` if empty.
    DisposePop { d: W, o: W, mode: W, stack: R }
    /// Combines `new_err` with `prev` into `d`: if `has_err` is truthy, builds `SuppressedError(new_err, prev)`,
    /// otherwise writes `new_err` directly.
    SuppressError { d: W, prev: R, new_err: R, has_err: R }
    /// One element of an array pattern. `done` says the iterator is finished, or threw: then `d` is `undefined`
    /// and nothing is asked. Otherwise `done` is true while `next` runs, and false again when it gave a value.
    IteratorNext { d: W, i: R, n: R, done: R }
    /// The rest element of an array pattern: an array of every value still to come.
    IteratorRest { d: W, i: R, n: R, done: R }
    /// The rest property of an object pattern: a new object with the enumerable properties `a` has of its own,
    /// but for the keys in array `keys`.
    CopyRest { d: W, a: R, keys: R }

    /// Element `index` of the arguments object in `a`, if it was passed, is from now on slot `slot` of the
    /// environment in `env`: the parameter's variable.
    MapArgument { a: R, env: R, index: Argc, slot: Slot }

    LoadGlobal { d: W, name: Name, fb: Fb }
    /// `undefined` for a name that does not exist, as `typeof` needs.
    LoadGlobalOrUndefined { d: W, name: Name, fb: Fb }
    StoreGlobal { name: Name, a: R, fb: Fb }
    /// As `StoreGlobal`, but a name that does not exist throws.
    StoreGlobalStrict { name: Name, a: R, fb: Fb }
    /// A `var`: creates the global as `undefined` if there is none.
    DeclareVar { name: Name }
    /// Sloppy Annex B block-function assignment directly into the global object record (skipped if shadowed by a
    /// global lexical binding).
    StoreGlobalVar { name: Name, a: R }
    DeclareFunction { name: Name, a: R }
    /// Classic script prologue: rejects a top-level lexical binding that clashes with an existing lexical binding or
    /// non-configurable own global property.
    CheckGlobalLex { name: Name }
    /// Classic script prologue: rejects a top-level `var` (`func = 0`) or function (`func = 1`) that clashes with an
    /// existing global lexical binding (or non-redefinable global property for functions).
    CheckGlobalVar { name: Name, func: Int8 }
    /// Creates a global lexical binding in TDZ (`immutable = 1` for `const`, `0` for `let`/`class`).
    DeclareGlobalLex { name: Name, immutable: Int8 }
    /// Initializes an existing global lexical binding (including `const`) with `a`.
    InitGlobalLex { name: Name, a: R }
    /// `delete name` on the global environment: `false` for global lexical bindings, else `[[Delete]]` on `globalThis`.
    DeleteGlobal { d: W, name: Name }

    // Objects. A `Name` is a property's name; a key in a register is any value and is converted when it is used.
    /// A new object whose prototype is `Object.prototype`.
    NewObject { d: W }
    NewArray { d: W }
    /// A new regular expression: a literal's text and its flags, as `sg_regexp::Flags::bits` gives them.
    RegExp { d: W, source: Name, flags: Int32 }
    /// What the function of tagged template `t` is given first: the frozen array of its strings. Each template has one
    /// array, made when it is first reached and the same ever after.
    LoadTemplate { d: W, t: Tpl }
    GetProp { d: W, o: R, name: Name, fb: Fb }
    /// An assignment: prototypes are searched for setters and read-only properties. Strict code throws when it fails.
    SetProp { o: R, name: Name, a: R, fb: Fb }
    /// Always-strict `SetProp` (for strict class heritage / computed keys inside sloppy functions).
    SetPropStrict { o: R, name: Name, a: R, fb: Fb }
    GetElem { d: W, o: R, k: R, fb: Fb }
    SetElem { o: R, k: R, a: R, fb: Fb }
    /// Always-strict `SetElem` (for strict class heritage / computed keys inside sloppy functions).
    SetElemStrict { o: R, k: R, a: R, fb: Fb }
    /// A literal's `name: a`: an own data property, whatever the prototypes hold.
    DefineProp { o: R, name: Name, a: R, fb: Fb }
    DefineElem { o: R, k: R, a: R }
    /// A literal's `get k() {}` and `set k(v) {}`.
    DefineGetter { o: R, k: R, a: R }
    DefineSetter { o: R, k: R, a: R }
    /// Names function `f` after key `k`, which was not known when the function was compiled: `kind` 0 as the key
    /// is, 1 with `get ` before it, 2 with `set `.
    NameFunction { f: R, k: R, kind: Int8 }
    /// Makes function `f` and object `proto` a class: `proto` is the function's `prototype`, which code cannot
    /// replace, and the function is its `constructor`.
    Class { f: R, proto: R }
    /// Gives class `f`, whose prototype object is `proto`, the parent `a`: a constructor, whose `prototype` is an
    /// object or `null`, or `null` itself. Anything else is a `TypeError`.
    Inherit { f: R, proto: R, a: R }
    /// The prototype of object `a`.
    ProtoOf { d: W, a: R }
    /// `super[k]`: reads `k` from `o`, with `this` for a getter. A `TypeError` when `o` is `null`.
    GetWith { d: W, o: R, k: R, this: R }
    /// `super[k] = a`: assigns through `o` to `this`.
    SetWith { o: R, k: R, a: R, this: R }
    /// Always-strict `SetWith`.
    SetWithStrict { o: R, k: R, a: R, this: R }
    /// Constructs `f` with `new.target` `t` and the elements of `list`, an arguments object or an array.
    ConstructList { d: W, f: R, t: R, list: R }
    /// The `ReferenceError` of a second `super(...)`: `a` is `this`, which must still be the hole.
    CheckUnbound { a: R }
    /// `delete super.x` / `delete super[k]` always throws a `ReferenceError`.
    DeleteSuper {}
    /// Defines a member of a class on `o`, or throws a `TypeError` if the object refuses: `kind` 0 a method, 1 a
    /// getter, 2 a setter (none of which are enumerable), 3 a field.
    DefineMember { o: R, k: R, a: R, kind: Int8 }
    /// A new private name, different from every other: what a class binds each `#name` it declares to when the
    /// class is made. Only the instructions below take one.
    NewPrivate { d: W }
    /// `o.#k`. A `TypeError` if `o` does not have the name, or has it as an accessor with no getter.
    GetPrivate { d: W, o: R, k: R }
    /// `o.#k = a`. A `TypeError` if `o` does not have the name, or has it as a method or with no setter.
    SetPrivate { o: R, k: R, a: R }
    /// Gives object `o` the private name `k` with value `a`: `kind` 0 a field, 1 a method, which cannot be
    /// written. A `TypeError` if the object already has the name.
    DefinePrivate { o: R, k: R, a: R, kind: Int8 }
    /// Likewise a private accessor: `g` and `s` are its functions, or `undefined`.
    DefinePrivateAccessor { o: R, k: R, g: R, s: R }
    /// `#k in o`. A `TypeError` if `o` is not an object.
    HasPrivate { d: W, o: R, k: R }
    /// A literal's `__proto__: a`: sets the prototype if `a` is an object or `null`.
    SetProto { o: R, a: R }
    /// Appends to an array literal.
    Push { o: R, a: R }
    /// `...a` in an array literal or among arguments: appends every value `a` gives as an iterable.
    Spread { o: R, a: R }
    /// `...a` in an object literal: gives `o` a data property for each enumerable property `a` has of its own.
    /// `null` and `undefined` have none.
    CopyProps { o: R, a: R }
    /// Calls `f` on `this` with the elements of array `list` as its arguments.
    CallList { d: W, f: R, this: R, list: R }
    /// An array literal's missing element.
    PushHole { o: R }
    DeleteProp { d: W, o: R, name: Name }
    /// Always-strict `DeleteProp`.
    DeletePropStrict { d: W, o: R, name: Name }
    DeleteElem { d: W, o: R, k: R }
    /// Always-strict `DeleteElem`.
    DeleteElemStrict { d: W, o: R, k: R }
    /// `k in o`.
    In { d: W, k: R, o: R }
    InstanceOf { d: W, a: R, b: R }
    /// `new`: as `Call`, with `this` made from the function's `prototype`. The `this` register of the window is free.
    Construct { d: W, w: Window, argc: Argc, fb: Fb }
    /// `super(...)`: as `Construct`, with `new.target` in the `this` register of the window.
    ConstructAs { d: W, w: Window, argc: Argc, fb: Fb }
    /// A key as the property operations will use it, when an expression's key is used twice (`o[k] += 1`).
    ToKey { d: W, a: R }
    /// Throws the `TypeError` of a property read from `undefined` or `null`, before such a key is converted.
    CheckObject { a: R }
    /// `ToObject(a)`: throws a `TypeError` for `null` or `undefined`, boxes primitives, returns objects as-is.
    ToObject { d: W, a: R }
    /// `ObjectEnvironmentRecord.HasBinding(o, name)`: true iff `name in o` and not blocked by `o[Symbol.unscopables]`.
    WithHas { d: W, o: R, name: Name }

    /// The first instruction of a generator function's body, after its parameters and declarations: makes the
    /// generator object into `d` and keeps this frame's registers in it, to go on at `to`. The next instruction
    /// returns `d` to the caller.
    Generator { d: W, to: To }
    /// Keeps this frame's registers in the generator `g`, to go on at `to`. The next instruction returns what is
    /// yielded.
    Suspend { g: R, to: To }
    /// Where a generator or async function goes on. `d` gets the value it was resumed with and `m` whether that was
    /// by `return`; if it was by `throw`, the value is thrown here.
    Resumed { d: W, m: R, g: R }
    /// The first instruction of an async function: makes its promise and suspended state into `d`.
    Async { d: W }
    /// `await a`: saves this frame's registers into async state `g` to go on at `to`, waits on `a`, and puts the
    /// function's promise into `d` so the next instruction can return it.
    Await { d: W, a: R, g: R, to: To }
    /// Resolves (`reject` 0) or rejects (`reject` 1) the promise of async state `g` with `a`, drops `g`'s frame, and
    /// puts the promise into `d`.
    AsyncSettle { d: W, g: R, a: R, reject: Int8 }

    /// `debugger;`
    Debugger { }
    /// Allocates a 1-slot heap `Env` inside `outer` whose slot 0 holds a null-prototype object for sloppy direct `eval` `var`s.
    EvalVarEnv { d: W, outer: R }
    /// `true` iff object `o` has an own property `name` (for sloppy direct `eval` dynamic `var` lookup).
    HasOwnProp { d: W, o: R, name: Name }
    /// Defines a configurable own data property `name` on sloppy direct `eval`'s dynamic `var` object `o` if absent.
    DeclareEvalVar { o: R, name: Name }
    /// Direct `eval(...)` call at `eval_sites[site]`: runs direct eval if `r[w]` is the realm's intrinsic `eval`, else calls `r[w]`.
    DirectEval { d: W, w: Window, argc: Argc, env: R, site: Slot }
    /// Direct `eval(...args)` call with spread arguments at `eval_sites[site]`.
    DirectEvalList { d: W, f: R, list: R, env: R, site: Slot }
    /// Stops the program as unsupported, with the words of [`crate::Function::not_built`]: the code of a function
    /// whose body has something the compiler does not have yet.
    NotBuilt { }
    /// As `LoadConst`, for a constant past the 65,536 a short index reaches: a function that carries its data as
    /// one literal has more. Only a load has this form; a name past the short index is loaded and used as a key.
    LoadConstFar { d: W, k: FarK }
}

const _: () = assert!(std::mem::size_of::<Op>() == 8);

impl Op {
    /// The instruction a jump at `pc` goes to; `None` if this is not a jump. May be out of range before [`crate::verify`].
    pub fn target(self, pc: usize) -> Option<i64> {
        let mut found = None;
        self.operands(|o| match o {
            Operand::To(to) => found = Some(i64::from(to)),
            Operand::Rel(rel) => found = Some(pc as i64 + 1 + i64::from(rel)),
            _ => {}
        });
        found
    }

    /// Control never continues to the next instruction.
    pub fn ends_flow(self) -> bool {
        matches!(
            self,
            Op::Jump { .. } | Op::Loop { .. } | Op::Return { .. } | Op::ReturnDerived { .. } | Op::ReturnUndefined {} | Op::Throw { .. } | Op::ThrowConst { .. } | Op::DeleteSuper {}
        )
    }
}
