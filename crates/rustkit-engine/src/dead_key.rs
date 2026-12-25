//! A dead key with nothing editable focused (Option+e on a US layout): `keydown` and `keyup` with `key` "Dead", as in
//! Chrome. It types nothing, so there is no `keypress` and no default action, whatever has the focus by now.

use crate::{Engine, EngineViewId};

impl Engine {
    /// The dead key at `code` was pressed, or released (`up`). `mods` is (ctrl, shift, alt).
    pub fn handle_dead_key(&mut self, id: EngineViewId, code: &'static str, up: bool, mods: (bool, bool, bool)) {
        let _ = (id, code, up, mods); // not told to the page yet
    }

    /// The tab was hidden: the dead keys still held are let go here, like the others.
    pub(crate) fn release_dead_keys(&mut self, id: EngineViewId) {
        let held = self.views.get_mut(&id).map(|v| std::mem::take(&mut v.dead_keys_held)).unwrap_or_default();
        for code in held {
            self.handle_dead_key(id, code, true, (false, false, false));
        }
    }
}
