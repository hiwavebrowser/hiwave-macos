// Copyright (c) 2001, 2002, 2003, 2004, 2005, 2006, 2007, 2008, 2009, 2010,
// 2011, 2012, 2013, 2014, 2015, 2016, 2017, 2018 Python Software Foundation;
// All Rights Reserved
//
// This file is a Rust translation, made in 2026, of V8 14.8's `third_party/v8/builtins/array-sort.tq`, itself from
// CPython's `Objects/listobject.c`, with insertion alone below eight elements. The Python Software Foundation licence
// it is under is reproduced in THIRD_PARTY_NOTICES.md.

//! The order `Array.prototype.sort` compares in.
//!
//! A program can see it: a comparator may count its calls, and one that does not hold to an order (one that answers
//! `true` or `false`, as old pages do) gets a result that depends on which pairs were asked. So this is V8's merge
//! sort (`third_party/v8/builtins/array-sort.tq`, itself CPython's), step for step: runs found in the input and
//! made longer by binary insertion, merged in the same order, with the same galloping. The engine's tests hold it
//! against the pinned Chrome by the calls each sort makes.

/// A run wins this many times in a row before the merge starts to gallop.
const MIN_GALLOP: usize = 7;

/// Below this length there is only the insertion.
const SHORT: usize = 8;

/// Whether the first sorts before the second (`order < 0`): all the sort asks.
type Before<'c, E> = dyn FnMut(u32, u32) -> Result<bool, E> + 'c;

struct Sorter<'c, 'f, E> {
    a: &'c mut [u32],
    before: &'c mut Before<'f, E>,
    /// The runs still to merge: where each starts and how long it is.
    runs: Vec<(usize, usize)>,
    min_gallop: usize,
}

/// Sorts `a`, stably, asking `before` exactly as V8 asks the comparator of `sort`.
pub(crate) fn sort<E>(a: &mut [u32], before: &mut Before<'_, E>) -> Result<(), E> {
    let length = a.len();
    // The shortest are inserted one by one, with no look for a run first: Chrome 148 asks for [3, 2, 1] the pairs
    // (2, 3), (1, 3), (1, 2), and from eight elements up starts with the run.
    if (2..SHORT).contains(&length) {
        return Sorter { a, before, runs: Vec::new(), min_gallop: MIN_GALLOP }.binary_insertion(0, 0, length);
    }
    sort_by_runs(a, before)
}

/// As [`sort`], starting with the run at any length, as Chrome 148 asks the comparator of `toSorted`: for [3, 2, 1]
/// the pairs (2, 3), (1, 2).
pub(crate) fn sort_by_runs<E>(a: &mut [u32], before: &mut Before<'_, E>) -> Result<(), E> {
    let length = a.len();
    if length < 2 {
        return Ok(());
    }
    let mut sorter = Sorter { a, before, runs: Vec::new(), min_gallop: MIN_GALLOP };
    let (mut low, mut remaining) = (0, length);
    let min_run = min_run_length(length);
    while remaining != 0 {
        let mut run = sorter.count_and_make_run(low, low + remaining)?;
        if run < min_run {
            let forced = min_run.min(remaining);
            sorter.binary_insertion(low, low + run, low + forced)?;
            run = forced;
        }
        sorter.runs.push((low, run));
        sorter.merge_collapse()?;
        low += run;
        remaining -= run;
    }
    sorter.merge_force_collapse()
}

/// The whole length below 64; above, a length that leaves a number of runs at or just under a power of two.
fn min_run_length(mut n: usize) -> usize {
    let mut r = 0;
    while n >= 64 {
        r |= n & 1;
        n >>= 1;
    }
    n + r
}

/// Where `key` goes in the sorted `array[base..base + length]`, before any that equal it; the search starts at
/// `hint` and doubles its step.
fn gallop_left<E>(before: &mut Before<'_, E>, array: &[u32], key: u32, base: usize, length: usize, hint: usize) -> Result<usize, E> {
    let at = |offset: isize| array[(base as isize + offset) as usize];
    let hint = hint as isize;
    let (mut last, mut offset): (isize, isize) = (0, 1);
    if before(at(hint), key)? {
        let max = length as isize - hint;
        while offset < max {
            if !before(at(hint + offset), key)? {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        last += hint;
        offset += hint;
    } else {
        let max = hint + 1;
        while offset < max {
            if before(at(hint - offset), key)? {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        (last, offset) = (hint - offset, hint - last);
    }
    last += 1;
    while last < offset {
        let middle = last + ((offset - last) >> 1);
        if before(at(middle), key)? {
            last = middle + 1;
        } else {
            offset = middle;
        }
    }
    Ok(offset as usize)
}

/// As [`gallop_left`], after any that equal `key`.
fn gallop_right<E>(before: &mut Before<'_, E>, array: &[u32], key: u32, base: usize, length: usize, hint: usize) -> Result<usize, E> {
    let at = |offset: isize| array[(base as isize + offset) as usize];
    let hint = hint as isize;
    let (mut last, mut offset): (isize, isize) = (0, 1);
    if before(key, at(hint))? {
        let max = hint + 1;
        while offset < max {
            if !before(key, at(hint - offset))? {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        (last, offset) = (hint - offset, hint - last);
    } else {
        let max = length as isize - hint;
        while offset < max {
            if before(key, at(hint + offset))? {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        last += hint;
        offset += hint;
    }
    last += 1;
    while last < offset {
        let middle = last + ((offset - last) >> 1);
        if before(key, at(middle))? {
            offset = middle;
        } else {
            last = middle + 1;
        }
    }
    Ok(offset as usize)
}

impl<E> Sorter<'_, '_, E> {
    /// The length of the run that starts at `low`, turned round if it went down.
    fn count_and_make_run(&mut self, low: usize, high: usize) -> Result<usize, E> {
        let second = low + 1;
        if second == high {
            return Ok(1);
        }
        let mut length = 2;
        let descending = (self.before)(self.a[second], self.a[second - 1])?;
        let mut previous = self.a[second];
        for index in second + 1..high {
            let current = self.a[index];
            if (self.before)(current, previous)? != descending {
                break;
            }
            previous = current;
            length += 1;
        }
        if descending {
            self.a[low..low + length].reverse();
        }
        Ok(length)
    }

    /// Sorts `low..high`, of which `low..start` is sorted already.
    fn binary_insertion(&mut self, low: usize, start: usize, high: usize) -> Result<(), E> {
        let first = if low == start { start + 1 } else { start };
        for start in first..high {
            let (mut left, mut right) = (low, start);
            let pivot = self.a[right];
            while left < right {
                let middle = left + ((right - left) >> 1);
                if (self.before)(pivot, self.a[middle])? {
                    right = middle;
                } else {
                    left = middle + 1;
                }
            }
            self.a.copy_within(left..start, left + 1);
            self.a[left] = pivot;
        }
        Ok(())
    }

    /// Whether the run before the two that end at `n` is longer than both together.
    fn settled(&self, n: usize) -> bool {
        n < 2 || self.runs[n - 2].1 > self.runs[n - 1].1 + self.runs[n].1
    }

    fn merge_collapse(&mut self) -> Result<(), E> {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if !self.settled(n + 1) || !self.settled(n) {
                if self.runs[n - 1].1 < self.runs[n + 1].1 {
                    n -= 1;
                }
                self.merge_at(n)?;
            } else if self.runs[n].1 <= self.runs[n + 1].1 {
                self.merge_at(n)?;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn merge_force_collapse(&mut self) -> Result<(), E> {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            if n > 0 && self.runs[n - 1].1 < self.runs[n + 1].1 {
                n -= 1;
            }
            self.merge_at(n)?;
        }
        Ok(())
    }

    /// Merges runs `i` and `i + 1`.
    fn merge_at(&mut self, i: usize) -> Result<(), E> {
        let (mut base_a, mut length_a) = self.runs[i];
        let (base_b, mut length_b) = self.runs[i + 1];
        self.runs[i].1 = length_a + length_b;
        if i + 3 == self.runs.len() {
            self.runs[i + 1] = self.runs[i + 2];
        }
        self.runs.pop();
        // What of the first run is before all of the second stays where it is, and so does what of the second is
        // after all of the first.
        let k = gallop_right(self.before, self.a, self.a[base_b], base_a, length_a, 0)?;
        base_a += k;
        length_a -= k;
        if length_a == 0 {
            return Ok(());
        }
        length_b = gallop_left(self.before, self.a, self.a[base_a + length_a - 1], base_b, length_b, length_b - 1)?;
        if length_b == 0 {
            return Ok(());
        }
        if length_a <= length_b {
            self.merge_low(base_a, length_a, base_b, length_b)
        } else {
            self.merge_high(base_a, length_a, base_b, length_b)
        }
    }

    /// Merges from the front, with the first run set aside. A comparator that holds to no order can empty a run
    /// early; every count is checked for that, as in V8.
    fn merge_low(&mut self, base_a: usize, mut length_a: usize, base_b: usize, mut length_b: usize) -> Result<(), E> {
        let temp: Vec<u32> = self.a[base_a..base_a + length_a].to_vec();
        let (mut dest, mut in_temp, mut in_b) = (base_a, 0, base_b);
        self.a[dest] = self.a[in_b];
        dest += 1;
        in_b += 1;
        // Whether the first run has one left, which goes after all of the second.
        let last_of_a = 'merge: {
            length_b -= 1;
            if length_b == 0 {
                break 'merge false;
            }
            if length_a == 1 {
                break 'merge true;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0, 0);
                loop {
                    if (self.before)(self.a[in_b], temp[in_temp])? {
                        self.a[dest] = self.a[in_b];
                        dest += 1;
                        in_b += 1;
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 0 {
                            break 'merge false;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    } else {
                        self.a[dest] = temp[in_temp];
                        dest += 1;
                        in_temp += 1;
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 1 {
                            break 'merge true;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = (min_gallop - 1).max(1);
                    self.min_gallop = min_gallop;
                    wins_a = gallop_right(self.before, &temp, self.a[in_b], in_temp, length_a, 0)?;
                    if wins_a > 0 {
                        self.a[dest..dest + wins_a].copy_from_slice(&temp[in_temp..in_temp + wins_a]);
                        dest += wins_a;
                        in_temp += wins_a;
                        length_a -= wins_a;
                        if length_a == 1 {
                            break 'merge true;
                        }
                        if length_a == 0 {
                            break 'merge false;
                        }
                    }
                    self.a[dest] = self.a[in_b];
                    dest += 1;
                    in_b += 1;
                    length_b -= 1;
                    if length_b == 0 {
                        break 'merge false;
                    }
                    wins_b = gallop_left(self.before, self.a, temp[in_temp], in_b, length_b, 0)?;
                    if wins_b > 0 {
                        self.a.copy_within(in_b..in_b + wins_b, dest);
                        dest += wins_b;
                        in_b += wins_b;
                        length_b -= wins_b;
                        if length_b == 0 {
                            break 'merge false;
                        }
                    }
                    self.a[dest] = temp[in_temp];
                    dest += 1;
                    in_temp += 1;
                    length_a -= 1;
                    if length_a == 1 {
                        break 'merge true;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        if last_of_a {
            self.a.copy_within(in_b..in_b + length_b, dest);
            self.a[dest + length_b] = temp[in_temp];
        } else if length_a > 0 {
            self.a[dest..dest + length_a].copy_from_slice(&temp[in_temp..in_temp + length_a]);
        }
        Ok(())
    }

    /// Merges from the back, with the second run set aside.
    fn merge_high(&mut self, base_a: usize, mut length_a: usize, base_b: usize, mut length_b: usize) -> Result<(), E> {
        let temp: Vec<u32> = self.a[base_b..base_b + length_b].to_vec();
        // One past what is still to fill or to take: a cursor never goes below zero this way.
        let (mut dest, mut in_temp, mut in_a) = (base_b + length_b, length_b, base_a + length_a);
        dest -= 1;
        in_a -= 1;
        self.a[dest] = self.a[in_a];
        // Whether the second run has one left, which goes before all of the first.
        let first_of_b = 'merge: {
            length_a -= 1;
            if length_a == 0 {
                break 'merge false;
            }
            if length_b == 1 {
                break 'merge true;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0, 0);
                loop {
                    if (self.before)(temp[in_temp - 1], self.a[in_a - 1])? {
                        dest -= 1;
                        in_a -= 1;
                        self.a[dest] = self.a[in_a];
                        wins_a += 1;
                        length_a -= 1;
                        wins_b = 0;
                        if length_a == 0 {
                            break 'merge false;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    } else {
                        dest -= 1;
                        in_temp -= 1;
                        self.a[dest] = temp[in_temp];
                        wins_b += 1;
                        length_b -= 1;
                        wins_a = 0;
                        if length_b == 1 {
                            break 'merge true;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = (min_gallop - 1).max(1);
                    self.min_gallop = min_gallop;
                    let k = gallop_right(self.before, self.a, temp[in_temp - 1], base_a, length_a, length_a - 1)?;
                    wins_a = length_a - k;
                    if wins_a > 0 {
                        dest -= wins_a;
                        in_a -= wins_a;
                        self.a.copy_within(in_a..in_a + wins_a, dest);
                        length_a -= wins_a;
                        if length_a == 0 {
                            break 'merge false;
                        }
                    }
                    dest -= 1;
                    in_temp -= 1;
                    self.a[dest] = temp[in_temp];
                    length_b -= 1;
                    if length_b == 1 {
                        break 'merge true;
                    }
                    let k = gallop_left(self.before, &temp, self.a[in_a - 1], 0, length_b, length_b - 1)?;
                    wins_b = length_b - k;
                    if wins_b > 0 {
                        dest -= wins_b;
                        in_temp -= wins_b;
                        self.a[dest..dest + wins_b].copy_from_slice(&temp[in_temp..in_temp + wins_b]);
                        length_b -= wins_b;
                        if length_b == 1 {
                            break 'merge true;
                        }
                        if length_b == 0 {
                            break 'merge false;
                        }
                    }
                    dest -= 1;
                    in_a -= 1;
                    self.a[dest] = self.a[in_a];
                    length_a -= 1;
                    if length_a == 0 {
                        break 'merge false;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        if first_of_b {
            dest -= length_a;
            in_a -= length_a;
            self.a.copy_within(in_a..in_a + length_a, dest);
            self.a[dest - 1] = temp[in_temp - 1];
        } else if length_b > 0 {
            self.a[dest - length_b..dest].copy_from_slice(&temp[..length_b]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{sort, sort_by_runs};

    /// A comparator that holds to no order must leave every element in place once, and never reach outside.
    #[test]
    fn any_answers_leave_a_permutation() {
        let mut seed: u64 = 1;
        let mut next = move |n: u64| {
            seed = seed * 16807 % 2_147_483_647;
            seed % n
        };
        for length in (0..400).chain([1000, 2049, 5000]) {
            for case in 0..12 {
                let kind = case % 6;
                let mut a: Vec<u32> = (0..length).collect();
                let keys: Vec<u64> = (0..length).map(|i| if kind == 4 { u64::from(i) } else { next(u64::from(length).max(1)) }).collect();
                let mut before = |x: u32, y: u32| -> Result<bool, ()> {
                    Ok(match kind {
                        0 | 4 => keys[x as usize] < keys[y as usize],
                        1 => keys[x as usize] > keys[y as usize],
                        2 => true,
                        3 => false,
                        _ => next(2) == 0,
                    })
                };
                let done = if case < 6 { sort(&mut a, &mut before) } else { sort_by_runs(&mut a, &mut before) };
                done.unwrap();
                if kind == 0 || kind == 4 {
                    assert!(a.windows(2).all(|w| (keys[w[0] as usize], w[0]) <= (keys[w[1] as usize], w[1])), "sorted and stable, length {length}");
                }
                a.sort_unstable();
                assert!(a.iter().copied().eq(0..length), "length {length} kind {kind}");
            }
        }
    }
}
