//! A variable font's axes.

use crate::webfonts::{be16, be32};

/// A variation axis, from a font's `fvar` table.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Axis {
    pub(crate) tag: u32,
    pub(crate) low: f32,
    pub(crate) default: f32,
    pub(crate) high: f32,
}

/// The axes an `fvar` table lists: at most `MAX_FONT_AXES`, and none when its records are shorter
/// than the format's 20 bytes.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn axes_in(fvar: &[u8]) -> Vec<Axis> {
    let field = |at: usize| be16(fvar, at).map(usize::from);
    let fixed = |at: usize| be32(fvar, at).map(|v| v as i32 as f32 / 65536.0);
    let (Some(first), Some(count), Some(size)) = (field(4), field(8), field(10)) else { return Vec::new() };
    if size < 20 {
        return Vec::new();
    }
    (0..count.min(rustkit_css::font_options::MAX_FONT_AXES))
        .map_while(|i| {
            let at = first + i * size;
            Some(Axis { tag: be32(fvar, at)?, low: fixed(at + 4)?, default: fixed(at + 8)?, high: fixed(at + 12)? })
        })
        .filter(|axis| axis.low <= axis.default && axis.default <= axis.high)
        .collect()
}

#[cfg(test)]
mod fvar_tests {
    use super::*;

    /// An `fvar` table that says it has `count` records of `size` bytes and holds `held` of 20.
    fn fvar(count: u16, size: u16, held: usize) -> Vec<u8> {
        let mut table = [1u16, 0, 16, 2, count, size, 0, 0].map(u16::to_be_bytes).concat();
        for i in 0..held {
            let fixed = |v: i32| (v << 16).to_be_bytes();
            table.extend([(i as u32).to_be_bytes(), fixed(1), fixed(4), fixed(9), [0; 4]].concat());
        }
        table
    }

    #[test]
    fn a_fonts_axes_are_read_and_bounded() {
        let axes = axes_in(&fvar(2, 20, 2));
        assert_eq!(axes[1], Axis { tag: 1, low: 1.0, default: 4.0, high: 9.0 });
        assert_eq!(axes.len(), 2);
        assert_eq!(axes_in(&fvar(60_000, 20, 60_000)).len(), rustkit_css::font_options::MAX_FONT_AXES);
        assert_eq!(axes_in(&fvar(9, 20, 3)).len(), 3, "the table ends early");
        for size in [0, 1, 19] {
            assert!(axes_in(&fvar(u16::MAX, size, 3)).is_empty(), "records of {size} bytes");
        }
        assert!(axes_in(&[]).is_empty());
    }
}
