//! DIAG (local only): the shape kind of the built-in and DOM prototypes.
use super::*;

#[test]
fn print_prototype_shape_kinds() {
    let mut rt = JsRuntime::new().unwrap();
    rt.install_shape_kind_diag();
    let b = DomBindings::new(rt).unwrap();
    b.set_document(Rc::new(Document::parse_html("<html><head></head><body><div id=a><p>x</p></div></body></html>").unwrap())).unwrap();
    let q = r#"(function () { var P = [['Object', Object.prototype], ['Function', Function.prototype], ['Array', Array.prototype],
      ['EventTarget', EventTarget.prototype], ['Node', Node.prototype], ['Element', Element.prototype],
      ['HTMLElement', HTMLElement.prototype], ['HTMLDivElement', HTMLDivElement.prototype], ['Document', Document.prototype],
      ['Text', Text.prototype], ['divWrapper', document.getElementById('a')], ['document', document], ['window', globalThis]];
      return P.map(function (e) { return e[0] + '=' + __shapeKind(e[1]) + '(' + Object.getOwnPropertyNames(e[1]).length + ')'; }).join(' '); })()"#;
    let before = b.evaluate(q).unwrap();
    // A page's work: elements made, attributes, listeners, wrappers, a class extending HTMLElement.
    b.evaluate(r#"for (var i = 0; i < 2000; i++) { var d = document.createElement('div'); d.setAttribute('data-x', i); d.className = 'c' + (i % 7);
      d.addEventListener('click', function () {}); document.body.appendChild(d); d.textContent = 'n' + i; d.parentNode; d.nodeType; }
      class X extends HTMLElement {}; customElements.define('x-y', X); document.body.appendChild(document.createElement('x-y'));
      Element.prototype.myHelper = function () {}; Node.prototype.__tag = 1;"#).unwrap();
    let after = b.evaluate(q).unwrap();
    eprintln!("SHAPES before: {before:?}");
    eprintln!("SHAPES after:  {after:?}");
}
