//! Paths made of lines and cubic beziers.

use alloc::vec::Vec;

use crate::{Affine, Point, Rect};

/// One drawing command of a [`Path`], with its points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    /// Starts a new sub-path at a point.
    MoveTo(Point),
    /// A straight line from the current point.
    LineTo(Point),
    /// A cubic bezier from the current point: two control points, then the end point.
    CubicTo(Point, Point, Point),
    /// A straight line back to the start of the sub-path, which becomes closed.
    Close,
}

/// The kind of a path element; the points live in a separate array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Move,
    Line,
    Cubic,
    Close,
}

/// A vertex of a Lottie bezier path: its position and its two tangents, relative to it.
///
/// This is how Lottie stores shape paths (`v`, `i`, `o`); see [`Path::push_bezier`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BezierVertex {
    /// Position (`v`).
    pub point: Point,
    /// Tangent on the side of the previous vertex, relative to `point` (`i`).
    pub in_tangent: Point,
    /// Tangent on the side of the next vertex, relative to `point` (`o`).
    pub out_tangent: Point,
}

/// A sequence of sub-paths made of straight lines and cubic beziers.
///
/// Every sub-path starts with a move. Drawing a line or curve with no current sub-path (on an
/// empty path, or after [`Path::close`]) first moves to the start of the previous sub-path (the
/// origin on an empty path), as Canvas and SVG do. Consecutive moves collapse into the last one.
///
/// [`Path::clear`] keeps the allocated memory, so one `Path` can be rebuilt every frame without
/// allocating once it has grown to size.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    verbs: Vec<Verb>,
    points: Vec<Point>,
    /// Where the current (or last) sub-path started.
    start: Point,
    /// Whether a sub-path is open, so lines and curves can continue it.
    open: bool,
}

impl Path {
    /// An empty path.
    pub const fn new() -> Self {
        Self {
            verbs: Vec::new(),
            points: Vec::new(),
            start: Point::ZERO,
            open: false,
        }
    }

    /// An empty path with room for `elements` elements and `points` points.
    pub fn with_capacity(elements: usize, points: usize) -> Self {
        Self {
            verbs: Vec::with_capacity(elements),
            points: Vec::with_capacity(points),
            ..Self::new()
        }
    }

    /// Removes every element, keeping the allocated memory.
    pub fn clear(&mut self) {
        self.verbs.clear();
        self.points.clear();
        self.start = Point::ZERO;
        self.open = false;
    }

    /// Whether the path has no elements.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    /// Number of elements, moves and closes included.
    #[inline]
    pub fn len(&self) -> usize {
        self.verbs.len()
    }

    /// Every point, in element order: one for a move or a line, three for a cubic.
    #[inline]
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// The last point drawn to, if any.
    #[inline]
    pub fn last_point(&self) -> Option<Point> {
        self.points.last().copied()
    }

    /// Starts a new sub-path at `p`.
    pub fn move_to(&mut self, p: Point) {
        if self.verbs.last() == Some(&Verb::Move) {
            if let Some(last) = self.points.last_mut() {
                *last = p;
            }
        } else {
            self.verbs.push(Verb::Move);
            self.points.push(p);
        }
        self.start = p;
        self.open = true;
    }

    /// Draws a straight line to `p`.
    pub fn line_to(&mut self, p: Point) {
        self.ensure_open();
        self.verbs.push(Verb::Line);
        self.points.push(p);
    }

    /// Draws a cubic bezier to `p` with control points `c1` and `c2`.
    pub fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) {
        self.ensure_open();
        self.verbs.push(Verb::Cubic);
        self.points.extend_from_slice(&[c1, c2, p]);
    }

    /// Closes the current sub-path with a straight line back to its start.
    ///
    /// Does nothing if the sub-path has no line or curve yet (a lone move), or if there is no
    /// open sub-path.
    pub fn close(&mut self) {
        if self.open && !matches!(self.verbs.last(), Some(Verb::Move) | None) {
            self.verbs.push(Verb::Close);
            self.open = false;
        }
    }

    fn ensure_open(&mut self) {
        if !self.open {
            self.move_to(self.start);
        }
    }

    /// Appends a Lottie bezier path: vertices with tangents relative to them, as a new sub-path.
    ///
    /// Between consecutive vertices `p` and `q` this draws a cubic with control points
    /// `p.point + p.out_tangent` and `q.point + q.in_tangent`, or a straight line when both
    /// tangents are zero (the same curve, cheaper to flatten and stroke). A closed path also
    /// joins the last vertex back to the first and closes; when that closing segment is
    /// straight, only the close is added, since it draws the same line.
    ///
    /// An empty iterator adds nothing; a single vertex adds a lone move.
    pub fn push_bezier<I>(&mut self, closed: bool, vertices: I)
    where
        I: IntoIterator<Item = BezierVertex>,
    {
        let mut vertices = vertices.into_iter();
        let Some(first) = vertices.next() else {
            return;
        };
        self.move_to(first.point);
        let mut prev = first;
        for v in vertices {
            self.bezier_segment(&prev, &v, false);
            prev = v;
        }
        if closed {
            self.bezier_segment(&prev, &first, true);
            self.close();
        }
    }

    fn bezier_segment(&mut self, from: &BezierVertex, to: &BezierVertex, closing: bool) {
        if from.out_tangent == Point::ZERO && to.in_tangent == Point::ZERO {
            if !closing {
                self.line_to(to.point);
            }
        } else {
            self.cubic_to(
                from.point + from.out_tangent,
                to.point + to.in_tangent,
                to.point,
            );
        }
    }

    /// Appends every element of `other`, transformed by `transform`.
    ///
    /// Appending an empty path changes nothing; in particular, the current sub-path stays open.
    pub fn extend_transformed(&mut self, other: &Path, transform: &Affine) {
        if other.is_empty() {
            return;
        }
        // Moves do not collapse across the two paths here, so `other`'s structure is kept as is.
        self.verbs.extend_from_slice(&other.verbs);
        self.points
            .extend(other.points.iter().map(|&p| transform.apply(p)));
        self.start = transform.apply(other.start);
        self.open = other.open;
    }

    /// Transforms every point in place.
    pub fn transform(&mut self, transform: &Affine) {
        for p in &mut self.points {
            *p = transform.apply(*p);
        }
        self.start = transform.apply(self.start);
    }

    /// A rectangle containing every point of the path, control points included (so it contains
    /// the curves too, though it may be larger than their tight bounds). `None` when empty.
    pub fn bounds(&self) -> Option<Rect> {
        let (first, rest) = self.points.split_first()?;
        Some(
            rest.iter()
                .fold(Rect::from_points(*first, *first), |r, &p| r.union_point(p)),
        )
    }

    /// The elements in order.
    pub fn elements(&self) -> Elements<'_> {
        Elements {
            verbs: self.verbs.iter(),
            points: &self.points,
        }
    }
}

/// Iterator over the elements of a [`Path`], from [`Path::elements`].
#[derive(Clone, Debug)]
pub struct Elements<'a> {
    verbs: core::slice::Iter<'a, Verb>,
    points: &'a [Point],
}

impl Iterator for Elements<'_> {
    type Item = PathEl;

    fn next(&mut self) -> Option<PathEl> {
        let el = match self.verbs.next()? {
            verb @ (Verb::Move | Verb::Line) => {
                let (&p, rest) = self.points.split_first()?;
                self.points = rest;
                if *verb == Verb::Move {
                    PathEl::MoveTo(p)
                } else {
                    PathEl::LineTo(p)
                }
            }
            Verb::Cubic => {
                let [c1, c2, p, rest @ ..] = self.points else {
                    return None;
                };
                self.points = rest;
                PathEl::CubicTo(*c1, *c2, *p)
            }
            Verb::Close => PathEl::Close,
        };
        Some(el)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.verbs.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn els(path: &Path) -> Vec<PathEl> {
        path.elements().collect()
    }

    #[test]
    fn builds_elements_in_order() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(10.0, 0.0));
        path.cubic_to(p(10.0, 5.0), p(5.0, 10.0), p(0.0, 10.0));
        path.close();
        assert_eq!(
            els(&path),
            vec![
                PathEl::MoveTo(p(0.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::CubicTo(p(10.0, 5.0), p(5.0, 10.0), p(0.0, 10.0)),
                PathEl::Close,
            ]
        );
        assert_eq!(path.len(), 4);
        assert_eq!(path.points().len(), 5);
        assert_eq!(path.last_point(), Some(p(0.0, 10.0)));
    }

    #[test]
    fn moves_are_inserted_and_collapsed() {
        let mut path = Path::new();
        path.line_to(p(1.0, 1.0));
        assert_eq!(
            els(&path),
            vec![PathEl::MoveTo(p(0.0, 0.0)), PathEl::LineTo(p(1.0, 1.0))]
        );

        let mut path = Path::new();
        path.move_to(p(1.0, 1.0));
        path.move_to(p(2.0, 2.0));
        path.line_to(p(3.0, 2.0));
        path.close();
        // After a close, drawing continues from the start of the closed sub-path.
        path.line_to(p(5.0, 5.0));
        assert_eq!(
            els(&path),
            vec![
                PathEl::MoveTo(p(2.0, 2.0)),
                PathEl::LineTo(p(3.0, 2.0)),
                PathEl::Close,
                PathEl::MoveTo(p(2.0, 2.0)),
                PathEl::LineTo(p(5.0, 5.0)),
            ]
        );
    }

    #[test]
    fn close_without_segments_does_nothing() {
        let mut path = Path::new();
        path.close();
        path.move_to(p(1.0, 1.0));
        path.close();
        assert_eq!(els(&path), vec![PathEl::MoveTo(p(1.0, 1.0))]);
        path.line_to(p(2.0, 1.0));
        path.close();
        path.close();
        assert_eq!(path.len(), 3);
    }

    #[test]
    fn clear_keeps_capacity() {
        let mut path = Path::with_capacity(8, 16);
        path.move_to(p(1.0, 1.0));
        path.line_to(p(2.0, 2.0));
        let caps = (path.verbs.capacity(), path.points.capacity());
        path.clear();
        assert!(path.is_empty());
        assert_eq!(path.bounds(), None);
        assert_eq!((path.verbs.capacity(), path.points.capacity()), caps);
        path.line_to(p(1.0, 0.0));
        assert_eq!(path.elements().next(), Some(PathEl::MoveTo(Point::ZERO)));
    }

    fn v(x: f32, y: f32, ix: f32, iy: f32, ox: f32, oy: f32) -> BezierVertex {
        BezierVertex {
            point: p(x, y),
            in_tangent: p(ix, iy),
            out_tangent: p(ox, oy),
        }
    }

    #[test]
    fn lottie_bezier_open() {
        let mut path = Path::new();
        path.push_bezier(
            false,
            [
                v(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                v(10.0, 0.0, 0.0, 0.0, 0.0, 5.0),
                v(10.0, 10.0, 2.0, 0.0, 0.0, 0.0),
            ],
        );
        assert_eq!(
            els(&path),
            vec![
                PathEl::MoveTo(p(0.0, 0.0)),
                // Both tangents zero: a straight line.
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::CubicTo(p(10.0, 5.0), p(12.0, 10.0), p(10.0, 10.0)),
            ]
        );
    }

    #[test]
    fn lottie_bezier_closed() {
        // A square with straight sides: the closing side is the close itself.
        let mut path = Path::new();
        path.push_bezier(
            true,
            [
                v(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                v(10.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                v(10.0, 10.0, 0.0, 0.0, 0.0, 0.0),
            ],
        );
        assert_eq!(
            els(&path),
            vec![
                PathEl::MoveTo(p(0.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::LineTo(p(10.0, 10.0)),
                PathEl::Close,
            ]
        );

        // A curved closing segment is drawn, then closed.
        let mut path = Path::new();
        path.push_bezier(
            true,
            [
                v(0.0, 0.0, 0.0, -5.0, 0.0, 0.0),
                v(10.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            ],
        );
        assert_eq!(
            els(&path),
            vec![
                PathEl::MoveTo(p(0.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::CubicTo(p(10.0, 0.0), p(0.0, -5.0), p(0.0, 0.0)),
                PathEl::Close,
            ]
        );
    }

    #[test]
    fn lottie_bezier_degenerate() {
        let mut path = Path::new();
        path.push_bezier(true, []);
        assert!(path.is_empty());
        path.push_bezier(true, [v(3.0, 4.0, 0.0, 0.0, 0.0, 0.0)]);
        assert_eq!(els(&path), vec![PathEl::MoveTo(p(3.0, 4.0))]);
    }

    #[test]
    fn extending_with_an_empty_path_keeps_the_sub_path_open() {
        let mut path = Path::new();
        path.move_to(p(5.0, 5.0));
        path.line_to(p(10.0, 5.0));
        path.extend_transformed(&Path::new(), &Affine::translate(100.0, 100.0));
        path.line_to(p(10.0, 10.0));
        assert_eq!(
            els(&path),
            vec![
                PathEl::MoveTo(p(5.0, 5.0)),
                PathEl::LineTo(p(10.0, 5.0)),
                PathEl::LineTo(p(10.0, 10.0)),
            ]
        );
    }

    #[test]
    fn transform_and_bounds() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.cubic_to(p(5.0, -5.0), p(10.0, 15.0), p(10.0, 10.0));
        assert_eq!(path.bounds(), Some(Rect::new(0.0, -5.0, 10.0, 15.0)));
        path.transform(&Affine::translate(1.0, 2.0));
        assert_eq!(path.bounds(), Some(Rect::new(1.0, -3.0, 11.0, 17.0)));

        let mut sum = Path::new();
        sum.move_to(p(-1.0, -1.0));
        sum.line_to(p(0.0, 0.0));
        sum.extend_transformed(&path, &Affine::scale(2.0, 1.0));
        assert_eq!(sum.len(), 4);
        assert_eq!(sum.bounds(), Some(Rect::new(-1.0, -3.0, 22.0, 17.0)));
        // Continues from the transformed path's sub-path.
        sum.line_to(p(0.0, 0.0));
        assert_eq!(
            sum.elements().nth(3),
            Some(PathEl::CubicTo(p(12.0, -3.0), p(22.0, 17.0), p(22.0, 12.0)))
        );
    }
}
