"""Slice 57 (E57-1 & E57-1b) — Real-World & Forward-Looking Consumer E2E Suite.

Covers Tiers 1, 2, and 5 (`MTP-W1..W5`, `MTP-R1..R7`, `MTP-L1..L2`, `MTP-E1..E4`,
`MTP-T1..T3`, `MTP-F1..F4`) against the real checkout-owned Python wheel.

CI-safe default mode (`FATHOMDB_SKIP_NETWORK_TESTS=1` without `FATHOMDB_S57_FULL=1`):
runs strictly provider-free (`use_default_embedder=False`) with bounded corpus sizes.

Full campaign mode (`FATHOMDB_S57_FULL=1`, optionally with `FATHOMDB_S57_SCALE_50K=1`
and `FATHOMDB_S57_BULK_50MB=1`): hard-requires (`assert`, zero skips) real BGE
`default-embedder` + TinyBERT `default-reranker`, runs 1k/10k/50k scaling,
5,000-source large-metadata erasure, and ~50 MiB bulk transcript import.
"""

from __future__ import annotations

import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import statistics
import subprocess
import threading
import time
from typing import Any, cast

import pytest

import fathomdb
from fathomdb import (
    ActuationBatchV1,
    ActuationOperationV1,
    CeWindowOptions,
    CollapseOptions,
    CurrentGraphReadContextV1,
    Engine,
    EngineConfig,
    EvidencePackInput,
    EvidencePackOptions,
    EvidenceResolveManyRequestV1,
    EvidenceSearchRequestV1,
    FrozenGraphReadContextV1,
    GraphExpandRequestV1,
    GraphExplicitSeedV1,
    GraphEvidenceResolveRequestV1,
    IdSpace,
    PageRequestV1,
    ProjectionSpec,
    PropertyPredicate,
    ReadContextV1,
    ReadView,
    ScopePolicy,
    SearchFilter,
    SnippetOptions,
    SourceLocator,
    graph,
    map_ce_winner_to_evidence,
    pack_evidence,
    read,
    rerank,
    snippet_for,
)
from fathomdb.errors import EvidenceError, FrozenReadError, InvalidArgumentError

FULL_MODE = os.environ.get("FATHOMDB_S57_FULL") == "1"
SCALE_50K = os.environ.get("FATHOMDB_S57_SCALE_50K") == "1"
BULK_50MB = os.environ.get("FATHOMDB_S57_BULK_50MB") == "1"
SKIP_NET = bool(os.environ.get("FATHOMDB_SKIP_NETWORK_TESTS"))
USE_ML = FULL_MODE or (not SKIP_NET)
METRICS_OUT = os.environ.get("FATHOMDB_S57_METRICS_OUT", "")

REPO_ROOT = Path(__file__).resolve().parents[3]
CLI_BIN = Path(
    os.environ.get("FATHOMDB_S57_CLI_BIN", str(REPO_ROOT / "target" / "release" / "fathomdb"))
)

_METRICS: dict[str, Any] = {}


def _record_metric(key: str, value: Any) -> None:
    _METRICS[key] = value
    if METRICS_OUT:
        out_path = Path(METRICS_OUT)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        existing: dict[str, Any] = {}
        if out_path.is_file():
            try:
                existing = json.loads(out_path.read_text(encoding="utf-8"))
            except json.JSONDecodeError:
                existing = {}
        existing.update(_METRICS)
        out_path.write_text(json.dumps(existing, indent=2) + "\n", encoding="utf-8")


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _rss_mib() -> float:
    try:
        for line in Path("/proc/self/status").read_text(encoding="utf-8").splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) / 1024.0
    except OSError:
        pass
    return 0.0


def _fd_count() -> int:
    try:
        return len(list(Path("/proc/self/fd").iterdir()))
    except OSError:
        return 0


def _canonical_node_op(
    logical_id: str,
    kind: str,
    body: str,
    source_id: str,
    rev_id: str,
    sv_id: str,
    *,
    properties: dict[str, Any] | None = None,
    valid_from: int | None = None,
    valid_until: int | None = None,
) -> ActuationOperationV1:
    rec: dict[str, object] = {
        "kind": kind,
        "body": body,
        "source_id": source_id,
        "logical_id": logical_id,
        "provenance": {
            "schema_version": 1,
            "role": "canonical",
            "artifact_revision_id": rev_id,
            "source_version_id": sv_id,
        },
    }
    if properties is not None:
        rec["properties"] = properties
    if valid_from is not None:
        rec["valid_from"] = valid_from
    if valid_until is not None:
        rec["valid_until"] = valid_until
    return cast(ActuationOperationV1, {"type": "put_canonical_node", "record": rec})


def _derived_node_op(
    logical_id: str,
    kind: str,
    body: str,
    source_id: str,
    rev_id: str,
    sv_id: str,
    source_rev_id: str,
    source_body_sha256: str,
    locator: SourceLocator,
    *,
    properties: dict[str, Any] | None = None,
    valid_from: int | None = None,
    valid_until: int | None = None,
) -> ActuationOperationV1:
    rec: dict[str, object] = {
        "kind": kind,
        "body": body,
        "source_id": source_id,
        "logical_id": logical_id,
        "provenance": {
            "schema_version": 1,
            "role": "derived",
            "artifact_revision_id": rev_id,
            "source_version_id": sv_id,
            "source_revision_id": source_rev_id,
            "source_locator": locator,
            "canonical_source_hash": {"algorithm": "sha256", "digest_hex": source_body_sha256},
        },
    }
    if properties is not None:
        rec["properties"] = properties
    if valid_from is not None:
        rec["valid_from"] = valid_from
    if valid_until is not None:
        rec["valid_until"] = valid_until
    return cast(ActuationOperationV1, {"type": "put_derived_node", "record": rec})


def _derived_edge_op(
    logical_id: str,
    kind: str,
    src_node: str,
    dst_node: str,
    source_id: str,
    rev_id: str,
    sv_id: str,
    source_rev_id: str,
    source_body_sha256: str,
    *,
    properties: dict[str, Any] | None = None,
    t_valid: int | None = None,
    t_invalid: int | None = None,
) -> ActuationOperationV1:
    rec: dict[str, object] = {
        "kind": kind,
        "from": src_node,
        "to": dst_node,
        "source_id": source_id,
        "logical_id": logical_id,
        "provenance": {
            "schema_version": 1,
            "role": "derived",
            "artifact_revision_id": rev_id,
            "source_version_id": sv_id,
            "source_revision_id": source_rev_id,
            "source_locator": {"kind": "whole_body"},
            "canonical_source_hash": {"algorithm": "sha256", "digest_hex": source_body_sha256},
        },
    }
    if properties is not None:
        rec["properties"] = properties
    if t_valid is not None:
        rec["t_valid"] = t_valid
    if t_invalid is not None:
        rec["t_invalid"] = t_invalid
    return cast(ActuationOperationV1, {"type": "put_derived_edge", "record": rec})


def _dep_op(dep_id: str, src_rev: str, drv_rev: str) -> ActuationOperationV1:
    return cast(
        ActuationOperationV1,
        {
            "type": "register_source_dependency",
            "dependency": {
                "schema_version": 1,
                "dependency_id": dep_id,
                "source_revision_id": src_rev,
                "derived_revision_id": drv_rev,
            },
        },
    )


def _configure_memex_projections(engine: Engine) -> None:
    specs: list[ProjectionSpec] = [
        ProjectionSpec(
            name="body",
            roles=frozenset({"searchable"}),
            fts=True,
            vector=USE_ML,
            vector_kinds=["adopted_memory", "transient_memory", "saved_chunk"] if USE_ML else None,
        ),
        ProjectionSpec(name="mms_basis", roles=frozenset({"filterable"}), entity_class="edge"),
        ProjectionSpec(name="compartment", roles=frozenset({"filterable"})),
        ProjectionSpec(name="mms_item", roles=frozenset({"filterable"})),
        ProjectionSpec(name="item_day", roles=frozenset({"filterable"})),
    ]
    for idx in range(1, 13):
        specs.append(ProjectionSpec(name=f"item_prop_{idx:02d}", roles=frozenset({"filterable"})))
    engine.configure_projections(specs)


def _run_cli_dpi_unbounded(db_path: Path) -> None:
    if not CLI_BIN.is_file():
        assert not FULL_MODE, f"FULL_MODE requires release CLI binary at {CLI_BIN}"
        return
    proc = subprocess.run(
        [str(CLI_BIN), "doctor", "data-plane-integrity", "--unbounded", "--json", str(db_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, f"CLI DPI failed rc={proc.returncode} out={proc.stdout} err={proc.stderr}"
    payload = json.loads(proc.stdout)
    assert payload["status"] == "clean", payload
    assert payload["report"]["complete"] is True, payload
    assert len(payload["report"]["findings"]) == 0, payload


def test_e57_1_day1_to_day30_ingest_saved_item_graph_and_ops(tmp_path: Path) -> None:
    """MTP-W1..W5, MTP-R1..R3, MTP-R5..R6: selective enrollment, 1.8-2.0 MiB saved item,
    semantic graph Paths A & B, mixed app-plane op_store, dual-view pagination, backup/compact."""
    db_path = tmp_path / "consumer_core.sqlite"
    engine = Engine.open(str(db_path), use_default_embedder=USE_ML)
    try:
        report = engine.open_report()
        if FULL_MODE:
            assert report.rerank_available is True, f"FULL_MODE requires TinyBERT CE reranker: {report}"

        _configure_memex_projections(engine)

        # 1. Selective vector enrollment + zero property leakage outside body (MTP-W1.1..W1.4).
        secret_prop_canary = "PROP_ONLY_NON_BODY_CANARY_9941"
        src_body = "User stated they prefer solar microgrid inverters in coastal Oregon."
        src_sha = _sha256(src_body)
        init_ops: list[ActuationOperationV1] = [
            _canonical_node_op(
                "ms-1", "memory_source", src_body, "src:w1", "rev-ms-1", "sv-w1",
                properties={"item_prop_01": secret_prop_canary},
            ),
            _derived_node_op(
                "am-1", "adopted_memory",
                "Coastal Oregon solar microgrid inverter preference verified by homeowner.",
                "src:w1", "rev-am-1", "sv-w1", "rev-ms-1", src_sha, {"kind": "whole_body"},
                properties={"compartment": "engineering", "item_prop_01": secret_prop_canary},
            ),
            _derived_node_op(
                "tm-1", "transient_memory",
                "Temporary installer callback scheduled for Tuesday morning.",
                "src:w1", "rev-tm-1", "sv-w1", "rev-ms-1", src_sha, {"kind": "whole_body"},
                valid_from=1_000,
                valid_until=2_000,
            ),
            _canonical_node_op(
                "mc-1", "memory_candidate", "Unadopted candidate note on battery bank",
                "src:w1", "rev-mc-1", "sv-w1-mc",
            ),
            _canonical_node_op(
                "ent-oregon", "mms_entity", "Coastal Oregon Solar Cooperative",
                "src:w1", "rev-ent-1", "sv-w1-ent",
            ),
            _canonical_node_op(
                "am-2", "adopted_memory",
                "Backup lithium iron phosphate battery bank sized at 20 kWh.",
                "src:w1b", "rev-am-2", "sv-w1b",
                properties={"compartment": "engineering"},
            ),
            _canonical_node_op(
                "am-inferred", "adopted_memory",
                "Speculative inferred wind turbine recommendation unrelated.",
                "src:w1c", "rev-am-inf", "sv-w1c",
                properties={"compartment": "engineering"},
            ),
            _canonical_node_op(
                "mi-1", "MemexItem", "Memex item metadata shell", "src:w1", "rev-mi-1", "sv-w1-mi"
            ),
            _canonical_node_op(
                "ct-1", "ConversationTurn", "Conversation turn discussing breaker panel amperage",
                "src:w1", "rev-ct-1", "sv-w1-ct",
            ),
            _derived_edge_op(
                "e-user-1", "mentions", "am-1", "ent-oregon", "src:w1", "rev-e1", "sv-w1",
                "rev-ms-1", src_sha, properties={"mms_basis": "user_stated"},
            ),
            _derived_edge_op(
                "e-user-2", "mentions", "ent-oregon", "am-2", "src:w1", "rev-e2", "sv-w1",
                "rev-ms-1", src_sha, properties={"mms_basis": "user_stated"},
            ),
            _derived_edge_op(
                "e-inferred-1", "mentions", "am-1", "am-inferred", "src:w1", "rev-e3", "sv-w1",
                "rev-ms-1", src_sha, properties={"mms_basis": "inferred"},
            ),
            _dep_op("dep-am-1", "rev-ms-1", "rev-am-1"),
            _dep_op("dep-tm-1", "rev-ms-1", "rev-tm-1"),
        ]
        rcpt = engine.actuate(
            cast(ActuationBatchV1, {"schema_version": 1, "operation_id": "op-w1", "operations": init_ops})
        )
        assert rcpt.outcome == "committed", rcpt
        engine.drain(timeout_s=30)

        # Verify zero outside-body property leakage into FTS/vector search.
        leak_text = engine.search_text_only(secret_prop_canary, limit=10)
        assert len(leak_text.results) == 0, f"property leaked into FTS search: {leak_text.results}"
        leak_hybrid = engine.search(secret_prop_canary, limit=10)
        assert all(h.branch == "vector" for h in leak_hybrid.results), (
            f"property leaked into lexical/hybrid arm: {leak_hybrid.results}"
        )

        # Verify selective vector enrollment in raw SQLite table.
        if USE_ML:
            con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
            try:
                enrolled_kinds = {
                    row[0]
                    for row in con.execute(
                        "SELECT DISTINCT n.kind FROM _fathomdb_vector_rows v "
                        "JOIN canonical_nodes n ON n.write_cursor = v.write_cursor"
                    ).fetchall()
                }
            finally:
                con.close()
            for excluded in ("memory_source", "memory_candidate", "mms_entity", "MemexItem", "ConversationTurn"):
                assert excluded not in enrolled_kinds, f"kind {excluded} should not be vector-enrolled"
            assert "adopted_memory" in enrolled_kinds

        # 2. 1.8-2.0 MiB saved item with 180 chunks (3 batches of 60 chunks = 120 ops each),
        # multi-byte UTF-8 CJK/emoji at span boundaries, planted fact at ~1.2 MiB, all 12 item props.
        chunk_count = 180
        chunk_target_idx = 118  # ~1.2 MiB into a ~1.85 MiB document
        chunk_texts: list[str] = []
        for idx in range(chunk_count):
            if idx == chunk_target_idx:
                core = (
                    "日本語🚀 CRITICAL_PLANTED_FACT_1200KB: Geothermal heat pump loop pressure "
                    "calibration threshold is 412.7 kPa for Cascade Ridge annex B. 🚀日本語"
                )
            else:
                core = f"日本語🚀 Routine engineering log section {idx:03d} standard telemetry filler. 🚀日本語"
            # Pad each chunk to ~10.4 KiB UTF-8 so 180 chunks ~= 1.87 MiB (< 2 MiB ceiling).
            pad_len = max(0, 10_400 - len(core.encode("utf-8")))
            chunk_texts.append(core + (" " + "a" * max(0, pad_len - 1)))

        source_body = "".join(chunk_texts)
        source_bytes = source_body.encode("utf-8")
        assert 1_800_000 <= len(source_bytes) <= 2_000_000, f"unexpected size {len(source_bytes)}"
        source_sha = _sha256(source_body)
        item_props = {f"item_prop_{i:02d}": f"val_{i:02d}" for i in range(1, 13)}
        item_props["mms_item"] = "it-big-01"

        # Actuate source + doc shell + item shell first.
        shell_rcpt = engine.actuate(
            cast(
                ActuationBatchV1,
                {
                    "schema_version": 1,
                    "operation_id": "op-big-shell",
                    "operations": [
                        _canonical_node_op(
                            "sr-big-01", "memory_source", source_body, "src:big-01",
                            "rev-sr-big-01", "sv-big-01", properties=item_props,
                        ),
                        _canonical_node_op(
                            "dl-big-01", "DocumentLink", "Saved manual link", "src:big-01",
                            "rev-dl-big-01", "sv-big-01-dl", properties=item_props,
                        ),
                        _canonical_node_op(
                            "it-big-01", "MemexItem", "Saved 1.9 MiB technical manual", "src:big-01",
                            "rev-it-big-01", "sv-big-01-it", properties=item_props,
                        ),
                    ],
                },
            )
        )
        assert shell_rcpt.outcome == "committed"

        # Compute exact UTF-8 byte spans and actuate 180 chunks in 3 batches of 60 (120 ops each).
        spans: list[tuple[int, int]] = []
        offset = 0
        for ct in chunk_texts:
            blen = len(ct.encode("utf-8"))
            spans.append((offset, offset + blen))
            offset += blen

        for batch_idx in range(3):
            start_i = batch_idx * 60
            end_i = start_i + 60
            ops: list[ActuationOperationV1] = []
            for idx in range(start_i, end_i):
                s_b, e_b = spans[idx]
                rev_k = f"rev-k-big-{idx:03d}"
                ops.append(
                    _derived_node_op(
                        f"k-big-{idx:03d}",
                        "saved_chunk",
                        chunk_texts[idx],
                        "src:big-01",
                        rev_k,
                        "sv-big-01",
                        "rev-sr-big-01",
                        source_sha,
                        {"kind": "utf8_bytes", "start_inclusive": str(s_b), "end_exclusive": str(e_b)},
                        properties=item_props,
                    )
                )
                ops.append(_dep_op(f"dep-k-big-{idx:03d}", "rev-sr-big-01", rev_k))
            assert len(ops) == 120
            b_rcpt = engine.actuate(
                cast(
                    ActuationBatchV1,
                    {"schema_version": 1, "operation_id": f"op-big-chunks-{batch_idx}", "operations": ops},
                )
            )
            assert b_rcpt.outcome == "committed", b_rcpt
        engine.drain(timeout_s=120)

        # Query planted fact at 1.2 MiB with frozen evidence resolution + verbatim byte check.
        fctx = engine.freeze_read_context(
            ReadContextV1(
                view=ReadView(),
                eligibility=SearchFilter(
                    property_predicates=[PropertyPredicate("item_prop_12", "eq", "val_12")],
                ),
            )
        )
        ev_res = engine.search_with_evidence(
            EvidenceSearchRequestV1(
                query="CRITICAL_PLANTED_FACT_1200KB geothermal heat pump 412.7 kPa Cascade Ridge",
                context=fctx,
                limit=5,
                rerank_depth=20 if USE_ML else 0,
                pool_n=40 if USE_ML else 0,
            )
        )
        top_ids = [h.id.value for h in ev_res.search_result.results]
        target_chunk_id = f"k-big-{chunk_target_idx:03d}"
        assert target_chunk_id in top_ids[:5], f"expected {target_chunk_id} in top-5, got {top_ids}"

        ev_refs = [entry.evidence_ref for entry in ev_res.evidence]
        resolved_items = engine.resolve_evidence_many(
            EvidenceResolveManyRequestV1(evidence_refs=ev_refs, context=fctx)
        )
        target_pos = top_ids.index(target_chunk_id)
        target_resolved = resolved_items[target_pos].resolved
        assert target_resolved is not None
        loc = target_resolved.locator
        assert loc["kind"] == "utf8_bytes"
        assert isinstance(loc["start_inclusive"], str)
        assert isinstance(loc["end_exclusive"], str)
        s_byte = int(loc["start_inclusive"])
        e_byte = int(loc["end_exclusive"])
        assert source_bytes[s_byte:e_byte].decode("utf-8") == target_resolved.evidence_text
        assert "CRITICAL_PLANTED_FACT_1200KB" in target_resolved.evidence_text

        # Exact 2 MiB ceiling doc actuates, indexes, and erases cleanly.
        exact_2mib = "EXACT_2MIB_ANCHOR " + ("z" * (2 * 1024 * 1024 - len("EXACT_2MIB_ANCHOR ")))
        assert len(exact_2mib.encode("utf-8")) == 2 * 1024 * 1024
        ceil_rcpt = engine.actuate(
            cast(
                ActuationBatchV1,
                {
                    "schema_version": 1,
                    "operation_id": "op-2mib-ceiling",
                    "operations": [
                        _canonical_node_op(
                            "doc-2mib", "memory_source", exact_2mib, "src:2mib",
                            "rev-2mib", "sv-2mib",
                        )
                    ],
                },
            )
        )
        assert ceil_rcpt.outcome == "committed"
        engine.drain(timeout_s=30)
        assert any(h.id.value == "doc-2mib" for h in engine.search("EXACT_2MIB_ANCHOR", limit=5).results)
        engine.erase_source("src:2mib")
        assert read.get(engine, "doc-2mib") is None

        # 3. Semantic graph Path A (graph arm filtered by mms_basis == user_stated) & Path B
        # (graph.neighbors + graph.expand + resolve_graph_evidence + standalone rerank).
        fctx_g = engine.freeze_read_context(ReadContextV1(view=ReadView()))
        path_a = engine.search_with_evidence(
            EvidenceSearchRequestV1(
                query="coastal Oregon solar microgrid",
                context=fctx_g,
                limit=10,
                include_explanation=True,
                use_graph_arm=True,
                graph_seed="fused_top_k",
                graph_edge_predicates=(PropertyPredicate("mms_basis", "eq", "user_stated"),),
            )
        )
        path_a_results = path_a.search_result.results
        path_a_ids = {h.id.value for h in path_a_results}
        assert "am-1" in path_a_ids
        if not USE_ML:
            assert "am-inferred" not in path_a_ids, "inferred edge must not leak into user_stated graph arm"
        else:
            expl = path_a.search_result.explanation
            assert expl is not None
            for h, pe in zip(path_a_results, expl.per_hit, strict=True):
                if h.id.value == "am-inferred":
                    assert pe.graph_rank is None, (
                        f"inferred edge must not leak into user_stated graph arm: {pe}"
                    )

        nbrs = graph.neighbors(engine, "am-1", depth=2, direction="outgoing")
        assert any(n.logical_id == "am-2" for n in nbrs.nodes)

        g_exp = graph.expand(
            engine,
            GraphExpandRequestV1(
                schema_version=1,
                seed=GraphExplicitSeedV1(
                    schema_version=1,
                    type="explicit",
                    logical_ids=(IdSpace(space="logical", value="am-1"),),
                ),
                direction="outgoing",
                edge_kinds=("mentions",),
                target_kinds=("mms_entity", "adopted_memory"),
                context=FrozenGraphReadContextV1(schema_version=1, type="frozen", context=fctx_g),
                max_depth=2,
                result_limit=20,
                max_work_units="200",
                include_explanation=True,
                include_evidence=True,
                edge_predicates=(PropertyPredicate("mms_basis", "eq", "user_stated"),),
            ),
        )
        exp_ids = {t.logical_id for t in g_exp.targets}
        assert "am-2" in exp_ids and "am-inferred" not in exp_ids
        if g_exp.evidence is not None and len(g_exp.evidence.entries) > 0:
            g_ev = engine.resolve_graph_evidence(
                GraphEvidenceResolveRequestV1(
                    evidence_ref=g_exp.evidence.entries[0].target_evidence_ref,
                    context=fctx_g,
                )
            )
            assert g_ev.artifact_revision_id

        if USE_ML:
            ranked = rerank(
                "coastal Oregon solar microgrid battery",
                [
                    {
                        "id": 1,
                        "body": "Backup lithium iron phosphate battery bank sized at 20 kWh.",
                        "score": 0.5,
                    },
                    {
                        "id": 2,
                        "body": "Unrelated soup recipe with carrots and onions.",
                        "score": 0.5,
                    },
                ],
                rerank_depth=2,
            )
            assert len(ranked) == 2
            assert ranked[0]["id"] == 1
            assert ranked[0]["ce_score"] is not None

        # 4. Mixed app-plane Engine.write (4 latest_state op_store collections, WMCommitment,
        # t_invalid edge closure, dual-view canonical_page, get_many up to 256, snippet_for).
        op_schemas = [
            {
                "admin_schema": {
                    "name": f"op_coll_{i}",
                    "kind": "latest_state",
                    "schema_json": '{"type":"object","properties":{"v":{"type":"integer"}},"required":["v"]}',
                    "retention_json": "{}",
                }
            }
            for i in range(1, 5)
        ]
        engine.write(op_schemas)
        engine.write(
            [
                {
                    "op_store": {
                        "collection": f"op_coll_{i}",
                        "record_key": f"rec-{i}",
                        "body": json.dumps({"v": i * 10}),
                    }
                }
                for i in range(1, 5)
            ]
        )
        assert len(read.operational_collections(engine)) >= 4
        st1 = read.operational_state(engine, "op_coll_1", "rec-1")
        assert st1 is not None and json.loads(st1.payload)["v"] == 10
        fctx_op = engine.freeze_read_context(ReadContextV1(view=ReadView()))
        st_page = read.operational_state_page(engine, "op_coll_1", fctx_op, PageRequestV1(limit=10))
        assert len(st_page.items) == 1

        # WMCommitment explain + ConversationTurn FTS + retirement.
        engine.write(
            [
                {
                    "kind": "WMCommitment",
                    "logical_id": "wmc-1",
                    "body": "Commitment to deliver quarterly hydro audit by Friday",
                    "source_id": "src:wmc",
                }
            ]
        )
        expl_res = engine.search("quarterly hydro audit", explain=True, limit=5)
        assert any(h.id.value == "wmc-1" for h in expl_res.results)
        assert expl_res.explanation is not None

        # MTP-W4.1 temporal window [1000, 2000) check for tm-1.
        assert read.get(engine, "tm-1", view=ReadView(valid_as_of=1500)) is not None
        assert read.get(engine, "tm-1", view=ReadView(valid_as_of=2500)) is None
        assert read.get(engine, "tm-1", view=ReadView(include_out_of_window=True)) is not None

        # MTP-R6.2 UTF-8 snippet_for on multi-byte Japanese + emoji body.
        target_body = chunk_texts[chunk_target_idx]
        target_bytes = target_body.encode("utf-8")
        needle_bytes = b"412.7 kPa"
        n_pos = target_bytes.index(needle_bytes)
        snip = snippet_for(
            target_body,
            [(n_pos, n_pos + len(needle_bytes))],
            SnippetOptions(max_bytes=120),
        )
        assert "412.7" in snip.text
        assert len(snip.text.encode("utf-8")) <= 120

        # Dual-view get_many (up to 256 IDs) & canonical_page pagination.
        batch_ids = [f"k-big-{i:03d}" for i in range(180)] + ["am-1", "tm-1", "wmc-1"]
        many_default = read.get_many(engine, batch_ids, view=ReadView())
        many_guard = read.get_many(
            engine, batch_ids, view=ReadView(include_inactive=True, include_out_of_window=True)
        )
        assert len(many_default) == len(batch_ids)
        assert len(many_guard) == len(batch_ids)
        assert many_guard[batch_ids.index("tm-1")] is not None

        fctx_page = engine.freeze_read_context(ReadContextV1(view=ReadView()))
        seen_paged: list[str] = []
        cursor = None
        while True:
            pg = read.canonical_page(engine, "saved_chunk", fctx_page, PageRequestV1(limit=50, cursor=cursor))
            seen_paged.extend(n.logical_id for n in pg.items)
            if pg.next_cursor is None:
                break
            cursor = pg.next_cursor
        assert len(seen_paged) == 180
        assert len(seen_paged) == len(set(seen_paged)), "duplicate logical_id in canonical_page"

        # Closed degradation / soft_fallback vocabulary guard (MTP-R6.1).
        for deg in ev_res.search_result.degradations or []:
            assert isinstance(deg.reason, str) and len(deg.reason) > 0

        # 5. Live hot backup -> clean-path restore -> identical query serving + RO restart + compact.
        backup_path = tmp_path / "core_backup.sqlite"
        b_rep = engine.backup(backup_path)
        assert b_rep.bytes > 0 and b_rep.schema_version == 41

        ro = Engine.open_readonly(str(backup_path), use_default_embedder=False)
        try:
            ro_hits = ro.search_text_only("CRITICAL_PLANTED_FACT_1200KB", limit=5)
            assert any(h.id.value == target_chunk_id for h in ro_hits.results)
        finally:
            ro.close()

        c_rep = engine.compact(4096)
        assert c_rep.auto_vacuum_mode == "incremental"
        wal_path = Path(f"{db_path}-wal")
        if wal_path.exists():
            assert wal_path.stat().st_size < 64 * 1024 * 1024
    finally:
        engine.close()

    _run_cli_dpi_unbounded(db_path)


def test_e57_1_concurrency_scaling_cliff_and_lifecycle_temporal(tmp_path: Path) -> None:
    """MTP-R4.1/.2 (8 concurrent reader threads + writer), MTP-R7.1/.2 (1k/10k/50k scaling cliff),
    MTP-L1..L2, MTP-E1..E2/.4, MTP-T1..T3 (lifecycle, bitemporal, crossed_boundary_since)."""
    # --- Part A: 8 concurrent ungated Python reader threads + continuous writer (MTP-R4) ---
    conc_db = tmp_path / "concurrency.sqlite"
    eng = Engine.open(str(conc_db), use_default_embedder=False)
    try:
        eng.configure_projections(
            [ProjectionSpec(name="body", roles=frozenset({"searchable"}), fts=True)]
        )
        seed_ops = [
            _canonical_node_op(
                f"seed-{i:03d}", "adopted_memory",
                f"Concurrent reader baseline alpine ridge fact {i:03d}",
                f"src:seed-{i:03d}", f"rev-seed-{i:03d}", f"sv-seed-{i:03d}",
            )
            for i in range(40)
        ]
        eng.actuate(cast(ActuationBatchV1, {"schema_version": 1, "operation_id": "op-c-seed", "operations": seed_ops}))
        eng.drain(timeout_s=15)

        stop_ev = threading.Event()
        errors: list[str] = []
        read_counts = [0] * 8
        drift_retries = [0] * 8

        def reader_worker(tid: int) -> None:
            while not stop_ev.is_set():
                try:
                    fctx = eng.freeze_read_context(
                        ReadContextV1(view=ReadView(), eligibility=SearchFilter(kind="adopted_memory"))
                    )
                    res = eng.search_with_evidence(
                        EvidenceSearchRequestV1(query="alpine ridge", context=fctx, limit=5)
                    )
                    if res.evidence:
                        eng.resolve_evidence_many(
                            EvidenceResolveManyRequestV1(
                                evidence_refs=[e.evidence_ref for e in res.evidence[:3]],
                                context=fctx,
                            )
                        )
                    pg = read.canonical_page(eng, "adopted_memory", fctx, PageRequestV1(limit=20))
                    assert len(pg.items) > 0
                    read_counts[tid] += 1
                except (FrozenReadError, EvidenceError):
                    # Expected freeze-to-page-1 race when concurrent MMS writes advance visibility;
                    # retry with a fresh frozen context.
                    drift_retries[tid] += 1
                except Exception as exc:
                    errors.append(f"reader-{tid}: {type(exc).__name__}: {exc}")
                    break

        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            futs = [pool.submit(reader_worker, i) for i in range(8)]
            for step in range(40):
                # Interleave app-plane ConversationTurn writes (additive stability) + MMS writes.
                eng.write(
                    [
                        {
                            "kind": "ConversationTurn",
                            "logical_id": f"turn-{step:03d}",
                            "body": f"App-plane turn {step:03d} should not destabilize adopted_memory reads",
                            "source_id": f"src:turn-{step:03d}",
                        }
                    ]
                )
                if step % 4 == 0:
                    eng.actuate(
                        cast(
                            ActuationBatchV1,
                            {
                                "schema_version": 1,
                                "operation_id": f"op-c-live-{step}",
                                "operations": [
                                    _canonical_node_op(
                                        f"live-{step:03d}", "adopted_memory",
                                        f"Concurrent live update alpine ridge step {step:03d}",
                                        f"src:live-{step:03d}", f"rev-live-{step:03d}", f"sv-live-{step}",
                                    )
                                ],
                            },
                        )
                    )
            stop_ev.set()
            for f in futs:
                f.result(timeout=30)

        assert not errors, f"concurrent reader errors: {errors}"
        assert all(c > 0 for c in read_counts), f"starved reader threads: {read_counts}"
    finally:
        eng.close()

    # --- Part B: MTP-L1/.2, MTP-E1/.2/.4, MTP-T1..T3 ---
    life_db = tmp_path / "lifecycle.sqlite"
    leng = Engine.open(str(life_db), use_default_embedder=False)
    try:
        # Remember -> Correct (supersede via actuate) -> Forget (transition Deleted + purge) -> Re-actuate.
        b1 = "Initial remembered preference: dark roast espresso"
        r1 = leng.actuate(
            cast(
                ActuationBatchV1,
                {
                    "schema_version": 1,
                    "operation_id": "op-l1",
                    "operations": [
                        _canonical_node_op("mem-pref", "adopted_memory", b1, "src:pref-1", "rev-p1", "sv-p1"),
                        _canonical_node_op("ent-shared", "mms_entity", "Coffee", "src:shared", "rev-ent-s", "sv-s"),
                    ],
                },
            )
        )
        assert r1.outcome == "committed"
        boundary_1 = read.visibility_state(leng).canonical_write_boundary

        b2 = "Corrected preference: medium roast pour-over"
        r2 = leng.actuate(
            cast(
                ActuationBatchV1,
                {
                    "schema_version": 1,
                    "operation_id": "op-l2",
                    "operations": [
                        _canonical_node_op("mem-pref", "adopted_memory", b2, "src:pref-2", "rev-p2", "sv-p2"),
                    ],
                },
            )
        )
        assert r2.outcome == "committed"
        cur_node = read.get(leng, "mem-pref")
        assert cur_node is not None and "pour-over" in cur_node.body

        # Forget via transition + purge, then re-actuate same logical_id cleanly.
        leng.transition("mem-pref", "deleted", "user forgot")
        assert read.get(leng, "mem-pref") is None
        leng.purge("mem-pref")
        assert read.get(leng, "mem-pref", view=ReadView(include_inactive=True)) is None

        r3 = leng.actuate(
            cast(
                ActuationBatchV1,
                {
                    "schema_version": 1,
                    "operation_id": "op-l3",
                    "operations": [
                        _canonical_node_op("mem-pref", "adopted_memory", "Re-actuated green tea", "src:pref-3", "rev-p3", "sv-p3"),
                    ],
                },
            )
        )
        assert r3.outcome == "committed"
        assert read.get(leng, "mem-pref") is not None
        assert read.get(leng, "ent-shared") is not None

        # Temporal crossing + bitemporal graph expand (MTP-T1..T3).
        leng.actuate(
            cast(
                ActuationBatchV1,
                {
                    "schema_version": 1,
                    "operation_id": "op-t1",
                    "operations": [
                        _canonical_node_op(
                            "temp-node", "transient_memory", "Short lived window fact",
                            "src:temp", "rev-t1", "sv-t1", valid_from=5_000, valid_until=6_000,
                        ),
                        _derived_edge_op(
                            "temp-edge", "links", "mem-pref", "ent-shared",
                            "src:pref-3", "rev-te1", "sv-p3", "rev-p3", _sha256("Re-actuated green tea"),
                            t_valid=5_000, t_invalid=6_000,
                        ),
                    ],
                },
            )
        )
        crossings = read.crossed_boundary_since(leng, 4_500, view=ReadView(valid_as_of=6_500))
        assert any(c.node.logical_id == "temp-node" for c in crossings)

        g_in = graph.expand(
            leng,
            GraphExpandRequestV1(
                schema_version=1,
                seed=GraphExplicitSeedV1(
                    schema_version=1,
                    type="explicit",
                    logical_ids=(IdSpace(space="logical", value="mem-pref"),),
                ),
                direction="outgoing",
                edge_kinds=("links",),
                target_kinds=("mms_entity",),
                context=CurrentGraphReadContextV1(
                    schema_version=1, type="current", context=ReadContextV1(view=ReadView(valid_as_of=5_500))
                ),
                max_depth=1,
                result_limit=10,
                max_work_units="50",
                include_explanation=False,
            ),
        )
        assert any(t.logical_id == "ent-shared" for t in g_in.targets)
        g_out = graph.expand(
            leng,
            GraphExpandRequestV1(
                schema_version=1,
                seed=GraphExplicitSeedV1(
                    schema_version=1,
                    type="explicit",
                    logical_ids=(IdSpace(space="logical", value="mem-pref"),),
                ),
                direction="outgoing",
                edge_kinds=("links",),
                target_kinds=("mms_entity",),
                context=CurrentGraphReadContextV1(
                    schema_version=1, type="current", context=ReadContextV1(view=ReadView(valid_as_of=7_000))
                ),
                max_depth=1,
                result_limit=10,
                max_work_units="50",
                include_explanation=False,
            ),
        )
        assert not any(t.logical_id == "ent-shared" for t in g_out.targets)
        assert read.visibility_state(leng).canonical_write_boundary > boundary_1
    finally:
        leng.close()

    # --- Part C: MTP-R7.1/.2 Scaling Cliff (1k / 10k / 50k under SCALE_50K=1, else 1k / 5k) ---
    tiers = [1_000, 10_000, 50_000] if SCALE_50K else [1_000, 5_000]
    scale_db = tmp_path / "scale_cliff.sqlite"
    seng = Engine.open(str(scale_db), use_default_embedder=USE_ML)
    tier_metrics: dict[str, dict[str, float]] = {}
    try:
        seng.configure_projections(
            [
                ProjectionSpec(
                    name="body",
                    roles=frozenset({"searchable"}),
                    fts=True,
                    vector=USE_ML,
                    vector_kinds=["adopted_memory"] if USE_ML else None,
                )
            ]
        )
        # Bounded vector-enrolled MMS cohort (200 adopted_memory rows with canonical provenance).
        for b_start in range(0, 200, 100):
            b_ops = [
                _canonical_node_op(
                    f"mms-{i:04d}",
                    "adopted_memory",
                    f"Adopted memory anchor {i:04d} photonic waveguide resonator calibration",
                    f"src:mms-{i:04d}",
                    f"rev-mms-{i:04d}",
                    f"sv-mms-{i:04d}",
                )
                for i in range(b_start, b_start + 100)
            ]
            m_rcpt = seng.actuate(
                cast(
                    ActuationBatchV1,
                    {"schema_version": 1, "operation_id": f"op-r7-mms-{b_start}", "operations": b_ops},
                )
            )
            assert m_rcpt.outcome == "committed"
        seng.drain(timeout_s=60)

        current_total = 200
        for target_total in tiers:
            to_add = target_total - current_total
            batch_sz = 1_000
            for start in range(0, to_add, batch_sz):
                end = min(to_add, start + batch_sz)
                rows = [
                    {
                        "kind": "ConversationTurn" if (current_total + j) % 2 == 0 else "WMEntity",
                        "logical_id": f"bulk-{current_total + j:06d}",
                        "body": f"Non-vector canonical row {current_total + j:06d} routine log entry",
                        "source_id": f"src:bulk-{(current_total + j) // 100}",
                    }
                    for j in range(start, end)
                ]
                seng.write(rows)
            current_total = target_total
            seng.drain(timeout_s=60)

            # Warmup + measure search_with_evidence (rerank_depth=0) and read.get_many under guard view.
            fctx = seng.freeze_read_context(ReadContextV1(view=ReadView()))
            for _ in range(3):
                seng.search_with_evidence(
                    EvidenceSearchRequestV1(query="photonic waveguide resonator", context=fctx, limit=10, rerank_depth=0)
                )

            hit_ms: list[float] = []
            miss_ms: list[float] = []
            guard_ms: list[float] = []
            guard_view = ReadView(include_inactive=True, include_out_of_window=True)
            sample_ids = [f"mms-{i:04d}" for i in range(50)]
            for _ in range(11):
                t0 = time.perf_counter()
                r_hit = seng.search_with_evidence(
                    EvidenceSearchRequestV1(query="photonic waveguide resonator", context=fctx, limit=10, rerank_depth=0)
                )
                hit_ms.append((time.perf_counter() - t0) * 1000.0)
                assert len(r_hit.search_result.results) > 0

                t1 = time.perf_counter()
                r_miss = seng.search_text_only(
                    "zzzz_zero_hit_nonexistent_token_9918", limit=10
                )
                miss_ms.append((time.perf_counter() - t1) * 1000.0)
                assert len(r_miss.results) == 0

                t2 = time.perf_counter()
                got = read.get_many(seng, sample_ids, view=guard_view)
                guard_ms.append((time.perf_counter() - t2) * 1000.0)
                assert len(got) == 50

            med_hit = statistics.median(hit_ms)
            med_miss = statistics.median(miss_ms)
            med_guard = statistics.median(guard_ms)
            tier_metrics[str(target_total)] = {
                "search_hit_median_ms": round(med_hit, 3),
                "search_miss_median_ms": round(med_miss, 3),
                "guard_get_many_50_median_ms": round(med_guard, 3),
            }
            if target_total == 10_000:
                assert med_hit < 200.0, f"10k search cliff violated: {med_hit:.2f} ms"
                assert med_miss < 200.0, f"10k 0-hit cliff violated: {med_miss:.2f} ms"

        # Sub-linear scaling check: top tier median must stay well below 10x of 1k baseline (+ 20 ms floor).
        base_1k = max(tier_metrics["1000"]["search_hit_median_ms"], 1.0)
        top_key = str(tiers[-1])
        top_med = tier_metrics[top_key]["search_hit_median_ms"]
        assert top_med < max(base_1k * 10.0, 200.0), f"O(N) scaling cliff detected: {tier_metrics}"
        _record_metric("mtp_r7_scaling_cliff", tier_metrics)
    finally:
        seng.close()


def test_e57_1_large_metadata_erasure_5000_sources(tmp_path: Path) -> None:
    """MTP-E3: 5,000 distinct sources + > 80 MiB internal metadata footprint under FULL_MODE
    (scaled in CI mode), batch erase_sources(1000), 100% survivor SHA-256 parity, 0 DPI findings."""
    n_erase = 5_000 if FULL_MODE else 400
    n_keep = 800 if FULL_MODE else 80
    batch_sz = 1_000 if FULL_MODE else 100
    pad_len = 16_000 if FULL_MODE else 512  # 5,000 * ~16.5 KiB >= 82 MiB DB footprint in FULL_MODE

    db_path = tmp_path / "erasure_5000.sqlite"
    eng = Engine.open(str(db_path), use_default_embedder=False)
    survivor_hashes: dict[str, str] = {}
    t_start = time.perf_counter()
    try:
        # Populate 800 surviving items first.
        for start in range(0, n_keep, 200):
            end = min(n_keep, start + 200)
            batch = []
            for i in range(start, end):
                lid = f"surv-item-{i:04d}"
                body = f"Surviving saved item {i:04d} verbatim checksum anchor " + ("s" * 256)
                survivor_hashes[lid] = _sha256(body)
                batch.append(
                    {
                        "kind": "MemexItem",
                        "logical_id": lid,
                        "body": body,
                        "source_id": f"src:keep-{i:04d}",
                    }
                )
            eng.write(batch)

        # Populate 5,000 distinct erasable sources with padded bodies/provenance so metadata + DB > 80 MiB.
        pad = "m" * pad_len
        for start in range(0, n_erase, 100):
            end = min(n_erase, start + 100)
            ops = [
                _canonical_node_op(
                    f"er-node-{i:05d}",
                    "memory_source",
                    f"ERASE_TARGET_5000_{i:05d} {pad}",
                    f"src:erase-{i:05d}",
                    f"rev-er-{i:05d}",
                    f"sv-er-{i:05d}",
                )
                for i in range(start, end)
            ]
            rcpt = eng.actuate(
                cast(
                    ActuationBatchV1,
                    {"schema_version": 1, "operation_id": f"op-er-seed-{start}", "operations": ops},
                )
            )
            assert rcpt.outcome == "committed"

        eng.drain(timeout_s=120)
        pre_erase_bytes = db_path.stat().st_size + (
            Path(f"{db_path}-wal").stat().st_size if Path(f"{db_path}-wal").exists() else 0
        )
        if FULL_MODE:
            assert pre_erase_bytes >= 80 * 1024 * 1024, f"expected >= 80 MiB pre-erase footprint, got {pre_erase_bytes}"

        # Retire all 5,000 sources in batches of 1,000.
        t_erase0 = time.perf_counter()
        for start in range(0, n_erase, batch_sz):
            end = min(n_erase, start + batch_sz)
            src_ids = [f"src:erase-{i:05d}" for i in range(start, end)]
            eng.erase_sources(src_ids)
        erase_secs = time.perf_counter() - t_erase0

        # Verify 0 retired rows and 100% surviving item SHA-256 verbatim match.
        assert len(eng.search("ERASE_TARGET_5000_00001", limit=5).results) == 0
        for lid, exp_sha in survivor_hashes.items():
            node = read.get(eng, lid)
            assert node is not None, f"survivor {lid} missing"
            assert _sha256(node.body) == exp_sha, f"survivor {lid} SHA-256 mismatch"

        _record_metric(
            "mtp_e3_5000_source_erasure",
            {
                "erased_sources": n_erase,
                "surviving_items": n_keep,
                "pre_erase_mib": round(pre_erase_bytes / (1024 * 1024), 2),
                "erase_seconds": round(erase_secs, 3),
                "total_seconds": round(time.perf_counter() - t_start, 3),
            },
        )
    finally:
        eng.close()

    _run_cli_dpi_unbounded(db_path)


def test_e57_1b_multi_compartment_synthesis_hub_and_bulk_50mb(tmp_path: Path) -> None:
    """Tier 5 forward-looking workloads: MTP-F1 (multi-compartment isolation & cascade purge),
    MTP-F2 (CollapseOptions + ce_windows + pack_evidence + 8 MiB/50-item fail-closed guards),
    MTP-F3 (8-client hub concurrency + durable outbox), MTP-F4 (~50 MiB bulk import + partial erasure)."""
    # --- MTP-F1: Multi-compartment isolation & cascade purge ---
    f1_db = tmp_path / "f1_compartments.sqlite"
    f1 = Engine.open(str(f1_db), use_default_embedder=USE_ML)
    try:
        _configure_memex_projections(f1)
        hub_body = "Alex shared staff engineer hub"
        ops: list[ActuationOperationV1] = [
            _canonical_node_op("ent-alex", "mms_entity", hub_body, "src:shared-hub", "rev-alex", "sv-alex"),
        ]
        compartments = {
            "private/hr": "HR_CANARY_COMPENSATION_BAND_9921 salary review for Alex",
            "board": "BOARD_CANARY_MNA_TERM_SHEET_8812 discussion with Alex",
            "engineering": "ENG_VISIBLE_ARCHITECTURE_NOTE_7710 distributed storage design with Alex",
            "customer:acme": "ACME_CANARY_SLA_CREDIT_6611 ticket handled by Alex",
        }
        for comp, body in compartments.items():
            cid = comp.replace("/", "_").replace(":", "_")
            b_sha = _sha256(body)
            ops.append(
                _canonical_node_op(
                    f"doc-{cid}", "adopted_memory", body, f"src:comp-{cid}",
                    f"rev-{cid}", f"sv-{cid}", properties={"compartment": comp},
                )
            )
            ops.append(
                _derived_edge_op(
                    f"edge-{cid}", "mentions", "ent-alex", f"doc-{cid}", f"src:comp-{cid}",
                    f"rev-e-{cid}", f"sv-{cid}", f"rev-{cid}", b_sha,
                    properties={"mms_basis": "user_stated"},
                )
            )
        rcpt = f1.actuate(
            cast(ActuationBatchV1, {"schema_version": 1, "operation_id": "op-f1", "operations": ops})
        )
        assert rcpt.outcome == "committed"
        f1.drain(timeout_s=60)

        eng_filter = SearchFilter(
            property_predicates=[PropertyPredicate("compartment", "eq", "engineering")]
        )
        fctx_eng = f1.freeze_read_context(ReadContextV1(view=ReadView(), eligibility=eng_filter))
        res_eng = f1.search_with_evidence(
            EvidenceSearchRequestV1(
                query="Alex salary term sheet architecture SLA credit",
                context=fctx_eng,
                limit=10,
                rerank_depth=10 if USE_ML else 0,
                pool_n=20 if USE_ML else 0,
            )
        )
        for h in res_eng.search_result.results:
            assert "HR_CANARY" not in h.body and "BOARD_CANARY" not in h.body and "ACME_CANARY" not in h.body
            assert h.id.value == "doc-engineering"

        # canonical_page under engineering filter sees ONLY engineering!
        pg_eng = read.canonical_page(f1, "adopted_memory", fctx_eng, PageRequestV1(limit=50))
        assert {n.logical_id for n in pg_eng.items} == {"doc-engineering"}

        # Graph traversal from shared hub filtered to engineering target_predicates leaks 0 other compartments!
        fctx_hub = f1.freeze_read_context(ReadContextV1(view=ReadView()))
        g_eng = graph.expand(
            f1,
            GraphExpandRequestV1(
                schema_version=1,
                seed=GraphExplicitSeedV1(
                    schema_version=1,
                    type="explicit",
                    logical_ids=(IdSpace(space="logical", value="ent-alex"),),
                ),
                direction="outgoing",
                edge_kinds=("mentions",),
                target_kinds=("adopted_memory",),
                context=FrozenGraphReadContextV1(schema_version=1, type="frozen", context=fctx_hub),
                max_depth=2,
                result_limit=20,
                max_work_units="100",
                include_explanation=False,
                target_predicates=(PropertyPredicate("compartment", "eq", "engineering"),),
            ),
        )
        assert {t.logical_id for t in g_eng.targets} == {"doc-engineering"}

        # Cascade-erase private/hr -> 0 surviving hits, 100% preservation of others + shared Alex hub.
        f1.erase_sources(["src:comp-private_hr"])
        assert len(f1.search_text_only("COMPENSATION BAND 9921", limit=5).results) == 0
        post_erase_hybrid = f1.search("COMPENSATION BAND 9921", limit=10)
        assert all(
            h.id.value != "doc-private_hr" and "HR_CANARY" not in h.body
            for h in post_erase_hybrid.results
        )
        assert read.get(f1, "doc-private_hr") is None
        assert read.get(f1, "ent-alex") is not None
        assert read.get(f1, "doc-engineering") is not None
        assert read.get(f1, "doc-board") is not None
        assert read.get(f1, "doc-customer_acme") is not None
    finally:
        f1.close()

    # Also verify ScopePolicy-enforced compartment isolation across separate scope namespaces.
    f1_scoped_db = tmp_path / "f1_scoped_compartments.sqlite"
    for comp, body in {
        "private/hr": "HR_SCOPE_CANARY_9921 executive comp review for Alex",
        "board": "BOARD_SCOPE_CANARY_8812 board minutes for Alex",
        "engineering": "ENG_SCOPE_VISIBLE_7710 architecture RFC by Alex",
        "customer:acme": "ACME_SCOPE_CANARY_6611 renewal escalations for Alex",
    }.items():
        cid = comp.replace("/", "_").replace(":", "_")
        sc_eng = Engine.open(
            str(f1_scoped_db),
            use_default_embedder=False,
            config=EngineConfig(
                scope_policy=ScopePolicy(read_scopes=(comp,), write_scope=comp, scoped=True)
            ),
        )
        try:
            sc_eng.write(
                [
                    {
                        "type": "node",
                        "kind": "adopted_memory",
                        "body": body,
                        "source_id": f"src:scoped-{cid}",
                        "logical_id": f"sdoc-{cid}",
                    }
                ]
            )
            sc_eng.drain(timeout_s=30)
        finally:
            sc_eng.close()

    eng_scoped_ro = Engine.open_readonly(
        str(f1_scoped_db),
        config=EngineConfig(
            scope_policy=ScopePolicy(read_scopes=("engineering",), write_scope=None, scoped=True)
        ),
    )
    try:
        sc_hits = eng_scoped_ro.search_text_only("Alex", limit=20).results
        assert {h.id.value for h in sc_hits} == {"sdoc-engineering"}
        for h in sc_hits:
            assert "HR_SCOPE_CANARY" not in h.body
            assert "BOARD_SCOPE_CANARY" not in h.body
            assert "ACME_SCOPE_CANARY" not in h.body
    finally:
        eng_scoped_ro.close()

    # --- MTP-F2: Cross-corpus synthesis (CollapseOptions, ce_windows, pack_evidence, 8 MiB cap) ---
    f2_db = tmp_path / "f2_synthesis.sqlite"
    f2 = Engine.open(str(f2_db), use_default_embedder=USE_ML)
    try:
        _configure_memex_projections(f2)
        n_transcripts = 50
        chunks_per_tx = 30 if FULL_MODE else 4
        for t_idx in range(n_transcripts):
            tx_id = f"tx-{t_idx:03d}"
            day = f"2026-06-{(t_idx % 28) + 1:02d}"
            body_parts = [
                f"Transcript {tx_id} segment {c_idx:02d}: quarterly turbine vibration harmonic spectrum analysis."
                for c_idx in range(chunks_per_tx)
            ]
            full_body = "\n".join(body_parts)
            full_sha = _sha256(full_body)
            ops_tx: list[ActuationOperationV1] = [
                _canonical_node_op(
                    f"srcnode-{tx_id}", "memory_source", full_body, f"src:{tx_id}",
                    f"rev-src-{tx_id}", f"sv-{tx_id}",
                    properties={"mms_item": tx_id, "item_day": day},
                )
            ]
            off = 0
            for c_idx, seg in enumerate(body_parts):
                seg_bytes = len(seg.encode("utf-8"))
                ops_tx.append(
                    _derived_node_op(
                        f"chk-{tx_id}-{c_idx:02d}", "saved_chunk", seg, f"src:{tx_id}",
                        f"rev-chk-{tx_id}-{c_idx:02d}", f"sv-{tx_id}", f"rev-src-{tx_id}", full_sha,
                        {"kind": "utf8_bytes", "start_inclusive": str(off), "end_exclusive": str(off + seg_bytes)},
                        properties={"mms_item": tx_id, "item_day": day},
                    )
                )
                off += seg_bytes + 1  # +1 for '\n'
            rcpt = f2.actuate(
                cast(ActuationBatchV1, {"schema_version": 1, "operation_id": f"op-f2-{t_idx}", "operations": ops_tx})
            )
            assert rcpt.outcome == "committed"
        f2.drain(timeout_s=120)

        fctx_f2 = f2.freeze_read_context(
            ReadContextV1(
                view=ReadView(),
                eligibility=SearchFilter(
                    property_predicates=[PropertyPredicate("item_day", "gte", "2026-06-10")]
                ),
            )
        )
        synth_res = f2.search_with_evidence(
            EvidenceSearchRequestV1(
                query="quarterly turbine vibration harmonic spectrum analysis",
                context=fctx_f2,
                limit=20,
                rerank_depth=20 if USE_ML else 0,
                pool_n=40 if USE_ML else 0,
                ce_observations=USE_ML,
                ce_windows=CeWindowOptions(max_windows=2, max_total_pairs=40) if USE_ML else None,
                collapse=CollapseOptions(collapse_by="mms_item", max_per_group=2),
            )
        )
        assert len(synth_res.search_result.results) > 0
        per_tx: dict[str, int] = {}
        for h in synth_res.search_result.results:
            assert h.properties is not None
            tx_key = str(h.properties["mms_item"])
            assert str(h.properties["item_day"]) >= "2026-06-10", "eligibility must precede collapse"
            per_tx[tx_key] = per_tx.get(tx_key, 0) + 1
        assert all(cnt <= 2 for cnt in per_tx.values()), f"CollapseOptions max_per_group=2 violated: {per_tx}"

        # Resolve evidence & exercise map_ce_winner_to_evidence + pack_evidence.
        resolved = f2.resolve_evidence_many(
            EvidenceResolveManyRequestV1(
                evidence_refs=[e.evidence_ref for e in synth_res.evidence[:10]],
                context=fctx_f2,
            )
        )
        pack_inputs: list[EvidencePackInput] = []
        for idx, item in enumerate(resolved):
            assert item.resolved is not None
            sel: SourceLocator | None = None
            ce_obs = synth_res.search_result.ce_observations
            if USE_ML and ce_obs is not None and idx < len(ce_obs.per_hit):
                obs = ce_obs.per_hit[idx]
                mapping = map_ce_winner_to_evidence(
                    synth_res.search_result.results[idx], obs, synth_res.evidence[idx], item.resolved
                )
                if mapping.status == "mapped" and mapping.source_start_byte is not None and mapping.source_end_byte is not None:
                    sel = {
                        "kind": "utf8_bytes",
                        "start_inclusive": str(mapping.source_start_byte),
                        "end_exclusive": str(mapping.source_end_byte),
                    }
            pack_inputs.append(EvidencePackInput(synth_res.evidence[idx].evidence_ref, item.resolved, sel))

        packed = pack_evidence(pack_inputs, EvidencePackOptions(budget_bytes=4096))
        assert packed.bytes_used <= 4096 and len(packed.entries) == len(pack_inputs)
        for entry, pin in zip(packed.entries, pack_inputs, strict=True):
            if entry.status == "emitted":
                assert entry.source_start_byte is not None and entry.source_end_byte is not None
                assert entry.rendered_start_byte is not None and entry.rendered_end_byte is not None
                assert (
                    pin.resolved.canonical_source_body.encode("utf-8")[entry.source_start_byte:entry.source_end_byte]
                    == packed.text.encode("utf-8")[entry.rendered_start_byte:entry.rendered_end_byte]
                )

        # Explicitly verify 50-item 6.4 MiB pack succeeds while > 50 items, > 8 MiB, and out-of-range spans fail closed.
        assert resolved[0].resolved is not None
        sample_res = resolved[0].resolved
        big_128k_body = "x" * (128 * 1024)
        big_128k_resolved = fathomdb.ResolvedEvidenceV1(
            logical_id=sample_res.logical_id,
            artifact_revision_id=sample_res.artifact_revision_id,
            source_id=sample_res.source_id,
            source_version_id=sample_res.source_version_id,
            source_revision_id=sample_res.source_revision_id,
            locator={"kind": "whole_body"},
            canonical_source_body=big_128k_body,
            evidence_text=big_128k_body,
            canonical_source_hash=_sha256(big_128k_body),
            effective_valid_at=sample_res.effective_valid_at,
            artifact_lifecycle=sample_res.artifact_lifecycle,
            source_lifecycle_state=sample_res.source_lifecycle_state,
            projection_origin=sample_res.projection_origin,
            retrieval_contribution=sample_res.retrieval_contribution,
            dependency=None,
        )
        ok_50 = pack_evidence(
            [EvidencePackInput("ref-50", big_128k_resolved) for _ in range(50)],
            EvidencePackOptions(budget_bytes=65_536),
        )
        assert len(ok_50.entries) == 50

        with pytest.raises(InvalidArgumentError):
            pack_evidence(
                [EvidencePackInput("ref-51", sample_res) for _ in range(51)],
                EvidencePackOptions(budget_bytes=1024),
            )

        over_8m_body = "y" * (200 * 1024)
        over_8m_res = fathomdb.ResolvedEvidenceV1(
            logical_id=sample_res.logical_id,
            artifact_revision_id=sample_res.artifact_revision_id,
            source_id=sample_res.source_id,
            source_version_id=sample_res.source_version_id,
            source_revision_id=sample_res.source_revision_id,
            locator={"kind": "whole_body"},
            canonical_source_body=over_8m_body,
            evidence_text=over_8m_body,
            canonical_source_hash=_sha256(over_8m_body),
            effective_valid_at=sample_res.effective_valid_at,
            artifact_lifecycle=sample_res.artifact_lifecycle,
            source_lifecycle_state=sample_res.source_lifecycle_state,
            projection_origin=sample_res.projection_origin,
            retrieval_contribution=sample_res.retrieval_contribution,
            dependency=None,
        )
        with pytest.raises(InvalidArgumentError):
            pack_evidence(
                [EvidencePackInput("ref-over8m", over_8m_res) for _ in range(45)],
                EvidencePackOptions(budget_bytes=1024),
            )

        with pytest.raises(InvalidArgumentError):
            pack_evidence(
                [
                    EvidencePackInput(
                        "ref-oob",
                        sample_res,
                        {"kind": "utf8_bytes", "start_inclusive": "0", "end_exclusive": "99999999"},
                    )
                ],
                EvidencePackOptions(budget_bytes=1024),
            )
    finally:
        f2.close()

    # --- MTP-F3: 8-Client Hub Concurrency & Durable Outbox ---
    f3_db = tmp_path / "f3_hub.sqlite"
    f3 = Engine.open(str(f3_db), use_default_embedder=False)
    try:
        f3.write(
            [
                {
                    "admin_schema": {
                        "name": "outbox",
                        "kind": "append_only_log",
                        "schema_json": '{"type":"object","properties":{"seq":{"type":"integer"}},"required":["seq"]}',
                        "retention_json": "{}",
                    }
                },
                {
                    "kind": "adopted_memory",
                    "logical_id": "hub-seed-0",
                    "body": "Hub baseline operational dispatch record",
                    "source_id": "src:hub-seed",
                },
            ]
        )
        vis_start = read.visibility_state(f3)
        stop_f3 = threading.Event()
        f3_errors: list[str] = []

        def hub_reader(tid: int) -> None:
            last_boundary = vis_start.canonical_write_boundary
            last_gen = vis_start.generation
            while not stop_f3.is_set():
                try:
                    vis = read.visibility_state(f3)
                    if vis.canonical_write_boundary < last_boundary or vis.generation < last_gen:
                        f3_errors.append(
                            f"non-monotonic visibility on reader-{tid}: "
                            f"({vis.canonical_write_boundary},{vis.generation}) < ({last_boundary},{last_gen})"
                        )
                        return
                    last_boundary = vis.canonical_write_boundary
                    last_gen = vis.generation
                    fctx = f3.freeze_read_context(ReadContextV1(view=ReadView()))
                    f3.search_with_evidence(
                        EvidenceSearchRequestV1(query="dispatch", context=fctx, limit=5)
                    )
                    read.canonical_page(f3, "adopted_memory", fctx, PageRequestV1(limit=25))
                except (FrozenReadError, EvidenceError):
                    # Expected when concurrent erasure/writes invalidate an in-flight frozen token.
                    continue
                except Exception as exc:
                    f3_errors.append(f"hub-reader-{tid}: {type(exc).__name__}: {exc}")
                    return

        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            futs = [pool.submit(hub_reader, i) for i in range(8)]
            for step in range(30):
                f3.write(
                    [
                        {
                            "op_store": {
                                "collection": "outbox",
                                "record_key": f"evt-{step:03d}",
                                "body": json.dumps({"seq": step}),
                            }
                        },
                        {
                            "kind": "adopted_memory",
                            "logical_id": f"hub-node-{step:03d}",
                            "body": f"Hub dispatch event {step:03d}",
                            "source_id": f"src:hub-{step:03d}",
                        },
                    ]
                )
                if step % 10 == 5:
                    f3.erase_source(f"src:hub-{step - 5:03d}")
            stop_f3.set()
            for f in futs:
                f.result(timeout=30)

        assert not f3_errors, f"MTP-F3 hub concurrency errors: {f3_errors}"
        vis_before_reopen = read.visibility_state(f3)
        assert vis_before_reopen.canonical_write_boundary > vis_start.canonical_write_boundary
        assert vis_before_reopen.generation > vis_start.generation
    finally:
        f3.close()

    f3_re = Engine.open(str(f3_db), use_default_embedder=False)
    try:
        vis_after_reopen = read.visibility_state(f3_re)
        assert vis_after_reopen.canonical_write_boundary >= vis_before_reopen.canonical_write_boundary
        assert vis_after_reopen.generation >= vis_before_reopen.generation
    finally:
        f3_re.close()

    # --- MTP-F4: Bulk ~50 MiB transcript import (under BULK_50MB=1) & multi-source partial erasure ---
    f4_db = tmp_path / "f4_bulk_import.sqlite"
    f4 = Engine.open(str(f4_db), use_default_embedder=USE_ML)
    rss_start = _rss_mib()
    t_bulk0 = time.perf_counter()
    try:
        f4.configure_projections(
            [
                ProjectionSpec(
                    name="body",
                    roles=frozenset({"searchable"}),
                    fts=True,
                    vector=USE_ML,
                    vector_kinds=["adopted_memory"] if USE_ML else None,
                )
            ]
        )
        n_docs = 100 if BULK_50MB else 10
        chunks_per_doc = 30 if BULK_50MB else 5
        chunk_pad = "t" * (17_000 if BULK_50MB else 1_024)  # 100 * 30 * ~17.1 KiB ~= 51.3 MiB
        total_ingested_bytes = 0
        for d_idx in range(n_docs):
            ops_d: list[ActuationOperationV1] = []
            # One vector-enrolled adopted_memory summary per transcript + chunks as memory_source/saved_chunk
            summary_body = f"Bulk transcript {d_idx:03d} summary on marine radar sonar telemetry"
            ops_d.append(
                _canonical_node_op(
                    f"bulk-sum-{d_idx:03d}", "adopted_memory", summary_body,
                    f"src:bulk-tx-{d_idx:03d}", f"rev-sum-{d_idx:03d}", f"sv-tx-{d_idx:03d}",
                )
            )
            total_ingested_bytes += len(summary_body.encode("utf-8"))
            for c_idx in range(chunks_per_doc):
                c_body = f"Transcript {d_idx:03d} chunk {c_idx:02d} {chunk_pad}"
                total_ingested_bytes += len(c_body.encode("utf-8"))
                ops_d.append(
                    _canonical_node_op(
                        f"bulk-chk-{d_idx:03d}-{c_idx:02d}", "saved_chunk", c_body,
                        f"src:bulk-tx-{d_idx:03d}", f"rev-bc-{d_idx:03d}-{c_idx:02d}",
                        f"sv-tx-{d_idx:03d}-c{c_idx:02d}",
                    )
                )
            rcpt = f4.actuate(
                cast(ActuationBatchV1, {"schema_version": 1, "operation_id": f"op-f4-{d_idx}", "operations": ops_d})
            )
            assert rcpt.outcome == "committed"
        f4.drain(timeout_s=180)
        rss_end = _rss_mib()
        fds_end = _fd_count()
        wal_end = Path(f"{f4_db}-wal").stat().st_size if Path(f"{f4_db}-wal").exists() else 0
        if BULK_50MB:
            assert total_ingested_bytes >= 48 * 1024 * 1024, f"expected ~50 MiB ingested, got {total_ingested_bytes}"
        assert fds_end <= 256, f"FD leak during bulk import: {fds_end}"
        assert wal_end < 64 * 1024 * 1024, f"unbounded WAL after drain: {wal_end}"

        _record_metric(
            "mtp_f4_bulk_import",
            {
                "ingested_mib": round(total_ingested_bytes / (1024 * 1024), 2),
                "docs": n_docs,
                "chunks": n_docs * chunks_per_doc,
                "duration_seconds": round(time.perf_counter() - t_bulk0, 3),
                "rss_start_mib": round(rss_start, 2),
                "rss_end_mib": round(rss_end, 2),
                "wal_bytes_after_drain": wal_end,
                "open_fds": fds_end,
            },
        )

        # Multi-source partial erasure: derived semantic node + cross-source derived edge
        # spanning 2 canonical sources when 1 source is erased via erase_source.
        s_a = "Primary source alpha telemetry baseline"
        s_b = "Secondary source beta calibration baseline"
        p_rcpt = f4.actuate(
            cast(
                ActuationBatchV1,
                {
                    "schema_version": 1,
                    "operation_id": "op-f4-multisrc",
                    "operations": [
                        _canonical_node_op("msrc-a", "memory_source", s_a, "src:msrc-a", "rev-msrc-a", "sv-msrc-a"),
                        _canonical_node_op("msrc-b", "memory_source", s_b, "src:msrc-b", "rev-msrc-b", "sv-msrc-b"),
                        _derived_node_op(
                            "derived-ab", "adopted_memory", "Synthesized fact from alpha and beta",
                            "src:msrc-a", "rev-derived-ab", "sv-msrc-a",
                            "rev-msrc-a", _sha256(s_a), {"kind": "whole_body"},
                        ),
                        _derived_edge_op(
                            "edge-ab-to-b", "supports", "derived-ab", "msrc-b",
                            "src:msrc-a", "rev-edge-ab-b", "sv-msrc-a",
                            "rev-msrc-a", _sha256(s_a),
                        ),
                        _dep_op("dep-ab-a", "rev-msrc-a", "rev-derived-ab"),
                        _dep_op("dep-edge-ab", "rev-msrc-a", "rev-edge-ab-b"),
                    ],
                },
            )
        )
        assert p_rcpt.outcome == "committed", p_rcpt
        f4.drain(timeout_s=30)

        f4.erase_source("src:msrc-a")
        assert read.get(f4, "msrc-a") is None
        assert read.get(f4, "derived-ab") is None, "derived node depending on erased source A must be closed/removed"
        assert len(graph.neighbors(f4, "msrc-b", depth=1, direction="both").nodes) == 0
        surv_b = read.get(f4, "msrc-b")
        assert surv_b is not None and surv_b.body == s_b, "surviving source B must remain intact verbatim"
    finally:
        f4.close()

    _run_cli_dpi_unbounded(f4_db)
