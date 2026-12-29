//! The main-thread `MediaHost` (MEDIA-AVF Milestone 1 step 3, `docs/design/MEDIA_AVF.md`
//! §3.2 as amended 2026-11-19, and §3.3).
//!
//! `AVPlayer` and `AVPlayerItem` are main-thread only (`NS_SWIFT_UI_ACTOR`; objc2 makes
//! them `MainThreadOnly`). So every player lives here, on the main thread: [`AvfHost`]
//! dispatches each [`Command`] onto the main queue, where the host runs it against its
//! players, then reads the player and leaves a [`Snapshot`] for the engine to drain. While
//! an item's status is unknown, a short main-queue timer keeps reading it.
//!
//! There is no KVO and no callback into engine state: the host reads properties
//! (`status`, `timeControlStatus`, `currentTime`, `duration`, `presentationSize`,
//! `loadedTimeRanges`) and the engine decides what they mean. Step 4: play, pause, rate,
//! volume and zero-tolerance seeks; the host keeps reading a playing player (and one
//! with a seek out) on the same timer, and counts the seeks that completed.
//!
//! Frames (§3.3, step 1a): each player has an `AVPlayerItemVideoOutput` whose buffers are
//! IOSurface-backed BGRA. The output is `Send + Sync`, so it is handed to the player's
//! [`VideoFrames`] when the player is created, and the engine pulls from it on its own
//! thread, never on the main thread: `hasNewPixelBufferForItemTime` /
//! `copyPixelBufferForItemTime` at the item time for now, then a copy into RGBA.
//!
//! The main queue has to drain: in the app it is AppKit's main thread. A test needs a
//! `main` that runs the run loop (`tests/media_host.rs`, `harness = false`).

use crate::avf::Feed;
use crate::host::{
    copy_bgra_tight, Command, FramePuller, ItemStatus, MediaBackend, PlayerId, RgbaFrame, Snapshot,
};
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_av_foundation::{
    AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput, AVPlayerTimeControlStatus,
    AVURLAsset, NSValueAVFoundationExtensions,
};
use objc2_core_foundation::CFString;
use objc2_core_video::{
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Fast poll cadence while an item is loading or a seek is in flight.
const POLL_FAST: Duration = Duration::from_millis(16);

/// Steady-state playback poll cadence: frames are pulled independently at full
/// refresh via `OutputPuller::pull()`, so 50 ms keeps `currentTime`/`ended`
/// well ahead of HTML's 250 ms `timeupdate` cadence with 2.5x fewer wakes.
const POLL_PLAYING: Duration = Duration::from_millis(50);

/// The snapshots waiting for the engine, by player. Shared by the host's main-thread
/// work (which adds) and the engine (which drains).
type Outbox = Arc<Mutex<HashMap<PlayerId, Vec<Snapshot>>>>;

/// The engine's handle on the main-thread host. Cheap to share; every view of an
/// engine can use one.
#[derive(Default)]
pub struct AvfHost {
    outbox: Outbox,
}

impl AvfHost {
    pub fn new() -> AvfHost {
        AvfHost::default()
    }
}

impl MediaBackend for AvfHost {
    fn send(&self, command: Command) {
        let outbox = self.outbox.clone();
        DispatchQueue::main().exec_async(move || {
            let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
            run(command, &outbox, mtm);
        });
    }

    fn drain(&self, player: PlayerId) -> Vec<Snapshot> {
        self.outbox
            .lock()
            .unwrap()
            .remove(&player)
            .unwrap_or_default()
    }
}

/// One player on the main thread.
struct HostPlayer {
    player: Retained<AVPlayer>,
    output: Retained<AVPlayerItemVideoOutput>,
    item: Option<Retained<AVPlayerItem>>,
    /// Kept alive with the item: the resource loader holds its delegate weakly.
    feed: Option<Arc<Feed>>,
    answered: u64,
    /// A timer read is queued.
    polling: bool,
    /// Seeks sent, and those completed.
    seeks_sent: u64,
    seeks: u64,
    /// `playbackRate` and whether script asked to play.
    rate: f32,
    playing: bool,
}

thread_local! {
    /// The players, on the main thread (only the main queue's work touches this).
    static PLAYERS: RefCell<HashMap<PlayerId, HostPlayer>> = RefCell::new(HashMap::new());
}

/// The pixel-buffer attributes of §3.3: IOSurface-backed, Metal-compatible BGRA.
fn output_attributes() -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: CFString and NSString are toll-free bridged; the keys are static.
    let key = |k: &'static CFString| -> &'static NSString {
        unsafe { &*(k as *const CFString as *const NSString) }
    };
    let (format, metal, surface) = unsafe {
        (
            key(kCVPixelBufferPixelFormatTypeKey),
            key(kCVPixelBufferMetalCompatibilityKey),
            key(kCVPixelBufferIOSurfacePropertiesKey),
        )
    };
    let format_value = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
    let metal_value = NSNumber::new_bool(true);
    let surface_value: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
    let values: [&AnyObject; 3] = [&format_value, &metal_value, &surface_value];
    NSDictionary::from_slices(&[format, metal, surface], &values)
}

fn run(command: Command, outbox: &Outbox, mtm: MainThreadMarker) {
    let id = command.player();
    match command {
        Command::Create { frames, .. } => {
            let player = unsafe { AVPlayer::new(mtm) };
            let output = unsafe {
                AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
                    AVPlayerItemVideoOutput::alloc(),
                    Some(&output_attributes()),
                )
            };
            frames.attach(Box::new(OutputPuller {
                output: output.clone(),
            }));
            PLAYERS.with(|p| {
                p.borrow_mut().insert(
                    id,
                    HostPlayer {
                        player,
                        output,
                        item: None,
                        feed: None,
                        answered: 0,
                        polling: false,
                        seeks_sent: 0,
                        seeks: 0,
                        rate: 1.0,
                        playing: false,
                    },
                )
            });
        }
        Command::Load { feed, .. } => {
            PLAYERS.with(|p| {
                let mut players = p.borrow_mut();
                let Some(host) = players.get_mut(&id) else {
                    return;
                };
                teardown_item(host);
                let asset: Retained<AVURLAsset> = feed.asset("player");
                let item = unsafe { AVPlayerItem::playerItemWithAsset(&asset, mtm) };
                unsafe {
                    item.addOutput(&host.output);
                    host.player.replaceCurrentItemWithPlayerItem(Some(&item));
                }
                host.item = Some(item);
                host.feed = Some(feed);
            });
        }
        Command::Destroy { .. } => {
            let gone = PLAYERS.with(|p| p.borrow_mut().remove(&id));
            if let Some(mut host) = gone {
                unsafe {
                    host.player.pause();
                    host.player.replaceCurrentItemWithPlayerItem(None);
                }
                teardown_item(&mut host);
            }
            outbox.lock().unwrap().remove(&id);
            return;
        }
        Command::Play { .. } | Command::Pause { .. } | Command::Rate { .. } => {
            PLAYERS.with(|p| {
                let mut players = p.borrow_mut();
                let Some(host) = players.get_mut(&id) else {
                    return;
                };
                match command {
                    Command::Play { .. } => host.playing = true,
                    Command::Pause { .. } => host.playing = false,
                    Command::Rate { rate, .. } => host.rate = rate as f32,
                    _ => {}
                }
                unsafe {
                    // Playing again after the end starts over only through a seek the
                    // engine sends: the item stays at its end otherwise.
                    host.player.setDefaultRate(host.rate);
                    if host.playing {
                        host.player.setRate(host.rate);
                    } else {
                        host.player.pause();
                    }
                }
            });
        }
        Command::Volume { volume, .. } => {
            PLAYERS.with(|p| {
                if let Some(host) = p.borrow().get(&id) {
                    unsafe { host.player.setVolume(volume.clamp(0.0, 1.0) as f32) };
                }
            });
        }
        Command::Seek { time, .. } => {
            PLAYERS.with(|p| {
                let mut players = p.borrow_mut();
                let Some(host) = players.get_mut(&id) else {
                    return;
                };
                host.seeks_sent += 1;
                let outbox = outbox.clone();
                // AVFoundation calls the handler on a queue of its own: the count moves
                // on the main queue, where the players live.
                let done = block2::RcBlock::new(move |_finished: objc2::runtime::Bool| {
                    let outbox = outbox.clone();
                    DispatchQueue::main().exec_async(move || {
                        PLAYERS.with(|p| {
                            if let Some(host) = p.borrow_mut().get_mut(&id) {
                                host.seeks += 1;
                            }
                        });
                        report(id, &outbox);
                    });
                });
                unsafe {
                    let zero = objc2_core_media::kCMTimeZero;
                    host.player
                        .seekToTime_toleranceBefore_toleranceAfter_completionHandler(
                            objc2_core_media::CMTime::with_seconds(time.max(0.0), 600),
                            zero,
                            zero,
                            &done,
                        );
                }
            });
        }
    }
    PLAYERS.with(|p| {
        if let Some(host) = p.borrow_mut().get_mut(&id) {
            host.answered += 1;
        }
    });
    report(id, outbox);
}

/// Detach the video output, cancel asset loading, and fail any pending
/// resource-loader requests so AVFoundation frees the old item/asset promptly.
fn teardown_item(host: &mut HostPlayer) {
    if let Some(feed) = host.feed.take() {
        feed.cancel();
    }
    if let Some(item) = host.item.take() {
        // SAFETY: called on the main thread where `host.item` and `host.output` live.
        unsafe {
            item.removeOutput(&host.output);
            item.asset().cancelLoading();
        }
    }
}

/// Read `id` and leave its snapshot; while its item is loading, read it again soon.
fn report(id: PlayerId, outbox: &Outbox) {
    let snapshot = PLAYERS.with(|p| {
        let mut players = p.borrow_mut();
        let host = players.get_mut(&id)?;
        let snapshot = read(id, host);
        let fast_needed = snapshot.status == ItemStatus::Loading || host.seeks < host.seeks_sent;
        let playing_live = host.playing && !snapshot.ended;
        let delay = if fast_needed {
            Some(POLL_FAST)
        } else if playing_live {
            Some(POLL_PLAYING)
        } else {
            None
        };
        let next_poll = delay.filter(|_| !host.polling);
        if next_poll.is_some() {
            host.polling = true;
        }
        Some((snapshot, next_poll))
    });
    let Some((snapshot, next_poll)) = snapshot else {
        return;
    };
    outbox.lock().unwrap().entry(id).or_default().push(snapshot);
    if let Some(interval) = next_poll {
        let outbox = outbox.clone();
        let when = DispatchTime::try_from(interval).unwrap_or(DispatchTime::NOW);
        let _ = DispatchQueue::main().after(when, move || {
            PLAYERS.with(|p| {
                if let Some(host) = p.borrow_mut().get_mut(&id) {
                    host.polling = false;
                }
            });
            report(id, &outbox);
        });
    }
}

fn finite(seconds: f64) -> Option<f64> {
    seconds.is_finite().then_some(seconds)
}

/// The player's properties now. Main thread.
fn read(id: PlayerId, host: &HostPlayer) -> Snapshot {
    let control = unsafe { host.player.timeControlStatus() };
    let mut snapshot = Snapshot {
        player: id,
        answered: host.answered,
        paused: control == AVPlayerTimeControlStatus::Paused,
        waiting: control == AVPlayerTimeControlStatus::WaitingToPlayAtSpecifiedRate,
        seeks: host.seeks,
        ..Snapshot::default()
    };
    let Some(item) = &host.item else {
        return snapshot;
    };
    unsafe {
        snapshot.status = match item.status() {
            AVPlayerItemStatus::ReadyToPlay => ItemStatus::Ready,
            AVPlayerItemStatus::Failed => ItemStatus::Failed,
            _ => ItemStatus::Loading,
        };
        snapshot.current_time = finite(item.currentTime().seconds()).unwrap_or(0.0);
        snapshot.duration = finite(item.duration().seconds());
        // Stopped at its end (the player pauses there: `actionAtItemEnd` is `pause`).
        snapshot.ended = snapshot.paused
            && host.playing
            && snapshot
                .duration
                .is_some_and(|d| d > 0.0 && snapshot.current_time >= d - 1e-3);
        let size = item.presentationSize();
        if size.width > 0.0 && size.height > 0.0 {
            snapshot.natural_size = Some((size.width, size.height));
        }
        let ranges = item.loadedTimeRanges();
        snapshot.loaded = (0..ranges.count())
            .filter_map(|i| {
                let range = ranges.objectAtIndex(i).CMTimeRangeValue();
                let start = finite(range.start.seconds())?;
                let length = finite(range.duration.seconds())?;
                Some((start, start + length))
            })
            .collect();
    }
    snapshot
}

extern "C" {
    fn mach_absolute_time() -> u64;
}

/// A player's output, read off the main thread (§3.2: `AVPlayerItemVideoOutput` is
/// `NS_SWIFT_SENDABLE`).
struct OutputPuller {
    output: Retained<AVPlayerItemVideoOutput>,
}

impl FramePuller for OutputPuller {
    fn pull(&self) -> Option<RgbaFrame> {
        objc2::rc::autoreleasepool(|_| unsafe {
            // The item time to show now (the current time while paused).
            let now = self
                .output
                .itemTimeForMachAbsoluteTime(mach_absolute_time() as i64);
            if !self.output.hasNewPixelBufferForItemTime(now) {
                return None;
            }
            let buffer = self
                .output
                .copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut())?;
            if CVPixelBufferGetPixelFormatType(&buffer) != kCVPixelFormatType_32BGRA {
                return None;
            }
            if CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
                return None;
            }
            let width = CVPixelBufferGetWidth(&buffer);
            let height = CVPixelBufferGetHeight(&buffer);
            let stride = CVPixelBufferGetBytesPerRow(&buffer);
            let base = CVPixelBufferGetBaseAddress(&buffer) as *const u8;
            let frame =
                (!base.is_null() && width > 0 && height > 0 && stride >= width * 4).then(|| {
                    // SAFETY: the buffer is locked, and holds `height` rows of `stride` bytes.
                    let bytes = std::slice::from_raw_parts(base, stride * height);
                    RgbaFrame {
                        width: width as u32,
                        height: height as u32,
                        rgba: copy_bgra_tight(bytes, width, height, stride),
                        bgra: true,
                    }
                });
            CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
            frame
        })
    }
}
