//! Slice 53 Part B — Real downstream consumer check for `fathomdb-inspector` on `0.8.39` stores.
//!
//! Verifies against real on-disk SQLite databases (zero mocks):
//! 1. Schema 41 store with `F3` typed properties and a `> 50`-neighbor hub surfaces truthful
//!    `query_context.complete == false` via `Reader::graph_serving` -> `Engine::graph_expand`.
//! 2. `lexical::engine_error` maps real `EngineError::WriteValidation { field, reason }` to
//!    `"invalid_range"` with zero echoed sentinel bytes.
//! 3. Read-only Inspector `Session::attach` leaves DB/WAL/SHM bytes SHA-256 identical.
//! 4. Under `#[cfg(feature = "cached-cpu")]`, real Slice-53 CPU-paced BGE vectors open and
//!    inspect cleanly through Inspector's `vectors` dispatch with zero DB mutation.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{
    fixtures,
    policy::Policy,
    session::Session,
    storage::{graph::Direction, lexical, Class, Filter, Reader},
};
use fathomdb_engine::{
    ArtifactRevisionId, CanonicalHash, EmbedderChoice, Engine, EngineError, InitialState,
    PreparedWrite, PropertyValue, ProvenancedNodeV1, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, WriteProvenanceV1,
};
use serde_json::json;
use sha2::{Digest, Sha256};

fn sha256_file_if_present(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    Some(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn snapshot_db(db_path: &Path) -> BTreeMap<String, Option<String>> {
    let mut out = BTreeMap::new();
    out.insert("db".to_string(), sha256_file_if_present(db_path));
    for suffix in ["-wal", "-shm"] {
        let mut os = db_path.as_os_str().to_os_string();
        os.push(suffix);
        out.insert(suffix.to_string(), sha256_file_if_present(&PathBuf::from(os)));
    }
    out
}

#[test]
fn s53_inspector_0839_hub_truncation_write_validation_and_zero_mutation() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("s53_inspector_0839.sqlite");

    let opened =
        Engine::open_with_choice(&db_path, EmbedderChoice::None).expect("open seed engine");
    let src = SourceId::new("slice53:inspector").expect("source id");

    // 1. Trigger a real EngineError::WriteValidation carrying a caller sentinel and confirm
    //    Inspector's lexical::engine_error returns static "invalid_range" with zero echo.
    const SENTINEL: &str = "S53_INSPECTOR_SENTINEL_7331";
    let wv_err = opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: SENTINEL.to_string(),
            source_id: src.clone(),
            logical_id: Some(format!("bad-{SENTINEL}")),
            state: InitialState::Active,
            reason: Some(SENTINEL.to_string()),
            valid_from: Some(500),
            valid_until: Some(100),
            properties: None,
        }])
        .expect_err("inverted validity window must return WriteValidation");
    assert!(matches!(
        wv_err,
        EngineError::WriteValidation {
            field: Some("valid_from"),
            reason: "inverted_validity_window",
        }
    ));
    let wv_display = wv_err.to_string();
    assert!(
        !wv_display.contains(SENTINEL),
        "EngineError::WriteValidation echoed sentinel: {wv_display}"
    );
    let mapped = lexical::engine_error(wv_err);
    assert_eq!(mapped, "invalid_range");
    assert!(!mapped.contains(SENTINEL));

    // 2. Seed Schema 41 store with provenanced F3 typed-property nodes and a 55-neighbor hub
    //    (> 50 result_limit) so Inspector's `graph_serving` -> `graph_expand(with_evidence=true)`
    //    exercises full frozen evidence + truthful truncation.
    let canonical_body = "inspector slice 53 canonical hub source";
    let digest: String =
        Sha256::digest(canonical_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev_id: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev_id).unwrap(),
            SourceVersionId::new("s53-v1").unwrap(),
            SourceRevisionId::new("s53-hub-r1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest.clone()).unwrap(),
        )
    };
    opened
        .engine
        .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "hub".to_string(),
            body: canonical_body.to_string(),
            source_id: src.clone(),
            logical_id: Some("hub-0839".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                ("tier".to_string(), PropertyValue::String("gold".to_string())),
                ("priority".to_string(), PropertyValue::Int(1)),
            ])),
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("s53-hub-r1").unwrap(),
                SourceVersionId::new("s53-v1").unwrap(),
            ),
        })])
        .expect("write canonical hub");

    let mut writes = Vec::with_capacity(110);
    for i in 0..55 {
        let id = format!("nbr-{i:03}");
        writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "doc".to_string(),
            body: format!("inspector slice 53 neighbor {i}"),
            source_id: src.clone(),
            logical_id: Some(id.clone()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                ("bucket".to_string(), PropertyValue::String(format!("b{}", i % 3))),
                ("rank".to_string(), PropertyValue::Int(i as i64)),
            ])),
            provenance: derived(&format!("s53-nbr-r{i:03}")),
        }));
        writes.push(fixtures::provenanced_edge(
            "links",
            "hub-0839",
            &id,
            "slice53:inspector",
            Some(&format!("edge-{i:03}")),
            None,
            Some(0.9),
            None,
            None,
            derived(&format!("s53-edge-r{i:03}")),
        ));
    }
    opened.engine.write(&writes).expect("write 55-neighbor hub");
    opened.engine.close().expect("close seed engine");

    let before = snapshot_db(&db_path);
    assert!(before["db"].is_some());

    let mut reader =
        Reader::new(Session::attach(&db_path, Policy::default()).expect("attach inspector"));
    let page = reader
        .page(
            Class::Node,
            0,
            50,
            Filter { identity: Some("hub-0839".to_string()), ..Default::default() },
        )
        .expect("page hub node");
    let hub_handle = page["items"][0]["handle"].as_str().expect("hub handle").to_string();

    let expanded = reader
        .graph_serving(&hub_handle, Direction::Outgoing, None, 1)
        .expect("graph_serving on 55-neighbor hub");
    assert_eq!(expanded["query_context"]["route"], "engine_frozen_graph_expand");
    assert_eq!(
        expanded["query_context"]["complete"],
        json!(false),
        "55-neighbor hub at result_limit=50 must report query_context.complete == false: {expanded}"
    );
    assert_eq!(expanded["scope"]["native_returned"], json!(50));

    reader.session.close().expect("close inspector session");

    let after = snapshot_db(&db_path);
    assert_eq!(
        before["db"], after["db"],
        "read-only Inspector attach/graph_serving must not mutate DB bytes"
    );
    // SQLite WAL-mode readonly opens may materialize a 0-byte -wal / -shm sidecar;
    // verify zero WAL bytes were written, and a second read-only open leaves DB/-wal/-shm
    // SHA-256 identical.
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    if let Ok(meta) = fs::metadata(PathBuf::from(wal_os)) {
        assert_eq!(meta.len(), 0, "read-only Inspector attach must write zero WAL bytes");
    }
    let reader2 =
        Reader::new(Session::attach(&db_path, Policy::default()).expect("re-attach inspector"));
    reader2.session.close().expect("close second inspector session");
    let after_second = snapshot_db(&db_path);
    assert_eq!(
        after, after_second,
        "repeated read-only Inspector attach must leave DB/-wal/-shm SHA-256 identical"
    );
}

#[cfg(feature = "cached-cpu")]
static INSPECTOR_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(feature = "cached-cpu")]
struct EnvRestoreGuard {
    saved: Vec<(&'static str, Option<String>)>,
}

#[cfg(feature = "cached-cpu")]
impl EnvRestoreGuard {
    fn set(pairs: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(pairs.len());
        for &(k, v) in pairs {
            saved.push((k, std::env::var(k).ok()));
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
        Self { saved }
    }
}

#[cfg(feature = "cached-cpu")]
impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (k, prev) in self.saved.iter().rev() {
            match prev {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

#[cfg(feature = "cached-cpu")]
#[test]
fn s53_inspector_cached_cpu_inspects_paced_bge_vectors_without_mutation() {
    use fathomdb_engine::{
        EngineConfig, ProjectionRole, ProjectionSpec, ProjectionVector, PropertyEntityClass,
    };

    let _env_lock = INSPECTOR_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _env_restore = EnvRestoreGuard::set(&[
        ("FATHOMDB_EMBED_DEVICE", Some("cpu")),
        ("CUDA_VISIBLE_DEVICES", Some("")),
        ("FATHOMDB_CPU_PACING", Some("1")),
        ("FATHOMDB_PROJECTION_MAX_BATCH", Some("8")),
        ("FATHOMDB_PROJECTION_TOKEN_BUDGET", Some("256")),
    ]);

    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("s53_inspector_bge.sqlite");

    let opened = Engine::open_with_choice_and_config(
        &db_path,
        EmbedderChoice::Default,
        EngineConfig::default(),
    )
    .expect("open cached-cpu seed engine");
    opened
        .engine
        .configure_projections(
            &[ProjectionSpec {
                name: "dense".to_string(),
                roles: [ProjectionRole::Searchable].into_iter().collect(),
                fts: None,
                vector: Some(ProjectionVector {
                    embedder: None,
                    dense_readiness: None,
                    kinds: Some(vec!["doc".to_string()]),
                }),
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .expect("configure dense projection");

    let src = SourceId::new("slice53:inspector-bge").expect("source id");
    let writes: Vec<PreparedWrite> = (0..12)
        .map(|i| PreparedWrite::Node {
            kind: "doc".to_string(),
            body: format!(
                "inspector cached cpu paced vector doc {i} verifying exact read-only bytes"
            ),
            source_id: src.clone(),
            logical_id: Some(format!("vdoc-{i:02}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect();
    opened.engine.write(&writes).expect("write vector docs");
    opened.engine.drain(120_000).expect("drain BGE embeddings");
    assert_eq!(opened.engine.read_embedding_readiness().expect("readiness").pending_count, 0);
    opened.engine.close().expect("close seed engine");

    let before = snapshot_db(&db_path);
    let mut reader =
        Reader::new(Session::attach(&db_path, Policy::default()).expect("attach inspector"));
    let page = crate::worker::dispatch(
        &mut reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 20, "filter": {"identity": "vdoc-00"}}),
    )
    .expect("page vdoc-00");
    let handle = page["items"][0]["handle"].as_str().expect("vdoc-00 handle").to_string();
    let vecs = crate::worker::dispatch(&mut reader, json!({"op": "vectors", "handle": handle}))
        .expect("inspect stored vectors");
    let items = vecs["items"].as_array().expect("vector items array");
    assert_eq!(items.len(), 1, "expected 1 stored vector for vdoc-00: {vecs}");
    assert_eq!(items[0]["producer"]["dimension"], json!(384));
    assert_eq!(items[0]["values"].as_array().map(Vec::len), Some(384));
    reader.session.close().expect("close inspector session");

    let after = snapshot_db(&db_path);
    assert_eq!(
        before["db"], after["db"],
        "read-only Inspector vector inspect must not mutate DB bytes"
    );
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    if let Ok(meta) = fs::metadata(PathBuf::from(wal_os)) {
        assert_eq!(meta.len(), 0, "read-only Inspector vector inspect must write zero WAL bytes");
    }
    let reader2 =
        Reader::new(Session::attach(&db_path, Policy::default()).expect("re-attach inspector"));
    reader2.session.close().expect("close second inspector session");
    let after_second = snapshot_db(&db_path);
    assert_eq!(
        after, after_second,
        "repeated read-only Inspector vector inspect must leave DB/-wal/-shm SHA-256 identical"
    );
}
