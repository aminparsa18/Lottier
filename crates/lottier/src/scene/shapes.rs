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
//! Not yet: modifiers (trim, round corners, repeater, merge paths, offset, …; M5) leave paths
//! unchanged, and blend modes on shape items are ignored.

use alloc::vec::Vec;

use lottier_format::model::{BlendMode, Color, DashKind, FillRule};
use lottier_format::model::{
    Gradient, GradientKind, LineCap, LineJoin, ShapeKind, ShapeRange, StarType, StrokeLine,
    Transform,
};
use lottier_format::{Composition, LoadOptions};
use lottier_geom::{self as geom, Affine, Path, PathMeasure, Point, StrokeStyle};

use super::display::{Command, DisplayList, LayerMask, Paint};
use super::transform;
use super::value::{sample, sample_bezier, sample_stops};

/// Scratch space for building display lists, kept between frames.
#[derive(Debug, Default)]
pub(crate) struct ShapeBuilder {
    /// One shape before it is mapped into its paint's space.
    shape: Path,
    /// Dashes cut from a path.
    dashed: Path,
    /// Measures paths for dashing.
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

    /// Appends every shape in `items` (and in the groups there, recursively) to `out`, mapped
    /// by the nested groups' transforms and then `rel`.
    fn collect(&mut self, cx: &Ctx<'_>, items: ShapeRange, rel: Affine, out: &mut Path) {
        for item in cx.comp.shape_slice(items) {
            if item.hidden {
                continue;
            }
            if let ShapeKind::Group { items: sub } = &item.kind {
                let (t, _) = group_transform(cx, *sub);
                self.collect(cx, *sub, t.then(rel), out);
                continue;
            }
            self.shape.clear();
            if self.build(cx, &item.kind) {
                out.extend_transformed(&self.shape, &rel);
            }
        }
    }

    /// Builds a path item into `self.shape`; false for items that are not paths.
    fn build(&mut self, cx: &Ctx<'_>, kind: &ShapeKind) -> bool {
        let f = cx.frame;
        match kind {
            ShapeKind::Path { path, .. } => {
                // lottie-web ignores `d` on bezier paths (D15).
                sample_bezier(cx.comp, path, f, &mut self.shape);
            }
            ShapeKind::Rect {
                position,
                size,
                roundness,
                direction,
            } => self.shape.push_rect(
                point(sample(position, f)),
                point(sample(size, f)),
                sample(roundness, f),
                dir(direction.reversed_rect()),
            ),
            ShapeKind::Ellipse {
                position,
                size,
                direction,
            } => self.shape.push_ellipse(
                point(sample(position, f)),
                point(sample(size, f)),
                dir(direction.reversed()),
            ),
            ShapeKind::Polystar(s) => {
                // lottie-web rounds the point count down; the limit was checked at load for
                // the stored values, and is applied again here.
                let points = sample(&s.points, f);
                let points = if points >= 1.0 {
                    (points as u32).min(cx.options.max_polystar_points)
                } else {
                    0
                };
                self.shape.push_polystar(&geom::Polystar {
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
            _ => return false,
        }
        true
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
            // Copied, not swapped: a swap would trade buffers between the list and this
            // scratch path every frame, and the smaller one would have to grow.
            path.clear();
            path.extend_transformed(&self.dashed, &Affine::IDENTITY);
        }
    }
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
