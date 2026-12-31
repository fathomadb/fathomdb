#!/usr/bin/env python3
"""Cross-platform stdio and --check-config smoke for a fathomdb-mcp binary."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile

EXPECTED_READONLY_TOOLS = [
    "expand",
    "feedback",
    "fetch",
    "list_stores",
    "orient",
    "search",
    "use_store",
]

EXPECTED_TIMING_KEYS = [
    "embed_wait_ms",
    "embed_compute_ms",
    "fts_node_ms",
    "fts_edge_ms",
    "vec_phase1_bit_ms",
    "vec_phase2_f32_ms",
    "graph_arm_ms",
    "fusion_ms",
    "rerank_ms",
    "snapshot_wait_ms",
    "total_tx_ms",
]


EMPTY_SHA256 = hashlib.sha256(b"").hexdigest()


def _sha256_or_none(path: Path) -> str | None:
    if not path.exists():
        return None
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _snapshot_db_digests(db_path: Path) -> dict[str, str | None]:
    # SQLite WAL-mode readers legitimately create/update ephemeral `-shm`
    # shared-memory read-marks; durable read-only invariance is asserted on
    # the `.sqlite` DB file and `-wal` frame log (zero frames written).
    return {
        "db": _sha256_or_none(db_path),
        "wal": _sha256_or_none(Path(f"{db_path}-wal")),
    }


def _assert_readonly_digests(
    before: dict[str, str | None], after: dict[str, str | None]
) -> None:
    if before["db"] != after["db"]:
        raise AssertionError(
            f"read-only --with-fixture mutated DB file digest: before={before!r} after={after!r}"
        )
    if before["wal"] is None:
        if after["wal"] not in (None, EMPTY_SHA256):
            raise AssertionError(
                f"read-only --with-fixture wrote non-empty WAL: before={before!r} after={after!r}"
            )
    elif before["wal"] != after["wal"]:
        raise AssertionError(
            f"read-only --with-fixture mutated WAL digest: before={before!r} after={after!r}"
        )


def _run_check_config(
    binary: Path, config_path: Path, expected_exit: int, expected_valid: bool
) -> None:
    proc = subprocess.run(
        [str(binary), "--config", str(config_path), "--check-config"],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    if proc.returncode != expected_exit:
        raise AssertionError(
            f"--check-config exit mismatch for {config_path.name}: "
            f"expected {expected_exit}, got {proc.returncode}; stderr={proc.stderr!r}"
        )
    if proc.stdout != "":
        raise AssertionError(
            f"--check-config must leave stdout empty; got {proc.stdout!r}"
        )
    report = json.loads(proc.stderr.strip())
    if report.get("valid") is not expected_valid:
        raise AssertionError(
            f"--check-config valid mismatch: expected {expected_valid}, got {report!r}"
        )


def _run_stdio_session(binary: Path, config_path: Path) -> None:
    proc = subprocess.Popen(
        [str(binary), "--config", str(config_path)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    )
    assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None

    def send(payload: dict) -> None:
        proc.stdin.write(json.dumps(payload, separators=(",", ":")) + "\n")
        proc.stdin.flush()

    def recv() -> dict:
        line = proc.stdout.readline()
        if not line:
            stderr_tail = proc.stderr.read()
            raise AssertionError(f"unexpected EOF on stdout; stderr={stderr_tail!r}")
        return json.loads(line)

    try:
        send(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "fathomdb-mcp-smoke", "version": "1"},
                },
            }
        )
        init = recv()
        if init.get("id") != 1 or "result" not in init:
            raise AssertionError(f"invalid initialize response: {init!r}")
        server_name = init["result"].get("serverInfo", {}).get("name")
        if server_name != "fathomdb-mcp":
            raise AssertionError(f"unexpected serverInfo.name: {server_name!r}")

        send({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})

        send({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
        tools_resp = recv()
        if tools_resp.get("id") != 2 or "result" not in tools_resp:
            raise AssertionError(f"invalid tools/list response: {tools_resp!r}")
        tool_names = sorted(t["name"] for t in tools_resp["result"]["tools"])
        if tool_names != EXPECTED_READONLY_TOOLS:
            raise AssertionError(
                f"read-only tools/list mismatch: expected {EXPECTED_READONLY_TOOLS}, got {tool_names}"
            )

        send(
            {
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {"name": "list_stores", "arguments": {}},
            }
        )
        call_resp = recv()
        if call_resp.get("id") != 3 or "result" not in call_resp:
            raise AssertionError(f"invalid list_stores response: {call_resp!r}")
        if call_resp["result"].get("isError") is True:
            raise AssertionError(f"list_stores returned error: {call_resp!r}")
        text = call_resp["result"]["content"][0]["text"]
        if "stores: 0" not in text:
            raise AssertionError(f"unexpected list_stores content: {text!r}")

        proc.stdin.close()
        stderr = proc.stderr.read()
        rc = proc.wait(timeout=30)
        if rc != 0:
            raise AssertionError(
                f"fathomdb-mcp exited {rc} after clean stdin close; stderr={stderr!r}"
            )
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=10)


def _run_fixture_stdio_session(
    binary: Path, config_path: Path, store_name: str, query: str, seed_ref: str | None
) -> None:
    proc = subprocess.Popen(
        [str(binary), "--config", str(config_path)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    )
    assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None

    req_id = 0

    def rpc(method: str, params: dict) -> tuple[str, dict]:
        nonlocal req_id
        req_id += 1
        this_id = req_id
        proc.stdin.write(
            json.dumps(
                {"jsonrpc": "2.0", "id": this_id, "method": method, "params": params},
                separators=(",", ":"),
            )
            + "\n"
        )
        proc.stdin.flush()
        while True:
            line = proc.stdout.readline()
            if not line:
                stderr_tail = proc.stderr.read()
                raise AssertionError(
                    f"unexpected EOF waiting for {method}; stderr={stderr_tail!r}"
                )
            if "fdbgc1." in line:
                raise AssertionError(f"raw fdbgc1. cursor leaked on stdout: {line!r}")
            msg = json.loads(line)
            if msg.get("id") == this_id:
                if "result" not in msg:
                    raise AssertionError(f"JSON-RPC error for {method}: {msg!r}")
                return line, msg["result"]

    def call_tool(name: str, arguments: dict) -> tuple[str, dict]:
        return rpc("tools/call", {"name": name, "arguments": arguments})

    try:
        _, init = rpc(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "fathomdb-mcp-smoke-fixture", "version": "1"},
            },
        )
        if init.get("serverInfo", {}).get("name") != "fathomdb-mcp":
            raise AssertionError(f"unexpected serverInfo: {init!r}")
        proc.stdin.write(
            json.dumps(
                {"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}},
                separators=(",", ":"),
            )
            + "\n"
        )
        proc.stdin.flush()

        _, tools_res = rpc("tools/list", {})
        tool_names = sorted(t["name"] for t in tools_res["tools"])
        if tool_names != EXPECTED_READONLY_TOOLS:
            raise AssertionError(
                f"fixture read-only tools/list mismatch: expected {EXPECTED_READONLY_TOOLS}, got {tool_names}"
            )

        # 1. orient(include_schema=true)
        _, orient_res = call_tool(
            "orient", {"store": store_name, "include_schema": True}
        )
        if orient_res.get("isError") is True:
            raise AssertionError(f"orient(include_schema=true) failed: {orient_res!r}")
        orient_body = orient_res["structuredContent"]
        if orient_body.get("not_in_this_release") != ["verdict"]:
            raise AssertionError(f"unexpected not_in_this_release: {orient_body!r}")
        schema = orient_body.get("schema")
        if not isinstance(schema, dict) or "edge_kinds" not in schema or "property_keys" not in schema:
            raise AssertionError(f"orient(include_schema=true) missing schema fields: {orient_body!r}")

        filterable_keys = [
            item["key"]
            for item in schema["property_keys"].get("items", [])
            if item.get("entity_class") == "node" and item.get("declared_filterable") is True
        ]
        if not filterable_keys:
            raise AssertionError(
                "fixture must declare at least one filterable node property key for F3 search smoke; "
                f"orient schema.property_keys={schema['property_keys']!r}"
            )

        # 2. F3 search: positive (non-empty F3 OR + IN + Compare) + invalid empty `in`
        positive_preds = [
            {
                "op": "or",
                "predicates": [
                    {
                        "key": filterable_keys[0],
                        "op": "in",
                        "values": ["__smoke_probe__", "gold"],
                    },
                    {
                        "key": filterable_keys[0],
                        "op": "ne",
                        "value": "__smoke_absent__",
                    },
                ],
            }
        ]
        _, f3_ok = call_tool(
            "search",
            {
                "store": store_name,
                "query": query,
                "mode": "text",
                "property_predicates": positive_preds,
            },
        )
        if f3_ok.get("isError") is True:
            raise AssertionError(f"F3 positive search failed: {f3_ok!r}")
        f3_body = f3_ok.get("structuredContent")
        if not isinstance(f3_body, dict) or not isinstance(f3_body.get("results"), list):
            raise AssertionError(f"F3 positive search returned malformed payload: {f3_ok!r}")

        _, f3_bad = call_tool(
            "search",
            {
                "store": store_name,
                "query": query,
                "mode": "text",
                "property_predicates": [{"key": "tag", "op": "in", "values": []}],
            },
        )
        if f3_bad.get("isError") is not True:
            raise AssertionError(f"F3 invalid empty in must fail: {f3_bad!r}")
        bad_err = f3_bad["structuredContent"]["error"]
        if bad_err.get("class") != "invalid_request" or bad_err.get("code") != "bad_argument":
            raise AssertionError(f"unexpected F3 error envelope: {f3_bad!r}")

        # 3. search(explain=true, include_timings=true, mode="hybrid")
        _, timings_res = call_tool(
            "search",
            {
                "store": store_name,
                "query": query,
                "mode": "hybrid",
                "explain": True,
                "include_timings": True,
            },
        )
        if timings_res.get("isError") is True:
            raise AssertionError(f"search(include_timings=true) failed: {timings_res!r}")
        timings_body = timings_res["structuredContent"]
        timings_ms = timings_body["explanation"]["trace"].get("timings_ms")
        if not isinstance(timings_ms, dict):
            raise AssertionError(f"missing timings_ms: {timings_body!r}")
        for key in EXPECTED_TIMING_KEYS:
            val = timings_ms.get(key)
            if not isinstance(val, (int, float)) or not math.isfinite(val) or val < 0.0:
                raise AssertionError(f"invalid timings_ms[{key!r}]={val!r}")

        # 4. expand with F3 edge_predicates + target_predicates & zero fdbgc1. leaks
        chosen_seed = seed_ref
        if chosen_seed is None:
            for hit in timings_body.get("results", []):
                ref = hit.get("ref", "")
                if isinstance(ref, str) and ref.startswith("l:"):
                    chosen_seed = ref
                    break
        if chosen_seed is None:
            raise AssertionError(
                "fixture produced no l: seed reference for expand smoke; "
                "pass --seed-ref or seed a matching record for --query"
            )
        _, exp_res = call_tool(
            "expand",
            {
                "store": store_name,
                "refs": [chosen_seed],
                "max_depth": 1,
                "limit": 10,
                "edge_predicates": [{"key": "weight", "op": "gte", "value": 0}],
                "target_predicates": [
                    {"key": "tier", "op": "in", "values": ["gold", "silver"]}
                ],
            },
        )
        if exp_res.get("isError") is True:
            raise AssertionError(f"expand with F3 predicates failed: {exp_res!r}")
        exp_body = exp_res.get("structuredContent")
        if (
            not isinstance(exp_body, dict)
            or not isinstance(exp_body.get("targets"), list)
            or not isinstance(exp_body.get("complete"), bool)
            or exp_body.get("state", {}).get("status") != "available"
        ):
            raise AssertionError(f"expand returned malformed payload: {exp_res!r}")
        for target in exp_body["targets"]:
            for required_key in (
                "ref",
                "kind",
                "hop_count",
                "terminal_edge_kind",
                "body",
                "body_cut",
            ):
                if required_key not in target:
                    raise AssertionError(
                        f"expand target missing {required_key!r}: {target!r}"
                    )
            if "properties" in target or "properties_cut" in target:
                raise AssertionError(
                    f"expand without include_properties must omit properties: {target!r}"
                )

        # 5. Opt-in bounded `include_properties: true` on search, fetch, and expand (`ADR #118` §3.3)
        for hit in timings_body.get("results", []):
            if "properties" in hit or "properties_cut" in hit:
                raise AssertionError(
                    f"search without include_properties must omit properties: {hit!r}"
                )

        _, props_search = call_tool(
            "search",
            {
                "store": store_name,
                "query": query,
                "mode": "text",
                "limit": 5,
                "include_properties": True,
            },
        )
        if props_search.get("isError") is True:
            raise AssertionError(f"search(include_properties=true) failed: {props_search!r}")
        props_search_body = props_search.get("structuredContent")
        if not isinstance(props_search_body, dict) or not isinstance(
            props_search_body.get("results"), list
        ):
            raise AssertionError(
                f"search(include_properties=true) returned malformed payload: {props_search!r}"
            )
        observed_non_empty_props = False
        for hit in props_search_body["results"]:
            if "properties" in hit:
                if not isinstance(hit["properties"], dict):
                    raise AssertionError(f"search hit properties must be object: {hit!r}")
                if hit["properties"]:
                    observed_non_empty_props = True
            if "properties_cut" in hit and hit["properties_cut"] is not True:
                raise AssertionError(f"search hit properties_cut must be true when set: {hit!r}")

        _, props_fetch = call_tool(
            "fetch",
            {
                "store": store_name,
                "refs": [chosen_seed],
                "include_properties": True,
            },
        )
        if props_fetch.get("isError") is True:
            raise AssertionError(f"fetch(include_properties=true) failed: {props_fetch!r}")
        props_fetch_items = props_fetch["structuredContent"].get("items", [])
        if len(props_fetch_items) != 1 or "record" not in props_fetch_items[0]:
            raise AssertionError(f"fetch(include_properties=true) malformed: {props_fetch!r}")
        fetch_rec = props_fetch_items[0]["record"]
        if "properties" in fetch_rec:
            if not isinstance(fetch_rec["properties"], dict):
                raise AssertionError(f"fetch record properties must be object: {fetch_rec!r}")
            if fetch_rec["properties"]:
                observed_non_empty_props = True
        if "properties_cut" in fetch_rec and fetch_rec["properties_cut"] is not True:
            raise AssertionError(
                f"fetch record properties_cut must be true when set: {fetch_rec!r}"
            )

        _, props_expand = call_tool(
            "expand",
            {
                "store": store_name,
                "refs": [chosen_seed],
                "max_depth": 1,
                "limit": 10,
                "include_properties": True,
            },
        )
        if props_expand.get("isError") is True:
            raise AssertionError(f"expand(include_properties=true) failed: {props_expand!r}")
        props_expand_body = props_expand.get("structuredContent")
        if not isinstance(props_expand_body, dict) or not isinstance(
            props_expand_body.get("targets"), list
        ):
            raise AssertionError(
                f"expand(include_properties=true) malformed: {props_expand!r}"
            )
        for target in props_expand_body["targets"]:
            if "properties" in target:
                if not isinstance(target["properties"], dict):
                    raise AssertionError(f"expand target properties must be object: {target!r}")
                if target["properties"]:
                    observed_non_empty_props = True
            if "properties_cut" in target and target["properties_cut"] is not True:
                raise AssertionError(
                    f"expand target properties_cut must be true when set: {target!r}"
                )
        if not observed_non_empty_props:
            raise AssertionError(
                "include_properties=true smoke expected at least one returned search hit, "
                "fetch record, or expand target to carry non-empty properties; "
                f"search={props_search_body!r}, fetch={fetch_rec!r}, expand={props_expand_body!r}"
            )

        proc.stdin.close()
        stderr = proc.stderr.read()
        rc = proc.wait(timeout=30)
        if "fdbgc1." in stderr:
            raise AssertionError(f"raw fdbgc1. cursor leaked on stderr: {stderr!r}")
        if rc != 0:
            raise AssertionError(
                f"fathomdb-mcp fixture session exited {rc}; stderr={stderr!r}"
            )
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=10)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument(
        "--with-fixture",
        type=Path,
        default=None,
        help="Optional real SQLite FathomDB fixture (with at least one declared filterable node property) to verify orient(include_schema), F3 search/expand, timings_ms, and read-only DB/WAL digest invariance.",
    )
    parser.add_argument(
        "--store-name",
        default="fixture",
        help="Store name bound in generated config when --with-fixture is used (default: fixture).",
    )
    parser.add_argument(
        "--query",
        default="river",
        help="Search query used in --with-fixture mode (default: river).",
    )
    parser.add_argument(
        "--seed-ref",
        default=None,
        help="Optional l:<logical_id> seed reference for expand in --with-fixture mode (defaults to first search hit).",
    )
    parser.add_argument(
        "--scope",
        default=None,
        help="Optional read scope string for --with-fixture mode when the fixture is scoped.",
    )
    args = parser.parse_args()
    binary = args.binary.resolve()
    if not binary.is_file():
        print(f"mcp-stdio-smoke: binary not found: {binary}", file=sys.stderr)
        return 1

    with tempfile.TemporaryDirectory(prefix="fathomdb-mcp-smoke-") as tmp:
        root = Path(tmp)
        valid_cfg = root / "valid.json"
        valid_cfg.write_text('{"stores": {}}\n', encoding="utf-8")
        invalid_cfg = root / "invalid-sc01.json"
        invalid_cfg.write_text(
            '{"stores": {"bad": {"path": "bad.sqlite", "allow_writes": true}}}\n',
            encoding="utf-8",
        )

        _run_check_config(binary, valid_cfg, expected_exit=0, expected_valid=True)
        _run_check_config(binary, invalid_cfg, expected_exit=2, expected_valid=False)
        if (root / "bad.sqlite").exists() or (root / "bad.sqlite.lock").exists():
            raise AssertionError("SC-01 --check-config created database or lock files")
        _run_stdio_session(binary, valid_cfg)

        if args.with_fixture is not None:
            fixture_path = args.with_fixture.resolve()
            if not fixture_path.is_file():
                print(
                    f"mcp-stdio-smoke: fixture not found: {fixture_path}",
                    file=sys.stderr,
                )
                return 1
            before = _snapshot_db_digests(fixture_path)
            store_entry: dict[str, object] = {"path": str(fixture_path)}
            if args.scope is not None:
                store_entry["scope"] = args.scope
            fixture_cfg = root / "fixture.json"
            fixture_cfg.write_text(
                json.dumps(
                    {
                        "stores": {args.store_name: store_entry},
                        "default_store": args.store_name,
                        "result_format": "structured",
                    }
                )
                + "\n",
                encoding="utf-8",
            )
            _run_check_config(binary, fixture_cfg, expected_exit=0, expected_valid=True)
            _run_fixture_stdio_session(
                binary, fixture_cfg, args.store_name, args.query, args.seed_ref
            )
            after = _snapshot_db_digests(fixture_path)
            _assert_readonly_digests(before, after)

    mode = "with-fixture" if args.with_fixture is not None else "zero-fixture"
    print(f"mcp-stdio-smoke: ok ({binary.name}, {mode})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
