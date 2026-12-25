//! Where one text is in another. A single unit is looked for a block at a time. A longer text is looked for by its first
//! unit, as long as that wastes little; then by the Two-Way algorithm (Crochemore and Perrin, "Two-way
//! string-matching", J. ACM 38, 1991), whose work is linear in the length whatever the texts are.
use super::text::{each, work, Lent, Unit};
use sg_vm::{Halt, Scope, Store};

type Found = Result<Option<usize>, Halt>;

/// The first place at or after `from` where `needle` is.
pub(crate) fn first<S: Store>(cx: &Scope<'_, S>, text: Lent, needle: Lent, from: usize) -> Found {
    if from > text.len() || needle.len() > text.len() - from {
        return Ok(None);
    }
    if needle.len() == 0 {
        return Ok(Some(from));
    }
    each!(text, t => each!(needle, n => forward(cx, t, n, from)))
}

/// The last place at or before `from` where `needle` is.
pub(crate) fn last<S: Store>(cx: &Scope<'_, S>, text: Lent, needle: Lent, from: usize) -> Found {
    if needle.len() > text.len() {
        return Ok(None);
    }
    let from = from.min(text.len() - needle.len());
    if needle.len() == 0 {
        return Ok(Some(from));
    }
    each!(text, t => each!(needle, n => backward(cx, t, n, from)))
}

/// Units looked at between two looks at the budget, and at one time.
const BLOCK: usize = 4096;
const LANE: usize = 32;

/// Whether `lane` has `unit`. It never leaves early, so that the compiler can compare many at once.
fn has<T: Unit>(lane: &[T], unit: T) -> bool {
    lane.iter().fold(false, |any, u| any | (*u == unit))
}

fn first_unit<S: Store, T: Unit>(cx: &Scope<'_, S>, text: &[T], unit: T) -> Found {
    for (b, block) in text.chunks(BLOCK).enumerate() {
        for (l, lane) in block.chunks(LANE).enumerate() {
            if has(lane, unit) {
                cx.charge(work(l * LANE))?;
                return Ok(lane.iter().position(|u| *u == unit).map(|i| b * BLOCK + l * LANE + i));
            }
        }
        cx.charge(work(block.len()))?;
    }
    Ok(None)
}

fn last_unit<S: Store, T: Unit>(cx: &Scope<'_, S>, text: &[T], unit: T) -> Found {
    let mut end = text.len();
    for block in text.rchunks(BLOCK) {
        for (l, lane) in block.rchunks(LANE).enumerate() {
            end -= lane.len();
            if has(lane, unit) {
                cx.charge(work(l * LANE))?;
                return Ok(lane.iter().rposition(|u| *u == unit).map(|i| end + i));
            }
        }
        cx.charge(work(block.len()))?;
    }
    Ok(None)
}

/// How many units `needle` and `text` have in common from their start.
fn common<T: Unit, N: Unit>(text: &[T], needle: &[N]) -> usize {
    needle.iter().zip(text).take_while(|(n, t)| n.unit() == t.unit()).count()
}

/// Whether units compared in vain are too many for the distance they moved the search.
fn wasteful(compared: usize, moved: usize) -> bool {
    compared > 64 + 2 * moved
}

/// `needle` has a unit, and `text` room for it at `from`.
fn forward<S: Store, T: Unit, N: Unit>(cx: &Scope<'_, S>, text: &[T], needle: &[N], from: usize) -> Found {
    let Some(head) = T::of(needle[0].unit()) else { return Ok(None) };
    let end = text.len() - needle.len() + 1;
    let (mut at, mut compared) = (from, 0);
    while at < end {
        let Some(moved) = first_unit(cx, &text[at..end], head)? else { return Ok(None) };
        at += moved;
        let same = common(&text[at..], needle);
        cx.charge(work(same))?;
        if same == needle.len() {
            return Ok(Some(at));
        }
        compared += same;
        at += 1;
        if wasteful(compared, at - from) {
            return Ok(two_way(cx, &Forward(&text[at..]), &Forward(needle))?.map(|found| at + found));
        }
    }
    Ok(None)
}

/// As [`forward`], from `from` down.
fn backward<S: Store, T: Unit, N: Unit>(cx: &Scope<'_, S>, text: &[T], needle: &[N], from: usize) -> Found {
    let Some(head) = T::of(needle[0].unit()) else { return Ok(None) };
    let (mut end, mut compared) = (from + 1, 0);
    while let Some(at) = last_unit(cx, &text[..end], head)? {
        let same = common(&text[at..], needle);
        cx.charge(work(same))?;
        if same == needle.len() {
            return Ok(Some(at));
        }
        compared += same;
        end = at;
        if end > 0 && wasteful(compared, from + 1 - end) {
            // Both read from their ends: the first match is then the last.
            let text = &text[..end - 1 + needle.len()];
            return Ok(two_way(cx, &Backward(text), &Backward(needle))?.map(|found| text.len() - needle.len() - found));
        }
    }
    Ok(None)
}

/// A text in the order it is searched.
trait Read {
    fn len(&self) -> usize;
    fn at(&self, i: usize) -> u16;
}

struct Forward<'a, T>(&'a [T]);
struct Backward<'a, T>(&'a [T]);

impl<T: Unit> Read for Forward<'_, T> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn at(&self, i: usize) -> u16 {
        self.0[i].unit()
    }
}

impl<T: Unit> Read for Backward<'_, T> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn at(&self, i: usize) -> u16 {
        self.0[self.0.len() - 1 - i].unit()
    }
}

/// Where `needle`'s greatest suffix starts, in the order of the units or in the opposite one, and that suffix's
/// period.
fn greatest_suffix<S: Store>(cx: &Scope<'_, S>, needle: &impl Read, opposite: bool) -> Result<(usize, usize), Halt> {
    // The greatest so far starts at `best`; the one at `other` agrees with it for `same` units.
    let (mut best, mut other, mut same, mut period) = (0, 1, 0, 1);
    while other + same < needle.len() {
        if (other + same) % BLOCK == 0 {
            cx.charge(work(BLOCK))?;
        }
        let (a, b) = (needle.at(other + same), needle.at(best + same));
        if a == b {
            same += 1;
            if same == period {
                other += same;
                same = 0;
            }
        } else if (a < b) != opposite {
            other += same + 1;
            same = 0;
            period = other - best;
        } else {
            best = other;
            other += 1;
            same = 0;
            period = 1;
        }
    }
    Ok((best, period))
}

/// The first match. The needle is cut where the later of the two greatest suffixes starts: the part after the cut is
/// compared first, left to right, and a difference there moves the needle past it.
fn two_way<S: Store>(cx: &Scope<'_, S>, text: &impl Read, needle: &impl Read) -> Found {
    let n = needle.len();
    let (one, other) = (greatest_suffix(cx, needle, false)?, greatest_suffix(cx, needle, true)?);
    let (cut, period) = if one.0 > other.0 { one } else { other };
    // Whether that period is the whole needle's. Then a needle moved by it is known to agree with what it still covers.
    let periodic = (0..cut).all(|i| needle.at(i) == needle.at(i + period));
    let (shift, kept) = if periodic { (period, n - period) } else { (cut.max(n - cut) + 1, 0) };
    let (mut at, mut known, mut compared) = (0, 0, 0);
    while at + n <= text.len() {
        let start = cut.max(known);
        match (start..n).find(|&i| needle.at(i) != text.at(at + i)) {
            Some(i) => {
                compared += i - start + 1;
                at += i - cut + 1;
                known = 0;
            }
            None => {
                if (known..cut).rev().all(|i| needle.at(i) == text.at(at + i)) {
                    cx.charge(work(compared + n))?;
                    return Ok(Some(at));
                }
                compared += n - known;
                at += shift;
                known = kept;
            }
        }
        if compared >= BLOCK {
            cx.charge(work(compared))?;
            compared = 0;
        }
    }
    Ok(None)
}
