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

/// The sweep of detached trees reads the record natively: it gives the wrappers of a tree only script
/// holds to the tree's token, and they come back as the same objects, with records that work.
#[test]
fn a_detached_tree_survives_the_sweep() {
    let b = page();
    let turn = || {
        b.sweep_nodes();
        boa_gc::force_collect();
        boa_gc::force_collect();
        b.evaluate("1").unwrap();
    };
    b.evaluate(
        "var held = document.createElement('div'); held.innerHTML = '<b title=t>x<i>y</i></b>'; \
         held.firstChild.mark = 1; held.firstChild.lastChild.mark = 2; document.body.appendChild(held); held.remove(); 1",
    )
    .unwrap();
    // Twice: put back by the write in between, and swept again.
    for round in 0..2 {
        turn();
        let got = text(&b, "var b = held.firstChild, i = b.lastChild; \
             [b.mark, i.mark, b.title, i.parentNode === b, b.parentNode === held, held.isConnected, held.textContent].join(' ')");
        assert_eq!(got, "1 2 t true true false xy", "round {round}");
        b.evaluate("held.appendChild(document.createElement('u')); b = i = null; 1").unwrap();
    }
    turn();
    let got = text(&b, "document.body.appendChild(held); \
         [held.isConnected, held.firstChild.mark, held.children.length, held.outerHTML].join(' ')");
    assert_eq!(got, "true 1 3 <div><b title=\"t\">x<i>y</i></b><u></u><u></u></div>");
}

/// An object that only inherits from a node is no node (Chrome: "Illegal invocation").
#[test]
fn an_object_that_inherits_from_a_node_is_not_one() {
    let b = page();
    let got = text(&b, &format!(
        "{NODES} var L = []; function t(g) {{ try {{ g(); L.push('ok'); }} catch (e) {{ L.push(e.name); }} }} \
         nodes.forEach(function (n) {{ var o = Object.create(n); \
           t(function () {{ Object.getOwnPropertyDescriptor(Node.prototype, 'nodeType').get.call(o); }}); \
           t(function () {{ document.body.appendChild(o); }}); }}); L.join(' ')"
    ));
    assert_eq!(got, ["TypeError"; 8].join(" "));
}

#[test]
fn copies_of_a_node_carry_no_record() {
    let b = page();
    let got = text(&b, "var p = document.getElementById('p'), c = { ...p }, r; try { structuredClone(p); r = 'cloned'; } catch (e) { r = e.name; } \
         try { document.body.appendChild(c); r += ' appended'; } catch (e) { r += ' ' + e.name; } r");
    assert_eq!(got, "DataCloneError TypeError");
}

/// A page that closed `document` to new properties: the next document still binds.
#[test]
fn a_document_closed_to_extension_can_be_bound_again() {
    let b = page();
    b.evaluate("Object.preventExtensions(document); 1").unwrap();
    b.set_document(Rc::new(Document::parse_html("<html><body><p id=q>next</p></body></html>").unwrap())).unwrap();
    assert_eq!(text(&b, "document.getElementById('q').textContent"), "next");
}
