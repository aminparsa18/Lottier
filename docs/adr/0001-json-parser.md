# 1. JSON parser: serde_json with hand-written visitors

Date: 2026-12-24. Status: accepted (planning.md D6; closes open decision O2).

## Context

Lottie files are JSON with irregular values: a value may be a number or an array, a property
static or keyframed, keys of shape items change meaning with `ty` and `ty` can come last, colours
come in several encodings. The parser must run in `no_std + alloc`, never panic, enforce limits
while reading (not after building a huge tree), and report errors with a position.

Options: `serde_json` with derived types, `serde_json` with hand-written visitors, `simd-json`,
or a hand-written tokenizer (as tlottie does).

## Decision

Use `serde_json` (features `alloc`, `raw_value`) as the tokenizer, and build the model with
hand-written `Visitor` / `DeserializeSeed` implementations that carry a parse context (arenas,
limit counters, feature report, JSON path). Never deserialize into `serde_json::Value` on the main
path. Derived `Deserialize` impls are not used: they cannot express Lottie's variants without
intermediate trees, and they cannot see the shared context.

## Consequences

- One pass, values read once; limits are counted as items are read.
- Byte offsets come from serde_json's line and column, converted after an error; the JSON path is
  tracked by our visitors.
- serde_json's recursion limit (128) bounds stack depth on the parsed path; unknown values are
  skipped iteratively.
- Revisit only if measurement shows parsing is a significant share of load time, by comparing
  against `simd-json` and a hand-written tokenizer.
