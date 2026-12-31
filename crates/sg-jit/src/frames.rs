//! The compiled frames on the native stack, as a helper sees them while it runs.

use crate::compile::{FRAME_BYTES, MAX_FRAMES};
use crate::{CallIcSlot, JitCtx, PropIcSlot};
use std::marker::PhantomData;
use std::mem::{align_of, size_of};

/// What a direct call keeps of its caller, on the native stack between the two frames.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SaveArea {
    pub(crate) base: u32,
    pub(crate) top: u32,
    pub(crate) loaded_id: u32,
    pub(crate) constructing: u32,
    pub(crate) ic_ptr: *const PropIcSlot,
    pub(crate) call_ic_ptr: *const CallIcSlot,
    pub(crate) depth: u32,
    /// The caller's instruction that made the call.
    pub(crate) pc: u32,
    _unused: u64,
}

const _: () = assert!(size_of::<SaveArea>() == 48 && size_of::<SaveArea>() % 16 == 0);

/// What one direct call takes on the native stack, always the same: the save area and the frame of the function called.
pub(crate) const CALL_BYTES: usize = FRAME_BYTES + size_of::<SaveArea>();

/// A compiled function that is running, valid while the helper it was given to runs.
#[derive(Clone, Copy)]
pub struct JitFrame<'c> {
    pub loaded_id: u32,
    /// The instruction it is at.
    pub pc: u32,
    pub base: u32,
    pub top: u32,
    /// Whether it was called by `new`.
    pub constructing: bool,
    /// How many script frames are under it.
    pub depth: u32,
    stack: Stack,
    ctx: PhantomData<&'c JitCtx>,
}

/// The save areas under a frame.
#[derive(Clone, Copy)]
struct Stack {
    entry_sp: usize,
    /// An address below every save area.
    floor: usize,
    /// How many there are.
    calls: usize,
}

impl JitCtx {
    /// The innermost frame, at `pc`. It borrows the context, which a helper has for as long as it runs.
    #[inline]
    pub(crate) fn frame(&self, pc: u32) -> JitFrame<'_> {
        let here = 0u8;
        JitFrame {
            loaded_id: self.loaded_id,
            pc,
            base: self.frame_base,
            top: self.frame_top,
            constructing: self.constructing != 0,
            depth: self.depth,
            stack: Stack {
                entry_sp: self.entry_sp as usize,
                floor: (&raw const here).addr(),
                calls: self.depth.saturating_sub(self.entry_depth) as usize,
            },
            ctx: PhantomData,
        }
    }
}

impl Stack {
    /// The innermost save area. `None` if there is none left, and also for an address outside the stack of this
    /// `execute`: a wrong count can end a trace, never read elsewhere.
    fn innermost(&self) -> Option<SaveArea> {
        if self.calls == 0 || self.calls > MAX_FRAMES as usize {
            return None;
        }
        let at = self.entry_sp.checked_sub(self.calls * CALL_BYTES)?;
        if at < self.floor || at % align_of::<SaveArea>() != 0 {
            return None;
        }
        // SAFETY: `at` is aligned, and `at .. at + 48` lies between `floor`, a local of a helper that runs, and
        // `entry_sp`, the stack pointer when `execute` entered the machine code: that part of this thread's stack is
        // in use, by machine code that waits for the helper. It is a save area that machine code has filled: every
        // direct call takes `CALL_BYTES`, its area at the lower end of its caller's frame, nothing else moves the stack
        // pointer, and `depth` counts the direct calls that have not returned. No Rust reference covers it, nothing
        // writes it before the helper returns, and a `JitFrame` cannot outlive the helper's borrow of the context. Any
        // bits are a valid `SaveArea`: numbers and raw pointers.
        Some(unsafe { std::ptr::with_exposed_provenance::<SaveArea>(at).read() })
    }
}

impl<'c> JitFrame<'c> {
    /// The compiled function that called this one straight from compiled code, at that call. `None` for the one that
    /// `execute` entered.
    pub fn caller(&self) -> Option<JitFrame<'c>> {
        let area = self.stack.innermost()?;
        Some(JitFrame {
            loaded_id: area.loaded_id,
            pc: area.pc,
            base: area.base,
            top: area.top,
            constructing: area.constructing != 0,
            depth: area.depth,
            stack: Stack { calls: self.stack.calls - 1, ..self.stack },
            ctx: PhantomData,
        })
    }
}

/// Without machine code, so Miri can run it.
#[cfg(test)]
mod tests {
    use super::*;

    const CALLS: usize = 3;
    const WORDS: usize = CALLS * CALL_BYTES / 8;

    /// The stack of `CALLS` direct calls: the area of call `n`, from 1, says so.
    fn native_stack() -> Box<[u64; WORDS]> {
        let mut words = Box::new([u64::MAX; WORDS]);
        for n in 1..=CALLS {
            let area = SaveArea {
                base: n as u32 * 10,
                top: n as u32 * 10 + 5,
                loaded_id: n as u32,
                constructing: (n == 2).into(),
                ic_ptr: std::ptr::null(),
                call_ic_ptr: std::ptr::null(),
                depth: n as u32 - 1,
                pc: n as u32 * 100,
                _unused: 0,
            };
            let at = &mut words[WORDS - n * CALL_BYTES / 8..][..size_of::<SaveArea>() / 8];
            // SAFETY: `at` is as long and as aligned as a `SaveArea`, which has no padding.
            unsafe { at.as_mut_ptr().cast::<SaveArea>().write(area) };
        }
        words
    }

    /// All `CALLS` areas of `words`, which has to stay in use.
    fn stack(words: &[u64; WORDS]) -> Stack {
        let floor = words.as_ptr().expose_provenance();
        Stack { entry_sp: floor + size_of_val(words), floor, calls: CALLS }
    }

    #[test]
    fn the_callers_are_found_from_the_innermost_to_the_first() {
        let words = native_stack();
        let stack = stack(&words);
        let last = JitFrame { loaded_id: 9, pc: 0, base: 0, top: 0, constructing: false, depth: 3, stack, ctx: PhantomData };
        let callers: Vec<_> = std::iter::successors(last.caller(), JitFrame::caller)
            .map(|f| (f.loaded_id, f.pc, f.base, f.top, f.constructing, f.depth))
            .collect();
        assert_eq!(callers, [(3, 300, 30, 35, false, 2), (2, 200, 20, 25, true, 1), (1, 100, 10, 15, false, 0)]);
    }

    #[test]
    fn an_address_that_is_no_save_area_is_not_read() {
        let words = native_stack();
        let good = stack(&words);
        let lowest = good.entry_sp - CALLS * CALL_BYTES;
        assert!(Stack { floor: lowest, ..good }.innermost().is_some());
        for (what, bad) in [
            ("no call", Stack { calls: 0, ..good }),
            ("a call too many", Stack { calls: CALLS + 1, ..good }),
            ("more calls than frames", Stack { calls: MAX_FRAMES as usize + 1, ..good }),
            ("any number of calls", Stack { calls: usize::MAX, ..good }),
            ("a floor above the area", Stack { floor: lowest + 1, ..good }),
            ("a floor above everything", Stack { floor: usize::MAX, ..good }),
            ("an unaligned entry", Stack { entry_sp: good.entry_sp + 4, ..good }),
            ("an entry near zero", Stack { entry_sp: CALL_BYTES, floor: 0, ..good }),
        ] {
            assert!(bad.innermost().is_none(), "{what}");
        }
    }
}
