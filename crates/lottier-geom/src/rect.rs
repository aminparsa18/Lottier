//! Axis-aligned rectangles.

use crate::Point;

/// An axis-aligned rectangle from `(x0, y0)` (top left) to `(x1, y1)` (bottom right).
///
/// A rectangle with `x1 < x0` or `y1 < y0` is empty; [`Rect::from_points`] always gives a
/// non-empty one (possibly of zero width or height).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x0: f32,
    /// Top edge.
    pub y0: f32,
    /// Right edge.
    pub x1: f32,
    /// Bottom edge.
    pub y1: f32,
}

impl Rect {
    /// Makes a rectangle from its edges, as given.
    #[inline]
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// The smallest rectangle containing both points.
    #[inline]
    pub fn from_points(a: Point, b: Point) -> Self {
        Self::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
    }

    /// `x1 - x0`.
    #[inline]
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    /// `y1 - y0`.
    #[inline]
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    /// Whether the rectangle covers no area: zero or negative width or height, or NaN edges.
    #[inline]
    pub fn is_empty(&self) -> bool {
        // Written so that NaN edges count as empty.
        !(self.x1 > self.x0 && self.y1 > self.y0)
    }

    /// The smallest rectangle containing `self` and `other`.
    #[inline]
    pub fn union(&self, other: &Self) -> Self {
        Self::new(
            self.x0.min(other.x0),
            self.y0.min(other.y0),
            self.x1.max(other.x1),
            self.y1.max(other.y1),
        )
    }

    /// The smallest rectangle containing `self` and `p`.
    #[inline]
    pub fn union_point(&self, p: Point) -> Self {
        Self::new(
            self.x0.min(p.x),
            self.y0.min(p.y),
            self.x1.max(p.x),
            self.y1.max(p.y),
        )
    }

    /// Whether `p` is inside or on the edge.
    #[inline]
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x0 && p.x <= self.x1 && p.y >= self.y0 && p.y <= self.y1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_basics() {
        let r = Rect::from_points(Point::new(3.0, 1.0), Point::new(1.0, 4.0));
        assert_eq!(r, Rect::new(1.0, 1.0, 3.0, 4.0));
        assert_eq!((r.width(), r.height()), (2.0, 3.0));
        assert!(!r.is_empty());
        assert!(r.contains(Point::new(3.0, 4.0)));
        assert!(!r.contains(Point::new(3.1, 4.0)));
        assert_eq!(
            r.union_point(Point::new(-1.0, 2.0)),
            Rect::new(-1.0, 1.0, 3.0, 4.0)
        );
        assert_eq!(
            r.union(&Rect::new(0.0, 0.0, 2.0, 2.0)),
            Rect::new(0.0, 0.0, 3.0, 4.0)
        );
        assert!(Rect::new(0.0, 0.0, 0.0, 5.0).is_empty());
        assert!(Rect::new(0.0, 0.0, f32::NAN, 5.0).is_empty());
    }
}
