//! Draws a display list with `lottier-raster`.
//!
//! Every buffer lives in [`RasterBackend`] and is reused from frame to frame, so drawing the
//! same kind of frame again allocates nothing (planning.md §3.7). Rules (planning.md D25):
//! - paths are rasterized in surface pixels at 0.25 px tolerance; strokes are outlined by
//!   `Stroker` in path space, at a tolerance scaled so it stays within 0.25 px on the surface,
//!   then filled with the non-zero rule;
//! - the viewport's clip rectangle (D23) multiplies each drawing's coverage, unless it covers
//!   the whole surface; so do clips the list pushes (precompositions, M5.3), intersected with
//!   the clips around them. A clip is skipped when it is an axis-aligned rectangle holding the
//!   clip around it (a precomposition the size of its parent, the common case);
//! - a gradient's 256-entry table is kept per gradient slot (the n-th gradient of the frame)
//!   and rebuilt only when its stops change;
//! - a layer covers the bounds of what is drawn inside it (cut to the clip, and to its mask's
//!   reach when the mask cannot cover more), not the surface;
//! - a layer's masks (M5.4, D31) are combined into one coverage when the layer is popped
//!   (`Spans::combine`, D19), and the layer is composited through it;
//! - a track matte (M5.5, D32) is its source drawn into a layer of its own, which then scales
//!   the layer under it (`Canvas::pop_matte`, D20); a matte source never adds to the bounds of
//!   the layer it mattes;
//! - blend modes other than normal, multiply and screen draw as normal (§4: the others are
//!   after v1; the `FeatureReport` lists them);
//! - the `n`-th fill or stroke, clip and masked layer keep their coverage (a drawing also its
//!   clipped coverage) for the next frame's `n`-th, which reuses it when made from exactly the
//!   same (`cache`, planning-render.md RD7, RD8).

mod cache;

use alloc::vec::Vec;

use lottier_format::model::{BlendMode as LottieBlend, FillRule as LottieRule, MatteMode};
use lottier_geom::{Affine, LineCap, LineJoin, Path, Point, Rect, StrokeStyle, Stroker};
use lottier_raster::{
    BlendMode, Canvas, Color, ColorStop, ColorTable, DEFAULT_TOLERANCE, FillRule, Image,
    ImagePaint, Layers, LinearGradient, MaskMode, MaskOp, MatteKind, OpacityStop, Paint,
    RadialGradient, Rasterizer, Spans, Surface,
};

use crate::images::Images;
use cache::{Budget, Clip, Clips, Draws, Kind, MaskKey, Masks};

use crate::scene::display::{
    Command, DisplayList, GradientStops, LayerMask, Mask, MaskMode as SceneMaskMode,
    Paint as ScenePaint,
};

/// A gradient table and the stops it was built from.
#[derive(Debug, Default)]
struct Table {
    colors: Vec<f32>,
    opacities: Vec<f32>,
    table: ColorTable,
    /// False until built once.
    built: bool,
}

/// One open clip.
#[derive(Clone, Copy, Debug)]
struct ClipLevel {
    /// Index of its coverage in `RasterBackend::clips`; `None` when nothing is clipped.
    spans: Option<usize>,
    /// Bounds of what it lets through, in surface pixels.
    rect: Rect,
    /// Changes whenever its coverage does (`cache`); 0 when nothing is clipped.
    stamp: u64,
}

/// Buffers for building a layer's mask coverage.
#[derive(Debug, Default)]
struct MaskBuffers {
    /// The coverage accumulated so far: mask `k` reads entry `k % 2` and writes the other,
    /// so each entry sees the same sizes every frame.
    acc: [Spans; 2],
    /// One mask path's fill.
    fill: Spans,
    /// Its expansion's stroke.
    stroke: Spans,
    /// The fill and the stroke together.
    shape: Spans,
    /// The surface rectangle, for a coverage that starts full.
    full: Path,
    /// A mask path closed, for an erosion.
    closed: Path,
}

/// The CPU backend: rasterizer, spans, stroker, layers and gradient tables, kept between
/// frames.
#[derive(Debug, Default)]
pub(crate) struct RasterBackend {
    raster: Rasterizer,
    /// Clip coverages: entry `k` belongs to clip level `k` when that level has its own.
    clips: Vec<Spans>,
    /// The open clips, the viewport's at the bottom.
    clip_stack: Vec<ClipLevel>,
    /// A clip path's coverage before it is intersected with the clip around it.
    clip_tmp: Spans,
    /// The viewport's clip rectangle as a path.
    clip_path: Path,
    stroker: Stroker,
    /// A stroke's outline.
    outline: Path,
    layers: Layers,
    /// For each open `PushLayer` or `PushMatte`: whether a layer was really pushed (false past
    /// the depth limit, when its content is drawn without the layer).
    pushed: Vec<bool>,
    tables: Vec<Table>,
    color_stops: Vec<ColorStop>,
    opacity_stops: Vec<OpacityStop>,
    masks: MaskBuffers,
    /// Coverage kept from the last frame: drawings, clips and masks, under one budget.
    draws: Draws,
    clip_cache: Clips,
    mask_cache: Masks,
    budget: Budget,
}

impl RasterBackend {
    /// Clears `surface` to transparent and draws `list` into it. Returns the surface and the
    /// bounds of every pixel a drawing can have changed (`None` when nothing was drawn): each
    /// fill's and stroke's surface bounds, one pixel wider for anti-aliasing, cut to its clip.
    /// Layers, masks and mattes composite only inside what their drawings cover, so every
    /// other pixel is transparent (D50).
    pub(crate) fn draw<'s>(
        &mut self,
        list: &DisplayList,
        images: &Images,
        mut surface: Surface<'s>,
    ) -> (Surface<'s>, Option<Rect>) {
        let (w, h) = (surface.width(), surface.height());
        // A first drawing that paints every pixel opaque leaves nothing of what was there.
        if !first_covers_surface(list, w, h) {
            surface.clear(Color::TRANSPARENT);
        }
        let Self {
            raster,
            clips,
            clip_stack,
            clip_tmp,
            clip_path,
            stroker,
            outline,
            layers,
            pushed,
            tables,
            color_stops,
            opacity_stops,
            masks,
            draws,
            clip_cache,
            mask_cache,
            budget,
        } = self;
        raster.set_tolerance(DEFAULT_TOLERANCE);
        let surface_rect = Rect::new(0.0, 0.0, w as f32, h as f32);
        let clip_rect = intersect(list.clip, surface_rect);
        let Some(clip_rect) = clip_rect else {
            return (surface, None);
        };
        // The viewport's clip only matters when it cuts into the surface.
        clip_stack.clear();
        if clip_rect == surface_rect {
            clip_stack.push(ClipLevel {
                spans: None,
                rect: clip_rect,
                stamp: 0,
            });
        } else {
            if clips.is_empty() {
                clips.push(Spans::new());
            }
            clip_path.clear();
            rect_path(clip_path, clip_rect);
            let mut stamp = 0;
            if let Some(c) = clips.first_mut() {
                // Clip slot 0 is the viewport's.
                let id = Affine::IDENTITY;
                stamp = clip_cache.clip(budget, 0, clip_path, &id, w, h, 0, c, |c| {
                    raster.fill(clip_path, &id, FillRule::NonZero, w, h, c);
                });
            }
            clip_stack.push(ClipLevel {
                spans: Some(0),
                rect: clip_rect,
                stamp,
            });
        }

        let mut canvas = Canvas::new(surface, layers);
        let mut drawn: Option<Rect> = None;
        pushed.clear();
        let mut gradient = 0_usize;
        // The cache slots of the next fill or stroke, clip (after the viewport's) and masked
        // layer.
        let (mut slot, mut clip_slot, mut mask_slot) = (0_usize, 1_usize, 0_usize);
        for (i, command) in list.commands.iter().enumerate() {
            match *command {
                Command::Fill {
                    path,
                    transform,
                    rule,
                    paint,
                    opacity,
                } => {
                    let this = slot;
                    slot += 1;
                    let Some(p) = list.path(path) else { continue };
                    let clip_rect = clip_stack.last().map_or(clip_rect, |l| l.rect);
                    let Some(covers) = cover(p, &transform, 0.0, clip_rect) else {
                        skip_slot(&paint, &mut gradient);
                        continue;
                    };
                    let rule = match rule {
                        LottieRule::NonZero => FillRule::NonZero,
                        LottieRule::EvenOdd => FillRule::EvenOdd,
                    };
                    let Some(paint) = prepare(
                        list,
                        images,
                        &paint,
                        transform,
                        tables,
                        &mut gradient,
                        color_stops,
                        opacity_stops,
                    ) else {
                        continue;
                    };
                    let clip = current_clip(clip_stack, clips);
                    let cov =
                        draws.coverage(this, Kind::Fill(rule), &transform, w, h, p, clip, |s| {
                            raster.fill(p, &transform, rule, w, h, s)
                        });
                    canvas.fill(cov, &paint, opacity);
                    draws.done(this, budget);
                    drawn = Some(drawn.map_or(covers, |d| d.union(&covers)));
                }
                Command::Stroke {
                    path,
                    transform,
                    style,
                    paint,
                    opacity,
                } => {
                    let this = slot;
                    slot += 1;
                    let Some(p) = list.path(path) else { continue };
                    // The outline is made in path space; its curves must stay within the
                    // rasterizer's tolerance once transformed. |a|+|b|+|c|+|d| bounds how much
                    // the transform can stretch a length.
                    let stretch = transform.a.abs()
                        + transform.b.abs()
                        + transform.c.abs()
                        + transform.d.abs();
                    if stretch.is_nan() || stretch <= 0.0 || stretch.is_infinite() {
                        continue;
                    }
                    let clip_rect = clip_stack.last().map_or(clip_rect, |l| l.rect);
                    let Some(covers) = cover(p, &transform, stroke_reach(&style), clip_rect) else {
                        skip_slot(&paint, &mut gradient);
                        continue;
                    };
                    let Some(paint) = prepare(
                        list,
                        images,
                        &paint,
                        transform,
                        tables,
                        &mut gradient,
                        color_stops,
                        opacity_stops,
                    ) else {
                        continue;
                    };
                    // The tolerance comes from the transform, which is part of the key.
                    let clip = current_clip(clip_stack, clips);
                    let cov =
                        draws.coverage(this, Kind::Stroke(style), &transform, w, h, p, clip, |s| {
                            outline.clear();
                            stroker.stroke(p, &style, DEFAULT_TOLERANCE / stretch, outline);
                            raster.fill(outline, &transform, FillRule::NonZero, w, h, s);
                        });
                    canvas.fill(cov, &paint, opacity);
                    draws.done(this, budget);
                    drawn = Some(drawn.map_or(covers, |d| d.union(&covers)));
                }
                Command::PushClip { path, transform } => {
                    let Some(&top) = clip_stack.last() else {
                        continue;
                    };
                    let this = clip_slot;
                    clip_slot += 1;
                    let Some(p) = list.path(path) else { continue };
                    let level = push_clip(
                        raster,
                        clips,
                        clip_tmp,
                        (clip_cache, budget, this),
                        top,
                        clip_stack.len(),
                        p,
                        transform,
                        w,
                        h,
                    );
                    clip_stack.push(level);
                }
                Command::PopClip => {
                    // The viewport's level stays.
                    if clip_stack.len() > 1 {
                        clip_stack.pop();
                    }
                }
                Command::PushLayer { mask, .. } => {
                    let clip_rect = clip_stack.last().map_or(clip_rect, |l| l.rect);
                    let mut bounds = layer_bounds(list, i).and_then(|b| intersect(b, clip_rect));
                    if let Some(reach) = mask.and_then(|m| mask_reach(list, m)) {
                        bounds = bounds.and_then(|b| reach.and_then(|r| intersect(b, r)));
                    }
                    // An empty layer still has to be pushed and popped; it costs nothing.
                    let bounds = bounds.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
                    pushed.push(canvas.push_layer(Some(bounds)).is_ok());
                }
                Command::PushMatte => {
                    let clip_rect = clip_stack.last().map_or(clip_rect, |l| l.rect);
                    let bounds = layer_bounds(list, i).and_then(|b| intersect(b, clip_rect));
                    let bounds = bounds.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
                    pushed.push(canvas.push_layer(Some(bounds)).is_ok());
                }
                Command::PopMatte { mode } => {
                    if pushed.pop() != Some(true) {
                        continue;
                    }
                    if canvas.pop_matte(matte_kind(mode)).is_err() {
                        // No layer under it (that one was past the depth limit): drop the matte.
                        let _ = canvas.pop_layer(0.0, BlendMode::Normal, None);
                    }
                }
                Command::PopLayer => {
                    let Some(was_pushed) = pushed.pop() else {
                        continue;
                    };
                    if !was_pushed {
                        continue;
                    }
                    let (opacity, blend, mask) = match matching_push(list, i) {
                        Some(Command::PushLayer {
                            opacity,
                            blend,
                            mask,
                        }) => (opacity, blend, mask),
                        _ => (1.0, LottieBlend::Normal, None),
                    };
                    let paths = |k: u32| list.path(k);
                    let key = mask.map(|m| {
                        let this = mask_slot;
                        mask_slot += 1;
                        let key = MaskKey {
                            full: m.full,
                            masks: list.layer_masks(m),
                            path: &paths,
                            width: w,
                            height: h,
                        };
                        (m, this, key)
                    });
                    let kept = key.is_some_and(|(m, this, key)| {
                        mask_cache.get(this, key).is_some() || {
                            let made = build_mask(list, m, raster, stroker, outline, masks, w, h);
                            mask_cache.store(budget, this, key, made)
                        }
                    });
                    let mask = match key {
                        Some((_, this, _)) if kept => mask_cache.spans(this),
                        // Past the cap: the coverage just built, in `masks`.
                        Some((m, _, _)) => Some(built_mask(masks, list.layer_masks(m).len())),
                        None => None,
                    };
                    // Cannot fail: a layer is open.
                    let _ = canvas.pop_layer(opacity, blend_mode(blend), mask);
                }
            }
        }
        (canvas.finish(), drawn)
    }
}

/// The innermost clip, when it clips anything.
fn current_clip<'c>(stack: &[ClipLevel], clips: &'c [Spans]) -> Option<Clip<'c>> {
    let level = stack.last()?;
    let spans = clips.get(level.spans?)?;
    Some(Clip {
        spans,
        stamp: level.stamp,
    })
}

/// The clip level for `path` mapped by `m` inside `top`, which is at stack position `k - 1`.
///
/// An axis-aligned rectangle holding `top`'s bounds changes nothing and shares `top`'s
/// coverage. Otherwise the path's coverage, intersected with `top`'s when it has one, goes in
/// `clips[k]` (kept from frame to frame).
#[allow(clippy::too_many_arguments)]
fn push_clip(
    raster: &mut Rasterizer,
    clips: &mut Vec<Spans>,
    tmp: &mut Spans,
    (cache, budget, slot): (&mut Clips, &mut Budget, usize),
    top: ClipLevel,
    k: usize,
    path: &Path,
    m: Affine,
    w: u32,
    h: u32,
) -> ClipLevel {
    let empty = Rect::new(0.0, 0.0, 0.0, 0.0);
    let exact = exact_bounds(path, &m);
    if m.b == 0.0
        && m.c == 0.0
        && is_rect(path)
        && exact.is_some_and(|r| {
            r.x0 <= top.rect.x0 && r.y0 <= top.rect.y0 && r.x1 >= top.rect.x1 && r.y1 >= top.rect.y1
        })
    {
        return top;
    }
    if clips.len() <= k {
        clips.resize_with(k + 1, Spans::new);
    }
    let rect = exact
        .and_then(|r| {
            intersect(
                Rect::new(r.x0 - 1.0, r.y0 - 1.0, r.x1 + 1.0, r.y1 + 1.0),
                top.rect,
            )
        })
        .unwrap_or(empty);
    let (lower, upper) = clips.split_at_mut(k);
    let Some(out) = upper.first_mut() else {
        return top;
    };
    let parent = top.spans.and_then(|j| lower.get(j));
    let parent_stamp = if parent.is_some() { top.stamp } else { 0 };
    let stamp = cache.clip(
        budget,
        slot,
        path,
        &m,
        w,
        h,
        parent_stamp,
        out,
        |out| match parent {
            None => raster.fill(path, &m, FillRule::NonZero, w, h, out),
            Some(parent) => {
                raster.fill(path, &m, FillRule::NonZero, w, h, tmp);
                tmp.combine(parent, MaskOp::new(MaskMode::Intersect), w, h, out);
            }
        },
    );
    ClipLevel {
        spans: Some(k),
        rect,
        stamp,
    }
}

/// Whether the list's first drawing paints every pixel of a `w` x `h` surface opaque: a solid
/// fill at full opacity of an axis-aligned rectangle holding the surface (and the viewport's
/// clip), with nothing before it but clips that hold the surface too. Then clearing the surface
/// first changes no pixel of the frame, and is skipped.
fn first_covers_surface(list: &DisplayList, w: u32, h: u32) -> bool {
    let holds = |path: u32, m: &Affine| {
        m.b == 0.0
            && m.c == 0.0
            && list.path(path).is_some_and(|p| {
                is_rect(p)
                    && exact_bounds(p, m).is_some_and(|r| {
                        r.x0 <= 0.0 && r.y0 <= 0.0 && r.x1 >= w as f32 && r.y1 >= h as f32
                    })
            })
    };
    let surface = Rect::new(0.0, 0.0, w as f32, h as f32);
    if intersect(list.clip, surface) != Some(surface) {
        return false;
    }
    for c in &list.commands {
        match c {
            Command::PushClip { path, transform } if holds(*path, transform) => {}
            Command::Fill {
                path,
                transform,
                paint: ScenePaint::Solid(_),
                opacity,
                ..
            } => return *opacity >= 1.0 && holds(*path, transform),
            _ => return false,
        }
    }
    false
}

/// Whether `path` is one closed sub-path of four straight sides along the axes (the shape
/// `scene` builds for a precomposition's clip).
fn is_rect(path: &Path) -> bool {
    use lottier_geom::PathEl;
    let mut pts = [Point::ZERO; 4];
    let mut n = 0;
    for (i, el) in path.elements().enumerate() {
        match (i, el) {
            (0, PathEl::MoveTo(p)) | (1..=3, PathEl::LineTo(p)) => {
                if let Some(slot) = pts.get_mut(n) {
                    *slot = p;
                }
                n += 1;
            }
            (4, PathEl::Close) => {}
            _ => return false,
        }
    }
    let [a, b, c, d] = pts;
    n == 4
        && ((a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x)
            || (a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y))
}

/// The bounds of `path` mapped by `m`, with no margin; `None` when empty or not finite.
fn exact_bounds(path: &Path, m: &Affine) -> Option<Rect> {
    mapped_bounds(path, m, 0.0)
}

/// The raster paint for a display-list paint; gradients use the next table slot, rebuilt only
/// when its stops differ from last time.
/// Takes `paint`'s gradient table slot without drawing, so the slots of the drawings after it
/// stay what they were last frame (each keeps its table unless its stops change).
fn skip_slot(paint: &ScenePaint, next: &mut usize) {
    if matches!(paint, ScenePaint::Linear { .. } | ScenePaint::Radial { .. }) {
        *next += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare<'t>(
    list: &DisplayList,
    images: &'t Images,
    paint: &ScenePaint,
    transform: Affine,
    tables: &'t mut Vec<Table>,
    next: &mut usize,
    color_stops: &mut Vec<ColorStop>,
    opacity_stops: &mut Vec<OpacityStop>,
) -> Option<Paint<'t>> {
    let stops = match paint {
        ScenePaint::Solid(c) => return Some(Paint::Solid(Color::new(c.r, c.g, c.b, 1.0))),
        ScenePaint::Linear { stops, .. } | ScenePaint::Radial { stops, .. } => *stops,
        ScenePaint::Image {
            asset,
            placement,
            source,
        } => {
            let d = images.get(*asset)?;
            let m = placement.then(transform);
            // Surface pixels per image pixel (the square root of the area scale).
            let scale = crate::math::sqrt64(f64::from((m.a * m.d - m.b * m.c).abs())) as f32;
            let (w, h, px) = d.level(scale);
            let image = Image::new(px, w, h)?;
            // Level pixels to full-image pixels, then on as before.
            let (sx, sy) = (d.width as f32 / w as f32, d.height as f32 / h as f32);
            return Some(Paint::Image(ImagePaint {
                image,
                transform: Affine::scale(sx, sy).then(m),
                source: Some(Rect::new(
                    source.x0 / sx,
                    source.y0 / sy,
                    source.x1 / sx,
                    source.y1 / sy,
                )),
            }));
        }
    };
    let slot = *next;
    *next += 1;
    if tables.len() <= slot {
        tables.resize_with(slot + 1, Table::default);
    }
    let t = tables.get_mut(slot)?;
    update_table(list, stops, t, color_stops, opacity_stops);
    let table = &t.table;
    Some(match *paint {
        ScenePaint::Solid(_) | ScenePaint::Image { .. } => return None,
        ScenePaint::Linear { start, end, .. } => Paint::LinearGradient(LinearGradient {
            table,
            start,
            end,
            transform,
        }),
        ScenePaint::Radial {
            start,
            end,
            highlight_length,
            highlight_angle,
            ..
        } => Paint::RadialGradient(RadialGradient {
            table,
            center: start,
            radius: distance(start, end),
            focal: RadialGradient::lottie_focal(start, end, highlight_length, highlight_angle),
            transform,
        }),
    })
}

/// Rebuilds `t` if `stops` differ from what it was built from.
fn update_table(
    list: &DisplayList,
    stops: GradientStops,
    t: &mut Table,
    color_stops: &mut Vec<ColorStop>,
    opacity_stops: &mut Vec<OpacityStop>,
) {
    let colors = list.stop_numbers(stops.colors);
    let opacities = list.stop_numbers(stops.opacities);
    if t.built && t.colors == colors && t.opacities == opacities {
        return;
    }
    t.colors.clear();
    t.colors.extend_from_slice(colors);
    t.opacities.clear();
    t.opacities.extend_from_slice(opacities);
    color_stops.clear();
    color_stops.extend(
        colors
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[offset, r, g, b]| ColorStop {
                offset,
                color: [r, g, b],
            }),
    );
    opacity_stops.clear();
    opacity_stops.extend(
        opacities
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[offset, opacity]| OpacityStop { offset, opacity }),
    );
    t.table.set(color_stops, opacity_stops);
    t.built = true;
}

/// Where a layer's mask can be non-zero, in surface pixels: `Some(None)` for nowhere,
/// `None` when it is not bounded (it starts full or has an inverted mask).
///
/// Subtract and intersect never add coverage, so the reach is that of the adding masks.
fn mask_reach(list: &DisplayList, m: LayerMask) -> Option<Option<Rect>> {
    let items = list.layer_masks(m);
    if m.full || items.iter().any(|k| k.inverted) {
        return None;
    }
    let mut reach: Option<Rect> = None;
    for k in items.iter().filter(|k| k.mode == SceneMaskMode::Add) {
        // A miter of the expansion's stroke reaches 4 times its half width (`k` is not
        // inverted, so a positive distance grows the path).
        let grow = 4.0 * expansion(k).0.max(0.0);
        if let Some(b) = list
            .path(k.path)
            .and_then(|p| device_bounds(p, &k.transform, grow))
        {
            reach = Some(reach.map_or(b, |a| a.union(&b)));
        }
    }
    Some(reach)
}

/// A mask's expansion (D31): how far its path's edge moves (in path units: positive out,
/// negative in, applied with a stroke of twice the distance), and whether that stroke is
/// lottie-web's, at full opacity over the fill at the mask's opacity.
///
/// lottie-web strokes the path at `2x` for `x > 0` with no `stroke-opacity`. For `x < 0` it
/// erodes the path, stroked at the default 1 px, by `|x|`: the edge moves by `x + 0.5`. An
/// inverted mask is the outside of the path in lottie-web too (the composition rectangle plus
/// the path), so the stroke eats into the hole and the erosion widens it: the edge moves the
/// other way.
fn expansion(m: &Mask) -> (f32, bool) {
    let x = m.expansion;
    if x > 0.0 {
        (x, true)
    } else if x < 0.0 {
        let e = x + 0.5;
        (if m.inverted { -e } else { e }, false)
    } else {
        (0.0, false)
    }
}

/// Combines the masks of `m` into one coverage on a `w` x `h` surface, kept in `bufs`.
#[allow(clippy::too_many_arguments)]
fn build_mask<'b>(
    list: &DisplayList,
    m: LayerMask,
    raster: &mut Rasterizer,
    stroker: &mut Stroker,
    outline: &mut Path,
    bufs: &'b mut MaskBuffers,
    w: u32,
    h: u32,
) -> &'b Spans {
    let MaskBuffers {
        acc,
        fill,
        stroke,
        shape,
        full,
        closed,
    } = bufs;
    let [a0, a1] = acc;
    if m.full {
        full.clear();
        rect_path(full, Rect::new(0.0, 0.0, w as f32, h as f32));
        raster.fill(full, &Affine::IDENTITY, FillRule::NonZero, w, h, a0);
    } else {
        a0.clear();
    }
    let items = list.layer_masks(m);
    for (k, item) in items.iter().enumerate() {
        let (src, dst) = if k.is_multiple_of(2) {
            (&*a0, &mut *a1)
        } else {
            (&*a1, &mut *a0)
        };
        let path = list.path(item.path);
        match path {
            Some(p) => raster.fill(p, &item.transform, FillRule::NonZero, w, h, fill),
            None => fill.clear(),
        }
        let (e, quirk) = expansion(item);
        let t = item.transform;
        let stretch = t.a.abs() + t.b.abs() + t.c.abs() + t.d.abs();
        let (cov, opacity, inverted): (&Spans, f32, bool) =
            if e == 0.0 || !stretch.is_finite() || stretch <= 0.0 || path.is_none() {
                (fill, item.opacity, item.inverted)
            } else {
                let style = StrokeStyle {
                    width: 2.0 * e.abs(),
                    cap: LineCap::Butt,
                    join: LineJoin::Miter,
                    miter_limit: 4.0,
                };
                outline.clear();
                if let Some(p) = path {
                    // lottie-web's own stroke (`x > 0`) follows the path as written, open at
                    // its first vertex; an erosion moves the closed outline.
                    let p = if quirk {
                        p
                    } else {
                        closed.clear();
                        closed.extend_transformed(p, &Affine::IDENTITY);
                        closed.close();
                        &*closed
                    };
                    stroker.stroke(p, &style, DEFAULT_TOLERANCE / stretch, outline);
                }
                raster.fill(outline, &t, FillRule::NonZero, w, h, stroke);
                if quirk {
                    // The fill (or its outside) at the mask's opacity under the stroke at full
                    // opacity: `S + F' − S·F'`.
                    let fill_op = MaskOp {
                        mode: MaskMode::Add,
                        opacity: item.opacity,
                        inverted: item.inverted,
                    };
                    stroke.combine(fill, fill_op, w, h, shape);
                    (shape, 1.0, false)
                } else {
                    let mode = if e > 0.0 {
                        MaskMode::Add
                    } else {
                        MaskMode::Subtract
                    };
                    fill.combine(stroke, MaskOp::new(mode), w, h, shape);
                    (shape, item.opacity, item.inverted)
                }
            };
        let op = MaskOp {
            mode: match item.mode {
                SceneMaskMode::Add => MaskMode::Add,
                SceneMaskMode::Subtract => MaskMode::Subtract,
                SceneMaskMode::Intersect => MaskMode::Intersect,
            },
            opacity,
            inverted,
        };
        src.combine(cov, op, w, h, dst);
    }
    if items.len().is_multiple_of(2) {
        a0
    } else {
        a1
    }
}

/// The coverage [`build_mask`] last built over `items` masks.
fn built_mask(bufs: &MaskBuffers, items: usize) -> &Spans {
    let [a0, a1] = &bufs.acc;
    if items.is_multiple_of(2) { a0 } else { a1 }
}

/// The `PushLayer` that the `PopLayer` at `pop` closes.
fn matching_push(list: &DisplayList, pop: usize) -> Option<Command> {
    let mut depth = 0_usize;
    for c in list.commands.get(..pop)?.iter().rev() {
        match c {
            Command::PopLayer => depth += 1,
            Command::PushLayer { .. } if depth == 0 => return Some(*c),
            Command::PushLayer { .. } => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The surface bounds of everything drawn inside the layer or matte pushed at `push`, or
/// `None` if nothing is drawn (or nothing has finite bounds). Matte sources inside it are
/// skipped: a matte only takes away from the layer it applies to.
fn layer_bounds(list: &DisplayList, push: usize) -> Option<Rect> {
    let mut depth = 0_usize;
    // Open matte sections, at any depth.
    let mut mattes = 0_usize;
    let mut bounds: Option<Rect> = None;
    for c in list.commands.get(push + 1..)? {
        let b = match c {
            Command::PushLayer { .. } => {
                depth += 1;
                continue;
            }
            Command::PushMatte => {
                depth += 1;
                mattes += 1;
                continue;
            }
            Command::PopLayer | Command::PopMatte { .. } if depth == 0 => break,
            Command::PopLayer => {
                depth -= 1;
                continue;
            }
            Command::PopMatte { .. } => {
                depth -= 1;
                mattes = mattes.saturating_sub(1);
                continue;
            }
            Command::PushClip { .. } | Command::PopClip => continue,
            _ if mattes > 0 => continue,
            Command::Fill {
                path, transform, ..
            } => list
                .path(*path)
                .and_then(|p| device_bounds(p, transform, 0.0)),
            Command::Stroke {
                path,
                transform,
                style,
                ..
            } => list
                .path(*path)
                .and_then(|p| device_bounds(p, transform, stroke_reach(style))),
        };
        if let Some(b) = b {
            bounds = Some(bounds.map_or(b, |a| a.union(&b)));
        }
    }
    bounds
}

/// How far a stroke's outline reaches past its path, in path units: round joins and caps
/// half the width, square caps √2 times that, miters up to the miter limit times it.
fn stroke_reach(style: &StrokeStyle) -> f32 {
    0.5 * style.width * style.miter_limit.max(1.5)
}

/// The part of `clip` where drawing `path` (grown by `grow` in its own space) under `m` can
/// change a pixel, `None` when it can change none. It cannot when its surface bounds miss the
/// clip, or when the parallelogram its bounds map to covers less than 1/1024 of a pixel: no
/// pixel's coverage then reaches a quarter of a level, so compositing (rounded once) leaves
/// every byte as it was. Skipping those saves outlining and flattening geometry that is off
/// the surface or collapsed to a line, which repeaters with compounding scales make in bulk.
fn cover(path: &Path, m: &Affine, grow: f32, clip: Rect) -> Option<Rect> {
    let b = path.bounds()?;
    let area = (b.x1 - b.x0 + 2.0 * grow) * (b.y1 - b.y0 + 2.0 * grow) * m.determinant().abs();
    if area.is_nan() || area < 1.0 / 1024.0 {
        return None;
    }
    device_bounds(path, m, grow).and_then(|r| intersect(r, clip))
}

/// The bounds of `path` grown by `grow` in its own space, mapped by `m`, plus one pixel for
/// anti-aliasing; `None` when empty or not finite.
fn device_bounds(path: &Path, m: &Affine, grow: f32) -> Option<Rect> {
    mapped_bounds(path, m, grow).map(|r| Rect::new(r.x0 - 1.0, r.y0 - 1.0, r.x1 + 1.0, r.y1 + 1.0))
}

/// The bounds of `path` grown by `grow` in its own space, mapped by `m`.
fn mapped_bounds(path: &Path, m: &Affine, grow: f32) -> Option<Rect> {
    let b = path.bounds()?;
    let (x0, y0, x1, y1) = (b.x0 - grow, b.y0 - grow, b.x1 + grow, b.y1 + grow);
    let mut r: Option<Rect> = None;
    for corner in [
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x0, y1),
        Point::new(x1, y1),
    ] {
        let q = m.apply(corner);
        if !(q.x.is_finite() && q.y.is_finite()) {
            return None;
        }
        r = Some(r.map_or(Rect::new(q.x, q.y, q.x, q.y), |r| r.union_point(q)));
    }
    r
}

/// The overlap of two rectangles, `None` when it is empty.
fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let r = Rect::new(
        a.x0.max(b.x0),
        a.y0.max(b.y0),
        a.x1.min(b.x1),
        a.y1.min(b.y1),
    );
    (r.x0 < r.x1 && r.y0 < r.y1).then_some(r)
}

fn rect_path(p: &mut Path, r: Rect) {
    p.move_to(Point::new(r.x0, r.y0));
    p.line_to(Point::new(r.x1, r.y0));
    p.line_to(Point::new(r.x1, r.y1));
    p.line_to(Point::new(r.x0, r.y1));
    p.close();
}

fn distance(a: Point, b: Point) -> f32 {
    (b - a).length()
}

fn matte_kind(m: MatteMode) -> MatteKind {
    match m {
        MatteMode::Alpha => MatteKind::Alpha,
        MatteMode::AlphaInverted => MatteKind::InvertedAlpha,
        MatteMode::Luma => MatteKind::Luma,
        MatteMode::LumaInverted => MatteKind::InvertedLuma,
    }
}

fn blend_mode(b: LottieBlend) -> BlendMode {
    match b {
        LottieBlend::Multiply => BlendMode::Multiply,
        LottieBlend::Screen => BlendMode::Screen,
        _ => BlendMode::Normal,
    }
}
