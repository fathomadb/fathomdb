"""Shared adapter substrate for Slice 20 competitive benchmarks."""

from __future__ import annotations

import hashlib
import json
import math
import os
import re
import resource
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from experiments import _lib, competitive_runner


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
        self._items: dict[str, dict[str, Any]] = {}
        self._spend_entries: list[dict[str, Any]] = []
        self.identity: dict[str, Any] | None = None
        self._load()
        if identity is not None:
            self._bind_identity(identity)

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
        if self.spend_ledger_path.is_file():
            for raw_line in self.spend_ledger_path.read_text(encoding="utf-8").splitlines():
                line = raw_line.strip()
                if not line:
                    continue
                try:
                    entry = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if isinstance(entry, dict):
                    self._spend_entries.append(entry)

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

    def record_spend(
        self,
        *,
        item_id: str | None,
        stage: str,
        cost_usd: float,
        prompt_tokens: int,
        completion_tokens: int,
        total_tokens: int | None = None,
        model: str | None = None,
    ) -> dict[str, Any]:
        """Durably append and fsync one billed LLM call to the checkpoint spend ledger."""
        computed_total = (
            int(total_tokens)
            if total_tokens is not None
            else int(prompt_tokens) + int(completion_tokens)
        )
        entry: dict[str, Any] = {
            "item_id": str(item_id) if item_id is not None else None,
            "stage": str(stage),
            "cost_usd": float(cost_usd),
            "prompt_tokens": int(prompt_tokens),
            "completion_tokens": int(completion_tokens),
            "total_tokens": computed_total,
            "model": str(model) if model is not None else None,
        }
        with self.spend_ledger_path.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps(entry, allow_nan=False) + "\n")
            handle.flush()
            os.fsync(handle.fileno())
        self._spend_entries.append(entry)
        return entry

    def spend_totals(self) -> dict[str, float | int]:
        """Return cumulative billed spend and tokens recorded directly in the spend ledger."""
        return {
            "calls": len(self._spend_entries),
            "cost_usd": sum(float(e.get("cost_usd", 0.0)) for e in self._spend_entries),
            "prompt_tokens": sum(int(e.get("prompt_tokens", 0)) for e in self._spend_entries),
            "completion_tokens": sum(
                int(e.get("completion_tokens", 0)) for e in self._spend_entries
            ),
            "total_tokens": sum(int(e.get("total_tokens", 0)) for e in self._spend_entries),
        }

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
        """Return cumulative cost, token, and tool-call totals including interrupted billed calls."""
        ledger_item_ids = {
            str(e["item_id"])
            for e in self._spend_entries
            if isinstance(e.get("item_id"), str) and e["item_id"]
        }
        ledger = self.spend_totals()
        untracked_items = [
            e for k, e in self._items.items() if k not in ledger_item_ids
        ]
        return {
            "completed": len(self._items),
            "cost_usd": float(ledger["cost_usd"])
            + sum(float(e.get("cost_usd", 0.0)) for e in untracked_items),
            "prompt_tokens": int(ledger["prompt_tokens"])
            + sum(int(e.get("prompt_tokens", 0)) for e in untracked_items),
            "completion_tokens": int(ledger["completion_tokens"])
            + sum(int(e.get("completion_tokens", 0)) for e in untracked_items),
            "total_tokens": int(ledger["total_tokens"])
            + sum(int(e.get("total_tokens", 0)) for e in untracked_items),
            "tool_calls": sum(
                int(e.get("tool_calls", 0)) for e in self._items.values()
            ),
        }


class BudgetExceededError(RuntimeError):
    """Raised when cumulative LLM spend would exceed the configured budget cap."""


_INPUT_USD_PER_1M = 2.50
_OUTPUT_USD_PER_1M = 10.00
DEFAULT_ANSWER_MAX_OUTPUT_TOKENS = 1024
DEFAULT_JUDGE_MAX_OUTPUT_TOKENS = 512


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
        self._checkpoint_store: CheckpointStore | None = None
        if checkpoint_store is not None:
            self.attach_checkpoint_store(checkpoint_store)

    def attach_checkpoint_store(self, store: CheckpointStore) -> None:
        """Bind a ``CheckpointStore`` for durable spend persistence and resume restoration."""
        self._checkpoint_store = store
        if not self.dry_run:
            prior = store.totals()
            prior_cost = float(prior.get("cost_usd", 0.0))
            if prior_cost > self.spent_usd:
                self.spent_usd = prior_cost
                self.prompt_tokens = max(self.prompt_tokens, int(prior.get("prompt_tokens", 0)))
                self.completion_tokens = max(
                    self.completion_tokens, int(prior.get("completion_tokens", 0))
                )
                self.total_tokens = max(self.total_tokens, int(prior.get("total_tokens", 0)))
            self._check_budget(0.0)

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
        self,
        response: Any,
        prompt_text: str,
        raw_output: str,
        *,
        item_id: str | None = None,
        stage: str = "call",
    ) -> tuple[int, int, float]:
        usage = getattr(response, "usage_metadata", None)
        p_tok = getattr(usage, "prompt_token_count", None)
        c_tok = getattr(usage, "candidates_token_count", None)
        prompt_tokens = int(p_tok) if p_tok is not None else _estimate_tokens(prompt_text)
        completion_tokens = (
            int(c_tok) if c_tok is not None else _estimate_tokens(raw_output)
        )
        call_cost = _compute_cost_usd(prompt_tokens, completion_tokens)
        self.spent_usd += call_cost
        self.prompt_tokens += prompt_tokens
        self.completion_tokens += completion_tokens
        self.total_tokens += prompt_tokens + completion_tokens
        if self._checkpoint_store is not None:
            self._checkpoint_store.record_spend(
                item_id=item_id,
                stage=stage,
                cost_usd=call_cost,
                prompt_tokens=prompt_tokens,
                completion_tokens=completion_tokens,
                total_tokens=prompt_tokens + completion_tokens,
                model=self.model,
            )
        if self.spent_usd > self.cap_usd:
            raise BudgetExceededError(
                f"LLM spend {self.spent_usd:.6f} exceeds cap {self.cap_usd:.2f}"
            )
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
        est_worst_case_cost = _compute_cost_usd(_estimate_tokens(prompt), max_out)
        self._check_budget(est_worst_case_cost)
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
        prompt_tokens, completion_tokens, call_cost = self._record_live_usage(
            response, prompt, raw_text, item_id=item_id, stage="answer"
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
        evidence: Sequence[dict[str, Any] | str] | None = None,
        cited_ids: Sequence[str] | None = None,
    ) -> dict[str, Any]:
        """Judge an answer against gold reference, evidence, and citations under the enforced budget."""
        self._check_budget(0.0)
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
                ev_items = _extract_evidence_items(evidence) if evidence is not None else []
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
                "total_tokens": 0,
                "model": self.model,
                "dry_run": True,
            }

        client = self._ensure_genai_client()
        gold_payload = json.dumps(gold, sort_keys=True) if isinstance(gold, dict) else str(gold)
        evidence_blocks: list[str] = []
        if evidence is not None:
            for doc_id, text, rev in _extract_evidence_items(evidence):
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
        est_worst_case_cost = _compute_cost_usd(_estimate_tokens(prompt), max_out)
        self._check_budget(est_worst_case_cost)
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
        prompt_tokens, completion_tokens, call_cost = self._record_live_usage(
            response, prompt, raw_text, item_id=item_id, stage="judge"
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


def recall_at_k(
    retrieved_ids: Sequence[str],
    relevant_ids: Sequence[str] | set[str],
    k: int = 10,
) -> float:
    """Return fractional Recall@k: ``|relevant ∩ retrieved[:k]| / |relevant|``."""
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
    """Return standard binary nDCG@k with ``log2(i + 2)`` rank discount."""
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
    """Return ``1 / rank`` (1-indexed) of the first relevant result within cutoff, else ``0.0``."""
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
    """Return 1.0 iff all required evidence IDs appear in ``retrieved_ids[:k]``."""
    required = {str(x) for x in required_ids}
    cutoff = max(0, int(k))
    if not required:
        return 1.0 if not retrieved_ids[:cutoff] else 0.0
    if cutoff == 0:
        return 0.0
    top_k = {str(x) for x in retrieved_ids[:cutoff]}
    return 1.0 if required.issubset(top_k) else 0.0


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
        raw_scope = node.get("scope")
        if raw_scope is None:
            props = node.get("properties")
            if isinstance(props, Mapping):
                raw_scope = props.get("scope")
        actual_scope = str(raw_scope) if raw_scope is not None else _UNKNOWN_SCOPE_SENTINEL
        if actual_scope != expected:
            violations += 1
    return violations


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
