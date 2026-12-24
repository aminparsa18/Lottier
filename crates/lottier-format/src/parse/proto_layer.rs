//! Prototype (feature `bench-internals`): layers, transforms, masks, effects and layer styles
//! read with the hand-written reader, mirroring the serde visitors of `layer.rs`. A child module
//! of `layer.rs`, so it fills the same `RawLayer` and calls the same `build`.

use super::*;
use crate::parse::proto::{Read, elements, expect_object, fields, read};
use crate::parse::reader::{Kind, ReadError, Reader, Result};

impl Read for RawTransform {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a transform")?;
        let mut t = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "a" => t.a = read(cx, r)?,
                "p" => t.p = read(cx, r)?,
                "s" => t.s = read(cx, r)?,
                "r" => t.r = read(cx, r)?,
                "rz" => t.rz = read(cx, r)?,
                "o" => t.o = read(cx, r)?,
                "sk" => t.sk = read(cx, r)?,
                "sa" => t.sa = read(cx, r)?,
                "rx" => t.rx = read(cx, r)?,
                "ry" => t.ry = read(cx, r)?,
                "or" => t.or = read(cx, r)?,
                "so" => t.so = read(cx, r)?,
                "eo" => t.eo = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(t)
    }
}

impl Read for Mask {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a mask")?;
        cx.count(Limit::Masks, 1)?;
        let mut m = Mask {
            name: None,
            mode: MaskMode::default(),
            inverted: false,
            path: Property::Static(Bezier::default()),
            opacity: Property::Static(100.0),
            expansion: Property::Static(0.0),
            feather: None,
        };
        fields(cx, r, |cx, r, key| {
            match key {
                "nm" => m.name = read(cx, r)?,
                "inv" => m.inverted = read(cx, r)?,
                "mode" => {
                    let mode: Option<Word> = read(cx, r)?;
                    m.mode = match mode.as_ref().map(Word::as_str) {
                        Some("n") => MaskMode::None,
                        Some("a") => MaskMode::Add,
                        Some("s") => MaskMode::Subtract,
                        Some("i") | None => MaskMode::Intersect,
                        Some("l") => MaskMode::Lighten,
                        Some("d") => MaskMode::Darken,
                        Some("f") => MaskMode::Difference,
                        Some(_) => {
                            cx.warn(WarningKind::UnknownEnumValue);
                            MaskMode::None
                        }
                    };
                }
                "pt" => m.path = read(cx, r)?,
                "o" => m.opacity = read(cx, r)?,
                "x" => {
                    m.expansion = read(cx, r)?;
                    if m.expansion != Property::Static(0.0) {
                        cx.feature(Feature::MaskExpansion);
                    }
                }
                "f" => {
                    let f: Property<Vec2> = read(cx, r)?;
                    if f.values().iter().any(|v| v.x != 0.0 || v.y != 0.0) {
                        cx.feature(Feature::MaskFeather);
                    }
                    m.feather = Some(f);
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}

impl Read for EffectValue {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected an effect parameter")?;
        cx.count(Limit::Effects, 1)?;
        let mut v = EffectValue {
            ty: -1,
            name: None,
            match_name: None,
            value: None,
            values: Vec::new(),
        };
        fields(cx, r, |cx, r, key| {
            match key {
                "ty" => v.ty = read::<LooseInt>(cx, r)?.0.unwrap_or(-1),
                "nm" => v.name = read(cx, r)?,
                "mn" => v.match_name = read(cx, r)?,
                "v" => v.value = read(cx, r)?,
                "ef" => {
                    cx.enter()?;
                    v.values = read(cx, r)?;
                    cx.leave();
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(v)
    }
}

impl Read for Effect {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected an effect")?;
        cx.count(Limit::Effects, 1)?;
        let mut e = Effect {
            ty: -1,
            name: None,
            match_name: None,
            enabled: true,
            values: Vec::new(),
        };
        fields(cx, r, |cx, r, key| {
            match key {
                "ty" => e.ty = read::<LooseInt>(cx, r)?.0.unwrap_or(-1),
                "nm" => e.name = read(cx, r)?,
                "mn" => e.match_name = read(cx, r)?,
                "en" => e.enabled = read(cx, r)?,
                "ef" => e.values = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(e)
    }
}

impl Read for LayerStyle {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a layer style")?;
        let mut s = LayerStyle { ty: -1, name: None };
        fields(cx, r, |cx, r, key| {
            match key {
                "ty" => s.ty = read::<LooseInt>(cx, r)?.0.unwrap_or(-1),
                "nm" => s.name = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(s)
    }
}

impl Read for LayerList {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Null => {
                r.null()?;
                return Ok(LayerList(LayerRange::default()));
            }
            Kind::Array => {}
            _ => return Err(r.wrong_type("expected an array of layers")),
        }
        let mut items: Vec<(Layer, LayerLinks)> = Vec::new();
        elements(cx, r, |cx, r| {
            items.extend(read::<Option<LayerWithLinks>>(cx, r)?.map(|l| (l.0, l.1)));
            Ok(())
        })?;
        let start = u32::try_from(cx.layers.len()).unwrap_or(u32::MAX);
        let len = u32::try_from(items.len()).unwrap_or(u32::MAX);
        for (layer, links) in items {
            cx.layers.push(layer);
            cx.links.push(links);
        }
        Ok(LayerList(LayerRange { start, len }))
    }
}

impl Read for LayerWithLinks {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a layer")?;
        cx.count(Limit::Layers, 1)?;
        let mut l = RawLayer::default();
        l.links.path = cx.path_string();
        fields(cx, r, |cx, r, key| {
            match key {
                "ty" => l.ty = read(cx, r)?,
                "nm" => l.name = read(cx, r)?,
                "ind" => l.links.ind = read(cx, r)?,
                "parent" => l.links.parent = read(cx, r)?,
                "refId" => l.links.ref_id = read(cx, r)?,
                "tt" => l.links.matte_mode = read::<Option<i64>>(cx, r)?.unwrap_or(0),
                "tp" => l.links.matte_parent = read(cx, r)?,
                "td" => l.td = read(cx, r)?,
                "ks" => l.transform = read(cx, r)?,
                "ip" => l.ip = read(cx, r)?,
                "op" => l.op = read(cx, r)?,
                "st" => l.st = read(cx, r)?,
                "sr" => l.sr = read(cx, r)?,
                "tm" => l.tm = read(cx, r)?,
                "ao" => l.ao = read(cx, r)?,
                "ddd" => l.ddd = read(cx, r)?,
                "hd" => l.hd = read(cx, r)?,
                "bm" => l.bm = read(cx, r)?,
                "masksProperties" => l.masks = read(cx, r)?,
                "ef" => l.effects = read(cx, r)?,
                "sy" => {
                    let styles: Vec<ObjectOrSkip<LayerStyle>> = read(cx, r)?;
                    l.styles = styles.into_iter().filter_map(|s| s.0).collect();
                }
                "ct" => l.ct = read(cx, r)?,
                "mb" => l.mb = read(cx, r)?,
                "cl" => l.cl = read(cx, r)?,
                "ln" => l.ln = read(cx, r)?,
                "w" => l.w = read(cx, r)?,
                "h" => l.h = read(cx, r)?,
                "sc" => l.sc = read(cx, r)?,
                "sw" => l.sw = read(cx, r)?,
                "sh" => l.sh = read(cx, r)?,
                "shapes" => l.shapes = read::<Option<ShapeList>>(cx, r)?.map(|s| s.0),
                // Text is not ported to the prototype.
                "t" => return Err(ReadError::Unsupported),
                "pe" => l.pe = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        build(cx, l)
    }
}
