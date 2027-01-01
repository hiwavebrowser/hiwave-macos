//! Which `:has()` arguments the writes of one flush can answer differently (HAS-REACH).
//!
//! A `:has()` subject above a write is restyled only if the write can change its answer. For an
//! argument that reads nothing but each element's own tag, class, id and attributes, and only
//! descendant and child combinators ([`PlainArgument`]), the elements that answer it (one for each
//! of its compounds) answer it differently after a flush only if
//!
//! - the place of one of them under the subject changed. The topmost change of place is a
//!   child-list write whose part (what it put in or took out) holds the last of them, so some
//!   element of the part fits the argument's LAST compound; or
//! - one of them began or stopped to fit its compound. Then the attribute written is named by that
//!   compound, and the element fits what else the compound asks.
//!
//! "Fits" means before the flush or after it. The flush is asked once, at its end, so what it wrote
//! in between is not seen: a class or id written in the flush counts with every value it had since,
//! any other attribute written as fitting whatever a compound asks of it, and a part holds what was
//! taken out of it in the same flush as well.
//! What is not known (every child replaced, a node that is gone) counts as fitting. So two writes
//! whose values hide each other still restyle the subject.

use super::SelectorMatcher;
use crate::restyle_invalidation::{block_end, unquoted, InvalidationIndex};
use rustkit_bindings::{MutationKind, MutationLog};
use rustkit_dom::{Document, Node, NodeId, NodeType};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What `MutationRecord::old` says of a write that replaced every child, when none was an element.
const ONLY_TEXT: &str = rustkit_bindings::REPLACED_TEXT;

/// Pseudo-classes of an element's own that no child-list write flips on an element it leaves where it is.
/// Any other keeps an argument from being plain.
const OWN_STATE: [&str; 7] = ["hover", "active", "focus", "focus-visible", "link", "any-link", "visited"];

/// How many nodes one flush looks at in the parts of its child-list writes. Past it every part counts
/// as fitting, as without this check.
const MAX_LOOKED_AT: usize = 1 << 14;

/// Whether no list inside `compound` holds a combinator (`:not(a b)`, `:is(.x > .y)`).
pub(crate) fn reads_one_element(compound: &str) -> bool {
    let chars: Vec<char> = unquoted(compound).chars().collect();
    let mut bare = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            i = block_end(&chars, i, '[', ']');
        } else {
            bare.push(chars[i]);
        }
        i += 1;
    }
    bare.split(['(', ',', ')']).all(|part| !part.trim().contains(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~')))
}

/// The attributes written on one node (names lowercased), with the values of a class or an id before each write.
type Written = HashMap<String, Vec<Option<String>>>;

/// A compound of a plain argument: what an element must carry of its own, and every name it reads.
struct Compound {
    /// Tag, classes, id and attribute selectors; pseudo-classes dropped (a wider match).
    carried: super::AncestorCompound,
    /// As `HasSubject::tokens`, for this compound.
    tokens: Vec<(char, String)>,
}

impl Compound {
    /// Whether `node` fits now or fitted at any time in the flush, as far as `written` tells.
    fn fits(&self, node: &Rc<Node>, written: Option<&Written>) -> bool {
        let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
            return false;
        };
        let wrote = |name: &str| written.is_some_and(|w| w.contains_key(name));
        let had = |name: &str, fits: &dyn Fn(&str) -> bool| {
            let before = written.and_then(|w| w.get(name)).into_iter().flatten().flatten();
            attributes.get(name).into_iter().chain(before).any(|value| fits(value))
        };
        let c = &self.carried;
        c.tag.as_deref().is_none_or(|t| t.eq_ignore_ascii_case(tag_name))
            && c.id.as_ref().is_none_or(|want| had("id", &|id| id == want))
            && (c.classes.is_empty()
                || had("class", &|own| c.classes.iter().all(|want| own.split_ascii_whitespace().any(|o| o == want))))
            && c.attrs.iter().all(|test| {
                wrote(&SelectorMatcher::attr_selector_name(test).to_ascii_lowercase())
                    || SelectorMatcher.match_attribute_selector(test, attributes)
            })
    }
}

/// A `:has()` argument whose answer follows from its elements' own tag, class, id and attributes and
/// from who is under whom.
pub(crate) struct PlainArgument {
    text: String,
    compounds: Vec<Compound>,
}

impl std::fmt::Debug for PlainArgument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl PartialEq for PlainArgument {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl PlainArgument {
    /// `argument` (one member of the list, as written) read as a plain one; `None` if it is not.
    pub(crate) fn read(argument: &str) -> Option<Rc<Self>> {
        let text = argument.trim();
        let rest = text.strip_prefix('>').unwrap_or(text).trim();
        // A sibling, a namespace, a nesting selector or a pseudo-element: not plain.
        if rest.starts_with(['+', '~', '>']) || rest.replace("|=", "").contains(['|', '&']) || rest.contains("::") {
            return None;
        }
        let tokens = SelectorMatcher.tokenize_selector(rest);
        let (_, last) = tokens.last()?;
        if !last.is_empty() || tokens.iter().any(|(_, c)| !matches!(c.trim(), "" | ">")) {
            return None;
        }
        let compounds = tokens
            .iter()
            .map(|(compound, _)| {
                let tokens = InvalidationIndex::own_tokens(compound)?;
                let plain = |(kind, name): &(char, String)| *kind != ':' || OWN_STATE.contains(&name.as_str());
                tokens.iter().all(plain).then(|| Compound {
                    carried: super::AncestorCompound::parse(&crate::restyle_invalidation::plain_compound(compound)),
                    tokens,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Rc::new(Self { text: text.to_string(), compounds }))
    }

    /// Whether a write of `token` on `node` can change the answer.
    fn answers_differently(&self, node: &Rc<Node>, token: (char, &str), written: Option<&Written>) -> bool {
        self.compounds
            .iter()
            .any(|c| c.tokens.iter().any(|(k, n)| *k == token.0 && n == token.1) && c.fits(node, written))
    }
}

/// What one flush wrote, as far as a plain argument reads it.
#[derive(Default)]
struct Journal {
    written: HashMap<usize, Written>,
    /// The nodes taken out of each node.
    left: HashMap<usize, Vec<usize>>,
    /// The nodes whose element children were all replaced: what they were is not known.
    replaced: HashSet<usize>,
}

/// The arguments whose subjects one write can restyle.
pub(crate) enum Reached {
    /// Every one that names what was written.
    All,
    /// Of the plain ones, only these (by place in `InvalidationIndex::has_subjects`).
    Plain(HashSet<usize>),
}

impl Reached {
    pub(crate) fn holds(&self, at: usize, argument: Option<&Rc<PlainArgument>>) -> bool {
        match self {
            Reached::All => true,
            Reached::Plain(reached) => argument.is_none() || reached.contains(&at),
        }
    }
}

/// One flush's writes, asked which `:has()` arguments each of them can answer differently. Nothing is
/// read of the log until a write meets a rule with `:has()`.
pub(crate) struct Turn<'a> {
    log: &'a MutationLog,
    document: &'a Document,
    journal: OnceCell<Journal>,
    /// The plain arguments whose last compound each node looked at fits.
    fits: RefCell<HashMap<usize, Rc<[usize]>>>,
    looked_at: Cell<usize>,
}

impl<'a> Turn<'a> {
    pub(crate) fn new(log: &'a MutationLog, document: &'a Document) -> Self {
        Self {
            log,
            document,
            journal: OnceCell::new(),
            fits: RefCell::default(),
            looked_at: Cell::new(0),
        }
    }

    fn journal(&self) -> &Journal {
        self.journal.get_or_init(|| {
            let mut journal = Journal::default();
            for record in &self.log.records {
                match record.kind {
                    MutationKind::Attribute | MutationKind::Style => {
                        let name = record.attr.as_deref().unwrap_or("style").to_ascii_lowercase();
                        let before = journal.written.entry(record.node).or_default().entry(name).or_default();
                        if record.old.is_some() && !before.contains(&record.old) {
                            before.push(record.old.clone());
                        }
                    }
                    MutationKind::ChildList => match (record.child, record.gap) {
                        (Some(child), Some(_)) => journal.left.entry(record.node).or_default().push(child),
                        (Some(_), None) => {}
                        (None, _) if record.old.as_deref() == Some(ONLY_TEXT) => {}
                        (None, _) => {
                            journal.replaced.insert(record.node);
                        }
                    },
                    MutationKind::Text | MutationKind::FormValue | MutationKind::Tree => {}
                }
            }
            journal
        })
    }

    /// The arguments a write of `token` on `node` can answer differently. `index` is the document's:
    /// a write in a shadow tree with a `:has()` rule is the full path (`DirtySet::shadow_scope`).
    pub(crate) fn token(&self, index: &InvalidationIndex, node: &Rc<Node>, token: (char, &str)) -> Reached {
        let written = self.journal().written.get(&node.id.raw());
        let plain = index.has_subjects.iter().enumerate().filter_map(|(at, s)| Some((at, s.argument.as_ref()?)));
        Reached::Plain(plain.filter(|(_, a)| a.answers_differently(node, token, written)).map(|(at, _)| at).collect())
    }

    /// The arguments a child-list write under `parent` can answer differently: `child` came or went,
    /// or (`None`) all children were replaced.
    pub(crate) fn part(&self, index: &InvalidationIndex, parent: &Rc<Node>, child: Option<usize>) -> Reached {
        if index.has_subjects.iter().all(|s| s.argument.is_none()) {
            return Reached::All;
        }
        let journal = self.journal();
        let mut stack = match child.map(|c| self.document.get_node(NodeId::new(c))) {
            Some(Some(child)) => vec![child],
            Some(None) => return Reached::All,
            None if journal.replaced.contains(&parent.id.raw()) => return Reached::All,
            None => parent.children(),
        };
        let mut seen: HashSet<usize> = HashSet::new();
        let mut reached: HashSet<usize> = HashSet::new();
        while let Some(node) = stack.pop() {
            let raw = node.id.raw();
            if !seen.insert(raw) {
                continue;
            }
            self.looked_at.set(self.looked_at.get() + 1);
            if self.looked_at.get() > MAX_LOOKED_AT || journal.replaced.contains(&raw) {
                return Reached::All;
            }
            reached.extend(self.fits(index, &node).iter());
            for left in journal.left.get(&raw).into_iter().flatten() {
                match self.document.get_node(NodeId::new(*left)) {
                    Some(left) => stack.push(left),
                    None => return Reached::All,
                }
            }
            stack.extend(node.children());
        }
        Reached::Plain(reached)
    }

    fn fits(&self, index: &InvalidationIndex, node: &Rc<Node>) -> Rc<[usize]> {
        let raw = node.id.raw();
        if let Some(known) = self.fits.borrow().get(&raw) {
            return known.clone();
        }
        let written = self.journal().written.get(&raw);
        let fits: Rc<[usize]> = index
            .has_subjects
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.argument.as_ref().and_then(|a| a.compounds.last()).is_some_and(|last| last.fits(node, written))
            })
            .map(|(at, _)| at)
            .collect();
        self.fits.borrow_mut().insert(raw, fits.clone());
        fits
    }
}
