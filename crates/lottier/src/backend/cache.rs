//! Coverage kept from frame to frame (planning-render.md B2, RD7).
//!
//! Each fill or stroke command keeps its coverage in a slot, with what made it: the path (in
//! path space), the transform, the fill rule or stroke style, and the surface size. When the
//! next frame's command in the same slot is exactly the same (compared with `==`, so a kept
//! coverage is always what rasterizing would give), it takes that coverage instead of
//! rasterizing again: static layers, and animated properties holding still between keyframes,
//! cost a path comparison. rlottie does the same per drawable.
//!
//! Slot `n` belongs to the frame's `n`-th fill or stroke command (culled ones count too), as a
//! gradient table belongs to the `n`-th gradient. Its buffers grow to the largest drawing it
//! sees, so once an animation has played through, playing it again allocates nothing. A layer
//! coming into or leaving its range moves the drawings after it to other slots: they are
//! rasterized again for that frame, and kept from the next.
//!
//! Memory is capped at [`MAX_BYTES`] of kept coverage per player: a slot that would go past it
//! gives its memory back and keeps nothing.

use alloc::vec::Vec;

use lottier_geom::{Affine, Path, StrokeStyle};
use lottier_raster::{FillRule, Spans};

/// The most coverage bytes (spans and row indices) kept per player. A full-surface fill at
/// 512 px takes about 6 KB; a typical corpus drawing a few KB.
pub(crate) const MAX_BYTES: usize = 8 << 20;

/// What a coverage was rasterized from, besides the path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    /// A fill with this rule.
    Fill(FillRule),
    /// A stroke with this style, outlined then filled non-zero.
    Stroke(StrokeStyle),
}

/// One slot.
#[derive(Debug)]
struct Entry {
    kind: Kind,
    transform: Affine,
    width: u32,
    height: u32,
    path: Path,
    spans: Spans,
    /// Whether `spans` holds the coverage of the rest.
    valid: bool,
    /// Bytes counted against [`MAX_BYTES`] for `spans`.
    bytes: usize,
}

/// The coverage of one drawing, from [`CoverageCache::get`].
pub(crate) enum Lookup<'a> {
    /// Kept from an earlier frame: use it as it is.
    Hit(&'a Spans),
    /// Not kept: rasterize into it, then call [`CoverageCache::done`] with the same slot.
    Miss(&'a mut Spans),
}

/// The kept coverage of each slot.
#[derive(Debug, Default)]
pub(crate) struct CoverageCache {
    entries: Vec<Entry>,
    /// Bytes counted for every slot.
    bytes: usize,
    /// Where drawings go past the cap.
    scratch: Spans,
}

impl CoverageCache {
    /// The coverage for slot `slot`: kept, or a buffer to rasterize the drawing into.
    pub(crate) fn get(
        &mut self,
        slot: usize,
        kind: Kind,
        transform: &Affine,
        w: u32,
        h: u32,
        path: &Path,
    ) -> Lookup<'_> {
        let hit = self.entries.get(slot).is_some_and(|e| {
            e.valid
                && e.kind == kind
                && e.transform == *transform
                && e.width == w
                && e.height == h
                && e.path == *path
        });
        if hit {
            return match self.entries.get(slot) {
                Some(e) => Lookup::Hit(&e.spans),
                None => Lookup::Miss(&mut self.scratch),
            };
        }
        if self.entries.len() <= slot && self.bytes < MAX_BYTES {
            self.entries.resize_with(slot + 1, || Entry {
                kind: Kind::Fill(FillRule::NonZero),
                transform: Affine::IDENTITY,
                width: 0,
                height: 0,
                path: Path::new(),
                spans: Spans::new(),
                valid: false,
                bytes: 0,
            });
        }
        let Some(e) = self.entries.get_mut(slot) else {
            return Lookup::Miss(&mut self.scratch);
        };
        e.kind = kind;
        e.transform = *transform;
        e.width = w;
        e.height = h;
        e.path.clear();
        e.path.extend_transformed(path, &Affine::IDENTITY);
        // Valid once `done` has counted it.
        e.valid = false;
        Lookup::Miss(&mut e.spans)
    }

    /// After a miss on `slot`, once the coverage is rasterized and used: keeps it, counted
    /// against the cap. Past the cap the slot gives its memory back instead (it then allocates
    /// each frame it is drawn: only a player over the cap does).
    pub(crate) fn done(&mut self, slot: usize) {
        let Some(e) = self.entries.get_mut(slot) else {
            return;
        };
        let bytes = coverage_bytes(&e.spans);
        self.bytes = self.bytes - e.bytes + bytes;
        e.bytes = bytes;
        e.valid = true;
        if self.bytes > MAX_BYTES {
            self.bytes -= e.bytes;
            e.bytes = 0;
            e.valid = false;
            e.spans = Spans::new();
            e.path = Path::new();
        }
    }

    /// Bytes of coverage kept.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Roughly what a coverage takes: its spans and row indices.
fn coverage_bytes(s: &Spans) -> usize {
    let rows = (s.y_end() - s.y_start()) as usize + 1;
    s.span_count() * core::mem::size_of::<lottier_raster::Span>() + rows * 4
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use lottier_geom::Point;
    use lottier_raster::Rasterizer;

    use super::*;

    fn square(x: f32, size: f32) -> Path {
        let mut p = Path::new();
        p.move_to(Point::new(x, 0.0));
        p.line_to(Point::new(x + size, 0.0));
        p.line_to(Point::new(x + size, size));
        p.line_to(Point::new(x, size));
        p.close();
        p
    }

    const FILL: Kind = Kind::Fill(FillRule::NonZero);

    /// Draws `paths` as one frame, path `n` in slot `n`; true for each one whose coverage was
    /// kept.
    fn frame(cache: &mut CoverageCache, raster: &mut Rasterizer, paths: &[&Path]) -> Vec<bool> {
        let mut hits = Vec::new();
        for (slot, p) in paths.iter().enumerate() {
            match cache.get(slot, FILL, &Affine::IDENTITY, 64, 64, p) {
                Lookup::Hit(s) => {
                    // What it keeps is what rasterizing gives.
                    let mut fresh = Spans::new();
                    raster.fill(p, &Affine::IDENTITY, FillRule::NonZero, 64, 64, &mut fresh);
                    assert_eq!(s.span_count(), fresh.span_count());
                    for y in 0..64 {
                        assert_eq!(s.row(y), fresh.row(y));
                    }
                    hits.push(true);
                }
                Lookup::Miss(s) => {
                    raster.fill(p, &Affine::IDENTITY, FillRule::NonZero, 64, 64, s);
                    cache.done(slot);
                    hits.push(false);
                }
            }
        }
        hits
    }

    #[test]
    fn the_same_drawing_again_is_kept() {
        let (mut c, mut r) = (CoverageCache::default(), Rasterizer::default());
        let (a, b) = (square(1.0, 10.0), square(20.0, 5.5));
        assert_eq!(frame(&mut c, &mut r, &[&a, &b]), [false, false]);
        assert_eq!(frame(&mut c, &mut r, &[&a, &b]), [true, true]);
        assert_eq!(frame(&mut c, &mut r, &[&a, &b]), [true, true]);
    }

    #[test]
    fn a_changed_drawing_is_rasterized_again_in_its_entry() {
        let (mut c, mut r) = (CoverageCache::default(), Rasterizer::default());
        let b = square(20.0, 5.0);
        for k in 0..5 {
            let a = square(1.0 + k as f32 * 0.5, 10.0);
            let hits = frame(&mut c, &mut r, &[&a, &b]);
            assert_eq!(hits, [false, k > 0]);
        }
        assert_eq!(c.entries.len(), 2);
    }

    #[test]
    fn a_drawing_coming_or_going_costs_one_frame() {
        let (mut c, mut r) = (CoverageCache::default(), Rasterizer::default());
        let (a, b, d, t) = (
            square(1.0, 10.0),
            square(20.0, 5.0),
            square(40.0, 3.0),
            square(5.0, 30.0),
        );
        frame(&mut c, &mut r, &[&a, &b, &d]);
        // Everything after the new drawing moved to another slot.
        assert_eq!(frame(&mut c, &mut r, &[&t, &a, &b, &d]), [false; 4]);
        assert_eq!(frame(&mut c, &mut r, &[&t, &a, &b, &d]), [true; 4]);
        assert_eq!(frame(&mut c, &mut r, &[&t, &a, &d]), [true, true, false]);
        assert_eq!(frame(&mut c, &mut r, &[&t, &a, &d]), [true; 3]);
    }

    #[test]
    fn another_surface_size_or_transform_is_not_kept() {
        let (mut c, mut r) = (CoverageCache::default(), Rasterizer::default());
        let a = square(1.0, 10.0);
        let others = [
            (FILL, Affine::IDENTITY, 32),
            (FILL, Affine::translate(0.5, 0.0), 64),
            (Kind::Fill(FillRule::EvenOdd), Affine::IDENTITY, 64),
        ];
        for (kind, m, w) in others {
            frame(&mut c, &mut r, &[&a]);
            assert!(matches!(c.get(0, kind, &m, w, 64, &a), Lookup::Miss(_)));
        }
    }

    #[test]
    fn the_cap_bounds_what_is_kept() {
        let (mut c, mut r) = (CoverageCache::default(), Rasterizer::default());
        // Diagonal stripes at 4096 px: thousands of spans each, so a few dozen fill the cap.
        let stripe = |k: usize| {
            let mut p = Path::new();
            let x = k as f32 * 0.37;
            p.move_to(Point::new(x, 0.0));
            p.line_to(Point::new(x + 4096.0, 4096.0));
            p.line_to(Point::new(x + 4090.0, 4096.0));
            p.line_to(Point::new(x - 6.0, 0.0));
            p.close();
            p
        };
        let paths: Vec<Path> = (0..200).map(stripe).collect();
        for _ in 0..2 {
            for (slot, p) in paths.iter().enumerate() {
                if let Lookup::Miss(s) = c.get(slot, FILL, &Affine::IDENTITY, 4096, 4096, p) {
                    r.fill(p, &Affine::IDENTITY, FillRule::NonZero, 4096, 4096, s);
                    c.done(slot);
                }
            }
            assert!(c.bytes() <= MAX_BYTES, "{} bytes kept", c.bytes());
        }
    }
}
