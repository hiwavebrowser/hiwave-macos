//! What the interpreter asks of values, of the heap and of the object model.
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Double,
    Int32,
    Undefined,
    Null,
    Bool,
    Hole,
    String,
    Symbol,
    BigInt,
    Object,
}

/// A value (SG1 section 3). Copied freely; one that points into the heap is stale after the next allocation.
pub trait Word: Copy {
    fn from_f64(d: f64) -> Self;
    fn int32(i: i32) -> Self;
    fn undefined() -> Self;
    fn null() -> Self;
    fn bool(b: bool) -> Self;
    fn hole() -> Self;
    fn bits(self) -> u64;
    fn kind(self) -> Kind;
    fn as_int32(self) -> Option<i32>;
    fn as_f64(self) -> Option<f64>;
    fn as_bool(self) -> Option<bool>;

    /// The int32 form when it is exact, so `-0` stays a double.
    fn number(d: f64) -> Self {
        let i = d as i32;
        if f64::from(i) == d && !(i == 0 && d.is_sign_negative()) {
            Self::int32(i)
        } else {
            Self::from_f64(d)
        }
    }

    fn is_object(self) -> bool {
        self.kind() == Kind::Object
    }

    fn is_undefined(self) -> bool {
        self.kind() == Kind::Undefined
    }

    fn is_nullish(self) -> bool {
        matches!(self.kind(), Kind::Undefined | Kind::Null)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Error,
    Type,
    Reference,
    Range,
    Syntax,
    Eval,
    Uri,
}

impl ErrorKind {
    pub const ALL: [ErrorKind; 7] =
        [ErrorKind::Error, ErrorKind::Type, ErrorKind::Reference, ErrorKind::Range, ErrorKind::Syntax, ErrorKind::Eval, ErrorKind::Uri];

    pub fn name(self) -> &'static str {
        match self {
            ErrorKind::Error => "Error",
            ErrorKind::Type => "TypeError",
            ErrorKind::Reference => "ReferenceError",
            ErrorKind::Range => "RangeError",
            ErrorKind::Syntax => "SyntaxError",
            ErrorKind::Eval => "EvalError",
            ErrorKind::Uri => "URIError",
        }
    }
}

/// What names a property: an array index (below 2^32 - 1), an interned string that is not one, or a symbol. Compared
/// by its bits; a collection never changes it. The shape of SG2's `PropertyKey`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Index(u32),
    /// The string's number from [`Store::intern`].
    Name(u32),
    /// The symbol's number from [`Store::symbol_key`].
    Symbol(u32),
    /// A private name (`#x`), by the number its class was given for it when the class was made. A property by such
    /// a key is found only on the object itself and only by code that holds the number: [`Store::own_keys`] never
    /// lists it, so nothing that goes by an object's keys sees it, freezes it or copies it.
    Private(u32),
}

impl Key {
    /// The well-known symbols. The realm makes them first, in the order of [`Key::WELL_KNOWN`], so each has the
    /// number written here.
    pub const ITERATOR: Key = Key::Symbol(0);
    /// The name `Object.prototype.toString` gives an object that has one.
    pub const TO_STRING_TAG: Key = Key::Symbol(1);
    pub const ASYNC_ITERATOR: Key = Key::Symbol(2);
    pub const HAS_INSTANCE: Key = Key::Symbol(3);
    pub const IS_CONCAT_SPREADABLE: Key = Key::Symbol(4);
    pub const MATCH: Key = Key::Symbol(5);
    pub const MATCH_ALL: Key = Key::Symbol(6);
    pub const REPLACE: Key = Key::Symbol(7);
    pub const SEARCH: Key = Key::Symbol(8);
    pub const SPECIES: Key = Key::Symbol(9);
    pub const SPLIT: Key = Key::Symbol(10);
    pub const TO_PRIMITIVE: Key = Key::Symbol(11);
    pub const UNSCOPABLES: Key = Key::Symbol(12);
    pub const DISPOSE: Key = Key::Symbol(13);
    pub const ASYNC_DISPOSE: Key = Key::Symbol(14);
    /// A private name of the library's own: what an object that is no error has for a `stack` since it was given one.
    /// A class's private names have numbers below 2^31, so no program can name it.
    pub const CAPTURED_STACK: Key = Key::Private(u32::MAX);

    /// The names of the well-known symbols as `Symbol` has them, in the order of their numbers.
    pub const WELL_KNOWN: [&'static str; 15] = [
        "iterator",
        "toStringTag",
        "asyncIterator",
        "hasInstance",
        "isConcatSpreadable",
        "match",
        "matchAll",
        "replace",
        "search",
        "species",
        "split",
        "toPrimitive",
        "unscopables",
        "dispose",
        "asyncDispose",
    ];

    /// The key a string names: an index when it is the decimal form of one.
    pub fn of_units(units: &[u16], intern: impl FnOnce(&[u16]) -> Result<u32, OutOfMemory>) -> Result<Key, OutOfMemory> {
        match index_of(units) {
            Some(i) => Ok(Key::Index(i)),
            None => intern(units).map(Key::Name),
        }
    }
}

/// The array index `units` is the canonical decimal form of.
pub fn index_of(units: &[u16]) -> Option<u32> {
    let digit = |u: u16| u.checked_sub(48).filter(|d| *d < 10).map(u64::from);
    match units {
        [] => None,
        [one] => digit(*one).map(|d| d as u32),
        [first, ..] if units.len() <= 10 && *first != 48 => {
            let n = units.iter().try_fold(0u64, |n, u| Some(n * 10 + digit(*u)?))?;
            u32::try_from(n).ok().filter(|i| *i != u32::MAX)
        }
        _ => None,
    }
}

/// A property's attributes, as SG2 keeps them in a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attrs(pub u8);

impl Attrs {
    pub const NONE: Attrs = Attrs(0);
    pub const WRITABLE: Attrs = Attrs(1);
    pub const ENUMERABLE: Attrs = Attrs(2);
    pub const CONFIGURABLE: Attrs = Attrs(4);
    /// The property is a getter and setter pair.
    pub const ACCESSOR: Attrs = Attrs(8);
    /// What an assignment or an object literal makes.
    pub const DATA: Attrs = Attrs(7);
    /// What a built-in method is: writable and configurable, not enumerable.
    pub const HIDDEN: Attrs = Attrs(5);

    pub const fn has(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Attrs) -> Attrs {
        Attrs(self.0 | other.0)
    }

    pub const fn without(self, other: Attrs) -> Attrs {
        Attrs(self.0 & !other.0)
    }

    pub const fn writable(self) -> bool {
        self.has(Attrs::WRITABLE)
    }

    pub const fn enumerable(self) -> bool {
        self.has(Attrs::ENUMERABLE)
    }

    pub const fn configurable(self) -> bool {
        self.has(Attrs::CONFIGURABLE)
    }

    pub const fn accessor(self) -> bool {
        self.has(Attrs::ACCESSOR)
    }
}

/// An own property: a data property's value, or an accessor's getter in `value` and its setter (either may be
/// `undefined`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Own<V> {
    pub attrs: Attrs,
    pub value: V,
    pub setter: V,
}

macro_rules! classes {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        /// What sort of object it is: what its internal slots mean and which exotic behaviour it has.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Class {
            $($(#[$doc])* $name,)*
        }

        impl Class {
            /// Every class, each at its own number: a store keeps the number and answers with the class. Written
            /// from the same list as the variants, so that neither can have one the other lacks.
            pub const ALL: &'static [Class] = &[$(Class::$name,)*];
        }
    };
}

classes! {
    Ordinary,
    /// Has a `length` that follows its indices.
    Array,
    Function,
    Error,
    /// The wrappers: slot 0 is the primitive.
    Boolean,
    Number,
    String,
    Symbol,
    BigInt,
    Arguments,
    /// The global object: its named properties are the globals.
    Global,
    // From here on a variant is a brand only: to a store an ordinary object whose `class` answers with it. New
    // variants go at the end.
    /// Slot 0 is the object iterated, `undefined` once it is finished; 1 the next index; 2 what it gives (keys 0,
    /// values 1, entries 2).
    ArrayIterator,
    /// Slot 0 is the string, `undefined` once it is finished; 1 where its next character starts.
    StringIterator,
    /// What `JSON.rawJSON` makes. No slots: the text is its own frozen property.
    RawJson,
    /// Slot 0 is the time, a number.
    Date,
}

impl Class {
    /// The class with this number, if there is one.
    pub fn from_u8(number: u8) -> Option<Class> {
        Class::ALL.get(usize::from(number)).copied()
    }
}

impl Class {
    /// The slots an error is made with.
    pub const ERROR_SLOTS: u8 = 3;
}

/// What calling an object runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Callable<V> {
    /// Function `code` of the program. An arrow function brings the `this` it was created with.
    Script { code: u32, this: Option<V> },
    Native(u32),
}

macro_rules! names {
    ($($id:ident = $text:literal,)*) => {
        /// The property names the engine itself uses. Every store interns them first, in this order, so these are
        /// their keys in every heap.
        pub mod names {
            use super::Key;
            #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
            enum Number { $($id),* }
            $(pub const $id: Key = Key::Name(Number::$id as u32);)*
            pub const TEXTS: &[&str] = &[$($text),*];
        }
    };
}

names! {
    LENGTH = "length",
    PROTOTYPE = "prototype",
    CONSTRUCTOR = "constructor",
    NAME = "name",
    MESSAGE = "message",
    TO_STRING = "toString",
    VALUE_OF = "valueOf",
    GET = "get",
    SET = "set",
    VALUE = "value",
    WRITABLE = "writable",
    ENUMERABLE = "enumerable",
    CONFIGURABLE = "configurable",
    EMPTY = "",
    UNDEFINED = "undefined",
    NAN = "NaN",
    INFINITY = "Infinity",
    GLOBAL_THIS = "globalThis",
    PRINT = "print",
    CALLEE = "callee",
    DONE = "done",
    NEXT = "next",
    RETURN = "return",
    THROW = "throw",
    PROTO = "__proto__",
    STACK = "stack",
    CAUSE = "cause",
    INDEX = "index",
    INPUT = "input",
    JOIN = "join",
}

/// The heap and object model as the interpreter sees them.
///
/// The contract every store keeps, and every caller may rely on:
///
/// - Only the methods that return `Result<_, OutOfMemory>` may collect, and a collection may move everything.
/// - Those methods take the values they need as cells of the register stack, which the collector rewrites; every
///   other value a caller holds is stale afterwards.
/// - Every other method never collects.
/// - The closure given to [`Store::with_string`] never allocates.
pub trait Store {
    type V: Word;

    /// The register stack. The collector reads and rewrites the part below `top`, so all of that must be valid.
    fn registers(&self) -> &[Cell<Self::V>];
    fn set_top(&self, top: usize);
    fn top(&self) -> usize;

    fn new_string(&self, units: &[u16]) -> Result<Self::V, OutOfMemory>;
    /// Reads a string's code units.
    fn with_string<R>(&self, string: Self::V, f: impl FnOnce(&[u16]) -> R) -> R;
    /// A symbol that is the same as no other. `description` holds a string or `undefined`. Symbols are numbered from
    /// 0 in the order they are made, going up by one, so the order the realm makes the well-known ones in fixes
    /// their keys ([`Key::ITERATOR`] and the rest). `OutOfMemory` also when the numbers run out.
    ///
    /// A number is never given to a second symbol. A [`Key`] is plain data that callers keep where no store sees
    /// it (a list of an object's keys while a getter runs, the key of a symbol that only a `@@toPrimitive`
    /// returned), so a key in a caller's hands counts as a use of its number like any value or property does.
    fn new_symbol(&self, description: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
    /// The key a symbol is as a property's name: the same for the life of the symbol.
    fn symbol_key(&self, symbol: Self::V) -> Key;
    /// The symbol a [`Key::Symbol`] names: for every number `new_symbol` has given, the well-known ones included,
    /// however long ago and whether or not anything else still holds the symbol. It may panic for a number that
    /// was never given.
    fn key_symbol(&self, key: Key) -> Self::V;
    /// The string a symbol was made with, or `undefined`.
    fn symbol_description(&self, symbol: Self::V) -> Self::V;

    /// Keeps a string for good and returns its number: the same number for the same units. A string that is an array
    /// index may be interned, but it is never a [`Key::Name`].
    fn intern(&self, units: &[u16]) -> Result<u32, OutOfMemory>;
    /// The string with this number.
    fn atom(&self, atom: u32) -> Self::V;

    /// `slots` holes inside `outer`: an environment, or a function that stands for the one it closed over.
    fn new_env(&self, outer: &Cell<Self::V>, slots: u16) -> Result<Self::V, OutOfMemory>;
    fn copy_env(&self, env: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
    fn env_get(&self, env: Self::V, depth: u8, slot: u16) -> Self::V;
    fn env_set(&self, env: Self::V, depth: u8, slot: u16, value: Self::V);

    /// A function object with no properties. `env` as for [`Store::new_env`].
    fn new_function(&self, code: u32, env: &Cell<Self::V>, this: Option<&Cell<Self::V>>, proto: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
    /// A function object that runs native code, with `slots` internal slots of `undefined`.
    fn new_native(&self, native: u32, proto: &Cell<Self::V>, slots: u8) -> Result<Self::V, OutOfMemory>;
    fn callable(&self, object: Self::V) -> Option<Callable<Self::V>>;

    /// An object with no properties and `slots` internal slots of `undefined`. `proto` holds an object or `null`.
    fn new_object(&self, proto: &Cell<Self::V>, class: Class, slots: u8) -> Result<Self::V, OutOfMemory>;
    fn class(&self, object: Self::V) -> Class;
    fn slot(&self, object: Self::V, slot: u8) -> Self::V;
    fn set_slot(&self, object: Self::V, slot: u8, value: Self::V);
    /// An object or `null`.
    fn proto(&self, object: Self::V) -> Self::V;
    fn set_proto(&self, object: Self::V, proto: Self::V);
    fn extensible(&self, object: Self::V) -> bool;
    fn prevent_extensions(&self, object: Self::V);
    /// The own property as stored. An array's `length` is one; what a string wrapper adds is the caller's business.
    fn own(&self, object: Self::V, key: Key) -> Option<Own<Self::V>>;
    /// Adds a data property or replaces whatever the key held, whatever the object's state: the caller has checked.
    fn define_data(&self, object: &Cell<Self::V>, key: Key, attrs: Attrs, value: &Cell<Self::V>) -> Result<(), OutOfMemory>;
    /// As `define_data`, for a getter and setter (`attrs` has `ACCESSOR`).
    fn define_accessor(&self, object: &Cell<Self::V>, key: Key, attrs: Attrs, getter: &Cell<Self::V>, setter: &Cell<Self::V>) -> Result<(), OutOfMemory>;
    /// Changes the value of a data property the object has.
    fn put(&self, object: Self::V, key: Key, value: Self::V);
    fn remove(&self, object: Self::V, key: Key);
    /// Indices in order, then names and then symbols, each as they were added.
    fn own_keys(&self, object: Self::V, out: &mut Vec<Key>);
    /// An array's `length`.
    fn length(&self, array: Self::V) -> u32;
    /// Sets it, and forgets every index at or above it.
    fn set_length(&self, array: Self::V, length: u32);
    fn length_writable(&self, array: Self::V) -> bool;
    fn freeze_length(&self, array: Self::V);

    /// Lends the row an object keeps its elements in, so that many can be read with no property lookup for each:
    /// `row[i]` is the value of its own property `i`, a data property that is writable, enumerable and configurable,
    /// or the hole where it has none. It has none past the end of the row either, whatever `length` says.
    ///
    /// `None` when the row would not say all there is to know about the object's own index properties: one of them is
    /// an accessor, is not writable, enumerable and configurable (a frozen or sealed array), or is kept elsewhere; or
    /// the object answers for them itself (a string wrapper, an arguments object that shares its parameters, a typed
    /// array, a proxy). A store may always answer `None`, as this body does.
    ///
    /// What a caller keeps to:
    ///
    /// - `f` neither allocates in the store, nor changes anything in it, nor runs the program's code. The row is gone
    ///   when `f` returns.
    /// - A hole and an index past the end are looked up the general way: a prototype may have the property.
    /// - After any code of the program has run (a callback, a getter), the row is asked for again.
    fn with_elements<R>(&self, _object: Self::V, _f: impl FnOnce(&[Self::V]) -> R) -> Option<R> {
        None
    }

    /// The number of the global named by this interned string; its value is the hole until something defines it.
    fn global(&self, atom: u32) -> u32;
    /// The value, or the hole when the global is missing or is not a plain data property.
    fn global_get(&self, global: u32) -> Self::V;
    /// Stores into a global that exists as a writable data property; `false` otherwise, and nothing is stored.
    fn global_put(&self, global: u32, value: Self::V) -> bool;

    /// The exception on its way to a handler.
    fn set_pending(&self, value: Self::V);
    fn take_pending(&self) -> Self::V;
}
