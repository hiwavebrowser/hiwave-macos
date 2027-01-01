//! The pictures of a playing MediaSource video: which coded frame is decoded next, and which
//! decoded picture is the one to show at a time.
//!
//! There is one rule for "the picture now", whoever asks: the newest decoded one that is not later
//! than the time ([`Pictures::show`]). It never goes back in one run of frames. A picture that is
//! passed over is counted, not shown late.
//!
//! No clock, no thread and no decoder is in here. The owner says what time it is, decodes the
//! frame [`Pictures::next`] names and brings what came out ([`Pictures::decoded`]).

use crate::mse::CodedFrame;
use std::collections::VecDeque;

/// Two presentation times nearer than this are the same frame's: a decoder's clock rounds them.
const SAME: f64 = 1e-3;

/// Whether the picture of the time `t` is due at `now`: to the microsecond, as [`crate::mse::SourceBuffer::video_gop`]
/// finds the frame (Chrome 148: a seek to 0.94833 shows the frame before the one of 0.948333). The only place that
/// says so: a frame the queue starts with has to be one it shows.
fn is_due(t: f64, now: f64) -> bool {
    t <= now + 1e-6
}

/// What to do so that the pictures get on.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Decode these frames, in this order. No picture from before `keep_from` is wanted. `fresh`: they
    /// start a run, and what the decoder still holds back is void.
    Decode { frames: Vec<CodedFrame>, keep_from: f64, fresh: bool },
    /// Every frame is with the decoder: take out what it holds back ([`Pictures::finished`]). No picture from
    /// before `keep_from` is wanted.
    Finish { keep_from: f64 },
    /// Enough pictures are ready, or no frame is left.
    Wait,
}

/// How many pictures were shown, and how many were passed over because they were late.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub shown: u64,
    pub late: u64,
}

/// The picture to show, of the frame shown from `pts` until `until`.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown<P> {
    pub pts: f64,
    pub until: f64,
    pub picture: P,
}

/// A decoded picture.
pub trait Picture {
    /// Its size in memory.
    fn bytes(&self) -> usize;
    /// It is not shown: its memory may serve the next one.
    fn unused(self);
}

impl Picture for crate::host::RgbaFrame {
    fn bytes(&self) -> usize {
        self.rgba.len()
    }

    fn unused(self) {
        crate::host::recycle_frame_buffer(self.rgba);
    }
}

/// How many pictures may be ready ahead of the one shown. More are kept only while one before them is
/// still to be decoded, up to [`MOST_OUT`] and [`MOST_BYTES`].
#[derive(Debug, Clone, Copy)]
pub struct Ahead {
    pub pictures: usize,
    pub bytes: usize,
}

/// Decode only what the picture shown now needs.
pub const NONE_AHEAD: Ahead = Ahead { pictures: 0, bytes: 0 };

/// How many frames at most are decoded in one go.
const BATCH: usize = 16;

/// How many pictures may be out besides the one due and the one after it when their order needs it: the
/// most a decoder may hold in H.264 and HEVC. Of a stream that needs more some are decoded again.
const MOST_OUT: usize = 16;

/// The same in bytes, for all videos of a page together: at 4 bytes a pixel H.264 level 5.1's picture
/// buffer (184,320 macroblocks: five 4K pictures). [`Pictures::set_room`].
pub const MOST_BYTES: usize = 184_320 * 256 * 4;

/// How many more frames a decoder may take before it gives a picture. One that is not out then never comes.
const HELD_BACK: u64 = 8;

/// A frame that was given to the decoder.
#[derive(Debug, Clone, Copy)]
struct Fed {
    nr: u64,
    pts: f64,
    duration: f64,
    sync: bool,
}

pub struct Pictures<P> {
    /// Frames not decoded yet, in the order they are decoded.
    coded: VecDeque<CodedFrame>,
    /// Frames given to the decoder, from the last sync frame at or before the time shown.
    fed: Vec<Fed>,
    /// How many were given to it in this run, and those whose picture is not out: its time and which it was.
    given: u64,
    owed: Vec<(f64, u64)>,
    /// Pictures that are out and not shown yet, by the time they are shown at.
    ready: Vec<(f64, P)>,
    /// The times of pictures let go because too many were out.
    let_go: Vec<f64>,
    /// How many bytes may be out beyond the first two.
    room: usize,
    /// The time of the picture shown last in this run.
    shown: Option<f64>,
    /// Pictures from before this time are not wanted.
    from: f64,
    /// The time of the run's first picture. It is shown from before that too, where the data starts late.
    start: f64,
    fresh: bool,
    finished: bool,
    counts: Counts,
    /// The number of this run of frames: a picture decoded for another one is not for this.
    run: u64,
    /// How many frames were given to the decoder in all runs.
    all_given: u64,
}

/// The time of the frame of `frames` shown at `now`.
fn shown_at(frames: &[CodedFrame], now: f64) -> Option<f64> {
    frames.iter().map(|f| f.pts).filter(|t| is_due(*t, now)).reduce(f64::max)
}

impl<P> Default for Pictures<P> {
    fn default() -> Self {
        Pictures {
            coded: VecDeque::new(),
            fed: Vec::new(),
            given: 0,
            owed: Vec::new(),
            ready: Vec::new(),
            let_go: Vec::new(),
            room: MOST_BYTES,
            shown: None,
            from: f64::NEG_INFINITY,
            start: f64::NEG_INFINITY,
            fresh: true,
            finished: false,
            counts: Counts::default(),
            run: 0,
            all_given: 0,
        }
    }
}

impl<P: Picture> Pictures<P> {
    /// The frames from the sync frame before `now` on, in the order they are decoded: what the page
    /// has now. The decoder goes on where it is when it was given nothing but these; else it starts
    /// again, and no picture that is out is shown any more.
    pub fn hand_over(&mut self, frames: Vec<CodedFrame>, now: f64) {
        let Some(goes_on) = self.goes_on(&frames, now) else {
            self.restart(frames, now);
            return;
        };
        self.coded = frames.into_iter().skip(goes_on).collect();
        self.finished &= self.coded.is_empty();
    }

    /// Whether the decoder's run goes on in `frames`: how many of them it was given.
    fn goes_on(&self, frames: &[CodedFrame], now: f64) -> Option<usize> {
        let first = self.fed.iter().position(|f| Some(f.nr) == frames.first().map(|f| f.nr))?;
        let fed = &self.fed[first..];
        let same = fed.len() <= frames.len() && fed.iter().zip(frames).all(|(a, b)| a.nr == b.nr);
        // Asked for a time before the picture shown, or for a picture let go: only from the start again.
        let now = now.max(self.start);
        let back = self.shown.is_some_and(|shown| !is_due(shown, now));
        let at = shown_at(frames, now);
        let gone = self.let_go.iter().any(|t| at.is_some_and(|at| (at - t).abs() < SAME));
        (same && !back && !gone).then_some(fed.len())
    }

    fn restart(&mut self, frames: Vec<CodedFrame>, now: f64) {
        self.ready.drain(..).for_each(|(_, picture)| picture.unused());
        let start = frames.iter().map(|f| f.pts).reduce(f64::min).unwrap_or(f64::NEG_INFINITY);
        *self = Pictures {
            from: shown_at(&frames, now.max(start)).unwrap_or(f64::NEG_INFINITY),
            start,
            coded: frames.into(),
            counts: self.counts,
            room: self.room,
            run: self.run + 1,
            all_given: self.all_given,
            ..Pictures::default()
        };
    }

    /// What to decode at the time `now` to have up to `ahead` ready.
    pub fn next(&mut self, now: f64, ahead: Ahead) -> Next {
        let now = now.max(self.start);
        self.jump(now);
        if !self.lacks(now, ahead) && self.is_full(now, ahead) {
            return Next::Wait;
        }
        // The newest picture due by now is the only one of those that is still wanted.
        let out = self.ready.iter().map(|(t, _)| *t).chain(self.owed.iter().map(|(t, _)| *t));
        let times = self.coded.iter().map(|f| f.pts).chain(out);
        let keep_from = times.filter(|t| is_due(*t, now)).fold(self.from, f64::max);
        if self.coded.is_empty() {
            return if self.finished || self.fed.is_empty() { Next::Wait } else { Next::Finish { keep_from } };
        }
        let mut frames = Vec::new();
        while let Some(frame) = self.coded.pop_front() {
            self.give(&frame, keep_from);
            frames.push(frame);
            // One call to the decoder is for one configuration.
            let other = self.coded.front().is_some_and(|f| f.config != frames[0].config);
            if other || frames.len() == BATCH || !self.coded.iter().any(|f| f.pts >= keep_from && is_due(f.pts, now)) {
                break;
            }
        }
        if let Some(at) = self.fed.iter().rposition(|f| f.sync && is_due(f.pts, now)) {
            self.fed.drain(..at);
        }
        self.finished = false;
        Next::Decode { frames, keep_from, fresh: std::mem::take(&mut self.fresh) }
    }

    fn give(&mut self, frame: &CodedFrame, keep_from: f64) {
        self.fed.push(Fed { nr: frame.nr, pts: frame.pts, duration: frame.duration, sync: frame.sync });
        self.given += 1;
        self.all_given += 1;
        if frame.pts >= keep_from - SAME {
            self.owed.push((frame.pts, self.given));
        } else if frame.pts >= self.from - SAME {
            self.counts.late += 1;
        }
    }

    /// Leave out what is late, up to the last frame at or before `now` that stands alone.
    fn jump(&mut self, now: f64) {
        let at = self.coded.iter().rposition(|f| f.sync && is_due(f.pts, now));
        let Some(at) = at.filter(|at| *at > 0) else { return };
        let from = self.from;
        self.counts.late += self.coded.drain(..at).filter(|f| f.pts >= from).count() as u64;
        self.counts.late += self.owed.drain(..).len() as u64;
        self.fresh = true;
        self.fed.clear();
        self.from = self.from.max(self.coded[0].pts);
    }

    /// Whether the picture for `now`, or with some ahead the one after it, is not out yet. Until it is,
    /// nothing later can be shown, however many pictures come out before it.
    fn lacks(&self, now: f64, ahead: Ahead) -> bool {
        let later = self.ready.iter().map(|(t, _)| *t).find(|t| ahead.pictures > 0 && !is_due(*t, now));
        // One that would have been before the picture shown (it was appended late) is not waited for.
        let after = self.shown.map_or(self.from - SAME, |shown| shown + SAME);
        let missing = |t: f64| t >= after && is_due(t, later.unwrap_or(now));
        self.coded.iter().any(|f| missing(f.pts))
            || self.owed.iter().any(|(t, nr)| missing(*t) && self.given < nr + HELD_BACK)
    }

    fn is_full(&self, now: f64, ahead: Ahead) -> bool {
        let later = || self.ready.iter().filter(|(t, _)| !is_due(*t, now)).map(|(_, p)| p.bytes());
        let one_more = later().next().unwrap_or(0);
        let bytes = later().fold(one_more, usize::saturating_add);
        later().count() >= ahead.pictures || (one_more > 0 && bytes > ahead.bytes)
    }

    /// What came out of the decoder.
    pub fn decoded(&mut self, pictures: impl IntoIterator<Item = (f64, P)>) {
        let before = self.shown.map_or(self.from - SAME, |shown| shown + SAME);
        for (t, picture) in pictures {
            // Its frame's own time, which the decoder gives rounded.
            let own = self.owed.iter().map(|(t, _)| *t).chain(self.fed.iter().map(|f| f.pts)).find(|own| (own - t).abs() < SAME);
            let t = own.unwrap_or(t);
            self.owed.retain(|(owed, _)| (owed - t).abs() >= SAME);
            if t < before {
                // Out after a later one was shown.
                self.counts.late += u64::from(self.shown.is_some());
                picture.unused();
                continue;
            }
            let at = self.ready.partition_point(|(other, _)| *other < t);
            self.ready.insert(at, (t, picture));
        }
        let mut bytes = 0usize;
        // Besides the one due and the one after it.
        let fits = self.ready.iter().skip(2).take(MOST_OUT).take_while(|(_, picture)| {
            bytes = bytes.saturating_add(picture.bytes());
            bytes <= self.room
        });
        let kept = self.ready.len().min(2) + fits.count();
        for (t, picture) in self.ready.drain(kept..) {
            self.let_go.push(t);
            picture.unused();
        }
    }

    /// The decoder holds back nothing more.
    pub fn finished(&mut self) {
        self.finished = true;
        self.owed.clear();
    }

    /// The picture to show at `now`, when that is another one than was shown last.
    pub fn show(&mut self, now: f64) -> Option<Shown<P>> {
        let due = self.ready.partition_point(|(t, _)| is_due(*t, now.max(self.start)));
        let (t, picture) = self.ready.drain(due.checked_sub(1)?..due).next()?;
        self.counts.late += due as u64 - 1;
        self.ready.drain(..due - 1).for_each(|(_, late)| late.unused());
        self.counts.shown += 1;
        self.shown = Some(t);
        let frame = self.fed.iter().find(|f| (f.pts - t).abs() < SAME);
        Some(Shown { pts: t, until: frame.map_or(t, |f| f.pts + f.duration), picture })
    }

    /// When the next picture that is ready is due.
    pub fn next_due(&self) -> Option<f64> {
        self.ready.first().map(|(t, _)| *t)
    }

    /// How many bytes the pictures that are out take.
    pub fn held(&self) -> usize {
        self.ready.iter().map(|(_, picture)| picture.bytes()).sum()
    }

    /// How much of [`MOST_BYTES`] the page's other videos leave to this one.
    pub fn set_room(&mut self, bytes: usize) {
        self.room = bytes;
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn run(&self) -> u64 {
        self.run
    }

    pub fn given(&self) -> u64 {
        self.all_given
    }
}

#[cfg(test)]
#[path = "tests/pictures_tests.rs"]
mod tests;
