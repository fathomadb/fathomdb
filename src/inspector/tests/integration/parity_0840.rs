use crate::{fixtures, policy::Policy, session::Session, storage::Reader, worker::dispatch};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

fn find_node_handle(reader: &mut Reader, logical_id: &str, scope: Option<&str>) -> String {
    let mut filter = json!({"identity": logical_id});
    if let Some(s) = scope {
        filter["scope"] = json!(s);
    }
    let page = dispatch(
        reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": filter}),
    )
    .expect("page seed node");
    page["items"]
        .as_array()
        .expect("page items")
        .iter()
        .find(|item| {
            item["logical_id"] == logical_id && (scope.is_none() || item["scope"] == scope.unwrap())
        })
        .expect("matching seed node")
        .get("handle")
        .and_then(Value::as_str)
        .expect("seed handle")
        .to_string()
}

fn is_opaque_graph_cursor(cursor: &str) -> bool {
    cursor.len() == 33
        && cursor.starts_with('g')
        && cursor[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[test]
fn parity_0840_catalog_and_metrics_surface_scope_isolated_vector_retention_and_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::parity_0840(dir.path());
    let before_sha: Vec<u8> = Sha256::digest(std::fs::read(&path).unwrap()).to_vec();

    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    // 1. Unscoped catalog_scoped & metrics report Schema 42 + vector_retention == "active_only".
    let cat_all = dispatch(&mut reader, json!({"op": "catalog"})).expect("unscoped catalog");
    assert_eq!(cat_all["database"]["schema"], 42);
    assert_eq!(cat_all["database"]["vector_retention"], "active_only");

    let vc_all = &cat_all["database"]["vector_chunks"];
    let all_total = vc_all["total_chunks"].as_u64().expect("total_chunks");
    let all_with_active =
        vc_all["chunks_with_active_heads"].as_u64().expect("chunks_with_active_heads");
    let all_live = vc_all["live_vectors"].as_u64().expect("live_vectors");
    let all_active_heads = vc_all["active_head_vectors"].as_u64().expect("active_head_vectors");
    let all_non_active =
        vc_all["non_active_live_vectors"].as_u64().expect("non_active_live_vectors");
    let all_dead = vc_all["dead_slots"].as_u64().expect("dead_slots");

    assert!(all_total >= 3, "expected multiple vector chunks across scopes, got {vc_all}");
    assert!(all_with_active >= 2, "expected chunks_with_active_heads >= 2, got {vc_all}");
    assert_eq!(all_non_active, all_live.saturating_sub(all_active_heads));
    assert!(
        all_non_active >= 1,
        "expected Pending staged vector in non_active_live_vectors: {vc_all}"
    );
    assert!(all_dead >= 3, "expected observable dead slots across scopes: {vc_all}");

    let met_all = dispatch(&mut reader, json!({"op": "metrics"})).expect("unscoped metrics");
    assert_eq!(met_all["vector_retention"], "active_only");
    assert_eq!(met_all["vector_chunks"], *vc_all);

    // 2. Scope-filtered catalog_scoped & metrics for default scope "" and "tenant-b":
    //    strict scope isolation (no cross-scope leakage; sum of scopes == unscoped total).
    let cat_def =
        dispatch(&mut reader, json!({"op": "catalog", "scope": ""})).expect("default catalog");
    let cat_tb = dispatch(&mut reader, json!({"op": "catalog", "scope": "tenant-b"}))
        .expect("tenant-b catalog");
    let cat_none = dispatch(&mut reader, json!({"op": "catalog", "scope": "nonexistent-scope"}))
        .expect("empty scope catalog");

    let vc_def = &cat_def["database"]["vector_chunks"];
    let vc_tb = &cat_tb["database"]["vector_chunks"];
    let vc_none = &cat_none["database"]["vector_chunks"];

    assert_eq!(cat_def["database"]["vector_retention"], "active_only");
    assert_eq!(cat_tb["database"]["vector_retention"], "active_only");

    // tenant-b has 3 active notes + 1 superseded (retired) slot, 0 pending notes.
    assert_eq!(vc_tb["active_head_vectors"], 3, "tenant-b active_head_vectors: {vc_tb}");
    assert_eq!(
        vc_tb["non_active_live_vectors"], 0,
        "tenant-b must not leak default pending vector: {vc_tb}"
    );
    assert_eq!(vc_tb["live_vectors"], 3, "tenant-b live_vectors: {vc_tb}");
    assert_eq!(vc_tb["dead_slots"], 1, "tenant-b dead_slots: {vc_tb}");
    assert!(vc_tb["total_chunks"].as_u64().unwrap() >= 1);
    assert!(vc_def["total_chunks"].as_u64().unwrap() >= 2);
    assert!(vc_def["non_active_live_vectors"].as_u64().unwrap() >= 1);

    // Exact partition invariant across the two scopes.
    for key in [
        "total_chunks",
        "chunks_with_active_heads",
        "live_vectors",
        "active_head_vectors",
        "non_active_live_vectors",
        "dead_slots",
    ] {
        assert_eq!(
            vc_def[key].as_u64().unwrap() + vc_tb[key].as_u64().unwrap(),
            vc_all[key].as_u64().unwrap(),
            "scope partition mismatch for {key}: def={vc_def} tb={vc_tb} all={vc_all}"
        );
        assert_eq!(vc_none[key], 0, "nonexistent scope must report 0 for {key}: {vc_none}");
    }

    // Metrics endpoint matches catalog_scoped for every scope filter.
    let met_def =
        dispatch(&mut reader, json!({"op": "metrics", "scope": ""})).expect("default metrics");
    let met_tb = dispatch(&mut reader, json!({"op": "metrics", "scope": "tenant-b"}))
        .expect("tenant-b metrics");
    assert_eq!(met_def["vector_retention"], "active_only");
    assert_eq!(met_def["vector_chunks"], *vc_def);
    assert_eq!(met_tb["vector_retention"], "active_only");
    assert_eq!(met_tb["vector_chunks"], *vc_tb);

    drop(reader);
    // Inspector must stay strictly read-only on inspected DB bytes.
    let after_sha: Vec<u8> = Sha256::digest(std::fs::read(&path).unwrap()).to_vec();
    assert_eq!(before_sha, after_sha, "Inspector must never mutate inspected database bytes");
}

#[test]
fn parity_0840_all_revisions_default_and_missing_profile_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let cat = dispatch(&mut reader, json!({"op": "catalog"})).expect("catalog all_revisions");
    assert_eq!(cat["database"]["vector_retention"], "all_revisions");
    assert_eq!(cat["database"]["vector_chunks"]["total_chunks"], 0);
    let met = dispatch(&mut reader, json!({"op": "metrics"})).expect("metrics all_revisions");
    assert_eq!(met["vector_retention"], "all_revisions");
    assert_eq!(met["vector_chunks"]["total_chunks"], 0);
    drop(reader);

    // Defensive fallback: if the 'default' profile row is absent on a direct connection,
    // Reader::read_vector_retention defaults to "all_revisions".
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute("DELETE FROM _fathomdb_embedder_profiles WHERE profile = 'default'", []).unwrap();
    assert_eq!(Reader::read_vector_retention(&conn).unwrap(), "all_revisions");
}

#[test]
fn parity_0840_staged_cutover_records_properties_and_high_fanout_graph_pagination() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::parity_0840(dir.path());
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    // 1. Inspect post-ActivateStagedSource parent (v2 active with properties), derived chunks,
    //    and retired v1 parent.
    let v2_handle = find_node_handle(&mut reader, "doc:staged-parent-v2", Some(""));
    let v2_detail = dispatch(&mut reader, json!({"op": "detail", "handle": v2_handle}))
        .expect("detail doc:staged-parent-v2");
    assert_eq!(v2_detail["record"]["superseded_at"], Value::Null);
    let v2_props_text = v2_detail["record"]["properties"].to_string();
    assert!(v2_props_text.contains("cutover_ok"), "expected v2 properties in {v2_detail}");
    assert!(v2_props_text.contains("42"), "expected v2 rank property in {v2_detail}");

    let chunk_handle = find_node_handle(&mut reader, "chunk:v2-1", Some(""));
    let chunk_detail = dispatch(&mut reader, json!({"op": "detail", "handle": chunk_handle}))
        .expect("detail chunk:v2-1");
    assert_eq!(chunk_detail["record"]["superseded_at"], Value::Null);
    assert!(
        chunk_detail["record"]["properties"].to_string().contains("staged-cutover"),
        "expected derived chunk properties in {chunk_detail}"
    );

    let v1_handle = find_node_handle(&mut reader, "doc:staged-parent", Some(""));
    let v1_detail = dispatch(&mut reader, json!({"op": "detail", "handle": v1_handle}))
        .expect("detail retired doc:staged-parent");
    assert_ne!(
        v1_detail["record"]["superseded_at"],
        Value::Null,
        "retired v1 parent must record superseded_at: {v1_detail}"
    );

    // 2. High-fanout hub (> 100 active edges: 105 leaves) paginates cleanly with result_limit=50.
    let hub_handle = find_node_handle(&mut reader, "hub-0840", Some(""));
    let mut collected = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0usize;
    loop {
        pages += 1;
        assert!(pages <= 5, "high-fanout pagination loop did not terminate");
        let mut req = json!({
            "op": "graph_serving",
            "handle": hub_handle,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 50,
        });
        if let Some(c) = &cursor {
            req["cursor"] = json!(c);
        }
        let resp = dispatch(&mut reader, req).expect("graph_serving page");
        assert!(
            !resp.to_string().contains("fdbgc1."),
            "raw fdbgc1. token leaked in graph_serving response"
        );
        for item in resp["items"].as_array().unwrap() {
            collected.push(item["target"]["logical_id"].as_str().unwrap().to_string());
        }
        let qc = &resp["query_context"];
        if qc["complete"] == true {
            assert_eq!(qc["next_cursor"], Value::Null);
            break;
        }
        assert_eq!(qc["truncation_reason"], "result_limit");
        let next = qc["next_cursor"].as_str().expect("next_cursor");
        assert!(is_opaque_graph_cursor(next), "opaque cursor expected, got {next}");
        cursor = Some(next.to_string());
    }
    assert_eq!(pages, 3, "105 edges at limit 50 must span 3 pages (50 + 50 + 5)");
    assert_eq!(collected.len(), 105);
    let unique: BTreeSet<_> = collected.into_iter().collect();
    assert_eq!(unique.len(), 105, "all 105 high-fanout leaves must be unique");
}

#[test]
fn parity_0840_active_only_model_ready_requires_terminal_for_superseded_enrolled_nodes() {
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use fathomdb_engine::{
        Engine, EngineConfig, InitialState, PreparedWrite, SourceId, TestEmbedderChoice,
        VectorRetentionMode,
    };
    use std::sync::Arc;

    #[derive(Debug)]
    struct ReadyEmbedder {
        dim: u32,
    }
    impl Embedder for ReadyEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new(
                env!("INSPECTOR_DEFAULT_NAME"),
                env!("INSPECTOR_DEFAULT_REVISION"),
                self.dim,
            )
        }
        fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
            let mut v = vec![0.0_f32; self.dim as usize];
            let len = v.len();
            for (i, b) in text.bytes().enumerate() {
                v[i % len] += (f32::from(b) + 1.0) / 256.0;
            }
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
            for x in &mut v {
                *x /= norm;
            }
            Ok(v)
        }
    }

    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("active-only-ready.sqlite");
    let dim: u32 = env!("INSPECTOR_DEFAULT_DIMENSION").parse().unwrap();
    {
        let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        let engine = Engine::open_with_test_choice_and_config_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::new(ReadyEmbedder { dim })),
            cfg,
        )
        .unwrap()
        .engine;
        engine.configure_vector_kind_for_test("note").unwrap();
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".into(),
                body: "active-only initial body v1".into(),
                source_id: SourceId::new("src:ao-ready").unwrap(),
                logical_id: Some("ao-note-1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        engine.drain(30_000).unwrap();
        // Supersede v1 -> under ActiveOnly, v1's vector is retired while its 'up_to_date'
        // terminal row remains.
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".into(),
                body: "active-only replacement body v2".into(),
                source_id: SourceId::new("src:ao-ready").unwrap(),
                logical_id: Some("ao-note-1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        engine.drain(30_000).unwrap();
        engine.close().unwrap();
    }

    // Seed the 45-row embed probe baseline so `model::ready()` reaches the debt check, and
    // verify the superseded row indeed has its vector retired under ActiveOnly.
    let superseded_cursor: i64 = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let probe_vec = vec![0_u8; dim as usize * 4];
        for ordinal in 0..45_i64 {
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_embed_probe(\
                     probe_ordinal, probe_text, reference_vec, embedder_name, embedder_revision, dim\
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    ordinal,
                    format!("probe-{ordinal}"),
                    probe_vec,
                    env!("INSPECTOR_DEFAULT_NAME"),
                    env!("INSPECTOR_DEFAULT_REVISION"),
                    dim,
                ],
            )
            .unwrap();
        }
        let cursor: i64 = conn
            .query_row(
                "SELECT n.write_cursor FROM canonical_nodes n \
                 JOIN _fathomdb_vector_kinds k ON k.kind = n.kind \
                 WHERE octet_length(n.body) > 0 AND n.superseded_at IS NOT NULL \
                 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("expected superseded enrolled note");
        let has_vec: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE write_cursor = ?1)",
                [cursor],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!has_vec, "ActiveOnly supersession must retire vector rows for cursor {cursor}");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        cursor
    };

    // Under ActiveOnly, a superseded enrolled node with 'up_to_date' terminal and retired vector
    // rows does NOT report debt, so a clean ActiveOnly store reports ready() == true.
    assert!(
        crate::worker::model::ready(&path, false),
        "clean ActiveOnly store with up_to_date terminals must report model::ready() == true"
    );

    // Removing the 'up_to_date' terminal row from the superseded enrolled node MUST report debt
    // even under ActiveOnly (matching engine projection_generation.rs semantics).
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let deleted = conn
            .execute(
                "DELETE FROM _fathomdb_projection_terminal WHERE write_cursor = ?1",
                [superseded_cursor],
            )
            .unwrap();
        assert_eq!(deleted, 1, "expected terminal row for superseded cursor {superseded_cursor}");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    }
    assert!(
        !crate::worker::model::ready(&path, false),
        "ActiveOnly superseded enrolled node missing 'up_to_date' terminal must report debt"
    );
}

#[test]
fn parity_0840_read_vector_chunks_clamps_per_row_against_tampered_chunk_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    let conn = rusqlite::Connection::open(&path).unwrap();

    // Insert one healthy chunk (row_count=10, live_count=6, active_head_count=4 ->
    // non_active_live=2, dead_slots=4) and one tampered chunk in the same scope where
    // live_count > row_count (row_count=2, live_count=20 -> raw diff -18) and
    // active_head_count > live_count (active_head_count=50 -> raw diff -30).
    let insert_sql = "INSERT INTO _fathomdb_vector_chunks(\
            scope, kind, source_type, row_count, live_count, active_head_count,\
            min_valid_from, max_valid_until, min_created_at, max_created_at,\
            rowids_blob, bin_blob, active_mask,\
            lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,\
            statuses_blob, quant_factors_blob\
         ) VALUES (?1, 'note', 'node', ?2, ?3, ?4, 0, 100, 0, 100, X'00', X'00', X'00', X'00', X'00', X'00', X'00', X'00', NULL)";
    conn.execute(insert_sql, rusqlite::params!["", 10_i64, 6_i64, 4_i64]).unwrap();
    conn.execute(insert_sql, rusqlite::params!["", 2_i64, 20_i64, 50_i64]).unwrap();

    for scope_filter in [None, Some("")] {
        let metrics = Reader::read_vector_chunks(&conn, scope_filter).unwrap();
        assert_eq!(metrics["total_chunks"], 2, "scope={scope_filter:?}: {metrics}");
        assert_eq!(metrics["chunks_with_active_heads"], 2, "scope={scope_filter:?}: {metrics}");
        assert_eq!(metrics["live_vectors"], 26, "scope={scope_filter:?}: {metrics}");
        assert_eq!(metrics["active_head_vectors"], 54, "scope={scope_filter:?}: {metrics}");
        assert_eq!(
            metrics["non_active_live_vectors"], 2,
            "tampered chunk must not cancel healthy chunk non_active_live_vectors (scope={scope_filter:?}): {metrics}"
        );
        assert_eq!(
            metrics["dead_slots"], 4,
            "tampered chunk must not cancel healthy chunk dead_slots (scope={scope_filter:?}): {metrics}"
        );
    }
}

#[test]
fn scale_admission_allows_over_110k_rows_and_uses_artifact_revision_index_seek() {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, EmbedderChoice, Engine, SourceLocator, SourceRevisionId,
        SourceVersionId, WriteProvenanceV1,
    };

    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    let opened = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap();

    // Seed provenanced source + derived hub/target/edge so graph_serving exercises
    // _fathomdb_artifact_revisions and _fathomdb_source_links.
    let src_body = "scale canonical source body with normal length around two hundred bytes for admission verification padding text 0123456789abcdef0123456789abcdef0123456789abcdef";
    let src_digest: String =
        Sha256::digest(src_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("scale-src-v1").unwrap(),
            SourceRevisionId::new("scale-src-r1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(src_digest.clone()).unwrap(),
        )
    };
    opened
        .engine
        .write(&[fixtures::provenanced_node(
            Some("scale-src"),
            src_body,
            "fixture:scale-is10",
            None,
            WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("scale-src-r1").unwrap(),
                SourceVersionId::new("scale-src-v1").unwrap(),
            ),
        )])
        .unwrap();
    opened
        .engine
        .write(&[
            fixtures::provenanced_node(
                Some("scale-hub"),
                "scalebeacon hub node with normal ~200 byte body for scale admission testing padding 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "fixture:scale-is10",
                None,
                derived("scale-hub-r1"),
            ),
            fixtures::provenanced_node(
                Some("scale-target-0"),
                "scale target node with normal ~200 byte body for scale admission testing padding 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "fixture:scale-is10",
                None,
                derived("scale-target-0-r1"),
            ),
            fixtures::provenanced_edge(
                "links",
                "scale-hub",
                "scale-target-0",
                "fixture:scale-is10",
                Some("scale-hub-edge-0"),
                None,
                None,
                None,
                None,
                derived("scale-hub-edge-0-r1"),
            ),
        ])
        .unwrap();

    // Write 250 normal ~200 B body nodes via Engine (populates canonical_nodes + search_index +
    // search_index_v2 with real Engine FTS materialization).
    let normal_nodes: Vec<_> = (0..250_usize)
        .map(|i| {
            let keyword = if i < 5 { "scalebeacon" } else { "normalterm" };
            fixtures::node(
                &format!("scale-n-{i}"),
                &format!(
                    "{keyword} node {i:05} normal body content padding to roughly two hundred bytes for realistic Schema 42 scale admission verification 0123456789abcdef0123456789abcdef"
                ),
            )
        })
        .collect();
    opened.engine.write(&normal_nodes).unwrap();
    opened.engine.close().unwrap();

    // Batch-insert 110,000 bodyless edges in one SQLite transaction using the Schema 42
    // coalescing protocol (setting coalescing=0 before the final row so visibility watermarks
    // advance cleanly) so total rows across both the 4 graph_admission tables and the 6
    // lexical_admission tables exceed 110,000 while keeping test execution fast (~1s).
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let base_cursor: i64 = conn
            .query_row(
                "SELECT MAX(c) FROM (\
                     SELECT COALESCE(MAX(write_cursor), 0) AS c FROM canonical_nodes \
                     UNION ALL \
                     SELECT COALESCE(MAX(write_cursor), 0) AS c FROM canonical_edges\
                 )",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute_batch(
            "PRAGMA synchronous = OFF; BEGIN; \
             UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;",
        )
        .unwrap();
        conn.execute(
            "WITH RECURSIVE cnt(x) AS (\
                 SELECT 1 \
                 UNION ALL \
                 SELECT x + 1 FROM cnt WHERE x < 109999\
             ) \
             INSERT INTO canonical_edges(\
                 write_cursor, kind, from_id, to_id, source_id, logical_id, body, scope\
             ) \
             SELECT ?1 + x, 'bulk', 'scale-n-' || (x % 250), 'scale-n-' || ((x + 1) % 250), \
                    'fixture:scale-is10', 'scale-e-' || x, NULL, '' \
             FROM cnt",
            [base_cursor],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO canonical_edges(\
                 write_cursor, kind, from_id, to_id, source_id, logical_id, body, scope\
             ) VALUES (?1, 'bulk', 'scale-n-0', 'scale-n-1', 'fixture:scale-is10', 'scale-e-110000', NULL, '')",
            [base_cursor + 110_000],
        )
        .unwrap();
        conn.execute_batch("COMMIT; PRAGMA synchronous = NORMAL; PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }

    // Confirm real row counts exceed 110,000 across the admission tables and verify EXPLAIN QUERY PLAN.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let graph_rows: u64 = conn
            .query_row(
                "SELECT (SELECT count(*) FROM canonical_nodes) \
                      + (SELECT count(*) FROM canonical_edges) \
                      + (SELECT count(*) FROM _fathomdb_artifact_revisions) \
                      + (SELECT count(*) FROM _fathomdb_source_links)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(graph_rows > 110_000, "expected >110k graph rows, got {graph_rows}");
        let lexical_rows: u64 = conn
            .query_row(
                "SELECT (SELECT count(*) FROM canonical_nodes) \
                      + (SELECT count(*) FROM canonical_edges) \
                      + (SELECT count(*) FROM search_index_content) \
                      + (SELECT count(*) FROM search_index_edges_content) \
                      + (SELECT count(*) FROM search_index_v2_content) \
                      + (SELECT count(*) FROM property_search_index_content)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(lexical_rows > 110_000, "expected >110k lexical rows, got {lexical_rows}");

        // Verify graph_admission's canonical_nodes EXISTS subquery seeks _fathomdb_artifact_revisions by index.
        let eqp_sql =
            format!("EXPLAIN QUERY PLAN {}", crate::storage::graph::GRAPH_ADMISSION_NODES_SQL);
        let mut stmt = conn.prepare(&eqp_sql).unwrap();
        let details: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let joined = details.join("\n");
        assert!(
            details.iter().any(|d| d.contains("SEARCH")
                && d.contains("_fathomdb_artifact_revisions")
                && d.contains("INDEX")),
            "expected index SEARCH on _fathomdb_artifact_revisions, got:\n{joined}"
        );
        assert!(
            !details
                .iter()
                .any(|d| d.contains("SCAN") && d.contains("_fathomdb_artifact_revisions")),
            "unexpected full SCAN on _fathomdb_artifact_revisions:\n{joined}"
        );
    }

    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    // 1. Lexical Route::Body must succeed with status: "complete".
    let lex = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "body",
            "query": "scalebeacon",
            "property": null,
            "filter": {},
            "view": {},
            "limit": 10,
        }),
    )
    .expect("lexical Route::Body must succeed on >110k-row normal store");
    assert_eq!(lex["status"], "complete");
    assert!(
        !lex["items"].as_array().unwrap().is_empty(),
        "expected lexical hits on scalebeacon: {lex}"
    );
    let lex_charged_bytes_str = lex["admission"]["charged_bytes"]
        .as_str()
        .expect("lexical admission charged_bytes must be a string");
    let lex_charged_bytes: u64 =
        lex_charged_bytes_str.parse().expect("lexical admission charged_bytes must parse as u64");
    assert!(
        lex_charged_bytes <= 64 * 1024 * 1024,
        "expected lexical charged_bytes <= 64 MiB, got {lex_charged_bytes}"
    );
    assert!(
        lex["admission"]["charged_rows"].as_u64().unwrap() > 110_000,
        "expected lexical charged_rows > 110_000, got {}",
        lex["admission"]["charged_rows"]
    );

    // 2. graph_serving must succeed with status: "complete".
    let hub_handle = find_node_handle(&mut reader, "scale-hub", Some(""));
    let graph = dispatch(
        &mut reader,
        json!({
            "op": "graph_serving",
            "handle": hub_handle,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
        }),
    )
    .expect("graph_serving must succeed on >110k-row normal store");
    assert_eq!(graph["status"], "complete");
    assert_eq!(graph["items"].as_array().unwrap().len(), 1);
    assert_eq!(graph["items"][0]["target"]["logical_id"], "scale-target-0");
    assert!(graph["admission"]["rows"].as_u64().unwrap() > 110_000);
    assert!(graph["admission"]["charged_bytes"].as_u64().unwrap() <= 64 * 1024 * 1024);

    reader.session.close().unwrap();
}
