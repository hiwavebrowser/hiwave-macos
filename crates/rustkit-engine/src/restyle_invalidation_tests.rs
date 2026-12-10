//! Incremental restyle PR 1: the invalidation index's classification, and
//! the dirty-set superset test (the design note's §4 Test 1, invariant I2):
//! for each fixture page and mutation, build in full, apply the mutation
//! through the bindings, build in full again, and check that every element
//! whose computed style changed is covered by the predicted `DirtySet`.

use super::*;
use crate::restyle_invalidation::{
    DirtySet, InvalidationIndex, ANCESTOR, ANYWHERE, BOX, IN_HAS, IN_SIBLING_HAS, LAYOUT, PAINT, POSITIONAL, SIBLING, STYLE,
    SUBJECT, SUBTREE_STYLE,
};

fn index(selectors: &[&str]) -> InvalidationIndex {
    let mut ix = InvalidationIndex::default();
    for s in selectors {
        // As the sheet parser hands selectors over: escapes resolved.
        ix.note_selector(&rustkit_css::encode_selector_escapes(s));
    }
    ix
}

fn flags(map: &HashMap<String, u8>, key: &str) -> u8 {
    map.get(key).copied().unwrap_or(0)
}

#[test]
fn index_places_tokens_by_combinator() {
    let ix = index(&[".a .b > .c", "#top + .d ~ .e", "[data-open] .x[data-k=v]", ".subj"]);
    assert_eq!(flags(&ix.classes, "a"), ANCESTOR);
    assert_eq!(flags(&ix.classes, "b"), ANCESTOR);
    assert_eq!(flags(&ix.classes, "c"), SUBJECT);
    assert_eq!(flags(&ix.ids, "top"), SIBLING | POSITIONAL);
    assert_eq!(flags(&ix.classes, "d"), SIBLING | POSITIONAL);
    assert_eq!(flags(&ix.classes, "e"), SUBJECT | POSITIONAL);
    assert_eq!(flags(&ix.attributes, "data-open"), ANCESTOR);
    assert_eq!(flags(&ix.attributes, "data-k"), SUBJECT);
    assert_eq!(flags(&ix.classes, "subj"), SUBJECT);
    assert!(ix.positional, "a sibling combinator reads position");
    assert!(!ix.has);
    assert_eq!(flags(&ix.classes, "absent"), 0);
}

#[test]
fn index_marks_structural_rules_positional() {
    let ix = index(&["li.row:nth-child(odd)", ".p:empty", ".q"]);
    assert_eq!(flags(&ix.classes, "row"), SUBJECT | POSITIONAL);
    assert_eq!(flags(&ix.pseudos, "nth-child"), SUBJECT | POSITIONAL);
    assert_eq!(flags(&ix.pseudos, "empty"), SUBJECT | POSITIONAL);
    assert_eq!(flags(&ix.classes, "q"), SUBJECT);
    assert!(ix.positional);
    assert!(!index(&[".q", "#r .s"]).positional);
}

#[test]
fn index_reads_into_functional_pseudo_classes() {
    let ix = index(&[
        ".a:not(.b)",
        ":is(.c, .d) .e",
        ".f:not(.g .h)",
        ".i:has(> .j)",
        ":nth-child(2 of .k)",
        ":host(.l)",
        ".m::slotted(.n)",
        "input:checked + label",
    ]);
    assert_eq!(flags(&ix.classes, "b"), SUBJECT, "a compound in :not() is the element's own");
    assert_eq!(flags(&ix.classes, "c"), ANCESTOR);
    assert_eq!(flags(&ix.classes, "d"), ANCESTOR);
    assert_eq!(flags(&ix.classes, "e"), SUBJECT);
    assert_eq!(flags(&ix.classes, "g"), ANCESTOR, "a complex member of the subject's list places as a rule");
    assert_eq!(flags(&ix.classes, "h"), SUBJECT);
    assert_eq!(flags(&ix.classes, "i"), SUBJECT);
    assert_eq!(flags(&ix.classes, "j"), IN_HAS, ":has() reaches the subjects above (LAT6)");
    assert!(ix.has);
    assert_eq!(ix.has_subjects, vec![(".i".to_string(), SUBJECT)]);
    assert!(!ix.has_anywhere);
    assert_eq!(flags(&ix.classes, "k") & ANYWHERE, ANYWHERE);
    assert_eq!(flags(&ix.classes, "l") & ANYWHERE, ANYWHERE);
    assert_eq!(flags(&ix.classes, "n") & ANYWHERE, ANYWHERE);
    assert_eq!(flags(&ix.classes, "m"), SUBJECT);
    assert_eq!(flags(&ix.pseudos, "checked"), SIBLING | POSITIONAL);
    let ix = index(&[".a:has(+ .b)", ".c:has(~ .d .e)"]);
    assert_eq!(flags(&ix.classes, "b"), IN_SIBLING_HAS, "F4: a sibling-relative argument reaches earlier siblings");
    assert_eq!(flags(&ix.classes, "e"), IN_SIBLING_HAS);
    assert!(!ix.has_anywhere);
    assert_eq!(ix.has_sibling_subjects, vec![(".a".to_string(), SUBJECT), (".c".to_string(), SUBJECT)]);
    assert!(ix.has_later_sibling, "`~` reads every later sibling");
    assert!(!index(&[".a:has(+ .b)"]).has_later_sibling, "`+` reads the next one only");
}

#[test]
fn index_places_complex_list_members_by_their_own_combinators() {
    let ix = index(&[".dark\\:x:is(.dark *)", ".t:where(.u + .v)", ":is(.w .x) .y", "li:nth-child(odd):is(.m .n)"]);
    assert_eq!(flags(&ix.classes, "dark"), ANCESTOR, "{:?}", ix.classes);
    assert_eq!(flags(&ix.classes, "dark:x"), SUBJECT);
    assert_eq!(flags(&ix.classes, "u"), SIBLING | POSITIONAL);
    assert_eq!(flags(&ix.classes, "v"), SUBJECT | POSITIONAL);
    assert_eq!(flags(&ix.classes, "w") & ANYWHERE, ANYWHERE, "left of a combinator: unplaced");
    assert_eq!(flags(&ix.classes, "x") & ANYWHERE, ANYWHERE);
    assert_eq!(flags(&ix.classes, "y"), SUBJECT);
    assert_eq!(flags(&ix.classes, "m"), ANCESTOR | POSITIONAL, "the outer rule's position read carries in");
    assert_eq!(flags(&ix.classes, "n"), SUBJECT | POSITIONAL);
}

#[test]
fn index_decodes_escapes_and_attribute_names() {
    let ix = index(&[".md\\:flex", "[DATA-Mode~=\"a]b\"] .y", "a[href^='#'] .z"]);
    assert_eq!(flags(&ix.classes, "md:flex"), SUBJECT, "{:?}", ix.classes);
    assert_eq!(flags(&ix.classes, "y"), SUBJECT, "a bracket in a quoted value is no bracket");
    assert_eq!(flags(&ix.attributes, "data-mode"), ANCESTOR);
    assert_eq!(flags(&ix.attributes, "href"), ANCESTOR);
    assert_eq!(flags(&ix.classes, "z"), SUBJECT);
    assert!(ix.ids.is_empty(), "a '#' in an attribute value names no id: {:?}", ix.ids);
}

#[test]
fn index_places_unparsed_selectors_anywhere() {
    let ix = index(&[".a:not(.b", "& .c"]);
    assert_eq!(flags(&ix.classes, "a") & ANYWHERE, ANYWHERE);
    assert_eq!(flags(&ix.classes, "c") & ANYWHERE, ANYWHERE);
}

/// Each element's computed style in the view's laid-out tree (its first
/// box), by raw NodeId.
fn styles(engine: &Engine, view: EngineViewId) -> HashMap<usize, ComputedStyle> {
    fn walk(b: &LayoutBox, document: &Document, out: &mut HashMap<usize, ComputedStyle>) {
        if let Some(raw) = b.node_id {
            let element = document.get_node(rustkit_dom::NodeId::new(raw)).is_some_and(|n| n.is_element());
            if element {
                out.entry(raw).or_insert_with(|| (*b.style).clone());
            }
        }
        for child in &b.children {
            walk(child, document, out);
        }
    }
    let state = &engine.views[&view];
    let mut out = HashMap::new();
    walk(state.layout.as_ref().expect("layout"), state.document.as_ref().expect("document"), &mut out);
    out
}

/// The connected elements whose style differs between `before` and
/// `after`: present in both and different, or present in one only while
/// their parent is in both (the top of a subtree that gained or lost its
/// boxes).
fn changed(
    document: &Document,
    before: &HashMap<usize, ComputedStyle>,
    after: &HashMap<usize, ComputedStyle>,
) -> Vec<Rc<Node>> {
    let mut out = Vec::new();
    document.traverse(|n| {
        if !n.is_element() {
            return;
        }
        let raw = n.id.raw();
        let differs = match (before.get(&raw), after.get(&raw)) {
            (Some(a), Some(b)) => !same_computed_style(a, b),
            (None, None) => false,
            _ => n.parent().is_some_and(|p| before.contains_key(&p.id.raw()) && after.contains_key(&p.id.raw())),
        };
        if differs {
            out.push(n.clone());
        }
    });
    out
}

/// Covered by the set, or under a changed parent the set covers: an
/// inherited change found by the restyle carries on to the children
/// (note §3.2).
fn covered(set: &DirtySet, node: &Rc<Node>, changed: &[Rc<Node>]) -> bool {
    set.covers_style(node)
        || node.parent().is_some_and(|p| changed.iter().any(|c| Rc::ptr_eq(c, &p)) && covered(set, &p, changed))
}

const PAGE: &str = "<!DOCTYPE html><html><head><style>\
    body{margin:0;font:16px/20px sans-serif}\
    .on{color:red}\
    #picked{background:yellow}\
    [data-state=open]{height:40px}\
    .dark .item{color:white;background:black}\
    .sel + li{color:green} .sel ~ li{font-weight:bold}\
    li:nth-child(odd){background:#eee}\
    .box:empty{height:7px}\
    .card{padding:4px} .card > .title{font-size:20px}\
    </style></head><body>\
    <div id=wrap>\
      <div id=s1 class=card><div class=title>Title <b>bold</b></div><p id=p1>Para</p></div>\
      <div id=s2 class=item>Item</div>\
      <div id=theme><span class=item id=i1>a</span><span class=item>b</span></div>\
      <ul id=list><li id=l1>one</li><li id=l2>two</li><li id=l3>three</li><li id=l4>four</li></ul>\
      <div id=e1 class=box></div>\
      <div id=d1 data-state=closed>d</div>\
      <div id=other>o</div>\
    </div></body></html>";

fn load(page: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 600 }).expect("view");
    engine.load_html(view, page).expect("load_html");
    (engine, view)
}

/// Each element's raw NodeId, by its id attribute.
type ById = HashMap<String, usize>;

/// Run `script` against `page` and check the superset invariant. Returns
/// the set and the NodeId of each element by id, for case checks.
fn check(page: &str, script: &str) -> (DirtySet, ById) {
    check_after(page, "", script)
}

/// [`check`], after a `setup` script that writes nothing to the DOM.
fn check_after(page: &str, setup: &str, script: &str) -> (DirtySet, ById) {
    let (mut engine, view) = load(page);
    if !setup.is_empty() {
        engine.execute_script(view, setup).expect("setup");
    }
    let before = styles(&engine, view);
    engine.execute_script(view, script).expect("script");
    let set = engine.views[&view].last_dirty.clone().expect("the relayout logged a set");
    let after = styles(&engine, view);
    let document = engine.views[&view].document.clone().expect("document");
    let changed = changed(&document, &before, &after);
    let missed: Vec<String> = changed
        .iter()
        .filter(|n| !covered(&set, n, &changed))
        .map(|n| format!("{}#{}", n.tag_name().unwrap_or("?"), n.get_attribute("id").unwrap_or("")))
        .collect();
    assert!(missed.is_empty(), "`{script}` restyled {missed:?} outside {set:?}");
    let mut ids = ById::new();
    document.traverse(|n| {
        if let Some(id) = n.get_attribute("id") {
            ids.entry(id.to_string()).or_insert(n.id.raw());
        }
    });
    (set, ids)
}

fn style_bits(set: &DirtySet) -> usize {
    set.nodes.values().filter(|bits| *bits & (STYLE | SUBTREE_STYLE) != 0).count()
}

#[test]
fn style_attribute_writes_dirty_the_element() {
    let (set, ids) = check(PAGE, "document.getElementById('s1').style.color = 'blue';");
    assert_eq!(set.would_path(), "subtree");
    assert_eq!(set.bits(ids["s1"]), STYLE | PAINT);
    assert_eq!(set.nodes.len(), 1);
    check(PAGE, "document.getElementById('s1').style.height = '50px';");
    check(PAGE, "document.getElementById('s1').removeAttribute('style');");
}

#[test]
fn class_add_and_remove_restyle_the_subject() {
    let (set, ids) = check(PAGE, "document.getElementById('other').classList.add('on');");
    assert_eq!(set.would_path(), "subtree");
    assert_eq!(set.bits(ids["other"]) & STYLE, STYLE);
    check(PAGE, "var o = document.getElementById('other'); o.className = 'on'; o.className = '';");
    // A class no selector names restyles nothing.
    let (set, _) = check(PAGE, "document.getElementById('other').classList.add('unused');");
    assert_eq!(style_bits(&set), 0, "{set:?}");
    assert_eq!(set.would_path(), "subtree");
}

#[test]
fn id_changes_restyle_by_old_and_new_id() {
    let (set, ids) = check(PAGE, "document.getElementById('other').id = 'picked';");
    assert_eq!(set.bits(ids["picked"]) & STYLE, STYLE);
    // Losing the id restyles too.
    let (set, ids) =
        check(&PAGE.replace("<div id=other>", "<div id=picked>"), "document.getElementById('picked').id = 'gone';");
    assert_eq!(set.bits(ids["gone"]) & STYLE, STYLE);
}

#[test]
fn data_attributes_restyle_only_where_a_selector_reads_them() {
    let (set, ids) = check(PAGE, "document.getElementById('d1').setAttribute('data-state', 'open');");
    assert_eq!(set.bits(ids["d1"]) & STYLE, STYLE);
    let (set, _) = check(PAGE, "document.getElementById('d1').setAttribute('data-unread', 'x');");
    assert!(set.nodes.is_empty(), "no selector reads data-unread: {set:?}");
    assert_eq!(set.would_path(), "subtree");
}

#[test]
fn other_attributes_restyle_the_element() {
    let (set, ids) = check(PAGE, "document.getElementById('other').hidden = true;");
    assert_eq!(set.bits(ids["other"]) & (STYLE | BOX), STYLE | BOX);
}

#[test]
fn ancestor_compounds_restyle_the_subtree() {
    let (set, ids) = check(PAGE, "document.getElementById('theme').classList.add('dark');");
    assert_eq!(set.bits(ids["theme"]) & SUBTREE_STYLE, SUBTREE_STYLE);
    check(PAGE, "document.getElementById('s1').classList.remove('card');");
}

#[test]
fn a_complex_is_member_restyles_the_subtree_of_its_ancestor_token() {
    let page = PAGE.replace(".dark .item{", ".item:is(.dark *){");
    let (set, ids) = check(&page, "document.getElementById('theme').classList.add('dark');");
    assert_eq!(set.would_path(), "subtree", "{set:?}");
    assert_eq!(set.bits(ids["theme"]) & SUBTREE_STYLE, SUBTREE_STYLE);
    check_after(&page, "", "document.getElementById('theme').classList.add('dark'); document.getElementById('theme').classList.remove('dark');");
}

#[test]
fn sibling_combinators_restyle_later_siblings() {
    let (set, ids) = check(PAGE, "document.getElementById('l2').classList.add('sel');");
    assert_eq!(set.bits(ids["l3"]) & STYLE, STYLE);
    assert_eq!(set.bits(ids["l4"]) & STYLE, STYLE);
    assert_eq!(set.bits(ids["l1"]), 0, "an earlier sibling is untouched");
}

#[test]
fn inserts_and_removes_restyle_positional_siblings() {
    let (set, ids) = check(
        PAGE,
        "var l = document.getElementById('list'); var n = document.createElement('li'); \
         n.textContent = 'zero'; l.insertBefore(n, l.firstChild);",
    );
    assert_eq!(set.bits(ids["list"]) & (BOX | LAYOUT), BOX | LAYOUT);
    assert_eq!(set.bits(ids["l1"]) & STYLE, STYLE, ":nth-child moves");
    check(PAGE, "var l = document.getElementById('l1'); l.parentNode.removeChild(l);");
    check(PAGE, "document.getElementById('wrap').appendChild(document.getElementById('l2'));");
    check(
        PAGE,
        "var e = document.createElement('div'); e.className = 'on'; \
         document.getElementById('other').appendChild(e);",
    );
}

/// EMPTY-MATCH: a child-list change marks the parent for the `:empty` rules only if the parent matches
/// the compound carrying `:empty` (`.box:empty`: tag, classes, id and attributes, pseudo-classes
/// dropped). A parent that is not a `.box` keeps its style; one that is still restyles.
/// Runs in: `cargo test -p rustkit-engine --lib --features headless restyle_invalidation_tests`.
#[test]
fn a_child_list_change_marks_the_parent_only_if_it_matches_an_empty_compound() {
    let (set, ids) = check(PAGE, "document.getElementById('other').appendChild(document.createElement('b'));");
    assert_eq!(set.bits(ids["other"]) & STYLE, 0, "#other is no `.box`: {set:?}");
    assert_eq!(set.bits(ids["other"]) & (BOX | LAYOUT), BOX | LAYOUT);
    let (set, ids) = check(PAGE, "document.getElementById('other').textContent = '';");
    assert_eq!(set.bits(ids["other"]) & STYLE, 0, "{set:?}");
    // A `.box` flips between empty and not.
    let (set, ids) = check(PAGE, "document.getElementById('e1').appendChild(document.createElement('b'));");
    assert_eq!(set.bits(ids["e1"]) & STYLE, STYLE, "{set:?}");
    let (set, ids) = check(
        &PAGE.replace("<div id=e1 class=box></div>", "<div id=e1 class=box><i>x</i></div>"),
        "var e = document.getElementById('e1'); e.removeChild(e.firstChild);",
    );
    assert_eq!(set.bits(ids["e1"]) & STYLE, STYLE, "{set:?}");
}

/// An `:empty` the index cannot place (a complex `:is()` member) marks every parent, as before.
#[test]
fn an_unplaceable_empty_rule_still_marks_every_parent() {
    let page = "<!DOCTYPE html><html><head><style>.x:is(.a :empty){color:red}</style></head><body>        <div id=w class=x><i id=i1>i</i></div></body></html>";
    let (set, ids) = check(page, "document.getElementById('w').appendChild(document.createElement('s'));");
    assert_eq!(set.bits(ids["w"]) & STYLE, STYLE, "{set:?}");
}

/// POSITIONAL-SCOPE: an insert or remove restyles the parent's other children only where a positional
/// rule (a structural pseudo-class, a `+` or `~` combinator) can match them. `PAGE`'s positional rules
/// name `li` (`li:nth-child(odd)`, `.sel + li`, `.sel ~ li`; `.box:empty` reads children, not siblings): a `div` appended
/// among the divs of `#wrap` leaves the other divs alone.
/// Runs in: `cargo test -p rustkit-engine --lib --features headless restyle_invalidation_tests`.
#[test]
fn an_insert_leaves_siblings_no_positional_rule_can_match() {
    let (set, ids) = check(
        PAGE,
        "var d = document.createElement('div'); d.id = 'added'; document.getElementById('wrap').appendChild(d);",
    );
    for id in ["s1", "s2", "theme", "list", "d1", "other"] {
        assert_eq!(set.bits(ids[id]) & (STYLE | SUBTREE_STYLE), 0, "{id} matches no positional rule: {set:?}");
    }
    assert_eq!(set.bits(ids["added"]) & STYLE, STYLE, "the new element itself is styled");
    assert_eq!(set.bits(ids["wrap"]) & (BOX | LAYOUT), BOX | LAYOUT);
    // A remove too.
    let (set, ids) = check(PAGE, "var o = document.getElementById('other'); o.parentNode.removeChild(o);");
    for id in ["s1", "s2", "theme", "list", "d1"] {
        assert_eq!(set.bits(ids[id]) & (STYLE | SUBTREE_STYLE), 0, "{id}: {set:?}");
    }
}

/// The other side: a sibling a positional rule can match is still restyled, whichever carrier names it.
#[test]
fn an_insert_still_restyles_siblings_a_positional_rule_can_match() {
    // `li:nth-child(odd)`, `.sel + li`: the list's items.
    let (set, ids) = check(
        PAGE,
        "var l = document.getElementById('list'); l.insertBefore(document.createElement('li'), l.firstChild);",
    );
    for id in ["l1", "l2", "l3", "l4"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id}: {set:?}");
    }
    // `.box:empty` reads the box's own children, not its place among siblings: no positional target.
    let (set, ids) = check(PAGE, "document.getElementById('wrap').appendChild(document.createElement('div'));");
    assert_eq!(set.bits(ids["e1"]) & (STYLE | SUBTREE_STYLE), 0, "{set:?}");
    // The right-hand compound of `.p + .q`, and the left-hand carrier of `a:first-child + b`.
    let page = "<!DOCTYPE html><html><head><style>.p + .q{color:red} a:first-child + b{color:blue}        </style></head><body><div id=w><a id=a1>a</a><b id=b1>b</b><i id=i1>i</i><span class=q id=q1>q</span></div>        </body></html>";
    let (set, ids) = check(page, "var w = document.getElementById('w'); w.insertBefore(document.createElement('a'), w.firstChild);");
    for id in ["a1", "b1", "q1"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id} is a carrier or a right-hand compound: {set:?}");
    }
    assert_eq!(set.bits(ids["i1"]) & (STYLE | SUBTREE_STYLE), 0, "<i> is named by no positional rule: {set:?}");
}

/// A positional rule the index cannot place (inside `:has()`, a complex `:is()` member) falls back to
/// every sibling.
#[test]
fn an_unplaceable_positional_rule_still_restyles_every_sibling() {
    let page = "<!DOCTYPE html><html><head><style>.x:is(.a + .b){color:red}</style></head><body>        <div id=w><i id=i1>i</i><u id=u1>u</u></div></body></html>";
    let (set, ids) = check(page, "var w = document.getElementById('w'); w.insertBefore(document.createElement('s'), w.firstChild);");
    assert_eq!(set.bits(ids["i1"]) & STYLE, STYLE, "{set:?}");
    assert_eq!(set.bits(ids["u1"]) & STYLE, STYLE, "{set:?}");
}

/// POSITIONAL-PARENT: a positional rule whose left side is a child combinator (`.sx > a ~ a`, Tailwind's
/// `space-x-N`/`divide-y`) reads position only among the children of a parent that carries `.sx`. Its
/// target (`:not([hidden])` once pseudo-classes are dropped) names nothing, so it matched every sibling
/// of every insert, `<body>` of an append under `<html>` included (yahoo: 87 such rules).
/// Runs in: `cargo test -p rustkit-engine --lib --features headless restyle_invalidation_tests`.
const SPACE_X: &str = "<!DOCTYPE html><html><head><style>    .sx > :not([hidden]) ~ :not([hidden]){margin-left:8px} .dv > :not([hidden]) + :not([hidden]){border-top:1px solid red}    </style></head><body id=bd><div id=out>o</div><div class=sx id=sx><i id=i1>1</i><i id=i2>2</i><i id=i3>3</i></div>    <div class=dv id=dv><i id=j1>1</i><i id=j2>2</i></div></body></html>";

#[test]
fn an_insert_under_a_parent_the_rule_cannot_match_leaves_its_siblings_alone() {
    // Appended under <html>: <body> and <head> are its siblings, and html is no `.sx`.
    let (set, ids) = check(
        SPACE_X,
        "document.documentElement.appendChild(document.createElement('iframe'));",
    );
    assert_eq!(set.full, None, "{set:?}");
    for id in ["bd", "out", "sx", "dv", "i1", "i2", "i3"] {
        assert_eq!(set.bits(ids[id]) & (STYLE | SUBTREE_STYLE), 0, "{id}: {set:?}");
    }
    // Appended under <body>: its children are not `.sx`/`.dv` children either.
    let (set, ids) = check(SPACE_X, "document.body.appendChild(document.createElement('iframe'));");
    for id in ["out", "sx", "dv"] {
        assert_eq!(set.bits(ids[id]) & (STYLE | SUBTREE_STYLE), 0, "{id}: {set:?}");
    }
}

#[test]
fn an_insert_under_a_parent_the_rule_can_match_still_restyles_its_siblings() {
    // An insert at the front: the `~` rule reads what comes before each sibling, so all three change.
    let (set, ids) = check(
        SPACE_X,
        "var s = document.getElementById('sx'); s.insertBefore(document.createElement('i'), s.firstChild);",
    );
    for id in ["i1", "i2", "i3"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id}: {set:?}");
    }
    assert_eq!(set.bits(ids["dv"]) & (STYLE | SUBTREE_STYLE), 0, "the other parent's rule is not this one: {set:?}");
    let (set, ids) = check(SPACE_X, "var d = document.getElementById('dv'); d.insertBefore(document.createElement('i'), d.firstChild);");
    for id in ["j1", "j2"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id}: {set:?}");
    }
    // A removal in the middle: `~` reads what comes before, so only #i3, after the gap, can change.
    let (set, ids) = check(SPACE_X, "var x = document.getElementById('i2'); x.parentNode.removeChild(x);");
    assert_eq!(set.bits(ids["i3"]) & STYLE, STYLE, "{set:?}");
    assert_eq!(set.bits(ids["i1"]) & (STYLE | SUBTREE_STYLE), 0, "#i1 is before the gap: {set:?}");
}

/// A rule with no child-combinator parent keeps reading every sibling, however bare its target: `:first-child`
/// alone names no class, and an insert in front of the first child changes who it matches.
#[test]
fn a_bare_positional_target_without_a_parent_still_restyles_every_sibling() {
    let page = "<!DOCTYPE html><html><head><style>:first-child{color:red} .a ~ :not(.z){color:blue}</style></head>        <body><div id=w><i id=i1>i</i><u id=u1>u</u></div></body></html>";
    let (set, ids) = check(page, "var w = document.getElementById('w'); w.insertBefore(document.createElement('s'), w.firstChild);");
    assert_eq!(set.bits(ids["i1"]) & STYLE, STYLE, "{set:?}");
    assert_eq!(set.bits(ids["u1"]) & STYLE, STYLE, "{set:?}");
}

/// POSITIONAL-DIRECTION: an insert reaches only the siblings its direction can change. A rule that counts
/// from the start (`:first-child`, `:nth-child`, `+`, `~`) is read again only by the siblings after the new
/// node; one that counts from the end (`:last-child`, `:nth-last-child`) only by the siblings before it. An
/// append has none after it: yahoo appends ad iframes after `<body>` under `<html>`, and a bare
/// `:first-child` rule used to restyle `<body>` each time.
/// Runs in: `cargo test -p rustkit-engine --lib --features headless restyle_invalidation_tests`.
const DIRECTION: &str = "<!DOCTYPE html><html><head><style>:first-child{color:red} .e:last-child{color:blue}    .m:nth-last-child(2){color:green} .f:first-child + .g{color:teal}    </style></head><body id=bd><div id=w><i id=i1>1</i><i id=i2 class=e>2</i><i id=i3 class=m>3</i><i id=i4 class=e>4</i></div></body></html>";

/// A start-counting rule alone: an append touches no existing sibling.
const FROM_START_ONLY: &str = "<!DOCTYPE html><html><head><style>:first-child{color:red} .a ~ .b{color:blue}    </style></head><body id=bd><div id=w><i id=i1 class=a>1</i><i id=i2 class=b>2</i></div></body></html>";

#[test]
fn an_append_leaves_the_siblings_a_start_counting_rule_reads_alone() {
    let (set, ids) = check(
        FROM_START_ONLY,
        "document.documentElement.appendChild(document.createElement('iframe'));",
    );
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["bd"]) & (STYLE | SUBTREE_STYLE), 0, "<body> is before the new node: {set:?}");
    let (set, ids) = check(FROM_START_ONLY, "document.getElementById('w').appendChild(document.createElement('i'));");
    for id in ["i1", "i2"] {
        assert_eq!(set.bits(ids[id]) & (STYLE | SUBTREE_STYLE), 0, "{id} precedes the append: {set:?}");
    }
}

#[test]
fn an_append_still_restyles_the_siblings_an_end_counting_rule_reads() {
    let (set, ids) = check(DIRECTION, "document.getElementById('w').appendChild(document.createElement('i'));");
    // `.e:last-child` was on #i4; `.m:nth-last-child(2)` now counts one more from #i3.
    for id in ["i4", "i3"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id}: {set:?}");
    }
}

#[test]
fn an_insert_in_the_middle_restyles_both_directions() {
    let (set, ids) = check(
        DIRECTION,
        "var w = document.getElementById('w'); w.insertBefore(document.createElement('i'), document.getElementById('i3'));",
    );
    // After the new node: the start-counting rules. Before it: the end-counting ones, for what matches them.
    for id in ["i3", "i4"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id} follows the new node: {set:?}");
    }
    assert_eq!(set.bits(ids["i2"]) & STYLE, STYLE, "#i2 is before it and `.e:last-child` is end-counting: {set:?}");
    let (set, ids) = check(
        DIRECTION,
        "var w = document.getElementById('w'); w.insertBefore(document.createElement('i'), w.firstChild);",
    );
    for id in ["i1", "i2", "i3", "i4"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id} follows a prepend: {set:?}");
    }
}

/// POSITIONAL-REMOVALS: a removal (or the old side of a move) carries the element before the gap it left, so
/// it marks the same sides an insert at that place would: start-counting rules for the siblings after the gap,
/// end-counting ones for the siblings before it.
/// Runs in: `cargo test -p rustkit-engine --lib --features headless restyle_invalidation_tests`.
#[test]
fn a_removal_at_the_end_leaves_the_siblings_a_start_counting_rule_reads_alone() {
    let (set, ids) = check(FROM_START_ONLY, "var x = document.getElementById('i2'); x.parentNode.removeChild(x);");
    assert_eq!(set.bits(ids["i1"]) & (STYLE | SUBTREE_STYLE), 0, "#i1 is before the gap: {set:?}");
    // The yahoo shape: a node appended under <html> and taken away again.
    let (set, ids) = check(
        FROM_START_ONLY,
        "var f = document.createElement('iframe'); var h = document.documentElement; h.appendChild(f); h.removeChild(f);",
    );
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["bd"]) & (STYLE | SUBTREE_STYLE), 0, "<body> is before the gap: {set:?}");
}

#[test]
fn a_removal_marks_each_side_by_what_its_rules_read() {
    // The front: everything is after the gap.
    let (set, ids) = check(DIRECTION, "var x = document.getElementById('i1'); x.parentNode.removeChild(x);");
    for id in ["i2", "i3", "i4"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id} follows the gap: {set:?}");
    }
    // The middle: #i2 (`.e:last-child`, end-counting) is before it, #i4 (bare `:first-child`) after; #i1 is
    // before the gap and only start-counting rules name it.
    let (set, ids) = check(DIRECTION, "var x = document.getElementById('i3'); x.parentNode.removeChild(x);");
    for id in ["i2", "i4"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id}: {set:?}");
    }
    assert_eq!(set.bits(ids["i1"]) & (STYLE | SUBTREE_STYLE), 0, "#i1: {set:?}");
}

/// A move is a removal at the old place and an insert at the new one, both under the same parent.
#[test]
fn a_move_marks_the_old_and_the_new_place() {
    let (set, ids) = check(
        DIRECTION,
        "var w = document.getElementById('w'); w.insertBefore(document.getElementById('i4'), w.firstChild);",
    );
    for id in ["i1", "i2", "i3", "i4"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id}: {set:?}");
    }
    let (_set, _ids) = check(DIRECTION, "var w = document.getElementById('w'); w.appendChild(document.getElementById('i1'));");
}

/// The element before the gap left too, in the same batch: its place is unknown, so every sibling stays.
#[test]
fn a_removal_next_to_another_removal_restyles_every_sibling_that_can_match() {
    let (set, ids) = check(
        DIRECTION,
        "var w = document.getElementById('w'); w.removeChild(document.getElementById('i3'));          w.removeChild(document.getElementById('i2'));",
    );
    for id in ["i1", "i4"] {
        assert_eq!(set.bits(ids[id]) & STYLE, STYLE, "{id}: {set:?}");
    }
}

/// A text node counts for no structural pseudo-class: removing one moves no element.
#[test]
fn a_text_removal_moves_no_element() {
    let page = DIRECTION.replace("<i id=i1>1</i>", "t<i id=i1>1</i>");
    let (set, ids) = check(&page, "var w = document.getElementById('w'); w.removeChild(w.firstChild);");
    for id in ["i1", "i2", "i3", "i4"] {
        assert_eq!(set.bits(ids[id]) & (STYLE | SUBTREE_STYLE), 0, "{id}: {set:?}");
    }
}

/// A text node counts for no structural pseudo-class: appending one moves no element.
#[test]
fn a_text_append_moves_no_element() {
    let (set, ids) = check(DIRECTION, "document.getElementById('w').appendChild(document.createTextNode('t'));");
    for id in ["i1", "i2", "i3", "i4"] {
        assert_eq!(set.bits(ids[id]) & (STYLE | SUBTREE_STYLE), 0, "{id}: {set:?}");
    }
}

/// STATE-FLAGS-HAS-LEAK: an attribute write reads a state pseudo-class's places only if the attribute can
/// flip that state. `:disabled` sits inside a `:has()` here, so every write used to restyle `<body>` (the
/// `:has()` subject): a `tabindex`, `title` or `href` write on a button changes no state any rule reads.
/// Runs in: `cargo test -p rustkit-engine --lib --features headless restyle_invalidation_tests`.
const STATE_HAS: &str = "<!DOCTYPE html><html><head><style>body:has(:disabled) .x{color:red} body:has(.p) .x{color:blue}    .x:link{color:green} body:has(:link) .y{color:teal}    </style></head><body id=bd><div class=x id=x1>x</div><div class=y id=y1>y</div>    <input id=in1><button id=b1>b</button><a id=a1 class=x>a</a></body></html>";

#[test]
fn an_attribute_that_flips_no_state_leaves_the_has_subjects_alone() {
    for script in [
        "document.getElementById('b1').setAttribute('tabindex', '0');",
        "document.getElementById('b1').setAttribute('title', 't');",
        "document.getElementById('in1').setAttribute('src', 'x.png');",
        "document.getElementById('b1').setAttribute('fill', 'red');",
    ] {
        let (set, ids) = check(STATE_HAS, script);
        assert_eq!(set.full, None, "`{script}`: {set:?}");
        assert_eq!(set.bits(ids["bd"]) & (STYLE | SUBTREE_STYLE), 0, "`{script}` restyled <body>: {set:?}");
    }
}

/// Each state pseudo-class `state_reads` lists is still reached by the attribute it reads (a row gone too
/// narrow would leave the `:has()` subject stale). Runs in the same filter as the tests above.
#[test]
fn every_attribute_a_state_pseudo_class_reads_reaches_its_has_subject() {
    for (pseudo, attr) in [
        ("disabled", "disabled"),
        ("enabled", "disabled"),
        ("checked", "checked"),
        ("required", "required"),
        ("optional", "required"),
        ("read-only", "readonly"),
        ("read-write", "contenteditable"),
        ("placeholder-shown", "placeholder"),
        ("link", "href"),
        ("any-link", "href"),
        ("lang(en)", "lang"),
        ("dir(rtl)", "dir"),
    ] {
        let page = STATE_HAS.replace(":disabled", &format!(":{pseudo}"));
        let script = format!("document.getElementById('in1').setAttribute('{attr}', 'x');");
        let (set, _) = check(&page, &script);
        assert_eq!(set.full, Some("root_or_body"), ":{pseudo} reads `{attr}`: {set:?}");
    }
}

#[test]
fn an_attribute_that_flips_a_state_still_restyles_the_has_subjects() {
    // Restyling <body> (the `:has()` subject) makes the whole set full.
    // `:disabled` is read through `body:has(:disabled)`.
    let (set, _) = check(STATE_HAS, "document.getElementById('in1').setAttribute('disabled', '');");
    assert_eq!(set.full, Some("root_or_body"), "{set:?}");
    let (set, _) = check(STATE_HAS, "document.getElementById('b1').disabled = true;");
    assert_eq!(set.full, Some("root_or_body"), "{set:?}");
    // `:link` is read through `body:has(:link)`, and by `.x:link` on the anchor itself.
    let (set, _) = check(STATE_HAS, "document.getElementById('a1').setAttribute('href', '/p');");
    assert_eq!(set.full, Some("root_or_body"), "{set:?}");
    // `.x:link` alone: the anchor is restyled, no `:has()` above it.
    let page = STATE_HAS.replace("body:has(:link) .y{color:teal}", "");
    let (set, ids) = check(&page, "document.getElementById('a1').setAttribute('href', '/p');");
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["a1"]) & STYLE, STYLE, "{set:?}");
}

#[test]
fn text_edits_and_empty() {
    let script = "document.getElementById('p1').firstChild.data = 'Changed text';";
    let (set, ids) = check(&PAGE.replace(".box:empty{height:7px}", ""), script);
    assert_eq!(set.bits(ids["p1"]), LAYOUT, "a text edit restyles nothing");
    // With an `:empty` rule, a parent the rule's compound (`.box`) can match is restyled; `#p1` is not one.
    let (set, ids) = check(PAGE, script);
    assert_eq!(set.bits(ids["p1"]), LAYOUT, "EMPTY-MATCH: the `:empty` compound is matched before the parent is marked");
    let (set, ids) = check(PAGE, "document.getElementById('e1').textContent = 'now full';");
    assert_eq!(set.bits(ids["e1"]) & STYLE, STYLE, ":empty flips");
    check(PAGE, "document.getElementById('e1').appendChild(document.createTextNode('x'));");
}

#[test]
fn inner_html_restyles_the_new_children() {
    let (set, ids) =
        check(PAGE, "document.getElementById('s1').innerHTML = '<div class=title>New</div><span class=on>x</span>';");
    assert_eq!(set.bits(ids["s1"]) & (SUBTREE_STYLE | BOX), SUBTREE_STYLE | BOX);
    check(PAGE, "document.getElementById('theme').innerText = 'plain';");
}

#[test]
fn writes_the_index_cannot_place_are_full() {
    // A `:has()` nested in a `:has()` argument (LAT6 and F4 scope the rest).
    let has = PAGE.replace(".on{color:red}", ".on{color:red} .title:has(+ p:has(.hot)){color:red}");
    let (set, _) = check(&has, "document.getElementById('p1').classList.add('hot');");
    assert!(set.full.is_some(), "{set:?}");
    let (set, _) = check(PAGE, "document.body.classList.add('on');");
    assert_eq!(set.full, Some("root_or_body"));
    let (set, _) = check(
        PAGE,
        "var s = document.createElement('style'); s.textContent = '.item{color:blue}'; \
         document.head.appendChild(s);",
    );
    assert_eq!(set.full, Some("sheet"));
    let (set, _) = check(PAGE, "document.querySelector('style').firstChild.data += '#other{color:red}';");
    assert_eq!(set.full, Some("sheet"));
}

/// `:has()` matches, so the anchor's style really changes when a child is
/// added under it or removed from it: the set covers it both ways, scoped
/// to the anchor since LAT6 (it was full).
#[test]
fn a_child_list_write_under_a_has_anchor_covers_the_anchor() {
    let has = PAGE.replace(".on{color:red}", ".on{color:red} .card:has(.hot){color:red}");
    let add = "var e = document.createElement('b'); e.className = 'hot'; e.id = 'hot'; \
               document.getElementById('p1').appendChild(e);";
    let (set, ids) = check(&has, add);
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["s1"]) & STYLE, STYLE);
    let (set, _) = check_after(&has, add, "document.getElementById('hot').remove();");
    assert_eq!(set.full, None, "{set:?}");
    // Without a `:has()` rule the same write stays a subtree restyle.
    let (set, _) = check(PAGE, add);
    assert_eq!(set.full, None);
}

#[test]
fn many_writes_in_one_flush() {
    check(
        PAGE,
        "var ids = ['s1','s2','i1','l1','l3','d1','other','e1']; \
         for (var i = 0; i < ids.length; i++) document.getElementById(ids[i]).style.width = (50 + i) + 'px'; \
         document.getElementById('theme').classList.toggle('dark'); \
         document.getElementById('l3').classList.add('sel');",
    );
}

#[test]
fn checkedness_restyles_state_readers() {
    let page = "<!DOCTYPE html><html><head><style>input:checked + label{color:red}</style></head><body>\
        <div id=w><input id=c type=checkbox><label id=lab>L</label></div></body></html>";
    let (set, ids) = check(page, "document.getElementById('c').checked = true;");
    assert_eq!(set.bits(ids["lab"]) & STYLE, STYLE);
}

/// The synthetic page under `websuite/perf/` is about 5k elements, and one
/// tick of its timer variant is 4-8 inline style writes, each a single
/// dirty node.
#[test]
fn synthetic_timer_page_ticks_dirty_a_handful_of_nodes() {
    let page = include_str!("../../../websuite/perf/restyle-5k/index.html");
    let d = Document::parse_html(page).unwrap();
    let mut elements = 0;
    d.traverse(|n| elements += n.is_element() as usize);
    assert!((4500..6000).contains(&elements), "{elements} elements");
    let timer = include_str!("../../../websuite/perf/restyle-5k-timer/index.html");
    let setup = timer.rsplit("<script>").next().and_then(|s| s.split("</script>").next()).expect("the timer script");
    let (set, _) = check_after(timer, setup, "tick();");
    assert_eq!(set.would_path(), "subtree", "{set:?}");
    assert!((4..=8).contains(&set.nodes.len()), "a tick writes 4-8 rows: {set:?}");
    assert!(set.nodes.values().all(|bits| *bits == STYLE | PAINT), "{set:?}");
}

// ---------------------------------------------------------------------------
// LAT6 (Pete's flag-on log, 11-05): walmart inserts or removes one element
// every ~280 ms, and each of those writes was `would_path=full
// full_reason=has` because some `:has()` rule was in the sheets. A
// child-list write, or a write to a token a `:has()` argument names, can
// change only the `:has()` subjects above the written node: those
// ancestors the compound carrying the `:has()` can match.
// ---------------------------------------------------------------------------

fn with_rule(rule: &str) -> String {
    PAGE.replace(".on{color:red}", &format!(".on{{color:red}} {rule}"))
}

const ADD_HOT: &str = "var e = document.createElement('b'); e.className = 'hot'; e.id = 'hot'; \
                       document.getElementById('p1').appendChild(e);";

#[test]
fn a_child_list_write_under_a_has_subject_restyles_the_subject() {
    let has = with_rule(".card:has(.hot){color:red}");
    let (set, ids) = check(&has, ADD_HOT);
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["s1"]) & STYLE, STYLE, "the card is the subject above the write");
    assert_eq!(set.bits(ids["wrap"]), 0, "#wrap is no .card");
    // The card, the new element and the parent (the sheet reads `:empty`).
    assert!(style_bits(&set) <= 3, "{set:?}");
    let (set, ids) = check_after(&has, ADD_HOT, "document.getElementById('hot').remove();");
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["s1"]) & STYLE, STYLE);
}

#[test]
fn a_class_a_has_argument_names_restyles_the_subjects_above_it() {
    let has = with_rule(".card:has(.hot){color:red}");
    let (set, ids) = check(&has, "document.getElementById('p1').classList.add('hot');");
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["s1"]) & STYLE, STYLE);
    // Off a card, nothing a `:has()` reads changed.
    let (set, ids) = check(&has, "document.getElementById('other').classList.add('hot');");
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["s1"]), 0);
}

/// The subject sits left of a combinator: what is under it is restyled.
#[test]
fn a_has_subject_left_of_a_combinator_restyles_its_subtree() {
    let has = with_rule(".card:has(.hot) .title{color:red} .card:has(.hot) + .item{color:blue}");
    let (set, ids) = check(&has, ADD_HOT);
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["s1"]) & SUBTREE_STYLE, SUBTREE_STYLE, "the title under the card");
    assert_eq!(set.bits(ids["s2"]) & STYLE, STYLE, "the item after the card");
    check_after(&has, ADD_HOT, "document.getElementById('hot').remove();");
}

/// F4: a relative selector that starts with `+` or `~` names a subject before
/// the written node, or before one of its ancestors (`:has(+ p .hot)`): the
/// earlier siblings the compound carrying the `:has()` can match are
/// restyled, not the page. Youtube's `:has(+ytd-rich-section-renderer)` made
/// every write in its sheets' reach full (`has`).
#[test]
fn a_sibling_relative_has_restyles_the_earlier_siblings_it_can_match() {
    let has = with_rule(".title:has(+ .hot){color:red}");
    let (set, _) = check(&has, "document.getElementById('p1').classList.add('hot');");
    assert_eq!(set.full, None, "{set:?}");
    assert!(style_bits(&set) <= 2, "the title and the paragraph: {set:?}");
    let (set, _) = check_after(
        &has,
        "document.getElementById('p1').classList.add('hot');",
        "document.getElementById('p1').classList.remove('hot');",
    );
    assert_eq!(set.full, None, "{set:?}");
    // A `.hot` inserted right after the title, and taken away again.
    let insert = "var e = document.createElement('i'); e.className = 'hot'; e.id = 'hot'; \
                  document.getElementById('s1').insertBefore(e, document.getElementById('p1'));";
    let (set, _) = check(&has, insert);
    assert_eq!(set.full, None, "{set:?}");
    let (set, _) = check_after(&has, insert, "document.getElementById('hot').remove();");
    assert_eq!(set.full, None, "{set:?}");
    // The paragraph that was the `.hot` sibling leaves: the title loses the match.
    let (set, _) = check_after(
        &has,
        "document.getElementById('p1').classList.add('hot');",
        "document.getElementById('p1').remove();",
    );
    assert_eq!(set.full, None, "{set:?}");
    // Deeper: the `.hot` is under the title's next sibling.
    let (set, _) = check(&with_rule(".title:has(+ p .hot){color:red}"), ADD_HOT);
    assert_eq!(set.full, None, "{set:?}");
    // `~`: any later sibling.
    let (set, _) = check(&with_rule(".title:has(~ .hot){color:red}"), "document.getElementById('p1').classList.add('hot');");
    assert_eq!(set.full, None, "{set:?}");
    // Off the rule's reach, nothing a `:has()` reads changed; the scoped ones stay scoped.
    let both = with_rule(".title:has(+ .hot){color:red} .card:has(.hot){color:red}");
    let (set, ids) = check(&both, "document.getElementById('other').classList.add('hot');");
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["s1"]), 0);
}

/// HAS-ARGUMENT-FILTER: a `:has()` whose subject compound is bare
/// (youtube's `:has(>[role=dialog]:not([aria-hidden=true]) .x) [dialog]`)
/// matches every ancestor, the body and the root included, so each write a
/// `:has()` argument could read went the full path (`root_or_body`). As
/// Blink does, a child-list write walks the subjects only when what came or
/// went holds an element some argument compound can match, and a token
/// write only when the element matches the argument compound the token sits
/// in, but for the token itself.
#[test]
fn a_bare_has_subject_walks_only_for_writes_its_argument_can_see() {
    let rule = ":has(> [role=dialog]:not([aria-hidden=true]) .hot) .title{color:red} :has(> .hot) .title{color:blue}";
    let has = with_rule(rule);
    // An element no argument compound matches comes and goes: no walk.
    let plain = "var e = document.createElement('i'); e.id = 'plain'; document.getElementById('p1').appendChild(e);";
    let (set, _) = check(&has, plain);
    assert_eq!(set.full, None, "{set:?}");
    let (set, _) = check_after(&has, plain, "document.getElementById('plain').remove();");
    assert_eq!(set.full, None, "{set:?}");
    // `aria-hidden` on an element without `role=dialog`: the argument cannot see it.
    let (set, _) = check(&has, "document.getElementById('p1').setAttribute('aria-hidden', 'true');");
    assert_eq!(set.full, None, "{set:?}");
    // What the arguments can see still walks (and reaches the body: the full path).
    let (set, _) = check(&has, ADD_HOT);
    assert!(set.full.is_some(), "{set:?}");
    let dialog = "var d = document.getElementById('p1'); d.setAttribute('role', 'dialog'); \
                  var e = document.createElement('b'); e.className = 'hot'; d.appendChild(e);";
    let (set, _) = check_after(&has, dialog, "document.getElementById('p1').setAttribute('aria-hidden', 'true');");
    assert!(set.full.is_some(), "{set:?}");
    // A position read inside an argument keeps every child-list write walking.
    let positional = with_rule(":has(> .hot:first-child) .title{color:red}");
    let (set, _) = check(&positional, plain);
    assert!(set.full.is_some(), "{set:?}");
}

/// F4: list items before a section, as youtube's rich grid has them
/// (`ytd-rich-item-renderer:has(+ ytd-rich-section-renderer)`): inserting a
/// section restyles the item before it, not the hundred others.
#[test]
fn a_sibling_has_in_a_long_list_restyles_the_item_before_the_write() {
    let mut html = String::from(
        "<!DOCTYPE html><html><head><style>.it{padding:2px} .it:has(+ .sec){color:rgb(200, 0, 0)}</style></head>\
         <body><div id=grid>",
    );
    for i in 0..100 {
        html.push_str(&format!("<div class=it id=it{i}>item {i}</div>"));
    }
    html.push_str("</div></body></html>");
    let insert = "var s = document.createElement('div'); s.className = 'sec'; s.id = 'sec'; \
                  document.getElementById('grid').insertBefore(s, document.getElementById('it50'));";
    let (set, ids) = check(&html, insert);
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["it49"]) & STYLE, STYLE, "the item before the section");
    assert!(style_bits(&set) <= 4, "not the list: {set:?}");
    let (set, ids) = check_after(&html, insert, "document.getElementById('sec').remove();");
    assert_eq!(set.full, None, "{set:?}");
    assert_eq!(set.bits(ids["it49"]) & STYLE, STYLE);
}

/// Walmart's shape: a 280 ms timer inserts and removes one badge on one of
/// 200 cards whose sheet has a `:has()` rule. Each tick's relayout is a
/// subtree restyle of the card and the badge, and the rule follows it.
#[test]
fn a_timer_toggling_one_node_under_a_has_rule_dirties_its_card() {
    let mut html = String::from(
        "<!DOCTYPE html><html><head><style>body{margin:0;font:14px/18px sans-serif}\
         .card{padding:4px;border:1px solid #ccc;color:black} .card:has(.badge){color:rgb(200, 0, 0)}\
         </style></head><body><div id=grid>",
    );
    for i in 0..200 {
        html.push_str(&format!("<div class=card id=c{i}><span>card {i}</span></div>"));
    }
    html.push_str(
        "</div><script>setInterval(function () { var c = document.getElementById('c7'); \
         var b = c.querySelector('.badge'); if (b) { b.remove(); } else { b = document.createElement('i'); \
         b.className = 'badge'; b.textContent = 'new'; c.appendChild(b); } }, 280);</script></body></html>",
    );
    let (mut engine, view) = load(&html);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let colour = |engine: &mut Engine| {
        engine.execute_script(view, "String(getComputedStyle(document.getElementById('c7')).color)").expect("script")
    };
    let card = {
        let document = engine.views[&view].document.clone().expect("document");
        document.get_element_by_id("c7").expect("c7").id.raw()
    };
    for (tick, want) in [(1, "rgb(200, 0, 0)"), (2, "rgb(0, 0, 0)"), (3, "rgb(200, 0, 0)")] {
        let timers = |engine: &Engine| engine.relayout_stats(view).expect("view").by_first_cause.get("timer");
        let before = timers(&engine);
        rt.block_on(engine.pump_live(view, 300));
        assert_eq!(timers(&engine), before + 1, "tick {tick}: one timer relayout");
        let set = engine.views[&view].last_dirty.clone().expect("a set");
        assert_eq!(set.would_path(), "subtree", "tick {tick}: {set:?}");
        assert_eq!(set.bits(card) & STYLE, STYLE, "tick {tick}: the card is the subject");
        assert!(style_bits(&set) <= 2, "tick {tick}: the card and the badge, not the page: {set:?}");
        assert!(colour(&mut engine).contains(want), "tick {tick}: {}", colour(&mut engine));
    }
}

// #1784 R1 (HOLD): two missed restyles.
// (1) F4: a sibling argument that goes on along the siblings (`:has(+ p + .x)`,
// `:has(+ p ~ .x)`) reaches more than one element back, so the `+`-only walk is not enough.
#[test]
fn a_sibling_has_with_more_than_one_sibling_step_restyles_subjects_further_back() {
    for rule in [".t:has(+ p + .hot)", ".t:has(+ p ~ .hot)", ".t:has(~ p + .hot)", ".t:has(+ p + p ~ .hot)"] {
        let page = format!(
            "<!DOCTYPE html><html><head><style>{rule}{{color:red}}</style></head><body>\
             <div class=t id=t>t</div><p id=pa>a</p><p id=pb>b</p><p id=pc>c</p></body></html>"
        );
        for script in [
            "document.getElementById('pb').classList.add('hot');",
            "document.getElementById('pc').classList.add('hot');",
            "var p = document.createElement('p'); p.className = 'hot'; document.getElementById('pc').after(p);",
        ] {
            let (set, _) = check(&page, script);
            assert!(set.full.is_none(), "{rule} `{script}`: {set:?}");
        }
    }
}

// (2) HAS-ARGUMENT-FILTER: the token filter matched the element as it is after the flush, so
// taking away two tokens of one argument compound in one flush walked no subject.
#[test]
fn a_has_argument_match_lost_to_several_token_writes_in_one_flush_restyles_the_subject() {
    let classes = "<!DOCTYPE html><html><head><style>.card:has(.x.y){color:red} .card:has(#a.x){color:blue}</style></head><body>\
        <div class=card id=s1><p id=p1 class='x y'>p</p></div><div class=card id=s2><p id=a class=x>q</p></div></body></html>";
    for script in [
        "document.getElementById('p1').className = '';",
        "var p = document.getElementById('p1'); p.classList.remove('x'); p.classList.remove('y');",
        "var p = document.getElementById('p1'); p.className = 'x'; p.className = '';",
        "var p = document.getElementById('a'); p.id = ''; p.className = '';",
    ] {
        let (set, ids) = check(classes, script);
        assert!(set.full.is_none(), "`{script}`: {set:?}");
        assert!(set.bits(ids["s1"]) & STYLE != 0 || set.bits(ids["s2"]) & STYLE != 0, "`{script}`: {set:?}");
    }
    let attributes = "<!DOCTYPE html><html><head><style>.card:has([role=dialog][aria-modal]){color:red}</style></head><body>\
        <div class=card id=s1><p id=p1 role=dialog aria-modal=true>p</p></div></body></html>";
    for script in [
        "var p = document.getElementById('p1'); p.removeAttribute('role'); p.removeAttribute('aria-modal');",
        "var p = document.getElementById('p1'); p.setAttribute('role', 'note'); p.removeAttribute('aria-modal');",
        "var p = document.getElementById('p1'); p.removeAttribute('aria-modal'); p.style.color = 'blue';",
    ] {
        let (set, ids) = check(attributes, script);
        assert!(set.full.is_none(), "`{script}`: {set:?}");
        assert_eq!(set.bits(ids["s1"]) & STYLE, STYLE, "`{script}`: {set:?}");
    }
}
