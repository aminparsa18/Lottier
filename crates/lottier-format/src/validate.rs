//! Checks after parsing: resolves references, breaks cycles, pairs track mattes and applies the
//! limits that need the whole file. Nothing rendering-specific is computed here.
//!
//! A reference that cannot be used is dropped with a warning (as lottie-web ignores it) rather
//! than rejected: a missing parent, a missing or wrong asset, a matte with no matte layer, and
//! a link that closes a parent or precomposition cycle. Only limits reject the file.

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
use crate::parse::{Ctx, Links, RawRoot};
use crate::report::{Feature, WarningKind};

pub(crate) fn finish(mut cx: Ctx, root: RawRoot) -> Result<Composition, Error> {
    let root_layers = root.layers.unwrap_or_default();
    let links = core::mem::take(&mut cx.links);
    let assets = asset_index(&mut cx);

    // Every layer list: the root's and each precomposition's.
    let mut by_index = Vec::new();
    resolve_list(&mut cx, &links, root_layers, &assets, &mut by_index);
    for i in 0..cx.assets.len() {
        if let Some(AssetKind::Precomp { layers, .. }) = cx.assets.get(i).map(|a| &a.kind) {
            let layers = *layers;
            resolve_list(&mut cx, &links, layers, &assets, &mut by_index);
        }
    }
    break_parent_cycles(&mut cx, &links);
    // Most files have no precomposition layers: then there is no cycle to look for, and the
    // expanded size is the root list's own.
    let precomps = cx
        .layers
        .iter()
        .any(|l| matches!(l.kind, LayerKind::Precomp { asset: Some(_), .. }));
    if precomps {
        break_precomp_cycles(&mut cx, &links);
    }
    check_precomp_size(&cx, root_layers, precomps)?;
    check_repeaters(&cx, &links)?;
    check_fonts(&mut cx, &links, &root.fonts);
    check_slots(&mut cx, &root.slots);

    Ok(Composition {
        version: root.version,
        name: root.name,
        width: root.width.unwrap_or(0),
        height: root.height.unwrap_or(0),
        exact_width: root.exact_width,
        exact_height: root.exact_height,
        frame_rate: root.frame_rate.unwrap_or(1.0),
        in_point: root.in_point,
        out_point: root.out_point.unwrap_or(root.in_point),
        three_d: root.three_d,
        tgs: root.tgs,
        container: crate::model::Container::Json,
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
        names: cx.names,
        gradient_data: cx.gradient_data,
        report: cx.report,
    })
}

/// A warning about layer `i`.
fn warn_layer(cx: &mut Ctx, links: &Links, kind: WarningKind, i: usize) {
    cx.report.warn(kind, || links.path(i));
}

fn id_u32(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

/// Up to this many assets are searched one by one, without an index (which would be an allocation).
const FEW_ASSETS: usize = 8;

/// Asset positions sorted by asset id, then by position, so the first asset with an id comes first
/// and wins, as a linear search would find it. Empty for up to [`FEW_ASSETS`] assets.
fn asset_index(cx: &mut Ctx) -> Vec<usize> {
    if cx.assets.len() <= FEW_ASSETS {
        for (i, a) in cx.assets.iter().enumerate() {
            if cx.assets.iter().take(i).any(|b| b.id == a.id) {
                cx.report
                    .warn(WarningKind::DuplicateAssetId, || format!("assets[{i}]"));
            }
        }
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..cx.assets.len()).collect();
    let id = |i: usize| cx.assets.get(i).map(|a| a.id.as_str());
    order.sort_unstable_by(|&a, &b| id(a).cmp(&id(b)).then(a.cmp(&b)));
    let mut duplicates: Vec<usize> = order
        .windows(2)
        .filter_map(|w| match *w {
            [a, b] if id(a) == id(b) => Some(b),
            _ => None,
        })
        .collect();
    // The report keeps the path of the first in the file.
    duplicates.sort_unstable();
    for i in duplicates {
        cx.report
            .warn(WarningKind::DuplicateAssetId, || format!("assets[{i}]"));
    }
    order
}

/// The first asset with an id, from [`asset_index`]'s order.
fn find_asset(cx: &Ctx, order: &[usize], id: &str) -> Option<AssetId> {
    if cx.assets.len() <= FEW_ASSETS {
        let i = cx.assets.iter().position(|a| a.id == id)?;
        return Some(AssetId(id_u32(i)));
    }
    let id_at = |i: usize| cx.assets.get(i).map_or("", |a| a.id.as_str());
    let at = order.partition_point(|&i| id_at(i) < id);
    let i = *order.get(at)?;
    (id_at(i) == id).then(|| AssetId(id_u32(i)))
}

/// The first layer with an index (`ind`), from a list sorted by index, then by position.
fn find_layer(by_index: &[(i64, usize)], ind: i64) -> Option<LayerId> {
    let at = by_index.partition_point(|&(k, _)| k < ind);
    match by_index.get(at) {
        Some(&(k, i)) if k == ind => Some(LayerId(id_u32(i))),
        _ => None,
    }
}

/// Resolves parents, asset references and track mattes inside one layer list. `by_index` is a
/// buffer reused between lists.
fn resolve_list(
    cx: &mut Ctx,
    all: &Links,
    list: LayerRange,
    assets: &[usize],
    by_index: &mut Vec<(i64, usize)>,
) {
    let range = list.as_range();
    by_index.clear();
    by_index.extend(
        range
            .clone()
            .filter_map(|i| Some((all.layers.get(i)?.ind?, i))),
    );
    by_index.sort_unstable();
    let duplicate = |w: &[(i64, usize)]| match *w {
        [(a, _), (b, i)] if a == b => Some(i),
        _ => None,
    };
    if by_index.windows(2).any(|w| duplicate(w).is_some()) {
        let mut duplicates: Vec<usize> = by_index.windows(2).filter_map(duplicate).collect();
        // The report keeps the path of the first in the file.
        duplicates.sort_unstable();
        for i in duplicates {
            warn_layer(cx, all, WarningKind::DuplicateLayerIndex, i);
        }
    }
    for i in range.clone() {
        let Some(links) = all.layers.get(i) else {
            continue;
        };
        let me = LayerId(id_u32(i));

        let parent = links.parent.and_then(|p| match find_layer(by_index, p) {
            None => {
                warn_layer(cx, all, WarningKind::MissingParent, i);
                None
            }
            Some(id) if id == me => {
                warn_layer(cx, all, WarningKind::SelfParent, i);
                None
            }
            Some(id) => Some(id),
        });

        let asset = links
            .ref_id
            .as_deref()
            .and_then(|r| find_asset(cx, assets, r));
        let wants = cx.layers.get(i).map(|l| match l.kind {
            LayerKind::Precomp { .. } => 1,
            LayerKind::Image { .. } => 2,
            LayerKind::Audio { .. } => 3,
            LayerKind::Data { .. } => 4,
            _ => 0,
        });
        let asset = match (wants, asset) {
            (Some(0) | None, _) => None,
            (Some(_), None) => {
                warn_layer(cx, all, WarningKind::MissingAsset, i);
                None
            }
            (Some(want), Some(id)) => {
                let kind = cx.assets.get(id.0 as usize).map(|a| match a.kind {
                    AssetKind::Precomp { .. } => 1,
                    AssetKind::Image { .. } => 2,
                    AssetKind::Sound { .. } => 3,
                    AssetKind::DataSource { .. } => 4,
                });
                if kind == Some(want) {
                    Some(id)
                } else {
                    warn_layer(cx, all, WarningKind::WrongAssetKind, i);
                    None
                }
            }
        };

        let matte = if links.matte_mode == 0 {
            None
        } else {
            let mode = match links.matte_mode {
                1 => Some(MatteMode::Alpha),
                2 => Some(MatteMode::AlphaInverted),
                3 => Some(MatteMode::Luma),
                4 => Some(MatteMode::LumaInverted),
                _ => {
                    warn_layer(cx, all, WarningKind::UnknownEnumValue, i);
                    None
                }
            };
            // lottie-web: the layer whose `ind` is `tp`, or else the layer just above.
            let source = match links.matte_parent {
                Some(tp) => find_layer(by_index, tp),
                None => i
                    .checked_sub(1)
                    .filter(|&above| above >= range.start)
                    .map(|above| LayerId(id_u32(above))),
            };
            match (mode, source) {
                (Some(mode), Some(source)) if source != me => {
                    cx.feature(match mode {
                        MatteMode::Alpha | MatteMode::AlphaInverted => Feature::AlphaMatte,
                        MatteMode::Luma | MatteMode::LumaInverted => Feature::LumaMatte,
                    });
                    Some(TrackMatte { mode, source })
                }
                (Some(_), _) => {
                    warn_layer(cx, all, WarningKind::MissingMatte, i);
                    None
                }
                (None, _) => None,
            }
        };

        if let Some(layer) = cx.layers.get_mut(i) {
            layer.parent = parent;
            layer.matte = matte;
            match &mut layer.kind {
                LayerKind::Precomp { asset: a, .. }
                | LayerKind::Image { asset: a }
                | LayerKind::Audio { asset: a }
                | LayerKind::Data { asset: a } => *a = asset,
                _ => {}
            }
        }
    }
}

/// Parent links form a forest; a link that closes a cycle is dropped.
fn break_parent_cycles(cx: &mut Ctx, links: &Links) {
    const NEW: u8 = 0;
    const ON_PATH: u8 = 1;
    const DONE: u8 = 2;
    if cx.layers.iter().all(|l| l.parent.is_none()) {
        return;
    }
    let n = cx.layers.len();
    let mut state = vec![NEW; n];
    let mut path: Vec<usize> = Vec::new();
    for start in 0..n {
        path.clear();
        let mut cur = start;
        loop {
            match state.get(cur).copied() {
                Some(NEW) => {}
                Some(ON_PATH) => {
                    // `path.last()` points back into the current path: drop its parent.
                    if let Some(&last) = path.last() {
                        if let Some(layer) = cx.layers.get_mut(last) {
                            layer.parent = None;
                        }
                        warn_layer(cx, links, WarningKind::ParentCycle, last);
                    }
                    break;
                }
                _ => break,
            }
            if let Some(s) = state.get_mut(cur) {
                *s = ON_PATH;
            }
            path.push(cur);
            match cx.layers.get(cur).and_then(|l| l.parent) {
                Some(p) => cur = p.0 as usize,
                None => break,
            }
        }
        for &i in &path {
            if let Some(s) = state.get_mut(i) {
                *s = DONE;
            }
        }
    }
}

/// The assets a layer list draws through precomposition layers, with the layer ids.
fn precomp_refs(cx: &Ctx, list: LayerRange) -> impl Iterator<Item = (usize, AssetId)> + '_ {
    list.as_range()
        .filter_map(|i| match cx.layers.get(i).map(|l| &l.kind) {
            Some(LayerKind::Precomp { asset: Some(a), .. }) => Some((i, *a)),
            _ => None,
        })
}

fn asset_layers(cx: &Ctx, a: AssetId) -> LayerRange {
    match cx.assets.get(a.0 as usize).map(|a| &a.kind) {
        Some(AssetKind::Precomp { layers, .. }) => *layers,
        _ => LayerRange::default(),
    }
}

/// Precompositions must form a DAG; a reference that closes a cycle is dropped.
fn break_precomp_cycles(cx: &mut Ctx, links: &Links) {
    const NEW: u8 = 0;
    const ON_PATH: u8 = 1;
    const DONE: u8 = 2;
    let n = cx.assets.len();
    let mut state = vec![NEW; n];
    // Iterative DFS: (asset, references not yet visited).
    let mut stack: Vec<(usize, Vec<(usize, AssetId)>)> = Vec::new();
    for start in 0..n {
        if state.get(start) != Some(&NEW) {
            continue;
        }
        let refs: Vec<_> = precomp_refs(cx, asset_layers(cx, AssetId(id_u32(start)))).collect();
        if let Some(s) = state.get_mut(start) {
            *s = ON_PATH;
        }
        stack.push((start, refs));
        while let Some((asset, refs)) = stack.last_mut() {
            let asset = *asset;
            let Some((layer, child)) = refs.pop() else {
                if let Some(s) = state.get_mut(asset) {
                    *s = DONE;
                }
                stack.pop();
                continue;
            };
            let child_i = child.0 as usize;
            match state.get(child_i).copied() {
                Some(NEW) => {
                    let child_refs: Vec<_> = precomp_refs(cx, asset_layers(cx, child)).collect();
                    if let Some(s) = state.get_mut(child_i) {
                        *s = ON_PATH;
                    }
                    stack.push((child_i, child_refs));
                }
                Some(ON_PATH) => {
                    if let Some(LayerKind::Precomp { asset, .. }) =
                        cx.layers.get_mut(layer).map(|l| &mut l.kind)
                    {
                        *asset = None;
                    }
                    warn_layer(cx, links, WarningKind::PrecompCycle, layer);
                }
                _ => {}
            }
        }
    }
}

/// Depth and expanded layer count of the precomposition DAG, memoized per asset. `precomps`: whether
/// any layer draws a precomposition.
fn check_precomp_size(cx: &Ctx, root: LayerRange, precomps: bool) -> Result<(), Error> {
    let n = if precomps { cx.assets.len() } else { 0 };
    // (depth, instances) per asset, computed in post-order.
    let mut memo: Vec<Option<(usize, usize)>> = vec![None; n];
    let mut order: Vec<(usize, bool)> = Vec::new();
    for start in 0..n {
        order.push((start, false));
        while let Some((a, expanded)) = order.pop() {
            if memo.get(a).copied().flatten().is_some() {
                continue;
            }
            let layers = asset_layers(cx, AssetId(id_u32(a)));
            if expanded {
                let size = list_size(cx, layers, &memo);
                if let Some(m) = memo.get_mut(a) {
                    *m = Some(size);
                }
            } else {
                order.push((a, true));
                for (_, child) in precomp_refs(cx, layers) {
                    if memo.get(child.0 as usize).copied().flatten().is_none() {
                        order.push((child.0 as usize, false));
                    }
                }
            }
        }
    }
    let (depth, instances) = list_size(cx, root, &memo);
    if depth > cx.opts.max_precomp_depth {
        return Err(limit(cx, Limit::PrecompDepth, "layers"));
    }
    if instances > cx.opts.max_precomp_instances {
        return Err(limit(cx, Limit::PrecompInstances, "layers"));
    }
    Ok(())
}

/// (precomposition depth, expanded layer count) of a layer list.
fn list_size(cx: &Ctx, list: LayerRange, memo: &[Option<(usize, usize)>]) -> (usize, usize) {
    let mut depth = 0;
    let mut instances = list.len as usize;
    for (_, child) in precomp_refs(cx, list) {
        let (d, i) = memo
            .get(child.0 as usize)
            .copied()
            .flatten()
            .unwrap_or((0, 0));
        depth = depth.max(d + 1);
        instances = instances.saturating_add(i);
    }
    (depth, instances)
}

fn limit(cx: &Ctx, limit: Limit, path: &str) -> Error {
    Error::LimitExceeded {
        limit,
        max: limit.max(&cx.opts),
        offset: None,
        path: path.into(),
    }
}

/// Repeaters multiply: stacked repeaters in one list multiply, and a group's copies are
/// multiplied again by repeaters after it in the enclosing list.
fn check_repeaters(cx: &Ctx, links: &Links) -> Result<(), Error> {
    let max = u64::from(cx.opts.max_repeater_copies);
    for (i, layer) in cx.layers.iter().enumerate() {
        if let LayerKind::Shape { shapes } = layer.kind
            && copies(cx, shapes, 0) > max
        {
            return Err(limit(cx, Limit::RepeaterCopies, &links.path(i)));
        }
    }
    Ok(())
}

fn copies(cx: &Ctx, list: ShapeRange, depth: usize) -> u64 {
    if depth > cx.opts.max_nesting_depth {
        return u64::MAX;
    }
    let mut own: u64 = 1;
    let mut inner: u64 = 1;
    for shape in cx.shapes.get(list.as_range()).unwrap_or(&[]) {
        match &shape.kind {
            ShapeKind::Repeater(r) => {
                // Rounded up without `f32::ceil`, which needs std.
                let most = r.copies.values().iter().fold(1.0_f32, |m, &c| m.max(c));
                let whole = most.min(u64::MAX as f32) as u64;
                let up = whole.saturating_add(u64::from((whole as f32) < most));
                own = own.saturating_mul(up);
            }
            ShapeKind::Group { items } => inner = inner.max(copies(cx, *items, depth + 1)),
            _ => {}
        }
    }
    own.saturating_mul(inner)
}

/// Text documents should name a font from `fonts` (by `fName`, or by family).
fn check_fonts(cx: &mut Ctx, links: &Links, fonts: &[crate::model::Font]) {
    let mut missing = Vec::new();
    for (i, layer) in cx.layers.iter().enumerate() {
        if let LayerKind::Text(t) = &layer.kind {
            for (k, d) in t.documents.iter().enumerate() {
                let f = &d.document.font;
                if !fonts.iter().any(|x| &x.name == f || &x.family == f) {
                    missing.push((i, k));
                }
            }
        }
    }
    for (i, k) in missing {
        cx.report.warn(WarningKind::MissingFont, || {
            format!("{}.t.d.k[{k}].s.f", links.path(i))
        });
    }
}

fn check_slots(cx: &mut Ctx, slots: &[crate::model::Slot]) {
    let missing: Vec<String> = cx
        .slot_refs
        .iter()
        .filter(|r| !slots.iter().any(|s| s.id == r.sid))
        .map(|r| r.path.clone())
        .collect();
    for path in missing {
        cx.report.warn(WarningKind::MissingSlot, || path);
    }
}
