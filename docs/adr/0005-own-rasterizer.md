# 5. Own rasterizer as the main backend

Date: before M0 (planning.md D2). Status: accepted; recorded after the fact on 2026-12-24.

## Context

Speed is a main goal (planning.md goal 2: faster than rlottie, on par with tlottie), and
rasterization and compositing are where most frame time goes. General-purpose 2D libraries
(tiny-skia, vello's CPU path) are good but do not expose the structure Lottie rendering can
exploit.

## Decision

Lottier draws with its own coverage rasterizer and compositor in `lottier-raster`: sparse
coverage spans, span-based masks and mattes, cached coverage for static subtrees, band-based
processing that can run in parallel, and SIMD in one audited module. tiny-skia is used only in
tests, as a second opinion for pixel comparisons. Other backends (GPU) can be added behind the
backend-neutral display list.

## Consequences

- Full control over the hot paths and over memory; masks and mattes on spans are cheap.
- More code to write and test (stroker, rasterizer, compositing), and the only `unsafe` in the
  project, limited to `lottier-raster`'s `simd` module with equality tests against scalar code.
- Switching to an external rasterizer later would discard the span-based design.
