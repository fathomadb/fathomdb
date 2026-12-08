//! Narrow TC-5 benchmark-only vector-stage interface.
//!
//! It is feature-gated because it deliberately exposes an internal row-key
//! result to the companion executable, which hashes it before producing any
//! external result artifact. It does not call the ordinary search pipeline.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rusqlite::OptionalExtension;
use rusqlite::{params, Connection, TransactionBehavior};
use sha2::{Digest, Sha256};

/// Immutable subset selection derived from the qualified benchmark manifest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VectorStageScope {
    kind: String,
    exclude_logical_id: Option<String>,
    selection_digest: String,
}

impl VectorStageScope {
    /// Constructs the only currently supported manifest-derived selection.
    #[must_use]
    pub fn kind(kind: impl Into<String>) -> Self {
        let kind = kind.into();
        let selection_digest = digest_text(&format!("kind:{kind}"));
        Self { kind, exclude_logical_id: None, selection_digest }
    }

    /// Constructs a kind selection that omits one manifest-pinned query source.
    #[must_use]
    pub fn kind_excluding_logical_id(
        kind: impl Into<String>,
        exclude_logical_id: impl Into<String>,
    ) -> Self {
        let kind = kind.into();
        let exclude_logical_id = exclude_logical_id.into();
        let selection_digest =
            digest_text(&format!("kind:{kind}\nexclude_logical_id:{exclude_logical_id}"));
        Self { kind, exclude_logical_id: Some(exclude_logical_id), selection_digest }
    }

    /// Canonical digest of the fixed selection, safe to attest externally.
    #[must_use]
    pub fn selection_digest(&self) -> &str {
        &self.selection_digest
    }
}

/// Immutable request carried only to the dedicated reader-worker route.
#[derive(Clone, Debug)]
pub struct VectorStageRequest {
    /// Query vector created once by the benchmark-selected embedder.
    pub query_vector: Vec<f32>,
    /// Manifest-allowed bit-KNN candidate count.
    pub candidate_k: usize,
    /// Manifest-allowed exact-f32 result count.
    pub top_k: usize,
    /// Manifest-derived immutable selection.
    pub scope: VectorStageScope,
    /// Manifest-pinned number of vectors in that selection.
    pub expected_vector_rows: usize,
    /// Per-request observer proving the dedicated reader-worker route was used.
    pub route_observer: RouteObserver,
}

/// Stable rejection reasons for benchmark execution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VectorStageError {
    /// The manifest-derived request is internally inconsistent.
    InvalidRequest,
    /// The immutable selected population did not match its manifest pin.
    SelectionDrift { expected: usize, observed: usize },
    /// The reader worker was unavailable.
    Closing,
    /// SQLite could not execute a direct vector-stage statement.
    Storage,
    /// Candidate or top-k cardinality was incomplete.
    IncompleteResults,
    /// The request-scoped observer did not observe exactly the direct route.
    ProhibitedRoute,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ObservedRoute {
    VectorStage,
    Search,
    Fts,
    Fusion,
    Graph,
    #[cfg_attr(not(feature = "default-reranker"), allow(dead_code))]
    CrossEncoder,
}

thread_local! {
    static ACTIVE_ROUTE_TRAPS: RefCell<Option<RouteObserver>> = const { RefCell::new(None) };
}

/// Request-scoped, trap-backed route observer for the TC-5 direct path.
#[derive(Clone, Debug, Default)]
pub struct RouteObserver {
    observed: Arc<Mutex<Vec<ObservedRoute>>>,
}

impl RouteObserver {
    /// Creates an empty observer for one vector-stage request.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn observe_vector_stage(&self) -> Result<(), VectorStageError> {
        self.observe(ObservedRoute::VectorStage)
    }

    fn observe(&self, route: ObservedRoute) -> Result<(), VectorStageError> {
        self.observed.lock().map_err(|_| VectorStageError::ProhibitedRoute)?.push(route);
        Ok(())
    }

    /// Activates the process-local forbidden-route traps for this reader request.
    fn activate_for_request(&self) -> Result<RouteTrapGuard, VectorStageError> {
        ACTIVE_ROUTE_TRAPS.with(|active| {
            let mut active = active.borrow_mut();
            if active.is_some() {
                return Err(VectorStageError::ProhibitedRoute);
            }
            *active = Some(self.clone());
            Ok(RouteTrapGuard)
        })
    }

    fn attestation(&self) -> Result<RouteAttestation, VectorStageError> {
        let observed = self.observed.lock().map_err(|_| VectorStageError::ProhibitedRoute)?;
        let mut routes = RouteAttestation::default();
        for route in observed.iter().copied() {
            match route {
                ObservedRoute::VectorStage => routes.vector_stage += 1,
                ObservedRoute::Search => routes.search += 1,
                ObservedRoute::Fts => routes.fts += 1,
                ObservedRoute::Fusion => routes.fusion += 1,
                ObservedRoute::Graph => routes.graph += 1,
                ObservedRoute::CrossEncoder => routes.cross_encoder += 1,
            }
        }
        if routes.vector_stage != 1
            || routes.search != 0
            || routes.fts != 0
            || routes.fusion != 0
            || routes.graph != 0
            || routes.cross_encoder != 0
        {
            return Err(VectorStageError::ProhibitedRoute);
        }
        Ok(routes)
    }
}

struct RouteTrapGuard;

impl Drop for RouteTrapGuard {
    fn drop(&mut self) {
        ACTIVE_ROUTE_TRAPS.with(|active| *active.borrow_mut() = None);
    }
}

fn record_forbidden_route(route: ObservedRoute) {
    ACTIVE_ROUTE_TRAPS.with(|active| {
        if let Some(observer) = active.borrow().as_ref() {
            let _ = observer.observe(route);
        }
    });
}

/// Records the actual ordinary-search seam if a TC-5 request is active.
pub(crate) fn record_search_route() {
    record_forbidden_route(ObservedRoute::Search);
}

/// Records the actual FTS seam if a TC-5 request is active.
pub(crate) fn record_fts_route() {
    record_forbidden_route(ObservedRoute::Fts);
}

/// Records the actual fusion seam if a TC-5 request is active.
pub(crate) fn record_fusion_route() {
    record_forbidden_route(ObservedRoute::Fusion);
}

/// Records the actual graph seam if a TC-5 request is active.
pub(crate) fn record_graph_route() {
    record_forbidden_route(ObservedRoute::Graph);
}

/// Records the actual cross-encoder seam if a TC-5 request is active.
#[cfg_attr(not(feature = "default-reranker"), allow(dead_code))]
pub(crate) fn record_cross_encoder_route() {
    record_forbidden_route(ObservedRoute::CrossEncoder);
}

/// Route counters make the direct-path boundary inspectable in tests.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RouteAttestation {
    /// Direct vector-stage worker route was entered exactly once.
    pub vector_stage: u8,
    /// Ordinary hybrid search is structurally unreachable from this request.
    pub search: u8,
    /// FTS is structurally unreachable from this request.
    pub fts: u8,
    /// Fusion is structurally unreachable from this request.
    pub fusion: u8,
    /// Graph expansion is structurally unreachable from this request.
    pub graph: u8,
    /// Cross-encoder reranking is structurally unreachable from this request.
    pub cross_encoder: u8,
}

impl RouteAttestation {
    /// Identifies the request-scoped trap-backed observer that produced this evidence.
    #[must_use]
    pub fn observation_source(&self) -> &'static str {
        "request_scoped_trap"
    }
}

/// Materialized, internal vector-stage data for the benchmark executable.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorStageResult {
    /// Bit-KNN candidate row keys, in bit-distance then row-key order.
    pub candidates: Vec<u64>,
    /// Exact-f32 rerank row keys, in f32-distance then row-key order.
    pub rerank: Vec<u64>,
    /// Exact-f32 full-selection truth row keys in the same deterministic order.
    pub ground_truth: Vec<u64>,
    /// Candidate count before top-k truncation.
    pub candidate_count: usize,
    /// Number of vectors in the immutable selection snapshot.
    pub selected_vector_rows: usize,
    /// Safe selection identity to carry into the result envelope.
    pub selection_digest: String,
    /// Candidate bit-KNN duration only.
    pub candidate_elapsed_ns: u128,
    /// Exact-f32 candidate rerank duration only.
    pub rerank_elapsed_ns: u128,
    /// Full-selection exact-f32 truth duration only.
    pub ground_truth_elapsed_ns: u128,
    /// Candidate SQL execution authority.
    pub candidate_execution: &'static str,
    /// Rerank SQL execution authority.
    pub rerank_execution: &'static str,
    /// Direct-path observer evidence.
    pub routes: RouteAttestation,
}

pub(crate) fn read_vector_stage_in_tx(
    reader: &mut Connection,
    request: VectorStageRequest,
) -> Result<VectorStageResult, VectorStageError> {
    if request.query_vector.is_empty()
        || request.top_k == 0
        || request.candidate_k < request.top_k
        || request.candidate_k > request.expected_vector_rows
        || request.scope.exclude_logical_id.as_deref() == Some("")
    {
        return Err(VectorStageError::InvalidRequest);
    }
    let _route_traps = request.route_observer.activate_for_request()?;
    request.route_observer.observe_vector_stage()?;
    let tx = reader
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(|_| VectorStageError::Storage)?;
    let excluded_row: Option<i64> = match request.scope.exclude_logical_id.as_deref() {
        Some(logical_id) => tx
            .query_row(
                "SELECT write_cursor FROM canonical_nodes \
                 WHERE kind = ?1 AND logical_id = ?2 AND superseded_at IS NULL",
                params![request.scope.kind, logical_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| VectorStageError::Storage)?,
        None => None,
    };
    let observed: usize = tx
        .query_row(
            "SELECT COUNT(*) FROM _fathomdb_vector_row_loc l \
             JOIN _fathomdb_vector_chunks ch ON ch.chunk_id = l.chunk_id \
             WHERE ch.kind = ?1 AND (?2 IS NULL OR l.rowid != ?2)",
            params![request.scope.kind, excluded_row],
            |row| row.get(0),
        )
        .map_err(|_| VectorStageError::Storage)?;
    if observed != request.expected_vector_rows {
        return Err(VectorStageError::SelectionDrift {
            expected: request.expected_vector_rows,
            observed,
        });
    }

    let dim = request.query_vector.len();
    let bin_bytes = dim.div_ceil(8);
    let mean_blob: Option<Vec<u8>> = tx
        .query_row(
            "SELECT mean_vec FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| VectorStageError::Storage)?
        .flatten();
    let mean_vec: Option<Vec<f32>> = match mean_blob {
        Some(blob) if blob.len() == dim * 4 => Some(
            blob.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
        ),
        Some(_) => return Err(VectorStageError::Storage),
        None => None,
    };
    let mut query_bin = vec![0u8; bin_bytes];
    match mean_vec.as_deref() {
        Some(m) => fathomdb_vector_simd::quantize_binary_centered_f32(
            &request.query_vector,
            m,
            &mut query_bin,
        ),
        None => fathomdb_vector_simd::quantize_binary_f32(&request.query_vector, &mut query_bin),
    }

    let candidate_started = Instant::now();
    let mut scored_bits: Vec<(u32, u64)> = Vec::new();
    {
        let mut chunk_stmt = tx
            .prepare(
                "SELECT row_count, rowids_blob, bin_blob, active_mask \
                 FROM _fathomdb_vector_chunks \
                 WHERE kind = ?1 AND live_count > 0",
            )
            .map_err(|_| VectorStageError::Storage)?;
        let mut rows =
            chunk_stmt.query(params![request.scope.kind]).map_err(|_| VectorStageError::Storage)?;
        while let Some(row) = rows.next().map_err(|_| VectorStageError::Storage)? {
            let row_count =
                usize::try_from(row.get::<_, i64>(0).map_err(|_| VectorStageError::Storage)?)
                    .map_err(|_| VectorStageError::Storage)?;
            let rowids_blob: Vec<u8> = row.get(1).map_err(|_| VectorStageError::Storage)?;
            let bin_blob: Vec<u8> = row.get(2).map_err(|_| VectorStageError::Storage)?;
            let active_mask: Vec<u8> = row.get(3).map_err(|_| VectorStageError::Storage)?;
            if rowids_blob.len() < row_count * 8 || bin_blob.len() < row_count * bin_bytes {
                return Err(VectorStageError::Storage);
            }
            for slot in 0..row_count {
                if active_mask.get(slot >> 3).copied().unwrap_or(0) & (1u8 << (slot & 7)) == 0 {
                    continue;
                }
                let rid = i64::from_le_bytes(
                    rowids_blob[slot * 8..(slot + 1) * 8]
                        .try_into()
                        .map_err(|_| VectorStageError::Storage)?,
                );
                if excluded_row == Some(rid) {
                    continue;
                }
                let code = &bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes];
                let dist = fathomdb_vector_simd::hamming_distance(&query_bin, code);
                scored_bits.push((dist, rid as u64));
            }
        }
    }
    scored_bits.sort_unstable();
    let candidates: Vec<u64> =
        scored_bits.into_iter().take(request.candidate_k).map(|(_, id)| id).collect();
    let candidate_elapsed_ns = candidate_started.elapsed().as_nanos();
    if candidates.len() != request.candidate_k {
        return Err(VectorStageError::IncompleteResults);
    }

    let rerank_started = Instant::now();
    let list = candidates.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    let rerank_sql =
        format!("SELECT rowid, embedding FROM _fathomdb_vector_f32 WHERE rowid IN ({list})");
    let mut rerank_scored: Vec<(f32, u64)> = {
        let mut stmt = tx.prepare(&rerank_sql).map_err(|_| VectorStageError::Storage)?;
        let mut rows = stmt.query([]).map_err(|_| VectorStageError::Storage)?;
        let mut out = Vec::with_capacity(candidates.len());
        while let Some(row) = rows.next().map_err(|_| VectorStageError::Storage)? {
            let id = row.get::<_, i64>(0).map_err(|_| VectorStageError::Storage)? as u64;
            let blob: Vec<u8> = row.get(1).map_err(|_| VectorStageError::Storage)?;
            if blob.len() != dim * 4 {
                return Err(VectorStageError::Storage);
            }
            let d = fathomdb_vector_simd::l2_distance_f32_le_bytes(&blob, &request.query_vector);
            out.push((d, id));
        }
        out
    };
    rerank_scored.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let rerank: Vec<u64> =
        rerank_scored.into_iter().take(request.top_k).map(|(_, id)| id).collect();
    let rerank_elapsed_ns = rerank_started.elapsed().as_nanos();
    if rerank.len() != request.top_k {
        return Err(VectorStageError::IncompleteResults);
    }

    let truth_started = Instant::now();
    let mut truth_scored: Vec<(f32, u64)> = {
        let mut stmt = tx
            .prepare(
                "SELECT f.rowid, f.embedding \
                 FROM _fathomdb_vector_row_loc l \
                 JOIN _fathomdb_vector_chunks ch ON ch.chunk_id = l.chunk_id \
                 JOIN _fathomdb_vector_f32 f ON f.rowid = l.rowid \
                 WHERE ch.kind = ?1 AND (?2 IS NULL OR l.rowid != ?2)",
            )
            .map_err(|_| VectorStageError::Storage)?;
        let mut rows = stmt
            .query(params![request.scope.kind, excluded_row])
            .map_err(|_| VectorStageError::Storage)?;
        let mut out = Vec::with_capacity(observed);
        while let Some(row) = rows.next().map_err(|_| VectorStageError::Storage)? {
            let id = row.get::<_, i64>(0).map_err(|_| VectorStageError::Storage)? as u64;
            let blob: Vec<u8> = row.get(1).map_err(|_| VectorStageError::Storage)?;
            if blob.len() != dim * 4 {
                return Err(VectorStageError::Storage);
            }
            let d = fathomdb_vector_simd::l2_distance_f32_le_bytes(&blob, &request.query_vector);
            out.push((d, id));
        }
        out
    };
    truth_scored.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let ground_truth: Vec<u64> =
        truth_scored.into_iter().take(request.top_k).map(|(_, id)| id).collect();
    let ground_truth_elapsed_ns = truth_started.elapsed().as_nanos();
    if ground_truth.len() != request.top_k {
        return Err(VectorStageError::IncompleteResults);
    }
    tx.commit().map_err(|_| VectorStageError::Storage)?;
    Ok(VectorStageResult {
        candidate_count: candidates.len(),
        candidates,
        rerank,
        ground_truth,
        selected_vector_rows: observed,
        selection_digest: request.scope.selection_digest,
        candidate_elapsed_ns,
        rerank_elapsed_ns,
        ground_truth_elapsed_ns,
        candidate_execution: "cpu/fathomdb-vector-simd",
        rerank_execution: "cpu/fathomdb-vector-simd",
        routes: request.route_observer.attestation()?,
    })
}

fn digest_text(text: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(text.as_bytes());
    digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod route_trap_tests {
    use super::*;

    #[test]
    fn every_forbidden_route_trap_invalidates_a_tc5_attestation() {
        let traps = [
            record_search_route,
            record_fts_route,
            record_fusion_route,
            record_graph_route,
            record_cross_encoder_route,
        ];
        for trap in traps {
            let observer = RouteObserver::new();
            let _request = observer.activate_for_request().unwrap();
            observer.observe_vector_stage().unwrap();
            trap();
            assert_eq!(observer.attestation(), Err(VectorStageError::ProhibitedRoute));
        }
    }
}
