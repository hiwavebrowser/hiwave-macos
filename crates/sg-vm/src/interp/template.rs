//! What a tagged template gives its function first.
use super::*;

impl<S: Store> Vm<S> {
    /// The array of the strings of template `place` in `at`, frozen, with the strings as they were written in its `raw`.
    /// It is made when the template is first reached and kept for as long as the function can run: a program may use the
    /// array as the mark of the place in its source, and it is one array for all the function's closures.
    #[inline(never)]
    pub(super) fn template(&self, at: &Loaded, place: usize) -> Result<S::V, Halt> {
        let store = &self.store;
        let realm = store.active_realm();
        let key = (realm, at.id, place);
        let kept = &store.registers()[intrinsic::TEMPLATES];
        if let Some(&n) = self.templates.borrow().get(&key) {
            return store.own(kept.get(), Key::Index(n)).map(|own| own.value).ok_or(Halt::Unsupported("a template that was not kept"));
        }
        let cx = Scope::open(self);
        let (strings, raws) = (cx.array()?, cx.array()?);
        for (i, part) in at.f.templates[place].iter().enumerate() {
            let each = cx.child();
            let string = |k: u16| each.root(store.atom(at.consts[usize::from(k)].atom));
            let cooked = part.cooked.map_or(Ok(each.undefined()), string)?;
            each.define(strings, Key::Index(i as u32), cooked, Attrs::ENUMERABLE)?;
            each.define(raws, Key::Index(i as u32), string(part.raw)?, Attrs::ENUMERABLE)?;
        }
        cx.define(strings, cx.key("raw")?, raws, Attrs::NONE)?;
        for array in [strings, raws] {
            store.freeze_length(cx.peek(array));
            cx.prevent_extensions(array)?;
        }
        if !kept.get().is_object() {
            kept.set(cx.peek(cx.array()?));
        }
        let n = store.length(kept.get());
        cx.define(cx.at(intrinsic::TEMPLATES), Key::Index(n), strings, Attrs::DATA)?;
        self.templates.borrow_mut().insert(key, n);
        Ok(cx.peek(strings))
    }
}
