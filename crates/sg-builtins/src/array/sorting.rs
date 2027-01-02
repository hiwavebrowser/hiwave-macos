//! `sort` and `toSorted`: what is sorted and where it goes. The order itself is `crate::sort`'s.
use super::{copy, delete_at, find_at, get_at, set_at, Answer};
use crate::message::complain;
use crate::{element, length_of, Out};
use sg_vm::{Args, Attrs, Halt, Key, Kind, Local, Scope, Store};

/// What the values of a list are compared by without a comparison function, where no code of the program has a say in
/// it and it is the same every time: a string's own text, which stays where it is, and the text of a number, a boolean
/// or `null`, made here once.
struct Texts {
    /// The ones made here, one after another. They are ASCII.
    made: Vec<u8>,
    /// Where each value's text ends in `made`. A string has none there, and it is the only one that has none.
    ends: Vec<u32>,
}

impl Texts {
    /// How many bytes `made` may have. Above that each comparison makes its two texts anew.
    const MOST: u32 = 1 << 28;

    /// The texts of the first `length` values of `list`. `None` when it has any other value, or too much text.
    fn of<S: Store>(cx: &Scope<'_, S>, list: Local, length: u32, most: u32) -> Result<Option<Texts>, Halt> {
        let mut texts = Texts { made: Vec::new(), ends: Vec::new() };
        if texts.ends.try_reserve_exact(length as usize).is_err() {
            return Ok(None);
        }
        for i in 0..length {
            let scope = cx.child();
            scope.charge(1)?;
            let value = get_at(&scope, list, i.into())?;
            match scope.kind(value) {
                Kind::String => {}
                Kind::Int32 | Kind::Double | Kind::Bool | Kind::Null => {
                    for unit in scope.to_units(value)? {
                        let Ok(byte) = u8::try_from(unit) else { return Ok(None) };
                        texts.made.push(byte);
                    }
                }
                _ => return Ok(None),
            }
            match u32::try_from(texts.made.len()) {
                Ok(end) if end <= most => texts.ends.push(end),
                _ => return Ok(None),
            }
        }
        Ok(Some(texts))
    }

    /// The text made for the value at `i`, and nothing for a string.
    fn text(&self, i: u32) -> &[u8] {
        let i = i as usize;
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.made[start as usize..self.ends[i] as usize]
    }

    /// Whether the text of the value at `x` in `list` comes before that of the one at `y`.
    fn before<S: Store>(&self, cx: &Scope<'_, S>, list: Local, x: u32, y: u32) -> Result<bool, Halt> {
        let (a, b) = (self.text(x), self.text(y));
        let store = cx.store();
        Ok(match (a.is_empty(), b.is_empty()) {
            (false, false) => a < b,
            (false, true) => {
                let b = get_at(cx, list, y.into())?;
                store.with_string(cx.peek(b), |b| a.iter().map(|&c| u16::from(c)).lt(b.iter().copied()))
            }
            (true, false) => {
                let a = get_at(cx, list, x.into())?;
                store.with_string(cx.peek(a), |a| a.iter().copied().lt(b.iter().map(|&c| u16::from(c))))
            }
            (true, true) => {
                let (a, b) = (get_at(cx, list, x.into())?, get_at(cx, list, y.into())?);
                store.with_string(cx.peek(a), |a| store.with_string(cx.peek(b), |b| a < b))
            }
        })
    }
}

/// `SortCompare` for two values that are not `undefined`: whether `x` sorts before `y`, which is all the sort asks.
/// `sort` keeps the `undefined` ones out of what it compares and puts them last itself.
fn before<S: Store>(cx: &Scope<'_, S>, compare: Local, x: Local, y: Local) -> Result<bool, Halt> {
    if cx.is_undefined(compare) {
        let (x, y) = (cx.to_units(x)?, cx.to_units(y)?);
        return Ok(x < y);
    }
    let answer = cx.call(compare, cx.undefined(), &[x, y])?;
    // An answer that is not a number counts as "the same".
    Ok(cx.to_number(answer)? < 0.0)
}

/// The comparison function of `sort` and `toSorted`, asked for before anything else is.
pub(crate) fn comparison<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>) -> Result<Local<'s>, Halt> {
    let compare = args.get(0);
    if cx.is_undefined(compare) || cx.is_callable(compare) {
        Ok(compare)
    } else {
        Err(complain(cx, "The comparison function must be either a function or undefined: ", compare, ""))
    }
}

/// Returns own numeric indices `< length` (sorted ascending) when `o` is a sparse plain array/object
/// with no Proxy and no indexed properties on its prototype chain.
fn sparse_own_indices<S: Store>(cx: &Scope<'_, S>, o: Local, length: u64) -> Result<Option<Vec<u32>>, Halt> {
    if length <= 1024 {
        return Ok(None);
    }
    let class = cx.class(o);
    if !matches!(class, sg_vm::Class::Array | sg_vm::Class::Ordinary) {
        return Ok(None);
    }
    let mut cur = o;
    for _ in 0..32 {
        let proto = cx.proto(cur)?;
        if !cx.is_object(proto) {
            break;
        }
        let pclass = cx.class(proto);
        if pclass == sg_vm::Class::Proxy || pclass.element_size().is_some() {
            return Ok(None);
        }
        for key in cx.own_keys(proto)? {
            if matches!(key, Key::Index(_)) {
                return Ok(None);
            }
        }
        cur = proto;
    }
    let mut indices = Vec::new();
    for key in cx.own_keys(o)? {
        if let Key::Index(i) = key {
            if u64::from(i) < length {
                indices.push(i);
            }
        }
    }
    indices.sort_unstable();
    Ok(Some(indices))
}

/// The elements of an array-like in order: those of `list` as `order` has them, and then so many `undefined`.
struct Sorted<'s> {
    list: Local<'s>,
    order: Vec<u32>,
    undefineds: u64,
    sparse_indices: Option<Vec<u32>>,
}

/// `SortIndexedProperties`: for `sort`, which leaves holes out, or for `toSorted`, which reads them as any element.
fn sorted<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    o: Local,
    length: u64,
    compare: Local,
    in_place: bool,
) -> Result<Sorted<'s>, Halt> {
    // A list of their own: the comparator may change the array.
    let list = cx.array()?;
    let mut present: u32 = 0;
    let mut undefineds: u64 = 0;
    let sparse_indices = if in_place { sparse_own_indices(cx, o, length)? } else { None };
    if let Some(ref indices) = sparse_indices {
        for &k in indices {
            let scope = cx.child();
            scope.charge(1)?;
            let Some(value) = find_at(&scope, o, u64::from(k))? else { continue };
            if scope.is_undefined(value) {
                undefineds += 1;
            } else {
                if present == u32::MAX - 1 {
                    return Err(Halt::Unsupported("sorting an array this long"));
                }
                scope.define(list, Key::Index(present), value, Attrs::DATA)?;
                present += 1;
            }
        }
    } else {
        for k in 0..length {
            let scope = cx.child();
            scope.charge(1)?;
            let value = if in_place {
                let Some(value) = find_at(&scope, o, k)? else { continue };
                value
            } else {
                get_at(&scope, o, k)?
            };
            if scope.is_undefined(value) {
                undefineds += 1;
            } else {
                if present == u32::MAX - 1 {
                    return Err(Halt::Unsupported("sorting an array this long"));
                }
                scope.define(list, Key::Index(present), value, Attrs::DATA)?;
                present += 1;
            }
        }
    }
    let texts = if cx.is_undefined(compare) { Texts::of(cx, list, present, Texts::MOST)? } else { None };
    // The positions in `list` are what is sorted, in the order V8 compares: each comparison roots only its two values.
    let mut order: Vec<u32> = (0..present).collect();
    let mut ask = |x: u32, y: u32| {
        let scope = cx.child();
        scope.charge(1)?;
        match &texts {
            Some(texts) => texts.before(&scope, list, x, y),
            None => before(&scope, compare, get_at(&scope, list, x.into())?, get_at(&scope, list, y.into())?),
        }
    };
    if in_place {
        crate::sort::sort(&mut order, &mut ask)?;
    } else {
        crate::sort::sort_by_runs(&mut order, &mut ask)?;
    }
    Ok(Sorted { list, order, undefineds, sparse_indices })
}

pub(super) fn sort<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let compare = comparison(cx, &args)?;
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    if length < 2 {
        // V8 leaves these alone: an only element is neither read nor written.
        return Ok(o);
    }
    let Sorted { list, order, undefineds, sparse_indices } = sorted(cx, o, length, compare, true)?;
    let mut k: u64 = 0;
    for position in order {
        let scope = cx.child();
        scope.charge(1)?;
        let value = get_at(&scope, list, position.into())?;
        set_at(&scope, o, k, value)?;
        k += 1;
    }
    for _ in 0..undefineds {
        cx.charge(1)?;
        set_at(cx, o, k, cx.undefined())?;
        k += 1;
    }
    if let Some(indices) = sparse_indices {
        // Re-check own indices in case a comparator mutated `o`.
        let mut to_delete: Vec<u32> = indices.into_iter().filter(|&i| u64::from(i) >= k).collect();
        for key in cx.own_keys(o)? {
            if let Key::Index(i) = key {
                if u64::from(i) >= k && u64::from(i) < length {
                    to_delete.push(i);
                }
            }
        }
        to_delete.sort_unstable();
        to_delete.dedup();
        for idx in to_delete {
            cx.charge(1)?;
            if cx.has(o, Key::Index(idx))? {
                delete_at(cx, o, u64::from(idx))?;
            }
        }
    } else {
        while k < length {
            cx.charge(1)?;
            // Only what was there is deleted: the holes moved to the end.
            if cx.has(o, element(cx, k)?)? {
                delete_at(cx, o, k)?;
            }
            k += 1;
        }
    }
    Ok(o)
}

pub(super) fn to_sorted<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let compare = comparison(cx, &args)?;
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let out = Answer::plain(cx, length)?;
    let Sorted { list, order, .. } = sorted(cx, o, length, compare, false)?;
    copy(cx, out, 0, length, |scope, k| match order.get(k as usize) {
        Some(&position) => get_at(scope, list, position.into()),
        None => Ok(scope.undefined()),
    })?;
    Ok(out.object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sg_vm::{model::Model, Vm};

    /// The texts made at once say of every two values what texts made for the two alone say.
    #[test]
    fn both_ways_to_compare_agree() {
        for stress in [0, 1] {
            let mut vm = Vm::new(Model::new(1 << 12, stress)).unwrap();
            vm.set_native_stack(usize::MAX);
            let cx = vm.scope();
            let mut values = vec![cx.null(), cx.boolean(true), cx.boolean(false)];
            for number in [0.0, -0.0, 1.0, 9.0, 10.0, -1.0, 1.5, 1e21, 1e-7, 0.1, 123456789012.5, f64::NAN, f64::INFINITY] {
                values.push(cx.number(number));
            }
            for string in
                ["", "1", "10", "1.", "nul", "null", "nulls", "true", "tru\u{e9}", "\u{ff}", "\u{131}", "\u{1f600}", "N"]
            {
                values.push(cx.string(string).unwrap());
            }
            let count = values.len() as u32;
            let list = cx.array_of(&values).unwrap();
            let texts = Texts::of(&cx, list, count, Texts::MOST).unwrap().unwrap();
            for x in 0..count {
                for y in 0..count {
                    let each = cx.child();
                    let (a, b) = (values[x as usize], values[y as usize]);
                    let expected = before(&each, each.undefined(), a, b).unwrap();
                    assert_eq!(texts.before(&each, list, x, y).unwrap(), expected, "{x} before {y}");
                }
            }
        }
    }

    /// `null` and `true` are eight bytes of text and a string is none, whatever its length.
    #[test]
    fn a_list_with_too_much_text_has_none_made() {
        let mut vm = Vm::new(Model::new(1 << 12, 0)).unwrap();
        vm.set_native_stack(usize::MAX);
        let cx = vm.scope();
        let text = cx.string("some more than eight").unwrap();
        let list = cx.array_of(&[cx.null(), text, cx.boolean(true)]).unwrap();
        for (most, fits) in [(0, false), (7, false), (8, true)] {
            assert_eq!(Texts::of(&cx, list, 3, most).unwrap().is_some(), fits, "{most} bytes at most");
        }
        let object = cx.array_of(&[text, list]).unwrap();
        assert!(Texts::of(&cx, object, 2, Texts::MOST).unwrap().is_none(), "an object's text is its program's business");
    }
}
