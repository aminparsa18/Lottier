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

use lottier_geom::Point;

use crate::gradient::{self, Shader, TABLE_SIZE, table_index, table_index_branchless};
use crate::image::Sampler;
use crate::paint::Premul;
use crate::simd;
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

/// The pixels of `row` (whose first pixel is surface column `x0`) that `span` covers, and the
/// surface column of the first; `None` when the span misses the row.
#[inline]
pub(crate) fn span_pixels<'r>(
    row: &'r mut [u8],
    x0: u32,
    span: &Span,
) -> Option<(u32, &'r mut [[u8; 4]])> {
    let (px, _) = row.as_chunks_mut::<4>();
    let start = span.x.max(x0);
    let end = span.x.saturating_add(span.len);
    let a = (start - x0) as usize;
    let b = (end.saturating_sub(x0) as usize).min(px.len());
    if a >= b {
        return None;
    }
    px.get_mut(a..b).map(|p| (start, p))
}

/// Paints an image through `spans` (one row) into `row`, the first pixel at surface column
/// `x0`; `y` is the surface row. Each pixel centre is mapped into the image by stepping the
/// inverse transform along the span.
pub(crate) fn fill_image_row(row: &mut [u8], x0: u32, spans: &[Span], y: u32, s: &Sampler<'_>) {
    let py = y as f32 + 0.5;
    for span in spans {
        let Some((first, px)) = span_pixels(row, x0, span) else {
            continue;
        };
        let (start, step) = s.map(first as f32 + 0.5, py);
        for (k, p) in px.iter_mut().enumerate() {
            // From the span's start, not accumulated, so error does not grow along it.
            let k = k as f32;
            let c = s.sample(Point::new(start.x + step.x * k, start.y + step.y * k));
            if span.coverage == 255 && c.0[3] == 255 {
                *p = c.0;
            } else if c.0[3] != 0 {
                blend_pixel(p, c, span.coverage);
            }
        }
    }
}

/// Paints `color` through `spans` (one row) into `row`, the row's pixels, 4 bytes each, the
/// first at surface column `x0`. Spans outside the row are cut.
pub(crate) fn fill_solid_row(row: &mut [u8], x0: u32, spans: &[Span], color: Premul) {
    if color.0[3] == 0 {
        return; // transparent: nothing changes (no channel is above alpha)
    }
    for span in spans {
        let Some((_, px)) = span_pixels(row, x0, span) else {
            continue;
        };
        if span.coverage == 255 {
            if color.0[3] == 255 {
                px.fill(color.0);
            } else {
                // Full coverage, translucent: the SIMD loop (equal to `blend_pixel`'s).
                simd::blend_solid_full(px, color.0);
            }
        } else {
            for p in px {
                blend_pixel(p, color, span.coverage);
            }
        }
    }
}

/// [`fill_solid_row`] for an opaque colour (alpha 255), the same pixels. Its partial-coverage
/// spans (the edges: 92% of a typical frame's, nearly all one pixel long) are blended a pixel
/// in one SIMD register ([`simd::blend_opaque_partial`]): `blend_pixel` works its four
/// channels in 32-bit lanes, with a division. Chosen once per fill by the caller, which keeps
/// `fill_solid_row`'s loop as it was (a branch on the colour inside it made every span slower).
#[inline(never)]
pub(crate) fn fill_opaque_row(row: &mut [u8], x0: u32, spans: &[Span], color: [u8; 4]) {
    for span in spans {
        let Some((_, px)) = span_pixels(row, x0, span) else {
            continue;
        };
        if span.coverage == 255 {
            px.fill(color);
        } else {
            simd::blend_opaque_partial(px, color, span.coverage);
        }
    }
}

/// A run of layer pixels `src` onto `dst` with factor `f` and `mode`; see
/// [`blend_layer_pixel`]. Normal at full factor takes the SIMD loop, which gives the same.
#[inline]
pub(crate) fn blend_layer_run(dst: &mut [[u8; 4]], src: &[[u8; 4]], f: u8, mode: BlendMode) {
    if f == 255 && mode == BlendMode::Normal {
        simd::blend_over_full(dst, src);
    } else {
        for (d, s) in dst.iter_mut().zip(src) {
            blend_layer_pixel(d, *s, f, mode);
        }
    }
}

/// Paints through `spans` (one row, `y`) into `row`, each pixel's colour looked up in `table`
/// (premultiplied, in the surface's order) at the position `shader` gives. `opaque`: every entry
/// of `table` has alpha 255.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fill_table_row(
    row: &mut [u8],
    x0: u32,
    spans: &[Span],
    y: u32,
    shader: &Shader,
    table: &[[u8; 4]; TABLE_SIZE],
    opaque: bool,
    chunk: &mut GradientChunk,
) {
    // One loop per kind of shader, so the choice is made once per row, not per pixel. Long
    // full-coverage spans are worked a chunk at a time, their positions in a loop the compiler
    // vectorizes (square roots included, for radial ones); a constant position has nothing to
    // vectorize. Linear and constant positions are monotonic along a row, radial ones are not.
    match *shader {
        Shader::Constant(t) => {
            fill_table_row_with(
                row,
                x0,
                spans,
                table,
                opaque,
                false,
                true,
                chunk,
                |_| t,
                table_index,
            );
        }
        Shader::Linear { ax, ay, c } => {
            let row_c = ay * (y as f32 + 0.5) + c;
            let t_at = |x: u32| ax * (x as f32 + 0.5) + row_c;
            fill_table_row_with(
                row,
                x0,
                spans,
                table,
                opaque,
                true,
                true,
                chunk,
                t_at,
                table_index,
            );
        }
        Shader::Radial {
            inv,
            focal,
            f,
            c,
            k,
        } => {
            let py = y as f32 + 0.5;
            let t_at = |x: u32| gradient::radial_t(inv, focal, f, c, k, x as f32 + 0.5, py);
            let index = table_index_branchless;
            fill_table_row_with(
                row, x0, spans, table, opaque, true, false, chunk, t_at, index,
            );
        }
    }
}

/// A linear gradient whose table index changes at most once in this many pixels along a row
/// is painted run by run ([`fill_linear_runs`]); a faster one pixel by pixel.
const MIN_RUN: u32 = 8;

/// Whether `shader` is a linear gradient to paint with [`fill_linear_runs`] rather than
/// [`fill_table_row`]: one whose table index changes at most once in [`MIN_RUN`] pixels.
/// Chosen once per fill by the caller, which keeps `fill_table_row` as it was (with the
/// choice inside it, its pixel by pixel loop measured 4% slower).
pub(crate) fn paints_in_runs(shader: &Shader) -> bool {
    matches!(*shader, Shader::Linear { ax, .. }
        if ax.abs() * (TABLE_SIZE - 1) as f32 <= 1.0 / MIN_RUN as f32)
}

/// [`fill_table_row`] for a linear gradient that changes slowly along the row (a vertical or
/// nearly vertical one, or one stretched over a large area; [`paints_in_runs`]): each run of
/// pixels that share a table entry is found from its ends and painted with that one colour.
/// The position is monotonic along a row (rounding keeps `ax·(x + ½) + row_c` so), and so is
/// the index: when two pixels share an index, so does every pixel between them. Exactly the
/// colours the pixel by pixel loop gives. Partial-coverage spans (edge pixels, nearly always
/// one long) are painted pixel by pixel. Any other shader paints nothing.
#[inline(never)]
pub(crate) fn fill_linear_runs(
    row: &mut [u8],
    x0: u32,
    spans: &[Span],
    y: u32,
    shader: &Shader,
    table: &[[u8; 4]; TABLE_SIZE],
) {
    let Shader::Linear { ax, ay, c } = *shader else {
        return;
    };
    // The same position as `fill_table_row`'s.
    let row_c = ay * (y as f32 + 0.5) + c;
    let index = |x: u32| table_index(ax * (x as f32 + 0.5) + row_c);
    let color = |i: usize| table.get(i).copied().unwrap_or_default();
    let guess = RunGuess::new(ax, row_c);
    for span in spans {
        let Some((first, px)) = span_pixels(row, x0, span) else {
            continue;
        };
        if span.coverage != 255 {
            for (x, p) in (first..).zip(px) {
                let c = color(index(x));
                if c[3] != 0 {
                    blend_pixel(p, Premul(c), span.coverage);
                }
            }
            continue;
        }
        let end = first + px.len() as u32;
        let (mut x, mut i, mut rest) = (first, index(first), px);
        while !rest.is_empty() {
            let (e, next) = run_end(x, end, i, guess.end(x, end, i), &index);
            let n = ((e - x) as usize).min(rest.len());
            let (run, tail) = core::mem::take(&mut rest).split_at_mut(n);
            let c = color(i);
            if c[3] == 255 {
                run.fill(c);
            } else if c[3] != 0 {
                // Equal to `blend_pixel` at full coverage.
                simd::blend_solid_full(run, c);
            }
            (x, i, rest) = (e, next, tail);
        }
    }
}

/// Where runs end along one row of a linear gradient: the pixel where the position crosses
/// a table entry's edge, worked out once per row so that each run costs a multiply-add. A
/// guess: rounding can put it a pixel off.
struct RunGuess {
    /// The edge's offset from the entry, in table steps: +½ when the position rises along
    /// the row, −½ when it falls (`table_index` gives `i` from `t·255` at `i − ½` to `i + ½`).
    half: f32,
    /// Pixels per table step, and the pixel at position 0.
    per_step: f32,
    at_zero: f32,
}

impl RunGuess {
    fn new(ax: f32, row_c: f32) -> Self {
        let steps = (TABLE_SIZE - 1) as f32;
        Self {
            half: if ax > 0.0 { 0.5 } else { -0.5 },
            per_step: 1.0 / (steps * ax),
            at_zero: -row_c / ax - 0.5,
        }
    }

    /// Where the run from `x` with index `i` should end, in `x + 1..=end`.
    #[inline]
    fn end(&self, x: u32, end: u32, i: usize) -> u32 {
        let lo = x + 1;
        let g = (i as f32 + self.half) * self.per_step + self.at_zero;
        // Rounded up into `lo..=end` (NaN to `lo`); exact as `f32` below `MAX_DIMENSION`.
        if g >= lo as f32 {
            if g < end as f32 {
                let t = g as u32;
                (t + u32::from((t as f32) < g)).clamp(lo, end)
            } else {
                end
            }
        } else {
            lo
        }
    }
}

/// The end of the run of pixels from `x` that share index `i` (`index(x)`; `index` monotonic):
/// the first pixel in `x + 1..end` whose index is not `i`, with its index, or `end` (and `i`)
/// when there is none. The pixels on both sides of `guess` (in `x + 1..=end`) are looked up
/// together (neither waits for the other); only a wrong guess falls back to a binary search.
#[inline]
fn run_end(x: u32, end: u32, i: usize, guess: u32, index: &impl Fn(u32) -> usize) -> (u32, usize) {
    let (mut lo, mut hi, mut at_hi) = (x + 1, end, i);
    let before = if guess > lo { index(guess - 1) } else { i };
    let at = if guess < end { index(guess) } else { i };
    if before == i && (at != i || guess == end) {
        return (guess, at);
    }
    // Invariant: the answer lies in `lo..=hi`, and `hi` is `end` or a pixel not in the run.
    if before != i {
        (hi, at_hi) = (guess - 1, before);
    } else {
        lo = guess + 1;
    }
    while lo < hi {
        let m = lo + (hi - lo) / 2;
        let k = index(m);
        if k != i {
            (hi, at_hi) = (m, k);
        } else {
            lo = m + 1;
        }
    }
    (hi, at_hi)
}

/// Pixels whose colours are looked up at once before they are blended together.
const CHUNK: usize = 64;

/// What a gradient fill works with besides the pixels, made once per fill: buffers for a chunk
/// of pixels (zeroing them per row would cost more than a short row's pixels), and how many of
/// the table's entries before each index are transparent.
pub(crate) struct GradientChunk {
    /// Table positions of a chunk, before they become indices.
    t: [f32; CHUNK],
    index: [u32; CHUNK],
    colors: [[u8; 4]; CHUNK],
    /// `clear[i]`: transparent entries among the first `i`.
    clear: [u16; TABLE_SIZE + 1],
}

impl GradientChunk {
    pub(crate) fn new(table: &[[u8; 4]; TABLE_SIZE]) -> Self {
        let mut clear = [0_u16; TABLE_SIZE + 1];
        let mut n = 0;
        for (c, e) in clear.iter_mut().skip(1).zip(table) {
            n += u16::from(e[3] == 0);
            *c = n;
        }
        Self {
            t: [0.0; CHUNK],
            index: [0; CHUNK],
            colors: [[0; 4]; CHUNK],
            clear,
        }
    }

    /// Whether every entry from `a` to `b` (inclusive, either order) is transparent.
    fn all_clear(&self, a: usize, b: usize) -> bool {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        match (self.clear.get(lo), self.clear.get(hi + 1)) {
            (Some(&x), Some(&y)) => usize::from(y - x) == hi + 1 - lo,
            _ => false,
        }
    }
}

/// Full-coverage spans shorter than this are painted pixel by pixel: chunking them costs more
/// than it saves.
const SHORT: usize = 16;

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn fill_table_row_with(
    row: &mut [u8],
    x0: u32,
    spans: &[Span],
    table: &[[u8; 4]; TABLE_SIZE],
    opaque: bool,
    vectorize: bool,
    monotone: bool,
    scratch: &mut GradientChunk,
    t_at: impl Fn(u32) -> f32,
    table_index: impl Fn(f32) -> usize,
) {
    // Pixel by pixel, `table_index` is the caller's: the branch of `gradient::table_index` is
    // mostly predicted right where the position moves one way, the branch-free form (the same
    // index) where it does not. In a chunk, always the branch-free form, so the position loop
    // vectorizes.
    let color = |x: u32| table.get(table_index(t_at(x))).copied().unwrap_or_default();
    // `monotone`: the position moves one way along the row (linear and constant ones; rounding
    // keeps `t_at` so), so a span's pixels use only the table entries between those of its two
    // ends. When all of those are transparent the span changes nothing. Not checked for a table
    // with no transparent entry.
    let monotone = monotone && scratch.clear.last().is_some_and(|&n| n > 0);
    let clear_span = |chunk: &GradientChunk, first: u32, len: usize| {
        let last = first + len.saturating_sub(1) as u32;
        monotone && chunk.all_clear(table_index(t_at(first)), table_index(t_at(last)))
    };
    for span in spans {
        let Some((first, px)) = span_pixels(row, x0, span) else {
            continue;
        };
        if clear_span(scratch, first, px.len()) {
            continue;
        }
        let GradientChunk {
            t,
            index,
            colors: buf,
            ..
        } = &mut *scratch;
        if span.coverage != 255 || px.len() < SHORT || (opaque && !vectorize) {
            for (x, p) in (first..).zip(px) {
                let c = color(x);
                if span.coverage == 255 && c[3] == 255 {
                    *p = c;
                } else if c[3] != 0 {
                    blend_pixel(p, Premul(c), span.coverage);
                }
            }
            continue;
        }
        // Full coverage, a chunk at a time: the table positions first (a loop over the chunk
        // with no lookup in it, which the compiler can vectorize, square roots included), then
        // the colours, then a copy when every colour is opaque, or else the SIMD source-over
        // (equal to `blend_pixel` at full coverage, which also leaves a pixel under a
        // transparent colour as it was).
        let mut x = first;
        for chunk in px.chunks_mut(CHUNK) {
            let n = chunk.len();
            let src = buf.get_mut(..n).unwrap_or_default();
            if vectorize {
                // The positions first, in a loop the compiler vectorizes, then the colours.
                let idx = index.get_mut(..n).unwrap_or_default();
                let ts = t.get_mut(..n).unwrap_or_default();
                for (k, v) in ts.iter_mut().enumerate() {
                    *v = t_at(x + k as u32);
                }
                simd::table_indices(ts, idx);
                for (c, &i) in src.iter_mut().zip(idx.iter()) {
                    *c = table.get(i as usize).copied().unwrap_or_default();
                }
            } else {
                for (k, c) in src.iter_mut().enumerate() {
                    *c = color(x + k as u32);
                }
            }
            x += n as u32;
            if opaque {
                chunk.copy_from_slice(src);
                continue;
            }
            // Whether any colour shows, and whether all are opaque: a chunk inside a
            // transparent part of the gradient (a highlight's surroundings) changes nothing.
            let (any, all) = src
                .iter()
                .fold((0_u8, 255_u8), |(any, all), c| (any | c[3], all & c[3]));
            if any == 0 {
                continue;
            }
            if all == 255 {
                chunk.copy_from_slice(src);
            } else {
                simd::blend_over_full(chunk, src);
            }
        }
    }
}

/// How a layer combines with what is under it (planning.md §4: normal, multiply and screen in
/// v1). The formulas are the W3C compositing ones on premultiplied colour, then source-over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlendMode {
    /// Source-over.
    #[default]
    Normal,
    /// `s·d + s·(1 − Da) + d·(1 − Sa)`: darkens.
    Multiply,
    /// `s + d − s·d`: lightens.
    Screen,
}

/// One layer pixel `s` with factor `f` (opacity times mask coverage, 0..=255) onto `d`, rounded
/// once from the exact value. With `s' = s·f/255`:
/// - normal: `s' + d·(1 − Sa')`;
/// - screen: `s' + d − s'·d`;
/// - multiply: `s'·d + s'·(1 − Da) + d·(1 − Sa')`.
///
/// On the alpha channel all three give `Sa' + Da·(1 − Sa')`.
#[inline]
pub(crate) fn blend_layer_pixel(d: &mut [u8; 4], s: [u8; 4], f: u8, mode: BlendMode) {
    let f = f as u32;
    let sa = s[3] as u32;
    if sa == 0 || f == 0 {
        return; // no channel is above alpha: nothing to add, in every mode
    }
    if mode == BlendMode::Normal {
        blend_pixel(d, Premul(s), f as u8);
        return;
    }
    let da = d[3] as u32;
    let inv = 65025 - sa * f;
    for (dc, sc) in d.iter_mut().zip(s) {
        let (sc, dv) = (sc as u32 * f, *dc as u32);
        let n = match mode {
            BlendMode::Screen => sc * (255 - dv.min(255)) + 65025 * dv,
            // On the alpha channel dv = Da, which gives the source-over alpha.
            _ => sc * (255 - da + dv) + dv * inv,
        };
        *dc = div65025(n).min(255) as u8;
    }
}

/// Luma of a premultiplied pixel (so luminance times alpha), with the CSS Masking weights
/// 0.2125, 0.7154, 0.0721 (planning.md D20), in 16-bit fixed point, rounded.
#[inline]
pub(crate) fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((13926 * r as u32 + 46885 * g as u32 + 4725 * b as u32 + 32768) >> 16).min(255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `fill_table_row` before colours were looked up and blended a chunk at a time (M6),
    /// to check against.
    fn fill_table_row_reference(
        row: &mut [u8],
        x0: u32,
        spans: &[Span],
        y: u32,
        shader: &Shader,
        table: &[[u8; 4]; TABLE_SIZE],
    ) {
        let t_at = |x: u32| match *shader {
            Shader::Constant(t) => t,
            Shader::Linear { ax, ay, c } => ax * (x as f32 + 0.5) + (ay * (y as f32 + 0.5) + c),
            Shader::Radial {
                inv,
                focal,
                f,
                c,
                k,
            } => gradient::radial_t(inv, focal, f, c, k, x as f32 + 0.5, y as f32 + 0.5),
        };
        for span in spans {
            let Some((first, px)) = span_pixels(row, x0, span) else {
                continue;
            };
            for (x, p) in (first..).zip(px) {
                let color = table.get(table_index(t_at(x))).copied().unwrap_or_default();
                if span.coverage == 255 && color[3] == 255 {
                    *p = color;
                } else if color[3] != 0 {
                    blend_pixel(p, Premul(color), span.coverage);
                }
            }
        }
    }

    #[test]
    fn fill_table_row_equals_the_pixel_by_pixel_loop() {
        let mut seed = 11_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        let shaders = [
            Shader::Constant(0.4),
            Shader::Linear {
                ax: 0.013,
                ay: -0.004,
                c: 0.1,
            },
            // Right to left, across the table's ends.
            Shader::Linear {
                ax: -0.021,
                ay: 0.002,
                c: 1.4,
            },
            // Slow ones, painted run by run: vertical, and runs of about 9, 20 and 600 pixels
            // each way, across the table's ends.
            Shader::Linear {
                ax: 0.0,
                ay: 0.007,
                c: 0.2,
            },
            Shader::Linear {
                ax: 0.00045,
                ay: -0.004,
                c: -0.02,
            },
            Shader::Linear {
                ax: -0.0002,
                ay: 0.0001,
                c: 1.003,
            },
            Shader::Linear {
                ax: 0.0000065,
                ay: 0.003,
                c: 0.5,
            },
            Shader::Radial {
                inv: lottier_geom::Affine::translate(-60.0, -3.0),
                focal: lottier_geom::Point::new(4.0, 1.0),
                f: lottier_geom::Point::new(4.0, 1.0),
                c: 17.0 - 3600.0,
                k: 1.0 / (3600.0 - 17.0),
            },
        ];
        // Miri runs 20 rounds: the SIMD paths are checked against their scalar versions in
        // `simd`'s tests.
        for round in 0..if cfg!(miri) { 20 } else { 300 } {
            // Opaque, translucent, with transparent entries here and there, and transparent
            // over a whole stretch (a highlight).
            let table: [[u8; 4]; TABLE_SIZE] = core::array::from_fn(|i| {
                let a = match round % 4 {
                    0 => 255,
                    1 => 40 + (i % 200) as u8,
                    2 => [0, 255, 128][i % 3],
                    _ if (100..160).contains(&i) => 60 + (i % 190) as u8,
                    _ => 0,
                };
                let c = |v: u32| (v % 256).min(a as u32) as u8;
                [c(next()), c(next()), c(next()), a]
            });
            let opaque = table.iter().all(|c| c[3] == 255);
            let x0 = next() % 30;
            let width = 1 + next() % 600;
            let mut spans = alloc::vec::Vec::new();
            let mut x = next() % 40;
            while x < x0 + width + 20 {
                let len = 1 + next() % [3, 90, 400][round as usize % 3];
                let coverage = if next() % 3 == 0 {
                    (next() % 255) as u8 + 1
                } else {
                    255
                };
                spans.push(Span { x, len, coverage });
                x += len + next() % 5;
            }
            let row: alloc::vec::Vec<u8> = (0..width * 4).map(|_| next() as u8).collect();
            for shader in &shaders {
                let y = next() % 100;
                let (mut a, mut b) = (row.clone(), row.clone());
                if paints_in_runs(shader) {
                    fill_linear_runs(&mut a, x0, &spans, y, shader, &table);
                } else {
                    fill_table_row(
                        &mut a,
                        x0,
                        &spans,
                        y,
                        shader,
                        &table,
                        opaque,
                        &mut GradientChunk::new(&table),
                    );
                }
                fill_table_row_reference(&mut b, x0, &spans, y, shader, &table);
                assert_eq!(a, b, "round {round}");
            }
        }
    }

    #[test]
    fn run_end_finds_the_first_pixel_of_another_index_from_any_guess() {
        let mut seed = 5_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        for _ in 0..400 {
            // A monotonic step function over `0..len`: index `k` from `steps[k]`, rising or
            // falling.
            let len = 1 + next() % 40;
            let mut steps: alloc::vec::Vec<u32> = (0..next() % 6).map(|_| next() % len).collect();
            steps.sort_unstable();
            let falling = next() % 2 == 0;
            let index = |x: u32| {
                let k = steps.iter().filter(|&&s| s <= x).count();
                if falling { 100 - k } else { k }
            };
            for x in 0..len {
                let i = index(x);
                let want = (x + 1..len).find(|&e| index(e) != i).unwrap_or(len);
                let want_i = if want < len { index(want) } else { i };
                for guess in x + 1..=len {
                    assert_eq!(run_end(x, len, i, guess, &index), (want, want_i));
                }
            }
        }
    }

    #[test]
    fn layer_blends_equal_rounded_f64_formulas() {
        let modes = [BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen];
        let pix = |c: u8, a: u8| [c.min(a), (c / 2).min(a), a.saturating_sub(c / 3), a];
        for mode in modes {
            for sa in (0..=255_u8).step_by(15).chain([1, 254]) {
                for da in (0..=255_u8).step_by(17).chain([1, 254]) {
                    for (sc, dc) in [(0, 0), (255, 255), (90, 200), (200, 37), (128, 128)] {
                        for f in [0_u8, 1, 77, 128, 254, 255] {
                            let (s, d0) = (pix(sc, sa), pix(dc, da));
                            let mut d = d0;
                            blend_layer_pixel(&mut d, s, f, mode);
                            let k = f as f64 / 255.0;
                            let (sa_, da_) = (s[3] as f64 * k / 255.0, d0[3] as f64 / 255.0);
                            for ch in 0..4 {
                                let (sv, dv) = (s[ch] as f64 * k, d0[ch] as f64);
                                let want = match mode {
                                    BlendMode::Normal => sv + dv * (1.0 - sa_),
                                    BlendMode::Screen => sv + dv - sv * dv / 255.0,
                                    BlendMode::Multiply => {
                                        sv * dv / 255.0 + sv * (1.0 - da_) + dv * (1.0 - sa_)
                                    }
                                };
                                assert_eq!(
                                    d[ch],
                                    want.round() as u8,
                                    "{mode:?} s {s:?} d {d0:?} f {f} channel {ch}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn luma_matches_css_weights() {
        let (mut off, mut n) = (0, 0);
        for r in (0..=255_u8).step_by(3) {
            for g in (0..=255_u8).step_by(5) {
                for b in (0..=255_u8).step_by(7) {
                    let want = 0.2125 * r as f64 + 0.7154 * g as f64 + 0.0721 * b as f64;
                    let d = (luma(r, g, b) as i32 - want.round() as i32).abs();
                    assert!(d <= 1, "{r} {g} {b}");
                    off += d;
                    n += 1;
                }
            }
        }
        // 16-bit weights differ from the exact ones by under 0.003 per value, so only results
        // that close to a rounding boundary land on the other side.
        assert!(off * 100 < n, "{off} of {n} values off by one");
        assert_eq!(luma(255, 255, 255), 255);
        assert_eq!(luma(0, 0, 0), 0);
    }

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

    /// `fill_solid_row` as it is, kept here as it was when [`fill_opaque_row`] was added (M6,
    /// D1i), to check against.
    fn fill_solid_row_reference(row: &mut [u8], x0: u32, spans: &[Span], color: Premul) {
        if color.0[3] == 0 {
            return;
        }
        for span in spans {
            let Some((_, px)) = span_pixels(row, x0, span) else {
                continue;
            };
            if span.coverage == 255 {
                if color.0[3] == 255 {
                    px.fill(color.0);
                } else {
                    simd::blend_solid_full(px, color.0);
                }
            } else {
                for p in px {
                    blend_pixel(p, color, span.coverage);
                }
            }
        }
    }

    /// Every channel value of an opaque colour, over every destination value, at every partial
    /// coverage, each channel in every lane: [`simd::blend_opaque_partial`] (what this build
    /// runs) gives what `blend_pixel` gives. 16.7 M pixels: too slow for Miri, which checks the
    /// SIMD versions against the scalar one in `simd`'s tests.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn opaque_partial_equals_blend_pixel() {
        for c in 0..255_u8 {
            for s in 0..=255_u8 {
                let color = [s, 255 - s, s ^ 0x5a, 255];
                let dst: alloc::vec::Vec<[u8; 4]> = (0..=255_u8)
                    .map(|d| [d, d ^ 0xa5, 255 - d, d.rotate_left(3)])
                    .collect();
                let mut got = dst.clone();
                simd::blend_opaque_partial(&mut got, color, c);
                for (g, mut want) in got.into_iter().zip(dst) {
                    blend_pixel(&mut want, Premul(color), c);
                    assert_eq!(g, want, "colour {color:?} at {c}");
                }
            }
        }
    }

    #[test]
    fn fill_opaque_row_equals_fill_solid_row() {
        let mut seed = 3_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 8
        };
        // Miri runs a few dozen rows: the SIMD blend itself is checked in `simd`'s tests.
        let rounds = if cfg!(miri) { 40 } else { 2000 };
        for round in 0..rounds {
            let a = match round % 4 {
                0 | 1 => 255,
                2 => 1 + (next() % 254) as u8,
                _ => 0,
            };
            let ch = |v: u32| (v % 256).min(a as u32) as u8;
            let color = Premul([ch(next()), ch(next()), ch(next()), a]);
            let x0 = next() % 30;
            let width = 1 + next() % 300;
            let mut spans = alloc::vec::Vec::new();
            let mut x = next() % 40;
            while x < x0 + width + 20 {
                let len = 1 + next() % [1, 3, 60][round % 3];
                let coverage = if next() % 2 == 0 { next() as u8 } else { 255 };
                spans.push(Span { x, len, coverage });
                x += len + next() % 3;
            }
            let row: alloc::vec::Vec<u8> = (0..width * 4).map(|_| next() as u8).collect();
            let (mut got, mut want) = (row.clone(), row);
            if color.0[3] == 255 {
                fill_opaque_row(&mut got, x0, &spans, color.0);
            } else {
                fill_solid_row(&mut got, x0, &spans, color);
            }
            fill_solid_row_reference(&mut want, x0, &spans, color);
            assert_eq!(got, want, "round {round}");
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
        fill_solid_row(&mut row, 0, &spans, Premul([255, 0, 0, 255]));
        assert_eq!(&row[0..4], &[0, 0, 0, 0]);
        assert_eq!(&row[4..12], &[255, 0, 0, 255, 255, 0, 0, 255]);
        assert_eq!(&row[12..16], &[0, 0, 0, 0]);
        assert_eq!(&row[16..24], &[128, 0, 0, 128, 128, 0, 0, 128]);
        // A span entirely past the row does nothing.
        fill_solid_row(
            &mut row,
            0,
            &[Span {
                x: 40,
                len: 2,
                coverage: 255,
            }],
            Premul([9; 4]),
        );
    }

    #[test]
    fn row_starting_mid_surface_cuts_spans_on_both_sides() {
        // The row holds surface columns 10..14.
        let mut row = [0_u8; 4 * 4];
        let spans = [
            Span {
                x: 2,
                len: 3,
                coverage: 255,
            }, // before the row
            Span {
                x: 8,
                len: 3,
                coverage: 255,
            }, // ends at column 10: one pixel
            Span {
                x: 13,
                len: 5,
                coverage: 128,
            }, // starts at the last pixel
        ];
        fill_solid_row(&mut row, 10, &spans, Premul([255, 0, 0, 255]));
        assert_eq!(
            row,
            [255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 128]
        );
        let mut px = [0_u8; 8];
        assert!(
            span_pixels(
                &mut px,
                10,
                &Span {
                    x: 0,
                    len: 5,
                    coverage: 1
                }
            )
            .is_none()
        );
        assert!(
            span_pixels(
                &mut px,
                10,
                &Span {
                    x: 12,
                    len: 5,
                    coverage: 1
                }
            )
            .is_none()
        );
    }
}
