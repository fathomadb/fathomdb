"""Shared adapter substrate for Slice 20 competitive benchmarks."""

from __future__ import annotations

import contextlib
import copy
import dataclasses
import hashlib
import json
import math
import os
import re
import resource
import sys
import types
import uuid
from collections.abc import Callable, Iterator, Mapping, Sequence
from pathlib import Path
from typing import Any

from experiments import _lib, competitive_runner

try:
    import fcntl as _FCNTL
except ImportError:  # pragma: no cover - non-POSIX
    _FCNTL = None  # type: ignore[assignment]

try:
    import msvcrt as _MSVCRT  # type: ignore[import-not-found]
except ImportError:
    _MSVCRT = None


@contextlib.contextmanager
def _acquire_ledger_lock(lock_path: Path) -> Iterator[None]:
    """Acquire an exclusive cross-OS advisory lock (POSIX ``flock`` or Windows ``msvcrt``).

    Fails closed with ``RuntimeError`` on unsupported platforms rather than permitting
    unlocked concurrent spend-ledger mutations.
    """
    lock_path = Path(lock_path)
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with lock_path.open("a+b") as handle:
        fd = handle.fileno()
        if _FCNTL is not None:
            _FCNTL.flock(fd, _FCNTL.LOCK_EX)
            try:
                yield
            finally:
                _FCNTL.flock(fd, _FCNTL.LOCK_UN)
        elif _MSVCRT is not None:
            handle.seek(0, os.SEEK_END)
            if handle.tell() == 0:
                handle.write(b"\0")
                handle.flush()
            handle.seek(0)
            _MSVCRT.locking(fd, _MSVCRT.LK_LOCK, 1)
            try:
                yield
            finally:
                handle.seek(0)
                _MSVCRT.locking(fd, _MSVCRT.LK_UNLCK, 1)
        else:
            raise RuntimeError("unsupported OS for spend ledger locking")


def peak_rss_mib() -> float:
    """Return process peak resident set size in MiB across Linux, macOS, and Windows."""
    if sys.platform == "win32":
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
        handle = kernel32.GetCurrentProcess()
        if psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            return counters.PeakWorkingSetSize / (1024.0 * 1024.0)
        raise OSError("GetProcessMemoryInfo failed")

    if sys.platform == "darwin":
        return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / (1024.0 * 1024.0)

    status_path = Path("/proc/self/status")
    if status_path.is_file():
        for line in status_path.read_text(encoding="utf-8").splitlines():
            if line.startswith("VmHWM:"):
                parts = line.split()
                if len(parts) >= 2:
                    return int(parts[1]) / 1024.0
    return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024.0


def build_checkpoint_identity(
    *,
    adapter: str,
    definition: Mapping[str, Any],
    inputs: Mapping[str, Path],
    model: str,
    dry_run: bool,
    dataset: str | None = None,
) -> dict[str, Any]:
    """Build a canonical run-identity fingerprint for ``CheckpointStore``."""
    input_hashes: dict[str, str] = {}
    for key in sorted(inputs):
        path = Path(inputs[key])
        if path.is_file():
            input_hashes[str(key)] = hashlib.sha256(path.read_bytes()).hexdigest()
    input_sha256 = hashlib.sha256(
        json.dumps(input_hashes, sort_keys=True, separators=(",", ":")).encode("utf-8")
    ).hexdigest()
    workload = definition.get("workload")
    workload_name = workload.get("name") if isinstance(workload, Mapping) else None
    return {
        "adapter": str(adapter),
        "dataset": str(dataset or workload_name or definition.get("case_id") or ""),
        "input_sha256": input_sha256,
        "config_sha256": _lib.config_sha256(dict(definition)),
        "model": str(model),
        "dry_run": bool(dry_run),
    }


def _normalize_identity(identity: Mapping[str, Any]) -> dict[str, Any]:
    canonical = json.loads(json.dumps(dict(identity), sort_keys=True, allow_nan=False))
    if not isinstance(canonical, dict):
        raise ValueError("checkpoint identity must be a mapping")
    return canonical


_SPEND_STATE_PRECEDENCE: dict[str, int] = {
    "reserved": 1,
    "aborted_not_sent": 2,
    "reconciled": 3,
}


def _validate_spend_entry_numbers(entry: Mapping[str, Any], source: str) -> None:
    """Validate finite non-negative spend fields on read so corrupt ledgers fail closed."""
    for field in ("cost_usd", "reserved_usd"):
        if field in entry and entry[field] is not None:
            raw = entry[field]
            if isinstance(raw, bool) or not isinstance(raw, (int, float)):
                raise UnboundedSpendingError(
                    f"corrupt_spend_ledger: non-numeric {field}={raw!r} in {source}"
                )
            val = float(raw)
            if not math.isfinite(val) or val < 0.0:
                raise UnboundedSpendingError(
                    f"corrupt_spend_ledger: invalid {field}={raw!r} in {source}"
                )


def _should_replace_spend_entry(
    existing: Mapping[str, Any], candidate: Mapping[str, Any]
) -> bool:
    """Enforce monotonic op_id state precedence; ``reconciled`` is strictly terminal."""
    cur_state = str(existing.get("state") or "reconciled")
    new_state = str(candidate.get("state") or "reconciled")
    if cur_state == "reconciled" and new_state != "reconciled":
        return False
    cur_rank = _SPEND_STATE_PRECEDENCE.get(cur_state, 3)
    new_rank = _SPEND_STATE_PRECEDENCE.get(new_state, 3)
    return new_rank >= cur_rank


def _reduce_spend_entries_list(
    entries: Sequence[Mapping[str, Any]],
    *,
    stages: set[str] | None = None,
) -> dict[str, float | int]:
    """Reduce spend entries keyed by ``(cell_id, op_id)`` with monotonic state precedence."""
    by_op: dict[tuple[str | None, str], Mapping[str, Any]] = {}
    legacy: list[Mapping[str, Any]] = []
    for entry in entries:
        op_id = entry.get("op_id")
        if isinstance(op_id, str) and op_id:
            raw_cell = entry.get("cell_id")
            cell_key = str(raw_cell) if isinstance(raw_cell, str) and raw_cell else None
            op_key = (cell_key, op_id)
            prev = by_op.get(op_key)
            if prev is None or _should_replace_spend_entry(prev, entry):
                by_op[op_key] = entry
        else:
            legacy.append(entry)
    effective: list[Mapping[str, Any]] = list(legacy) + list(by_op.values())
    if stages is not None:
        effective = [e for e in effective if str(e.get("stage", "")) in stages]
    calls = 0
    cost_usd = 0.0
    prompt_tokens = 0
    completion_tokens = 0
    thoughts_tokens = 0
    total_tokens = 0
    dangling_reservations = 0
    reserved_usd = 0.0
    for e in effective:
        state = str(e.get("state") or "reconciled")
        if state == "aborted_not_sent":
            continue
        calls += 1
        raw_cost = e.get("cost_usd")
        if raw_cost is None:
            raw_cost = e.get("reserved_usd", 0.0)
        entry_cost = float(raw_cost or 0.0)
        cost_usd += entry_cost
        p_tok = max(0, int(e.get("prompt_tokens", e.get("max_prompt_tokens", 0)) or 0))
        c_tok = max(0, int(e.get("completion_tokens", e.get("max_output_tokens", 0)) or 0))
        t_tok = max(0, int(e.get("thoughts_tokens", 0) or 0))
        tot_raw = e.get("total_tokens")
        tot_tok = max(0, int(tot_raw)) if tot_raw is not None else (p_tok + c_tok + t_tok)
        prompt_tokens += p_tok
        completion_tokens += c_tok
        thoughts_tokens += t_tok
        total_tokens += tot_tok
        if state == "reserved":
            dangling_reservations += 1
            reserved_usd += entry_cost
    return {
        "calls": calls,
        "cost_usd": cost_usd,
        "prompt_tokens": prompt_tokens,
        "completion_tokens": completion_tokens,
        "thoughts_tokens": thoughts_tokens,
        "total_tokens": total_tokens,
        "dangling_reservations": dangling_reservations,
        "reserved_usd": reserved_usd,
    }


def _validate_positive_bound(val: Any, name: str) -> int:
    if isinstance(val, bool) or not isinstance(val, int) or val < 1:
        raise UnboundedSpendingError(
            f"unbounded_provider_spend: invalid {name}={val!r} (must be positive int)"
        )
    return val


def _validate_single_candidate(val: Any, name: str) -> None:
    if val is None:
        return
    if isinstance(val, bool) or not isinstance(val, int) or val != 1:
        raise UnboundedSpendingError(
            f"unbounded_provider_spend: {name}={val!r} is forbidden (must be 1)"
        )


def clamp_genai_generate_config(
    kwargs: Mapping[str, Any],
    max_output_tokens: int,
) -> tuple[dict[str, Any], int]:
    """Clamp Gemini ``generate_content`` output tokens across dict or Pydantic config objects.

    Fails closed with ``UnboundedSpendingError`` on opaque/unmodifiable configs, invalid token
    bounds, or multi-candidate requests (``candidate_count != 1`` / ``n != 1``).
    """
    cap_out = _validate_positive_bound(max_output_tokens, "max_output_tokens")
    updated = dict(kwargs)
    _validate_single_candidate(updated.get("n"), "n")
    _validate_single_candidate(updated.get("candidate_count"), "candidate_count")
    cfg = updated.get("config")
    if cfg is None:
        updated["config"] = {"max_output_tokens": cap_out}
        return updated, cap_out
    if isinstance(cfg, Mapping):
        cfg_copy = dict(cfg)
        _validate_single_candidate(cfg_copy.get("candidate_count"), "candidate_count")
        _validate_single_candidate(cfg_copy.get("n"), "n")
        existing = cfg_copy.get("max_output_tokens")
        eff_out = min(_validate_positive_bound(existing, "max_output_tokens"), cap_out) if existing is not None else cap_out
        cfg_copy["max_output_tokens"] = eff_out
        updated["config"] = cfg_copy
        return updated, eff_out

    # Attribute / Pydantic config object (e.g. google.genai.types.GenerateContentConfig)
    has_model_copy = callable(getattr(cfg, "model_copy", None))
    is_inspectable = (
        has_model_copy
        or hasattr(cfg, "max_output_tokens")
        or dataclasses.is_dataclass(cfg)
    )
    if not is_inspectable:
        raise UnboundedSpendingError(
            f"unbounded_provider_spend: cannot inspect or clamp generate_content config "
            f"of type {type(cfg).__name__}"
        )
    _validate_single_candidate(getattr(cfg, "candidate_count", None), "candidate_count")
    _validate_single_candidate(getattr(cfg, "n", None), "n")
    existing = getattr(cfg, "max_output_tokens", None)
    eff_out = (
        min(_validate_positive_bound(existing, "max_output_tokens"), cap_out)
        if existing is not None
        else cap_out
    )
    try:
        if has_model_copy:
            new_cfg = cfg.model_copy(update={"max_output_tokens": eff_out})
        else:
            new_cfg = copy.copy(cfg)
            setattr(new_cfg, "max_output_tokens", eff_out)
    except Exception as exc:
        raise UnboundedSpendingError(
            f"unbounded_provider_spend: cannot clamp max_output_tokens on {type(cfg).__name__}: {exc}"
        ) from exc
    if getattr(new_cfg, "max_output_tokens", None) != eff_out:
        raise UnboundedSpendingError(
            f"unbounded_provider_spend: clamped max_output_tokens did not stick on {type(cfg).__name__}"
        )
    updated["config"] = new_cfg
    return updated, eff_out


def clamp_openai_chat_kwargs(
    kwargs: Mapping[str, Any],
    max_output_tokens: int,
) -> tuple[dict[str, Any], int]:
    """Clamp OpenAI-compatible ``chat.completions.create`` output tokens and forbid ``n != 1``."""
    cap_out = _validate_positive_bound(max_output_tokens, "max_output_tokens")
    updated = dict(kwargs)
    _validate_single_candidate(updated.get("n"), "n")
    has_mt = "max_tokens" in updated and updated["max_tokens"] is not None
    has_mct = "max_completion_tokens" in updated and updated["max_completion_tokens"] is not None
    eff_out = cap_out
    if has_mt:
        eff_out = min(eff_out, _validate_positive_bound(updated["max_tokens"], "max_tokens"))
    if has_mct:
        eff_out = min(
            eff_out,
            _validate_positive_bound(updated["max_completion_tokens"], "max_completion_tokens"),
        )
    if has_mt:
        updated["max_tokens"] = eff_out
    if has_mct:
        updated["max_completion_tokens"] = eff_out
    if not has_mt and not has_mct:
        updated["max_tokens"] = eff_out
    return updated, eff_out


class CheckpointStore:
    """Fsynced JSONL per-item progress store with run-identity binding and durable spend ledger."""

    def __init__(
        self,
        checkpoint_root: str | Path,
        filename: str = "checkpoints.jsonl",
        *,
        identity: Mapping[str, Any] | None = None,
    ) -> None:
        if checkpoint_root is None:
            raise ValueError("checkpoint_root must not be None")
        self.root = Path(checkpoint_root)
        self.root.mkdir(parents=True, exist_ok=True)
        self.path = self.root / filename
        stem = Path(filename).stem
        self.meta_path = self.root / f"{stem}.meta.json"
        self.spend_ledger_path = self.root / f"{stem}.spend.ndjson"
        self.spend_lock_path = self.root / f"{stem}.spend.lock"
        self._items: dict[str, dict[str, Any]] = {}
        self._spend_entries: list[dict[str, Any]] = []
        self.identity: dict[str, Any] | None = None
        self._load()
        if identity is not None:
            self._bind_identity(identity)

    def _read_spend_entries_unlocked(self) -> list[dict[str, Any]]:
        entries: list[dict[str, Any]] = []
        if self.spend_ledger_path.is_file():
            for line_no, raw_line in enumerate(
                self.spend_ledger_path.read_text(encoding="utf-8").splitlines(),
                start=1,
            ):
                line = raw_line.strip()
                if not line:
                    continue
                try:
                    entry = json.loads(line)
                except json.JSONDecodeError as exc:
                    raise UnboundedSpendingError(
                        f"corrupt_spend_ledger: torn or invalid JSON on line {line_no} "
                        f"of {self.spend_ledger_path}"
                    ) from exc
                if not isinstance(entry, dict):
                    raise UnboundedSpendingError(
                        f"corrupt_spend_ledger: non-object JSON entry on line {line_no} "
                        f"of {self.spend_ledger_path}"
                    )
                _validate_spend_entry_numbers(
                    entry, f"{self.spend_ledger_path}:{line_no}"
                )
                entries.append(entry)
        return entries

    def _load(self) -> None:
        if self.path.is_file():
            for raw_line in self.path.read_text(encoding="utf-8").splitlines():
                line = raw_line.strip()
                if not line:
                    continue
                try:
                    entry = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if isinstance(entry, dict) and isinstance(entry.get("item_id"), str):
                    self._items[entry["item_id"]] = entry
        self._spend_entries = self._read_spend_entries_unlocked()

    def reload_spend_ledger(self) -> list[dict[str, Any]]:
        """Reload ``checkpoints.spend.ndjson`` from disk under the cross-OS spend lock."""
        with _acquire_ledger_lock(self.spend_lock_path):
            self._spend_entries = self._read_spend_entries_unlocked()
            return list(self._spend_entries)

    def _bind_identity(self, identity: Mapping[str, Any]) -> None:
        normalized = _normalize_identity(identity)
        identity_sha256 = hashlib.sha256(
            json.dumps(normalized, sort_keys=True, separators=(",", ":")).encode("utf-8")
        ).hexdigest()
        if self.meta_path.is_file():
            try:
                stored_raw = json.loads(self.meta_path.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError) as exc:
                raise ValueError(
                    f"corrupt checkpoint identity metadata at {self.meta_path}"
                ) from exc
            stored_identity = (
                stored_raw.get("identity") if isinstance(stored_raw, dict) else None
            )
            if not isinstance(stored_identity, dict) or stored_identity != normalized:
                diffs: list[str] = []
                if isinstance(stored_identity, dict):
                    for key in sorted(set(stored_identity) | set(normalized)):
                        if stored_identity.get(key) != normalized.get(key):
                            diffs.append(
                                f"{key}={stored_identity.get(key)!r} != {normalized.get(key)!r}"
                            )
                detail = ", ".join(diffs) if diffs else "stored metadata invalid"
                raise ValueError(
                    f"checkpoint identity mismatch in {self.root}: {detail}"
                )
            self.identity = stored_identity
            return

        if (self._items or self._spend_entries) and normalized.get("dry_run") is False:
            raise ValueError(
                f"refusing to reuse unattributed checkpoint directory {self.root} for live run"
            )

        meta_payload = {
            "schema_version": "checkpoint.meta.v1",
            "identity": normalized,
            "identity_sha256": identity_sha256,
        }
        tmp_meta = self.root / f".{self.meta_path.name}.tmp.{os.getpid()}"
        with tmp_meta.open("w", encoding="utf-8") as handle:
            handle.write(json.dumps(meta_payload, indent=2, sort_keys=True, allow_nan=False) + "\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_meta, self.meta_path)
        self.identity = normalized

    def is_done(self, item_id: str) -> bool:
        """Return True if ``item_id`` has already been checkpointed."""
        return str(item_id) in self._items

    def __contains__(self, item_id: object) -> bool:
        return isinstance(item_id, str) and item_id in self._items

    def completed_ids(self) -> set[str]:
        """Return the set of completed item identifiers."""
        return set(self._items)

    def get(self, item_id: str) -> dict[str, Any] | None:
        """Return the stored checkpoint entry for ``item_id`` if present."""
        return self._items.get(str(item_id))

    def items(self) -> list[dict[str, Any]]:
        """Return all checkpoint entries in insertion/resume order."""
        return list(self._items.values())

    def _append_spend_unlocked(self, entry: dict[str, Any]) -> dict[str, Any]:
        with self.spend_ledger_path.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps(entry, allow_nan=False) + "\n")
            handle.flush()
            os.fsync(handle.fileno())
        self._spend_entries.append(entry)
        return entry

    def _reduce_spend_entries(
        self,
        entries: Sequence[Mapping[str, Any]],
        *,
        stages: set[str] | None = None,
    ) -> dict[str, float | int]:
        return _reduce_spend_entries_list(entries, stages=stages)

    def reserve_spend(
        self,
        *,
        op_id: str,
        stage: str,
        item_id: str | None,
        reserved_usd: float,
        max_prompt_tokens: int,
        max_output_tokens: int,
        model: str,
        cap_usd: float,
        dry_run: bool = False,
        initial_spent_usd: float = 0.0,
    ) -> dict[str, Any]:
        """Atomically verify remaining budget and fsync a Phase-1 pre-dispatch reservation."""
        res_cost = float(reserved_usd)
        if not math.isfinite(res_cost) or res_cost < 0.0:
            raise ValueError(f"invalid reserved_usd: {reserved_usd!r}")
        floor_usd = float(initial_spent_usd)
        if not math.isfinite(floor_usd) or floor_usd < 0.0:
            raise ValueError(f"invalid initial_spent_usd: {initial_spent_usd!r}")
        if dry_run and res_cost > 0.0:
            raise ValueError("dry_run_budget_violation: non-zero spend in dry_run mode")
        with _acquire_ledger_lock(self.spend_lock_path):
            self._spend_entries = self._read_spend_entries_unlocked()
            current = self._reduce_spend_entries(self._spend_entries)
            active_cost = max(float(current["cost_usd"]), floor_usd)
            if active_cost + res_cost > float(cap_usd):
                raise BudgetExceededError(
                    f"LLM spend {active_cost + res_cost:.6f} exceeds cap {float(cap_usd):.2f}"
                )
            entry: dict[str, Any] = {
                "op_id": str(op_id),
                "state": "reserved",
                "stage": str(stage),
                "item_id": str(item_id) if item_id is not None else None,
                "reserved_usd": res_cost,
                "cost_usd": res_cost,
                "max_prompt_tokens": int(max_prompt_tokens),
                "max_output_tokens": int(max_output_tokens),
                "prompt_tokens": int(max_prompt_tokens),
                "completion_tokens": int(max_output_tokens),
                "thoughts_tokens": 0,
                "total_tokens": int(max_prompt_tokens) + int(max_output_tokens),
                "model": str(model),
            }
            return self._append_spend_unlocked(entry)

    def reconcile_spend(
        self,
        *,
        op_id: str,
        stage: str,
        item_id: str | None,
        cost_usd: float,
        prompt_tokens: int,
        completion_tokens: int,
        thoughts_tokens: int = 0,
        total_tokens: int | None = None,
        model: str | None = None,
    ) -> dict[str, Any]:
        """Durably fsync a Phase-2 post-dispatch spend reconciliation for ``op_id``."""
        p_tok = max(0, int(prompt_tokens))
        c_tok = max(0, int(completion_tokens))
        t_tok = max(0, int(thoughts_tokens))
        computed_total = int(total_tokens) if total_tokens is not None else (p_tok + c_tok)
        entry: dict[str, Any] = {
            "op_id": str(op_id),
            "state": "reconciled",
            "stage": str(stage),
            "item_id": str(item_id) if item_id is not None else None,
            "cost_usd": float(cost_usd),
            "prompt_tokens": p_tok,
            "completion_tokens": c_tok,
            "thoughts_tokens": t_tok,
            "total_tokens": computed_total,
            "model": str(model) if model is not None else None,
        }
        with _acquire_ledger_lock(self.spend_lock_path):
            self._spend_entries = self._read_spend_entries_unlocked()
            return self._append_spend_unlocked(entry)

    def abort_spend(
        self,
        *,
        op_id: str,
        stage: str,
        item_id: str | None,
        model: str | None = None,
        reason: str = "aborted_not_sent",
    ) -> dict[str, Any]:
        """Release a Phase-1 reservation after a definite pre-dispatch failure with zero provider contact."""
        entry: dict[str, Any] = {
            "op_id": str(op_id),
            "state": "aborted_not_sent",
            "stage": str(stage),
            "item_id": str(item_id) if item_id is not None else None,
            "cost_usd": 0.0,
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "thoughts_tokens": 0,
            "total_tokens": 0,
            "model": str(model) if model is not None else None,
            "reason": str(reason),
        }
        with _acquire_ledger_lock(self.spend_lock_path):
            self._spend_entries = self._read_spend_entries_unlocked()
            return self._append_spend_unlocked(entry)

    def record_spend(
        self,
        *,
        item_id: str | None,
        stage: str,
        cost_usd: float,
        prompt_tokens: int,
        completion_tokens: int,
        thoughts_tokens: int = 0,
        total_tokens: int | None = None,
        model: str | None = None,
        op_id: str | None = None,
        state: str = "reconciled",
    ) -> dict[str, Any]:
        """Durably append and fsync one billed LLM call to the checkpoint spend ledger."""
        computed_total = (
            int(total_tokens)
            if total_tokens is not None
            else int(prompt_tokens) + int(completion_tokens)
        )
        entry: dict[str, Any] = {
            "state": str(state),
            "item_id": str(item_id) if item_id is not None else None,
            "stage": str(stage),
            "cost_usd": float(cost_usd),
            "prompt_tokens": int(prompt_tokens),
            "completion_tokens": int(completion_tokens),
            "thoughts_tokens": int(thoughts_tokens),
            "total_tokens": computed_total,
            "model": str(model) if model is not None else None,
        }
        if op_id is not None:
            entry["op_id"] = str(op_id)
        with _acquire_ledger_lock(self.spend_lock_path):
            self._spend_entries = self._read_spend_entries_unlocked()
            return self._append_spend_unlocked(entry)

    def spend_totals(self, *, stages: set[str] | None = None) -> dict[str, float | int]:
        """Return cumulative billed spend and tokens reduced by ``op_id`` from the spend ledger."""
        return self._reduce_spend_entries(self._spend_entries, stages=stages)

    def record(
        self,
        item_id: str,
        payload: dict[str, Any] | None = None,
        *,
        cost_usd: float = 0.0,
        prompt_tokens: int = 0,
        completion_tokens: int = 0,
        total_tokens: int = 0,
        tool_calls: int = 0,
    ) -> dict[str, Any]:
        """Append and fsync one completed item entry without double-counting."""
        key = str(item_id)
        computed_total = (
            int(total_tokens)
            if total_tokens
            else int(prompt_tokens) + int(completion_tokens)
        )
        entry: dict[str, Any] = {
            "item_id": key,
            "cost_usd": float(cost_usd),
            "prompt_tokens": int(prompt_tokens),
            "completion_tokens": int(completion_tokens),
            "total_tokens": computed_total,
            "tool_calls": int(tool_calls),
            "payload": payload if payload is not None else {},
        }
        with self.path.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps(entry, allow_nan=False) + "\n")
            handle.flush()
            os.fsync(handle.fileno())
        self._items[key] = entry
        return entry

    def totals(self) -> dict[str, float | int]:
        """Return cumulative cost, token, and tool-call totals without double-counting.

        When the durable spend ledger is non-empty, it is the sole authority for cost
        and token totals (including interrupted/dangling reservations) so item checkpoints
        recorded under different item IDs or stage-level ops can never be double-counted.
        """
        tool_calls = sum(int(e.get("tool_calls", 0)) for e in self._items.values())
        if self._spend_entries:
            ledger = self.spend_totals()
            return {
                "completed": len(self._items),
                "cost_usd": float(ledger["cost_usd"]),
                "prompt_tokens": int(ledger["prompt_tokens"]),
                "completion_tokens": int(ledger["completion_tokens"]),
                "thoughts_tokens": int(ledger["thoughts_tokens"]),
                "total_tokens": int(ledger["total_tokens"]),
                "dangling_reservations": int(ledger["dangling_reservations"]),
                "tool_calls": tool_calls,
            }
        return {
            "completed": len(self._items),
            "cost_usd": sum(float(e.get("cost_usd", 0.0)) for e in self._items.values()),
            "prompt_tokens": sum(int(e.get("prompt_tokens", 0)) for e in self._items.values()),
            "completion_tokens": sum(
                int(e.get("completion_tokens", 0)) for e in self._items.values()
            ),
            "thoughts_tokens": 0,
            "total_tokens": sum(int(e.get("total_tokens", 0)) for e in self._items.values()),
            "dangling_reservations": 0,
            "tool_calls": tool_calls,
        }


class BudgetExceededError(RuntimeError):
    """Raised when cumulative LLM spend would exceed the configured budget cap."""


class UnboundedSpendingError(RuntimeError):
    """Raised when a live provider/model/embedder cannot be metered or bounded pre-dispatch."""


def blocked_reason_for_spend_error(exc: Exception) -> str:
    """Return canonical blocked reason token for budget/unbounded spending errors."""
    if isinstance(exc, UnboundedSpendingError):
        return "unbounded_provider_spend"
    return "budget_exceeded"


_INPUT_USD_PER_1M = 2.50
_OUTPUT_USD_PER_1M = 10.00
DEFAULT_ANSWER_MAX_OUTPUT_TOKENS = 1024
DEFAULT_JUDGE_MAX_OUTPUT_TOKENS = 512
DEFAULT_INTERNAL_MAX_OUTPUT_TOKENS = 1024

LLM_PRICING_USD_PER_1M: dict[str, tuple[float, float]] = {
    "gemini-hydrogen": (_INPUT_USD_PER_1M, _OUTPUT_USD_PER_1M),
    "gemini-4-hydrogen": (_INPUT_USD_PER_1M, _OUTPUT_USD_PER_1M),
    "models/gemini-4-hydrogen": (_INPUT_USD_PER_1M, _OUTPUT_USD_PER_1M),
}

EMBED_PRICING_USD_PER_1M: dict[str, float] = {
    "gemini-embedding-001": 0.15,
    "models/gemini-embedding-001": 0.15,
    "text-embedding-004": 0.15,
    "models/text-embedding-004": 0.15,
}


def get_model_pricing(model: str, *, kind: str = "llm") -> tuple[float, float]:
    """Return ``(input_usd_per_1m, output_usd_per_1m)`` or fail closed with ``UnboundedSpendingError``."""
    key = str(model or "").strip()
    if kind == "embed":
        rate = EMBED_PRICING_USD_PER_1M.get(key)
        if rate is None:
            raise UnboundedSpendingError(
                f"unbounded_provider_spend: unknown remote embedding model {model!r}"
            )
        return (rate, 0.0)
    rates = LLM_PRICING_USD_PER_1M.get(key)
    if rates is None:
        raise UnboundedSpendingError(
            f"unbounded_provider_spend: unknown LLM model {model!r}"
        )
    return rates


def _normalize_prompt_obj(part: Any, *, _depth: int = 0) -> Any:
    if _depth > 32:
        raise UnboundedSpendingError(
            "unbounded_provider_spend: prompt nesting depth exceeds conservative serialization bound"
        )
    if part is None or isinstance(part, (bool, int, float, str)):
        return part
    if isinstance(part, (bytes, bytearray, memoryview)):
        return bytes(part).decode("utf-8", errors="replace")
    if isinstance(part, Iterator):
        raise UnboundedSpendingError(
            f"unbounded_provider_spend: cannot conservatively bound iterator/generator prompt ({type(part).__name__})"
        )
    if isinstance(part, Mapping):
        return {
            str(k): _normalize_prompt_obj(v, _depth=_depth + 1)
            for k, v in part.items()
        }
    if isinstance(part, (list, tuple, set, frozenset)):
        return [_normalize_prompt_obj(item, _depth=_depth + 1) for item in part]
    if dataclasses.is_dataclass(part) and not isinstance(part, type):
        return _normalize_prompt_obj(dataclasses.asdict(part), _depth=_depth + 1)
    model_dump = getattr(part, "model_dump", None)
    if callable(model_dump):
        return _normalize_prompt_obj(model_dump(), _depth=_depth + 1)
    to_dict = getattr(part, "to_dict", None)
    if callable(to_dict):
        return _normalize_prompt_obj(to_dict(), _depth=_depth + 1)
    if isinstance(part, types.SimpleNamespace):
        return _normalize_prompt_obj(vars(part), _depth=_depth + 1)
    raise UnboundedSpendingError(
        f"unbounded_provider_spend: cannot conservatively serialize prompt part of type {type(part).__name__}"
    )


def _serialize_prompt_part(part: Any) -> str:
    if isinstance(part, str):
        return part
    if isinstance(part, (bytes, bytearray, memoryview)):
        return bytes(part).decode("utf-8", errors="replace")
    normalized = _normalize_prompt_obj(part)
    if isinstance(normalized, str):
        return normalized
    return json.dumps(normalized, sort_keys=True, ensure_ascii=False, allow_nan=False)


def estimate_prompt_tokens_upper_bound(
    prompt: Any,
    *,
    token_counter: Callable[[Any], int] | None = None,
    base_framing_tokens: int = 256,
    per_message_framing_tokens: int = 128,
) -> int:
    """Return a conservative prompt-token upper bound for pre-dispatch budget admission.

    Uses ``math.ceil(exact * 1.05) + 64`` when a free exact ``token_counter`` is supplied;
    otherwise uses deterministic UTF-8 byte length plus framing overhead (never ``len // 4``).
    """
    if token_counter is not None:
        exact = max(0, int(token_counter(prompt)))
        return max(1, math.ceil(exact * 1.05) + 64)
    if isinstance(prompt, str):
        return max(1, len(prompt.encode("utf-8")) + base_framing_tokens)
    if isinstance(prompt, (list, tuple)):
        total_bytes = sum(len(_serialize_prompt_part(item).encode("utf-8")) for item in prompt)
        return max(
            1,
            total_bytes + base_framing_tokens + per_message_framing_tokens * len(prompt),
        )
    serialized = _serialize_prompt_part(prompt)
    return max(1, len(serialized.encode("utf-8")) + base_framing_tokens)


def _estimate_tokens(text: str) -> int:
    return estimate_prompt_tokens_upper_bound(text)


def _compute_cost_usd(
    prompt_tokens: int,
    completion_tokens: int,
    *,
    model: str | None = None,
    thoughts_tokens: int = 0,
    kind: str = "llm",
) -> float:
    if model is not None:
        in_rate, out_rate = get_model_pricing(model, kind=kind)
    else:
        in_rate, out_rate = (_INPUT_USD_PER_1M, _OUTPUT_USD_PER_1M)
    billed_completion = max(0, int(completion_tokens)) + max(0, int(thoughts_tokens))
    return (
        (max(0, int(prompt_tokens)) / 1_000_000.0) * in_rate
        + (billed_completion / 1_000_000.0) * out_rate
    )


def extract_response_usage(response: Any) -> tuple[int | None, int | None, int]:
    """Extract ``(prompt_tokens, completion_tokens, thoughts_tokens)`` from a provider response.

    Returns ``None`` for missing prompt or completion fields so callers reconcile conservatively
    at the reserved upper bound rather than guessing with ``len // 4``.
    """
    if response is None:
        return None, None, 0
    meta = getattr(response, "usage_metadata", None)
    if meta is None:
        meta = getattr(response, "usage", None)
    if meta is None and isinstance(response, Mapping):
        meta = response.get("usage_metadata") or response.get("usage")
    if meta is None:
        return None, None, 0

    def _get(obj: Any, *keys: str) -> Any:
        if obj is None:
            return None
        if isinstance(obj, Mapping):
            for k in keys:
                if k in obj and obj[k] is not None:
                    return obj[k]
            return None
        for k in keys:
            val = getattr(obj, k, None)
            if val is not None:
                return val
        return None

    raw_p = _get(meta, "prompt_token_count", "prompt_tokens", "input_tokens")
    raw_c = _get(meta, "candidates_token_count", "completion_tokens", "output_tokens")
    raw_t = _get(meta, "thoughts_token_count", "reasoning_tokens")
    if raw_t is None:
        details = _get(meta, "completion_tokens_details", "output_tokens_details")
        raw_t = _get(details, "reasoning_tokens", "thoughts_token_count")

    p_tok = max(0, int(raw_p)) if raw_p is not None else None
    c_tok = max(0, int(raw_c)) if raw_c is not None else None
    t_tok = max(0, int(raw_t)) if raw_t is not None else 0
    return p_tok, c_tok, t_tok


class SharedBudgetAuthority:
    """Single crash-safe, cross-OS, pre-dispatch cumulative spending authority."""

    def __init__(
        self,
        *,
        cap_usd: float = competitive_runner.DEFAULT_LLM_BUDGET_CAP_USD,
        model: str = competitive_runner.PINNED_READER_JUDGE_MODEL,
        dry_run: bool = True,
        checkpoint_store: CheckpointStore | None = None,
        initial_spent_usd: float = 0.0,
        initial_prompt_tokens: int = 0,
        initial_completion_tokens: int = 0,
        initial_total_tokens: int = 0,
        token_counter: Callable[[Any], int] | None = None,
        internal_max_output_tokens: int = DEFAULT_INTERNAL_MAX_OUTPUT_TOKENS,
        allow_unpinned_model: bool = False,
    ) -> None:
        self.cap_usd = float(cap_usd)
        self.model = str(model)
        self.dry_run = bool(dry_run)
        self.token_counter = token_counter
        self.internal_max_output_tokens = _positive_token_bound(
            internal_max_output_tokens,
            DEFAULT_INTERNAL_MAX_OUTPUT_TOKENS,
            "internal_max_output_tokens",
        )
        self._allow_unpinned_model = bool(allow_unpinned_model)
        self._initial_spent_usd = float(initial_spent_usd)
        self._initial_prompt_tokens = int(initial_prompt_tokens)
        self._initial_completion_tokens = int(initial_completion_tokens)
        self._initial_total_tokens = int(initial_total_tokens)
        if not self._allow_unpinned_model:
            competitive_runner.validate_llm_budget(
                self._initial_spent_usd, cap_usd=self.cap_usd, model=self.model
            )
        self._mem_entries: list[dict[str, Any]] = []
        self._checkpoint_store: CheckpointStore | None = None
        if checkpoint_store is not None:
            self.attach_checkpoint_store(checkpoint_store)

    def attach_checkpoint_store(self, store: CheckpointStore) -> None:
        """Bind a durable ``CheckpointStore`` spend ledger and reload persisted spend."""
        self._checkpoint_store = store
        store.reload_spend_ledger()
        if not self.dry_run:
            self.check_budget(0.0)

    def sync_from_store(self) -> dict[str, float | int]:
        """Reload the backing spend ledger from disk and return current totals."""
        if self._checkpoint_store is not None:
            self._checkpoint_store.reload_spend_ledger()
        return self.totals()

    def totals(self, *, stages: set[str] | None = None) -> dict[str, float | int]:
        """Return cumulative spend totals from the backing store or in-memory ledger."""
        if self._checkpoint_store is not None:
            if stages is not None:
                return self._checkpoint_store.spend_totals(stages=stages)
            st = self._checkpoint_store.totals()
            # Preserve any explicit initial_spent_usd floor passed via budget config
            if float(st["cost_usd"]) < self._initial_spent_usd:
                return {
                    **st,
                    "cost_usd": self._initial_spent_usd,
                    "prompt_tokens": max(int(st["prompt_tokens"]), self._initial_prompt_tokens),
                    "completion_tokens": max(
                        int(st["completion_tokens"]), self._initial_completion_tokens
                    ),
                    "total_tokens": max(int(st["total_tokens"]), self._initial_total_tokens),
                }
            return st
        # In-memory reduction identical to CheckpointStore._reduce_spend_entries
        reduced = _reduce_spend_entries_list(self._mem_entries, stages=stages)
        if stages is None:
            return {
                **reduced,
                "cost_usd": float(reduced["cost_usd"]) + self._initial_spent_usd,
                "prompt_tokens": int(reduced["prompt_tokens"]) + self._initial_prompt_tokens,
                "completion_tokens": int(reduced["completion_tokens"]) + self._initial_completion_tokens,
                "total_tokens": int(reduced["total_tokens"]) + self._initial_total_tokens,
            }
        return reduced

    def current_spent_usd(self) -> float:
        """Return authoritative current cumulative spend (including dangling reservations)."""
        return float(self.sync_from_store()["cost_usd"])

    def remaining_usd(self) -> float:
        """Return remaining unreserved budget ceiling in USD."""
        return max(0.0, self.cap_usd - self.current_spent_usd())

    def check_budget(self, additional_usd: float = 0.0) -> None:
        """Verify that current spend plus ``additional_usd`` stays within ``cap_usd``."""
        add = float(additional_usd)
        if self.dry_run and add > 0.0:
            raise ValueError("dry_run_budget_violation: non-zero spend in dry_run mode")
        current = self.current_spent_usd()
        if current + add > self.cap_usd:
            raise BudgetExceededError(
                f"LLM spend {current + add:.6f} exceeds cap {self.cap_usd:.2f}"
            )
        if not self._allow_unpinned_model:
            competitive_runner.validate_llm_budget(
                current + add, cap_usd=self.cap_usd, model=self.model
            )

    def reserve(
        self,
        *,
        stage: str,
        prompt: Any,
        max_output_tokens: int,
        model: str | None = None,
        item_id: str | None = None,
        kind: str = "llm",
        op_id: str | None = None,
    ) -> dict[str, Any]:
        """Reserve conservative worst-case prompt + completion cost before provider dispatch."""
        target_model = str(model or self.model)
        # Validate pricing first so unknown models/embedders fail closed with UnboundedSpendingError
        get_model_pricing(target_model, kind=kind)
        max_prompt_tokens = estimate_prompt_tokens_upper_bound(
            prompt, token_counter=self.token_counter
        )
        max_out = 0 if kind == "embed" else max(1, int(max_output_tokens))
        reserved_usd = _compute_cost_usd(
            max_prompt_tokens, max_out, model=target_model, kind=kind
        )
        op = str(op_id or uuid.uuid4().hex)
        if self._checkpoint_store is not None:
            self._checkpoint_store.reserve_spend(
                op_id=op,
                stage=stage,
                item_id=item_id,
                reserved_usd=reserved_usd,
                max_prompt_tokens=max_prompt_tokens,
                max_output_tokens=max_out,
                model=target_model,
                cap_usd=self.cap_usd,
                dry_run=self.dry_run,
                initial_spent_usd=self._initial_spent_usd,
            )
        else:
            self.check_budget(reserved_usd)
            self._mem_entries.append(
                {
                    "op_id": op,
                    "state": "reserved",
                    "stage": str(stage),
                    "item_id": str(item_id) if item_id is not None else None,
                    "reserved_usd": reserved_usd,
                    "cost_usd": reserved_usd,
                    "max_prompt_tokens": max_prompt_tokens,
                    "max_output_tokens": max_out,
                    "prompt_tokens": max_prompt_tokens,
                    "completion_tokens": max_out,
                    "thoughts_tokens": 0,
                    "total_tokens": max_prompt_tokens + max_out,
                    "model": target_model,
                }
            )
        return {
            "op_id": op,
            "stage": str(stage),
            "item_id": str(item_id) if item_id is not None else None,
            "model": target_model,
            "kind": str(kind),
            "max_prompt_tokens": max_prompt_tokens,
            "max_output_tokens": max_out,
            "reserved_usd": reserved_usd,
        }

    def reconcile(
        self,
        reservation: Mapping[str, Any],
        *,
        response: Any = None,
        prompt_tokens: int | None = None,
        completion_tokens: int | None = None,
        thoughts_tokens: int | None = None,
    ) -> dict[str, Any]:
        """Reconcile a reserved call with provider usage or fall back to conservative reserved bounds."""
        resp_p, resp_c, resp_t = extract_response_usage(response) if response is not None else (None, None, 0)
        p_val = prompt_tokens if prompt_tokens is not None else resp_p
        c_val = completion_tokens if completion_tokens is not None else resp_c
        t_val = thoughts_tokens if thoughts_tokens is not None else resp_t

        kind = str(reservation.get("kind", "llm"))
        final_p = int(p_val) if p_val is not None else int(reservation["max_prompt_tokens"])
        if kind == "embed":
            final_c_raw = 0
            final_t = 0
        else:
            final_c_raw = int(c_val) if c_val is not None else int(reservation["max_output_tokens"])
            final_t = max(0, int(t_val or 0))
        # Conservatively add thoughts/reasoning tokens to completion_tokens (billed at output rate)
        billed_completion = final_c_raw + final_t
        model = str(reservation["model"])
        actual_usd = _compute_cost_usd(
            final_p, billed_completion, model=model, kind=kind
        )
        total_tok = final_p + billed_completion
        op_id = str(reservation["op_id"])
        stage = str(reservation["stage"])
        item_id = reservation.get("item_id")

        if self._checkpoint_store is not None:
            self._checkpoint_store.reconcile_spend(
                op_id=op_id,
                stage=stage,
                item_id=str(item_id) if item_id is not None else None,
                cost_usd=actual_usd,
                prompt_tokens=final_p,
                completion_tokens=billed_completion,
                thoughts_tokens=final_t,
                total_tokens=total_tok,
                model=model,
            )
        else:
            self._mem_entries.append(
                {
                    "op_id": op_id,
                    "state": "reconciled",
                    "stage": stage,
                    "item_id": str(item_id) if item_id is not None else None,
                    "cost_usd": actual_usd,
                    "prompt_tokens": final_p,
                    "completion_tokens": billed_completion,
                    "thoughts_tokens": final_t,
                    "total_tokens": total_tok,
                    "model": model,
                }
            )
        current = self.current_spent_usd()
        if current > self.cap_usd:
            raise BudgetExceededError(
                f"LLM spend {current:.6f} exceeds cap {self.cap_usd:.2f}"
            )
        if not self._allow_unpinned_model:
            competitive_runner.validate_llm_budget(
                current, cap_usd=self.cap_usd, model=self.model
            )
        return {
            "op_id": op_id,
            "prompt_tokens": final_p,
            "completion_tokens": billed_completion,
            "thoughts_tokens": final_t,
            "total_tokens": total_tok,
            "cost_usd": actual_usd,
        }

    def abort(
        self,
        reservation: Mapping[str, Any],
        *,
        reason: str = "aborted_not_sent",
    ) -> None:
        """Cancel a Phase-1 reservation after a definite pre-dispatch failure."""
        op_id = str(reservation["op_id"])
        stage = str(reservation["stage"])
        item_id = reservation.get("item_id")
        model = str(reservation.get("model") or self.model)
        if self._checkpoint_store is not None:
            self._checkpoint_store.abort_spend(
                op_id=op_id,
                stage=stage,
                item_id=str(item_id) if item_id is not None else None,
                model=model,
                reason=reason,
            )
        else:
            self._mem_entries.append(
                {
                    "op_id": op_id,
                    "state": "aborted_not_sent",
                    "stage": stage,
                    "item_id": str(item_id) if item_id is not None else None,
                    "cost_usd": 0.0,
                    "prompt_tokens": 0,
                    "completion_tokens": 0,
                    "thoughts_tokens": 0,
                    "total_tokens": 0,
                    "model": model,
                    "reason": reason,
                }
            )


def _parse_json_object(raw_text: str) -> dict[str, Any] | None:
    text = raw_text.strip()
    if text.startswith("```"):
        lines = text.splitlines()
        if len(lines) >= 2 and lines[0].startswith("```"):
            lines = lines[1:]
        if lines and lines[-1].strip() == "```":
            lines = lines[:-1]
        text = "\n".join(lines).strip()
    try:
        parsed = json.loads(text)
    except json.JSONDecodeError:
        return None
    return parsed if isinstance(parsed, dict) else None


def _positive_token_bound(value: Any, default: int, name: str) -> int:
    if value is None:
        return default
    if isinstance(value, bool) or not isinstance(value, int) or value < 1:
        raise ValueError(f"{name} must be a positive integer")
    return value


def _extract_evidence_items(
    evidence: Sequence[dict[str, Any] | str],
) -> list[tuple[str, str, str]]:
    """Return normalized ``(doc_id, body_text, revision_id)`` tuples for evidence items."""
    out: list[tuple[str, str, str]] = []
    for idx, item in enumerate(evidence):
        if isinstance(item, dict):
            doc_id = str(item.get("id") or item.get("doc_id") or f"ev-{idx}")
            text = str(item.get("body") or item.get("text") or item.get("content") or "")
            rev = str(item.get("revision_id") or "")
            out.append((doc_id, text, rev))
        else:
            out.append((f"ev-{idx}", str(item), ""))
    return out


_GROUNDING_STOPWORDS = frozenset(
    {
        "a",
        "an",
        "and",
        "are",
        "as",
        "at",
        "be",
        "by",
        "for",
        "from",
        "has",
        "have",
        "in",
        "is",
        "it",
        "of",
        "on",
        "or",
        "that",
        "the",
        "this",
        "to",
        "was",
        "were",
        "with",
    }
)
_DRY_RUN_PREFIX_RE = re.compile(r"^\[dry-run[^\]]*\]\s*")


def _content_tokens(text: str) -> set[str]:
    cleaned = _DRY_RUN_PREFIX_RE.sub("", text).lower()
    raw = _TOKEN_RE.findall(cleaned)
    filtered = {tok for tok in raw if tok not in _GROUNDING_STOPWORDS}
    return filtered if filtered else set(raw)


def _is_answer_supported_by_texts(answer: str, evidence_texts: Sequence[str]) -> bool:
    ans_tokens = _content_tokens(answer)
    if not ans_tokens:
        return False
    ev_tokens: set[str] = set()
    for text in evidence_texts:
        ev_tokens.update(_content_tokens(text))
    if not ev_tokens:
        return False
    overlap = len(ans_tokens & ev_tokens)
    return (overlap / len(ans_tokens)) >= 0.75


def _resolve_gold_abstain(gold: str | dict[str, Any]) -> bool:
    """Resolve expected abstention, honoring explicit dict flags before textual inference."""
    if isinstance(gold, dict):
        for key in ("abstain", "expected_abstain", "expected_abstention"):
            if key in gold and gold[key] is not None:
                return bool(gold[key])
        gold_text = str(gold.get("answer", ""))
    else:
        gold_text = str(gold)
    return gold_text.strip() in {"", "INSUFFICIENT_EVIDENCE", "ABSTAIN"}


class ReaderJudgeClient:
    """Budget-enforcing reader and judge client with $0 deterministic dry-run mode."""

    def __init__(
        self,
        budget: dict[str, Any] | None = None,
        *,
        checkpoint_store: CheckpointStore | None = None,
        authority: SharedBudgetAuthority | None = None,
    ) -> None:
        cfg = budget or {}
        self.cap_usd = float(
            cfg.get("cap_usd", competitive_runner.DEFAULT_LLM_BUDGET_CAP_USD)
        )
        self.model = str(
            cfg.get("reader_judge_model", competitive_runner.PINNED_READER_JUDGE_MODEL)
        )
        self.dry_run = bool(cfg.get("dry_run", True))
        shared_max_out = cfg.get("max_output_tokens")
        self.answer_max_output_tokens = _positive_token_bound(
            cfg.get("answer_max_output_tokens", shared_max_out),
            DEFAULT_ANSWER_MAX_OUTPUT_TOKENS,
            "answer_max_output_tokens",
        )
        self.judge_max_output_tokens = _positive_token_bound(
            cfg.get("judge_max_output_tokens", shared_max_out),
            DEFAULT_JUDGE_MAX_OUTPUT_TOKENS,
            "judge_max_output_tokens",
        )
        self.internal_max_output_tokens = _positive_token_bound(
            cfg.get("internal_max_output_tokens", shared_max_out),
            DEFAULT_INTERNAL_MAX_OUTPUT_TOKENS,
            "internal_max_output_tokens",
        )
        initial_spent = float(cfg.get("spent_usd", 0.0))
        if authority is not None:
            self.authority = authority
        else:
            self.authority = SharedBudgetAuthority(
                cap_usd=self.cap_usd,
                model=self.model,
                dry_run=self.dry_run,
                checkpoint_store=checkpoint_store,
                initial_spent_usd=initial_spent,
                initial_prompt_tokens=int(cfg.get("prompt_tokens", 0)),
                initial_completion_tokens=int(cfg.get("completion_tokens", 0)),
                initial_total_tokens=int(cfg.get("total_tokens", 0)),
                token_counter=cfg.get("token_counter"),
                internal_max_output_tokens=self.internal_max_output_tokens,
            )
        self.calls = 0
        self._genai_client: Any = None
        self._checkpoint_store: CheckpointStore | None = self.authority._checkpoint_store
        self._sync_counters()

    def _sync_counters(self) -> None:
        totals = self.authority.totals()
        self.spent_usd = float(totals.get("cost_usd", 0.0))
        self.prompt_tokens = int(totals.get("prompt_tokens", 0))
        self.completion_tokens = int(totals.get("completion_tokens", 0))
        self.thoughts_tokens = int(totals.get("thoughts_tokens", 0))
        self.total_tokens = int(totals.get("total_tokens", 0))

    def attach_checkpoint_store(self, store: CheckpointStore) -> None:
        """Bind a ``CheckpointStore`` for durable spend persistence and resume restoration."""
        self._checkpoint_store = store
        self.authority.attach_checkpoint_store(store)
        self._sync_counters()

    def _check_budget(self, additional_usd: float = 0.0) -> None:
        self.authority.check_budget(additional_usd)
        self._sync_counters()

    def _api_model_name(self) -> str:
        return "gemini-4-hydrogen" if self.model == "gemini-hydrogen" else self.model

    def _ensure_genai_client(self) -> Any:
        if self._genai_client is not None:
            return self._genai_client
        api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY")
        if not api_key:
            raise RuntimeError(
                "GEMINI_API_KEY or GOOGLE_API_KEY must be set for live ReaderJudgeClient calls"
            )
        try:
            from google import genai
        except ImportError as exc:
            raise RuntimeError(
                "google-genai package is required for live ReaderJudgeClient calls"
            ) from exc
        self._genai_client = genai.Client(api_key=api_key)
        return self._genai_client

    def answer(
        self,
        query: str,
        evidence: Sequence[dict[str, Any] | str],
        *,
        item_id: str | None = None,
    ) -> dict[str, Any]:
        """Generate an answer grounded in retrieved evidence, or abstain if empty."""
        self._check_budget(0.0)
        if self.dry_run:
            self.calls += 1
            cited_ids: list[str] = []
            snippets: list[str] = []
            for idx, item in enumerate(evidence[:3]):
                if isinstance(item, dict):
                    doc_id = str(item.get("id") or item.get("doc_id") or f"ev-{idx}")
                    text = str(item.get("body") or item.get("text") or doc_id)
                else:
                    doc_id = f"ev-{idx}"
                    text = str(item)
                cited_ids.append(doc_id)
                snippets.append(text[:80])
            abstained = len(cited_ids) == 0
            answer_text = (
                "INSUFFICIENT_EVIDENCE"
                if abstained
                else f"[dry-run {item_id or 'q'}] " + " | ".join(snippets)
            )
            return {
                "answer": answer_text,
                "cited_ids": cited_ids,
                "abstained": abstained,
                "cost_usd": 0.0,
                "prompt_tokens": 0,
                "completion_tokens": 0,
                "thoughts_tokens": 0,
                "total_tokens": 0,
                "model": self.model,
                "dry_run": True,
            }

        evidence_blocks: list[str] = []
        for doc_id, text, rev in _extract_evidence_items(evidence):
            header = f"[{doc_id}]" + (f" (rev={rev})" if rev else "")
            evidence_blocks.append(f"{header} {text}")
        prompt = (
            "Answer the query using ONLY the provided evidence. "
            "If the evidence is insufficient, set abstained=true, answer='INSUFFICIENT_EVIDENCE', and cited_ids=[]. "
            "Return JSON with keys: answer (string), cited_ids (array of string doc IDs), abstained (boolean).\n\n"
            f"Query ({item_id or 'q'}): {query}\n\n"
            "Evidence:\n" + ("\n".join(evidence_blocks) if evidence_blocks else "(none)")
        )
        max_out = self.answer_max_output_tokens
        reservation = self.authority.reserve(
            stage="answer",
            prompt=prompt,
            max_output_tokens=max_out,
            model=self.model,
            item_id=item_id,
        )
        try:
            client = self._ensure_genai_client()
        except Exception:
            self.authority.abort(reservation, reason="client_init_failed")
            self._sync_counters()
            raise
        self.calls += 1
        response = client.models.generate_content(
            model=self._api_model_name(),
            contents=prompt,
            config={
                "response_mime_type": "application/json",
                "temperature": 0.0,
                "max_output_tokens": max_out,
            },
        )
        raw_text = str(getattr(response, "text", "") or "")
        reconciled = self.authority.reconcile(reservation, response=response)
        self._sync_counters()
        parsed = _parse_json_object(raw_text)
        if parsed is not None:
            answer_text = str(parsed.get("answer") or "")
            raw_cited = parsed.get("cited_ids")
            cited_ids = (
                [str(x) for x in raw_cited if isinstance(x, str)]
                if isinstance(raw_cited, list)
                else []
            )
            abstained = (
                bool(parsed.get("abstained", False))
                or answer_text.strip() == "INSUFFICIENT_EVIDENCE"
            )
        else:
            answer_text = raw_text.strip() or "INSUFFICIENT_EVIDENCE"
            cited_ids = []
            abstained = answer_text.strip() == "INSUFFICIENT_EVIDENCE"
        return {
            "answer": answer_text,
            "cited_ids": cited_ids,
            "abstained": abstained,
            "cost_usd": float(reconciled["cost_usd"]),
            "prompt_tokens": int(reconciled["prompt_tokens"]),
            "completion_tokens": int(reconciled["completion_tokens"]),
            "thoughts_tokens": int(reconciled["thoughts_tokens"]),
            "total_tokens": int(reconciled["total_tokens"]),
            "model": self.model,
            "dry_run": False,
        }

    def judge(
        self,
        query: str,
        answer: str,
        gold: str | dict[str, Any],
        *,
        item_id: str | None = None,
        evidence: Sequence[dict[str, Any] | str] | None = None,
        cited_ids: Sequence[str] | None = None,
    ) -> dict[str, Any]:
        """Judge an answer against gold reference, evidence, and citations under the enforced budget."""
        self._check_budget(0.0)
        ev_items = _extract_evidence_items(evidence) if evidence is not None else []
        evidence_supplied = evidence is not None
        cited_ids_supplied = cited_ids is not None
        if evidence_supplied and cited_ids_supplied:
            judge_methodology = (
                "evidence_and_citations_v2_dry_run"
                if self.dry_run
                else "evidence_and_citations_v2_live"
            )
        else:
            judge_methodology = "legacy_no_evidence_v1"
        judge_meta: dict[str, Any] = {
            "judge_methodology": judge_methodology,
            "evidence_supplied": evidence_supplied,
            "cited_ids_supplied": cited_ids_supplied,
            "dry_run_heuristic": self.dry_run,
            "evidence_item_count": len(ev_items),
        }
        if self.dry_run:
            self.calls += 1
            abstained = answer.strip() == "INSUFFICIENT_EVIDENCE"
            gold_abstain = _resolve_gold_abstain(gold)
            correct = abstained == gold_abstain
            if abstained:
                grounded = gold_abstain
                clean_cited = [str(c) for c in (cited_ids or []) if str(c)]
                attributed = gold_abstain and len(clean_cited) == 0
            elif evidence is None and cited_ids is None:
                grounded = not gold_abstain
                attributed = not gold_abstain
            else:
                ev_by_id = {doc_id: text for doc_id, text, _ in ev_items}
                if evidence is not None:
                    grounded = bool(ev_items) and _is_answer_supported_by_texts(
                        answer, [text for _, text, _ in ev_items]
                    )
                else:
                    grounded = not gold_abstain

                if cited_ids is None:
                    attributed = False
                else:
                    clean_cited = [str(c) for c in cited_ids if str(c)]
                    if not clean_cited:
                        attributed = False
                    elif evidence is not None:
                        all_in_evidence = all(cid in ev_by_id for cid in clean_cited)
                        cited_texts = [ev_by_id[cid] for cid in clean_cited if cid in ev_by_id]
                        attributed = all_in_evidence and _is_answer_supported_by_texts(
                            answer, cited_texts
                        )
                    else:
                        attributed = True
            return {
                "correct": correct,
                "grounded": grounded,
                "attributed": attributed,
                "temporal_correct": correct,
                "cost_usd": 0.0,
                "prompt_tokens": 0,
                "completion_tokens": 0,
                "thoughts_tokens": 0,
                "total_tokens": 0,
                "model": self.model,
                "dry_run": True,
                **judge_meta,
            }

        gold_payload = json.dumps(gold, sort_keys=True) if isinstance(gold, dict) else str(gold)
        evidence_blocks: list[str] = []
        if evidence is not None:
            for doc_id, text, rev in ev_items:
                header = f"[{doc_id}]" + (f" (rev={rev})" if rev else "")
                evidence_blocks.append(f"{header} {text}")
        evidence_payload = "\n".join(evidence_blocks) if evidence_blocks else "(none)"
        cited_payload = (
            json.dumps([str(c) for c in cited_ids], allow_nan=False)
            if cited_ids is not None
            else "(none)"
        )
        prompt = (
            "Evaluate the candidate answer against the gold reference, retrieved evidence, and cited IDs. "
            "Set grounded=true ONLY when the candidate answer is supported by the retrieved evidence. "
            "Set attributed=true ONLY when cited_ids accurately cite supporting retrieved evidence items. "
            "Return JSON with boolean keys: correct, grounded, attributed, temporal_correct.\n\n"
            f"Query ({item_id or 'q'}): {query}\n"
            f"Candidate answer: {answer}\n"
            f"Cited IDs: {cited_payload}\n"
            f"Retrieved evidence:\n{evidence_payload}\n"
            f"Gold reference: {gold_payload}\n"
        )
        max_out = self.judge_max_output_tokens
        reservation = self.authority.reserve(
            stage="judge",
            prompt=prompt,
            max_output_tokens=max_out,
            model=self.model,
            item_id=item_id,
        )
        try:
            client = self._ensure_genai_client()
        except Exception:
            self.authority.abort(reservation, reason="client_init_failed")
            self._sync_counters()
            raise
        self.calls += 1
        response = client.models.generate_content(
            model=self._api_model_name(),
            contents=prompt,
            config={
                "response_mime_type": "application/json",
                "temperature": 0.0,
                "max_output_tokens": max_out,
            },
        )
        raw_text = str(getattr(response, "text", "") or "")
        reconciled = self.authority.reconcile(reservation, response=response)
        self._sync_counters()
        parsed = _parse_json_object(raw_text) or {}
        correct = bool(parsed.get("correct", False))
        return {
            "correct": correct,
            "grounded": bool(parsed.get("grounded", False)),
            "attributed": bool(parsed.get("attributed", False)),
            "temporal_correct": bool(parsed.get("temporal_correct", correct)),
            "cost_usd": float(reconciled["cost_usd"]),
            "prompt_tokens": int(reconciled["prompt_tokens"]),
            "completion_tokens": int(reconciled["completion_tokens"]),
            "thoughts_tokens": int(reconciled["thoughts_tokens"]),
            "total_tokens": int(reconciled["total_tokens"]),
            "model": self.model,
            "dry_run": False,
            **judge_meta,
        }

    def usage_summary(self) -> dict[str, float | int]:
        """Return cumulative spend and token usage for this client."""
        self._sync_counters()
        return {
            "cost_usd": self.spent_usd,
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "thoughts_tokens": self.thoughts_tokens,
            "total_tokens": self.total_tokens,
            "calls": self.calls,
        }


def summarize_judge_methodology(
    items: Sequence[Mapping[str, Any]],
    *,
    dry_run: bool,
) -> dict[str, Any]:
    """Summarize judge methodology and evidence-supply metadata across evaluated items."""
    if not items:
        return {
            "judge_methodology": "none",
            "judge_methodologies_seen": [],
            "evidence_supplied": False,
            "cited_ids_supplied": False,
            "dry_run_heuristic": bool(dry_run),
        }
    tags = sorted(
        {
            str(it["judge_methodology"])
            if isinstance(it.get("judge_methodology"), str) and it["judge_methodology"]
            else "legacy_unknown_or_unrecorded"
            for it in items
        }
    )
    resolved = tags[0] if len(tags) == 1 else "mixed"
    return {
        "judge_methodology": resolved,
        "judge_methodologies_seen": tags,
        "evidence_supplied": all(bool(it.get("evidence_supplied", False)) for it in items),
        "cited_ids_supplied": all(bool(it.get("cited_ids_supplied", False)) for it in items),
        "dry_run_heuristic": bool(dry_run),
    }


def recall_at_k(
    retrieved_ids: Sequence[str],
    relevant_ids: Sequence[str] | set[str],
    k: int = 10,
) -> float:
    """Return fractional Recall@k: ``|relevant ∩ retrieved[:k]| / |relevant|``.

    Empty-relevance / unanswerable semantics: when ``relevant_ids`` is empty, returns
    ``1.0`` iff ``retrieved_ids[:k]`` is also empty (correct abstention), else ``0.0``.
    """
    relevant = {str(x) for x in relevant_ids}
    cutoff = max(0, int(k))
    if not relevant:
        return 1.0 if not retrieved_ids[:cutoff] else 0.0
    if cutoff == 0:
        return 0.0
    top_k = {str(x) for x in retrieved_ids[:cutoff]}
    return len(relevant & top_k) / len(relevant)


def ndcg_at_k(
    retrieved_ids: Sequence[str],
    relevant_ids: Sequence[str] | set[str],
    k: int = 10,
) -> float:
    """Return standard binary nDCG@k with ``log2(i + 2)`` rank discount.

    Duplicate retrieved IDs are credited at most once (at their highest rank).
    Empty-relevance / unanswerable semantics: when ``relevant_ids`` is empty, returns
    ``1.0`` iff ``retrieved_ids[:k]`` is also empty, else ``0.0``.
    """
    relevant = {str(x) for x in relevant_ids}
    cutoff = max(0, int(k))
    if not relevant:
        return 1.0 if not retrieved_ids[:cutoff] else 0.0
    if cutoff == 0:
        return 0.0
    seen: set[str] = set()
    dcg = 0.0
    for idx, doc_id in enumerate(retrieved_ids[:cutoff]):
        sid = str(doc_id)
        if sid in relevant and sid not in seen:
            seen.add(sid)
            dcg += 1.0 / math.log2(idx + 2)
    ideal_hits = min(cutoff, len(relevant))
    idcg = sum(1.0 / math.log2(idx + 2) for idx in range(ideal_hits))
    return dcg / idcg if idcg > 0.0 else 0.0


def reciprocal_rank(
    retrieved_ids: Sequence[str],
    relevant_ids: Sequence[str] | set[str],
    k: int | None = None,
) -> float:
    """Return ``1 / rank`` (1-indexed) of the first relevant result within cutoff, else ``0.0``.

    Empty-relevance / unanswerable semantics: always returns ``0.0`` when ``relevant_ids``
    is empty (there is no relevant document to rank). Use ``answerable_only`` macro splits
    to separate abstention asymmetry from answerable ranking quality.
    """
    relevant = {str(x) for x in relevant_ids}
    if not relevant:
        return 0.0
    window = retrieved_ids if k is None else retrieved_ids[: max(0, int(k))]
    for idx, doc_id in enumerate(window):
        if str(doc_id) in relevant:
            return 1.0 / float(idx + 1)
    return 0.0


def complete_support_at_k(
    retrieved_ids: Sequence[str],
    required_ids: Sequence[str] | set[str],
    k: int = 10,
) -> float:
    """Return 1.0 iff all required evidence IDs appear in ``retrieved_ids[:k]``.

    Empty-relevance / unanswerable semantics: when ``required_ids`` is empty, returns
    ``1.0`` iff ``retrieved_ids[:k]`` is also empty, else ``0.0``.
    """
    required = {str(x) for x in required_ids}
    cutoff = max(0, int(k))
    if not required:
        return 1.0 if not retrieved_ids[:cutoff] else 0.0
    if cutoff == 0:
        return 0.0
    top_k = {str(x) for x in retrieved_ids[:cutoff]}
    return 1.0 if required.issubset(top_k) else 0.0


TRACK3_RANKING_SCHEMA = "competitive.track3-ranking.v1"
_TRACK3_RANKING_KEYS = frozenset(
    {
        "schema_version",
        "query_id",
        "scope",
        "gold_abstain",
        "expected_ids",
        "gold_path",
        "raw_candidate_ids",
        "retrieved_ids",
        "cited_ids",
        "cutoff_k",
        "candidate_count_raw",
        "candidate_count_final",
        "scope_observation",
        "latency_ms",
        "metrics",
    }
)
_TRACK3_RANKING_METRIC_KEYS = frozenset(
    {
        "recall_at_5",
        "recall_at_10",
        "ndcg_at_10",
        "mrr",
        "complete_support_at_10",
        "complete_recall",
        "exact_citation",
        "path_exact",
    }
)


def hash_input_files(inputs: Mapping[str, Path]) -> dict[str, str]:
    """Return sorted ``{input_name: sha256}`` map for every existing file in ``inputs``."""
    out: dict[str, str] = {}
    for key in sorted(inputs):
        path = Path(inputs[key])
        if path.is_file():
            out[str(key)] = hashlib.sha256(path.read_bytes()).hexdigest()
    return out


def build_track3_ranking_row(
    *,
    query_id: str,
    scope: str | None,
    gold_abstain: bool,
    expected_ids: Sequence[str],
    gold_path: Sequence[str],
    raw_candidate_ids: Sequence[str],
    retrieved_ids: Sequence[str],
    cited_ids: Sequence[str],
    scope_observation: Mapping[str, Any],
    latency_ms: float,
    cutoff_k: int = 10,
) -> dict[str, Any]:
    """Construct a closed-schema ``competitive.track3-ranking.v1`` per-query row."""
    exp = [str(x) for x in expected_ids]
    gpath = [str(x) for x in gold_path]
    raw = [str(x) for x in raw_candidate_ids]
    ret = [str(x) for x in retrieved_ids]
    cited = [str(x) for x in cited_ids]
    k = max(1, int(cutoff_k))
    metrics = {
        "recall_at_5": float(recall_at_k(ret, exp, k=min(5, k))),
        "recall_at_10": float(recall_at_k(ret, exp, k=k)),
        "ndcg_at_10": float(ndcg_at_k(ret, exp, k=k)),
        "mrr": float(reciprocal_rank(ret, exp, k=k)),
        "complete_support_at_10": float(complete_support_at_k(ret, exp, k=k)),
        "complete_recall": float(complete_evidence_recall(ret, exp)),
        "exact_citation": float(exact_citation_accuracy(cited, exp)),
        "path_exact": float(historical_path_exact_match(ret, gpath)) if gpath else 1.0,
    }
    return {
        "schema_version": TRACK3_RANKING_SCHEMA,
        "query_id": str(query_id),
        "scope": str(scope) if scope is not None else None,
        "gold_abstain": bool(gold_abstain),
        "expected_ids": exp,
        "gold_path": gpath,
        "raw_candidate_ids": raw,
        "retrieved_ids": ret,
        "cited_ids": cited,
        "cutoff_k": k,
        "candidate_count_raw": len(raw),
        "candidate_count_final": len(ret),
        "scope_observation": dict(scope_observation),
        "latency_ms": float(latency_ms),
        "metrics": metrics,
    }


def _validate_track3_ranking_row(row: Mapping[str, Any]) -> dict[str, Any]:
    if not isinstance(row, Mapping) or set(row) != _TRACK3_RANKING_KEYS:
        actual = set(row) if isinstance(row, Mapping) else set()
        raise ValueError(
            f"track3 ranking row schema mismatch: missing={sorted(_TRACK3_RANKING_KEYS - actual)}, "
            f"unknown={sorted(actual - _TRACK3_RANKING_KEYS)}"
        )
    if row["schema_version"] != TRACK3_RANKING_SCHEMA:
        raise ValueError(f"unsupported ranking schema_version: {row['schema_version']!r}")
    if not isinstance(row["query_id"], str) or not row["query_id"]:
        raise ValueError("ranking row query_id must be a non-empty string")
    if row["scope"] is not None and not isinstance(row["scope"], str):
        raise ValueError("ranking row scope must be string or null")
    if not isinstance(row["gold_abstain"], bool):
        raise ValueError("ranking row gold_abstain must be boolean")
    for list_key in ("expected_ids", "gold_path", "raw_candidate_ids", "retrieved_ids", "cited_ids"):
        val = row[list_key]
        if not isinstance(val, list) or any(not isinstance(x, str) for x in val):
            raise ValueError(f"ranking row {list_key} must be a list of strings")
    if isinstance(row["cutoff_k"], bool) or not isinstance(row["cutoff_k"], int) or row["cutoff_k"] < 1:
        raise ValueError("ranking row cutoff_k must be a positive integer")
    if (
        isinstance(row["candidate_count_raw"], bool)
        or not isinstance(row["candidate_count_raw"], int)
        or row["candidate_count_raw"] != len(row["raw_candidate_ids"])
    ):
        raise ValueError("ranking row candidate_count_raw must equal len(raw_candidate_ids)")
    if (
        isinstance(row["candidate_count_final"], bool)
        or not isinstance(row["candidate_count_final"], int)
        or row["candidate_count_final"] != len(row["retrieved_ids"])
    ):
        raise ValueError("ranking row candidate_count_final must equal len(retrieved_ids)")
    lat = row["latency_ms"]
    if (
        isinstance(lat, bool)
        or not isinstance(lat, (int, float))
        or not math.isfinite(float(lat))
        or float(lat) < 0.0
    ):
        raise ValueError("ranking row latency_ms must be a finite non-negative number")
    if not isinstance(row["scope_observation"], Mapping):
        raise ValueError("ranking row scope_observation must be a mapping")
    metrics = row["metrics"]
    if not isinstance(metrics, Mapping) or set(metrics) != _TRACK3_RANKING_METRIC_KEYS:
        raise ValueError("ranking row metrics keys mismatch")
    for mk, mv in metrics.items():
        if isinstance(mv, bool) or not isinstance(mv, (int, float)) or not math.isfinite(float(mv)):
            raise ValueError(f"ranking row metrics.{mk} must be finite numeric")
    return dict(row)


def write_track3_rankings_jsonl(
    path: str | Path,
    rows: Sequence[Mapping[str, Any]],
) -> dict[str, Any]:
    """Validate, sort by ``query_id``, fsync ``rankings.jsonl``, and return path/SHA-256 metadata."""
    validated = [_validate_track3_ranking_row(r) for r in rows]
    seen_qids: set[str] = set()
    for r in validated:
        qid = str(r["query_id"])
        if qid in seen_qids:
            raise ValueError(f"duplicate query_id in rankings.jsonl: {qid!r}")
        seen_qids.add(qid)
    validated.sort(key=lambda r: str(r["query_id"]))
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    with target.open("w", encoding="utf-8", newline="\n") as handle:
        for row in validated:
            handle.write(json.dumps(row, sort_keys=True, allow_nan=False) + "\n")
        handle.flush()
        os.fsync(handle.fileno())
    return {
        "path": str(target),
        "sha256": hashlib.sha256(target.read_bytes()).hexdigest(),
        "rows": len(validated),
    }


def _macro_average_ranking_rows(
    rows: Sequence[Mapping[str, Any]],
) -> dict[str, float | int | None]:
    n = len(rows)
    if n == 0:
        return {
            "queries": 0,
            "recall_at_5": None,
            "recall_at_10": None,
            "ndcg_at_10": None,
            "mrr": None,
            "complete_support_at_10": None,
            "complete_evidence_recall": None,
            "exact_citation_accuracy": None,
            "historical_path_exact_match": None,
        }
    return {
        "queries": n,
        "recall_at_5": sum(float(r["metrics"]["recall_at_5"]) for r in rows) / n,
        "recall_at_10": sum(float(r["metrics"]["recall_at_10"]) for r in rows) / n,
        "ndcg_at_10": sum(float(r["metrics"]["ndcg_at_10"]) for r in rows) / n,
        "mrr": sum(float(r["metrics"]["mrr"]) for r in rows) / n,
        "complete_support_at_10": sum(float(r["metrics"]["complete_support_at_10"]) for r in rows) / n,
        "complete_evidence_recall": sum(float(r["metrics"]["complete_recall"]) for r in rows) / n,
        "exact_citation_accuracy": sum(float(r["metrics"]["exact_citation"]) for r in rows) / n,
        "historical_path_exact_match": sum(float(r["metrics"]["path_exact"]) for r in rows) / n,
    }


def compute_track3_macro_metrics(
    ranking_rows: Sequence[Mapping[str, Any]],
) -> dict[str, dict[str, float | int | None]]:
    """Compute ``all_queries`` and ``answerable_only`` macro IR averages from ranking rows."""
    answerable = [
        r
        for r in ranking_rows
        if not bool(r.get("gold_abstain", False)) and bool(r.get("expected_ids"))
    ]
    return {
        "all_queries": _macro_average_ranking_rows(ranking_rows),
        "answerable_only": _macro_average_ranking_rows(answerable),
    }


def recompute_track3_metrics_from_rankings(rankings_path: str | Path) -> dict[str, Any]:
    """Validate ``rankings.jsonl`` closed schema and independently recompute every Track 3 IR metric."""
    path = Path(rankings_path)
    raw_bytes = path.read_bytes()
    rows: list[dict[str, Any]] = []
    seen_qids: set[str] = set()
    for line_no, raw_line in enumerate(raw_bytes.decode("utf-8").splitlines(), start=1):
        line = raw_line.strip()
        if not line:
            continue
        parsed = json.loads(line)
        row = _validate_track3_ranking_row(parsed)
        qid = str(row["query_id"])
        if qid in seen_qids:
            raise ValueError(f"duplicate query_id in rankings.jsonl on line {line_no}: {qid!r}")
        seen_qids.add(qid)
        recomputed = build_track3_ranking_row(
            query_id=row["query_id"],
            scope=row["scope"],
            gold_abstain=row["gold_abstain"],
            expected_ids=row["expected_ids"],
            gold_path=row["gold_path"],
            raw_candidate_ids=row["raw_candidate_ids"],
            retrieved_ids=row["retrieved_ids"],
            cited_ids=row["cited_ids"],
            scope_observation=row["scope_observation"],
            latency_ms=row["latency_ms"],
            cutoff_k=row["cutoff_k"],
        )
        for mk in _TRACK3_RANKING_METRIC_KEYS:
            if abs(float(row["metrics"][mk]) - float(recomputed["metrics"][mk])) > 1e-12:
                raise ValueError(
                    f"rankings.jsonl line {line_no} ({row['query_id']}) metric drift on {mk}: "
                    f"stored={row['metrics'][mk]} recomputed={recomputed['metrics'][mk]}"
                )
        rows.append(recomputed)

    macro = compute_track3_macro_metrics(rows)
    scope_agg = aggregate_scope_observations(
        [r["scope_observation"] for r in rows],
        default_mode="unavailable",
    )
    return {
        "rows": len(rows),
        "sha256": hashlib.sha256(raw_bytes).hexdigest(),
        "max_returned_candidates": max((len(r["retrieved_ids"]) for r in rows), default=0),
        "all_queries": macro["all_queries"],
        "answerable_only": macro["answerable_only"],
        "scope_observation": scope_agg,
    }


def complete_evidence_recall(
    retrieved_ids: Sequence[str] | set[str],
    required_ids: Sequence[str] | set[str],
) -> float:
    """Return 1.0 iff every required evidence ID is present in ``retrieved_ids``."""
    required = set(required_ids)
    if not required:
        return 1.0
    return 1.0 if required.issubset(set(retrieved_ids)) else 0.0


def exact_citation_accuracy(
    cited_ids: Sequence[str] | set[str],
    expected_ids: Sequence[str] | set[str],
) -> float:
    """Return 1.0 iff ``cited_ids`` matches ``expected_ids`` as a set."""
    return 1.0 if set(cited_ids) == set(expected_ids) else 0.0


def abstention_precision(
    predicted_abstain: Sequence[bool], gold_abstain: Sequence[bool]
) -> float:
    """Return abstention precision (0.0 when no abstentions are predicted)."""
    tp = sum(
        1 for pred, gold in zip(predicted_abstain, gold_abstain, strict=True) if pred and gold
    )
    fp = sum(
        1
        for pred, gold in zip(predicted_abstain, gold_abstain, strict=True)
        if pred and not gold
    )
    denom = tp + fp
    return tp / denom if denom > 0 else 0.0


def abstention_recall(
    predicted_abstain: Sequence[bool], gold_abstain: Sequence[bool]
) -> float:
    """Return abstention recall (0.0 when no gold abstentions exist)."""
    tp = sum(
        1 for pred, gold in zip(predicted_abstain, gold_abstain, strict=True) if pred and gold
    )
    fn = sum(
        1
        for pred, gold in zip(predicted_abstain, gold_abstain, strict=True)
        if not pred and gold
    )
    denom = tp + fn
    return tp / denom if denom > 0 else 0.0


def abstention_f1(
    predicted_abstain: Sequence[bool], gold_abstain: Sequence[bool]
) -> float:
    """Return harmonic mean of abstention precision and recall."""
    prec = abstention_precision(predicted_abstain, gold_abstain)
    rec = abstention_recall(predicted_abstain, gold_abstain)
    return (2.0 * prec * rec / (prec + rec)) if (prec + rec) > 0 else 0.0


def historical_path_exact_match(
    predicted_path: Sequence[str], gold_path: Sequence[str]
) -> float:
    """Return 1.0 iff the ordered historical revision/edge path matches ``gold_path``."""
    return 1.0 if list(predicted_path) == list(gold_path) else 0.0


def scope_isolation_violations(
    returned_scopes: Sequence[str], allowed_scope: str
) -> int:
    """Count returned items whose scope differs from ``allowed_scope``."""
    return sum(1 for scope in returned_scopes if scope != allowed_scope)


_UNKNOWN_SCOPE_SENTINEL = "__unknown_scope__"
SCOPE_OBSERVATION_MODES = frozenset(
    {
        "native_scope_constrained",
        "adapter_post_filtered",
        "driver_post_filtered",
        "unavailable",
    }
)


def _node_scope_value(node: Mapping[str, Any]) -> str | None:
    raw_scope = node.get("scope")
    if raw_scope is None:
        props = node.get("properties")
        if isinstance(props, Mapping):
            raw_scope = props.get("scope")
    return str(raw_scope) if raw_scope is not None else None


def count_raw_scope_violations(
    candidate_ids: Sequence[str],
    node_by_id: Mapping[str, Mapping[str, Any]],
    allowed_scope: str | None,
) -> int:
    """Count raw out-of-scope mismatches and unknown candidate IDs before any post-filtering."""
    if allowed_scope is None:
        return 0
    expected = str(allowed_scope)
    violations = 0
    for lid in candidate_ids:
        sid = str(lid)
        node = node_by_id.get(sid)
        if node is None:
            violations += 1
            continue
        raw_scope = _node_scope_value(node)
        actual_scope = raw_scope if raw_scope is not None else _UNKNOWN_SCOPE_SENTINEL
        if actual_scope != expected:
            violations += 1
    return violations


def _is_valid_nonneg_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool) and val >= 0


def summarize_scope_observation(
    *,
    mode: str,
    raw_candidate_ids: Sequence[str] | None,
    final_candidate_ids: Sequence[str],
    node_by_id: Mapping[str, Mapping[str, Any]],
    allowed_scope: str | None,
    post_filter_dropped_foreign_count: int | None = None,
    unmappable_passage_count: int | None = 0,
    ambiguous_body_matches: int | None = 0,
    missing_scope_defaulted_count: int | None = 0,
) -> dict[str, Any]:
    """Build a structured per-query ``ScopeObservation`` distinguishing native, post-filtered, and unavailable paths."""
    if mode not in SCOPE_OBSERVATION_MODES:
        raise ValueError(f"unsupported scope observation mode: {mode!r}")
    final_count = len(final_candidate_ids)
    counters_invalid = (
        (post_filter_dropped_foreign_count is not None and not _is_valid_nonneg_int(post_filter_dropped_foreign_count))
        or not _is_valid_nonneg_int(unmappable_passage_count)
        or not _is_valid_nonneg_int(ambiguous_body_matches)
        or not _is_valid_nonneg_int(missing_scope_defaulted_count)
    )
    if mode == "unavailable" or raw_candidate_ids is None or counters_invalid:
        return {
            "mode": "unavailable",
            "raw_candidate_count": None,
            "final_candidate_count": final_count,
            "raw_scope_violations": None,
            "post_filter_dropped_foreign_count": None,
            "unknown_candidate_count": None,
            "unmappable_passage_count": None,
            "ambiguous_body_matches": None,
            "missing_scope_defaulted_count": None,
            "scope_observation_complete": False,
        }

    expected = str(allowed_scope) if allowed_scope is not None else None
    raw_foreign = 0
    unknown_count = 0
    for lid in raw_candidate_ids:
        sid = str(lid)
        node = node_by_id.get(sid)
        if node is None:
            unknown_count += 1
            continue
        if expected is not None:
            actual_scope = _node_scope_value(node)
            if actual_scope is None:
                unknown_count += 1
            elif actual_scope != expected:
                raw_foreign += 1

    raw_violations = (raw_foreign + unknown_count) if expected is not None else 0
    if post_filter_dropped_foreign_count is None:
        if expected is not None:
            final_foreign = 0
            for lid in final_candidate_ids:
                node = node_by_id.get(str(lid))
                if node is not None:
                    actual_scope = _node_scope_value(node)
                    if actual_scope is not None and actual_scope != expected:
                        final_foreign += 1
            dropped_foreign = max(0, raw_foreign - final_foreign)
        else:
            dropped_foreign = 0
    else:
        dropped_foreign = int(post_filter_dropped_foreign_count)

    return {
        "mode": mode,
        "raw_candidate_count": len(raw_candidate_ids),
        "final_candidate_count": final_count,
        "raw_scope_violations": raw_violations,
        "post_filter_dropped_foreign_count": dropped_foreign,
        "unknown_candidate_count": unknown_count,
        "unmappable_passage_count": int(unmappable_passage_count),
        "ambiguous_body_matches": int(ambiguous_body_matches),
        "missing_scope_defaulted_count": int(missing_scope_defaulted_count),
        "scope_observation_complete": True,
    }


def aggregate_scope_observations(
    observations: Sequence[Mapping[str, Any]],
    *,
    default_mode: str,
) -> dict[str, Any]:
    """Aggregate per-query ``ScopeObservation`` records without ever coercing unavailable observations to zero."""
    if not observations:
        return {
            "mode": default_mode,
            "queries_observed": 0,
            "raw_candidate_count": 0,
            "final_candidate_count": 0,
            "raw_scope_violations_total": 0,
            "post_filter_dropped_foreign_count": 0,
            "unknown_candidate_count": 0,
            "unmappable_passage_count": 0,
            "ambiguous_body_matches": 0,
            "missing_scope_defaulted_count": 0,
            "scope_observation_complete": True,
        }
    complete = all(
        bool(obs.get("scope_observation_complete"))
        and obs.get("raw_scope_violations") is not None
        for obs in observations
    )
    modes = {str(obs.get("mode", "unavailable")) for obs in observations}
    resolved_mode = next(iter(modes)) if len(modes) == 1 else default_mode
    final_total = sum(int(obs.get("final_candidate_count", 0) or 0) for obs in observations)
    if not complete:
        return {
            "mode": "unavailable" if modes == {"unavailable"} else resolved_mode,
            "queries_observed": len(observations),
            "raw_candidate_count": None,
            "final_candidate_count": final_total,
            "raw_scope_violations_total": None,
            "post_filter_dropped_foreign_count": None,
            "unknown_candidate_count": None,
            "unmappable_passage_count": None,
            "ambiguous_body_matches": None,
            "missing_scope_defaulted_count": None,
            "scope_observation_complete": False,
        }
    return {
        "mode": resolved_mode,
        "queries_observed": len(observations),
        "raw_candidate_count": sum(int(obs.get("raw_candidate_count", 0) or 0) for obs in observations),
        "final_candidate_count": final_total,
        "raw_scope_violations_total": sum(
            int(obs.get("raw_scope_violations", 0) or 0) for obs in observations
        ),
        "post_filter_dropped_foreign_count": sum(
            int(obs.get("post_filter_dropped_foreign_count", 0) or 0) for obs in observations
        ),
        "unknown_candidate_count": sum(
            int(obs.get("unknown_candidate_count", 0) or 0) for obs in observations
        ),
        "unmappable_passage_count": sum(
            int(obs.get("unmappable_passage_count", 0) or 0) for obs in observations
        ),
        "ambiguous_body_matches": sum(
            int(obs.get("ambiguous_body_matches", 0) or 0) for obs in observations
        ),
        "missing_scope_defaulted_count": sum(
            int(obs.get("missing_scope_defaulted_count", 0) or 0) for obs in observations
        ),
        "scope_observation_complete": True,
    }


_TOKEN_RE = re.compile(r"[a-z0-9]+")


def token_f1(prediction: str, gold: str) -> float:
    """Compute bag-of-tokens F1 between ``prediction`` and ``gold``."""
    pred_toks = _TOKEN_RE.findall(prediction.lower())
    gold_toks = _TOKEN_RE.findall(gold.lower())
    if not pred_toks and not gold_toks:
        return 1.0
    if not pred_toks or not gold_toks:
        return 0.0
    pred_counts: dict[str, int] = {}
    for tok in pred_toks:
        pred_counts[tok] = pred_counts.get(tok, 0) + 1
    gold_counts: dict[str, int] = {}
    for tok in gold_toks:
        gold_counts[tok] = gold_counts.get(tok, 0) + 1
    overlap = sum(min(pred_counts[tok], gold_counts.get(tok, 0)) for tok in pred_counts)
    if overlap == 0:
        return 0.0
    prec = overlap / len(pred_toks)
    rec = overlap / len(gold_toks)
    return 2.0 * prec * rec / (prec + rec)


def filter_output_metrics(
    metrics: dict[str, Any], context: dict[str, Any] | None
) -> dict[str, Any]:
    """Filter ``metrics`` to ``context['output_metrics']`` when provided as a non-empty list."""
    if isinstance(context, dict):
        requested = context.get("output_metrics")
        if isinstance(requested, list) and requested:
            return {k: metrics[k] for k in requested if k in metrics}
    return metrics
