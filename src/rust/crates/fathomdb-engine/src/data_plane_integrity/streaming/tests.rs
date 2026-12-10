use super::*;

#[test]
fn cpv_keyset_next_query_uses_primary_key_seek_without_temp_btree() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("cpv-plan.sqlite");
    let engine = crate::Engine::open(&db_path).unwrap().engine;
    engine.close().unwrap();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let explain_sql = format!("EXPLAIN QUERY PLAN {CPV_KEYSET_NEXT_SQL}");
    let mut stmt = conn.prepare(&explain_sql).unwrap();
    let details: Vec<String> = stmt
        .query_map(rusqlite::params!["node", 1_i64, "region"], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let joined = details.join(" | ");
    assert!(
        joined.contains("SEARCH canonical_property_values USING PRIMARY KEY"),
        "expected PRIMARY KEY seek, got: {joined}"
    );
    assert!(
        !joined.contains("TEMP B-TREE") && !joined.contains("MULTI-INDEX OR"),
        "unexpected O(N^2) temp B-tree or MULTI-INDEX OR plan: {joined}"
    );
}

#[test]
fn backfilled_multi_projection_property_fts_streaming_and_resume_match_and_catch_duplicates() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1,
        DataPlaneIntegrityRequestV1, Engine, InitialState, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, PropertyValue, SourceId,
    };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("backfill-prop-fts.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    let searchable = |name: &str| ProjectionSpec {
        name: name.into(),
        roles: std::collections::BTreeSet::from([ProjectionRole::Searchable]),
        source: None,
        fts: Some(crate::ProjectionFts::default()),
        vector: None,
        entity_class: PropertyEntityClass::Node,
    };
    engine.configure_projections(&[searchable("attr_a")], &[]).unwrap();

    let mut writes = Vec::new();
    for i in 0..40_u32 {
        let mut props = std::collections::BTreeMap::new();
        props.insert("attr_a".into(), PropertyValue::String(format!("alpha-{i}")));
        props.insert("attr_b".into(), PropertyValue::String(format!("beta-{i}")));
        writes.push(PreparedWrite::Node {
            kind: "note".into(),
            body: format!("plain prose body {i} without json braces"),
            source_id: SourceId::new("src-backfill").unwrap(),
            logical_id: Some(format!("node-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();

    // Register `attr_b` AFTER ingest so `property_search_index` backfills
    // `attr_b` rows at higher rowids than `attr_a` (non-globally-monotonic
    // `write_cursor` order across `attr_name`s).
    engine.configure_projections(&[searchable("attr_a"), searchable("attr_b")], &[]).unwrap();
    engine.close().unwrap();

    // Confirm precondition: `property_search_index` actually has 80 rows with
    // all backfilled `attr_b` rows at strictly higher rowids than `attr_a`.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let total: i64 =
            conn.query_row("SELECT COUNT(*) FROM property_search_index", [], |r| r.get(0)).unwrap();
        let max_a: i64 = conn
            .query_row(
                "SELECT MAX(rowid) FROM property_search_index WHERE attr_name = 'attr_a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let min_b: i64 = conn
            .query_row(
                "SELECT MIN(rowid) FROM property_search_index WHERE attr_name = 'attr_b'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(total, 80);
        assert!(
            min_b > max_a,
            "expected backfilled attr_b after attr_a: min_b={min_b} max_a={max_a}"
        );
    }

    let run_paged = |path: &std::path::Path| {
        let mut cursor: Option<String> = None;
        let mut findings = Vec::new();
        let mut pages = 0usize;
        loop {
            let mut req = DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
                15,
                100,
            )
            .unwrap();
            if let Some(token) = cursor.take() {
                req = req.with_resume_cursor(token);
            }
            let res = inspect_data_plane_integrity(path, req).unwrap();
            findings.extend(res.findings);
            pages += 1;
            if res.complete {
                assert!(res.next_cursor.is_none());
                break;
            }
            cursor = res.next_cursor;
            assert!(cursor.is_some());
        }
        assert!(pages >= 4, "expected multi-page resume across backfilled FTS, got {pages}");
        findings
    };

    let unb_req = || {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            10_000,
            100,
        )
        .unwrap();
        req.unbounded = true;
        req
    };

    let unb_clean = inspect_data_plane_integrity(&db_path, unb_req()).unwrap();
    assert!(unb_clean.complete && unb_clean.findings.is_empty(), "{unb_clean:?}");
    assert!(run_paged(&db_path).is_empty());

    // Inject a non-adjacent out-of-order duplicate for `attr_b` at the tail of
    // `property_search_index` (separated by many rows across resume boundaries)
    // and verify both `--unbounded` and `--resume` detect the exact same finding.
    let dup_cursor: i64 = {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let wc: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(attr_name, attr_value, write_cursor) VALUES ('attr_b', 'beta-3', ?1)",
            [wc],
        )
        .unwrap();
        wc
    };

    let unb_dup = inspect_data_plane_integrity(&db_path, unb_req()).unwrap();
    let paged_dup = run_paged(&db_path);
    assert_eq!(unb_dup.findings, paged_dup);
    assert!(
        unb_dup.findings.iter().any(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch
                && f.write_cursor == Some(dup_cursor as u64)
        }),
        "expected non-adjacent duplicate finding for cursor {dup_cursor}, got {:?}",
        unb_dup.findings
    );

    // Also test BOTH resume-boundary hazards in one store:
    // (a) an earlier corrupt TEXT `write_cursor` row for `attr_b` (must not
    //     mask `prior_max` under SQLite's INTEGER < TEXT ordering), and
    // (b) an interleaved multi-attribute duplicate `(wc, attr_a), (wc, attr_b),
    //     (wc, attr_a)` split across a `--max-work 1` resume boundary.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let wc_interleaved: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-39'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // Earlier corrupt TEXT `write_cursor` before the resumed tail.
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1000, 'attr_b', 'corrupt-text', 'not-an-integer')",
            [],
        )
        .unwrap();
        // Interleaved duplicate for `attr_a` separated by an `attr_b` row.
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1001, 'attr_a', 'alpha-39', ?1)",
            [wc_interleaved],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1002, 'attr_b', 'beta-39', ?1)",
            [wc_interleaved],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1003, 'attr_a', 'alpha-39', ?1)",
            [wc_interleaved],
        )
        .unwrap();
        // Trailing non-adjacent duplicate for `attr_b` AFTER corrupt TEXT row 1000
        // proving `prior_max` is not erased by SQLite's INTEGER < TEXT ordering.
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1004, 'attr_b', 'beta-3', ?1)",
            [dup_cursor],
        )
        .unwrap();
    }

    let unb_edge = inspect_data_plane_integrity(&db_path, unb_req()).unwrap();
    // Use `max_work_units = 1` to deterministically force resume boundaries
    // between every single row (`1000`, `1001`, `1002`, `1003`, `1004`).
    let mut cursor: Option<String> = None;
    let mut paged_edge = Vec::new();
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            1,
            100,
        )
        .unwrap();
        if let Some(token) = cursor.take() {
            req = req.with_resume_cursor(token);
        }
        let res = inspect_data_plane_integrity(&db_path, req).unwrap();
        paged_edge.extend(res.findings);
        if res.complete {
            break;
        }
        cursor = res.next_cursor;
    }
    assert_eq!(
        unb_edge.findings, paged_edge,
        "unbounded vs resumed findings diverged on edge cases"
    );
}

#[test]
fn dep_keyset_next_query_uses_primary_key_seek_without_temp_btree() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("dep-plan.sqlite");
    let engine = crate::Engine::open(&db_path).unwrap().engine;
    engine.close().unwrap();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let explain_sql = format!("EXPLAIN QUERY PLAN {}", super::super::DEP_KEYSET_NEXT_SQL);
    let mut stmt = conn.prepare(&explain_sql).unwrap();
    let details: Vec<String> = stmt
        .query_map(rusqlite::params!["default", "dep-1", 1_i64], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let joined = details.join(" | ");
    assert!(
        joined.contains("SEARCH _fathomdb_source_dependencies USING INDEX"),
        "expected indexed seek on _fathomdb_source_dependencies, got: {joined}"
    );
    assert!(
        !joined.contains("TEMP B-TREE") && !joined.contains("SCAN _fathomdb_source_dependencies"),
        "unexpected O(N^2) temp B-tree or table scan plan: {joined}"
    );
}

#[test]
fn path_a_missing_vector_chunk_attrs_row_is_detected_by_dpi() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1,
        Engine, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
        PropertyValue, SourceId,
    };
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity};
    use std::sync::Arc;

    struct ConstEmbedder;
    impl Embedder for ConstEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("const-test-emb", "1", 8)
        }
        fn embed(&self, _text: &str) -> Result<Vec<f32>, EmbedderError> {
            Ok(vec![0.35355338; 8])
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("chunk-attrs-missing.sqlite");
    {
        let opened =
            Engine::open_with_embedder_for_test(&db_path, Arc::new(ConstEmbedder)).unwrap();
        let engine = opened.engine;
        engine.configure_vector_kind_for_test("doc").unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "topic".into(),
                    roles: std::collections::BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                }],
                &[],
            )
            .unwrap();
        let mut props = std::collections::BTreeMap::new();
        props.insert("topic".into(), PropertyValue::String("alpha".into()));
        engine
            .write(&[PreparedWrite::Node {
                kind: "doc".into(),
                body: "path a chunk attr detection test".into(),
                source_id: SourceId::new("src-attrs").unwrap(),
                logical_id: Some("note:1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
            }])
            .unwrap();
        engine.drain(30_000).unwrap();
        engine.close().unwrap();
    }

    // Confirm clean before corruption and verify `_fathomdb_vector_chunk_attrs` is populated.
    let clean = inspect_data_plane_integrity(
        &db_path,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
    )
    .unwrap();
    assert!(
        clean.findings.is_empty(),
        "expected clean store before deletion: {:?}",
        clean.findings
    );

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let deleted = conn.execute("DELETE FROM _fathomdb_vector_chunk_attrs", []).unwrap();
        assert!(deleted >= 1, "precondition: expected >= 1 _fathomdb_vector_chunk_attrs row");
    }

    // Both ActiveSearchableOrphans and ProjectionGeneration must catch the missing attr row.
    for check in [
        DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
        DataPlaneIntegrityCheckV1::ProjectionGeneration,
    ] {
        let res = inspect_data_plane_integrity(
            &db_path,
            DataPlaneIntegrityRequestV1::new_unbounded(Some(vec![check]), 100).unwrap(),
        )
        .unwrap();
        assert!(
            !res.findings.is_empty(),
            "expected finding for deleted _fathomdb_vector_chunk_attrs in {check:?}"
        );
    }

    // Also verify `vr.rowid != vr.write_cursor`: remap vector rowid to an offset
    // distinct from canonical `write_cursor` and verify the finding still fires
    // and attributes the canonical `owner_write_cursor` (not the vector rowid).
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let (old_rowid, owner_wc): (i64, i64) = conn
            .query_row("SELECT rowid, write_cursor FROM _fathomdb_vector_rows LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        let shifted_rowid = old_rowid + 500;
        let rowids_blob: Vec<u8> = conn
            .query_row("SELECT rowids_blob FROM _fathomdb_vector_chunks LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let mut patched = rowids_blob;
        patched[0..8].copy_from_slice(&shifted_rowid.to_le_bytes());
        conn.execute("UPDATE _fathomdb_vector_chunks SET rowids_blob = ?1", [&patched]).unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_row_loc SET rowid = ?1 WHERE rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_f32 SET rowid = ?1 WHERE rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_rows SET rowid = ?1 WHERE rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_spans SET vector_rowid = ?1 WHERE vector_rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        drop(conn);

        let res = inspect_data_plane_integrity(
            &db_path,
            DataPlaneIntegrityRequestV1::new_unbounded(
                Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
                100,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(
            res.findings.iter().any(|f| {
                f.code == crate::DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                    && f.write_cursor == Some(owner_wc as u64)
            }),
            "expected DenseProjectionIdentityMismatch attributed to owner_wc={owner_wc} (not shifted_rowid={shifted_rowid}), got: {:?}",
            res.findings
        );
    }
}

#[test]
fn unbounded_dpi_truncates_findings_cleanly_instead_of_discarding_with_error() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1,
        Engine,
    };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("unbounded-findings-trunc.sqlite");
    {
        let engine = Engine::open(&db_path).unwrap().engine;
        engine.close().unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        for i in 1..=12_i64 {
            conn.execute(
                "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES (?1, 'orphan', 'note', ?2)",
                rusqlite::params![1000 + i, 9000 + i],
            )
            .unwrap();
        }
    }

    let req = DataPlaneIntegrityRequestV1::new_unbounded(
        Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
        5,
    )
    .unwrap();
    let res = inspect_data_plane_integrity(&db_path, req)
        .expect("unbounded DPI must return truncated findings instead of IntegrityBoundExceeded");
    assert_eq!(res.findings.len(), 5);
    assert!(!res.complete);
    assert!(res.next_cursor.is_none());

    // Also verify --unbounded accepts >100 max_findings (up to 10_000).
    let req_large = DataPlaneIntegrityRequestV1::new_unbounded(
        Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
        250,
    )
    .unwrap();
    let res_large = inspect_data_plane_integrity(&db_path, req_large).unwrap();
    assert_eq!(res_large.findings.len(), 12);
    assert!(res_large.complete);
}

#[test]
fn unbounded_and_resume_match_on_interleaved_prop_fts_and_non_adjacent_body_fts_duplicates() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1,
        DataPlaneIntegrityRequestV1, Engine, InitialState, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, PropertyValue, SourceId,
    };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("interleaved-and-non-adjacent-dups.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    let searchable = |name: &str| ProjectionSpec {
        name: name.into(),
        roles: std::collections::BTreeSet::from([ProjectionRole::Searchable]),
        source: None,
        fts: Some(crate::ProjectionFts::default()),
        vector: None,
        entity_class: PropertyEntityClass::Node,
    };
    engine.configure_projections(&[searchable("attr_a"), searchable("attr_b")], &[]).unwrap();

    let mut writes = Vec::new();
    for i in 1..=2_u32 {
        let mut props = std::collections::BTreeMap::new();
        props.insert("attr_a".into(), PropertyValue::String(format!("alpha-{i}")));
        props.insert("attr_b".into(), PropertyValue::String(format!("beta-{i}")));
        writes.push(PreparedWrite::Node {
            kind: "note".into(),
            body: format!("body-{i}"),
            source_id: SourceId::new("src-interleave").unwrap(),
            logical_id: Some(format!("node-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();
    engine.close().unwrap();

    let (wc1, wc2): (i64, i64) = {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let w1: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let w2: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-2'",
                [],
                |r| r.get(0),
            )
            .unwrap();

        // Case 1: Interleaved 5-row `property_search_index` duplicate where
        // `(wc1, attr_b, TAMPERED-DUP)` sits AFTER `(wc2, attr_a)` so a single
        // global stream would miss it while `sp = 14` treats it as per-attr adjacent.
        conn.execute("DELETE FROM property_search_index", []).unwrap();
        conn.execute(
            "INSERT INTO property_search_index(rowid, write_cursor, attr_name, attr_value) VALUES \
             (1, ?1, 'attr_a', 'alpha-1'), \
             (2, ?1, 'attr_b', 'beta-1'), \
             (3, ?2, 'attr_a', 'alpha-2'), \
             (4, ?1, 'attr_b', 'TAMPERED-DUP'), \
             (5, ?2, 'attr_b', 'beta-2')",
            rusqlite::params![w1, w2],
        )
        .unwrap();

        // Case 2: Non-adjacent out-of-order `search_index` duplicate
        // `[(wc2), (wc1), (wc2)]` must be reported ONCE (not twice) in both modes.
        conn.execute("DELETE FROM search_index", []).unwrap();
        conn.execute(
            "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES \
             (1, 'body-2', 'note', ?2), \
             (2, 'body-1', 'note', ?1), \
             (3, 'body-2', 'note', ?2)",
            rusqlite::params![w1, w2],
        )
        .unwrap();
        (w1, w2)
    };

    let unb = inspect_data_plane_integrity(
        &db_path,
        DataPlaneIntegrityRequestV1::new_unbounded(
            Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
            100,
        )
        .unwrap(),
    )
    .unwrap();
    assert!(unb.complete);

    let mut cursor: Option<String> = None;
    let mut paged = Vec::new();
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            2,
            100,
        )
        .unwrap();
        if let Some(tok) = cursor.take() {
            req = req.with_resume_cursor(tok);
        }
        let res = inspect_data_plane_integrity(&db_path, req).unwrap();
        paged.extend(res.findings);
        if res.complete {
            break;
        }
        cursor = res.next_cursor;
    }

    assert_eq!(unb.findings, paged, "unbounded and resumed findings must match 1-to-1");
    let wc1_mismatches = unb
        .findings
        .iter()
        .filter(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch
                && f.write_cursor == Some(wc1 as u64)
        })
        .count();
    let wc2_mismatches = unb
        .findings
        .iter()
        .filter(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch
                && f.write_cursor == Some(wc2 as u64)
        })
        .count();
    assert_eq!(
        wc1_mismatches, 1,
        "interleaved TAMPERED-DUP for wc1 must emit exactly 1 SearchProjectionIdentityMismatch: {:?}",
        unb.findings
    );
    assert_eq!(
        wc2_mismatches, 1,
        "non-adjacent search_index duplicate for wc2 must emit exactly 1 finding (no double-report): {:?}",
        unb.findings
    );
}

#[test]
fn duplicate_fts_runs_retain_only_the_two_members_needed_for_classification() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("duplicate-runs.sqlite");
    crate::Engine::open(&path).unwrap().engine.close().unwrap();
    let conn = Connection::open(path).unwrap();
    for cursor in [7, 7, 7, 7, 8] {
        conn.execute(
            "INSERT INTO search_index(write_cursor,body,kind) VALUES (?1,'body','doc')",
            [cursor],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(write_cursor,attr_name,attr_value) VALUES (?1,'tag','blue')",
            [cursor],
        )
        .unwrap();
    }

    let mut body_stmt = conn
        .prepare("SELECT rowid,write_cursor,body,kind FROM search_index ORDER BY rowid")
        .unwrap();
    let mut body = BodyFtsStream::new(&mut body_stmt).unwrap();
    let mut prop_stmt = conn
        .prepare("SELECT rowid,write_cursor,attr_value FROM property_search_index WHERE attr_name=?1 ORDER BY rowid")
        .unwrap();
    let mut prop = PropFtsAttrStream::new(&mut prop_stmt, "tag").unwrap();
    let (mut body_hint, mut body_started) = (0, false);
    let (mut prop_hint, mut prop_started, mut prop_eof) = (0, false, false);
    for (cursor, expected) in [(7, 2), (8, 1), (9, 0)] {
        let lengths = [
            body.take_rows_for_cursor(&conn, "search_index", cursor).unwrap().len(),
            prop.take_rows_for_cursor(&conn, cursor).unwrap().len(),
            find_body_fts_rows(&conn, "search_index", cursor, &mut body_hint, &mut body_started)
                .unwrap()
                .len(),
            find_property_fts_rows(
                &conn,
                cursor,
                "tag",
                &mut prop_hint,
                &mut prop_started,
                &mut prop_eof,
                true,
            )
            .unwrap()
            .len(),
        ];
        assert_eq!(lengths, [expected; 4], "cursor {cursor}");
    }
}

#[test]
fn duplicate_canonical_attributes_and_undeclared_attrs_are_bounded_and_match_resume() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1,
        DataPlaneIntegrityRequestV1, Engine, InitialState, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, PropertyValue, SourceId,
    };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("duplicate-eav.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "tag".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();

    let make_node = |id: &str, val: &str| {
        let mut props = BTreeMap::new();
        props.insert("tag".into(), PropertyValue::String(val.into()));
        PreparedWrite::Node {
            kind: "note".into(),
            body: format!("body for {id}"),
            source_id: SourceId::new("src-eav").unwrap(),
            logical_id: Some(id.into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        }
    };
    engine.write(&[make_node("n1", "alpha"), make_node("n2", "beta")]).unwrap();
    engine.close().unwrap();

    let (wc1, wc2) = {
        let conn = Connection::open(&db_path).unwrap();
        let w1: i64 = conn
            .query_row("SELECT write_cursor FROM canonical_nodes WHERE logical_id='n1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        let w2: i64 = conn
            .query_row("SELECT write_cursor FROM canonical_nodes WHERE logical_id='n2'", [], |r| {
                r.get(0)
            })
            .unwrap();
        // Insert 4 extra duplicate `canonical_attributes` rows for declared `tag` on `n1`
        // (total 5 rows) plus undeclared `noise` rows in both `canonical_attributes` and
        // `canonical_property_values`.
        for i in 0..4 {
            conn.execute(
                "INSERT INTO canonical_attributes(write_cursor, attr_name, attr_value) \
                 VALUES (?1, 'tag', ?2)",
                rusqlite::params![w1, format!("alpha-dup-{i}")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO canonical_attributes(write_cursor, attr_name, attr_value) \
                 VALUES (?1, 'undeclared_noise', ?2)",
                rusqlite::params![w1, format!("noise-{i}")],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO canonical_property_values(\
                entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val\
             ) VALUES ('node', ?1, 'undeclared_pv', 'string', 'ignored', NULL, NULL)",
            [w1],
        )
        .unwrap();

        // Direct bounded-loader invariants: at most 2 values per declared EAV key, zero
        // undeclared keys loaded for either EAV or PV.
        let declared = BTreeSet::from(["tag"]);
        let eav1 = load_bounded_eav_for_node(&conn, w1, &declared).unwrap();
        assert_eq!(eav1.keys().copied().collect::<Vec<_>>(), vec!["tag"]);
        assert_eq!(eav1["tag"].len(), 2, "duplicate EAV rows must be capped at 2");
        let pv1 = load_declared_pv_for_node(&conn, w1, &declared).unwrap();
        assert_eq!(pv1.keys().copied().collect::<Vec<_>>(), vec!["tag"]);
        (w1, w2)
    };

    // Unbounded and bounded `--resume` must emit the exact same ordered findings.
    let unb = inspect_data_plane_integrity(
        &db_path,
        DataPlaneIntegrityRequestV1::new_unbounded(
            Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
            100,
        )
        .unwrap(),
    )
    .unwrap();
    assert!(unb.complete);

    let mut cursor: Option<String> = None;
    let mut paged = Vec::new();
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            1,
            100,
        )
        .unwrap();
        if let Some(tok) = cursor.take() {
            req = req.with_resume_cursor(tok);
        }
        let res = inspect_data_plane_integrity(&db_path, req).unwrap();
        paged.extend(res.findings);
        if res.complete {
            break;
        }
        cursor = res.next_cursor;
    }

    assert_eq!(unb.findings, paged, "bounded and unbounded EAV findings must match 1-to-1");
    assert!(
        unb.findings.iter().any(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch
                && f.write_cursor == Some(wc1 as u64)
        }),
        "expected SearchProjectionIdentityMismatch for duplicate EAV owner wc1={wc1}: {:?}",
        unb.findings
    );
    assert!(
        !unb.findings.iter().any(|f| f.write_cursor == Some(wc2 as u64)),
        "clean owner wc2={wc2} must have no findings: {:?}",
        unb.findings
    );
}
