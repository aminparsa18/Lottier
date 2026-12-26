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

        let (y0, y1) = if outside {
            (0, height)
        } else {
            let ranges = [self, mask]
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(|s| (s.y_start(), s.y_end()));
            let (lo, hi) = ranges.fold((u32::MAX, 0), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)));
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

#[cfg(test)]
mod tests {
    use super::*;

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
