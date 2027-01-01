//! Slice 65 (`ALMOST-ESCAPE-HUNT-AND-SCALE-QUAL`) adversarial hardening & scale soak suite.
//!
//! Covers:
//! - `P65-1`: Golden `41 -> 42` upgrade, `SUM(active_head_count)` exact SQL parity,
//!   `declaration_digest` reopen parity, DPI/integrity clean, and `ActiveOnly` profile
//!   preservation across `configure_projections`, `register_vector_kind`, `rebuild_projections`,
//!   `compact`, `open_readonly`, and `logical-export/v2` round-trip.
//! - `P65-2`: `P1`/`P2`/`P3` interleaved churn on real `ActiveOnly` + `AllRevisions` (`Bin1F32`),
//!   pre-supersession positive control + `4 MiB` overlapping streaming GDPR canary scan,
//!   `0` `.embed()` calls on metadata updates (`max_l2 == 0.0`), `rank_changes == 0` /
//!   `max_score_diff == 0.0` vs disabled-optimization full-scan oracle, `255`/`256`/`257` chunk
//!   boundaries, and `include_superseded = true` -> `SoftFallback { branch: Vector }`.
//! - `P65-3`: Watermarked `status()` concurrent contention, clean-commit positive control,
//!   destructive ops / rolled-back savepoints, missing/corrupt watermark rows failing closed,
//!   trigger-bypassing external tamper on `canonical_nodes`, `canonical_edges`, and
//!   `_fathomdb_artifact_revisions`, plus pre- AND post-`ANALYZE` EQP checks asserting zero
//!   `SCAN canonical_edges` across all `0.8.40` query paths.
//! - `P65-4`: (a) Concurrent `open_readonly` / frozen readers during multi-batch
//!   `ActivateStagedSource` cutover & abandoned-staging GC; (b) real cross-process `SIGKILL`
//!   crash recovery mid-`compact_offline` (`ActiveOnly`) and mid-`ActivateStagedSource`;
//!   (c) exact `4,097`-chunk staged cutover & soft-closure retirement crossing
//!   `ACTIVATE_STAGED_BATCH_CHUNK = 4096`.
//! - `P65-5`: `ActivateStagedSource` `deny_unknown_fields`, strict `u64`
//!   `RESERVED_WRITE_CURSOR_KEY`, and `CollapseOptions` `TextLedger` (`10x`/`12x` +
//!   `(ar.scope, sl.source_revision_id)` `source_body` dedup vs `> 16 MiB` refusal).
//! - `W65-2 #2` (`AGENT_LONG=1` / `FATHOMDB_SCALE_QUAL=1`): `100k`-active / `1M`-superseded
//!   `384`-d `Bin1F32` `ActiveOnly` compaction & GDPR soak.
//! - `W65-2 #3` (`AGENT_LONG=1` / `FATHOMDB_SCALE_QUAL=1`): `1,500`-chunk `ActivateStagedSource`
//!   cutover + crash/rollback + concurrent `open_readonly` soak with Linux FD & thread bounds.
//!
//! Declared in `Cargo.toml` with `required-features = ["operator", "test-hooks"]` and ZERO
//! item-level `#[cfg(feature = ...)]` attributes.

#[allow(dead_code)]
#[path = "support/child_test.rs"]
mod child_test;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    compact_offline, export_logical_archive_v2, import_logical_archive_v2,
    inspect_data_plane_integrity, ActivateStagedSourceV1, ActuationBatchV1, ActuationOperationV1,
    ActuationOutcomeV1, ArtifactRevisionId, CanonicalHash, CeSearchOptions, CheckIntegrityOpts,
    CollapseOptions, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1, EmbedderChoice,
    Engine, EngineConfig, EngineError, EvidenceErrorReasonV1, EvidenceSearchRequestV1,
    GraphArmOptions, InitialState, LifecycleState, LogicalExportV2Options, LogicalImportV2Options,
    PreparedWrite, ProjectionFts, ProjectionGenerationErrorReason, ProjectionRole, ProjectionSpec,
    ProjectionVector, PropertyComparisonOp, PropertyEntityClass, PropertyMap, PropertyPredicate,
    PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1, ReadContextV1, ReadView, SearchFilter,
    SearchResult, Section, SoftFallbackBranch, SourceDependencyRegistrationV1, SourceId,
    SourceLocator, SourceRevisionId, SourceVersionId, TestEmbedderChoice, TraversalDirection,
    VectorRetentionMode, WriteProvenanceV1, ERASURE_DELETE_EDGE_ARMS_SQL,
    ERASURE_TOUCHING_EDGES_SQL, ERASURE_TOUCHING_EDGE_CURSORS_SQL,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

/// Normal probes take `.read()` (run concurrently); `AGENT_LONG` soak tests take `.write()`
/// so `VmHWM`, `/proc/self/fd`, and `/proc/self/status` `Threads:` are never perturbed by
/// sibling tests in the same test binary.
static SOAK_EXCLUSION_LOCK: RwLock<()> = RwLock::new(());

const ENV_S65_DB: &str = "FATHOMDB_S65_CHILD_DB";
const ENV_S65_READY: &str = "FATHOMDB_S65_CHILD_READY";
const ENV_S65_GUARD: &str = "FATHOMDB_S65_CHILD_GUARD";

const STREAMING_SCAN_BUF_BYTES: usize = 4 * 1024 * 1024; // 4 MiB fixed streaming buffer

const CANARY_VEC_8_SENTINEL: [f32; 8] = [
    0.1337_1337_f32,
    -0.424_242_4_f32,
    0.9876_543_f32,
    -0.1122_3344_f32,
    0.556_677_9_f32,
    -0.3141_5927_f32,
    0.2718_2818_f32,
    -0.8675_309_f32,
];

fn canary_vec_sentinel(dim: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(dim);
    for i in 0..dim {
        // Distinct non-trivial bit pattern per slot, L2-bounded and exact across dim=8 and dim=384.
        let base = CANARY_VEC_8_SENTINEL[i % CANARY_VEC_8_SENTINEL.len()];
        let tweak = ((i as f32) + 1.0) * 0.000_123_45_f32;
        out.push(if i < 8 { base } else { base * 0.5 + tweak });
    }
    out
}

fn f32_slice_to_le_bytes(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn db_path(dir: &TempDir, name: &str) -> PathBuf {
    dir.path().join(format!("{name}{SQLITE_SUFFIX}"))
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut s = db.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// RAII scratch directory routed to `FATHOMDB_SCALE_TMPDIR` or `/mnt/data/worktrees/.scale-scratch-s65-*`
/// (never unchecked `/tmp` for multi-thousand / 100k / 1M scratch stores).
struct ScaleScratchDir {
    path: PathBuf,
}

impl ScaleScratchDir {
    fn create(tag: &str) -> Self {
        let base = if let Some(dir) = std::env::var_os("FATHOMDB_SCALE_TMPDIR") {
            PathBuf::from(dir)
        } else {
            let worktrees_root = Path::new("/mnt/data/worktrees");
            if worktrees_root.is_dir() {
                worktrees_root.to_path_buf()
            } else {
                std::env::temp_dir()
            }
        };
        let pid = std::process::id();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = base.join(format!(".scale-scratch-s65-{tag}-{pid}-{nanos}"));
        fs::create_dir_all(&path).expect("create s65 scale scratch dir");
        Self { path }
    }

    fn db_path(&self, name: &str) -> PathBuf {
        self.path.join(format!("{name}{SQLITE_SUFFIX}"))
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for ScaleScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Count exact occurrences of `needle` in `path` using a fixed `4 MiB` streaming read buffer
/// with `(needle.len() - 1)` overlap across chunk boundaries so boundary-straddling sequences
/// are never missed and peak RAM stays O(4 MiB) even on multi-GB files.
fn streaming_count_pattern(path: &Path, needle: &[u8]) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let Ok(mut file) = File::open(path) else {
        return 0;
    };
    let overlap = needle.len() - 1;
    let mut buf = vec![0u8; STREAMING_SCAN_BUF_BYTES + overlap];
    let mut carry = 0usize;
    let mut count = 0usize;
    loop {
        let read_n =
            file.read(&mut buf[carry..carry + STREAMING_SCAN_BUF_BYTES]).expect("read scan");
        if read_n == 0 {
            break;
        }
        let valid = carry + read_n;
        if valid >= needle.len() {
            // Scan windows starting in [0 .. valid - needle.len() + 1].
            let slice = &buf[..valid];
            let mut pos = 0usize;
            while pos + needle.len() <= slice.len() {
                if &slice[pos..pos + needle.len()] == needle {
                    count += 1;
                }
                pos += 1;
            }
        }
        if overlap > 0 {
            let keep = valid.min(overlap);
            buf.copy_within(valid - keep..valid, 0);
            carry = keep;
        } else {
            carry = 0;
        }
    }
    count
}

fn streaming_count_db_and_wal(db: &Path, needle: &[u8]) -> usize {
    let mut total = streaming_count_pattern(db, needle);
    let wal = sidecar(db, "-wal");
    if let Ok(meta) = fs::metadata(&wal) {
        if meta.len() > 0 {
            total += streaming_count_pattern(&wal, needle);
        }
    }
    total
}

fn assert_active_head_count_sql_parity(path: &Path) -> i64 {
    let conn = Connection::open(path).expect("open db for active_head_count parity");
    let sum_active_head: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(active_head_count), 0) FROM _fathomdb_vector_chunks",
            [],
            |r| r.get(0),
        )
        .expect("query SUM(active_head_count)");
    let ground_truth: i64 = conn
        .query_row(
            "SELECT COUNT(*) \
             FROM _fathomdb_vector_rows vr \
             LEFT JOIN canonical_nodes n ON n.write_cursor = vr.write_cursor \
             LEFT JOIN canonical_edges e ON e.write_cursor = vr.write_cursor \
             WHERE (n.write_cursor IS NOT NULL AND n.superseded_at IS NULL AND n.state = 'active') \
                OR (e.write_cursor IS NOT NULL AND e.superseded_at IS NULL)",
            [],
            |r| r.get(0),
        )
        .expect("query ground truth active-head vector rows");
    assert_eq!(
        sum_active_head,
        ground_truth,
        "SUM(active_head_count)={sum_active_head} != SQL ground truth={ground_truth} on {}",
        path.display()
    );
    sum_active_head
}

fn assert_dpi_clean(path: &Path) {
    let report = inspect_data_plane_integrity(
        path,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 1000).unwrap(),
    )
    .expect("inspect_data_plane_integrity");
    assert!(
        report.findings.is_empty(),
        "expected 0 DPI findings on {}, got {:?}",
        path.display(),
        report.findings
    );
}

fn assert_dpi_clean_on_engine(engine: &Engine) {
    let report = engine
        .check_data_plane_integrity(DataPlaneIntegrityRequestV1::new_unbounded(None, 1000).unwrap())
        .expect("engine.check_data_plane_integrity");
    assert!(report.findings.is_empty(), "expected 0 DPI findings, got {:?}", report.findings);
}

fn assert_full_integrity_clean(engine: &Engine) {
    let report =
        engine.check_integrity(CheckIntegrityOpts { full: true }).expect("check_integrity(full)");
    assert!(
        matches!(report.semantic, Section::Clean),
        "expected Section::Clean from check_integrity(full=true), got {:?}",
        report.semantic
    );
}

#[derive(Clone, Debug)]
struct DeterministicEmbedder {
    dim: u32,
    name: String,
    calls: Arc<AtomicUsize>,
    canary_marker: Option<String>,
    canary_vec: Vec<f32>,
}

impl DeterministicEmbedder {
    fn new(name: &str, dim: u32, canary_marker: Option<&str>) -> Self {
        Self {
            dim,
            name: name.to_string(),
            calls: Arc::new(AtomicUsize::new(0)),
            canary_marker: canary_marker.map(ToString::to_string),
            canary_vec: canary_vec_sentinel(dim as usize),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn reset_calls(&self) {
        self.calls.store(0, Ordering::SeqCst);
    }

    fn vector_for(&self, text: &str) -> Vector {
        if let Some(marker) = self.canary_marker.as_deref() {
            if text.contains(marker) {
                return self.canary_vec.clone();
            }
        }
        let mut out = vec![0.0_f32; self.dim as usize];
        let mut h: u64 = 0xcbf29ce484222325;
        for b in text.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        for (i, slot) in out.iter_mut().enumerate() {
            h ^= (i as u64).wrapping_add(0x9e3779b97f4a7c15);
            h = h.wrapping_mul(0x100000001b3);
            let unit = ((h >> 40) as f32) / ((1u32 << 24) as f32);
            *slot = (unit * 2.0) - 1.0;
        }
        let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in &mut out {
                *v /= norm;
            }
        }
        out
    }
}

impl Embedder for DeterministicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new(self.name.clone(), "v1", self.dim)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.vector_for(text))
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
        self.calls.fetch_add(texts.len(), Ordering::SeqCst);
        Ok(texts.iter().map(|t| self.vector_for(t)).collect())
    }
}

/// Fast 384-d embedder for `W65-2` 100k/1M soak: returns exact sentinel bytes on canary text,
/// and cheap unit-norm basis-perturbed 384-d vectors otherwise so 360k+ embeddings complete fast.
#[derive(Clone, Debug)]
struct FastScale384Embedder {
    canary_marker: String,
    canary_vec: Vec<f32>,
    base_vecs: Vec<Vec<f32>>,
}

impl FastScale384Embedder {
    fn new(canary_marker: &str) -> Self {
        let mut base_vecs = Vec::with_capacity(16);
        for bucket in 0..16usize {
            let mut v = vec![0.0_f32; 384];
            let start = (bucket * 24) % 384;
            for j in 0..24 {
                v[(start + j) % 384] = (1.0 / 24.0_f32).sqrt();
            }
            base_vecs.push(v);
        }
        Self {
            canary_marker: canary_marker.to_string(),
            canary_vec: canary_vec_sentinel(384),
            base_vecs,
        }
    }

    fn vec_for(&self, text: &str) -> Vector {
        if text.contains(&self.canary_marker) {
            return self.canary_vec.clone();
        }
        let mut h: u64 = 0xcbf29ce484222325;
        for b in text.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        self.base_vecs[(h as usize) % self.base_vecs.len()].clone()
    }
}

impl Embedder for FastScale384Embedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s65-scale-384", "v1", 384)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        Ok(self.vec_for(text))
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
        Ok(texts.iter().map(|t| self.vec_for(t)).collect())
    }
}

#[derive(Clone, Debug)]
struct TopicEmbedder;

impl Embedder for TopicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s65-topic-semantic", "v1", 8)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut v = vec![0.0f32; 8];
        let lower = text.to_ascii_lowercase();
        let pairs = [
            ("topic0", "qalpha", 0usize),
            ("topic1", "qbeta", 1),
            ("topic2", "qgamma", 2),
            ("topic3", "qdelta", 3),
            ("topic4", "qepsilon", 4),
            ("topic5", "qzeta", 5),
            ("topic6", "qeta", 6),
            ("topic7", "qtheta", 7),
        ];
        for (doc_tok, query_tok, idx) in pairs {
            if lower.contains(doc_tok) || lower.contains(query_tok) {
                v[idx] = 1.0;
            }
        }
        if v.iter().all(|&x| x == 0.0) {
            v[7] = 1.0;
        }
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        for x in &mut v {
            *x /= norm;
        }
        Ok(v)
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
        texts.iter().map(|t| self.embed(t)).collect()
    }
}

#[derive(Clone)]
struct BarrierEmbedder {
    inner: DeterministicEmbedder,
    trigger_substring: String,
    triggered: Arc<AtomicBool>,
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
}

impl Embedder for BarrierEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        self.inner.identity()
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        if text.contains(&self.trigger_substring) && !self.triggered.swap(true, Ordering::SeqCst) {
            self.entered.wait();
            self.release.wait();
        }
        self.inner.embed(text)
    }
}

fn open_with_emb_and_cfg(path: &Path, emb: Arc<dyn Embedder>, cfg: EngineConfig) -> Engine {
    Engine::open_with_test_choice_and_config_for_test(path, TestEmbedderChoice::Caller(emb), cfg)
        .expect("open_with_emb_and_cfg")
        .engine
}

fn node_write(
    kind: &str,
    logical_id: &str,
    body: &str,
    source: &str,
    props: Option<PropertyMap>,
) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: SourceId::new(source).unwrap(),
        logical_id: Some(logical_id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: props,
    }
}

fn edge_write(
    logical_id: &str,
    from: &str,
    to: &str,
    kind: &str,
    body: Option<&str>,
) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        source_id: SourceId::new("src:s65").unwrap(),
        logical_id: Some(logical_id.to_string()),
        body: body.map(ToString::to_string),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

fn props_parent(parent_id: &str) -> PropertyMap {
    let mut map = BTreeMap::new();
    map.insert("parent_id".into(), PropertyValue::String(parent_id.into()));
    map
}

fn configure_parent_and_chunk_projections(engine: &Engine) {
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "parent_id".into(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "memory".into(),
                    roles: [ProjectionRole::Searchable].into_iter().collect(),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["parent_doc".into(), "chunk".into()]),
                    }),
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure parent_id + memory projections");
}

fn canonical_parent_node(
    logical_id: &str,
    revision_id: &str,
    version_id: &str,
    source_id: &str,
    body: &str,
    state: InitialState,
) -> ProvenancedNodeV1 {
    ProvenancedNodeV1 {
        kind: "parent_doc".into(),
        body: body.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: Some(logical_id.into()),
        state,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props_parent(logical_id)),
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new(revision_id).unwrap(),
            SourceVersionId::new(version_id).unwrap(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn derived_chunk_node(
    logical_id: &str,
    revision_id: &str,
    parent_rev: &str,
    parent_ver: &str,
    source_id: &str,
    parent_id: &str,
    body: &str,
    parent_hash: &str,
    state: InitialState,
) -> ProvenancedNodeV1 {
    ProvenancedNodeV1 {
        kind: "chunk".into(),
        body: body.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: Some(logical_id.into()),
        state,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props_parent(parent_id)),
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new(revision_id).unwrap(),
            SourceVersionId::new(parent_ver).unwrap(),
            SourceRevisionId::new(parent_rev).unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(parent_hash).unwrap(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn stage_parent_and_chunks(
    engine: &Engine,
    op_prefix: &str,
    parent_lid: &str,
    parent_rev: &str,
    parent_ver: &str,
    source_id: &str,
    parent_body: &str,
    chunk_count: usize,
    topic_tag: &str,
    state: InitialState,
) {
    let parent_hash = sha256_hex(parent_body);
    let p_rec = engine
        .actuate(
            ActuationBatchV1::new(
                format!("{op_prefix}-parent"),
                vec![ActuationOperationV1::PutCanonicalNode(canonical_parent_node(
                    parent_lid,
                    parent_rev,
                    parent_ver,
                    source_id,
                    parent_body,
                    state,
                ))],
            )
            .unwrap(),
        )
        .expect("actuate parent");
    assert_eq!(p_rec.outcome, ActuationOutcomeV1::Committed);

    const CHUNKS_PER_BATCH: usize = 50;
    let mut batch_idx = 0usize;
    let mut start = 0usize;
    while start < chunk_count {
        let end = (start + CHUNKS_PER_BATCH).min(chunk_count);
        let mut ops = Vec::with_capacity((end - start) * 2);
        for i in start..end {
            let c_lid = format!("{parent_rev}-chunk-{i:05}");
            let c_rev = format!("{parent_rev}-crev-{i:05}");
            let c_body = format!("{topic_tag} {parent_rev} passage number {i}");
            ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk_node(
                &c_lid,
                &c_rev,
                parent_rev,
                parent_ver,
                source_id,
                parent_lid,
                &c_body,
                &parent_hash,
                state,
            )));
            ops.push(ActuationOperationV1::RegisterSourceDependency(
                SourceDependencyRegistrationV1::new(
                    format!("{parent_rev}-dep-{i:05}"),
                    parent_rev,
                    &c_rev,
                )
                .unwrap(),
            ));
        }
        let rec = engine
            .actuate(ActuationBatchV1::new(format!("{op_prefix}-b{batch_idx}"), ops).unwrap())
            .expect("actuate chunk batch");
        assert_eq!(rec.outcome, ActuationOutcomeV1::Committed);
        start = end;
        batch_idx += 1;
    }
}

fn search_collapsed(
    engine: &Engine,
    query: &str,
    collapse: &CollapseOptions,
    limit: usize,
) -> SearchResult {
    engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            0,
            false,
            0.5,
            20,
            false,
            &ReadView::default(),
            limit,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            Some(collapse),
        )
        .expect("search_collapsed")
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

fn read_f32_vec(path: &Path, rowid: u64) -> Vec<f32> {
    let conn = Connection::open(path).unwrap();
    let blob: Vec<u8> = conn
        .query_row(
            "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1",
            [rowid as i64],
            |r| r.get(0),
        )
        .unwrap();
    blob.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

#[cfg(target_os = "linux")]
fn read_proc_status_u64(field: &str) -> Option<u64> {
    let text = fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(field) {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn vm_hwm_bytes() -> u64 {
    read_proc_status_u64("VmHWM:").unwrap_or(0) * 1024
}

#[cfg(not(target_os = "linux"))]
fn vm_hwm_bytes() -> u64 {
    0
}

#[cfg(target_os = "linux")]
fn vm_rss_bytes() -> u64 {
    read_proc_status_u64("VmRSS:").unwrap_or(0) * 1024
}

#[cfg(not(target_os = "linux"))]
fn vm_rss_bytes() -> u64 {
    0
}

#[cfg(target_os = "linux")]
fn open_fd_count() -> usize {
    fs::read_dir("/proc/self/fd").map(|it| it.count()).unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn process_thread_count() -> u64 {
    read_proc_status_u64("Threads:").unwrap_or(0)
}

// ============================================================================
// P65-1: Golden 41 -> 42 Upgrade & ActiveOnly Profile Preservation
// ============================================================================

#[test]
fn p65_1_golden_41_to_42_upgrade_and_active_only_profile_preservation() {
    let _guard = SOAK_EXCLUSION_LOCK.read().unwrap_or_else(|p| p.into_inner());
    let dir = TempDir::new().unwrap();

    // Part A: Upgrade disposable clone of golden-0.8.39-schema41.sqlite (41 -> 42).
    let golden = repo_root().join("dev/fixtures/golden-0.8.39-schema41.sqlite");
    assert!(golden.is_file(), "missing golden fixture at {}", golden.display());
    let upgraded_path = db_path(&dir, "golden_41_to_42");
    fs::copy(&golden, &upgraded_path).expect("copy golden-0.8.39-schema41.sqlite");
    let backup_dir = dir.path().join("backups_41_42");
    fs::create_dir_all(&backup_dir).unwrap();

    let digest_after_upgrade = {
        let opened = Engine::open_with_choice_config_create_and_migrate(
            &upgraded_path,
            EmbedderChoice::None,
            EngineConfig::default(),
            false,
            true,
            Some(backup_dir),
        )
        .expect("41 -> 42 upgrade");
        assert_eq!(opened.report.schema_version_before, 41);
        assert_eq!(opened.report.schema_version_after, 42);
        assert_eq!(opened.engine.vector_retention(), VectorRetentionMode::AllRevisions);
        assert_full_integrity_clean(&opened.engine);
        let st = opened.engine.read_projection_generation_status().expect("post-upgrade status");
        opened.engine.close().unwrap();
        st.declaration_sha256
    };
    {
        let conn = Connection::open(&upgraded_path).unwrap();
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, 42, "upgraded fixture must be Schema 42");
    }

    // Exact SUM(active_head_count) SQL parity + DPI 0 findings + reopen declaration_digest parity.
    let active_heads = assert_active_head_count_sql_parity(&upgraded_path);
    assert!(active_heads > 0, "golden 41 fixture must have >0 active-head vectors");
    assert_dpi_clean(&upgraded_path);
    {
        let reopened = Engine::open_with_choice(&upgraded_path, EmbedderChoice::None)
            .expect("reopen upgraded 42 db")
            .engine;
        let st = reopened.read_projection_generation_status().expect("reopen status");
        assert_eq!(
            st.declaration_sha256, digest_after_upgrade,
            "declaration_digest must match exactly across post-upgrade reopen"
        );
        assert_full_integrity_clean(&reopened);
        reopened.close().unwrap();
    }

    // Part B: ActiveOnly profile preservation across configure_projections, register_vector_kind,
    // rebuild_projections, compact, open_readonly, and logical-export/v2 round-trip.
    let ao_path = db_path(&dir, "active_only_preservation");
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new("s65-p1", 8, None));
    let ao_cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);

    let assert_stored_active_only = |p: &Path, stage: &str| {
        let conn = Connection::open(p).unwrap();
        let stored: String = conn
            .query_row(
                "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, "active_only", "{stage}: vector_retention was clobbered to {stored:?}");
    };

    {
        let engine = open_with_emb_and_cfg(&ao_path, Arc::clone(&emb), ao_cfg.clone());
        assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);

        // 1. configure_projections
        engine
            .configure_projections(
                &[
                    ProjectionSpec {
                        name: "tag".into(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        source: None,
                        fts: None,
                        vector: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "body".into(),
                        roles: BTreeSet::from([ProjectionRole::Searchable]),
                        source: None,
                        fts: Some(ProjectionFts { tokenizer: None }),
                        vector: Some(ProjectionVector {
                            embedder: None,
                            dense_readiness: None,
                            kinds: Some(vec!["doc".into(), "custom_kind".into()]),
                        }),
                        entity_class: PropertyEntityClass::Node,
                    },
                ],
                &[],
            )
            .expect("configure_projections");
        assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);

        // 2. register_vector_kind (explicitly enrolling another kind + writing custom_kind)
        engine.configure_vector_kind_for_test("note").expect("register_vector_kind");
        engine
            .write(&[
                node_write("doc", "ao-1", "alpha version one", "src:ao", None),
                node_write("custom_kind", "ao-2", "beta custom kind", "src:ao", None),
                node_write("note", "ao-3", "gamma note kind", "src:ao", None),
            ])
            .unwrap();
        engine.drain(15_000).unwrap();
        engine.write(&[node_write("doc", "ao-1", "alpha version two", "src:ao", None)]).unwrap();
        engine.drain(15_000).unwrap();
        assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);

        // 3. rebuild_projections
        engine.rebuild_projections().expect("rebuild_projections");
        engine.drain(15_000).unwrap();
        assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);

        // 4. compact
        let _ = engine.compact(u32::MAX).expect("compact");
        assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);
        assert_full_integrity_clean(&engine);
        engine.close().unwrap();
    }
    assert_stored_active_only(&ao_path, "after configure/register/rebuild/compact");
    assert_active_head_count_sql_parity(&ao_path);
    assert_dpi_clean(&ao_path);

    // 5. open_readonly preserves ActiveOnly
    {
        let ro = Engine::open_readonly_with_choice_and_config(
            &ao_path,
            EmbedderChoice::None,
            EngineConfig::default(),
        )
        .expect("open_readonly")
        .engine;
        assert_eq!(ro.vector_retention(), VectorRetentionMode::ActiveOnly);
        ro.close().unwrap();
    }

    // 6. logical-export/v2 round-trip preserves ActiveOnly under both reuse_vectors=true & false.
    let export_dir = dir.path().join("ao_export_v2");
    export_logical_archive_v2(
        &ao_path,
        &export_dir,
        LogicalExportV2Options { include_vectors: true, include_audit: true },
    )
    .expect("export_logical_archive_v2");

    for reuse_vectors in [true, false] {
        let restored = db_path(&dir, &format!("ao_restored_{reuse_vectors}"));
        import_logical_archive_v2(
            &export_dir,
            &restored,
            LogicalImportV2Options {
                reuse_vectors,
                expected_embedder: if reuse_vectors { Some(emb.identity()) } else { None },
                ..Default::default()
            },
        )
        .expect("import_logical_archive_v2");
        assert_stored_active_only(&restored, &format!("logical-export/v2 reuse={reuse_vectors}"));
        if reuse_vectors {
            let reopened =
                open_with_emb_and_cfg(&restored, Arc::clone(&emb), EngineConfig::default());
            assert_eq!(reopened.vector_retention(), VectorRetentionMode::ActiveOnly);
            reopened.drain(15_000).unwrap();
            assert_full_integrity_clean(&reopened);
            reopened.close().unwrap();
            assert_active_head_count_sql_parity(&restored);
        } else {
            let reopened = Engine::open_with_choice(&restored, EmbedderChoice::None)
                .expect("reopen !reuse_vectors restored db")
                .engine;
            assert_eq!(reopened.vector_retention(), VectorRetentionMode::ActiveOnly);
            let st = reopened.read_projection_generation_status().unwrap();
            assert_eq!(
                st.pending_count, 3,
                "only the 3 active heads must be pending after !reuse_vectors import"
            );
            assert_full_integrity_clean(&reopened);
            reopened.close().unwrap();
        }
        assert_dpi_clean(&restored);
    }
}

// ============================================================================
// P65-2: P1/P2/P3 Interleaved Churn, Streaming GDPR Canary & Full-Scan Oracle
// ============================================================================

#[test]
fn p65_2_superseded_vector_churn_differential_and_streaming_gdpr_canary() {
    let _guard = SOAK_EXCLUSION_LOCK.read().unwrap_or_else(|p| p.into_inner());
    let dir = TempDir::new().unwrap();

    let canary_vec_marker = "S65_GDPR_VEC_CANARY";
    let canary_attr_marker = "S65_GDPR_ATTR_CANARY_7a6b5c4d";
    let canary_vec_bytes = f32_slice_to_le_bytes(&canary_vec_sentinel(8));

    // Part A: ActiveOnly store — interleaved P2 body churn, P3 metadata reuse, compact mid-churn,
    // streaming 4 MiB GDPR canary scan (positive control -> 0 occurrences), 255/256/257 boundaries,
    // and include_superseded=true SoftFallback { branch: Vector }.
    let ao_path = db_path(&dir, "p65_2_active_only");
    let det_ao = Arc::new(DeterministicEmbedder::new("s65-p2", 8, Some(canary_vec_marker)));
    let emb_ao: Arc<dyn Embedder> = det_ao.clone();
    let ao_cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);

    {
        let engine = open_with_emb_and_cfg(&ao_path, Arc::clone(&emb_ao), ao_cfg.clone());
        engine
            .configure_projections(
                &[
                    ProjectionSpec {
                        name: "parent".into(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        source: None,
                        fts: None,
                        vector: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "secret_tag".into(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        source: None,
                        fts: None,
                        vector: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "body".into(),
                        roles: BTreeSet::from([ProjectionRole::Searchable]),
                        source: None,
                        fts: Some(ProjectionFts { tokenizer: None }),
                        vector: Some(ProjectionVector {
                            embedder: None,
                            dense_readiness: None,
                            kinds: Some(vec!["doc".into()]),
                        }),
                        entity_class: PropertyEntityClass::Node,
                    },
                ],
                &[],
            )
            .unwrap();

        // Seed 257 docs crossing the 255/256/257 chunk boundary!
        // Docs with i % 4 != 0 carry BOTH the sentinel vector canary AND UTF-8 attribute canary.
        let mut initial = Vec::with_capacity(257);
        for i in 0..257usize {
            let is_canary = i % 4 != 0;
            let body = if is_canary {
                format!("{canary_vec_marker} boundary doc {i} topic_{}", i % 5)
            } else {
                format!("anchor keep doc {i} topic_{}", i % 5)
            };
            let mut props = BTreeMap::new();
            props.insert("parent".to_string(), PropertyValue::String(format!("grp-{}", i % 16)));
            props.insert(
                "secret_tag".to_string(),
                PropertyValue::String(if is_canary {
                    format!("{canary_attr_marker}-{i}")
                } else {
                    format!("anchor-{i}")
                }),
            );
            initial.push(node_write("doc", &format!("d-{i:03}"), &body, "src:p2:v1", Some(props)));
        }
        engine.write(&initial).unwrap();
        engine.drain(30_000).unwrap();

        // Verify 255/256/257 boundary CollapseOptions search works cleanly.
        let collapse = CollapseOptions::new("parent").unwrap();
        let col_257 = search_collapsed(&engine, "boundary", &collapse, 16);
        assert!(!col_257.results.is_empty(), "collapsed search at 257 rows must return hits");

        // Pre-supersession POSITIVE CONTROL: prove BOTH sentinel f32 vector bytes exist on disk
        // (via fixed 4 MiB overlapping streaming scan) AND UTF-8 attr canary exists in
        // `_fathomdb_vector_chunk_attrs.values_blob` prior to retirement!
        let pre_vec_hits = streaming_count_db_and_wal(&ao_path, &canary_vec_bytes);
        assert!(
            pre_vec_hits > 0,
            "pre-supersession positive control: f32 vector canary must exist on disk"
        );
        {
            let conn = Connection::open(&ao_path).unwrap();
            let blobs: Vec<Vec<u8>> = conn
                .prepare("SELECT values_blob FROM _fathomdb_vector_chunk_attrs")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            assert!(
                blobs.iter().any(|b| b
                    .windows(canary_attr_marker.len())
                    .any(|w| w == canary_attr_marker.as_bytes())),
                "pre-supersession positive control: UTF-8 attr canary must exist in _fathomdb_vector_chunk_attrs"
            );
        }

        // P3 metadata-only updates on anchor docs (unchanged body -> 0 .embed() calls, max_l2 == 0.0).
        let anchor_cursor_before: u64 = {
            let conn = Connection::open(&ao_path).unwrap();
            conn.query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'd-000' AND superseded_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        let vec_before = read_f32_vec(&ao_path, anchor_cursor_before);
        det_ao.reset_calls();
        let mut p3_props = BTreeMap::new();
        p3_props.insert("parent".to_string(), PropertyValue::String("grp-0".to_string()));
        p3_props.insert(
            "secret_tag".to_string(),
            PropertyValue::String("anchor-0-meta-v2".to_string()),
        );
        let anchor_cursor_after = engine
            .write(&[node_write(
                "doc",
                "d-000",
                "anchor keep doc 0 topic_0",
                "src:p2:p3",
                Some(p3_props),
            )])
            .unwrap()
            .cursor;
        assert_eq!(det_ao.call_count(), 0, "P3 metadata-only update MUST invoke 0 .embed() calls");
        let vec_after = read_f32_vec(&ao_path, anchor_cursor_after);
        let max_l2: f32 = vec_before
            .iter()
            .zip(vec_after.iter())
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f32>()
            .sqrt();
        assert_eq!(max_l2, 0.0, "P3 reused vector must match bit-for-bit (max_l2 == 0.0)");

        // P2 body-changing churn retiring ALL canary docs (75% of chunk 0 + chunk 1), keeping 255/256/257
        // transitions exercised (retire 2 docs via transition(Deleted) to hit 255, add 1 -> 256, add 1 -> 257).
        let mut scrub_writes = Vec::new();
        for i in 0..257usize {
            if i % 4 != 0 {
                let mut props = BTreeMap::new();
                props
                    .insert("parent".to_string(), PropertyValue::String(format!("grp-{}", i % 16)));
                props.insert(
                    "secret_tag".to_string(),
                    PropertyValue::String(format!("scrubbed-clean-{i}")),
                );
                scrub_writes.push(node_write(
                    "doc",
                    &format!("d-{i:03}"),
                    &format!("scrubbed clean replacement {i} topic_{}", i % 5),
                    "src:p2:v2",
                    Some(props),
                ));
            }
        }
        engine.write(&scrub_writes).unwrap();
        engine.drain(30_000).unwrap();

        // Compact mid-churn and exercise exact 255 -> 256 -> 257 active boundary counts!
        let cmp = engine.compact(u32::MAX).expect("mid-churn compact");
        assert!(cmp.vector_chunks_compacted > 0, "expected sparse chunk compaction mid-churn");

        // Drop 2 docs -> 255 active; verify CollapseOptions; add back -> 256 -> 257.
        engine.transition("d-255", LifecycleState::Deleted, Some("boundary-255".into())).unwrap();
        engine.transition("d-256", LifecycleState::Deleted, Some("boundary-255".into())).unwrap();
        engine.drain(15_000).unwrap();
        assert_eq!(assert_active_head_count_sql_parity(&ao_path), 255);
        assert!(!search_collapsed(&engine, "scrubbed", &collapse, 16).results.is_empty());

        engine
            .write(&[node_write(
                "doc",
                "d-255-reborn",
                "boundary 256 doc",
                "src:p2:b",
                Some(BTreeMap::from([("parent".into(), PropertyValue::String("grp-256".into()))])),
            )])
            .unwrap();
        engine.drain(15_000).unwrap();
        assert_eq!(assert_active_head_count_sql_parity(&ao_path), 256);

        engine
            .write(&[node_write(
                "doc",
                "d-256-reborn",
                "boundary 257 doc",
                "src:p2:b",
                Some(BTreeMap::from([("parent".into(), PropertyValue::String("grp-257".into()))])),
            )])
            .unwrap();
        engine.drain(15_000).unwrap();
        assert_eq!(assert_active_head_count_sql_parity(&ao_path), 257);

        // include_superseded = true on ActiveOnly -> SoftFallback { branch: Vector }.
        let sup_view = ReadView { include_superseded: true, ..ReadView::default() };
        let sup_res = engine.search_view("anchor", &sup_view).unwrap();
        assert!(!sup_res.results.is_empty());
        assert_eq!(
            sup_res.soft_fallback.as_ref().map(|sf| sf.branch),
            Some(SoftFallbackBranch::Vector),
            "ActiveOnly + include_superseded must trigger SoftFallback {{ branch: Vector }}"
        );

        let _ = engine.compact(u32::MAX).expect("final compact");
        assert_full_integrity_clean(&engine);
        engine.close().unwrap();
    }

    // PRAGMA wal_checkpoint(TRUNCATE) + fixed 4 MiB overlapping streaming scan -> 0 raw f32
    // vector canary bytes anywhere in `.sqlite` or `-wal`, AND 0 UTF-8 attribute canary bytes
    // in `_fathomdb_vector_chunk_attrs.values_blob`!
    {
        let conn = Connection::open(&ao_path).unwrap();
        let blobs: Vec<Vec<u8>> = conn
            .prepare("SELECT values_blob FROM _fathomdb_vector_chunk_attrs")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        let attr_leaks = blobs
            .iter()
            .filter(|b| {
                b.windows(canary_attr_marker.len()).any(|w| w == canary_attr_marker.as_bytes())
            })
            .count();
        assert_eq!(
            attr_leaks, 0,
            "retired vector chunk attrs must have 0 UTF-8 attribute canary occurrences"
        );
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    }
    assert_eq!(
        streaming_count_db_and_wal(&ao_path, &canary_vec_bytes),
        0,
        "post-compact 4 MiB streaming scan found leaked f32 vector canary bytes!"
    );
    assert_active_head_count_sql_parity(&ao_path);
    assert_dpi_clean(&ao_path);

    // Part B: Supersession-before-drain race under ActiveOnly using BarrierEmbedder.
    {
        let race_path = db_path(&dir, "p65_2_supersede_before_drain");
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let emb: Arc<dyn Embedder> = Arc::new(BarrierEmbedder {
            inner: DeterministicEmbedder::new("s65-p2-race", 8, None),
            trigger_substring: "RACE_HOLD_ME".into(),
            triggered: Arc::new(AtomicBool::new(false)),
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        });
        let eng = open_with_emb_and_cfg(&race_path, emb, ao_cfg);
        eng.configure_vector_kind_for_test("doc").unwrap();
        let c1 = eng
            .write(&[node_write("doc", "race-k", "RACE_HOLD_ME v1", "src:race", None)])
            .unwrap()
            .cursor;
        entered.wait();
        let c2 = eng
            .write(&[node_write("doc", "race-k", "replacement v2", "src:race", None)])
            .unwrap()
            .cursor;
        assert!(c2 > c1);
        release.wait();
        eng.drain(15_000).unwrap();
        assert_full_integrity_clean(&eng);
        eng.close().unwrap();
        assert_eq!(assert_active_head_count_sql_parity(&race_path), 1);
        assert_dpi_clean(&race_path);
    }

    // Part C: AllRevisions P1 differential oracle vs disabled-optimization full-scan clone.
    let all_path = db_path(&dir, "p65_2_all_revisions");
    let emb_all: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new("s65-p2-all", 8, None));
    let mut f3_filter = SearchFilter::default();
    f3_filter.kind = Some("doc".into());
    f3_filter.property_predicates.push(PropertyPredicate::Compare {
        key: "tag".into(),
        op: PropertyComparisonOp::Eq,
        value: PropertyValue::String("t-1".into()),
    });
    let collapse = CollapseOptions::new("parent").unwrap();
    let q_hybrid = "differential corpus topic_2";
    let q_vec_only = "zzz_zero_fts_hit_vector_only_probe";

    let (p1_vec, p1_hyb, p1_f3, p1_col) = {
        {
            let eng =
                open_with_emb_and_cfg(&all_path, Arc::clone(&emb_all), EngineConfig::default());
            eng.configure_projections(
                &[
                    ProjectionSpec {
                        name: "parent".into(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        source: None,
                        fts: None,
                        vector: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "tag".into(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        source: None,
                        fts: None,
                        vector: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "body".into(),
                        roles: BTreeSet::from([ProjectionRole::Searchable]),
                        source: None,
                        fts: None,
                        vector: Some(ProjectionVector {
                            embedder: None,
                            dense_readiness: None,
                            kinds: Some(vec!["doc".into()]),
                        }),
                        entity_class: PropertyEntityClass::Node,
                    },
                ],
                &[],
            )
            .unwrap();
            eng.close().unwrap();
        }
        {
            // Lower chunk_rows = 8 (matching p65_4(b.1)) so superseding docs 0..32 produces
            // genuine dead chunks with `active_head_count = 0 AND live_count > 0` for P1 skip.
            let conn = Connection::open(&all_path).unwrap();
            let updated = conn
                .execute(
                    "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 8 WHERE profile = 'default'",
                    [],
                )
                .unwrap();
            assert_eq!(updated, 1, "expected to lower chunk_rows on default embedder profile");
        }
        let eng = open_with_emb_and_cfg(&all_path, Arc::clone(&emb_all), EngineConfig::default());

        let seed: Vec<_> = (0..64usize)
            .map(|i| {
                let props = BTreeMap::from([
                    ("parent".into(), PropertyValue::String(format!("g-{}", i % 10))),
                    ("tag".into(), PropertyValue::String(format!("t-{}", i % 3))),
                ]);
                node_write(
                    "doc",
                    &format!("diff-{i}"),
                    &format!("differential corpus topic_{} item_{i}", i % 5),
                    "src:diff",
                    Some(props),
                )
            })
            .collect();
        eng.write(&seed).unwrap();
        eng.drain(20_000).unwrap();

        // Supersede half twice so multiple superseded chunks accumulate.
        for rev in 1..=2 {
            let upd: Vec<_> = (0..32usize)
                .map(|i| {
                    let props = BTreeMap::from([
                        ("parent".into(), PropertyValue::String(format!("g-{}", i % 10))),
                        ("tag".into(), PropertyValue::String(format!("t-{}", i % 3))),
                    ]);
                    node_write(
                        "doc",
                        &format!("diff-{i}"),
                        &format!("differential corpus rev_{rev} topic_{} item_{i}", i % 5),
                        "src:diff",
                        Some(props),
                    )
                })
                .collect();
            eng.write(&upd).unwrap();
            eng.drain(20_000).unwrap();
        }
        assert_full_integrity_clean(&eng);
        let dead_chunks: i64 = {
            let conn = Connection::open(&all_path).unwrap();
            conn.query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_chunks WHERE active_head_count = 0 AND live_count > 0",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert!(
            dead_chunks > 0,
            "Part C must create genuine dead chunks (active_head_count = 0 AND live_count > 0) before P1 search, got {dead_chunks}"
        );
        let r_vec = eng.search(q_vec_only).unwrap();
        assert!(!r_vec.results.is_empty());
        let r_hyb = eng.search(q_hybrid).unwrap();
        let r_f3 = eng.search_filtered(q_hybrid, Some(f3_filter.clone())).unwrap();
        let r_col = search_collapsed(&eng, q_hybrid, &collapse, 10);
        eng.close().unwrap();
        (r_vec, r_hyb, r_f3, r_col)
    };
    assert_active_head_count_sql_parity(&all_path);
    assert_dpi_clean(&all_path);

    let oracle_path = db_path(&dir, "p65_2_fullscan_oracle");
    fs::copy(&all_path, &oracle_path).unwrap();
    {
        let conn = Connection::open(&oracle_path).unwrap();
        conn.execute("UPDATE _fathomdb_vector_chunks SET active_head_count = live_count", [])
            .unwrap();
    }
    let oracle_eng = open_with_emb_and_cfg(&oracle_path, emb_all, EngineConfig::default());
    let b0_vec = oracle_eng.search(q_vec_only).unwrap();
    let b0_hyb = oracle_eng.search(q_hybrid).unwrap();
    let b0_f3 = oracle_eng.search_filtered(q_hybrid, Some(f3_filter)).unwrap();
    let b0_col = search_collapsed(&oracle_eng, q_hybrid, &collapse, 10);
    oracle_eng.close().unwrap();

    for (label, p1, b0) in [
        ("vector_only", &p1_vec.results, &b0_vec.results),
        ("hybrid", &p1_hyb.results, &b0_hyb.results),
        ("f3_selective", &p1_f3.results, &b0_f3.results),
        ("collapse_grouped", &p1_col.results, &b0_col.results),
    ] {
        assert_eq!(p1.len(), b0.len(), "{label}: count mismatch");
        for (idx, (a, b)) in p1.iter().zip(b0.iter()).enumerate() {
            assert_eq!(a.write_cursor, b.write_cursor, "{label}: rank_change at {idx}");
            assert_eq!((a.score - b.score).abs(), 0.0, "{label}: max_score_diff > 0 at {idx}");
        }
    }
}

// ============================================================================
// P65-3: Watermarked status() Contention, Tamper Detection & Full EQP Oracle
// ============================================================================

#[test]
fn p65_3_watermarked_status_concurrent_tamper_and_full_eqp_oracle() {
    let _guard = SOAK_EXCLUSION_LOCK.read().unwrap_or_else(|p| p.into_inner());
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "p65_3_watermarked_status");
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new("s65-p3", 8, None));

    // Part A: Concurrent writers + projection workers + status() readers + clean-commit positive
    // control + destructive ops + rolled-back savepoints.
    {
        let engine =
            Arc::new(open_with_emb_and_cfg(&path, Arc::clone(&emb), EngineConfig::default()));
        engine.configure_vector_kind_for_test("doc").unwrap();

        let src_body = "p65-3 canonical telemetry body";
        let src_hash = sha256_hex(src_body);
        engine
            .actuate(
                ActuationBatchV1::new(
                    "p65-3-seed",
                    vec![
                        ActuationOperationV1::PutCanonicalNode(canonical_parent_node(
                            "p3-src",
                            "p3-sr-1",
                            "p3-sv-1",
                            "src:p65-3",
                            src_body,
                            InitialState::Active,
                        )),
                        ActuationOperationV1::PutDerivedNode(derived_chunk_node(
                            "p3-der-node",
                            "p3-dr-node",
                            "p3-sr-1",
                            "p3-sv-1",
                            "src:p65-3",
                            "p3-src",
                            "p65-3 derived node body",
                            &src_hash,
                            InitialState::Active,
                        )),
                        ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                            logical_id: Some("p3-der-edge".into()),
                            kind: "supports".into(),
                            from: "p3-src".into(),
                            to: "p3-der-node".into(),
                            source_id: SourceId::new("src:p65-3").unwrap(),
                            body: Some("p65-3 derived edge body".into()),
                            t_valid: None,
                            t_invalid: None,
                            confidence: None,
                            extractor_model_id: None,
                            temporal_fallback: None,
                            provenance: WriteProvenanceV1::derived(
                                ArtifactRevisionId::new("p3-dr-edge").unwrap(),
                                SourceVersionId::new("p3-sv-1").unwrap(),
                                SourceRevisionId::new("p3-sr-1").unwrap(),
                                SourceLocator::whole_body(),
                                CanonicalHash::sha256(src_hash).unwrap(),
                            ),
                            properties: None,
                        }),
                        ActuationOperationV1::RegisterSourceDependency(
                            SourceDependencyRegistrationV1::new(
                                "p3-dep-1",
                                "p3-sr-1",
                                "p3-dr-node",
                            )
                            .unwrap(),
                        ),
                    ],
                )
                .unwrap(),
            )
            .unwrap();
        engine.drain(20_000).unwrap();

        // Warm watermark: first status() runs full scan.
        let _ = engine.read_projection_generation_status().unwrap();
        let full_0 = engine.provenance_full_scan_count();
        assert_eq!(full_0, 1);

        // Clean additive commits MUST hit watermark (incremental increments, full unchanged).
        let incr_0 = engine.provenance_incremental_scan_count();
        engine
            .write(&[node_write("doc", "p3-add-1", "clean additive node", "src:p65-3-add", None)])
            .unwrap();
        engine.drain(20_000).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        assert_eq!(
            engine.provenance_full_scan_count(),
            full_0,
            "clean additive commit must NOT trigger full provenance re-scan"
        );
        assert!(
            engine.provenance_incremental_scan_count() > incr_0,
            "clean additive commit must increment provenance_incremental_scan_count"
        );

        // Concurrent contention: writer + projection workers + concurrent status() readers.
        let stop = Arc::new(AtomicBool::new(false));
        let status_reads = Arc::new(AtomicUsize::new(0));
        let mut readers = Vec::new();
        for _ in 0..3 {
            let eng_r = Arc::clone(&engine);
            let stop_r = Arc::clone(&stop);
            let cnt_r = Arc::clone(&status_reads);
            readers.push(thread::spawn(move || {
                while !stop_r.load(Ordering::Relaxed) {
                    let st = eng_r.read_projection_generation_status().expect("concurrent status");
                    assert!(st.observed_boundary > 0);
                    cnt_r.fetch_add(1, Ordering::Relaxed);
                }
            }));
        }
        for i in 0..24usize {
            engine
                .write(&[
                    node_write(
                        "doc",
                        &format!("p3-conc-{i}"),
                        &format!("concurrent node {i}"),
                        "src:p65-3-conc",
                        None,
                    ),
                    edge_write(
                        &format!("p3-ce-{i}"),
                        "p3-src",
                        &format!("p3-conc-{i}"),
                        "rel",
                        None,
                    ),
                ])
                .unwrap();
        }
        engine.drain(30_000).unwrap();
        stop.store(true, Ordering::Relaxed);
        for r in readers {
            r.join().unwrap();
        }
        assert!(status_reads.load(Ordering::Relaxed) > 0);

        // Rolled-back savepoint / commit failure leaves watermark & store healthy.
        engine.force_next_commit_failure_for_test();
        let _ = engine
            .write(&[node_write("doc", "p3-rollback", "must rollback", "src:p65-3-rb", None)])
            .expect_err("forced commit failure");
        let _ = engine.read_projection_generation_status().expect("status after rollback");

        // Destructive ops (`transition` on an edgeless node + `erase_source`) invalidate watermark cleanly.
        engine
            .write(&[node_write(
                "doc",
                "p3-edgeless",
                "edgeless transition target",
                "src:p65-3-edgeless",
                None,
            )])
            .unwrap();
        engine.drain(20_000).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        let full_before_destr = engine.provenance_full_scan_count();
        engine.transition("p3-edgeless", LifecycleState::Deleted, Some("p65-3".into())).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        assert!(
            engine.provenance_full_scan_count() > full_before_destr,
            "destructive transition must invalidate watermark"
        );
        let full_before_erase = engine.provenance_full_scan_count();
        let _ = engine.erase_source("src:p65-3-add").unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        assert!(
            engine.provenance_full_scan_count() > full_before_erase,
            "erase_source must invalidate watermark"
        );

        let eng = Arc::try_unwrap(engine).expect("unique engine handle");
        assert_full_integrity_clean(&eng);
        eng.close().unwrap();
    }

    // Part B: Missing / corrupted `_fathomdb_scope_visibility_watermarks` rows fail closed
    // (either forcing full provenance re-verification or refusing with ProjectionGenerationCorrupt).
    for (label, sql, expect_corrupt_err) in [
        ("missing-watermark-row", "DELETE FROM _fathomdb_scope_visibility_watermarks;", false),
        (
            "mismatched-hex-nonce",
            "UPDATE _fathomdb_scope_visibility_watermarks SET state_nonce = '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef';",
            false,
        ),
        (
            "corrupt-nonhex-state-nonce",
            "UPDATE _fathomdb_scope_visibility_watermarks SET state_nonce = 'zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz';",
            true,
        ),
        (
            "negative-add-generation",
            "PRAGMA ignore_check_constraints = ON; UPDATE _fathomdb_scope_visibility_watermarks SET add_generation = -5;",
            true,
        ),
    ] {
        let wm_path = db_path(&dir, &format!("p65_3_wm_{label}"));
        fs::copy(&path, &wm_path).unwrap();
        let eng = Engine::open_with_choice(&wm_path, EmbedderChoice::None).unwrap().engine;
        let _ = eng.read_projection_generation_status().unwrap();
        let full_before = eng.provenance_full_scan_count();
        {
            let ext = Connection::open(&wm_path).unwrap();
            ext.execute_batch(sql).unwrap();
        }
        let res = eng.read_projection_generation_status();
        if expect_corrupt_err {
            assert!(
                matches!(
                    res,
                    Err(EngineError::ProjectionGeneration(ref e))
                        if e.reason == ProjectionGenerationErrorReason::ProjectionGenerationCorrupt
                ),
                "{label}: corrupt watermark row must fail closed with ProjectionGenerationCorrupt, got {res:?}"
            );
        } else {
            res.unwrap_or_else(|e| panic!("{label}: expected clean full re-verification, got {e:?}"));
            assert!(
                eng.provenance_full_scan_count() > full_before,
                "{label}: missing/mismatched watermark MUST trigger full provenance re-verification"
            );
        }
        eng.close().unwrap();
    }

    // Part C: Trigger-bypassing external raw SQLite tamper on ALL THREE tables:
    // `canonical_nodes`, `canonical_edges`, and `_fathomdb_artifact_revisions`!
    for (label, tamper_sql) in [
        (
            "canonical_nodes",
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM canonical_nodes WHERE logical_id = 'p3-der-node';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        ),
        (
            "canonical_edges",
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM canonical_edges WHERE logical_id = 'p3-der-edge';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        ),
        (
            "_fathomdb_artifact_revisions",
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM _fathomdb_artifact_revisions WHERE revision_id = 'p3-dr-node';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        ),
    ] {
        let t_path = db_path(&dir, &format!("p65_3_tamper_{label}"));
        fs::copy(&path, &t_path).unwrap();
        let eng = Engine::open_with_choice(&t_path, EmbedderChoice::None).unwrap().engine;
        // Prime watermark first so we prove tamper is caught even after watermark warm-up!
        let _ = eng.read_projection_generation_status().unwrap();
        {
            let ext = Connection::open(&t_path).unwrap();
            ext.execute_batch(tamper_sql).unwrap();
        }
        // 1. status() fails closed with ProjectionGenerationCorrupt.
        match eng.read_projection_generation_status() {
            Err(EngineError::ProjectionGeneration(ref e))
                if e.reason == ProjectionGenerationErrorReason::ProjectionGenerationCorrupt => {}
            other => panic!("tamper({label}): status() must fail closed, got {other:?}"),
        }
        // 2. doctor data-plane-integrity catches tamper.
        let dpi = eng
            .check_data_plane_integrity(
                DataPlaneIntegrityRequestV1::new_unbounded(
                    Some(vec![DataPlaneIntegrityCheckV1::DependencyChain]),
                    100,
                )
                .unwrap(),
            )
            .expect("doctor DependencyChain after tamper");
        assert!(
            !dpi.findings.is_empty(),
            "tamper({label}): doctor data-plane-integrity must emit findings"
        );
        // 3. check_integrity(full=true) catches E_CORRUPT_PROVENANCE_INTEGRITY.
        let ci = eng.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
        let Section::Findings(sem) = &ci.semantic else {
            panic!("tamper({label}): check_integrity(full=true) must report findings");
        };
        assert!(
            sem.iter().any(|f| f.code == "E_CORRUPT_PROVENANCE_INTEGRITY"),
            "tamper({label}): expected E_CORRUPT_PROVENANCE_INTEGRITY, got {sem:?}"
        );
        eng.close().unwrap();
    }

    // Part D: Pre- AND post-ANALYZE EQP checks asserting ZERO `SCAN canonical_edges` across ALL
    // 0.8.40 query paths: traversal, execution, graph_arm, projection_worker, erasure, and
    // dependency_closure::vector_arm_requires_fallback (+ incremental provenance IPK seek).
    let eqp_path = db_path(&dir, "p65_3_eqp");
    fs::copy(&path, &eqp_path).unwrap();
    {
        // Add a superseded edge + 25 provenanced dependencies so post-ANALYZE has non-trivial stat1.
        let eng = Engine::open_with_choice(&eqp_path, EmbedderChoice::None).unwrap().engine;
        eng.write(&[edge_write("p3-ce-1", "p3-src", "p3-conc-2", "rel", None)]).unwrap();
        let src_body = "p65-3 canonical telemetry body";
        let src_hash = sha256_hex(src_body);
        let mut ops = Vec::with_capacity(50);
        for i in 0..25usize {
            let dr = format!("p3-eqp-dr-{i:02}");
            ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk_node(
                &format!("p3-eqp-der-{i:02}"),
                &dr,
                "p3-sr-1",
                "p3-sv-1",
                "src:p65-3",
                "p3-src",
                &format!("p65-3 eqp derived node {i}"),
                &src_hash,
                InitialState::Active,
            )));
            ops.push(ActuationOperationV1::RegisterSourceDependency(
                SourceDependencyRegistrationV1::new(format!("p3-eqp-dep-{i:02}"), "p3-sr-1", dr)
                    .unwrap(),
            ));
        }
        eng.actuate(ActuationBatchV1::new("p65-3-eqp-seed", ops).unwrap()).unwrap();
        eng.close().unwrap();
    }

    let vector_arm_fallback_eqp_sql = "\
        EXPLAIN QUERY PLAN \
        SELECT EXISTS(\
          SELECT 1 FROM (\
            SELECT DISTINCT owner.scope AS src_scope, derived_link.source_revision_id AS src_rev \
            FROM _fathomdb_artifact_revisions owner \
            JOIN _fathomdb_source_dependencies dependency \
              ON dependency.scope=owner.scope AND dependency.derived_revision_id=owner.revision_id \
            JOIN _fathomdb_source_links derived_link \
              ON derived_link.scope=owner.scope AND derived_link.artifact_revision_id=owner.revision_id \
            WHERE (owner.scope = '') \
              AND (\
                (owner.artifact_class='node' AND EXISTS(\
                  SELECT 1 FROM canonical_nodes own \
                  WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor \
                    AND own.superseded_at IS NULL AND own.state='active'\
                )) \
                OR \
                (owner.artifact_class='edge' AND EXISTS(\
                  SELECT 1 FROM canonical_edges own \
                  WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor \
                    AND own.superseded_at IS NULL\
                ))\
              )\
          ) src \
          WHERE NOT EXISTS(\
            SELECT 1 FROM _fathomdb_artifact_revisions source_revision \
            JOIN canonical_nodes source_node \
              ON source_node.scope=source_revision.scope \
             AND source_node.write_cursor=source_revision.write_cursor \
            WHERE source_revision.scope=src.src_scope \
              AND source_revision.revision_id=src.src_rev \
              AND source_revision.artifact_class='node' \
              AND source_revision.artifact_role='canonical_source' \
              AND source_revision.completeness='complete' \
              AND source_node.superseded_at IS NULL AND source_node.state='active'\
          )\
        )";

    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            let conn = Connection::open(&eqp_path).unwrap();
            conn.execute_batch("ANALYZE;").unwrap();
        }
        let eng = Engine::open_with_choice(&eqp_path, EmbedderChoice::None).unwrap().engine;

        // 1. graph_expand/traversal.rs
        for dir_mode in
            [TraversalDirection::Outgoing, TraversalDirection::Incoming, TraversalDirection::Both]
        {
            let p = eng.explain_graph_neighbors_for_test("p3-src", 2, dir_mode).unwrap();
            assert!(
                !p.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
                "{phase} traversal({dir_mode:?}) scanned canonical_edges:\n{}",
                p.join("\n")
            );
        }
        let p_bfs = eng.explain_bfs_with_depth_for_test("p3-src", 2, true).unwrap();
        assert!(
            !p_bfs.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
            "{phase} bfs_with_depth scanned canonical_edges:\n{}",
            p_bfs.join("\n")
        );

        // 2. graph_expand/execution.rs (covering-index depth-1 streaming + AsOf)
        for (req_d, arm_d) in [
            (TraversalDirection::Outgoing, TraversalDirection::Outgoing),
            (TraversalDirection::Incoming, TraversalDirection::Incoming),
            (TraversalDirection::Both, TraversalDirection::Outgoing),
            (TraversalDirection::Both, TraversalDirection::Incoming),
        ] {
            let p = eng
                .explain_graph_expand_streaming_d1_for_test(
                    req_d,
                    arm_d,
                    Some("rel"),
                    Some("p3-conc-1"),
                    None,
                )
                .unwrap();
            assert!(
                !p.iter().any(|l| l.contains("SCAN canonical_edges")
                    || l.contains("USE TEMP B-TREE FOR ORDER BY")),
                "{phase} streaming_d1({req_d:?}/{arm_d:?}) regressed:\n{}",
                p.join("\n")
            );
        }
        let p_asof = eng
            .explain_graph_expand_as_of_with_kinds_for_test(
                TraversalDirection::Both,
                &[],
                10,
                false,
            )
            .unwrap();
        assert!(
            !p_asof.iter().any(|l| l.contains("SCAN canonical_edges")),
            "{phase} as_of scanned canonical_edges:\n{}",
            p_asof.join("\n")
        );

        // 3. search/graph_arm.rs (all 4 include_superseded x has_edge_predicates combinations)
        for include_sup in [false, true] {
            for has_pred in [false, true] {
                let p_ga = eng
                    .explain_graph_arm_phase2_options_for_test(&[], include_sup, has_pred)
                    .unwrap();
                assert!(
                    !p_ga.iter().any(|l| l.contains("SCAN canonical_edges")),
                    "{phase} graph_arm(sup={include_sup}, pred={has_pred}) scanned canonical_edges:\n{}",
                    p_ga.join("\n")
                );
            }
        }

        // 4. projection_worker.rs (`pending_edge_projection_probe` seeking `canonical_edges_write_cursor_body_idx`)
        let (cand_p, sched_p) = eng.explain_pending_edge_projection_for_test().unwrap();
        for (lbl, p) in [("candidate_page", cand_p), ("scheduler_scan", sched_p)] {
            let joined = p.join("\n");
            assert!(
                joined.contains("canonical_edges_write_cursor_body_idx"),
                "{phase} {lbl} must seek canonical_edges_write_cursor_body_idx:\n{joined}"
            );
            assert!(
                !p.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN ce")),
                "{phase} {lbl} scanned canonical_edges:\n{joined}"
            );
        }

        // Incremental provenance watermark seek check
        let inc_plans = eng.explain_incremental_provenance_queries_for_test().unwrap();
        for (lbl, lines) in inc_plans {
            assert!(
                lines.iter().any(|l| l.contains("USING INTEGER PRIMARY KEY (rowid>?)")),
                "{phase} incremental provenance {lbl} lost IPK seek:\n{}",
                lines.join("\n")
            );
        }
        eng.close().unwrap();

        // 5. erasure.rs + 6. dependency_closure::vector_arm_requires_fallback
        let conn = Connection::open(&eqp_path).unwrap();
        for (lbl, sql, has_params) in [
            (
                "erasure_touching_edges",
                format!("EXPLAIN QUERY PLAN {ERASURE_TOUCHING_EDGES_SQL}"),
                true,
            ),
            (
                "erasure_touching_cursors",
                format!("EXPLAIN QUERY PLAN {ERASURE_TOUCHING_EDGE_CURSORS_SQL}"),
                true,
            ),
            ("vector_arm_requires_fallback", vector_arm_fallback_eqp_sql.to_string(), false),
        ] {
            let mut stmt = conn.prepare(&sql).unwrap();
            let lines: Vec<String> = if has_params {
                stmt.query_map(rusqlite::params!["", "p3-src"], |r| r.get::<_, String>(3))
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect()
            } else {
                stmt.query_map([], |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect()
            };
            let joined = lines.join("\n");
            assert!(
                !joined.contains("SCAN canonical_edges") && !joined.contains("SCAN own"),
                "{phase} {lbl} scanned canonical_edges/own:\n{joined}"
            );
        }
        for (expected_idx, del_sql) in ERASURE_DELETE_EDGE_ARMS_SQL {
            let eqp = format!("EXPLAIN QUERY PLAN {del_sql}");
            let mut stmt = conn.prepare(&eqp).unwrap();
            let lines: Vec<String> = stmt
                .query_map(rusqlite::params!["", "p3-src"], |r| r.get::<_, String>(3))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            let joined = lines.join("\n");
            assert!(
                joined.contains(expected_idx) && !joined.contains("SCAN canonical_edges"),
                "{phase} erasure delete arm {expected_idx} regressed:\n{joined}"
            );
        }
    }
}

// ============================================================================
// P65-4: ActivateStagedSource Concurrent RO, Cross-Process SIGKILL & 4,097 Boundary
// ============================================================================

#[test]
#[ignore = "spawned cross-process SIGKILL child helper for P65-4(b) compact_offline"]
fn _s65_child_sigkill_compact_offline() {
    if std::env::var_os(ENV_S65_GUARD).is_none() {
        return;
    }
    let db = PathBuf::from(std::env::var_os(ENV_S65_DB).expect("child db env"));
    let ready = PathBuf::from(std::env::var_os(ENV_S65_READY).expect("child ready env"));

    // Run step 1 (compacts 4 sparse chunks), write deterministic readiness marker, then loop
    // compact_offline continuously so parent's SIGKILL hits active mid-compaction execution.
    let first = compact_offline(&db, 4).expect("child first compact_offline step");
    assert!(first.vector_chunks_compacted > 0);
    fs::write(&ready, "READY\n").expect("write ready marker");
    loop {
        let rep = compact_offline(&db, 4).expect("child compact_offline step");
        if rep.vector_chunks_compacted == 0 && rep.pages_reclaimed == 0 {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
#[ignore = "spawned cross-process SIGKILL child helper for P65-4(b) ActivateStagedSource"]
fn _s65_child_sigkill_activate_staged() {
    if std::env::var_os(ENV_S65_GUARD).is_none() {
        return;
    }
    let db = PathBuf::from(std::env::var_os(ENV_S65_DB).expect("child db env"));
    let ready = PathBuf::from(std::env::var_os(ENV_S65_READY).expect("child ready env"));

    let emb: Arc<dyn Embedder> = Arc::new(TopicEmbedder);
    let eng = open_with_emb_and_cfg(&db, emb, EngineConfig::default());
    // Cutover doc-0 first, emit deterministic readiness marker, then rapidly cutover doc-1..doc-7
    // (where doc-7 has 600 chunks so it stays active in flight while SIGKILL lands).
    for idx in 0..8usize {
        let cut = ActivateStagedSourceV1::new(format!("sk-p-{idx}-v2"), format!("sk-rev-{idx}-v2"))
            .unwrap()
            .with_supersede(format!("sk-p-{idx}-v1"), format!("sk-rev-{idx}-v1"))
            .unwrap()
            .with_require_embedded(true);
        let rec = eng
            .actuate(
                ActuationBatchV1::new(
                    format!("sk-cut-{idx}"),
                    vec![ActuationOperationV1::ActivateStagedSource(cut)],
                )
                .unwrap(),
            )
            .expect("child ActivateStagedSource");
        assert_eq!(rec.outcome, ActuationOutcomeV1::CommittedClosurePending);
        if idx == 0 {
            fs::write(&ready, "READY\n").expect("write ready marker");
        }
    }
    // Keep alive briefly if host was extraordinarily fast so SIGKILL always terminates the child.
    thread::sleep(Duration::from_secs(30));
}

#[test]
fn p65_4_activate_staged_concurrent_ro_sigkill_and_4097_boundary() {
    let _guard = SOAK_EXCLUSION_LOCK.read().unwrap_or_else(|p| p.into_inner());
    let dir = TempDir::new().unwrap();

    // (a) Concurrent open_readonly / frozen readers during multi-batch ActivateStagedSource
    // cutover (v1 shrink/grow/replace) and abandoned-staging GC.
    {
        let ro_path = db_path(&dir, "p65_4a_concurrent_ro");
        let emb: Arc<dyn Embedder> = Arc::new(TopicEmbedder);
        let eng = open_with_emb_and_cfg(&ro_path, Arc::clone(&emb), EngineConfig::default());
        configure_parent_and_chunk_projections(&eng);

        // Seed live v1 (40 chunks on topic0).
        stage_parent_and_chunks(
            &eng,
            "p4a-v1",
            "doc-v1",
            "p4a-rev-v1",
            "p4a-ver-v1",
            "src:p4a",
            "p4a parent v1 body",
            40,
            "topic0",
            InitialState::Active,
        );
        eng.drain(30_000).unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let reads_completed = Arc::new(AtomicUsize::new(0));
        let torn_reads = Arc::new(AtomicUsize::new(0));
        let pending_leaks = Arc::new(AtomicUsize::new(0));
        let false_fallbacks = Arc::new(AtomicUsize::new(0));

        let mut reader_handles = Vec::new();
        for _ in 0..3 {
            let p = ro_path.clone();
            let emb_r = Arc::clone(&emb);
            let stop_r = Arc::clone(&stop);
            let reads_r = Arc::clone(&reads_completed);
            let torn_r = Arc::clone(&torn_reads);
            let pend_r = Arc::clone(&pending_leaks);
            let fb_r = Arc::clone(&false_fallbacks);
            reader_handles.push(thread::spawn(move || {
                let ro = Engine::open_readonly_with_embedder_for_test(&p, emb_r)
                    .expect("open_readonly p4a")
                    .engine;
                let collapse = CollapseOptions::new("parent_id").unwrap();
                while !stop_r.load(Ordering::Relaxed) {
                    // 1. Live search across v1/v2/v3 + abandoned staging.
                    let live = ro.search("passage").expect("ro live search");
                    assert!(
                        !live.results.is_empty(),
                        "concurrent RO live search must never return empty during cutover"
                    );
                    if live.soft_fallback.is_some() {
                        fb_r.fetch_add(1, Ordering::Relaxed);
                    }
                    let mut live_revs = BTreeSet::new();
                    for h in &live.results {
                        if h.body.contains("p4a-abandoned") {
                            pend_r.fetch_add(1, Ordering::Relaxed);
                        }
                        for tag in ["p4a-rev-v1", "p4a-rev-v2", "p4a-rev-v3"] {
                            if h.body.contains(tag) {
                                live_revs.insert(tag);
                            }
                        }
                    }
                    if live_revs.len() > 1 {
                        torn_r.fetch_add(1, Ordering::Relaxed);
                    }

                    // 2. Frozen-read context + evidence search (StateDrifted across cutover fails
                    //    closed cleanly as EvidenceUnavailable; never returns torn v1+v2 hits!).
                    let ctx =
                        ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap();
                    let frozen = ro.freeze_read_context(&ctx).expect("freeze ro context");
                    match ro.search_with_evidence(
                        &EvidenceSearchRequestV1::new("passage".to_string(), frozen).with_limit(50),
                    ) {
                        Ok(ev) => {
                            if ev.search_result.soft_fallback.is_some() {
                                fb_r.fetch_add(1, Ordering::Relaxed);
                            }
                            let mut seen_revs = BTreeSet::new();
                            for h in &ev.search_result.results {
                                if h.body.contains("p4a-abandoned") {
                                    pend_r.fetch_add(1, Ordering::Relaxed);
                                }
                                for tag in ["p4a-rev-v1", "p4a-rev-v2", "p4a-rev-v3"] {
                                    if h.body.contains(tag) {
                                        seen_revs.insert(tag);
                                    }
                                }
                            }
                            if seen_revs.len() > 1 {
                                torn_r.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Err(EngineError::Evidence(e))
                            if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable => {}
                        Err(other) => panic!("unexpected ro frozen search error: {other:?}"),
                    }

                    // 3. CollapseOptions search + catalog.
                    let col = search_collapsed(&ro, "qalpha", &collapse, 10);
                    if col.soft_fallback.is_some() {
                        fb_r.fetch_add(1, Ordering::Relaxed);
                    }
                    let mut col_revs = BTreeSet::new();
                    for h in &col.results {
                        if h.body.contains("p4a-abandoned") {
                            pend_r.fetch_add(1, Ordering::Relaxed);
                        }
                        for tag in ["p4a-rev-v1", "p4a-rev-v2", "p4a-rev-v3"] {
                            if h.body.contains(tag) {
                                col_revs.insert(tag);
                            }
                        }
                    }
                    if col_revs.len() > 1 {
                        torn_r.fetch_add(1, Ordering::Relaxed);
                    }
                    let _ = ro.read_catalog().expect("ro read_catalog");
                    reads_r.fetch_add(1, Ordering::Relaxed);
                }
                ro.close().unwrap();
            }));
        }

        // Stage abandoned Pending parent + 30 chunks, drain, then GC via transition(Deleted).
        stage_parent_and_chunks(
            &eng,
            "p4a-abandon",
            "doc-abandoned",
            "p4a-abandoned-rev",
            "p4a-abandoned-ver",
            "src:p4a-abandon",
            "abandoned parent body",
            30,
            "topic3",
            InitialState::Pending,
        );
        eng.drain(20_000).unwrap();
        eng.transition("doc-abandoned", LifecycleState::Deleted, Some("abandoned_gc".into()))
            .unwrap();

        // Cutover 1 (shrink 40 -> 20): stage v2 -> drain -> ActivateStagedSource.
        stage_parent_and_chunks(
            &eng,
            "p4a-v2",
            "doc-v2",
            "p4a-rev-v2",
            "p4a-ver-v2",
            "src:p4a",
            "p4a parent v2 body",
            20,
            "topic1",
            InitialState::Pending,
        );
        eng.drain(20_000).unwrap();
        let cut1 = eng
            .actuate(
                ActuationBatchV1::new(
                    "p4a-cut-1",
                    vec![ActuationOperationV1::ActivateStagedSource(
                        ActivateStagedSourceV1::new("doc-v2", "p4a-rev-v2")
                            .unwrap()
                            .with_supersede("doc-v1", "p4a-rev-v1")
                            .unwrap()
                            .with_require_embedded(true),
                    )],
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(cut1.outcome, ActuationOutcomeV1::CommittedClosurePending);

        // Cutover 2 (grow 20 -> 60): stage v3 -> drain -> ActivateStagedSource.
        stage_parent_and_chunks(
            &eng,
            "p4a-v3",
            "doc-v3",
            "p4a-rev-v3",
            "p4a-ver-v3",
            "src:p4a",
            "p4a parent v3 body",
            60,
            "topic2",
            InitialState::Pending,
        );
        eng.drain(20_000).unwrap();
        let cut2 = eng
            .actuate(
                ActuationBatchV1::new(
                    "p4a-cut-2",
                    vec![ActuationOperationV1::ActivateStagedSource(
                        ActivateStagedSourceV1::new("doc-v3", "p4a-rev-v3")
                            .unwrap()
                            .with_supersede("doc-v2", "p4a-rev-v2")
                            .unwrap()
                            .with_require_embedded(true),
                    )],
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(cut2.outcome, ActuationOutcomeV1::CommittedClosurePending);

        stop.store(true, Ordering::Relaxed);
        for h in reader_handles {
            h.join().unwrap();
        }
        assert!(reads_completed.load(Ordering::Relaxed) > 0, "RO readers must execute queries");
        assert_eq!(torn_reads.load(Ordering::Relaxed), 0, "0 torn v1+v2 reads allowed");
        assert_eq!(pending_leaks.load(Ordering::Relaxed), 0, "0 Pending leakage allowed");
        assert_eq!(false_fallbacks.load(Ordering::Relaxed), 0, "0 false SoftFallback allowed");
        assert_full_integrity_clean(&eng);
        eng.close().unwrap();
        assert_active_head_count_sql_parity(&ro_path);
        assert_dpi_clean(&ro_path);
    }

    // (b.1) Real cross-process SIGKILL mid-compact_offline on high-churn ActiveOnly DB.
    {
        let kill_cmp_path = db_path(&dir, "p65_4b_sigkill_compact");
        let emb: Arc<dyn Embedder> = Arc::new(FastScale384Embedder::new("NO_CANARY"));
        let ao_cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        {
            let eng = open_with_emb_and_cfg(&kill_cmp_path, Arc::clone(&emb), ao_cfg.clone());
            eng.configure_vector_kind_for_test("doc").unwrap();
            eng.close().unwrap();
        }
        {
            let conn = Connection::open(&kill_cmp_path).unwrap();
            conn.execute(
                "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4 WHERE profile = 'default'",
                [],
            )
            .unwrap();
        }
        {
            // Seed 160 chunks x 4 rows = 640 rows (384-d), supersede 3/4 -> 160 sparse chunks!
            let eng = open_with_emb_and_cfg(&kill_cmp_path, Arc::clone(&emb), ao_cfg);
            let seed: Vec<_> = (0..640usize)
                .map(|i| {
                    node_write("doc", &format!("skc-{i}"), &format!("v1 body {i}"), "src:skc", None)
                })
                .collect();
            eng.write(&seed).unwrap();
            eng.drain(30_000).unwrap();
            let upd: Vec<_> = (0..640usize)
                .filter(|i| i % 4 != 0)
                .map(|i| {
                    node_write("doc", &format!("skc-{i}"), &format!("v2 body {i}"), "src:skc", None)
                })
                .collect();
            eng.write(&upd).unwrap();
            eng.drain(30_000).unwrap();
            eng.close().unwrap();
        }

        let ready_file = dir.path().join("sk_compact.ready");
        let stdout_log = dir.path().join("sk_compact.stdout");
        let stderr_log = dir.path().join("sk_compact.stderr");
        let exe = std::env::current_exe().expect("current_exe");
        let exact =
            child_test::child_exact_name(module_path!(), "_s65_child_sigkill_compact_offline");
        let child = Command::new(exe)
            .args(["--exact", "--ignored", &exact, "--nocapture"])
            .env(ENV_S65_GUARD, "1")
            .env(ENV_S65_DB, &kill_cmp_path)
            .env(ENV_S65_READY, &ready_file)
            .stdin(Stdio::null())
            .stdout(child_test::stdio_file(&stdout_log))
            .stderr(child_test::stdio_file(&stderr_log))
            .spawn()
            .expect("spawn compact_offline sigkill child");
        let mut child_guard = ChildGuard::new(child);

        let deadline = Instant::now() + Duration::from_secs(30);
        while !ready_file.exists() {
            assert!(
                Instant::now() < deadline,
                "compact_offline child did not write ready marker\nstderr={}",
                fs::read_to_string(&stderr_log).unwrap_or_default()
            );
            thread::sleep(Duration::from_millis(5));
        }
        // Let step 2+ of compact_offline run mid-flight, then fire real SIGKILL + reap.
        thread::sleep(Duration::from_millis(15));
        child_guard.kill_and_wait();

        // Post-SIGKILL verification: PRAGMA integrity_check == "ok", check_integrity(full),
        // doctor 0 findings, exact SUM(active_head_count), and clean compact_offline retry!
        {
            let conn = Connection::open(&kill_cmp_path).unwrap();
            let ic: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
            assert_eq!(
                ic, "ok",
                "post-SIGKILL compact_offline PRAGMA integrity_check failed: {ic}"
            );
        }
        assert_active_head_count_sql_parity(&kill_cmp_path);
        assert_dpi_clean(&kill_cmp_path);
        {
            let reopened =
                open_with_emb_and_cfg(&kill_cmp_path, Arc::clone(&emb), EngineConfig::default());
            assert_eq!(reopened.vector_retention(), VectorRetentionMode::ActiveOnly);
            assert_full_integrity_clean(&reopened);
            reopened.close().unwrap();
        }
        let _retry =
            compact_offline(&kill_cmp_path, u32::MAX).expect("clean compact_offline retry");
        assert_eq!(assert_active_head_count_sql_parity(&kill_cmp_path), 640);
        assert_dpi_clean(&kill_cmp_path);
    }

    // (b.2) Real cross-process SIGKILL mid-ActivateStagedSource.
    {
        let kill_act_path = db_path(&dir, "p65_4b_sigkill_activate");
        let emb: Arc<dyn Embedder> = Arc::new(TopicEmbedder);
        {
            let eng =
                open_with_emb_and_cfg(&kill_act_path, Arc::clone(&emb), EngineConfig::default());
            configure_parent_and_chunk_projections(&eng);
            for idx in 0..8usize {
                let chunks = if idx == 7 { 600 } else { 40 };
                stage_parent_and_chunks(
                    &eng,
                    &format!("sk-{idx}-v1"),
                    &format!("sk-p-{idx}-v1"),
                    &format!("sk-rev-{idx}-v1"),
                    &format!("sk-ver-{idx}-v1"),
                    &format!("src:sk-{idx}"),
                    &format!("sk parent {idx} v1"),
                    chunks,
                    "topic0",
                    InitialState::Active,
                );
                stage_parent_and_chunks(
                    &eng,
                    &format!("sk-{idx}-v2"),
                    &format!("sk-p-{idx}-v2"),
                    &format!("sk-rev-{idx}-v2"),
                    &format!("sk-ver-{idx}-v2"),
                    &format!("src:sk-{idx}"),
                    &format!("sk parent {idx} v2"),
                    chunks,
                    "topic1",
                    InitialState::Pending,
                );
            }
            eng.drain(45_000).unwrap();
            eng.close().unwrap();
        }

        let ready_file = dir.path().join("sk_activate.ready");
        let stdout_log = dir.path().join("sk_activate.stdout");
        let stderr_log = dir.path().join("sk_activate.stderr");
        let exe = std::env::current_exe().expect("current_exe");
        let exact =
            child_test::child_exact_name(module_path!(), "_s65_child_sigkill_activate_staged");
        let child = Command::new(exe)
            .args(["--exact", "--ignored", &exact, "--nocapture"])
            .env(ENV_S65_GUARD, "1")
            .env(ENV_S65_DB, &kill_act_path)
            .env(ENV_S65_READY, &ready_file)
            .stdin(Stdio::null())
            .stdout(child_test::stdio_file(&stdout_log))
            .stderr(child_test::stdio_file(&stderr_log))
            .spawn()
            .expect("spawn activate_staged sigkill child");
        let mut child_guard = ChildGuard::new(child);

        let deadline = Instant::now() + Duration::from_secs(30);
        while !ready_file.exists() {
            assert!(
                Instant::now() < deadline,
                "activate_staged child did not write ready marker\nstderr={}",
                fs::read_to_string(&stderr_log).unwrap_or_default()
            );
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(10));
        child_guard.kill_and_wait();

        {
            let conn = Connection::open(&kill_act_path).unwrap();
            let ic: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
            assert_eq!(ic, "ok", "post-SIGKILL activate PRAGMA integrity_check failed: {ic}");
        }
        assert_active_head_count_sql_parity(&kill_act_path);
        assert_dpi_clean(&kill_act_path);

        // Reopen, check zero torn cutover per doc, and cleanly retry every remaining Pending doc!
        let reopened = open_with_emb_and_cfg(&kill_act_path, emb, EngineConfig::default());
        assert_full_integrity_clean(&reopened);
        {
            let conn = Connection::open(&kill_act_path).unwrap();
            let mut post_cutover_docs = 0usize;
            for idx in 0..8usize {
                let expected_chunks = if idx == 7 { 600usize } else { 40usize };
                let (v1_state, v1_sup): (String, Option<i64>) = conn
                    .query_row(
                        "SELECT state, superseded_at FROM canonical_nodes WHERE logical_id = ?1",
                        [format!("sk-p-{idx}-v1")],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap();
                let (v2_state, v2_sup): (String, Option<i64>) = conn
                    .query_row(
                        "SELECT state, superseded_at FROM canonical_nodes WHERE logical_id = ?1",
                        [format!("sk-p-{idx}-v2")],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap();
                let mut stmt = conn
                    .prepare(
                        "SELECT state, superseded_at FROM canonical_nodes WHERE logical_id LIKE ?1",
                    )
                    .unwrap();
                let v1_chunks: Vec<(String, Option<i64>)> = stmt
                    .query_map([format!("sk-rev-{idx}-v1-chunk-%")], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect();
                let v2_chunks: Vec<(String, Option<i64>)> = stmt
                    .query_map([format!("sk-rev-{idx}-v2-chunk-%")], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect();
                assert_eq!(v1_chunks.len(), expected_chunks, "doc {idx} v1 chunk count mismatch");
                assert_eq!(v2_chunks.len(), expected_chunks, "doc {idx} v2 chunk count mismatch");

                let is_pre_cutover = v1_state == "active"
                    && v1_sup.is_none()
                    && v1_chunks.iter().all(|(s, sup)| s == "active" && sup.is_none())
                    && v2_state == "pending"
                    && v2_sup.is_none()
                    && v2_chunks.iter().all(|(s, sup)| s == "pending" && sup.is_none());
                let is_post_cutover = v1_state == "active"
                    && v1_sup.is_some()
                    && v1_chunks.iter().all(|(s, sup)| s == "deleted" && sup.is_none())
                    && v2_state == "active"
                    && v2_sup.is_none()
                    && v2_chunks.iter().all(|(s, sup)| s == "active" && sup.is_none());
                assert!(
                    is_pre_cutover || is_post_cutover,
                    "doc {idx} is in a torn/mixed post-SIGKILL cutover state: \
                     v1_parent=({v1_state},{v1_sup:?}), v2_parent=({v2_state},{v2_sup:?}), \
                     v1_chunk_states={:?}, v2_chunk_states={:?}",
                    v1_chunks.iter().collect::<BTreeSet<_>>(),
                    v2_chunks.iter().collect::<BTreeSet<_>>(),
                );
                if is_post_cutover {
                    post_cutover_docs += 1;
                }
            }
            assert!(
                post_cutover_docs >= 1,
                "expected at least doc 0 to be committed post-cutover before SIGKILL"
            );
        }
        for idx in 0..8usize {
            let cut =
                ActivateStagedSourceV1::new(format!("sk-p-{idx}-v2"), format!("sk-rev-{idx}-v2"))
                    .unwrap()
                    .with_supersede(format!("sk-p-{idx}-v1"), format!("sk-rev-{idx}-v1"))
                    .unwrap()
                    .with_require_embedded(true);
            let rec = reopened
                .actuate(
                    ActuationBatchV1::new(
                        format!("sk-cut-{idx}"),
                        vec![ActuationOperationV1::ActivateStagedSource(cut)],
                    )
                    .unwrap(),
                )
                .expect("retry/replay ActivateStagedSource after SIGKILL");
            assert_eq!(rec.outcome, ActuationOutcomeV1::CommittedClosurePending);
        }
        assert_full_integrity_clean(&reopened);
        assert_dpi_clean_on_engine(&reopened);
        reopened.close().unwrap();
        assert_active_head_count_sql_parity(&kill_act_path);
    }

    // (c) Exact 4,097-chunk boundary crossing `ACTIVATE_STAGED_BATCH_CHUNK = 4096`
    // (both activation of 4,097 chunks AND subsequent soft-closure retirement of all 4,097 chunks).
    {
        let scratch = ScaleScratchDir::create("p65-4c-4097");
        let path_4097 = scratch.db_path("boundary_4097");
        let emb: Arc<dyn Embedder> = Arc::new(TopicEmbedder);
        let eng = open_with_emb_and_cfg(&path_4097, emb, EngineConfig::default());
        configure_parent_and_chunk_projections(&eng);

        const EXACT_4097: usize = 4_097;
        stage_parent_and_chunks(
            &eng,
            "b4097-v1",
            "p4097-v1",
            "rev4097-v1",
            "ver4097-v1",
            "src:b4097",
            "parent 4097 v1 body",
            EXACT_4097,
            "topic0",
            InitialState::Pending,
        );
        eng.drain(90_000).unwrap();

        // Activate 4,097 staged chunks (crosses 4,096 json_each split on activation!).
        let act_v1 = eng
            .actuate(
                ActuationBatchV1::new(
                    "cutover-4097-activate",
                    vec![ActuationOperationV1::ActivateStagedSource(
                        ActivateStagedSourceV1::new("p4097-v1", "rev4097-v1")
                            .unwrap()
                            .with_require_embedded(true),
                    )],
                )
                .unwrap(),
            )
            .expect("activate 4,097 chunks");
        assert_eq!(act_v1.outcome, ActuationOutcomeV1::Committed);
        assert!(act_v1.affected_revision_ids.len() <= 2);
        assert_eq!(assert_active_head_count_sql_parity(&path_4097), (EXACT_4097 + 1) as i64);
        assert_dpi_clean_on_engine(&eng);

        // Now stage v2 (16 chunks) and supersede v1 -> crosses 4,096 json_each split on retirement!
        stage_parent_and_chunks(
            &eng,
            "b4097-v2",
            "p4097-v2",
            "rev4097-v2",
            "ver4097-v2",
            "src:b4097",
            "parent 4097 v2 body",
            16,
            "topic1",
            InitialState::Pending,
        );
        eng.drain(30_000).unwrap();
        let act_v2 = eng
            .actuate(
                ActuationBatchV1::new(
                    "cutover-4097-retire",
                    vec![ActuationOperationV1::ActivateStagedSource(
                        ActivateStagedSourceV1::new("p4097-v2", "rev4097-v2")
                            .unwrap()
                            .with_supersede("p4097-v1", "rev4097-v1")
                            .unwrap()
                            .with_require_embedded(true),
                    )],
                )
                .unwrap(),
            )
            .expect("retire 4,097 chunks");
        assert_eq!(act_v2.outcome, ActuationOutcomeV1::CommittedClosurePending);
        assert!(act_v2.affected_revision_ids.len() <= 2);

        // Immediate v2 visibility & zero v1 leakage.
        let r_v2 = eng.search("qbeta").unwrap();
        assert!(r_v2.soft_fallback.is_none());
        assert!(r_v2.results.iter().any(|h| h.body.contains("rev4097-v2")));
        assert!(!r_v2.results.iter().any(|h| h.body.contains("rev4097-v1")));

        assert_full_integrity_clean(&eng);
        assert_dpi_clean_on_engine(&eng);
        eng.close().unwrap();
        assert_eq!(assert_active_head_count_sql_parity(&path_4097), 17);
    }
}

// ============================================================================
// P65-5: ActivateStagedSource deny_unknown_fields, strict u64 reserved cursor,
//        and CollapseOptions TextLedger dedup vs > 16 MiB refusal
// ============================================================================

#[test]
fn p65_5_cross_surface_boundaries_and_text_ledger_dedup() {
    let _guard = SOAK_EXCLUSION_LOCK.read().unwrap_or_else(|p| p.into_inner());

    // 1. ActivateStagedSourceV1 deny_unknown_fields fails closed.
    for bad_json in [
        r#"{"stagedLogicalId":"a","expectedStagedRevisionId":"r1","extraField":true}"#,
        r#"{"stagedLogicalId":"a","expectedStagedRevisionId":"r1","require_embedded":true}"#,
    ] {
        assert!(
            serde_json::from_str::<ActivateStagedSourceV1>(bad_json).is_err(),
            "ActivateStagedSourceV1 must deny unknown fields: {bad_json}"
        );
    }

    // 2. Strict u64 RESERVED_WRITE_CURSOR_KEY fails closed without clobbering sentinel.
    let dir = TempDir::new().unwrap();
    for (tag, bad_val) in [
        ("negative", "-42"),
        ("corrupt_alpha", "00099-bad"),
        ("u64_overflow", "18446744073709551616"),
    ] {
        let p = db_path(&dir, &format!("p65_5_reserved_{tag}"));
        let eng = open_with_emb_and_cfg(&p, Arc::new(TopicEmbedder), EngineConfig::default());
        configure_parent_and_chunk_projections(&eng);
        stage_parent_and_chunks(
            &eng,
            "r5-v1",
            "r5-p1",
            "r5-rev-1",
            "r5-ver-1",
            "src:r5",
            "r5 v1 body",
            1,
            "topic0",
            InitialState::Active,
        );
        stage_parent_and_chunks(
            &eng,
            "r5-v2",
            "r5-p2",
            "r5-rev-2",
            "r5-ver-2",
            "src:r5",
            "r5 v2 body",
            1,
            "topic1",
            InitialState::Pending,
        );
        eng.drain(15_000).unwrap();
        {
            let ext = Connection::open(&p).unwrap();
            ext.execute(
                "INSERT INTO _fathomdb_open_state(key, value) VALUES(?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![fathomdb_schema::RESERVED_WRITE_CURSOR_KEY, bad_val],
            )
            .unwrap();
        }
        let err = eng
            .actuate(
                ActuationBatchV1::new(
                    "r5-cut",
                    vec![ActuationOperationV1::ActivateStagedSource(
                        ActivateStagedSourceV1::new("r5-p2", "r5-rev-2")
                            .unwrap()
                            .with_supersede("r5-p1", "r5-rev-1")
                            .unwrap(),
                    )],
                )
                .unwrap(),
            )
            .expect_err("corrupt RESERVED_WRITE_CURSOR_KEY must fail closed");
        assert!(
            matches!(
                err,
                EngineError::ProjectionGeneration(ref e)
                    if e.reason == ProjectionGenerationErrorReason::ProjectionGenerationCorrupt
            ),
            "{tag}: expected ProjectionGenerationCorrupt, got {err:?}"
        );
        eng.close().unwrap();

        let verify = Connection::open(&p).unwrap();
        let stored: String = verify
            .query_row(
                "SELECT value FROM _fathomdb_open_state WHERE key = ?1",
                [fathomdb_schema::RESERVED_WRITE_CURSOR_KEY],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, bad_val, "{tag}: corrupt sentinel must NOT be overwritten");
    }

    // 3. CollapseOptions TextLedger: 100 hits sharing a 100 KiB parent body with ~4 KiB inline
    // properties admit cleanly via `(ar.scope, sl.source_revision_id)` dedup, whereas a genuinely
    // > 16 MiB payload fails closed with InvalidArgument!
    let dedup_path = db_path(&dir, "p65_5_text_ledger_dedup");
    {
        let eng = Engine::open_with_choice(&dedup_path, EmbedderChoice::None).unwrap().engine;
        eng.configure_projections(
            &[ProjectionSpec {
                name: "parent_id".into(),
                roles: [ProjectionRole::Filterable].into_iter().collect(),
                fts: None,
                vector: None,
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
        let shared_parent = "S".repeat(100 * 1024);
        let shared_hash = sha256_hex(&shared_parent);
        eng.actuate(
            ActuationBatchV1::new(
                "tl-parent",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_parent_node(
                    "tl-p",
                    "tl-p-rev",
                    "tl-p-ver",
                    "src:tl",
                    &shared_parent,
                    InitialState::Active,
                ))],
            )
            .unwrap(),
        )
        .unwrap();

        let pad = "p".repeat(3_900);
        for batch in 0..2usize {
            let mut ops = Vec::with_capacity(100);
            for j in 0..50usize {
                let i = batch * 50 + j;
                let crev = format!("tl-c-rev-{i}");
                let mut props = BTreeMap::new();
                props.insert("parent_id".into(), PropertyValue::String(format!("tl-grp-{i:03}")));
                props.insert("meta_pad".into(), PropertyValue::String(pad.clone()));
                ops.push(ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                    kind: "chunk".into(),
                    body: format!("textledgerdedupneedle chunk {i}"),
                    source_id: SourceId::new("src:tl").unwrap(),
                    logical_id: Some(format!("tl-c-{i}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props),
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new(&crev).unwrap(),
                        SourceVersionId::new("tl-p-ver").unwrap(),
                        SourceRevisionId::new("tl-p-rev").unwrap(),
                        SourceLocator::whole_body(),
                        CanonicalHash::sha256(&shared_hash).unwrap(),
                    ),
                }));
                ops.push(ActuationOperationV1::RegisterSourceDependency(
                    SourceDependencyRegistrationV1::new(format!("tl-dep-{i}"), "tl-p-rev", &crev)
                        .unwrap(),
                ));
            }
            let rec =
                eng.actuate(ActuationBatchV1::new(format!("tl-b{batch}"), ops).unwrap()).unwrap();
            assert_eq!(rec.outcome, ActuationOutcomeV1::Committed);
        }

        let collapse = CollapseOptions::new("parent_id").unwrap();
        let frozen = eng
            .freeze_read_context(
                &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
            )
            .unwrap();
        let mut ev_req = EvidenceSearchRequestV1::new("textledgerdedupneedle".to_string(), frozen)
            .with_limit(100);
        ev_req.collapse = Some(collapse);
        let ev_res =
            eng.search_with_evidence(&ev_req).expect("100-hit shared-parent dedup must admit");
        assert_eq!(ev_res.search_result.results.len(), 100);
        assert_eq!(ev_res.evidence.len(), 100);
        eng.close().unwrap();
    }

    let over_path = db_path(&dir, "p65_5_over_16mib");
    {
        let eng = Engine::open_with_choice(&over_path, EmbedderChoice::None).unwrap().engine;
        eng.configure_projections(
            &[ProjectionSpec {
                name: "parent_id".into(),
                roles: [ProjectionRole::Filterable].into_iter().collect(),
                fts: None,
                vector: None,
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
        let big = "Q".repeat(60 * 1024);
        let writes: Vec<_> = (0..100usize)
            .map(|i| {
                node_write(
                    "chunk",
                    &format!("ov-{i}"),
                    &format!("over16mibneedle {i} {big}"),
                    "src:ov",
                    Some(props_parent(&format!("ov-grp-{i}"))),
                )
            })
            .collect();
        eng.write(&writes).unwrap();
        let collapse = CollapseOptions::new("parent_id").unwrap();
        let err = eng
            .search_reranked_view_with_ce_options(
                "over16mibneedle",
                None,
                0,
                false,
                0.5,
                20,
                false,
                &ReadView::default(),
                100,
                None,
                &GraphArmOptions::default(),
                false,
                &CeSearchOptions::default(),
                Some(&collapse),
            )
            .expect_err("> 16 MiB collapsed payload must refuse");
        assert!(matches!(err, EngineError::InvalidArgument { .. }), "got {err:?}");
        eng.close().unwrap();
    }
}

// ============================================================================
// W65-2 #2 (`AGENT_LONG=1` / `FATHOMDB_SCALE_QUAL=1`):
// 100k-Active / 1M-Superseded 384-d Bin1F32 ActiveOnly Compaction & GDPR Soak
// ============================================================================

#[test]
fn w65_2_100k_active_1m_superseded_384d_active_only_gdpr_soak() {
    if std::env::var_os("AGENT_LONG").is_none() && std::env::var_os("FATHOMDB_SCALE_QUAL").is_none()
    {
        return;
    }
    let _exclusive = SOAK_EXCLUSION_LOCK.write().unwrap_or_else(|p| p.into_inner());

    const ACTIVE_DOCS: usize = 100_000;
    const TARGET_SUPERSEDED: usize = 1_000_000;
    const WRITE_BATCH: usize = 10_000;

    let scratch = ScaleScratchDir::create("w65-2-gdpr-100k-1m");
    let db = scratch.db_path("active_only_100k_1m_384d");

    let canary_vec_marker = "S65_SOAK_GDPR_VEC_CANARY";
    let canary_attr_marker = "S65_SOAK_GDPR_ATTR_9e8d7c6b";
    let canary_vec_bytes = f32_slice_to_le_bytes(&canary_vec_sentinel(384));
    let emb: Arc<dyn Embedder> = Arc::new(FastScale384Embedder::new(canary_vec_marker));
    let ao_cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);

    let t0 = Instant::now();
    let engine = open_with_emb_and_cfg(&db, Arc::clone(&emb), ao_cfg);
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "secret_tag".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "body".into(),
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    source: None,
                    fts: None,
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into()]),
                    }),
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure 384d soak projections");

    // Wave 0: Seed 100,000 active docs (chunk slots 0..199 of every 256-slot chunk carry GDPR
    // vector + attr canaries; slots 200..255 stay pinned as anchors so wave-0 chunks stay sparse!).
    // Drain after every 10k-row batch (matching slice30_high_scale_qualification.rs) to avoid
    // write-lock contention with background 384-d projection commits.
    let mut batch = Vec::with_capacity(WRITE_BATCH);
    for i in 0..ACTIVE_DOCS {
        let is_canary = (i % 256) < 200;
        let (body, tag, src) = if is_canary {
            (
                format!("{canary_vec_marker} {i}"),
                format!("{canary_attr_marker}-{i}"),
                "src:soak:canary",
            )
        } else {
            (format!("a0 {i}"), format!("keep0-{i}"), "src:soak:anchors")
        };
        let props = Some(BTreeMap::from([("secret_tag".into(), PropertyValue::String(tag))]));
        batch.push(node_write("doc", &format!("k{i}"), &body, src, props));
        if batch.len() >= WRITE_BATCH {
            engine.write(&batch).unwrap();
            batch.clear();
            engine.drain(120_000).expect("drain wave 0 10k batch");
        }
    }
    if !batch.is_empty() {
        engine.write(&batch).unwrap();
        batch.clear();
        engine.drain(120_000).expect("drain wave 0 final batch");
    }

    // Pre-retirement POSITIVE CONTROL: 4 MiB overlapping streaming scan finds 384-d vector canary
    // bytes on disk, AND `_fathomdb_vector_chunk_attrs.values_blob` contains UTF-8 attr canary!
    let pre_vec_hits = streaming_count_db_and_wal(&db, &canary_vec_bytes);
    let pre_attr_hits: usize = {
        let conn = Connection::open(&db).unwrap();
        let mut st = conn.prepare("SELECT values_blob FROM _fathomdb_vector_chunk_attrs").unwrap();
        st.query_map([], |r| r.get::<_, Vec<u8>>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .filter(|b| {
                b.windows(canary_attr_marker.len()).any(|w| w == canary_attr_marker.as_bytes())
            })
            .count()
    };
    assert!(
        pre_vec_hits > 0,
        "positive control: 384d canary vector bytes must exist pre-retirement"
    );
    assert!(
        pre_attr_hits > 0,
        "positive control: UTF-8 attr canary bytes must exist in vector chunk attrs"
    );
    eprintln!(
        "[w65-2-gdpr] wave 0 seeded 100k 384-d vectors in {:.2}s (positive control: vec_hits={pre_vec_hits}, attr_chunk_hits={pre_attr_hits})",
        t0.elapsed().as_secs_f64()
    );

    // Wave 1: Supersede all 78,125 canary docs (slots 0..199 of every Wave-0 chunk), retiring
    // every canary vector & attr slot inline under ActiveOnly while leaving all 391 Wave-0 chunks
    // 78% dead sparse (`vector_chunks_compacted >= 391`).
    let active_churn: Vec<usize> = (0..ACTIVE_DOCS).filter(|i| (i % 256) < 200).collect();
    let mut superseded_total: usize = 0;
    {
        let mut w_batch = Vec::with_capacity(WRITE_BATCH);
        for &doc_idx in &active_churn {
            let props = Some(BTreeMap::from([(
                "secret_tag".into(),
                PropertyValue::String(format!("clean-w1-{doc_idx}")),
            )]));
            w_batch.push(node_write(
                "doc",
                &format!("k{doc_idx}"),
                &format!("w1 {doc_idx}"),
                "src:soak:churn",
                props,
            ));
            if w_batch.len() >= WRITE_BATCH {
                engine.write(&w_batch).unwrap();
                w_batch.clear();
                engine.drain(120_000).expect("drain wave 1 10k batch");
            }
        }
        if !w_batch.is_empty() {
            engine.write(&w_batch).unwrap();
            w_batch.clear();
            engine.drain(120_000).expect("drain wave 1 final batch");
        }
        superseded_total += active_churn.len();
    }

    // Complete remaining supersessions up to exact 1,000,000 superseded revisions with the
    // projection scheduler frozen during bulk ingest, alternating bodies `"v0"`/`"v1"` so every
    // revision is a real body-changing supersession (no P3 reuse) while keeping FTS5 compact.
    engine.set_projection_scheduler_frozen_for_test(true);
    let mut rev_seq = 2usize;
    while superseded_total < TARGET_SUPERSEDED {
        let remaining = TARGET_SUPERSEDED - superseded_total;
        let slice_len = remaining.min(active_churn.len());
        let rev_body = if rev_seq.is_multiple_of(2) { "v0" } else { "v1" };
        let mut w_batch = Vec::with_capacity(WRITE_BATCH);
        for &doc_idx in &active_churn[..slice_len] {
            w_batch.push(node_write(
                "doc",
                &format!("k{doc_idx}"),
                rev_body,
                "src:soak:churn",
                None,
            ));
            if w_batch.len() >= WRITE_BATCH {
                engine.write(&w_batch).unwrap();
                w_batch.clear();
            }
        }
        if !w_batch.is_empty() {
            engine.write(&w_batch).unwrap();
            w_batch.clear();
        }
        superseded_total += slice_len;
        rev_seq += 1;
    }
    engine.set_projection_scheduler_frozen_for_test(false);
    engine.drain(600_000).expect("final drain after 1M supersessions");
    assert_eq!(superseded_total, TARGET_SUPERSEDED);

    // Seed and retire a 280k ephemeral 384-d burst (`~450 MiB` of vector pages, sharded at 10k
    // docs/source to respect `erase_source`'s 16,384 target_cursors physical admission cap) right
    // before `compact(u32::MAX)` so SQLite has genuine unrecycled freelist pages alongside the
    // 391 sparse Wave-0 chunks (verifying lifted-cap chunk repack + `>= 30%` page reclamation
    // while retaining exact 100,000 active heads and 1,000,000 superseded revisions).
    const EPHEM_SHARDS: usize = 28;
    const EPHEM_PER_SHARD: usize = 10_000;
    {
        for shard in 0..EPHEM_SHARDS {
            let src = format!("src:soak:ephem:{shard}");
            let e_batch: Vec<PreparedWrite> = (0..EPHEM_PER_SHARD)
                .map(|j| {
                    let id = shard * EPHEM_PER_SHARD + j;
                    node_write("doc", &format!("ephem-{id}"), "ep", &src, None)
                })
                .collect();
            engine.write(&e_batch).unwrap();
            engine.drain(120_000).expect("drain ephem 10k shard");
        }
        let mut total_excised = 0usize;
        for shard in 0..EPHEM_SHARDS {
            let src = format!("src:soak:ephem:{shard}");
            let erased = engine.erase_source(&src).expect("retire ephem 384d shard");
            total_excised += erased.nodes_excised as usize;
        }
        assert_eq!(total_excised, EPHEM_SHARDS * EPHEM_PER_SHARD);
    }
    let sql_superseded_count: usize = {
        let conn = Connection::open(&db).unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM canonical_nodes WHERE superseded_at IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap() as usize
    };
    assert_eq!(
        sql_superseded_count, TARGET_SUPERSEDED,
        "SQL superseded row count must equal exact 1,000,000 target"
    );

    eprintln!(
        "[w65-2-gdpr] seeded 100k active + {sql_superseded_count} superseded (+ 280k retired 384-d burst) in {:.2}s",
        t0.elapsed().as_secs_f64()
    );

    // Measure lifted-cap compact() + VmHWM/VmRSS delta < 512 MiB + >= 30% page reclamation!
    let hwm_before_cmp = vm_hwm_bytes();
    let rss_before_cmp = vm_rss_bytes();
    let t_cmp = Instant::now();
    let cmp = engine.compact(u32::MAX).expect("lifted-cap compact()");
    let cmp_ms = t_cmp.elapsed().as_secs_f64() * 1000.0;
    let hwm_after_cmp = vm_hwm_bytes();
    let rss_after_cmp = vm_rss_bytes();
    let cmp_hwm_delta = hwm_after_cmp.saturating_sub(hwm_before_cmp);
    let cmp_rss_delta = rss_after_cmp.saturating_sub(rss_before_cmp);
    eprintln!(
        "[w65-2-gdpr] compact(u32::MAX): {:.2}ms, chunks_compacted={}, pages {} -> {} (reclaimed={}), VmHWM delta={:.2} MiB, VmRSS delta={:.2} MiB ({:.2} -> {:.2} MiB)",
        cmp_ms,
        cmp.vector_chunks_compacted,
        cmp.page_count_before,
        cmp.page_count_after,
        cmp.pages_reclaimed,
        cmp_hwm_delta as f64 / (1024.0 * 1024.0),
        cmp_rss_delta as f64 / (1024.0 * 1024.0),
        rss_before_cmp as f64 / (1024.0 * 1024.0),
        rss_after_cmp as f64 / (1024.0 * 1024.0),
    );
    assert!(
        cmp.vector_chunks_compacted >= 391,
        "expected vector_chunks_compacted >= 391, got {}",
        cmp.vector_chunks_compacted
    );
    assert!(
        cmp.page_count_after <= cmp.page_count_before * 70 / 100,
        "expected >= 30% page reclamation: before={} after={} ({:.1}%)",
        cmp.page_count_before,
        cmp.page_count_after,
        (cmp.page_count_after as f64 / cmp.page_count_before.max(1) as f64) * 100.0
    );
    assert!(
        cmp_hwm_delta < 512 * 1024 * 1024,
        "compact() VmHWM delta must be < 512 MiB, got {:.2} MiB",
        cmp_hwm_delta as f64 / (1024.0 * 1024.0)
    );
    assert!(
        cmp_rss_delta < 512 * 1024 * 1024,
        "compact() VmRSS delta must be < 512 MiB, got {:.2} MiB",
        cmp_rss_delta as f64 / (1024.0 * 1024.0)
    );

    // Capture active search oracle before closing for export/restore parity check.
    let pre_export_hits = engine.search("a0 200").expect("pre-export active search");
    assert!(!pre_export_hits.results.is_empty());

    // Measure rebuild_projections() with VmHWM/VmRSS delta < 256 MiB.
    let hwm_before_rb = vm_hwm_bytes();
    let rss_before_rb = vm_rss_bytes();
    let t_rb = Instant::now();
    let rb = engine.rebuild_projections().expect("rebuild_projections on 100k/1M");
    let rb_ms = t_rb.elapsed().as_secs_f64() * 1000.0;
    let hwm_after_rb = vm_hwm_bytes();
    let rss_after_rb = vm_rss_bytes();
    let rb_hwm_delta = hwm_after_rb.saturating_sub(hwm_before_rb);
    let rb_rss_delta = rss_after_rb.saturating_sub(rss_before_rb);
    eprintln!(
        "[w65-2-gdpr] rebuild_projections(): {:.2}ms (rows_rebuilt={}), VmHWM delta={:.2} MiB, VmRSS delta={:.2} MiB ({:.2} -> {:.2} MiB)",
        rb_ms,
        rb.rows_rebuilt,
        rb_hwm_delta as f64 / (1024.0 * 1024.0),
        rb_rss_delta as f64 / (1024.0 * 1024.0),
        rss_before_rb as f64 / (1024.0 * 1024.0),
        rss_after_rb as f64 / (1024.0 * 1024.0),
    );
    assert!(
        rb_hwm_delta < 256 * 1024 * 1024,
        "rebuild_projections() VmHWM delta must be < 256 MiB, got {:.2} MiB",
        rb_hwm_delta as f64 / (1024.0 * 1024.0)
    );
    assert!(
        rb_rss_delta < 256 * 1024 * 1024,
        "rebuild_projections() VmRSS delta must be < 256 MiB, got {:.2} MiB",
        rb_rss_delta as f64 / (1024.0 * 1024.0)
    );
    engine.drain(600_000).expect("drain after rebuild_projections");

    assert_full_integrity_clean(&engine);
    assert_dpi_clean_on_engine(&engine);
    engine.close().unwrap();

    // PRAGMA wal_checkpoint(TRUNCATE) + 4 MiB overlapping streaming scan -> 0 raw f32 vector
    // canary bytes anywhere on disk, AND 0 UTF-8 attr canary bytes in `_fathomdb_vector_chunk_attrs`!
    {
        let conn = Connection::open(&db).unwrap();
        let attr_leaks: usize = conn
            .prepare("SELECT values_blob FROM _fathomdb_vector_chunk_attrs")
            .unwrap()
            .query_map([], |r| r.get::<_, Vec<u8>>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .filter(|b| {
                b.windows(canary_attr_marker.len()).any(|w| w == canary_attr_marker.as_bytes())
            })
            .count();
        assert_eq!(
            attr_leaks, 0,
            "post-compact _fathomdb_vector_chunk_attrs leaked UTF-8 attr canary!"
        );
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    }
    let post_vec_hits = streaming_count_db_and_wal(&db, &canary_vec_bytes);
    assert_eq!(post_vec_hits, 0, "post-compact 4 MiB scan found leaked 384-d vector canary bytes!");
    assert_eq!(assert_active_head_count_sql_parity(&db), ACTIVE_DOCS as i64);

    // logical-export/v2 export + restore into fresh DB under /mnt/data/worktrees/.scale-scratch-s65-*
    let export_dir = scratch.join("export_v2");
    let restored_db = scratch.db_path("restored_100k_1m");
    let t_exp = Instant::now();
    export_logical_archive_v2(
        &db,
        &export_dir,
        LogicalExportV2Options { include_vectors: true, include_audit: false },
    )
    .expect("logical-export/v2 on 100k/1M");
    import_logical_archive_v2(
        &export_dir,
        &restored_db,
        LogicalImportV2Options {
            reuse_vectors: true,
            expected_embedder: Some(emb.identity()),
            ..Default::default()
        },
    )
    .expect("logical-import/v2 on 100k/1M");
    eprintln!(
        "[w65-2-gdpr] logical-export/v2 + restore completed in {:.2}s",
        t_exp.elapsed().as_secs_f64()
    );

    let restored = open_with_emb_and_cfg(&restored_db, emb, EngineConfig::default());
    assert_eq!(restored.vector_retention(), VectorRetentionMode::ActiveOnly);
    let post_export_hits = restored.search("a0 200").expect("post-restore active search");
    assert_eq!(
        pre_export_hits.results.iter().map(|h| h.id.value.as_str()).collect::<Vec<_>>(),
        post_export_hits.results.iter().map(|h| h.id.value.as_str()).collect::<Vec<_>>(),
        "restored DB active search parity mismatch"
    );
    assert_full_integrity_clean(&restored);
    assert_dpi_clean_on_engine(&restored);
    restored.close().unwrap();
    assert_eq!(assert_active_head_count_sql_parity(&restored_db), ACTIVE_DOCS as i64);
}

// ============================================================================
// W65-2 #3 (`AGENT_LONG=1` / `FATHOMDB_SCALE_QUAL=1`):
// 1,500-Chunk ActivateStagedSource Cutover + Crash/Rollback + Concurrent RO Soak
// ============================================================================

#[test]
fn w65_2_1500_chunk_activate_staged_cutover_ro_soak() {
    if std::env::var_os("AGENT_LONG").is_none() && std::env::var_os("FATHOMDB_SCALE_QUAL").is_none()
    {
        return;
    }
    let _exclusive = SOAK_EXCLUSION_LOCK.write().unwrap_or_else(|p| p.into_inner());

    #[cfg(target_os = "linux")]
    let fd_before = open_fd_count();
    #[cfg(target_os = "linux")]
    let threads_before = process_thread_count();

    let scratch = ScaleScratchDir::create("w65-2-cutover-1500");
    let db = scratch.db_path("cutover_1500_soak");
    let emb: Arc<dyn Embedder> = Arc::new(TopicEmbedder);

    let t0 = Instant::now();
    let engine = open_with_emb_and_cfg(&db, Arc::clone(&emb), EngineConfig::default());
    configure_parent_and_chunk_projections(&engine);

    // Seed initial live v0 = 1,500 chunks on topic0.
    stage_parent_and_chunks(
        &engine,
        "soak-v0",
        "soak-p-v0",
        "soak-rev-v0",
        "soak-ver-v0",
        "src:soak:v0",
        "soak parent v0 body",
        1_500,
        "topic0",
        InitialState::Active,
    );
    engine.drain(120_000).expect("drain initial 1,500 chunks");
    assert_eq!(assert_active_head_count_sql_parity(&db), 1_501);

    // Spawn concurrent open_readonly reader threads hammering search + CollapseOptions + catalog.
    let stop = Arc::new(AtomicBool::new(false));
    let total_ro_reads = Arc::new(AtomicUsize::new(0));
    let torn_reads = Arc::new(AtomicUsize::new(0));
    let false_fallbacks = Arc::new(AtomicUsize::new(0));

    let mut ro_threads = Vec::new();
    for _ in 0..3 {
        let p = db.clone();
        let emb_r = Arc::clone(&emb);
        let stop_r = Arc::clone(&stop);
        let reads_r = Arc::clone(&total_ro_reads);
        let torn_r = Arc::clone(&torn_reads);
        let fb_r = Arc::clone(&false_fallbacks);
        ro_threads.push(thread::spawn(move || {
            let ro = Engine::open_readonly_with_embedder_for_test(&p, emb_r)
                .expect("open_readonly soak")
                .engine;
            let collapse = CollapseOptions::new("parent_id").unwrap();
            while !stop_r.load(Ordering::Relaxed) {
                let live = ro.search("passage").expect("soak ro live search");
                assert!(
                    !live.results.is_empty(),
                    "soak RO live search must never return empty during cutover"
                );
                if live.soft_fallback.is_some() {
                    fb_r.fetch_add(1, Ordering::Relaxed);
                }
                let mut live_revs = BTreeSet::new();
                for h in &live.results {
                    for tag in [
                        "soak-rev-v0",
                        "soak-rev-v1",
                        "soak-rev-v2",
                        "soak-rev-v3",
                        "soak-rev-v4",
                        "soak-rev-v5",
                    ] {
                        if h.body.contains(tag) {
                            live_revs.insert(tag);
                        }
                    }
                }
                if live_revs.len() > 1 {
                    torn_r.fetch_add(1, Ordering::Relaxed);
                }

                let ctx = ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap();
                let frozen = ro.freeze_read_context(&ctx).expect("freeze soak ro");
                match ro.search_with_evidence(
                    &EvidenceSearchRequestV1::new("passage".to_string(), frozen).with_limit(50),
                ) {
                    Ok(ev) => {
                        if ev.search_result.soft_fallback.is_some() {
                            fb_r.fetch_add(1, Ordering::Relaxed);
                        }
                        let mut seen_revs = BTreeSet::new();
                        for h in &ev.search_result.results {
                            for tag in [
                                "soak-rev-v0",
                                "soak-rev-v1",
                                "soak-rev-v2",
                                "soak-rev-v3",
                                "soak-rev-v4",
                                "soak-rev-v5",
                            ] {
                                if h.body.contains(tag) {
                                    seen_revs.insert(tag);
                                }
                            }
                        }
                        if seen_revs.len() > 1 {
                            torn_r.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(EngineError::Evidence(e))
                        if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable => {}
                    Err(other) => panic!("unexpected soak ro frozen search error: {other:?}"),
                }
                let col = search_collapsed(&ro, "passage", &collapse, 10);
                if col.soft_fallback.is_some() {
                    fb_r.fetch_add(1, Ordering::Relaxed);
                }
                let mut col_revs = BTreeSet::new();
                for h in &col.results {
                    for tag in [
                        "soak-rev-v0",
                        "soak-rev-v1",
                        "soak-rev-v2",
                        "soak-rev-v3",
                        "soak-rev-v4",
                        "soak-rev-v5",
                    ] {
                        if h.body.contains(tag) {
                            col_revs.insert(tag);
                        }
                    }
                }
                if col_revs.len() > 1 {
                    torn_r.fetch_add(1, Ordering::Relaxed);
                }
                let _ = ro.read_catalog().expect("soak ro catalog");
                reads_r.fetch_add(1, Ordering::Relaxed);
            }
            ro.close().unwrap();
        }));
    }

    // 5 shrink/grow cutover cycles: 1,500 -> 800 -> 1,500 -> 1,000 -> 1,500 -> 1,500
    let cycles: [(usize, &str, &str, &str); 5] = [
        (800, "v1", "topic1", "qbeta"),
        (1_500, "v2", "topic2", "qgamma"),
        (1_000, "v3", "topic3", "qdelta"),
        (1_500, "v4", "topic4", "qepsilon"),
        (1_500, "v5", "topic5", "qzeta"),
    ];
    let mut prev_lid = "soak-p-v0".to_string();
    let mut prev_rev = "soak-rev-v0".to_string();
    let mut prev_query = "qalpha";

    for (cycle_idx, (chunk_count, ver_tag, topic_tag, query_tok)) in cycles.iter().enumerate() {
        let next_lid = format!("soak-p-{ver_tag}");
        let next_rev = format!("soak-rev-{ver_tag}");
        let next_ver = format!("soak-ver-{ver_tag}");
        let src_id = format!("src:soak:{ver_tag}");

        stage_parent_and_chunks(
            &engine,
            &format!("soak-{ver_tag}"),
            &next_lid,
            &next_rev,
            &next_ver,
            &src_id,
            &format!("soak parent {ver_tag} body"),
            *chunk_count,
            topic_tag,
            InitialState::Pending,
        );
        engine.drain(120_000).expect("drain staged cycle");

        let cut_batch = ActuationBatchV1::new(
            format!("soak-cutover-{ver_tag}"),
            vec![ActuationOperationV1::ActivateStagedSource(
                ActivateStagedSourceV1::new(&next_lid, &next_rev)
                    .unwrap()
                    .with_supersede(&prev_lid, &prev_rev)
                    .unwrap()
                    .with_require_embedded(true),
            )],
        )
        .unwrap();

        // Inject mid-cutover commit failure on cycle 0 + verify rollback before clean retry!
        if cycle_idx == 0 {
            engine.force_next_commit_failure_for_test();
            let err = engine.actuate(cut_batch.clone()).expect_err("injected commit failure");
            assert!(matches!(err, EngineError::Storage));
            let after_rb = engine.search(prev_query).unwrap();
            assert!(after_rb.results.iter().any(|h| h.body.contains(&prev_rev)));
            assert!(!after_rb.results.iter().any(|h| h.body.contains(&next_rev)));
        }

        let t_cut = Instant::now();
        let rec = engine.actuate(cut_batch).expect("ActivateStagedSource cycle");
        let cut_ms = t_cut.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(rec.outcome, ActuationOutcomeV1::CommittedClosurePending);
        assert_eq!(rec.affected_revision_ids.len(), 2, "parent-only receipt must have len == 2");

        // 0 ms lag: NO drain() needed! Immediate search sees 100% new version & 0 old leakage!
        let r_new = engine.search(query_tok).unwrap();
        assert!(r_new.soft_fallback.is_none());
        assert!(
            r_new.results.iter().any(|h| h.body.contains(&next_rev)),
            "cycle {ver_tag}: immediate post-cutover search missed {next_rev}"
        );
        assert!(
            !r_new.results.iter().any(|h| h.body.contains(&prev_rev)),
            "cycle {ver_tag}: previous version {prev_rev} leaked!"
        );
        let r_old = engine.search(prev_query).unwrap();
        assert!(r_old.soft_fallback.is_none());
        assert!(!r_old.results.iter().any(|h| h.body.contains(&prev_rev)));

        let active_cnt = assert_active_head_count_sql_parity(&db);
        assert_eq!(active_cnt, (*chunk_count + 1) as i64);
        eprintln!(
            "[w65-2-cutover] cycle {} ({} -> {chunk_count} chunks): cutover={:.2}ms, active_heads={active_cnt}",
            cycle_idx + 1,
            prev_rev,
            cut_ms
        );

        prev_lid = next_lid;
        prev_rev = next_rev;
        prev_query = query_tok;
    }

    stop.store(true, Ordering::Relaxed);
    for h in ro_threads {
        h.join().unwrap();
    }

    assert!(total_ro_reads.load(Ordering::Relaxed) > 0, "RO readers must execute queries");
    assert_eq!(torn_reads.load(Ordering::Relaxed), 0, "0 torn reads allowed");
    assert_eq!(false_fallbacks.load(Ordering::Relaxed), 0, "0 false SoftFallback allowed");

    // erase_source redaction on retired v0 source + full doctor & integrity checks.
    let _ = engine.erase_source("src:soak:v0").expect("erase retired v0 source");
    assert_full_integrity_clean(&engine);
    assert_dpi_clean_on_engine(&engine);
    engine.close().unwrap();
    assert_eq!(assert_active_head_count_sql_parity(&db), 1_501);

    eprintln!(
        "[w65-2-cutover] completed 5 cycles + rollback + erase_source in {:.2}s (ro_reads={}, torn=0)",
        t0.elapsed().as_secs_f64(),
        total_ro_reads.load(Ordering::Relaxed)
    );

    #[cfg(target_os = "linux")]
    {
        let settle_deadline = Instant::now() + Duration::from_secs(2);
        let mut threads_after = process_thread_count();
        while threads_after > threads_before && Instant::now() < settle_deadline {
            thread::sleep(Duration::from_millis(10));
            threads_after = process_thread_count();
        }
        let fd_after = open_fd_count();
        eprintln!(
            "[w65-2-cutover] Linux resource check: fd {fd_before} -> {fd_after}, threads {threads_before} -> {threads_after}"
        );
        assert!(
            fd_after <= fd_before + 2,
            "FD leak detected after close(): before={fd_before}, after={fd_after}"
        );
        assert!(
            threads_after <= threads_before,
            "persistent thread leak detected after close(): before={threads_before}, after={threads_after}"
        );
    }
}
