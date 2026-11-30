//! MEM-SPEEDO local probe (not for merge): which bindings step roots a child realm?
use super::*;

fn line() -> String { rustkit_js::mem_diag::line(true) }

#[test]
fn probe_bindings_child_steps() {
    let parent = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    parent.set_document(Rc::new(Document::parse_html("<html><body><p>x</p></body></html>").unwrap())).unwrap();
    let c = parent.new_child().unwrap();
    parent.drop_child(c);
    eprintln!("PROBE b1 new_child+drop: {}", line());
    let c = parent.new_child().unwrap();
    c.set_document(Rc::new(Document::parse_html("<html><body><div id=c>c</div></body></html>").unwrap())).unwrap();
    parent.drop_child(c);
    eprintln!("PROBE b2 +set_document: {}", line());
    let c = parent.new_child().unwrap();
    c.set_document(Rc::new(Document::parse_html("<html><body><div id=c>c</div></body></html>").unwrap())).unwrap();
    parent.expose_window("child", &c).unwrap();
    c.expose_window("up", &parent).unwrap();
    let _ = parent.evaluate("delete globalThis.child; 1");
    parent.drop_child(c);
    eprintln!("PROBE b3 +expose(deleted): {}", line());
}
