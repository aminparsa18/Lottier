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
    Gradient, GradientKind, LineCap, LineJoin, ShapeKind, ShapeRange, StarType, StrokeLine,
    Transform, Trim, TrimMode,
};
use lottier_format::{Composition, LoadOptions};
use lottier_geom::{self as geom, Affine, Path, PathMeasure, Point, StrokeStyle, TrimRange};

use super::display::{Command, DisplayList, LayerMask, Paint};
use super::transform;
use super::value::{sample, sample_bezier, sample_stops};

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
    /// The lengths of the shapes an individual trim covers.
    lengths: Vec<f64>,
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
        self.modify(cx, shapes);
        // A `tr` among a layer's top-level items acts like a group transform around them.
        let (m, opacity) = group_transform(cx, shapes);
        scope(list, opacity, BlendMode::Normal, |list| {
            self.group(cx, shapes, m.then(matrix), list);
        });
    }

    /// Draws a group's items, last first; `m` maps the group's space to surface pixels.
    fn group(&mut self, cx: &Ctx<'_>, items: ShapeRange, m: Affine, list: &mut DisplayList) {
        let slice = cx.comp.shape_slice(items);
        for (j, item) in slice.iter().enumerate().rev() {
            if item.hidden {
                continue;
            }
            match &item.kind {
                ShapeKind::Group { items: sub } => {
                    let (t, opacity) = group_transform(cx, *sub);
                    scope(list, opacity, BlendMode::Normal, |list| {
                        self.group(cx, *sub, t.then(m), list);
                    });
                }
                ShapeKind::Fill(_)
                | ShapeKind::Stroke(_)
                | ShapeKind::GradientFill(_)
                | ShapeKind::GradientStroke(_) => {
                    let before = ShapeRange {
                        start: items.start,
                        len: j as u32,
                    };
                    self.paint(cx, &item.kind, before, m, list);
                }
                _ => {}
            }
        }
    }

    /// Draws one paint over the shapes in `before` (and the groups there), in the space `m`
    /// maps to surface pixels.
    fn paint(
        &mut self,
        cx: &Ctx<'_>,
        kind: &ShapeKind,
        before: ShapeRange,
        m: Affine,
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
        self.collect(cx, before, Affine::IDENTITY, &mut path);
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

    /// Builds every shape in `items` (and in the groups there) into the pool, in file order, and
    /// applies each modifier there to the shapes before it in `items` and in their groups.
    ///
    /// Walking in file order applies a shape's modifiers nearest first: those after it in its
    /// own group, then those after that group in the enclosing one, and so on, which is the
    /// order lottie-web processes its modifier list in (`renderModifiers` runs it backwards,
    /// and `searchShapes` filled it walking backwards) and the spec's `Trim(Trim(shape))`.
    fn modify(&mut self, cx: &Ctx<'_>, items: ShapeRange) {
        let first = self.used;
        for (i, item) in cx.comp.shape_slice(items).iter().enumerate() {
            // Hidden modifiers and shapes take no part (the spec; D33).
            if item.hidden {
                continue;
            }
            match &item.kind {
                ShapeKind::Group { items: sub } => self.modify(cx, *sub),
                ShapeKind::Trim(trim) => self.trim(cx, trim, first),
                kind @ (ShapeKind::Path { .. }
                | ShapeKind::Rect { .. }
                | ShapeKind::Ellipse { .. }
                | ShapeKind::Polystar(_)) => {
                    let index = (items.start as usize).saturating_add(i);
                    self.push_shape(cx, kind, index);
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

    /// Builds one shape into the next entry of the pool and records its slot.
    fn push_shape(&mut self, cx: &Ctx<'_>, kind: &ShapeKind, index: usize) {
        let k = self.used;
        if self.paths.len() <= k {
            self.paths.push(Path::new());
        }
        let Some(path) = self.paths.get_mut(k) else {
            return;
        };
        path.clear();
        build(cx, kind, path);
        if self.slots.len() <= index {
            self.slots.resize(index.saturating_add(1), u32::MAX);
        }
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = k as u32;
        }
        self.used += 1;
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

    /// Appends every shape in `items` (and in the groups there, recursively) to `out`, as the
    /// layer's modifiers left them, mapped by the nested groups' transforms and then `rel`.
    fn collect(&self, cx: &Ctx<'_>, items: ShapeRange, rel: Affine, out: &mut Path) {
        for (i, item) in cx.comp.shape_slice(items).iter().enumerate() {
            if item.hidden {
                continue;
            }
            match &item.kind {
                ShapeKind::Group { items: sub } => {
                    let (t, _) = group_transform(cx, *sub);
                    self.collect(cx, *sub, t.then(rel), out);
                }
                ShapeKind::Path { .. }
                | ShapeKind::Rect { .. }
                | ShapeKind::Ellipse { .. }
                | ShapeKind::Polystar(_) => {
                    let index = (items.start as usize).saturating_add(i);
                    // `modify` gave every visible shape of the layer a slot.
                    let path = self
                        .slots
                        .get(index)
                        .and_then(|&k| self.paths.get(..self.used)?.get(k as usize));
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
