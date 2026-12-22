//! A node moves between a page and its same-origin frame (FRAME-ADOPTION, docs/design/FRAME_ADOPTION.md). The
//! answers are Chrome for Testing 148.0.7778.216's: `tools/parity_oracle/frame_adopt_cases.json`, whose cases
//! that need no engine are replayed here; the engine's `frame_adoption_tests` replays them all.

use super::*;

const PAGE: &str = "<!doctype html><body><iframe id=f></iframe><div id=home></div></body>";

fn text(v: Result<JsValue, BindingError>) -> String {
    match v {
        Ok(JsValue::String(s)) => s,
        Ok(other) => format!("{other:?}"),
        Err(e) => format!("threw {e}"),
    }
}

fn collect() {
    boa_gc::force_collect();
    boa_gc::force_collect();
}

fn matcher() -> dom::SelectorMatchFn {
    Rc::new(|node, sel, _| {
        let tag = node.tag_name()?;
        Some(match sel.split_at(1) {
            (".", class) => node.get_attribute("class").is_some_and(|c| c.split_whitespace().any(|k| k == class)),
            ("#", id) => node.get_attribute("id") == Some(id),
            _ => sel == "*" || sel == tag,
        })
    })
}

/// A page and its iframe `f`, holding `frame`.
fn tree(page: &str, frame: &str) -> (DomBindings, DomBindings) {
    let parent = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    parent.enable_frames().unwrap();
    parent.set_selector_matcher(matcher());
    let doc = Rc::new(Document::parse_html_scripted(page, true).unwrap());
    parent.set_document(doc.clone()).unwrap();
    parent.scan_frames().unwrap();
    let _ = parent.take_frame_requests();
    let child = frame_of(&parent, &doc, frame);
    let node = doc.get_element_by_id("f").unwrap().id.raw();
    assert!(parent.attach_frame(node, &child).unwrap());
    (parent, child)
}

fn frame_of(parent: &DomBindings, doc: &Document, html: &str) -> DomBindings {
    let child = parent.new_child().unwrap();
    child.enable_frames().unwrap();
    child.set_selector_matcher(matcher());
    child.set_document(Rc::new(Document::parse_html_in_tree(html, true, doc.node_ids()).unwrap())).unwrap();
    child
}

const FRAME: &str = "<!doctype html><body><div id=n class=k style='width:33px'><b id=b>x</b><input id=i value=v></div><p id=after>after</p></body>";

/// What the move itself has to get right, without the engine's layout.
const MOVE_CASES: &[&str] = &[
    "which window's class it is", "which window's class a child wrapped later is", "append into the frame",
    "there and back", "insertBefore and replaceChild", "append() and a fragment", "adoptNode and importNode",
    "errors", "compare and contains",
];

#[test]
fn a_node_moves_between_a_page_and_its_frame_as_in_chrome() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../../tools/parity_oracle/frame_adopt_cases.json")).unwrap();
    let (mut wrong, mut ran) = (Vec::new(), 0);
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        if !MOVE_CASES.contains(&name) {
            continue;
        }
        ran += 1;
        let (parent, _child) = tree(case["page"].as_str().unwrap(), case["routes"]["/c.html"].as_str().unwrap());
        let run = format!("var got; try {{ {} }} catch (e) {{ got = 'threw ' + e; }}", case["run"].as_str().unwrap());
        let _ = parent.evaluate(&run);
        let got = text(parent.evaluate(case["read"].as_str().unwrap()));
        let want = case["expect"].as_str().unwrap();
        if got != want {
            wrong.push(format!("{name}\n  chrome {want}\n  ours   {got}"));
        }
    }
    assert_eq!(ran, MOVE_CASES.len());
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Functions a page took before the move go on working on a node that left, and a page's own patch around
/// one is still called.
#[test]
fn functions_taken_before_the_move_work_after_it() {
    let (parent, _child) = tree(PAGE, FRAME);
    let got = text(parent.evaluate(
        "var append = Node.prototype.appendChild, text = Object.getOwnPropertyDescriptor(Node.prototype, 'textContent'), \
             set = Element.prototype.setAttribute, called = 0; \
         Element.prototype.setAttribute = function () { called++; return set.apply(this, arguments); }; \
         var e = document.createElement('div'), d = f.contentDocument; \
         d.body.appendChild(e); \
         append.call(e, document.createElement('i')); append.call(e, d.createElement('u')); \
         text.set.call(e.firstChild, 'in'); e.setAttribute('title', 't'); \
         [e.outerHTML, text.get.call(e), called, e.firstChild.ownerDocument === d, append === Node.prototype.appendChild, \
          d.body.lastChild === e].join(' ')",
    ));
    assert_eq!(got, "<div title=\"t\"><i>in</i><u></u></div> in 1 true true true");
}

/// A write to a moved node is the new document's to lay out, and not the old one's.
#[test]
fn a_write_after_the_move_marks_the_new_document() {
    let (parent, child) = tree(PAGE, FRAME);
    parent.evaluate("var n = f.contentDocument.getElementById('n'); document.getElementById('home').appendChild(n);").unwrap();
    assert_ne!(parent.take_dirty(), DomDirty::Clean);
    assert_ne!(child.take_dirty(), DomDirty::Clean, "it left the frame's document");
    parent.evaluate("n.className = 'z'; n.style.color = 'red'; n.firstChild.textContent = 'q'; n.setAttribute('title', 1); n.classList.add('y');").unwrap();
    assert_ne!(parent.take_dirty(), DomDirty::Clean);
    assert_eq!(child.take_dirty(), DomDirty::Clean);
}

/// The two documents' tables after a move: the node is in one of them only, under the id it had.
#[test]
fn the_node_keeps_its_id_and_is_in_one_document() {
    let (parent, child) = tree(PAGE, FRAME);
    let (page, frame) = (parent.document().unwrap(), child.document().unwrap());
    let node = frame.get_element_by_id("n").unwrap();
    parent.evaluate("document.getElementById('home').appendChild(f.contentDocument.getElementById('n'))").unwrap();
    assert!(Rc::ptr_eq(&page.get_node(node.id).unwrap(), &node));
    assert!(frame.get_node(node.id).is_none());
    assert!(page.get_element_by_id("b").is_some() && frame.get_element_by_id("b").is_none());
    assert_eq!(node.owner_document_id(), page.root().owner_document_id());
}

/// A template's contents, a tree of their own, go with it.
#[test]
fn a_templates_contents_go_along() {
    let (parent, _child) = tree(PAGE, "<!doctype html><body><template id=t><p>one<template><i>two</i></template></p></template></body>");
    let got = text(parent.evaluate(
        "var t = f.contentDocument.getElementById('t'), p = t.content.firstChild; document.body.appendChild(t); \
         var inner = t.content.querySelector ? p.lastChild : null; \
         [t.content.firstChild === p, p.textContent, inner.content.firstChild.textContent, \
          p.ownerDocument === t.content.ownerDocument, p.ownerDocument !== document, p.ownerDocument !== f.contentDocument, \
          document.importNode(t.content, true).childNodes.length].join(' ')",
    ));
    assert_eq!(got, "true one two true true true 1");
}

/// A failed insert changes neither document.
#[test]
fn a_refused_move_changes_nothing() {
    let (parent, _child) = tree(PAGE, FRAME);
    let got = text(parent.evaluate(
        "var d = f.contentDocument, n = d.getElementById('n'), was = d.body.innerHTML, home = document.getElementById('home'), L = []; \
         function t(g) { try { g(); L.push('ok'); } catch (e) { L.push(e.name); } } \
         t(function () { home.insertBefore(n, document.body); }); \
         t(function () { document.appendChild(n); }); \
         t(function () { document.createTextNode('x').appendChild(n); }); \
         t(function () { home.appendChild({}); }); \
         L.push(d.body.innerHTML === was, n.ownerDocument === d, n.parentNode === d.body, home.childNodes.length); L.join(' ')",
    ));
    assert_eq!(got, "NotFoundError HierarchyRequestError HierarchyRequestError TypeError true true true 0");
}

/// A page may have closed or frozen the object: the move writes nothing on it.
#[test]
fn a_frozen_node_moves_both_ways() {
    let (parent, _child) = tree(PAGE, FRAME);
    let got = text(parent.evaluate(
        "var d = f.contentDocument, n = Object.freeze(d.getElementById('n')), e = Object.preventExtensions(document.createElement('i')), L = []; \
         document.body.appendChild(n); n.className = 'z'; L.push(n.ownerDocument === document, document.querySelector('.z') === n); \
         d.body.appendChild(n); d.body.appendChild(e); e.title = 't'; \
         L.push(n.ownerDocument === d, d.getElementById('n') === n, e.ownerDocument === d, d.body.lastChild === e, e.title); L.join(' ')",
    ));
    assert_eq!(got, "true true true true true true t");
}

/// What the later slices are for is refused before anything changes, whichever call asks and wherever in the
/// subtree it is. (docs/design/FRAME_ADOPTION.md, "Failing cleanly".)
#[test]
fn what_cannot_move_yet_is_refused_whole() {
    let kinds = [
        ("a custom element", "e.appendChild(d.createElement('x-y'))"),
        ("a shadow root", "e.attachShadow({ mode: 'open' }).innerHTML = '<i>s</i>'"),
        ("a style sheet", "e.innerHTML = '<style>i{}</style>'"),
        ("a style sheet", "e.innerHTML = '<link rel=stylesheet href=/a.css>'"),
        ("a canvas", "e.appendChild(d.createElement('canvas')).getContext('2d')"),
        ("a form control", "e.innerHTML = '<input>'; e.firstChild.value = 'typed'"),
        ("a form control", "e.innerHTML = '<input type=checkbox>'; e.firstChild.checked = true"),
        ("a form control", "e.innerHTML = '<input type=checkbox>'; e.firstChild.indeterminate = true"),
        ("a script that has not run", "e.appendChild(d.createElement('script')).textContent = 'ran = 1'"),
    ];
    let calls = ["home.appendChild(e)", "home.insertBefore(e, null)", "home.append(e)", "document.adoptNode(e)", "home.appendChild(frag)"];
    let mut wrong = Vec::new();
    for (what, build) in kinds {
        for call in calls {
            let (parent, _child) = tree(PAGE, FRAME);
            let got = text(parent.evaluate(&format!(
                "var ran = 0, home = document.getElementById('home'), d = f.contentDocument, e = d.createElement('div'), frag = d.createDocumentFragment(), heard = 0; \
                 {build}; e.addEventListener('ping', function () {{ heard++; }}); \
                 var at = '{call}'.indexOf('frag') < 0 ? d.body : frag; at.insertBefore(e, at.firstChild); \
                 var was = e.outerHTML, r; try {{ {call}; r = 'moved'; }} catch (x) {{ r = x.name + (x.message.indexOf('{what}') < 0 ? ' ' + x.message : ''); }} \
                 e.dispatchEvent(new f.contentWindow.Event('ping')); \
                 [r, at.firstChild === e, e.ownerDocument === d, e.outerHTML === was, home.childNodes.length, heard, ran].join(' ')"
            )));
            if got != "NotSupportedError true true true 0 1 0" {
                wrong.push(format!("{what}, {call}: {got}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// A document parsed without the tree's ids (an embedder's mistake) takes no node and gives none.
#[test]
fn a_document_with_ids_of_its_own_refuses() {
    let parent = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    parent.set_document(Rc::new(Document::parse_html(PAGE).unwrap())).unwrap();
    let child = parent.new_child().unwrap();
    child.set_document(Rc::new(Document::parse_html(FRAME).unwrap())).unwrap();
    parent.expose_window("w", &child).unwrap();
    let got = text(parent.evaluate(
        "var n = w.document.getElementById('n'), r; try { document.adoptNode(n); r = 'took it'; } catch (e) { r = e.name; } \
         [r, n.ownerDocument === w.document, w.document.getElementById('n') === n].join(' ')",
    ));
    assert_eq!(got, "NotSupportedError true true");
}

/// The frame is removed: a node that came out of it goes on working, and so does a node of the page's that
/// is still in it, which can be taken back.
#[test]
fn a_removed_frame_leaves_moved_nodes_working() {
    let (parent, child) = tree(PAGE, FRAME);
    parent
        .evaluate(
            "var d = f.contentDocument, n = d.getElementById('n'), mine = document.createElement('section'); \
             document.getElementById('home').appendChild(n); d.body.appendChild(mine); mine.x = 7; f.remove();",
        )
        .unwrap();
    assert!(parent.drop_removed_child(child));
    collect();
    let got = text(parent.evaluate(
        "n.appendChild(document.createElement('hr')); n.className = 'z'; var L = [n.isConnected, n.children.length, document.querySelector('.z') === n]; \
         mine.title = 't'; document.body.appendChild(mine); L.push(mine.ownerDocument === document, mine.x, mine.outerHTML); L.join(' ')",
    ));
    assert_eq!(got, "true 3 true true 7 <section title=\"t\"></section>");
}

/// The frame navigates (to another origin, or a sandbox, for all the page can tell): what was in it is out
/// of reach, whichever window's functions are used.
#[test]
fn a_navigated_frames_document_is_out_of_reach() {
    let (parent, child) = tree(PAGE, FRAME);
    parent
        .evaluate(
            "var d = f.contentDocument, n = d.getElementById('n'), mine = document.createElement('section'); \
             document.getElementById('home').appendChild(n); d.body.appendChild(mine); mine.textContent = 'secret';",
        )
        .unwrap();
    assert!(parent.drop_child(child));
    let got = text(parent.evaluate(
        "var L = [mine.parentNode, mine.textContent, mine.isConnected, mine.outerHTML]; \
         [function () { mine.title = 1; }, function () { document.body.appendChild(mine); }, function () { document.adoptNode(mine); }, \
          function () { mine.appendChild(document.createElement('i')); }].forEach(function (g) { try { g(); L.push('ok'); } catch (e) { L.push(e.name); } }); \
         L.push(n.isConnected, n.textContent, document.body.children.length); L.join(' ')",
    ));
    assert_eq!(got, "  false  NotFoundError NotFoundError NotFoundError NotFoundError true x 2");
}

/// Ids are never given twice: a second frame's nodes are none of the first one's, which went.
#[test]
fn a_later_frame_takes_no_id_of_a_gone_one() {
    let (parent, child) = tree(PAGE, FRAME);
    let page = parent.document().unwrap();
    let old: Vec<usize> = ids(&child.document().unwrap());
    parent.evaluate("var held = f.contentDocument.body.appendChild(document.createElement('i'));").unwrap();
    assert!(parent.drop_child(child));
    let second = frame_of(&parent, &page, FRAME);
    let new = ids(&second.document().unwrap());
    // (0 is every document's root.)
    assert!(new.iter().all(|id| *id == 0 || !old.contains(id)), "{old:?} {new:?}");
    parent.expose_window("w2", &second).unwrap();
    let got = text(parent.evaluate("[held.parentNode, held.ownerDocument === w2.document, w2.document.body.contains(held)].join(' ')"));
    assert_eq!(got, " false false");
}

fn ids(document: &Document) -> Vec<usize> {
    let mut out = Vec::new();
    document.traverse(|n| out.push(n.id.raw()));
    out
}

/// A dropped frame's document is let go of when script holds nothing of it, also after nodes moved both
/// ways: one that came out holds the frame's classes, not its document.
#[test]
fn a_dropped_frames_document_is_released_after_moves() {
    let (parent, child) = tree(PAGE, FRAME);
    let document = Rc::downgrade(&child.document().unwrap());
    parent
        .evaluate(
            "(function () { var d = f.contentDocument, e = document.createElement('i'); d.body.appendChild(e); document.body.appendChild(e); \
               var n = d.getElementById('n'); document.body.appendChild(n); n.remove(); })();",
        )
        .unwrap();
    assert!(parent.drop_child(child));
    parent.sweep_nodes();
    collect();
    assert!(document.upgrade().is_none(), "something still holds the frame's document");
}

/// Every member of the DOM's interfaces, called through one window on a node that is the other's now, does
/// what that window's own member does. The names are read from the prototypes, so a member added later is
/// here from the start: a method needs its arguments below, and an accessor needs nothing.
#[test]
fn every_dom_member_works_on_a_node_that_moved() {
    let (parent, _child) = tree(PAGE, "<!doctype html><body></body>");
    let got = text(parent.evaluate(include_str!("frame_adoption_members.js")));
    assert_eq!(got, "", "\n{got}");
}
