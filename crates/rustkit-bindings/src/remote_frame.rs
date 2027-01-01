//! Bindings of a document whose page lives in another runtime: no object of the two can reach the other, so what one
//! may know of the other is only what the engine hands over as plain data (docs/design/CROSS_ORIGIN_FRAMES.md).

use super::*;

/// `parent` and `top` in such a frame. Every use throws, in the frame's own realm.
const WINDOW_ABOVE_JS: &str = r#"
(function (g) {
    var refuse = function () {
        throw new g.DOMException("Blocked a frame with origin \"" + g.origin + "\" from accessing a cross-origin frame.", 'SecurityError');
    };
    var quiet = [Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable, 'then'];
    var handler = Object.create(null), traps = ['set', 'has', 'deleteProperty', 'defineProperty', 'ownKeys', 'getOwnPropertyDescriptor', 'setPrototypeOf', 'preventExtensions'];
    for (var i = 0; i < traps.length; i++) handler[traps[i]] = refuse;
    handler.get = function (_, name) {
        for (var i = 0; i < quiet.length; i++) if (name === quiet[i]) return undefined;
        refuse();
    };
    handler.getPrototypeOf = function () { return null; };
    handler.isExtensible = function () { return true; };
    var above = function () { return new Proxy(Object.create(null), handler); };
    var parent = above();
    __rk.becomeFrame(parent, __a[0] === 'true' ? parent : above(), null);
})(globalThis);
"#;

impl DomBindings {
    /// Bindings in `runtime`, a new one, for the document a frame of this page shows. Nothing of this page's is in
    /// them but its place, its user agent and the partition of its channels. `in_top`: this is the top page.
    pub fn new_remote(&self, runtime: JsRuntime, in_top: bool) -> Result<Self, BindingError> {
        let mut child = Self::new(runtime)?;
        child.framing.place = self.framing.place.inside();
        child.broadcast.set_partition(self.broadcast.partition());
        if let Some(user_agent) = self.user_agent.borrow().as_deref() {
            child.set_user_agent(user_agent)?;
        }
        child.host_bookkeeping_with(WINDOW_ABOVE_JS, &[&in_top])?;
        child.set_origins_above(self)?;
        Ok(child)
    }

    /// What `location.ancestorOrigins` says in a document of a frame in `parent`'s.
    pub(crate) fn set_origins_above(&self, parent: &DomBindings) -> Result<(), BindingError> {
        let mut origins = vec![parent.origin()];
        origins.extend_from_slice(&parent.framing.origins_above.borrow());
        let said = serde_json::json!(origins).to_string();
        *self.framing.origins_above.borrow_mut() = origins;
        self.host_bookkeeping_with("__rk.originsAbove = JSON.parse(__a[0]);", &[&said]).map(|_| ())
    }

    /// Iframe `node` shows the document of `child`, which lives in another runtime: here it has no window.
    pub fn show_remote(&self, node: usize, child: &DomBindings) -> Result<(), BindingError> {
        self.host_bookkeeping_with("if (__rk.frames) __rk.frames.attach(+__a[0], null);", &[&node])?;
        self.framing.places.borrow_mut().show(node, child.place());
        Ok(())
    }

    /// The document has an origin like no other (a `sandbox` without `allow-same-origin`, `data:`): it has no site
    /// data, and is cross-origin to everything it loads. Its location says its URL all the same.
    pub fn set_opaque_origin(&self) -> Result<(), BindingError> {
        self.framing.opaque.set(true);
        self.runtime.borrow_mut().set_realm_origin(self.runtime.realm, "null");
        self.broadcast.set_origin("null");
        *self.inherited_origin.borrow_mut() = Some("null".to_string());
        self.canvases.borrow_mut().origin = Some(Url::parse("data:,").expect("a URL").origin());
        self.host_bookkeeping_with("__rk.opaque = true;", &[])?;
        self.say_origin("null")
    }

    /// `window.origin` where it is not the one of the document's URL.
    pub(crate) fn say_origin(&self, origin: &str) -> Result<(), BindingError> {
        let said = "(function (o) {
            Object.defineProperty(globalThis, 'origin', { get: function () { return o; }, configurable: true, enumerable: true });
        })(__a[0]);";
        self.host_bookkeeping_with(said, &[&origin]).map(|_| ())
    }

    /// The base URL of a document that has none of its own (`about:`): the one of the document that made it, as it was.
    pub fn set_inherited_base(&self, base: &Url) -> Result<(), BindingError> {
        self.host_bookkeeping_with("__rk.inheritedBase = __a[0];", &[base]).map(|_| ())
    }

    /// Whether the document was given one ([`Self::set_opaque_origin`]).
    pub fn opaque(&self) -> bool {
        self.framing.opaque.get()
    }

    /// The document is of the page's site, below one of another: its channels are not the page's.
    pub fn set_foreign_place(&self) {
        self.broadcast.set_partition(format!("{} cross-site", self.broadcast.partition()));
    }

    /// The handlers in the document's attributes do not run.
    pub fn refuse_handlers(&self) -> Result<(), BindingError> {
        self.host_bookkeeping_with("__rk.refuseHandlers();", &[]).map(|_| ())
    }

    /// What the iframe calls its frame.
    pub fn name_window(&self, name: &str) -> Result<(), BindingError> {
        self.host_bookkeeping_with("globalThis.name = __a[0];", &[&name]).map(|_| ())
    }

    /// How many executions of this runtime ended at their time limit.
    pub fn stops(&self) -> u32 {
        self.runtime.borrow().stops()
    }

    /// Whether `other`'s objects live in the same runtime.
    pub fn shares_runtime_with(&self, other: &DomBindings) -> bool {
        Rc::ptr_eq(&self.runtime.shared, &other.runtime.shared)
    }
}
