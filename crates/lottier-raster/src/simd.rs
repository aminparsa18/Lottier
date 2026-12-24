//! SIMD versions of the rasterizer's hot loops (NEON, SSE2/AVX2, wasm SIMD128).
//!
//! This is the only module in Lottier where `unsafe` is allowed. Rules:
//! - every `unsafe` block has a `// SAFETY:` comment explaining why it is sound;
//! - every SIMD function has a scalar version and a test that checks both give equal output.
//!
//! Empty until milestone M3.
