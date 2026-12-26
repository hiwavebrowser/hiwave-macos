//! A dead key with no text field to compose in (Option+e on a US layout): `keydown` and `keyup` with `key` "Dead", as in
//! Chrome. It types nothing, so there is no `keypress` and no default action, whatever has the focus by now. That can be
//! an editor: a `contenteditable` has no input method here yet, and its page hears Chrome's keyCode 229 (`__rk.fireKey`).

use crate::{Engine, EngineViewId};

impl Engine {
    /// The dead key at `code` was pressed, or released (`up`). `mods` is (ctrl, shift, alt).
    pub fn handle_dead_key(&mut self, id: EngineViewId, code: &'static str, up: bool, mods: (bool, bool, bool)) {
        let _hold = crate::wgate::hold("key");
        // An open `<select>` drop-down takes the keys; the page hears none.
        if !up && self.select_popup_open(id) {
            return;
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.dead_keys_held.retain(|held| *held != code);
            if !up {
                view.dead_keys_held.push(code);
            }
        }
        let focused = self.views.get(&id).and_then(|v| v.lay.focused_node.get()).map(|n| n.raw());
        let (ctrl, shift, alt) = mods;
        self.fire_named_key(id, focused, if up { "keyup" } else { "keydown" }, "Dead", code, (ctrl, shift, alt, false));
    }

    /// The tab was hidden: the dead keys still held are let go here, like the others.
    pub(crate) fn release_dead_keys(&mut self, id: EngineViewId) {
        let held = self.views.get_mut(&id).map(|v| std::mem::take(&mut v.dead_keys_held)).unwrap_or_default();
        for code in held {
            self.handle_dead_key(id, code, true, (false, false, false));
        }
    }
}
