//! Draws a display list with `lottier-raster`.
//!
//! Every buffer lives in [`RasterBackend`] and is reused from frame to frame, so drawing the
//! same kind of frame again allocates nothing (planning.md §3.7). Rules (planning.md D25):
//! - paths are rasterized in surface pixels at 0.25 px tolerance; strokes are outlined by
//!   `Stroker` in path space, at a tolerance scaled so it stays within 0.25 px on the surface,
//!   then filled with the non-zero rule;
//! - the viewport's clip rectangle (D23) multiplies each drawing's coverage, unless it covers
//!   the whole surface;
//! - a gradient's 256-entry table is kept per gradient slot (the n-th gradient of the frame)
//!   and rebuilt only when its stops change;
//! - a layer covers the bounds of what is drawn inside it (cut to the clip), not the surface;
//! - blend modes other than normal, multiply and screen draw as normal (§4: the others are
//!   after v1; the `FeatureReport` lists them).

use alloc::vec::Vec;

use lottier_format::model::{BlendMode as LottieBlend, FillRule as LottieRule};
use lottier_geom::{Affine, Path, Point, Rect, Stroker};
use lottier_raster::{
    BlendMode, Canvas, Color, ColorStop, ColorTable, DEFAULT_TOLERANCE, FillRule, Layers,
    LinearGradient, MaskMode, MaskOp, OpacityStop, Paint, RadialGradient, Rasterizer, Spans,
    Surface,
};

use crate::scene::display::{Command, DisplayList, GradientStops, Paint as ScenePaint};

/// A gradient table and the stops it was built from.
#[derive(Debug, Default)]
struct Table {
    colors: Vec<f32>,
    opacities: Vec<f32>,
    table: ColorTable,
    /// False until built once.
    built: bool,
}

/// The CPU backend: rasterizer, spans, stroker, layers and gradient tables, kept between
/// frames.
#[derive(Debug, Default)]
pub(crate) struct RasterBackend {
    raster: Rasterizer,
    /// A drawing's coverage.
    spans: Spans,
    /// The clip rectangle's coverage.
    clip: Spans,
    /// The clip rectangle as a path.
    clip_path: Path,
    /// A drawing's coverage times the clip.
    clipped: Spans,
    stroker: Stroker,
    /// A stroke's outline.
    outline: Path,
    layers: Layers,
    /// For each open `PushLayer`: whether a layer was really pushed (false past the depth
    /// limit, when its content is drawn without the layer).
    pushed: Vec<bool>,
    tables: Vec<Table>,
    color_stops: Vec<ColorStop>,
    opacity_stops: Vec<OpacityStop>,
}

impl RasterBackend {
    /// Clears `surface` to transparent and draws `list` into it.
    pub(crate) fn draw<'s>(&mut self, list: &DisplayList, mut surface: Surface<'s>) -> Surface<'s> {
        let (w, h) = (surface.width(), surface.height());
        surface.clear(Color::TRANSPARENT);
        let Self {
            raster,
            spans,
            clip,
            clip_path,
            clipped,
            stroker,
            outline,
            layers,
            pushed,
            tables,
            color_stops,
            opacity_stops,
        } = self;
        raster.set_tolerance(DEFAULT_TOLERANCE);
        let surface_rect = Rect::new(0.0, 0.0, w as f32, h as f32);
        let clip_rect = intersect(list.clip, surface_rect);
        let Some(clip_rect) = clip_rect else {
            return surface;
        };
        // The clip only matters when it cuts into the surface.
        let use_clip = clip_rect != surface_rect;
        if use_clip {
            clip_path.clear();
            rect_path(clip_path, clip_rect);
            raster.fill(clip_path, &Affine::IDENTITY, FillRule::NonZero, w, h, clip);
        }

        let mut canvas = Canvas::new(surface, layers);
        pushed.clear();
        let mut gradient = 0_usize;
        for (i, command) in list.commands.iter().enumerate() {
            match *command {
                Command::Fill {
                    path,
                    transform,
                    rule,
                    paint,
                    opacity,
                } => {
                    let Some(p) = list.path(path) else { continue };
                    let rule = match rule {
                        LottieRule::NonZero => FillRule::NonZero,
                        LottieRule::EvenOdd => FillRule::EvenOdd,
                    };
                    raster.fill(p, &transform, rule, w, h, spans);
                    let Some(paint) = prepare(
                        list,
                        &paint,
                        transform,
                        tables,
                        &mut gradient,
                        color_stops,
                        opacity_stops,
                    ) else {
                        continue;
                    };
                    paint_spans(
                        &mut canvas,
                        spans,
                        clip,
                        clipped,
                        use_clip,
                        &paint,
                        opacity,
                        w,
                        h,
                    );
                }
                Command::Stroke {
                    path,
                    transform,
                    style,
                    paint,
                    opacity,
                } => {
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
                    outline.clear();
                    stroker.stroke(p, &style, DEFAULT_TOLERANCE / stretch, outline);
                    raster.fill(outline, &transform, FillRule::NonZero, w, h, spans);
                    let Some(paint) = prepare(
                        list,
                        &paint,
                        transform,
                        tables,
                        &mut gradient,
                        color_stops,
                        opacity_stops,
                    ) else {
                        continue;
                    };
                    paint_spans(
                        &mut canvas,
                        spans,
                        clip,
                        clipped,
                        use_clip,
                        &paint,
                        opacity,
                        w,
                        h,
                    );
                }
                Command::PushLayer { .. } => {
                    let bounds = layer_bounds(list, i).and_then(|b| intersect(b, clip_rect));
                    // An empty layer still has to be pushed and popped; it costs nothing.
                    let bounds = bounds.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
                    pushed.push(canvas.push_layer(Some(bounds)).is_ok());
                }
                Command::PopLayer => {
                    let Some(was_pushed) = pushed.pop() else {
                        continue;
                    };
                    if !was_pushed {
                        continue;
                    }
                    let (opacity, blend) = match matching_push(list, i) {
                        Some(Command::PushLayer { opacity, blend }) => (opacity, blend),
                        _ => (1.0, LottieBlend::Normal),
                    };
                    // Cannot fail: a layer is open.
                    let _ = canvas.pop_layer(opacity, blend_mode(blend), None);
                }
            }
        }
        canvas.finish()
    }
}

/// Paints `spans` (times the clip when there is one) with `paint`.
#[allow(clippy::too_many_arguments)]
fn paint_spans(
    canvas: &mut Canvas<'_, '_>,
    spans: &Spans,
    clip: &Spans,
    clipped: &mut Spans,
    use_clip: bool,
    paint: &Paint<'_>,
    opacity: f32,
    w: u32,
    h: u32,
) {
    if use_clip {
        spans.combine(clip, MaskOp::new(MaskMode::Intersect), w, h, clipped);
        canvas.fill(clipped, paint, opacity);
    } else {
        canvas.fill(spans, paint, opacity);
    }
}

/// The raster paint for a display-list paint; gradients use the next table slot, rebuilt only
/// when its stops differ from last time.
fn prepare<'t>(
    list: &DisplayList,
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
        ScenePaint::Solid(_) => return None,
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

/// The surface bounds of everything drawn inside the layer pushed at `push`, or `None` if
/// nothing is drawn (or nothing has finite bounds).
fn layer_bounds(list: &DisplayList, push: usize) -> Option<Rect> {
    let mut depth = 0_usize;
    let mut bounds: Option<Rect> = None;
    for c in list.commands.get(push + 1..)? {
        let b = match c {
            Command::PushLayer { .. } => {
                depth += 1;
                continue;
            }
            Command::PopLayer if depth == 0 => break,
            Command::PopLayer => {
                depth -= 1;
                continue;
            }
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
            } => {
                // Round joins and caps reach half the width; square caps √2 times that; miters
                // up to the miter limit times it.
                let reach = 0.5 * style.width * style.miter_limit.max(1.5);
                list.path(*path)
                    .and_then(|p| device_bounds(p, transform, reach))
            }
        };
        if let Some(b) = b {
            bounds = Some(bounds.map_or(b, |a| a.union(&b)));
        }
    }
    bounds
}

/// The bounds of `path` grown by `grow` in its own space, mapped by `m`, plus one pixel for
/// anti-aliasing; `None` when empty or not finite.
fn device_bounds(path: &Path, m: &Affine, grow: f32) -> Option<Rect> {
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
    r.map(|r| Rect::new(r.x0 - 1.0, r.y0 - 1.0, r.x1 + 1.0, r.y1 + 1.0))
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

fn blend_mode(b: LottieBlend) -> BlendMode {
    match b {
        LottieBlend::Multiply => BlendMode::Multiply,
        LottieBlend::Screen => BlendMode::Screen,
        _ => BlendMode::Normal,
    }
}
