# 2. Immutable, index-based data model

Date: 2026-12-24. Status: accepted (planning.md §3.3, M1).

## Context

A parsed animation is shared by many players and threads (planning.md §3.7) and walked every
frame by the scene evaluator. rlottie's model uses shared pointers everywhere and mixes model and
render state, which costs allocations and makes sharing and cycle handling hard.

## Decision

`lottier_format::Composition` is built once and never changed:

- Layers, shape items and assets live in one `Vec` each. They refer to each other by typed
  indices (`LayerId`, `AssetId`, `ShapeId`) or by contiguous ranges (`LayerRange` for a
  composition's layer list, `ShapeRange` for a group's children). There are no `Rc`/`Arc`
  pointers and no cycles inside the model.
- Every animatable value is a `Property<T>`: `Static(T)` or `Animated(Box<Track<T>>)`. A track
  stores keyframes as a structure of arrays (times, values, easing, spatial tangents).
- Bezier points and gradient stop numbers are stored once in shared buffers
  (`Composition::points`, `Composition::gradient_data`); values hold ranges into them, so a
  keyframe that inherits a path copies a range, not the points.
- References are resolved at load (`parent: Option<LayerId>`, `matte: Option<TrackMatte>`,
  assets) so later stages never search by name or `ind`.
- Per-playback state (caches, keyframe cursors, overrides) lives in the player, never in the
  model.

## Consequences

- The model is `Send + Sync` and cheap to share with `Arc`.
- The static case of a property costs one branch and no lookup; tracks touch little memory.
- Children of a group are contiguous, so the parser collects a list's items before appending
  them; a list cannot be extended later.
- Readers go through accessors (`Composition::bezier`, `gradient_stops`, `layer_slice`) that
  return empty slices for out-of-range data instead of panicking.
- Changing this shape later means rewriting the scene and renderer crates built on it.
