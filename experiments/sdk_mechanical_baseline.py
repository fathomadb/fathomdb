"""Fixed, mechanically checked .36 CPU baselines; never an exact ranking oracle."""

from __future__ import annotations

import argparse
import base64
import dataclasses
import hashlib
from importlib import import_module
from importlib.metadata import distribution
import json
import math
import os
import random
import signal
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

from experiments.benchmark_statistics import analyze_p95
from experiments.sdk_benchmark import (
    _build_node_provenance,
    _check_treatment_environment,
    _database_bytes,
    _digest,
    _load_fixture,
    _unique_object,
    _verified_binding,
    wrapper_sha256,
)
from experiments.sdk_drivers.python_driver import _peak_rss_bytes, _sdk_identity

PLAN_SCHEMA = "release037.mechanical-baseline.run.v1"
RANKING_ORACLE_STATUS = "unverified"
BGE_REVISION = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"
FIXTURE_SHA = "07251e0b461caebb081c4a1314d3e5d7cce0246958bed7855f8d7fcf6929bf10"
ROOT = Path(__file__).resolve().parents[1]
BINDINGS = {
    "fixture",
    "native",
    "installed_record",
    "install_origin",
    "owned_receipt",
    "lock",
    "runner",
    "statistics",
    "classification",
}


def _json(path: Path) -> Any:
    return json.loads(path.read_text(), object_pairs_hook=_unique_object)


def _save(path: Path, value: Any) -> None:
    text = json.dumps(value, indent=2, allow_nan=False) + "\n"
    path.write_text(text)


def _require(condition: bool, reason: str) -> None:
    if not condition:
        raise ValueError(reason)


def model_assets() -> list[dict[str, str]]:
    """Return the six loader pins already qualified in the Slice 10 input inventory."""
    inventory = _json(ROOT / "dev/plans/0.8.37/gate-2/manifests/inputs.json")
    pins = [
        {"path": row["path"], "sha256": row["sha256"]}
        for row in inventory["verified_at_planning"]
        if "/.cache/fathomdb/" in row["path"]
    ]
    _require(len(pins) == 6, "qualified model inventory must contain six loader files")
    return sorted(pins, key=lambda row: row["path"])


def check_plan(plan: dict[str, Any]) -> None:
    """Reject unknown controls and invalid bindings before opening any SDK store."""
    _require(
        set(plan) == {"schema_version", "bindings", "assets", "cpu_ids"},
        "plan fields mismatch",
    )
    _require(plan["schema_version"] == PLAN_SCHEMA, "plan schema mismatch")
    _require(plan["cpu_ids"] == [0, 1, 2, 3], "fixed four-core affinity required")
    _require(
        isinstance(plan["bindings"], dict) and set(plan["bindings"]) == BINDINGS,
        "binding fields mismatch",
    )
    _require(
        isinstance(plan["assets"], list) and len(plan["assets"]) == 6,
        "six pinned model assets required",
    )
    for binding in [*plan["bindings"].values(), *plan["assets"]]:
        _require(
            isinstance(binding, dict) and set(binding) == {"path", "sha256"},
            "strict path/hash binding required",
        )
        _require(
            isinstance(binding["path"], str) and Path(binding["path"]).is_absolute(),
            "absolute binding required",
        )
        sha = binding["sha256"]
        _require(
            isinstance(sha, str)
            and len(sha) == 64
            and all(c in "0123456789abcdef" for c in sha),
            "SHA256 required",
        )

    _require(
        sorted(plan["assets"], key=lambda row: row["path"]) == model_assets(),
        "exact qualified loader pins required",
    )


def check_fixture(
    fixture: dict[str, Any],
) -> tuple[dict[str, Any], list[dict[str, str]]]:
    """Validate static eligibility and alias existing singleton gold to expected_id."""
    _require(fixture.get("schema_version") == "sdk.fixture.v2", "v2 fixture required")
    _require(fixture.get("scope_policy") == {"scoped": "bench"}, "fixed scope required")
    corpus, queries = fixture["corpus"], fixture["queries"]
    _require(
        len(corpus) == 1000 and len(queries) == 20,
        "fixed 1000 rows and 20 queries required",
    )
    rows = {row["id"]: row for row in corpus}
    _require(
        len(rows) == 1000 and all(isinstance(k, str) and k for k in rows),
        "unique nonempty row IDs required",
    )
    for row in corpus:
        _require(
            row.get("kind", "doc") == "doc" and isinstance(row["body"], str),
            "eligible canonical documents required",
        )
        _require(not row.get("deleted", False), "active rows required")
        _require(
            row.get("valid_from", 0) <= 1700000000 < row.get("valid_until", 4000000000),
            "fixed-view validity required",
        )
    out = []
    for query in queries:
        expected = fixture["gold"].get(query["id"])
        _require(
            isinstance(expected, list) and len(expected) == 1 and expected[0] in rows,
            "singleton known target required",
        )
        target = expected[0]
        _require(
            query.get("seed_id") == target
            and bool(query["text"])
            and query["text"] in rows[target]["body"],
            "gold, seed and literal target must agree",
        )
        out.append({"id": query["id"], "text": query["text"], "expected_id": target})
    _require(
        len({q["id"] for q in out}) == 20
        and set(fixture["gold"]) == {q["id"] for q in out},
        "unique complete query identities required",
    )
    return rows, out


def _finite(value: Any) -> bool:
    return (
        not isinstance(value, bool)
        and isinstance(value, (int, float))
        and math.isfinite(value)
    )


def check_result(
    result: dict[str, Any], rows: dict[str, Any], expected_id: str, *, ce: bool
) -> dict[str, Any]:
    """Require membership, known-target presence and actual scores, without ranking claims."""
    _require(
        result.get("soft_fallback") is None and not result.get("degradations"),
        "reported fallback/degradation",
    )
    hits = result["hits"]
    _require(isinstance(hits, list) and len(hits) == 10, "exactly ten hits required")
    ids = []
    for hit in hits:
        identity = hit["id"]
        _require(
            identity["space"] == "logical" and identity["value"] in rows,
            "eligible logical hit required",
        )
        identifier = identity["value"]
        row = rows[identifier]
        _require(
            hit["kind"] == row.get("kind", "doc")
            and hit["source_id"] == row.get("source_id", f"sdk:{identifier}"),
            "hit provenance mismatch",
        )
        _require(_finite(hit["score"]), "finite final score required")
        score = hit["ce_score"]
        _require(
            (_finite(score) and 0 <= score <= 1) if ce else score is None,
            "CE coverage mismatch",
        )
        ids.append(identifier)
    _require(
        len(set(ids)) == 10 and expected_id in ids,
        "unique hits and known literal target required",
    )
    return {
        "hit_count": 10,
        "expected_id_present": True,
        "scored_hits": 10 if ce else 0,
        "result_sha256": hashlib.sha256(
            json.dumps(result, sort_keys=True, allow_nan=False).encode()
        ).hexdigest(),
    }


def check_readiness(
    generation: dict[str, Any], runtime: dict[str, Any]
) -> dict[str, Any]:
    """Require full supported dense coverage while allowing nonvector declarations."""
    _require(
        generation["readiness"] == "ready"
        and generation["runtime_state"] == "usable"
        and generation["pending_count"] == "0"
        and generation["failed_count"] == "0",
        "generation not ready",
    )
    _require(
        generation["observed_boundary"] == generation["ready_through"] == "1000",
        "fixed write boundary not ready",
    )
    _require(
        runtime["runtime_embedder_available"] is True, "embedder runtime unavailable"
    )
    dense = [
        p for p in runtime["projections"] if p["dense_readiness"] != "not_declared"
    ]
    _require(
        len(dense) == 1
        and dense[0]["name"] == "dense"
        and dense[0]["dense_readiness"] == "ready",
        "dense declaration not ready",
    )
    coverage = runtime["vector_coverage"]
    _require(
        coverage["status"] == "available" and coverage["records"] == 1000,
        "full stored coverage required",
    )
    profile = coverage["profile"]
    _require(
        profile["name"] == "fathomdb-bge-small-en-v1.5"
        and profile["revision"] == BGE_REVISION
        and profile["dimension"] == 384,
        "stored profile mismatch",
    )
    return {
        k: generation[k]
        for k in (
            "generation_id",
            "declaration_sha256",
            "observed_boundary",
            "ready_through",
        )
    }


def cell_order() -> list[tuple[int, str]]:
    """Return a fixed balanced serial order of the ten fresh repetition processes."""
    first = ["M02"] * 3 + ["M03"] * 2
    random.Random(83710).shuffle(first)
    return [
        (rep, cell)
        for rep, head in enumerate(first)
        for cell in (head, "M03" if head == "M02" else "M02")
    ]


def summarize(samples: list[dict[str, Any]]) -> dict[str, Any]:
    """Analyze complete blocks with the existing method; propose an absolute cap only."""
    analysis = analyze_p95(
        samples, expected_queries=20, repetitions=5, seed=83710, resamples=10000
    )
    cap = (
        math.ceil(1.02 * analysis["upper_ms"] * 10) / 10
        if analysis["status"] == "estimated"
        else None
    )
    return {
        "ranking_oracle_status": RANKING_ORACLE_STATUS,
        "analysis": analysis,
        "proposed_absolute_p95_ms": cap,
        "memory_ceiling_bytes": None,
    }


def fresh_output(path: Path) -> None:
    """Create one fresh output root; never reuse an earlier campaign/store."""
    _require(
        path.is_absolute() and not path.is_relative_to(ROOT),
        "fresh external absolute output required",
    )
    path.mkdir(parents=False, exist_ok=False)


def check_install_origin(owned: dict[str, Any], origin: dict[str, Any]) -> str:
    """Validate recorded install origin without claiming an absent archive was rehashed."""
    sha = owned["wheel_sha256"]
    _require(
        origin.get("archive_info", {}).get("hashes", {}).get("sha256") == sha,
        "historical wheel origin mismatch",
    )
    return sha


def _installed_files(plan: dict[str, Any]) -> int:
    dist = distribution("fathomdb")
    files = dist.files
    _require(files is not None, "installed file inventory unavailable")
    count = 0
    for file in files or []:
        if str(file).startswith("fathomdb/") and Path(str(file)).suffix in (
            ".py",
            ".pyi",
            ".so",
        ):
            pin = file.hash
            _require(
                pin is not None and pin.mode == "sha256",
                "hashed package RECORD entry required",
            )
            actual = (
                base64.urlsafe_b64encode(
                    hashlib.sha256(
                        Path(str(dist.locate_file(file))).read_bytes()
                    ).digest()
                )
                .decode()
                .rstrip("=")
            )
            _require(
                pin is not None and actual == pin.value,
                "installed package RECORD mismatch",
            )
            count += 1
    _require(count > 0, "hashed installed package files missing")
    for name, filename in (
        ("installed_record", "RECORD"),
        ("install_origin", "direct_url.json"),
    ):
        matches = [
            Path(str(dist.locate_file(f))).resolve()
            for f in files or []
            if str(f).endswith(".dist-info/" + filename)
        ]
        _require(
            matches == [Path(plan["bindings"][name]["path"]).resolve()],
            "installed metadata path mismatch",
        )
    return count


def source_paths() -> dict[str, Path]:
    """Return actual workspace source locations required by the plan binding."""
    return {
        "runner": Path(__file__),
        "statistics": ROOT / "experiments/benchmark_statistics.py",
        "lock": ROOT / "Cargo.lock",
    }


def _preflight(plan_path: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    _check_treatment_environment()
    _require(
        not os.environ.get("XDG_CACHE_HOME")
        or Path(os.environ["XDG_CACHE_HOME"]).resolve() == Path.home() / ".cache",
        "model cache override refused",
    )
    plan = _json(plan_path)
    check_plan(plan)
    for name, binding in plan["bindings"].items():
        _verified_binding(binding, name)
    for binding in plan["assets"]:
        _verified_binding(binding, "model asset")
    _require(
        plan["bindings"]["fixture"]["sha256"] == FIXTURE_SHA, "pinned scale-1k required"
    )
    for name, file in source_paths().items():
        _require(
            Path(plan["bindings"][name]["path"]).resolve() == file.resolve(),
            "source binding path mismatch",
        )
    _require(
        Path(sys.prefix).resolve() == ROOT / ".venv",
        "checkout-owned interpreter required",
    )
    sdk: Any = import_module("fathomdb")

    identity = _sdk_identity(sdk, plan["bindings"]["native"]["sha256"])
    package_file = sdk.__file__
    if package_file is None:
        raise ValueError("SDK package path unavailable")
    _require(
        Path(sdk._fathomdb.__file__).resolve()
        == Path(plan["bindings"]["native"]["path"]).resolve()
        and Path(package_file).resolve().is_relative_to(ROOT / ".venv"),
        "owned installed SDK required",
    )
    _require(identity["sdk_version"] == "0.8.36", ".36 product control required")
    owned = _json(Path(plan["bindings"]["owned_receipt"]["path"]))
    _require(
        owned["native"]["sha256"] == identity["native_sha256"]
        and owned["wheel_sha256"]
        == "b7908356c3aa18e04d3570a5b61c5a281345525627329fbb79ba95e46fe60951"
        and owned["features"]
        == "pyo3/extension-module,default-embedder,default-reranker",
        "owned CPU build receipt mismatch",
    )
    check_install_origin(owned, _json(Path(plan["bindings"]["install_origin"]["path"])))
    identity["wrapper_sha256"] = wrapper_sha256(
        "python", native_path=plan["bindings"]["native"]["path"]
    )
    _require(
        identity["wrapper_sha256"]
        == "77a3e9ca6f83213b40d34a98b6f33803d43dd3d1cd12148320634c406b5bdee9",
        "qualified installed wrapper mismatch",
    )
    installed_count = _installed_files(plan)
    status = subprocess.check_output(
        ["git", "status", "--porcelain"], cwd=ROOT, text=True
    )
    _require(not status.strip(), "clean committed candidate required")
    subprocess.run(
        [
            "git",
            "diff",
            "--exit-code",
            "v0.8.36",
            "--",
            "src/rust",
            "src/python",
            "src/ts",
            ":(exclude)**/*.md",
        ],
        cwd=ROOT,
        check=True,
        stdout=subprocess.PIPE,
    )
    return plan, {
        "candidate": subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True
        ).strip(),
        "identity": identity,
        "plan_sha256": _digest(plan_path),
        "bindings": plan["bindings"],
        "assets": plan["assets"],
        "installed_hashed_files_verified": installed_count,
        "historical_wheel_sha256": owned["wheel_sha256"],
        "wheel_archive_freshly_rehashed": False,
        "wheel_archive_available": Path(owned["wheel"]).is_file(),
    }


def _open(sdk: Any, database: Path) -> Any:
    return sdk.Engine.open(
        str(database),
        config=sdk.EngineConfig(scope_policy=sdk.ScopePolicy.single("bench")),
        use_default_embedder=True,
    )


def _report(engine: Any) -> dict[str, Any]:
    report = dataclasses.asdict(engine.open_report())
    for field in ("embedder_device_resolution", "reranker_device_resolution"):
        _require(
            report[field]["effective_device"]["kind"] == "cpu",
            "CPU-only resolution required",
        )
    _require(
        report["reranker_compiled"]
        and report["rerank_available"]
        and not report["cuda_compiled"],
        "CPU CE must be available",
    )
    return report


def _state(sdk: Any, engine: Any, rows: dict[str, Any]) -> dict[str, Any]:
    generation = dataclasses.asdict(sdk.read.projection_generation_status(engine))
    runtime = dataclasses.asdict(sdk.read.projection_status(engine))
    witness = check_readiness(generation, runtime)
    identifiers = list(rows)
    cursors = []
    for offset in range(0, 1000, 250):
        ids = identifiers[offset : offset + 250]
        records = sdk.read.get_many(
            engine, ids, view=sdk.ReadView(valid_as_of=1700000000)
        )
        _require(len(records) == len(ids), "canonical read count mismatch")
        for identifier, record in zip(ids, records, strict=True):
            row = rows[identifier]
            if record is None:
                raise ValueError("canonical record missing")
            _require(
                record is not None
                and record.logical_id == identifier
                and record.body == row["body"]
                and record.kind == row.get("kind", "doc")
                and record.properties == row.get("properties"),
                "canonical readback mismatch",
            )
            cursors.append(getattr(record, "write_cursor"))
    _require(len(set(cursors)) == 1000, "1000 distinct committed rows required")
    witness["eligible_sha256"] = hashlib.sha256(
        json.dumps(rows, sort_keys=True).encode()
    ).hexdigest()
    return witness


def _resources(database: Path, output: Path) -> dict[str, Any]:
    rss = _peak_rss_bytes()
    _require(isinstance(rss, int) and rss > 0, "process VmHWM unavailable")
    _require(
        _database_bytes(database) <= 2**31
        and sum(
            p.stat().st_size
            for p in output.iterdir()
            if p.is_file() and not p.name.startswith(database.name)
        )
        <= 2**31,
        "artifact storage budget exhausted",
    )
    return {
        "process_peak_rss_bytes": rss,
        "rss_observer": "Linux procfs VmHWM bytes",
        "process_cpu_seconds": time.process_time(),
        "load": Path("/proc/loadavg").read_text().strip(),
    }


def _arm_query_watchdog() -> None:
    signal.signal(signal.SIGALRM, signal.SIG_DFL)
    signal.setitimer(signal.ITIMER_REAL, 30)


def _worker(job_path: Path) -> int:
    job = _json(job_path)
    plan, provenance = _preflight(Path(job["plan"]))
    os.sched_setaffinity(0, set(plan["cpu_ids"]))
    _require(sorted(os.sched_getaffinity(0)) == plan["cpu_ids"], "affinity mismatch")
    fixture = _load_fixture(plan["bindings"]["fixture"])
    rows, queries = check_fixture(fixture)
    sdk: Any = import_module("fathomdb")

    database, output = Path(job["database"]), Path(job["output"])
    receipt: dict[str, Any] = {
        "status": "started",
        "ranking_oracle_status": RANKING_ORACLE_STATUS,
        "provenance": provenance,
        "samples": [],
        "calls": [],
        "phase": job["phase"],
        "affinity": sorted(os.sched_getaffinity(0)),
    }
    engine = None
    try:
        engine = _open(sdk, database)
        receipt["open_report"] = _report(engine)
        if job["phase"] == "setup":
            specs = []
            for spec in fixture["projections"]:
                roles = set(spec["roles"])
                specs.append(
                    sdk.ProjectionSpec(
                        name=spec["name"],
                        roles=frozenset(
                            "searchable" if x == "vector" else x for x in roles
                        ),
                        fts="searchable" in roles,
                        vector="vector" in roles,
                        entity_class=spec["entity_class"],
                    )
                )
            engine.configure_projections(specs)
            items = []
            for row in rows.values():
                item = {
                    "logical_id": row["id"],
                    "body": row["body"],
                    "kind": row.get("kind", "doc"),
                    "source_id": row.get("source_id", f"sdk:{row['id']}"),
                }
                for key in ("properties", "valid_from", "valid_until"):
                    if key in row:
                        item[key] = row[key]
                item["provenance"] = _build_node_provenance(row)
                items.append(item)
            started = time.perf_counter()
            written = engine.write(items)
            _require(
                len(written.row_cursors) == 1000
                and len(set(written.row_cursors)) == 1000,
                "1000 committed cursors required",
            )
            remaining = 300 - (time.perf_counter() - started)
            _require(remaining > 0, "setup first-write deadline exhausted")
            engine.drain(timeout_s=remaining)
            receipt["first_write_to_ready_seconds"] = time.perf_counter() - started
            _require(
                receipt["first_write_to_ready_seconds"] <= 300,
                "setup readiness deadline exhausted",
            )
            receipt["state"] = _state(sdk, engine, rows)
        else:
            cell, rep = job["cell"], job["repetition"]
            _require(
                cell in ("M02", "M03") and type(rep) is int and 0 <= rep < 5,
                "invalid fixed cell/repetition",
            )
            receipt.update(cell=cell, repetition=rep)
            before = _state(sdk, engine, rows)
            _require(before == job["state"], "prepared store changed")
            schedule = [(False, query) for query in queries for _ in range(2)] + [
                (True, query) for query in queries
            ]
            for timed, query in schedule:
                receipt["in_flight"] = {"query_id": query["id"], "timed": timed}
                _save(Path(job["receipt"]), receipt)
                _arm_query_watchdog()
                start = time.perf_counter_ns()
                try:
                    raw = engine.search(
                        query["text"],
                        view=sdk.ReadView(valid_as_of=1700000000),
                        limit=10,
                        use_graph_arm=False,
                        rerank_depth=20 if cell == "M03" else 0,
                        pool_n=20 if cell == "M03" else None,
                    )
                    result = {
                        "hits": [
                            {
                                "id": {"space": h.id.space, "value": h.id.value},
                                "kind": h.kind,
                                "source_id": h.source_id,
                                "score": h.score,
                                "ce_score": h.ce_score,
                            }
                            for h in raw.results
                        ],
                        "soft_fallback": raw.soft_fallback,
                        "degradations": raw.degradations,
                    }
                    elapsed = time.perf_counter_ns() - start
                except Exception as error:
                    receipt["calls"].append(
                        {
                            "query_id": query["id"],
                            "timed": timed,
                            "elapsed_ns": time.perf_counter_ns() - start,
                            "error_type": type(error).__name__,
                        }
                    )
                    raise
                finally:
                    signal.setitimer(signal.ITIMER_REAL, 0)
                receipt.pop("in_flight", None)
                call = {
                    "query_id": query["id"],
                    "expected_id": query["expected_id"],
                    "timed": timed,
                    "elapsed_ns": elapsed,
                }
                receipt["calls"].append(call)
                call.update(
                    check_result(result, rows, query["expected_id"], ce=cell == "M03")
                )
                call["hits"] = result["hits"]
                if timed:
                    receipt["samples"].append(
                        {"query_id": query["id"], "elapsed_ns": elapsed}
                    )
                receipt["resources"] = _resources(database, output)
                _save(Path(job["receipt"]), receipt)
            _require(_state(sdk, engine, rows) == before, "store changed during cell")
            receipt["state"] = before
        receipt["status"] = "complete"
    except Exception as error:
        receipt.update(
            status="blocked", error_type=type(error).__name__, error=str(error)
        )
        raise
    finally:
        if engine is not None:
            engine.close()
        receipt["resources"] = _resources(database, output)
        _save(Path(job["receipt"]), receipt)
    return 0


def run(plan_path: Path, output: Path) -> dict[str, Any]:
    """Run exactly one bounded CPU campaign; preserve failures and never retry cells."""
    plan, provenance = _preflight(plan_path)
    fresh_output(output)
    started = time.monotonic()
    result: dict[str, Any] = {
        "schema_version": "release037.mechanical-baseline.result.v1",
        "status": "started",
        "ranking_oracle_status": RANKING_ORACLE_STATUS,
        "quality_claims": [],
        "provenance": provenance,
        "order": cell_order(),
        "budget_seconds": 1200,
        "paid_usd": 0,
        "processes": [],
        "cells": {},
    }
    database = output / "store.sqlite"
    setup_state: dict[str, Any] = {}
    try:
        for phase, rep, cell in [
            ("setup", -1, "setup"),
            *[("query", rep, cell) for rep, cell in cell_order()],
        ]:
            job = {
                "phase": phase,
                "repetition": rep,
                "cell": cell,
                "plan": str(plan_path),
                "database": str(database),
                "output": str(output),
                "state": setup_state,
                "receipt": str(output / f"{rep}-{cell}.json"),
            }
            job_path = output / "job.json"
            _save(job_path, job)
            remaining = 1200 - (time.monotonic() - started)
            _require(remaining > 0, "campaign wall budget exhausted")
            with (output / f"{rep}-{cell}.log").open("x") as log:
                completed = subprocess.run(
                    [
                        sys.executable,
                        "-m",
                        "experiments.sdk_mechanical_baseline",
                        "--worker",
                        str(job_path),
                    ],
                    cwd=ROOT,
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    timeout=remaining,
                )
            result["processes"].append(
                {
                    "phase": phase,
                    "repetition": rep,
                    "cell": cell,
                    "exit": completed.returncode,
                    "receipt": job["receipt"],
                }
            )
            _require(
                completed.returncode == 0, f"{cell} process failed; see raw receipt/log"
            )
            receipt = _json(Path(job["receipt"]))
            _require(receipt["status"] == "complete", "incomplete process receipt")
            if phase == "setup":
                setup_state = receipt["state"]
            _save(output / "result.json", result)
        for cell in ("M02", "M03"):
            repetitions = [_json(output / f"{rep}-{cell}.json") for rep in range(5)]
            samples = [sample for rep in repetitions for sample in rep["samples"]]
            _require(
                all(
                    len(rep["calls"]) == 60 and len(rep["samples"]) == 20
                    for rep in repetitions
                ),
                "fixed call counts required",
            )
            result["cells"][cell] = {
                **summarize(samples),
                "samples": samples,
                "timed_calls": 100,
                "warmup_calls": 200,
                "expected_target_checks_passed": 300,
                "returned_scored_hits": 3000 if cell == "M03" else 0,
                "observed_peak_rss_bytes": max(
                    rep["resources"]["process_peak_rss_bytes"] for rep in repetitions
                ),
            }
        after_plan, after = _preflight(plan_path)
        _require(
            after_plan == plan and after == provenance,
            "source/input provenance changed",
        )
        _require(time.monotonic() - started <= 1200, "campaign wall budget exhausted")
        result["status"] = "complete"
    except Exception as error:
        result.update(
            status="blocked", error_type=type(error).__name__, error=str(error)
        )
        raise
    finally:
        result["elapsed_seconds"] = time.monotonic() - started
        _save(output / "result.json", result)
    return result


def main() -> int:
    """Execute the fixed plan, or a private child job, returning nonzero on refusal."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", type=Path)
    parser.add_argument("--plan", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.worker:
        return _worker(args.worker)
    parser.error("--plan and --output required") if not (
        args.plan and args.output
    ) else None
    print(
        json.dumps(
            {"status": run(args.plan.resolve(), args.output.resolve())["status"]}
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
