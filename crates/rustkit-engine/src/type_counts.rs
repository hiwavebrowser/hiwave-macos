//! Per-parent element tag counters (`:nth-of-type` and selector segments) without
//! allocating two `HashMap`s on parents with <= 8 distinct child element tags.

use crate::lower_tag;
use rustkit_dom::{Node, NodeType};
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

const INLINE_CAP: usize = 8;

/// Tracks `(total, seen)` counts per lowercased element tag name among a parent's children.
pub(crate) enum TypeCounts<'a> {
    /// 0 or 1 element child: total is always 1 and seen before the element is always 0.
    Trivial,
    /// Up to 8 distinct tag names stored inline on the stack (zero heap allocations).
    Inline {
        len: usize,
        entries: [(Cow<'a, str>, usize, usize); INLINE_CAP],
    },
    /// More than 8 distinct tag names: single `HashMap` storing `(total, seen)`.
    Map(HashMap<Cow<'a, str>, (usize, usize)>),
}

impl<'a> TypeCounts<'a> {
    pub(crate) fn new(children: &'a [Rc<Node>], element_count: usize) -> Self {
        if element_count <= 1 {
            return Self::Trivial;
        }
        let mut entries: [(Cow<'a, str>, usize, usize); INLINE_CAP] =
            std::array::from_fn(|_| (Cow::Borrowed(""), 0, 0));
        let mut len = 0usize;
        for c in children {
            let NodeType::Element { tag_name, .. } = &c.node_type else {
                continue;
            };
            let tag = lower_tag(tag_name);
            if let Some((_, total, _)) = entries[..len].iter_mut().find(|(t, _, _)| *t == tag) {
                *total += 1;
            } else if len < INLINE_CAP {
                entries[len] = (tag, 1, 0);
                len += 1;
            } else {
                let mut map: HashMap<Cow<'a, str>, (usize, usize)> =
                    HashMap::with_capacity(INLINE_CAP + 4);
                for (t, total, seen) in &mut entries[..len] {
                    map.insert(std::mem::replace(t, Cow::Borrowed("")), (*total, *seen));
                }
                *map.entry(tag).or_insert((0, 0)) = (1, 0);
                for rest in children
                    .iter()
                    .skip_while(|n| !Rc::ptr_eq(n, c))
                    .skip(1)
                {
                    if let NodeType::Element { tag_name, .. } = &rest.node_type {
                        map.entry(lower_tag(tag_name)).or_insert((0, 0)).0 += 1;
                    }
                }
                return Self::Map(map);
            }
        }
        Self::Inline { len, entries }
    }

    #[inline]
    pub(crate) fn seen_and_total(&self, tag: &str) -> (usize, usize) {
        match self {
            Self::Trivial => (0, 1),
            Self::Inline { len, entries } => entries[..*len]
                .iter()
                .find(|(t, _, _)| t.as_ref() == tag)
                .map_or((0, 1), |(_, total, seen)| (*seen, *total)),
            Self::Map(map) => map.get(tag).map_or((0, 1), |&(total, seen)| (seen, total)),
        }
    }

    #[inline]
    pub(crate) fn bump_seen(&mut self, tag: &str) {
        match self {
            Self::Trivial => {}
            Self::Inline { len, entries } => {
                if let Some((_, _, seen)) = entries[..*len].iter_mut().find(|(t, _, _)| t.as_ref() == tag) {
                    *seen += 1;
                }
            }
            Self::Map(map) => {
                if let Some((_, seen)) = map.get_mut(tag) {
                    *seen += 1;
                }
            }
        }
    }
}
