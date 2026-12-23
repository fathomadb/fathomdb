"""Mechanical $25.00 USD hard-cap campaign wrapper for Slice 20 Wave 20C replacement benchmarks.

Enforces ``CAMPAIGN_HARD_CAP_USD = 25.00`` (seq-456 / G1-PAID-BENCHMARK-SPEND) via a single
cross-OS locked ``CheckpointStore`` spend ledger (``campaign.spend.ndjson``) backed by
``SharedBudgetAuthority``. Reconciles every per-cell ``checkpoints.spend.ndjson`` by ``op_id``
before dispatching each cell, clamps ``effective_cap_usd = min(step_cap_usd, remaining_usd)``,
enforces zero-spend in ``--phase free``, and runs a pre-step worst-case feasibility check
before dispatching cold ``hipporag2-v3``.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import subprocess
import sys
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from experiments.adapters import _common

CAMPAIGN_HARD_CAP_USD: float = 25.00
DEFAULT_CAMPAIGN_ROOT = Path("/mnt/data/fathomdb/runs/0.8.39-s20")
DEFAULT_TRACK23_PYTHON = Path("/mnt/data/fathomdb-track23-venv/bin/python")
DEFAULT_HIPPORAG_PYTHON = Path("/mnt/data/fathomdb-hipporag-venv/bin/python")
VALID_PHASES = frozenset({"free", "paid-track12", "paid-hipporag2", "all"})


def validate_campaign_cap(max_total_usd: float) -> float:
    """Validate that a requested campaign cap is finite and strictly within ``[0.0, 25.00]``."""
    val = float(max_total_usd)
    if not math.isfinite(val) or val < 0.0 or val > CAMPAIGN_HARD_CAP_USD:
        raise ValueError(
            f"campaign budget cap {val:.4f} violates immutable $25.00 USD hard ceiling "
            f"(allowed: [0.00, {CAMPAIGN_HARD_CAP_USD:.2f}])"
        )
    return val


def estimate_hipporag2_worst_case_usd(
    *,
    num_docs: int,
    num_queries: int,
    avg_doc_bytes: int = 1200,
    max_output_tokens_per_doc: int = 1024,
    model: str = "gemini-4-hydrogen",
) -> float:
    """Return a conservative upper-bound USD estimate for cold HippoRAG2 indexing + retrieval."""
    # Each document triggers OpenIE extraction (prompt + bounded output) plus query-side NER/LLM calls.
    per_doc_prompt_tok = max(1, int(avg_doc_bytes) + 256)
    index_usd = max(0, int(num_docs)) * _common._compute_cost_usd(
        per_doc_prompt_tok, max(1, int(max_output_tokens_per_doc)), model=model
    )
    query_usd = max(0, int(num_queries)) * _common._compute_cost_usd(
        512, 256, model=model
    )
    return float(index_usd + query_usd)


def _read_ndjson(path: Path) -> list[tuple[int, dict[str, Any]]]:
    if not path.is_file():
        return []
    out: list[tuple[int, dict[str, Any]]] = []
    for line_no, raw_line in enumerate(
        path.read_text(encoding="utf-8").splitlines(), start=1
    ):
        line = raw_line.strip()
        if not line:
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError as exc:
            raise _common.UnboundedSpendingError(
                f"corrupt_spend_ledger: torn or invalid JSON on line {line_no} of {path}"
            ) from exc
        if not isinstance(obj, dict):
            raise _common.UnboundedSpendingError(
                f"corrupt_spend_ledger: non-object JSON entry on line {line_no} of {path}"
            )
        _common._validate_spend_entry_numbers(obj, f"{path}:{line_no}")
        out.append((line_no, obj))
    return out


def _accumulate_totals(
    target: dict[str, float | int] | None,
    addition: Mapping[str, float | int],
) -> dict[str, float | int]:
    if target is None:
        return {
            "calls": int(addition["calls"]),
            "cost_usd": float(addition["cost_usd"]),
            "prompt_tokens": int(addition["prompt_tokens"]),
            "completion_tokens": int(addition["completion_tokens"]),
            "thoughts_tokens": int(addition["thoughts_tokens"]),
            "total_tokens": int(addition["total_tokens"]),
            "dangling_reservations": int(addition["dangling_reservations"]),
            "reserved_usd": float(addition["reserved_usd"]),
        }
    return {
        "calls": int(target["calls"]) + int(addition["calls"]),
        "cost_usd": float(target["cost_usd"]) + float(addition["cost_usd"]),
        "prompt_tokens": int(target["prompt_tokens"]) + int(addition["prompt_tokens"]),
        "completion_tokens": int(target["completion_tokens"]) + int(addition["completion_tokens"]),
        "thoughts_tokens": int(target["thoughts_tokens"]) + int(addition["thoughts_tokens"]),
        "total_tokens": int(target["total_tokens"]) + int(addition["total_tokens"]),
        "dangling_reservations": int(target["dangling_reservations"])
        + int(addition["dangling_reservations"]),
        "reserved_usd": float(target["reserved_usd"]) + float(addition["reserved_usd"]),
    }


def reconcile_cell_ledgers(
    campaign_root: Path,
    campaign_store: _common.CheckpointStore,
) -> dict[str, dict[str, float | int]]:
    """Reconcile every cell ``*.spend.ndjson`` under ``campaign_root`` into ``campaign_store``.

    Sums across all spend ledgers belonging to each ``cell_id``, scopes ``op_id`` deduplication
    by ``(cell_id, op_id, state)``, and preserves legitimate repeated legacy entries (without
    ``op_id``) keyed by ``(spend_file_relpath, line_index)``.
    """
    campaign_root = Path(campaign_root)
    per_cell_totals: dict[str, dict[str, float | int]] = {}
    with _common._acquire_ledger_lock(campaign_store.spend_lock_path):
        existing = campaign_store._read_spend_entries_unlocked()
        seen_op_states: set[tuple[str | None, str, str]] = set()
        seen_legacy: set[tuple[str, int]] = set()
        for idx, entry in enumerate(existing, start=1):
            oid = entry.get("op_id")
            if isinstance(oid, str) and oid:
                raw_cell = entry.get("cell_id")
                ckey = str(raw_cell) if isinstance(raw_cell, str) and raw_cell else None
                seen_op_states.add((ckey, oid, str(entry.get("state") or "reconciled")))
            else:
                src_file = entry.get("_source_file")
                src_line = entry.get("_source_line")
                if isinstance(src_file, str) and isinstance(src_line, int) and not isinstance(src_line, bool):
                    seen_legacy.add((src_file, src_line))
                else:
                    seen_legacy.add(("__campaign__", idx))

        for spend_file in sorted(campaign_root.rglob("*.spend.ndjson")):
            if spend_file.resolve() == campaign_store.spend_ledger_path.resolve():
                continue
            rel = spend_file.relative_to(campaign_root)
            rel_str = rel.as_posix()
            cell_id = rel.parts[0] if len(rel.parts) >= 2 else spend_file.stem
            indexed_entries = _read_ndjson(spend_file)
            file_totals = campaign_store._reduce_spend_entries(
                [e for _, e in indexed_entries]
            )
            per_cell_totals[cell_id] = _accumulate_totals(
                per_cell_totals.get(cell_id), file_totals
            )
            for line_no, entry in indexed_entries:
                tagged = dict(entry)
                tagged["cell_id"] = cell_id
                oid = tagged.get("op_id")
                state = str(tagged.get("state") or "reconciled")
                if isinstance(oid, str) and oid:
                    key = (cell_id, oid, state)
                    if key in seen_op_states:
                        continue
                    seen_op_states.add(key)
                    campaign_store._append_spend_unlocked(tagged)
                else:
                    legacy_key = (rel_str, line_no)
                    if legacy_key in seen_legacy:
                        continue
                    seen_legacy.add(legacy_key)
                    tagged["_source_file"] = rel_str
                    tagged["_source_line"] = line_no
                    campaign_store._append_spend_unlocked(tagged)

        campaign_store._spend_entries = campaign_store._read_spend_entries_unlocked()
    return per_cell_totals


def resolve_cell_interpreter(
    cell: Mapping[str, Any],
    *,
    fathomdb_python: Path,
    kuzu_python: Path,
    track23_python: Path,
) -> Path:
    """Resolve the explicit Python interpreter bound to a campaign cell."""
    kind = str(cell.get("interpreter") or "fathomdb")
    if kind == "kuzu":
        return kuzu_python
    if kind == "track23":
        return track23_python
    return fathomdb_python


def _default_subprocess_executor(
    cell: dict[str, Any],
    effective_cap_usd: float,
    cell_dir: Path,
    *,
    fathomdb_python: Path,
    kuzu_python: Path,
    track23_python: Path,
    hipporag_python: Path,
) -> dict[str, Any]:
    """Execute one competitive_runner plan subprocess with mechanically clamped budget context."""
    plan_path = cell.get("plan_path")
    if not plan_path:
        raise ValueError(f"campaign cell {cell['cell_id']!r} requires plan_path")
    py_bin = resolve_cell_interpreter(
        cell,
        fathomdb_python=fathomdb_python,
        kuzu_python=kuzu_python,
        track23_python=track23_python,
    )
    if not py_bin.is_file():
        return {
            "status": "blocked",
            "reason": "missing_interpreter",
            "disposition": "BLOCKED_EXTERNAL_DEPENDENCY",
            "detail": f"interpreter not found: {py_bin}",
        }
    cell_dir.mkdir(parents=True, exist_ok=True)
    out_dir = cell_dir / "run"
    ckpt_dir = cell_dir / "checkpoints"
    is_dry_run = bool(cell.get("dry_run", True)) or str(cell.get("phase") or "") == "free"
    env = os.environ.copy()
    repo_root = Path(__file__).resolve().parents[1]
    existing_py_path = env.get("PYTHONPATH", "")
    if str(repo_root) not in existing_py_path.split(os.pathsep):
        env["PYTHONPATH"] = (
            f"{repo_root}{os.pathsep}{existing_py_path}" if existing_py_path else str(repo_root)
        )
    env["FATHOMDB_HIPPORAG_PYTHON"] = str(hipporag_python)
    env["FATHOMDB_CAMPAIGN_CAP_USD"] = f"{float(effective_cap_usd):.12g}"
    if is_dry_run:
        env["FATHOMDB_FORCE_DRY_RUN"] = "1"
    else:
        env.pop("FATHOMDB_FORCE_DRY_RUN", None)
    cmd = [
        str(py_bin),
        "-m",
        "experiments.competitive_runner",
        "run",
        str(plan_path),
        "--output-root",
        str(out_dir),
        "--checkpoint-root",
        str(ckpt_dir),
    ]
    if cell.get("receipts_root"):
        cmd.extend(["--receipts-root", str(cell["receipts_root"])])
    timeout_s = float(cell.get("timeout_s", 1800.0))
    try:
        proc = subprocess.run(
            cmd,
            cwd=repo_root,
            env=env,
            text=True,
            capture_output=True,
            timeout=timeout_s,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {
            "status": "blocked",
            "returncode": 124,
            "reason": "adapter_timed_out",
            "stderr_tail": "",
        }
    return {
        "status": "complete" if proc.returncode == 0 else "blocked",
        "returncode": proc.returncode,
        "reason": None if proc.returncode == 0 else "adapter_failed",
        "stderr_tail": proc.stderr[-500:] if proc.stderr else "",
    }


def _write_campaign_ledger(
    campaign_root: Path,
    payload: dict[str, Any],
) -> Path:
    ledger_path = campaign_root / "campaign-ledger.json"
    ledger_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = campaign_root / f".campaign-ledger.json.tmp.{os.getpid()}"
    with tmp_path.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(json.dumps(payload, indent=2, sort_keys=True, allow_nan=False) + "\n")
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(tmp_path, ledger_path)
    return ledger_path


def run_campaign(
    *,
    phase: str,
    campaign_root: str | Path = DEFAULT_CAMPAIGN_ROOT,
    max_total_usd: float = CAMPAIGN_HARD_CAP_USD,
    cells: Sequence[Mapping[str, Any]] = (),
    cell_executor: Callable[[dict[str, Any], float, Path], dict[str, Any]] | None = None,
    fathomdb_python: Path | None = None,
    kuzu_python: Path | None = None,
    track23_python: Path | None = None,
    hipporag_python: Path | None = None,
) -> dict[str, Any]:
    """Run campaign cells under the immutable ``$25.00 USD`` hard cap backed by ``SharedBudgetAuthority``."""
    if phase not in VALID_PHASES:
        raise ValueError(f"unsupported campaign phase: {phase!r} (valid: {sorted(VALID_PHASES)})")
    hard_cap = validate_campaign_cap(max_total_usd)
    root = Path(campaign_root)
    root.mkdir(parents=True, exist_ok=True)

    campaign_store = _common.CheckpointStore(root, filename="campaign.jsonl")
    authority = _common.SharedBudgetAuthority(
        cap_usd=hard_cap,
        model="gemini-hydrogen",
        dry_run=(phase == "free"),
        checkpoint_store=campaign_store,
    )

    py_fathom = fathomdb_python or Path(sys.executable)
    py_track23 = track23_python or DEFAULT_TRACK23_PYTHON
    py_kuzu = kuzu_python or py_track23
    py_hippo = hipporag_python or DEFAULT_HIPPORAG_PYTHON

    selected = [
        dict(c) for c in cells if phase == "all" or str(c.get("phase") or "") == phase
    ]
    for cell in selected:
        step_cap = float(cell.get("step_cap_usd", 0.0))
        validate_campaign_cap(step_cap)
        cell_is_free = phase == "free" or str(cell.get("phase") or "") == "free"
        if cell_is_free and (step_cap > 0.0 or not bool(cell.get("dry_run", True))):
            raise ValueError(
                f"dry_run_budget_violation: free-phase cell {cell.get('cell_id')!r} "
                "must have dry_run=True and step_cap_usd=0.0"
            )
        est_bound = cell.get("estimated_worst_case_usd")
        if est_bound is not None:
            if isinstance(est_bound, bool) or not isinstance(est_bound, (int, float)):
                raise ValueError(
                    f"invalid estimated_worst_case_usd for {cell.get('cell_id')!r}: {est_bound!r}"
                )
            est_val_check = float(est_bound)
            if not math.isfinite(est_val_check) or est_val_check < 0.0:
                raise ValueError(
                    f"invalid estimated_worst_case_usd for {cell.get('cell_id')!r}: {est_bound!r}"
                )

    cell_reports: list[dict[str, Any]] = []
    per_cell_totals = reconcile_cell_ledgers(root, campaign_store)
    authority.sync_from_store()

    try:
        for cell in selected:
            cell_id = str(cell["cell_id"])
            cell_is_free = phase == "free" or str(cell.get("phase") or "") == "free"
            step_cap = 0.0 if cell_is_free else float(cell.get("step_cap_usd", 0.0))
            is_dry_run = True if cell_is_free else bool(cell.get("dry_run", False))
            per_cell_totals = reconcile_cell_ledgers(root, campaign_store)
            authority.sync_from_store()
            spent_now = float(campaign_store.spend_totals()["cost_usd"])
            if spent_now > hard_cap:
                raise _common.BudgetExceededError(
                    f"campaign spend {spent_now:.6f} already exceeds hard cap {hard_cap:.2f}"
                )
            remaining = max(0.0, hard_cap - spent_now)

            if is_dry_run:
                effective_cap = 0.0
            else:
                effective_cap = min(step_cap, remaining)
                if effective_cap <= 0.0:
                    cell_reports.append(
                        {
                            "cell_id": cell_id,
                            "status": "blocked",
                            "reason": "budget_exhausted",
                            "disposition": "PENDING_AUTHORIZED_BENCHMARK_EXECUTION",
                            "effective_cap_usd": 0.0,
                            "spent_before_usd": spent_now,
                            "remaining_before_usd": remaining,
                        }
                    )
                    continue

            # Pre-step worst-case feasibility check (mandatory for cold HippoRAG2 Step 6)
            est_bound = cell.get("estimated_worst_case_usd")
            if est_bound is not None and not is_dry_run:
                est_val = float(est_bound)
                if est_val > effective_cap:
                    cell_reports.append(
                        {
                            "cell_id": cell_id,
                            "status": "blocked",
                            "reason": "worst_case_bound_exceeds_remaining_cap",
                            "disposition": "PENDING_AUTHORIZED_BENCHMARK_EXECUTION",
                            "estimated_worst_case_usd": est_val,
                            "effective_cap_usd": effective_cap,
                            "spent_before_usd": spent_now,
                            "remaining_before_usd": remaining,
                        }
                    )
                    continue

            cell_dir = root / cell_id
            dispatch_cell = dict(cell)
            dispatch_cell["dry_run"] = is_dry_run
            if cell_executor is not None:
                outcome = cell_executor(dispatch_cell, effective_cap, cell_dir)
            else:
                outcome = _default_subprocess_executor(
                    dispatch_cell,
                    effective_cap,
                    cell_dir,
                    fathomdb_python=py_fathom,
                    kuzu_python=py_kuzu,
                    track23_python=py_track23,
                    hipporag_python=py_hippo,
                )

            per_cell_totals = reconcile_cell_ledgers(root, campaign_store)
            authority.sync_from_store()
            cell_spend = float(per_cell_totals.get(cell_id, {}).get("cost_usd", 0.0))
            if is_dry_run and cell_spend > 0.0:
                raise ValueError(
                    f"dry_run_budget_violation: free-phase cell {cell_id!r} incurred ${cell_spend:.6f}"
                )
            spent_after = float(campaign_store.spend_totals()["cost_usd"])
            cell_reports.append(
                {
                    "cell_id": cell_id,
                    "status": str(outcome.get("status", "complete")),
                    "reason": outcome.get("reason"),
                    "disposition": outcome.get("disposition"),
                    "effective_cap_usd": effective_cap,
                    "cell_spent_usd": cell_spend,
                    "cumulative_spent_usd": spent_after,
                }
            )
            if spent_after > hard_cap:
                raise _common.BudgetExceededError(
                    f"campaign spend {spent_after:.6f} exceeds hard cap {hard_cap:.2f} after cell {cell_id!r}"
                )
    finally:
        per_cell_totals = reconcile_cell_ledgers(root, campaign_store)
        authority.sync_from_store()
        final_totals = campaign_store.spend_totals()
        cumulative_spent = float(final_totals["cost_usd"])
        ledger_payload: dict[str, Any] = {
            "schema_version": "s20.campaign-ledger.v1",
            "timestamp_utc": datetime.now(UTC).isoformat(),
            "phase": phase,
            "campaign_hard_cap_usd": CAMPAIGN_HARD_CAP_USD,
            "max_total_usd": hard_cap,
            "cumulative_spent_usd": cumulative_spent,
            "remaining_usd": max(0.0, hard_cap - cumulative_spent),
            "dangling_reservations": int(final_totals.get("dangling_reservations", 0)),
            "spend_ledger_path": str(campaign_store.spend_ledger_path),
            "per_cell_totals": per_cell_totals,
            "cells": cell_reports,
        }
        _write_campaign_ledger(root, ledger_payload)

    if cumulative_spent > hard_cap:
        raise _common.BudgetExceededError(
            f"campaign spend {cumulative_spent:.6f} exceeds hard cap {hard_cap:.2f}"
        )
    return ledger_payload


def _build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Mechanical $25.00 USD hard-cap campaign runner for Slice 20 replacement benchmarks."
    )
    parser.add_argument(
        "--phase",
        required=True,
        choices=sorted(VALID_PHASES),
        help="Campaign phase to execute.",
    )
    parser.add_argument(
        "--campaign-root",
        type=Path,
        default=DEFAULT_CAMPAIGN_ROOT,
        help="External durable artifact and campaign-ledger root.",
    )
    parser.add_argument(
        "--max-total-usd",
        type=float,
        default=CAMPAIGN_HARD_CAP_USD,
        help="Hard campaign spend cap in USD (must be <= 25.00).",
    )
    parser.add_argument(
        "--manifest",
        type=Path,
        default=None,
        help="Optional JSON file listing campaign cell descriptors.",
    )
    parser.add_argument("--fathomdb-python", type=Path, default=Path(sys.executable))
    parser.add_argument("--kuzu-python", type=Path, default=DEFAULT_TRACK23_PYTHON)
    parser.add_argument("--track23-python", type=Path, default=DEFAULT_TRACK23_PYTHON)
    parser.add_argument("--hipporag-python", type=Path, default=DEFAULT_HIPPORAG_PYTHON)
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = _build_arg_parser()
    args = parser.parse_args(argv)
    validate_campaign_cap(args.max_total_usd)
    cells: list[dict[str, Any]] = []
    if args.manifest is not None:
        raw = json.loads(args.manifest.read_text(encoding="utf-8"))
        if not isinstance(raw, list):
            raise ValueError("campaign manifest must be a JSON array of cell objects")
        cells = raw
    ledger = run_campaign(
        phase=args.phase,
        campaign_root=args.campaign_root,
        max_total_usd=args.max_total_usd,
        cells=cells,
        fathomdb_python=args.fathomdb_python,
        kuzu_python=args.kuzu_python,
        track23_python=args.track23_python,
        hipporag_python=args.hipporag_python,
    )
    print(json.dumps(ledger, indent=2, sort_keys=True, allow_nan=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
