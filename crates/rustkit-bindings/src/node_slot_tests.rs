//! The record the bindings keep on a node's wrapper is out of a page's reach: no list of keys names it,
//! no proxy trap hears of it, and no page accessor sees it as it is put there.

use super::*;

fn page() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let html = "<html><body><p id=p>x</p></body></html>";
    b.set_document(Rc::new(Document::parse_html(html).unwrap())).unwrap();
    b
}

fn text(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

/// Wrappers from the tree and from `createElement`, and the document.
const NODES: &str = "var nodes = [document, document.getElementById('p'), document.createElement('i'), document.createTextNode('t')];";

#[test]
fn no_list_of_keys_names_the_record() {
    let b = page();
    let got = text(&b, &format!(
        "{NODES} nodes.map(function (n) {{ \
           return Object.getOwnPropertySymbols(n).length + '/' + \
             Reflect.ownKeys(n).filter(function (k) {{ return typeof k === 'symbol'; }}).length + '/' + \
             Object.getOwnPropertySymbols(Object.getOwnPropertyDescriptors(n)).length + '/' + \
             Object.getOwnPropertySymbols(Object.assign({{}}, n)).length; }}).join(' ')"
    ));
    assert_eq!(got, "0/0/0/0 0/0/0/0 0/0/0/0 0/0/0/0");
}

/// A node call on a proxy of a node, or on an object that inherits from one. The proxy's traps
/// get no symbol, and the call throws, as in Chrome.
#[test]
fn no_proxy_trap_hears_of_the_record() {
    let b = page();
    let got = text(&b, &format!(
        "{NODES} var heard = [], threw = 0; \
         var handler = new Proxy({{}}, {{ get: function (t, trap) {{ return function (target, key) {{ \
           if (typeof key === 'symbol' && key !== Symbol.toStringTag && key !== Symbol.toPrimitive) heard.push(trap + ':' + String(key)); \
           return Reflect[trap].apply(null, arguments); }}; }} }}); \
         nodes.forEach(function (n) {{ \
           [new Proxy(n, handler), Object.create(new Proxy({{}}, handler))].forEach(function (p) {{ \
             [function () {{ return Object.getOwnPropertyDescriptor(Node.prototype, 'nodeType').get.call(p); }}, \
              function () {{ return Node.prototype.appendChild.call(document.body, p); }}, \
              function () {{ return Element.prototype.getAttribute.call(p, 'id'); }}].forEach(function (f) {{ \
                try {{ f(); }} catch (e) {{ if (e instanceof TypeError) threw++; }} }}); }}); }}); \
         heard.join(',') + '|' + threw"
    ));
    assert_eq!(got, "|24");
}

/// `defineProperty` reads its descriptor's missing fields up the prototype chain.
#[test]
fn a_descriptor_accessor_on_object_prototype_sees_no_record() {
    let b = page();
    let got = text(&b, "var seen = 0; \
         ['enumerable', 'configurable', 'writable'].forEach(function (k) { \
           Object.defineProperty(Object.prototype, k, { configurable: true, get: function () { \
             if (this.value && typeof this.value === 'object' && 'gen' in this.value) seen++; return undefined; } }); }); \
         document.getElementById('p'); document.createElement('i'); document.body.firstChild; \
         ['enumerable', 'configurable', 'writable'].forEach(function (k) { delete Object.prototype[k]; }); \
         String(seen)");
    assert_eq!(got, "0");
}

/// Freezing a node leaves its record alone: the node goes on working.
#[test]
fn a_frozen_node_still_works() {
    let b = page();
    let got = text(&b, "var p = Object.freeze(document.getElementById('p')); p.className = 'k'; \
         document.body.removeChild(p); document.body.appendChild(p); \
         [document.querySelector('.k') === p, Object.isFrozen(p)].join(' ')");
    assert_eq!(got, "true true");
}
