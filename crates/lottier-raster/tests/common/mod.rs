//! The exact coverage reference (planning.md D17) and helpers to compare the rasterizer with it.
//!
//! Each pixel row is cut into strips at every event inside it: segment ends and crossings of
//! two segments. Inside a strip the order of the segments along x does not change and each
//! one's x is linear in y, so the region inside the fill is a set of trapezoids, and the area
//! of each trapezoid inside each pixel column is integrated in closed form, in `f64`. Nothing
//! is sampled: the result is exact up to `f64` rounding.
//!
//! The polygon is the one the rasterizer sees: the same path, transformed by `lottier_geom` in
//! `f32` and flattened by `Path::flatten` with the same tolerance, open sub-paths closed. What
//! is compared is the rasterizer, not the flattening (tested in `lottier-geom`).

// Test helpers may panic and index: a panic is how a test fails.
#![allow(
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used,
    dead_code
)]

use lottier_geom::{Affine, Path, PathEl, Point};
use lottier_raster::{FillRule, Rasterizer, Spans};

#[derive(Clone, Copy, Debug)]
struct Edge {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    dir: i32,
}

impl Edge {
    fn x_at(&self, y: f64) -> f64 {
        if self.y1 == self.y0 {
            return self.x0;
        }
        self.x0 + (y - self.y0) * (self.x1 - self.x0) / (self.y1 - self.y0)
    }
}

/// The flattened, closed polygon of `path` under `transform`, as the rasterizer sees it.
fn edges(path: &Path, transform: &Affine, tolerance: f32) -> Vec<Edge> {
    let mut device = Path::new();
    device.extend_transformed(path, transform);
    let mut out = Vec::new();
    let mut push = |a: Point, b: Point| {
        let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
        if ay < by {
            out.push(Edge {
                x0: ax,
                y0: ay,
                x1: bx,
                y1: by,
                dir: 1,
            });
        } else if ay > by {
            out.push(Edge {
                x0: bx,
                y0: by,
                x1: ax,
                y1: ay,
                dir: -1,
            });
        }
    };
    let mut start: Option<Point> = None;
    let mut current = Point::ZERO;
    device.flatten(tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            if let Some(s) = start {
                push(current, s);
            }
            start = Some(p);
            current = p;
        }
        PathEl::LineTo(p) | PathEl::CubicTo(_, _, p) => {
            if start.is_none() {
                start = Some(current);
            }
            push(current, p);
            current = p;
        }
        PathEl::Close => {
            if let Some(s) = start {
                push(current, s);
                current = s;
            }
        }
    });
    if let Some(s) = start {
        push(current, s);
    }
    out
}

/// `∫ clamp(t, lo, lo + 1) dt` from 0 to `t`, as a function of `t`.
fn clamp_antiderivative(t: f64, lo: f64) -> f64 {
    let hi = lo + 1.0;
    if t <= lo {
        lo * t
    } else if t <= hi {
        lo * lo + 0.5 * (t * t - lo * lo)
    } else {
        lo * lo + 0.5 * (hi * hi - lo * lo) + hi * (t - hi)
    }
}

/// `∫ clamp(x(y), c, c + 1) dy` over a strip of height `dy` where x goes linearly from `xa`
/// to `xb`.
fn clamped_integral(xa: f64, xb: f64, c: f64, dy: f64) -> f64 {
    if (xb - xa).abs() < 1e-12 {
        let x = 0.5 * (xa + xb);
        return dy * x.clamp(c, c + 1.0);
    }
    dy * (clamp_antiderivative(xb, c) - clamp_antiderivative(xa, c)) / (xb - xa)
}

/// Exact coverage of every pixel of a `width` x `height` surface.
pub struct Exact {
    pub width: usize,
    pub height: usize,
    /// Coverage in [0, 1], row-major.
    pub coverage: Vec<f64>,
    /// Pixels where the winding takes a value other than 0 and one sign of 1 (somewhere |w| >= 2,
    /// or both +1 and -1): where accumulating signed area is not exact (D17).
    pub overlap: Vec<bool>,
}

impl Exact {
    pub fn new(
        path: &Path,
        transform: &Affine,
        tolerance: f32,
        rule: FillRule,
        width: usize,
        height: usize,
    ) -> Self {
        let edges = edges(path, transform, tolerance);
        let mut coverage = vec![0.0; width * height];
        let mut overlap = vec![false; width * height];
        // Per pixel of the row: lowest and highest winding seen over a positive area.
        let mut w_min = vec![0_i32; width];
        let mut w_max = vec![0_i32; width];
        let inside = |w: i32| match rule {
            FillRule::NonZero => w != 0,
            FillRule::EvenOdd => w % 2 != 0,
        };
        let mut events = Vec::new();
        let mut crossings: Vec<(f64, usize)> = Vec::new();
        for row in 0..height {
            let (top, bottom) = (row as f64, row as f64 + 1.0);
            let active: Vec<&Edge> = edges
                .iter()
                .filter(|e| e.y0 < bottom && e.y1 > top)
                .collect();
            if active.is_empty() {
                continue;
            }
            w_min.fill(0);
            w_max.fill(0);
            events.clear();
            events.extend([top, bottom]);
            for (i, a) in active.iter().enumerate() {
                for y in [a.y0, a.y1] {
                    if y > top && y < bottom {
                        events.push(y);
                    }
                }
                for b in &active[i + 1..] {
                    // Where a and b cross, if inside both and inside the row.
                    let (y_lo, y_hi) = (a.y0.max(b.y0).max(top), a.y1.min(b.y1).min(bottom));
                    if y_lo >= y_hi {
                        continue;
                    }
                    let d_lo = a.x_at(y_lo) - b.x_at(y_lo);
                    let d_hi = a.x_at(y_hi) - b.x_at(y_hi);
                    if (d_lo < 0.0 && d_hi > 0.0) || (d_lo > 0.0 && d_hi < 0.0) {
                        events.push(y_lo + (y_hi - y_lo) * d_lo / (d_lo - d_hi));
                    }
                }
            }
            events.sort_by(f64::total_cmp);
            events.dedup();

            for strip in events.windows(2) {
                let (ya, yb) = (strip[0], strip[1]);
                let dy = yb - ya;
                if dy <= 0.0 {
                    continue;
                }
                let ym = 0.5 * (ya + yb);
                crossings.clear();
                for (i, e) in active.iter().enumerate() {
                    if e.y0 <= ym && ym < e.y1 {
                        crossings.push((e.x_at(ym), i));
                    }
                }
                crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut w = 0;
                for k in 0..crossings.len() {
                    w += active[crossings[k].1].dir;
                    let Some(&(_, next)) = crossings.get(k + 1) else {
                        break;
                    };
                    if w == 0 {
                        continue;
                    }
                    // The region between crossing k and k + 1 has winding w.
                    let (l, r) = (active[crossings[k].1], active[next]);
                    let (la, lb, ra, rb) = (l.x_at(ya), l.x_at(yb), r.x_at(ya), r.x_at(yb));
                    let c0 = la.min(lb).floor().max(0.0) as usize;
                    let c1 = (ra.max(rb).floor().max(0.0) as usize).min(width.saturating_sub(1));
                    if ra.max(rb) < 0.0 || la.min(lb) >= width as f64 {
                        continue;
                    }
                    for c in c0..=c1 {
                        let cf = c as f64;
                        let area =
                            clamped_integral(ra, rb, cf, dy) - clamped_integral(la, lb, cf, dy);
                        if area <= 1e-12 {
                            continue;
                        }
                        w_min[c] = w_min[c].min(w);
                        w_max[c] = w_max[c].max(w);
                        if inside(w) {
                            coverage[row * width + c] += area;
                        }
                    }
                }
            }
            for c in 0..width {
                let (lo, hi) = (w_min[c], w_max[c]);
                overlap[row * width + c] = hi >= 2 || lo <= -2 || (hi >= 1 && lo <= -1);
            }
        }
        for c in &mut coverage {
            *c = c.clamp(0.0, 1.0);
        }
        Self {
            width,
            height,
            coverage,
            overlap,
        }
    }
}

/// The rasterizer's spans as a dense row-major coverage image, checking every span invariant
/// on the way: inside the surface, sorted, not overlapping, non-zero coverage, adjacent spans
/// with equal coverage merged.
pub fn dense(spans: &Spans, width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0_u8; width * height];
    if spans.is_empty() {
        assert_eq!(spans.y_start(), spans.y_end());
        return out;
    }
    assert!(spans.y_end() as usize <= height, "rows past the surface");
    for (y, row) in spans.rows() {
        let mut end = 0_u32;
        let mut previous: Option<lottier_raster::Span> = None;
        for s in row {
            assert!(s.len > 0 && s.coverage > 0, "empty span {s:?} on row {y}");
            assert!(s.x >= end, "unsorted or overlapping span {s:?} on row {y}");
            assert!(
                (s.x + s.len) as usize <= width,
                "span {s:?} past the surface on row {y}"
            );
            if let Some(p) = previous {
                assert!(
                    !(p.coverage == s.coverage && p.x + p.len == s.x),
                    "unmerged spans {p:?} {s:?} on row {y}"
                );
            }
            for x in s.x..s.x + s.len {
                out[y as usize * width + x as usize] = s.coverage;
            }
            end = s.x + s.len;
            previous = Some(*s);
        }
    }
    out
}

/// How the rasterizer's coverage compares with the exact reference.
#[derive(Debug, Default)]
pub struct Comparison {
    /// Largest difference, in 1/255 steps, over pixels without overlap.
    pub max_plain: u32,
    /// Largest difference, in 1/255 steps, over pixels with overlap (D17).
    pub max_overlap: u32,
    /// Pixels with overlap.
    pub overlap_pixels: usize,
    /// Total coverage, in pixels: ours and exact.
    pub area_ours: f64,
    pub area_exact: f64,
}

impl Comparison {
    /// `(ours - exact) / exact` for the total coverage.
    pub fn area_error(&self) -> f64 {
        if self.area_exact == 0.0 {
            return self.area_ours;
        }
        (self.area_ours - self.area_exact) / self.area_exact
    }
}

/// Fills `path` with the rasterizer and with the exact reference and compares them.
pub fn compare(
    path: &Path,
    transform: &Affine,
    tolerance: f32,
    rule: FillRule,
    width: usize,
    height: usize,
) -> Comparison {
    let mut spans = Spans::new();
    let mut raster = Rasterizer::new();
    raster.set_tolerance(tolerance);
    raster.fill(
        path,
        transform,
        rule,
        width as u32,
        height as u32,
        &mut spans,
    );
    let ours = dense(&spans, width, height);
    let exact = Exact::new(path, transform, tolerance, rule, width, height);
    let mut c = Comparison::default();
    for i in 0..width * height {
        let e = exact.coverage[i];
        let diff = (ours[i] as i32 - (e * 255.0).round() as i32).unsigned_abs();
        if exact.overlap[i] {
            c.overlap_pixels += 1;
            c.max_overlap = c.max_overlap.max(diff);
        } else {
            c.max_plain = c.max_plain.max(diff);
        }
        c.area_ours += ours[i] as f64 / 255.0;
        c.area_exact += e;
    }
    c
}

pub fn p(x: f32, y: f32) -> Point {
    Point::new(x, y)
}

/// A closed polygon.
pub fn polygon(points: &[(f32, f32)]) -> Path {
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
