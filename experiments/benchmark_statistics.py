"""Offline p95 receipts from fixed, digest-bound SDK query samples.

Intervals resample whole query blocks, retaining all repetitions. Twenty queries
with five repetitions provide twenty independent blocks, never one hundred.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
from pathlib import Path

import numpy as np


def nearest_rank_p95(values: list[float]) -> float:
    """Return nearest-rank p95; reject empty, negative or nonfinite measurements."""
    if not values or any(
        isinstance(x, bool) or not isinstance(x, (int, float))
        or not math.isfinite(x) or x < 0 for x in values
    ):
        raise ValueError("nonempty finite nonnegative measurements required")
    return float(sorted(values)[math.ceil(.95 * len(values)) - 1])


def _blocks(samples, queries, repetitions):
    for count in (queries, repetitions):
        if isinstance(count, bool) or not isinstance(count, int) or count < 1:
            raise ValueError("positive query and repetition counts required")
    if not isinstance(samples, list) or len(samples) != queries * repetitions:
        raise ValueError("fixed sample count mismatch")
    ids = []
    values = []
    for row in samples:
        if not isinstance(row, dict):
            raise ValueError("sample must be an object")
        query_id, elapsed = row.get("query_id"), row.get("elapsed_ns")
        if not isinstance(query_id, str) or not query_id:
            raise ValueError("nonempty query identity required")
        if isinstance(elapsed, bool) or not isinstance(elapsed, int) or not 0 <= elapsed < 2**63:
            raise ValueError("integer elapsed nanoseconds required")
        ids.append(query_id)
        values.append(elapsed / 1_000_000)
    order = ids[:queries]
    if len(set(order)) != queries or ids != order * repetitions:
        raise ValueError("complete repetition-major query blocks required")
    return order, np.asarray(values).reshape(repetitions, queries).T


def _bounds(values):
    ordered = np.sort(values)
    return [float(ordered[math.ceil(p * len(ordered)) - 1]) for p in (.05, .95)]


def analyze_p95(samples, *, expected_queries, repetitions, candidate_samples=None,
                seed=83710, resamples=10000, ratio_limit=None):
    """Analyze fixed samples with paired query-cluster bootstrap uncertainty.

    Invalid counts, identities, timing values or pairing raise ValueError.
    Singleton or degenerate samples produce inconclusive receipts. Ratio bounds
    use identical query draws in both arms; a zero denominator stays inconclusive.
    Returned metadata contains no query or result identities.
    """
    if isinstance(seed, bool) or not isinstance(seed, int) or seed < 0:
        raise ValueError("nonnegative integer seed required")
    if isinstance(resamples, bool) or not isinstance(resamples, int) or not 1 <= resamples <= 10000:
        raise ValueError("resamples must be an integer in [1, 10000]")
    if ratio_limit is not None and (
        isinstance(ratio_limit, bool) or not isinstance(ratio_limit, (int, float))
        or not math.isfinite(ratio_limit) or ratio_limit <= 0
    ):
        raise ValueError("finite positive ratio limit required")
    for count in (expected_queries, repetitions):
        if isinstance(count, bool) or not isinstance(count, int) or count < 1:
            raise ValueError("positive query and repetition counts required")
    # Check before decoding arrays or allocating quantile and bootstrap scratch.
    if expected_queries * repetitions * resamples > 10_000_000:
        raise ValueError("bootstrap scratch budget exceeded")
    order, baseline = _blocks(samples, expected_queries, repetitions)
    candidate = None
    if candidate_samples is not None:
        candidate_order, candidate = _blocks(candidate_samples, expected_queries, repetitions)
        if candidate_order != order:
            raise ValueError("paired query identities must match")
    point = nearest_rank_p95(baseline.ravel().tolist())
    rng = np.random.default_rng(seed)
    draws = rng.integers(0, expected_queries, size=(resamples, expected_queries))
    rank = math.ceil(.95 * expected_queries * repetitions) - 1
    def p95_draws(blocks):
        rows = blocks[draws].reshape(resamples, -1)
        return np.partition(rows, rank, axis=1)[:, rank]
    boot = p95_draws(baseline)
    lower, upper = _bounds(boot)
    valid = expected_queries > 1 and lower < upper
    result = {
        "schema_version": "sdk.p95-analysis.v1", "status": "estimated" if valid else "inconclusive",
        "reason": None if valid else "undersized_or_degenerate_query_distribution",
        "query_count": expected_queries, "repetitions": repetitions, "sample_count": len(samples),
        "seed": seed, "resamples": resamples, "numpy_version": np.__version__,
        "method": "nearest-rank p95; paired whole-query bootstrap; one-sided 95% bounds",
        "p95_ms": point, "lower_ms": lower, "upper_ms": upper,
    }
    if candidate is not None:
        ratio = {"point": None, "lower": None, "upper": None, "status": "inconclusive"}
        if point > 0 and np.all(boot > 0):
            ratios = p95_draws(candidate) / boot
            lo, hi = _bounds(ratios)
            ratio.update(point=nearest_rank_p95(candidate.ravel().tolist()) / point, lower=lo, upper=hi)
            candidate_lo, candidate_hi = _bounds(p95_draws(candidate))
            if valid and candidate_lo < candidate_hi and lo < hi and ratio_limit is not None:
                ratio["status"] = "pass" if hi <= ratio_limit else "fail" if lo > ratio_limit else "inconclusive"
        result["ratio"] = ratio
    return result


def _read_result(path, expected_sha):
    payload = path.read_bytes()
    if hashlib.sha256(payload).hexdigest() != expected_sha:
        raise ValueError("result digest mismatch")
    result = json.loads(payload)
    if result.get("schema_version") != "sdk.result.v1" or result.get("status") != "complete":
        raise ValueError("complete sdk.result.v1 required")
    return result["samples"]


def main():
    """Write a fresh, content-free receipt for explicitly hash-bound SDK results."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("sha256")
    parser.add_argument("output", type=Path)
    parser.add_argument("--queries", type=int, required=True)
    parser.add_argument("--repetitions", type=int, required=True)
    parser.add_argument("--candidate", type=Path)
    parser.add_argument("--candidate-sha256")
    parser.add_argument("--ratio-limit", type=float)
    args = parser.parse_args()
    if bool(args.candidate) != bool(args.candidate_sha256):
        parser.error("candidate and its sha256 must be supplied together")
    samples = _read_result(args.baseline, args.sha256)
    candidate = _read_result(args.candidate, args.candidate_sha256) if args.candidate else None
    result = analyze_p95(samples, expected_queries=args.queries, repetitions=args.repetitions,
                         candidate_samples=candidate, ratio_limit=args.ratio_limit)
    result.update(baseline_sha256=args.sha256, candidate_sha256=args.candidate_sha256,
                  analysis_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest())
    with args.output.open("x") as stream:
        json.dump(result, stream, indent=2, allow_nan=False)
        stream.write("\n")


if __name__ == "__main__":
    main()
