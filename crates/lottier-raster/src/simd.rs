//! SIMD versions of the rasterizer's hot loops (planning.md §3.5, M3 step R6).
//!
//! This is the only module in Lottier where `unsafe` is allowed. Rules:
//! - every `unsafe` block has a `// SAFETY:` comment explaining why it is sound;
//! - every SIMD function has a scalar version and a test that checks both give equal output
//!   (here and in `tests`, on fixed and random input, every length 0..=67, unaligned starts).
//!
//! Versions: SSE2 (always present on x86_64), AVX2 (x86_64, detected at run time with `std`;
//! without `std`, compiled and used only when the build enables it), NEON (always present on aarch64). A
//! version is kept only when a benchmark shows it faster (planning.md §6).
//!
//! Both loops compute, per channel, `s + div255(d·(255 − Sa))` with `div255(x) = (x + 128 +
//! ((x + 128) >> 8)) >> 8`, exact rounding for `x <= 65535`. Every intermediate fits a `u16`:
//! `d·(255 − Sa) <= 65025`, plus 128 and its own high byte stays below 65536. The final add
//! saturates, as the scalar version's `min(255)` does (it never triggers on premultiplied input).

/// Source-over of one premultiplied colour at full coverage onto `px`:
/// `px = color + px·(255 − color.alpha)/255` per channel, rounded once.
pub(crate) fn blend_solid_full(px: &mut [[u8; 4]], color: [u8; 4]) {
    #[cfg(target_arch = "x86_64")]
    {
        #[cfg(feature = "std")]
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 was just detected on this CPU.
            return unsafe { x86::blend_solid_full_avx2(px, color) };
        }
        #[cfg(all(not(feature = "std"), target_feature = "avx2"))]
        {
            // SAFETY: the build enables AVX2, so every CPU it runs on has it.
            return unsafe { x86::blend_solid_full_avx2(px, color) };
        }
        #[allow(unreachable_code)]
        // SAFETY: SSE2 is part of the x86_64 baseline: every x86_64 CPU has it.
        unsafe {
            x86::blend_solid_full_sse2(px, color)
        }
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: NEON is part of the aarch64 baseline: every aarch64 CPU has it.
    unsafe {
        neon::blend_solid_full(px, color)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        scalar::blend_solid_full(px, color)
    }
}

/// Source-over of `src` onto `dst` at full factor, pixel by pixel:
/// `dst = src + dst·(255 − src.alpha)/255` per channel, rounded once. Extra pixels in the
/// longer slice are left alone.
pub(crate) fn blend_over_full(dst: &mut [[u8; 4]], src: &[[u8; 4]]) {
    #[cfg(target_arch = "x86_64")]
    {
        #[cfg(feature = "std")]
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 was just detected on this CPU.
            return unsafe { x86::blend_over_full_avx2(dst, src) };
        }
        #[cfg(all(not(feature = "std"), target_feature = "avx2"))]
        {
            // SAFETY: the build enables AVX2, so every CPU it runs on has it.
            return unsafe { x86::blend_over_full_avx2(dst, src) };
        }
        #[allow(unreachable_code)]
        // SAFETY: SSE2 is part of the x86_64 baseline: every x86_64 CPU has it.
        unsafe {
            x86::blend_over_full_sse2(dst, src)
        }
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: NEON is part of the aarch64 baseline: every aarch64 CPU has it.
    unsafe {
        neon::blend_over_full(dst, src)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        scalar::blend_over_full(dst, src)
    }
}

/// An opaque colour (alpha 255) at partial coverage `c` over `px`: per channel
/// `(S·c·255 + d·(65025 − 255·c)) / 65025`, rounded once, as `composite::blend_pixel` gives.
/// Nearly always one pixel (the edge pixels of opaque fills), so the SIMD versions work a pixel
/// at a time, its four channels in one register: with alpha 255 the formula is
/// `div255(S·c + d·(255 − c))`, and `S·c + d·(255 − c) <= 65025` fits a `u16` (module docs).
/// SSE2 only: the scalar version elsewhere, until a NEON one measures faster.
#[inline]
pub(crate) fn blend_opaque_partial(px: &mut [[u8; 4]], color: [u8; 4], c: u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE2 is part of the x86_64 baseline: every x86_64 CPU has it.
    unsafe {
        x86::blend_opaque_partial_sse2(px, color, c)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        scalar::blend_opaque_partial(px, color, c)
    }
}

/// The reference versions, and what every SIMD version does with the pixels left over after
/// its last full vector.
pub(crate) mod scalar {
    use crate::composite::div255;

    #[inline]
    pub(crate) fn blend_solid_full(px: &mut [[u8; 4]], color: [u8; 4]) {
        let inv = 255 - color[3] as u32;
        for p in px {
            for (d, s) in p.iter_mut().zip(color) {
                *d = (s as u32 + div255(*d as u32 * inv)).min(255) as u8;
            }
        }
    }

    /// `composite::blend_pixel`'s formula at partial coverage, for alpha 255 (at most 255, so
    /// its `min(255)` is left out). On x86_64 only the tests use it.
    #[cfg(any(test, not(target_arch = "x86_64")))]
    #[inline]
    pub(crate) fn blend_opaque_partial(px: &mut [[u8; 4]], color: [u8; 4], c: u8) {
        let c = c as u32;
        let inv = 65025 - 255 * c;
        for p in px {
            for (d, s) in p.iter_mut().zip(color) {
                *d = ((s as u32 * c * 255 + *d as u32 * inv + 32512) / 65025) as u8;
            }
        }
    }

    #[inline]
    pub(crate) fn blend_over_full(dst: &mut [[u8; 4]], src: &[[u8; 4]]) {
        for (p, s) in dst.iter_mut().zip(src) {
            let inv = 255 - s[3] as u32;
            for (d, s) in p.iter_mut().zip(*s) {
                *d = (s as u32 + div255(*d as u32 * inv)).min(255) as u8;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
pub(crate) mod x86 {
    use core::arch::x86_64::*;

    use super::scalar;

    /// `div255` on 16-bit lanes holding values up to 65025.
    #[target_feature(enable = "sse2")]
    #[inline]
    fn div255_sse2(x: __m128i) -> __m128i {
        let t = _mm_add_epi16(x, _mm_set1_epi16(128));
        _mm_srli_epi16::<8>(_mm_add_epi16(t, _mm_srli_epi16::<8>(t)))
    }

    /// `s + div255(d·inv)` for 4 pixels: `d` and `s` 16 bytes, `inv_lo`/`inv_hi` the factors
    /// for the low and high 2 pixels as 16-bit lanes.
    #[target_feature(enable = "sse2")]
    #[inline]
    fn over4_sse2(d: __m128i, s: __m128i, inv_lo: __m128i, inv_hi: __m128i) -> __m128i {
        let zero = _mm_setzero_si128();
        let lo = div255_sse2(_mm_mullo_epi16(_mm_unpacklo_epi8(d, zero), inv_lo));
        let hi = div255_sse2(_mm_mullo_epi16(_mm_unpackhi_epi8(d, zero), inv_hi));
        _mm_adds_epu8(_mm_packus_epi16(lo, hi), s)
    }

    /// 255 minus each pixel's alpha, in all four 16-bit lanes of that pixel, for the low and
    /// high 2 pixels of `s`.
    #[target_feature(enable = "sse2")]
    #[inline]
    fn inv_alpha_sse2(s: __m128i) -> (__m128i, __m128i) {
        let zero = _mm_setzero_si128();
        let k255 = _mm_set1_epi16(255);
        let a_lo =
            _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(_mm_unpacklo_epi8(s, zero)));
        let a_hi =
            _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(_mm_unpackhi_epi8(s, zero)));
        (_mm_sub_epi16(k255, a_lo), _mm_sub_epi16(k255, a_hi))
    }

    /// # Safety
    /// The CPU must support SSE2 (every x86_64 CPU does).
    #[target_feature(enable = "sse2")]
    pub(crate) unsafe fn blend_solid_full_sse2(px: &mut [[u8; 4]], color: [u8; 4]) {
        let (chunks, rest) = px.as_flattened_mut().as_chunks_mut::<16>();
        let inv = _mm_set1_epi16(255 - color[3] as i16);
        let s = _mm_set1_epi32(i32::from_le_bytes(color));
        for c in chunks {
            // SAFETY: `c` is 16 readable and writable bytes; unaligned loads and stores are
            // allowed.
            unsafe {
                let d = _mm_loadu_si128(c.as_ptr().cast());
                _mm_storeu_si128(c.as_mut_ptr().cast(), over4_sse2(d, s, inv, inv));
            }
        }
        scalar::blend_solid_full(rest.as_chunks_mut::<4>().0, color);
    }

    /// One pixel at a time: `div255(S·c + d·(255 − c))` in the low four 16-bit lanes.
    ///
    /// # Safety
    /// The CPU must support SSE2 (every x86_64 CPU does).
    #[target_feature(enable = "sse2")]
    #[inline]
    pub(crate) unsafe fn blend_opaque_partial_sse2(px: &mut [[u8; 4]], color: [u8; 4], c: u8) {
        let zero = _mm_setzero_si128();
        let s = _mm_unpacklo_epi8(_mm_cvtsi32_si128(i32::from_le_bytes(color)), zero);
        let sc = _mm_mullo_epi16(s, _mm_set1_epi16(c as i16));
        let k = _mm_set1_epi16(255 - c as i16);
        for p in px {
            let d = _mm_unpacklo_epi8(_mm_cvtsi32_si128(i32::from_le_bytes(*p)), zero);
            let x = div255_sse2(_mm_add_epi16(sc, _mm_mullo_epi16(d, k)));
            *p = _mm_cvtsi128_si32(_mm_packus_epi16(x, x)).to_le_bytes();
        }
    }

    /// # Safety
    /// The CPU must support SSE2 (every x86_64 CPU does).
    #[target_feature(enable = "sse2")]
    pub(crate) unsafe fn blend_over_full_sse2(dst: &mut [[u8; 4]], src: &[[u8; 4]]) {
        let n = dst.len().min(src.len());
        let (Some(dst), Some(src)) = (dst.get_mut(..n), src.get(..n)) else {
            return;
        };
        let (d_chunks, d_rest) = dst.as_flattened_mut().as_chunks_mut::<16>();
        let (s_chunks, s_rest) = src.as_flattened().as_chunks::<16>();
        for (d, s) in d_chunks.iter_mut().zip(s_chunks) {
            // SAFETY: `d` and `s` are 16 bytes each, `d` writable; unaligned loads and stores
            // are allowed.
            unsafe {
                let sv = _mm_loadu_si128(s.as_ptr().cast());
                let dv = _mm_loadu_si128(d.as_ptr().cast());
                let (inv_lo, inv_hi) = inv_alpha_sse2(sv);
                _mm_storeu_si128(d.as_mut_ptr().cast(), over4_sse2(dv, sv, inv_lo, inv_hi));
            }
        }
        scalar::blend_over_full(d_rest.as_chunks_mut::<4>().0, s_rest.as_chunks::<4>().0);
    }

    #[cfg(any(feature = "std", target_feature = "avx2"))]
    #[target_feature(enable = "avx2")]
    #[inline]
    fn div255_avx2(x: __m256i) -> __m256i {
        let t = _mm256_add_epi16(x, _mm256_set1_epi16(128));
        _mm256_srli_epi16::<8>(_mm256_add_epi16(t, _mm256_srli_epi16::<8>(t)))
    }

    #[cfg(any(feature = "std", target_feature = "avx2"))]
    /// The AVX2 `over4_sse2`, 8 pixels: unpacking and packing work within each 128-bit half,
    /// so pixels stay in place.
    #[target_feature(enable = "avx2")]
    #[inline]
    fn over8_avx2(d: __m256i, s: __m256i, inv_lo: __m256i, inv_hi: __m256i) -> __m256i {
        let zero = _mm256_setzero_si256();
        let lo = div255_avx2(_mm256_mullo_epi16(_mm256_unpacklo_epi8(d, zero), inv_lo));
        let hi = div255_avx2(_mm256_mullo_epi16(_mm256_unpackhi_epi8(d, zero), inv_hi));
        _mm256_adds_epu8(_mm256_packus_epi16(lo, hi), s)
    }

    #[cfg(any(feature = "std", target_feature = "avx2"))]
    /// # Safety
    /// The CPU must support AVX2.
    #[target_feature(enable = "avx2")]
    pub(crate) unsafe fn blend_solid_full_avx2(px: &mut [[u8; 4]], color: [u8; 4]) {
        let (chunks, rest) = px.as_flattened_mut().as_chunks_mut::<32>();
        let inv = _mm256_set1_epi16(255 - color[3] as i16);
        let s = _mm256_set1_epi32(i32::from_le_bytes(color));
        for c in chunks {
            // SAFETY: `c` is 32 readable and writable bytes; unaligned loads and stores are
            // allowed; AVX2 is enabled for this function.
            unsafe {
                let d = _mm256_loadu_si256(c.as_ptr().cast());
                _mm256_storeu_si256(c.as_mut_ptr().cast(), over8_avx2(d, s, inv, inv));
            }
        }
        // SAFETY: AVX2 implies SSE2.
        unsafe { blend_solid_full_sse2(rest.as_chunks_mut::<4>().0, color) };
    }

    #[cfg(any(feature = "std", target_feature = "avx2"))]
    /// # Safety
    /// The CPU must support AVX2.
    #[target_feature(enable = "avx2")]
    pub(crate) unsafe fn blend_over_full_avx2(dst: &mut [[u8; 4]], src: &[[u8; 4]]) {
        let n = dst.len().min(src.len());
        let (Some(dst), Some(src)) = (dst.get_mut(..n), src.get(..n)) else {
            return;
        };
        let (d_chunks, d_rest) = dst.as_flattened_mut().as_chunks_mut::<32>();
        let (s_chunks, s_rest) = src.as_flattened().as_chunks::<32>();
        let zero = _mm256_setzero_si256();
        let k255 = _mm256_set1_epi16(255);
        for (d, s) in d_chunks.iter_mut().zip(s_chunks) {
            // SAFETY: `d` and `s` are 32 bytes each, `d` writable; unaligned loads and stores
            // are allowed; AVX2 is enabled for this function.
            unsafe {
                let sv = _mm256_loadu_si256(s.as_ptr().cast());
                let dv = _mm256_loadu_si256(d.as_ptr().cast());
                let a_lo = _mm256_shufflehi_epi16::<0xFF>(_mm256_shufflelo_epi16::<0xFF>(
                    _mm256_unpacklo_epi8(sv, zero),
                ));
                let a_hi = _mm256_shufflehi_epi16::<0xFF>(_mm256_shufflelo_epi16::<0xFF>(
                    _mm256_unpackhi_epi8(sv, zero),
                ));
                let (inv_lo, inv_hi) = (_mm256_sub_epi16(k255, a_lo), _mm256_sub_epi16(k255, a_hi));
                _mm256_storeu_si256(d.as_mut_ptr().cast(), over8_avx2(dv, sv, inv_lo, inv_hi));
            }
        }
        // SAFETY: AVX2 implies SSE2.
        unsafe { blend_over_full_sse2(d_rest.as_chunks_mut::<4>().0, s_rest.as_chunks::<4>().0) };
    }
}

#[cfg(target_arch = "aarch64")]
pub(crate) mod neon {
    use core::arch::aarch64::*;

    use super::scalar;

    /// `s + div255(d·inv)` for 4 pixels (16 bytes), `inv` per byte.
    #[target_feature(enable = "neon")]
    #[inline]
    fn over4(d: uint8x16_t, s: uint8x16_t, inv: uint8x16_t) -> uint8x16_t {
        let k128 = vdupq_n_u16(128);
        let div = |x: uint16x8_t| {
            let t = vaddq_u16(x, k128);
            vshrn_n_u16::<8>(vaddq_u16(t, vshrq_n_u16::<8>(t)))
        };
        let lo = div(vmull_u8(vget_low_u8(d), vget_low_u8(inv)));
        let hi = div(vmull_high_u8(d, inv));
        vqaddq_u8(vcombine_u8(lo, hi), s)
    }

    /// # Safety
    /// The CPU must support NEON (every aarch64 CPU does).
    #[target_feature(enable = "neon")]
    pub(crate) unsafe fn blend_solid_full(px: &mut [[u8; 4]], color: [u8; 4]) {
        let (chunks, rest) = px.as_flattened_mut().as_chunks_mut::<16>();
        let inv = vdupq_n_u8(255 - color[3]);
        let s = vreinterpretq_u8_u32(vdupq_n_u32(u32::from_le_bytes(color)));
        for c in chunks {
            // SAFETY: `c` is 16 readable and writable bytes; NEON loads and stores of bytes
            // need no alignment.
            unsafe {
                let d = vld1q_u8(c.as_ptr());
                vst1q_u8(c.as_mut_ptr(), over4(d, s, inv));
            }
        }
        scalar::blend_solid_full(rest.as_chunks_mut::<4>().0, color);
    }

    /// # Safety
    /// The CPU must support NEON (every aarch64 CPU does).
    #[target_feature(enable = "neon")]
    pub(crate) unsafe fn blend_over_full(dst: &mut [[u8; 4]], src: &[[u8; 4]]) {
        let n = dst.len().min(src.len());
        let (Some(dst), Some(src)) = (dst.get_mut(..n), src.get(..n)) else {
            return;
        };
        let (d_chunks, d_rest) = dst.as_flattened_mut().as_chunks_mut::<16>();
        let (s_chunks, s_rest) = src.as_flattened().as_chunks::<16>();
        // Each pixel's alpha byte (3, 7, 11, 15) copied to its four bytes.
        let idx: [u8; 16] = [3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11, 11, 15, 15, 15, 15];
        // SAFETY: `idx` is 16 readable bytes.
        let idx = unsafe { vld1q_u8(idx.as_ptr()) };
        let k255 = vdupq_n_u8(255);
        for (d, s) in d_chunks.iter_mut().zip(s_chunks) {
            // SAFETY: `d` and `s` are 16 bytes each, `d` writable; NEON loads and stores of
            // bytes need no alignment.
            unsafe {
                let sv = vld1q_u8(s.as_ptr());
                let dv = vld1q_u8(d.as_ptr());
                let inv = vsubq_u8(k255, vqtbl1q_u8(sv, idx));
                vst1q_u8(d.as_mut_ptr(), over4(dv, sv, inv));
            }
        }
        scalar::blend_over_full(d_rest.as_chunks_mut::<4>().0, s_rest.as_chunks::<4>().0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// A small deterministic generator, so the tests need nothing outside the crate.
    struct Lcg(u64);

    impl Lcg {
        fn byte(&mut self) -> u8 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as u8
        }

        /// A premultiplied pixel (no channel above alpha), often fully opaque or transparent.
        fn pixel(&mut self) -> [u8; 4] {
            let a = match self.byte() % 8 {
                0 => 0,
                1 => 255,
                _ => self.byte(),
            };
            let mut c = || self.byte().min(a);
            [c(), c(), c(), a]
        }
    }

    /// Every version this build can run, by name.
    #[allow(clippy::type_complexity)]
    fn solid_versions() -> Vec<(&'static str, fn(&mut [[u8; 4]], [u8; 4]))> {
        let mut v: Vec<(&'static str, fn(&mut [[u8; 4]], [u8; 4]))> =
            alloc::vec![("dispatch", blend_solid_full)];
        #[cfg(target_arch = "x86_64")]
        {
            v.push(("sse2", |p, c| {
                // SAFETY: every x86_64 CPU has SSE2.
                unsafe { x86::blend_solid_full_sse2(p, c) }
            }));
            #[cfg(feature = "std")]
            if std::is_x86_feature_detected!("avx2") {
                v.push(("avx2", |p, c| {
                    // SAFETY: AVX2 was detected before this closure was added.
                    unsafe { x86::blend_solid_full_avx2(p, c) }
                }));
            }
        }
        #[cfg(target_arch = "aarch64")]
        v.push(("neon", |p, c| {
            // SAFETY: every aarch64 CPU has NEON.
            unsafe { neon::blend_solid_full(p, c) }
        }));
        v
    }

    #[allow(clippy::type_complexity)]
    fn over_versions() -> Vec<(&'static str, fn(&mut [[u8; 4]], &[[u8; 4]]))> {
        let mut v: Vec<(&'static str, fn(&mut [[u8; 4]], &[[u8; 4]]))> =
            alloc::vec![("dispatch", blend_over_full)];
        #[cfg(target_arch = "x86_64")]
        {
            v.push(("sse2", |d, s| {
                // SAFETY: every x86_64 CPU has SSE2.
                unsafe { x86::blend_over_full_sse2(d, s) }
            }));
            #[cfg(feature = "std")]
            if std::is_x86_feature_detected!("avx2") {
                v.push(("avx2", |d, s| {
                    // SAFETY: AVX2 was detected before this closure was added.
                    unsafe { x86::blend_over_full_avx2(d, s) }
                }));
            }
        }
        #[cfg(target_arch = "aarch64")]
        v.push(("neon", |d, s| {
            // SAFETY: every aarch64 CPU has NEON.
            unsafe { neon::blend_over_full(d, s) }
        }));
        v
    }

    #[allow(clippy::type_complexity)]
    fn opaque_partial_versions() -> Vec<(&'static str, fn(&mut [[u8; 4]], [u8; 4], u8))> {
        alloc::vec![
            ("dispatch", blend_opaque_partial),
            #[cfg(target_arch = "x86_64")]
            ("sse2", |p, color, c| {
                // SAFETY: every x86_64 CPU has SSE2.
                unsafe { x86::blend_opaque_partial_sse2(p, color, c) }
            }),
        ]
    }

    #[test]
    fn opaque_partial_versions_equal_scalar() {
        let mut rng = Lcg(3);
        for (name, f) in opaque_partial_versions() {
            for len in 0..=67 {
                for start in 0..3 {
                    for k in 0..6 {
                        let color = [rng.byte(), rng.byte(), rng.byte(), 255];
                        let c = match k {
                            0 => 0,
                            1 => 254,
                            _ => rng.byte().min(254),
                        };
                        let pixels: Vec<[u8; 4]> = (0..len + start).map(|_| rng.pixel()).collect();
                        let mut want = pixels.clone();
                        scalar::blend_opaque_partial(&mut want[start..], color, c);
                        let mut got = pixels.clone();
                        f(&mut got[start..], color, c);
                        assert_eq!(got, want, "{name} len {len} start {start} {color:?} at {c}");
                    }
                }
            }
        }
    }

    #[test]
    fn solid_versions_equal_scalar() {
        let mut rng = Lcg(1);
        for (name, f) in solid_versions() {
            for len in 0..=67 {
                for start in 0..3 {
                    for _ in 0..6 {
                        let color = rng.pixel();
                        let pixels: Vec<[u8; 4]> = (0..len + start).map(|_| rng.pixel()).collect();
                        let mut want = pixels.clone();
                        scalar::blend_solid_full(&mut want[start..], color);
                        let mut got = pixels.clone();
                        f(&mut got[start..], color);
                        assert_eq!(got, want, "{name} len {len} start {start} color {color:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn over_versions_equal_scalar() {
        let mut rng = Lcg(2);
        for (name, f) in over_versions() {
            for len in 0..=67 {
                for start in 0..3 {
                    for extra in [0, 3] {
                        let src: Vec<[u8; 4]> = (0..len + start).map(|_| rng.pixel()).collect();
                        let dst: Vec<[u8; 4]> =
                            (0..len + start + extra).map(|_| rng.pixel()).collect();
                        let mut want = dst.clone();
                        scalar::blend_over_full(&mut want[start..], &src[start..]);
                        let mut got = dst.clone();
                        f(&mut got[start..], &src[start..]);
                        assert_eq!(got, want, "{name} len {len} start {start} extra {extra}");
                    }
                }
            }
        }
    }

    /// Every colour alpha and destination value, through the SIMD versions: the edge cases of
    /// the 16-bit arithmetic (alpha 0 and 255, destination 255) included.
    #[test]
    fn solid_versions_equal_scalar_on_every_alpha_and_destination() {
        let dst: Vec<[u8; 4]> = (0..=255_u8).map(|d| [d, d / 2, 255 - d, d]).collect();
        for (name, f) in solid_versions() {
            for a in 0..=255_u8 {
                let color = [a, a / 3, 0, a];
                let mut want = dst.clone();
                scalar::blend_solid_full(&mut want, color);
                let mut got = dst.clone();
                f(&mut got, color);
                assert_eq!(got, want, "{name} alpha {a}");
            }
        }
    }
}
