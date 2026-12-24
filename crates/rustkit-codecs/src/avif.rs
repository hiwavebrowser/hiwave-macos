//! AVIF stills: sniffed here, decoded by the system's ImageIO on macOS, where it reads AVIF
//! (macOS 13 and later; asked at run time, [`avif_decoded`]).
//!
//! ImageIO is handed only bytes that [`is_avif`] accepts, with the AVIF type hint, and the source
//! must then say it is AVIF: it never decodes another format for a page. The size comes from the
//! image's properties and is checked before any pixel is decoded. An image sequence (`avis`) gives
//! its first frame.

use crate::{CodecError, RgbaImage};

/// Whether this system decodes AVIF: ImageIO lists `public.avif` (macOS 13 and later), asked
/// once. The image `Accept`, every type check and the decoder follow this one answer.
pub fn avif_decoded() -> bool {
    imp::supported()
}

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
    checked(bytes)?;
    if !avif_decoded() {
        return Err(CodecError::Unsupported(crate::ImageFormat::Avif));
    }
    imp::dimensions(bytes)
}

/// Decode an AVIF still (or a sequence's first frame) to RGBA8, refusing more than `max_pixels`
/// before anything is decoded. Unsupported where [`avif_decoded`] is false.
pub fn decode_avif(bytes: &[u8], max_pixels: u64) -> Result<RgbaImage, CodecError> {
    checked(bytes)?;
    if !avif_decoded() {
        return Err(CodecError::Unsupported(crate::ImageFormat::Avif));
    }
    imp::decode(bytes, max_pixels)
}

/// What is checked before ImageIO sees the bytes: the brand, and no premultiplied alpha (`prem`,
/// in the still's `meta` or a sequence's track), which ImageIO does not decode right (no image, a
/// white one or a dark one, by macOS version and file). Bytes after the last whole box are
/// left alone, as Chrome does; a cut file fails in the draw (see `imp::decode`).
fn checked(bytes: &[u8]) -> Result<(), CodecError> {
    if !is_avif(bytes) {
        return Err(CodecError::Invalid("not an AVIF file".into()));
    }
    let top = whole_boxes(bytes);
    let still = refs(&top, &[(b"meta", true), (b"iref", true)]);
    let track = refs(&top, &[(b"moov", false), (b"trak", false), (b"tref", false)]);
    let premultiplied = still.chain(track).any(|t| t == *b"prem");
    if premultiplied {
        return Err(CodecError::Decode("AVIF with premultiplied alpha is not decoded here".into()));
    }
    Ok(())
}

/// The types of the boxes found by descending `path` (box type, and whether it is a FullBox whose
/// payload starts with version and flags) from `top`.
fn refs<'a>(top: &[([u8; 4], &'a [u8])], path: &[(&[u8; 4], bool)]) -> impl Iterator<Item = [u8; 4]> + 'a {
    let mut level: Vec<([u8; 4], &'a [u8])> = top.to_vec();
    for (kind, full) in path {
        level = level
            .into_iter()
            .filter(|(t, _)| t == *kind)
            .flat_map(|(_, payload)| whole_boxes(payload.get(if *full { 4 } else { 0 }..).unwrap_or(&[])))
            .collect();
    }
    level.into_iter().map(|(t, _)| t)
}

/// The whole boxes at the start of `data`, as (type, payload), up to the first that is cut or
/// malformed.
fn whole_boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut rest = data;
    while let Some((kind, payload, size)) = one_box(rest) {
        out.push((kind, payload));
        rest = &rest[size..];
    }
    out
}

/// The ISO-BMFF boxes that fill `data` exactly, as (type, payload); `None` when one runs past the end.
#[cfg(test)]
fn boxes(data: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
    let found = whole_boxes(data);
    let used: usize = {
        let mut rest = data;
        let mut used = 0;
        while let Some((_, _, size)) = one_box(rest) {
            used += size;
            rest = &rest[size..];
        }
        used
    };
    (used == data.len()).then_some(found)
}

/// The box at the start of `data`: (type, payload, whole size), or `None` when it is cut or
/// malformed. Size 0 runs to the end; size 1 has a 64-bit size after the type.
fn one_box(data: &[u8]) -> Option<([u8; 4], &[u8], usize)> {
    let size = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as u64;
    let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
    let (header, size) = match size {
        0 => (8, data.len() as u64),
        1 => (16, u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)),
        n => (8, n),
    };
    let size = usize::try_from(size).ok()?;
    if size < header || size > data.len() {
        return None;
    }
    Some((kind, &data[header..size], size))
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

    pub(super) fn supported() -> bool {
        false
    }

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
    use core_foundation::array::{CFArray, CFArrayRef};
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::{CFData, CFDataRef};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::{CFString, CFStringRef};
    use core_graphics::base::{kCGBitmapByteOrder32Big, kCGImageAlphaPremultipliedLast, CGFloat};
    use core_graphics::color_space::{kCGColorSpaceSRGB, CGColorSpace};
    use core_graphics::context::{CGBlendMode, CGContext};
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
        fn CGImageSourceCopyTypeIdentifiers() -> CFArrayRef;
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

    /// ImageIO lists `public.avif` among the types it reads (macOS 13 and later). Asked once.
    pub(super) fn supported() -> bool {
        static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *SUPPORTED.get_or_init(|| {
            // SAFETY: no arguments; the array follows the create rule and is owned below when non-null.
            let types = unsafe { CGImageSourceCopyTypeIdentifiers() };
            if types.is_null() {
                return false;
            }
            // SAFETY: non-null and owned (create rule); its items are CFStrings (ImageIO's UTIs).
            let types: CFArray<CFString> = unsafe { CFArray::wrap_under_create_rule(types) };
            types.iter().any(|t| t.to_string() == "public.avif")
        })
    }

    /// Pictures up to this size are drawn over [`UNDRAWN`] and checked pixel by pixel. Larger ones
    /// are drawn into a zeroed buffer, whose pages a failed draw leaves untouched, and only when
    /// sample pixels stay zero is a one-pixel draw asked whether it decodes at all.
    const SENTINEL_MAX_PIXELS: usize = 16 * 1024 * 1024;

    /// Premultiplied output can never hold this pixel (colour above alpha): any left after a
    /// draw means ImageIO decoded nothing there (a draw that fails is silent).
    const UNDRAWN: [u8; 4] = [255, 255, 255, 0];

    /// Draw `image` scaled to `w` x `h` into `buf` (RGBA8, premultiplied), colour-managed into
    /// sRGB, rows top first in memory. `Copy` replaces every pixel.
    fn draw(image: &CGImage, buf: &mut [u8], w: usize, h: usize, space: &CGColorSpace) -> Result<(), CodecError> {
        let stride = w * 4;
        if buf.len() != stride * h {
            return Err(decode_err("a buffer of the wrong size"));
        }
        // SAFETY: `buf` holds `stride * h` bytes and outlives the context, which is dropped at the
        // end of the block below, before this function returns. The context follows the create rule.
        let ctx = unsafe {
            CGBitmapContextCreate(
                buf.as_mut_ptr().cast(),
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
            ctx.set_blend_mode(CGBlendMode::Copy);
            ctx.draw_image(rect, image);
        }
        Ok(())
    }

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
        let space = CGColorSpace::create_with_name(
            // SAFETY: reading a linked CoreGraphics constant.
            unsafe { kCGColorSpaceSRGB },
        )
        .ok_or_else(|| decode_err("no sRGB colour space"))?;
        let mut rgba = if w * h <= SENTINEL_MAX_PIXELS {
            let mut rgba = UNDRAWN.repeat(w * h);
            draw(&image, &mut rgba, w, h, &space)?;
            if rgba.chunks_exact(4).any(|px| px == UNDRAWN) {
                return Err(decode_err("ImageIO could not decode it"));
            }
            rgba
        } else {
            let mut rgba = vec![0u8; w * h * 4];
            draw(&image, &mut rgba, w, h, &space)?;
            // A failed draw writes nothing; a picture can also be all transparent black.
            let samples = (0..64).map(|i| (i * (w * h) / 64) * 4);
            if samples.into_iter().all(|at| rgba[at..at + 4] == [0; 4]) {
                let mut one = UNDRAWN.to_vec();
                draw(&image, &mut one, 1, 1, &space)?;
                if one == UNDRAWN {
                    return Err(decode_err("ImageIO could not decode it"));
                }
            }
            rgba
        };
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

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((8 + payload.len()) as u32).to_be_bytes().to_vec();
        out.extend(kind);
        out.extend(payload);
        out
    }

    #[test]
    fn boxes_must_fill_the_file() {
        let file = [bx(b"ftyp", b"avif\0\0\0\0avif"), bx(b"mdat", &[1, 2, 3])].concat();
        assert_eq!(boxes(&file).map(|b| b.len()), Some(2));
        assert!(boxes(&file[..file.len() - 1]).is_none(), "the last box runs past the end");
        assert!(boxes(&[file.clone(), vec![0, 0]].concat()).is_none(), "a partial header after it");
        let mut to_end = bx(b"mdat", &[1, 2, 3]);
        to_end[..4].copy_from_slice(&[0; 4]);
        assert_eq!(boxes(&to_end).map(|b| b[0].1.len()), Some(3), "size 0 runs to the end");
        assert!(boxes(&[0, 0, 0, 4, b'x', b'x', b'x', b'x']).is_none(), "smaller than its header");
    }

    #[test]
    fn a_prem_reference_is_found_in_meta() {
        let iref = |kind: &[u8; 4]| bx(b"iref", &[[0u8; 4].as_slice(), &bx(kind, &[0, 1, 0, 1, 0, 2])].concat());
        let file = |kind: &[u8; 4]| [bx(b"ftyp", b"avif\0\0\0\0avif"), bx(b"meta", &[[0u8; 4].as_slice(), &iref(kind)].concat())].concat();
        assert!(checked(&file(b"auxl")).is_ok());
        assert!(checked(&file(b"prem")).is_err());
    }

    #[test]
    fn a_prem_reference_is_found_in_a_sequence_track() {
        let tref = |kind: &[u8; 4]| bx(b"tref", &bx(kind, &[0, 0, 0, 1]));
        let file = |kind: &[u8; 4]| {
            [bx(b"ftyp", b"avis\0\0\0\0avis"), bx(b"moov", &bx(b"trak", &[bx(b"tkhd", &[0; 8]), tref(kind)].concat()))].concat()
        };
        assert!(checked(&file(b"auxl")).is_ok());
        assert!(checked(&file(b"prem")).is_err());
    }

    #[test]
    fn bytes_after_the_last_box_do_not_hide_it() {
        let file = [bx(b"ftyp", b"avif\0\0\0\0avif"), bx(b"mdat", &[1, 2, 3]), vec![0, 0, 0]].concat();
        assert_eq!(whole_boxes(&file).len(), 2);
        assert!(checked(&file).is_ok());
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
