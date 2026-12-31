//! Assets: precompositions, images, sounds and data sources.

use alloc::borrow::Cow;
use alloc::string::String;

use super::layer::LayerList;
use super::prim::borrowed_string;
use super::reader::{Kind, Reader, Result};
use super::{Ctx, Read, base64, elements, expect_object, fields, read};
use crate::model::{Asset, AssetKind, AssetSource, LayerRange, Name};
use crate::report::{Feature, WarningKind};

/// The asset list (`assets`), read straight into `Ctx::assets`; `null` is an empty list and `null`
/// elements are skipped.
pub(crate) struct AssetList;

impl Read for AssetList {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Null => {
                r.null()?;
                return Ok(Self);
            }
            Kind::Array => {}
            _ => return Err(r.wrong_type("expected an array")),
        }
        elements(cx, r, |cx, r| {
            if let Some(RawAsset(asset)) = read(cx, r)? {
                cx.assets.push(asset);
            }
            Ok(())
        })?;
        Ok(Self)
    }
}

/// An asset entry. Precomposition layers go straight into `Ctx::layers`.
struct RawAsset(Asset);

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
                "p" => f.file = borrowed_string(r)?,
                // `e` (embedded) is not trusted: only a `data:` URL counts as embedded.
                "t" => f.ty = read(cx, r)?,
                "pr" => f.fit = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(build(cx, f))
    }
}

/// The keys of an asset, as read.
#[derive(Default)]
struct AssetFields<'a> {
    id: Option<String>,
    name: Option<Name>,
    layers: Option<LayerRange>,
    frame_rate: Option<f32>,
    w: Option<f32>,
    h: Option<f32>,
    dir: Option<String>,
    file: Option<Cow<'a, str>>,
    ty: Option<String>,
    fit: Option<String>,
}

fn build(cx: &mut Ctx, f: AssetFields<'_>) -> RawAsset {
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
        fit,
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
                file: file.clone().into_owned(),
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
                fit,
            }
        }
    };
    RawAsset(Asset {
        id: id.unwrap_or_default(),
        name,
        kind,
    })
}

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
