//! `document.fonts`, `FontFace` and `FontFaceSetLoadEvent` (CSS Font Loading):
//! `web_font_loading.js` keeps the objects, and asks the engine about the faces, their
//! descriptors and their files, in JSON, through the embedder's [`FontHost`].

use std::rc::Rc;

use rustkit_js::{JsError, JsRuntime, JsValue};

use crate::dom::{DomHost, SharedDomHost, StyleScope};
use crate::{BindingError, DirtyMark, DomBindings, DomDirty, Logged};

/// What script asks about its document's faces, answered at once; both are JSON.
pub type FontHost = Rc<dyn Fn(&str) -> String>;

/// `__rustkit_fonts(question, how)`: the engine's answer, `null` when nothing answers. `how` is
/// `read` for a question the document's sheets answer (they are brought up to date first) and
/// `change` for one after which text may be drawn from other faces.
pub(crate) fn install(runtime: &mut JsRuntime, host: &SharedDomHost, dirty: &Rc<DirtyMark>) -> Result<(), JsError> {
    let (host, dirty) = (host.clone(), Rc::clone(dirty));
    runtime.register_host_function(
        "__rustkit_fonts",
        2,
        Box::new(move |args| {
            let (Some(JsValue::String(question)), Some(JsValue::String(how))) = (args.first(), args.get(1)) else {
                return JsValue::Null;
            };
            let Some(answer) = host.borrow().font_host.clone() else { return JsValue::Null };
            if how == "read" {
                DomHost::ensure_fresh_style(&host, &dirty, "fonts", &StyleScope { node: None, subtree: false });
            }
            let answered = answer(question);
            if how == "change" {
                dirty.mark(DomDirty::Style, "fonts", Logged::No);
            }
            JsValue::String(answered)
        }),
    )?;
    runtime.install_with_host(include_str!("web_font_loading.js")).map(|_| ())
}

impl DomBindings {
    /// What answers for `document.fonts` and `FontFace` in this document. Without one the set is
    /// empty and a face cannot load.
    pub fn set_font_host(&self, host: Option<FontHost>) {
        self.dom_host.borrow_mut().font_host = host;
    }

    /// Tell the page's faces where their files are: `[[id, status], ...]`, every face's. Runs the
    /// listeners and settles the promises that waited for it.
    pub fn deliver_font_states(&self, states: &str) -> Result<(), BindingError> {
        self.runtime.borrow_mut().evaluate_host_turn("return __rk.fontStates(__a[0])", &[states])?;
        Ok(())
    }
}
