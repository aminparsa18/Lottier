//! Rounding the corners of a path (Lottie's round corners modifier, `rd`).

use alloc::vec::Vec;

use crate::{Affine, BezierVertex, LOTTIE_KAPPA, Path, PathEl, Point};

/// Rounds the corners of paths, keeping its buffers between calls.
///
/// A vertex is a corner when both segments around it are straight: lines, or cubics whose
/// handles lie on the line between their ends (the spec's rule; lottie-web instead asks for the
/// vertex's own two tangents to be zero). A corner is replaced by two vertices, one on each
/// segment at `radius` from it but at most half the segment's length away (lottie-web's
/// `RoundCornersModifier`), joined by a cubic whose handles point back at the old corner and
/// are [`LOTTIE_KAPPA`] times the distance to it. The first and last vertices of an open
/// sub-path stay as they are.
///
/// The vertices are read back from the path as [`Path::push_bezier`] writes them: a closed
/// sub-path whose last element is a cubic ending at its start has a curved closing segment;
/// otherwise the close is a straight closing segment, so a line back to the start is a vertex
/// of its own there.
#[derive(Clone, Debug, Default)]
pub struct CornerRounder {
    /// The current sub-path's vertices, with absolute handles.
    nodes: Vec<Node>,
    /// The rounded sub-path's vertices.
    rounded: Vec<BezierVertex>,
}

/// A vertex with its handles in absolute coordinates; a handle at the point means none.
#[derive(Clone, Copy, Debug)]
struct Node {
    p: Point,
    cin: Point,
    cout: Point,
}

impl Node {
    fn at(p: Point) -> Self {
        Self { p, cin: p, cout: p }
    }
}

impl CornerRounder {
    /// A rounder with no buffers yet.
    pub const fn new() -> Self {
        Self {
            nodes: Vec::new(),
            rounded: Vec::new(),
        }
    }

    /// Appends `path` with its corners rounded by `radius` to `out`. A radius that is not a
    /// positive number appends the path unchanged.
    pub fn round(&mut self, path: &Path, radius: f32, out: &mut Path) {
        // `!(radius > 0.0)` would also catch NaN, but clippy wants it spelled out.
        if radius.is_nan() || radius <= 0.0 {
            out.extend_transformed(path, &Affine::IDENTITY);
            return;
        }
        self.nodes.clear();
        let mut last_cubic = false;
        for el in path.elements() {
            match el {
                PathEl::MoveTo(p) => {
                    self.flush(radius, false, out);
                    self.nodes.push(Node::at(p));
                    last_cubic = false;
                }
                PathEl::LineTo(q) => {
                    self.nodes.push(Node::at(q));
                    last_cubic = false;
                }
                PathEl::CubicTo(c1, c2, q) => {
                    if let Some(last) = self.nodes.last_mut() {
                        last.cout = c1;
                    }
                    self.nodes.push(Node {
                        p: q,
                        cin: c2,
                        cout: q,
                    });
                    last_cubic = true;
                }
                PathEl::Close => {
                    // A curved closing segment: its end is the first vertex again.
                    let ends_at_start = match (self.nodes.first(), self.nodes.last()) {
                        (Some(first), Some(last)) => self.nodes.len() > 1 && first.p == last.p,
                        _ => false,
                    };
                    if last_cubic
                        && ends_at_start
                        && let Some(last) = self.nodes.pop()
                        && let Some(first) = self.nodes.first_mut()
                    {
                        first.cin = last.cin;
                    }
                    self.flush(radius, true, out);
                    last_cubic = false;
                }
            }
        }
        self.flush(radius, false, out);
    }

    /// Rounds the collected sub-path into `out` and starts a new one.
    fn flush(&mut self, radius: f32, closed: bool, out: &mut Path) {
        let nodes = &self.nodes;
        let n = nodes.len();
        if n == 0 {
            return;
        }
        self.rounded.clear();
        for (i, v) in nodes.iter().enumerate() {
            let prev = if i == 0 { n - 1 } else { i - 1 };
            let next = if i + 1 == n { 0 } else { i + 1 };
            let end = !closed && (i == 0 || i + 1 == n);
            let corner = !end
                && n > 1
                && nodes
                    .get(prev)
                    .zip(nodes.get(next))
                    .is_some_and(|(a, b)| straight(a, v) && straight(v, b));
            let (Some(a), Some(b)) = (nodes.get(prev), nodes.get(next)) else {
                continue;
            };
            if !corner {
                self.rounded.push(vertex(v.p, v.cin, v.cout));
                continue;
            }
            // Towards the previous vertex, then towards the next.
            let before = toward(v.p, a.p, radius);
            let after = toward(v.p, b.p, radius);
            let k = LOTTIE_KAPPA;
            self.rounded
                .push(vertex(before, before, before + (v.p - before) * k));
            self.rounded
                .push(vertex(after, after + (v.p - after) * k, after));
        }
        out.push_bezier(closed, self.rounded.iter().copied());
        self.nodes.clear();
    }
}

/// The point on the line from `v` towards `to` at `radius` from `v`, but at most half way.
fn toward(v: Point, to: Point, radius: f32) -> Point {
    let d = v.distance(to);
    if d > 0.0 {
        v + (to - v) * (radius.min(d / 2.0) / d)
    } else {
        v
    }
}

/// Whether the segment from `u` to `w` is straight: its handles lie on the line between its
/// ends, within a small tolerance (relative to its length). A segment of no length is straight
/// only without handles.
fn straight(u: &Node, w: &Node) -> bool {
    let d = w.p - u.p;
    let len = d.length();
    let on_line = |c: Point, from: Point| {
        let off = c - from;
        if len > 0.0 {
            (d.cross(off) / len).abs() <= 1e-4 * len + 1e-5
        } else {
            off.length() <= 1e-5
        }
    };
    on_line(u.cout, u.p) && on_line(w.cin, w.p)
}

fn vertex(p: Point, cin: Point, cout: Point) -> BezierVertex {
    BezierVertex {
        point: p,
        in_tangent: cin - p,
        out_tangent: cout - p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn els(path: &Path) -> Vec<PathEl> {
        path.elements().collect()
    }

    fn round(path: &Path, r: f32) -> Vec<PathEl> {
        let mut out = Path::new();
        CornerRounder::new().round(path, r, &mut out);
        els(&out)
    }

    fn polygon(points: &[Point], closed: bool) -> Path {
        let mut path = Path::new();
        path.push_bezier(
            closed,
            points.iter().map(|&point| BezierVertex {
                point,
                ..BezierVertex::default()
            }),
        );
        path
    }

    #[track_caller]
    fn assert_close(got: &[PathEl], want: &[PathEl]) {
        let near = |a: Point, b: Point| a.distance(b) < 1e-4;
        let same = got.len() == want.len()
            && got.iter().zip(want).all(|(g, w)| match (g, w) {
                (PathEl::MoveTo(a), PathEl::MoveTo(b)) | (PathEl::LineTo(a), PathEl::LineTo(b)) => {
                    near(*a, *b)
                }
                (PathEl::CubicTo(a1, a2, a3), PathEl::CubicTo(b1, b2, b3)) => {
                    near(*a1, *b1) && near(*a2, *b2) && near(*a3, *b3)
                }
                (PathEl::Close, PathEl::Close) => true,
                _ => false,
            });
        assert!(same, "got {got:?}\nwant {want:?}");
    }

    const K: f32 = LOTTIE_KAPPA;

    #[test]
    fn a_square_gets_four_arcs() {
        // A 100 square from (0, 0), radius 10. Each corner becomes the point 10 before it and
        // the point 10 after it, joined by a cubic whose handles reach K·10 towards the corner.
        // The path starts at the first corner's point on its incoming (closing) side.
        let sq = polygon(
            &[p(0.0, 0.0), p(100.0, 0.0), p(100.0, 100.0), p(0.0, 100.0)],
            true,
        );
        let h = 10.0 * K;
        assert_close(
            &round(&sq, 10.0),
            &[
                PathEl::MoveTo(p(0.0, 10.0)),
                PathEl::CubicTo(p(0.0, 10.0 - h), p(10.0 - h, 0.0), p(10.0, 0.0)),
                PathEl::LineTo(p(90.0, 0.0)),
                PathEl::CubicTo(p(90.0 + h, 0.0), p(100.0, 10.0 - h), p(100.0, 10.0)),
                PathEl::LineTo(p(100.0, 90.0)),
                PathEl::CubicTo(p(100.0, 90.0 + h), p(90.0 + h, 100.0), p(90.0, 100.0)),
                PathEl::LineTo(p(10.0, 100.0)),
                PathEl::CubicTo(p(10.0 - h, 100.0), p(0.0, 90.0 + h), p(0.0, 90.0)),
                PathEl::Close,
            ],
        );
    }

    #[test]
    fn short_segments_are_cut_at_their_middle() {
        // A 20 x 100 rectangle with radius 30: along the short sides the cut stops at 10 (half
        // of 20), along the long ones at 30.
        let r = polygon(
            &[p(0.0, 0.0), p(20.0, 0.0), p(20.0, 100.0), p(0.0, 100.0)],
            true,
        );
        let got = round(&r, 30.0);
        let (PathEl::MoveTo(start), PathEl::CubicTo(_, _, end), PathEl::LineTo(next)) =
            (got[0], got[1], got[2])
        else {
            panic!("{got:?}")
        };
        assert!(start.distance(p(0.0, 30.0)) < 1e-4, "{got:?}");
        assert!(end.distance(p(10.0, 0.0)) < 1e-4, "{got:?}");
        // The two cuts on the top side meet: a line of no length between them.
        assert!(next.distance(p(10.0, 0.0)) < 1e-4, "{got:?}");
    }

    #[test]
    fn open_ends_stay_and_curves_are_not_corners() {
        // An open zig-zag: only the middle vertex is rounded.
        let z = polygon(&[p(0.0, 0.0), p(50.0, 50.0), p(100.0, 0.0)], false);
        let got = round(&z, 10.0);
        assert_eq!(got.first(), Some(&PathEl::MoveTo(p(0.0, 0.0))));
        assert_eq!(
            got.last()
                .map(|e| matches!(e, PathEl::LineTo(q) if *q == p(100.0, 0.0))),
            Some(true)
        );
        assert_eq!(got.len(), 4); // move, line, arc, line

        // A vertex between a curve and a line is kept as it is.
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.cubic_to(p(30.0, -20.0), p(60.0, 20.0), p(100.0, 0.0));
        path.line_to(p(100.0, 100.0));
        path.line_to(p(0.0, 100.0));
        path.close();
        let got = round(&path, 10.0);
        // The vertex at (100, 0) sits between the curve and a line: unchanged. The two lower
        // corners are rounded; the start, between the closing line and the curve, is not.
        assert_eq!(got[0], PathEl::MoveTo(p(0.0, 0.0)));
        assert_eq!(
            got[1],
            PathEl::CubicTo(p(30.0, -20.0), p(60.0, 20.0), p(100.0, 0.0))
        );
        assert_eq!(got.len(), 2 + 2 * 2 + 1); // move, curve, (line, arc) x 2, close
    }

    #[test]
    fn handles_on_the_line_count_as_straight() {
        // A triangle written with handles along its sides (as a trim or an exporter may
        // write them): still rounded, as the spec reads it.
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.cubic_to(p(30.0, 0.0), p(70.0, 0.0), p(100.0, 0.0));
        path.line_to(p(50.0, 80.0));
        path.close();
        let plain = polygon(&[p(0.0, 0.0), p(100.0, 0.0), p(50.0, 80.0)], true);
        let (a, b) = (round(&path, 8.0), round(&plain, 8.0));
        // Same corners: every move, line end and arc end agrees.
        let ends = |els: &[PathEl]| -> Vec<Point> {
            els.iter()
                .filter_map(|e| match e {
                    PathEl::MoveTo(q) | PathEl::LineTo(q) | PathEl::CubicTo(_, _, q) => Some(*q),
                    PathEl::Close => None,
                })
                .collect()
        };
        assert_eq!(ends(&a).len(), ends(&b).len());
        for (x, y) in ends(&a).iter().zip(ends(&b)) {
            assert!(x.distance(y) < 1e-4, "{a:?}\n{b:?}");
        }
    }

    #[test]
    fn a_curved_closing_segment_is_not_a_vertex() {
        // A closed path whose closing segment is curved: three vertices, not four. The vertex
        // at the start sits between that curve and a line, so it is not a corner.
        let mut path = Path::new();
        path.push_bezier(
            true,
            [
                BezierVertex {
                    point: p(0.0, 0.0),
                    in_tangent: p(-20.0, 20.0),
                    out_tangent: p(0.0, 0.0),
                },
                BezierVertex {
                    point: p(100.0, 0.0),
                    ..BezierVertex::default()
                },
                BezierVertex {
                    point: p(100.0, 100.0),
                    ..BezierVertex::default()
                },
            ],
        );
        let got = round(&path, 10.0);
        // Only (100, 0) is a corner: (100, 100) sits next to the curve too.
        assert_eq!(got[0], PathEl::MoveTo(p(0.0, 0.0)));
        assert_eq!(got[1], PathEl::LineTo(p(90.0, 0.0)));
        assert!(matches!(got[2], PathEl::CubicTo(_, _, q) if q == p(100.0, 10.0)));
        assert_eq!(got[3], PathEl::LineTo(p(100.0, 100.0)));
        assert!(matches!(got[4], PathEl::CubicTo(_, _, q) if q == p(0.0, 0.0)));
        assert_eq!(got[5], PathEl::Close);
    }

    #[test]
    fn zero_and_odd_radii_leave_the_path() {
        let sq = polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)], true);
        for r in [0.0, -5.0, f32::NAN] {
            assert_eq!(round(&sq, r), els(&sq));
        }
        assert!(round(&Path::new(), 3.0).is_empty());
    }

    #[test]
    fn buffers_are_kept() {
        let sq = polygon(
            &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)],
            true,
        );
        let mut r = CornerRounder::new();
        let mut out = Path::new();
        r.round(&sq, 2.0, &mut out);
        let caps = (r.nodes.capacity(), r.rounded.capacity());
        out.clear();
        r.round(&sq, 2.0, &mut out);
        assert_eq!((r.nodes.capacity(), r.rounded.capacity()), caps);
    }
}
