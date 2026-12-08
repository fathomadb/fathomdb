//! Unit, boundary, panic, and property-based tests for `fathomdb-vector-simd`.
//!
//! Directly compares hardware SIMD paths (AVX2/FMA on x86_64, NEON on aarch64)
//! against portable scalar implementations and independent `f64` reference
//! oracles across dimensions `0..=2048` (including non-multiple-of-8/16/32
//! tails and finite extremes).

use fathomdb_vector_simd::{
    cosine_distance_f32_le_bytes, hamming_distance, hamming_distance_portable, l2_distance_f32,
    l2_distance_f32_le_bytes, l2_distance_f32_portable, l2_distance_sq8_blob,
    l2_squared_f32_portable, quantize_binary_centered_f32, quantize_binary_f32, quantize_sq8,
};
use proptest::prelude::*;

fn vec_to_le_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn l2_f64_oracle(a: &[f32], b: &[f32]) -> f64 {
    let mut acc = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let d = (x as f64) - (y as f64);
        acc += d * d;
    }
    acc.sqrt()
}

fn cosine_f64_oracle(a: &[f32], b: &[f32]) -> Option<f64> {
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let xd = x as f64;
        let yd = y as f64;
        dot += xd * yd;
        na += xd * xd;
        nb += yd * yd;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= 0.0 || !denom.is_finite() {
        return None;
    }
    let sim = (dot / denom).clamp(-1.0, 1.0);
    let dist = (1.0 - sim).clamp(0.0, 2.0);
    Some(if dist == 0.0 { 0.0 } else { dist })
}

fn sq8_l2_f64_oracle(sq8_blob: &[u8], query: &[f32]) -> Option<f64> {
    if sq8_blob.len() != 8 + query.len() {
        return None;
    }
    let min_v = f32::from_le_bytes(sq8_blob[0..4].try_into().ok()?);
    let scale = f32::from_le_bytes(sq8_blob[4..8].try_into().ok()?);
    if !min_v.is_finite() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let mut acc = 0.0f64;
    for (&code, &q) in sq8_blob[8..].iter().zip(query.iter()) {
        if !q.is_finite() {
            return None;
        }
        let dequant = (min_v as f64) + (code as f64) * (scale as f64);
        let d = dequant - (q as f64);
        acc += d * d;
    }
    Some(acc.sqrt())
}

struct SplitMix64(u64);
impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_f32(&mut self, scale: f32) -> f32 {
        let u = (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32;
        (u * 2.0 - 1.0) * scale
    }

    fn next_vec(&mut self, dim: usize, scale: f32) -> Vec<f32> {
        (0..dim).map(|_| self.next_f32(scale)).collect()
    }
}

#[test]
fn binary_quantize_sign_and_trailing_bits() {
    // 10 elements -> 2 bytes, trailing 6 bits of byte 1 must stay 0.
    let v = [1.0f32, 0.0, -0.0, -1.0, 0.0001, -0.0001, 2.5, -2.5, 0.1, 0.0];
    let mut out = vec![0xffu8; 2];
    quantize_binary_f32(&v, &mut out);
    // Positive indices: 0, 4, 6 -> byte 0 = 0b0101_0001 = 0x51; index 8 -> byte 1 = 0x01.
    assert_eq!(out, vec![0b0101_0001, 0b0000_0001]);

    let mean = [0.5f32; 10];
    let mut centered = vec![0xffu8; 2];
    quantize_binary_centered_f32(&v, &mean, &mut centered);
    // v - 0.5 > 0 at indices 0 (0.5) and 6 (2.0) only.
    assert_eq!(centered, vec![0b0100_0001, 0b0000_0000]);
}

#[test]
fn empty_and_odd_dims_exact_parity() {
    let empty_f32: [f32; 0] = [];
    let mut empty_bin: [u8; 0] = [];
    quantize_binary_f32(&empty_f32, &mut empty_bin);
    quantize_binary_centered_f32(&empty_f32, &empty_f32, &mut empty_bin);
    assert_eq!(hamming_distance(&empty_bin, &empty_bin), 0);
    assert_eq!(hamming_distance_portable(&empty_bin, &empty_bin), 0);
    assert_eq!(l2_squared_f32_portable(&empty_f32, &empty_f32), 0.0);
    assert_eq!(l2_distance_f32_portable(&empty_f32, &empty_f32), 0.0);
    assert_eq!(l2_distance_f32(&empty_f32, &empty_f32), 0.0);
    assert_eq!(l2_distance_f32_le_bytes(&empty_bin, &empty_f32), 0.0);
    assert_eq!(cosine_distance_f32_le_bytes(&empty_bin, &empty_f32), None);

    let mut sq8_empty = Vec::new();
    quantize_sq8(&empty_f32, &mut sq8_empty);
    assert_eq!(sq8_empty.len(), 8);
    assert_eq!(l2_distance_sq8_blob(&sq8_empty, &empty_f32), Some(0.0));

    for dim in [1usize, 3, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 255, 384, 768, 1536, 2048] {
        let mut rng = SplitMix64((dim as u64).wrapping_mul(0x9e37_79b9) ^ 0x55aa);
        let a = rng.next_vec(dim, 1.0);
        let b = rng.next_vec(dim, 1.0);
        let a_bytes = vec_to_le_bytes(&a);
        let mut ab = vec![0u8; dim.div_ceil(8)];
        let mut bb = vec![0u8; dim.div_ceil(8)];
        quantize_binary_f32(&a, &mut ab);
        quantize_binary_f32(&b, &mut bb);

        assert_eq!(hamming_distance(&ab, &bb), hamming_distance_portable(&ab, &bb), "dim={dim}");

        let oracle_l2 = l2_f64_oracle(&a, &b);
        let portable_l2 = l2_distance_f32_portable(&a, &b);
        let simd_l2 = l2_distance_f32(&a, &b);
        let bytes_l2 = l2_distance_f32_le_bytes(&a_bytes, &b);
        let tol = (oracle_l2 * 1e-5).max(1e-5);
        assert!(((portable_l2 as f64) - oracle_l2).abs() <= tol, "portable dim={dim}");
        assert!(((simd_l2 as f64) - oracle_l2).abs() <= tol, "simd dim={dim}");
        assert!(((bytes_l2 as f64) - oracle_l2).abs() <= tol, "bytes dim={dim}");
        assert!(((simd_l2 - portable_l2) as f64).abs() <= tol, "simd vs portable dim={dim}");
        assert!(((bytes_l2 - portable_l2) as f64).abs() <= tol, "bytes vs portable dim={dim}");

        let cos = cosine_distance_f32_le_bytes(&a_bytes, &b);
        let oracle_cos = cosine_f64_oracle(&a, &b);
        match (cos, oracle_cos) {
            (Some(c), Some(oc)) => {
                assert!((c - oc).abs() <= 1e-12, "cosine dim={dim}: {c} vs {oc}");
                assert!((0.0..=2.0).contains(&c));
            }
            (None, None) => {}
            other => panic!("cosine Option mismatch dim={dim}: {other:?}"),
        }
    }
}

#[test]
fn extremes_constant_zero_norm_and_corrupt_sq8_blobs() {
    // Finite extreme vectors exercise f64 overflow fallback in L2 and SQ8.
    let extreme = [2.0e38_f32, -2.0e38_f32, 0.0, 1.0e38, -1.0e38, 0.0, 0.0, 0.0];
    let mut sq8 = Vec::new();
    quantize_sq8(&extreme, &mut sq8);
    let sq8_d = l2_distance_sq8_blob(&sq8, &extreme).expect("finite extreme sq8");
    assert!(sq8_d.is_finite());

    let mid = [1.0e20_f32; 16];
    let neg_mid = [-1.0e20_f32; 16];
    let expected = l2_f64_oracle(&mid, &neg_mid) as f32;
    let simd = l2_distance_f32(&mid, &neg_mid);
    let bytes = l2_distance_f32_le_bytes(&vec_to_le_bytes(&mid), &neg_mid);
    let portable = l2_distance_f32_portable(&mid, &neg_mid);
    assert!(simd.is_finite() && bytes.is_finite() && portable.is_finite());
    assert!((simd - expected).abs() / expected < 1e-5);
    assert!((bytes - expected).abs() / expected < 1e-5);
    assert!((portable - expected).abs() / expected < 1e-5);

    // Constant vector (span == 0) must still yield positive finite scale and ~0 self-distance.
    let constant = [42.25f32; 17];
    quantize_sq8(&constant, &mut sq8);
    let d_const = l2_distance_sq8_blob(&sq8, &constant).expect("constant vector sq8");
    assert!(d_const < 1e-4, "constant self-distance {d_const}");

    // Zero-norm and non-finite inputs -> None for cosine.
    let zeros = vec![0.0f32; 16];
    let ones = vec![1.0f32; 16];
    assert_eq!(cosine_distance_f32_le_bytes(&vec_to_le_bytes(&zeros), &ones), None);
    assert_eq!(cosine_distance_f32_le_bytes(&vec_to_le_bytes(&ones), &zeros), None);
    let mut with_nan = ones.clone();
    with_nan[3] = f32::NAN;
    assert_eq!(cosine_distance_f32_le_bytes(&vec_to_le_bytes(&with_nan), &ones), None);
    assert_eq!(cosine_distance_f32_le_bytes(&vec_to_le_bytes(&ones), &with_nan), None);

    // Corrupt SQ8 blobs or non-finite query -> None.
    assert_eq!(l2_distance_sq8_blob(&sq8[..sq8.len() - 1], &constant), None);
    assert_eq!(l2_distance_sq8_blob(&sq8, &with_nan[..16]), None);
    let mut non_finite_q = constant.to_vec();
    non_finite_q[5] = f32::NAN;
    assert_eq!(l2_distance_sq8_blob(&sq8, &non_finite_q), None);
    non_finite_q[5] = f32::INFINITY;
    assert_eq!(l2_distance_sq8_blob(&sq8, &non_finite_q), None);

    let mut bad_scale = sq8.clone();
    bad_scale[4..8].copy_from_slice(&0.0f32.to_le_bytes());
    assert_eq!(l2_distance_sq8_blob(&bad_scale, &constant), None);
    bad_scale[4..8].copy_from_slice(&(-1.0f32).to_le_bytes());
    assert_eq!(l2_distance_sq8_blob(&bad_scale, &constant), None);
    bad_scale[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(l2_distance_sq8_blob(&bad_scale, &constant), None);
    let mut bad_min = sq8.clone();
    bad_min[0..4].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert_eq!(l2_distance_sq8_blob(&bad_min, &constant), None);
}

#[test]
#[should_panic(expected = "non-finite")]
fn quantize_sq8_panics_on_nan() {
    let mut out = Vec::new();
    quantize_sq8(&[1.0, f32::NAN, -1.0], &mut out);
}

#[test]
#[should_panic(expected = "non-finite")]
fn quantize_sq8_panics_on_inf() {
    let mut out = Vec::new();
    quantize_sq8(&[1.0, f32::NEG_INFINITY, -1.0], &mut out);
}

#[test]
#[should_panic(expected = "quantize_binary_f32")]
fn quantize_binary_panics_on_bad_out_len() {
    let mut out = [0u8; 1];
    quantize_binary_f32(&[1.0f32; 9], &mut out);
}

#[test]
#[should_panic(expected = "quantize_binary_centered_f32")]
fn quantize_binary_centered_panics_on_mean_len_mismatch() {
    let mut out = [0u8; 1];
    quantize_binary_centered_f32(&[1.0f32; 8], &[0.0f32; 7], &mut out);
}

#[test]
#[should_panic(expected = "hamming_distance")]
fn hamming_distance_panics_on_len_mismatch() {
    let _ = hamming_distance(&[0u8; 32], &[0u8; 31]);
}

#[test]
#[should_panic(expected = "l2_distance_f32")]
fn l2_distance_panics_on_len_mismatch() {
    let _ = l2_distance_f32(&[0.0f32; 8], &[0.0f32; 7]);
}

#[test]
#[should_panic(expected = "l2_distance_f32_le_bytes")]
fn l2_distance_le_bytes_panics_on_len_mismatch() {
    let _ = l2_distance_f32_le_bytes(&[0u8; 31], &[0.0f32; 8]);
}

#[test]
#[should_panic(expected = "cosine_distance_f32_le_bytes")]
fn cosine_distance_le_bytes_panics_on_len_mismatch() {
    let _ = cosine_distance_f32_le_bytes(&[0u8; 31], &[0.0f32; 8]);
}

#[test]
fn unaligned_byte_slice_offsets_match_aligned_and_oracles() {
    let mut rng = SplitMix64(0x1357_2468_9abc_def0);
    for dim in [1usize, 3, 7, 8, 15, 16, 31, 32, 33, 63, 64, 384] {
        let a = rng.next_vec(dim, 10.0);
        let b = rng.next_vec(dim, 10.0);
        let a_bytes = vec_to_le_bytes(&a);
        let bin_len = dim.div_ceil(8);
        let mut ab = vec![0u8; bin_len];
        let mut bb = vec![0u8; bin_len];
        quantize_binary_f32(&a, &mut ab);
        quantize_binary_f32(&b, &mut bb);
        let mut sq8 = Vec::new();
        quantize_sq8(&a, &mut sq8);

        let expected_hamming = hamming_distance_portable(&ab, &bb);
        let expected_l2 = l2_distance_f32(&a, &b);
        let expected_cos = cosine_distance_f32_le_bytes(&a_bytes, &b);
        let expected_sq8 = l2_distance_sq8_blob(&sq8, &b);

        for offset in 1usize..=7usize {
            let mut pad_ab = vec![0xaau8; offset + bin_len + 3];
            pad_ab[offset..offset + bin_len].copy_from_slice(&ab);
            let mut pad_bb = vec![0x55u8; offset + bin_len + 3];
            pad_bb[offset..offset + bin_len].copy_from_slice(&bb);
            assert_eq!(
                hamming_distance(
                    &pad_ab[offset..offset + bin_len],
                    &pad_bb[offset..offset + bin_len]
                ),
                expected_hamming,
                "unaligned hamming mismatch at dim={dim}, offset={offset}"
            );

            let mut pad_f32 = vec![0x77u8; offset + a_bytes.len() + 3];
            pad_f32[offset..offset + a_bytes.len()].copy_from_slice(&a_bytes);
            let unaligned_f32 = &pad_f32[offset..offset + a_bytes.len()];
            let got_l2 = l2_distance_f32_le_bytes(unaligned_f32, &b);
            assert!(
                (got_l2 - expected_l2).abs() <= 1e-5,
                "unaligned l2 mismatch at dim={dim}, offset={offset}: {got_l2} vs {expected_l2}"
            );
            let got_cos = cosine_distance_f32_le_bytes(unaligned_f32, &b);
            match (got_cos, expected_cos) {
                (Some(g), Some(e)) => assert!(
                    (g - e).abs() <= 1e-12,
                    "unaligned cosine mismatch at dim={dim}, offset={offset}: {g} vs {e}"
                ),
                (None, None) => {}
                other => panic!(
                    "unaligned cosine Option mismatch at dim={dim}, offset={offset}: {other:?}"
                ),
            }

            let mut pad_sq8 = vec![0x33u8; offset + sq8.len() + 3];
            pad_sq8[offset..offset + sq8.len()].copy_from_slice(&sq8);
            let got_sq8 = l2_distance_sq8_blob(&pad_sq8[offset..offset + sq8.len()], &b);
            match (got_sq8, expected_sq8) {
                (Some(g), Some(e)) => assert!(
                    (g - e).abs() <= 1e-5,
                    "unaligned sq8 mismatch at dim={dim}, offset={offset}: {g} vs {e}"
                ),
                (None, None) => {}
                other => {
                    panic!("unaligned sq8 Option mismatch at dim={dim}, offset={offset}: {other:?}")
                }
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn prop_simd_matches_portable_and_f64_oracles(
        dim in 1usize..=2048usize,
        seed in any::<u64>(),
        scale_exp in -4i32..=4i32,
    ) {
        let scale = 10.0f32.powi(scale_exp);
        let mut rng = SplitMix64(seed ^ 0xa5a5_5a5a);
        let a = rng.next_vec(dim, scale);
        let b = rng.next_vec(dim, scale);
        let mean = rng.next_vec(dim, scale * 0.25);
        let a_bytes = vec_to_le_bytes(&a);

        // 1-bit quantization + SIMD Hamming vs portable
        let bin_len = dim.div_ceil(8);
        let mut ab = vec![0xffu8; bin_len];
        let mut bb = vec![0xffu8; bin_len];
        quantize_binary_centered_f32(&a, &mean, &mut ab);
        quantize_binary_centered_f32(&b, &mean, &mut bb);
        let rem = dim & 7;
        if rem != 0 {
            prop_assert_eq!(ab[bin_len - 1] >> rem, 0);
            prop_assert_eq!(bb[bin_len - 1] >> rem, 0);
        }
        prop_assert_eq!(hamming_distance(&ab, &bb), hamming_distance_portable(&ab, &bb));

        // SIMD L2 (slice & raw LE bytes) vs portable L2 vs independent f64 oracle
        let oracle_l2 = l2_f64_oracle(&a, &b);
        let portable_l2 = l2_distance_f32_portable(&a, &b);
        let simd_l2 = l2_distance_f32(&a, &b);
        let bytes_l2 = l2_distance_f32_le_bytes(&a_bytes, &b);
        let l2_tol = (oracle_l2 * 1e-4).max(1e-4);
        prop_assert!(((portable_l2 as f64) - oracle_l2).abs() <= l2_tol);
        prop_assert!(((simd_l2 as f64) - oracle_l2).abs() <= l2_tol);
        prop_assert!(((bytes_l2 as f64) - oracle_l2).abs() <= l2_tol);
        prop_assert!(((simd_l2 - portable_l2) as f64).abs() <= l2_tol);
        prop_assert!(((bytes_l2 - portable_l2) as f64).abs() <= l2_tol);

        // SQ8 quantization + L2 vs independent f64 oracle
        let mut sq8 = Vec::new();
        quantize_sq8(&a, &mut sq8);
        prop_assert_eq!(sq8.len(), 8 + dim);
        let sq8_d = l2_distance_sq8_blob(&sq8, &b).expect("valid sq8 distance");
        let sq8_oracle = sq8_l2_f64_oracle(&sq8, &b).expect("valid sq8 oracle");
        let sq8_tol = (sq8_oracle * 1e-4).max(1e-4);
        prop_assert!(((sq8_d as f64) - sq8_oracle).abs() <= sq8_tol);

        // Cosine vs independent f64 oracle
        let cos = cosine_distance_f32_le_bytes(&a_bytes, &b);
        let cos_oracle = cosine_f64_oracle(&a, &b);
        match (cos, cos_oracle) {
            (Some(c), Some(co)) => {
                prop_assert!((c - co).abs() <= 1e-11);
                prop_assert!((0.0..=2.0).contains(&c));
            }
            (None, None) => {}
            other => prop_assert!(false, "cosine Option mismatch: {:?}", other),
        }
    }
}
