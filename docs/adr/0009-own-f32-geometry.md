# 9. Own f32 geometry types

Date: 2026-12-26 (planning.md D14, was open decision O3). Status: accepted.

## Context

M2 needs points, affine transforms, paths and cubic beziers, and the operations the renderer
runs on them every frame: adaptive flattening, path measuring and trimming, stroking and dashing,
and the Lottie shape builders. The obvious crate is `kurbo`: well tested, with a good stroker and
flattening. It works in `f64` and covers far more than Lottier needs (arcs, quadratic splines,
offset curves, fitting). The rasterizer works in `f32` (planning.md §6), and every path goes
through flattening and stroking each frame, so converting to and from `f64` would sit on the hot
path.

## Decision

`lottier-geom` has its own small `f32` types (`Point`, `Affine`, `Rect`, `Path`) and its own
bezier, flattening, measuring, trimming, stroking and dashing code, with no runtime dependency.
`f64` is used only where error accumulates, such as summing segment lengths for trimming. kurbo,
tiny-skia and tlottie are references to read; an algorithm adapted closely from one of them is
credited in the source file and in `THIRD_PARTY.md`.

Tests may use dev-only dependencies: `proptest` for property tests and `tiny-skia` as a second
opinion on stroke output.

## Consequences

- One numeric type from the scene to the rasterizer, no conversions, and only the API the
  renderer needs; `no_std + alloc` without any feature negotiation.
- We write and maintain a stroker and a flattener, the parts of 2D geometry with the most edge
  cases (cusps, degenerate segments, tight joins). The tiny-skia comparison and property tests
  are there to catch them.
- Moving to kurbo later would mean converting at the scene boundary, not a redesign: the types
  are plain data.
