# 6. No global state, no threads by default

Date: before M0 (planning.md D3). Status: accepted; recorded after the fact on 2026-12-24.

## Context

rlottie has a global thread pool and a global model cache keyed by file path. Embedders (mobile
apps, browsers, game engines) want to control threads, caches and memory themselves, and global
state makes behaviour depend on what else runs in the process.

## Decision

- No global or static mutable state anywhere in Lottier: no caches, registries or pools.
- No threads are started unless the caller asks, through the optional `parallel` feature.
- Caching and sharing are the caller's choice: a `Composition` is immutable and cheap to share
  with `Arc`; each `Player` owns its own caches and scratch buffers.

## Consequences

- Predictable, embeddable behaviour; works in `no_std` and WebAssembly.
- Callers who want a model cache or a thread pool build it on top.
- Adding global state later would break this guarantee for every embedder.
