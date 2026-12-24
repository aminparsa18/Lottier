# 4. Lenient on references, strict on structure

Date: 2026-12-24. Status: accepted (planning.md D9).

## Context

Real files are messy: parents that do not exist, assets referenced but missing, mattes without
a matte layer, occasional cycles. lottie-web usually ignores such a reference (or recurses forever
on cycles). At the same time a value of the wrong type is usually a sign of a broken or hostile
file, and guessing its meaning makes behaviour unpredictable.

## Decision

- A reference that cannot be used is dropped with a warning and the file still loads: a missing
  or self parent, a missing or wrong-kind asset, a matte with no matte layer, a duplicate `ind` or
  asset id (the first wins), and the link that closes a parent or precomposition cycle.
- A value of the wrong JSON type is an error with its path. Exceptions are made only where real
  files in the corpus showed a known variant: effect and layer style types written as strings,
  strings inside `sy`, objects where a generic value was expected (skipped), `e: 1` on a plain
  file name, base64 with a trailing partial group.
- Known format variants are accepted everywhere (number or one-element array, old and new
  keyframe layouts, colours as 0-1, 0-255 or `#rrggbb`, late `ty`, split position…).
- Warnings are grouped by kind (first path plus a count) in the `FeatureReport`.

## Consequences

- Files that lottie-web plays still load; problems are visible in the report.
- Every leniency is a decision recorded here or in planning.md, with a corpus file or fixture
  that needs it, so the set does not grow by accident.
- Changing a rejection into a warning (or back) changes which files load for users.
