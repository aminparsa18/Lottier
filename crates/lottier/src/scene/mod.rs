//! Scene evaluation: the load-time compile of a composition into a render program, and the
//! per-frame evaluation that produces a backend-neutral display list.
//!
//! Kept inside `lottier` until its boundary is clear, then split into `lottier-scene`
//! (planning.md §3.2). Milestone M4 builds it in steps (planning.md, M4):
//! - S1: the render program ([`program::Program`]), layer transforms and the viewport fit;
//! - S2: shapes and paints into a display list ([`display::DisplayList`], [`build`]);
//! - S3: the raster backend and the `Player` that owns the per-frame buffers.
//!
//! M4 evaluates every property at one value ([`value::sample`]); keyframe interpolation is M5.

// Nothing outside the tests calls the scene until S3's `Player` does.
#![cfg_attr(not(test), allow(dead_code))]

mod display;
mod program;
mod shapes;
mod transform;
mod value;
mod viewport;

use alloc::vec::Vec;

use lottier_format::model::FillRule;
use lottier_format::{Composition, LoadOptions};
use lottier_geom::{Affine, Point};

use display::{Command, DisplayList, Paint};
use program::{LayerInstance, NodeKind, Program};
use shapes::{Ctx, ShapeBuilder, color8, scope};
use viewport::Viewport;

/// Buffers a frame's evaluation needs, kept between frames so a steady state allocates
/// nothing (planning.md §3.7). The `Player` will own one.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    /// Every node's matrix.
    world: Vec<Affine>,
    /// The layers drawn this frame.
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
    program.evaluate(
        comp,
        frame,
        viewport.transform,
        &mut scratch.world,
        &mut scratch.instances,
    );
    let cx = Ctx {
        comp,
        options,
        frame,
    };
    for inst in &scratch.instances {
        let Some(node) = program.nodes.get(inst.node as usize) else {
            continue;
        };
        let shapes = &mut scratch.shapes;
        // A layer is a `<g opacity>` (with its blend mode) around what it draws.
        scope(list, inst.opacity, node.blend_mode, |list| {
            match node.kind {
                NodeKind::Shape(range) => shapes.layer(&cx, range, inst.matrix, list),
                NodeKind::Solid {
                    color,
                    width,
                    height,
                } => solid(color, width, height, inst.matrix, list),
                NodeKind::None => {}
            }
        });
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
    let mut path = list.take_path();
    path.move_to(Point::new(0.0, 0.0));
    path.line_to(Point::new(width, 0.0));
    path.line_to(Point::new(width, height));
    path.line_to(Point::new(0.0, height));
    path.close();
    let path = list.push_path(path);
    list.commands.push(Command::Fill {
        path,
        transform: matrix,
        rule: FillRule::NonZero,
        paint: Paint::Solid(color8(color)),
        opacity: 1.0,
    });
}

#[cfg(test)]
mod tests;
