#![allow(unused_imports)]
//! Checks after parsing. For now this only assembles the composition; reference resolution
//! comes in the next commit.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::error::Error;
use crate::model::{
    AssetId, AssetKind, Composition, LayerId, LayerKind, LayerRange, MatteMode, ShapeKind,
    ShapeRange, TrackMatte,
};
use crate::options::Limit;
use crate::parse::{Ctx, RawRoot};
use crate::report::{Feature, WarningKind};

pub(crate) fn finish(mut cx: Ctx, root: RawRoot) -> Result<Composition, Error> {
    let root_layers = root.layers.unwrap_or_default();
    Ok(Composition {
        version: root.version,
        name: root.name,
        width: root.width.unwrap_or(0),
        height: root.height.unwrap_or(0),
        frame_rate: root.frame_rate.unwrap_or(1.0),
        in_point: root.in_point,
        out_point: root.out_point.unwrap_or(root.in_point),
        three_d: root.three_d,
        root: root_layers,
        layers: cx.layers,
        shapes: cx.shapes,
        assets: cx.assets,
        markers: root.markers,
        fonts: root.fonts,
        glyphs: root.glyphs,
        slots: root.slots,
        slot_refs: cx.slot_refs,
        metadata: root.metadata,
        points: cx.points,
        gradient_data: cx.gradient_data,
        report: cx.report,
    })
}

