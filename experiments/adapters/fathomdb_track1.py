"""Track 1 FathomDB competitive adapter using prepare_test_database and resolve_evidence*."""

from __future__ import annotations

import os
import shutil
import time
from pathlib import Path
from typing import Any

import fathomdb
from fathomdb import (
    Engine,
    EvidenceResolveManyRequestV1,
    EvidenceResolveRequestV1,
    EvidenceSearchRequestV1,
    ProjectionSpec,
    PropertyPredicate,
    ReadContextV1,
    ReadView,
    SearchFilter,
)

from experiments.adapters import sqlite_fts5
from experiments.fathomdb_test_setup import prepare_test_database


def _build_filter(query: dict[str, Any]) -> SearchFilter | None:
    predicates: list[PropertyPredicate] = []
    if query.get("scope") is not None:
        predicates.append(
            PropertyPredicate(key="scope", op="eq", value=str(query["scope"]))
        )
    kind = str(query["kind"]) if query.get("kind") is not None else None
    if kind is None and not predicates:
        return None
    return SearchFilter(kind=kind, property_predicates=predicates)


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 1 FathomDB benchmark cell with prepare_test_database and resolve_evidence*."""
    workload = definition["workload"]
    settings = definition["settings"]
    search_mode = str(workload["search_mode"])
    if search_mode not in {"fts", "vector", "hybrid", "reranked", "hybrid_reranked"}:
        raise ValueError(f"fathomdb_track1 unsupported search_mode: {search_mode!r}")

    if "fathomdb_bin" in settings:
        raise ValueError("fathomdb_bin must not be placed in safe settings")

    embed_device = str(settings.get("embed_device", "cpu"))
    rerank_device = str(settings.get("rerank_device", "cpu"))
    default_embedder = "none" if search_mode == "fts" else "default"
    embedder = str(settings.get("embedder", default_embedder))
    warm_cache = embedder == "default"
    check_reranker = search_mode in {"reranked", "hybrid_reranked"} or rerank_device != "cpu"
    fathomdb_bin = str(
        (context or {}).get("fathomdb_bin")
        or os.environ.get("FATHOMDB_BIN")
        or shutil.which("fathomdb")
        or "fathomdb"
    )

    artifact_root = Path(artifact_root)
    artifact_root.mkdir(parents=True, exist_ok=True)
    prepared = prepare_test_database(
        artifact_root,
        test_id="fathomdb-track1",
        embed_device=embed_device,
        rerank_device=rerank_device,
        embedder=embedder,
        warm_cache=warm_cache,
        check_reranker=check_reranker,
        fathomdb_bin=fathomdb_bin,
    )

    rerank_depth = int(
        settings.get(
            "rerank_depth",
            int(workload["top_k"]) if search_mode in {"reranked", "hybrid_reranked"} else 0,
        )
    )
    alpha = settings.get("alpha")
    if alpha is None:
        if search_mode == "vector":
            alpha = 1.0
        elif search_mode in {"hybrid", "reranked", "hybrid_reranked"}:
            alpha = 0.5
    use_evidence_resolve = bool(
        settings.get(
            "resolve_evidence",
            definition["scoreboard"] in {"retrieval", "answer"},
        )
    )

    engine = Engine.open(
        str(prepared.database_path), use_default_embedder=(embedder == "default")
    )
    evidence_resolved_count = 0
    try:
        engine.configure_projections(
            [ProjectionSpec(name="scope", roles=frozenset({"filterable"}))]
        )

        def _ingest(corpus: list[dict[str, Any]]) -> float:
            rows = [
                {
                    "kind": d["kind"],
                    "body": d["body"],
                    "logical_id": d["id"],
                    "source_id": d["source_id"],
                    "properties": {
                        "revision_id": d["revision_id"],
                        "source_offset": int(d["source_offset"]),
                        "scope": d["scope"],
                    },
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": d["revision_id"],
                        "source_version_id": f"{d['source_id']}:v1",
                    },
                }
                for d in corpus
            ]
            t0 = time.perf_counter()
            engine.write(rows)
            engine.drain(timeout_s=30)
            return time.perf_counter() - t0

        def _search(query: dict[str, Any], top_k: int) -> list[dict[str, Any]]:
            nonlocal evidence_resolved_count
            flt = _build_filter(query)
            q_text = query["text"]

            if search_mode == "fts" and not use_evidence_resolve:
                res = engine.search_text_only(q_text, filter=flt, limit=top_k)
                raw_hits = res.results
                resolved_by_index: dict[int, dict[str, Any]] = {}
            elif use_evidence_resolve and search_mode == "fts":
                ctx = engine.freeze_read_context(
                    ReadContextV1(view=ReadView(), eligibility=flt or SearchFilter())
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
                raw_hits = ev_res.search_result.results
                resolved_by_index = {}
                if len(ev_res.evidence) == 1:
                    ev_item = ev_res.evidence[0]
                    resolved = engine.resolve_evidence(
                        EvidenceResolveRequestV1(
                            evidence_ref=ev_item.evidence_ref, context=ctx
                        )
                    )
                    resolved_by_index[ev_item.result_index] = {
                        "revision_id": resolved.artifact_revision_id,
                        "properties": resolved.properties or {},
                    }
                    evidence_resolved_count += 1
                elif len(ev_res.evidence) > 1:
                    items = engine.resolve_evidence_many(
                        EvidenceResolveManyRequestV1(
                            evidence_refs=[e.evidence_ref for e in ev_res.evidence],
                            context=ctx,
                        )
                    )
                    for ev_item, item in zip(ev_res.evidence, items, strict=True):
                        if item.status == "resolved" and item.resolved is not None:
                            resolved_by_index[ev_item.result_index] = {
                                "revision_id": item.resolved.artifact_revision_id,
                                "properties": item.resolved.properties or {},
                            }
                            evidence_resolved_count += 1
            else:
                res = engine.search(
                    q_text,
                    filter=flt,
                    rerank_depth=rerank_depth,
                    alpha=float(alpha) if alpha is not None else None,
                    limit=top_k,
                )
                raw_hits = res.results
                resolved_by_index = {}
                if use_evidence_resolve and raw_hits:
                    ctx = engine.freeze_read_context(
                        ReadContextV1(view=ReadView(), eligibility=flt or SearchFilter())
                    )
                    ev_res = engine.search_with_evidence(
                        EvidenceSearchRequestV1(
                            query=q_text,
                            context=ctx,
                            limit=top_k,
                            rerank_depth=rerank_depth,
                            alpha=float(alpha) if alpha is not None else 0.5,
                        )
                    )
                    if ev_res.evidence:
                        items = engine.resolve_evidence_many(
                            EvidenceResolveManyRequestV1(
                                evidence_refs=[e.evidence_ref for e in ev_res.evidence],
                                context=ctx,
                            )
                        )
                        for ev_item, item in zip(ev_res.evidence, items, strict=True):
                            if item.status == "resolved" and item.resolved is not None:
                                resolved_by_index[ev_item.result_index] = {
                                    "revision_id": item.resolved.artifact_revision_id,
                                    "properties": item.resolved.properties or {},
                                }
                                evidence_resolved_count += 1

            hits: list[dict[str, Any]] = []
            for idx, hit in enumerate(raw_hits):
                props = dict(hit.properties or {})
                ev_info = resolved_by_index.get(idx, {})
                ev_props = ev_info.get("properties", {})
                hits.append(
                    {
                        "id": str(hit.id.value),
                        "body": str(hit.body),
                        "revision_id": str(
                            ev_info.get("revision_id")
                            or props.get("revision_id")
                            or ev_props.get("revision_id")
                            or ""
                        ),
                        "source_offset": int(
                            props.get("source_offset", ev_props.get("source_offset", 0))
                        ),
                        "scope": str(props.get("scope", ev_props.get("scope", "default"))),
                        "kind": str(hit.kind),
                        "score": float(hit.score),
                    }
                )
            return hits

        def _storage_bytes() -> int:
            return sum(
                p.stat().st_size
                for p in prepared.database_path.parent.glob("fathomdb.sqlite*")
                if p.is_file()
            )

        return sqlite_fts5.evaluate_track1_run(
            definition,
            inputs,
            artifact_root,
            context=context,
            product_version=fathomdb.__version__,
            ingest_fn=_ingest,
            search_fn=_search,
            storage_bytes_fn=_storage_bytes,
            extra_summary=lambda: {
                "fathomdb_version": fathomdb.__version__,
                "doctor_sha256": sqlite_fts5.digest_file(prepared.doctor_path),
                "config_sha256_setup": sqlite_fts5.digest_file(prepared.config_path),
                "evidence_resolved_count": evidence_resolved_count,
            },
        )
    finally:
        engine.close()
