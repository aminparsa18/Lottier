//! Prototype (feature `bench-internals`): assets read with the hand-written reader, mirroring
//! `asset.rs`. A child module of it, so it shares `AssetFields` and `build`.

use super::*;
use crate::parse::proto::{Read, expect_object, fields, read};
use crate::parse::reader::{Reader, Result};

impl Read for RawAsset {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected an asset")?;
        let mut f = AssetFields::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "id" => f.id = read(cx, r)?,
                "nm" => f.name = read(cx, r)?,
                "layers" => f.layers = read::<Option<LayerList>>(cx, r)?.map(|l| l.0),
                "fr" => f.frame_rate = read(cx, r)?,
                "w" => f.w = read(cx, r)?,
                "h" => f.h = read(cx, r)?,
                "u" => f.dir = read(cx, r)?,
                "p" => f.file = read(cx, r)?,
                "t" => f.ty = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(build(cx, f))
    }
}
