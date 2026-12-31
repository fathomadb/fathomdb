//! One function per tool (design §7): validate arguments, call the bridge
//! once, shape the governed result. No ranking, filtering or eligibility
//! logic lives here (MR-070).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use fathomdb_sdk::{
    graph, read, snippet_for, ArmDegradation, CatalogV1, CeObservations, CollapseOptions,
    EvidenceErrorReasonV1, EvidenceRefV1, EvidenceResolveManyItemV1, EvidenceResolveManyRequestV1,
    EvidenceSearchRequestV1, EvidenceSidecarEntryV1, Explanation, FrozenReadContextV1,
    GraphEvidenceArtifactV1, GraphEvidenceRefV1, GraphEvidenceResolveRequestV1,
    GraphExpandRequestV1, GraphExpansionDegradationCodeV1, GraphReadContextV1, GraphSeedV1,
    GraphTruncationReasonV1, GroupingDiagnostics, IdSpace, IdSpaceKind, PerHitExplain,
    ReadContextV1, ReadView, SearchFilter, SearchFilterArg, SearchHit, SearchOptions, SearchResult,
    SnippetOptions, SnippetV1, SoftFallbackBranch, TextSearchOptions, TraversalDirection,
    VisibilityStateV1,
};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bridge::{self, Answered};
use crate::config::{Config, SearchMode};
use crate::error::ToolError;
use crate::grouped::{self, GroupedShapeInput, GroupedShaped};
use crate::hints::{self, SearchPageFacts, SearchPlan};
use crate::hooks::Hooks;
use crate::ledger::{
    canonical_search_owned_bytes, check_grouped_intermediate_phase,
    compute_evidence_authority_digest, compute_frozen_token_digest, compute_stable_material,
    count_json_bytes_bounded, grouping_diag_owned_bytes, planned_grouped_page_bytes,
    planned_original_evidence_refs_bytes, search_run_owned_bytes, visibility_exact_eq,
    visibility_owned_bytes, DIGEST_SCRATCH_BYTES, GROUPED_ENVELOPE_BYTES,
    GROUPED_OUTPUT_SCRATCH_BYTES, MAX_GROUPED_ENTRY_BYTES,
};
use crate::output::{
    Budget, CatalogCountsOut, CatalogKindCountOut, CatalogKindsOut, CatalogPropertyKeyOut,
    CatalogPropertyKeysOut, CatalogStatusWord, CoverageOut, Degradation, EmbeddingReadinessOut,
    Envelope, ExpandOutput, ExplanationOut, FeedbackOutput, FeedbackStatus, FetchItem, FetchOutput,
    GraphFrontierStatsOut, GraphTruncationReasonOut, GroupingOut, Hit, ListStoresOutput, ModeWord,
    NotRecordedReason, OrientOutput, OrientSchemaOut, PerHitOut, ProjectionDenseRow, ProjectionRow,
    ProjectionStatusOut, QueryTimingsOut, Readiness, RecordOut, SearchOutput, StoreRow,
    StoreStateOut, Target, TraceOut, UnavailableWord, UseStoreOutput,
};
use crate::predicates::{
    canonical_predicates_sha256, to_sdk_predicates, validate_property_predicate_list,
    PropertyPredicateArg,
};
use crate::registry::{Admission, Cancel, ProgressFn, Registry, StoreGuard, StorePolicy};
use crate::session::{
    fold_response_refs, Continuation, FrozenEntry, GraphCursorEntry, GroupedState,
    GroupedStateLease, ResponseContext, ResponseLookup, Session,
};
use crate::shape::{self, CanonicalCollapse, CanonicalQueryVector, CanonicalSearch};

/// The engine's ranked-result cap (`MAX_RANKED_LIMIT`).
pub(crate) const MAX_RANKED: usize = 100;
/// Work bound for one expansion: the engine maximum. The run limit bounds
/// the time it may take (interface §4 `expand`).
pub(crate) const EXPAND_WORK_UNITS: u64 = 10_000;
const MAX_FETCH_REFS: usize = 50;
const MAX_EXPAND_REFS: usize = 10;
const MIN_MAX_TOKENS: u64 = 256;

/// State shared by every connection of one adapter.
pub(crate) struct Shared {
    pub(crate) config: Arc<Config>,
    pub(crate) registry: Arc<Registry>,
    pub(crate) hooks: Hooks,
}

/// One tool call's context.
pub(crate) struct Ctx<'a> {
    pub(crate) shared: &'a Shared,
    pub(crate) session: &'a Session,
    /// Present when the request carried a progress token: progress
    /// notifications are sent while the call waits for an opening store
    /// (MR-006.4).
    pub(crate) progress: Option<ProgressFn>,
    /// Fires when the client cancels the call; a queued call then leaves
    /// the queue.
    pub(crate) cancel: Cancel,
    /// Exact JSON-encoded byte length `I` of borrowed `context.id` for `search`
    /// calls (`None` if the request ID alone exceeded 16 MiB).
    pub(crate) request_id_json_bytes: Option<usize>,
}

/// A successful result: structured content and its text rendering.
pub(crate) struct Rendered {
    pub(crate) structured: Value,
    pub(crate) text: String,
    /// Budgeted/truncatable tools (`search`, `fetch`, `expand`) accept
    /// `max_tokens` and enforce `budget.max_tokens` at the protocol edge.
    /// Non-truncatable fixed-receipt tools (`orient`, `feedback`, `actuate`,
    /// `put_latest_state`) do not accept `max_tokens` and must not turn a
    /// committed receipt or full orientation payload into a post-hoc error.
    pub(crate) enforce_max_tokens: bool,
    /// When `true`, `text` is already the exact compact JSON serialization of
    /// `structured` (produced once after count-first grouped admission), so the
    /// protocol edge moves it directly without re-serializing `structured`.
    pub(crate) pre_serialized_structured: bool,
}

impl Rendered {
    pub(crate) fn without_max_tokens_enforcement(mut self) -> Self {
        self.enforce_max_tokens = false;
        self
    }
}

pub(crate) type Outcome = Result<Rendered, ToolError>;

// ---------------------------------------------------------------- arguments

/// `list_stores` takes no arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListStoresArgs {
    /// Include the `hints` sidecar of suggested next calls; defaults to the
    /// operator's `hints` setting.
    pub hints: Option<bool>,
}

/// `use_store` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseStoreArgs {
    /// Store name to use as the session default.
    pub store: String,
    /// Include the `hints` sidecar of suggested next calls; defaults to the
    /// operator's `hints` setting.
    // Accepted so every tool takes the same argument; this tool emits no hints.
    #[allow(dead_code)]
    pub hints: Option<bool>,
}

/// `orient` arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OrientArgs {
    /// Store name; defaults to the session default store.
    pub store: Option<String>,
    /// Include bounded `edge_kinds` (D01-scoped) and `property_keys` (store-level
    /// declared projection keys) from `read.catalog()`. Defaults to false (0 bytes
    /// added when omitted). Null is invalid.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub include_schema: Option<bool>,
    /// Include the `hints` sidecar of suggested next calls; defaults to the
    /// operator's `hints` setting.
    // Accepted so every tool takes the same argument; this tool emits no hints.
    #[allow(dead_code)]
    pub hints: Option<bool>,
}

/// Search path.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModeArg {
    Text,
    Hybrid,
}

/// Closed bounded CE window controls, intentionally unsupported by MCP search.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CeWindowArgs {
    /// SDK sampled window cap; MCP refuses requests using this capability.
    #[schemars(range(min = 1, max = 4))]
    pub max_windows: u32,
    /// SDK whole-query pair cap; MCP refuses requests using this capability.
    #[schemars(range(min = 1, max = 160))]
    pub max_total_pairs: u32,
}

fn default_max_per_group() -> u32 {
    1
}

/// Closed bounded grouping controls (`ADR-0.8.37` §8).
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CollapseArgs {
    /// Declared filterable property name to group by.
    pub collapse_by: String,
    /// Maximum returned rows per typed group (`1..=100`, default `1`).
    #[serde(default = "default_max_per_group")]
    #[schemars(range(min = 1, max = 100))]
    pub max_per_group: u32,
}

/// Compatible caller-supplied precomputed query vector targeting an existing
/// supported stored embedder profile (`0.8.37` Slice 50).
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryVectorArg {
    /// Stored embedder profile key; defaults to `"default"`.
    #[serde(default)]
    pub profile: Option<String>,
    /// Expected stored embedder identity name (must match the stored default profile).
    pub embedder_name: String,
    /// Expected stored embedder identity revision (must match the stored default profile).
    pub embedder_revision: String,
    /// Expected stored vector dimension (must match the stored default profile).
    pub dimension: u32,
    /// Declared centering and normalization representation; defaults to `"uncentered_normalized_f32"`.
    #[serde(default)]
    pub representation: Option<String>,
    /// Uncentered, finite, L2-normalized `f32` query vector components (`||v||_2` within `1.0 ± 1e-4`).
    pub values: Vec<f64>,
}

/// `search` arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchArgs {
    /// Store name; defaults to the session default store.
    pub store: Option<String>,
    /// Query text. Required unless `continuation` is given.
    pub query: Option<String>,
    /// `text` (lexical only) or `hybrid`; defaults to the operator's search_mode
    /// (or `hybrid` when `query_vector` is supplied).
    pub mode: Option<ModeArg>,
    /// Exact kind filter.
    pub kind: Option<String>,
    /// Exact source type filter.
    pub source_type: Option<String>,
    /// Exact status filter.
    pub status: Option<String>,
    /// Lower bound on creation time, epoch seconds.
    pub created_after: Option<i64>,
    /// Declared filterable attribute equalities.
    pub attributes: Option<BTreeMap<String, String>>,
    /// Validity instant, epoch seconds; defaults to now.
    pub as_of: Option<i64>,
    /// Include superseded record versions; defaults to false. Null is invalid.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub include_superseded: Option<bool>,
    /// Include records in a non-active lifecycle state; defaults to false. Null is invalid.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub include_inactive: Option<bool>,
    /// Results per page, 1..=100; default 10.
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<u64>,
    /// Response budget in estimated tokens (bytes / 4), at least 256.
    #[schemars(range(min = 256))]
    pub max_tokens: Option<u64>,
    /// Include a per-hit explanation.
    pub explain: Option<bool>,
    /// Handle from a previous result; then only store, max_tokens, hints and
    /// highlights may be given.
    pub continuation: Option<String>,
    /// Include the `hints` sidecar of suggested next calls; defaults to the
    /// operator's `hints` setting.
    pub hints: Option<bool>,
    /// Add per-hit `highlights`, byte ranges into `snippet` of the matched
    /// words; default false.
    pub highlights: Option<bool>,
    /// Mint a scoped `FrozenReadContextV1` and attach exact per-hit `evidence_ref`s.
    pub freeze: Option<bool>,
    /// Reuse a previously minted `frozen_context` handle for exact frozen search.
    pub frozen_context: Option<String>,
    /// CE observations are unsupported: use an SDK CE route. False preserves defaults.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub ce_observations: Option<bool>,
    /// CE windows are unsupported: use an SDK CE route with explicit rerank depth.
    pub ce_windows: Option<CeWindowArgs>,
    /// Optional bounded result grouping (`{collapse_by, max_per_group?}`). Null is invalid.
    #[serde(default, deserialize_with = "deserialize_collapse_arg")]
    #[schemars(with = "CollapseArgs")]
    pub collapse: Option<CollapseArgs>,
    /// Optional compatible precomputed query vector (`{embedder_name, embedder_revision, dimension, values, profile?, representation?}`). Null is invalid.
    #[serde(default, deserialize_with = "deserialize_query_vector_arg")]
    #[schemars(with = "QueryVectorArg")]
    pub query_vector: Option<QueryVectorArg>,
    /// Closed bounded `F3` property predicates (`{key, op, value}`, `{key, op: "in", values}`,
    /// or `{op: "and"|"or", predicates}`). Null is invalid.
    #[serde(default, deserialize_with = "deserialize_property_predicates_arg")]
    #[schemars(with = "Vec<PropertyPredicateArg>")]
    pub property_predicates: Option<Vec<PropertyPredicateArg>>,
    /// Include non-deterministic per-stage wall-clock `explanation.trace.timings_ms`
    /// when `explain: true` and `mode: "hybrid"`. Defaults to false (preserves
    /// MR-043 determinism). Null is invalid.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub include_timings: Option<bool>,
    /// Include bounded per-record inline typed `properties` on each hit.
    /// Defaults to false. Null is invalid.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub include_properties: Option<bool>,
}

/// `fetch` arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FetchArgs {
    /// Store name; defaults to the session default store.
    pub store: Option<String>,
    /// 1..=50 references (`l:<logical id>`). Omit when resolving `evidence_refs` or `graph_evidence_refs`.
    #[serde(default)]
    #[schemars(length(min = 1, max = 50))]
    pub refs: Vec<String>,
    /// Validity instant, epoch seconds; defaults to now.
    pub as_of: Option<i64>,
    /// Include superseded versions (the most recent visible version is returned).
    pub include_superseded: Option<bool>,
    /// Include records in a non-active lifecycle state.
    pub include_inactive: Option<bool>,
    /// Opaque `frozen_context` handle required when resolving `evidence_refs` or `graph_evidence_refs`.
    pub frozen_context: Option<String>,
    /// 1..=50 opaque search `evidence_ref` tokens to resolve under `frozen_context`.
    #[schemars(length(min = 1, max = 50))]
    pub evidence_refs: Option<Vec<String>>,
    /// 1..=50 opaque graph `graph_evidence_ref` tokens to resolve under `frozen_context`.
    #[schemars(length(min = 1, max = 50))]
    pub graph_evidence_refs: Option<Vec<String>>,
    /// Response budget in estimated tokens (bytes / 4), at least 256.
    #[schemars(range(min = 256))]
    pub max_tokens: Option<u64>,
    /// Include bounded per-record inline typed `properties` on each returned record
    /// (`refs` and `evidence_refs`; omitted for `graph_evidence_refs`). Defaults to false. Null is invalid.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub include_properties: Option<bool>,
    /// Include the `hints` sidecar of suggested next calls; defaults to the
    /// operator's `hints` setting.
    pub hints: Option<bool>,
}

/// Traversal direction.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectionArg {
    Out,
    In,
    Both,
}

/// `expand` arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpandArgs {
    /// Store name; defaults to the session default store.
    pub store: Option<String>,
    /// 1..=10 seed references (`l:<logical id>`).
    #[schemars(length(min = 1, max = 10))]
    pub refs: Vec<String>,
    /// `out` (default), `in` or `both`.
    pub direction: Option<DirectionArg>,
    /// Hops, 0..=3; default 1.
    #[schemars(range(min = 0, max = 3))]
    pub max_depth: Option<u64>,
    /// Targets, 1..=50; default 20.
    #[schemars(range(min = 1, max = 50))]
    pub limit: Option<u64>,
    /// Only follow these edge kinds.
    pub edge_kinds: Option<Vec<String>>,
    /// Only return targets of these kinds.
    pub target_kinds: Option<Vec<String>>,
    /// Closed bounded `F3` property predicates evaluated on traversed edges. Null is invalid.
    #[serde(default, deserialize_with = "deserialize_property_predicates_arg")]
    #[schemars(with = "Vec<PropertyPredicateArg>")]
    pub edge_predicates: Option<Vec<PropertyPredicateArg>>,
    /// Closed bounded `F3` property predicates evaluated on returned target nodes. Null is invalid.
    #[serde(default, deserialize_with = "deserialize_property_predicates_arg")]
    #[schemars(with = "Vec<PropertyPredicateArg>")]
    pub target_predicates: Option<Vec<PropertyPredicateArg>>,
    /// Validity instant, epoch seconds; defaults to now.
    pub as_of: Option<i64>,
    /// Reuse a previously minted `frozen_context` handle for frozen graph expansion.
    pub frozen_context: Option<String>,
    /// Resume a previous truncated `expand` using its returned `next_cursor` handle (`g<epoch>-<16hex>`).
    pub cursor: Option<String>,
    /// Attach exact `graph_evidence_ref` and `terminal_edge_evidence_ref` handles per target.
    pub include_evidence_refs: Option<bool>,
    /// Include bounded per-record inline typed `properties` on each target.
    /// Defaults to false. Null is invalid.
    #[serde(default, deserialize_with = "deserialize_search_view_flag")]
    #[schemars(with = "bool", default = "bool::default")]
    pub include_properties: Option<bool>,
    /// Response budget in estimated tokens (bytes / 4), at least 256.
    #[schemars(range(min = 256))]
    pub max_tokens: Option<u64>,
    /// Include the `hints` sidecar of suggested next calls; defaults to the
    /// operator's `hints` setting.
    pub hints: Option<bool>,
}

/// `feedback` arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeedbackArgs {
    /// Store name; defaults to the session default store.
    pub store: Option<String>,
    /// `response_id` of a search result.
    pub response_id: String,
    /// References from that response that were used.
    pub used: Vec<String>,
    /// References from that response that were not used.
    pub unused: Option<Vec<String>>,
    /// Include the `hints` sidecar of suggested next calls; defaults to the
    /// operator's `hints` setting.
    // Accepted so every tool takes the same argument; this tool emits no hints.
    #[allow(dead_code)]
    pub hints: Option<bool>,
}

fn deserialize_search_view_flag<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    bool::deserialize(deserializer).map(Some)
}

fn deserialize_collapse_arg<'de, D>(deserializer: D) -> Result<Option<CollapseArgs>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    CollapseArgs::deserialize(deserializer).map(Some)
}

fn deserialize_query_vector_arg<'de, D>(deserializer: D) -> Result<Option<QueryVectorArg>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    QueryVectorArg::deserialize(deserializer).map(Some)
}

fn deserialize_property_predicates_arg<'de, D>(
    deserializer: D,
) -> Result<Option<Vec<PropertyPredicateArg>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Vec::<PropertyPredicateArg>::deserialize(deserializer).map(Some)
}

fn parse<T: DeserializeOwned>(arguments: Map<String, Value>) -> Result<T, ToolError> {
    serde_json::from_value(Value::Object(arguments))
        .map_err(|_| ToolError::bad_argument("invalid tool arguments"))
}

// ------------------------------------------------------------------ helpers

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

pub(crate) fn resolve_store(ctx: &Ctx<'_>, store: Option<&str>) -> Result<String, ToolError> {
    match store {
        Some(store) => Ok(store.to_string()),
        None => ctx.session.default_store().ok_or_else(ToolError::no_store),
    }
}

fn max_tokens(ctx: &Ctx<'_>, given: Option<u64>) -> Result<u32, ToolError> {
    match given {
        None => Ok(ctx.shared.config.default_max_tokens),
        Some(value) if value >= MIN_MAX_TOKENS => Ok(u32::try_from(value).unwrap_or(u32::MAX)),
        Some(_) => Err(ToolError::bad_argument("max_tokens must be at least 256")),
    }
}

impl Ctx<'_> {
    /// The wait deadline, from arrival (`call_deadline_ms`).
    pub(crate) fn deadline(&self) -> Instant {
        Instant::now() + std::time::Duration::from_millis(self.shared.config.call_deadline_ms)
    }

    /// The bound on a started call, from its permit (`run_limit_ms`).
    pub(crate) fn run_limit(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.shared.config.run_limit_ms)
    }

    pub(crate) async fn acquire(
        &self,
        store: &str,
        deadline: Instant,
    ) -> Result<StoreGuard, ToolError> {
        // Every call waits for an open in progress, and for an admission
        // permit, up to its deadline; only calls with a progress token are
        // sent progress notifications.
        let call = Admission {
            wait_until: Some(deadline),
            progress: self.progress.as_ref(),
            cancel: Some(&self.cancel),
        };
        self.shared.registry.acquire(store, &call).await
    }

    async fn run<T, F>(&self, store: &str, f: F) -> Result<(Answered, T), ToolError>
    where
        T: Send + 'static,
        F: FnOnce(&fathomdb_sdk::Engine) -> fathomdb_sdk::Result<T> + Send + 'static,
    {
        let guard = self.acquire(store, self.deadline()).await?;
        bridge::call(
            guard,
            self.run_limit(),
            &self.cancel,
            self.progress.as_ref(),
            &self.shared.hooks,
            f,
        )
        .await
    }
}

pub(crate) fn envelope(
    answered_store: &str,
    epoch: u64,
    validity_instant: i64,
    state: Option<StoreStateOut>,
    degradation: Vec<Degradation>,
    max_tokens: u32,
) -> Envelope {
    Envelope {
        store: answered_store.to_string(),
        epoch,
        validity_instant,
        state,
        degradation,
        budget: Budget { max_tokens, used_tokens: 0, cut: false },
    }
}

fn state_for(
    ctx: &Ctx<'_>,
    answered: &Answered,
    visibility: &VisibilityStateV1,
) -> Option<StoreStateOut> {
    let drift = ctx.session.observe_state(&answered.store, &answered.policy.scope_key, visibility);
    Some(StoreStateOut::from_visibility(visibility, drift))
}

fn append_state_header(text: &mut String, state: Option<&StoreStateOut>) {
    if let Some(state) = state {
        text.push_str(&format!(
            " state={}",
            serde_json::to_string(state).expect("state serializes")
        ));
    }
}

fn counted_text(text: &str, max_tokens: u32, cut: bool) -> String {
    let end = text.find('\n').unwrap_or(text.len());
    let (header, _) = text[..end].rsplit_once(" tokens=").expect("budgeted header has tokens");
    let mut used = 0;
    for _ in 0..4 {
        let final_text = format!(
            "{header} tokens={used}/{max_tokens}{}{}",
            if cut { " cut" } else { "" },
            &text[end..]
        );
        let next = shape::estimate_tokens(final_text.len());
        if used == next {
            return final_text;
        }
        used = next;
    }
    // The protocol edge turns invariant panics into an internal JSON-RPC error.
    panic!("text budget count did not converge within four renders");
}

pub(crate) fn finish(
    output: &impl Serialize,
    text: String,
    max_tokens: u32,
    cut: bool,
) -> (Rendered, u64) {
    let text = counted_text(&text, max_tokens, cut);
    let mut value = serde_json::to_value(output).expect("tool outputs serialize");
    let object = value.as_object_mut().expect("tool output is an object");
    object.remove("budget").expect("tool output has a budget");
    let field_overhead = usize::from(!object.is_empty()) + "\"budget\":".len();
    let without = serde_json::to_string(&value).expect("tool outputs serialize").len();
    let mut budget = serde_json::json!({"max_tokens": max_tokens, "used_tokens": 0, "cut": cut});
    for _ in 0..4 {
        // Only the budget's digit width changes; the rest of the object is fixed.
        let budget_len = serde_json::to_string(&budget).expect("budget serializes").len();
        let with = without + field_overhead + budget_len;
        let used = shape::estimate_tokens(without + with);
        if budget["used_tokens"] == used {
            value["budget"] = budget;
            return (
                Rendered {
                    structured: value,
                    text,
                    enforce_max_tokens: true,
                    pre_serialized_structured: false,
                },
                shape::estimate_tokens(with + with),
            );
        }
        budget["used_tokens"] = serde_json::json!(used);
    }
    panic!("structured budget count did not converge within four renders");
}

fn whole_for_format(rendered: &Rendered, structured_whole: u64, format: &str) -> u64 {
    if format == "structured" {
        structured_whole
    } else {
        shape::estimate_tokens(rendered.text.len())
    }
}

fn uncut_fetch_budget(output: &FetchOutput, format: &str) -> u64 {
    let mut output = output.clone();
    output.hints.clear();
    let mut max = 256;
    for _ in 0..4 {
        output.envelope.budget.max_tokens = max;
        let (rendered, whole) = finish(&output, render_fetch(&output), max, false);
        let whole = whole_for_format(&rendered, whole, format);
        if whole <= u64::from(max) {
            return u64::from(max);
        }
        max = u32::try_from(whole).expect("uncut fetch budget fits u32");
    }
    panic!("uncut fetch budget did not converge within four renders");
}

fn plain(output: &impl Serialize, text: String) -> Rendered {
    Rendered {
        structured: serde_json::to_value(output).expect("tool outputs serialize"),
        text,
        enforce_max_tokens: false,
        pre_serialized_structured: false,
    }
}

fn branch_str(branch: SoftFallbackBranch) -> &'static str {
    match branch {
        SoftFallbackBranch::Vector => "vector",
        SoftFallbackBranch::Text => "text",
        SoftFallbackBranch::TextEdge => "text_edge",
        SoftFallbackBranch::GraphArm => "graph_arm",
    }
}

enum ParsedRef {
    Logical(String),
    Unsupported,
    Malformed,
}

fn parse_ref(reference: &str) -> ParsedRef {
    match IdSpace::parse(reference) {
        Some(id) if id.space == IdSpaceKind::Logical => {
            if id.value.is_empty() || id.value.contains('\0') {
                ParsedRef::Malformed
            } else {
                ParsedRef::Logical(id.value)
            }
        }
        Some(_) => ParsedRef::Unsupported,
        None => ParsedRef::Malformed,
    }
}

fn bytes_over(whole_tokens: u64, max_tokens: u32) -> usize {
    let over = whole_tokens.saturating_sub(u64::from(max_tokens));
    usize::try_from(over.saturating_mul(4)).unwrap_or(usize::MAX)
}

// ------------------------------------------------------------------- tools

pub(crate) async fn list_stores(ctx: &Ctx<'_>, arguments: Map<String, Value>) -> Outcome {
    let args: ListStoresArgs = parse(arguments)?;
    let default = ctx.session.default_store();
    let stores: Vec<StoreRow> = ctx
        .shared
        .registry
        .listing()
        .into_iter()
        .map(|row| StoreRow {
            default: default.as_deref() == Some(row.name.as_str()),
            readiness: match row.readiness {
                "opening" => Readiness::Opening,
                "reopening" => Readiness::Reopening,
                "ready" => Readiness::Ready,
                "draining" => Readiness::Draining,
                "failed" => Readiness::Failed,
                _ => Readiness::Closed,
            },
            open: row.open,
            name: row.name,
        })
        .collect();
    let hints: Vec<_> = if hints::enabled(args.hints, ctx.shared.config.hints) {
        hints::default_store_set(default.as_deref()).into_iter().collect()
    } else {
        Vec::new()
    };
    let mut text = format!(
        "stores: {} default={}",
        stores.len(),
        serde_json::to_string(&default).expect("default serializes")
    );
    hints::render(&hints, &mut text);
    for row in &stores {
        let readiness = serde_json::to_value(row.readiness).expect("serializes");
        text.push_str(&format!(
            "\n{} open={} readiness={}{}",
            shape::quote(&row.name),
            row.open,
            readiness.as_str().unwrap_or("closed"),
            if row.default { " default" } else { "" }
        ));
    }
    Ok(plain(&ListStoresOutput { default_store: default.into(), stores, hints }, text))
}

pub(crate) async fn use_store(ctx: &Ctx<'_>, arguments: Map<String, Value>) -> Outcome {
    let args: UseStoreArgs = parse(arguments)?;
    ctx.shared.registry.ensure_slot(&args.store)?;
    ctx.session.set_default_store(&args.store);
    let text = format!("default store: {}", shape::quote(&args.store));
    Ok(plain(&UseStoreOutput { store: args.store }, text))
}

struct OrientRead {
    visibility: VisibilityStateV1,
    vector_coverage: CoverageOut,
    projections: Vec<ProjectionRow>,
    status: ProjectionStatusOut,
    readiness: EmbeddingReadinessOut,
    catalog: CatalogV1,
}

fn render_orient(output: &OrientOutput) -> String {
    let mut text = format!(
        "orient store={} epoch={} validity_instant={}",
        shape::quote(&output.envelope.store),
        output.envelope.epoch,
        output.envelope.validity_instant,
    );
    append_state_header(&mut text, output.envelope.state.as_ref());
    text.push_str(&format!(
        " tokens={}/{}{}",
        output.envelope.budget.used_tokens,
        output.envelope.budget.max_tokens,
        if output.envelope.budget.cut { " cut" } else { "" }
    ));
    text.push_str(&format!(
        "\nnot_in_this_release={}",
        serde_json::to_string(&output.not_in_this_release).expect("closed words serialize")
    ));
    for entry in &output.envelope.degradation {
        text.push_str(&format!("\ndegraded: {} {}", entry.arm, entry.reason));
    }
    for projection in &output.projections {
        let dense = output.projection_status.projections.iter().find(|entry| {
            entry.entity_class == projection.entity_class && entry.name == projection.name
        });
        text.push_str(&format!(
            "\nprojection {} class={} roles={} fts={} vector={}",
            shape::quote(&projection.name),
            projection.entity_class,
            projection.roles.join(","),
            projection.fts,
            projection.vector
        ));
        if let Some(dense) = dense {
            text.push_str(&format!(" dense={}", dense.dense_readiness));
        }
    }
    // Status rows remain explicit if a hosted registry changes between reads.
    for status in &output.projection_status.projections {
        if !output.projections.iter().any(|projection| {
            projection.entity_class == status.entity_class && projection.name == status.name
        }) {
            text.push_str(&format!(
                "\nprojection {} class={} dense={}",
                shape::quote(&status.name),
                status.entity_class,
                status.dense_readiness
            ));
        }
    }
    text.push_str(&format!(
        "\nembedding: state={} usable_embedder={} pending={} affected_kinds={}",
        output.embedding_readiness.state,
        output.embedding_readiness.usable_embedder,
        output.embedding_readiness.pending_count,
        serde_json::to_string(&output.embedding_readiness.affected_kinds)
            .expect("strings serialize")
    ));
    text.push_str(&format!(
        "\nruntime_embedder: available={} reason={}\nvector_unsupported_kinds={}",
        output.projection_status.runtime_embedder_available,
        output.projection_status.runtime_unavailability_reason,
        serde_json::to_string(&output.projection_status.vector_unsupported_kinds)
            .expect("strings serialize")
    ));
    text.push_str(&format!(
        "\ncoverage: {}",
        serde_json::to_string(&output.vector_coverage).expect("coverage serializes")
    ));
    text.push_str(&format!(
        "\nkinds: {}",
        serde_json::to_string(&output.kinds).expect("kinds serialize")
    ));
    text.push_str(&format!(
        "\ncounts: {}",
        serde_json::to_string(&output.counts).expect("counts serialize")
    ));
    if let Some(schema) = &output.schema {
        text.push_str(&format!(
            "\nedge_kinds: {}",
            serde_json::to_string(&schema.edge_kinds).expect("edge_kinds serialize")
        ));
        text.push_str(&format!(
            "\nproperty_keys: {}",
            serde_json::to_string(&schema.property_keys).expect("property_keys serialize")
        ));
    }
    text
}

pub(crate) async fn orient(ctx: &Ctx<'_>, arguments: Map<String, Value>) -> Outcome {
    let args: OrientArgs = parse(arguments)?;
    let store = resolve_store(ctx, args.store.as_deref())?;
    let validity_instant = now_secs();
    let (answered, read) = ctx
        .run(&store, |engine| {
            let visibility = read::visibility_state(engine)?;
            let mut projections: Vec<ProjectionRow> = read::projections(engine)?
                .into_iter()
                .map(|spec| ProjectionRow {
                    entity_class: spec.entity_class.as_str().to_string(),
                    roles: spec.roles.iter().map(|role| role.as_str().to_string()).collect(),
                    fts: spec.fts.is_some(),
                    vector: spec.vector.is_some(),
                    name: spec.name,
                })
                .collect();
            projections.sort_by(|left, right| {
                (&left.entity_class, &left.name).cmp(&(&right.entity_class, &right.name))
            });
            let status = read::projection_status(engine)?;
            let mut status_projections: Vec<ProjectionDenseRow> = status
                .projections
                .into_iter()
                .map(|entry| ProjectionDenseRow {
                    entity_class: entry.entity_class.as_str().to_string(),
                    name: entry.name,
                    dense_readiness: entry.dense_readiness.as_str().to_string(),
                })
                .collect();
            status_projections.sort_by(|left, right| {
                (&left.entity_class, &left.name).cmp(&(&right.entity_class, &right.name))
            });
            let readiness = read::embedding_readiness(engine)?;
            let catalog = read::catalog(engine)?;
            Ok(OrientRead {
                visibility,
                vector_coverage: CoverageOut::from(&status.vector_coverage),
                projections,
                status: ProjectionStatusOut {
                    runtime_embedder_available: status.runtime_embedder_available,
                    runtime_unavailability_reason: status
                        .runtime_unavailability_reason
                        .as_str()
                        .to_string(),
                    projections: status_projections,
                    vector_unsupported_kinds: status.vector_unsupported_kinds,
                },
                readiness: EmbeddingReadinessOut {
                    state: readiness.state.as_str().to_string(),
                    usable_embedder: readiness.usable_embedder,
                    pending_count: readiness.pending_count,
                    affected_kinds: readiness.affected_kinds,
                },
                catalog,
            })
        })
        .await?;
    let state = state_for(ctx, &answered, &read.visibility);
    let max_tokens = ctx.shared.config.default_max_tokens;
    let kinds_exact = read.catalog.kinds_complete && !read.catalog.time_capped;
    let counts_exact = read.catalog.namespace_counts.nodes_exact
        && read.catalog.namespace_counts.edges_exact
        && read.catalog.namespace_counts.operational_state_exact
        && read.catalog.namespace_counts.operational_mutations_exact
        && !read.catalog.time_capped;
    let kinds = CatalogKindsOut {
        status: if kinds_exact { CatalogStatusWord::Available } else { CatalogStatusWord::Partial },
        exact: kinds_exact,
        time_capped: read.catalog.time_capped,
        items: read
            .catalog
            .kinds
            .into_iter()
            .map(|k| CatalogKindCountOut {
                kind: k.kind,
                name_complete: k.name_complete,
                count: k.count,
                exact: k.exact,
            })
            .collect(),
    };
    let counts = CatalogCountsOut {
        status: if counts_exact {
            CatalogStatusWord::Available
        } else {
            CatalogStatusWord::Partial
        },
        exact: counts_exact,
        nodes: read.catalog.namespace_counts.nodes,
        edges: read.catalog.namespace_counts.edges,
        operational_state_entries: read.catalog.namespace_counts.operational_state_entries,
        operational_mutation_entries: read.catalog.namespace_counts.operational_mutation_entries,
        nodes_exact: read.catalog.namespace_counts.nodes_exact,
        edges_exact: read.catalog.namespace_counts.edges_exact,
        operational_state_exact: read.catalog.namespace_counts.operational_state_exact,
        operational_mutations_exact: read.catalog.namespace_counts.operational_mutations_exact,
    };
    let include_schema = args.include_schema.unwrap_or(false);
    let schema = if include_schema {
        let edge_kinds_exact = read.catalog.edge_kinds_complete && !read.catalog.time_capped;
        let property_keys_exact = read.catalog.property_keys_complete && !read.catalog.time_capped;
        Some(OrientSchemaOut {
            edge_kinds: CatalogKindsOut {
                status: if edge_kinds_exact {
                    CatalogStatusWord::Available
                } else {
                    CatalogStatusWord::Partial
                },
                exact: edge_kinds_exact,
                time_capped: read.catalog.time_capped,
                items: read
                    .catalog
                    .edge_kinds
                    .into_iter()
                    .map(|k| CatalogKindCountOut {
                        kind: k.kind,
                        name_complete: k.name_complete,
                        count: k.count,
                        exact: k.exact,
                    })
                    .collect(),
            },
            property_keys: CatalogPropertyKeysOut {
                status: if property_keys_exact {
                    CatalogStatusWord::Available
                } else {
                    CatalogStatusWord::Partial
                },
                exact: property_keys_exact,
                time_capped: read.catalog.time_capped,
                items: read
                    .catalog
                    .property_keys
                    .into_iter()
                    .map(|p| CatalogPropertyKeyOut {
                        entity_class: p.entity_class.as_str().to_string(),
                        key: p.key,
                        name_complete: p.name_complete,
                        declared_filterable: p.declared_filterable,
                        declared_searchable: p.declared_searchable,
                    })
                    .collect(),
            },
        })
    } else {
        None
    };
    let output = OrientOutput {
        vector_coverage: read.vector_coverage,
        envelope: envelope(
            &answered.store,
            answered.epoch,
            validity_instant,
            state,
            vec![],
            max_tokens,
        ),
        projections: read.projections,
        projection_status: read.status,
        embedding_readiness: read.readiness,
        kinds,
        counts,
        schema,
        not_in_this_release: ["verdict"],
    };
    Ok(finish(&output, render_orient(&output), max_tokens, false)
        .0
        .without_max_tokens_enforcement())
}

struct SearchRun {
    hits: Vec<SearchHit>,
    /// One per hit (the engine sidecar); `search_page` rejects a mismatch.
    snippets: Vec<SnippetV1>,
    explanation: Option<Explanation>,
    soft_fallback: Option<SoftFallbackBranch>,
    degradations: Vec<ArmDegradation>,
    grouping: Option<GroupingDiagnostics>,
    ce_observations: Option<CeObservations>,
    projection_cursor: u64,
}

impl SearchRun {
    fn from_result(result: SearchResult) -> Self {
        Self {
            hits: result.results,
            snippets: result.snippets.unwrap_or_default(),
            explanation: result.explanation,
            soft_fallback: result.soft_fallback.map(|fallback| fallback.branch),
            degradations: result.degradations,
            grouping: result.grouping,
            ce_observations: result.ce_observations,
            projection_cursor: result.projection_cursor,
        }
    }
}

/// The `degradation` list of a search answer, before canonical ordering.
fn search_degradations(
    mode: SearchMode,
    run: &SearchRun,
    embedder_usable: bool,
    has_query_vector: bool,
) -> Vec<Degradation> {
    let mut degradation = Vec::new();
    if mode == SearchMode::Hybrid {
        if let Some(branch) = run.soft_fallback {
            degradation.push(Degradation {
                arm: branch_str(branch).to_string(),
                reason: "soft_fallback".to_string(),
            });
        }
        if !embedder_usable && !has_query_vector {
            degradation.push(Degradation {
                arm: "vector".to_string(),
                reason: "embedder_unavailable".to_string(),
            });
        }
        degradation.extend(run.degradations.iter().map(|entry| Degradation {
            arm: branch_str(entry.arm).to_string(),
            reason: entry.reason.as_str().to_string(),
        }));
    }
    degradation
}

fn search_filter(canonical: &CanonicalSearch) -> Option<SearchFilter> {
    let any = canonical.kind.is_some()
        || canonical.source_type.is_some()
        || canonical.status.is_some()
        || canonical.created_after.is_some()
        || !canonical.attributes.is_empty()
        || !canonical.property_predicates.is_empty();
    if !any {
        return None;
    }
    let mut filter = SearchFilter::default();
    filter.kind = canonical.kind.clone();
    filter.source_type = canonical.source_type.clone();
    filter.status = canonical.status.clone();
    filter.created_after = canonical.created_after;
    filter.attributes = canonical.attributes.clone();
    filter.property_predicates = to_sdk_predicates(&canonical.property_predicates);
    Some(filter)
}

fn trace_out(explanation: &Explanation, include_timings: bool) -> TraceOut {
    let trace = &explanation.trace;
    TraceOut {
        query_chars: trace.query_chars,
        k: trace.k,
        rerank_depth: trace.rerank_depth,
        pool_n: trace.pool_n,
        alpha: trace.alpha,
        use_graph_arm: trace.use_graph_arm,
        recency: trace.recency,
        embedder_id: trace.embedder_id.clone(),
        ce_active: trace.ce_active,
        vector_hits: trace.vector_hits,
        text_hits: trace.text_hits,
        graph_hits: trace.graph_hits,
        dropped_edge_hits: trace.dropped_edge_hits,
        timings_ms: include_timings
            .then_some(trace.timings_ms)
            .flatten()
            .map(QueryTimingsOut::from),
        graph_frontier: trace.graph_frontier.map(GraphFrontierStatsOut::from),
    }
}

fn per_hit_out(reference: &str, explain: &PerHitExplain) -> PerHitOut {
    PerHitOut {
        reference: reference.to_string(),
        arm: branch_str(explain.arm).to_string(),
        vector_rank: explain.vector_rank,
        text_rank: explain.text_rank,
        graph_rank: explain.graph_rank,
        fused_score: explain.fused_score,
        ce_score: explain.ce_score,
        blended: explain.blended,
    }
}

fn render_search(output: &SearchOutput) -> String {
    let mode = match output.mode {
        ModeWord::Text => "text",
        ModeWord::Hybrid => "hybrid",
    };
    let common_kind = output
        .results
        .first()
        .map(|hit| hit.kind.as_str())
        .filter(|kind| output.results.iter().all(|hit| hit.kind == *kind));
    let mut text = format!(
        "search store={} epoch={} validity_instant={} mode={} hits={} completeness={}",
        shape::quote(&output.envelope.store),
        output.envelope.epoch,
        output.envelope.validity_instant,
        mode,
        output.results.len(),
        output.completeness.as_str(),
    );
    if let Some(kind) = common_kind {
        text.push_str(&format!(" kind={}", shape::quote(kind)));
    }
    if let Some(handle) = &output.continuation {
        text.push_str(&format!(" continuation={handle}"));
    }
    if let Some(exact) = output.continuation_exact {
        text.push_str(&format!(" continuation_exact={exact}"));
    }
    text.push_str(&format!(" response_id={}", output.response_id));
    if let Some(frozen) = &output.frozen_context {
        text.push_str(&format!(" frozen_context={frozen}"));
    }
    append_state_header(&mut text, output.envelope.state.as_ref());
    text.push_str(&format!(
        " tokens={}/{}{}",
        output.envelope.budget.used_tokens,
        output.envelope.budget.max_tokens,
        if output.envelope.budget.cut { " cut" } else { "" }
    ));
    for entry in &output.envelope.degradation {
        text.push_str(&format!("\ndegraded: {} {}", entry.arm, entry.reason));
    }
    hints::render(&output.hints, &mut text);
    let per_hit = match &output.explanation {
        Some(ExplanationOut::Detail { per_hit, .. }) => Some(per_hit),
        _ => None,
    };
    for (index, hit) in output.results.iter().enumerate() {
        text.push_str(&format!(
            "\n{} arm={} score={:.3}",
            shape::quote(&hit.reference),
            hit.arm,
            hit.score
        ));
        if let Some(ce) = hit.ce_score {
            text.push_str(&format!(" ce={ce:.3}"));
        }
        if hit.snippet_anchor != "whole" {
            text.push_str(&format!(" anchor={}", hit.snippet_anchor));
        }
        if hit.snippet_cut {
            text.push_str(" cut");
        }
        if common_kind.is_none() {
            text.push_str(&format!(" kind={}", shape::quote(&hit.kind)));
        }
        if let Some(source) = &hit.source_id {
            text.push_str(&format!(" src={}", shape::quote(source)));
        }
        if let Some(ranges) = &hit.highlights {
            let ranges = if ranges.is_empty() {
                "[]".into()
            } else {
                ranges
                    .iter()
                    .map(|(start, end)| format!("{start}-{end}"))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            text.push_str(&format!(" hl={ranges}"));
        }
        if let Some(extent) = hit.scored_bytes {
            text.push_str(&format!(" scored_bytes={extent}"));
        }
        if let Some(rev) = &hit.artifact_revision_id {
            text.push_str(&format!(" rev={}", shape::quote(rev)));
        }
        if let Some(ev) = &hit.evidence_ref {
            text.push_str(&format!(" ev={}", shape::quote(ev)));
        }
        if let Some(props) = &hit.properties {
            text.push_str(&format!(
                " props={}",
                serde_json::to_string(props).expect("properties serialize")
            ));
        }
        if hit.properties_cut == Some(true) {
            text.push_str(" props_cut");
        }
        text.push_str(" | ");
        text.push_str(&hit.snippet.replace(['\r', '\n'], " "));
        if let Some(explain) = per_hit.and_then(|per_hit| per_hit.get(index)) {
            text.push_str(&format!(
                "\n  explain: {}",
                serde_json::to_string(explain).expect("explanation serializes")
            ));
        }
    }
    if let Some(explanation) = &output.explanation {
        let value = match explanation {
            ExplanationOut::Detail { trace, .. } => serde_json::json!({"trace": trace}),
            other => serde_json::to_value(other).expect("explanation serializes"),
        };
        text.push_str(&format!(
            "\nexplanation: {}",
            serde_json::to_string(&value).expect("explanation serializes")
        ));
    }
    if let Some(grouping) = &output.grouping {
        text.push_str(&format!(
            "\ngrouping: {}",
            serde_json::to_string(grouping).expect("grouping serializes")
        ));
    }

    text
}

/// Everything the search budget loop reads: the page as cut to snippets, and
/// the request facts that the handles and envelope are derived from.
pub(crate) struct SearchShape<'a> {
    pub(crate) store: &'a str,
    pub(crate) epoch: u64,
    pub(crate) validity_instant: i64,
    pub(crate) state: Option<StoreStateOut>,
    pub(crate) degradation: &'a [Degradation],
    pub(crate) max_tokens: u32,
    pub(crate) format: &'a str,
    pub(crate) canonical: &'a CanonicalSearch,
    pub(crate) canonical_json: &'a str,
    pub(crate) offset: usize,
    /// `(hit, write cursor, per-hit explanation)` in rank order.
    pub(crate) page: &'a [(Hit, u64, Option<PerHitOut>)],
    pub(crate) page_limit: usize,
    pub(crate) trace: Option<&'a TraceOut>,
    pub(crate) hosted: bool,
    pub(crate) frozen_context: Option<String>,
    pub(crate) hints: &'a SearchPlan,
}

/// A shaped search page: the response, its handles, how many hits it kept,
/// and how many times the budget loop rendered it.
pub(crate) struct Shaped {
    pub(crate) rendered: Rendered,
    pub(crate) response_id: String,
    pub(crate) continuation: Option<String>,
    pub(crate) kept: usize,
    #[cfg(feature = "test-seams")]
    pub(crate) iterations: usize,
}

/// The search budget loop: render the page and drop trailing hits until the
/// whole response fits `max_tokens` or nothing is left. Pure and synchronous.
pub(crate) fn shape_search_page(input: &SearchShape<'_>) -> Shaped {
    let SearchShape {
        store,
        epoch,
        validity_instant,
        ref state,
        degradation,
        max_tokens,
        format,
        canonical,
        canonical_json,
        offset,
        page,
        page_limit,
        trace,
        hosted,
        ref frozen_context,
        hints,
    } = *input;
    let mode = canonical.search_mode();
    let page_hits = page.len();
    let mut kept = page.len();
    #[cfg(feature = "test-seams")]
    let mut iterations = 0;
    let mut with_hints = true;
    loop {
        #[cfg(feature = "test-seams")]
        {
            iterations += 1;
        }
        let cut = kept < page.len();
        let continuation = shape::next_offset(offset, kept, page_hits, page_limit, MAX_RANKED)
            .map(|next| shape::handle('c', epoch, &[store, canonical_json, &next.to_string()]));
        let membership = match mode {
            SearchMode::Hybrid => {
                let records: Vec<_> = page[..kept]
                    .iter()
                    .map(|(hit, cursor, _)| (hit.reference.as_str(), cursor))
                    .collect();
                serde_json::to_string(&records).expect("response membership serializes")
            }
            SearchMode::Text => {
                let refs: Vec<_> =
                    page[..kept].iter().map(|(hit, _, _)| hit.reference.as_str()).collect();
                refs.join("\n")
            }
        };
        let response_id =
            shape::handle('r', epoch, &[store, canonical_json, &offset.to_string(), &membership]);
        let explanation = canonical.explain.then(|| match (trace, mode) {
            (Some(trace), SearchMode::Hybrid) => ExplanationOut::Detail {
                trace: trace.clone(),
                per_hit: page[..kept]
                    .iter()
                    .filter_map(|(_, _, explain)| explain.clone())
                    .collect(),
            },
            _ => ExplanationOut::Unavailable {
                status: UnavailableWord::Unavailable,
                reason: if mode == SearchMode::Text { "text_mode" } else { "not_returned" }
                    .to_string(),
            },
        });
        let output = SearchOutput {
            envelope: envelope(
                store,
                epoch,
                validity_instant,
                state.clone(),
                degradation.to_vec(),
                max_tokens,
            ),
            mode: match mode {
                SearchMode::Text => ModeWord::Text,
                SearchMode::Hybrid => ModeWord::Hybrid,
            },
            response_id: response_id.clone(),
            results: page[..kept].iter().map(|(hit, _, _)| hit.clone()).collect(),
            completeness: shape::completeness(
                kept,
                page_hits,
                page_limit,
                cut,
                !degradation.is_empty(),
            ),
            verdict: None,
            continuation: continuation.clone(),
            continuation_exact: hosted.then_some(false),
            frozen_context: frozen_context.clone(),
            explanation,
            grouping: None,
            hints: if with_hints {
                hints.emit(page, kept, continuation.as_deref(), cut, max_tokens)
            } else {
                Vec::new()
            },
        };
        let text = render_search(&output);
        let (rendered, whole) = finish(&output, text, max_tokens, cut);
        let fits = whole_for_format(&rendered, whole, format) <= u64::from(max_tokens);
        if kept == 0 && with_hints && hints.is_enabled() && (!fits || !page.is_empty()) {
            // Hints are advisory: they never cost the page every hit (which
            // would also end its continuation chain) nor push an empty page
            // over max_tokens. Shape the page again without them.
            with_hints = false;
            kept = page.len();
            continue;
        }
        if fits || kept == 0 {
            return Shaped {
                rendered,
                response_id,
                continuation,
                kept,
                #[cfg(feature = "test-seams")]
                iterations,
            };
        }
        kept -= 1;
    }
}

/// The shaped hits of a search run from `offset`: each hit with its engine
/// snippet (EP-17), cursor, explanation, and optional frozen evidence metadata.
fn search_page(
    run: &SearchRun,
    evidence: Option<&[EvidenceSidecarEntryV1]>,
    per_hit: &[Option<&PerHitExplain>],
    offset: usize,
    highlights: bool,
    include_properties: bool,
) -> Result<Vec<(Hit, u64, Option<PerHitOut>)>, ToolError> {
    // The engine returns one snippet per hit when asked; anything else is an
    // engine/adapter mismatch, not a page to shorten.
    if run.snippets.len() != run.hits.len() {
        return Err(ToolError::internal());
    }
    if let Some(entries) = evidence {
        if entries.len() != run.hits.len() {
            return Err(ToolError::internal());
        }
    }
    Ok(run
        .hits
        .iter()
        .enumerate()
        .zip(&run.snippets)
        .zip(per_hit.iter().copied())
        .skip(offset)
        .map(|(((index, hit), snippet), explain)| {
            let reference = hit.id.to_prefixed();
            let per_hit = explain.map(|explain| per_hit_out(&reference, explain));
            let (evidence_ref, artifact_revision_id) = evidence
                .and_then(|entries| entries.get(index))
                .map(|entry| {
                    (
                        Some(entry.evidence_ref.as_str().to_string()),
                        Some(entry.artifact_revision_id.clone()),
                    )
                })
                .unwrap_or((None, None));
            let (properties, properties_cut) =
                shape::bound_properties(hit.properties.as_ref(), include_properties);
            (
                Hit {
                    scored_bytes: snippet.scored_bytes,
                    reference,
                    kind: hit.kind.clone(),
                    snippet: snippet.text.clone(),
                    snippet_cut: snippet.cut,
                    snippet_anchor: snippet.anchor.as_str().to_string(),
                    highlights: highlights.then(|| snippet.highlights.clone()),
                    source_id: hit.source_id.clone(),
                    score: hit.score,
                    arm: branch_str(hit.branch).to_string(),
                    ce_score: hit.ce_score,
                    evidence_ref,
                    artifact_revision_id,
                    properties,
                    properties_cut,
                },
                hit.write_cursor,
                per_hit,
            )
        })
        .collect())
}

struct SearchExecData {
    visibility: VisibilityStateV1,
    run: SearchRun,
    frozen: Option<(FrozenReadContextV1, Vec<EvidenceSidecarEntryV1>)>,
}

enum SearchExecOutcome {
    Ok(Box<SearchExecData>),
    Drifted,
}

struct GroupedExecData {
    pre_vis: VisibilityStateV1,
    post_vis: VisibilityStateV1,
    run: SearchRun,
    frozen: Option<(FrozenReadContextV1, Vec<EvidenceSidecarEntryV1>)>,
}

enum GroupedExecOutcome {
    Ok(Box<GroupedExecData>),
    Drifted,
}

fn continuation_stale(policy: &StorePolicy) -> ToolError {
    if policy.scope.is_unscoped() {
        ToolError::stale_handle("continuation")
    } else {
        ToolError::not_found()
    }
}

fn reject_unsupported_ce(args: &SearchArgs) -> Result<(), ToolError> {
    if let Some(windows) = &args.ce_windows {
        if !(1..=4).contains(&windows.max_windows) || !(1..=160).contains(&windows.max_total_pairs)
        {
            return Err(ToolError::bad_argument("bounded CE window controls require SDK routes; max_windows 1..=4 and max_total_pairs 1..=160"));
        }
    }
    if args.ce_observations == Some(true) || args.ce_windows.is_some() {
        return Err(ToolError::bad_argument("CE observations/window reranking require SDK ordinary, frozen or evidence search; MCP search exposes no CE depth/pool controls"));
    }
    Ok(())
}

/// Fixed-100 grouped MCP search and exact-identity continuation replay
/// (`40b-continuation-lock.md`, `40b-binding-byte-ledger.md`).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn search_grouped(
    ctx: &Ctx<'_>,
    store: String,
    policy: Arc<StorePolicy>,
    max_tokens: u32,
    canonical: CanonicalSearch,
    collapse_opts: CollapseOptions,
    offset: usize,
    validity_instant: i64,
    continued_epoch: Option<u64>,
    freeze_req: bool,
    reused_frozen: Option<(String, FrozenEntry)>,
    replay_lease: Option<Arc<GroupedStateLease>>,
    caller_highlights: bool,
    caller_hints: Option<bool>,
    include_timings: bool,
) -> Outcome {
    // Fast-fail BEFORE acquiring store / cloning canonical / running engine if borrowed
    // request ID or live `canonical` + clone / `canonical_json` exceeds the shared 16 MiB envelope.
    if ctx.request_id_json_bytes.is_none() {
        return Err(ToolError::bad_argument(
            "the grouped search response exceeds the 16 MiB request envelope",
        ));
    }
    let canonical_bytes = canonical_search_owned_bytes(&canonical);
    let replay_lease_bytes = replay_lease.as_ref().map_or(0, |lease| lease.charged_bytes());
    let Some(canonical_json_len) = count_json_bytes_bounded(&canonical, GROUPED_ENVELOPE_BYTES)
    else {
        return Err(ToolError::bad_argument(
            "the grouped search response exceeds the 16 MiB request envelope",
        ));
    };
    if !check_grouped_intermediate_phase(
        canonical_bytes.saturating_add(replay_lease_bytes),
        canonical_bytes.max(canonical_json_len),
        GROUPED_OUTPUT_SCRATCH_BYTES,
    ) {
        return Err(ToolError::bad_argument(
            "the grouped search response exceeds the 16 MiB request envelope",
        ));
    }

    // On continuation replay of a frozen/evidence grouped route, authenticate original
    // frozen authority and query-vector digest from session BEFORE hitting the engine.
    let (reused_frozen, is_replay) = match &replay_lease {
        Some(lease) => {
            let current_qv_digest = canonical.query_vector.as_ref().map(|qv| qv.vector_digest);
            if lease.state.query_vector_sha256 != current_qv_digest {
                return Err(continuation_stale(&policy));
            }
            let replayed_frozen = match &lease.state.frozen_handle {
                Some(fh) => {
                    let entry = ctx
                        .session
                        .frozen_context(&store, &policy.scope_key, fh)
                        .ok_or_else(|| continuation_stale(&policy))?;
                    let digest = compute_frozen_token_digest(&entry.context);
                    if lease.state.frozen_token_digest != Some(digest) {
                        return Err(continuation_stale(&policy));
                    }
                    Some((fh.clone(), entry))
                }
                None => None,
            };
            (replayed_frozen, true)
        }
        None => (reused_frozen, false),
    };

    let mode = canonical.search_mode();
    let guard = ctx.acquire(&store, ctx.deadline()).await?;
    if continued_epoch.is_some_and(|epoch| epoch != guard.epoch) {
        return Err(continuation_stale(&policy));
    }
    let telemetry = guard.info.telemetry;
    let page_limit = canonical.limit.min(MAX_RANKED.saturating_sub(offset));
    let view = ReadView {
        include_superseded: canonical.include_superseded,
        include_inactive: canonical.include_inactive,
        valid_as_of: Some(validity_instant),
        ..ReadView::default()
    };
    let request = canonical.clone();
    // Freeze effective explain/telemetry extraction behavior with the canonical route.
    let canonical_explain = replay_lease
        .as_ref()
        .map_or(request.explain || telemetry, |lease| lease.state.canonical_explain);

    // Fix canonical engine snippet options on BOTH initial and replay: validated server
    // snippet byte/head limits, max_windows=1, highlights=true, max_point_queries=100.
    let mut snippet_options = SnippetOptions::default();
    snippet_options.max_bytes = ctx.shared.config.snippet_bytes;
    snippet_options.max_windows = 1;
    snippet_options.head_bytes = ctx.shared.config.snippet_head_bytes();
    snippet_options.highlights = true;
    snippet_options.max_point_queries = MAX_RANKED as u8;
    let snippet_for_fallback = snippet_options;
    let snippet = Some(snippet_options);

    let started_limit = ctx.run_limit();
    let hooks = ctx.shared.hooks.clone();
    let existing_frozen = reused_frozen.as_ref().map(|(_, entry)| entry.clone());
    let (answered, exec) = bridge::call(
        guard,
        started_limit,
        &ctx.cancel,
        ctx.progress.as_ref(),
        &ctx.shared.hooks,
        move |engine| {
            let pre_vis = read::visibility_state(engine)?;
            if freeze_req || existing_frozen.is_some() {
                let frozen_ctx = match existing_frozen {
                    Some(entry) => entry.context,
                    None => {
                        let rc =
                            ReadContextV1::new(view, search_filter(&request).unwrap_or_default())?;
                        engine.freeze_read_context(&rc)?
                    }
                };
                hooks.before_search(mode == SearchMode::Hybrid);
                let mut ev_req =
                    EvidenceSearchRequestV1::new(request.query.clone(), frozen_ctx.clone())
                        .with_limit(MAX_RANKED as u32)
                        .with_explain(canonical_explain);
                ev_req.collapse = Some(collapse_opts);
                if let Some(qv) = &request.query_vector {
                    ev_req = ev_req.with_query_vector(qv.to_sdk_input());
                }
                let mut ev_res = match engine.search_with_evidence(&ev_req) {
                    Ok(res) => res,
                    Err(err) if is_state_drifted(&err) => {
                        return Ok(GroupedExecOutcome::Drifted);
                    }
                    Err(err) if err.kind() == fathomdb_sdk::ErrorKind::Evidence => {
                        if probe_frozen_search_drift(
                            engine,
                            &ev_req.query,
                            &frozen_ctx,
                            ev_req.use_graph_arm,
                        ) {
                            return Ok(GroupedExecOutcome::Drifted);
                        }
                        return Err(err);
                    }
                    Err(err) => return Err(err),
                };
                if ev_res.search_result.snippets.is_none() {
                    let synthesized: Vec<SnippetV1> = ev_res
                        .search_result
                        .results
                        .iter()
                        .map(|hit| snippet_for(&hit.body, &[], &snippet_for_fallback))
                        .collect();
                    ev_res.search_result.snippets = Some(synthesized);
                }
                let post_vis = read::visibility_state(engine)?;
                return Ok(GroupedExecOutcome::Ok(Box::new(GroupedExecData {
                    pre_vis,
                    post_vis,
                    run: SearchRun::from_result(ev_res.search_result),
                    frozen: Some((frozen_ctx, ev_res.evidence)),
                })));
            }

            let result = match mode {
                SearchMode::Text => {
                    let mut options = TextSearchOptions::default();
                    options.collapse = Some(collapse_opts);
                    options.filter = search_filter(&request);
                    options.view = view;
                    options.limit = MAX_RANKED;
                    options.snippet = snippet;
                    hooks.before_search(false);
                    engine.search_text_only(&request.query, options)?
                }
                SearchMode::Hybrid => {
                    let mut options = SearchOptions::default();
                    options.collapse = Some(collapse_opts);
                    options.filter = search_filter(&request).map(SearchFilterArg::Search);
                    options.explain = canonical_explain;
                    options.view = view;
                    options.limit = MAX_RANKED;
                    options.snippet = snippet;
                    options.query_vector =
                        request.query_vector.as_ref().map(CanonicalQueryVector::to_sdk_input);
                    hooks.before_search(true);
                    engine.search(&request.query, options)?
                }
            };
            let post_vis = read::visibility_state(engine)?;
            Ok(GroupedExecOutcome::Ok(Box::new(GroupedExecData {
                pre_vis,
                post_vis,
                run: SearchRun::from_result(result),
                frozen: None,
            })))
        },
    )
    .await?;

    let (pre_vis, post_vis, mut run, frozen_res) = match exec {
        GroupedExecOutcome::Drifted => {
            return Err(if is_replay {
                continuation_stale(&policy)
            } else {
                ToolError::state_drift()
            });
        }
        GroupedExecOutcome::Ok(data) => (data.pre_vis, data.post_vis, data.run, data.frozen),
    };

    // 1. Complete pre/post VisibilityStateV1 equality on BOTH ordinary and frozen paths.
    if !visibility_exact_eq(&pre_vis, &post_vis) {
        return Err(if is_replay { continuation_stale(&policy) } else { ToolError::state_drift() });
    }

    // 2. Engine-minted grouping witness check: NEVER accept None or fall back to physical-only!
    let Some(fresh_grouping) = run.grouping.as_ref() else {
        return Err(if is_replay { continuation_stale(&policy) } else { ToolError::state_drift() });
    };
    if let Some(lease) = &replay_lease {
        if !visibility_exact_eq(&pre_vis, &lease.state.visibility)
            || !visibility_exact_eq(&post_vis, &lease.state.visibility)
            || !lease.state.grouping.same_grouped_sequence(fresh_grouping)
            || run.hits.len() != lease.state.total_hits
        {
            return Err(continuation_stale(&policy));
        }
    } else if !fresh_grouping.same_grouped_sequence(fresh_grouping) {
        // Initial grouped-list admission refuses when witness is None (e.g. EvidenceGraph
        // partition drift), WITHOUT globally invalidating any existing frozen_context!
        return Err(ToolError::state_drift());
    }

    // 3. Canonical degradations and full server-private streaming stable material commitment.
    let degradation = shape::canonical_degradation(search_degradations(
        mode,
        &run,
        answered.info.embedder_usable,
        canonical.query_vector.is_some(),
    ));
    let evidence_entries_ref = frozen_res.as_ref().map(|(_, entries)| entries.as_slice());
    let material = compute_stable_material(
        &run.hits,
        &run.snippets,
        fresh_grouping,
        run.projection_cursor,
        run.soft_fallback,
        &run.degradations,
        &degradation,
        run.explanation.as_ref(),
        run.ce_observations.as_ref(),
        evidence_entries_ref,
    )?;

    if let Some(lease) = &replay_lease {
        if material != lease.state.material {
            return Err(continuation_stale(&policy));
        }
    }

    // 4. Phase A -> B byte admission check while full run bodies and live `canonical` are live.
    let retained_run_bytes = search_run_owned_bytes(
        &run.hits,
        &run.snippets,
        run.explanation.as_ref(),
        &run.degradations,
        run.grouping.as_ref(),
        run.ce_observations.as_ref(),
        evidence_entries_ref,
    );
    let retained_run_and_canonical =
        retained_run_bytes.saturating_add(canonical_bytes).saturating_add(replay_lease_bytes);

    let total_hits = run.hits.len();
    let grouping_out = GroupingOut::from(fresh_grouping);
    let trace = run.explanation.as_ref().map(|ex| trace_out(ex, include_timings));
    let query_id = match (&run.explanation, telemetry && mode == SearchMode::Hybrid) {
        (Some(explanation), true) if explanation.correlation_id.starts_with('q') => {
            Some(explanation.correlation_id.clone())
        }
        _ => None,
    };

    // 5. Authenticate / preflight immutable original engine-minted evidence refs on evidence
    //    routes. Defer `put_frozen_context` for newly minted handles until AFTER shaping and
    //    continuation admission succeed so a refused call never evicts an existing frozen context.
    let mut newly_minted_frozen: Option<(String, FrozenReadContextV1)> = None;
    let mut initial_state_exceeds_entry_cap = false;
    let (frozen_handle, fresh_frozen_token_digest, original_refs_for_initial, fresh_evidence) =
        match frozen_res {
            Some((frozen_ctx, entries)) => {
                let (handle, is_new_mint) = match &reused_frozen {
                    Some((h, _)) => (h.clone(), false),
                    None => (
                        shape::handle(
                            'f',
                            answered.epoch,
                            &[&store, &answered.policy.scope_key, &frozen_ctx.token],
                        ),
                        true,
                    ),
                };
                let token_digest = compute_frozen_token_digest(&frozen_ctx);
                if let Some(lease) = &replay_lease {
                    let Some(orig_refs) = &lease.state.original_evidence_refs else {
                        return Err(continuation_stale(&policy));
                    };
                    if orig_refs.len() != total_hits {
                        return Err(continuation_stale(&policy));
                    }
                    let expected_auth = compute_evidence_authority_digest(
                        &store,
                        &answered.policy.scope_key,
                        answered.epoch,
                        &handle,
                        orig_refs,
                    );
                    if lease.state.evidence_authority_digest != Some(expected_auth) {
                        return Err(continuation_stale(&policy));
                    }
                    (Some(handle), Some(token_digest), None, Some(entries))
                } else {
                    if is_new_mint {
                        newly_minted_frozen = Some((handle.clone(), frozen_ctx));
                    }
                    // Preflight `original_evidence_refs` bytes BEFORE cloning from `entries`.
                    let Some(planned_refs_bytes) = planned_original_evidence_refs_bytes(&entries)
                    else {
                        return Err(ToolError::bad_argument(
                            "the grouped search response exceeds the 16 MiB request envelope",
                        ));
                    };
                    let planned_state_bytes = std::mem::size_of::<GroupedStateLease>()
                        .saturating_add(visibility_owned_bytes(&post_vis))
                        .saturating_add(grouping_diag_owned_bytes(fresh_grouping))
                        .saturating_add(handle.len())
                        .saturating_add(DIGEST_SCRATCH_BYTES)
                        .saturating_add(planned_refs_bytes);
                    // Only allocate `orig_refs` if a continuation is even possible (`total_hits > 1`)
                    // and the entry fits both `1 MiB` and the shared `16 MiB` intermediate phase.
                    let orig_refs = if total_hits <= 1 {
                        None
                    } else if planned_state_bytes > MAX_GROUPED_ENTRY_BYTES {
                        initial_state_exceeds_entry_cap = true;
                        None
                    } else {
                        if !check_grouped_intermediate_phase(
                            retained_run_and_canonical,
                            planned_refs_bytes,
                            GROUPED_OUTPUT_SCRATCH_BYTES,
                        ) {
                            return Err(ToolError::bad_argument(
                                "the grouped search response exceeds the 16 MiB request envelope",
                            ));
                        }
                        Some(
                            entries
                                .iter()
                                .map(|e| e.evidence_ref.as_str().to_string())
                                .collect::<Vec<String>>(),
                        )
                    };
                    (Some(handle), Some(token_digest), orig_refs, Some(entries))
                }
            }
            None => (None, None, None, None),
        };

    // Build initial `GroupedState` (when a continuation is possible and fits <= 1 MiB).
    let new_grouped_state =
        if replay_lease.is_none() && total_hits > 1 && !initial_state_exceeds_entry_cap {
            let auth_digest = match (&frozen_handle, &original_refs_for_initial) {
                (Some(fh), Some(refs)) => Some(compute_evidence_authority_digest(
                    &store,
                    &answered.policy.scope_key,
                    answered.epoch,
                    fh,
                    refs,
                )),
                _ => None,
            };
            let state = GroupedState {
                visibility: post_vis.clone(),
                grouping: run.grouping.take().expect("grouping verified present"),
                material,
                canonical_explain,
                query_vector_sha256: canonical.query_vector.as_ref().map(|qv| qv.vector_digest),
                frozen_handle: frozen_handle.clone(),
                frozen_token_digest: fresh_frozen_token_digest,
                original_evidence_refs: original_refs_for_initial,
                evidence_authority_digest: auth_digest,
                total_hits,
            };
            if state.owned_bytes() > MAX_GROUPED_ENTRY_BYTES {
                initial_state_exceeds_entry_cap = true;
                None
            } else {
                Some(state)
            }
        } else {
            None
        };

    let new_state_live_bytes = new_grouped_state.as_ref().map_or(0, GroupedState::owned_bytes);
    let grouped_state_bytes = match (&replay_lease, &new_grouped_state) {
        (Some(lease), _) => lease.charged_bytes(),
        (None, Some(_)) => new_state_live_bytes,
        _ => 0,
    };
    let grouped_state_entry_bytes =
        if initial_state_exceeds_entry_cap { None } else { Some(grouped_state_bytes) };

    // Compute EXACT planned page bytes from `&run.hits[offset..page_end]`, `explanation`,
    // and `fresh_evidence` / replayed original refs BEFORE allocating `page`.
    let page_end = offset.saturating_add(page_limit).min(total_hits);
    let replay_orig_refs =
        replay_lease.as_ref().and_then(|l| l.state.original_evidence_refs.as_deref());
    let Some(planned_page_bytes) = planned_grouped_page_bytes(
        &run.hits,
        &run.snippets,
        run.explanation.as_ref(),
        fresh_evidence.as_deref(),
        replay_orig_refs,
        offset,
        page_end,
        canonical.include_properties,
    ) else {
        return Err(ToolError::bad_argument(
            "the grouped search response exceeds the 16 MiB request envelope",
        ));
    };
    if !check_grouped_intermediate_phase(
        retained_run_and_canonical,
        planned_page_bytes.saturating_add(new_state_live_bytes),
        GROUPED_OUTPUT_SCRATCH_BYTES,
    ) {
        return Err(ToolError::bad_argument(
            "the grouped search response exceeds the 16 MiB request envelope",
        ));
    }

    let mut hits_iter = run.hits.into_iter().enumerate();
    let mut snippets_iter = run.snippets.into_iter();
    let mut explain_iter = run.explanation.map(|ex| ex.per_hit.into_iter()).into_iter().flatten();
    let mut ev_iter = fresh_evidence.into_iter().flatten();

    let mut page = Vec::with_capacity(page_end.saturating_sub(offset));
    for idx in 0..total_hits {
        let (_, hit) = hits_iter.next().expect("checked length");
        let snippet = snippets_iter.next().expect("checked length");
        let explain = explain_iter.next();
        let ev_entry = ev_iter.next();
        if idx < offset || idx >= page_end {
            continue;
        }
        let reference = hit.id.to_prefixed();
        let per_hit = explain.as_ref().map(|ex| per_hit_out(&reference, ex));
        let (evidence_ref, artifact_revision_id) = match ev_entry {
            Some(entry) => {
                // On replay, discard freshly randomized `entry.evidence_ref` and render
                // ORIGINAL immutable engine-minted ref from `lease.state.original_evidence_refs`!
                let orig_ref = match &replay_lease {
                    Some(lease) => lease
                        .state
                        .original_evidence_refs
                        .as_ref()
                        .and_then(|refs| refs.get(idx))
                        .cloned(),
                    None => Some(entry.evidence_ref.as_str().to_string()),
                };
                (orig_ref, Some(entry.artifact_revision_id))
            }
            None => (None, None),
        };
        let (properties, properties_cut) =
            shape::bound_properties(hit.properties.as_ref(), canonical.include_properties);
        page.push((
            Hit {
                scored_bytes: snippet.scored_bytes,
                reference,
                kind: hit.kind,
                snippet: snippet.text,
                snippet_cut: snippet.cut,
                snippet_anchor: snippet.anchor.as_str().to_string(),
                highlights: caller_highlights.then_some(snippet.highlights),
                source_id: hit.source_id,
                score: hit.score,
                arm: branch_str(hit.branch).to_string(),
                ce_score: hit.ce_score,
                evidence_ref,
                artifact_revision_id,
                properties,
                properties_cut,
            },
            hit.write_cursor,
            per_hit,
        ));
    }
    // Explicitly drop remaining full-run iterators (all 100 hit bodies, properties,
    // non-page snippets/explanations, fresh randomized evidence refs) BEFORE wire staging!
    drop(hits_iter);
    drop(snippets_iter);
    drop(explain_iter);
    drop(ev_iter);

    let state = state_for(ctx, &answered, &post_vis);
    let newly_minted_frozen_bytes = newly_minted_frozen.as_ref().map_or(0, |(h, fc)| {
        std::mem::size_of::<(String, FrozenReadContextV1)>()
            .saturating_add(h.capacity())
            .saturating_add(fc.token.capacity())
    });
    let retained_before_cj = grouped::retained_grouped_page_bytes(
        &page,
        &grouping_out,
        &degradation,
        state.as_ref(),
        trace.as_ref(),
        frozen_handle.as_deref(),
        grouped_state_bytes.saturating_add(newly_minted_frozen_bytes),
        canonical_bytes,
        0,
    );
    if !check_grouped_intermediate_phase(
        retained_before_cj,
        canonical_json_len,
        GROUPED_OUTPUT_SCRATCH_BYTES,
    ) {
        return Err(ToolError::bad_argument(
            "the grouped search response exceeds the 16 MiB request envelope",
        ));
    }
    let mut cj_buf = Vec::with_capacity(canonical_json_len);
    serde_json::to_writer(&mut cj_buf, &canonical).expect("serializes");
    debug_assert_eq!(cj_buf.len(), canonical_json_len);
    let canonical_json = String::from_utf8(cj_buf).expect("JSON is valid UTF-8");
    let hybrid_available = answered.info.embedder_usable
        && (answered.info.hosted || ctx.shared.config.use_default_embedder);
    let plan = SearchPlan::new(
        hints::enabled(caller_hints, ctx.shared.config.hints),
        &SearchPageFacts {
            page: &page,
            page_limit,
            hybrid: mode == SearchMode::Hybrid,
            degradation: &degradation,
            hybrid_available,
        },
    );

    let retained_bytes = grouped::retained_grouped_page_bytes(
        &page,
        &grouping_out,
        &degradation,
        state.as_ref(),
        trace.as_ref(),
        frozen_handle.as_deref(),
        grouped_state_bytes.saturating_add(newly_minted_frozen_bytes),
        canonical_bytes,
        canonical_json.capacity(),
    );

    let GroupedShaped { rendered, response_id, continuation, kept } =
        grouped::shape_grouped_page(&GroupedShapeInput {
            store: &store,
            epoch: answered.epoch,
            validity_instant,
            state: state.as_ref(),
            degradation: &degradation,
            max_tokens,
            structured: ctx.shared.config.result_format == "structured",
            canonical: &canonical,
            canonical_json: &canonical_json,
            offset,
            total_hits,
            page: &page,
            trace: trace.as_ref(),
            grouping: &grouping_out,
            hosted: answered.info.hosted,
            frozen_context: frozen_handle.as_deref(),
            hints: &plan,
            request_id_json_bytes: ctx.request_id_json_bytes,
            retained_bytes,
            canonical_bytes,
            grouped_state_entry_bytes,
            hooks: &ctx.shared.hooks,
        })?;

    drop(canonical_json);
    if let Some(handle) = continuation {
        ctx.session
            .put_grouped_continuation(
                &store,
                &answered.policy.scope_key,
                handle,
                answered.epoch,
                canonical,
                offset + kept,
                validity_instant,
                replay_lease,
                new_grouped_state,
            )
            .map_err(|_| {
                ToolError::bad_argument("grouped continuation state exceeds the session byte limit")
            })?;
    }

    // Commit newly minted frozen_context ONLY AFTER shaping and continuation admission succeed,
    // so a refused request never evicts an existing valid frozen_context from the session.
    if let Some((fh, frozen_ctx)) = newly_minted_frozen {
        ctx.session.put_frozen_context(
            &store,
            &answered.policy.scope_key,
            fh,
            FrozenEntry { context: frozen_ctx },
        );
    }

    ctx.session.put_response(
        &store,
        &answered.policy.scope_key,
        response_id,
        ResponseContext {
            epoch: answered.epoch,
            mode,
            query_id,
            refs: fold_response_refs(
                page[..kept].iter().map(|(hit, cursor, _)| (hit.reference.clone(), *cursor)),
            ),
        },
    );
    Ok(rendered)
}

pub(crate) async fn search(ctx: &Ctx<'_>, arguments: Map<String, Value>) -> Outcome {
    let args: SearchArgs = parse(arguments)?;
    reject_unsupported_ce(&args)?;
    let store = resolve_store(ctx, args.store.as_deref())?;
    let max_tokens = max_tokens(ctx, args.max_tokens)?;
    let policy = ctx.shared.registry.store_policy(&store)?;
    let (
        canonical,
        offset,
        validity_instant,
        continued_epoch,
        freeze_req,
        reused_frozen,
        replay_lease,
        include_timings,
    ) = match &args.continuation {
        Some(handle) => {
            let only_paging = args.query.is_none()
                && args.mode.is_none()
                && args.kind.is_none()
                && args.source_type.is_none()
                && args.status.is_none()
                && args.created_after.is_none()
                && args.attributes.is_none()
                && args.as_of.is_none()
                && args.include_superseded.is_none()
                && args.include_inactive.is_none()
                && args.limit.is_none()
                && args.ce_observations.is_none()
                && args.ce_windows.is_none()
                && args.collapse.is_none()
                && args.query_vector.is_none()
                && args.property_predicates.is_none()
                && args.include_timings.is_none()
                && args.include_properties.is_none()
                && args.explain.is_none()
                && args.freeze.is_none()
                && args.frozen_context.is_none();
            if !only_paging {
                return Err(ToolError::bad_argument(
                    "a continuation call takes only store, continuation, max_tokens, hints \
                     and highlights; query, view, filter, include_properties, and include_timings \
                     come from the initial search",
                ));
            }
            let entry = ctx
                .session
                .continuation(&store, &policy.scope_key, handle)
                .ok_or_else(|| continuation_stale(&policy))?;
            (
                entry.args,
                entry.offset,
                entry.validity_instant,
                Some(entry.epoch),
                false,
                None,
                entry.grouped,
                false,
            )
        }
        None => {
            let collapse_validated = match &args.collapse {
                Some(c) => Some(
                    CollapseOptions::new(&c.collapse_by)
                        .and_then(|o| o.with_max_per_group(c.max_per_group))
                        .map_err(|_| {
                            ToolError::bad_argument(
                                "collapse requires a valid non-empty collapse_by (<= 4096 bytes) \
                                 and max_per_group in 1..=100",
                            )
                        })?,
                ),
                None => None,
            };
            if collapse_validated.is_some()
                && (args.include_superseded.unwrap_or(false)
                    || args.include_inactive.unwrap_or(false))
            {
                return Err(ToolError::bad_argument(
                    "collapse requires include_superseded=false and include_inactive=false",
                ));
            }
            let freeze_req = args.freeze.unwrap_or(false);
            if freeze_req && args.frozen_context.is_some() {
                return Err(ToolError::bad_argument(
                    "pass either freeze or frozen_context, not both",
                ));
            }
            let reused_frozen = match &args.frozen_context {
                Some(handle) => {
                    let entry = ctx
                        .session
                        .frozen_context(&store, &policy.scope_key, handle)
                        .ok_or_else(ToolError::not_found)?;
                    Some((handle.clone(), entry))
                }
                None => None,
            };
            let query = args.query.clone().unwrap_or_default();
            if query.trim().is_empty() {
                return Err(ToolError::bad_argument("query must be a non-empty string"));
            }
            if matches!(args.mode, Some(ModeArg::Text)) && args.query_vector.is_some() {
                return Err(ToolError::bad_argument(
                    "query_vector is incompatible with mode \"text\"; omit mode or pass mode \"hybrid\"",
                ));
            }
            let canonical_qv = args
                .query_vector
                .as_ref()
                .map(|qv| {
                    CanonicalQueryVector::validate(
                        qv.profile.as_deref(),
                        &qv.embedder_name,
                        &qv.embedder_revision,
                        qv.dimension,
                        qv.representation.as_deref(),
                        &qv.values,
                    )
                })
                .transpose()?;
            let canonical_predicates = match &args.property_predicates {
                Some(raw) => validate_property_predicate_list(raw)?,
                None => Vec::new(),
            };
            let mode = match args.mode {
                Some(ModeArg::Text) => SearchMode::Text,
                Some(ModeArg::Hybrid) => SearchMode::Hybrid,
                None if canonical_qv.is_some() => SearchMode::Hybrid,
                None => ctx.shared.config.search_mode,
            };
            let include_timings = args.include_timings.unwrap_or(false);
            if include_timings && (!args.explain.unwrap_or(false) || mode == SearchMode::Text) {
                return Err(ToolError::bad_argument(
                    "include_timings requires explain: true and mode \"hybrid\"",
                ));
            }
            let limit = args.limit.unwrap_or(10);
            if !(1..=MAX_RANKED as u64).contains(&limit) {
                return Err(ToolError::bad_argument("limit must be in 1..=100"));
            }
            let canonical = CanonicalSearch {
                query,
                mode: mode.as_str(),
                kind: args.kind.clone(),
                source_type: args.source_type.clone(),
                status: args.status.clone(),
                created_after: args.created_after,
                attributes: args.attributes.clone().unwrap_or_default().into_iter().collect(),
                as_of: args.as_of,
                include_superseded: args.include_superseded.unwrap_or(false),
                include_inactive: args.include_inactive.unwrap_or(false),
                limit: limit as usize,
                explain: args.explain.unwrap_or(false),
                collapse: collapse_validated.map(|c| CanonicalCollapse {
                    collapse_by: c.collapse_by,
                    max_per_group: c.max_per_group,
                }),
                query_vector: canonical_qv,
                property_predicates: canonical_predicates,
                include_properties: args.include_properties.unwrap_or(false),
            };
            let instant = reused_frozen
                .as_ref()
                .map(|(_, entry)| entry.context.effective_valid_at)
                .unwrap_or_else(|| args.as_of.unwrap_or_else(now_secs));
            (canonical, 0, instant, None, freeze_req, reused_frozen, None, include_timings)
        }
    };

    // Route all grouped initial and grouped continuation calls to the dedicated
    // fixed-100 exact-identity & shared 16 MiB count-first path.
    if let Some(canonical_collapse) = &canonical.collapse {
        let collapse_opts = CollapseOptions::new(&canonical_collapse.collapse_by)
            .and_then(|o| o.with_max_per_group(canonical_collapse.max_per_group))
            .map_err(|_| ToolError::bad_argument("invalid collapse options"))?;
        if continued_epoch.is_some() && replay_lease.is_none() {
            return Err(continuation_stale(&policy));
        }
        return search_grouped(
            ctx,
            store,
            policy,
            max_tokens,
            canonical,
            collapse_opts,
            offset,
            validity_instant,
            continued_epoch,
            freeze_req,
            reused_frozen,
            replay_lease,
            args.highlights.unwrap_or(false),
            args.hints,
            include_timings,
        )
        .await;
    }

    let mode = canonical.search_mode();
    let guard = ctx.acquire(&store, ctx.deadline()).await?;
    if continued_epoch.is_some_and(|epoch| epoch != guard.epoch) {
        return Err(if policy.scope.is_unscoped() {
            ToolError::stale_handle("continuation")
        } else {
            ToolError::not_found()
        });
    }
    let telemetry = guard.info.telemetry;
    let (run_limit, page_limit) = shape::page_window(offset, canonical.limit, MAX_RANKED);
    let view = ReadView {
        include_superseded: canonical.include_superseded,
        include_inactive: canonical.include_inactive,
        valid_as_of: Some(validity_instant),
        ..ReadView::default()
    };
    let request = canonical.clone();
    // While telemetry is on, hybrid searches run with explain so the query id
    // comes from this search's own correlation id, never the engine-wide
    // `last_telemetry_query_id` (MR-024.6).
    let explain = request.explain || telemetry;
    let mut snippet_options = SnippetOptions::default();
    snippet_options.max_bytes = ctx.shared.config.snippet_bytes;
    snippet_options.max_windows = 1;
    snippet_options.head_bytes = ctx.shared.config.snippet_head_bytes();
    snippet_options.highlights = args.highlights.unwrap_or(false);
    snippet_options.max_point_queries = u8::try_from(run_limit).unwrap_or(u8::MAX);
    let snippet_for_fallback = snippet_options;
    let snippet = Some(snippet_options);
    let started_limit = ctx.run_limit();
    let hooks = ctx.shared.hooks.clone();
    let existing_frozen = reused_frozen.as_ref().map(|(_, entry)| entry.clone());
    let (answered, exec) = bridge::call(
        guard,
        started_limit,
        &ctx.cancel,
        ctx.progress.as_ref(),
        &ctx.shared.hooks,
        move |engine| {
            let visibility = read::visibility_state(engine)?;
            if freeze_req || existing_frozen.is_some() {
                let frozen_ctx = match existing_frozen {
                    Some(entry) => entry.context,
                    None => {
                        let rc =
                            ReadContextV1::new(view, search_filter(&request).unwrap_or_default())?;
                        engine.freeze_read_context(&rc)?
                    }
                };
                hooks.before_search(mode == SearchMode::Hybrid);
                let mut ev_req =
                    EvidenceSearchRequestV1::new(request.query.clone(), frozen_ctx.clone())
                        .with_limit(run_limit as u32)
                        .with_explain(explain);
                if let Some(qv) = &request.query_vector {
                    ev_req = ev_req.with_query_vector(qv.to_sdk_input());
                }
                let mut ev_res = match engine.search_with_evidence(&ev_req) {
                    Ok(res) => res,
                    Err(err) if is_state_drifted(&err) => {
                        return Ok(SearchExecOutcome::Drifted);
                    }
                    Err(err) if err.kind() == fathomdb_sdk::ErrorKind::Evidence => {
                        if probe_frozen_search_drift(
                            engine,
                            &ev_req.query,
                            &frozen_ctx,
                            ev_req.use_graph_arm,
                        ) {
                            return Ok(SearchExecOutcome::Drifted);
                        }
                        return Err(err);
                    }
                    Err(err) => return Err(err),
                };
                if ev_res.search_result.snippets.is_none() {
                    let synthesized: Vec<SnippetV1> = ev_res
                        .search_result
                        .results
                        .iter()
                        .map(|hit| snippet_for(&hit.body, &[], &snippet_for_fallback))
                        .collect();
                    ev_res.search_result.snippets = Some(synthesized);
                }
                let final_vis = read::visibility_state(engine)?;
                return Ok(SearchExecOutcome::Ok(Box::new(SearchExecData {
                    visibility: final_vis,
                    run: SearchRun::from_result(ev_res.search_result),
                    frozen: Some((frozen_ctx, ev_res.evidence)),
                })));
            }

            let result = match mode {
                SearchMode::Text => {
                    let mut options = TextSearchOptions::default();
                    options.filter = search_filter(&request);
                    options.view = view;
                    options.limit = run_limit;
                    options.snippet = snippet;
                    hooks.before_search(false);
                    engine.search_text_only(&request.query, options)?
                }
                SearchMode::Hybrid => {
                    let mut options = SearchOptions::default();
                    options.filter = search_filter(&request).map(SearchFilterArg::Search);
                    options.explain = explain;
                    options.view = view;
                    options.limit = run_limit;
                    options.snippet = snippet;
                    options.query_vector =
                        request.query_vector.as_ref().map(CanonicalQueryVector::to_sdk_input);
                    hooks.before_search(true);
                    engine.search(&request.query, options)?
                }
            };
            Ok(SearchExecOutcome::Ok(Box::new(SearchExecData {
                visibility,
                run: SearchRun::from_result(result),
                frozen: None,
            })))
        },
    )
    .await?;

    let (visibility, run, frozen_res) = match exec {
        SearchExecOutcome::Drifted => return Err(ToolError::state_drift()),
        SearchExecOutcome::Ok(data) => (data.visibility, data.run, data.frozen),
    };

    let state = state_for(ctx, &answered, &visibility);
    let (frozen_handle, evidence_entries) = match frozen_res {
        Some((frozen_ctx, entries)) => {
            let handle = match &reused_frozen {
                Some((h, _)) => h.clone(),
                None => shape::handle(
                    'f',
                    answered.epoch,
                    &[&store, &answered.policy.scope_key, &frozen_ctx.token],
                ),
            };
            ctx.session.put_frozen_context(
                &store,
                &answered.policy.scope_key,
                handle.clone(),
                FrozenEntry { context: frozen_ctx },
            );
            (Some(handle), Some(entries))
        }
        None => (None, None),
    };

    let degradation = shape::canonical_degradation(search_degradations(
        mode,
        &run,
        answered.info.embedder_usable,
        canonical.query_vector.is_some(),
    ));
    let query_id = match (&run.explanation, telemetry && mode == SearchMode::Hybrid) {
        (Some(explanation), true) if explanation.correlation_id.starts_with('q') => {
            Some(explanation.correlation_id.clone())
        }
        _ => None,
    };
    let per_hit: Vec<Option<&PerHitExplain>> = (0..run.hits.len())
        .map(|index| {
            run.explanation.as_ref().and_then(|explanation| explanation.per_hit.get(index))
        })
        .collect();
    let page = search_page(
        &run,
        evidence_entries.as_deref(),
        &per_hit,
        offset,
        args.highlights.unwrap_or(false),
        canonical.include_properties,
    )?;
    let canonical_json = serde_json::to_string(&canonical).expect("serializes");
    let trace = run.explanation.as_ref().map(|ex| trace_out(ex, include_timings));
    // § 3.3: a text search may suggest hybrid only when the store has a
    // usable embedder the configuration permits. Refused opens yield no Engine.
    let hybrid_available = answered.info.embedder_usable
        && (answered.info.hosted || ctx.shared.config.use_default_embedder);
    let plan = SearchPlan::new(
        hints::enabled(args.hints, ctx.shared.config.hints),
        &SearchPageFacts {
            page: &page,
            page_limit,
            hybrid: mode == SearchMode::Hybrid,
            degradation: &degradation,
            hybrid_available,
        },
    );
    let shaped = shape_search_page(&SearchShape {
        store: &store,
        epoch: answered.epoch,
        validity_instant,
        state,
        degradation: &degradation,
        max_tokens,
        format: &ctx.shared.config.result_format,
        canonical: &canonical,
        canonical_json: &canonical_json,
        offset,
        page: &page,
        page_limit,
        trace: trace.as_ref(),
        hosted: answered.info.hosted,
        frozen_context: frozen_handle,
        hints: &plan,
    });
    let Shaped { rendered, response_id, continuation, kept, .. } = shaped;

    if let Some(handle) = continuation {
        ctx.session.put_continuation(
            &store,
            &answered.policy.scope_key,
            handle,
            Continuation {
                epoch: answered.epoch,
                args: canonical.clone(),
                offset: offset + kept,
                validity_instant,
                grouped: None,
            },
        );
    }
    ctx.session.put_response(
        &store,
        &answered.policy.scope_key,
        response_id,
        ResponseContext {
            epoch: answered.epoch,
            mode,
            query_id,
            refs: fold_response_refs(
                page[..kept].iter().map(|(hit, cursor, _)| (hit.reference.clone(), *cursor)),
            ),
        },
    );
    Ok(rendered)
}

fn render_fetch(output: &FetchOutput) -> String {
    let mut text = format!(
        "fetch store={} epoch={} validity_instant={} items={}",
        shape::quote(&output.envelope.store),
        output.envelope.epoch,
        output.envelope.validity_instant,
        output.items.len(),
    );
    append_state_header(&mut text, output.envelope.state.as_ref());
    text.push_str(&format!(
        " tokens={}/{}{}",
        output.envelope.budget.used_tokens,
        output.envelope.budget.max_tokens,
        if output.envelope.budget.cut { " cut" } else { "" }
    ));
    hints::render(&output.hints, &mut text);
    text.push('\n');
    for item in &output.items {
        match item {
            FetchItem::Record { reference, record } => {
                text.push_str(&format!(
                    "record {} kind={} bytes={}{}",
                    shape::quote(reference),
                    shape::quote(&record.kind),
                    record.body.len(),
                    if record.body_cut { " cut" } else { "" }
                ));
                if let Some(rev) = &record.artifact_revision_id {
                    text.push_str(&format!(" rev={}", shape::quote(rev)));
                }
                if let Some(props) = &record.properties {
                    text.push_str(&format!(
                        " props={}",
                        serde_json::to_string(props).expect("properties serialize")
                    ));
                }
                if record.properties_cut == Some(true) {
                    text.push_str(" props_cut");
                }
                text.push('\n');
                text.push_str(&record.body);
                text.push('\n');
            }
            FetchItem::Error { reference, error } => {
                text.push_str(&error.render_item(reference));
                text.push('\n');
            }
        }
    }
    text
}

enum Slot {
    Record(String),
    Error(ToolError),
}

struct ResolvedFetchSlot {
    reference: String,
    record: Option<RecordOut>,
    error: Option<ToolError>,
}

enum FetchEvidenceExec {
    Drifted,
    Ok { visibility: VisibilityStateV1, slots: Vec<ResolvedFetchSlot> },
}

fn plain_record(
    kind: String,
    body: String,
    body_cut: bool,
    properties: Option<BTreeMap<String, Value>>,
    properties_cut: Option<bool>,
) -> RecordOut {
    RecordOut {
        kind,
        body,
        body_cut,
        artifact_revision_id: None,
        source_id: None,
        source_version_id: None,
        source_revision_id: None,
        evidence_text: None,
        canonical_source_hash: None,
        artifact_class: None,
        source_lifecycle_state: None,
        properties,
        properties_cut,
    }
}

fn map_evidence_reason(reason: EvidenceErrorReasonV1) -> ToolError {
    match reason {
        EvidenceErrorReasonV1::EvidenceUnavailable => ToolError::not_found(),
        EvidenceErrorReasonV1::EvidenceIncomplete => ToolError::evidence_incomplete(),
        EvidenceErrorReasonV1::EvidenceCorrupt => ToolError::internal(),
        _ => ToolError::bad_argument("invalid evidence reference"),
    }
}

async fn fetch_evidence(ctx: &Ctx<'_>, store: &str, args: FetchArgs, max_tokens: u32) -> Outcome {
    if !args.refs.is_empty() {
        return Err(ToolError::bad_argument(
            "pass either refs or evidence_refs/graph_evidence_refs, not both",
        ));
    }
    if args.as_of.is_some() || args.include_superseded.is_some() || args.include_inactive.is_some()
    {
        return Err(ToolError::bad_argument(
            "as_of, include_superseded, and include_inactive cannot accompany frozen evidence_refs",
        ));
    }
    let Some(frozen_handle) = args.frozen_context.as_deref() else {
        return Err(ToolError::bad_argument(
            "frozen_context is required when resolving evidence_refs or graph_evidence_refs",
        ));
    };
    let ev_refs = args.evidence_refs.unwrap_or_default();
    let graph_refs = args.graph_evidence_refs.unwrap_or_default();
    let total = ev_refs.len() + graph_refs.len();
    if total == 0 || total > MAX_FETCH_REFS {
        return Err(ToolError::bad_argument(
            "evidence_refs + graph_evidence_refs must hold 1..=50 references",
        ));
    }
    let policy = ctx.shared.registry.store_policy(store)?;
    let entry = ctx
        .session
        .frozen_context(store, &policy.scope_key, frozen_handle)
        .ok_or_else(ToolError::not_found)?;
    let validity_instant = entry.context.effective_valid_at;

    let guard = ctx.acquire(store, ctx.deadline()).await?;
    let frozen_ctx = entry.context;
    let include_properties = args.include_properties.unwrap_or(false);
    let resolver_hooks = ctx.shared.hooks.clone();
    let (answered, exec) = bridge::call(
        guard,
        ctx.run_limit(),
        &ctx.cancel,
        ctx.progress.as_ref(),
        &ctx.shared.hooks,
        move |engine| {
            let mut out: Vec<ResolvedFetchSlot> = Vec::with_capacity(total);

            if !ev_refs.is_empty() {
                let mut valid_indices = Vec::new();
                let mut valid_tokens = Vec::new();
                let mut slot_errors: Vec<Option<ToolError>> = vec![None; ev_refs.len()];
                for (i, raw) in ev_refs.iter().enumerate() {
                    match EvidenceRefV1::new(raw.clone()) {
                        Ok(token) => {
                            valid_indices.push(i);
                            valid_tokens.push(token);
                        }
                        Err(_) => slot_errors[i] = Some(ToolError::not_found()),
                    }
                }
                let mut resolved_map: BTreeMap<usize, ResolvedFetchSlot> = BTreeMap::new();
                if !valid_tokens.is_empty() {
                    let req = EvidenceResolveManyRequestV1 {
                        schema_version: 1,
                        evidence_refs: valid_tokens,
                        context: frozen_ctx.clone(),
                    };
                    resolver_hooks.on_evidence_resolver_call();
                    let items = match engine.resolve_evidence_many(&req) {
                        Ok(items) => items,
                        Err(err) if is_state_drifted(&err) => {
                            return Ok(FetchEvidenceExec::Drifted);
                        }
                        Err(err) if err.kind() == fathomdb_sdk::ErrorKind::Evidence => {
                            if probe_frozen_search_drift(engine, "probe", &frozen_ctx, false)
                                || probe_frozen_search_drift(engine, "probe", &frozen_ctx, true)
                            {
                                return Ok(FetchEvidenceExec::Drifted);
                            }
                            return Err(err);
                        }
                        Err(err) => return Err(err),
                    };
                    for (idx, item) in valid_indices.into_iter().zip(items) {
                        let reference = ev_refs[idx].clone();
                        let slot = match item {
                            EvidenceResolveManyItemV1::Resolved(ev) => {
                                let (properties, properties_cut) = shape::bound_properties(
                                    ev.properties.as_ref(),
                                    include_properties,
                                );
                                ResolvedFetchSlot {
                                    reference,
                                    record: Some(RecordOut {
                                        kind: ev
                                            .projection_origin
                                            .artifact_class
                                            .as_str()
                                            .to_string(),
                                        body: ev.canonical_source_body,
                                        body_cut: false,
                                        artifact_revision_id: Some(ev.artifact_revision_id),
                                        source_id: Some(ev.source_id),
                                        source_version_id: Some(ev.source_version_id),
                                        source_revision_id: Some(ev.source_revision_id),
                                        evidence_text: Some(ev.evidence_text),
                                        canonical_source_hash: Some(
                                            ev.canonical_source_hash.digest_hex().to_string(),
                                        ),
                                        artifact_class: Some(
                                            ev.projection_origin
                                                .artifact_class
                                                .as_str()
                                                .to_string(),
                                        ),
                                        source_lifecycle_state: Some(
                                            ev.source_lifecycle_state.as_str().to_string(),
                                        ),
                                        properties,
                                        properties_cut,
                                    }),
                                    error: None,
                                }
                            }
                            EvidenceResolveManyItemV1::Refused(err) => ResolvedFetchSlot {
                                reference,
                                record: None,
                                error: Some(map_evidence_reason(err.reason)),
                            },
                        };
                        resolved_map.insert(idx, slot);
                    }
                }
                for (i, raw) in ev_refs.into_iter().enumerate() {
                    if let Some(slot) = resolved_map.remove(&i) {
                        out.push(slot);
                    } else {
                        out.push(ResolvedFetchSlot {
                            reference: raw,
                            record: None,
                            error: Some(slot_errors[i].take().unwrap_or_else(ToolError::not_found)),
                        });
                    }
                }
            }

            for raw in graph_refs {
                let token = match GraphEvidenceRefV1::new(raw.clone()) {
                    Ok(token) => token,
                    Err(_) => {
                        out.push(ResolvedFetchSlot {
                            reference: raw,
                            record: None,
                            error: Some(ToolError::not_found()),
                        });
                        continue;
                    }
                };
                let req = GraphEvidenceResolveRequestV1 {
                    schema_version: 1,
                    evidence_ref: token,
                    context: frozen_ctx.clone(),
                };
                resolver_hooks.on_evidence_resolver_call();
                match engine.resolve_graph_evidence(&req) {
                    Ok(ev) => {
                        let (kind, artifact_class) = match &ev.artifact {
                            GraphEvidenceArtifactV1::Node { kind, .. } => {
                                (kind.clone(), "node".to_string())
                            }
                            GraphEvidenceArtifactV1::Edge { kind, .. } => {
                                (kind.clone(), "edge".to_string())
                            }
                        };
                        out.push(ResolvedFetchSlot {
                            reference: raw,
                            record: Some(RecordOut {
                                kind,
                                body: ev.canonical_source_body,
                                body_cut: false,
                                artifact_revision_id: Some(
                                    ev.artifact_revision_id.as_str().to_string(),
                                ),
                                source_id: Some(ev.source_id),
                                source_version_id: Some(ev.source_version_id),
                                source_revision_id: Some(
                                    ev.source_revision_id.as_str().to_string(),
                                ),
                                evidence_text: Some(ev.evidence_text),
                                canonical_source_hash: Some(
                                    ev.canonical_source_hash.digest_hex().to_string(),
                                ),
                                artifact_class: Some(artifact_class),
                                source_lifecycle_state: Some(
                                    ev.source_lifecycle_state.as_str().to_string(),
                                ),
                                properties: None,
                                properties_cut: None,
                            }),
                            error: None,
                        });
                    }
                    Err(err) if is_state_drifted(&err) => {
                        return Ok(FetchEvidenceExec::Drifted);
                    }
                    Err(err) if err.kind() == fathomdb_sdk::ErrorKind::Evidence => {
                        if probe_frozen_search_drift(engine, "probe", &frozen_ctx, true) {
                            return Ok(FetchEvidenceExec::Drifted);
                        }
                        out.push(ResolvedFetchSlot {
                            reference: raw,
                            record: None,
                            error: Some(ToolError::from_sdk("evidence", &err)),
                        });
                    }
                    Err(err) => return Err(err),
                }
            }

            let final_vis = read::visibility_state(engine)?;
            Ok(FetchEvidenceExec::Ok { visibility: final_vis, slots: out })
        },
    )
    .await?;

    let (visibility, slots) = match exec {
        FetchEvidenceExec::Drifted => return Err(ToolError::state_drift()),
        FetchEvidenceExec::Ok { visibility, slots } => (visibility, slots),
    };
    let state = state_for(ctx, &answered, &visibility);

    let mut bodies: Vec<(String, bool)> =
        slots.iter().filter_map(|s| s.record.as_ref().map(|r| (r.body.clone(), false))).collect();
    let with_hints = hints::enabled(args.hints, ctx.shared.config.hints);
    let uncut_whole = std::cell::Cell::new(0_u64);
    let build = |bodies: &[(String, bool)]| -> FetchOutput {
        let hints = if with_hints && bodies.iter().any(|(_, cut)| *cut) {
            let mut cut = bodies.iter().map(|(_, cut)| *cut);
            let refs = slots
                .iter()
                .filter(|s| s.record.is_some())
                .map(|s| s.reference.as_str())
                .filter(|_| cut.next().unwrap_or(false));
            hints::body_cut(refs, uncut_whole.get()).into_iter().collect()
        } else {
            Vec::new()
        };
        let mut bodies_iter = bodies.iter();
        let items = slots
            .iter()
            .map(|slot| match (&slot.record, &slot.error) {
                (Some(rec), _) => {
                    let (body, body_cut) = bodies_iter.next().cloned().unwrap_or_default();
                    let mut rec = rec.clone();
                    if body_cut {
                        if let Some(ev_text) = &mut rec.evidence_text {
                            let (cut_ev, _) = shape::snippet(ev_text, body.chars().count());
                            *ev_text = cut_ev;
                        }
                    }
                    rec.body = body;
                    rec.body_cut = body_cut;
                    FetchItem::Record { reference: slot.reference.clone(), record: rec }
                }
                (None, err) => FetchItem::Error {
                    reference: slot.reference.clone(),
                    error: err.clone().unwrap_or_else(ToolError::internal),
                },
            })
            .collect();
        FetchOutput {
            envelope: envelope(
                store,
                answered.epoch,
                validity_instant,
                state.clone(),
                vec![],
                max_tokens,
            ),
            items,
            hints,
        }
    };
    let format = &ctx.shared.config.result_format;
    uncut_whole.set(uncut_fetch_budget(&build(&bodies), format));
    shape::cut_bodies(
        &mut bodies,
        |bodies| {
            let output = build(bodies);
            let cut = bodies.iter().any(|(_, cut)| *cut);
            let (rendered, whole) = finish(&output, render_fetch(&output), max_tokens, cut);
            bytes_over(whole_for_format(&rendered, whole, format), max_tokens)
        },
        if format == "structured" { 2 } else { 1 },
    );
    let output = build(&bodies);
    let cut = bodies.iter().any(|(_, cut)| *cut);
    let (rendered, whole) = finish(&output, render_fetch(&output), max_tokens, cut);
    if whole_for_format(&rendered, whole, format) > u64::from(max_tokens) {
        return Err(ToolError::bad_argument(
            "the result cannot fit max_tokens even with empty bodies; fetch fewer refs or raise max_tokens",
        ));
    }
    Ok(rendered)
}

pub(crate) async fn fetch(ctx: &Ctx<'_>, arguments: Map<String, Value>) -> Outcome {
    let args: FetchArgs = parse(arguments)?;
    let store = resolve_store(ctx, args.store.as_deref())?;
    let max_tokens = max_tokens(ctx, args.max_tokens)?;
    if args.evidence_refs.is_some() || args.graph_evidence_refs.is_some() {
        return fetch_evidence(ctx, &store, args, max_tokens).await;
    }
    if args.frozen_context.is_some() {
        return Err(ToolError::bad_argument(
            "frozen_context on fetch requires evidence_refs or graph_evidence_refs",
        ));
    }
    if args.refs.is_empty() || args.refs.len() > MAX_FETCH_REFS {
        return Err(ToolError::bad_argument("refs must hold 1..=50 references"));
    }
    let slots: Vec<Slot> = args
        .refs
        .iter()
        .map(|reference| match parse_ref(reference) {
            ParsedRef::Logical(id) => Slot::Record(id),
            ParsedRef::Unsupported => Slot::Error(ToolError::unsupported_ref()),
            ParsedRef::Malformed => Slot::Error(ToolError::malformed_ref()),
        })
        .collect();
    let ids: Vec<String> = slots
        .iter()
        .filter_map(|slot| match slot {
            Slot::Record(id) => Some(id.clone()),
            Slot::Error(_) => None,
        })
        .collect();
    let validity_instant = args.as_of.unwrap_or_else(now_secs);
    let view = ReadView {
        include_superseded: args.include_superseded.unwrap_or(false),
        include_inactive: args.include_inactive.unwrap_or(false),
        valid_as_of: Some(validity_instant),
        ..ReadView::default()
    };
    let (answered, (visibility, records)) = ctx
        .run(&store, move |engine| {
            let visibility = read::visibility_state(engine)?;
            let records = if ids.is_empty() {
                Vec::new()
            } else {
                read::get_many(engine, &ids, Some(&view))?
            };
            Ok((visibility, records))
        })
        .await?;
    let state = state_for(ctx, &answered, &visibility);
    let include_properties = args.include_properties.unwrap_or(false);
    let mut records = records.into_iter();
    struct ResolvedPlainSlot {
        reference: String,
        kind: Option<String>,
        properties: Option<BTreeMap<String, Value>>,
        properties_cut: Option<bool>,
        error: Option<ToolError>,
    }
    let mut resolved: Vec<ResolvedPlainSlot> = Vec::new();
    let mut bodies: Vec<(String, bool)> = Vec::new();
    for (reference, slot) in args.refs.iter().zip(slots) {
        match slot {
            Slot::Error(error) => resolved.push(ResolvedPlainSlot {
                reference: reference.clone(),
                kind: None,
                properties: None,
                properties_cut: None,
                error: Some(error),
            }),
            Slot::Record(_) => match records.next().flatten() {
                Some(record) => {
                    let (properties, properties_cut) =
                        shape::bound_properties(record.properties.as_ref(), include_properties);
                    resolved.push(ResolvedPlainSlot {
                        reference: reference.clone(),
                        kind: Some(record.kind),
                        properties,
                        properties_cut,
                        error: None,
                    });
                    bodies.push((record.body, false));
                }
                None => resolved.push(ResolvedPlainSlot {
                    reference: reference.clone(),
                    kind: None,
                    properties: None,
                    properties_cut: None,
                    error: Some(ToolError::not_found()),
                }),
            },
        }
    }
    let with_hints = hints::enabled(args.hints, ctx.shared.config.hints);
    let uncut_whole = std::cell::Cell::new(0_u64);
    let build = |bodies: &[(String, bool)]| -> FetchOutput {
        let hints = if with_hints && bodies.iter().any(|(_, cut)| *cut) {
            let mut cut = bodies.iter().map(|(_, cut)| *cut);
            let refs = resolved
                .iter()
                .filter(|slot| slot.kind.is_some())
                .map(|slot| slot.reference.as_str())
                .filter(|_| cut.next().unwrap_or(false));
            hints::body_cut(refs, uncut_whole.get()).into_iter().collect()
        } else {
            Vec::new()
        };
        let mut bodies = bodies.iter();
        let items = resolved
            .iter()
            .map(|slot| match (&slot.kind, &slot.error) {
                (Some(kind), _) => {
                    let (body, body_cut) = bodies.next().cloned().unwrap_or_default();
                    FetchItem::Record {
                        reference: slot.reference.clone(),
                        record: plain_record(
                            kind.clone(),
                            body,
                            body_cut,
                            slot.properties.clone(),
                            slot.properties_cut,
                        ),
                    }
                }
                (None, error) => FetchItem::Error {
                    reference: slot.reference.clone(),
                    error: error.clone().unwrap_or_else(ToolError::internal),
                },
            })
            .collect();
        FetchOutput {
            envelope: envelope(
                &store,
                answered.epoch,
                validity_instant,
                state.clone(),
                vec![],
                max_tokens,
            ),
            items,
            hints,
        }
    };
    let format = &ctx.shared.config.result_format;
    uncut_whole.set(uncut_fetch_budget(&build(&bodies), format));
    shape::cut_bodies(
        &mut bodies,
        |bodies| {
            let output = build(bodies);
            let cut = bodies.iter().any(|(_, cut)| *cut);
            let (rendered, whole) = finish(&output, render_fetch(&output), max_tokens, cut);
            bytes_over(whole_for_format(&rendered, whole, format), max_tokens)
        },
        if format == "structured" { 2 } else { 1 },
    );
    let output = build(&bodies);
    let cut = bodies.iter().any(|(_, cut)| *cut);
    let (rendered, whole) = finish(&output, render_fetch(&output), max_tokens, cut);
    if whole_for_format(&rendered, whole, format) > u64::from(max_tokens) {
        return Err(ToolError::bad_argument(
            "the result cannot fit max_tokens even with empty bodies; fetch fewer refs or raise max_tokens",
        ));
    }
    Ok(rendered)
}

fn degradation_code(code: GraphExpansionDegradationCodeV1) -> &'static str {
    match code {
        GraphExpansionDegradationCodeV1::QuerySeedTextFallback => "query_seed_text_fallback",
        GraphExpansionDegradationCodeV1::ProjectionLegacyUnverified => {
            "projection_legacy_unverified"
        }
        GraphExpansionDegradationCodeV1::ProjectionProcessing => "projection_processing",
        GraphExpansionDegradationCodeV1::ProjectionBlocked => "projection_blocked",
        GraphExpansionDegradationCodeV1::ProjectionDeferred => "projection_deferred",
        GraphExpansionDegradationCodeV1::ProjectionDegraded => "projection_degraded",
    }
}

fn truncation_reason_out(reason: GraphTruncationReasonV1) -> GraphTruncationReasonOut {
    match reason {
        GraphTruncationReasonV1::ResultLimit => GraphTruncationReasonOut::ResultLimit,
        GraphTruncationReasonV1::WorkLimit => GraphTruncationReasonOut::WorkLimit,
        GraphTruncationReasonV1::CteCap => GraphTruncationReasonOut::CteCap,
    }
}

fn render_expand(output: &ExpandOutput) -> String {
    let mut text = format!(
        "expand store={} epoch={} validity_instant={} targets={} complete={}",
        shape::quote(&output.envelope.store),
        output.envelope.epoch,
        output.envelope.validity_instant,
        output.targets.len(),
        output.complete
    );
    if let Some(bound) = &output.bound {
        text.push_str(&format!(" bound={bound}"));
    }
    if let Some(reason) = output.truncation_reason {
        text.push_str(&format!(" truncation_reason={}", reason.as_str()));
    }
    if let Some(next_cursor) = &output.next_cursor {
        text.push_str(&format!(" next_cursor={next_cursor}"));
    }
    if let Some(frozen) = &output.frozen_context {
        text.push_str(&format!(" frozen_context={frozen}"));
    }
    append_state_header(&mut text, output.envelope.state.as_ref());
    text.push_str(&format!(
        " tokens={}/{}{}",
        output.envelope.budget.used_tokens,
        output.envelope.budget.max_tokens,
        if output.envelope.budget.cut { " cut" } else { "" }
    ));
    for entry in &output.envelope.degradation {
        text.push_str(&format!("\ndegraded: {} {}", entry.arm, entry.reason));
    }
    hints::render(&output.hints, &mut text);
    for target in &output.targets {
        text.push_str(&format!(
            "\n{} kind={} hop={} edge={}{}",
            shape::quote(&target.reference),
            shape::quote(&target.kind),
            target.hop_count,
            shape::quote(&target.terminal_edge_kind),
            if target.body_cut { " cut" } else { "" },
        ));
        if let Some(rev) = &target.artifact_revision_id {
            text.push_str(&format!(" rev={}", shape::quote(rev)));
        }
        if let Some(ev) = &target.graph_evidence_ref {
            text.push_str(&format!(" ev={}", shape::quote(ev)));
        }
        if let Some(props) = &target.properties {
            text.push_str(&format!(
                " props={}",
                serde_json::to_string(props).expect("properties serialize")
            ));
        }
        if target.properties_cut == Some(true) {
            text.push_str(" props_cut");
        }
        text.push_str(" | ");
        text.push_str(&target.body.replace(['\r', '\n'], " "));
    }
    text
}

struct ExpandExecData {
    visibility: VisibilityStateV1,
    result: fathomdb_sdk::GraphExpandResultV1,
    minted_frozen: Option<FrozenReadContextV1>,
}

enum ExpandExec {
    Drifted,
    Ok(Box<ExpandExecData>),
}

pub(crate) async fn expand(ctx: &Ctx<'_>, arguments: Map<String, Value>) -> Outcome {
    let args: ExpandArgs = parse(arguments)?;
    let store = resolve_store(ctx, args.store.as_deref())?;
    let max_tokens = max_tokens(ctx, args.max_tokens)?;
    if args.refs.is_empty() || args.refs.len() > MAX_EXPAND_REFS {
        return Err(ToolError::bad_argument("refs must hold 1..=10 references"));
    }
    let mut ids = Vec::new();
    for reference in &args.refs {
        match parse_ref(reference) {
            ParsedRef::Logical(id) => ids.push(IdSpace::logical(id)),
            ParsedRef::Unsupported => return Err(ToolError::unsupported_ref()),
            ParsedRef::Malformed => return Err(ToolError::malformed_ref()),
        }
    }
    let max_depth = args.max_depth.unwrap_or(1);
    if max_depth > 3 {
        return Err(ToolError::bad_argument("max_depth must be in 0..=3"));
    }
    let limit = args.limit.unwrap_or(20);
    if !(1..=50).contains(&limit) {
        return Err(ToolError::bad_argument("limit must be in 1..=50"));
    }
    let direction = match args.direction.unwrap_or(DirectionArg::Out) {
        DirectionArg::Out => TraversalDirection::Outgoing,
        DirectionArg::In => TraversalDirection::Incoming,
        DirectionArg::Both => TraversalDirection::Both,
    };
    let include_evidence = args.include_evidence_refs.unwrap_or(false);
    let include_properties = args.include_properties.unwrap_or(false);
    let edge_preds = match &args.edge_predicates {
        Some(raw) => validate_property_predicate_list(raw)?,
        None => Vec::new(),
    };
    let target_preds = match &args.target_predicates {
        Some(raw) => validate_property_predicate_list(raw)?,
        None => Vec::new(),
    };
    let edge_predicates_sha256 = canonical_predicates_sha256(&edge_preds);
    let target_predicates_sha256 = canonical_predicates_sha256(&target_preds);
    let policy = ctx.shared.registry.store_policy(&store)?;
    let reused_cursor = match &args.cursor {
        Some(handle) => {
            if args.as_of.is_some() {
                return Err(ToolError::bad_argument("as_of cannot accompany cursor on expand"));
            }
            let peeked = ctx
                .session
                .peek_graph_cursor(&store, &policy.scope_key, handle)
                .ok_or_else(ToolError::not_found)?;
            if args.frozen_context != peeked.frozen_handle {
                return Err(ToolError::bad_argument(
                    "frozen_context must match the frozen_context bound to cursor on expand",
                ));
            }
            if edge_predicates_sha256 != peeked.edge_predicates_sha256
                || target_predicates_sha256 != peeked.target_predicates_sha256
            {
                return Err(ToolError::bad_argument(
                    "edge_predicates and target_predicates must match the predicates bound to cursor on expand",
                ));
            }
            let entry = ctx
                .session
                .graph_cursor(&store, &policy.scope_key, handle)
                .ok_or_else(ToolError::not_found)?;
            Some(entry)
        }
        None => None,
    };
    let reused_frozen = match &args.frozen_context {
        Some(handle) => {
            if args.as_of.is_some() {
                return Err(ToolError::bad_argument(
                    "as_of cannot accompany frozen_context on expand",
                ));
            }
            let entry = ctx
                .session
                .frozen_context(&store, &policy.scope_key, handle)
                .ok_or_else(ToolError::not_found)?;
            Some((handle.clone(), entry))
        }
        None => None,
    };
    let validity_instant = reused_cursor
        .as_ref()
        .map(|entry| entry.validity_instant)
        .or_else(|| reused_frozen.as_ref().map(|(_, entry)| entry.context.effective_valid_at))
        .unwrap_or_else(|| args.as_of.unwrap_or_else(now_secs));
    let view = ReadView { valid_as_of: Some(validity_instant), ..ReadView::default() };
    let edge_kinds = args.edge_kinds.unwrap_or_default();
    let target_kinds = args.target_kinds.unwrap_or_default();
    let sdk_edge_preds = to_sdk_predicates(&edge_preds);
    let sdk_target_preds = to_sdk_predicates(&target_preds);
    let raw_cursor = reused_cursor.map(|entry| entry.raw_cursor);

    let guard = ctx.acquire(&store, ctx.deadline()).await?;
    let existing_frozen = reused_frozen.as_ref().map(|(_, entry)| entry.clone());
    let (answered, exec) = bridge::call(
        guard,
        ctx.run_limit(),
        &ctx.cancel,
        ctx.progress.as_ref(),
        &ctx.shared.hooks,
        move |engine| {
            let (read_context, minted_frozen, active_frozen_ctx) = match existing_frozen {
                Some(entry) => (
                    GraphReadContextV1::Frozen {
                        schema_version: 1,
                        context: entry.context.clone(),
                    },
                    None,
                    Some(entry.context),
                ),
                None if include_evidence => {
                    let rc = ReadContextV1::new(view, SearchFilter::default())?;
                    let frozen = engine.freeze_read_context(&rc)?;
                    (
                        GraphReadContextV1::Frozen { schema_version: 1, context: frozen.clone() },
                        Some(frozen.clone()),
                        Some(frozen),
                    )
                }
                None => (
                    GraphReadContextV1::Current {
                        schema_version: 1,
                        context: ReadContextV1::new(view, SearchFilter::default())?,
                    },
                    None,
                    None,
                ),
            };
            let mut request = GraphExpandRequestV1::new(
                GraphSeedV1::Explicit { schema_version: 1, logical_ids: ids },
                direction,
                read_context,
                u32::try_from(max_depth).unwrap_or(3),
                u32::try_from(limit).unwrap_or(50),
                EXPAND_WORK_UNITS,
            )
            .with_edge_kinds(edge_kinds)
            .with_target_kinds(target_kinds)
            .with_edge_predicates(sdk_edge_preds)
            .with_target_predicates(sdk_target_preds)
            .with_explanation(true)
            .with_evidence(include_evidence);
            if let Some(cursor) = raw_cursor {
                request = request.with_cursor(cursor);
            }
            let result = match graph::expand(engine, &request) {
                Ok(result) => result,
                Err(err) if is_state_drifted(&err) => {
                    return Ok(ExpandExec::Drifted);
                }
                Err(err) if err.kind() == fathomdb_sdk::ErrorKind::Evidence => {
                    if active_frozen_ctx
                        .as_ref()
                        .is_some_and(|fc| probe_frozen_expand_drift(engine, fc))
                    {
                        return Ok(ExpandExec::Drifted);
                    }
                    return Err(err);
                }
                Err(err) => return Err(err),
            };
            let final_vis = read::visibility_state(engine)?;
            Ok(ExpandExec::Ok(Box::new(ExpandExecData {
                visibility: final_vis,
                result,
                minted_frozen,
            })))
        },
    )
    .await?;

    let (visibility, result, minted_frozen) = match exec {
        ExpandExec::Drifted => return Err(ToolError::state_drift()),
        ExpandExec::Ok(data) => (data.visibility, data.result, data.minted_frozen),
    };
    let state = state_for(ctx, &answered, &visibility);
    let frozen_handle = match (reused_frozen, minted_frozen) {
        (Some((handle, _)), _) => Some(handle),
        (None, Some(frozen)) => {
            let handle = shape::handle(
                'f',
                answered.epoch,
                &[&store, &answered.policy.scope_key, &frozen.token],
            );
            ctx.session.put_frozen_context(
                &store,
                &answered.policy.scope_key,
                handle.clone(),
                FrozenEntry { context: frozen },
            );
            Some(handle)
        }
        (None, None) => None,
    };

    let evidence_by_idx: BTreeMap<usize, &fathomdb_sdk::GraphEvidenceSidecarEntryV1> = result
        .evidence
        .as_ref()
        .map(|sidecar| {
            sidecar.entries.iter().map(|entry| (entry.target_index as usize, entry)).collect()
        })
        .unwrap_or_default();

    let degradation = shape::canonical_degradation(
        result
            .degradation_codes
            .iter()
            .map(|code| Degradation {
                arm: "graph".to_string(),
                reason: degradation_code(*code).to_string(),
            })
            .collect(),
    );
    let engine_truncation_reason = result.truncation_reason.map(truncation_reason_out);
    let candidate_next_cursor =
        if result.truncation_reason == Some(GraphTruncationReasonV1::ResultLimit) {
            result.next_cursor.as_ref().map(|raw| {
                (
                    shape::handle('g', answered.epoch, &[&store, &answered.policy.scope_key, raw]),
                    raw.clone(),
                )
            })
        } else {
            None
        };
    let mut bodies: Vec<(String, bool)> =
        result.targets.iter().map(|target| (target.body.clone(), false)).collect();
    let mut kept = result.targets.len();
    let with_hints = hints::enabled(args.hints, ctx.shared.config.hints);
    let uncut_whole = std::cell::Cell::new(0_u64);
    let references: Vec<String> = result
        .targets
        .iter()
        .map(|target| IdSpace::logical(target.logical_id.clone()).to_prefixed())
        .collect();
    let target_properties: Vec<_> = result
        .targets
        .iter()
        .map(|target| shape::bound_properties(target.properties.as_ref(), include_properties))
        .collect();
    let build = |bodies: &[(String, bool)], kept: usize| -> ExpandOutput {
        let hints = if with_hints {
            let refs = references[..kept]
                .iter()
                .zip(bodies)
                .filter(|(_, (_, cut))| *cut)
                .map(|(reference, _)| reference.as_str());
            hints::degraded(&degradation)
                .into_iter()
                .chain(hints::body_cut(refs, uncut_whole.get()))
                .collect()
        } else {
            Vec::new()
        };
        let (complete, bound, truncation_reason, next_cursor) = if kept < result.targets.len() {
            // Dropping targets to fit the token budget is incomplete and must
            // never advance a continuation past dropped targets.
            (false, Some("budget".to_string()), engine_truncation_reason, None)
        } else if let Some(reason) = engine_truncation_reason {
            (
                false,
                Some(reason.as_str().to_string()),
                Some(reason),
                if reason == GraphTruncationReasonOut::ResultLimit {
                    candidate_next_cursor.as_ref().map(|(handle, _)| handle.clone())
                } else {
                    None
                },
            )
        } else {
            (true, None, None, None)
        };
        ExpandOutput {
            envelope: envelope(
                &store,
                answered.epoch,
                validity_instant,
                state.clone(),
                degradation.clone(),
                max_tokens,
            ),
            targets: result.targets[..kept]
                .iter()
                .enumerate()
                .zip(bodies)
                .zip(&references)
                .map(|(((index, target), (body, body_cut)), reference)| {
                    let ev = evidence_by_idx.get(&index).copied();
                    let (properties, properties_cut) = target_properties[index].clone();
                    Target {
                        reference: reference.clone(),
                        kind: target.kind.clone(),
                        hop_count: target.origin.hop_count,
                        terminal_edge_kind: target.origin.terminal_edge_kind.clone(),
                        body: body.clone(),
                        body_cut: *body_cut,
                        artifact_revision_id: ev
                            .map(|e| e.target_artifact_revision_id.as_str().to_string()),
                        graph_evidence_ref: ev.map(|e| e.target_evidence_ref.as_str().to_string()),
                        terminal_edge_artifact_revision_id: ev
                            .map(|e| e.terminal_edge_artifact_revision_id.as_str().to_string()),
                        terminal_edge_evidence_ref: ev
                            .map(|e| e.terminal_edge_evidence_ref.as_str().to_string()),
                        properties,
                        properties_cut,
                    }
                })
                .collect(),
            complete,
            bound,
            truncation_reason,
            next_cursor,
            frozen_context: frozen_handle.clone(),
            hints,
        }
    };
    let format = &ctx.shared.config.result_format;
    let complete_fetch = FetchOutput {
        envelope: envelope(&store, answered.epoch, validity_instant, state.clone(), vec![], 256),
        items: result
            .targets
            .iter()
            .zip(&references)
            .map(|(target, reference)| FetchItem::Record {
                reference: reference.clone(),
                record: plain_record(target.kind.clone(), target.body.clone(), false, None, None),
            })
            .collect(),
        hints: vec![],
    };
    uncut_whole.set(uncut_fetch_budget(&complete_fetch, format));
    shape::cut_bodies(
        &mut bodies,
        |bodies| {
            let output = build(bodies, kept);
            let cut = bodies.iter().any(|(_, cut)| *cut);
            let (rendered, whole) = finish(&output, render_expand(&output), max_tokens, cut);
            bytes_over(whole_for_format(&rendered, whole, format), max_tokens)
        },
        if format == "structured" { 2 } else { 1 },
    );
    loop {
        let output = build(&bodies[..kept], kept);
        let cut = kept < result.targets.len() || bodies.iter().any(|(_, cut)| *cut);
        let (rendered, whole) = finish(&output, render_expand(&output), max_tokens, cut);
        if whole_for_format(&rendered, whole, format) <= u64::from(max_tokens) || kept == 0 {
            if output.next_cursor.is_some() {
                if let Some((handle, raw_cursor)) = candidate_next_cursor {
                    ctx.session.put_graph_cursor(
                        &store,
                        &answered.policy.scope_key,
                        handle,
                        GraphCursorEntry {
                            raw_cursor,
                            validity_instant,
                            frozen_handle: frozen_handle.clone(),
                            edge_predicates_sha256,
                            target_predicates_sha256,
                        },
                    );
                }
            }
            return Ok(rendered);
        }
        kept -= 1;
    }
}

fn render_feedback(output: &FeedbackOutput) -> String {
    let status = match output.status {
        FeedbackStatus::Recorded => "recorded",
        FeedbackStatus::NotRecorded => "not_recorded",
    };
    let mut text = format!(
        "feedback store={} epoch={} validity_instant={} status={status}",
        shape::quote(&output.envelope.store),
        output.envelope.epoch,
        output.envelope.validity_instant
    );
    if let Some(reason) = output.reason {
        let reason = serde_json::to_value(reason).expect("reason serializes");
        text.push_str(&format!(" reason={}", reason.as_str().expect("reason word")));
    }
    append_state_header(&mut text, output.envelope.state.as_ref());
    text.push_str(&format!(
        " tokens={}/{}{}",
        output.envelope.budget.used_tokens,
        output.envelope.budget.max_tokens,
        if output.envelope.budget.cut { " cut" } else { "" }
    ));
    for entry in &output.envelope.degradation {
        text.push_str(&format!("\ndegraded: {} {}", entry.arm, entry.reason));
    }
    text
}

fn not_recorded(store: &str, epoch: u64, reason: NotRecordedReason, max_tokens: u32) -> Rendered {
    let output = FeedbackOutput {
        envelope: envelope(store, epoch, now_secs(), None, vec![], max_tokens),
        status: FeedbackStatus::NotRecorded,
        reason: Some(reason),
    };
    finish(&output, render_feedback(&output), max_tokens, false).0.without_max_tokens_enforcement()
}

pub(crate) async fn feedback(ctx: &Ctx<'_>, arguments: Map<String, Value>) -> Outcome {
    let args: FeedbackArgs = parse(arguments)?;
    let store = resolve_store(ctx, args.store.as_deref())?;
    let policy = ctx.shared.registry.store_policy(&store)?;
    let max_tokens = ctx.shared.config.default_max_tokens;
    let current_epoch = ctx.shared.registry.ready_epoch(&store);
    let entry = match ctx.session.response(&store, &policy.scope_key, &args.response_id) {
        ResponseLookup::Found(entry) => entry,
        ResponseLookup::OtherStore => return Err(ToolError::wrong_store(&store)),
        ResponseLookup::Missing => {
            return Ok(not_recorded(
                &store,
                current_epoch.unwrap_or(0),
                NotRecordedReason::ResponseExpired,
                max_tokens,
            ))
        }
    };
    let unused = args.unused.clone().unwrap_or_default();
    let named: BTreeSet<&String> = args.used.iter().chain(unused.iter()).collect();
    if named.iter().any(|reference| !entry.refs.contains_key(*reference)) {
        return Err(ToolError::foreign_references(
            args.used
                .iter()
                .chain(unused.iter())
                .filter(|reference| !entry.refs.contains_key(*reference))
                .map(String::as_str),
        ));
    }
    if current_epoch != Some(entry.epoch) {
        return Ok(not_recorded(
            &store,
            current_epoch.unwrap_or(entry.epoch),
            NotRecordedReason::StoreReopened,
            max_tokens,
        ));
    }
    if ctx.shared.config.telemetry_dir.is_none() {
        return Ok(not_recorded(
            &store,
            entry.epoch,
            NotRecordedReason::TelemetryDisabled,
            max_tokens,
        ));
    }
    if entry.mode == SearchMode::Text {
        return Ok(not_recorded(&store, entry.epoch, NotRecordedReason::TextMode, max_tokens));
    }
    let Some(query_id) = entry.query_id.clone() else {
        return Ok(not_recorded(
            &store,
            entry.epoch,
            NotRecordedReason::TelemetryDisabled,
            max_tokens,
        ));
    };
    // No waiting: a store that is no longer ready can only come back under a
    // new epoch, whose sink never saw this response.
    let guard = match ctx
        .shared
        .registry
        .acquire(&store, &Admission { wait_until: None, progress: None, cancel: None })
        .await
    {
        Ok(guard) => guard,
        Err(error) if error.class_str() == "not_ready" => {
            return Ok(not_recorded(
                &store,
                entry.epoch,
                NotRecordedReason::StoreReopened,
                max_tokens,
            ))
        }
        Err(error) => return Err(error),
    };
    if guard.epoch != entry.epoch {
        return Ok(not_recorded(&store, guard.epoch, NotRecordedReason::StoreReopened, max_tokens));
    }
    // Complete validation follows both epoch checks and acquisition so existing
    // not_recorded outcomes keep precedence, and no partial label can escape.
    let ambiguous = || ToolError::bad_argument("a named reference is ambiguous in that response");
    if named.iter().any(|reference| entry.refs[*reference].cursor().is_none()) {
        return Err(ambiguous());
    }
    let resolve = |references: &[String]| {
        references
            .iter()
            .map(|reference| entry.refs[reference].cursor())
            .collect::<Option<Vec<u64>>>()
            .ok_or_else(ambiguous)
    };
    let used = resolve(&args.used)?;
    let unused = resolve(&unused)?;
    let (answered, visibility) =
        bridge::call(guard, ctx.run_limit(), &ctx.cancel, None, &ctx.shared.hooks, move |engine| {
            engine.record_feedback(&query_id, &used, &unused, "agent")?;
            read::visibility_state(engine)
        })
        .await?;
    let state = state_for(ctx, &answered, &visibility);
    let output = FeedbackOutput {
        envelope: envelope(&store, answered.epoch, now_secs(), state, vec![], max_tokens),
        status: FeedbackStatus::Recorded,
        reason: None,
    };
    Ok(finish(&output, render_feedback(&output), max_tokens, false)
        .0
        .without_max_tokens_enforcement())
}

fn is_state_drifted(err: &fathomdb_sdk::Error) -> bool {
    matches!(
        err,
        fathomdb_sdk::Error::Engine(fathomdb_sdk::EngineError::FrozenRead(fe))
            if fe.reason == fathomdb_sdk::FrozenReadErrorReason::StateDrifted
    )
}

fn probe_frozen_search_drift(
    engine: &fathomdb_sdk::Engine,
    query: &str,
    frozen_ctx: &fathomdb_sdk::FrozenReadContextV1,
    use_graph_arm: bool,
) -> bool {
    let mut opts = fathomdb_sdk::FrozenSearchOptions::default();
    opts.use_graph_arm = use_graph_arm;
    opts.limit = 1;
    matches!(engine.search_frozen(query, frozen_ctx, opts), Err(ref err) if is_state_drifted(err))
}

fn probe_frozen_expand_drift(
    engine: &fathomdb_sdk::Engine,
    frozen_ctx: &fathomdb_sdk::FrozenReadContextV1,
) -> bool {
    let opts = fathomdb_sdk::SearchExpandOptions { collapse: None, search_limit: 1, view: None };
    matches!(
        engine.search_expand_frozen("probe", frozen_ctx, 0, opts),
        Err(ref err) if is_state_drifted(err)
    )
}

#[cfg(test)]
mod degradation_tests {
    use super::*;
    use fathomdb_sdk::{
        ArmDegradation, DegradationReason, Engine, InitialState, OpenOptions, PreparedWrite,
        SourceId,
    };

    /// S5c review P3: a run whose snippet sidecar is missing (or shorter
    /// than its hits) is an internal error, never a silently emptied page.
    #[test]
    fn a_run_without_its_snippet_sidecar_is_an_internal_error() {
        let result = overloaded_hybrid_result();
        assert!(result.snippets.is_none(), "precondition: no snippets were requested");
        let run = SearchRun::from_result(result);
        let per_hit = vec![None; run.hits.len()];
        let page = search_page(&run, None, &per_hit, 0, false, false);
        assert!(
            matches!(&page, Err(error) if error.code == "internal"),
            "{:?}",
            page.as_ref().map(Vec::len)
        );
    }

    fn entry(arm: &str, reason: &str) -> Degradation {
        Degradation { arm: arm.to_string(), reason: reason.to_string() }
    }

    /// A real hybrid `SearchResult` from a store opened through the SDK the
    /// adapter uses. The SDK cannot saturate the engine's embed queue (no
    /// caller-embedder route), so the engine's overloaded report is appended to
    /// this real value; the engine side of the report is tested in
    /// `fathomdb-engine/tests/ep03_embedder_overloaded.rs`.
    fn overloaded_hybrid_result() -> SearchResult {
        let dir = tempfile::TempDir::new().unwrap();
        let engine = Engine::open(dir.path().join("mcp-ep03.sqlite"), OpenOptions::default())
            .expect("open through the SDK");
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".to_string(),
                body: "mcpep03needle note".to_string(),
                source_id: SourceId::new("test:mcp-ep03").unwrap(),
                logical_id: Some("mcp-ep03".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        let mut result = engine.search("mcpep03needle", SearchOptions::default()).unwrap();
        engine.close().unwrap();
        assert!(!result.results.is_empty(), "precondition: the text arm answered");
        result.degradations.push(ArmDegradation::new(
            SoftFallbackBranch::Vector,
            DegradationReason::EmbedderOverloaded,
        ));
        result
    }

    #[test]
    fn hybrid_search_reports_embedder_overloaded_degradation() {
        let run = SearchRun::from_result(overloaded_hybrid_result());
        assert_eq!(
            search_degradations(SearchMode::Hybrid, &run, true, false),
            vec![entry("vector", "embedder_absent"), entry("vector", "embedder_overloaded")]
        );
        assert_eq!(
            shape::canonical_degradation(search_degradations(
                SearchMode::Hybrid,
                &run,
                false,
                false
            )),
            vec![
                entry("vector", "embedder_absent"),
                entry("vector", "embedder_overloaded"),
                entry("vector", "embedder_unavailable")
            ],
            "the existing entries stay"
        );
        // With query_vector supplied, ONLY adapter-synthesized embedder_unavailable is suppressed;
        // engine-emitted run.soft_fallback and run.degradations are still forwarded.
        let mut with_fallback = run;
        with_fallback.soft_fallback = Some(SoftFallbackBranch::Text);
        assert_eq!(
            shape::canonical_degradation(search_degradations(
                SearchMode::Hybrid,
                &with_fallback,
                false,
                true
            )),
            vec![
                entry("text", "soft_fallback"),
                entry("vector", "embedder_absent"),
                entry("vector", "embedder_overloaded"),
            ],
            "only embedder_unavailable is suppressed when query_vector is present"
        );
    }
}

#[cfg(test)]
mod compact_render_tests {
    use super::*;

    fn search_output() -> SearchOutput {
        SearchOutput {
            envelope: envelope("s", 1, 0, None, Vec::new(), 4000),
            mode: ModeWord::Hybrid,
            response_id: "r1-0000000000000000".into(),
            results: vec![Hit {
                scored_bytes: None,
                reference: "l:a".into(),
                kind: "note".into(),
                snippet: "river".into(),
                snippet_cut: false,
                snippet_anchor: "whole".into(),
                highlights: None,
                source_id: None,
                score: 0.123456,
                arm: "text".into(),
                ce_score: Some(0.987654),
                evidence_ref: None,
                artifact_revision_id: None,
                properties: None,
                properties_cut: None,
            }],
            completeness: crate::output::Completeness::Complete,
            verdict: None,
            continuation: None,
            continuation_exact: None,
            frozen_context: None,
            explanation: None,
            grouping: None,
            hints: Vec::new(),
        }
    }

    #[test]
    fn compact_search_rows_include_ce_score() {
        let output = search_output();
        let text = render_search(&output);
        assert!(text.contains("score=0.123 ce=0.988"), "{text}");
        assert_eq!(output.results[0].score, 0.123456);
        assert_eq!(output.results[0].ce_score, Some(0.987654));
    }

    #[test]
    fn compact_search_signal_keeps_full_explanation_json() {
        let mut output = search_output();
        output.explanation = Some(ExplanationOut::Detail {
            trace: TraceOut {
                query_chars: 5,
                k: 1,
                rerank_depth: 3,
                pool_n: 7,
                alpha: 0.25,
                use_graph_arm: true,
                recency: false,
                embedder_id: "none".into(),
                ce_active: false,
                vector_hits: 0,
                text_hits: 1,
                graph_hits: 0,
                dropped_edge_hits: 2,
                timings_ms: None,
                graph_frontier: None,
            },
            per_hit: vec![PerHitOut {
                reference: "l:a".into(),
                arm: "text".into(),
                vector_rank: None,
                text_rank: Some(1),
                graph_rank: None,
                fused_score: 0.123456,
                ce_score: Some(0.987654),
                blended: 0.222222,
            }],
        });
        let text = render_search(&output);
        let per_hit = text
            .lines()
            .find_map(|line| line.strip_prefix("  explain: "))
            .expect("one complete JSON per-hit explanation");
        assert_eq!(
            serde_json::from_str::<Value>(per_hit).unwrap(),
            serde_json::json!({
                "ref":"l:a", "arm":"text", "vector_rank":null, "text_rank":1, "graph_rank":null,
                "fused_score":0.123456, "ce_score":0.987654, "blended":0.222222
            })
        );
        let trace = text.lines().find_map(|line| line.strip_prefix("explanation: ")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(trace).unwrap(),
            serde_json::json!({"trace":{
                "query_chars":5,"k":1,"rerank_depth":3,"pool_n":7,"alpha":0.25,
                "use_graph_arm":true,"recency":false,"embedder_id":"none","ce_active":false,
                "vector_hits":0,"text_hits":1,"graph_hits":0,"dropped_edge_hits":2
            }})
        );
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(64))]
        #[test]
        fn compact_search_signal_roundtrips_refs_and_requested_highlights(
            chars in proptest::collection::vec(proptest::sample::select(vec!['a',' ','"','\\','\r','\n','|','é','😀']), 1..40),
            empty in proptest::bool::ANY,
        ) {
            let mut output = search_output();
            let reference = format!("l:{}", chars.into_iter().collect::<String>());
            output.results[0].reference = reference.clone();
            output.results[0].highlights = Some(if empty { Vec::new() } else { vec![(0,5)] });
            let text = render_search(&output);
            let row = text.lines().find(|line| line.starts_with('"')).unwrap();
            let mut decoder = serde_json::Deserializer::from_str(row).into_iter::<String>();
            proptest::prop_assert_eq!(decoder.next().unwrap().unwrap(), reference);
            let expected = if empty { " hl=[] | river" } else { " hl=0-5 | river" };
            proptest::prop_assert!(row.contains(expected), "{row}");
        }
    }

    #[test]
    fn compact_orient_keeps_all_real_fields_and_only_approved_omissions() {
        let output = OrientOutput {
            vector_coverage: CoverageOut::from(&fathomdb_sdk::StoredHeadCoverageV1::Unavailable {
                population: "stored_mapped_spans",
                profile: fathomdb_sdk::StoredHeadCoverageProfile {
                    key: "default".into(),
                    name: "test".into(),
                    revision: "1".into(),
                    dimension: 8,
                },
                reason: fathomdb_sdk::StoredHeadCoverageUnavailableReason::CacheCold,
            }),
            envelope: envelope("s", 1, 0, None, Vec::new(), 4000),
            projections: vec![ProjectionRow {
                entity_class: "node".into(),
                name: "text".into(),
                roles: vec!["searchable".into()],
                fts: true,
                vector: false,
            }],
            projection_status: ProjectionStatusOut {
                runtime_embedder_available: false,
                runtime_unavailability_reason: "no_runtime".into(),
                projections: vec![ProjectionDenseRow {
                    entity_class: "node".into(),
                    name: "text".into(),
                    dense_readiness: "not_declared".into(),
                }],
                vector_unsupported_kinds: vec!["edgekind".into()],
            },
            embedding_readiness: EmbeddingReadinessOut {
                state: "blocked".into(),
                usable_embedder: false,
                pending_count: 2,
                affected_kinds: vec!["note".into()],
            },
            kinds: CatalogKindsOut {
                status: CatalogStatusWord::Available,
                exact: true,
                time_capped: false,
                items: vec![CatalogKindCountOut {
                    kind: "note".into(),
                    name_complete: true,
                    count: 2,
                    exact: true,
                }],
            },
            counts: CatalogCountsOut {
                status: CatalogStatusWord::Available,
                exact: true,
                nodes: 2,
                edges: 0,
                operational_state_entries: 0,
                operational_mutation_entries: 0,
                nodes_exact: true,
                edges_exact: true,
                operational_state_exact: true,
                operational_mutations_exact: true,
            },
            schema: None,
            not_in_this_release: ["verdict"],
        };
        let text = render_orient(&output);
        let disclosure = r#"not_in_this_release=["verdict"]"#;
        assert_eq!(text.lines().filter(|line| *line == disclosure).count(), 1);
        for expected in [
            "orient store=\"s\" epoch=1 validity_instant=0 tokens=0/4000",
            disclosure,
            "projection \"text\" class=node roles=searchable fts=true vector=false dense=not_declared",
            "embedding: state=blocked usable_embedder=false pending=2 affected_kinds=[\"note\"]",
            "runtime_embedder: available=false reason=no_runtime",
            "vector_unsupported_kinds=[\"edgekind\"]",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        let coverage = text.lines().find_map(|line| line.strip_prefix("coverage: ")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(coverage).unwrap(),
            serde_json::json!({"status":"unavailable","population":"stored_mapped_spans","profile":{"key":"default","name":"test","revision":"1","dimension":8},"reason":"cache_cold"})
        );
        let kinds_line = text.lines().find_map(|line| line.strip_prefix("kinds: ")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(kinds_line).unwrap(),
            serde_json::json!({"status":"available","exact":true,"time_capped":false,"items":[{"kind":"note","name_complete":true,"count":2,"exact":true}]})
        );
        let counts_line = text.lines().find_map(|line| line.strip_prefix("counts: ")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(counts_line).unwrap(),
            serde_json::json!({"status":"available","exact":true,"nodes":2,"edges":0,"operational_state_entries":0,"operational_mutation_entries":0,"nodes_exact":true,"edges_exact":true,"operational_state_exact":true,"operational_mutations_exact":true})
        );
        let outside_disclosure =
            text.lines().filter(|line| *line != disclosure).collect::<Vec<_>>().join("\n");
        for omitted in ["state=unavailable", "verdict", "edge_kinds:", "property_keys:"] {
            assert!(!outside_disclosure.contains(omitted), "{text}");
        }

        // Opt-in schema adds compact `edge_kinds:` and `property_keys:` lines.
        let mut with_schema = output;
        with_schema.schema = Some(OrientSchemaOut {
            edge_kinds: CatalogKindsOut {
                status: CatalogStatusWord::Available,
                exact: true,
                time_capped: false,
                items: vec![CatalogKindCountOut {
                    kind: "cites".into(),
                    name_complete: true,
                    count: 3,
                    exact: true,
                }],
            },
            property_keys: CatalogPropertyKeysOut {
                status: CatalogStatusWord::Available,
                exact: true,
                time_capped: false,
                items: vec![CatalogPropertyKeyOut {
                    entity_class: "node".into(),
                    key: "tier".into(),
                    name_complete: true,
                    declared_filterable: true,
                    declared_searchable: false,
                }],
            },
        });
        let schema_text = render_orient(&with_schema);
        let ek_line =
            schema_text.lines().find_map(|line| line.strip_prefix("edge_kinds: ")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(ek_line).unwrap(),
            serde_json::json!({"status":"available","exact":true,"time_capped":false,"items":[{"kind":"cites","name_complete":true,"count":3,"exact":true}]})
        );
        let pk_line =
            schema_text.lines().find_map(|line| line.strip_prefix("property_keys: ")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(pk_line).unwrap(),
            serde_json::json!({"status":"available","exact":true,"time_capped":false,"items":[{"entity_class":"node","key":"tier","name_complete":true,"declared_filterable":true,"declared_searchable":false}]})
        );
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(64))]
        #[test]
        fn compact_fetch_frames_roundtrip_valid_utf8(
            chars in proptest::collection::vec(proptest::sample::select(vec!['a',' ','"','\\','\r','\n','|','é','😀']), 0..120),
        ) {
            let body = chars.into_iter().collect::<String>();
            let output = FetchOutput { envelope:envelope("s",1,0,None,Vec::new(),100000),
                items:vec![FetchItem::Record {reference:"l:a".into(),record:plain_record("note".into(),body.clone(),body.trim().is_empty(),None,None)}],hints:Vec::new() };
            let text = render_fetch(&output);
            let (_, framed) = text.split_once('\n').unwrap();
            let (header, framed) = framed.split_once('\n').expect("record header then verbatim body");
            let size = header.strip_prefix("record \"l:a\" kind=\"note\" bytes=")
                .expect("length-framed record header").split_whitespace().next().unwrap().parse::<usize>().unwrap();
            proptest::prop_assert_eq!(size,body.len());
            proptest::prop_assert_eq!(&framed.as_bytes()[..size],body.as_bytes());
            proptest::prop_assert_eq!(&framed.as_bytes()[size..],b"\n");
        }
    }

    #[test]
    fn compact_error_keeps_empty_candidates_and_complete_busy_details() {
        use crate::error::{Busy, BusyReason, ErrorClass, SdkErrorMeta};
        let candidates = ToolError {
            class: ErrorClass::InvalidRequest,
            code: "unknown_store",
            message: "store \"a\" is unknown".into(),
            remedy: "choose a store",
            correction: None,
            candidates: Some(Vec::new()),
            sdk_meta: None,
            busy: None,
        };
        let busy = ToolError {
            class: ErrorClass::Busy,
            code: "admission",
            message: "store \"a\" is busy".into(),
            remedy: "retry later",
            candidates: None,
            correction: None,
            sdk_meta: Some(Box::new(SdkErrorMeta {
                detail: Some("OverloadedError"),
                category: Some("capacity"),
                is_retryable: Some(true),
                validation: None,
            })),
            busy: Some(Box::new(Busy {
                reason: BusyReason::QueueFull,
                in_flight: 1,
                queued: 2,
                abandoned: 0,
                stuck: false,
            })),
        };
        let first = candidates.render();
        let second = busy.render();
        let mut missing = Vec::new();
        for (text,expected) in [
            (&first," message=\"store \\\"a\\\" is unknown\""),
            (&first," remedy=\"choose a store\""), (&first," candidates=[]"),
            (&second," detail=\"OverloadedError\""),
            (&second," busy={\"reason\":\"queue_full\",\"in_flight\":1,\"queued\":2,\"abandoned\":0,\"stuck\":false}"),
        ] { if !text.contains(expected) { missing.push(expected); } }
        assert!(missing.is_empty(), "missing {missing:?}; {first}; {second}");
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(64))]
        #[test]
        fn compact_expand_roundtrips_ordered_refs_and_line_bodies(
            bodies in proptest::collection::vec(proptest::collection::vec(proptest::sample::select(vec!['a',' ','"','\\','\r','\n','|','é','😀']),0..80),0..6),
        ) {
            let targets = bodies.iter().enumerate().map(|(i,chars)| Target {
                reference:format!("l:odd \" | é\r\n{i}"),kind:"note".into(),hop_count:1,
                terminal_edge_kind:"link".into(),body:chars.iter().collect(),body_cut:false,
                artifact_revision_id:None,graph_evidence_ref:None,
                terminal_edge_artifact_revision_id:None,terminal_edge_evidence_ref:None,
                properties:None,properties_cut:None,
            }).collect::<Vec<_>>();
            let output = ExpandOutput {envelope:envelope("s",1,0,None,Vec::new(),100000),targets,
                complete:true,bound:None,truncation_reason:None,next_cursor:None,frozen_context:None,hints:Vec::new()};
            let text = render_expand(&output);
            proptest::prop_assert!(text.starts_with("expand store=\"s\" epoch=1 validity_instant=0 targets="),"{text}");
            let rows = text.lines().skip(1).collect::<Vec<_>>();
            proptest::prop_assert_eq!(rows.len(),output.targets.len());
            for (row,target) in rows.iter().zip(&output.targets) {
                let mut decoder = serde_json::Deserializer::from_str(row).into_iter::<String>();
                proptest::prop_assert_eq!(decoder.next().unwrap().unwrap(),target.reference.clone());
                let expected = format!(" kind=\"note\" hop=1 edge=\"link\" | {}",target.body.replace(['\r','\n']," "));
                proptest::prop_assert_eq!(&row[decoder.byte_offset()..],expected);
            }
        }
    }

    #[test]
    fn compact_feedback_keeps_not_recorded_epoch_time_reason_and_budget() {
        let result = not_recorded("s", 7, NotRecordedReason::TextMode, 4000);
        let instant = result.structured["validity_instant"].as_i64().unwrap();
        let expected = format!("feedback store=\"s\" epoch=7 validity_instant={instant} status=not_recorded reason=text_mode tokens=");
        assert!(result.text.starts_with(&expected), "{}", result.text);
        assert!(!result.text.contains("state="));
    }
    #[test]
    fn final_budget_display_digit_boundaries_are_exact() {
        for used in [9_usize, 10, 99, 100, 999, 1000, 9999, 10000] {
            for cut in [false, true] {
                let header = format!("t tokens={used}/100000{}\n", if cut { " cut" } else { "" });
                let bytes = 4 * used - header.len();
                let body = format!("{}{}", "é".repeat(bytes / 2), "x".repeat(bytes % 2));
                let expected = format!("{header}{body}");
                let initial = format!("t tokens=0/100000\n{body}");
                assert_eq!(counted_text(&initial, 100000, cut), expected);
                assert_eq!(expected.len(), 4 * used);
            }
        }
        for used in [99_usize, 100, 999, 1000, 9999, 10000] {
            let mut expected = serde_json::json!({"body":"","budget":{"max_tokens":100000,"used_tokens":0,"cut":false}});
            let mut p = expected.clone();
            p.as_object_mut().unwrap().remove("budget");
            let base = serde_json::to_string(&expected).unwrap().len()
                + serde_json::to_string(&p).unwrap().len();
            let bytes = (4 * used - base - (used.to_string().len() - 1)) / 2;
            expected["body"] =
                serde_json::json!(format!("{}{}", "é".repeat(bytes / 2), "x".repeat(bytes % 2)));
            expected["budget"]["used_tokens"] = serde_json::json!(used);
            let mut p = expected.clone();
            p.as_object_mut().unwrap().remove("budget");
            let json = serde_json::to_string(&expected).unwrap();
            assert_eq!(
                (json.len() + serde_json::to_string(&p).unwrap().len()).div_ceil(4),
                used,
                "independent authored specimen"
            );
            let mut initial = expected.clone();
            initial["budget"]["used_tokens"] = serde_json::json!(0);
            let (actual, whole) = finish(&initial, "t tokens=0/100000".into(), 100000, false);
            assert_eq!(actual.structured, expected);
            assert_eq!(whole, (2 * json.len()).div_ceil(4) as u64);
        }
    }
}

#[cfg(test)]
mod ce_controls_tests {
    use super::*;

    #[test]
    fn mcp_ce_controls_are_recognized_and_explicitly_refused_with_sdk_guidance() {
        for value in [
            serde_json::json!({"ce_observations": true}),
            serde_json::json!({"ce_windows": {"max_windows": 2, "max_total_pairs": 40}}),
        ] {
            let args: SearchArgs = serde_json::from_value(value).unwrap();
            let error = reject_unsupported_ce(&args).unwrap_err();
            assert_eq!(error.code, "bad_argument");
            assert!(error.message.contains("SDK"));
        }
        for value in [serde_json::json!({}), serde_json::json!({"ce_observations": false})] {
            let args: SearchArgs = serde_json::from_value(value).unwrap();
            assert!(reject_unsupported_ce(&args).is_ok());
        }
        assert!(serde_json::from_value::<SearchArgs>(serde_json::json!({"ce_observations": null}))
            .is_err());
        assert!(serde_json::from_value::<SearchArgs>(serde_json::json!({"ce_windows": {"max_windows": 2, "max_total_pairs": 40, "stride": 10}})).is_err());
    }
}
