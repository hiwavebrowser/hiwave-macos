//! MSE video frame decoding via VideoToolbox (`MseDecoder` and `decode_shown`).

use rustkit_media::fmp4::Codec;
use rustkit_media::host::RgbaFrame;
use rustkit_media::mse::CodedFrame;

/// An attached MediaSource's video decoder, kept across frames: a run from the same
/// sync frame decodes only its new frames, and a new run reuses the session while the
/// stream's configuration stays the same.
#[cfg(target_os = "macos")]
pub(crate) struct MseDecoder {
    config: Codec,
    vt: rustkit_media::vt::VideoDecoder,
    /// The number of the sync frame the frames fed so far start at, and the frame numbers
    /// of every frame fed in this GOP so any mid-GOP replacement triggers a clean restart.
    sync: u64,
    fed_nrs: Vec<u64>,
    /// How many frames of that GOP were fed.
    fed: usize,
    /// The last time asked for in this GOP, shown or not: what is before it is gone.
    last_pts: f64,
    /// Pictures out and not shown yet (presentation time, picture): with frames
    /// reordered, a picture comes out before the frames shown ahead of it.
    pictures: Vec<(f64, RgbaFrame)>,
    /// The times of pictures let go before they were shown.
    dropped: Vec<f64>,
    /// How many frames were decoded.
    #[cfg(test)]
    decoded: usize,
}

#[cfg(target_os = "macos")]
impl MseDecoder {
    /// Decode the GOP from its sync frame again, flushing VideoToolbox's internal
    /// B-frame reorder DPB so stale reference pictures cannot leak into subsequent decodes.
    fn restart(&mut self) {
        self.vt.flush_discard();
        self.fed = 0;
        self.fed_nrs.clear();
        self.dropped.clear();
        for (_, old) in self.pictures.drain(..) {
            rustkit_media::host::recycle_frame_buffer(old.rgba);
        }
    }

    /// Let go the pictures from before `pts`, and of the rest keep those shown soonest, within the
    /// limits. The one for `pts`, where it is out, is not ahead and does not count.
    fn keep_soonest(&mut self, pts: f64) {
        self.pictures.sort_by(|a, b| a.0.total_cmp(&b.0));
        let past = self.pictures.partition_point(|(t, _)| *t < pts - 1e-3);
        for (_, old) in self.pictures.drain(..past) {
            rustkit_media::host::recycle_frame_buffer(old.rgba);
        }
        let shown = usize::from(self.pictures.first().is_some_and(|(t, _)| (t - pts).abs() < 1e-3));
        let mut bytes = 0usize;
        let fits = self.pictures.iter().skip(shown).enumerate().take(MSE_PICTURES_KEPT).take_while(|(n, (_, picture))| {
            bytes = bytes.saturating_add(picture.rgba.len());
            *n < 2 || bytes <= MSE_PICTURES_BUDGET
        });
        let kept = shown + fits.count();
        for (t, old) in self.pictures.drain(kept..) {
            self.dropped.push(t);
            rustkit_media::host::recycle_frame_buffer(old.rgba);
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) struct MseDecoder;

/// How many decoded pictures and RGBA bytes a [`MseDecoder`] keeps ahead of the shown frame. A
/// reordered stream needs each of them later, and one let go costs decoding its GOP again. So:
/// the most a decoder may hold in H.264 and HEVC, and at 4 bytes a pixel H.264 level 5.1's
/// picture buffer (184,320 macroblocks: five 4K pictures).
#[cfg(target_os = "macos")]
const MSE_PICTURES_KEPT: usize = 16;
#[cfg(target_os = "macos")]
const MSE_PICTURES_BUDGET: usize = 184_320 * 256 * 4;

/// Maximum extra frames to feed ahead of `shown_idx` to flush a reordered P-frame
/// out of VideoToolbox's B-frame DPB before reaching the end of the GOP.
#[cfg(target_os = "macos")]
const MSE_REORDER_AHEAD: usize = 8;
#[cfg(target_os = "macos")]
const _: () = assert!(MSE_PICTURES_KEPT >= MSE_REORDER_AHEAD);

/// The stream does not decode: `MEDIA_ERR_DECODE`.
#[derive(Debug)]
pub(crate) struct Undecodable;

/// The picture `gop` (from a sync frame through the end of its GOP, in decode order)
/// shows at `pts` (decode-order index `shown_idx`), decoded with `decoder` (made, or
/// remade for a new configuration). `Ok(None)`: nothing to show; `Err`: the
/// configuration or a frame does not decode.
#[cfg(target_os = "macos")]
pub(crate) fn decode_shown(
    decoder: &mut Option<MseDecoder>,
    codec: &Codec,
    gop: &[&CodedFrame],
    shown_idx: usize,
    pts: f64,
) -> Result<Option<RgbaFrame>, Undecodable> {
    if !matches!(codec, Codec::Avc(_) | Codec::Hevc(_)) {
        return Ok(None);
    }
    let Some(sync) = gop.first().map(|f| f.nr) else {
        return Ok(None);
    };
    if decoder.as_ref().is_none_or(|d| d.config != *codec) {
        *decoder = None;
        let vt = match codec {
            Codec::Avc(avcc) => rustkit_media::vt::VideoDecoder::h264(avcc),
            Codec::Hevc(hvcc) => rustkit_media::vt::VideoDecoder::hevc(hvcc),
            _ => return Ok(None),
        }
        .map_err(|_| Undecodable)?;
        *decoder = Some(MseDecoder {
            config: codec.clone(),
            vt,
            sync,
            fed_nrs: Vec::new(),
            fed: 0,
            last_pts: f64::NEG_INFINITY,
            pictures: Vec::new(),
            dropped: Vec::new(),
            #[cfg(test)]
            decoded: 0,
        });
    }
    let Some(d) = decoder.as_mut() else {
        return Ok(None);
    };
    let near = |t: f64| (t - pts).abs() < 1e-3;
    // Another GOP, or this one with any fed frame replaced/removed (including mid-GOP).
    let prefix_changed = d.fed > gop.len()
        || gop[..d.fed]
            .iter()
            .zip(&d.fed_nrs)
            .any(|(f, nr)| f.nr != *nr);
    if d.sync != sync || prefix_changed {
        d.sync = sync;
        d.last_pts = f64::NEG_INFINITY;
        d.restart();
    } else if (pts + 1e-3 < d.last_pts || d.dropped.iter().any(|t| near(*t)))
        && !d.pictures.iter().any(|(t, _)| near(*t))
    {
        // Seek backwards within the same GOP, or a picture let go: restart from the sync frame.
        d.restart();
    }
    d.last_pts = pts;
    // Fast hit: already decoded and buffered from a prior B-frame reorder.
    let min_pts = Some(pts - 1e-3);
    if !d.pictures.iter().any(|(t, _)| near(*t)) {
        let need = (shown_idx + 1).min(gop.len());
        let limit = (shown_idx + 1 + MSE_REORDER_AHEAD).min(gop.len());
        while d.fed < need {
            let batch = &gop[d.fed..need.min(d.fed + MSE_PICTURES_KEPT)];
            d.fed += batch.len();
            d.fed_nrs.extend(batch.iter().map(|f| f.nr));
            #[cfg(test)]
            {
                d.decoded += batch.len();
            }
            let res = if batch.len() > 1 {
                d.vt.decode_batch_since(batch, min_pts)
            } else {
                d.vt.decode_since(batch[0], min_pts)
            };
            match res {
                Ok(pictures) => d.pictures.extend(pictures),
                Err(_) => {
                    *decoder = None;
                    return Err(Undecodable);
                }
            }
            d.keep_soonest(pts);
        }
        while d.fed < limit && !d.pictures.iter().any(|(t, _)| near(*t)) {
            let frame = gop[d.fed];
            d.fed += 1;
            d.fed_nrs.push(frame.nr);
            #[cfg(test)]
            {
                d.decoded += 1;
            }
            match d.vt.decode_since(frame, min_pts) {
                Ok(pictures) => d.pictures.extend(pictures),
                Err(_) => {
                    *decoder = None;
                    return Err(Undecodable);
                }
            }
        }
        // Trailing reference frame at the end of a GOP: flush VideoToolbox's DPB.
        if !d.pictures.iter().any(|(t, _)| near(*t)) && d.fed >= gop.len() {
            match d.vt.finish_delayed_frames(min_pts) {
                Ok(pictures) => d.pictures.extend(pictures),
                Err(_) => {
                    *decoder = None;
                    return Err(Undecodable);
                }
            }
        }
    }
    d.keep_soonest(pts);
    // A frame that gave no picture shows nothing: a later one stays for its own time.
    let Some(at) = d.pictures.iter().position(|(t, _)| near(*t)) else {
        return Ok(None);
    };
    // Moved out, not cloned: 8 to 33 MiB on every frame.
    Ok(Some(d.pictures.remove(at).1))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn decode_shown(
    _: &mut Option<MseDecoder>,
    _: &Codec,
    _: &[&CodedFrame],
    _: usize,
    _: f64,
) -> Result<Option<RgbaFrame>, Undecodable> {
    Ok(None)
}

#[cfg(all(test, target_os = "macos"))]
#[path = "tests/mse_decode_tests.rs"]
mod tests;
