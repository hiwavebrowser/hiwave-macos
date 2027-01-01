//! The decoder of a MediaSource's video ([`rustkit_media::decoding`]): VideoToolbox.

use rustkit_media::decoding::{Decoded, Decoder, Decoding};
use rustkit_media::fmp4::Codec;
use rustkit_media::host::RgbaFrame;
use rustkit_media::mse::CodedFrame;

/// An attached MediaSource's video decoder with its pictures.
pub(crate) type MseDecoder = Decoding<VideoToolbox>;

/// The session, kept while the stream's configuration stays the same.
#[derive(Default)]
pub(crate) struct VideoToolbox {
    #[cfg(target_os = "macos")]
    session: Option<(Codec, rustkit_media::vt::VideoDecoder)>,
}

#[cfg(target_os = "macos")]
impl Decoder for VideoToolbox {
    type Picture = RgbaFrame;

    fn decode(&mut self, codec: &Codec, frames: &[CodedFrame], keep_from: f64, fresh: bool) -> Decoded<RgbaFrame> {
        use rustkit_media::decoding::Undecodable;
        use rustkit_media::vt::VideoDecoder;
        let mut pictures = Vec::new();
        if self.session.as_ref().is_some_and(|(config, _)| config == codec) {
            if fresh {
                self.finish(f64::INFINITY)?;
            }
        } else {
            if !fresh {
                pictures = self.finish(keep_from)?;
            }
            self.session = None;
            let vt = match codec {
                Codec::Avc(avcc) => VideoDecoder::h264(avcc),
                Codec::Hevc(hvcc) => VideoDecoder::hevc(hvcc),
                _ => return Ok(pictures),
            };
            self.session = Some((codec.clone(), vt.map_err(|_| Undecodable)?));
        }
        if let Some((_, vt)) = &mut self.session {
            let frames: Vec<&CodedFrame> = frames.iter().collect();
            pictures.extend(vt.decode_batch_since(&frames, Some(keep_from)).map_err(|_| Undecodable)?);
        }
        Ok(pictures)
    }

    fn finish(&mut self, keep_from: f64) -> Decoded<RgbaFrame> {
        let Some((_, vt)) = &mut self.session else { return Ok(Vec::new()) };
        vt.finish_delayed_frames(Some(keep_from)).map_err(|_| rustkit_media::decoding::Undecodable)
    }
}

/// No decoder: no pictures.
#[cfg(not(target_os = "macos"))]
impl Decoder for VideoToolbox {
    type Picture = RgbaFrame;

    fn decode(&mut self, _: &Codec, _: &[CodedFrame], _: f64, _: bool) -> Decoded<RgbaFrame> {
        Ok(Vec::new())
    }

    fn finish(&mut self, _: f64) -> Decoded<RgbaFrame> {
        Ok(Vec::new())
    }
}

#[cfg(all(test, target_os = "macos"))]
#[path = "tests/mse_decode_tests.rs"]
mod tests;
