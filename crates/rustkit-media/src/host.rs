//! The engine's side of the main-thread `MediaHost` (MEDIA-AVF Milestone 1 step 3,
//! `docs/design/MEDIA_AVF.md` §3.2 and §3.3).
//!
//! `AVPlayer` and `AVPlayerItem` are main-thread only, so the players live on the main
//! thread, in a host that runs [`Command`]s and reports [`Snapshot`]s. This module is the
//! contract between that host and the engine, with no AVFoundation in it:
//!
//! - [`MediaBackend`]: the engine sends commands and drains each player's snapshots at
//!   its frame ticks. The real one is `avf_host::AvfHost` (on macOS); the
//!   engine's tests use a scripted fake.
//! - [`VideoFrames`]: a player's frame slot. The host attaches a [`FramePuller`] (the
//!   `AVPlayerItemVideoOutput`, which is `Send + Sync`) when it creates the player, and
//!   the engine pulls from it off the main thread.
//!
//! Nothing here calls back into the engine: the host only answers through the
//! snapshots the engine drains, so the engine decides every state change and event.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A player, unique in the process (a view's elements and every view share the host).
pub type PlayerId = u64;

static NEXT_PLAYER: AtomicU64 = AtomicU64::new(1);

/// A new player id.
pub fn next_player_id() -> PlayerId {
    NEXT_PLAYER.fetch_add(1, Ordering::Relaxed)
}

/// What the engine asks of the host (§3.2). Step 3 has `Create`, `Load` and `Destroy`;
/// step 4 adds `Play`, `Pause`, `Seek`, `Rate` and `Volume`.
pub enum Command {
    /// Make a player with no item yet, and its video output, attached to `frames`.
    Create {
        player: PlayerId,
        frames: Arc<VideoFrames>,
    },
    /// Give the player an item over `feed`'s resource: every byte it reads comes from
    /// the feed's source, which the engine fills through rustkit-net (§3.4).
    Load {
        player: PlayerId,
        feed: Arc<crate::avf::Feed>,
    },
    /// Drop the player, its item and its output. Not answered.
    Destroy { player: PlayerId },
    /// Play at the player's rate (`AVPlayer.rate`, from [`Command::Rate`]).
    Play { player: PlayerId },
    /// Pause.
    Pause { player: PlayerId },
    /// Seek to `time` seconds with zero tolerance (§3.5). The snapshot's `seeks` counts
    /// it once the seek completed.
    Seek { player: PlayerId, time: f64 },
    /// The rate playing runs at (`playbackRate`).
    Rate { player: PlayerId, rate: f64 },
    /// The output volume, 0 to 1 (0 when muted).
    Volume { player: PlayerId, volume: f64 },
}

impl Command {
    pub fn player(&self) -> PlayerId {
        match self {
            Command::Create { player, .. }
            | Command::Load { player, .. }
            | Command::Destroy { player }
            | Command::Play { player }
            | Command::Pause { player }
            | Command::Seek { player, .. }
            | Command::Rate { player, .. }
            | Command::Volume { player, .. } => *player,
        }
    }
}

/// The player's item, as the host read it (`AVPlayerItem.status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ItemStatus {
    /// No item (created, not loaded).
    #[default]
    None,
    /// An item whose status is still unknown.
    Loading,
    /// `AVPlayerItemStatusReadyToPlay`.
    Ready,
    /// `AVPlayerItemStatusFailed`.
    Failed,
}

/// One player's state as the host read it (§3.2), sent after each command it runs and
/// on its timer while an item is loading. The host reads properties; it decides nothing.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Snapshot {
    pub player: PlayerId,
    /// How many of the player's commands the host has run (`Destroy` is never counted):
    /// a command is unanswered until a snapshot counts it.
    pub answered: u64,
    pub status: ItemStatus,
    pub current_time: f64,
    /// The item's duration, once known and finite.
    pub duration: Option<f64>,
    /// `timeControlStatus == Paused`.
    pub paused: bool,
    /// The item played to its end: stopped at its duration.
    pub ended: bool,
    /// The player waits for data to go on playing (`timeControlStatus ==
    /// WaitingToPlayAtSpecifiedRate`).
    pub waiting: bool,
    /// How many of the player's seeks completed.
    pub seeks: u64,
    /// `presentationSize`, once the item has one.
    pub natural_size: Option<(f64, f64)>,
    /// `loadedTimeRanges`, in seconds.
    pub loaded: Vec<(f64, f64)>,
}

/// The main-thread host as the engine sees it.
pub trait MediaBackend: Send + Sync {
    /// Queue `command` to run on the host.
    fn send(&self, command: Command);
    /// The snapshots `player` sent since the last drain, oldest first.
    fn drain(&self, player: PlayerId) -> Vec<Snapshot>;
    /// Wall-clock seconds on the host's clock, for `timeupdate`'s cadence (every 250 ms
    /// of wall time, as in Chrome 148). `None`: the engine's own monotonic clock. A
    /// scripted test host returns its virtual clock.
    fn now(&self) -> Option<f64> {
        None
    }
    /// Whether a MediaSource's sound, which the engine plays itself, is heard.
    fn audible(&self) -> bool {
        true
    }
}

/// A host for a run nobody listens to: pages find one, as in the app, a MediaSource plays with its
/// sound muted, and a `src` file never loads.
pub struct SilentHost;

impl MediaBackend for SilentHost {
    fn send(&self, _: Command) {}
    fn drain(&self, _: PlayerId) -> Vec<Snapshot> {
        Vec::new()
    }
    fn audible(&self) -> bool {
        false
    }
}

/// A decoded frame: `width` x `height` tight 4-byte-per-pixel rows, not premultiplied
/// (video is opaque). When `bgra` is true, bytes are in native macOS BGRA8 order so the GPU
/// uploads them directly into a `Bgra8Unorm` texture without a scalar CPU swizzle.
#[derive(Clone, Debug, PartialEq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub bgra: bool,
}

impl RgbaFrame {
    /// RGB triplet at `(x, y)` regardless of whether the backing buffer is RGBA or BGRA.
    pub fn pixel_rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * self.width + x) * 4) as usize;
        if self.bgra {
            [self.rgba[at + 2], self.rgba[at + 1], self.rgba[at]]
        } else {
            [self.rgba[at], self.rgba[at + 1], self.rgba[at + 2]]
        }
    }
}

/// Where a player's frames come from: `pull` gives the frame to show now when it is a
/// new one. It is called off the main thread (§3.2).
pub trait FramePuller: Send + Sync {
    fn pull(&self) -> Option<RgbaFrame>;
}

/// A player's frame slot (§3.3): the host attaches the player's output, and the engine
/// pulls at its frame ticks. A frame can also be pushed (the engine tests' fake host).
#[derive(Default)]
pub struct VideoFrames {
    puller: Mutex<Option<Box<dyn FramePuller>>>,
    pushed: Mutex<Option<RgbaFrame>>,
}

impl VideoFrames {
    pub fn new() -> Arc<VideoFrames> {
        Arc::new(VideoFrames::default())
    }

    /// The host: this player's frames come from `puller` from now on.
    pub fn attach(&self, puller: Box<dyn FramePuller>) {
        *self.puller.lock().unwrap() = Some(puller);
    }

    /// Whether a puller is attached.
    pub fn attached(&self) -> bool {
        self.puller.lock().unwrap().is_some()
    }

    /// Hand the slot a frame (a fake host's).
    pub fn push(&self, frame: RgbaFrame) {
        *self.pushed.lock().unwrap() = Some(frame);
    }

    /// The new frame to show now, if there is one: a pushed one first, else the
    /// puller's. Only the newest is kept, so nothing queues.
    pub fn pull(&self) -> Option<RgbaFrame> {
        if let Some(frame) = self.pushed.lock().unwrap().take() {
            return Some(frame);
        }
        self.puller.lock().unwrap().as_ref().and_then(|p| p.pull())
    }
}

/// Bounded recycled pixel-buffer pool so 30-60 fps video decode does not repeatedly
/// `mmap`/`munmap` 8-33 MiB RGBA/BGRA buffers on every frame. Holds up to 12 buffers
/// (capped at 128 MiB total) of the active frame byte length and is cleared when all
/// video elements detach.
static FRAME_BUFFER_POOL: std::sync::LazyLock<Mutex<Vec<Vec<u8>>>> =
    std::sync::LazyLock::new(Default::default);
const MAX_POOLED_FRAME_BUFFERS: usize = 12;
const MAX_POOLED_FRAME_BYTES: usize = 128 * 1024 * 1024;

/// Acquire a recycled, empty `Vec<u8>` with capacity at least `cap` (or allocate one
/// without zero-filling it). Used by pixel-copy paths that overwrite every byte,
/// eliminating an 8–33 MiB `memset(0)` on every video frame.
pub fn take_frame_buffer_empty(cap: usize) -> Vec<u8> {
    if let Ok(mut pool) = FRAME_BUFFER_POOL.lock() {
        if let Some(pos) = pool
            .iter()
            .position(|b| b.capacity() >= cap && b.capacity() <= cap.saturating_mul(2))
        {
            let mut buf = pool.swap_remove(pos);
            buf.clear();
            return buf;
        }
    }
    Vec::with_capacity(cap)
}

/// Acquire a recycled `Vec<u8>` of exact length `len` (or allocate one if the pool has none).
pub fn take_frame_buffer(len: usize) -> Vec<u8> {
    let mut buf = take_frame_buffer_empty(len);
    buf.resize(len, 0);
    buf
}

/// Return a finished video pixel buffer to the pool for reuse on the next decoded frame.
pub fn recycle_frame_buffer(mut buf: Vec<u8>) {
    if buf.capacity() < 64 * 1024 {
        return;
    }
    if let Ok(mut pool) = FRAME_BUFFER_POOL.lock() {
        // Keep only buffers matching the active frame size so resolution switches don't retain stale slabs.
        let cap = buf.capacity();
        pool.retain(|b| b.capacity() == cap);
        let pooled_bytes: usize = pool.iter().map(Vec::capacity).sum();
        if pool.len() < MAX_POOLED_FRAME_BUFFERS
            && pooled_bytes.saturating_add(cap) <= MAX_POOLED_FRAME_BYTES
        {
            buf.clear();
            pool.push(buf);
        }
    }
}

/// Release all pooled video pixel buffers (called when the last video frame is forgotten).
pub fn clear_frame_buffer_pool() {
    if let Ok(mut pool) = FRAME_BUFFER_POOL.lock() {
        pool.clear();
        pool.shrink_to_fit();
    }
}

/// Copy strided BGRA rows (`stride` bytes apart) into a tightly packed BGRA buffer without
/// CPU channel swizzling (uploaded directly into a `Bgra8Unorm` GPU texture).
pub fn copy_bgra_tight(bgra: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let row_bytes = width * 4;
    let total = row_bytes * height;
    if total == 0 {
        return Vec::new();
    }
    let mut out = take_frame_buffer_empty(total);
    if stride == row_bytes {
        out.extend_from_slice(&bgra[..total]);
        return out;
    }
    for row in bgra.chunks(stride).take(height) {
        out.extend_from_slice(&row[..row_bytes]);
    }
    out
}

/// BGRA rows (`stride` bytes apart) to tight RGBA: the copy upload of step 1a.
pub fn bgra_to_rgba(bgra: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let row_bytes = width * 4;
    let mut out = vec![0u8; row_bytes * height];
    for (y, dst_row) in out.chunks_exact_mut(row_bytes).enumerate() {
        let src_row = &bgra[y * stride..y * stride + row_bytes];
        for (dst, src) in dst_row.chunks_exact_mut(4).zip(src_row.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_buffer_pool_reuses_and_clears_buffers() {
        clear_frame_buffer_pool();
        let len = 128 * 1024;
        let buf = take_frame_buffer(len);
        let ptr = buf.as_ptr();
        recycle_frame_buffer(buf);
        let reused = take_frame_buffer(len);
        assert_eq!(reused.len(), len);
        assert_eq!(reused.as_ptr(), ptr, "pooled video frame buffer should reuse allocation");
        recycle_frame_buffer(reused);
        clear_frame_buffer_pool();
    }

    #[test]
    fn frame_buffer_pool_reuses_without_zeroing_and_caps_bytes() {
        clear_frame_buffer_pool();
        let width = 128;
        let height = 128;
        let total = width * height * 4;
        let src = vec![0x5a_u8; total];
        let first = copy_bgra_tight(&src, width, height, width * 4);
        let ptr = first.as_ptr();
        assert_eq!(first, src);
        recycle_frame_buffer(first);
        let second = copy_bgra_tight(&src, width, height, width * 4);
        assert_eq!(second.as_ptr(), ptr);
        assert_eq!(second, src);
        recycle_frame_buffer(second);

        // Byte cap prevents unbounded retention of huge 4K-sized slabs.
        clear_frame_buffer_pool();
        let big = 32 * 1024 * 1024;
        let mut ptrs = Vec::new();
        for _ in 0..6 {
            let b = Vec::with_capacity(big);
            ptrs.push(b.as_ptr());
            recycle_frame_buffer(b);
        }
        let pooled = FRAME_BUFFER_POOL.lock().unwrap().len();
        assert!(pooled <= MAX_POOLED_FRAME_BYTES / big && pooled > 0, "pooled={pooled}");
        clear_frame_buffer_pool();
    }

    #[test]
    fn bgra_rows_with_padding_become_tight_rgba() {
        // 2x2, stride 12 (4 bytes of padding a row).
        let bgra = [
            1, 2, 3, 255, 4, 5, 6, 255, 0, 0, 0, 0, //
            7, 8, 9, 255, 10, 11, 12, 255, 0, 0, 0, 0,
        ];
        assert_eq!(
            bgra_to_rgba(&bgra, 2, 2, 12),
            vec![3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
        let tight = copy_bgra_tight(&bgra, 2, 2, 12);
        assert_eq!(
            tight,
            vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
        let frame = RgbaFrame {
            width: 2,
            height: 2,
            rgba: tight,
            bgra: true,
        };
        assert_eq!(frame.pixel_rgb(0, 0), [3, 2, 1]);
        assert_eq!(frame.pixel_rgb(1, 1), [12, 11, 10]);
    }

    struct Once(Mutex<Option<RgbaFrame>>);
    impl FramePuller for Once {
        fn pull(&self) -> Option<RgbaFrame> {
            self.0.lock().unwrap().take()
        }
    }

    #[test]
    fn a_slot_gives_each_frame_once_newest_first() {
        let frames = VideoFrames::new();
        assert_eq!(frames.pull(), None);
        let frame = |n: u8| RgbaFrame {
            width: 1,
            height: 1,
            rgba: vec![n, n, n, 255],
            bgra: false,
        };
        frames.attach(Box::new(Once(Mutex::new(Some(frame(1))))));
        frames.push(frame(2));
        frames.push(frame(3));
        assert_eq!(frames.pull(), Some(frame(3)), "the newest pushed frame");
        assert_eq!(frames.pull(), Some(frame(1)), "then the puller's");
        assert_eq!(frames.pull(), None);
    }

    #[test]
    fn player_ids_are_unique() {
        let a = next_player_id();
        let b = next_player_id();
        assert_ne!(a, b);
    }
}
