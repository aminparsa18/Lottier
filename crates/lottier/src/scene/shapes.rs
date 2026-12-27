//! Shape layers into display-list commands.
//!
//! Read from lottie-web's SVG renderer (`SVGShapeElement.searchShapes`,
//! `SVGElementsRenderer`), recorded as D24:
//! - A paint (fill, stroke, gradient fill or stroke) covers the shapes before it in its group
//!   and in the groups nested there; not those after it, nor those in a sibling group after it.
//! - All the shapes one paint covers make **one** path, filled or stroked once (`d` is their
//!   concatenation), so shapes overlapping under one fill do not add up, and even-odd applies
//!   across them.
//! - That path lives in the space of the group that holds the paint: shapes in nested groups are
//!   mapped through those groups' transforms first. The stroke is outlined there, so the
//!   paint's group transform (and the layer's) shape the stroke, nested ones do not.
//! - Within a group, items draw from the last to the first: a paint below another one in the
//!   file draws on top of it.
//! - A group's opacity is a group opacity over everything drawn inside the group (its paints
//!   and nested groups), on the group's `<g>`; a paint outside the group covering shapes inside
//!   it does not get it.
//! - Colours are rounded down to 8 bits (`rgb(floor(c·255), …)`); opacities are `o / 100`.
//! - Hidden items (`hd`) are skipped, groups included: the spec says a hidden shape is not
//!   drawn. lottie-web's SVG renderer skips hidden paints and paths but draws the content of a
//!   hidden group (it never tests `hd` on groups); that is not followed. A group's transform is
//!   used even when marked hidden, as lottie-web does (After Effects cannot hide one).
//!
//! Modifiers change the shapes themselves, before any paint reads them (D33; lottie-web's
//! `ShapeModifiers` and `TrimModifier.js`, and the spec's render stack): each layer's shapes are
//! first built once, in file order, into [`ShapeBuilder`]'s pool, and a modifier changes the
//! shapes before it in its group and in the groups nested there, nearest modifier first. Every
//! paint covering a shape then draws it modified, a paint between the shape and the modifier
//! too. Trim paths (`tm`) are the modifier drawn so far.
//!
//! Not yet: round corners and repeaters (M5.7); merge paths are ignored (D26); blend modes on
//! shape items are ignored.

use alloc::vec::Vec;

use lottier_format::model::{BlendMode, Color, DashKind, FillRule};
use lottier_format::model::{
    Gradient, GradientKind, LineCap, LineJoin, Repeater, RepeaterComposite, Shape, ShapeKind,
    ShapeRange, StarType, StrokeLine, Transform, Trim, TrimMode,
};
use lottier_format::{Composition, LoadOptions};
use lottier_geom::{
    self as geom, Affine, CornerRounder, Path, PathMeasure, Point, StrokeStyle, TrimRange,
};

use super::display::{Command, DisplayList, LayerMask, Paint};
use super::transform;
use super::value::{sample, sample_bezier, sample_stops};
use crate::math;

/// Scratch space for building display lists, kept between frames.
#[derive(Debug, Default)]
pub(crate) struct ShapeBuilder {
    /// The current layer's shapes after its modifiers, in file order (depth first), each in its
    /// own space. Entries keep their memory from layer to layer and frame to frame.
    paths: Vec<Path>,
    /// How many entries of `paths` the current layer uses.
    used: usize,
    /// For each shape item, by its index in the composition's shape arena, its entry in
    /// `paths`; only the current layer's shapes are up to date.
    slots: Vec<u32>,
    /// For each repeater item, by its index in the arena: its copies and the pool entries one
    /// copy takes; only the current layer's repeaters are up to date.
    reps: Vec<[u32; 2]>,
    /// The lengths of the shapes an individual trim covers.
    lengths: Vec<f64>,
    /// Rounds corners.
    rounder: CornerRounder,
    /// A shape being trimmed, before it is copied back.
    trimmed: Path,
    /// Dashes cut from a path.
    dashed: Path,
    /// Measures paths for trimming and dashing.
    measure: PathMeasure,
    /// A dash pattern.
    pattern: Vec<f32>,
}

/// What a build needs besides the scratch space.
pub(crate) struct Ctx<'a> {
    /// The composition.
    pub(crate) comp: &'a Composition,
    /// Its limits (polystar points, dashes).
    pub(crate) options: &'a LoadOptions,
    /// The frame.
    pub(crate) frame: f32,
}

impl ShapeBuilder {
    /// Draws a shape layer's top-level items, mapped to surface pixels by `matrix`.
    pub(crate) fn layer(
        &mut self,
        cx: &Ctx<'_>,
        shapes: ShapeRange,
        matrix: Affine,
        list: &mut DisplayList,
    ) {
        self.used = 0;
        self.modify(cx, shapes, usize::MAX, 1);
        // A `tr` among a layer's top-level items acts like a group transform around them.
        let (m, opacity) = group_transform(cx, shapes);
        scope(list, opacity, BlendMode::Normal, |list| {
            self.group(cx, shapes, usize::MAX, m.then(matrix), 0, list);
        });
    }

    /// Draws a group's first `end` items, last first; `m` maps the group's space to surface
    /// pixels, and `base` is added to every slot (the copy of the enclosing repeaters).
    ///
    /// Items before a repeater are drawn as its copies instead (D34): the copies come first in
    /// the list, as groups of those items with the copy's transform and opacity, so they draw
    /// above the items after the repeater, the first copy on top.
    fn group(
        &mut self,
        cx: &Ctx<'_>,
        items: ShapeRange,
        end: usize,
        m: Affine,
        base: usize,
        list: &mut DisplayList,
    ) {
        let slice = cx.comp.shape_slice(items);
        let end = end.min(slice.len());
        let repeater = last_repeater(slice, end);
        let from = repeater.map_or(0, |(r, _)| r + 1);
        for (j, item) in slice.iter().enumerate().take(end).skip(from).rev() {
            if item.hidden {
                continue;
            }
            match &item.kind {
                ShapeKind::Group { items: sub } => {
                    let (t, opacity) = group_transform(cx, *sub);
                    scope(list, opacity, BlendMode::Normal, |list| {
                        self.group(cx, *sub, usize::MAX, t.then(m), base, list);
                    });
                }
                ShapeKind::Fill(_)
                | ShapeKind::Stroke(_)
                | ShapeKind::GradientFill(_)
                | ShapeKind::GradientStroke(_) => {
                    self.paint(cx, &item.kind, items, j, m, base, list);
                }
                _ => {}
            }
        }
        if let Some((r, rep)) = repeater {
            let (n, stride) = self.copies_of(index(items, r));
            for g in (0..n).rev() {
                let (t, opacity) = copy_transform(cx, rep, g, n);
                if !t.is_finite() {
                    continue;
                }
                let base = base.saturating_add(g as usize * stride);
                scope(list, opacity, BlendMode::Normal, |list| {
                    self.group(cx, items, r, t.then(m), base, list);
                });
            }
        }
    }

    /// Draws one paint over the first `end` items of a group (and the groups and copies
    /// there), in the space `m` maps to surface pixels.
    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        cx: &Ctx<'_>,
        kind: &ShapeKind,
        items: ShapeRange,
        end: usize,
        m: Affine,
        base: usize,
        list: &mut DisplayList,
    ) {
        let f = cx.frame;
        let (opacity, paint, stroke) = match kind {
            ShapeKind::Fill(fill) => (
                sample(&fill.opacity, f),
                Some(Paint::Solid(color8(sample(&fill.color, f)))),
                None,
            ),
            ShapeKind::Stroke(stroke) => (
                sample(&stroke.opacity, f),
                Some(Paint::Solid(color8(sample(&stroke.color, f)))),
                Some(&stroke.line),
            ),
            ShapeKind::GradientFill(g) => {
                (sample(&g.opacity, f), gradient(cx, &g.gradient, list), None)
            }
            ShapeKind::GradientStroke(g) => (
                sample(&g.opacity, f),
                gradient(cx, &g.gradient, list),
                Some(&g.line),
            ),
            _ => return,
        };
        let opacity = unit(opacity / 100.0);
        let Some(paint) = paint else { return };
        if opacity <= 0.0 {
            return;
        }
        // A stroke draws nothing at a width that is not positive; a fill needs its rule.
        let what = match (kind, stroke) {
            (_, Some(line)) => match stroke_style(line, f) {
                Some(style) => Draw::Stroke(style, line),
                None => return,
            },
            (ShapeKind::Fill(fill), None) => Draw::Fill(fill.rule),
            (ShapeKind::GradientFill(g), None) => Draw::Fill(g.rule),
            _ => return,
        };
        let mut path = list.take_path();
        self.collect(cx, items, end, Affine::IDENTITY, base, &mut path);
        if path.is_empty() {
            list.give_back(path);
            return;
        }
        if let Draw::Stroke(_, line) = what {
            self.dash(cx, line, &mut path);
        }
        let path = list.push_path(path);
        list.commands.push(match what {
            Draw::Fill(rule) => Command::Fill {
                path,
                transform: m,
                rule,
                paint,
                opacity,
            },
            Draw::Stroke(style, _) => Command::Stroke {
                path,
                transform: m,
                style,
                paint,
                opacity,
            },
        });
    }

    /// Builds every shape in the first `end` items of a group (and in the groups there) into
    /// the pool, in file order, and applies each modifier there to the shapes before it in the
    /// group and in its nested groups. `mult` is how many copies enclosing repeaters make.
    ///
    /// Walking in file order applies a shape's modifiers nearest first: those after it in its
    /// own group, then those after that group in the enclosing one, and so on, which is the
    /// order lottie-web processes its modifier list in (`renderModifiers` runs it backwards,
    /// and `searchShapes` filled it walking backwards) and the spec's `Trim(Trim(shape))`.
    ///
    /// The items before a group's last repeater are built once, as its first copy, and the
    /// pool entries they took are copied for the other copies (all copies are the same shapes;
    /// only their transforms differ), so a modifier after the repeater sees every copy.
    fn modify(&mut self, cx: &Ctx<'_>, items: ShapeRange, end: usize, mult: u32) {
        let slice = cx.comp.shape_slice(items);
        let end = end.min(slice.len());
        let first = self.used;
        let mut from = 0;
        if let Some((r, rep)) = last_repeater(slice, end) {
            let n = copies(cx, rep, mult);
            let start = self.used;
            if n > 0 {
                self.modify(cx, items, r, mult.saturating_mul(n));
            }
            let stride = self.used - start;
            for _ in 1..n {
                for src in start..start + stride {
                    self.duplicate(src);
                }
            }
            let i = index(items, r);
            if self.reps.len() <= i {
                self.reps.resize(i.saturating_add(1), [0, 0]);
            }
            if let Some(entry) = self.reps.get_mut(i) {
                *entry = [n, stride as u32];
            }
            from = r + 1;
        }
        for (i, item) in slice.iter().enumerate().take(end).skip(from) {
            // Hidden modifiers and shapes take no part (the spec; D33).
            if item.hidden {
                continue;
            }
            match &item.kind {
                ShapeKind::Group { items: sub } => self.modify(cx, *sub, usize::MAX, mult),
                ShapeKind::Trim(trim) => self.trim(cx, trim, first),
                ShapeKind::RoundCorners { radius } => {
                    self.round_corners(sample(radius, cx.frame), first);
                }
                kind @ (ShapeKind::Path { .. }
                | ShapeKind::Rect { .. }
                | ShapeKind::Ellipse { .. }
                | ShapeKind::Polystar(_)) => {
                    self.push_shape(cx, kind, index(items, i));
                }
                _ => {}
            }
        }
    }

    /// How many entries the pool holds.
    #[cfg(test)]
    pub(crate) fn pool_len(&self) -> usize {
        self.paths.len()
    }

    /// The next pool entry, grown if needed.
    fn next_entry(&mut self) -> usize {
        let k = self.used;
        if self.paths.len() <= k {
            self.paths.push(Path::new());
        }
        self.used += 1;
        k
    }

    /// Builds one shape into the next entry of the pool and records its slot.
    fn push_shape(&mut self, cx: &Ctx<'_>, kind: &ShapeKind, index: usize) {
        let k = self.next_entry();
        if let Some(path) = self.paths.get_mut(k) {
            path.clear();
            build(cx, kind, path);
        }
        if self.slots.len() <= index {
            self.slots.resize(index.saturating_add(1), u32::MAX);
        }
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = k as u32;
        }
    }

    /// Copies the pool entry `src` into the next one (a repeater's copy).
    fn duplicate(&mut self, src: usize) {
        let k = self.next_entry();
        let (done, rest) = self.paths.split_at_mut(k);
        if let (Some(from), Some(to)) = (done.get(src), rest.first_mut()) {
            copy(from, to);
        }
    }

    /// A repeater's copies and the pool entries each takes, as `modify` found them.
    fn copies_of(&self, index: usize) -> (u32, usize) {
        let [n, stride] = self.reps.get(index).copied().unwrap_or([0, 0]);
        (n, stride as usize)
    }

    /// Rounds the corners of the pool's shapes from `first` to the last one built (D34).
    fn round_corners(&mut self, radius: f32, first: usize) {
        if radius.is_nan() || radius <= 0.0 {
            return;
        }
        let Some(paths) = self.paths.get_mut(first..self.used) else {
            return;
        };
        for path in paths {
            self.trimmed.clear();
            self.rounder.round(path, radius, &mut self.trimmed);
            copy(&self.trimmed, path);
        }
    }

    /// Trims the pool's shapes from `first` to the last one built (lottie-web's
    /// `TrimModifier.processShapes`, D33).
    ///
    /// Simultaneous mode (`m` 1) trims each shape by the range, as a fraction of its own length
    /// (a shape's sub-paths measured as one), and on a closed path the two ends of a range that
    /// wraps join into one piece. Individual mode (`m` 2) lays the shapes end to end in file
    /// order and trims that as one path, each shape measured in its own space; each piece of
    /// it is cut on its own, so nothing joins. With a single shape both modes are the same.
    fn trim(&mut self, cx: &Ctx<'_>, trim: &Trim, first: usize) {
        let f = cx.frame;
        let range = TrimRange::lottie(
            sample(&trim.start, f),
            sample(&trim.end, f),
            sample(&trim.offset, f),
        );
        let Some(paths) = self.paths.get_mut(first..self.used) else {
            return;
        };
        let pieces = match range {
            TrimRange::Full => return,
            TrimRange::Empty => {
                paths.iter_mut().for_each(Path::clear);
                return;
            }
            TrimRange::Span { start, end } => [(start, end), (0.0, 0.0)],
            TrimRange::Wrapped { start, end } => [(start, 1.0), (0.0, end)],
        };
        if trim.mode != TrimMode::Individually || paths.len() < 2 {
            for path in paths {
                self.measure.set_path(path);
                self.trimmed.clear();
                self.measure.trim(range, &mut self.trimmed);
                copy(&self.trimmed, path);
            }
            return;
        }
        self.lengths.clear();
        for path in paths.iter() {
            self.measure.set_path(path);
            self.lengths.push(self.measure.length());
        }
        let total: f64 = self.lengths.iter().sum();
        // Where this shape starts along all of them.
        let mut added = 0.0;
        for (path, &length) in paths.iter_mut().zip(&self.lengths) {
            self.measure.set_path(path);
            self.trimmed.clear();
            for (a, b) in pieces {
                // lottie-web's `calculateShapeEdges`: the piece, from this shape's start.
                let (from, to) = (a * total - added, b * total - added);
                if to >= 0.0 && from <= length {
                    self.measure.extract(from, to, &mut self.trimmed);
                }
            }
            added += length;
            copy(&self.trimmed, path);
        }
    }

    /// Appends every shape in the first `end` items of a group (and in the groups and copies
    /// there, recursively) to `out`, as the layer's modifiers left them, mapped by the nested
    /// groups' and copies' transforms and then `rel`; `base` is added to every slot.
    fn collect(
        &self,
        cx: &Ctx<'_>,
        items: ShapeRange,
        end: usize,
        rel: Affine,
        base: usize,
        out: &mut Path,
    ) {
        let slice = cx.comp.shape_slice(items);
        let end = end.min(slice.len());
        let mut from = 0;
        if let Some((r, rep)) = last_repeater(slice, end) {
            // The copies, in the order `modify` built them.
            let (n, stride) = self.copies_of(index(items, r));
            for g in 0..n {
                let (t, _) = copy_transform(cx, rep, g, n);
                if t.is_finite() {
                    let base = base.saturating_add(g as usize * stride);
                    self.collect(cx, items, r, t.then(rel), base, out);
                }
            }
            from = r + 1;
        }
        for (i, item) in slice.iter().enumerate().take(end).skip(from) {
            if item.hidden {
                continue;
            }
            match &item.kind {
                ShapeKind::Group { items: sub } => {
                    let (t, _) = group_transform(cx, *sub);
                    self.collect(cx, *sub, usize::MAX, t.then(rel), base, out);
                }
                ShapeKind::Path { .. }
                | ShapeKind::Rect { .. }
                | ShapeKind::Ellipse { .. }
                | ShapeKind::Polystar(_) => {
                    // `modify` gave every visible shape of the layer a slot, in its first copy.
                    let path = self.slots.get(index(items, i)).and_then(|&k| {
                        let k = (k as usize).checked_add(base)?;
                        self.paths.get(..self.used)?.get(k)
                    });
                    if let Some(path) = path {
                        out.extend_transformed(path, &rel);
                    }
                }
                _ => {}
            }
        }
    }

    /// Cuts `path` into its dashes, in place, when the stroke has a dash pattern.
    ///
    /// lottie-web hands the pattern to SVG: every entry but the offset, in file order, as
    /// `stroke-dasharray`, the offset entry as `stroke-dashoffset` (the last one wins); the
    /// rules for odd, empty and degenerate patterns are `PathMeasure::dash`'s (G6). Over
    /// `max_dashes` the path stays solid (D22).
    fn dash(&mut self, cx: &Ctx<'_>, line: &StrokeLine, path: &mut Path) {
        if line.dashes.is_empty() {
            return;
        }
        self.pattern.clear();
        let mut offset = 0.0;
        for d in &line.dashes {
            let v = sample(&d.length, cx.frame);
            match d.kind {
                DashKind::Offset => offset = v,
                DashKind::Dash | DashKind::Gap => self.pattern.push(v),
            }
        }
        if self.pattern.is_empty() {
            return;
        }
        self.measure.set_path(path);
        self.dashed.clear();
        if self.measure.dash(
            &self.pattern,
            offset,
            cx.options.max_dashes,
            &mut self.dashed,
        ) == geom::Dashing::Dashed
        {
            copy(&self.dashed, path);
        }
    }
}

/// Builds a path item (`sh`, `rc`, `el`, `sr`) into `out`, in its own space; other items add
/// nothing.
fn build(cx: &Ctx<'_>, kind: &ShapeKind, out: &mut Path) {
    let f = cx.frame;
    match kind {
        ShapeKind::Path { path, .. } => {
            // lottie-web ignores `d` on bezier paths (D15).
            sample_bezier(cx.comp, path, f, out);
        }
        ShapeKind::Rect {
            position,
            size,
            roundness,
            direction,
        } => out.push_rect(
            point(sample(position, f)),
            point(sample(size, f)),
            sample(roundness, f),
            dir(direction.reversed_rect()),
        ),
        ShapeKind::Ellipse {
            position,
            size,
            direction,
        } => out.push_ellipse(
            point(sample(position, f)),
            point(sample(size, f)),
            dir(direction.reversed()),
        ),
        ShapeKind::Polystar(s) => {
            // lottie-web rounds the point count down; the limit was checked at load for the
            // stored values, and is applied again here.
            let points = sample(&s.points, f);
            let points = if points >= 1.0 {
                (points as u32).min(cx.options.max_polystar_points)
            } else {
                0
            };
            out.push_polystar(&geom::Polystar {
                kind: match s.star_type {
                    StarType::Star => geom::PolystarKind::Star,
                    StarType::Polygon => geom::PolystarKind::Polygon,
                },
                center: point(sample(&s.position, f)),
                points,
                outer_radius: sample(&s.outer_radius, f),
                outer_roundness: sample(&s.outer_roundness, f),
                inner_radius: sample(&s.inner_radius, f),
                inner_roundness: sample(&s.inner_roundness, f),
                rotation: sample(&s.rotation, f),
                direction: dir(s.direction.reversed()),
            });
        }
        _ => {}
    }
}

/// Replaces `to` with a copy of `from`. Copied, not swapped: a swap would trade buffers between
/// pool entries and scratch paths, and the smaller one would have to grow again.
fn copy(from: &Path, to: &mut Path) {
    to.clear();
    to.extend_transformed(from, &Affine::IDENTITY);
}

/// The arena index of item `i` of a group.
fn index(items: ShapeRange, i: usize) -> usize {
    (items.start as usize).saturating_add(i)
}

/// The last visible repeater among the first `end` items, with its position. Hidden repeaters
/// take no part (D33, D34).
fn last_repeater(slice: &[Shape], end: usize) -> Option<(usize, &Repeater)> {
    slice
        .iter()
        .take(end)
        .enumerate()
        .rev()
        .find_map(|(i, item)| match &item.kind {
            ShapeKind::Repeater(r) if !item.hidden => Some((i, &**r)),
            _ => None,
        })
}

/// How many copies a repeater makes at the frame: `c` rounded up (lottie-web's `Math.ceil`),
/// none when not positive, and at most what `max_repeater_copies` leaves once the enclosing
/// repeaters' `mult` copies are counted (D10; checked at load too, but eased values can
/// overshoot their keyframes).
fn copies(cx: &Ctx<'_>, rep: &Repeater, mult: u32) -> u32 {
    let c = sample(&rep.copies, cx.frame);
    if c.is_nan() || c <= 0.0 {
        return 0;
    }
    // Rounded up without `f32::ceil`, which needs std.
    let whole = c.min(u32::MAX as f32) as u32;
    let up = whole.saturating_add(u32::from((whole as f32) < c));
    up.min(cx.options.max_repeater_copies / mult.max(1))
}

/// The transform and opacity of copy `g` of `n` (in the order the copies come in the group,
/// the first on top), as lottie-web's `RepeaterModifier.processShapes` computes them (D34).
///
/// With composite `m` 1 copy `g` is `g` steps along, with 2 it is `n − 1 − g`; the offset adds
/// `o` steps. `steps` steps rotate by `steps · r` around the anchor, then scale around it, then
/// move by `steps · p`. Whole steps multiply the scale by `s`; a fraction `f` of a step in the
/// offset scales by `s + (1 − s)(1 − f)`, and a negative offset divides instead. The opacity
/// runs from the start opacity on the first copy to the end opacity on the last, by position
/// in the group.
fn copy_transform(cx: &Ctx<'_>, rep: &Repeater, g: u32, n: u32) -> (Affine, f32) {
    let f = cx.frame;
    let k = match rep.composite {
        RepeaterComposite::Above => g,
        RepeaterComposite::Below => n.saturating_sub(1).saturating_sub(g),
    };
    let o = sample(&rep.offset, f);
    let o = if o.is_finite() { o } else { 0.0 };
    let t = &rep.transform;
    let a = sample(&t.anchor, f);
    let p = transform::position(&t.position, f);
    let r = sample(&t.rotation, f);
    let s = sample(&t.scale, f);
    let steps = o + k as f32;
    let matrix = Affine::translate(-a.x, -a.y)
        .then(Affine::rotate_degrees(r * steps))
        .then(Affine::scale(
            step_scale(s.x / 100.0, o, k),
            step_scale(s.y / 100.0, o, k),
        ))
        .then(Affine::translate(a.x, a.y))
        .then(Affine::translate(p.x * steps, p.y * steps));
    let so = sample(&rep.start_opacity, f) / 100.0;
    let eo = sample(&rep.end_opacity, f) / 100.0;
    let opacity = if n <= 1 {
        so
    } else {
        so + (eo - so) * (g as f32 / (n - 1) as f32)
    };
    (matrix, unit(opacity))
}

/// The scale along one axis after an offset of `o` steps and `k` more whole steps, for a
/// per-step scale `s` (lottie-web's `applyTransforms`).
fn step_scale(s: f32, o: f32, k: u32) -> f32 {
    let partial = |frac: f32| s + (1.0 - s) * (1.0 - frac);
    let mut v = math::powi(s, k);
    if o > 0.0 {
        let whole = math::floor(o);
        v *= math::powi(s, whole.min(u32::MAX as f32) as u32);
        if o > whole {
            v *= partial(o - whole);
        }
    } else if o < 0.0 {
        let whole = math::floor(-o);
        v /= math::powi(s, whole.min(u32::MAX as f32) as u32);
        if -o > whole {
            v /= partial(-o - whole);
        }
    }
    v
}

/// What a paint does with its path.
enum Draw<'a> {
    Fill(FillRule),
    Stroke(StrokeStyle, &'a StrokeLine),
}

/// Runs `draw`, then makes what it drew a group with `opacity` and `blend`: as SVG composites
/// a `<g opacity>`. A layer is pushed only when needed (opacity over two or more drawings, or a
/// blend mode); over a single drawing the opacity is multiplied into it, which is the same.
pub(crate) fn scope(
    list: &mut DisplayList,
    opacity: f32,
    blend: BlendMode,
    draw: impl FnOnce(&mut DisplayList),
) {
    masked_scope(
        list,
        opacity,
        blend,
        None::<fn(&mut DisplayList) -> LayerMask>,
        draw,
    );
}

/// [`scope`] with masks: when `mask` is given and `draw` drew something, `mask` adds the
/// masks to the list and the group always becomes a layer composited through them (an SVG
/// `<g mask>`: the masks multiply the group's alpha, which a single drawing's coverage only
/// matches where the mask is 0 or 1).
pub(crate) fn masked_scope(
    list: &mut DisplayList,
    opacity: f32,
    blend: BlendMode,
    mask: Option<impl FnOnce(&mut DisplayList) -> LayerMask>,
    draw: impl FnOnce(&mut DisplayList),
) {
    if opacity <= 0.0 {
        return;
    }
    if opacity >= 1.0 && blend == BlendMode::Normal && mask.is_none() {
        draw(list);
        return;
    }
    let mark = list.commands.len();
    list.commands.push(Command::PushLayer {
        opacity,
        blend,
        mask: None,
    });
    draw(list);
    let inner = list.commands.get(mark + 1..).unwrap_or(&[]);
    let draws = inner.iter().filter(|c| c.is_draw()).count();
    // A clip around the one drawing commutes with the opacity; a nested layer does not.
    let layers = inner.iter().any(|c| matches!(c, Command::PushLayer { .. }));
    if draws == 0 {
        list.commands.truncate(mark);
        return;
    }
    if let Some(mask) = mask {
        let m = mask(list);
        if let Some(Command::PushLayer { mask, .. }) = list.commands.get_mut(mark) {
            *mask = Some(m);
        }
        list.commands.push(Command::PopLayer);
    } else if opacity >= 1.0 && blend == BlendMode::Normal {
        list.commands.remove(mark);
    } else if draws == 1 && blend == BlendMode::Normal && !layers {
        list.commands.remove(mark);
        if let Some(c) = list
            .commands
            .get_mut(mark..)
            .and_then(|rest| rest.iter_mut().find(|c| c.is_draw()))
        {
            c.fade(opacity);
        }
    } else {
        list.commands.push(Command::PopLayer);
    }
}

/// The transform and opacity of a group, from its `tr` item (the last one if there are
/// several, as lottie-web's backward walk ends up with); identity and 1 without one.
fn group_transform(cx: &Ctx<'_>, items: ShapeRange) -> (Affine, f32) {
    let tr: Option<&Transform> =
        cx.comp
            .shape_slice(items)
            .iter()
            .rev()
            .find_map(|s| match &s.kind {
                ShapeKind::Transform(t) => Some(t),
                _ => None,
            });
    match tr {
        Some(t) => (
            transform::matrix(t, cx.frame),
            transform::opacity(t, cx.frame),
        ),
        None => (Affine::IDENTITY, 1.0),
    }
}

/// A gradient paint, its stops copied into the list; `None` for kinds lottie-web does not draw
/// (conic).
fn gradient(cx: &Ctx<'_>, g: &Gradient, list: &mut DisplayList) -> Option<Paint> {
    let f = cx.frame;
    let stops = sample_stops(cx.comp, &g.stops, f, list);
    let (start, end) = (point(sample(&g.start, f)), point(sample(&g.end, f)));
    match g.kind {
        GradientKind::Linear => Some(Paint::Linear { start, end, stops }),
        GradientKind::Radial => Some(Paint::Radial {
            start,
            end,
            highlight_length: sample(&g.highlight_length, f),
            highlight_angle: sample(&g.highlight_angle, f),
            stops,
        }),
        _ => None,
    }
}

/// A stroke's style, or `None` when it draws nothing (a width that is not positive).
fn stroke_style(line: &StrokeLine, frame: f32) -> Option<StrokeStyle> {
    let width = sample(&line.width, frame);
    // `!(width > 0.0)` would also catch NaN, but clippy wants it spelled out.
    if width.is_nan() || width <= 0.0 {
        return None;
    }
    Some(StrokeStyle {
        width,
        cap: match line.cap {
            LineCap::Butt => geom::LineCap::Butt,
            LineCap::Round => geom::LineCap::Round,
            LineCap::Square => geom::LineCap::Square,
        },
        join: match line.join {
            LineJoin::Miter => geom::LineJoin::Miter,
            LineJoin::Round => geom::LineJoin::Round,
            LineJoin::Bevel => geom::LineJoin::Bevel,
        },
        miter_limit: sample(&line.miter_limit, frame),
    })
}

/// A Lottie colour as lottie-web writes it: `rgb()` of each channel times 255 rounded down
/// (`bmFloor`), clamped to 0-255 as CSS does; alpha 1.
pub(crate) fn color8(c: Color) -> Color {
    let ch = |v: f32| {
        let v = v * 255.0;
        // NaN becomes 0 (`clamp` would keep it). After clamping v is in [0, 255], where
        // truncating with `as` rounds down, so no `floor` (which `core` lacks) is needed.
        let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 255.0) };
        f32::from(v as u8) / 255.0
    };
    Color::new(ch(c.r), ch(c.g), ch(c.b), 1.0)
}

/// An opacity clamped to [0, 1], NaN as 0.
pub(crate) fn unit(o: f32) -> f32 {
    if o.is_nan() { 0.0 } else { o.clamp(0.0, 1.0) }
}

fn point(v: lottier_format::model::Vec2) -> Point {
    Point::new(v.x, v.y)
}

fn dir(reversed: bool) -> geom::Direction {
    if reversed {
        geom::Direction::CounterClockwise
    } else {
        geom::Direction::Clockwise
    }
}
