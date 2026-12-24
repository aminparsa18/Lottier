# 3. Limits enforced while parsing, one error type, no panics

Date: 2026-12-24. Status: accepted (planning.md §3.8, D10).

## Context

Lottie files arrive from untrusted sources (stickers, downloads). rlottie collected crash fixes
over years; tlottie needed thousands of lines of denial-of-service tests. A file must not be able
to crash the process or use unbounded memory or time.

## Decision

- Every quantity that grows with the input is bounded by a field of `LoadOptions`, with defaults
  far above real files: input bytes, layers, shape items, keyframes, path points, masks, effects,
  nesting depth, canvas size, dash segments, gradient stops, star points, precomposition depth,
  expanded precomposition instances and compounded repeater copies.
- Counts are checked as items are read, so a file is rejected before it allocates much past a
  limit. Only the limits that need the whole file (precomposition depth and instances,
  compounded repeater copies) are checked right after parsing.
- Every failure is one `lottier_format::Error`: `Syntax`, `Invalid` or `LimitExceeded`, with the
  byte offset and the JSON path where it was found.
- No `unwrap`, `expect`, `panic!` or unchecked indexing on data from a file; workspace clippy
  lints deny them. Every fuzz crash becomes a regression test.

## Consequences

- Callers can load untrusted files with the defaults, or tighten them.
- `LoadOptions` is `#[non_exhaustive]`: new limits can be added without breaking callers.
- The renderer will need its own per-frame work budgets (for example dash amplification); those
  are not parse limits.
- Removing a limit, or making errors panic, would break a guarantee callers rely on.
