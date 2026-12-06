"""Fixed read+write fathomdb-mcp driver for cross-SDK/MCP benchmark suites."""

from __future__ import annotations

import hashlib
import json
import platform
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

from experiments.sdk_drivers.python_driver import _peak_rss_bytes

SCHEMA_VERSION = "sdk.driver.v1"

# Governed 9-tool fathomdb-mcp surface (7 read + 2 opt-in write).
MCP_GOVERNED_TOOLS = (
    "list_stores",
    "use_store",
    "orient",
    "search",
    "fetch",
    "expand",
    "feedback",
    "actuate",
    "put_latest_state",
)

# Benchmark operation -> MCP tool mapping covering governed MCP capabilities.
_MCP_OPERATIONS: tuple[tuple[str, int, str], ...] = (
    ("engine.search_text_only", 1, "search"),
    ("engine.search", 1, "search"),
    ("engine.search_frozen", 1, "search"),
    ("engine.search_with_evidence", 1, "search"),
    ("read.get", 1, "fetch"),
    ("engine.resolve_evidence", 1, "fetch"),
    ("engine.resolve_evidence_many", 1, "fetch"),
    ("graph.neighbors", 1, "expand"),
    ("graph.expand", 1, "expand"),
    ("engine.resolve_graph_evidence", 1, "fetch"),
    ("engine.actuate", 1, "actuate"),
)

# Operations permanently forbidden on MCP by AC32-MCP-SAFETY-09.
MCP_UNSUPPORTED_OPERATIONS = frozenset(
    {
        "engine.erase_source",
        "engine.purge",
        "engine.backup",
        "engine.compact",
        "engine.write",
        "engine.write_with_options",
    }
)


def _file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _identity(native_sha256: str | None, *, sdk_version: str = "0.8.34") -> dict[str, Any]:
    return {
        "sdk_version": sdk_version,
        "runtime": f"python-{platform.python_version()}",
        "driver": "experiments/sdk_drivers/mcp_driver.py",
        "native_sha256": native_sha256,
        "platform": platform.system().lower(),
    }


def _normalize_ref(ref: str) -> str:
    if not ref or ref.startswith(("l:", "r:", "c:", "e:")):
        return ref
    return f"l:{ref}"


def _mcp_tool_args(
    tool: str,
    query: dict[str, Any],
    arguments: dict[str, Any],
    *,
    operation_id: str | None = None,
) -> dict[str, Any]:
    ref = _normalize_ref(str(query.get("text") or query.get("id") or ""))
    view = arguments.get("view") if isinstance(arguments.get("view"), dict) else {}
    as_of = view.get("valid_as_of")
    frozen_context = query.get("frozen_context") or arguments.get("frozen_context")

    if tool == "search":
        payload: dict[str, Any] = {
            "query": str(query.get("text", "")),
            "limit": int(arguments.get("limit", 10)),
        }
        mode = arguments.get("mode")
        if mode is None and operation_id == "engine.search_text_only":
            mode = "text"
        if mode is not None:
            payload["mode"] = str(mode)
        if frozen_context is not None:
            payload["frozen_context"] = str(frozen_context)
        else:
            freeze = arguments.get("freeze")
            if freeze is None and operation_id in {
                "engine.search_frozen",
                "engine.search_with_evidence",
            }:
                freeze = True
            if freeze is not None:
                payload["freeze"] = bool(freeze)
        if as_of is not None:
            payload["as_of"] = int(as_of)
        return payload

    if tool == "fetch":
        evidence_refs = query.get("evidence_refs") or arguments.get("evidence_refs")
        graph_evidence_refs = query.get("graph_evidence_refs") or arguments.get(
            "graph_evidence_refs"
        )
        if operation_id == "engine.resolve_graph_evidence" and graph_evidence_refs is None:
            raw_ref = query.get("text") or query.get("id")
            if raw_ref:
                graph_evidence_refs = [str(raw_ref)]
        elif (
            operation_id in {"engine.resolve_evidence", "engine.resolve_evidence_many"}
            and evidence_refs is None
            and graph_evidence_refs is None
        ):
            raw_ref = query.get("text") or query.get("id")
            if raw_ref:
                evidence_refs = [str(raw_ref)]

        if evidence_refs is not None or graph_evidence_refs is not None:
            payload = {}
            if frozen_context is not None:
                payload["frozen_context"] = str(frozen_context)
            if evidence_refs is not None:
                payload["evidence_refs"] = [str(r) for r in evidence_refs]
            if graph_evidence_refs is not None:
                payload["graph_evidence_refs"] = [str(r) for r in graph_evidence_refs]
            return payload

        payload = {"refs": [ref] if ref else []}
        if as_of is not None:
            payload["as_of"] = int(as_of)
        return payload

    if tool == "expand":
        payload = {"refs": [ref] if ref else [], "max_depth": int(arguments.get("depth", 1))}
        if frozen_context is not None:
            payload["frozen_context"] = str(frozen_context)
        elif as_of is not None:
            payload["as_of"] = int(as_of)
        if arguments.get("include_evidence_refs") is not None:
            payload["include_evidence_refs"] = bool(arguments["include_evidence_refs"])
        return payload

    return {k: v for k, v in arguments.items() if k != "view"}


def _extract_ids(reply: dict[str, Any]) -> list[str]:
    result = reply.get("result")
    if not isinstance(result, dict):
        return []
    structured = result.get("structuredContent")
    if not isinstance(structured, dict):
        return []
    for key in ("hits", "items", "records", "nodes", "targets", "results"):
        seq = structured.get(key)
        if isinstance(seq, list):
            out: list[str] = []
            for item in seq:
                if isinstance(item, dict):
                    if item.get("error") is not None:
                        continue
                    rid = item.get("id") or item.get("logical_id") or item.get("ref")
                    if isinstance(rid, str):
                        out.append(rid)
                elif isinstance(item, str):
                    out.append(item)
            return out
    return []


def _store_config(db_path: str, tool: str) -> dict[str, Any]:
    store_entry: dict[str, Any] = {"path": db_path}
    if tool in {"actuate", "put_latest_state"}:
        store_entry["allow_writes"] = True
        store_entry["scope"] = "bench"
    else:
        store_entry["allow_writes"] = False
    return {
        "stores": {"default": store_entry},
        "default_store": "default",
        "result_format": "structured",
    }


def _child_peak_rss_bytes(pid: int) -> int | None:
    if platform.system() == "Linux":
        try:
            status = Path(f"/proc/{pid}/status").read_text(encoding="ascii")
            for line in status.splitlines():
                if line.startswith("VmHWM:"):
                    fields = line.split()
                    if len(fields) == 3 and fields[2] == "kB" and fields[1].isdigit():
                        return int(fields[1]) * 1024
        except OSError:
            pass
    return _peak_rss_bytes()


def _run_mcp_stdio_session(
    mcp_bin: str,
    db_path: str,
    tool: str,
    queries: list[dict[str, Any]],
    arguments: dict[str, Any],
    warmup_per_query: int,
    *,
    operation_id: str | None = None,
) -> tuple[list[dict[str, Any]], int | None]:
    with tempfile.TemporaryDirectory(prefix="fathomdb-mcp-bench-") as tmp:
        cfg_path = Path(tmp) / "mcp-config.json"
        cfg_path.write_text(json.dumps(_store_config(db_path, tool)), encoding="utf-8")
        proc = subprocess.Popen(
            [mcp_bin, "--config", str(cfg_path)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        assert proc.stdin is not None and proc.stdout is not None
        try:
            def _send(msg: dict[str, Any], *, expect_reply: bool = True) -> dict[str, Any] | None:
                proc.stdin.write(json.dumps(msg) + "\n")
                proc.stdin.flush()
                if not expect_reply:
                    return None
                line = proc.stdout.readline()
                if not line:
                    raise RuntimeError("fathomdb-mcp closed stdout unexpectedly")
                reply = json.loads(line)
                if "error" in reply:
                    raise RuntimeError(f"MCP JSON-RPC error: {reply['error']}")
                if isinstance(reply.get("result"), dict) and reply["result"].get("isError"):
                    raise RuntimeError(f"MCP tool error: {reply['result']}")
                return reply

            _send(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {},
                        "clientInfo": {"name": "fathomdb-bench", "version": "0.8.35"},
                    },
                }
            )
            _send({"jsonrpc": "2.0", "method": "notifications/initialized"}, expect_reply=False)

            req_id = 2
            samples: list[dict[str, Any]] = []
            for query in queries:
                tool_args = _mcp_tool_args(
                    tool, query, arguments, operation_id=operation_id
                )
                for _ in range(warmup_per_query):
                    _send(
                        {
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "method": "tools/call",
                            "params": {"name": tool, "arguments": tool_args},
                        }
                    )
                    req_id += 1
                started = time.perf_counter_ns()
                reply = _send(
                    {
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": "tools/call",
                        "params": {"name": tool, "arguments": tool_args},
                    }
                )
                elapsed = time.perf_counter_ns() - started
                req_id += 1
                samples.append(
                    {
                        "query_id": query.get("id", "q"),
                        "elapsed_ns": int(elapsed),
                        "ids": _extract_ids(reply or {}),
                    }
                )
            child_rss = _child_peak_rss_bytes(proc.pid)
            return samples, child_rss
        finally:
            proc.terminate()
            proc.wait(timeout=5)


def execute(request: object, *, mcp_client: Any | None = None) -> dict[str, Any]:
    """Execute one fixed MCP benchmark protocol request."""
    raw = request if isinstance(request, dict) else {}
    op_id = raw.get("operation_id")
    op_ver = raw.get("operation_version", 1)
    arguments = raw.get("arguments") if isinstance(raw.get("arguments"), dict) else {}
    sdk_version = str(raw.get("sdk_version") or "0.8.34")
    mcp_bin = raw.get("mcp_bin") if isinstance(raw.get("mcp_bin"), str) else shutil.which("fathomdb-mcp")
    native_sha = (
        _file_sha256(Path(mcp_bin).resolve())
        if mcp_bin and Path(mcp_bin).is_file()
        else None
    )
    response: dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "status": "blocked",
        "sdk": "mcp",
        "operation_id": op_id,
        "operation_version": op_ver,
        "identity": _identity(native_sha, sdk_version=sdk_version),
        "effective_options": arguments,
        "governed_tools": list(MCP_GOVERNED_TOOLS),
    }
    if raw.get("schema_version") != SCHEMA_VERSION:
        response["error"] = {"kind": "invalid_request"}
        return response
    mode = raw.get("mode")
    if mode == "capabilities":
        response.update(
            status="complete",
            operations=[
                {"operation_id": oid, "operation_version": ver}
                for oid, ver, _ in _MCP_OPERATIONS
            ],
            mcp_tools={oid: tool for oid, _, tool in _MCP_OPERATIONS},
            unsupported_operations=sorted(MCP_UNSUPPORTED_OPERATIONS),
        )
        return response
    if mode != "run-repetition":
        response["error"] = {"kind": "invalid_request"}
        return response
    op_map = {oid: tool for oid, _, tool in _MCP_OPERATIONS}
    if op_id in MCP_UNSUPPORTED_OPERATIONS or op_id not in op_map:
        response["error"] = {"kind": "unsupported_operation", "operation_id": str(op_id)}
        return response
    expected_sha = raw.get("expected_native_sha256")
    if mcp_client is None and expected_sha and native_sha != expected_sha:
        response["error"] = {"kind": "native_sha256_mismatch"}
        return response
    try:
        if mcp_client is not None:
            samples = mcp_client.run_repetition(raw)
            peak_rss = _peak_rss_bytes()
        else:
            db_path = raw.get("database_path")
            if not mcp_bin or not isinstance(db_path, str):
                response["error"] = {"kind": "mcp_binary_unavailable"}
                return response
            samples, peak_rss = _run_mcp_stdio_session(
                mcp_bin,
                db_path,
                op_map[op_id],
                list(raw.get("queries", [])),
                arguments,
                int(raw.get("warmup_per_query", 0)),
                operation_id=op_id,
            )
    except Exception as exc:
        response["error"] = {"kind": "driver_failure", "message": str(exc)}
        return response
    response.update(status="complete", samples=samples)
    if peak_rss is not None:
        response["resources"] = {"driver_peak_rss_bytes": peak_rss}
    return response


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 1:
        print(json.dumps({"schema_version": SCHEMA_VERSION, "status": "blocked", "error": {"kind": "invalid_request"}}))
        return 0
    try:
        request = json.loads(Path(args[0]).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        print(json.dumps({"schema_version": SCHEMA_VERSION, "status": "blocked", "error": {"kind": "invalid_request"}}))
        return 0
    result = execute(request)
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
