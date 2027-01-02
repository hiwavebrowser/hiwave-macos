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

/// Whether the picture of the time `t` is due at `now`, which is a frame's own time: the decoder may have
/// rounded `t` up. The only place that says so.
fn is_due(t: f64, now: f64) -> bool {
    t <= now + SAME / 2.0
}

/// What to do so that the pictures get on.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Decode these frames, in this order. No picture from before `keep_from` is wanted. `fresh`: they
    /// start a run, and what the decoder still holds back is void.
    Decode { frames: Vec<CodedFrame>, keep_from: f64, fresh: bool },
    /// Every frame is with the decoder: take out what it holds back ([`Pictures::finished`]).
    Finish,
    /// Enough pictures are ready, or no frame is left.
    Wait,
}

/// How many pictures were shown, and how many were passed over because they were late.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub shown: u64,
    pub late: u64,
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

/// How many pictures a video may always have out: the one due, the one after it and two more. Two, because a
/// pyramid of eight frames (8 4 2 1 3 6 5 7) has that many out besides when it shows its first. With fewer its
/// group is decoded again from the start at each step back, 2856 frames for 145.
const ALWAYS: usize = 4;

/// How many pictures may be out besides the one due and the one after it when their order needs it: the
/// most a decoder may hold in H.264 and HEVC. Of a stream that needs more some are decoded again.
const MOST_OUT: usize = 16;

/// The same in bytes beyond [`ALWAYS`], for all videos of a page together: at 4 bytes a pixel H.264 level 5.1's picture
/// buffer (184,320 macroblocks: five 4K pictures). [`Pictures::set_room`].
pub const MOST_BYTES: usize = 184_320 * 256 * 4;

/// How many more frames a decoder may take before it gives a picture. One that is not out then never comes.
const HELD_BACK: u64 = 8;

/// A frame that was given to the decoder.
#[derive(Debug, Clone, Copy)]
struct Fed {
    nr: u64,
    pts: f64,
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
    /// How many bytes may be out beyond the first [`ALWAYS`].
    room: usize,
    /// The time of the picture shown last in this run.
    shown: Option<f64>,
    /// Pictures from before this time are not wanted.
    from: f64,
    /// The newest time a picture was asked for at. What is before it is not brought out any more.
    asked: f64,
    fresh: bool,
    finished: bool,
    counts: Counts,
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
            asked: f64::NEG_INFINITY,
            fresh: true,
            finished: false,
            counts: Counts::default(),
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
        // Asked for a time before the last one or the picture shown, or for a picture let go: only from the
        // start again.
        let back = !is_due(self.asked, now) || self.shown.is_some_and(|shown| !is_due(shown, now));
        let at = shown_at(frames, now);
        let gone = self.let_go.iter().any(|t| at.is_some_and(|at| (at - t).abs() < SAME));
        (same && !back && !gone).then_some(fed.len())
    }

    fn restart(&mut self, frames: Vec<CodedFrame>, now: f64) {
        self.ready.drain(..).for_each(|(_, picture)| picture.unused());
        *self = Pictures {
            from: shown_at(&frames, now).unwrap_or(f64::NEG_INFINITY),
            coded: frames.into(),
            counts: self.counts,
            room: self.room,
            ..Pictures::default()
        };
    }

    /// What to decode at the time `now` to have up to `ahead` ready.
    pub fn next(&mut self, now: f64, ahead: Ahead) -> Next {
        self.jump(now);
        // The newest picture due by now is the only one of those that is still wanted.
        let out = self.ready.iter().map(|(t, _)| *t).chain(self.owed.iter().map(|(t, _)| *t));
        let times = self.coded.iter().map(|f| f.pts).chain(out);
        let keep_from = times.filter(|t| is_due(*t, now)).fold(self.from, f64::max);
        self.asked = self.asked.max(keep_from);
        if !self.lacks(now, ahead) && self.is_full(now, ahead) {
            return Next::Wait;
        }
        if self.coded.is_empty() {
            return if self.finished || self.fed.is_empty() { Next::Wait } else { Next::Finish };
        }
        let mut frames = Vec::new();
        while let Some(frame) = self.coded.pop_front() {
            self.give(&frame, keep_from);
            frames.push(frame);
            if frames.len() == BATCH || !self.coded.iter().any(|f| f.pts >= keep_from && is_due(f.pts, now)) {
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
        self.fed.push(Fed { nr: frame.nr, pts: frame.pts, sync: frame.sync });
        self.given += 1;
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
        self.pass_over(self.asked);
        let mut bytes = 0usize;
        let fits = self.ready.iter().take(2 + MOST_OUT).skip(ALWAYS).take_while(|(_, picture)| {
            bytes = bytes.saturating_add(picture.bytes());
            bytes <= self.room
        });
        let kept = self.ready.len().min(ALWAYS) + fits.count();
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

    /// Let go of what is ready from before the newest picture due at `now`. Whether there is one.
    fn pass_over(&mut self, now: f64) -> bool {
        let due = self.ready.partition_point(|(t, _)| is_due(*t, now));
        let late = due.saturating_sub(1);
        self.counts.late += late as u64;
        self.ready.drain(..late).for_each(|(_, late)| late.unused());
        due > 0
    }

    /// The picture to show at `now`, when that is another one than was shown last.
    pub fn show(&mut self, now: f64) -> Option<(f64, P)> {
        if !self.pass_over(now) {
            return None;
        }
        let (t, picture) = self.ready.remove(0);
        self.counts.shown += 1;
        self.shown = Some(t);
        Some((t, picture))
    }

    /// The picture shown last is that of `now`.
    pub fn shows(&self, now: f64) -> bool {
        self.shown.is_some_and(|shown| (shown - now).abs() < SAME)
    }

    /// Keep no frame that is not decoded: [`Pictures::hand_over`] brings them again. Until then the page may
    /// remove them.
    pub fn leave_frames(&mut self) {
        self.coded.clear();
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
}

#[cfg(test)]
#[path = "tests/pictures_tests.rs"]
mod tests;
