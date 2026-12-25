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
