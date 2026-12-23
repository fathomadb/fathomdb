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


# ---------------------------------------------------------------------------
# Slice 20 Wave 20B-1: EXT-P1-03 — SharedBudgetAuthority, conservative bounds,
# thoughts_token_count, cross-OS locks, ledger-owned totals, & all 9 adapters
# ---------------------------------------------------------------------------


def test_s20_ext_p1_03_conservative_prompt_bound_missing_usage_and_thoughts_tokens(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Token-dense prompts beat len//4; missing usage reconciles at upper bound; thoughts billed at output rate."""
    # Punctuation + JSON + CJK: 600 chars of CJK is 1800 UTF-8 bytes >> (600+3)//4 = 150
    dense_prompt = '{"k":[' + ("日" * 600) + "]}"
    upper = _common.estimate_prompt_tokens_upper_bound(dense_prompt)
    assert upper >= len(dense_prompt.encode("utf-8")) + 256
    assert upper > len(dense_prompt)

    # Custom exact token counter hook adds +5% + 64 headroom
    hook_bound = _common.estimate_prompt_tokens_upper_bound(
        dense_prompt, token_counter=lambda _p: 1000
    )
    assert hook_bound == 1050 + 64

    # 1. Refused BEFORE dispatch when conservative bound + max_output_tokens exceeds cap,
    #    even though legacy (len+3)//4 would have admitted it!
    #    Suppose prompt has 4000 CJK chars => 12000 UTF-8 bytes + 256 = 12256 tokens -> $0.03064 input
    #    + max_output_tokens=100 -> $0.001 output => $0.03164 total.
    #    Legacy len//4 would estimate ~1000 tokens -> $0.0025 + $0.001 = $0.0035 <= $0.01 cap!
    huge_cjk = "語" * 4000
    recorded = _install_fake_genai(
        monkeypatch,
        [(json.dumps({"answer": "never", "cited_ids": [], "abstained": False}), 12000, 50)],
    )
    store1 = _common.CheckpointStore(tmp_path / "ckpt_dense")
    client1 = _common.ReaderJudgeClient(
        {
            "cap_usd": 0.01,
            "reader_judge_model": "gemini-hydrogen",
            "dry_run": False,
            "answer_max_output_tokens": 100,
        },
        checkpoint_store=store1,
    )
    with pytest.raises(_common.BudgetExceededError):
        client1.answer("Q", [{"id": "d1", "body": huge_cjk}], item_id="q_dense")
    assert recorded == []

    # 2. Missing usage_metadata MUST reconcile at conservative reserved upper bound (never len//4)
    class _NoUsageModels:
        def generate_content(self, *, model: str, contents: str, config: Any = None) -> Any:
            return SimpleNamespace(
                text=json.dumps({"answer": "ok", "cited_ids": ["d1"], "abstained": False}),
                usage_metadata=None,
            )

    class _NoUsageClient:
        def __init__(self, *, api_key: str) -> None:
            self.models = _NoUsageModels()

    fake_genai = types.ModuleType("google.genai")
    fake_genai.Client = _NoUsageClient  # type: ignore[attr-defined]
    fake_google = types.ModuleType("google")
    fake_google.genai = fake_genai  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "google", fake_google)
    monkeypatch.setitem(sys.modules, "google.genai", fake_genai)
    monkeypatch.setenv("GEMINI_API_KEY", "fake")

    store2 = _common.CheckpointStore(tmp_path / "ckpt_nousage")
    client2 = _common.ReaderJudgeClient(
        {
            "cap_usd": 5.0,
            "reader_judge_model": "gemini-hydrogen",
            "dry_run": False,
            "answer_max_output_tokens": 200,
        },
        checkpoint_store=store2,
    )
    ans2 = client2.answer("Q", [{"id": "d1", "body": "日本語" * 20}], item_id="q_nu")
    assert ans2["completion_tokens"] == 200
    assert ans2["prompt_tokens"] >= 256 + len(("日本語" * 20).encode("utf-8"))

    # 3. Gemini thoughts_token_count MUST be billed conservatively at the output rate ($10/1M)
    class _ThoughtsModels:
        def generate_content(self, *, model: str, contents: str, config: Any = None) -> Any:
            return SimpleNamespace(
                text=json.dumps({"answer": "ok", "cited_ids": ["d1"], "abstained": False}),
                usage_metadata=SimpleNamespace(
                    prompt_token_count=1000,
                    candidates_token_count=100,
                    thoughts_token_count=900,
                    total_token_count=2000,
                ),
            )

    class _ThoughtsClient:
        def __init__(self, *, api_key: str) -> None:
            self.models = _ThoughtsModels()

    fake_genai_t = types.ModuleType("google.genai")
    fake_genai_t.Client = _ThoughtsClient  # type: ignore[attr-defined]
    fake_google_t = types.ModuleType("google")
    fake_google_t.genai = fake_genai_t  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "google", fake_google_t)
    monkeypatch.setitem(sys.modules, "google.genai", fake_genai_t)

    store3 = _common.CheckpointStore(tmp_path / "ckpt_thoughts")
    client3 = _common.ReaderJudgeClient(
        {"cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen", "dry_run": False},
        checkpoint_store=store3,
    )
    ans3 = client3.answer("Q", [{"id": "d1", "body": "alpha"}], item_id="q_th")
    expected_cost = (1000 / 1_000_000.0) * 2.50 + ((100 + 900) / 1_000_000.0) * 10.00
    assert ans3["cost_usd"] == pytest.approx(expected_cost)
    assert ans3["thoughts_tokens"] == 900
    assert store3.spend_totals()["thoughts_tokens"] == 900
    assert store3.totals()["cost_usd"] == pytest.approx(expected_cost)


def test_s20_ext_p1_03_ledger_owned_totals_no_double_count_and_dangling_reservation(
    tmp_path: Path,
) -> None:
    """CheckpointStore.totals() never double-counts ledger-owned runs; dangling reservations persist across resumes."""
    ckpt = tmp_path / "ckpt"
    store = _common.CheckpointStore(ckpt)
    auth = _common.SharedBudgetAuthority(
        cap_usd=1.0, model="gemini-hydrogen", dry_run=False, checkpoint_store=store
    )
    res1 = auth.reserve(stage="answer", prompt="hello", max_output_tokens=100, item_id="q1")
    auth.reconcile(res1, prompt_tokens=100, completion_tokens=50)
    # Record a completed item under a DIFFERENT item_id (or with stage-level op_id) — MUST NOT double-count!
    store.record("q1@r0", {"answer": "ok"}, cost_usd=0.99, prompt_tokens=99999, completion_tokens=99999, tool_calls=2)
    expected_cost = _common._compute_cost_usd(100, 50)
    assert store.totals()["cost_usd"] == pytest.approx(expected_cost)
    assert store.totals()["prompt_tokens"] == 100
    assert store.totals()["completion_tokens"] == 50
    assert store.totals()["tool_calls"] == 2

    # Interrupted call leaves dangling "reserved" entry -> stays charged on crash & repeated resumes!
    res2 = auth.reserve(stage="graphiti_llm", prompt="x" * 100, max_output_tokens=500, item_id="q2")
    dangling_usd = res2["reserved_usd"]
    assert dangling_usd > 0.005

    store_resume1 = _common.CheckpointStore(ckpt)
    store_resume2 = _common.CheckpointStore(ckpt)
    assert store_resume1.spend_totals()["dangling_reservations"] == 1
    assert store_resume1.totals()["cost_usd"] == pytest.approx(expected_cost + dangling_usd)
    assert store_resume2.totals()["cost_usd"] == pytest.approx(expected_cost + dangling_usd)


def test_s20_ext_p1_03_cross_os_ledger_lock_and_unbounded_model_fail_closed(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Ledger lock supports POSIX flock, Windows msvcrt.locking, and fails closed if neither exists."""
    lock_path = tmp_path / "spend.lock"
    with _common._acquire_ledger_lock(lock_path):
        assert lock_path.exists()

    # Mock Windows msvcrt fallback
    msvcrt_calls: list[tuple[int, int]] = []

    class _FakeMsvcrt:
        LK_LOCK = 1
        LK_UNLCK = 0

        @staticmethod
        def locking(fd: int, mode: int, nbytes: int) -> None:
            msvcrt_calls.append((mode, nbytes))

    monkeypatch.setattr(_common, "_FCNTL", None)
    monkeypatch.setattr(_common, "_MSVCRT", _FakeMsvcrt)
    with _common._acquire_ledger_lock(lock_path):
        pass
    assert msvcrt_calls == [(1, 1), (0, 1)]

    # Fail closed if neither locking mechanism exists
    monkeypatch.setattr(_common, "_MSVCRT", None)
    with pytest.raises(RuntimeError, match="unsupported OS"):
        with _common._acquire_ledger_lock(lock_path):
            pass

    # Unknown LLM or embedding model fails closed with UnboundedSpendingError
    with pytest.raises(_common.UnboundedSpendingError):
        _common.get_model_pricing("mystery-unpriced-model-99", kind="llm")
    with pytest.raises(_common.UnboundedSpendingError):
        _common.get_model_pricing("mystery-remote-embedder-99", kind="embed")


def test_s20_ext_p1_03_graphiti_per_query_retrieval_shared_authority_and_resume(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Graphiti retrieves inside per-query loop under SharedBudgetAuthority, persists internal spend, and blocks answer if cap exhausted."""
    from experiments.adapters import graphiti_track2

    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(json.dumps([{"id": "d1", "body": "Alice lives in Portland."}]), encoding="utf-8")
    queries.write_text(
        json.dumps([
            {"id": "q1", "text": "Where does Alice live?", "category": "factoid"},
            {"id": "q2", "text": "What city is Alice in?", "category": "factoid"},
        ]),
        encoding="utf-8",
    )
    gold.write_text(
        json.dumps({
            "q1": {"answer": "Portland", "evidence_ids": ["d1"]},
            "q2": {"answer": "Portland", "evidence_ids": ["d1"]},
        }),
        encoding="utf-8",
    )
    inputs = {"corpus": corpus, "queries": queries, "gold": gold}
    defn = {
        "case_id": "s20-graphiti-shared",
        "scoreboard": "answer",
        "product": {"name": "Graphiti", "version": "0.11.0"},
        "workload": {"name": "mini", "top_k": 3},
        "measurement": {"repetitions": 1, "seed": 1},
        "settings": {"embed_model": "gemini-embedding-001"},
    }

    search_calls: list[str] = []
    answer_calls: list[str] = []

    fake_redislite = types.ModuleType("redislite")
    fake_async_mod = types.ModuleType("redislite.async_falkordb_client")
    fake_async_mod.AsyncFalkorDB = lambda dbfilename: ("db", dbfilename)  # type: ignore[attr-defined]
    fake_graphiti = types.ModuleType("graphiti_core")
    fake_graphiti.__version__ = "0.11.0"  # type: ignore[attr-defined]

    class _FakeGraphiti:
        def __init__(self, graph_driver: Any, llm_client: Any, embedder: Any, cross_encoder: Any = None) -> None:
            self.llm_client = llm_client
            self.embedder = embedder
            self.cross_encoder = cross_encoder

        async def build_indices_and_constraints(self) -> None:
            pass

        async def add_episode(self, **kwargs: Any) -> None:
            await self.llm_client.generate_response(kwargs.get("episode_body", ""))
            await self.embedder.create(kwargs.get("episode_body", ""))

        async def search(self, query: str, **kwargs: Any) -> list[Any]:
            search_calls.append(query)
            await self.cross_encoder.generate_response(query)
            return [SimpleNamespace(uuid="d1", fact="Alice lives in Portland.")]

        async def close(self) -> None:
            pass

    class _FakeLLM:
        def __init__(self, p: int, c: int) -> None:
            self._p, self._c = p, c

        async def generate_response(self, *args: Any, **kwargs: Any) -> Any:
            return SimpleNamespace(
                usage_metadata=SimpleNamespace(prompt_token_count=self._p, candidates_token_count=self._c)
            )

    class _FakeEmbedder:
        async def create(self, text: Any) -> list[float]:
            return [0.1, 0.2]

    fake_graphiti.Graphiti = _FakeGraphiti  # type: ignore[attr-defined]
    fake_driver_mod = types.ModuleType("graphiti_core.driver.falkordb_driver")
    fake_driver_mod.FalkorDriver = lambda falkor_db: ("driver", falkor_db)  # type: ignore[attr-defined]
    fake_emb_mod = types.ModuleType("graphiti_core.embedder.gemini")
    fake_emb_mod.GeminiEmbedder = lambda config: _FakeEmbedder()  # type: ignore[attr-defined]
    fake_emb_mod.GeminiEmbedderConfig = lambda **kw: kw  # type: ignore[attr-defined]
    fake_llm_cfg_mod = types.ModuleType("graphiti_core.llm_client.config")
    fake_llm_cfg_mod.LLMConfig = lambda **kw: kw  # type: ignore[attr-defined]
    fake_llm_mod = types.ModuleType("graphiti_core.llm_client.gemini_client")
    fake_llm_mod.GeminiClient = lambda config: _FakeLLM(1000, 400)  # type: ignore[attr-defined]
    fake_rerank_mod = types.ModuleType("graphiti_core.cross_encoder.gemini_reranker_client")
    fake_rerank_mod.GeminiRerankerClient = lambda config: _FakeLLM(2000, 500)  # type: ignore[attr-defined]

    monkeypatch.setitem(sys.modules, "redislite", fake_redislite)
    monkeypatch.setitem(sys.modules, "redislite.async_falkordb_client", fake_async_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core", fake_graphiti)
    monkeypatch.setitem(sys.modules, "graphiti_core.driver.falkordb_driver", fake_driver_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.embedder.gemini", fake_emb_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.llm_client.config", fake_llm_cfg_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.llm_client.gemini_client", fake_llm_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.cross_encoder.gemini_reranker_client", fake_rerank_mod)

    # Install fake genai for ReaderJudgeClient so answer() uses the SAME SharedBudgetAuthority!
    recorded_genai = _install_fake_genai(
        monkeypatch,
        [
            (json.dumps({"answer": "Portland", "cited_ids": ["d1"], "abstained": False}), 200, 50),
            (json.dumps({"correct": True, "grounded": True, "attributed": True, "temporal_correct": True}), 200, 50),
        ],
    )
    orig_answer = _common.ReaderJudgeClient.answer

    def _spy_answer(self: Any, *args: Any, **kwargs: Any) -> Any:
        answer_calls.append(kwargs.get("item_id", ""))
        return orig_answer(self, *args, **kwargs)

    monkeypatch.setattr(_common.ReaderJudgeClient, "answer", _spy_answer)

    # Ingest costs: LLM (1000, 400) = $0.0065 + embed (~$0.00004).
    # Query 1 search rerank costs: (2000, 500) = $0.010. Total after q1 search ~= $0.01654.
    # Cap = $0.019 with answer_max_output_tokens=500 ($0.005 worst-case):
    # - Ingest allowed ($0.00654 <= $0.019)
    # - q1 search allowed ($0.01654 <= $0.019)
    # - q1 answer REFUSED BEFORE DISPATCH ($0.01654 + ~$0.0057 > $0.019)!
    # - q2 search MUST NEVER RUN because retrieval is inside the per-query loop!
    ckpt_dir = tmp_path / "ckpt"
    art = tmp_path / "art"
    art.mkdir()
    res = graphiti_track2.run(
        defn,
        inputs,
        art,
        context={
            "checkpoint_root": str(ckpt_dir),
            "budget": {
                "dry_run": False,
                "cap_usd": 0.019,
                "reader_judge_model": "gemini-hydrogen",
                "answer_max_output_tokens": 500,
                "judge_max_output_tokens": 500,
                "internal_max_output_tokens": 500,
            },
        },
    )
    assert res["status"] == "blocked"
    assert res["reason"] == "budget_exceeded"
    assert len(search_calls) == 1, "q2 retrieval must NOT run upfront before q1 answer/judge!"
    assert recorded_genai == [], "answer() must be refused BEFORE provider dispatch using shared internal spend!"
    summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    store_check = _common.CheckpointStore(ckpt_dir)
    assert summary["cost_usd"] == pytest.approx(store_check.totals()["cost_usd"])
    assert summary["cost_usd"] > 0.015


def test_s20_ext_p1_03_mem0_shared_authority_and_remote_embedder_metering(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Mem0 meters LLM + non-local embedder into SharedBudgetAuthority and blocks answer() when cap exhausted."""
    from experiments.adapters import mem0_track2

    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(json.dumps([{"id": "d1", "body": "Alice lives in Portland."}]), encoding="utf-8")
    queries.write_text(json.dumps([{"id": "q1", "text": "Where does Alice live?"}]), encoding="utf-8")
    gold.write_text(json.dumps({"q1": {"answer": "Portland", "evidence_ids": ["d1"]}}), encoding="utf-8")
    inputs = {"corpus": corpus, "queries": queries, "gold": gold}
    defn = {
        "case_id": "s20-mem0-shared",
        "scoreboard": "answer",
        "product": {"name": "Mem0", "version": "0.1.99"},
        "workload": {"name": "mini", "top_k": 3},
        "measurement": {"repetitions": 1, "seed": 1},
        "settings": {"mem0_embed_provider": "gemini", "embed_model": "gemini-embedding-001"},
    }

    fake_mem0 = types.ModuleType("mem0")
    fake_mem0.__version__ = "0.1.99"  # type: ignore[attr-defined]

    class _FakeMem0LLM:
        def generate_response(self, *args: Any, **kwargs: Any) -> Any:
            return SimpleNamespace(
                usage_metadata=SimpleNamespace(prompt_token_count=2000, candidates_token_count=700)
            )

    class _FakeMem0Embedder:
        def embed(self, text: str, *args: Any, **kwargs: Any) -> list[float]:
            return [0.1, 0.2]

    class _FakeMemory:
        def __init__(self) -> None:
            self.llm = _FakeMem0LLM()
            self.embedder = _FakeMem0Embedder()

        @classmethod
        def from_config(cls, cfg: dict[str, Any]) -> "_FakeMemory":
            return cls()

        def add(self, text: str, **kwargs: Any) -> dict[str, Any]:
            self.llm.generate_response(text)
            self.embedder.embed(text)
            return {}

        def search(self, query: str, **kwargs: Any) -> dict[str, Any]:
            self.embedder.embed(query)
            return {"results": [{"id": "d1", "memory": "Alice lives in Portland.", "metadata": {"doc_id": "d1"}}]}

    fake_mem0.Memory = _FakeMemory  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "mem0", fake_mem0)
    recorded_genai = _install_fake_genai(
        monkeypatch,
        [(json.dumps({"answer": "Portland", "cited_ids": ["d1"], "abstained": False}), 100, 50)],
    )

    # Ingest LLM costs (2000, 700) = $0.005 + $0.007 = $0.012. Cap = $0.015, answer_max_output_tokens=500 ($0.005).
    # Remaining after ingest+search ~= $0.003 -> answer() refused BEFORE dispatch!
    ckpt_dir = tmp_path / "ckpt_mem0"
    art = tmp_path / "art_mem0"
    art.mkdir()
    res = mem0_track2.run(
        defn,
        inputs,
        art,
        context={
            "checkpoint_root": str(ckpt_dir),
            "budget": {
                "dry_run": False,
                "cap_usd": 0.015,
                "reader_judge_model": "gemini-hydrogen",
                "answer_max_output_tokens": 500,
                "internal_max_output_tokens": 700,
            },
        },
    )
    assert res["status"] == "blocked"
    assert res["reason"] == "budget_exceeded"
    assert recorded_genai == []
    store_check = _common.CheckpointStore(ckpt_dir)
    assert store_check.spend_totals(stages={"mem0_embed"})["calls"] >= 2
    assert store_check.spend_totals(stages={"mem0_llm"})["calls"] == 1
    summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    assert summary["cost_usd"] == pytest.approx(store_check.totals()["cost_usd"])


def test_s20_ext_p1_03_hipporag2_dry_run_mismatch_embedder_allowlist_and_timeout(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """HippoRAG2 refuses client.dry_run=True + hipporag_dry_run=False, blocks unknown embedders, and handles timeout."""
    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(json.dumps({"nodes": [{"id": "n1", "body": "alpha", "scope": "s1"}], "edges": []}), encoding="utf-8")
    queries.write_text(json.dumps([{"id": "q1", "text": "alpha", "scope": "s1"}]), encoding="utf-8")
    gold.write_text(json.dumps({"q1": {"evidence_ids": ["n1"]}}), encoding="utf-8")
    inputs = {"corpus": corpus, "queries": queries, "gold": gold}

    monkeypatch.setenv("FATHOMDB_HIPPORAG_PYTHON", sys.executable)

    # 1. Dry-run mismatch MUST fail closed with ValueError("dry_run_budget_violation: ...")
    art_bad = tmp_path / "art_mismatch"
    art_bad.mkdir()
    with pytest.raises(ValueError, match="dry_run_budget_violation"):
        hipporag2_track3.run(
            {
                "case_id": "s20-hippo-mismatch",
                "scoreboard": "retrieval",
                "settings": {"hipporag_dry_run": False},
                "workload": {"top_k": 5},
                "measurement": {"seed": 1},
                "target_hardware": {"cpu": "t", "cores": 1, "ram_gib": 1, "storage": "ssd", "gpu": "none"},
            },
            inputs,
            art_bad,
            context={"budget": {"dry_run": True, "cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen"}},
        )

    # 2. Live bridge with non-allowlisted embed_model fails closed with unbounded_provider_spend BEFORE hippo.index()
    import subprocess as _sp

    proc_unb = _sp.run(
        [sys.executable, "-c", hipporag2_track3._BRIDGE_SCRIPT],
        input=json.dumps(
            {
                "nodes": [{"id": "n1", "body": "alpha", "scope": "s1"}],
                "edges": [],
                "queries": [{"id": "q1", "text": "alpha", "scope": "s1"}],
                "dry_run": False,
                "client_dry_run": False,
                "embed_model": "text-embedding-3-large-unmetered",
                "top_k": 5,
                "save_dir": str(tmp_path / "hippo_unb"),
                "cap_usd": 5.0,
                "spent_usd": 0.0,
            }
        ),
        text=True,
        capture_output=True,
        check=True,
    )
    out_unb = json.loads(proc_unb.stdout.splitlines()[-1])
    assert out_unb["blocked"] is True
    assert out_unb["blocked_reason"] == "unbounded_provider_spend"

    # 3. Subprocess timeout reloads spend ledger and returns blocked summary with dangling reservation intact
    ckpt_to = tmp_path / "ckpt_to"
    art_to = tmp_path / "art_to"
    art_to.mkdir()
    orig_sp_run = hipporag2_track3.subprocess.run

    def _fake_timeout_run(*args: Any, **kwargs: Any) -> Any:
        assert "timeout" in kwargs and kwargs["timeout"] is not None
        # Simulate worker writing a Phase 1 dangling reservation before hanging
        st = _common.CheckpointStore(ckpt_to)
        st.reserve_spend(
            op_id="worker-op-1",
            stage="hipporag2_llm",
            item_id=None,
            reserved_usd=0.05,
            max_prompt_tokens=1000,
            max_output_tokens=1000,
            model="gemini-4-hydrogen",
            cap_usd=5.0,
            dry_run=False,
        )
        raise _sp.TimeoutExpired(cmd="hipporag", timeout=1)

    monkeypatch.setattr(hipporag2_track3.subprocess, "run", _fake_timeout_run)
    res_to = hipporag2_track3.run(
        {
            "case_id": "s20-hippo-timeout",
            "scoreboard": "retrieval",
            "settings": {"hipporag_dry_run": False, "bridge_timeout_s": 5},
            "workload": {"top_k": 5},
            "measurement": {"seed": 1},
            "target_hardware": {"cpu": "t", "cores": 1, "ram_gib": 1, "storage": "ssd", "gpu": "none"},
        },
        inputs,
        art_to,
        context={
            "checkpoint_root": str(ckpt_to),
            "budget": {"dry_run": False, "cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen"},
        },
    )
    monkeypatch.setattr(hipporag2_track3.subprocess, "run", orig_sp_run)
    assert res_to["status"] == "blocked"
    assert res_to["reason"] == "bridge_timed_out"
    summary_to = json.loads((art_to / "summary.json").read_text(encoding="utf-8"))
    assert summary_to["cost_usd"] == pytest.approx(0.05)


def test_s20_ext_p1_03_all_nine_adapters_handle_budget_and_unbounded_errors() -> None:
    """All 9 benchmark adapters handle BudgetExceededError and UnboundedSpendingError cleanly."""
    adapters_dir = REPO_ROOT / "experiments" / "adapters"
    for fname in (
        "fathomdb_track2.py",
        "naive_rag_track2.py",
        "mem0_track2.py",
        "graphiti_track2.py",
        "fathomdb_track3.py",
        "surrealdb_track3.py",
        "hipporag2_track3.py",
        "kuzu_track3.py",
        "sqlite_fts5.py",
    ):
        src = (adapters_dir / fname).read_text(encoding="utf-8")
        assert "BudgetExceededError" in src, f"{fname} missing BudgetExceededError handler"
        assert "UnboundedSpendingError" in src, f"{fname} missing UnboundedSpendingError handler"


# ---------------------------------------------------------------------------
# Slice 20 Wave 20B-2: FOLLOWUP-02 — Effective vs requested cache_state receipts
# ---------------------------------------------------------------------------


def test_s20_followup_02_derive_effective_sampling_all_six_regimes_and_scoreboard_roundtrip(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Verify all 6 sampling regimes, contradictory plan rejection, and sdk_scoreboard._projection round-trip."""
    from experiments import _lib, sdk_scoreboard

    open_default_case = {
        "id": "open-default-embedder",
        "family": "latency_capacity",
        "operation_id": "engine.open",
        "operation_version": 1,
        "required": True,
        "setup": "canonical-v2",
        "boundary": "sdk_call_to_materialized_result",
        "arguments": {"query_set": "all", "use_default_embedder": True},
    }
    search_case = {
        "id": "search-case",
        "family": "latency_capacity",
        "operation_id": "engine.search_text_only",
        "operation_version": 1,
        "required": True,
        "setup": "canonical-v2",
        "boundary": "sdk_call_to_materialized_result",
        "arguments": {"query_set": "all", "limit": 10},
    }
    open_no_emb_case = {
        **open_default_case,
        "id": "open-no-emb",
        "arguments": {"query_set": "all", "use_default_embedder": False},
    }
    base_sampling = {
        "warmup_per_query": 0,
        "repetitions": 1,
        "seed": 7,
        "cache_state": "cold",
        "concurrency": 1,
        "order": "balanced",
    }

    # 1. engine.open + use_default_embedder=True with requested warm sampling -> coerced to process_cold_open
    eff_1 = sdk_benchmark._derive_effective_sampling(
        {**base_sampling, "cache_state": "steady_after_declared_warmup", "warmup_per_query": 3},
        open_default_case,
        is_cold_open=True,
        per_query_open=True,
        effective_warmup_per_query=0,
    )
    assert eff_1["cache_state"] == "process_cold_open"
    assert eff_1["warmup_per_query"] == 0
    assert eff_1["per_query_open"] is True
    assert eff_1["isolation_mode"] == "fresh_subprocess_per_query"
    assert eff_1["cache_scope"] == "process_init_only"
    assert eff_1["os_page_cache_dropped"] is False

    # 2. Explicit cold-open sampling -> process_cold_open with process_init_only (never claiming OS page cache cold)
    eff_2 = sdk_benchmark._derive_effective_sampling(
        {**base_sampling, "cache_state": "cold", "warmup_per_query": 0},
        open_no_emb_case,
        is_cold_open=True,
        per_query_open=True,
        effective_warmup_per_query=0,
    )
    assert eff_2["cache_state"] == "process_cold_open"
    assert eff_2["cache_scope"] == "process_init_only"
    assert eff_2["os_page_cache_dropped"] is False

    # 3. first_pass_after_populated_reopen on non-cold-open op
    eff_3 = sdk_benchmark._derive_effective_sampling(
        {**base_sampling, "cache_state": "first_pass_after_populated_reopen", "warmup_per_query": 0},
        search_case,
        is_cold_open=False,
        per_query_open=False,
        effective_warmup_per_query=0,
    )
    assert eff_3["cache_state"] == "first_pass_after_populated_reopen"
    assert eff_3["cache_scope"] == "reopened_populated_db"
    assert eff_3["os_page_cache_dropped"] is False

    # 4. Genuine steady_after_declared_warmup with warmups > 0
    eff_4 = sdk_benchmark._derive_effective_sampling(
        {**base_sampling, "cache_state": "steady_after_declared_warmup", "warmup_per_query": 3},
        search_case,
        is_cold_open=False,
        per_query_open=False,
        effective_warmup_per_query=3,
    )
    assert eff_4["cache_state"] == "steady_after_declared_warmup"
    assert eff_4["warmup_per_query"] == 3
    assert eff_4["cache_scope"] == "declared_warmup"

    # 5. Zero-warmup configuration with requested steady_after_declared_warmup -> zero_warmup_shared_process / zero_warmup_per_query_open
    eff_5_shared = sdk_benchmark._derive_effective_sampling(
        {**base_sampling, "cache_state": "steady_after_declared_warmup", "warmup_per_query": 0},
        search_case,
        is_cold_open=False,
        per_query_open=False,
        effective_warmup_per_query=0,
    )
    assert eff_5_shared["cache_state"] == "zero_warmup_shared_process"
    assert eff_5_shared["cache_scope"] == "no_warmup"

    eff_5_per_query = sdk_benchmark._derive_effective_sampling(
        {**base_sampling, "cache_state": "steady_after_declared_warmup", "warmup_per_query": 0},
        open_no_emb_case,
        is_cold_open=False,
        per_query_open=True,
        effective_warmup_per_query=0,
    )
    assert eff_5_per_query["cache_state"] == "zero_warmup_per_query_open"
    assert eff_5_per_query["cache_scope"] == "no_warmup"

    # 6. Contradictory plan: engine.open + use_default_embedder=True + steady_after_declared_warmup + warmup>0 rejected by load_plan
    fixture_path = tmp_path / "fixture.json"
    fixture_path.write_text(json.dumps({"schema_version": sdk_benchmark.FIXTURE_SCHEMA_V2}), encoding="utf-8")
    arm_path = tmp_path / "arm.json"
    arm_path.write_text("{}", encoding="utf-8")
    bad_plan = {
        "schema_version": sdk_benchmark.PLAN_SCHEMA_V2,
        "program_track": None,
        "suite_id": "s20-bad-plan",
        "fixtures": {"manifest": {"path": str(fixture_path), "sha256": _sha_bytes(fixture_path.read_bytes())}},
        "arms": [{"sdk": "python", "artifact": {"path": str(arm_path), "sha256": _sha_bytes(arm_path.read_bytes())}}],
        "cases": [
            {
                **open_default_case,
                "arguments": {"use_default_embedder": True, "view": {"valid_as_of": 0}},
            }
        ],
        "sampling": {**base_sampling, "cache_state": "steady_after_declared_warmup", "warmup_per_query": 3},
        "output": {"result_schema": sdk_benchmark.RESULT_SCHEMA, "metrics": ["p50_ms"]},
    }
    bad_plan_path = tmp_path / "bad_plan.json"
    bad_plan_path.write_text(json.dumps(bad_plan), encoding="utf-8")
    with pytest.raises(ValueError, match="warmup|cold"):
        sdk_benchmark.load_plan(bad_plan_path)

    # 7. Full _cell() -> execution-config.json -> sdk_scoreboard._projection() round-trip hash equality!
    native_path = tmp_path / "libfake.so"
    native_path.write_bytes(b"fake-native")
    driver_path = tmp_path / "fake_driver.py"
    driver_path.write_text("# fake\n", encoding="utf-8")
    bootstrap_path = tmp_path / "fake_cli"
    bootstrap_path.write_text("#!/bin/sh\n", encoding="utf-8")
    arm = {
        "schema_version": "sdk.arm.v1",
        "sdk": "python",
        "sdk_version": "0.8.39",
        "engine_revision": "rev-s20",
        "dependency_closure_sha256": "c" * 64,
        "wrapper_sha256": "d" * 64,
        "features": [],
        "device": "cpu",
        "runtime": {"name": "python", "version": "3.12"},
        "driver": {"path": str(driver_path), "sha256": _sha_bytes(driver_path.read_bytes())},
        "native": {"path": str(native_path), "sha256": _sha_bytes(native_path.read_bytes())},
        "bootstrap_cli": {"path": str(bootstrap_path), "sha256": _sha_bytes(bootstrap_path.read_bytes())},
    }
    arm_path.write_text(json.dumps(arm), encoding="utf-8")
    arm_binding = {"path": str(arm_path), "sha256": _sha_bytes(arm_path.read_bytes())}
    fixture = {
        "schema_version": sdk_benchmark.FIXTURE_SCHEMA_V2,
        "oracle_mode": "receipt",
        "corpus": [{"id": "d1", "body": "alpha"}],
        "queries": [{"id": "q1", "text": "open"}],
        "gold": {"q1": {"ids": [], "receipt": {"opened": True}}},
    }
    fixture_path.write_text(json.dumps(fixture), encoding="utf-8")
    plan = {
        "schema_version": sdk_benchmark.PLAN_SCHEMA_V2,
        "program_track": None,
        "suite_id": "s20-roundtrip",
        "fixtures": {"manifest": {"path": str(fixture_path), "sha256": _sha_bytes(fixture_path.read_bytes())}},
        "arms": [{"sdk": "python", "artifact": arm_binding}],
        "cases": [open_default_case],
        "sampling": {**base_sampling, "cache_state": "steady_after_declared_warmup", "warmup_per_query": 3},
        "output": {"result_schema": sdk_benchmark.RESULT_SCHEMA, "metrics": ["p50_ms"]},
    }
    db_path = tmp_path / "seed.sqlite"
    db_path.write_bytes(b"sqlite")
    monkeypatch.setattr(
        sdk_benchmark,
        "_prepare_repetition",
        lambda *a, **k: (db_path, {"query_database_paths": {"q1": str(db_path)}}),
    )
    monkeypatch.setattr(
        sdk_benchmark,
        "_invoke_driver",
        lambda a, req, root, timeout_s: (
            {"status": "complete", "operations": [{"operation_id": "engine.open", "operation_version": 1}]}
            if req["mode"] == "capabilities"
            else {
                "status": "complete",
                "operation_id": "engine.open",
                "operation_version": 1,
                "identity": {"native_sha256": arm["native"]["sha256"], "sdk_version": arm["sdk_version"]},
                "effective_options": {"use_default_embedder": True},
                "resources": {"driver_peak_rss_bytes": 1024},
                "samples": [{"query_id": "q1", "elapsed_ns": 500_000, "ids": [], "receipt": {"opened": True}}],
            }
        ),
    )
    monkeypatch.setattr(sdk_benchmark, "_verify_pinned", lambda *a, **k: None)

    out_dir = tmp_path / "out_rt"
    out_dir.mkdir()
    receipts_dir = tmp_path / "receipts_rt"
    receipts_dir.mkdir()
    plan_sha = "f" * 64
    res = sdk_benchmark._cell(
        plan=plan,
        plan_sha=plan_sha,
        case=open_default_case,
        arm_binding={"artifact": arm_binding},
        arm=arm,
        fixture=fixture,
        output=out_dir,
        receipts_root=receipts_dir,
        suite_attempt_id="attempt-s20",
        ts=datetime(2026, 12, 23, tzinfo=UTC),
    )
    assert res["status"] == "complete"
    exec_cfg = json.loads((out_dir / "open-default-embedder-python/execution-config.json").read_text(encoding="utf-8"))
    exec_witness = json.loads((out_dir / "open-default-embedder-python/execution.json").read_text(encoding="utf-8"))
    result_json = json.loads((out_dir / "open-default-embedder-python/result.json").read_text(encoding="utf-8"))

    assert exec_cfg["sampling"]["cache_state"] == "process_cold_open"
    assert exec_cfg["sampling"]["warmup_per_query"] == 0
    assert exec_cfg["sampling"]["os_page_cache_dropped"] is False
    assert exec_cfg["requested_sampling"] == plan["sampling"]
    assert result_json["sampling"] == exec_cfg["sampling"]
    assert result_json["requested_sampling"] == plan["sampling"]

    projected = sdk_scoreboard._projection(exec_cfg, plan_sha)
    assert projected["requested_sampling"] == plan["sampling"]
    assert _lib.config_sha256(projected) == exec_witness["receipt_config_sha256"]


# ---------------------------------------------------------------------------
# Slice 20 Wave 20B-3: FOLLOWUP-03 — Cross-adapter raw scope observation
# ---------------------------------------------------------------------------


def test_s20_followup_03_scope_observation_helper_and_closed_result_schema() -> None:
    """summarize_scope_observation handles valid/foreign/unknown, unavailable (never 0), and aggregation."""
    node_by_id = {
        "n_ok": {"id": "n_ok", "body": "ok", "scope": "tenant-a"},
        "n_foreign": {"id": "n_foreign", "body": "secret", "scope": "tenant-b"},
    }
    obs = _common.summarize_scope_observation(
        mode="adapter_post_filtered",
        raw_candidate_ids=["n_ok", "n_foreign", "n_unknown"],
        final_candidate_ids=["n_ok"],
        node_by_id=node_by_id,
        allowed_scope="tenant-a",
        post_filter_dropped_foreign_count=1,
        unmappable_passage_count=2,
        ambiguous_body_matches=1,
        missing_scope_defaulted_count=0,
    )
    assert obs["mode"] == "adapter_post_filtered"
    assert obs["raw_candidate_count"] == 3
    assert obs["final_candidate_count"] == 1
    assert obs["raw_scope_violations"] == 2
    assert obs["post_filter_dropped_foreign_count"] == 1
    assert obs["unknown_candidate_count"] == 1
    assert obs["unmappable_passage_count"] == 2
    assert obs["ambiguous_body_matches"] == 1
    assert obs["missing_scope_defaulted_count"] == 0
    assert obs["scope_observation_complete"] is True

    unavail = _common.summarize_scope_observation(
        mode="unavailable",
        raw_candidate_ids=None,
        final_candidate_ids=["n_ok"],
        node_by_id=node_by_id,
        allowed_scope="tenant-a",
    )
    assert unavail["mode"] == "unavailable"
    assert unavail["raw_scope_violations"] is None
    assert unavail["raw_candidate_count"] is None
    assert unavail["final_candidate_count"] == 1
    assert unavail["scope_observation_complete"] is False

    agg = _common.aggregate_scope_observations([obs, unavail], default_mode="adapter_post_filtered")
    assert agg["scope_observation_complete"] is False
    assert agg["raw_scope_violations_total"] is None


def test_s20_followup_03_fathomdb_kuzu_surrealdb_hipporag2_actual_paths(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Exercise actual candidate-processing paths across all 4 Track 3 adapters including unavailable fail-closed."""
    from experiments import competitive_run

    _ensure_fathomdb_importable(monkeypatch)
    fathomdb_track3 = importlib.import_module("experiments.adapters.fathomdb_track3")

    base_nodes = [
        {"id": "n1", "body": "shared passage", "scope": "tenant-a"},
        {"id": "n2", "body": "shared passage", "scope": "tenant-b"},
        {"id": "n3", "body": "unique ok", "scope": "tenant-a"},
    ]
    base_edges = [{"from": "n1", "to": "n2", "kind": "relates"}, {"from": "n1", "to": "n3", "kind": "relates"}]
    base_queries = [{"id": "q1", "text": "shared", "seed_ids": ["n1"], "hops": 1, "scope": "tenant-a"}]
    base_gold = {"q1": {"evidence_ids": ["n1", "n3"], "abstain": False}}

    corpus = tmp_path / "corpus.json"
    edges = tmp_path / "edges.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(json.dumps(base_nodes), encoding="utf-8")
    edges.write_text(json.dumps(base_edges), encoding="utf-8")
    queries.write_text(json.dumps(base_queries), encoding="utf-8")
    gold.write_text(json.dumps(base_gold), encoding="utf-8")
    inputs = {"corpus": corpus, "edges": edges, "queries": queries, "gold": gold}
    hw = {"cpu": "t", "cores": 1, "ram_gib": 1, "storage": "ssd", "gpu": "none"}

    # 1. FathomDB Track 3 native path captures PRE-DEDUP raw IDs (2 duplicate foreign IDs counted as 2)
    class _NativeStubEngine:
        _native = True

        def configure_projections(self, specs: Any) -> None:
            return None

        def write(self, rows: Any) -> None:
            return None

        def drain(self, timeout_s: float = 30.0) -> None:
            return None

        def close(self) -> None:
            return None

    def _fake_prepare(root: Path, **kwargs: Any) -> Any:
        db = Path(root) / "fathomdb.sqlite"
        db.write_bytes(b"")
        doc = Path(root) / "doctor.json"
        doc.write_text("{}\n", encoding="utf-8")
        return SimpleNamespace(database_path=db, doctor_path=doc)

    monkeypatch.setattr(fathomdb_track3, "prepare_test_database", _fake_prepare)
    monkeypatch.setattr(fathomdb_track3.Engine, "open", staticmethod(lambda *a, **k: _NativeStubEngine()), raising=False)
    monkeypatch.setattr(
        fathomdb_track3.fathomdb.graph,
        "expand",
        lambda engine, req: SimpleNamespace(
            seeds=[SimpleNamespace(logical_id="n1"), SimpleNamespace(logical_id="n2")],
            targets=[SimpleNamespace(logical_id="n2"), SimpleNamespace(logical_id="n3")],
            work_units=4,
        ),
        raising=False,
    )
    art_fdb = tmp_path / "art_fdb"
    art_fdb.mkdir()
    res_fdb = fathomdb_track3.run(
        {
            "case_id": "s20-fdb-scope",
            "scoreboard": "retrieval",
            "settings": {},
            "workload": {"top_k": 10},
            "measurement": {"seed": 1},
            "target_hardware": hw,
        },
        inputs,
        art_fdb,
    )
    assert res_fdb["status"] == "complete"
    # Pre-dedup raw sequence is ["n1", "n2", "n2", "n3"] -> 2 foreign occurrences of n2!
    assert res_fdb["metrics"]["scope_isolation_violations"] == pytest.approx(2.0)
    fdb_summary = json.loads((art_fdb / "summary.json").read_text(encoding="utf-8"))
    assert fdb_summary["scope_observation"]["mode"] == "native_scope_constrained"
    assert fdb_summary["scope_observation"]["raw_candidate_count"] == 4
    assert fdb_summary["scope_observation"]["final_candidate_count"] == 3
    assert fdb_summary["scope_observation"]["scope_observation_complete"] is True

    # 2. Kuzu Track 3 actual traversal path records foreign neighbor dropped by Python post-filter
    class _FakeKuzuRes:
        def __init__(self, rows: list[list[Any]]) -> None:
            self._rows = list(rows)

        def has_next(self) -> bool:
            return bool(self._rows)

        def get_next(self) -> list[Any]:
            return self._rows.pop(0)

    class _FakeKuzuConn:
        def __init__(self, db: Any) -> None:
            self.db = db

        def execute(self, cypher: str, params: dict[str, Any] | None = None) -> _FakeKuzuRes:
            if "RETURN b.id" in cypher:
                return _FakeKuzuRes([
                    ["n2", "tenant-b", "{}", "relates", "{}"],
                    ["n3", "tenant-a", "{}", "relates", "{}"],
                ])
            return _FakeKuzuRes([])

        def close(self) -> None:
            return None

    class _FakeKuzuDB:
        def __init__(self, path: str) -> None:
            Path(path).write_bytes(b"kuzu")

        def close(self) -> None:
            return None

    fake_kuzu = types.ModuleType("kuzu")
    fake_kuzu.__version__ = "0.11.3"  # type: ignore[attr-defined]
    fake_kuzu.Database = _FakeKuzuDB  # type: ignore[attr-defined]
    fake_kuzu.Connection = _FakeKuzuConn  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "kuzu", fake_kuzu)

    art_kuzu = tmp_path / "art_kuzu"
    art_kuzu.mkdir()
    res_kuzu = kuzu_track3.run(
        {
            "case_id": "s20-kuzu-scope",
            "scoreboard": "retrieval",
            "settings": {},
            "workload": {"top_k": 10},
            "measurement": {"seed": 1},
            "target_hardware": hw,
        },
        inputs,
        art_kuzu,
    )
    assert res_kuzu["status"] == "complete"
    assert res_kuzu["metrics"]["scope_isolation_violations"] == pytest.approx(1.0)
    kuzu_summary = json.loads((art_kuzu / "summary.json").read_text(encoding="utf-8"))
    assert kuzu_summary["scope_observation"]["mode"] == "adapter_post_filtered"
    assert kuzu_summary["scope_observation"]["post_filter_dropped_foreign_count"] == 1
    assert kuzu_summary["scope_observation"]["raw_candidate_count"] == 3
    assert kuzu_summary["scope_observation"]["final_candidate_count"] == 2

    # 3. HippoRAG2 live bridge detects unmappable passage + duplicate body across scopes + foreign drop
    fake_pkg = tmp_path / "fake_hippo_scope"
    fake_pkg.mkdir()
    (fake_pkg / "hipporag.py").write_text(
        "import types\n"
        "class HippoRAG:\n"
        "    def __init__(self, save_dir, **kwargs):\n"
        "        self.llm_model = types.SimpleNamespace(\n"
        "            llm_config=types.SimpleNamespace(generate_params={}),\n"
        "            openai_client=types.SimpleNamespace(\n"
        "                chat=types.SimpleNamespace(\n"
        "                    completions=types.SimpleNamespace(create=lambda *a, **k: types.SimpleNamespace(usage=types.SimpleNamespace(prompt_tokens=10, completion_tokens=5)))\n"
        "                )\n"
        "            ),\n"
        "        )\n"
        "    def index(self, docs):\n"
        "        pass\n"
        "    def retrieve(self, queries, num_to_retrieve=10):\n"
        "        return [types.SimpleNamespace(docs=['shared passage', 'unmappable hallucinated text', 'unique ok'])]\n",
        encoding="utf-8",
    )
    import subprocess as _sp

    env = {**sys.modules["os"].environ, "PYTHONPATH": str(fake_pkg), "GEMINI_API_KEY": "fake"}
    proc_h = _sp.run(
        [sys.executable, "-c", hipporag2_track3._BRIDGE_SCRIPT],
        input=json.dumps(
            {
                "nodes": base_nodes,
                "edges": base_edges,
                "queries": base_queries,
                "dry_run": False,
                "client_dry_run": False,
                "top_k": 5,
                "save_dir": str(tmp_path / "hippo_scope_idx"),
                "cap_usd": 5.0,
                "spent_usd": 0.0,
            }
        ),
        text=True,
        capture_output=True,
        check=True,
        env=env,
    )
    h_out = json.loads(proc_h.stdout.splitlines()[-1])
    h_item = h_out["results"][0]
    assert h_item["retrieved_ids"] == ["n1", "n3"]
    assert h_item["raw_candidate_ids"] == ["n1", "n2", "n3"]
    assert h_item["post_filter_dropped_foreign_count"] == 1
    assert h_item["unmappable_passage_count"] == 1
    assert h_item["ambiguous_body_matches"] == 1

    # 4. SurrealDB Track 3 with older driver omitting raw_candidate_ids MUST fail closed
    #    (status="blocked", reason="scope_observation_unavailable", summary raw_scope_violations_total=None, never 0!)
    fake_driver = tmp_path / "fake-surrealdb-driver"
    fake_driver.write_text("#!/bin/sh\n", encoding="utf-8")
    monkeypatch.setattr(surrealdb_track3, "resolve_driver_binary", lambda: fake_driver)

    class _FakeProc:
        def __init__(self) -> None:
            self.stdin = SimpleNamespace(write=lambda s: None, flush=lambda: None, close=lambda: None)
            self.stdout = SimpleNamespace(readline=lambda: "")
            self.stderr = SimpleNamespace(read=lambda: "")

        def wait(self, timeout: int = 10) -> int:
            return 0

    monkeypatch.setattr(surrealdb_track3.subprocess, "Popen", lambda *a, **k: _FakeProc())
    driver_replies = [
        {"ok": True, "result": "3.3.0"},
        {"ok": True, "ns": 1_000_000},
        # Legacy driver omits raw_candidate_ids!
        {"ok": True, "ns": 1_000_000, "result": {"nodes": [{"logical_id": "n1"}], "peak_rss_mib": 10.0}},
        {"ok": True, "result": {"peak_rss_mib": 10.0}},
    ]
    monkeypatch.setattr(surrealdb_track3, "_send_driver", lambda proc, req: driver_replies.pop(0))

    art_sur_unavail = tmp_path / "art_sur_unavail"
    art_sur_unavail.mkdir()
    defn_sur = {
        "schema_version": competitive_run.CONFIG_SCHEMA,
        "case_id": "s20-sur-unavail",
        "scoreboard": "retrieval",
        "settings": {"kv_backend": "rocksdb"},
        "workload": {
            "name": "test",
            "corpus_sha256": "a" * 64,
            "queries_sha256": "b" * 64,
            "items": 3,
            "queries": 1,
            "search_mode": "graph",
            "top_k": 10,
            "filter": "scope",
        },
        "measurement": {
            "boundary": "adapter",
            "cache_state": "cold",
            "concurrency": 1,
            "repetitions": 1,
            "seed": 1,
        },
        "target_hardware": hw,
        "product": {"name": "SurrealDB", "version": "3.3.0", "deployment": "embedded"},
        "evidence": {"kind": "local", "reference_url": None},
    }
    res_sur_unavail = surrealdb_track3.run(defn_sur, inputs, art_sur_unavail)
    assert res_sur_unavail["status"] == "blocked"
    assert res_sur_unavail["reason"] == "scope_observation_unavailable"
    assert res_sur_unavail["metrics"] == {}
    validated_blocked = competitive_run.validate_result(defn_sur, res_sur_unavail)
    assert validated_blocked["status"] == "blocked"
    sur_sum = json.loads((art_sur_unavail / "summary.json").read_text(encoding="utf-8"))
    assert sur_sum["scope_observation"]["scope_observation_complete"] is False
    assert sur_sum["scope_observation"]["raw_scope_violations_total"] is None


# ---------------------------------------------------------------------------
# Slice 20 Wave 20B-4: FOLLOWUP-01 — Judge methodology receipts & doc qualification
# ---------------------------------------------------------------------------


def test_s20_followup_01_judge_methodology_tags_and_uniform_evidence_item_count(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Judge emits distinct v2_live / v2_dry_run / legacy_v1 tags and uniform evidence_item_count across all branches."""
    dry_client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    )
    ev = [
        {"id": "d1", "body": "Alice relocated to Portland in June 2025."},
        {"id": "d2", "body": "Bob lives in Seattle."},
    ]
    gold = {"answer": "Portland", "abstain": False}

    # 1. Dry-run v2 with supporting citation vs unrelated citation vs missing citation vs unknown citation
    ok = dry_client.judge(
        "Where did Alice relocate?",
        "Alice relocated to Portland in June",
        gold,
        item_id="q1",
        evidence=ev,
        cited_ids=["d1"],
    )
    assert ok["judge_methodology"] == "evidence_and_citations_v2_dry_run"
    assert ok["evidence_supplied"] is True
    assert ok["cited_ids_supplied"] is True
    assert ok["dry_run_heuristic"] is True
    assert ok["evidence_item_count"] == 2
    assert ok["grounded"] is True and ok["attributed"] is True

    unrelated_cite = dry_client.judge(
        "Where did Alice relocate?",
        "Alice relocated to Portland in June",
        gold,
        item_id="q1",
        evidence=ev,
        cited_ids=["d2"],
    )
    assert unrelated_cite["grounded"] is True
    assert unrelated_cite["attributed"] is False
    assert unrelated_cite["evidence_item_count"] == 2

    missing_cite = dry_client.judge(
        "Where did Alice relocate?",
        "Alice relocated to Portland in June",
        gold,
        item_id="q1",
        evidence=ev,
        cited_ids=[],
    )
    assert missing_cite["grounded"] is True
    assert missing_cite["attributed"] is False

    unknown_cite = dry_client.judge(
        "Where did Alice relocate?",
        "Alice relocated to Portland in June",
        gold,
        item_id="q1",
        evidence=ev,
        cited_ids=["d_missing"],
    )
    assert unknown_cite["grounded"] is True
    assert unknown_cite["attributed"] is False

    # 2. Factually correct answer unsupported by retrieved evidence
    unsupported_factual = dry_client.judge(
        "Where did Alice relocate?",
        "Portland",
        gold,
        item_id="q1",
        evidence=[{"id": "d2", "body": "Bob lives in Seattle."}],
        cited_ids=["d2"],
    )
    assert unsupported_factual["grounded"] is False
    assert unsupported_factual["attributed"] is False

    # 3. Abstention STILL populates evidence_item_count uniformly!
    abstained = dry_client.judge(
        "Unanswerable?",
        "INSUFFICIENT_EVIDENCE",
        {"answer": "", "abstain": True},
        item_id="q_abs",
        evidence=ev,
        cited_ids=[],
    )
    assert abstained["judge_methodology"] == "evidence_and_citations_v2_dry_run"
    assert abstained["evidence_item_count"] == 2
    assert abstained["grounded"] is True and abstained["attributed"] is True

    # 4. Legacy mode when evidence or cited_ids is None -> legacy_no_evidence_v1
    legacy = dry_client.judge("Where?", "Portland", gold, item_id="q_leg")
    assert legacy["judge_methodology"] == "legacy_no_evidence_v1"
    assert legacy["evidence_supplied"] is False
    assert legacy["cited_ids_supplied"] is False
    assert legacy["evidence_item_count"] == 0

    # 5. Live mode with evidence + cited_ids -> evidence_and_citations_v2_live (with uniform evidence_item_count)
    _install_fake_genai(
        monkeypatch,
        [
            (json.dumps({"correct": True, "grounded": True, "attributed": True, "temporal_correct": True}), 50, 20),
            (json.dumps({"correct": True, "grounded": True, "attributed": True, "temporal_correct": True}), 50, 20),
        ],
    )
    live_client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": False}
    )
    live_v2 = live_client.judge(
        "Where?",
        "Portland",
        gold,
        item_id="q_live",
        evidence=ev,
        cited_ids=["d1"],
    )
    assert live_v2["judge_methodology"] == "evidence_and_citations_v2_live"
    assert live_v2["evidence_supplied"] is True
    assert live_v2["cited_ids_supplied"] is True
    assert live_v2["dry_run_heuristic"] is False
    assert live_v2["evidence_item_count"] == 2

    live_legacy = live_client.judge("Where?", "Portland", gold, item_id="q_live_leg")
    assert live_legacy["judge_methodology"] == "legacy_no_evidence_v1"
    assert live_legacy["evidence_supplied"] is False
    assert live_legacy["cited_ids_supplied"] is False
    assert live_legacy["dry_run_heuristic"] is False
    assert live_legacy["evidence_item_count"] == 0


def test_s20_followup_01_all_nine_adapters_persist_judge_methodology_and_docs_qualified() -> None:
    """All 9 adapters persist judge_methodology and docs/benchmarks/index.md qualifies historical Grounded/Attribution."""
    adapters_dir = REPO_ROOT / "experiments" / "adapters"
    for fname in (
        "fathomdb_track2.py",
        "naive_rag_track2.py",
        "mem0_track2.py",
        "graphiti_track2.py",
        "fathomdb_track3.py",
        "surrealdb_track3.py",
        "hipporag2_track3.py",
        "kuzu_track3.py",
        "sqlite_fts5.py",
    ):
        src = (adapters_dir / fname).read_text(encoding="utf-8")
        assert "judge_methodology" in src, f"{fname} does not persist judge_methodology"

    doc = (REPO_ROOT / "docs/benchmarks/index.md").read_text(encoding="utf-8")
    t1_start = doc.index("## Track 1")
    t2_start = doc.index("## Track 2")
    t3_start = doc.index("## Track 3")
    t4_start = doc.index("## Track 4")
    t1 = doc[t1_start:t2_start].lower()
    t2 = doc[t2_start:t3_start].lower()
    t4 = doc[t4_start:].lower()

    assert "legacy-unqualified" in t1 or "pre-`0.8.38`" in t1
    assert "pre-`0.8.38`" in t2 or "evidence-blind" in t2
    assert "grounded" in t2 and ("withdrawn" in t2 or "unqualified" in t2 or "qualified" in t2)
    assert "extractive check, not llm judge" in t4
    assert "$11.7322" in doc


# ---------------------------------------------------------------------------
# Slice 20 Wave 20B-5: EXT-P1-02 — 8-case IR matrix, cross-adapter parity,
# closed-schema rankings.jsonl, Hypothesis properties, & $25 campaign cap
# ---------------------------------------------------------------------------


def test_s20_ext_p1_02_full_8_case_ir_matrix_and_hypothesis_properties() -> None:
    """Verify all 8 backlog IR cases + Hypothesis bounds/monotonicity/duplicate-invariance properties."""
    from hypothesis import given, settings as h_settings
    from hypothesis import strategies as st

    # Case 1: Single relevant result at rank 2
    r1 = ["d0", "g1", "d2"]
    assert _common.recall_at_k(r1, ["g1"], k=10) == pytest.approx(1.0)
    assert _common.ndcg_at_k(r1, ["g1"], k=10) == pytest.approx(1.0 / math.log2(3.0))
    assert _common.reciprocal_rank(r1, ["g1"], k=10) == pytest.approx(0.5)
    assert _common.complete_support_at_k(r1, ["g1"], k=10) == pytest.approx(1.0)

    # Case 2: Single relevant result at rank 11 (beyond @10 cutoff)
    r2 = [f"d{i}" for i in range(10)] + ["g1"]
    assert _common.recall_at_k(r2, ["g1"], k=10) == pytest.approx(0.0)
    assert _common.ndcg_at_k(r2, ["g1"], k=10) == pytest.approx(0.0)
    assert _common.reciprocal_rank(r2, ["g1"], k=10) == pytest.approx(0.0)
    assert _common.complete_support_at_k(r2, ["g1"], k=10) == pytest.approx(0.0)

    # Case 3: Partial multi-document support (1 of 3 in top-10)
    r3 = ["x0", "g2", "x2", "x3"]
    assert _common.recall_at_k(r3, ["g1", "g2", "g3"], k=10) == pytest.approx(1.0 / 3.0)
    assert _common.complete_support_at_k(r3, ["g1", "g2", "g3"], k=10) == pytest.approx(0.0)
    assert _common.reciprocal_rank(r3, ["g1", "g2", "g3"], k=10) == pytest.approx(0.5)

    # Case 4: All required documents within cutoff
    r4 = ["g1", "x1", "g2"]
    assert _common.recall_at_k(r4, ["g1", "g2"], k=10) == pytest.approx(1.0)
    assert _common.complete_support_at_k(r4, ["g1", "g2"], k=10) == pytest.approx(1.0)
    assert _common.reciprocal_rank(r4, ["g1", "g2"], k=10) == pytest.approx(1.0)

    # Case 5: Duplicate retrieved document IDs cannot inflate recall or nDCG
    assert _common.recall_at_k(["g1", "g1", "g1"], ["g1", "g2"], k=10) == pytest.approx(0.5)
    assert _common.ndcg_at_k(["g1", "g1", "g1"], ["g1", "g2"], k=10) == pytest.approx(
        _common.ndcg_at_k(["g1", "x1", "x2"], ["g1", "g2"], k=10)
    )

    # Case 6: Empty relevance sets and abstention asymmetry documented & exact
    assert _common.recall_at_k([], [], k=10) == pytest.approx(1.0)
    assert _common.ndcg_at_k([], [], k=10) == pytest.approx(1.0)
    assert _common.complete_support_at_k([], [], k=10) == pytest.approx(1.0)
    assert _common.reciprocal_rank([], [], k=10) == pytest.approx(0.0)
    assert _common.recall_at_k(["x1"], [], k=10) == pytest.approx(0.0)
    assert _common.ndcg_at_k(["x1"], [], k=10) == pytest.approx(0.0)
    assert _common.complete_support_at_k(["x1"], [], k=10) == pytest.approx(0.0)
    assert _common.reciprocal_rank(["x1"], [], k=10) == pytest.approx(0.0)

    # Case 8: Complete support beyond rank 10 receives 0.0 for complete_support_at_10
    r8 = ["g1"] + [f"d{i}" for i in range(9)] + ["g2"]
    assert _common.complete_support_at_k(r8, ["g1", "g2"], k=10) == pytest.approx(0.0)
    assert _common.complete_evidence_recall(r8, ["g1", "g2"]) == pytest.approx(1.0)

    # Property-based checks via Hypothesis
    id_strat = st.lists(st.sampled_from(["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"]), max_size=15)

    @h_settings(max_examples=80, deadline=None)
    @given(retrieved=id_strat, relevant=id_strat)
    def _prop_ir_invariants(retrieved: list[str], relevant: list[str]) -> None:
        r5 = _common.recall_at_k(retrieved, relevant, k=5)
        r10 = _common.recall_at_k(retrieved, relevant, k=10)
        ndcg = _common.ndcg_at_k(retrieved, relevant, k=10)
        mrr = _common.reciprocal_rank(retrieved, relevant, k=10)
        cs10 = _common.complete_support_at_k(retrieved, relevant, k=10)
        for val in (r5, r10, ndcg, mrr, cs10):
            assert 0.0 <= val <= 1.0 + 1e-12
        if relevant:
            assert r5 <= r10 + 1e-12
            if cs10 == 1.0:
                assert r10 == pytest.approx(1.0)

    _prop_ir_invariants()


def test_s20_ext_p1_02_rankings_jsonl_closed_schema_recompute_and_cross_adapter_parity(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Case 7: All 4 Track 3 adapters emit SHA-256-linked closed-schema rankings.jsonl & identical metrics for identical rankings."""
    _ensure_fathomdb_importable(monkeypatch)
    fathomdb_track3 = importlib.import_module("experiments.adapters.fathomdb_track3")

    nodes = [
        {"id": "n0", "body": "distractor zero", "scope": "s1"},
        {"id": "n1", "body": "gold one", "scope": "s1"},
        {"id": "n2", "body": "gold two", "scope": "s1"},
    ]
    queries = [
        {"id": "q1", "text": "find gold", "seed_ids": ["n0"], "hops": 1, "scope": "s1"},
        {"id": "q_empty", "text": "unanswerable", "seed_ids": [], "hops": 1, "scope": "s1"},
    ]
    gold = {
        "q1": {"evidence_ids": ["n1", "n2"], "abstain": False},
        "q_empty": {"evidence_ids": [], "abstain": True},
    }
    corpus = tmp_path / "corpus.json"
    edges = tmp_path / "edges.json"
    q_path = tmp_path / "queries.json"
    g_path = tmp_path / "gold.json"
    corpus.write_text(json.dumps(nodes), encoding="utf-8")
    edges.write_text("[]", encoding="utf-8")
    q_path.write_text(json.dumps(queries), encoding="utf-8")
    g_path.write_text(json.dumps(gold), encoding="utf-8")
    inputs = {"corpus": corpus, "edges": edges, "queries": q_path, "gold": g_path}
    hw = {"cpu": "t", "cores": 1, "ram_gib": 1, "storage": "ssd", "gpu": "none"}

    # Identical ranking for q1 = ["n0", "n1"] (rank-2 hit, 1 of 2 gold -> R@10=0.5, MRR=0.5, CS@10=0.0), q_empty = []
    # 1. FathomDB
    class _FdbStub:
        _native = True

        def configure_projections(self, specs: Any) -> None:
            return None

        def write(self, rows: Any) -> None:
            return None

        def drain(self, timeout_s: float = 30.0) -> None:
            return None

        def close(self) -> None:
            return None

    def _fake_prepare(root: Path, **kwargs: Any) -> Any:
        db = Path(root) / "fathomdb.sqlite"
        db.write_bytes(b"")
        doc = Path(root) / "doctor.json"
        doc.write_text("{}\n", encoding="utf-8")
        return SimpleNamespace(database_path=db, doctor_path=doc)

    monkeypatch.setattr(fathomdb_track3, "prepare_test_database", _fake_prepare)
    monkeypatch.setattr(fathomdb_track3.Engine, "open", staticmethod(lambda *a, **k: _FdbStub()), raising=False)
    monkeypatch.setattr(
        fathomdb_track3.fathomdb.graph,
        "expand",
        lambda eng, req: SimpleNamespace(
            seeds=[SimpleNamespace(logical_id="n0")] if req.seed.type == "explicit" else [],
            targets=[SimpleNamespace(logical_id="n1")] if req.seed.type == "explicit" else [],
            work_units=2,
        ),
        raising=False,
    )
    art_fdb = tmp_path / "art_fdb"
    art_fdb.mkdir()
    res_fdb = fathomdb_track3.run(
        {"case_id": "p-fdb", "scoreboard": "retrieval", "settings": {}, "workload": {"top_k": 10}, "measurement": {"seed": 1}, "target_hardware": hw},
        inputs,
        art_fdb,
    )

    # 2. Kuzu
    class _KuzuRes:
        def __init__(self, rows: list[list[Any]]) -> None:
            self._rows = list(rows)

        def has_next(self) -> bool:
            return bool(self._rows)

        def get_next(self) -> list[Any]:
            return self._rows.pop(0)

    class _KuzuConn:
        def __init__(self, db: Any) -> None:
            pass

        def execute(self, cypher: str, params: dict[str, Any] | None = None) -> _KuzuRes:
            if "RETURN b.id" in cypher and params and params.get("cid") == "n0":
                return _KuzuRes([["n1", "s1", "{}", "relates", "{}"]])
            return _KuzuRes([])

        def close(self) -> None:
            pass

    class _KuzuDB:
        def __init__(self, path: str) -> None:
            Path(path).write_bytes(b"k")

        def close(self) -> None:
            pass

    fake_kuzu = types.ModuleType("kuzu")
    fake_kuzu.__version__ = "0.11.3"  # type: ignore[attr-defined]
    fake_kuzu.Database = _KuzuDB  # type: ignore[attr-defined]
    fake_kuzu.Connection = _KuzuConn  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "kuzu", fake_kuzu)
    art_kuzu = tmp_path / "art_kuzu"
    art_kuzu.mkdir()
    res_kuzu = kuzu_track3.run(
        {"case_id": "p-kuzu", "scoreboard": "retrieval", "settings": {}, "workload": {"top_k": 10}, "measurement": {"seed": 1}, "target_hardware": hw},
        inputs,
        art_kuzu,
    )

    # 3. SurrealDB
    fake_driver = tmp_path / "fake-surreal-driver"
    fake_driver.write_text("#!/bin/sh\n", encoding="utf-8")
    monkeypatch.setattr(surrealdb_track3, "resolve_driver_binary", lambda: fake_driver)

    class _FakeProc:
        def __init__(self) -> None:
            self.stdin = SimpleNamespace(write=lambda s: None, flush=lambda: None, close=lambda: None)
            self.stdout = SimpleNamespace(readline=lambda: "")
            self.stderr = SimpleNamespace(read=lambda: "")

        def wait(self, timeout: int = 10) -> int:
            return 0

    with monkeypatch.context() as mp:
        mp.setattr(surrealdb_track3.subprocess, "Popen", lambda *a, **k: _FakeProc())
        sur_replies = [
            {"ok": True, "result": "3.3.0"},
            {"ok": True, "ns": 1_000_000},
            {"ok": True, "ns": 1_000_000, "result": {"nodes": [{"logical_id": "n0"}, {"logical_id": "n1"}], "raw_candidate_ids": ["n0", "n1"], "post_filter_dropped_foreign_count": 0, "missing_scope_defaulted_count": 0, "scope_observation_mode": "driver_post_filtered", "peak_rss_mib": 1.0}},
            {"ok": True, "ns": 1_000_000, "result": {"nodes": [], "raw_candidate_ids": [], "post_filter_dropped_foreign_count": 0, "missing_scope_defaulted_count": 0, "scope_observation_mode": "driver_post_filtered", "peak_rss_mib": 1.0}},
            {"ok": True, "result": {"peak_rss_mib": 1.0}},
        ]
        mp.setattr(surrealdb_track3, "_send_driver", lambda proc, req: sur_replies.pop(0))
        art_sur = tmp_path / "art_sur"
        art_sur.mkdir()
        res_sur = surrealdb_track3.run(
            {"case_id": "p-sur", "scoreboard": "retrieval", "settings": {"kv_backend": "rocksdb"}, "workload": {"top_k": 10}, "measurement": {"seed": 1}, "target_hardware": hw},
            inputs,
            art_sur,
        )

    # 4. HippoRAG2 (dry-run subprocess with identical edge n0->n1)
    edges.write_text(json.dumps([{"from": "n0", "to": "n1", "kind": "relates"}]), encoding="utf-8")
    monkeypatch.setenv("FATHOMDB_HIPPORAG_PYTHON", sys.executable)
    art_hip = tmp_path / "art_hip"
    art_hip.mkdir()
    res_hip = hipporag2_track3.run(
        {"case_id": "p-hip", "scoreboard": "retrieval", "settings": {"hipporag_dry_run": True}, "workload": {"top_k": 10}, "measurement": {"seed": 1}, "target_hardware": hw},
        inputs,
        art_hip,
    )

    # All 4 adapters MUST produce IDENTICAL IR metrics AND valid recomputable rankings.jsonl!
    for name, res, art in (
        ("fathomdb", res_fdb, art_fdb),
        ("kuzu", res_kuzu, art_kuzu),
        ("surrealdb", res_sur, art_sur),
        ("hipporag2", res_hip, art_hip),
    ):
        assert res["status"] == "complete", f"{name} failed: {res}"
        summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
        assert "per_query_rankings" in summary, f"{name} missing per_query_rankings"
        assert "inputs_sha256" in summary and "corpus" in summary["inputs_sha256"]
        assert "product_version" in summary
        assert "adapter_capabilities" in summary
        assert summary["cutoff_k"] == 10
        assert summary["max_returned_candidates"] == 2
        assert "macro_metrics" in summary
        assert "all_queries" in summary["macro_metrics"]
        assert "answerable_only" in summary["macro_metrics"]

        r_path = Path(summary["per_query_rankings"]["path"])
        assert r_path.is_file()
        assert summary["per_query_rankings"]["sha256"] == _sha_bytes(r_path.read_bytes())
        assert summary["per_query_rankings"]["rows"] == 2

        recomp = _common.recompute_track3_metrics_from_rankings(r_path)
        for metric_key in ("recall_at_5", "recall_at_10", "ndcg_at_10", "mrr", "complete_support_at_10"):
            assert res["metrics"][metric_key] == pytest.approx(recomp["all_queries"][metric_key], abs=1e-12)
            assert res["metrics"][metric_key] == pytest.approx(res_fdb["metrics"][metric_key], abs=1e-12)
        # Answerable-only macro separates q1 from q_empty!
        assert recomp["answerable_only"]["queries"] == 1
        assert recomp["answerable_only"]["recall_at_10"] == pytest.approx(0.5)
        assert recomp["answerable_only"]["mrr"] == pytest.approx(0.5)
        assert recomp["answerable_only"]["complete_support_at_10"] == pytest.approx(0.0)


def test_s20_run_campaign_wrapper_enforces_25_usd_hard_cap_and_feasibility_and_zero_spend(
    tmp_path: Path,
) -> None:
    """run_s20_campaign.py mechanically enforces <= $25.00 USD cap, zero-spend free phase, and HippoRAG2 feasibility."""
    from experiments import run_s20_campaign

    assert run_s20_campaign.CAMPAIGN_HARD_CAP_USD == pytest.approx(25.0)

    # 1. Hard refusal of any max_total_usd > $25.00 or cell step_cap > $25.00
    with pytest.raises(ValueError, match="25"):
        run_s20_campaign.validate_campaign_cap(25.01)
    with pytest.raises(ValueError, match="25"):
        run_s20_campaign.validate_campaign_cap(-1.0)

    # 2. Free phase enforces dry_run=True and cap_usd=0.0; non-zero spend fails closed
    free_root = tmp_path / "free_campaign"

    def _ok_free_exec(cell: dict[str, Any], effective_cap_usd: float, cell_dir: Path) -> dict[str, Any]:
        assert cell["dry_run"] is True
        assert effective_cap_usd == 0.0
        cell_dir.mkdir(parents=True, exist_ok=True)
        return {"status": "complete", "cell_id": cell["cell_id"]}

    free_ledger = run_s20_campaign.run_campaign(
        phase="free",
        campaign_root=free_root,
        max_total_usd=25.0,
        cells=[
            {"cell_id": "t3-gt-fathomdb", "phase": "free", "step_cap_usd": 0.0, "dry_run": True},
        ],
        cell_executor=_ok_free_exec,
    )
    assert free_ledger["cumulative_spent_usd"] == pytest.approx(0.0)
    assert free_ledger["remaining_usd"] == pytest.approx(25.0)
    assert (free_root / "campaign-ledger.json").is_file()

    # 3. Paid phase mechanically reconciles cell ledgers by op_id, clamps remaining_usd, and stops on exhaustion!
    paid_root = tmp_path / "paid_campaign"
    executed_caps: list[tuple[str, float]] = []

    def _fake_paid_exec(cell: dict[str, Any], effective_cap_usd: float, cell_dir: Path) -> dict[str, Any]:
        executed_caps.append((cell["cell_id"], effective_cap_usd))
        ckpt_dir = cell_dir / "checkpoints"
        store = _common.CheckpointStore(ckpt_dir)
        spend = float(cell["fake_spend_usd"])
        store.record_spend(
            op_id=f"op-{cell['cell_id']}",
            stage="answer",
            item_id="q1",
            cost_usd=spend,
            prompt_tokens=100,
            completion_tokens=100,
            model="gemini-hydrogen",
        )
        return {"status": "complete", "cell_id": cell["cell_id"]}

    paid_cells = [
        {"cell_id": "step3-t1", "phase": "paid-track12", "step_cap_usd": 15.0, "dry_run": False, "fake_spend_usd": 12.0},
        {"cell_id": "step4-t2", "phase": "paid-track12", "step_cap_usd": 20.0, "dry_run": False, "fake_spend_usd": 13.0},
        {"cell_id": "step5-blocked", "phase": "paid-track12", "step_cap_usd": 5.0, "dry_run": False, "fake_spend_usd": 1.0},
    ]
    ledger_paid = run_s20_campaign.run_campaign(
        phase="paid-track12",
        campaign_root=paid_root,
        max_total_usd=25.0,
        cells=paid_cells,
        cell_executor=_fake_paid_exec,
    )
    # step3 gets min(15, 25) = 15, spends 12.
    # step4 gets min(20, 25 - 12 = 13) = 13, spends 13 -> total = 25.0, remaining = 0.0!
    # step5 MUST NOT BE DISPATCHED because remaining_usd == 0.0!
    assert executed_caps == [("step3-t1", 15.0), ("step4-t2", 13.0)]
    assert ledger_paid["cumulative_spent_usd"] == pytest.approx(25.0)
    assert ledger_paid["remaining_usd"] == pytest.approx(0.0)
    assert ledger_paid["cells"][-1]["status"] == "blocked"
    assert ledger_paid["cells"][-1]["reason"] == "budget_exhausted"

    # Re-reconciling campaign ledger is idempotent (no double-counting of op_id)
    store_camp = _common.CheckpointStore(paid_root, filename="campaign.jsonl")
    run_s20_campaign.reconcile_cell_ledgers(paid_root, store_camp)
    assert store_camp.spend_totals()["cost_usd"] == pytest.approx(25.0)

    # 4. HippoRAG2 pre-step worst-case feasibility check refuses dispatch when bound > remaining_usd
    hippo_root = tmp_path / "hippo_campaign"
    dispatched_hippo = []
    ledger_hippo = run_s20_campaign.run_campaign(
        phase="paid-hipporag2",
        campaign_root=hippo_root,
        max_total_usd=5.0,
        cells=[
            {
                "cell_id": "step6-hipporag2",
                "phase": "paid-hipporag2",
                "step_cap_usd": 13.5,
                "dry_run": False,
                "estimated_worst_case_usd": 12.0,
            }
        ],
        cell_executor=lambda c, cap, d: dispatched_hippo.append(c) or {"status": "complete"},
    )
    assert dispatched_hippo == []
    assert ledger_hippo["cells"][0]["disposition"] == "PENDING_AUTHORIZED_BENCHMARK_EXECUTION"
    assert ledger_hippo["cumulative_spent_usd"] == pytest.approx(0.0)






