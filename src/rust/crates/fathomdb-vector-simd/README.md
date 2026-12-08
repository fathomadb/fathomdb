# `fathomdb-vector-simd`

Pure-Rust, zero-dependency vector quantization and distance kernels used by FathomDB's Path A packed-`BLOB` vector storage layer.

## Capabilities

- **1-bit binary sign quantization:** `quantize_binary_f32` and `quantize_binary_centered_f32` (LSB-first per byte, matching `v > 0.0`).
- **8-bit scalar quantization (SQ8):** `quantize_sq8` (`[min_f32_le, scale_f32_le, q0..q_{dim-1}]` with `f64` span scaling) and `l2_distance_sq8_blob`.
- **Hamming distance:** `hamming_distance` with runtime `AVX2` (`x86_64`) and `NEON` (`aarch64`) dispatch plus `hamming_distance_portable`.
- **Exact `f32` L2 & cosine distance:** `l2_distance_f32`, `l2_distance_f32_le_bytes`, `l2_squared_f32_portable`, `l2_distance_f32_portable`, and `cosine_distance_f32_le_bytes` with runtime `AVX2+FMA` (`x86_64`) / `NEON` (`aarch64`) dispatch and `f64` overflow fallbacks.

## Safety & Invariants

All public entrypoints validate slice lengths (and finiteness where required) before invoking any architecture-specific `unsafe` intrinsics, so safe Rust callers cannot trigger out-of-bounds memory access even in release builds.

## License

MIT — see [LICENSE](LICENSE).
