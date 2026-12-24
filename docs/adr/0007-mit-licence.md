# 7. Licence: MIT

Date: 2026-12-24 (planning.md D5). Status: accepted; recorded after the fact on 2026-12-24.

## Context

Lottier reads other renderers to learn behaviour and may adapt ideas from them with credit.
Samsung rlottie and tlottie are MIT; Telegram's rlottie fork is LGPL-2.1.

## Decision

Lottier is MIT licensed. Every crate sets `license = "MIT"`. `cargo deny` allows only
dependency licences compatible with MIT (MIT, MIT-0, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0,
CC0-1.0). Code adapted closely from another project is credited in the source file and in
`THIRD_PARTY.md`. Code from Telegram's LGPL fork is never copied; its history is used only as a
list of malformed inputs.

## Consequences

- Ideas adapted from rlottie and tlottie with credit stay compatible.
- Easy to embed in closed-source and permissively licensed software.
- Changing the licence later needs every contributor's agreement.
