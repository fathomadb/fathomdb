//! Slice 60 — Harvested `sqlite-vec` / SQLite `vec1` and Path A Vector V&V Suite.
//!
//! Exercises the real `fathomdb_engine::Engine` Schema 41 Path A storage engine
//! (`_fathomdb_vector_{chunks,chunk_sq8,chunk_attrs,row_loc,f32}`) and
//! `fathomdb_vector_simd` across:
//! - Harvested `sqlite-vec` (`test-unit.c`, `legacy-v0.1.6`, `test-insert-delete.py`,
//!   `test-metadata.py`, `test-knn-distance-constraints.py`, `test-rescore*.py`)
//! - Harvested SQLite `vec1` (`vec1flat`, `vec1binary`, `vec1nan`, `vec1round`,
//!   `vec1delete`, `vec1update`, `vec1rollback`, `vec1corrupt`, `vec1intck`,
//!   `vec1overflow`, `vec1rebuild`)
//! - Path A invariants: `> 8` dynamic `Filterable` attributes, `> 64 KiB` attribute
//!   values, scopes, lifecycle, validity window, expired `edge_fact`, `k = 0`, 1%
//!   selectivity, `PRAGMA secure_delete = ON` slot zeroing, `compact_dead_chunks`,
//!   `MEAN_VEC_PIN_THRESHOLD = 256` pinning, and `Bin1F32` vs `Bin1Sq8F32` equivalence.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    Engine, EngineConfig, EngineError, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec,
    PropertyComparisonOp, PropertyEntityClass, PropertyMap, PropertyPredicate, PropertyValue,
    ReadView, ScopePolicy, SearchFilter, SourceId, TestEmbedderChoice, MEAN_VEC_PIN_THRESHOLD,
};
use fathomdb_vector_simd::{
    cosine_distance_f32_le_bytes, hamming_distance, hamming_distance_portable, l2_distance_f32,
    l2_distance_f32_le_bytes, l2_distance_f32_portable, l2_distance_sq8_blob,
    l2_squared_f32_portable, quantize_binary_centered_f32, quantize_binary_f32, quantize_sq8,
};
use proptest::prelude::*;
use rusqlite::Connection;
use tempfile::TempDir;

const BGE_NAME: &str = "fathomdb-bge-small-en-v1.5";
const BGE_REV: &str = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_unit_normal(&mut self) -> f32 {
        let u1 = ((self.next_u64() >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
        let u2 = (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        ((-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()) as f32
    }

    fn next_unit_vec(&mut self, dim: usize) -> Vec<f32> {
        let mut v: Vec<f32> = (0..dim).map(|_| self.next_unit_normal()).collect();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-8);
        for x in &mut v {
            *x /= norm;
        }
        v
    }
}

fn vec_to_le_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn l2_f64_oracle(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| {
            let d = (x as f64) - (y as f64);
            d * d
        })
        .sum::<f64>()
        .sqrt()
}

fn cosine_f64_oracle(a: &[f32], b: &[f32]) -> Option<f64> {
    assert_eq!(a.len(), b.len());
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = x as f64;
        let yf = y as f64;
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 || !denom.is_finite() {
        return None;
    }
    Some(1.0 - (dot / denom))
}

/// Deterministic lookup-backed embedder for exact vector V&V against real `Engine`.
#[derive(Clone, Debug)]
struct MapEmbedder {
    identity: EmbedderIdentity,
    vectors: Arc<Mutex<HashMap<String, Vec<f32>>>>,
    fallback_dim: usize,
}

impl MapEmbedder {
    fn new(name: &str, rev: &str, dim: u32) -> Self {
        Self {
            identity: EmbedderIdentity::new(name, rev, dim),
            vectors: Arc::new(Mutex::new(HashMap::new())),
            fallback_dim: dim as usize,
        }
    }

    fn insert(&self, text: impl Into<String>, vec: Vec<f32>) {
        self.vectors.lock().expect("lock vectors").insert(text.into(), vec);
    }
}

impl Embedder for MapEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        self.identity.clone()
    }

    fn embed(&self, input: &str) -> Result<Vector, EmbedderError> {
        if let Some(v) = self.vectors.lock().expect("lock vectors").get(input) {
            return Ok(v.clone());
        }
        // Deterministic non-zero fallback vector for any unmapped token.
        let mut v = vec![0.0f32; self.fallback_dim];
        for (i, slot) in v.iter_mut().enumerate() {
            *slot = if i == 0 { 1.0 } else { 0.0 };
        }
        Ok(v)
    }
}

fn open_engine_with_embedder(
    path: &Path,
    embedder: Arc<MapEmbedder>,
    scope: ScopePolicy,
) -> Engine {
    Engine::open_with_test_choice_and_config_for_test(
        path,
        TestEmbedderChoice::Caller(embedder),
        EngineConfig::default().with_scope_policy(scope),
    )
    .expect("open test engine")
    .engine
}

#[allow(clippy::too_many_arguments)]
fn make_node(
    kind: &str,
    logical_id: &str,
    body: &str,
    source: &str,
    state: InitialState,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
    properties: Option<PropertyMap>,
) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: SourceId::new(source).expect("valid source_id"),
        logical_id: Some(logical_id.to_string()),
        state,
        reason: None,
        valid_from,
        valid_until,
        properties,
    }
}

fn vector_only_search(
    engine: &Engine,
    query: &str,
    filter: Option<SearchFilter>,
    view: &ReadView,
    pool_n: usize,
    limit: usize,
) -> Result<Vec<String>, EngineError> {
    let res = engine.search_reranked_view_with_limit(
        query, filter, 0, false, 1.0, pool_n, false, view, limit,
    )?;
    Ok(res.results.into_iter().map(|h| h.id.value).collect())
}

// ============================================================================
// 1. Harvested `sqlite-vec` `test-unit.c` + SIMD vs Portable vs `f64` Oracle
// ============================================================================

#[test]
fn harvested_sqlite_vec_unit_c_simd_portable_and_f64_oracle() {
    // Harvested sqlite-vec test-unit.c L2 & cosine cases.
    let l2_cases: &[(&[f32], &[f32], f64)] = &[
        (&[1.0, 2.0, 3.0, 4.0], &[1.0, 2.0, 3.0, 4.0], 0.0),
        (&[0.0, 0.0, 0.0, 0.0], &[3.0, 4.0, 0.0, 0.0], 5.0),
        (&[1.0, 0.0, 0.0, 0.0], &[0.0, 1.0, 0.0, 0.0], std::f64::consts::SQRT_2),
        (&[-1.5, 2.5, -3.5, 4.5], &[1.5, -2.5, 3.5, -4.5], 12.806_248_474_865_697),
    ];
    for &(a, b, expected) in l2_cases {
        let simd = l2_distance_f32(a, b) as f64;
        let port = l2_distance_f32_portable(a, b) as f64;
        let le = l2_distance_f32_le_bytes(&vec_to_le_bytes(a), b) as f64;
        let sq = (l2_squared_f32_portable(a, b) as f64).sqrt();
        let oracle = l2_f64_oracle(a, b);
        assert!((simd - expected).abs() < 1e-4, "simd={simd} expected={expected}");
        assert!((port - expected).abs() < 1e-4, "port={port} expected={expected}");
        assert!((le - expected).abs() < 1e-4, "le={le} expected={expected}");
        assert!((sq - expected).abs() < 1e-4, "sq={sq} expected={expected}");
        assert!((oracle - expected).abs() < 1e-6);
    }

    // Cosine cases including orthogonal, opposite, identical, and zero-norm.
    let cos_cases: &[(&[f32], &[f32], f64)] = &[
        (&[1.0, 0.0, 0.0, 0.0], &[1.0, 0.0, 0.0, 0.0], 0.0),
        (&[1.0, 0.0, 0.0, 0.0], &[0.0, 1.0, 0.0, 0.0], 1.0),
        (&[1.0, 0.0, 0.0, 0.0], &[-1.0, 0.0, 0.0, 0.0], 2.0),
    ];
    for &(a, b, expected) in cos_cases {
        let got = cosine_distance_f32_le_bytes(&vec_to_le_bytes(a), b).expect("finite cosine");
        assert!((got - expected).abs() < 1e-6, "got={got} expected={expected}");
    }
    assert_eq!(cosine_distance_f32_le_bytes(&vec_to_le_bytes(&[0.0; 16]), &[1.0; 16]), None);
    assert_eq!(cosine_distance_f32_le_bytes(&vec_to_le_bytes(&[1.0; 16]), &[0.0; 16]), None);

    // Harvested sqlite-vec test-unit.c Hamming cases (including 32B/128B AVX2 and non-32B tails).
    let hamming_cases: Vec<(Vec<u8>, Vec<u8>, u32)> = vec![
        (vec![0xff; 32], vec![0x00; 32], 256),
        ((0..128).map(|i| if i % 2 == 0 { 0xff } else { 0x00 }).collect(), vec![0x00; 128], 512),
        (vec![0xaa; 33], vec![0x55; 33], 33 * 8),
        (vec![0xf0; 48], vec![0x0f; 48], 48 * 8),
        (vec![0x01; 7], vec![0x00; 7], 7),
    ];
    for (a, b, expected) in &hamming_cases {
        assert_eq!(hamming_distance(a, b), *expected);
        assert_eq!(hamming_distance_portable(a, b), *expected);
    }

    // Harvested sqlite-vec test-unit.c bit quantization (strict `v > 0.0`, LSB-first, zeroed tail).
    let mut q_pos = [0u8; 1];
    quantize_binary_f32(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0], &mut q_pos);
    assert_eq!(q_pos, [0xff]);

    let mut q_neg = [0xffu8; 1];
    quantize_binary_f32(&[-1.0, -2.0, -3.0, -4.0, -5.0, -6.0, -7.0, -8.0], &mut q_neg);
    assert_eq!(q_neg, [0x00]);

    // Zero and negative zero must map to bit 0; trailing bits beyond dim=5 must be 0.
    let mut q_odd = [0xffu8; 1];
    quantize_binary_f32(&[0.0, -0.0, 0.5, -0.5, 1.0], &mut q_odd);
    assert_eq!(q_odd, [0b0001_0100]);

    // Centered binary quantization matches uncentered on (v - m).
    let v = [0.6, 0.4, 0.5, 0.51, 0.49, 0.8, 0.1, 0.9, 0.2];
    let m = [0.5; 9];
    let diff: Vec<f32> = v.iter().zip(m.iter()).map(|(a, b)| a - b).collect();
    let mut c_out = [0u8; 2];
    let mut d_out = [0u8; 2];
    quantize_binary_centered_f32(&v, &m, &mut c_out);
    quantize_binary_f32(&diff, &mut d_out);
    assert_eq!(c_out, d_out);
    assert_eq!(c_out[1] & !0x01, 0, "unused high bits in final byte must be zero");

    // Odd dims and non-32-byte SIMD tail parity against f64 oracle.
    for dim in [1usize, 3, 7, 9, 15, 17, 31, 33, 63, 65, 100, 127, 255, 256, 384, 385, 513, 768] {
        let mut rng = SplitMix64((dim as u64).wrapping_mul(0x9e37_79b9) ^ 0x55aa);
        let a = rng.next_unit_vec(dim);
        let b = rng.next_unit_vec(dim);

        let bin_len = dim.div_ceil(8);
        let mut ab = vec![0xffu8; bin_len];
        let mut bb = vec![0xffu8; bin_len];
        quantize_binary_f32(&a, &mut ab);
        quantize_binary_f32(&b, &mut bb);
        if dim % 8 != 0 {
            let valid_mask = (1u8 << (dim % 8)) - 1;
            assert_eq!(ab[bin_len - 1] & !valid_mask, 0, "dim={dim} trailing bits");
            assert_eq!(bb[bin_len - 1] & !valid_mask, 0, "dim={dim} trailing bits");
        }
        assert_eq!(hamming_distance(&ab, &bb), hamming_distance_portable(&ab, &bb), "dim={dim}");

        let l2_s = l2_distance_f32(&a, &b) as f64;
        let l2_p = l2_distance_f32_portable(&a, &b) as f64;
        let l2_b = l2_distance_f32_le_bytes(&vec_to_le_bytes(&a), &b) as f64;
        let l2_o = l2_f64_oracle(&a, &b);
        assert!((l2_s - l2_o).abs() < 1e-4, "dim={dim} simd={l2_s} oracle={l2_o}");
        assert!((l2_p - l2_o).abs() < 1e-4, "dim={dim} port={l2_p} oracle={l2_o}");
        assert!((l2_b - l2_o).abs() < 1e-4, "dim={dim} le={l2_b} oracle={l2_o}");

        let cos_b = cosine_distance_f32_le_bytes(&vec_to_le_bytes(&a), &b).expect("cosine");
        let cos_o = cosine_f64_oracle(&a, &b).expect("oracle cosine");
        assert!((cos_b - cos_o).abs() < 1e-5, "dim={dim} cos={cos_b} oracle={cos_o}");
    }

    // SQ8 extreme finite values stay finite and malformed/non-finite inputs return None.
    let extreme = [2.0e38_f32, -2.0e38_f32, 0.0, 1.0e38, -1.0e38, 0.0, 0.0, 0.0];
    let mut sq8 = Vec::new();
    quantize_sq8(&extreme, &mut sq8);
    assert!(l2_distance_sq8_blob(&sq8, &extreme).expect("finite sq8").is_finite());
    assert_eq!(l2_distance_sq8_blob(&sq8[..5], &extreme), None);
    let mut bad_nan_hdr = sq8.clone();
    bad_nan_hdr[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(l2_distance_sq8_blob(&bad_nan_hdr, &extreme), None);
    let mut bad_zero_scale = sq8.clone();
    bad_zero_scale[4..8].copy_from_slice(&0.0f32.to_le_bytes());
    assert_eq!(l2_distance_sq8_blob(&bad_zero_scale, &extreme), None);
    let mut nan_query = extreme;
    nan_query[2] = f32::NAN;
    assert_eq!(l2_distance_sq8_blob(&sq8, &nan_query), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn harvested_simd_matches_portable_and_f64_oracle_proptest(
        dim in 1usize..=1024usize,
        seed in any::<u64>(),
    ) {
        let mut rng = SplitMix64(seed ^ 0x9999_1111);
        let a = rng.next_unit_vec(dim);
        let b = rng.next_unit_vec(dim);

        let bin_len = dim.div_ceil(8);
        let mut ab = vec![0u8; bin_len];
        let mut bb = vec![0u8; bin_len];
        quantize_binary_f32(&a, &mut ab);
        quantize_binary_f32(&b, &mut bb);

        prop_assert_eq!(hamming_distance(&ab, &bb), hamming_distance_portable(&ab, &bb));
        let a_bytes = vec_to_le_bytes(&a);
        let l2_s = l2_distance_f32(&a, &b) as f64;
        let l2_p = l2_distance_f32_portable(&a, &b) as f64;
        let l2_b = l2_distance_f32_le_bytes(&a_bytes, &b) as f64;
        let l2_o = l2_f64_oracle(&a, &b);
        prop_assert!((l2_s - l2_o).abs() < 1e-4);
        prop_assert!((l2_p - l2_o).abs() < 1e-4);
        prop_assert!((l2_b - l2_o).abs() < 1e-4);

        let cos_b = cosine_distance_f32_le_bytes(&a_bytes, &b).expect("unit vectors have finite cosine");
        let cos_o = cosine_f64_oracle(&a, &b).expect("unit vectors have finite oracle cosine");
        prop_assert!((cos_b - cos_o).abs() < 1e-5);
    }
}

// ============================================================================
// 2. Harvested `sqlite-vec` (`legacy-v0.1.6`, `test-insert-delete.py`,
//    `test-metadata.py`, `test-knn-distance-constraints.py`) via Real `Engine`
// ============================================================================

#[test]
fn harvested_sqlite_vec_legacy_insert_delete_metadata_and_constraints() {
    // 2a. legacy-v0.1.6 (4-d): rows [1..=20, 0, 0, 0], query [1, 0, 0, 0] -> top-5 = 1..=5
    {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("legacy_v016.sqlite");
        let emb = Arc::new(MapEmbedder::new("vv-legacy", "rev-1", 4));
        for i in 1..=20usize {
            emb.insert(format!("legacy_row_{i}"), vec![i as f32, 0.0, 0.0, 0.0]);
        }
        emb.insert("zyxlegacyprobe", vec![1.0, 0.0, 0.0, 0.0]);

        let engine = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
        engine.configure_vector_kind_for_test("doc").unwrap();
        let batch: Vec<PreparedWrite> = (1..=20usize)
            .map(|i| {
                make_node(
                    "doc",
                    &format!("row-{i}"),
                    &format!("legacy_row_{i}"),
                    &format!("src-{i}"),
                    InitialState::Active,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        engine.write(&batch).unwrap();
        engine.drain(5_000).unwrap();

        let hits = vector_only_search(&engine, "zyxlegacyprobe", None, &ReadView::default(), 64, 5)
            .unwrap();
        assert_eq!(hits, vec!["row-1", "row-2", "row-3", "row-4", "row-5"]);
        engine.close().unwrap();
    }

    // 2b. test-insert-delete.py: insert 3 orthogonal vectors, delete #2, query [0,1,0,0] -> {1, 3}
    {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("insert_delete.sqlite");
        let emb = Arc::new(MapEmbedder::new("vv-insdel", "rev-1", 4));
        emb.insert("insdel_1", vec![1.0, 0.0, 0.0, 0.0]);
        emb.insert("insdel_2", vec![0.0, 1.0, 0.0, 0.0]);
        emb.insert("insdel_3", vec![0.0, 0.0, 1.0, 0.0]);
        emb.insert("zyxinsdelprobe", vec![0.0, 1.0, 0.0, 0.0]);

        let engine = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
        engine.configure_vector_kind_for_test("doc").unwrap();
        engine
            .write(&[
                make_node(
                    "doc",
                    "id-1",
                    "insdel_1",
                    "src-1",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
                make_node(
                    "doc",
                    "id-2",
                    "insdel_2",
                    "src-2",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
                make_node(
                    "doc",
                    "id-3",
                    "insdel_3",
                    "src-3",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
            ])
            .unwrap();
        engine.drain(5_000).unwrap();
        assert_eq!(engine.vector_row_count_for_test().unwrap(), 3);

        engine.erase_source("src-2").unwrap();
        assert_eq!(engine.vector_row_count_for_test().unwrap(), 2);

        let hits =
            vector_only_search(&engine, "zyxinsdelprobe", None, &ReadView::default(), 16, 10)
                .unwrap();
        let hit_set: HashSet<String> = hits.into_iter().collect();
        assert_eq!(hit_set, HashSet::from(["id-1".to_string(), "id-3".to_string()]));
        engine.close().unwrap();
    }

    // 2c. test-metadata.py ([0.11]..[0.99], query [1.0], k=5 -> 9,8,7,6,5)
    //     + test-knn-distance-constraints.py (odd/even Filterable property pre-KNN filter)
    {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("meta_constraints.sqlite");
        let emb = Arc::new(MapEmbedder::new("vv-meta", "rev-1", 4));
        for i in 1..=9usize {
            let val = (i as f32) * 0.11;
            emb.insert(format!("meta_row_{i}"), vec![val, 0.0, 0.0, 0.0]);
        }
        emb.insert("zyxmetaone", vec![1.0, 0.0, 0.0, 0.0]);

        let engine = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
        engine.configure_vector_kind_for_test("doc").unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "parity".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                }],
                &[],
            )
            .unwrap();

        let batch: Vec<PreparedWrite> = (1..=9usize)
            .map(|i| {
                let parity = if i % 2 == 1 { "odd" } else { "even" };
                make_node(
                    "doc",
                    &format!("m-{i}"),
                    &format!("meta_row_{i}"),
                    &format!("src-m-{i}"),
                    InitialState::Active,
                    None,
                    None,
                    Some(PropertyMap::from([(
                        "parity".into(),
                        PropertyValue::String(parity.into()),
                    )])),
                )
            })
            .collect();
        engine.write(&batch).unwrap();
        engine.drain(5_000).unwrap();

        // Unfiltered k=5 -> 9, 8, 7, 6, 5
        let hits =
            vector_only_search(&engine, "zyxmetaone", None, &ReadView::default(), 32, 5).unwrap();
        assert_eq!(hits, vec!["m-9", "m-8", "m-7", "m-6", "m-5"]);

        // Pre-KNN filtered parity='odd', k=3 -> 9, 7, 5
        let mut odd_filter = SearchFilter::default();
        odd_filter.attributes.push(("parity".into(), "odd".into()));
        let odd_hits = vector_only_search(
            &engine,
            "zyxmetaone",
            Some(odd_filter),
            &ReadView::default(),
            32,
            3,
        )
        .unwrap();
        assert_eq!(odd_hits, vec!["m-9", "m-7", "m-5"]);
        engine.close().unwrap();
    }
}

// ============================================================================
// 3. Harvested SQLite `vec1` (`vec1round`, `vec1nan`, `vec1overflow`,
//    `vec1flat`, `vec1update`, `vec1delete`, `vec1rollback`) via Real `Engine`
// ============================================================================

#[test]
fn harvested_vec1_flat_round_update_delete_nan_overflow_and_rollback() {
    // 3a. vec1round (rowid 757 vector [78, 15, 13, 9, 3, 1, 2, 1]) + vec1nan / vec1overflow
    {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("vec1_round_nan.sqlite");
        let emb = Arc::new(MapEmbedder::new("vv-vec1-rn", "rev-1", 8));
        let round_vec = vec![78.0f32, 15.0, 13.0, 9.0, 3.0, 1.0, 2.0, 1.0];
        emb.insert("runbook_757", round_vec.clone());
        emb.insert("zyxrunbookprobe", round_vec.clone());

        // Extreme finite vectors from vec1nan.test (3e35 * i)
        for i in 1..=32usize {
            emb.insert(format!("extreme_{i}"), vec![3.0e35_f32 * (i as f32); 8]);
        }
        emb.insert("zyxextremeprobe", vec![3.0e35_f32; 8]);

        // Non-finite vectors (NaN, +Inf, -Inf) must fail closed during projection/search.
        emb.insert("bad_nan", vec![1.0, 2.0, 3.0, 4.0, f32::NAN, 5.0, 6.0, 7.0]);
        emb.insert("bad_inf", vec![1.0, f32::INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        emb.insert("bad_ninf", vec![1.0, f32::NEG_INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);

        let engine = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
        engine.configure_vector_kind_for_test("doc").unwrap();
        engine
            .write(&[make_node(
                "doc",
                "doc-757",
                "runbook_757",
                "src-757",
                InitialState::Active,
                None,
                None,
                None,
            )])
            .unwrap();
        let ext_writes: Vec<PreparedWrite> = (1..=32usize)
            .map(|i| {
                make_node(
                    "doc",
                    &format!("ext-{i}"),
                    &format!("extreme_{i}"),
                    &format!("src-ext-{i}"),
                    InitialState::Active,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        engine.write(&ext_writes).unwrap();
        engine.drain(5_000).unwrap();

        let hits =
            vector_only_search(&engine, "zyxrunbookprobe", None, &ReadView::default(), 64, 1)
                .unwrap();
        assert_eq!(hits, vec!["doc-757"]);

        // Extreme finite query stays finite and returns 5 hits.
        let ext_res = engine
            .search_reranked_view_with_limit(
                "zyxextremeprobe",
                None,
                0,
                false,
                1.0,
                64,
                false,
                &ReadView::default(),
                5,
            )
            .unwrap();
        assert_eq!(ext_res.results.len(), 5);
        assert!(ext_res.results.iter().all(|h| h.score.is_finite()));

        // NaN / +Inf / -Inf vector writes via write_vector_for_test fail closed without inserting rows.
        let count_before = engine.vector_row_count_for_test().unwrap();
        for bad_key in ["bad_nan", "bad_inf", "bad_ninf"] {
            assert!(
                engine.write_vector_for_test("doc", bad_key).is_err(),
                "non-finite input {bad_key} must fail closed"
            );
        }
        assert_eq!(
            engine.vector_row_count_for_test().unwrap(),
            count_before,
            "failed non-finite writes must not mutate vector tables"
        );

        // Non-finite query vector must not panic (fails closed or soft-falls back without corruption).
        let nan_query_res = engine.search_reranked_view_with_limit(
            "bad_nan",
            None,
            0,
            false,
            1.0,
            64,
            false,
            &ReadView::default(),
            5,
        );
        match nan_query_res {
            Err(_) => {}
            Ok(sr) => {
                assert!(sr.results.is_empty(), "non-finite query must not produce vector hits")
            }
        }

        engine.close().unwrap();
    }

    // 3b. vec1flat + vec1update (supersession) + vec1delete (delete-all + re-insert) + vec1rollback
    {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("vec1_flat_lifecycle.sqlite");
        let emb = Arc::new(MapEmbedder::new("vv-vec1-flat", "rev-1", 32));
        let mut rng = SplitMix64(0x1111_2222);
        let n_rows = 128usize;
        for i in 1..=n_rows {
            emb.insert(format!("flat_v1_{i}"), rng.next_unit_vec(32));
        }
        let query_vec = rng.next_unit_vec(32);
        emb.insert("zyxflatprobe", query_vec.clone());
        // Update vector for row 1 to match the query vector identically.
        emb.insert("flat_v2_1", query_vec.clone());

        let engine = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
        engine.configure_vector_kind_for_test("doc").unwrap();
        let batch: Vec<PreparedWrite> = (1..=n_rows)
            .map(|i| {
                make_node(
                    "doc",
                    &format!("flat-{i}"),
                    &format!("flat_v1_{i}"),
                    "src-flat",
                    InitialState::Active,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        engine.write(&batch).unwrap();
        engine.drain(5_000).unwrap();

        let hits_initial =
            vector_only_search(&engine, "zyxflatprobe", None, &ReadView::default(), 256, 20)
                .unwrap();
        assert_eq!(hits_initial.len(), 20);

        // vec1update: supersede flat-1 with the exact query vector -> flat-1 becomes top-1.
        engine
            .write(&[make_node(
                "doc",
                "flat-1",
                "flat_v2_1",
                "src-flat",
                InitialState::Active,
                None,
                None,
                None,
            )])
            .unwrap();
        engine.drain(5_000).unwrap();
        let hits_after_update =
            vector_only_search(&engine, "zyxflatprobe", None, &ReadView::default(), 256, 5)
                .unwrap();
        assert_eq!(hits_after_update[0], "flat-1");

        // vec1delete: erase entire source -> 0 vector rows, empty search.
        engine.erase_source("src-flat").unwrap();
        assert_eq!(engine.vector_row_count_for_test().unwrap(), 0);
        assert!(vector_only_search(&engine, "zyxflatprobe", None, &ReadView::default(), 256, 20)
            .unwrap()
            .is_empty());

        // Re-insert original v1 batch -> exact identical top-20 ranking as before!
        engine.write(&batch).unwrap();
        engine.drain(5_000).unwrap();
        let hits_re =
            vector_only_search(&engine, "zyxflatprobe", None, &ReadView::default(), 256, 20)
                .unwrap();
        assert_eq!(hits_re, hits_initial);

        // vec1rollback: a rejected write batch (empty kind) leaves vector row count untouched.
        let before_rb = engine.vector_row_count_for_test().unwrap();
        let bad_batch = vec![make_node(
            "",
            "bad-rb",
            "flat_v1_1",
            "src-rb",
            InitialState::Active,
            None,
            None,
            None,
        )];
        assert!(engine.write(&bad_batch).is_err());
        engine.drain(5_000).unwrap();
        assert_eq!(engine.vector_row_count_for_test().unwrap(), before_rb);

        engine.close().unwrap();
    }
}

// ============================================================================
// 4. Path A Pre-KNN Filtering (`> 8` attrs, `> 64 KiB` attr value, scopes,
//    lifecycle, validity window, expired `edge_fact`, `k = 0`, 1% selectivity)
// ============================================================================

#[test]
fn harvested_path_a_pre_knn_filtering_over_8_attrs_64kib_scopes_temporal_and_1pct_selectivity() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("pre_knn_filtering.sqlite");
    let emb = Arc::new(MapEmbedder::new("vv-filter", "rev-1", 16));
    let mut rng = SplitMix64(0xfeed_face);

    let target_q = vec![1.0f32; 16];
    emb.insert("zyxtarget", target_q.clone());

    // Build 300 rows in scope-a where ONLY 3 rows (1% selectivity!) match attr_09 = 70 KiB value,
    // and ensure those 3 rows have slightly worse raw vectors than the 297 distractors so
    // post-KNN filtering (after TOP_K_BIT_CANDIDATES = 192) would completely starve them!
    let huge_attr_val = "H".repeat(70 * 1024); // > 64 KiB (exceeds u16::MAX)
    for i in 0..300usize {
        if i < 3 {
            // Opposite sign on most bits so unfiltered Hamming distance is worse than distractors.
            let mut v = vec![-0.5f32; 16];
            v[0] = 0.2 + (i as f32) * 0.05;
            emb.insert(format!("needle_{i}"), v);
        } else {
            let mut v = vec![0.95f32; 16];
            // Flip 2 bits relative to target_q so exact target_q rows win Phase-1 Hamming
            // while distractors still beat the opposite-sign needles if unfiltered.
            v[14] = -0.95;
            v[15] = -0.95;
            v[i % 14] += (rng.next_unit_normal() * 0.01).abs();
            emb.insert(format!("distractor_{i}"), v);
        }
    }
    emb.insert("scope_b_doc", target_q.clone());
    emb.insert("superseded_v1", target_q.clone());
    emb.insert("superseded_v2", vec![-1.0f32; 16]);
    emb.insert("inactive_doc", target_q.clone());
    emb.insert("windowed_doc", target_q.clone());
    emb.insert("expired_edge_body", target_q.clone());
    emb.insert("live_edge_body", target_q.clone());

    // Register 10 Filterable attributes (> 8 proves dynamic _fathomdb_vector_chunk_attrs).
    let specs: Vec<ProjectionSpec> = (0..10usize)
        .map(|idx| ProjectionSpec {
            name: format!("attr_{idx:02}"),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        })
        .collect();

    // Write scope-a data
    {
        let eng_a =
            open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::single("scope-a"));
        eng_a.configure_vector_kind_for_test("doc").unwrap();
        eng_a.configure_projections(&specs, &[]).unwrap();

        let mut writes = Vec::with_capacity(305);
        for i in 0..300usize {
            let mut props = PropertyMap::new();
            for a in 0..9usize {
                props.insert(
                    format!("attr_{a:02}"),
                    PropertyValue::String(format!("v{a}_{}", i % 5)),
                );
            }
            if i < 3 {
                props.insert("attr_09".into(), PropertyValue::String(huge_attr_val.clone()));
                writes.push(make_node(
                    "doc",
                    &format!("needle-{i}"),
                    &format!("needle_{i}"),
                    "src-a",
                    InitialState::Active,
                    None,
                    None,
                    Some(props),
                ));
            } else {
                props.insert("attr_09".into(), PropertyValue::String("normal".into()));
                writes.push(make_node(
                    "doc",
                    &format!("dist-{i}"),
                    &format!("distractor_{i}"),
                    "src-a",
                    InitialState::Active,
                    None,
                    None,
                    Some(props),
                ));
            }
        }
        // Superseded node: v1 matches target_q, then v2 supersedes it with opposite vector.
        writes.push(make_node(
            "doc",
            "sup-1",
            "superseded_v1",
            "src-a",
            InitialState::Active,
            None,
            None,
            None,
        ));
        // Inactive node (lifecycle != 0)
        writes.push(make_node(
            "doc",
            "inactive-1",
            "inactive_doc",
            "src-a",
            InitialState::Pending,
            None,
            None,
            None,
        ));
        // Validity-windowed node: valid in [1000, 2000)
        writes.push(make_node(
            "doc",
            "windowed-1",
            "windowed_doc",
            "src-a",
            InitialState::Active,
            Some(1_000),
            Some(2_000),
            None,
        ));
        // Expired edge_fact (`t_invalid = 500`) and live edge_fact (`t_valid = 100`, `t_invalid = None`)
        writes.push(PreparedWrite::Edge {
            kind: "relates_to".into(),
            from: "needle-0".into(),
            to: "needle-1".into(),
            source_id: SourceId::new("src-a").unwrap(),
            logical_id: Some("edge-expired".into()),
            body: Some("expired_edge_body".into()),
            t_valid: Some(100),
            t_invalid: Some(500),
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        });
        writes.push(PreparedWrite::Edge {
            kind: "relates_to".into(),
            from: "needle-1".into(),
            to: "needle-2".into(),
            source_id: SourceId::new("src-a").unwrap(),
            logical_id: Some("edge-live".into()),
            body: Some("live_edge_body".into()),
            t_valid: Some(100),
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        });

        eng_a.write(&writes).unwrap();
        eng_a.drain(10_000).unwrap();
        // Supersede sup-1 after v1 has been projected.
        eng_a
            .write(&[make_node(
                "doc",
                "sup-1",
                "superseded_v2",
                "src-a",
                InitialState::Active,
                None,
                None,
                None,
            )])
            .unwrap();
        eng_a.drain(10_000).unwrap();
        eng_a.close().unwrap();
    }

    // Write scope-b doc
    {
        let eng_b =
            open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::single("scope-b"));
        eng_b
            .write(&[make_node(
                "doc",
                "scope-b-1",
                "scope_b_doc",
                "src-b",
                InitialState::Active,
                None,
                None,
                None,
            )])
            .unwrap();
        eng_b.drain(5_000).unwrap();
        eng_b.close().unwrap();
    }

    // Verify all 10 Filterable attributes live in `_fathomdb_vector_chunk_attrs`.
    {
        let conn = Connection::open(&db).unwrap();
        let attr_key_count: i64 = conn
            .query_row(
                "SELECT COUNT(DISTINCT attr_key) FROM _fathomdb_vector_chunk_attrs",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(attr_key_count, 10, "expected all 10 (> 8) Filterable attrs in chunk_attrs");
    }

    // Query in scope-a
    let eng_a = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::single("scope-a"));

    // 1. 1% selectivity + 10th attr (> 8) + > 64 KiB attr value: must return ALL 3 needles without starving!
    let mut huge_filter = SearchFilter::default();
    huge_filter.attributes.push(("attr_09".into(), huge_attr_val.clone()));
    let needle_hits =
        vector_only_search(&eng_a, "zyxtarget", Some(huge_filter), &ReadView::default(), 64, 10)
            .unwrap();
    let needle_set: HashSet<String> = needle_hits.into_iter().collect();
    assert_eq!(
        needle_set,
        HashSet::from(["needle-0".into(), "needle-1".into(), "needle-2".into()]),
        "1% selectivity pre-KNN filter with >64 KiB attr value must return all 3 needles"
    );

    // 2. Scope isolation: scope-a must never see scope-b-1.
    let scope_a_hits =
        vector_only_search(&eng_a, "zyxtarget", None, &ReadView::default(), 64, 20).unwrap();
    assert!(!scope_a_hits.iter().any(|id| id == "scope-b-1"));

    // 3. Lifecycle: default ReadView excludes Pending (`inactive-1`) and superseded v1 (`sup-1`);
    //    `include_superseded = true` surfaces superseded v1 (`sup-1`) with exact match!
    assert!(!scope_a_hits.iter().any(|id| id == "inactive-1"));
    assert!(!scope_a_hits.iter().any(|id| id == "sup-1"));
    let with_superseded = vector_only_search(
        &eng_a,
        "zyxtarget",
        None,
        &ReadView { include_superseded: true, ..Default::default() },
        64,
        20,
    )
    .unwrap();
    assert!(with_superseded.iter().any(|id| id == "sup-1"));

    // 4. Validity window: valid_as_of = 1500 includes windowed-1; valid_as_of = 2500 excludes it.
    let in_win = vector_only_search(
        &eng_a,
        "zyxtarget",
        None,
        &ReadView { valid_as_of: Some(1_500), ..Default::default() },
        64,
        20,
    )
    .unwrap();
    assert!(in_win.iter().any(|id| id == "windowed-1"));
    let out_win = vector_only_search(
        &eng_a,
        "zyxtarget",
        None,
        &ReadView { valid_as_of: Some(2_500), ..Default::default() },
        64,
        20,
    )
    .unwrap();
    assert!(!out_win.iter().any(|id| id == "windowed-1"));

    // 5. Expired edge_fact (`t_invalid = 500`) is excluded at `now` even when `include_out_of_window = true`.
    let mut edge_filter = SearchFilter::default();
    edge_filter.kind = Some("edge_fact".into());
    let edge_hits = vector_only_search(
        &eng_a,
        "zyxtarget",
        Some(edge_filter),
        &ReadView { include_out_of_window: true, ..Default::default() },
        64,
        10,
    )
    .unwrap();
    assert!(edge_hits.iter().any(|id| id == "edge-live"), "live edge_fact must appear");
    assert!(
        !edge_hits.iter().any(|id| id == "edge-expired"),
        "expired edge_fact must remain excluded"
    );

    // 6. k = 0 fails closed with InvalidArgument on the governed Engine search surface (zero panic).
    let k0_res = vector_only_search(&eng_a, "zyxtarget", None, &ReadView::default(), 64, 0);
    assert!(
        matches!(k0_res, Err(EngineError::InvalidArgument { .. })),
        "expected InvalidArgument for k=0, got {k0_res:?}"
    );

    eng_a.close().unwrap();
}

// ============================================================================
// 5. `PRAGMA secure_delete = ON` Slot Zeroing & Bounded `compact_dead_chunks`
// ============================================================================

#[test]
fn harvested_secure_delete_slot_zeroing_and_compact_dead_chunks() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("secure_compact.sqlite");
    let emb = Arc::new(MapEmbedder::new("vv-gdpr", "rev-1", 16));
    let mut rng = SplitMix64(0xaaaa_bbbb);

    // Recognizable canary f32 value.
    let canary_val: f32 = 123.456_79;
    let canary_bytes = canary_val.to_le_bytes();
    let canary_vec = vec![canary_val; 16];
    for i in 0..8usize {
        emb.insert(format!("canary_{i}"), canary_vec.clone());
    }
    for i in 0..8usize {
        emb.insert(format!("survivor_{i}"), rng.next_unit_vec(16));
    }

    // Bootstrap schema and set chunk_rows = 4 so 16 rows span 4 chunks cleanly.
    {
        let eng = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
        eng.configure_vector_kind_for_test("doc").unwrap();
        eng.close().unwrap();
    }
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4 WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }

    let eng = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
    let mut writes = Vec::new();
    for i in 0..8usize {
        writes.push(make_node(
            "doc",
            &format!("canary-{i}"),
            &format!("canary_{i}"),
            "src-canary",
            InitialState::Active,
            None,
            None,
            None,
        ));
        writes.push(make_node(
            "doc",
            &format!("surv-{i}"),
            &format!("survivor_{i}"),
            "src-survivor",
            InitialState::Active,
            None,
            None,
            None,
        ));
    }
    eng.write(&writes).unwrap();
    eng.drain(5_000).unwrap();
    assert_eq!(eng.vector_row_count_for_test().unwrap(), 16);

    // Erase all 8 canary rows (50% dead slots in every chunk!).
    eng.erase_source("src-canary").unwrap();
    assert_eq!(eng.vector_row_count_for_test().unwrap(), 8);

    // Verify immediate dead-slot zeroing in `_fathomdb_vector_chunks` before compaction!
    {
        let conn = Connection::open(&db).unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT row_count, live_count, bin_blob, active_mask FROM _fathomdb_vector_chunks",
            )
            .unwrap();
        let rows: Vec<(i64, i64, Vec<u8>, Vec<u8>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows.len(), 4);
        for (rc, lc, bin_blob, mask) in rows {
            assert_eq!(rc, 4);
            assert_eq!(lc, 2);
            for slot in 0..4usize {
                let alive = (mask[slot >> 3] & (1u8 << (slot & 7))) != 0;
                if !alive {
                    // dim=16 -> 2 bin bytes per slot; dead slots must be zeroed in place!
                    assert_eq!(
                        &bin_blob[slot * 2..(slot + 1) * 2],
                        &[0u8, 0u8],
                        "dead slot {slot} bin_blob must be zeroed under secure_delete"
                    );
                }
            }
        }
    }

    // Run Engine::compact, which invokes bounded compact_dead_chunks_on_conn!
    eng.compact(128).unwrap();
    eng.close().unwrap();

    // Verify chunks were compacted from 4 sparse chunks (50% dead) down to 2 dense chunks (0 dead slots).
    {
        let conn = Connection::open(&db).unwrap();
        let (chunk_count, dead_slots): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(row_count - live_count), 0) FROM _fathomdb_vector_chunks",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(chunk_count, 2, "compaction must repack 4 half-dead chunks into 2 dense chunks");
        assert_eq!(dead_slots, 0, "compacted chunks must have 0 dead slots");

        // Checkpoint WAL + VACUUM and assert zero canary float bytes survive on disk.
        conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
            .unwrap();
    }

    let raw_bytes = std::fs::read(&db).unwrap();
    assert!(
        !raw_bytes.windows(4).any(|w| w == canary_bytes.as_slice()),
        "GDPR canary bytes survived erase_source + compact + wal_checkpoint(TRUNCATE) + VACUUM"
    );
}

// ============================================================================
// 6. `Bin1F32` (Default `H1`) vs `Bin1Sq8F32` (Sibling `_fathomdb_vector_chunk_sq8`)
//    Equivalence + `MEAN_VEC_PIN_THRESHOLD = 256` Mean Pinning
// ============================================================================

#[test]
fn harvested_bin1_vs_bin1_sq8_equivalence_and_mean_pinning() {
    let dim = 64usize;
    let n_rows = (MEAN_VEC_PIN_THRESHOLD as usize) + 44; // 300 rows (>= 256 triggers mean pinning!)
    let mut rng = SplitMix64(0xbeef_cafe);
    let offset: Vec<f32> = (0..dim).map(|_| rng.next_unit_normal() * 0.8).collect();

    let emb = Arc::new(MapEmbedder::new(BGE_NAME, BGE_REV, dim as u32));
    let mut raw_vecs = Vec::with_capacity(n_rows);
    for i in 0..n_rows {
        let mut v: Vec<f32> = (0..dim).map(|j| offset[j] + rng.next_unit_normal() * 0.35).collect();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-8);
        for x in &mut v {
            *x /= norm;
        }
        emb.insert(format!("aniso_{i}"), v.clone());
        raw_vecs.push(v);
    }

    let n_queries = 15usize;
    let mut queries = Vec::with_capacity(n_queries);
    for qi in 0..n_queries {
        let mut q: Vec<f32> = (0..dim).map(|j| offset[j] + rng.next_unit_normal() * 0.35).collect();
        let norm = q.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-8);
        for x in &mut q {
            *x /= norm;
        }
        emb.insert(format!("zyxaniso{qi}"), q.clone());
        queries.push(q);
    }

    let dir = TempDir::new().unwrap();
    let db_bin1 = dir.path().join("bin1.sqlite");
    let db_sq8 = dir.path().join("sq8.sqlite");

    let writes: Vec<PreparedWrite> = (0..n_rows)
        .map(|i| {
            make_node(
                "doc",
                &format!("row-{i}"),
                &format!("aniso_{i}"),
                "src-aniso",
                InitialState::Active,
                None,
                None,
                None,
            )
        })
        .collect();

    // Populate DB A (default Bin1F32)
    let eng_bin1 = open_engine_with_embedder(&db_bin1, Arc::clone(&emb), ScopePolicy::default());
    eng_bin1.configure_vector_kind_for_test("doc").unwrap();
    eng_bin1.write(&writes).unwrap();
    eng_bin1.drain(10_000).unwrap();

    // Populate DB B (Bin1Sq8F32 — flip quant_mode before ingest)
    {
        let boot = open_engine_with_embedder(&db_sq8, Arc::clone(&emb), ScopePolicy::default());
        boot.configure_vector_kind_for_test("doc").unwrap();
        boot.close().unwrap();
        let conn = Connection::open(&db_sq8).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET quant_mode = 'bin1_sq8_f32' WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }
    let eng_sq8 = open_engine_with_embedder(&db_sq8, Arc::clone(&emb), ScopePolicy::default());
    eng_sq8.write(&writes).unwrap();
    eng_sq8.drain(10_000).unwrap();

    // Verify mean_vec pinned on both AND sibling _fathomdb_vector_chunk_sq8 empty on Bin1F32, populated on Bin1Sq8F32.
    {
        let c_b1 = Connection::open(&db_bin1).unwrap();
        let (mean_b1, qm_b1): (Option<Vec<u8>>, String) = c_b1
            .query_row(
                "SELECT mean_vec, quant_mode FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(qm_b1, "bin1_f32");
        assert_eq!(mean_b1.expect("mean_vec pinned at >= 256").len(), dim * 4);
        let sq8_rows_b1: i64 = c_b1
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_chunk_sq8", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            sq8_rows_b1, 0,
            "H1: default Bin1F32 must leave _fathomdb_vector_chunk_sq8 empty"
        );

        let c_sq8 = Connection::open(&db_sq8).unwrap();
        let (mean_sq8, qm_sq8): (Option<Vec<u8>>, String) = c_sq8
            .query_row(
                "SELECT mean_vec, quant_mode FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(qm_sq8, "bin1_sq8_f32");
        assert_eq!(mean_sq8.expect("mean_vec pinned at >= 256").len(), dim * 4);
        let chunk_cnt_sq8: i64 = c_sq8
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0))
            .unwrap();
        let sq8_rows_sq8: i64 = c_sq8
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_chunk_sq8", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            sq8_rows_sq8, chunk_cnt_sq8,
            "Bin1Sq8F32 must populate 1:1 sibling rows in _fathomdb_vector_chunk_sq8"
        );
    }

    // Compare Recall@10 vs exact f64 oracle for both Bin1F32 and Bin1Sq8F32.
    let mut recall_b1_sum = 0.0f64;
    let mut recall_sq8_sum = 0.0f64;
    let k = 10usize;
    for (qi, q) in queries.iter().enumerate() {
        let mut gt: Vec<(usize, f64)> =
            raw_vecs.iter().enumerate().map(|(i, v)| (i, l2_f64_oracle(v, q))).collect();
        gt.sort_by(|a, b| a.1.total_cmp(&b.1));
        let gt_set: HashSet<String> =
            gt.into_iter().take(k).map(|(i, _)| format!("row-{i}")).collect();

        let hits_b1 = vector_only_search(
            &eng_bin1,
            &format!("zyxaniso{qi}"),
            None,
            &ReadView::default(),
            192,
            k,
        )
        .unwrap();
        let hits_sq8 = vector_only_search(
            &eng_sq8,
            &format!("zyxaniso{qi}"),
            None,
            &ReadView::default(),
            192,
            k,
        )
        .unwrap();

        let b1_set: HashSet<String> = hits_b1.into_iter().collect();
        let sq8_set: HashSet<String> = hits_sq8.into_iter().collect();
        recall_b1_sum += b1_set.intersection(&gt_set).count() as f64 / (k as f64);
        recall_sq8_sum += sq8_set.intersection(&gt_set).count() as f64 / (k as f64);
    }
    let avg_b1 = recall_b1_sum / (n_queries as f64);
    let avg_sq8 = recall_sq8_sum / (n_queries as f64);
    assert!(avg_b1 >= 0.90, "Bin1F32 mean-pinned Recall@10 = {avg_b1:.3} < 0.90");
    assert!(avg_sq8 >= 0.90, "Bin1Sq8F32 mean-pinned Recall@10 = {avg_sq8:.3} < 0.90");
    assert!(
        (avg_b1 - avg_sq8).abs() <= 0.05,
        "Bin1F32 ({avg_b1:.3}) vs Bin1Sq8F32 ({avg_sq8:.3}) Recall@10 diverged by > 0.05"
    );

    eng_bin1.close().unwrap();
    eng_sq8.close().unwrap();
}

// ============================================================================
// 7. Harvested `vec1corrupt` / `vec1intck` / `vec1rebuild` Adversarial BLOB
//    Corruption Across ALL 5 Path A Vector Tables
// ============================================================================

#[test]
fn harvested_vec1corrupt_vec1intck_adversarial_blob_corruption_fail_closed() {
    let dir = TempDir::new().unwrap();
    let golden_db = dir.path().join("golden_sq8.sqlite");
    let emb = Arc::new(MapEmbedder::new("vv-corrupt", "rev-1", 16));
    let mut rng = SplitMix64(0x4242_8888);

    for i in 0..8usize {
        emb.insert(format!("corrupt_doc_{i}"), rng.next_unit_vec(16));
    }
    emb.insert("zyxcorruptprobe", rng.next_unit_vec(16));

    // Seed a clean Schema 41 database in bin1_sq8_f32 mode with a Filterable attr so
    // ALL FIVE Path A tables are populated.
    {
        let boot = open_engine_with_embedder(&golden_db, Arc::clone(&emb), ScopePolicy::default());
        boot.configure_vector_kind_for_test("doc").unwrap();
        boot.configure_projections(
            &[ProjectionSpec {
                name: "tag".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                fts: None,
                vector: None,
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
        boot.close().unwrap();

        let conn = Connection::open(&golden_db).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4, quant_mode = 'bin1_sq8_f32' WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }
    {
        let eng = open_engine_with_embedder(&golden_db, Arc::clone(&emb), ScopePolicy::default());
        let batch: Vec<PreparedWrite> = (0..8usize)
            .map(|i| {
                make_node(
                    "doc",
                    &format!("cdoc-{i}"),
                    &format!("corrupt_doc_{i}"),
                    "src-c",
                    InitialState::Active,
                    None,
                    None,
                    Some(PropertyMap::from([(
                        "tag".into(),
                        PropertyValue::String("alpha".into()),
                    )])),
                )
            })
            .collect();
        eng.write(&batch).unwrap();
        eng.drain(5_000).unwrap();
        eng.close().unwrap();

        // Checkpoint WAL into main file so copying golden_db is completely self-contained.
        let conn = Connection::open(&golden_db).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    }

    // Confirm baseline is clean under operator DPI.
    #[cfg(feature = "operator")]
    {
        let dpi = fathomdb_engine::inspect_data_plane_integrity(
            &golden_db,
            fathomdb_engine::DataPlaneIntegrityRequestV1::all(10_000, 100).unwrap(),
        )
        .expect("baseline DPI succeeds");
        assert!(dpi.findings.is_empty(), "baseline DPI must have 0 findings: {dpi:?}");
    }

    // Adversarial corruption catalog covering ALL 5 Path A vector tables.
    struct CorruptCase {
        name: &'static str,
        sql: &'static str,
        use_attr_filter: bool,
    }
    let cases = [
        CorruptCase {
            name: "chunks_negative_row_count",
            sql: "UPDATE _fathomdb_vector_chunks SET row_count = -1 WHERE chunk_id = (SELECT MIN(chunk_id) FROM _fathomdb_vector_chunks)",
            use_attr_filter: false,
        },
        CorruptCase {
            name: "chunks_truncated_bin_blob",
            sql: "UPDATE _fathomdb_vector_chunks SET bin_blob = X'00' WHERE chunk_id = (SELECT MIN(chunk_id) FROM _fathomdb_vector_chunks)",
            use_attr_filter: false,
        },
        CorruptCase {
            name: "chunk_sq8_truncated_blob",
            sql: "UPDATE _fathomdb_vector_chunk_sq8 SET sq8_blob = X'010203' WHERE chunk_id = (SELECT MIN(chunk_id) FROM _fathomdb_vector_chunk_sq8)",
            use_attr_filter: false,
        },
        CorruptCase {
            name: "chunk_sq8_missing_sibling_row",
            sql: "DELETE FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = (SELECT MIN(chunk_id) FROM _fathomdb_vector_chunk_sq8)",
            use_attr_filter: false,
        },
        CorruptCase {
            name: "chunk_attrs_truncated_values_blob",
            sql: "UPDATE _fathomdb_vector_chunk_attrs SET values_blob = X'0102' WHERE chunk_id = (SELECT MIN(chunk_id) FROM _fathomdb_vector_chunk_attrs)",
            use_attr_filter: true,
        },
        CorruptCase {
            name: "row_loc_out_of_bounds_slot",
            sql: "UPDATE _fathomdb_vector_row_loc SET slot = 9999 WHERE rowid = (SELECT MIN(rowid) FROM _fathomdb_vector_row_loc)",
            use_attr_filter: false,
        },
        CorruptCase {
            name: "f32_truncated_embedding_blob",
            sql: "UPDATE _fathomdb_vector_f32 SET embedding = X'0000' WHERE rowid = (SELECT MIN(rowid) FROM _fathomdb_vector_f32)",
            use_attr_filter: false,
        },
    ];

    for case in &cases {
        let case_db = dir.path().join(format!("{}.sqlite", case.name));
        std::fs::copy(&golden_db, &case_db).unwrap();
        {
            let conn = Connection::open(&case_db).unwrap();
            let changed = conn.execute(case.sql, []).unwrap();
            assert!(changed >= 1, "case {} SQL modified 0 rows", case.name);
        }

        // 1. Operator DPI (`inspect_data_plane_integrity`) must detect the corruption (either Err or non-empty findings).
        #[cfg(feature = "operator")]
        {
            let dpi_res = fathomdb_engine::inspect_data_plane_integrity(
                &case_db,
                fathomdb_engine::DataPlaneIntegrityRequestV1::all(10_000, 100).unwrap(),
            );
            let detected = match &dpi_res {
                Err(_) => true,
                Ok(report) => !report.findings.is_empty(),
            };
            assert!(
                detected,
                "case {}: inspect_data_plane_integrity failed to detect corruption: {dpi_res:?}",
                case.name
            );
        }

        // 2. Opening & searching via real Engine must NEVER panic or invoke UB:
        //    either open fails closed or search returns Err(EngineError::...) (except
        //    row_loc out-of-bounds slot which is a point-lookup metadata table checked by DPI/delete).
        match Engine::open_with_test_choice_and_config_for_test(
            &case_db,
            TestEmbedderChoice::Caller(Arc::clone(&emb) as Arc<dyn Embedder>),
            EngineConfig::default(),
        ) {
            Err(_) => {
                // Fail-closed at open is valid.
            }
            Ok(opened) => {
                let eng = opened.engine;
                let flt = if case.use_attr_filter {
                    let mut sf = SearchFilter::default();
                    sf.attributes.push(("tag".into(), "alpha".into()));
                    Some(sf)
                } else {
                    None
                };
                let search_res = eng.search_reranked_view_with_limit(
                    "zyxcorruptprobe",
                    flt,
                    0,
                    false,
                    1.0,
                    64,
                    false,
                    &ReadView::default(),
                    5,
                );
                if case.name != "row_loc_out_of_bounds_slot" {
                    assert!(
                        search_res.is_err(),
                        "case {}: expected fail-closed EngineError on corrupted Path A table, got Ok({search_res:?})",
                        case.name
                    );
                } else {
                    // For row_loc corruption, erasing the corrupted row must fail closed!
                    let erase_res = eng.erase_source("src-c");
                    assert!(
                        erase_res.is_err(),
                        "case {}: expected fail-closed EngineError on erase with corrupt row_loc",
                        case.name
                    );
                }
                let _ = eng.close();
            }
        }
    }

    // 3. `vec1rebuild`: operator `Engine::rebuild_vectors` recovers a corrupted vector plane cleanly!
    #[cfg(feature = "operator")]
    {
        let rebuild_db = dir.path().join("vec1rebuild.sqlite");
        std::fs::copy(&golden_db, &rebuild_db).unwrap();
        {
            let conn = Connection::open(&rebuild_db).unwrap();
            conn.execute("UPDATE _fathomdb_vector_f32 SET embedding = X'0000'", []).unwrap();
        }
        let eng = open_engine_with_embedder(&rebuild_db, Arc::clone(&emb), ScopePolicy::default());
        let report = eng.rebuild_vectors().expect("rebuild_vectors recovers corrupt vector tables");
        assert!(report.rows_invalidated >= 8, "expected invalidated vector rows: {report:?}");
        eng.drain(5_000).unwrap();
        assert_eq!(eng.vector_row_count_for_test().unwrap(), 8);
        let hits =
            vector_only_search(&eng, "zyxcorruptprobe", None, &ReadView::default(), 64, 5).unwrap();
        assert_eq!(hits.len(), 5);
        eng.close().unwrap();

        let dpi_after = fathomdb_engine::inspect_data_plane_integrity(
            &rebuild_db,
            fathomdb_engine::DataPlaneIntegrityRequestV1::all(10_000, 100).unwrap(),
        )
        .expect("DPI after rebuild_vectors");
        assert!(
            dpi_after.findings.is_empty(),
            "DPI after rebuild_vectors must have 0 findings: {dpi_after:?}"
        );
    }
}

// ============================================================================
// 8. Filtered Vector Preselection & Path A `String`/`Bool` `Ne` Parity V&V
// ============================================================================

#[test]
fn fvp_string_and_bool_ne_exact_presence_type_and_domain_conflict_semantics() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("fvp_ne_parity.sqlite");
    let emb = Arc::new(MapEmbedder::new("vv-fvp-ne", "rev-1", 16));
    let target_q = vec![1.0f32; 16];
    emb.insert("zyxfvpprobe", target_q.clone());

    let huge_val = "Q".repeat(70 * 1024);
    let node_specs: Vec<(&str, &str, Option<PropertyValue>, Option<PropertyValue>)> = vec![
        (
            "n-str-alpha",
            "body_alpha",
            Some(PropertyValue::String("alpha".into())),
            Some(PropertyValue::Int(10)),
        ),
        (
            "n-str-beta",
            "body_beta",
            Some(PropertyValue::String("beta".into())),
            Some(PropertyValue::Int(20)),
        ),
        (
            "n-str-empty",
            "body_empty",
            Some(PropertyValue::String(String::new())),
            Some(PropertyValue::Int(30)),
        ),
        (
            "n-str-bool-lookalike",
            "body_lookalike",
            Some(PropertyValue::String("\u{2}b:0".into())),
            Some(PropertyValue::Int(40)),
        ),
        (
            "n-str-huge",
            "body_huge",
            Some(PropertyValue::String(huge_val.clone())),
            Some(PropertyValue::Int(50)),
        ),
        (
            "n-bool-true",
            "body_btrue",
            Some(PropertyValue::Bool(true)),
            Some(PropertyValue::Int(60)),
        ),
        (
            "n-bool-false",
            "body_bfalse",
            Some(PropertyValue::Bool(false)),
            Some(PropertyValue::Int(70)),
        ),
        ("n-int", "body_int", Some(PropertyValue::Int(1)), Some(PropertyValue::Int(80))),
        ("n-float", "body_float", Some(PropertyValue::Float(1.5)), Some(PropertyValue::Int(90))),
        ("n-absent", "body_absent", None, Some(PropertyValue::Int(100))),
    ];
    for (idx, (_, body, _, _)) in node_specs.iter().enumerate() {
        let mut v = vec![0.9f32; 16];
        v[idx % 16] = 1.0 - (idx as f32) * 0.01;
        emb.insert(*body, v);
    }
    emb.insert("body_sup_v1", target_q.clone());
    emb.insert("body_sup_v2", vec![-1.0f32; 16]);
    emb.insert("body_edge", target_q.clone());

    let engine = open_engine_with_embedder(&db, Arc::clone(&emb), ScopePolicy::default());
    engine.configure_vector_kind_for_test("doc").unwrap();
    // Register >8 Filterable projections so `state` and `ts` sit beyond the legacy 8-slot boundary.
    let mut specs: Vec<ProjectionSpec> = (0..9usize)
        .map(|i| ProjectionSpec {
            name: format!("pad_{i:02}"),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        })
        .collect();
    for name in ["state", "ts"] {
        specs.push(ProjectionSpec {
            name: name.into(),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        });
    }
    engine.configure_projections(&specs, &[]).unwrap();

    let mut writes: Vec<PreparedWrite> = node_specs
        .iter()
        .map(|(lid, body, state_val, ts_val)| {
            let mut props = PropertyMap::new();
            if let Some(sv) = state_val {
                props.insert("state".into(), sv.clone());
            }
            if let Some(tv) = ts_val {
                props.insert("ts".into(), tv.clone());
            }
            make_node("doc", lid, body, "src-fvp", InitialState::Active, None, None, Some(props))
        })
        .collect();
    // Add a superseded node whose v1 had state="gamma" and v2 has state="alpha".
    writes.push(make_node(
        "doc",
        "n-sup",
        "body_sup_v1",
        "src-fvp",
        InitialState::Active,
        None,
        None,
        Some(PropertyMap::from([
            ("state".into(), PropertyValue::String("gamma".into())),
            ("ts".into(), PropertyValue::Int(110)),
        ])),
    ));
    // Add a live edge_fact (must NEVER match any property_predicate).
    writes.push(PreparedWrite::Edge {
        kind: "relates_to".into(),
        from: "n-str-alpha".into(),
        to: "n-str-beta".into(),
        source_id: SourceId::new("src-fvp").unwrap(),
        logical_id: Some("edge-fvp".into()),
        body: Some("body_edge".into()),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    });
    engine.write(&writes).unwrap();
    engine.drain(5_000).unwrap();
    // Supersede n-sup so v1 is superseded with state="gamma" and v2 is active with state="alpha".
    engine
        .write(&[make_node(
            "doc",
            "n-sup",
            "body_sup_v2",
            "src-fvp",
            InitialState::Active,
            None,
            None,
            Some(PropertyMap::from([
                ("state".into(), PropertyValue::String("alpha".into())),
                ("ts".into(), PropertyValue::Int(111)),
            ])),
        )])
        .unwrap();
    engine.drain(5_000).unwrap();

    let run = |preds: Vec<PropertyPredicate>, view: &ReadView| -> HashSet<String> {
        let mut f = SearchFilter::default();
        f.property_predicates = preds;
        vector_only_search(&engine, "zyxfvpprobe", Some(f), view, 64, 50)
            .unwrap()
            .into_iter()
            .collect()
    };

    let def = ReadView::default();

    // 1. String Ne("alpha"): matches ONLY present String != "alpha" (includes empty, lookalike, huge;
    //    excludes "alpha", Bool, Int, Float, absent, edge_fact, superseded v1).
    assert_eq!(
        run(
            vec![PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String("alpha".into()),
            }],
            &def,
        ),
        HashSet::from([
            "n-str-beta".into(),
            "n-str-empty".into(),
            "n-str-bool-lookalike".into(),
            "n-str-huge".into(),
        ])
    );

    // 2. String Ne(""): excludes empty string and all non-strings/absent; matches non-empty strings.
    assert_eq!(
        run(
            vec![PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String(String::new()),
            }],
            &def,
        ),
        HashSet::from([
            "n-str-alpha".into(),
            "n-str-beta".into(),
            "n-str-bool-lookalike".into(),
            "n-str-huge".into(),
            "n-sup".into(),
        ])
    );

    // 3. Multi-Ne on same key: state != "alpha" AND state != "beta" AND state != huge_val.
    assert_eq!(
        run(
            vec![
                PropertyPredicate::Compare {
                    key: "state".into(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::String("alpha".into()),
                },
                PropertyPredicate::Compare {
                    key: "state".into(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::String("beta".into()),
                },
                PropertyPredicate::Compare {
                    key: "state".into(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::String(huge_val),
                },
            ],
            &def,
        ),
        HashSet::from(["n-str-empty".into(), "n-str-bool-lookalike".into()])
    );

    // 4. Bool Ne(true) -> ONLY Bool(false) (must NOT match String("\u{2}b:0"), Int, absent, edge_fact!).
    assert_eq!(
        run(
            vec![PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::Bool(true),
            }],
            &def,
        ),
        HashSet::from(["n-bool-false".into()])
    );

    // 5. Bool Ne(false) -> ONLY Bool(true).
    assert_eq!(
        run(
            vec![PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::Bool(false),
            }],
            &def,
        ),
        HashSet::from(["n-bool-true".into()])
    );

    // 6. Contradictions: Eq + Ne on same String, dual Bool Ne, and cross-domain String + Int on same key.
    assert!(run(
        vec![
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("alpha".into()),
            },
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String("alpha".into()),
            },
        ],
        &def,
    )
    .is_empty());
    assert!(run(
        vec![
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::Bool(true),
            },
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::Bool(false),
            },
        ],
        &def,
    )
    .is_empty());
    assert!(run(
        vec![
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("alpha".into()),
            },
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Gt,
                value: PropertyValue::Int(0),
            },
        ],
        &def,
    )
    .is_empty());

    // 7. Combined String Ne + same-key mixed Int/Float bounded range:
    //    state != "alpha" AND ts >= Int(20) AND ts <= Float(40.5) -> {n-str-beta(20), n-str-empty(30), n-str-bool-lookalike(40)}.
    assert_eq!(
        run(
            vec![
                PropertyPredicate::Compare {
                    key: "state".into(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::String("alpha".into()),
                },
                PropertyPredicate::Compare {
                    key: "ts".into(),
                    op: PropertyComparisonOp::Gte,
                    value: PropertyValue::Int(20),
                },
                PropertyPredicate::Compare {
                    key: "ts".into(),
                    op: PropertyComparisonOp::Lte,
                    value: PropertyValue::Float(40.5),
                },
            ],
            &def,
        ),
        HashSet::from(["n-str-beta".into(), "n-str-empty".into(), "n-str-bool-lookalike".into(),])
    );

    // 8. Relaxed ReadView (`include_superseded = true`) surfaces superseded v1 (`n-sup` with state="gamma").
    let sup_view = ReadView { include_superseded: true, ..ReadView::default() };
    let sup_hits = run(
        vec![PropertyPredicate::Compare {
            key: "state".into(),
            op: PropertyComparisonOp::Ne,
            value: PropertyValue::String("alpha".into()),
        }],
        &sup_view,
    );
    assert!(
        sup_hits.contains("n-sup"),
        "relaxed include_superseded must evaluate inline JSON and surface superseded v1: {sup_hits:?}"
    );

    engine.close().unwrap();
}
