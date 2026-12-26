//! Compositing loops: source-over of premultiplied 8-bit colour, scalar versions (planning.md
//! §3.5, M3 step R2). These are the loops R6 gives SIMD versions, tested equal to these.
//!
//! Every result is rounded once from the exact value, so it equals the `f64` formula rounded to
//! the nearest integer (255 and 65025 are odd, so there are no ties):
//! - full coverage: `S + d·(255 − Sa) / 255`;
//! - coverage `c`: `(S·c·255 + d·(65025 − Sa·c)) / 65025`, the same as
//!   `S·c/255 + d·(1 − Sa·c/65025)` without rounding the source first.
//!
//! The channel order does not matter here: the paint colour is given in the surface's order.

use crate::paint::Premul;
use crate::spans::Span;

/// `x / 255`, rounded to nearest, exact for every `x` in `0..=65535`.
#[inline]
pub(crate) fn div255(x: u32) -> u32 {
    let x = x + 128;
    (x + (x >> 8)) >> 8
}

/// `x / 65025`, rounded to nearest.
#[inline]
fn div65025(x: u32) -> u32 {
    (x + 32512) / 65025
}

/// One pixel: `color` with coverage `c` over `dst`, in place.
#[inline]
fn blend_pixel(dst: &mut [u8; 4], color: Premul, c: u8) {
    let [s0, s1, s2, sa] = color.0;
    let c = c as u32;
    if c == 255 {
        let inv = 255 - sa as u32;
        for (d, s) in dst.iter_mut().zip([s0, s1, s2, sa]) {
            *d = (s as u32 + div255(*d as u32 * inv)).min(255) as u8;
        }
    } else {
        let inv = 65025 - sa as u32 * c;
        for (d, s) in dst.iter_mut().zip([s0, s1, s2, sa]) {
            *d = div65025(s as u32 * c * 255 + *d as u32 * inv).min(255) as u8;
        }
    }
}

/// Paints `color` through `spans` (one row) into `row`, the row's pixels, 4 bytes each.
/// Spans past the end of the row are cut.
pub(crate) fn fill_solid_row(row: &mut [u8], spans: &[Span], color: Premul) {
    if color.0[3] == 0 {
        return; // transparent: nothing changes (no channel is above alpha)
    }
    for span in spans {
        let start = (span.x as usize).saturating_mul(4);
        let end = start.saturating_add((span.len as usize).saturating_mul(4));
        let Some(px) = row.get_mut(start..end.min(row.len())) else {
            continue;
        };
        let (px, _) = px.as_chunks_mut::<4>();
        if span.coverage == 255 && color.0[3] == 255 {
            px.fill(color.0);
        } else {
            for p in px {
                blend_pixel(p, color, span.coverage);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn div255_is_exact_rounding() {
        for x in 0..=65535_u32 {
            let exact = (x as f64 / 255.0).round() as u32;
            assert_eq!(div255(x), exact, "{x}");
        }
    }

    /// The f64 formula, rounded.
    fn reference(s: u8, sa: u8, c: u8, d: u8) -> u8 {
        let (s, sa, c, d) = (s as f64, sa as f64, c as f64 / 255.0, d as f64);
        (s * c + d * (1.0 - sa / 255.0 * c)).round() as u8
    }

    /// Every coverage over every destination value, for a grid of premultiplied colours.
    #[test]
    fn blend_equals_rounded_f64_formula() {
        for sa in (0..=255_u8).step_by(5).chain([1, 254]) {
            for s in [0, sa / 3, sa / 2, sa] {
                let color = Premul([s, s, s, sa]);
                for c in 0..=255_u8 {
                    for d in 0..=255_u8 {
                        let mut px = [d, d, d, d];
                        blend_pixel(&mut px, color, c);
                        assert_eq!(px[0], reference(s, sa, c, d), "s {s} sa {sa} c {c} d {d}");
                        assert_eq!(px[3], reference(sa, sa, c, d), "s {s} sa {sa} c {c} d {d}");
                    }
                }
            }
        }
    }

    #[test]
    fn row_fill_respects_spans_and_row_end() {
        let mut row = [0_u8; 4 * 6];
        let spans = [
            Span {
                x: 1,
                len: 2,
                coverage: 255,
            },
            Span {
                x: 4,
                len: 9,
                coverage: 128,
            }, // runs past the row: cut
        ];
        fill_solid_row(&mut row, &spans, Premul([255, 0, 0, 255]));
        assert_eq!(&row[0..4], &[0, 0, 0, 0]);
        assert_eq!(&row[4..12], &[255, 0, 0, 255, 255, 0, 0, 255]);
        assert_eq!(&row[12..16], &[0, 0, 0, 0]);
        assert_eq!(&row[16..24], &[128, 0, 0, 128, 128, 0, 0, 128]);
        // A span entirely past the row does nothing.
        fill_solid_row(
            &mut row,
            &[Span {
                x: 40,
                len: 2,
                coverage: 255,
            }],
            Premul([9; 4]),
        );
    }
}
