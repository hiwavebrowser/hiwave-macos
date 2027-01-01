//! HIWAVE PATCH (regex-first-unit): which UTF-16 units a match can start with, and a scan for the next of them, so that
//! no attempt is made at a place where none can succeed.
//!
//! Only units that are no half of a surrogate pair are ever looked for. A pattern that may start with anything else is
//! tried everywhere, so a place that is found is never the middle of a character, with `u` and without.
use crate::bytesearch::ByteBitmap;
use crate::ir::{self, Node};
#[cfg(not(feature = "std"))]
use alloc::{boxed::Box, vec::Vec};

/// Where the scan stops: at every unit it cannot rule out.
#[derive(Debug, Clone)]
pub enum FirstUnit {
    /// Every place is tried.
    Any,
    /// One of these; the last is repeated where there are fewer.
    OneOf([u16; FEW]),
    /// These, one after the other: at least two.
    Text(Box<[u16]>),
    /// Below U+0100 what the bitmap has, above it these ranges.
    Set(ByteBitmap, Box<[Range]>),
}

const FEW: usize = 4;
/// `\s` has seven.
const MOST_RANGES: usize = 8;
const MOST_TEXT: usize = 32;
/// How many units are compared before the comparison is looked at: enough for the compiler to use wide registers.
const BLOCK: usize = 32;

/// Both ends included.
type Range = (u16, u16);

impl FirstUnit {
    /// Whether a match can start at `at`. Asked before a scan: where most places can start one, the scan costs more than
    /// the attempt it saves.
    #[inline]
    pub fn starts_at(&self, units: &[u16], at: usize) -> bool {
        let Some(&unit) = units.get(at) else { return false };
        match self {
            FirstUnit::Any => true,
            FirstUnit::OneOf(few) => few.contains(&unit),
            FirstUnit::Text(text) => unit == text[0] && units[at..].starts_with(text),
            FirstUnit::Set(low, high) => in_set(low, high, unit),
        }
    }

    /// The first place from `from` on, and before `to`, where a match can start.
    pub fn find_in(&self, units: &[u16], from: usize, to: usize) -> Option<usize> {
        match self {
            FirstUnit::Any => (from < to).then_some(from),
            FirstUnit::OneOf(few) => find_few(units, from, to, few),
            FirstUnit::Text(text) => {
                let mut at = from;
                loop {
                    at = find_few(units, at, to, &[text[0]; FEW])?;
                    if units[at..].starts_with(text) {
                        return Some(at);
                    }
                    at += 1;
                }
            }
            FirstUnit::Set(low, high) => {
                units[from..to].iter().position(|&unit| in_set(low, high, unit)).map(|at| from + at)
            }
        }
    }
}

#[inline]
fn in_set(low: &ByteBitmap, high: &[Range], unit: u16) -> bool {
    match u8::try_from(unit) {
        Ok(byte) => low.contains(byte),
        Err(_) => high.iter().any(|&(first, last)| first <= unit && unit <= last),
    }
}

fn find_few(units: &[u16], from: usize, to: usize, few: &[u16; FEW]) -> Option<usize> {
    let is = |unit: u16| few.iter().fold(false, |found, &one| found | (unit == one));
    let mut at = from;
    for block in units[from..to].chunks(BLOCK) {
        if block.iter().fold(false, |found, &unit| found | is(unit)) {
            return block.iter().position(|&unit| is(unit)).map(|inside| at + inside);
        }
        at += block.len();
    }
    None
}

/// The units a node can start with.
struct Start {
    low: ByteBitmap,
    high: Vec<Range>,
    /// It may start with what is not listed.
    any: bool,
    /// It may match without reading a unit, and what follows it decides.
    empty: bool,
}

impl Start {
    fn new(any: bool, empty: bool) -> Self {
        Start { low: ByteBitmap::default(), high: Vec::new(), any, empty }
    }

    fn of(ranges: impl Iterator<Item = (u32, u32)>) -> Self {
        let mut start = Start::new(false, false);
        ranges.for_each(|(first, last)| start.add(first, last));
        start
    }

    /// Adds the characters from `first` to `last`.
    fn add(&mut self, first: u32, last: u32) {
        (first..=last.min(0xFF)).for_each(|c| self.low.set(c as u8));
        if last > 0xFF {
            self.add_high(first.max(0x100), last);
        }
    }

    fn add_high(&mut self, first: u32, last: u32) {
        let halves = first <= 0xDFFF && last >= 0xD800;
        match (u16::try_from(first), u16::try_from(last)) {
            (Ok(first), Ok(last)) if !halves && self.high.contains(&(first, last)) => {}
            (Ok(first), Ok(last)) if !halves && self.high.len() < MOST_RANGES => self.high.push((first, last)),
            _ => self.any = true,
        }
    }

    /// Takes in what `other` can start with, but not whether it can be empty.
    fn join(&mut self, other: &Start) {
        self.low.bitor(&other.low);
        self.any |= other.any;
        for &(first, last) in &other.high {
            self.add_high(first.into(), last.into());
        }
    }
}

fn start_of(node: &Node) -> Start {
    match node {
        Node::Empty
        | Node::Goal
        | Node::Anchor { .. }
        | Node::WordBoundary { .. }
        | Node::LookaroundAssertion { .. } => Start::new(false, true),
        Node::Char { c } => Start::of(core::iter::once((*c, *c))),
        Node::CharSet(chars) => Start::of(chars.iter().map(|&c| (c, c))),
        Node::Bracket(contents) if !contents.invert => {
            Start::of(contents.cps.intervals().iter().map(|range| (range.first, range.last)))
        }
        Node::StringSet { alternatives, icase: false } if alternatives.iter().all(|text| !text.is_empty()) => {
            Start::of(alternatives.iter().map(|text| (text[0], text[0])))
        }
        // Everything above U+00FF is in an inverted class. A back reference may be empty too.
        Node::Bracket(_)
        | Node::StringSet { .. }
        | Node::BackRef { .. }
        | Node::BackRefAny { .. }
        | Node::MatchAny
        | Node::MatchAnyExceptLineTerminator
        | Node::ByteSequence(_)
        | Node::ByteSet(_) => Start::new(true, false),
        Node::CaptureGroup { contents, .. } => start_of(contents),
        Node::Loop { loopee, quant, .. } | Node::Loop1CharBody { loopee, quant } => {
            let mut start = start_of(loopee);
            start.empty |= quant.min == 0;
            start
        }
        Node::Alt(left, right) => {
            let (mut start, right) = (start_of(left), start_of(right));
            start.join(&right);
            start.empty |= right.empty;
            start
        }
        Node::Cat(nodes) => {
            let mut start = Start::new(false, true);
            for node in nodes {
                let next = start_of(node);
                start.join(&next);
                if !next.empty || start.any {
                    start.empty = false;
                    break;
                }
            }
            start
        }
    }
}

/// Adds the characters every match starts with to `text`. False when what follows them is not known.
fn text_of(node: &Node, text: &mut Vec<u16>) -> bool {
    match node {
        Node::Empty => true,
        Node::Char { c } if text.len() < MOST_TEXT && !(0xD800..=0xDFFF).contains(c) => match u16::try_from(*c) {
            Ok(unit) => {
                text.push(unit);
                true
            }
            Err(_) => false,
        },
        Node::CaptureGroup { contents, .. } => text_of(contents, text),
        Node::Cat(nodes) => nodes.iter().all(|node| text_of(node, text)),
        _ => false,
    }
}

pub fn first_unit(re: &ir::Regex) -> FirstUnit {
    let mut text = Vec::new();
    text_of(&re.node, &mut text);
    if text.len() > 1 {
        return FirstUnit::Text(text.into_boxed_slice());
    }
    let start = start_of(&re.node);
    if start.any || start.empty {
        return FirstUnit::Any;
    }
    let mut few = Vec::new();
    let low = (0..=u8::MAX).filter(|&byte| start.low.contains(byte)).map(u16::from);
    let high = start.high.iter().flat_map(|&(first, last)| first..=last);
    few.extend(low.chain(high).take(FEW + 1));
    match few[..] {
        // Nothing matches; a set without a member says so.
        [] => {}
        [a] => return FirstUnit::OneOf([a; FEW]),
        [a, b] => return FirstUnit::OneOf([a, b, b, b]),
        [a, b, c] => return FirstUnit::OneOf([a, b, c, c]),
        [a, b, c, d] => return FirstUnit::OneOf([a, b, c, d]),
        _ => {}
    }
    FirstUnit::Set(start.low, start.high.into_boxed_slice())
}
