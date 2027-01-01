//! A MediaSource video's decoder with its pictures, and the thread that decodes while it plays.
//!
//! The page hands over coded frames and says what time it is. Whoever holds the decoder brings the
//! pictures on ([`Pictures`]): the thread while there is one, else the page's turn that asks for one.
//! The lock is never held while a frame is decoded, so that asking for what is ready never waits.

use crate::fmp4::Codec;
use crate::mse::CodedFrame;
use crate::pictures::{Ahead, Counts, Next, Picture, Pictures, Shown, NONE_AHEAD};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The stream does not decode: `MEDIA_ERR_DECODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undecodable;

pub type Decoded<P> = Result<Vec<(f64, P)>, Undecodable>;

/// What decodes coded frames.
pub trait Decoder: Send + 'static {
    type Picture: Picture + Send + 'static;
    /// Decode `frames`, all of the configuration `codec`, and give the pictures that come out. None from
    /// before `keep_from` is wanted. `fresh`: nor any that is still held back of the frames before.
    fn decode(&mut self, codec: &Codec, frames: &[CodedFrame], keep_from: f64, fresh: bool) -> Decoded<Self::Picture>;
    /// Give the pictures that are held back.
    fn finish(&mut self, keep_from: f64) -> Decoded<Self::Picture>;
}

/// A call to the decoder that takes longer than this is taken for one that never ends.
const HANGS: Duration = Duration::from_secs(5);

struct State<D: Decoder> {
    pictures: Pictures<D::Picture>,
    configs: Vec<Codec>,
    /// Gone while it decodes, since `busy`.
    decoder: Option<D>,
    busy: Option<Instant>,
    failed: bool,
    now: f64,
    ahead: Ahead,
    /// The number of the thread that is to run, if one is.
    thread: Option<u64>,
    hangs: Duration,
}

struct Shared<D: Decoder> {
    state: Mutex<State<D>>,
    changed: Condvar,
}

impl<D: Decoder> Shared<D> {
    fn lock(&self) -> MutexGuard<'_, State<D>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bring the pictures on by one call to the decoder. Whether there was anything to do.
    fn advance<'a>(&'a self, mut state: MutexGuard<'a, State<D>>, ahead: Ahead) -> (MutexGuard<'a, State<D>>, bool) {
        let now = state.now;
        let Some(mut decoder) = state.decoder.take() else { return (state, false) };
        let next = state.pictures.next(now, ahead);
        let codec = match &next {
            Next::Wait => {
                state.decoder = Some(decoder);
                return (state, false);
            }
            Next::Decode { frames, .. } => state.configs.get(frames[0].config as usize).cloned(),
            Next::Finish { .. } => None,
        };
        let run = state.pictures.run();
        state.busy = Some(Instant::now());
        drop(state);
        // The time of a frame comes back rounded.
        const SAME: f64 = 1e-3;
        let decoded = catch_unwind(AssertUnwindSafe(|| match (&next, &codec) {
            (Next::Decode { frames, keep_from, fresh }, Some(codec)) => decoder.decode(codec, frames, keep_from - SAME, *fresh),
            (Next::Finish { keep_from }, _) => decoder.finish(keep_from - SAME),
            _ => Err(Undecodable),
        }));
        let mut state = self.lock();
        state.busy = None;
        match decoded {
            Ok(Ok(pictures)) => {
                state.decoder = Some(decoder);
                // What the page handed over meanwhile may have ended the run they belong to.
                if state.pictures.run() == run {
                    state.pictures.decoded(pictures);
                    if matches!(next, Next::Finish { .. }) {
                        state.pictures.finished();
                    }
                } else {
                    pictures.into_iter().for_each(|(_, picture)| picture.unused());
                }
            }
            _ => state.failed = true,
        }
        self.changed.notify_all();
        (state, true)
    }

    fn run(&self, number: u64) {
        let mut state = self.lock();
        while state.thread == Some(number) && !state.failed {
            let ahead = state.ahead;
            let (now, did) = self.advance(state, ahead);
            state = now;
            if !did && state.thread == Some(number) {
                state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}

/// A video's decoder and pictures.
pub struct Decoding<D: Decoder> {
    shared: Arc<Shared<D>>,
    threads: u64,
}

impl<D: Decoder> Decoding<D> {
    pub fn new(decoder: D) -> Self {
        let state = State {
            pictures: Pictures::default(),
            configs: Vec::new(),
            decoder: Some(decoder),
            busy: None,
            failed: false,
            now: 0.0,
            ahead: NONE_AHEAD,
            thread: None,
            hangs: HANGS,
        };
        Decoding { shared: Arc::new(Shared { state: Mutex::new(state), changed: Condvar::new() }), threads: 0 }
    }

    /// The frames the page has now, from the sync frame before `now` on ([`Pictures::hand_over`]).
    pub fn hand_over(&self, configs: &[Codec], frames: Vec<CodedFrame>, now: f64) {
        let mut state = self.shared.lock();
        if state.configs != configs {
            state.configs = configs.to_vec();
        }
        state.now = now;
        state.pictures.hand_over(frames, now);
    }

    /// Decode on a thread from now on, up to `ahead`. Without one (the system gives none) the turns that
    /// ask go on decoding.
    pub fn start(&mut self, ahead: Ahead) {
        let mut state = self.shared.lock();
        state.ahead = ahead;
        if state.thread.is_some() {
            return;
        }
        self.threads += 1;
        let (shared, number) = (self.shared.clone(), self.threads);
        let thread = std::thread::Builder::new().name("video-decode".into()).spawn(move || shared.run(number));
        state.thread = thread.is_ok().then_some(number);
    }

    /// End the thread. It may still finish the frames it is at; nobody waits for it.
    pub fn stop(&mut self) {
        self.shared.lock().thread = None;
        self.shared.changed.notify_all();
    }

    pub fn has_thread(&self) -> bool {
        self.shared.lock().thread.is_some()
    }

    /// The picture to show at `now`, when that is another one than was shown last: of those that are
    /// ready, or with `wait` the right one.
    pub fn show(&self, now: f64, wait: bool) -> Result<Option<Shown<D::Picture>>, Undecodable> {
        let mut state = self.shared.lock();
        state.now = now;
        loop {
            state.failed |= state.busy.is_some_and(|since| since.elapsed() >= state.hangs);
            if state.failed {
                return Err(Undecodable);
            }
            if !wait && state.thread.is_some() {
                break;
            }
            if state.busy.is_some() {
                let hangs = state.hangs;
                state = self.shared.changed.wait_timeout(state, hangs).unwrap_or_else(PoisonError::into_inner).0;
                continue;
            }
            let (now, did) = self.shared.advance(state, NONE_AHEAD);
            state = now;
            if !did {
                break;
            }
        }
        let shown = state.pictures.show(now);
        drop(state);
        self.shared.changed.notify_all();
        Ok(shown)
    }

    /// How many bytes the pictures take that are decoded and not shown yet.
    pub fn held(&self) -> usize {
        self.shared.lock().pictures.held()
    }

    /// [`Pictures::set_room`].
    pub fn set_room(&self, bytes: usize) {
        self.shared.lock().pictures.set_room(bytes);
    }

    /// How many frames were given to the decoder.
    pub fn given(&self) -> u64 {
        self.shared.lock().pictures.given()
    }

    pub fn counts(&self) -> Counts {
        self.shared.lock().pictures.counts()
    }
}

impl<D: Decoder> Drop for Decoding<D> {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
#[path = "tests/decoding_tests.rs"]
mod tests;
