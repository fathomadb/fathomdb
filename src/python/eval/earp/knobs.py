"""The knob catalog.

Keyed on **whether a concrete SDK call path exists** -- never on whether a knob
happens to be an `EngineConfig` field. All five per-engine settings now reach
native open; the slow threshold also retains its post-open setter. The three
GPU memory pool settings (0.8.28) reach native open too, but are fixed once per
process, so they are held constant rather than varied per scenario.

Completeness is asserted by two BOUNDED introspections -- over `EngineConfig`'s
fields and over the search signatures -- each asserting coverage of a known
surface rather than letting reflection define the surface. A hand-maintained
list can under-cover as easily as it can misclassify, and the first revision of
this catalog omitted eight real call paths.
"""

from __future__ import annotations

from eval.earp.schema.models import KnobClass, KnobEntry

CATALOG: tuple[KnobEntry, ...] = (
    KnobEntry(
        name="use_default_embedder",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.open(use_default_embedder=)",
        witness="open_report.default_embedder",
        reason="Selects the pinned default embedder at native open.",
    ),
    KnobEntry(
        name="slow_threshold_ms",
        classification=KnobClass.RUNTIME,
        call_path="Engine.open(config=).slow_threshold_ms",
        witness="slow_operation_event",
        reason="Open-time threshold and subsequent setter both reach native consumers.",
    ),
    KnobEntry(
        name="profiling",
        classification=KnobClass.OBSERVABILITY,
        call_path="Engine.set_profiling",
        witness="search_result.explanation",
        reason="Sibling setter of slow_threshold_ms.",
    ),
    KnobEntry(
        name="embedder_pool_size",
        classification=KnobClass.RUNTIME,
        call_path="Engine.open(config=).embedder_pool_size",
        witness="embed_dispatch_capacity",
        reason="Bounds engine-owned provider execution and waiting capacity.",
    ),
    KnobEntry(
        name="scheduler_runtime_threads",
        classification=KnobClass.RUNTIME,
        call_path="Engine.open(config=).scheduler_runtime_threads",
        witness="projection_worker_connection_count",
        reason="Selects projection workers and row admission capacity.",
    ),
    KnobEntry(
        name="provenance_row_cap",
        classification=KnobClass.RUNTIME,
        call_path="Engine.open(config=).provenance_row_cap",
        witness="retained_provenance_rows",
        reason="Controls provenance pruning; zero disables retention.",
    ),
    KnobEntry(
        name="embedder_call_timeout_ms",
        classification=KnobClass.RUNTIME,
        call_path="Engine.open(config=).embedder_call_timeout_ms",
        witness="provider_deadline_outcome",
        reason="Sets the absolute queue-plus-service provider deadline.",
    ),
    *(
        KnobEntry(
            name=name,
            classification=KnobClass.HELD_CONSTANT,
            call_path=None,
            witness=None,
            reason=(
                "GPU memory pool setting (0.8.28 Slice 31). It changes only how CUDA "
                "memory is allocated, never a result, and it is fixed once per "
                "process: a later open with another value raises "
                "InvalidArgumentError. A per-scenario value cannot be honoured in a "
                "process that opens several engines, so EARP leaves it to the "
                "FATHOMDB_POOL_* environment (or its default) for the whole run."
            ),
        )
        for name in ("cuda_pool", "cuda_pool_max_size", "cuda_pool_release_threshold")
    ),
    KnobEntry(
        name="query_stop_words",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.open(config=).query_stop_words",
        witness="open_report.stop_words_sha256",
        reason=(
            "Query stop words (0.8.28 Slice 41): changes which query tokens every "
            "text-query compile keeps, so it alters text and fused rankings. Fixed "
            "per opened engine and recorded as a hash on the open report and trace."
        ),
    ),
    KnobEntry(
        name="physical_erasure_policy",
        classification=KnobClass.HELD_CONSTANT,
        call_path=None,
        witness=None,
        reason=(
            "Persisted erasure lifecycle policy (0.8.28 Slice 85). EARP uses the "
            "default autonomous profile and does not schedule physical-erasure "
            "maintenance. Policy is held constant rather than swept as a "
            "retrieval setting; changing it changes maintenance ownership."
        ),
    ),
    KnobEntry(
        name="scope_policy",
        classification=KnobClass.HELD_CONSTANT,
        call_path=None,
        witness=None,
        reason=(
            "Caller scope isolation policy (0.8.32 Slice 20). EARP evaluates "
            "retrieval quality under the default single-scope posture rather than "
            "sweeping tenant/caller access-control boundaries as a retrieval knob."
        ),
    ),
    KnobEntry(
        name="sync_mode",
        classification=KnobClass.HELD_CONSTANT,
        call_path=None,
        witness=None,
        reason=(
            "WAL durability sync mode (0.8.32 Slice 50, ADR-0.8.32 #101). Selects "
            "SQLite PRAGMA synchronous (NORMAL default vs FULL per-commit fsync); "
            "it changes durability/latency semantics, never retrieval results, so "
            "EARP holds it constant at the library default."
        ),
    ),
    KnobEntry(
        name="wal_replication_mode",
        classification=KnobClass.HELD_CONSTANT,
        call_path=None,
        witness=None,
        reason=(
            "WAL replication coordination mode (0.8.38 Slice 40, ADR-0.8.38 #109). "
            "Selects standard managed checkpointing vs opt-in external Litestream "
            "mode (wal_autocheckpoint=0 + mandatory explicit_maintenance); it alters "
            "WAL shipping/checkpointing coordination, never retrieval results, so "
            "EARP holds it constant at the library default."
        ),
    ),
    KnobEntry(
        name="vector_retention",
        classification=KnobClass.HELD_CONSTANT,
        call_path=None,
        witness=None,
        reason=(
            "Persisted vector retention mode (0.8.40 Slice 50, ADR-0.8.40 #116). "
            "Selects all_revisions (default) vs opt-in active_only inline retirement "
            "of superseded vector slots; active-head retrieval results are identical, "
            "so EARP holds it constant at the library default."
        ),
    ),
    KnobEntry(
        name="rerank_depth",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(rerank_depth=)",
        witness="query_trace.rerank_depth",
        reason="CE rerank depth; alters the returned ranking.",
    ),
    KnobEntry(
        name="use_graph_arm",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(use_graph_arm=)",
        witness="query_trace.use_graph_arm",
        reason="Adds a third RRF arm; alters the fused ranking.",
    ),
    KnobEntry(
        name="graph_seed",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(graph_seed=)",
        witness="search_result.explanation",
        reason="Selects graph-arm seed strategy (graph_fts, fused_top_k, or both); alters graph-arm candidates.",
    ),
    KnobEntry(
        name="graph_seed_k",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(graph_seed_k=)",
        witness="search_result.explanation",
        reason="Caps unique fused/reranked seed nodes for graph_seed=fused_top_k|both; alters graph-arm candidates.",
    ),
    KnobEntry(
        name="graph_edge_kinds",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(graph_edge_kinds=)",
        witness="search_result.explanation",
        reason="Restricts graph-arm edge kinds traversed; alters graph-arm candidates.",
    ),
    KnobEntry(
        name="graph_edge_predicates",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(graph_edge_predicates=)",
        witness="search_result.explanation",
        reason="Restricts graph-arm edges via closed typed inline property predicates; alters graph-arm candidates.",
    ),
    KnobEntry(
        name="alpha",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(alpha=)",
        witness="query_trace.alpha",
        reason=(
            "Branch weighting. The engine CLAMPS out-of-range values rather than "
            "refusing, so the resolver bounds it instead."
        ),
    ),
    KnobEntry(
        name="pool_n",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(pool_n=)",
        witness="query_trace.pool_n",
        reason="CE-rerank POOL SIZE -- not a result-depth control, and not a way around the depth cap.",
    ),
    KnobEntry(
        name="ce_windows",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(ce_windows=)",
        witness="search_result.ce_observations.policy_id",
        reason=(
            "Bounded sampled-window CE can change scores, ranking and pair-budget "
            "admission; its receipt records policy, winners and work. The same "
            "control exists on frozen/evidence SDK routes. EARP v1 does not expose "
            "this config key: its closed schema rejects it rather than forwarding "
            "an unconverted JSON dict as CeWindowOptions."
        ),
    ),
    KnobEntry(
        name="collapse",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(collapse=)",
        witness="search_result.grouping.policy_id",
        reason=(
            "Bounded per-group row quota over a declared filterable property; "
            "alters candidate admission and returned rows across ordinary, frozen, "
            "text, projected-text, and evidence search routes. Public grouping "
            "diagnostics are OBSERVABILITY. EARP v1 does not expose this config "
            "key: its closed schema rejects it rather than forwarding an "
            "unconverted JSON dict as CollapseOptions."
        ),
    ),
    KnobEntry(
        name="query_vector",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(query_vector=)",
        witness="query_trace.embedder_id",
        reason=(
            "Compatible caller-supplied precomputed query vector targeting the "
            "stored default profile; enables dense vector retrieval without a "
            "runtime embedder across ordinary, frozen, and evidence search routes "
            "and alters dense candidate rankings. EARP v1 does not expose this "
            "config key: its closed schema rejects it rather than forwarding an "
            "unconverted JSON dict as QueryVectorInput."
        ),
    ),
    KnobEntry(
        name="limit",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(limit=)",
        witness="search_result.n",
        reason=(
            "The public result limit (0.8.22 Slice 18): bounds visible result "
            "cardinality on every search verb, and with it the deepest measurable K. "
            "Witnessed by exact cardinality."
        ),
    ),
    KnobEntry(
        name="explain",
        classification=KnobClass.OBSERVABILITY,
        call_path="Engine.search(explain=)",
        witness="search_result.explanation",
        reason="Produces the Explanation/QueryTrace sidecar; changes no result.",
    ),
    KnobEntry(
        name="snippet",
        classification=KnobClass.OBSERVABILITY,
        call_path="Engine.search(snippet=)",
        witness="search_result.snippets",
        reason="Produces the EP-17 match-centred snippet sidecar; changes no result.",
    ),
    KnobEntry(
        name="hints",
        classification=KnobClass.OBSERVABILITY,
        call_path="Engine.search(hints=)",
        witness="search_result.hints",
        reason="Produces the opt-in agent search hints sidecar; changes no result.",
    ),
    KnobEntry(
        name="ce_observations",
        classification=KnobClass.OBSERVABILITY,
        call_path="Engine.search(ce_observations=)",
        witness="search_result.ce_observations",
        reason=(
            "Requests actual CE score/status, pool and work receipts without "
            "selecting a window policy. The same control exists on frozen/evidence "
            "SDK routes. Catalog coverage describes that SDK capability; EARP v1 "
            "keeps this config key unexposed and rejects it through its closed schema."
        ),
    ),
    KnobEntry(
        name="view",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(view=)",
        witness="query_trace.view",
        reason="Changes which nodes are eligible for retrieval, so it can move a recall number.",
    ),
    KnobEntry(
        name="filter",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search(filter=)",
        witness="query_trace.filter",
        reason="Restricts the candidate set. No config surface yet; recorded so it cannot be forgotten.",
    ),
    KnobEntry(
        name="projection_name",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.search_projected_text(name=)",
        witness="search_result.projection_cursor",
        reason="The projection queried. Required positional -- without it the call cannot run.",
    ),
    KnobEntry(
        name="depth",
        classification=KnobClass.SEMANTIC,
        call_path="graph.search_expand(depth=)",
        witness="expanded_node.hops",
        reason="BFS traversal depth on the graph-expansion path.",
    ),
    KnobEntry(
        name="source_type",
        classification=KnobClass.SEMANTIC,
        call_path="graph.search_expand(source_type=)",
        witness="expanded_node.source_type",
        reason="Traversal filter; restricts the expanded set.",
    ),
    KnobEntry(
        name="kind",
        classification=KnobClass.SEMANTIC,
        call_path="graph.search_expand(kind=)",
        witness="expanded_node.kind",
        reason="Traversal filter; restricts the expanded set.",
    ),
    KnobEntry(
        name="created_after",
        classification=KnobClass.SEMANTIC,
        call_path="graph.search_expand(created_after=)",
        witness="expanded_node.created_at",
        reason="Traversal filter; restricts the expanded set.",
    ),
    KnobEntry(
        name="status",
        classification=KnobClass.SEMANTIC,
        call_path="graph.search_expand(status=)",
        witness="expanded_node.status",
        reason="Traversal filter; restricts the expanded set.",
    ),
    KnobEntry(
        name="enable_telemetry",
        classification=KnobClass.OBSERVABILITY,
        call_path="Engine.enable_telemetry",
        witness="open_report.telemetry",
        reason="Opt-in, no-egress telemetry; changes no result.",
    ),
    KnobEntry(
        name="drain",
        classification=KnobClass.RUNTIME,
        call_path="Engine.drain(timeout_s=)",
        witness="open_report.embedder_events",
        reason=(
            "Determines whether async projection work is visible before search. "
            "Not a relevance lever, but it CAN move a recall number, so it is "
            "recorded rather than treated as inert."
        ),
    ),
    KnobEntry(
        name="projections.declare",
        classification=KnobClass.SEMANTIC,
        call_path="Engine.configure_projections(specs=)",
        witness="projection_witnesses.configure_delta",
        reason=(
            "REPLACES the pre-S7 `configure_projections` INDEXING entry -- one call "
            "path, one entry. That entry classified the capability before any config "
            "could express it; now that `scenario.projections.declare` can, the "
            "config-facing name and SEMANTIC (it alters stored data and results) are "
            "the truthful record. Fresh database per scenario by policy."
        ),
    ),
    KnobEntry(
        name="projections.readiness_timeout_s",
        classification=KnobClass.RUNTIME,
        call_path="fathomdb.read.projections",
        witness="projection_witnesses.readiness",
        reason=(
            "Bound on the vector-readiness poll. A spec still `embedding` at the "
            "bound is the typed blocker dense_readiness_timeout, never an empty "
            "retrieval result."
        ),
    ),
    KnobEntry(
        name="fts_tokenizer",
        classification=KnobClass.UNSUPPORTED,
        call_path=None,
        witness=None,
        reason=(
            "No supported custom tokenizer implementations in the Python SDK; a "
            "stored identity is not proof of a runtime, so earp.v1 cannot honestly "
            "declare one."
        ),
    ),
    KnobEntry(
        name="vector_embedder",
        classification=KnobClass.UNSUPPORTED,
        call_path=None,
        witness=None,
        reason=(
            "Custom embedder implementations are unsupported by the Python SDK "
            "(earp.md); the only embedder lever is scenario.engine."
            "use_default_embedder."
        ),
    ),
    KnobEntry(
        name="projections.drop",
        classification=KnobClass.UNSUPPORTED,
        call_path=None,
        witness=None,
        reason=(
            "Scenarios own a fresh database per run, so there is never anything to "
            "drop; a drop surface would be untestable dead weight."
        ),
    ),
    KnobEntry(
        name="projections.source",
        classification=KnobClass.UNSUPPORTED,
        call_path=None,
        witness=None,
        reason=(
            "Nested source-segment projections are a wider surface than the "
            "witnesses S7 owes; deferred to keep the catalog honest."
        ),
    ),
    KnobEntry(
        name="priced_arm.mem0",
        classification=KnobClass.UNSUPPORTED,
        call_path=None,
        witness=None,
        reason=(
            "A dormant local-OSS Mem0OSSAdapter exists in r2_parity_eval, but its "
            "commissioning as a priced EARP arm stays an HITL scope decision; S9 "
            "ships the enforcement machinery plus exactly one adapter (the R2 "
            "identical-answerer) so the money gate is the slice's center."
        ),
    ),
    KnobEntry(
        name="priced_arm.extractor",
        classification=KnobClass.UNSUPPORTED,
        call_path=None,
        witness=None,
        reason=(
            "No in-repo extractor answerer protocol is in standing use; building "
            "a new network adapter inside S9 would dilute the money gate, and its "
            "commissioning is an HITL scope decision."
        ),
    ),
    KnobEntry(
        name="priced_arm.gpu",
        classification=KnobClass.UNSUPPORTED,
        call_path=None,
        witness=None,
        reason=(
            "The GPU arm has no in-repo answerer protocol in standing use; its "
            "commissioning is an HITL scope decision, recorded here so its "
            "absence is a refusal rather than silence."
        ),
    ),
    KnobEntry(
        name="attach_logging_subscriber",
        classification=KnobClass.OBSERVABILITY,
        call_path="Engine.attach_logging_subscriber(logger)",
        witness="LogRecord.fathomdb",
        reason=(
            "Opt-in bounded engine and SQLite diagnostic delivery to a caller-owned "
            "Python logger; overload is reported through dropped_records."
        ),
    ),
)

CATALOG_BY_NAME = {entry.name: entry for entry in CATALOG}

__all__ = ["CATALOG", "CATALOG_BY_NAME"]
