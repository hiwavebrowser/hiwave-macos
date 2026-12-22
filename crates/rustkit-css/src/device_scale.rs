//! The page's zoom: device px per CSS px, for the document this thread is styling or laying out.
//!
//! Layout works in CSS px at every zoom. What Chrome snaps to whole device px (a font's ascent and
//! descent, border widths, a line's baseline) snaps through here, so a zoomed page snaps where Chrome's
//! does. At 1 (every page that is not zoomed) each function is exactly the plain rounding.
//! The engine sets the scale before each build (`LayoutCtx::with_building`, `Engine::enter_zoom`);
//! memos that keep a snapped number key on [`key`].

use std::cell::Cell;

thread_local! {
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// Set this thread's scale; returns the one it replaces.
pub fn set(scale: f32) -> f32 {
    debug_assert!(scale.is_finite() && scale > 0.0);
    SCALE.with(|s| s.replace(scale))
}

pub fn get() -> f32 {
    SCALE.with(Cell::get)
}

/// The scale's bits, for memo keys.
pub fn key() -> u32 {
    get().to_bits()
}

fn snapped(px: f32, to: impl Fn(f32) -> f32) -> f32 {
    let scale = get();
    if scale == 1.0 {
        to(px)
    } else {
        to(px * scale) / scale
    }
}

pub fn round(px: f32) -> f32 {
    snapped(px, f32::round)
}

pub fn floor(px: f32) -> f32 {
    // 20 * 1.1 / 1.1 must not lose a pixel to the float.
    snapped(px, |v| if get() == 1.0 { v.floor() } else { (v + 1e-3).floor() })
}

pub fn ceil(px: f32) -> f32 {
    snapped(px, |v| if get() == 1.0 { v.ceil() } else { (v - 1e-3).ceil() })
}

/// A border or outline width as Chrome computes it: whole device px, at least one unless it is 0.
pub fn line_width(px: f32) -> f32 {
    if px <= 0.0 {
        0.0
    } else {
        floor(px).max(1.0 / get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unzoomed_rounding_is_the_plain_one() {
        assert_eq!(get(), 1.0);
        for v in [0.0, 0.4, 0.5, 1.999, 2.0, 17.3, -0.5] {
            assert_eq!(line_width(v), if v > 0.0 { v.floor().max(1.0) } else { 0.0 }, "{v}");
            assert_eq!((round(v), floor(v), ceil(v)), (v.round(), v.floor(), v.ceil()), "{v}");
        }
    }

    #[test]
    fn a_zoomed_page_snaps_to_device_px() {
        let before = set(1.5);
        assert_eq!(round(14.25), 14.0); // 21.4 -> 21 device px
        assert_eq!(floor(1.0), 1.0 / 1.5);
        assert_eq!(floor(20.0), 20.0);
        assert_eq!(ceil(20.0), 20.0);
        assert_eq!((line_width(1.0), line_width(2.0), line_width(0.1)), (1.0 / 1.5, 2.0, 1.0 / 1.5));
        set(before);
    }
}
