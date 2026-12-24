//! Checks after parsing: resolves references, breaks cycles, pairs track mattes and applies the
//! limits that need the whole file. Nothing rendering-specific is computed here.
//!
//! A reference that cannot be used is dropped with a warning (as lottie-web ignores it) rather
//! than rejected: a missing parent, a missing or wrong asset, a matte with no matte layer, and
//! a link that closes a parent or precomposition cycle. Only limits reject the file.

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
    let assets = asset_index(&mut cx);

    // Every layer list: the root's and each precomposition's.
    let mut lists = vec![root_layers];
    lists.extend(cx.assets.iter().filter_map(|a| match a.kind {
        AssetKind::Precomp { layers, .. } => Some(layers),
        _ => None,
    }));
    for &list in &lists {
        resolve_list(&mut cx, list, &assets);
    }
    break_parent_cycles(&mut cx);
    break_precomp_cycles(&mut cx);
    check_precomp_size(&cx, root_layers)?;
    check_repeaters(&cx)?;
    check_fonts(&mut cx, &root.fonts);
    check_slots(&mut cx, &root.slots);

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

fn warn(cx: &mut Ctx, kind: WarningKind, path: &str) {
    cx.report.warn(kind, || path.into());
}

fn id_u32(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

/// Asset id → index. The first asset with an id wins, as a linear search would find it.
fn asset_index(cx: &mut Ctx) -> BTreeMap<String, AssetId> {
    let mut map = BTreeMap::new();
    let mut duplicates = Vec::new();
    for (i, a) in cx.assets.iter().enumerate() {
        if map.contains_key(&a.id) {
            duplicates.push(format!("assets[{i}]"));
        } else {
            map.insert(a.id.clone(), AssetId(id_u32(i)));
        }
    }
    for path in duplicates {
        warn(cx, WarningKind::DuplicateAssetId, &path);
    }
    map
}

/// Resolves parents, asset references and track mattes inside one layer list.
fn resolve_list(cx: &mut Ctx, list: LayerRange, assets: &BTreeMap<String, AssetId>) {
    let range = list.as_range();
    let mut by_index: BTreeMap<i64, LayerId> = BTreeMap::new();
    for i in range.clone() {
        let Some(links) = cx.links.get(i) else {
            continue;
        };
        if let Some(ind) = links.ind {
            if let alloc::collections::btree_map::Entry::Vacant(e) = by_index.entry(ind) {
                e.insert(LayerId(id_u32(i)));
            } else {
                let path = links.path.clone();
                warn(cx, WarningKind::DuplicateLayerIndex, &path);
            }
        }
    }
    for i in range.clone() {
        let Some(links) = cx.links.get(i).cloned() else {
            continue;
        };
        let me = LayerId(id_u32(i));

        let parent = links.parent.and_then(|p| match by_index.get(&p) {
            None => {
                warn(cx, WarningKind::MissingParent, &links.path);
                None
            }
            Some(&id) if id == me => {
                warn(cx, WarningKind::SelfParent, &links.path);
                None
            }
            Some(&id) => Some(id),
        });

        let asset = links.ref_id.as_deref().and_then(|r| assets.get(r).copied());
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
                warn(cx, WarningKind::MissingAsset, &links.path);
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
                    warn(cx, WarningKind::WrongAssetKind, &links.path);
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
                    warn(cx, WarningKind::UnknownEnumValue, &links.path);
                    None
                }
            };
            // lottie-web: the layer whose `ind` is `tp`, or else the layer just above.
            let source = match links.matte_parent {
                Some(tp) => by_index.get(&tp).copied(),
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
                    warn(cx, WarningKind::MissingMatte, &links.path);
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
fn break_parent_cycles(cx: &mut Ctx) {
    const NEW: u8 = 0;
    const ON_PATH: u8 = 1;
    const DONE: u8 = 2;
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
                        let at: String = cx
                            .links
                            .get(last)
                            .map(|l| l.path.clone())
                            .unwrap_or_default();
                        if let Some(layer) = cx.layers.get_mut(last) {
                            layer.parent = None;
                        }
                        warn(cx, WarningKind::ParentCycle, &at);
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
fn break_precomp_cycles(cx: &mut Ctx) {
    const NEW: u8 = 0;
    const ON_PATH: u8 = 1;
    const DONE: u8 = 2;
    let n = cx.assets.len();
    let mut state = vec![NEW; n];
    for start in 0..n {
        if state.get(start) != Some(&NEW) {
            continue;
        }
        // Iterative DFS: (asset, references not yet visited).
        let mut stack: Vec<(usize, Vec<(usize, AssetId)>)> = Vec::new();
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
                    let at = cx
                        .links
                        .get(layer)
                        .map(|l| l.path.clone())
                        .unwrap_or_default();
                    if let Some(LayerKind::Precomp { asset, .. }) =
                        cx.layers.get_mut(layer).map(|l| &mut l.kind)
                    {
                        *asset = None;
                    }
                    warn(cx, WarningKind::PrecompCycle, &at);
                }
                _ => {}
            }
        }
    }
}

/// Depth and expanded layer count of the precomposition DAG, memoized per asset.
fn check_precomp_size(cx: &Ctx, root: LayerRange) -> Result<(), Error> {
    let n = cx.assets.len();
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
fn check_repeaters(cx: &Ctx) -> Result<(), Error> {
    let max = u64::from(cx.opts.max_repeater_copies);
    for (i, layer) in cx.layers.iter().enumerate() {
        if let LayerKind::Shape { shapes } = layer.kind
            && copies(cx, shapes, 0) > max
        {
            let path = cx.links.get(i).map(|l| l.path.clone()).unwrap_or_default();
            return Err(limit(cx, Limit::RepeaterCopies, &path));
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
fn check_fonts(cx: &mut Ctx, fonts: &[crate::model::Font]) {
    let mut missing = Vec::new();
    for (i, layer) in cx.layers.iter().enumerate() {
        if let LayerKind::Text(t) = &layer.kind {
            for (k, d) in t.documents.iter().enumerate() {
                let f = &d.document.font;
                if !fonts.iter().any(|x| &x.name == f || &x.family == f) {
                    let base = cx.links.get(i).map(|l| l.path.as_str()).unwrap_or("");
                    missing.push(format!("{base}.t.d.k[{k}].s.f"));
                }
            }
        }
    }
    for path in missing {
        warn(cx, WarningKind::MissingFont, &path);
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
        warn(cx, WarningKind::MissingSlot, &path);
    }
}
