"""Versioned coordinator for reproducible public-SDK benchmark suites."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import platform
import random
import re
import shutil
import signal
import sqlite3
import subprocess
import uuid
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from experiments import _lib, sdk_answer, sdk_registry
from experiments.fathomdb_test_setup import prepare_test_database


PLAN_SCHEMA = "sdk.experiment.v1"
PLAN_SCHEMA_V2 = "sdk.experiment.v2"
PLAN_SCHEMAS = {PLAN_SCHEMA, PLAN_SCHEMA_V2}
RESULT_SCHEMA = "sdk.result.v1"
DRIVER_SCHEMA = "sdk.driver.v1"
DRIVER_SCHEMA_V2 = "sdk.driver.v2"
DRIVER_SCHEMAS = {DRIVER_SCHEMA, DRIVER_SCHEMA_V2}
FIXTURE_SCHEMA_V1 = "sdk.fixture.v1"
FIXTURE_SCHEMA_V2 = "sdk.fixture.v2"
_ROOT = Path(__file__).resolve().parents[1]
_SHA256 = re.compile(r"[0-9a-f]{64}\Z")
_ID = re.compile(r"[a-z][a-z0-9-]*\Z")
_QUERY_ID_V2 = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}\Z")
_U64_DECIMAL = re.compile(r"[0-9]+\Z")
_JS_MAX_SAFE_INT = (1 << 53) - 1
_U64_MAX = (1 << 64) - 1
_V1_BASELINE_OPS = {
    "engine.search_text_only",
    "engine.search_projected_text",
    "engine.search",
    "read.get",
    "graph.neighbors",
}
_ISOLATED_DB_OPS = {
    "engine.write",
    "engine.write_with_options",
    "engine.actuate",
    "engine.erase_source",
    "engine.purge",
    "engine.open",
}
_FAMILIES = {"latency_capacity", "retrieval", "answer"}
_METRICS = {
    "latency_capacity": {
        "p50_ms",
        "p95_ms",
        "p99_ms",
        "ci95_low_ms",
        "ci95_high_ms",
        "queries_per_s",
        "ingest_to_ready_ms",
        "database_bytes",
        "driver_peak_rss_bytes",
    },
    "retrieval": {
        "recall_at_10",
        "mrr",
        "ndcg_at_10",
        "negative_abstention",
        "ci95_low_ms",
        "ci95_high_ms",
        "complete_evidence_recall",
        "exact_citation_accuracy",
        "abstention_precision",
        "abstention_recall",
        "abstention_f1",
        "historical_path_exact_match",
        "scope_isolation_violations",
    },
    "answer": {
        "answer_accuracy",
        "answer_f1",
        "groundedness",
        "attribution",
        "cost_usd",
        "answer_ms",
        "judge_ms",
        "tokens_per_verified_answer",
        "tool_calls_per_verified_answer",
    },
}


def _digest(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _check_treatment_environment() -> None:
    overrides = sorted(
        key
        for key in os.environ
        if (key.startswith("FATHOMDB_") and key != "FATHOMDB_BENCH_NODE")
        or key
        in {
            "NODE_OPTIONS",
            "PYTHONOPTIMIZE",
            "PYTHONHASHSEED",
            "PYTHONMALLOC",
            "RAYON_NUM_THREADS",
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
        }
    )
    if overrides:
        raise ValueError(
            "undeclared FathomDB environment override: " + ", ".join(overrides)
        )


def _wrapper_digest(root: Path, suffixes: set[str]) -> str:
    if not root.is_dir():
        raise ValueError("SDK wrapper directory missing")
    digest = hashlib.sha256()
    paths = sorted(
        path
        for path in root.rglob("*")
        if path.is_file()
        and path.suffix in suffixes
        and not {"node_modules", "__pycache__", "target"}.intersection(path.parts)
    )
    if not paths:
        raise ValueError("SDK wrapper files missing")
    for path in paths:
        digest.update(path.relative_to(root).as_posix().encode())
        digest.update(bytes.fromhex(_digest(path)))
    return digest.hexdigest()


def wrapper_sha256(
    sdk: str,
    native_sha256: str = "",
    native_path: str | Path | None = None,
    package_root: str | Path | None = None,
) -> str:
    """Digest the public wrapper loaded by the fixed SDK driver.

    ``package_root`` selects a TypeScript package built outside this checkout;
    the default is the repository's ``src/ts``.
    """
    if sdk == "python":
        package = (
            Path(native_path).resolve().parent
            if native_path is not None
            else _ROOT / "src/python/fathomdb"
        )
        return _wrapper_digest(package, {".py", ".pyi"})
    if sdk == "typescript":
        root = Path(package_root) if package_root is not None else _ROOT / "src/ts"
        return _wrapper_digest(root, {".js", ".ts", ".json"})
    if sdk == "rust":
        return native_sha256
    if sdk == "mcp":
        driver_digest = _digest(_ROOT / "experiments/sdk_drivers/mcp_driver.py")
        return hashlib.sha256(f"{driver_digest}:{native_sha256}".encode("ascii")).hexdigest()
    raise ValueError("unknown SDK")


def _bootstrap_identity() -> dict[str, str]:
    from fathomdb import _fathomdb

    native = Path(_fathomdb.__file__).resolve(strict=True)
    return {
        "native_sha256": _digest(native),
        "wrapper_sha256": wrapper_sha256("python", native_path=native),
    }


def _unique_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    value: dict[str, object] = {}
    for key, item in pairs:
        if key in value:
            raise ValueError(f"duplicate configuration key: {key}")
        value[key] = item
    return value


def _exact(value: object, name: str, keys: set[str]) -> dict[str, Any]:
    if not isinstance(value, dict) or set(value) != keys:
        actual = set(value) if isinstance(value, dict) else set()
        raise ValueError(
            f"{name} fields mismatch: missing={sorted(keys - actual)}, "
            f"unknown={sorted(actual - keys)}"
        )
    return value


def _binding(value: object, name: str) -> dict[str, str]:
    binding = _exact(value, name, {"path", "sha256"})
    if not isinstance(binding["path"], str) or not Path(binding["path"]).is_absolute():
        raise ValueError(f"{name}.path must be absolute")
    if not isinstance(binding["sha256"], str) or not _SHA256.fullmatch(
        binding["sha256"]
    ):
        raise ValueError(f"{name}.sha256 must be lowercase SHA-256")
    return binding


def _positive_int(value: object, name: str, *, zero: bool = False) -> int:
    minimum = 0 if zero else 1
    if isinstance(value, bool) or not isinstance(value, int) or value < minimum:
        raise ValueError(f"{name} must be an integer >= {minimum}")
    return value


def load_plan(path: str | Path) -> tuple[dict[str, Any], str]:
    """Read a closed suite definition and return its unchanged byte digest."""
    raw = Path(path).read_bytes()
    parsed = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique_object)
    base_keys = {
        "schema_version",
        "program_track",
        "suite_id",
        "fixtures",
        "arms",
        "cases",
        "sampling",
        "output",
    }
    optional_v2 = (
        {"title", "notes"} & set(parsed)
        if isinstance(parsed, dict) and parsed.get("schema_version") == PLAN_SCHEMA_V2
        else set()
    )
    plan = _exact(parsed, "sdk experiment", base_keys | optional_v2)
    if plan["schema_version"] not in PLAN_SCHEMAS:
        raise ValueError("sdk experiment schema_version mismatch")
    track = plan["program_track"]
    if track is not None and (
        not isinstance(track, str) or re.fullmatch(r"[A-Z]+-[0-9]+", track) is None
    ):
        raise ValueError("program_track must be a track ID or null")
    if not isinstance(plan["suite_id"], str) or _ID.fullmatch(plan["suite_id"]) is None:
        raise ValueError("suite_id must be a stable lowercase identifier")
    fixture_keys = (
        {"manifest", "answer_gold"}
        if any(
            isinstance(case, dict) and case.get("family") == "answer"
            for case in plan["cases"]
        )
        else {"manifest"}
    )
    fixtures = _exact(plan["fixtures"], "fixtures", fixture_keys)
    _binding(fixtures["manifest"], "fixtures.manifest")
    if "answer_gold" in fixtures:
        _binding(fixtures["answer_gold"], "fixtures.answer_gold")
    arms = plan["arms"]
    if not isinstance(arms, list) or not arms or len(arms) > 4:
        raise ValueError("arms must contain one to four SDK/MCP drivers")
    seen_arms: set[str] = set()
    for position, item in enumerate(arms):
        arm = _exact(item, f"arms[{position}]", {"sdk", "artifact"})
        sdk = arm["sdk"]
        if sdk not in {"python", "typescript", "rust", "mcp"} or sdk in seen_arms:
            raise ValueError("arms must have distinct known SDKs")
        seen_arms.add(sdk)
        _binding(arm["artifact"], f"arms[{position}].artifact")
    cases = plan["cases"]
    if not isinstance(cases, list) or not cases:
        raise ValueError("cases must be a nonempty list")
    seen_cases: set[str] = set()
    registry = sdk_registry.load_registry()
    for position, item in enumerate(cases):
        case_keys = {
            "id", "family", "operation_id", "operation_version", "required",
            "arguments", "setup", "boundary",
        }
        if isinstance(item, dict) and "scale_tier" in item:
            case_keys.add("scale_tier")
        case = _exact(
            item,
            f"cases[{position}]",
            case_keys,
        )
        if "scale_tier" in case and (
            not isinstance(case["scale_tier"], str)
            or _ID.fullmatch(case["scale_tier"]) is None
        ):
            raise ValueError("case.scale_tier must be a stable lowercase identifier")
        case_id = case["id"]
        if (
            not isinstance(case_id, str)
            or _ID.fullmatch(case_id) is None
            or case_id in seen_cases
        ):
            raise ValueError("case IDs must be distinct stable lowercase identifiers")
        seen_cases.add(case_id)
        if case["family"] not in _FAMILIES:
            raise ValueError("invalid metric family")
        if not isinstance(case["required"], bool):
            raise ValueError("case.required must be boolean")
        if case["family"] == "answer":
            if (
                case["operation_id"] != "answer_pipeline.first_sentence_v1"
                or case["operation_version"] != 1
            ):
                raise ValueError("unsupported answer pipeline operation")
            if (
                case["setup"] != "bound-retrieval-v1"
                or case["boundary"] != "answer_and_judge"
            ):
                raise ValueError("unsupported answer setup or boundary")
            answer_args = _exact(
                case["arguments"], "answer arguments", {"answer_config"}
            )
            sdk_answer.validate_answer_config(answer_args["answer_config"])
            upstream = answer_args["answer_config"]["upstream"]["case_id"]
            if (
                upstream not in seen_cases - {case_id}
                or next(
                    previous
                    for previous in cases[:position]
                    if previous["id"] == upstream
                )["family"]
                != "retrieval"
            ):
                raise ValueError("answer upstream must be a preceding retrieval case")
            if (
                answer_args["answer_config"]["gold_sha256"]
                != fixtures["answer_gold"]["sha256"]
            ):
                raise ValueError("answer gold digest mismatch")
            continue
        descriptor = registry.get(case["operation_id"])
        if (
            descriptor is None
            or descriptor["disposition"] != "measure"
            or case["operation_version"] != descriptor["semantic_version"]
        ):
            raise ValueError("unsupported operation or version")
        if not isinstance(case["required"], bool):
            raise ValueError("case.required must be boolean")
        if case["boundary"] != "sdk_call_to_materialized_result":
            raise ValueError("unsupported setup or timing boundary")
        valid_setup = (
            case["setup"] in {"canonical-nodes-v1", *PARITY_SETUPS}
            if plan["schema_version"] == PLAN_SCHEMA
            else isinstance(case["setup"], str)
            and (
                case["setup"] in {"canonical-nodes-v1", *PARITY_SETUPS}
                or _ID.fullmatch(case["setup"]) is not None
            )
        )
        if not valid_setup:
            raise ValueError("unsupported setup or timing boundary")
        operation_id = case["operation_id"]
        required_keys = {
            "engine.search_text_only": {"query_set", "limit", "view"},
            "engine.search_projected_text": {"query_set", "limit", "view", "name", "filter"},
            "engine.search": (
                {"query_set", "limit", "view", "use_default_embedder"}
                if plan["schema_version"] == PLAN_SCHEMA
                else {"query_set", "limit", "view"}
            ),
            "engine.search_frozen": {"query_set", "limit", "view"},
            "engine.search_expand_frozen": {"query_set", "limit", "depth", "view"},
            "engine.search_with_evidence": {"query_set", "limit", "view"},
            "engine.resolve_evidence": {"view"},
            "engine.resolve_evidence_many": {"view"},
            "engine.resolve_graph_evidence": {"depth", "view"},
            "engine.freeze_read_context": {"view"},
            "engine.open": {"view"},
            "engine.write": {"view"},
            "engine.write_with_options": {"view"},
            "engine.actuate": {"view"},
            "engine.erase_source": {"view"},
            "engine.purge": {"view"},
            "graph.expand": {"depth", "view"},
            "graph.search_expand": {"query_set", "limit", "depth", "view"},
            "read.get": {"view"},
        }.get(operation_id, {"depth", "view"})
        optional_keys: set[str] = set()
        if plan["schema_version"] == PLAN_SCHEMA_V2 and operation_id in {
            "engine.search",
            "engine.search_frozen",
            "engine.search_expand_frozen",
            "engine.search_with_evidence",
            "graph.search_expand",
            "engine.open",
        }:
            optional_keys.add("use_default_embedder")
        if operation_id in {
            "graph.expand",
            "engine.resolve_graph_evidence",
        }:
            optional_keys |= {
                "direction",
                "edge_kinds",
                "target_kinds",
                "limit",
                "include_evidence",
                "edge_predicates",
                "target_predicates",
            }
        if plan["schema_version"] == PLAN_SCHEMA_V2 and operation_id == "engine.search":
            optional_keys |= {"rerank_depth", "pool_n"}
        raw_args = case["arguments"]
        if not isinstance(raw_args, dict):
            raise ValueError("case.arguments must be an object")
        extra_keys = set(raw_args) - (required_keys | optional_keys)
        missing_keys = required_keys - set(raw_args)
        if extra_keys or missing_keys:
            raise ValueError(
                f"case.arguments fields mismatch: missing={sorted(missing_keys)}, "
                f"unknown={sorted(extra_keys)}"
            )
        arguments = raw_args
        if case["setup"] in PARITY_SETUPS:
            if PARITY_OPERATIONS[case["setup"]] != operation_id:
                raise ValueError("parity setup does not match its operation")
        elif plan["schema_version"] == PLAN_SCHEMA and operation_id in {
            "engine.search_projected_text",
            "engine.search",
        }:
            raise ValueError("projected and hybrid search are measured only through parity setups")
        # Portable benchmark safety bound, not the SDK's native usize contract.
        for ce_key in ("rerank_depth", "pool_n"):
            if ce_key not in arguments or (ce_key == "pool_n" and arguments[ce_key] is None):
                continue
            value = arguments[ce_key]
            if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= 2**32 - 1:
                raise ValueError(f"arguments.{ce_key} must be an integer in [0, 4294967295]")
        if "use_default_embedder" in arguments and not isinstance(
            arguments["use_default_embedder"], bool
        ):
            raise ValueError("arguments.use_default_embedder must be boolean")
        if "direction" in arguments and arguments["direction"] not in {
            "outgoing",
            "incoming",
            "both",
        }:
            raise ValueError("arguments.direction must be outgoing, incoming, or both")
        for kind_list_key in ("edge_kinds", "target_kinds"):
            if kind_list_key in arguments:
                kinds = arguments[kind_list_key]
                if not isinstance(kinds, list) or any(
                    not isinstance(k, str) or not k for k in kinds
                ):
                    raise ValueError(f"arguments.{kind_list_key} must be a list of strings")
        if "include_evidence" in arguments and not isinstance(
            arguments["include_evidence"], bool
        ):
            raise ValueError("arguments.include_evidence must be boolean")
        for pred_key in ("edge_predicates", "target_predicates"):
            if pred_key in arguments:
                preds = arguments[pred_key]
                if not isinstance(preds, list) or any(
                    not isinstance(p, dict) for p in preds
                ):
                    raise ValueError(f"arguments.{pred_key} must be a list of objects")
        if "limit" in arguments:
            limit_val = _positive_int(arguments["limit"], "arguments.limit")
            if limit_val > 100:
                raise ValueError("arguments.limit exceeds registered bound (100)")
        if operation_id in {
            "engine.search_projected_text",
            "engine.search",
            "engine.search_frozen",
            "engine.search_expand_frozen",
            "engine.search_with_evidence",
            "graph.search_expand",
        }:
            if arguments["query_set"] != "all":
                raise ValueError("unsupported query_set")
            _positive_int(arguments["limit"], "arguments.limit")
        if operation_id == "engine.search_text_only":
            if arguments["query_set"] != "all":
                raise ValueError("unsupported query_set")
            _positive_int(arguments["limit"], "arguments.limit")
        if operation_id in {
            "graph.neighbors",
            "graph.expand",
            "graph.search_expand",
            "engine.search_expand_frozen",
            "engine.resolve_graph_evidence",
        }:
            allow_zero_depth = operation_id != "graph.neighbors"
            depth = _positive_int(
                arguments["depth"], "arguments.depth", zero=allow_zero_depth
            )
            if depth > 3:
                raise ValueError("graph depth exceeds registered bound")
        view = _exact(arguments["view"], "arguments.view", {"valid_as_of"})
        _positive_int(view["valid_as_of"], "arguments.view.valid_as_of", zero=True)
    sampling = _exact(
        plan["sampling"],
        "sampling",
        {
            "warmup_per_query",
            "repetitions",
            "seed",
            "cache_state",
            "concurrency",
            "order",
        },
    )
    for name in ("warmup_per_query", "seed"):
        _positive_int(sampling[name], f"sampling.{name}", zero=True)
    _positive_int(sampling["repetitions"], "sampling.repetitions")
    if sampling["repetitions"] != 1 and any(
        case["family"] == "answer" for case in cases
    ):
        raise ValueError("answer cases require exactly one repetition")
    if sampling["concurrency"] != 1 or sampling["order"] != "balanced":
        raise ValueError("only balanced serial sampling is implemented")
    if sampling["cache_state"] not in {
        "steady_after_declared_warmup",
        "first_pass_after_populated_reopen",
        "cold",
        "warm",
        "process_cold_open",
        "zero_warmup_shared_process",
        "zero_warmup_per_query_open",
    }:
        raise ValueError("unsupported cache_state")
    if (
        sampling["cache_state"]
        in {
            "first_pass_after_populated_reopen",
            "cold",
            "process_cold_open",
            "zero_warmup_shared_process",
            "zero_warmup_per_query_open",
        }
        and sampling["warmup_per_query"]
    ):
        raise ValueError("cold or first-pass cache state cannot have query warmup")
    if (
        sampling["cache_state"] in {"steady_after_declared_warmup", "warm"}
        and sampling["warmup_per_query"] > 0
        and any(
            case["operation_id"] == "engine.open"
            and bool(case.get("arguments", {}).get("use_default_embedder", False))
            for case in cases
        )
    ):
        raise ValueError(
            "engine.open with use_default_embedder=true forces fresh cold subprocesses and cannot honor steady_after_declared_warmup/warm with warmup_per_query > 0"
        )
    if sampling["cache_state"] == "process_cold_open" and any(
        case["operation_id"] != "engine.open" for case in cases
    ):
        raise ValueError(
            "process_cold_open is only valid for engine.open cases (non-engine.open cases run in a shared process)"
        )
    output = _exact(plan["output"], "output", {"result_schema", "metrics"})
    if output["result_schema"] != RESULT_SCHEMA:
        raise ValueError("sdk result schema mismatch")
    metrics = output["metrics"]
    if (
        not isinstance(metrics, list)
        or not metrics
        or any(not isinstance(name, str) for name in metrics)
    ):
        raise ValueError("output.metrics must be a nonempty list of names")
    if len(metrics) != len(set(metrics)):
        raise ValueError("duplicate output metric")
    allowed = set.union(*(_METRICS[case["family"]] for case in cases))
    if set(metrics) - allowed:
        raise ValueError("output metric is invalid for the selected families")
    return plan, hashlib.sha256(raw).hexdigest()


def _validate_ce_arms(plan: dict[str, Any]) -> None:
    has_ce_controls = any(
        {"rerank_depth", "pool_n"} & set(case["arguments"])
        for case in plan["cases"]
    )
    # Shared cases reach every arm; unsupported drivers must never drop CE knobs.
    if has_ce_controls and any(arm["sdk"] != "python" for arm in plan["arms"]):
        raise ValueError("CE benchmark controls require Python-only arms")


def preflight(plan_path: str | Path, output_root: str | Path) -> dict[str, Any]:
    """Validate pinned local artifacts without creating a run directory."""
    _check_treatment_environment()
    plan, plan_sha = load_plan(plan_path)
    _validate_ce_arms(plan)
    output = Path(output_root).resolve(strict=False)
    if (
        not Path(output_root).is_absolute()
        or output.exists()
        or output.is_relative_to(_ROOT)
    ):
        raise ValueError(
            "output root must be new, absolute, and outside the repository"
        )
    bindings = list(plan["fixtures"].values()) + [
        arm["artifact"] for arm in plan["arms"]
    ]
    for binding in bindings:
        path = Path(binding["path"]).resolve(strict=True)
        if not path.is_file() or _digest(path) != binding["sha256"]:
            raise ValueError("input or SDK artifact digest drift")
    return {"schema_version": plan["schema_version"], "plan_sha256": plan_sha, "plan": plan}


def validate_experiment(
    plan_path: str | Path, output_root: str | Path
) -> dict[str, Any]:
    """Resolve every pinned input without creating an output or receipt."""
    resolved = preflight(plan_path, output_root)
    plan = resolved["plan"]
    _load_fixture(plan["fixtures"]["manifest"])
    for item in plan["arms"]:
        _load_arm(item["sdk"], item["artifact"])
    return resolved


def _read_json(path: Path) -> dict[str, Any]:
    value = json.loads(
        path.read_text(encoding="utf-8"), object_pairs_hook=_unique_object
    )
    if not isinstance(value, dict):
        raise ValueError(f"{path.name} must contain a JSON object")
    return value


def _write_json(path: Path, value: dict[str, Any]) -> str:
    path.write_text(
        json.dumps(value, sort_keys=True, indent=2, allow_nan=False) + "\n",
        encoding="utf-8",
    )
    return _digest(path)


def _verified_binding(value: object, name: str) -> Path:
    binding = _binding(value, name)
    path = Path(binding["path"]).resolve(strict=True)
    if not path.is_file() or _digest(path) != binding["sha256"]:
        raise ValueError(f"{name} digest drift")
    return path


def _verify_pinned(
    plan: dict[str, Any], arm_binding: dict[str, Any], arm: dict[str, Any]
) -> None:
    _verified_binding(plan["fixtures"]["manifest"], "fixture")
    if "answer_gold" in plan["fixtures"]:
        _verified_binding(plan["fixtures"]["answer_gold"], "answer gold")
    _verified_binding(arm_binding["artifact"], "arm manifest")
    for name in ("runtime", "driver", "native", "bootstrap_cli"):
        _verified_binding(arm[name], f"arm.{name}")
    if (
        wrapper_sha256(arm["sdk"], arm["native"]["sha256"], arm["native"]["path"], arm.get("package_root"))
        != arm["wrapper_sha256"]
    ):
        raise ValueError("SDK public wrapper digest drift")


_U64_KEYS = {
    "expected_write_boundary",
    "as_of_write_cursor",
    "offset",
    "len",
    "start_inclusive",
    "end_exclusive",
}


def _validate_u64_json(value: object, name: str) -> int | str:
    if isinstance(value, bool):
        raise ValueError(f"{name} must be a non-negative integer or decimal string")
    if isinstance(value, int):
        if 0 <= value <= _JS_MAX_SAFE_INT:
            return value
        raise ValueError(f"{name} integer must be in [0, 2^53 - 1]")
    if isinstance(value, str) and _U64_DECIMAL.fullmatch(value) is not None:
        if int(value) <= _U64_MAX:
            return value
        raise ValueError(f"{name} decimal string exceeds u64 max")
    raise ValueError(f"{name} must be a u64 JSON integer or canonical decimal string")


def _validate_i64_json(value: object, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int):
        raise ValueError(f"{name} must be an integer")
    if not (-_JS_MAX_SAFE_INT <= value <= _JS_MAX_SAFE_INT):
        raise ValueError(f"{name} integer must be within +-(2^53 - 1)")
    return value


def _validate_properties_json(props: object, name: str) -> None:
    if not isinstance(props, dict):
        raise ValueError(f"{name} must be an object")
    for key, val in props.items():
        if not isinstance(key, str) or not key:
            raise ValueError(f"{name} keys must be non-empty strings")
        if isinstance(val, int) and not isinstance(val, bool):
            _validate_i64_json(val, f"{name}.{key}")
        elif isinstance(val, dict):
            _validate_properties_json(val, f"{name}.{key}")
        elif isinstance(val, list):
            for idx, item in enumerate(val):
                if isinstance(item, int) and not isinstance(item, bool):
                    _validate_i64_json(item, f"{name}.{key}[{idx}]")
                elif isinstance(item, dict):
                    _validate_properties_json(item, f"{name}.{key}[{idx}]")


def _validate_op_payload(payload: object, name: str, *, parent_key: str = "") -> None:
    if isinstance(payload, dict):
        for key, val in payload.items():
            if not isinstance(key, str):
                raise ValueError(f"{name} keys must be strings")
            child_name = f"{name}.{key}"
            if key in _U64_KEYS:
                _validate_u64_json(val, child_name)
            elif key == "max_work_units":
                if parent_key in {"trace_options", "trace"}:
                    if isinstance(val, bool) or not isinstance(val, int) or not (1 <= val <= 101):
                        raise ValueError(f"{child_name} must be an integer in 1..=101")
                else:
                    _validate_u64_json(val, child_name)
            elif key == "properties":
                _validate_properties_json(val, child_name)
            elif isinstance(val, (dict, list)):
                _validate_op_payload(val, child_name, parent_key=key)
    elif isinstance(payload, list):
        for idx, item in enumerate(payload):
            if isinstance(item, (dict, list)):
                _validate_op_payload(item, f"{name}[{idx}]", parent_key=parent_key)


def _validate_scope_policy(value: object) -> None:
    if value == "unscoped":
        return
    if isinstance(value, dict) and set(value) == {"scoped"}:
        scope = value["scoped"]
        if isinstance(scope, str) and scope:
            return
    raise ValueError("scope_policy must be 'unscoped' or {'scoped': '<scope>'}")


def _validate_fixture_v2(fixture: dict[str, Any]) -> dict[str, Any]:
    allowed_top = {
        "schema_version",
        "corpus",
        "queries",
        "gold",
        "scope_policy",
        "edges",
        "projections",
        "oracle_mode",
        "provenance_mode",
        "oracles",
        "parity",
    }
    unknown_top = set(fixture) - allowed_top
    required_top = {"schema_version", "corpus", "queries", "gold"}
    missing_top = required_top - set(fixture)
    if unknown_top or missing_top:
        raise ValueError(
            f"fixture fields mismatch: missing={sorted(missing_top)}, unknown={sorted(unknown_top)}"
        )
    if "scope_policy" in fixture:
        _validate_scope_policy(fixture["scope_policy"])
    oracle_mode = fixture.get("oracle_mode", "ids")
    if oracle_mode not in {"ids", "receipt"}:
        raise ValueError("fixture oracle_mode must be 'ids' or 'receipt'")
    if "provenance_mode" in fixture and not isinstance(fixture["provenance_mode"], bool):
        raise ValueError("fixture provenance_mode must be boolean")

    corpus, queries, gold = fixture["corpus"], fixture["queries"], fixture["gold"]
    if (
        not isinstance(corpus, list)
        or not corpus
        or not isinstance(queries, list)
        or not queries
        or not isinstance(gold, dict)
    ):
        raise ValueError("fixture corpus, queries, or gold shape invalid")

    seen_docs: set[str] = set()
    corpus_allowed = {
        "id",
        "body",
        "kind",
        "source_id",
        "properties",
        "valid_from",
        "valid_until",
        "deleted",
        "provenance",
    }
    for row in corpus:
        if not isinstance(row, dict):
            raise ValueError("invalid corpus row")
        if "scope" in row:
            raise ValueError("per-row scope is forbidden on corpus; use top-level scope_policy")
        if {"id", "body"} - set(row) or set(row) - corpus_allowed:
            raise ValueError("invalid corpus row fields")
        if (
            not isinstance(row["id"], str)
            or not row["id"]
            or row["id"] in seen_docs
            or not isinstance(row["body"], str)
        ):
            raise ValueError("invalid corpus row")
        if "kind" in row and (not isinstance(row["kind"], str) or not row["kind"]):
            raise ValueError("invalid corpus row kind")
        if "source_id" in row and (not isinstance(row["source_id"], str) or not row["source_id"]):
            raise ValueError("invalid corpus row source_id")
        if "properties" in row and row["properties"] is not None:
            _validate_properties_json(row["properties"], "corpus.properties")
        valid_from = (
            _validate_i64_json(row["valid_from"], "corpus.valid_from")
            if row.get("valid_from") is not None
            else None
        )
        valid_until = (
            _validate_i64_json(row["valid_until"], "corpus.valid_until")
            if row.get("valid_until") is not None
            else None
        )
        if valid_from is not None and valid_until is not None and valid_until < valid_from:
            raise ValueError("corpus valid_until cannot be less than valid_from")
        if "deleted" in row and not isinstance(row["deleted"], bool):
            raise ValueError("corpus deleted must be boolean")
        if "provenance" in row and not isinstance(row["provenance"], (bool, dict)):
            raise ValueError("corpus provenance must be boolean or object")
        seen_docs.add(row["id"])

    if "edges" in fixture:
        edges = fixture["edges"]
        if not isinstance(edges, list):
            raise ValueError("fixture edges must be a list")
        edge_allowed = {"kind", "from", "to", "source_id", "properties", "t_valid", "t_invalid", "provenance"}
        for edge in edges:
            if not isinstance(edge, dict):
                raise ValueError("invalid edge row")
            if "scope" in edge:
                raise ValueError("per-row scope is forbidden on edges; use top-level scope_policy")
            if {"kind", "from", "to", "source_id"} - set(edge) or set(edge) - edge_allowed:
                raise ValueError("invalid edge row fields")
            for key in ("kind", "from", "to", "source_id"):
                if not isinstance(edge[key], str) or not edge[key]:
                    raise ValueError(f"invalid edge.{key}")
            if "properties" in edge and edge["properties"] is not None:
                _validate_properties_json(edge["properties"], "edges.properties")
            t_valid = (
                _validate_i64_json(edge["t_valid"], "edges.t_valid")
                if edge.get("t_valid") is not None
                else None
            )
            t_invalid = (
                _validate_i64_json(edge["t_invalid"], "edges.t_invalid")
                if edge.get("t_invalid") is not None
                else None
            )
            if t_valid is not None and t_invalid is not None and t_invalid < t_valid:
                raise ValueError("edge t_invalid cannot be less than t_valid")
            if "provenance" in edge and not isinstance(edge["provenance"], (bool, dict)):
                raise ValueError("edge provenance must be boolean or object")

    if "projections" in fixture:
        projections = fixture["projections"]
        if not isinstance(projections, list):
            raise ValueError("fixture projections must be a list")
        proj_allowed = {"entity_class", "name", "roles", "source", "vector_kinds"}
        for proj in projections:
            if not isinstance(proj, dict):
                raise ValueError("invalid projection spec")
            if {"entity_class", "name", "roles"} - set(proj) or set(proj) - proj_allowed:
                raise ValueError("invalid projection spec fields")
            if proj["entity_class"] not in {"node", "edge"}:
                raise ValueError("projection entity_class must be 'node' or 'edge'")
            if not isinstance(proj["name"], str) or not proj["name"]:
                raise ValueError("projection name must be a non-empty string")
            roles = proj["roles"]
            if (
                not isinstance(roles, list)
                or not roles
                or any(r not in {"filterable", "searchable", "vector"} for r in roles)
            ):
                raise ValueError("projection roles invalid")
            if "source" in proj and proj["source"] is not None:
                if not isinstance(proj["source"], list) or not proj["source"] or any(
                    not isinstance(s, str) or not s for s in proj["source"]
                ):
                    raise ValueError("projection source must be a non-empty list of strings")
            if "vector_kinds" in proj and proj["vector_kinds"] is not None:
                if not isinstance(proj["vector_kinds"], list) or any(
                    not isinstance(k, str) or not k for k in proj["vector_kinds"]
                ):
                    raise ValueError("projection vector_kinds must be a list of strings")

    seen_queries: set[str] = set()
    query_allowed = {"id", "text", "seed_id", "op_payload"}
    for row in queries:
        if not isinstance(row, dict):
            raise ValueError("invalid query row")
        if {"id", "text"} - set(row) or set(row) - query_allowed:
            raise ValueError("invalid query row fields")
        qid = row["id"]
        if (
            not isinstance(qid, str)
            or _QUERY_ID_V2.fullmatch(qid) is None
            or qid in seen_queries
            or not isinstance(row["text"], str)
            or not row["text"]
        ):
            raise ValueError("invalid query row")
        if "seed_id" in row and row["seed_id"] is not None and (
            not isinstance(row["seed_id"], str) or not row["seed_id"]
        ):
            raise ValueError("invalid query seed_id")
        if "op_payload" in row and row["op_payload"] is not None:
            if not isinstance(row["op_payload"], dict):
                raise ValueError("query op_payload must be an object")
            _validate_op_payload(row["op_payload"], "queries.op_payload")
        seen_queries.add(qid)

    if set(gold) != seen_queries:
        raise ValueError("gold must map every query ID")
    for gval in gold.values():
        if isinstance(gval, list):
            if any(not isinstance(item, str) or not item for item in gval):
                raise ValueError("gold IDs must be non-empty strings")
        elif isinstance(gval, dict):
            if not (set(gval) <= {"ids", "receipt", "receipt_by_op"}) or "ids" not in gval:
                raise ValueError("gold object must contain ids and optional receipt")
            if "receipt_by_op" in gval:
                rbo = gval["receipt_by_op"]
                if not isinstance(rbo, dict) or any(
                    not isinstance(k, str) or not k or not isinstance(v, dict)
                    for k, v in rbo.items()
                ):
                    raise ValueError("gold.receipt_by_op must map operation IDs to receipt objects")
            if not isinstance(gval["ids"], list) or any(
                not isinstance(item, str) or not item for item in gval["ids"]
            ):
                raise ValueError("gold.ids must be non-empty strings")
            if "receipt" in gval and not isinstance(gval["receipt"], dict):
                raise ValueError("gold.receipt must be an object")
        else:
            raise ValueError("gold entries must be list or {ids, receipt}")

    if "oracles" in fixture:
        oracles = fixture["oracles"]
        oracle_mode = fixture.get("oracle_mode", "ids")
        if oracle_mode == "receipt":
            if not isinstance(oracles, dict) or any(
                not isinstance(operation, str)
                or not isinstance(by_query, dict)
                or set(by_query) != seen_queries
                or any(not isinstance(receipt, dict) for receipt in by_query.values())
                for operation, by_query in oracles.items()
            ):
                raise ValueError(
                    "fixture receipt oracles must map operation and every query to receipt objects"
                )
        elif not isinstance(oracles, dict) or any(
            not isinstance(operation, str)
            or not isinstance(by_query, dict)
            or set(by_query) != seen_queries
            or any(
                not isinstance(ids, list)
                or any(not isinstance(identifier, str) for identifier in ids)
                for ids in by_query.values()
            )
            for operation, by_query in oracles.items()
        ):
            raise ValueError(
                "fixture oracles must map operation and every query to IDs"
            )
    return fixture


def _load_fixture(binding: dict[str, str]) -> dict[str, Any]:
    fixture = _read_json(_verified_binding(binding, "fixture"))
    if fixture.get("schema_version") == FIXTURE_SCHEMA_V2:
        return _validate_fixture_v2(fixture)
    _exact(
        fixture,
        "fixture",
        {"schema_version", "corpus", "queries", "gold"}
        | ({"oracles"} if "oracles" in fixture else set())
        | ({"parity"} if "parity" in fixture else set()),
    )
    if fixture["schema_version"] != FIXTURE_SCHEMA_V1:
        raise ValueError("fixture version mismatch")
    corpus, queries, gold = fixture["corpus"], fixture["queries"], fixture["gold"]
    if (
        not isinstance(corpus, list)
        or not corpus
        or not isinstance(queries, list)
        or not queries
        or not isinstance(gold, dict)
    ):
        raise ValueError("fixture corpus, queries, or gold shape invalid")
    seen_docs: set[str] = set()
    for row in corpus:
        item = _exact(row, "corpus row", {"id", "body"})
        if (
            not isinstance(item["id"], str)
            or not item["id"]
            or item["id"] in seen_docs
            or not isinstance(item["body"], str)
        ):
            raise ValueError("invalid corpus row")
        seen_docs.add(item["id"])
    seen_queries: set[str] = set()
    for row in queries:
        item = _exact(row, "query row", {"id", "text"})
        if (
            not isinstance(item["id"], str)
            or not item["id"]
            or item["id"] in seen_queries
            or not isinstance(item["text"], str)
            or not item["text"]
        ):
            raise ValueError("invalid query row")
        seen_queries.add(item["id"])
    if set(gold) != seen_queries or any(
        not isinstance(ids, list)
        or any(not isinstance(item, str) or not item for item in ids)
        for ids in gold.values()
    ):
        raise ValueError("gold must map every query ID to relevance IDs")
    if "oracles" in fixture:
        oracles = fixture["oracles"]
        oracle_mode = fixture.get("oracle_mode", "ids")
        if oracle_mode == "receipt":
            if not isinstance(oracles, dict) or any(
                not isinstance(operation, str)
                or not isinstance(by_query, dict)
                or set(by_query) != seen_queries
                or any(not isinstance(receipt, dict) for receipt in by_query.values())
                for operation, by_query in oracles.items()
            ):
                raise ValueError(
                    "fixture receipt oracles must map operation and every query to receipt objects"
                )
        elif not isinstance(oracles, dict) or any(
            not isinstance(operation, str)
            or not isinstance(by_query, dict)
            or set(by_query) != seen_queries
            or any(
                not isinstance(ids, list)
                or any(not isinstance(identifier, str) for identifier in ids)
                for ids in by_query.values()
            )
            for operation, by_query in oracles.items()
        ):
            raise ValueError(
                "fixture oracles must map operation and every query to IDs"
            )
    return fixture


def _expected_receipt_for_query(
    case: dict[str, Any], fixture: dict[str, Any], query_id: str
) -> dict[str, Any] | None:
    """Resolve the explicit expected receipt dict for ``(case, query_id)`` if declared."""
    op_id = case["operation_id"]
    oracles = fixture.get("oracles")
    if isinstance(oracles, dict):
        by_query = oracles.get(op_id)
        if isinstance(by_query, dict) and query_id in by_query:
            val = by_query[query_id]
            if isinstance(val, dict):
                return val
            raise ValueError(
                "receipt oracle mode requires expected receipt dict, not ID list"
            )
    gold_entry = fixture.get("gold", {}).get(query_id)
    if isinstance(gold_entry, dict):
        receipt_by_op = gold_entry.get("receipt_by_op")
        if isinstance(receipt_by_op, dict) and op_id in receipt_by_op:
            expected = receipt_by_op[op_id]
            if not isinstance(expected, dict):
                raise ValueError("gold.receipt_by_op entry must be a receipt dict")
            return expected
        if "receipt" in gold_entry:
            expected = gold_entry["receipt"]
            if not isinstance(expected, dict):
                raise ValueError("gold.receipt entry must be a receipt dict")
            return expected
    return None


def _check_oracle(
    case: dict[str, Any],
    fixture: dict[str, Any],
    ordered_ids: dict[str, list[str]],
    seen_receipts: dict[str, dict[str, Any]] | None = None,
) -> str:
    """Verify binding correctness independently of retrieval relevance gold."""
    if fixture.get("oracle_mode") == "receipt":
        query_ids = [q["id"] for q in fixture["queries"]]
        expected_receipts: dict[str, dict[str, Any]] = {}
        for qid in query_ids:
            expected_receipt = _expected_receipt_for_query(case, fixture, qid)
            if expected_receipt is None:
                if case["family"] == "latency_capacity":
                    raise ValueError(
                        "latency receipt case requires an explicit expected receipt oracle"
                    )
                return "unverified"
            expected_receipts[qid] = expected_receipt
        if seen_receipts is None or set(seen_receipts) != set(query_ids):
            raise ValueError(
                "receipt oracle verification requires observed driver receipts for every query"
            )
        for qid, expected_receipt in expected_receipts.items():
            observed = seen_receipts.get(qid)
            if not isinstance(observed, dict) or observed != expected_receipt:
                raise ValueError("driver receipt differs from operation oracle")
        return "verified"

    expected = fixture.get("oracles", {}).get(case["operation_id"])
    if expected is None:
        if case["family"] == "latency_capacity":
            raise ValueError("latency case requires an exact operation oracle")
        return "unverified"
    if ordered_ids != expected:
        raise ValueError("driver output differs from operation oracle")
    return "verified"


def _publishable_metrics(
    case: dict[str, Any], metrics: dict[str, float], oracle_status: str
) -> dict[str, float]:
    if case["family"] == "retrieval" and oracle_status != "verified":
        return {
            key: value
            for key, value in metrics.items()
            if key not in {"p50_ms", "p95_ms", "p99_ms", "ci95_low_ms", "ci95_high_ms", "queries_per_s"}
        }
    return metrics


def _load_arm(sdk: str, binding: dict[str, str]) -> dict[str, Any]:
    arm = _exact(
        _read_json(_verified_binding(binding, f"{sdk} arm")),
        f"{sdk} arm",
        {
            "schema_version",
            "sdk",
            "sdk_version",
            "engine_revision",
            "dependency_closure_sha256",
            "wrapper_sha256",
            "features",
            "device",
            "runtime",
            "driver",
            "native",
            "bootstrap_cli",
        }
        | ({"package_root"} if isinstance(_read_json(_verified_binding(binding, f"{sdk} arm")), dict)
           and "package_root" in _read_json(_verified_binding(binding, f"{sdk} arm")) else set()),
    )
    if arm["schema_version"] != "sdk.arm.v1" or arm["sdk"] != sdk:
        raise ValueError("arm schema or SDK mismatch")
    for name in ("sdk_version", "engine_revision"):
        if not isinstance(arm[name], str) or not arm[name]:
            raise ValueError(f"arm.{name} must be nonempty")
    if (
        not isinstance(arm["dependency_closure_sha256"], str)
        or _SHA256.fullmatch(arm["dependency_closure_sha256"]) is None
    ):
        raise ValueError("arm dependency closure digest invalid")
    if (
        not isinstance(arm["wrapper_sha256"], str)
        or _SHA256.fullmatch(arm["wrapper_sha256"]) is None
    ):
        raise ValueError("arm wrapper digest invalid")
    if not isinstance(arm["features"], list) or any(
        not isinstance(item, str) for item in arm["features"]
    ):
        raise ValueError("arm features invalid")
    if arm["device"] not in {"cpu", "cuda", "orin"}:
        raise ValueError("arm device must be cpu, cuda, or orin")
    for name in ("runtime", "driver", "native", "bootstrap_cli"):
        _verified_binding(arm[name], f"arm.{name}")
    if "package_root" in arm and (sdk != "typescript" or not Path(arm["package_root"]).is_absolute()):
        raise ValueError("package_root is an absolute TypeScript package directory")
    if (
        wrapper_sha256(sdk, arm["native"]["sha256"], arm["native"]["path"], arm.get("package_root"))
        != arm["wrapper_sha256"]
    ):
        raise ValueError("arm public wrapper digest drift")
    return arm


def _driver_command(arm: dict[str, Any], request_path: Path) -> list[str]:
    sdk = arm["sdk"]
    runtime = arm["runtime"]["path"]
    driver = arm["driver"]["path"]
    if sdk == "python":
        if (
            Path(driver).resolve()
            != (_ROOT / "experiments/sdk_drivers/python_driver.py").resolve()
        ):
            raise ValueError("Python driver is not the fixed repository module")
        return [
            runtime,
            "-m",
            "experiments.sdk_drivers.python_driver",
            str(request_path),
        ]
    if sdk == "typescript":
        if (
            Path(driver).resolve()
            != (_ROOT / "experiments/sdk_drivers/typescript_driver.mjs").resolve()
        ):
            raise ValueError("TypeScript driver is not the fixed repository module")
        return [runtime, driver, str(request_path)]
    if sdk == "mcp":
        if (
            Path(driver).resolve()
            != (_ROOT / "experiments/sdk_drivers/mcp_driver.py").resolve()
        ):
            raise ValueError("MCP driver is not the fixed repository module")
        return [
            runtime,
            "-m",
            "experiments.sdk_drivers.mcp_driver",
            str(request_path),
        ]
    if Path(driver).resolve() != Path(arm["native"]["path"]).resolve():
        raise ValueError("Rust driver binary must be its attested native artifact")
    return [driver, str(request_path)]


def _invoke_driver(
    arm: dict[str, Any], request: dict[str, Any], root: Path, timeout_s: int
) -> dict[str, Any]:
    request_path = root / "request.json"
    _write_json(request_path, request)
    for name in ("runtime", "driver", "native"):
        _verified_binding(arm[name], f"arm.{name}")
    command = _driver_command(arm, request_path)
    environment = dict(os.environ)
    module_roots = [str(_ROOT)]
    if arm["sdk"] == "python":
        module_roots.append(str(Path(arm["native"]["path"]).resolve().parent.parent))
    environment["PYTHONPATH"] = os.pathsep.join(module_roots)
    process = subprocess.Popen(
        command,
        cwd=_ROOT,
        env=environment,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )
    try:
        stdout, stderr = process.communicate(timeout=timeout_s)
    except subprocess.TimeoutExpired as exc:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.communicate()
        raise TimeoutError("SDK driver timed out") from exc
    (root / "stderr.log").write_text(stderr, encoding="utf-8")
    if process.returncode != 0 or not stdout.strip():
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        raise ValueError("SDK driver failed or returned no response")
    try:
        os.killpg(process.pid, 0)
    except ProcessLookupError:
        pass
    else:
        os.killpg(process.pid, signal.SIGKILL)
        raise ValueError("SDK driver descendants survived process exit")
    response = json.loads(stdout, object_pairs_hook=_unique_object)
    expected_schema = request.get("schema_version", DRIVER_SCHEMA)
    if (
        not isinstance(response, dict)
        or expected_schema not in DRIVER_SCHEMAS
        or response.get("schema_version") != expected_schema
        or response.get("sdk") != arm["sdk"]
    ):
        raise ValueError("SDK driver protocol mismatch")
    return response


def parity_fixture(fixture: dict[str, Any]) -> dict[str, Any]:
    """The parity case carried by a suite fixture, with its corpus and queries."""
    return {**fixture["parity"], "corpus": fixture["corpus"], "queries": fixture["queries"]}


def suite_fixture(parity: dict[str, Any]) -> dict[str, Any]:
    """An ``sdk.fixture.v1`` document for one parity case (no relevance gold)."""
    meta = {key: value for key, value in parity.items() if key not in {"corpus", "queries"}}
    return {"schema_version": "sdk.fixture.v1", "corpus": parity["corpus"], "queries": parity["queries"],
            "gold": {query["id"]: [] for query in parity["queries"]}, "parity": meta}


def _checkpoint_and_verify_wal(database_path: Path) -> None:
    conn = sqlite3.connect(str(database_path))
    try:
        conn.execute("PRAGMA wal_checkpoint(TRUNCATE);").fetchall()
    finally:
        conn.close()
    for suffix in ("-wal", "-shm"):
        sidecar = Path(f"{database_path}{suffix}")
        if sidecar.exists() and sidecar.stat().st_size != 0:
            raise ValueError(f"SQLite {suffix} sidecar non-empty after WAL checkpoint")


def _materialize_isolated_databases(
    isolated_root: Path,
    database_path: Path,
    queries: list[dict[str, Any]],
    warmup_per_query: int,
    cache_state: str | None = None,
) -> tuple[dict[str, str], dict[str, list[str]]]:
    if (
        cache_state
        in {
            "cold",
            "first_pass_after_populated_reopen",
            "process_cold_open",
            "zero_warmup_shared_process",
            "zero_warmup_per_query_open",
        }
        and warmup_per_query > 0
    ):
        raise ValueError("cold or first-pass cache state cannot have query warmup")
    isolated_root.mkdir(parents=True, mode=0o700, exist_ok=True)
    query_database_paths: dict[str, str] = {}
    warmup_database_paths: dict[str, list[str]] = {}
    for query in queries:
        qid = query["id"]
        q_dest = isolated_root / f"query-{qid}.sqlite"
        shutil.copy2(database_path, q_dest)
        query_database_paths[qid] = str(q_dest)
        if warmup_per_query > 0:
            warmups: list[str] = []
            for w_idx in range(warmup_per_query):
                w_dest = isolated_root / f"warmup-{qid}-{w_idx}.sqlite"
                shutil.copy2(database_path, w_dest)
                warmups.append(str(w_dest))
            warmup_database_paths[qid] = warmups
    return query_database_paths, warmup_database_paths


def _build_node_provenance(row: dict[str, Any]) -> dict[str, Any] | None:
    prov = row.get("provenance")
    if isinstance(prov, dict):
        return prov
    return {
        "schema_version": 1,
        "role": "canonical",
        "artifact_revision_id": f"art:{row['id']}",
        "source_version_id": f"sv:{row['id']}",
    }


def _build_edge_provenance(
    edge: dict[str, Any],
    idx: int,
    node_meta_by_source: dict[str, tuple[str, str, str]],
    node_meta_by_id: dict[str, tuple[str, str, str, str]],
) -> dict[str, Any]:
    prov = edge.get("provenance")
    if isinstance(prov, dict):
        return prov
    source_meta = node_meta_by_source.get(edge["source_id"])
    if source_meta is None:
        from_meta = node_meta_by_id.get(edge["from"])
        if from_meta is not None:
            source_meta = (from_meta[0], from_meta[1], from_meta[2])
    if source_meta is None:
        raise ValueError(
            f"cannot synthesize derived edge provenance for source_id={edge['source_id']!r}"
        )
    art_rev_id, sv_id, body = source_meta
    return {
        "schema_version": 1,
        "role": "derived",
        "artifact_revision_id": f"art:edge:{idx}:{edge['kind']}:{edge['from']}:{edge['to']}",
        "source_version_id": sv_id,
        "source_revision_id": art_rev_id,
        "source_locator": {"kind": "whole_body"},
        "canonical_source_hash": {
            "algorithm": "sha256",
            "digest_hex": hashlib.sha256(body.encode("utf-8")).hexdigest(),
        },
    }


def _prepare_repetition(
    root: Path,
    arm: dict[str, Any],
    fixture: dict[str, Any],
    repetition: int,
    setup: str = "canonical-nodes-v1",
    *,
    operation_id: str | None = None,
    warmup_per_query: int = 0,
    cache_state: str | None = None,
    use_default_embedder: bool = False,
) -> tuple[Path, dict[str, Any]]:
    dense = setup == "parity-dense-v1" or use_default_embedder
    hw_device = "cuda:0" if (dense and arm["device"] in {"cuda", "orin"}) else "cpu"
    import time

    ingest_started = time.perf_counter_ns()
    prepared = prepare_test_database(
        root,
        test_id=f"rep-{repetition}",
        embed_device=hw_device,
        rerank_device=hw_device,
        embedder="default" if dense else "none",
        warm_cache=dense,
        check_reranker=False,
        fathomdb_bin=arm["bootstrap_cli"]["path"],
    )
    if setup in PARITY_SETUPS:
        populate_parity_database(prepared.database_path, parity_fixture(fixture))
        _checkpoint_and_verify_wal(prepared.database_path)
        ingest_to_ready_ms = (time.perf_counter_ns() - ingest_started) / 1_000_000.0
        return prepared.database_path, {
            "setup_sha256": _digest(prepared.config_path),
            "doctor_sha256": _digest(prepared.doctor_path),
            "database_sha256": _digest(prepared.database_path),
            "database_bytes": _database_bytes(prepared.database_path),
            "ingest_to_ready_ms": ingest_to_ready_ms,
            "bootstrap": _bootstrap_identity(),
        }
    from fathomdb import Engine, EngineConfig, ProjectionSpec, ScopePolicy

    is_v2 = fixture.get("schema_version") == FIXTURE_SCHEMA_V2
    open_kwargs: dict[str, Any] = {"use_default_embedder": use_default_embedder}
    if is_v2:
        scope_cfg = fixture.get("scope_policy", "unscoped")
        scope_policy = (
            ScopePolicy.unscoped()
            if scope_cfg == "unscoped"
            else ScopePolicy.single(scope_cfg["scoped"])
        )
        open_kwargs["config"] = EngineConfig(scope_policy=scope_policy)

    engine = Engine.open(str(prepared.database_path), **open_kwargs)
    try:
        if is_v2 and fixture.get("projections"):
            specs = []
            for spec in fixture["projections"]:
                raw_roles = set(spec["roles"])
                has_fts = "searchable" in raw_roles
                has_vector = "vector" in raw_roles
                sdk_roles = {
                    "searchable" if r == "vector" else r for r in raw_roles
                }
                specs.append(
                    ProjectionSpec(
                        name=spec["name"],
                        roles=frozenset(sdk_roles),
                        fts=has_fts,
                        vector=has_vector,
                        source=tuple(spec["source"]) if spec.get("source") is not None else None,
                        entity_class=spec["entity_class"],
                        vector_kinds=spec.get("vector_kinds"),
                    )
                )
            engine.configure_projections(specs)

        provenance_mode = bool(fixture.get("provenance_mode", False))
        node_meta_by_source: dict[str, tuple[str, str, str]] = {}
        node_meta_by_id: dict[str, tuple[str, str, str, str]] = {}
        rows = []
        for row in fixture["corpus"]:
            source_id = row.get("source_id", f"sdk:{row['id']}")
            item: dict[str, Any] = {
                "kind": row.get("kind", "doc"),
                "body": row["body"],
                "logical_id": row["id"],
                "source_id": source_id,
            }
            if row.get("properties") is not None:
                item["properties"] = row["properties"]
            if row.get("valid_from") is not None:
                item["valid_from"] = row["valid_from"]
            if row.get("valid_until") is not None:
                item["valid_until"] = row["valid_until"]
            use_prov = (
                isinstance(row.get("provenance"), dict)
                or row.get("provenance") is True
                or (provenance_mode and row.get("provenance") is not False)
            )
            if use_prov:
                prov = _build_node_provenance(row)
                assert prov is not None
                item["provenance"] = prov
                if prov.get("role") == "canonical":
                    art_id = prov["artifact_revision_id"]
                    sv_id = prov["source_version_id"]
                    node_meta_by_source[source_id] = (art_id, sv_id, row["body"])
                    node_meta_by_id[row["id"]] = (art_id, sv_id, row["body"], source_id)
            rows.append(item)
        engine.write(rows)
        if is_v2 and fixture.get("edges"):
            edge_items = []
            for idx, edge in enumerate(fixture["edges"]):
                edge_dict: dict[str, Any] = {
                    "kind": edge["kind"],
                    "from": edge["from"],
                    "to": edge["to"],
                    "source_id": edge["source_id"],
                }
                if edge.get("properties") is not None:
                    edge_dict["properties"] = edge["properties"]
                if edge.get("t_valid") is not None:
                    edge_dict["t_valid"] = edge["t_valid"]
                if edge.get("t_invalid") is not None:
                    edge_dict["t_invalid"] = edge["t_invalid"]
                use_edge_prov = (
                    isinstance(edge.get("provenance"), dict)
                    or edge.get("provenance") is True
                    or (provenance_mode and edge.get("provenance") is not False)
                )
                if use_edge_prov:
                    edge_dict["provenance"] = _build_edge_provenance(
                        edge, idx, node_meta_by_source, node_meta_by_id
                    )
                edge_items.append({"edge": edge_dict})
            engine.write(edge_items)
        engine.drain(timeout_s=300)
        if is_v2:
            deleted_rows = [row for row in fixture["corpus"] if row.get("deleted") is True]
            for row in deleted_rows:
                engine.transition(row["id"], "deleted")
            if deleted_rows:
                engine.drain(timeout_s=300)
    finally:
        engine.close()

    _checkpoint_and_verify_wal(prepared.database_path)
    ingest_to_ready_ms = (time.perf_counter_ns() - ingest_started) / 1_000_000.0
    witness: dict[str, Any] = {
        "setup_sha256": _digest(prepared.config_path),
        "doctor_sha256": _digest(prepared.doctor_path),
        "database_sha256": _digest(prepared.database_path),
        "database_bytes": _database_bytes(prepared.database_path),
        "ingest_to_ready_ms": ingest_to_ready_ms,
        "bootstrap": _bootstrap_identity(),
    }
    if operation_id in _ISOLATED_DB_OPS:
        q_paths, w_paths = _materialize_isolated_databases(
            root / f"rep-{repetition}-isolated",
            prepared.database_path,
            fixture["queries"],
            warmup_per_query,
            cache_state=cache_state,
        )
        witness["query_database_paths"] = q_paths
        witness["warmup_database_paths"] = w_paths
    return prepared.database_path, witness


def _database_bytes(path: Path) -> int:
    """Count the SQLite database plus any WAL and shared-memory sidecars."""
    return sum(
        candidate.stat().st_size
        for candidate in (path, Path(f"{path}-wal"), Path(f"{path}-shm"))
        if candidate.is_file()
    )


def _resource_metrics(
    case: dict[str, Any],
    setup_witnesses: list[dict[str, Any]],
    repetitions: list[dict[str, Any]],
) -> dict[str, int]:
    """Attribute storage to prepared state and peak RSS to each driver process."""
    if case["family"] != "latency_capacity" or not setup_witnesses or (
        len(setup_witnesses) != len(repetitions)
    ):
        raise ValueError("resource observations do not match repetitions")
    database_size = _database_metric(setup_witnesses)
    rss_values = [
        item.get("resources", {}).get("driver_peak_rss_bytes")
        if isinstance(item.get("resources"), dict) else None
        for item in repetitions
    ]
    if any(
        isinstance(value, bool) or not isinstance(value, int) or value <= 0
        for value in rss_values
    ):
        raise ValueError("resource observation missing or invalid")
    return {
        "database_bytes": database_size,
        "driver_peak_rss_bytes": max(rss_values),
    }


def _database_metric(setup_witnesses: list[dict[str, Any]]) -> int:
    if not setup_witnesses:
        raise ValueError("storage observation missing")
    values = [item.get("database_bytes") for item in setup_witnesses]
    if any(
        isinstance(value, bool) or not isinstance(value, int) or value <= 0
        for value in values
    ):
        raise ValueError("storage observation missing or invalid")
    return max(values)


def bootstrap_ci95(
    values: list[float], *, seed: int = 0, resamples: int = 1000
) -> tuple[float, float]:
    """Compute paired bootstrap 95% confidence interval for the sample mean."""
    if not values:
        raise ValueError("bootstrap_ci95 requires at least one observation")
    if len(values) == 1:
        return (float(values[0]), float(values[0]))
    rng = random.Random(seed)
    n = len(values)
    means: list[float] = []
    for _ in range(resamples):
        sample = [values[rng.randrange(n)] for _ in range(n)]
        means.append(sum(sample) / n)
    means.sort()
    low_idx = max(0, int(0.025 * (len(means) - 1)))
    high_idx = min(len(means) - 1, int(0.975 * (len(means) - 1)))
    return (means[low_idx], means[high_idx])


def _nearest(values: list[float], fraction: float) -> float:
    ordered = sorted(values)
    return ordered[max(0, math.ceil(len(ordered) * fraction) - 1)]


def _aggregate(
    case: dict[str, Any],
    samples: list[dict[str, Any]],
    fixture: dict[str, Any],
    *,
    seed: int = 0,
) -> tuple[dict[str, float], dict[str, list[str]], dict[str, dict[str, Any]]]:
    queries = [row["id"] for row in fixture["queries"]]
    expected_count = len(queries)
    if not samples or len(samples) % expected_count:
        raise ValueError("driver sample count differs from query set")
    oracle_mode = fixture.get("oracle_mode", "ids")
    ordered_ids: dict[str, list[str]] = {}
    seen_receipts: dict[str, dict[str, Any]] = {}
    times: list[float] = []
    expected_order = queries * (len(samples) // expected_count)
    if [sample.get("query_id") for sample in samples] != expected_order:
        raise ValueError("duplicate, missing, or out-of-order query in repetition")
    for sample in samples:
        allowed_keys = {"query_id", "elapsed_ns", "ids"}
        if isinstance(sample, dict) and "receipt" in sample:
            allowed_keys = {"query_id", "elapsed_ns", "ids", "receipt"}
        item = _exact(sample, "driver sample", allowed_keys)
        query_id = item["query_id"]
        if (
            query_id not in queries
            or not isinstance(item["elapsed_ns"], int)
            or item["elapsed_ns"] < 0
        ):
            raise ValueError("invalid driver sample")
        ids = item["ids"]
        if not isinstance(ids, list) or any(
            not isinstance(value, str) for value in ids
        ):
            raise ValueError("invalid driver IDs")
        if len(ids) != len(set(ids)):
            raise ValueError("duplicate result ID in a sample")
        if oracle_mode == "receipt":
            if ids:
                raise ValueError("receipt mode requires empty sample ids")
            receipt = item.get("receipt")
            if not isinstance(receipt, dict):
                raise ValueError("missing or invalid driver receipt")
            if query_id in seen_receipts and seen_receipts[query_id] != receipt:
                raise ValueError("inconsistent receipt across repetitions")
            gold_entry = fixture["gold"].get(query_id)
            if isinstance(gold_entry, dict):
                receipt_by_op = gold_entry.get("receipt_by_op")
                if isinstance(receipt_by_op, dict) and case["operation_id"] in receipt_by_op:
                    expected_receipt = receipt_by_op[case["operation_id"]]
                    if receipt != expected_receipt:
                        raise ValueError("driver receipt differs from gold receipt")
                elif "receipt" in gold_entry:
                    if receipt != gold_entry["receipt"]:
                        raise ValueError("driver receipt differs from gold receipt")
            seen_receipts[query_id] = receipt
        if (
            case["operation_id"]
            in {
                "engine.search_text_only",
                "engine.search_projected_text",
                "engine.search",
                "engine.search_frozen",
                "engine.search_with_evidence",
            }
            and len(ids) > case["arguments"]["limit"]
        ):
            raise ValueError("result count exceeds declared limit")
        if query_id in ordered_ids and ordered_ids[query_id] != ids:
            raise ValueError("inconsistent ordered IDs across repetitions")
        ordered_ids[query_id] = ids
        times.append(item["elapsed_ns"] / 1_000_000)
    if set(ordered_ids) != set(queries):
        raise ValueError("driver omitted a query")
    metrics: dict[str, float] = {"p50_ms": _nearest(times, 0.5)}
    if len(times) >= 2:
        ci_lo, ci_hi = bootstrap_ci95(times, seed=seed)
        metrics["ci95_low_ms"] = ci_lo
        metrics["ci95_high_ms"] = ci_hi
    if len(times) >= 20:
        metrics["p95_ms"] = _nearest(times, 0.95)
    if len(times) >= 100:
        metrics["p99_ms"] = _nearest(times, 0.99)
    if case["family"] == "latency_capacity" and sum(times) > 0:
        metrics["queries_per_s"] = 1000.0 * len(times) / sum(times)
    if case["family"] == "retrieval":
        found = 0
        total = 0
        reciprocal_ranks: list[float] = []
        discounted_gains: list[float] = []
        negative_count = 0
        abstained_count = 0
        for query_id, ids in ordered_ids.items():
            raw_gold = fixture["gold"][query_id]
            gold_ids = raw_gold["ids"] if isinstance(raw_gold, dict) else raw_gold
            gold = {f"l:{item}" for item in gold_ids}
            if not gold:
                negative_count += 1
                abstained_count += not ids
                continue
            found += len(set(ids[:10]) & gold)
            total += len(gold)
            rank = next(
                (index + 1 for index, item in enumerate(ids) if item in gold), None
            )
            reciprocal_ranks.append(1.0 / rank if rank is not None else 0.0)
            gain = sum(
                1.0 / math.log2(index + 2)
                for index, item in enumerate(ids[:10])
                if item in gold
            )
            ideal = sum(
                1.0 / math.log2(index + 2) for index in range(min(10, len(gold)))
            )
            discounted_gains.append(gain / ideal)
        if total:
            metrics["recall_at_10"] = found / total
            metrics["mrr"] = sum(reciprocal_ranks) / len(reciprocal_ranks)
            metrics["ndcg_at_10"] = sum(discounted_gains) / len(discounted_gains)
        if negative_count:
            metrics["negative_abstention"] = abstained_count / negative_count
    return metrics, ordered_ids, seen_receipts


def _write_retrieval_evidence(
    cell_root: Path,
    case: dict[str, Any],
    sdk: str,
    suite_attempt_id: str,
    ordered_ids: dict[str, list[str]],
    fixture: dict[str, Any],
) -> str:
    corpus = {f"l:{row['id']}": row for row in fixture["corpus"]}
    questions = []
    for query in fixture["queries"]:
        hits = []
        for identifier in ordered_ids[query["id"]]:
            if identifier not in corpus:
                raise ValueError("retrieval ID has no canonical fixture source")
            row = corpus[identifier]
            hits.append(
                {
                    "id": identifier,
                    "source_id": row.get("source_id", f"sdk:{row['id']}"),
                    "text": row["body"],
                }
            )
        questions.append({"id": query["id"], "hits": hits})
    _write_json(
        cell_root / "evidence.json",
        {
            "schema_version": "sdk.retrieval-evidence.v1",
            "suite_attempt_id": suite_attempt_id,
            "case_id": case["id"],
            "sdk": sdk,
            "questions": questions,
        },
    )
    return _digest(cell_root / "evidence.json")


def _driver_schema_for_cell(case: dict[str, Any], fixture: dict[str, Any]) -> str:
    if (
        fixture.get("schema_version") == FIXTURE_SCHEMA_V2
        or "scope_policy" in fixture
        or case["operation_id"] in _ISOLATED_DB_OPS
        or case["operation_id"] not in _V1_BASELINE_OPS
    ):
        return DRIVER_SCHEMA_V2
    return DRIVER_SCHEMA


def _begin_cell(
    *,
    plan: dict[str, Any],
    plan_sha: str,
    case: dict[str, Any],
    arm_binding: dict[str, Any],
    arm: dict[str, Any],
    fixture: dict[str, Any],
    output: Path,
    receipts_root: Path,
    suite_attempt_id: str,
    ts: datetime,
) -> dict[str, Any]:
    cell_root = output / f"{case['id']}-{arm['sdk']}"
    cell_root.mkdir(mode=0o700)
    driver_schema = _driver_schema_for_cell(case, fixture)
    state = {
        "plan": plan,
        "plan_sha": plan_sha,
        "case": case,
        "arm_binding": arm_binding,
        "arm": arm,
        "fixture": fixture,
        "driver_schema": driver_schema,
        "output": output,
        "receipts_root": receipts_root,
        "suite_attempt_id": suite_attempt_id,
        "ts": ts,
        "cell_root": cell_root,
        "all_samples": [],
        "setup_witnesses": [],
        "repetitions": [],
        "executed_warmup_queries": 0,
        "effective_warmup_per_query": plan["sampling"]["warmup_per_query"],
        "status": "complete",
        "reason": None,
    }
    capability_root = cell_root / "capabilities"
    capability_root.mkdir(mode=0o700)
    try:
        capabilities = _invoke_driver(
            arm,
            {"schema_version": driver_schema, "mode": "capabilities"},
            capability_root,
            10,
        )
        offered = capabilities.get("operations")
        if capabilities.get("status") != "complete" or not isinstance(offered, list):
            raise ValueError("SDK capability negotiation failed")
        requested = {
            "operation_id": case["operation_id"],
            "operation_version": case["operation_version"],
        }
        if requested not in offered:
            state["status"], state["reason"] = "blocked", "unsupported_operation"
    except Exception:
        state["status"], state["reason"] = "blocked", "capability_preflight_failed"
    return state


def _validate_driver_response(
    response: dict[str, Any],
    case: dict[str, Any],
    arm: dict[str, Any],
    expected_sample_count: int,
) -> tuple[dict[str, Any], dict[str, Any] | None, dict[str, Any], list[dict[str, Any]]]:
    if (
        response.get("operation_id") != case["operation_id"]
        or response.get("operation_version") != case["operation_version"]
    ):
        raise ValueError("driver operation identity mismatch")
    identity = response.get("identity")
    if (
        not isinstance(identity, dict)
        or identity.get("native_sha256") != arm["native"]["sha256"]
        or identity.get("sdk_version") != arm["sdk_version"]
    ):
        raise ValueError("driver native or SDK identity mismatch")
    resources = response.get("resources")
    if resources is not None and (
        not isinstance(resources, dict)
        or set(resources) != {"driver_peak_rss_bytes"}
        or isinstance(resources["driver_peak_rss_bytes"], bool)
        or not isinstance(resources["driver_peak_rss_bytes"], int)
        or resources["driver_peak_rss_bytes"] <= 0
    ):
        raise ValueError("invalid driver resource observation")
    effective = response.get("effective_options")
    requested_options = {
        key: value for key, value in case["arguments"].items() if key != "query_set"
    }
    if not isinstance(effective, dict) or any(
        effective.get(key) != value for key, value in requested_options.items()
    ):
        raise ValueError("driver effective options mismatch")
    samples = response.get("samples")
    if not isinstance(samples, list) or len(samples) != expected_sample_count:
        raise ValueError("driver sample count mismatch")
    return identity, resources, effective, samples


def _compute_execution_sampling_flags(
    plan_sampling: dict[str, Any], case: dict[str, Any]
) -> tuple[bool, bool, int]:
    """Return ``(is_cold_open, per_query_open, effective_warmup_per_query)`` for a cell."""
    use_default_embedder = bool((case.get("arguments") or {}).get("use_default_embedder", False))
    requested_cache_state = str(plan_sampling["cache_state"])
    is_cold_open = case.get("operation_id") == "engine.open" and (
        requested_cache_state
        in {"cold", "first_pass_after_populated_reopen", "process_cold_open"}
        or use_default_embedder
    )
    per_query_open = case.get("operation_id") == "engine.open"
    effective_warmup_per_query = (
        0 if is_cold_open else int(plan_sampling["warmup_per_query"])
    )
    return is_cold_open, per_query_open, effective_warmup_per_query


def _derive_effective_sampling(
    plan_sampling: dict[str, Any],
    case: dict[str, Any],
    *,
    is_cold_open: bool,
    per_query_open: bool,
    effective_warmup_per_query: int,
) -> dict[str, Any]:
    """Derive effective sampling metadata directly from the actual execution path."""
    requested = str(plan_sampling["cache_state"])
    eff_warmup = int(effective_warmup_per_query)
    if is_cold_open:
        if requested == "first_pass_after_populated_reopen":
            eff_cache_state = "first_pass_after_populated_reopen"
            cache_scope = "reopened_populated_db"
        else:
            eff_cache_state = "process_cold_open"
            cache_scope = "process_init_only"
        isolation_mode = "fresh_subprocess_per_query"
    else:
        isolation_mode = "per_query_open_shared_process" if per_query_open else "shared_process"
        if requested == "first_pass_after_populated_reopen":
            eff_cache_state = "first_pass_after_populated_reopen"
            cache_scope = "reopened_populated_db"
        elif requested == "cold":
            eff_cache_state = "cold"
            cache_scope = "no_warmup"
        elif requested == "process_cold_open":
            eff_cache_state = "process_cold_open"
            cache_scope = "no_warmup"
        elif requested == "steady_after_declared_warmup" and eff_warmup == 0:
            eff_cache_state = (
                "zero_warmup_per_query_open" if per_query_open else "zero_warmup_shared_process"
            )
            cache_scope = "no_warmup"
        elif requested in {"zero_warmup_shared_process", "zero_warmup_per_query_open"}:
            eff_cache_state = (
                "zero_warmup_per_query_open" if per_query_open else "zero_warmup_shared_process"
            )
            cache_scope = "no_warmup"
        elif requested == "steady_after_declared_warmup":
            eff_cache_state = "steady_after_declared_warmup"
            cache_scope = "declared_warmup"
        elif requested == "warm":
            eff_cache_state = "warm"
            cache_scope = "declared_warmup" if eff_warmup > 0 else "no_warmup"
        else:
            raise ValueError(f"unsupported cache_state: {requested!r}")
    return {
        **plan_sampling,
        "cache_state": eff_cache_state,
        "warmup_per_query": eff_warmup,
        "per_query_open": bool(per_query_open),
        "isolation_mode": isolation_mode,
        "cache_scope": cache_scope,
        "os_page_cache_dropped": False,
        "timeout_ms": 30000,
    }


def _derive_effective_sampling_for_case(
    plan_sampling: dict[str, Any], case: dict[str, Any]
) -> dict[str, Any]:
    """Compute effective sampling for ``(plan_sampling, case)`` without mutating inputs."""
    is_cold_open, per_query_open, effective_warmup_per_query = (
        _compute_execution_sampling_flags(plan_sampling, case)
    )
    return _derive_effective_sampling(
        plan_sampling,
        case,
        is_cold_open=is_cold_open,
        per_query_open=per_query_open,
        effective_warmup_per_query=effective_warmup_per_query,
    )


def _run_cell_repetition(state: dict[str, Any], repetition: int) -> None:
    if state["status"] != "complete":
        return
    plan, case, arm = state["plan"], state["case"], state["arm"]
    cell_root, fixture = state["cell_root"], state["fixture"]
    driver_schema = state.get("driver_schema") or _driver_schema_for_cell(case, fixture)
    rep_root = cell_root / f"run-{repetition}"
    rep_root.mkdir(mode=0o700)
    try:
        _verify_pinned(plan, state["arm_binding"], arm)
        use_default_embedder = bool(case["arguments"].get("use_default_embedder", False))
        is_cold_open, per_query_open, effective_warmup_per_query = (
            _compute_execution_sampling_flags(plan["sampling"], case)
        )
        effective_sampling = _derive_effective_sampling(
            plan["sampling"],
            case,
            is_cold_open=is_cold_open,
            per_query_open=per_query_open,
            effective_warmup_per_query=effective_warmup_per_query,
        )
        state["effective_warmup_per_query"] = effective_warmup_per_query
        state["effective_sampling"] = effective_sampling
        if case["setup"] in PARITY_SETUPS:
            database_path, setup_witness = _prepare_repetition(
                cell_root, arm, fixture, repetition, setup=case["setup"]
            )
        elif driver_schema == DRIVER_SCHEMA and not use_default_embedder:
            database_path, setup_witness = _prepare_repetition(
                cell_root, arm, fixture, repetition
            )
        else:
            database_path, setup_witness = _prepare_repetition(
                cell_root,
                arm,
                fixture,
                repetition,
                operation_id=case["operation_id"],
                warmup_per_query=effective_warmup_per_query,
                cache_state=effective_sampling["cache_state"],
                use_default_embedder=use_default_embedder,
            )
        query_database_paths = setup_witness.pop("query_database_paths", None)
        warmup_database_paths = setup_witness.pop("warmup_database_paths", None)
        if case["operation_id"] in _ISOLATED_DB_OPS and query_database_paths is None:
            query_database_paths, warmup_database_paths = _materialize_isolated_databases(
                rep_root / "isolated",
                database_path,
                fixture["queries"],
                effective_warmup_per_query,
                cache_state=effective_sampling["cache_state"],
            )
        state["setup_witnesses"].append(setup_witness)
        request: dict[str, Any] = {
            "schema_version": driver_schema,
            "mode": "run-repetition",
            "sdk": arm["sdk"],
            "operation_id": case["operation_id"],
            "operation_version": case["operation_version"],
            "database_path": str(database_path),
            "queries": fixture["queries"],
            "arguments": {
                key: value
                for key, value in case["arguments"].items()
                if key != "query_set"
            },
            "warmup_per_query": effective_warmup_per_query,
            "timeout_ms": 30000,
            "expected_native_sha256": arm["native"]["sha256"],
        }
        if driver_schema == DRIVER_SCHEMA_V2:
            if "scope_policy" in fixture:
                request["scope_policy"] = fixture["scope_policy"]
            if case["operation_id"] in _ISOLATED_DB_OPS and query_database_paths is not None:
                request["query_database_paths"] = query_database_paths
                if warmup_database_paths:
                    request["warmup_database_paths"] = warmup_database_paths
        parity = case["setup"] in PARITY_SETUPS
        if parity:
            request["normalizer"] = "ordered_hits"
        if "package_root" in arm:
            request["package_root"] = arm["package_root"]
        if arm["sdk"] == "mcp":
            request["mcp_bin"] = arm["native"]["path"]
            request["sdk_version"] = arm["sdk_version"]

        if case["operation_id"] == "engine.open" and not is_cold_open:
            request["per_query_open"] = True

        timeout_s = 120 if parity else 35
        if is_cold_open:
            assert query_database_paths is not None
            merged_samples: list[dict[str, Any]] = []
            peak_rss_values: list[int] = []
            last_identity: dict[str, Any] | None = None
            last_effective: dict[str, Any] | None = None
            for query in fixture["queries"]:
                qid = query["id"]
                sample_root = rep_root / "samples" / qid
                sample_root.mkdir(parents=True, mode=0o700)
                sample_request = {
                    **request,
                    "database_path": query_database_paths[qid],
                    "queries": [query],
                    "query_database_paths": {qid: query_database_paths[qid]},
                    "warmup_per_query": 0,
                    "per_query_open": True,
                }
                sample_request.pop("warmup_database_paths", None)
                sample_response = _invoke_driver(arm, sample_request, sample_root, timeout_s)
                _write_json(sample_root / "response.json", sample_response)
                if sample_response.get("status") != "complete":
                    state["status"] = "blocked"
                    state["reason"] = str(
                        sample_response.get("error", {}).get("kind")
                        or sample_response.get("error", {}).get("code")
                        or "driver_blocked"
                    )
                    return
                last_identity, sample_resources, last_effective, q_samples = _validate_driver_response(
                    sample_response, case, arm, 1
                )
                merged_samples.extend(q_samples)
                if sample_resources is not None:
                    peak_rss_values.append(sample_resources["driver_peak_rss_bytes"])
            assert last_identity is not None and last_effective is not None
            identity = last_identity
            effective = last_effective
            samples = merged_samples
            resources = (
                {"driver_peak_rss_bytes": max(peak_rss_values)}
                if len(peak_rss_values) == len(fixture["queries"])
                else None
            )
            response = {
                "schema_version": driver_schema,
                "sdk": arm["sdk"],
                "status": "complete",
                "operation_id": case["operation_id"],
                "operation_version": case["operation_version"],
                "identity": identity,
                "effective_options": effective,
                "resources": resources,
                "samples": samples,
            }
            _write_json(rep_root / "response.json", response)
        else:
            response = _invoke_driver(arm, request, rep_root, timeout_s)
            _write_json(rep_root / "response.json", response)
            if response.get("status") != "complete":
                state["status"] = "blocked"
                state["reason"] = str(
                    response.get("error", {}).get("kind")
                    or response.get("error", {}).get("code")
                    or "driver_blocked"
                )
                return
            identity, resources, effective, samples = _validate_driver_response(
                response, case, arm, len(fixture["queries"])
            )
        repetition_record = {
            "identity": identity,
            "effective_options": effective,
            "resources": resources,
            "warmup_per_query": effective_warmup_per_query,
            "response_sha256": _digest(rep_root / "response.json"),
        }
        if parity:
            observed = {sample["query_id"]: sample.pop("hits", None) for sample in samples}
            repetition_record["parity"] = _check_parity_repetition(
                state, database_path, case, observed, rep_root
            )
        state["repetitions"].append(repetition_record)
        state["executed_warmup_queries"] = state.get("executed_warmup_queries", 0) + (
            len(fixture["queries"]) * effective_warmup_per_query
        )
        state["all_samples"].extend(samples)
        _verify_pinned(plan, state["arm_binding"], arm)
    except Exception as exc:
        state["status"], state["reason"] = "blocked", type(exc).__name__
        (rep_root / "error.log").write_text(str(exc), encoding="utf-8")


def _check_parity_repetition(
    state: dict[str, Any], database_path: Path, case: dict[str, Any],
    observed: dict[str, Any], rep_root: Path,
) -> dict[str, Any]:
    """Compare one SDK repetition's hits with the in-process Python oracle on the same file."""
    from fathomdb import _fathomdb

    oracle_native = _digest(Path(_fathomdb.__file__).resolve(strict=True))
    python_arms = [arm for arm in state["plan"]["arms"] if arm["sdk"] == "python"]
    if python_arms:
        python_native = _load_arm("python", python_arms[0]["artifact"])["native"]["sha256"]
        if oracle_native != python_native:
            raise ValueError("parity oracle is not the Python arm's native build")
    expected = python_oracle(database_path, parity_fixture(state["fixture"]), filter=case["arguments"]["filter"]
                             if "filter" in case["arguments"] else None)
    problems = compare_parity(expected, observed)
    _write_json(rep_root / "parity.json", {"schema_version": "sdk.parity-check.v1", "oracle_native_sha256":
                                            oracle_native, "expected": expected, "observed": observed,
                                            "problems": problems})
    if problems:
        raise ValueError(f"parity mismatch: {problems[:3]}")
    return {"status": "equal", "oracle_native_sha256": oracle_native,
            "parity_sha256": _digest(rep_root / "parity.json"), "hits": sum(len(v) for v in expected.values())}


def _finish_cell(state: dict[str, Any]) -> dict[str, Any]:
    plan, case, arm = state["plan"], state["case"], state["arm"]
    cell_root, fixture = state["cell_root"], state["fixture"]
    if state["status"] == "complete":
        try:
            _verify_pinned(plan, state["arm_binding"], arm)
        except (OSError, ValueError):
            state["status"], state["reason"] = "blocked", "artifact_digest_drift"
    metrics: dict[str, float] = {}
    ordered_ids: dict[str, list[str]] = {}
    evidence_sha256: str | None = None
    oracle_status = "unverified"
    if state["status"] == "complete":
        try:
            metrics, ordered_ids, seen_receipts = _aggregate(
                case, state["all_samples"], fixture, seed=plan["sampling"]["seed"]
            )
            oracle_status = (
                "verified"
                if case["setup"] in PARITY_SETUPS
                else _check_oracle(case, fixture, ordered_ids, seen_receipts)
            )
            metrics = _publishable_metrics(case, metrics, oracle_status)
            if case["family"] == "latency_capacity":
                ingest_vals = [
                    float(w["ingest_to_ready_ms"])
                    for w in state["setup_witnesses"]
                    if isinstance(w.get("ingest_to_ready_ms"), (int, float))
                ]
                if ingest_vals:
                    metrics["ingest_to_ready_ms"] = _nearest(ingest_vals, 0.5)
                try:
                    metrics["database_bytes"] = _database_metric(state["setup_witnesses"])
                except ValueError:
                    pass
                try:
                    metrics.update(_resource_metrics(
                        case, state["setup_witnesses"], state["repetitions"]
                    ))
                except ValueError:
                    pass
            required_metrics = set(plan["output"]["metrics"]) & _METRICS[case["family"]]
            if required_metrics - set(metrics):
                raise ValueError("required metric unavailable at sample count")
            if case["family"] == "retrieval":
                evidence_sha256 = _write_retrieval_evidence(
                    cell_root,
                    case,
                    arm["sdk"],
                    state["suite_attempt_id"],
                    ordered_ids,
                    fixture,
                )
        except ValueError as exc:
            state["status"], state["reason"] = "blocked", "invalid_samples"
            (cell_root / "aggregate-error.log").write_text(str(exc), encoding="utf-8")
            metrics, ordered_ids = {}, {}
    effective_sampling = state.get("effective_sampling") or _derive_effective_sampling_for_case(
        plan["sampling"], case
    )
    result = {
        "schema_version": RESULT_SCHEMA,
        "suite_id": plan["suite_id"],
        "suite_attempt_id": state["suite_attempt_id"],
        "case_id": case["id"],
        "sdk": arm["sdk"],
        "axis": "sdk",
        "family": case["family"],
        "producer": "driver",
        "operation_id": case["operation_id"],
        "operation_version": case["operation_version"],
        **({"scale_tier": case["scale_tier"]} if "scale_tier" in case else {}),
        "status": state["status"],
        "reason": state["reason"],
        "metrics": metrics,
        "ordered_ids": ordered_ids,
        "oracle_status": oracle_status,
        "source_provenance": "unverified",
        "sampling": effective_sampling,
        "requested_sampling": dict(plan["sampling"]),
        "samples": state["all_samples"] if state["status"] == "complete" else [],
        "work_counts": {
            "timed_queries": len(state["all_samples"]),
            "warmup_queries": state.get(
                "executed_warmup_queries",
                len(fixture["queries"])
                * effective_sampling["warmup_per_query"]
                * len(state["repetitions"]),
            ),
        },
        "repetitions": state["repetitions"],
        "setup_witnesses": state["setup_witnesses"],
    }
    if case["family"] == "retrieval" and state["status"] == "complete":
        result["evidence_sha256"] = evidence_sha256
    return _persist_cell(
        plan=plan,
        plan_sha=state["plan_sha"],
        case=case,
        arm_binding=state["arm_binding"],
        arm=arm,
        output=state["output"],
        receipts_root=state["receipts_root"],
        suite_attempt_id=state["suite_attempt_id"],
        ts=state["ts"],
        result=result,
        effective_warmup_per_query=effective_sampling["warmup_per_query"],
        effective_sampling=effective_sampling,
    )


def _cell(
    *,
    plan: dict[str, Any],
    plan_sha: str,
    case: dict[str, Any],
    arm_binding: dict[str, Any],
    arm: dict[str, Any],
    fixture: dict[str, Any],
    output: Path,
    receipts_root: Path,
    suite_attempt_id: str,
    ts: datetime,
) -> dict[str, Any]:
    """Run a standalone cell while retaining the suite's single-cell API."""
    state = _begin_cell(
        plan=plan,
        plan_sha=plan_sha,
        case=case,
        arm_binding=arm_binding,
        arm=arm,
        fixture=fixture,
        output=output,
        receipts_root=receipts_root,
        suite_attempt_id=suite_attempt_id,
        ts=ts,
    )
    for repetition in range(plan["sampling"]["repetitions"]):
        _run_cell_repetition(state, repetition)
    return _finish_cell(state)


def _persist_cell(
    *,
    plan: dict[str, Any],
    plan_sha: str,
    case: dict[str, Any],
    arm_binding: dict[str, Any],
    arm: dict[str, Any],
    output: Path,
    receipts_root: Path,
    suite_attempt_id: str,
    ts: datetime,
    result: dict[str, Any],
    effective_warmup_per_query: int | None = None,
    effective_sampling: dict[str, Any] | None = None,
) -> dict[str, Any]:
    sdk = arm["sdk"]
    cell_id = f"{case['id']}-{sdk}"
    cell_root = output / cell_id
    status = result["status"]
    metrics = result["metrics"]
    if effective_sampling is not None:
        resolved_sampling = dict(effective_sampling)
    else:
        is_cold_open, per_query_open, derived_warmup = _compute_execution_sampling_flags(
            plan["sampling"], case
        )
        eff_warmup = (
            effective_warmup_per_query
            if effective_warmup_per_query is not None
            else derived_warmup
        )
        resolved_sampling = _derive_effective_sampling(
            plan["sampling"],
            case,
            is_cold_open=is_cold_open,
            per_query_open=per_query_open,
            effective_warmup_per_query=eff_warmup,
        )
    requested_sampling = dict(plan["sampling"])
    # Assert internal consistency between effective sampling and executed work_counts
    if status == "complete" and isinstance(result.get("work_counts"), dict):
        executed_warmups = int(result["work_counts"].get("warmup_queries", 0))
        if resolved_sampling["warmup_per_query"] == 0:
            if executed_warmups != 0:
                raise ValueError(
                    "inconsistent receipt: effective warmup_per_query=0 with non-zero warmup_queries"
                )
            if resolved_sampling["cache_state"] == "steady_after_declared_warmup":
                raise ValueError(
                    "inconsistent receipt: steady_after_declared_warmup cannot have warmup_per_query=0"
                )
        elif resolved_sampling["cache_state"] in {
            "cold",
            "first_pass_after_populated_reopen",
            "process_cold_open",
            "zero_warmup_shared_process",
            "zero_warmup_per_query_open",
        }:
            raise ValueError(
                f"inconsistent receipt: {resolved_sampling['cache_state']!r} cannot have warmup_per_query > 0"
            )
    result_sha = _write_json(cell_root / "result.json", result)
    safe_config = {
        "schema_version": "sdk.receipt-config.v1",
        "program_track": plan["program_track"],
        "suite_id": plan["suite_id"],
        "suite_config_sha256": plan_sha,
        "case_id": case["id"],
        "family": case["family"],
        "operation_id": case["operation_id"],
        "operation_version": case["operation_version"],
        **({"scale_tier": case["scale_tier"]} if "scale_tier" in case else {}),
        "sdk": sdk,
        "arguments": _safe_arguments(case),
        "sampling": resolved_sampling,
        "requested_sampling": requested_sampling,
        "fixture_sha256": plan["fixtures"]["manifest"]["sha256"],
        "arm_manifest_sha256": arm_binding["artifact"]["sha256"],
        "engine_revision": arm["engine_revision"],
        "dependency_closure_sha256": arm["dependency_closure_sha256"],
        "native_sha256": arm["native"]["sha256"],
        "driver_sha256": arm["driver"]["sha256"],
    }
    execution_config = {
        "schema_version": "sdk.execution-config.v1",
        "plan": plan,
        "arm": arm,
        "case": case,
        "sampling": resolved_sampling,
        "requested_sampling": requested_sampling,
    }
    execution_config_sha = _write_json(
        cell_root / "execution-config.json", execution_config
    )
    witness = {
        "schema_version": "sdk.execution.v1",
        "suite_attempt_id": suite_attempt_id,
        "case_id": case["id"],
        "sdk": sdk,
        "execution_config_sha256": execution_config_sha,
        "receipt_config_sha256": _lib.config_sha256(safe_config),
        "result_sha256": result_sha,
        "status": status,
        "result_locator": str(cell_root / "result.json"),
        "host": {
            "system": platform.system(),
            "machine": platform.machine(),
            "cores": os.cpu_count(),
        },
    }
    witness_sha = _write_json(cell_root / "execution.json", witness)
    experiment = f"sdk-{plan['suite_id']}-{case['id']}-{sdk}-{suite_attempt_id}"
    run_id = _lib.make_run_id(experiment, ts, _lib.config_sha256(safe_config))
    run_dir = receipts_root / "runs" / run_id
    if run_id in _lib.index_run_ids(receipts_root / "index.jsonl"):
        raise ValueError("cell run ID already exists in the index")
    run_dir.mkdir(parents=True, exist_ok=False)
    written_id, _ = _lib.write_record(
        experiment,
        ts=ts,
        config_obj=safe_config,
        metrics={
            **metrics,
            "result_sha256": result_sha,
            "execution_witness_sha256": witness_sha,
            "status": status,
        },
        verdict=status,
        read="sdk benchmark cell",
        code={**_lib.git_info(), "baseline_commit": None},
        corpus={
            "source": None,
            "manifest_sha256": plan["fixtures"]["manifest"]["sha256"],
            "datasets": [],
        },
        seeds={"sampling": plan["sampling"]["seed"]},
        env=_lib.env_info(key_deps={"sdk": sdk, "sdk_version": arm["sdk_version"]}),
        cost_usd=None,
        title=f"SDK {case['id']} {sdk}",
        headline=metrics,
        n=(
            result.get("sample_count", len(result.get("samples", [])))
            if status == "complete"
            else 0
        ),
        artifacts=[
            {"id": f"{cell_id}:result", "sha256": result_sha},
            {"id": f"{cell_id}:execution", "sha256": witness_sha},
        ],
        base_dir=receipts_root,
    )
    if written_id != run_id:
        raise ValueError("receipt run ID mismatch")
    return {
        "case_id": case["id"],
        "sdk": sdk,
        "run_id": run_id,
        "status": status,
        "result_sha256": result_sha,
        "witness_sha256": witness_sha,
    }


def _safe_arguments(case: dict[str, Any]) -> dict[str, Any]:
    if case["family"] != "answer":
        return {
            key: value
            for key, value in case["arguments"].items()
            if key not in {"op_payload", "query_database_paths", "warmup_database_paths"}
        }
    config = case["arguments"]["answer_config"]
    return {
        "answer_config_sha256": sdk_answer.validate_answer_config(config),
        "gold_sha256": config["gold_sha256"],
        "upstream_case_id": config["upstream"]["case_id"],
    }


def _answer_cell(
    *,
    plan: dict[str, Any],
    plan_sha: str,
    case: dict[str, Any],
    arm_binding: dict[str, Any],
    arm: dict[str, Any],
    output: Path,
    receipts_root: Path,
    suite_attempt_id: str,
    ts: datetime,
) -> dict[str, Any]:
    sdk = arm["sdk"]
    cell_root = output / f"{case['id']}-{sdk}"
    cell_root.mkdir(mode=0o700)
    config = case["arguments"]["answer_config"]
    try:
        _verify_pinned(plan, arm_binding, arm)
        upstream_id = config["upstream"]["case_id"]
        upstream_root = output / f"{upstream_id}-{sdk}"
        retrieval_bytes = (upstream_root / "result.json").read_bytes()
        evidence_bytes = (upstream_root / "evidence.json").read_bytes()
        retrieval_result = json.loads(retrieval_bytes, object_pairs_hook=_unique_object)
        evidence_sha256 = hashlib.sha256(evidence_bytes).hexdigest()
        if (
            not isinstance(retrieval_result, dict)
            or retrieval_result.get("evidence_sha256") != evidence_sha256
        ):
            raise ValueError("retrieval evidence digest mismatch")
        gold_bytes = _verified_binding(
            plan["fixtures"]["answer_gold"], "answer gold"
        ).read_bytes()
        binding = {
            "suite_attempt_id": suite_attempt_id,
            "case_id": upstream_id,
            "sdk": sdk,
            "retrieval_result_sha256": hashlib.sha256(retrieval_bytes).hexdigest(),
            "evidence_sha256": evidence_sha256,
        }
        answer = sdk_answer.run_answer_case(
            config=config,
            gold_bytes=gold_bytes,
            retrieval_result_bytes=retrieval_bytes,
            evidence_bytes=evidence_bytes,
            binding=binding,
            suite_id=plan["suite_id"],
            suite_attempt_id=suite_attempt_id,
            sdk=sdk,
            case_id=case["id"],
        )
        result = answer["result"]
        _write_json(cell_root / "answer-samples.json", answer["external_samples"])
        required_metrics = set(plan["output"]["metrics"]) & _METRICS["answer"]
        if required_metrics - set(result["metrics"]):
            raise ValueError("required answer metric unavailable")
        _verify_pinned(plan, arm_binding, arm)
    except Exception as exc:
        (cell_root / "error.log").write_text(str(exc), encoding="utf-8")
        result = {
            "schema_version": RESULT_SCHEMA,
            "suite_id": plan["suite_id"],
            "suite_attempt_id": suite_attempt_id,
            "case_id": case["id"],
            "sdk": sdk,
            "axis": "sdk",
            "family": "answer",
            "producer": "answer_pipeline",
            "operation_id": case["operation_id"],
            "operation_version": case["operation_version"],
            "status": "blocked",
            "reason": type(exc).__name__,
            "metrics": {},
            "sample_count": 0,
        }
    if "scale_tier" in case:
        result["scale_tier"] = case["scale_tier"]
    if result["status"] == "complete":
        answer["witness"]["result_sha256"] = hashlib.sha256(
            sdk_answer.artifact_bytes(result)
        ).hexdigest()
        _write_json(cell_root / "answer-witness.json", answer["witness"])
    return _persist_cell(
        plan=plan,
        plan_sha=plan_sha,
        case=case,
        arm_binding=arm_binding,
        arm=arm,
        output=output,
        receipts_root=receipts_root,
        suite_attempt_id=suite_attempt_id,
        ts=ts,
        result=result,
    )


def run_experiment(
    plan_path: str | Path,
    output_root: str | Path,
    receipts_root: str | Path = _lib.EXPERIMENTS_DIR,
    *,
    ts: datetime | None = None,
) -> dict[str, Any]:
    """Execute an immutable SDK suite into fresh external artifacts and safe receipts."""
    resolved = validate_experiment(plan_path, output_root)
    plan = resolved["plan"]
    fixture = _load_fixture(plan["fixtures"]["manifest"])
    arms = {
        item["sdk"]: _load_arm(item["sdk"], item["artifact"]) for item in plan["arms"]
    }
    output = Path(output_root).resolve()
    output.mkdir(parents=True, mode=0o700, exist_ok=False)
    receipts = Path(receipts_root)
    suite_attempt_id = uuid.uuid4().hex
    now = ts or datetime.now(UTC)
    manifest = {
        "schema_version": "sdk.suite-manifest.v1",
        "suite_id": plan["suite_id"],
        "suite_attempt_id": suite_attempt_id,
        "suite_config_sha256": resolved["plan_sha256"],
        "expected_cells": [
            f"{case['id']}-{arm['sdk']}"
            for case in plan["cases"]
            for arm in plan["arms"]
        ],
        "cells": [],
    }
    for case in plan["cases"]:
        if case["family"] == "answer":
            for arm_binding in plan["arms"]:
                manifest["cells"].append(
                    _answer_cell(
                        plan=plan,
                        plan_sha=resolved["plan_sha256"],
                        case=case,
                        arm_binding=arm_binding,
                        arm=arms[arm_binding["sdk"]],
                        output=output,
                        receipts_root=receipts,
                        suite_attempt_id=suite_attempt_id,
                        ts=now,
                    )
                )
            continue
        states = {
            arm_binding["sdk"]: _begin_cell(
                plan=plan,
                plan_sha=resolved["plan_sha256"],
                case=case,
                arm_binding=arm_binding,
                arm=arms[arm_binding["sdk"]],
                fixture=fixture,
                output=output,
                receipts_root=receipts,
                suite_attempt_id=suite_attempt_id,
                ts=now,
            )
            for arm_binding in plan["arms"]
        }
        arm_order = list(states)
        random.Random(f"{plan['sampling']['seed']}:{case['id']}").shuffle(arm_order)
        for repetition in range(plan["sampling"]["repetitions"]):
            offset = repetition % len(arm_order)
            for sdk in arm_order[offset:] + arm_order[:offset]:
                _run_cell_repetition(states[sdk], repetition)
        for arm_binding in plan["arms"]:
            manifest["cells"].append(_finish_cell(states[arm_binding["sdk"]]))
    _write_json(output / "suite-manifest.json", manifest)
    return manifest


def main(argv: list[str] | None = None) -> int:
    """Validate or run one pinned SDK suite from a versioned experiment file."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("validate", "run"))
    parser.add_argument("experiment_file", type=Path)
    parser.add_argument("output_root", type=Path)
    args = parser.parse_args(argv)
    result = (
        validate_experiment(args.experiment_file, args.output_root)
        if args.action == "validate"
        else run_experiment(args.experiment_file, args.output_root)
    )
    print(json.dumps(result, sort_keys=True))
    return 0


# --- Slice 40 Unit E: cross-SDK parity cases -------------------------------------------

PARITY_SCHEMA = "sdk.parity-fixture.v1"
PARITY_SETUPS = {"parity-text-v1": "text-only-v1", "parity-projected-v1": "projected-v1",
                 "parity-dense-v1": "dense-v1"}
PARITY_OPERATIONS = {"parity-text-v1": "engine.search_text_only",
                     "parity-projected-v1": "engine.search_projected_text",
                     "parity-dense-v1": "engine.search"}
PARITY_VALID_AS_OF = 1700000000
_ID_PREFIX = {"logical": "l:", "content": "h:", "passage": "p:"}

_TEXT_ONLY_DOCS = [
    ("t00", "vitamin d levels in older adults"),
    ("t01", "vitamin d levels in older adults"),
    ("t02", "vitamin c rich diet and recovery"),
    ("t03", "vitamin d3 supplement dosing study"),
    ("t04", "vitamin d2 supplement dosing study"),
    ("t05", "serum igf 1 levels measured"),
    ("t06", "serum igf 2 levels measured"),
    ("t07", "the physicians study ii trial results"),
    ("t08", "cow milk intake survey"),
    ("t09", "cow milk intake survey"),
    ("t10", "goat cheese intake survey"),
    ("t11", "my dog likes long walks in the park"),
    ("t12", "we will meet at the cafe so you are not late"),
    ("t13", "a b12 deficiency causes fatigue"),
    ("t14", "notes about the weekly planning meeting"),
    ("t15", "levels of vitamin c in citrus fruit"),
]
_TEXT_ONLY_QUERIES = [
    ("q01", "Vitamin D levels"),
    ("q02", "Vitamin C-enriched diet"),
    ("q03", "D3 dosing study"),
    ("q04", "IGF-1 levels"),
    ("q05", "Physicians' Study II"),
    ("q06", "Cow's milk intake"),
    ("q07", "don't skip my B12, I'm tired"),
    ("q08", "we'll meet up so you're not late"),
    ("q09", "I've told me and us I am up"),
    ("q10", "planning meeting notes"),
]
_PROJECTED_TITLES = {
    "A": "parity alpha alpha alpha",
    "T": "parity beta gamma delta",
    "C": "parity one two three four five six",
}
_PROJECTED_PLAN = ["C", "T", "A", "C", "T", "T", "T", "A", "C", "T", "C", "T"]
_DENSE_DOCS = [
    ("d00", "I adopted a golden retriever puppy last spring"),
    ("d01", "My favourite cuisine is Thai food, especially green curry"),
    ("d02", "The quarterly planning meeting moved to Tuesday"),
    ("d03", "I started learning the cello in March"),
    ("d04", "Our flight to Lisbon departs early on Friday"),
    ("d05", "The garden tomatoes need watering every evening"),
    ("d06", "I switched my commute from driving to cycling"),
    ("d07", "My sister is getting married in the autumn"),
    ("d08", "The laptop battery drains quickly since the update"),
    ("d09", "I prefer reading science fiction on weekends"),
    ("d10", "The landlord promised to fix the heating next week"),
    ("d11", "We booked a cabin by the lake for the holidays"),
]
_DENSE_QUERIES = [
    ("q01", "what pet do I have"),
    ("q02", "which instrument am I learning"),
    ("q03", "how do I get to work"),
    ("q04", "where are we travelling"),
    ("q05", "what kind of books do I like"),
    # Lexical overlap too, so the fused text-plus-vector score is compared.
    ("q06", "quarterly planning meeting"),
    ("q07", "Thai green curry"),
]


def build_parity_fixture(case_id: str) -> dict[str, Any]:
    """Deterministic corpus, queries and call shape for one Slice 40 parity case."""
    if case_id == "text-only-v1":
        return {
            "schema_version": PARITY_SCHEMA, "case_id": case_id, "setup": "parity-text-v1",
            "operation_id": "engine.search_text_only", "limit": 10,
            "corpus": [{"id": i, "body": b} for i, b in _TEXT_ONLY_DOCS],
            "queries": [{"id": i, "text": t} for i, t in _TEXT_ONLY_QUERIES],
        }
    if case_id == "projected-v1":
        corpus = [
            {"id": f"p{index:02d}",
             "body": json.dumps({"title": _PROJECTED_TITLES[group], "cohort": "c1" if index % 2 == 0 else "c2"},
                                sort_keys=True)}
            for index, group in enumerate(_PROJECTED_PLAN)
        ]
        return {
            "schema_version": PARITY_SCHEMA, "case_id": case_id, "setup": "parity-projected-v1",
            "operation_id": "engine.search_projected_text", "limit": 5, "projection": "title",
            "filters": [{"id": "unfiltered", "filter": None},
                        {"id": "cohort-c1", "filter": {"attributes": [["cohort", "c1"]]}}],
            "corpus": corpus,
            "queries": [{"id": "q01", "text": "parity"}, {"id": "q02", "text": "PARITY"}],
        }
    if case_id == "dense-v1":
        return {
            "schema_version": PARITY_SCHEMA, "case_id": case_id, "setup": "parity-dense-v1",
            "operation_id": "engine.search", "limit": 10,
            "corpus": [{"id": i, "body": b} for i, b in _DENSE_DOCS],
            "queries": [{"id": i, "text": t} for i, t in _DENSE_QUERIES],
        }
    raise ValueError(f"unknown parity case {case_id}")


def populate_parity_database(database_path: str | Path, fixture: dict[str, Any]) -> None:
    """Write one parity case's store; the dense case declares the vector projection first."""
    from fathomdb import Engine, ProjectionRole, ProjectionSpec

    dense = fixture["case_id"] == "dense-v1"
    engine = Engine.open(str(database_path), use_default_embedder=dense)
    try:
        if fixture["case_id"] == "projected-v1":
            engine.configure_projections([
                ProjectionSpec(name="title", roles=frozenset({ProjectionRole.SEARCHABLE}), fts=True),
                ProjectionSpec(name="cohort", roles=frozenset({ProjectionRole.FILTERABLE})),
            ])
        if dense:
            engine.configure_projections([
                ProjectionSpec(name="dense", roles=frozenset({ProjectionRole.SEARCHABLE}), vector=True),
            ])
        engine.write([
            {"kind": "doc", "body": row["body"], "logical_id": row["id"], "source_id": f"sdk:{row['id']}"}
            for row in fixture["corpus"]
        ])
        engine.drain(timeout_s=600)
    finally:
        engine.close()
    if dense:
        import sqlite3

        with sqlite3.connect(f"file:{database_path}?mode=ro", uri=True) as connection:
            vectors = connection.execute(
                "SELECT COUNT(DISTINCT write_cursor) FROM _fathomdb_vector_rows WHERE kind = 'doc'"
            ).fetchone()[0]
        if vectors != len(fixture["corpus"]):
            raise ValueError(f"dense parity store embedded {vectors} of {len(fixture['corpus'])} documents")


def parity_hits(results: Any) -> list[dict[str, Any]]:
    """(id, score, branch) per hit, in order, with the suite's prefixed IDs."""
    hits = []
    for hit in results:
        prefix = _ID_PREFIX.get(hit.id.space)
        if prefix is None:
            raise ValueError("unsupported id space")
        hits.append({"id": prefix + hit.id.value, "score": float(hit.score), "branch": str(hit.branch)})
    return hits


def python_oracle(database_path: str | Path, fixture: dict[str, Any], *,
                  filter: dict[str, Any] | None) -> dict[str, list[dict[str, Any]]]:
    """The in-process Python SDK's hits on ``database_path`` for every fixture query."""
    from fathomdb import Engine, ReadView, SearchFilter

    view = ReadView(valid_as_of=PARITY_VALID_AS_OF)
    dense = fixture["case_id"] == "dense-v1"
    engine = Engine.open(str(database_path), use_default_embedder=dense)
    out: dict[str, list[dict[str, Any]]] = {}
    try:
        for query in fixture["queries"]:
            if fixture["operation_id"] == "engine.search_text_only":
                result = engine.search_text_only(query["text"], view=view, limit=fixture["limit"])
            elif fixture["operation_id"] == "engine.search_projected_text":
                flt = None if filter is None else SearchFilter(
                    attributes=tuple(tuple(pair) for pair in filter["attributes"]))
                result = engine.search_projected_text(query["text"], fixture["projection"], flt,
                                                      view=view, limit=fixture["limit"])
            else:
                result = engine.search(query["text"], view=view, limit=fixture["limit"])
            out[query["id"]] = parity_hits(result.results)
    finally:
        engine.close()
    return out


def compare_parity(expected: dict[str, list[dict[str, Any]]],
                   observed: dict[str, list[dict[str, Any]]]) -> list[str]:
    """Every difference between two (id, score, branch) hit lists; empty means parity."""
    problems = []
    if set(expected) != set(observed):
        problems.append(f"query set differs: {sorted(set(expected) ^ set(observed))}")
    for query_id in sorted(set(expected) & set(observed)):
        want, got = expected[query_id], observed[query_id]
        if len(want) != len(got):
            problems.append(f"{query_id}: {len(got)} hits, oracle {len(want)}")
        for rank, (a, b) in enumerate(zip(want, got), 1):
            for field in ("id", "branch"):
                if a[field] != b.get(field):
                    problems.append(f"{query_id}#{rank} {field}: {b.get(field)!r} vs oracle {a[field]!r}")
            score = b.get("score")
            if isinstance(score, int) and not isinstance(score, bool):
                score = float(score)  # JSON writers may print an integral double without ".0"
            if not isinstance(score, float) or score.hex() != float(a["score"]).hex():
                problems.append(f"{query_id}#{rank} score: {score!r} vs oracle {a['score']!r}")
    return problems


if __name__ == "__main__":
    raise SystemExit(main())
