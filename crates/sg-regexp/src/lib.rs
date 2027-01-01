//! Regular expressions for the sg engine: the flags, whether a pattern is one and what Chrome says if not
//! ([`check`]), and the way to the matcher ([`Matcher`]). Nothing here knows the engine's values.
#![forbid(unsafe_code)]

mod check;
mod flags;

pub use check::{check, Checked, Refused};
pub use flags::Flags;
pub use regress::{Memory, Stopped, Text};
use std::ops::Range;

/// What the engine asks of a matcher. There is one, the vendored `regress`; nothing outside this crate names it.
pub trait Matcher: Sized {
    /// `source` has passed [`check`] with these flags.
    fn compile(source: &[u16], flags: Flags) -> Result<Self, Refused>;

    /// [`Matcher::find_as`] as the flag `y` says.
    fn find(
        &self,
        text: Text<'_>,
        start: usize,
        memory: &mut Memory,
        poll: &dyn Fn() -> bool,
    ) -> Result<Option<Range<usize>>, Stopped>;

    /// The first match from unit `start` of `text` on, or with `sticky` the one exactly there, whatever the flags say. The
    /// captures are in `memory`. `poll` is asked every few thousand steps whether to end.
    fn find_as(
        &self,
        text: Text<'_>,
        start: usize,
        sticky: bool,
        memory: &mut Memory,
        poll: &dyn Fn() -> bool,
    ) -> Result<Option<Range<usize>>, Stopped>;
}

pub struct Compiled {
    regex: regress::Regex,
    flags: Flags,
}

impl Matcher for Compiled {
    fn compile(source: &[u16], flags: Flags) -> Result<Self, Refused> {
        let set = regress::Flags {
            icase: flags.ignore_case(),
            multiline: flags.multiline(),
            dot_all: flags.dot_all(),
            unicode: flags.unicode(),
            unicode_sets: flags.unicode_sets(),
            ..regress::Flags::default()
        };
        // The matcher reads code points with `u` and `v`, and units without.
        let regex = if flags.reads_code_points() {
            let points = char::decode_utf16(source.iter().copied())
                .map(|c| c.map_or_else(|lone| lone.unpaired_surrogate().into(), u32::from));
            regress::Regex::from_unicode(points, set)
        } else {
            regress::Regex::from_unicode(source.iter().map(|&unit| unit.into()), set)
        };
        // What it refuses here is a limit of its own: the syntax has been checked.
        Ok(Self { regex: regex.map_err(|_| Refused::NotBuilt)?, flags })
    }

    fn find(
        &self,
        text: Text<'_>,
        start: usize,
        memory: &mut Memory,
        poll: &dyn Fn() -> bool,
    ) -> Result<Option<Range<usize>>, Stopped> {
        self.find_as(text, start, self.flags.sticky(), memory, poll)
    }

    fn find_as(
        &self,
        text: Text<'_>,
        start: usize,
        sticky: bool,
        memory: &mut Memory,
        poll: &dyn Fn() -> bool,
    ) -> Result<Option<Range<usize>>, Stopped> {
        self.regex.find_in(text, start, sticky, memory, poll)
    }
}
