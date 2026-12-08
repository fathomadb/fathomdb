use std::sync::Arc;

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{Engine, EngineOpenError};
use fathomdb_schema::SCHEMA_VERSION;
use rusqlite::Connection;
use tempfile::TempDir;

struct Provider;
impl Embedder for Provider {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("slice60", "test", 8)
    }
    fn embed(&self, _: &str) -> Result<Vector, EmbedderError> {
        Ok(vec![1.0; 8])
    }
}

#[test]
fn format35_fresh_and_rebuilt_vec0_use_64_row_chunks() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("store.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    let conn = Connection::open(&path).unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0)).unwrap(),
        SCHEMA_VERSION
    );
    for rebuild in [false, true] {
        if rebuild {
            opened.engine.rebuild_vectors().unwrap();
        }
        let (chunk_rows, quant_mode): (i64, String) = conn
            .query_row(
                "SELECT chunk_rows, quant_mode FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(chunk_rows, 256);
        assert_eq!(quant_mode, "bin1_f32");
    }
}

#[test]
fn format34_is_refused_without_mutating_database() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("old.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE marker(value); INSERT INTO marker VALUES('preserve'); PRAGMA user_version=34;").unwrap();
    drop(conn);
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        Engine::open(&path),
        Err(EngineOpenError::IncompatibleSchemaVersion { seen: 34, supported })
            if supported == SCHEMA_VERSION
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn current_format_refuses_old_vec0_shape() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("bad-shape.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    drop(opened);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE vector_default(rowid INTEGER PRIMARY KEY, kind TEXT);")
        .unwrap();
    drop(conn);
    assert!(Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).is_err());
}

fn node(body: &str) -> fathomdb_engine::PreparedWrite {
    fathomdb_engine::PreparedWrite::Node {
        kind: "doc".into(),
        body: body.into(),
        source_id: fathomdb_engine::SourceId::new("test:slice60").unwrap(),
        logical_id: None,
        state: fathomdb_engine::InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

#[test]
fn body_fts_rowid_tracks_cursor_gaps_and_rebuild() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("fts.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    opened.engine.write_vector_for_test("doc", "cursor gap").unwrap();
    opened.engine.write(&[node("alpha"), node("beta")]).unwrap();
    opened.engine.drain(10_000).unwrap();
    let conn = Connection::open(&path).unwrap();
    for rebuild in [false, true] {
        if rebuild {
            opened.engine.rebuild_projections().unwrap();
            opened.engine.drain(10_000).unwrap();
        }
        let rows: Vec<(i64, i64)> = conn
            .prepare("SELECT rowid,write_cursor FROM search_index ORDER BY write_cursor")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|(rowid, cursor)| rowid == cursor), "{rows:?}");
    }
}

#[test]
fn projected_heads_store_unknown_coverage_and_rebuild_it() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("spans.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    opened.engine.write(&[node("héllo"), node("世界")]).unwrap();
    opened.engine.drain(10_000).unwrap();
    let conn = Connection::open(&path).unwrap();
    for rebuild in [false, true] {
        if rebuild {
            opened.engine.rebuild_vectors().unwrap();
            opened.engine.drain(10_000).unwrap();
        }
        let rows: Vec<(i64,i64,i64,i64,Option<i64>,i64)> = conn.prepare("SELECT vector_rowid,write_cursor,window_number,byte_start,byte_end,body_length FROM _fathomdb_vector_spans ORDER BY write_cursor").unwrap().query_map([], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).unwrap().collect::<Result<_,_>>().unwrap();
        assert_eq!(rows, [(1, 1, 0, 0, None, 6), (2, 2, 0, 0, None, 6)]);
    }
}

struct CoveredProvider {
    invalid: bool,
}
impl Embedder for CoveredProvider {
    fn identity(&self) -> EmbedderIdentity {
        Provider.identity()
    }
    fn embed(&self, input: &str) -> Result<Vector, EmbedderError> {
        Provider.embed(input)
    }
    fn truncation_offset(&self, input: &str) -> Result<Option<usize>, EmbedderError> {
        Ok(Some(if self.invalid { 1 } else { input.len() }))
    }
}

#[test]
fn projection_carries_provider_coverage() {
    assert_coverage(false);
}

#[test]
fn projection_rejects_non_utf8_offsets() {
    assert_coverage(true);
}

fn assert_coverage(invalid: bool) {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("coverage.sqlite");
        let opened =
            Engine::open_with_embedder_for_test(&path, Arc::new(CoveredProvider { invalid }))
                .unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        opened.engine.set_projection_retry_delays_for_test(&[]);
        opened.engine.write(&[node("écho")]).unwrap();
        opened.engine.drain(10_000).unwrap();
        let conn = Connection::open(&path).unwrap();
        let rows: Vec<Option<i64>> = conn
            .prepare("SELECT byte_end FROM _fathomdb_vector_spans")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        if invalid {
            assert!(rows.is_empty(), "invalid UTF-8 end must not publish a span");
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r
                    .get::<_, u64>(0))
                    .unwrap(),
                0
            );
        } else {
            assert_eq!(rows, [Some(5)]);
        }
    }
}

fn assert_bad_span_rejected(mutation: &str, populated: bool) {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("corrupt-span.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    if populated {
        opened.engine.write(&[node("écho")]).unwrap();
        opened.engine.drain(10_000).unwrap();
    }
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(mutation).unwrap();
    assert!(opened.engine.read_projection_generation_status().is_err(), "{mutation}");
    drop(conn);
    drop(opened);
    assert!(
        Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).is_err(),
        "reopen: {mutation}"
    );
}

#[test]
fn missing_span_is_not_complete() {
    assert_bad_span_rejected("DELETE FROM _fathomdb_vector_spans", true);
}
#[test]
fn mismatched_span_body_length_is_not_complete() {
    assert_bad_span_rejected("UPDATE _fathomdb_vector_spans SET body_length=99", true);
}
#[test]
fn persisted_non_utf8_span_is_not_complete() {
    assert_bad_span_rejected("UPDATE _fathomdb_vector_spans SET byte_end=1", true);
}
#[test]
fn orphan_span_cannot_hide_in_empty_fast_path() {
    assert_bad_span_rejected("INSERT INTO _fathomdb_vector_spans VALUES(99,99,0,0,NULL,0)", false);
}

fn assert_cleanup_authority_required(alter: bool) {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("cleanup.sqlite");
    drop(Engine::open(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("DROP TRIGGER _fathomdb_vector_spans_mapping_delete;").unwrap();
    if alter {
        conn.execute_batch("CREATE TRIGGER _fathomdb_vector_spans_mapping_delete AFTER DELETE ON _fathomdb_vector_rows BEGIN SELECT 1; END;").unwrap();
    }
    drop(conn);
    assert!(Engine::open(&path).is_err());
}
#[test]
fn missing_span_cleanup_trigger_is_refused() {
    assert_cleanup_authority_required(false);
}
#[test]
fn altered_span_cleanup_trigger_is_refused() {
    assert_cleanup_authority_required(true);
}

#[test]
fn custom_span_trigger_runs_and_invalidates_frozen_reads() {
    use fathomdb_engine::{ReadContextV1, ReadView, SearchFilter};
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("custom-span.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TRIGGER custom_span AFTER INSERT ON _fathomdb_vector_spans BEGIN UPDATE canonical_nodes SET reason='span-trigger' WHERE write_cursor=NEW.write_cursor; END;").unwrap();
    let (reached, release) = opened.engine.pause_projection_worker_before_write_lock_for_test();
    opened.engine.write(&[node("hello")]).unwrap();
    reached.wait();
    let frozen = opened.engine.freeze_read_context(
        &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
    );
    release.wait();
    let frozen = frozen.unwrap();
    opened.engine.drain(10_000).unwrap();
    assert_eq!(
        conn.query_row("SELECT reason FROM canonical_nodes", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "span-trigger"
    );
    assert!(opened.engine.validate_frozen_read_context_for_binding(&frozen).is_err());
}

#[test]
fn edge_supersession_retains_spans_until_source_erasure() {
    use fathomdb_engine::{InitialState, PreparedWrite, SourceId};
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    for logical in [false, true] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("edge-spans.sqlite");
        let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
        let endpoint = |id: &str| PreparedWrite::Node {
            kind: "entity".into(),
            body: "endpoint".into(),
            source_id: SourceId::new("test:endpoint-seed").unwrap(),
            logical_id: Some(id.into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        };
        opened.engine.write(&[endpoint("a"), endpoint("b"), endpoint("c")]).unwrap();
        let edge = |new: bool| PreparedWrite::Edge {
            kind: "rel".into(),
            from: "a".into(),
            to: if logical && new { "c" } else { "b" }.into(),
            source_id: SourceId::new("test:slice60").unwrap(),
            logical_id: logical.then(|| "same-edge".into()),
            body: Some(if new { "new" } else { "old" }.into()),
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        };
        let old = opened.engine.write(&[edge(false)]).unwrap().row_cursors[0];
        opened.engine.drain(10_000).unwrap();
        let conn = Connection::open(&path).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_spans WHERE write_cursor=?1",
                [old],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
            1
        );
        let old_vector: i64 = conn
            .query_row(
                "SELECT rowid FROM _fathomdb_vector_rows WHERE write_cursor=?1",
                [old],
                |r| r.get(0),
            )
            .unwrap();
        opened.engine.write(&[edge(true)]).unwrap();
        opened.engine.drain(10_000).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_spans WHERE write_cursor=?1",
                [old],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_spans", [], |r| r
                .get::<_, u64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            conn.query_row(
                "SELECT rowid FROM _fathomdb_vector_rows WHERE write_cursor=?1",
                [old],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            old_vector
        );
        let (slot, lc): (usize, Vec<u8>) = conn
            .query_row(
                "SELECT l.slot, ch.lifecycle_blob
                 FROM _fathomdb_vector_row_loc l
                 JOIN _fathomdb_vector_chunks ch ON ch.chunk_id = l.chunk_id
                 WHERE l.rowid=?1",
                [old_vector],
                |r| Ok((r.get::<_, i64>(0)? as usize, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(i64::from(lc[slot]), 2);
        assert!(opened.engine.search_text_only("old").unwrap().results.is_empty());
        let history = fathomdb_engine::ReadView { include_superseded: true, ..Default::default() };
        let hits = opened.engine.search_text_only_view("old", &history).unwrap();
        assert_eq!(hits.results.len(), 1);
        assert_eq!(hits.results[0].write_cursor, old);
        opened.engine.erase_source("test:slice60").unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_spans", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert!(opened.engine.search_text_only_view("old", &history).unwrap().results.is_empty());
        opened.engine.close().unwrap();
    }
}

struct MeanProvider;
impl Embedder for MeanProvider {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new(
            "fathomdb-bge-small-en-v1.5",
            "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a",
            384,
        )
    }
    fn embed(&self, _: &str) -> Result<Vector, EmbedderError> {
        Ok(vec![0.125; 384])
    }
    fn truncation_offset(&self, input: &str) -> Result<Option<usize>, EmbedderError> {
        Ok(Some(input.len()))
    }
}

#[test]
fn automatic_mean_pin_and_manual_recenter_preserve_spans_and_f32() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("recenter-spans.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(MeanProvider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    let count = fathomdb_engine::MEAN_VEC_PIN_THRESHOLD + 1;
    opened
        .engine
        .write(&(0..count).map(|i| node(&format!("body {i}"))).collect::<Vec<_>>())
        .unwrap();
    opened.engine.drain(30_000).unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows = || {
        conn.prepare("SELECT s.write_cursor,s.byte_end,s.body_length,v.embedding FROM _fathomdb_vector_spans s JOIN _fathomdb_vector_f32 v ON v.rowid=s.vector_rowid ORDER BY s.write_cursor").unwrap().query_map([],|r|Ok((r.get::<_,u64>(0)?,r.get::<_,u64>(1)?,r.get::<_,u64>(2)?,r.get::<_,Vec<u8>>(3)?))).unwrap().collect::<Result<Vec<_>,_>>().unwrap()
    };
    let before = rows();
    assert_eq!(before.len() as u64, count);
    assert!(before.iter().all(|(_, end, length, _)| end == length));
    opened.engine.recompute_mean().unwrap();
    assert_eq!(rows(), before);
}

struct BatchCoverageProvider {
    mode: u8,
    batch: std::sync::atomic::AtomicUsize,
    scalar: std::sync::atomic::AtomicUsize,
    in_batch: std::sync::atomic::AtomicBool,
}
impl Embedder for BatchCoverageProvider {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("batch-coverage", "test", 8)
    }
    fn embed(&self, _: &str) -> Result<Vector, EmbedderError> {
        self.in_batch.store(false, std::sync::atomic::Ordering::SeqCst);
        self.scalar.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(vec![1.0; 8])
    }
    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
        self.in_batch.store(true, std::sync::atomic::Ordering::SeqCst);
        self.batch.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(vec![vec![1.0; 8]; texts.len() - usize::from(self.mode == 1)])
    }
    fn truncation_offset(&self, input: &str) -> Result<Option<usize>, EmbedderError> {
        if self.mode == 2 && self.in_batch.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(Some(input.len() + 1));
        }
        Ok(Some(input.chars().next().unwrap().len_utf8()))
    }
}

#[test]
fn projection_batch_reports_utf8_extents_and_recovers_malformed_results() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "projection_batch_coverage_child", "--ignored", "--nocapture"])
        .env("FATHOMDB_PROJECTION_BATCH", "1")
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if start.elapsed() > std::time::Duration::from_secs(45) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("batch coverage child timed out");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
#[ignore = "spawned with process-local batch configuration"]
fn projection_batch_coverage_child() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    for mode in 0..3 {
        let provider = Arc::new(BatchCoverageProvider {
            mode,
            batch: AtomicUsize::new(0),
            scalar: AtomicUsize::new(0),
            in_batch: AtomicBool::new(false),
        });
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("batch.sqlite");
        let opened = Engine::open_with_embedder_for_test(&path, provider.clone()).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        let scalar_before = provider.scalar.load(Ordering::SeqCst);
        opened.engine.set_projection_scheduler_frozen_for_test(true);
        let bodies = ["ascii text", "éclair body", "🦀 body"];
        opened.engine.write(&(0..48).map(|i| node(bodies[i % 3])).collect::<Vec<_>>()).unwrap();
        opened.engine.set_projection_scheduler_frozen_for_test(false);
        opened.engine.drain(10_000).unwrap();
        assert!(provider.batch.load(Ordering::SeqCst) > 0, "must execute embed_batch, mode={mode}");
        if mode != 0 {
            assert!(provider.scalar.load(Ordering::SeqCst) > scalar_before);
        }
        let conn = Connection::open(&path).unwrap();
        let mut statement = conn.prepare("SELECT n.body,s.byte_end,s.body_length FROM _fathomdb_vector_spans s JOIN canonical_nodes n USING(write_cursor)").unwrap();
        let rows = statement
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?, r.get::<_, usize>(2)?))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), 48);
        for (body, end, length) in rows {
            assert_eq!(end, body.chars().next().unwrap().len_utf8());
            assert_eq!(length, body.len());
        }
    }
}

#[test]
fn span_insert_failure_rolls_back_the_entire_physical_tuple() {
    use std::sync::Barrier;
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance).unwrap();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("rollback.sqlite");
    let opened = Engine::open_with_embedder_for_test(&path, Arc::new(Provider)).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    let reported = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    opened
        .engine
        .pause_projection_commit_failure_cleanup_for_test(reported.clone(), release.clone());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TRIGGER reject_span BEFORE INSERT ON _fathomdb_vector_spans BEGIN SELECT RAISE(ABORT,'forced span insertion failure'); END;").unwrap();
    opened.engine.write(&[node("rollback body")]).unwrap();
    reported.wait();
    let counts = conn.query_row("SELECT (SELECT COUNT(*) FROM _fathomdb_vector_rows),(SELECT COUNT(*) FROM _fathomdb_vector_row_loc),(SELECT COUNT(*) FROM _fathomdb_vector_spans),(SELECT COUNT(*) FROM _fathomdb_projection_terminal)",[],|r|Ok((r.get::<_,u64>(0)?,r.get::<_,u64>(1)?,r.get::<_,u64>(2)?,r.get::<_,u64>(3)?)));
    let dropped = conn.execute_batch("DROP TRIGGER reject_span;");
    release.wait();
    dropped.unwrap();
    assert_eq!(counts.unwrap(), (0, 0, 0, 0));
}
