//! Which part of a path a Lottie trim keeps.

use crate::math;

/// The part of a path that a Lottie trim (`tm`) keeps, as fractions of the path's length.
///
/// Make one with [`TrimRange::lottie`], and apply it with
/// [`PathMeasure::trim`](crate::PathMeasure::trim).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrimRange {
    /// Nothing is kept.
    Empty,
    /// The whole path is kept unchanged; callers can skip trimming altogether.
    Full,
    /// From `start` to `end`, with `0 <= start < end <= 1`.
    Span {
        /// Start, as a fraction of the length.
        start: f64,
        /// End, as a fraction of the length.
        end: f64,
    },
    /// From `start` to the end of the path, then from its beginning to `end`
    /// (`0 < end <= start < 1`). On a closed path the two pieces join into one.
    Wrapped {
        /// Where the first piece starts, as a fraction of the length.
        start: f64,
        /// Where the second piece ends, as a fraction of the length.
        end: f64,
    },
}

impl TrimRange {
    /// The range a Lottie trim keeps: `start` and `end` in percent (`s`, `e`: 0 to 100,
    /// clamped), `offset` in degrees (`o`: 360 is one whole turn of the path).
    ///
    /// Start and end are clamped to `[0, 1]`, both shifted by the offset (folded into one
    /// turn), swapped if start comes after end, and rounded to 1e-4, as lottie-web does. Equal
    /// values keep nothing. A start of 0 and an end of 1 (after clamping and rounding) keep
    /// everything whatever the offset, as the spec says ("rendered as-is"); lottie-web instead
    /// trims from the offset round to it, which opens a closed path there. Non-finite offsets
    /// count as 0, NaN start or end as 0.
    pub fn lottie(start: f32, end: f32, offset: f32) -> Self {
        let offset = f64::from(offset);
        let mut o = if offset.is_finite() {
            (offset % 360.0) / 360.0
        } else {
            0.0
        };
        if o < 0.0 {
            o += 1.0;
        }
        let clamp = |v: f32| {
            let v = f64::from(v) / 100.0;
            if v > 1.0 {
                1.0
            } else if v >= 0.0 {
                v
            } else {
                // Below 0, or NaN.
                0.0
            }
        };
        // JavaScript's Math.round(x * 10000) * 0.0001: halves round up.
        let round = |v: f64| math::floor64(v * 10000.0 + 0.5) * 0.0001;
        let (lo, hi) = (clamp(start), clamp(end));
        let (lo, hi) = if lo > hi { (hi, lo) } else { (lo, hi) };
        if round(lo) == 0.0 && round(hi) == 1.0 {
            return Self::Full;
        }
        let (s, e) = (round(lo + o), round(hi + o));

        if s == e {
            Self::Empty
        } else if s == 0.0 && e == 1.0 {
            Self::Full
        } else if e <= 1.0 {
            Self::Span { start: s, end: e }
        } else if s >= 1.0 {
            Self::Span {
                start: s - 1.0,
                end: e - 1.0,
            }
        } else {
            Self::Wrapped {
                start: s,
                end: e - 1.0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: f64, end: f64) -> TrimRange {
        TrimRange::Span { start, end }
    }

    fn approx(a: TrimRange, b: TrimRange) -> bool {
        let close = |x: f64, y: f64| (x - y).abs() < 1e-9;
        match (a, b) {
            (TrimRange::Span { start: s0, end: e0 }, TrimRange::Span { start: s1, end: e1 })
            | (
                TrimRange::Wrapped { start: s0, end: e0 },
                TrimRange::Wrapped { start: s1, end: e1 },
            ) => close(s0, s1) && close(e0, e1),
            _ => a == b,
        }
    }

    #[test]
    fn plain_ranges() {
        assert!(approx(TrimRange::lottie(25.0, 75.0, 0.0), span(0.25, 0.75)));
        // Start after end: swapped.
        assert!(approx(TrimRange::lottie(75.0, 25.0, 0.0), span(0.25, 0.75)));
        // Clamped to [0, 100].
        assert!(approx(
            TrimRange::lottie(-20.0, 150.0, 0.0),
            TrimRange::Full
        ));
        assert!(approx(TrimRange::lottie(0.0, 100.0, 0.0), TrimRange::Full));
        assert!(approx(TrimRange::lottie(40.0, 40.0, 0.0), TrimRange::Empty));
        assert!(approx(
            TrimRange::lottie(100.0, 120.0, 0.0),
            TrimRange::Empty
        ));
    }

    #[test]
    fn offsets_shift_and_wrap() {
        // 90° is a quarter turn.
        assert!(approx(TrimRange::lottie(0.0, 50.0, 90.0), span(0.25, 0.75)));
        // Past the end: wraps around.
        assert!(approx(
            TrimRange::lottie(50.0, 100.0, 90.0),
            TrimRange::Wrapped {
                start: 0.75,
                end: 0.25
            }
        ));
        // Both past 1: shifted back.
        assert!(approx(TrimRange::lottie(80.0, 90.0, 180.0), span(0.3, 0.4)));
        // Negative offsets fold into one turn; whole turns change nothing.
        // -90° is +270°: 0.75 to 1.25.
        assert!(approx(
            TrimRange::lottie(0.0, 50.0, -90.0),
            TrimRange::Wrapped {
                start: 0.75,
                end: 0.25
            }
        ));
        assert!(approx(TrimRange::lottie(10.0, 20.0, 720.0), span(0.1, 0.2)));
        // A full range moved by an offset is still everything, kept as it is (the spec;
        // lottie-web makes it a wrapped range from 0.25 round to 0.25, opening the path).
        assert_eq!(TrimRange::lottie(0.0, 100.0, 90.0), TrimRange::Full);
        assert_eq!(TrimRange::lottie(100.0, 0.0, -45.0), TrimRange::Full);
        assert_eq!(TrimRange::lottie(-20.0, 150.0, 30.0), TrimRange::Full);
        // Just short of everything is not.
        assert!(approx(
            TrimRange::lottie(0.0, 99.0, 90.0),
            TrimRange::Wrapped {
                start: 0.25,
                end: 0.24
            }
        ));
    }

    #[test]
    fn rounds_to_1e4_like_lottie_web() {
        // 0.00004 rounds to 0, so start and end meet and nothing is kept.
        assert_eq!(TrimRange::lottie(0.0, 0.004, 0.0), TrimRange::Empty);
        // 0.00006 rounds up to 0.0001. (0.005 % would sit exactly on the half, which f32 cannot
        // hold, so it is not a useful case.)
        assert!(approx(
            TrimRange::lottie(0.0, 0.006, 0.0),
            span(0.0, 0.0001)
        ));
    }

    #[test]
    fn hostile_values() {
        assert!(approx(
            TrimRange::lottie(f32::NAN, 50.0, 0.0),
            span(0.0, 0.5)
        ));
        assert!(approx(
            TrimRange::lottie(10.0, 50.0, f32::INFINITY),
            span(0.1, 0.5)
        ));
        assert!(approx(
            TrimRange::lottie(10.0, 50.0, f32::NAN),
            span(0.1, 0.5)
        ));
        assert_eq!(
            TrimRange::lottie(f32::NEG_INFINITY, f32::INFINITY, 0.0),
            TrimRange::Full
        );
    }
}
