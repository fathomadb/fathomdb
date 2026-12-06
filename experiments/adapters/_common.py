"""Shared adapter substrate for Slice 20 competitive benchmarks."""

from __future__ import annotations

import json
import os
import re
import resource
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from experiments import competitive_runner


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


class CheckpointStore:
    """Fsynced JSONL per-item progress store for resumable benchmark adapters."""

    def __init__(
        self, checkpoint_root: str | Path, filename: str = "checkpoints.jsonl"
    ) -> None:
        if checkpoint_root is None:
            raise ValueError("checkpoint_root must not be None")
        self.root = Path(checkpoint_root)
        self.root.mkdir(parents=True, exist_ok=True)
        self.path = self.root / filename
        self._items: dict[str, dict[str, Any]] = {}
        self._load()

    def _load(self) -> None:
        if not self.path.is_file():
            return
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
        """Return cumulative cost, token, and tool-call totals across all items."""
        return {
            "completed": len(self._items),
            "cost_usd": sum(float(e.get("cost_usd", 0.0)) for e in self._items.values()),
            "prompt_tokens": sum(
                int(e.get("prompt_tokens", 0)) for e in self._items.values()
            ),
            "completion_tokens": sum(
                int(e.get("completion_tokens", 0)) for e in self._items.values()
            ),
            "total_tokens": sum(
                int(e.get("total_tokens", 0)) for e in self._items.values()
            ),
            "tool_calls": sum(
                int(e.get("tool_calls", 0)) for e in self._items.values()
            ),
        }


class ReaderJudgeClient:
    """Budget-enforcing reader and judge client with $0 deterministic dry-run mode."""

    def __init__(self, budget: dict[str, Any] | None = None) -> None:
        cfg = budget or {}
        self.cap_usd = float(
            cfg.get("cap_usd", competitive_runner.DEFAULT_LLM_BUDGET_CAP_USD)
        )
        self.model = str(
            cfg.get("reader_judge_model", competitive_runner.PINNED_READER_JUDGE_MODEL)
        )
        self.dry_run = bool(cfg.get("dry_run", True))
        competitive_runner.validate_llm_budget(
            0.0, cap_usd=self.cap_usd, model=self.model
        )
        self.spent_usd = 0.0
        self.prompt_tokens = 0
        self.completion_tokens = 0
        self.total_tokens = 0
        self.calls = 0

    def _check_budget(self, additional_usd: float = 0.0) -> None:
        if self.dry_run and additional_usd > 0.0:
            raise ValueError("dry_run_budget_violation: non-zero spend in dry_run mode")
        competitive_runner.validate_llm_budget(
            self.spent_usd + additional_usd, cap_usd=self.cap_usd, model=self.model
        )

    def answer(
        self,
        query: str,
        evidence: Sequence[dict[str, Any] | str],
        *,
        item_id: str | None = None,
    ) -> dict[str, Any]:
        """Generate an answer grounded in retrieved evidence, or abstain if empty."""
        self._check_budget(0.0)
        self.calls += 1
        if self.dry_run:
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
                "total_tokens": 0,
                "model": self.model,
                "dry_run": True,
            }
        raise RuntimeError(
            "live ReaderJudgeClient calls require dry_run=False with configured Gemini API access"
        )

    def judge(
        self,
        query: str,
        answer: str,
        gold: str | dict[str, Any],
        *,
        item_id: str | None = None,
    ) -> dict[str, Any]:
        """Judge an answer against gold reference under the enforced budget."""
        self._check_budget(0.0)
        self.calls += 1
        if self.dry_run:
            gold_text = (
                str(gold.get("answer", ""))
                if isinstance(gold, dict)
                else str(gold)
            )
            abstained = answer.strip() == "INSUFFICIENT_EVIDENCE"
            gold_abstain = gold_text.strip() in {"", "INSUFFICIENT_EVIDENCE", "ABSTAIN"}
            correct = abstained == gold_abstain
            return {
                "correct": correct,
                "grounded": not abstained or gold_abstain,
                "attributed": not abstained or gold_abstain,
                "temporal_correct": correct,
                "cost_usd": 0.0,
                "prompt_tokens": 0,
                "completion_tokens": 0,
                "total_tokens": 0,
                "model": self.model,
                "dry_run": True,
            }
        raise RuntimeError(
            "live ReaderJudgeClient calls require dry_run=False with configured Gemini API access"
        )

    def usage_summary(self) -> dict[str, float | int]:
        """Return cumulative spend and token usage for this client."""
        return {
            "cost_usd": self.spent_usd,
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "total_tokens": self.total_tokens,
            "calls": self.calls,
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
