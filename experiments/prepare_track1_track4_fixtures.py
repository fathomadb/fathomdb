"""Stage deterministic Track 1 and Track 4 benchmark fixtures and instantiate portable configs."""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
from pathlib import Path
from typing import Any

from experiments import sdk_answer, sdk_benchmark

_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT_ROOT = Path.home() / ".cache/fathomdb-comp/0.8.35"
DEFAULT_NFCORPUS_SOURCE = Path.home() / ".cache/fathomdb-comp/nfcorpus-input"
DEFAULT_TC5_SOURCE = Path.home() / ".cache/fathomdb-comp/tc5-17272"
DEFAULT_BENCH_ROOT = Path("/mnt/data/worktrees/fathomdb-0.8.35-bench")

_SCALE_TIERS = {
    "1k": 1_000,
    "10k": 10_000,
    "50k": 50_000,
    "100k": 100_000,
}

_SMOKE_SCALE_TIERS = {
    "1k": 20,
    "10k": 24,
    "50k": 36,
    "100k": 48,
}


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _write_json(path: Path, payload: object) -> dict[str, str]:
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = (json.dumps(payload, indent=2, sort_keys=True, allow_nan=False) + "\n").encode(
        "utf-8"
    )
    path.write_bytes(raw)
    return {"path": str(path), "sha256": hashlib.sha256(raw).hexdigest()}


def _build_smoke_nfcorpus(out_dir: Path) -> dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)
    corpus = [
        {
            "id": f"MED-{1000 + idx}",
            "body": (
                f"Clinical nutrition study {idx}: dietary fiber, statin response, "
                f"and metabolic biomarker cohort {idx % 5}."
            ),
        }
        for idx in range(20)
    ]
    queries = [
        {"id": f"PLAIN-{idx}", "text": f"dietary fiber statin cohort {idx}"}
        for idx in range(5)
    ]
    gold = {
        f"PLAIN-{idx}": {
            f"MED-{1000 + idx}": 2,
            f"MED-{1000 + ((idx + 5) % 20)}": 1,
        }
        for idx in range(5)
    }
    c_bind = _write_json(out_dir / "corpus.json", corpus)
    q_bind = _write_json(out_dir / "queries.json", queries)
    g_bind = _write_json(out_dir / "gold.json", gold)
    manifest = {
        "schema_version": "comp01.nfcorpus-input.v1",
        "origin": "smoke_fallback",
        "counts": {
            "documents": len(corpus),
            "queries": len(queries),
            "judgments": sum(len(v) for v in gold.values()),
        },
        "sha256": {
            "corpus.json": c_bind["sha256"],
            "queries.json": q_bind["sha256"],
            "gold.json": g_bind["sha256"],
        },
    }
    m_bind = _write_json(out_dir / "manifest.json", manifest)
    return {
        "corpus": c_bind,
        "queries": q_bind,
        "gold": g_bind,
        "manifest": m_bind,
        "items": len(corpus),
        "queries_count": len(queries),
    }


def stage_track1_nfcorpus(
    output_root: Path,
    *,
    nfcorpus_source: Path = DEFAULT_NFCORPUS_SOURCE,
    smoke: bool = False,
) -> dict[str, Any]:
    """Stage Track 1 NFCorpus inputs, reusing cached nfcorpus-input when present."""
    out_dir = output_root / "track1" / "nfcorpus"
    required_files = ("corpus.json", "queries.json", "gold.json", "manifest.json")
    if not smoke and all((nfcorpus_source / fn).is_file() for fn in required_files):
        out_dir.mkdir(parents=True, exist_ok=True)
        bindings: dict[str, Any] = {}
        for fn in required_files:
            dst = out_dir / fn
            shutil.copy2(nfcorpus_source / fn, dst)
            bindings[fn.removesuffix(".json")] = {
                "path": str(dst),
                "sha256": _sha256_file(dst),
            }
        manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
        counts = manifest.get("counts", {})
        bindings["items"] = int(counts.get("documents", 3633))
        bindings["queries_count"] = int(counts.get("queries", 323))
        return bindings
    if smoke or not nfcorpus_source.exists():
        return _build_smoke_nfcorpus(out_dir)
    raise FileNotFoundError(f"incomplete nfcorpus source directory: {nfcorpus_source}")


def _load_tc5_seed(
    tc5_source: Path, *, smoke: bool
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    if not smoke and (tc5_source / "corpus.json").is_file() and (tc5_source / "queries.json").is_file():
        corpus = json.loads((tc5_source / "corpus.json").read_text(encoding="utf-8"))
        queries = json.loads((tc5_source / "queries.json").read_text(encoding="utf-8"))
        return corpus, queries
    corpus = [
        {
            "id": f"tc5-seed-{idx:05d}",
            "body": (
                f"Subject: Project update {idx}\n"
                f"Decision record for milestone {idx % 17} on shard {idx % 7} "
                f"covering QAConv topic_{idx % 13}."
            ),
        }
        for idx in range(64)
    ]
    queries = [
        {
            "id": f"tc5-q-{idx + 1:03d}",
            "text": f"Decision record for milestone {idx % 17} topic_{idx % 13}",
        }
        for idx in range(8)
    ]
    return corpus, queries


def stage_track1_scale_tiers(
    output_root: Path,
    *,
    tc5_source: Path = DEFAULT_TC5_SOURCE,
    smoke: bool = False,
) -> dict[str, dict[str, Any]]:
    """Stage Track 1 10k, 50k, and 100k scale tiers with derived_fixture disclosure."""
    seed_corpus, seed_queries = _load_tc5_seed(tc5_source, smoke=smoke)
    tier_counts = (
        {"10k": _SMOKE_SCALE_TIERS["10k"], "50k": _SMOKE_SCALE_TIERS["50k"], "100k": _SMOKE_SCALE_TIERS["100k"]}
        if smoke
        else {"10k": _SCALE_TIERS["10k"], "50k": _SCALE_TIERS["50k"], "100k": _SCALE_TIERS["100k"]}
    )
    results: dict[str, dict[str, Any]] = {}
    for tier, target_n in tier_counts.items():
        tier_dir = output_root / "track1" / tier
        tier_dir.mkdir(parents=True, exist_ok=True)
        docs: list[dict[str, Any]] = []
        for idx in range(target_n):
            base = seed_corpus[idx % len(seed_corpus)]
            if idx < len(seed_corpus):
                docs.append({"id": str(base["id"]), "body": str(base["body"])})
            else:
                docs.append(
                    {
                        "id": f"tc5-derived-{tier}-{idx:06d}",
                        "body": f"[derived-tier:{tier} seq:{idx}] {base['body']}",
                    }
                )
        queries = [
            {"id": str(q["id"]), "text": str(q["text"])}
            for q in seed_queries
        ]
        gold = {
            str(q["id"]): [docs[idx % len(docs)]["id"]]
            for idx, q in enumerate(queries)
        }
        c_bind = _write_json(tier_dir / "corpus.json", docs)
        q_bind = _write_json(tier_dir / "queries.json", queries)
        g_bind = _write_json(tier_dir / "gold.json", gold)
        origin = "derived_fixture" if tier in {"50k", "100k"} or len(seed_corpus) < target_n else "tc5_prefix"
        manifest = {
            "schema_version": "track1.scale.manifest.v1",
            "tier": tier,
            "origin": origin,
            "source_documents": len(seed_corpus),
            "documents": len(docs),
            "queries": len(queries),
            "sha256": {
                "corpus.json": c_bind["sha256"],
                "queries.json": q_bind["sha256"],
                "gold.json": g_bind["sha256"],
            },
        }
        m_bind = _write_json(tier_dir / "manifest.json", manifest)
        results[tier] = {
            "corpus": c_bind,
            "queries": q_bind,
            "gold": g_bind,
            "manifest": m_bind,
            "items": len(docs),
            "queries_count": len(queries),
        }
    return results


def stage_track1_design_controls_smoke(output_root: Path) -> dict[str, Any]:
    """Stage the 5-class Design-Controls smoke fixture sharing the HITL-03 schema."""
    out_dir = output_root / "track1" / "design_controls_smoke"
    out_dir.mkdir(parents=True, exist_ok=True)
    corpus = [
        {
            "id": "dc-exact-1",
            "body": "Ticket DC-EXACT-9042: rotation schedule uses key-slot-7 in us-central1.",
            "revision_id": "dc-exact-1:rev-1",
            "source_offset": 0,
            "scope": "default",
            "kind": "doc",
        },
        {
            "id": "dc-para-1",
            "body": "Cold-storage snapshots are retained for ninety days before automated archival.",
            "revision_id": "dc-para-1:rev-1",
            "source_offset": 0,
            "scope": "default",
            "kind": "doc",
        },
        {
            "id": "dc-rev-old",
            "body": "Primary failover region is eu-west1 per Q1 directive.",
            "revision_id": "dc-rev-1:r1",
            "source_offset": 0,
            "scope": "default",
            "kind": "doc",
            "valid_from": 1700000000,
            "valid_until": 1700000200,
        },
        {
            "id": "dc-rev-new",
            "body": "Primary failover region is us-east4 per Q3 directive.",
            "revision_id": "dc-rev-1:r2",
            "source_offset": 0,
            "scope": "default",
            "kind": "doc",
            "valid_from": 1700000200,
            "valid_until": 1800000000,
        },
        {
            "id": "dc-hop-a",
            "body": "Service Gateway-Alpha delegates token verification to Auth-Broker-Beta.",
            "revision_id": "dc-hop-a:rev-1",
            "source_offset": 0,
            "scope": "default",
            "kind": "doc",
        },
        {
            "id": "dc-hop-b",
            "body": "Auth-Broker-Beta stores signing certificates in HSM-Vault-Gamma.",
            "revision_id": "dc-hop-b:rev-1",
            "source_offset": 0,
            "scope": "default",
            "kind": "doc",
        },
        {
            "id": "dc-hop-c",
            "body": "HSM-Vault-Gamma enforces 256-bit hardware-backed key sealing.",
            "revision_id": "dc-hop-c:rev-1",
            "source_offset": 0,
            "scope": "default",
            "kind": "doc",
        },
    ]
    edges = [
        {
            "kind": "depends_on",
            "from": "dc-hop-a",
            "to": "dc-hop-b",
            "source_id": "track1:edge:dc-hop-a:dc-hop-b",
        },
        {
            "kind": "depends_on",
            "from": "dc-hop-b",
            "to": "dc-hop-c",
            "source_id": "track1:edge:dc-hop-b:dc-hop-c",
        },
    ]
    queries = [
        {
            "id": "dc-q-exact",
            "text": "DC-EXACT-9042 key-slot-7",
            "query_class": "exact-ID",
        },
        {
            "id": "dc-q-para",
            "text": "How long are cold backups kept before archiving?",
            "query_class": "paraphrase",
        },
        {
            "id": "dc-q-rev",
            "text": "What was the primary failover region at timestamp 1700000100?",
            "query_class": "conflicting-revision",
            "valid_as_of": 1700000100,
        },
        {
            "id": "dc-q-abstain",
            "text": "What is the quantum cryptography license fee for Mars Rover?",
            "query_class": "missing-evidence abstention",
            "expected_abstention": True,
        },
        {
            "id": "dc-q-hop",
            "text": "Gateway-Alpha signing certificates key sealing",
            "query_class": "graph-hop",
            "seed_id": "dc-hop-a",
            "depth": 2,
        },
    ]
    gold = {
        "dc-q-exact": {
            "relevant_ids": ["dc-exact-1"],
            "cited_ids": ["dc-exact-1"],
            "answer": "Ticket DC-EXACT-9042 uses key-slot-7 in us-central1 [dc-exact-1].",
            "abstain": False,
            "query_class": "exact-ID",
        },
        "dc-q-para": {
            "relevant_ids": ["dc-para-1"],
            "cited_ids": ["dc-para-1"],
            "answer": "Cold-storage snapshots are retained for ninety days [dc-para-1].",
            "abstain": False,
            "query_class": "paraphrase",
        },
        "dc-q-rev": {
            "relevant_ids": ["dc-rev-old"],
            "cited_ids": ["dc-rev-old"],
            "answer": "At timestamp 1700000100, the primary failover region was eu-west1 [dc-rev-old].",
            "abstain": False,
            "query_class": "conflicting-revision",
            "valid_as_of": 1700000100,
            "historical_path": ["dc-rev-old"],
        },
        "dc-q-abstain": {
            "relevant_ids": [],
            "cited_ids": [],
            "answer": "INSUFFICIENT_EVIDENCE",
            "abstain": True,
            "query_class": "missing-evidence abstention",
        },
        "dc-q-hop": {
            "relevant_ids": ["dc-hop-a", "dc-hop-b", "dc-hop-c"],
            "cited_ids": ["dc-hop-a", "dc-hop-c"],
            "answer": "Gateway-Alpha relies on HSM-Vault-Gamma 256-bit key sealing [dc-hop-a, dc-hop-c].",
            "abstain": False,
            "query_class": "graph-hop",
        },
    }
    c_bind = _write_json(out_dir / "corpus.json", corpus)
    q_bind = _write_json(out_dir / "queries.json", queries)
    g_bind = _write_json(out_dir / "gold.json", gold)
    e_bind = _write_json(out_dir / "edges.json", edges)
    manifest = {
        "schema_version": "track1.design-controls.v1",
        "origin": "synthetic_smoke",
        "query_classes": [
            "exact-ID",
            "paraphrase",
            "conflicting-revision",
            "missing-evidence abstention",
            "graph-hop",
        ],
        "documents": len(corpus),
        "queries": len(queries),
        "edges": len(edges),
        "sha256": {
            "corpus.json": c_bind["sha256"],
            "queries.json": q_bind["sha256"],
            "gold.json": g_bind["sha256"],
            "edges.json": e_bind["sha256"],
        },
    }
    m_bind = _write_json(out_dir / "manifest.json", manifest)
    return {
        "corpus": c_bind,
        "queries": q_bind,
        "gold": g_bind,
        "edges": e_bind,
        "manifest": m_bind,
        "items": len(corpus),
        "queries_count": len(queries),
    }


def stage_track4_scale_fixtures(
    output_root: Path, *, smoke: bool = False
) -> dict[str, dict[str, Any]]:
    """Stage sdk.fixture.v2 scale fixtures (1k, 10k, 50k, 100k) with deterministic oracles."""
    tier_counts = _SMOKE_SCALE_TIERS if smoke else _SCALE_TIERS
    out: dict[str, dict[str, Any]] = {}
    for tier, n_docs in tier_counts.items():
        n_queries = 20
        corpus = [
            {
                "id": f"doc-{tier}-{idx:06d}",
                "body": f"amber signal {tier} uquery{idx:03d}z bucket-{idx % n_queries} record-{idx}",
                "kind": "doc",
                "source_id": f"src-{tier}-{idx:06d}",
                "properties": {"bucket": f"b{idx % n_queries}", "rank": idx},
                "valid_from": 100,
                "valid_until": 4_000_000_000,
            }
            for idx in range(n_docs)
        ]
        queries = [
            {
                "id": f"q_{tier}_{q_idx}",
                "text": f"uquery{q_idx:03d}z",
                "seed_id": corpus[q_idx]["id"],
            }
            for q_idx in range(n_queries)
        ]
        gold = {
            q["id"]: [corpus[q_idx]["id"]]
            for q_idx, q in enumerate(queries)
        }
        oracles = {
            op_id: {
                q["id"]: [f"l:{corpus[q_idx]['id']}"]
                for q_idx, q in enumerate(queries)
            }
            for op_id in (
                "engine.search_text_only",
                "engine.search_projected_text",
                "engine.search",
            )
        }
        fixture = {
            "schema_version": "sdk.fixture.v2",
            "scope_policy": {"scoped": "bench"},
            "provenance_mode": True,
            "oracle_mode": "ids",
            "projections": [
                {
                    "entity_class": "node",
                    "name": "bucket",
                    "roles": ["filterable", "searchable"],
                },
                {
                    "entity_class": "node",
                    "name": "dense",
                    "roles": ["searchable", "vector"],
                },
            ],
            "corpus": corpus,
            "queries": queries,
            "gold": gold,
            "oracles": oracles,
        }
        path = output_root / "track4" / f"scale-{tier}.json"
        binding = _write_json(path, fixture)
        sdk_benchmark._load_fixture(binding)
        out[tier] = binding
    return out


def stage_track4_ops_parity_fixture(output_root: Path) -> dict[str, str]:
    """Stage sdk.fixture.v2 ops_parity fixture for frozen/evidence, read, and graph ops."""
    corpus = [
        {
            "id": "doc-op-1",
            "body": "docop1 alpha beacon primary evidence node",
            "kind": "doc",
            "source_id": "src-op-1",
            "properties": {"tag": "alpha", "tier": "primary"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
        {
            "id": "doc-op-2",
            "body": "docop2 beta relay secondary graph neighbor",
            "kind": "doc",
            "source_id": "src-op-2",
            "properties": {"tag": "beta", "tier": "secondary"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
        {
            "id": "doc-op-3",
            "body": "docop3 gamma anchor two-hop target",
            "kind": "doc",
            "source_id": "src-op-3",
            "properties": {"tag": "gamma", "tier": "leaf"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
    ]
    edges = [
        {
            "kind": "cites",
            "from": "doc-op-1",
            "to": "doc-op-2",
            "source_id": "src-op-1",
            "t_valid": 100,
            "t_invalid": 4_000_000_000,
        },
        {
            "kind": "cites",
            "from": "doc-op-2",
            "to": "doc-op-3",
            "source_id": "src-op-2",
            "t_valid": 100,
            "t_invalid": 4_000_000_000,
        },
    ]
    queries = [
        {
            "id": "q_op_alpha",
            "text": "docop1",
            "seed_id": "doc-op-1",
            "op_payload": {"graph_expand": {"max_work_units": "500"}},
        },
        {
            "id": "q_op_beta",
            "text": "docop2",
            "seed_id": "doc-op-2",
            "op_payload": {"graph_expand": {"max_work_units": "500"}},
        },
    ]
    gold = {
        "q_op_alpha": ["doc-op-1", "doc-op-2"],
        "q_op_beta": ["doc-op-2", "doc-op-3"],
    }
    oracles = {
        "engine.search_frozen": {
            "q_op_alpha": ["l:doc-op-1"],
            "q_op_beta": ["l:doc-op-2"],
        },
        "engine.search_with_evidence": {
            "q_op_alpha": ["l:doc-op-1"],
            "q_op_beta": ["l:doc-op-2"],
        },
        "engine.search_expand_frozen": {
            "q_op_alpha": ["l:doc-op-1", "l:doc-op-2"],
            "q_op_beta": ["l:doc-op-2", "l:doc-op-1", "l:doc-op-3"],
        },
        "graph.search_expand": {
            "q_op_alpha": ["l:doc-op-1", "l:doc-op-2"],
            "q_op_beta": ["l:doc-op-2", "l:doc-op-1", "l:doc-op-3"],
        },
        "graph.expand": {
            "q_op_alpha": ["l:doc-op-2"],
            "q_op_beta": ["l:doc-op-3"],
        },
    }
    fixture = {
        "schema_version": "sdk.fixture.v2",
        "scope_policy": {"scoped": "bench"},
        "provenance_mode": True,
        "oracle_mode": "ids",
        "projections": [
            {
                "entity_class": "node",
                "name": "tag",
                "roles": ["filterable", "searchable"],
            }
        ],
        "corpus": corpus,
        "edges": edges,
        "queries": queries,
        "gold": gold,
        "oracles": oracles,
    }
    binding = _write_json(output_root / "track4" / "ops-parity.json", fixture)
    sdk_benchmark._load_fixture(binding)
    return binding


def stage_track4_ops_mutating_fixture(output_root: Path) -> dict[str, str]:
    """Stage sdk.fixture.v2 receipt-mode fixture for BT-R13 mutating, open, freeze, and resolve ops."""
    corpus = [
        {
            "id": "doc-mut-1",
            "body": "mutating anchor evidence document one",
            "kind": "doc",
            "source_id": "src-mut-1",
            "properties": {"tag": "mut1"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
        {
            "id": "doc-mut-2",
            "body": "mutating neighbor evidence document two",
            "kind": "doc",
            "source_id": "src-mut-2",
            "properties": {"tag": "mut2"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
        {
            "id": "doc-mut-purge",
            "body": "pre-deleted node ready for purge",
            "kind": "doc",
            "source_id": "src-mut-purge",
            "deleted": True,
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
    ]
    edges = [
        {
            "kind": "cites",
            "from": "doc-mut-1",
            "to": "doc-mut-2",
            "source_id": "src-mut-1",
            "t_valid": 100,
            "t_invalid": 4_000_000_000,
        },
    ]
    queries = [
        {
            "id": "q_mut_1",
            "text": "mutating anchor",
            "seed_id": "doc-mut-1",
            "op_payload": {
                "writes": [
                    {
                        "node": {
                            "logical_id": "doc-mut-new-1",
                            "kind": "doc",
                            "body": "newly written isolated node",
                            "source_id": "src-mut-new-1",
                        }
                    }
                ],
                "actuation": {
                    "schema_version": 1,
                    "operation_id": "bench-actuate-1",
                    "operations": [
                        {
                            "type": "put_canonical_node",
                            "record": {
                                "kind": "doc",
                                "body": "actuated isolated node",
                                "source_id": "src-act-1",
                                "logical_id": "doc-act-1",
                                "provenance": {
                                    "schema_version": 1,
                                    "role": "canonical",
                                    "artifact_revision_id": "art:act-1",
                                    "source_version_id": "sv:act-1",
                                },
                            },
                        }
                    ],
                },
                "source_id": "src-mut-2",
                "logical_id": "doc-mut-purge",
            },
        },
    ]
    gold = {
        "q_mut_1": {
            "ids": ["doc-mut-1"],
            "receipt_by_op": {
                "engine.write": {
                    "row_count": 1,
                    "dangling_edge_endpoints": 0,
                    "has_cursor": True,
                },
                "engine.write_with_options": {
                    "row_count": 1,
                    "dangling_edge_endpoints": 0,
                    "has_cursor": True,
                },
                "engine.actuate": {
                    "outcome": "committed",
                    "affected_revision_count": 1,
                },
                "engine.erase_source": {
                    "nodes_excised": 1,
                    "edges_excised": 0,
                },
                "engine.purge": {
                    "purged": True,
                    "logical_id": "doc-mut-purge",
                },
                "engine.freeze_read_context": {
                    "schema_version": 1,
                    "view": {"valid_as_of": 1700000000},
                    "eligibility": {
                        "source_type": None,
                        "kind": None,
                        "created_after": None,
                        "status": None,
                        "attributes": [],
                    },
                    "token_prefix": "fdbfr1.",
                },
                "engine.resolve_evidence": {
                    "pairs": [["art:doc-mut-1", "src-mut-1"]],
                },
                "engine.resolve_evidence_many": {
                    "pairs": [
                        ["art:doc-mut-1", "src-mut-1"],
                        ["art:doc-mut-2", "src-mut-2"],
                    ],
                },
                "engine.resolve_graph_evidence": {
                    "pairs": [["art:doc-mut-2", "src-mut-2"]],
                },
            },
        }
    }
    fixture = {
        "schema_version": "sdk.fixture.v2",
        "scope_policy": {"scoped": "bench"},
        "provenance_mode": True,
        "oracle_mode": "receipt",
        "corpus": corpus,
        "edges": edges,
        "queries": queries,
        "gold": gold,
    }
    binding = _write_json(output_root / "track4" / "ops-mutating.json", fixture)
    sdk_benchmark._load_fixture(binding)
    return binding


def stage_track4_retrieval_answer_fixture(output_root: Path) -> dict[str, dict[str, str]]:
    """Stage sdk.fixture.v2 + sdk.answer-gold.v1 for Track 4 retrieval and first_sentence_v1 parity."""
    corpus = [
        {
            "id": "doc-ra-1",
            "body": "Amber beacons synchronize at 50 Hz. Secondary channels remain idle.",
            "kind": "doc",
            "source_id": "src-ra-1",
            "properties": {"tag": "amber"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
        {
            "id": "doc-ra-2",
            "body": "Basalt relays buffer telemetry for 30 seconds. Overflow triggers compaction.",
            "kind": "doc",
            "source_id": "src-ra-2",
            "properties": {"tag": "basalt"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
        {
            "id": "doc-ra-3",
            "body": "Cobalt validators verify SHA-256 receipts before promotion.",
            "kind": "doc",
            "source_id": "src-ra-3",
            "properties": {"tag": "cobalt"},
            "valid_from": 100,
            "valid_until": 4_000_000_000,
        },
    ]
    queries = [
        {"id": "q1", "text": "amber beacons"},
        {"id": "q2", "text": "basalt relays"},
        {"id": "q3", "text": "cobalt validators"},
    ]
    gold = {
        "q1": ["doc-ra-1"],
        "q2": ["doc-ra-2"],
        "q3": ["doc-ra-3"],
    }
    oracles = {
        "engine.search": {"q1": ["l:doc-ra-1"], "q2": ["l:doc-ra-2"], "q3": ["l:doc-ra-3"]},
    }
    fixture = {
        "schema_version": "sdk.fixture.v2",
        "scope_policy": {"scoped": "bench"},
        "provenance_mode": True,
        "oracle_mode": "ids",
        "projections": [
            {
                "entity_class": "node",
                "name": "tag",
                "roles": ["filterable", "searchable"],
            }
        ],
        "corpus": corpus,
        "queries": queries,
        "gold": gold,
        "oracles": oracles,
    }
    answer_gold = {
        "schema_version": sdk_answer.GOLD_SCHEMA,
        "questions": [
            {
                "id": "q1",
                "question": "amber beacons",
                "answer": "Amber beacons synchronize at 50 Hz.",
                "source_ids": ["doc-ra-1"],
                "labels": ["retrieval"],
            },
            {
                "id": "q2",
                "question": "basalt relays",
                "answer": "Basalt relays buffer telemetry for 30 seconds.",
                "source_ids": ["doc-ra-2"],
                "labels": ["retrieval"],
            },
            {
                "id": "q3",
                "question": "cobalt validators",
                "answer": "Cobalt validators verify SHA-256 receipts before promotion.",
                "source_ids": ["doc-ra-3"],
                "labels": ["retrieval"],
            },
        ],
    }
    f_bind = _write_json(output_root / "track4" / "retrieval-answer.json", fixture)
    a_bind = _write_json(output_root / "track4" / "retrieval-answer-gold.json", answer_gold)
    sdk_benchmark._load_fixture(f_bind)
    return {"fixture": f_bind, "answer_gold": a_bind}


def stage_all_fixtures(
    output_root: str | Path = DEFAULT_OUTPUT_ROOT,
    *,
    nfcorpus_source: str | Path = DEFAULT_NFCORPUS_SOURCE,
    tc5_source: str | Path = DEFAULT_TC5_SOURCE,
    smoke: bool = False,
) -> dict[str, Any]:
    """Stage all Track 1 and Track 4 fixtures and return their bindings."""
    root = Path(output_root)
    root.mkdir(parents=True, exist_ok=True)
    return {
        "output_root": str(root),
        "smoke": smoke,
        "track1": {
            "nfcorpus": stage_track1_nfcorpus(
                root, nfcorpus_source=Path(nfcorpus_source), smoke=smoke
            ),
            "scale": stage_track1_scale_tiers(
                root, tc5_source=Path(tc5_source), smoke=smoke
            ),
            "design_controls_smoke": stage_track1_design_controls_smoke(root),
        },
        "track4": {
            "scale": stage_track4_scale_fixtures(root, smoke=smoke),
            "ops_parity": stage_track4_ops_parity_fixture(root),
            "ops_mutating": stage_track4_ops_mutating_fixture(root),
            "retrieval_answer": stage_track4_retrieval_answer_fixture(root),
        },
    }


def build_local_arm_manifests(
    bench_dir: Path,
    *,
    repo_root: Path = _ROOT,
) -> dict[str, dict[str, str]]:
    """Build sdk.arm.v1 manifests in bench_dir/arms for locally built artifacts."""
    import shutil
    import sys

    arms_dir = bench_dir / "arms"
    arms_dir.mkdir(parents=True, exist_ok=True)
    cli_bin = repo_root / "target" / "release" / "fathomdb"
    if not cli_bin.is_file():
        return {}
    cli_binding = {"path": str(cli_bin.resolve()), "sha256": _sha256_file(cli_bin)}
    version = "0.8.36"
    rev = "local-dev-0.8.36"

    manifests: dict[str, dict[str, str]] = {}

    # Python arm
    try:
        from fathomdb import _fathomdb

        py_native = Path(_fathomdb.__file__).resolve(strict=True)
        py_native_sha = _sha256_file(py_native)
        py_runtime = Path(sys.executable).resolve(strict=True)
        py_driver = (repo_root / "experiments" / "sdk_drivers" / "python_driver.py").resolve(strict=True)
        py_arm = {
            "schema_version": "sdk.arm.v1",
            "sdk": "python",
            "sdk_version": version,
            "engine_revision": rev,
            "dependency_closure_sha256": py_native_sha,
            "wrapper_sha256": sdk_benchmark.wrapper_sha256("python", py_native_sha, py_native),
            "features": ["default-embedder", "default-reranker"],
            "device": "cpu",
            "runtime": {"path": str(py_runtime), "sha256": _sha256_file(py_runtime)},
            "driver": {"path": str(py_driver), "sha256": _sha256_file(py_driver)},
            "native": {"path": str(py_native), "sha256": py_native_sha},
            "bootstrap_cli": cli_binding,
        }
        manifests["python"] = _write_json(arms_dir / "python-arm.json", py_arm)
    except Exception:
        pass

    # TypeScript arm
    ts_native = repo_root / "src" / "ts" / "fathomdb.linux-x64-gnu.node"
    node_bin = shutil.which("node")
    if ts_native.is_file() and node_bin:
        ts_native_res = ts_native.resolve()
        ts_native_sha = _sha256_file(ts_native_res)
        ts_driver = (repo_root / "experiments" / "sdk_drivers" / "typescript_driver.mjs").resolve(strict=True)
        ts_arm = {
            "schema_version": "sdk.arm.v1",
            "sdk": "typescript",
            "sdk_version": version,
            "engine_revision": rev,
            "dependency_closure_sha256": ts_native_sha,
            "wrapper_sha256": sdk_benchmark.wrapper_sha256(
                "typescript", ts_native_sha, ts_native_res, repo_root / "src" / "ts"
            ),
            "features": ["default-embedder"],
            "device": "cpu",
            "runtime": {"path": str(Path(node_bin).resolve()), "sha256": _sha256_file(Path(node_bin).resolve())},
            "driver": {"path": str(ts_driver), "sha256": _sha256_file(ts_driver)},
            "native": {"path": str(ts_native_res), "sha256": ts_native_sha},
            "bootstrap_cli": cli_binding,
        }
        manifests["typescript"] = _write_json(arms_dir / "ts-arm.json", ts_arm)

    # Rust arm
    rust_bin = repo_root / "experiments" / "sdk_drivers" / "rust" / "target" / "release" / "fathomdb-sdk-benchmark-driver"
    if rust_bin.is_file():
        rust_res = rust_bin.resolve()
        rust_sha = _sha256_file(rust_res)
        rust_arm = {
            "schema_version": "sdk.arm.v1",
            "sdk": "rust",
            "sdk_version": version,
            "engine_revision": rev,
            "dependency_closure_sha256": rust_sha,
            "wrapper_sha256": sdk_benchmark.wrapper_sha256("rust", rust_sha, rust_res),
            "features": ["default-embedder", "default-reranker"],
            "device": "cpu",
            "runtime": {"path": str(rust_res), "sha256": rust_sha},
            "driver": {"path": str(rust_res), "sha256": rust_sha},
            "native": {"path": str(rust_res), "sha256": rust_sha},
            "bootstrap_cli": cli_binding,
        }
        manifests["rust"] = _write_json(arms_dir / "rust-arm.json", rust_arm)

    # MCP arm
    mcp_bin = repo_root / "target" / "release" / "fathomdb-mcp"
    if mcp_bin.is_file():
        mcp_res = mcp_bin.resolve()
        mcp_sha = _sha256_file(mcp_res)
        mcp_driver = (repo_root / "experiments" / "sdk_drivers" / "mcp_driver.py").resolve(strict=True)
        py_runtime = Path(sys.executable).resolve(strict=True)
        mcp_arm = {
            "schema_version": "sdk.arm.v1",
            "sdk": "mcp",
            "sdk_version": version,
            "engine_revision": rev,
            "dependency_closure_sha256": mcp_sha,
            "wrapper_sha256": sdk_benchmark.wrapper_sha256("mcp", mcp_sha, mcp_res),
            "features": ["default-embedder"],
            "device": "cpu",
            "runtime": {"path": str(py_runtime), "sha256": _sha256_file(py_runtime)},
            "driver": {"path": str(mcp_driver), "sha256": _sha256_file(mcp_driver)},
            "native": {"path": str(mcp_res), "sha256": mcp_sha},
            "bootstrap_cli": cli_binding,
        }
        manifests["mcp"] = _write_json(arms_dir / "mcp-arm.json", mcp_arm)

    return manifests


def instantiate_bench_configs(
    staged: dict[str, Any],
    *,
    bench_root: str | Path = DEFAULT_BENCH_ROOT,
    arm_manifests: dict[str, dict[str, str]] | None = None,
    adapter_name: str = "fathomdb_track1",
) -> list[Path]:
    """Resolve portable Track 1 & Track 4 templates into an external bench directory."""
    bench_dir = Path(bench_root)
    if arm_manifests is None:
        arm_manifests = build_local_arm_manifests(bench_dir)
    t1_out = bench_dir / "configs" / "competitive"
    t4_out = bench_dir / "configs" / "sdk"
    t1_out.mkdir(parents=True, exist_ok=True)
    t4_out.mkdir(parents=True, exist_ok=True)

    adapter_path = (_ROOT / "experiments" / "adapters" / f"{adapter_name}.py").resolve()
    adapter_sha = _sha256_file(adapter_path) if adapter_path.is_file() else "0" * 64
    adapter_id = adapter_name.replace("_", "-")

    t1_map = {
        "track1-nfcorpus-retrieval.template.json": staged["track1"]["nfcorpus"],
        "track1-nfcorpus-latency.template.json": staged["track1"]["nfcorpus"],
        "track1-scale-latency.template.json": staged["track1"]["scale"]["10k"],
        "track1-design-controls-retrieval.template.json": staged["track1"]["design_controls_smoke"],
        "track1-design-controls-answer.template.json": staged["track1"]["design_controls_smoke"],
    }
    written: list[Path] = []

    for tpl_name, fx in t1_map.items():
        tpl_path = _ROOT / "experiments" / "configs" / "competitive" / tpl_name
        cfg = json.loads(tpl_path.read_text(encoding="utf-8"))
        cfg["adapter"]["id"] = adapter_id
        cfg["adapter"]["path"] = str(adapter_path)
        cfg["adapter"]["sha256"] = adapter_sha
        cfg["run"]["workload"]["items"] = fx["items"]
        cfg["run"]["workload"]["queries"] = fx["queries_count"]
        cfg["run"]["workload"]["corpus_sha256"] = fx["corpus"]["sha256"]
        cfg["run"]["workload"]["queries_sha256"] = fx["queries"]["sha256"]
        cfg["inputs"]["corpus"] = fx["corpus"]
        cfg["inputs"]["queries"] = fx["queries"]
        if "gold" in cfg["inputs"] and "gold" in fx:
            cfg["inputs"]["gold"] = fx["gold"]
        if "edges" in cfg["inputs"] and "edges" in fx:
            cfg["inputs"]["edges"] = fx["edges"]
        out_path = t1_out / tpl_name.replace(".template.json", ".json")
        _write_json(out_path, cfg)
        written.append(out_path)
        if tpl_name == "track1-scale-latency.template.json":
            for tier in ("10k", "50k", "100k"):
                tier_fx = staged["track1"]["scale"][tier]
                tier_cfg = json.loads(json.dumps(cfg))
                tier_cfg["run"]["case_id"] = f"track1-scale-{tier}"
                tier_cfg["run"]["workload"]["items"] = tier_fx["items"]
                tier_cfg["run"]["workload"]["queries"] = tier_fx["queries_count"]
                tier_cfg["run"]["workload"]["corpus_sha256"] = tier_fx["corpus"]["sha256"]
                tier_cfg["run"]["workload"]["queries_sha256"] = tier_fx["queries"]["sha256"]
                tier_cfg["inputs"]["corpus"] = tier_fx["corpus"]
                tier_cfg["inputs"]["queries"] = tier_fx["queries"]
                tier_out = t1_out / f"track1-scale-latency-{tier}.json"
                _write_json(tier_out, tier_cfg)
                written.append(tier_out)

    t4_map = {
        "track4-scale-latency.template.json": staged["track4"]["scale"]["1k"],
        "track4-ops-parity.template.json": staged["track4"]["ops_parity"],
        "track4-ops-mutating.template.json": staged["track4"]["ops_mutating"],
        "track4-retrieval-answer.template.json": staged["track4"]["retrieval_answer"]["fixture"],
    }
    for tpl_name, fx_bind in t4_map.items():
        tpl_path = _ROOT / "experiments" / "configs" / "sdk" / tpl_name
        cfg = json.loads(tpl_path.read_text(encoding="utf-8"))
        cfg["fixtures"]["manifest"] = fx_bind
        if tpl_name == "track4-retrieval-answer.template.json":
            ag_bind = staged["track4"]["retrieval_answer"]["answer_gold"]
            cfg["fixtures"]["answer_gold"] = ag_bind
            for case in cfg["cases"]:
                if case["family"] == "answer":
                    case["arguments"]["answer_config"]["gold_sha256"] = ag_bind["sha256"]
        if arm_manifests:
            for arm in cfg["arms"]:
                if arm["sdk"] in arm_manifests:
                    arm["artifact"] = arm_manifests[arm["sdk"]]
        if tpl_name == "track4-scale-latency.template.json":
            all_cases = list(cfg["cases"])
            for tier in ("1k", "10k", "50k", "100k"):
                tier_cfg = json.loads(json.dumps(cfg))
                tier_cfg["suite_id"] = f"track4-scale-latency-{tier}"
                tier_cfg["fixtures"]["manifest"] = staged["track4"]["scale"][tier]
                tier_cfg["cases"] = [
                    c for c in all_cases if c.get("scale_tier") == f"tier-{tier}"
                ]
                tier_out = t4_out / f"track4-scale-latency-{tier}.json"
                _write_json(tier_out, tier_cfg)
                written.append(tier_out)
            cfg["cases"] = [c for c in all_cases if c.get("scale_tier") == "tier-1k"]
        out_path = t4_out / tpl_name.replace(".template.json", ".json")
        _write_json(out_path, cfg)
        written.append(out_path)

    return written


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Stage Track 1 and Track 4 fixtures and optionally instantiate bench configs."
    )
    parser.add_argument(
        "--output-root",
        type=Path,
        default=DEFAULT_OUTPUT_ROOT,
        help="External fixture cache directory (default: ~/.cache/fathomdb-comp/0.8.35)",
    )
    parser.add_argument(
        "--nfcorpus-source",
        type=Path,
        default=DEFAULT_NFCORPUS_SOURCE,
        help="Cached NFCorpus input directory",
    )
    parser.add_argument(
        "--tc5-source",
        type=Path,
        default=DEFAULT_TC5_SOURCE,
        help="Cached TC-5 17272 input directory",
    )
    parser.add_argument(
        "--smoke",
        action="store_true",
        help="Generate compact deterministic smoke fixtures for unit tests and $0 dry runs",
    )
    parser.add_argument(
        "--instantiate-bench-root",
        type=Path,
        default=None,
        help="If set, also instantiate resolved configs into this external bench directory",
    )
    args = parser.parse_args(argv)
    staged = stage_all_fixtures(
        args.output_root,
        nfcorpus_source=args.nfcorpus_source,
        tc5_source=args.tc5_source,
        smoke=args.smoke,
    )
    if args.instantiate_bench_root is not None:
        instantiate_bench_configs(staged, bench_root=args.instantiate_bench_root)
    print(json.dumps(staged, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
