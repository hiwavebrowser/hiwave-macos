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
    /// The decode time of the sync frame the frames fed so far start at.
    sync_dts: f64,
    /// How many frames of that GOP were fed.
    fed: usize,
    /// Presentation time of the last frame shown from this GOP (detects backward seeks).
    last_pts: f64,
    /// Pictures out and not shown yet (presentation time, picture): with frames
    /// reordered, a picture comes out before the frames shown ahead of it.
    pictures: Vec<(f64, RgbaFrame)>,
    /// How many frames were decoded.
    #[cfg(test)]
    decoded: usize,
}

#[cfg(not(target_os = "macos"))]
pub(crate) struct MseDecoder;

/// How many decoded pictures and RGBA bytes a [`MseDecoder`] keeps ahead of the shown frame.
#[cfg(target_os = "macos")]
const MSE_PICTURES_KEPT: usize = 6;
#[cfg(target_os = "macos")]
const MSE_PICTURES_BUDGET: usize = 32 << 20;

/// Maximum extra frames to feed ahead of `shown_idx` to flush a reordered P-frame
/// out of VideoToolbox's B-frame DPB before reaching the end of the GOP.
#[cfg(target_os = "macos")]
const MSE_REORDER_AHEAD: usize = 8;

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
    let Some(sync_dts) = gop.first().map(|f| f.dts) else {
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
            sync_dts,
            fed: 0,
            last_pts: f64::NEG_INFINITY,
            pictures: Vec::new(),
            #[cfg(test)]
            decoded: 0,
        });
    }
    let Some(d) = decoder.as_mut() else {
        return Ok(None);
    };
    let near = |t: f64| (t - pts).abs() < 1e-3;
    if d.sync_dts != sync_dts {
        d.sync_dts = sync_dts;
        d.fed = 0;
        d.last_pts = f64::NEG_INFINITY;
        for (_, old) in d.pictures.drain(..) {
            rustkit_media::host::recycle_frame_buffer(old.rgba);
        }
    } else if (pts + 1e-3 < d.last_pts || d.fed > gop.len())
        && !d.pictures.iter().any(|(t, _)| near(*t))
    {
        // Seek backwards within the same GOP or evicted frames: restart from the sync frame.
        d.fed = 0;
        for (_, old) in d.pictures.drain(..) {
            rustkit_media::host::recycle_frame_buffer(old.rgba);
        }
    }
    // Fast hit: already decoded and buffered from a prior B-frame reorder.
    let min_pts = Some(pts - 1e-3);
    if !d.pictures.iter().any(|(t, _)| near(*t)) {
        let need = (shown_idx + 1).min(gop.len());
        let limit = (shown_idx + 1 + MSE_REORDER_AHEAD).min(gop.len());
        if d.fed < need {
            let batch = &gop[d.fed..need];
            d.fed = need;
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
        }
        while d.fed < limit && !d.pictures.iter().any(|(t, _)| near(*t)) {
            let frame = gop[d.fed];
            d.fed += 1;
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
    let Some(at) = d
        .pictures
        .iter()
        .position(|(t, _)| near(*t))
        .or_else(|| (!d.pictures.is_empty()).then(|| d.pictures.len() - 1))
    else {
        return Ok(None);
    };
    let picture = d.pictures.swap_remove(at).1;
    d.last_pts = pts;
    let mut i = 0;
    while i < d.pictures.len() {
        if d.pictures[i].0 <= pts + 1e-3 {
            let (_, old) = d.pictures.swap_remove(i);
            rustkit_media::host::recycle_frame_buffer(old.rgba);
        } else {
            i += 1;
        }
    }
    if d.pictures.len() > 1 {
        d.pictures.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let mut kept_bytes = 0usize;
    let mut keep_n = 0usize;
    for (_, pic) in &d.pictures {
        let bytes = pic.rgba.len();
        if keep_n >= MSE_PICTURES_KEPT
            || (keep_n >= 2 && kept_bytes.saturating_add(bytes) > MSE_PICTURES_BUDGET)
        {
            break;
        }
        kept_bytes = kept_bytes.saturating_add(bytes);
        keep_n += 1;
    }
    for (_, old) in d.pictures.drain(keep_n..) {
        rustkit_media::host::recycle_frame_buffer(old.rgba);
    }
    Ok(Some(picture))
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
