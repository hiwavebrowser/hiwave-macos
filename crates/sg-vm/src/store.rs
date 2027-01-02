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
    fn from_value_bits(_bits: u64) -> Option<Self> {
        None
    }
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
    // From here on a variant is a brand only, unless it says otherwise: to a store an ordinary object whose `class`
    // answers with it. New variants go at the end.
    /// Slot 0 is the object iterated, `undefined` once it is finished; 1 the next index; 2 what it gives (keys 0,
    /// values 1, entries 2).
    ArrayIterator,
    /// Slot 0 is the string, `undefined` once it is finished; 1 where its next character starts.
    StringIterator,
    /// What `JSON.rawJSON` makes. No slots: the text is its own frozen property.
    RawJson,
    /// Slot 0 is the time, a number.
    Date,
    /// These two are more than a brand: the store keeps a table with them, see `Store::table_put`.
    Map,
    Set,
    /// Slot 0 is the map iterated, `undefined` once it is finished; 1 and 2 are the `number` and `place` of its
    /// [`Cursor`]; 3 what it gives, as in an array's iterator.
    MapIterator,
    SetIterator,
    /// What `map` and the other lazy methods of an iterator return, and `Iterator.concat`: eight slots, which
    /// `iterator/helper.rs` in sg-builtins describes.
    IteratorHelper,
    /// What `Iterator.from` puts around an iterator from elsewhere: slot 0 is that, and 1 its `next`.
    WrappedIterator,
    /// Slot 0 is its bytes, see `Store::new_bytes`.
    ArrayBuffer,
    /// Three slots, which `promise/state.rs` in sg-builtins describes.
    Promise,
    /// Slot 0 is what it will dispose of, as `disposable.rs` in sg-builtins describes, `undefined` once it is disposed.
    DisposableStack,
    /// These four are described in `weak.rs` of sg-builtins. One slot each: a map with the entries, a set with them, the
    /// target, and a set.
    WeakMap,
    WeakSet,
    WeakRef,
    FinalizationRegistry,
    /// What a call of a generator function makes: five slots, which `generator.rs` describes.
    Generator,
    /// What `console.createTask` makes.
    ConsoleTask,
    /// As `DisposableStack`.
    AsyncDisposableStack,
    /// The typed arrays: a class for each kind of element. Their slots are in [`crate::typed`].
    Uint8Array,
    Int8Array,
    Uint16Array,
    Int16Array,
    Uint32Array,
    Int32Array,
    Uint8ClampedArray,
    Float32Array,
    Float64Array,
    Float16Array,
    /// Two slots, which `intl/number_format.rs` in sg-builtins describes.
    NumberFormat,
    /// Its slots are a typed array's; the buffer is always there.
    DataView,
    /// Two slots, which `intl/plural_rules.rs` in sg-builtins describes.
    PluralRules,
    /// One slot: the language tag, in its canonical form.
    Locale,
    /// Slot 0 is the pattern's text as it was given, 1 the flags as a number, 2 the library's.
    RegExp,
    /// Slot 0 is the target, 1 the handler; both `null` once revoked. Left out of `stores_its_indices`.
    Proxy,
    /// Callable HTML collection with the web legacy [[IsHTMLDDA]] internal slot.
    HtmlDda,
    /// Slot 0 is the matcher, `undefined` once finished; 1 the string; 2 flags (bit 0 global, bit 1 unicode).
    RegExpStringIterator,
    /// One slot for the locale, type and style of Intl.ListFormat.
    ListFormat,
    /// Packed English sort settings and the cached bound comparison.
    Collator,
    /// A module's namespace object, which `interp/module/namespace.rs` describes.
    Namespace,
    /// Locale, width and numeric option packed in slot zero.
    RelativeTimeFormat,
    /// One packed slot for English display name options.
    DisplayNames,
    /// 64-bit signed/unsigned BigInt typed arrays.
    BigInt64Array,
    BigUint64Array,
    /// What a call of an `async function*` makes: seven slots, see `async_gen.rs`.
    AsyncGenerator,
    /// Locale and granularity.
    Segmenter,
    /// Original string, packed boundaries and granularity.
    Segments,
    /// Segments and next boundary index.
    SegmentIterator,
    /// Slot 0 is its bytes, see `Store::new_bytes`.
    SharedArrayBuffer,
    /// Five slots: packed options, locale, timeZone, calendar|numberingSystem, cached bound format.
    DateTimeFormat,
    /// Three slots: packed styles/displays/fractionalDigits, locale, numberingSystem.
    DurationFormat,
    /// Host-data-backed Temporal built-ins (`temporal_rs`).
    TemporalInstant,
    TemporalDuration,
    TemporalPlainDate,
    TemporalPlainTime,
    TemporalPlainDateTime,
    TemporalPlainYearMonth,
    TemporalPlainMonthDay,
    TemporalZonedDateTime,
    /// Slot 0 is the target realm id (`i32`).
    ShadowRealm,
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
    /// The slots of a regular expression.
    pub const REGEXP_SLOTS: u8 = 3;

    /// Whether the index properties of such an object are the ones stored with it and no others, so that a store that
    /// finds none stored knows there is none. The classes it is true of are listed, and a new one is not among them
    /// until somebody adds it: for a proxy or a typed array, nothing stored proves nothing.
    pub const fn stores_its_indices(self) -> bool {
        use Class::*;
        matches!(
            self,
            Ordinary | Array | Function | Error | Boolean | Number | Symbol | BigInt | Global | ArrayIterator
                | StringIterator | RegExpStringIterator | RawJson | Date | Map | Set | MapIterator | SetIterator | IteratorHelper
                | WrappedIterator | ArrayBuffer | SharedArrayBuffer | Promise
        )
    }
}

/// What calling an object runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Callable<V> {
    /// Function `code` of the program, and the realm it was created in. An arrow function brings the `this` it was
    /// created with.
    Script { code: u32, realm: u16, this: Option<V> },
    /// Native code, by its number, and the realm the function was created in: what [`Store::function_realm`]
    /// says of it, told with the same read.
    Native { code: u32, realm: u32 },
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
    THEN = "then",
    LAST_INDEX = "lastIndex",
    EXEC = "exec",
    SOURCE = "source",
    FLAGS = "flags",
    DOT_ALL = "dotAll",
    GLOBAL = "global",
    HAS_INDICES = "hasIndices",
    IGNORE_CASE = "ignoreCase",
    MULTILINE = "multiline",
    STICKY = "sticky",
    UNICODE = "unicode",
    UNICODE_SETS = "unicodeSets",
    GROUPS = "groups",
    INDICES = "indices",
    HAS = "has",
    OWN_KEYS = "ownKeys",
    APPLY = "apply",
    CONSTRUCT = "construct",
    GET_PROTOTYPE_OF = "getPrototypeOf",
    SET_PROTOTYPE_OF = "setPrototypeOf",
    IS_EXTENSIBLE = "isExtensible",
    PREVENT_EXTENSIONS = "preventExtensions",
    GET_OWN_PROPERTY_DESCRIPTOR = "getOwnPropertyDescriptor",
    DEFINE_PROPERTY = "defineProperty",
    DELETE_PROPERTY = "deleteProperty",
}

/// Where a walk through a table goes on: at the first entry whose number is not below `number`. An entry's number says
/// when it was added, counting from the table's making and never starting again, so the walk is right whatever is
/// added, deleted or cleared meanwhile. `place` is the store's hint where to look first, and may be wrong.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub number: u64,
    pub place: u32,
}

/// What became of an entry on its way into a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Put {
    Done,
    /// The table takes no further key ([`Room`]). It is as it was.
    Full,
}

/// What a store says of bytes ([`Store::new_bytes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BytesInfo {
    pub length: u64,
    /// The longest they can be made, if they were made to change their length.
    pub maximum: Option<u64>,
    /// They were given to others: the length is 0 for good, and so is a maximum.
    pub detached: bool,
}

/// How large a table is. A deleted entry keeps its place until the table is made anew, and a table at its largest
/// refuses a key when its places are used up, so a program with very many entries sees these rules: they are the ones
/// Chrome's answers follow, and every store follows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    /// How many entries there is a place for: 0, or a power of two.
    pub places: u32,
    /// Places taken since the table was made, by entries that were deleted as well.
    pub used: u32,
    pub live: u32,
}

impl Room {
    pub const NONE: Room = Room { places: 0, used: 0, live: 0 };
    /// The places of the smallest table and of the largest.
    pub const LEAST: u32 = 4;
    pub const MOST: u32 = 1 << 24;

    /// The places a table needs for one more entry, given that none may have more than `most`: as many as it has
    /// while one is free. `None` when it is full. Other than the table has now, or none free: it is made anew, with
    /// the live entries alone.
    pub fn for_one_more(self, most: u32) -> Option<u32> {
        if self.used < self.places {
            Some(self.places)
        } else if self.places == 0 {
            Some(Room::LEAST.min(most))
        } else if self.used - self.live >= self.places / 2 {
            Some(self.places)
        } else {
            self.places.checked_mul(2).filter(|&places| places <= most)
        }
    }

    /// The places a table should have after an entry was deleted.
    pub fn after_deletion(self) -> u32 {
        if self.live < self.places / 4 && self.places > Room::LEAST {
            self.places / 2
        } else {
            self.places
        }
    }
}

pub use sg_jit::{
    CallIc, CallIcSlot, PropIc, PropIcSlot, CALL_IC_LEXICAL, CALL_IC_NEEDS_THIS_OBJ, IC_ARRAY_LENGTH, IC_ELEM_DENSE,
    IC_ELEM_TYPED, IC_EMPTY, IC_FLAG_OVERFLOW, IC_FLAG_WRITABLE, IC_KEYED_OWN_INLINE, IC_KEYED_OWN_OVERFLOW, IC_OWN_INLINE,
    IC_OWN_OVERFLOW, IC_PROTO_DATA, IC_PROTO_GETTER, IC_PROTO_MISSING, IC_PROTO_SETTER, IC_TRANSITION_INLINE,
    IC_TRANSITION_OVERFLOW,
};

/// The most bytes a store lets one buffer have. A program can see where that ends, so it is the same in every store.
pub const MOST_BYTES: u64 = 1 << 30;

/// The heap and object model as the interpreter sees them.
///
/// The contract every store keeps, and every caller may rely on:
///
/// - Only the methods that return `Result<_, OutOfMemory>`, and [`Store::table_remove`], may collect, and a collection
///   may move everything.
/// - Those methods take the values they need as cells of the register stack, which the collector rewrites; every
///   other value a caller holds is stale afterwards.
/// - Every other method never collects.
/// - The closure given to [`Store::with_string`] or [`Store::with_bigint`] never allocates.
pub trait Store {
    type V: Word;

    /// Whether this store keeps the tables of maps and sets. In one that does not, making a [`Class::Map`] or
    /// [`Class::Set`] stops the program, so its `table_` methods are never called.
    const TABLES: bool;

    /// The register stack. The collector reads and rewrites the part below `top`, so all of that must be valid.
    fn registers(&self) -> &[Cell<Self::V>];
    fn set_top(&self, top: usize);
    fn top(&self) -> usize;

    fn new_string(&self, units: &[u16]) -> Result<Self::V, OutOfMemory>;
    /// Concatenates two rooted string values directly without an intermediate copy when supported.
    fn concat_strings(&self, a: &Cell<Self::V>, b: &Cell<Self::V>) -> Result<Self::V, OutOfMemory> {
        let mut units = Vec::new();
        self.with_string(a.get(), |u| units.extend_from_slice(u));
        self.with_string(b.get(), |u| units.extend_from_slice(u));
        self.new_string(&units)
    }
    /// Reads a string's code units.
    fn with_string<R>(&self, string: Self::V, f: impl FnOnce(&[u16]) -> R) -> R;
    /// A BigInt: its sign and its magnitude as 64-bit limbs, the least significant first and the last not zero. Zero has
    /// no limbs and is not negative. There are never more than `sg_bigint::MAX_LIMBS`.
    fn new_bigint(&self, negative: bool, limbs: &[u64]) -> Result<Self::V, OutOfMemory>;
    /// Reads a BigInt as [`Store::new_bigint`] was given it.
    fn with_bigint<R>(&self, bigint: Self::V, f: impl FnOnce(bool, &[u64]) -> R) -> R;
    /// Keeps a new BigInt for good, for a constant of a program: a number for [`Store::atom`].
    fn keep_bigint(&self, negative: bool, limbs: &[u64]) -> Result<u32, OutOfMemory>;
    /// A symbol that is the same as no other. `description` holds a string or `undefined`. Symbols are numbered from
    /// 0 in the order they are made, going up by one, so the order the realm makes the well-known ones in fixes
    /// their keys ([`Key::ITERATOR`] and the rest). `OutOfMemory` also when the numbers run out.
    ///
    /// A number is never given to a second symbol. A [`Key`] is plain data that callers keep where no store sees
    /// it (a list of an object's keys while a getter runs, the key of a symbol that only a `@@toPrimitive`
    /// returned), so a key in a caller's hands counts as a use of its number like any value or property does.
    fn new_symbol(&self, description: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
    /// A host-private symbol whose key is [`Key::Private`]: never listed in `own_keys` and never forwarded to
    /// Proxy traps. `description` holds a string or `undefined`.
    fn new_private_symbol(&self, description: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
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
    /// Permanently pins `atom` so safe-point metadata sweeps never reclaim it (e.g. bytecode constants and names).
    fn pin_atom(&self, _atom: u32) {}
    /// Sweeps dead metadata (shapes, unreferenced dynamic atoms, and collected dynamic symbols) at a safe point.
    fn sweep_metadata(&self) {}
    /// The string or BigInt kept under this number.
    fn atom(&self, atom: u32) -> Self::V;

    /// `slots` holes inside `outer`: an environment, or a function that stands for the one it closed over.
    fn new_env(&self, outer: &Cell<Self::V>, slots: u16) -> Result<Self::V, OutOfMemory>;
    fn copy_env(&self, env: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
    fn env_get(&self, env: Self::V, depth: u8, slot: u16) -> Self::V;
    fn env_set(&self, env: Self::V, depth: u8, slot: u16, value: Self::V);

    /// A function object with no properties. `env` as for [`Store::new_env`].
    fn new_function(&self, code: u32, env: &Cell<Self::V>, this: Option<&Cell<Self::V>>, proto: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
    /// A function object that runs native code, with `slots` internal slots of `undefined`.
    fn new_native(&self, native: u32, proto: &Cell<Self::V>, slots: u8) -> Result<Self::V, OutOfMemory> {
        self.new_native_as(native, proto, Class::Function, slots)
    }
    fn new_native_as(&self, native: u32, proto: &Cell<Self::V>, class: Class, slots: u8) -> Result<Self::V, OutOfMemory>;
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
    /// `object[index] = value`, for the receiver itself, where a look at the object and at what it inherits from shows
    /// that nothing but the store of one plain element comes of it. `true` when that is done. `false` when it is not
    /// so, or the store did not find out: then nothing has changed, and the caller goes the general way. A store may
    /// always answer `false`, as this body does.
    ///
    /// It may answer `true` in two cases only:
    ///
    /// - The object has `index` as a data property that is writable, enumerable and configurable. Its value is
    ///   replaced; what the object inherits is not asked.
    /// - The object is an array without a property `index`, and `index` is below its `length` or equal to it. The new
    ///   element gets the attributes an assignment gives, and `length` becomes `index + 1` if it was `index`. For this
    ///   the array is extensible, its `length` is writable if it has to change, and no object it inherits from has a
    ///   property `index` or answers for its indices itself. `index` is less than 2^32 - 1.
    ///
    /// An object that answers for its indices itself always gets `false`: a string wrapper, an arguments object that
    /// shares its parameters, a typed array, a proxy. The same goes for an array that inherits from one. Such an object
    /// may have nothing stored, so each object's class is asked too: [`Class::stores_its_indices`].
    ///
    /// It may collect whatever it answers. None of the program's code runs, and apart from making room for the elements
    /// the work does not depend on how many there are.
    fn put_element(&self, _object: &Cell<Self::V>, _index: u32, _value: &Cell<Self::V>) -> Result<bool, OutOfMemory> {
        Ok(false)
    }
    fn remove(&self, object: Self::V, key: Key);
    /// Indices in order, then names and then symbols, each as they were added.
    fn own_keys(&self, object: Self::V, out: &mut Vec<Key>);
    /// An array's `length`.
    fn length(&self, array: Self::V) -> u32;
    /// Sets it, and forgets every index at or above it.
    fn set_length(&self, array: Self::V, length: u32);
    /// The highest index at or above `from` that is an own property and not configurable.
    fn last_fixed_index(&self, array: Self::V, from: u32) -> Option<u32> {
        let mut keys = Vec::new();
        self.own_keys(array, &mut keys);
        keys.into_iter().rev().find_map(|key| match key {
            Key::Index(i) if i >= from && self.own(array, key).is_some_and(|p| !p.attrs.configurable()) => Some(i),
            _ => None,
        })
    }
    fn length_writable(&self, array: Self::V) -> bool;
    fn freeze_length(&self, array: Self::V);

    /// Lends the row an object keeps its elements in, so that many can be read with no property lookup for each. A value
    /// in `row[i]` is that of the object's own property `i`, a data property that is writable, enumerable and
    /// configurable.
    ///
    /// A hole in the row means: look it up the general way. It says nothing about whether the property exists. The
    /// object may keep it elsewhere (an accessor, an element that is not writable, enumerable and configurable, one far
    /// past the others), or a prototype may have it. The same goes for an index past the end of the row, whatever
    /// `length` says.
    ///
    /// `None` when the object answers for its index properties itself: a string wrapper, an arguments object that shares
    /// its parameters, a typed array, a proxy. A store may always answer `None`, as this body does.
    ///
    /// What a caller keeps to:
    ///
    /// - `f` neither allocates in the store, nor changes anything in it, nor runs the program's code. The row is gone
    ///   when `f` returns.
    /// - After any code of the program has run (a callback, a getter), the row is asked for again.
    fn with_elements<R>(&self, _object: Self::V, _f: impl FnOnce(&[Self::V]) -> R) -> Option<R> {
        None
    }

    // The table of a [`Class::Map`] or [`Class::Set`]: entries of a key and a value, in the order they were added.
    // Two keys are the same when they are the same value, but for this: numbers are compared as numbers, whatever
    // form they have, with 0 the same as -0 and NaN the same as itself; strings by their units; bigints by value.
    /// How many entries it has.
    fn table_len(&self, table: Self::V) -> u32;
    /// The value stored with a key.
    fn table_get(&self, table: Self::V, key: Self::V) -> Option<Self::V>;
    /// Stores `value` with `key`: in the entry that has the key, which keeps its place and its key, or in a new last
    /// one. -0 becomes 0 as a key. After `OutOfMemory` the table is as it was.
    fn table_put(&self, table: &Cell<Self::V>, key: &Cell<Self::V>, value: &Cell<Self::V>) -> Result<Put, OutOfMemory>;
    /// Deletes the entry with this key, if there is one. This may allocate, as a method that returns a `Result` may;
    /// when there is no memory, the table only stays larger than it need be.
    fn table_remove(&self, table: &Cell<Self::V>, key: &Cell<Self::V>) -> bool;
    /// Deletes every entry. The numbers of later ones go on from here.
    fn table_clear(&self, table: Self::V);
    /// The next entry from the cursor on, as its key and value, and the cursor for the one after it.
    fn table_next(&self, table: Self::V, from: Cursor) -> Option<(Self::V, Self::V, Cursor)>;

    // Bytes: what is behind an `ArrayBuffer`. They are a value of their own, which points into the heap and lives in
    // a slot or register like any other, but is no object of the program and takes no other method than these.
    /// `length` zero bytes, whose length can be changed later if there is a `maximum`. That takes no
    /// memory, but there is a limit to what all of them come to. `OutOfMemory` is an answer here, not the end of the
    /// program: the store refuses what is too long for it.
    fn new_bytes(&self, length: u64, maximum: Option<u64>) -> Result<Self::V, OutOfMemory>;
    fn bytes_info(&self, bytes: Self::V) -> BytesInfo;
    /// Whether JS may detach/transfer these bytes (`false` for externally borrowed memory such as WebAssembly).
    fn is_bytes_transferable(&self, _bytes: Self::V) -> bool { true }
    /// Changes the length; new bytes are zero, also where there were others before. `Ok(false)`, and nothing changes,
    /// without a maximum, above it, and when they are detached.
    fn set_bytes_length(&self, bytes: &Cell<Self::V>, length: u64) -> Result<bool, OutOfMemory>;
    /// Moves the bytes to new ones of this length, which end early or go on with zeros, and detaches the old. `Ok(None)`
    /// if they were detached already. After `OutOfMemory` they are as they were.
    fn transfer_bytes(&self, bytes: &Cell<Self::V>, length: u64, maximum: Option<u64>) -> Result<Option<Self::V>, OutOfMemory>;
    /// Copies `count` bytes from one place to another, which may overlap. `false`, and nothing is copied, if either
    /// ends before that.
    fn copy_bytes(&self, from: (Self::V, u64), to: (Self::V, u64), count: u64) -> bool;
    /// The `N` bytes from `at`, or `None` if they end before that.
    fn read_bytes<const N: usize>(&self, bytes: Self::V, at: u64) -> Option<[u8; N]>;
    /// Stores `value` from `at` on; `false`, and nothing is stored, if they end before that.
    fn write_bytes<const N: usize>(&self, bytes: Self::V, at: u64, value: [u8; N]) -> bool;

    /// The number of the global named by this interned string; its value is the hole until something defines it.
    fn global(&self, atom: u32) -> u32;
    /// The value, or the hole when the global is missing or is not a plain data property.
    fn global_get(&self, global: u32) -> Self::V;
    /// Stores into a global that exists as a writable data property; `false` otherwise, and nothing is stored.
    fn global_put(&self, global: u32, value: Self::V) -> bool;
    /// Whether the active realm has a top-level lexical binding (`let`/`const`/`class`) for `global`.
    fn global_has_lex(&self, global: u32) -> bool;
    /// Status of the active realm's global lexical binding: `0` = none, `1` = TDZ (`Hole`), `2` = initialized `const`.
    fn global_lex_status(&self, global: u32) -> u8;
    /// Declares a global lexical binding in TDZ (`immutable = true` for `const`).
    fn global_declare_lex(&self, global: u32, immutable: bool);
    /// Initializes an existing global lexical binding (including `const`) to `value`.
    fn global_init_lex(&self, global: u32, value: Self::V);

    /// The exception on its way to a handler.
    fn set_pending(&self, value: Self::V);
    fn take_pending(&self) -> Self::V;

    /// Keeps `value` rooted until [`Store::unpin`], returning its handle number.
    fn pin(&self, value: Self::V) -> u32;
    /// The value kept under `handle`, updated across collections.
    fn pinned(&self, handle: u32) -> Self::V;
    /// Replaces the value kept under `handle`.
    fn set_pinned(&self, handle: u32, value: Self::V);
    /// Releases `handle` so the collector no longer roots its value.
    fn unpin(&self, handle: u32);

    /// The realm a function object (script or native) was created in.
    fn function_realm(&self, function: Self::V) -> u32;
    /// The realm currently loaded in registers `0..intrinsic::FLOOR`.
    fn active_realm(&self) -> u32;
    /// Allocates a new realm slot with empty per-realm registers and globals, returning its ID. An ID is never used
    /// again, and a function has 16 bits for its own: `None` when they are used up.
    fn new_realm(&self) -> Option<u32>;
    /// Swaps per-realm registers and active globals to `realm`.
    fn switch_realm(&self, realm: u32);
    /// Releases `realm`'s registers and globals so GC can reclaim them. Must not be 0 or active.
    fn drop_realm(&self, realm: u32);
    /// The `GLOBAL` object of `realm`, whether active or inactive.
    fn realm_global(&self, realm: u32) -> Self::V;

    /// Allocates an object with an attached Rust payload whose drop is queued until [`Store::release_finalized`].
    fn alloc_host(
        &self,
        proto: &Cell<Self::V>,
        class: Class,
        slots: u8,
        payload: Box<dyn std::any::Any>,
    ) -> Result<Self::V, OutOfMemory>;
    /// Borrows the Rust payload attached to `object`, or `None` if it is not a host-data object or was taken.
    fn with_host_data<R>(&self, object: Self::V, f: impl FnOnce(&dyn std::any::Any) -> R) -> Option<R>;
    /// Detaches and returns the Rust payload owned by `object`.
    fn take_host_data(&self, object: Self::V) -> Option<Box<dyn std::any::Any>>;
    /// How many collected host payloads await safe-point release.
    fn pending_finalizers(&self) -> usize;
    /// Drops all collected host payloads at a safe point and returns how many were released.
    fn release_finalized(&self) -> usize;

    /// Takes ownership of a Rust `Vec<u8>` as a bytes backing without copying.
    fn take_bytes(&self, bytes: Vec<u8>) -> Result<Self::V, OutOfMemory>;
    /// Total external buffer bytes currently accounted outside the JS heap spaces.
    fn external_bytes(&self) -> usize;
    /// Forces a full garbage collection.
    fn collect(&self);

    /// WeakMap lookup (returns `None` if absent or if the key was collected).
    fn weak_map_get(&self, map: Self::V, key: Self::V) -> Option<Self::V>;
    /// WeakMap insert/update using an ephemeron entry.
    fn weak_map_set(&self, map: &Cell<Self::V>, key: &Cell<Self::V>, value: &Cell<Self::V>) -> Result<(), OutOfMemory>;
    /// WeakMap delete; returns whether a live entry existed.
    fn weak_map_delete(&self, map: Self::V, key: Self::V) -> bool;

    /// WeakSet membership check.
    fn weak_set_has(&self, set: Self::V, key: Self::V) -> bool;
    /// WeakSet insert using a weak cell.
    fn weak_set_add(&self, set: &Cell<Self::V>, key: &Cell<Self::V>) -> Result<(), OutOfMemory>;
    /// WeakSet delete; returns whether a live entry existed.
    fn weak_set_delete(&self, set: Self::V, key: Self::V) -> bool;

    /// Allocates a `WeakRef` weak cell for `target` and adds `target` to the current turn's `KeepDuringJob` set.
    fn new_weak_ref(&self, target: &Cell<Self::V>) -> Result<Self::V, OutOfMemory>;
    /// Reads a `WeakRef` cell; if still live, adds its target to `KeepDuringJob` and returns `Some(target)`.
    fn weak_ref_deref(&self, cell: Self::V) -> Option<Self::V>;
    /// Clears the `KeepDuringJob` set at the end of a turn.
    fn clear_kept_objects(&self);

    /// Allocates a `FinalizationRegistry` weak cell (`notify = true`) tracking `target` with `registry` and `held`.
    fn new_finalizer_cell(
        &self,
        target: &Cell<Self::V>,
        registry: &Cell<Self::V>,
        held: &Cell<Self::V>,
    ) -> Result<Self::V, OutOfMemory>;
    /// Cancels a `FinalizationRegistry` cell (for `unregister`). Returns `true` if it was still active.
    fn cancel_finalizer_cell(&self, cell: Self::V) -> bool;
    /// Whether a `FinalizationRegistry` cell is still active (neither cancelled nor drained).
    fn is_finalizer_live(&self, cell: Self::V) -> bool;
    /// Drains cleared `notify = true` cells from the heap into the store's GC-rooted pending cleanup queue.
    fn drain_cleared_finalizers(&self);
    /// Pops one `(registry, held)` pair from the GC-rooted pending cleanup queue.
    fn pop_pending_cleanup(&self) -> Option<(Self::V, Self::V)>;

    /// Monotonic epoch bumped whenever dead `ShapeId`s are reclaimed so inline caches can invalidate.
    fn shape_epoch(&self) -> u64 {
        0
    }

    /// Direct access to the NaN-boxed `sg_value::Value` register stack when `Self::V` is `sg_value::Value`.
    fn value_registers(&self) -> Option<&[Cell<sg_value::Value>]> {
        None
    }

    /// Active nursery address range `[start, end)` for JIT write-barrier checks.
    fn nursery_range(&self) -> (u64, u64) {
        (0, 0)
    }

    /// Runs the generational write barrier after JIT code wrote `value` into `slot` of `object`.
    fn jit_write_barrier(&self, _object: Self::V, _slot: u32, _value: Self::V) {}

    /// Low 32-bit `ShapeId` of `object`, or `0` if not an object / unsupported store.
    fn object_shape(&self, _object: Self::V) -> u32 {
        0
    }

    /// Fast inline-cached property read using `ic`. Returns `None` on IC miss.
    fn ic_get(&self, _object: Self::V, _ic: PropIc) -> Option<Self::V> {
        None
    }

    /// Fast inline-cached property write using `ic`. Returns `false` on IC miss.
    fn ic_set(&self, _object: Self::V, _ic: PropIc, _value: Self::V) -> bool {
        false
    }

    /// Fast inline-cached `DefineProp` (`Attrs::DATA`) using `ic`. Returns `false` on IC miss.
    fn ic_define(&self, _object: Self::V, _ic: PropIc, _value: Self::V) -> bool {
        false
    }

    /// Computes a cacheable [`PropIc`] for reading `key` from `object`, if eligible.
    fn ic_plan_get(&self, _object: Self::V, _key: Key) -> Option<PropIc> {
        None
    }

    /// Computes a cacheable [`PropIc`] for writing `key` to `object` (either existing writable own property,
    /// inline/overflow shape transition from `from_shape`, or own/prototype setter), if eligible.
    fn ic_plan_set(&self, _object: Self::V, _from_shape: u32, _key: Key) -> Option<PropIc> {
        None
    }

    /// Computes a cacheable [`PropIc`] for `Op::DefineProp` (`Attrs::DATA`) on `object` from `from_shape`.
    fn ic_plan_define(&self, _object: Self::V, _from_shape: u32, _key: Key) -> Option<PropIc> {
        None
    }

    /// Fast dense element read for `object[index]` on plain `Array`/`Ordinary` objects.
    fn ic_get_elem(&self, _object: Self::V, _index: u32) -> Option<Self::V> {
        None
    }

    /// Fast in-capacity append for `array[array.length] = value` on a clean dense `Class::Array`.
    fn ic_append_elem(&self, _object: Self::V, _index: u32, _value: Self::V) -> bool {
        false
    }

    /// Fast single-element `Array.prototype.push` on a clean dense `Class::Array`; returns `Some(new_len)`.
    fn push_element(&self, _object: &Cell<Self::V>, _value: &Cell<Self::V>) -> Result<Option<u32>, OutOfMemory> {
        Ok(None)
    }

    /// Fast `Array.prototype.pop` on a dense non-dictionary `Class::Array` with writable `length`.
    fn pop_element(&self, _object: &Cell<Self::V>) -> Option<Self::V> {
        None
    }

    /// Fast in-place dense element overwrite for `object[index] = value` on plain `Array`/`Ordinary` objects.
    fn ic_set_elem(&self, _object: Self::V, _index: u32, _value: Self::V) -> bool {
        false
    }

    /// Computes a dense-element [`PropIc`] for `object` (`Class::Array` or `Class::Ordinary`) for JIT fast paths.
    fn ic_plan_elem(&self, _object: Self::V) -> Option<PropIc> {
        None
    }

    /// Fast string-keyed own property read using `ic` (`IC_KEYED_OWN_INLINE` / `IC_KEYED_OWN_OVERFLOW`).
    fn ic_get_keyed(&self, _object: Self::V, _key: Self::V, _ic: PropIc) -> Option<Self::V> {
        None
    }

    /// Fast string-keyed own property write using `ic` (`IC_KEYED_OWN_INLINE` / `IC_KEYED_OWN_OVERFLOW`).
    fn ic_set_keyed(&self, _object: Self::V, _key: Self::V, _ic: PropIc, _value: Self::V) -> bool {
        false
    }

    /// Computes a string-keyed [`PropIc`] for reading `object[key]` when `key` is a cached string atom.
    fn ic_plan_keyed_get(&self, _object: Self::V, _key: Self::V) -> Option<PropIc> {
        None
    }

    /// Computes a string-keyed [`PropIc`] for overwriting `object[key]` when `key` is a cached string atom.
    fn ic_plan_keyed_set(&self, _object: Self::V, _key: Self::V) -> Option<PropIc> {
        None
    }

    /// Appends non-symbol, non-private `(key, enumerable)` pairs of an ordinary-key object in `for-in` order.
    /// Returns `true` if handled directly, or `false` to fall back to `own_keys` + `own_property`.
    fn own_for_in_keys(&self, _object: Self::V, _out: &mut Vec<(Key, bool)>) -> bool {
        false
    }

    /// Fast-path furnishing of a newly allocated `Class::Function` (`length`, `name`, and optional `prototype`
    /// with `constructor`) using pre-cached shapes. Returns `Ok(false)` to fall back to `define_data`.
    fn furnish_function(
        &self,
        _function: &Cell<Self::V>,
        _length: u16,
        _name: u32,
        _obj_proto: Option<&Cell<Self::V>>,
    ) -> Result<bool, OutOfMemory> {
        Ok(false)
    }

    /// Fast-path allocation of a `Class::Arguments` object with pre-cached shape (`length`, `callee`,
    /// `[Symbol.iterator]`) and dense elements copied from `args`. Returns `Ok(None)` to fall back.
    fn new_arguments(
        &self,
        _proto: &Cell<Self::V>,
        _callee_or_thrower: &Cell<Self::V>,
        _array_values: &Cell<Self::V>,
        _mapped: bool,
        _args: &[Cell<Self::V>],
    ) -> Result<Option<Self::V>, OutOfMemory> {
        Ok(None)
    }

    /// Borrows the dense elements slice of an unmapped `Class::Arguments` object (`slot(1)` undefined),
    /// returning `None` if it is mapped, sparse/dictionary, or not `Class::Arguments`.
    fn with_dense_arguments<R>(&self, _object: Self::V, _f: impl FnOnce(&[Self::V]) -> R) -> Option<R> {
        None
    }

    /// Converts a string value to a property [`Key`] (`Key::Index` or interned `Key::Name`), allowing
    /// stores to cache the resolved key directly on the string object without copying or hashing.
    fn string_key(&self, string: &Cell<Self::V>) -> Result<Key, OutOfMemory> {
        let units = self.with_string(string.get(), <[u16]>::to_vec);
        match index_of(&units) {
            Some(i) => Ok(Key::Index(i)),
            None => self.intern(&units).map(Key::Name),
        }
    }

    /// Packed `TAG` int32 for a non-arrow script function belonging to `realm`, used by JIT direct call ICs.
    fn script_function_tag(&self, _realm: u32) -> u32 {
        0
    }

    /// Which own properties `object` has, and where: the same answer twice means that none was added, removed or
    /// given other attributes in between. `None` when the store cannot tell.
    fn shape_now(&self, _object: Self::V) -> Option<ShapeNow> {
        None
    }

    /// The enumerable own properties of `object` in the order a script sees them, each with the place
    /// [`Store::listed_value`] reads. `None`, whatever `out` got, when it has elements, runs code to answer, or has
    /// something `what` cannot take from the places: the caller then goes key by key.
    fn listing(&self, _object: Self::V, _what: Listed, _out: &mut Vec<(Key, u32)>) -> Option<ShapeNow> {
        None
    }

    /// Whether no object `object` inherits from adds a key to a `for-in` loop over it. `false` if it is not known.
    fn inherits_no_names(&self, _object: Self::V) -> bool {
        false
    }

    /// The value at a place that [`Store::listing`] gave, while `object` still has the shape it answered with.
    fn listed_value(&self, _object: Self::V, _place: u32) -> Self::V {
        unreachable!("this store lists nothing")
    }

    /// The [`DESCRIPTOR_FIELDS`] of an ordinary object that inherits at most from `object_proto`, when no code can
    /// run to read them: all its own, and data. `None` when that is not so.
    fn descriptor_fields(&self, _object: Self::V, _object_proto: Self::V) -> Option<[Option<Self::V>; 6]> {
        None
    }

    /// An array of `values`, if there is room for one without a collection. It never collects.
    fn packed_array(&self, _proto: &Cell<Self::V>, _values: &[Cell<Self::V>]) -> Option<Self::V> {
        None
    }
}

/// See [`Store::shape_now`]. The number of a shape is used again after it was swept, so the count of sweeps is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapeNow {
    pub shape: i32,
    pub sweeps: i32,
}

/// What a [`Store::listing`] is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listed {
    /// The string keys alone.
    Names,
    /// Their values: a getter cannot be listed.
    Values,
    /// Everything `Object.assign` copies: neither can a symbol, nor what is not enumerable, which a setter of the target
    /// may make enumerable before its turn.
    Copy,
}

/// The fields of a property descriptor in the order `ToPropertyDescriptor` reads them.
pub const DESCRIPTOR_FIELDS: [Key; 6] =
    [names::ENUMERABLE, names::CONFIGURABLE, names::VALUE, names::WRITABLE, names::GET, names::SET];
