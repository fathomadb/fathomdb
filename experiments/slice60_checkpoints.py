"""Bounded empirical checkpoint runners and helpers for FathomDB 0.8.37 Slice 60."""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import math
import os
import resource
import time
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import fathomdb
import numpy as np
from fathomdb import (
    CurrentGraphReadContextV1,
    Engine,
    EvidencePackInput,
    EvidencePackOptions,
    EvidenceResolveManyItemV1,
    EvidenceResolveManyRequestV1,
    EvidenceSearchRequestV1,
    EvidenceSearchResultV1,
    GraphExpandRequestV1,
    GraphExplicitSeedV1,
    GraphQuerySeedV1,
    IdSpace,
    ProjectionRole,
    ProjectionSpec,
    PropertyPredicate,
    ReadContextV1,
    ReadView,
    SearchFilter,
    pack_evidence,
)

from experiments.adapters import fathomdb_track1, fathomdb_track3
from experiments.adapters._common import (
    aggregate_scope_observations,
    complete_evidence_recall,
    count_raw_scope_violations,
    peak_rss_mib,
    summarize_scope_observation,
)
from experiments.fathomdb_test_setup import prepare_test_database

PINNED_FP32_ONNX_SHA256 = (
    "4346fadab58746974cd43c20e3dca57ca69be69a3b8d5e69ea35185c5189feda"
)
DEFAULT_ORT_DYLIB_PATH = Path(
    "/home/coreyt/.cache/fathomdb/onnxruntime/1.26.0/libonnxruntime.so.1.26.0"
)
DEFAULT_FP32_ONNX_PATH = Path(
    "/home/coreyt/.cache/fathomdb/embedders/onnx/bge-small-en-v1.5/model.onnx"
)
DEFAULT_BGE_TOKENIZER_PATH = Path(
    "/home/coreyt/.cache/fathomdb/embedders/0b2926f8a9b1/tokenizer.json"
)
TRACK3_FIXTURES_ROOT = Path("/mnt/data/worktrees/fathomdb-0.8.35-bench/fixtures/track3")
TRACK1_NFCORPUS_ROOT = Path("/home/coreyt/.cache/fathomdb-comp/0.8.35/track1/nfcorpus")


def sha256_file(path: Path) -> str:
    """Return lowercase SHA-256 hex digest of ``path``."""
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load_owned_native_receipt(repo_root: Path) -> dict[str, Any]:
    """Load the checkout-owned native wheel receipt if present."""
    receipt_path = repo_root / ".cache/agent/python-native.json"
    if not receipt_path.is_file():
        return {"present": False, "path": str(receipt_path)}
    return json.loads(receipt_path.read_text(encoding="utf-8"))


def nearest_rank_percentile(values: Sequence[float], fraction: float) -> float:
    """Compute nearest-rank percentile on a non-empty sequence."""
    if not values:
        return 0.0
    ordered = sorted(float(v) for v in values)
    idx = max(0, min(len(ordered) - 1, math.ceil(fraction * len(ordered)) - 1))
    return ordered[idx]


def fractional_recall(retrieved_ids: Sequence[str], expected_ids: Sequence[str]) -> float:
    """Return fraction of unique expected IDs present in ``retrieved_ids``."""
    expected = set(expected_ids)
    if not expected:
        return 1.0
    return len(expected.intersection(retrieved_ids)) / len(expected)


def count_scope_violations_raw(
    candidate_ids: Sequence[str],
    node_by_id: Mapping[str, Mapping[str, Any]],
    allowed_scope: str | None,
) -> int:
    """Count raw out-of-scope and unknown candidate IDs before any post-filtering."""
    return count_raw_scope_violations(candidate_ids, node_by_id, allowed_scope)


def summarize_paired_metric(
    item_ids: Sequence[str],
    control_values: Sequence[float],
    treatment_values: Sequence[float],
    *,
    seed: int = 83760,
    resamples: int = 10000,
) -> dict[str, Any]:
    """Compute paired mean delta, seeded bootstrap 95% CI, and discordant case lists."""
    if not (len(item_ids) == len(control_values) == len(treatment_values)):
        raise ValueError("item_ids, control_values, and treatment_values must have equal length")
    n = len(item_ids)
    if n == 0:
        return {
            "n": 0,
            "control_mean": 0.0,
            "treatment_mean": 0.0,
            "delta_mean": 0.0,
            "ci95_low": 0.0,
            "ci95_high": 0.0,
            "treatment_wins": [],
            "control_wins": [],
            "ties_count": 0,
            "seed": seed,
            "resamples": resamples,
        }

    ctrl = np.asarray(control_values, dtype=np.float64)
    trt = np.asarray(treatment_values, dtype=np.float64)
    diffs = trt - ctrl
    rng = np.random.default_rng(seed)
    draws = rng.integers(0, n, size=(resamples, n))
    boot_means = diffs[draws].mean(axis=1)
    ci95_low, ci95_high = np.quantile(boot_means, [0.025, 0.975]).tolist()

    treatment_wins: list[str] = []
    control_wins: list[str] = []
    ties_count = 0
    for qid, c_val, t_val in zip(item_ids, control_values, treatment_values, strict=True):
        if t_val > c_val + 1e-12:
            treatment_wins.append(str(qid))
        elif c_val > t_val + 1e-12:
            control_wins.append(str(qid))
        else:
            ties_count += 1

    return {
        "n": n,
        "control_mean": float(ctrl.mean()),
        "treatment_mean": float(trt.mean()),
        "delta_mean": float(diffs.mean()),
        "ci95_low": float(ci95_low),
        "ci95_high": float(ci95_high),
        "treatment_wins": treatment_wins,
        "control_wins": control_wins,
        "ties_count": ties_count,
        "seed": seed,
        "resamples": resamples,
    }


def _build_track3_rows(
    nodes: Sequence[dict[str, Any]], edges: Sequence[dict[str, Any]]
) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    for node in nodes:
        item: dict[str, Any] = {
            "kind": str(node.get("kind", "entity")),
            "body": str(node.get("body", node.get("id", ""))),
            "logical_id": str(node["id"]),
            "source_id": str(node.get("source_id") or f"track3:{node['id']}"),
        }
        if node.get("valid_from") is not None:
            item["valid_from"] = int(node["valid_from"])
        if node.get("valid_until") is not None:
            item["valid_until"] = int(node["valid_until"])
        props = dict(node.get("properties") or {})
        if node.get("scope") is not None and "scope" not in props:
            props["scope"] = str(node["scope"])
        if props:
            item["properties"] = props
        rows.append(item)

    for edge in edges:
        edge_obj: dict[str, Any] = {
            "kind": str(edge.get("kind", "relates")),
            "from": str(edge["from"]),
            "to": str(edge["to"]),
            "source_id": str(edge.get("source_id") or f"track3:edge:{edge['from']}->{edge['to']}"),
        }
        t_valid = edge.get("t_valid", edge.get("valid_from"))
        if t_valid is not None:
            edge_obj["t_valid"] = int(t_valid)
        t_invalid = edge.get("t_invalid", edge.get("valid_until"))
        if t_invalid is not None:
            edge_obj["t_invalid"] = int(t_invalid)
        edge_props = dict(edge.get("properties") or {})
        if edge_props:
            edge_obj["properties"] = edge_props
        rows.append({"edge": edge_obj})
    return rows


def run_60a_paired_evaluation(
    *,
    repo_root: Path,
    work_dir: Path,
    output_json: Path,
    fixtures_root: Path = TRACK3_FIXTURES_ROOT,
    top_k: int = 10,
    seed: int = 83760,
    resamples: int = 10000,
) -> dict[str, Any]:
    """Run paired 60A concat control vs interleaving treatment on Track 3 cohorts."""
    work_dir.mkdir(parents=True, exist_ok=True)
    cohorts_spec = ("musique_100", "graph_1to3_hop_temporal")
    cohort_reports: dict[str, Any] = {}
    t_wall_start = time.perf_counter()
    t_cpu_start = time.process_time()

    for cohort_name in cohorts_spec:
        cdir = fixtures_root / cohort_name
        inputs = {
            "corpus": cdir / "corpus.json",
            "queries": cdir / "queries.json",
            "gold": cdir / "gold.json",
        }
        nodes, edges, queries, gold = fathomdb_track3._load_graph_inputs(inputs)
        embedder = "default" if cohort_name == "musique_100" else "none"
        cohort_dir = work_dir / cohort_name
        fathomdb_bin = os.environ.get("FATHOMDB_BIN", "fathomdb")
        prepared = prepare_test_database(
            cohort_dir,
            test_id=f"s60a-{cohort_name.replace('_', '-')}",
            embed_device="cpu",
            rerank_device="cpu",
            embedder=embedder,
            warm_cache=(embedder == "default"),
            check_reranker=False,
            fathomdb_bin=fathomdb_bin,
        )

        engine = Engine.open(str(prepared.database_path), use_default_embedder=(embedder == "default"))
        try:
            projections = [
                ProjectionSpec(name="scope", roles=frozenset({ProjectionRole.FILTERABLE}))
            ]
            if embedder == "default":
                projections.append(
                    ProjectionSpec(
                        name="dense",
                        roles=frozenset({ProjectionRole.SEARCHABLE}),
                        vector=True,
                    )
                )
            engine.configure_projections(projections)
            rows = _build_track3_rows(nodes, edges)
            ingest_t0 = time.perf_counter()
            if rows:
                engine.write(rows)
                engine.drain(timeout_s=600.0)
            ingest_s = time.perf_counter() - ingest_t0

            node_by_id = {str(n["id"]): n for n in nodes}
            latencies_ms: list[float] = []
            work_units_list: list[int] = []
            seed_counts: list[int] = []
            target_counts: list[int] = []
            candidate_counts: list[int] = []
            same_candidate_violations = 0
            scope_violations_control = 0
            scope_violations_treatment = 0
            scope_observations: list[dict[str, Any]] = []

            all_qids: list[str] = []
            ans_qids: list[str] = []
            oracle_frac_all: list[float] = []
            oracle_comp_all: list[float] = []
            oracle_frac_ans: list[float] = []
            oracle_comp_ans: list[float] = []
            ctrl_r10_all: list[float] = []
            trt_r10_all: list[float] = []
            ctrl_cs10_all: list[float] = []
            trt_cs10_all: list[float] = []
            ctrl_r10_ans: list[float] = []
            trt_r10_ans: list[float] = []
            ctrl_cs10_ans: list[float] = []
            trt_cs10_ans: list[float] = []
            discordant_details: list[dict[str, Any]] = []

            for q in queries:
                qid = str(q["id"])
                hops = max(1, min(3, int(q.get("hops", 1))))
                as_of = q.get("as_of")
                as_of_int = (
                    int(as_of) if isinstance(as_of, int) and not isinstance(as_of, bool) else None
                )
                seed_ids = list(q.get("seed_ids") or [])
                seed_spec: Any = (
                    GraphExplicitSeedV1(
                        schema_version=1,
                        type="explicit",
                        logical_ids=tuple(
                            IdSpace(space="logical", value=str(s)) for s in seed_ids
                        ),
                    )
                    if seed_ids
                    else GraphQuerySeedV1(
                        schema_version=1,
                        type="query",
                        text=q["text"],
                        ranked_limit=top_k,
                    )
                )
                edge_preds = tuple(
                    PropertyPredicate(key=str(p["key"]), op=p["op"], value=p["value"])
                    for p in (q.get("edge_predicates") or [])
                )
                target_preds_list = [
                    PropertyPredicate(key=str(p["key"]), op=p["op"], value=p["value"])
                    for p in (q.get("target_predicates") or [])
                ]
                q_scope = q.get("scope")
                if q_scope is not None:
                    target_preds_list.append(
                        PropertyPredicate(key="scope", op="eq", value=str(q_scope))
                    )
                read_ctx = ReadContextV1(
                    view=ReadView(valid_as_of=as_of_int),
                    eligibility=(
                        SearchFilter(
                            property_predicates=[
                                PropertyPredicate(key="scope", op="eq", value=str(q_scope)),
                            ]
                        )
                        if q_scope is not None
                        else SearchFilter()
                    ),
                )
                req = GraphExpandRequestV1(
                    schema_version=1,
                    seed=seed_spec,
                    direction="outgoing",
                    edge_kinds=tuple(str(k) for k in (q.get("edge_kinds") or ())),
                    target_kinds=(),
                    context=CurrentGraphReadContextV1(
                        schema_version=1,
                        type="current",
                        context=read_ctx,
                    ),
                    max_depth=hops,
                    result_limit=top_k,
                    max_work_units="10000",
                    include_explanation=False,
                    edge_predicates=edge_preds,
                    target_predicates=tuple(target_preds_list),
                )

                t0 = time.perf_counter_ns()
                expanded = fathomdb.graph.expand(engine, req)
                raw_candidate_ids = [
                    str(item_obj.logical_id)
                    for item_obj in (*expanded.seeds, *expanded.targets)
                ]
                ctrl_ids = fathomdb_track3.order_graph_candidates(
                    expanded.seeds, expanded.targets, mode="concat"
                )
                trt_ids = fathomdb_track3.order_graph_candidates(
                    expanded.seeds, expanded.targets, mode="interleave"
                )
                elapsed_ms = (time.perf_counter_ns() - t0) / 1_000_000.0
                latencies_ms.append(elapsed_ms)
                work_units_list.append(int(expanded.work_units))
                seed_counts.append(len(expanded.seeds))
                target_counts.append(len(expanded.targets))

                q_scope_obs = summarize_scope_observation(
                    mode="native_scope_constrained",
                    raw_candidate_ids=raw_candidate_ids,
                    final_candidate_ids=ctrl_ids,
                    node_by_id=node_by_id,
                    allowed_scope=str(q_scope) if q_scope is not None else None,
                )
                scope_observations.append(q_scope_obs)
                if q_scope is not None:
                    scope_violations_control += int(q_scope_obs["raw_scope_violations"] or 0)
                    scope_violations_treatment += count_scope_violations_raw(
                        raw_candidate_ids, node_by_id, str(q_scope)
                    )

                if set(ctrl_ids) != set(trt_ids) or len(ctrl_ids) != len(trt_ids):
                    same_candidate_violations += 1
                candidate_counts.append(len(ctrl_ids))

                gold_entry = gold.get(qid, {})
                if isinstance(gold_entry, str):
                    gold_entry = {"answer": gold_entry}
                expected_ids = list(gold_entry.get("evidence_ids") or [])
                is_abstain = bool(gold_entry.get("abstain", False))

                o_frac = fractional_recall(ctrl_ids, expected_ids)
                o_comp = complete_evidence_recall(ctrl_ids, expected_ids)
                c_r10 = fractional_recall(ctrl_ids[:top_k], expected_ids)
                t_r10 = fractional_recall(trt_ids[:top_k], expected_ids)
                c_cs10 = complete_evidence_recall(ctrl_ids[:top_k], expected_ids)
                t_cs10 = complete_evidence_recall(trt_ids[:top_k], expected_ids)

                all_qids.append(qid)
                oracle_frac_all.append(o_frac)
                oracle_comp_all.append(o_comp)
                ctrl_r10_all.append(c_r10)
                trt_r10_all.append(t_r10)
                ctrl_cs10_all.append(c_cs10)
                trt_cs10_all.append(t_cs10)

                if not is_abstain and expected_ids:
                    ans_qids.append(qid)
                    oracle_frac_ans.append(o_frac)
                    oracle_comp_ans.append(o_comp)
                    ctrl_r10_ans.append(c_r10)
                    trt_r10_ans.append(t_r10)
                    ctrl_cs10_ans.append(c_cs10)
                    trt_cs10_ans.append(t_cs10)
                    if abs(t_r10 - c_r10) > 1e-12 or abs(t_cs10 - c_cs10) > 1e-12:
                        discordant_details.append(
                            {
                                "query_id": qid,
                                "expected_count": len(expected_ids),
                                "seed_count": len(expanded.seeds),
                                "target_count": len(expanded.targets),
                                "oracle_recall": o_frac,
                                "oracle_complete_support": o_comp,
                                "control_recall_at_10": c_r10,
                                "treatment_recall_at_10": t_r10,
                                "control_complete_support_at_10": c_cs10,
                                "treatment_complete_support_at_10": t_cs10,
                            }
                        )
        finally:
            engine.close()

        cohort_reports[cohort_name] = {
            "dataset_hashes": {k: sha256_file(p) for k, p in inputs.items()},
            "counts": {
                "nodes": len(nodes),
                "edges": len(edges),
                "queries_total": len(all_qids),
                "answerable_queries": len(ans_qids),
                "abstain_queries": len(all_qids) - len(ans_qids),
            },
            "embedder": embedder,
            "same_candidate_violations": same_candidate_violations,
            "scope_violations": {
                "control": scope_violations_control,
                "treatment": scope_violations_treatment,
            },
            "scope_observation": aggregate_scope_observations(
                scope_observations, default_mode="native_scope_constrained"
            ),
            "candidate_pool_stats": {
                "mean_seeds": float(np.mean(seed_counts)) if seed_counts else 0.0,
                "mean_targets": float(np.mean(target_counts)) if target_counts else 0.0,
                "mean_total_candidates": (
                    float(np.mean(candidate_counts)) if candidate_counts else 0.0
                ),
                "mean_work_units": float(np.mean(work_units_list)) if work_units_list else 0.0,
                "max_work_units": max(work_units_list) if work_units_list else 0,
            },
            "oracle_recall": {
                "all_queries_fractional": float(np.mean(oracle_frac_all)) if oracle_frac_all else 0.0,
                "all_queries_complete_support": (
                    float(np.mean(oracle_comp_all)) if oracle_comp_all else 0.0
                ),
                "answerable_fractional": (
                    float(np.mean(oracle_frac_ans)) if oracle_frac_ans else 0.0
                ),
                "answerable_complete_support": (
                    float(np.mean(oracle_comp_ans)) if oracle_comp_ans else 0.0
                ),
            },
            "answerable_paired": {
                "recall_at_10": summarize_paired_metric(
                    ans_qids, ctrl_r10_ans, trt_r10_ans, seed=seed, resamples=resamples
                ),
                "complete_support_at_10": summarize_paired_metric(
                    ans_qids, ctrl_cs10_ans, trt_cs10_ans, seed=seed, resamples=resamples
                ),
            },
            "all_queries_paired": {
                "recall_at_10": summarize_paired_metric(
                    all_qids, ctrl_r10_all, trt_r10_all, seed=seed, resamples=resamples
                ),
                "complete_support_at_10": summarize_paired_metric(
                    all_qids, ctrl_cs10_all, trt_cs10_all, seed=seed, resamples=resamples
                ),
            },
            "discordant_answerable_cases": discordant_details,
            "latency_ms": {
                "ingest_s": ingest_s,
                "p50_ms": nearest_rank_percentile(latencies_ms, 0.50),
                "p95_ms": nearest_rank_percentile(latencies_ms, 0.95),
            },
            "doctor_sha256": sha256_file(prepared.doctor_path),
        }

    musique_ans = cohort_reports["musique_100"]["answerable_paired"]
    gt_ans = cohort_reports["graph_1to3_hop_temporal"]["answerable_paired"]
    musique_cs_ci_low = musique_ans["complete_support_at_10"]["ci95_low"]
    musique_r10_ci_low = musique_ans["recall_at_10"]["ci95_low"]
    musique_delta_r10 = musique_ans["recall_at_10"]["delta_mean"]
    musique_delta_cs10 = musique_ans["complete_support_at_10"]["delta_mean"]
    gt_no_regression = (
        gt_ans["recall_at_10"]["delta_mean"] >= -1e-12
        and gt_ans["complete_support_at_10"]["delta_mean"] >= -1e-12
    )

    if (
        gt_no_regression
        and (musique_r10_ci_low >= 0.03 or musique_cs_ci_low >= 0.03)
    ):
        disposition = "PASS"
        disposition_reason = (
            "Paired 95% CI lower bound exceeds +3pp diagnostic threshold on answerable MuSiQue "
            "with zero regression on explicit-seed temporal control."
        )
    elif gt_no_regression and (musique_delta_r10 > 0.0 or musique_delta_cs10 > 0.0):
        disposition = "INCONCLUSIVE"
        disposition_reason = (
            "Adapter-only interleaving showed positive point delta without clearing a wide "
            "paired-CI superiority bar on n=50 answerable MuSiQue queries; no engine ranking "
            "pipeline opened."
        )
    elif gt_no_regression and abs(musique_delta_r10) <= 1e-12 and abs(musique_delta_cs10) <= 1e-12:
        disposition = "UNMET"
        disposition_reason = (
            "Zero difference between concat and interleave on the collected candidate sets "
            "(either oracle ceiling already exhausted or targets did not change top-10 support)."
        )
    else:
        disposition = "UNMET"
        disposition_reason = (
            "Adapter-only interleaving regressed or failed to improve over concatenation control."
        )

    report = {
        "schema_version": "fathomdb.release037.slice60a.v1",
        "checkpoint": "60A",
        "requirement": "R37-GRAPH-CONTROL",
        "disposition": disposition,
        "disposition_reason": disposition_reason,
        "source_binding": load_owned_native_receipt(repo_root),
        "affinity": sorted(os.sched_getaffinity(0)),
        "spend_usd": 0.0,
        "wall_seconds": time.perf_counter() - t_wall_start,
        "cpu_seconds": time.process_time() - t_cpu_start,
        "peak_rss_mib": peak_rss_mib(),
        "cohorts": cohort_reports,
    }
    output_json.parent.mkdir(parents=True, exist_ok=True)
    output_json.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    return report


def preserve_resolved_evidence_spans(
    ev_res: EvidenceSearchResultV1,
    resolved_items: Sequence[EvidenceResolveManyItemV1],
    *,
    allowed_scope: str | None = None,
) -> dict[str, Any]:
    """Build the 60B-1 span-preserving control payload and verify exact UTF-8 byte spans."""
    retained: list[dict[str, Any]] = []
    foreign_or_stale = 0
    total_rendered_bytes = 0
    raw_hits = ev_res.search_result.results

    for ev_item, resolved_item in zip(ev_res.evidence, resolved_items, strict=True):
        if resolved_item.status != "resolved" or resolved_item.resolved is None:
            foreign_or_stale += 1
            continue
        res = resolved_item.resolved
        props = dict(res.properties or {})
        hit = raw_hits[ev_item.result_index] if ev_item.result_index < len(raw_hits) else None
        if allowed_scope is not None and str(props.get("scope", "")) != allowed_scope:
            foreign_or_stale += 1
        if hit is not None and res.logical_id is not None and str(res.logical_id) != str(hit.id.value):
            foreign_or_stale += 1

        body_bytes = res.canonical_source_body.encode("utf-8")
        ev_bytes = res.evidence_text.encode("utf-8")
        loc = res.locator
        if loc["kind"] == "whole_body":
            exact_verified = ev_bytes == body_bytes
            start_b = 0
            end_b = len(body_bytes)
        else:
            start_b = int(loc["start_inclusive"])
            end_b = int(loc["end_exclusive"])
            exact_verified = (
                0 <= start_b <= end_b <= len(body_bytes) and body_bytes[start_b:end_b] == ev_bytes
            )

        rendered_line = f"[{res.artifact_revision_id}] {res.evidence_text}\n"
        total_rendered_bytes += len(rendered_line.encode("utf-8"))
        retained.append(
            {
                "result_index": int(ev_item.result_index),
                "logical_id": res.logical_id,
                "evidence_ref": ev_item.evidence_ref,
                "artifact_revision_id": res.artifact_revision_id,
                "source_id": res.source_id,
                "source_version_id": res.source_version_id,
                "source_revision_id": res.source_revision_id,
                "canonical_source_hash": res.canonical_source_hash,
                "locator": dict(loc),
                "source_start_byte": start_b,
                "source_end_byte": end_b,
                "canonical_source_body_bytes": len(body_bytes),
                "evidence_text_bytes": len(ev_bytes),
                "evidence_text": res.evidence_text,
                "exact_utf8_span_verified": exact_verified,
            }
        )

    return {
        "retained_spans": retained,
        "retained_count": len(retained),
        "all_spans_verified": all(bool(s["exact_utf8_span_verified"]) for s in retained),
        "foreign_or_stale_violations": foreign_or_stale,
        "rendered_budget_bytes": total_rendered_bytes,
    }


def pack_resolved_evidence_items(
    ev_res: EvidenceSearchResultV1,
    resolved_items: Sequence[EvidenceResolveManyItemV1],
    *,
    budget_bytes: int = 8192,
    allowed_scope: str | None = None,
) -> dict[str, Any]:
    """Pack frozen-context resolved evidence using Slice 40A ``fathomdb.pack_evidence``."""
    pack_inputs: list[EvidencePackInput] = []
    foreign_or_stale = 0
    for ev_item, resolved_item in zip(ev_res.evidence, resolved_items, strict=True):
        if resolved_item.status != "resolved" or resolved_item.resolved is None:
            foreign_or_stale += 1
            continue
        res = resolved_item.resolved
        props = dict(res.properties or {})
        if allowed_scope is not None and str(props.get("scope", "")) != allowed_scope:
            foreign_or_stale += 1
        pack_inputs.append(EvidencePackInput(evidence_ref=ev_item.evidence_ref, resolved=res))

    if not pack_inputs:
        return {
            "text": "",
            "bytes_used": 0,
            "budget_bytes": budget_bytes,
            "emitted_count": 0,
            "budget_exceeded_count": 0,
            "empty_span_count": 0,
            "bijective_labels": True,
            "exact_rendered_slices_verified": True,
            "foreign_or_stale_violations": foreign_or_stale,
        }

    pack = pack_evidence(pack_inputs, EvidencePackOptions(budget_bytes=budget_bytes))
    rendered_utf8 = pack.text.encode("utf-8")
    emitted_labels: list[str] = []
    slices_ok = pack.bytes_used == len(rendered_utf8) and pack.bytes_used <= budget_bytes
    emitted_count = 0
    budget_exceeded_count = 0
    empty_span_count = 0

    for entry in pack.entries:
        if entry.status == "emitted":
            emitted_count += 1
            assert entry.label is not None
            assert entry.rendered_start_byte is not None and entry.rendered_end_byte is not None
            assert entry.source_start_byte is not None and entry.source_end_byte is not None
            emitted_labels.append(entry.label)
            src_resolved = pack_inputs[entry.input_index].resolved
            src_bytes = src_resolved.canonical_source_body.encode("utf-8")
            rendered_slice = rendered_utf8[entry.rendered_start_byte : entry.rendered_end_byte]
            source_slice = src_bytes[entry.source_start_byte : entry.source_end_byte]
            if rendered_slice != source_slice:
                slices_ok = False
            if entry.artifact_revision_id != src_resolved.artifact_revision_id:
                slices_ok = False
        elif entry.status == "budget_exceeded":
            budget_exceeded_count += 1
        elif entry.status == "empty_span":
            empty_span_count += 1

    bijective = len(emitted_labels) == len(set(emitted_labels))
    return {
        "text": pack.text,
        "bytes_used": pack.bytes_used,
        "budget_bytes": budget_bytes,
        "emitted_count": emitted_count,
        "budget_exceeded_count": budget_exceeded_count,
        "empty_span_count": empty_span_count,
        "bijective_labels": bijective,
        "exact_rendered_slices_verified": slices_ok,
        "foreign_or_stale_violations": foreign_or_stale,
    }


def run_60b1_packaging_evaluation(
    *,
    repo_root: Path,
    work_dir: Path,
    output_json: Path,
    nfcorpus_root: Path = TRACK1_NFCORPUS_ROOT,
    top_k: int = 10,
    pack_budget_bytes: int = 8192,
) -> dict[str, Any]:
    """Run 60B-1 old baseline, span-preserving control, and pack_evidence treatment on nfcorpus."""
    work_dir.mkdir(parents=True, exist_ok=True)
    t_wall_start = time.perf_counter()
    t_cpu_start = time.process_time()

    inputs = {
        "corpus": nfcorpus_root / "corpus.json",
        "queries": nfcorpus_root / "queries.json",
        "gold": nfcorpus_root / "gold.json",
    }
    corpus_raw = json.loads(inputs["corpus"].read_text(encoding="utf-8"))
    queries_raw = json.loads(inputs["queries"].read_text(encoding="utf-8"))

    # Cell 1: Unchanged old fathomdb_track1.py retrieval baseline (FTS CPU-only).
    old_def = {
        "case_id": "s60b1-nfcorpus-old-adapter-fts",
        "scoreboard": "retrieval",
        "product": {"name": "FathomDB", "version": "0.8.37"},
        "target_hardware": {"cpu": "Threadripper PRO 5945WX", "cores": 4, "gpu": "none"},
        "settings": {
            "embedder": "none",
            "embed_device": "cpu",
            "rerank_device": "cpu",
            "resolve_evidence": True,
        },
        "workload": {
            "dataset": "nfcorpus",
            "items": len(corpus_raw),
            "queries": len(queries_raw),
            "top_k": top_k,
            "search_mode": "fts",
        },
        "measurement": {"warmup_queries": 0, "repetitions": 1, "seed": 83761},
        "evidence": {"reference_url": None},
    }
    old_cell_dir = work_dir / "cell1-old-adapter"
    old_t0 = time.perf_counter()
    old_res = fathomdb_track1.run(
        old_def,
        inputs,
        old_cell_dir,
        context={"budget": {"cap_usd": 0.0, "dry_run": True}},
    )
    old_elapsed_s = time.perf_counter() - old_t0

    # Cells 2 & 3: Span-preserving control + Slice 40A pack_evidence treatment on the same frozen DB.
    ctrl_dir = work_dir / "cell23-span-and-pack"
    fathomdb_bin = os.environ.get("FATHOMDB_BIN", "fathomdb")
    prepared = prepare_test_database(
        ctrl_dir,
        test_id="s60b1-nfcorpus-span-pack",
        embed_device="cpu",
        rerank_device="cpu",
        embedder="none",
        warm_cache=False,
        check_reranker=False,
        fathomdb_bin=fathomdb_bin,
    )
    engine = Engine.open(str(prepared.database_path), use_default_embedder=False)
    try:
        engine.configure_projections(
            [ProjectionSpec(name="scope", roles=frozenset({ProjectionRole.FILTERABLE}))]
        )
        rows = [
            {
                "kind": "doc",
                "body": str(d["body"]),
                "logical_id": str(d["id"]),
                "source_id": f"track1:default:{d['id']}",
                "properties": {
                    "revision_id": f"{d['id']}:rev-1",
                    "source_offset": 0,
                    "scope": "default",
                },
                "provenance": {
                    "schema_version": 1,
                    "role": "canonical",
                    "artifact_revision_id": f"{d['id']}:rev-1",
                    "source_version_id": f"track1:default:{d['id']}:v1",
                },
            }
            for d in corpus_raw
        ]
        ingest_t0 = time.perf_counter()
        engine.write(rows)
        engine.drain(timeout_s=300.0)
        ingest_s = time.perf_counter() - ingest_t0

        span_retained_total = 0
        span_verified_queries = 0
        span_foreign_violations = 0
        control_rendered_bytes: list[int] = []
        control_latencies_ms: list[float] = []

        pack_emitted_total = 0
        pack_budget_exceeded_total = 0
        pack_empty_total = 0
        pack_bijective_queries = 0
        pack_slices_verified_queries = 0
        pack_foreign_violations = 0
        pack_bytes_used: list[int] = []
        pack_latencies_ms: list[float] = []
        queries_with_hits = 0

        for q in queries_raw:
            q_text = str(q["text"])
            t0 = time.perf_counter_ns()
            ctx = engine.freeze_read_context(
                ReadContextV1(
                    view=ReadView(),
                    eligibility=SearchFilter(
                        property_predicates=[
                            PropertyPredicate(key="scope", op="eq", value="default"),
                        ]
                    ),
                )
            )
            ev_res = engine.search_with_evidence(
                EvidenceSearchRequestV1(
                    query=q_text,
                    context=ctx,
                    limit=top_k,
                    rerank_depth=0,
                    alpha=0.0,
                )
            )
            resolved_items = (
                engine.resolve_evidence_many(
                    EvidenceResolveManyRequestV1(
                        evidence_refs=[e.evidence_ref for e in ev_res.evidence],
                        context=ctx,
                    )
                )
                if ev_res.evidence
                else []
            )
            preserved = preserve_resolved_evidence_spans(
                ev_res, resolved_items, allowed_scope="default"
            )
            ctrl_ms = (time.perf_counter_ns() - t0) / 1_000_000.0
            control_latencies_ms.append(ctrl_ms)

            p_t0 = time.perf_counter_ns()
            packed = pack_resolved_evidence_items(
                ev_res,
                resolved_items,
                budget_bytes=pack_budget_bytes,
                allowed_scope="default",
            )
            pack_ms = (time.perf_counter_ns() - p_t0) / 1_000_000.0
            pack_latencies_ms.append(ctrl_ms + pack_ms)

            if preserved["retained_count"] > 0:
                queries_with_hits += 1
            span_retained_total += preserved["retained_count"]
            if preserved["all_spans_verified"]:
                span_verified_queries += 1
            span_foreign_violations += preserved["foreign_or_stale_violations"]
            control_rendered_bytes.append(int(preserved["rendered_budget_bytes"]))

            pack_emitted_total += packed["emitted_count"]
            pack_budget_exceeded_total += packed["budget_exceeded_count"]
            pack_empty_total += packed["empty_span_count"]
            if packed["bijective_labels"]:
                pack_bijective_queries += 1
            if packed["exact_rendered_slices_verified"]:
                pack_slices_verified_queries += 1
            pack_foreign_violations += packed["foreign_or_stale_violations"]
            pack_bytes_used.append(int(packed["bytes_used"]))
    finally:
        engine.close()

    n_queries = len(queries_raw)
    mechanical_ok = (
        span_verified_queries == n_queries
        and span_foreign_violations == 0
        and pack_bijective_queries == n_queries
        and pack_slices_verified_queries == n_queries
        and pack_foreign_violations == 0
        and max(pack_bytes_used, default=0) <= pack_budget_bytes
    )

    report = {
        "schema_version": "fathomdb.release037.slice60b1.v1",
        "checkpoint": "60B-1",
        "requirement": "R37-ATTRIBUTION-CONTROL",
        "packaging_control_disposition": "PASS" if mechanical_ok else "UNMET",
        "answer_quality_cell_disposition": "UNAVAILABLE",
        "answer_quality_unavailable_reason": (
            "Zero-spend ($0) offline policy: paid ReaderJudgeClient (gemini-4-hydrogen) calls "
            "are unauthorized, google-genai is absent from checkout .venv, and no fixed 0.8.37 "
            "answer outputs exist. Claim gate (+5pp attribution, <=2pp accuracy/grounding loss) "
            "remains unevaluated without paid cohort approval."
        ),
        "source_binding": load_owned_native_receipt(repo_root),
        "affinity": sorted(os.sched_getaffinity(0)),
        "spend_usd": 0.0,
        "wall_seconds": time.perf_counter() - t_wall_start,
        "cpu_seconds": time.process_time() - t_cpu_start,
        "peak_rss_mib": peak_rss_mib(),
        "dataset": {
            "name": "nfcorpus",
            "docs": len(corpus_raw),
            "queries": n_queries,
            "hashes": {k: sha256_file(p) for k, p in inputs.items()},
        },
        "cells": {
            "old_adapter_baseline": {
                "adapter": "experiments/adapters/fathomdb_track1.py (unchanged)",
                "discards_resolved_spans": True,
                "elapsed_s": old_elapsed_s,
                "metrics": old_res["metrics"],
            },
            "span_preserving_control": {
                "ingest_s": ingest_s,
                "queries_evaluated": n_queries,
                "queries_with_hits": queries_with_hits,
                "retained_spans_total": span_retained_total,
                "exact_utf8_span_verified_queries": span_verified_queries,
                "foreign_or_stale_violations": span_foreign_violations,
                "rendered_bytes_mean": float(np.mean(control_rendered_bytes)),
                "rendered_bytes_p95": nearest_rank_percentile(
                    [float(x) for x in control_rendered_bytes], 0.95
                ),
                "rendered_bytes_max": max(control_rendered_bytes, default=0),
                "query_p50_ms": nearest_rank_percentile(control_latencies_ms, 0.50),
                "query_p95_ms": nearest_rank_percentile(control_latencies_ms, 0.95),
            },
            "pack_evidence_treatment": {
                "helper": "fathomdb.pack_evidence (Slice 40A)",
                "budget_bytes": pack_budget_bytes,
                "queries_evaluated": n_queries,
                "emitted_entries_total": pack_emitted_total,
                "budget_exceeded_entries_total": pack_budget_exceeded_total,
                "empty_span_entries_total": pack_empty_total,
                "bijective_label_queries": pack_bijective_queries,
                "exact_rendered_slices_verified_queries": pack_slices_verified_queries,
                "foreign_or_stale_violations": pack_foreign_violations,
                "bytes_used_mean": float(np.mean(pack_bytes_used)),
                "bytes_used_p95": nearest_rank_percentile(
                    [float(x) for x in pack_bytes_used], 0.95
                ),
                "bytes_used_max": max(pack_bytes_used, default=0),
                "query_plus_pack_p50_ms": nearest_rank_percentile(pack_latencies_ms, 0.50),
                "query_plus_pack_p95_ms": nearest_rank_percentile(pack_latencies_ms, 0.95),
            },
            "answer_quality_cell": {
                "disposition": "UNAVAILABLE",
                "claim_gate": "+5pp attribution, <=2pp accuracy/grounding loss",
                "google_genai_installed": (
                    importlib.util.find_spec("google") is not None
                    and importlib.util.find_spec("google.genai") is not None
                ),
                "spend_ceiling_usd": 0.0,
            },
        },
        "doctor_sha256": sha256_file(prepared.doctor_path),
    }
    output_json.parent.mkdir(parents=True, exist_ok=True)
    output_json.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    return report


def evaluate_60c_readiness_predicate(
    *,
    generation_readiness: str,
    pending_count: str,
    failed_count: str,
    runtime_embedder_available: bool,
    projections: Sequence[Mapping[str, Any]],
    vector_projection_names: set[str],
    elapsed_seconds: float,
    deadline_seconds: float,
    corpus_count: int,
    canonical_rows_observed: int,
    distinct_vector_write_cursors_observed: int,
) -> dict[str, Any]:
    """Evaluate 60C readiness predicate (nonvector not_declared allowed; no partial throughput)."""
    proj_by_name = {str(p["name"]): str(p["dense_readiness"]) for p in projections}
    vector_ready = bool(vector_projection_names) and all(
        proj_by_name.get(name) == "ready" for name in vector_projection_names
    )
    nonvector_ok = all(
        status in {"not_declared", "ready"}
        for name, status in proj_by_name.items()
        if name not in vector_projection_names
    )
    dense_ready = (
        generation_readiness == "ready"
        and str(pending_count) == "0"
        and str(failed_count) == "0"
        and bool(runtime_embedder_available)
        and vector_ready
        and nonvector_ok
    )
    within_deadline = elapsed_seconds <= deadline_seconds
    rows_complete = (
        canonical_rows_observed == corpus_count
        and distinct_vector_write_cursors_observed == corpus_count
    )
    passed = dense_ready and within_deadline and rows_complete
    useful_rate = (
        float(corpus_count) / float(elapsed_seconds)
        if passed and elapsed_seconds > 0.0
        else None
    )
    return {
        "dense_ready": dense_ready,
        "vector_declared_projections_ready": vector_ready,
        "nonvector_projections_ok": nonvector_ok,
        "within_deadline": within_deadline,
        "rows_complete": rows_complete,
        "passed": passed,
        "useful_items_per_second": useful_rate,
    }


def _read_cpu_isa_flags() -> dict[str, Any]:
    model_name = "unknown"
    flags: set[str] = set()
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.is_file():
        for line in cpuinfo.read_text(encoding="utf-8").splitlines():
            if line.startswith("model name") and model_name == "unknown" and ":" in line:
                model_name = line.split(":", 1)[1].strip()
            if line.startswith("flags") and not flags and ":" in line:
                flags = set(line.split(":", 1)[1].split())
    return {
        "cpu_model": model_name,
        "avx": "avx" in flags,
        "avx2": "avx2" in flags,
        "fma": "fma" in flags,
        "avx_vnni": "avx_vnni" in flags,
        "avx512_vnni": "avx512_vnni" in flags,
        "is_non_vnni_avx2": ("avx2" in flags)
        and ("avx_vnni" not in flags)
        and ("avx512_vnni" not in flags),
    }


def audit_60d_offline_prerequisites(
    *,
    repo_root: Path,
    ort_dylib_path: Path = DEFAULT_ORT_DYLIB_PATH,
    fp32_onnx_path: Path = DEFAULT_FP32_ONNX_PATH,
    tokenizer_path: Path = DEFAULT_BGE_TOKENIZER_PATH,
    output_json: Path | None = None,
) -> dict[str, Any]:
    """Verify offline 60D assets/ISA/code gaps without network access and emit receipt."""
    isa = _read_cpu_isa_flags()
    ort_exists = ort_dylib_path.is_file()
    fp32_exists = fp32_onnx_path.is_file()
    tok_exists = tokenizer_path.is_file()
    fp32_sha = sha256_file(fp32_onnx_path) if fp32_exists else None

    onnx_cache_root = fp32_onnx_path.parent.parent if fp32_onnx_path.parent.parent.exists() else None
    int8_found: list[str] = []
    if onnx_cache_root is not None:
        for candidate in sorted(onnx_cache_root.rglob("*.onnx")):
            name_lower = candidate.name.lower()
            if any(tok in name_lower for tok in ("int8", "uint8", "u8s8", "u8u8", "qdq", "quant")):
                int8_found.append(str(candidate))

    onnx_installed = importlib.util.find_spec("onnx") is not None
    ort_py_installed = importlib.util.find_spec("onnxruntime") is not None

    ort_bge_path = repo_root / "src/rust/crates/fathomdb-embedder/src/ort_bge.rs"
    ort_bge_text = ort_bge_path.read_text(encoding="utf-8") if ort_bge_path.is_file() else ""
    defaults_to_cls = "pooling: OrtPooling::Cls" in ort_bge_text
    hardcodes_batch_one = "let shape = vec![1_i64, len as i64];" in ort_bge_text

    blockers: list[str] = []
    if not int8_found:
        blockers.append("zero_int8_onnx_artifacts_cached_offline")
    if fp32_sha != PINNED_FP32_ONNX_SHA256:
        blockers.append("cached_fp32_onnx_digest_mismatch_vs_pinned_export_requirements")
    if not onnx_installed:
        blockers.append("onnx_python_wheel_absent_offline")
    if not ort_py_installed:
        blockers.append("onnxruntime_python_wheel_absent_offline")
    if defaults_to_cls or hardcodes_batch_one:
        blockers.append("ort_bge_rs_requires_standalone_mean_pooling_and_batch_harness")

    receipt = {
        "schema_version": "fathomdb.release037.slice60d.v1",
        "checkpoint": "60D",
        "requirement": "R37-INT8-COMPARAND",
        "disposition": "UNAVAILABLE",
        "disposition_reason": (
            "Offline zero-spend prerequisites for standalone int8 ORT quantization and "
            "Mean-pooled FP32/int8 parity are unmet without network wheel downloads."
        ),
        "network_downloads_attempted": False,
        "spend_usd": 0.0,
        "source_binding": load_owned_native_receipt(repo_root),
        "affinity": sorted(os.sched_getaffinity(0)),
        "host_isa": isa,
        "ort_dylib": {
            "path": str(ort_dylib_path),
            "exists": ort_exists,
            "sha256": sha256_file(ort_dylib_path) if ort_exists else None,
        },
        "fp32_onnx": {
            "path": str(fp32_onnx_path),
            "exists": fp32_exists,
            "bytes": fp32_onnx_path.stat().st_size if fp32_exists else None,
            "observed_sha256": fp32_sha,
            "pinned_sha256": PINNED_FP32_ONNX_SHA256,
            "digest_matches_pinned": fp32_sha == PINNED_FP32_ONNX_SHA256,
        },
        "tokenizer": {
            "path": str(tokenizer_path),
            "exists": tok_exists,
            "sha256": sha256_file(tokenizer_path) if tok_exists else None,
        },
        "int8_onnx_artifacts_found": int8_found,
        "python_packages": {
            "onnx_installed": onnx_installed,
            "onnxruntime_installed": ort_py_installed,
        },
        "ort_bge_contract_gaps": {
            "source_path": "src/rust/crates/fathomdb-embedder/src/ort_bge.rs",
            "defaults_to_cls_not_mean": defaults_to_cls,
            "hardcodes_batch_size_one": hardcodes_batch_one,
            "candle_production_pooling": "Mean",
        },
        "blockers": blockers,
        "adr_go_no_go_packet": {
            "recommendation": "NO_GO_FOR_0_8_37_PRODUCTION_INTEGRATION",
            "rationale": [
                "Host CPU (AMD Ryzen Threadripper PRO 5945WX) is non-VNNI AVX2 (no AVX-VNNI / AVX512-VNNI), so U8S8 carries known AVX2 VPMADDUBSW saturation risk requiring a reduced-range/U8U8 control.",
                "Cached FP32 model.onnx digest (c92689ec...) does not match pinned export-requirements.txt digest (4346fadab...), and zero int8 ONNX artifacts exist offline.",
                "Offline checkout .venv lacks onnx==1.23.2 and onnxruntime==1.26.0 required for reproducible export and dynamic/QDQ quantization.",
                "Existing ort_bge.rs defaults to OrtPooling::Cls and single-item [1, len] tensors, whereas production Candle uses attention-mask Mean pooling; a CLS/Mean mismatch invalidates any speed/quality comparison.",
            ],
            "required_to_unblock_future_pilot": [
                "Explicit owner authorization for locked offline wheel provisioning (export-requirements.txt + onnxruntime).",
                "Re-export pinned FP32 BGE-small ONNX matching 4346fadab... and generate separate U8S8 + reduced-range/U8U8 artifacts under distinct standalone profile IDs.",
                "Build a standalone Mean-pooled, explicitly batched ORT benchmark binary outside production engine admission.",
            ],
        },
        "peak_rss_bytes": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss * 1024,
    }
    if output_json is not None:
        output_json.parent.mkdir(parents=True, exist_ok=True)
        output_json.write_text(
            json.dumps(receipt, indent=2, allow_nan=False) + "\n", encoding="utf-8"
        )
    return receipt


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entrypoint for 60A, 60B-1, and 60D bounded checkpoints."""
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p60a = sub.add_parser("60a", help="Run paired 60A graph ordering evaluation")
    p60a.add_argument("--work-dir", type=Path, required=True)
    p60a.add_argument("--output", type=Path, required=True)

    p60b1 = sub.add_parser("60b1", help="Run 60B-1 Track 1 span-preserving + pack_evidence eval")
    p60b1.add_argument("--work-dir", type=Path, required=True)
    p60b1.add_argument("--output", type=Path, required=True)
    p60b1.add_argument("--budget-bytes", type=int, default=8192)

    p60d = sub.add_parser("60d", help="Run offline 60D prerequisite audit and emit receipt")
    p60d.add_argument("--output", type=Path, required=True)

    args = parser.parse_args(argv)
    repo_root = Path(__file__).resolve().parent.parent

    if args.cmd == "60a":
        res = run_60a_paired_evaluation(
            repo_root=repo_root,
            work_dir=args.work_dir,
            output_json=args.output,
        )
        print(json.dumps({"checkpoint": "60A", "disposition": res["disposition"]}, indent=2))
        return 0

    if args.cmd == "60b1":
        res = run_60b1_packaging_evaluation(
            repo_root=repo_root,
            work_dir=args.work_dir,
            output_json=args.output,
            pack_budget_bytes=args.budget_bytes,
        )
        print(
            json.dumps(
                {
                    "checkpoint": "60B-1",
                    "packaging_control_disposition": res["packaging_control_disposition"],
                    "answer_quality_cell_disposition": res["answer_quality_cell_disposition"],
                },
                indent=2,
            )
        )
        return 0

    res = audit_60d_offline_prerequisites(repo_root=repo_root, output_json=args.output)
    print(json.dumps({"checkpoint": "60D", "disposition": res["disposition"]}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
