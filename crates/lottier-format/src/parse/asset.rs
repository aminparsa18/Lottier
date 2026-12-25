//! Assets: precompositions, images, sounds and data sources.

use alloc::string::String;

use serde::de::MapAccess;

use super::layer::LayerList;
use super::{Ctx, FromMap, base64, fields, skip, value};
use crate::model::{Asset, AssetKind, AssetSource, LayerRange};
use crate::report::{Feature, WarningKind};

/// An asset entry. Precomposition layers go straight into `Ctx::layers`.
pub(crate) struct RawAsset(pub Asset);

impl FromMap for RawAsset {
    const EXPECTING: &'static str = "an asset";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut f = AssetFields::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "id" => f.id = value(cx, map)?,
                "nm" => f.name = value(cx, map)?,
                "layers" => f.layers = value::<Option<LayerList>, _>(cx, map)?.map(|l| l.0),
                "fr" => f.frame_rate = value(cx, map)?,
                "w" => f.w = value(cx, map)?,
                "h" => f.h = value(cx, map)?,
                "u" => f.dir = value(cx, map)?,
                "p" => f.file = value(cx, map)?,
                // `e` (embedded) is not trusted: only a `data:` URL counts as embedded.
                "t" => f.ty = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(build(cx, f))
    }
}

/// The keys of an asset, as read.
#[derive(Default)]
struct AssetFields {
    id: Option<String>,
    name: Option<String>,
    layers: Option<LayerRange>,
    frame_rate: Option<f32>,
    w: Option<f32>,
    h: Option<f32>,
    dir: Option<String>,
    file: Option<String>,
    ty: Option<String>,
}

fn build(cx: &mut Ctx, f: AssetFields) -> RawAsset {
    let AssetFields {
        id,
        name,
        layers,
        frame_rate,
        w,
        h,
        dir,
        file,
        ty,
    } = f;
    let kind = if let Some(layers) = layers {
        AssetKind::Precomp { layers, frame_rate }
    } else {
        let file = file.unwrap_or_default();
        let is_data_url = file.starts_with("data:");
        // Some files set `e: 1` on a plain file name, so `e` is ignored.
        let source = if is_data_url {
            data_url(cx, &file)
        } else if file.is_empty() {
            cx.warn(WarningKind::BadDataUrl);
            AssetSource::Missing
        } else {
            AssetSource::External {
                dir: dir.unwrap_or_default(),
                file: file.clone(),
            }
        };
        let mime = match &source {
            AssetSource::Embedded { mime, .. } => mime.as_str(),
            _ => "",
        };
        let audio = mime.starts_with("audio/")
            || [".mp3", ".wav", ".ogg", ".aac", ".m4a"]
                .iter()
                .any(|e| file.ends_with(e));
        if ty.as_deref() == Some("3") {
            AssetKind::DataSource { source }
        } else if audio && w.is_none() && h.is_none() {
            cx.feature(Feature::Sound);
            AssetKind::Sound { source }
        } else {
            match source {
                AssetSource::Embedded { .. } => cx.feature(Feature::EmbeddedImage),
                AssetSource::External { .. } => cx.feature(Feature::ExternalImage),
                AssetSource::Missing => {}
            }
            AssetKind::Image {
                width: w.unwrap_or(0.0),
                height: h.unwrap_or(0.0),
                source,
            }
        }
    };
    RawAsset(Asset {
        id: id.unwrap_or_default(),
        name,
        kind,
    })
}

super::parse_map!(RawAsset);

#[cfg(feature = "bench-internals")]
#[path = "proto_asset.rs"]
mod rd;

/// Decodes `data:[<mime>][;base64],<data>`.
fn data_url(cx: &mut Ctx, url: &str) -> AssetSource {
    let decoded = url.strip_prefix("data:").and_then(|rest| {
        let (header, payload) = rest.split_once(',')?;
        let (mime, is_base64) = match header.strip_suffix(";base64") {
            Some(mime) => (mime, true),
            None => (header, false),
        };
        let data = if is_base64 {
            base64::decode(payload.as_bytes())?
        } else {
            payload.as_bytes().into()
        };
        Some(AssetSource::Embedded {
            mime: mime.into(),
            data,
        })
    });
    decoded.unwrap_or_else(|| {
        cx.warn(WarningKind::BadDataUrl);
        AssetSource::Missing
    })
}
