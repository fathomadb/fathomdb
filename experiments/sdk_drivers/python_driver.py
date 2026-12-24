"""One-repetition benchmark driver through the public FathomDB Python SDK.

Run with ``python -m experiments.sdk_drivers.python_driver <request.json>``.
The coordinator owns process isolation, fixture creation, and result receipts.
"""

from __future__ import annotations

import contextlib
import hashlib
import importlib
import json
import math
import platform
import re
import sys
import time
from pathlib import Path
from typing import Any


SCHEMA_VERSION = "sdk.driver.v1"
SCHEMA_VERSION_V2 = "sdk.driver.v2"
_QUERY_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$")
_V1_OPERATIONS = (
    ("engine.search_text_only", 1),
    ("engine.search_projected_text", 1),
    ("engine.search", 1),
    ("read.get", 1),
    ("graph.neighbors", 1),
)
_OPERATIONS = _V1_OPERATIONS
_V2_OPERATIONS = _V1_OPERATIONS + (
    ("engine.open", 1),
    ("engine.write", 1),
    ("engine.write_with_options", 1),
    ("engine.actuate", 1),
    ("engine.erase_source", 1),
    ("engine.purge", 1),
    ("engine.freeze_read_context", 1),
    ("engine.search_frozen", 1),
    ("engine.search_expand_frozen", 1),
    ("engine.search_with_evidence", 1),
    ("engine.resolve_evidence", 1),
    ("engine.resolve_evidence_many", 1),
    ("engine.resolve_graph_evidence", 1),
    ("graph.expand", 1),
    ("graph.search_expand", 1),
)
_V2_ONLY_REQUEST_FIELDS = frozenset(
    {"scope_policy", "query_database_paths", "warmup_database_paths", "per_query_open"}
)
_V2_ONLY_QUERY_FIELDS = frozenset({"seed_id", "op_payload"})
_MUTATING_OPS = frozenset(
    {
        "engine.write",
        "engine.write_with_options",
        "engine.actuate",
        "engine.erase_source",
        "engine.purge",
    }
)
_RECEIPT_OPS = frozenset(
    {
        "engine.open",
        "engine.write",
        "engine.write_with_options",
        "engine.actuate",
        "engine.erase_source",
        "engine.purge",
        "engine.freeze_read_context",
        "engine.resolve_evidence",
        "engine.resolve_evidence_many",
        "engine.resolve_graph_evidence",
    }
)
_HYBRID_CAPABLE_OPS = frozenset(
    {
        "engine.search",
        "engine.search_frozen",
        "engine.search_expand_frozen",
        "engine.search_with_evidence",
        "graph.search_expand",
        "engine.open",
    }
)
_EXPAND_OPTIONAL_ARGS = frozenset(
    {
        "direction",
        "edge_kinds",
        "target_kinds",
        "limit",
        "include_evidence",
        "edge_predicates",
        "target_predicates",
    }
)
_ID_PREFIX = {"logical": "l:", "content": "h:", "passage": "p:"}
_SAFE_ERROR_FIELDS = (
    "kind",
    "stage",
    "recovery_hint_code",
    "stored",
    "supplied",
    "reason",
    "requested_mode",
    "effective_mode",
    "sqlite_code",
    "field_path",
)


class DriverRefusal(Exception):
    """A typed preflight or protocol refusal before a successful repetition."""

    def __init__(self, kind: str) -> None:
        self.kind = kind
        super().__init__(kind)


def exact_timeout_seconds(timeout_ms: int) -> float:
    """Translate an integer deadline through native ``int(seconds * 1000)``.

    Raises ``ValueError`` for invalid or unrepresentable millisecond values.
    """

    if (
        isinstance(timeout_ms, bool)
        or not isinstance(timeout_ms, int)
        or timeout_ms < 0
    ):
        raise ValueError("timeout_ms must be a non-negative integer")
    try:
        seconds = timeout_ms / 1000
    except OverflowError as exc:
        raise ValueError("timeout_ms is not representable") from exc
    if not math.isfinite(seconds):
        raise ValueError("timeout_ms is not representable")
    for _ in range(16):
        actual = int(seconds * 1000)
        if actual == timeout_ms:
            return seconds
        seconds = math.nextafter(
            seconds, math.inf if actual < timeout_ms else -math.inf
        )
    raise ValueError("timeout_ms is not representable")


def _response(request: object) -> dict[str, Any]:
    raw = request if isinstance(request, dict) else {}
    schema_version = (
        SCHEMA_VERSION_V2
        if raw.get("schema_version") == SCHEMA_VERSION_V2
        else SCHEMA_VERSION
    )
    return {
        "schema_version": schema_version,
        "status": "blocked",
        "sdk": "python",
        "operation_id": raw.get("operation_id"),
        "operation_version": raw.get("operation_version"),
        "identity": None,
        "effective_options": {},
        "samples": [],
        "error": None,
    }


def _require_dict(value: object) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise DriverRefusal("invalid_request")
    return value


def _require_int(
    value: object, *, minimum: int = 0, maximum: int | None = None
) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < minimum:
        raise DriverRefusal("invalid_request")
    if maximum is not None and value > maximum:
        raise DriverRefusal("invalid_request")
    return value


def _validate_abs_path(value: object) -> str:
    if not isinstance(value, str) or not value or not Path(value).is_absolute():
        raise DriverRefusal("invalid_request")
    return value


def _validate_scope_policy(value: object) -> str | dict[str, str]:
    if value == "unscoped":
        return "unscoped"
    if (
        isinstance(value, dict)
        and set(value) == {"scoped"}
        and isinstance(value["scoped"], str)
        and value["scoped"]
    ):
        return {"scoped": value["scoped"]}
    raise DriverRefusal("invalid_request")


def _validate_arguments(
    operation_id: str, raw_args: dict[str, Any], *, is_v2: bool
) -> dict[str, Any]:
    required_map: dict[str, set[str]] = {
        "engine.search_text_only": {"limit", "view"},
        "engine.search_projected_text": {"limit", "view", "name", "filter"},
        "engine.search": (
            {"limit", "view"} if is_v2 else {"limit", "view", "use_default_embedder"}
        ),
        "read.get": {"view"},
        "graph.neighbors": {"depth", "view"},
        "engine.open": {"view"},
        "engine.write": {"view"},
        "engine.write_with_options": {"view"},
        "engine.actuate": {"view"},
        "engine.erase_source": {"view"},
        "engine.purge": {"view"},
        "engine.freeze_read_context": {"view"},
        "engine.search_frozen": {"limit", "view"},
        "engine.search_expand_frozen": {"limit", "depth", "view"},
        "engine.search_with_evidence": {"limit", "view"},
        "engine.resolve_evidence": {"view"},
        "engine.resolve_evidence_many": {"view"},
        "engine.resolve_graph_evidence": {"depth", "view"},
        "graph.expand": {"depth", "view"},
        "graph.search_expand": {"limit", "depth", "view"},
    }
    required_keys = required_map[operation_id]
    optional_keys: set[str] = set()
    if is_v2 and operation_id in _HYBRID_CAPABLE_OPS:
        optional_keys.add("use_default_embedder")
    if is_v2 and operation_id in {
        "graph.expand",
        "engine.resolve_graph_evidence",
    }:
        optional_keys |= _EXPAND_OPTIONAL_ARGS
    if is_v2 and operation_id == "engine.search":
        optional_keys |= {"rerank_depth", "pool_n"}
    keys = set(raw_args)
    if not required_keys.issubset(keys) or not keys.issubset(
        required_keys | optional_keys
    ):
        raise DriverRefusal("invalid_request")

    name = raw_args.get("name")
    if "name" in raw_args and (not isinstance(name, str) or not name):
        raise DriverRefusal("invalid_request")
    filter_attributes = None
    if raw_args.get("filter") is not None:
        flt = _require_dict(raw_args["filter"])
        pairs = flt.get("attributes")
        if (
            set(flt) != {"attributes"}
            or not isinstance(pairs, list)
            or any(
                not isinstance(pair, list)
                or len(pair) != 2
                or not all(isinstance(v, str) for v in pair)
                for pair in pairs
            )
        ):
            raise DriverRefusal("invalid_request")
        filter_attributes = tuple(tuple(pair) for pair in pairs)
    use_default_embedder = raw_args.get("use_default_embedder", False)
    if not isinstance(use_default_embedder, bool):
        raise DriverRefusal("invalid_request")
    limit = (
        _require_int(raw_args["limit"], minimum=1, maximum=100)
        if "limit" in raw_args
        else None
    )
    depth = None
    if "depth" in raw_args:
        min_depth = 1 if operation_id == "graph.neighbors" else 0
        depth = _require_int(raw_args["depth"], minimum=min_depth, maximum=3)
    direction = raw_args.get("direction", "outgoing")
    if direction not in {"outgoing", "incoming", "both"}:
        raise DriverRefusal("invalid_request")
    for list_key in ("edge_kinds", "target_kinds"):
        if list_key in raw_args:
            kinds = raw_args[list_key]
            if not isinstance(kinds, list) or any(
                not isinstance(k, str) or not k for k in kinds
            ):
                raise DriverRefusal("invalid_request")
    include_evidence = raw_args.get("include_evidence", False)
    if not isinstance(include_evidence, bool):
        raise DriverRefusal("invalid_request")
    for pred_key in ("edge_predicates", "target_predicates"):
        if pred_key in raw_args:
            preds = raw_args[pred_key]
            if not isinstance(preds, list) or any(not isinstance(p, dict) for p in preds):
                raise DriverRefusal("invalid_request")
    # Match the coordinator's portable benchmark bound; preserve SDK defaults.
    rerank_depth = _require_int(raw_args.get("rerank_depth", 0), maximum=2**32 - 1)
    pool_n = raw_args.get("pool_n")
    if pool_n is not None:
        pool_n = _require_int(pool_n, maximum=2**32 - 1)
    view = _require_dict(raw_args["view"])
    if set(view) != {"valid_as_of"}:
        raise DriverRefusal("invalid_request")
    valid_as_of = _require_int(view["valid_as_of"])
    return {
        "limit": limit,
        "rerank_depth": rerank_depth,
        "pool_n": pool_n,
        "depth": depth,
        "valid_as_of": valid_as_of,
        "name": name,
        "filter": raw_args.get("filter"),
        "filter_attributes": filter_attributes,
        "use_default_embedder": use_default_embedder,
        "direction": direction,
        "edge_kinds": tuple(raw_args.get("edge_kinds", ())),
        "target_kinds": tuple(raw_args.get("target_kinds", ())),
        "include_evidence": include_evidence,
        "edge_predicates": raw_args.get("edge_predicates", ()),
        "target_predicates": raw_args.get("target_predicates", ()),
        "raw_expand_options": {
            k: raw_args[k] for k in _EXPAND_OPTIONAL_ARGS - {"limit"} if k in raw_args
        },
    }


def _decode(request: object) -> dict[str, Any]:
    raw = _require_dict(request)
    schema_version = raw.get("schema_version")
    if schema_version not in {SCHEMA_VERSION, SCHEMA_VERSION_V2}:
        raise DriverRefusal("invalid_request")
    is_v2 = schema_version == SCHEMA_VERSION_V2
    if raw.get("mode") != "run-repetition" or raw.get("sdk") != "python":
        raise DriverRefusal("invalid_request")
    if not is_v2 and any(field in raw for field in _V2_ONLY_REQUEST_FIELDS):
        raise DriverRefusal("invalid_request")
    allowed_ops = _V2_OPERATIONS if is_v2 else _V1_OPERATIONS
    if (raw.get("operation_id"), raw.get("operation_version")) not in allowed_ops:
        raise DriverRefusal("unsupported_operation")
    path = _validate_abs_path(raw.get("database_path"))
    expected_sha = raw.get("expected_native_sha256")
    if (
        not isinstance(expected_sha, str)
        or len(expected_sha) != 64
        or any(char not in "0123456789abcdef" for char in expected_sha)
    ):
        raise DriverRefusal("invalid_request")
    queries = raw.get("queries")
    if not isinstance(queries, list) or not queries:
        raise DriverRefusal("invalid_request")
    seen: set[str] = set()
    for query in queries:
        item = _require_dict(query)
        if not is_v2 and any(field in item for field in _V2_ONLY_QUERY_FIELDS):
            raise DriverRefusal("invalid_request")
        query_id, query_text = item.get("id"), item.get("text")
        if (
            not isinstance(query_id, str)
            or not query_id
            or (is_v2 and _QUERY_ID_RE.fullmatch(query_id) is None)
            or query_id in seen
            or not isinstance(query_text, str)
            or not query_text
        ):
            raise DriverRefusal("invalid_request")
        if "seed_id" in item and item["seed_id"] is not None:
            if not isinstance(item["seed_id"], str) or not item["seed_id"]:
                raise DriverRefusal("invalid_request")
        if "op_payload" in item and item["op_payload"] is not None:
            _require_dict(item["op_payload"])
        seen.add(query_id)

    operation_id = raw["operation_id"]
    args = _validate_arguments(
        operation_id, _require_dict(raw.get("arguments")), is_v2=is_v2
    )
    normalizer = raw.get("normalizer", "ordered_ids")
    if normalizer not in {"ordered_ids", "ordered_hits"}:
        raise DriverRefusal("invalid_request")
    warmup = _require_int(
        raw.get("warmup_per_query"), minimum=0, maximum=1000 if is_v2 else None
    )
    timeout_ms = _require_int(raw.get("timeout_ms"), minimum=1 if is_v2 else 0)
    try:
        timeout_s = exact_timeout_seconds(timeout_ms)
    except ValueError as exc:
        raise DriverRefusal("unrepresentable_timeout") from exc

    scope_policy = (
        _validate_scope_policy(raw["scope_policy"])
        if is_v2 and "scope_policy" in raw
        else "unscoped"
    )
    query_db_paths: dict[str, str] | None = None
    if is_v2 and "query_database_paths" in raw:
        raw_qpaths = _require_dict(raw["query_database_paths"])
        if set(raw_qpaths) != seen:
            raise DriverRefusal("invalid_request")
        query_db_paths = {
            qid: _validate_abs_path(qpath) for qid, qpath in raw_qpaths.items()
        }
    warmup_db_paths: dict[str, list[str]] | None = None
    if is_v2 and "warmup_database_paths" in raw:
        raw_wpaths = _require_dict(raw["warmup_database_paths"])
        if set(raw_wpaths) != seen:
            raise DriverRefusal("invalid_request")
        warmup_db_paths = {}
        for qid, wlist in raw_wpaths.items():
            if not isinstance(wlist, list) or len(wlist) != warmup:
                raise DriverRefusal("invalid_request")
            warmup_db_paths[qid] = [_validate_abs_path(wp) for wp in wlist]
    if operation_id in _MUTATING_OPS and warmup > 0 and warmup_db_paths is None:
        raise DriverRefusal("invalid_request")
    per_query_open = raw.get("per_query_open", False)
    if not isinstance(per_query_open, bool):
        raise DriverRefusal("invalid_request")

    return {
        "schema_version": schema_version,
        "is_v2": is_v2,
        "operation_id": operation_id,
        "database_path": path,
        "queries": queries,
        "warmup_per_query": warmup,
        "timeout_ms": timeout_ms,
        "timeout_s": timeout_s,
        "expected_native_sha256": expected_sha,
        "normalizer": normalizer,
        "scope_policy": scope_policy,
        "query_database_paths": query_db_paths,
        "warmup_database_paths": warmup_db_paths,
        "per_query_open": per_query_open,
        **args,
    }


def _sdk_identity(sdk: Any, expected_sha: str) -> dict[str, str]:
    package_file = Path(sdk.__file__).resolve(strict=True)
    native_file = Path(sdk._fathomdb.__file__).resolve(strict=True)
    if package_file.name != "__init__.py" or native_file.parent != package_file.parent:
        raise DriverRefusal("sdk_import_origin_mismatch")
    digest = hashlib.sha256(native_file.read_bytes()).hexdigest()
    if digest != expected_sha:
        raise DriverRefusal("native_identity_mismatch")
    version = sdk.__version__
    if not isinstance(version, str) or not version:
        raise DriverRefusal("sdk_version_missing")
    return {
        "sdk_version": version,
        "runtime": (
            f"Python {sys.version_info.major}.{sys.version_info.minor}"
            f".{sys.version_info.micro}"
        ),
        "native_sha256": digest,
    }


def _open_engine(
    sdk: Any,
    database_path: str,
    use_default_embedder: bool,
    scope_policy: str | dict[str, str],
) -> Any:
    kwargs: dict[str, Any] = {}
    if use_default_embedder:
        kwargs["use_default_embedder"] = True
    if isinstance(scope_policy, dict) and "scoped" in scope_policy:
        policy = sdk.ScopePolicy.single(scope_policy["scoped"])
        kwargs["config"] = sdk.EngineConfig(scope_policy=policy)
    return sdk.Engine.open(database_path, **kwargs)


def _close_engine(engine: Any) -> None:
    try:
        engine.close()
    except Exception as exc:
        raise DriverRefusal("close_failure") from exc


def _dedupe_ids(ids: list[str]) -> list[str]:
    seen: set[str] = set()
    out: list[str] = []
    for item in ids:
        if item not in seen:
            seen.add(item)
            out.append(item)
    return out


def _normalized_hits(result: Any) -> list[dict[str, Any]]:
    hits: list[dict[str, Any]] = []
    for hit in result:
        prefix = _ID_PREFIX.get(hit.id.space)
        if prefix is None or not isinstance(hit.id.value, str):
            raise DriverRefusal("unsupported_id_space")
        hits.append(
            {"id": prefix + hit.id.value, "score": float(hit.score), "branch": str(hit.branch)}
        )
    return hits


def _normalized_ids(result: Any, operation_id: str) -> list[str]:
    ids: list[str] = []
    if operation_id in {
        "engine.search_text_only",
        "engine.search_projected_text",
        "engine.search",
        "engine.search_frozen",
        "engine.search_with_evidence",
    }:
        for hit in result:
            id_space = hit.id
            prefix = _ID_PREFIX.get(id_space.space)
            if prefix is None or not isinstance(id_space.value, str):
                raise DriverRefusal("unsupported_id_space")
            ids.append(prefix + id_space.value)
        return ids
    if operation_id in {"engine.search_expand_frozen", "graph.search_expand"}:
        for logical_id in result.all_logical_ids:
            if not isinstance(logical_id, str):
                raise DriverRefusal("unsupported_id_space")
            ids.append("l:" + logical_id)
        return _dedupe_ids(ids)
    if operation_id == "graph.expand":
        for target in result.targets:
            if not isinstance(target.logical_id, str):
                raise DriverRefusal("unsupported_id_space")
            ids.append("l:" + target.logical_id)
        return _dedupe_ids(ids)
    for node in result:
        logical_id = node.logical_id
        if not isinstance(logical_id, str):
            raise DriverRefusal("unsupported_id_space")
        ids.append("l:" + logical_id)
    return ids


def _canonical_eligibility(elig: Any) -> dict[str, Any]:
    return {
        "source_type": getattr(elig, "source_type", None),
        "kind": getattr(elig, "kind", None),
        "created_after": getattr(elig, "created_after", None),
        "status": getattr(elig, "status", None),
        "attributes": [list(pair) for pair in getattr(elig, "attributes", ())],
    }


def _build_read_context(sdk: Any, query: dict[str, Any], options: dict[str, Any]) -> Any:
    payload = query.get("op_payload") or {}
    rc_dict = payload.get("read_context") or {}
    raw_view = rc_dict.get("view") or {"valid_as_of": options["valid_as_of"]}
    view = sdk.ReadView(**raw_view)
    raw_elig = rc_dict.get("eligibility") or {}
    elig_kwargs = dict(raw_elig)
    if "attributes" in elig_kwargs and elig_kwargs["attributes"] is not None:
        elig_kwargs["attributes"] = tuple(tuple(p) for p in elig_kwargs["attributes"])
    eligibility = sdk.SearchFilter(**elig_kwargs)
    return sdk.types.ReadContextV1(view=view, eligibility=eligibility)


def _build_predicates(sdk: Any, raw_preds: Any) -> tuple[Any, ...]:
    if not raw_preds:
        return ()
    return tuple(
        sdk.types.PropertyPredicate(key=p["key"], op=p["op"], value=p["value"])
        for p in raw_preds
    )


def _build_graph_expand_request(
    sdk: Any,
    query: dict[str, Any],
    options: dict[str, Any],
    *,
    frozen_context: Any | None = None,
    include_evidence: bool | None = None,
) -> Any:
    payload = query.get("op_payload") or {}
    gx = payload.get("graph_expand") or {}
    seed_id = query.get("seed_id") or gx.get("seed_id")
    if seed_id is not None:
        seed = sdk.types.GraphExplicitSeedV1(
            schema_version=1,
            type="explicit",
            logical_ids=(sdk.types.IdSpace(space="logical", value=seed_id),),
        )
    else:
        seed = sdk.types.GraphQuerySeedV1(
            schema_version=1,
            type="query",
            text=query["text"],
            ranked_limit=options["limit"] or 10,
        )
    if frozen_context is not None:
        context = sdk.types.FrozenGraphReadContextV1(
            schema_version=1, type="frozen", context=frozen_context
        )
    else:
        context = sdk.types.CurrentGraphReadContextV1(
            schema_version=1,
            type="current",
            context=sdk.types.ReadContextV1(
                view=sdk.ReadView(valid_as_of=options["valid_as_of"])
            ),
        )
    max_work_units = str(gx.get("max_work_units", "500"))
    ev_flag = (
        options["include_evidence"] if include_evidence is None else include_evidence
    )
    return sdk.types.GraphExpandRequestV1(
        schema_version=1,
        seed=seed,
        direction=options["direction"],
        edge_kinds=options["edge_kinds"],
        target_kinds=options["target_kinds"],
        context=context,
        max_depth=options["depth"],
        result_limit=options["limit"] or 10,
        max_work_units=max_work_units,
        include_explanation=False,
        include_evidence=ev_flag,
        edge_predicates=_build_predicates(sdk, options["edge_predicates"]),
        target_predicates=_build_predicates(sdk, options["target_predicates"]),
    )


def _prepare_query_setup(
    sdk: Any, engine: Any, query: dict[str, Any], options: dict[str, Any]
) -> dict[str, Any]:
    """Run outside-timer FrozenReadContextV1 / evidence ref setup when needed."""

    op = options["operation_id"]
    if op not in {
        "engine.search_frozen",
        "engine.search_expand_frozen",
        "engine.search_with_evidence",
        "engine.resolve_evidence",
        "engine.resolve_evidence_many",
        "engine.resolve_graph_evidence",
    }:
        return {}
    frozen = engine.freeze_read_context(_build_read_context(sdk, query, options))
    setup: dict[str, Any] = {"frozen": frozen}
    if op in {"engine.resolve_evidence", "engine.resolve_evidence_many"}:
        ev_res = engine.search_with_evidence(
            sdk.types.EvidenceSearchRequestV1(
                query=query["text"],
                context=frozen,
                limit=options["limit"] or 10,
            )
        )
        if not ev_res.evidence:
            raise DriverRefusal("invalid_fixture")
        setup["evidence_ref"] = ev_res.evidence[0].evidence_ref
        setup["evidence_refs"] = [entry.evidence_ref for entry in ev_res.evidence]
    elif op == "engine.resolve_graph_evidence":
        req = _build_graph_expand_request(
            sdk, query, options, frozen_context=frozen, include_evidence=True
        )
        exp_res = sdk.graph.expand(engine, req)
        if exp_res.evidence is None or not exp_res.evidence.entries:
            raise DriverRefusal("invalid_fixture")
        setup["graph_evidence_ref"] = exp_res.evidence.entries[0].target_evidence_ref
    return setup


def _search_text_only(
    sdk: Any, engine: Any, query: dict[str, Any], view: Any, options: dict[str, Any], _setup: dict[str, Any]
) -> tuple[Any, ...]:
    return tuple(
        engine.search_text_only(
            query["text"], view=view, limit=options["limit"]
        ).results
    )


def _search_projected_text(
    sdk: Any, engine: Any, query: dict[str, Any], view: Any, options: dict[str, Any], _setup: dict[str, Any]
) -> tuple[Any, ...]:
    attributes = options["filter_attributes"]
    flt = None if attributes is None else sdk.SearchFilter(attributes=attributes)
    return tuple(
        engine.search_projected_text(
            query["text"], options["name"], flt, view=view, limit=options["limit"]
        ).results
    )


def _search(
    sdk: Any, engine: Any, query: dict[str, Any], view: Any, options: dict[str, Any], _setup: dict[str, Any]
) -> tuple[Any, ...]:
    return tuple(
        engine.search(
            query["text"], view=view, limit=options["limit"],
            rerank_depth=options["rerank_depth"], pool_n=options["pool_n"],
        ).results
    )


def _read_get(
    sdk: Any, engine: Any, query: dict[str, Any], view: Any, _options: dict[str, Any], _setup: dict[str, Any]
) -> tuple[Any, ...]:
    node = sdk.read.get(engine, query["text"], view=view)
    return () if node is None else (node,)


def _graph_neighbors(
    sdk: Any, engine: Any, query: dict[str, Any], view: Any, options: dict[str, Any], _setup: dict[str, Any]
) -> tuple[Any, ...]:
    return tuple(
        sdk.graph.neighbors(engine, query["text"], options["depth"], view=view).nodes
    )


def _str_u64(val: Any) -> Any:
    if isinstance(val, int) and not isinstance(val, bool) and val >= 0:
        return str(val)
    return val


def _normalize_locator(raw: Any) -> Any:
    if not isinstance(raw, dict):
        return raw
    loc = dict(raw)
    if "kind" not in loc and "type" in loc:
        loc["kind"] = loc.pop("type")
    if "start_inclusive" in loc:
        loc["start_inclusive"] = _str_u64(loc["start_inclusive"])
    elif "startInclusive" in loc:
        loc["start_inclusive"] = _str_u64(loc.pop("startInclusive"))
    if "end_exclusive" in loc:
        loc["end_exclusive"] = _str_u64(loc["end_exclusive"])
    elif "endExclusive" in loc:
        loc["end_exclusive"] = _str_u64(loc.pop("endExclusive"))
    return loc


def _normalize_canonical_hash(raw: Any) -> Any:
    if isinstance(raw, str):
        return {"algorithm": "sha256", "digest_hex": raw}
    if not isinstance(raw, dict):
        return raw
    out = dict(raw)
    if "digest_hex" not in out and "digestHex" in out:
        out["digest_hex"] = out.pop("digestHex")
    if "algorithm" not in out:
        out["algorithm"] = "sha256"
    return out


def _normalize_provenance(raw: Any) -> Any:
    if not isinstance(raw, dict):
        return raw
    prov = dict(raw)
    prov.setdefault("schema_version", 1)
    if "source_locator" not in prov and "locator" in prov:
        prov["source_locator"] = prov.pop("locator")
    prov.setdefault("role", "derived" if ("source_revision_id" in prov or "source_locator" in prov) else "canonical")
    if "source_locator" in prov:
        prov["source_locator"] = _normalize_locator(prov["source_locator"])
    if "canonical_source_hash" in prov:
        prov["canonical_source_hash"] = _normalize_canonical_hash(prov["canonical_source_hash"])
    return prov


def _normalize_write_item(raw: Any) -> Any:
    if not isinstance(raw, dict):
        return raw
    item = dict(raw)
    outer_prov = item.pop("provenance", None)
    if "edge" in item and isinstance(item["edge"], dict):
        edge = dict(item["edge"])
        if outer_prov is not None and "provenance" not in edge:
            edge["provenance"] = outer_prov
        if "provenance" in edge:
            edge["provenance"] = _normalize_provenance(edge["provenance"])
        item["edge"] = edge
        return item
    if "node" in item and isinstance(item["node"], dict):
        node = dict(item["node"])
        if outer_prov is not None and "provenance" not in node:
            node["provenance"] = outer_prov
        if "provenance" in node:
            node["provenance"] = _normalize_provenance(node["provenance"])
        item["node"] = node
        return item
    if outer_prov is not None:
        item["provenance"] = _normalize_provenance(outer_prov)
    return item


def _normalize_actuation_op(raw: Any) -> Any:
    if not isinstance(raw, dict):
        return raw
    op = dict(raw)
    if "type" not in op and "op" in op:
        op["type"] = op.pop("op")
    op_type = op.get("type")
    if op_type in {"put_canonical_node", "put_derived_node"}:
        if "record" in op and isinstance(op["record"], dict):
            rec = dict(op["record"])
            if "provenance" in rec:
                rec["provenance"] = _normalize_provenance(rec["provenance"])
            op["record"] = rec
        else:
            rec_keys = (
                "logical_id",
                "kind",
                "body",
                "source_id",
                "properties",
                "valid_from",
                "valid_until",
                "state",
                "reason",
            )
            rec = {k: op.pop(k) for k in rec_keys if k in op}
            if "provenance" in op:
                rec["provenance"] = _normalize_provenance(op.pop("provenance"))
            op["record"] = rec
    elif op_type in {"put_canonical_edge", "put_derived_edge"}:
        if "record" in op and isinstance(op["record"], dict):
            rec = dict(op["record"])
            if "provenance" in rec:
                rec["provenance"] = _normalize_provenance(rec["provenance"])
            op["record"] = rec
        else:
            edge_obj = op.pop("edge", None)
            if isinstance(edge_obj, dict):
                rec = dict(edge_obj)
            else:
                rec_keys = (
                    "kind",
                    "from",
                    "to",
                    "source_id",
                    "logical_id",
                    "body",
                    "properties",
                    "t_valid",
                    "t_invalid",
                )
                rec = {k: op.pop(k) for k in rec_keys if k in op}
            if "provenance" in op:
                rec["provenance"] = _normalize_provenance(op.pop("provenance"))
            elif "provenance" in rec:
                rec["provenance"] = _normalize_provenance(rec["provenance"])
            op["record"] = rec
    elif op_type == "register_source_dependency":
        if "dependency" in op and isinstance(op["dependency"], dict):
            dep = dict(op["dependency"])
        else:
            dep_keys = (
                "schema_version",
                "dependency_id",
                "source_revision_id",
                "derived_revision_id",
                "derived_artifact_revision_id",
            )
            dep = {k: op.pop(k) for k in dep_keys if k in op}
        dep.setdefault("schema_version", 1)
        if "derived_revision_id" not in dep and "derived_artifact_revision_id" in dep:
            dep["derived_revision_id"] = dep.pop("derived_artifact_revision_id")
        op["dependency"] = dep
    elif op_type == "put_latest_state":
        if "payload_json" not in op and "payload" in op:
            raw_payload = op.pop("payload")
            op["payload_json"] = (
                raw_payload if isinstance(raw_payload, str) else json.dumps(raw_payload)
            )
    return op


def _write(
    _sdk: Any, engine: Any, query: dict[str, Any], _view: Any, _options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    payload = query.get("op_payload") or {}
    writes = payload.get("writes")
    if not isinstance(writes, list):
        raise DriverRefusal("invalid_request")
    return engine.write([_normalize_write_item(w) for w in writes])


def _write_with_options(
    sdk: Any, engine: Any, query: dict[str, Any], _view: Any, _options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    payload = query.get("op_payload") or {}
    writes = payload.get("writes")
    if not isinstance(writes, list):
        raise DriverRefusal("invalid_request")
    opts = payload.get("write_options") or {}
    return engine.write_with_options([_normalize_write_item(w) for w in writes], sdk.types.WriteOptions(**opts))


def _actuate(
    _sdk: Any, engine: Any, query: dict[str, Any], _view: Any, _options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    payload = query.get("op_payload") or {}
    raw_act = payload.get("actuation")
    if not isinstance(raw_act, dict):
        raise DriverRefusal("invalid_request")
    actuation = dict(raw_act)
    if "expected_write_boundary" in actuation:
        actuation["expected_write_boundary"] = _str_u64(actuation["expected_write_boundary"])
    if isinstance(actuation.get("operations"), list):
        actuation["operations"] = [_normalize_actuation_op(op) for op in actuation["operations"]]
    return engine.actuate(actuation)


def _erase_source(
    _sdk: Any, engine: Any, query: dict[str, Any], _view: Any, _options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    payload = query.get("op_payload") or {}
    source_id = payload.get("source_id") or query["text"]
    return engine.erase_source(source_id)


def _purge(
    _sdk: Any, engine: Any, query: dict[str, Any], _view: Any, _options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    payload = query.get("op_payload") or {}
    logical_id = payload.get("logical_id") or query["text"]
    engine.purge(logical_id)
    return logical_id


def _freeze_read_context(
    sdk: Any, engine: Any, query: dict[str, Any], _view: Any, options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    return engine.freeze_read_context(_build_read_context(sdk, query, options))


def _search_frozen(
    _sdk: Any, engine: Any, query: dict[str, Any], _view: Any, options: dict[str, Any], setup: dict[str, Any]
) -> tuple[Any, ...]:
    return tuple(
        engine.search_frozen(
            query["text"], setup["frozen"], limit=options["limit"]
        ).results
    )


def _search_expand_frozen(
    _sdk: Any, engine: Any, query: dict[str, Any], _view: Any, options: dict[str, Any], setup: dict[str, Any]
) -> Any:
    return engine.search_expand_frozen(
        query["text"], setup["frozen"], options["depth"], limit=options["limit"]
    )


def _search_with_evidence(
    sdk: Any, engine: Any, query: dict[str, Any], _view: Any, options: dict[str, Any], setup: dict[str, Any]
) -> Any:
    req = sdk.types.EvidenceSearchRequestV1(
        query=query["text"], context=setup["frozen"], limit=options["limit"]
    )
    return engine.search_with_evidence(req)


def _resolve_evidence(
    sdk: Any, engine: Any, _query: dict[str, Any], _view: Any, _options: dict[str, Any], setup: dict[str, Any]
) -> Any:
    req = sdk.types.EvidenceResolveRequestV1(
        evidence_ref=setup["evidence_ref"], context=setup["frozen"]
    )
    return engine.resolve_evidence(req)


def _resolve_evidence_many(
    sdk: Any, engine: Any, _query: dict[str, Any], _view: Any, _options: dict[str, Any], setup: dict[str, Any]
) -> Any:
    req = sdk.types.EvidenceResolveManyRequestV1(
        evidence_refs=setup["evidence_refs"], context=setup["frozen"]
    )
    return engine.resolve_evidence_many(req)


def _resolve_graph_evidence(
    sdk: Any, engine: Any, _query: dict[str, Any], _view: Any, _options: dict[str, Any], setup: dict[str, Any]
) -> Any:
    req = sdk.types.GraphEvidenceResolveRequestV1(
        evidence_ref=setup["graph_evidence_ref"], context=setup["frozen"]
    )
    return engine.resolve_graph_evidence(req)


def _graph_expand(
    sdk: Any, engine: Any, query: dict[str, Any], _view: Any, options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    return sdk.graph.expand(engine, _build_graph_expand_request(sdk, query, options))


def _graph_search_expand(
    sdk: Any, engine: Any, query: dict[str, Any], view: Any, options: dict[str, Any], _setup: dict[str, Any]
) -> Any:
    return sdk.graph.search_expand(
        engine,
        query["text"],
        options["depth"],
        search_limit=options["limit"],
        view=view,
    )


_BINDINGS = {
    "engine.search_text_only": _search_text_only,
    "engine.search_projected_text": _search_projected_text,
    "engine.search": _search,
    "read.get": _read_get,
    "graph.neighbors": _graph_neighbors,
    "engine.write": _write,
    "engine.write_with_options": _write_with_options,
    "engine.actuate": _actuate,
    "engine.erase_source": _erase_source,
    "engine.purge": _purge,
    "engine.freeze_read_context": _freeze_read_context,
    "engine.search_frozen": _search_frozen,
    "engine.search_expand_frozen": _search_expand_frozen,
    "engine.search_with_evidence": _search_with_evidence,
    "engine.resolve_evidence": _resolve_evidence,
    "engine.resolve_evidence_many": _resolve_evidence_many,
    "engine.resolve_graph_evidence": _resolve_graph_evidence,
    "graph.expand": _graph_expand,
    "graph.search_expand": _graph_search_expand,
}


def _canonical_receipt(operation_id: str, result: Any) -> dict[str, Any]:
    if operation_id in {"engine.write", "engine.write_with_options"}:
        return {
            "row_count": len(result.row_cursors),
            "dangling_edge_endpoints": int(result.dangling_edge_endpoints),
            "has_cursor": int(result.cursor) > 0,
        }
    if operation_id == "engine.actuate":
        return {
            "outcome": str(result.outcome),
            "affected_revision_count": len(result.affected_revision_ids),
        }
    if operation_id == "engine.erase_source":
        return {
            "nodes_excised": int(result.nodes_excised),
            "edges_excised": int(result.edges_excised),
        }
    if operation_id == "engine.purge":
        return {"purged": True, "logical_id": str(result)}
    if operation_id == "engine.freeze_read_context":
        token_prefix = (
            "fdbfr1."
            if str(result.token).startswith("fdbfr1.")
            else str(result.token).split(".", 1)[0] + "."
        )
        return {
            "schema_version": int(result.schema_version),
            "view": {"valid_as_of": int(result.effective_valid_at)},
            "eligibility": _canonical_eligibility(result.context.eligibility),
            "token_prefix": token_prefix,
        }
    if operation_id in {"engine.resolve_evidence", "engine.resolve_graph_evidence"}:
        return {"pairs": [[result.artifact_revision_id, result.source_id]]}
    if operation_id == "engine.resolve_evidence_many":
        pairs = sorted(
            [item.resolved.artifact_revision_id, item.resolved.source_id]
            for item in result
            if item.resolved is not None
        )
        return {"pairs": pairs}
    raise DriverRefusal("unsupported_operation")


def _build_sample(
    operation_id: str,
    query_id: str,
    elapsed_ns: int,
    materialized: Any,
    normalizer: str,
) -> dict[str, Any]:
    if operation_id in _RECEIPT_OPS:
        return {
            "query_id": query_id,
            "elapsed_ns": elapsed_ns,
            "ids": [],
            "receipt": _canonical_receipt(operation_id, materialized),
        }
    hits_seq = (
        materialized.search_result.results
        if operation_id == "engine.search_with_evidence"
        else materialized
    )
    sample: dict[str, Any] = {
        "query_id": query_id,
        "elapsed_ns": elapsed_ns,
        "ids": _normalized_ids(hits_seq, operation_id),
    }
    if normalizer == "ordered_hits":
        sample["hits"] = _normalized_hits(hits_seq)
    return sample


def _record_open_report(engine: Any, effective_options: dict[str, Any]) -> None:
    if "query_backend" not in effective_options and hasattr(engine, "open_report"):
        report = engine.open_report()
        effective_options["query_backend"] = report.query_backend
        if hasattr(report, "dense_disabled"):
            effective_options["dense_disabled"] = report.dense_disabled


def _run_per_query_open(
    sdk: Any, decoded: dict[str, Any], effective_options: dict[str, Any]
) -> list[dict[str, Any]]:
    operation_id = decoded["operation_id"]
    query_db_paths = decoded["query_database_paths"]
    warmup_db_paths = decoded["warmup_database_paths"]
    samples: list[dict[str, Any]] = []
    for query in decoded["queries"]:
        qid = query["id"]
        q_db = (
            query_db_paths[qid]
            if query_db_paths is not None
            else decoded["database_path"]
        )
        for w_idx in range(decoded["warmup_per_query"]):
            w_db = warmup_db_paths[qid][w_idx] if warmup_db_paths is not None else q_db
            eng = _open_engine(
                sdk, w_db, decoded["use_default_embedder"], decoded["scope_policy"]
            )
            try:
                if operation_id != "engine.open":
                    if hasattr(eng, "drain"):
                        eng.drain(timeout_s=decoded["timeout_s"])
                    view = sdk.ReadView(valid_as_of=decoded["valid_as_of"])
                    _BINDINGS[operation_id](sdk, eng, query, view, decoded, {})
            finally:
                _close_engine(eng)

        if operation_id == "engine.open":
            start_ns = time.perf_counter_ns()
            eng = _open_engine(
                sdk, q_db, decoded["use_default_embedder"], decoded["scope_policy"]
            )
            elapsed_ns = time.perf_counter_ns() - start_ns
            try:
                _record_open_report(eng, effective_options)
            finally:
                _close_engine(eng)
            samples.append(
                {
                    "query_id": qid,
                    "elapsed_ns": elapsed_ns,
                    "ids": [],
                    "receipt": {"opened": True},
                }
            )
            continue

        eng = _open_engine(
            sdk, q_db, decoded["use_default_embedder"], decoded["scope_policy"]
        )
        run_error: Exception | None = None
        try:
            _record_open_report(eng, effective_options)
            if hasattr(eng, "drain"):
                eng.drain(timeout_s=decoded["timeout_s"])
            view = sdk.ReadView(valid_as_of=decoded["valid_as_of"])
            binding = _BINDINGS[operation_id]
            start_ns = time.perf_counter_ns()
            materialized = binding(sdk, eng, query, view, decoded, {})
            elapsed_ns = time.perf_counter_ns() - start_ns
            if operation_id == "engine.purge":
                if (
                    sdk.read.get(
                        eng, materialized, view=sdk.ReadView(include_inactive=True)
                    )
                    is not None
                ):
                    raise DriverRefusal("purge_verification_failed")
            samples.append(
                _build_sample(
                    operation_id, qid, elapsed_ns, materialized, decoded["normalizer"]
                )
            )
        except Exception as exc:
            run_error = exc
        finally:
            try:
                eng.close()
            except Exception:
                run_error = DriverRefusal("close_failure")
        if run_error is not None:
            raise run_error
    return samples


def _typed_error(exc: Exception, sdk: Any | None) -> dict[str, Any]:
    if isinstance(exc, DriverRefusal):
        return {"kind": exc.kind}
    if isinstance(exc, (TypeError, ValueError)):
        return {"kind": "invalid_request"}
    if sdk is not None and isinstance(exc, sdk.errors.EngineError):
        payload: dict[str, Any] = {"kind": type(exc).__name__}
        fields: dict[str, Any] = {}
        for field in _SAFE_ERROR_FIELDS:
            value = getattr(exc, field, None)
            if isinstance(value, (bool, int, float, str)) and field != "reason":
                fields[field] = value
        if fields:
            payload["fields"] = fields
        return payload
    return {"kind": "driver_failure"}


def _peak_rss_bytes() -> int | None:
    system = platform.system()
    if system == "Linux":
        try:
            status = Path("/proc/self/status").read_text(encoding="ascii")
        except OSError:
            return None
        for line in status.splitlines():
            if line.startswith("VmHWM:"):
                fields = line.split()
                if len(fields) == 3 and fields[2] == "kB" and fields[1].isdigit():
                    return int(fields[1]) * 1024
        return None
    if system == "Darwin":
        import resource

        rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        return int(rss) if rss > 0 else None
    if system == "Windows":
        import ctypes
        from ctypes import wintypes

        class _ProcessMemoryCounters(ctypes.Structure):
            _fields_ = [
                ("cb", wintypes.DWORD),
                ("PageFaultCount", wintypes.DWORD),
                ("PeakWorkingSetSize", ctypes.c_size_t),
                ("WorkingSetSize", ctypes.c_size_t),
                ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                ("PagefileUsage", ctypes.c_size_t),
                ("PeakPagefileUsage", ctypes.c_size_t),
            ]

        counters = _ProcessMemoryCounters()
        counters.cb = ctypes.sizeof(counters)
        kernel32 = ctypes.windll.kernel32
        psapi = ctypes.windll.psapi
        kernel32.GetCurrentProcess.restype = wintypes.HANDLE
        psapi.GetProcessMemoryInfo.argtypes = [
            wintypes.HANDLE,
            ctypes.POINTER(_ProcessMemoryCounters),
            wintypes.DWORD,
        ]
        psapi.GetProcessMemoryInfo.restype = wintypes.BOOL
        handle = kernel32.GetCurrentProcess()
        if psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            return int(counters.PeakWorkingSetSize)
        return None
    return None


def execute(request: object, *, sdk: Any | None = None) -> dict[str, Any]:
    """Execute one fixed protocol request; dependency injection is for tests only."""

    response = _response(request)
    try:
        raw = _require_dict(request)
        schema_version = raw.get("schema_version")
        if schema_version not in {SCHEMA_VERSION, SCHEMA_VERSION_V2}:
            raise DriverRefusal("invalid_request")
        if raw.get("mode") == "capabilities":
            ops = _V2_OPERATIONS if schema_version == SCHEMA_VERSION_V2 else _V1_OPERATIONS
            response.update(
                status="complete",
                operations=[
                    {"operation_id": operation_id, "operation_version": version}
                    for operation_id, version in ops
                ],
            )
            return response
        decoded = _decode(raw)
        if sdk is None:
            try:
                sdk = importlib.import_module("fathomdb")
            except Exception as exc:
                raise DriverRefusal("sdk_import_failure") from exc
        response["identity"] = _sdk_identity(sdk, decoded["expected_native_sha256"])
        response["effective_options"] = {
            "view": {"valid_as_of": decoded["valid_as_of"]},
            "warmup_per_query": decoded["warmup_per_query"],
            "requested_timeout_ms": decoded["timeout_ms"],
            "timeout_s": decoded["timeout_s"],
            "effective_native_timeout_ms": int(decoded["timeout_s"] * 1000),
            "sqlite_mode": "performance",
        }
        if decoded["limit"] is not None:
            response["effective_options"]["limit"] = decoded["limit"]
        if decoded["depth"] is not None:
            response["effective_options"]["depth"] = decoded["depth"]
        if decoded["operation_id"] == "engine.search_projected_text":
            response["effective_options"].update(
                name=decoded["name"], filter=decoded["filter"]
            )
        if decoded["operation_id"] in _HYBRID_CAPABLE_OPS:
            response["effective_options"]["use_default_embedder"] = decoded[
                "use_default_embedder"
            ]
        if decoded["operation_id"] == "engine.search":
            response["effective_options"].update(
                rerank_depth=decoded["rerank_depth"], pool_n=decoded["pool_n"]
            )
        if decoded["raw_expand_options"]:
            response["effective_options"].update(decoded["raw_expand_options"])
        sdk.admin.configure_runtime(sqlite_mode="performance")

        use_per_query_open = (
            decoded["operation_id"] == "engine.open"
            or decoded["per_query_open"]
            or (
                decoded["operation_id"] in _MUTATING_OPS
                and decoded["query_database_paths"] is not None
            )
        )
        if use_per_query_open:
            samples = _run_per_query_open(sdk, decoded, response["effective_options"])
        else:
            engine = _open_engine(
                sdk,
                decoded["database_path"],
                decoded["use_default_embedder"],
                decoded["scope_policy"],
            )
            run_error: Exception | None = None
            samples = []
            try:
                _record_open_report(engine, response["effective_options"])
                if hasattr(engine, "drain"):
                    engine.drain(timeout_s=decoded["timeout_s"])
                binding = _BINDINGS[decoded["operation_id"]]
                for query in decoded["queries"]:
                    view = sdk.ReadView(valid_as_of=decoded["valid_as_of"])
                    setup = _prepare_query_setup(sdk, engine, query, decoded)
                    for _ in range(decoded["warmup_per_query"]):
                        binding(sdk, engine, query, view, decoded, setup)
                    start_ns = time.perf_counter_ns()
                    materialized = binding(sdk, engine, query, view, decoded, setup)
                    elapsed_ns = time.perf_counter_ns() - start_ns
                    if decoded["operation_id"] == "engine.purge":
                        if (
                            sdk.read.get(
                                engine,
                                materialized,
                                view=sdk.ReadView(include_inactive=True),
                            )
                            is not None
                        ):
                            raise DriverRefusal("purge_verification_failed")
                    samples.append(
                        _build_sample(
                            decoded["operation_id"],
                            query["id"],
                            elapsed_ns,
                            materialized,
                            decoded["normalizer"],
                        )
                    )
            except Exception as exc:
                run_error = exc
            finally:
                try:
                    engine.close()
                except Exception:
                    run_error = DriverRefusal("close_failure")
            if run_error is not None:
                raise run_error

        response.update(status="complete", samples=samples)
        peak_rss = _peak_rss_bytes()
        if peak_rss is not None:
            response["resources"] = {"driver_peak_rss_bytes": peak_rss}
    except Exception as exc:
        response["status"] = "blocked"
        response["samples"] = []
        response["error"] = _typed_error(exc, sdk)
    return response


def main(argv: list[str] | None = None) -> int:
    """Read one request file and emit exactly one JSON protocol response."""

    args = sys.argv[1:] if argv is None else argv
    try:
        if len(args) != 1:
            raise DriverRefusal("invalid_request")
        request = json.loads(Path(args[0]).read_text(encoding="utf-8"))
        with contextlib.redirect_stdout(sys.stderr):
            response = execute(request)
    except (OSError, UnicodeError, json.JSONDecodeError, DriverRefusal) as exc:
        response = _response(None)
        response["error"] = _typed_error(exc, None)
    print(json.dumps(response, separators=(",", ":"), sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
