//! Classical backtracking execution engine

use crate::api::{Match, Stopped};
use crate::bytesearch;
use crate::cursor;
use crate::cursor::{Backward, Direction, Forward};
use crate::exec;
#[cfg(feature = "utf16")]
use crate::firstunit::FirstUnit;
use crate::indexing::{AsciiInput, ElementType, InputIndexer, Utf8Input};
use crate::insn::StartPredicate;
use crate::insn::{CompiledRegex, Insn, LoopFields};
use crate::matchers;
use crate::matchers::CharProperties;
#[cfg(feature = "utf16")]
use crate::position::IndexPosition;
use crate::position::PositionType;
use crate::scm;
use crate::scm::SingleCharMatcher;
use crate::types::{CaptureGroupID, GroupData, IP, LoopData, LoopID, MAX_CAPTURE_GROUPS};
use crate::util::DebugCheckIndex;
#[cfg(not(feature = "std"))]
use alloc::vec::Vec;
use core::ops::Range;

/// What to put back when an attempt fails.
/// HIWAVE PATCH (regex-memory): 16 bytes with an `IndexPosition` (upstream: 40). Indices of instructions are 32 bits, a
/// loop is named by its number, and the way out of a greedy loop and the state before it are one entry.
#[derive(Clone, Debug)]
enum BacktrackInsn<Position: PositionType> {
    /// Nothing more to backtrack.
    /// This "backstops" our stack, and the part of it a lookaround uses.
    Exhausted,

    /// Restore the IP and position.
    SetPosition { ip: u32, pos: Position },

    SetLoopData {
        id: LoopID,
        data: LoopData<Position>,
    },

    SetCaptureGroup {
        id: CaptureGroupID,
        data: GroupData<Position>,
    },

    /// Leave a greedy loop at `pos` instead of the turn that began there. `data` is its state before that turn.
    ExitGreedyLoop {
        id: LoopID,
        pos: Position,
        data: LoopData<Position>,
    },

    EnterNonGreedyLoop {
        id: LoopID,
        // The input position of the loop before entering it.
        // This is used to set up backtracking that restores this position.
        orig_pos: Position,
        data: LoopData<Position>,
    },

    GreedyLoop1Char {
        continuation: u32,
        min: Position,
        max: Position,
    },

    NonGreedyLoop1Char {
        continuation: u32,
        min: Position,
        max: Position,
    },
}

#[cfg(feature = "utf16")]
const _: () = assert!(core::mem::size_of::<BacktrackInsn<IndexPosition<'static>>>() == 16);

#[derive(Debug, Default)]
struct State<Position: PositionType> {
    loops: Vec<LoopData<Position>>,
    groups: Vec<GroupData<Position>>,
}

/// HIWAVE PATCH (regex-memory): what a match works in, kept from one to the next so that a short one allocates
/// nothing. After a match it holds the captures.
#[cfg(feature = "utf16")]
#[derive(Debug)]
pub struct Memory {
    bts: Vec<BacktrackInsn<IndexPosition<'static>>>,
    s: State<IndexPosition<'static>>,
    limit: usize,
}

#[cfg(feature = "utf16")]
impl Default for Memory {
    fn default() -> Self {
        Self::with_limit(Self::LIMIT)
    }
}

#[cfg(feature = "utf16")]
impl Memory {
    /// The most bytes the way back of one match takes.
    pub const LIMIT: usize = 512 << 20;
    /// What is kept for the next match.
    const KEPT: usize = 1 << 20;

    /// A match that needs more than `limit` bytes to remember its way back ends with `Stopped::OutOfMemory`.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            bts: Vec::new(),
            s: State { loops: Vec::new(), groups: Vec::new() },
            limit,
        }
    }

    /// The limit of the next match.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// The bytes it holds now.
    pub fn held(&self) -> usize {
        self.bts.capacity() * core::mem::size_of::<BacktrackInsn<IndexPosition<'static>>>()
            + self.s.loops.capacity() * core::mem::size_of::<LoopData<IndexPosition<'static>>>()
            + self.s.groups.capacity() * core::mem::size_of::<GroupData<IndexPosition<'static>>>()
    }

    /// The captures of the last match, if it was one: the first group first, None for a group that took no part.
    pub fn captures(&self) -> impl ExactSizeIterator<Item = Option<Range<usize>>> + '_ {
        let start = IndexPosition::new(0);
        self.s.groups.iter().map(move |group| group.as_range().map(|r| r.start - start..r.end - start))
    }
}

/// HIWAVE PATCH (regex-steps): steps between two calls of the caller's `poll`. A step is a backtrack or a
/// loop turn, or [`UNITS_PER_STEP`] characters of a single-character run or a backreference.
#[cfg(feature = "utf16")]
const POLL_EVERY: usize = 4096;
const UNITS_PER_STEP: usize = 32;

/// HIWAVE PATCH (regex-steps): answers true when the match should end now.
#[derive(Clone, Copy)]
struct Poll<'a>(&'a dyn Fn() -> bool);

impl core::fmt::Debug for Poll<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Poll")
    }
}

#[derive(Debug)]
pub(crate) struct MatchAttempter<'a, Input: InputIndexer> {
    re: &'a CompiledRegex,
    bts: Vec<BacktrackInsn<Input::Position>>,
    s: State<Input::Position>,
    /// HIWAVE PATCH (regex-steps): steps left before the next poll.
    steps: usize,
    poll: Option<Poll<'a>>,
    /// Why the match ended early: every attempt from here on fails at once, and that is not "no match".
    stopped: Option<Stopped>,
    /// HIWAVE PATCH (regex-memory): the most entries `bts` may hold; None in upstream's entry points.
    limit: Option<usize>,
}

impl<'a, Input: InputIndexer> MatchAttempter<'a, Input> {
    pub(crate) fn new(re: &'a CompiledRegex, entry: Input::Position) -> Self {
        Self {
            re,
            bts: vec![BacktrackInsn::Exhausted],
            s: State {
                loops: vec![LoopData::new(entry); re.loops.len()],
                groups: vec![GroupData::new(); re.groups as usize],
            },
            steps: usize::MAX,
            poll: None,
            stopped: None,
            limit: None,
        }
    }

    /// HIWAVE PATCH (regex-steps): counts `n` steps; false when the match should end.
    #[inline(always)]
    fn step(&mut self, n: usize) -> bool {
        if self.steps > n {
            self.steps -= n;
            true
        } else {
            self.poll_now()
        }
    }

    #[cold]
    #[inline(never)]
    fn poll_now(&mut self) -> bool {
        match self.poll {
            _ if self.stopped.is_some() => return false,
            #[cfg(feature = "utf16")]
            Some(Poll(poll)) => {
                self.steps = POLL_EVERY;
                if poll() {
                    self.stop(Stopped::Interrupted);
                }
            }
            _ => self.steps = usize::MAX,
        }
        self.stopped.is_none()
    }

    /// HIWAVE PATCH (regex-first-unit): the first place from `at` on where a match can start. What is passed over counts
    /// as a run of single characters does, so a long scan is asked whether to end as often as one.
    #[cfg(feature = "utf16")]
    fn next_start(&mut self, units: &[u16], mut at: usize) -> Option<usize> {
        while at < units.len() {
            let to = units.len().min(at + POLL_EVERY * UNITS_PER_STEP);
            let found = self.re.first_unit.find_in(units, at, to);
            let passed = found.unwrap_or(to) - at;
            if !self.step(passed / UNITS_PER_STEP) || found.is_some() {
                return found.filter(|_| self.stopped.is_none());
            }
            at = to;
        }
        None
    }

    #[cfg(feature = "utf16")]
    fn stop(&mut self, why: Stopped) {
        self.stopped = Some(why);
        // The next step asks, and is told so.
        self.steps = 0;
    }

    /// HIWAVE PATCH (regex-memory): without room the entry is dropped and the match has stopped; what it finds until
    /// its next step does not count.
    #[inline(always)]
    fn push_backtrack(&mut self, bt: BacktrackInsn<Input::Position>) {
        if self.bts.len() < self.bts.capacity() || self.grow() {
            self.bts.push(bt)
        }
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self) -> bool {
        let len = self.bts.len();
        let more = len.max(32);
        match self.limit {
            None => self.bts.reserve(more),
            #[cfg(feature = "utf16")]
            Some(limit) => {
                let more = more.min(limit.saturating_sub(len));
                if more == 0 || self.bts.try_reserve_exact(more).is_err() {
                    self.stop(Stopped::OutOfMemory);
                    return false;
                }
            }
            #[cfg(not(feature = "utf16"))]
            Some(_) => return false,
        }
        true
    }

    #[inline(always)]
    fn pop_backtrack(&mut self) {
        // Note we never pop the last instruction so this will never be empty.
        debug_assert!(!self.bts.is_empty());
        if cfg!(feature = "prohibit-unsafe") {
            self.bts.pop();
        } else {
            unsafe { self.bts.set_len(self.bts.len() - 1) }
        }
    }

    /// HIWAVE PATCH (regex-nested-loops): `entering` when no turn was made yet. What is remembered is then the state
    /// before the loop, which is that of an earlier turn of a loop around this one, and a way back may lead there.
    fn run_loop(
        &mut self,
        loop_fields: &'a LoopFields,
        pos: Input::Position,
        ip: IP,
        entering: bool,
    ) -> Option<IP> {
        let id = loop_fields.loop_id;
        let loop_data = self.s.loops[id as usize];
        let iteration = if entering { 0 } else { loop_data.iters };
        // The state in the next turn. There is one only below `max_iters`, so the count fits.
        let next = LoopData {
            iters: iteration.wrapping_add(1),
            entry: pos,
        };

        let do_taken = iteration < loop_fields.max_iters;
        let do_not_taken = iteration >= loop_fields.min_iters;

        let loop_taken_ip = ip + 1;
        let loop_not_taken_ip = loop_fields.exit as IP;

        // If we have looped more than the minimum number of iterations, reject empty
        // matches. ES6 21.2.2.5.1 Note 4: "once the minimum number of
        // repetitions has been satisfied, any more expansions of Atom that match the
        // empty character sequence are not considered for further repetitions."
        if iteration > loop_fields.min_iters && loop_data.entry == pos {
            return None;
        }

        match (do_taken, do_not_taken) {
            (false, false) => {
                // No arms viable.
                None
            }
            (false, true) => {
                // Only skipping is viable.
                Some(loop_not_taken_ip)
            }
            (true, false) => {
                // Only entering is viable.
                self.push_backtrack(BacktrackInsn::SetLoopData { id, data: loop_data });
                self.s.loops[id as usize] = next;
                Some(loop_taken_ip)
            }
            (true, true) if !loop_fields.greedy => {
                // Both arms are viable; backtrack into the loop.
                if entering {
                    self.push_backtrack(BacktrackInsn::SetLoopData { id, data: loop_data });
                }
                let data = LoopData {
                    iters: iteration,
                    entry: pos,
                };
                self.push_backtrack(BacktrackInsn::EnterNonGreedyLoop {
                    id,
                    orig_pos: loop_data.entry,
                    data,
                });
                self.s.loops[id as usize] = data;
                Some(loop_not_taken_ip)
            }
            (true, true) => {
                debug_assert!(loop_fields.greedy, "Should be greedy");
                // Both arms are viable; backtrack out of the loop.
                self.push_backtrack(BacktrackInsn::ExitGreedyLoop {
                    id,
                    pos,
                    data: loop_data,
                });
                self.s.loops[id as usize] = next;
                Some(loop_taken_ip)
            }
        }
    }

    // Drive the loop up to \p max times.
    // \return the position (min, max), or None on failure.
    #[inline(always)]
    fn run_scm_loop_impl<Dir: Direction, Scm: SingleCharMatcher<Input, Dir>>(
        input: &Input,
        mut pos: Input::Position,
        min: usize,
        max: usize,
        dir: Dir,
        matcher: Scm,
    ) -> Option<(Input::Position, Input::Position)> {
        debug_assert!(min <= max, "min should be <= max");
        // Drive the iteration min times.
        // That tells us the min position.
        for _ in 0..min {
            if !matcher.matches(input, dir, &mut pos) {
                return None;
            }
        }
        let min_pos = pos;

        // Drive it up to the max.
        for _ in 0..(max - min) {
            let saved = pos;
            if !matcher.matches(input, dir, &mut pos) {
                pos = saved;
                break;
            }
        }
        let max_pos = pos;
        Some((min_pos, max_pos))
    }

    // Compute the maximum position from a starting position, up to a limit.
    // This is used for lazy computation in non-greedy loops.
    fn compute_max_pos<Dir: Direction, Scm: SingleCharMatcher<Input, Dir>>(
        input: &Input,
        mut pos: Input::Position,
        limit: usize,
        dir: Dir,
        matcher: Scm,
    ) -> Input::Position {
        for _ in 0..limit {
            let saved = pos;
            if !matcher.matches(input, dir, &mut pos) {
                pos = saved;
                break;
            }
        }
        pos
    }

    // Helper function to extract the duplicated match blocks that handle different instruction types
    // with different matcher functions. This significantly reduces code duplication and compile times.
    fn with_scm_loop_impl<Dir: Direction>(
        re: &CompiledRegex,
        input: &Input,
        pos: Input::Position,
        min: usize,
        max: usize,
        dir: Dir,
        ip: IP,
    ) -> Option<(Input::Position, Input::Position)> {
        match re.insns.iat(ip + 1) {
            &Insn::Char(c) => {
                let c = <<Input as InputIndexer>::Element as ElementType>::try_from(c)?;
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::Char { c })
            }
            &Insn::Bracket(idx) => {
                let bc = &re.brackets[idx];
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::Bracket { bc })
            }
            Insn::AsciiBracket(bitmap) => Self::run_scm_loop_impl(
                input,
                pos,
                min,
                max,
                dir,
                scm::MatchByteSet { bytes: bitmap },
            ),
            Insn::MatchAny => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchAny::new())
            }
            Insn::MatchAnyExceptLineTerminator => Self::run_scm_loop_impl(
                input,
                pos,
                min,
                max,
                dir,
                scm::MatchAnyExceptLineTerminator::new(),
            ),
            Insn::CharSet(chars) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::CharSet { chars })
            }
            &Insn::ByteSet2(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteArraySet(bytes))
            }
            &Insn::ByteSet3(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteArraySet(bytes))
            }
            &Insn::ByteSet4(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteArraySet(bytes))
            }
            Insn::ByteSeq1(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq2(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq3(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq4(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq5(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq6(bytes) => {
                Self::run_scm_loop_impl(input, pos, min, max, dir, scm::MatchByteSeq(bytes))
            }
            _ => {
                unreachable!("Missing SCM: {:?}", re.insns.iat(ip + 1));
            }
        }
    }

    // Helper function for compute_max_pos to avoid duplication
    fn with_scm_compute_max<Dir: Direction>(
        re: &CompiledRegex,
        input: &Input,
        pos: Input::Position,
        limit: usize,
        dir: Dir,
        ip: IP,
    ) -> Option<Input::Position> {
        let result = match re.insns.iat(ip + 1) {
            &Insn::Char(c) => {
                let c = <<Input as InputIndexer>::Element as ElementType>::try_from(c)?;
                Self::compute_max_pos(input, pos, limit, dir, scm::Char { c })
            }
            &Insn::Bracket(idx) => {
                let bc = &re.brackets[idx];
                Self::compute_max_pos(input, pos, limit, dir, scm::Bracket { bc })
            }
            Insn::AsciiBracket(bitmap) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteSet { bytes: bitmap })
            }
            Insn::MatchAny => Self::compute_max_pos(input, pos, limit, dir, scm::MatchAny::new()),
            Insn::MatchAnyExceptLineTerminator => Self::compute_max_pos(
                input,
                pos,
                limit,
                dir,
                scm::MatchAnyExceptLineTerminator::new(),
            ),
            Insn::CharSet(chars) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::CharSet { chars })
            }
            &Insn::ByteSet2(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteArraySet(bytes))
            }
            &Insn::ByteSet3(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteArraySet(bytes))
            }
            &Insn::ByteSet4(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteArraySet(bytes))
            }
            Insn::ByteSeq1(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq2(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq3(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq4(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq5(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteSeq(bytes))
            }
            Insn::ByteSeq6(bytes) => {
                Self::compute_max_pos(input, pos, limit, dir, scm::MatchByteSeq(bytes))
            }
            _ => {
                unreachable!("Missing SCM: {:?}", re.insns.iat(ip + 1));
            }
        };
        Some(result)
    }

    /// HIWAVE PATCH (regex-steps): counts a run that ended below its minimum, as the most characters it can have read.
    #[inline]
    fn short_run<Dir: Direction>(&mut self, input: &Input, pos: Input::Position, min: usize) -> Option<IP> {
        let left = if Dir::FORWARD { input.right_end() - pos } else { pos - input.left_end() };
        let read = min.min(left);
        if read >= UNITS_PER_STEP {
            // The caller backtracks, and its next step sees whether the match should end.
            self.step(read / UNITS_PER_STEP);
        }
        None
    }

    // Given that ip points at a loop whose body matches exactly one character, run
    // a "single character loop". The big idea here is that we don't need to save
    // our position every iteration: we know that our loop body matches a single
    // character so we can backtrack by matching a character backwards.
    // \return the next IP, or None if the loop failed.
    #[allow(clippy::too_many_arguments)]
    fn run_scm_loop<Dir: Direction>(
        &mut self,
        input: &Input,
        dir: Dir,
        pos: &mut Input::Position,
        min: usize,
        max: usize,
        ip: IP,
        greedy: bool,
    ) -> Option<IP> {
        // For non-greedy loops, we can avoid computing the maximum match eagerly.
        // We'll only compute it when we need to set up backtracking.
        let (min_pos, max_pos) = if greedy {
            // For greedy loops, compute both min and max positions
            match Self::with_scm_loop_impl(self.re, input, *pos, min, max, dir, ip) {
                Some(found) => found,
                None => return self.short_run::<Dir>(input, *pos, min),
            }
        } else {
            // For non-greedy loops, initially only compute the minimum position
            let Some((min_pos, _)) = Self::with_scm_loop_impl(self.re, input, *pos, min, min, dir, ip) else {
                return self.short_run::<Dir>(input, *pos, min);
            };

            // For non-greedy loops, we only compute the max position if we need to set up backtracking
            let max_pos = if min < max {
                // We need to compute the max for backtracking purposes
                Self::with_scm_compute_max(self.re, input, min_pos, max - min, dir, ip)?
            } else {
                min_pos
            };
            (min_pos, max_pos)
        };

        // HIWAVE PATCH (regex-steps): a long run is as much work as many short steps.
        let run = if Dir::FORWARD { max_pos - *pos } else { *pos - max_pos };
        if run >= UNITS_PER_STEP && !self.step(run / UNITS_PER_STEP) {
            return None;
        }

        debug_assert!(
            if Dir::FORWARD {
                min_pos <= max_pos
            } else {
                min_pos >= max_pos
            },
            "min should be <= (>=) max if cursor is tracking forwards (backwards)"
        );

        // Oh no where is the continuation? It's one past the loop body, which is one
        // past the loop. Strap in!
        let continuation = ip + 2;
        let continuation32 = continuation as u32;
        if min_pos != max_pos {
            // Backtracking is possible.
            let bti = if greedy {
                BacktrackInsn::GreedyLoop1Char {
                    continuation: continuation32,
                    min: min_pos,
                    max: max_pos,
                }
            } else {
                BacktrackInsn::NonGreedyLoop1Char {
                    continuation: continuation32,
                    min: min_pos,
                    max: max_pos,
                }
            };
            self.push_backtrack(bti);
        }

        // Start at the max (min) if greedy (nongreedy).
        *pos = if greedy { max_pos } else { min_pos };
        Some(continuation)
    }

    // Run a lookaround instruction, which is either forwards or backwards
    // (according to Direction). The half-open range
    // start_group..end_group is the range of contained capture groups.
    // \return whether we matched and negate was false, or did not match but negate
    // is true.
    fn run_lookaround<Dir: Direction>(
        &mut self,
        input: &Input,
        ip: IP,
        pos: Input::Position,
        start_group: CaptureGroupID,
        end_group: CaptureGroupID,
        negate: bool,
    ) -> bool {
        // Copy capture groups, because if the match fails (or if we are inverted)
        // we need to restore these.
        let range = (start_group as usize)..(end_group as usize);
        // TODO: consider retaining storage here?
        // Temporarily defeat backtracking.
        let saved_groups = self.s.groups.iat(range.clone()).to_vec();

        // Start with an "empty" backtrack stack: a part of the same one, above its own backstop.
        // HIWAVE PATCH (regex-memory): upstream took a new one each time.
        let base = self.bts.len();
        self.push_backtrack(BacktrackInsn::Exhausted);
        if self.stopped.is_some() {
            return false;
        }

        // Enter into the lookaround's instruction stream.
        let matched = self.try_at_pos(*input, ip, pos, Dir::new()).is_some();
        self.bts.truncate(base);

        // If we are a positive lookahead that successfully matched, retain the
        // capture groups (but we need to set up backtracking). Otherwise restore
        // them.
        if matched && !negate {
            for (idx, cg) in saved_groups.iter().enumerate() {
                debug_assert!(idx + (start_group as usize) < MAX_CAPTURE_GROUPS);
                self.push_backtrack(BacktrackInsn::SetCaptureGroup {
                    id: (idx as CaptureGroupID) + start_group,
                    data: *cg,
                });
            }
        } else {
            self.s.groups.splice(range, saved_groups);
        }
        // HIWAVE PATCH (regex-steps): an ended match is not a failed one, which `negate` would turn into a success.
        matched != negate && self.stopped.is_none()
    }

    /// The loop with this number, and where it begins.
    #[inline(always)]
    fn loop_fields(re: &CompiledRegex, id: LoopID) -> (IP, &LoopFields) {
        let ip = *re.loops.iat(id as usize) as IP;
        match re.insns.iat(ip) {
            Insn::EnterLoop(fields) => (ip, fields),
            _ => rs_unreachable!("a loop begins at its EnterLoop"),
        }
    }

    /// Attempt to backtrack.
    /// \return true if we backtracked, false if we exhaust the backtrack stack.
    fn try_backtrack<Dir: Direction>(
        &mut self,
        input: &Input,
        ip: &mut IP,
        pos: &mut Input::Position,
        _dir: Dir,
    ) -> bool {
        loop {
            // We always have a single Exhausted instruction backstopping our stack,
            // so we do not need to check for empty bts.
            debug_assert!(!self.bts.is_empty(), "Backtrack stack should not be empty");
            let bt = match self.bts.last_mut() {
                Some(bt) => bt,
                None => rs_unreachable!("BT stack should never be empty"),
            };
            match bt {
                BacktrackInsn::Exhausted => return false,

                BacktrackInsn::SetPosition {
                    ip: saved_ip,
                    pos: saved_pos,
                } => {
                    *ip = *saved_ip as IP;
                    *pos = *saved_pos;
                    self.pop_backtrack();
                    return true;
                }
                BacktrackInsn::SetLoopData { id, data } => {
                    *self.s.loops.mat(*id as usize) = *data;
                    self.pop_backtrack();
                }
                BacktrackInsn::ExitGreedyLoop {
                    id,
                    pos: exit_pos,
                    data,
                } => {
                    *self.s.loops.mat(*id as usize) = *data;
                    *pos = *exit_pos;
                    *ip = Self::loop_fields(self.re, *id).1.exit as IP;
                    self.pop_backtrack();
                    return true;
                }
                BacktrackInsn::SetCaptureGroup { id, data } => {
                    *self.s.groups.mat(*id as usize) = *data;
                    self.pop_backtrack();
                }

                &mut BacktrackInsn::EnterNonGreedyLoop { id, orig_pos, data } => {
                    *ip = Self::loop_fields(self.re, id).0 + 1;
                    *pos = data.entry;
                    // Need to restore the position should we backtrack out of the loop (#131).
                    // This is the state before the turn too, so nothing else is needed to undo it.
                    *bt = BacktrackInsn::SetLoopData {
                        id,
                        data: LoopData {
                            entry: orig_pos,
                            ..data
                        },
                    };
                    *self.s.loops.mat(id as usize) = LoopData {
                        iters: data.iters.wrapping_add(1),
                        entry: *pos,
                    };
                    return true;
                }

                BacktrackInsn::GreedyLoop1Char {
                    continuation,
                    min,
                    max,
                } => {
                    // The match failed at the max location.
                    debug_assert!(
                        if Dir::FORWARD { max >= min } else { max <= min },
                        "max should be >= min (or <= if tracking backwards)"
                    );
                    // If min is equal to max, there is no more backtracking to be done;
                    // otherwise move opposite the direction of the cursor.
                    if *max == *min {
                        // We have backtracked this loop as far as possible.
                        self.bts.pop();
                        continue;
                    }
                    let newmax = if Dir::FORWARD {
                        input.next_left_pos(*max)
                    } else {
                        input.next_right_pos(*max)
                    };
                    if let Some(newmax) = newmax {
                        *pos = newmax;
                        *max = newmax;
                    } else {
                        rs_unreachable!("Should always be able to advance since min != max")
                    }
                    *ip = *continuation as IP;
                    return true;
                }

                BacktrackInsn::NonGreedyLoop1Char {
                    continuation,
                    min,
                    max,
                } => {
                    // The match failed at the min location.
                    debug_assert!(
                        if Dir::FORWARD { max >= min } else { max <= min },
                        "max should be >= min (or <= if tracking backwards)"
                    );
                    if *max == *min {
                        // We have backtracked this loop as far as possible.
                        self.bts.pop();
                        continue;
                    }
                    // Move in the direction of the cursor.
                    let newmin = if Dir::FORWARD {
                        input.next_right_pos(*min)
                    } else {
                        input.next_left_pos(*min)
                    };
                    if let Some(newmin) = newmin {
                        *pos = newmin;
                        *min = newmin;
                    } else {
                        rs_unreachable!("Should always be able to advance since min != max")
                    }
                    *ip = *continuation as IP;
                    return true;
                }
            }
        }
    }

    /// Attempt to match at a given IP and position.
    fn try_at_pos<Dir: Direction>(
        &mut self,
        inp: Input,
        mut ip: IP,
        mut pos: Input::Position,
        dir: Dir,
    ) -> Option<Input::Position> {
        // The backstop of this attempt; below it is what a lookaround was entered with.
        debug_assert!(
            matches!(self.bts.last(), Some(BacktrackInsn::Exhausted)),
            "Should have only the exhausted backtrack insn"
        );
        let base = self.bts.len();
        // TODO: we are inconsistent about passing Input by reference or value.
        let input = &inp;
        let re = self.re;
        // These are not really loops, they are just labels that we effectively 'goto'
        // to.
        #[allow(clippy::never_loop)]
        'nextinsn: loop {
            'backtrack: loop {
                // Helper macro to either increment ip and go to the next insn, or backtrack.
                macro_rules! next_or_bt {
                    ($e:expr) => {
                        if $e {
                            ip += 1;
                            continue 'nextinsn;
                        } else {
                            break 'backtrack;
                        }
                    };
                }

                match re.insns.iat(ip) {
                    &Insn::Char(c) => {
                        let m = match <<Input as InputIndexer>::Element as ElementType>::try_from(c)
                        {
                            Some(c) => scm::Char { c }.matches(input, dir, &mut pos),
                            None => false,
                        };
                        next_or_bt!(m);
                    }

                    Insn::CharSet(chars) => {
                        let m = scm::CharSet { chars }.matches(input, dir, &mut pos);
                        next_or_bt!(m);
                    }

                    &Insn::ByteSet2(bytes) => {
                        next_or_bt!(scm::MatchByteArraySet(bytes).matches(input, dir, &mut pos))
                    }
                    &Insn::ByteSet3(bytes) => {
                        next_or_bt!(scm::MatchByteArraySet(bytes).matches(input, dir, &mut pos))
                    }
                    &Insn::ByteSet4(bytes) => {
                        next_or_bt!(scm::MatchByteArraySet(bytes).matches(input, dir, &mut pos))
                    }

                    Insn::ByteSeq1(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq2(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq3(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq4(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq5(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq6(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq7(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq8(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq9(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq10(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq11(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq12(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq13(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq14(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq15(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }
                    Insn::ByteSeq16(v) => {
                        next_or_bt!(cursor::try_match_lit(input, dir, &mut pos, v))
                    }

                    Insn::AsciiBracket(bitmap) => next_or_bt!(
                        scm::MatchByteSet { bytes: bitmap }.matches(input, dir, &mut pos)
                    ),

                    &Insn::Bracket(idx) => {
                        next_or_bt!(
                            scm::Bracket {
                                bc: &self.re.brackets[idx]
                            }
                            .matches(input, dir, &mut pos)
                        )
                    }

                    Insn::MatchAny => {
                        next_or_bt!(scm::MatchAny::new().matches(input, dir, &mut pos))
                    }

                    Insn::MatchAnyExceptLineTerminator => {
                        next_or_bt!(
                            scm::MatchAnyExceptLineTerminator::new().matches(input, dir, &mut pos)
                        )
                    }

                    &Insn::WordBoundary { invert } => {
                        // Copy the positions since these destructively move them.
                        let prev_wordchar = input
                            .peek_left(pos)
                            .is_some_and(Input::CharProps::is_word_char);
                        let curr_wordchar = input
                            .peek_right(pos)
                            .is_some_and(Input::CharProps::is_word_char);
                        let is_boundary = prev_wordchar != curr_wordchar;
                        next_or_bt!(is_boundary != invert)
                    }

                    &Insn::WordBoundaryUnicodeICase { invert } => {
                        let prev_wordchar = input
                            .peek_left(pos)
                            .is_some_and(Input::CharProps::is_word_char_unicode_icase);
                        let curr_wordchar = input
                            .peek_right(pos)
                            .is_some_and(Input::CharProps::is_word_char_unicode_icase);
                        let is_boundary = prev_wordchar != curr_wordchar;
                        next_or_bt!(is_boundary != invert)
                    }

                    Insn::StartOfLine { multiline } => {
                        let multiline = *multiline;
                        let matches = match input.peek_left(pos) {
                            None => true,
                            Some(c) if multiline && Input::CharProps::is_line_terminator(c) => true,
                            _ => false,
                        };
                        next_or_bt!(matches)
                    }
                    Insn::EndOfLine { multiline } => {
                        let multiline = *multiline;
                        let matches = match input.peek_right(pos) {
                            None => true, // we're at the right of the string
                            Some(c) if multiline && Input::CharProps::is_line_terminator(c) => true,
                            _ => false,
                        };
                        next_or_bt!(matches)
                    }

                    &Insn::Jump { target } => {
                        ip = target as usize;
                        continue 'nextinsn;
                    }

                    &Insn::BeginCaptureGroup(cg_idx) => {
                        let data = *self.s.groups.iat(cg_idx as usize);
                        self.push_backtrack(BacktrackInsn::SetCaptureGroup { id: cg_idx, data });
                        let cg = self.s.groups.mat(cg_idx as usize);
                        if Dir::FORWARD {
                            cg.start = Some(pos);
                            debug_assert!(
                                cg.end.is_none(),
                                "Should not have already exited capture group we are entering"
                            )
                        } else {
                            cg.end = Some(pos);
                            debug_assert!(
                                cg.start.is_none(),
                                "Should not have already exited capture group we are entering"
                            )
                        }
                        next_or_bt!(true)
                    }

                    &Insn::EndCaptureGroup(cg_idx) => {
                        let cg = self.s.groups.mat(cg_idx as usize);
                        if Dir::FORWARD {
                            debug_assert!(
                                cg.start_matched(),
                                "Capture group should have been entered"
                            );
                            cg.end = Some(pos);
                        } else {
                            debug_assert!(
                                cg.end_matched(),
                                "Capture group should have been entered"
                            );
                            cg.start = Some(pos)
                        }
                        next_or_bt!(true)
                    }

                    &Insn::ResetCaptureGroup(cg_idx) => {
                        let data = *self.s.groups.iat(cg_idx as usize);
                        self.push_backtrack(BacktrackInsn::SetCaptureGroup { id: cg_idx, data });
                        let cg = self.s.groups.mat(cg_idx as usize);
                        cg.reset();
                        next_or_bt!(true)
                    }

                    insn @ (Insn::BackRef { .. } | Insn::BackRefAny { .. }) => {
                        let (range, icase) = match insn {
                            &Insn::BackRef { group, icase } => {
                                (self.s.groups.iat(group as usize).as_range(), icase)
                            }
                            // HIWAVE PATCH (regex-duplicate-names)
                            Insn::BackRefAny { groups, icase } => (
                                groups.iter().find_map(|&group| self.s.groups.iat(group as usize).as_range()),
                                *icase,
                            ),
                            _ => rs_unreachable!("matched above"),
                        };
                        // Backreferences to a capture group that did not match always succeed (ES5
                        // 15.10.2.9).
                        // Note we may be in the capture group we are examining, e.g. /(abc\1)/.
                        let matched;
                        if let Some(orig_range) = range {
                            // HIWAVE PATCH (regex-steps)
                            let len = orig_range.end - orig_range.start;
                            if len >= UNITS_PER_STEP && !self.step(len / UNITS_PER_STEP) {
                                break 'backtrack;
                            }
                            if icase {
                                matched = matchers::backref_icase(input, dir, orig_range, &mut pos);
                            } else {
                                matched = matchers::backref(input, dir, orig_range, &mut pos);
                            }
                        } else {
                            // This group has not been exited and so the match succeeds (ES6
                            // 21.2.2.9).
                            matched = true;
                        }
                        next_or_bt!(matched)
                    }

                    &Insn::Lookahead {
                        negate,
                        start_group,
                        end_group,
                        continuation,
                    } => {
                        if self.run_lookaround::<Forward>(
                            input,
                            ip + 1,
                            pos,
                            start_group,
                            end_group,
                            negate,
                        ) {
                            ip = continuation as IP;
                            continue 'nextinsn;
                        } else {
                            break 'backtrack;
                        }
                    }

                    &Insn::Lookbehind {
                        negate,
                        start_group,
                        end_group,
                        continuation,
                    } => {
                        if self.run_lookaround::<Backward>(
                            input,
                            ip + 1,
                            pos,
                            start_group,
                            end_group,
                            negate,
                        ) {
                            ip = continuation as IP;
                            continue 'nextinsn;
                        } else {
                            break 'backtrack;
                        }
                    }

                    &Insn::Alt { secondary } => {
                        self.push_backtrack(BacktrackInsn::SetPosition {
                            ip: secondary,
                            pos,
                        });
                        next_or_bt!(true);
                    }

                    Insn::EnterLoop(fields) => {
                        // Entering a loop, not re-entering it.
                        match self.run_loop(fields, pos, ip, true) {
                            Some(next_ip) => {
                                ip = next_ip;
                                continue 'nextinsn;
                            }
                            None => {
                                break 'backtrack;
                            }
                        }
                    }

                    &Insn::LoopAgain { begin } => {
                        // HIWAVE PATCH (regex-steps): a loop turn need not take input or backtrack.
                        if !self.step(1) {
                            break 'backtrack;
                        }
                        let act = match re.insns.iat(begin as IP) {
                            Insn::EnterLoop(fields) => self.run_loop(fields, pos, begin as IP, false),
                            _ => rs_unreachable!("EnterLoop should always refer to loop field"),
                        };
                        match act {
                            Some(next_ip) => {
                                ip = next_ip;
                                continue 'nextinsn;
                            }
                            None => break 'backtrack,
                        }
                    }

                    &Insn::Loop1CharBody {
                        min_iters,
                        max_iters,
                        greedy,
                    } => {
                        if let Some(next_ip) = self
                            .run_scm_loop(input, dir, &mut pos, min_iters, max_iters, ip, greedy)
                        {
                            ip = next_ip;
                            continue 'nextinsn;
                        } else {
                            break 'backtrack;
                        }
                    }

                    Insn::Goal => {
                        // Keep all but the initial give-up bts.
                        self.bts.truncate(base);
                        return Some(pos);
                    }

                    Insn::JustFail => {
                        break 'backtrack;
                    }
                }
            }

            // This after the backtrack loop.
            // A break 'backtrack will jump here.
            // HIWAVE PATCH (regex-steps): every failed attempt passes here too, so each start position is a step.
            if !self.step(1) {
                self.bts.truncate(base);
                return None;
            }
            if self.try_backtrack(input, &mut ip, &mut pos, dir) {
                continue 'nextinsn;
            } else {
                // We have exhausted the backtracking stack.
                debug_assert!(self.bts.len() == base, "Should have exhausted backtrack stack");
                return None;
            }
        }

        // This is outside the nextinsn loop.
        // It is an error to get here.
        // Every instruction should either continue 'nextinsn, or break 'backtrack.
        {
            #![allow(unreachable_code)]
            rs_unreachable!("Should not fall to end of nextinsn loop")
        }
    }
}

#[derive(Debug)]
pub struct BacktrackExecutor<'r, Input: InputIndexer> {
    input: Input,
    matcher: MatchAttempter<'r, Input>,
}

#[cfg(feature = "utf16")]
impl<'r, Input: InputIndexer> BacktrackExecutor<'r, Input> {
    pub(crate) fn new(input: Input, matcher: MatchAttempter<'r, Input>) -> Self {
        Self { input, matcher }
    }
}

#[cfg(feature = "utf16")]
impl<'r, Input: InputIndexer<Position = IndexPosition<'static>>> BacktrackExecutor<'r, Input> {
    /// HIWAVE PATCH (regex-steps, regex-memory): the first match from element `start` of the input on, or the one
    /// exactly there when `sticky`. Every few thousand steps `poll` is asked whether to end. The captures stay in
    /// `memory`.
    pub(crate) fn find_in(
        input: Input,
        re: &'r CompiledRegex,
        start: usize,
        sticky: bool,
        memory: &mut Memory,
        poll: &'r dyn Fn() -> bool,
    ) -> Result<Option<Range<usize>>, Stopped> {
        let Some(mut pos) = input.try_move_right(input.left_end(), start) else {
            return Ok(None);
        };
        // HIWAVE PATCH (regex-surrogates): a character of two units is not entered in its middle.
        if let Some(before) = input.next_left_pos(pos) {
            if input.next_right_pos(before).is_some_and(|after| after > pos) {
                pos = before;
            }
        }
        let mut matcher = MatchAttempter {
            re,
            bts: core::mem::take(&mut memory.bts),
            s: State {
                loops: core::mem::take(&mut memory.s.loops),
                groups: core::mem::take(&mut memory.s.groups),
            },
            steps: POLL_EVERY,
            poll: Some(Poll(poll)),
            stopped: None,
            limit: Some(memory.limit / core::mem::size_of::<BacktrackInsn<Input::Position>>()),
        };
        matcher.bts.clear();
        matcher.push_backtrack(BacktrackInsn::Exhausted);
        matcher.s.loops.clear();
        matcher.s.loops.resize(re.loops.len(), LoopData::new(pos));
        matcher.s.groups.clear();
        matcher.s.groups.resize(re.groups as usize, GroupData::new());
        let once = sticky || matches!(re.start_pred, StartPredicate::StartAnchored);
        // HIWAVE PATCH (regex-first-unit)
        let units = if once || matches!(re.first_unit, FirstUnit::Any) { None } else { input.units() };
        let found = loop {
            if let Some(units) = units {
                let here = input.pos_to_offset(pos);
                if !re.first_unit.starts_at(units, here) {
                    let next = matcher.next_start(units, here);
                    match next.and_then(|at| input.try_move_right(input.left_end(), at)) {
                        Some(at) => pos = at,
                        None => break None,
                    }
                }
            }
            if matcher.stopped.is_some() {
                break None;
            }
            if let Some(end) = matcher.try_at_pos(input, 0, pos, Forward::new()) {
                break Some(input.pos_to_offset(pos)..input.pos_to_offset(end));
            }
            match input.next_right_pos(pos) {
                Some(next) if !once => pos = next,
                _ => break None,
            }
        };
        let stopped = matcher.stopped;
        memory.bts = matcher.bts;
        memory.s = matcher.s;
        if memory.held() > Memory::KEPT {
            memory.bts = Vec::new();
        }
        match stopped {
            Some(why) => Err(why),
            None => Ok(found),
        }
    }
}

impl<Input: InputIndexer> BacktrackExecutor<'_, Input> {
    fn successful_match(&mut self, start: Input::Position, end: Input::Position) -> Match {
        // We want to simultaneously map our groups to offsets, and clear the groups.
        // A for loop is the easiest way to do this while satisfying the borrow checker.
        // TODO: avoid allocating so much.
        let mut captures = Vec::new();
        captures.reserve_exact(self.matcher.s.groups.len());
        for gd in self.matcher.s.groups.iter_mut() {
            captures.push(match gd.as_range() {
                Some(r) => Some(Range {
                    start: self.input.pos_to_offset(r.start),
                    end: self.input.pos_to_offset(r.end),
                }),
                None => None,
            });
            gd.start = None;
            gd.end = None;
        }
        Match {
            range: self.input.pos_to_offset(start)..self.input.pos_to_offset(end),
            captures,
            group_names: self.matcher.re.group_names.clone(),
        }
    }

    /// \return the next match for an anchored regex that only matches at the start.
    /// This avoids any string searching and only tries matching at the given position.
    /// HIWAVE PATCH (regex-anchored): compiled with the `utf16` feature too (it was
    /// `cfg(not(feature = "utf16"))`); it searches no bytes, so it is encoding-independent.
    fn next_match_anchored(
        &mut self,
        pos: Input::Position,
        next_start: &mut Option<Input::Position>,
    ) -> Option<Match> {
        let inp = self.input;
        // For anchored regexes, only try matching at the current position
        if let Some(end) = self.matcher.try_at_pos(inp, 0, pos, Forward::new()) {
            // If we matched the empty string, we have to increment.
            if end != pos {
                *next_start = Some(end)
            } else {
                *next_start = inp.next_right_pos(end);
            }
            Some(self.successful_match(pos, end))
        } else {
            // Anchored regex failed to match at this position, no more matches
            None
        }
    }

    /// \return the next match, searching the remaining bytes using the given
    /// prefix searcher to quickly find the first potential match location.
    fn next_match_with_prefix_search<PrefixSearch: bytesearch::ByteSearcher>(
        &mut self,
        mut pos: Input::Position,
        next_start: &mut Option<Input::Position>,
        prefix_search: &PrefixSearch,
    ) -> Option<Match> {
        let inp = self.input;
        loop {
            // Find the next start location, or None if none.
            // Don't try this unless CODE_UNITS_ARE_BYTES - i.e. don't do byte searches
            // on UTF-16 or UCS2.
            if Input::CODE_UNITS_ARE_BYTES {
                pos = inp.find_bytes(pos, prefix_search)?;
            }
            if let Some(end) = self.matcher.try_at_pos(inp, 0, pos, Forward::new()) {
                // If we matched the empty string, we have to increment.
                if end != pos {
                    *next_start = Some(end)
                } else {
                    *next_start = inp.next_right_pos(end);
                }
                return Some(self.successful_match(pos, end));
            }
            // Didn't find it at this position, try the next one.
            pos = inp.next_right_pos(pos)?;
        }
    }
}

impl<Input: InputIndexer> exec::MatchProducer for BacktrackExecutor<'_, Input> {
    type Position = Input::Position;

    fn initial_position(&self, offset: usize) -> Option<Self::Position> {
        self.input.try_move_right(self.input.left_end(), offset)
    }

    fn next_match(
        &mut self,
        pos: Input::Position,
        next_start: &mut Option<Input::Position>,
    ) -> Option<Match> {
        // When UTF-16 support is active prefix search is not used due to the different encoding.
        // HIWAVE PATCH (regex-anchored): but a regex anchored at the start (`^` first in every
        // alternative, no `m` flag) still tries only the start position, as without the feature.
        // Upstream tried every position, so a failing `/^x/` on a long string cost a scan of the
        // whole string (OfflineAssembler's lexer: ~400k such matches per iteration).
        #[cfg(feature = "utf16")]
        return match &self.matcher.re.start_pred {
            StartPredicate::StartAnchored => self.next_match_anchored(pos, next_start),
            _ => self.next_match_with_prefix_search(pos, next_start, &bytesearch::EmptyString {}),
        };

        #[cfg(not(feature = "utf16"))]
        match &self.matcher.re.start_pred {
            StartPredicate::Arbitrary => {
                self.next_match_with_prefix_search(pos, next_start, &bytesearch::EmptyString {})
            }
            StartPredicate::StartAnchored => self.next_match_anchored(pos, next_start),
            StartPredicate::ByteSet1(bytes) => {
                self.next_match_with_prefix_search(pos, next_start, bytes)
            }
            StartPredicate::ByteSet2(bytes) => {
                self.next_match_with_prefix_search(pos, next_start, bytes)
            }
            StartPredicate::ByteSet3(bytes) => {
                self.next_match_with_prefix_search(pos, next_start, bytes)
            }
            StartPredicate::ByteSeq(bytes) => {
                self.next_match_with_prefix_search(pos, next_start, bytes.as_ref())
            }
            StartPredicate::ByteBracket(bitmap) => {
                self.next_match_with_prefix_search(pos, next_start, bitmap)
            }
        }
    }
}

impl<'r, 't> exec::Executor<'r, 't> for BacktrackExecutor<'r, Utf8Input<'t>> {
    type AsAscii = BacktrackExecutor<'r, AsciiInput<'t>>;

    fn new(re: &'r CompiledRegex, text: &'t str) -> Self {
        let input = Utf8Input::new(text, re.flags.unicode);
        Self {
            input,
            matcher: MatchAttempter::new(re, input.left_end()),
        }
    }
}

impl<'r, 't> exec::Executor<'r, 't> for BacktrackExecutor<'r, AsciiInput<'t>> {
    type AsAscii = BacktrackExecutor<'r, AsciiInput<'t>>;

    fn new(re: &'r CompiledRegex, text: &'t str) -> Self {
        let input = AsciiInput::new(text, re.flags.unicode);
        Self {
            input,
            matcher: MatchAttempter::new(re, input.left_end()),
        }
    }
}
