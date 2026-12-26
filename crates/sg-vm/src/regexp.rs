//! A regular expression as an object. What it matches is the library's.
use crate::registers::kept::REGEXP as REGEXP_PROTO;
use crate::store::names;
use crate::{Attrs, Class, Halt, Local, Scope, Store, Vm, Word};

impl<S: Store> Scope<'_, S> {
    /// A new regular expression of this text and these flags (`sg_regexp::Flags::bits`), which the caller has checked.
    pub fn regexp(&self, proto: Local, source: Local, flags: u8) -> Result<Local<'_>, Halt> {
        let regexp = self.object_with(proto, Class::RegExp, Class::REGEXP_SLOTS)?;
        self.set_slot(regexp, 0, source);
        self.set_slot(regexp, 1, self.int(flags.into()));
        // The first of its own names, so it is always in the same place.
        self.define(regexp, names::LAST_INDEX, self.int(0), Attrs::WRITABLE)?;
        Ok(regexp)
    }

    /// Whether the host asked this turn to end. Native code that cannot call [`Scope::charge`] as it goes looks here, and
    /// then returns [`Halt::Interrupted`].
    pub fn stopped(&self) -> bool {
        self.vm().stopped()
    }
}

impl<S: Store> Vm<S> {
    pub(crate) fn regexp_literal(&self, source: u32, flags: i32) -> Result<S::V, Halt> {
        if self.store.registers()[REGEXP_PROTO].get().is_undefined() {
            return Err(Halt::Unsupported("a regular expression without the library"));
        }
        let cx = Scope::open(self);
        let source = cx.root(self.store.atom(source))?;
        // `verify` saw to the range.
        let regexp = cx.regexp(cx.at(REGEXP_PROTO), source, flags as u8)?;
        Ok(cx.peek(regexp))
    }
}
