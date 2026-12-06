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


class BudgetExceededError(RuntimeError):
    """Raised when cumulative LLM spend would exceed the configured budget cap."""


_INPUT_USD_PER_1M = 2.50
_OUTPUT_USD_PER_1M = 10.00


def _estimate_tokens(text: str) -> int:
    return max(1, (len(text) + 3) // 4)


def _compute_cost_usd(prompt_tokens: int, completion_tokens: int) -> float:
    return (
        (max(0, prompt_tokens) / 1_000_000.0) * _INPUT_USD_PER_1M
        + (max(0, completion_tokens) / 1_000_000.0) * _OUTPUT_USD_PER_1M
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
        initial_spent = float(cfg.get("spent_usd", 0.0))
        competitive_runner.validate_llm_budget(
            initial_spent, cap_usd=self.cap_usd, model=self.model
        )
        self.spent_usd = initial_spent
        self.prompt_tokens = int(cfg.get("prompt_tokens", 0))
        self.completion_tokens = int(cfg.get("completion_tokens", 0))
        self.total_tokens = int(cfg.get("total_tokens", 0))
        self.calls = 0
        self._genai_client: Any = None

    def _check_budget(self, additional_usd: float = 0.0) -> None:
        if self.dry_run and additional_usd > 0.0:
            raise ValueError("dry_run_budget_violation: non-zero spend in dry_run mode")
        if self.spent_usd + additional_usd > self.cap_usd:
            raise BudgetExceededError(
                f"LLM spend {self.spent_usd + additional_usd:.6f} exceeds cap {self.cap_usd:.2f}"
            )
        competitive_runner.validate_llm_budget(
            self.spent_usd + additional_usd, cap_usd=self.cap_usd, model=self.model
        )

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

    def _record_live_usage(
        self, response: Any, prompt_text: str, raw_output: str
    ) -> tuple[int, int, float]:
        usage = getattr(response, "usage_metadata", None)
        p_tok = getattr(usage, "prompt_token_count", None)
        c_tok = getattr(usage, "candidates_token_count", None)
        prompt_tokens = int(p_tok) if p_tok is not None else _estimate_tokens(prompt_text)
        completion_tokens = (
            int(c_tok) if c_tok is not None else _estimate_tokens(raw_output)
        )
        call_cost = _compute_cost_usd(prompt_tokens, completion_tokens)
        if self.spent_usd + call_cost > self.cap_usd:
            self.spent_usd += call_cost
            raise BudgetExceededError(
                f"LLM spend {self.spent_usd:.6f} exceeds cap {self.cap_usd:.2f}"
            )
        self.spent_usd += call_cost
        self.prompt_tokens += prompt_tokens
        self.completion_tokens += completion_tokens
        self.total_tokens += prompt_tokens + completion_tokens
        competitive_runner.validate_llm_budget(
            self.spent_usd, cap_usd=self.cap_usd, model=self.model
        )
        return prompt_tokens, completion_tokens, call_cost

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
                "total_tokens": 0,
                "model": self.model,
                "dry_run": True,
            }

        client = self._ensure_genai_client()
        evidence_blocks: list[str] = []
        for idx, item in enumerate(evidence):
            if isinstance(item, dict):
                doc_id = str(item.get("id") or item.get("doc_id") or f"ev-{idx}")
                text = str(item.get("body") or item.get("text") or "")
                rev = str(item.get("revision_id") or "")
                header = f"[{doc_id}]" + (f" (rev={rev})" if rev else "")
                evidence_blocks.append(f"{header} {text}")
            else:
                evidence_blocks.append(f"[ev-{idx}] {item}")
        prompt = (
            "Answer the query using ONLY the provided evidence. "
            "If the evidence is insufficient, set abstained=true, answer='INSUFFICIENT_EVIDENCE', and cited_ids=[]. "
            "Return JSON with keys: answer (string), cited_ids (array of string doc IDs), abstained (boolean).\n\n"
            f"Query ({item_id or 'q'}): {query}\n\n"
            "Evidence:\n" + ("\n".join(evidence_blocks) if evidence_blocks else "(none)")
        )
        est_prompt_cost = _compute_cost_usd(_estimate_tokens(prompt), 0)
        self._check_budget(est_prompt_cost)
        self.calls += 1
        response = client.models.generate_content(
            model=self._api_model_name(),
            contents=prompt,
            config={"response_mime_type": "application/json", "temperature": 0.0},
        )
        raw_text = str(getattr(response, "text", "") or "")
        prompt_tokens, completion_tokens, call_cost = self._record_live_usage(
            response, prompt, raw_text
        )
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
            "cost_usd": call_cost,
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens + completion_tokens,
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
    ) -> dict[str, Any]:
        """Judge an answer against gold reference under the enforced budget."""
        self._check_budget(0.0)
        if self.dry_run:
            self.calls += 1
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

        client = self._ensure_genai_client()
        gold_payload = json.dumps(gold, sort_keys=True) if isinstance(gold, dict) else str(gold)
        prompt = (
            "Evaluate the candidate answer against the gold reference. "
            "Return JSON with boolean keys: correct, grounded, attributed, temporal_correct.\n\n"
            f"Query ({item_id or 'q'}): {query}\n"
            f"Candidate answer: {answer}\n"
            f"Gold reference: {gold_payload}\n"
        )
        est_prompt_cost = _compute_cost_usd(_estimate_tokens(prompt), 0)
        self._check_budget(est_prompt_cost)
        self.calls += 1
        response = client.models.generate_content(
            model=self._api_model_name(),
            contents=prompt,
            config={"response_mime_type": "application/json", "temperature": 0.0},
        )
        raw_text = str(getattr(response, "text", "") or "")
        prompt_tokens, completion_tokens, call_cost = self._record_live_usage(
            response, prompt, raw_text
        )
        parsed = _parse_json_object(raw_text) or {}
        correct = bool(parsed.get("correct", False))
        return {
            "correct": correct,
            "grounded": bool(parsed.get("grounded", False)),
            "attributed": bool(parsed.get("attributed", False)),
            "temporal_correct": bool(parsed.get("temporal_correct", correct)),
            "cost_usd": call_cost,
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens + completion_tokens,
            "model": self.model,
            "dry_run": False,
        }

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
