//! The registers below every frame: the realm's own objects, which are therefore always rooted. Every one of them is
//! in this file, with the first register and how many it takes. Two that overlap do not compile: the error names the
//! second.

/// The constants of one list, and the list itself.
macro_rules! registers {
    ($($(#[$note:meta])* $name:ident: $first:literal, $count:literal;)*) => {
        $($(#[$note])* pub const $name: usize = $first;)*
        pub(super) const TAKEN: &[(&str, usize, usize)] = &[$((stringify!($name), $first, $count)),*];
    };
}

/// The realm's.
pub mod intrinsic {
    registers! {
        GLOBAL: 0, 1;
        OBJECT_PROTO: 1, 1;
        FUNCTION_PROTO: 2, 1;
        ARRAY_PROTO: 3, 1;
        STRING_PROTO: 4, 1;
        NUMBER_PROTO: 5, 1;
        BOOLEAN_PROTO: 6, 1;
        SYMBOL_PROTO: 7, 1;
        BIGINT_PROTO: 8, 1;
        /// The first of the error prototypes, in the order of `ErrorKind::ALL`.
        ERROR_PROTO: 9, 7;
        /// `%ThrowTypeError%`: the one function behind every property that code may not use (`callee` of a strict
        /// function's arguments, `caller` and `arguments` of `Function.prototype`).
        THROW_TYPE_ERROR: 16, 1;
        /// Where a call keeps `new.target` while it makes the frame's objects.
        SCRATCH: 17, 1;
        /// The getter and the setter of the `stack` every error has: one pair for the realm. The library puts its
        /// functions here ([`crate::Scope::keep`]); in a realm without the library each stops the program.
        STACK_GETTER: 18, 1;
        STACK_SETTER: 19, 1;
        /// The getter of every property that stands for a built-in that is not there yet: reading one stops the program
        /// as unsupported. The library puts them there; a program's declaration has to know one from a getter of the
        /// program's own.
        NOT_BUILT: 20, 1;
        /// `Array.prototype.values`: every arguments object has it as its `Symbol.iterator`. The library puts its
        /// function here ([`crate::Scope::keep`]); in a realm without the library it is a function with the right name
        /// and length that stops the program when it is called.
        ARRAY_VALUES: 21, 1;
        /// An array with what the modules keep, once there is one: see `interp/module.rs`.
        MODULES: 107, 1;
        /// An array of the arrays that tagged templates give their functions, once there is one.
        TEMPLATES: 108, 1;
        /// The jobs that wait, `undefined` when there are none: see `jobs.rs`.
        FIRST_JOB: 109, 1;
        LAST_JOB: 110, 1;
    }
    /// Where the first frame starts.
    pub const FLOOR: usize = 111;
}

/// The built-in library's: its own objects that are not reachable from a global. They are between
/// [`intrinsic::ARRAY_VALUES`] and [`intrinsic::MODULES`].
pub mod kept {
    registers! {
        OBJECT: 22, 1;
        FUNCTION: 23, 1;
        ARRAY: 24, 1;
        /// `Error`, then the others in `ErrorKind::ALL`'s order.
        ERROR: 25, 7;
        /// `Object.prototype.toString` as the realm made it, whatever the property holds later.
        OBJECT_TO_STRING: 32, 1;
        /// The arrays `join` is at work on, outermost first.
        JOINING: 33, 1;
        /// `Symbol.for`'s registry: an object with a symbol by each key, and one with the key by each symbol.
        SYMBOL_BY_KEY: 34, 1;
        KEY_BY_SYMBOL: 35, 1;
        SUPPRESSED_ERROR_PROTO: 36, 1;
        DISPOSABLE_STACK_PROTO: 37, 1;
        /// Two registers for each part of the library, to use as its file sees fit: this one and the next. Not every
        /// part is built yet.
        DATE: 38, 2;
        GLOBAL: 40, 2;
        ASYNC_DISPOSABLE_STACK_PROTO: 42, 1;
        LOCALE: 43, 1;
        MAP: 44, 2;
        NUMBER: 46, 2;
        /// `Promise.prototype` and `Promise`.
        PROMISE: 48, 2;
        /// The prototypes of what an iterator's lazy methods and `Iterator.from` make.
        ITERATOR_HELPER_PROTO: 50, 1;
        WRAPPED_ITERATOR_PROTO: 51, 1;
        /// `RegExp.prototype`, and its `exec` as the realm made it.
        REGEXP: 52, 1;
        REGEXP_EXEC: 53, 1;
        SET: 54, 2;
        STRING: 56, 2;
        /// `%IteratorPrototype%` and `%ArrayIteratorPrototype%`.
        ITERATOR_PROTO: 58, 1;
        ARRAY_ITERATOR_PROTO: 59, 1;
        /// `Error.prototype.toString` as the realm made it, whatever the property holds later.
        ERROR_TO_STRING: 60, 1;
        AGGREGATE_ERROR_PROTO: 61, 1;
        BUFFER: 62, 1;
        /// The realm's intrinsic `eval` function, used to distinguish direct `eval(...)` from shadowed calls.
        EVAL: 63, 1;
        DATA_VIEW: 64, 1;
        /// `%AsyncGeneratorFunction.prototype%` and `%AsyncGeneratorPrototype%`.
        ASYNC_GENERATOR_FUNCTION_PROTO: 65, 1;
        ASYNC_GENERATOR_PROTO: 66, 1;
        /// The lists of rejected promises, see `promise/rejected.rs`.
        REJECTED: 67, 1;
        /// The prototypes of `WeakMap`, `WeakSet`, `WeakRef` and `FinalizationRegistry`.
        WEAK: 68, 4;
        /// `%TypedArray%.prototype.values`, which is its iterator too, and `%ArrayIteratorPrototype%.next`, as the realm made them.
        TYPED_VALUES: 72, 1;
        ARRAY_ITERATOR_NEXT: 73, 1;
        /// The prototypes of the twelve typed arrays, in the order of `typed::KINDS`.
        TYPED: 74, 12;
        /// The prototype of every generator function, and the one their `prototype` objects have.
        GENERATOR_FUNCTION_PROTO: 86, 1;
        GENERATOR_PROTO: 87, 1;
        /// The text of the last RegExp match, and what `RegExp.input` gives.
        REGEXP_SUBJECT: 88, 1;
        REGEXP_INPUT: 89, 1;
        /// The prototype of every async function (`%AsyncFunction.prototype%`).
        ASYNC_FUNCTION_PROTO: 90, 1;
        /// The `RegExp` constructor and `%RegExpStringIteratorPrototype%`.
        REGEXP_CONSTRUCTOR: 91, 1;
        REGEXP_ITERATOR_PROTO: 92, 1;
        LIST_FORMAT_PROTO: 93, 1;
        /// `%AsyncIteratorPrototype%`.
        ASYNC_ITERATOR_PROTO: 94, 1;
        /// `%SharedArrayBuffer.prototype%`.
        SHARED_BUFFER: 95, 1;
        /// Agent-wide `Atomics.waitAsync` waiter list.
        ATOMICS_WAITERS: 96, 1;
        /// The eight `Temporal.*.prototype` objects: Instant, Duration, PlainDate, PlainTime, PlainDateTime,
        /// PlainYearMonth, PlainMonthDay, ZonedDateTime.
        TEMPORAL: 97, 8;
        /// `%ShadowRealm.prototype%`.
        SHADOW_REALM: 105, 1;
        /// What `RegExp.prototype` had when the realm was made, to see whether the program changed it.
        REGEXP_MADE: 106, 1;
    }
}

/// Registers shared across every realm in one agent (symbol registry, job queue, rejection tracker, join stack).
pub const fn is_agent_register(slot: usize) -> bool {
    matches!(
        slot,
        kept::JOINING
            | kept::SYMBOL_BY_KEY
            | kept::KEY_BY_SYMBOL
            | kept::REJECTED
            | kept::ATOMICS_WAITERS
            | intrinsic::FIRST_JOB
            | intrinsic::LAST_JOB
    )
}

/// `taken` with the registers of `list` too. Panics with the name of one that is taken already or no register of the realm.
const fn claim(mut taken: [bool; intrinsic::FLOOR], list: &[(&str, usize, usize)]) -> [bool; intrinsic::FLOOR] {
    let mut i = 0;
    while i < list.len() {
        let (name, first, count) = list[i];
        let mut at = first;
        while at < first + count {
            if at >= intrinsic::FLOOR || taken[at] {
                panic!("{}", name);
            }
            taken[at] = true;
            at += 1;
        }
        i += 1;
    }
    taken
}

const _: [bool; intrinsic::FLOOR] = claim(claim([false; intrinsic::FLOOR], intrinsic::TAKEN), kept::TAKEN);

#[cfg(test)]
mod tests {
    use super::*;

    /// What `claim` says of one more list, `NEW`, when registers 3 and 4 are taken.
    fn with(first: usize, count: usize) -> Result<[bool; intrinsic::FLOOR], String> {
        std::panic::catch_unwind(|| claim(claim([false; intrinsic::FLOOR], &[("OLD", 3, 2)]), &[("NEW", first, count)]))
            .map_err(|panic| panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default())
    }

    #[test]
    fn no_register_is_given_twice() {
        // Every register of a list counts, not only the first; the last two go past the realm's.
        for (first, count) in [(3, 1), (4, 1), (2, 2), (0, 10), (intrinsic::FLOOR, 1), (intrinsic::FLOOR - 1, 2)] {
            assert_eq!(with(first, count).unwrap_err(), "NEW", "{first}, {count}");
        }
        let taken = with(5, 2).unwrap();
        assert_eq!((0..8).map(|at| taken[at]).collect::<Vec<_>>(), [false, false, false, true, true, true, true, false]);
        assert!(with(intrinsic::FLOOR - 1, 1).unwrap()[intrinsic::FLOOR - 1]);
    }

    #[test]
    fn the_library_s_are_between_the_realm_s() {
        for (name, first, count) in kept::TAKEN {
            assert!(*first > intrinsic::ARRAY_VALUES && first + count <= intrinsic::MODULES, "{name}");
        }
    }
}
