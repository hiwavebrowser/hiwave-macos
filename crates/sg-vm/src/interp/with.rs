//! Runtime support for `with` statement object environment binding lookup (`Symbol.unscopables`).
use super::*;

impl<S: Store> Vm<S> {
    /// ECMA-262 `ObjectEnvironmentRecord.HasBinding`: checks `HasProperty(o, key)` and `@@unscopables`.
    #[cold]
    pub(super) fn with_has(&self, o: &Cell<S::V>, key: Key) -> Result<bool, Halt> {
        if !self.has(o.get(), key)? {
            return Ok(false);
        }
        let unscopables = self.get(o, Key::UNSCOPABLES)?;
        if unscopables.is_object() {
            let cx = Scope::open(self);
            let u = cx.root(unscopables)?;
            let blocked = self.get_from(cx.peek(u), key, cx.cell(u)?)?;
            if truthy(&self.store, blocked) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
