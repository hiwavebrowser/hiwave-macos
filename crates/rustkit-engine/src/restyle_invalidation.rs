//! Incremental restyle, step 1: record and classify
//! (`docs/design/INCREMENTAL_RESTYLE.md` §2, §3.1, §5 PR 1).
//!
//! - [`InvalidationIndex`]: for each class, id, attribute name and
//!   pseudo-class the sheets' selectors name, where it appears (subject,
//!   ancestor compound, left of a sibling combinator, or somewhere this
//!   cannot place), and whether its rule reads position among siblings.
//!   Built with the rule index (`Engine::build_rule_index`).
//! - [`DirtySet`]: the bindings' per-node [`MutationLog`] run through the
//!   index (the note's §2 table): which nodes the writes could restyle, and
//!   whether only a full restyle would do.
//!
//! Nothing decides on either yet. The engine logs the set on the
//! `relayout cause=...` line and keeps it on the view, and relayout still
//! rebuilds the whole page. Being conservative here costs time later,
//! never correctness: anything the index cannot place is `ANYWHERE`.

use super::SelectorMatcher;
use rustkit_bindings::{MutationKind, MutationLog};
use rustkit_css::css_ident;
use rustkit_dom::{Document, Node, NodeId};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Where a token appears, as [`InvalidationIndex`] flags.
pub(crate) const SUBJECT: u8 = 1;
/// In a compound left of a descendant or child combinator.
pub(crate) const ANCESTOR: u8 = 2;
/// In a compound left of a `+` or `~` combinator.
pub(crate) const SIBLING: u8 = 4;
/// Somewhere the index cannot place (`:has()`, a combinator inside
/// `:is()`/`:not()`, a shadow pseudo, an unparsed selector): any element
/// may change.
pub(crate) const ANYWHERE: u8 = 8;
/// Some rule naming the token also reads position among siblings.
pub(crate) const POSITIONAL: u8 = 16;
/// In a `:has()` argument the index can scope (LAT6): a change to the token
/// can change the `:has()` subjects above the element
/// ([`InvalidationIndex::has_subjects`]).
pub(crate) const IN_HAS: u8 = 32;

/// Pseudo-classes whose selector argument is a compound list matched
/// against the element itself.
const SAME_ELEMENT_LISTS: [&str; 6] = ["not", "is", "where", "matches", "-webkit-any", "-moz-any"];

/// Pseudo-classes decided by an element's place among its siblings, or by
/// its children.
const STRUCTURAL: [&str; 11] = [
    "nth-child",
    "nth-last-child",
    "nth-of-type",
    "nth-last-of-type",
    "first-child",
    "last-child",
    "only-child",
    "first-of-type",
    "last-of-type",
    "only-of-type",
    "empty",
];

/// Pseudo-classes no attribute write can flip. Every other one may read an
/// attribute (`:checked`, `:disabled`, `:link`, `:required`, `:lang()`,
/// ...), so an attribute write consults them all.
const NOT_ATTRIBUTE_STATE: [&str; 9] =
    ["hover", "active", "focus", "focus-within", "focus-visible", "root", "scope", "before", "after"];

/// Where the sheets' selectors name each class, id, attribute and
/// pseudo-class (see the module docs).
#[derive(Default, Debug)]
pub(crate) struct InvalidationIndex {
    pub(crate) classes: HashMap<String, u8>,
    pub(crate) ids: HashMap<String, u8>,
    /// Lowercased attribute names.
    pub(crate) attributes: HashMap<String, u8>,
    /// Lowercased pseudo-class names, without the colon.
    pub(crate) pseudos: HashMap<String, u8>,
    /// Some rule reads position among siblings: a structural pseudo-class
    /// or a `+`/`~` combinator. An insert or a remove can then restyle the
    /// parent's other children.
    pub(crate) positional: bool,
    /// The compounds (tag, classes, id and attribute selectors only, pseudo-classes dropped, parsed once) that a
    /// positional rule reads position for: the compound that carries a structural pseudo-class, and
    /// the one right of a `+` or `~`. An insert or remove restyles a sibling only if one matches it
    /// (POSITIONAL-SCOPE).
    pub(crate) positional_targets: Vec<Carrier>,
    /// Some positional rule the index cannot place (inside `:has()`, or a complex `:is()` member):
    /// every sibling may change.
    pub(crate) positional_any: bool,
    /// Some rule uses `:has()`: a structure change can restyle ancestors.
    pub(crate) has: bool,
    /// One entry per `:has()` argument: the compound that carries it and
    /// the tokens that argument names. A write under one of the compound's
    /// elements, or to a token the argument names, restyles that element
    /// as its place says (LAT6, HAS-SCOPE).
    pub(crate) has_subjects: Vec<HasSubject>,
    /// Some `:has()` the index cannot scope: it sits where the index places
    /// nothing (inside another `:has()`, or in a shadow pseudo or an
    /// unparsed selector). Every write `has` covers is then full.
    pub(crate) has_anywhere: bool,
    /// The compound (plain, and where it sits) whose `:has()` arguments
    /// `note_compound` is reading; none outside a placeable one.
    has_compound: Option<(String, u8)>,
    /// Collects the tokens of the `:has()` argument being read.
    has_tokens: Option<Vec<(char, String)>>,
    /// The compounds that carry `:empty` (tag, classes, id and attributes only), parsed once: a child-list change
    /// restyles the parent for the `:empty` rules only if the parent matches one (EMPTY-MATCH).
    pub(crate) empty_targets: Vec<Carrier>,
    /// Some `:empty` the index cannot place (inside a complex `:is()` member, `:has()`, or an unparsed
    /// selector): every parent may change.
    pub(crate) empty_any: bool,
    /// How many complex selectors deep `note_complex` is: 0 for a rule's own members.
    depth: u32,
}

/// One `:has()` argument and the compound that carries it.
#[derive(Debug, PartialEq)]
pub(crate) struct HasSubject {
    /// The carrying compound as tag, classes, id and attribute selectors
    /// only (every pseudo-class dropped: a wider match).
    pub(crate) compound: String,
    /// Where the compound sits: `SUBJECT`, `ANCESTOR` or `SIBLING`.
    pub(crate) at: u8,
    /// The classes (`.`), ids (`#`), attributes (`[`, lowercased) and
    /// pseudo-classes (`:`) the argument names.
    pub(crate) tokens: Vec<(char, String)>,
    /// The argument starts with `+` or `~`: the subject is an earlier
    /// sibling of the written node or of one of its ancestors, not an
    /// ancestor. `'+'` reaches the one before, `'~'` any before.
    pub(crate) beside: Option<char>,
}

/// A compound (tag, classes, id and attributes) parsed once, when the index is built, so a mutation
/// matches it without parsing.
pub(crate) struct Carrier {
    text: String,
    parsed: super::AncestorCompound,
}

impl std::fmt::Debug for Carrier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl Carrier {
    /// Whether `node` carries what the compound needs. Anything but an element does (conservative).
    fn matches(&self, node: &Rc<Node>) -> bool {
        match &node.node_type {
            rustkit_dom::NodeType::Element { tag_name, attributes, .. } => {
                let classes = super::element_classes(attributes);
                self.parsed.matches_carried(tag_name, &classes, attributes.get("id"), Some(attributes))
            }
            _ => true,
        }
    }
}

/// File the plain form of `compound` in `list`, once.
fn push_carrier(list: &mut Vec<Carrier>, compound: &str) {
    let text = plain_compound(compound);
    if !list.iter().any(|c| c.text == text) {
        let parsed = super::AncestorCompound::parse(&text);
        list.push(Carrier { text, parsed });
    }
}

impl InvalidationIndex {
    /// Record one rule's selector (a list).
    pub(crate) fn note_selector(&mut self, selector: &str) {
        for member in SelectorMatcher::split_top_level_commas(selector) {
            self.note_complex(member.trim(), None, false);
        }
    }

    /// One complex selector. `forced` places every token in it (`ANYWHERE`
    /// inside `:has()`); `outer_positional` is the flag of the selector it
    /// is a member of.
    fn note_complex(&mut self, member: &str, forced: Option<u8>, outer_positional: bool) {
        let tokens = SelectorMatcher.tokenize_selector(member);
        let bare = unquoted(member);
        let count = |c: char| bare.matches(c).count();
        let balanced = count('(') == count(')') && count('[') == count(']');
        let well_formed = tokens.last().is_some_and(|(_, combinator)| combinator.is_empty());
        if !balanced || !well_formed || member.contains('&') {
            // Unparsed, or nesting the sheet parser left in: place nothing.
            self.empty_any |= member.to_ascii_lowercase().contains(":empty");
            self.depth += 1;
            self.note_compound(member, ANYWHERE, false);
            self.depth -= 1;
            return;
        }
        let own_positional = tokens.iter().any(|(_, c)| c == "+" || c == "~")
            || STRUCTURAL.iter().any(|name| member.contains(&format!(":{name}")));
        let positional = outer_positional || own_positional;
        self.positional |= positional;
        let rule_level = self.depth == 0 && forced.is_none() && !outer_positional;
        if !rule_level && member.to_ascii_lowercase().contains(":empty") {
            // An `:empty` inside a `:has()` or a list member: not placed, so any parent may change.
            self.empty_any = true;
        }
        if own_positional && !rule_level {
            // A position read inside a `:has()` or a list member: not placed, so any sibling may change.
            self.positional_any = true;
        }
        for (i, (compound, combinator)) in tokens.iter().enumerate() {
            let lower = compound.to_ascii_lowercase();
            if rule_level && lower.contains(":empty") {
                push_carrier(&mut self.empty_targets, compound);
            }
            // `:empty` reads the element's own children, not its place among siblings.
            if rule_level
                && (STRUCTURAL.iter().any(|name| *name != "empty" && lower.contains(&format!(":{name}")))
                    || (i > 0 && matches!(tokens[i - 1].1.as_str(), "+" | "~")))
            {
                push_carrier(&mut self.positional_targets, compound);
            }
            let at = forced.unwrap_or(match combinator.as_str() {
                "" => SUBJECT,
                " " | ">" => ANCESTOR,
                "+" | "~" => SIBLING,
                _ => ANYWHERE,
            });
            let carries_has = compound.to_ascii_lowercase().contains(":has(");
            let outer = self.has_compound.take();
            if carries_has {
                match forced.is_none() && at != ANYWHERE {
                    true => self.has_compound = Some((plain_compound(compound), at)),
                    false => self.has_anywhere = true,
                }
            }
            self.depth += 1;
            self.note_compound(compound, at, positional);
            self.depth -= 1;
            self.has_compound = outer;
        }
    }

    /// File every class, id, attribute and pseudo-class of `compound` at
    /// `at`, looking into functional pseudo-class arguments.
    fn note_compound(&mut self, compound: &str, at: u8, positional: bool) {
        let flags = at | if positional { POSITIONAL } else { 0 };
        let chars: Vec<char> = compound.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            match chars[i] {
                '.' | '#' => {
                    let start = i + 1;
                    i = ident_end(&chars, start);
                    let name: String = chars[start..i].iter().collect();
                    if name.is_empty() {
                        continue;
                    }
                    let kind = chars[start - 1];
                    let name = css_ident(&name).into_owned();
                    self.in_has_argument(at, kind, &name);
                    let map = if kind == '.' { &mut self.classes } else { &mut self.ids };
                    *map.entry(name).or_default() |= flags;
                }
                '[' => {
                    let start = i + 1;
                    let end = block_end(&chars, i, '[', ']');
                    let inner: String = chars[start..end.min(chars.len())].iter().collect();
                    let name =
                        inner.split(['=', '~', '^', '$', '*', ']']).next().unwrap_or("").trim().trim_end_matches('|');
                    let name = name.rsplit('|').next().unwrap_or(name);
                    if !name.is_empty() {
                        let name = css_ident(name).to_ascii_lowercase();
                        self.in_has_argument(at, '[', &name);
                        *self.attributes.entry(name).or_default() |= flags;
                    }
                    i = end + 1;
                }
                ':' => {
                    let element = chars.get(i + 1) == Some(&':');
                    let start = i + if element { 2 } else { 1 };
                    i = ident_end(&chars, start);
                    let name = chars[start..i].iter().collect::<String>().to_ascii_lowercase();
                    let argument = (chars.get(i) == Some(&'(')).then(|| {
                        let end = block_end(&chars, i, '(', ')');
                        let argument: String = chars[i + 1..end.min(chars.len())].iter().collect();
                        i = end + 1;
                        argument
                    });
                    if element {
                        // `::slotted(x)`, `::part(x)`, `::cue(x)`: shadow
                        // and media trees the index does not see.
                        if let Some(argument) = argument {
                            self.note_compound(&argument, ANYWHERE, positional);
                        }
                        continue;
                    }
                    match (name.as_str(), argument) {
                        (list, Some(argument)) if SAME_ELEMENT_LISTS.contains(&list) => {
                            for member in SelectorMatcher::split_top_level_commas(&argument) {
                                let member = member.trim();
                                let simple = SelectorMatcher.tokenize_selector(member).len() <= 1;
                                match (simple, at) {
                                    (true, _) => self.note_compound(member, at, positional),
                                    // A complex member of the subject's own
                                    // list has the subject as its subject:
                                    // its tokens place as a rule's would
                                    // (`.dark` of `.x:is(.dark *)` is an
                                    // ancestor). Left of a combinator, or
                                    // forced, its tokens place nowhere.
                                    (false, SUBJECT) => self.note_complex(member, None, positional),
                                    (false, _) => self.note_complex(member, Some(ANYWHERE), positional),
                                }
                            }
                        }
                        ("has", argument) => {
                            self.has = true;
                            let carrier = self.has_compound.clone();
                            for member in SelectorMatcher::split_top_level_commas(&argument.unwrap_or_default()) {
                                let member = member.trim();
                                // `:has(+ .x)` / `:has(~ .x)`: the subject is an
                                // earlier sibling, not an ancestor.
                                let beside = member.chars().next().filter(|c| matches!(c, '+' | '~'));
                                let member = member.trim_start_matches(['>', '+', '~']).trim();
                                // `:has(+ a + b)`: a write to `b` is two or more
                                // siblings after the subject, so any earlier
                                // sibling can be it.
                                let goes_on = SelectorMatcher
                                    .tokenize_selector(member)
                                    .iter()
                                    .any(|(_, combinator)| matches!(combinator.trim(), "+" | "~"));
                                let beside = if goes_on { beside.map(|_| '~') } else { beside };
                                self.has_tokens = carrier.is_some().then(Vec::new);
                                self.note_complex(member, Some(IN_HAS), false);
                                if let (Some((compound, at)), Some(tokens)) = (&carrier, self.has_tokens.take()) {
                                    self.has_subjects.push(HasSubject {
                                        compound: compound.clone(),
                                        at: *at,
                                        tokens,
                                        beside,
                                    });
                                }
                            }
                        }
                        ("nth-child" | "nth-last-child", Some(argument)) => {
                            self.in_has_argument(at, ':', &name);
                            *self.pseudos.entry(name).or_default() |= flags;
                            if let Some((_, of)) = argument.split_once(" of ") {
                                self.note_selector_anywhere(of);
                            }
                        }
                        ("host" | "host-context", Some(argument)) => {
                            *self.pseudos.entry(name).or_default() |= ANYWHERE;
                            self.note_selector_anywhere(&argument);
                        }
                        // `:lang(en)`, `:dir(rtl)`, `:nth-of-type(2n)`: the
                        // argument is no selector.
                        _ => {
                            self.in_has_argument(at, ':', &name);
                            *self.pseudos.entry(name).or_default() |= flags;
                        }
                    }
                }
                _ => i += 1,
            }
        }
    }

    /// A token of a `:has()` argument being read, for the subject it scopes.
    fn in_has_argument(&mut self, at: u8, kind: char, name: &str) {
        if at & IN_HAS != 0 {
            if let Some(tokens) = &mut self.has_tokens {
                tokens.push((kind, name.to_string()));
            }
        }
    }

    fn note_selector_anywhere(&mut self, list: &str) {
        for member in SelectorMatcher::split_top_level_commas(list) {
            self.note_complex(member.trim(), Some(ANYWHERE), false);
        }
    }

    /// Where the pseudo-classes an attribute write can flip are read: the
    /// union over every pseudo-class outside [`NOT_ATTRIBUTE_STATE`] and
    /// the structural ones.
    fn attribute_state_flags(&self) -> u8 {
        self.pseudos
            .iter()
            .filter(|(name, _)| !NOT_ATTRIBUTE_STATE.contains(&name.as_str()) && !STRUCTURAL.contains(&name.as_str()))
            .fold(0, |acc, (_, flags)| acc | flags)
    }
}

/// `compound` with every pseudo-class and pseudo-element (and its
/// argument) dropped: the tag, classes, id and attribute selectors, which
/// an element must carry for the compound to match it.
fn plain_compound(compound: &str) -> String {
    let chars: Vec<char> = compound.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            ':' => {
                let start = if chars.get(i + 1) == Some(&':') { i + 2 } else { i + 1 };
                i = ident_end(&chars, start);
                if chars.get(i) == Some(&'(') {
                    i = block_end(&chars, i, '(', ')') + 1;
                }
            }
            '[' => {
                let end = block_end(&chars, i, '[', ']').min(chars.len() - 1);
                out.extend(&chars[i..=end]);
                i = end + 1;
            }
            '\\' => {
                out.extend(chars[i..(i + 2).min(chars.len())].iter());
                i += 2;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// `text` without its quoted strings, for counting brackets.
fn unquoted(text: &str) -> String {
    let mut quote = None;
    text.chars()
        .filter(|&c| match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                false
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                false
            }
            None => true,
        })
        .collect()
}

/// The end of the identifier starting at `start` (escapes included).
fn ident_end(chars: &[char], start: usize) -> usize {
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            c if c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() => i += 1,
            _ => break,
        }
    }
    i.min(chars.len())
}

/// The index of the `close` matching the `open` at `at` (quotes and
/// nesting respected), or the end.
fn block_end(chars: &[char], at: usize, open: char, close: char) -> usize {
    let mut depth = 0usize;
    let mut quote = None;
    let mut i = at;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) if c == '\\' => i += 1,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '\\' => i += 1,
            None if c == open => depth += 1,
            None if c == close => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            None => {}
        }
        i += 1;
    }
    chars.len()
}

/// Recompute this element's cascade.
pub(crate) const STYLE: u8 = 1;
/// Recompute every descendant's cascade.
pub(crate) const SUBTREE_STYLE: u8 = 2;
/// Rebuild the element's boxes (its children changed, or an attribute that
/// decides box generation).
pub(crate) const BOX: u8 = 4;
/// Geometry may change.
pub(crate) const LAYOUT: u8 = 8;
/// A candidate for paint-only: decided after the restyle.
pub(crate) const PAINT: u8 = 16;

/// What one flush of script DOM writes could invalidate, by raw NodeId.
/// Only connected nodes are kept.
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirtySet {
    pub(crate) nodes: HashMap<usize, u8>,
    /// Why only a full restyle covers the writes, if so.
    pub(crate) full: Option<&'static str>,
}

/// Past this many dirty nodes the set stops growing and is full.
const MAX_DIRTY_NODES: usize = 1 << 16;

impl DirtySet {
    /// A set that covers everything, for `reason`.
    pub(crate) fn full(reason: &'static str) -> Self {
        DirtySet { nodes: HashMap::new(), full: Some(reason) }
    }

    /// `full` or `subtree`: the path an incremental restyle would take.
    pub(crate) fn would_path(&self) -> &'static str {
        if self.full.is_some() {
            "full"
        } else {
            "subtree"
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn bits(&self, node: usize) -> u8 {
        self.nodes.get(&node).copied().unwrap_or(0)
    }

    /// Whether a restyle of this set would recompute `node`'s style: full,
    /// `STYLE` on it, or `SUBTREE_STYLE` on an ancestor.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn covers_style(&self, node: &Rc<Node>) -> bool {
        if self.full.is_some() || self.bits(node.id.raw()) & STYLE != 0 {
            return true;
        }
        let mut at = node.parent();
        while let Some(parent) = at {
            if self.bits(parent.id.raw()) & SUBTREE_STYLE != 0 {
                return true;
            }
            at = parent.parent();
        }
        false
    }

    fn set_full(&mut self, reason: &'static str) {
        self.full.get_or_insert(reason);
    }

    fn mark(&mut self, node: &Rc<Node>, bits: u8) {
        if self.full.is_some() {
            return;
        }
        if bits & (STYLE | SUBTREE_STYLE) != 0 && matches!(node.tag_name(), Some("html" | "body")) {
            // Root and body changes take the full path (note §3.3).
            self.set_full("root_or_body");
            return;
        }
        if self.nodes.len() >= MAX_DIRTY_NODES {
            self.set_full("too_many_nodes");
            return;
        }
        *self.nodes.entry(node.id.raw()).or_default() |= bits;
    }

    /// Restyle what `flags` (an [`InvalidationIndex`] entry) says a change
    /// to a token on `node` can reach.
    fn apply(&mut self, index: &InvalidationIndex, node: &Rc<Node>, flags: u8) {
        self.apply_token(index, node, flags, None);
    }

    /// [`Self::apply`] for a write to one named token (`kind` as in
    /// [`HasSubject::tokens`]): only the `:has()` arguments that name it can
    /// change. Without one, any argument may.
    fn apply_token(&mut self, index: &InvalidationIndex, node: &Rc<Node>, flags: u8, token: Option<(char, &str)>) {
        if flags & ANYWHERE != 0 {
            self.set_full("anywhere");
        }
        if flags & IN_HAS != 0 {
            self.has_subjects_from(index, node, token, false);
        }
        if flags & SUBJECT != 0 {
            self.mark(node, STYLE);
        }
        if flags & ANCESTOR != 0 {
            self.mark(node, SUBTREE_STYLE);
        }
        if flags & SIBLING != 0 {
            let mut next = node.next_sibling();
            while let Some(sibling) = next {
                if sibling.is_element() {
                    self.mark(&sibling, STYLE | SUBTREE_STYLE);
                }
                next = sibling.next_sibling();
            }
        }
    }

    /// The `:has()` subjects a change at `node` can reach, restyled as their
    /// places say (LAT6, HAS-SCOPE): the ancestors above it (`inside`: from
    /// `node` itself, whose children were added or taken away) and, for an
    /// argument that starts with `+` or `~`, the earlier siblings of `node`
    /// and of each ancestor (`inside`: and `node`'s children). Only the
    /// arguments that name `token` are read; without one, every argument.
    /// Root and body are the full path (`mark`).
    fn has_subjects_from(
        &mut self,
        index: &InvalidationIndex,
        node: &Rc<Node>,
        token: Option<(char, &str)>,
        inside: bool,
    ) {
        if index.has_anywhere {
            self.set_full("has");
            return;
        }
        let named = |s: &&HasSubject| {
            token.map_or(true, |(kind, name)| s.tokens.iter().any(|(k, n)| *k == kind && n == name))
        };
        let parse = |s: &HasSubject| (super::AncestorCompound::parse(&s.compound), s.at, s.beside);
        let (beside, above): (Vec<_>, Vec<_>) =
            index.has_subjects.iter().filter(named).map(parse).partition(|(_, _, beside)| beside.is_some());
        // `general` skips the `+` arguments: only the sibling just before reaches them.
        let restyle = |this: &mut Self, at: &Rc<Node>, subjects: &[Subject], general: bool| {
            if let rustkit_dom::NodeType::Element { tag_name, attributes, .. } = &at.node_type {
                let classes = super::element_classes(attributes);
                for (compound, place, beside) in subjects {
                    if general && *beside == Some('+') {
                        continue;
                    }
                    if compound.matches_carried(tag_name, &classes, attributes.get("id"), Some(attributes)) {
                        this.apply(index, at, *place);
                    }
                }
            }
        };
        let mut at = if inside { Some(node.clone()) } else { node.parent() };
        while let Some(up) = at {
            if self.full.is_some() {
                return;
            }
            restyle(self, &up, &above, false);
            at = up.parent();
        }
        if beside.is_empty() {
            return;
        }
        if inside {
            for child in node.children().iter().filter(|c| c.is_element()) {
                restyle(self, child, &beside, false);
            }
        }
        let mut level = Some(node.clone());
        while let Some(here) = level {
            let mut before = here.previous_sibling();
            let mut nearest = true;
            while let Some(sibling) = before {
                if self.full.is_some() {
                    return;
                }
                if sibling.is_element() {
                    restyle(self, &sibling, &beside, !nearest);
                    nearest = false;
                }
                before = sibling.previous_sibling();
            }
            level = here.parent();
        }
    }

    /// The set for one flush's writes (the note's §2 table). `index` is the
    /// rule index the view was last built with; without one, or past the
    /// log's cap, only a full restyle covers the writes.
    pub(crate) fn compute(log: &MutationLog, document: &Document, index: Option<&InvalidationIndex>) -> Self {
        if log.full {
            return Self::full("log_overflow");
        }
        let Some(index) = index else {
            return Self::full("no_index");
        };
        let mut set = DirtySet::default();
        let mut siblings_done = HashSet::new();
        for record in &log.records {
            if set.full.is_some() {
                break;
            }
            let Some(node) = document.get_node(NodeId::new(record.node)) else {
                continue;
            };
            if in_shadow_scope(document, &node) {
                set.set_full("shadow");
                break;
            }
            if !is_connected(document, &node) {
                continue;
            }
            match record.kind {
                MutationKind::Style => {
                    if is_sheet_owner(&node) {
                        set.set_full("sheet");
                    }
                    set.mark(&node, STYLE | PAINT);
                    let style = index.attributes.get("style").copied().unwrap_or(0);
                    set.apply_token(index, &node, style, Some(('[', "style")));
                }
                MutationKind::Attribute => {
                    let name = record.attr.as_deref().unwrap_or("");
                    set.attribute(index, &node, name, record.old.as_deref());
                }
                MutationKind::Text => {
                    let Some(parent) = node.parent().filter(|p| p.is_element()) else {
                        continue;
                    };
                    if is_sheet_owner(&parent) {
                        set.set_full("sheet");
                    }
                    set.mark(&parent, LAYOUT);
                    set.apply_empty(index, &parent);
                }
                MutationKind::ChildList => {
                    set.child_list(index, &node, record.child, &mut siblings_done, document);
                }
                MutationKind::FormValue => {
                    let bits = match record.attr.as_deref() {
                        Some("checked") => STYLE,
                        _ => STYLE | BOX | LAYOUT,
                    };
                    set.mark(&node, bits);
                    set.apply(index, &node, index.attribute_state_flags());
                    // An option's selectedness is drawn by its select (the
                    // label a drop-down shows, the rows a list box marks):
                    // the select's box is built again.
                    if node.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("option")) {
                        let mut up = node.parent();
                        while let Some(p) = up {
                            match p.tag_name().map(|t| t.to_ascii_lowercase()).as_deref() {
                                Some("select") => {
                                    set.mark(&p, STYLE | BOX | LAYOUT);
                                    break;
                                }
                                Some("optgroup") => up = p.parent(),
                                _ => break,
                            }
                        }
                    }
                }
            }
        }
        if set.full.is_some() {
            set.nodes.clear();
        }
        set
    }

    fn attribute(&mut self, index: &InvalidationIndex, node: &Rc<Node>, name: &str, old: Option<&str>) {
        if is_sheet_owner(node) {
            self.set_full("sheet");
            return;
        }
        let read = |map: &HashMap<String, u8>, key: &str| map.get(key).copied().unwrap_or(0);
        // The index holds names lowercased; an SVG attribute keeps its case.
        let name = name.to_ascii_lowercase();
        self.apply_token(index, node, read(&index.attributes, &name), Some(('[', &name)));
        match name.as_str() {
            "class" => {
                let split = |v: Option<&str>| -> HashSet<String> {
                    v.unwrap_or("").split_ascii_whitespace().map(str::to_string).collect()
                };
                let (before, after) = (split(old), split(node.get_attribute("class")));
                for class in before.symmetric_difference(&after) {
                    self.apply_token(index, node, read(&index.classes, class), Some(('.', class)));
                }
            }
            "id" => {
                for id in [old, node.get_attribute("id")].into_iter().flatten() {
                    self.apply_token(index, node, read(&index.ids, id), Some(('#', id)));
                }
            }
            // No pseudo-class, presentational hint or box decision reads
            // these: only the selectors that name them.
            _ if name.starts_with("data-") || name.starts_with("aria-") => {}
            _ => {
                // A presentational hint, a UA rule (`[hidden]`, `<details
                // open>`) or a state pseudo-class can read any other name.
                self.mark(node, STYLE | BOX);
                self.apply(index, node, index.attribute_state_flags());
                if matches!(name.as_str(), "lang" | "dir") {
                    self.mark(node, SUBTREE_STYLE);
                }
            }
        }
    }

    /// The `:empty` rules, if `parent` matches a compound that carries `:empty` (EMPTY-MATCH).
    fn apply_empty(&mut self, index: &InvalidationIndex, parent: &Rc<Node>) {
        let empty = index.pseudos.get("empty").copied().unwrap_or(0);
        if empty == 0 {
            return;
        }
        let named = index.empty_any || index.empty_targets.iter().any(|t| t.matches(parent));
        if named {
            self.apply(index, parent, empty);
        }
    }

    fn child_list(
        &mut self,
        index: &InvalidationIndex,
        parent: &Rc<Node>,
        child: Option<usize>,
        siblings_done: &mut HashSet<usize>,
        document: &Document,
    ) {
        // The `:has()` subjects above the parent: an argument can match in
        // what was added or taken away.
        if index.has {
            self.has_subjects_from(index, parent, None, true);
        }
        let child = child.and_then(|c| document.get_node(NodeId::new(c)));
        let replaced = child.is_none();
        let subtree = match &child {
            Some(c) => vec![c.clone()],
            None => parent.children(),
        };
        if is_sheet_owner(parent) || subtree.iter().any(contains_sheet_owner) {
            self.set_full("sheet");
            return;
        }
        self.mark(parent, BOX | LAYOUT);
        if replaced {
            // Every child is new.
            self.mark(parent, SUBTREE_STYLE);
        } else if let Some(child) =
            child.filter(|c| c.is_element() && c.parent().is_some_and(|p| Rc::ptr_eq(&p, parent)))
        {
            self.mark(&child, STYLE | SUBTREE_STYLE);
        }
        if index.positional && !replaced && siblings_done.insert(parent.id.raw()) {
            for sibling in parent.children().iter().filter(|c| c.is_element()) {
                if index.positional_any || index.positional_targets.iter().any(|t| t.matches(sibling)) {
                    self.mark(sibling, STYLE | SUBTREE_STYLE);
                }
            }
        }
        self.apply_empty(index, parent);
    }
}

/// A `:has()` subject to look for: its compound, where it sits, and its argument's lead.
type Subject = (super::AncestorCompound, u8, Option<char>);

/// A `<style>` or `<link>`: a write to it changes the sheets themselves.
fn is_sheet_owner(node: &Rc<Node>) -> bool {
    matches!(node.tag_name().map(str::to_ascii_lowercase).as_deref(), Some("style" | "link"))
}

fn contains_sheet_owner(node: &Rc<Node>) -> bool {
    is_sheet_owner(node) || node.children().iter().any(contains_sheet_owner)
}

fn is_connected(document: &Document, node: &Rc<Node>) -> bool {
    let mut at = node.clone();
    loop {
        if Rc::ptr_eq(&at, document.root()) {
            return true;
        }
        match at.parent() {
            Some(parent) => at = parent,
            None => return false,
        }
    }
}

/// In a shadow tree, a shadow host, or slotted into one: shadow sheets and
/// slot assignment are outside the index, so the full path.
fn in_shadow_scope(document: &Document, node: &Rc<Node>) -> bool {
    if !document.has_shadow_roots() {
        return false;
    }
    let host_or_slot = |n: &Rc<Node>| n.shadow_root().is_some() || n.is_slot();
    node.containing_shadow_root().is_some() || host_or_slot(node) || node.parent().is_some_and(|p| host_or_slot(&p))
}
