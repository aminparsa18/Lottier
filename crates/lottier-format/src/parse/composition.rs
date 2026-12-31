//! The root object: canvas, timing, layers, assets, markers, fonts, glyphs, slots, metadata.

use alloc::string::String;
use alloc::vec::Vec;

use super::asset::AssetList;
use super::layer::LayerList;
use super::reader::{Kind, Num, Reader, Result};
use super::text::FontList;
use super::{Ctx, Read, at, expect_object, fields, read};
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
    /// `w` and `h` as written (the spec makes them integers; some files hold fractions).
    pub exact_width: f32,
    pub exact_height: f32,
    pub frame_rate: Option<f32>,
    pub in_point: f32,
    pub out_point: Option<f32>,
    pub three_d: bool,
    pub tgs: bool,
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

impl Read for RawRoot {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a Lottie animation object")?;
        let mut root = Self::default();
        let mut has_op = false;
        fields(cx, r, |cx, r, key| {
            match key {
                "v" => {
                    root.version = read(cx, r)?;
                    cx.legacy_colors = root.version.as_deref().is_some_and(is_legacy_color_version);
                }
                "nm" => root.name = read(cx, r)?,
                "w" | "h" => {
                    let v: f32 = read(cx, r)?;
                    if v < 0.0 {
                        return Err(cx.invalid("negative canvas size"));
                    }
                    if v > cx.opts.max_canvas_size as f32 {
                        return Err(cx.limit(Limit::CanvasSize));
                    }
                    if key == "w" {
                        root.width = Some(v as u32);
                        root.exact_width = v;
                    } else {
                        root.height = Some(v as u32);
                        root.exact_height = v;
                    }
                }
                "fr" => {
                    let fr: f32 = read(cx, r)?;
                    if fr <= 0.0 {
                        return Err(cx.invalid("frame rate must be positive"));
                    }
                    root.frame_rate = Some(fr);
                }
                "ip" => root.in_point = read(cx, r)?,
                "op" => {
                    root.out_point = Some(read(cx, r)?);
                    has_op = true;
                }
                "ddd" => root.three_d = read(cx, r)?,
                "tgs" => root.tgs = read(cx, r)?,
                "layers" => {
                    root.layers = Some(
                        read::<Option<LayerList>>(cx, r)?.map_or_else(LayerRange::default, |l| l.0),
                    );
                }
                "assets" => {
                    read::<AssetList>(cx, r)?;
                }
                "markers" => root.markers = read(cx, r)?,
                "fonts" => {
                    root.fonts = read::<Option<FontList>>(cx, r)?
                        .map(|f| f.0)
                        .unwrap_or_default();
                }
                "chars" => root.glyphs = read(cx, r)?,
                "slots" => root.slots = read::<Option<Slots>>(cx, r)?.unwrap_or_default().0,
                "meta" => root.metadata = read::<Option<Metadata>>(cx, r)?.unwrap_or_default(),
                _ => r.skip()?,
            }
            Ok(())
        })?;
        check(cx, root, has_op)
    }
}

/// The checks after the root's keys are read.
fn check(cx: &mut Ctx, r: RawRoot, has_op: bool) -> Result<RawRoot> {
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

impl Read for Marker {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a marker")?;
        let mut m = Marker::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "cm" => m.name = read::<LooseString>(cx, r)?.0.unwrap_or_default(),
                "tm" => m.time = read(cx, r)?,
                "dr" => m.duration = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}

impl Read for Metadata {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected metadata")?;
        let mut m = Metadata::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "g" => m.generator = read::<LooseString>(cx, r)?.0,
                "a" => m.author = read::<LooseString>(cx, r)?.0,
                "d" => m.description = read::<LooseString>(cx, r)?.0,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}

/// `slots`: `{"id": {"p": value}, ...}`. Values are kept as JSON text (slots are M9).
#[derive(Default)]
struct Slots(Vec<Slot>);

impl Read for Slots {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected slots")?;
        let mut slots = Vec::new();
        // The slot id is on the JSON path (`slots.<id>.p`). Not through `fields`, which hands
        // out long keys cut short: the id is kept whole.
        r.begin_object()?;
        let mut first = true;
        while let Some(id) = r.next_key_only(&mut first)? {
            cx.push_key(&id);
            let start = r.colon()?;
            let value_json = at(cx, start, |cx| read::<SlotValue>(cx, r))?.0;
            cx.pop();
            slots.push(Slot {
                id: id.into_owned(),
                value_json,
            });
        }
        Ok(Self(slots))
    }
}

struct SlotValue(String);

impl Read for SlotValue {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a slot")?;
        let mut json = String::new();
        fields(cx, r, |_, r, key| {
            match key {
                "p" => json = r.raw()?.into(),
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(Self(json))
    }
}

/// A string where one is expected but not required: other types are skipped.
struct LooseString(Option<String>);

impl Read for LooseString {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        Ok(LooseString(match r.kind()? {
            Kind::String => Some(r.string()?.into_owned()),
            Kind::Number => Some(match r.number()? {
                Num::Int(v) => alloc::format!("{v}"),
                Num::UInt(v) => alloc::format!("{v}"),
                Num::Float(v) => alloc::format!("{v}"),
            }),
            Kind::Bool => {
                r.bool()?;
                None
            }
            Kind::Null => {
                r.null()?;
                None
            }
            Kind::Array | Kind::Object => {
                r.skip()?;
                None
            }
        }))
    }
}
