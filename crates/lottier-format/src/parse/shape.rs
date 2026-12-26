//! Shape items.
//!
//! A shape item's keys mean different things depending on its `ty` (`r` is a fill rule number
//! in a fill but a roundness property in a rectangle; `c` is a colour in a fill but the copy
//! count of a repeater), and `ty` is not always the first key. So every key is read into one
//! superset record, and the keys whose meaning depends on `ty` are read in a generic form
//! (a [`Vector`] property, or a number-or-property) and converted once `ty` is known. Every
//! value is read exactly once, whatever the key order.

use alloc::boxed::Box;
use alloc::vec::Vec;

use super::layer::RawTransform;
use super::prim::{Word, number_f32};
use super::property::{GradientData, convert, property};
use super::reader::{Kind, Num, Reader, Result};
use super::{Ctx, Read, elements, expect_object, fields, read};
use crate::model::{
    Bezier, BlendMode, Color, Dash, DashKind, Direction, Fill, FillRule, Gradient, GradientFill,
    GradientKind, GradientStroke, LineCap, LineJoin, MergeMode, Name, Polystar, Position, Property,
    Repeater, RepeaterComposite, Shape, ShapeKind, ShapeRange, StarType, Stroke, StrokeLine,
    Transform, Trim, TrimMode, Vec2, Vector,
};
use crate::options::Limit;
use crate::report::{Feature, WarningKind};

/// A list of shape items (`shapes`, `it`), stored contiguously in `Ctx::shapes`.
pub(crate) struct ShapeList(pub ShapeRange);

impl Read for ShapeList {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Null => {
                r.null()?;
                return Ok(ShapeList(ShapeRange::default()));
            }
            Kind::Array => {}
            _ => return Err(r.wrong_type("expected an array of shape items")),
        }
        let base = cx.shape_stack.len();
        elements(cx, r, |cx, r| {
            // Not through `Option<Shape>`, which would copy the large record once more.
            if r.kind()? == Kind::Null {
                return r.null();
            }
            let shape = read(cx, r)?;
            cx.shape_stack.push(shape);
            Ok(())
        })?;
        Ok(ShapeList(finish_list(cx, base)))
    }
}

/// Moves the items of a finished list (those above `base` on the stack) into the arena, so a
/// list's items are contiguous there.
fn finish_list(cx: &mut Ctx, base: usize) -> ShapeRange {
    let start = u32::try_from(cx.shapes.len()).unwrap_or(u32::MAX);
    let items = cx.shape_stack.drain(base..);
    let len = u32::try_from(items.len()).unwrap_or(u32::MAX);
    cx.shapes.extend(items);
    ShapeRange { start, len }
}

/// A key that is a number for some `ty` values and a property for others.
enum NumOrProp {
    Num(f32),
    Prop(Property<Vector>),
}

impl Read for NumOrProp {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Number => Ok(NumOrProp::Num(number_f32(cx, r)?)),
            Kind::Object | Kind::Array => property::<Vector>(cx, r).map(NumOrProp::Prop),
            _ => Err(r.wrong_type("expected a number or a property")),
        }
    }
}

impl NumOrProp {
    fn number(&self) -> Option<f32> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Prop(p) => p.static_value().map(|v| v.get(0)),
        }
    }

    fn scalar(self, cx: &mut Ctx) -> Property<f32> {
        match self {
            Self::Num(n) => Property::Static(n),
            Self::Prop(p) => convert(cx, p),
        }
    }
}

/// `d`: a direction number on geometry, a dash list on strokes.
enum DirOrDashes {
    Dir(Direction),
    Dashes(Vec<Dash>),
}

impl Read for DirOrDashes {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Number => {
                // Kept as written; what it means depends on the shape (planning.md D15).
                // A fraction is none of 1, 2, 3, as in lottie-web's `===` tests.
                let code = match r.number()? {
                    Num::Int(v) => Some(v),
                    Num::UInt(v) => i64::try_from(v).ok(),
                    Num::Float(v) if v == 1.0 || v == 2.0 || v == 3.0 => Some(v as i64),
                    Num::Float(_) => None,
                };
                Ok(DirOrDashes::Dir(match code {
                    Some(1) => Direction::Clockwise,
                    Some(2) => Direction::Two,
                    Some(3) => Direction::CounterClockwise,
                    _ => Direction::Other,
                }))
            }
            Kind::Array => {
                let max = cx.opts.max_dash_segments;
                let mut dashes = Vec::new();
                elements(cx, r, |cx, r| {
                    if let Some(dash) = read::<Option<Dash>>(cx, r)? {
                        if dashes.len() >= max {
                            return Err(cx.limit(Limit::DashSegments));
                        }
                        dashes.push(dash);
                    }
                    Ok(())
                })?;
                Ok(DirOrDashes::Dashes(dashes))
            }
            _ => Err(r.wrong_type("expected a direction or a dash list")),
        }
    }
}

impl Read for Dash {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a dash entry")?;
        let mut kind = DashKind::Dash;
        let mut length = Property::Static(0.0);
        fields(cx, r, |cx, r, key| {
            match key {
                "n" => {
                    let n: Option<Word> = read(cx, r)?;
                    kind = match n.as_ref().map(Word::as_str) {
                        Some("d") | None => DashKind::Dash,
                        Some("g") => DashKind::Gap,
                        Some("o") => DashKind::Offset,
                        Some(_) => {
                            cx.warn(WarningKind::UnknownEnumValue);
                            DashKind::Dash
                        }
                    };
                }
                "v" => length = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(Self { kind, length })
    }
}

/// Every key any shape item can have.
#[derive(Default)]
struct RawShape {
    ty: Option<Word>,
    name: Option<Name>,
    match_name: Option<Name>,
    hidden: bool,
    blend_mode: Option<i64>,
    items: Option<ShapeRange>,
    path: Option<Property<Bezier>>,
    closed: Option<bool>,
    d: Option<DirOrDashes>,
    p: Option<Position>,
    s: Option<Property<Vector>>,
    e: Option<Property<Vector>>,
    c: Option<Property<Vector>>,
    a: Option<Property<Vector>>,
    r: Option<NumOrProp>,
    or: Option<Property<Vector>>,
    o: Option<Property<f32>>,
    w: Option<Property<f32>>,
    h: Option<Property<f32>>,
    os: Option<Property<f32>>,
    ir: Option<Property<f32>>,
    is: Option<Property<f32>>,
    pt: Option<Property<f32>>,
    sk: Option<Property<f32>>,
    sa: Option<Property<f32>>,
    rx: Option<Property<f32>>,
    ry: Option<Property<f32>>,
    rz: Option<Property<f32>>,
    sy: Option<i64>,
    lc: Option<i64>,
    lj: Option<i64>,
    m: Option<i64>,
    mm: Option<i64>,
    t: Option<i64>,
    ml: Option<NumOrProp>,
    ml2: Option<Property<f32>>,
    g: Option<GradientData>,
    tr: Option<RawTransform>,
}

impl Read for Shape {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a shape item")?;
        cx.count(Limit::Shapes, 1)?;
        let mut s = RawShape::default();
        fields(cx, r, |cx, r, key| read_key(cx, r, key, &mut s))?;
        build(cx, s)
    }
}

/// Reads a value into `slot`. Its temporaries live in this small frame, not in `read_key`'s,
/// which is on every level of shape-group recursion: in debug builds each match arm's
/// temporaries would otherwise take their own stack slots there (about 1 KB per level).
/// Inlined in release builds, where that does not happen.
#[inline]
fn put<T: Read>(cx: &mut Ctx, r: &mut Reader<'_>, slot: &mut T) -> Result<()> {
    *slot = read(cx, r)?;
    Ok(())
}

fn read_key(cx: &mut Ctx, r: &mut Reader<'_>, key: &str, s: &mut RawShape) -> Result<()> {
    match key {
        "ty" => put(cx, r, &mut s.ty)?,
        "nm" => put(cx, r, &mut s.name)?,
        "mn" => put(cx, r, &mut s.match_name)?,
        "hd" => put(cx, r, &mut s.hidden)?,
        "bm" => put(cx, r, &mut s.blend_mode)?,
        "it" => {
            cx.enter()?;
            let list: Option<ShapeList> = read(cx, r)?;
            cx.leave();
            s.items = list.map(|l| l.0);
        }
        "ks" => put(cx, r, &mut s.path)?,
        "closed" => put(cx, r, &mut s.closed)?,
        "d" => put(cx, r, &mut s.d)?,
        "p" => put(cx, r, &mut s.p)?,
        "s" => put(cx, r, &mut s.s)?,
        "e" => put(cx, r, &mut s.e)?,
        "c" => put(cx, r, &mut s.c)?,
        "a" => put(cx, r, &mut s.a)?,
        "r" => put(cx, r, &mut s.r)?,
        "or" => put(cx, r, &mut s.or)?,
        "o" => put(cx, r, &mut s.o)?,
        "w" => put(cx, r, &mut s.w)?,
        "h" => put(cx, r, &mut s.h)?,
        "os" => put(cx, r, &mut s.os)?,
        "ir" => put(cx, r, &mut s.ir)?,
        "is" => put(cx, r, &mut s.is)?,
        "pt" => put(cx, r, &mut s.pt)?,
        "sk" => put(cx, r, &mut s.sk)?,
        "sa" => put(cx, r, &mut s.sa)?,
        "rx" => put(cx, r, &mut s.rx)?,
        "ry" => put(cx, r, &mut s.ry)?,
        "rz" => put(cx, r, &mut s.rz)?,
        "sy" => put(cx, r, &mut s.sy)?,
        "lc" => put(cx, r, &mut s.lc)?,
        "lj" => put(cx, r, &mut s.lj)?,
        "m" => put(cx, r, &mut s.m)?,
        "mm" => put(cx, r, &mut s.mm)?,
        "t" => put(cx, r, &mut s.t)?,
        "ml" => put(cx, r, &mut s.ml)?,
        "ml2" => put(cx, r, &mut s.ml2)?,
        "g" => put(cx, r, &mut s.g)?,
        "tr" => put(cx, r, &mut s.tr)?,
        _ => r.skip()?,
    }
    Ok(())
}

fn or_static<T>(p: Option<Property<T>>, default: T) -> Property<T> {
    p.unwrap_or(Property::Static(default))
}

/// Picks an enum member from a number, warning about unknown values.
fn pick<T: Copy>(cx: &mut Ctx, v: Option<i64>, default: T, table: &[(i64, T)]) -> T {
    let Some(v) = v else { return default };
    match table.iter().find(|(k, _)| *k == v) {
        Some(&(_, t)) => t,
        None => {
            cx.warn(WarningKind::UnknownEnumValue);
            default
        }
    }
}

fn direction(r: &RawShape) -> Direction {
    match r.d {
        Some(DirOrDashes::Dir(d)) => d,
        // Missing, or a dash list where a direction belongs.
        _ => Direction::Missing,
    }
}

fn vec2(cx: &mut Ctx, p: Option<Property<Vector>>, default: Vec2) -> Property<Vec2> {
    match p {
        Some(p) => convert(cx, p),
        None => Property::Static(default),
    }
}

fn scalar(cx: &mut Ctx, p: Option<Property<Vector>>, default: f32) -> Property<f32> {
    match p {
        Some(p) => convert(cx, p),
        None => Property::Static(default),
    }
}

fn shape_position(cx: &mut Ctx, p: Option<Position>) -> Property<Vec2> {
    match p {
        Some(Position::Combined(p)) => p,
        Some(Position::Split { .. }) => {
            cx.warn(WarningKind::SplitShapePosition);
            Property::Static(Vec2::default())
        }
        None => Property::Static(Vec2::default()),
    }
}

pub(crate) fn blend_mode(cx: &mut Ctx, v: Option<i64>) -> BlendMode {
    let Some(v) = v else { return BlendMode::Normal };
    let mode = BlendMode::from_index(v).unwrap_or_else(|| {
        cx.warn(WarningKind::UnknownEnumValue);
        BlendMode::Normal
    });
    match mode {
        BlendMode::Normal => {}
        BlendMode::Multiply | BlendMode::Screen => cx.feature(Feature::BasicBlendMode),
        _ => cx.feature(Feature::OtherBlendMode),
    }
    mode
}

fn line(cx: &mut Ctx, r: &mut RawShape) -> StrokeLine {
    let cap = pick(
        cx,
        r.lc,
        LineCap::Round,
        &[
            (1, LineCap::Butt),
            (2, LineCap::Round),
            (3, LineCap::Square),
        ],
    );
    let join = pick(
        cx,
        r.lj,
        LineJoin::Round,
        &[
            (1, LineJoin::Miter),
            (2, LineJoin::Round),
            (3, LineJoin::Bevel),
        ],
    );
    let miter_limit = match (r.ml2.take(), r.ml.take()) {
        (Some(p), _) => p,
        (None, Some(ml)) => ml.scalar(cx),
        (None, None) => Property::Static(4.0),
    };
    let dashes = match r.d.take() {
        Some(DirOrDashes::Dashes(d)) => d,
        _ => Vec::new(),
    };
    if !dashes.is_empty() {
        cx.feature(Feature::DashedStroke);
    }
    StrokeLine {
        width: or_static(r.w.take(), 0.0),
        cap,
        join,
        miter_limit,
        dashes,
    }
}

fn fill_rule(cx: &mut Ctx, r: &RawShape) -> FillRule {
    let v = r.r.as_ref().and_then(NumOrProp::number).map(|n| n as i64);
    pick(
        cx,
        v,
        FillRule::NonZero,
        &[(1, FillRule::NonZero), (2, FillRule::EvenOdd)],
    )
}

fn gradient(cx: &mut Ctx, r: &mut RawShape) -> Gradient {
    let kind = pick(
        cx,
        r.t,
        GradientKind::Linear,
        &[
            (1, GradientKind::Linear),
            (2, GradientKind::Radial),
            (3, GradientKind::Conic),
        ],
    );
    match kind {
        GradientKind::Linear => {}
        GradientKind::Radial => cx.feature(Feature::RadialGradient),
        GradientKind::Conic => cx.feature(Feature::ConicGradient),
    }
    let (color_stop_count, stops) = match r.g.take() {
        Some(g) => g.split(cx),
        None => {
            cx.warn(WarningKind::BadGradient);
            (0, Property::Static(Default::default()))
        }
    };
    Gradient {
        kind,
        start: vec2(cx, r.s.take(), Vec2::default()),
        end: vec2(cx, r.e.take(), Vec2::default()),
        highlight_length: or_static(r.h.take(), 0.0),
        highlight_angle: scalar(cx, r.a.take(), 0.0),
        color_stop_count,
        stops,
    }
}

/// The transform of a `tr` item, from the superset record.
fn shape_transform(cx: &mut Ctx, r: &mut RawShape) -> Transform {
    let rotation = match (r.r.take(), r.rz.take()) {
        (Some(p), _) => p.scalar(cx),
        (None, Some(rz)) => rz,
        (None, None) => Property::Static(0.0),
    };
    let t = RawTransform {
        a: r.a.take().map(|p| convert(cx, p)),
        p: r.p.take(),
        s: r.s.take().map(|p| convert(cx, p)),
        r: Some(rotation),
        o: r.o.take(),
        sk: r.sk.take(),
        sa: r.sa.take(),
        rx: r.rx.take(),
        ry: r.ry.take(),
        or: r.or.take(),
        ..RawTransform::default()
    };
    t.build(cx).0
}

fn build(cx: &mut Ctx, mut r: RawShape) -> Result<Shape> {
    let ty = r.ty.take();
    let ty = ty.as_ref().map_or("", Word::as_str);
    let kind = match ty {
        "gr" => {
            cx.feature(Feature::Group);
            ShapeKind::Group {
                items: r.items.unwrap_or_default(),
            }
        }
        "sh" => {
            cx.feature(Feature::Path);
            let mut path = or_static(r.path.take(), Bezier::default());
            // Exporters before 4.4.18 put `closed` on the item instead of in each path value.
            if r.closed == Some(true) {
                for b in path.values_mut() {
                    b.closed = true;
                }
            }
            ShapeKind::Path {
                path,
                direction: direction(&r),
            }
        }
        "rc" => {
            cx.feature(Feature::Rect);
            ShapeKind::Rect {
                position: shape_position(cx, r.p.take()),
                size: vec2(cx, r.s.take(), Vec2::default()),
                roundness: r.r.take().map_or(Property::Static(0.0), |p| p.scalar(cx)),
                direction: direction(&r),
            }
        }
        "el" => {
            cx.feature(Feature::Ellipse);
            ShapeKind::Ellipse {
                position: shape_position(cx, r.p.take()),
                size: vec2(cx, r.s.take(), Vec2::default()),
                direction: direction(&r),
            }
        }
        "sr" => {
            cx.feature(Feature::Polystar);
            let points = or_static(r.pt.take(), 5.0);
            let max = cx.opts.max_polystar_points as f32;
            if points.values().iter().any(|&n| n > max) {
                return Err(cx.limit(Limit::PolystarPoints));
            }
            let star_type = pick(
                cx,
                r.sy,
                StarType::Star,
                &[(1, StarType::Star), (2, StarType::Polygon)],
            );
            ShapeKind::Polystar(Polystar {
                position: shape_position(cx, r.p.take()),
                outer_radius: scalar(cx, r.or.take(), 0.0),
                outer_roundness: or_static(r.os.take(), 0.0),
                inner_radius: or_static(r.ir.take(), 0.0),
                inner_roundness: or_static(r.is.take(), 0.0),
                rotation: r.r.take().map_or(Property::Static(0.0), |p| p.scalar(cx)),
                points,
                star_type,
                direction: direction(&r),
            })
        }
        "fl" => {
            cx.feature(Feature::Fill);
            let rule = fill_rule(cx, &r);
            ShapeKind::Fill(Fill {
                color: color(cx, r.c.take()),
                opacity: or_static(r.o.take(), 100.0),
                rule,
            })
        }
        "st" => {
            cx.feature(Feature::Stroke);
            ShapeKind::Stroke(Stroke {
                color: color(cx, r.c.take()),
                opacity: or_static(r.o.take(), 100.0),
                line: line(cx, &mut r),
            })
        }
        "gf" => {
            cx.feature(Feature::GradientFill);
            let rule = fill_rule(cx, &r);
            ShapeKind::GradientFill(GradientFill {
                gradient: gradient(cx, &mut r),
                opacity: or_static(r.o.take(), 100.0),
                rule,
            })
        }
        "gs" => {
            cx.feature(Feature::GradientStroke);
            ShapeKind::GradientStroke(Box::new(GradientStroke {
                gradient: gradient(cx, &mut r),
                opacity: or_static(r.o.take(), 100.0),
                line: line(cx, &mut r),
            }))
        }
        "tr" => ShapeKind::Transform(shape_transform(cx, &mut r)),
        "tm" => {
            cx.feature(Feature::Trim);
            let mode = pick(
                cx,
                r.m,
                TrimMode::Simultaneous,
                &[(1, TrimMode::Simultaneous), (2, TrimMode::Individually)],
            );
            ShapeKind::Trim(Trim {
                start: scalar(cx, r.s.take(), 0.0),
                end: scalar(cx, r.e.take(), 100.0),
                offset: or_static(r.o.take(), 0.0),
                mode,
            })
        }
        "rd" => {
            cx.feature(Feature::RoundCorners);
            ShapeKind::RoundCorners {
                radius: r.r.take().map_or(Property::Static(0.0), |p| p.scalar(cx)),
            }
        }
        "rp" => {
            cx.feature(Feature::Repeater);
            let composite = pick(
                cx,
                r.m,
                RepeaterComposite::Above,
                &[(1, RepeaterComposite::Above), (2, RepeaterComposite::Below)],
            );
            let (transform, start_opacity, end_opacity) = r.tr.take().unwrap_or_default().build(cx);
            ShapeKind::Repeater(Box::new(Repeater {
                copies: scalar(cx, r.c.take(), 1.0),
                offset: or_static(r.o.take(), 0.0),
                composite,
                transform,
                start_opacity: start_opacity.unwrap_or(Property::Static(100.0)),
                end_opacity: end_opacity.unwrap_or(Property::Static(100.0)),
            }))
        }
        "mm" => {
            cx.feature(Feature::MergePaths);
            let mode = pick(
                cx,
                r.mm,
                MergeMode::Normal,
                &[
                    (1, MergeMode::Normal),
                    (2, MergeMode::Add),
                    (3, MergeMode::Subtract),
                    (4, MergeMode::Intersect),
                    (5, MergeMode::ExcludeIntersections),
                ],
            );
            ShapeKind::MergePaths { mode }
        }
        "op" => {
            cx.feature(Feature::OffsetPath);
            let join = pick(
                cx,
                r.lj,
                LineJoin::Miter,
                &[
                    (1, LineJoin::Miter),
                    (2, LineJoin::Round),
                    (3, LineJoin::Bevel),
                ],
            );
            ShapeKind::OffsetPath {
                amount: scalar(cx, r.a.take(), 0.0),
                join,
                miter_limit: r.ml.take().map_or(Property::Static(4.0), |p| p.scalar(cx)),
            }
        }
        "zz" => {
            cx.feature(Feature::ZigZag);
            ShapeKind::ZigZag {
                frequency: r.r.take().map_or(Property::Static(0.0), |p| p.scalar(cx)),
                amplitude: scalar(cx, r.s.take(), 0.0),
                point_type: or_static(r.pt.take(), 1.0),
            }
        }
        "pb" => {
            cx.feature(Feature::PuckerBloat);
            ShapeKind::PuckerBloat {
                amount: scalar(cx, r.a.take(), 0.0),
            }
        }
        "tw" => {
            cx.feature(Feature::Twist);
            ShapeKind::Twist {
                angle: scalar(cx, r.a.take(), 0.0),
                center: vec2(cx, r.c.take(), Vec2::default()),
            }
        }
        "no" => ShapeKind::NoStyle,
        _ => {
            cx.feature(Feature::UnknownShape);
            ShapeKind::Unknown { ty: ty.into() }
        }
    };
    let blend_mode = blend_mode(cx, r.blend_mode);
    Ok(Shape {
        name: r.name,
        match_name: r.match_name,
        hidden: r.hidden,
        blend_mode,
        kind,
    })
}

fn color(cx: &mut Ctx, p: Option<Property<Vector>>) -> Property<Color> {
    match p {
        Some(p) => convert(cx, p),
        None => Property::Static(Color::BLACK),
    }
}
