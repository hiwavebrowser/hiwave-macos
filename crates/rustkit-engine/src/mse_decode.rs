//! MSE video frame decoding via VideoToolbox (`MseDecoder` and `decode_shown`).

use rustkit_media::fmp4::Codec;
use rustkit_media::host::RgbaFrame;
use rustkit_media::mse::CodedFrame;
#[cfg(target_os = "macos")]
use rustkit_media::pictures::{Next, Pictures, MOST_BYTES, NONE_AHEAD};
#[cfg(target_os = "macos")]
use rustkit_media::vt::{VideoDecoder, VtError};

/// An attached MediaSource's video decoder, kept across frames: a run from the same sync frame decodes
/// only its new frames, and a new run reuses the session while the stream's configuration stays the same.
#[cfg(target_os = "macos")]
pub(crate) struct MseDecoder {
    config: Codec,
    vt: rustkit_media::vt::VideoDecoder,
    pictures: Pictures<RgbaFrame>,
    /// How many frames were decoded.
    #[cfg(test)]
    decoded: usize,
}

#[cfg(target_os = "macos")]
impl MseDecoder {
    /// How many bytes the pictures take that are decoded and not shown yet.
    pub(crate) fn held(&self) -> usize {
        self.pictures.held()
    }

    /// The picture shown last is that of the frame at `pts`.
    pub(crate) fn shows(&self, pts: f64) -> bool {
        self.pictures.shows(pts)
    }

    fn new(config: &Codec) -> Result<Option<MseDecoder>, VtError> {
        let vt = match config {
            Codec::Avc(avcc) => VideoDecoder::h264(avcc)?,
            Codec::Hevc(hvcc) => VideoDecoder::hevc(hvcc)?,
            _ => return Ok(None),
        };
        Ok(Some(MseDecoder {
            config: config.clone(),
            vt,
            pictures: Pictures::default(),
            #[cfg(test)]
            decoded: 0,
        }))
    }

    /// Decode what the picture shown at `now` needs.
    fn decode(&mut self, now: f64) -> Result<(), VtError> {
        loop {
            match self.pictures.next(now, NONE_AHEAD) {
                Next::Decode { frames, keep_from, fresh } => {
                    if fresh {
                        // Of the frames before, nothing is wanted.
                        self.vt.finish_delayed_frames(Some(f64::INFINITY))?;
                    }
                    #[cfg(test)]
                    {
                        self.decoded += frames.len();
                    }
                    let frames: Vec<&CodedFrame> = frames.iter().collect();
                    self.pictures.decoded(self.vt.decode_batch_since(&frames, Some(keep_from - 1e-3))?);
                }
                Next::Finish => {
                    self.pictures.decoded(self.vt.finish_delayed_frames(Some(now - 1e-3))?);
                    self.pictures.finished();
                }
                Next::Wait => return Ok(()),
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) struct MseDecoder;

#[cfg(not(target_os = "macos"))]
impl MseDecoder {
    pub(crate) fn held(&self) -> usize {
        0
    }

    pub(crate) fn shows(&self, _: f64) -> bool {
        false
    }
}

/// The stream does not decode: `MEDIA_ERR_DECODE`.
#[derive(Debug)]
pub(crate) struct Undecodable;

/// The picture of `gop` (from a sync frame through the end of its GOP, in decode order) shown at
/// `now`, decoded with `decoder` (made, or remade for a new configuration). `held`: the bytes the page's
/// other videos have decoded. `Ok(None)`: nothing new to show ([`MseDecoder::shows`]: it is shown already); `Err`: the configuration or a frame does
/// not decode.
#[cfg(target_os = "macos")]
pub(crate) fn decode_shown(
    decoder: &mut Option<MseDecoder>,
    codec: &Codec,
    gop: &[&CodedFrame],
    now: f64,
    held: usize,
) -> Result<Option<RgbaFrame>, Undecodable> {
    let mut d = match decoder.take().filter(|d| d.config == *codec) {
        Some(d) => d,
        None => match MseDecoder::new(codec).map_err(|_| Undecodable)? {
            Some(d) => d,
            None => return Ok(None),
        },
    };
    d.pictures.set_room(MOST_BYTES.saturating_sub(held));
    d.pictures.hand_over(gop.iter().copied().cloned().collect(), now);
    // One that failed is not used again.
    d.decode(now).map_err(|_| Undecodable)?;
    let shown = d.pictures.show(now);
    d.pictures.leave_frames();
    *decoder = Some(d);
    Ok(shown.map(|(_, picture)| picture))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn decode_shown(
    _: &mut Option<MseDecoder>,
    _: &Codec,
    _: &[&CodedFrame],
    _: f64,
    _: usize,
) -> Result<Option<RgbaFrame>, Undecodable> {
    Ok(None)
}

#[cfg(all(test, target_os = "macos"))]
#[path = "tests/mse_decode_tests.rs"]
mod tests;
