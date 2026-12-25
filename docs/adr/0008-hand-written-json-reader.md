# 8. JSON parser: a hand-written reader replaces serde_json

Date: 2026-12-25. Status: accepted (planning-parser.md PD2; closes open decision P1).
Supersedes [ADR 0001](0001-json-parser.md).

## Context

ADR 0001 chose serde_json with hand-written visitors, and said to revisit if parsing turned out
to be a significant share of load time. It did. After a first speed pass the per-file median
was still 1.13x Samsung rlottie and 1.26x tlottie (docs/benchmarks.md), and profiling put most of
the remaining cost in going through serde's visitor interface for every value, not in
tokenizing. D13 makes the parser's speed a condition for starting M2.

A hand-written pull reader (`parse/reader.rs`, about 800 lines of safe Rust) was built next to
the serde path, with each object's reader mirroring its visitor so that both fill the same raw
records and share the same build and validation code. It now reads the whole format, including
text, fonts, glyphs and slots. On the 530 corpus files that load, it builds exactly the same
`Composition` (warnings and feature report included) and takes 0.80 of serde's total time
(per-file median 0.88; 12-20% across runs on a busy machine). The differential fuzz target ran
millions of inputs with both paths.

Options: keep serde_json and accept the gap; `simd-json` (needs `std`, a mutable copy of the
input, and SIMD that wasm32 lacks by default, and through serde it keeps the per-value cost);
the hand-written reader.

## Decision

Replace serde_json with the hand-written reader in `lottier-format`, removing the `serde` and
`serde_json` dependencies once the swap lands (planning-parser.md B4). Until then the serde path
stays as the reference that the reader is checked against.

The reader's rules, which the serde path used to provide or which change with it:

- **Strict JSON.** RFC 8259 syntax, checked everywhere, including inside values the parser
  skips (PD1; ADR 0004, strict on structure). No "squash" skipping by tracking only quotes and
  brackets: it measured no gain and would accept `[1 2]`, `{"a" 1}` and `[1,]`.
- **Depth.** Arrays and objects the parser descends into may nest 127 deep, as serde_json allowed,
  which keeps recursion off the end of the stack. Values that are skipped are walked without
  recursion and have no depth limit.
- **Errors** (PD3). Offsets are exact byte offsets, with no conversion from line and column. A
  syntax error points at the first byte where the input stops being valid JSON (the end of the
  input if it stops too early); any other error points at where the value its JSON path names
  starts. Syntax messages keep serde_json's wording; wrong-type errors read "expected X, found Y".
- **Checked by its own rules.** An independent JSON grammar checker (`parse/json_check.rs`)
  verifies syntax offsets, and a path resolver verifies the other offsets, so the checks keep
  working after serde_json is removed.

## Consequences

- Faster parsing (0.80 of serde's total time on the corpus), two fewer dependencies, exact error
  offsets.
- Lottier owns a JSON parser for untrusted input, with no outside maintainers. It must stay
  covered: unit tests, the malformed-input, limit and DoS tests, about 10,000 malformed variants
  of the fixtures, and fuzzing (planning-parser.md B3 runs the differential target for hours and
  adds it to CI; after B4 the `parse` and `parse_json` targets cover the reader alone).
- Every fuzz crash or disagreement becomes a regression test, as before (ADR 0003).
- Speed work continues on the reader (planning-parser.md, Phase C), measured as before.
