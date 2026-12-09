//! 0.8.36 Slice 60 Rust SDK regression tests:
//! - Slice 52: `> 2 MiB` canonical row erasure via `erase_source` and `purge`, plus
//!   `ErasureIncomplete { stage: "physical_admission", detail }` pre-delete refusal
//!   diagnostics without payload/source leakage.
//! - Schema 41 Path A: `> 8` (10) `Filterable` node projections queried via `search`
//!   and `search_text_only` on the 9th and 10th attributes.

use fathomdb_sdk::{
    read, Engine, EngineError, Error, ErrorKind, InitialState, LifecycleState, OpenOptions,
    PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass, SearchFilter,
    SearchFilterArg, SearchOptions, SourceId, TextSearchOptions,
};
use tempfile::TempDir;

#[test]
fn slice52_large_row_erases_cleanly_via_erase_source_and_purge() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("slice52_large_row.sqlite");
    let engine = Engine::open(&path, OpenOptions::default()).unwrap();

    let huge_body = "x".repeat((2 << 20) + 128);
    engine
        .write(&[
            PreparedWrite::Node {
                kind: "doc".into(),
                body: huge_body.clone(),
                source_id: SourceId::new("src-huge-erase").unwrap(),
                logical_id: Some("huge-erase-id".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "doc".into(),
                body: huge_body,
                source_id: SourceId::new("src-huge-purge").unwrap(),
                logical_id: Some("huge-purge-id".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
        ])
        .unwrap();

    let report = engine
        .erase_source("src-huge-erase")
        .expect("> 2 MiB canonical row must erase cleanly via erase_source");
    assert_eq!(report.nodes_excised, 1);
    assert!(read::get(&engine, "huge-erase-id", None).unwrap().is_none());

    engine.transition("huge-purge-id", LifecycleState::Deleted, Some("retire large row")).unwrap();
    engine.purge("huge-purge-id").expect("> 2 MiB canonical row must purge cleanly");
    assert!(read::get(&engine, "huge-purge-id", None).unwrap().is_none());

    engine.close().unwrap();
}

#[test]
fn slice52_physical_admission_refusal_preserves_stage_and_payload_free_detail() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("slice52_admission.sqlite");
    let engine = Engine::open(&path, OpenOptions::default()).unwrap();
    engine.close().unwrap();

    // Seed 16,385 rows for one source (> MAX_TARGET_CURSORS = 16,384) to trigger
    // the real pre-delete physical_admission refusal path.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    {
        let mut stmt = conn
            .prepare(
                "INSERT INTO canonical_nodes(write_cursor, scope, kind, row_kind, logical_id, source_id, body, state) \
                 VALUES(?1, '', 'doc', 'leaf', ?2, 'src-secret-over-cap', 'secret-payload-body', 'active')",
            )
            .unwrap();
        for cursor in 1_i64..=16_385_i64 {
            stmt.execute(rusqlite::params![cursor, format!("lid-{cursor}")]).unwrap();
        }
    }
    conn.execute_batch("COMMIT").unwrap();
    drop(conn);

    let engine = Engine::open(&path, OpenOptions::default()).unwrap();
    let err = engine
        .erase_source("src-secret-over-cap")
        .expect_err("exceeding target cursor cap must fail at physical_admission");
    assert_eq!(err.kind(), ErrorKind::ErasureIncomplete);
    match err {
        Error::Engine(EngineError::ErasureIncomplete { stage, detail }) => {
            assert_eq!(stage, "physical_admission");
            assert!(
                detail.contains("limit=target_cursors")
                    && detail.contains("measured=16385")
                    && detail.contains("cap=16384"),
                "expected structured cursor-cap detail, got: {detail}"
            );
            assert!(
                !detail.contains("src-secret-over-cap") && !detail.contains("secret-payload-body"),
                "physical_admission detail must stay payload-free: {detail}"
            );
        }
        other => panic!("expected Engine(ErasureIncomplete), got {other:?}"),
    }
    engine.close().unwrap();

    // Pre-delete refusal must leave all 16,385 rows untouched.
    let conn = rusqlite::Connection::open(&path).unwrap();
    let remaining: i64 = conn
        .query_row(
            "SELECT count(*) FROM canonical_nodes WHERE source_id='src-secret-over-cap'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 16_385);
}

#[test]
fn schema41_path_a_more_than_eight_filterable_attributes_search_and_text_only() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("path_a_ten_attrs.sqlite");
    let engine = Engine::open(&path, OpenOptions::default()).unwrap();

    let specs: Vec<ProjectionSpec> = (1..=10)
        .map(|i| ProjectionSpec {
            name: format!("attr_{i:02}"),
            roles: [ProjectionRole::Filterable].into(),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        })
        .collect();
    engine.configure_projections(&specs, &[]).unwrap();

    engine
        .write(&[
            PreparedWrite::Node {
                kind: "doc".into(),
                body: r#"{"text":"pathasdk river target","attr_01":"a1","attr_02":"a2","attr_03":"a3","attr_04":"a4","attr_05":"a5","attr_06":"a6","attr_07":"a7","attr_08":"a8","attr_09":"ninth_match","attr_10":"tenth_match"}"#.into(),
                source_id: SourceId::new("test:path-a-10").unwrap(),
                logical_id: Some("doc-match".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "doc".into(),
                body: r#"{"text":"pathasdk river distractor","attr_01":"a1","attr_02":"a2","attr_03":"a3","attr_04":"a4","attr_05":"a5","attr_06":"a6","attr_07":"a7","attr_08":"a8","attr_09":"ninth_other","attr_10":"tenth_other"}"#.into(),
                source_id: SourceId::new("test:path-a-10").unwrap(),
                logical_id: Some("doc-other".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
        ])
        .unwrap();

    for attrs in [
        vec![("attr_09".to_string(), "ninth_match".to_string())],
        vec![("attr_10".to_string(), "tenth_match".to_string())],
        vec![
            ("attr_09".to_string(), "ninth_match".to_string()),
            ("attr_10".to_string(), "tenth_match".to_string()),
        ],
    ] {
        let mut filter = SearchFilter::default();
        filter.attributes = attrs.clone();

        let mut search_opts = SearchOptions::default();
        search_opts.filter = Some(SearchFilterArg::Search(filter.clone()));
        let search_res = engine.search("pathasdk", search_opts).unwrap();
        let search_ids: Vec<String> =
            search_res.results.iter().map(|h| h.id.to_prefixed()).collect();
        assert_eq!(search_ids, vec!["l:doc-match"], "search failed for {attrs:?}");

        let mut text_opts = TextSearchOptions::default();
        text_opts.filter = Some(filter);
        let text_res = engine.search_text_only("pathasdk", text_opts).unwrap();
        let text_ids: Vec<String> = text_res.results.iter().map(|h| h.id.to_prefixed()).collect();
        assert_eq!(text_ids, vec!["l:doc-match"], "search_text_only failed for {attrs:?}");
    }

    let mut miss_filter = SearchFilter::default();
    miss_filter.attributes = vec![
        ("attr_09".to_string(), "ninth_match".to_string()),
        ("attr_10".to_string(), "tenth_other".to_string()),
    ];
    let mut text_opts = TextSearchOptions::default();
    text_opts.filter = Some(miss_filter.clone());
    assert!(engine.search_text_only("pathasdk", text_opts).unwrap().results.is_empty());
    let mut search_opts = SearchOptions::default();
    search_opts.filter = Some(SearchFilterArg::Search(miss_filter));
    assert!(engine.search("pathasdk", search_opts).unwrap().results.is_empty());

    engine.close().unwrap();
}
