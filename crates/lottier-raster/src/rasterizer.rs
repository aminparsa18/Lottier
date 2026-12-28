//! The coverage rasterizer: paths to anti-aliased spans.
//!
//! The method is the one in FreeType's gray rasterizer, libart, font-rs and stb_truetype
//! (planning.md §3.5): every line segment adds, to each pixel cell it crosses, the signed area
//! of the cell to its right that it covers ("area") and its signed height there ("cover") to all
//! cells further right. A running sum along a row then gives each pixel's accumulated winding,
//! weighted by area: exact anti-aliasing in one pass. This code is written from that
//! description, not copied from any of them.
//!
//! It is exact where the winding inside a pixel stays within 0 and ±1. Where a pixel holds a
//! real boundary and an edge between two inside regions (stroke outlines overlap themselves),
//! the sum counts the overlap twice and is clamped: accepted, as in FreeType and rlottie
//! (planning.md D17).
//!
//! Work is done in bands of [`BAND`] rows, so the accumulation buffer is the path's width by
//! `BAND` rows and stays in cache; segments are sorted by their top once and each band only
//! visits the segments that reach it.

use alloc::vec::Vec;

use lottier_geom::{Affine, Path, PathEl, Point};

use crate::math;
use crate::spans::Spans;

/// Which points a path covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FillRule {
    /// Points with a non-zero winding number (the rule for stroke outlines).
    #[default]
    NonZero,
    /// Points with an odd winding number.
    EvenOdd,
}

/// Rows per band.
pub const BAND: u32 = 16;

/// The largest surface width or height a fill covers; anything past it is left out.
pub const MAX_DIMENSION: u32 = 1 << 16;

/// A line segment in device space, clipped to the surface, going down (`y0 < y1`).
#[derive(Clone, Copy, Debug)]
struct Line {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    /// +1 when the original segment went down, -1 when it went up.
    dir: f32,
}

/// The flattening tolerance a new [`Rasterizer`] uses, in device pixels (planning.md §3.5).
pub const DEFAULT_TOLERANCE: f32 = 0.25;

/// Turns paths into [`Spans`]. Keep one and reuse it: its buffers are kept between fills, so a
/// steady state allocates nothing.
#[derive(Clone, Debug)]
pub struct Rasterizer {
    tolerance: f32,
    /// The path being filled, in device space.
    device: Path,
    lines: Vec<Line>,
    /// Indices into `lines` of the segments reaching the current band.
    active: Vec<u32>,
    /// `BAND` rows of accumulated area and cover, `stride` cells each.
    acc: Vec<f32>,
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self {
            tolerance: DEFAULT_TOLERANCE,
            device: Path::new(),
            lines: Vec::new(),
            active: Vec::new(),
            acc: Vec::new(),
        }
    }
}

impl Rasterizer {
    /// A rasterizer with empty buffers and the [`DEFAULT_TOLERANCE`].
    pub fn new() -> Self {
        Self::default()
    }

    /// The flattening tolerance, in device pixels.
    pub fn tolerance(&self) -> f32 {
        self.tolerance
    }

    /// Sets how far, in device pixels, the lines a curve is flattened into may stray from it.
    /// Zero, negative or NaN draws each curve as its chord.
    pub fn set_tolerance(&mut self, tolerance: f32) {
        self.tolerance = tolerance;
    }

    /// Fills `path`, transformed by `transform`, into `out` (cleared first), for a surface of
    /// `width` by `height` pixels.
    ///
    /// Curves are flattened in device space, within the [tolerance](Self::set_tolerance). Open
    /// sub-paths are closed.
    /// Anything outside the surface is clipped away; a part left of it still counts for the
    /// winding of the pixels to its right, as it should. A path with a point that is not finite
    /// after the transform covers nothing.
    pub fn fill(
        &mut self,
        path: &Path,
        transform: &Affine,
        rule: FillRule,
        width: u32,
        height: u32,
        out: &mut Spans,
    ) {
        out.clear();
        let width = width.min(MAX_DIMENSION);
        let height = height.min(MAX_DIMENSION);
        if width == 0 || height == 0 {
            return;
        }

        self.device.clear();
        self.device.extend_transformed(path, transform);
        self.lines.clear();
        if !collect_lines(
            &self.device,
            self.tolerance,
            width as f64,
            height as f64,
            &mut self.lines,
        ) {
            self.lines.clear();
        }
        if self.lines.is_empty() {
            return;
        }
        self.lines.sort_unstable_by(|a, b| a.y0.total_cmp(&b.y0));

        // Bounds of the clipped segments; all inside [0, width] x [0, height].
        let (mut min_x, mut max_x, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY, 0.0_f32);
        for l in &self.lines {
            min_x = min_x.min(l.x0.min(l.x1));
            max_x = max_x.max(l.x0.max(l.x1));
            max_y = max_y.max(l.y1);
        }
        let min_y = self.lines.first().map_or(0.0, |l| l.y0);
        let bx0 = to_index(math::floor(min_x), width);
        let bx1 = to_index(math::floor(max_x), width).max(bx0);
        // Cells bx0..=bx1 take the segments; a segment in cell c also writes cell c + 1.
        let stride = bx1 - bx0 + 2;
        let y_start = to_index(math::floor(min_y), height);
        let y_end = to_index(ceil(max_y), height);

        self.acc.clear();
        self.acc.resize(stride * BAND as usize, 0.0);
        self.active.clear();

        let geometry = Band {
            stride,
            x0: bx0,
            x_end: width as usize,
        };
        out.begin(y_start as u32);
        let mut next = 0;
        let mut band_top = y_start;
        while band_top < y_end {
            let rows = (y_end - band_top).min(BAND as usize);
            let top = band_top as f32;
            let bottom = (band_top + rows) as f32;

            // Segments starting above the band's bottom join; those ending above its top leave.
            while let Some(l) = self.lines.get(next) {
                if l.y0 >= bottom {
                    break;
                }
                self.active.push(next as u32);
                next += 1;
            }
            let lines = &self.lines;
            self.active
                .retain(|&i| lines.get(i as usize).is_some_and(|l| l.y1 > top));

            let mut ranges = [(usize::MAX, 0_usize); BAND as usize];
            for &i in &self.active {
                if let Some(line) = self.lines.get(i as usize) {
                    geometry.accumulate(&mut self.acc, &mut ranges, top, rows, line);
                }
            }
            for (r, range) in ranges.iter().take(rows).enumerate() {
                let row = self
                    .acc
                    .get_mut(r * stride..(r + 1) * stride)
                    .unwrap_or_default();
                geometry.emit_row(row, *range, rule, out);
                out.end_row();
            }
            band_top += rows;
        }
        out.finish();
    }
}

/// `x` rounded up.
fn ceil(x: f32) -> f32 {
    -math::floor(-x)
}

/// A non-negative coordinate as an index, at most `limit`.
fn to_index(x: f32, limit: u32) -> usize {
    // `as` saturates and turns NaN into 0.
    (x.max(0.0) as u32).min(limit) as usize
}

/// Flattens `path` into `lines`, closing open sub-paths and clipping to the surface. False when
/// a point is not finite.
fn collect_lines(
    path: &Path,
    tolerance: f32,
    width: f64,
    height: f64,
    lines: &mut Vec<Line>,
) -> bool {
    let mut ok = true;
    let mut start: Option<Point> = None;
    let mut current = Point::ZERO;
    let mut line = |a: Point, b: Point, ok: &mut bool| {
        if *ok && !push_clipped(a, b, width, height, lines) {
            *ok = false;
        }
    };
    path.flatten(tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            if let Some(s) = start {
                line(current, s, &mut ok);
            }
            start = Some(p);
            current = p;
        }
        // `flatten` yields no curves; were one to come, its chord is the safe reading.
        PathEl::LineTo(p) | PathEl::CubicTo(_, _, p) => {
            if start.is_none() {
                start = Some(current);
            }
            line(current, p, &mut ok);
            current = p;
        }
        PathEl::Close => {
            if let Some(s) = start {
                line(current, s, &mut ok);
                current = s;
            }
        }
    });
    if let Some(s) = start {
        line(current, s, &mut ok);
    }
    ok
}

/// Clips the segment `a`-`b` to `[0, width] x [0, height]` and pushes what is left: parts above
/// or below the surface and right of it are dropped (they change no visible pixel), parts left
/// of it become vertical at `x = 0` (they still add their cover to every pixel of their rows).
/// Done in `f64`, so huge coordinates cannot overflow. False when a point is not finite.
fn push_clipped(a: Point, b: Point, width: f64, height: f64, lines: &mut Vec<Line>) -> bool {
    if !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) {
        return false;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
    let dir = if y0 < y1 {
        1.0
    } else if y0 > y1 {
        core::mem::swap(&mut x0, &mut x1);
        core::mem::swap(&mut y0, &mut y1);
        -1.0
    } else {
        return true; // horizontal: no winding change
    };
    if y1 <= 0.0 || y0 >= height {
        return true;
    }
    let dxdy = (x1 - x0) / (y1 - y0);
    let x_at = |y: f64| x0 + (y - y0) * dxdy;
    let top = y0.max(0.0);
    let bottom = y1.min(height);
    if top >= bottom {
        return true;
    }

    // Where the segment crosses x = 0 and x = width, between top and bottom, in order.
    let mut cuts = [top, bottom, bottom, bottom];
    let mut n = 1;
    if dxdy != 0.0 {
        let mut add = |x: f64| {
            let y = y0 + (x - x0) / dxdy;
            if y > top
                && y < bottom
                && let Some(c) = cuts.get_mut(n)
            {
                *c = y;
                n += 1;
            }
        };
        add(0.0);
        add(width);
    }
    if let Some(s) = cuts.get_mut(1..n) {
        s.sort_unstable_by(f64::total_cmp);
    }
    if let Some(c) = cuts.get_mut(n) {
        *c = bottom;
    }
    let pieces = cuts.get(..=n).unwrap_or(&[]);
    for w in pieces.windows(2) {
        let (ya, yb) = match w {
            [ya, yb] => (*ya, *yb),
            _ => continue,
        };
        if yb <= ya {
            continue;
        }
        let (xa, xb) = (x_at(ya), x_at(yb));
        let mid = 0.5 * (xa + xb);
        let (xa, xb) = if mid >= width {
            continue;
        } else if mid <= 0.0 {
            (0.0, 0.0)
        } else {
            (xa.clamp(0.0, width), xb.clamp(0.0, width))
        };
        let (fya, fyb) = (ya as f32, yb as f32);
        if fya < fyb {
            lines.push(Line {
                x0: xa as f32,
                y0: fya,
                x1: xb as f32,
                y1: fyb,
                dir,
            });
        }
    }
    true
}

/// Where a band's accumulation buffer sits on the surface.
struct Band {
    /// Cells per row.
    stride: usize,
    /// The surface column of cell 0.
    x0: usize,
    /// The surface width.
    x_end: usize,
}

impl Band {
    /// Adds the part of `line` inside the band (`rows` rows from `top`) to `acc`, widening each
    /// touched row's range of written cells in `ranges`.
    fn accumulate(
        &self,
        acc: &mut [f32],
        ranges: &mut [(usize, usize); BAND as usize],
        top: f32,
        rows: usize,
        line: &Line,
    ) {
        let bottom = top + rows as f32;
        let y_top = line.y0.max(top);
        let y_bottom = line.y1.min(bottom);
        if y_top >= y_bottom {
            return;
        }
        let (lo, hi) = (line.x0.min(line.x1), line.x0.max(line.x1));
        let dxdy = (line.x1 - line.x0) / (line.y1 - line.y0);
        let x_at = |y: f32| (line.x0 + (y - line.y0) * dxdy).clamp(lo, hi);

        let first = to_index(y_top - top, BAND);
        let mut y = y_top;
        let mut x = x_at(y);
        for r in first..rows {
            if y >= y_bottom {
                break;
            }
            let y_next = (top + (r + 1) as f32).min(y_bottom);
            let x_next = if y_next >= line.y1 {
                line.x1
            } else {
                x_at(y_next)
            };
            let (Some(row), Some(range)) = (
                acc.get_mut(r * self.stride..(r + 1) * self.stride),
                ranges.get_mut(r),
            ) else {
                break;
            };
            self.add_row(row, range, x, x_next, (y_next - y) * line.dir);
            y = y_next;
            x = x_next;
        }
    }

    /// Adds one row's piece of a segment, from `xa` to `xb` with signed height `dy`.
    fn add_row(&self, row: &mut [f32], range: &mut (usize, usize), xa: f32, xb: f32, dy: f32) {
        let (xl, xr) = if xa <= xb { (xa, xb) } else { (xb, xa) };
        let cl = math::floor(xl);
        let cr = math::floor(xr);
        let mut add = |c: f32, area: f32, cover: f32| {
            let i = (to_index(c, u32::MAX).saturating_sub(self.x0)).min(self.stride - 2);
            if let Some(cell) = row.get_mut(i) {
                *cell += area;
            }
            if let Some(cell) = row.get_mut(i + 1) {
                *cell += cover - area;
            }
            range.0 = range.0.min(i);
            range.1 = range.1.max(i + 1);
        };
        if cl == cr {
            // Inside one column: the cell gets the area to the right of the segment's middle.
            let mid = 0.5 * (xl + xr) - cl;
            add(cl, dy * (1.0 - mid), dy);
            return;
        }
        let dydx = dy / (xr - xl);
        let mut x = xl;
        let mut c = cl;
        while c <= cr {
            let x_next = (c + 1.0).min(xr);
            let part = (x_next - x) * dydx;
            let mid = 0.5 * (x + x_next) - c;
            add(c, part * (1.0 - mid), part);
            x = x_next;
            c += 1.0;
        }
    }

    /// Sums one row's cells into coverage, clears them, and pushes the row's spans.
    fn emit_row(&self, row: &mut [f32], range: (usize, usize), rule: FillRule, out: &mut Spans) {
        let (first, last) = range;
        if first > last {
            return; // no segment touched this row
        }
        let mut sum = 0.0_f32;
        let cells = row.get_mut(first..=last).unwrap_or_default();
        let mut i = 0;
        while let Some(cell) = cells.get_mut(i) {
            let x = self.x0 + first + i;
            if x >= self.x_end {
                break;
            }
            if *cell != 0.0 {
                sum += *cell;
                *cell = 0.0;
                out.push(x as u32, 1, coverage(sum, rule));
                i += 1;
                continue;
            }
            // No segment touched the cells up to the next written one, so the coverage holds:
            // one span for all of them (pushing them one by one merges into the same span, at
            // a call per pixel across a shape's inside).
            let run = first_nonzero(cells.get(i..).unwrap_or_default());
            let len = run.min(self.x_end - x);
            out.push(x as u32, len as u32, coverage(sum, rule));
            i += run;
        }
        // Cells past the surface's right edge still hold what segments left there.
        if let Some(rest) = cells.get_mut(i..) {
            rest.fill(0.0);
        }
        // Stopped at the surface's edge, `x` is past it and nothing more is pushed.
        let x = self.x0 + first + i;
        // Right of the last written cell the winding stays as it is; it is non-zero only when a
        // part of the path right of the surface was dropped.
        if x < self.x_end {
            out.push(x as u32, (self.x_end - x) as u32, coverage(sum, rule));
        }
    }
}

/// The index of the first cell of `cells` that is not zero (−0 counts as zero), or its length.
/// Looked for eight cells at a time, in a loop the compiler vectorizes: the cells between a
/// shape's edges (75 on average over the corpus) are nearly all zero.
#[inline]
fn first_nonzero(cells: &[f32]) -> usize {
    let (chunks, _) = cells.as_chunks::<8>();
    let mut skip = 0;
    for chunk in chunks {
        if chunk.iter().fold(false, |any, &c| any | (c != 0.0)) {
            break;
        }
        skip += 8;
    }
    let rest = cells.get(skip..).unwrap_or_default();
    skip + rest.iter().position(|&c| c != 0.0).unwrap_or(rest.len())
}

/// Accumulated winding to 8-bit coverage.
fn coverage(sum: f32, rule: FillRule) -> u8 {
    let a = if sum < 0.0 { -sum } else { sum };
    let c = match rule {
        FillRule::NonZero => a.min(1.0),
        FillRule::EvenOdd => {
            let m = a - 2.0 * math::floor(a * 0.5);
            if m > 1.0 { 2.0 - m } else { m }
        }
    };
    // `as` saturates, and NaN (impossible here: every input is finite) would give 0.
    (c * 255.0 + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spans::Span;

    /// `emit_row` before runs of empty cells were pushed at once (M6), to check against.
    fn emit_row_reference(
        band: &Band,
        row: &mut [f32],
        range: (usize, usize),
        rule: FillRule,
        out: &mut Spans,
    ) {
        let (first, last) = range;
        if first > last {
            return;
        }
        let mut sum = 0.0_f32;
        let mut x = band.x0 + first;
        for cell in row.iter_mut().take(last + 1).skip(first) {
            sum += *cell;
            *cell = 0.0;
            if x < band.x_end {
                out.push(x as u32, 1, coverage(sum, rule));
            }
            x += 1;
        }
        if x < band.x_end {
            out.push(x as u32, (band.x_end - x) as u32, coverage(sum, rule));
        }
    }

    #[test]
    fn emit_row_equals_the_cell_by_cell_loop() {
        let mut seed = 7_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        for round in 0..2000 {
            // Short rows, and long ones with long runs of empty cells between written ones.
            let stride = 2 + (next() % [40, 300][round % 2]) as usize;
            let density = [4, 40][round % 2];
            let x0 = (next() % 20) as usize;
            // Sometimes the surface ends inside the row, sometimes past it.
            let x_end = x0 + (next() % (stride as u32 + 4)) as usize;
            let band = Band { stride, x0, x_end };
            let mut cells = alloc::vec![0.0_f32; stride];
            for c in cells.iter_mut() {
                if next() % density == 0 {
                    *c = ((next() % 2001) as f32 - 1000.0) / 500.0;
                } else if next() % 50 == 0 {
                    *c = -0.0;
                }
            }
            let a = (next() as usize) % stride;
            let b = a + (next() as usize) % (stride - a);
            let rule = if next() % 2 == 0 {
                FillRule::NonZero
            } else {
                FillRule::EvenOdd
            };
            let (mut r1, mut r2) = (cells.clone(), cells);
            let (mut s1, mut s2) = (Spans::new(), Spans::new());
            s1.begin(0);
            s2.begin(0);
            band.emit_row(&mut r1, (a, b), rule, &mut s1);
            emit_row_reference(&band, &mut r2, (a, b), rule, &mut s2);
            s1.end_row();
            s2.end_row();
            assert_eq!(
                s1.row(0),
                s2.row(0),
                "stride {stride} x0 {x0} x_end {x_end} {a}..={b}"
            );
            // Both leave the row cleared for the next band.
            assert!(
                r1.iter()
                    .zip(&r2)
                    .all(|(p, q)| *p == 0.0 && *q == 0.0 || p == q)
            );
            assert!(r1.get(a..=b).unwrap().iter().all(|&c| c == 0.0));
        }
    }

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn polygon(points: &[(f32, f32)]) -> Path {
        let mut path = Path::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 {
                path.move_to(p(x, y));
            } else {
                path.line_to(p(x, y));
            }
        }
        path.close();
        path
    }

    fn fill(path: &Path, rule: FillRule, w: u32, h: u32) -> Spans {
        let mut r = Rasterizer::new();
        let mut out = Spans::new();
        r.fill(path, &Affine::IDENTITY, rule, w, h, &mut out);
        out
    }

    #[test]
    fn pixel_aligned_square_is_one_full_span_per_row() {
        let s = fill(
            &polygon(&[(2.0, 1.0), (6.0, 1.0), (6.0, 4.0), (2.0, 4.0)]),
            FillRule::NonZero,
            10,
            10,
        );
        assert_eq!((s.y_start(), s.y_end()), (1, 4));
        for (_, row) in s.rows() {
            assert_eq!(
                row,
                &[Span {
                    x: 2,
                    len: 4,
                    coverage: 255
                }]
            );
        }
    }

    #[test]
    fn half_pixel_edges_give_half_coverage() {
        let s = fill(
            &polygon(&[(1.5, 0.0), (3.5, 0.0), (3.5, 1.0), (1.5, 1.0)]),
            FillRule::NonZero,
            5,
            1,
        );
        assert_eq!(
            s.row(0),
            &[
                Span {
                    x: 1,
                    len: 1,
                    coverage: 128
                },
                Span {
                    x: 2,
                    len: 1,
                    coverage: 255
                },
                Span {
                    x: 3,
                    len: 1,
                    coverage: 128
                },
            ]
        );
    }

    #[test]
    fn direction_does_not_matter() {
        let cw = fill(
            &polygon(&[(1.2, 1.7), (8.3, 2.1), (5.0, 9.4)]),
            FillRule::NonZero,
            10,
            10,
        );
        let ccw = fill(
            &polygon(&[(1.2, 1.7), (5.0, 9.4), (8.3, 2.1)]),
            FillRule::NonZero,
            10,
            10,
        );
        assert_eq!(
            cw.rows().collect::<Vec<_>>(),
            ccw.rows().collect::<Vec<_>>()
        );
    }

    #[test]
    fn shape_past_every_edge_covers_the_surface() {
        let s = fill(
            &polygon(&[(-5.0, -5.0), (20.0, -5.0), (20.0, 20.0), (-5.0, 20.0)]),
            FillRule::NonZero,
            7,
            3,
        );
        assert_eq!((s.y_start(), s.y_end()), (0, 3));
        for (_, row) in s.rows() {
            assert_eq!(
                row,
                &[Span {
                    x: 0,
                    len: 7,
                    coverage: 255
                }]
            );
        }
    }

    #[test]
    fn overlap_is_clamped_for_non_zero_and_a_hole_for_even_odd() {
        // Two squares in the same direction, the second inside the first.
        let mut path = polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)]);
        path.move_to(p(2.0, 2.0));
        path.line_to(p(6.0, 2.0));
        path.line_to(p(6.0, 6.0));
        path.line_to(p(2.0, 6.0));
        path.close();
        let nz = fill(&path, FillRule::NonZero, 8, 8);
        assert_eq!(
            nz.row(4),
            &[Span {
                x: 0,
                len: 8,
                coverage: 255
            }]
        );
        let eo = fill(&path, FillRule::EvenOdd, 8, 8);
        assert_eq!(
            eo.row(4),
            &[
                Span {
                    x: 0,
                    len: 2,
                    coverage: 255
                },
                Span {
                    x: 6,
                    len: 2,
                    coverage: 255
                },
            ]
        );
    }

    #[test]
    fn open_sub_paths_are_closed() {
        let mut open = Path::new();
        open.move_to(p(1.0, 1.0));
        open.line_to(p(5.0, 1.0));
        open.line_to(p(5.0, 5.0));
        open.line_to(p(1.0, 5.0));
        let closed = polygon(&[(1.0, 1.0), (5.0, 1.0), (5.0, 5.0), (1.0, 5.0)]);
        let a = fill(&open, FillRule::NonZero, 8, 8);
        let b = fill(&closed, FillRule::NonZero, 8, 8);
        assert_eq!(a.rows().collect::<Vec<_>>(), b.rows().collect::<Vec<_>>());
    }

    #[test]
    fn non_finite_points_cover_nothing() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let s = fill(
                &polygon(&[(1.0, 1.0), (bad, 1.0), (5.0, 5.0)]),
                FillRule::NonZero,
                8,
                8,
            );
            assert!(s.is_empty());
        }
        // A transform that overflows to infinity counts too.
        let mut r = Rasterizer::new();
        let mut out = Spans::new();
        r.fill(
            &polygon(&[(1.0, 1.0), (5.0, 1.0), (5.0, 5.0)]),
            &Affine::scale(f32::MAX, f32::MAX),
            FillRule::NonZero,
            8,
            8,
            &mut out,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn huge_finite_coordinates_are_clipped_without_overflow() {
        let big = f32::MAX;
        let s = fill(
            &polygon(&[(-big, -big), (big, -big), (big, big), (-big, big)]),
            FillRule::NonZero,
            4,
            4,
        );
        for (_, row) in s.rows() {
            assert_eq!(
                row,
                &[Span {
                    x: 0,
                    len: 4,
                    coverage: 255
                }]
            );
        }
        assert_eq!(s.rows().count(), 4);
    }

    #[test]
    fn empty_and_degenerate_inputs_cover_nothing() {
        assert!(fill(&Path::new(), FillRule::NonZero, 8, 8).is_empty());
        assert!(fill(&polygon(&[(1.0, 1.0), (5.0, 1.0)]), FillRule::NonZero, 8, 8).is_empty());
        let square = polygon(&[(1.0, 1.0), (5.0, 1.0), (5.0, 5.0), (1.0, 5.0)]);
        assert!(fill(&square, FillRule::NonZero, 0, 8).is_empty());
        assert!(fill(&square, FillRule::NonZero, 8, 0).is_empty());
        // Entirely outside, on each side.
        for (dx, dy) in [(-20.0, 0.0), (20.0, 0.0), (0.0, -20.0), (0.0, 20.0)] {
            let mut moved = Path::new();
            moved.extend_transformed(&square, &Affine::translate(dx, dy));
            assert!(
                fill(&moved, FillRule::NonZero, 8, 8).is_empty(),
                "{dx} {dy}"
            );
        }
    }

    #[test]
    fn buffers_are_reused_between_fills() {
        let mut r = Rasterizer::new();
        let mut out = Spans::new();
        let big = polygon(&[(0.5, 0.5), (60.0, 3.0), (30.0, 62.0)]);
        let small = polygon(&[(1.0, 1.0), (3.0, 1.0), (3.0, 3.0)]);
        r.fill(&big, &Affine::IDENTITY, FillRule::NonZero, 64, 64, &mut out);
        let fresh = fill(&small, FillRule::NonZero, 64, 64);
        r.fill(
            &small,
            &Affine::IDENTITY,
            FillRule::NonZero,
            64,
            64,
            &mut out,
        );
        assert_eq!(
            out.rows().collect::<Vec<_>>(),
            fresh.rows().collect::<Vec<_>>()
        );
    }
}
