use crate::erasure_maintenance::{MaintenanceError, PhysicalErasurePolicy};
use crate::status::EngineStatus;
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicU64;
use std::time::Duration;

/// Number of fixed power-of-2 microsecond buckets in [`LatencyHistogram`] and
/// [`HistogramSnapshot`] (`ADR-0.8.39 #110`).
pub const LATENCY_HISTOGRAM_BUCKETS: usize = 24;

/// Branchless mapping from duration in microseconds to bucket index `0..=23`:
///
/// - Bucket `0`: `[0, 32) µs`
/// - Bucket `i` (`1..=22`): `[32 << (i - 1), 32 << i) µs`
/// - Bucket `23`: `>= 134_217_728 µs` (`>= 134.2 s`) overflow catch-all
#[inline]
pub(crate) fn bucket_index_us(us: u64) -> usize {
    if us < 32 {
        0
    } else {
        (64 - (us >> 5).leading_zeros() as usize).min(LATENCY_HISTOGRAM_BUCKETS - 1)
    }
}

/// Lock-free fixed 24-bucket power-of-2 microsecond latency histogram (`216 B`
/// total: `192 B` for 24 buckets + `24 B` for `count`/`sum_us`/`max_us`).
#[derive(Debug)]
pub(crate) struct LatencyHistogram {
    buckets: [AtomicU64; LATENCY_HISTOGRAM_BUCKETS],
    count: AtomicU64,
    sum_us: AtomicU64,
    max_us: AtomicU64,
}

const _: () = assert!(std::mem::size_of::<LatencyHistogram>() == 216);

impl LatencyHistogram {
    pub(crate) fn new() -> Self {
        Self {
            buckets: std::array::from_fn(|_| AtomicU64::new(0)),
            count: AtomicU64::new(0),
            sum_us: AtomicU64::new(0),
            max_us: AtomicU64::new(0),
        }
    }

    #[inline]
    pub(crate) fn record_us(&self, us: u64) {
        let idx = bucket_index_us(us);
        self.buckets[idx].fetch_add(1, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
        self.sum_us.fetch_add(us, Ordering::Relaxed);
        self.max_us.fetch_max(us, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn record_duration(&self, duration: Duration) {
        let us = u64::try_from(duration.as_micros()).unwrap_or(u64::MAX);
        self.record_us(us);
    }

    pub(crate) fn snapshot(&self) -> HistogramSnapshot {
        let buckets = std::array::from_fn(|idx| self.buckets[idx].load(Ordering::Relaxed));
        HistogramSnapshot {
            count: self.count.load(Ordering::Relaxed),
            sum_us: self.sum_us.load(Ordering::Relaxed),
            max_us: self.max_us.load(Ordering::Relaxed),
            buckets,
        }
    }
}

/// Pull snapshot of a fixed 24-bucket power-of-2 microsecond latency histogram
/// (`ADR-0.8.39 #110`).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct HistogramSnapshot {
    pub count: u64,
    pub sum_us: u64,
    pub max_us: u64,
    pub buckets: [u64; LATENCY_HISTOGRAM_BUCKETS],
}

impl HistogramSnapshot {
    /// Return the exclusive upper bound in microseconds (`upper` of `[start, upper)`)
    /// of the bucket containing quantile `p` (`0.0..=1.0`), or `None` when empty or
    /// `p` is out of range. For the overflow bucket (`23`), returns
    /// `max_us.max(134_217_728)`.
    #[must_use]
    pub fn percentile_upper_us(&self, p: f64) -> Option<u64> {
        if self.count == 0 || !p.is_finite() || !(0.0..=1.0).contains(&p) {
            return None;
        }
        let target = if p <= 0.0 {
            1
        } else {
            ((p * (self.count as f64)).ceil() as u64).clamp(1, self.count)
        };
        let mut cumulative: u64 = 0;
        for (idx, &bucket_count) in self.buckets.iter().enumerate() {
            cumulative = cumulative.saturating_add(bucket_count);
            if cumulative >= target {
                return Some(if idx == LATENCY_HISTOGRAM_BUCKETS - 1 {
                    self.max_us.max(32u64 << (LATENCY_HISTOGRAM_BUCKETS - 2))
                } else {
                    32u64 << idx
                });
            }
        }
        Some(self.max_us)
    }
}

/// Active runtime device for an embedded ML model (`mean`, `cls`, or `reranker`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelDeviceState {
    #[default]
    Unloaded,
    Cpu,
    Cuda(u32),
}

impl ModelDeviceState {
    /// Stable lowercase device label (`"unloaded"`, `"cpu"`, or `"cuda:N"`).
    #[must_use]
    pub fn as_label(self) -> String {
        match self {
            Self::Unloaded => "unloaded".to_owned(),
            Self::Cpu => "cpu".to_owned(),
            Self::Cuda(ordinal) => format!("cuda:{ordinal}"),
        }
    }

    pub(crate) fn is_loaded(self) -> bool {
        self != Self::Unloaded
    }

    pub(crate) fn from_embedder_resolution(
        resolution: Option<&fathomdb_embedder::DeviceResolution>,
        has_runtime_embedder: bool,
    ) -> Self {
        if let Some(res) = resolution {
            match &res.effective_device {
                fathomdb_embedder::EffectiveEmbedDevice::Cuda(info) => {
                    Self::Cuda(u32::try_from(info.ordinal).unwrap_or(u32::MAX))
                }
                fathomdb_embedder::EffectiveEmbedDevice::Cpu => Self::Cpu,
            }
        } else if has_runtime_embedder {
            Self::Cpu
        } else {
            Self::Unloaded
        }
    }
}

impl From<fathomdb_embedder::ModuleModelDevice> for ModelDeviceState {
    fn from(device: fathomdb_embedder::ModuleModelDevice) -> Self {
        match device {
            fathomdb_embedder::ModuleModelDevice::Unloaded => Self::Unloaded,
            fathomdb_embedder::ModuleModelDevice::Cpu => Self::Cpu,
            fathomdb_embedder::ModuleModelDevice::Cuda(ordinal) => Self::Cuda(ordinal),
        }
    }
}

/// Pull-first operational metrics snapshot returned by [`Engine::metrics_snapshot`]
/// (`ADR-0.8.39 #110`).
///
/// Composes SQLite-lock-free [`EngineStatus`] with lock-free atomic counters,
/// fixed 24-bucket microsecond histograms, on-demand RO SQLite storage/projection/
/// erasure gauges (redacted to `None` with `storage_gauges_available == false`
/// for scoped callers per `D01` nondisclosure), and cached model/GPU/`tegra-pool`
/// gauges without invoking CUDA driver APIs or perturbing counters (`AC-004c`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MetricsSnapshot {
    pub status: EngineStatus,
    pub counters: CounterSnapshot,
    pub degradations_by_reason: BTreeMap<String, u64>,
    pub soft_fallback_count: u64,
    pub rerank_fallback_count: u64,
    pub frozen_read_state_drifted_count: u64,
    pub projection_lag_rows: Option<u64>,
    pub projection_queue_depth: u64,
    pub projection_commit_failures: u64,
    pub embed_dispatch_queue_depth: u64,
    pub embed_dispatch_active: u64,
    pub overloaded_rejections: u64,
    pub storage_gauges_available: bool,
    pub db_bytes: Option<u64>,
    pub page_count: Option<u64>,
    pub freelist_count: Option<u64>,
    pub page_size: Option<u64>,
    pub fragmentation_ratio: Option<f64>,
    pub wal_checkpoint_busy_count: u64,
    pub incremental_vacuum_pages_reclaimed: u64,
    pub reader_pool_busy_count: u64,
    pub dropped_events: u64,
    pub write_commit: HistogramSnapshot,
    pub writer_lock_wait: HistogramSnapshot,
    pub embed_dispatch_wait: HistogramSnapshot,
    pub reader_pool_wait: HistogramSnapshot,
    pub mean_device: ModelDeviceState,
    pub cls_device: ModelDeviceState,
    pub reranker_device: ModelDeviceState,
    pub models_loaded_bitmap: u8,
    pub release_models_calls: u64,
    pub release_models_busy_rejections: u64,
    pub tegra_pool_used_bytes: Option<u64>,
    pub tegra_pool_reserved_bytes: Option<u64>,
    pub cuda_pool_exhausted_count: u64,
    pub cuda_context_lost_count: u64,
    pub owed_physical_erasures_count: Option<u64>,
    pub erasure_incomplete_by_stage: BTreeMap<String, u64>,
    pub actuation_idempotent_replay_count: u64,
}

/// REQ-006a / AC-007a default slow-statement threshold. Mutated at runtime
/// via [`Engine::set_slow_threshold_ms`].
pub(crate) const DEFAULT_SLOW_THRESHOLD_MS: u64 = 100;
/// Snapshot of engine-internal counters returned by [`Engine::counters`].
///
/// Public key set is owned by `dev/design/lifecycle.md` § Public key set
/// and locked by AC-004a. Reading a snapshot is non-perturbing per
/// AC-004c. The 0.6.0 surface exposes exactly these seven fields.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CounterSnapshot {
    pub queries: u64,
    pub writes: u64,
    pub write_rows: u64,
    pub errors_by_code: BTreeMap<String, u64>,
    pub admin_ops: u64,
    pub cache_hit: u64,
    pub cache_miss: u64,
}

#[cfg(all(feature = "test-hooks", target_os = "linux"))]
pub(crate) fn process_current_rss_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("VmRSS:")
                    .and_then(|value| value.split_whitespace().next())
                    .and_then(|value| value.parse::<u64>().ok())
            })
        })
        .unwrap_or(0)
        .saturating_mul(1024)
}

#[cfg(all(feature = "test-hooks", not(target_os = "linux")))]
pub(crate) fn process_current_rss_bytes() -> u64 {
    0
}

#[cfg(all(feature = "test-hooks", target_os = "linux"))]
pub(crate) fn process_peak_rss_bytes() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` initializes the supplied `rusage` on a zero return.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } == 0 {
        // SAFETY: guarded by the successful `getrusage` return above.
        let kilobytes = unsafe { usage.assume_init() }.ru_maxrss;
        u64::try_from(kilobytes).unwrap_or(0).saturating_mul(1024)
    } else {
        0
    }
}

#[cfg(all(feature = "test-hooks", not(target_os = "linux")))]
pub(crate) fn process_peak_rss_bytes() -> u64 {
    0
}

/// 0.8.8 Slice 15 (OPP-9) — opt-in telemetry capture state (per `enable_telemetry`).
/// Records query→result→feedback events to a local JSONL sink. Query text and
/// `source_id` are never captured. `query_id = "q{nonce}-{seq}"` is fully
/// deterministic; `ts_monotonic_ms` is monotonic since enable.
pub(super) struct TelemetrySink {
    path: PathBuf,
    base: Instant,
    nonce: u64,
    seq: u64,
    last_query_id: Option<String>,
}

impl TelemetrySink {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

const SINK_PREFIX: &str = "_fathomdb_telemetry_sink:";

pub(crate) fn sink_fingerprint(path: &Path) -> Result<String, EngineError> {
    use sha2::Digest;
    let encoded = serde_json::to_vec(path).map_err(|_| EngineError::Storage)?;
    let mut hash = sha2::Sha256::new();
    hash.update(b"fathomdb.telemetry-sink.v1\0");
    hash.update(encoded);
    Ok(crate::identity::hex_encode(&hash.finalize()))
}

pub(crate) fn registered_sinks(c: &Connection) -> Result<Vec<String>, EngineError> {
    let mut statement = c
        .prepare("SELECT key FROM _fathomdb_open_state WHERE substr(key,1,?1)=?2 ORDER BY key")
        .map_err(|_| EngineError::Storage)?;
    let rows = statement
        .query_map(params![SINK_PREFIX.len(), SINK_PREFIX], |r| r.get::<_, String>(0))
        .map_err(|_| EngineError::Storage)?;
    rows.map(|row| {
        let key = row.map_err(|_| EngineError::Storage)?;
        let value = &key[SINK_PREFIX.len()..];
        if value.len() != 64
            || !value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(EngineError::Storage);
        }
        Ok(value.to_owned())
    })
    .collect()
}

/// 0.8.8 Slice 15 — append one JSON value as a line to the telemetry sink
/// (append-only, local file; no network). Best-effort caller handles the error.
fn append_jsonl(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    let mut file = std::fs::OpenOptions::open(&options, path)?;
    writeln!(file, "{value}")?;
    Ok(())
}

/// 0.8.8 Slice 15 — the lowercase wire string for a retrieval arm (telemetry +
/// the same spelling `SearchHit.branch` crosses every binding).
fn branch_str(branch: SoftFallbackBranch) -> &'static str {
    match branch {
        SoftFallbackBranch::Vector => "vector",
        SoftFallbackBranch::Text => "text",
        SoftFallbackBranch::TextEdge => "text_edge",
        SoftFallbackBranch::GraphArm => "graph_arm",
    }
}

impl Engine {
    /// Snapshot of engine-internal counters.
    ///
    /// Field set owned by `dev/design/lifecycle.md`.
    #[must_use]
    pub fn counters(&self) -> CounterSnapshot {
        self.counters.snapshot()
    }

    /// Toggle response-cycle profiling.
    ///
    /// Per `dev/design/lifecycle.md` § Per-statement profiling, profiling
    /// is an opt-in surface that is independently toggleable on a running
    /// engine without restart. AC-005a locks runtime toggleability.
    pub fn set_profiling(&self, enabled: bool) -> Result<(), EngineError> {
        self.require_writable()?;
        let _operation = self.ensure_open()?;
        self.guard_explicit_metadata_mutation()?;
        self.profiling_enabled.store(enabled, Ordering::Relaxed);
        Ok(())
    }

    /// Set the threshold above which an operation is reported as slow.
    ///
    /// Per `dev/design/lifecycle.md` § Slow and heartbeat policy, the
    /// threshold is runtime-configurable; mutating it changes detection
    /// behavior on subsequent statements without restart (AC-007b).
    pub fn set_slow_threshold_ms(&self, value: u64) -> Result<(), EngineError> {
        self.require_writable()?;
        let _operation = self.ensure_open()?;
        self.guard_explicit_metadata_mutation()?;
        self.slow_threshold_ms.store(value, Ordering::Relaxed);
        Ok(())
    }

    /// 0.8.8 Slice 15 (OPP-9) — enable opt-in telemetry capture to a local JSONL
    /// `sink_path` (append-only). Off by default; once enabled, each `search`
    /// records a query→result event and `record_feedback` appends agent labels.
    /// Local file only — no network/egress. `query_id` + `ts_monotonic_ms` are
    /// reset deterministically on enable. Idempotent re-enable resets the seq.
    pub fn enable_telemetry(&self, sink_path: &str) -> Result<(), EngineError> {
        self.require_writable()?;
        let _operation = self.ensure_open()?;
        if self.physical_policy == PhysicalErasurePolicy::ExplicitMaintenance
            && crate::maintenance_admission::in_callback()
        {
            return Err(EngineError::Maintenance(MaintenanceError::MaintenanceBusy));
        }
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        if self.physical_policy == PhysicalErasurePolicy::ExplicitMaintenance {
            crate::dependency_closure::guard_no_pending_physical(connection)?;
        }
        let tx = rusqlite::Transaction::new_unchecked(
            connection,
            rusqlite::TransactionBehavior::Immediate,
        )
        .map_err(|_| EngineError::Storage)?;
        crate::frozen_read::require_clean_visibility(&tx)?;
        // Touch the sink (create + validate writable) before arming capture, so a
        // bad path fails loudly here rather than silently dropping events.
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        std::fs::OpenOptions::open(&options, sink_path).map_err(|_| EngineError::Storage)?;
        let path = std::fs::canonicalize(sink_path).map_err(|_| EngineError::Storage)?;
        let fingerprint = sink_fingerprint(&path)?;
        let mut guard = self.telemetry.lock().map_err(|_| EngineError::Storage)?;
        connection
            .execute(
                "INSERT OR IGNORE INTO _fathomdb_open_state(key,value) VALUES(?1,'1')",
                [format!("{SINK_PREFIX}{fingerprint}")],
            )
            .map_err(|_| EngineError::Storage)?;
        tx.commit().map_err(|_| EngineError::Storage)?;
        *guard = Some(TelemetrySink {
            path,
            base: Instant::now(),
            nonce: 0,
            seq: 0,
            last_query_id: None,
        });
        // Arm the fast OFF-path guard LAST (after the sink is installed) so a
        // concurrent search either sees telemetry fully off or fully on.
        self.telemetry_enabled.store(true, Ordering::Release);
        Ok(())
    }

    /// 0.8.8 Slice 15 — the most-recent captured `query_id` (for `record_feedback`).
    /// `None` when telemetry is off or no query has been captured yet.
    pub fn last_telemetry_query_id(&self) -> Option<String> {
        self.telemetry.lock().ok()?.as_ref().and_then(|s| s.last_query_id.clone())
    }

    /// 0.8.8 Slice 15 — capture a query→result telemetry event. No-op (no alloc,
    /// no I/O) when telemetry is off (the default). Best-effort: a sink write error
    /// never fails the search. Captures ONLY ids, arms, and the query LENGTH —
    /// never the query text or `source_id` (privacy, ADR §C).
    ///
    /// ID-SPACES (Cause-A, 0.8.11.2 — honest record). `result_ids` is the interim
    /// `SearchHit.id` == `write_cursor`: within-session consistent but NOT
    /// cross-session-stable (reassigned on re-projection/re-ingest). `arm_of` is
    /// keyed by that same `write_cursor`. Cause-A adds a NEW PARALLEL field
    /// `result_stable_ids` carrying the cross-session-stable id
    /// ([`SearchHit::stable_id`], `logical_id` / content-hash) in the SAME order as
    /// `result_ids`; the existing `write_cursor` keys are RETAINED unchanged so
    /// pre-Cause-A gold and sink byte-output stay valid (the F-8a `id_space` flip
    /// is a separate, conscious step — see
    /// `dev/plans/runs/NOTE-0.8.8-to-steward-id-contract.md`).
    fn capture_telemetry(&self, query: &str, result: &SearchResult) -> Option<String> {
        if self.physical_policy == PhysicalErasurePolicy::ExplicitMaintenance
            && self.explicit_debt.load(Ordering::Acquire)
        {
            return None;
        }
        if !self.telemetry_enabled.load(Ordering::Acquire) {
            return None;
        }
        // Match admission's writer -> telemetry lock order. A materialized read
        // may outlive its rows; it must not create a fresh durable copy afterwards.
        let connection = self.connection.lock().ok()?;
        let connection = connection.as_ref()?;
        let mut guard = self.telemetry.lock().ok()?;
        let sink = guard.as_mut()?;
        let mut stable_ids = Vec::with_capacity(result.results.len());
        for hit in &result.results {
            let present: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE write_cursor=?1) OR EXISTS(SELECT 1 FROM canonical_edges WHERE write_cursor=?1)",
                [hit.write_cursor], |r| r.get(0),
            ).ok()?;
            stable_ids.push(if present { hit.id.to_prefixed() } else { "[erased]".into() });
        }
        Some(Self::capture_telemetry_with_sink(query, result, sink, stable_ids))
    }

    pub(crate) fn finalize_search_observability(&self, query: &str, result: &mut SearchResult) {
        if result.explanation.is_none() {
            self.capture_telemetry(query, result);
            return;
        }
        #[cfg(feature = "test-hooks")]
        explanation_finalization_hooks::fire_before();
        let correlation_id = self
            .capture_telemetry(query, result)
            .unwrap_or_else(|| self.mint_explanation_correlation_id());
        #[cfg(feature = "test-hooks")]
        explanation_finalization_hooks::fire_after();
        if let Some(explanation) = result.explanation.as_mut() {
            explanation.correlation_id = correlation_id;
        }
    }

    fn mint_explanation_correlation_id(&self) -> String {
        let sequence = self.explanation_sequence.fetch_add(1, Ordering::Relaxed);
        format!("x{:032x}-{sequence}", self.explanation_open_nonce)
    }

    fn capture_telemetry_with_sink(
        query: &str,
        result: &SearchResult,
        sink: &mut TelemetrySink,
        stable_ids: Vec<String>,
    ) -> String {
        let query_id = format!("q{}-{}", sink.nonce, sink.seq);
        let ts_monotonic_ms = sink.base.elapsed().as_millis() as u64;
        let mut arm_of = serde_json::Map::new();
        for h in &result.results {
            // Keyed on the engine-internal positional cursor (the pre-C-2
            // `SearchHit.id` == `write_cursor`), byte-unchanged so `record_feedback`
            // + the gold pipeline keep keying on the same `result_ids` space.
            arm_of
                .insert(h.write_cursor.to_string(), serde_json::Value::from(branch_str(h.branch)));
        }
        let event = serde_json::json!({
            "type": "event",
            "schema_version": 1,
            "ts_monotonic_ms": ts_monotonic_ms,
            "query_id": query_id,
            "query_chars": query.chars().count() as u64,
            "result_ids": result.results.iter().map(|h| h.write_cursor).collect::<Vec<u64>>(),
            // Cause-A / C-2: parallel cross-session-stable ids, SAME order as
            // result_ids. Post-C-2 the stable id lives on `SearchHit.id` (its
            // prefixed form == the pre-swap `stable_id` value byte-for-byte), so
            // the emitted bytes are unchanged and the `write_cursor` result_ids
            // keys are retained unchanged (pre-Cause-A gold stays valid).
            "result_stable_ids": stable_ids,
            "arm_of": arm_of,
        });
        let _ = append_jsonl(&sink.path, &event);
        sink.seq += 1;
        sink.last_query_id = Some(query_id.clone());
        query_id
    }

    /// 0.8.8 Slice 15 — append an agent-supplied relevance-label record for a
    /// previously-captured `query_id`. `label_source` is the only exogenous string
    /// (caller-declared, e.g. `"agent:hermes"`).
    ///
    /// ID-SPACE (Cause-A, 0.8.11.2 — honest record). `relevant_ids` /
    /// `irrelevant_ids` are the interim `SearchHit.id` == `write_cursor` (the same
    /// space as the captured event's `result_ids`), NOT `logical_id`. The
    /// signature is left byte-stable: the gold pipeline maps these `write_cursor`
    /// keys to the cross-session-stable id via the capture event's parallel
    /// `result_ids` ↔ `result_stable_ids` arrays (`eval/gold_capture.py`), so no
    /// new feedback parameter — and no binding-signature churn — is required.
    /// Errors if telemetry is off.
    pub fn record_feedback(
        &self,
        query_id: &str,
        relevant_ids: &[u64],
        irrelevant_ids: &[u64],
        label_source: &str,
    ) -> Result<(), EngineError> {
        self.require_writable()?;
        let _operation = self.ensure_open()?;
        self.guard_explicit_metadata_mutation()?;
        if self.physical_policy == PhysicalErasurePolicy::ExplicitMaintenance
            && crate::maintenance_admission::in_callback()
        {
            return Err(EngineError::Maintenance(MaintenanceError::MaintenanceBusy));
        }
        let guard = self.telemetry.lock().map_err(|_| EngineError::Storage)?;
        let sink = guard
            .as_ref()
            .ok_or(EngineError::InvalidArgument { msg: "telemetry is not enabled".to_string() })?;
        // codex §9 [P1] (privacy): `query_id` is an exogenous caller string. Only a
        // deterministic id that `capture_telemetry` has ALREADY emitted may be
        // persisted — otherwise a caller could smuggle query text / a `source_id`
        // into the sink under the `query_id` key. Require the canonical
        // `q{nonce}-{seq}` form with `nonce == sink.nonce` AND `seq < sink.seq`
        // (a seq the capture path has issued). Reject (writing nothing) otherwise.
        let is_issued_id = query_id
            .strip_prefix('q')
            .and_then(|rest| rest.split_once('-'))
            .and_then(|(nonce, seq)| Some((nonce.parse::<u64>().ok()?, seq.parse::<u64>().ok()?)))
            .is_some_and(|(nonce, seq)| nonce == sink.nonce && seq < sink.seq);
        if !is_issued_id {
            return Err(EngineError::InvalidArgument { msg: "unknown query_id".to_string() });
        }
        let record = serde_json::json!({
            "type": "feedback",
            "schema_version": 1,
            "query_id": query_id,
            "relevant_ids": relevant_ids,
            "irrelevant_ids": irrelevant_ids,
            "label_source": label_source,
        });
        append_jsonl(&sink.path, &record).map_err(|_| EngineError::Storage)
    }
}
use crate::errors::EngineError;
use crate::search_types::{SearchResult, SoftFallbackBranch};
#[cfg(feature = "test-hooks")]
use crate::test_hooks::explanation_finalization_hooks;
use crate::Engine;
use rusqlite::{params, Connection};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

pub(crate) fn original_attachment(path: PathBuf) -> TelemetrySink {
    TelemetrySink { path, base: Instant::now(), nonce: 0, seq: 0, last_query_id: None }
}

impl Engine {
    fn guard_explicit_metadata_mutation(&self) -> Result<(), EngineError> {
        if self.physical_policy == PhysicalErasurePolicy::ExplicitMaintenance
            && self.explicit_debt.load(Ordering::Acquire)
        {
            self.counters.record_erasure_incomplete("physical_admission");
            return Err(EngineError::ErasureIncomplete {
                stage: "physical_admission".into(),
                detail: "explicit physical cleanup remains owed".into(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod slice30_telemetry_unit_tests {
    use super::*;
    use crate::lifecycle::{Counters, ErrorCodeSlot};
    use proptest::prelude::*;

    #[test]
    fn latency_histogram_bucket_boundaries_and_percentiles() {
        assert_eq!(std::mem::size_of::<LatencyHistogram>(), 216);
        assert_eq!(bucket_index_us(0), 0);
        assert_eq!(bucket_index_us(31), 0);
        assert_eq!(bucket_index_us(32), 1);
        assert_eq!(bucket_index_us(63), 1);
        assert_eq!(bucket_index_us(64), 2);
        assert_eq!(bucket_index_us(u64::MAX), LATENCY_HISTOGRAM_BUCKETS - 1);

        let hist = LatencyHistogram::new();
        assert_eq!(hist.snapshot().percentile_upper_us(0.5), None);
        hist.record_us(10);
        hist.record_us(50);
        hist.record_us(1_000);
        let snap = hist.snapshot();
        assert_eq!(snap.count, 3);
        assert_eq!(snap.sum_us, 1_060);
        assert_eq!(snap.max_us, 1_000);
        assert_eq!(snap.buckets.iter().sum::<u64>(), 3);
        assert_eq!(snap.percentile_upper_us(0.0), Some(32));
        assert_eq!(snap.percentile_upper_us(0.5), Some(64));
        assert_eq!(snap.percentile_upper_us(1.0), Some(1_024));
        assert_eq!(snap.percentile_upper_us(-0.1), None);
        assert_eq!(snap.percentile_upper_us(1.1), None);
        assert_eq!(snap.percentile_upper_us(f64::NAN), None);
    }

    #[test]
    fn error_code_slot_names_match_all_engine_error_stable_codes() {
        use std::collections::BTreeSet;
        assert_eq!(ErrorCodeSlot::NAMES.len(), ErrorCodeSlot::COUNT);
        let unique_names: BTreeSet<&str> = ErrorCodeSlot::NAMES.iter().copied().collect();
        assert_eq!(
            unique_names.len(),
            ErrorCodeSlot::COUNT,
            "every ErrorCodeSlot must have a distinct stable_code name"
        );
        for name in ErrorCodeSlot::NAMES {
            assert!(name.ends_with("Error"), "stable_code must end with Error: {name}");
        }

        // Verify bijection between representative EngineError variants and every slot.
        let samples: Vec<(ErrorCodeSlot, EngineError)> = vec![
            (ErrorCodeSlot::Maintenance, EngineError::Maintenance(MaintenanceError::InvalidKey)),
            (ErrorCodeSlot::Storage, EngineError::Storage),
            (ErrorCodeSlot::Projection, EngineError::Projection),
            (ErrorCodeSlot::Vector, EngineError::Vector),
            (ErrorCodeSlot::Embedder, EngineError::Embedder),
            (ErrorCodeSlot::EmbedderNotConfigured, EngineError::EmbedderNotConfigured),
            (
                ErrorCodeSlot::RerankerDevicePolicy,
                EngineError::RerankerDevicePolicy(
                    fathomdb_embedder::RerankerDevicePolicyError::ModelBusy,
                ),
            ),
            (
                ErrorCodeSlot::CudaPoolExhausted,
                EngineError::CudaPoolExhausted {
                    ordinal: 0,
                    max_size_bytes: 1,
                    message: "oom".into(),
                },
            ),
            (
                ErrorCodeSlot::CudaContextLost,
                EngineError::CudaContextLost {
                    recorded_context_id: 1,
                    current_context_id: Some(2),
                    driver_error: "err".into(),
                    operation: "op".into(),
                },
            ),
            (
                ErrorCodeSlot::CudaPrivateBuildRefused,
                EngineError::CudaPrivateBuildRefused { ordinal: 0, message: "refused".into() },
            ),
            (
                ErrorCodeSlot::EmbedderRequired,
                EngineError::EmbedderRequired(crate::embedding::EmbedderRequired {
                    code: "FDB_EMBEDDER_REQUIRED",
                    operation: crate::embedding::EmbeddingOperation::VectorProjection,
                    state: crate::embedding::EmbeddingReadinessState::Blocked,
                    remediations: vec![],
                    documentation_url: "",
                }),
            ),
            (ErrorCodeSlot::KindNotVectorIndexed, EngineError::KindNotVectorIndexed),
            (
                ErrorCodeSlot::EmbedderDimensionMismatch,
                EngineError::EmbedderDimensionMismatch { expected: 384, actual: 768 },
            ),
            (ErrorCodeSlot::Scheduler, EngineError::Scheduler),
            (ErrorCodeSlot::OpStore, EngineError::OpStore),
            (ErrorCodeSlot::WriteValidation, EngineError::write_validation(Some("kind"), "empty")),
            (ErrorCodeSlot::SchemaValidation, EngineError::SchemaValidation),
            (
                ErrorCodeSlot::Provenance,
                EngineError::Provenance(crate::provenance::ProvenanceError {
                    reason: crate::provenance::ProvenanceErrorReason::RevisionIdInvalid,
                    field_path: "/provenance".into(),
                }),
            ),
            (
                ErrorCodeSlot::Dependency,
                EngineError::Dependency(crate::dependency::DependencyError {
                    reason: crate::dependency::DependencyErrorReason::DependencyIdInvalid,
                    field_path: "/dependency".into(),
                }),
            ),
            (
                ErrorCodeSlot::DependencyClosure,
                EngineError::DependencyClosure(crate::dependency_closure::DependencyClosureError {
                    reason: crate::dependency_closure::DependencyClosureErrorReason::UnknownField,
                    field_path: "/closure".into(),
                }),
            ),
            (
                ErrorCodeSlot::Actuation,
                EngineError::Actuation(crate::actuation::ActuationError {
                    reason: crate::actuation::ActuationErrorReason::UnknownField,
                    field_path: "/actuation".into(),
                }),
            ),
            (
                ErrorCodeSlot::FrozenRead,
                EngineError::FrozenRead(crate::frozen_read::FrozenReadError {
                    reason: crate::frozen_read::FrozenReadErrorReason::TokenMalformed,
                    field_path: "/token".into(),
                }),
            ),
            (
                ErrorCodeSlot::Page,
                EngineError::Page(crate::pagination::PageError {
                    reason: crate::pagination::PageErrorReason::InvalidPageLimit,
                    field_path: "/limit".into(),
                }),
            ),
            (
                ErrorCodeSlot::ProjectionGeneration,
                EngineError::ProjectionGeneration(
                    crate::projection_generation::ProjectionGenerationError {
                        reason:
                            crate::projection_generation::ProjectionGenerationErrorReason::UnknownField,
                        field_path: "/projection".into(),
                    },
                ),
            ),
            (
                ErrorCodeSlot::Evidence,
                EngineError::Evidence(crate::evidence::EvidenceErrorV1::unavailable()),
            ),
            (
                ErrorCodeSlot::DependencyTrace,
                EngineError::DependencyTrace(crate::dependency_trace::DependencyTraceErrorV1 {
                    schema_version: 1,
                    reason: crate::dependency_trace::DependencyTraceErrorReasonV1::UnknownField,
                    field_path: "/trace".into(),
                }),
            ),
            (
                ErrorCodeSlot::GraphExpansion,
                EngineError::GraphExpansion(crate::graph_expand::GraphExpansionErrorV1 {
                    schema_version: 1,
                    reason: crate::graph_expand::GraphExpansionErrorReasonV1::UnknownField,
                    field_path: "/graph".into(),
                }),
            ),
            (ErrorCodeSlot::Overloaded, EngineError::Overloaded),
            (ErrorCodeSlot::Closing, EngineError::Closing),
            (ErrorCodeSlot::Extractor, EngineError::Extractor),
            (ErrorCodeSlot::Consolidator, EngineError::Consolidator),
            (ErrorCodeSlot::InvalidFilter, EngineError::InvalidFilter { reason: "bad".into() }),
            (ErrorCodeSlot::InvalidArgument, EngineError::InvalidArgument { msg: "bad".into() }),
            (
                ErrorCodeSlot::VectorEquivalenceMismatch,
                EngineError::VectorEquivalenceMismatch { reason: "drift".into() },
            ),
            (
                ErrorCodeSlot::IllegalTransition,
                EngineError::IllegalTransition {
                    from_state: crate::record_lifecycle::LifecycleState::Active,
                    to_state: crate::record_lifecycle::LifecycleState::Pending,
                    legal: vec![],
                },
            ),
            (
                ErrorCodeSlot::NotLifecycleAddressable,
                EngineError::NotLifecycleAddressable { id_space: crate::identity::IdSpaceKind::Content },
            ),
            (
                ErrorCodeSlot::ErasureIncomplete,
                EngineError::ErasureIncomplete { stage: "wal_checkpoint".into(), detail: "b".into() },
            ),
            (
                ErrorCodeSlot::ProjectionDestructive,
                EngineError::ProjectionDestructive { name: "p".into(), delta: "d".into() },
            ),
            (ErrorCodeSlot::ScopeViolation, EngineError::ScopeViolation { detail: "s".into() }),
            (ErrorCodeSlot::ReadOnly, EngineError::ReadOnly),
        ];

        let counters = Counters::new();
        let mut seen_slots = BTreeSet::new();
        for (expected_slot, err) in &samples {
            let slot = err.error_code_slot();
            assert_eq!(slot, *expected_slot);
            assert_eq!(ErrorCodeSlot::NAMES[slot as usize], err.stable_code());
            assert!(seen_slots.insert(slot as usize));
            counters.record_engine_error(err);
        }
        // All slots except operator-only `DataPlaneIntegrity` (tested when operator feature is on).
        assert_eq!(seen_slots.len() + 1, ErrorCodeSlot::COUNT);
        assert_eq!(
            ErrorCodeSlot::NAMES[ErrorCodeSlot::DataPlaneIntegrity as usize],
            "DataPlaneIntegrityError"
        );
        let snap = counters.snapshot();
        assert_eq!(snap.errors_by_code.len(), samples.len());
        for (_, err) in &samples {
            assert_eq!(snap.errors_by_code.get(err.stable_code()), Some(&1));
        }
    }

    proptest! {
        #[test]
        fn latency_histogram_bucket_index_is_monotonic_and_bounded(a in any::<u64>(), b in any::<u64>()) {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            let i_lo = bucket_index_us(lo);
            let i_hi = bucket_index_us(hi);
            prop_assert!(i_lo < LATENCY_HISTOGRAM_BUCKETS);
            prop_assert!(i_hi < LATENCY_HISTOGRAM_BUCKETS);
            prop_assert!(i_lo <= i_hi);
        }

        #[test]
        fn latency_histogram_preserves_count_sum_max_and_bucket_total(
            samples in proptest::collection::vec(0u64..10_000_000u64, 1..64),
        ) {
            let hist = LatencyHistogram::new();
            for &us in &samples {
                hist.record_us(us);
            }
            let snap = hist.snapshot();
            prop_assert_eq!(snap.count, samples.len() as u64);
            prop_assert_eq!(snap.sum_us, samples.iter().sum::<u64>());
            prop_assert_eq!(snap.max_us, *samples.iter().max().unwrap());
            prop_assert_eq!(snap.buckets.iter().sum::<u64>(), snap.count);
            let p50 = snap.percentile_upper_us(0.5).unwrap();
            let p99 = snap.percentile_upper_us(0.99).unwrap();
            prop_assert!(p50 <= p99);
        }
    }
}
