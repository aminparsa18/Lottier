//! Prototype (feature `bench-internals`): shape items read with the hand-written reader,
//! mirroring the serde visitors of `shape.rs` key by key. A child module of `shape.rs`, so it
//! fills the same `RawShape` and calls the same `build`.

use super::*;
use crate::parse::proto::{Read, elements, expect_object, fields, num_f32, property, read};
use crate::parse::reader::{Kind, Num, Reader, Result};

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
        let mut items = cx.shape_lists.pop().unwrap_or_default();
        elements(cx, r, |cx, r| {
            items.extend(read::<Option<Shape>>(cx, r)?);
            Ok(())
        })?;
        let range = append(cx, &mut items);
        cx.shape_lists.push(items);
        Ok(ShapeList(range))
    }
}

impl Read for NumOrProp {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Number => {
                let n = r.number()?;
                Ok(NumOrProp::Num(num_f32(cx, n)?))
            }
            Kind::Object | Kind::Array => property::<Vector>(cx, r).map(NumOrProp::Prop),
            _ => Err(r.wrong_type("expected a number or a property")),
        }
    }
}

impl Read for DirOrDashes {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Number => Ok(DirOrDashes::Dir(match r.number()? {
                Num::Int(v) => v,
                Num::UInt(v) => i64::try_from(v).unwrap_or(1),
                Num::Float(v) if v.is_finite() => v as i64,
                Num::Float(_) => 1,
            })),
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

impl Read for Shape {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a shape item")?;
        cx.count(Limit::Shapes, 1)?;
        let mut s = RawShape::default();
        fields(cx, r, |cx, r, key| read_key(cx, r, key, &mut s))?;
        build(cx, s)
    }
}

fn read_key(cx: &mut Ctx, r: &mut Reader<'_>, key: &str, s: &mut RawShape) -> Result<()> {
    match key {
        "ty" => s.ty = read(cx, r)?,
        "nm" => s.name = read(cx, r)?,
        "mn" => s.match_name = read(cx, r)?,
        "hd" => s.hidden = read(cx, r)?,
        "bm" => s.blend_mode = read(cx, r)?,
        "it" => {
            cx.enter()?;
            let list: Option<ShapeList> = read(cx, r)?;
            cx.leave();
            s.items = list.map(|l| l.0);
        }
        "ks" => s.path = read(cx, r)?,
        "closed" => s.closed = read(cx, r)?,
        "d" => s.d = read(cx, r)?,
        "p" => s.p = read(cx, r)?,
        "s" => s.s = read(cx, r)?,
        "e" => s.e = read(cx, r)?,
        "c" => s.c = read(cx, r)?,
        "a" => s.a = read(cx, r)?,
        "r" => s.r = read(cx, r)?,
        "or" => s.or = read(cx, r)?,
        "o" => s.o = read(cx, r)?,
        "w" => s.w = read(cx, r)?,
        "h" => s.h = read(cx, r)?,
        "os" => s.os = read(cx, r)?,
        "ir" => s.ir = read(cx, r)?,
        "is" => s.is = read(cx, r)?,
        "pt" => s.pt = read(cx, r)?,
        "sk" => s.sk = read(cx, r)?,
        "sa" => s.sa = read(cx, r)?,
        "rx" => s.rx = read(cx, r)?,
        "ry" => s.ry = read(cx, r)?,
        "rz" => s.rz = read(cx, r)?,
        "sy" => s.sy = read(cx, r)?,
        "lc" => s.lc = read(cx, r)?,
        "lj" => s.lj = read(cx, r)?,
        "m" => s.m = read(cx, r)?,
        "mm" => s.mm = read(cx, r)?,
        "t" => s.t = read(cx, r)?,
        "ml" => s.ml = read(cx, r)?,
        "ml2" => s.ml2 = read(cx, r)?,
        "g" => s.g = read(cx, r)?,
        "tr" => s.tr = read(cx, r)?,
        _ => r.skip()?,
    }
    Ok(())
}
