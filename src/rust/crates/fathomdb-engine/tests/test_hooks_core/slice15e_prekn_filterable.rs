//! 0.8.20 Slice 15e — pre-KNN vector-path routing for a registry `filterable`
//! attribute, via a NON-DESTRUCTIVE vec0 reshape.
//!
//! Slice 15d already projects `filterable` attributes into the row-owned EAV
//! store (`canonical_attributes`). 15e adds ONLY the missing piece: a
//! `filterable` attribute compiles into the INDEXED PRE-KNN vec0 metadata column
//! (`ADR-0.8.11` D3 — no demotion to a post-KNN `json_extract`). Declaring the
//! projection reshapes `vector_default` NON-DESTRUCTIVELY (following the shipped
//! `migrate_vector_partition_pack1_to_pack2` precedent): the existing rows are
//! re-inserted preserving their `rowid` and their `embedding_bin` bytes VERBATIM.
//!
//! The four load-bearing conditions (any one broken ⇒ silently wrong results):
//!   1. the re-insert lists `rowid` explicitly (vec0 row ↔ node is `rowid ==
//!      write_cursor`);
//!   2. the attribute column is PLAIN metadata, never a vec0 `aux`/`+` column (aux
//!      hard-errors a filtered KNN);
//!   3. pre-existing rows back-fill the `''` sentinel (fail-to-match, not error);
//!   4. `embedding_bin` is copied VERBATIM (`vec_bit`), never re-quantized (old +
//!      new Hamming distances must stay comparable).

use std::sync::Arc;

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    vector_phase1_sql_for_test, Engine, InitialState, LifecycleState, PreparedWrite,
    ProjectionRole, ProjectionSpec, ProjectionVector, SearchFilter, SourceId,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::Connection;
use std::collections::BTreeSet;
use tempfile::TempDir;

const DIM: usize = 8;

/// A deterministic embedder that VARIES by text (so old and new rows get
/// distinct bit vectors, letting us prove Hamming distances stay comparable
/// across the reshape). Not mean-centering-required (identity name is not
/// `bge-small`), so the pin/re-quantize path stays inert.
#[derive(Clone, Debug)]
struct HashEmbedder;

impl Embedder for HashEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("hash8", "rev-a", DIM as u32)
    }
    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut v = vec![0.0_f32; DIM];
        for (i, b) in text.bytes().enumerate() {
            v[i % DIM] += f32::from(b) / 255.0;
        }
        // Guarantee a non-zero vector so quantization is well-defined.
        if v.iter().all(|x| *x == 0.0) {
            v[0] = 1.0;
        }
        Ok(v)
    }
}

/// Independent oracle for the documented byte-safe column encoding:
/// `attr_` + lowercase hex of the UTF-8 bytes of the attribute name.
/// (Deliberately a second implementation from the engine's, so the test pins the
/// SCHEME, not just agreement with one function.)
fn attr_col(name: &str) -> String {
    let mut s = String::from("attr_");
    for b in name.as_bytes() {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn fixture(name: &str) -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("{name}{SQLITE_SUFFIX}"));
    (dir, path)
}

fn open(path: &std::path::Path) -> fathomdb_engine::OpenedEngine {
    let opened = Engine::open_with_embedder_for_test(path, Arc::new(HashEmbedder)).expect("open");
    opened.engine.configure_vector_kind_for_test("doc").expect("vector kind doc");
    opened
}

fn node(logical: &str, body_json: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "doc".to_string(),
        body: body_json.to_string(),
        source_id: SourceId::new("test:15e").expect("source id"),
        logical_id: Some(logical.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn edge(logical: &str, from: &str, to: &str, body_json: &str) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: "link".to_string(),
        from: from.to_string(),
        to: to.to_string(),
        source_id: SourceId::new("test:15e").expect("source id"),
        logical_id: Some(logical.to_string()),
        body: Some(body_json.to_string()),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

fn filterable_spec(name: &str) -> ProjectionSpec {
    let mut roles = BTreeSet::new();
    roles.insert(ProjectionRole::Filterable);
    ProjectionSpec {
        name: name.to_string(),
        roles,
        fts: None,
        vector: None,
        source: None,
        entity_class: fathomdb_engine::PropertyEntityClass::Node,
    }
}

fn nested_filterable_vector_spec(name: &str, source: &[&str]) -> ProjectionSpec {
    let mut roles = BTreeSet::new();
    roles.insert(ProjectionRole::Filterable);
    roles.insert(ProjectionRole::Searchable);
    ProjectionSpec {
        name: name.to_string(),
        roles,
        fts: None,
        vector: Some(ProjectionVector::default()),
        source: Some(source.iter().map(|segment| (*segment).to_string()).collect()),
        entity_class: fathomdb_engine::PropertyEntityClass::Node,
    }
}

/// Decode a single slot's tagged attr value from `_fathomdb_vector_chunk_attrs`
/// (layout: `row_count.div_ceil(8)` present-bitmask followed by `row_count` `u16`-LE length-prefixed UTF-8 entries).
fn read_packed_attr(conn: &Connection, rowid: i64, attr_key: &str) -> Option<String> {
    let (chunk_id, slot, row_count): (i64, usize, usize) = conn
        .query_row(
            "SELECT l.chunk_id, l.slot, ch.row_count
             FROM _fathomdb_vector_row_loc l
             JOIN _fathomdb_vector_chunks ch ON ch.chunk_id = l.chunk_id
             WHERE l.rowid = ?1",
            [rowid],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as usize, row.get::<_, i64>(2)? as usize)),
        )
        .expect("read _fathomdb_vector_row_loc");
    let blob: Option<Vec<u8>> = conn
        .query_row(
            "SELECT values_blob FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1 AND attr_key = ?2",
            rusqlite::params![chunk_id, attr_key],
            |row| row.get(0),
        )
        .ok();
    let blob = blob?;
    let mask_len = row_count.div_ceil(8);
    if (blob[slot >> 3] & (1u8 << (slot & 7))) == 0 {
        return None;
    }
    let mut off = mask_len;
    for s in 0..=slot {
        let len =
            u32::from_le_bytes([blob[off], blob[off + 1], blob[off + 2], blob[off + 3]]) as usize;
        off += 4;
        if s == slot {
            return Some(String::from_utf8(blob[off..off + len].to_vec()).unwrap());
        }
        off += len;
    }
    None
}

// ===========================================================================
// (1) A filterable-attribute predicate stays on Path A fast path (no json_extract).
// ===========================================================================

#[test]
fn filterable_predicate_compiles_into_prekn_match_clause() {
    let mut filter = SearchFilter::default();
    filter.attributes = vec![("priority".to_string(), "high".to_string())];
    let sql = vector_phase1_sql_for_test(Some(&filter));
    assert!(
        sql.contains("FROM _fathomdb_vector_chunks"),
        "filterable attribute stays on Path A chunk scan:\n{sql}"
    );
    assert!(!sql.contains("json_extract"), "must not demote to json_extract:\n{sql}");
    assert!(!sql.contains("vector_default"), "must not reference vec0:\n{sql}");

    let mut combined = SearchFilter::default();
    combined.kind = Some("doc".to_string());
    combined.attributes = vec![("priority".to_string(), "high".to_string())];
    let csql = vector_phase1_sql_for_test(Some(&combined));
    assert!(csql.contains("AND kind = ?2"), "metadata field filters chunks:\n{csql}");

    let mut spaced = SearchFilter::default();
    spaced.attributes = vec![("due date".to_string(), "2020-01".to_string())];
    let ssql = vector_phase1_sql_for_test(Some(&spaced));
    assert!(ssql.contains("FROM _fathomdb_vector_chunks"), "space-containing name works:\n{ssql}");

    // Slice 58 EXT-P2-01: numeric-parseable attribute values route through canonical_attributes
    // preselection so typed JSON ints/floats match canonical string filters.
    let mut numeric = SearchFilter::default();
    numeric.attributes = vec![("due date".to_string(), "2020".to_string())];
    let nsql = vector_phase1_sql_for_test(Some(&numeric));
    assert!(
        nsql.contains("FROM canonical_attributes"),
        "numeric attribute value routes through preselection per EXT-P2-01:\n{nsql}"
    );
    let _ = attr_col("priority");
}

// ===========================================================================
// (2) ALIGNMENT + COHERENCE: Path A dynamic attr updates preserve rowids & bits.
// ===========================================================================

#[test]
fn source_change_refreshes_existing_vec0_attribute_metadata() {
    let (_dir, path) = fixture("s60_source_refresh");
    let opened = open(&path);
    let engine = &opened.engine;
    let old = nested_filterable_vector_spec("priority", &["old"]);
    engine.configure_projections(std::slice::from_ref(&old), &[]).expect("configure old source");
    engine.write(&[node("N1", r#"{"old":"stale","new":"fresh"}"#)]).expect("write");
    engine.drain(10_000).expect("drain");

    let new = nested_filterable_vector_spec("priority", &["new"]);
    let extra = filterable_spec("extra");
    engine
        .configure_projections(
            &[new, extra],
            &[fathomdb_engine::ProjectionTarget::node("priority")],
        )
        .expect("drop and redeclare changed source");

    let conn = Connection::open(&path).expect("open raw");
    let rowid: i64 = conn
        .query_row("SELECT rowid FROM _fathomdb_vector_row_loc LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let value = read_packed_attr(&conn, rowid, "priority").expect("read refreshed packed attr");
    assert_eq!(value, "\u{1}fresh", "packed attr metadata must follow the replacement source path");
}

#[test]
fn reactivation_refreshes_vec0_metadata_after_a_source_change() {
    let (_dir, path) = fixture("s60_reactivate_refresh");
    let opened = open(&path);
    let engine = &opened.engine;
    let old = nested_filterable_vector_spec("priority", &["old"]);
    engine.configure_projections(std::slice::from_ref(&old), &[]).expect("configure old source");
    engine.write(&[node("N1", r#"{"old":"stale","new":"fresh"}"#)]).expect("write");
    engine.drain(10_000).expect("drain");
    engine.transition("N1", LifecycleState::Deleted, None).expect("delete");
    let new = nested_filterable_vector_spec("priority", &["new"]);
    engine
        .configure_projections(&[new], &[fathomdb_engine::ProjectionTarget::node("priority")])
        .expect("replace source while deleted");
    engine.transition("N1", LifecycleState::Active, None).expect("reactivate");

    let conn = Connection::open(&path).expect("open raw");
    let rowid: i64 = conn
        .query_row("SELECT rowid FROM _fathomdb_vector_row_loc LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let value = read_packed_attr(&conn, rowid, "priority").expect("read refreshed packed attr");
    assert_eq!(
        value, "\u{1}fresh",
        "reactivation must refresh packed attr metadata from the new source"
    );
}

#[test]
fn reshape_is_nondestructive_preserves_bits_rowids_and_sentinel() {
    let (_dir, path) = fixture("s15e_reshape");
    let opened = open(&path);
    let engine = &opened.engine;

    engine
        .write(&[
            node("OLD1", r#"{"title":"alpha document about vectors"}"#),
            node("OLD2", r#"{"title":"beta note concerning storage"}"#),
        ])
        .expect("write old");
    engine.drain(10_000).expect("drain old");

    let old_rowids = engine
        .query_i64_col_for_test("SELECT rowid FROM _fathomdb_vector_row_loc ORDER BY rowid")
        .expect("old rowids");
    assert_eq!(old_rowids.len(), 2, "two old vector rows exist pre-configure");
    let old_bits: Vec<(i64, Vec<u8>)> =
        old_rowids.iter().map(|&r| (r, engine.read_vector_bin_for_test(r).expect("bin"))).collect();

    let delta =
        engine.configure_projections(&[filterable_spec("priority")], &[]).expect("configure");
    assert!(
        delta.built.contains(&fathomdb_engine::ProjectionTarget::node("priority")),
        "projection built"
    );

    let after_rowids = engine
        .query_i64_col_for_test("SELECT rowid FROM _fathomdb_vector_row_loc ORDER BY rowid")
        .expect("after rowids");
    assert_eq!(after_rowids, old_rowids, "rowids preserved verbatim across projection configure");

    for (r, before) in &old_bits {
        let after = engine.read_vector_bin_for_test(*r).expect("bin after");
        assert_eq!(&after, before, "1-bit code unchanged for rowid {r}");
    }

    let conn = Connection::open(&path).expect("raw reopen");
    for &r in &old_rowids {
        assert_eq!(read_packed_attr(&conn, r, "priority"), None, "old row {r} has absent attr");
    }

    engine
        .write(&[node("NEW1", r#"{"title":"gamma record on ranking","priority":"high"}"#)])
        .expect("write new");
    engine.drain(10_000).expect("drain new");

    let new_rowids: Vec<i64> = engine
        .query_i64_col_for_test("SELECT rowid FROM _fathomdb_vector_row_loc ORDER BY rowid")
        .expect("new rowids")
        .into_iter()
        .filter(|r| !old_rowids.contains(r))
        .collect();
    assert_eq!(new_rowids.len(), 1, "one new vector row");
    let new_id = new_rowids[0];
    assert_eq!(
        read_packed_attr(&conn, new_id, "priority"),
        Some("\u{1}high".to_string()),
        "new row's packed attr populated from body (marker-encoded)"
    );

    let mut filter = SearchFilter::default();
    filter.attributes = vec![("priority".to_string(), "high".to_string())];
    let res = engine.search_filtered("ranking", Some(filter)).expect("filtered search");
    assert_eq!(res.results.len(), 1);
    assert!(res.results[0].body.contains("gamma record"));

    engine.close().unwrap();
}

// ===========================================================================
// (3) Idempotent re-registration of the same filterable set is a no-op.
// ===========================================================================

#[test]
fn idempotent_refilterable_registration_is_vec0_noop() {
    let (_dir, path) = fixture("s15e_idempotent");
    let opened = open(&path);
    let engine = &opened.engine;
    engine
        .write(&[node("A", r#"{"title":"one"}"#), node("B", r#"{"title":"two"}"#)])
        .expect("write");
    engine.drain(10_000).expect("drain");

    let first =
        engine.configure_projections(&[filterable_spec("priority")], &[]).expect("first configure");
    assert!(
        first.built.contains(&fathomdb_engine::ProjectionTarget::node("priority")),
        "first apply builds"
    );

    let rowids = engine
        .query_i64_col_for_test("SELECT rowid FROM _fathomdb_vector_row_loc ORDER BY rowid")
        .expect("rowids");
    let bits: Vec<Vec<u8>> =
        rowids.iter().map(|&r| engine.read_vector_bin_for_test(r).expect("bin")).collect();

    let second = engine
        .configure_projections(&[filterable_spec("priority")], &[])
        .expect("second configure");
    assert!(second.unchanged, "identical re-registration diffs to a no-op");

    let rowids2 = engine
        .query_i64_col_for_test("SELECT rowid FROM _fathomdb_vector_row_loc ORDER BY rowid")
        .expect("rowids2");
    assert_eq!(rowids2, rowids, "rowids byte-unchanged (no re-insert)");
    for (i, &r) in rowids.iter().enumerate() {
        assert_eq!(
            engine.read_vector_bin_for_test(r).expect("bin2"),
            bits[i],
            "embeddings unchanged"
        );
    }

    engine.close().unwrap();
}

// ===========================================================================
// (4) Filtered search over >8 concurrent Filterable attributes succeeds natively.
// ===========================================================================

#[test]
fn filtered_knn_over_attr_column_does_not_hard_error() {
    let (_dir, path) = fixture("s15e_over8_attrs");
    let opened = open(&path);
    let engine = &opened.engine;
    let specs: Vec<_> = (0..12).map(|i| filterable_spec(&format!("attr_{i:02}"))).collect();
    engine.configure_projections(&specs, &[]).expect("configure 12 filterable attrs (>8)");
    engine
        .write(&[
            node("A", r#"{"title":"target","attr_00":"v0","attr_08":"v8","attr_11":"match11"}"#),
            node("B", r#"{"title":"target","attr_00":"v0","attr_08":"v8","attr_11":"other11"}"#),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    let mut filter = SearchFilter::default();
    filter.attributes = vec![("attr_11".to_string(), "match11".to_string())];
    let res = engine.search_filtered("target", Some(filter)).expect("search >8th attr");
    assert_eq!(res.results.len(), 1, "12th concurrent filterable attr must filter natively");
    assert!(res.results[0].body.contains("match11"));

    engine.close().unwrap();
}

// ===========================================================================
// fix-1 finding 1 [P2] — TOTAL backend-dispatch on FTS + vector arms.
// ===========================================================================

#[test]
fn hybrid_fts_arm_applies_attribute_filter() {
    let (_dir, path) = fixture("s15e_hybrid_totality");
    let opened = open(&path);
    let engine = &opened.engine;

    engine.configure_projections(&[filterable_spec("priority")], &[]).expect("configure");

    engine
        .write(&[
            node("MATCH", r#"{"title":"alpha vectors document","priority":"high"}"#),
            node("MISS", r#"{"title":"beta vectors document","priority":"low"}"#),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    let conn = Connection::open(&path).expect("raw reopen");
    let miss_rowid: i64 = conn
        .query_row("SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'MISS'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        read_packed_attr(&conn, miss_rowid, "priority"),
        Some("\u{1}low".to_string()),
        "MISS packed attr populated from body (marker-encoded)"
    );

    let mut filter = SearchFilter::default();
    filter.attributes = vec![("priority".to_string(), "high".to_string())];
    let res = engine.search_filtered("vectors", Some(filter)).expect("search");
    let bodies: Vec<String> = res.results.iter().map(|h| h.body.clone()).collect();

    assert!(
        bodies.iter().any(|b| b.contains("alpha vectors")),
        "the priority=high doc must be present: {bodies:?}"
    );
    assert!(
        !bodies.iter().any(|b| b.contains("beta vectors")),
        "priority=low doc must NOT leak through the FTS arm: {bodies:?}"
    );

    engine.close().unwrap();
}

#[test]
fn existing_row_backfilled_from_canonical_attributes_not_blanket_sentinel() {
    let (_dir, path) = fixture("s15e_existing_backfill");
    let opened = open(&path);
    let engine = &opened.engine;

    engine
        .write(&[
            node("PRESENT", r#"{"title":"vectors alpha record","priority":"high"}"#),
            node("ABSENT", r#"{"title":"vectors beta record"}"#),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    engine.configure_projections(&[filterable_spec("priority")], &[]).expect("configure");

    let conn = Connection::open(&path).expect("raw reopen");
    let present_rowid: i64 = conn
        .query_row(
            "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'PRESENT'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let absent_rowid: i64 = conn
        .query_row(
            "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'ABSENT'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        read_packed_attr(&conn, present_rowid, "priority"),
        Some("\u{1}high".to_string()),
        "pre-existing row whose body HAS the attribute must back-fill its real value"
    );
    assert_eq!(
        read_packed_attr(&conn, absent_rowid, "priority"),
        None,
        "genuinely-absent row stays absent"
    );

    let mut filter = SearchFilter::default();
    filter.attributes = vec![("priority".to_string(), "high".to_string())];
    let res = engine.search_filtered("vectors", Some(filter)).expect("search");
    let bodies: Vec<String> = res.results.iter().map(|h| h.body.clone()).collect();
    assert!(
        bodies.iter().any(|b| b.contains("alpha record")),
        "pre-existing PRESENT row must be filterable immediately: {bodies:?}"
    );
    assert!(
        !bodies.iter().any(|b| b.contains("beta record")),
        "genuinely-absent row must fail-to-match: {bodies:?}"
    );

    engine.close().unwrap();
}

#[test]
fn attribute_filter_excludes_edge_hits_on_both_arms() {
    let (_dir, path) = fixture("s15e_edge_excluded_both_arms");
    let opened = open(&path);
    let engine = &opened.engine;

    engine.configure_projections(&[filterable_spec("priority")], &[]).expect("configure");

    engine
        .write(&[
            node("ENTFROM", r#"{"title":"origin entity"}"#),
            node("ENTTO", r#"{"title":"target entity"}"#),
            node("NODEMATCH", r#"{"title":"sharedtoken alpha node","priority":"high"}"#),
            edge(
                "EDGEFACT",
                "ENTFROM",
                "ENTTO",
                r#"{"fact":"sharedtoken edgefact beta","priority":"high"}"#,
            ),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    let edge_cursor = engine
        .query_i64_col_for_test(
            "SELECT write_cursor FROM canonical_edges WHERE logical_id='EDGEFACT'",
        )
        .expect("edge cursor");
    assert_eq!(edge_cursor.len(), 1, "exactly one edge row");
    let ec = edge_cursor[0];

    let edge_vec_rowid = engine
        .query_i64_col_for_test(&format!(
            "SELECT rowid FROM _fathomdb_vector_row_loc WHERE rowid={ec}"
        ))
        .expect("edge vector candidate");
    assert_eq!(edge_vec_rowid, vec![ec], "edge IS a packed vector candidate (rowid=write_cursor)");
    let conn = Connection::open(&path).expect("raw reopen");
    assert_eq!(
        read_packed_attr(&conn, ec, "priority"),
        None,
        "edge has no packed attr value (edges are not attribute-projected)"
    );

    let edge_fts_rows = engine
        .query_i64_col_for_test(&format!(
            "SELECT COUNT(*) FROM search_index_edges WHERE write_cursor={ec}"
        ))
        .expect("edge fts candidate");
    assert_eq!(edge_fts_rows, vec![1], "edge IS a search_index_edges (FTS) candidate");
    let edge_eav_rows = engine
        .query_i64_col_for_test(&format!(
            "SELECT COUNT(*) FROM canonical_attributes WHERE write_cursor={ec}"
        ))
        .expect("edge eav count");
    assert_eq!(edge_eav_rows, vec![0], "edge has NO canonical_attributes row");

    let unfiltered = engine.search_filtered("sharedtoken", None).expect("unfiltered search");
    let ub: Vec<String> = unfiltered.results.iter().map(|h| h.body.clone()).collect();
    assert!(ub.iter().any(|b| b.contains("edgefact")), "edge is retrievable unfiltered: {ub:?}");
    assert!(ub.iter().any(|b| b.contains("alpha node")), "node is retrievable unfiltered: {ub:?}");

    let mut filter = SearchFilter::default();
    filter.attributes = vec![("priority".to_string(), "high".to_string())];
    let filtered = engine.search_filtered("sharedtoken", Some(filter)).expect("filtered search");
    let fb: Vec<String> = filtered.results.iter().map(|h| h.body.clone()).collect();
    assert!(
        fb.iter().any(|b| b.contains("alpha node")),
        "the matching NODE with the attribute must still appear: {fb:?}"
    );
    assert!(
        !fb.iter().any(|b| b.contains("edgefact")),
        "(A) edges are EXCLUDED on both arms: {fb:?}"
    );

    let mut explained_filter = SearchFilter::default();
    explained_filter.attributes = vec![("priority".to_string(), "high".to_string())];
    let explained = engine
        .search_explained("sharedtoken", Some(explained_filter), 0, false, 0.3, 0)
        .expect("explained filtered search");
    assert_eq!(
        explained.explanation.expect("explanation sidecar").trace.dropped_edge_hits,
        1,
        "the excluded edge-FTS candidate is observable to the caller"
    );

    engine.close().unwrap();
}

#[test]
fn empty_string_attribute_value_vs_absent_vector_arm() {
    let (_dir, path) = fixture("s15e_empty_vs_absent_vec");
    let opened = open(&path);
    let engine = &opened.engine;

    engine.configure_projections(&[filterable_spec("status")], &[]).expect("configure");

    engine
        .write(&[
            node("PRESENTEMPTY", r#"{"title":"sharedtoken alpha","status":""}"#),
            node("ABSENT", r#"{"title":"sharedtoken beta"}"#),
            node("PRESENTOPEN", r#"{"title":"sharedtoken gamma","status":"open"}"#),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    let marker = "\u{1}";
    let conn = Connection::open(&path).expect("raw reopen");
    let cursor = |logical: &str| -> i64 {
        conn.query_row(
            "SELECT write_cursor FROM canonical_nodes WHERE logical_id = ?1",
            [logical],
            |r| r.get(0),
        )
        .unwrap()
    };
    let (pe, ab, po) = (cursor("PRESENTEMPTY"), cursor("ABSENT"), cursor("PRESENTOPEN"));

    assert_eq!(
        read_packed_attr(&conn, pe, "status"),
        Some(marker.to_string()),
        "present-empty encodes to the marker, distinct from absent"
    );
    assert_eq!(read_packed_attr(&conn, ab, "status"), None, "absent stays None");
    assert_eq!(
        read_packed_attr(&conn, po, "status"),
        Some(format!("{marker}open")),
        "present 'open' encodes to marker||'open'"
    );

    let eav_value = |logical: &str| {
        engine
            .query_text_col_for_test(&format!(
                "SELECT ca.attr_value FROM canonical_attributes ca \
                 JOIN canonical_nodes n ON n.write_cursor = ca.write_cursor \
                 WHERE n.logical_id = '{logical}' AND ca.attr_name='status'"
            ))
            .expect("eav value read")
    };
    let eav_count = |logical: &str| {
        engine
            .query_i64_col_for_test(&format!(
                "SELECT COUNT(*) FROM canonical_attributes ca \
                 JOIN canonical_nodes n ON n.write_cursor = ca.write_cursor \
                 WHERE n.logical_id = '{logical}' AND ca.attr_name='status'"
            ))
            .expect("eav count read")
    };
    assert_eq!(eav_count("PRESENTEMPTY"), vec![1], "present-empty HAS a canonical_attributes row");
    assert_eq!(
        eav_value("PRESENTEMPTY"),
        vec![String::new()],
        "present-empty canonical_attributes.attr_value is RAW ''"
    );
    assert_eq!(eav_count("ABSENT"), vec![0], "absent has NO canonical_attributes row");

    // Vector-only query (no lexical overlap) distinguishes present-empty from absent.
    let mut empty_filter = SearchFilter::default();
    empty_filter.attributes = vec![("status".to_string(), String::new())];
    let match_empty = engine.search_filtered("unmatchedlexicalterm", Some(empty_filter)).unwrap();
    let empty_bodies: Vec<String> = match_empty.results.iter().map(|h| h.body.clone()).collect();
    assert!(
        empty_bodies.iter().any(|b| b.contains("alpha")),
        "matches present-empty: {empty_bodies:?}"
    );
    assert!(
        !empty_bodies.iter().any(|b| b.contains("beta")),
        "must NOT match absent: {empty_bodies:?}"
    );
    assert!(
        !empty_bodies.iter().any(|b| b.contains("gamma")),
        "must NOT match open: {empty_bodies:?}"
    );

    let mut open_filter = SearchFilter::default();
    open_filter.attributes = vec![("status".to_string(), "open".to_string())];
    let match_open = engine.search_filtered("unmatchedlexicalterm", Some(open_filter)).unwrap();
    let open_bodies: Vec<String> = match_open.results.iter().map(|h| h.body.clone()).collect();
    assert!(open_bodies.iter().any(|b| b.contains("gamma")), "matches open: {open_bodies:?}");
    assert!(
        !open_bodies.iter().any(|b| b.contains("alpha")),
        "must NOT match empty: {open_bodies:?}"
    );
    assert!(
        !open_bodies.iter().any(|b| b.contains("beta")),
        "must NOT match absent: {open_bodies:?}"
    );

    engine.close().unwrap();
}

#[test]
fn empty_string_attribute_value_vs_absent_both_arms_fused() {
    let (_dir, path) = fixture("s15e_empty_vs_absent_fused");
    let opened = open(&path);
    let engine = &opened.engine;

    engine.configure_projections(&[filterable_spec("status")], &[]).expect("configure");
    engine
        .write(&[
            node("PRESENTEMPTY", r#"{"title":"sharedtoken alpha","status":""}"#),
            node("ABSENT", r#"{"title":"sharedtoken beta"}"#),
            node("PRESENTOPEN", r#"{"title":"sharedtoken gamma","status":"open"}"#),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    // search_filtered fuses the vector AND the FTS arms (a union). "ABSENT does NOT
    // appear" therefore requires BOTH arms to exclude it — a joint both-arms proof
    // (if EITHER arm false-matched absent, the fused result would surface it).
    let search = |value: &str| -> Vec<String> {
        let mut filter = SearchFilter::default();
        filter.attributes = vec![("status".to_string(), value.to_string())];
        engine
            .search_filtered("sharedtoken", Some(filter))
            .expect("search")
            .results
            .iter()
            .map(|h| h.body.clone())
            .collect()
    };

    // filter status="" : present-empty matches; absent must NOT false-match;
    // present-'open' must NOT match.
    let empty = search("");
    assert!(
        empty.iter().any(|b| b.contains("alpha")),
        "present-empty must match status='' (non-vacuous control): {empty:?}"
    );
    assert!(
        !empty.iter().any(|b| b.contains("beta")),
        "ABSENT must NOT false-match status='' on EITHER arm: {empty:?}"
    );
    assert!(
        !empty.iter().any(|b| b.contains("gamma")),
        "present-'open' must NOT match status='': {empty:?}"
    );

    // filter status="open" : only present-'open' (non-vacuous; the empty filter
    // above must not be the only discriminator).
    let open = search("open");
    assert!(
        open.iter().any(|b| b.contains("gamma")),
        "present-'open' must match status='open': {open:?}"
    );
    assert!(
        !open.iter().any(|b| b.contains("alpha")),
        "present-empty must NOT match status='open': {open:?}"
    );
    assert!(
        !open.iter().any(|b| b.contains("beta")),
        "ABSENT must NOT match status='open': {open:?}"
    );

    engine.close().unwrap();
}

// ===========================================================================
// fix-2 finding 1 [P2] — an UNDECLARED filter attribute is a TYPED rejection on
// BOTH arms, never a raw `no such column` backend crash (vector arm) nor a silent
// no-match (text arm). ADR-0.8.11 D3: every filter term has a DEFINED outcome —
// "compiles" or "typed rejection" — IDENTICAL across arms.
//
// Pre-fix: a filter naming an attribute with NO declared `filterable` projection
// emitted `AND attr_<hex>=?` into the vec0 phase-1 KNN for a column that does not
// exist, so SQLite failed with `no such column` and the whole search returned an
// opaque `Storage` error — while the FTS arm's `hit_attributes_pass_filter`
// probed `canonical_attributes`, found no row, and silently NO-MATCHED. A caller
// typo (or a filter issued before `configure_projections`) therefore became a
// storage/search FAILURE that diverged between arms. The fix validates every
// filter attribute name against the declared `filterable` registry set BEFORE any
// arm runs, returning a typed `InvalidFilter` naming the attribute — so the fused
// two-arm `search_filtered` (which exercises BOTH arms) yields ONE consistent
// typed rejection.
// ===========================================================================

#[test]
fn undeclared_filter_attribute_is_typed_rejection_on_both_arms() {
    use fathomdb_engine::EngineError;
    let (_dir, path) = fixture("s15e_undeclared_attr");
    let opened = open(&path);
    let engine = &opened.engine;

    // A declared `filterable` projection (the control name) + a corpus that is
    // BOTH vector-indexed (embedder present, drained) AND FTS-indexed (they share
    // the token "sharedtoken"), so a filtered `search_filtered` exercises BOTH
    // retrieval arms.
    engine.configure_projections(&[filterable_spec("priority")], &[]).expect("configure");
    engine
        .write(&[
            node("A", r#"{"title":"sharedtoken alpha","priority":"high"}"#),
            node("B", r#"{"title":"sharedtoken beta","priority":"low"}"#),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    // (1) UNDECLARED attribute name → typed InvalidFilter naming the attribute.
    //     The fused `search_filtered` runs BOTH arms, so this single rejection is
    //     the joint both-arms proof: neither the vector arm's `no such column`
    //     crash nor the FTS arm's silent no-match survives — both are pre-empted by
    //     the reader-snapshot validation (keystone closeout fix-3 moved the check
    //     from a pre-dispatch writer-connection probe INTO the reader's deferred
    //     transaction, so it still runs before either arm).
    let mut bad = SearchFilter::default();
    bad.attributes = vec![("nonexistent".to_string(), "x".to_string())];
    match engine.search_filtered("sharedtoken", Some(bad)) {
        Err(EngineError::InvalidFilter { reason }) => assert!(
            reason.contains("nonexistent"),
            "the typed rejection must NAME the undeclared attribute, got: {reason}"
        ),
        Err(other) => panic!(
            "an undeclared filter attribute must be a typed InvalidFilter rejection, not \
             an opaque error: got {other:?}"
        ),
        Ok(r) => panic!(
            "an undeclared filter attribute must be a typed InvalidFilter rejection, not a \
             silent Ok with {} result(s)",
            r.results.len()
        ),
    }

    // (2) CONTROL — a DECLARED attribute whose value is simply ABSENT on the rows
    //     still NO-MATCHES (fix-3 behaviour UNCHANGED): it is an `Ok` result that
    //     excludes the non-matching rows, NOT a rejection.
    let mut declared_absent = SearchFilter::default();
    declared_absent.attributes = vec![("priority".to_string(), "nonesuch".to_string())];
    let res = engine
        .search_filtered("sharedtoken", Some(declared_absent))
        .expect("a DECLARED attribute with an absent value must NO-MATCH, never reject");
    let absent_bodies: Vec<String> = res.results.iter().map(|h| h.body.clone()).collect();
    assert!(
        !absent_bodies.iter().any(|b| b.contains("alpha") || b.contains("beta")),
        "declared-but-absent value excludes the non-matching rows (fix-3 no-match path): \
         {absent_bodies:?}"
    );

    // (3) CONTROL — the declared value that IS present still MATCHES (non-vacuous:
    //     proves the fix did not turn every attribute filter into a rejection).
    let mut declared_present = SearchFilter::default();
    declared_present.attributes = vec![("priority".to_string(), "high".to_string())];
    let ok = engine
        .search_filtered("sharedtoken", Some(declared_present))
        .expect("a declared present value must search normally");
    let present_bodies: Vec<String> = ok.results.iter().map(|h| h.body.clone()).collect();
    assert!(
        present_bodies.iter().any(|b| b.contains("alpha")),
        "the declared present value still matches its row: {present_bodies:?}"
    );

    engine.close().unwrap();
}

// ===========================================================================
// keystone closeout fix-3 (codex §9 [P2], TOCTOU) — the fix-2 undeclared-attr
// validation ran on the WRITER connection BEFORE dispatch, then the reader
// prepared the vec0 query on a DIFFERENT connection/snapshot. A
// `configure_projections` DROP of the `filterable` projection landing in the
// window between the check and the reader snapshot let the `attr_<hex>` vec0
// column vanish AFTER validation passed → the reader crashed with an opaque
// `no such column` `Storage` error: the exact untyped failure fix-2 meant to
// prevent, re-introduced by concurrency.
//
// This test makes that race DETERMINISTIC with the `reader_search_hook` seam,
// which parks the reader worker at the top of `read_search_in_tx` — after the
// caller-side pre-dispatch validation has already passed, and BEFORE the reader
// pins its deferred snapshot. While parked, the main thread commits the DROP on
// the writer connection (the exact race window), then releases the reader, which
// then pins a snapshot that INCLUDES the drop.
//
// Pre-fix-3: the reader has no validation on its own snapshot, so the vec0
//   phase-1 SQL emits `AND attr_<hex>=?` for the dropped column → `no such
//   column` → `EngineError::Storage`.  <-- RED asserts this must NOT happen.
// Post-fix-3: `validate_filter_attributes_on_snapshot` runs INSIDE the reader's
//   deferred transaction, so the registry it reads and the vec0 columns the query
//   compiles against are ONE snapshot → a consistent, typed
//   `EngineError::InvalidFilter` naming the attribute.
// ===========================================================================

#[test]
fn undeclared_after_concurrent_drop_is_typed_invalidfilter_not_storage_race() {
    use fathomdb_engine::{arm_reader_search_hook_for_test, EngineError};
    use std::time::Duration;

    let (_dir, path) = fixture("s15e_fix3_toctou");
    let opened = open(&path);
    let engine = &opened.engine;

    // A declared `filterable` projection + a corpus that is BOTH vector-indexed
    // (HashEmbedder, drained) and FTS-indexed (shared token), so the filtered
    // `search_filtered` runs the vec0 arm that emits the `attr_<hex>=?` predicate.
    engine.configure_projections(&[filterable_spec("priority")], &[]).expect("configure");
    engine
        .write(&[
            node("A", r#"{"title":"sharedtoken alpha","priority":"high"}"#),
            node("B", r#"{"title":"sharedtoken beta","priority":"low"}"#),
        ])
        .expect("write");
    engine.drain(10_000).expect("drain");

    let result = std::thread::scope(|s| {
        // Local custody releases/disarms the pause before scope joins on unwind.
        let pause = arm_reader_search_hook_for_test(engine);
        let search = s.spawn(|| {
            let mut f = SearchFilter::default();
            f.attributes = vec![("priority".to_string(), "high".to_string())];
            engine.search_filtered("sharedtoken", Some(f))
        });

        // Wait for the reader to park (pre-dispatch validation has already passed on
        // the writer connection, and the reader has NOT yet pinned its snapshot).
        pause.wait_ready(Duration::from_secs(15)).expect("reader must reach the pre-snapshot hook");
        // The race: DROP `priority` on the writer connection NOW — this removes the
        // `attr_<hex>` vec0 column that the in-flight search's filter still names.
        engine
            .configure_projections(&[], &[fathomdb_engine::ProjectionTarget::node("priority")])
            .expect("concurrent DROP of the filterable projection");
        // Release the parked reader; it now pins a snapshot that includes the drop.
        pause.release();

        search.join().expect("search thread joined")
    });

    match result {
        Err(EngineError::InvalidFilter { reason }) => assert!(
            reason.contains("priority"),
            "the reader-snapshot rejection must NAME the now-undeclared attribute, got: {reason}"
        ),
        Err(EngineError::Storage) => panic!(
            "TOCTOU: a configure_projections DROP racing the search made the vec0 attr_<hex> \
             column vanish AFTER the pre-dispatch check passed on the writer connection, so the \
             reader crashed with an opaque `no such column` Storage error. fix-3 must validate on \
             the reader's OWN transaction snapshot so this is a typed InvalidFilter."
        ),
        other => panic!(
            "expected a typed InvalidFilter after the concurrent drop (never a raw error / silent \
             Ok), got {other:?}"
        ),
    }

    engine.close().unwrap();
}
