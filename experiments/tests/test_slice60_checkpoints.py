"""TDD tests for Slice 60 bounded empirical checkpoints (60A, 60B-1, 60B-2, 60C, 60D)."""

from __future__ import annotations

import dataclasses
import importlib.util
import math
import sys
from pathlib import Path
from types import ModuleType, SimpleNamespace
from typing import Any

import fathomdb
import pytest
from fathomdb import (
    CurrentGraphReadContextV1,
    Engine,
    EvidenceResolveManyRequestV1,
    EvidenceSearchRequestV1,
    GraphExpandRequestV1,
    GraphExplicitSeedV1,
    IdSpace,
    ProjectionRole,
    ProjectionSpec,
    PropertyPredicate,
    ReadContextV1,
    ReadView,
    SearchFilter,
)

from experiments.adapters import fathomdb_track3
from experiments.slice60_checkpoints import (
    audit_60d_offline_prerequisites,
    evaluate_60c_readiness_predicate,
    pack_resolved_evidence_items,
    preserve_resolved_evidence_spans,
    summarize_paired_metric,
)

REPO_ROOT = Path(__file__).resolve().parents[2]


def _load_module(name: str, rel_path: str) -> ModuleType:
    path = REPO_ROOT / rel_path
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


# ---------------------------------------------------------------------------
# 60A — Adapter-first graph ordering controls (R37-GRAPH-CONTROL)
# ---------------------------------------------------------------------------


def test_60a_order_graph_candidates_retains_exact_set_and_is_deterministic() -> None:
    """Interleaving reorders only the exact same collected candidate IDs deterministically."""
    seeds = [SimpleNamespace(logical_id=f"s{i}", seed_ordinal=i) for i in range(6)]
    targets = [SimpleNamespace(logical_id=f"t{i}") for i in range(6)]
    # Include a duplicate target that also appeared as a seed.
    targets_with_dup = [SimpleNamespace(logical_id="s1"), *targets]

    concat_ids = fathomdb_track3.order_graph_candidates(seeds, targets_with_dup, mode="concat")
    interleave_ids = fathomdb_track3.order_graph_candidates(
        seeds, targets_with_dup, mode="interleave"
    )
    interleave_again = fathomdb_track3.order_graph_candidates(
        seeds, targets_with_dup, mode="interleave"
    )

    assert concat_ids == ["s0", "s1", "s2", "s3", "s4", "s5", "t0", "t1", "t2", "t3", "t4", "t5"]
    assert interleave_ids == interleave_again
    assert set(interleave_ids) == set(concat_ids)
    assert len(interleave_ids) == len(concat_ids)
    # Interleaving brings target items into the top-10 window while keeping seeds first.
    assert interleave_ids[0] == "s0"
    assert "t0" in interleave_ids[:4]
    assert len([x for x in interleave_ids[:10] if x.startswith("t")]) >= 4

    with pytest.raises(ValueError, match="candidate_ordering"):
        fathomdb_track3.order_graph_candidates(seeds, targets, mode="invalid_mode")


def test_60a_real_db_traversal_semantics_unmodified_and_eligibility_mapped(tmp_path: Path) -> None:
    """Real FathomDB graph.expand output is unmodified; eligibility and no-gold invariants hold."""
    db_path = tmp_path / "s60a.sqlite"
    engine = Engine.open(str(db_path), use_default_embedder=False)
    try:
        engine.configure_projections(
            [ProjectionSpec(name="scope", roles=frozenset({ProjectionRole.FILTERABLE}))]
        )
        rows: list[dict[str, Any]] = [
            {
                "kind": "entity",
                "body": "alpha seed zero",
                "logical_id": "seed-0",
                "source_id": "s60a:seed-0",
                "properties": {"scope": "allowed"},
            },
            {
                "kind": "entity",
                "body": "alpha seed one",
                "logical_id": "seed-1",
                "source_id": "s60a:seed-1",
                "properties": {"scope": "allowed"},
            },
            {
                "kind": "entity",
                "body": "allowed target zero",
                "logical_id": "target-allowed",
                "source_id": "s60a:target-allowed",
                "properties": {"scope": "allowed"},
            },
            {
                "kind": "entity",
                "body": "foreign target forbidden",
                "logical_id": "target-foreign",
                "source_id": "s60a:target-foreign",
                "properties": {"scope": "forbidden"},
            },
            {
                "edge": {
                    "kind": "relates",
                    "from": "seed-0",
                    "to": "target-allowed",
                    "source_id": "s60a:e1",
                }
            },
            {
                "edge": {
                    "kind": "relates",
                    "from": "seed-0",
                    "to": "target-foreign",
                    "source_id": "s60a:e2",
                }
            },
        ]
        engine.write(rows)
        engine.drain(timeout_s=30.0)

        read_ctx = ReadContextV1(
            view=ReadView(),
            eligibility=SearchFilter(
                property_predicates=[PropertyPredicate(key="scope", op="eq", value="allowed")]
            ),
        )
        req = GraphExpandRequestV1(
            schema_version=1,
            seed=GraphExplicitSeedV1(
                schema_version=1,
                type="explicit",
                logical_ids=(
                    IdSpace(space="logical", value="seed-0"),
                    IdSpace(space="logical", value="seed-1"),
                ),
            ),
            direction="outgoing",
            edge_kinds=(),
            target_kinds=(),
            context=CurrentGraphReadContextV1(schema_version=1, type="current", context=read_ctx),
            max_depth=1,
            result_limit=10,
            max_work_units="1000",
            include_explanation=False,
            edge_predicates=(),
            target_predicates=(PropertyPredicate(key="scope", op="eq", value="allowed"),),
        )
        expanded = fathomdb.graph.expand(engine, req)
        before_snapshot = dataclasses.asdict(expanded)

        concat_ids = fathomdb_track3.order_graph_candidates(
            expanded.seeds, expanded.targets, mode="concat"
        )
        interleave_ids = fathomdb_track3.order_graph_candidates(
            expanded.seeds, expanded.targets, mode="interleave"
        )

        # Traversal result is never mutated.
        assert dataclasses.asdict(expanded) == before_snapshot
        # Forbidden scope target is absent under both orderings.
        assert "target-foreign" not in concat_ids
        assert "target-foreign" not in interleave_ids
        assert "target-allowed" in concat_ids
        assert set(concat_ids) == set(interleave_ids)
        assert interleave_ids == ["seed-0", "target-allowed", "seed-1"]
    finally:
        engine.close()


def test_60a_paired_bootstrap_summary_tracks_discordance() -> None:
    """Paired bootstrap summary separates discordant wins/losses and computes finite 95% CI."""
    control = [0.0, 1.0, 0.0, 0.0, 1.0, 0.0]
    treatment = [1.0, 1.0, 1.0, 0.0, 0.0, 1.0]
    ids = [f"q{i}" for i in range(len(control))]

    summary = summarize_paired_metric(ids, control, treatment, seed=83760, resamples=2000)
    assert summary["n"] == 6
    assert math.isclose(summary["control_mean"], 2 / 6)
    assert math.isclose(summary["treatment_mean"], 4 / 6)
    assert math.isclose(summary["delta_mean"], 2 / 6)
    assert summary["treatment_wins"] == ["q0", "q2", "q5"]
    assert summary["control_wins"] == ["q4"]
    assert summary["ci95_low"] <= summary["delta_mean"] <= summary["ci95_high"]


# ---------------------------------------------------------------------------
# 60B-1 — Span Attribution Control & Slice 40A pack_evidence (R37-ATTRIBUTION-CONTROL)
# ---------------------------------------------------------------------------


def test_60b1_span_preserving_control_and_pack_evidence_unicode_and_isolation(
    tmp_path: Path,
) -> None:
    """Real FathomDB resolve_evidence_many + pack_evidence preserves Unicode spans & isolation."""
    db_path = tmp_path / "s60b1.sqlite"
    engine = Engine.open(str(db_path), use_default_embedder=False)
    try:
        engine.configure_projections(
            [ProjectionSpec(name="scope", roles=frozenset({ProjectionRole.FILTERABLE}))]
        )
        unicode_body = "Needle clinical café e\u0301 中 🦀 verified span content."
        foreign_body = "Needle clinical secret foreign-scope record must never leak."
        engine.write(
            [
                {
                    "kind": "doc",
                    "body": unicode_body,
                    "logical_id": "doc-allowed",
                    "source_id": "src:allowed",
                    "properties": {"scope": "allowed", "revision_id": "doc-allowed:rev-1"},
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "doc-allowed:rev-1",
                        "source_version_id": "src:allowed:v1",
                    },
                },
                {
                    "kind": "doc",
                    "body": foreign_body,
                    "logical_id": "doc-foreign",
                    "source_id": "src:foreign",
                    "properties": {"scope": "foreign", "revision_id": "doc-foreign:rev-1"},
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "doc-foreign:rev-1",
                        "source_version_id": "src:foreign:v1",
                    },
                },
            ]
        )
        engine.drain(timeout_s=30.0)

        ctx = engine.freeze_read_context(
            ReadContextV1(
                view=ReadView(),
                eligibility=SearchFilter(
                    property_predicates=[PropertyPredicate(key="scope", op="eq", value="allowed")]
                ),
            )
        )
        ev_res = engine.search_with_evidence(
            EvidenceSearchRequestV1(
                query="Needle clinical",
                context=ctx,
                limit=5,
                rerank_depth=0,
                alpha=0.0,
            )
        )
        resolved_items = engine.resolve_evidence_many(
            EvidenceResolveManyRequestV1(
                evidence_refs=[e.evidence_ref for e in ev_res.evidence],
                context=ctx,
            )
        )

        preserved = preserve_resolved_evidence_spans(ev_res, resolved_items, allowed_scope="allowed")
        assert len(preserved["retained_spans"]) == 1
        assert preserved["foreign_or_stale_violations"] == 0
        span = preserved["retained_spans"][0]
        assert span["logical_id"] == "doc-allowed"
        assert span["artifact_revision_id"] == "doc-allowed:rev-1"
        assert span["evidence_text"] == unicode_body
        assert span["exact_utf8_span_verified"] is True

        packed = pack_resolved_evidence_items(
            ev_res, resolved_items, budget_bytes=256, allowed_scope="allowed"
        )
        assert packed["bytes_used"] == len(packed["text"].encode("utf-8"))
        assert packed["bytes_used"] <= 256
        assert packed["emitted_count"] == 1
        assert packed["bijective_labels"] is True
        assert packed["exact_rendered_slices_verified"] is True
        assert packed["foreign_or_stale_violations"] == 0
        assert "foreign-scope" not in packed["text"]
        assert "café e\u0301 中 🦀" in packed["text"]
    finally:
        engine.close()


# ---------------------------------------------------------------------------
# 60B-2 — R3 Risk/Coverage Policy Calibration & Clopper-Pearson (R37-RISK-CURVE)
# ---------------------------------------------------------------------------


def test_60b2_dev_calibration_clopper_pearson_and_auroc() -> None:
    """R3 calibration chooses highest >=95% dev threshold; CP upper handles zero discordance."""
    r3 = _load_module("r3_risk_curve_test", "data/0.8.37/slice-60/r3_risk_curve.py")

    # 20 dev positives: 19 >= 1.5, 1 at 0.5 -> highest threshold accepting >=95% (19/20) is 1.5.
    pos_scores: list[float | None] = [0.5, *([1.5] * 10), *([2.5] * 9)]
    cal = r3.calibrate_recall_threshold(pos_scores, target_recall=0.95)
    assert cal["feasible"] is True
    assert math.isclose(cal["threshold"], 1.5)
    assert math.isclose(cal["achieved_recall"], 19 / 20)

    # Missing scores count as non-acceptance and can make 95% infeasible.
    infeasible = r3.calibrate_recall_threshold([None, None, 1.0, 2.0, 3.0], target_recall=0.95)
    assert infeasible["feasible"] is False
    assert infeasible["threshold"] is None

    # Zero discordance at n=200 must match slice-20 input-lock.json exact CP upper 0.01827534...
    zero_cp = r3.clopper_pearson_paired_delta_far([False] * 200, [False] * 200, margin=0.03)
    assert math.isclose(zero_cp["delta_far"], 0.0)
    assert math.isclose(zero_cp["upper_delta"], 0.018275340355136227, rel_tol=1e-9)
    assert zero_cp["verdict"] == "PASS"

    # Large FAR increase -> UNMET (lower_delta > 0.03)
    bad_cp = r3.clopper_pearson_paired_delta_far(
        [False] * 200, [True] * 25 + [False] * 175, margin=0.03
    )
    assert bad_cp["lower_delta"] > 0.03
    assert bad_cp["verdict"] == "UNMET"

    # AUROC with ties and missing scores preserves scoreability diagnostics.
    auroc = r3.compute_auroc([True, True, True, False, False], [3.0, 2.0, None, 1.0, 2.0])
    assert auroc["scoreable_positives"] == 2
    assert auroc["total_positives"] == 3
    assert auroc["scoreable_negatives"] == 2
    assert math.isclose(auroc["auroc"], 0.875)


# ---------------------------------------------------------------------------
# 60C — Readiness predicate allows nonvector not_declared & blocks partial rate
# ---------------------------------------------------------------------------


def test_60c_readiness_predicate_allows_nonvector_not_declared_and_forbids_partial_rate() -> None:
    """Nonvector not_declared is not a failure; partial/over-deadline returns None useful rate."""
    ready_ok = evaluate_60c_readiness_predicate(
        generation_readiness="ready",
        pending_count="0",
        failed_count="0",
        runtime_embedder_available=True,
        projections=[
            {"name": "bucket", "dense_readiness": "not_declared"},
            {"name": "dense", "dense_readiness": "ready"},
        ],
        vector_projection_names={"dense"},
        elapsed_seconds=250.0,
        deadline_seconds=300.0,
        corpus_count=10000,
        canonical_rows_observed=10000,
        distinct_vector_write_cursors_observed=10000,
    )
    assert ready_ok["dense_ready"] is True
    assert ready_ok["passed"] is True
    assert ready_ok["useful_items_per_second"] == pytest.approx(40.0)

    # B04-like partial drain at 300.0001s must NEVER report a useful_items_per_second number.
    b04_partial = evaluate_60c_readiness_predicate(
        generation_readiness="processing",
        pending_count="2832",
        failed_count="0",
        runtime_embedder_available=True,
        projections=[
            {"name": "bucket", "dense_readiness": "not_declared"},
            {"name": "dense", "dense_readiness": "embedding"},
        ],
        vector_projection_names={"dense"},
        elapsed_seconds=300.0001,
        deadline_seconds=300.0,
        corpus_count=10000,
        canonical_rows_observed=10000,
        distinct_vector_write_cursors_observed=7168,
    )
    assert b04_partial["dense_ready"] is False
    assert b04_partial["passed"] is False
    assert b04_partial["useful_items_per_second"] is None


# ---------------------------------------------------------------------------
# 60D — Offline prerequisite audit produces honest UNAVAILABLE receipt
# ---------------------------------------------------------------------------


def test_60d_offline_audit_detects_missing_int8_and_digest_mismatch() -> None:
    """Offline 60D audit verifies ISA, FP32 digest mismatch, and missing onnx/int8 assets."""
    receipt = audit_60d_offline_prerequisites(repo_root=REPO_ROOT)
    assert receipt["disposition"] == "UNAVAILABLE"
    assert receipt["network_downloads_attempted"] is False
    assert receipt["spend_usd"] == 0.0
    assert receipt["fp32_onnx"]["digest_matches_pinned"] is False
    assert receipt["int8_onnx_artifacts_found"] == []
    assert receipt["python_packages"]["onnx_installed"] is False
    assert receipt["ort_bge_contract_gaps"]["defaults_to_cls_not_mean"] is True
    assert receipt["ort_bge_contract_gaps"]["hardcodes_batch_size_one"] is True
