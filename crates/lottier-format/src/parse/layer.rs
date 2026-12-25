//! Layers, transforms, masks, effects and layer styles.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};

use super::prim::{LooseInt, Word, hex_color};
use super::shape::{ShapeList, blend_mode};
use super::text::RawText;
use super::{Ctx, FromMap, LayerLinks, ObjectOrSkip, Parse, elements, fields, skip, value};
use crate::model::{
    Bezier, Color, Effect, EffectValue, Layer, LayerKind, LayerRange, LayerStyle, Mask, MaskMode,
    Position, Property, ShapeRange, Transform, Vec2, Vector,
};
use crate::options::Limit;
use crate::report::{Feature, WarningKind};

/// Every key of a transform (`ks`, `tr`), including the repeater's `so` and `eo`.
#[derive(Default)]
pub(crate) struct RawTransform {
    pub a: Option<Property<Vec2>>,
    pub p: Option<Position>,
    pub s: Option<Property<Vec2>>,
    pub r: Option<Property<f32>>,
    pub rz: Option<Property<f32>>,
    pub o: Option<Property<f32>>,
    pub sk: Option<Property<f32>>,
    pub sa: Option<Property<f32>>,
    pub rx: Option<Property<f32>>,
    pub ry: Option<Property<f32>>,
    pub or: Option<Property<Vector>>,
    pub so: Option<Property<f32>>,
    pub eo: Option<Property<f32>>,
}

impl FromMap for RawTransform {
    const EXPECTING: &'static str = "a transform";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut t = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "a" => t.a = value(cx, map)?,
                "p" => t.p = value(cx, map)?,
                "s" => t.s = value(cx, map)?,
                "r" => t.r = value(cx, map)?,
                "rz" => t.rz = value(cx, map)?,
                "o" => t.o = value(cx, map)?,
                "sk" => t.sk = value(cx, map)?,
                "sa" => t.sa = value(cx, map)?,
                "rx" => t.rx = value(cx, map)?,
                "ry" => t.ry = value(cx, map)?,
                "or" => t.or = value(cx, map)?,
                "so" => t.so = value(cx, map)?,
                "eo" => t.eo = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(t)
    }
}
super::parse_map!(RawTransform);

impl RawTransform {
    /// The transform, plus the repeater's start and end opacity if present.
    pub fn build(self, cx: &mut Ctx) -> (Transform, Option<Property<f32>>, Option<Property<f32>>) {
        if self.rx.is_some() || self.ry.is_some() || self.or.is_some() {
            cx.feature(Feature::ThreeD);
        }
        let d = Transform::default();
        let t = Transform {
            anchor: self.a.unwrap_or(d.anchor),
            position: self.p.unwrap_or(d.position),
            scale: self.s.unwrap_or(d.scale),
            rotation: self.r.or(self.rz).unwrap_or(d.rotation),
            opacity: self.o.unwrap_or(d.opacity),
            skew: self.sk.unwrap_or(d.skew),
            skew_axis: self.sa.unwrap_or(d.skew_axis),
            rotation_x: self.rx,
            rotation_y: self.ry,
            orientation: self.or,
        };
        (t, self.so, self.eo)
    }
}

impl FromMap for Mask {
    const EXPECTING: &'static str = "a mask";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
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
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "nm" => m.name = value(cx, map)?,
                "inv" => m.inverted = value(cx, map)?,
                "mode" => {
                    let mode: Option<Word> = value(cx, map)?;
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
                "pt" => m.path = value(cx, map)?,
                "o" => m.opacity = value(cx, map)?,
                "x" => {
                    m.expansion = value(cx, map)?;
                    if m.expansion != Property::Static(0.0) {
                        cx.feature(Feature::MaskExpansion);
                    }
                }
                "f" => {
                    let f: Property<Vec2> = value(cx, map)?;
                    if f.values().iter().any(|v| v.x != 0.0 || v.y != 0.0) {
                        cx.feature(Feature::MaskFeather);
                    }
                    m.feather = Some(f);
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}
super::parse_map!(Mask);

impl FromMap for EffectValue {
    const EXPECTING: &'static str = "an effect parameter";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        cx.count(Limit::Effects, 1)?;
        let mut v = EffectValue {
            ty: -1,
            name: None,
            match_name: None,
            value: None,
            values: Vec::new(),
        };
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "ty" => v.ty = value::<LooseInt, _>(cx, map)?.0.unwrap_or(-1),
                "nm" => v.name = value(cx, map)?,
                "mn" => v.match_name = value(cx, map)?,
                "v" => v.value = value(cx, map)?,
                "ef" => {
                    cx.enter()?;
                    v.values = value(cx, map)?;
                    cx.leave();
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(v)
    }
}
super::parse_map!(EffectValue);

impl FromMap for Effect {
    const EXPECTING: &'static str = "an effect";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        cx.count(Limit::Effects, 1)?;
        let mut e = Effect {
            ty: -1,
            name: None,
            match_name: None,
            enabled: true,
            values: Vec::new(),
        };
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "ty" => e.ty = value::<LooseInt, _>(cx, map)?.0.unwrap_or(-1),
                "nm" => e.name = value(cx, map)?,
                "mn" => e.match_name = value(cx, map)?,
                "en" => e.enabled = value(cx, map)?,
                "ef" => e.values = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(e)
    }
}
super::parse_map!(Effect);

impl FromMap for LayerStyle {
    const EXPECTING: &'static str = "a layer style";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut s = LayerStyle { ty: -1, name: None };
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "ty" => s.ty = value::<LooseInt, _>(cx, map)?.0.unwrap_or(-1),
                "nm" => s.name = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(s)
    }
}
super::parse_map!(LayerStyle);

/// Every key any layer can have. Layer keys do not change meaning with `ty`.
#[derive(Default)]
struct RawLayer {
    ty: Option<i64>,
    name: Option<String>,
    links: LayerLinks,
    transform: Option<RawTransform>,
    ip: Option<f32>,
    op: Option<f32>,
    st: Option<f32>,
    sr: Option<f32>,
    tm: Option<Property<f32>>,
    ao: bool,
    ddd: bool,
    hd: bool,
    bm: Option<i64>,
    masks: Vec<Mask>,
    td: bool,
    effects: Vec<Effect>,
    styles: Vec<LayerStyle>,
    ct: bool,
    mb: bool,
    cl: Option<String>,
    ln: Option<String>,
    w: Option<f32>,
    h: Option<f32>,
    sc: Option<String>,
    sw: Option<f32>,
    sh: Option<f32>,
    shapes: Option<ShapeRange>,
    text: Option<RawText>,
    pe: Option<Property<f32>>,
}

/// A layer list (`layers`), stored contiguously in `Ctx::layers`.
pub(crate) struct LayerList(pub LayerRange);

impl Parse for LayerList {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = LayerList;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of layers")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<LayerList, A::Error> {
                let mut items: Vec<(Layer, LayerLinks)> = Vec::new();
                elements::<Option<LayerWithLinks>, A>(self.0, &mut seq, |_, l| {
                    items.extend(l.map(|l| (l.0, l.1)));
                    Ok(())
                })?;
                let cx = self.0;
                let start = u32::try_from(cx.layers.len()).unwrap_or(u32::MAX);
                let len = u32::try_from(items.len()).unwrap_or(u32::MAX);
                for (layer, links) in items {
                    cx.layers.push(layer);
                    cx.links.push(links);
                }
                Ok(LayerList(LayerRange { start, len }))
            }
            fn visit_unit<E: de::Error>(self) -> Result<LayerList, E> {
                Ok(LayerList(LayerRange::default()))
            }
        }
        d.deserialize_any(V(cx))
    }
}

struct LayerWithLinks(Layer, LayerLinks);

impl FromMap for LayerWithLinks {
    const EXPECTING: &'static str = "a layer";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        cx.count(Limit::Layers, 1)?;
        let mut r = RawLayer::default();
        r.links.path = cx.path_string();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "ty" => r.ty = value(cx, map)?,
                "nm" => r.name = value(cx, map)?,
                "ind" => r.links.ind = value(cx, map)?,
                "parent" => r.links.parent = value(cx, map)?,
                "refId" => r.links.ref_id = value(cx, map)?,
                "tt" => r.links.matte_mode = value::<Option<i64>, _>(cx, map)?.unwrap_or(0),
                "tp" => r.links.matte_parent = value(cx, map)?,
                "td" => r.td = value(cx, map)?,
                "ks" => r.transform = value(cx, map)?,
                "ip" => r.ip = value(cx, map)?,
                "op" => r.op = value(cx, map)?,
                "st" => r.st = value(cx, map)?,
                "sr" => r.sr = value(cx, map)?,
                "tm" => r.tm = value(cx, map)?,
                "ao" => r.ao = value(cx, map)?,
                "ddd" => r.ddd = value(cx, map)?,
                "hd" => r.hd = value(cx, map)?,
                "bm" => r.bm = value(cx, map)?,
                "masksProperties" => r.masks = value(cx, map)?,
                "ef" => r.effects = value(cx, map)?,
                "sy" => {
                    // Some exporters put match-name strings in this array; they are skipped.
                    let styles: Vec<ObjectOrSkip<LayerStyle>> = value(cx, map)?;
                    r.styles = styles.into_iter().filter_map(|s| s.0).collect();
                }
                "ct" => r.ct = value(cx, map)?,
                "mb" => r.mb = value(cx, map)?,
                "cl" => r.cl = value(cx, map)?,
                "ln" => r.ln = value(cx, map)?,
                "w" => r.w = value(cx, map)?,
                "h" => r.h = value(cx, map)?,
                "sc" => r.sc = value(cx, map)?,
                "sw" => r.sw = value(cx, map)?,
                "sh" => r.sh = value(cx, map)?,
                "shapes" => r.shapes = value::<Option<ShapeList>, _>(cx, map)?.map(|l| l.0),
                "t" => r.text = value(cx, map)?,
                "pe" => r.pe = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        build(cx, r)
    }
}
super::parse_map!(LayerWithLinks);

fn build<E: de::Error>(cx: &mut Ctx, r: RawLayer) -> Result<LayerWithLinks, E> {
    let ty = r.ty.unwrap_or_else(|| {
        cx.warn(WarningKind::MissingLayerType);
        -1
    });
    let kind = match ty {
        0 => {
            cx.feature(Feature::PrecompLayer);
            LayerKind::Precomp {
                asset: None,
                width: r.w.unwrap_or(0.0),
                height: r.h.unwrap_or(0.0),
            }
        }
        1 => {
            cx.feature(Feature::SolidLayer);
            let color = match r.sc.as_deref() {
                Some(s) => hex_color(s).unwrap_or_else(|| {
                    cx.warn(WarningKind::BadColor);
                    Color::BLACK
                }),
                None => Color::BLACK,
            };
            LayerKind::Solid {
                color,
                width: r.sw.unwrap_or(0.0),
                height: r.sh.unwrap_or(0.0),
            }
        }
        2 => {
            cx.feature(Feature::ImageLayer);
            LayerKind::Image { asset: None }
        }
        3 => {
            cx.feature(Feature::NullLayer);
            LayerKind::Null
        }
        4 => {
            cx.feature(Feature::ShapeLayer);
            LayerKind::Shape {
                shapes: r.shapes.unwrap_or_default(),
            }
        }
        5 => {
            cx.feature(Feature::TextLayer);
            LayerKind::Text(r.text.map(|t| t.build(cx)).unwrap_or_default())
        }
        6 => {
            cx.feature(Feature::AudioLayer);
            LayerKind::Audio { asset: None }
        }
        13 => {
            cx.feature(Feature::CameraLayer);
            cx.feature(Feature::ThreeD);
            LayerKind::Camera { perspective: r.pe }
        }
        15 => {
            cx.feature(Feature::DataLayer);
            LayerKind::Data { asset: None }
        }
        _ => {
            cx.feature(Feature::UnknownLayer);
            LayerKind::Unknown { ty }
        }
    };
    let transform = match r.transform {
        Some(t) => t.build(cx).0,
        None => {
            cx.warn(WarningKind::MissingTransform);
            Transform::default()
        }
    };
    let time_stretch = match r.sr {
        None => 1.0,
        Some(1.0) => 1.0,
        Some(0.0) => {
            cx.warn(WarningKind::ZeroTimeStretch);
            1.0
        }
        Some(sr) => {
            cx.feature(Feature::TimeStretch);
            sr
        }
    };
    if r.tm.is_some() {
        cx.feature(Feature::TimeRemap);
    }
    if r.ao {
        cx.feature(Feature::AutoOrient);
    }
    if r.ddd {
        cx.feature(Feature::ThreeD);
    }
    if r.links.parent.is_some() {
        cx.feature(Feature::Parenting);
    }
    if !r.masks.is_empty() {
        cx.feature(Feature::Masks);
    }
    if !r.effects.is_empty() {
        cx.feature(Feature::Effects);
    }
    if !r.styles.is_empty() {
        cx.feature(Feature::LayerStyles);
    }
    if r.mb {
        cx.feature(Feature::MotionBlur);
    }
    let blend_mode = blend_mode(cx, r.bm);
    let layer = Layer {
        name: r.name,
        index: r.links.ind,
        parent: None,
        kind,
        transform,
        in_point: r.ip.unwrap_or(0.0),
        out_point: r.op.unwrap_or(0.0),
        start_time: r.st.unwrap_or(0.0),
        time_stretch,
        time_remap: r.tm,
        auto_orient: r.ao,
        three_d: r.ddd,
        hidden: r.hd,
        blend_mode,
        masks: r.masks,
        matte: None,
        is_matte_source: r.td,
        effects: r.effects,
        styles: r.styles,
        collapse_transform: r.ct,
        motion_blur: r.mb,
        class: r.cl,
        element_id: r.ln,
    };
    Ok(LayerWithLinks(layer, r.links))
}

#[cfg(feature = "bench-internals")]
#[path = "proto_layer.rs"]
mod rd;
