//! Prototype (feature `bench-internals`): the root object read with the hand-written reader,
//! mirroring `composition.rs`. A child module of it, so it shares `check`.

use super::*;
use crate::parse::proto::{Read, expect_object, fields, read};
use crate::parse::reader::{Kind, Num, Reader, Result};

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
                    let v = v as u32;
                    if key == "w" {
                        root.width = Some(v);
                    } else {
                        root.height = Some(v);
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
                "layers" => {
                    root.layers = Some(
                        read::<Option<LayerList>>(cx, r)?.map_or_else(LayerRange::default, |l| l.0),
                    );
                }
                "assets" => {
                    let list: Vec<RawAsset> = read(cx, r)?;
                    cx.assets.extend(list.into_iter().map(|a| a.0));
                }
                "markers" => root.markers = read(cx, r)?,
                "meta" => root.metadata = read::<Option<Metadata>>(cx, r)?.unwrap_or_default(),
                "fonts" => {
                    root.fonts = read::<Option<FontList>>(cx, r)?
                        .map(|f| f.0)
                        .unwrap_or_default();
                }
                "chars" => root.glyphs = read(cx, r)?,
                "slots" => root.slots = read::<Option<Slots>>(cx, r)?.unwrap_or_default().0,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        check(cx, root, has_op)
    }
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

impl Read for Slots {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected slots")?;
        let mut slots = Vec::new();
        // The slot id is on the JSON path (`slots.<id>.p`). Not through `fields`, which hands
        // out long keys cut short: the id is kept whole.
        r.begin_object()?;
        let mut first = true;
        while let Some(id) = r.next_key_only(&mut first)? {
            cx.path
                .push(crate::parse::Seg::Key(crate::parse::Key::new(&id)));
            let start = r.colon()?;
            let value_json = crate::parse::proto::at(cx, start, |cx| read::<SlotValue>(cx, r))?.0;
            cx.path.pop();
            slots.push(Slot {
                id: id.into_owned(),
                value_json,
            });
        }
        Ok(Self(slots))
    }
}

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
