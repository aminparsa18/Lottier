//! The root object: canvas, timing, layers, assets, markers, fonts, glyphs, slots, metadata.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use serde::de::{self, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;

use super::asset::RawAsset;
use super::layer::LayerList;
use super::text::FontList;
use super::{Ctx, FromMap, Parse, fields, skip, value};
use crate::model::{Glyph, LayerRange, Marker, Metadata, Slot};
use crate::options::Limit;
use crate::report::{Feature, WarningKind};

/// The root object, before validation.
#[derive(Default)]
pub(crate) struct RawRoot {
    pub version: Option<String>,
    pub name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f32>,
    pub in_point: f32,
    pub out_point: Option<f32>,
    pub three_d: bool,
    pub layers: Option<LayerRange>,
    pub markers: Vec<Marker>,
    pub glyphs: Vec<Glyph>,
    pub fonts: Vec<crate::model::Font>,
    pub slots: Vec<Slot>,
    pub metadata: Metadata,
}

/// Exporter versions before 4.1.9 store colours as 0–255 (lottie-web's `checkColors`).
fn is_legacy_color_version(v: &str) -> bool {
    let mut parts = v.split('.').map(|p| p.trim().parse::<u32>().unwrap_or(0));
    let version = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    version < (4, 1, 9)
}

impl FromMap for RawRoot {
    const EXPECTING: &'static str = "a Lottie animation object";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut r = Self::default();
        let mut has_op = false;
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "v" => {
                    r.version = value(cx, map)?;
                    cx.legacy_colors = r.version.as_deref().is_some_and(is_legacy_color_version);
                }
                "nm" => r.name = value(cx, map)?,
                "w" | "h" => {
                    let v: f32 = value(cx, map)?;
                    if v < 0.0 {
                        return Err(cx.invalid("negative canvas size"));
                    }
                    if v > cx.opts.max_canvas_size as f32 {
                        return Err(cx.limit(Limit::CanvasSize));
                    }
                    let v = v as u32;
                    if key == "w" {
                        r.width = Some(v);
                    } else {
                        r.height = Some(v);
                    }
                }
                "fr" => {
                    let fr: f32 = value(cx, map)?;
                    if fr <= 0.0 {
                        return Err(cx.invalid("frame rate must be positive"));
                    }
                    r.frame_rate = Some(fr);
                }
                "ip" => r.in_point = value(cx, map)?,
                "op" => {
                    r.out_point = Some(value(cx, map)?);
                    has_op = true;
                }
                "ddd" => r.three_d = value(cx, map)?,
                "layers" => {
                    r.layers = Some(
                        value::<Option<LayerList>, _>(cx, map)?
                            .map_or_else(LayerRange::default, |l| l.0),
                    );
                }
                "assets" => {
                    map.next_value_seed(super::Seed::<Assets>::new(cx))?;
                }
                "markers" => r.markers = value(cx, map)?,
                "fonts" => {
                    r.fonts = value::<Option<FontList>, _>(cx, map)?
                        .map(|f| f.0)
                        .unwrap_or_default();
                }
                "chars" => r.glyphs = value(cx, map)?,
                "slots" => r.slots = value::<Option<Slots>, _>(cx, map)?.unwrap_or_default().0,
                "meta" => r.metadata = value::<Option<Metadata>, _>(cx, map)?.unwrap_or_default(),
                _ => skip(map)?,
            }
            Ok(())
        })?;
        check(cx, r, has_op)
    }
}

/// The checks after the root's keys are read.
fn check<E: de::Error>(cx: &mut Ctx, r: RawRoot, has_op: bool) -> Result<RawRoot, E> {
    let missing = [
        ("w", r.width.is_none()),
        ("h", r.height.is_none()),
        ("fr", r.frame_rate.is_none()),
        ("op", !has_op),
        ("layers", r.layers.is_none()),
    ];
    if let Some((name, _)) = missing.iter().find(|(_, m)| *m) {
        return Err(cx.invalid(alloc::format!("missing required field `{name}`")));
    }
    if let Some(op) = r.out_point
        && op < r.in_point
    {
        return Err(cx.invalid("out point is before in point"));
    }
    if r.width == Some(0) || r.height == Some(0) {
        cx.warn(WarningKind::EmptyCanvas);
    }
    if !r.markers.is_empty() {
        cx.feature(Feature::Markers);
    }
    if !r.fonts.is_empty() {
        cx.feature(Feature::Fonts);
    }
    if !r.glyphs.is_empty() {
        cx.feature(Feature::Glyphs);
    }
    if !r.slots.is_empty() {
        cx.feature(Feature::Slots);
    }
    Ok(r)
}

/// `assets`, read straight into `Ctx::assets`.
struct Assets;

impl Parse for Assets {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        let list: Vec<RawAsset> = Vec::parse(cx, d)?;
        cx.assets.extend(list.into_iter().map(|a| a.0));
        Ok(Assets)
    }
}

impl FromMap for Marker {
    const EXPECTING: &'static str = "a marker";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut m = Marker::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "cm" => m.name = value::<LooseString, _>(cx, map)?.0.unwrap_or_default(),
                "tm" => m.time = value(cx, map)?,
                "dr" => m.duration = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}

impl FromMap for Metadata {
    const EXPECTING: &'static str = "metadata";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut m = Metadata::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "g" => m.generator = value::<LooseString, _>(cx, map)?.0,
                "a" => m.author = value::<LooseString, _>(cx, map)?.0,
                "d" => m.description = value::<LooseString, _>(cx, map)?.0,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}

/// `slots`: `{"id": {"p": value}, ...}`. Values are kept as JSON text (slots are M9).
#[derive(Default)]
struct Slots(Vec<Slot>);

impl FromMap for Slots {
    const EXPECTING: &'static str = "slots";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut slots = Vec::new();
        while let Some(id) = map.next_key::<String>()? {
            // The slot id is on the JSON path (`slots.<id>.p`).
            cx.path.push(super::Seg::Key(super::Key::new(&id)));
            let value_json = map.next_value_seed(super::Seed::<SlotValue>::new(cx))?.0;
            cx.path.pop();
            slots.push(Slot { id, value_json });
        }
        Ok(Self(slots))
    }
}

struct SlotValue(String);

impl FromMap for SlotValue {
    const EXPECTING: &'static str = "a slot";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut json = String::new();
        fields(cx, &mut map, |_, map, key| {
            match key {
                "p" => {
                    json = map
                        .next_value::<alloc::boxed::Box<RawValue>>()?
                        .get()
                        .into()
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Self(json))
    }
}

/// A string where one is expected but not required: other types are skipped.
struct LooseString(Option<String>);

impl Parse for LooseString {
    fn parse<'de, D: Deserializer<'de>>(_cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LooseString;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any value")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<LooseString, E> {
                Ok(LooseString(Some(v.into())))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<LooseString, E> {
                Ok(LooseString(None))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<LooseString, E> {
                Ok(LooseString(Some(alloc::format!("{v}"))))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<LooseString, E> {
                Ok(LooseString(Some(alloc::format!("{v}"))))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<LooseString, E> {
                Ok(LooseString(Some(alloc::format!("{v}"))))
            }
            fn visit_unit<E: de::Error>(self) -> Result<LooseString, E> {
                Ok(LooseString(None))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<LooseString, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(LooseString(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<LooseString, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(LooseString(None))
            }
        }
        d.deserialize_any(V)
    }
}

super::parse_map!(RawRoot, Marker, Metadata, Slots, SlotValue);

#[cfg(feature = "bench-internals")]
#[path = "proto_root.rs"]
mod rd;

impl Parse for IgnoredAny {
    fn parse<'de, D: Deserializer<'de>>(_cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        serde::Deserialize::deserialize(d)
    }
}
