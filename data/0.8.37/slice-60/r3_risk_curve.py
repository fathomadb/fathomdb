"""R3 risk/coverage caller-policy calibration and held-out evaluation (Slice 60B-2)."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import tempfile
import time
from collections.abc import Sequence
from pathlib import Path
from typing import Any, TypeGuard

from fathomdb import CeWindowOptions, Engine, SearchFilter
from scipy import stats

from experiments.adapters._common import peak_rss_mib
from experiments.slice60_checkpoints import load_owned_native_receipt

LOCKED_DEV_PATH = Path(
    "/mnt/data/worktrees/fathomdb-0.8.37/data/0.8.37/slice-20/inputs/locked-v1/development.jsonl"
)
LOCKED_DEV_SHA256 = "849b71ee1b0db9793a617df935cfab6e351c087f2b68b5f6eaaa3061c8562aa1"
LOCKED_HELDOUT_PATH = Path(
    "/mnt/data/worktrees/fathomdb-0.8.37/data/0.8.37/slice-20/inputs/locked-v1/heldout.jsonl"
)
LOCKED_HELDOUT_SHA256 = "39508033113b914507d60075010f347bcf149d74b0d830856c6462847a08f435"


def _is_valid_score(score: float | None) -> TypeGuard[float]:
    return score is not None and not isinstance(score, bool) and math.isfinite(float(score))


def calibrate_recall_threshold(
    positive_scores: Sequence[float | None],
    *,
    target_recall: float = 0.95,
) -> dict[str, Any]:
    """Calibrate the highest threshold accepting >= ``target_recall`` of development positives.

    Missing or non-finite scores count strictly as non-acceptance in the full denominator.
    Ties at the threshold are accepted together (``score >= threshold``).
    """
    n_total = len(positive_scores)
    if n_total == 0:
        return {
            "feasible": False,
            "threshold": None,
            "achieved_recall": 0.0,
            "target_recall": target_recall,
            "accepted_count": 0,
            "scoreable_count": 0,
            "total_positives": 0,
            "scoreable_fraction": 0.0,
        }

    valid_scores = sorted(float(s) for s in positive_scores if _is_valid_score(s))
    scoreable_count = len(valid_scores)
    scoreable_fraction = scoreable_count / n_total
    required_accepts = math.ceil(target_recall * n_total - 1e-12)
    if scoreable_count < required_accepts:
        return {
            "feasible": False,
            "threshold": None,
            "achieved_recall": scoreable_fraction,
            "target_recall": target_recall,
            "accepted_count": scoreable_count,
            "scoreable_count": scoreable_count,
            "total_positives": n_total,
            "scoreable_fraction": scoreable_fraction,
        }

    # Check unique observed scores from highest to lowest; pick highest achieving >= target_recall.
    chosen: float | None = None
    chosen_accepted = 0
    for candidate in sorted(set(valid_scores), reverse=True):
        accepted = sum(1 for s in valid_scores if s >= candidate)
        if accepted >= required_accepts:
            chosen = candidate
            chosen_accepted = accepted
            break

    return {
        "feasible": chosen is not None,
        "threshold": chosen,
        "achieved_recall": chosen_accepted / n_total if chosen is not None else 0.0,
        "target_recall": target_recall,
        "accepted_count": chosen_accepted,
        "scoreable_count": scoreable_count,
        "total_positives": n_total,
        "scoreable_fraction": scoreable_fraction,
    }


def _cp_interval(k: int, n: int, *, confidence_level: float = 0.95) -> tuple[float, float]:
    """Exact two-sided Clopper-Pearson interval (each tail error = (1 - confidence_level) / 2)."""
    if n <= 0:
        return (0.0, 1.0)
    ci = stats.binomtest(k, n).proportion_ci(
        confidence_level=confidence_level, method="exact"
    )
    return (float(ci.low), float(ci.high))


def clopper_pearson_paired_delta_far(
    control_accepted_neg: Sequence[bool],
    candidate_accepted_neg: Sequence[bool],
    *,
    margin: float = 0.03,
) -> dict[str, Any]:
    """Evaluate paired held-out delta_FAR with exact Clopper-Pearson conservative bounds.

    Per ``gate-2/manifests/acceptance.json``:
    - ``upper_delta = CP_upper(p01, error=0.025) - CP_lower(p10, error=0.025)``
    - ``lower_delta = CP_lower(p01, error=0.025) - CP_upper(p10, error=0.025)``
    - ``PASS`` iff ``upper_delta <= margin``
    - ``UNMET`` iff ``lower_delta > margin``
    - ``INCONCLUSIVE`` otherwise
    """
    if len(control_accepted_neg) != len(candidate_accepted_neg):
        raise ValueError("control and candidate negative-acceptance vectors must have equal length")
    n = len(control_accepted_neg)
    if n == 0:
        raise ValueError("at least one held-out negative is required")

    k01 = sum(
        1
        for c, t in zip(control_accepted_neg, candidate_accepted_neg, strict=True)
        if (not c) and t
    )
    k10 = sum(
        1
        for c, t in zip(control_accepted_neg, candidate_accepted_neg, strict=True)
        if c and (not t)
    )
    k11 = sum(
        1
        for c, t in zip(control_accepted_neg, candidate_accepted_neg, strict=True)
        if c and t
    )
    k00 = n - k01 - k10 - k11

    far_control = (k11 + k10) / n
    far_candidate = (k11 + k01) / n
    delta_far = far_candidate - far_control

    p01_low, p01_high = _cp_interval(k01, n, confidence_level=0.95)
    p10_low, p10_high = _cp_interval(k10, n, confidence_level=0.95)
    upper_delta = p01_high - p10_low
    lower_delta = p01_low - p10_high

    if upper_delta <= margin:
        verdict = "PASS"
    elif lower_delta > margin:
        verdict = "UNMET"
    else:
        verdict = "INCONCLUSIVE"

    return {
        "n_negatives": n,
        "far_control": far_control,
        "far_candidate": far_candidate,
        "delta_far": delta_far,
        "k01_candidate_only_fa": k01,
        "k10_control_only_fa": k10,
        "k11_both_fa": k11,
        "k00_both_reject": k00,
        "p01_cp_low_025": p01_low,
        "p01_cp_high_025": p01_high,
        "p10_cp_low_025": p10_low,
        "p10_cp_high_025": p10_high,
        "lower_delta": lower_delta,
        "upper_delta": upper_delta,
        "margin": margin,
        "verdict": verdict,
    }


def compute_auroc(
    labels: Sequence[bool],
    scores: Sequence[float | None],
) -> dict[str, Any]:
    """Compute exact rank-based AUROC on scoreable items with explicit scoreability diagnostics."""
    if len(labels) != len(scores):
        raise ValueError("labels and scores must have equal length")

    total_pos = sum(1 for y in labels if y)
    total_neg = len(labels) - total_pos
    pos_scores = [float(s) for y, s in zip(labels, scores, strict=True) if y and _is_valid_score(s)]
    neg_scores = [
        float(s) for y, s in zip(labels, scores, strict=True) if (not y) and _is_valid_score(s)
    ]

    scoreable_pos = len(pos_scores)
    scoreable_neg = len(neg_scores)
    scoreability = (scoreable_pos + scoreable_neg) / len(labels) if labels else 0.0

    if scoreable_pos == 0 or scoreable_neg == 0:
        return {
            "auroc": None,
            "scoreable_positives": scoreable_pos,
            "total_positives": total_pos,
            "scoreable_negatives": scoreable_neg,
            "total_negatives": total_neg,
            "scoreability_fraction": scoreability,
        }

    # Exact Mann-Whitney U with 0.5 credit for ties.
    combined = [(s, 1) for s in pos_scores] + [(s, 0) for s in neg_scores]
    combined.sort(key=lambda pair: pair[0])
    rank_sum_pos = 0.0
    idx = 0
    m = len(combined)
    while idx < m:
        j = idx
        while j + 1 < m and combined[j + 1][0] == combined[idx][0]:
            j += 1
        avg_rank = 0.5 * (idx + j) + 1.0
        pos_in_group = sum(combined[k][1] for k in range(idx, j + 1))
        rank_sum_pos += pos_in_group * avg_rank
        idx = j + 1

    u_stat = rank_sum_pos - scoreable_pos * (scoreable_pos + 1) / 2.0
    auroc = u_stat / (scoreable_pos * scoreable_neg)
    return {
        "auroc": float(auroc),
        "scoreable_positives": scoreable_pos,
        "total_positives": total_pos,
        "scoreable_negatives": scoreable_neg,
        "total_negatives": total_neg,
        "scoreability_fraction": scoreability,
    }


def _load_jsonl(path: Path, expected_sha256: str) -> list[dict[str, Any]]:
    raw = path.read_bytes()
    actual = hashlib.sha256(raw).hexdigest()
    if actual != expected_sha256:
        raise ValueError(f"digest mismatch for {path}: expected {expected_sha256}, got {actual}")
    return [json.loads(line) for line in raw.decode("utf-8").splitlines() if line.strip()]


def score_qasper_cases(
    cases: Sequence[dict[str, Any]],
    *,
    window_caps: Sequence[int],
    db_root: Path,
) -> dict[str, Any]:
    """Score per-paper QASPER cases under head-only control and candidate window policies.

    Each case runs inside its own single-paper eligible domain (per Slice 20 input-lock.json
    ``EACH_QUALITY_CASE_OWN_SOURCE_PAPER_ONLY``) using native Slice 20 ``ce_observations`` and
    ``ce_windows`` on CPU.
    """
    db_root.mkdir(parents=True, exist_ok=True)
    policies: list[tuple[str, CeWindowOptions | None]] = [("head_only", None)]
    for cap in window_caps:
        policies.append((f"win_{cap}", CeWindowOptions(max_windows=cap, max_total_pairs=cap)))
    scores_by_policy: dict[str, list[float | None]] = {name: [] for name, _ in policies}
    status_counts: dict[str, dict[str, int]] = {name: {} for name, _ in policies}
    errors_by_policy: dict[str, int] = {name: 0 for name, _ in policies}
    pairs_attempted: dict[str, int] = {name: 0 for name, _ in policies}

    wall_start = time.perf_counter()
    cpu_start = time.process_time()

    with tempfile.TemporaryDirectory(prefix="fathomdb-s60b2-", dir=str(db_root)) as tmp_dir:
        db_path = Path(tmp_dir) / "r3.sqlite"
        engine = Engine.open(str(db_path), use_default_embedder=False)
        try:
            report = engine.open_report()
            if not report.rerank_available:
                raise RuntimeError("cached pinned reranker unavailable; no download allowed")
            res_dev = report.reranker_device_resolution
            assert res_dev is not None and res_dev.effective_device.kind == "cpu"

            for idx, case in enumerate(cases):
                lid = f"case-{idx}-{case['paper_id']}"
                # Write one-paper record per case using unique kind to enforce own-paper domain.
                kind = f"paper_{idx}"
                engine.write(
                    [
                        {
                            "kind": kind,
                            "body": str(case["body"]),
                            "logical_id": lid,
                            "source_id": f"qasper:{case['paper_id']}:{case['question_id']}",
                        }
                    ]
                )
                question = str(case["question"])
                flt = SearchFilter(kind=kind)
                for policy_name, ce_win in policies:
                    try:
                        res = engine.search(
                            question,
                            filter=flt,
                            rerank_depth=1,
                            limit=1,
                            ce_observations=True,
                            ce_windows=ce_win,
                        )
                        obs = res.ce_observations
                        if obs is not None:
                            pairs_attempted[policy_name] += int(obs.unique_pairs_attempted)
                        if obs is not None and obs.per_hit:
                            hit_obs = obs.per_hit[0]
                            st = str(hit_obs.status)
                            status_counts[policy_name][st] = (
                                status_counts[policy_name].get(st, 0) + 1
                            )
                            if st == "measured" and _is_valid_score(hit_obs.raw_logit):
                                scores_by_policy[policy_name].append(float(hit_obs.raw_logit))
                            else:
                                scores_by_policy[policy_name].append(None)
                        else:
                            status_counts[policy_name]["no_candidate_hit"] = (
                                status_counts[policy_name].get("no_candidate_hit", 0) + 1
                            )
                            scores_by_policy[policy_name].append(None)
                    except Exception as exc:
                        err_key = f"error:{type(exc).__name__}"
                        status_counts[policy_name][err_key] = (
                            status_counts[policy_name].get(err_key, 0) + 1
                        )
                        errors_by_policy[policy_name] += 1
                        scores_by_policy[policy_name].append(None)
        finally:
            engine.close()

    return {
        "n_cases": len(cases),
        "wall_seconds": time.perf_counter() - wall_start,
        "cpu_seconds": time.process_time() - cpu_start,
        "scores_by_policy": scores_by_policy,
        "status_counts": status_counts,
        "errors_by_policy": errors_by_policy,
        "pairs_attempted": pairs_attempted,
    }


def evaluate_policy_pair(
    *,
    dev_labels: Sequence[bool],
    heldout_labels: Sequence[bool],
    dev_ctrl_scores: Sequence[float | None],
    dev_cand_scores: Sequence[float | None],
    heldout_ctrl_scores: Sequence[float | None],
    heldout_cand_scores: Sequence[float | None],
    target_recall: float = 0.95,
    far_margin: float = 0.03,
) -> dict[str, Any]:
    """Calibrate separately on dev positives only, freeze thresholds, and evaluate heldout once."""
    dev_ctrl_pos = [s for y, s in zip(dev_labels, dev_ctrl_scores, strict=True) if y]
    dev_cand_pos = [s for y, s in zip(dev_labels, dev_cand_scores, strict=True) if y]

    cal_ctrl = calibrate_recall_threshold(dev_ctrl_pos, target_recall=target_recall)
    cal_cand = calibrate_recall_threshold(dev_cand_pos, target_recall=target_recall)

    def _accept(scores: Sequence[float | None], thr: float | None) -> list[bool]:
        if thr is None:
            return [False for _ in scores]
        return [(_is_valid_score(s) and float(s) >= thr) for s in scores]  # type: ignore[arg-type]

    if not cal_ctrl["feasible"] or not cal_cand["feasible"]:
        return {
            "disposition": "INCONCLUSIVE",
            "reason": "dev_calibration_infeasible_scoreable_below_95pct",
            "dev_calibration": {"control": cal_ctrl, "candidate": cal_cand},
            "dev_auroc": {
                "control": compute_auroc(dev_labels, dev_ctrl_scores),
                "candidate": compute_auroc(dev_labels, dev_cand_scores),
            },
            "heldout_auroc": {
                "control": compute_auroc(heldout_labels, heldout_ctrl_scores),
                "candidate": compute_auroc(heldout_labels, heldout_cand_scores),
            },
        }

    held_ctrl_acc = _accept(heldout_ctrl_scores, cal_ctrl["threshold"])
    held_cand_acc = _accept(heldout_cand_scores, cal_cand["threshold"])

    held_ctrl_pos = [a for y, a in zip(heldout_labels, held_ctrl_acc, strict=True) if y]
    held_cand_pos = [a for y, a in zip(heldout_labels, held_cand_acc, strict=True) if y]
    held_ctrl_neg = [a for y, a in zip(heldout_labels, held_ctrl_acc, strict=True) if not y]
    held_cand_neg = [a for y, a in zip(heldout_labels, held_cand_acc, strict=True) if not y]

    cp = clopper_pearson_paired_delta_far(held_ctrl_neg, held_cand_neg, margin=far_margin)
    return {
        "disposition": cp["verdict"],
        "dev_calibration": {"control": cal_ctrl, "candidate": cal_cand},
        "heldout_recall": {
            "control": sum(held_ctrl_pos) / len(held_ctrl_pos),
            "candidate": sum(held_cand_pos) / len(held_cand_pos),
            "n_positives": len(held_ctrl_pos),
        },
        "heldout_delta_far": cp,
        "dev_auroc": {
            "control": compute_auroc(dev_labels, dev_ctrl_scores),
            "candidate": compute_auroc(dev_labels, dev_cand_scores),
        },
        "heldout_auroc": {
            "control": compute_auroc(heldout_labels, heldout_ctrl_scores),
            "candidate": compute_auroc(heldout_labels, heldout_cand_scores),
        },
        "engine_abstention_verdict": False,
    }


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entrypoint for 60B-2 timing probe and locked dev -> heldout R3 risk curve."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dev", type=Path, default=LOCKED_DEV_PATH)
    parser.add_argument("--heldout", type=Path, default=LOCKED_HELDOUT_PATH)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--probe-n", type=int, default=5)
    parser.add_argument("--max-projected-wall-s", type=float, default=1500.0)
    parser.add_argument("--window-caps", type=int, nargs="+", default=[4])
    args = parser.parse_args(argv)

    repo_root = Path(__file__).resolve().parents[3]
    dev_cases = _load_jsonl(args.dev, LOCKED_DEV_SHA256)
    heldout_cases = _load_jsonl(args.heldout, LOCKED_HELDOUT_SHA256)

    probe_cases = dev_cases[: args.probe_n]
    probe_res = score_qasper_cases(
        probe_cases, window_caps=args.window_caps, db_root=args.work_dir / "probe"
    )
    total_cases = len(dev_cases) + len(heldout_cases)
    sec_per_case = probe_res["wall_seconds"] / max(1, len(probe_cases))
    projected_wall_s = sec_per_case * total_cases
    projected_cpu_s = (probe_res["cpu_seconds"] / max(1, len(probe_cases))) * total_cases

    receipt: dict[str, Any] = {
        "schema_version": "fathomdb.release037.slice60b2.v1",
        "checkpoint": "60B-2",
        "requirement": "R37-RISK-CURVE",
        "source_binding": load_owned_native_receipt(repo_root),
        "affinity": sorted(os.sched_getaffinity(0)),
        "spend_usd": 0.0,
        "dataset": {
            "development_path": str(args.dev),
            "development_sha256": LOCKED_DEV_SHA256,
            "development_rows": len(dev_cases),
            "heldout_path": str(args.heldout),
            "heldout_sha256": LOCKED_HELDOUT_SHA256,
            "heldout_rows": len(heldout_cases),
            "eligible_domain": "EACH_QUALITY_CASE_OWN_SOURCE_PAPER_ONLY",
        },
        "window_caps": list(args.window_caps),
        "probe": {
            "n_families": len(probe_cases),
            "wall_seconds": probe_res["wall_seconds"],
            "cpu_seconds": probe_res["cpu_seconds"],
            "seconds_per_case_wall": sec_per_case,
            "projected_full_wall_seconds": projected_wall_s,
            "projected_full_cpu_seconds": projected_cpu_s,
            "max_projected_wall_seconds": args.max_projected_wall_s,
            "status_counts": probe_res["status_counts"],
            "pairs_attempted": probe_res["pairs_attempted"],
        },
    }

    if projected_wall_s > args.max_projected_wall_s:
        receipt["disposition"] = "INCONCLUSIVE"
        receipt["disposition_reason"] = (
            f"5-family CPU probe projected {projected_wall_s:.1f}s wall "
            f"({projected_cpu_s:.1f}s CPU) for all {total_cases} families, exceeding the "
            f"{args.max_projected_wall_s:.0f}s timebox inside the shared 1 CPU-hour budget."
        )
        receipt["full_evaluation_ran"] = False
        receipt["peak_rss_mib"] = peak_rss_mib()
    else:
        dev_run = score_qasper_cases(
            dev_cases, window_caps=args.window_caps, db_root=args.work_dir / "dev"
        )
        heldout_run = score_qasper_cases(
            heldout_cases, window_caps=args.window_caps, db_root=args.work_dir / "heldout"
        )
        dev_labels = [bool(c["answerable"]) for c in dev_cases]
        heldout_labels = [bool(c["answerable"]) for c in heldout_cases]

        evaluations: dict[str, Any] = {}
        for cap in args.window_caps:
            key = f"win_{cap}"
            evaluations[key] = evaluate_policy_pair(
                dev_labels=dev_labels,
                heldout_labels=heldout_labels,
                dev_ctrl_scores=dev_run["scores_by_policy"]["head_only"],
                dev_cand_scores=dev_run["scores_by_policy"][key],
                heldout_ctrl_scores=heldout_run["scores_by_policy"]["head_only"],
                heldout_cand_scores=heldout_run["scores_by_policy"][key],
            )
        primary_key = f"win_{args.window_caps[0]}"
        receipt["full_evaluation_ran"] = True
        receipt["primary_policy"] = primary_key
        receipt["disposition"] = evaluations[primary_key]["disposition"]
        receipt["dev_run_summary"] = {
            "wall_seconds": dev_run["wall_seconds"],
            "cpu_seconds": dev_run["cpu_seconds"],
            "status_counts": dev_run["status_counts"],
            "pairs_attempted": dev_run["pairs_attempted"],
        }
        receipt["heldout_run_summary"] = {
            "wall_seconds": heldout_run["wall_seconds"],
            "cpu_seconds": heldout_run["cpu_seconds"],
            "status_counts": heldout_run["status_counts"],
            "pairs_attempted": heldout_run["pairs_attempted"],
        }
        receipt["evaluations"] = evaluations
        receipt["peak_rss_mib"] = peak_rss_mib()

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(receipt, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "checkpoint": "60B-2",
                "disposition": receipt["disposition"],
                "full_evaluation_ran": receipt["full_evaluation_ran"],
                "probe_wall_s": receipt["probe"]["wall_seconds"],
                "projected_full_wall_s": receipt["probe"]["projected_full_wall_seconds"],
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
