//! One step of an array method on one element.
//!
//! An element the store lends is read with no property lookup, and so is every element of an array a method made for its
//! answer written. There is no faster mode that a method is in and has to leave: each step asks again, so whatever the
//! program's code did since the last one is seen, and whatever is not lent goes the general way.
use super::{array_of_length, create_at};
use crate::{element, kept, Out};
use sg_vm::{Attrs, Halt, Kind, Local, Scope, Store, Word};

/// How many elements are looked at between two looks at the interrupt word.
const BLOCK: u64 = 1024;

fn lent<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, index: u64) -> Result<Option<Local<'s>>, Halt> {
    match u32::try_from(index) {
        Ok(index) => cx.element(object, index),
        Err(_) => Ok(None),
    }
}

/// `Get(object, index)`.
pub(super) fn get_at<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, index: u64) -> Out<'s> {
    match lent(cx, object, index)? {
        Some(value) => Ok(value),
        None => cx.get(object, element(cx, index)?),
    }
}

/// `HasProperty(object, index)`, and `Get` when it does.
pub(super) fn find_at<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, index: u64) -> Result<Option<Local<'s>>, Halt> {
    if let Some(value) = lent(cx, object, index)? {
        return Ok(Some(value));
    }
    let key = element(cx, index)?;
    if cx.has(object, key)? {
        cx.get(object, key).map(Some)
    } else {
        Ok(None)
    }
}

/// The first index in `from..to` with the element looked for. `is_it` says so of one the store lends, and `general` of
/// the element at an index where it lends none.
pub(super) fn seek<S: Store>(
    cx: &Scope<'_, S>,
    object: Local,
    from: u64,
    to: u64,
    is_it: impl Fn(S::V) -> Result<bool, Halt>,
    general: impl Fn(&Scope<'_, S>, u64) -> Result<bool, Halt>,
) -> Result<Option<u64>, Halt> {
    let mut k = from;
    while k < to {
        let most = (to - k).min(BLOCK) as usize;
        // How many of the next elements were lent and are not it, and whether the one after them is.
        let (passed, found) = cx
            .store()
            .with_elements(cx.peek(object), |row| -> Result<(usize, bool), Halt> {
                let row = row.get(k as usize..).unwrap_or_default();
                let row = &row[..row.len().min(most)];
                for (i, &v) in row.iter().enumerate() {
                    if v.kind() == Kind::Hole {
                        return Ok((i, false));
                    }
                    if is_it(v)? {
                        return Ok((i, true));
                    }
                }
                Ok((row.len(), false))
            })
            .transpose()?
            .unwrap_or_default();
        cx.charge(passed as u32 + 1)?;
        k += passed as u64;
        if found {
            return Ok(Some(k));
        }
        if passed < most {
            if general(&cx.child(), k)? {
                return Ok(Some(k));
            }
            k += 1;
        }
    }
    Ok(None)
}

/// The object a method fills and answers with.
#[derive(Clone, Copy)]
pub(super) struct Answer<'s> {
    pub(super) object: Local<'s>,
    /// It is a plain array the method made: no code of the program can have it before the method returns, so nothing
    /// can be in the way of a new element.
    ours: bool,
}

impl<'s> Answer<'s> {
    /// For a method that answers with no object.
    pub(super) fn none<S: Store>(cx: &'s Scope<'_, S>) -> Self {
        Answer { object: cx.undefined(), ours: false }
    }

    /// `ArrayCreate(length)`.
    pub(super) fn plain<S: Store>(cx: &'s Scope<'_, S>, length: u64) -> Result<Self, Halt> {
        Ok(Answer { object: array_of_length(cx, length)?, ours: true })
    }

    /// `Construct(c, [length])`, or with no arguments for no length; a plain array when `c` is no constructor. `Array`
    /// itself makes one too.
    pub(super) fn made_by<S: Store>(cx: &'s Scope<'_, S>, c: Local, length: Option<u64>) -> Result<Self, Halt> {
        if !cx.is_constructor(c) || cx.same(c, cx.at(kept::ARRAY)) {
            return Self::plain(cx, length.unwrap_or(0));
        }
        let object = match length {
            Some(length) => cx.construct(c, &[cx.number(length as f64)])?,
            None => cx.construct(c, &[])?,
        };
        Ok(Answer { object, ours: false })
    }

    /// `CreateDataPropertyOrThrow`.
    pub(super) fn create<S: Store>(&self, cx: &Scope<'_, S>, index: u64, value: Local) -> Result<(), Halt> {
        if !self.ours {
            return create_at(cx, self.object, index, value);
        }
        let scope = cx.child();
        scope.define(self.object, element(&scope, index)?, value, Attrs::DATA)
    }
}
