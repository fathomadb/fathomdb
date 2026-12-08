//! Pure-Rust SIMD vector quantization and distance kernels for FathomDB.
//!
//! All `pub` entrypoints validate slice lengths (and finiteness where required)
//! at runtime before dispatching to `unsafe` AVX2 / FMA (`x86_64`) or NEON
//! (`aarch64`) intrinsics so safe Rust callers can never trigger out-of-bounds
//! memory access even in release builds.

/// Pack an `f32` slice into 1-bit sign-quantized bytes (LSB-first per byte),
/// matching `sqlite-vec`'s `vec_quantize_binary` (`v > 0.0`).
///
/// Unused trailing bits in the final byte (when `vec.len()` is not a multiple
/// of 8) are guaranteed to be zeroed.
///
/// # Panics
///
/// Panics if `out.len() != vec.len().div_ceil(8)`.
pub fn quantize_binary_f32(vec: &[f32], out: &mut [u8]) {
    let expected = vec.len().div_ceil(8);
    assert_eq!(
        out.len(),
        expected,
        "quantize_binary_f32: out len {} != expected {expected}",
        out.len()
    );
    out.fill(0);
    for (i, &v) in vec.iter().enumerate() {
        if v > 0.0 {
            out[i >> 3] |= 1u8 << (i & 7);
        }
    }
}

/// Pack `(vec[i] - mean[i])` into 1-bit sign-quantized bytes (LSB-first per byte).
///
/// Unused trailing bits in the final byte (when `vec.len()` is not a multiple
/// of 8) are guaranteed to be zeroed.
///
/// # Panics
///
/// Panics if `vec.len() != mean.len()` or `out.len() != vec.len().div_ceil(8)`.
pub fn quantize_binary_centered_f32(vec: &[f32], mean: &[f32], out: &mut [u8]) {
    assert_eq!(
        vec.len(),
        mean.len(),
        "quantize_binary_centered_f32: vec len {} != mean len {}",
        vec.len(),
        mean.len()
    );
    let expected = vec.len().div_ceil(8);
    assert_eq!(
        out.len(),
        expected,
        "quantize_binary_centered_f32: out len {} != expected {expected}",
        out.len()
    );
    out.fill(0);
    for (i, (&v, &m)) in vec.iter().zip(mean.iter()).enumerate() {
        if (v - m) > 0.0 {
            out[i >> 3] |= 1u8 << (i & 7);
        }
    }
}

/// Scalar quantization (SQ8): encodes a finite `f32` vector into
/// `[min_f32_le (4B), scale_f32_le (4B), q0..q_{dim-1} (u8)]`.
///
/// Computes `span` and `scale` in `f64` so finite extremes (e.g. `±2e38`)
/// never overflow to `+Inf`. Constant vectors (`min == max`) receive a small
/// positive `scale` so dequantization remains well-defined.
///
/// # Panics
///
/// Panics if any element of `vec` is non-finite (`NaN` or `±Inf`).
pub fn quantize_sq8(vec: &[f32], out: &mut Vec<u8>) {
    assert!(vec.iter().all(|v| v.is_finite()), "quantize_sq8: input contains non-finite value");
    out.clear();
    out.reserve(8 + vec.len());
    if vec.is_empty() {
        out.extend_from_slice(&0.0f32.to_le_bytes());
        out.extend_from_slice(&1.0f32.to_le_bytes());
        return;
    }
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &v in vec {
        let vf = v as f64;
        if vf < min_v {
            min_v = vf;
        }
        if vf > max_v {
            max_v = vf;
        }
    }
    let span = (max_v - min_v).max(1e-12);
    let scale_f64 = span / 255.0;
    let min_f32 = min_v as f32;
    let scale_f32 = (scale_f64 as f32).max(f32::MIN_POSITIVE);
    out.extend_from_slice(&min_f32.to_le_bytes());
    out.extend_from_slice(&scale_f32.to_le_bytes());
    let inv_scale = 1.0 / (scale_f32 as f64);
    let min_origin = min_f32 as f64;
    for &v in vec {
        let q = (((v as f64) - min_origin) * inv_scale).round().clamp(0.0, 255.0) as u8;
        out.push(q);
    }
}

/// Approximate L2 distance between an SQ8-encoded blob and an `f32` query vector.
///
/// Returns `None` if `sq8_blob.len() != 8 + query.len()`, if the SQ8 header
/// carries non-finite floats or `scale <= 0.0`, or if any element of `query`
/// is non-finite. Falls back to `f64` accumulation on finite `f32` overflow.
pub fn l2_distance_sq8_blob(sq8_blob: &[u8], query: &[f32]) -> Option<f32> {
    if sq8_blob.len() != 8 + query.len() {
        return None;
    }
    let min_v = f32::from_le_bytes(sq8_blob[0..4].try_into().ok()?);
    let scale = f32::from_le_bytes(sq8_blob[4..8].try_into().ok()?);
    if !min_v.is_finite() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    if !query.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    let codes = &sq8_blob[8..];
    let len = query.len();
    let mut i = 0usize;
    while i + 4 <= len {
        let d0 = (min_v + (codes[i] as f32) * scale) - query[i];
        let d1 = (min_v + (codes[i + 1] as f32) * scale) - query[i + 1];
        let d2 = (min_v + (codes[i + 2] as f32) * scale) - query[i + 2];
        let d3 = (min_v + (codes[i + 3] as f32) * scale) - query[i + 3];
        acc0 += d0 * d0;
        acc1 += d1 * d1;
        acc2 += d2 * d2;
        acc3 += d3 * d3;
        i += 4;
    }
    let mut acc = (acc0 + acc1) + (acc2 + acc3);
    while i < len {
        let d = (min_v + (codes[i] as f32) * scale) - query[i];
        acc += d * d;
        i += 1;
    }
    if acc.is_finite() {
        Some(acc.sqrt())
    } else {
        // Overflow fallback in f64 for extreme finite vectors.
        let mut acc64 = 0.0f64;
        for (&q, &b) in codes.iter().zip(query.iter()) {
            let d = ((min_v as f64) + (q as f64) * (scale as f64)) - (b as f64);
            acc64 += d * d;
        }
        Some(acc64.sqrt() as f32)
    }
}

/// Scalar/portable `u64::count_ones` Hamming distance (compiles to hardware
/// `POPCNT` on `x86_64` and `CNT` on `aarch64`).
///
/// # Panics
///
/// Panics if `a.len() != b.len()`.
#[inline]
pub fn hamming_distance_portable(a: &[u8], b: &[u8]) -> u32 {
    assert_eq!(
        a.len(),
        b.len(),
        "hamming_distance_portable: len mismatch {} vs {}",
        a.len(),
        b.len()
    );
    let len = a.len();
    let mut i = 0;
    let mut acc = 0u32;
    while i + 8 <= len {
        let va = u64::from_le_bytes(a[i..i + 8].try_into().unwrap());
        let vb = u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        acc += (va ^ vb).count_ones();
        i += 8;
    }
    while i < len {
        acc += (a[i] ^ b[i]).count_ones();
        i += 1;
    }
    acc
}

/// Pure-Rust Hamming distance with runtime AVX2 (`x86_64`) / NEON (`aarch64`) dispatch.
///
/// # Panics
///
/// Panics if `a.len() != b.len()`.
#[inline]
pub fn hamming_distance(a: &[u8], b: &[u8]) -> u32 {
    assert_eq!(a.len(), b.len(), "hamming_distance: len mismatch {} vs {}", a.len(), b.len());
    #[cfg(target_arch = "x86_64")]
    {
        if a.len() >= 32 && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: equal lengths asserted above; AVX2 checked at runtime.
            return unsafe { hamming_distance_avx2(a, b) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if a.len() >= 16 && std::arch::is_aarch64_feature_detected!("neon") {
            // SAFETY: equal lengths asserted above; NEON checked at runtime.
            return unsafe { hamming_distance_neon(a, b) };
        }
    }
    hamming_distance_portable(a, b)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn hamming_distance_avx2(a: &[u8], b: &[u8]) -> u32 {
    use std::arch::x86_64::*;
    let len = a.len();
    let mut i = 0usize;

    let lookup = _mm256_setr_epi8(
        0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4, 0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3,
        3, 4,
    );
    let low_mask = _mm256_set1_epi8(0x0f);
    let mut total = _mm256_setzero_si256();

    while i + 32 <= len {
        let va = _mm256_loadu_si256(a.as_ptr().add(i) as *const __m256i);
        let vb = _mm256_loadu_si256(b.as_ptr().add(i) as *const __m256i);
        let x = _mm256_xor_si256(va, vb);
        let lo = _mm256_and_si256(x, low_mask);
        let hi = _mm256_and_si256(_mm256_srli_epi16(x, 4), low_mask);
        let pop_lo = _mm256_shuffle_epi8(lookup, lo);
        let pop_hi = _mm256_shuffle_epi8(lookup, hi);
        let sum8 = _mm256_add_epi8(pop_lo, pop_hi);
        let sad = _mm256_sad_epu8(sum8, _mm256_setzero_si256());
        total = _mm256_add_epi64(total, sad);
        i += 32;
    }

    let mut lanes = [0u64; 4];
    _mm256_storeu_si256(lanes.as_mut_ptr() as *mut __m256i, total);
    let mut acc = (lanes[0] + lanes[1] + lanes[2] + lanes[3]) as u32;

    if i < len {
        acc += hamming_distance_portable(&a[i..], &b[i..]);
    }
    acc
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn hamming_distance_neon(a: &[u8], b: &[u8]) -> u32 {
    use std::arch::aarch64::*;
    let len = a.len();
    let mut i = 0usize;
    let mut total = vdupq_n_u64(0);
    while i + 16 <= len {
        let va = vld1q_u8(a.as_ptr().add(i));
        let vb = vld1q_u8(b.as_ptr().add(i));
        let x = veorq_u8(va, vb);
        let cnt = vcntq_u8(x);
        let s16 = vpaddlq_u8(cnt);
        let s32 = vpaddlq_u16(s16);
        let s64 = vpaddlq_u32(s32);
        total = vaddq_u64(total, s64);
        i += 16;
    }
    let mut acc = (vgetq_lane_u64(total, 0) + vgetq_lane_u64(total, 1)) as u32;
    if i < len {
        acc += hamming_distance_portable(&a[i..], &b[i..]);
    }
    acc
}

/// Portable `f32` L2-squared distance over two slices.
///
/// # Panics
///
/// Panics if `a.len() != b.len()`.
#[inline]
pub fn l2_squared_f32_portable(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(
        a.len(),
        b.len(),
        "l2_squared_f32_portable: len mismatch {} vs {}",
        a.len(),
        b.len()
    );
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    let mut i = 0;
    let len = a.len();
    while i + 4 <= len {
        let d0 = a[i] - b[i];
        let d1 = a[i + 1] - b[i + 1];
        let d2 = a[i + 2] - b[i + 2];
        let d3 = a[i + 3] - b[i + 3];
        acc0 += d0 * d0;
        acc1 += d1 * d1;
        acc2 += d2 * d2;
        acc3 += d3 * d3;
        i += 4;
    }
    let mut acc = (acc0 + acc1) + (acc2 + acc3);
    while i < len {
        let d = a[i] - b[i];
        acc += d * d;
        i += 1;
    }
    acc
}

/// Portable `f32` L2 distance with `f64` overflow fallback.
///
/// # Panics
///
/// Panics if `a.len() != b.len()`.
#[inline]
pub fn l2_distance_f32_portable(a: &[f32], b: &[f32]) -> f32 {
    let sq = l2_squared_f32_portable(a, b);
    if sq.is_finite() {
        sq.sqrt()
    } else {
        l2_f64_fallback(a, b)
    }
}

#[inline]
fn l2_f64_fallback(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = 0.0f64;
    for (&av, &bv) in a.iter().zip(b.iter()) {
        let d = (av as f64) - (bv as f64);
        acc += d * d;
    }
    acc.sqrt() as f32
}

#[inline]
fn l2_le_bytes_f64_fallback(a_le_bytes: &[u8], b: &[f32]) -> f32 {
    let mut acc = 0.0f64;
    for (chunk, &bv) in a_le_bytes.chunks_exact(4).zip(b.iter()) {
        let av = f32::from_le_bytes(chunk.try_into().unwrap()) as f64;
        let d = av - (bv as f64);
        acc += d * d;
    }
    acc.sqrt() as f32
}

/// Pure-Rust `f32` L2 distance with runtime AVX2+FMA (`x86_64`) / NEON (`aarch64`)
/// dispatch and `f64` overflow fallback.
///
/// # Panics
///
/// Panics if `a.len() != b.len()`.
#[inline]
pub fn l2_distance_f32(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "l2_distance_f32: len mismatch {} vs {}", a.len(), b.len());
    let sq = {
        #[cfg(target_arch = "x86_64")]
        {
            if a.len() >= 8
                && std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma")
            {
                // SAFETY: equal lengths asserted above; AVX2+FMA checked at runtime.
                unsafe { l2_squared_f32_avx2(a, b) }
            } else {
                l2_squared_f32_portable(a, b)
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            if a.len() >= 4 && std::arch::is_aarch64_feature_detected!("neon") {
                // SAFETY: equal lengths asserted above; NEON checked at runtime.
                unsafe { l2_squared_f32_neon(a, b) }
            } else {
                l2_squared_f32_portable(a, b)
            }
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            l2_squared_f32_portable(a, b)
        }
    };
    if sq.is_finite() {
        sq.sqrt()
    } else {
        l2_f64_fallback(a, b)
    }
}

/// Compute L2 distance directly from raw little-endian `f32` BLOB bytes without
/// allocating an intermediate `Vec<f32>`, using runtime AVX2+FMA (`x86_64`) /
/// NEON (`aarch64`) dispatch and `f64` overflow fallback.
///
/// # Panics
///
/// Panics if `b.len() * 4` overflows `usize` or if `a_le_bytes.len() != b.len() * 4`.
#[inline]
pub fn l2_distance_f32_le_bytes(a_le_bytes: &[u8], b: &[f32]) -> f32 {
    let expected_bytes =
        b.len().checked_mul(4).expect("l2_distance_f32_le_bytes: dim * 4 overflow");
    assert_eq!(
        a_le_bytes.len(),
        expected_bytes,
        "l2_distance_f32_le_bytes: byte len {} != expected {expected_bytes}",
        a_le_bytes.len()
    );
    let sq = {
        #[cfg(target_arch = "x86_64")]
        {
            if b.len() >= 8
                && std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma")
            {
                // SAFETY: byte len == b.len() * 4 asserted above; `_mm256_loadu_ps` supports unaligned pointers.
                unsafe { l2_squared_f32_le_bytes_avx2(a_le_bytes, b) }
            } else {
                l2_squared_f32_le_bytes_portable(a_le_bytes, b)
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            if b.len() >= 4 && std::arch::is_aarch64_feature_detected!("neon") {
                // SAFETY: byte len == b.len() * 4 asserted above; NEON checked at runtime.
                unsafe { l2_squared_f32_le_bytes_neon(a_le_bytes, b) }
            } else {
                l2_squared_f32_le_bytes_portable(a_le_bytes, b)
            }
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            l2_squared_f32_le_bytes_portable(a_le_bytes, b)
        }
    };
    if sq.is_finite() {
        sq.sqrt()
    } else {
        l2_le_bytes_f64_fallback(a_le_bytes, b)
    }
}

#[inline]
fn l2_squared_f32_le_bytes_portable(a_le_bytes: &[u8], b: &[f32]) -> f32 {
    let len = b.len();
    let mut i = 0usize;
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    while i + 4 <= len {
        let off = i * 4;
        let d0 = f32::from_le_bytes(a_le_bytes[off..off + 4].try_into().unwrap()) - b[i];
        let d1 = f32::from_le_bytes(a_le_bytes[off + 4..off + 8].try_into().unwrap()) - b[i + 1];
        let d2 = f32::from_le_bytes(a_le_bytes[off + 8..off + 12].try_into().unwrap()) - b[i + 2];
        let d3 = f32::from_le_bytes(a_le_bytes[off + 12..off + 16].try_into().unwrap()) - b[i + 3];
        acc0 += d0 * d0;
        acc1 += d1 * d1;
        acc2 += d2 * d2;
        acc3 += d3 * d3;
        i += 4;
    }
    let mut acc = (acc0 + acc1) + (acc2 + acc3);
    while i < len {
        let off = i * 4;
        let av = f32::from_le_bytes(a_le_bytes[off..off + 4].try_into().unwrap());
        let d = av - b[i];
        acc += d * d;
        i += 1;
    }
    acc
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn l2_squared_f32_avx2(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let len = a.len();
    let mut i = 0;
    let mut sum = _mm256_setzero_ps();
    while i + 8 <= len {
        let va = _mm256_loadu_ps(a.as_ptr().add(i));
        let vb = _mm256_loadu_ps(b.as_ptr().add(i));
        let diff = _mm256_sub_ps(va, vb);
        sum = _mm256_fmadd_ps(diff, diff, sum);
        i += 8;
    }
    let mut lanes = [0.0f32; 8];
    _mm256_storeu_ps(lanes.as_mut_ptr(), sum);
    let mut acc = lanes.iter().sum::<f32>();
    while i < len {
        let d = a[i] - b[i];
        acc += d * d;
        i += 1;
    }
    acc
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn l2_squared_f32_le_bytes_avx2(a_le_bytes: &[u8], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let len = b.len();
    let mut i = 0;
    let mut sum = _mm256_setzero_ps();
    while i + 8 <= len {
        let va = _mm256_loadu_ps(a_le_bytes.as_ptr().add(i * 4) as *const f32);
        let vb = _mm256_loadu_ps(b.as_ptr().add(i));
        let diff = _mm256_sub_ps(va, vb);
        sum = _mm256_fmadd_ps(diff, diff, sum);
        i += 8;
    }
    let mut lanes = [0.0f32; 8];
    _mm256_storeu_ps(lanes.as_mut_ptr(), sum);
    let mut acc = lanes.iter().sum::<f32>();
    while i < len {
        let off = i * 4;
        let av = f32::from_le_bytes(a_le_bytes[off..off + 4].try_into().unwrap());
        let d = av - b[i];
        acc += d * d;
        i += 1;
    }
    acc
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn l2_squared_f32_neon(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    let len = a.len();
    let mut i = 0usize;
    let mut sum = vdupq_n_f32(0.0);
    while i + 4 <= len {
        let va = vld1q_f32(a.as_ptr().add(i));
        let vb = vld1q_f32(b.as_ptr().add(i));
        let diff = vsubq_f32(va, vb);
        sum = vfmaq_f32(sum, diff, diff);
        i += 4;
    }
    let mut acc = vaddvq_f32(sum);
    while i < len {
        let d = a[i] - b[i];
        acc += d * d;
        i += 1;
    }
    acc
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn l2_squared_f32_le_bytes_neon(a_le_bytes: &[u8], b: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    let len = b.len();
    let mut i = 0usize;
    let mut sum = vdupq_n_f32(0.0);
    while i + 4 <= len {
        let mut tmp = [0.0f32; 4];
        for lane in 0..4 {
            let off = (i + lane) * 4;
            tmp[lane] = f32::from_le_bytes([
                a_le_bytes[off],
                a_le_bytes[off + 1],
                a_le_bytes[off + 2],
                a_le_bytes[off + 3],
            ]);
        }
        let va = vld1q_f32(tmp.as_ptr());
        let vb = vld1q_f32(b.as_ptr().add(i));
        let diff = vsubq_f32(va, vb);
        sum = vfmaq_f32(sum, diff, diff);
        i += 4;
    }
    let mut acc = vaddvq_f32(sum);
    while i < len {
        let off = i * 4;
        let av = f32::from_le_bytes(a_le_bytes[off..off + 4].try_into().unwrap());
        let d = av - b[i];
        acc += d * d;
        i += 1;
    }
    acc
}

/// Cosine distance (`1.0 - cos_sim`, clamped to `[0.0, 2.0]`) matching
/// `sqlite-vec`'s `vec_distance_cosine` + `vector_arm.rs::cosine_similarity_from_distance`
/// zero-norm behavior.
///
/// Returns `None` if either vector has zero norm, is empty, or contains any
/// non-finite component.
///
/// # Panics
///
/// Panics if `b.len() * 4` overflows `usize` or if `a_le_bytes.len() != b.len() * 4`.
pub fn cosine_distance_f32_le_bytes(a_le_bytes: &[u8], b: &[f32]) -> Option<f64> {
    let expected_bytes =
        b.len().checked_mul(4).expect("cosine_distance_f32_le_bytes: dim * 4 overflow");
    assert_eq!(
        a_le_bytes.len(),
        expected_bytes,
        "cosine_distance_f32_le_bytes: byte len {} != expected {expected_bytes}",
        a_le_bytes.len()
    );
    let mut dot = 0.0f64;
    let mut norm_a = 0.0f64;
    let mut norm_b = 0.0f64;
    for (chunk, &bv) in a_le_bytes.chunks_exact(4).zip(b.iter()) {
        let av = f32::from_le_bytes(chunk.try_into().unwrap()) as f64;
        let bvd = bv as f64;
        if !av.is_finite() || !bvd.is_finite() {
            return None;
        }
        dot += av * bvd;
        norm_a += av * av;
        norm_b += bvd * bvd;
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom <= 0.0 || !denom.is_finite() {
        return None;
    }
    let cos_sim = (dot / denom).clamp(-1.0, 1.0);
    let dist = (1.0 - cos_sim).clamp(0.0, 2.0);
    if dist.is_finite() {
        Some(if dist == 0.0 { 0.0 } else { dist })
    } else {
        None
    }
}
