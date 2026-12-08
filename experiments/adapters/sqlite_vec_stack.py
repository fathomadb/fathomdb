"""Track 1 SQLite + FTS5 + sqlite-vec DIY RRF/hybrid competitive adapter."""

from __future__ import annotations

import sqlite3
import time
from pathlib import Path
from typing import Any

from experiments.adapters import sqlite_fts5

DEFAULT_EMBED_DIM = 384


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 1 SQLite FTS5 + sqlite-vec (DIY RRF) benchmark cell."""
    import sqlite_vec

    workload = definition["workload"]
    settings = definition["settings"]
    search_mode = str(workload["search_mode"])
    if search_mode not in {"fts", "vector", "hybrid"}:
        raise ValueError(f"sqlite_vec_stack unsupported search_mode: {search_mode!r}")

    rrf_k = int(settings.get("rrf_k", 60))
    embed_dim = int(settings.get("embed_dim", DEFAULT_EMBED_DIM))
    corpus_precomputed = 0
    corpus_total = 0
    query_precomputed = 0
    query_total = 0

    artifact_root = Path(artifact_root)
    artifact_root.mkdir(parents=True, exist_ok=True)
    db_path = artifact_root / "sqlite_vec_stack.db"
    if db_path.exists():
        db_path.unlink()

    conn = sqlite3.connect(str(db_path))
    conn.row_factory = sqlite3.Row
    conn.enable_load_extension(True)
    sqlite_vec.load(conn)
    conn.enable_load_extension(False)

    try:
        conn.execute(
            """
            CREATE TABLE documents (
                doc_id TEXT PRIMARY KEY,
                body TEXT NOT NULL,
                revision_id TEXT NOT NULL,
                source_offset INTEGER NOT NULL,
                scope TEXT NOT NULL,
                kind TEXT NOT NULL
            )
            """
        )
        conn.execute(
            """
            CREATE VIRTUAL TABLE documents_fts USING fts5(
                doc_id UNINDEXED,
                body,
                revision_id UNINDEXED,
                source_offset UNINDEXED,
                scope UNINDEXED,
                kind UNINDEXED
            )
            """
        )
        vec_table_created = False

        def _ensure_vec_table(dim: int) -> None:
            nonlocal vec_table_created
            if not vec_table_created:
                conn.execute(
                    f"""
                    CREATE VIRTUAL TABLE documents_vec USING vec0(
                        doc_id TEXT PRIMARY KEY,
                        embedding float[{dim}]
                    )
                    """
                )
                vec_table_created = True

        def _ingest(corpus: list[dict[str, Any]]) -> float:
            nonlocal embed_dim, corpus_precomputed, corpus_total
            embed_dim = sqlite_fts5.validate_embedding_dim(corpus, default_dim=embed_dim)
            corpus_total = len(corpus)
            corpus_precomputed = sum(1 for d in corpus if d.get("embedding") is not None)
            _ensure_vec_table(embed_dim)

            t0 = time.perf_counter()
            with conn:
                conn.executemany(
                    """
                    INSERT INTO documents (doc_id, body, revision_id, source_offset, scope, kind)
                    VALUES (?, ?, ?, ?, ?, ?)
                    """,
                    [
                        (
                            d["id"],
                            d["body"],
                            d["revision_id"],
                            d["source_offset"],
                            d["scope"],
                            d["kind"],
                        )
                        for d in corpus
                    ],
                )
                conn.executemany(
                    """
                    INSERT INTO documents_fts (doc_id, body, revision_id, source_offset, scope, kind)
                    VALUES (?, ?, ?, ?, ?, ?)
                    """,
                    [
                        (
                            d["id"],
                            d["body"],
                            d["revision_id"],
                            d["source_offset"],
                            d["scope"],
                            d["kind"],
                        )
                        for d in corpus
                    ],
                )
                conn.executemany(
                    "INSERT INTO documents_vec (doc_id, embedding) VALUES (?, ?)",
                    [
                        (
                            d["id"],
                            sqlite_vec.serialize_float32(
                                d["embedding"]
                                if d.get("embedding") is not None
                                else sqlite_fts5.deterministic_embedding(d["body"], dim=embed_dim)
                            ),
                        )
                        for d in corpus
                    ],
                )
            return time.perf_counter() - t0

        def _fts_hits(query: dict[str, Any], limit: int) -> list[dict[str, Any]]:
            fts_q = sqlite_fts5._fts5_query(query["text"])
            if fts_q is None:
                return []
            clauses = ["documents_fts MATCH ?"]
            params: list[Any] = [fts_q]
            if query.get("scope") is not None:
                clauses.append("d.scope = ?")
                params.append(query["scope"])
            if query.get("kind") is not None:
                clauses.append("d.kind = ?")
                params.append(query["kind"])
            params.append(limit)
            rows = conn.execute(
                f"""
                SELECT d.doc_id, d.body, d.revision_id, d.source_offset, d.scope, d.kind,
                       -bm25(documents_fts) AS score
                FROM documents_fts
                JOIN documents d ON d.doc_id = documents_fts.doc_id
                WHERE {' AND '.join(clauses)}
                ORDER BY bm25(documents_fts) ASC, d.doc_id ASC
                LIMIT ?
                """,
                params,
            ).fetchall()
            return [
                {
                    "id": str(r["doc_id"]),
                    "body": str(r["body"]),
                    "revision_id": str(r["revision_id"]),
                    "source_offset": int(r["source_offset"]),
                    "scope": str(r["scope"]),
                    "kind": str(r["kind"]),
                    "score": float(r["score"]),
                }
                for r in rows
            ]

        def _vec_hits(query: dict[str, Any], limit: int) -> list[dict[str, Any]]:
            nonlocal query_precomputed, query_total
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
            pool_k = max(limit * 5, 50)
            vec_rows = conn.execute(
                """
                SELECT doc_id, distance
                FROM documents_vec
                WHERE embedding MATCH ?
                  AND k = ?
                ORDER BY distance ASC
                """,
                (sqlite_vec.serialize_float32(q_vec), pool_k),
            ).fetchall()
            if not vec_rows:
                return []
            dist_by_id = {str(r["doc_id"]): float(r["distance"]) for r in vec_rows}
            placeholders = ", ".join("?" for _ in dist_by_id)
            clauses = [f"doc_id IN ({placeholders})"]
            params: list[Any] = list(dist_by_id.keys())
            if query.get("scope") is not None:
                clauses.append("scope = ?")
                params.append(query["scope"])
            if query.get("kind") is not None:
                clauses.append("kind = ?")
                params.append(query["kind"])
            doc_rows = conn.execute(
                f"""
                SELECT doc_id, body, revision_id, source_offset, scope, kind
                FROM documents
                WHERE {' AND '.join(clauses)}
                """,
                params,
            ).fetchall()
            hits = [
                {
                    "id": str(r["doc_id"]),
                    "body": str(r["body"]),
                    "revision_id": str(r["revision_id"]),
                    "source_offset": int(r["source_offset"]),
                    "scope": str(r["scope"]),
                    "kind": str(r["kind"]),
                    "score": 1.0 / (1.0 + max(0.0, dist_by_id[str(r["doc_id"])])),
                }
                for r in doc_rows
            ]
            hits.sort(key=lambda h: (-h["score"], h["id"]))
            return hits[:limit]

        def _search(query: dict[str, Any], top_k: int) -> list[dict[str, Any]]:
            if search_mode == "fts":
                return _fts_hits(query, top_k)
            if search_mode == "vector":
                return _vec_hits(query, top_k)

            # DIY Reciprocal Rank Fusion (RRF)
            pool_k = max(top_k * 3, 20)
            fts_list = _fts_hits(query, pool_k)
            vec_list = _vec_hits(query, pool_k)
            fused_scores: dict[str, float] = {}
            by_id: dict[str, dict[str, Any]] = {}
            for rank, hit in enumerate(fts_list, start=1):
                doc_id = hit["id"]
                by_id[doc_id] = hit
                fused_scores[doc_id] = fused_scores.get(doc_id, 0.0) + 1.0 / (rrf_k + rank)
            for rank, hit in enumerate(vec_list, start=1):
                doc_id = hit["id"]
                by_id.setdefault(doc_id, hit)
                fused_scores[doc_id] = fused_scores.get(doc_id, 0.0) + 1.0 / (rrf_k + rank)

            merged: list[dict[str, Any]] = []
            for doc_id, rrf_score in fused_scores.items():
                entry = dict(by_id[doc_id])
                entry["score"] = rrf_score
                merged.append(entry)
            merged.sort(key=lambda h: (-h["score"], h["id"]))
            return merged[:top_k]

        def _storage_bytes() -> int:
            return sum(
                p.stat().st_size for p in artifact_root.glob("sqlite_vec_stack.db*") if p.is_file()
            )

        return sqlite_fts5.evaluate_track1_run(
            definition,
            inputs,
            artifact_root,
            context=context,
            product_version=f"sqlite3-{sqlite3.sqlite_version}+vec-{getattr(sqlite_vec, '__version__', 'unknown')}",
            ingest_fn=_ingest,
            search_fn=_search,
            storage_bytes_fn=_storage_bytes,
            extra_summary=lambda: {
                "sqlite_version": sqlite3.sqlite_version,
                "sqlite_vec_version": getattr(sqlite_vec, "__version__", "unknown"),
                "rrf_k": rrf_k,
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
    finally:
        conn.close()
