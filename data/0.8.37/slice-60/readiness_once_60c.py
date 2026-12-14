"""Single-attempt 10k / 300s readiness checkpoint runner for FathomDB 0.8.37 Slice 60C."""

from __future__ import annotations

import argparse
import dataclasses
import hashlib
import json
import os
import resource
import sqlite3
import time
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import fathomdb as sdk

from experiments.sdk_benchmark import _build_node_provenance
from experiments.slice60_checkpoints import (
    evaluate_60c_readiness_predicate,
    load_owned_native_receipt,
)

SCALE_10K_FIXTURE = Path("/home/coreyt/.cache/fathomdb-comp/0.8.35/track4/scale-10k.json")
SCALE_10K_SHA256 = "ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e"
DEFAULT_DB_DIR = Path("/mnt/data/fathomdb/0.8.37/slice-60/60c")
DEFAULT_RECEIPT_COPY = Path("data/0.8.37/slice-60/readiness-10k.json")


def run_readiness_once(
    *,
    db_dir: Path,
    receipt_copy: Path | None,
    repo_root: Path,
    fixture_path: Path = SCALE_10K_FIXTURE,
    deadline_seconds: float = 300.0,
) -> dict[str, Any]:
    """Run one genuine first-write-to-dense-ready attempt on scale-10k.json."""
    assert hashlib.sha256(fixture_path.read_bytes()).hexdigest() == SCALE_10K_SHA256
    payload = json.loads(fixture_path.read_text(encoding="utf-8"))
    assert len(payload["corpus"]) == 10000 and len(payload["queries"]) == 20

    db_dir.mkdir(parents=True, exist_ok=True)
    db_path = db_dir / "readiness-10k.sqlite"
    assert not db_path.exists(), f"refusing to overwrite existing attempt db: {db_path}"

    receipt: dict[str, Any] = {
        "schema_version": "release037.readiness.v1",
        "checkpoint": "60C",
        "requirement": "R37-READY-CHECKPOINT",
        "attempt": 1,
        "deadline_seconds": deadline_seconds,
        "corpus_count": 10000,
        "query_count": 20,
        "fixture_path": str(fixture_path),
        "fixture_sha256": SCALE_10K_SHA256,
        "source_binding": load_owned_native_receipt(repo_root),
        "affinity": sorted(os.sched_getaffinity(0)),
        "load_start": Path("/proc/loadavg").read_text(encoding="utf-8").strip(),
        "spend_usd": 0.0,
        "status": "setup",
    }

    def _save() -> None:
        receipt["process_peak_rss_bytes"] = (
            resource.getrusage(resource.RUSAGE_SELF).ru_maxrss * 1024
        )
        receipt["process_cpu_seconds"] = time.process_time()
        receipt["database_bytes"] = sum(
            p.stat().st_size for p in db_path.parent.glob(db_path.name + "*") if p.is_file()
        )
        assert receipt["database_bytes"] <= 2147483648
        serialized = json.dumps(receipt, indent=2, allow_nan=False) + "\n"
        (db_dir / "readiness-10k.json").write_text(serialized, encoding="utf-8")
        if receipt_copy is not None:
            receipt_copy.parent.mkdir(parents=True, exist_ok=True)
            receipt_copy.write_text(serialized, encoding="utf-8")

    scope = payload.get("scope_policy", "unscoped")
    config = sdk.EngineConfig(
        scope_policy=(
            sdk.ScopePolicy.unscoped()
            if scope == "unscoped"
            else sdk.ScopePolicy.single(scope["scoped"])
        )
    )
    engine: sdk.Engine | None = None
    try:
        opened = sdk.Engine.open(str(db_path), config=config, use_default_embedder=True)
        engine = opened
        report = opened.open_report()
        receipt["open_report"] = dataclasses.asdict(report)
        emb_dev = report.embedder_device_resolution
        assert emb_dev is not None and emb_dev.effective_device.kind == "cpu"

        specs: list[sdk.ProjectionSpec] = []
        vector_projection_names: set[str] = set()
        for spec in payload["projections"]:
            roles = set(spec["roles"])
            is_vec = "vector" in roles
            if is_vec:
                vector_projection_names.add(str(spec["name"]))
            specs.append(
                sdk.ProjectionSpec(
                    name=spec["name"],
                    roles=frozenset("searchable" if r == "vector" else r for r in roles),
                    fts="searchable" in roles,
                    vector=is_vec,
                    entity_class=spec["entity_class"],
                )
            )
        opened.configure_projections(specs)
        receipt["vector_declared_projections"] = sorted(vector_projection_names)

        rows: list[dict[str, Any]] = []
        for row in payload["corpus"]:
            item: dict[str, Any] = {
                "kind": row.get("kind", "doc"),
                "body": row["body"],
                "logical_id": row["id"],
                "source_id": row.get("source_id", f"sdk:{row['id']}"),
            }
            for key in ("properties", "valid_from", "valid_until"):
                if key in row:
                    item[key] = row[key]
            if payload.get("provenance_mode") or row.get("provenance"):
                item["provenance"] = _build_node_provenance(row)
            rows.append(item)

        receipt["status"] = "writing"
        _save()

        start = time.perf_counter()
        written = opened.write(rows)
        receipt["write_ack_seconds"] = time.perf_counter() - start
        receipt["committed_rows"] = len(written.row_cursors)

        remaining = deadline_seconds - (time.perf_counter() - start)
        receipt["drain_budget_seconds"] = remaining
        try:
            if remaining <= 0:
                raise TimeoutError("first-write readiness deadline exhausted")
            opened.drain(timeout_s=remaining)
        except Exception as error:
            receipt["drain_error_type"] = type(error).__name__
            receipt["drain_error_message"] = str(error)

        elapsed = time.perf_counter() - start
        receipt["first_write_to_observed_readiness_seconds"] = elapsed

        generation = sdk.read.projection_generation_status(opened)
        status = sdk.read.projection_status(opened)
        gen_dict = dataclasses.asdict(generation)
        status_dict = dataclasses.asdict(status)
        receipt["projection_generation"] = gen_dict
        receipt["projection_runtime"] = status_dict

        view = sdk.ReadView(valid_as_of=1700000000)
        observed = 0
        for offset in range(0, 10000, 250):
            batch_ids = [r["id"] for r in payload["corpus"][offset : offset + 250]]
            observed += sum(r is not None for r in sdk.read.get_many(opened, batch_ids, view=view))
        receipt["canonical_rows_observed_after_timing"] = observed

        with sqlite3.connect("file:" + str(db_path) + "?mode=ro", uri=True) as conn:
            vec_count = int(
                conn.execute(
                    "SELECT COUNT(DISTINCT write_cursor) FROM _fathomdb_vector_rows WHERE kind='doc'"
                ).fetchone()[0]
            )
        receipt["distinct_vector_write_cursors_observed"] = vec_count

        verdict = evaluate_60c_readiness_predicate(
            generation_readiness=str(generation.readiness),
            pending_count=str(generation.pending_count),
            failed_count=str(generation.failed_count),
            runtime_embedder_available=bool(status.runtime_embedder_available),
            projections=status_dict["projections"],
            vector_projection_names=vector_projection_names,
            elapsed_seconds=elapsed,
            deadline_seconds=deadline_seconds,
            corpus_count=10000,
            canonical_rows_observed=observed,
            distinct_vector_write_cursors_observed=vec_count,
        )
        receipt["predicate"] = verdict
        receipt["dense_ready"] = verdict["dense_ready"]
        receipt["useful_items_per_second"] = verdict["useful_items_per_second"]
        receipt["disposition"] = "PASS" if verdict["passed"] else "UNMET"
        receipt["status"] = (
            "ready_within_deadline"
            if verdict["passed"]
            else "deadline_or_readiness_checkpoint_not_met"
        )
        _save()
    except Exception as error:
        receipt["status"] = "blocked"
        receipt["disposition"] = "UNMET"
        receipt["error_type"] = type(error).__name__
        raise
    finally:
        receipt["load_end"] = Path("/proc/loadavg").read_text(encoding="utf-8").strip()
        if engine is not None:
            engine.close()
        _save()

    return receipt


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entrypoint for 60C single-attempt readiness checkpoint."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db-dir", type=Path, default=DEFAULT_DB_DIR)
    parser.add_argument("--receipt-copy", type=Path, default=DEFAULT_RECEIPT_COPY)
    parser.add_argument("--deadline-seconds", type=float, default=300.0)
    args = parser.parse_args(argv)

    repo_root = Path(__file__).resolve().parents[3]
    receipt_copy = (
        args.receipt_copy
        if args.receipt_copy.is_absolute()
        else (repo_root / args.receipt_copy)
    )
    res = run_readiness_once(
        db_dir=args.db_dir,
        receipt_copy=receipt_copy,
        repo_root=repo_root,
        deadline_seconds=args.deadline_seconds,
    )
    print(
        json.dumps(
            {
                "checkpoint": "60C",
                "disposition": res["disposition"],
                "dense_ready": res["dense_ready"],
                "elapsed_s": res["first_write_to_observed_readiness_seconds"],
                "useful_items_per_second": res["useful_items_per_second"],
                "distinct_vector_write_cursors_observed": res[
                    "distinct_vector_write_cursors_observed"
                ],
                "pending_count": res["projection_generation"]["pending_count"],
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
