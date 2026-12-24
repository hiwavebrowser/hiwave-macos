//! AVIF stills: sniffed here, decoded by the system's ImageIO on macOS only.
//!
//! ImageIO is handed only bytes that [`is_avif`] accepts, with the AVIF type hint, and the source
//! must then say it is AVIF: it never decodes another format for a page. The size comes from the
//! image's properties and is checked before any pixel is decoded. An image sequence (`avis`) gives
//! its first frame.

use crate::{CodecError, RgbaImage};

/// Whether this build decodes AVIF. `Accept` and every type check follow it.
pub const AVIF_DECODED: bool = cfg!(target_os = "macos");

/// An ISO-BMFF `ftyp` box whose major or a compatible brand is `avif` (still) or `avis` (sequence).
pub fn is_avif(bytes: &[u8]) -> bool {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if size < 16 || size % 4 != 0 {
        return false;
    }
    let brands = &bytes[8..size.min(bytes.len()).min(256)];
    // The major brand, then (after the minor version) the compatible brands.
    std::iter::once(&brands[..4])
        .chain(brands.get(8..).unwrap_or(&[]).chunks_exact(4))
        .any(|b| b == b"avif" || b == b"avis")
}

/// The width and height an AVIF declares (after its rotation), read before any pixel is decoded.
pub fn avif_dimensions(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    if !is_avif(bytes) {
        return Err(CodecError::Invalid("not an AVIF file".into()));
    }
    imp::dimensions(bytes)
}

/// Decode an AVIF still (or a sequence's first frame) to RGBA8, refusing more than `max_pixels`
/// before anything is decoded. Unsupported where [`AVIF_DECODED`] is false.
pub fn decode_avif(bytes: &[u8], max_pixels: u64) -> Result<RgbaImage, CodecError> {
    if !is_avif(bytes) {
        return Err(CodecError::Invalid("not an AVIF file".into()));
    }
    imp::decode(bytes, max_pixels)
}

/// Where the pixel at `(x, y)` of an oriented image comes from in the stored `w` x `h` image, for an
/// EXIF orientation (1 to 8; AVIF's `irot`/`imir` as ImageIO reports them).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn source_of(orientation: u32, x: usize, y: usize, w: usize, h: usize) -> (usize, usize) {
    match orientation {
        2 => (w - 1 - x, y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (x, h - 1 - y),
        5 => (y, x),
        6 => (y, h - 1 - x),
        7 => (w - 1 - y, h - 1 - x),
        8 => (w - 1 - y, x),
        _ => (x, y),
    }
}

/// `rgba` (`w` x `h`) turned upright for `orientation`, and its new size.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn orient(rgba: Vec<u8>, w: usize, h: usize, orientation: u32) -> (Vec<u8>, usize, usize) {
    if !(2..=8).contains(&orientation) {
        return (rgba, w, h);
    }
    let (ow, oh) = if orientation >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; rgba.len()];
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = source_of(orientation, x, y, w, h);
            let (s, d) = ((sy * w + sx) * 4, (y * ow + x) * 4);
            out[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    (out, ow, oh)
}

/// Premultiplied RGBA8 back to straight alpha, in place.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn unpremultiply(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = u16::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;
    use crate::ImageFormat;

    pub(super) fn dimensions(_: &[u8]) -> Result<(u32, u32), CodecError> {
        Err(CodecError::Unsupported(ImageFormat::Avif))
    }

    pub(super) fn decode(_: &[u8], _: u64) -> Result<RgbaImage, CodecError> {
        Err(CodecError::Unsupported(ImageFormat::Avif))
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::{CFData, CFDataRef};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::{CFString, CFStringRef};
    use core_graphics::base::{kCGBitmapByteOrder32Big, kCGImageAlphaPremultipliedLast, CGFloat};
    use core_graphics::color_space::{kCGColorSpaceSRGB, CGColorSpace};
    use core_graphics::context::CGContext;
    use core_graphics::geometry::{CGPoint, CGRect, CGSize};
    use core_graphics::image::CGImage;
    use foreign_types_shared::ForeignType;
    use std::ffi::c_void;

    type CGImageSourceRef = *const c_void;

    #[link(name = "ImageIO", kind = "framework")]
    extern "C" {
        static kCGImageSourceTypeIdentifierHint: CFStringRef;
        static kCGImageSourceShouldCache: CFStringRef;
        static kCGImagePropertyPixelWidth: CFStringRef;
        static kCGImagePropertyPixelHeight: CFStringRef;
        static kCGImagePropertyOrientation: CFStringRef;
        fn CGImageSourceCreateWithData(data: CFDataRef, options: CFDictionaryRef) -> CGImageSourceRef;
        fn CGImageSourceGetType(source: CGImageSourceRef) -> CFStringRef;
        fn CGImageSourceGetCount(source: CGImageSourceRef) -> usize;
        fn CGImageSourceGetStatusAtIndex(source: CGImageSourceRef, index: usize) -> i32;
        fn CGImageSourceCopyPropertiesAtIndex(source: CGImageSourceRef, index: usize, options: CFDictionaryRef) -> CFDictionaryRef;
        fn CGImageSourceCreateImageAtIndex(source: CGImageSourceRef, index: usize, options: CFDictionaryRef) -> *mut c_void;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
    }

    const STATUS_COMPLETE: i32 = 0;

    /// An image source that is AVIF by ImageIO's own reading, with its stored size and orientation.
    struct Source {
        source: CFType,
        width: usize,
        height: usize,
        orientation: u32,
    }

    fn decode_err(what: &str) -> CodecError {
        CodecError::Decode(format!("AVIF: {what}"))
    }

    fn key(k: &CFStringRef) -> CFString {
        // SAFETY: the ImageIO key constants are valid, immortal CFStrings once the framework is
        // linked; the get rule retains rather than takes them.
        unsafe { CFString::wrap_under_get_rule(*k) }
    }

    fn open(bytes: &[u8]) -> Result<Source, CodecError> {
        let data = CFData::from_buffer(bytes);
        // SAFETY: reading linked ImageIO constants (see `key`).
        let (hint, cache) = unsafe { (key(&kCGImageSourceTypeIdentifierHint), key(&kCGImageSourceShouldCache)) };
        let options = CFDictionary::from_CFType_pairs(&[
            (hint.as_CFType(), CFString::from_static_string("public.avif").as_CFType()),
            (cache.as_CFType(), CFBoolean::false_value().as_CFType()),
        ]);
        // SAFETY: `data` and `options` are live CF objects for the call. The result follows the
        // create rule; a non-null one is owned by the CFType below, which releases it on drop.
        let raw = unsafe { CGImageSourceCreateWithData(data.as_concrete_TypeRef(), options.as_concrete_TypeRef()) };
        if raw.is_null() {
            return Err(decode_err("no image source"));
        }
        // SAFETY: non-null and owned (create rule), released when `source` drops on every path.
        let source = unsafe { CFType::wrap_under_create_rule(raw as CFTypeRef) };
        let src = source.as_CFTypeRef() as CGImageSourceRef;
        // SAFETY: `src` is a live image source; the type string follows the get rule (may be null).
        let kind = unsafe { CGImageSourceGetType(src) };
        // SAFETY: a non-null type is a CFString owned by the source; retained by the get rule.
        let kind = (!kind.is_null()).then(|| unsafe { CFString::wrap_under_get_rule(kind) }.to_string());
        if !matches!(kind.as_deref(), Some("public.avif" | "public.avis")) {
            return Err(decode_err("ImageIO does not read it as AVIF"));
        }
        // SAFETY: `src` is live.
        if unsafe { CGImageSourceGetCount(src) } == 0 {
            return Err(decode_err("no image"));
        }
        // SAFETY: `src` is live and index 0 exists; the dictionary follows the create rule and is
        // owned below when non-null.
        let props = unsafe { CGImageSourceCopyPropertiesAtIndex(src, 0, std::ptr::null()) };
        if props.is_null() {
            return Err(decode_err("no properties"));
        }
        // SAFETY: non-null and owned (create rule).
        let props: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_create_rule(props) };
        let number = |k: &CFStringRef| {
            props
                .find(key(k))
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_i64())
        };
        // SAFETY: reading linked ImageIO constants (see `key`).
        let (w, h, o) = unsafe {
            (number(&kCGImagePropertyPixelWidth), number(&kCGImagePropertyPixelHeight), number(&kCGImagePropertyOrientation))
        };
        let (Some(width), Some(height)) = (w, h) else { return Err(decode_err("no size")) };
        let (Ok(width), Ok(height)) = (usize::try_from(width), usize::try_from(height)) else {
            return Err(decode_err("a negative size"));
        };
        if width == 0 || height == 0 {
            return Err(decode_err("an empty image"));
        }
        let orientation = o.and_then(|o| u32::try_from(o).ok()).filter(|o| (1..=8).contains(o)).unwrap_or(1);
        Ok(Source { source, width, height, orientation })
    }

    fn upright(s: &Source) -> (u32, u32) {
        let (w, h) = (s.width as u32, s.height as u32);
        if s.orientation >= 5 { (h, w) } else { (w, h) }
    }

    pub(super) fn dimensions(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
        let s = open(bytes)?;
        if s.width > u32::MAX as usize || s.height > u32::MAX as usize {
            return Err(decode_err("too large"));
        }
        Ok(upright(&s))
    }

    pub(super) fn decode(bytes: &[u8], max_pixels: u64) -> Result<RgbaImage, CodecError> {
        let s = open(bytes)?;
        // Before any pixel is decoded or a buffer is made.
        let pixels = (s.width as u64).checked_mul(s.height as u64).unwrap_or(u64::MAX);
        if pixels > max_pixels || s.width > u32::MAX as usize || s.height > u32::MAX as usize {
            return Err(CodecError::Invalid(format!("a {}x{} AVIF is too large", s.width, s.height)));
        }
        let src = s.source.as_CFTypeRef() as CGImageSourceRef;
        // SAFETY: `src` is live; index 0 exists (checked in `open`).
        if unsafe { CGImageSourceGetStatusAtIndex(src, 0) } != STATUS_COMPLETE {
            return Err(decode_err("incomplete data"));
        }
        // SAFETY: `src` is live; the image follows the create rule and is owned when non-null.
        let image = unsafe { CGImageSourceCreateImageAtIndex(src, 0, std::ptr::null()) };
        if image.is_null() {
            return Err(decode_err("no image"));
        }
        // SAFETY: non-null and owned (create rule); released when `image` drops.
        let image = unsafe { CGImage::from_ptr(image.cast()) };
        if image.width() != s.width || image.height() != s.height {
            return Err(decode_err("the image is not the size its properties declare"));
        }
        let (w, h) = (s.width, s.height);
        let stride = w * 4;
        let mut rgba = vec![0u8; stride * h];
        let space = CGColorSpace::create_with_name(
            // SAFETY: reading a linked CoreGraphics constant.
            unsafe { kCGColorSpaceSRGB },
        )
        .ok_or_else(|| decode_err("no sRGB colour space"))?;
        // SAFETY: `rgba` holds `stride * h` bytes and outlives the context (dropped at the end of
        // this function, before `rgba` is moved). The context follows the create rule.
        let ctx = unsafe {
            CGBitmapContextCreate(
                rgba.as_mut_ptr().cast(),
                w,
                h,
                8,
                stride,
                space.as_ptr().cast(),
                kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big,
            )
        };
        if ctx.is_null() {
            return Err(decode_err("no drawing context"));
        }
        {
            // SAFETY: non-null and owned (create rule); released when `ctx` drops in this block.
            let ctx = unsafe { CGContext::from_ptr(ctx.cast()) };
            let rect = CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(w as CGFloat, h as CGFloat));
            // Draws colour-managed into sRGB, rows top first in memory.
            ctx.draw_image(rect, &image);
        }
        unpremultiply(&mut rgba);
        let (rgba, ow, oh) = orient(rgba, w, h, s.orientation);
        RgbaImage::from_rgba8(ow as u32, oh as u32, rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let size = 16 + 4 * compatible.len();
        let mut out = (size as u32).to_be_bytes().to_vec();
        out.extend(b"ftyp");
        out.extend(major);
        out.extend([0; 4]);
        for b in compatible {
            out.extend(*b);
        }
        out.extend([0; 16]);
        out
    }

    #[test]
    fn only_avif_brands_are_sniffed() {
        assert!(is_avif(&ftyp(b"avif", &[b"mif1"])));
        assert!(is_avif(&ftyp(b"avis", &[])));
        assert!(is_avif(&ftyp(b"mif1", &[b"miaf", b"avif"])));
        assert!(!is_avif(&ftyp(b"heic", &[b"mif1", b"heix"])), "HEIC is not handed to ImageIO");
        assert!(!is_avif(&ftyp(b"isom", &[b"mp41"])), "nor a video");
        assert!(!is_avif(b"\x00\x00\x00\x10ftypavi"), "too short");
        let mut odd = ftyp(b"avif", &[]);
        odd[3] = 17;
        assert!(!is_avif(&odd), "a box size that is no whole brand list");
    }

    #[test]
    fn orientations_map_corners_as_exif_says() {
        // 2x1 stored: red, blue.
        let (r, b) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        let stored = [r, b].concat();
        let px = |v: &[u8], i: usize| v[i * 4..i * 4 + 4].to_vec();
        for (o, size, first) in [(1, (2, 1), r), (2, (2, 1), b), (3, (2, 1), b), (4, (2, 1), r), (5, (1, 2), r), (6, (1, 2), r), (7, (1, 2), b), (8, (1, 2), b)] {
            let (out, w, h) = orient(stored.clone(), 2, 1, o);
            assert_eq!((w, h), size, "orientation {o}");
            assert_eq!(px(&out, 0), first.to_vec(), "orientation {o}: the top-left pixel");
        }
    }

    #[test]
    fn unpremultiply_restores_straight_alpha() {
        let mut v = vec![64, 32, 0, 128, 10, 10, 10, 0, 1, 2, 3, 255];
        unpremultiply(&mut v);
        assert_eq!(v, vec![128, 64, 0, 128, 10, 10, 10, 0, 1, 2, 3, 255]);
    }
}
