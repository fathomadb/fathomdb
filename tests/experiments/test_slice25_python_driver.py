"""Tests for Slice 25 WS-2: python_driver.py sdk.driver.v2 and 20-op parity."""

from __future__ import annotations

import hashlib
import shutil
import sqlite3
from pathlib import Path
from typing import Any

import fathomdb
import pytest

from experiments.sdk_drivers import python_driver


def _native_sha() -> str:
    return hashlib.sha256(Path(fathomdb._fathomdb.__file__).read_bytes()).hexdigest()


def _clone_db(src: Path, dest: Path) -> Path:
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dest)
    return dest


def _checkpoint_and_close(engine: fathomdb.Engine, db_path: Path) -> None:
    engine.drain(timeout_s=30)
    engine.close()
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute("PRAGMA wal_checkpoint(TRUNCATE);")
    finally:
        conn.close()


def _make_base_db(tmp_path: Path, *, scoped: str | None = None) -> Path:
    db_path = tmp_path / "base.sqlite"
    kwargs: dict[str, Any] = {}
    if scoped is not None:
        kwargs["config"] = fathomdb.EngineConfig(
            scope_policy=fathomdb.ScopePolicy.single(scoped)
        )
    engine = fathomdb.Engine.open(str(db_path), **kwargs)
    try:
        engine.write(
            [
                {
                    "kind": "doc",
                    "body": "alpha root document",
                    "logical_id": "doc-1",
                    "source_id": "src-1",
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "art:doc-1",
                        "source_version_id": "sv:src-1",
                    },
                },
                {
                    "kind": "doc",
                    "body": "beta child document",
                    "logical_id": "doc-2",
                    "source_id": "src-2",
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "art:doc-2",
                        "source_version_id": "sv:src-2",
                    },
                },
                {
                    "edge": {
                        "kind": "link",
                        "from": "doc-1",
                        "to": "doc-2",
                        "logical_id": "edge-1-2",
                        "source_id": "src-1",
                        "provenance": {
                            "schema_version": 1,
                            "role": "derived",
                            "artifact_revision_id": "art:edge-1-2",
                            "source_version_id": "sv:src-1",
                            "source_revision_id": "art:doc-1",
                            "source_locator": {"kind": "whole_body"},
                            "canonical_source_hash": {
                                "algorithm": "sha256",
                                "digest_hex": hashlib.sha256(
                                    b"alpha root document"
                                ).hexdigest(),
                            },
                        },
                    }
                },
            ]
        )
    finally:
        _checkpoint_and_close(engine, db_path)
    return db_path


def _v2_request(
    db_path: Path,
    operation_id: str,
    *,
    queries: list[dict[str, Any]] | None = None,
    arguments: dict[str, Any] | None = None,
    warmup_per_query: int = 0,
    timeout_ms: int = 5000,
    **extra: Any,
) -> dict[str, Any]:
    req: dict[str, Any] = {
        "schema_version": "sdk.driver.v2",
        "mode": "run-repetition",
        "sdk": "python",
        "operation_id": operation_id,
        "operation_version": 1,
        "database_path": str(db_path),
        "queries": queries or [{"id": "q1", "text": "alpha"}],
        "arguments": arguments or {"view": {"valid_as_of": 1700000000}},
        "warmup_per_query": warmup_per_query,
        "timeout_ms": timeout_ms,
        "expected_native_sha256": _native_sha(),
    }
    req.update(extra)
    return req


def test_capabilities_v1_vs_v2() -> None:
    v1 = python_driver.execute(
        {"schema_version": "sdk.driver.v1", "mode": "capabilities"}
    )
    assert v1["status"] == "complete"
    assert v1["schema_version"] == "sdk.driver.v1"
    assert len(v1["operations"]) == 5

    v2 = python_driver.execute(
        {"schema_version": "sdk.driver.v2", "mode": "capabilities"}
    )
    assert v2["status"] == "complete"
    assert v2["schema_version"] == "sdk.driver.v2"
    op_ids = {entry["operation_id"] for entry in v2["operations"]}
    assert len(op_ids) == 20
    assert op_ids == {
        "engine.search_text_only",
        "engine.search_projected_text",
        "engine.search",
        "read.get",
        "graph.neighbors",
        "engine.open",
        "engine.write",
        "engine.write_with_options",
        "engine.actuate",
        "engine.erase_source",
        "engine.purge",
        "engine.freeze_read_context",
        "engine.search_frozen",
        "engine.search_expand_frozen",
        "engine.search_with_evidence",
        "engine.resolve_evidence",
        "engine.resolve_evidence_many",
        "engine.resolve_graph_evidence",
        "graph.expand",
        "graph.search_expand",
    }


@pytest.mark.parametrize(
    "v2_field",
    ["scope_policy", "query_database_paths", "warmup_database_paths", "per_query_open"],
)
def test_v1_rejects_v2_request_fields(tmp_path: Path, v2_field: str) -> None:
    req: dict[str, Any] = {
        "schema_version": "sdk.driver.v1",
        "mode": "run-repetition",
        "sdk": "python",
        "operation_id": "read.get",
        "operation_version": 1,
        "database_path": str(tmp_path / "db.sqlite"),
        "queries": [{"id": "q1", "text": "doc-1"}],
        "arguments": {"view": {"valid_as_of": 1700000000}},
        "warmup_per_query": 0,
        "timeout_ms": 1000,
        "expected_native_sha256": _native_sha(),
        v2_field: True if v2_field == "per_query_open" else "unscoped",
    }
    res = python_driver.execute(req)
    assert res["schema_version"] == "sdk.driver.v1"
    assert res["status"] == "blocked"
    assert res["error"]["kind"] == "invalid_request"


@pytest.mark.parametrize("query_field", ["seed_id", "op_payload"])
def test_v1_rejects_v2_query_fields(tmp_path: Path, query_field: str) -> None:
    req: dict[str, Any] = {
        "schema_version": "sdk.driver.v1",
        "mode": "run-repetition",
        "sdk": "python",
        "operation_id": "read.get",
        "operation_version": 1,
        "database_path": str(tmp_path / "db.sqlite"),
        "queries": [{"id": "q1", "text": "doc-1", query_field: "x"}],
        "arguments": {"view": {"valid_as_of": 1700000000}},
        "warmup_per_query": 0,
        "timeout_ms": 1000,
        "expected_native_sha256": _native_sha(),
    }
    res = python_driver.execute(req)
    assert res["schema_version"] == "sdk.driver.v1"
    assert res["status"] == "blocked"
    assert res["error"]["kind"] == "invalid_request"


def test_v2_validation_parity(tmp_path: Path) -> None:
    db = tmp_path / "db.sqlite"
    bad_qid = _v2_request(db, "read.get", queries=[{"id": "-bad", "text": "doc-1"}])
    assert python_driver.execute(bad_qid)["error"]["kind"] == "invalid_request"

    bad_warmup = _v2_request(db, "read.get", warmup_per_query=1001)
    assert python_driver.execute(bad_warmup)["error"]["kind"] == "invalid_request"

    bad_timeout = _v2_request(db, "read.get", timeout_ms=0)
    assert python_driver.execute(bad_timeout)["error"]["kind"] == "invalid_request"

    bad_depth = _v2_request(
        db,
        "graph.expand",
        arguments={"depth": 4, "view": {"valid_as_of": 1700000000}},
    )
    assert python_driver.execute(bad_depth)["error"]["kind"] == "invalid_request"

    bad_scope = _v2_request(db, "read.get", scope_policy={"scoped": ""})
    assert python_driver.execute(bad_scope)["error"]["kind"] == "invalid_request"


def test_real_open_and_mutating_ops_with_btr13_isolation(tmp_path: Path) -> None:
    base_db = _make_base_db(tmp_path)

    # 1. engine.open with per_query_open + warmup_database_paths
    open_q1 = _clone_db(base_db, tmp_path / "open_q1.sqlite")
    open_w1 = _clone_db(base_db, tmp_path / "open_w1.sqlite")
    res_open = python_driver.execute(
        _v2_request(
            base_db,
            "engine.open",
            queries=[{"id": "q1", "text": "open"}],
            warmup_per_query=1,
            per_query_open=True,
            query_database_paths={"q1": str(open_q1)},
            warmup_database_paths={"q1": [str(open_w1)]},
        )
    )
    assert res_open["status"] == "complete", res_open["error"]
    assert res_open["samples"][0]["ids"] == []
    assert res_open["samples"][0]["receipt"] == {"opened": True}

    # 2. engine.write
    w_q1 = _clone_db(base_db, tmp_path / "write_q1.sqlite")
    w_w1 = _clone_db(base_db, tmp_path / "write_w1.sqlite")
    write_payload = {
        "writes": [
            {"kind": "doc", "body": "gamma", "logical_id": "doc-3", "source_id": "s3"}
        ]
    }
    res_write = python_driver.execute(
        _v2_request(
            base_db,
            "engine.write",
            queries=[{"id": "q1", "text": "write", "op_payload": write_payload}],
            warmup_per_query=1,
            query_database_paths={"q1": str(w_q1)},
            warmup_database_paths={"q1": [str(w_w1)]},
        )
    )
    assert res_write["status"] == "complete", res_write["error"]
    assert res_write["samples"][0]["ids"] == []
    assert res_write["samples"][0]["receipt"] == {
        "row_count": 1,
        "dangling_edge_endpoints": 0,
        "has_cursor": True,
    }

    # 3. engine.write_with_options
    wo_q1 = _clone_db(base_db, tmp_path / "wo_q1.sqlite")
    res_wo = python_driver.execute(
        _v2_request(
            base_db,
            "engine.write_with_options",
            queries=[
                {
                    "id": "q1",
                    "text": "write_opt",
                    "op_payload": {
                        "writes": [
                            {
                                "kind": "doc",
                                "body": "delta",
                                "logical_id": "doc-4",
                                "source_id": "s4",
                            }
                        ],
                        "write_options": {"endpoint_validation": "strict"},
                    },
                }
            ],
            query_database_paths={"q1": str(wo_q1)},
        )
    )
    assert res_wo["status"] == "complete", res_wo["error"]
    assert res_wo["samples"][0]["receipt"]["row_count"] == 1

    # 4. engine.erase_source
    er_q1 = _clone_db(base_db, tmp_path / "erase_q1.sqlite")
    res_erase = python_driver.execute(
        _v2_request(
            base_db,
            "engine.erase_source",
            queries=[
                {
                    "id": "q1",
                    "text": "src-2",
                    "op_payload": {"source_id": "src-2"},
                }
            ],
            query_database_paths={"q1": str(er_q1)},
        )
    )
    assert res_erase["status"] == "complete", res_erase["error"]
    assert res_erase["samples"][0]["receipt"]["nodes_excised"] >= 1

    # 5. engine.purge with BT-R13 cross-sample isolation (two queries purging same ID)
    purge_base = _clone_db(base_db, tmp_path / "purge_base.sqlite")
    eng = fathomdb.Engine.open(str(purge_base))
    try:
        eng.transition("doc-1", "deleted")
    finally:
        _checkpoint_and_close(eng, purge_base)
    p_q1 = _clone_db(purge_base, tmp_path / "purge_q1.sqlite")
    p_q2 = _clone_db(purge_base, tmp_path / "purge_q2.sqlite")
    res_purge = python_driver.execute(
        _v2_request(
            base_db,
            "engine.purge",
            queries=[
                {"id": "q1", "text": "doc-1", "op_payload": {"logical_id": "doc-1"}},
                {"id": "q2", "text": "doc-1", "op_payload": {"logical_id": "doc-1"}},
            ],
            query_database_paths={"q1": str(p_q1), "q2": str(p_q2)},
        )
    )
    assert res_purge["status"] == "complete", res_purge["error"]
    assert [s["receipt"] for s in res_purge["samples"]] == [
        {"purged": True, "logical_id": "doc-1"},
        {"purged": True, "logical_id": "doc-1"},
    ]


def test_real_actuate_with_scoped_policy(tmp_path: Path) -> None:
    scoped_db = _make_base_db(tmp_path, scoped="bench")
    q1_db = _clone_db(scoped_db, tmp_path / "act_q1.sqlite")
    res = python_driver.execute(
        _v2_request(
            scoped_db,
            "engine.actuate",
            scope_policy={"scoped": "bench"},
            queries=[
                {
                    "id": "q1",
                    "text": "actuate",
                    "op_payload": {
                        "actuation": {
                            "schema_version": 1,
                            "operation_id": "bench-act-1",
                            "operations": [
                                {
                                    "type": "put_canonical_node",
                                    "record": {
                                        "kind": "doc",
                                        "body": "actuated body",
                                        "source_id": "src-act",
                                        "logical_id": "doc-act",
                                        "provenance": {
                                            "schema_version": 1,
                                            "role": "canonical",
                                            "artifact_revision_id": "art:act-1",
                                            "source_version_id": "sv:act-1",
                                        },
                                    },
                                }
                            ],
                        }
                    },
                }
            ],
            query_database_paths={"q1": str(q1_db)},
        )
    )
    assert res["status"] == "complete", res["error"]
    assert res["samples"][0]["ids"] == []
    assert res["samples"][0]["receipt"] == {
        "outcome": "committed",
        "affected_revision_count": 1,
    }


def test_real_frozen_evidence_and_graph_expand_ops(tmp_path: Path) -> None:
    base_db = _make_base_db(tmp_path)

    # 1. engine.freeze_read_context
    res_freeze = python_driver.execute(
        _v2_request(base_db, "engine.freeze_read_context")
    )
    assert res_freeze["status"] == "complete", res_freeze["error"]
    assert res_freeze["samples"][0]["ids"] == []
    assert res_freeze["samples"][0]["receipt"]["token_prefix"] == "fdbfr1."
    assert res_freeze["samples"][0]["receipt"]["schema_version"] == 1

    # 2. engine.search_frozen
    res_sf = python_driver.execute(
        _v2_request(
            base_db,
            "engine.search_frozen",
            arguments={"limit": 5, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_sf["status"] == "complete", res_sf["error"]
    assert "l:doc-1" in res_sf["samples"][0]["ids"]

    # 3. engine.search_expand_frozen
    res_sef = python_driver.execute(
        _v2_request(
            base_db,
            "engine.search_expand_frozen",
            arguments={"limit": 5, "depth": 1, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_sef["status"] == "complete", res_sef["error"]
    assert "l:doc-1" in res_sef["samples"][0]["ids"]
    assert "l:doc-2" in res_sef["samples"][0]["ids"]

    # 4. engine.search_with_evidence
    res_swe = python_driver.execute(
        _v2_request(
            base_db,
            "engine.search_with_evidence",
            arguments={"limit": 5, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_swe["status"] == "complete", res_swe["error"]
    assert "l:doc-1" in res_swe["samples"][0]["ids"]

    # 5. engine.resolve_evidence
    res_re = python_driver.execute(_v2_request(base_db, "engine.resolve_evidence"))
    assert res_re["status"] == "complete", res_re["error"]
    assert res_re["samples"][0]["ids"] == []
    assert res_re["samples"][0]["receipt"] == {"pairs": [["art:doc-1", "src-1"]]}

    # 6. engine.resolve_evidence_many
    res_rem = python_driver.execute(
        _v2_request(base_db, "engine.resolve_evidence_many")
    )
    assert res_rem["status"] == "complete", res_rem["error"]
    assert res_rem["samples"][0]["receipt"] == {"pairs": [["art:doc-1", "src-1"]]}

    # 7. engine.resolve_graph_evidence
    res_rge = python_driver.execute(
        _v2_request(
            base_db,
            "engine.resolve_graph_evidence",
            queries=[{"id": "q1", "text": "alpha", "seed_id": "doc-1"}],
            arguments={"depth": 1, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_rge["status"] == "complete", res_rge["error"]
    assert res_rge["samples"][0]["receipt"] == {"pairs": [["art:doc-2", "src-2"]]}

    # 8. invalid_fixture when 0 evidence refs are produced
    res_no_ev = python_driver.execute(
        _v2_request(
            base_db,
            "engine.resolve_evidence",
            queries=[{"id": "q1", "text": "zzznomatchzzz"}],
        )
    )
    assert res_no_ev["status"] == "blocked"
    assert res_no_ev["error"]["kind"] == "invalid_fixture"

    # 9. graph.expand (explicit seed_id, depth=1)
    res_ge = python_driver.execute(
        _v2_request(
            base_db,
            "graph.expand",
            queries=[
                {
                    "id": "q1",
                    "text": "alpha",
                    "seed_id": "doc-1",
                    "op_payload": {"graph_expand": {"max_work_units": "500"}},
                }
            ],
            arguments={"depth": 1, "limit": 10, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_ge["status"] == "complete", res_ge["error"]
    assert "l:doc-2" in res_ge["samples"][0]["ids"]

    # 10. graph.search_expand (depth=1)
    res_gse = python_driver.execute(
        _v2_request(
            base_db,
            "graph.search_expand",
            arguments={"depth": 1, "limit": 5, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_gse["status"] == "complete", res_gse["error"]
    assert "l:doc-1" in res_gse["samples"][0]["ids"]
    assert "l:doc-2" in res_gse["samples"][0]["ids"]


def test_python_driver_slice25_remediation_parity(tmp_path: Path) -> None:
    base_db = _make_base_db(tmp_path)

    # 1. effective_options echoes present graph.expand optional keys
    res_ge = python_driver.execute(
        _v2_request(
            base_db,
            "graph.expand",
            queries=[{"id": "q1", "text": "alpha", "seed_id": "doc-1"}],
            arguments={
                "depth": 1,
                "limit": 10,
                "direction": "outgoing",
                "edge_kinds": ["links"],
                "include_evidence": False,
                "view": {"valid_as_of": 1700000000},
            },
        )
    )
    assert res_ge["status"] == "complete", res_ge["error"]
    assert res_ge["effective_options"]["direction"] == "outgoing"
    assert res_ge["effective_options"]["edge_kinds"] == ["links"]
    assert res_ge["effective_options"]["include_evidence"] is False

    # 2. graph.search_expand / engine.search_expand_frozen reject expand-only options
    for op_id in ("graph.search_expand", "engine.search_expand_frozen"):
        res_bad = python_driver.execute(
            _v2_request(
                base_db,
                op_id,
                arguments={
                    "limit": 5,
                    "depth": 1,
                    "direction": "outgoing",
                    "view": {"valid_as_of": 1700000000},
                },
            )
        )
        assert res_bad["status"] == "blocked"
        assert res_bad["error"]["kind"] == "invalid_request"

    # 3. limit > 100 refused
    res_limit = python_driver.execute(
        _v2_request(
            base_db,
            "engine.search",
            arguments={"limit": 101, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_limit["status"] == "blocked"
    assert res_limit["error"]["kind"] == "invalid_request"

    # 4. mutating op with warmup_per_query > 0 without warmup_database_paths refused
    res_wu = python_driver.execute(
        _v2_request(
            base_db,
            "engine.write",
            warmup_per_query=1,
            queries=[
                {
                    "id": "q1",
                    "text": "w",
                    "op_payload": {"writes": [{"kind": "doc", "body": "b", "source_id": "s1"}]},
                }
            ],
        )
    )
    assert res_wu["status"] == "blocked"
    assert res_wu["error"]["kind"] == "invalid_request"


def test_python_driver_canonical_wrapped_writes_and_integer_utf8_locator(tmp_path: Path) -> None:
    import hashlib
    import shutil

    base_db = _make_base_db(tmp_path)
    q1_db = tmp_path / "q1.sqlite"
    shutil.copy2(base_db, q1_db)

    body_a = "canonical-wrapped-alpha"
    body_b = "canonical-wrapped-beta"
    hash_doc1 = hashlib.sha256(b"alpha root document").hexdigest()

    res_w = python_driver.execute(
        _v2_request(
            base_db,
            "engine.write",
            query_database_paths={"q1": str(q1_db)},
            queries=[
                {
                    "id": "q1",
                    "text": "wrapped-write",
                    "op_payload": {
                        "writes": [
                            {
                                "node": {
                                    "logical_id": "wrap-1",
                                    "kind": "doc",
                                    "body": body_a,
                                    "source_id": "src-wrap-1",
                                },
                                "provenance": {
                                    "role": "canonical",
                                    "artifact_revision_id": "art:wrap-1",
                                    "source_version_id": "sv:wrap-1",
                                },
                            },
                            {
                                "node": {
                                    "logical_id": "wrap-2",
                                    "kind": "doc",
                                    "body": body_b,
                                    "source_id": "src-1",
                                },
                                "provenance": {
                                    "role": "derived",
                                    "artifact_revision_id": "art:wrap-2",
                                    "source_version_id": "sv:src-1",
                                    "source_revision_id": "art:doc-1",
                                    "canonical_source_hash": {"algorithm": "sha256", "digestHex": hash_doc1},
                                    "source_locator": {
                                        "type": "utf8_bytes",
                                        "start_inclusive": 0,
                                        "end_exclusive": 5,
                                    },
                                },
                            },
                            {
                                "edge": {
                                    "kind": "links",
                                    "from": "wrap-1",
                                    "to": "wrap-2",
                                    "source_id": "src-1",
                                },
                                "provenance": {
                                    "artifact_revision_id": "art:wrap-edge",
                                    "source_version_id": "sv:src-1",
                                    "source_revision_id": "art:doc-1",
                                    "canonical_source_hash": hash_doc1,
                                    "locator": {"kind": "whole_body"},
                                },
                            },
                        ]
                    },
                }
            ],
        )
    )
    assert res_w["status"] == "complete", res_w["error"]
    assert res_w["samples"][0]["receipt"] == {
        "row_count": 3,
        "dangling_edge_endpoints": 0,
        "has_cursor": True,
    }

    # Verify provenance was actually stored on wrap-1 and wrap-edge (not silently dropped!)
    res_ev = python_driver.execute(
        _v2_request(
            q1_db,
            "engine.resolve_evidence",
            queries=[{"id": "q1", "text": "canonical-wrapped-alpha"}],
            arguments={"view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_ev["status"] == "complete", res_ev["error"]
    assert ["art:wrap-1", "src-wrap-1"] in res_ev["samples"][0]["receipt"]["pairs"]

    res_rge = python_driver.execute(
        _v2_request(
            q1_db,
            "engine.resolve_graph_evidence",
            queries=[{"id": "q1", "text": "wrap-1", "seed_id": "wrap-1"}],
            arguments={"depth": 1, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_rge["status"] == "complete", res_rge["error"]
    assert ["art:wrap-2", "src-1"] in res_rge["samples"][0]["receipt"]["pairs"]


def test_python_driver_actuate_normalizes_flat_and_alias_forms(tmp_path: Path) -> None:
    import hashlib

    scoped_db = _make_base_db(tmp_path, scoped="bench")
    base_hash = hashlib.sha256(b"alpha root document").hexdigest()
    res = python_driver.execute(
        _v2_request(
            scoped_db,
            "engine.actuate",
            scope_policy={"scoped": "bench"},
            query_database_paths={"q1": str(scoped_db)},
            queries=[
                {
                    "id": "q1",
                    "text": "actuate-flat",
                    "op_payload": {
                        "actuation": {
                            "schema_version": 1,
                            "operation_id": "op-flat-alias-1",
                            "operations": [
                                {
                                    "op": "put_canonical_node",
                                    "logical_id": "act-n1",
                                    "kind": "doc",
                                    "body": "actuated node",
                                    "source_id": "src-act",
                                    "state": "active",
                                    "provenance": {
                                        "artifact_revision_id": "art:act-n1",
                                        "source_version_id": "sv:act",
                                    },
                                },
                                {
                                    "op": "put_derived_edge",
                                    "edge": {
                                        "kind": "links",
                                        "from": "doc-1",
                                        "to": "act-n1",
                                        "source_id": "src-1",
                                        "logical_id": "act-e1",
                                        "provenance": {
                                            "artifact_revision_id": "art:act-e1",
                                            "source_version_id": "sv:src-1",
                                            "source_revision_id": "art:doc-1",
                                            "canonical_source_hash": base_hash,
                                            "locator": {"type": "whole_body"},
                                        },
                                    },
                                },
                                {
                                    "op": "register_source_dependency",
                                    "dependency_id": "dep-1",
                                    "source_revision_id": "art:doc-1",
                                    "derived_artifact_revision_id": "art:act-e1",
                                },
                                {
                                    "op": "put_latest_state",
                                    "collection": "bench_state",
                                    "record_key": "k1",
                                    "payload": {"ok": True},
                                },
                            ],
                        }
                    },
                }
            ],
        )
    )
    assert res["status"] == "complete", res["error"]
    assert res["samples"][0]["receipt"]["outcome"] in {"committed", "refused"}

    # Verify put_canonical_node + put_derived_edge + register_source_dependency alone apply cleanly:
    res_applied = python_driver.execute(
        _v2_request(
            scoped_db,
            "engine.actuate",
            scope_policy={"scoped": "bench"},
            query_database_paths={"q1": str(scoped_db)},
            queries=[
                {
                    "id": "q1",
                    "text": "actuate-applied",
                    "op_payload": {
                        "actuation": {
                            "schema_version": 1,
                            "operation_id": "op-flat-alias-2",
                            "operations": [
                                {
                                    "op": "put_canonical_node",
                                    "logical_id": "act-n2",
                                    "kind": "doc",
                                    "body": "actuated node 2",
                                    "source_id": "src-act-2",
                                    "state": "active",
                                    "provenance": {
                                        "artifact_revision_id": "art:act-n2",
                                        "source_version_id": "sv:act-2",
                                    },
                                },
                                {
                                    "op": "put_derived_edge",
                                    "edge": {
                                        "kind": "links",
                                        "from": "doc-1",
                                        "to": "act-n2",
                                        "source_id": "src-1",
                                        "logical_id": "act-e2",
                                        "provenance": {
                                            "artifact_revision_id": "art:act-e2",
                                            "source_version_id": "sv:src-1",
                                            "source_revision_id": "art:doc-1",
                                            "canonical_source_hash": base_hash,
                                            "locator": {"type": "whole_body"},
                                        },
                                    },
                                },
                            ],
                        }
                    },
                }
            ],
        )
    )
    assert res_applied["status"] == "complete", res_applied["error"]
    assert res_applied["samples"][0]["receipt"]["outcome"] == "committed"
    assert res_applied["samples"][0]["receipt"]["affected_revision_count"] >= 2
