//! Coverage kept from frame to frame (planning-render.md B2, RD7, RD8).
//!
//! Three kinds of coverage are kept, each in slots by position in the frame:
//! - **drawings**: slot `n` is the frame's `n`-th fill or stroke command (culled ones count
//!   too). It keeps the coverage with what made it: the path (in path space), the transform,
//!   the fill rule or stroke style, and the surface size; and, when the drawing is clipped, the
//!   coverage cut by the clip with the clip's stamp;
//! - **clips**: slot `n` is the `n`-th clip (the viewport's first, then each `PushClip`). It
//!   keeps the coverage after the clip around it is applied, with the path, transform, size and
//!   the stamp of the clip around it, and has a stamp of its own that changes whenever its
//!   coverage does: what depends on a clip compares stamps instead of coverage;
//! - **masks**: slot `n` is the `n`-th layer with masks. It keeps their combined coverage with
//!   every mask's fields and path, and the size.
//!
//! When a slot's next use is exactly the same (compared with `==`), it takes the kept coverage
//! instead of rasterizing (and combining) again, so a kept coverage is always what the work
//! would give. Static content, and animated properties holding still between keyframes, cost
//! a comparison. rlottie does the same per drawable.
//!
//! Each slot's buffers grow to the largest coverage it sees, so once an animation has played
//! through, playing it again allocates nothing. A layer coming into or leaving its range moves
//! what comes after it to other slots: that is done again for one frame, and kept from the
//! next.
//!
//! Memory is capped at [`MAX_BYTES`] per player over all three: a slot that would go past it
//! gives its memory back after use and keeps nothing (only a player over the cap then
//! allocates in steady state).

use alloc::vec::Vec;

use lottier_geom::{Affine, Path, StrokeStyle};
use lottier_raster::{FillRule, MaskMode, MaskOp, Spans};

use crate::scene::display::Mask;

/// The most coverage bytes (spans and row indices) kept per player. A full-surface fill at
/// 512 px takes about 6 KB; a typical corpus drawing a few KB.
pub(crate) const MAX_BYTES: usize = 8 << 20;

/// What a drawing's coverage was rasterized from, besides the path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    /// A fill with this rule.
    Fill(FillRule),
    /// A stroke with this style, outlined then filled non-zero.
    Stroke(StrokeStyle),
}

/// A clip's coverage and its stamp, for what it cuts.
#[derive(Clone, Copy)]
pub(crate) struct Clip<'a> {
    pub(crate) spans: &'a Spans,
    pub(crate) stamp: u64,
}

/// The bytes kept, over every slot.
#[derive(Debug, Default)]
pub(crate) struct Budget {
    bytes: usize,
}

impl Budget {
    /// Counts `spans` for a slot that counted `*held` so far; false when that goes past the
    /// cap, and the slot should give its memory back (then counted as 0).
    fn update(&mut self, held: &mut usize, spans: &[&Spans]) -> bool {
        let bytes = spans.iter().map(|s| coverage_bytes(s)).sum();
        self.bytes = self.bytes - *held + bytes;
        *held = bytes;
        if self.bytes > MAX_BYTES {
            self.bytes -= bytes;
            *held = 0;
            return false;
        }
        true
    }

    /// Bytes kept.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
}

// ---------------------------------------------------------------------------------------------
// Drawings.

#[derive(Debug)]
struct DrawEntry {
    kind: Kind,
    transform: Affine,
    width: u32,
    height: u32,
    path: Path,
    spans: Spans,
    /// `spans` cut by the clip of stamp `clip_stamp`; 0 when there is none.
    clipped: Spans,
    clip_stamp: u64,
    /// Whether `spans` holds the coverage of the rest.
    valid: bool,
    bytes: usize,
}

/// The kept coverage of each drawing slot.
#[derive(Debug, Default)]
pub(crate) struct Draws {
    entries: Vec<DrawEntry>,
    /// Where drawings go past the cap.
    scratch: Spans,
    scratch_clipped: Spans,
}

impl Draws {
    /// The coverage of the drawing in `slot`, cut by `clip` when there is one: kept, or made by
    /// `raster` (which rasterizes the drawing into the buffer it is given). Call
    /// [`Draws::done`] once it has been used.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn coverage(
        &mut self,
        slot: usize,
        kind: Kind,
        transform: &Affine,
        w: u32,
        h: u32,
        path: &Path,
        clip: Option<Clip<'_>>,
        raster: impl FnOnce(&mut Spans),
    ) -> &Spans {
        if self.entries.len() <= slot {
            self.entries.resize_with(slot + 1, || DrawEntry {
                kind: Kind::Fill(FillRule::NonZero),
                transform: Affine::IDENTITY,
                width: 0,
                height: 0,
                path: Path::new(),
                spans: Spans::new(),
                clipped: Spans::new(),
                clip_stamp: 0,
                valid: false,
                bytes: 0,
            });
        }
        let Some(e) = self.entries.get_mut(slot) else {
            raster(&mut self.scratch);
            return match clip {
                Some(c) => {
                    let op = MaskOp::new(MaskMode::Intersect);
                    self.scratch
                        .combine(c.spans, op, w, h, &mut self.scratch_clipped);
                    &self.scratch_clipped
                }
                None => &self.scratch,
            };
        };
        let hit = e.valid
            && e.kind == kind
            && e.transform == *transform
            && e.width == w
            && e.height == h
            && e.path == *path;
        if !hit {
            e.kind = kind;
            e.transform = *transform;
            e.width = w;
            e.height = h;
            e.path.clear();
            e.path.extend_transformed(path, &Affine::IDENTITY);
            raster(&mut e.spans);
            e.clip_stamp = 0;
            // Valid once `done` has counted it.
            e.valid = false;
        }
        match clip {
            Some(c) => {
                if e.clip_stamp != c.stamp || !hit {
                    let op = MaskOp::new(MaskMode::Intersect);
                    e.spans.combine(c.spans, op, w, h, &mut e.clipped);
                    e.clip_stamp = c.stamp;
                }
                &e.clipped
            }
            None => &e.spans,
        }
    }

    /// After [`Draws::coverage`] for `slot`, once the coverage has been used: keeps it, counted
    /// against the cap, or gives the slot's memory back past it.
    pub(crate) fn done(&mut self, slot: usize, budget: &mut Budget) {
        let Some(e) = self.entries.get_mut(slot) else {
            return;
        };
        let clipped: &[&Spans] = if e.clip_stamp != 0 {
            &[&e.spans, &e.clipped]
        } else {
            &[&e.spans]
        };
        if budget.update(&mut e.bytes, clipped) {
            e.valid = true;
        } else {
            e.valid = false;
            e.clip_stamp = 0;
            e.spans = Spans::new();
            e.clipped = Spans::new();
            e.path = Path::new();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Clips.

#[derive(Debug)]
struct ClipEntry {
    transform: Affine,
    width: u32,
    height: u32,
    path: Path,
    /// The stamp of the clip around it; 0 for none.
    parent: u64,
    spans: Spans,
    stamp: u64,
    valid: bool,
    bytes: usize,
}

/// The kept coverage of each clip slot, and the stamps.
#[derive(Debug, Default)]
pub(crate) struct Clips {
    entries: Vec<ClipEntry>,
    /// The last stamp handed out; stamps start at 1 (0 is "no clip").
    stamp: u64,
}

impl Clips {
    /// The clip in `slot`, inside the clip of stamp `parent` (0 for none): when kept, its
    /// coverage is copied into `out` and its stamp returned; otherwise `make` builds the
    /// coverage into `out`, it is kept, and a new stamp returned.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn clip(
        &mut self,
        budget: &mut Budget,
        slot: usize,
        path: &Path,
        transform: &Affine,
        w: u32,
        h: u32,
        parent: u64,
        out: &mut Spans,
        make: impl FnOnce(&mut Spans),
    ) -> u64 {
        if self.entries.len() <= slot {
            self.entries.resize_with(slot + 1, || ClipEntry {
                transform: Affine::IDENTITY,
                width: 0,
                height: 0,
                path: Path::new(),
                parent: 0,
                spans: Spans::new(),
                stamp: 0,
                valid: false,
                bytes: 0,
            });
        }
        self.stamp += 1;
        let fresh = self.stamp;
        let Some(e) = self.entries.get_mut(slot) else {
            make(out);
            return fresh;
        };
        if e.valid
            && e.transform == *transform
            && e.width == w
            && e.height == h
            && e.parent == parent
            && e.path == *path
        {
            out.copy_from(&e.spans);
            return e.stamp;
        }
        make(out);
        e.transform = *transform;
        e.width = w;
        e.height = h;
        e.parent = parent;
        e.path.clear();
        e.path.extend_transformed(path, &Affine::IDENTITY);
        e.spans.copy_from(out);
        e.stamp = fresh;
        e.valid = budget.update(&mut e.bytes, &[&e.spans]);
        if !e.valid {
            e.spans = Spans::new();
            e.path = Path::new();
        }
        fresh
    }
}

// ---------------------------------------------------------------------------------------------
// Masks.

#[derive(Debug, Default)]
struct MaskEntry {
    full: bool,
    width: u32,
    height: u32,
    /// The masks, their `path` fields set to 0 (an index into the list, not their shape).
    masks: Vec<Mask>,
    /// Their paths, in order; only the first `masks.len()` are in use.
    paths: Vec<Path>,
    spans: Spans,
    valid: bool,
    bytes: usize,
}

/// The kept coverage of each masked layer.
#[derive(Debug, Default)]
pub(crate) struct Masks {
    entries: Vec<MaskEntry>,
}

/// A layer's masks as the cache compares them: whether the coverage starts full, and each mask
/// with its path.
#[derive(Clone, Copy)]
pub(crate) struct MaskKey<'a> {
    pub(crate) full: bool,
    pub(crate) masks: &'a [Mask],
    pub(crate) path: &'a dyn Fn(u32) -> Option<&'a Path>,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl Masks {
    /// The kept coverage of `slot` when it was made from exactly `key`.
    pub(crate) fn get(&self, slot: usize, key: MaskKey<'_>) -> Option<&Spans> {
        let e = self.entries.get(slot)?;
        let empty = Path::new();
        let same = e.valid
            && e.full == key.full
            && e.width == key.width
            && e.height == key.height
            && e.masks.len() == key.masks.len()
            && key
                .masks
                .iter()
                .zip(e.masks.iter().zip(&e.paths))
                .all(|(m, (km, kp))| {
                    Mask { path: 0, ..*m } == *km && (key.path)(m.path).unwrap_or(&empty) == kp
                });
        same.then_some(&e.spans)
    }

    /// Keeps `spans` as the coverage of `slot`, made from `key`; false past the cap (nothing is
    /// kept).
    pub(crate) fn store(
        &mut self,
        budget: &mut Budget,
        slot: usize,
        key: MaskKey<'_>,
        spans: &Spans,
    ) -> bool {
        if self.entries.len() <= slot {
            self.entries.resize_with(slot + 1, MaskEntry::default);
        }
        let Some(e) = self.entries.get_mut(slot) else {
            return false;
        };
        e.full = key.full;
        e.width = key.width;
        e.height = key.height;
        e.masks.clear();
        e.masks
            .extend(key.masks.iter().map(|m| Mask { path: 0, ..*m }));
        if e.paths.len() < key.masks.len() {
            e.paths.resize_with(key.masks.len(), Path::new);
        }
        for (m, kp) in key.masks.iter().zip(&mut e.paths) {
            kp.clear();
            if let Some(p) = (key.path)(m.path) {
                kp.extend_transformed(p, &Affine::IDENTITY);
            }
        }
        e.spans.copy_from(spans);
        e.valid = budget.update(&mut e.bytes, &[&e.spans]);
        if !e.valid {
            e.spans = Spans::new();
            e.masks = Vec::new();
            e.paths = Vec::new();
        }
        e.valid
    }

    /// The coverage of `slot`, whatever it was made from.
    pub(crate) fn spans(&self, slot: usize) -> Option<&Spans> {
        self.entries.get(slot).map(|e| &e.spans)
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
    use crate::scene::display::MaskMode as SceneMode;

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
    const ID: Affine = Affine::IDENTITY;

    fn fill(p: &Path, m: &Affine, w: u32) -> Spans {
        let mut s = Spans::new();
        Rasterizer::default().fill(p, m, FillRule::NonZero, w, 64, &mut s);
        s
    }

    fn same(a: &Spans, b: &Spans) -> bool {
        a.span_count() == b.span_count() && (0..64).all(|y| a.row(y) == b.row(y))
    }

    /// Draws `paths` as one frame, path `n` in slot `n`, cut by `clip` when given; true for
    /// each one whose coverage was kept. Every coverage is checked against fresh work.
    fn frame(c: &mut Draws, b: &mut Budget, paths: &[&Path], clip: Option<Clip<'_>>) -> Vec<bool> {
        let mut hits = Vec::new();
        for (slot, p) in paths.iter().enumerate() {
            let mut rastered = false;
            let cov = c.coverage(slot, FILL, &ID, 64, 64, p, clip, |s| {
                rastered = true;
                Rasterizer::default().fill(p, &ID, FillRule::NonZero, 64, 64, s);
            });
            let mut want = fill(p, &ID, 64);
            if let Some(clip) = clip {
                let mut cut = Spans::new();
                want.combine(
                    clip.spans,
                    MaskOp::new(MaskMode::Intersect),
                    64,
                    64,
                    &mut cut,
                );
                want = cut;
            }
            assert!(same(cov, &want));
            c.done(slot, b);
            hits.push(!rastered);
        }
        hits
    }

    #[test]
    fn the_same_drawing_again_is_kept() {
        let (mut c, mut b) = (Draws::default(), Budget::default());
        let (p, q) = (square(1.0, 10.0), square(20.0, 5.5));
        assert_eq!(frame(&mut c, &mut b, &[&p, &q], None), [false, false]);
        assert_eq!(frame(&mut c, &mut b, &[&p, &q], None), [true, true]);
        assert_eq!(frame(&mut c, &mut b, &[&p, &q], None), [true, true]);
    }

    #[test]
    fn a_changed_drawing_is_rasterized_again_in_its_slot() {
        let (mut c, mut b) = (Draws::default(), Budget::default());
        let q = square(20.0, 5.0);
        for k in 0..5 {
            let p = square(1.0 + k as f32 * 0.5, 10.0);
            assert_eq!(frame(&mut c, &mut b, &[&p, &q], None), [false, k > 0]);
        }
        assert_eq!(c.entries.len(), 2);
    }

    #[test]
    fn a_drawing_coming_or_going_costs_one_frame() {
        let (mut c, mut b) = (Draws::default(), Budget::default());
        let (p, q, d, t) = (
            square(1.0, 10.0),
            square(20.0, 5.0),
            square(40.0, 3.0),
            square(5.0, 30.0),
        );
        frame(&mut c, &mut b, &[&p, &q, &d], None);
        // Everything after the new drawing moved to another slot.
        assert_eq!(frame(&mut c, &mut b, &[&t, &p, &q, &d], None), [false; 4]);
        assert_eq!(frame(&mut c, &mut b, &[&t, &p, &q, &d], None), [true; 4]);
        assert_eq!(
            frame(&mut c, &mut b, &[&t, &p, &d], None),
            [true, true, false]
        );
        assert_eq!(frame(&mut c, &mut b, &[&t, &p, &d], None), [true; 3]);
    }

    #[test]
    fn another_surface_size_or_transform_is_not_kept() {
        let (mut c, mut b) = (Draws::default(), Budget::default());
        let p = square(1.0, 10.0);
        let others = [
            (FILL, Affine::translate(0.5, 0.0), 64),
            (FILL, ID, 32),
            (Kind::Fill(FillRule::EvenOdd), ID, 64),
        ];
        for (kind, m, w) in others {
            frame(&mut c, &mut b, &[&p], None);
            let mut rastered = false;
            c.coverage(0, kind, &m, w, 64, &p, None, |s| {
                rastered = true;
                s.clear();
            });
            c.done(0, &mut b);
            assert!(rastered);
        }
    }

    #[test]
    fn a_clipped_drawing_keeps_its_cut_until_the_clip_changes() {
        let (mut c, mut b) = (Draws::default(), Budget::default());
        let p = square(1.0, 30.0);
        let (c1, c2) = (
            fill(&square(10.0, 40.0), &ID, 64),
            fill(&square(0.0, 12.5), &ID, 64),
        );
        let one = Clip {
            spans: &c1,
            stamp: 1,
        };
        let two = Clip {
            spans: &c2,
            stamp: 2,
        };
        // `frame` checks each result against a fresh cut.
        frame(&mut c, &mut b, &[&p], Some(one));
        assert_eq!(frame(&mut c, &mut b, &[&p], Some(one)), [true]);
        assert_eq!(frame(&mut c, &mut b, &[&p], Some(two)), [true]);
        assert_eq!(frame(&mut c, &mut b, &[&p], None), [true]);
        assert_eq!(frame(&mut c, &mut b, &[&p], Some(one)), [true]);
    }

    #[test]
    fn a_clip_keeps_its_stamp_while_it_and_its_parent_hold_still() {
        let (mut c, mut b) = (Clips::default(), Budget::default());
        let (p, q) = (square(1.0, 30.0), square(2.0, 30.0));
        let mut out = Spans::new();
        let mut run = |c: &mut Clips, p: &Path, parent: u64| {
            let mut made = false;
            let stamp = c.clip(&mut b, 1, p, &ID, 64, 64, parent, &mut out, |o| {
                made = true;
                Rasterizer::default().fill(p, &ID, FillRule::NonZero, 64, 64, o);
            });
            assert!(same(&out, &fill(p, &ID, 64)));
            (stamp, made)
        };
        let (s1, made) = run(&mut c, &p, 0);
        assert!(made && s1 != 0);
        assert_eq!(run(&mut c, &p, 0), (s1, false));
        let (s2, made) = run(&mut c, &q, 0);
        assert!(made && s2 != s1);
        let (s3, made) = run(&mut c, &q, 7);
        assert!(made && s3 != s2, "another parent is another clip");
        assert_eq!(run(&mut c, &q, 7), (s3, false));
    }

    #[test]
    fn masks_are_kept_while_every_mask_and_path_holds_still() {
        let (mut c, mut b) = (Masks::default(), Budget::default());
        let paths = [square(1.0, 30.0), square(5.0, 10.0), square(6.0, 10.0)];
        let path = |k: u32| paths.get(k as usize);
        let mask = |path: u32, opacity: f32| Mask {
            path,
            transform: ID,
            mode: SceneMode::Add,
            opacity,
            inverted: false,
            expansion: 0.0,
        };
        let a = [mask(0, 1.0), mask(1, 0.5)];
        let key = |masks| MaskKey {
            full: false,
            masks,
            path: &path,
            width: 64,
            height: 64,
        };
        let made = fill(&paths[0], &ID, 64);
        assert!(c.get(0, key(&a)).is_none());
        assert!(c.store(&mut b, 0, key(&a), &made));
        assert!(same(c.get(0, key(&a)).unwrap(), &made));
        // The same masks with their paths at other indices in the list.
        let moved = [mask(0, 1.0), Mask { path: 1, ..a[1] }];
        assert!(c.get(0, key(&moved)).is_some());
        let others = [
            [mask(0, 1.0), mask(1, 0.6)],
            [mask(0, 1.0), mask(2, 0.5)],
            [mask(1, 1.0), mask(0, 0.5)],
        ];
        for other in &others {
            assert!(c.get(0, key(other)).is_none());
        }
        assert!(c.get(0, key(&a[..1])).is_none());
        assert!(
            c.get(
                0,
                MaskKey {
                    full: true,
                    ..key(&a)
                }
            )
            .is_none()
        );
        assert!(
            c.get(
                0,
                MaskKey {
                    width: 32,
                    ..key(&a)
                }
            )
            .is_none()
        );
    }

    #[test]
    fn the_cap_bounds_what_is_kept() {
        let (mut c, mut b) = (Draws::default(), Budget::default());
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
        let mut r = Rasterizer::default();
        for _ in 0..2 {
            for (slot, p) in paths.iter().enumerate() {
                c.coverage(slot, FILL, &ID, 4096, 4096, p, None, |s| {
                    r.fill(p, &ID, FillRule::NonZero, 4096, 4096, s);
                });
                c.done(slot, &mut b);
            }
            assert!(b.bytes() <= MAX_BYTES, "{} bytes kept", b.bytes());
        }
    }
}
