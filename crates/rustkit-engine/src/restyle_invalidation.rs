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
use rustkit_bindings::{Gap, MutationKind, MutationLog};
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
/// F4: in a `:has()` argument that starts with `+` or `~`: a change to the
/// token can change the `:has()` subjects before the element, or before one
/// of its ancestors ([`InvalidationIndex::has_sibling_subjects`]).
pub(crate) const IN_SIBLING_HAS: u8 = 64;

/// Pseudo-classes whose selector argument is a compound list matched
/// against the element itself.
const SAME_ELEMENT_LISTS: [&str; 6] = ["not", "is", "where", "matches", "-webkit-any", "-moz-any"];

/// Pseudo-classes decided by an element's place among its siblings, or by
/// its children.
/// Which way a positional rule reads a sibling's place (POSITIONAL-DIRECTION): counting from the start
/// (`:first-child`, `:nth-child`, `+`, `~`), so a node added before it can change it, or from the end
/// (`:last-child`, `:nth-last-child`), so a node added after it can.
const FROM_START: u8 = 1;
const FROM_END: u8 = 2;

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
/// ...); which attributes each reads is `InvalidationIndex::state_reads`, and
/// an attribute write consults the ones that read it.
const NOT_ATTRIBUTE_STATE: [&str; 9] =
    ["hover", "active", "focus", "focus-within", "focus-visible", "root", "scope", "before", "after"];

/// HAS-ARGUMENT-FILTER: what the `:has()` arguments of one subject compound can see.
#[derive(Default, Debug, Clone)]
pub(crate) struct HasArguments {
    /// Every compound of the arguments, as `has_subjects` keeps compounds
    /// (tag, classes, id, attributes). None noted (an argument left unparsed):
    /// every write is seen.
    pub(crate) compounds: Vec<String>,
    /// Per token the arguments name (`.class`, `#id`, `[attribute`), the
    /// compounds it sits in, without the token: a write of the token can
    /// change an argument's match only at an element one of them matches.
    pub(crate) tokens: HashMap<String, Vec<String>>,
    /// An argument reads position among siblings or `:empty`, or has a `+`/`~`
    /// inside: any child-list change can change what it matches.
    pub(crate) positional: bool,
}

/// HAS-ARGUMENT-FILTER: the write a `:has()` subject walk is for.
pub(crate) enum HasWrite<'a> {
    /// Unknown: every subject is walked.
    Any,
    /// Token `key` (`.class`, `#id`, `[attribute`) written at the element, with every token the
    /// flush wrote there (`DirtySet::written_tokens`).
    Token(&'a str, &'a Rc<Node>, &'a HashSet<String>),
    /// A child came or went (`None`: every child was replaced).
    ChildList(Option<&'a Rc<Node>>),
}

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
    /// (POSITIONAL-SCOPE), and, when the rule's left side is a child combinator (`.sx > a ~ a`), only
    /// among the children of a parent that matches that compound (POSITIONAL-PARENT).
    pub(crate) positional_targets: Vec<PositionalTarget>,
    /// Some positional rule the index cannot place (inside `:has()`, or a complex `:is()` member):
    /// every sibling may change.
    pub(crate) positional_any: bool,
    /// Some rule uses `:has()`: a structure change can restyle ancestors.
    pub(crate) has: bool,
    /// The compounds that carry a `:has()`, as tag, classes, id and
    /// attribute selectors only (every pseudo-class dropped: a wider
    /// match), each with where it sits (`SUBJECT`, `ANCESTOR`, `SIBLING`).
    /// A write under one of their elements, or to a token an argument
    /// names, restyles that element as its place says (LAT6).
    pub(crate) has_subjects: Vec<(String, u8)>,
    /// Some `:has()` these cannot scope: its argument starts with `+` or
    /// `~` (the subject is beside an ancestor), or it sits where the index
    /// places nothing. Every write `has` covers is then full.
    pub(crate) has_anywhere: bool,
    /// F4: the compounds that carry a `:has()` whose argument starts with
    /// `+` or `~` (as `has_subjects` keeps them): a write at an element, or
    /// under it, restyles the earlier siblings of it and of its ancestors
    /// that one can match.
    pub(crate) has_sibling_subjects: Vec<(String, u8)>,
    /// F4: some such argument starts with `~`, so a subject can be any
    /// earlier sibling; with `+` only, it is the element sibling just before.
    pub(crate) has_later_sibling: bool,
    /// HAS-ARGUMENT-FILTER: per entry of `has_subjects`, what its `:has()`
    /// arguments can see, so a write walks only the subjects whose arguments
    /// it can change (Blink filters `:has()` invalidation by argument
    /// features in the same way).
    pub(crate) has_subject_arguments: Vec<HasArguments>,
    /// While a `:has()` carrier's arguments are noted: its `has_subjects` entry.
    current_has_subject: Option<usize>,
    /// The compounds that carry `:empty` (tag, classes, id and attributes only), parsed once: a child-list change
    /// restyles the parent for the `:empty` rules only if the parent matches one (EMPTY-MATCH).
    pub(crate) empty_targets: Vec<Carrier>,
    /// Some `:empty` the index cannot place (inside a complex `:is()` member, `:has()`, or an unparsed
    /// selector): every parent may change.
    pub(crate) empty_any: bool,
    /// How many complex selectors deep `note_complex` is: 0 for a rule's own members.
    depth: u32,
}

/// A compound (tag, classes, id and attributes) parsed once, when the index is built, so a mutation
/// matches it without parsing.
#[derive(Clone)]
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

/// A compound a positional rule reads position for, and the parent compound its left side requires (the
/// `.sx` of `.sx > :not([hidden]) ~ :not([hidden])`), if it has one.
#[derive(Debug, Clone)]
pub(crate) struct PositionalTarget {
    target: Carrier,
    parent: Option<Carrier>,
    /// `FROM_START`, `FROM_END` or both: which siblings of a new node can read it.
    reads: u8,
}

impl PositionalTarget {
    /// Whether an insert or remove under `parent` can change what a rule reads of `sibling`, when the change
    /// is on the side(s) `moved` names.
    fn matches(&self, parent: &Rc<Node>, sibling: &Rc<Node>, moved: u8) -> bool {
        self.reads & moved != 0
            && self.parent.as_ref().map_or(true, |p| p.matches(parent))
            && self.target.matches(sibling)
    }
}

/// Which way a compound reads position: by the structural pseudo-classes it names.
fn compound_reads(compound: &str) -> u8 {
    let lower = compound.to_ascii_lowercase();
    let names = |list: &[&str]| list.iter().any(|name| lower.contains(&format!(":{name}")));
    let both = names(&["only-child", "only-of-type"]);
    let start = names(&["first-child", "nth-child", "first-of-type", "nth-of-type"]);
    let end = names(&["last-child", "nth-last-child", "last-of-type", "nth-last-of-type"]);
    (if start || both { FROM_START } else { 0 }) | (if end || both { FROM_END } else { 0 })
}

/// File a positional target (and its parent compound) in `list`, once.
fn push_positional(list: &mut Vec<PositionalTarget>, compound: &str, parent: Option<&str>, reads: u8) {
    let carrier = |c: &str| {
        let text = plain_compound(c);
        let parsed = super::AncestorCompound::parse(&text);
        Carrier { text, parsed }
    };
    let (target, parent) = (carrier(compound), parent.map(carrier));
    let same = |t: &PositionalTarget| {
        t.target.text == target.text && t.parent.as_ref().map(|p| &p.text) == parent.as_ref().map(|p| &p.text)
    };
    match list.iter_mut().find(|t| same(t)) {
        Some(known) => known.reads |= reads,
        None => list.push(PositionalTarget { target, parent, reads }),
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
    /// Add what `part` (the index of later rules) records, as noting its
    /// rules after these would.
    pub(crate) fn append(&mut self, part: &InvalidationIndex) {
        for (into, from) in [
            (&mut self.classes, &part.classes),
            (&mut self.ids, &part.ids),
            (&mut self.attributes, &part.attributes),
            (&mut self.pseudos, &part.pseudos),
        ] {
            for (name, flags) in from {
                *into.entry(name.clone()).or_default() |= flags;
            }
        }
        self.positional |= part.positional;
        for t in &part.positional_targets {
            let same = |known: &&mut PositionalTarget| {
                known.target.text == t.target.text
                    && known.parent.as_ref().map(|p| &p.text) == t.parent.as_ref().map(|p| &p.text)
            };
            match self.positional_targets.iter_mut().find(same) {
                Some(known) => known.reads |= t.reads,
                None => self.positional_targets.push(t.clone()),
            }
        }
        self.positional_any |= part.positional_any;
        self.has |= part.has;
        self.has_subjects.extend(part.has_subjects.iter().cloned());
        self.has_anywhere |= part.has_anywhere;
        for c in &part.empty_targets {
            if !self.empty_targets.iter().any(|known| known.text == c.text) {
                self.empty_targets.push(c.clone());
            }
        }
        self.empty_any |= part.empty_any;
    }

    /// Record one rule's selector (a list).
    pub(crate) fn note_selector(&mut self, selector: &str) {
        for member in SelectorMatcher::split_top_level_commas(selector) {
            self.note_complex(member.trim(), None, false);
        }
    }

    /// One complex selector. `forced` places every token in it (`ANYWHERE`
    /// inside `:has()`); `outer_positional` is the flag of the selector it
    /// is a member of.
    /// HAS-ARGUMENT-FILTER: keep `compound` (of a `:has()` argument) for the
    /// child-list and token filters.
    fn note_has_argument_compound(&mut self, compound: &str, positional: bool) {
        let Some(at) = self.current_has_subject else {
            return;
        };
        let Some(arguments) = self.has_subject_arguments.get_mut(at) else {
            return;
        };
        let plain = plain_compound(compound);
        for key in compound_tokens(compound) {
            let without = strip_token(&plain, &key);
            arguments.tokens.entry(key).or_default().push(without);
        }
        arguments.compounds.push(plain);
        let lower = compound.to_ascii_lowercase();
        arguments.positional |= positional
            || lower.contains(":empty")
            || STRUCTURAL.iter().any(|name| lower.contains(&format!(":{name}")));
    }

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
            if matches!(forced, Some(IN_HAS) | Some(IN_SIBLING_HAS)) {
                self.note_has_argument_compound(compound, own_positional);
            }
            let lower = compound.to_ascii_lowercase();
            if rule_level && lower.contains(":empty") {
                push_carrier(&mut self.empty_targets, compound);
            }
            // `:empty` reads the element's own children, not its place among siblings.
            if rule_level
                && (STRUCTURAL.iter().any(|name| *name != "empty" && lower.contains(&format!(":{name}")))
                    || (i > 0 && matches!(tokens[i - 1].1.as_str(), "+" | "~")))
            {
                // The first compound of the `+`/`~` chain the target ends: a `>` before it names the parent.
                let beside = |j: usize| matches!(tokens[j - 1].1.as_str(), "+" | "~");
                let first = (0..=i).rev().find(|&j| j == 0 || !beside(j)).unwrap_or(0);
                let parent = (first > 0 && tokens[first - 1].1 == ">").then(|| tokens[first - 1].0.as_str());
                // A `+`/`~` target counts from the start; so does each pseudo-class in the chain up to it
                // (`.a:nth-last-child(2) + .b` also reads from the end).
                let own = if i > first { FROM_START } else { 0 };
                let reads = tokens[first..=i].iter().fold(own, |acc, (c, _)| acc | compound_reads(c));
                push_positional(&mut self.positional_targets, compound, parent, reads);
            }
            let at = forced.unwrap_or(match combinator.as_str() {
                "" => SUBJECT,
                " " | ">" => ANCESTOR,
                "+" | "~" => SIBLING,
                _ => ANYWHERE,
            });
            let mut carrier = None;
            if compound.to_ascii_lowercase().contains(":has(") {
                match forced.is_none() && at != ANYWHERE {
                    true => {
                        // F4: by its arguments, the subject reads what is under it, what comes after it,
                        // or both.
                        let (below, after) = has_argument_kinds(compound);
                        if below {
                            self.has_subjects.push((plain_compound(compound), at));
                            self.has_subject_arguments.push(HasArguments::default());
                            carrier = Some(self.has_subjects.len() - 1);
                        }
                        if after {
                            self.has_sibling_subjects.push((plain_compound(compound), at));
                        }
                    }
                    false => self.has_anywhere = true,
                }
            }
            // The `:has()` arguments noted under this compound are its subject's.
            let outer = match carrier {
                Some(carrier) => self.current_has_subject.replace(carrier),
                None => self.current_has_subject,
            };
            self.depth += 1;
            self.note_compound(compound, at, positional);
            self.depth -= 1;
            self.current_has_subject = outer;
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
                    let map = if chars[start - 1] == '.' { &mut self.classes } else { &mut self.ids };
                    *map.entry(css_ident(&name).into_owned()).or_default() |= flags;
                }
                '[' => {
                    let start = i + 1;
                    let end = block_end(&chars, i, '[', ']');
                    let inner: String = chars[start..end.min(chars.len())].iter().collect();
                    let name =
                        inner.split(['=', '~', '^', '$', '*', ']']).next().unwrap_or("").trim().trim_end_matches('|');
                    let name = name.rsplit('|').next().unwrap_or(name);
                    if !name.is_empty() {
                        *self.attributes.entry(css_ident(name).to_ascii_lowercase()).or_default() |= flags;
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
                            for member in SelectorMatcher::split_top_level_commas(&argument.unwrap_or_default()) {
                                let member = member.trim();
                                // `:has(+ .x)` / `:has(~ .x)`: the subject is an
                                // earlier sibling of the element, or of one of its
                                // ancestors (`:has(+ .a .x)`), not an ancestor (F4).
                                let place = match member.starts_with(['+', '~']) {
                                    true => IN_SIBLING_HAS,
                                    false => IN_HAS,
                                };
                                // `+` alone reaches the one element before; `~`, or a sibling step after the
                                // first (`:has(+ p + .x)`), reaches any earlier one (#1784 R1).
                                self.has_later_sibling |= member.starts_with('~')
                                    || (member.starts_with('+') && has_sibling_step(&member[1..]));
                                let member = member.trim_start_matches(['>', '+', '~']).trim();
                                self.note_complex(member, Some(place), false);
                            }
                        }
                        ("nth-child" | "nth-last-child", Some(argument)) => {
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
                        _ => *self.pseudos.entry(name).or_default() |= flags,
                    }
                }
                _ => i += 1,
            }
        }
    }

    fn note_selector_anywhere(&mut self, list: &str) {
        for member in SelectorMatcher::split_top_level_commas(list) {
            self.note_complex(member.trim(), Some(ANYWHERE), false);
        }
    }

    /// Where the pseudo-classes an attribute write can flip are read: the union over every pseudo-class
    /// outside [`NOT_ATTRIBUTE_STATE`] and the structural ones. `only` names the attribute written (lowercased):
    /// then only the pseudo-classes it can flip count ([`state_reads`]); `None` is every one (a form value).
    fn attribute_state_flags(&self, only: Option<&str>) -> u8 {
        self.pseudos
            .iter()
            .filter(|(name, _)| !NOT_ATTRIBUTE_STATE.contains(&name.as_str()) && !STRUCTURAL.contains(&name.as_str()))
            .filter(|(name, _)| only.map_or(true, |attr| state_reads(name, attr)))
            .fold(0, |acc, (_, flags)| acc | flags)
    }
}

/// Whether writing attribute `attr` (lowercased) can flip pseudo-class `name`. A pseudo-class this does not
/// know reads every attribute (a wider set, never a missed one).
fn state_reads(name: &str, attr: &str) -> bool {
    let reads: &[&str] = match name {
        "disabled" | "enabled" => &["disabled"],
        "checked" => &["checked", "selected", "type", "name"],
        "default" => &["checked", "selected", "type", "form"],
        "indeterminate" => &["type", "value", "name", "checked"],
        "required" | "optional" => &["required", "type"],
        "read-only" | "read-write" => &["readonly", "disabled", "contenteditable", "type"],
        "placeholder-shown" => &["placeholder", "value", "type"],
        "open" | "modal" => &["open"],
        "popover-open" => &["popover", "open"],
        "link" | "any-link" | "visited" => &["href"],
        "lang" => &["lang", "xml:lang"],
        "dir" => &["dir"],
        _ => return true,
    };
    reads.contains(&attr)
}

/// `compound` with every pseudo-class and pseudo-element (and its
/// argument) dropped: the tag, classes, id and attribute selectors, which
/// an element must carry for the compound to match it.
/// HAS-ARGUMENT-FILTER: the tokens `compound` names anywhere, its pseudo-class
/// arguments included, as filter keys: `.class`, `#id`, `[attribute`.
fn compound_tokens(compound: &str) -> Vec<String> {
    let chars: Vec<char> = compound.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            c @ ('.' | '#') => {
                let start = i + 1;
                i = ident_end(&chars, start);
                let name: String = chars[start..i].iter().collect();
                if !name.is_empty() {
                    out.push(format!("{c}{}", css_ident(&name)));
                }
            }
            '[' => {
                let end = block_end(&chars, i, '[', ']');
                out.push(format!("[{}", attribute_name(&chars[i + 1..end.min(chars.len())])));
                i = end + 1;
            }
            _ => i += 1,
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The lowercased attribute name of an attribute selector's inside (`name=v`, `ns|name`).
fn attribute_name(inner: &[char]) -> String {
    let inner: String = inner.iter().collect();
    let name = inner.split(['=', '~', '^', '$', '*', ']']).next().unwrap_or("").trim().trim_end_matches('|');
    let name = name.rsplit('|').next().unwrap_or(name);
    css_ident(name).to_ascii_lowercase()
}

/// `plain` (a [`plain_compound`]) without the selector of token `key`.
fn strip_token(plain: &str, key: &str) -> String {
    let chars: Vec<char> = plain.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c @ ('.' | '#') => {
                let start = i + 1;
                let end = ident_end(&chars, start);
                let name: String = chars[start..end].iter().collect();
                if format!("{c}{}", css_ident(&name)) != key {
                    out.extend(&chars[i..end]);
                }
                i = end.max(i + 1);
            }
            '[' => {
                let end = block_end(&chars, i, '[', ']').min(chars.len() - 1);
                if format!("[{}", attribute_name(&chars[i + 1..end])) != key {
                    out.extend(&chars[i..=end]);
                }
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

/// F4: whether the `:has()` arguments of `compound` read what is under the
/// subject (a member with no leading combinator, or `>`) and what comes after
/// it (a member that starts with `+` or `~`).
/// Whether `selector` has a `+` or `~` combinator at its top level (not in brackets, parentheses
/// or strings).
fn has_sibling_step(selector: &str) -> bool {
    let mut depth = 0i32;
    let mut quote = None;
    let mut escaped = false;
    for c in selector.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, '+' | '~') if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn has_argument_kinds(compound: &str) -> (bool, bool) {
    let lower = compound.to_ascii_lowercase();
    let (mut below, mut after) = (false, false);
    let mut rest = lower.as_str();
    while let Some(at) = rest.find(":has(") {
        let open = at + ":has(".len();
        let mut depth = 1;
        let mut end = rest.len();
        for (i, c) in rest[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + i;
                        break;
                    }
                }
                _ => {}
            }
        }
        for member in SelectorMatcher::split_top_level_commas(&rest[open..end]) {
            match member.trim().starts_with(['+', '~']) {
                true => after = true,
                false => below = true,
            }
        }
        rest = &rest[(end + 1).min(rest.len())..];
    }
    (below, after)
}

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
        if flags & ANYWHERE != 0 {
            self.set_full("anywhere");
        }
        if flags & IN_HAS != 0 {
            self.has_subjects_from(index, node.parent(), &HasWrite::Any);
        }
        if flags & IN_SIBLING_HAS != 0 {
            self.has_sibling_subjects_from(index, Some(node.clone()), false);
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

    /// The `:has()` subjects at `from` and above it, restyled as their
    /// places say: what a change under them (or to a token an argument
    /// names) can change (LAT6). Root and body are the full path (`mark`).
    fn has_subjects_from(&mut self, index: &InvalidationIndex, from: Option<Rc<Node>>, write: &HasWrite) {
        if index.has_anywhere {
            self.set_full("has");
            return;
        }
        let seen = Self::subjects_seeing(index, write);
        let subjects: Vec<(super::AncestorCompound, u8)> = index
            .has_subjects
            .iter()
            .zip(&seen)
            .filter(|(_, seen)| **seen)
            .map(|((compound, at), _)| (super::AncestorCompound::parse(compound), *at))
            .collect();
        if subjects.is_empty() {
            return;
        }
        let mut at = from;
        while let Some(node) = at {
            if self.full.is_some() {
                return;
            }
            if let rustkit_dom::NodeType::Element { tag_name, attributes, .. } = &node.node_type {
                let classes = super::element_classes(attributes);
                for (compound, place) in &subjects {
                    if compound.matches_carried(tag_name, &classes, attributes.get("id"), Some(attributes)) {
                        self.apply(index, &node, *place);
                    }
                }
            }
            at = node.parent();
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
        let mut placed: HashMap<usize, Placed> = HashMap::new();
        let written = Self::written_tokens(log);
        let none = HashSet::new();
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
                    let flags = index.attributes.get("style").copied().unwrap_or(0);
                    set.apply_token(index, &node, "[style", flags, written.get(&record.node).unwrap_or(&none));
                }
                MutationKind::Attribute => {
                    let name = record.attr.as_deref().unwrap_or("");
                    set.attribute(index, &node, name, record.old.as_deref(), written.get(&record.node).unwrap_or(&none));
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
                    set.child_list(index, &node, (record.child, record.gap), &mut placed, document);
                }
                MutationKind::FormValue => {
                    let bits = match record.attr.as_deref() {
                        Some("checked") => STYLE,
                        _ => STYLE | BOX | LAYOUT,
                    };
                    set.mark(&node, bits);
                    set.apply(index, &node, index.attribute_state_flags(None));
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
        for placed in placed.values() {
            set.siblings(index, placed);
        }
        if set.full.is_some() {
            set.nodes.clear();
        }
        set
    }

    /// HAS-ARGUMENT-FILTER: per `has_subjects` entry, whether `write` can change what its
    /// arguments match. A token write: the token is in an argument and the element matches a
    /// compound it sits in, but for every token the flush wrote at the element (the rest are as
    /// they were at the start of the flush; a written one may have been lost, #1784 R1). A
    /// child-list write: what came or went
    /// holds an element an argument compound matches, or an argument reads position or `:empty`.
    fn subjects_seeing(index: &InvalidationIndex, write: &HasWrite) -> Vec<bool> {
        let all = vec![true; index.has_subjects.len()];
        let arguments = |i: usize| index.has_subject_arguments.get(i).filter(|a| !a.compounds.is_empty());
        match write {
            HasWrite::Any | HasWrite::ChildList(None) => all,
            HasWrite::Token(key, node, written) => {
                let rustkit_dom::NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
                    return all;
                };
                let classes = super::element_classes(attributes);
                (0..index.has_subjects.len())
                    .map(|i| match arguments(i) {
                        None => true,
                        Some(arguments) => arguments.tokens.get(*key).is_some_and(|compounds| {
                            compounds.iter().any(|c| {
                                // Tokens the flush wrote at the element are not asked: it may have had
                                // them at the start of the flush and lost them since (#1784 R1). The
                                // rest are as they were.
                                let c = written.iter().fold(c.clone(), |c, token| strip_token(&c, token));
                                super::AncestorCompound::parse(&c).matches_carried(
                                    tag_name,
                                    &classes,
                                    attributes.get("id"),
                                    Some(attributes),
                                )
                            })
                        }),
                    })
                    .collect()
            }
            HasWrite::ChildList(Some(child)) => {
                let mut seen: Vec<bool> = (0..index.has_subjects.len())
                    .map(|i| arguments(i).is_none_or(|a| a.positional))
                    .collect();
                let parsed: Vec<Vec<super::AncestorCompound>> = (0..index.has_subjects.len())
                    .map(|i| {
                        arguments(i)
                            .map(|a| a.compounds.iter().map(|c| super::AncestorCompound::parse(c)).collect())
                            .unwrap_or_default()
                    })
                    .collect();
                let mut stack = vec![(*child).clone()];
                let mut visited = 0usize;
                while let Some(node) = stack.pop() {
                    if seen.iter().all(|s| *s) {
                        break;
                    }
                    visited += 1;
                    if visited > 5000 {
                        return all;
                    }
                    if let rustkit_dom::NodeType::Element { tag_name, attributes, .. } = &node.node_type {
                        let classes = super::element_classes(attributes);
                        for (i, compounds) in parsed.iter().enumerate() {
                            if !seen[i]
                                && compounds.iter().any(|c| {
                                    c.matches_carried(tag_name, &classes, attributes.get("id"), Some(attributes))
                                })
                            {
                                seen[i] = true;
                            }
                        }
                    }
                    stack.extend(node.children());
                }
                seen
            }
        }
    }

    /// [`Self::apply`] for a write of token `key` at `node`: the `:has()` subjects walked are
    /// the ones whose arguments can see it (HAS-ARGUMENT-FILTER).
    fn apply_token(
        &mut self,
        index: &InvalidationIndex,
        node: &Rc<Node>,
        key: &str,
        flags: u8,
        written: &HashSet<String>,
    ) {
        self.apply(index, node, flags & !IN_HAS);
        if flags & IN_HAS != 0 {
            self.has_subjects_from(index, node.parent(), &HasWrite::Token(key, node, written));
        }
    }

    /// HAS-ARGUMENT-FILTER: per element, the tokens the flush's attribute and style records wrote
    /// there (`[name`, and the classes and ids that came or went), for the token filter.
    fn written_tokens(log: &MutationLog) -> HashMap<usize, HashSet<String>> {
        let mut out: HashMap<usize, HashSet<String>> = HashMap::new();
        for record in &log.records {
            let name = match record.kind {
                MutationKind::Style => "style".to_string(),
                MutationKind::Attribute => record.attr.as_deref().unwrap_or("").to_ascii_lowercase(),
                _ => continue,
            };
            let tokens = out.entry(record.node).or_default();
            match name.as_str() {
                // Every class and id the element had before a write: what came or went is among them
                // or among those it has now (the filter strips all of them, so a superset is safe).
                "class" => tokens.extend(record.old.as_deref().unwrap_or("").split_ascii_whitespace().map(|c| format!(".{c}"))),
                "id" => tokens.extend(record.old.iter().map(|id| format!("#{id}"))),
                _ => {}
            }
            tokens.insert(format!("[{name}"));
        }
        out
    }

    fn attribute(
        &mut self,
        index: &InvalidationIndex,
        node: &Rc<Node>,
        name: &str,
        old: Option<&str>,
        written: &HashSet<String>,
    ) {
        if is_sheet_owner(node) {
            self.set_full("sheet");
            return;
        }
        let read = |map: &HashMap<String, u8>, key: &str| map.get(key).copied().unwrap_or(0);
        // The index holds names lowercased; an SVG attribute keeps its case.
        let name = name.to_ascii_lowercase();
        self.apply_token(index, node, &format!("[{name}"), read(&index.attributes, &name), written);
        match name.as_str() {
            "class" => {
                let split = |v: Option<&str>| -> HashSet<String> {
                    v.unwrap_or("").split_ascii_whitespace().map(str::to_string).collect()
                };
                let (before, after) = (split(old), split(node.get_attribute("class")));
                for class in before.symmetric_difference(&after) {
                    self.apply_token(index, node, &format!(".{class}"), read(&index.classes, class), written);
                }
            }
            "id" => {
                for id in [old, node.get_attribute("id")].into_iter().flatten() {
                    self.apply_token(index, node, &format!("#{id}"), read(&index.ids, id), written);
                }
            }
            // No pseudo-class, presentational hint or box decision reads
            // these: only the selectors that name them.
            _ if name.starts_with("data-") || name.starts_with("aria-") => {}
            _ => {
                // A presentational hint, a UA rule (`[hidden]`, `<details
                // open>`) or a state pseudo-class that reads this name (`state_reads`).
                self.mark(node, STYLE | BOX);
                self.apply(index, node, index.attribute_state_flags(Some(name.as_str())));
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

    /// F4: the `:has(+ ...)`/`:has(~ ...)` subjects before `from` (and `from`
    /// itself when `inclusive`) and before each of its ancestors, restyled as
    /// their places say: a change at `from` or under it can change whether the
    /// argument matches after them. Root and body are the full path (`mark`).
    fn has_sibling_subjects_from(&mut self, index: &InvalidationIndex, from: Option<Rc<Node>>, inclusive: bool) {
        if index.has_sibling_subjects.is_empty() {
            return;
        }
        if index.has_anywhere {
            self.set_full("has");
            return;
        }
        let subjects: Vec<(super::AncestorCompound, u8)> = index
            .has_sibling_subjects
            .iter()
            .map(|(compound, at)| (super::AncestorCompound::parse(compound), *at))
            .collect();
        let mut at = from;
        let mut first = inclusive;
        while let Some(node) = at {
            let mut before = match std::mem::take(&mut first) {
                true => Some(node.clone()),
                false => node.previous_sibling(),
            };
            let mut elements = 0;
            while let Some(sibling) = before {
                if self.full.is_some() {
                    return;
                }
                // `+` only: the element sibling just before (or `from` itself) is the one subject.
                if sibling.is_element() {
                    if elements == 1 && !index.has_later_sibling {
                        break;
                    }
                    elements += 1;
                }
                if let rustkit_dom::NodeType::Element { tag_name, attributes, .. } = &sibling.node_type {
                    let classes = super::element_classes(attributes);
                    for (compound, place) in &subjects {
                        if compound.matches_carried(tag_name, &classes, attributes.get("id"), Some(attributes)) {
                            self.apply(index, &sibling, *place);
                        }
                    }
                }
                before = sibling.previous_sibling();
            }
            at = node.parent();
        }
    }

    fn child_list(
        &mut self,
        index: &InvalidationIndex,
        parent: &Rc<Node>,
        (child, gap): (Option<usize>, Option<Gap>),
        placed: &mut HashMap<usize, Placed>,
        document: &Document,
    ) {
        // The `:has()` subjects above the parent: an argument can match in
        // what was added or taken away.
        let child = child.and_then(|c| document.get_node(NodeId::new(c)));
        if index.has {
            self.has_subjects_from(index, Some(parent.clone()), &HasWrite::ChildList(child.as_ref()));
        }
        // F4: the `:has(+ ...)`/`:has(~ ...)` subjects before the change. An inserted child is in
        // place: the siblings before it, and before the parent and its ancestors (an argument that
        // goes down from a sibling). A removed one left a gap after an element (or at the start):
        // that element and those before it.
        if index.has && !index.has_sibling_subjects.is_empty() {
            match (&child, gap) {
                (Some(c), _) if c.parent().is_some_and(|p| Rc::ptr_eq(&p, parent)) => {
                    self.has_sibling_subjects_from(index, Some(c.clone()), false);
                }
                (_, Some(Gap { after: Some(after) })) => {
                    let after = document.get_node(NodeId::new(after));
                    self.has_sibling_subjects_from(index, after, true);
                }
                _ => {}
            }
            self.has_sibling_subjects_from(index, Some(parent.clone()), false);
        }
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
            child.clone().filter(|c| c.is_element() && c.parent().is_some_and(|p| Rc::ptr_eq(&p, parent)))
        {
            self.mark(&child, STYLE | SUBTREE_STYLE);
        }
        // A text or comment node counts for no structural pseudo-class or sibling combinator.
        if index.positional && !replaced && child.as_ref().map_or(true, |c| c.is_element()) {
            let entry = placed.entry(parent.id.raw()).or_insert_with(|| Placed::new(parent));
            match (&child, gap) {
                // Left the parent: a remove, or the old side of a move.
                (Some(c), Some(gap)) => {
                    entry.gaps.push(gap.after);
                    entry.gone.insert(c.id.raw());
                }
                // Put under the parent, once.
                (Some(c), None)
                    if c.parent().is_some_and(|p| Rc::ptr_eq(&p, parent))
                        && !entry.added.iter().any(|a| Rc::ptr_eq(a, c)) =>
                {
                    entry.added.push(c.clone());
                }
                // Put under it and gone again by the end: its own gap record says where it left.
                _ => {}
            }
        }
        self.apply_empty(index, parent);
    }

    /// The parent's other element children, after a batch's inserts and removes under it: the ones
    /// a positional rule can read from where the new nodes sit (POSITIONAL-DIRECTION). A sibling after the
    /// first new node counts one more from the start; one before the last counts one more from the end.
    fn siblings(&mut self, index: &InvalidationIndex, placed: &Placed) {
        let elements: Vec<Rc<Node>> = placed.parent.children().into_iter().filter(|c| c.is_element()).collect();
        let added: HashSet<usize> = placed.added.iter().map(|a| a.id.raw()).collect();
        // Each change as a cut between element `i - 1` and `i`: a new node at `a` cuts at `a` (and `a + 1`,
        // as the siblings after it are the ones past it); a gap after element `k` cuts at `k + 1`.
        // `start`: the first sibling a start-counting rule can read; `end`: how many an end-counting one can.
        let (mut start, mut end, mut anywhere) = (usize::MAX, 0, false);
        for (i, element) in elements.iter().enumerate() {
            if added.contains(&element.id.raw()) {
                (start, end) = (start.min(i + 1), end.max(i));
            }
        }
        for after in &placed.gaps {
            // The element before the gap, still under the parent and still where it was.
            let at = match after {
                None => Some(0),
                Some(id) if added.contains(id) || placed.gone.contains(id) => None,
                Some(id) => elements.iter().position(|e| e.id.raw() == *id).map(|k| k + 1),
            };
            match at {
                Some(cut) => (start, end) = (start.min(cut), end.max(cut)),
                None => anywhere = true,
            }
        }
        for (i, sibling) in elements.iter().enumerate() {
            let moved = (if anywhere || i >= start { FROM_START } else { 0 })
                | (if anywhere || i < end { FROM_END } else { 0 });
            if moved != 0
                && (index.positional_any
                    || index.positional_targets.iter().any(|t| t.matches(&placed.parent, sibling, moved)))
            {
                self.mark(sibling, STYLE | SUBTREE_STYLE);
            }
        }
    }
}

/// What a batch's child-list writes did under one parent: the element children it put there (once each),
/// where its removes left from (the element before each gap), and which children left.
struct Placed {
    parent: Rc<Node>,
    added: Vec<Rc<Node>>,
    gaps: Vec<Option<usize>>,
    gone: HashSet<usize>,
}

impl Placed {
    fn new(parent: &Rc<Node>) -> Self {
        Self { parent: parent.clone(), added: Vec::new(), gaps: Vec::new(), gone: HashSet::new() }
    }
}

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
