"""Fixed read+write fathomdb-mcp driver for cross-SDK/MCP benchmark suites."""

from __future__ import annotations

import hashlib
import json
import platform
import re
import select
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path
from typing import Any

from experiments.sdk_drivers.python_driver import _peak_rss_bytes

SCHEMA_VERSION = "sdk.driver.v1"
SCHEMA_VERSION_V2 = "sdk.driver.v2"

_QUERY_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$")
_CALLER_OP_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$")
_V2_ONLY_REQUEST_FIELDS = frozenset(
    {"scope_policy", "query_database_paths", "warmup_database_paths", "per_query_open"}
)
_V2_ONLY_QUERY_FIELDS = frozenset({"seed_id", "op_payload"})
_RECEIPT_OPS = frozenset(
    {
        "engine.actuate",
        "engine.resolve_evidence",
        "engine.resolve_evidence_many",
        "engine.resolve_graph_evidence",
    }
)
_DIRECTION_MAP = {
    "outgoing": "out",
    "incoming": "in",
    "both": "both",
    "out": "out",
    "in": "in",
}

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

# Operations permanently forbidden or unsupported on MCP (BT-R12 / AC32-MCP-SAFETY-09).
MCP_UNSUPPORTED_OPERATIONS = frozenset(
    {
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
)


class DriverRefusal(Exception):
    """Typed preflight, protocol, or MCP tool refusal."""

    def __init__(
        self, kind: str, *, fields: dict[str, Any] | None = None, message: str | None = None
    ) -> None:
        self.kind = kind
        self.fields = fields or {}
        super().__init__(message or kind)


def _file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _identity(native_sha256: str | None, *, sdk_version: str = "0.8.36") -> dict[str, Any]:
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


def _contains_scope_key(obj: Any) -> bool:
    if isinstance(obj, dict):
        if "scope" in obj:
            return True
        return any(_contains_scope_key(v) for v in obj.values())
    if isinstance(obj, list):
        return any(_contains_scope_key(item) for item in obj)
    return False


def _parse_u64(value: Any, *, field_name: str = "u64") -> int:
    if isinstance(value, bool):
        raise DriverRefusal("invalid_request", message=f"{field_name} must be an integer")
    if isinstance(value, int):
        if value < 0:
            raise DriverRefusal("invalid_request", message=f"{field_name} must be non-negative")
        return value
    if isinstance(value, str) and value.isdigit():
        return int(value)
    raise DriverRefusal("invalid_request", message=f"invalid {field_name}")


def _extract_canonical_hash(value: Any) -> Any:
    if isinstance(value, dict):
        if isinstance(value.get("digest_hex"), str):
            return value["digest_hex"]
        if isinstance(value.get("digestHex"), str):
            return value["digestHex"]
    return value


def _normalize_mcp_locator(loc: Any) -> Any:
    if not isinstance(loc, dict):
        return loc
    loc_type = loc.get("type") or loc.get("kind")
    if loc_type == "whole_body":
        return {"type": "whole_body"}
    if loc_type == "utf8_bytes":
        start = loc.get("start_inclusive")
        if start is None:
            start = loc.get("startInclusive")
        end = loc.get("end_exclusive")
        if end is None:
            end = loc.get("endExclusive")
        return {
            "type": "utf8_bytes",
            "start_inclusive": int(_parse_u64(start, field_name="locator.start_inclusive")),
            "end_exclusive": int(_parse_u64(end, field_name="locator.end_exclusive")),
        }
    return loc


def _translate_actuation_op(op_raw: dict[str, Any]) -> dict[str, Any]:
    if _contains_scope_key(op_raw):
        raise DriverRefusal("scope_violation")
    if "op" in op_raw and "type" not in op_raw:
        return dict(op_raw)
    op_type = op_raw.get("type")
    if not isinstance(op_type, str) or not op_type:
        raise DriverRefusal("invalid_request", message="actuation operation missing type/op")

    if op_type in {"put_canonical_node", "put_derived_node"}:
        rec = op_raw.get("record") if isinstance(op_raw.get("record"), dict) else op_raw
        prov = rec.get("provenance") if isinstance(rec.get("provenance"), dict) else {}
        out: dict[str, Any] = {"op": op_type}
        for key in (
            "kind",
            "body",
            "source_id",
            "logical_id",
            "state",
            "reason",
            "valid_from",
            "valid_until",
            "properties",
        ):
            if key in rec and rec[key] is not None:
                out[key] = rec[key]
        for key in (
            "artifact_revision_id",
            "source_version_id",
            "source_revision_id",
            "canonical_source_hash",
            "locator",
        ):
            val = rec.get(key) if key in rec else prov.get(key)
            if val is not None:
                if key == "canonical_source_hash":
                    val = _extract_canonical_hash(val)
                elif key == "locator":
                    val = _normalize_mcp_locator(val)
                out[key] = val
        if "locator" not in out:
            loc = rec.get("source_locator") if "source_locator" in rec else prov.get("source_locator")
            if loc is not None:
                out["locator"] = _normalize_mcp_locator(loc)
        return out

    if op_type == "put_derived_edge":
        edge = (
            op_raw.get("edge")
            if isinstance(op_raw.get("edge"), dict)
            else (op_raw.get("record") if isinstance(op_raw.get("record"), dict) else op_raw)
        )
        prov = edge.get("provenance") if isinstance(edge.get("provenance"), dict) else {}
        out = {"op": op_type}
        for key in (
            "kind",
            "from",
            "to",
            "source_id",
            "logical_id",
            "body",
            "t_valid",
            "t_invalid",
            "confidence",
            "extractor_model_id",
            "temporal_fallback",
            "properties",
        ):
            if key in edge and edge[key] is not None:
                out[key] = edge[key]
        for key in (
            "artifact_revision_id",
            "source_version_id",
            "source_revision_id",
            "canonical_source_hash",
            "locator",
        ):
            val = edge.get(key) if key in edge else prov.get(key)
            if val is not None:
                if key == "canonical_source_hash":
                    val = _extract_canonical_hash(val)
                elif key == "locator":
                    val = _normalize_mcp_locator(val)
                out[key] = val
        if "locator" not in out:
            loc = edge.get("source_locator") if "source_locator" in edge else prov.get("source_locator")
            if loc is not None:
                out["locator"] = _normalize_mcp_locator(loc)
        return out

    if op_type == "register_source_dependency":
        dep = op_raw.get("dependency") if isinstance(op_raw.get("dependency"), dict) else op_raw
        out = {"op": op_type}
        for key in ("dependency_id", "source_revision_id", "derived_revision_id"):
            if key in dep and dep[key] is not None:
                out[key] = dep[key]
        return out

    if op_type == "transition_lifecycle":
        tr = op_raw.get("transition") if isinstance(op_raw.get("transition"), dict) else op_raw
        out = {"op": op_type}
        for key in ("logical_id", "expected_current_revision_id", "to_state", "reason"):
            if key in tr and tr[key] is not None:
                out[key] = tr[key]
        return out

    if op_type == "put_latest_state":
        ls = op_raw.get("latest_state") if isinstance(op_raw.get("latest_state"), dict) else op_raw
        out = {"op": op_type}
        for key in ("collection", "record_key", "payload_json"):
            if key in ls and ls[key] is not None:
                out[key] = ls[key]
        return out

    raise DriverRefusal("unsupported_operation", message=f"unsupported actuation op {op_type}")


def _synthesize_actuation_op_id(base_id: str, query_id: str, tag: str) -> str:
    raw = f"bench-{base_id}-{query_id}-{tag}-{uuid.uuid4().hex[:8]}"
    cleaned = re.sub(r"[^A-Za-z0-9._:-]", "_", raw)
    if not cleaned or not cleaned[0].isalnum() or cleaned.startswith("_fdb:"):
        cleaned = f"b{cleaned}"
    candidate = cleaned[:128]
    if _CALLER_OP_ID_RE.fullmatch(candidate) is None or candidate.startswith("_fdb:"):
        raise DriverRefusal("invalid_request", message="failed to synthesize operation_id")
    return candidate


def _translate_actuation_args(
    query: dict[str, Any],
    *,
    call_tag: str = "t0",
) -> dict[str, Any]:
    op_payload = query.get("op_payload")
    if not isinstance(op_payload, dict) or not isinstance(op_payload.get("actuation"), dict):
        raise DriverRefusal("invalid_request", message="engine.actuate requires op_payload.actuation")
    raw_act = op_payload["actuation"]
    if _contains_scope_key(raw_act):
        raise DriverRefusal("scope_violation")
    raw_ops = raw_act.get("operations")
    if not isinstance(raw_ops, list) or not (1 <= len(raw_ops) <= 128):
        raise DriverRefusal("invalid_request", message="actuation.operations must have 1..=128 items")
    flat_ops = [_translate_actuation_op(item if isinstance(item, dict) else {}) for item in raw_ops]
    base_op_id = str(raw_act.get("operation_id") or "act")
    qid = str(query.get("id") or "q")
    args: dict[str, Any] = {
        "operation_id": _synthesize_actuation_op_id(base_op_id, qid, call_tag),
        "operations": flat_ops,
    }
    if raw_act.get("decision_policy_id") is not None:
        args["decision_policy_id"] = str(raw_act["decision_policy_id"])
    if raw_act.get("expected_write_boundary") is not None:
        args["expected_write_boundary"] = _parse_u64(
            raw_act["expected_write_boundary"], field_name="expected_write_boundary"
        )
    return args


def _mcp_tool_args(
    tool: str,
    query: dict[str, Any],
    arguments: dict[str, Any],
    *,
    operation_id: str | None = None,
) -> dict[str, Any]:
    ref = _normalize_ref(str(query.get("seed_id") or query.get("text") or query.get("id") or ""))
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
        elif mode is None and arguments.get("use_default_embedder") is True:
            mode = "hybrid"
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
        if operation_id == "graph.expand" and not query.get("seed_id"):
            raise DriverRefusal(
                "unsupported_operation",
                message="MCP graph.expand requires seed_id",
            )
        for unsupported_key in ("edge_predicates", "target_predicates", "as_of_write_cursor"):
            if arguments.get(unsupported_key) is not None:
                raise DriverRefusal(
                    "unsupported_operation",
                    message=f"MCP expand does not support {unsupported_key}",
                )
        if arguments.get("limit") is not None:
            limit_val = arguments["limit"]
            if isinstance(limit_val, bool) or not isinstance(limit_val, int) or limit_val < 1:
                raise DriverRefusal("invalid_request", message="expand limit must be >= 1")
            if limit_val > 50:
                raise DriverRefusal(
                    "unsupported_operation",
                    message="MCP expand supports limit <= 50",
                )
        depth_val = arguments.get("depth", 1)
        if isinstance(depth_val, bool) or not isinstance(depth_val, int) or not (0 <= depth_val <= 3):
            raise DriverRefusal("invalid_request", message="expand depth must be 0..=3")

        payload = {"refs": [ref] if ref else [], "max_depth": int(depth_val)}
        if arguments.get("direction") is not None:
            mapped_dir = _DIRECTION_MAP.get(str(arguments["direction"]))
            if mapped_dir is None:
                raise DriverRefusal("invalid_request", message="invalid expand direction")
            payload["direction"] = mapped_dir
        if arguments.get("limit") is not None:
            payload["limit"] = int(arguments["limit"])
        if arguments.get("edge_kinds") is not None:
            payload["edge_kinds"] = [str(k) for k in arguments["edge_kinds"]]
        if arguments.get("target_kinds") is not None:
            payload["target_kinds"] = [str(k) for k in arguments["target_kinds"]]
        if frozen_context is not None:
            payload["frozen_context"] = str(frozen_context)
        elif as_of is not None:
            payload["as_of"] = int(as_of)
        include_ev = arguments.get("include_evidence")
        if include_ev is None:
            include_ev = arguments.get("include_evidence_refs")
        if include_ev is not None:
            payload["include_evidence_refs"] = bool(include_ev)
        return payload

    if tool == "actuate":
        return _translate_actuation_args(query)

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


def _canonical_receipt(operation_id: str, reply: dict[str, Any]) -> dict[str, Any]:
    result = reply.get("result") if isinstance(reply.get("result"), dict) else {}
    structured = result.get("structuredContent")
    if not isinstance(structured, dict):
        raise DriverRefusal("driver_failure", message="missing structuredContent for receipt")
    if operation_id == "engine.actuate":
        return {
            "outcome": str(structured.get("outcome", "")),
            "affected_revision_count": len(structured.get("affected_revision_ids") or []),
        }
    if operation_id in {
        "engine.resolve_evidence",
        "engine.resolve_evidence_many",
        "engine.resolve_graph_evidence",
    }:
        items = structured.get("items")
        if not isinstance(items, list):
            raise DriverRefusal("driver_failure", message="missing FetchOutput items")
        pairs: list[list[str]] = []
        for item in items:
            if not isinstance(item, dict) or item.get("error") is not None:
                continue
            rec = item.get("record")
            if isinstance(rec, dict):
                art = rec.get("artifact_revision_id")
                src = rec.get("source_id")
                if isinstance(art, str) and isinstance(src, str):
                    pairs.append([art, src])
        pairs.sort()
        return {"pairs": pairs}
    raise DriverRefusal("unsupported_operation")


def _store_config(
    db_path: str,
    tool: str,
    *,
    use_default_embedder: bool = False,
    scope: str | None = None,
) -> dict[str, Any]:
    store_entry: dict[str, Any] = {"path": db_path, "eager": True}
    if tool in {"actuate", "put_latest_state"}:
        store_entry["allow_writes"] = True
        store_entry["scope"] = scope if scope is not None else "bench"
    else:
        store_entry["allow_writes"] = False
        if scope is not None:
            store_entry["scope"] = scope
    cfg: dict[str, Any] = {
        "stores": {"default": store_entry},
        "default_store": "default",
        "result_format": "structured",
    }
    if use_default_embedder:
        cfg["search_mode"] = "hybrid"
        cfg["use_default_embedder"] = True
    return cfg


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


def _extract_mcp_tool_error(result: dict[str, Any]) -> DriverRefusal:
    structured = result.get("structuredContent")
    err_obj: dict[str, Any] | None = None
    if isinstance(structured, dict) and isinstance(structured.get("error"), dict):
        err_obj = structured["error"]
    else:
        content = result.get("content")
        if isinstance(content, list) and content and isinstance(content[0], dict):
            text = content[0].get("text")
            if isinstance(text, str):
                try:
                    parsed = json.loads(text)
                    if isinstance(parsed, dict) and isinstance(parsed.get("error"), dict):
                        err_obj = parsed["error"]
                except json.JSONDecodeError:
                    pass
    if err_obj is not None:
        code = err_obj.get("code")
        err_class = err_obj.get("class")
        kind = str(code or err_class or "mcp_tool_error")
        fields: dict[str, Any] = {}
        if isinstance(err_class, str):
            fields["class"] = err_class
        if isinstance(code, str):
            fields["code"] = code
        return DriverRefusal(kind, fields=fields)
    return DriverRefusal("mcp_tool_error")


def _readline_with_deadline(proc: subprocess.Popen[str], deadline: float | None) -> str:
    assert proc.stdout is not None
    if deadline is not None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise DriverRefusal("timeout")
        try:
            ready, _, _ = select.select([proc.stdout], [], [], remaining)
        except (OSError, ValueError):
            ready = [proc.stdout]
        if not ready:
            raise DriverRefusal("timeout")
    return proc.stdout.readline()


def _open_mcp_process(
    mcp_bin: str,
    db_path: str,
    tool: str,
    *,
    use_default_embedder: bool = False,
    scope: str | None = None,
    timeout_ms: int | None = None,
) -> tuple[tempfile.TemporaryDirectory[str], subprocess.Popen[str], Any]:
    tmp = tempfile.TemporaryDirectory(prefix="fathomdb-mcp-bench-")
    cfg_path = Path(tmp.name) / "mcp-config.json"
    cfg_path.write_text(
        json.dumps(
            _store_config(
                db_path,
                tool,
                use_default_embedder=use_default_embedder,
                scope=scope,
            )
        ),
        encoding="utf-8",
    )
    proc = subprocess.Popen(
        [mcp_bin, "--config", str(cfg_path)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdin is not None and proc.stdout is not None

    def _send(msg: dict[str, Any], *, expect_reply: bool = True) -> dict[str, Any] | None:
        deadline = (
            time.monotonic() + (timeout_ms / 1000.0)
            if timeout_ms is not None and timeout_ms > 0
            else None
        )
        proc.stdin.write(json.dumps(msg) + "\n")
        proc.stdin.flush()
        if not expect_reply:
            return None
        line = _readline_with_deadline(proc, deadline)
        if not line:
            raise DriverRefusal("driver_failure", message="fathomdb-mcp closed stdout unexpectedly")
        reply = json.loads(line)
        if "error" in reply:
            raise DriverRefusal("driver_failure", message=f"MCP JSON-RPC error: {reply['error']}")
        if isinstance(reply.get("result"), dict) and reply["result"].get("isError"):
            raise _extract_mcp_tool_error(reply["result"])
        return reply

    _send(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "fathomdb-bench", "version": "0.8.36"},
            },
        }
    )
    _send({"jsonrpc": "2.0", "method": "notifications/initialized"}, expect_reply=False)
    return tmp, proc, _send


def _close_mcp_process(tmp: tempfile.TemporaryDirectory[str], proc: subprocess.Popen[str]) -> None:
    try:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
    finally:
        tmp.cleanup()


def _prepare_session_query(
    send_fn: Any,
    operation_id: str,
    query: dict[str, Any],
    arguments: dict[str, Any],
    req_id: int,
) -> tuple[dict[str, Any], int]:
    """Mint session-local frozen_context / evidence_refs outside the timer when needed."""
    has_frozen = bool(query.get("frozen_context") or arguments.get("frozen_context"))
    has_ev = bool(query.get("evidence_refs") or arguments.get("evidence_refs"))
    has_gev = bool(query.get("graph_evidence_refs") or arguments.get("graph_evidence_refs"))

    if operation_id == "engine.search_frozen" and not has_frozen:
        setup_args = _mcp_tool_args(
            "search", query, {**arguments, "freeze": True}, operation_id="engine.search_frozen"
        )
        reply = send_fn(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": "search", "arguments": setup_args},
            }
        )
        req_id += 1
        structured = (reply or {}).get("result", {}).get("structuredContent", {})
        fc = structured.get("frozen_context") if isinstance(structured, dict) else None
        if not isinstance(fc, str) or not fc:
            raise DriverRefusal("invalid_fixture", message="search(freeze=true) produced no frozen_context")
        return {**query, "frozen_context": fc}, req_id

    if operation_id in {"engine.resolve_evidence", "engine.resolve_evidence_many"} and not (
        has_frozen and has_ev
    ):
        setup_args = _mcp_tool_args(
            "search", query, {**arguments, "freeze": True}, operation_id="engine.search_with_evidence"
        )
        reply = send_fn(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": "search", "arguments": setup_args},
            }
        )
        req_id += 1
        structured = (reply or {}).get("result", {}).get("structuredContent", {})
        fc = structured.get("frozen_context") if isinstance(structured, dict) else None
        hits = structured.get("results") if isinstance(structured, dict) else None
        if hits is None and isinstance(structured, dict):
            hits = structured.get("hits")
        refs = [
            h["evidence_ref"]
            for h in (hits or [])
            if isinstance(h, dict) and isinstance(h.get("evidence_ref"), str) and h["evidence_ref"]
        ]
        if not isinstance(fc, str) or not fc or not refs:
            raise DriverRefusal(
                "invalid_fixture", message="search(freeze=true) produced 0 evidence_refs"
            )
        chosen = [refs[0]] if operation_id == "engine.resolve_evidence" else refs
        return {**query, "frozen_context": fc, "evidence_refs": chosen}, req_id

    if operation_id == "engine.resolve_graph_evidence" and not (has_frozen and has_gev):
        setup_args = _mcp_tool_args(
            "expand",
            query,
            {**arguments, "include_evidence_refs": True},
            operation_id="engine.resolve_graph_evidence",
        )
        reply = send_fn(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": "expand", "arguments": setup_args},
            }
        )
        req_id += 1
        structured = (reply or {}).get("result", {}).get("structuredContent", {})
        fc = structured.get("frozen_context") if isinstance(structured, dict) else None
        targets = structured.get("targets") if isinstance(structured, dict) else None
        grefs = [
            t["graph_evidence_ref"]
            for t in (targets or [])
            if isinstance(t, dict)
            and isinstance(t.get("graph_evidence_ref"), str)
            and t["graph_evidence_ref"]
        ]
        if not isinstance(fc, str) or not fc or not grefs:
            raise DriverRefusal(
                "invalid_fixture",
                message="expand(include_evidence_refs=true) produced 0 graph_evidence_refs",
            )
        return {**query, "frozen_context": fc, "graph_evidence_refs": [grefs[0]]}, req_id

    return query, req_id


def _run_actuate_isolated_sessions(
    mcp_bin: str,
    database_path: str,
    queries: list[dict[str, Any]],
    warmup_per_query: int,
    *,
    query_database_paths: dict[str, str] | None,
    warmup_database_paths: dict[str, list[str]] | None,
    use_default_embedder: bool,
    scope: str | None,
    timeout_ms: int | None,
) -> tuple[list[dict[str, Any]], int | None]:
    samples: list[dict[str, Any]] = []
    max_rss: int | None = None

    for query in queries:
        qid = str(query.get("id", "q"))
        w_paths = (warmup_database_paths or {}).get(qid, [])
        for w_idx, w_db in enumerate(w_paths):
            w_args = _translate_actuation_args(query, call_tag=f"w{w_idx}")
            tmp, proc, send_fn = _open_mcp_process(
                mcp_bin,
                w_db,
                "actuate",
                use_default_embedder=use_default_embedder,
                scope=scope,
                timeout_ms=timeout_ms,
            )
            try:
                w_req_id = _wait_for_store_ready(
                    send_fn, 2, store_name="default", timeout_ms=timeout_ms
                )
                send_fn(
                    {
                        "jsonrpc": "2.0",
                        "id": w_req_id,
                        "method": "tools/call",
                        "params": {"name": "actuate", "arguments": w_args},
                    }
                )
                rss = _child_peak_rss_bytes(proc.pid)
                if rss is not None and (max_rss is None or rss > max_rss):
                    max_rss = rss
            finally:
                _close_mcp_process(tmp, proc)

        q_db = (query_database_paths or {}).get(qid, database_path)
        t_args = _translate_actuation_args(query, call_tag="t0")
        tmp, proc, send_fn = _open_mcp_process(
            mcp_bin,
            q_db,
            "actuate",
            use_default_embedder=use_default_embedder,
            scope=scope,
            timeout_ms=timeout_ms,
        )
        try:
            q_req_id = _wait_for_store_ready(
                send_fn, 2, store_name="default", timeout_ms=timeout_ms
            )
            if not w_paths and warmup_per_query > 0:
                for w_idx in range(warmup_per_query):
                    wu_args = _translate_actuation_args(query, call_tag=f"wu{w_idx}")
                    send_fn(
                        {
                            "jsonrpc": "2.0",
                            "id": q_req_id,
                            "method": "tools/call",
                            "params": {"name": "actuate", "arguments": wu_args},
                        }
                    )
                    q_req_id += 1
            started = time.perf_counter_ns()
            reply = send_fn(
                {
                    "jsonrpc": "2.0",
                    "id": q_req_id,
                    "method": "tools/call",
                    "params": {"name": "actuate", "arguments": t_args},
                }
            )
            elapsed = time.perf_counter_ns() - started
            rss = _child_peak_rss_bytes(proc.pid)
            if rss is not None and (max_rss is None or rss > max_rss):
                max_rss = rss
            samples.append(
                {
                    "query_id": qid,
                    "elapsed_ns": int(elapsed),
                    "ids": [],
                    "receipt": _canonical_receipt("engine.actuate", reply or {}),
                }
            )
        finally:
            _close_mcp_process(tmp, proc)

    return samples, max_rss


def _wait_for_store_ready(
    send_fn: Any,
    req_id: int,
    *,
    store_name: str = "default",
    timeout_ms: int | None = None,
) -> int:
    """Poll untimed ``list_stores`` until ``store_name`` reports ``ready``."""
    budget_s = (timeout_ms / 1000.0) if (timeout_ms is not None and timeout_ms > 0) else 60.0
    deadline = time.monotonic() + budget_s
    while True:
        reply = send_fn(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": "list_stores", "arguments": {}},
            }
        )
        req_id += 1
        structured = (reply or {}).get("result", {}).get("structuredContent", {})
        stores = structured.get("stores") if isinstance(structured, dict) else None
        readiness: str | None = None
        if isinstance(stores, list):
            for entry in stores:
                if isinstance(entry, dict) and entry.get("name") == store_name:
                    val = entry.get("readiness")
                    if isinstance(val, str):
                        readiness = val
                    break
        if readiness == "ready":
            return req_id
        if readiness == "failed":
            raise DriverRefusal(
                "driver_failure",
                message=f"MCP store {store_name!r} failed eager open",
            )
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise DriverRefusal("timeout")
        time.sleep(min(0.01, remaining))


def _run_mcp_stdio_session(
    mcp_bin: str,
    db_path: str,
    tool: str,
    queries: list[dict[str, Any]],
    arguments: dict[str, Any],
    warmup_per_query: int,
    *,
    operation_id: str | None = None,
    use_default_embedder: bool = False,
    scope: str | None = None,
    timeout_ms: int | None = None,
) -> tuple[list[dict[str, Any]], int | None]:
    tmp, proc, send_fn = _open_mcp_process(
        mcp_bin,
        db_path,
        tool,
        use_default_embedder=use_default_embedder,
        scope=scope,
        timeout_ms=timeout_ms,
    )
    try:
        req_id = _wait_for_store_ready(
            send_fn, 2, store_name="default", timeout_ms=timeout_ms
        )
        samples: list[dict[str, Any]] = []
        for query in queries:
            prepared_query, req_id = _prepare_session_query(
                send_fn, str(operation_id or ""), query, arguments, req_id
            )
            tool_args = _mcp_tool_args(
                tool, prepared_query, arguments, operation_id=operation_id
            )
            for _ in range(warmup_per_query):
                send_fn(
                    {
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": "tools/call",
                        "params": {"name": tool, "arguments": tool_args},
                    }
                )
                req_id += 1
            started = time.perf_counter_ns()
            reply = send_fn(
                {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "method": "tools/call",
                    "params": {"name": tool, "arguments": tool_args},
                }
            )
            elapsed = time.perf_counter_ns() - started
            req_id += 1
            if operation_id in _RECEIPT_OPS:
                samples.append(
                    {
                        "query_id": query.get("id", "q"),
                        "elapsed_ns": int(elapsed),
                        "ids": [],
                        "receipt": _canonical_receipt(str(operation_id), reply or {}),
                    }
                )
            else:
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
        _close_mcp_process(tmp, proc)


def _validate_scope_policy(value: object) -> str | None:
    if value == "unscoped":
        return None
    if (
        isinstance(value, dict)
        and set(value) == {"scoped"}
        and isinstance(value["scoped"], str)
        and value["scoped"]
    ):
        return value["scoped"]
    raise DriverRefusal("invalid_request")


def execute(request: object, *, mcp_client: Any | None = None) -> dict[str, Any]:
    """Execute one fixed MCP benchmark protocol request."""
    raw = request if isinstance(request, dict) else {}
    req_schema = raw.get("schema_version")
    is_v2 = req_schema == SCHEMA_VERSION_V2
    resp_schema = SCHEMA_VERSION_V2 if is_v2 else SCHEMA_VERSION
    op_id = raw.get("operation_id")
    op_ver = raw.get("operation_version", 1)
    arguments = raw.get("arguments") if isinstance(raw.get("arguments"), dict) else {}
    sdk_version = str(raw.get("sdk_version") or "0.8.36")
    mcp_bin = raw.get("mcp_bin") if isinstance(raw.get("mcp_bin"), str) else shutil.which("fathomdb-mcp")
    native_sha = (
        _file_sha256(Path(mcp_bin).resolve())
        if mcp_bin and Path(mcp_bin).is_file()
        else None
    )
    response: dict[str, Any] = {
        "schema_version": resp_schema,
        "status": "blocked",
        "sdk": "mcp",
        "operation_id": op_id,
        "operation_version": op_ver,
        "identity": _identity(native_sha, sdk_version=sdk_version),
        "effective_options": arguments,
        "governed_tools": list(MCP_GOVERNED_TOOLS),
    }

    if req_schema not in {SCHEMA_VERSION, SCHEMA_VERSION_V2}:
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

    if not is_v2 and any(field in raw for field in _V2_ONLY_REQUEST_FIELDS):
        response["error"] = {"kind": "invalid_request"}
        return response

    if is_v2:
        if raw.get("sdk") != "mcp":
            response["error"] = {"kind": "invalid_request"}
            return response
    elif "sdk" in raw and raw.get("sdk") != "mcp":
        response["error"] = {"kind": "invalid_request"}
        return response

    op_map = {oid: tool for oid, _, tool in _MCP_OPERATIONS}
    if op_id in MCP_UNSUPPORTED_OPERATIONS or op_id not in op_map:
        response["error"] = {"kind": "unsupported_operation", "operation_id": str(op_id)}
        return response

    expected_sha = raw.get("expected_native_sha256")
    if is_v2 and (not isinstance(expected_sha, str) or not expected_sha):
        response["error"] = {"kind": "invalid_request"}
        return response

    queries = raw.get("queries")
    if not isinstance(queries, list) or (is_v2 and not queries):
        response["error"] = {"kind": "invalid_request"}
        return response

    seen_qids: set[str] = set()
    for query in queries:
        if not isinstance(query, dict):
            response["error"] = {"kind": "invalid_request"}
            return response
        if not is_v2 and any(field in query for field in _V2_ONLY_QUERY_FIELDS):
            response["error"] = {"kind": "invalid_request"}
            return response
        if is_v2:
            qid = query.get("id")
            if (
                not isinstance(qid, str)
                or _QUERY_ID_RE.fullmatch(qid) is None
                or qid in seen_qids
            ):
                response["error"] = {"kind": "invalid_request"}
                return response
            seen_qids.add(qid)

    warmup_raw = raw.get("warmup_per_query", 0)
    if (
        isinstance(warmup_raw, bool)
        or not isinstance(warmup_raw, int)
        or warmup_raw < 0
        or (is_v2 and warmup_raw > 1000)
    ):
        response["error"] = {"kind": "invalid_request"}
        return response

    timeout_raw = raw.get("timeout_ms")
    if is_v2:
        if isinstance(timeout_raw, bool) or not isinstance(timeout_raw, int) or timeout_raw <= 0:
            response["error"] = {"kind": "invalid_request"}
            return response
        timeout_ms: int | None = timeout_raw
    elif timeout_raw is not None:
        if isinstance(timeout_raw, bool) or not isinstance(timeout_raw, int) or timeout_raw <= 0:
            response["error"] = {"kind": "invalid_request"}
            return response
        timeout_ms = timeout_raw
    else:
        timeout_ms = None

    try:
        scope = _validate_scope_policy(raw["scope_policy"]) if is_v2 and "scope_policy" in raw else None
        tool = op_map[op_id]
        if op_id == "engine.actuate" and warmup_raw > 0:
            w_map = raw.get("warmup_database_paths")
            if not isinstance(w_map, dict) or any(
                not isinstance(w_map.get(q["id"]), list) or len(w_map.get(q["id"], [])) < warmup_raw
                for q in queries
            ):
                raise DriverRefusal(
                    "invalid_request",
                    message="warmup_database_paths required for mutating warmup",
                )
        if tool == "expand":
            for q in queries:
                _mcp_tool_args(tool, q, arguments, operation_id=op_id)

        if mcp_client is None and expected_sha and native_sha != expected_sha:
            response["error"] = {"kind": "native_sha256_mismatch"}
            return response

        if mcp_client is not None:
            samples = mcp_client.run_repetition(raw)
            peak_rss = _peak_rss_bytes()
        else:
            db_path = raw.get("database_path")
            if not mcp_bin or not isinstance(db_path, str):
                response["error"] = {"kind": "mcp_binary_unavailable"}
                return response
            use_default_embedder = bool(arguments.get("use_default_embedder", False))
            q_db_paths = raw.get("query_database_paths") if isinstance(raw.get("query_database_paths"), dict) else None
            w_db_paths = raw.get("warmup_database_paths") if isinstance(raw.get("warmup_database_paths"), dict) else None

            if op_id == "engine.actuate":
                samples, peak_rss = _run_actuate_isolated_sessions(
                    mcp_bin,
                    db_path,
                    list(queries),
                    warmup_raw,
                    query_database_paths=q_db_paths,
                    warmup_database_paths=w_db_paths,
                    use_default_embedder=use_default_embedder,
                    scope=scope,
                    timeout_ms=timeout_ms,
                )
            else:
                samples, peak_rss = _run_mcp_stdio_session(
                    mcp_bin,
                    db_path,
                    tool,
                    list(queries),
                    arguments,
                    warmup_raw,
                    operation_id=op_id,
                    use_default_embedder=use_default_embedder,
                    scope=scope,
                    timeout_ms=timeout_ms,
                )
    except DriverRefusal as exc:
        err: dict[str, Any] = {"kind": exc.kind}
        if exc.fields:
            err["fields"] = exc.fields
        response["error"] = err
        return response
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
