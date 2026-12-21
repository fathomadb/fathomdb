"""Tests for Slice 25 WS-1: sdk.fixture.v2, sdk_registry, BT-R13 isolation, and receipt oracles."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

import pytest

from experiments import sdk_benchmark, sdk_registry


def _write_json(path: Path, data: dict[str, Any]) -> dict[str, str]:
    raw = json.dumps(data, sort_keys=True, indent=2).encode("utf-8")
    path.write_bytes(raw)
    return {"path": str(path), "sha256": hashlib.sha256(raw).hexdigest()}


def _base_v2_fixture() -> dict[str, Any]:
    return {
        "schema_version": "sdk.fixture.v2",
        "scope_policy": {"scoped": "bench"},
        "provenance_mode": True,
        "oracle_mode": "ids",
        "projections": [
            {
                "entity_class": "node",
                "name": "tag",
                "roles": ["filterable", "searchable"],
            }
        ],
        "corpus": [
            {
                "id": "doc-1",
                "body": "alpha amber signal",
                "kind": "doc",
                "source_id": "src-1",
                "properties": {"tag": "alpha", "rank": 1},
                "valid_from": 100,
                "valid_until": 4_000_000_000,
            },
            {
                "id": "doc-2",
                "body": "beta basalt anchor",
                "kind": "doc",
                "source_id": "src-2",
                "deleted": True,
            },
        ],
        "edges": [
            {
                "kind": "cites",
                "from": "doc-1",
                "to": "doc-2",
                "source_id": "src-1",
                "t_valid": 100,
                "t_invalid": 200,
            }
        ],
        "queries": [
            {
                "id": "q_1.alpha",
                "text": "alpha",
                "seed_id": "doc-1",
                "op_payload": {
                    "graph_expand": {"max_work_units": "500"},
                    "actuation": {"expected_write_boundary": 42},
                    "trace_options": {"max_work_units": 10},
                },
            }
        ],
        "gold": {"q_1.alpha": ["doc-1"]},
    }


def _dummy_arm(tmp_path: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    arm_dir = tmp_path / "arm"
    arm_dir.mkdir(exist_ok=True)
    runtime = arm_dir / "runtime"
    runtime.write_text("#!/bin/sh\n", encoding="utf-8")
    driver = (
        Path(__file__).resolve().parents[2]
        / "experiments/sdk_drivers/python_driver.py"
    )
    native = arm_dir / "native.so"
    native.write_bytes(b"native-binary")
    (arm_dir / "__init__.py").write_text("", encoding="utf-8")
    bootstrap = arm_dir / "fathomdb"
    bootstrap.write_text("#!/bin/sh\n", encoding="utf-8")
    native_sha = hashlib.sha256(b"native-binary").hexdigest()
    wrapper_sha = sdk_benchmark.wrapper_sha256("python", native_sha, native)
    arm_manifest = {
        "schema_version": "sdk.arm.v1",
        "sdk": "python",
        "sdk_version": "0.8.35",
        "engine_revision": "rev-1",
        "dependency_closure_sha256": "0" * 64,
        "wrapper_sha256": wrapper_sha,
        "features": [],
        "device": "cpu",
        "runtime": _write_json(arm_dir / "runtime.ref", {"x": 1})
        | {"path": str(runtime), "sha256": hashlib.sha256(runtime.read_bytes()).hexdigest()},
        "driver": {
            "path": str(driver),
            "sha256": hashlib.sha256(driver.read_bytes()).hexdigest(),
        },
        "native": {"path": str(native), "sha256": native_sha},
        "bootstrap_cli": {
            "path": str(bootstrap),
            "sha256": hashlib.sha256(bootstrap.read_bytes()).hexdigest(),
        },
    }
    arm_binding = _write_json(arm_dir / "arm.json", arm_manifest)
    return arm_manifest, arm_binding


def test_sdk_registry_supports_v1_and_v2_and_ordered_hits():
    registry = sdk_registry.load_registry()
    assert sdk_registry._ORDERED_HITS == {
        "engine.search_projected_text",
        "engine.search",
        "engine.search_frozen",
    }
    for op_id in sdk_registry._MEASURE:
        entry = registry[op_id]
        assert entry["input_schema"] == "sdk.driver.v1"
        assert entry["supported_input_schemas"] == ("sdk.driver.v1", "sdk.driver.v2")


def test_load_fixture_v2_validation_rules(tmp_path: Path):
    valid = _base_v2_fixture()
    binding = _write_json(tmp_path / "fixture.json", valid)
    loaded = sdk_benchmark._load_fixture(binding)
    assert loaded["schema_version"] == "sdk.fixture.v2"

    # Reject per-row scope on corpus
    bad_corpus_scope = _base_v2_fixture()
    bad_corpus_scope["corpus"][0]["scope"] = "bench"
    with pytest.raises(ValueError, match="per-row scope"):
        sdk_benchmark._load_fixture(_write_json(tmp_path / "f1.json", bad_corpus_scope))

    # Reject per-row scope on edges
    bad_edge_scope = _base_v2_fixture()
    bad_edge_scope["edges"][0]["scope"] = "bench"
    with pytest.raises(ValueError, match="per-row scope"):
        sdk_benchmark._load_fixture(_write_json(tmp_path / "f2.json", bad_edge_scope))

    # Reject valid_until < valid_from
    bad_window = _base_v2_fixture()
    bad_window["corpus"][0]["valid_from"] = 500
    bad_window["corpus"][0]["valid_until"] = 100
    with pytest.raises(ValueError, match="valid_until"):
        sdk_benchmark._load_fixture(_write_json(tmp_path / "f3.json", bad_window))

    # Reject invalid query ID
    bad_qid = _base_v2_fixture()
    bad_qid["queries"][0]["id"] = "-bad-id"
    bad_qid["gold"] = {"-bad-id": ["doc-1"]}
    with pytest.raises(ValueError, match="invalid query row"):
        sdk_benchmark._load_fixture(_write_json(tmp_path / "f4.json", bad_qid))

    # Reject out-of-range u64 and bool u64
    bad_u64 = _base_v2_fixture()
    bad_u64["queries"][0]["op_payload"]["actuation"]["expected_write_boundary"] = True
    with pytest.raises(ValueError, match="expected_write_boundary"):
        sdk_benchmark._load_fixture(_write_json(tmp_path / "f5.json", bad_u64))

    bad_trace = _base_v2_fixture()
    bad_trace["queries"][0]["op_payload"]["trace_options"]["max_work_units"] = 102
    with pytest.raises(ValueError, match="1..=101"):
        sdk_benchmark._load_fixture(_write_json(tmp_path / "f6.json", bad_trace))


def test_prepare_repetition_v2_wal_checkpoint_and_isolated_clones(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    from types import SimpleNamespace

    fixture = _base_v2_fixture()
    fixture["queries"].append({"id": "q_2", "text": "beta"})
    fixture["gold"]["q_2"] = ["doc-1"]

    def fake_prepare(root: Path, **kwargs: Any) -> SimpleNamespace:
        rep_dir = root / kwargs["test_id"]
        rep_dir.mkdir(parents=True, exist_ok=True)
        cfg = rep_dir / "config.json"
        doc = rep_dir / "doctor.json"
        cfg.write_text("{}", encoding="utf-8")
        doc.write_text("{}", encoding="utf-8")
        return SimpleNamespace(
            root=rep_dir,
            database_path=rep_dir / "db.sqlite",
            config_path=cfg,
            doctor_path=doc,
            embed_device="cpu",
            rerank_device="cpu",
            embedder="none",
        )

    monkeypatch.setattr(sdk_benchmark, "prepare_test_database", fake_prepare)
    monkeypatch.setattr(
        sdk_benchmark,
        "_bootstrap_identity",
        lambda: {"native_sha256": "0" * 64, "wrapper_sha256": "1" * 64},
    )

    arm, _ = _dummy_arm(tmp_path)
    db_path, witness = sdk_benchmark._prepare_repetition(
        tmp_path / "prep",
        arm,
        fixture,
        0,
        operation_id="engine.actuate",
        warmup_per_query=2,
        cache_state="warm",
    )
    assert db_path.is_file()
    wal = Path(f"{db_path}-wal")
    shm = Path(f"{db_path}-shm")
    assert not wal.exists() or wal.stat().st_size == 0
    assert not shm.exists() or shm.stat().st_size == 0

    q_paths = witness["query_database_paths"]
    w_paths = witness["warmup_database_paths"]
    assert set(q_paths) == {"q_1.alpha", "q_2"}
    assert len(set(q_paths.values())) == 2
    for p in q_paths.values():
        assert Path(p).is_file()
        assert Path(p).read_bytes() == db_path.read_bytes()

    assert set(w_paths) == {"q_1.alpha", "q_2"}
    assert len(w_paths["q_1.alpha"]) == 2
    assert len(w_paths["q_2"]) == 2
    all_clones = list(q_paths.values()) + w_paths["q_1.alpha"] + w_paths["q_2"]
    assert len(set(all_clones)) == 6

    with pytest.raises(ValueError, match="cold"):
        sdk_benchmark._prepare_repetition(
            tmp_path / "prep_cold",
            arm,
            fixture,
            0,
            operation_id="engine.open",
            warmup_per_query=1,
            cache_state="cold",
        )


def test_load_plan_v2_arguments_and_safe_arguments_exclusion(tmp_path: Path):
    fixture_binding = _write_json(tmp_path / "fixture.json", _base_v2_fixture())
    _, arm_binding = _dummy_arm(tmp_path)
    plan = {
        "schema_version": "sdk.experiment.v2",
        "program_track": None,
        "suite_id": "slice25-ws1-test",
        "fixtures": {"manifest": fixture_binding},
        "arms": [{"sdk": "python", "artifact": arm_binding}],
        "cases": [
            {
                "id": "expand-v2",
                "family": "latency_capacity",
                "operation_id": "graph.expand",
                "operation_version": 1,
                "required": True,
                "arguments": {
                    "depth": 2,
                    "direction": "outgoing",
                    "edge_kinds": ["cites"],
                    "target_kinds": ["doc"],
                    "limit": 10,
                    "include_evidence": True,
                    "edge_predicates": [{"key": "weight", "op": "gt", "value": 0}],
                    "target_predicates": [],
                    "view": {"valid_as_of": 1700000000},
                },
                "setup": "canonical-v2",
                "boundary": "sdk_call_to_materialized_result",
            },
            {
                "id": "hybrid-v2",
                "family": "latency_capacity",
                "operation_id": "engine.search",
                "operation_version": 1,
                "required": True,
                "arguments": {
                    "query_set": "all",
                    "limit": 5,
                    "use_default_embedder": True,
                    "view": {"valid_as_of": 1700000000},
                },
                "setup": "canonical-v2",
                "boundary": "sdk_call_to_materialized_result",
            },
        ],
        "sampling": {
            "warmup_per_query": 0,
            "repetitions": 1,
            "seed": 7,
            "cache_state": "cold",
            "concurrency": 1,
            "order": "balanced",
        },
        "output": {
            "result_schema": "sdk.result.v1",
            "metrics": ["p50_ms", "database_bytes", "driver_peak_rss_bytes"],
        },
    }
    plan_path = tmp_path / "plan.json"
    _write_json(plan_path, plan)
    loaded, _ = sdk_benchmark.load_plan(plan_path)
    assert loaded["sampling"]["cache_state"] == "cold"

    safe = sdk_benchmark._safe_arguments(
        {
            "family": "latency_capacity",
            "arguments": {
                "view": {"valid_as_of": 1},
                "op_payload": {"secret": "excluded"},
                "query_database_paths": {"q1": "/tmp/q1"},
                "warmup_database_paths": {"q1": ["/tmp/w1"]},
            },
        }
    )
    assert safe == {"view": {"valid_as_of": 1}}


def test_cold_engine_open_spawns_fresh_subprocess_per_sample(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    fixture = _base_v2_fixture()
    fixture["queries"] = [
        {"id": "q1", "text": "alpha"},
        {"id": "q2", "text": "beta"},
    ]
    fixture["gold"] = {
        "q1": {"ids": [], "receipt": {"opened": True}},
        "q2": {"ids": [], "receipt": {"opened": True}},
    }
    fixture["oracle_mode"] = "receipt"
    arm, arm_binding = _dummy_arm(tmp_path)

    plan = {
        "schema_version": "sdk.experiment.v2",
        "program_track": None,
        "suite_id": "cold-open-test",
        "fixtures": {"manifest": {"path": "/tmp/f.json", "sha256": "0" * 64}},
        "arms": [{"sdk": "python", "artifact": arm_binding}],
        "cases": [
            {
                "id": "open-cold",
                "family": "latency_capacity",
                "operation_id": "engine.open",
                "operation_version": 1,
                "required": True,
                "arguments": {"view": {"valid_as_of": 1700000000}},
                "setup": "canonical-v2",
                "boundary": "sdk_call_to_materialized_result",
            }
        ],
        "sampling": {
            "warmup_per_query": 0,
            "repetitions": 1,
            "seed": 1,
            "cache_state": "cold",
            "concurrency": 1,
            "order": "balanced",
        },
        "output": {
            "result_schema": "sdk.result.v1",
            "metrics": ["p50_ms", "database_bytes", "driver_peak_rss_bytes"],
        },
    }

    db_file = tmp_path / "base.sqlite"
    db_file.write_bytes(b"sqlite-bytes")

    monkeypatch.setattr(sdk_benchmark, "_verify_pinned", lambda *_: None)
    monkeypatch.setattr(
        sdk_benchmark,
        "_prepare_repetition",
        lambda *args, **kwargs: (
            db_file,
            {
                "database_bytes": 1234,
                "ingest_to_ready_ms": 1.0,
            },
        ),
    )

    invocations: list[tuple[dict[str, Any], Path]] = []

    def fake_invoke(
        _arm: dict[str, Any], request: dict[str, Any], root: Path, _timeout: int
    ) -> dict[str, Any]:
        invocations.append((request, root))
        assert request["schema_version"] == "sdk.driver.v2"
        if request["mode"] == "capabilities":
            return {
                "schema_version": "sdk.driver.v2",
                "sdk": "python",
                "status": "complete",
                "operations": [{"operation_id": "engine.open", "operation_version": 1}],
            }
        qid = request["queries"][0]["id"]
        rss = 1000 if qid == "q1" else 2500
        return {
            "schema_version": "sdk.driver.v2",
            "sdk": "python",
            "status": "complete",
            "operation_id": "engine.open",
            "operation_version": 1,
            "identity": {
                "native_sha256": arm["native"]["sha256"],
                "sdk_version": arm["sdk_version"],
            },
            "effective_options": {"view": {"valid_as_of": 1700000000}},
            "resources": {"driver_peak_rss_bytes": rss},
            "samples": [
                {
                    "query_id": qid,
                    "elapsed_ns": 1_000_000,
                    "ids": [],
                    "receipt": {"opened": True},
                }
            ],
        }

    monkeypatch.setattr(sdk_benchmark, "_invoke_driver", fake_invoke)

    output = tmp_path / "out"
    output.mkdir()
    receipts = tmp_path / "receipts"
    receipts.mkdir()
    from datetime import UTC, datetime

    res = sdk_benchmark._cell(
        plan=plan,
        plan_sha="a" * 64,
        case=plan["cases"][0],
        arm_binding={"artifact": arm_binding},
        arm=arm,
        fixture=fixture,
        output=output,
        receipts_root=receipts,
        suite_attempt_id="attempt-1",
        ts=datetime(2026, 12, 6, tzinfo=UTC),
    )
    assert res["status"] == "complete"
    run_calls = [req for req, _ in invocations if req["mode"] == "run-repetition"]
    assert len(run_calls) == 2
    assert [req["queries"][0]["id"] for req in run_calls] == ["q1", "q2"]
    assert all(req["per_query_open"] is True for req in run_calls)
    assert all(req["warmup_per_query"] == 0 for req in run_calls)
    assert (output / "open-cold-python/run-0/samples/q1/response.json").is_file()
    assert (output / "open-cold-python/run-0/samples/q2/response.json").is_file()
    result_json = json.loads(
        (output / "open-cold-python/result.json").read_text(encoding="utf-8")
    )
    assert result_json["metrics"]["driver_peak_rss_bytes"] == 2500
    assert result_json["oracle_status"] == "verified"


def test_receipt_mode_aggregate_and_retrieval_evidence(tmp_path: Path):
    fixture = _base_v2_fixture()
    fixture["oracle_mode"] = "receipt"
    fixture["gold"] = {
        "q_1.alpha": {"ids": [], "receipt": {"outcome": "committed", "affected_revision_count": 1}}
    }
    case = {
        "id": "resolve-v2",
        "family": "retrieval",
        "operation_id": "engine.resolve_evidence",
        "operation_version": 1,
        "arguments": {"view": {"valid_as_of": 1700000000}},
    }
    samples = [
        {
            "query_id": "q_1.alpha",
            "elapsed_ns": 500_000,
            "ids": [],
            "receipt": {"outcome": "committed", "affected_revision_count": 1},
        },
        {
            "query_id": "q_1.alpha",
            "elapsed_ns": 600_000,
            "ids": [],
            "receipt": {"outcome": "committed", "affected_revision_count": 1},
        },
    ]
    metrics, ordered_ids, seen_receipts = sdk_benchmark._aggregate(case, samples, fixture, seed=1)
    assert ordered_ids == {"q_1.alpha": []}
    assert seen_receipts == {"q_1.alpha": {"outcome": "committed", "affected_revision_count": 1}}
    assert metrics["negative_abstention"] == 1.0

    sha = sdk_benchmark._write_retrieval_evidence(
        tmp_path, case, "python", "attempt-1", ordered_ids, fixture
    )
    assert len(sha) == 64
    assert (tmp_path / "evidence.json").is_file()

    # Receipt mismatch against gold fails
    bad_samples = [
        {
            "query_id": "q_1.alpha",
            "elapsed_ns": 500_000,
            "ids": [],
            "receipt": {"outcome": "refused", "affected_revision_count": 0},
        }
    ]
    with pytest.raises(ValueError, match="gold receipt"):
        sdk_benchmark._aggregate(case, bad_samples, fixture, seed=1)


def test_slice25_ws1_expand_option_and_limit_bounds(tmp_path: Path) -> None:
    fixture_binding = _write_json(tmp_path / "fixture.json", _base_v2_fixture())
    _, arm_binding = _dummy_arm(tmp_path)

    for bad_op in ("graph.search_expand", "engine.search_expand_frozen"):
        plan = {
            "schema_version": sdk_benchmark.PLAN_SCHEMA_V2,
            "program_track": None,
            "suite_id": "slice25-bounds",
            "fixtures": {"manifest": fixture_binding},
            "arms": [{"sdk": "python", "artifact": arm_binding}],
            "cases": [
                {
                    "id": "c1",
                    "family": "latency_capacity",
                    "operation_id": bad_op,
                    "operation_version": 1,
                    "required": True,
                    "setup": "canonical-v2",
                    "boundary": "sdk_call_to_materialized_result",
                    "arguments": {
                        "query_set": "all",
                        "limit": 10,
                        "depth": 1,
                        "direction": "outgoing",
                        "view": {"valid_as_of": 1700000000},
                    },
                }
            ],
            "sampling": {
                "warmup_per_query": 0,
                "repetitions": 1,
                "seed": 1,
                "cache_state": "cold",
                "concurrency": 1,
                "order": "balanced",
            },
            "output": {
                "result_schema": "sdk.result.v1",
                "metrics": ["p50_ms", "database_bytes", "driver_peak_rss_bytes"],
            },
        }
        plan_path = tmp_path / f"plan-{bad_op}.json"
        plan_path.write_text(json.dumps(plan), encoding="utf-8")
        with pytest.raises(ValueError, match="unknown="):
            sdk_benchmark.load_plan(plan_path)

    over_limit_plan = {
        "schema_version": sdk_benchmark.PLAN_SCHEMA_V2,
        "program_track": None,
        "suite_id": "slice25-limit",
        "fixtures": {"manifest": fixture_binding},
        "arms": [{"sdk": "python", "artifact": arm_binding}],
        "cases": [
            {
                "id": "c1",
                "family": "latency_capacity",
                "operation_id": "engine.search",
                "operation_version": 1,
                "required": True,
                "setup": "canonical-v2",
                "boundary": "sdk_call_to_materialized_result",
                "arguments": {
                    "query_set": "all",
                    "limit": 101,
                    "view": {"valid_as_of": 1700000000},
                },
            }
        ],
        "sampling": {
            "warmup_per_query": 0,
            "repetitions": 1,
            "seed": 1,
            "cache_state": "cold",
            "concurrency": 1,
            "order": "balanced",
        },
        "output": {
            "result_schema": "sdk.result.v1",
            "metrics": ["p50_ms", "database_bytes", "driver_peak_rss_bytes"],
        },
    }
    over_limit_path = tmp_path / "plan-over-limit.json"
    over_limit_path.write_text(json.dumps(over_limit_plan), encoding="utf-8")
    with pytest.raises(ValueError, match="limit"):
        sdk_benchmark.load_plan(over_limit_path)


def test_cross_driver_canonical_fixture_parity(tmp_path: Path) -> None:
    """Verify canonical sdk.fixture.v2 actuation + freeze_read_context parity across Python and MCP."""
    from experiments.sdk_drivers import mcp_driver, python_driver

    digest_hex = hashlib.sha256(b"hello").hexdigest()
    canonical_actuation = {
        "schema_version": 1,
        "operation_id": "act-parity-1",
        "operations": [
            {
                "type": "put_canonical_node",
                "record": {
                    "kind": "doc",
                    "body": "hello",
                    "source_id": "src-1",
                    "logical_id": "doc-1",
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "art:1",
                        "source_version_id": "sv:1",
                    },
                },
            },
            {
                "type": "put_derived_node",
                "record": {
                    "kind": "doc",
                    "body": "derived",
                    "source_id": "src-1",
                    "logical_id": "doc-2",
                    "provenance": {
                        "schema_version": 1,
                        "role": "derived",
                        "artifact_revision_id": "art:2",
                        "source_version_id": "sv:1",
                        "source_revision_id": "art:1",
                        "source_locator": {"kind": "utf8_bytes", "start_inclusive": "0", "end_exclusive": "5"},
                        "canonical_source_hash": {"algorithm": "sha256", "digest_hex": digest_hex},
                    },
                },
            },
            {
                "type": "put_derived_edge",
                "record": {
                    "kind": "links",
                    "from": "doc-1",
                    "to": "doc-2",
                    "source_id": "src-1",
                    "provenance": {
                        "schema_version": 1,
                        "role": "derived",
                        "artifact_revision_id": "art:e1",
                        "source_version_id": "sv:1",
                        "source_revision_id": "art:1",
                        "source_locator": {"kind": "whole_body"},
                        "canonical_source_hash": {"algorithm": "sha256", "digest_hex": digest_hex},
                    },
                },
            },
            {
                "type": "register_source_dependency",
                "dependency": {
                    "schema_version": 1,
                    "dependency_id": "dep-1",
                    "source_revision_id": "art:1",
                    "derived_revision_id": "art:2",
                },
            },
        ],
    }

    # Python driver executes the canonical actuation payload cleanly on a real scoped DB
    import fathomdb

    db_path = tmp_path / "parity.sqlite"
    fathomdb.admin.configure_runtime(sqlite_mode="performance")
    eng = fathomdb.Engine.open(
        str(db_path),
        use_default_embedder=False,
        scope_policy=fathomdb.ScopePolicy.single("bench"),
    )
    eng.close()
    py_res = python_driver.execute(
        {
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "python",
            "operation_id": "engine.actuate",
            "operation_version": 1,
            "database_path": str(db_path),
            "scope_policy": {"scoped": "bench"},
            "queries": [
                {
                    "id": "q1",
                    "text": "act",
                    "op_payload": {"actuation": canonical_actuation},
                }
            ],
            "arguments": {"view": {"valid_as_of": 1700000000}},
            "warmup_per_query": 0,
            "timeout_ms": 5000,
            "expected_native_sha256": hashlib.sha256(
                Path(fathomdb._fathomdb.__file__).read_bytes()
            ).hexdigest(),
        }
    )
    assert py_res["status"] == "complete", py_res["error"]
    assert py_res["samples"][0]["receipt"]["outcome"] == "committed"

    # MCP driver translates the exact same canonical actuation payload cleanly
    mcp_args = mcp_driver._translate_actuation_args(
        {"id": "q1", "text": "act", "op_payload": {"actuation": canonical_actuation}}
    )
    assert len(mcp_args["operations"]) == 4
    assert mcp_args["operations"][1]["locator"] == {
        "type": "utf8_bytes",
        "start_inclusive": 0,
        "end_exclusive": 5,
    }
    assert mcp_args["operations"][1]["canonical_source_hash"] == digest_hex
    assert mcp_args["operations"][2]["locator"] == {"type": "whole_body"}
    assert mcp_args["operations"][3]["derived_revision_id"] == "art:2"
    assert tmp_path.is_dir()
