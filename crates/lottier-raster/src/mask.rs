//! Span mask operations (planning.md §3.5, M3 step R4): Lottie masks and alpha track mattes as
//! operations on two coverage span lists, keeping the result sparse.
//!
//! An operation combines an accumulated coverage `A` with a mask's coverage `M`, both 8-bit.
//! The mask is first inverted if asked, then scaled by its opacity: `M' = o·(255 − M)` or
//! `o·M`, rounded once (lottie-web paints an inverted mask's outside with the mask's opacity).
//! Then, per pixel, rounded once from the exact value:
//!
//! | mode | result | in lottie-web |
//! |---|---|---|
//! | add | `A + M' − A·M'` | white source-over |
//! | subtract | `A·(1 − M')` | black source-over |
//! | intersect | `A·M'` | an alpha mask over what is accumulated |
//! | lighten | `max(A, M')` | drawn as add |
//! | darken | `min(A, M')` | drawn as add |
//! | difference | `abs(A − M')` | drawn as add |
//!
//! How Lottie's mask list maps onto these (where the accumulation starts, which mode lighten,
//! darken and difference really get, lottie-web's geometric inversion) is the scene's choice
//! (M5); planning.md D19.

use crate::composite::div255;
use crate::spans::{Span, Spans};

/// How a mask combines with the coverage accumulated so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaskMode {
    /// Union: `A + M − A·M`.
    #[default]
    Add,
    /// `A·(1 − M)`.
    Subtract,
    /// `A·M` (also an alpha track matte).
    Intersect,
    /// `max(A, M)`.
    Lighten,
    /// `min(A, M)`.
    Darken,
    /// `|A − M|`.
    Difference,
}

/// One mask operation: the mode, the mask's opacity and whether it is inverted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskOp {
    /// How the mask combines.
    pub mode: MaskMode,
    /// The mask's opacity, clamped to [0, 1] (NaN counts as 0).
    pub opacity: f32,
    /// Whether the mask covers the outside of its shape instead of the inside.
    pub inverted: bool,
}

impl MaskOp {
    /// A mode at full opacity, not inverted.
    pub const fn new(mode: MaskMode) -> Self {
        Self {
            mode,
            opacity: 1.0,
            inverted: false,
        }
    }
}

impl Default for MaskOp {
    fn default() -> Self {
        Self::new(MaskMode::Add)
    }
}

/// `mode` applied to 8-bit coverages, rounded once.
#[inline]
fn apply(mode: MaskMode, a: u8, m: u8) -> u8 {
    let (a32, m32) = (a as u32, m as u32);
    let v = match mode {
        MaskMode::Add => div255(255 * a32 + 255 * m32 - a32 * m32),
        MaskMode::Subtract => div255(a32 * (255 - m32)),
        MaskMode::Intersect => div255(a32 * m32),
        MaskMode::Lighten => a32.max(m32),
        MaskMode::Darken => a32.min(m32),
        MaskMode::Difference => a32.abs_diff(m32),
    };
    v.min(255) as u8
}

/// The value at `x` of a row of spans, and where it next changes, walking forward from `*i`.
#[inline]
fn value_at(row: &[Span], i: &mut usize, x: u32, end: u32) -> (u8, u32) {
    while let Some(s) = row.get(*i) {
        if s.x.saturating_add(s.len) <= x {
            *i += 1;
        } else if s.x <= x {
            return (s.coverage, s.x.saturating_add(s.len).min(end));
        } else {
            return (0, s.x.min(end));
        }
    }
    (0, end)
}

impl Spans {
    /// Combines `self` (the coverage accumulated so far) with `mask` by `op`, into `out`
    /// (cleared first), on a `width` x `height` surface. Spans past the surface are cut.
    ///
    /// The result stays sparse: pixels outside both inputs are visited only when they come out
    /// covered (an inverted mask, added or lightened).
    pub fn combine(&self, mask: &Spans, op: MaskOp, width: u32, height: u32, out: &mut Spans) {
        out.clear();
        if width == 0 || height == 0 {
            return;
        }
        // M' for every raw mask coverage, rounded once.
        let o = if op.opacity.is_nan() {
            0.0
        } else {
            op.opacity.clamp(0.0, 1.0)
        };
        let mut scaled = [0_u8; 256];
        for (raw, s) in (0_u32..).zip(scaled.iter_mut()) {
            let v = if op.inverted { 255 - raw } else { raw };
            *s = (o * v as f32 + 0.5) as u8;
        }
        let m_of = |raw: u8| scaled.get(raw as usize).copied().unwrap_or(0);
        let outside = apply(op.mode, 0, m_of(0)) != 0;
        // Whether an uncovered pixel of this side gives an uncovered result whatever the other
        // side holds (intersect on both sides, subtract on this one...): then only the rows and
        // columns this side covers are walked. A small drawing in a large clip walks its own
        // rows, not the clip's.
        // Worked out from the mode, and from `m_of` at 0 and 255: it is monotonic, so it is 0
        // everywhere when it is at both ends (a test checks this against every value).
        let (m0, m255) = (m_of(0), m_of(255));
        let a_bounds = match op.mode {
            MaskMode::Intersect | MaskMode::Subtract | MaskMode::Darken => true,
            // These give the mask's value where `a` is 0.
            MaskMode::Add | MaskMode::Lighten | MaskMode::Difference => m0 == 0 && m255 == 0,
        };
        let m_bounds = match op.mode {
            MaskMode::Intersect | MaskMode::Darken => m0 == 0,
            MaskMode::Subtract => m0 == 255,
            MaskMode::Add | MaskMode::Lighten | MaskMode::Difference => false,
        };

        let (y0, y1) = if outside {
            (0, height)
        } else {
            let range = |s: &Spans| (!s.is_empty()).then(|| (s.y_start(), s.y_end()));
            let (ra, rm) = (range(self), range(mask));
            let union = [ra, rm]
                .into_iter()
                .flatten()
                .fold((u32::MAX, 0), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)));
            let cut = |(lo, hi): (u32, u32), side: Option<(u32, u32)>| match side {
                Some((a, b)) => (lo.max(a), hi.min(b)),
                None => (0, 0),
            };
            let mut r = union;
            if a_bounds {
                r = cut(r, ra);
            }
            if m_bounds {
                r = cut(r, rm);
            }
            if r.0 >= r.1 {
                return;
            }
            (r.0.min(height), r.1.min(height))
        };
        out.begin(y0);
        for y in y0..y1 {
            let (a_row, m_row) = (self.row(y), mask.row(y));
            let extent = |row: &[Span]| {
                let first = row.first().map(|s| s.x)?;
                let last = row.last().map(|s| s.x.saturating_add(s.len))?;
                Some((first, last))
            };
            let (x0, x1) = if outside {
                (0, width)
            } else {
                let (ea, em) = (extent(a_row), extent(m_row));
                let mut r = [ea, em]
                    .into_iter()
                    .flatten()
                    .fold((u32::MAX, 0), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)));
                for (bounds, side) in [(a_bounds, ea), (m_bounds, em)] {
                    if bounds {
                        r = match side {
                            Some((a, b)) => (r.0.max(a), r.1.min(b)),
                            None => (0, 0),
                        };
                    }
                }
                (r.0.min(width), r.1.min(width))
            };
            let (mut ia, mut im) = (0, 0);
            let mut x = x0;
            while x < x1 {
                let (a, next_a) = value_at(a_row, &mut ia, x, x1);
                let (m, next_m) = value_at(m_row, &mut im, x, x1);
                let next = next_a.min(next_m).max(x + 1);
                out.push(x, next - x, apply(op.mode, a, m_of(m)));
                x = next;
            }
            out.end_row();
        }
        out.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `combine` before it walked only the rows and columns that can come out covered (M6), to
    // check against.
    impl Spans {
        fn combine_reference(
            &self,
            mask: &Spans,
            op: MaskOp,
            width: u32,
            height: u32,
            out: &mut Spans,
        ) {
            out.clear();
            if width == 0 || height == 0 {
                return;
            }
            // M' for every raw mask coverage, rounded once.
            let o = if op.opacity.is_nan() {
                0.0
            } else {
                op.opacity.clamp(0.0, 1.0)
            };
            let mut scaled = [0_u8; 256];
            for (raw, s) in (0_u32..).zip(scaled.iter_mut()) {
                let v = if op.inverted { 255 - raw } else { raw };
                *s = (o * v as f32 + 0.5) as u8;
            }
            let m_of = |raw: u8| scaled.get(raw as usize).copied().unwrap_or(0);
            let outside = apply(op.mode, 0, m_of(0)) != 0;

            let (y0, y1) = if outside {
                (0, height)
            } else {
                let ranges = [self, mask]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .map(|s| (s.y_start(), s.y_end()));
                let (lo, hi) =
                    ranges.fold((u32::MAX, 0), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)));
                if lo >= hi {
                    return;
                }
                (lo.min(height), hi.min(height))
            };
            out.begin(y0);
            for y in y0..y1 {
                let (a_row, m_row) = (self.row(y), mask.row(y));
                let (x0, x1) = if outside {
                    (0, width)
                } else {
                    let firsts = a_row.first().into_iter().chain(m_row.first()).map(|s| s.x);
                    let lasts = a_row
                        .last()
                        .into_iter()
                        .chain(m_row.last())
                        .map(|s| s.x.saturating_add(s.len));
                    (
                        firsts.min().unwrap_or(0).min(width),
                        lasts.max().unwrap_or(0).min(width),
                    )
                };
                let (mut ia, mut im) = (0, 0);
                let mut x = x0;
                while x < x1 {
                    let (a, next_a) = value_at(a_row, &mut ia, x, x1);
                    let (m, next_m) = value_at(m_row, &mut im, x, x1);
                    let next = next_a.min(next_m).max(x + 1);
                    out.push(x, next - x, apply(op.mode, a, m_of(m)));
                    x = next;
                }
                out.end_row();
            }
            out.finish();
        }
    }

    #[test]
    fn bounds_rules_match_every_value() {
        // `combine` decides from the mode and the mask table's ends whether an uncovered pixel
        // of one side always gives an uncovered result; check that against every value.
        let modes = [
            MaskMode::Add,
            MaskMode::Subtract,
            MaskMode::Intersect,
            MaskMode::Lighten,
            MaskMode::Darken,
            MaskMode::Difference,
        ];
        for mode in modes {
            for m0 in 0..=255_u8 {
                let a_kills = (0..=255_u8).all(|m| apply(mode, 0, m) == 0);
                let m_kills = (0..=255_u8).all(|a| apply(mode, a, m0) == 0);
                let a_rule = matches!(
                    mode,
                    MaskMode::Intersect | MaskMode::Subtract | MaskMode::Darken
                );
                let m_rule = match mode {
                    MaskMode::Intersect | MaskMode::Darken => m0 == 0,
                    MaskMode::Subtract => m0 == 255,
                    _ => false,
                };
                assert_eq!(a_rule, a_kills, "{mode:?}");
                assert_eq!(m_rule, m_kills, "{mode:?} m0 {m0}");
            }
        }
    }

    #[test]
    fn combine_equals_walking_the_union() {
        let mut seed = 3_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        let (w, h) = (90, 70);
        let random_spans = |next: &mut dyn FnMut() -> u32| {
            let mut s = Spans::new();
            let (y0, rows) = (next() % 60, next() % 40);
            s.begin(y0);
            for _ in 0..rows {
                let mut x = next() % 50;
                for _ in 0..next() % 5 {
                    let len = 1 + next() % 30;
                    let c = if next().is_multiple_of(2) {
                        255
                    } else {
                        (next() % 256) as u8
                    };
                    s.push(x, len, c);
                    x += len + next() % 6;
                }
                s.end_row();
            }
            s.finish();
            s
        };
        let modes = [
            MaskMode::Add,
            MaskMode::Subtract,
            MaskMode::Intersect,
            MaskMode::Lighten,
            MaskMode::Darken,
            MaskMode::Difference,
        ];
        for round in 0_u32..400 {
            let a = if round.is_multiple_of(9) {
                Spans::new()
            } else {
                random_spans(&mut next)
            };
            let m = if round.is_multiple_of(7) {
                Spans::new()
            } else {
                random_spans(&mut next)
            };
            for mode in modes {
                for inverted in [false, true] {
                    let opacity = [1.0, 0.5, 0.0][(next() % 3) as usize];
                    let op = MaskOp {
                        mode,
                        opacity,
                        inverted,
                    };
                    let (mut x, mut y) = (Spans::new(), Spans::new());
                    a.combine(&m, op, w, h, &mut x);
                    a.combine_reference(&m, op, w, h, &mut y);
                    for row in 0..h {
                        assert_eq!(x.row(row), y.row(row), "{op:?} row {row}");
                    }
                    assert_eq!(x.y_end(), y.y_end());
                }
            }
        }
    }

    #[test]
    fn modes_match_rounded_f64_formulas() {
        for a in 0..=255_u8 {
            for m in 0..=255_u8 {
                let (af, mf) = (a as f64 / 255.0, m as f64 / 255.0);
                let want = |v: f64| (v * 255.0).round() as u8;
                assert_eq!(
                    apply(MaskMode::Add, a, m),
                    want(af + mf - af * mf),
                    "{a} {m}"
                );
                assert_eq!(
                    apply(MaskMode::Subtract, a, m),
                    want(af * (1.0 - mf)),
                    "{a} {m}"
                );
                assert_eq!(apply(MaskMode::Intersect, a, m), want(af * mf), "{a} {m}");
                assert_eq!(apply(MaskMode::Lighten, a, m), a.max(m));
                assert_eq!(apply(MaskMode::Darken, a, m), a.min(m));
                assert_eq!(apply(MaskMode::Difference, a, m), a.abs_diff(m));
            }
        }
    }

    #[test]
    fn value_at_walks_gaps_and_spans() {
        let row = [
            Span {
                x: 2,
                len: 3,
                coverage: 9,
            },
            Span {
                x: 7,
                len: 1,
                coverage: 4,
            },
        ];
        let mut i = 0;
        assert_eq!(value_at(&row, &mut i, 0, 10), (0, 2));
        assert_eq!(value_at(&row, &mut i, 2, 10), (9, 5));
        assert_eq!(value_at(&row, &mut i, 5, 10), (0, 7));
        assert_eq!(value_at(&row, &mut i, 7, 10), (4, 8));
        assert_eq!(value_at(&row, &mut i, 8, 10), (0, 10));
        assert_eq!(value_at(&row, &mut i, 3, 4), (0, 4)); // past the walked spans: none left
    }
}
