//! Paths for Lottie's parametric shapes: rectangle, ellipse, star and polygon.
//!
//! Point placement, start points, tangents and directions follow lottie-web
//! (`player/js/utils/shapes/ShapeProperty.js`), since trim paths and dashes depend on where a
//! path starts and which way it runs.

use crate::{BezierVertex, Path, Point, math};

/// lottie-web's bezier handle length for a quarter circle, as a fraction of the radius
/// (`roundCorner` in its `common.js`). The usual value is 0.5523; lottie-web uses 0.5519.
pub const LOTTIE_KAPPA: f32 = 0.5519;

/// Which way a shape's path runs, as seen on screen (y down).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// Clockwise.
    #[default]
    Clockwise,
    /// Counter-clockwise.
    CounterClockwise,
}

/// Star or polygon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PolystarKind {
    /// Alternating outer and inner points.
    #[default]
    Star,
    /// Outer points only.
    Polygon,
}

/// The parameters of a Lottie star or polygon (`sr`), as [`Path::push_polystar`] takes them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Polystar {
    /// Star or polygon (`sy`).
    pub kind: PolystarKind,
    /// Centre (`p`).
    pub center: Point,
    /// Number of points (`pt`, rounded down). Callers bound it (`LoadOptions` limit).
    pub points: u32,
    /// Radius of the outer points (`or`).
    pub outer_radius: f32,
    /// Roundness of the outer points, in percent (`os`).
    pub outer_roundness: f32,
    /// Radius of the inner points (`ir`); stars only.
    pub inner_radius: f32,
    /// Roundness of the inner points, in percent (`is`); stars only.
    pub inner_roundness: f32,
    /// Rotation in degrees, clockwise (`r`). At 0 the first point is straight up.
    pub rotation: f32,
    /// Which way the points are visited (`d`).
    pub direction: Direction,
}

fn vertex(point: Point, in_abs: Point, out_abs: Point) -> BezierVertex {
    BezierVertex {
        point,
        in_tangent: in_abs - point,
        out_tangent: out_abs - point,
    }
}

impl Path {
    /// Appends a Lottie rectangle (`rc`) as a closed sub-path.
    ///
    /// `size` is the full width and height; `roundness` is the corner radius (`r`), limited to
    /// half the width and half the height. As in lottie-web, the path starts on the right edge
    /// at the end of the top-right corner, and runs down the right edge when clockwise, along
    /// the top edge when counter-clockwise. A rectangle without rounding has four vertices,
    /// a rounded one eight.
    pub fn push_rect(&mut self, center: Point, size: Point, roundness: f32, direction: Direction) {
        let (hw, hh) = (size.x / 2.0, size.y / 2.0);
        let round = hw.min(hh).min(roundness);
        // Distance from the edge to the corner's handle ends.
        let c = round * (1.0 - LOTTIE_KAPPA);
        let (l, r) = (center.x - hw, center.x + hw);
        let (t, b) = (center.y - hh, center.y + hh);
        let pt = Point::new;
        // (vertex, in, out), absolute, in lottie-web's order.
        let rounded_cw = [
            (pt(r, t + round), pt(r, t + c), pt(r, t + round)),
            (pt(r, b - round), pt(r, b - round), pt(r, b - c)),
            (pt(r - round, b), pt(r - c, b), pt(r - round, b)),
            (pt(l + round, b), pt(l + round, b), pt(l + c, b)),
            (pt(l, b - round), pt(l, b - c), pt(l, b - round)),
            (pt(l, t + round), pt(l, t + round), pt(l, t + c)),
            (pt(l + round, t), pt(l + c, t), pt(l + round, t)),
            (pt(r - round, t), pt(r - round, t), pt(r - c, t)),
        ];
        let rounded_ccw = [
            (pt(r, t + round), pt(r, t + round), pt(r, t + c)),
            (pt(r - round, t), pt(r - c, t), pt(r - round, t)),
            (pt(l + round, t), pt(l + round, t), pt(l + c, t)),
            (pt(l, t + round), pt(l, t + c), pt(l, t + round)),
            (pt(l, b - round), pt(l, b - round), pt(l, b - c)),
            (pt(l + round, b), pt(l + c, b), pt(l + round, b)),
            (pt(r - round, b), pt(r - round, b), pt(r - c, b)),
            (pt(r, b - round), pt(r, b - c), pt(r, b - round)),
        ];
        let sharp_cw = [pt(r, t), pt(r, b), pt(l, b), pt(l, t)];
        let sharp_ccw = [pt(r, t), pt(l, t), pt(l, b), pt(r, b)];
        let to_vertex = |&(v, i, o): &(Point, Point, Point)| vertex(v, i, o);
        let corner = |&v: &Point| vertex(v, v, v);
        match (round != 0.0, direction) {
            (true, Direction::Clockwise) => {
                self.push_bezier(true, rounded_cw.iter().map(to_vertex))
            }
            (true, Direction::CounterClockwise) => {
                self.push_bezier(true, rounded_ccw.iter().map(to_vertex));
            }
            (false, Direction::Clockwise) => self.push_bezier(true, sharp_cw.iter().map(corner)),
            (false, Direction::CounterClockwise) => {
                self.push_bezier(true, sharp_ccw.iter().map(corner));
            }
        }
    }

    /// Appends a Lottie ellipse (`el`) as a closed sub-path of four cubics.
    ///
    /// `size` is the full width and height. As in lottie-web, the path starts at the top and
    /// visits the right side first when clockwise, the left side first when counter-clockwise.
    pub fn push_ellipse(&mut self, center: Point, size: Point, direction: Direction) {
        let (rx, ry) = (size.x / 2.0, size.y / 2.0);
        let (kx, ky) = (rx * LOTTIE_KAPPA, ry * LOTTIE_KAPPA);
        // `s` flips the horizontal side for counter-clockwise paths.
        let s = match direction {
            Direction::Clockwise => 1.0,
            Direction::CounterClockwise => -1.0,
        };
        let (x, y) = (center.x, center.y);
        let pt = Point::new;
        let vertices = [
            vertex(
                pt(x, y - ry),
                pt(x - s * kx, y - ry),
                pt(x + s * kx, y - ry),
            ),
            vertex(
                pt(x + s * rx, y),
                pt(x + s * rx, y - ky),
                pt(x + s * rx, y + ky),
            ),
            vertex(
                pt(x, y + ry),
                pt(x + s * kx, y + ry),
                pt(x - s * kx, y + ry),
            ),
            vertex(
                pt(x - s * rx, y),
                pt(x - s * rx, y + ky),
                pt(x - s * rx, y - ky),
            ),
        ];
        self.push_bezier(true, vertices);
    }

    /// Appends a Lottie star or polygon (`sr`) as a closed sub-path.
    ///
    /// As in lottie-web: the first point is an outer point straight up from the centre, turned
    /// by `rotation`; a star alternates outer and inner points; roundness gives each point
    /// tangents perpendicular to its radius, of length `roundness% × (2π·radius / (4·points))`.
    /// Zero points add nothing.
    pub fn push_polystar(&mut self, star: &Polystar) {
        let (count, perimeter_divisor) = match star.kind {
            PolystarKind::Star => (star.points.saturating_mul(2), star.points.saturating_mul(4)),
            PolystarKind::Polygon => (star.points, star.points.saturating_mul(4)),
        };
        if count == 0 {
            return;
        }
        let dir = match star.direction {
            Direction::Clockwise => 1.0f32,
            Direction::CounterClockwise => -1.0,
        };
        let tau = core::f32::consts::TAU;
        let step = tau / count as f32 * dir;
        let start = -core::f32::consts::FRAC_PI_2 + star.rotation.to_radians();
        let center = star.center;
        let vertices = (0..count).map(move |i| {
            let outer = i % 2 == 0 || star.kind == PolystarKind::Polygon;
            let (radius, roundness) = if outer {
                (star.outer_radius, star.outer_roundness)
            } else {
                (star.inner_radius, star.inner_roundness)
            };
            let (sin, cos) = math::sin_cos(start + step * i as f32);
            let offset = Point::new(radius * cos, radius * sin);
            // The unit vector perpendicular to the radius, (y, -x) / r, as lottie-web uses.
            let perp = Point::new(offset.y, -offset.x)
                .normalize()
                .unwrap_or(Point::ZERO);
            let handle = tau * radius / perimeter_divisor as f32 * (roundness / 100.0) * dir;
            BezierVertex {
                point: center + offset,
                in_tangent: perp * handle,
                out_tangent: -(perp * handle),
            }
        });
        self.push_bezier(true, vertices);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PathEl, PathMeasure};
    use alloc::vec::Vec;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn els(path: &Path) -> Vec<PathEl> {
        path.elements().collect()
    }

    fn close(a: Point, b: Point) -> bool {
        a.distance(b) < 1e-4
    }

    /// The vertices (move and segment end points) of a path.
    fn vertices(path: &Path) -> Vec<Point> {
        path.elements()
            .filter_map(|el| match el {
                PathEl::MoveTo(q) | PathEl::LineTo(q) | PathEl::CubicTo(_, _, q) => Some(q),
                PathEl::Close => None,
            })
            .collect()
    }

    /// Twice the signed area of the polygon through the vertices: positive when clockwise on
    /// screen (y down).
    fn signed_area(points: &[Point]) -> f32 {
        let n = points.len();
        (0..n).map(|i| points[i].cross(points[(i + 1) % n])).sum()
    }

    #[test]
    fn sharp_rect() {
        let mut path = Path::new();
        path.push_rect(p(50.0, 50.0), p(40.0, 20.0), 0.0, Direction::Clockwise);
        assert_eq!(
            els(&path),
            [
                PathEl::MoveTo(p(70.0, 40.0)),
                PathEl::LineTo(p(70.0, 60.0)),
                PathEl::LineTo(p(30.0, 60.0)),
                PathEl::LineTo(p(30.0, 40.0)),
                PathEl::Close,
            ]
        );
        let mut path = Path::new();
        path.push_rect(
            p(50.0, 50.0),
            p(40.0, 20.0),
            0.0,
            Direction::CounterClockwise,
        );
        assert_eq!(
            vertices(&path),
            [p(70.0, 40.0), p(30.0, 40.0), p(30.0, 60.0), p(70.0, 60.0)]
        );
    }

    #[test]
    fn rounded_rect() {
        let mut path = Path::new();
        path.push_rect(p(0.0, 0.0), p(100.0, 60.0), 10.0, Direction::Clockwise);
        let c = 10.0 * (1.0 - LOTTIE_KAPPA);
        assert_eq!(
            els(&path)[..3],
            [
                PathEl::MoveTo(p(50.0, -20.0)),
                PathEl::LineTo(p(50.0, 20.0)),
                PathEl::CubicTo(p(50.0, 30.0 - c), p(50.0 - c, 30.0), p(40.0, 30.0)),
            ]
        );
        // Eight vertices; the last corner is the closing curve, then the close.
        assert_eq!(path.len(), 1 + 8 + 1);
        assert_eq!(els(&path).last(), Some(&PathEl::Close));
        assert!(signed_area(&vertices(&path)) > 0.0);

        // Roundness is limited to half the shorter side: a 20-high rect is a stadium.
        let mut stadium = Path::new();
        stadium.push_rect(
            p(0.0, 0.0),
            p(100.0, 20.0),
            50.0,
            Direction::CounterClockwise,
        );
        assert_eq!(
            stadium.elements().next(),
            Some(PathEl::MoveTo(p(50.0, 0.0)))
        );
        assert!(signed_area(&vertices(&stadium)) < 0.0);
    }

    #[test]
    fn ellipse() {
        let mut path = Path::new();
        path.push_ellipse(p(10.0, 20.0), p(40.0, 20.0), Direction::Clockwise);
        let v = vertices(&path);
        assert_eq!(
            v,
            [
                p(10.0, 10.0),
                p(30.0, 20.0),
                p(10.0, 30.0),
                p(-10.0, 20.0),
                p(10.0, 10.0)
            ]
        );
        let k = 20.0 * LOTTIE_KAPPA;
        assert_eq!(
            path.elements().nth(1),
            Some(PathEl::CubicTo(
                p(10.0 + k, 10.0),
                p(30.0, 20.0 - 10.0 * LOTTIE_KAPPA),
                p(30.0, 20.0)
            ))
        );
        // Four cubics, the last one closing.
        assert_eq!(path.len(), 6);

        let mut ccw = Path::new();
        ccw.push_ellipse(p(10.0, 20.0), p(40.0, 20.0), Direction::CounterClockwise);
        assert_eq!(vertices(&ccw)[1], p(-10.0, 20.0));

        // A circle's length is close to 2πr (lottie-web's kappa is a little short of exact).
        let mut circle = Path::new();
        circle.push_ellipse(Point::ZERO, p(200.0, 200.0), Direction::Clockwise);
        let mut m = PathMeasure::new();
        m.set_path(&circle);
        let expected = core::f64::consts::TAU * 100.0;
        assert!(
            (m.length() - expected).abs() / expected < 1e-3,
            "{}",
            m.length()
        );
    }

    #[test]
    fn star_points() {
        let star = Polystar {
            kind: PolystarKind::Star,
            center: p(0.0, 0.0),
            points: 5,
            outer_radius: 100.0,
            inner_radius: 40.0,
            ..Polystar::default()
        };
        let mut path = Path::new();
        path.push_polystar(&star);
        let v = vertices(&path);
        assert_eq!(v.len(), 10);
        // First point straight up, then an inner point clockwise of it.
        assert!(close(v[0], p(0.0, -100.0)), "{:?}", v[0]);
        let a = core::f32::consts::TAU / 10.0;
        assert!(
            close(v[1], p(40.0 * a.sin(), -40.0 * a.cos())),
            "{:?}",
            v[1]
        );
        assert!(v[1].x > 0.0);
        // Without roundness, all lines.
        assert!(path.elements().all(|el| !matches!(el, PathEl::CubicTo(..))));

        // Counter-clockwise and rotated by 90°: first point to the right, then upwards.
        let mut path = Path::new();
        path.push_polystar(&Polystar {
            rotation: 90.0,
            direction: Direction::CounterClockwise,
            ..star
        });
        let v = vertices(&path);
        assert!(close(v[0], p(100.0, 0.0)), "{:?}", v[0]);
        assert!(v[1].y < 0.0);
    }

    #[test]
    fn polygon_with_roundness() {
        let hexagon = Polystar {
            kind: PolystarKind::Polygon,
            center: p(0.0, 0.0),
            points: 6,
            outer_radius: 50.0,
            outer_roundness: 100.0,
            inner_radius: 999.0, // ignored for polygons
            ..Polystar::default()
        };
        let mut path = Path::new();
        path.push_polystar(&hexagon);
        assert_eq!(vertices(&path).len(), 7);
        // Handle length: 100% of 2π·50 / (4·6), perpendicular to the radius. At the top point the
        // out-handle points right (clockwise).
        let handle = core::f32::consts::TAU * 50.0 / 24.0;
        let Some(PathEl::CubicTo(c1, _, _)) = path.elements().nth(1) else {
            panic!("{:?}", els(&path));
        };
        assert!(close(c1, p(handle, -50.0)), "{c1:?}");
    }

    #[test]
    fn degenerate_polystars() {
        let mut path = Path::new();
        path.push_polystar(&Polystar::default());
        assert!(path.is_empty());
        // Zero radius: no NaN tangents.
        path.push_polystar(&Polystar {
            points: 3,
            outer_roundness: 50.0,
            ..Polystar::default()
        });
        assert!(path.points().iter().all(|q| q.is_finite()));
    }
}
