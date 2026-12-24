//! Filled outlines (`DisplayCommand::FillPath`) as coverage masks, in one atlas, kept between frames.
//!
//! The two rules are Chrome 148's, measured (`rustkit-engine`'s `svg_edges_tests`). A path whose box fits in
//! 32x32 device px gets each pixel's area inside it, its points moved to the nearest quarter of a pixel
//! vertically; a larger one 4 samples a pixel. Circles, ellipses and rects get the area at any size.
//!
//! A mask is cut into pieces: one cell for a small path, 16 px tiles for a large one, with the full tiles
//! merged into plain quads and the empty ones left out, so memory goes to edges and not to insides.

use rustkit_layout::{path_data::Segment, PathShape};
use std::collections::HashMap;
use std::sync::Arc;

/// The atlas's side; one byte a texel.
pub(crate) const ATLAS: u32 = 2048;
/// The largest box, in device px, that gets the small rule.
const SMALL: f64 = 32.0;
/// A small path's cell: 32 px can touch 33 pixels, and a margin.
const CELL: u32 = 34;
const TILE: u32 = 16;
/// The atlas's rows of small cells; tiles fill the rest.
const CELL_ROWS: u32 = 30;
const TILES_TOP: u32 = CELL_ROWS * CELL + 4;
/// Where in a pixel a shape can start: steps of 1/256, as its points. Coarser ones move an edge past a sample.
const PHASES: f64 = 256.0;
/// A box larger than this many viewports is only rasterised around the viewport.
const WHOLE_VIEWPORTS: f64 = 4.0;
/// That part's corners are multiples of this, so a scroll finds the same part again.
const WINDOW: i64 = 256;
/// What the cache may hold besides the atlas.
const MAX_BYTES: usize = 8 << 20;
/// Line segments one path is cut into at most.
const MAX_LINES: usize = 1 << 20;
/// Rasterising work (about a nanosecond a unit) added each frame, and the most saved up. A path past it is
/// drawn with fewer samples, so a page that changes every path in every frame gets rougher edges, not a stall.
const WORK_PER_FRAME: u64 = 4 << 20;
const WORK_SAVED: u64 = 64 << 20;
/// What a path may always spend.
const WORK_FLOOR: u64 = 1 << 16;

/// Where a full texel is: the first tile is kept for it.
pub(crate) const WHITE: (f32, f32) = (8.0, TILES_TOP as f32 + 8.0);

/// A rectangle of a mask, in px from the pixel the shape's corner is in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Piece {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// Its first texel, or `None` when all of it has the coverage `level`.
    pub texel: Option<(u16, u16)>,
    pub level: u8,
}

/// What has to be written to the atlas.
pub(crate) struct Upload {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    shape: u64,
    /// The transform's linear part, as bits.
    linear: [u32; 4],
    phase: (u8, u8),
    window: Option<[i64; 4]>,
}

struct Mask {
    pieces: Arc<[Piece]>,
    slots: Vec<u16>,
    small: bool,
    /// Drawn with fewer samples than its rule asks for.
    rough: bool,
    used: u64,
    bytes: usize,
}

/// Counters for one frame.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Work {
    pub rasterized: u64,
    pub texels: u64,
    /// What it cost, in the units of `WORK_PER_FRAME`.
    pub spent: u64,
}

pub(crate) struct PathMasks {
    masks: HashMap<Key, Mask>,
    /// Free slots: small cells, tiles.
    free: [Vec<u16>; 2],
    frame: u64,
    /// The frame in which nothing more could be let go, by kind of slot.
    full: [u64; 2],
    bytes: usize,
    saved: u64,
    pub(crate) uploads: Vec<Upload>,
    pub(crate) work: Work,
}

impl Default for PathMasks {
    fn default() -> Self {
        let cells = (ATLAS / CELL * CELL_ROWS) as u16;
        let tiles = (ATLAS / TILE * ((ATLAS - TILES_TOP) / TILE)) as u16;
        Self {
            masks: HashMap::new(),
            free: [(0..cells).rev().collect(), (1..tiles).rev().collect()],
            frame: 1,
            full: [0; 2],
            bytes: 0,
            saved: WORK_SAVED,
            uploads: vec![Upload { x: 0, y: TILES_TOP, w: TILE, h: TILE, bytes: vec![255; (TILE * TILE) as usize] }],
            work: Work::default(),
        }
    }
}

fn slot_origin(kind: usize, slot: u16) -> (u32, u32) {
    let (side, top) = if kind == 0 { (CELL, 0) } else { (TILE, TILES_TOP) };
    let across = ATLAS / side;
    (slot as u32 % across * side, top + slot as u32 / across * side)
}

impl PathMasks {
    pub(crate) fn begin_frame(&mut self) {
        self.frame += 1;
        self.saved = (self.saved + WORK_PER_FRAME).min(WORK_SAVED);
        self.work = Work::default();
    }

    /// Masks held, and the bytes of their lists.
    #[cfg(test)]
    pub(crate) fn held(&self) -> (usize, usize) {
        (self.masks.len(), self.bytes)
    }

    /// `shape` drawn through the transform `m` in a `viewport`: the pixel its pieces count from, and the pieces.
    pub(crate) fn mask(&mut self, shape: &PathShape, m: [f32; 6], viewport: (u32, u32)) -> Option<((i32, i32), Arc<[Piece]>)> {
        let m64 = m.map(f64::from);
        let (ox, oy) = shape.origin();
        let at = |x: f64, y: f64| (m64[0] * x + m64[2] * y + m64[4], m64[1] * x + m64[3] * y + m64[5]);
        let (ax, ay) = at(ox.into(), oy.into());
        if !(ax.abs() < 1e9 && ay.abs() < 1e9) {
            return None;
        }
        // The nearest phase; the last one rounds up to the next pixel.
        let split = |v: f64| {
            let steps = (v * PHASES).round();
            let pixel = (steps / PHASES).floor();
            (pixel as i32, (steps - pixel * PHASES) as u8)
        };
        let ((px, fx), (py, fy)) = (split(ax), split(ay));

        let b = shape.bounds();
        let mut around = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for (x, y) in [(b.x, b.y), (b.x + b.width, b.y), (b.x, b.y + b.height), (b.x + b.width, b.y + b.height)] {
            let (x, y) = at(x.into(), y.into());
            around = [around[0].min(x), around[1].min(y), around[2].max(x), around[3].max(y)];
        }
        let (vw, vh) = (f64::from(viewport.0.max(1)), f64::from(viewport.1.max(1)));
        if around[2] <= 0.0 || around[3] <= 0.0 || around[0] >= vw || around[1] >= vh || around.iter().any(|v| v.is_nan()) {
            return None;
        }
        let area = (around[2] - around[0]) * (around[3] - around[1]);
        let window = (area > WHOLE_VIEWPORTS * vw * vh).then(|| {
            let down = |v: i64| v.div_euclid(WINDOW) * WINDOW;
            // As long as the viewport and one step more, so both ends move at the same scroll.
            let long = |v: f64| down(v as i64 + 2 * WINDOW - 1);
            let (x, y) = (down(-i64::from(px)), down(-i64::from(py)));
            [x, y, x + long(vw), y + long(vh)]
        });
        // One zero, so -0 and 0 are the same transform.
        let linear = [m[0], m[1], m[2], m[3]].map(|v| (v + 0.0).to_bits());
        let key = Key { shape: shape.key(), linear, phase: (fx, fy), window };
        let (frame, saved) = (self.frame, self.saved);
        if let Some(mask) = self.masks.get_mut(&key) {
            if !(mask.rough && saved == WORK_SAVED) {
                mask.used = frame;
                return Some(((px, py), mask.pieces.clone()));
            }
            self.forget(&key);
        }

        let mut raster = {
            let phase = (f64::from(fx) / PHASES, f64::from(fy) / PHASES);
            // The shape's points are kept from its origin already.
            let place = |x: f32, y: f32| {
                let (x, y) = (f64::from(x), f64::from(y));
                (m64[0] * x + m64[2] * y + phase.0, m64[1] * x + m64[3] * y + phase.1)
            };
            rasterize(shape, place, window, self.saved.max(WORK_FLOOR))
        }?;
        // One too costly for all that can be saved up is not tried again.
        raster.rough &= self.saved < WORK_SAVED;
        self.saved = self.saved.saturating_sub(raster.work);
        self.work.spent += raster.work;
        self.work.rasterized += 1;
        self.work.texels += raster.coverage.len() as u64;
        let pieces = self.keep(key, raster);
        Some(((px, py), pieces))
    }

    fn forget(&mut self, key: &Key) {
        if let Some(mask) = self.masks.remove(key) {
            self.bytes -= mask.bytes;
            self.free[usize::from(!mask.small)].extend(mask.slots);
        }
    }

    /// Let go of the masks used longest ago, none of them in this frame, until `slots` of `kind` are free and
    /// the lists are within their bytes. An eighth more goes each time, so this is not run for every new mask.
    fn make_room(&mut self, kind: usize, slots: usize) -> bool {
        let enough = |s: &Self, extra: usize| s.free[kind].len() >= slots + extra && s.bytes <= MAX_BYTES;
        if enough(self, 0) {
            return true;
        }
        if self.full[kind] == self.frame {
            return false;
        }
        let mut old: Vec<(u64, Key)> =
            self.masks.iter().filter(|(_, m)| m.used < self.frame).map(|(k, m)| (m.used, *k)).collect();
        old.sort_unstable_by_key(|&(used, _)| used);
        let extra = [ATLAS / CELL * CELL_ROWS, (ATLAS / TILE).pow(2) / 2][kind] as usize / 8;
        for (_, key) in old {
            if enough(self, extra) {
                break;
            }
            self.forget(&key);
        }
        let done = enough(self, 0);
        if !done {
            self.full[kind] = self.frame;
        }
        done
    }

    /// Cut a rasterised mask into pieces and keep it; one there is no room for is drawn as plain quads.
    fn keep(&mut self, key: Key, raster: Raster) -> Arc<[Piece]> {
        let small = raster.w <= CELL && raster.h <= CELL;
        let kind = usize::from(!small);
        let cut = if small { cut_whole(&raster) } else { cut_tiles(&raster) };
        let slots = cut.iter().filter(|p| p.texel.is_some()).count();
        if !self.make_room(kind, slots) {
            return runs(&raster).into();
        }
        let mut pieces = cut;
        let mut taken = Vec::with_capacity(slots);
        for piece in pieces.iter_mut().filter(|p| p.texel.is_some()) {
            let Some(slot) = self.free[kind].pop() else { break };
            taken.push(slot);
            let (x, y) = slot_origin(kind, slot);
            let (from_x, from_y) = ((piece.x - raster.x) as usize, (piece.y - raster.y) as usize);
            let mut bytes = Vec::with_capacity((piece.w * piece.h) as usize);
            for row in 0..piece.h as usize {
                let start = (from_y + row) * raster.w as usize + from_x;
                bytes.extend_from_slice(&raster.coverage[start..start + piece.w as usize]);
            }
            piece.texel = Some((x as u16, y as u16));
            self.uploads.push(Upload { x, y, w: piece.w, h: piece.h, bytes });
        }
        let pieces: Arc<[Piece]> = pieces.into();
        let bytes = 128 + std::mem::size_of_val(&*pieces) + taken.len() * 2;
        self.bytes += bytes;
        let mask = Mask { pieces: pieces.clone(), slots: taken, small, rough: raster.rough, used: self.frame, bytes };
        self.masks.insert(key, mask);
        pieces
    }
}

/// Coverage over a box, a byte a pixel.
struct Raster {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    coverage: Vec<u8>,
    rough: bool,
    work: u64,
}

const TEXTURED: Option<(u16, u16)> = Some((0, 0));

/// The box of a small mask's ink as one piece.
fn cut_whole(r: &Raster) -> Vec<Piece> {
    let (w, h) = (r.w as usize, r.h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (y, row) in r.coverage.chunks_exact(w).enumerate() {
        for (x, &c) in row.iter().enumerate() {
            if c > 0 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x0 >= x1 {
        return Vec::new();
    }
    vec![Piece { x: r.x + x0 as i32, y: r.y + y0 as i32, w: (x1 - x0) as u32, h: (y1 - y0) as u32, texel: TEXTURED, level: 255 }]
}

fn cut_tiles(r: &Raster) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    for ty in (0..r.h).step_by(TILE as usize) {
        let h = TILE.min(r.h - ty);
        for tx in (0..r.w).step_by(TILE as usize) {
            let w = TILE.min(r.w - tx);
            let rows = (ty..ty + h).map(|y| {
                let start = (y * r.w + tx) as usize;
                &r.coverage[start..start + w as usize]
            });
            let (mut least, mut most) = (255u8, 0u8);
            for &c in rows.flatten() {
                (least, most) = (least.min(c), most.max(c));
            }
            if most == 0 {
                continue;
            }
            let (x, y) = (r.x + tx as i32, r.y + ty as i32);
            if least == 255 {
                if let Some(last) = pieces.last_mut() {
                    if last.texel.is_none() && last.y == y && last.x + last.w as i32 == x {
                        last.w += w;
                        continue;
                    }
                }
            }
            pieces.push(Piece { x, y, w, h, texel: if least == 255 { None } else { TEXTURED }, level: 255 });
        }
    }
    pieces
}

/// A mask without the atlas: each row's runs of one coverage, in sixteenths.
fn runs(r: &Raster) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for (y, row) in r.coverage.chunks_exact(r.w as usize).enumerate() {
        let level = |c: u8| ((u32::from(c) + 8) / 17 * 17) as u8;
        let mut x = 0;
        while x < row.len() {
            let start = x;
            let of = level(row[x]);
            while x < row.len() && level(row[x]) == of {
                x += 1;
            }
            if of > 0 {
                let (x, w) = (r.x + start as i32, (x - start) as u32);
                pieces.push(Piece { x, y: r.y + y as i32, w, h: 1, texel: None, level: of });
            }
        }
    }
    pieces
}

/// A line of an outline going down from `(x0, y0)`; `turn` is -1 for one that went up.
#[derive(Clone, Copy)]
struct Line {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    turn: i32,
}

#[derive(Clone, Copy, PartialEq)]
enum Rule {
    /// Area, with points moved to quarters of a pixel vertically.
    Small,
    /// Area.
    Exact,
    Samples,
}

fn rasterize(
    shape: &PathShape,
    place: impl Fn(f32, f32) -> (f64, f64),
    window: Option<[i64; 4]>,
    allowed: u64,
) -> Option<Raster> {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut curves = 0;
    for segment in shape.contours().iter().flatten() {
        curves += 1;
        for (x, y) in segment.points() {
            let (x, y) = place(x, y);
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
    }
    let rule = if shape.exact() {
        Rule::Exact
    } else if b[2] - b[0] <= SMALL + 1e-3 && b[3] - b[1] <= SMALL + 1e-3 {
        Rule::Small
    } else {
        Rule::Samples
    };
    let mut area = [b[0].floor() as i64, b[1].floor() as i64, b[2].ceil() as i64, b[3].ceil() as i64];
    if let Some(w) = window {
        area = [area[0].max(w[0]), area[1].max(w[1]), area[2].min(w[2]), area[3].min(w[3])];
    }
    let (w, h) = (area[2] - area[0], area[3] - area[1]);
    // The window bounds both; the check is for a viewport no texture could hold.
    if w <= 0 || h <= 0 || w.saturating_mul(h) > 1 << 28 {
        return None;
    }
    let (w, h) = (w as usize, h as usize);

    let mut lines = Vec::new();
    let origin = (area[0] as f64, area[1] as f64);
    let quarter = |y: f64| if rule == Rule::Small { (y * 4.0 + 0.5).floor() / 4.0 } else { y };
    let mut line = |a: (f64, f64), b: (f64, f64)| {
        let (ya, yb) = (quarter(a.1 - origin.1), quarter(b.1 - origin.1));
        let (xa, xb) = (a.0 - origin.0, b.0 - origin.0);
        if ya == yb || ya.max(yb) <= 0.0 || ya.min(yb) >= h as f64 {
            return;
        }
        lines.push(if ya < yb {
            Line { x0: xa, y0: ya, x1: xb, y1: yb, turn: 1 }
        } else {
            Line { x0: xb, y0: yb, x1: xa, y1: ya, turn: -1 }
        });
    };
    let most_steps = (MAX_LINES / curves.max(1)).clamp(1, 1024);
    for contour in shape.contours() {
        let Some(first) = contour.first().and_then(|s| s.points().last()) else { continue };
        let first = place(first.0, first.1);
        let mut from = first;
        for segment in &contour[1..] {
            let to = match *segment {
                Segment::Line(p) => {
                    let p = place(p.0, p.1);
                    line(from, p);
                    p
                }
                Segment::Quad(c, p) => {
                    let (c, p) = (place(c.0, c.1), place(p.0, p.1));
                    curve(&[from, c, p], rule, most_steps, &mut line);
                    p
                }
                Segment::Cubic(c1, c2, p) => {
                    let (c1, c2, p) = (place(c1.0, c1.1), place(c2.0, c2.1), place(p.0, p.1));
                    curve(&[from, c1, c2, p], rule, most_steps, &mut line);
                    p
                }
            };
            from = to;
        }
        line(from, first);
    }
    lines.sort_unstable_by(|a, b| a.y0.total_cmp(&b.y0));

    // What each way costs, and the best one that is allowed.
    let crossed: u64 = lines.iter().map(|l| (l.y1.min(h as f64) - l.y0.max(0.0)).ceil() as u64 + 1).sum();
    let pixels = (w * h) as u64;
    let of_area = 24 * crossed + pixels / 2;
    let of_samples = 4 * crossed + pixels / 2;
    let of_one = crossed + pixels / 4;
    let even_odd = shape.even_odd();
    let (coverage, work, rough) = if rule != Rule::Samples && of_area <= allowed {
        (areas(&lines, w, h, even_odd), of_area, false)
    } else if of_samples <= allowed {
        (samples(&lines, w, h, even_odd, &FOUR, 1), of_samples, rule != Rule::Samples)
    } else {
        let every = of_one.div_ceil(allowed.max(WORK_FLOOR)).max(1);
        (samples(&lines, w, h, even_odd, &[(0.5, 0.5)], every as usize), of_one / every, true)
    };
    let (x, y) = (i32::try_from(area[0]).ok()?, i32::try_from(area[1]).ok()?);
    Some(Raster { x, y, w: w as u32, h: h as u32, coverage, rough, work })
}

/// A curve (3 or 4 points) as lines. The steps are Chrome's for the rule, so a flat stretch lands on the same
/// side of a sample as its does.
fn curve(p: &[(f64, f64)], rule: Rule, most: usize, line: &mut impl FnMut((f64, f64), (f64, f64))) {
    let mut steps = |p: &[(f64, f64)], n: usize| {
        let n = n.clamp(1, most);
        let mut from = p[0];
        for i in 1..=n {
            let to = if i == n { p[p.len() - 1] } else { split(p, i as f64 / n as f64).0[p.len() - 1] };
            line(from, to);
            from = to;
        }
    };
    if rule != Rule::Small {
        // Wang's formula: within 1/4 px, in a power of two of steps; a circle within 1/50 px.
        let bend = p.windows(3).map(|w| (w[0].0 - 2.0 * w[1].0 + w[2].0).hypot(w[0].1 - 2.0 * w[1].1 + w[2].1)).fold(0.0, f64::max);
        let per_px = if rule == Rule::Exact { 50.0 } else { 4.0 };
        let n = (per_px * bend * if p.len() == 4 { 0.75 } else { 0.25 }).sqrt().ceil();
        return steps(p, if n.is_finite() { (n.min(1e6) as usize).max(1).next_power_of_two() } else { 1 });
    }
    // Cut where it turns vertically, then 2^n steps by how far the middle is from the chord, in 1/64 px.
    let mut turns = turns(p).into_iter().filter(|t| *t > 0.0 && *t < 1.0).collect::<Vec<_>>();
    turns.sort_unstable_by(f64::total_cmp);
    let (mut rest, mut done) = ([(0.0, 0.0); 4], 0.0);
    let n = p.len();
    rest[..n].copy_from_slice(p);
    for t in turns.into_iter().chain([1.0]) {
        let part = if t < 1.0 {
            let (before, after) = split(&rest[..n], (t - done) / (1.0 - done));
            (rest, done) = (after, t);
            before
        } else {
            rest
        };
        let far = |v: [f64; 4]| {
            let v = v.map(|v| (v * 64.0) as i64);
            if n == 4 {
                let third = ((v[0] * 8 - v[1] * 15 + v[2] * 6 + v[3]) * 19) >> 9;
                let two = ((v[0] + v[1] * 6 - v[2] * 15 + v[3] * 8) * 19) >> 9;
                third.abs().max(two.abs())
            } else {
                ((v[1] * 2 - v[0] - v[2]) >> 2).abs()
            }
        };
        let (dx, dy) = (far(part.map(|p| p.0)), far(part.map(|p| p.1)));
        let distance = (dx.max(dy) + dx.min(dy) / 2 + 4) >> 3;
        let shift = (64 - distance.leading_zeros()) / 2;
        let shift = if n == 4 { shift + 1 } else { shift.max(1) };
        steps(&part[..n], 1 << shift.min(6));
    }
}

/// Where a curve's y stops rising or falling.
fn turns(p: &[(f64, f64)]) -> Vec<f64> {
    let y = |i: usize| p[i].1;
    if p.len() == 3 {
        return vec![(y(0) - y(1)) / (y(0) - 2.0 * y(1) + y(2))];
    }
    let a = y(3) - y(0) + 3.0 * (y(1) - y(2));
    let b = 2.0 * (y(0) - 2.0 * y(1) + y(2));
    let c = y(1) - y(0);
    if a.abs() < 1e-9 {
        return vec![-c / b];
    }
    let d = b * b - 4.0 * a * c;
    if d < 0.0 {
        return Vec::new();
    }
    vec![(-b + d.sqrt()) / (2.0 * a), (-b - d.sqrt()) / (2.0 * a)]
}

type Points = [(f64, f64); 4];

/// A curve cut at `t`: the part before and the part after.
fn split(p: &[(f64, f64)], t: f64) -> (Points, Points) {
    let n = p.len();
    let (mut before, mut after) = ([p[0]; 4], [p[n - 1]; 4]);
    let mut left = [(0.0, 0.0); 4];
    left[..n].copy_from_slice(p);
    for k in 1..n {
        for i in 0..n - k {
            left[i].0 += (left[i + 1].0 - left[i].0) * t;
            left[i].1 += (left[i + 1].1 - left[i].1) * t;
        }
        before[k] = left[0];
        after[n - 1 - k] = left[n - 1 - k];
    }
    (before, after)
}

/// Each pixel's area inside the lines. Between two heights where a line starts or ends, the inside is the
/// trapezoids between lines, left to right.
fn areas(lines: &[Line], w: usize, h: usize, even_odd: bool) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let mut row = vec![0f32; w + 2];
    let (mut live, mut next): (Vec<Line>, usize) = (Vec::new(), 0);
    let (mut heights, mut across): (Vec<f64>, Vec<(f64, f64, i32)>) = (Vec::new(), Vec::new());
    for (y, out) in out.chunks_exact_mut(w).enumerate() {
        let (top, bottom) = (y as f64, y as f64 + 1.0);
        live.retain(|l| l.y1 > top);
        while next < lines.len() && lines[next].y0 < bottom {
            if lines[next].y1 > top {
                live.push(lines[next]);
            }
            next += 1;
        }
        if live.is_empty() {
            continue;
        }
        heights.clear();
        heights.extend([top, bottom]);
        heights.extend(live.iter().flat_map(|l| [l.y0, l.y1]).filter(|v| *v > top && *v < bottom));
        heights.sort_unstable_by(f64::total_cmp);
        heights.dedup();
        row.fill(0.0);
        for band in heights.windows(2) {
            let (t, b) = (band[0], band[1]);
            across.clear();
            across.extend(live.iter().filter(|l| l.y0 <= t && l.y1 >= b).map(|l| {
                let slope = (l.x1 - l.x0) / (l.y1 - l.y0);
                let at = |y: f64| (l.x0 + (y - l.y0) * slope).clamp(0.0, w as f64);
                (at(t), at(b), l.turn)
            }));
            across.sort_unstable_by(|p, q| (p.0 + p.1).total_cmp(&(q.0 + q.1)));
            let (mut wind, mut inside) = (0, false);
            for &(xt, xb, turn) in &across {
                wind += turn;
                let now = if even_odd { wind % 2 != 0 } else { wind != 0 };
                if now != inside {
                    right_of(&mut row, xt, xb, if now { b - t } else { t - b });
                    inside = now;
                }
            }
        }
        let mut sum = 0.0;
        for (out, step) in out.iter_mut().zip(&row) {
            sum += step;
            *out = (sum * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Add `weight` times the share of each pixel right of a line from `x0` to `x1`, as steps between pixels.
fn right_of(row: &mut [f32], x0: f64, x1: f64, weight: f64) {
    let (lo, hi) = (x0.min(x1), x0.max(x1));
    let mut before = 0.0;
    let first = lo.floor() as usize;
    // The integral of a pixel's share as the line moves left.
    let share = |u: f64| if u <= 0.0 { 0.0 } else if u < 1.0 { u * u / 2.0 } else { u - 0.5 };
    for x in first..row.len() {
        let end = x as f64 + 1.0;
        let now = if hi - lo < 1e-7 { (end - lo).clamp(0.0, 1.0) } else { (share(end - lo) - share(end - hi)) / (hi - lo) };
        row[x] += ((now - before) * weight) as f32;
        before = now;
        if x as f64 >= hi {
            break;
        }
    }
}

/// A pixel's 4 samples; each is at a height of its own.
const FOUR: [(f64, f64); 4] = [(0.375, 0.125), (0.875, 0.375), (0.125, 0.625), (0.625, 0.875)];

/// The share of each pixel's samples inside the lines, worked out on every `every`th row.
fn samples(lines: &[Line], w: usize, h: usize, even_odd: bool, at: &[(f64, f64)], every: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let mut turns = vec![0i32; w + 1];
    let mut hits = vec![0u8; w];
    let (mut live, mut next): (Vec<Line>, usize) = (Vec::new(), 0);
    for top in (0..h).step_by(every) {
        let y = top as f64;
        live.retain(|l| l.y1 > y);
        while next < lines.len() && lines[next].y0 < y + 1.0 {
            if lines[next].y1 > y {
                live.push(lines[next]);
            }
            next += 1;
        }
        if live.is_empty() {
            continue;
        }
        hits.fill(0);
        for &(sx, sy) in at {
            let sample = y + sy;
            turns.fill(0);
            let mut any = false;
            for l in live.iter().filter(|l| l.y0 <= sample && l.y1 > sample) {
                let x = l.x0 + (sample - l.y0) * (l.x1 - l.x0) / (l.y1 - l.y0);
                turns[(x - sx).ceil().clamp(0.0, w as f64) as usize] += l.turn;
                any = true;
            }
            if !any {
                continue;
            }
            let mut wind = 0;
            for (hit, turn) in hits.iter_mut().zip(&turns) {
                wind += turn;
                *hit += u8::from(if even_odd { wind % 2 != 0 } else { wind != 0 });
            }
        }
        for row in out[top * w..].chunks_exact_mut(w).take(every) {
            for (out, &hit) in row.iter_mut().zip(&hits) {
                *out = ((usize::from(hit) * 255 + at.len() / 2) / at.len()) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: (u32, u32) = (800, 600);
    const PLAIN: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    fn polygon(points: &[(f32, f32)]) -> PathShape {
        PathShape::new(vec![points.iter().map(|&p| Segment::Line(p)).collect()], false, false).expect("a shape")
    }

    /// An outline with a different content for every `i`.
    fn icon(i: usize) -> PathShape {
        let i = i as f32;
        polygon(&[(0.0, 0.0), (20.0, 1.0 + i / 256.0 % 9.0), (11.0, 23.0), (1.0 + (i / 9.0).floor() % 8.0, 12.0)])
    }

    /// The coverage at a pixel of the pieces, from what was written to the atlas.
    fn coverage(masks: &PathMasks, pieces: &[Piece], x: i32, y: i32) -> u8 {
        let on = |p: &&Piece| (p.x..p.x + p.w as i32).contains(&x) && (p.y..p.y + p.h as i32).contains(&y);
        let Some(p) = pieces.iter().find(on) else { return 0 };
        let Some((u, v)) = p.texel else { return p.level };
        let up = masks.uploads.iter().rev().find(|up| (up.x, up.y) == (u.into(), v.into())).expect("written");
        up.bytes[((y - p.y) * up.w as i32 + x - p.x) as usize]
    }

    #[test]
    fn the_same_outline_is_rasterised_once() {
        let mut masks = PathMasks::default();
        for i in 0..1000 {
            let m = [1.0, 0.0, 0.0, 1.0, (i % 30 * 25) as f32, (i / 30 * 15) as f32];
            let (_, pieces) = masks.mask(&icon(1), m, VIEW).expect("drawn");
            assert_eq!(pieces.len(), 1, "one quad an icon");
        }
        assert_eq!(masks.work.rasterized, 1);
        // A place in the pixel of its own is a mask of its own.
        masks.mask(&icon(1), [1.0, 0.0, 0.0, 1.0, 0.5, 0.0], VIEW).expect("drawn");
        assert_eq!(masks.work.rasterized, 2);
    }

    #[test]
    fn an_outline_that_changes_every_frame_does_not_push_out_the_others() {
        let mut masks = PathMasks::default();
        let still: Vec<PathShape> = (0..100).map(|i| icon(i * 7)).collect();
        for shape in &still {
            masks.mask(shape, PLAIN, VIEW);
        }
        for frame in 0..4_000 {
            masks.begin_frame();
            masks.uploads.clear();
            for shape in &still {
                masks.mask(shape, PLAIN, VIEW);
            }
            assert_eq!(masks.work.rasterized, 0, "frame {frame}: the ones that stay are kept");
            masks.mask(&icon(1000 + frame), PLAIN, VIEW);
            assert!(masks.work.rasterized <= 1 && masks.uploads.len() <= 1);
        }
        let (held, bytes) = masks.held();
        assert!(held <= (ATLAS / CELL * CELL_ROWS) as usize && bytes <= MAX_BYTES + 1024, "{held} masks, {bytes} bytes");
    }

    #[test]
    fn a_frame_with_more_outlines_than_the_atlas_holds_still_draws_them_all() {
        let mut masks = PathMasks::default();
        masks.begin_frame();
        let mut distinct = std::collections::HashSet::new();
        for i in 0..3000 {
            let shape = icon(i);
            distinct.insert(shape.key());
            let (_, pieces) = masks.mask(&shape, PLAIN, VIEW).expect("drawn");
            assert!(!pieces.is_empty());
            assert_eq!(coverage(&masks, &pieces, 9, 9), 255, "outline {i}");
        }
        assert!(distinct.len() > 1800, "{} outlines", distinct.len());
    }

    #[test]
    fn a_page_that_changes_large_paths_every_frame_is_held_to_its_budget() {
        let mut masks = PathMasks::default();
        let mut spent = Vec::new();
        for frame in 0..14 {
            masks.begin_frame();
            masks.uploads.clear();
            for i in 0..60 {
                let d = (frame * 60 + i) as f32 / 256.0;
                masks.mask(&polygon(&[(0.0, 0.0), (790.0, 40.0 + d), (400.0, 590.0), (3.0, 300.0)]), PLAIN, VIEW);
            }
            spent.push(masks.work.spent);
        }
        // Saved work is used up, then every frame has what a frame is given.
        assert!(spent[0] > spent[13] && spent[13] <= WORK_PER_FRAME + 61 * WORK_FLOOR, "{spent:?}");
        // When it stops, the mask left rough is made again.
        let last = polygon(&[(0.0, 0.0), (790.0, 77.0), (400.0, 590.0), (3.0, 300.0)]);
        for _ in 0..40 {
            masks.begin_frame();
            masks.mask(&last, PLAIN, VIEW);
        }
        assert!(masks.masks.values().filter(|m| m.used == masks.frame).all(|m| !m.rough));
    }

    #[test]
    fn large_paths_whose_scale_changes_every_frame_are_held_to_the_budget() {
        let mut masks = PathMasks::default();
        // 20 stars, each with a box of two viewports.
        let points = |i: usize| -> Vec<(f32, f32)> {
            (0..40)
                .map(|k| {
                    let (angle, r) = ((k * 9 + i) as f32 * std::f32::consts::PI / 180.0, if k % 2 == 0 { 0.5 } else { 0.35 });
                    ((0.5 + r * angle.cos()) * 1200.0, (0.5 + r * angle.sin()) * 800.0)
                })
                .collect()
        };
        let stars: Vec<PathShape> = (0..20).map(|i| polygon(&points(i))).collect();
        let (mut spent, mut texels) = (Vec::new(), Vec::new());
        for frame in 0..30 {
            masks.begin_frame();
            masks.uploads.clear();
            for star in &stars {
                let scale = 1.0 + frame as f32 / 100.0;
                let (at, pieces) = masks.mask(star, [scale, 0.0, 0.0, scale, 0.0, 0.0], VIEW).expect("drawn");
                let middle = ((600.0 * scale) as i32 - at.0, (400.0 * scale) as i32 - at.1);
                assert_eq!(coverage(&masks, &pieces, middle.0, middle.1), 255, "frame {frame}");
            }
            assert_eq!(masks.work.rasterized, 20);
            assert!(5 * masks.work.texels <= masks.work.spent, "every texel is charged");
            // Far fewer than the pixels of the boxes.
            assert!(masks.work.texels < 20 * 2 * 800 * 600 / 2, "{} texels", masks.work.texels);
            spent.push(masks.work.spent);
            texels.push(masks.work.texels);
        }
        let most = WORK_PER_FRAME + 20 * WORK_FLOOR;
        let total: u64 = spent.iter().sum();
        assert!(total <= WORK_SAVED + 30 * most, "{spent:?}");
        assert!(spent[20..].iter().all(|s| *s <= most), "{spent:?}");
        assert!(texels[20..].iter().all(|t| *t <= most / 5), "{texels:?}");
    }

    #[test]
    fn huge_coordinates_and_huge_outlines_are_bounded() {
        let mut masks = PathMasks::default();
        // The viewport is well inside this: one colour, whatever its size.
        let huge = polygon(&[(-4e8, -4e8), (4e8, -4e8), (4e8, 4e8), (-4e8, 4e8)]);
        let (at, pieces) = masks.mask(&huge, PLAIN, VIEW).expect("drawn");
        assert!(masks.work.texels < 4_000_000, "{} texels", masks.work.texels);
        assert!(pieces.iter().all(|p| p.texel.is_none()), "no edge near the viewport");
        let full: u64 = pieces
            .iter()
            .map(|p| {
                let (x, y) = (i64::from(p.x) + i64::from(at.0), i64::from(p.y) + i64::from(at.1));
                let w = (x + i64::from(p.w)).min(800) - x.max(0);
                let h = (y + i64::from(p.h)).min(600) - y.max(0);
                (w.max(0) * h.max(0)) as u64
            })
            .sum();
        assert_eq!(full, 800 * 600);
        // Scrolled a little, the same part of it serves.
        let before = masks.work.rasterized;
        let again = (0..64).filter(|y| {
            masks.mask(&huge, [1.0, 0.0, 0.0, 1.0, 0.0, -(*y as f32) * 32.0], VIEW);
            masks.work.rasterized > before
        });
        assert!(again.count() > 0);
        assert!(masks.work.rasterized - before <= 10, "{} for 2048 px", masks.work.rasterized - before);
        for bad in [f32::NAN, f32::INFINITY, 1e30] {
            assert!(masks.mask(&icon(3), [1.0, 0.0, 0.0, 1.0, bad, 0.0], VIEW).is_none());
            masks.mask(&icon(3), [bad, 0.0, 0.0, 1.0, 0.0, 0.0], VIEW);
        }
    }

    #[test]
    fn a_million_segments_are_bounded_by_the_work_allowed() {
        let mut points: Vec<(f32, f32)> =
            (0..1_000_000).map(|i| ((i % 799) as f32, if i % 2 == 0 { 0.0 } else { 599.0 - (i % 7) as f32 })).collect();
        points.push((0.0, 599.0));
        let shape = polygon(&points);
        let mut masks = PathMasks::default();
        let (_, pieces) = masks.mask(&shape, PLAIN, VIEW).expect("drawn");
        assert!(masks.work.spent <= WORK_SAVED, "{}", masks.work.spent);
        assert!(pieces.len() < 100_000, "{} pieces", pieces.len());
        let curves = std::iter::once(Segment::Line((0.0, 0.0)))
            .chain((0..1_000_000).map(|i| Segment::Cubic((i as f32, 900.0), (0.0, i as f32 % 77.0), (i as f32 % 31.0, 31.0))));
        let shape = PathShape::new(vec![curves.collect()], false, false).expect("a shape");
        masks.mask(&shape, PLAIN, VIEW);
    }

    #[test]
    fn a_share_of_a_pixel_is_its_area() {
        let mut masks = PathMasks::default();
        let (_, pieces) = masks.mask(&polygon(&[(0.0, 0.0), (10.3, 0.0), (10.3, 9.75), (0.0, 9.75)]), PLAIN, VIEW).unwrap();
        assert_eq!(coverage(&masks, &pieces, 5, 5), 255);
        assert!((i32::from(coverage(&masks, &pieces, 10, 5)) - 77).abs() <= 1);
        assert_eq!(coverage(&masks, &pieces, 5, 9), 191);
        assert_eq!(coverage(&masks, &pieces, 12, 5), 0);
        // One pixel past 32 px: quarters.
        let (_, pieces) = masks.mask(&polygon(&[(0.0, 0.0), (33.3, 0.0), (33.3, 9.75), (0.0, 9.75)]), PLAIN, VIEW).unwrap();
        assert_eq!(coverage(&masks, &pieces, 33, 5), 64);
    }
}
