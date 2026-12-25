//! Shape items.
//!
//! A shape item's keys mean different things depending on its `ty` (`r` is a fill rule number
//! in a fill but a roundness property in a rectangle; `c` is a colour in a fill but the copy
//! count of a repeater), and `ty` is not always the first key. So every key is read into one
//! superset record, and the keys whose meaning depends on `ty` are read in a generic form
//! (a [`Vector`] property, or a number-or-property) and converted once `ty` is known. Every
//! value is read exactly once, whatever the key order.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};

use super::layer::RawTransform;
use super::prim::Word;
use super::property::{GradientData, convert};
use super::{Ctx, FromMap, Parse, elements, fields, skip, value};
use crate::model::{
    Bezier, BlendMode, Color, Dash, DashKind, Direction, Fill, FillRule, Gradient, GradientFill,
    GradientKind, GradientStroke, LineCap, LineJoin, MergeMode, Polystar, Position, Property,
    Repeater, RepeaterComposite, Shape, ShapeKind, ShapeRange, StarType, Stroke, StrokeLine,
    Transform, Trim, TrimMode, Vec2, Vector,
};
use crate::options::Limit;
use crate::report::{Feature, WarningKind};

/// A list of shape items (`shapes`, `it`), stored contiguously in `Ctx::shapes`.
pub(crate) struct ShapeList(pub ShapeRange);

impl Parse for ShapeList {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = ShapeList;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of shape items")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ShapeList, A::Error> {
                let mut items = self.0.shape_lists.pop().unwrap_or_default();
                elements::<Option<Shape>, A>(self.0, &mut seq, |_, s| {
                    items.extend(s);
                    Ok(())
                })?;
                let range = append(self.0, &mut items);
                self.0.shape_lists.push(items);
                Ok(ShapeList(range))
            }
            fn visit_unit<E: de::Error>(self) -> Result<ShapeList, E> {
                Ok(ShapeList(ShapeRange::default()))
            }
        }
        d.deserialize_any(V(cx))
    }
}

/// Moves finished items into the arena so a list's items are contiguous, leaving `items` empty.
fn append(cx: &mut Ctx, items: &mut Vec<Shape>) -> ShapeRange {
    let start = u32::try_from(cx.shapes.len()).unwrap_or(u32::MAX);
    let len = u32::try_from(items.len()).unwrap_or(u32::MAX);
    cx.shapes.append(items);
    ShapeRange { start, len }
}

/// A key that is a number for some `ty` values and a property for others.
enum NumOrProp {
    Num(f32),
    Prop(Property<Vector>),
}

impl Parse for NumOrProp {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = NumOrProp;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number or a property")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<NumOrProp, E> {
                super::prim::finite(self.0, v).map(NumOrProp::Num)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<NumOrProp, E> {
                Ok(NumOrProp::Num(v as f32))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<NumOrProp, E> {
                Ok(NumOrProp::Num(v as f32))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<NumOrProp, A::Error> {
                Property::<Vector>::parse(self.0, de::value::MapAccessDeserializer::new(map))
                    .map(NumOrProp::Prop)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<NumOrProp, A::Error> {
                Property::<Vector>::parse(self.0, de::value::SeqAccessDeserializer::new(seq))
                    .map(NumOrProp::Prop)
            }
        }
        d.deserialize_any(V(cx))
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
    Dir(i64),
    Dashes(Vec<Dash>),
}

impl Parse for DirOrDashes {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = DirOrDashes;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a direction or a dash list")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<DirOrDashes, E> {
                Ok(DirOrDashes::Dir(if v.is_finite() { v as i64 } else { 1 }))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<DirOrDashes, E> {
                Ok(DirOrDashes::Dir(v))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<DirOrDashes, E> {
                Ok(DirOrDashes::Dir(i64::try_from(v).unwrap_or(1)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<DirOrDashes, A::Error> {
                let cx = self.0;
                let max = cx.opts.max_dash_segments;
                let mut dashes = Vec::new();
                elements::<Option<Dash>, A>(cx, &mut seq, |cx, dash| {
                    if let Some(dash) = dash {
                        if dashes.len() >= max {
                            return Err(cx.limit(Limit::DashSegments));
                        }
                        dashes.push(dash);
                    }
                    Ok(())
                })?;
                Ok(DirOrDashes::Dashes(dashes))
            }
        }
        d.deserialize_any(V(cx))
    }
}

impl FromMap for Dash {
    const EXPECTING: &'static str = "a dash entry";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut kind = DashKind::Dash;
        let mut length = Property::Static(0.0);
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "n" => {
                    let n: Option<Word> = value(cx, map)?;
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
                "v" => length = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Self { kind, length })
    }
}

super::parse_map!(Dash);

/// Every key any shape item can have.
#[derive(Default)]
struct RawShape {
    ty: Option<Word>,
    name: Option<String>,
    match_name: Option<String>,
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

impl Parse for Shape {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = Shape;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a shape item")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Shape, A::Error> {
                let cx = self.0;
                cx.count(Limit::Shapes, 1)?;
                let mut r = RawShape::default();
                fields(cx, &mut map, |cx, map, key| read_key(cx, map, key, &mut r))?;
                build(cx, r)
            }
        }
        d.deserialize_map(V(cx))
    }
}

fn read_key<'de, A: MapAccess<'de>>(
    cx: &mut Ctx,
    map: &mut A,
    key: &str,
    r: &mut RawShape,
) -> Result<(), A::Error> {
    match key {
        "ty" => r.ty = value(cx, map)?,
        "nm" => r.name = value(cx, map)?,
        "mn" => r.match_name = value(cx, map)?,
        "hd" => r.hidden = value(cx, map)?,
        "bm" => r.blend_mode = value(cx, map)?,
        "it" => {
            cx.enter()?;
            let list: Option<ShapeList> = value(cx, map)?;
            cx.leave();
            r.items = list.map(|l| l.0);
        }
        "ks" => r.path = value(cx, map)?,
        "closed" => r.closed = value(cx, map)?,
        "d" => r.d = value(cx, map)?,
        "p" => r.p = value(cx, map)?,
        "s" => r.s = value(cx, map)?,
        "e" => r.e = value(cx, map)?,
        "c" => r.c = value(cx, map)?,
        "a" => r.a = value(cx, map)?,
        "r" => r.r = value(cx, map)?,
        "or" => r.or = value(cx, map)?,
        "o" => r.o = value(cx, map)?,
        "w" => r.w = value(cx, map)?,
        "h" => r.h = value(cx, map)?,
        "os" => r.os = value(cx, map)?,
        "ir" => r.ir = value(cx, map)?,
        "is" => r.is = value(cx, map)?,
        "pt" => r.pt = value(cx, map)?,
        "sk" => r.sk = value(cx, map)?,
        "sa" => r.sa = value(cx, map)?,
        "rx" => r.rx = value(cx, map)?,
        "ry" => r.ry = value(cx, map)?,
        "rz" => r.rz = value(cx, map)?,
        "sy" => r.sy = value(cx, map)?,
        "lc" => r.lc = value(cx, map)?,
        "lj" => r.lj = value(cx, map)?,
        "m" => r.m = value(cx, map)?,
        "mm" => r.mm = value(cx, map)?,
        "t" => r.t = value(cx, map)?,
        "ml" => r.ml = value(cx, map)?,
        "ml2" => r.ml2 = value(cx, map)?,
        "g" => r.g = value(cx, map)?,
        "tr" => r.tr = value(cx, map)?,
        _ => skip(map)?,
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
        Some(DirOrDashes::Dir(2 | 3)) => Direction::Reversed,
        _ => Direction::Normal,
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

fn build<E: de::Error>(cx: &mut Ctx, mut r: RawShape) -> Result<Shape, E> {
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
            ShapeKind::GradientStroke(GradientStroke {
                gradient: gradient(cx, &mut r),
                opacity: or_static(r.o.take(), 100.0),
                line: line(cx, &mut r),
            })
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
            ShapeKind::Repeater(Repeater {
                copies: scalar(cx, r.c.take(), 1.0),
                offset: or_static(r.o.take(), 0.0),
                composite,
                transform,
                start_opacity: start_opacity.unwrap_or(Property::Static(100.0)),
                end_opacity: end_opacity.unwrap_or(Property::Static(100.0)),
            })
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

#[cfg(feature = "bench-internals")]
#[path = "proto_shape.rs"]
mod rd;
