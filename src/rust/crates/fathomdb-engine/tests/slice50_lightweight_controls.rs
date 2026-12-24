//! Exactness controls for the complete thin lexical rank census.

use std::sync::{Arc, Mutex};
static ENV_LOCK: Mutex<()> = Mutex::new(());
use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    Engine, EngineError, IdSpace, InitialState, PreparedWrite, ReadView, SearchResult,
    SnippetOptions, SourceId,
};
use fathomdb_schema::SQLITE_SUFFIX;

#[derive(Debug)]
struct Fixed;
impl Embedder for Fixed {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("slice50-thin-controls", "v1", 8)
    }
    fn embed(&self, _text: &str) -> Result<Vector, EmbedderError> {
        Ok(vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
    }
}
fn node(id: Option<&str>, kind: &str, body: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.into(),
        body: body.into(),
        logical_id: id.map(str::to_owned),
        source_id: SourceId::new(format!("src:{}", id.unwrap_or("anonymous"))).unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}
fn query(engine: &Engine) -> Result<SearchResult, EngineError> {
    let mut snippet = SnippetOptions::default();
    snippet.max_bytes = 40;
    snippet.highlights = true;
    engine.search_reranked_view_with_snippets(
        "needle",
        None,
        0,
        false,
        0.3,
        0,
        false,
        &ReadView::default(),
        10,
        Some(&snippet),
    )
}
struct Restore(Option<std::ffi::OsString>);
impl Drop for Restore {
    fn drop(&mut self) {
        match &self.0 {
            Some(value) => unsafe {
                std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", value)
            },
            None => unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") },
        }
    }
}
fn paired(engine: &Engine) -> SearchResult {
    let _restore = Restore(std::env::var_os("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST"));
    unsafe { std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", "1") };
    let reference = query(engine).unwrap();
    unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
    let result = query(engine).unwrap();
    assert_eq!(result, reference);
    result
}
#[test]
fn thin_hydration_preserves_equal_body_records_and_exact_ownerless_locators() {
    let _serial = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("thin{SQLITE_SUFFIX}"));
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Fixed)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    let twins = "needle equal stored record";
    let receipt = opened
        .engine
        .write(&[
            node(None, "note", twins),
            node(Some("governed"), "note", twins),
            node(Some("vector"), "doc", "unmatched vector body"),
        ])
        .unwrap();
    opened.engine.drain(10_000).unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let first = "needle alpha alpha alpha alpha alpha alpha alpha alpha alpha";
    let second = "beta beta beta beta beta beta beta beta needle omega omega";
    for body in [first, second] {
        raw.execute(
            "INSERT INTO search_index(body,kind,write_cursor) VALUES(?1,'note',999999)",
            [body],
        )
        .unwrap();
    }
    raw.close().unwrap();
    let result = paired(&opened.engine);
    assert_eq!(result.results.len(), 5);
    let twin_hits: Vec<_> = result.results.iter().filter(|hit| hit.body == twins).collect();
    assert_eq!(twin_hits.len(), 2);
    assert_eq!(twin_hits[0].write_cursor, receipt.row_cursors[0]);
    assert_eq!(twin_hits[0].id.space, fathomdb_engine::IdSpaceKind::Content);
    assert_eq!(twin_hits[1].id, IdSpace::logical("governed"));
    assert_eq!(twin_hits[0].source_id.as_deref(), Some("src:anonymous"));
    assert_eq!(twin_hits[1].source_id.as_deref(), Some("src:governed"));
    let snippets = result.snippets.as_ref().unwrap();
    for body in [first, second] {
        let index = result.results.iter().position(|hit| hit.body == body).unwrap();
        assert_eq!(result.results[index].write_cursor, 999999);
        assert_eq!(result.results[index].source_id, None);
        let snippet = &snippets[index];
        assert!(!snippet.spans.is_empty());
        assert!(snippet
            .spans
            .iter()
            .all(|&(start, end)| &body[start as usize..end as usize] == "needle"));
    }
    opened.engine.close().unwrap();
}
#[test]
fn complete_thin_census_refuses_corrupt_losing_body_and_kind() {
    let _serial = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let _restore = Restore(std::env::var_os("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST"));
    unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
    for (column, value) in [("body", "needle forged"), ("kind", "forged-kind")] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("corrupt{SQLITE_SUFFIX}"));
        let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Fixed)).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        let receipt = opened
            .engine
            .write(&[
                node(Some("vector"), "doc", "needle"),
                node(Some("loser"), "note", "needle padding padding padding padding"),
            ])
            .unwrap();
        opened.engine.drain(10_000).unwrap();
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.execute(
            &format!("UPDATE search_index SET {column}=?1 WHERE write_cursor=?2"),
            rusqlite::params![value, receipt.row_cursors[1]],
        )
        .unwrap();
        raw.close().unwrap();
        let result = opened.engine.search_reranked_view_with_limit(
            "needle",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            1,
        );
        assert!(
            matches!(result, Err(EngineError::Storage)),
            "{column} must refuse even outside the selected page: {result:?}"
        );
        opened.engine.close().unwrap();
    }
}
#[test]
fn edge_presence_keeps_exact_mixed_text_reference_ranks() {
    let _serial = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("edges{SQLITE_SUFFIX}"));
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Fixed)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    opened.engine.write(&[node(Some("missing"), "entity", "endpoint")]).unwrap();
    let receipt = opened
        .engine
        .write(&[
            node(Some("node"), "doc", "needle twin"),
            PreparedWrite::Edge {
                kind: "link".into(),
                from: "node".into(),
                to: "missing".into(),
                body: Some("needle twin".into()),
                source_id: SourceId::new("src:edge").unwrap(),
                logical_id: Some("edge".into()),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .unwrap();
    opened.engine.drain(10_000).unwrap();
    let result = paired(&opened.engine);
    assert_eq!(result.results.len(), 2);
    assert_eq!(result.results[0].write_cursor, receipt.row_cursors[0]);
    assert_eq!(result.results[1].write_cursor, receipt.row_cursors[1]);
    assert_eq!(result.results[1].source_id.as_deref(), Some("src:edge"));
    opened.engine.close().unwrap();
}

fn malformed_losing_ownerless_refuses(body_sql: &str, kind_sql: &str) {
    let _serial = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let _restore = Restore(std::env::var_os("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST"));
    unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("ownerless-malformed{SQLITE_SUFFIX}"));
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Fixed)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    let receipt = opened.engine.write(&[node(Some("winner"), "doc", "needle")]).unwrap();
    opened.engine.drain(10_000).unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute(
        "INSERT INTO search_index(body,kind,write_cursor) VALUES('needle padding padding padding padding','note',999999)", [],
    ).unwrap();
    let rowid = raw.last_insert_rowid();
    let search = || {
        opened.engine.search_reranked_view_with_limit(
            "needle",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            1,
        )
    };
    let valid = search().unwrap();
    assert_eq!(valid.results.len(), 1);
    assert_eq!(valid.results[0].write_cursor, receipt.row_cursors[0]);
    unsafe { std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", "1") };
    assert_eq!(search().unwrap(), valid, "the valid ownerless candidate loses on both routes");
    raw.execute(
        &format!("UPDATE search_index SET body={body_sql},kind={kind_sql} WHERE rowid=?1"),
        [rowid],
    )
    .unwrap();
    let matching: usize = raw
        .query_row(
            "SELECT COUNT(*) FROM search_index WHERE search_index MATCH 'needle'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(matching, 2, "the malformed ownerless row remains in the complete MATCH census");
    raw.close().unwrap();
    let reference = search();
    assert!(
        matches!(reference, Err(EngineError::Storage)),
        "reference must refuse malformed ownerless body/kind: {reference:?}"
    );
    unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
    let optimized = search();
    assert!(matches!(optimized, Err(EngineError::Storage)),
        "thin census must refuse malformed losing ownerless body/kind like the reference: {optimized:?}");
    opened.engine.close().unwrap();
}

#[test]
fn losing_ownerless_blob_kind_refuses_like_full_reference() {
    malformed_losing_ownerless_refuses("'needle padding padding padding padding'", "x'6e6f7465'");
}

#[test]
fn losing_ownerless_null_kind_refuses_like_full_reference() {
    malformed_losing_ownerless_refuses("'needle padding padding padding padding'", "NULL");
}

#[test]
fn losing_ownerless_invalid_utf8_kind_refuses_like_full_reference() {
    malformed_losing_ownerless_refuses(
        "'needle padding padding padding padding'",
        "CAST(x'6e6f7465ff' AS TEXT)",
    );
}

#[test]
fn losing_ownerless_blob_body_refuses_like_full_reference() {
    malformed_losing_ownerless_refuses(
        "CAST('needle padding padding padding padding' AS BLOB)",
        "'note'",
    );
}

#[test]
fn losing_ownerless_invalid_utf8_body_refuses_like_full_reference() {
    malformed_losing_ownerless_refuses(
        "CAST(x'6e6565646c652070616464696e6720ff' AS TEXT)",
        "'note'",
    );
}

#[test]
fn mixed_visibility_uses_the_reference_order_for_negative_ownerless_cursors() {
    let _serial = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("signed-cursor.sqlite");
    let engine = Engine::open_with_embedder_for_test(&path, Arc::new(Fixed)).unwrap().engine;
    engine.configure_vector_kind_for_test("doc").unwrap();
    let mut pending = node(Some("pending"), "note", "unrelated pending node");
    if let PreparedWrite::Node { state, .. } = &mut pending {
        *state = InitialState::Pending;
    }
    engine.write(&[node(Some("vector"), "doc", "nearby vector"), pending]).unwrap();
    engine.drain(10_000).unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    for (body, cursor) in [("needle alpha", -1_i64), ("needle bravo", 999999)] {
        raw.execute(
            "INSERT INTO search_index(body,kind,write_cursor) VALUES(?1,'note',?2)",
            rusqlite::params![body, cursor],
        )
        .unwrap();
    }
    raw.close().unwrap();

    let result = paired(&engine);
    let cursors =
        result.results.into_iter().take(2).map(|hit| hit.write_cursor).collect::<Vec<_>>();
    assert_eq!(cursors, [u64::MAX, 999999]);
    engine.close().unwrap();
}

#[test]
fn malformed_losing_identity_keeps_the_existing_refusals_by_route() {
    let _serial = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for (column, value) in [("source_id", "X'FF'"), ("logical_id", "CAST(X'FF' AS TEXT)")] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("malformed-losing-id.sqlite");
        let engine = Engine::open_with_embedder_for_test(&path, Arc::new(Fixed)).unwrap().engine;
        engine.configure_vector_kind_for_test("doc").unwrap();
        let mut writes = (0..15)
            .map(|i| node(Some(&format!("valid-{i}")), "note", &format!("needle candidate {i}")))
            .collect::<Vec<_>>();
        writes.push(node(Some("vector"), "doc", "unmatched vector body"));
        writes.push(node(Some("corrupt"), "note", &format!("needle {}", "dilute ".repeat(100))));
        let corrupt_cursor = engine.write(&writes).unwrap().row_cursors[16];
        engine.drain(10_000).unwrap();
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.execute(
            &format!("UPDATE canonical_nodes SET {column}={value} WHERE write_cursor=?1"),
            [corrupt_cursor],
        )
        .unwrap();
        assert!(query(&engine)
            .unwrap()
            .results
            .iter()
            .all(|hit| hit.write_cursor != corrupt_cursor));

        let mut pending = node(Some("pending"), "note", "unmatched pending row");
        if let PreparedWrite::Node { state, .. } = &mut pending {
            *state = InitialState::Pending;
        }
        engine.write(&[pending]).unwrap();
        let observed = query(&engine).unwrap_err();
        let _restore = Restore(std::env::var_os("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST"));
        unsafe { std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", "1") };
        let reference = query(&engine).unwrap_err();
        assert!(matches!(observed, EngineError::Storage));
        assert!(matches!(reference, EngineError::Storage));
        raw.close().unwrap();
        engine.close().unwrap();
    }
}

#[test]
fn extended_deferred_hydration_matches_full_sort_across_evidence_filter_recency_importance_and_ties(
) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, EvidenceSearchRequestV1, ProjectionRole, ProjectionSpec,
        PropertyComparisonOp, PropertyEntityClass, PropertyPredicate, PropertyValue,
        ProvenancedNodeV1, ReadContextV1, SearchFilter, SourceDependencyRegistrationV1,
        SourceLocator, SourceRevisionId, SourceVersionId, WriteProvenanceV1,
    };
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, BTreeSet};

    let sha_hex = |s: &str| -> String {
        Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
    };

    let _serial = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let _restore = Restore(std::env::var_os("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("extended-opt3a{SQLITE_SUFFIX}"));
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Fixed)).unwrap();
    let engine = &opened.engine;

    let mut specs = vec![ProjectionSpec {
        name: "body_vec".into(),
        roles: BTreeSet::from([ProjectionRole::Searchable]),
        source: None,
        fts: None,
        vector: Some(fathomdb_engine::ProjectionVector::default()),
        entity_class: PropertyEntityClass::Node,
    }];
    for i in 0..4 {
        specs.push(ProjectionSpec {
            name: format!("p{i}"),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            source: None,
            fts: None,
            vector: None,
            entity_class: PropertyEntityClass::Node,
        });
    }
    engine.configure_projections(&specs, &[]).unwrap();

    // Seed 2 canonical sources (1 active, 1 to be superseded later) + 40 provenanced derived chunks
    // with varied and tied BM25 lengths + an active body-bearing edge.
    let src_active_body = "canonical source active needle document";
    let src_active_hash = sha_hex(src_active_body);
    let src_retired_body = "canonical source retired needle document";
    let src_retired_hash = sha_hex(src_retired_body);

    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "source_doc".into(),
                body: src_active_body.into(),
                logical_id: Some("src-node-active".into()),
                source_id: SourceId::new("src:active").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(BTreeMap::from([(
                    "p0".into(),
                    PropertyValue::String("bucket-a".into()),
                )])),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("srev-active").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "source_doc".into(),
                body: src_retired_body.into(),
                logical_id: Some("src-node-retired".into()),
                source_id: SourceId::new("src:retired").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(BTreeMap::from([(
                    "p0".into(),
                    PropertyValue::String("bucket-b".into()),
                )])),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("srev-retired").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
            }),
        ])
        .unwrap();

    let mut chunk_writes = Vec::new();
    let mut deps = Vec::new();
    for i in 0..40_usize {
        let is_retired_src = i >= 35;
        let (srev, shash, sid, bucket) = if is_retired_src {
            ("srev-retired", src_retired_hash.as_str(), "src:retired", "bucket-b")
        } else {
            ("srev-active", src_active_hash.as_str(), "src:active", "bucket-a")
        };
        let drev = format!("drev-{i:02}");
        // Create deliberate BM25 tie groups (groups of 5 with identical token counts)
        let pad = "filler ".repeat((i / 5) * 3);
        let body = format!("needle chunk {i:02} {pad}");
        let mut props = BTreeMap::new();
        props.insert("p0".into(), PropertyValue::String(bucket.into()));
        props.insert("p1".into(), PropertyValue::Int((i % 4) as i64));
        chunk_writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "chunk".into(),
            body,
            logical_id: Some(format!("chunk:{i:02}")),
            source_id: SourceId::new(sid).unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new(drev.clone()).unwrap(),
                SourceVersionId::new("v1").unwrap(),
                SourceRevisionId::new(srev).unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(shash).unwrap(),
            ),
        }));
        deps.push(SourceDependencyRegistrationV1::new(format!("dep-{i:02}"), srev, drev).unwrap());
    }
    let chunk_receipt = engine.write(&chunk_writes).unwrap();
    for dep in deps {
        engine.register_source_dependency(dep).unwrap();
    }
    // Add a body-bearing edge so `search_index_edges` is non-empty on the extended path.
    engine
        .write(&[PreparedWrite::Edge {
            kind: "relates".into(),
            from: "chunk:00".into(),
            to: "chunk:01".into(),
            body: Some("needle edge link".into()),
            source_id: SourceId::new("src:active").unwrap(),
            logical_id: Some("edge:00".into()),
            t_valid: None,
            t_invalid: None,
            confidence: Some(0.8),
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        }])
        .unwrap();
    engine.drain(15_000).unwrap();

    // Set non-null importance on several chunks to test importance reweighting parity.
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        for (idx, &wc) in chunk_receipt.row_cursors.iter().take(10).enumerate() {
            raw.execute(
                "UPDATE canonical_nodes SET importance=?1 WHERE write_cursor=?2",
                rusqlite::params![1.0 + (idx as f64) * 0.25, wc as i64],
            )
            .unwrap();
        }
    }

    let strip_corr = |mut r: SearchResult| -> SearchResult {
        if let Some(exp) = r.explanation.as_mut() {
            exp.correlation_id.clear();
            exp.trace.timings_ms = None;
        }
        r
    };
    let compare_pair = |label: &str, f: &dyn Fn() -> SearchResult| {
        unsafe { std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", "1") };
        let reference = strip_corr(f());
        unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
        let optimized = strip_corr(f());
        assert_eq!(optimized, reference, "mismatch vs reference full-sort on {label}");
        optimized
    };

    // 1. Filtered hybrid (`kind` + property predicate)
    let mut filter = SearchFilter::default();
    filter.kind = Some("chunk".into());
    filter.property_predicates.push(PropertyPredicate::Compare {
        key: "p0".into(),
        op: PropertyComparisonOp::Eq,
        value: PropertyValue::String("bucket-a".into()),
    });
    let filtered_res = compare_pair("filtered_hybrid", &|| {
        engine.search_filtered_with_limit("needle", Some(filter.clone()), 12).unwrap()
    });
    assert_eq!(filtered_res.results.len(), 12);

    // 2. Recency + importance + explain hybrid (non-graph extended deferred path)
    #[cfg(feature = "test-hooks")]
    {
        engine.set_recency_reweight_enabled_for_test(true);
        engine.set_importance_reweight_enabled_for_test(true);
    }
    compare_pair("recency_importance_and_explain", &|| {
        engine
            .search_reranked_view_with_limit(
                "needle",
                Some(filter.clone()),
                0,
                false,
                0.3,
                0,
                true,
                &ReadView::default(),
                12,
            )
            .unwrap()
    });
    #[cfg(feature = "test-hooks")]
    {
        engine.set_recency_reweight_enabled_for_test(false);
        engine.set_importance_reweight_enabled_for_test(false);
    }

    // 3. Text-only tied BM25 rank stream
    let text_res = compare_pair("text_only_ties", &|| {
        engine.search_text_only_with_limit("needle", 12).unwrap()
    });
    assert_eq!(text_res.results.len(), 12);

    // 4. `search_with_evidence` with both `include_explanation = false` and `true`
    let frozen = engine
        .freeze_read_context(&ReadContextV1::new(ReadView::default(), filter.clone()).unwrap())
        .unwrap();
    for include_explanation in [false, true] {
        let mut req = EvidenceSearchRequestV1::new("needle".to_string(), frozen.clone());
        req.limit = 12;
        req.include_explanation = include_explanation;
        unsafe { std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", "1") };
        let ref_ev = engine.search_with_evidence(&req).unwrap();
        unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
        let opt_ev = engine.search_with_evidence(&req).unwrap();
        assert_eq!(
            strip_corr(opt_ev.search_result),
            strip_corr(ref_ev.search_result),
            "search_with_evidence(explain={include_explanation}) search_result diverged"
        );
        let opt_revs: Vec<_> = opt_ev.evidence.iter().map(|e| &e.artifact_revision_id).collect();
        let ref_revs: Vec<_> = ref_ev.evidence.iter().map(|e| &e.artifact_revision_id).collect();
        assert_eq!(opt_revs, ref_revs);
    }

    // 4b. `use_graph_arm = true` with `FusedTopK` (`graph_seed_k = 5`) and `Both`
    // (matching graph-auto hybrid + evidence + CE rerank parity against full sort)
    for seed_mode in
        [fathomdb_engine::GraphSeedMode::FusedTopK, fathomdb_engine::GraphSeedMode::Both]
    {
        let mut req = EvidenceSearchRequestV1::new("needle".to_string(), frozen.clone());
        req.limit = 12;
        req.use_graph_arm = true;
        req.graph_seed = seed_mode;
        req.graph_seed_k = 5;
        req.include_explanation = true;
        unsafe { std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", "1") };
        let ref_ev = engine.search_with_evidence(&req).unwrap();
        unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
        let opt_ev = engine.search_with_evidence(&req).unwrap();
        assert_eq!(
            strip_corr(opt_ev.search_result),
            strip_corr(ref_ev.search_result),
            "graph_arm(seed={seed_mode:?}) search_result diverged"
        );
        let opt_revs: Vec<_> = opt_ev.evidence.iter().map(|e| &e.artifact_revision_id).collect();
        let ref_revs: Vec<_> = ref_ev.evidence.iter().map(|e| &e.artifact_revision_id).collect();
        assert_eq!(opt_revs, ref_revs);
    }

    // 5. Supersede `src-node-retired` so `vector_arm_requires_fallback` MUST return true
    // and per-row dependency eligibility MUST hide chunks 35..40 identically on both routes!
    engine
        .write(&[PreparedWrite::Node {
            kind: "source_doc".into(),
            body: "replacement retired source".into(),
            logical_id: Some("src-node-retired".into()),
            source_id: SourceId::new("src:retired").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
    engine.drain(15_000).unwrap();
    let after_supersede = compare_pair("post_source_supersede_fallback", &|| {
        engine.search_with_limit("needle", 50).unwrap()
    });
    for retired_i in 35..40_usize {
        let retired_id = format!("chunk:{retired_i:02}");
        assert!(
            after_supersede.results.iter().all(|h| h.id.value != retired_id),
            "derived chunk {retired_id} from superseded source leaked into results"
        );
    }

    // 6. Fail-closed check: corrupting a losing `search_index` row under filtered hybrid
    // MUST still return `EngineError::Storage`.
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        let losing_wc = chunk_receipt.row_cursors[34] as i64;
        raw.execute(
            "UPDATE search_index SET body = 'needle forged loser' WHERE write_cursor = ?1",
            [losing_wc],
        )
        .unwrap();
    }
    unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
    let corrupt_err = engine.search_filtered_with_limit("needle", Some(filter), 5);
    assert!(
        matches!(corrupt_err, Err(EngineError::Storage)),
        "extended deferred hydration must refuse corrupt losing search_index row: {corrupt_err:?}"
    );

    opened.engine.close().unwrap();
}

#[test]
fn graph_evidence_reranks_seeds_and_scores_new_winners_once_on_both_routes() {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, EmbedderChoice, EvidenceGraphOriginV1,
        EvidenceResolveRequestV1, EvidenceSearchRequestV1, GraphSeedMode, ProvenancedEdgeV1,
        ProvenancedNodeV1, ReadContextV1, SearchFilter, SourceLocator, SourceRevisionId,
        SourceVersionId, WriteProvenanceV1,
    };
    use sha2::{Digest, Sha256};

    let _serial = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = Restore(std::env::var_os("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST"));
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_choice(dir.path().join("ce-route.sqlite"), EmbedderChoice::None)
        .unwrap()
        .engine;
    let bodies = [
        ("lexical", "magnetar magnetar magnetar"),
        ("promoted", "magnetar with a much longer string of unrelated words"),
        ("neighbor", "graph only survivor"),
    ];
    let mut writes = Vec::new();
    for (id, body) in bodies {
        writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some(id.into()),
            kind: "note".into(),
            body: body.into(),
            source_id: SourceId::new(id).unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new(format!("{id}-r")).unwrap(),
                SourceVersionId::new(format!("{id}-v")).unwrap(),
            ),
        }));
    }
    writes.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
        logical_id: Some("traverse".into()),
        kind: "link".into(),
        from: "promoted".into(),
        to: "neighbor".into(),
        body: None,
        source_id: SourceId::new("promoted").unwrap(),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new("edge-r").unwrap(),
            SourceVersionId::new("promoted-v").unwrap(),
            SourceRevisionId::new("promoted-r").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(
                Sha256::digest(bodies[1].1).iter().map(|b| format!("{b:02x}")).collect::<String>(),
            )
            .unwrap(),
        ),
    }));
    engine.write(&writes).unwrap();
    engine.drain(10_000).unwrap();
    let ctx = engine
        .freeze_read_context(
            &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        )
        .unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&calls);
    let _scorer = fathomdb_engine::install_test_ce_scorer_for_test(
        "magnetar",
        Arc::new(move |_, passages| {
            let mut log = recorder.lock().unwrap();
            passages
                .iter()
                .map(|p| {
                    log.push((*p).to_owned());
                    if *p == bodies[1].1 {
                        5.0
                    } else if *p == bodies[2].1 {
                        4.0
                    } else {
                        -5.0
                    }
                })
                .collect()
        }),
    );
    for mode in [GraphSeedMode::FusedTopK, GraphSeedMode::Both] {
        let mut reference = None;
        for full_sort in [true, false] {
            if full_sort {
                unsafe { std::env::set_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST", "1") };
            } else {
                unsafe { std::env::remove_var("FATHOMDB_FTS_FORCE_FULL_SORT_FOR_TEST") };
            }
            let mut req = EvidenceSearchRequestV1::new("magnetar".into(), ctx.clone())
                .with_use_graph_arm(true)
                .with_graph_seed(mode)
                .with_explain(true)
                .with_limit(10);
            req.graph_seed_k = 1;
            let baseline = engine.search_with_evidence(&req).unwrap();
            assert_eq!(baseline.search_result.results[0].id.value, "lexical");
            if mode == GraphSeedMode::FusedTopK {
                assert!(baseline.search_result.results.iter().all(|h| h.id.value != "neighbor"));
            }
            let req = req.with_rerank_depth(10).with_pool_n(10).with_alpha(0.95);
            calls.lock().unwrap().clear();
            let res = engine.search_with_evidence(&req).unwrap();
            let mut seen = calls.lock().unwrap().clone();
            seen.sort();
            let mut expected = bodies.map(|(_, body)| body.to_owned());
            expected.sort();
            assert_eq!(seen, expected);
            let ids: Vec<_> =
                res.search_result.results.iter().map(|h| h.id.value.clone()).collect();
            let i = ids.iter().position(|id| id == "neighbor").expect("CE winner seeded traversal");
            let resolved = engine
                .resolve_evidence(&EvidenceResolveRequestV1 {
                    schema_version: 1,
                    evidence_ref: res.evidence[i].evidence_ref.clone(),
                    context: ctx.clone(),
                })
                .unwrap();
            assert_eq!(resolved.source_id, "neighbor");
            assert!(matches!(
                resolved.projection_origin.graph_origin,
                Some(EvidenceGraphOriginV1::Traversal { hop_count: 1, .. })
            ));
            if let Some(prior) = &reference {
                assert_eq!(prior, &(ids, resolved));
            } else {
                reference = Some((ids, resolved));
            }
        }
    }
    // Same candidate bodies, different query and opposite winning seed.
    let next_calls = Arc::clone(&calls);
    let second_query = "magnetar magnetar";
    let _second_scorer = fathomdb_engine::install_test_ce_scorer_for_test(
        second_query,
        Arc::new(move |query, passages| {
            assert_eq!(query, "magnetar magnetar");
            let mut seen = next_calls.lock().unwrap();
            passages
                .iter()
                .map(|p| {
                    seen.push((*p).to_owned());
                    if *p == bodies[0].1 {
                        5.0
                    } else {
                        -5.0
                    }
                })
                .collect()
        }),
    );
    calls.lock().unwrap().clear();
    let req = EvidenceSearchRequestV1::new(second_query.into(), ctx)
        .with_graph_seed(GraphSeedMode::FusedTopK)
        .with_graph_seed_k(1)
        .with_use_graph_arm(true)
        .with_rerank_depth(10)
        .with_pool_n(10)
        .with_alpha(0.95);
    let second = engine.search_with_evidence(&req).unwrap();
    assert_eq!(second.search_result.results[0].id.value, "lexical");
    assert!(second.search_result.results.iter().all(|hit| hit.id.value != "neighbor"));
    let mut seen = calls.lock().unwrap().clone();
    seen.sort();
    let mut expected = [bodies[0].1, bodies[1].1];
    expected.sort();
    assert_eq!(seen, expected);
    engine.close().unwrap();
}
