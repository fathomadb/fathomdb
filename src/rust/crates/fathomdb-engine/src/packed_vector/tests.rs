//! Path A Packed Vector Storage Acceptance & Property Tests (`PA-AC-01` .. `PA-AC-09`).

use super::*;
#[cfg(feature = "legacy-vec0-migrate")]
use crate::connection_runtime::register_sqlite_vec_extension;
#[cfg(feature = "legacy-vec0-migrate")]
use fathomdb_vector_simd::{
    cosine_distance_f32_le_bytes, hamming_distance, hamming_distance_portable,
    l2_distance_f32_le_bytes, quantize_binary_f32,
};
use fathomdb_vector_simd::{l2_distance_f32, l2_distance_sq8_blob, quantize_sq8};
use proptest::prelude::*;
use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, HashSet};
use tempfile::TempDir;

fn vec_to_le_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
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

    fn next_unit_vec(&mut self, dim: usize) -> Vec<f32> {
        let mut v: Vec<f32> = (0..dim)
            .map(|_| {
                let f = (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32;
                f * 2.0 - 1.0
            })
            .collect();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-8);
        for x in &mut v {
            *x /= norm;
        }
        v
    }
}

#[cfg(feature = "legacy-vec0-migrate")]
#[test]
fn pa_ac_01_simd_and_sqlite_vec_parity() {
    register_sqlite_vec_extension();
    let conn = Connection::open_in_memory().unwrap();

    for dim in [8usize, 16, 24, 64, 128, 384, 768] {
        let a: Vec<f32> = (0..dim)
            .map(|i| match i % 4 {
                0 => 0.0,
                1 => -0.0,
                2 => 0.42,
                _ => -0.37,
            })
            .collect();
        let b: Vec<f32> = (0..dim).map(|i| if i % 5 == 0 { 0.8 } else { -0.2 }).collect();

        let mut a_bin = vec![0u8; dim.div_ceil(8)];
        let mut b_bin = vec![0u8; dim.div_ceil(8)];
        quantize_binary_f32(&a, &mut a_bin);
        quantize_binary_f32(&b, &mut b_bin);

        let a_bytes = vec_to_le_bytes(&a);
        let b_bytes = vec_to_le_bytes(&b);

        let (sql_bin_a, sql_bin_b, sql_ham, sql_l2, sql_cos): (Vec<u8>, Vec<u8>, f64, f64, f64) =
            conn.query_row(
                "SELECT vec_quantize_binary(?1),
                        vec_quantize_binary(?2),
                        vec_distance_hamming(vec_quantize_binary(?1), vec_quantize_binary(?2)),
                        vec_distance_l2(?1, ?2),
                        vec_distance_cosine(?1, ?2)",
                rusqlite::params![a_bytes, b_bytes],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();

        assert_eq!(a_bin, sql_bin_a, "dim={dim} bin_a mismatch");
        assert_eq!(b_bin, sql_bin_b, "dim={dim} bin_b mismatch");
        assert_eq!(hamming_distance_portable(&a_bin, &b_bin), sql_ham as u32);
        assert_eq!(hamming_distance(&a_bin, &b_bin), sql_ham as u32);

        let l2 = l2_distance_f32(&a, &b);
        let l2_le = l2_distance_f32_le_bytes(&a_bytes, &b);
        assert!((l2 as f64 - sql_l2).abs() < 1e-4, "dim={dim}");
        assert!((l2_le as f64 - sql_l2).abs() < 1e-4, "dim={dim}");
        let cos = cosine_distance_f32_le_bytes(&a_bytes, &b).unwrap();
        assert!((cos - sql_cos).abs() < 1e-6, "dim={dim}");
    }
}

#[test]
fn pa_ac_02_rejects_nan_inf_duplicates_invalid_attrs_and_dim_mismatch() {
    let mut conn = Connection::open_in_memory().unwrap();
    assert!(matches!(
        PackedVectorStore::init_test_schema(&conn, 0, 64, QuantMode::Bin1F32),
        Err(PackedVecError::InvalidDimension(0))
    ));
    PackedVectorStore::init_test_schema(&conn, 8, 64, QuantMode::Bin1F32).unwrap();

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut tx = conn.transaction().unwrap();
        let mut v = vec![0.1f32; 8];
        v[4] = bad;
        let err = PackedVectorStore::upsert_batch(
            &mut tx,
            "default",
            "doc",
            &[PackedVecItem::active(1, &v)],
        )
        .unwrap_err();
        assert!(matches!(err, PackedVecError::NonFiniteInput { index: 4, .. }));

        let q_err = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter::default(),
            &v,
            10,
            5,
            false,
        )
        .unwrap_err();
        assert!(matches!(q_err, PackedVecError::NonFiniteInput { index: 4, .. }));
    }

    {
        let mut tx = conn.transaction().unwrap();
        let ok_v = vec![0.2f32; 8];
        PackedVectorStore::upsert_batch(
            &mut tx,
            "default",
            "doc",
            &[PackedVecItem::active(1, &ok_v)],
        )
        .unwrap();

        // Duplicate rowid in batch
        let err = PackedVectorStore::upsert_batch(
            &mut tx,
            "default",
            "doc",
            &[
                PackedVecItem::active(1, &ok_v),
                PackedVecItem::active(2, &ok_v),
                PackedVecItem::active(2, &ok_v),
            ],
        )
        .unwrap_err();
        assert!(matches!(err, PackedVecError::DuplicateRowId(2)));

        // Duplicate attr_key within one item
        let mut dup_attr = PackedVecItem::active(3, &ok_v);
        dup_attr.attrs = &[("k", "a"), ("k", "b")];
        assert!(matches!(
            PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[dup_attr]),
            Err(PackedVecError::InvalidInput(_))
        ));

        // Empty attr_key
        let mut empty_key = PackedVecItem::active(3, &ok_v);
        empty_key.attrs = &[("", "v")];
        assert!(matches!(
            PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[empty_key]),
            Err(PackedVecError::InvalidInput(_))
        ));

        // Oversized status (> u16::MAX; note attr values use u32 LE lengths and are tested in code2_*)
        let huge = "x".repeat(u16::MAX as usize + 1);
        let mut huge_status = PackedVecItem::active(3, &ok_v);
        huge_status.status = huge.as_str();
        assert!(matches!(
            PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[huge_status]),
            Err(PackedVecError::InvalidInput(_))
        ));

        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 1);
        tx.commit().unwrap();
    }

    let mut tx = conn.transaction().unwrap();
    let short = vec![0.1f32; 4];
    assert!(matches!(
        PackedVectorStore::upsert_batch(
            &mut tx,
            "default",
            "doc",
            &[PackedVecItem::active(1, &short)]
        ),
        Err(PackedVecError::DimensionMismatch { expected: 8, actual: 4 })
    ));
    assert!(matches!(
        PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter::default(),
            &short,
            10,
            5,
            false
        ),
        Err(PackedVecError::DimensionMismatch { expected: 8, actual: 4 })
    ));
}

#[cfg(feature = "legacy-vec0-migrate")]
#[test]
fn pa_ac_03_differential_oracle_vs_vec0_with_10k_corpus_filters_mean_and_edges() {
    register_sqlite_vec_extension();
    let mut vec0_conn = Connection::open_in_memory().unwrap();
    vec0_conn
        .execute_batch(
            "CREATE VIRTUAL TABLE vector_default USING vec0(
                embedding float[64],
                embedding_bin bit[64],
                source_type TEXT partition key,
                kind TEXT,
                created_at INTEGER,
                status TEXT,
                lifecycle INTEGER,
                valid_from INTEGER,
                valid_until INTEGER,
                scope TEXT,
                chunk_size=64
             );",
        )
        .unwrap();

    let mut path_a_conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&path_a_conn, 64, DEFAULT_CHUNK_ROWS, QuantMode::Bin1F32)
        .unwrap();

    let mut rng = SplitMix64(0x1234_5678_9abc_def0);
    let offset: Vec<f32> = (0..64).map(|i| if i % 2 == 0 { 0.45 } else { -0.35 }).collect();
    let scopes = ["default", "work", "personal"];
    let kinds = ["doc", "note", "edge_fact"];

    type SeedRow = (i64, Vec<f32>, u8, i64, i64, i64, &'static str);
    let mut items_by_sk: BTreeMap<(&str, &str), Vec<SeedRow>> = BTreeMap::new();
    let mut mean_acc = vec![0.0f64; 64];
    const TOTAL_ROWS: i64 = 10_000;

    let mut raw_vecs = Vec::with_capacity(TOTAL_ROWS as usize);
    for _ in 0..TOTAL_ROWS {
        let mut v = rng.next_unit_vec(64);
        for (j, x) in v.iter_mut().enumerate() {
            *x = (*x * 0.25) + offset[j];
            mean_acc[j] += *x as f64;
        }
        raw_vecs.push(v);
    }
    let mean_vec: Vec<f32> = mean_acc.iter().map(|s| (*s / TOTAL_ROWS as f64) as f32).collect();
    let mean_bytes = vec_to_le_bytes(&mean_vec);

    {
        let vtx = vec0_conn.transaction().unwrap();
        let mut stmt = vtx
            .prepare(
                "INSERT INTO vector_default(
                    rowid, embedding, embedding_bin, source_type, kind,
                    created_at, status, lifecycle, valid_from, valid_until, scope
                 ) VALUES (?1, ?2, vec_quantize_binary(vec_sub(?2, ?10)), ?3, ?4, ?5, ?11, ?6, ?7, ?8, ?9)",
            )
            .unwrap();

        for (idx, vec) in raw_vecs.into_iter().enumerate() {
            let i = (idx + 1) as i64;
            let scope = scopes[(i as usize) % scopes.len()];
            let kind = kinds[((i as usize) / 3) % kinds.len()];
            let source_type = if kind == "edge_fact" { "edge_fact" } else { "article" };
            let status = if i % 13 == 0 { "pinned" } else { "" };
            let lifecycle = match i % 20 {
                0 => 1u8,
                1 => 2u8,
                2 => 3u8,
                _ => 0u8,
            };
            let (vf, vu) = if i % 7 == 0 {
                vector_validity_bounds(Some(500), None)
            } else if i % 11 == 0 {
                vector_validity_bounds(None, Some(201))
            } else {
                vector_validity_bounds(None, Some(1_001))
            };
            let created_at = i;
            stmt.execute(rusqlite::params![
                i,
                vec_to_le_bytes(&vec),
                source_type,
                kind,
                created_at,
                lifecycle as i64,
                vf,
                vu,
                scope,
                mean_bytes.as_slice(),
                status
            ])
            .unwrap();
            items_by_sk
                .entry((scope, kind))
                .or_default()
                .push((i, vec, lifecycle, vf, vu, created_at, status));
        }
        drop(stmt);
        vtx.commit().unwrap();
    }

    {
        let mut ptx = path_a_conn.transaction().unwrap();
        for ((scope, kind), rows) in &items_by_sk {
            let items: Vec<PackedVecItem<'_>> = rows
                .iter()
                .map(|(id, v, lc, vf, vu, ca, st)| PackedVecItem {
                    rowid: *id,
                    vector: v.as_slice(),
                    lifecycle: *lc,
                    valid_from: *vf,
                    valid_until: *vu,
                    created_at: *ca,
                    status: st,
                    attrs: &[],
                })
                .collect();
            PackedVectorStore::upsert_batch(&mut ptx, scope, kind, &items).unwrap();
        }
        PackedVectorStore::set_mean_and_requantize(&mut ptx, Some(&mean_vec)).unwrap();
        let rep = PackedVectorStore::verify_integrity(&ptx).unwrap();
        assert_eq!(rep.live_rows, TOTAL_ROWS as usize);
        assert_eq!(rep.dead_slots, 0);
        assert_eq!(
            PackedVectorStore::get_point_metadata(&ptx, 13).unwrap(),
            Some((13, "pinned".to_string()))
        );
        ptx.commit().unwrap();
    }

    for qi in 0..70 {
        let mut q = rng.next_unit_vec(64);
        for (j, x) in q.iter_mut().enumerate() {
            *x = (*x * 0.25) + offset[j];
        }
        let q_bytes = vec_to_le_bytes(&q);
        let q_centered: Vec<f32> = q.iter().zip(mean_vec.iter()).map(|(a, m)| a - m).collect();
        let q_centered_bytes = vec_to_le_bytes(&q_centered);

        let (
            scopes_opt,
            kind_opt,
            status_opt,
            edge_now,
            out_of_win,
            inc_inact,
            inc_sup,
            created_after,
        ) = match qi % 7 {
            0 => (None, None, None, 300i64, false, false, false, None),
            1 => {
                (Some(&["work"][..]), Some("note"), None, 300i64, false, false, false, Some(5_000))
            }
            2 => (Some(&["personal"][..]), None, None, 600i64, false, true, false, None),
            3 => (None, Some("edge_fact"), None, 400i64, true, false, true, None),
            4 => {
                (Some(&["default", "work"][..]), None, None, 300i64, true, true, true, Some(9_000))
            }
            5 => (None, None, Some("pinned"), 300i64, false, false, false, None),
            _ => (Some(&["work"][..]), Some("doc"), None, 150i64, false, true, true, None),
        };

        let mut where_parts = Vec::new();
        if let Some(slist) = scopes_opt {
            let quoted: Vec<String> = slist.iter().map(|s| format!("'{s}'")).collect();
            where_parts.push(format!("scope IN ({})", quoted.join(",")));
        }
        if let Some(k) = kind_opt {
            where_parts.push(format!("kind='{k}'"));
        }
        if let Some(st) = status_opt {
            where_parts.push(format!("status='{st}'"));
        }
        if let Some(ca) = created_after {
            where_parts.push(format!("created_at>={ca}"));
        }
        match (inc_sup, inc_inact) {
            (false, false) => where_parts.push("lifecycle=0".into()),
            (false, true) => where_parts.push("lifecycle IN (0,1)".into()),
            (true, false) => where_parts.push("lifecycle IN (0,2)".into()),
            (true, true) => where_parts.push("lifecycle IN (0,1,2,3)".into()),
        }
        let base_filter = where_parts.join(" AND ");
        let temporal = format!("valid_from<={edge_now} AND valid_until>={edge_now}");
        let knn = |extra: &str| {
            format!(
                "SELECT rowid, distance FROM vector_default
                 WHERE embedding_bin MATCH vec_quantize_binary(?1) AND {base_filter}{extra}
                 ORDER BY distance LIMIT 192"
            )
        };
        let candidates = if out_of_win {
            let nodes = knn(" AND kind!='edge_fact'");
            let edges = knn(&format!(" AND kind='edge_fact' AND {temporal}"));
            format!(
                "SELECT rowid FROM (SELECT * FROM ({nodes}) UNION ALL SELECT * FROM ({edges})) \
                 ORDER BY distance LIMIT 192"
            )
        } else {
            knn(&format!(" AND {temporal}"))
        };
        let sql = format!(
            "WITH candidates AS ({candidates})
             SELECT c.rowid, vec_distance_l2(v.embedding, ?2) AS l2, vec_distance_cosine(v.embedding, ?2) AS cos
             FROM candidates c JOIN vector_default v ON v.rowid=c.rowid
             ORDER BY l2, c.rowid LIMIT 10"
        );

        let v_hits: Vec<(i64, f64, f64)> = {
            let mut stmt = vec0_conn.prepare(&sql).unwrap();
            stmt.query_map(
                rusqlite::params![q_centered_bytes.as_slice(), q_bytes.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
        };

        let ptx = path_a_conn.transaction().unwrap();
        let p_hits = PackedVectorStore::search_filtered_with_explain(
            &ptx,
            &PackedSearchFilter {
                scopes: scopes_opt,
                kind: kind_opt,
                source_type: None,
                status: status_opt,
                attr_predicates: &[],
                edge_now,
                include_out_of_window: out_of_win,
                include_inactive: inc_inact,
                include_superseded: inc_sup,
                created_after,
            },
            &q,
            192,
            10,
            true,
        )
        .unwrap();
        ptx.commit().unwrap();

        let v_ids: Vec<i64> = v_hits.iter().map(|(id, _, _)| *id).collect();
        let p_ids: Vec<i64> = p_hits.iter().map(|h| h.rowid).collect();
        if p_ids != v_ids {
            let max_v_ham: f64 = vec0_conn
                .query_row(
                    &format!(
                        "WITH c AS ({candidates})
                         SELECT MAX(vec_distance_hamming(v.embedding_bin, vec_quantize_binary(?1)))
                         FROM c JOIN vector_default v ON v.rowid = c.rowid"
                    ),
                    [q_centered_bytes.as_slice()],
                    |r| r.get(0),
                )
                .unwrap();
            let v_set: HashSet<i64> = v_ids.iter().copied().collect();
            for ph in &p_hits {
                if !v_set.contains(&ph.rowid) {
                    let h: f64 = vec0_conn
                        .query_row(
                            "SELECT vec_distance_hamming(embedding_bin, vec_quantize_binary(?1))
                             FROM vector_default WHERE rowid = ?2",
                            rusqlite::params![q_centered_bytes.as_slice(), ph.rowid],
                            |r| r.get(0),
                        )
                        .unwrap();
                    assert!(
                        (h - max_v_ham).abs() < 1e-9,
                        "query {qi}: rowid {} not in vec0 top-10 and hamming {h} != boundary {max_v_ham}",
                        ph.rowid
                    );
                }
            }
        } else {
            for ((_, vd, vcos), ph) in v_hits.iter().zip(p_hits.iter()) {
                assert!((ph.l2_distance as f64 - *vd).abs() < 1e-4);
                assert!((ph.cosine_distance.unwrap() - *vcos).abs() < 1e-5);
            }
        }
    }

    let q = rng.next_unit_vec(64);
    let ptx = path_a_conn.transaction().unwrap();
    assert!(PackedVectorStore::search_filtered_with_explain(
        &ptx,
        &PackedSearchFilter::default(),
        &q,
        192,
        0,
        false
    )
    .unwrap()
    .is_empty());
}

#[test]
fn pa_ac_04_tail_append_eligibility_bounded_compaction_gdpr_canary_and_rollback() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("pa_ac_04.sqlite");
    let mut conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;").unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, DEFAULT_CHUNK_ROWS, QuantMode::Bin1F32).unwrap();

    let mut rng = SplitMix64(0xaaaa_bbbb);
    for id in 1..=100i64 {
        let v = rng.next_unit_vec(16);
        let mut tx = conn.transaction().unwrap();
        PackedVectorStore::upsert_batch(
            &mut tx,
            "default",
            "doc",
            &[PackedVecItem::active(id, &v)],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    let chunk_count: i64 =
        conn.query_row("SELECT count(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0)).unwrap();
    assert_eq!(chunk_count, 1, "single-row writes must tail-append into open 256-row chunk");

    // Rolled-back transaction leaves zero trace.
    {
        let mut tx = conn.transaction().unwrap();
        let v = vec![1.0f32; 16];
        PackedVectorStore::upsert_batch(
            &mut tx,
            "default",
            "doc",
            &[PackedVecItem::active(101, &v)],
        )
        .unwrap();
        tx.rollback().unwrap();
    }

    // GDPR canary in both f32 payload and status string.
    let canary_val: f32 = 123.456_79;
    let canary_vec = vec![canary_val; 16];
    let canary_bytes = canary_val.to_le_bytes();
    let canary_status = "GDPR_STATUS_CANARY_9911";
    {
        let mut tx = conn.transaction().unwrap();
        let mut item = PackedVecItem::active(50, &canary_vec);
        item.status = canary_status;
        PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[item]).unwrap();

        let hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter {
                scopes: Some(&["default"]),
                kind: Some("doc"),
                include_out_of_window: true,
                include_inactive: true,
                include_superseded: true,
                ..Default::default()
            },
            &canary_vec,
            50,
            5,
            false,
        )
        .unwrap();
        assert_eq!(hits[0].rowid, 50);

        PackedVectorStore::update_eligibility_for_rowid(&mut tx, 50, 2, i64::MIN, i64::MAX)
            .unwrap();
        let active_hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter { scopes: Some(&["default"]), ..Default::default() },
            &canary_vec,
            50,
            10,
            false,
        )
        .unwrap();
        assert!(active_hits.iter().all(|h| h.rowid != 50));
        tx.commit().unwrap();
    }

    // Add a second scope chunk to test bounded compaction (`max_chunks = Some(1)`).
    {
        let mut tx = conn.transaction().unwrap();
        for id in 201..=210i64 {
            let v = rng.next_unit_vec(16);
            PackedVectorStore::upsert_batch(
                &mut tx,
                "other",
                "doc",
                &[PackedVecItem::active(id, &v)],
            )
            .unwrap();
        }
        for id in 201..=205i64 {
            assert!(PackedVectorStore::delete_rowid(&mut tx, id).unwrap());
        }
        assert!(PackedVectorStore::delete_rowid(&mut tx, 50).unwrap());
        for id in 1..=49i64 {
            assert!(PackedVectorStore::delete_rowid(&mut tx, id).unwrap());
        }
        // Bounded to 1 chunk first, then compact remaining.
        let r1 = PackedVectorStore::compact_dead_chunks(&mut tx, 1, 4, Some(1)).unwrap();
        assert_eq!(r1, 1);
        let r2 = PackedVectorStore::compact_dead_chunks(&mut tx, 1, 4, None).unwrap();
        assert_eq!(r2, 1);
        let rep = PackedVectorStore::verify_integrity(&tx).unwrap();
        assert_eq!(rep, IntegrityReport { chunk_count: 2, live_rows: 55, dead_slots: 0 });
        tx.commit().unwrap();
    }
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;").unwrap();
    drop(conn);

    let main_bytes = std::fs::read(&db_path).unwrap();
    assert!(
        !main_bytes.windows(4).any(|w| w == canary_bytes.as_slice()),
        "GDPR f32 canary bytes survived deletion + wal_checkpoint(TRUNCATE) + VACUUM"
    );
    assert!(
        !main_bytes.windows(canary_status.len()).any(|w| w == canary_status.as_bytes()),
        "GDPR status canary survived deletion + wal_checkpoint(TRUNCATE) + VACUUM"
    );
}

#[test]
fn pa_ac_05_corruption_fail_closed_and_chunked_integrity_check() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, 4, QuantMode::Bin1F32).unwrap();

    let mut rng = SplitMix64(0x4242);
    {
        let mut tx = conn.transaction().unwrap();
        let vecs: Vec<(i64, Vec<f32>)> =
            (1..=10i64).map(|id| (id, rng.next_unit_vec(16))).collect();
        let items: Vec<PackedVecItem<'_>> =
            vecs.iter().map(|(id, v)| PackedVecItem::active(*id, v.as_slice())).collect();
        PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &items).unwrap();
        tx.commit().unwrap();
    }
    let q = rng.next_unit_vec(16);

    // Resumable bounded verify_integrity_chunked pagination from None (`i64::MIN`).
    {
        let tx = conn.transaction().unwrap();
        let p1 = PackedVectorStore::verify_integrity_chunked(&tx, None, 4).unwrap();
        assert!(p1.next_after_chunk_id.is_some());
        let p2 =
            PackedVectorStore::verify_integrity_chunked(&tx, p1.next_after_chunk_id, 4).unwrap();
        assert!(p2.next_after_chunk_id.is_some());
        let p3 =
            PackedVectorStore::verify_integrity_chunked(&tx, p2.next_after_chunk_id, 4).unwrap();
        assert!(p3.next_after_chunk_id.is_none());
        assert_eq!(p1.report.live_rows + p2.report.live_rows + p3.report.live_rows, 10);
    }

    // Stray _fathomdb_vector_chunk_sq8 row under Bin1F32 rejected by verify_integrity.
    {
        let tx = conn.transaction().unwrap();
        tx.execute(
            "INSERT INTO _fathomdb_vector_chunk_sq8(chunk_id, sq8_blob) VALUES (1, zeroblob(96))",
            [],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptMeta(_))
        ));
        tx.rollback().unwrap();
    }

    // Corrupt chunk_id <= 0 (e.g. chunk_id = -5) is still scanned & validated when starting at None.
    {
        let tx = conn.transaction().unwrap();
        tx.execute(
            "UPDATE _fathomdb_vector_chunks SET chunk_id = -5, live_count = 0 WHERE chunk_id = 1",
            [],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { chunk_id: -5, .. })
        ));
        tx.rollback().unwrap();
    }

    // Corrupt row_count = i64::MAX / -1 / 0 / 5.
    for bad_rc in [i64::MAX, -1, 0, 5] {
        let tx = conn.transaction().unwrap();
        tx.execute(
            "UPDATE _fathomdb_vector_chunks SET row_count = ?1 WHERE chunk_id = 1",
            [bad_rc],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::search_filtered_with_explain(
                &tx,
                &PackedSearchFilter {
                    include_out_of_window: true,
                    include_inactive: true,
                    include_superseded: true,
                    ..Default::default()
                },
                &q,
                10,
                5,
                false
            ),
            Err(PackedVecError::CorruptChunk { .. })
        ));
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { .. })
        ));
        tx.rollback().unwrap();
    }

    // Widened zone map caught by tight zone-map equality.
    {
        let mut tx = conn.transaction().unwrap();
        for id in 1..=4i64 {
            PackedVectorStore::update_eligibility_for_rowid(&mut tx, id, 0, 100, 200).unwrap();
        }
        tx.execute(
            "UPDATE _fathomdb_vector_chunks SET max_valid_until = ?1 WHERE chunk_id = 1",
            [i64::MAX],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }

    // Missing _fathomdb_vector_row_loc fails closed and rolls back compact_dead_chunks SAVEPOINT.
    {
        let mut tx = conn.transaction().unwrap();
        PackedVectorStore::delete_rowid(&mut tx, 1).unwrap();
        tx.execute("DELETE FROM _fathomdb_vector_row_loc WHERE rowid = 2", []).unwrap();
        assert!(matches!(
            PackedVectorStore::compact_dead_chunks(&mut tx, 1, 4, None),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }

    // Non-zeroed dead slot caught by verify_integrity.
    {
        let mut tx = conn.transaction().unwrap();
        PackedVectorStore::delete_rowid(&mut tx, 1).unwrap();
        tx.commit().unwrap();
    }
    // Corrupt _fathomdb_vector_row_loc pointing rowid 2 to another rowid's slot (or dead slot)
    // must fail closed without clobbering the target slot.
    {
        let mut tx = conn.transaction().unwrap();
        // Point rowid 2 at slot 2 (which holds rowid 3).
        tx.execute("UPDATE _fathomdb_vector_row_loc SET slot = 2 WHERE rowid = 2", []).unwrap();
        assert!(matches!(
            PackedVectorStore::delete_rowid(&mut tx, 2),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        assert!(matches!(
            PackedVectorStore::update_eligibility_for_rowid(&mut tx, 2, 1, 0, 10),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        assert!(matches!(
            PackedVectorStore::update_attrs_for_rowid(&mut tx, 2, &[("k", "v")]),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        // Point rowid 2 at dead slot 0 (inactive) -> delete must also fail closed.
        tx.execute("UPDATE _fathomdb_vector_row_loc SET slot = 0 WHERE rowid = 2", []).unwrap();
        assert!(matches!(
            PackedVectorStore::delete_rowid(&mut tx, 2),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }
    // Huge top_k_bit / final_limit must not panic or overflow capacity/arithmetic.
    {
        let tx = conn.transaction().unwrap();
        let hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter {
                include_out_of_window: true,
                include_inactive: true,
                include_superseded: true,
                ..Default::default()
            },
            &q,
            usize::MAX,
            usize::MAX,
            false,
        )
        .unwrap();
        assert_eq!(hits.len(), 9);
    }
    {
        let tx = conn.transaction().unwrap();
        let mut blob: Vec<u8> = tx
            .query_row("SELECT bin_blob FROM _fathomdb_vector_chunks WHERE chunk_id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        blob[0] = 0xff;
        tx.execute(
            "UPDATE _fathomdb_vector_chunks SET bin_blob = ?1 WHERE chunk_id = 1",
            [blob.as_slice()],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { .. })
        ));
        tx.rollback().unwrap();
    }
    // Non-NULL quant_factors_blob under Bin1F32 and empty kind/source_type must fail verify_integrity.
    {
        let tx = conn.transaction().unwrap();
        tx.execute(
            "UPDATE _fathomdb_vector_chunks SET quant_factors_blob = X'01020304' WHERE chunk_id = 1",
            [],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }
    {
        let tx = conn.transaction().unwrap();
        tx.execute("UPDATE _fathomdb_vector_chunks SET kind = '' WHERE chunk_id = 1", []).unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }
    {
        let tx = conn.transaction().unwrap();
        tx.execute("UPDATE _fathomdb_vector_chunks SET source_type = '' WHERE chunk_id = 1", [])
            .unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }
}

#[test]
fn open_chunk_probe_uses_covering_index_without_temp_btree() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, 4, QuantMode::Bin1F32).unwrap();
    {
        let mut tx = conn.transaction().unwrap();
        let v = vec![0.5f32; 16];
        for id in 1..=10i64 {
            PackedVectorStore::upsert_batch(
                &mut tx,
                "default",
                "doc",
                &[PackedVecItem::active(id, &v)],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let mut stmt = conn
        .prepare(
            "EXPLAIN QUERY PLAN
             SELECT MAX(chunk_id)
             FROM _fathomdb_vector_chunks
             WHERE scope = ?1 AND kind = ?2 AND source_type = ?3 AND row_count < ?4",
        )
        .unwrap();
    let plan: Vec<String> = stmt
        .query_map(rusqlite::params!["default", "doc", "article", 4i64], |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let joined = plan.join(" | ");
    assert!(
        joined.contains("COVERING INDEX _fathomdb_vector_chunks_open_idx"),
        "expected covering index _fathomdb_vector_chunks_open_idx in query plan, got: {joined}"
    );
    assert!(
        !joined.contains("TEMP B-TREE"),
        "open-chunk lookup must not use TEMP B-TREE, got: {joined}"
    );
}

#[test]
fn pa_ac_06_readonly_open_mvcc_snapshot_and_vacuum_into() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("pa_ac_06.sqlite");
    let backup_path = dir.path().join("pa_ac_06_backup.sqlite");

    let mut writer = Connection::open(&db_path).unwrap();
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;").unwrap();
    PackedVectorStore::init_test_schema(&writer, 32, 64, QuantMode::Bin1F32).unwrap();

    let mut rng = SplitMix64(0x7777);
    {
        let mut tx = writer.transaction().unwrap();
        let vecs: Vec<(i64, Vec<f32>)> =
            (1..=50i64).map(|id| (id, rng.next_unit_vec(32))).collect();
        let items: Vec<PackedVecItem<'_>> =
            vecs.iter().map(|(id, v)| PackedVecItem::active(*id, v.as_slice())).collect();
        PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &items).unwrap();
        tx.commit().unwrap();
    }

    let mut reader =
        Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    reader.execute_batch("PRAGMA query_only = ON;").unwrap();
    let rtx = reader.transaction().unwrap();
    let q = rng.next_unit_vec(32);
    let open_filter = PackedSearchFilter {
        include_out_of_window: true,
        include_inactive: true,
        include_superseded: true,
        ..Default::default()
    };
    let before =
        PackedVectorStore::search_filtered_with_explain(&rtx, &open_filter, &q, 100, 10, false)
            .unwrap();

    {
        let mut wtx = writer.transaction().unwrap();
        let vecs: Vec<(i64, Vec<f32>)> =
            (51..=100i64).map(|id| (id, rng.next_unit_vec(32))).collect();
        let items: Vec<PackedVecItem<'_>> =
            vecs.iter().map(|(id, v)| PackedVecItem::active(*id, v.as_slice())).collect();
        PackedVectorStore::upsert_batch(&mut wtx, "default", "doc", &items).unwrap();
        wtx.commit().unwrap();
    }

    let during =
        PackedVectorStore::search_filtered_with_explain(&rtx, &open_filter, &q, 100, 10, false)
            .unwrap();
    assert_eq!(before, during);
    assert!(during.iter().all(|h| h.rowid <= 50));
    rtx.commit().unwrap();

    writer.execute("VACUUM INTO ?1", [backup_path.to_str().unwrap()]).unwrap();
    let mut backup = Connection::open(&backup_path).unwrap();
    let btx = backup.transaction().unwrap();
    assert_eq!(PackedVectorStore::verify_integrity(&btx).unwrap().live_rows, 100);
}

#[test]
fn pa_ac_07_sibling_chunk_sq8_rerank_compaction_gdpr_and_integrity() {
    // 1. Default Bin1F32 leaves _fathomdb_vector_chunk_sq8 strictly empty.
    {
        let mut conn = Connection::open_in_memory().unwrap();
        PackedVectorStore::init_test_schema(&conn, 16, 4, QuantMode::Bin1F32).unwrap();
        let mut tx = conn.transaction().unwrap();
        let v = vec![0.5f32; 16];
        PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[PackedVecItem::active(1, &v)])
            .unwrap();
        let sq8_rows: i64 = tx
            .query_row("SELECT count(*) FROM _fathomdb_vector_chunk_sq8", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sq8_rows, 0);
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 1);
    }

    // 2. Opt-in Bin1Sq8F32 packs SQ8 into sibling _fathomdb_vector_chunk_sq8.
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("pa_ac_07_sq8.sqlite");
    let mut conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;").unwrap();
    let dim = 32usize;
    let chunk_rows = 4usize;
    PackedVectorStore::init_test_schema(&conn, dim, chunk_rows, QuantMode::Bin1Sq8F32).unwrap();

    let mut rng = SplitMix64(0x9001);
    let mut stored_vecs: BTreeMap<i64, Vec<f32>> = BTreeMap::new();
    // Insert 80 rows via mixed tail-append and multi-chunk batch (80 rows -> 20 chunks of 4)
    // so Stage 1 (top_k_bit=64) -> Stage 2 (sq8_keep=32) -> Stage 3 (final_limit=5) genuinely prunes.
    {
        let mut tx = conn.transaction().unwrap();
        for id in 1..=3i64 {
            let v = rng.next_unit_vec(dim);
            PackedVectorStore::upsert_batch(
                &mut tx,
                "default",
                "doc",
                &[PackedVecItem::active(id, &v)],
            )
            .unwrap();
            stored_vecs.insert(id, v);
        }
        let batch_vecs: Vec<(i64, Vec<f32>)> =
            (4..=80i64).map(|id| (id, rng.next_unit_vec(dim))).collect();
        let batch_items: Vec<PackedVecItem<'_>> =
            batch_vecs.iter().map(|(id, v)| PackedVecItem::active(*id, v.as_slice())).collect();
        PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &batch_items).unwrap();
        for (id, v) in batch_vecs {
            stored_vecs.insert(id, v);
        }

        let sq8_chunks: i64 = tx
            .query_row("SELECT count(*) FROM _fathomdb_vector_chunk_sq8", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sq8_chunks, 20);
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 80);

        // set_mean_and_requantize rewrites bin_blob only; SQ8 stays uncentered & passes integrity.
        let mean = rng.next_unit_vec(dim);
        PackedVectorStore::set_mean_and_requantize(&mut tx, Some(&mean)).unwrap();
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 80);

        // Search via chunk-grouped SQ8 rerank (64 -> 32 -> 5) and verify exact match vs 3-stage oracle.
        let q = rng.next_unit_vec(dim);
        let filter = PackedSearchFilter {
            include_out_of_window: true,
            include_inactive: true,
            include_superseded: true,
            ..Default::default()
        };
        let top_k_bit = 64usize;
        let final_limit = 5usize;
        let sq8_keep = final_limit.saturating_mul(4).max(32).min(top_k_bit);
        assert_eq!(sq8_keep, 32);
        let hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &filter,
            &q,
            top_k_bit,
            final_limit,
            true,
        )
        .unwrap();
        assert_eq!(hits.len(), final_limit);

        let bin_bytes = dim.div_ceil(8);
        let mut q_bin = vec![0u8; bin_bytes];
        quantize_binary_centered_f32(&q, &mean, &mut q_bin);
        let mut oracle_bit: Vec<(i64, u32)> = stored_vecs
            .iter()
            .map(|(&id, v)| {
                let mut vb = vec![0u8; bin_bytes];
                quantize_binary_centered_f32(v, &mean, &mut vb);
                (id, fathomdb_vector_simd::hamming_distance(&vb, &q_bin))
            })
            .collect();
        oracle_bit.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        oracle_bit.truncate(top_k_bit);

        let mut oracle_sq8: Vec<(i64, f32)> = oracle_bit
            .into_iter()
            .map(|(id, _)| {
                let mut blob = Vec::new();
                quantize_sq8(&stored_vecs[&id], &mut blob);
                (id, l2_distance_sq8_blob(&blob, &q).unwrap())
            })
            .collect();
        oracle_sq8.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        oracle_sq8.truncate(sq8_keep);

        let mut oracle_f32: Vec<(i64, f32)> = oracle_sq8
            .into_iter()
            .map(|(id, _)| (id, l2_distance_f32(&stored_vecs[&id], &q)))
            .collect();
        oracle_f32.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        oracle_f32.truncate(final_limit);
        let expected_ids: Vec<i64> = oracle_f32.iter().map(|(id, _)| *id).collect();
        let actual_ids: Vec<i64> = hits.iter().map(|h| h.rowid).collect();
        assert_eq!(actual_ids, expected_ids);
        assert!(hits.iter().all(|h| h.cosine_distance.is_some()));

        // Search with usize::MAX top_k_bit / final_limit under Bin1Sq8F32 must not overflow.
        let all_sq8 = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &filter,
            &q,
            usize::MAX,
            usize::MAX,
            false,
        )
        .unwrap();
        assert_eq!(all_sq8.len(), 80);

        // score_preselected_rowids parity
        let pre =
            PackedVectorStore::score_preselected_rowids(&tx, &[2, 5, 9], &q, 2, true).unwrap();
        assert_eq!(pre.len(), 2);
        assert!(pre[0].l2_distance <= pre[1].l2_distance);
        assert!(pre.iter().all(|h| h.cosine_distance.is_some()));

        tx.commit().unwrap();
    }

    // Prove Stage-2 SQ8 truncation genuinely excludes candidates ranked > sq8_keep (33..=64)
    // from Stage-3 f32 reranking even when their exact f32 distance would rank #1.
    {
        let mut q = vec![0.0f32; dim];
        q[0] = 10.0;
        q[1] = -10.0;
        // Exact copy of q: f32 L2 = 0.0, but [min=-10, max=10] places 0.0 at 127.5 steps so
        // SQ8 rounding across 30 zero dims yields sq8_l2 ~= 0.2148.
        let target_vec = q.clone();
        // Decoys with [min=-10, max=9.921875] have scale = 10/128 exactly, placing 0.0 on
        // exact grid point 128 -> sq8_l2 = 0.078125 < 0.2148, while f32 L2 = 0.078125 > 0.0.
        let mut decoy_vec = vec![0.0f32; dim];
        decoy_vec[0] = 9.921875;
        decoy_vec[1] = -10.0;
        let filter = PackedSearchFilter {
            include_out_of_window: true,
            include_inactive: true,
            include_superseded: true,
            ..Default::default()
        };

        let run_mode = |mode: QuantMode| -> Vec<i64> {
            let mut c = Connection::open_in_memory().unwrap();
            PackedVectorStore::init_test_schema(&c, dim, 8, mode).unwrap();
            let mut tx = c.transaction().unwrap();
            let mut items_owned: Vec<(i64, Vec<f32>)> = Vec::with_capacity(40);
            items_owned.push((1, target_vec.clone()));
            for id in 2..=36i64 {
                items_owned.push((id, decoy_vec.clone()));
            }
            let items: Vec<PackedVecItem<'_>> = items_owned
                .iter()
                .map(|(id, v)| PackedVecItem::active(*id, v.as_slice()))
                .collect();
            PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &items).unwrap();
            let hits =
                PackedVectorStore::search_filtered_with_explain(&tx, &filter, &q, 64, 5, false)
                    .unwrap();
            hits.into_iter().map(|h| h.rowid).collect()
        };

        let bin1_ids = run_mode(QuantMode::Bin1F32);
        assert_eq!(bin1_ids[0], 1, "unpruned Bin1F32 must return exact-match target rowid=1 first");
        let sq8_ids = run_mode(QuantMode::Bin1Sq8F32);
        assert!(
            !sq8_ids.contains(&1),
            "Stage-2 SQ8 (sq8_keep=32) must prune target rowid=1 ranked #36 by SQ8; got {sq8_ids:?}"
        );
    }

    // Corruption detection for _fathomdb_vector_chunk_sq8.
    let q = rng.next_unit_vec(dim);
    let open_filter = PackedSearchFilter {
        include_out_of_window: true,
        include_inactive: true,
        include_superseded: true,
        ..Default::default()
    };
    {
        // Truncated sq8_blob
        let tx = conn.transaction().unwrap();
        tx.execute(
            "UPDATE _fathomdb_vector_chunk_sq8 SET sq8_blob = zeroblob(3) WHERE chunk_id = 1",
            [],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::search_filtered_with_explain(&tx, &open_filter, &q, 80, 5, false),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }
    {
        // Missing chunk_sq8 row
        let tx = conn.transaction().unwrap();
        tx.execute("DELETE FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = 1", []).unwrap();
        assert!(matches!(
            PackedVectorStore::search_filtered_with_explain(&tx, &open_filter, &q, 80, 5, false),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
        ));
        tx.rollback().unwrap();
    }
    {
        // Orphan extra chunk_sq8 row
        let tx = conn.transaction().unwrap();
        tx.execute(
            "INSERT INTO _fathomdb_vector_chunk_sq8(chunk_id, sq8_blob) VALUES (999, zeroblob(40))",
            [],
        )
        .unwrap();
        assert!(matches!(
            PackedVectorStore::verify_integrity(&tx),
            Err(PackedVecError::CorruptMeta(_))
        ));
        tx.rollback().unwrap();
    }

    // GDPR canary in SQ8 header + compaction cleanup of retired _fathomdb_vector_chunk_sq8 rows.
    let canary_min: f32 = 987.654_3;
    let canary_vec = vec![canary_min; dim];
    let canary_bytes = canary_min.to_le_bytes();
    {
        let mut tx = conn.transaction().unwrap();
        PackedVectorStore::upsert_batch(
            &mut tx,
            "default",
            "doc",
            &[PackedVecItem::active(1, &canary_vec)],
        )
        .unwrap();
        assert!(PackedVectorStore::delete_rowid(&mut tx, 1).unwrap());
        assert!(PackedVectorStore::delete_rowid(&mut tx, 2).unwrap());
        // Verify non-zeroed dead SQ8 slot is caught if tampered.
        {
            let sp = tx.savepoint().unwrap();
            let mut sq8_blob: Vec<u8> = sp
                .query_row(
                    "SELECT sq8_blob FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            sq8_blob[0] = 0x7f;
            sp.execute(
                "UPDATE _fathomdb_vector_chunk_sq8 SET sq8_blob = ?1 WHERE chunk_id = 1",
                [sq8_blob.as_slice()],
            )
            .unwrap();
            assert!(matches!(
                PackedVectorStore::verify_integrity(&sp),
                Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
            ));
            // Savepoint rolls back on drop.
        }
        let retired = PackedVectorStore::compact_dead_chunks(&mut tx, 1, 4, None).unwrap();
        assert!(retired >= 1);
        let rep = PackedVectorStore::verify_integrity(&tx).unwrap();
        assert_eq!(rep.live_rows, 78);
        assert_eq!(rep.dead_slots, 0);
        tx.commit().unwrap();
    }
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;").unwrap();
    drop(conn);
    let main_bytes = std::fs::read(&db_path).unwrap();
    assert!(
        !main_bytes.windows(4).any(|w| w == canary_bytes.as_slice()),
        "GDPR SQ8 canary bytes survived delete + compaction + vacuum"
    );
}

#[test]
fn pa_ac_08_dynamic_chunk_attrs_over_8_sparse_invariants_gdpr_and_integrity() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("pa_ac_08_attrs.sqlite");
    let mut conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;").unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, 16, QuantMode::Bin1F32).unwrap();

    let mut rng = SplitMix64(0x1357_2468);
    let keys: Vec<String> = (0..12).map(|i| format!("attr_{i:02}")).collect();

    // 1. Insert 8 rows with 12 concurrent Filterable attributes (> 8 vec0 limit),
    //    leaving row 8 with explicit present empty `""` on attr_00 and omitting `late_label`.
    let q = rng.next_unit_vec(16);
    {
        let mut tx = conn.transaction().unwrap();
        for id in 1..=8i64 {
            let v = rng.next_unit_vec(16);
            let mut pairs: Vec<(&str, String)> = Vec::new();
            for (k_idx, k) in keys.iter().enumerate() {
                if id == 8 && k_idx == 0 {
                    // Explicit present empty string "".
                    pairs.push((k.as_str(), String::new()));
                } else if id == 7 && k_idx == 0 {
                    // Strictly absent attr_00 on row 7!
                    continue;
                } else {
                    pairs.push((k.as_str(), format!("v{k_idx}_{}", id % 2)));
                }
            }
            let attr_refs: Vec<(&str, &str)> =
                pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let mut item = PackedVecItem::active(id, &v);
            item.attrs = &attr_refs;
            PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[item]).unwrap();
        }
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 8);

        // 2. Tail-append row 9 crossing the 8 -> 9 mask-byte boundary!
        //    Row 9 introduces `late_label` (not present in rows 1..=8) AND omits `attr_01..attr_11`
        //    (verifying BOTH late-key backfill AND omitted existing-key extension across mask byte!).
        let v9 = rng.next_unit_vec(16);
        let mut item9 = PackedVecItem::active(9, &v9);
        item9.attrs = &[("late_label", "erasure_canary_value"), ("attr_00", "only_nine")];
        PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[item9]).unwrap();
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 9);

        // Verify > 8 multi-attr conjunction (attr_00 + attr_09 + attr_11).
        let hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter {
                scopes: Some(&["default"]),
                attr_predicates: &[
                    PackedAttrPredicate::eq("attr_00", "v0_0"),
                    PackedAttrPredicate::eq("attr_09", "v9_0"),
                    PackedAttrPredicate::eq("attr_11", "v11_0"),
                ],
                ..Default::default()
            },
            &q,
            20,
            20,
            false,
        )
        .unwrap();
        let hit_ids: HashSet<i64> = hits.iter().map(|h| h.rowid).collect();
        assert_eq!(hit_ids, HashSet::from([2, 4, 6]));

        // Verify strict "" (present empty) vs absent distinction:
        // row 8 has attr_00 = Some(""), row 7 has attr_00 = None.
        let empty_hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter {
                scopes: Some(&["default"]),
                attr_predicates: &[PackedAttrPredicate::eq("attr_00", "")],
                ..Default::default()
            },
            &q,
            20,
            20,
            false,
        )
        .unwrap();
        assert_eq!(empty_hits.iter().map(|h| h.rowid).collect::<Vec<_>>(), vec![8]);

        // Verify late_label matches ONLY row 9.
        let late_hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter {
                scopes: Some(&["default"]),
                attr_predicates: &[PackedAttrPredicate::eq("late_label", "erasure_canary_value")],
                ..Default::default()
            },
            &q,
            20,
            20,
            false,
        )
        .unwrap();
        assert_eq!(late_hits.iter().map(|h| h.rowid).collect::<Vec<_>>(), vec![9]);

        // 3. update_attrs_for_rowid: introduce `late_update_key` on row 2, clear old keys on row 2.
        PackedVectorStore::update_attrs_for_rowid(
            &mut tx,
            2,
            &[("late_update_key", "updated_val"), ("attr_00", "v0_0")],
        )
        .unwrap();
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 9);
        let upd_hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter {
                scopes: Some(&["default"]),
                attr_predicates: &[PackedAttrPredicate::eq("late_update_key", "updated_val")],
                ..Default::default()
            },
            &q,
            20,
            20,
            false,
        )
        .unwrap();
        assert_eq!(upd_hits.iter().map(|h| h.rowid).collect::<Vec<_>>(), vec![2]);

        // 4. Corruption checks on _fathomdb_vector_chunk_attrs.
        {
            // Orphan attr row
            let sp = tx.savepoint().unwrap();
            sp.execute(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob)
                 VALUES (999, 'orphan', zeroblob(3))",
                [],
            )
            .unwrap();
            assert!(matches!(
                PackedVectorStore::verify_integrity(&sp),
                Err(PackedVecError::CorruptChunk { chunk_id: 999, .. })
            ));
        }
        {
            // Non-zero trailing padding bit in presence_mask (9 rows -> byte 1 bits 1..7 must be 0)
            let sp = tx.savepoint().unwrap();
            let mut blob: Vec<u8> = sp
                .query_row(
                    "SELECT values_blob FROM _fathomdb_vector_chunk_attrs
                     WHERE chunk_id = 1 AND attr_key = 'late_label'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            blob[1] |= 0b0000_0010;
            sp.execute(
                "UPDATE _fathomdb_vector_chunk_attrs SET values_blob = ?1
                 WHERE chunk_id = 1 AND attr_key = 'late_label'",
                [blob.as_slice()],
            )
            .unwrap();
            assert!(matches!(
                PackedVectorStore::verify_integrity(&sp),
                Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
            ));
        }
        {
            // Absent slot (bit 0) with non-zero length
            let sp = tx.savepoint().unwrap();
            let mut blob = vec![0u8; 2]; // 9 slots -> 2-byte mask, all bits 0
                                         // Slot 0 has len=1 ('a'), slots 1..9 have len=0
            blob.extend_from_slice(&1u32.to_le_bytes());
            blob.push(b'a');
            for _ in 1..9 {
                blob.extend_from_slice(&0u32.to_le_bytes());
            }
            sp.execute(
                "UPDATE _fathomdb_vector_chunk_attrs SET values_blob = ?1
                 WHERE chunk_id = 1 AND attr_key = 'late_label'",
                [blob.as_slice()],
            )
            .unwrap();
            assert!(matches!(
                PackedVectorStore::verify_integrity(&sp),
                Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
            ));
        }
        {
            // Non-UTF8 payload
            let sp = tx.savepoint().unwrap();
            let mut blob = vec![0x01u8, 0x00u8]; // slot 0 present
            blob.extend_from_slice(&1u32.to_le_bytes());
            blob.push(0xff);
            for _ in 1..9 {
                blob.extend_from_slice(&0u32.to_le_bytes());
            }
            sp.execute(
                "UPDATE _fathomdb_vector_chunk_attrs SET values_blob = ?1
                 WHERE chunk_id = 1 AND attr_key = 'late_label'",
                [blob.as_slice()],
            )
            .unwrap();
            assert!(matches!(
                PackedVectorStore::verify_integrity(&sp),
                Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
            ));
        }

        {
            // All-absent (unpruned empty) attr row must fail closed in verify_integrity.
            let sp = tx.savepoint().unwrap();
            let mut blob = vec![0u8; 2]; // 9 slots, all bits 0
            for _ in 0..9 {
                blob.extend_from_slice(&0u32.to_le_bytes());
            }
            sp.execute(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob)
                 VALUES (1, 'unpruned_empty', ?1)",
                [blob.as_slice()],
            )
            .unwrap();
            assert!(matches!(
                PackedVectorStore::verify_integrity(&sp),
                Err(PackedVecError::CorruptChunk { chunk_id: 1, .. })
            ));
        }

        // 5. Delete row 9 (zeroing PII canary), delete rows 1, 3, 5, compact chunk,
        //    and verify `late_label` is pruned completely after compaction!
        assert!(PackedVectorStore::delete_rowid(&mut tx, 9).unwrap());
        assert!(PackedVectorStore::delete_rowid(&mut tx, 1).unwrap());
        assert!(PackedVectorStore::delete_rowid(&mut tx, 3).unwrap());
        assert!(PackedVectorStore::delete_rowid(&mut tx, 5).unwrap());
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().dead_slots, 4);

        let retired = PackedVectorStore::compact_dead_chunks(&mut tx, 1, 4, None).unwrap();
        assert_eq!(retired, 1);
        let late_label_rows: i64 = tx
            .query_row(
                "SELECT count(*) FROM _fathomdb_vector_chunk_attrs WHERE attr_key = 'late_label'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(late_label_rows, 0, "empty attr key should be pruned on compaction");
        assert_eq!(PackedVectorStore::verify_integrity(&tx).unwrap().live_rows, 5);
        tx.commit().unwrap();
    }

    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;").unwrap();
    drop(conn);
    let main_bytes = std::fs::read(&db_path).unwrap();
    assert!(
        !main_bytes.windows("erasure_canary_value".len()).any(|w| w == b"erasure_canary_value"),
        "GDPR attr PII canary survived delete + compaction + vacuum"
    );
}

#[derive(Clone, Debug)]
enum StateOp {
    Upsert { id: i64, seed: u64, lc: u8, tag: Option<u8>, extra_key: bool },
    UpdateElig { id: i64, lc: u8, vf: i64, vu: i64 },
    UpdateAttrs { id: i64, tag: Option<u8>, extra_key: bool },
    Delete { id: i64 },
    Compact,
}

fn op_strategy() -> impl Strategy<Value = StateOp> {
    prop_oneof![
        (1i64..=16, any::<u64>(), 0u8..=3, prop::option::of(0u8..=2), any::<bool>()).prop_map(
            |(id, seed, lc, tag, extra_key)| StateOp::Upsert { id, seed, lc, tag, extra_key }
        ),
        (1i64..=16, 0u8..=3, -50i64..=50, 50i64..=150)
            .prop_map(|(id, lc, vf, vu)| StateOp::UpdateElig { id, lc, vf, vu }),
        (1i64..=16, prop::option::of(0u8..=2), any::<bool>())
            .prop_map(|(id, tag, extra_key)| StateOp::UpdateAttrs { id, tag, extra_key }),
        (1i64..=16).prop_map(|id| StateOp::Delete { id }),
        Just(StateOp::Compact),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn pa_ac_09_proptest_stateful_round_trip(
        use_sq8 in any::<bool>(),
        chunk_rows in 2usize..=10usize,
        ops in prop::collection::vec(op_strategy(), 1..40),
    ) {
        let mut conn = Connection::open_in_memory().unwrap();
        let qm = if use_sq8 { QuantMode::Bin1Sq8F32 } else { QuantMode::Bin1F32 };
        PackedVectorStore::init_test_schema(&conn, 16, chunk_rows, qm).unwrap();

        #[derive(Clone)]
        struct ModelRow {
            lc: u8,
            vf: i64,
            vu: i64,
            tag: Option<String>,
        }
        let mut model: BTreeMap<i64, ModelRow> = BTreeMap::new();

        let mut tx = conn.transaction().unwrap();
        for op in ops {
            match op {
                StateOp::Upsert { id, seed, lc, tag, extra_key } => {
                    let mut rng = SplitMix64(seed ^ (id as u64));
                    let v = rng.next_unit_vec(16);
                    let tag_s = tag.map(|t| if t == 0 { String::new() } else { format!("t{t}") });
                    let mut attrs: Vec<(&str, &str)> = Vec::new();
                    if let Some(ref ts) = tag_s {
                        attrs.push(("tag", ts.as_str()));
                    }
                    if extra_key {
                        attrs.push(("extra", "yes"));
                    }
                    let item = PackedVecItem {
                        rowid: id,
                        vector: &v,
                        lifecycle: lc,
                        valid_from: i64::MIN,
                        valid_until: i64::MAX,
                        created_at: id,
                        status: "",
                        attrs: &attrs,
                    };
                    PackedVectorStore::upsert_batch(&mut tx, "default", "doc", &[item]).unwrap();
                    model.insert(id, ModelRow { lc, vf: i64::MIN, vu: i64::MAX, tag: tag_s });
                }
                StateOp::UpdateElig { id, lc, vf, vu } => {
                    let res = PackedVectorStore::update_eligibility_for_rowid(&mut tx, id, lc, vf, vu);
                    if let Some(m) = model.get_mut(&id) {
                        res.unwrap();
                        m.lc = lc;
                        m.vf = vf;
                        m.vu = vu;
                    } else {
                        prop_assert!(matches!(res, Err(PackedVecError::NotFound(_))));
                    }
                }
                StateOp::UpdateAttrs { id, tag, extra_key } => {
                    let tag_s = tag.map(|t| if t == 0 { String::new() } else { format!("t{t}") });
                    let mut attrs: Vec<(&str, &str)> = Vec::new();
                    if let Some(ref ts) = tag_s {
                        attrs.push(("tag", ts.as_str()));
                    }
                    if extra_key {
                        attrs.push(("extra", "yes"));
                    }
                    let res = PackedVectorStore::update_attrs_for_rowid(&mut tx, id, &attrs);
                    if let Some(m) = model.get_mut(&id) {
                        res.unwrap();
                        m.tag = tag_s;
                    } else {
                        prop_assert!(matches!(res, Err(PackedVecError::NotFound(_))));
                    }
                }
                StateOp::Delete { id } => {
                    let deleted = PackedVectorStore::delete_rowid(&mut tx, id).unwrap();
                    prop_assert_eq!(deleted, model.remove(&id).is_some());
                }
                StateOp::Compact => {
                    let _ = PackedVectorStore::compact_dead_chunks(&mut tx, 1, 2, None).unwrap();
                }
            }
        }

        let rep = PackedVectorStore::verify_integrity(&tx).unwrap();
        prop_assert_eq!(rep.live_rows, model.len());

        // Verify filtered search returns exact set of eligible rowids with tag == Some("").
        let q = vec![0.25f32; 16];
        let hits = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &PackedSearchFilter {
                scopes: Some(&["default"]),
                attr_predicates: &[PackedAttrPredicate::eq("tag", "")],
                edge_now: 60,
                include_out_of_window: false,
                include_inactive: false,
                include_superseded: false,
                ..Default::default()
            },
            &q,
            64,
            64,
            false,
        )
        .unwrap();
        let actual: HashSet<i64> = hits.into_iter().map(|h| h.rowid).collect();
        let expected: HashSet<i64> = model
            .iter()
            .filter(|(_, m)| {
                m.lc == 0 && m.vf <= 60 && m.vu >= 60 && m.tag.as_deref() == Some("")
            })
            .map(|(&id, _)| id)
            .collect();
        prop_assert_eq!(actual, expected);
    }
}

#[test]
fn code2_long_filterable_attr_exceeding_u16_max_round_trips() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, 4, QuantMode::Bin1F32).unwrap();
    let mut tx = conn.transaction().unwrap();
    let long_val = format!("\u{1}{}", "x".repeat(70_000));
    let emb = vec![0.25f32; 16];
    PackedVectorStore::upsert_batch(
        &mut tx,
        "default",
        "note",
        &[PackedVecItem {
            rowid: 1,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 100,
            status: "active",
            vector: &emb,
            attrs: &[("long_key", long_val.as_str())],
        }],
    )
    .expect("u32 values_blob accepts >64KiB Filterable strings");
    let rep = PackedVectorStore::verify_integrity(&tx).expect("integrity clean");
    assert_eq!(rep.live_rows, 1);

    let hits = PackedVectorStore::search_filtered_with_explain(
        &tx,
        &PackedSearchFilter {
            scopes: Some(&["default"]),
            attr_predicates: &[PackedAttrPredicate::eq("long_key", long_val.as_str())],
            ..Default::default()
        },
        &emb,
        10,
        10,
        false,
    )
    .expect("search matches >64KiB attr");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rowid, 1);
}

#[test]
fn code3_load_meta_and_verify_reject_malformed_profile_without_oom() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, 4, QuantMode::Bin1F32).unwrap();
    let mut tx = conn.transaction().unwrap();

    // 1. dimension = i64::MAX must fail with CorruptMeta (never OOM in vec![0.0; dim]).
    {
        let sp = tx.savepoint().unwrap();
        sp.execute(
            "UPDATE _fathomdb_embedder_profiles SET dimension = ?1, mean_vec = NULL WHERE profile = 'default'",
            [i64::MAX],
        )
        .unwrap();
        assert!(matches!(PackedVectorStore::load_meta(&sp), Err(PackedVecError::CorruptMeta(_))));
        assert!(matches!(
            PackedVectorStore::verify_integrity(&sp),
            Err(PackedVecError::CorruptMeta(_))
        ));
    }
    // 2. chunk_rows > MAX_CHUNK_ROWS (4096) rejected.
    {
        let sp = tx.savepoint().unwrap();
        sp.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4097 WHERE profile = 'default'",
            [],
        )
        .unwrap();
        assert!(matches!(PackedVectorStore::load_meta(&sp), Err(PackedVecError::CorruptMeta(_))));
    }
    // 3. non-NULL model_blob under bin1_f32 rejected.
    {
        let sp = tx.savepoint().unwrap();
        sp.execute(
            "UPDATE _fathomdb_embedder_profiles SET model_blob = X'0102' WHERE profile = 'default'",
            [],
        )
        .unwrap();
        assert!(matches!(PackedVectorStore::load_meta(&sp), Err(PackedVecError::CorruptMeta(_))));
    }
    // 4. non-finite mean_vec rejected.
    {
        let sp = tx.savepoint().unwrap();
        let mut bad_mean = vec![0u8; 16 * 4];
        bad_mean[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        sp.execute(
            "UPDATE _fathomdb_embedder_profiles SET mean_vec = ?1 WHERE profile = 'default'",
            [bad_mean.as_slice()],
        )
        .unwrap();
        assert!(matches!(PackedVectorStore::load_meta(&sp), Err(PackedVecError::CorruptMeta(_))));
    }
}

#[test]
fn fvp_score_preselected_corrupt_cross_chunk_row_loc_and_dangling_chunk_fail_closed() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, 4, QuantMode::Bin1F32).unwrap();
    let mut tx = conn.transaction().unwrap();
    let v = vec![0.25f32; 16];
    PackedVectorStore::upsert_batch(&mut tx, "scope-a", "doc", &[PackedVecItem::active(1, &v)])
        .unwrap();
    PackedVectorStore::upsert_batch(&mut tx, "scope-b", "note", &[PackedVecItem::active(2, &v)])
        .unwrap();

    // 1. Corrupt row_loc slot pointing into a chunk excluded by `kind` MUST still fail closed
    //    (Refinement #1: validate_row_loc_slot before skipping on scopes/kind/source_type).
    {
        let sp = tx.savepoint().unwrap();
        sp.execute("UPDATE _fathomdb_vector_row_loc SET slot = 999 WHERE rowid = 2", []).unwrap();
        let filter = PackedSearchFilter {
            scopes: Some(&["scope-a"]),
            kind: Some("doc"),
            ..Default::default()
        };
        let res = PackedVectorStore::score_preselected_rowids_filtered(
            &sp,
            &[1, 2],
            &filter,
            &v,
            32,
            10,
            false,
        );
        assert!(
            matches!(res, Err(PackedVecError::CorruptChunk { .. })),
            "corrupt cross-chunk row_loc slot must fail closed with CorruptChunk, got {res:?}"
        );
    }

    // 2. Dangling row_loc.chunk_id pointing to a non-existent chunk MUST fail closed with CorruptChunk.
    {
        let sp = tx.savepoint().unwrap();
        sp.execute("UPDATE _fathomdb_vector_row_loc SET chunk_id = 99999 WHERE rowid = 1", [])
            .unwrap();
        let filter = PackedSearchFilter { scopes: Some(&["scope-a"]), ..Default::default() };
        let res = PackedVectorStore::score_preselected_rowids_filtered(
            &sp,
            &[1],
            &filter,
            &v,
            32,
            10,
            false,
        );
        assert!(
            matches!(res, Err(PackedVecError::CorruptChunk { chunk_id: 99999, .. })),
            "dangling row_loc.chunk_id must fail closed with CorruptChunk, got {res:?}"
        );
    }
}

#[test]
fn fvp_score_preselected_prunes_f32_reads_via_path_a_simd_and_matches_exact_small_sets() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 32, 64, QuantMode::Bin1F32).unwrap();
    let mut tx = conn.transaction().unwrap();

    // Insert 400 rows across 7 chunks (> 192).
    let mut items_vecs: Vec<Vec<f32>> = Vec::with_capacity(400);
    for i in 0..400usize {
        let mut v = vec![-1.0f32; 32];
        for slot in v.iter_mut().take((i % 32) + 1) {
            *slot = 1.0 + (i as f32) * 0.001;
        }
        items_vecs.push(v);
    }
    let items: Vec<PackedVecItem<'_>> =
        (0..400usize).map(|i| PackedVecItem::active((i + 1) as i64, &items_vecs[i])).collect();
    PackedVectorStore::upsert_batch(&mut tx, "", "doc", &items).unwrap();

    let query = vec![1.0f32; 32];
    let all_rowids: Vec<i64> = (1..=400).collect();

    // Small set (<= oversample_k): 100% exact f32 with zero Hamming eviction!
    let small_rowids: Vec<i64> = (2..=41).collect();
    let filter = PackedSearchFilter { scopes: Some(&[""]), ..Default::default() };
    let exact_small =
        PackedVectorStore::score_preselected_rowids(&tx, &small_rowids, &query, 10, true).unwrap();
    let pre_small = PackedVectorStore::score_preselected_rowids_filtered(
        &tx,
        &small_rowids,
        &filter,
        &query,
        192,
        10,
        true,
    )
    .unwrap();
    assert_eq!(pre_small, exact_small, "surviving <= oversample_k must be 100% exact f32");

    // Corrupt rowid 1's _fathomdb_vector_f32 (rowid 1 has only 1 positive bit out of 32 ->
    // worst Hamming distance = 31, so under 2-stage SIMD pruning with top_k_bit=32 it MUST
    // NOT even read rowid 1 from _fathomdb_vector_f32, proving SIMD pruning actually skipped f32!).
    tx.execute("UPDATE _fathomdb_vector_f32 SET embedding = X'00' WHERE rowid = 1", []).unwrap();

    let path_a_hits =
        PackedVectorStore::search_filtered_with_explain(&tx, &filter, &query, 32, 10, true)
            .expect("Path A top_k_bit=32 skips far Hamming outlier rowid 1");
    let pre_hits = PackedVectorStore::score_preselected_rowids_filtered(
        &tx,
        &all_rowids,
        &filter,
        &query,
        32,
        10,
        true,
    )
    .expect("two-stage SIMD score_preselected_rowids_filtered must prune far Hamming outlier rowid 1 before f32 read");
    assert_eq!(pre_hits.len(), 10);
    assert_eq!(
        pre_hits, path_a_hits,
        "score_preselected_rowids_filtered must match Path A search_filtered_with_explain bit-for-bit"
    );
}

#[test]
fn fvp_score_preselected_bin1_sq8_batched_row_loc_parity_and_corrupt_sq8_fail_closed() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 32, 64, QuantMode::Bin1Sq8F32).unwrap();
    let mut tx = conn.transaction().unwrap();

    // 615 rows spans 256+256+64+16+16+4+3 batches + duplicates + missing rowids.
    let mut vecs: Vec<Vec<f32>> = Vec::with_capacity(615);
    for i in 0..615usize {
        let mut v = vec![0.0f32; 32];
        for (d, slot) in v.iter_mut().enumerate() {
            let x = (((i * 31 + d * 17) % 101) as f32 - 50.0) / 50.0;
            *slot = x;
        }
        vecs.push(v);
    }
    let items: Vec<PackedVecItem<'_>> =
        (0..615usize).map(|i| PackedVecItem::active((i + 1) as i64, &vecs[i])).collect();
    PackedVectorStore::upsert_batch(&mut tx, "", "doc", &items).unwrap();

    // Pin a mean vector so centered binary quantization + uncentered SQ8/f32 are exercised together.
    let mean = vec![0.1f32; 32];
    PackedVectorStore::set_mean_and_requantize(&mut tx, Some(&mean)).unwrap();

    let query: Vec<f32> = (0..32).map(|d| if d % 2 == 0 { 0.8 } else { -0.4 }).collect();
    let filter = PackedSearchFilter { scopes: Some(&[""]), ..Default::default() };

    // Build shuffled input with duplicates and non-existent rowids.
    let mut input_rowids: Vec<i64> = (1..=615).rev().collect();
    input_rowids.extend([1, 42, 300, 615, 999_999, -5]);

    for explain_cosine in [false, true] {
        let path_a = PackedVectorStore::search_filtered_with_explain(
            &tx,
            &filter,
            &query,
            192,
            15,
            explain_cosine,
        )
        .unwrap();
        let pre = PackedVectorStore::score_preselected_rowids_filtered(
            &tx,
            &input_rowids,
            &filter,
            &query,
            192,
            15,
            explain_cosine,
        )
        .unwrap();
        assert_eq!(pre.len(), 15);
        assert_eq!(
            pre, path_a,
            "Bin1Sq8F32 preselected (explain_cosine={explain_cosine}) must match Path A bit-for-bit"
        );
        if !explain_cosine {
            assert!(pre.iter().all(|h| h.cosine_distance.is_none()));
        } else {
            assert!(pre.iter().all(|h| h.cosine_distance.is_some()));
        }
    }

    // Corrupt sibling _fathomdb_vector_chunk_sq8 MUST fail closed in score_preselected_rowids_filtered.
    tx.execute("UPDATE _fathomdb_vector_chunk_sq8 SET sq8_blob = X'0102'", []).unwrap();
    let err = PackedVectorStore::score_preselected_rowids_filtered(
        &tx,
        &[1, 2, 3],
        &filter,
        &query,
        192,
        10,
        false,
    );
    assert!(
        matches!(err, Err(PackedVecError::CorruptChunk { .. })),
        "corrupt sq8_blob under Bin1Sq8F32 must fail closed, got {err:?}"
    );
}

#[test]
fn fvp_packed_attr_ne_with_prefix_multi_ne_and_contradiction_folding() {
    let mut conn = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&conn, 16, 8, QuantMode::Bin1F32).unwrap();
    let mut tx = conn.transaction().unwrap();
    let v = vec![0.5f32; 16];
    let items = [
        PackedVecItem { attrs: &[("k", "\u{1}alpha")], ..PackedVecItem::active(1, &v) },
        PackedVecItem { attrs: &[("k", "\u{1}beta")], ..PackedVecItem::active(2, &v) },
        PackedVecItem { attrs: &[("k", "\u{1}")], ..PackedVecItem::active(3, &v) },
        PackedVecItem { attrs: &[("k", "\u{2}b:0")], ..PackedVecItem::active(4, &v) },
        PackedVecItem { attrs: &[], ..PackedVecItem::active(5, &v) },
    ];
    PackedVectorStore::upsert_batch(&mut tx, "", "doc", &items).unwrap();

    // Multi-Ne on same key with prefix "\u{1}": excludes alpha, beta, Bool "\u{2}b:0", and absent -> leaves only row 3 ("\u{1}").
    let preds = [
        PackedAttrPredicate::ne_with_prefix("k", "\u{1}", "\u{1}alpha"),
        PackedAttrPredicate::ne_with_prefix("k", "\u{1}", "\u{1}beta"),
    ];
    let filter =
        PackedSearchFilter { scopes: Some(&[""]), attr_predicates: &preds, ..Default::default() };
    let hits =
        PackedVectorStore::search_filtered_with_explain(&tx, &filter, &v, 16, 16, false).unwrap();
    assert_eq!(hits.iter().map(|h| h.rowid).collect::<Vec<_>>(), vec![3]);

    // Compatible Eq + Ne on same key -> row 2.
    let compat = [
        PackedAttrPredicate::eq("k", "\u{1}beta"),
        PackedAttrPredicate::ne_with_prefix("k", "\u{1}", "\u{1}alpha"),
    ];
    let f_compat =
        PackedSearchFilter { scopes: Some(&[""]), attr_predicates: &compat, ..Default::default() };
    let h_compat =
        PackedVectorStore::search_filtered_with_explain(&tx, &f_compat, &v, 16, 16, false).unwrap();
    assert_eq!(h_compat.iter().map(|h| h.rowid).collect::<Vec<_>>(), vec![2]);

    // Contradictory Eq + Ne (same value) or incompatible prefix -> empty.
    for contra in [
        vec![
            PackedAttrPredicate::eq("k", "\u{1}alpha"),
            PackedAttrPredicate::ne_with_prefix("k", "\u{1}", "\u{1}alpha"),
        ],
        vec![
            PackedAttrPredicate::eq("k", "\u{2}b:0"),
            PackedAttrPredicate::ne_with_prefix("k", "\u{1}", "\u{1}alpha"),
        ],
        vec![
            PackedAttrPredicate::ne_with_prefix("k", "\u{1}", "\u{1}alpha"),
            PackedAttrPredicate::ne_with_prefix("k", "\u{2}", "\u{2}b:0"),
        ],
    ] {
        let f_c = PackedSearchFilter {
            scopes: Some(&[""]),
            attr_predicates: &contra,
            ..Default::default()
        };
        assert!(PackedVectorStore::search_filtered_with_explain(&tx, &f_c, &v, 16, 16, false)
            .unwrap()
            .is_empty());
    }
}

#[test]
fn slice55_preselection_equal_hamming_boundary_and_sparse_lookup_widths() {
    for mode in [QuantMode::Bin1F32, QuantMode::Bin1Sq8F32] {
        let mut db = Connection::open_in_memory().unwrap();
        PackedVectorStore::init_test_schema(&db, 8, 16, mode).unwrap();
        let mut tx = db.transaction().unwrap();
        // Every vector has the same sign bits. Hamming ties favor smaller rowids,
        // while exact L2 and per-row constant SQ8 favor larger rowids.
        let vectors: Vec<_> = (1..=257).map(|i| [300.0 - i as f32; 8]).collect();
        let items: Vec<_> = vectors
            .iter()
            .enumerate()
            .map(|(i, v)| PackedVecItem::active(7 * (i as i64 + 1), v))
            .collect();
        PackedVectorStore::upsert_batch(&mut tx, "A", "doc", &items).unwrap();
        for width in [4, 16, 64, 256usize] {
            for count in [width - 1, width, width + 1] {
                let ids: Vec<_> =
                    (1..=count as i64).rev().map(|i| i * 7).chain([7, 7, -9, 999_999]).collect();
                let hits = PackedVectorStore::score_preselected_rowids_filtered(
                    &tx,
                    &ids,
                    &PackedSearchFilter::default(),
                    &[1.; 8],
                    width,
                    2,
                    false,
                )
                .unwrap();
                let best = count.min(width) as i64 * 7;
                assert_eq!(
                    hits.iter().map(|h| h.rowid).collect::<Vec<_>>(),
                    [best, best - 7],
                    "mode={mode:?} width={width} count={count}"
                );
            }
        }
    }
}

#[test]
fn slice55_batch_and_single_erasure_preserve_interleaved_packed_boundary_survivors() {
    #[derive(Debug, PartialEq)]
    struct Slot {
        id: i64,
        chunk: i64,
        slot: i64,
        exact: Vec<u8>,
        binary: Vec<u8>,
        sq8: Option<Vec<u8>>,
    }
    fn slots(conn: &Connection) -> Vec<Slot> {
        conn.prepare(
            "SELECT l.rowid, l.chunk_id, l.slot, f.embedding,
                    substr(c.bin_blob, l.slot + 1, 1), substr(q.sq8_blob, l.slot * 16 + 1, 16)
             FROM _fathomdb_vector_row_loc l
             JOIN _fathomdb_vector_f32 f ON f.rowid=l.rowid
             JOIN _fathomdb_vector_chunks c ON c.chunk_id=l.chunk_id
             LEFT JOIN _fathomdb_vector_chunk_sq8 q ON q.chunk_id=l.chunk_id ORDER BY l.rowid",
        )
        .unwrap()
        .query_map([], |r| {
            Ok(Slot {
                id: r.get(0)?,
                chunk: r.get(1)?,
                slot: r.get(2)?,
                exact: r.get(3)?,
                binary: r.get(4)?,
                sq8: r.get(5)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }
    for mode in [QuantMode::Bin1F32, QuantMode::Bin1Sq8F32] {
        for count in [255usize, 256, 257] {
            let mut conn = Connection::open_in_memory().unwrap();
            PackedVectorStore::init_test_schema(&conn, 8, 256, mode).unwrap();
            let mut rng = SplitMix64(36);
            let keys: Vec<_> = (0..9).map(|key| format!("key{key}")).collect();
            let vectors: Vec<_> = (0..count).map(|_| rng.next_unit_vec(8)).collect();
            {
                let mut tx = conn.transaction().unwrap();
                for (i, v) in vectors.iter().enumerate() {
                    let id = i as i64 + 1;
                    let values: Vec<_> = keys.iter().map(|k| format!("{k}-row{id}")).collect();
                    let attrs: Vec<_> =
                        keys.iter().zip(&values).map(|(k, v)| (k.as_str(), v.as_str())).collect();
                    let mut item = PackedVecItem::active(id, v);
                    item.attrs = &attrs;
                    PackedVectorStore::upsert_batch(&mut tx, "A", "doc", &[item]).unwrap();
                }
                tx.commit().unwrap();
            }
            let before = slots(&conn);
            assert_eq!(before.len(), count);
            for (i, (slot, vector)) in before.iter().zip(&vectors).enumerate() {
                assert_eq!(slot.id, i as i64 + 1);
                assert_eq!(slot.exact, vec_to_le_bytes(vector));
                assert_eq!(slot.binary.len(), 1);
                assert_eq!(
                    slot.sq8.as_ref().map(Vec::len),
                    (mode == QuantMode::Bin1Sq8F32).then_some(16)
                );
            }
            let chunk_sizes: Vec<i64> = conn
                .prepare("SELECT row_count FROM _fathomdb_vector_chunks ORDER BY chunk_id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            let expected_sizes = if count == 257 { vec![256, 1] } else { vec![count as i64] };
            assert_eq!(chunk_sizes, expected_sizes);
            for parity in [0, 1] {
                let targets: Vec<_> =
                    before.iter().rev().map(|s| s.id).filter(|id| id % 2 == parity).collect();
                let survivors: Vec<_> = before.iter().filter(|s| s.id % 2 != parity).collect();
                for batch in [true, false] {
                    let tx = conn.transaction().unwrap();
                    if batch {
                        assert_eq!(
                            PackedVectorStore::delete_rowids_batch_by_conn(&tx, &targets).unwrap(),
                            targets.len()
                        );
                    } else {
                        for id in &targets {
                            assert!(PackedVectorStore::delete_rowid_by_conn(&tx, *id).unwrap());
                        }
                    }
                    let after = slots(&tx);
                    assert_eq!(after.len(), survivors.len());
                    for (actual, expected) in after.iter().zip(&survivors) {
                        assert_eq!(actual, *expected, "mode={mode:?} count={count} batch={batch}");
                    }
                    for table in ["_fathomdb_vector_row_loc", "_fathomdb_vector_f32"] {
                        let ids: Vec<i64> = tx
                            .prepare(&format!("SELECT rowid FROM {table} ORDER BY rowid"))
                            .unwrap()
                            .query_map([], |r| r.get(0))
                            .unwrap()
                            .collect::<Result<_, _>>()
                            .unwrap();
                        assert_eq!(ids, survivors.iter().map(|s| s.id).collect::<Vec<_>>());
                    }
                    let mut stmt = tx.prepare(
                        "SELECT a.chunk_id,c.row_count,a.attr_key,a.values_blob
                        FROM _fathomdb_vector_chunk_attrs a JOIN _fathomdb_vector_chunks c USING(chunk_id)
                        ORDER BY a.chunk_id,a.attr_key",
                    ).unwrap();
                    let mut rows = stmt.query([]).unwrap();
                    let mut witnessed = 0usize;
                    while let Some(row) = rows.next().unwrap() {
                        let (chunk, n, key, blob): (i64, usize, String, Vec<u8>) = (
                            row.get(0).unwrap(),
                            row.get(1).unwrap(),
                            row.get(2).unwrap(),
                            row.get(3).unwrap(),
                        );
                        assert!(keys.contains(&key));
                        let attr = decode_attr_slots(chunk, &key, n, &blob).unwrap();
                        for slot in before.iter().filter(|s| s.chunk == chunk) {
                            let expected =
                                (slot.id % 2 != parity).then(|| format!("{key}-row{}", slot.id));
                            witnessed += usize::from(expected.is_some());
                            assert_eq!(attr[slot.slot as usize], expected);
                        }
                    }
                    assert_eq!(witnessed, survivors.len() * 9);
                    assert_eq!(
                        PackedVectorStore::verify_integrity(&tx).unwrap().live_rows,
                        survivors.len()
                    );
                    // Dropping the transaction restores the same input for the other erasure route.
                }
            }
        }
    }
}

#[test]
fn s58_ext_p2_03_delete_rejects_inconsistent_live_count_without_deleting_survivor() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 8, QuantMode::Bin1Sq8F32).unwrap();
    {
        let mut tx = db.transaction().unwrap();
        let v1 = [1.0f32, 0.0, 0.0, 0.0];
        let v2 = [0.0f32, 1.0, 0.0, 0.0];
        PackedVectorStore::upsert_batch(
            &mut tx,
            "",
            "note",
            &[PackedVecItem::active(10, &v1), PackedVecItem::active(20, &v2)],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    // Inject inconsistent live_count = 1 while active_mask has 2 live bits.
    db.execute("UPDATE _fathomdb_vector_chunks SET live_count = 1", []).unwrap();

    let mut tx = db.transaction().unwrap();
    let err = PackedVectorStore::delete_rowid(&mut tx, 10)
        .expect_err("EXT-P2-03: inconsistent live_count vs active_mask popcount must fail closed");
    assert!(
        matches!(err, PackedVecError::CorruptChunk { .. }),
        "expected CorruptChunk, got {err:?}"
    );
    tx.rollback().unwrap();

    // Surviving vector 20 and chunk must remain completely intact.
    let chunk_count: i64 =
        db.query_row("SELECT COUNT(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0)).unwrap();
    let loc20: i64 = db
        .query_row("SELECT COUNT(*) FROM _fathomdb_vector_row_loc WHERE rowid = 20", [], |r| {
            r.get(0)
        })
        .unwrap();
    let f32_20: i64 = db
        .query_row("SELECT COUNT(*) FROM _fathomdb_vector_f32 WHERE rowid = 20", [], |r| r.get(0))
        .unwrap();
    assert_eq!(chunk_count, 1, "chunk must not be deleted on CorruptChunk refusal");
    assert_eq!(loc20, 1, "surviving rowid 20 loc must remain intact");
    assert_eq!(f32_20, 1, "surviving rowid 20 embedding must remain intact");
}

#[test]
fn s58_ext_p2_04_compact_streams_and_stops_at_max_chunks_limit() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 2, QuantMode::Bin1F32).unwrap();
    let v = [1.0f32, 0.0, 0.0, 0.0];
    {
        let mut tx = db.transaction().unwrap();
        // 3 chunks of 2 rows each = 6 rows.
        let items: Vec<_> = (1..=6).map(|id| PackedVecItem::active(id, &v)).collect();
        PackedVectorStore::upsert_batch(&mut tx, "", "note", &items).unwrap();
        // Delete 1 row from each chunk -> all 3 chunks are 50% dead (sparse).
        PackedVectorStore::delete_rowid(&mut tx, 1).unwrap();
        PackedVectorStore::delete_rowid(&mut tx, 3).unwrap();
        PackedVectorStore::delete_rowid(&mut tx, 5).unwrap();
        tx.commit().unwrap();
    }
    let chunk_ids: Vec<i64> = {
        let mut stmt = db
            .prepare("SELECT chunk_id FROM _fathomdb_vector_chunks ORDER BY chunk_id ASC")
            .unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    };
    assert_eq!(chunk_ids.len(), 3);

    // Corrupt chunk 2 (beyond max_chunks = Some(1)): streaming early-stop MUST stop after
    // selecting chunk 1 without reading/validating chunk 2, retiring exactly 1 chunk.
    db.execute(
        "UPDATE _fathomdb_vector_chunks SET live_count = 0 WHERE chunk_id = ?1",
        [chunk_ids[1]],
    )
    .unwrap();
    {
        let mut tx = db.transaction().unwrap();
        let retired = PackedVectorStore::compact_dead_chunks(&mut tx, 1, 4, Some(1)).expect(
            "EXT-P2-04: compact(Some(1)) must stop streaming immediately once 1 chunk is selected",
        );
        assert_eq!(retired, 1);
        tx.commit().unwrap();
    }

    // Corrupt chunk 2 is now the first visited chunk -> MUST still fail closed with CorruptChunk.
    {
        let mut tx = db.transaction().unwrap();
        let err = PackedVectorStore::compact_dead_chunks(&mut tx, 1, 4, Some(1))
            .expect_err("EXT-P2-04: invalid counts on visited chunk must still fail closed");
        assert!(
            matches!(err, PackedVecError::CorruptChunk { .. }),
            "expected CorruptChunk, got {err:?}"
        );
    }
}

#[derive(Debug, PartialEq)]
struct PackedTablesSnapshot {
    chunks: Vec<(i64, i64, i64, Vec<u8>)>,
    locs: Vec<(i64, i64, i64)>,
    f32s: Vec<(i64, Vec<u8>)>,
    sq8s: Vec<(i64, Vec<u8>)>,
    attrs: Vec<(i64, String, Vec<u8>)>,
}

fn s20_snapshot_packed_tables(conn: &Connection) -> PackedTablesSnapshot {
    let chunks = {
        let mut s = conn
            .prepare("SELECT chunk_id, row_count, live_count, active_mask FROM _fathomdb_vector_chunks ORDER BY chunk_id")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    let locs = {
        let mut s = conn
            .prepare("SELECT rowid, chunk_id, slot FROM _fathomdb_vector_row_loc ORDER BY rowid")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    let f32s = {
        let mut s = conn
            .prepare("SELECT rowid, embedding FROM _fathomdb_vector_f32 ORDER BY rowid")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
    };
    let sq8s = {
        let mut s = conn
            .prepare("SELECT chunk_id, sq8_blob FROM _fathomdb_vector_chunk_sq8 ORDER BY chunk_id")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
    };
    let attrs = {
        let mut s = conn
            .prepare("SELECT chunk_id, attr_key, values_blob FROM _fathomdb_vector_chunk_attrs ORDER BY chunk_id, attr_key")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    PackedTablesSnapshot { chunks, locs, f32s, sq8s, attrs }
}

fn s20_packed_item_with_attr<'a>(
    rowid: i64,
    vector: &'a [f32],
    attrs: &'a [(&'a str, &'a str)],
) -> PackedVecItem<'a> {
    PackedVecItem {
        rowid,
        vector,
        lifecycle: 0,
        valid_from: 0,
        valid_until: i64::MAX,
        created_at: rowid,
        status: "active",
        attrs,
    }
}

#[test]
fn s20_ext_p2_03_batch_delete_counterexample_three_active_live_count_two_preserves_all_tables() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 8, QuantMode::Bin1Sq8F32).unwrap();
    let v1 = [1.0f32, 0.0, 0.0, 0.0];
    let v2 = [0.0f32, 1.0, 0.0, 0.0];
    let v3 = [0.0f32, 0.0, 1.0, 0.0];
    {
        let mut tx = db.transaction().unwrap();
        PackedVectorStore::upsert_batch(
            &mut tx,
            "s",
            "note",
            &[
                s20_packed_item_with_attr(10, &v1, &[("owner", "a")]),
                s20_packed_item_with_attr(20, &v2, &[("owner", "b")]),
                s20_packed_item_with_attr(30, &v3, &[("owner", "c")]),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    // Concrete counterexample: 3 active slots, stored live_count = 2, batch delete of 2.
    db.execute("UPDATE _fathomdb_vector_chunks SET live_count = 2", []).unwrap();
    let before = s20_snapshot_packed_tables(&db);

    let err = PackedVectorStore::delete_rowids_batch_by_conn(&db, &[10, 20])
        .expect_err("EXT-P2-03: batch delete must reject active_mask popcount != live_count");
    assert!(
        matches!(err, PackedVecError::CorruptChunk { .. }),
        "expected CorruptChunk, got {err:?}"
    );
    assert_eq!(
        s20_snapshot_packed_tables(&db),
        before,
        "failed batch delete must leave chunk, loc, f32, sq8, and attr rows completely intact"
    );

    // Duplicate rowids on corrupt chunk must also fail closed without mutating anything.
    let err_dup = PackedVectorStore::delete_rowids_batch_by_conn(&db, &[10, 20, 10, 20])
        .expect_err("EXT-P2-03: duplicate rowids on corrupt chunk must fail closed");
    assert!(matches!(err_dup, PackedVecError::CorruptChunk { .. }));
    assert_eq!(s20_snapshot_packed_tables(&db), before);
}

#[test]
fn s20_ext_p2_03_production_batch_caller_counterexample_and_duplicate_cursors() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let db = Connection::open_in_memory().unwrap();
    fathomdb_schema::migrate(&db).unwrap();
    db.execute(
        "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension)
         VALUES('default', 'test-emb', 'rev-1', 4)",
        [],
    )
    .unwrap();
    let v1 = [1.0f32, 0.0, 0.0, 0.0];
    let v2 = [0.0f32, 1.0, 0.0, 0.0];
    let v3 = [0.0f32, 0.0, 1.0, 0.0];
    for (rowid, cursor, vec, owner) in
        [(101i64, 10i64, &v1, "a"), (102, 20, &v2, "b"), (103, 30, &v3, "c")]
    {
        db.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES(?1, 'note', ?2)",
            rusqlite::params![rowid, cursor],
        )
        .unwrap();
        PackedVectorStore::upsert_batch_with_source_type_on_conn(
            &db,
            "s",
            "note",
            "article",
            &[s20_packed_item_with_attr(rowid, vec, &[("owner", owner)])],
        )
        .unwrap();
    }
    // Corrupt live_count = 2 with 3 active slots, then invoke production caller delete_vector_record_rows_batch.
    db.execute("UPDATE _fathomdb_vector_chunks SET live_count = 2", []).unwrap();
    let before = s20_snapshot_packed_tables(&db);

    let err = crate::vector_storage::delete_vector_record_rows_batch(&db, &[10, 20, 10])
        .expect_err("production batch caller must fail closed on inconsistent live_count");
    assert!(
        matches!(err, rusqlite::Error::InvalidQuery),
        "expected map_packed_err_to_sqlite(CorruptChunk) -> InvalidQuery, got {err:?}"
    );
    assert_eq!(
        s20_snapshot_packed_tables(&db),
        before,
        "production batch caller failure must preserve surviving vector 103 and all packed tables"
    );
}

#[test]
fn s20_ext_p2_03_underreported_and_overreported_live_count_fail_closed() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 8, QuantMode::Bin1Sq8F32).unwrap();
    let v = [1.0f32, 0.0, 0.0, 0.0];
    {
        let mut tx = db.transaction().unwrap();
        PackedVectorStore::upsert_batch(
            &mut tx,
            "s",
            "note",
            &[
                s20_packed_item_with_attr(1, &v, &[("k", "1")]),
                s20_packed_item_with_attr(2, &v, &[("k", "2")]),
                s20_packed_item_with_attr(3, &v, &[("k", "3")]),
                s20_packed_item_with_attr(4, &v, &[("k", "4")]),
            ],
        )
        .unwrap();
        // Delete 1 row cleanly -> row_count = 4, active popcount = 3, live_count = 3.
        PackedVectorStore::delete_rowid(&mut tx, 4).unwrap();
        tx.commit().unwrap();
    }

    // Case A: Underreported live_count = 1 (< popcount 3).
    db.execute("UPDATE _fathomdb_vector_chunks SET live_count = 1", []).unwrap();
    let before_under = s20_snapshot_packed_tables(&db);
    let err = PackedVectorStore::delete_rowids_batch_by_conn(&db, &[1, 2])
        .expect_err("underreported live_count must fail closed");
    assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
    assert_eq!(s20_snapshot_packed_tables(&db), before_under);

    // Case B: Overreported live_count = 4 (> popcount 3, <= row_count 4).
    db.execute("UPDATE _fathomdb_vector_chunks SET live_count = 4", []).unwrap();
    let before_over = s20_snapshot_packed_tables(&db);
    let err = PackedVectorStore::delete_rowids_batch_by_conn(&db, &[1, 2])
        .expect_err("overreported live_count must fail closed");
    assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
    assert_eq!(s20_snapshot_packed_tables(&db), before_over);
}

#[test]
fn s20_ext_p2_03_multi_chunk_and_unlocated_atomic_rollback_on_later_corrupt_chunk() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut db = Connection::open_in_memory().unwrap();
    // chunk_rows = 2 so rows (1,2) land in chunk 1 and rows (3,4) in chunk 2.
    PackedVectorStore::init_test_schema(&db, 4, 2, QuantMode::Bin1Sq8F32).unwrap();
    let v = [0.5f32, 0.5, 0.5, 0.5];
    {
        let mut tx = db.transaction().unwrap();
        PackedVectorStore::upsert_batch(
            &mut tx,
            "s",
            "note",
            &[
                s20_packed_item_with_attr(1, &v, &[("tag", "c1a")]),
                s20_packed_item_with_attr(2, &v, &[("tag", "c1b")]),
                s20_packed_item_with_attr(3, &v, &[("tag", "c2a")]),
                s20_packed_item_with_attr(4, &v, &[("tag", "c2b")]),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    // Insert a stray unlocated row in _fathomdb_vector_f32 (no _fathomdb_vector_row_loc entry).
    let stray_emb = vec_to_le_bytes(&v);
    db.execute(
        "INSERT INTO _fathomdb_vector_f32(rowid, embedding) VALUES(999, ?1)",
        [stray_emb.as_slice()],
    )
    .unwrap();

    let chunk_ids: Vec<i64> = {
        let mut stmt = db
            .prepare("SELECT chunk_id FROM _fathomdb_vector_chunks ORDER BY chunk_id ASC")
            .unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    };
    assert_eq!(chunk_ids.len(), 2);

    // Corrupt ONLY chunk 2 (live_count = 1 while 2 active bits set). Chunk 1 is healthy.
    db.execute(
        "UPDATE _fathomdb_vector_chunks SET live_count = 1 WHERE chunk_id = ?1",
        [chunk_ids[1]],
    )
    .unwrap();
    let before = s20_snapshot_packed_tables(&db);

    // Batch includes unlocated row 999, healthy chunk-1 rows (1,2), and corrupt chunk-2 row 3.
    let err = PackedVectorStore::delete_rowids_batch_by_conn(&db, &[999, 1, 2, 3])
        .expect_err("multi-chunk batch with corrupt later chunk must fail closed");
    assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
    assert_eq!(
        s20_snapshot_packed_tables(&db),
        before,
        "chunk 1, chunk 2, and unlocated row 999 must all be rolled back / untouched"
    );
}

#[test]
fn s20_ext_p2_03_healthy_partial_complete_and_survivor_batch_deletes() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 3, QuantMode::Bin1Sq8F32).unwrap();
    let v1 = [1.0f32, 0.0, 0.0, 0.0];
    let v2 = [0.0f32, 1.0, 0.0, 0.0];
    let v3 = [0.0f32, 0.0, 1.0, 0.0];
    let v4 = [0.0f32, 0.0, 0.0, 1.0];
    {
        let mut tx = db.transaction().unwrap();
        // Chunk 1: rowids 1, 2, 3. Chunk 2: rowids 4, 5.
        PackedVectorStore::upsert_batch(
            &mut tx,
            "s",
            "note",
            &[
                s20_packed_item_with_attr(1, &v1, &[("k", "v1")]),
                s20_packed_item_with_attr(2, &v2, &[("k", "v2")]),
                s20_packed_item_with_attr(3, &v3, &[("k", "v3")]),
                s20_packed_item_with_attr(4, &v4, &[("k", "v4")]),
                s20_packed_item_with_attr(5, &v1, &[("k", "v5")]),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
    }

    // Partial chunk-1 deletion with duplicate rowids + surviving row 3 in chunk 1 & rows 4,5 in chunk 2.
    let deleted = PackedVectorStore::delete_rowids_batch_by_conn(&db, &[1, 2, 1]).unwrap();
    assert_eq!(deleted, 2);
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Complete chunk-2 deletion (4, 5) leaves chunk 1 with survivor 3 intact and searchable.
    let deleted2 = PackedVectorStore::delete_rowids_batch_by_conn(&db, &[4, 5]).unwrap();
    assert_eq!(deleted2, 2);
    PackedVectorStore::verify_integrity(&db).unwrap();

    let remaining_chunks: i64 =
        db.query_row("SELECT COUNT(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0)).unwrap();
    let remaining_locs: Vec<i64> = {
        let mut s =
            db.prepare("SELECT rowid FROM _fathomdb_vector_row_loc ORDER BY rowid").unwrap();
        s.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    };
    assert_eq!(remaining_chunks, 1);
    assert_eq!(remaining_locs, vec![3]);
}

#[test]
fn s20_ext_p2_03_sibling_mutators_fail_closed_on_inconsistent_live_count() {
    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let make_corrupt_db = |live_count_override: i64| -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        PackedVectorStore::init_test_schema(&db, 4, 8, QuantMode::Bin1Sq8F32).unwrap();
        let v1 = [1.0f32, 0.0, 0.0, 0.0];
        let v2 = [0.0f32, 1.0, 0.0, 0.0];
        let v3 = [0.0f32, 0.0, 1.0, 0.0];
        {
            let mut tx = db.transaction().unwrap();
            PackedVectorStore::upsert_batch(
                &mut tx,
                "s",
                "note",
                &[
                    s20_packed_item_with_attr(1, &v1, &[("k", "1")]),
                    s20_packed_item_with_attr(2, &v2, &[("k", "2")]),
                    s20_packed_item_with_attr(3, &v3, &[("k", "3")]),
                ],
            )
            .unwrap();
            tx.commit().unwrap();
        }
        db.execute("UPDATE _fathomdb_vector_chunks SET live_count = ?1", [live_count_override])
            .unwrap();
        db
    };

    // 1. upsert_batch_with_source_type_on_conn (chunk append)
    {
        let db = make_corrupt_db(2);
        let before = s20_snapshot_packed_tables(&db);
        let v4 = [0.0f32, 0.0, 0.0, 1.0];
        let err = PackedVectorStore::upsert_batch_with_source_type_on_conn(
            &db,
            "s",
            "note",
            "article",
            &[s20_packed_item_with_attr(4, &v4, &[("k", "4")])],
        )
        .expect_err("upsert append must reject active_mask popcount != live_count");
        assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
        assert_eq!(s20_snapshot_packed_tables(&db), before);
    }

    // 2. compact_dead_chunks_on_conn (with live_count = 1, row_count = 3 -> looks >= 50% dead, but popcount = 3)
    {
        let db = make_corrupt_db(1);
        let before = s20_snapshot_packed_tables(&db);
        let err = PackedVectorStore::compact_dead_chunks_on_conn(&db, 1, 2, None)
            .expect_err("compact_dead_chunks must reject active_mask popcount != live_count");
        assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
        assert_eq!(s20_snapshot_packed_tables(&db), before);
    }

    // 3. update_eligibility_for_rowid_on_conn
    {
        let db = make_corrupt_db(2);
        let before = s20_snapshot_packed_tables(&db);
        let err = PackedVectorStore::update_eligibility_for_rowid_on_conn(&db, 1, 1, 10, 20)
            .expect_err("update_eligibility must reject active_mask popcount != live_count");
        assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
        assert_eq!(s20_snapshot_packed_tables(&db), before);
    }

    // 4. update_attrs_for_rowid_on_conn
    {
        let db = make_corrupt_db(2);
        let before = s20_snapshot_packed_tables(&db);
        let err = PackedVectorStore::update_attrs_for_rowid_on_conn(&db, 1, &[("k", "updated")])
            .expect_err("update_attrs must reject active_mask popcount != live_count");
        assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
        assert_eq!(s20_snapshot_packed_tables(&db), before);
    }

    // 5. requantize_bins_with_mean_on_conn
    {
        let db = make_corrupt_db(2);
        let before = s20_snapshot_packed_tables(&db);
        let mean = [0.25f32; 4];
        let err = PackedVectorStore::requantize_bins_with_mean_on_conn(&db, Some(&mean))
            .expect_err("requantize_bins must reject active_mask popcount != live_count");
        assert!(matches!(err, PackedVecError::CorruptChunk { .. }));
        assert_eq!(s20_snapshot_packed_tables(&db), before);
    }
}

#[test]
fn s40_packed_attr_inset_matching_contradictions_and_schema41_sentinels() {
    // 1. Direct compiler contradiction & intersection matrix.
    let empty_vals: &[&str] = &[];
    assert!(compile_attr_predicates(&[PackedAttrPredicate::in_set("v", empty_vals)]).is_none());

    // InSet x InSet disjoint => None; overlapping => narrowed to intersection.
    let left: &[&str] = &["s:", "s:1"];
    let right_disjoint: &[&str] = &["s:2"];
    assert!(compile_attr_predicates(&[
        PackedAttrPredicate::in_set("v", left),
        PackedAttrPredicate::in_set("v", right_disjoint),
    ])
    .is_none());
    let right_overlap: &[&str] = &["s:1", "s:2"];
    let overlap_preds =
        [PackedAttrPredicate::in_set("v", left), PackedAttrPredicate::in_set("v", right_overlap)];
    let compiled = compile_attr_predicates(&overlap_preds).expect("overlapping InSet must compile");
    assert_eq!(compiled.len(), 1);
    assert!(compiled[0].1.matches(b"s:1"));
    assert!(!compiled[0].1.matches(b"s:"));
    assert!(!compiled[0].1.matches(b"s:2"));

    // InSet x Eq: member => Exact; non-member => None.
    assert!(compile_attr_predicates(&[
        PackedAttrPredicate::in_set("v", left),
        PackedAttrPredicate::eq("v", "s:2"),
    ])
    .is_none());
    let eq_in_preds = [PackedAttrPredicate::in_set("v", left), PackedAttrPredicate::eq("v", "s:")];
    let eq_in = compile_attr_predicates(&eq_in_preds).expect("Eq inside InSet must compile");
    assert!(eq_in[0].1.matches(b"s:"));
    assert!(!eq_in[0].1.matches(b""));
    assert!(!eq_in[0].1.matches(b"s:1"));

    // InSet x NeWithPrefix: excludes matching values and cross-domain prefixes.
    let in_ne_preds = [
        PackedAttrPredicate::in_set("v", left),
        PackedAttrPredicate::ne_with_prefix("v", "s:", "s:1"),
    ];
    let in_ne =
        compile_attr_predicates(&in_ne_preds).expect("InSet minus one element leaves singleton");
    assert!(in_ne[0].1.matches(b"s:"));
    assert!(!in_ne[0].1.matches(b"s:1"));
    assert!(!in_ne[0].1.matches(b""));

    // InSet x NeWithPrefix eliminating all candidates => None.
    assert!(compile_attr_predicates(&[
        PackedAttrPredicate::in_set("v", left),
        PackedAttrPredicate::ne_with_prefix("v", "s:", "s:"),
        PackedAttrPredicate::ne_with_prefix("v", "s:", "s:1"),
    ])
    .is_none());

    // String vs Bool cross-domain contradiction => None.
    let bool_vals: &[&str] = &["b:1", "b:0"];
    assert!(compile_attr_predicates(&[
        PackedAttrPredicate::in_set("v", left),
        PackedAttrPredicate::in_set("v", bool_vals),
    ])
    .is_none());
    assert!(compile_attr_predicates(&[
        PackedAttrPredicate::in_set("v", left),
        PackedAttrPredicate::ne_with_prefix("v", "b:", "b:1"),
    ])
    .is_none());
    assert!(compile_attr_predicates(&[
        PackedAttrPredicate::ne_with_prefix("v", "s:", "s:x"),
        PackedAttrPredicate::ne_with_prefix("v", "b:", "b:1"),
    ])
    .is_none());

    // 2. End-to-end PackedVectorStore scan with Schema 41 sentinel rows:
    // Int, Float, and missing properties all serialize as "" in `_fathomdb_vector_chunk_attrs`.
    let db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 64, QuantMode::Bin1F32).unwrap();
    let v = [1.0f32, 0.0, 0.0, 0.0];
    let items = vec![
        s20_packed_item_with_attr(1, &v, &[("v", "s:")]), // String("")
        s20_packed_item_with_attr(2, &v, &[("v", "s:1")]), // String("1")
        s20_packed_item_with_attr(3, &v, &[("v", "")]),   // Int(1) / Float(1.5) / missing sentinel
        s20_packed_item_with_attr(4, &v, &[("v", "b:1")]), // Bool(true)
        s20_packed_item_with_attr(5, &v, &[("v", "b:0")]), // Bool(false)
        s20_packed_item_with_attr(6, &v, &[]),            // missing key
    ];
    PackedVectorStore::upsert_batch_with_source_type_on_conn(&db, "", "doc", "doc", &items)
        .expect("seed packed chunk");

    let run_scan = |preds: &[PackedAttrPredicate<'_>]| -> Vec<i64> {
        let mut hits: Vec<i64> = PackedVectorStore::search_filtered_with_explain(
            &db,
            &PackedSearchFilter {
                kind: Some("doc"),
                attr_predicates: preds,
                include_out_of_window: true,
                ..PackedSearchFilter::default()
            },
            &v,
            10,
            10,
            false,
        )
        .expect("packed scan")
        .into_iter()
        .map(|h| h.rowid)
        .collect();
        hits.sort_unstable();
        hits
    };

    // String IN ["", "1"] matches ONLY rowids 1 and 2 (MUST exclude "" sentinel rowid 3 and missing rowid 6!).
    assert_eq!(run_scan(&[PackedAttrPredicate::in_set("v", left)]), vec![1, 2]);
    // String NE "x" matches ONLY String rows (rowids 1 and 2, NOT "" sentinel rowid 3 or Bool 4/5!).
    assert_eq!(run_scan(&[PackedAttrPredicate::ne_with_prefix("v", "s:", "s:x")]), vec![1, 2]);
    // Bool IN [true, false] matches ONLY Bool rows (rowids 4 and 5!).
    assert_eq!(run_scan(&[PackedAttrPredicate::in_set("v", bool_vals)]), vec![4, 5]);
    // Contradiction returns empty vec without error.
    assert!(run_scan(&[
        PackedAttrPredicate::in_set("v", left),
        PackedAttrPredicate::in_set("v", bool_vals),
    ])
    .is_empty());
}

#[test]
fn s20_active_head_count_all_five_mutation_paths_and_underflow() {
    let db = Connection::open_in_memory().unwrap();
    // chunk_rows = 4 so we exercise append-to-open-chunk AND multi-row new-chunk slices.
    PackedVectorStore::init_test_schema(&db, 4, 4, QuantMode::Bin1Sq8F32).unwrap();
    let v = [1.0f32, 0.0, 0.0, 0.0];
    let item = |rowid: i64, lc: u8| PackedVecItem {
        rowid,
        vector: &v,
        lifecycle: lc,
        valid_from: i64::MIN,
        valid_until: i64::MAX,
        created_at: 100 + rowid,
        status: "",
        attrs: &[("tag", "s:a")],
    };

    // Path 1a: new-chunk multi-row slice with mixed lifecycles (0, 1, 2, 3, 0, 0).
    // Chunk 1 gets rows 1(lc=0), 2(lc=1), 3(lc=2), 4(lc=3) -> active_head_count = 1.
    // Chunk 2 gets rows 5(lc=0), 6(lc=0) -> active_head_count = 2.
    PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &db,
        "s",
        "doc",
        "article",
        &[item(1, 0), item(2, 1), item(3, 2), item(4, 3), item(5, 0), item(6, 0)],
    )
    .unwrap();
    let counts = |conn: &Connection| -> Vec<(i64, i64, i64, i64)> {
        let mut stmt = conn
            .prepare(
                "SELECT chunk_id, row_count, live_count, active_head_count \
                 FROM _fathomdb_vector_chunks ORDER BY chunk_id ASC",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    let c0 = counts(&db);
    assert_eq!(c0.len(), 2);
    assert_eq!((c0[0].1, c0[0].2, c0[0].3), (4, 4, 1));
    assert_eq!((c0[1].1, c0[1].2, c0[1].3), (2, 2, 2));
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Path 1b: append to open chunk 2 with 1 active + 1 superseded -> active_head_count = 3.
    PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &db,
        "s",
        "doc",
        "article",
        &[item(7, 0), item(8, 2)],
    )
    .unwrap();
    let c1 = counts(&db);
    assert_eq!((c1[1].1, c1[1].2, c1[1].3), (4, 4, 3));
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Path 2: update_eligibility_for_rowid_on_conn transitions (0->2, 2->0, 1->0, 0->1, 2->1).
    PackedVectorStore::update_eligibility_for_rowid_on_conn(&db, 1, 2, i64::MIN, i64::MAX).unwrap();
    assert_eq!(counts(&db)[0].3, 0, "chunk 1 active_head_count 1 -> 0");
    PackedVectorStore::update_eligibility_for_rowid_on_conn(&db, 2, 0, i64::MIN, i64::MAX).unwrap();
    assert_eq!(counts(&db)[0].3, 1, "chunk 1 active_head_count 0 -> 1");
    PackedVectorStore::update_eligibility_for_rowid_on_conn(&db, 3, 1, i64::MIN, i64::MAX).unwrap();
    assert_eq!(counts(&db)[0].3, 1, "chunk 1 non-zero -> non-zero keeps 1");
    PackedVectorStore::update_eligibility_for_rowid_on_conn(&db, 2, 1, i64::MIN, i64::MAX).unwrap();
    assert_eq!(counts(&db)[0].3, 0, "chunk 1 active_head_count 1 -> 0");
    PackedVectorStore::update_eligibility_for_rowid_on_conn(&db, 1, 0, i64::MIN, i64::MAX).unwrap();
    assert_eq!(counts(&db)[0].3, 1, "chunk 1 active_head_count 0 -> 1");
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Path 3: delete_rowid_by_conn (active decrements, non-active preserves).
    assert!(PackedVectorStore::delete_rowid_by_conn(&db, 8).unwrap()); // lc=2 in chunk 2
    assert_eq!(
        (counts(&db)[1].2, counts(&db)[1].3),
        (3, 3),
        "deleting lc=2 preserves active_head_count"
    );
    assert!(PackedVectorStore::delete_rowid_by_conn(&db, 7).unwrap()); // lc=0 in chunk 2
    assert_eq!(
        (counts(&db)[1].2, counts(&db)[1].3),
        (2, 2),
        "deleting lc=0 decrements active_head_count"
    );
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Path 4: delete_rowids_batch_by_conn (mixed active + non-active in chunk 1).
    assert_eq!(PackedVectorStore::delete_rowids_batch_by_conn(&db, &[1, 3]).unwrap(), 2);
    assert_eq!((counts(&db)[0].2, counts(&db)[0].3), (2, 0), "chunk 1: deleted 1(lc=0) & 3(lc=1)");
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Path 5: compact_dead_chunks_on_conn repacks chunk 1 (2 live, 0 active) and chunk 2 (2 live, 2 active)
    // into one dense 4-row chunk with active_head_count = 2.
    let retired = PackedVectorStore::compact_dead_chunks_on_conn(&db, 1, 4, None).unwrap();
    assert_eq!(retired, 2);
    let c_after = counts(&db);
    assert_eq!(c_after.len(), 1);
    assert_eq!((c_after[0].1, c_after[0].2, c_after[0].3), (4, 2 + 2, 2));
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Fail-closed underflow / mismatch checks on tamper.
    db.execute("UPDATE _fathomdb_vector_chunks SET active_head_count = 0", []).unwrap();
    assert!(matches!(
        PackedVectorStore::update_eligibility_for_rowid_on_conn(&db, 5, 2, i64::MIN, i64::MAX),
        Err(PackedVecError::CorruptChunk { .. })
    ));
    assert!(matches!(
        PackedVectorStore::delete_rowid_by_conn(&db, 5),
        Err(PackedVecError::CorruptChunk { .. })
    ));
    assert!(matches!(
        PackedVectorStore::delete_rowids_batch_by_conn(&db, &[5, 6]),
        Err(PackedVecError::CorruptChunk { .. })
    ));
}

#[test]
fn s20_active_head_count_corruption_fails_closed() {
    let db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 8, QuantMode::Bin1F32).unwrap();
    let v = [1.0f32, 0.0, 0.0, 0.0];
    let item = |rowid: i64, lc: u8| PackedVecItem {
        rowid,
        vector: &v,
        lifecycle: lc,
        valid_from: i64::MIN,
        valid_until: i64::MAX,
        created_at: 10,
        status: "",
        attrs: &[],
    };
    PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &db,
        "",
        "doc",
        "article",
        &[item(1, 0), item(2, 0), item(3, 2)],
    )
    .unwrap();
    let chunk_id: i64 = db
        .query_row("SELECT chunk_id FROM _fathomdb_vector_chunks LIMIT 1", [], |r| r.get(0))
        .unwrap();
    PackedVectorStore::verify_integrity(&db).unwrap();

    // Tamper active_head_count from 2 -> 1 (1-slot drift).
    db.execute(
        "UPDATE _fathomdb_vector_chunks SET active_head_count = 1 WHERE chunk_id = ?1",
        [chunk_id],
    )
    .unwrap();
    assert!(matches!(
        PackedVectorStore::verify_integrity(&db),
        Err(PackedVecError::CorruptChunk { .. })
    ));
    #[cfg(feature = "operator")]
    assert!(matches!(
        PackedVectorStore::verify_single_chunk_on_conn(&db, chunk_id),
        Err(PackedVecError::CorruptChunk { .. })
    ));

    // Tamper active_head_count from 1 -> 3 (matches live_count=3, exceeds real active heads=2).
    db.execute(
        "UPDATE _fathomdb_vector_chunks SET active_head_count = 3 WHERE chunk_id = ?1",
        [chunk_id],
    )
    .unwrap();
    assert!(matches!(
        PackedVectorStore::verify_integrity(&db),
        Err(PackedVecError::CorruptChunk { .. })
    ));
    #[cfg(feature = "operator")]
    assert!(matches!(
        PackedVectorStore::verify_single_chunk_on_conn(&db, chunk_id),
        Err(PackedVecError::CorruptChunk { .. })
    ));
}

#[test]
fn s20_active_head_count_eqp_uses_partial_index_pre_and_post_analyze() {
    let db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 4, QuantMode::Bin1F32).unwrap();
    let v = [1.0f32, 0.0, 0.0, 0.0];
    // Insert 20 chunks of superseded rows (active_head_count = 0) + 1 chunk of active heads.
    for chunk_idx in 0..20_i64 {
        let items: Vec<PackedVecItem<'_>> = (0..4)
            .map(|j| PackedVecItem {
                rowid: chunk_idx * 4 + j + 1,
                vector: &v,
                lifecycle: 2,
                valid_from: i64::MIN,
                valid_until: i64::MAX,
                created_at: 10,
                status: "",
                attrs: &[],
            })
            .collect();
        PackedVectorStore::upsert_batch_with_source_type_on_conn(&db, "", "doc", "article", &items)
            .unwrap();
    }
    PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &db,
        "",
        "doc",
        "article",
        &[PackedVecItem {
            rowid: 1000,
            vector: &v,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 10,
            status: "",
            attrs: &[],
        }],
    )
    .unwrap();

    let explain_plan = |conn: &Connection| -> Vec<String> {
        let mut stmt = conn
            .prepare(
                "EXPLAIN QUERY PLAN \
                 SELECT chunk_id FROM _fathomdb_vector_chunks \
                 WHERE active_head_count > 0 AND scope = ?1 AND kind = ?2 AND source_type = ?3",
            )
            .unwrap();
        stmt.query_map(["", "doc", "article"], |r| r.get::<_, String>(3))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };

    let pre = explain_plan(&db);
    assert!(
        pre.iter().any(|line| line.contains("_fathomdb_vector_chunks_active_head_idx")),
        "pre-ANALYZE EQP must use _fathomdb_vector_chunks_active_head_idx: {pre:?}"
    );
    db.execute_batch("ANALYZE;").unwrap();
    let post = explain_plan(&db);
    assert!(
        post.iter().any(|line| line.contains("_fathomdb_vector_chunks_active_head_idx")),
        "post-ANALYZE EQP must use _fathomdb_vector_chunks_active_head_idx: {post:?}"
    );

    // Default active-head search returns ONLY active head 1000.
    let active_hits = PackedVectorStore::search_filtered_with_explain(
        &db,
        &PackedSearchFilter {
            scopes: Some(&[""]),
            kind: Some("doc"),
            source_type: Some("article"),
            include_out_of_window: true,
            ..PackedSearchFilter::default()
        },
        &v,
        10,
        10,
        false,
    )
    .unwrap();
    assert_eq!(active_hits.iter().map(|h| h.rowid).collect::<Vec<_>>(), vec![1000]);

    // Historical search (include_superseded = true) still uses live_count > 0 and finds superseded rows.
    let hist_hits = PackedVectorStore::search_filtered_with_explain(
        &db,
        &PackedSearchFilter {
            scopes: Some(&[""]),
            kind: Some("doc"),
            source_type: Some("article"),
            include_superseded: true,
            include_out_of_window: true,
            ..PackedSearchFilter::default()
        },
        &v,
        100,
        100,
        false,
    )
    .unwrap();
    assert_eq!(hist_hits.len(), 81);
}

#[test]
fn s20_update_attrs_for_chunk_batch_parity_and_pruning() {
    let db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 4, 8, QuantMode::Bin1F32).unwrap();
    let v = [1.0f32, 0.0, 0.0, 0.0];
    PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &db,
        "",
        "doc",
        "article",
        &[
            s20_packed_item_with_attr(1, &v, &[("old_key", "s:v1"), ("keep", "s:a")]),
            s20_packed_item_with_attr(2, &v, &[("old_key", "s:v2"), ("keep", "s:b")]),
            s20_packed_item_with_attr(3, &v, &[("keep", "s:c")]),
        ],
    )
    .unwrap();
    let chunk_id: i64 = db
        .query_row("SELECT chunk_id FROM _fathomdb_vector_chunks LIMIT 1", [], |r| r.get(0))
        .unwrap();

    // Remove `old_key` from slots 0 and 1, update `keep`, and add late-appearing `new_key`.
    let a0: &[(&str, &str)] = &[("keep", "s:a2"), ("new_key", "s:x")];
    let a1: &[(&str, &str)] = &[("keep", "s:b2")];
    PackedVectorStore::update_attrs_for_chunk_batch_on_conn(&db, chunk_id, &[(0, a0), (1, a1)])
        .unwrap();

    // `old_key` must be pruned completely (all slots None -> row deleted).
    let old_key_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1 AND attr_key = 'old_key'",
            [chunk_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(old_key_count, 0, "all-None attr key must be pruned");
    assert_eq!(
        PackedVectorStore::read_attr_for_slot_for_test(&db, chunk_id, "keep", 0)
            .unwrap()
            .as_deref(),
        Some("s:a2")
    );
    assert_eq!(
        PackedVectorStore::read_attr_for_slot_for_test(&db, chunk_id, "keep", 1)
            .unwrap()
            .as_deref(),
        Some("s:b2")
    );
    assert_eq!(
        PackedVectorStore::read_attr_for_slot_for_test(&db, chunk_id, "keep", 2)
            .unwrap()
            .as_deref(),
        Some("s:c")
    );
    assert_eq!(
        PackedVectorStore::read_attr_for_slot_for_test(&db, chunk_id, "new_key", 0)
            .unwrap()
            .as_deref(),
        Some("s:x")
    );
    assert_eq!(
        PackedVectorStore::read_attr_for_slot_for_test(&db, chunk_id, "new_key", 2).unwrap(),
        None
    );
    PackedVectorStore::verify_integrity(&db).unwrap();
    #[cfg(feature = "operator")]
    PackedVectorStore::verify_single_chunk_on_conn(&db, chunk_id).unwrap();
}

#[test]
fn s20_schema42_missing_active_head_count_fails_closed() {
    crate::configure_runtime_for_open().unwrap();
    let mut db = Connection::open_in_memory().unwrap();
    PackedVectorStore::init_test_schema(&db, 8, 4, QuantMode::Bin1F32).unwrap();
    let v = vec![0.25_f32; 8];
    let mut tx = db.transaction().unwrap();
    PackedVectorStore::upsert_batch(
        &mut tx,
        "s",
        "doc",
        &[PackedVecItem {
            rowid: 1,
            vector: &v,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 100,
            status: "",
            attrs: &[],
        }],
    )
    .unwrap();
    tx.commit().unwrap();
    let chunk_id: i64 = db
        .query_row("SELECT chunk_id FROM _fathomdb_vector_chunks LIMIT 1", [], |r| r.get(0))
        .unwrap();

    // Recreate `_fathomdb_vector_chunks` WITHOUT `active_head_count` (exact Schema 41 table)
    // while claiming Schema 42 (`PRAGMA user_version = 42`): MUST fail closed with CorruptMeta!
    db.execute_batch(
        "CREATE TABLE _tmp_chunks AS
         SELECT chunk_id, scope, kind, source_type, row_count, live_count,
                min_valid_from, max_valid_until, min_created_at, max_created_at,
                rowids_blob, bin_blob, active_mask, lifecycle_blob,
                valid_from_blob, valid_until_blob, created_at_blob, statuses_blob,
                quant_factors_blob
         FROM _fathomdb_vector_chunks;
         DROP TABLE _fathomdb_vector_chunks;
         ALTER TABLE _tmp_chunks RENAME TO _fathomdb_vector_chunks;
         PRAGMA user_version = 42;",
    )
    .unwrap();

    assert!(
        matches!(PackedVectorStore::verify_integrity(&db), Err(PackedVecError::CorruptMeta(_))),
        "verify_integrity must fail closed on Schema 42 missing active_head_count"
    );
    assert!(
        matches!(
            PackedVectorStore::verify_integrity_chunked(&db, None, 100),
            Err(PackedVecError::CorruptMeta(_))
        ),
        "verify_integrity_chunked must fail closed on Schema 42 missing active_head_count"
    );
    #[cfg(feature = "operator")]
    assert!(
        matches!(
            PackedVectorStore::verify_single_chunk_on_conn(&db, chunk_id),
            Err(PackedVecError::CorruptMeta(_))
        ),
        "verify_single_chunk_on_conn must fail closed on Schema 42 missing active_head_count"
    );
    let _ = chunk_id;
}
