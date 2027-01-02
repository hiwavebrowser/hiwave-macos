//! Filled outlines (`DisplayCommand::FillPath`) as coverage masks, in one atlas, kept between frames.
//!
//! The two rules are Chrome 148's, measured (`rustkit-engine`'s `svg_edges_tests`). A path whose box fits in
//! 32x32 device px gets each pixel's area inside it, its points moved to the nearest quarter of a pixel
//! vertically; a larger one 4 samples a pixel. Circles, ellipses and rects get the area at any size.
//!
//! A mask is cut into pieces: one cell for a small path, 16 px tiles for a large one. Only the tiles a line
//! crosses are worked out pixel by pixel; the others are full or empty as a whole, and full ones are merged
//! into plain quads. So work and memory go to edges and not to insides.

use rustkit_layout::{path_data::Segment, PathShape};
use std::collections::HashMap;
use std::ops::Range;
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
/// A box larger than this many viewports, or longer than this many of its sides, is only rasterised around it.
const WHOLE_VIEWPORTS: f64 = 4.0;
/// That part's corners are multiples of this, so a scroll finds the same part again.
const WINDOW: i64 = 256;
/// What the cache may hold besides the atlas.
const MAX_BYTES: usize = 8 << 20;
/// Line segments one path is cut into at most.
const MAX_LINES: usize = 1 << 20;
/// Rasterising work (at most about a nanosecond a unit) added each frame, and the most saved up. A path past it
/// is worked out at a half, a quarter, … of its size and drawn larger, so a page that changes every path in
/// every frame gets rougher edges, not a stall.
const WORK_PER_FRAME: u64 = 4 << 20;
const WORK_SAVED: u64 = 32 << 20;
/// What a path may always spend.
const WORK_FLOOR: u64 = 1 << 16;
/// The most pixels a texel's side may stand for.
const ROUGHEST: u32 = 1024;
/// Going through a row of pixels that no line is in.
const EMPTY_ROW: u64 = 8;
/// What a line costs at least, cut from a curve and sorted.
const LINE: u64 = 64;
/// Pieces a frame may draw at their full size, then at a half, a quarter, …: tiles twice as large are fewer.
const PIECES_PER_SIZE: u64 = 1 << 17;
/// The most pieces of a mask the atlas has no room for. One with more is made at a half, a quarter, ….
const MOST_RUNS: usize = 1 << 16;

/// Where a full texel is: the first tile is kept for it.
pub(crate) const WHITE: (f32, f32) = (8.0, TILES_TOP as f32 + 8.0);

/// A rectangle of a mask, in px from the pixel the shape's corner is in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Piece {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// The pixels a texel's side stands for.
    pub scale: u32,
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
    shape: u128,
    /// The transform's linear part, as bits.
    linear: [u32; 4],
    phase: (u8, u8),
    window: Option<[i64; 4]>,
    /// The pixels a texel's side stands for at least.
    least: u32,
}

struct Mask {
    pieces: Arc<[Piece]>,
    slots: Vec<u16>,
    small: bool,
    /// Worked out at less than its size for want of work saved up.
    rough: bool,
    used: u64,
    bytes: usize,
}

/// Counters for one frame.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Work {
    pub rasterized: u64,
    /// Of those, made at less than their size.
    pub rough: u64,
    pub texels: u64,
    /// What it cost, in the units of `WORK_PER_FRAME`.
    pub spent: u64,
    /// Rows and tiles gone through, of every size tried.
    pub steps: u64,
    /// Pieces handed out, for new masks and kept ones.
    pub pieces: u64,
    /// Gradient bands gone through (`path_draw`).
    pub bands: u64,
    /// Writes to the atlas's texture, and their bytes (`path_draw`).
    pub writes: u64,
    pub written: u64,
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
        let (wide, high) = (around[2] - around[0], around[3] - around[1]);
        // Each side by itself too: a long one has as many rows or tiles however thin it is.
        let whole = [wide * high / vh, wide].iter().all(|v| *v <= WHOLE_VIEWPORTS * vw) && high <= WHOLE_VIEWPORTS * vh;
        let window = (!whole).then(|| {
            let down = |v: i64| v.div_euclid(WINDOW) * WINDOW;
            // As long as the viewport and one step more, so both ends move at the same scroll.
            let long = |v: f64| down(v as i64 + 2 * WINDOW - 1);
            let (x, y) = (down(-i64::from(px)), down(-i64::from(py)));
            [x, y, x + long(vw), y + long(vh)]
        });
        // One zero, so -0 and 0 are the same transform.
        let linear = [m[0], m[1], m[2], m[3]].map(|v| (v + 0.0).to_bits());
        // A small one is one piece at any size.
        let sizes = if wide.max(high) <= SMALL { 0 } else { self.work.pieces / PIECES_PER_SIZE };
        let least = 1 << sizes.min(ROUGHEST.ilog2().into());
        let key = Key { shape: shape.key(), linear, phase: (fx, fy), window, least };
        let (frame, saved) = (self.frame, self.saved);
        if let Some(mask) = self.masks.get_mut(&key) {
            if !(mask.rough && saved == WORK_SAVED) {
                mask.used = frame;
                self.work.pieces += mask.pieces.len() as u64;
                return Some(((px, py), mask.pieces.clone()));
            }
            self.forget(&key);
        }

        let raster = |least: u32, allowed: u64| {
            let phase = (f64::from(fx) / PHASES, f64::from(fy) / PHASES);
            // The shape's points are kept from its origin already.
            let place = |x: f32, y: f32| {
                let (x, y) = (f64::from(x), f64::from(y));
                (m64[0] * x + m64[2] * y + phase.0, m64[1] * x + m64[3] * y + phase.1)
            };
            rasterize(shape, place, window, least, allowed)
        };
        self.work.rasterized += 1;
        let mut least = least;
        let pieces = loop {
            let mut raster = raster(least, self.saved.max(WORK_FLOOR))?;
            // One too costly for all that can be saved up is not tried again.
            raster.rough &= self.saved < WORK_SAVED;
            self.saved = self.saved.saturating_sub(raster.work);
            self.work.spent += raster.work;
            self.work.texels += raster.texels;
            self.work.steps += raster.steps;
            let scale = raster.scale;
            if let Some(pieces) = self.keep(key, raster) {
                self.work.rough += u64::from(scale > 1);
                break pieces;
            }
            least = scale * 2;
        };
        self.work.pieces += pieces.len() as u64;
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

    /// Cut a rasterised mask into pieces and keep it; one there is no room for is drawn as plain quads, unless they
    /// are too many: `None`.
    fn keep(&mut self, key: Key, raster: Raster) -> Option<Arc<[Piece]>> {
        let small = raster.small;
        let kind = usize::from(!small);
        let slots = raster.pieces.iter().filter(|p| p.texel.is_some()).count();
        if !self.make_room(kind, slots) {
            let pieces = runs(&raster);
            return (pieces.len() <= MOST_RUNS || raster.scale >= ROUGHEST).then(|| pieces.into());
        }
        let mut pieces = raster.pieces;
        let mut taken = Vec::with_capacity(slots);
        let mut coverage = &raster.coverage[..];
        for piece in pieces.iter_mut().filter(|p| p.texel.is_some()) {
            let Some(slot) = self.free[kind].pop() else { break };
            taken.push(slot);
            let (x, y) = slot_origin(kind, slot);
            let (w, h) = (piece.w / piece.scale, piece.h / piece.scale);
            let (own, rest) = coverage.split_at((w * h) as usize);
            coverage = rest;
            piece.texel = Some((x as u16, y as u16));
            self.uploads.push(Upload { x, y, w, h, bytes: own.to_vec() });
        }
        let pieces: Arc<[Piece]> = pieces.into();
        let bytes = 128 + std::mem::size_of_val(&*pieces) + taken.len() * 2;
        self.bytes += bytes;
        let mask = Mask { pieces: pieces.clone(), slots: taken, small, rough: raster.rough, used: self.frame, bytes };
        self.masks.insert(key, mask);
        Some(pieces)
    }
}

/// A mask before it has its slots.
struct Raster {
    /// Those with a `texel` have no slot yet.
    pieces: Vec<Piece>,
    /// Their texels' coverage, one piece after the other, row by row.
    coverage: Vec<u8>,
    small: bool,
    scale: u32,
    /// Made with less than it asked for.
    rough: bool,
    /// Texels worked out one by one.
    texels: u64,
    work: u64,
    /// See [`Work::steps`].
    steps: u64,
}

const TEXTURED: Option<(u16, u16)> = Some((0, 0));

/// A mask without the atlas: each row's runs of one coverage, in sixteenths.
fn runs(r: &Raster) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut coverage = &r.coverage[..];
    let level = |c: u8| ((u32::from(c) + 8) / 17 * 17) as u8;
    for piece in &r.pieces {
        if piece.texel.is_none() {
            pieces.push(*piece);
            continue;
        }
        let (w, k) = ((piece.w / piece.scale) as usize, piece.scale);
        let (own, rest) = coverage.split_at(w * (piece.h / k) as usize);
        coverage = rest;
        for (y, row) in own.chunks_exact(w).enumerate() {
            let mut x = 0;
            while x < w {
                let start = x;
                let of = level(row[x]);
                while x < w && level(row[x]) == of {
                    x += 1;
                }
                if of > 0 {
                    let (left, top) = (piece.x + (start as u32 * k) as i32, piece.y + (y as u32 * k) as i32);
                    pieces.push(Piece { x: left, y: top, w: (x - start) as u32 * k, h: k, texel: None, level: of, ..*piece });
                }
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
    least: u32,
    allowed: u64,
) -> Option<Raster> {
    // Past this, rounding could put a line beside the tile it was found in.
    let place = |x: f32, y: f32| {
        let (x, y) = place(x, y);
        (x.clamp(-1e9, 1e9), y.clamp(-1e9, 1e9))
    };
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
    // Level ones change no coverage, but the two sides of one can be in the same tile.
    let mut level: Vec<Line> = Vec::new();
    let origin = (area[0] as f64, area[1] as f64);
    let quarter = |y: f64| if rule == Rule::Small { (y * 4.0 + 0.5).floor() / 4.0 } else { y };
    let mut line = |a: (f64, f64), b: (f64, f64)| {
        let (ya, yb) = (quarter(a.1 - origin.1), quarter(b.1 - origin.1));
        let (xa, xb) = (a.0 - origin.0, b.0 - origin.0);
        if ya.max(yb) < 0.0 || ya.min(yb) >= h as f64 {
            return;
        }
        if ya == yb {
            level.push(Line { x0: xa, y0: ya, x1: xb, y1: yb, turn: 0 });
            return;
        }
        lines.push(if ya < yb {
            Line { x0: xa, y0: ya, x1: xb, y1: yb, turn: 1 }
        } else {
            Line { x0: xb, y0: yb, x1: xa, y1: ya, turn: -1 }
        });
    };
    let most_steps = (MAX_LINES / curves.max(1)).clamp(1, 1024);
    let affordable = (allowed / (LINE * curves.max(1) as u64)).clamp(1, 1024) as usize;
    let short_of_work = affordable < most_steps;
    let most_steps = most_steps.min(affordable);
    let mut cut_short = false;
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
                    cut_short |= curve(&[from, c, p], rule, most_steps, &mut line);
                    p
                }
                Segment::Cubic(c1, c2, p) => {
                    let (c1, c2, p) = (place(c1.0, c1.1), place(c2.0, c2.1), place(p.0, p.1));
                    cut_short |= curve(&[from, c1, c2, p], rule, most_steps, &mut line);
                    p
                }
            };
            from = to;
        }
        line(from, first);
    }
    lines.sort_unstable_by(|a, b| a.y0.total_cmp(&b.y0));

    // The rows no line is in.
    let (mut reached, mut empty) = (0, 0);
    for l in &lines {
        empty += (l.y0.max(0.0) as u64).saturating_sub(reached);
        reached = reached.max(l.y1.min(h as f64).max(0.0).ceil() as u64);
    }
    empty += (h as u64).saturating_sub(reached);

    // The largest size that is allowed. Every texel of a crossed tile is charged, so are the lines, rows and tiles.
    let small = w <= CELL as usize && h <= CELL as usize;
    let (of_row, of_texel) = if rule == Rule::Samples { (4, 5) } else { (24, 3) };
    let count = (lines.len() + level.len()) as u64;
    let rows: u64 = lines.iter().map(|l| (l.y1.min(h as f64) - l.y0.max(0.0)).max(0.0).ceil() as u64).sum();
    let (mut scale, mut lines_at) = (least, 1);
    // Cutting the curves and sorting.
    let mut spent = 16 * count;
    let mut steps = 0;
    let (grid, texels) = loop {
        let of_rows = of_row * (rows / u64::from(scale) + 2 * count) + EMPTY_ROW * empty / u64::from(scale);
        let side = if small { CELL } else { TILE };
        // The grid is only made if there is enough for it.
        let of_grid = 2 * count + [w, h].iter().map(|v| v.div_ceil((scale * side) as usize) as u64).product::<u64>();
        if spent + of_rows + of_grid <= allowed || scale == ROUGHEST {
            let smaller = f64::from(scale / lines_at);
            for l in lines.iter_mut().chain(&mut level).filter(|_| scale > lines_at) {
                (l.x0, l.y0, l.x1, l.y1) = (l.x0 / smaller, l.y0 / smaller, l.x1 / smaller, l.y1 / smaller);
            }
            lines_at = scale;
            let grid = Grid::new(w.div_ceil(scale as usize), h.div_ceil(scale as usize), side as usize, &lines, &level);
            let texels = grid.texels();
            steps += grid.crossed.len() as u64;
            spent += of_grid;
            if spent + of_rows + of_texel * texels <= allowed || scale == ROUGHEST {
                spent += of_rows + of_texel * texels;
                break (grid, texels);
            }
        }
        scale *= 2;
    };
    let corner = (i32::try_from(area[0]).ok()?, i32::try_from(area[1]).ok()?);
    let (pieces, coverage, rows) = fill(&grid, &lines, rule, shape.even_odd(), corner, scale, small);
    steps += rows + grid.crossed.len() as u64;
    Some(Raster { pieces, coverage, small, scale, rough: scale > least || (short_of_work && cut_short), texels, work: spent, steps })
}

/// The mask's tiles, and which of them a line crosses. The outline is closed, so all of any other tile has the
/// same lines around it: it is inside or outside as a whole.
struct Grid {
    w: usize,
    h: usize,
    side: usize,
    across: usize,
    crossed: Vec<bool>,
}

impl Grid {
    fn new(w: usize, h: usize, side: usize, lines: &[Line], level: &[Line]) -> Self {
        let (across, down) = (w.div_ceil(side), h.div_ceil(side));
        let mut crossed = vec![false; across * down];
        let long = side as f64;
        for l in lines.iter().chain(level) {
            let (top, bottom) = (l.y0.max(0.0), l.y1.min(h as f64));
            let last = ((bottom / long) as usize).min(down - 1);
            for ty in (top / long) as usize..=last {
                let at = |y: f64| {
                    if l.y0 == l.y1 { l.x0 } else { l.x0 + (y.clamp(l.y0, l.y1) - l.y0) * (l.x1 - l.x0) / (l.y1 - l.y0) }
                };
                let (a, b) = (at(ty as f64 * long), if l.y0 == l.y1 { l.x1 } else { at((ty + 1) as f64 * long) });
                // A line changes the pixels up to the one after it. The rest is for rounding.
                let (from, to) = (a.min(b) - 0.01, a.max(b) + 1.01);
                if from >= w as f64 {
                    continue;
                }
                let (from, to) = ((from.max(0.0) / long) as usize, ((to.max(0.0) / long) as usize).min(across - 1));
                crossed[ty * across + from..=ty * across + to].fill(true);
            }
        }
        Self { w, h, side, across, crossed }
    }

    fn width(&self, tx: usize) -> usize {
        self.side.min(self.w - tx * self.side)
    }

    /// The pixels in crossed tiles.
    fn texels(&self) -> u64 {
        let of_row = |(ty, row): (usize, &[bool])| {
            let height = self.side.min(self.h - ty * self.side);
            let width: usize = row.iter().enumerate().filter(|(_, c)| **c).map(|(tx, _)| self.width(tx)).sum();
            (width * height) as u64
        };
        self.crossed.chunks_exact(self.across).enumerate().map(of_row).sum()
    }
}

/// The pieces of the mask, their coverage and the rows gone through. `corner` is the pixel the grid starts at.
fn fill(
    grid: &Grid,
    lines: &[Line],
    rule: Rule,
    even_odd: bool,
    corner: (i32, i32),
    scale: u32,
    small: bool,
) -> (Vec<Piece>, Vec<u8>, u64) {
    let (w, side) = (grid.w, grid.side);
    let mut pieces: Vec<Piece> = Vec::new();
    let mut coverage = Vec::new();
    let mut rows = 0;
    // A row of tiles; only the crossed ones are written.
    let mut strip = vec![0u8; w * side];
    let mut whole = vec![false; grid.across];
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut row = Row::new(w, side, even_odd);
    let (mut live, mut next): (Vec<Line>, usize) = (Vec::new(), 0);
    for (ty, crossed) in grid.crossed.chunks_exact(grid.across).enumerate() {
        let top = ty * side;
        let high = side.min(grid.h - top);
        spans.clear();
        for tx in (0..grid.across).filter(|tx| crossed[*tx]) {
            match spans.last_mut() {
                Some(last) if last.end == tx => last.end += 1,
                _ => spans.push(tx..tx + 1),
            }
        }
        // Where no line crosses a tile, its first row tells all.
        let read = if spans.is_empty() { 1 } else { high };
        for y in 0..read {
            rows += 1;
            let at = (top + y) as f64;
            live.retain(|l| l.y1 > at);
            while next < lines.len() && lines[next].y0 < at + 1.0 {
                if lines[next].y1 > at {
                    live.push(lines[next]);
                }
                next += 1;
            }
            let out = &mut strip[y * w..(y + 1) * w];
            let whole = (y == 0).then_some(&mut whole[..]);
            if rule == Rule::Samples {
                row.samples(&live, at, &spans, out, whole);
            } else {
                row.areas(&live, at, &spans, out, whole);
            }
        }
        let strip = &strip[..];
        for tx in 0..grid.across {
            let (left, wide) = (tx * side, grid.width(tx));
            let place = |x: usize, y: usize| (corner.0 + (x as u32 * scale) as i32, corner.1 + (y as u32 * scale) as i32);
            let (x, y) = place(left, top);
            let piece = |x: i32, y: i32, w: usize, h: usize, texel| {
                Piece { x, y, w: w as u32 * scale, h: h as u32 * scale, scale, texel, level: 255 }
            };
            let texels = move || (0..high).map(move |y| &strip[y * w + left..y * w + left + wide]);
            let (least, most) = if crossed[tx] {
                texels().flatten().fold((255u8, 0u8), |(least, most), &c| (least.min(c), most.max(c)))
            } else {
                [(0, 0), (255, 255)][usize::from(whole[tx])]
            };
            if most == 0 {
                continue;
            }
            if small && crossed[tx] {
                // The box of its ink.
                let (mut x0, mut y0, mut x1, mut y1) = (wide, high, 0, 0);
                for (y, texels) in texels().enumerate() {
                    for (x, _) in texels.iter().enumerate().filter(|(_, c)| **c > 0) {
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                    }
                }
                let (x, y) = place(left + x0, top + y0);
                pieces.push(piece(x, y, x1 - x0, y1 - y0, TEXTURED));
                texels().take(y1).skip(y0).for_each(|texels| coverage.extend_from_slice(&texels[x0..x1]));
            } else if least < 255 {
                pieces.push(piece(x, y, wide, high, TEXTURED));
                texels().for_each(|texels| coverage.extend_from_slice(texels));
            } else {
                match pieces.last_mut() {
                    Some(last) if last.texel.is_none() && last.y == y && last.x + last.w as i32 == x => {
                        last.w += wide as u32 * scale;
                    }
                    _ => pieces.push(piece(x, y, wide, high, None)),
                }
            }
        }
    }
    (pieces, coverage, rows)
}

/// A curve (3 or 4 points) as lines. The steps are Chrome's for the rule, so a flat stretch lands on the same
/// side of a sample as its does. True when it needs more than `most`.
fn curve(p: &[(f64, f64)], rule: Rule, most: usize, line: &mut impl FnMut((f64, f64), (f64, f64))) -> bool {
    let mut steps = |p: &[(f64, f64)], needed: usize| {
        let n = needed.clamp(1, most);
        let mut from = p[0];
        for i in 1..=n {
            let to = if i == n { p[p.len() - 1] } else { split(p, i as f64 / n as f64).0[p.len() - 1] };
            line(from, to);
            from = to;
        }
        needed > most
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
    let (mut rest, mut done, mut cut_short) = ([(0.0, 0.0); 4], 0.0, false);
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
        cut_short |= steps(&part[..n], 1 << shift.min(6));
    }
    cut_short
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

/// What working out a row of pixels needs, kept from row to row.
struct Row {
    w: usize,
    side: usize,
    even_odd: bool,
    /// Steps between pixels, zero again after each row: of area, and of turns.
    steps: Vec<f32>,
    turns: Vec<i32>,
    hits: Vec<u8>,
    heights: Vec<f64>,
    across: Vec<(f64, f64, i32)>,
}

impl Row {
    fn new(w: usize, side: usize, even_odd: bool) -> Self {
        let (steps, turns, hits) = (vec![0.0; w + 2], vec![0; w], vec![0; w]);
        Self { w, side, even_odd, steps, turns, hits, heights: Vec::new(), across: Vec::new() }
    }

    /// The pixels of a run of tiles.
    fn pixels(&self, span: &Range<usize>) -> Range<usize> {
        span.start * self.side..(span.end * self.side).min(self.w)
    }

    /// Each pixel's area inside the lines, in the row from `top`: of the tiles in `spans`, and for the others
    /// in `whole` if they are inside. Between two heights where a line starts or
    /// ends, the inside is the trapezoids between lines, left to right.
    fn areas(&mut self, live: &[Line], top: f64, spans: &[Range<usize>], out: &mut [u8], mut whole: Option<&mut [bool]>) {
        let (w, bottom) = (self.w, top + 1.0);
        self.heights.clear();
        self.heights.extend([top, bottom]);
        self.heights.extend(live.iter().flat_map(|l| [l.y0, l.y1]).filter(|v| *v > top && *v < bottom));
        self.heights.sort_unstable_by(f64::total_cmp);
        self.heights.dedup();
        for band in self.heights.windows(2) {
            let (t, b) = (band[0], band[1]);
            let across = &mut self.across;
            across.clear();
            across.extend(live.iter().filter(|l| l.y0 <= t && l.y1 >= b).map(|l| {
                let slope = (l.x1 - l.x0) / (l.y1 - l.y0);
                let at = |y: f64| (l.x0 + (y - l.y0) * slope).clamp(0.0, w as f64);
                (at(t), at(b), l.turn)
            }));
            across.sort_unstable_by(|p, q| (p.0 + p.1).total_cmp(&(q.0 + q.1)));
            let (mut wind, mut inside) = (0, false);
            for &(xt, xb, turn) in across.iter() {
                wind += turn;
                let now = if self.even_odd { wind % 2 != 0 } else { wind != 0 };
                if now != inside {
                    right_of(&mut self.steps, xt, xb, if now { b - t } else { t - b });
                    inside = now;
                }
            }
        }
        let (mut sum, mut next) = (0.0f32, 0);
        for span in spans {
            if let Some(whole) = &mut whole {
                whole[next..span.start].fill(sum > 0.5);
            }
            next = span.end;
            let pixels = self.pixels(span);
            for (out, step) in out[pixels.clone()].iter_mut().zip(&mut self.steps[pixels]) {
                sum += std::mem::take(step);
                *out = (sum * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
        if let Some(whole) = &mut whole {
            whole[next..].fill(sum > 0.5);
        }
        self.steps[w..].fill(0.0);
        #[cfg(test)]
        assert!(self.steps.iter().all(|s| *s == 0.0), "a line in a tile it does not cross");
    }

    /// The share of each pixel's samples inside the lines, as `areas`.
    fn samples(&mut self, live: &[Line], top: f64, spans: &[Range<usize>], out: &mut [u8], mut whole: Option<&mut [bool]>) {
        for span in spans {
            let pixels = self.pixels(span);
            self.hits[pixels].fill(0);
        }
        let even_odd = self.even_odd;
        for (sx, sy) in FOUR {
            let sample = top + sy;
            for l in live.iter().filter(|l| l.y0 <= sample && l.y1 > sample) {
                let x = l.x0 + (sample - l.y0) * (l.x1 - l.x0) / (l.y1 - l.y0);
                if let Some(turns) = self.turns.get_mut((x - sx).ceil().max(0.0) as usize) {
                    *turns += l.turn;
                }
            }
            let inside = |wind: i32| if even_odd { wind % 2 != 0 } else { wind != 0 };
            let (mut wind, mut next) = (0, 0);
            for span in spans {
                if let Some(whole) = &mut whole {
                    whole[next..span.start].fill(inside(wind));
                }
                next = span.end;
                let pixels = self.pixels(span);
                for (hit, turn) in self.hits[pixels.clone()].iter_mut().zip(&mut self.turns[pixels]) {
                    wind += std::mem::take(turn);
                    *hit += u8::from(inside(wind));
                }
            }
            if let Some(whole) = &mut whole {
                whole[next..].fill(inside(wind));
            }
            #[cfg(test)]
            assert!(self.turns.iter().all(|t| *t == 0), "a line in a tile it does not cross");
        }
        for span in spans {
            let pixels = self.pixels(span);
            for (out, &hit) in out[pixels.clone()].iter_mut().zip(&self.hits[pixels]) {
                *out = ((u16::from(hit) * 255 + 2) / 4) as u8;
            }
        }
    }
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
        let k = p.scale as i32;
        up.bytes[((y - p.y) / k * up.w as i32 + (x - p.x) / k) as usize]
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

    /// The passes of a frame are submitted in parts and its masks written in rows, so a place drawn from must stay as
    /// it is until the frame ends.
    #[test]
    fn a_place_drawn_from_in_a_frame_is_not_written_in_it_again() {
        let turned = |i: usize| {
            let (sin, cos) = (i as f32 / 50.0).sin_cos();
            polygon(&[(-24.0, -24.0), (24.0, -24.0), (24.0, 24.0), (-24.0, 24.0)].map(|(x, y)| (x * cos - y * sin, x * sin + y * cos)))
        };
        let at = [1.0, 0.0, 0.0, 1.0, 100.0, 100.0];
        let mut masks = PathMasks::default();
        let mut taken_over = 0;
        let mut written = std::collections::HashSet::new();
        for frame in 0..12 {
            masks.begin_frame();
            // More than the atlas holds in the last ones.
            let count = if frame < 9 { 500 } else { 2200 };
            let mut drawn = std::collections::HashSet::new();
            for i in 0..count {
                let i = frame * 300 + i;
                for shape in [icon(i), turned(i)] {
                    masks.uploads.clear();
                    let (_, pieces) = masks.mask(&shape, at, VIEW).expect("drawn");
                    for up in &masks.uploads {
                        assert!(!drawn.contains(&(up.x, up.y)), "frame {frame}: {} {} is drawn from", up.x, up.y);
                        taken_over += usize::from(!written.insert((up.x, up.y)));
                    }
                    drawn.extend(pieces.iter().filter_map(|p| p.texel).map(|(x, y)| (u32::from(x), u32::from(y))));
                }
            }
        }
        assert!(taken_over > 1000, "{taken_over} places taken over");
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
    fn a_page_reaches_the_budget_only_with_many_large_outlines() {
        // A round shape with a wavy edge, `side` px wide.
        let blob = |side: f32| {
            let at = |k: usize, r: f32| {
                let angle = k as f32 * std::f32::consts::PI / 12.0;
                ((0.5 + r * angle.cos()) * side, (0.5 + r * angle.sin()) * side)
            };
            let curve = |k: usize| Segment::Cubic(at(3 * k + 1, 0.5), at(3 * k + 2, 0.45), at(3 * k + 3, 0.48));
            let outline = std::iter::once(Segment::Line(at(0, 0.48))).chain((0..8).map(curve)).collect();
            PathShape::new(vec![outline], false, false).expect("a shape")
        };
        // At its full size: whatever else the page draws, or this many when it opens and this many that change in
        // every frame.
        for (side, always, at_once, every_frame) in [
            (24.0, true, 6_000, 700),
            (100.0, true, 1_100, 140),
            (200.0, true, 500, 60),
            (400.0, false, 250, 30),
            (800.0, false, 120, 15),
            (1200.0, false, 80, 10),
        ] {
            let mut masks = PathMasks::default();
            masks.mask(&blob(side), PLAIN, VIEW).expect("drawn");
            let cost = masks.work.spent;
            assert_eq!((cost <= WORK_FLOOR, masks.work.rough), (always, 0), "{side} px: {cost}");
            assert!(cost * at_once <= WORK_SAVED && cost * every_frame <= WORK_PER_FRAME, "{side} px: {cost}");
        }
    }

    #[test]
    fn a_tile_no_line_crosses_is_what_its_pixels_are() {
        let mut seed = 7u32;
        let mut random = |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % below
        };
        for round in 0..400 {
            let (w, h) = (1 + random(150) as usize, 1 + random(150) as usize);
            let (mut lines, mut level) = (Vec::new(), Vec::new());
            for _ in 0..1 + random(3) {
                // Every other round on whole pixels, where lines run along the sides of tiles.
                let step = if round % 2 == 0 { 16.0 } else { 1.0 };
                let mut place = |size: usize| (f64::from(random(size as u32 * 32)) / 16.0 - size as f64 / 2.0) / step;
                let points: Vec<(f64, f64)> =
                    (0..3 + round % 5).map(|_| (place(w).round() * step, place(h).round() * step)).collect();
                for (i, a) in points.iter().enumerate() {
                    let b = points[(i + 1) % points.len()];
                    if a.1.max(b.1) < 0.0 || a.1.min(b.1) >= h as f64 {
                        continue;
                    }
                    let ((x0, y0), (x1, y1), turn) = if a.1 < b.1 { (*a, b, 1) } else { (b, *a, -1) };
                    let to = if y0 == y1 { &mut level } else { &mut lines };
                    to.push(Line { x0, y0, x1, y1, turn });
                }
            }
            lines.sort_unstable_by(|a, b| a.y0.total_cmp(&b.y0));
            let grid = Grid::new(w, h, TILE as usize, &lines, &level);
            let mut every = Grid::new(w, h, TILE as usize, &lines, &level);
            every.crossed.fill(true);
            for (rule, even_odd) in [(Rule::Samples, false), (Rule::Samples, true), (Rule::Exact, false), (Rule::Exact, true)] {
                let some = fill(&grid, &lines, rule, even_odd, (0, 0), 1, false);
                let all = fill(&every, &lines, rule, even_odd, (0, 0), 1, false);
                assert!((&some.0, &some.1) == (&all.0, &all.1), "round {round}, {w}x{h}, even-odd {even_odd}, samples {}", rule == Rule::Samples);
            }
        }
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
        // A corner of it in the view, too small for tiles.
        let corner = polygon(&[(0.0, 0.0), (500.0, 0.0), (500.0, 500.0), (0.0, 500.0)]);
        let (at, pieces) = masks.mask(&corner, [1.0, 0.0, 0.0, 1.0, -100.0, -100.0], (20, 20)).expect("drawn");
        assert_eq!(coverage(&masks, &pieces, 110 - 100 - at.0, 110 - 100 - at.1), 255);
        for bad in [f32::NAN, f32::INFINITY, 1e30] {
            assert!(masks.mask(&icon(3), [1.0, 0.0, 0.0, 1.0, bad, 0.0], VIEW).is_none());
            masks.mask(&icon(3), [bad, 0.0, 0.0, 1.0, 0.0, 0.0], VIEW);
        }
    }

    /// Two specks `long` px apart, in one outline a hundredth of a pixel thick.
    fn specks(long: f32, across: bool, i: usize) -> PathShape {
        let speck = |at: f32| {
            let turn = |(x, y): (f32, f32)| if across { (y, x) } else { (x, y) };
            [(0.0, at), (0.01, at), (0.01, at + 1.0 + i as f32), (0.0, at + 1.0)].map(|p| Segment::Line(turn(p))).to_vec()
        };
        PathShape::new(vec![speck(0.0), speck(long)], false, false).expect("a shape")
    }

    #[test]
    fn a_long_thin_outline_costs_what_is_near_the_viewport() {
        // The rows and tiles of the window, and those of its smaller sizes.
        let most = 5_000;
        for long in [2e6, 2.6e8] {
            for across in [false, true] {
                let mut masks = PathMasks::default();
                masks.mask(&specks(long, across, 0), PLAIN, VIEW);
                let steps = masks.work.steps;
                assert!(steps <= most, "{long} px, across {across}: {steps} rows and tiles");
                // Many of them, with nothing left to spend.
                masks.begin_frame();
                masks.saved = 0;
                (1..=200).for_each(|i| drop(masks.mask(&specks(long, across, i), PLAIN, VIEW)));
                assert_eq!(masks.work.rasterized, 200);
                let Work { steps, spent, .. } = masks.work;
                assert!(steps <= 200 * most && steps <= spent, "{long} px, across {across}: {steps} for {spent} units");
            }
        }
    }

    /// Bars with slanted sides over all of a `w` x `h` box, one every 12 px: every tile has an edge.
    fn bars(w: f32, h: f32) -> PathShape {
        let n = (w / 12.0) as usize;
        polygon(&(0..n).flat_map(|i| [(i as f32 * 12.0, 0.0), (i as f32 * 12.0 + 6.5, h)]).chain([(w, 0.0)]).collect::<Vec<_>>())
    }

    #[test]
    fn the_pieces_of_a_frame_are_bounded_however_often_an_outline_is_drawn() {
        let mut masks = PathMasks::default();
        let shape = bars(800.0, 600.0);
        let copy = |i: usize| [1.0, 0.0, 0.0, 1.0, (i % 7) as f32, (i % 5) as f32];
        for frame in 0..3 {
            masks.begin_frame();
            masks.uploads.clear();
            (0..2_000).for_each(|i| assert!(masks.mask(&shape, copy(i), VIEW).is_some()));
            let pieces = masks.work.pieces;
            assert!(pieces <= 1_500_000, "frame {frame}: {pieces} pieces");
        }
    }

    #[test]
    fn an_outline_the_atlas_has_no_room_for_is_not_a_piece_a_pixel() {
        let mut masks = PathMasks::default();
        let (_, pieces) = masks.mask(&bars(3000.0, 1400.0), PLAIN, (3000, 1400)).expect("drawn");
        assert!(pieces.len() <= 1 << 16, "{} pieces", pieces.len());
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
