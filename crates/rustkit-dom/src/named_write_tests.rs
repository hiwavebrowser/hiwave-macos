//! Which writes `svg_track` can tell by the names of the attributes and classes they change.

use super::*;
use std::collections::HashSet;

/// What is followed is the thread's: each test has one of its own, however the tests are run.
fn on_its_own(test: fn()) {
    if let Err(failure) = std::thread::spawn(test).join() {
        std::panic::resume_unwind(failure);
    }
}

/// Write `value` to the attribute `name` of `#id`; `None` takes it away.
fn write(doc: &Document, id: &str, name: &str, value: Option<&str>) {
    let node = doc.get_element_by_id(id).expect("element");
    let mut to = node.node_type.clone();
    let NodeType::Element { attributes, .. } = &mut to else { unreachable!() };
    match value {
        Some(value) => drop(attributes.insert(name.to_string(), value.to_string())),
        None => drop(attributes.remove(name)),
    }
    doc.replace_node_data(node.id, to).expect("replaced");
}

fn follow(names: &[&str]) -> Rc<HashSet<String>> {
    let names = Rc::new(names.iter().map(|name| name.to_string()).collect::<HashSet<String>>());
    assert!(follow_names(&names));
    names
}

#[test]
fn a_write_is_told_by_the_names_it_changes() {
    on_its_own(|| {
        let doc = Document::parse_html("<!doctype html><p id=p class='one two'>x</p><svg><g id=g /></svg>").expect("page");
        let before = unnamed_generation();
        write(&doc, "p", "title", Some("a"));
        assert_ne!(unnamed_generation(), before, "nobody follows a name");

        let _names = follow(&[".a", ".b", "data-x", "class"]);
        // (attribute, its value, the names it is told by)
        for (name, value, told) in [
            ("title", Some("b"), ""),
            ("class", Some("one"), "class"),
            ("class", Some("one a"), ".a class"),
            ("class", Some("a one a"), "class"),
            ("class", Some("A one"), ".a class"),
            ("class", Some("A B"), ".b class"),
            ("class", Some("A b"), ".b class"),
            ("class", None, ".a .b class"),
            ("data-x", Some(""), "data-x"),
            ("data-x", Some(""), ""),
            ("data-x", None, "data-x"),
        ] {
            let (at, unnamed) = (mutation_generation(), unnamed_generation());
            write(&doc, "p", name, value);
            let found: Vec<&str> = [".a", ".b", "class", "data-x"].into_iter().filter(|n| written_since(n, at)).collect();
            assert_eq!(found.join(" "), told, "{name}={value:?}");
            assert_eq!(unnamed_generation(), unnamed, "{name}={value:?}");
        }
        assert!(written_since(".other", mutation_generation()), "a name nobody follows");
    });
}

#[test]
fn a_definition_of_a_custom_element_has_no_name() {
    on_its_own(|| {
        let doc = Document::parse_html("<!doctype html><x-a></x-a><x-b></x-b>").expect("page");
        let _names = follow(&[]);
        let before = (unnamed_generation(), svg_generation());
        doc.define_custom_element("x-a");
        let defined = (unnamed_generation(), svg_generation());
        assert!(defined.0 != before.0 && defined.1 != before.1);
        assert!(doc.settle_custom_element_definitions());
        assert!(unnamed_generation() != defined.0 && svg_generation() != defined.1);
    });
}

#[test]
fn names_are_followed_while_somebody_asks() {
    on_its_own(|| {
        let many = |from: usize| Rc::new((from..from + 3000).map(|n| format!(".n{n}")).collect::<HashSet<String>>());
        let (first, second) = (many(0), many(3000));
        assert!(follow_names(&first));
        assert!(!follow_names(&second), "too many");
        assert!(!written_since(".n1", mutation_generation()));
        drop(first);
        assert!(follow_names(&second));
        assert!(!written_since(".n3001", mutation_generation()));
        assert!(written_since(".n1", mutation_generation()));
    });
}
