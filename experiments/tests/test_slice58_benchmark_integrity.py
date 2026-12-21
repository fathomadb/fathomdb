"""Slice 58 TDD regression tests for Experiment & Benchmark Integrity (EXT-P1-02, EXT-P1-03, EXT-P2-08..EXT-P2-13).

All tests are deterministic and execute zero live paid API requests.
"""

from __future__ import annotations

import hashlib
import importlib
import importlib.util
import json
import math
import sys
import types
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from experiments import sdk_benchmark
from experiments.adapters import (
    _common,
    hipporag2_track3,
    kuzu_track3,
    naive_rag_track2,
    surrealdb_track3,
)

REPO_ROOT = Path(__file__).resolve().parents[2]


def _ensure_fathomdb_importable(monkeypatch: pytest.MonkeyPatch) -> None:
    """Install a minimal stub only when native ``fathomdb`` is absent from the interpreter."""
    if importlib.util.find_spec("fathomdb") is not None:
        return

    class _StubObj:
        def __init__(self, *args: Any, **kwargs: Any) -> None:
            for k, v in kwargs.items():
                setattr(self, k, v)

    class _FakeFathomdbModule(types.ModuleType):
        def __getattr__(self, item: str) -> Any:
            return _StubObj

    fake = _FakeFathomdbModule("fathomdb")
    fake.__version__ = "0.8.38-stub"  # type: ignore[attr-defined]
    fake.graph = SimpleNamespace(expand=lambda engine, req: SimpleNamespace(seeds=[], targets=[], work_units=0))  # type: ignore[attr-defined]
    fake.Engine = _StubObj  # type: ignore[attr-defined]
    fake.ProjectionRole = SimpleNamespace(FILTERABLE="filterable", SEARCHABLE="searchable")  # type: ignore[attr-defined]
    fake.pack_evidence = lambda *a, **k: None  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "fathomdb", fake)


def _install_fake_genai(
    monkeypatch: pytest.MonkeyPatch,
    responses: list[tuple[str, int, int]],
) -> list[dict[str, Any]]:
    """Install a deterministic fake ``google.genai`` module recording all calls."""
    recorded: list[dict[str, Any]] = []
    queue = list(responses)

    class _FakeModels:
        def generate_content(
            self, *, model: str, contents: str, config: dict[str, Any] | None = None
        ) -> Any:
            recorded.append({"model": model, "contents": contents, "config": config})
            text, p_tok, c_tok = queue.pop(0)
            return SimpleNamespace(
                text=text,
                usage_metadata=SimpleNamespace(
                    prompt_token_count=p_tok,
                    candidates_token_count=c_tok,
                    total_token_count=p_tok + c_tok,
                ),
            )

    class _FakeClient:
        def __init__(self, *, api_key: str) -> None:
            self.api_key = api_key
            self.models = _FakeModels()

    fake_genai = types.ModuleType("google.genai")
    fake_genai.Client = _FakeClient  # type: ignore[attr-defined]
    fake_google = types.ModuleType("google")
    fake_google.genai = fake_genai  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "google", fake_google)
    monkeypatch.setitem(sys.modules, "google.genai", fake_genai)
    monkeypatch.setenv("GEMINI_API_KEY", "unit-test-fake-key")
    return recorded


def _sha_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# ---------------------------------------------------------------------------
# EXT-P1-02 — Canonical IR metrics, all 4 Track 3 adapters, and doc hold
# ---------------------------------------------------------------------------


def test_ext_p1_02_canonical_ir_metric_helpers_exact_formulas() -> None:
    """Rank-2 single hit gives nDCG@10 ~= 0.6309 and MRR = 0.5; fractional recall and @10 cutoff hold."""
    # Single relevant item at rank 2 (index 1)
    retrieved_rank2 = ["x0", "g1", "x2"]
    assert _common.recall_at_k(retrieved_rank2, ["g1"], k=10) == pytest.approx(1.0)
    assert _common.ndcg_at_k(retrieved_rank2, ["g1"], k=10) == pytest.approx(
        1.0 / math.log2(3.0), rel=1e-6
    )
    assert _common.reciprocal_rank(retrieved_rank2, ["g1"], k=10) == pytest.approx(0.5)
    assert _common.complete_support_at_k(retrieved_rank2, ["g1"], k=10) == pytest.approx(1.0)

    # Multi-evidence query with 1 of 2 found in top-10 -> fractional recall = 0.5, complete_support = 0.0
    retrieved_partial = ["g1", "x1", "x2", "x3"]
    assert _common.recall_at_k(retrieved_partial, ["g1", "g2"], k=5) == pytest.approx(0.5)
    assert _common.recall_at_k(retrieved_partial, ["g1", "g2"], k=10) == pytest.approx(0.5)
    assert _common.complete_support_at_k(retrieved_partial, ["g1", "g2"], k=10) == pytest.approx(0.0)
    expected_ndcg = 1.0 / (1.0 + 1.0 / math.log2(3.0))
    assert _common.ndcg_at_k(retrieved_partial, ["g1", "g2"], k=10) == pytest.approx(
        expected_ndcg, rel=1e-6
    )

    # Evidence at rank 15 must NOT count toward @10 metrics or complete_support_at_10
    retrieved_rank15 = [f"d{i}" for i in range(14)] + ["g1"]
    assert _common.complete_support_at_k(retrieved_rank15, ["g1"], k=10) == pytest.approx(0.0)
    assert _common.recall_at_k(retrieved_rank15, ["g1"], k=10) == pytest.approx(0.0)
    assert _common.ndcg_at_k(retrieved_rank15, ["g1"], k=10) == pytest.approx(0.0)
    assert _common.reciprocal_rank(retrieved_rank15, ["g1"], k=10) == pytest.approx(0.0)

    # Duplicate retrieved relevant ID must never inflate recall or nDCG above true values
    assert _common.recall_at_k(["g1", "g1"], ["g1", "g2"], k=10) == pytest.approx(0.5)
    assert _common.ndcg_at_k(["g1", "g1"], ["g1", "g2"], k=10) == pytest.approx(
        expected_ndcg, rel=1e-6
    )


def test_ext_p1_02_all_four_track3_adapters_use_canonical_metrics(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """All 4 Track 3 adapters compute retrieval metrics via canonical IR helpers and @10 complete support."""
    _ensure_fathomdb_importable(monkeypatch)
    fathomdb_track3 = importlib.import_module("experiments.adapters.fathomdb_track3")

    for mod in (fathomdb_track3, kuzu_track3, surrealdb_track3, hipporag2_track3):
        source = Path(mod.__file__).read_text(encoding="utf-8")
        assert "recall_at_k(" in source, f"{mod.__name__} missing recall_at_k"
        assert "ndcg_at_k(" in source, f"{mod.__name__} missing ndcg_at_k"
        assert "reciprocal_rank(" in source, f"{mod.__name__} missing reciprocal_rank"
        assert "complete_support_at_k(" in source, f"{mod.__name__} missing complete_support_at_k"

        # Verify _build_metrics separates complete_support_at_10 from uncapped complete_recall
        per_item = [
            {
                "recall_at_5": 0.5,
                "recall_at_10": 0.5,
                "ndcg_at_10": 1.0 / math.log2(3.0),
                "mrr": 0.5,
                "complete_support_at_10": 0.0,
                "complete_recall": 1.0,
                "exact_citation": 0.0,
                "path_exact": 0.0,
                "scope_violations": 0,
                "abstained": False,
                "gold_abstain": False,
            }
        ]
        kwargs: dict[str, Any] = {
            "per_item": per_item,
            "timings_ms": [1.0],
            "ingest_s": 0.1,
            "num_items": 5,
            "storage_mib": 0.1,
            "totals": {"cost_usd": 0.0, "total_tokens": 0, "tool_calls": 1},
        }
        if mod is surrealdb_track3:
            kwargs["driver_rss_mib"] = 1.0
        metrics = mod._build_metrics("retrieval", **kwargs)
        assert metrics["complete_support_at_10"] == pytest.approx(0.0)
        assert metrics["complete_evidence_recall"] == pytest.approx(1.0)
        assert metrics["ndcg_at_10"] == pytest.approx(1.0 / math.log2(3.0), rel=1e-6)
        assert metrics["mrr"] == pytest.approx(0.5)


def test_ext_p1_02_docs_benchmarks_track3_hold_notice_present() -> None:
    """docs/benchmarks/index.md carries an explicit Track 3 hold/retraction notice pending rescoring."""
    doc_text = (REPO_ROOT / "docs/benchmarks/index.md").read_text(encoding="utf-8")
    track3_start = doc_text.index("## Track 3")
    track4_start = doc_text.index("## Track 4")
    track3_section = doc_text[track3_start:track4_start].lower()
    assert "held" in track3_section or "retract" in track3_section
    assert "rescor" in track3_section
    assert "complete support@10" in track3_section or "complete_support@10" in track3_section
    assert "proves fathomdb matches dedicated graph stores" not in track3_section


# ---------------------------------------------------------------------------
# EXT-P1-03 — Budget pre-reservation, immediate spend ledger, and resume
# ---------------------------------------------------------------------------


def test_ext_p1_03_prereserves_max_output_tokens_before_dispatch(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Live call whose prompt + bounded max_output_tokens exceeds remaining cap fails BEFORE dispatch."""
    recorded = _install_fake_genai(
        monkeypatch,
        [(json.dumps({"answer": "should never run", "cited_ids": [], "abstained": False}), 10, 10)],
    )
    store = _common.CheckpointStore(tmp_path / "ckpt")
    # max_output_tokens=1000 => max completion cost alone is $0.010; cap $0.005 must refuse before API call.
    client = _common.ReaderJudgeClient(
        {
            "cap_usd": 0.005,
            "reader_judge_model": "gemini-hydrogen",
            "dry_run": False,
            "answer_max_output_tokens": 1000,
        },
        checkpoint_store=store,
    )
    with pytest.raises(_common.BudgetExceededError):
        client.answer("What is X?", [{"id": "d1", "body": "X is 42"}], item_id="q1")
    assert recorded == [], "generate_content must NOT be called when worst-case reservation exceeds cap"


def test_ext_p1_03_passes_explicit_max_output_tokens_and_persists_partial_item_spend_and_resumes(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """If answer() succeeds and judge() hits budget, answer()'s cost is persisted and restored on resume."""
    # answer_max_output_tokens=500 => worst-case completion = $0.005
    # judge_max_output_tokens=500 => worst-case completion = $0.005
    # Suppose cap = $0.008:
    # 1. answer() worst-case ~= $0.0051 <= $0.008 -> DISPATCHED! Actual usage: 400k prompt ($1.00? no: 400 prompt + 400 completion => $0.001 + $0.004 = $0.005)
    # 2. Remaining cap = $0.003. judge() worst-case ~= $0.0051 > $0.003 -> REFUSED BEFORE DISPATCH!
    # 3. answer()'s actual $0.005 MUST already be persisted in the checkpoint spend ledger!
    # 4. Resuming a new client on the same checkpoint directory with cap=$0.008 restores spent_usd=$0.005
    #    and refuses a new call whose worst-case ($0.0051) exceeds remaining ($0.003)!
    recorded = _install_fake_genai(
        monkeypatch,
        [
            (
                json.dumps({"answer": "X is 42", "cited_ids": ["d1"], "abstained": False}),
                400,
                400,
            ),
            (
                json.dumps({"correct": True, "grounded": True, "attributed": True, "temporal_correct": True}),
                100,
                50,
            ),
        ],
    )
    ckpt_dir = tmp_path / "ckpt"
    identity = {
        "adapter": "test_adapter",
        "dataset": "mini",
        "input_sha256": "a" * 64,
        "config_sha256": "b" * 64,
        "model": "gemini-hydrogen",
        "dry_run": False,
    }
    store1 = _common.CheckpointStore(ckpt_dir, identity=identity)
    client1 = _common.ReaderJudgeClient(
        {
            "cap_usd": 0.008,
            "reader_judge_model": "gemini-hydrogen",
            "dry_run": False,
            "answer_max_output_tokens": 500,
            "judge_max_output_tokens": 500,
        },
        checkpoint_store=store1,
    )

    ans = client1.answer("What is X?", [{"id": "d1", "body": "X is 42"}], item_id="q1")
    assert len(recorded) == 1
    assert recorded[0]["config"] is not None
    assert recorded[0]["config"].get("max_output_tokens") == 500
    expected_ans_cost = (400 / 1_000_000.0) * 2.50 + (400 / 1_000_000.0) * 10.00
    assert ans["cost_usd"] == pytest.approx(expected_ans_cost)

    with pytest.raises(_common.BudgetExceededError):
        client1.judge(
            "What is X?",
            ans["answer"],
            {"answer": "X is 42"},
            item_id="q1",
            evidence=[{"id": "d1", "body": "X is 42"}],
            cited_ids=["d1"],
        )
    # Judge call was refused BEFORE dispatch
    assert len(recorded) == 1
    # Even though store1.record("q1", ...) was NEVER called, answer()'s billed cost is durably persisted!
    assert store1.totals()["cost_usd"] == pytest.approx(expected_ans_cost)

    # Reopen checkpoint directory in a fresh store + client: prior spend MUST be restored and enforced
    store2 = _common.CheckpointStore(ckpt_dir, identity=identity)
    assert store2.totals()["cost_usd"] == pytest.approx(expected_ans_cost)
    client2 = _common.ReaderJudgeClient(
        {
            "cap_usd": 0.008,
            "reader_judge_model": "gemini-hydrogen",
            "dry_run": False,
            "answer_max_output_tokens": 500,
            "judge_max_output_tokens": 500,
        },
        checkpoint_store=store2,
    )
    assert client2.spent_usd == pytest.approx(expected_ans_cost)
    with pytest.raises(_common.BudgetExceededError):
        client2.answer("What is X?", [{"id": "d1", "body": "X is 42"}], item_id="q1")
    assert len(recorded) == 1


# ---------------------------------------------------------------------------
# EXT-P2-08 — CheckpointStore run-identity fingerprinting
# ---------------------------------------------------------------------------


def test_ext_p2_08_checkpoint_store_rejects_dry_run_to_live_and_identity_mismatches(
    tmp_path: Path,
) -> None:
    """Dry-run checkpoint followed by live-run open (or model/config/input/adapter mismatch) fails closed."""
    ckpt_dir = tmp_path / "shared_ckpt"
    dry_identity = {
        "adapter": "naive_rag_track2",
        "dataset": "locomo",
        "input_sha256": "1" * 64,
        "config_sha256": "2" * 64,
        "model": "gemini-hydrogen",
        "dry_run": True,
    }
    store_dry = _common.CheckpointStore(ckpt_dir, identity=dry_identity)
    store_dry.record("q1", {"answer": "[dry-run q1] fake"})

    # Same identity resumes cleanly
    store_same = _common.CheckpointStore(ckpt_dir, identity=dry_identity)
    assert store_same.is_done("q1")

    # Switching dry_run True -> False MUST fail closed with ValueError
    with pytest.raises(ValueError, match="identity"):
        _common.CheckpointStore(ckpt_dir, identity={**dry_identity, "dry_run": False})

    # Changing adapter, model, config_sha256, or input_sha256 MUST fail closed
    for field, new_val in (
        ("adapter", "fathomdb_track2"),
        ("model", "gemini-4-hydrogen"),
        ("config_sha256", "3" * 64),
        ("input_sha256", "4" * 64),
    ):
        with pytest.raises(ValueError, match="identity"):
            _common.CheckpointStore(ckpt_dir, identity={**dry_identity, field: new_val})

    # Unattributed legacy checkpoint directory cannot be reused for a live run
    legacy_dir = tmp_path / "legacy_ckpt"
    legacy = _common.CheckpointStore(legacy_dir)
    legacy.record("q1", {"answer": "stale"})
    with pytest.raises(ValueError, match="checkpoint"):
        _common.CheckpointStore(legacy_dir, identity={**dry_identity, "dry_run": False})


# ---------------------------------------------------------------------------
# EXT-P2-09 — Judge evidence + cited_ids propagation & scoring
# ---------------------------------------------------------------------------


def test_ext_p2_09_judge_uses_evidence_and_citations_in_dry_run_and_live_prompt(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Identical answers with supporting vs contradictory/missing evidence produce distinct scores & prompts."""
    dry_client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    )
    answer = "Alice relocated to Portland in June"
    gold = {"answer": "Portland", "abstain": False}

    supported = dry_client.judge(
        "Where did Alice relocate?",
        answer,
        gold,
        item_id="q1",
        evidence=[{"id": "d1", "body": "Alice relocated to Portland in June 2025."}],
        cited_ids=["d1"],
    )
    contradicted = dry_client.judge(
        "Where did Alice relocate?",
        answer,
        gold,
        item_id="q1",
        evidence=[{"id": "d1", "body": "Bob enjoys hiking in Denver during winter."}],
        cited_ids=["d1"],
    )
    hallucinated_citation = dry_client.judge(
        "Where did Alice relocate?",
        answer,
        gold,
        item_id="q1",
        evidence=[{"id": "d1", "body": "Alice relocated to Portland in June 2025."}],
        cited_ids=["d999"],
    )
    missing_evidence = dry_client.judge(
        "Where did Alice relocate?",
        answer,
        gold,
        item_id="q1",
        evidence=[],
        cited_ids=[],
    )

    assert supported["grounded"] is True
    assert supported["attributed"] is True
    assert contradicted["grounded"] is False
    assert contradicted["attributed"] is False
    assert hallucinated_citation["grounded"] is True
    assert hallucinated_citation["attributed"] is False
    assert missing_evidence["grounded"] is False
    assert missing_evidence["attributed"] is False

    # Live prompt MUST include evidence and cited_ids explicitly and differ between supporting/contradictory
    recorded = _install_fake_genai(
        monkeypatch,
        [
            (json.dumps({"correct": True, "grounded": True, "attributed": True, "temporal_correct": True}), 100, 20),
            (json.dumps({"correct": True, "grounded": False, "attributed": False, "temporal_correct": True}), 100, 20),
        ],
    )
    live_client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": False}
    )
    live_client.judge(
        "Where did Alice relocate?",
        answer,
        gold,
        item_id="q1",
        evidence=[{"id": "d1", "body": "Alice relocated to Portland in June 2025."}],
        cited_ids=["d1"],
    )
    live_client.judge(
        "Where did Alice relocate?",
        answer,
        gold,
        item_id="q1",
        evidence=[{"id": "d2", "body": "Bob enjoys hiking in Denver."}],
        cited_ids=["d999"],
    )
    assert len(recorded) == 2
    assert "Portland" in recorded[0]["contents"] and "d1" in recorded[0]["contents"]
    assert "Denver" in recorded[1]["contents"] and "d999" in recorded[1]["contents"]
    assert recorded[0]["contents"] != recorded[1]["contents"]


def test_ext_p2_09_all_nine_adapters_pass_evidence_and_cited_ids_to_judge() -> None:
    """All 9 benchmark adapters pass evidence and cited_ids into client.judge(...)."""
    adapters_dir = REPO_ROOT / "experiments" / "adapters"
    adapter_files = [
        "fathomdb_track2.py",
        "naive_rag_track2.py",
        "mem0_track2.py",
        "graphiti_track2.py",
        "fathomdb_track3.py",
        "surrealdb_track3.py",
        "hipporag2_track3.py",
        "kuzu_track3.py",
        "sqlite_fts5.py",
    ]
    for fname in adapter_files:
        text = (adapters_dir / fname).read_text(encoding="utf-8")
        assert "client.judge(" in text, f"{fname} does not call client.judge("
        idx = text.index("client.judge(")
        call_slice = text[idx : idx + 300]
        assert "evidence=" in call_slice, f"{fname} omits evidence= in client.judge("
        assert "cited_ids=" in call_slice, f"{fname} omits cited_ids= in client.judge("


# ---------------------------------------------------------------------------
# EXT-P2-10 — sdk_benchmark receipt-mode oracle verification
# ---------------------------------------------------------------------------


def test_ext_p2_10_receipt_oracle_requires_exact_receipt_match() -> None:
    """Two differing write receipts cannot both verify; presence-only & empty-ID checks are rejected."""
    case = {
        "id": "write-receipt-case",
        "family": "latency_capacity",
        "operation_id": "engine.write",
        "operation_version": 1,
        "arguments": {},
    }
    fixture = {
        "schema_version": sdk_benchmark.FIXTURE_SCHEMA_V2,
        "oracle_mode": "receipt",
        "queries": [{"id": "q1", "text": "write payload"}],
        "gold": {"q1": {"ids": [], "receipt": {"written": 1, "outcome": "committed"}}},
    }

    good_samples = [
        {"query_id": "q1", "elapsed_ns": 100_000, "ids": [], "receipt": {"written": 1, "outcome": "committed"}}
    ]
    metrics, ordered_ids, seen_receipts = sdk_benchmark._aggregate(case, good_samples, fixture, seed=1)
    assert metrics["p50_ms"] > 0.0
    assert ordered_ids == {"q1": []}
    assert seen_receipts == {"q1": {"written": 1, "outcome": "committed"}}
    assert sdk_benchmark._check_oracle(case, fixture, ordered_ids, seen_receipts) == "verified"

    # Differing receipt MUST fail verification
    with pytest.raises(ValueError, match="receipt"):
        sdk_benchmark._check_oracle(
            case, fixture, ordered_ids, {"q1": {"written": 2, "outcome": "committed"}}
        )

    # Presence-only check (missing seen_receipts) MUST fail closed
    with pytest.raises(ValueError, match="receipt"):
        sdk_benchmark._check_oracle(case, fixture, ordered_ids)

    # Empty-ID list oracle in receipt mode MUST be rejected (cannot bypass receipt comparison)
    bad_empty_id_oracle_fixture = {
        "schema_version": sdk_benchmark.FIXTURE_SCHEMA_V2,
        "oracle_mode": "receipt",
        "queries": [{"id": "q1", "text": "write payload"}],
        "gold": {"q1": {"ids": []}},
        "oracles": {"engine.write": {"q1": []}},
    }
    with pytest.raises(ValueError, match="receipt"):
        sdk_benchmark._check_oracle(
            case,
            bad_empty_id_oracle_fixture,
            {"q1": []},
            {"q1": {"written": 999}},
        )

    # Explicit expected receipt dict in fixture["oracles"][op][qid] verifies exact match and rejects mismatch
    oracle_dict_fixture = {
        "schema_version": sdk_benchmark.FIXTURE_SCHEMA_V2,
        "oracle_mode": "receipt",
        "queries": [{"id": "q1", "text": "write payload"}],
        "gold": {"q1": {"ids": []}},
        "oracles": {"engine.write": {"q1": {"written": 1}}},
    }
    assert (
        sdk_benchmark._check_oracle(case, oracle_dict_fixture, {"q1": []}, {"q1": {"written": 1}})
        == "verified"
    )
    with pytest.raises(ValueError, match="receipt"):
        sdk_benchmark._check_oracle(case, oracle_dict_fixture, {"q1": []}, {"q1": {"written": 2}})


# ---------------------------------------------------------------------------
# EXT-P2-11 — Cold-open warmup receipt honesty
# ---------------------------------------------------------------------------


def test_ext_p2_11_cold_open_with_default_embedder_records_zero_executed_warmups(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """When is_cold_open (use_default_embedder=True) forces 0 warmups, receipts report 0 executed warmups."""
    native_path = tmp_path / "libfake.so"
    native_path.write_bytes(b"fake-native")
    driver_path = tmp_path / "fake_driver.py"
    driver_path.write_text("# fake driver\n", encoding="utf-8")
    bootstrap_path = tmp_path / "fake_cli"
    bootstrap_path.write_text("#!/bin/sh\n", encoding="utf-8")

    arm = {
        "schema_version": "sdk.arm.v1",
        "sdk": "python",
        "sdk_version": "0.8.38",
        "engine_revision": "rev-test",
        "dependency_closure_sha256": "c" * 64,
        "wrapper_sha256": "d" * 64,
        "features": [],
        "device": "cpu",
        "runtime": {"name": "python", "version": "3.12"},
        "driver": {"path": str(driver_path), "sha256": _sha_bytes(driver_path.read_bytes())},
        "native": {"path": str(native_path), "sha256": _sha_bytes(native_path.read_bytes())},
        "bootstrap_cli": {"path": str(bootstrap_path), "sha256": _sha_bytes(bootstrap_path.read_bytes())},
    }
    arm_path = tmp_path / "arm.json"
    arm_path.write_text(json.dumps(arm), encoding="utf-8")
    arm_binding = {"path": str(arm_path), "sha256": _sha_bytes(arm_path.read_bytes())}

    fixture = {
        "schema_version": sdk_benchmark.FIXTURE_SCHEMA_V2,
        "oracle_mode": "receipt",
        "corpus": [{"id": "d1", "body": "alpha"}],
        "queries": [{"id": "q1", "text": "open"}],
        "gold": {"q1": {"ids": [], "receipt": {"opened": True}}},
    }
    fixture_path = tmp_path / "fixture.json"
    fixture_path.write_text(json.dumps(fixture), encoding="utf-8")

    case = {
        "id": "open-default-embedder",
        "family": "latency_capacity",
        "operation_id": "engine.open",
        "operation_version": 1,
        "required": True,
        "setup": "canonical-v2",
        "boundary": "sdk_call_to_materialized_result",
        "arguments": {"query_set": "all", "use_default_embedder": True},
    }
    plan = {
        "schema_version": sdk_benchmark.PLAN_SCHEMA_V2,
        "program_track": None,
        "suite_id": "s58-warmup-test",
        "fixtures": {
            "manifest": {"path": str(fixture_path), "sha256": _sha_bytes(fixture_path.read_bytes())}
        },
        "arms": [{"sdk": "python", "artifact": arm_binding}],
        "cases": [case],
        "sampling": {
            "warmup_per_query": 3,
            "repetitions": 1,
            "seed": 7,
            "cache_state": "steady_after_declared_warmup",
            "concurrency": 1,
            "order": "balanced",
        },
        "output": {"result_schema": sdk_benchmark.RESULT_SCHEMA, "metrics": ["p50_ms"]},
    }

    db_path = tmp_path / "seed.sqlite"
    db_path.write_bytes(b"sqlite")

    def fake_prepare(*args: Any, **kwargs: Any) -> tuple[Path, dict[str, Any]]:
        assert kwargs.get("warmup_per_query", 0) == 0
        return db_path, {"query_database_paths": {"q1": str(db_path)}}

    def fake_invoke(a: dict[str, Any], req: dict[str, Any], root: Path, timeout_s: int) -> dict[str, Any]:
        if req["mode"] == "capabilities":
            return {
                "status": "complete",
                "operations": [{"operation_id": "engine.open", "operation_version": 1}],
            }
        assert req["warmup_per_query"] == 0
        return {
            "status": "complete",
            "operation_id": "engine.open",
            "operation_version": 1,
            "identity": {"native_sha256": arm["native"]["sha256"], "sdk_version": arm["sdk_version"]},
            "effective_options": {"use_default_embedder": True},
            "resources": {"driver_peak_rss_bytes": 1024},
            "samples": [{"query_id": "q1", "elapsed_ns": 500_000, "ids": [], "receipt": {"opened": True}}],
        }

    monkeypatch.setattr(sdk_benchmark, "_prepare_repetition", fake_prepare)
    monkeypatch.setattr(sdk_benchmark, "_invoke_driver", fake_invoke)
    monkeypatch.setattr(sdk_benchmark, "_verify_pinned", lambda *a, **k: None)

    out_dir = tmp_path / "out"
    out_dir.mkdir()
    receipts_dir = tmp_path / "receipts"
    receipts_dir.mkdir()
    res = sdk_benchmark._cell(
        plan=plan,
        plan_sha="e" * 64,
        case=case,
        arm_binding={"artifact": arm_binding},
        arm=arm,
        fixture=fixture,
        output=out_dir,
        receipts_root=receipts_dir,
        suite_attempt_id="attempt-s58",
        ts=datetime(2026, 12, 20, tzinfo=UTC),
    )
    assert res["status"] == "complete"
    result_json = json.loads((out_dir / "open-default-embedder-python/result.json").read_text(encoding="utf-8"))
    exec_cfg = json.loads(
        (out_dir / "open-default-embedder-python/execution-config.json").read_text(encoding="utf-8")
    )
    assert result_json["work_counts"]["warmup_queries"] == 0
    assert exec_cfg["sampling"]["warmup_per_query"] == 0


# ---------------------------------------------------------------------------
# EXT-P2-12 — Pre-filter scope-violation counting including unknown IDs
# ---------------------------------------------------------------------------


def test_ext_p2_12_scope_violation_counters_detect_foreign_and_unknown_ids_before_filtering(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Out-of-scope AND unknown candidate IDs are counted before post-filtering (never defaulting to q_scope)."""
    _ensure_fathomdb_importable(monkeypatch)
    fathomdb_track3 = importlib.import_module("experiments.adapters.fathomdb_track3")
    slice60 = importlib.import_module("experiments.slice60_checkpoints")

    node_by_id = {
        "n_allowed": {"id": "n_allowed", "body": "ok", "scope": "tenant-a"},
        "n_foreign": {"id": "n_foreign", "body": "secret", "scope": "tenant-b"},
    }
    raw_candidates = ["n_allowed", "n_foreign", "n_unknown"]

    # 1. Canonical helper in _common
    assert _common.count_raw_scope_violations(raw_candidates, node_by_id, "tenant-a") == 2
    assert _common.count_raw_scope_violations(["n_allowed"], node_by_id, "tenant-a") == 0
    assert _common.count_raw_scope_violations(raw_candidates, node_by_id, None) == 0

    # 2. slice60_checkpoints pre-filter counter helper
    assert slice60.count_scope_violations_raw(raw_candidates, node_by_id, "tenant-a") == 2

    # 3. End-to-end fathomdb_track3.run() with a stubbed engine returning 1 foreign + 1 unknown ID
    corpus = tmp_path / "corpus.json"
    edges = tmp_path / "edges.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(json.dumps(list(node_by_id.values())), encoding="utf-8")
    edges.write_text("[]", encoding="utf-8")
    queries.write_text(
        json.dumps([{"id": "q1", "text": "ok", "seed_ids": ["n_allowed"], "hops": 1, "scope": "tenant-a"}]),
        encoding="utf-8",
    )
    gold.write_text(
        json.dumps({"q1": {"answer": "ok", "evidence_ids": ["n_allowed"], "abstain": False}}),
        encoding="utf-8",
    )

    class _LeakyEngine:
        def configure_projections(self, specs: Any) -> None:
            return None

        def write(self, rows: Any) -> None:
            return None

        def drain(self, timeout_s: float = 30.0) -> None:
            return None

        def freeze_read_context(self, ctx: Any) -> Any:
            return ctx

        def search_expand_frozen(self, text: str, frozen: Any, depth: int = 1, limit: int = 10) -> Any:
            return SimpleNamespace(all_logical_ids=list(raw_candidates))

        def close(self) -> None:
            return None

    def _fake_prepare(root: Path, **kwargs: Any) -> Any:
        db = Path(root) / "fathomdb.sqlite"
        db.write_bytes(b"")
        doc = Path(root) / "doctor.json"
        doc.write_text("{}\n", encoding="utf-8")
        return SimpleNamespace(database_path=db, doctor_path=doc)

    monkeypatch.setattr(fathomdb_track3, "prepare_test_database", _fake_prepare)
    monkeypatch.setattr(
        fathomdb_track3.Engine,
        "open",
        staticmethod(lambda *a, **k: _LeakyEngine()),
        raising=False,
    )

    art = tmp_path / "art"
    art.mkdir()
    res = fathomdb_track3.run(
        {
            "case_id": "s58-scope-leak",
            "scoreboard": "retrieval",
            "settings": {},
            "workload": {"top_k": 10},
            "measurement": {"seed": 1},
            "target_hardware": {"cpu": "t", "cores": 1, "ram_gib": 1, "storage": "ssd", "gpu": "none"},
        },
        {"corpus": corpus, "edges": edges, "queries": queries, "gold": gold},
        art,
    )
    assert res["metrics"]["scope_isolation_violations"] == pytest.approx(2.0)


# ---------------------------------------------------------------------------
# EXT-P2-13 — Explicit gold["abstain"] precedence in dry_run judge()
# ---------------------------------------------------------------------------


def test_ext_p2_13_dry_run_judge_honors_explicit_abstain_flag_before_text() -> None:
    """Explicit gold['abstain']=True takes precedence over non-empty gold['answer'] text."""
    client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    )
    gold = {"answer": "some plausible distractor text", "abstain": True}

    invented = client.judge(
        "Unanswerable query?",
        "some plausible distractor text",
        gold,
        item_id="q1",
        evidence=[{"id": "d1", "body": "some plausible distractor text"}],
        cited_ids=["d1"],
    )
    abstained = client.judge(
        "Unanswerable query?",
        "INSUFFICIENT_EVIDENCE",
        gold,
        item_id="q1",
        evidence=[],
        cited_ids=[],
    )
    assert invented["correct"] is False
    assert abstained["correct"] is True

    # Explicit abstain=False must also override an empty/abstention answer string
    gold_non_abstain = {"answer": "", "abstain": False}
    non_abstain_judge = client.judge("Q?", "INSUFFICIENT_EVIDENCE", gold_non_abstain, item_id="q2")
    assert non_abstain_judge["correct"] is False


def test_ext_p1_03_and_p2_08_adapter_end_to_end_dry_to_live_refusal_and_partial_spend_preservation(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Adapter fails closed on dry->live checkpoint reuse and preserves partial-item spend on budget block."""
    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(json.dumps([{"id": "d1", "body": "Alice lives in Portland."}]), encoding="utf-8")
    queries.write_text(json.dumps([{"id": "q1", "text": "Where does Alice live?", "category": "factoid"}]), encoding="utf-8")
    gold.write_text(json.dumps({"q1": {"answer": "Portland", "evidence_ids": ["d1"]}}), encoding="utf-8")
    inputs = {"corpus": corpus, "queries": queries, "gold": gold}
    definition = {
        "case_id": "s58-e2e-track2",
        "scoreboard": "answer",
        "product": {"name": "NaiveRAG", "version": "0.8.38"},
        "workload": {"name": "mini", "top_k": 3},
        "measurement": {"repetitions": 1, "seed": 1},
        "settings": {"chunk_size": 256, "chunk_overlap": 32, "embedder": "deterministic"},
    }

    ckpt_dir = tmp_path / "shared_ckpt"
    art_dry = tmp_path / "art_dry"
    art_dry.mkdir()
    res_dry = naive_rag_track2.run(
        definition,
        inputs,
        art_dry,
        context={
            "checkpoint_root": str(ckpt_dir),
            "budget": {"cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True},
        },
    )
    assert res_dry["status"] == "complete"

    # Reusing the same checkpoint directory for a live run MUST fail closed
    art_live_bad = tmp_path / "art_live_bad"
    art_live_bad.mkdir()
    with pytest.raises(ValueError, match="identity"):
        naive_rag_track2.run(
            definition,
            inputs,
            art_live_bad,
            context={
                "checkpoint_root": str(ckpt_dir),
                "budget": {"cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen", "dry_run": False},
            },
        )

    # Fresh checkpoint dir for live run: answer succeeds ($0.005), judge hits cap ($0.008) before dispatch
    recorded = _install_fake_genai(
        monkeypatch,
        [(json.dumps({"answer": "Portland", "cited_ids": ["d1"], "abstained": False}), 400, 400)],
    )
    ckpt_live = tmp_path / "live_ckpt"
    art_live = tmp_path / "art_live"
    art_live.mkdir()
    res_blk = naive_rag_track2.run(
        definition,
        inputs,
        art_live,
        context={
            "checkpoint_root": str(ckpt_live),
            "budget": {
                "cap_usd": 0.008,
                "reader_judge_model": "gemini-hydrogen",
                "dry_run": False,
                "answer_max_output_tokens": 500,
                "judge_max_output_tokens": 500,
            },
        },
    )
    assert res_blk["status"] == "blocked"
    assert res_blk["reason"] == "budget_exceeded"
    assert len(recorded) == 1
    expected_cost = (400 / 1_000_000.0) * 2.50 + (400 / 1_000_000.0) * 10.00
    summary = json.loads((art_live / "summary.json").read_text(encoding="utf-8"))
    assert summary["cost_usd"] == pytest.approx(expected_cost)

