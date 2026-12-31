//! Layers, transforms, masks, effects and layer styles.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use super::prim::{LooseInt, Word, hex_color};
use super::reader::{Kind, Reader, Result};
use super::shape::{ShapeList, blend_mode};
use super::text::RawText;
use super::{Ctx, LayerLinks, ObjectOrSkip, Read, elements, expect_object, fields, read};
use crate::model::{
    Bezier, Color, Effect, EffectValue, Layer, LayerKind, LayerRange, LayerStyle, Mask, MaskMode,
    Name, Position, Property, ShapeRange, Transform, Vec2, Vector,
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

impl RawTransform {
    /// The transform, plus the repeater's start and end opacity if present.
    pub fn build(self, cx: &mut Ctx) -> (Transform, Option<Property<f32>>, Option<Property<f32>>) {
        if self.rx.is_some() || self.ry.is_some() || self.or.is_some() {
            cx.feature(Feature::ThreeD);
        }
        let d = Transform::default();
        // As lottie-web (`TransformProperty.js`, D46): a transform with `rx` is 3D and turns by
        // `rz`, ignoring `r`; any other is 2D and turns by `r`, ignoring `rz`. A 3D transform
        // without `rz` (lottie-web throws on it) falls back to `r`.
        let rotation = if self.rx.is_some() {
            self.rz.or(self.r)
        } else {
            self.r
        };
        let t = Transform {
            anchor: self.a.unwrap_or(d.anchor),
            position: self.p.unwrap_or(d.position),
            scale: self.s.unwrap_or(d.scale),
            rotation: rotation.unwrap_or(d.rotation),
            opacity: self.o.unwrap_or(d.opacity),
            skew: self.sk.unwrap_or(d.skew),
            skew_axis: self.sa.unwrap_or(d.skew_axis),
            rotation_x: self.rx.map(Box::new),
            rotation_y: self.ry.map(Box::new),
            orientation: self.or.map(Box::new),
        };
        (t, self.so, self.eo)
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
        let mut cl: Option<bool> = None;
        fields(cx, r, |cx, r, key| {
            match key {
                "nm" => m.name = read(cx, r)?,
                "inv" => m.inverted = read(cx, r)?,
                "cl" => cl = read(cx, r)?,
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
        // Exporters before 4.4.18 put `cl` on the mask instead of in each path value, as they
        // put `closed` on shape paths (lottie-web's `DataManager` copies it in).
        if cl == Some(true) {
            for b in m.path.values_mut() {
                b.closed = true;
            }
        }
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

/// Every key any layer can have. Layer keys do not change meaning with `ty`.
#[derive(Default)]
struct RawLayer {
    ty: Option<i64>,
    name: Option<Name>,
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
        // The list's path is added below, once it has a layer that can refer to it.
        let list = cx.links.lists.len();
        // Straight into the arena: layer lists never nest (a precomposition's is in its asset),
        // so a list's layers are contiguous.
        let start = cx.layers.len();
        let mut index = 0;
        elements(cx, r, |cx, r| {
            if let Some(LayerWithLinks(layer, mut links)) = read(cx, r)? {
                links.list = list;
                links.index = index;
                cx.layers.push(layer);
                cx.links.layers.push(links);
            }
            index += 1;
            Ok(())
        })?;
        if cx.layers.len() > start {
            let path = cx.path_string();
            cx.links.lists.push(path);
        }
        let len = u32::try_from(cx.layers.len() - start).unwrap_or(u32::MAX);
        let start = u32::try_from(start).unwrap_or(u32::MAX);
        Ok(LayerList(LayerRange { start, len }))
    }
}

struct LayerWithLinks(Layer, LayerLinks);

impl Read for LayerWithLinks {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a layer")?;
        cx.count(Limit::Layers, 1)?;
        let mut l = RawLayer::default();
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
                "t" => l.text = read(cx, r)?,
                "pe" => l.pe = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        build(cx, l)
    }
}

fn build(cx: &mut Ctx, r: RawLayer) -> Result<LayerWithLinks> {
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
            LayerKind::Text(Box::new(r.text.map(|t| t.build(cx)).unwrap_or_default()))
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
