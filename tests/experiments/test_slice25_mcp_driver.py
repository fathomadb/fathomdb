"""Tests for Slice 25 WS-5: mcp_driver.py sdk.driver.v2 parity."""

from __future__ import annotations

import hashlib
import json
import re
import sys
from pathlib import Path
from typing import Any

import pytest

from experiments.sdk_drivers import mcp_driver


def _write_fake_mcp_server(tmp_path: Path, script_body: str) -> tuple[Path, str]:
    srv = tmp_path / "fake_mcp_server.py"
    srv.write_text(
        f"#!{sys.executable}\n" + script_body,
        encoding="utf-8",
    )
    srv.chmod(0o755)
    sha = hashlib.sha256(srv.read_bytes()).hexdigest()
    return srv, sha


def _base_v2_request(
    mcp_bin: Path,
    native_sha: str,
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
        "sdk": "mcp",
        "operation_id": operation_id,
        "operation_version": 1,
        "mcp_bin": str(mcp_bin),
        "expected_native_sha256": native_sha,
        "database_path": str(db_path),
        "queries": queries or [{"id": "q1", "text": "alpha"}],
        "arguments": arguments or {"limit": 5, "view": {"valid_as_of": 1700000000}},
        "warmup_per_query": warmup_per_query,
        "timeout_ms": timeout_ms,
    }
    req.update(extra)
    return req


def test_mcp_unsupported_operations_and_v2_capabilities() -> None:
    expected_unsupported = {
        "engine.write",
        "engine.write_with_options",
        "engine.erase_source",
        "engine.purge",
        "engine.backup",
        "engine.compact",
        "engine.open",
        "engine.freeze_read_context",
        "engine.search_projected_text",
        "graph.search_expand",
        "engine.search_expand_frozen",
    }
    assert expected_unsupported.issubset(mcp_driver.MCP_UNSUPPORTED_OPERATIONS)

    caps = mcp_driver.execute({"schema_version": "sdk.driver.v2", "mode": "capabilities"})
    assert caps["status"] == "complete"
    assert caps["schema_version"] == "sdk.driver.v2"
    assert expected_unsupported.issubset(set(caps["unsupported_operations"]))

    for op_id in sorted(expected_unsupported):
        res = mcp_driver.execute(
            {
                "schema_version": "sdk.driver.v2",
                "mode": "run-repetition",
                "sdk": "mcp",
                "operation_id": op_id,
                "operation_version": 1,
                "expected_native_sha256": "0" * 64,
                "queries": [{"id": "q1", "text": "alpha"}],
                "arguments": {"view": {"valid_as_of": 1700000000}},
                "warmup_per_query": 0,
                "timeout_ms": 1000,
            }
        )
        assert res["status"] == "blocked"
        assert res["error"]["kind"] == "unsupported_operation"


@pytest.mark.parametrize(
    "v2_field",
    ["scope_policy", "query_database_paths", "warmup_database_paths", "per_query_open"],
)
def test_v1_rejects_v2_request_fields(v2_field: str) -> None:
    res = mcp_driver.execute(
        {
            "schema_version": "sdk.driver.v1",
            "mode": "run-repetition",
            "operation_id": "engine.search",
            "operation_version": 1,
            "queries": [{"id": "q1", "text": "alpha"}],
            "arguments": {"limit": 5},
            v2_field: True if v2_field == "per_query_open" else "unscoped",
        }
    )
    assert res["schema_version"] == "sdk.driver.v1"
    assert res["status"] == "blocked"
    assert res["error"]["kind"] == "invalid_request"


@pytest.mark.parametrize("query_field", ["seed_id", "op_payload"])
def test_v1_rejects_v2_query_fields(query_field: str) -> None:
    res = mcp_driver.execute(
        {
            "schema_version": "sdk.driver.v1",
            "mode": "run-repetition",
            "operation_id": "engine.search",
            "operation_version": 1,
            "queries": [{"id": "q1", "text": "alpha", query_field: "x"}],
            "arguments": {"limit": 5},
        }
    )
    assert res["schema_version"] == "sdk.driver.v1"
    assert res["status"] == "blocked"
    assert res["error"]["kind"] == "invalid_request"


def test_store_config_hybrid_and_scope() -> None:
    # 2-positional-arg compatibility
    assert mcp_driver._store_config("/tmp/db.sqlite", "search") == {
        "stores": {"default": {"path": "/tmp/db.sqlite", "eager": True, "allow_writes": False}},
        "default_store": "default",
        "result_format": "structured",
    }
    assert mcp_driver._store_config("/tmp/db.sqlite", "actuate") == {
        "stores": {
            "default": {
                "path": "/tmp/db.sqlite",
                "eager": True,
                "allow_writes": True,
                "scope": "bench",
            }
        },
        "default_store": "default",
        "result_format": "structured",
    }
    # Hybrid + custom scope
    hybrid_cfg = mcp_driver._store_config(
        "/tmp/db.sqlite", "search", use_default_embedder=True, scope="bench-custom"
    )
    assert hybrid_cfg["search_mode"] == "hybrid"
    assert hybrid_cfg["use_default_embedder"] is True
    assert hybrid_cfg["stores"]["default"]["eager"] is True
    assert hybrid_cfg["stores"]["default"]["scope"] == "bench-custom"


def test_expand_args_strict_validation() -> None:
    for bad_key, bad_val in (
        ("edge_predicates", [{"key": "weight", "op": "gt", "value": 1}]),
        ("target_predicates", [{"key": "tag", "op": "eq", "value": "a"}]),
        ("as_of_write_cursor", 10),
        ("limit", 51),
    ):
        res = mcp_driver.execute(
            {
                "schema_version": "sdk.driver.v2",
                "mode": "run-repetition",
                "sdk": "mcp",
                "operation_id": "graph.expand",
                "operation_version": 1,
                "expected_native_sha256": "0" * 64,
                "queries": [{"id": "q1", "text": "doc-1"}],
                "arguments": {"depth": 1, "view": {"valid_as_of": 1700000000}, bad_key: bad_val},
                "warmup_per_query": 0,
                "timeout_ms": 1000,
            }
        )
        assert res["status"] == "blocked"
        assert res["error"]["kind"] == "unsupported_operation"

    mapped = mcp_driver._mcp_tool_args(
        "expand",
        {"id": "q1", "seed_id": "doc-1", "text": "ignored"},
        {"depth": 2, "direction": "outgoing", "limit": 25, "edge_kinds": ["cites"]},
    )
    assert mapped == {
        "refs": ["l:doc-1"],
        "max_depth": 2,
        "direction": "out",
        "limit": 25,
        "edge_kinds": ["cites"],
    }


def test_runtime_validation_parity(tmp_path: Path) -> None:
    srv, sha = _write_fake_mcp_server(tmp_path, "import sys\nsys.exit(0)\n")
    db = tmp_path / "db.sqlite"

    # sdk != mcp
    bad_sdk = _base_v2_request(srv, sha, db, "engine.search")
    bad_sdk["sdk"] = "python"
    assert mcp_driver.execute(bad_sdk)["error"]["kind"] == "invalid_request"

    # empty expected_native_sha256
    bad_sha = _base_v2_request(srv, sha, db, "engine.search")
    bad_sha["expected_native_sha256"] = ""
    assert mcp_driver.execute(bad_sha)["error"]["kind"] == "invalid_request"

    # bad query.id
    bad_qid = _base_v2_request(srv, sha, db, "engine.search", queries=[{"id": "-bad", "text": "a"}])
    assert mcp_driver.execute(bad_qid)["error"]["kind"] == "invalid_request"

    # warmup_per_query > 1000
    bad_wu = _base_v2_request(srv, sha, db, "engine.search", warmup_per_query=1001)
    assert mcp_driver.execute(bad_wu)["error"]["kind"] == "invalid_request"

    # timeout_ms <= 0
    bad_to = _base_v2_request(srv, sha, db, "engine.search", timeout_ms=0)
    assert mcp_driver.execute(bad_to)["error"]["kind"] == "invalid_request"


def test_actuate_translation_unique_op_id_and_per_db_subprocesses(tmp_path: Path) -> None:
    log_file = tmp_path / "invocations.jsonl"
    srv, sha = _write_fake_mcp_server(
        tmp_path,
        f"""
import json, sys
from pathlib import Path

cfg_path = sys.argv[sys.argv.index("--config") + 1]
cfg = json.loads(Path(cfg_path).read_text(encoding="utf-8"))
db_path = cfg["stores"]["default"]["path"]
scope = cfg["stores"]["default"].get("scope")
assert cfg["stores"]["default"]["eager"] is True
ready_polled = False

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({{"jsonrpc": "2.0", "id": msg["id"], "result": {{}}}}), flush=True)
    elif method == "tools/call":
        name = msg["params"]["name"]
        args = msg["params"]["arguments"]
        if name == "list_stores":
            ready_polled = True
            print(
                json.dumps({{
                    "jsonrpc": "2.0",
                    "id": msg["id"],
                    "result": {{
                        "structuredContent": {{
                            "stores": [{{"name": "default", "readiness": "ready"}}]
                        }}
                    }},
                }}),
                flush=True,
            )
            continue
        assert ready_polled, "actuate called before untimed list_stores readiness check"
        with Path({str(log_file)!r}).open("a", encoding="utf-8") as fh:
            fh.write(json.dumps({{"db": db_path, "scope": scope, "args": args}}) + "\\n")
        print(
            json.dumps({{
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": {{
                    "structuredContent": {{
                        "operation_id": args["operation_id"],
                        "request_sha256": "a" * 64,
                        "outcome": "committed",
                        "affected_revision_ids": ["art:act-1"],
                    }}
                }},
            }}),
            flush=True,
        )
""",
    )

    # Reject nested scope key (AC32-MCP-SAFETY-04)
    scoped_req = _base_v2_request(
        srv,
        sha,
        tmp_path / "base.sqlite",
        "engine.actuate",
        queries=[
            {
                "id": "q1",
                "text": "act",
                "op_payload": {
                    "actuation": {
                        "operation_id": "op-1",
                        "operations": [{"type": "put_canonical_node", "record": {"scope": "evil"}}],
                    }
                },
            }
        ],
    )
    res_scope = mcp_driver.execute(scoped_req)
    assert res_scope["status"] == "blocked"
    assert res_scope["error"]["kind"] == "scope_violation"

    # Isolated warmup + query DB subprocesses with flat translation + unique operation_id
    w1_db = tmp_path / "w1.sqlite"
    q1_db = tmp_path / "q1.sqlite"
    req = _base_v2_request(
        srv,
        sha,
        tmp_path / "base.sqlite",
        "engine.actuate",
        scope_policy={"scoped": "bench"},
        warmup_per_query=1,
        warmup_database_paths={"q1": [str(w1_db)]},
        query_database_paths={"q1": str(q1_db)},
        queries=[
            {
                "id": "q1",
                "text": "act",
                "op_payload": {
                    "actuation": {
                        "operation_id": "bench-act-1",
                        "expected_write_boundary": "42",
                        "operations": [
                            {
                                "type": "put_canonical_node",
                                "record": {
                                    "kind": "doc",
                                    "body": "hello",
                                    "source_id": "src-1",
                                    "logical_id": "doc-act",
                                    "provenance": {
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
    )
    res = mcp_driver.execute(req)
    assert res["status"] == "complete", res.get("error")
    assert res["samples"][0]["ids"] == []
    assert res["samples"][0]["receipt"] == {
        "outcome": "committed",
        "affected_revision_count": 1,
    }

    calls = [json.loads(line) for line in log_file.read_text(encoding="utf-8").splitlines()]
    assert len(calls) == 2
    assert calls[0]["db"] == str(w1_db)
    assert calls[1]["db"] == str(q1_db)
    assert calls[0]["scope"] == "bench"
    op_ids = [c["args"]["operation_id"] for c in calls]
    assert op_ids[0] != op_ids[1]
    for oid in op_ids:
        assert re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._:-]{0,127}", oid)
        assert not oid.startswith("_fdb:")
    assert calls[1]["args"]["expected_write_boundary"] == 42
    assert calls[1]["args"]["operations"] == [
        {
            "op": "put_canonical_node",
            "kind": "doc",
            "body": "hello",
            "source_id": "src-1",
            "logical_id": "doc-act",
            "artifact_revision_id": "art:act-1",
            "source_version_id": "sv:act-1",
        }
    ]


def test_session_local_frozen_evidence_and_fetch_receipt_normalization(tmp_path: Path) -> None:
    srv, sha = _write_fake_mcp_server(
        tmp_path,
        """
import json, sys

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
    elif method == "tools/call":
        name = msg["params"]["name"]
        args = msg["params"]["arguments"]
        if name == "list_stores":
            sc = {"stores": [{"name": "default", "readiness": "ready"}]}
        elif name == "search":
            if args.get("freeze"):
                sc = {
                    "frozen_context": "f1-abc",
                    "results": [
                        {"id": "l:doc-2", "evidence_ref": "fdbev1.b"},
                        {"id": "l:doc-1", "evidence_ref": "fdbev1.a"},
                    ],
                }
            else:
                assert args.get("frozen_context") == "f1-abc"
                sc = {"results": [{"id": "l:doc-1"}]}
        elif name == "expand":
            assert args.get("include_evidence_refs") is True
            sc = {
                "frozen_context": "f2-def",
                "targets": [{"ref": "l:doc-2", "graph_evidence_ref": "fdbgev1.g1"}],
            }
        elif name == "fetch":
            if "evidence_refs" in args:
                assert args["frozen_context"] == "f1-abc"
                sc = {
                    "items": [
                        {"ref": "l:doc-2", "record": {"artifact_revision_id": "art:2", "source_id": "src-2"}},
                        {"ref": "l:doc-1", "record": {"artifact_revision_id": "art:1", "source_id": "src-1"}},
                    ]
                }
            else:
                assert args["frozen_context"] == "f2-def"
                assert args["graph_evidence_refs"] == ["fdbgev1.g1"]
                sc = {
                    "items": [
                        {"ref": "l:doc-2", "record": {"artifact_revision_id": "art:g1", "source_id": "src-1"}}
                    ]
                }
        else:
            sc = {}
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"structuredContent": sc}}), flush=True)
""",
    )
    db = tmp_path / "db.sqlite"

    res_sf = mcp_driver.execute(_base_v2_request(srv, sha, db, "engine.search_frozen"))
    assert res_sf["status"] == "complete", res_sf.get("error")
    assert res_sf["samples"][0]["ids"] == ["l:doc-1"]

    res_ev = mcp_driver.execute(_base_v2_request(srv, sha, db, "engine.resolve_evidence_many"))
    assert res_ev["status"] == "complete", res_ev.get("error")
    assert res_ev["samples"][0]["ids"] == []
    assert res_ev["samples"][0]["receipt"] == {
        "pairs": [["art:1", "src-1"], ["art:2", "src-2"]]
    }

    res_gev = mcp_driver.execute(
        _base_v2_request(
            srv,
            sha,
            db,
            "engine.resolve_graph_evidence",
            arguments={"depth": 1, "view": {"valid_as_of": 1700000000}},
        )
    )
    assert res_gev["status"] == "complete", res_gev.get("error")
    assert res_gev["samples"][0]["ids"] == []
    assert res_gev["samples"][0]["receipt"] == {"pairs": [["art:g1", "src-1"]]}


def test_invalid_fixture_on_zero_evidence_refs(tmp_path: Path) -> None:
    srv, sha = _write_fake_mcp_server(
        tmp_path,
        """
import json, sys

for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("method") == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
    elif msg.get("method") == "tools/call":
        if msg["params"]["name"] == "list_stores":
            print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"structuredContent": {"stores": [{"name": "default", "readiness": "ready"}]}}}), flush=True)
        else:
            print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"structuredContent": {"frozen_context": "f1-abc", "results": []}}}), flush=True)
""",
    )
    res = mcp_driver.execute(_base_v2_request(srv, sha, tmp_path / "db.sqlite", "engine.resolve_evidence"))
    assert res["status"] == "blocked"
    assert res["error"]["kind"] == "invalid_fixture"


def test_timeout_and_typed_is_error_mapping(tmp_path: Path) -> None:
    srv_hang, sha_hang = _write_fake_mcp_server(
        tmp_path,
        """
import json, sys, time

for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("method") == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
    elif msg.get("method") == "tools/call":
        time.sleep(5)
""",
    )
    res_to = mcp_driver.execute(
        _base_v2_request(srv_hang, sha_hang, tmp_path / "db.sqlite", "engine.search", timeout_ms=100)
    )
    assert res_to["status"] == "blocked"
    assert res_to["error"]["kind"] == "timeout"

    srv_err, sha_err = _write_fake_mcp_server(
        tmp_path,
        """
import json, sys

for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("method") == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
    elif msg.get("method") == "tools/call":
        if msg["params"]["name"] == "list_stores":
            print(
                json.dumps({
                    "jsonrpc": "2.0",
                    "id": msg["id"],
                    "result": {
                        "structuredContent": {
                            "stores": [{"name": "default", "readiness": "ready"}]
                        }
                    },
                }),
                flush=True,
            )
            continue
        print(
            json.dumps({
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": {
                    "isError": True,
                    "structuredContent": {
                        "error": {
                            "class": "conflict",
                            "code": "stale_write_boundary",
                            "message": "stale",
                            "remedy": "retry",
                        }
                    },
                },
            }),
            flush=True,
        )
""",
    )
    res_err = mcp_driver.execute(
        _base_v2_request(srv_err, sha_err, tmp_path / "db.sqlite", "engine.search")
    )
    assert res_err["status"] == "blocked"
    assert res_err["error"]["kind"] == "stale_write_boundary"
    assert res_err["error"]["fields"] == {"class": "conflict", "code": "stale_write_boundary"}


def test_mcp_driver_slice25_remediation_parity(tmp_path: Path) -> None:
    # 1. include_evidence -> include_evidence_refs mapping
    mapped = mcp_driver._mcp_tool_args(
        "expand",
        {"id": "q1", "seed_id": "doc-1", "text": "doc-1"},
        {"depth": 1, "include_evidence": True},
        operation_id="graph.expand",
    )
    assert mapped["include_evidence_refs"] is True

    # 2. query-seeded graph.expand (seed_id absent) rejected as unsupported_operation
    res_qseed = mcp_driver.execute(
        {
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "mcp",
            "operation_id": "graph.expand",
            "operation_version": 1,
            "expected_native_sha256": "0" * 64,
            "queries": [{"id": "q1", "text": "search query"}],
            "arguments": {"depth": 1, "view": {"valid_as_of": 1700000000}},
            "warmup_per_query": 0,
            "timeout_ms": 1000,
        }
    )
    assert res_qseed["status"] == "blocked"
    assert res_qseed["error"]["kind"] == "unsupported_operation"

    # 3. locator & digestHex normalization in _translate_actuation_op
    digest_hex = "c" * 64
    op_whole = mcp_driver._translate_actuation_op(
        {
            "type": "put_derived_node",
            "record": {
                "kind": "doc",
                "body": "x",
                "source_id": "s1",
                "provenance": {
                    "artifact_revision_id": "art:1",
                    "source_version_id": "sv:1",
                    "source_revision_id": "art:0",
                    "source_locator": {"kind": "whole_body"},
                    "canonical_source_hash": {"algorithm": "sha256", "digestHex": digest_hex},
                },
            },
        }
    )
    assert op_whole["locator"] == {"type": "whole_body"}
    assert op_whole["canonical_source_hash"] == digest_hex

    op_bytes = mcp_driver._translate_actuation_op(
        {
            "type": "put_derived_edge",
            "record": {
                "kind": "links",
                "from": "a",
                "to": "b",
                "source_id": "s1",
                "provenance": {
                    "artifact_revision_id": "art:e1",
                    "source_version_id": "sv:1",
                    "source_revision_id": "art:0",
                    "source_locator": {
                        "kind": "utf8_bytes",
                        "start_inclusive": "2",
                        "end_exclusive": "9",
                    },
                    "canonical_source_hash": {"algorithm": "sha256", "digest_hex": digest_hex},
                },
            },
        }
    )
    assert op_bytes["locator"] == {
        "type": "utf8_bytes",
        "start_inclusive": 2,
        "end_exclusive": 9,
    }
    assert op_bytes["canonical_source_hash"] == digest_hex

    # 4. warmup_per_query > 0 without warmup_database_paths on engine.actuate refused
    srv, sha = _write_fake_mcp_server(tmp_path, "import sys\nsys.exit(0)\n")
    res_wu = mcp_driver.execute(
        _base_v2_request(
            srv,
            sha,
            tmp_path / "db.sqlite",
            "engine.actuate",
            warmup_per_query=1,
            queries=[
                {
                    "id": "q1",
                    "text": "act",
                    "op_payload": {"actuation": {"operation_id": "op1", "operations": []}},
                }
            ],
        )
    )
    assert res_wu["status"] == "blocked"
    assert res_wu["error"]["kind"] == "invalid_request"


def test_mcp_stdio_session_waits_for_eager_readiness_before_timed_calls(tmp_path: Path) -> None:
    """Slice 10 WS-5: _run_mcp_stdio_session polls untimed list_stores until ready (and fails fast on failed)."""
    log_file = tmp_path / "calls.jsonl"
    srv, sha = _write_fake_mcp_server(
        tmp_path,
        f"""
import json, sys
from pathlib import Path

cfg_path = sys.argv[sys.argv.index("--config") + 1]
cfg = json.loads(Path(cfg_path).read_text(encoding="utf-8"))
assert cfg["stores"]["default"]["eager"] is True
polls = 0

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({{"jsonrpc": "2.0", "id": msg["id"], "result": {{}}}}), flush=True)
    elif method == "tools/call":
        name = msg["params"]["name"]
        with Path({str(log_file)!r}).open("a", encoding="utf-8") as fh:
            fh.write(json.dumps({{"name": name}}) + "\\n")
        if name == "list_stores":
            polls += 1
            state = "opening" if polls == 1 else "ready"
            sc = {{"stores": [{{"name": "default", "readiness": state}}]}}
        elif name == "search":
            assert polls >= 2, "search called before store reached ready"
            sc = {{"results": [{{"id": "l:doc-1"}}]}}
        else:
            sc = {{}}
        print(json.dumps({{"jsonrpc": "2.0", "id": msg["id"], "result": {{"structuredContent": sc}}}}), flush=True)
""",
    )
    res = mcp_driver.execute(_base_v2_request(srv, sha, tmp_path / "db.sqlite", "engine.search"))
    assert res["status"] == "complete", res.get("error")
    assert res["samples"][0]["ids"] == ["l:doc-1"]
    calls = [json.loads(line)["name"] for line in log_file.read_text(encoding="utf-8").splitlines()]
    assert calls == ["list_stores", "list_stores", "search"]

    srv_fail, sha_fail = _write_fake_mcp_server(
        tmp_path,
        """
import json, sys

for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("method") == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
    elif msg.get("method") == "tools/call":
        name = msg["params"]["name"]
        assert name == "list_stores"
        sc = {"stores": [{"name": "default", "readiness": "failed"}]}
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"structuredContent": sc}}), flush=True)
""",
    )
    res_fail = mcp_driver.execute(
        _base_v2_request(srv_fail, sha_fail, tmp_path / "db.sqlite", "engine.search")
    )
    assert res_fail["status"] == "blocked"
    assert res_fail["error"]["kind"] == "driver_failure"
