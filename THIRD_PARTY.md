# Third-party credits

Lottier is written from scratch, but it reads other renderers to learn behaviour, edge cases and
speed tricks. When code in Lottier is **adapted closely** from another project (an algorithm
followed step by step, a table of constants, a lookup scheme), add a row here **and** a comment in
the source file that names the project and what was adapted.

Rules:
- Only adapt from projects whose licence is compatible with MIT (for example MIT, Apache-2.0, BSD,
  Zlib). Samsung rlottie and tlottie are MIT.
- **Never copy code from Telegram's rlottie fork (LGPL-2.1).** Its commit history may be used only
  as a list of malformed inputs to test against.
- General ideas that are common knowledge (for example "accumulate signed area per cell") do not
  need a row; following a specific implementation does.
- Dependencies listed in `Cargo.toml` do not need a row; their licences are checked by
  `cargo deny`.

| Project | Licence | What was adapted | Where in Lottier |
|---|---|---|---|
| [tlottie](https://github.com/dkaraush/tlottie) | MIT | Denial-of-service test cases for parsing (JSON generators and scenarios from `src/tests/dos.rs`), ported with adjusted sizes | `crates/lottier-format/tests/dos.rs` |
| [gjson.rs](https://github.com/tidwall/gjson.rs) | MIT | String scanning a chunk of bytes per step (`scan_string`), rewritten on safe chunks (32 bytes, compares instead of its byte-class table) and used only for long strings | `crates/lottier-format/src/parse/reader.rs` (`plain_run`) |
