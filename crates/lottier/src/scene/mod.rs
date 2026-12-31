//! Scene evaluation: the load-time compile of a composition into a render program, and the
//! per-frame evaluation that produces a backend-neutral display list.
//!
//! Kept inside `lottier` until its boundary is clear, then split into `lottier-scene`
//! (planning.md §3.2). Milestone M4 builds it in steps (planning.md, M4):
//! - S1: the render program ([`program::Program`]), layer transforms and the viewport fit;
//! - S2: shapes and paints into a display list ([`display::DisplayList`], [`build`]);
//! - S3: the raster backend (`crate::backend`) and the `Player` that owns the buffers.
//!
//! M5.3 nests precompositions: [`build`] draws each composition recursively, with its own
//! time, under its layer's matrix, opacity and clip.
//!
//! M5 adds animation: [`value`] interpolates keyframes (M5.1, planning.md D29); [`masks`]
//! maps layer masks (M5.4, D31).

pub(crate) mod display;
mod masks;
mod program;
mod shapes;
mod transform;
mod value;
mod viewport;

use alloc::vec::Vec;

use lottier_format::model::{BlendMode, FillRule, Layer, MatteMode};
use lottier_format::{Composition, LoadOptions};
use lottier_geom::{Affine, Point, Rect};

use display::{Command, DisplayList, Paint};
pub(crate) use program::Program;
use program::{CompProgram, LayerInstance, NodeKind};
use shapes::{Ctx, ShapeBuilder, color8, masked_scope};
pub(crate) use viewport::Viewport;

/// Buffers a frame's evaluation needs, kept between frames so a steady state allocates
/// nothing (planning.md §3.7). The `Player` owns one.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    /// Every node's matrix: a stack, one composition's nodes above its parent's.
    world: Vec<Affine>,
    /// The layers drawn: a stack in the same way.
    instances: Vec<LayerInstance>,
    /// Shape building.
    shapes: ShapeBuilder,
}

/// Builds the display list of `frame` into `list`.
pub(crate) fn build(
    comp: &Composition,
    program: &Program,
    options: &LoadOptions,
    frame: f32,
    viewport: &Viewport,
    scratch: &mut Scratch,
    list: &mut DisplayList,
) {
    list.clear(viewport.clip);
    scratch.world.clear();
    scratch.instances.clear();
    let Some(root) = program.root() else { return };
    let env = Env {
        comp,
        program,
        options,
    };
    draw_comp(&env, root, frame, viewport.transform, 0, scratch, list);
}

/// What every composition of a build shares.
struct Env<'a> {
    comp: &'a Composition,
    program: &'a Program,
    options: &'a LoadOptions,
}

/// Draws the layers of `cp` at `frame` (its own time), mapped by `outer`.
///
/// `depth` counts precompositions inside precompositions; the load checked it against
/// `LoadOptions::max_precomp_depth`, and this stops there too, so recursion is bounded.
fn draw_comp(
    env: &Env<'_>,
    cp: &CompProgram,
    frame: f32,
    outer: Affine,
    depth: usize,
    scratch: &mut Scratch,
    list: &mut DisplayList,
) {
    let (world, start) = (scratch.world.len(), scratch.instances.len());
    cp.evaluate(
        env.comp,
        frame,
        outer,
        &mut scratch.world,
        &mut scratch.instances,
    );
    let end = scratch.instances.len();
    let at = At {
        cp,
        frame,
        outer,
        world,
        depth,
    };
    for k in start..end {
        let Some(&inst) = scratch.instances.get(k) else {
            continue;
        };
        draw_node(env, &at, inst, 0, scratch, list);
    }
    scratch.instances.truncate(start);
    scratch.world.truncate(world);
}

/// Where a composition is being drawn: what [`draw_comp`] shares with the layers it draws.
struct At<'a> {
    /// The composition's program.
    cp: &'a CompProgram,
    /// Its time.
    frame: f32,
    /// Its space to surface pixels.
    outer: Affine,
    /// Where its matrices start in [`Scratch::world`].
    world: usize,
    /// Precompositions around it.
    depth: usize,
}

/// The most track mattes inside one another: a matte source that has a matte of its own draws
/// it, up to this depth, and without it past (a chain of mattes, or a cycle, ends there).
const MAX_MATTE_DEPTH: usize = 4;

/// Draws a layer, through its track matte when it has one (D20, D32).
///
/// lottie-web puts a matted layer's `<g>` (its transform, opacity and masks) inside a group
/// masked by the matte source, and the blend mode on that group. The source is the layer as it
/// draws itself, in the same composition at the same time (its transform, parents, opacity,
/// masks and range; hidden or `td`, it is still drawn here), and draws nothing at a frame out
/// of its range or at opacity 0: an alpha or luma matte then hides the layer.
fn draw_node(
    env: &Env<'_>,
    at: &At<'_>,
    inst: LayerInstance,
    mattes: usize,
    scratch: &mut Scratch,
    list: &mut DisplayList,
) {
    let Some(node) = at.cp.nodes.get(inst.node as usize) else {
        return;
    };
    let Some(matte) = node.matte.filter(|_| mattes < MAX_MATTE_DEPTH) else {
        draw_layer(env, at, inst, node.blend_mode, scratch, list);
        return;
    };
    let mark = list.commands.len();
    list.commands.push(Command::PushLayer {
        opacity: 1.0,
        blend: node.blend_mode,
        mask: None,
    });
    draw_layer(env, at, inst, BlendMode::Normal, scratch, list);
    if list.commands.len() == mark + 1 {
        list.commands.truncate(mark);
        return;
    }
    let matte_mark = list.commands.len();
    list.commands.push(Command::PushMatte);
    let world = scratch.world.get(at.world..).unwrap_or(&[]);
    if let Some(source) = at
        .cp
        .instance(env.comp, matte.source, at.frame, at.outer, world)
    {
        draw_node(env, at, source, mattes + 1, scratch, list);
    }
    let source_drew = list
        .commands
        .get(matte_mark + 1..)
        .is_some_and(|rest| rest.iter().any(Command::is_draw));
    if !source_drew {
        list.commands.truncate(matte_mark);
        // Nothing keeps an alpha or luma matted layer; nothing takes away from an inverted
        // one, whose group then only carries the blend mode.
        if matches!(matte.mode, MatteMode::Alpha | MatteMode::Luma) {
            list.commands.truncate(mark);
            return;
        }
    } else {
        list.commands.push(Command::PopMatte { mode: matte.mode });
    }
    list.commands.push(Command::PopLayer);
}

/// Draws a layer by itself: a `<g opacity>` with `blend` and its masks around what it draws.
fn draw_layer(
    env: &Env<'_>,
    at: &At<'_>,
    inst: LayerInstance,
    blend: BlendMode,
    scratch: &mut Scratch,
    list: &mut DisplayList,
) {
    let Some(node) = at.cp.nodes.get(inst.node as usize) else {
        return;
    };
    let frame = at.frame;
    let cx = Ctx {
        comp: env.comp,
        options: env.options,
        frame,
    };
    let layer = env.comp.layer(node.layer);
    let mask = layer
        .filter(|l| masks::has_masks(l))
        .map(|l| move |list: &mut DisplayList| masks::push(env.comp, l, frame, inst.matrix, list));
    masked_scope(list, inst.opacity, blend, mask, |list| match node.kind {
        NodeKind::Shape(range) => scratch.shapes.layer(&cx, range, inst.matrix, list),
        NodeKind::Solid {
            color,
            width,
            height,
        } => solid(color, width, height, inst.matrix, list),
        NodeKind::Image {
            asset,
            rect,
            placement,
            source,
        } => {
            let paint = Paint::Image {
                asset,
                placement,
                source,
            };
            rect_fill(rect, inst.matrix, paint, list);
        }
        NodeKind::Precomp {
            comp,
            width,
            height,
        } => {
            let (Some(child), Some(layer)) = (env.program.comp(comp), layer) else {
                return;
            };
            if at.depth >= env.options.max_precomp_depth {
                return;
            }
            let inner = inner_time(env.comp, layer, frame);
            clip(list, width, height, inst.matrix, |list| {
                draw_comp(env, child, inner, inst.matrix, at.depth + 1, scratch, list);
            });
        }
        NodeKind::None => {}
    });
}

/// The time inside a precomposition layer at `frame` of the composition holding it.
///
/// lottie-web (`CompElement.prepareFrame`, planning.md D30): with time remapping, `tm` at
/// `frame` (its keyframes in the outer time, like the layer's other properties) in seconds
/// times the root frame rate, a value equal to the layer's `op` read as `op - 1`; otherwise
/// `(frame - st) / sr`. The spec's `frame / sr - st` is not followed.
fn inner_time(comp: &Composition, layer: &Layer, frame: f32) -> f32 {
    if let Some(tm) = &layer.time_remap {
        let t = value::sample(tm, frame) * comp.frame_rate;
        return if t == layer.out_point {
            layer.out_point - 1.0
        } else {
            t
        };
    }
    // The parser reads a zero stretch as 1 (lottie-web's `!sr`); not a number is guarded too.
    let sr = if layer.time_stretch == 0.0 || layer.time_stretch.is_nan() {
        1.0
    } else {
        layer.time_stretch
    };
    (frame - layer.start_time) / sr
}

/// Runs `draw` clipped to the `width` x `height` rectangle at the origin, mapped by `m`: a
/// precomposition's clip (lottie-web's `clipPath` on the layer, `SVGBaseElement`). A clip of
/// no area draws nothing (lottie-web's path is then empty too); one around nothing is dropped.
fn clip(
    list: &mut DisplayList,
    width: f32,
    height: f32,
    m: Affine,
    draw: impl FnOnce(&mut DisplayList),
) {
    if width.is_nan() || height.is_nan() || width <= 0.0 || height <= 0.0 {
        return;
    }
    let mut path = list.take_path();
    path.move_to(Point::new(0.0, 0.0));
    path.line_to(Point::new(width, 0.0));
    path.line_to(Point::new(width, height));
    path.line_to(Point::new(0.0, height));
    path.close();
    let path = list.push_path(path);
    let mark = list.commands.len();
    list.commands.push(Command::PushClip { path, transform: m });
    draw(list);
    let drew = list
        .commands
        .get(mark + 1..)
        .is_some_and(|rest| rest.iter().any(Command::is_draw));
    if drew {
        list.commands.push(Command::PopClip);
    } else {
        list.commands.truncate(mark);
    }
}

/// A solid layer: a `width` x `height` rectangle at the origin (lottie-web's `rect` element).
fn solid(
    color: lottier_format::model::Color,
    width: f32,
    height: f32,
    matrix: Affine,
    list: &mut DisplayList,
) {
    // A test written as `!(w > 0)` would also catch NaN; spelled out for clippy.
    if width.is_nan() || height.is_nan() || width <= 0.0 || height <= 0.0 {
        return;
    }
    let rect = Rect::new(0.0, 0.0, width, height);
    rect_fill(rect, matrix, Paint::Solid(color8(color)), list);
}

/// A fill of `rect`: a solid layer's `rect` element, or the part of an image layer's
/// `<image>` box its picture covers.
fn rect_fill(rect: Rect, matrix: Affine, paint: Paint, list: &mut DisplayList) {
    let mut path = list.take_path();
    path.move_to(Point::new(rect.x0, rect.y0));
    path.line_to(Point::new(rect.x1, rect.y0));
    path.line_to(Point::new(rect.x1, rect.y1));
    path.line_to(Point::new(rect.x0, rect.y1));
    path.close();
    let path = list.push_path(path);
    list.commands.push(Command::Fill {
        path,
        transform: matrix,
        rule: FillRule::NonZero,
        paint,
        opacity: 1.0,
    });
}

#[cfg(test)]
mod mask_tests;
#[cfg(test)]
mod matte_tests;
#[cfg(test)]
mod precomp_tests;
#[cfg(test)]
mod repeater_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod trim_tests;
