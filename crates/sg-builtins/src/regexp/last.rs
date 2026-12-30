//! What the constructor remembers of the last match: `RegExp.$1` and the names beside it.
use super::run::programs;
use crate::string::cut;
use crate::string::text::length;
use crate::{kept, Out};
use sg_vm::{names, Args, Attrs, Halt, Local, NativeFn, Scope, Store};
use std::ops::Range;

/// Where the last match was in its text, which is in the register `REGEXP_SUBJECT`.
#[derive(Default)]
pub(super) struct Last {
    whole: Range<usize>,
    /// The first nine groups.
    groups: [Option<Range<usize>>; 9],
    /// The last group there is.
    paren: Option<Range<usize>>,
}

impl Last {
    pub(super) fn new(whole: Range<usize>, mut captures: impl ExactSizeIterator<Item = Option<Range<usize>>>) -> Self {
        let count = captures.len();
        let mut groups = [const { None }; 9];
        for (place, group) in groups.iter_mut().zip(&mut captures) {
            *place = group;
        }
        let paren = if count > groups.len() { captures.last().flatten() } else { count.checked_sub(1).and_then(|at| groups[at].clone()) };
        Last { whole, groups, paren }
    }
}

const MATCH: u8 = 10;
const PAREN: u8 = 11;
const LEFT: u8 = 12;
const RIGHT: u8 = 13;

pub(super) fn install<S: Store>(outer: &Scope<'_, S>, regexp: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let empty = cx.key_value(names::EMPTY)?;
    cx.keep(kept::REGEXP_SUBJECT, empty);
    cx.keep(kept::REGEXP_INPUT, empty);
    let all: [(&str, NativeFn<S>); 19] = [
        ("input", input::<S>),
        ("$_", input::<S>),
        ("lastMatch", part::<S, MATCH>),
        ("$&", part::<S, MATCH>),
        ("lastParen", part::<S, PAREN>),
        ("$+", part::<S, PAREN>),
        ("leftContext", part::<S, LEFT>),
        ("$`", part::<S, LEFT>),
        ("rightContext", part::<S, RIGHT>),
        ("$'", part::<S, RIGHT>),
        ("$1", part::<S, 1>),
        ("$2", part::<S, 2>),
        ("$3", part::<S, 3>),
        ("$4", part::<S, 4>),
        ("$5", part::<S, 5>),
        ("$6", part::<S, 6>),
        ("$7", part::<S, 7>),
        ("$8", part::<S, 8>),
        ("$9", part::<S, 9>),
    ];
    for (at, (name, getter)) in all.into_iter().enumerate() {
        let each = cx.child();
        let getter = each.function(&format!("get {name}"), 0, getter)?;
        let setter = each.function(&format!("set {name}"), 1, if at < 2 { set_input::<S> } else { ignored::<S> })?;
        each.define_accessor(regexp, each.key(name)?, getter, setter, Attrs::CONFIGURABLE)?;
    }
    Ok(())
}

fn input<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Ok(cx.at(kept::REGEXP_INPUT))
}

fn set_input<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.keep(kept::REGEXP_INPUT, cx.to_string(args.get(0))?);
    Ok(cx.undefined())
}

fn ignored<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Ok(cx.undefined())
}

fn part<'s, S: Store, const WHAT: u8>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    let text = cx.at(kept::REGEXP_SUBJECT);
    let len = length(cx, text);
    let map = programs(cx)?.last.borrow();
    let realm = cx.active_realm_id();
    let Some((_, last)) = map.iter().find(|(r, _)| *r == realm) else {
        return cx.key_value(names::EMPTY);
    };
    let range = match WHAT {
        MATCH => Some(last.whole.clone()),
        PAREN => last.paren.clone(),
        LEFT => Some(0..last.whole.start),
        RIGHT => Some(last.whole.end..len),
        group => last.groups.get(usize::from(group) - 1).cloned().flatten(),
    };
    match range {
        Some(range) if range.start <= range.end && range.end <= len => cut(cx, text, range.start, range.end),
        _ => cx.key_value(names::EMPTY),
    }
}
