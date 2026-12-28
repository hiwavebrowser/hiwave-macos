/// Shrink an RGBA image so neither side exceeds `limit`, keeping its aspect.
/// Box filter: each output pixel is the mean of the source pixels it covers.
/// Returns `(width, height, pixels)`.
pub(crate) fn downscale_rgba_to_fit(width: u32, height: u32, data: &[u8], limit: u32) -> (u32, u32, Vec<u8>) {
    let limit = limit.max(1);
    let scale = (limit as f64 / width as f64).min(limit as f64 / height as f64).min(1.0);
    let out_w = ((width as f64 * scale).floor() as u32).clamp(1, limit);
    let out_h = ((height as f64 * scale).floor() as u32).clamp(1, limit);
    let mut out = Vec::with_capacity(out_w as usize * out_h as usize * 4);
    let stride = width as usize * 4;
    let step = width / out_w;
    let remainder = width % out_w;
    for oy in 0..out_h {
        let y0 = (oy as u64 * height as u64 / out_h as u64) as usize;
        let y1 = ((oy + 1) as u64 * height as u64 / out_h as u64) as usize;
        let rows = y1 - y0;
        // Carry the fractional pixel forward. Each right edge is exactly
        // floor((ox + 1) * width / out_w), without dividing in the pixel loop.
        let mut fraction = 0u64;
        let mut x = 0;
        for _ in 0..out_w {
            fraction += u64::from(remainder);
            let extra = fraction >= u64::from(out_w);
            if extra {
                fraction -= u64::from(out_w);
            }
            let cols = step as usize + usize::from(extra);
            let start = y0 * stride + x;
            x += cols * 4;
            if cols == 1 && rows == 1 {
                out.extend_from_slice(&data[start..start + 4]);
                continue;
            }
            let mut acc = [0u64; 4];
            for row in 0..rows {
                let offset = start + row * stride;
                for px in data[offset..offset + cols * 4].chunks_exact(4) {
                    for c in 0..4 {
                        acc[c] += u64::from(px[c]);
                    }
                }
            }
            let n = rows as u64 * cols as u64;
            let pixel = match n {
                0 => [0; 4],
                2 => acc.map(|v| ((v + 1) >> 1) as u8),
                4 => acc.map(|v| ((v + 2) >> 2) as u8),
                _ => acc.map(|v| ((v + n / 2) / n) as u8),
            };
            out.extend_from_slice(&pixel);
        }
    }
    (out_w, out_h, out)
}

#[cfg(test)]
mod tests {
    use super::downscale_rgba_to_fit;

    #[test]
    fn every_box_uses_floor_edges_and_rounds_each_channel_half_up() {
        for (width, height) in [(17, 9), (9, 17), (18, 12), (19, 1), (1, 19)] {
            let data: Vec<u8> = (0..width * height * 4).map(|i| (i * 73 + i / 3) as u8).collect();
            for limit in 1..=19 {
                let (w, h, out) = downscale_rgba_to_fit(width, height, &data, limit);
                assert_eq!(out.len(), (w * h * 4) as usize);
                for y in 0..h {
                    for x in 0..w {
                        let mut sum = [0u32; 4];
                        let mut count = 0;
                        for sy in y * height / h..(y + 1) * height / h {
                            for sx in x * width / w..(x + 1) * width / w {
                                let base = ((sy * width + sx) * 4) as usize;
                                for c in 0..4 {
                                    sum[c] += u32::from(data[base + c]);
                                }
                                count += 1;
                            }
                        }
                        let i = ((y * w + x) * 4) as usize;
                        assert_eq!(out[i..i + 4], sum.map(|v| ((v + count / 2) / count) as u8));
                    }
                }
            }
        }
    }
}
