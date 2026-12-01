//! MEM-SPEEDO local probe (not for merge): do removed nodes leave the document's node table?
use super::*;

#[test]
fn probe_removed_nodes_stay_in_the_table() {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let doc = Rc::new(Document::parse_html("<html><body><ul id=l></ul></body></html>").unwrap());
    b.set_document(doc.clone()).unwrap();
    let probe = |label: &str| {
        let max = (0..400_000u64).filter(|i| doc.get_node(rustkit_dom::NodeId::new(*i as usize)).is_some()).count();
        eprintln!("PROBE {label}: nodes in the table = {max}");
    };
    probe("start");
    for round in 0..5 {
        b.evaluate("var l = document.getElementById('l'); var h = ''; for (var i = 0; i < 1000; i++) h += '<li><input type=checkbox><label>item ' + i + '</label><button></button></li>'; l.innerHTML = h; 1").unwrap();
        b.evaluate("document.getElementById('l').innerHTML = ''; 1").unwrap();
        probe(&format!("after round {round} (1000 items added, then removed)"));
    }
}
