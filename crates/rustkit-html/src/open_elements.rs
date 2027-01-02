//! The stack of open elements (HTML §13.2.4.2), which markup can make as long
//! as the page.
//!
//! Each question the tree builder asks of it is answered without a walk. An
//! element keeps its place (an index that only grows up the stack) until it is
//! closed, a place left empty in the middle is skipped, and the elements of
//! one name, and those of each class in `CHAINED`, are chained from the top
//! one down. "Is a `p` in scope" is then "is the top `p` above the top
//! element that ends the scope".

use crate::foreign::Namespace;
use std::collections::HashMap;

/// Facts about an element that depend only on its name and namespace, looked
/// up once when it is opened.
pub(crate) mod class {
    /// The "special" category (§13.2.4.2).
    pub const SPECIAL: u16 = 1;
    /// Ends the default scope.
    pub const SCOPE: u16 = 2;
    /// Closed by "generate implied end tags".
    pub const IMPLIED_END: u16 = 4;
    /// `table`, `tbody`, `tfoot`, `thead`, `tr`: content is foster-parented.
    pub const TABLE: u16 = 8;
    /// An HTML integration point.
    pub const HTML_POINT: u16 = 16;
    /// A MathML text integration point.
    pub const MATH_TEXT_POINT: u16 = 32;
    /// Ends the search of the `li`, `dd` and `dt` start tags for an open item.
    pub const ITEM_END: u16 = 64;
    /// "Reset the insertion mode appropriately" stops at it.
    pub const MODE: u16 = 128;
    /// In the HTML namespace.
    pub const HTML: u16 = 256;
}

/// The classes `top_in` answers for.
const CHAINED: [u16; 5] = [class::SCOPE, class::SPECIAL, class::ITEM_END, class::MODE, class::HTML];
/// The chain of the element's name, then those of `CHAINED`.
const CHAINS: usize = 1 + CHAINED.len();
const NONE: usize = usize::MAX;

/// How many names `known` has.
const KNOWN: usize = 32;

/// The number of a common HTML name: most tags need no hashing.
fn known(name: &str) -> Option<usize> {
    Some(match name {
        "p" => 0,
        "button" => 1,
        "template" => 2,
        "table" => 3,
        "ol" => 4,
        "ul" => 5,
        "div" => 6,
        "span" => 7,
        "a" => 8,
        "li" => 9,
        "td" => 10,
        "tr" => 11,
        "tbody" => 12,
        "th" => 13,
        "b" => 14,
        "i" => 15,
        "strong" => 16,
        "em" => 17,
        "font" => 18,
        "h1" => 19,
        "h2" => 20,
        "h3" => 21,
        "h4" => 22,
        "h5" => 23,
        "h6" => 24,
        "select" => 25,
        "option" => 26,
        "body" => 27,
        "script" => 28,
        "style" => 29,
        "section" => 30,
        "form" => 31,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Link {
    below: usize,
    above: usize,
}

const UNLINKED: Link = Link { below: NONE, above: NONE };

/// An open element.
pub(crate) struct Open<N> {
    pub node: N,
    pub name: String,
    pub namespace: Namespace,
    pub class: u16,
    /// How deep its node was put. The node may be `TreeBuilder::sunk` deeper.
    pub depth: usize,
    /// It is in the list of active formatting elements.
    pub listed: bool,
    id: u64,
    key: usize,
    /// Its neighbors in the stack, then in each chain it is in.
    stack: Link,
    chains: [Link; CHAINS],
}

impl<N> Open<N> {
    pub fn is(&self, name: &str) -> bool {
        self.namespace == Namespace::Html && self.name == name
    }

    pub fn is_any(&self, names: &[&str]) -> bool {
        self.namespace == Namespace::Html && names.contains(&self.name.as_str())
    }

    pub fn has(&self, class: u16) -> bool {
        self.class & class != 0
    }

    fn is_in(&self, chain: usize) -> bool {
        chain == 0 || self.has(CHAINED[chain - 1])
    }

    pub fn handle(&self, at: usize) -> Handle {
        Handle { at, id: self.id }
    }
}

/// Names an element that may since have been closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Handle {
    pub at: usize,
    id: u64,
}

impl Handle {
    pub fn same(self, other: Handle) -> bool {
        self.id == other.id
    }
}

pub(crate) struct OpenElements<N> {
    /// The last one is never empty. A place closed in the middle stays empty
    /// until all above it are closed, so there are at most as many as start
    /// tags, fewer than the nodes made for them.
    places: Vec<Option<Open<N>>>,
    len: usize,
    next_id: u64,
    /// The numbers of the names `known` does not have, by `is foreign`. A
    /// foreign name is in lower case.
    keys: [HashMap<String, usize>; 2],
    /// The top element of each name and of each class.
    top_named: Vec<usize>,
    top_classed: [usize; CHAINED.len()],
}

impl<N> OpenElements<N> {
    pub fn new() -> Self {
        Self {
            places: Vec::new(),
            len: 0,
            next_id: 0,
            keys: [HashMap::new(), HashMap::new()],
            top_named: vec![NONE; KNOWN],
            top_classed: [NONE; CHAINED.len()],
        }
    }

    /// The same stack over other nodes. A `Handle` finds its element in both.
    pub fn map<M>(&self, node: impl Fn(&N) -> M) -> OpenElements<M> {
        let place = |e: &Open<N>| Open {
            node: node(&e.node),
            name: e.name.clone(),
            namespace: e.namespace,
            class: e.class,
            depth: e.depth,
            listed: e.listed,
            id: e.id,
            key: e.key,
            stack: e.stack,
            chains: e.chains,
        };
        OpenElements {
            places: self.places.iter().map(|e| e.as_ref().map(place)).collect(),
            len: self.len,
            next_id: self.next_id,
            keys: self.keys.clone(),
            top_named: self.top_named.clone(),
            top_classed: self.top_classed,
        }
    }

    /// The open elements, the root first.
    pub fn iter(&self) -> impl Iterator<Item = &Open<N>> {
        self.places.iter().flatten()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn top(&self) -> Option<usize> {
        self.places.len().checked_sub(1)
    }

    pub fn last(&self) -> Option<&Open<N>> {
        self.places.last().and_then(Option::as_ref)
    }

    pub fn get(&self, at: usize) -> Option<&Open<N>> {
        self.places.get(at).and_then(Option::as_ref)
    }

    pub fn get_mut(&mut self, at: usize) -> Option<&mut Open<N>> {
        self.places.get_mut(at).and_then(Option::as_mut)
    }

    /// The root element, once there is one.
    pub fn root(&self) -> Option<&Open<N>> {
        self.get(0)
    }

    /// The element opened in the root.
    pub fn second(&self) -> Option<&Open<N>> {
        self.above(0).and_then(|at| self.get(at))
    }

    pub fn below(&self, at: usize) -> Option<usize> {
        self.get(at).map(|e| e.stack.below).filter(|at| *at != NONE)
    }

    pub fn above(&self, at: usize) -> Option<usize> {
        self.get(at).map(|e| e.stack.above).filter(|at| *at != NONE)
    }

    /// Put a copy in the place of the element at `at`. It is another element:
    /// a handle to the one before no longer finds it.
    pub fn replace(&mut self, at: usize, node: N) -> Option<Handle> {
        let id = self.next_id;
        self.next_id += 1;
        let entry = self.get_mut(at)?;
        entry.node = node;
        entry.id = id;
        Some(entry.handle(at))
    }

    /// Where the element of `handle` is, if it is still open.
    pub fn find(&self, handle: Handle) -> Option<usize> {
        self.get(handle.at).is_some_and(|e| e.id == handle.id).then_some(handle.at)
    }

    fn key(&self, name: &str, foreign: bool) -> Option<usize> {
        let number = if foreign { None } else { known(name) };
        number.or_else(|| self.keys[usize::from(foreign)].get(name).copied())
    }

    /// The top open HTML element named `name`.
    pub fn top_named(&self, name: &str) -> Option<usize> {
        self.key(name, false).map(|key| self.top_named[key]).filter(|at| *at != NONE)
    }

    pub fn top_of(&self, names: &[&str]) -> Option<usize> {
        names.iter().filter_map(|name| self.top_named(name)).max()
    }

    /// The top open SVG or MathML element whose name in lower case is `name`.
    pub fn top_foreign(&self, name: &str) -> Option<usize> {
        self.key(name, true).map(|key| self.top_named[key]).filter(|at| *at != NONE)
    }

    /// The top open element of a class in `CHAINED`.
    pub fn top_in(&self, class: u16) -> Option<usize> {
        let chain = CHAINED.iter().position(|c| *c == class)?;
        Some(self.top_classed[chain]).filter(|at| *at != NONE)
    }

    fn key_for(&mut self, name: &str, namespace: Namespace) -> usize {
        let foreign = namespace != Namespace::Html;
        let lower;
        let mut name = name;
        if foreign && name.bytes().any(|b| b.is_ascii_uppercase()) {
            lower = name.to_ascii_lowercase();
            name = &lower;
        }
        if let Some(key) = self.key(name, foreign) {
            return key;
        }
        self.top_named.push(NONE);
        let key = self.top_named.len() - 1;
        self.keys[usize::from(foreign)].insert(name.to_string(), key);
        key
    }

    fn top_of_chain(&mut self, chain: usize, key: usize) -> &mut usize {
        if chain == 0 {
            &mut self.top_named[key]
        } else {
            &mut self.top_classed[chain - 1]
        }
    }

    /// Make `below` and `above` neighbors in a chain. No `above`: `below` is
    /// its top.
    fn join(&mut self, chain: usize, key: usize, below: usize, above: usize) {
        if let Some(entry) = self.get_mut(below) {
            entry.chains[chain].above = above;
        }
        match self.get_mut(above) {
            Some(entry) => entry.chains[chain].below = below,
            None => *self.top_of_chain(chain, key) = below,
        }
    }

    pub fn push(&mut self, node: N, name: String, namespace: Namespace, class: u16, depth: usize) -> Handle {
        let at = self.places.len();
        let key = self.key_for(&name, namespace);
        let below = self.top().unwrap_or(NONE);
        if let Some(entry) = self.get_mut(below) {
            entry.stack.above = at;
        }
        let id = self.next_id;
        self.next_id += 1;
        let mut entry = Open {
            node,
            name,
            namespace,
            class,
            depth,
            listed: false,
            id,
            key,
            stack: Link { below, above: NONE },
            chains: [UNLINKED; CHAINS],
        };
        for chain in 0..CHAINS {
            if entry.is_in(chain) {
                let below = std::mem::replace(self.top_of_chain(chain, key), at);
                entry.chains[chain].below = below;
                if let Some(below) = self.get_mut(below) {
                    below.chains[chain].above = at;
                }
            }
        }
        self.places.push(Some(entry));
        self.len += 1;
        Handle { at, id }
    }

    /// Take the element at `at` off the stack, wherever in it it is.
    pub fn close(&mut self, at: usize) -> Option<Open<N>> {
        let entry = self.places.get_mut(at)?.take()?;
        for chain in 0..CHAINS {
            if entry.is_in(chain) {
                self.join(chain, entry.key, entry.chains[chain].below, entry.chains[chain].above);
            }
        }
        let Link { below, above } = entry.stack;
        if let Some(below) = self.get_mut(below) {
            below.stack.above = above;
        }
        match self.get_mut(above) {
            Some(above) => above.stack.below = below,
            // It was the top one: the places above the next one are empty.
            None => self.places.truncate(below.wrapping_add(1)),
        }
        self.len -= 1;
        Some(entry)
    }

    /// Move the element at `from` to just above the one at `to`, which is
    /// above it. The elements in between move down a place. Answers the
    /// places of all of them now, `from`'s last.
    pub fn move_above(&mut self, from: usize, to: usize) -> Vec<usize> {
        let mut places = vec![from];
        let mut at = from;
        while let (true, Some(next)) = (at != to, self.above(at)) {
            places.push(next);
            at = next;
        }
        let mut moved: Vec<Open<N>> = places.iter().filter_map(|at| self.places[*at].take()).collect();
        let stack: Vec<Link> = moved.iter().map(|e| e.stack).collect();
        // For each chain with elements here: its neighbors outside.
        let mut ends = Vec::new();
        for chain in 0..CHAINS {
            for (i, entry) in moved.iter().enumerate() {
                let same = |e: &&Open<N>| e.is_in(chain) && (chain != 0 || e.key == entry.key);
                if entry.is_in(chain) && !moved[..i].iter().any(|e| same(&e)) {
                    let above = moved.iter().rfind(same).map_or(NONE, |e| e.chains[chain].above);
                    ends.push((chain, entry.key, entry.chains[chain].below, above));
                }
            }
        }
        moved.rotate_left(1);
        for ((at, mut entry), stack) in places.iter().zip(moved).zip(stack) {
            entry.stack = stack;
            self.places[*at] = Some(entry);
        }
        for (chain, key, mut below, above) in ends {
            for at in &places {
                if self.get(*at).is_some_and(|e| e.is_in(chain) && (chain != 0 || e.key == key)) {
                    self.join(chain, key, below, *at);
                    below = *at;
                }
            }
            self.join(chain, key, below, above);
        }
        places
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [(&str, u16); 6] = [
        ("div", class::SPECIAL | class::HTML),
        ("b", class::HTML),
        ("i", class::HTML),
        ("object", class::SPECIAL | class::SCOPE | class::ITEM_END | class::HTML),
        ("table", class::SPECIAL | class::SCOPE | class::ITEM_END | class::MODE | class::HTML),
        ("x-y", class::HTML),
    ];

    /// The answers of the chains against those of a plain list, over pushes,
    /// closes anywhere and moves.
    #[test]
    fn answers_are_those_of_a_list() {
        let mut seed = 7u64;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut open = OpenElements::new();
        // Each element's number, name and class, bottom first.
        let mut list: Vec<(usize, &str, u16)> = Vec::new();
        for step in 0..20_000 {
            match random(10) {
                0..=4 => {
                    let (name, class) = NAMES[random(NAMES.len())];
                    let handle = open.push(step, name.to_string(), Namespace::Html, class, 0);
                    assert_eq!(open.find(handle), open.top());
                    list.push((step, name, class));
                }
                5..=7 if !list.is_empty() => {
                    let i = if random(2) == 0 { list.len() - 1 } else { random(list.len()) };
                    let at = place(&open, i);
                    assert_eq!(open.close(at).unwrap().node, list.remove(i).0);
                }
                8 if list.len() > 2 => {
                    let from = random(list.len() - 1);
                    let to = (from + 1 + random(4)).min(list.len() - 1);
                    let places = open.move_above(place(&open, from), place(&open, to));
                    assert_eq!(places.len(), to - from + 1);
                    list[from..=to].rotate_left(1);
                }
                _ => {}
            }
            assert_eq!(open.len(), list.len());
            let node = |at: Option<usize>| at.map(|at| open.get(at).unwrap().node);
            assert_eq!(node(open.top()), list.last().map(|e| e.0));
            for (name, _) in NAMES {
                assert_eq!(node(open.top_named(name)), list.iter().rfind(|e| e.1 == name).map(|e| e.0), "{name}");
            }
            for class in CHAINED {
                assert_eq!(node(open.top_in(class)), list.iter().rfind(|e| e.2 & class != 0).map(|e| e.0), "{class}");
            }
            if step % 50 == 0 {
                let mut down = Vec::new();
                let mut at = open.top();
                while let Some(here) = at {
                    down.push(open.get(here).unwrap().node);
                    at = open.below(here);
                }
                down.reverse();
                assert_eq!(down, list.iter().map(|e| e.0).collect::<Vec<_>>());
            }
        }
    }

    fn place(open: &OpenElements<usize>, i: usize) -> usize {
        let mut at = open.top().unwrap();
        for _ in i + 1..open.len() {
            at = open.below(at).unwrap();
        }
        at
    }
}
