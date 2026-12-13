"""One finite identity-preserving Candle study; speed never overrides promotion gates."""

from __future__ import annotations

import argparse
import dataclasses
import hashlib
from importlib import import_module
import json
import os
from pathlib import Path
import random
import signal
import sqlite3
import subprocess
import sys
import time
from typing import Any

import numpy as np

from experiments import sdk_mechanical_baseline as base
from experiments.benchmark_statistics import analyze_p95
from experiments.sdk_benchmark import (
    _build_node_provenance,
    _digest,
    _load_fixture,
    _verified_binding,
)

SCHEMA = "release037.candle-study.run.v1"
ROOT = Path(__file__).resolve().parents[1]
GRID = {
    "C0": {"batch": False, "threads": 2, "pool": 5},
    "C1": {"batch": True, "threads": 2, "pool": 5},
    "C2": {"batch": True, "threads": 1, "pool": 5},
    "C3": {"batch": True, "threads": 2, "pool": 2},
}
VERDICT_KEY = "vector_equivalence_verified_fingerprint"


def check_plan(plan: dict[str, Any]) -> None:
    """Admit only the approved grid, one-hour campaign and exact bound input shape."""
    if set(plan) != {
        "schema_version",
        "base_plan",
        "old_store",
        "runner",
        "wall_seconds",
        "grid",
        "memory_ceiling_bytes",
    }:
        raise ValueError("study plan fields mismatch")
    if (
        plan["schema_version"] != SCHEMA
        or json.dumps(plan["grid"], sort_keys=True) != json.dumps(GRID, sort_keys=True)
        or type(plan["wall_seconds"]) is not int
        or plan["wall_seconds"] != 3600
    ):
        raise ValueError("approved study controls required")
    if plan["memory_ceiling_bytes"] is not None:
        raise ValueError(
            "no reviewed feature scratch memory bound exists; promotion remains held"
        )
    for key in ("base_plan", "old_store", "runner"):
        pin = plan[key]
        if (
            not isinstance(pin, dict)
            or set(pin) != {"path", "sha256"}
            or not Path(pin["path"]).is_absolute()
            or len(pin["sha256"]) != 64
        ):
            raise ValueError("strict absolute source binding required")


def study_order() -> list[tuple[int, str]]:
    """Keep a fresh C0 control first in each block and freeze the remaining order."""
    rng = random.Random(83730)
    result = []
    for rep in range(3):
        others = ["C1", "C2", "C3"]
        rng.shuffle(others)
        result.extend((rep, cell) for cell in ["C0", *others])
    return result


def vector_equivalence(
    reference: dict[int, bytes], candidate: dict[int, bytes], mean: bytes
) -> dict[str, Any]:
    """Apply zero centered-sign flips and uncentered L2<=1e-5 to matched stored f32 rows."""
    if not reference or set(reference) != set(candidate) or len(mean) % 4 or not mean:
        raise ValueError("complete matching vector population and finite mean required")
    center = np.frombuffer(mean, dtype="<f4")
    if not np.isfinite(center).all():
        raise ValueError("finite mean required")
    maximum, flips = 0.0, 0
    for key, blob in reference.items():
        other = candidate[key]
        if len(blob) != len(mean) or len(other) != len(mean):
            raise ValueError("dimension mismatch")
        a, b = np.frombuffer(blob, dtype="<f4"), np.frombuffer(other, dtype="<f4")
        if not np.isfinite(a).all() or not np.isfinite(b).all():
            raise ValueError("finite vectors required")
        maximum = max(
            maximum, float(np.linalg.norm(a.astype(np.float64) - b.astype(np.float64)))
        )
        flips += int(np.count_nonzero((a - center > 0) != (b - center > 0)))
    return {
        "population": len(reference),
        "max_l2": maximum,
        "binary_flips": flips,
        "zero_binary_flips": flips == 0,
        "compatible": flips == 0 and maximum <= 1e-5,
    }


def promotion_allowed(
    *, identity: bool, idle: bool, busy: bool, memory: bool, speed_gain: float
) -> bool:
    """Correctness and all resource guards are necessary;20% improvement is a target only."""
    return identity and idle and busy and memory and speed_gain > 0


def ratio_pass(analysis: dict[str, Any]) -> bool:
    """Use the shared p95 ratio decision without promoting inconclusive estimates."""
    return analysis.get("ratio", {}).get("status") == "pass"


def backlog_complete(samples: list[dict[str, Any]]) -> bool:
    """Reject a contention claim if any timed call overlaps a drained/unknown backlog."""
    return bool(samples) and all(
        type(s.get("pending_before")) is int
        and s["pending_before"] > 0
        and type(s.get("pending_after")) is int
        and s["pending_after"] > 0
        for s in samples
    )


def background_rows(rows: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Render one fixed disjoint synthetic background cohort without changing the query rows."""
    return [
        {
            **row,
            "id": "background-" + row["id"],
            "kind": "background",
            "source_id": "background-" + row["source_id"],
        }
        for row in rows
    ]


def storage_observation(output: Path, *, cap: int = 2**31) -> dict[str, int]:
    """Enforce aggregate store/raw budgets across every child directory."""
    stores = raw = 0
    for path in output.rglob("*"):
        if path.is_file():
            if ".sqlite" in path.name:
                stores += path.stat().st_size
            else:
                raw += path.stat().st_size
    if stores > cap or raw > cap:
        raise ValueError("aggregate study store/raw budget exceeded")
    return {"store_bytes": stores, "raw_bytes": raw}


def _preflight(path: Path) -> tuple[dict[str, Any], dict[str, Any], dict[str, Any]]:
    plan = base._json(path)
    check_plan(plan)
    for key in ("base_plan", "old_store", "runner"):
        _verified_binding(plan[key], key)
    if Path(plan["runner"]["path"]).resolve() != Path(__file__).resolve():
        raise ValueError("study runner source mismatch")
    control, provenance = base._preflight(Path(plan["base_plan"]["path"]))
    return (
        plan,
        control,
        {"control": provenance, "study_plan_sha256": _digest(path), "bindings": plan},
    )


def _open(sdk: Any, path: Path, config: dict[str, Any]) -> Any:
    return sdk.Engine.open(
        str(path),
        config=sdk.EngineConfig(
            scope_policy=sdk.ScopePolicy.single("bench"),
            scheduler_runtime_threads=config["threads"],
            embedder_pool_size=config["pool"],
        ),
        use_default_embedder=True,
    )


def projection_options(spec: dict[str, Any]) -> dict[str, Any]:
    """Declare the fixed custom background vector kind while preserving base FTS/filter roles."""
    roles = set(spec["roles"])
    return {
        "name": spec["name"],
        "roles": frozenset("searchable" if r == "vector" else r for r in roles),
        "fts": "searchable" in roles,
        "vector": "vector" in roles,
        "entity_class": spec["entity_class"],
        "vector_kinds": ["background"] if "vector" in roles else None,
    }


def _items(rows: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [
        {
            "logical_id": r["id"],
            "kind": r["kind"],
            "body": r["body"],
            "source_id": r["source_id"],
            "properties": r["properties"],
            "valid_from": r["valid_from"],
            "valid_until": r["valid_until"],
            "provenance": _build_node_provenance(r),
        }
        for r in rows
    ]


def _stored_vectors(path: Path, count: int) -> tuple[dict[int, bytes], bytes, str]:
    with sqlite3.connect("file:" + str(path) + "?mode=ro", uri=True) as conn:
        rows = conn.execute(
            "SELECT r.write_cursor,f.embedding FROM _fathomdb_vector_rows r JOIN _fathomdb_vector_f32 f ON r.rowid=f.rowid WHERE r.kind='doc' ORDER BY r.write_cursor"
        ).fetchall()
        profile = conn.execute(
            "SELECT name,revision,dimension,mean_vec FROM _fathomdb_embedder_profiles WHERE profile='default'"
        ).fetchone()
    if (
        len(rows) != count
        or profile is None
        or profile[:3] != ("fathomdb-bge-small-en-v1.5", base.BGE_REVISION, 384)
        or profile[3] is None
    ):
        raise ValueError("complete qualified centered vector population required")
    vectors = {int(k): bytes(v) for k, v in rows}
    return (
        vectors,
        bytes(profile[3]),
        hashlib.sha256(b"".join(vectors.values())).hexdigest(),
    )


def _uncached_reopen(
    sdk: Any, source: Path, output: Path, config: dict[str, Any]
) -> dict[str, Any]:
    clone = output / "old-store-probe.sqlite"
    if clone.exists() or source.resolve() == clone.resolve():
        raise FileExistsError(clone)
    original = _digest(source)
    with (
        sqlite3.connect("file:" + str(source) + "?mode=ro", uri=True) as src,
        sqlite3.connect(clone) as dst,
    ):
        src.backup(dst)
    with sqlite3.connect(clone) as conn:
        before = conn.execute(
            "SELECT probe_ordinal,reference_vec FROM _fathomdb_embed_probe ORDER BY probe_ordinal"
        ).fetchall()
        if len(before) != 45:
            raise ValueError("original45 reference probes required")
        conn.execute("DELETE FROM _fathomdb_open_state WHERE key=?", (VERDICT_KEY,))
        conn.commit()
        if conn.execute(
            "SELECT count(*) FROM _fathomdb_open_state WHERE key=?", (VERDICT_KEY,)
        ).fetchone()[0]:
            raise ValueError("verdict cache was not cleared on the private clone")
    engine = _open(sdk, clone, config)
    try:
        report = base._report(engine)
    finally:
        engine.close()
    with sqlite3.connect(clone) as conn:
        after = conn.execute(
            "SELECT probe_ordinal,reference_vec FROM _fathomdb_embed_probe ORDER BY probe_ordinal"
        ).fetchall()
        marker = conn.execute(
            "SELECT count(*) FROM _fathomdb_open_state WHERE key=?", (VERDICT_KEY,)
        ).fetchone()[0]
    if before != after or marker != 1 or _digest(source) != original:
        raise ValueError("uncached old-store probe/reference/source invariant failed")
    return {
        "status": "accepted_uncached_reopen_under_frozen_engine_equivalence_contract",
        "reference_count": 45,
        "reference_sha256": hashlib.sha256(
            b"".join(bytes(row[1]) for row in before)
        ).hexdigest(),
        "source_sha256": original,
        "original_source_unchanged": True,
        "actual_forward_count": None,
        "effective_embedder_cpu": report["embedder_device_resolution"][
            "effective_device"
        ]["kind"],
    }


def _pending(sdk: Any, engine: Any) -> int:
    return int(sdk.read.projection_generation_status(engine).pending_count)


def _queries(
    sdk: Any,
    engine: Any,
    rows: dict[str, Any],
    queries: list[dict[str, str]],
    mode: str,
    receipt: dict[str, Any],
    file: Path,
    output: Path,
) -> None:
    rng = random.Random(83730)
    for rep in range(5):
        cells = ["M02", "M03"]
        if rng.randrange(2):
            cells.reverse()
        for cell in cells:
            schedule = [(False, q) for q in queries for _ in range(2)] + [
                (True, q) for q in queries
            ]
            for timed, query in schedule:
                pending_before = _pending(sdk, engine) if mode == "backlog" else None
                base._save(
                    output / "in-flight.json",
                    {
                        "mode": mode,
                        "query_id": query["id"],
                        "repetition": rep,
                        "cell": cell,
                        "timed": timed,
                    },
                )
                base._arm_query_watchdog()
                start = time.perf_counter_ns()
                try:
                    raw = engine.search(
                        query["text"],
                        filter=sdk.SearchFilter(kind="doc")
                        if mode == "backlog"
                        else None,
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
                finally:
                    signal.setitimer(signal.ITIMER_REAL, 0)
                call = {
                    "mode": mode,
                    "repetition": rep,
                    "cell": cell,
                    "query_id": query["id"],
                    "timed": timed,
                    "elapsed_ns": elapsed,
                    "pending_before": pending_before,
                    "pending_after": _pending(sdk, engine)
                    if mode == "backlog"
                    else None,
                    **base.check_result(
                        result, rows, query["expected_id"], ce=cell == "M03"
                    ),
                    "hits": result["hits"],
                }
                receipt["calls"].append(call)
                if len(receipt["calls"]) % 20 == 0:
                    receipt["storage"] = storage_observation(output.parent)
                    base._save(file, receipt)
    base._save(file, receipt)


def _worker(job_path: Path) -> int:
    job = base._json(job_path)
    plan, control, proof = _preflight(Path(job["plan"]))
    config = GRID[job["config"]]
    os.sched_setaffinity(0, {0, 1, 2, 3})
    if config["batch"]:
        os.environ["FATHOMDB_PROJECTION_BATCH"] = "1"
    fixture = _load_fixture(control["bindings"]["fixture"])
    rows, queries = base.check_fixture(fixture)
    sdk: Any = import_module("fathomdb")
    output, database, file = (
        Path(job["output"]),
        Path(job["output"]) / "store.sqlite",
        Path(job["receipt"]),
    )
    output.mkdir(exist_ok=False)
    receipt: dict[str, Any] = {
        "schema_version": "release037.candle-study.process.v1",
        "status": "started",
        "config": job["config"],
        "repetition": job["repetition"],
        "controls": config,
        "provenance": proof,
        "ranking_oracle_status": "unverified",
        "calls": [],
        "load_start": Path("/proc/loadavg").read_text().strip(),
    }
    engine = None
    try:
        receipt["uncached_old_store_reopen"] = _uncached_reopen(
            sdk, Path(plan["old_store"]["path"]), output, config
        )
        engine = _open(sdk, database, config)
        receipt["open_report"] = base._report(engine)
        specs = [
            sdk.ProjectionSpec(**projection_options(spec))
            for spec in fixture["projections"]
        ]
        engine.configure_projections(specs)
        begin = time.perf_counter()
        written = engine.write(_items(fixture["corpus"]))
        receipt["write_ack_seconds"] = time.perf_counter() - begin
        if len(written.row_cursors) != 1000:
            raise ValueError("1000 committed rows required")
        remaining = 300 - (time.perf_counter() - begin)
        if remaining <= 0:
            raise TimeoutError("first-write readiness deadline")
        engine.drain(timeout_s=remaining)
        ready_seconds = time.perf_counter() - begin
        if ready_seconds > 300:
            raise TimeoutError("readiness missed300seconds")
        receipt.update(
            first_write_to_ready_seconds=ready_seconds,
            useful_items_per_second=1000 / ready_seconds,
        )
        receipt["ready_state"] = base._state(sdk, engine, rows)
        ref, mean, ref_sha = _stored_vectors(Path(plan["old_store"]["path"]), 1000)
        got, got_mean, got_sha = _stored_vectors(database, 1000)
        receipt["stored_vector_equivalence"] = vector_equivalence(ref, got, mean)
        receipt["stored_vector_equivalence"].update(
            reference_sha256=ref_sha,
            candidate_sha256=got_sha,
            mean_sha256=hashlib.sha256(got_mean).hexdigest(),
            reference_mean_sha256=hashlib.sha256(mean).hexdigest(),
        )
        _queries(sdk, engine, rows, queries, "idle", receipt, file, output)
        if base._state(sdk, engine, rows) != receipt["ready_state"]:
            raise ValueError("idle store changed")
        background = background_rows(fixture["corpus"])
        begin_background = time.perf_counter()
        receipt["background_committed_rows"] = len(
            engine.write(_items(background)).row_cursors
        )
        if receipt["background_committed_rows"] != 1000:
            raise ValueError("fixed background write count")
        _queries(sdk, engine, rows, queries, "backlog", receipt, file, output)
        remaining = 300 - (time.perf_counter() - begin_background)
        if remaining <= 0:
            raise TimeoutError("fixed background observation budget exhausted")
        engine.drain(timeout_s=remaining)
        runtime = dataclasses.asdict(sdk.read.projection_status(engine))
        gen = dataclasses.asdict(sdk.read.projection_generation_status(engine))
        if (
            gen["readiness"] != "ready"
            or gen["pending_count"] != "0"
            or gen["failed_count"] != "0"
            or runtime["vector_coverage"]["records"] != 2000
        ):
            raise ValueError("background final readiness incomplete")
        receipt.update(
            background_final_generation=gen,
            background_total_seconds=time.perf_counter() - begin_background,
        )
        receipt["resources"] = base._resources(database, output)
        receipt["status"] = "complete"
    except Exception as error:
        receipt.update(
            status="blocked", error_type=type(error).__name__, error=str(error)
        )
        raise
    finally:
        if engine is not None:
            engine.close()
        receipt["load_end"] = Path("/proc/loadavg").read_text().strip()
        receipt["elapsed_cpu_seconds"] = time.process_time()
        base._save(file, receipt)
    return 0


def _cell_samples(
    processes: list[dict[str, Any]], config: str, mode: str, cell: str
) -> list[dict[str, Any]]:
    selected = sorted(
        [p for p in processes if p["config"] == config], key=lambda p: p["repetition"]
    )
    return [
        c
        for p in selected
        for c in p["calls"]
        if c["timed"] and c["mode"] == mode and c["cell"] == cell
    ]


def _summarize(processes: list[dict[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    controls = [p for p in processes if p["config"] == "C0"]
    control_available = len(controls) == 3 and all(
        p["status"] == "complete" and p.get("process_exit", 0) == 0 for p in controls
    )
    control_rate = (
        float(np.median([p["useful_items_per_second"] for p in controls]))
        if control_available
        else None
    )
    for config in GRID:
        group = [p for p in processes if p["config"] == config]
        if len(group) != 3 or any(
            p["status"] != "complete" or p.get("process_exit", 0) != 0 for p in group
        ):
            result[config] = {"status": "incomplete", "default_promotion": False}
            continue
        useful = [p["useful_items_per_second"] for p in group]
        identity = all(p["stored_vector_equivalence"]["compatible"] for p in group)
        summaries = {}
        guards = {"idle": True, "backlog": True}
        for mode in ("idle", "backlog"):
            for cell, cap in (("M02", 71.2), ("M03", 111.5)):
                samples = _cell_samples(processes, config, mode, cell)
                control = (
                    _cell_samples(processes, "C0", mode, cell)
                    if control_available
                    else []
                )
                analysis = analyze_p95(
                    samples,
                    expected_queries=20,
                    repetitions=15,
                    seed=83730,
                    resamples=10000,
                )
                ratio = (
                    analyze_p95(
                        control,
                        expected_queries=20,
                        repetitions=15,
                        candidate_samples=samples,
                        seed=83730,
                        resamples=10000,
                        ratio_limit=1.02,
                    )
                    if control_available and config != "C0"
                    else None
                )
                active = (
                    backlog_complete(samples) and backlog_complete(control)
                    if mode == "backlog"
                    else True
                )
                passed = (
                    analysis["status"] == "estimated"
                    and control_available
                    and active
                    and (analysis["upper_ms"] <= cap if mode == "idle" else True)
                    and (config == "C0" or (ratio is not None and ratio_pass(ratio)))
                )
                guards[mode] = guards[mode] and passed
                summaries[f"{mode}-{cell}"] = {
                    "analysis": analysis,
                    "paired_ratio": ratio,
                    "control_available": control_available,
                    "backlog_complete": active,
                    "samples_with_backlog": sum(
                        c["pending_before"] is not None
                        and c["pending_after"] is not None
                        and c["pending_before"] > 0
                        and c["pending_after"] > 0
                        for c in samples
                    ),
                    "timed_samples": len(samples),
                    "guard_pass": passed,
                }
        gain = (
            float(np.median(useful)) / control_rate - 1
            if control_rate is not None and control_rate > 0
            else None
        )
        result[config] = {
            "status": "complete",
            "useful_items_per_second": useful,
            "median_useful_items_per_second": float(np.median(useful)),
            "median_gain_vs_c0": gain,
            "twenty_percent_target_point_estimate_met": gain is not None
            and gain >= 0.2,
            "strict_stored_vector_equivalence": identity,
            "query_guards": summaries,
            "observed_peak_rss_bytes": max(
                p["resources"]["process_peak_rss_bytes"] for p in group
            ),
            "memory_ceiling_bytes": None,
            "default_promotion": promotion_allowed(
                identity=identity,
                idle=guards["idle"],
                busy=guards["backlog"],
                memory=False,
                speed_gain=gain or 0,
            ),
            "default_promotion_blockers": ["REVIEWED_SCRATCH_MEMORY_BOUND_UNAVAILABLE"],
        }
    return result


def run(plan_path: Path, output: Path) -> dict[str, Any]:
    """Execute the fixed twelve-store study once, preserving rejected/incomplete cells."""
    plan, _, proof = _preflight(plan_path)
    base.fresh_output(output)
    started = time.monotonic()
    result: dict[str, Any] = {
        "schema_version": "release037.candle-study.result.v1",
        "status": "started",
        "provenance": proof,
        "order": study_order(),
        "budget_seconds": 3600,
        "paid_usd": 0,
        "processes": [],
        "results": {},
        "ranking_oracle_status": "unverified",
        "default_changed": False,
    }
    try:
        for rep, config in study_order():
            job = {
                "plan": str(plan_path),
                "config": config,
                "repetition": rep,
                "output": str(output / f"{rep}-{config}"),
                "receipt": str(output / f"{rep}-{config}.json"),
            }
            base._save(output / "job.json", job)
            remaining = 3600 - (time.monotonic() - started)
            if remaining <= 0:
                raise TimeoutError("fixed study campaign exhausted")
            with (output / f"{rep}-{config}.log").open("x") as log:
                child = subprocess.run(
                    [
                        sys.executable,
                        "-m",
                        "experiments.candle_cpu_study",
                        "--worker",
                        str(output / "job.json"),
                    ],
                    cwd=ROOT,
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    timeout=remaining,
                )
            if Path(job["receipt"]).exists():
                receipt = base._json(Path(job["receipt"]))
            else:
                receipt = {
                    "config": config,
                    "repetition": rep,
                    "status": "blocked",
                    "calls": [],
                    "error": "worker stopped before terminal receipt",
                }
            receipt["process_exit"] = child.returncode
            result["processes"].append(receipt)
            result["storage"] = storage_observation(output)
            base._save(output / "result.json", result)
        result["results"] = _summarize(result["processes"])
        _, _, after = _preflight(plan_path)
        if after != proof:
            raise ValueError("source/input provenance changed")
        if time.monotonic() - started > 3600:
            raise TimeoutError("fixed study campaign exhausted")
        result["status"] = (
            "complete_with_explicit_blocked_cells"
            if any(p["status"] != "complete" for p in result["processes"])
            else "complete"
        )
    except Exception as error:
        result.update(
            status="blocked", error_type=type(error).__name__, error=str(error)
        )
        raise
    finally:
        result["elapsed_seconds"] = time.monotonic() - started
        base._save(output / "result.json", result)
    return result


def main() -> int:
    """Run a declared study or private worker job; never widen its grid implicitly."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", type=Path)
    parser.add_argument("--plan", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.worker:
        return _worker(args.worker)
    if not args.plan or not args.output:
        parser.error("--plan and --output required")
    print(
        json.dumps(
            {"status": run(args.plan.resolve(), args.output.resolve())["status"]}
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
