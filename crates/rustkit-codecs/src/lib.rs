//! # RustKit Codecs
//!
//! Minimal image codec layer used by RustKit to remove the large `image` crate dependency.
//!
//! Current support:
//! - PNG (via `png` crate)
//! - JPEG (via `jpeg-decoder` crate)
//! - GIF (static + animated via `gif` crate)
//! - WebP (via `image-webp`)
//! - AVIF (macOS ImageIO; see [`avif`])

use thiserror::Error;

pub mod avif;
pub use avif::{avif_decoded, avif_dimensions, decode_avif, is_avif};

/// The most pixels [`decode_any`] decodes for an AVIF, as the engine's image limit.
pub const AVIF_MAX_PIXELS: u64 = 16_384 * 16_384;

/// Supported image formats (detected by magic bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Avif,
    Bmp,
    Ico,
    Unknown,
}

/// Errors that can occur during decoding.
#[derive(Error, Debug)]
pub enum CodecError {
    #[error("Unsupported image format: {0:?}")]
    Unsupported(ImageFormat),

    #[error("Invalid image data: {0}")]
    Invalid(String),

    #[error("Decode error: {0}")]
    Decode(String),
}

/// A simple RGBA8 image buffer.
#[derive(Debug, Clone)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    data: Vec<u8>, // RGBA8, row-major
}

impl RgbaImage {
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        Self {
            width,
            height,
            data: vec![0u8; len],
        }
    }

    pub fn from_rgba8(width: u32, height: u32, data: Vec<u8>) -> Result<Self, CodecError> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if data.len() != expected {
            return Err(CodecError::Invalid(format!(
                "RGBA buffer length mismatch: got {}, expected {}",
                data.len(),
                expected
            )));
        }
        Ok(Self { width, height, data })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    pub fn pixels_mut(&mut self) -> impl Iterator<Item = &mut [u8]> {
        self.data.chunks_exact_mut(4)
    }
}

/// One decoded animation frame.
#[derive(Debug, Clone)]
pub struct Frame {
    pub image: RgbaImage,
    pub delay_ms: u32,
}

/// Decoded output (static or animated).
#[derive(Debug, Clone)]
pub enum Decoded {
    Static(RgbaImage),
    Animated(Vec<Frame>),
}

/// Detect image format by magic bytes (best-effort).
pub fn detect_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::WebP);
    }
    if is_avif(bytes) {
        return Some(ImageFormat::Avif);
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some(ImageFormat::Bmp);
    }
    if bytes.len() >= 4 && &bytes[..4] == b"\x00\x00\x01\x00" {
        return Some(ImageFormat::Ico);
    }
    None
}

/// The width and height an image's header declares, before any pixel is decoded or a pixel buffer
/// is made. For a GIF, the canvas.
pub fn dimensions(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    let decode = |e: &dyn std::fmt::Display| CodecError::Decode(e.to_string());
    match detect_format(bytes).unwrap_or(ImageFormat::Unknown) {
        ImageFormat::Png => {
            let reader = png::Decoder::new(bytes).read_info().map_err(|e| decode(&e))?;
            Ok(reader.info().size())
        }
        ImageFormat::Jpeg => {
            let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
            decoder.read_info().map_err(|e| decode(&e))?;
            let info = decoder.info().ok_or_else(|| CodecError::Decode("Missing JPEG info".into()))?;
            Ok((u32::from(info.width), u32::from(info.height)))
        }
        ImageFormat::WebP => {
            let decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).map_err(|e| decode(&e))?;
            Ok(decoder.dimensions())
        }
        ImageFormat::Gif => {
            let decoder = gif::DecodeOptions::new().read_info(std::io::Cursor::new(bytes)).map_err(|e| decode(&e))?;
            Ok((u32::from(decoder.width()), u32::from(decoder.height())))
        }
        ImageFormat::Avif => avif_dimensions(bytes),
        other => Err(CodecError::Unsupported(other)),
    }
}

/// Decode image bytes into RGBA8 (static or animated).
pub fn decode_any(bytes: &[u8]) -> Result<Decoded, CodecError> {
    let fmt = detect_format(bytes).unwrap_or(ImageFormat::Unknown);
    match fmt {
        ImageFormat::Png => Ok(Decoded::Static(decode_png(bytes)?)),
        ImageFormat::Jpeg => Ok(Decoded::Static(decode_jpeg(bytes)?)),
        ImageFormat::Gif => Ok(Decoded::Animated(decode_gif(bytes, u64::MAX)?)),
        ImageFormat::WebP => Ok(Decoded::Static(decode_webp(bytes)?)),
        ImageFormat::Avif => Ok(Decoded::Static(decode_avif(bytes, AVIF_MAX_PIXELS)?)),
        ImageFormat::Bmp | ImageFormat::Ico | ImageFormat::Unknown => {
            Err(CodecError::Unsupported(fmt))
        }
    }
}

/// Encode RGBA8 (`width` x `height`, row-major, not premultiplied) as a PNG:
/// 8 bits per channel, colour type 6, as Chrome writes `toDataURL`.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, CodecError> {
    let expected = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
    if width == 0 || height == 0 || expected != Some(rgba.len()) {
        return Err(CodecError::Invalid(format!("{width}x{height} image with {} bytes", rgba.len())));
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| CodecError::Invalid(e.to_string()))?;
        writer.write_image_data(rgba).map_err(|e| CodecError::Invalid(e.to_string()))?;
    }
    Ok(out)
}

pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage, CodecError> {
    let mut decoder = png::Decoder::new(bytes);
    // Expand palette/gray to RGB, add alpha, strip 16-bit.
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);

    let mut reader = decoder
        .read_info()
        .map_err(|e| CodecError::Decode(e.to_string()))?;

    let mut buf = vec![0; reader.output_buffer_size()];
    let output = reader
        .next_frame(&mut buf)
        .map_err(|e| CodecError::Decode(e.to_string()))?;

    // A subframe may occupy only part of the canvas-sized decode buffer.
    buf.truncate(output.buffer_size());

    let width = output.width;
    let height = output.height;

    let rgba = match output.color_type {
        png::ColorType::Rgba => {
            buf.shrink_to_fit();
            buf
        }
        png::ColorType::Rgb => rgb_to_rgba(buf, 255),
        png::ColorType::GrayscaleAlpha => gray_alpha_to_rgba(buf),
        png::ColorType::Grayscale => gray_to_rgba(buf, 255),
        // After EXPAND, Indexed should not appear, but keep a guard.
        png::ColorType::Indexed => {
            return Err(CodecError::Decode(
                "Indexed PNG remained after EXPAND".to_string(),
            ))
        }
    };

    RgbaImage::from_rgba8(width, height, rgba)
}

/// Decode a WebP still image (lossy or lossless) to RGBA8.
///
/// Detection existed without decoding: `detect_format` returned `WebP` and
/// `decode_any` then returned `Unsupported` — so every WebP on the web
/// failed with a message that read like a missing feature rather than a
/// missing decoder. eBay serves every listing photo as WebP; a live session
/// (2026-08-07) produced 82 of these on one page.
///
/// Animated WebP decodes its first frame here rather than erroring: a still
/// frame is closer to right than a hole, and the animation path belongs with
/// the GIF-style `Decoded::Animated` work, not this bundle.
pub fn decode_webp(bytes: &[u8]) -> Result<RgbaImage, CodecError> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|e| CodecError::Decode(e.to_string()))?;
    let (width, height) = decoder.dimensions();
    let has_alpha = decoder.has_alpha();

    let mut buf = vec![0u8; decoder.output_buffer_size().ok_or_else(|| {
        CodecError::Decode("WebP dimensions overflow the output buffer size".to_string())
    })?];
    decoder
        .read_image(&mut buf)
        .map_err(|e| CodecError::Decode(e.to_string()))?;

    // image-webp emits RGB8 or RGBA8 depending on the alpha channel; the
    // engine's texture path is RGBA8 only.
    let rgba = if has_alpha { buf } else { rgb_to_rgba(buf, 255) };
    RgbaImage::from_rgba8(width, height, rgba)
}

pub fn decode_jpeg(bytes: &[u8]) -> Result<RgbaImage, CodecError> {
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    let pixels = decoder
        .decode()
        .map_err(|e| CodecError::Decode(e.to_string()))?;
    let info = decoder
        .info()
        .ok_or_else(|| CodecError::Decode("Missing JPEG info".into()))?;

    let width = info.width as u32;
    let height = info.height as u32;

    // jpeg-decoder outputs RGB (or grayscale). Treat grayscale as RGB.
    let rgba = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => rgb_to_rgba(pixels, 255),
        jpeg_decoder::PixelFormat::L8 => gray_to_rgba(pixels, 255),
        other => {
            return Err(CodecError::Decode(format!(
                "Unsupported JPEG pixel format: {:?}",
                other
            )))
        }
    };

    RgbaImage::from_rgba8(width, height, rgba)
}

/// The most a GIF's frames may take decoded. Each is held whole; a longer animation keeps the
/// frames that fit.
const GIF_FRAMES_MAX_BYTES: u64 = 512 << 20;

/// Decode every frame of a GIF, each of at most `max_pixels` (a frame may be larger than the canvas
/// its header declares).
pub fn decode_gif(bytes: &[u8], max_pixels: u64) -> Result<Vec<Frame>, CodecError> {
    decode_gif_within(bytes, max_pixels, GIF_FRAMES_MAX_BYTES)
}

fn decode_gif_within(bytes: &[u8], max_pixels: u64, max_bytes: u64) -> Result<Vec<Frame>, CodecError> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts
        .read_info(std::io::Cursor::new(bytes))
        .map_err(|e| CodecError::Decode(e.to_string()))?;

    let mut frames = Vec::new();
    let mut held = 0u64;
    while let Some(info) = decoder.next_frame_info().map_err(|e| CodecError::Decode(e.to_string()))? {
        let (width, height, delay) = (u32::from(info.width), u32::from(info.height), info.delay);
        // Before the frame's pixels are read.
        let pixels = u64::from(width) * u64::from(height);
        if pixels > max_pixels {
            return Err(CodecError::Invalid(format!("a {width}x{height} GIF frame is too large")));
        }
        held += pixels * 4;
        if held > max_bytes && !frames.is_empty() {
            break;
        }
        let mut rgba = vec![0u8; decoder.buffer_size()];
        decoder.read_into_buffer(&mut rgba).map_err(|e| CodecError::Decode(e.to_string()))?;
        let image = RgbaImage::from_rgba8(width, height, rgba)?;
        // Delay is in 1/100s units. Convert to ms, minimum 10ms.
        let delay_ms = u32::from(delay).saturating_mul(10).max(10);
        frames.push(Frame { image, delay_ms });
    }

    if frames.is_empty() {
        return Err(CodecError::Decode("GIF has no frames".into()));
    }

    Ok(frames)
}

fn rgb_to_rgba(rgb: Vec<u8>, alpha: u8) -> Vec<u8> {
    let (pixels, _) = rgb.as_chunks::<3>();
    pixels
        .iter()
        .map(|&[r, g, b]| [r, g, b, alpha])
        .collect::<Vec<_>>()
        .into_flattened()
}

fn gray_to_rgba(gray: Vec<u8>, alpha: u8) -> Vec<u8> {
    gray.into_iter()
        .map(|g| [g, g, g, alpha])
        .collect::<Vec<_>>()
        .into_flattened()
}

fn gray_alpha_to_rgba(ga: Vec<u8>) -> Vec<u8> {
    let (pixels, _) = ga.as_chunks::<2>();
    pixels
        .iter()
        .map(|&[g, a]| [g, g, g, a])
        .collect::<Vec<_>>()
        .into_flattened()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_format_png() {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&[0u8; 16]);
        assert_eq!(detect_format(&bytes), Some(ImageFormat::Png));
    }

    #[test]
    fn test_detect_format_jpeg() {
        let bytes = [0xFF, 0xD8, 0xFF, 0xE0, 0, 0];
        assert_eq!(detect_format(&bytes), Some(ImageFormat::Jpeg));
    }

    #[test]
    fn test_detect_format_gif() {
        let bytes = b"GIF89a....";
        assert_eq!(detect_format(bytes), Some(ImageFormat::Gif));
    }

    #[test]
    fn dimensions_come_from_the_header() {
        let png = encode_png(3, 2, &[9; 24]).unwrap();
        assert_eq!(dimensions(&png).unwrap(), (3, 2));
        let gif = two_frame_gif();
        assert_eq!(dimensions(&gif).unwrap(), (2, 2));
        assert!(dimensions(b"GIF89a").is_err());
        assert!(dimensions(b"BM").is_err());
    }

    fn two_frame_gif() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut out, 2, 2, &[]).unwrap();
            for shade in [10u8, 200] {
                let mut pixels = [shade, shade, shade, 255].repeat(4);
                encoder.write_frame(&gif::Frame::from_rgba(2, 2, &mut pixels)).unwrap();
            }
        }
        out
    }

    #[test]
    fn a_gif_keeps_the_frames_that_fit() {
        let gif = two_frame_gif();
        assert_eq!(decode_gif_within(&gif, 4, 32).unwrap().len(), 2);
        assert_eq!(decode_gif_within(&gif, 4, 31).unwrap().len(), 1);
        assert_eq!(decode_gif_within(&gif, 4, 1).unwrap().len(), 1, "the first frame always");
        assert!(decode_gif_within(&gif, 3, 32).is_err(), "a frame over the pixel limit");
    }

    #[test]
    fn encode_png_round_trips_unpremultiplied_rgba() {
        let mut rgba = vec![255, 0, 0, 255, 10, 20, 30, 128, 0, 0, 0, 0, 1, 2, 3, 4];
        rgba.extend_from_slice(&[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
        let png = encode_png(4, 2, &rgba).unwrap();
        let back = decode_png(&png).unwrap();
        assert_eq!((back.width(), back.height()), (4, 2));
        assert_eq!(back.data(), &rgba[..]);
        assert!(encode_png(0, 2, &[]).is_err());
        assert!(encode_png(2, 2, &[0; 15]).is_err());
    }
}
