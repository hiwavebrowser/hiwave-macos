//! `text-shadow` with a blur: a shaped line's coverage, blurred on the CPU into a texture the image
//! batch draws in the shadow's colour. The texture holds no position but the pen's quarter phase, so a
//! line that scrolls keeps it. (A shadow without a blur is an ordinary `Text` command.)

use crate::glyph::{rasterize_run_glyph, skia_glyph_origin, RunGlyphKey, SizeKey};
use crate::shadow_blur::sigma_of;
use rustkit_layout::GlyphRun;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// A blurred line wider or taller than this is not drawn: no such text fits a screen.
const MAX_SIDE: i32 = 8192;
/// Walks a mask is kept for after the last one that drew it.
const KEEP_WALKS: u64 = 120;

/// Coverage of a line, `left` and `top` from its pen's whole pixel and baseline.
pub(crate) struct Mask {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(crate) struct Placed {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    used: u64,
}

/// The masks in the texture cache, by `key`; `None` where a line has no ink or no face to draw with.
#[derive(Default)]
pub(crate) struct Masks {
    pub(crate) placed: HashMap<u64, Option<Placed>>,
    walk: u64,
}

pub(crate) fn texture_key(key: u64) -> String {
    format!("text-shadow:{key:016x}")
}

/// Everything the mask of `run` depends on, with its pen at the fraction `x` of a pixel.
pub(crate) fn key(run: &GlyphRun, x: f32, size: SizeKey, coverage: u8, sigma: f32) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (run.face.id, size, coverage, sigma.to_bits(), run.glyphs.len()).hash(&mut h);
    for (glyph, pen) in run.glyphs.iter().zip(run.pen_positions(x)) {
        let (whole, phase) = skia_glyph_origin(pen + glyph.x_offset);
        (glyph.glyph_id, whole.to_bits(), phase, glyph.y_offset.to_bits()).hash(&mut h);
    }
    h.finish()
}

impl Masks {
    /// A walk of a list starts: the keys of the textures no recent walk drew.
    pub fn begin_walk(&mut self) -> Vec<String> {
        self.walk += 1;
        let walk = self.walk;
        let mut gone = Vec::new();
        self.placed.retain(|key, placed| match placed {
            Some(p) if p.used + KEEP_WALKS < walk => {
                gone.push(texture_key(*key));
                false
            }
            _ => true,
        });
        gone
    }

    pub fn get(&mut self, key: u64) -> Option<Option<Placed>> {
        let walk = self.walk;
        self.placed.get_mut(&key).map(|p| {
            if let Some(p) = p {
                p.used = walk;
            }
            *p
        })
    }

    pub fn insert(&mut self, key: u64, mask: Option<&Mask>) -> Option<Placed> {
        let placed =
            mask.map(|m| Placed { left: m.left, top: m.top, width: m.width, height: m.height, used: self.walk });
        self.placed.insert(key, placed);
        placed
    }
}

/// The blurred coverage of `run` with its pen at the fraction `x` of a pixel. `None` when a face is
/// missing or nothing has ink.
pub(crate) fn blurred_run(run: &GlyphRun, x: f32, size: SizeKey, coverage: u8, blur: f32) -> Option<Mask> {
    let sigma = sigma_of(blur);
    let mut glyphs = Vec::with_capacity(run.glyphs.len());
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (glyph, pen) in run.glyphs.iter().zip(run.pen_positions(x)) {
        let (whole, phase) = skia_glyph_origin(pen + glyph.x_offset);
        let key = RunGlyphKey {
            face: run.face.id,
            glyph_id: glyph.glyph_id,
            font_size: size,
            subpixel_phase: phase,
            coverage,
        };
        let (bitmap, w, h, _, bearing_x, bearing_y) = rasterize_run_glyph(&key, run.font_size)?;
        if w == 0 || h == 0 || bitmap.len() < (w * h) as usize {
            continue;
        }
        let left = (whole + bearing_x).round() as i32;
        let top = (glyph.y_offset - bearing_y).round() as i32;
        x0 = x0.min(left);
        y0 = y0.min(top);
        x1 = x1.max(left.saturating_add(w as i32));
        y1 = y1.max(top.saturating_add(h as i32));
        glyphs.push((bitmap, w as i32, h as i32, left, top));
    }
    let reach = (3.0 * sigma).ceil() as i32 + 1;
    if glyphs.is_empty() || x1.saturating_sub(x0) > MAX_SIDE - 2 * reach || y1.saturating_sub(y0) > MAX_SIDE - 2 * reach {
        return None;
    }
    let (left, top) = (x0 - reach, y0 - reach);
    let (width, height) = ((x1 - x0 + 2 * reach) as usize, (y1 - y0 + 2 * reach) as usize);
    let mut line = vec![0.0f32; width * height];
    for (bitmap, w, h, gx, gy) in glyphs {
        for row in 0..h {
            let from = ((gy - top + row) as usize) * width + (gx - left) as usize;
            for col in 0..w as usize {
                // Where glyphs touch, as painting one over the other.
                let c = f32::from(bitmap[row as usize * w as usize + col]) / 255.0;
                let at = &mut line[from + col];
                *at += c * (1.0 - *at);
            }
        }
    }
    let blurred = gaussian(&gaussian(&line, width, height, sigma), height, width, sigma);
    let alpha = blurred.iter().map(|c| (c * 255.0 + 0.5) as u8).collect();
    Some(Mask { left, top, width: width as u32, height: height as u32, alpha })
}

/// `src` blurred along its rows and transposed: twice gives both axes and the first layout back.
fn gaussian(src: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    let reach = (3.0 * sigma).ceil() as usize;
    let mut kernel: Vec<f32> = (0..=reach).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma).max(1e-6)).exp()).collect();
    let sum = kernel[0] + 2.0 * kernel[1..].iter().sum::<f32>();
    kernel.iter_mut().for_each(|k| *k /= sum);
    for y in 0..height {
        let row = &src[y * width..(y + 1) * width];
        for x in 0..width {
            let mut v = row[x] * kernel[0];
            for (i, k) in kernel.iter().enumerate().skip(1) {
                if x >= i {
                    v += row[x - i] * k;
                }
                if x + i < width {
                    v += row[x + i] * k;
                }
            }
            out[x * height + y] = v;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blur_keeps_the_ink_and_spreads_it_evenly() {
        let (w, h) = (31usize, 25usize);
        let mut src = vec![0.0; w * h];
        src[12 * w + 15] = 1.0;
        let out = gaussian(&gaussian(&src, w, h, 2.0), h, w, 2.0);
        let at = |x: usize, y: usize| out[y * w + x];
        assert!((out.iter().sum::<f32>() - 1.0).abs() < 1e-3);
        assert!((at(15, 12) - 1.0 / (2.0 * std::f32::consts::PI * 4.0)).abs() < 1e-3);
        for d in 1..5 {
            assert!((at(15 + d, 12) - at(15 - d, 12)).abs() < 1e-6);
            assert!((at(15 + d, 12) - at(15, 12 + d)).abs() < 1e-6);
            assert!(at(15 + d, 12) < at(14 + d, 12));
        }
    }

    #[test]
    fn a_mask_no_walk_draws_is_dropped_and_one_that_is_drawn_stays() {
        let mask = Mask { left: 0, top: 0, width: 1, height: 1, alpha: vec![255] };
        let mut masks = Masks::default();
        masks.insert(1, Some(&mask));
        masks.insert(2, Some(&mask));
        for _ in 0..=KEEP_WALKS {
            assert!(masks.begin_walk().is_empty() || masks.get(1).is_some());
            masks.get(1);
        }
        assert!(masks.get(1).is_some());
        assert!(masks.get(2).is_none());
    }
}
