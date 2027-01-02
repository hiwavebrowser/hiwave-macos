//! Reusable thread-local CoreGraphics scratch contexts for glyph rasterization on macOS.
//!
//! Previously `draw_coverage_mask` allocated a brand-new `CGColorSpace`, `CGContext`, and backing
//! bitmap buffer for every single glyph rasterized. Reusing one high-water-mark grayscale context
//! and one RGB context per thread (with cached device color spaces) eliminates thousands of
//! CoreGraphics heap/CF allocations during page loads and text-heavy frames.

use std::cell::RefCell;
use std::os::raw::c_void;

use core_graphics::base::CGFloat;
use core_graphics::color_space::CGColorSpace;
use core_graphics::context::CGContext;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_text::font::CTFontRef;
use foreign_types_shared::ForeignType;

extern "C" {
    fn CTFontDrawGlyphs(
        font: CTFontRef,
        glyphs: *const u16,
        positions: *const CGPoint,
        count: usize,
        context: *mut c_void,
    );
    fn CGContextSetAllowsFontSubpixelPositioning(c: *mut c_void, allows: bool);
    fn CGContextSetShouldSubpixelPositionFonts(c: *mut c_void, should: bool);
    fn CGContextSetAllowsFontSubpixelQuantization(c: *mut c_void, allows: bool);
    fn CGContextSetShouldSubpixelQuantizeFonts(c: *mut c_void, should: bool);
}

struct ReusableCtx {
    ctx: CGContext,
    w: usize,
    h: usize,
    stride: usize,
}

struct ScratchContexts {
    gray_cs: CGColorSpace,
    rgb_cs: CGColorSpace,
    gray: Option<ReusableCtx>,
    rgb: Option<ReusableCtx>,
}

impl ScratchContexts {
    fn new() -> Self {
        Self {
            gray_cs: CGColorSpace::create_device_gray(),
            rgb_cs: CGColorSpace::create_device_rgb(),
            gray: None,
            rgb: None,
        }
    }

    fn ensure_gray(&mut self, w: usize, h: usize) -> &mut ReusableCtx {
        let needs_new = self
            .gray
            .as_ref()
            .is_none_or(|c| c.w < w || c.h < h);
        if needs_new {
            let cap_w = w.max(128).next_power_of_two().min(1024).max(w);
            let cap_h = h.max(128).next_power_of_two().min(1024).max(h);
            let ctx = CGContext::create_bitmap_context(None, cap_w, cap_h, 8, cap_w, &self.gray_cs, 0);
            ctx.set_allows_antialiasing(true);
            ctx.set_should_antialias(true);
            ctx.set_allows_font_smoothing(false);
            ctx.set_should_smooth_fonts(false);
            self.gray = Some(ReusableCtx {
                ctx,
                w: cap_w,
                h: cap_h,
                stride: cap_w,
            });
        }
        self.gray.as_mut().expect("just created")
    }

    fn ensure_rgb(&mut self, w: usize, h: usize) -> &mut ReusableCtx {
        let needs_new = self
            .rgb
            .as_ref()
            .is_none_or(|c| c.w < w || c.h < h);
        if needs_new {
            let cap_w = w.max(128).next_power_of_two().min(1024).max(w);
            let cap_h = h.max(128).next_power_of_two().min(1024).max(h);
            let info = core_graphics::base::kCGImageAlphaNoneSkipFirst
                | core_graphics::base::kCGBitmapByteOrder32Little;
            let stride = cap_w * 4;
            let ctx = CGContext::create_bitmap_context(None, cap_w, cap_h, 8, stride, &self.rgb_cs, info);
            ctx.set_allows_antialiasing(true);
            ctx.set_should_antialias(true);
            ctx.set_allows_font_smoothing(true);
            ctx.set_should_smooth_fonts(true);
            self.rgb = Some(ReusableCtx {
                ctx,
                w: cap_w,
                h: cap_h,
                stride,
            });
        }
        self.rgb.as_mut().expect("just created")
    }
}

thread_local! {
    static SCRATCH: RefCell<ScratchContexts> = RefCell::new(ScratchContexts::new());
}

/// Rasterize one glyph into a tight `width * height` A8 coverage mask using a thread-local
/// reusable `CGContext`.
///
/// # Safety
/// `font_ref` must be a valid `CTFontRef` for the duration of the call.
pub(crate) unsafe fn draw_coverage_mask_reused(
    font_ref: CTFontRef,
    glyph: u16,
    origin: CGPoint,
    width: u32,
    height: u32,
    dilate: bool,
    subpixel: bool,
) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let glyphs = [glyph];
    SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        if !dilate {
            let slot = scratch.ensure_gray(w, h);
            let ctx = slot.ctx.as_ptr() as *mut c_void;
            // SAFETY: `ctx` is a valid CGBitmapContext owned by `slot`.
            unsafe {
                CGContextSetAllowsFontSubpixelPositioning(ctx, subpixel);
                CGContextSetShouldSubpixelPositionFonts(ctx, subpixel);
                CGContextSetAllowsFontSubpixelQuantization(ctx, !subpixel);
                CGContextSetShouldSubpixelQuantizeFonts(ctx, !subpixel);
            }
            // CoreGraphics origin is bottom-left; drawing into the top `h` rows aligns row 0
            // of `data()` with the top of our glyph rect `[0..w, (cap_h - h)..cap_h]`.
            let y_base = (slot.h - h) as CGFloat;
            slot.ctx.set_gray_fill_color(0.0, 1.0);
            slot.ctx.fill_rect(CGRect::new(
                &CGPoint::new(0.0, y_base),
                &CGSize::new(w as CGFloat, h as CGFloat),
            ));
            slot.ctx.set_gray_fill_color(1.0, 1.0);
            let shifted = CGPoint::new(origin.x, origin.y + y_base);
            // SAFETY: `font_ref`, `glyphs`, `shifted`, and `ctx` are all valid.
            unsafe {
                CTFontDrawGlyphs(font_ref, glyphs.as_ptr(), &shifted, 1, ctx);
            }
            let data = slot.ctx.data();
            let stride = slot.stride;
            let mut out = Vec::with_capacity(w * h);
            for row in 0..h {
                out.extend_from_slice(&data[row * stride..row * stride + w]);
            }
            return out;
        }

        let slot = scratch.ensure_rgb(w, h);
        let ctx = slot.ctx.as_ptr() as *mut c_void;
        // SAFETY: `ctx` is a valid CGBitmapContext owned by `slot`.
        unsafe {
            CGContextSetAllowsFontSubpixelPositioning(ctx, subpixel);
            CGContextSetShouldSubpixelPositionFonts(ctx, subpixel);
            CGContextSetAllowsFontSubpixelQuantization(ctx, !subpixel);
            CGContextSetShouldSubpixelQuantizeFonts(ctx, !subpixel);
        }
        let y_base = (slot.h - h) as CGFloat;
        slot.ctx.set_rgb_fill_color(1.0, 1.0, 1.0, 1.0);
        slot.ctx.fill_rect(CGRect::new(
            &CGPoint::new(0.0, y_base),
            &CGSize::new(w as CGFloat, h as CGFloat),
        ));
        slot.ctx.set_rgb_fill_color(0.0, 0.0, 0.0, 1.0);
        let shifted = CGPoint::new(origin.x, origin.y + y_base);
        // SAFETY: `font_ref`, `glyphs`, `shifted`, and `ctx` are all valid.
        unsafe {
            CTFontDrawGlyphs(font_ref, glyphs.as_ptr(), &shifted, 1, ctx);
        }
        let data = slot.ctx.data();
        let stride = slot.stride;
        let linear = |v: u8| -> u32 { ((v as u32) * (v as u32) + 128) / 255 };
        let mut mask = Vec::with_capacity(w * h);
        for row in 0..h {
            let row_slice = &data[row * stride..row * stride + w * 4];
            for px in row_slice.chunks_exact(4) {
                let (b, g, r) = (px[0], px[1], px[2]);
                let (r, g, b) = (255 - linear(r), 255 - linear(g), 255 - linear(b));
                mask.push(((r * 54 + g * 183 + b * 19) >> 8) as u8);
            }
        }
        mask
    })
}
