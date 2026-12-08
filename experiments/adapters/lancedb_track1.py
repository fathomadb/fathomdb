"""Track 1 LanceDB + PyArrow embedded FTS/vector/hybrid competitive adapter."""

from __future__ import annotations

import time
from pathlib import Path
from typing import Any

from experiments.adapters import sqlite_fts5

DEFAULT_EMBED_DIM = 384


def _sql_quote(value: str) -> str:
    return "'" + value.replace("'", "''") + "'"


def _build_where_clause(query: dict[str, Any]) -> str | None:
    clauses: list[str] = []
    if query.get("scope") is not None:
        clauses.append(f"scope = {_sql_quote(str(query['scope']))}")
    if query.get("kind") is not None:
        clauses.append(f"kind = {_sql_quote(str(query['kind']))}")
    return " AND ".join(clauses) if clauses else None


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 1 LanceDB embedded FTS/vector/hybrid benchmark cell."""
    import lancedb
    import pyarrow as pa

    workload = definition["workload"]
    settings = definition["settings"]
    search_mode = str(workload["search_mode"])
    if search_mode not in {"fts", "vector", "hybrid"}:
        raise ValueError(f"lancedb_track1 unsupported search_mode: {search_mode!r}")

    embed_dim = int(settings.get("embed_dim", DEFAULT_EMBED_DIM))
    corpus_precomputed = 0
    corpus_total = 0
    query_precomputed = 0
    query_total = 0
    artifact_root = Path(artifact_root)
    db_dir = artifact_root / "lancedb_data"
    db_dir.mkdir(parents=True, exist_ok=True)
    db = lancedb.connect(str(db_dir))
    table_holder: dict[str, Any] = {"table": None}

    def _ingest(corpus: list[dict[str, Any]]) -> float:
        nonlocal embed_dim, corpus_precomputed, corpus_total
        embed_dim = sqlite_fts5.validate_embedding_dim(corpus, default_dim=embed_dim)
        corpus_total = len(corpus)
        corpus_precomputed = sum(1 for d in corpus if d.get("embedding") is not None)

        vectors = [
            (
                d["embedding"]
                if d.get("embedding") is not None
                else sqlite_fts5.deterministic_embedding(d["body"], dim=embed_dim)
            )
            for d in corpus
        ]
        schema = pa.schema(
            [
                pa.field("id", pa.string()),
                pa.field("body", pa.string()),
                pa.field("revision_id", pa.string()),
                pa.field("source_offset", pa.int64()),
                pa.field("scope", pa.string()),
                pa.field("kind", pa.string()),
                pa.field("vector", pa.list_(pa.float32(), embed_dim)),
            ]
        )
        pa_table = pa.table(
            {
                "id": [d["id"] for d in corpus],
                "body": [d["body"] for d in corpus],
                "revision_id": [d["revision_id"] for d in corpus],
                "source_offset": [int(d["source_offset"]) for d in corpus],
                "scope": [d["scope"] for d in corpus],
                "kind": [d["kind"] for d in corpus],
                "vector": vectors,
            },
            schema=schema,
        )
        t0 = time.perf_counter()
        table = db.create_table("documents", data=pa_table, mode="overwrite")
        if search_mode in {"fts", "hybrid"}:
            table.create_fts_index("body", replace=True)
        table_holder["table"] = table
        return time.perf_counter() - t0

    def _search(query: dict[str, Any], top_k: int) -> list[dict[str, Any]]:
        nonlocal query_precomputed, query_total
        table = table_holder["table"]
        if table is None:
            return []
        if search_mode == "fts":
            builder = table.search(query["text"], query_type="fts")
        else:
            query_total += 1
            raw_emb = query.get("embedding")
            if raw_emb is not None:
                if len(raw_emb) != embed_dim:
                    raise ValueError(
                        f"query {query.get('id')!r} embedding dimension {len(raw_emb)} != {embed_dim}"
                    )
                query_precomputed += 1
                q_vec = raw_emb
            else:
                q_vec = sqlite_fts5.deterministic_embedding(query["text"], dim=embed_dim)
            if search_mode == "vector":
                builder = table.search(q_vec, query_type="vector")
            else:
                builder = table.search(query_type="hybrid").vector(q_vec).text(query["text"])

        where_clause = _build_where_clause(query)
        if where_clause is not None:
            builder = builder.where(where_clause, prefilter=True)

        rows = builder.limit(top_k).to_list()
        hits: list[dict[str, Any]] = []
        for row in rows:
            raw_score = row.get("_relevance_score", row.get("_score"))
            if raw_score is None and "_distance" in row:
                raw_score = 1.0 / (1.0 + max(0.0, float(row["_distance"])))
            hits.append(
                {
                    "id": str(row["id"]),
                    "body": str(row["body"]),
                    "revision_id": str(row["revision_id"]),
                    "source_offset": int(row["source_offset"]),
                    "scope": str(row["scope"]),
                    "kind": str(row["kind"]),
                    "score": float(raw_score if raw_score is not None else 0.0),
                }
            )
        return hits

    def _storage_bytes() -> int:
        return sum(p.stat().st_size for p in db_dir.rglob("*") if p.is_file())

    return sqlite_fts5.evaluate_track1_run(
        definition,
        inputs,
        artifact_root,
        context=context,
        product_version=f"lancedb-{getattr(lancedb, '__version__', 'unknown')}",
        ingest_fn=_ingest,
        search_fn=_search,
        storage_bytes_fn=_storage_bytes,
        extra_summary=lambda: {
            "lancedb_version": getattr(lancedb, "__version__", "unknown"),
            "pyarrow_version": getattr(pa, "__version__", "unknown"),
            "embed_mode": sqlite_fts5.resolve_vector_embed_mode(
                corpus_has_precomputed=corpus_precomputed,
                corpus_total=corpus_total,
                query_has_precomputed=query_precomputed,
                query_total=query_total,
                search_mode=search_mode,
            ),
            "embed_dim": embed_dim,
        },
    )
